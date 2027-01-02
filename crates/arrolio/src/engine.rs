//! Paged layout engine: paginates flowables into pages and emits the
//! Paged Stream Model (PSM). Mirrors the Ruby `Engine::Paged` +
//! `Psm::Emitter` path.

use std::collections::{BTreeMap, BTreeSet};

use crate::common::{
    Alignment, CharacterGrid, DecorationKind, ImageRef, Length, PathCommand, PathOp, Point, Rect,
    Size, Style, TextOrientation, WritingMode,
};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::flow_context::{FlowContext, HeadingEntry, PageFurniture, RunningElementValue};
use crate::flowables::{
    margin_overlap, Footnote, FootnoteMarkerFlowable, FootnotePage, GroupFlowable, ImageFlowable,
    ListFlowable, ListMarker, NoteFlowable, NoteLabelMode, PageSequenceStart, PlacedBox,
    PlacedRect, PlacedRotatedText, PlacedTextBlock, StaticFurniture, TableFlowable, TextFlowable,
    TextStyle, TocLineFlowable, BLOCK_LABEL_GAP,
};
use crate::fontmetrics::GlyphMeasurer;
use crate::geometry::{ColumnGeometry, PageGeometry};
use crate::layoutspec::{Flow, LaneKind, LayoutSpec, PageMaster};
use crate::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, BoxRef, BreakKind, DecorationSide, DocumentInfo,
    Fragment, Image, LayoutDocument, Line, LineKind, Orientation, Page, Path, PlacedAnnotation,
    Region, Run, RunDecoration, RunDecorationKind, Stream, StructChild, StructNamespace,
    StructNode, TextBlock, TextDirection, TextRun,
};
use crate::textlayout::vertical::{
    collect_column_runs, layout_vertical_with, orientation_for_text_with, tcy_cell_advance,
    vertical_advance, vertical_punctuation_offset, VerticalLayout, VerticalLayoutOptions,
};
use crate::textlayout::{
    cjk, BaselineShift, Line as LayoutLine, ParagraphRun, PlacedRun, RunDirection,
};

pub use crate::flowables::Flowable;

enum PageItem {
    Text(TextBlock),
    Image(Image),
    Path(Path),
}

struct PageBuilder {
    number: u32,
    items: Vec<PageItem>,
    anchors: Vec<Anchor>,
    /// Out-of-flow, float-like item ranges emitted on this page (see
    /// [`emit_positioned`]).
    float_ranges: Vec<(u32, u32)>,
    /// True when this page opens with the tail of a flowable split on the
    /// previous page.
    continues_from_previous: bool,
    footnotes: Vec<Footnote>,
    diagnostics: Vec<Diagnostic>,
    cursor: f64,
    fresh: bool,
    /// Discard the first flowable's space-before on this page (natural
    /// page breaks: space-before is not applied at the top of a page).
    discard_leading_space: bool,
    previous_space_after: f64,
    role: String,
    header_template: Option<String>,
    footer_template: Option<String>,
    header_furniture: Option<StaticFurniture>,
    footer_furniture: Option<StaticFurniture>,
    header_align: Option<Alignment>,
    footer_align: Alignment,
    title_template: Option<String>,
    character_grid: Option<CharacterGrid>,
    /// Active named page master for this page (CSS `page: <name>`), `None`
    /// for the base master.
    page_name: Option<String>,
    /// XSL-FO page-number `format` token active for this page.
    page_number_format: Option<String>,
}

impl PageBuilder {
    fn new(number: u32, top: f64) -> Self {
        Self {
            number,
            items: Vec::new(),
            anchors: Vec::new(),
            float_ranges: Vec::new(),
            continues_from_previous: false,
            footnotes: Vec::new(),
            diagnostics: Vec::new(),
            cursor: top,
            fresh: true,
            discard_leading_space: true,
            previous_space_after: 0.0,
            role: "body".to_string(),
            header_template: None,
            footer_template: None,
            header_furniture: None,
            footer_furniture: None,
            header_align: None,
            footer_align: Alignment::Center,
            title_template: None,
            character_grid: None,
            page_name: None,
            page_number_format: None,
        }
    }

    fn remaining(&self, bottom: f64) -> f64 {
        self.cursor - bottom
    }

    /// Finalized page furniture for the completed page (header/footer
    /// templates formatted with the page number and running strings,
    /// parity-resolved header alignment and the active role/title).
    fn furniture(
        &self,
        strings: BTreeMap<String, String>,
        counters: BTreeMap<String, String>,
    ) -> PageFurniture {
        let header_text = format_template(
            self.header_template.as_deref(),
            self.number,
            self.page_number_format.as_deref(),
            &strings,
            &counters,
        );
        let footer_text = format_template(
            self.footer_template.as_deref(),
            self.number,
            self.page_number_format.as_deref(),
            &strings,
            &counters,
        );
        PageFurniture {
            number: self.number,
            role: self.role.clone(),
            header_text,
            footer_text,
            header_align: header_align_for(self.number, self.header_align),
            footer_align: self.footer_align,
            title_text: self.title_template.clone(),
            strings,
            counters,
            running_elements: BTreeMap::new(),
        }
    }
}

/// Active page-sequence state applied to every page opened while the
/// sequence is current. Mirrors Ruby `Engine::Paged`'s `@current_*`
/// fields (initial role `body`, no header/footer, footer centered).
#[derive(Debug, Clone)]
struct SequenceState {
    role: String,
    header_template: Option<String>,
    footer_template: Option<String>,
    header_align: Option<Alignment>,
    footer_align: Alignment,
    title_template: Option<String>,
    force_page_count: Option<String>,
    page_number_format: Option<String>,
    static_content: BTreeMap<String, (String, Option<Alignment>)>,
    static_furniture: BTreeMap<String, StaticFurniture>,
}

impl Default for SequenceState {
    fn default() -> Self {
        Self {
            role: "body".to_string(),
            header_template: None,
            footer_template: None,
            header_align: None,
            footer_align: Alignment::Center,
            title_template: None,
            force_page_count: None,
            page_number_format: None,
            static_content: BTreeMap::new(),
            static_furniture: BTreeMap::new(),
        }
    }
}

impl SequenceState {
    fn apply(&self, page: &mut PageBuilder, furniture: Option<(Option<String>, Option<String>)>) {
        page.role = self.role.clone();
        let before_name = furniture.as_ref().and_then(|(before, _)| before.as_deref());
        let after_name = furniture.as_ref().and_then(|(_, after)| after.as_deref());
        let (header_template, header_align) =
            match before_name.and_then(|name| self.static_content.get(name)) {
                Some((text, align)) => (
                    if text.is_empty() {
                        None
                    } else {
                        Some(text.clone())
                    },
                    align.or(self.header_align),
                ),
                None => (self.header_template.clone(), self.header_align),
            };
        let (footer_template, footer_align) =
            match after_name.and_then(|name| self.static_content.get(name)) {
                Some((text, align)) => (
                    if text.is_empty() {
                        None
                    } else {
                        Some(text.clone())
                    },
                    align.unwrap_or(self.footer_align),
                ),
                None => (self.footer_template.clone(), self.footer_align),
            };
        let header_furniture =
            before_name.and_then(|name| self.static_furniture.get(name).cloned());
        let footer_furniture = after_name.and_then(|name| self.static_furniture.get(name).cloned());
        page.header_template = header_template;
        page.footer_template = footer_template;
        page.header_furniture = header_furniture;
        page.footer_furniture = footer_furniture;
        page.header_align = header_align;
        page.footer_align = footer_align;
        page.title_template = self.title_template.clone();
        page.page_number_format = self.page_number_format.clone();
    }
}

/// `%d` in a header/footer template is substituted with the page number
/// (Ruby `format_text` uses `gsub('%d', current.to_s)`). `string(<name>)`
/// and `counter(<name>)` are substituted with the page's resolved
/// `generated.string_set` / `generated.counters` values.
fn format_template(
    template: Option<&str>,
    page_number: u32,
    page_number_format: Option<&str>,
    strings: &BTreeMap<String, String>,
    counters: &BTreeMap<String, String>,
) -> Option<String> {
    template.map(|text| {
        let with_page = text.replace(
            "%d",
            &crate::numerals::format_page_number(page_number, page_number_format),
        );
        let with_strings = replace_expressions(&with_page, "string(", strings);
        replace_expressions(&with_strings, "counter(", counters)
    })
}

