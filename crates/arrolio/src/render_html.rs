//! HTML renderers for both output modes, with an explicit boundary.
//!
//! * **Reflowable** HTML/EPUB is a projection of the **Content model + CSS**:
//!   semantic blocks become semantic HTML elements and the caller supplies
//!   the stylesheet. It never reads PSM/PPS geometry and never emits
//!   absolute positioning (`position:absolute`).
//! * **Fixed-layout** HTML/EPUB is a projection of **PSM/PPS**: each PPS
//!   page becomes an absolutely positioned page fragment at its layout
//!   geometry (points, canonical top-left origin).
//!
//! The two paths share only text escaping; no layout information flows from
//! PSM into the reflowable output.

use crate::common::{Direction, HierarchySchema, PathOp};
use crate::content::{
    Block, Content, FigureContent, Inline, List, Section, Table, TableCell, TableRow, Xref,
    XrefTarget,
};
use crate::hierarchy;
use crate::pps::{
    layer_display_name, AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op,
    PagePresentation, ShapeKind,
};
use crate::psm::LayoutDocument;

// ---------------------------------------------------------------------------
// Fixed-layout slice (PPS → absolutely positioned page fragment)
// ---------------------------------------------------------------------------

/// Render one PPS page as an absolutely positioned HTML fragment in
/// canonical top-left points. This is the fixed-layout path: geometry comes
/// from PSM/PPS, never from the Content model.
pub fn render_html(page: &PagePresentation, width: f64, height: f64) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<div class=\"arrolio-page\" data-page=\"{}\" style=\"position:relative;width:{width}pt;height:{height}pt;overflow:hidden\">\n",
        page.page.number
    ));
    let mut open = 0usize;
    let mut open_layers = 0usize;
    for op in &page.ops {
        match op {
            Op::Draw { body } => out.push_str(&draw_body(body, page, width, height)),
            Op::GlyphText { run } => out.push_str(&glyph_text(run, page)),
            Op::BeginMarkedContent {
                tag,
                mcid,
                struct_id,
            } => {
                out.push_str(&format!(
                    "<div data-tag=\"{}\" data-mcid=\"{mcid}\" data-struct-id=\"{}\">\n",
                    escape(tag),
                    escape(struct_id)
                ));
                open += 1;
            }
            Op::EndMarkedContent => {
                if open > 0 {
                    out.push_str("</div>\n");
                    open -= 1;
                }
            }
            Op::BeginAnnotation {
                kind, id, target, ..
            } => {
                let href = match (kind, target) {
                    (AnnotationOpKind::Link, Some(AnnotationTarget::Text(text))) => text.clone(),
                    (_, Some(AnnotationTarget::Structured(map))) => map
                        .get("href")
                        .and_then(|value| value.as_str())
                        .unwrap_or("")
                        .to_string(),
                    _ => String::new(),
                };
                let id_attr = id
                    .as_ref()
                    .map(|value| format!(" id=\"{}\"", escape(value)))
                    .unwrap_or_default();
                out.push_str(&format!("<a href=\"{}\"{id_attr}>\n", escape(&href)));
                open += 1;
            }
            Op::EndAnnotation { .. } => {
                if open > 0 {
                    out.push_str("</a>\n");
                    open -= 1;
                }
            }
            Op::BeginLayer { layer, name } => {
                let layer_name = layer_display_name(&page.resources, layer, name.as_deref());
                out.push_str(&format!(
                    "<div data-layer=\"{}\" data-layer-name=\"{}\">\n",
                    escape(layer),
                    escape(&layer_name)
                ));
                open_layers += 1;
            }
            Op::EndLayer { .. } => {
                if open_layers > 0 {
                    out.push_str("</div>\n");
                    open_layers -= 1;
                }
            }
        }
    }
    for _ in 0..open_layers {
        out.push_str("</div>\n");
    }
    out.push_str("</div>\n");
    out
}