fn replace_expressions(template: &str, prefix: &str, values: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find(prefix) {
        out.push_str(&rest[..start]);
        let after = &rest[start + prefix.len()..];
        match after.find(')') {
            Some(end) => {
                let name = &after[..end];
                if let Some(value) = values.get(name) {
                    out.push_str(value);
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Explicit header alignment when the sequence supplies one; otherwise
/// page parity: even pages left, odd pages right (Ruby
/// `header_align_for`).
fn header_align_for(page_number: u32, explicit: Option<Alignment>) -> Alignment {
    match explicit {
        Some(align) => align,
        None if page_number.is_multiple_of(2) => Alignment::Left,
        None => Alignment::Right,
    }
}

/// Lays out text flowables on `page_master_name`'s body region and returns
/// the PSM document.
pub fn layout_text(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[TextFlowable],
    document: DocumentInfo,
) -> LayoutDocument {
    let flowables: Vec<Flowable> = flowables.iter().cloned().map(Flowable::Text).collect();
    layout_flowables(master, page_master_name, &flowables, document, None)
}

/// Lays out a heterogeneous list of flowables on `page_master_name`'s body
/// region and returns the PSM document. `layout_spec` supplies optional
/// style and annotation-lane configuration for footnote layout.
pub fn layout_flowables(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[Flowable],
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
) -> LayoutDocument {
    let mut context = FlowContext::new();
    layout_flowables_with_context(
        master,
        page_master_name,
        flowables,
        document,
        layout_spec,
        &mut context,
    )
}

/// Engine layout options for parity-sensitive pagination behaviours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayoutOptions {
    /// Retry the remainder of a split flowable on the current page before
    /// opening a fresh page (Ruby `Engine::Paged` pending-queue semantics).
    /// When false, a split remainder always starts on a fresh page.
    pub retry_split_tail: bool,
}

/// Like [`layout_flowables`], but records heading entries, the final page
/// number and the page count into the caller-supplied [`FlowContext`].
pub fn layout_flowables_with_context(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[Flowable],
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
    context: &mut FlowContext,
) -> LayoutDocument {
    layout_flowables_with_context_and_options(
        master,
        page_master_name,
        flowables,
        document,
        layout_spec,
        context,
        LayoutOptions::default(),
    )
}

/// Lifts [`Flowable::FootnoteMarker`] entries nested inside containers
/// (list items, tables, groups, figures, positioned blocks, two-column
/// blocks) to top level right before their enclosing flowable. The page
/// layout loop only registers footnote markers at top level; markers left
/// inside a list item body would otherwise be silently dropped and the
/// footnote never rendered or reserved on the page.
fn hoist_footnote_markers(flowables: &[Flowable]) -> Vec<Flowable> {
    let mut out: Vec<Flowable> = Vec::with_capacity(flowables.len());
    for flowable in flowables {
        let (cleaned, mut markers) = extract_footnote_markers(flowable.clone());
        out.append(&mut markers);
        out.push(cleaned);
    }
    out
}

fn drain_footnote_markers(flowables: Vec<Flowable>) -> (Vec<Flowable>, Vec<Flowable>) {
    let mut kept = Vec::new();
    let mut markers = Vec::new();
    for flowable in flowables {
        if let Flowable::FootnoteMarker(marker) = flowable {
            markers.push(Flowable::FootnoteMarker(marker));
            continue;
        }
        let (cleaned, mut nested) = extract_footnote_markers(flowable);
        kept.push(cleaned);
        markers.append(&mut nested);
    }
    (kept, markers)
}

fn extract_footnote_markers(flowable: Flowable) -> (Flowable, Vec<Flowable>) {
    match flowable {
        Flowable::List(mut list) => {
            let mut markers = Vec::new();
            for item in &mut list.items {
                let body = std::mem::take(&mut item.body);
                let (body, mut found) = drain_footnote_markers(body);
                item.body = body;
                markers.append(&mut found);
            }
            (Flowable::List(list), markers)
        }
        Flowable::Group(mut group) => {
            let parts = std::mem::take(&mut group.parts);
            let (parts, markers) = drain_footnote_markers(parts);
            group.parts = parts;
            (Flowable::Group(group), markers)
        }
        Flowable::Figure(mut figure) => {
            let parts = std::mem::take(&mut figure.parts);
            let (parts, markers) = drain_footnote_markers(parts);
            figure.parts = parts;
            (Flowable::Figure(figure), markers)
        }
        Flowable::PositionedBlock(mut positioned) => {
            let children = std::mem::take(&mut positioned.children);
            let (children, markers) = drain_footnote_markers(children);
            positioned.children = children;
            (Flowable::PositionedBlock(positioned), markers)
        }
        Flowable::TwoColumnBlock(mut block) => {
            let left = std::mem::take(&mut block.left_flowables);
            let (left, mut markers) = drain_footnote_markers(left);
            block.left_flowables = left;
            let right = std::mem::take(&mut block.right_flowables);
            let (right, mut right_markers) = drain_footnote_markers(right);
            block.right_flowables = right;
            markers.append(&mut right_markers);
            (Flowable::TwoColumnBlock(block), markers)
        }
        Flowable::Table(mut table) => {
            let mut markers = Vec::new();
            for row in table
                .table
                .header
                .iter_mut()
                .chain(table.table.body.iter_mut())
            {
                for cell in &mut row.cells {
                    let blocks = std::mem::take(&mut cell.blocks);
                    let (blocks, mut found) = drain_footnote_markers(blocks);
                    cell.blocks = blocks;
                    markers.append(&mut found);
                }
            }
            table.rebuild_grid();
            (Flowable::Table(table), markers)
        }
        other => (other, Vec::new()),
    }
}

/// Like [`layout_flowables_with_context`], with explicit [`LayoutOptions`].
/// Expands breakable top-level groups (no keep-together, zero vertical
/// margins) into their parts so pagination runs directly over the parts.
/// When the group carries horizontal margins, each part is wrapped in a
/// single-part group carrying those margins.
fn expand_top_level_groups(flowables: &[Flowable]) -> Vec<Flowable> {
    let mut out: Vec<Flowable> = Vec::with_capacity(flowables.len());
    for flowable in flowables {
        let Flowable::Group(group) = flowable else {
            out.push(flowable.clone());
            continue;
        };
        let expandable = group.parts.len() > 1
            && !group.keep_together
            && group.content_width.is_none()
            && group.content_height.is_none()
            && !group.style.keep_together
            && group.style.margin_top == 0.0
            && group.style.margin_bottom == 0.0
            && !group.style.page_break_before
            && !group.style.page_break_after;
        if !expandable {
            out.push(flowable.clone());
            continue;
        }
        let has_horizontal = group.style.margin_left != 0.0 || group.style.margin_right != 0.0;
        if has_horizontal {
            let mut style = group.style.clone();
            style.margin_top = 0.0;
            style.margin_bottom = 0.0;
            style.keep_together = false;
            style.keep_with_next = false;
            style.page_break_before = false;
            style.page_break_after = false;
            style.running = None;
            style.page = None;
            for part in &group.parts {
                out.push(Flowable::Group(GroupFlowable {
                    parts: vec![part.clone()],
                    style: style.clone(),
                    keep_together: false,
                    content_width: None,
                    content_height: None,
                    background_color: group.background_color.clone(),
                    border_top: group.border_top.clone(),
                    border_right: group.border_right.clone(),
                    border_bottom: group.border_bottom.clone(),
                    border_left: group.border_left.clone(),
                    display_align: group.display_align.clone(),
                }));
            }
        } else {
            out.extend(group.parts.iter().cloned());
        }
    }
    out
}

pub fn layout_flowables_with_context_and_options(
    master: &PageMaster,
    page_master_name: &str,
    flowables: &[Flowable],
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
    context: &mut FlowContext,
    options: LayoutOptions,
) -> LayoutDocument {
    let character_grid = master.character_grid;
    let pitch_grid = character_grid.filter(CharacterGrid::is_valid);
    let grid_flowables;
    let flowables: &[Flowable] = match pitch_grid {
        Some(grid) => {
            let mut adjusted = flowables.to_vec();
            for flowable in &mut adjusted {
                flowable.apply_character_grid(grid);
            }
            grid_flowables = adjusted;
            &grid_flowables
        }
        None => flowables,
    };
    // A non-positioned block-container wraps its children in a group.
    // Expanding a breakable top-level group whose vertical margins are zero
    // into its parts lets the engine paginate the children directly instead
    // of cloning and re-measuring the remaining group on every page; group
    // horizontal margins are preserved on per-part wrappers.
    let hoisted = hoist_footnote_markers(flowables);
    let expanded_groups = expand_top_level_groups(&hoisted);
    let flowables: &[Flowable] = &expanded_groups;
    let geometries = PageGeometries::new(master, page_master_name, layout_spec);
    let page_sequence_writing_mode = flowables.iter().find_map(|flowable| match flowable {
        Flowable::PageSequence(sequence) => sequence.writing_mode,
        _ => None,
    });
    let inferred_writing_mode = infer_writing_mode(flowables).or(page_sequence_writing_mode);
    // Multi-column body division applies to horizontal text flow. Vertical
    // writing (`tb_rl` / `tb_lr`) already progresses through columns along
    // its block axis, and a vertical page master's `columns` may be
    // declared purely as a hint for classical 界行 furniture.
    let columns_enabled = inferred_writing_mode.is_none();

    let mut state = PagedState::new(&geometries, character_grid, options, columns_enabled);
    context.page_number = state.page_number;

    for (index, flowable) in flowables.iter().enumerate() {
        match flowable {
            Flowable::PageBreak(_) => {
                state.open_page();
                context.page_number = state.page_number;
                continue;
            }
            Flowable::PageSequence(sequence) => {
                state.apply_sequence(sequence);
                context.page_number = state.page_number;
                continue;
            }
            Flowable::FootnoteMarker(marker) => {
                if !state.current.footnotes.contains(&marker.footnote) {
                    let height = marker.height(state.flow_body.width);
                    // XSL-FO footnotes are laid out in a bottom-anchored area
                    // whose height is exactly the sum of the footnote block
                    // heights (including their own margins). The Ruby layout
                    // path keeps the historical zone-gap padding.
                    let reserve = if marker.footnote.style.is_some() {
                        // The FO footnote separator (xsl-footnote-separator
                        // leader rule) occupies one default 10pt line above
                        // the footnote area on each page that has footnotes.
                        let separator = if state
                            .current
                            .footnotes
                            .iter()
                            .any(|footnote| footnote.style.is_some())
                        {
                            0.0
                        } else {
                            12.0
                        };
                        height + separator
                    } else {
                        height + 2.0 * crate::flowables::ZONE_GAP
                    };
                    state.current.footnotes.push(marker.footnote.clone());
                    state.reserve_bottom(reserve);
                }
                continue;
            }
            _ => {}
        }

        if let Some(name) = flowable.running_element() {
            if let Some(text) = flowable_running_text(flowable) {
                // A running element is lifted out of the body flow: its
                // text registers on the page the flow has reached. When the
                // current page is already full, the value belongs to the
                // next page (where the following content would continue).
                if state.current.remaining(state.flow_body.y) <= 0.5
                    && !state.current.items.is_empty()
                {
                    state.next_frame();
                }
                state.register_running_element(name, text);
                context.page_number = state.page_number;
                continue;
            }
        }
        if let Some(named) = flowable.named_page() {
            if state.page_name.as_deref() != Some(named) {
                state.switch_named_page(named);
            }
        }
        if flowable.page_break_before() && !state.current.fresh {
            state.open_page();
        }
        let adjusted;
        let flowable = if state.discards_leading_space() {
            adjusted = flowable.without_space_before();
            &adjusted
        } else {
            flowable
        };
        state.whole_move_page(flowable);
        state.keep_with_next_page(flowable, &flowables[index + 1..]);
        let adjusted_after;
        let placed = if state.discards_leading_space() {
            adjusted_after = flowable.without_space_before();
            &adjusted_after
        } else {
            flowable
        };
        context.page_number = state.page_number;

        if let Flowable::Heading(heading) = placed {
            context.record_heading(HeadingEntry {
                number: heading.number.clone(),
                title: heading.title.clone(),
                level: heading.level,
                page_number: state.page_number,
                id: heading.id.clone(),
            });
        }

        state.place(placed, false);
        state.column_top = false;
        context.page_number = state.page_number;
    }

    let page_number = state.page_number;
    let (pages, running_assignments) = state.into_pages();
    let page_running = resolve_running_elements(&running_assignments, pages.len());
    let generated = layout_spec.and_then(|spec| spec.generated.as_ref());
    let page_strings =
        crate::resolver::resolve_page_strings(generated, &context.heading_entries, pages.len());
    let page_counters = crate::resolver::resolve_page_counters_with_headings(
        generated,
        &context.heading_entries,
        pages.len(),
    );
    let mut furniture: Vec<PageFurniture> = pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            page.furniture(
                page_strings.get(index).cloned().unwrap_or_default(),
                page_counters.get(index).cloned().unwrap_or_default(),
            )
        })
        .collect();
    for (index, page_furniture) in furniture.iter_mut().enumerate() {
        page_furniture.running_elements = page_running.get(index).cloned().unwrap_or_default();
    }
    context.page_number = page_number;
    context.page_count = Some(u32::try_from(pages.len()).unwrap_or(u32::MAX));
    context.pages = furniture.clone();

    let targets = preliminary_target_pages(generated, &context.heading_entries);

    let document = build_document(
        pages,
        &furniture,
        page_master_name,
        &geometries,
        document,
        layout_spec,
        master,
        inferred_writing_mode,
        &targets,
    );
    context.target_pages = resolved_target_pages(&document, &context.heading_entries, generated);
    context.heading_entries = crate::resolver::apply_bookmarks(generated, &context.heading_entries);
    document
}

/// Heading targets resolved before the PSM document exists: heading ids and
/// named `generated.targets`, enough to format CSS `target-counter()` page
/// margin-box content during document emission.
fn preliminary_target_pages(
    generated: Option<&crate::layoutspec::Generated>,
    headings: &[HeadingEntry],
) -> BTreeMap<String, u32> {
    let mut targets = BTreeMap::new();
    for heading in headings {
        if let Some(id) = &heading.id {
            targets.entry(id.clone()).or_insert(heading.page_number);
        }
    }
    for (name, page) in crate::resolver::resolve_named_targets(generated, headings) {
        targets.entry(name).or_insert(page);
    }
    targets
}

/// Overlays table-of-contents lines on an already laid-out PSM page without
/// reflowing the page, mirroring Ruby
/// `ConfigDrivenPipeline#populate_toc`.
///
/// The lines start `top_offset` points below the top edge of the named
/// region and advance by each line's height. Their emitted text boxes are
/// appended to the region's items in order, receive structure nodes and
/// extend the matching body stream fragment range, exactly as if the
/// engine had emitted them during layout. Text beyond the region's bottom
/// edge is kept in the model (and clipped by the renderer), matching the
/// Ruby pipeline's unpaginated ToC overlay. Returns the number of boxes
/// appended (zero when the page or region does not exist).
pub fn overlay_toc_lines(
    document: &mut LayoutDocument,
    page_index: usize,
    region_name: &str,
    top_offset: f64,
    lines: &[TocLineFlowable],
) -> usize {
    if lines.is_empty() {
        return 0;
    }
    let Some(page) = document.pages.get(page_index) else {
        return 0;
    };
    let page_number = page.number;
    let page_height = page.media_box.height;
    let Some(region_index) = page
        .regions
        .iter()
        .position(|region| region.name == region_name)
    else {
        return 0;
    };
    let rect = page.regions[region_index].rect;
    let character_grid = page.character_grid;
    let mut cursor = page_height - rect.y - top_offset;
    let mut added_ids: Vec<String> = Vec::new();
    let mut added_anchors: Vec<Anchor> = Vec::new();
    {
        let region = &mut document.pages[page_index].regions[region_index];
        for line in lines {
            cursor -= line.space_before();
            let (boxes, consumed) = line.emit(rect.x, cursor, rect.width);
            for box_ in boxes {
                if let PlacedBox::Text(block) = box_ {
                    let box_id = format!("pg{page_number}-{region_name}-b{}", region.items.len());
                    let (text_block, anchor) = to_psm_block(
                        &block,
                        &line.style,
                        &box_id,
                        page_number,
                        page_height,
                        character_grid,
                    );
                    region.items.push(BoxItem::TextBlock(text_block));
                    added_ids.push(box_id);
                    if let Some(anchor) = anchor {
                        added_anchors.push(anchor);
                    }
                }
            }
            cursor -= consumed;
        }
    }
    if added_ids.is_empty() {
        return 0;
    }
    let count = added_ids.len();
    document.anchors.extend(added_anchors);
    let nodes: Vec<StructChild> = added_ids
        .iter()
        .map(|id| {
            StructChild::Node(StructNode {
                id: format!("struct-{id}"),
                role: "P".to_string(),
                namespace: StructNamespace::Ssn20,
                children: vec![StructChild::BoxRef(BoxRef { box_id: id.clone() })],
                alt: None,
                actual_text: None,
                lang: None,
            })
        })
        .collect();
    let insert_at = structure_insert_index(&document.structure.children, page_number);
    document
        .structure
        .children
        .splice(insert_at..insert_at, nodes);
    for stream in &mut document.streams {
        if stream.flow != Flow::Body {
            continue;
        }
        for fragment in &mut stream.fragments {
            if fragment.page == page_number && fragment.region == region_name {
                fragment.item_range[1] = fragment.item_range[1].saturating_add(count as u32);
            }
        }
    }
    count
}

/// Position in the flat structure children list where nodes for
/// `page_number`'s body boxes belong: right after that page's existing
/// structure nodes, or after the last earlier page's nodes when the page
/// has none yet.
fn structure_insert_index(children: &[StructChild], page_number: u32) -> usize {
    let prefix = format!("struct-pg{page_number}-body-");
    if let Some(last) = children
        .iter()
        .rposition(|child| matches!(child, StructChild::Node(node) if node.id.starts_with(&prefix)))
    {
        return last + 1;
    }
    let mut index = 0;
    for (position, child) in children.iter().enumerate() {
        let StructChild::Node(node) = child else {
            continue;
        };
        let Some(rest) = node.id.strip_prefix("struct-pg") else {
            continue;
        };
        let Some(page) = rest
            .split('-')
            .next()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        if page <= page_number {
            index = position + 1;
        }
    }
    index
}

/// Collects resolved target page numbers from content anchors, heading
/// ids and named `generated.targets` entries (first page wins).
fn resolved_target_pages(
    document: &LayoutDocument,
    headings: &[HeadingEntry],
    generated: Option<&crate::layoutspec::Generated>,
) -> BTreeMap<String, u32> {
    let mut targets = BTreeMap::new();
    for anchor in &document.anchors {
        if !anchor.source.node.is_empty() {
            targets
                .entry(anchor.source.node.clone())
                .or_insert(anchor.page);
        }
    }
    for heading in headings {
        if let Some(id) = &heading.id {
            targets.entry(id.clone()).or_insert(heading.page_number);
        }
    }
    for (name, page) in crate::resolver::resolve_named_targets(generated, headings) {
        targets.entry(name).or_insert(page);
    }
    targets
}

/// One page master's geometry: the base geometry plus its CSS page
/// selector pseudo masters (`<name>:left`, `<name>:right`,
/// `<name>:nth(n)`, `<name>:blank`, `<name>:first`). The cascade is base,
/// parity, `:nth(n)`, `:blank`, `:first` — later keys win.
struct PageGeometrySet {
    base: PageGeometry,
    pseudo: BTreeMap<String, PageGeometry>,
}

impl PageGeometrySet {
    /// Resolves the geometry for `page_number`. `blank` marks a page that
    /// ends up with no content (e.g. inserted by `force-page-count`), which
    /// selects a `:blank` master when one exists. `first` marks the first
    /// page of an XSL-FO page sequence (`page-position="first"`).
    fn for_page_with_blank(&self, page_number: u32, blank: bool, first: bool) -> &PageGeometry {
        let mut chosen = &self.base;
        let parity = if page_number.is_multiple_of(2) {
            "left"
        } else {
            "right"
        };
        if let Some(geometry) = self.pseudo.get(parity) {
            chosen = geometry;
        }
        if let Some(geometry) = self.pseudo.get(&format!("nth({page_number})")) {
            chosen = geometry;
        }
        if blank {
            if let Some(geometry) = self.pseudo.get("blank") {
                chosen = geometry;
            }
        }
        if first || page_number == 1 {
            if let Some(geometry) = self.pseudo.get("first") {
                chosen = geometry;
            }
        }
        chosen
    }
}

/// Per-page geometry: the base page master's set (the caller-supplied
/// `page_master_name`) plus every named page master's set found in
/// `layout_spec.page_masters` (`@page chapter`, `@page chapter:left`, ...).
/// A page selects a named set through the flow's active CSS named page
/// (`page: <name>`); within the selected set the pseudo-class cascade
/// resolves the geometry.
struct PageGeometries {
    base_name: String,
    base: PageGeometrySet,
    named: BTreeMap<String, PageGeometrySet>,
    /// `region-before` / `region-after` region names (flow names) per
    /// page-master key, used to select the matching `fo:static-content`.
    region_names: BTreeMap<String, (Option<String>, Option<String>)>,
}

impl PageGeometries {
    fn new(master: &PageMaster, page_master_name: &str, layout_spec: Option<&LayoutSpec>) -> Self {
        let base_geometry = master.geometry(page_master_name);
        let mut pseudo = BTreeMap::new();
        let mut named_bases: BTreeMap<String, PageGeometry> = BTreeMap::new();
        let mut named_pseudo: BTreeMap<String, BTreeMap<String, PageGeometry>> = BTreeMap::new();
        let mut region_names: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
        let region_names_of = |page_master: &PageMaster| {
            (
                page_master
                    .regions
                    .get("before")
                    .map(|region| region.name.clone()),
                page_master
                    .regions
                    .get("after")
                    .map(|region| region.name.clone()),
            )
        };
        region_names.insert(page_master_name.to_string(), region_names_of(master));
        if let Some(spec) = layout_spec {
            for (key, page_master) in &spec.page_masters {
                region_names.insert(key.clone(), region_names_of(page_master));
                let (name, pseudo_class) = match key.split_once(':') {
                    Some((name, rest)) => (name, Some(rest)),
                    None => (key.as_str(), None),
                };
                if name == page_master_name {
                    if let Some(pseudo_class) = pseudo_class {
                        pseudo.insert(pseudo_class.to_string(), page_master.geometry(key));
                    }
                    continue;
                }
                match pseudo_class {
                    None => {
                        named_bases.insert(name.to_string(), page_master.geometry(key));
                    }
                    Some(rest) => {
                        named_pseudo
                            .entry(name.to_string())
                            .or_default()
                            .insert(rest.to_string(), page_master.geometry(key));
                    }
                }
            }
        }
        let mut named: BTreeMap<String, PageGeometrySet> = BTreeMap::new();
        for (name, base) in named_bases {
            let pseudo = named_pseudo.remove(&name).unwrap_or_default();
            named.insert(name, PageGeometrySet { base, pseudo });
        }
        for (name, pseudo) in named_pseudo {
            named.insert(
                name,
                PageGeometrySet {
                    base: base_geometry.clone(),
                    pseudo,
                },
            );
        }
        Self {
            base_name: page_master_name.to_string(),
            base: PageGeometrySet {
                base: base_geometry,
                pseudo,
            },
            named,
            region_names,
        }
    }

    /// Whether `name` resolves to a known page master: the base master or
    /// a named master declared in the layout spec.
    fn has_named(&self, name: &str) -> bool {
        name == self.base_name || self.named.contains_key(name)
    }

    /// The geometry set for the named page `page_name`; `None` selects the
    /// base master, and unknown names fall back to the base master.
    fn set(&self, page_name: Option<&str>) -> &PageGeometrySet {
        match page_name {
            Some(name) if name != self.base_name => self.named.get(name).unwrap_or(&self.base),
            _ => &self.base,
        }
    }

    /// Resolves the geometry for `page_number` on the named page
    /// `page_name` (`None` = base master), applying the pseudo-class
    /// cascade within that named master.
    fn for_page_named(
        &self,
        page_name: Option<&str>,
        page_number: u32,
        blank: bool,
        first: bool,
    ) -> &PageGeometry {
        self.set(page_name)
            .for_page_with_blank(page_number, blank, first)
    }

    /// Region names (`region-before`, `region-after`) for the page master
    /// selected for `page_number`. Returns `None` when region metadata was
    /// not compiled for that master.
    fn furniture_regions(
        &self,
        page_name: Option<&str>,
        page_number: u32,
        blank: bool,
        first: bool,
    ) -> Option<(Option<String>, Option<String>)> {
        let geometry = self.for_page_named(page_name, page_number, blank, first);
        self.region_names.get(&geometry.page_master).cloned()
    }
}

/// Active multi-column body flow: the page's resolved column geometry,
/// the vertical strip every column spans (the body, shrunk by footnote
/// reservations on this page) and the index of the active column.
struct ColumnFlow {
    geometry: ColumnGeometry,
    area: Rect,
    index: u32,
}

impl ColumnFlow {
    fn new(geometry: ColumnGeometry, body: Rect) -> Self {
        Self {
            geometry,
            area: body,
            index: 0,
        }
    }

    /// Rectangle of the active column in PDF (bottom-left) coordinates.
    fn column_rect(&self) -> Rect {
        let offset = f64::from(self.index) * (self.geometry.width + self.geometry.gap);
        Rect {
            x: self.area.x + offset,
            y: self.area.y,
            width: self.geometry.width,
            height: self.area.height,
        }
    }

    /// Advances to the next column; `false` when the active column is the
    /// last one on the page.
    fn advance(&mut self) -> bool {
        if self.index + 1 >= self.geometry.count {
            return false;
        }
        self.index += 1;
        true
    }
}

/// Page-flow state for one layout pass: the current page builder, the
/// finished pages, the body geometry and the active page sequence.
struct PagedState<'a> {
    pages: Vec<PageBuilder>,
    current: PageBuilder,
    page_number: u32,
    page_top: f64,
    body: Rect,
    /// Usable body region for flow on the current page. It starts as
    /// `body` and shrinks horizontally as vertical text blocks claim a
    /// strip along their block axis; a fresh page restores it.
    flow_body: Rect,
    page_height: f64,
    sequence: SequenceState,
    character_grid: Option<CharacterGrid>,
    options: LayoutOptions,
    geometries: &'a PageGeometries,
    /// Multi-column body flow for the active page, when its page master
    /// declares more than one body column and the document flows
    /// horizontally.
    columns: Option<ColumnFlow>,
    /// Whether `PageMaster::columns` divides the body into columns for
    /// this layout pass (false for vertical-writing documents).
    columns_enabled: bool,
    /// True at the top of a new column: the next flowable placed there
    /// drops its space-before, the same way a fresh page does.
    column_top: bool,
    /// Active named page master (CSS `page: <name>`); `None` selects the
    /// base page master.
    page_name: Option<String>,
    /// Lifted `position: running(<name>)` flowables in document order.
    running: Vec<RunningElementAssignment>,
    /// True while the current page is the first page of its page sequence
    /// (`page-position="first"` pseudo master).
    sequence_first_page: bool,
}

/// A `position: running(<name>)` flowable lifted out of the body flow: its
/// text registers on `page` and feeds `content: element(<name>)` margin
/// boxes on that page and following pages.
struct RunningElementAssignment {
    page: u32,
    name: String,
    text: String,
}

impl<'a> PagedState<'a> {
    fn new(
        geometries: &'a PageGeometries,
        character_grid: Option<CharacterGrid>,
        options: LayoutOptions,
        columns_enabled: bool,
    ) -> Self {
        let (body, page_height, columns) = {
            let geometry = geometries.for_page_named(None, 1, false, false);
            let body = *geometry.body().expect("body region");
            (
                body,
                geometry.media_box.height,
                columns_enabled
                    .then(|| geometry.columns.clone())
                    .flatten()
                    .map(|columns| ColumnFlow::new(columns, body)),
            )
        };
        let page_top = body.y + body.height;
        let sequence = SequenceState::default();
        let mut current = PageBuilder::new(1, page_top);
        current.character_grid = character_grid;
        sequence.apply(&mut current, None);
        let flow_body = columns.as_ref().map_or(body, ColumnFlow::column_rect);
        Self {
            pages: Vec::new(),
            current,
            page_number: 1,
            page_top,
            body,
            flow_body,
            page_height,
            sequence,
            character_grid,
            options,
            geometries,
            columns,
            columns_enabled,
            column_top: false,
            page_name: None,
            running: Vec::new(),
            sequence_first_page: false,
        }
    }

    fn open_page(&mut self) {
        self.page_number += 1;
        self.sequence_first_page = false;
        let (body, page_height, columns) = self.named_page_geometry();
        self.body = body;
        self.page_height = page_height;
        self.page_top = body.y + body.height;
        let mut next = PageBuilder::new(self.page_number, self.page_top);
        next.character_grid = self.character_grid;
        next.discard_leading_space = true;
        next.page_name = self.page_name.clone();
        let furniture = self.geometries.furniture_regions(
            self.page_name.as_deref(),
            self.page_number,
            false,
            self.sequence_first_page,
        );
        self.sequence.apply(&mut next, furniture);
        let previous = std::mem::replace(&mut self.current, next);
        self.pages.push(previous);
        self.columns = columns;
        self.column_top = false;
        self.flow_body = self
            .columns
            .as_ref()
            .map_or(self.body, ColumnFlow::column_rect);
    }

    /// Body rect, media-box height and column flow for the active page
    /// number on the active named page.
    fn named_page_geometry(&self) -> (Rect, f64, Option<ColumnFlow>) {
        let geometry = self.geometries.for_page_named(
            self.page_name.as_deref(),
            self.page_number,
            false,
            self.sequence_first_page,
        );
        let body = *geometry.body().expect("body region");
        let columns = self
            .columns_enabled
            .then(|| geometry.columns.clone())
            .flatten()
            .map(|columns| ColumnFlow::new(columns, body));
        (body, geometry.media_box.height, columns)
    }

    /// Recomputes the active page geometry after the page number or named
    /// page master changed on a fresh page.
    fn refresh_page_geometry(&mut self) {
        let (body, page_height, columns) = self.named_page_geometry();
        self.body = body;
        self.page_height = page_height;
        self.page_top = body.y + body.height;
        self.columns = columns;
        self.column_top = false;
        self.flow_body = self
            .columns
            .as_ref()
            .map_or(self.body, ColumnFlow::column_rect);
        self.current.page_name = self.page_name.clone();
        self.current.number = self.page_number;
        self.current.cursor = self.page_top;
        self.current.previous_space_after = 0.0;
        self.current.fresh = true;
    }

    /// Switches the active named page (CSS `page: <name>`). A page that
    /// already carries content is closed and the next page opens with the
    /// named master; an empty page adopts the new master in place so no
    /// blank page is inserted. Unknown names record `ARO-ENGINE-006` and
    /// keep the base master geometry.
    fn switch_named_page(&mut self, name: &str) {
        if !self.geometries.has_named(name) {
            let page = self.page_number;
            let mut extra = serde_json::Map::new();
            extra.insert(
                "page".to_string(),
                serde_json::Value::String(name.to_string()),
            );
            push_diagnostic(
                &mut self.current.diagnostics,
                "ARO-ENGINE-006",
                Severity::Warning,
                DiagnosticStage::Engine,
                Some(page),
                format!("unknown named page `{name}`; using the base page master"),
                extra,
            );
        }
        self.page_name = Some(name.to_string());
        if self.current.items.is_empty() {
            let (body, page_height, columns) = self.named_page_geometry();
            self.body = body;
            self.page_height = page_height;
            self.page_top = body.y + body.height;
            self.columns = columns;
            self.column_top = false;
            self.flow_body = self
                .columns
                .as_ref()
                .map_or(self.body, ColumnFlow::column_rect);
            self.current.page_name = Some(name.to_string());
            self.current.cursor = self.page_top;
            self.current.previous_space_after = 0.0;
            self.current.fresh = true;
            let furniture = self.geometries.furniture_regions(
                self.page_name.as_deref(),
                self.page_number,
                false,
                self.sequence_first_page,
            );
            self.sequence.apply(&mut self.current, furniture);
        } else {
            self.open_page();
        }
    }

    /// Opens the next flow frame: the next column on the current page when
    /// the body is divided into columns and a column remains, otherwise a
    /// new page. Returns `true` when the page changed.
    fn next_frame(&mut self) -> bool {
        if let Some(columns) = self.columns.as_mut() {
            if columns.advance() {
                self.flow_body = columns.column_rect();
                self.current.cursor = self.flow_body.y + self.flow_body.height;
                self.current.previous_space_after = 0.0;
                self.column_top = true;
                return false;
            }
        }
        self.open_page();
        true
    }

    /// Whether the next flowable placed here sits at the top of a flow
    /// frame: a fresh page or a column opened by [`PagedState::next_frame`].
    fn at_frame_top(&self) -> bool {
        self.current.fresh || self.column_top
    }

    /// Whether the next flowable placed here drops its space-before: the
    /// page master requested it for opened pages and the position is the
    /// top of a frame.
    fn discards_leading_space(&self) -> bool {
        self.at_frame_top() && self.current.discard_leading_space
    }

    /// Switches the active page sequence: opens a new page when the
    /// current page already has content, then applies the new role and
    /// header/footer state to the fresh (or current) page.
    fn apply_sequence(&mut self, sequence: &PageSequenceStart) {
        // Enforce the previous sequence's force-page-count: end-on-even /
        // end-on-odd insert a blank page when the last content page has the
        // wrong parity, so the next sequence starts after that blank page.
        if let Some(force) = self.sequence.force_page_count.as_deref() {
            let last_content_page = if self.current.fresh && self.current.items.is_empty() {
                self.page_number.saturating_sub(1).max(1)
            } else {
                self.page_number
            };
            let want_even = matches!(force, "end-on-even" | "even");
            let want_odd = matches!(force, "end-on-odd" | "odd");
            let parity_ok = (!want_even || last_content_page % 2 == 0)
                && (!want_odd || last_content_page % 2 == 1);
            if (want_even || want_odd) && !parity_ok {
                if !(self.current.fresh && self.current.items.is_empty()) {
                    self.open_page();
                }
                self.open_page();
            }
        }
        self.sequence = SequenceState {
            role: sequence.role.clone(),
            header_template: sequence.header_template.clone(),
            footer_template: sequence.footer_template.clone(),
            header_align: sequence.header_align,
            footer_align: sequence.footer_align,
            title_template: sequence.title_template.clone(),
            force_page_count: sequence.force_page_count.clone(),
            page_number_format: sequence.page_number_format.clone(),
            static_content: sequence.static_content.clone(),
            static_furniture: sequence.static_furniture.clone(),
        };
        let role = sequence.role.clone();
        let role_known = self.geometries.has_named(&role);
        if !(self.current.fresh && self.current.items.is_empty()) {
            self.open_page();
        }
        self.page_name = if role_known { Some(role) } else { None };
        if let Some(initial) = sequence.initial_page_number {
            self.page_number = initial;
            self.current.number = initial;
        }
        self.sequence_first_page = true;
        self.refresh_page_geometry();
        let furniture = self.geometries.furniture_regions(
            self.page_name.as_deref(),
            self.page_number,
            false,
            self.sequence_first_page,
        );
        let state = self.sequence.clone();
        state.apply(&mut self.current, furniture);
        self.current.discard_leading_space = true;
        self.current.previous_space_after = 0.0;
    }

    fn into_pages(mut self) -> (Vec<PageBuilder>, Vec<RunningElementAssignment>) {
        if !(self.current.fresh && self.current.items.is_empty() && !self.pages.is_empty()) {
            self.pages.push(self.current);
        }
        (self.pages, self.running)
    }

    /// Registers a running element (`position: running(<name>)` flowable)
    /// on the current page.
    fn register_running_element(&mut self, name: &str, text: String) {
        let page = self.page_number;
        self.running.push(RunningElementAssignment {
            page,
            name: name.to_string(),
            text,
        });
    }

    /// Keep-together: an atomic flowable taller than the page remainder
    /// (but not the whole page) moves intact to a fresh page.
    fn whole_move_page(&mut self, flowable: &Flowable) {
        if !flowable.keep_together() {
            return;
        }
        let natural = flowable.height(self.flow_body.width);
        let remaining = self.current.remaining(self.flow_body.y);
        if natural > remaining + 1e-9 && natural <= self.flow_body.height + 1e-9 {
            self.next_frame();
        } else if natural > self.flow_body.height + 1e-9 && flowable.splittable() {
            // The keep-together constraint cannot be honoured: no page can
            // hold the whole flowable, so the engine relaxes it and splits.
            let page = self.current.number;
            let kind = flowable_kind(flowable);
            let mut extra = serde_json::Map::new();
            extra.insert(
                "flowable".to_string(),
                serde_json::Value::String(kind.to_string()),
            );
            extra.insert(
                "region".to_string(),
                serde_json::Value::String("body".to_string()),
            );
            push_diagnostic(
                &mut self.current.diagnostics,
                "ARO-ENGINE-003",
                Severity::Warning,
                DiagnosticStage::Engine,
                Some(page),
                format!(
                    "keep constraint relaxed to make progress: keep-together {kind} is taller than the destination region"
                ),
                extra,
            );
        }
    }

    /// Keep-with-next: the keep chain — consecutive keep-with-next
    /// flowables plus the next flowable's minimum height — moves to a
    /// fresh page when it would not fit the remainder. The chain stops
    /// at the first non-keep-with-next flowable.
    fn keep_with_next_page(&mut self, flowable: &Flowable, next_flowables: &[Flowable]) {
        if !flowable.keep_with_next() || next_flowables.is_empty() {
            return;
        }
        let width = self.flow_body.width;
        let mut chain_h = flowable.height(width);
        let remaining = self.current.remaining(self.flow_body.y);
        if chain_h > remaining + 1e-9 {
            if chain_h > self.flow_body.height + 1e-9 {
                self.record_keep_relaxed(flowable, "keep-with-next");
            }
            return;
        }
        for next_flowable in next_flowables {
            chain_h += if next_flowable.keep_with_next() {
                next_flowable.height(width)
            } else {
                next_flowable.min_keep_height(width)
            };
            if chain_h > remaining + 1e-9 {
                if chain_h > self.flow_body.height + 1e-9 {
                    // No frame can hold the whole chain: the constraint is
                    // relaxed. Moving to another fresh frame cannot help.
                    self.record_keep_relaxed(flowable, "keep-with-next");
                    if self.at_frame_top() {
                        return;
                    }
                }
                self.next_frame();
                return;
            }
            if !next_flowable.keep_with_next() {
                break;
            }
        }
    }

    fn record_keep_relaxed(&mut self, flowable: &Flowable, constraint: &str) {
        let page = self.current.number;
        let kind = flowable_kind(flowable);
        let mut extra = serde_json::Map::new();
        extra.insert(
            "flowable".to_string(),
            serde_json::Value::String(kind.to_string()),
        );
        extra.insert(
            "region".to_string(),
            serde_json::Value::String("body".to_string()),
        );
        extra.insert(
            "constraint".to_string(),
            serde_json::Value::String(constraint.to_string()),
        );
        push_diagnostic(
            &mut self.current.diagnostics,
            "ARO-ENGINE-003",
            Severity::Warning,
            DiagnosticStage::Engine,
            Some(page),
            format!("keep constraint relaxed to make progress: {constraint} chain for {kind} cannot fit a page"),
            extra,
        );
    }

    /// Places `flowable` on the current page, splitting or moving it as
    /// needed. `moved_page` marks a retry on a fresh page after a split
    /// produced no head, so an oversized chunk overflows instead of
    /// looping.
    fn place(&mut self, flowable: &Flowable, moved_page: bool) {
        if self.flow_body.width <= 1e-9 && !self.current.fresh {
            self.open_page();
        }
        // Mirror Ruby `Engine::Paged#layout`'s `frame.full?` check
        // (`remaining_height <= 0.5`): a full page opens a fresh page
        // before the next flowable is measured or split.
        if self.current.remaining(self.flow_body.y) <= 0.5 && !self.current.items.is_empty() {
            self.next_frame();
        }
        if let Some(text) = vertical_text(flowable) {
            self.place_vertical(flowable, text);
            return;
        }
        let width = self.flow_body.width;
        let natural = flowable.height(width);
        let remaining = self.current.remaining(self.flow_body.y);

        if natural <= remaining + 1e-9 {
            self.emit_checked(flowable, "ARO-ENGINE-001");
            return;
        }
        if !flowable.splittable() {
            if self.at_frame_top() {
                self.emit_checked(flowable, "ARO-ENGINE-002");
                return;
            }
            self.next_frame();
            let adjusted;
            let next = if self.discards_leading_space() {
                adjusted = flowable.without_space_before();
                &adjusted
            } else {
                flowable
            };
            self.place(next, moved_page);
            return;
        }
        let (head, tail) = flowable.split(width, remaining);
        if let Some(head) = head {
            self.emit_split_head(&head);
            if let Some(tail) = tail {
                if !self.options.retry_split_tail {
                    if self.next_frame() {
                        self.current.continues_from_previous = true;
                    }
                    self.place(&tail, true);
                } else {
                    // Ruby queues the split tail in `pending` and retries it on
                    // the same page. Retry here only when the tail (or the first
                    // chunk a split of it would produce) is drawn inside the
                    // remaining region; otherwise move the tail to a fresh page
                    // as a normal split remainder would. List tails split by
                    // whole items, so a list item that does not fit moves to
                    // the next page instead of overflowing the margin.
                    let tail_remaining = self.current.remaining(self.flow_body.y);
                    if matches!(tail, Flowable::List(_))
                        && !tail_fits_remaining(&tail, width, tail_remaining)
                    {
                        if self.next_frame() {
                            self.current.continues_from_previous = true;
                        }
                        self.place(&tail, false);
                    } else {
                        let page_number = self.page_number;
                        self.place(&tail, false);
                        if self.page_number != page_number {
                            self.current.continues_from_previous = true;
                        }
                    }
                }
            }
            return;
        }
        if moved_page || self.at_frame_top() {
            // Already on a fresh frame and still no fitting head. If the
            // flowable is a group whose leading part is an unsplittable
            // piece taller than the page, emit that piece overflowing and
            // keep the remainder for following pages instead of dumping
            // the whole group onto one page.
            if let Some((first, rest)) = peel_leading_unsplittable(flowable) {
                self.emit_checked(&first, "ARO-ENGINE-001");
                if let Some(rest) = rest {
                    if self.next_frame() {
                        self.current.continues_from_previous = true;
                    }
                    self.place(&rest, true);
                }
            } else {
                // Draw the flowable overflowing rather than looping.
                self.emit_checked(flowable, "ARO-ENGINE-001");
            }
            return;
        }
        // The flowable's first chunk does not fit the remainder; retry
        // on a fresh frame where it can split properly.
        self.next_frame();
        let adjusted;
        let next = if self.discards_leading_space() {
            adjusted = flowable.without_space_before();
            &adjusted
        } else {
            flowable
        };
        self.place(next, true);
    }

    /// Places a vertical-writing text flowable. Its columns occupy the
    /// block's horizontal extent at the active body's right edge
    /// (`tb_rl`) or left edge (`tb_lr`) and the full body height; the
    /// usable body width shrinks by the emitted columns' extent for
    /// subsequent flow on the page.
    ///
    /// Columns that fit the remaining usable body width are emitted on
    /// the current page; when the laid-out columns do not fit, the
    /// remaining text is reconstructed from the columns that did not fit
    /// and continues on a fresh page at full body width, repeatedly
    /// until every column is emitted. A vertical block starts on a fresh
    /// page when the flow cursor has already moved below the body top.
    /// A column taller than the body height cannot be split: the block
    /// is emitted whole with the content-overflow diagnostic.
    fn place_vertical(&mut self, flowable: &Flowable, text: &TextFlowable) {
        if self.current.remaining(self.flow_body.y) + 1e-9 < self.flow_body.height {
            self.open_page();
        }
        let mut remaining_text = text.clone();
        let mut continued = false;
        loop {
            let layout = vertical_layout_for(&remaining_text, self.flow_body.height);
            if layout.columns.is_empty() {
                // Nothing to lay out: mirror the empty-emission path so the
                // flow state matches the non-splitting behaviour.
                self.emit_vertical_chunk(flowable, &remaining_text.style, &layout, None);
                return;
            }
            if vertical_column_overflow(&layout).is_some() {
                // A single column is taller than a full body: cannot split
                // inside a column, so emit the block overflowing.
                let anchor = remaining_text.anchor_id.as_deref();
                self.emit_vertical_chunk(flowable, &remaining_text.style, &layout, anchor);
                self.shrink_flow_body(remaining_text.style.writing_mode, layout.width);
                return;
            }
            let fit = vertical_columns_that_fit(&layout, self.flow_body.width);
            if fit == 0 {
                if !self.current.fresh {
                    // The usable width on this page is already consumed
                    // (e.g. by earlier vertical blocks): retry fresh.
                    self.open_page();
                    if continued {
                        self.current.continues_from_previous = true;
                    }
                    continue;
                }
                // Not even one column fits the body width: emit overflowing.
                let anchor = remaining_text.anchor_id.as_deref();
                self.emit_vertical_chunk(flowable, &remaining_text.style, &layout, anchor);
                self.shrink_flow_body(remaining_text.style.writing_mode, layout.width);
                return;
            }
            let anchor = remaining_text.anchor_id.as_deref();
            if fit >= layout.columns.len() {
                self.emit_vertical_chunk(flowable, &remaining_text.style, &layout, anchor);
                self.shrink_flow_body(remaining_text.style.writing_mode, layout.width);
                return;
            }
            // Emit the columns that fit on this page (logical reading
            // order: right-to-left for `tb_rl`, left-to-right for
            // `tb_lr`) and carry the rest to the next page.
            let head = layout.column_slice(0, fit);
            self.emit_vertical_chunk(flowable, &remaining_text.style, &head, anchor);
            self.shrink_flow_body(remaining_text.style.writing_mode, head.width);
            let tail_runs = collect_column_runs(&layout.columns[fit..]);
            let mut tail = remaining_text.with_runs(tail_runs);
            tail.anchor_id = None;
            self.open_page();
            self.current.continues_from_previous = true;
            continued = true;
            remaining_text = tail;
        }
    }

    /// Emits a pre-laid-out vertical chunk using the same page-state and
    /// overflow-diagnostic path as [`PagedState::emit_checked`].
    fn emit_vertical_chunk(
        &mut self,
        flowable: &Flowable,
        style: &TextStyle,
        layout: &VerticalLayout,
        anchor_id: Option<&str>,
    ) {
        let overlap = if self.current.fresh {
            0.0
        } else {
            margin_overlap(self.current.previous_space_after, flowable.space_before())
        };
        let y = self.current.cursor + overlap;
        let start = self.current.items.len();
        let body = self.flow_body;
        let context = EmitContext {
            body: &body,
            page_height: self.page_height,
        };
        emit_vertical_layout(
            &mut self.current,
            layout,
            style,
            anchor_id,
            body.x,
            y,
            body.width,
            context,
        );
        // A vertical block consumes no vertical flow height (mirroring
        // `emit_into` with a consumed height of zero).
        self.current.cursor += overlap;
        self.current.previous_space_after = flowable.space_after();
        self.current.fresh = false;
        self.record_emitted_overflow(start, flowable, "ARO-ENGINE-001");
    }

    /// Shrinks the usable body width by `consumed_width` columns: for
    /// `tb_lr` the left edge moves right, for `tb_rl` the right edge
    /// moves left.
    /// Reserves `height` points at the bottom of the current page's flow
    /// body (a page-bottom footnote area, mirroring FOP's footnote
    /// reservation). The next page restores the full body height.
    fn reserve_bottom(&mut self, height: f64) {
        let reserved = height.min(self.flow_body.height).max(0.0);
        self.flow_body.y += reserved;
        self.flow_body.height = (self.flow_body.height - reserved).max(0.0);
        if let Some(columns) = self.columns.as_mut() {
            columns.area.y += reserved;
            columns.area.height = (columns.area.height - reserved).max(0.0);
        }
    }

    fn shrink_flow_body(&mut self, writing_mode: WritingMode, consumed_width: f64) {
        let remaining = (self.flow_body.width - consumed_width).max(0.0);
        match writing_mode {
            WritingMode::TbLr => {
                self.flow_body.x += self.flow_body.width - remaining;
                self.flow_body.width = remaining;
            }
            _ => self.flow_body.width = remaining,
        }
    }

    /// Emits `flowable` on the current page and records a diagnostic when
    /// the emitted boxes extend past the body region bottom.
    fn emit_checked(&mut self, flowable: &Flowable, code: &str) {
        let start = self.current.items.len();
        let body = self.flow_body;
        emit_into(&mut self.current, flowable, &body, self.page_height);
        self.record_emitted_overflow(start, flowable, code);
    }

    /// Emits the head chunk of a split flowable. A split head whose first
    /// line is forced onto a page that already carries content may extend
    /// into the body's bottom margin by less than a line; like Ruby's
    /// `Engine::Paged`, that pagination artifact is drawn without an
    /// overflow diagnostic. Overflow on a fresh page (a single chunk too
    /// large for the destination region) is still reported.
    fn emit_split_head(&mut self, flowable: &Flowable) {
        let start = self.current.items.len();
        let body = self.flow_body;
        emit_into(&mut self.current, flowable, &body, self.page_height);
        if start == 0 {
            self.record_emitted_overflow(start, flowable, "ARO-ENGINE-001");
        }
    }

    /// Records the content-overflow diagnostic for the boxes emitted
    /// since item index `start`, when any reach past the body bottom.
    fn record_emitted_overflow(&mut self, start: usize, flowable: &Flowable, code: &str) {
        let Some(overflow) = emitted_overflow(
            &self.current.items[start..],
            &self.flow_body,
            self.page_height,
        ) else {
            return;
        };
        let page = self.current.number;
        let kind = flowable_kind(flowable);
        let mut extra = serde_json::Map::new();
        extra.insert(
            "flowable".to_string(),
            serde_json::Value::String(kind.to_string()),
        );
        extra.insert(
            "region".to_string(),
            serde_json::Value::String("body".to_string()),
        );
        extra.insert(
            "overflow_pt".to_string(),
            serde_json::Value::from((overflow * 1000.0).round() / 1000.0),
        );
        let message = if code == "ARO-ENGINE-002" {
            format!(
                "unfragmentable content larger than the destination region: {kind} overflows by {overflow:.2}pt"
            )
        } else {
            format!("content overflow: {kind} does not fit the destination region (overflow {overflow:.2}pt)")
        };
        push_diagnostic(
            &mut self.current.diagnostics,
            code,
            Severity::Error,
            DiagnosticStage::Engine,
            Some(page),
            message,
            extra,
        );
    }
}

/// Splits a group whose leading part cannot fit even at the top of a fresh
/// frame into `(first_leaf, rest_of_group)` so the engine can emit the
/// oversized leaf overflowing on its own page and continue with the rest.
fn peel_leading_unsplittable(flowable: &Flowable) -> Option<(Flowable, Option<Flowable>)> {
    let Flowable::Group(group) = flowable else {
        return None;
    };
    let first = group.parts.first()?.clone();
    let tail_parts: Vec<Flowable> = group.parts[1..].to_vec();
    let rebuild = |parts: Vec<Flowable>| {
        if parts.is_empty() {
            None
        } else {
            Some(Flowable::Group(crate::flowables::GroupFlowable {
                parts,
                style: group.style.clone(),
                keep_together: group.keep_together,
                content_width: group.content_width,
                content_height: group.content_height,
                background_color: group.background_color.clone(),
                border_top: group.border_top.clone(),
                border_right: group.border_right.clone(),
                border_bottom: group.border_bottom.clone(),
                border_left: group.border_left.clone(),
                display_align: group.display_align.clone(),
            }))
        }
    };
    if matches!(first, Flowable::Group(_)) {
        if let Some((leaf, inner_rest)) = peel_leading_unsplittable(&first) {
            let mut rest_parts = Vec::new();
            if let Some(inner_rest) = inner_rest {
                rest_parts.push(inner_rest);
            }
            rest_parts.extend(tail_parts);
            return Some((leaf, rebuild(rest_parts)));
        }
    }
    Some((first, rebuild(tail_parts)))
}

/// Whether the remainder of a split flowable can emit a chunk on the
/// current page without drawing past the body region. A chunk's trailing
/// margin is not drawn, so its drawn extent (`height - space_after`) is
/// what must fit the remaining height.
fn tail_fits_remaining(flowable: &Flowable, width: f64, remaining: f64) -> bool {
    if remaining <= 0.5 {
        return false;
    }
    if flowable.height(width) <= remaining + 1e-9 {
        return true;
    }
    if !flowable.splittable() {
        return false;
    }
    let (head, _) = flowable.split(width, remaining);
    head.is_some_and(|head| head.height(width) - head.space_after() <= remaining + 1e-9)
}

/// The text flowable when `flowable` uses a vertical writing mode
/// (`tb_rl` / `tb_lr`).
fn vertical_text(flowable: &Flowable) -> Option<&TextFlowable> {
    match flowable {
        Flowable::Text(text) if text.style.writing_mode.vertical() => Some(text),
        Flowable::Heading(heading) if heading.style().writing_mode.vertical() => {
            Some(heading.text())
        }
        _ => None,
    }
}

/// Lays a vertical text flowable out into columns whose inline length is
/// bounded by `column_length` (the body region height), applying the
/// style's `text-orientation` and `text-combine-upright` settings.
fn vertical_layout_for(text: &TextFlowable, column_length: f64) -> VerticalLayout {
    let style = &text.style;
    let measurer = style.measurer();
    layout_vertical_with(
        &text.runs,
        &measurer,
        style.writing_mode,
        column_length,
        style.line_height(&measurer),
        style.align,
        style.line_break,
        VerticalLayoutOptions {
            text_orientation: style.text_orientation,
            combine_upright: style.combine_upright,
            text_autospace: style.text_autospace,
        },
    )
}

fn flowable_kind(flowable: &Flowable) -> &'static str {
    match flowable {
        Flowable::Text(_) => "text",
        Flowable::Heading(_) => "heading",
        Flowable::Image(_) => "image",
        Flowable::Spacer(_) => "spacer",
        Flowable::PageBreak(_) => "page_break",
        Flowable::PageSequence(_) => "page_sequence",
        Flowable::FootnoteMarker(_) => "footnote_marker",
        Flowable::List(_) => "list",
        Flowable::Note(_) => "note",
        Flowable::Group(_) => "group",
        Flowable::Figure(_) => "figure",
        Flowable::RotatedText(_) => "rotated_text",
        Flowable::PositionedBlock(_) => "positioned_block",
        Flowable::TwoColumnBlock(_) => "two_column_block",
        Flowable::Table(_) => "table",
        Flowable::TocLine(_) => "toc_line",
    }
}

fn push_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    code: &str,
    severity: Severity,
    stage: DiagnosticStage,
    page: Option<u32>,
    message: String,
    extra: serde_json::Map<String, serde_json::Value>,
) {
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(stage),
        page,
        extra,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(code, severity, message) {
        diagnostics.push(diagnostic.with_source(source));
    }
}

/// Overflow in points when the canonical (top-left, y-down) boxes reach
/// below the body region's bottom edge.
fn emitted_overflow(items: &[PageItem], body: &Rect, page_height: f64) -> Option<f64> {
    let body_bottom = page_height - body.y;
    let mut max_bottom = f64::NEG_INFINITY;
    for item in items {
        let bottom = match item {
            PageItem::Text(block) => block.rect.y + block.rect.height,
            PageItem::Image(image) => image.rect.y + image.rect.height,
            PageItem::Path(path) => match &path.rect {
                Some(rect) => rect.y + rect.height,
                None => continue,
            },
        };
        if bottom > max_bottom {
            max_bottom = bottom;
        }
    }
    if max_bottom.is_finite() && max_bottom > body_bottom + 1e-6 {
        Some(max_bottom - body_bottom)
    } else {
        None
    }
}

/// Layout context threaded through the emit path: the active body region
/// (PDF bottom-left coordinates) supplies the vertical column length and
/// horizontal edges, and the page height maps to PSM coordinates.
#[derive(Debug, Clone, Copy)]
struct EmitContext<'a> {
    body: &'a Rect,
    page_height: f64,
}