fn draw_body(body: &DrawBody, page: &PagePresentation, width: f64, height: f64) -> String {
    match body {
        DrawBody::Shape(shape) => {
            let rect = shape.rect;
            let background = shape
                .style
                .as_ref()
                .and_then(|style| {
                    style
                        .extra
                        .get("fill_color")
                        .and_then(|value| value.as_str())
                        .map(str::to_string)
                        .or_else(|| style.color.clone())
                })
                .unwrap_or_else(|| "transparent".to_string());
            let extra = match shape.shape {
                ShapeKind::Ellipse => "border-radius:50%;",
                ShapeKind::Line => "height:0;border-top:1px solid black;",
                _ => "",
            };
            format!(
                "<div style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt;background:{};{}\"></div>\n",
                rect.x, rect.y, rect.width, rect.height, escape(&background), extra
            )
        }
        DrawBody::Path(path) => {
            let d: Vec<String> = path
                .path
                .iter()
                .map(|command| {
                    let mut part = match command.op {
                        PathOp::M => "M",
                        PathOp::L => "L",
                        PathOp::C => "C",
                        PathOp::Q => "Q",
                        PathOp::Z => "Z",
                    }
                    .to_string();
                    if let Some(points) = &command.points {
                        for pair in points {
                            part.push_str(&format!(" {} {}", pair[0], pair[1]));
                        }
                    }
                    part
                })
                .collect();
            format!(
                "<svg style=\"position:absolute;left:0;top:0\" width=\"{width}\" height=\"{height}\"><path d=\"{}\" stroke=\"black\" fill=\"none\"/></svg>\n",
                escape(&d.join(" "))
            )
        }
        DrawBody::Image(image) => {
            let href = page
                .resources
                .images
                .as_ref()
                .and_then(|images| images.get(&image.image))
                .map(|resource| resource.image_ref.clone())
                .unwrap_or_default();
            format!(
                "<img src=\"{}\" style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt\"/>\n",
                escape(&href),
                image.rect.x,
                image.rect.y,
                image.rect.width,
                image.rect.height
            )
        }
    }
}

fn glyph_text(run: &GlyphRun, page: &PagePresentation) -> String {
    let text = run.text.clone().unwrap_or_default();
    let font_name = page
        .resources
        .fonts
        .as_ref()
        .and_then(|fonts| fonts.get(&run.font))
        .map(|font| font.name.clone())
        .unwrap_or_else(|| run.font.clone());
    let size = run.size.unwrap_or(12.0);
    let top = run.baseline.y - size * 0.8;
    format!(
        "<span style=\"position:absolute;left:{}pt;top:{}pt;font-family:'{}';font-size:{}pt;white-space:pre\">{}</span>\n",
        run.baseline.x,
        top,
        escape(&font_name),
        size,
        escape(&text)
    )
}

// ---------------------------------------------------------------------------
// Fixed-layout document wrapper (PSM/PPS pages → full HTML document)
// ---------------------------------------------------------------------------

/// A fixed-layout page: a PPS page plus the page box it was laid out in
/// (points, canonical top-left origin).
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLayoutPage {
    pub presentation: PagePresentation,
    pub width: f64,
    pub height: f64,
}

impl FixedLayoutPage {
    pub fn new(presentation: PagePresentation, width: f64, height: f64) -> Self {
        Self {
            presentation,
            width,
            height,
        }
    }
}

/// Lower a PSM document page-by-page to fixed-layout pages, taking each
/// page's width and height from the PSM `media_box`.
pub fn fixed_layout_pages_from_psm(document: &LayoutDocument) -> Vec<FixedLayoutPage> {
    crate::pps::lower_psm(document)
        .into_iter()
        .zip(document.pages.iter())
        .map(|(presentation, page)| FixedLayoutPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect()
}

/// Options for the full fixed-layout HTML document wrapper.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLayoutHtmlOptions {
    pub title: String,
    pub lang: String,
    /// Optional CSS embedded in a `<style>` element.
    pub css: Option<String>,
}

impl Default for FixedLayoutHtmlOptions {
    fn default() -> Self {
        Self {
            title: "Fixed Layout".to_string(),
            lang: "und".to_string(),
            css: None,
        }
    }
}