fn emit_into(page: &mut PageBuilder, flowable: &Flowable, body: &Rect, page_height: f64) {
    let overlap = if page.fresh {
        0.0
    } else {
        margin_overlap(page.previous_space_after, flowable.space_before())
    };
    let y = page.cursor + overlap;
    let context = EmitContext { body, page_height };
    let consumed = emit_at(page, flowable, body.x, y, body.width, context);
    page.cursor -= consumed - overlap;
    page.previous_space_after = flowable.space_after();
    page.fresh = false;
}

/// Emits a flowable at an explicit `(x, y, width)` position, pushing its PSM
/// items/anchors and returning the consumed height. Shared by the page loop
/// and composite flowables so child boxes render through the same path as
/// top-level ones.
fn emit_at(
    page: &mut PageBuilder,
    flowable: &Flowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let (margin_left, margin_right) = flowable.horizontal_margins();
    let x = x + margin_left;
    let width = (width - margin_left - margin_right).max(0.0);
    match flowable {
        Flowable::Text(text) => emit_text(page, text, x, y, width, context),
        Flowable::Heading(heading) => emit_text(page, heading.text(), x, y, width, context),
        Flowable::Image(image) => emit_image(page, image, x, y, width, context),
        Flowable::Spacer(spacer) => spacer.emit(x, y, width).1,
        Flowable::PageBreak(page_break) => page_break.emit(x, y, width).1,
        Flowable::PageSequence(sequence) => sequence.emit(x, y, width).1,
        Flowable::FootnoteMarker(marker) => marker.emit(x, y, width).1,
        Flowable::List(list) => emit_list(page, list, x, y, width, context),
        Flowable::Note(note) => emit_note(page, note, x, y, width, context),
        Flowable::Group(group) => {
            let inner_width = group.inner_width(width);
            let parts_h = group.stacked_parts_height(inner_width);
            let used_h = match group.content_height {
                Some(configured) => parts_h.max(configured),
                None => parts_h,
            };
            // Paint the block-container background and borders behind the
            // content, then emit the children aligned within the fixed
            // content height (`display-align`).
            let bottom = y - used_h;
            let mut paint_rect = |bottom: f64, height: f64, fill: Option<String>| {
                if height <= 0.0 || inner_width <= 0.0 {
                    return;
                }
                let rect = PlacedRect {
                    x,
                    y: bottom,
                    width: inner_width,
                    height,
                    stroke_width: 0.0,
                    stroke_color: None,
                    fill_color: fill,
                };
                let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
                page.items.push(PageItem::Path(to_psm_rect_path(
                    &rect,
                    &box_id,
                    context.page_height,
                )));
            };
            if group.background_color.is_some() {
                paint_rect(bottom, used_h, group.background_color.clone());
            }
            if let Some(side) = &group.border_top {
                paint_rect(y - side.width, side.width, Some(side.color.clone()));
            }
            if let Some(side) = &group.border_bottom {
                paint_rect(bottom, side.width, Some(side.color.clone()));
            }
            if let Some(side) = &group.border_left {
                if used_h > 0.0 {
                    let rect = PlacedRect {
                        x,
                        y: bottom,
                        width: side.width,
                        height: used_h,
                        stroke_width: 0.0,
                        stroke_color: None,
                        fill_color: Some(side.color.clone()),
                    };
                    let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
                    page.items.push(PageItem::Path(to_psm_rect_path(
                        &rect,
                        &box_id,
                        context.page_height,
                    )));
                }
            }
            if let Some(side) = &group.border_right {
                if used_h > 0.0 {
                    let rect = PlacedRect {
                        x: x + inner_width - side.width,
                        y: bottom,
                        width: side.width,
                        height: used_h,
                        stroke_width: 0.0,
                        stroke_color: None,
                        fill_color: Some(side.color.clone()),
                    };
                    let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
                    page.items.push(PageItem::Path(to_psm_rect_path(
                        &rect,
                        &box_id,
                        context.page_height,
                    )));
                }
            }
            let slack = (used_h - parts_h).max(0.0);
            let offset = match group.display_align.as_deref() {
                Some("after") => slack,
                Some("center") => slack / 2.0,
                _ => 0.0,
            };
            let mut consumed =
                offset + emit_group(page, &group.parts, x, y - offset, inner_width, context);
            if let Some(configured) = group.content_height {
                consumed = consumed.max(configured);
            }
            consumed
        }
        Flowable::Figure(figure) => emit_group(page, figure.parts(), x, y, width, context),
        Flowable::RotatedText(rotated) => emit_rotated(page, rotated, x, y, context),
        Flowable::PositionedBlock(block) => emit_positioned(page, block, x, y, context),
        Flowable::TwoColumnBlock(block) => emit_two_column(page, block, x, y, width, context),
        Flowable::Table(table) => emit_table(page, table, x, y, width, context),
        Flowable::TocLine(line) => emit_toc_line(page, line, x, y, width, context),
    }
}

fn emit_text(
    page: &mut PageBuilder,
    flowable: &TextFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    if flowable.style.writing_mode.vertical() {
        return emit_vertical_text(page, flowable, x, y, width, context);
    }
    let (block, consumed) = flowable.emit(x, y, width);
    if let Some(block) = block {
        emit_placed_text(page, &block, &flowable.style, context.page_height);
    } else if let Some(anchor_id) = flowable.anchor_id.as_deref() {
        // An empty anchored flowable still records its page target so
        // `fo:page-number-citation` can resolve against it.
        let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
        let top_y = context.page_height - y;
        page.items.push(PageItem::Text(crate::psm::TextBlock {
            id: box_id.clone(),
            role: None,
            rect: Rect {
                x,
                y: top_y,
                width: 0.0,
                height: 0.0,
            },
            lines: Vec::new(),
            style: Some(style_from_text_style(&flowable.style)),
            character_grid: page.character_grid,
            layer: None,
        }));
        page.anchors.push(crate::psm::Anchor {
            id: Some(format!("anchor-{box_id}")),
            source: crate::psm::AnchorSource {
                node: anchor_id.to_string(),
                offset_range: [0, 0],
            },
            page: page.number,
            box_id,
            glyph_range: Some([0, 0]),
            kind: crate::psm::AnchorKind::Structure,
        });
    }
    consumed
}

/// Emits a vertical-writing text flowable as a PSM [`TextBlock`] whose
/// lines are columns: `tb_rl` columns progress from the region's right
/// edge leftwards and `tb_lr` from the left edge rightwards. The block
/// spans the full body height and consumes no vertical flow cursor (its
/// flow extent is along the horizontal block axis).
fn emit_vertical_text(
    page: &mut PageBuilder,
    flowable: &TextFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let layout = vertical_layout_for(flowable, context.body.height);
    emit_vertical_layout(
        page,
        &layout,
        &flowable.style,
        flowable.anchor_id.as_deref(),
        x,
        y,
        width,
        context,
    )
}

/// Emits a pre-laid-out vertical [`VerticalLayout`] as a PSM
/// [`TextBlock`] at `(x, y)` with the available `width`: `tb_rl` columns
/// are anchored at the region's right edge and `tb_lr` columns at its
/// left edge. Records the content-overflow diagnostic when the columns
/// exceed `width` or a column exceeds the layout's column length.
#[allow(clippy::too_many_arguments)]
fn emit_vertical_layout(
    page: &mut PageBuilder,
    layout: &VerticalLayout,
    style: &TextStyle,
    anchor_id: Option<&str>,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    if layout.columns.is_empty() {
        return 0.0;
    }
    let width_overflow = (layout.width - width).max(0.0);
    let column_overflow = vertical_column_overflow(layout).unwrap_or(0.0);
    let overflow = width_overflow.max(column_overflow);
    if overflow > 1e-6 {
        report_vertical_overflow(page, overflow);
    }
    let block_x = match style.writing_mode {
        WritingMode::TbLr => x,
        _ => x + width - layout.width,
    };
    let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
    let (text_block, anchor) = to_psm_vertical_block(
        layout,
        style,
        &box_id,
        block_x,
        y,
        anchor_id,
        page.number,
        context.page_height,
        page.character_grid,
    );
    page.items.push(PageItem::Text(text_block));
    if let Some(anchor) = anchor {
        page.anchors.push(anchor);
    }
    0.0
}

/// Overflow in points when any column is taller than the layout's column
/// length (the body height). A single column taller than a full body
/// cannot be split across pages.
fn vertical_column_overflow(layout: &VerticalLayout) -> Option<f64> {
    if layout.columns.is_empty() {
        return None;
    }
    let longest = layout
        .columns
        .iter()
        .map(|column| column.line.width)
        .fold(0.0_f64, f64::max);
    (longest > layout.height + 1e-6).then_some(longest - layout.height)
}

/// Number of leading columns of `layout` (logical reading order) that fit
/// within `available_width` along the horizontal block axis.
fn vertical_columns_that_fit(layout: &VerticalLayout, available_width: f64) -> usize {
    let mut used = 0.0;
    let mut count = 0;
    for column in &layout.columns {
        if used + column.width > available_width + 1e-6 {
            break;
        }
        used += column.width;
        count += 1;
    }
    count
}

/// Records `ARO-ENGINE-001` when a vertical text block's columns extend
/// past the available body width or a column extends past the body height.
fn report_vertical_overflow(page: &mut PageBuilder, overflow: f64) {
    let mut extra = serde_json::Map::new();
    extra.insert(
        "flowable".to_string(),
        serde_json::Value::String("text".to_string()),
    );
    extra.insert(
        "region".to_string(),
        serde_json::Value::String("body".to_string()),
    );
    extra.insert(
        "overflow_pt".to_string(),
        serde_json::Value::from((overflow * 1000.0).round() / 1000.0),
    );
    push_diagnostic(
        &mut page.diagnostics,
        "ARO-ENGINE-001",
        Severity::Error,
        DiagnosticStage::Engine,
        Some(page.number),
        format!(
            "content overflow: vertical text does not fit the destination region (overflow {overflow:.2}pt)"
        ),
        extra,
    );
}

fn emit_placed_text(
    page: &mut PageBuilder,
    block: &PlacedTextBlock,
    style: &TextStyle,
    page_height: f64,
) {
    let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
    let (text_block, anchor) = to_psm_block(
        block,
        style,
        &box_id,
        page.number,
        page_height,
        page.character_grid,
    );
    page.items.push(PageItem::Text(text_block));
    if let Some(anchor) = anchor {
        page.anchors.push(anchor);
    }
}

fn emit_toc_line(
    page: &mut PageBuilder,
    line: &TocLineFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let (boxes, consumed) = line.emit(x, y, width);
    for box_ in boxes {
        if let PlacedBox::Text(block) = box_ {
            emit_placed_text(page, &block, &line.style, context.page_height);
        }
    }
    consumed
}

fn emit_image(
    page: &mut PageBuilder,
    image: &ImageFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let (boxes, consumed) = image.emit(x, y, width);
    for box_ in boxes {
        if let PlacedBox::Image(placed) = box_ {
            let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
            let rect = Rect {
                x: placed.x,
                y: context.page_height - (placed.y + placed.height),
                width: placed.width,
                height: placed.height,
            };
            page.items.push(PageItem::Image(Image {
                id: box_id,
                role: None,
                rect,
                image: ImageRef {
                    resource: placed.src,
                    alt: placed.alt,
                    width: None,
                    height: None,
                },
                style: None,
            }));
        }
    }
    consumed
}

fn emit_list(
    page: &mut PageBuilder,
    list: &ListFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let mut cursor = y - list.space_before();
    let mut consumed = list.space_before();
    let marker_x = x + list.marker_indent;
    let body_x = x + list.marker_indent + list.marker_width + list.body_indent;
    let body_width = list.body_width(width);

    for (idx, item) in list.items.iter().enumerate() {
        let marker_y = cursor - crate::flowables::list_marker_baseline_offset(list, item);
        match &item.marker {
            ListMarker::Default => {
                let marker = list.default_marker(idx);
                if !marker.is_empty() {
                    let marker_flowable = list.marker_flowable(marker);
                    emit_text(page, &marker_flowable, marker_x, marker_y, width, context);
                }
            }
            ListMarker::Text(marker) => {
                if !marker.is_empty() {
                    let marker_flowable = list.marker_flowable(marker.clone());
                    emit_text(page, &marker_flowable, marker_x, marker_y, width, context);
                }
            }
            ListMarker::Flowable(marker) => {
                emit_at(page, marker, marker_x, marker_y, width, context);
            }
        }

        let count = item.body.len();
        let mut cursor_body = cursor - item.space_before;
        let mut item_h = item.space_before;
        let mut previous_space_after = 0.0;
        for (index, flowable) in item.body.iter().enumerate() {
            let overlap = if index == 0 {
                0.0
            } else {
                margin_overlap(previous_space_after, flowable.space_before())
            };
            let fh = flowable.height(body_width);
            let skip_before = if index == 0 {
                flowable.space_before()
            } else {
                0.0
            };
            emit_at(
                page,
                flowable,
                body_x,
                cursor_body + overlap + skip_before,
                body_width,
                context,
            );
            let mut consumed_height = fh - overlap - skip_before;
            if index + 1 == count {
                consumed_height -= flowable.space_after();
            }
            let consumed_height = consumed_height.max(0.0);
            cursor_body -= consumed_height;
            item_h += consumed_height;
            previous_space_after = flowable.space_after();
        }
        item_h += item.space_after;
        cursor = cursor_body - item.space_after;
        if idx + 1 < list.items.len() && list.item_spacing > 0.0 {
            cursor -= list.item_spacing;
            item_h += list.item_spacing;
        }
        consumed += item_h;
    }
    consumed + list.space_after()
}

fn emit_note(
    page: &mut PageBuilder,
    note: &NoteFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let margins = note.style.margin_top + note.style.margin_bottom;
    let top = y - note.style.margin_top;
    let content = match note.label_mode {
        NoteLabelMode::Hanging => match note.hanging_list() {
            Some(list) => emit_list(page, list, x, top, width, context),
            None => 0.0,
        },
        NoteLabelMode::Block => {
            let mut consumed = 0.0;
            let mut cursor = top;
            if let Some(label) = note.block_label() {
                let label_h = emit_text(page, label, x, cursor, width, context);
                cursor -= label_h + BLOCK_LABEL_GAP;
                consumed += label_h + BLOCK_LABEL_GAP;
            }
            let indent = note.block_indent();
            for flowable in note.body() {
                let fh = emit_at(page, flowable, x + indent, cursor, width - indent, context);
                cursor -= fh;
                consumed += fh;
            }
            consumed
        }
    };
    content + margins
}

fn emit_group(
    page: &mut PageBuilder,
    parts: &[Flowable],
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let mut consumed = 0.0;
    let mut cursor = y;
    let mut previous_space_after = 0.0;
    for (index, part) in parts.iter().enumerate() {
        let overlap = if index == 0 {
            0.0
        } else {
            margin_overlap(previous_space_after, part.space_before())
        };
        let part_h = part.height(width);
        emit_at(page, part, x, cursor + overlap, width, context);
        let step = part_h - overlap;
        cursor -= step;
        consumed += step;
        previous_space_after = part.space_after();
    }
    consumed
}

fn emit_positioned(
    page: &mut PageBuilder,
    block: &crate::flowables::PositionedBlock,
    x: f64,
    _y: f64,
    context: EmitContext<'_>,
) -> f64 {
    // `top`/`left` are distances from the page's top-left corner; the
    // flow cursor plays no role in positioning.
    let page_top = context.page_height;
    let block_y = page_top - block.top - block.height_value;
    let block_x = x + block.left;
    let mut cursor = block_y + block.height_value;
    // Out-of-flow float-like content: record the item range it emitted so the
    // document can expose a `float` stream fragment for it.
    let start = page.items.len() as u32;
    for child in &block.children {
        let consumed = emit_at(page, child, block_x, cursor, block.width, context);
        cursor -= consumed;
    }
    let end = page.items.len() as u32;
    if end > start {
        page.float_ranges.push((start, end));
    }
    0.0
}

fn emit_two_column(
    page: &mut PageBuilder,
    block: &crate::flowables::TwoColumnBlock,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let left_w = width * block.left_ratio;
    let right_w = width * (1.0 - block.left_ratio);
    let right_x = x + left_w;
    let mut left_cursor = y;
    for flowable in &block.left_flowables {
        let consumed = emit_at(page, flowable, x, left_cursor, left_w, context);
        left_cursor -= consumed;
    }
    let mut right_cursor = y;
    for flowable in &block.right_flowables {
        let consumed = emit_at(page, flowable, right_x, right_cursor, right_w, context);
        right_cursor -= consumed;
    }
    (y - left_cursor).max(y - right_cursor)
}

fn emit_table(
    page: &mut PageBuilder,
    table: &TableFlowable,
    x: f64,
    y: f64,
    width: f64,
    context: EmitContext<'_>,
) -> f64 {
    let (boxes, consumed) = table.emit(x, y, width);
    for box_ in boxes {
        let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
        match box_ {
            PlacedBox::Text(block) => {
                let (text_block, anchor) = to_psm_block(
                    &block,
                    &table.style,
                    &box_id,
                    page.number,
                    context.page_height,
                    page.character_grid,
                );
                page.items.push(PageItem::Text(text_block));
                if let Some(anchor) = anchor {
                    page.anchors.push(anchor);
                }
            }
            PlacedBox::Rect(rect) => {
                page.items.push(PageItem::Path(to_psm_rect_path(
                    &rect,
                    &box_id,
                    context.page_height,
                )));
            }
            PlacedBox::Image(placed) => {
                let rect = Rect {
                    x: placed.x,
                    y: context.page_height - (placed.y + placed.height),
                    width: placed.width,
                    height: placed.height,
                };
                page.items.push(PageItem::Image(Image {
                    id: box_id,
                    role: None,
                    rect,
                    image: ImageRef {
                        resource: placed.src,
                        alt: placed.alt,
                        width: None,
                        height: None,
                    },
                    style: None,
                }));
            }
            PlacedBox::RotatedText(_) => {
                let mut extra = serde_json::Map::new();
                extra.insert(
                    "box_kind".to_string(),
                    serde_json::Value::String("rotated_text".to_string()),
                );
                extra.insert(
                    "region".to_string(),
                    serde_json::Value::String("body".to_string()),
                );
                push_diagnostic(
                    &mut page.diagnostics,
                    "ARO-PSM-003",
                    Severity::Error,
                    DiagnosticStage::Psm,
                    Some(page.number),
                    "unsupported placed box kind `rotated_text` during PSM emission; box skipped"
                        .to_string(),
                    extra,
                );
            }
        }
    }
    consumed
}

fn to_psm_rect_path(placed: &PlacedRect, box_id: &str, page_height: f64) -> Path {
    let rect = Rect {
        x: placed.x,
        y: page_height - (placed.y + placed.height),
        width: placed.width,
        height: placed.height,
    };
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width;
    let y1 = rect.y + rect.height;
    let path = vec![
        PathCommand {
            op: PathOp::M,
            points: Some(vec![[x0, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y1]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x0, y1]]),
        },
        PathCommand {
            op: PathOp::Z,
            points: None,
        },
    ];
    let mut extra = serde_json::Map::new();
    if let Some(color) = &placed.stroke_color {
        extra.insert(
            "stroke_color".to_string(),
            serde_json::Value::from(color.clone()),
        );
    }
    if let Some(color) = &placed.fill_color {
        extra.insert(
            "fill_color".to_string(),
            serde_json::Value::from(color.clone()),
        );
    }
    extra.insert(
        "stroke_width".to_string(),
        serde_json::Value::from(placed.stroke_width),
    );
    Path {
        id: box_id.to_string(),
        role: None,
        rect: Some(rect),
        path,
        style: Some(Style {
            extra,
            ..Style::default()
        }),
    }
}

fn emit_rotated(
    page: &mut PageBuilder,
    rotated: &crate::flowables::RotatedText,
    x: f64,
    y: f64,
    context: EmitContext<'_>,
) -> f64 {
    let (boxes, consumed) = rotated.emit(x, y, 0.0);
    for box_ in boxes {
        if let PlacedBox::RotatedText(placed) = box_ {
            let box_id = format!("pg{}-body-b{}", page.number, page.items.len());
            let block =
                to_psm_rotated_block(&placed, &box_id, context.page_height, page.character_grid);
            page.items.push(PageItem::Text(block));
        }
    }
    consumed
}

/// A contiguous character range of a laid-out run that resolves to one
/// font in the run's fallback chain.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FontSegment {
    start: usize,
    end: usize,
    font: String,
}

/// Splits `text` into maximal segments whose characters resolve to the
/// same font through `measurer`'s fallback chain. Empty text yields one
/// empty segment carrying `base_font`.
fn font_segments(text: &str, measurer: &GlyphMeasurer, base_font: &str) -> Vec<FontSegment> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![FontSegment {
            start: 0,
            end: 0,
            font: base_font.to_string(),
        }];
    }
    let mut segments: Vec<FontSegment> = Vec::new();
    for (index, character) in chars.iter().enumerate() {
        // Zero-width formatting characters carry no glyph; keep them in
        // the base font so they never trigger a fallback font segment.
        let font = if matches!(
            character,
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}'
        ) {
            base_font.to_string()
        } else {
            measurer.resolve_font_for_char(*character)
        };
        match segments.last_mut() {
            Some(segment) if segment.font == font => segment.end = index + 1,
            _ => segments.push(FontSegment {
                start: index,
                end: index + 1,
                font,
            }),
        }
    }
    segments
}

/// Effective fallback chain for a laid-out run: the run's own fallbacks
/// when set, otherwise the block style's fallbacks when the run uses the
/// block's primary font, otherwise none.
fn effective_run_fallbacks<'a>(run: &'a ParagraphRun, style: &'a TextStyle) -> &'a [String] {
    if !run.font_fallbacks.is_empty() {
        return &run.font_fallbacks;
    }
    match run.font.as_deref() {
        None => &style.font_fallbacks,
        Some(name) if name == style.font_name => &style.font_fallbacks,
        Some(_) => &[],
    }
}

fn run_measurer_for(run: &ParagraphRun, style: &TextStyle) -> GlyphMeasurer {
    let font = run.font.as_deref().unwrap_or(&style.font_name);
    let fallbacks = effective_run_fallbacks(run, style);
    if fallbacks.is_empty() {
        GlyphMeasurer::new(font)
    } else {
        GlyphMeasurer::new_with_fallbacks(font, fallbacks)
    }
}

/// Number of ASCII space glyphs across a line's placed runs — the word
/// gaps stretched when a justified line contains spaces.
fn ascii_space_gaps(placed_runs: &[PlacedRun]) -> f64 {
    placed_runs
        .iter()
        .map(|placed| {
            placed
                .run
                .text
                .chars()
                .filter(|character| *character == ' ')
                .count() as f64
        })
        .sum()
}

/// Number of inter-character gaps on a line: one gap between every pair
/// of consecutive glyphs across all placed runs, excluding the gap
/// after the line's final glyph. Empty and single-glyph lines have no
/// gaps.
fn inter_character_gaps(placed_runs: &[PlacedRun]) -> f64 {
    let glyphs: usize = placed_runs
        .iter()
        .map(|placed| placed.run.text.chars().count())
        .sum();
    glyphs.saturating_sub(1) as f64
}

/// Justification stretch applied when a laid-out line's PSM advances are
/// emitted.
#[derive(Debug, Clone, Copy, Default)]
struct LineJustification {
    /// Extra advance added to every ASCII space glyph (word-space
    /// justification for Latin and mixed text).
    space_stretch: f64,
    /// Extra advance added to every inter-character gap (CJK
    /// inter-character justification, used when the line has no ASCII
    /// spaces).
    inter_character_stretch: f64,
    /// True when the emitted line fills the measure (`line.max_width`).
    fills_measure: bool,
}

impl LineJustification {
    /// Computes the justification stretch for `line` from its measured
    /// `natural_width` (the sum of unstretched advances) and `space_gaps`
    /// (the number of ASCII space glyphs on the line).
    ///
    /// Justified lines that end a paragraph are not stretched. A line
    /// with ASCII spaces keeps the word-space stretch behaviour: the
    /// slack is spread over its spaces. A line without ASCII spaces
    /// distributes positive slack (an underfull line) uniformly over its
    /// inter-character gaps; full-width or overfull CJK lines are left
    /// unstretched.
    fn for_line(line: &LayoutLine, natural_width: f64, space_gaps: f64) -> Self {
        if !line.justified() || line.ends_paragraph {
            return Self::default();
        }
        if space_gaps > 0.0 {
            let stretch = (line.max_width - natural_width) / space_gaps;
            return Self {
                space_stretch: if stretch.is_finite() { stretch } else { 0.0 },
                inter_character_stretch: 0.0,
                fills_measure: true,
            };
        }
        let gaps = inter_character_gaps(&line.placed_runs);
        let slack = line.max_width - natural_width;
        if gaps > 0.0 && slack > 0.0 {
            let stretch = slack / gaps;
            Self {
                space_stretch: 0.0,
                inter_character_stretch: if stretch.is_finite() { stretch } else { 0.0 },
                fills_measure: true,
            }
        } else {
            Self::default()
        }
    }
}

pub(crate) fn to_psm_block(
    block: &PlacedTextBlock,
    style: &TextStyle,
    box_id: &str,
    page_number: u32,
    page_height: f64,
    character_grid: Option<CharacterGrid>,
) -> (TextBlock, Option<Anchor>) {
    let top_y = page_height - (block.y + block.height);
    let ascender = block.baseline_ascent;
    let mut offset = 0.0;
    let mut lines = Vec::new();
    let mut text_length = 0usize;
    for (index, line) in block.lines.iter().enumerate() {
        let slot_height = block
            .line_heights
            .get(index)
            .copied()
            .unwrap_or(block.line_height);
        let drop = block
            .line_drops
            .get(index)
            .copied()
            .unwrap_or(slot_height - block.line_height);
        let baseline_y = top_y + offset + ascender + drop;
        let indent = if index == 0 {
            block.first_line_indent
        } else {
            block.hanging_indent
        };
        let line_x = block.x + indent + line.x_offset();
        offset += slot_height;
        let space_gaps = ascii_space_gaps(&line.placed_runs);
        let following_chars = following_run_chars(&line.placed_runs);
        let last_text_run = line
            .placed_runs
            .iter()
            .rposition(|placed| !placed.run.text.is_empty());
        let natural_width: f64 = line
            .placed_runs
            .iter()
            .enumerate()
            .map(|(run_index, placed)| {
                let run = &placed.run;
                let size = run.font_size * run.font_size_scale;
                let run_measurer = run_measurer_for(run, style);
                let next_char = following_chars.get(run_index).copied().flatten();
                let line_end = Some(run_index) == last_text_run;
                formatted_advances(
                    run,
                    &run.text,
                    size,
                    &run_measurer,
                    0.0,
                    0.0,
                    next_char,
                    style.text_autospace,
                    style.font_kerning || run.font_kerning,
                    line_end,
                )
                .iter()
                .sum::<f64>()
            })
            .sum();
        // Mixed-font runs have `Line::width` measured with the paragraph
        // fallback font, so derive the stretch from the placed runs'
        // measured natural width to guarantee the emitted line fills the
        // measure. For consistent measurements this equals
        // `Line::justify_stretch`; lines without ASCII spaces (CJK)
        // distribute the slack over their inter-character gaps instead.
        let justification = LineJustification::for_line(line, natural_width, space_gaps);
        let stretch = justification.space_stretch;
        let inter_character_stretch = justification.inter_character_stretch;
        let emitted_width = if justification.fills_measure {
            line.max_width
        } else {
            line.width
        };
        let mut items = Vec::new();
        let mut run_offset = 0.0;
        for (run_index, placed) in line.placed_runs.iter().enumerate() {
            let run = &placed.run;
            let base_font = run.font.clone().unwrap_or_else(|| style.font_name.clone());
            let size = run.font_size * run.font_size_scale;
            let run_measurer = run_measurer_for(run, style);
            // Segment offsets accumulate the fallback-font segments inside
            // this placed run only; `placed.x_offset` already carries the
            // run's natural position from the start of the line and
            // `run_offset` carries the justification stretch (and spacing)
            // contributed by the preceding placed runs.
            let mut extra_offset = 0.0;
            let text = run.text.clone();
            text_length += text.chars().count();
            let next_char = following_chars.get(run_index).copied().flatten();
            let line_end = Some(run_index) == last_text_run;
            let advances = formatted_advances(
                run,
                &text,
                size,
                &run_measurer,
                stretch,
                inter_character_stretch,
                next_char,
                style.text_autospace,
                style.font_kerning || run.font_kerning,
                line_end,
            );
            // `placed.x_offset` is the run's natural position from the line
            // origin; `run_offset` carries only the justification stretch
            // applied by the preceding runs, so the two never double-count
            // the base advances.
            let natural_run_width: f64 = formatted_advances(
                run,
                &text,
                size,
                &run_measurer,
                0.0,
                0.0,
                next_char,
                style.text_autospace,
                style.font_kerning || run.font_kerning,
                line_end,
            )
            .iter()
            .sum();
            let chars: Vec<char> = text.chars().collect();
            let segments = font_segments(&text, &run_measurer, &base_font);
            let multiple = segments.len() > 1;
            let decorations = paragraph_run_decorations(run);
            let direction = match run.direction.unwrap_or(RunDirection::Ltr) {
                RunDirection::Ltr => TextDirection::Ltr,
                RunDirection::Rtl => TextDirection::Rtl,
            };
            for (segment_index, segment) in segments.iter().enumerate() {
                let segment_text: String = chars[segment.start..segment.end].iter().collect();
                let segment_advances = advances[segment.start..segment.end].to_vec();
                let offsets = run_offsets(run, placed.x_offset + run_offset + extra_offset);
                // Advance the next fallback-font segment by this segment's
                // full advance (base glyph widths plus any justification
                // stretch, already folded into `segment_advances`).
                extra_offset += segment_advances.iter().sum::<f64>();
                let mut run_style = Style {
                    font: Some(segment.font.clone()),
                    size: Some(Length::Float(size)),
                    align: Some(style.align),
                    color: run.fill_color.clone(),
                    decoration: single_decoration_kind(&decorations),
                    ..Style::default()
                };
                if let Some(href) = run.href.as_deref().filter(|href| !href.is_empty()) {
                    run_style.extra.insert(
                        "href".to_string(),
                        serde_json::Value::String(href.to_string()),
                    );
                }
                let id = if multiple {
                    format!("{box_id}-l{index}-r{run_index}-s{segment_index}")
                } else {
                    format!("{box_id}-l{index}-r{run_index}")
                };
                items.push(Run::TextRun(TextRun {
                    id,
                    font: segment.font.clone(),
                    size,
                    text: Some(segment_text),
                    glyphs: None,
                    advances: Some(segment_advances),
                    offsets,
                    direction,
                    orientation: Orientation::Upright,
                    style: Some(run_style),
                    decorations: (!decorations.is_empty()).then_some(decorations.clone()),
                }));
            }
            run_offset += advances.iter().sum::<f64>() - natural_run_width;
        }
        lines.push(Line {
            kind: LineKind::Line,
            id: format!("{box_id}-l{index}"),
            baseline: Point {
                x: line_x,
                y: baseline_y,
            },
            size: Size {
                width: emitted_width,
                height: slot_height,
            },
            items,
            align: Some(line.align),
        });
    }
    let rect = Rect {
        x: block.x,
        y: top_y,
        width: block.width,
        height: block.height,
    };
    let text_block = TextBlock {
        id: box_id.to_string(),
        role: None,
        rect,
        lines,
        style: Some(style_from_text_style(style)),
        character_grid,
        layer: None,
    };
    let anchor = block.anchor_id.as_ref().map(|node| Anchor {
        id: Some(format!("anchor-{box_id}")),
        source: AnchorSource {
            node: node.clone(),
            offset_range: [0, text_length as u32],
        },
        page: page_number,
        box_id: box_id.to_string(),
        glyph_range: Some([0, text_length as u32]),
        kind: AnchorKind::Structure,
    });
    (text_block, anchor)
}

/// One segment of a vertical run: a character range, the font resolved
/// for it through the fallback chain and, for an upright punctuation mark
/// shifted inside its em cell, the placement shift.
struct VerticalRunSegment {
    start: usize,
    end: usize,
    font: String,
    shift: Option<Point>,
}

/// Splits a vertical run into segments so that each resolved font change
/// and, for upright text, each punctuation mark with a vertical placement
/// shift ([`vertical_punctuation_offset`]) becomes its own PSM run
/// carrying a uniform offset (which the PPS lowering folds into the run
/// baseline, so the shift actually renders).
fn vertical_pieces(
    chars: &[char],
    measurer: &GlyphMeasurer,
    base_font: &str,
    orientation: Orientation,
    font_size: f64,
) -> Vec<VerticalRunSegment> {
    if chars.is_empty() {
        return vec![VerticalRunSegment {
            start: 0,
            end: 0,
            font: base_font.to_string(),
            shift: None,
        }];
    }
    let mut segments: Vec<VerticalRunSegment> = Vec::new();
    if orientation == Orientation::Rotated {
        for (index, character) in chars.iter().enumerate() {
            let font = measurer.resolve_font_for_char(*character);
            match segments.last_mut() {
                Some(segment) if segment.font == font => segment.end = index + 1,
                _ => segments.push(VerticalRunSegment {
                    start: index,
                    end: index + 1,
                    font,
                    shift: None,
                }),
            }
        }
        return segments;
    }
    let mut index = 0usize;
    while index < chars.len() {
        let font = measurer.resolve_font_for_char(chars[index]);
        if let Some(shift) = vertical_punctuation_offset(chars[index], font_size) {
            segments.push(VerticalRunSegment {
                start: index,
                end: index + 1,
                font,
                shift: Some(shift),
            });
            index += 1;
        } else {
            let start = index;
            index += 1;
            while index < chars.len()
                && vertical_punctuation_offset(chars[index], font_size).is_none()
                && measurer.resolve_font_for_char(chars[index]) == font
            {
                index += 1;
            }
            segments.push(VerticalRunSegment {
                start,
                end: index,
                font,
                shift: None,
            });
        }
    }
    segments
}