/// Render fixed-layout pages as a full HTML5 document. Each page keeps its
/// PSM geometry (absolutely positioned at its page box in points).
pub fn render_fixed_layout_html(pages: &[FixedLayoutPage]) -> String {
    render_fixed_layout_html_with(pages, &FixedLayoutHtmlOptions::default())
}

/// Render fixed-layout pages as a full HTML5 document with explicit options.
pub fn render_fixed_layout_html_with(
    pages: &[FixedLayoutPage],
    options: &FixedLayoutHtmlOptions,
) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!(
        "<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n",
        escape(&options.lang),
        escape(&options.title)
    ));
    if let Some(css) = &options.css {
        out.push_str("<style>\n");
        out.push_str(css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</style>\n");
    }
    out.push_str("</head>\n<body>\n<div class=\"arrolio-fixed-layout\">\n");
    for fixed in pages {
        out.push_str(&render_html(&fixed.presentation, fixed.width, fixed.height));
    }
    out.push_str("</div>\n</body>\n</html>\n");
    out
}

/// Lower a PSM document and render it as a full fixed-layout HTML document,
/// taking document metadata from the PSM document info and page geometry
/// from each page's `media_box`.
pub fn render_fixed_layout_html_from_psm(document: &LayoutDocument) -> String {
    let pages = fixed_layout_pages_from_psm(document);
    let options = FixedLayoutHtmlOptions {
        title: document.document.title.clone(),
        lang: document.document.lang.clone(),
        css: None,
    };
    render_fixed_layout_html_with(&pages, &options)
}

// ---------------------------------------------------------------------------
// Reflowable projection (Content + CSS → semantic HTML)
// ---------------------------------------------------------------------------

/// Options for the reflowable HTML projection.
#[derive(Debug, Clone, PartialEq)]
pub struct ReflowableHtmlOptions {
    /// Optional CSS stylesheet embedded in a `<style>` element.
    pub css: Option<String>,
    /// Emit a `<nav class="toc">` built from Section/Part headings.
    pub toc: bool,
    /// Overrides `content.meta.title`.
    pub title: Option<String>,
    /// Overrides `content.meta.lang`.
    pub lang: Option<String>,
}

impl Default for ReflowableHtmlOptions {
    fn default() -> Self {
        Self {
            css: None,
            toc: true,
            title: None,
            lang: None,
        }
    }
}

/// A heading collected from the Content tree for TOC/nav generation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeadingEntry {
    pub level: u32,
    pub id: String,
    pub title: String,
}

/// Collect Section and Part headings from a Content tree, in document
/// order. Titles are plain text (safe to reuse as link labels) and include
/// the section's schema-derived label when an active hierarchy is present
/// and the title does not already carry it. Sections at a level whose active
/// hierarchy sets `toc: false` are omitted (their descendants are still
/// collected).
pub(crate) fn collect_headings(content: &Content) -> Vec<HeadingEntry> {
    let hierarchy = hierarchy::effective_hierarchy(content);
    let mut headings = Vec::new();
    collect_headings_from_blocks(&content.body, hierarchy, &mut headings);
    headings
}