/// Projects a vertical text layout into a PSM [`TextBlock`]: each column
/// becomes a PSM `Line` whose baseline sits at the column's top edge
/// (canonical top-left coordinates), with `size` covering the column
/// advance (`width`) by the column length (`height`). Runs carry
/// `direction: Ttb` and their resolved vertical orientation (UAX #50 or
/// the style's `text-orientation`); rotated runs are anchored at the
/// bottom of their inline span so the renderer's rotated frame draws them
/// inside the column, and are shifted right by the ascender so the glyph
/// ink stays within the column box. Upright glyph advances use the font's
/// vertical metrics; a tate-chu-yoko group advances one em cell in total
/// and carries a `text_combine_upright` marker in its run style `extra`.
#[allow(clippy::too_many_arguments)]
fn to_psm_vertical_block(
    layout: &VerticalLayout,
    style: &TextStyle,
    box_id: &str,
    block_x: f64,
    flow_top: f64,
    anchor_id: Option<&str>,
    page_number: u32,
    page_height: f64,
    character_grid: Option<CharacterGrid>,
) -> (TextBlock, Option<Anchor>) {
    let top_y = page_height - flow_top;
    let measurer = style.measurer();
    let ascender = measurer.ascender(style.font_size);
    let mut lines = Vec::new();
    let mut text_length = 0usize;
    for (column_index, column) in layout.columns.iter().enumerate() {
        let column_x = block_x + column.x;
        let inline_offset = column.line.x_offset();
        let following_chars = following_run_chars(&column.line.placed_runs);
        let last_text_run = column
            .line
            .placed_runs
            .iter()
            .rposition(|placed| !placed.run.text.is_empty());
        let space_gaps = ascii_space_gaps(&column.line.placed_runs);
        let natural_width: f64 = column
            .line
            .placed_runs
            .iter()
            .enumerate()
            .map(|(run_index, placed)| {
                let run = &placed.run;
                let size = run.font_size * run.font_size_scale;
                let run_measurer = run_measurer_for(run, style);
                let orientation = run.vertical_orientation.unwrap_or_else(|| {
                    orientation_for_text_with(
                        &run.text,
                        style.text_orientation,
                        style.combine_upright,
                    )
                    .unwrap_or(Orientation::Upright)
                });
                let next_char = following_chars.get(run_index).copied().flatten();
                let line_end = Some(run_index) == last_text_run;
                formatted_vertical_advances(
                    run,
                    &run.text,
                    orientation,
                    run.tate_chu_yoko,
                    size,
                    &run_measurer,
                    0.0,
                    0.0,
                    next_char,
                    style.text_autospace,
                    style.font_kerning || run.font_kerning,
                    line_end,
                )
                .iter()
                .sum::<f64>()
            })
            .sum();
        let justification = LineJustification::for_line(&column.line, natural_width, space_gaps);
        let stretch = justification.space_stretch;
        let inter_character_stretch = justification.inter_character_stretch;
        let mut items = Vec::new();
        for (run_index, placed) in column.line.placed_runs.iter().enumerate() {
            let run = &placed.run;
            let base_font = run.font.clone().unwrap_or_else(|| style.font_name.clone());
            let size = run.font_size * run.font_size_scale;
            let run_measurer = run_measurer_for(run, style);
            let text = run.text.clone();
            text_length += text.chars().count();
            let orientation = run.vertical_orientation.unwrap_or_else(|| {
                orientation_for_text_with(&text, style.text_orientation, style.combine_upright)
                    .unwrap_or(Orientation::Upright)
            });
            let next_char = following_chars.get(run_index).copied().flatten();
            let line_end = Some(run_index) == last_text_run;
            let advances = formatted_vertical_advances(
                run,
                &text,
                orientation,
                run.tate_chu_yoko,
                size,
                &run_measurer,
                stretch,
                inter_character_stretch,
                next_char,
                style.text_autospace,
                style.font_kerning || run.font_kerning,
                line_end,
            );
            let decorations = paragraph_run_decorations(run);
            let decoration_list = (!decorations.is_empty()).then_some(decorations.clone());
            let chars: Vec<char> = text.chars().collect();
            let segments = vertical_pieces(&chars, &run_measurer, &base_font, orientation, size);
            let segment_count = segments.len();
            let base_offset = inline_offset + placed.x_offset;
            let mut cumulative = 0.0;
            for (segment_index, segment) in segments.into_iter().enumerate() {
                let segment_text: String = chars[segment.start..segment.end].iter().collect();
                let segment_advances = advances[segment.start..segment.end].to_vec();
                let segment_advance: f64 = segment_advances.iter().sum();
                let mut run_style = Style {
                    font: Some(segment.font.clone()),
                    size: Some(Length::Float(size)),
                    align: Some(style.align),
                    color: run.fill_color.clone(),
                    decoration: single_decoration_kind(&decorations),
                    ..Style::default()
                };
                if let Some(href) = run.href.as_deref().filter(|href| !href.is_empty()) {
                    run_style.extra.insert(
                        "href".to_string(),
                        serde_json::Value::String(href.to_string()),
                    );
                }
                if run.tate_chu_yoko {
                    run_style.extra.insert(
                        "text_combine_upright".to_string(),
                        serde_json::Value::String(
                            style
                                .combine_upright
                                .map(|combine| combine.css_value())
                                .unwrap_or_else(|| "all".to_string()),
                        ),
                    );
                }
                let id = if segment_count == 1 {
                    format!("{box_id}-c{column_index}-r{run_index}")
                } else {
                    format!("{box_id}-c{column_index}-r{run_index}-s{segment_index}")
                };
                if orientation == Orientation::Rotated {
                    let offset_x = ascender;
                    let offset_y = base_offset + cumulative + segment_advance;
                    let offsets = (offset_x != 0.0 || offset_y != 0.0).then(|| {
                        vec![Point {
                            x: offset_x,
                            y: offset_y,
                        }]
                    });
                    items.push(Run::TextRun(TextRun {
                        id,
                        font: segment.font.clone(),
                        size,
                        text: Some(segment_text),
                        glyphs: None,
                        advances: Some(segment_advances),
                        offsets,
                        direction: TextDirection::Ttb,
                        orientation,
                        style: Some(run_style),
                        decorations: decoration_list.clone(),
                    }));
                    cumulative += segment_advance;
                    continue;
                }
                let shift = segment.shift.unwrap_or(Point { x: 0.0, y: 0.0 });
                let offset_x = shift.x;
                let offset_y = base_offset + cumulative + shift.y;
                let offsets = (offset_x != 0.0 || offset_y != 0.0).then(|| {
                    vec![Point {
                        x: offset_x,
                        y: offset_y,
                    }]
                });
                items.push(Run::TextRun(TextRun {
                    id,
                    font: segment.font.clone(),
                    size,
                    text: Some(segment_text),
                    glyphs: None,
                    advances: Some(segment_advances),
                    offsets,
                    direction: TextDirection::Ttb,
                    orientation,
                    style: Some(run_style),
                    decorations: decoration_list.clone(),
                }));
                cumulative += segment_advance;
            }
        }
        lines.push(Line {
            kind: LineKind::Line,
            id: format!("{box_id}-l{column_index}"),
            baseline: Point {
                x: column_x,
                y: top_y,
            },
            size: Size {
                width: column.width,
                height: layout.height,
            },
            items,
            align: Some(column.line.align),
        });
    }
    let rect = Rect {
        x: block_x,
        y: top_y,
        width: layout.width,
        height: layout.height,
    };
    let mut block_style = style_from_text_style(style);
    block_style.writing_mode = Some(style.writing_mode);
    let text_block = TextBlock {
        id: box_id.to_string(),
        role: None,
        rect,
        lines,
        style: Some(block_style),
        character_grid,
        layer: None,
    };
    let anchor = anchor_id.map(|node| Anchor {
        id: Some(format!("anchor-{box_id}")),
        source: AnchorSource {
            node: node.to_string(),
            offset_range: [0, text_length as u32],
        },
        page: page_number,
        box_id: box_id.to_string(),
        glyph_range: Some([0, text_length as u32]),
        kind: AnchorKind::Structure,
    });
    (text_block, anchor)
}

/// The first character of each placed run's following text within a
/// line (skipping empty runs); `None` for the last non-empty run.
fn following_run_chars(placed_runs: &[crate::textlayout::PlacedRun]) -> Vec<Option<char>> {
    let mut result = vec![None; placed_runs.len()];
    for index in (0..placed_runs.len()).rev() {
        result[index] = placed_runs
            .get(index + 1)
            .and_then(|placed| placed.run.text.chars().next().or(result[index + 1]));
    }
    result
}

/// Per-glyph advances along a vertical column, in points: upright glyphs
/// use the font's vertical (`vmtx`) advance, rotated glyphs their
/// horizontal advance width, and a tate-chu-yoko group distributes one em
/// cell evenly across its characters so the group advances one cell in
/// total. CJK typographic adjustments are applied per character:
/// adjacent-mark punctuation compression (halving the advance of a
/// closing/full-stop mark before another full-width punctuation mark),
/// Han–Latin automatic spacing when `text_autospace` is set, and
/// line-end punctuation compression for the final character of a column.
/// Rotated runs also apply horizontal pair kerning when `font_kerning`
/// is set (their inline advance is the horizontal advance width);
/// upright glyphs and tate-chu-yoko groups do not kern.
/// Character/word spacing, word-space justification stretch (added to
/// every ASCII space glyph) and inter-character justification stretch
/// (added to every glyph except the final glyph of the line when
/// `line_end` is true for the run) mirror [`formatted_advances`].
#[allow(clippy::too_many_arguments)]
fn formatted_vertical_advances(
    run: &ParagraphRun,
    text: &str,
    orientation: Orientation,
    tate_chu_yoko: bool,
    size: f64,
    measurer: &GlyphMeasurer,
    justify_stretch: f64,
    inter_character_stretch: f64,
    next_char: Option<char>,
    text_autospace: bool,
    font_kerning: bool,
    line_end: bool,
) -> Vec<f64> {
    let chars: Vec<char> = text.chars().collect();
    let tcy_share = if tate_chu_yoko && !chars.is_empty() {
        Some(tcy_cell_advance(size) / chars.len() as f64)
    } else {
        None
    };
    chars
        .iter()
        .enumerate()
        .map(|(index, character)| {
            let following = if index + 1 < chars.len() {
                Some(chars[index + 1])
            } else {
                next_char
            };
            let mut advance = match tcy_share {
                Some(share) => share,
                None => vertical_advance(measurer, *character, size, orientation),
            };
            if let Some(next) = following {
                if cjk::compresses_adjacent(*character, next) {
                    advance -= 0.5 * advance;
                }
                if text_autospace && cjk::autospace_between(*character, next) {
                    advance += cjk::AUTOSPACE_EM * size;
                }
                if font_kerning && orientation == Orientation::Rotated && !tate_chu_yoko {
                    advance += measurer.kern(*character, next, size);
                }
            }
            if line_end && index + 1 == chars.len() && cjk::is_line_end_compressible(*character) {
                advance -= 0.5 * advance;
            }
            if index + 1 < chars.len() {
                advance += run.character_spacing;
            }
            if *character == ' ' {
                advance += run.word_spacing + justify_stretch;
            } else if *character == '\u{a0}' {
                advance += run.word_spacing;
            }
            if !line_end || index + 1 < chars.len() {
                advance += inter_character_stretch;
            }
            advance
        })
        .collect()
}

/// Per-glyph advances in points, including the run's character spacing
/// (between glyphs, never after the last), word spacing (after every
/// space glyph), the justification stretch added to every ASCII space
/// glyph, and the inter-character justification stretch added to every
/// glyph except the final glyph of the line, mirroring
/// `GlyphMeasurer#width_of_run` and `Line#justify_stretch`. CJK
/// typographic adjustments are applied per character: adjacent-mark
/// punctuation compression, Han–Latin automatic spacing when
/// `text_autospace` is set (including across the boundary to `next_char`,
/// the first character of the following run), and line-end punctuation
/// compression when `line_end` is true. When `font_kerning` is set the
/// pair kerning adjustment of `(character, following)` is added to the
/// earlier glyph's advance (including across the boundary to `next_char`).
#[allow(clippy::too_many_arguments)]
fn formatted_advances(
    run: &ParagraphRun,
    text: &str,
    size: f64,
    measurer: &GlyphMeasurer,
    justify_stretch: f64,
    inter_character_stretch: f64,
    next_char: Option<char>,
    text_autospace: bool,
    font_kerning: bool,
    line_end: bool,
) -> Vec<f64> {
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(index, character)| {
            let following = if index + 1 < chars.len() {
                Some(chars[index + 1])
            } else {
                next_char
            };
            let mut advance = measurer.advance_width(*character, size);
            if let Some(next) = following {
                if cjk::compresses_adjacent(*character, next) {
                    advance -= 0.5 * advance;
                }
                if text_autospace && cjk::autospace_between(*character, next) {
                    advance += cjk::AUTOSPACE_EM * size;
                }
                if font_kerning {
                    advance += measurer.kern(*character, next, size);
                }
            }
            if line_end && index + 1 == chars.len() && cjk::is_line_end_compressible(*character) {
                advance -= 0.5 * advance;
            }
            if index + 1 < chars.len() {
                advance += run.character_spacing;
            }
            if *character == ' ' {
                advance += run.word_spacing + justify_stretch;
            } else if *character == '\u{a0}' {
                advance += run.word_spacing;
            }
            if !line_end || index + 1 < chars.len() {
                advance += inter_character_stretch;
            }
            advance
        })
        .collect()
}

/// Run offset relative to the line baseline: the run's horizontal offset
/// within the line plus the sub/superscript baseline shift. Carried in
/// the PSM `TextRun.offsets` array (at most one point) and folded into
/// the PPS baseline during lowering.
fn run_offsets(run: &ParagraphRun, x_offset: f64) -> Option<Vec<Point>> {
    let shift_y = match run.baseline_shift {
        Some(BaselineShift::Sub) => run.font_size * 0.2,
        Some(BaselineShift::Sup) => -run.font_size * 0.4,
        None => 0.0,
    };
    let round = |value: f64| (value * 1_000_000.0).round() / 1_000_000.0;
    let x_offset = round(x_offset);
    let shift_y = round(shift_y);
    if x_offset == 0.0 && shift_y == 0.0 {
        None
    } else {
        Some(vec![Point {
            x: x_offset,
            y: shift_y,
        }])
    }
}

fn run_decoration(kind: RunDecorationKind, side: DecorationSide) -> RunDecoration {
    RunDecoration {
        kind,
        side: Some(side),
        style: None,
    }
}

/// Emits the PSM run decorations for every active decoration flag on a
/// laid-out run, in canonical order: underline, overline, side-line,
/// emphasis-dot, wavy.
fn paragraph_run_decorations(run: &ParagraphRun) -> Vec<RunDecoration> {
    let mut decorations = Vec::new();
    if run.underline {
        decorations.push(run_decoration(
            RunDecorationKind::Underline,
            DecorationSide::Under,
        ));
    }
    if run.overline {
        decorations.push(run_decoration(
            RunDecorationKind::Overline,
            DecorationSide::Over,
        ));
    }
    if let Some(side) = run.side_line.as_deref() {
        decorations.push(run_decoration(
            RunDecorationKind::SideLine,
            decoration_side_from_name(side),
        ));
    }
    if run.emphasis_dot {
        decorations.push(run_decoration(
            RunDecorationKind::EmphasisDot,
            DecorationSide::Under,
        ));
    }
    if run.wavy {
        decorations.push(run_decoration(
            RunDecorationKind::Wavy,
            DecorationSide::Under,
        ));
    }
    decorations
}

/// Emits the PSM run decorations for a block/run-level `TextStyle`.
fn text_style_decorations(style: &TextStyle) -> Vec<RunDecoration> {
    let mut decorations = Vec::new();
    if style.underline {
        decorations.push(run_decoration(
            RunDecorationKind::Underline,
            DecorationSide::Under,
        ));
    }
    if style.overline {
        decorations.push(run_decoration(
            RunDecorationKind::Overline,
            DecorationSide::Over,
        ));
    }
    if let Some(side) = style.side_line.as_deref() {
        decorations.push(run_decoration(
            RunDecorationKind::SideLine,
            decoration_side_from_name(side),
        ));
    }
    if style.emphasis_dot {
        decorations.push(run_decoration(
            RunDecorationKind::EmphasisDot,
            DecorationSide::Under,
        ));
    }
    if style.wavy {
        decorations.push(run_decoration(
            RunDecorationKind::Wavy,
            DecorationSide::Under,
        ));
    }
    decorations
}

/// Maps a `side_line` side token onto the PSM `DecorationSide`; unknown
/// tokens fall back to the horizontal default `under`.
fn decoration_side_from_name(name: &str) -> DecorationSide {
    match name.trim().to_ascii_lowercase().as_str() {
        "left" | "vertical" => DecorationSide::Left,
        "right" => DecorationSide::Right,
        "top" => DecorationSide::Top,
        "bottom" => DecorationSide::Bottom,
        "over" => DecorationSide::Over,
        "start" => DecorationSide::Start,
        "end" => DecorationSide::End,
        _ => DecorationSide::Under,
    }
}

/// The single-kind `common::Style.decoration` projection: set only when
/// exactly one decoration is active; multiple decorations ride in the
/// `decorations` list instead.
fn single_decoration_kind(decorations: &[RunDecoration]) -> Option<DecorationKind> {
    match decorations {
        [only] => Some(decoration_kind(only.kind)),
        _ => None,
    }
}

fn decoration_kind(kind: RunDecorationKind) -> DecorationKind {
    match kind {
        RunDecorationKind::Underline => DecorationKind::Underline,
        RunDecorationKind::Overline => DecorationKind::Overline,
        RunDecorationKind::SideLine => DecorationKind::SideLine,
        RunDecorationKind::EmphasisDot => DecorationKind::EmphasisDot,
        RunDecorationKind::Wavy => DecorationKind::Wavy,
    }
}

fn style_from_text_style(style: &TextStyle) -> Style {
    Style {
        font: Some(style.font_name.clone()),
        font_fallbacks: (!style.font_fallbacks.is_empty()).then(|| style.font_fallbacks.clone()),
        size: Some(Length::Float(style.font_size)),
        align: Some(style.align),
        color: style.fill_color.clone(),
        decoration: single_decoration_kind(&text_style_decorations(style)),
        text_orientation: (style.text_orientation != TextOrientation::Mixed)
            .then_some(style.text_orientation),
        text_combine_upright: style.combine_upright,
        text_autospace: style.text_autospace.then_some(true),
        font_kerning: style.font_kerning.then_some(true),
        ..Style::default()
    }
}

fn to_psm_rotated_block(
    placed: &PlacedRotatedText,
    box_id: &str,
    page_height: f64,
    character_grid: Option<CharacterGrid>,
) -> TextBlock {
    let style = &placed.style;
    let measurer = GlyphMeasurer::new(&style.font_name);
    let ascender = measurer.ascender(style.font_size);
    let baseline_y = page_height - (placed.y + placed.line_height - ascender);
    let size = style.font_size;
    let advances = placed
        .text
        .chars()
        .map(|character| measurer.advance_width(character, size))
        .collect();
    let decorations = text_style_decorations(style);
    let run = TextRun {
        id: format!("{box_id}-r0"),
        font: style.font_name.clone(),
        size,
        text: Some(placed.text.clone()),
        glyphs: None,
        advances: Some(advances),
        offsets: None,
        direction: TextDirection::Ltr,
        orientation: Orientation::Rotated,
        style: Some(style_from_text_style(style)),
        decorations: (!decorations.is_empty()).then_some(decorations),
    };
    let line = Line {
        kind: LineKind::Line,
        id: format!("{box_id}-l0"),
        baseline: Point {
            x: placed.x,
            y: baseline_y,
        },
        size: Size {
            width: placed.width,
            height: placed.line_height,
        },
        items: vec![Run::TextRun(run)],
        align: Some(Alignment::Left),
    };
    let mut block_style = style_from_text_style(style);
    block_style.extra.insert(
        "rotation".to_string(),
        serde_json::Value::from(placed.angle),
    );
    let rect = Rect {
        x: placed.x,
        y: page_height - (placed.y + placed.height),
        width: placed.width,
        height: placed.height,
    };
    TextBlock {
        id: box_id.to_string(),
        role: None,
        rect,
        lines: vec![line],
        style: Some(block_style),
        character_grid,
        layer: None,
    }
}

/// First vertical writing mode among the flowables, used as the default
/// writing mode for classical page furniture when the furniture config
/// does not name one.
fn infer_writing_mode(flowables: &[Flowable]) -> Option<WritingMode> {
    flowables
        .iter()
        .filter_map(flowable_writing_mode)
        .find(|mode| mode.vertical())
}

/// Text a `position: running(<name>)` flowable registers: the paragraph
/// runs of text and headings, a ToC line's title, and the concatenated
/// parts of group/figure composites. Other flowable kinds register no text
/// and stay in the body flow.
fn flowable_running_text(flowable: &Flowable) -> Option<String> {
    match flowable {
        Flowable::Text(text) => Some(
            text.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>(),
        ),
        Flowable::Heading(heading) => Some(heading.full_text()),
        Flowable::TocLine(line) => Some(line.title.clone()),
        Flowable::Group(group) => flowable_parts_running_text(&group.parts),
        Flowable::Figure(figure) => flowable_parts_running_text(figure.parts()),
        _ => None,
    }
}

fn flowable_parts_running_text(parts: &[Flowable]) -> Option<String> {
    let texts: Vec<String> = parts
        .iter()
        .filter_map(flowable_running_text)
        .filter(|text| !text.is_empty())
        .collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}

/// Resolves running element assignments (recorded in document order) into
/// per-page values. A page carries the last assignment from earlier pages
/// until a new assignment replaces it; `first` is the first assignment on
/// the page (or the carried value), `last` the last assignment on or before
/// the page, and `start` the value in effect at the start of the page.
fn resolve_running_elements(
    assignments: &[RunningElementAssignment],
    page_count: usize,
) -> Vec<BTreeMap<String, RunningElementValue>> {
    let mut pages = vec![BTreeMap::new(); page_count];
    let mut carried: BTreeMap<String, String> = BTreeMap::new();
    for (index, page) in pages.iter_mut().enumerate() {
        let page_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let start = carried.clone();
        for assignment in assignments.iter().filter(|item| item.page == page_number) {
            let entry =
                page.entry(assignment.name.clone())
                    .or_insert_with(|| RunningElementValue {
                        first: assignment.text.clone(),
                        last: assignment.text.clone(),
                        start: start.get(&assignment.name).cloned().unwrap_or_default(),
                        assigned_on_page: true,
                    });
            entry.last = assignment.text.clone();
            carried.insert(assignment.name.clone(), assignment.text.clone());
        }
        for (name, value) in &carried {
            if !page.contains_key(name) {
                page.insert(
                    name.clone(),
                    RunningElementValue {
                        first: value.clone(),
                        last: value.clone(),
                        start: value.clone(),
                        assigned_on_page: false,
                    },
                );
            }
        }
    }
    pages
}

fn flowable_writing_mode(flowable: &Flowable) -> Option<WritingMode> {
    match flowable {
        Flowable::Text(text) => Some(text.style.writing_mode),
        Flowable::Heading(heading) => Some(heading.style().writing_mode),
        Flowable::Image(image) => Some(image.style.writing_mode),
        Flowable::RotatedText(rotated) => Some(rotated.style.writing_mode),
        Flowable::TocLine(line) => Some(line.style.writing_mode),
        Flowable::List(list) => Some(list.style.writing_mode),
        Flowable::Note(note) => Some(note.style.writing_mode),
        Flowable::FootnoteMarker(marker) => Some(marker.style.writing_mode),
        Flowable::Group(group) => group
            .parts
            .iter()
            .filter_map(flowable_writing_mode)
            .find(|mode| mode.vertical())
            .or(Some(group.style.writing_mode)),
        Flowable::Figure(figure) => figure
            .parts
            .iter()
            .filter_map(flowable_writing_mode)
            .find(|mode| mode.vertical())
            .or(Some(figure.style.writing_mode)),
        Flowable::PositionedBlock(block) => Some(block.style.writing_mode),
        Flowable::TwoColumnBlock(block) => Some(block.style.writing_mode),
        Flowable::Table(table) => Some(table.style.writing_mode),
        Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_document(
    pages: Vec<PageBuilder>,
    furniture: &[PageFurniture],
    page_master_name: &str,
    geometries: &PageGeometries,
    document: DocumentInfo,
    layout_spec: Option<&LayoutSpec>,
    master: &PageMaster,
    inferred_writing_mode: Option<WritingMode>,
    targets: &BTreeMap<String, u32>,
) -> LayoutDocument {
    let footnote_style = FootnoteMarkerFlowable::footnote_style(layout_spec);
    let mut anchors = Vec::new();
    let mut annotations = Vec::new();
    let mut children = Vec::new();
    let mut psm_pages = Vec::new();
    let mut fragments = Vec::new();
    let mut footnote_fragments = Vec::new();
    let mut annotation_fragments = Vec::new();
    let mut float_fragments = Vec::new();
    let mut header_fragments = Vec::new();
    let mut footer_fragments = Vec::new();
    let mut diagnostics = Vec::new();
    let mut reported_missing_running: BTreeSet<String> = BTreeSet::new();
    for (builder, page_furniture) in pages.into_iter().zip(furniture.iter()) {
        let PageBuilder {
            number,
            items,
            anchors: page_anchors,
            float_ranges,
            continues_from_previous,
            footnotes,
            diagnostics: page_diagnostics,
            character_grid,
            page_name,
            header_furniture,
            footer_furniture,
            page_number_format,
            ..
        } = builder;
        diagnostics.extend(page_diagnostics);
        let blank_page = items.is_empty();
        let page_master_key = match page_name.as_deref() {
            Some(name) if geometries.has_named(name) => name,
            _ => page_master_name,
        };
        // Named page masters (`@page chapter`) supply their own margins,
        // media box, margin-box running content and furniture; the base
        // `master` stays the fallback when the layout spec carries no
        // master for the active named page.
        let active_master = layout_spec
            .and_then(|spec| spec.page_masters.get(page_master_key))
            .unwrap_or(master);
        let geometry = geometries.for_page_named(page_name.as_deref(), number, blank_page, false);
        let page_width = geometry.media_box.width;
        let page_height = geometry.media_box.height;
        let body = *geometry.body().expect("body region");
        let body_canonical = Rect {
            x: body.x,
            y: page_height - (body.y + body.height),
            width: body.width,
            height: body.height,
        };
        let item_count = items.len() as u32;
        let mut body_items = Vec::with_capacity(items.len());
        for item in items {
            let (id, role, box_item) = match item {
                PageItem::Text(block) => {
                    let id = block.id.clone();
                    (id, Some("P"), BoxItem::TextBlock(block))
                }
                PageItem::Image(image) => {
                    let id = image.id.clone();
                    (id, Some("Figure"), BoxItem::Image(image))
                }
                PageItem::Path(path) => {
                    let id = path.id.clone();
                    (id, None, BoxItem::Path(path))
                }
            };
            if let Some(role) = role {
                children.push(StructChild::Node(StructNode {
                    id: format!("struct-{id}"),
                    role: role.to_string(),
                    namespace: StructNamespace::Ssn20,
                    children: vec![StructChild::BoxRef(BoxRef { box_id: id })],
                    alt: None,
                    actual_text: None,
                    lang: None,
                }));
            }
            body_items.push(box_item);
        }
        if let Some(classical) = active_master.furniture.as_ref() {
            let writing_mode = classical
                .writing_mode
                .or(inferred_writing_mode)
                .unwrap_or(WritingMode::LrTb);
            body_items.extend(crate::furniture::emit_page_furniture(
                number,
                page_height,
                body_canonical,
                active_master,
                writing_mode,
                &document.title,
                character_grid,
            ));
        }
        if !blank_page && inferred_writing_mode.is_none() {
            if let Some(columns) = geometry.columns.as_ref() {
                append_column_rules(
                    &mut body_items,
                    &mut diagnostics,
                    number,
                    body_canonical,
                    columns,
                );
            }
        }
        anchors.extend(page_anchors);
        let mut regions = vec![Region {
            name: "body".to_string(),
            rect: body_canonical,
            items: body_items,
        }];

        {
            let region_pdf = before_region_rect(geometry);
            let mut blocks: Vec<TextBlock> = Vec::new();
            if let Some(spec) = &header_furniture {
                blocks = furniture_spec_blocks(
                    spec,
                    page_furniture,
                    &region_pdf,
                    number,
                    page_number_format.as_deref(),
                    false,
                    inferred_writing_mode.unwrap_or(WritingMode::LrTb),
                    character_grid,
                    page_height,
                    "header",
                );
            } else if let Some(header_text) = &page_furniture.header_text {
                if !header_text.is_empty() {
                    let box_id = format!("pg{number}-header-b0");
                    if let Some(block) = furniture_text_block(
                        header_text,
                        page_furniture.header_align,
                        &region_pdf,
                        false,
                        inferred_writing_mode.unwrap_or(WritingMode::LrTb),
                        PsmEmitContext {
                            box_id: &box_id,
                            page_number: number,
                            page_height,
                            character_grid,
                        },
                    ) {
                        blocks.push(block);
                    }
                }
            }
            if !blocks.is_empty() {
                let item_count = blocks.len() as u32;
                regions.push(Region {
                    name: "before".to_string(),
                    rect: canonical_rect(&region_pdf, page_height),
                    items: blocks.into_iter().map(BoxItem::TextBlock).collect(),
                });
                header_fragments.push(Fragment {
                    id: Some(format!("frag-header-{number}")),
                    page: number,
                    region: "before".to_string(),
                    item_range: [0, item_count],
                    break_kind: BreakKind::None,
                    continuation: None,
                });
            }
        }

        {
            let region_pdf = after_region_rect(geometry);
            let mut blocks: Vec<TextBlock> = Vec::new();
            if let Some(spec) = &footer_furniture {
                blocks = furniture_spec_blocks(
                    spec,
                    page_furniture,
                    &region_pdf,
                    number,
                    page_number_format.as_deref(),
                    true,
                    inferred_writing_mode.unwrap_or(WritingMode::LrTb),
                    character_grid,
                    page_height,
                    "footer",
                );
            } else if let Some(footer_text) = &page_furniture.footer_text {
                if !footer_text.is_empty() {
                    let box_id = format!("pg{number}-footer-b0");
                    if let Some(block) = furniture_text_block(
                        footer_text,
                        page_furniture.footer_align,
                        &region_pdf,
                        true,
                        inferred_writing_mode.unwrap_or(WritingMode::LrTb),
                        PsmEmitContext {
                            box_id: &box_id,
                            page_number: number,
                            page_height,
                            character_grid,
                        },
                    ) {
                        blocks.push(block);
                    }
                }
            }
            if !blocks.is_empty() {
                let item_count = blocks.len() as u32;
                regions.push(Region {
                    name: "after".to_string(),
                    rect: canonical_rect(&region_pdf, page_height),
                    items: blocks.into_iter().map(BoxItem::TextBlock).collect(),
                });
                footer_fragments.push(Fragment {
                    id: Some(format!("frag-footer-{number}")),
                    page: number,
                    region: "after".to_string(),
                    item_range: [0, item_count],
                    break_kind: BreakKind::None,
                    continuation: None,
                });
            }
        }

        if let Some(generated) = layout_spec.and_then(|spec| spec.generated.as_ref()) {
            append_margin_box_regions(
                &mut regions,
                &mut diagnostics,
                &mut reported_missing_running,
                number,
                page_furniture,
                generated,
                geometry,
                page_master_key,
                blank_page,
                active_master,
                targets,
                character_grid,
            );
        }

        if !footnotes.is_empty() {
            let footnote_page = FootnotePage {
                footnotes,
                body: Some(body),
                page_width,
            };
            let blocks = FootnoteMarkerFlowable::laid_out(&footnote_page, layout_spec);
            let mut footnote_items = Vec::new();
            let mut all_boxes = Vec::new();
            let mut counter = 0usize;
            // (box ids emitted by the annotation block, anchor box id)
            let mut pending_annotations: Vec<(Vec<String>, String)> = Vec::new();
            for (block_index, block) in blocks.iter().enumerate() {
                let mut ids = Vec::new();
                for box_ in &block.boxes {
                    let id = format!("pg{number}-footnote-b{counter}");
                    counter += 1;
                    let footnote_block_style =
                        block.footnote.style.as_deref().unwrap_or(&footnote_style);
                    let (text_block, _) = to_psm_block(
                        box_,
                        footnote_block_style,
                        &id,
                        number,
                        page_height,
                        character_grid,
                    );
                    all_boxes.push(box_.clone());
                    ids.push(text_block.id.clone());
                    footnote_items.push(BoxItem::TextBlock(text_block));
                }
                if let Some(first_id) = ids.first().cloned() {
                    let text_length = block.footnote.body_text().chars().count() as u32;
                    let annotation_id = block
                        .footnote
                        .id
                        .clone()
                        .unwrap_or_else(|| format!("footnote-{number}-{}", block_index + 1));
                    let anchor_id = format!("anchor-fn-{number}-{}", block_index + 1);
                    anchors.push(Anchor {
                        id: Some(anchor_id.clone()),
                        source: AnchorSource {
                            node: annotation_id.clone(),
                            offset_range: [0, text_length],
                        },
                        page: number,
                        box_id: first_id.clone(),
                        glyph_range: Some([0, text_length]),
                        kind: AnchorKind::Annotation,
                    });
                    annotations.push(PlacedAnnotation {
                        annotation: annotation_id,
                        kind: "footnote".to_string(),
                        layer: None,
                        anchor: anchor_id,
                        base_range: None,
                        lane: footnote_lane(layout_spec),
                        rect: union_rect(&block.boxes, page_height),
                        orientation: Some(Orientation::Upright),
                        continuation: Some(false),
                    });
                    pending_annotations.push((ids, first_id));
                }
            }
            for item in &footnote_items {
                if let BoxItem::TextBlock(block) = item {
                    children.push(StructChild::Node(StructNode {
                        id: format!("struct-{}", block.id),
                        role: "Note".to_string(),
                        namespace: StructNamespace::Ssn20,
                        children: vec![StructChild::BoxRef(BoxRef {
                            box_id: block.id.clone(),
                        })],
                        alt: None,
                        actual_text: None,
                        lang: None,
                    }));
                }
            }
            if !all_boxes.is_empty() {
                let footnote_count = footnote_items.len() as u32;
                regions.push(Region {
                    name: "footnote".to_string(),
                    rect: union_rect(&all_boxes, page_height),
                    items: footnote_items,
                });
                footnote_fragments.push(Fragment {
                    id: Some(format!("frag-footnote-{number}")),
                    page: number,
                    region: "footnote".to_string(),
                    item_range: [0, footnote_count],
                    break_kind: BreakKind::None,
                    continuation: None,
                });
                // Annotation bodies travel with their anchor: one annotation
                // stream fragment per placed annotation, mapped to the page
                // region that holds its anchor box.
                for (slot, (box_ids, anchor_box)) in pending_annotations.into_iter().enumerate() {
                    let region_index = region_index_holding_box(&regions, &anchor_box).unwrap_or(0);
                    let region = &regions[region_index];
                    let item_range = item_range_for_boxes(region, &box_ids);
                    annotation_fragments.push(Fragment {
                        id: Some(format!("frag-annotation-{number}-{}", slot + 1)),
                        page: number,
                        region: region.name.clone(),
                        item_range,
                        break_kind: BreakKind::None,
                        continuation: None,
                    });
                }
            }
        }

        fragments.push(Fragment {
            id: Some(format!("frag-{number}")),
            page: number,
            region: "body".to_string(),
            item_range: [0, item_count],
            break_kind: BreakKind::None,
            continuation: continues_from_previous.then_some(true),
        });
        // Float-like content: `Flowable::PositionedBlock` is the only
        // out-of-flow (zero-flow-height) placement the engine has today, and
        // its boxes land in the body region. True floats with text wrap and
        // page-float placement are not implemented yet; recording positioned
        // ranges here makes the `float` stream appear as soon as such content
        // is emitted.
        for (slot, (start, end)) in float_ranges.into_iter().enumerate() {
            float_fragments.push(Fragment {
                id: Some(format!("frag-float-{number}-{}", slot + 1)),
                page: number,
                region: "body".to_string(),
                item_range: [start, end],
                break_kind: BreakKind::None,
                continuation: None,
            });
        }
        psm_pages.push(Page {
            id: Some(format!("pg{number}")),
            number,
            page_master: page_master_key.to_string(),
            media_box: Rect {
                x: 0.0,
                y: 0.0,
                width: page_width,
                height: page_height,
            },
            crop_box: None,
            bleed_box: None,
            rotation: None,
            regions,
            character_grid,
        });
    }
    let structure = StructNode {
        id: "struct-root".to_string(),
        role: "Document".to_string(),
        namespace: StructNamespace::Ssn20,
        children,
        alt: None,
        actual_text: None,
        lang: None,
    };
    let mut streams = vec![Stream {
        id: "stream-body".to_string(),
        flow: Flow::Body,
        source: None,
        fragments,
    }];
    if !footnote_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-footnote".to_string(),
            flow: Flow::Footnote,
            source: None,
            fragments: footnote_fragments,
        });
    }
    if !annotation_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-annotation".to_string(),
            flow: Flow::Annotation,
            source: None,
            fragments: annotation_fragments,
        });
    }
    if !float_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-float".to_string(),
            flow: Flow::Float,
            source: None,
            fragments: float_fragments,
        });
    }
    if !header_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-header".to_string(),
            flow: Flow::Running("header".to_string()),
            source: None,
            fragments: header_fragments,
        });
    }
    if !footer_fragments.is_empty() {
        streams.push(Stream {
            id: "stream-footer".to_string(),
            flow: Flow::Running("footer".to_string()),
            source: None,
            fragments: footer_fragments,
        });
    }
    for stream in &mut streams {
        assign_break_kinds(&mut stream.fragments);
    }
    let mut document = LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document,
        pages: psm_pages,
        streams,
        anchors,
        structure,
        annotations,
        diagnostics,
    };
    let psm_diagnostics = crate::psm::validate_psm(&document);
    document.diagnostics.extend(psm_diagnostics);
    document
}

const DEFAULT_COLUMN_RULE_WIDTH: f64 = 0.5;
const DEFAULT_COLUMN_RULE_COLOR: &str = "#000000";

/// Draws the body's column rules in the gaps between columns as PSM path
/// boxes: one vertical stroke along each column boundary, centred in the
/// gap. `solid` (and an absent style) draws the stroke; `none` draws
/// nothing; any other `column-rule-style` draws a solid stroke and records
/// an `ARO-ENGINE-005` diagnostic because the PSM path model carries no
/// dash pattern.
fn append_column_rules(
    items: &mut Vec<BoxItem>,
    diagnostics: &mut Vec<Diagnostic>,
    page_number: u32,
    body: Rect,
    columns: &ColumnGeometry,
) {
    let Some(rule) = columns.rule.as_ref() else {
        return;
    };
    let style = rule
        .style
        .as_deref()
        .map(|style| style.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "solid".to_string());
    if style == "none" {
        return;
    }
    if style != "solid" {
        let mut extra = serde_json::Map::new();
        extra.insert(
            "column_rule_style".to_string(),
            serde_json::Value::from(style.clone()),
        );
        extra.insert(
            "region".to_string(),
            serde_json::Value::String("body".to_string()),
        );
        push_diagnostic(
            diagnostics,
            "ARO-ENGINE-005",
            Severity::Warning,
            DiagnosticStage::Engine,
            Some(page_number),
            format!("unsupported column-rule-style `{style}`; column rule drawn as solid"),
            extra,
        );
    }
    let stroke_width = rule
        .width
        .as_ref()
        .and_then(crate::geometry::length_to_pt)
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(DEFAULT_COLUMN_RULE_WIDTH);
    let color = rule
        .color
        .clone()
        .filter(|color| !color.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_COLUMN_RULE_COLOR.to_string());
    let top = body.y;
    let bottom = body.y + body.height;
    for boundary in 1..columns.count {
        let x = body.x
            + f64::from(boundary) * columns.width
            + f64::from(boundary - 1) * columns.gap
            + columns.gap / 2.0;
        let mut extra = serde_json::Map::new();
        extra.insert(
            "stroke_color".to_string(),
            serde_json::Value::from(color.clone()),
        );
        extra.insert(
            "stroke_width".to_string(),
            serde_json::Value::from(stroke_width),
        );
        items.push(BoxItem::Path(Path {
            id: format!("pg{page_number}-column-rule-{boundary}"),
            role: Some("column-rule".to_string()),
            rect: Some(Rect {
                x,
                y: top,
                width: 0.0,
                height: body.height,
            }),
            path: vec![
                PathCommand {
                    op: PathOp::M,
                    points: Some(vec![[x, top]]),
                },
                PathCommand {
                    op: PathOp::L,
                    points: Some(vec![[x, bottom]]),
                },
            ],
            style: Some(Style {
                extra,
                ..Style::default()
            }),
        }));
    }
}

/// Assigns each fragment's `break` as the break that ends it: the next
/// fragment's page/region decides whether the page, column or region ended
/// (`Page`/`Column`/`Region`), and `None` marks either the last fragment of
/// the stream or a next fragment that continues in the same region.
fn assign_break_kinds(fragments: &mut [Fragment]) {
    for index in 0..fragments.len() {
        let kind = match fragments.get(index + 1) {
            None => BreakKind::None,
            Some(next) if next.page != fragments[index].page => BreakKind::Page,
            Some(next) if next.region != fragments[index].region => BreakKind::Region,
            Some(_) => BreakKind::None,
        };
        fragments[index].break_kind = kind;
    }
}

/// Index of the page region whose box tree contains `box_id`.
fn region_index_holding_box(regions: &[Region], box_id: &str) -> Option<usize> {
    regions.iter().position(|region| {
        region.items.iter().any(|item| {
            let mut ids = BTreeSet::new();
            crate::psm::collect_box_ids(item, &mut ids);
            ids.contains(box_id)
        })
    })
}

/// Range of `region`'s items that contain any of `box_ids`.
fn item_range_for_boxes(region: &Region, box_ids: &[String]) -> [u32; 2] {
    let mut range: Option<[u32; 2]> = None;
    for (index, item) in region.items.iter().enumerate() {
        let mut item_ids = BTreeSet::new();
        crate::psm::collect_box_ids(item, &mut item_ids);
        if box_ids.iter().any(|id| item_ids.contains(id.as_str())) {
            let index = index as u32;
            range = Some(match range {
                None => [index, index + 1],
                Some([start, _]) => [start, index + 1],
            });
        }
    }
    range.unwrap_or([0, 0])
}

const HEADER_FOOTER_FONT_NAME: &str = "Helvetica";
const HEADER_FOOTER_FONT_SIZE: f64 = 9.0;

fn furniture_text_style(align: Alignment) -> TextStyle {
    TextStyle {
        font_name: HEADER_FOOTER_FONT_NAME.to_string(),
        font_size: HEADER_FOOTER_FONT_SIZE,
        align,
        line_break: crate::flowables::LineBreak::KnuthPlass,
        ..TextStyle::default()
    }
}

/// Rect of the page's `before` (header) region in PDF bottom-left
/// coordinates. Uses the page master's `before` extent when declared;
/// otherwise falls back to the top margin band (`[page height - top
/// margin, page height]`).
fn before_region_rect(geometry: &PageGeometry) -> Rect {
    if geometry.region_extents.before > 0.0 {
        if let Some(rect) = geometry.region("before") {
            return *rect;
        }
    }
    let margins = &geometry.margins;
    Rect {
        x: margins.left,
        y: geometry.media_box.height - margins.top,
        width: (geometry.media_box.width - margins.left - margins.right).max(0.0),
        height: margins.top,
    }
}

/// Rect of the page's `after` (footer) region in PDF bottom-left
/// coordinates. Uses the page master's `after` extent when declared;
/// otherwise falls back to the bottom margin band (`[0, bottom
/// margin]`).
fn after_region_rect(geometry: &PageGeometry) -> Rect {
    if geometry.region_extents.after > 0.0 {
        if let Some(rect) = geometry.region("after") {
            return *rect;
        }
    }
    let margins = &geometry.margins;
    Rect {
        x: margins.left,
        y: 0.0,
        width: (geometry.media_box.width - margins.left - margins.right).max(0.0),
        height: margins.bottom,
    }
}