fn collect_headings_from_blocks(
    blocks: &[Block],
    hierarchy: Option<&HierarchySchema>,
    headings: &mut Vec<HeadingEntry>,
) {
    for block in blocks {
        match block {
            Block::Section(section) => {
                let included =
                    hierarchy.is_none_or(|schema| hierarchy::toc_included(schema, section.level));
                if included {
                    headings.push(HeadingEntry {
                        level: section.level.clamp(1, 6),
                        id: section.id.clone(),
                        title: heading_text(section, hierarchy.is_some()),
                    });
                }
                collect_headings_from_blocks(&section.blocks, hierarchy, headings);
            }
            Block::Part(part) => {
                if let Some(title) = &part.title {
                    headings.push(HeadingEntry {
                        level: 1,
                        id: part.id.clone(),
                        title: title.clone(),
                    });
                }
                if let Some(blocks) = &part.blocks {
                    collect_headings_from_blocks(blocks, hierarchy, headings);
                }
            }
            Block::Note(note) => collect_headings_from_blocks(&note.blocks, hierarchy, headings),
            Block::Example(example) => {
                collect_headings_from_blocks(&example.blocks, hierarchy, headings)
            }
            Block::Definition(definition) => {
                collect_headings_from_blocks(&definition.blocks, hierarchy, headings)
            }
            Block::Stanza(stanza) => {
                collect_headings_from_blocks(&stanza.blocks, hierarchy, headings)
            }
            Block::List(list) => {
                for item in &list.items {
                    if let Some(blocks) = &item.blocks {
                        collect_headings_from_blocks(blocks, hierarchy, headings);
                    }
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(blocks) = &cell.blocks {
                            collect_headings_from_blocks(blocks, hierarchy, headings);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The section's label when labels are active (a hierarchy schema is in
/// force) and the label is not already present at the start of the title.
fn heading_label(section: &Section, show_label: bool) -> Option<&str> {
    if !show_label {
        return None;
    }
    let label = section.label.as_deref()?.trim();
    if label.is_empty() {
        return None;
    }
    let title = inline_plain_text(&section.title);
    let title = title.trim();
    if title == label {
        return None;
    }
    if let Some(rest) = title.strip_prefix(label) {
        if rest.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
    }
    Some(label)
}

/// Plain-text heading title for TOC/nav labels, including the section label
/// when labels are active and the title does not already carry it.
fn heading_text(section: &Section, show_label: bool) -> String {
    let title = inline_plain_text(&section.title);
    match heading_label(section, show_label) {
        Some(label) if title.trim().is_empty() => label.to_string(),
        Some(label) => format!("{label} {title}"),
        None => title,
    }
}

/// Rendered heading contents, including the section label when labels are
/// active and the title does not already carry it.
fn heading_contents(section: &Section, show_label: bool) -> String {
    let Some(label) = heading_label(section, show_label) else {
        return render_inlines(&section.title);
    };
    if inline_plain_text(&section.title).trim().is_empty() {
        escape(label)
    } else {
        format!("{} {}", escape(label), render_inlines(&section.title))
    }
}

/// Render the Content body as a reflowable semantic HTML fragment (no
/// document wrapper, no layout geometry).
pub fn render_reflowable_body(content: &Content) -> String {
    let hierarchy = hierarchy::effective_hierarchy(content);
    render_blocks(&content.body, hierarchy)
}

/// Render a Content document as a full reflowable HTML5 document with
/// default options (TOC enabled, no embedded CSS).
pub fn render_reflowable_html(content: &Content) -> String {
    render_reflowable_html_with(content, &ReflowableHtmlOptions::default())
}

/// Render a Content document as a full reflowable HTML5 document. Layout
/// comes exclusively from the semantic blocks and the optional caller CSS —
/// never from PSM/PPS.
pub fn render_reflowable_html_with(content: &Content, options: &ReflowableHtmlOptions) -> String {
    let lang = options
        .lang
        .clone()
        .or_else(|| content.meta.lang.clone())
        .unwrap_or_else(|| "und".to_string());
    let title = options
        .title
        .clone()
        .or_else(|| content.meta.title.clone())
        .or_else(|| {
            content
                .publication
                .as_ref()
                .map(|publication| publication.title.clone())
        })
        .unwrap_or_else(|| "Untitled".to_string());
    let dir = match content.meta.direction {
        Some(Direction::Ltr) => " dir=\"ltr\"",
        Some(Direction::Rtl) => " dir=\"rtl\"",
        None => "",
    };
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!(
        "<html lang=\"{}\"{dir}>\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n",
        escape(&lang),
        escape(&title)
    ));
    if let Some(css) = &options.css {
        out.push_str("<style>\n");
        out.push_str(css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</style>\n");
    }
    out.push_str("</head>\n<body>\n");
    if options.toc {
        let headings = collect_headings(content);
        if !headings.is_empty() {
            out.push_str(&render_toc(&headings, ""));
        }
    }
    out.push_str("<main class=\"arrolio-content\">\n");
    let hierarchy = hierarchy::effective_hierarchy(content);
    out.push_str(&render_blocks(&content.body, hierarchy));
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn render_toc(headings: &[HeadingEntry], href_prefix: &str) -> String {
    let mut out = String::new();
    out.push_str("<nav class=\"toc\" aria-label=\"Table of contents\">\n<h2>Contents</h2>\n<ol>\n");
    for heading in headings {
        let href = format!("{href_prefix}#{}", heading.id);
        out.push_str(&format!(
            "<li class=\"toc-level-{}\"><a href=\"{}\">{}</a></li>\n",
            heading.level,
            escape(&href),
            escape(&heading.title)
        ));
    }
    out.push_str("</ol>\n</nav>\n");
    out
}

fn render_blocks(blocks: &[Block], hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str(&render_block(block, hierarchy));
    }
    out
}

fn render_block(block: &Block, hierarchy: Option<&HierarchySchema>) -> String {
    match block {
        Block::Section(section) => {
            let level = section.level.clamp(1, 6);
            let mut attrs = format!(
                "<section id=\"{}\" class=\"section\" data-level=\"{}\"",
                escape(&section.id),
                section.level
            );
            if let Some(level_name) = section
                .level_name
                .as_deref()
                .filter(|name| !name.is_empty())
            {
                attrs.push_str(&format!(" data-level-name=\"{}\"", escape(level_name)));
            }
            if let Some(label) = section.label.as_deref().filter(|label| !label.is_empty()) {
                attrs.push_str(&format!(" data-label=\"{}\"", escape(label)));
            }
            let mut out = format!("{attrs}>\n");
            out.push_str(&format!(
                "<h{level}>{}</h{level}>\n",
                heading_contents(section, hierarchy.is_some())
            ));
            out.push_str(&render_blocks(&section.blocks, hierarchy));
            out.push_str("</section>\n");
            out
        }
        Block::Para(para) => format!(
            "<p id=\"{}\">{}</p>\n",
            escape(&para.id),
            render_inlines(&para.inlines)
        ),
        Block::List(list) => render_list(list, hierarchy),
        Block::Table(table) => render_table(table, hierarchy),
        Block::Figure(figure) => {
            let mut out = format!("<figure id=\"{}\">\n", escape(&figure.id));
            match &figure.content {
                FigureContent::Image(image) => {
                    let alt = image.alt.as_deref().unwrap_or("");
                    out.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\"/>\n",
                        escape(&image.resource),
                        escape(alt)
                    ));
                }
                FigureContent::Drawing { drawing } => {
                    let trimmed = drawing.trim();
                    if trimmed.to_ascii_lowercase().starts_with("<svg") {
                        out.push_str(trimmed);
                        out.push('\n');
                    } else {
                        out.push_str(&format!(
                            "<div class=\"drawing\">{}</div>\n",
                            escape(drawing)
                        ));
                    }
                }
            }
            if let Some(caption) = &figure.caption {
                out.push_str(&format!(
                    "<figcaption>{}</figcaption>\n",
                    render_inlines(caption)
                ));
            }
            out.push_str("</figure>\n");
            out
        }
        Block::Formula(formula) => {
            let math = formula.mathml.trim();
            let mathml = if math.starts_with("<math") {
                formula.mathml.clone()
            } else {
                format!(
                    "<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{}</math>",
                    formula.mathml
                )
            };
            format!(
                "<div id=\"{}\" class=\"formula\">{mathml}</div>\n",
                escape(&formula.id)
            )
        }
        Block::Note(note) => format!(
            "<aside id=\"{}\" class=\"note\">\n{}</aside>\n",
            escape(&note.id),
            render_blocks(&note.blocks, hierarchy)
        ),
        Block::Example(example) => format!(
            "<aside id=\"{}\" class=\"example\">\n{}</aside>\n",
            escape(&example.id),
            render_blocks(&example.blocks, hierarchy)
        ),
        Block::Definition(definition) => format!(
            "<dl id=\"{}\">\n<dt>{}</dt>\n<dd>\n{}</dd>\n</dl>\n",
            escape(&definition.id),
            render_inlines(&definition.term),
            render_blocks(&definition.blocks, hierarchy)
        ),
        Block::VerseLine(line) => format!(
            "<div id=\"{}\" class=\"verse-line\">{}</div>\n",
            escape(&line.id),
            render_inlines(&line.inlines)
        ),
        Block::Stanza(stanza) => format!(
            "<div id=\"{}\" class=\"stanza\">\n{}</div>\n",
            escape(&stanza.id),
            render_blocks(&stanza.blocks, hierarchy)
        ),
        Block::TextBlock(text_block) => format!(
            "<div id=\"{}\" class=\"text-block\">{}</div>\n",
            escape(&text_block.id),
            render_inlines(&text_block.inlines)
        ),
        Block::Part(part) => {
            let mut out = format!(
                "<section id=\"{}\" class=\"part\" data-number=\"{}\">\n",
                escape(&part.id),
                part.number
            );
            if let Some(title) = &part.title {
                out.push_str(&format!(
                    "<h1 class=\"part-title\">{}</h1>\n",
                    escape(title)
                ));
            }
            if let Some(blocks) = &part.blocks {
                out.push_str(&render_blocks(blocks, hierarchy));
            }
            out.push_str("</section>\n");
            out
        }
        Block::Construct(construct) => {
            let mut inner = String::new();
            if let Some(data) = &construct.data {
                if let Some(text) = data.get("text").and_then(|value| value.as_str()) {
                    inner = escape(text);
                }
            }
            format!(
                "<div id=\"{}\" class=\"construct\" data-role=\"{}\">{inner}</div>\n",
                escape(&construct.id),
                escape(&construct.role)
            )
        }
    }
}

fn render_list(list: &List, hierarchy: Option<&HierarchySchema>) -> String {
    let tag = if list.ordered.unwrap_or(false) {
        "ol"
    } else {
        "ul"
    };
    let mut out = format!("<{tag} id=\"{}\">\n", escape(&list.id));
    for item in &list.items {
        out.push_str(&format!("<li id=\"{}\">", escape(&item.id)));
        if let Some(inlines) = &item.inlines {
            out.push_str(&render_inlines(inlines));
        }
        if let Some(blocks) = &item.blocks {
            out.push_str(&render_blocks(blocks, hierarchy));
        }
        out.push_str("</li>\n");
    }
    out.push_str(&format!("</{tag}>\n"));
    out
}

fn render_table(table: &Table, hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = format!("<table id=\"{}\">\n", escape(&table.id));
    let header_count = table
        .header_rows
        .map_or(0, |count| count as usize)
        .min(table.rows.len());
    let (header_rows, body_rows) = table.rows.split_at(header_count);
    if !header_rows.is_empty() {
        out.push_str("<thead>\n");
        for row in header_rows {
            out.push_str(&render_table_row(row, true, hierarchy));
        }
        out.push_str("</thead>\n");
    }
    if !body_rows.is_empty() {
        out.push_str("<tbody>\n");
        for row in body_rows {
            out.push_str(&render_table_row(row, false, hierarchy));
        }
        out.push_str("</tbody>\n");
    }
    out.push_str("</table>\n");
    out
}

fn render_table_row(row: &TableRow, header: bool, hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = format!("<tr id=\"{}\">", escape(&row.id));
    for cell in &row.cells {
        out.push_str(&render_table_cell(cell, header, hierarchy));
    }
    out.push_str("</tr>\n");
    out
}

fn render_table_cell(
    cell: &TableCell,
    header: bool,
    hierarchy: Option<&HierarchySchema>,
) -> String {
    let tag = if header { "th" } else { "td" };
    let mut attrs = format!(" id=\"{}\"", escape(&cell.id));
    if let Some(colspan) = cell.colspan {
        if colspan > 0 {
            attrs.push_str(&format!(" colspan=\"{colspan}\""));
        }
    }
    if let Some(rowspan) = cell.rowspan {
        if rowspan > 0 {
            attrs.push_str(&format!(" rowspan=\"{rowspan}\""));
        }
    }
    if header {
        attrs.push_str(" scope=\"col\"");
    }
    let mut inner = String::new();
    if let Some(inlines) = &cell.inlines {
        inner.push_str(&render_inlines(inlines));
    }
    if let Some(blocks) = &cell.blocks {
        inner.push_str(&render_blocks(blocks, hierarchy));
    }
    format!("<{tag}{attrs}>{inner}</{tag}>\n")
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        out.push_str(&render_inline(inline));
    }
    out
}

fn render_inline(inline: &Inline) -> String {
    match inline {
        Inline::Text(text) => escape(&text.text),
        Inline::Span(span) => {
            let role = escape(&span.role);
            let id = span
                .id
                .as_deref()
                .map(|id| format!(" id=\"{}\"", escape(id)))
                .unwrap_or_default();
            format!(
                "<span class=\"{role}\" data-role=\"{role}\"{id}>{}</span>",
                render_inlines(&span.inlines)
            )
        }
        Inline::Link(link) => format!(
            "<a href=\"{}\">{}</a>",
            escape(&link.target),
            render_inlines(&link.inlines)
        ),
        Inline::Xref(xref) => {
            let (target, href, label) = xref_parts(xref);
            format!(
                "<a class=\"xref\" href=\"{}\" data-target=\"{}\">{}</a>",
                escape(&href),
                escape(&target),
                escape(&label)
            )
        }
        Inline::NoteRef(note_ref) => {
            let id = escape(&note_ref.annotation_id);
            format!("<a class=\"noteref\" href=\"#{id}\" data-annotation-id=\"{id}\">{id}</a>")
        }
        Inline::Ruby(ruby) => format!(
            "<ruby><rb>{}</rb><rt>{}</rt></ruby>",
            render_inlines(&ruby.base),
            render_inlines(&ruby.annotation)
        ),
    }
}

/// Resolve an Xref into `(data-target, href, label)`.
fn xref_parts(xref: &Xref) -> (String, String, String) {
    match &xref.target {
        XrefTarget::Text(target) => {
            let href = resolve_xref_href(target);
            let label = xref.text.clone().unwrap_or_else(|| target.clone());
            (target.clone(), href, label)
        }
        XrefTarget::Structured(map) => {
            let lookup = |key: &str| {
                map.get(key)
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            };
            let raw_target = lookup("target")
                .or_else(|| lookup("id"))
                .or_else(|| lookup("node"))
                .or_else(|| lookup("href"))
                .unwrap_or_default();
            let href = match lookup("href") {
                Some(href) => href,
                None => resolve_xref_href(&raw_target),
            };
            let label = xref
                .text
                .clone()
                .or_else(|| lookup("text"))
                .unwrap_or_else(|| raw_target.clone());
            (raw_target, href, label)
        }
    }
}

fn resolve_xref_href(target: &str) -> String {
    if target.starts_with('#') || target.contains(':') || target.contains('/') {
        target.to_string()
    } else {
        format!("#{target}")
    }
}

/// Plain-text projection of inline content (used for TOC/nav labels, where
/// nested anchors are not allowed).
fn inline_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Span(span) => out.push_str(&inline_plain_text(&span.inlines)),
            Inline::Link(link) => out.push_str(&inline_plain_text(&link.inlines)),
            Inline::Xref(xref) => out.push_str(&xref_parts(xref).2),
            Inline::NoteRef(note_ref) => out.push_str(&note_ref.annotation_id),
            Inline::Ruby(ruby) => {
                out.push_str(&inline_plain_text(&ruby.base));
                out.push_str(&inline_plain_text(&ruby.annotation));
            }
        }
    }
    out
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