fn canonical_rect(rect: &Rect, page_height: f64) -> Rect {
    Rect {
        x: rect.x,
        y: page_height - (rect.y + rect.height),
        width: rect.width,
        height: rect.height,
    }
}

/// Lays out header/footer text inside `region` (PDF bottom-left
/// coordinates). Headers sit at the top of the region; footers sit at
/// its bottom.
struct PsmEmitContext<'a> {
    box_id: &'a str,
    page_number: u32,
    page_height: f64,
    character_grid: Option<CharacterGrid>,
}

/// Lays out structured static-content furniture (table header columns or a
/// padded footer block) inside `region` (PDF bottom-left coordinates).
#[allow(clippy::too_many_arguments)]
fn furniture_spec_blocks(
    spec: &StaticFurniture,
    page_furniture: &PageFurniture,
    region: &Rect,
    page_number: u32,
    page_number_format: Option<&str>,
    bottom_align: bool,
    writing_mode: WritingMode,
    character_grid: Option<CharacterGrid>,
    page_height: f64,
    kind: &str,
) -> Vec<TextBlock> {
    if writing_mode.vertical() {
        return Vec::new();
    }
    let mut blocks = Vec::new();
    if !spec.columns.is_empty() {
        let total_weight: f64 = spec.weights.iter().copied().sum();
        if total_weight <= 0.0 {
            return blocks;
        }
        let top_pdf = region.y + region.height - spec.padding_top;
        let mut x = region.x;
        for (index, column) in spec.columns.iter().enumerate() {
            let weight = spec.weights.get(index).copied().unwrap_or(0.0);
            let column_width = region.width * weight / total_weight;
            if let Some(text) = column {
                let formatted = format_template(
                    Some(text.as_str()),
                    page_number,
                    page_number_format,
                    &page_furniture.strings,
                    &page_furniture.counters,
                )
                .unwrap_or_default();
                if !formatted.is_empty() {
                    let align = spec
                        .column_aligns
                        .get(index)
                        .copied()
                        .flatten()
                        .or(spec.align)
                        .unwrap_or(Alignment::Left);
                    let mut style = furniture_text_style(align);
                    style.font_name = spec
                        .font_family
                        .clone()
                        .unwrap_or_else(|| "Arial".to_string());
                    style.font_size = spec.font_size.unwrap_or(HEADER_FOOTER_FONT_SIZE);
                    style.writing_mode = writing_mode;
                    let run = style.run(formatted);
                    let flowable = TextFlowable::new(vec![run], style.clone());
                    let (block, _) = flowable.emit(x, top_pdf, column_width);
                    if let Some(block) = block {
                        let box_id = format!("pg{page_number}-{kind}-b{index}");
                        let (text_block, _) = to_psm_block(
                            &block,
                            &style,
                            &box_id,
                            page_number,
                            page_height,
                            character_grid,
                        );
                        blocks.push(text_block);
                    }
                }
            }
            x += column_width;
        }
        return blocks;
    }
    let Some(text) = &spec.text else {
        return blocks;
    };
    let formatted = format_template(
        Some(text.as_str()),
        page_number,
        page_number_format,
        &page_furniture.strings,
        &page_furniture.counters,
    )
    .unwrap_or_default();
    if formatted.is_empty() {
        return blocks;
    }
    let align = spec.align.unwrap_or(Alignment::Left);
    let mut style = furniture_text_style(align);
    style.font_name = spec
        .font_family
        .clone()
        .unwrap_or_else(|| "Arial".to_string());
    style.font_size = spec.font_size.unwrap_or(HEADER_FOOTER_FONT_SIZE);
    style.writing_mode = writing_mode;
    let run = style.run(formatted);
    let flowable = TextFlowable::new(vec![run], style.clone());
    let y = if bottom_align {
        region.y + spec.padding_bottom + flowable.height(region.width)
    } else {
        region.y + region.height - spec.padding_top
    };
    let (block, _) = flowable.emit(region.x, y, region.width);
    if let Some(block) = block {
        let box_id = format!("pg{page_number}-{kind}-b0");
        let (text_block, _) = to_psm_block(
            &block,
            &style,
            &box_id,
            page_number,
            page_height,
            character_grid,
        );
        blocks.push(text_block);
    }
    blocks
}

fn furniture_text_block(
    text: &str,
    align: Alignment,
    region: &Rect,
    bottom_align: bool,
    writing_mode: WritingMode,
    context: PsmEmitContext<'_>,
) -> Option<TextBlock> {
    let mut style = furniture_text_style(align);
    style.writing_mode = writing_mode;
    if writing_mode.vertical() {
        let size = style.font_size;
        let char_count = text.chars().count().max(1) as f64;
        let orientation = if text.chars().any(|character| character.is_ascii()) {
            Orientation::Rotated
        } else {
            Orientation::Upright
        };
        let top_pdf = region.y + region.height;
        let top = context.page_height - top_pdf;
        let rect = Rect {
            x: region.x,
            y: top,
            width: size,
            height: char_count * size,
        };
        let line = Line {
            kind: LineKind::Line,
            id: format!("{}-l0", context.box_id),
            baseline: Point {
                x: region.x + size / 2.0,
                y: top,
            },
            size: Size {
                width: size,
                height: char_count * size,
            },
            items: vec![Run::TextRun(TextRun {
                id: format!("{}-l0-r0", context.box_id),
                font: style.font_name.clone(),
                size,
                text: Some(text.to_string()),
                glyphs: None,
                advances: None,
                offsets: None,
                direction: TextDirection::Ttb,
                orientation,
                style: Some(Style {
                    font: Some(style.font_name.clone()),
                    size: Some(Length::Float(size)),
                    writing_mode: Some(writing_mode),
                    align: Some(align),
                    ..Style::default()
                }),
                decorations: None,
            })],
            align: Some(align),
        };
        return Some(TextBlock {
            id: context.box_id.to_string(),
            role: None,
            rect,
            lines: vec![line],
            style: Some(Style {
                font: Some(style.font_name.clone()),
                size: Some(Length::Float(size)),
                writing_mode: Some(writing_mode),
                align: Some(align),
                ..Style::default()
            }),
            character_grid: context.character_grid,
            layer: None,
        });
    }
    let run = style.run(text.to_string());
    let flowable = TextFlowable::new(vec![run], style.clone());
    let y = if bottom_align {
        region.y + flowable.height(region.width)
    } else {
        region.y + region.height
    };
    let (block, _) = flowable.emit(region.x, y, region.width);
    block.map(|block| {
        to_psm_block(
            &block,
            &style,
            context.box_id,
            context.page_number,
            context.page_height,
            context.character_grid,
        )
        .0
    })
}

/// CSS page-master keys in cascade order for `page_number`: the base
/// master, the matching parity pseudo-class (`:left` on even pages,
/// `:right` on odd pages), `:nth(n)`, `:blank` for a content-less page,
/// and `:first` on page 1 — later keys win.
fn css_master_keys(base: &str, page_number: u32, blank: bool) -> Vec<String> {
    let parity = if page_number.is_multiple_of(2) {
        "left"
    } else {
        "right"
    };
    let mut keys = vec![base.to_string(), format!("{base}:{parity}")];
    keys.push(format!("{base}:nth({page_number})"));
    if blank {
        keys.push(format!("{base}:blank"));
    }
    if page_number == 1 {
        keys.push(format!("{base}:first"));
    }
    keys
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarginBoxVertical {
    Top,
    Middle,
    Bottom,
}

struct MarginBoxPlacement {
    rect: Rect,
    align: Alignment,
    vertical: MarginBoxVertical,
}

/// Resolves a CSS margin box name to its page-margin rectangle (PDF
/// bottom-left coordinates), default text alignment and vertical
/// alignment. The 16 margin boxes sit in the page margin bands: the four
/// corners in the corner squares, `top-*`/`bottom-*` across the body
/// width, `left-*`/`right-*` down the side bands. A `RegionSpec.alignment`
/// overrides the default (horizontal on top/bottom boxes, vertical on
/// side boxes).
fn margin_box_placement(
    name: &str,
    geometry: &PageGeometry,
    region: Option<&crate::layoutspec::RegionSpec>,
) -> Option<MarginBoxPlacement> {
    let media = geometry.media_box;
    let margins = &geometry.margins;
    let inner_width = (media.width - margins.left - margins.right).max(0.0);
    let inner_height = (media.height - margins.top - margins.bottom).max(0.0);
    let top_band = Rect {
        x: margins.left,
        y: media.height - margins.top,
        width: inner_width,
        height: margins.top,
    };
    let bottom_band = Rect {
        x: margins.left,
        y: 0.0,
        width: inner_width,
        height: margins.bottom,
    };
    let left_band = Rect {
        x: 0.0,
        y: margins.bottom,
        width: margins.left,
        height: inner_height,
    };
    let right_band = Rect {
        x: media.width - margins.right,
        y: margins.bottom,
        width: margins.right,
        height: inner_height,
    };
    let top_left_corner = Rect {
        x: 0.0,
        y: media.height - margins.top,
        width: margins.left,
        height: margins.top,
    };
    let top_right_corner = Rect {
        x: media.width - margins.right,
        y: media.height - margins.top,
        width: margins.right,
        height: margins.top,
    };
    let bottom_left_corner = Rect {
        x: 0.0,
        y: 0.0,
        width: margins.left,
        height: margins.bottom,
    };
    let bottom_right_corner = Rect {
        x: media.width - margins.right,
        y: 0.0,
        width: margins.right,
        height: margins.bottom,
    };
    let (rect, default_align, default_vertical) = match name {
        "top-left-corner" => (
            top_left_corner,
            Alignment::Center,
            MarginBoxVertical::Middle,
        ),
        "top-left" => (top_band, Alignment::Left, MarginBoxVertical::Middle),
        "top-center" => (top_band, Alignment::Center, MarginBoxVertical::Middle),
        "top-right" => (top_band, Alignment::Right, MarginBoxVertical::Middle),
        "top-right-corner" => (
            top_right_corner,
            Alignment::Center,
            MarginBoxVertical::Middle,
        ),
        "bottom-left-corner" => (
            bottom_left_corner,
            Alignment::Center,
            MarginBoxVertical::Middle,
        ),
        "bottom-left" => (bottom_band, Alignment::Left, MarginBoxVertical::Middle),
        "bottom-center" => (bottom_band, Alignment::Center, MarginBoxVertical::Middle),
        "bottom-right" => (bottom_band, Alignment::Right, MarginBoxVertical::Middle),
        "bottom-right-corner" => (
            bottom_right_corner,
            Alignment::Center,
            MarginBoxVertical::Middle,
        ),
        "left-top" => (left_band, Alignment::Center, MarginBoxVertical::Top),
        "left-middle" => (left_band, Alignment::Center, MarginBoxVertical::Middle),
        "left-bottom" => (left_band, Alignment::Center, MarginBoxVertical::Bottom),
        "right-top" => (right_band, Alignment::Center, MarginBoxVertical::Top),
        "right-middle" => (right_band, Alignment::Center, MarginBoxVertical::Middle),
        "right-bottom" => (right_band, Alignment::Center, MarginBoxVertical::Bottom),
        _ => return None,
    };
    let mut align = default_align;
    let mut vertical = default_vertical;
    if let Some(region) = region {
        if let Some(alignment) = region.alignment {
            match alignment {
                Alignment::Left
                | Alignment::Center
                | Alignment::Right
                | Alignment::Justify
                | Alignment::Start
                | Alignment::End => align = alignment,
                Alignment::Top => vertical = MarginBoxVertical::Top,
                Alignment::Bottom => vertical = MarginBoxVertical::Bottom,
            }
        }
    }
    Some(MarginBoxPlacement {
        rect,
        align,
        vertical,
    })
}

/// Evaluates a margin box's compiled `content` parts into its text line:
/// literals, `string(name)` from the page's active strings, `counter(name)`
/// / `counters(name)` from the resolved page counters, and
/// `target-counter(attr(name), counter)` from the resolved target pages.
/// `leader()`, `content()`, `attr()` and `url()` need an element or
/// fill context that a page margin box does not have and contribute
/// nothing.
fn evaluate_margin_box_parts(
    parts: &[serde_json::Value],
    strings: &BTreeMap<String, String>,
    counters: &BTreeMap<String, String>,
    targets: &BTreeMap<String, u32>,
    running_elements: &BTreeMap<String, RunningElementValue>,
) -> String {
    let mut text = String::new();
    for part in parts {
        let Some(object) = part.as_object() else {
            continue;
        };
        let kind = object
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let name = object.get("name").and_then(serde_json::Value::as_str);
        match kind {
            "text" => {
                if let Some(value) = object.get("value").and_then(serde_json::Value::as_str) {
                    text.push_str(value);
                }
            }
            "string" => {
                if let Some(value) = name.and_then(|name| strings.get(name)) {
                    text.push_str(value);
                }
            }
            "counter" | "counters" => {
                if let Some(value) = name.and_then(|name| counters.get(name)) {
                    text.push_str(value);
                }
            }
            "element" => {
                if let Some(value) = name.and_then(|name| running_elements.get(name)) {
                    let policy = object
                        .get("policy")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("first");
                    let selected = match policy {
                        "last" => value.last.as_str(),
                        "start" => value.start.as_str(),
                        "first-except" => {
                            if value.assigned_on_page {
                                ""
                            } else {
                                value.first.as_str()
                            }
                        }
                        _ => value.first.as_str(),
                    };
                    text.push_str(selected);
                }
            }
            "target-counter" => {
                let attribute = object.get("attribute").and_then(serde_json::Value::as_str);
                if let Some(page) = attribute.and_then(|attribute| targets.get(attribute)) {
                    let style = object.get("style").and_then(serde_json::Value::as_str);
                    text.push_str(&crate::resolver::format_counter(i64::from(*page), style));
                }
            }
            _ => {}
        }
    }
    text
}

/// Margin-box text style from the compiled `margin_box_styles` entry:
/// font, fallbacks, size, colour, alignment and writing mode when
/// declared; the engine's header/footer defaults otherwise.
fn margin_box_text_style(style: Option<&Style>, align: Alignment) -> TextStyle {
    let mut text_style = TextStyle {
        font_name: HEADER_FOOTER_FONT_NAME.to_string(),
        font_size: HEADER_FOOTER_FONT_SIZE,
        align,
        ..TextStyle::default()
    };
    let Some(style) = style else {
        return text_style;
    };
    if let Some(font) = &style.font {
        text_style.font_name = font.clone();
    }
    if let Some(fallbacks) = &style.font_fallbacks {
        text_style.font_fallbacks = fallbacks.clone();
    }
    if let Some(size) = &style.size {
        if let Some(points) = crate::geometry::length_to_pt(size) {
            text_style.font_size = points;
        }
    }
    if let Some(color) = &style.color {
        text_style.fill_color = Some(color.clone());
    }
    if let Some(align) = style.align {
        text_style.align = align;
    }
    if let Some(writing_mode) = style.writing_mode {
        text_style.writing_mode = writing_mode;
    }
    text_style
}

/// Emits the compiled CSS margin boxes for one page as PSM `Region`s.
///
/// `generated.extra["running_content"]` carries `master -> region ->
/// { raw, parts }` and `generated.extra["margin_box_styles"]` carries
/// `master -> region -> Style`. The masters matching `page_number` (base
/// plus `:left`/`:right`, `:nth(n)` and `:first`) are merged in cascade
/// order; each margin box with non-empty evaluated text becomes a region
/// named after the box holding one `TextBlock`.
#[allow(clippy::too_many_arguments)]
fn append_margin_box_regions(
    regions: &mut Vec<Region>,
    diagnostics: &mut Vec<Diagnostic>,
    reported_missing_running: &mut BTreeSet<String>,
    page_number: u32,
    page_furniture: &PageFurniture,
    generated: &crate::layoutspec::Generated,
    geometry: &PageGeometry,
    page_master_name: &str,
    blank: bool,
    master: &PageMaster,
    targets: &BTreeMap<String, u32>,
    character_grid: Option<CharacterGrid>,
) {
    let Some(running_content) = generated
        .extra
        .get("running_content")
        .and_then(serde_json::Value::as_object)
    else {
        return;
    };
    let styles = generated
        .extra
        .get("margin_box_styles")
        .and_then(serde_json::Value::as_object);
    let keys = css_master_keys(page_master_name, page_number, blank);
    let mut content: BTreeMap<String, &serde_json::Value> = BTreeMap::new();
    let mut region_styles: BTreeMap<String, Style> = BTreeMap::new();
    for key in &keys {
        if let Some(master_content) = running_content
            .get(key)
            .and_then(serde_json::Value::as_object)
        {
            for (region, value) in master_content {
                content.insert(region.clone(), value);
            }
        }
        if let Some(style_map) = styles
            .and_then(|styles| styles.get(key))
            .and_then(serde_json::Value::as_object)
        {
            for (region, value) in style_map {
                if let Ok(style) = serde_json::from_value::<Style>(value.clone()) {
                    region_styles.insert(region.clone(), style);
                }
            }
        }
    }
    let page_height = geometry.media_box.height;
    for (name, value) in content {
        let Some(parts) = value.get("parts").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for part in parts {
            if part.get("kind").and_then(serde_json::Value::as_str) != Some("element") {
                continue;
            }
            let Some(element) = part.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if page_furniture.running_elements.contains_key(element)
                || !reported_missing_running.insert(element.to_string())
            {
                continue;
            }
            let mut extra = serde_json::Map::new();
            extra.insert(
                "running_element".to_string(),
                serde_json::Value::String(element.to_string()),
            );
            extra.insert(
                "region".to_string(),
                serde_json::Value::String(name.clone()),
            );
            push_diagnostic(
                diagnostics,
                "ARO-ENGINE-007",
                Severity::Warning,
                DiagnosticStage::Engine,
                Some(page_number),
                format!(
                    "unknown running element `{element}` in element(); the margin box is empty"
                ),
                extra,
            );
        }
        let text = evaluate_margin_box_parts(
            parts,
            &page_furniture.strings,
            &page_furniture.counters,
            targets,
            &page_furniture.running_elements,
        );
        if text.is_empty() {
            continue;
        }
        let Some(placement) = margin_box_placement(&name, geometry, master.regions.get(&name))
        else {
            continue;
        };
        let style = margin_box_text_style(region_styles.get(&name), placement.align);
        let run = style.run(text);
        let flowable = TextFlowable::new(vec![run], style.clone());
        let line_height = flowable.height(placement.rect.width);
        let y = match placement.vertical {
            MarginBoxVertical::Top => placement.rect.y + placement.rect.height,
            MarginBoxVertical::Middle => {
                placement.rect.y + (placement.rect.height + line_height) / 2.0
            }
            MarginBoxVertical::Bottom => placement.rect.y + line_height,
        };
        let (block, _) = flowable.emit(placement.rect.x, y, placement.rect.width);
        let box_id = format!("pg{page_number}-margin-{name}-b0");
        let Some(block) = block else {
            continue;
        };
        let (text_block, _) = to_psm_block(
            &block,
            &style,
            &box_id,
            page_number,
            page_height,
            character_grid,
        );
        regions.push(Region {
            name,
            rect: canonical_rect(&placement.rect, page_height),
            items: vec![BoxItem::TextBlock(text_block)],
        });
    }
}

fn union_rect(boxes: &[PlacedTextBlock], page_height: f64) -> Rect {
    let left = boxes.iter().map(|b| b.x).fold(f64::INFINITY, f64::min);
    let right = boxes
        .iter()
        .map(|b| b.x + b.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let bottom = boxes.iter().map(|b| b.y).fold(f64::INFINITY, f64::min);
    let top = boxes
        .iter()
        .map(|b| b.y + b.height)
        .fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: left,
        y: page_height - top,
        width: right - left,
        height: top - bottom,
    }
}

fn footnote_lane(layout_spec: Option<&LayoutSpec>) -> String {
    layout_spec
        .and_then(|spec| spec.annotation_lanes.as_ref())
        .and_then(|lanes| lanes.get("footnote"))
        .map(|lane| lane_name(lane.lane).to_string())
        .unwrap_or_else(|| "annotation".to_string())
}

fn lane_name(lane: LaneKind) -> &'static str {
    match lane {
        LaneKind::Over => "over",
        LaneKind::Under => "under",
        LaneKind::InlineAfter => "inline_after",
        LaneKind::Margin => "margin",
        LaneKind::Marks => "marks",
        LaneKind::Interlinear => "interlinear",
        LaneKind::Marker => "marker",
        LaneKind::SideLine => "side-line",
        LaneKind::Annotation => "annotation",
    }
}
