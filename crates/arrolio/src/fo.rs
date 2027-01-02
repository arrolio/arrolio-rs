//! XSL-FO 1.1 front end (mirroring Ruby `Arrolio::Frontend::Fo::Compiler`
//! and extended toward the design's FO coverage): page masters and
//! page-sequence-masters compile to `PageMaster`s, page sequences and static
//! content to `PageSequenceStart` templates plus running streams, and flow
//! objects to typed flowables (`Text`, `List`, `Table`, `Image`, `Group`,
//! `PositionedBlock`, footnote markers). Unsupported elements, properties,
//! values and vendor extensions emit typed ARO-FO-001/002/003 diagnostics.
//! XML parsing rides libleptris through the `leptris` crate's SAX face.
//!
//! Mapping decisions (the model is fixed; FO constructs without a model field
//! become typed `Style.extra` entries, `Generated.extra` entries, or typed
//! diagnostics):
//!
//! * `fo:simple-page-master` → `PageMaster` (`size`, `margins`, `bleed`,
//!   `regions`, `columns`). `fo:region-body` margins accumulate into the page
//!   margins; region `extent` → `RegionSpec.extent`, `display-align` →
//!   `RegionSpec.alignment`, `precedence` → `Generated.extra
//!   ["region_precedence"]`.
//! * `fo:page-sequence-master` has no model type: its references are recorded
//!   in `Generated.extra["page_master_sequence"]`, and page pseudo masters are
//!   derived as clones of the referenced simple masters keyed
//!   `<name>:first` (single / `page-position="first"`), `<name>:left`
//!   (`odd-or-even="even"`), `<name>:right` (`odd-or-even="odd"`) and
//!   `<name>` (repeatable / rest). `page-position="last"` and blank-page
//!   conditionals have no pseudo class and are diagnosed.
//! * `fo:static-content` → a `StreamSpec { flow: running:<flow-name>, target:
//!   <region> }` plus `Generated.extra["static_content"]`; the `before`/`after`
//!   regions also become `PageSequenceStart` header/footer templates, with
//!   `fo:page-number` compiling to `%d` and `fo:page-number-citation` to a
//!   target spec + `{{page-number-citation:<ref-id>}}` placeholder. The
//!   page-sequence `format` token is carried to the engine (`一` selects the
//!   FOP-fork Japanese kanji page-number formatter; `1`, zero-padded, roman
//!   and alphabetic tokens are also supported).
//! * `fo:block` style properties project to `TextStyle` where a field exists;
//!   the full model `Style` (including `font_weight`, `font_style`,
//!   `writing_mode`, `breaks`, `keep`, `indent`, `space`, and `extra` entries
//!   for `border-*`/`padding-*`, `text-transform`, `vertical-align`,
//!   `keep-with-previous`, `text-decoration`, `initial-property-set`, …) is
//!   stored in `LayoutSpec.styles` under the element `id` or a deterministic
//!   `fo-<element>-<n>` key and registered as a `Rule`.
//! * `fo:leader` with `leader-pattern="dots"` compiles to a dot-leader run;
//!   `fo:footnote`/`fo:footnote-body` to `Footnote` + `FootnoteMarkerFlowable`;
//!   `fo:marker`/`fo:retrieve-marker` to `Generated.extra["markers"]` and a
//!   `{{retrieve-marker:<class>}}` placeholder; `fo:bookmark` to
//!   `Generated.bookmarks`; `fo:title` to `LayoutSpec.publication.title`.
//! * `fo:page-sequence` emits a `PageSequenceStart` flowable (role =
//!   `master-reference`) followed by its flow content; `fo:flow` records a
//!   body `StreamSpec` bound to the flow region.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;

use leptris::sax;
use serde_json::{Map, Value};

use crate::axf;
use crate::common::{
    Alignment, BoxEdges, BreakValue, Breaks, DecorationKind, FontStyle, FontWeight, Indent, Keep,
    Length, LengthUnit, Size, Space, Style, TextCombineUpright, TextOrientation, WritingMode,
};
use crate::diagnostics::{Diagnostic, Severity};
use crate::engine::{layout_flowables_with_context_and_options, LayoutOptions};
use crate::error::ModelError;
use crate::flow_context::FlowContext;
use crate::flowables::{
    Flowable, Footnote, FootnoteMarkerFlowable, GroupFlowable, ImageFlowable, ListFlowable,
    ListItem, ListKind, ListMarker, PageBreak, PageSequenceStart, PositionedBlock, Spacer,
    StaticFurniture, TextFlowable, TextStyle, TocLineFlowable,
};
use crate::layoutspec::{
    BookmarkSpec, Columns, Flow, Generated, LayoutSpec, Margins, PageMaster, PageSize,
    PageSizeName, PublicationSpec, RegionSide, RegionSpec, Rule, Selector, SelectorItem,
    StreamSpec, StreamTarget, TargetSpec,
};
use crate::psm::DocumentInfo;
use crate::resolver::{resolve_layout, ResolutionOutcome, ResolutionState, DEFAULT_MAX_PASSES};
use crate::table::{Table, TableCell, TableFlowable, TableFootnote, TableRow, VerticalAlign};
use crate::textlayout::{BaselineShift, ParagraphRun};

const LEADER_CHAR: char = TocLineFlowable::LEADER_CHAR;
const DEFAULT_LETTER_WIDTH: f64 = 612.0;
const DEFAULT_LETTER_HEIGHT: f64 = 792.0;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Element {
    prefix: String,
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn is_fo_element(element: &Element) -> bool {
    element.prefix.is_empty() || element.prefix == "fo"
}

fn is_vendor_element(element: &Element) -> bool {
    !element.prefix.is_empty() && element.prefix != "fo"
}

fn is_block_level_element(element: &Element) -> bool {
    if is_vendor_element(element) {
        return false;
    }
    match element.name.as_str() {
        "block" | "block-container" | "list-block" | "table" => true,
        "wrapper" => element
            .children
            .iter()
            .any(|child| matches!(child, Node::Element(e) if is_block_level_element(e))),
        _ => false,
    }
}

#[derive(Default)]
struct TreeBuilder {
    stack: Vec<Element>,
    root: Option<Element>,
}

impl TreeBuilder {
    fn start(&mut self, qname: &str, attributes: &[(String, String)]) {
        let (prefix, name) = match qname.split_once(':') {
            Some((prefix, name)) => (prefix.to_string(), name.to_string()),
            None => (String::new(), qname.to_string()),
        };
        let attributes = attributes
            .iter()
            .filter(|(key, _)| !key.starts_with("xmlns"))
            .cloned()
            .collect();
        self.stack.push(Element {
            prefix,
            name,
            attributes,
            children: Vec::new(),
        });
    }

    fn text(&mut self, text: &str) {
        if let Some(parent) = self.stack.last_mut() {
            if !text.is_empty() {
                parent.children.push(Node::Text(text.to_string()));
            }
        }
    }

    fn end(&mut self) {
        if let Some(element) = self.stack.pop() {
            if let Some(parent) = self.stack.last_mut() {
                parent.children.push(Node::Element(element));
            } else {
                self.root = Some(element);
            }
        }
    }
}

fn parse_xml(xml: &str) -> Result<Element, ModelError> {
    let builder = Rc::new(RefCell::new(TreeBuilder::default()));
    let mut handler = sax::Handler::default();
    {
        let builder = Rc::clone(&builder);
        handler.start_element = Some(Box::new(move |qname, attributes| {
            builder.borrow_mut().start(qname, attributes);
        }));
    }
    {
        let builder = Rc::clone(&builder);
        handler.end_element = Some(Box::new(move |_| builder.borrow_mut().end()));
    }
    {
        let builder = Rc::clone(&builder);
        handler.characters = Some(Box::new(move |text| builder.borrow_mut().text(text)));
    }
    {
        let builder = Rc::clone(&builder);
        handler.cdata = Some(Box::new(move |text| builder.borrow_mut().text(text)));
    }
    sax::parse(xml.as_bytes(), &mut handler).map_err(|error| {
        ModelError::Validation(format!("FO front end could not parse XML: {error}"))
    })?;
    let mut builder = builder.borrow_mut();
    builder.root.take().ok_or_else(|| {
        ModelError::Validation("FO front end expects an fo:root document".to_string())
    })
}

#[derive(Debug, Clone)]
pub struct FoCompile {
    pub layout_spec: LayoutSpec,
    pub flowables: Vec<Flowable>,
    pub default_page_master: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Options controlling FO compilation of external resources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoCompileOptions {
    /// Directory relative `fo:external-graphic` `src` references resolve
    /// against when they are not absolute or URI-qualified.
    pub base_dir: Option<PathBuf>,
}

pub fn compile(xml: &str) -> Result<FoCompile, ModelError> {
    compile_with_options(xml, &FoCompileOptions::default())
}

/// Compiles XSL-FO 1.1 XML with explicit resource resolution options.
pub fn compile_with_options(
    xml: &str,
    options: &FoCompileOptions,
) -> Result<FoCompile, ModelError> {
    let root = parse_xml(xml)?;
    if root.name != "root" {
        return Err(ModelError::Validation(
            "FO front end expects an fo:root document".to_string(),
        ));
    }
    let mut context = Context {
        base_dir: options.base_dir.clone(),
        ..Context::default()
    };
    context.initialize_root_style(&root);
    for child in &root.children {
        let Node::Element(element) = child else {
            continue;
        };
        if !is_fo_element(element) {
            context.unsupported_element(element);
            continue;
        }
        match element.name.as_str() {
            "layout-master-set" => context.compile_layout_master_set(element),
            "page-sequence" => context.compile_page_sequence(element),
            "declarations" => context.compile_declarations(element),
            "bookmark-tree" => {
                context.check_attributes(element, &["id"]);
                for child in &element.children {
                    if let Node::Element(bookmark) = child {
                        if is_fo_element(bookmark) && bookmark.name == "bookmark" {
                            context.compile_bookmark(bookmark, 1);
                        } else {
                            context.unsupported_element(bookmark);
                        }
                    }
                }
            }
            _ => context.unsupported_element(element),
        }
    }
    context.resolve_page_sequence_masters();
    if let Some(reference) = context.page_master_reference.clone() {
        if !context.templates.contains_key(&reference)
            && !context.psm_default.contains_key(&reference)
        {
            context.diagnose(
                "ARO-FO-002",
                format!("Unknown XSL-FO master-reference \"{reference}\" on <fo:page-sequence>"),
            );
        }
    }
    let default_page_master = context
        .page_master_reference
        .clone()
        .filter(|name| context.templates.contains_key(name))
        .or_else(|| {
            context
                .page_master_reference
                .as_ref()
                .and_then(|name| context.psm_default.get(name))
                .filter(|name| context.templates.contains_key(*name))
                .cloned()
        })
        .or_else(|| context.templates.keys().next().cloned())
        .ok_or_else(|| {
            ModelError::Validation("FO front end found no fo:simple-page-master".to_string())
        })?;
    let layout_spec = context.build_layout_spec();
    Ok(FoCompile {
        layout_spec,
        flowables: std::mem::take(&mut context.flowables),
        default_page_master,
        diagnostics: std::mem::take(&mut context.diagnostics),
    })
}

#[derive(Debug, Clone, Default)]
struct SpaceParts {
    plain: Option<f64>,
    minimum: Option<f64>,
    maximum: Option<f64>,
    optimum: Option<f64>,
}

impl SpaceParts {
    fn resolved(&self) -> Option<f64> {
        self.plain
            .or(self.optimum)
            .or(self.minimum)
            .or(self.maximum)
    }
}

#[derive(Debug, Clone, Default)]
struct FoStyle {
    font_name: Option<String>,
    font_fallbacks: Option<Vec<String>>,
    font_size: Option<f64>,
    fill_color: Option<String>,
    background_color: Option<String>,
    font_weight: Option<FontWeight>,
    font_style: Option<FontStyle>,
    underline: Option<bool>,
    overline: Option<bool>,
    line_through: Option<bool>,
    text_decoration: Option<Vec<String>>,
    line_spacing: Option<f64>,
    line_pitch: Option<f64>,
    align: Option<Alignment>,
    margin_top: Option<f64>,
    margin_bottom: Option<f64>,
    margin_left: Option<f64>,
    margin_right: Option<f64>,
    space_before: SpaceParts,
    space_after: SpaceParts,
    widows: Option<u32>,
    orphans: Option<u32>,
    keep_together: Option<bool>,
    /// `keep-together.within-line="always"` (FOP extension): runs produced
    /// under this inline cannot be broken across lines.
    keep_together_within_line: bool,
    keep_with_next: Option<bool>,
    keep_with_previous: Option<bool>,
    page_break_before: Option<bool>,
    page_break_after: Option<bool>,
    break_before: Option<BreakValue>,
    break_after: Option<BreakValue>,
    break_inside: Option<BreakValue>,
    writing_mode: Option<WritingMode>,
    text_orientation: Option<TextOrientation>,
    text_combine_upright: Option<TextCombineUpright>,
    text_autospace: Option<bool>,
    font_kerning: Option<bool>,
    indent: Option<f64>,
    text_transform: Option<String>,
    vertical_align: Option<String>,
    alignment_baseline: Option<String>,
    baseline_shift: Option<BaselineShift>,
    baseline_shift_raw: Option<String>,
    initial_property_set: Option<Map<String, Value>>,
    extra: BTreeMap<String, Value>,
}

impl FoStyle {
    /// Family name with the Bold/Italic variant suffix used by the font
    /// registry ("Times New Roman Bold", "Times New Roman Italic",
    /// "Times New Roman BoldItalic").
    fn styled_font_name(&self) -> Option<String> {
        let base = self.font_name.as_ref()?;
        if base.contains("Bold")
            || base.contains("Italic")
            || crate::font::Resolver::standard_14(base)
        {
            return Some(base.clone());
        }
        let bold = match &self.font_weight {
            Some(FontWeight::Name(name)) => matches!(name.as_str(), "bold" | "bolder"),
            Some(FontWeight::Number(value)) => *value >= 600.0,
            None => false,
        };
        let italic = matches!(
            self.font_style,
            Some(FontStyle::Italic) | Some(FontStyle::Oblique)
        );
        Some(match (bold, italic) {
            (true, true) => format!("{base} BoldItalic"),
            (true, false) => format!("{base} Bold"),
            (false, true) => format!("{base} Italic"),
            (false, false) => base.clone(),
        })
    }

    fn to_text_style(&self) -> TextStyle {
        let mut style = TextStyle::default();
        if let Some(name) = self.styled_font_name() {
            style.font_name = name;
        }
        if let Some(fallbacks) = &self.font_fallbacks {
            style.font_fallbacks = fallbacks.clone();
        }
        if let Some(size) = self.font_size {
            style.font_size = size;
        }
        if let Some(color) = &self.fill_color {
            style.fill_color = Some(color.clone());
        }
        if let Some(value) = self.underline {
            style.underline = value;
        }
        if let Some(value) = self.overline {
            style.overline = value;
        }
        if let Some(value) = self.line_spacing {
            style.line_spacing = value;
        }
        if let Some(value) = self.line_pitch {
            style.line_pitch = Some(value);
        }
        if let Some(align) = self.align {
            style.align = align;
        }
        if let Some(mode) = self.writing_mode {
            style.writing_mode = mode;
        }
        if let Some(orientation) = self.text_orientation {
            style.text_orientation = orientation;
        }
        style.combine_upright = self.text_combine_upright;
        style.text_autospace = self.text_autospace.unwrap_or(false);
        style.font_kerning = self.font_kerning.unwrap_or(false);
        style.line_break = crate::flowables::LineBreak::KnuthPlass;
        style.margin_top = self
            .space_before
            .resolved()
            .or(self.margin_top)
            .unwrap_or(0.0);
        style.margin_bottom = self
            .space_after
            .resolved()
            .or(self.margin_bottom)
            .unwrap_or(0.0);
        style.margin_left = self.margin_left.unwrap_or(0.0);
        style.margin_right = self.margin_right.unwrap_or(0.0);
        style.text_indent = self.indent.unwrap_or(0.0);
        if let Some(widows) = self.widows {
            style.widows = widows;
        }
        style.keep_together =
            self.keep_together.unwrap_or(false) || self.break_inside == Some(BreakValue::Avoid);
        if let Some(value) = self.keep_with_next {
            style.keep_with_next = value;
        }
        style.page_break_before = self.page_break_before.unwrap_or(false);
        style.page_break_after = self.page_break_after.unwrap_or(false);
        style
    }

    fn run(
        &self,
        text: String,
        href: Option<String>,
        baseline_override: Option<BaselineShift>,
    ) -> ParagraphRun {
        // Drop runs made only of zero-width formatting characters (the
        // white 1pt spacer inlines the FO generator emits before MathML).
        let mut text = if !text.is_empty()
            && text
                .chars()
                .all(|c| matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}'))
        {
            String::new()
        } else {
            text
        };
        if let Some(transform) = self.text_transform.as_deref() {
            text = apply_text_transform(&text, transform);
        }
        let style = self.to_text_style();
        let space_width = (style.font_size * 0.25).max(1.0);
        let padding = |key: &str| -> String {
            let Some(raw) = self.extra.get(key).and_then(Value::as_str) else {
                return String::new();
            };
            let Some(points) = length(raw) else {
                return String::new();
            };
            if points <= 0.0 {
                return String::new();
            }
            let count = ((points / space_width).round() as usize).max(1);
            "\u{00a0}".repeat(count)
        };
        let padding_left = padding("padding_left");
        let padding_right = padding("padding_right");
        if !padding_left.is_empty() || !padding_right.is_empty() {
            text = format!("{padding_left}{text}{padding_right}");
        }
        let mut run = ParagraphRun::plain(text, style.font_size);
        run.no_break = self.keep_together_within_line;
        run.font = Some(style.font_name.clone());
        run.font_fallbacks = style.font_fallbacks.clone();
        run.fill_color = style.fill_color.clone();
        run.underline = style.underline;
        run.overline = style.overline;
        run.emphasis_dot = style.emphasis_dot;
        run.wavy = style.wavy;
        run.side_line = style.side_line.clone();
        run.font_kerning = style.font_kerning;
        run.hyphenate = style.hyphenate;
        run.hyphenation_lang = style.hyphenation_lang.clone();
        run.baseline_shift = baseline_override.or(self.baseline_shift);
        run.href = href;
        run
    }

    fn to_common_style(&self) -> Style {
        let text = self.to_text_style();
        let mut style = Style::default();
        if self.font_name.is_some() {
            style.font = Some(text.font_name.clone());
        }
        if self.font_fallbacks.is_some() {
            style.font_fallbacks = self.font_fallbacks.clone();
        }
        if self.font_size.is_some() {
            style.size = Some(length_value(text.font_size));
        }
        if let Some(spacing) = self.line_spacing {
            style.leading = Some(length_value(text.font_size * spacing));
        } else if let Some(pitch) = self.line_pitch {
            style.leading = Some(length_value(pitch));
        }
        if let Some(color) = &self.fill_color {
            style.color = Some(color.clone());
        }
        if let Some(background) = &self.background_color {
            style.background_color = Some(background.clone());
        }
        style.font_weight = self.font_weight.clone();
        style.font_style = self.font_style;
        if let Some(align) = self.align {
            if !matches!(align, Alignment::Top | Alignment::Bottom) {
                style.align = Some(align);
            }
        }
        if self.underline == Some(true) {
            style.decoration = Some(DecorationKind::Underline);
        } else if self.overline == Some(true) {
            style.decoration = Some(DecorationKind::Overline);
        }
        style.writing_mode = self.writing_mode;
        style.text_orientation = self.text_orientation;
        style.text_combine_upright = self.text_combine_upright;
        style.text_autospace = self.text_autospace;
        style.font_kerning = self.font_kerning;
        if let Some(indent) = self.indent {
            style.indent = Some(Indent::Length(length_value(indent)));
        }
        let before = self.space_before.resolved();
        let after = self.space_after.resolved();
        if before.is_some() || after.is_some() {
            style.space = Some(Space {
                before: before.map(length_value),
                after: after.map(length_value),
            });
        }
        if self.break_before.is_some() || self.break_after.is_some() || self.break_inside.is_some()
        {
            style.breaks = Some(Breaks {
                before: self.break_before,
                after: self.break_after,
                inside: self.break_inside,
            });
        }
        if self.keep_with_next.is_some()
            || self.keep_together.is_some()
            || self.widows.is_some()
            || self.orphans.is_some()
        {
            style.keep = Some(Keep {
                with_next: self.keep_with_next,
                together: self.keep_together,
                first: None,
                last: None,
                widows: self.widows,
                orphans: self.orphans,
            });
        }
        let mut extra: Map<String, Value> = self
            .extra
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if let Some(tokens) = &self.text_decoration {
            if !tokens.is_empty() {
                extra.insert(
                    "text_decoration".to_string(),
                    Value::Array(tokens.iter().cloned().map(Value::String).collect()),
                );
            }
            if self.line_through == Some(true) {
                extra.insert(
                    "text_decoration_line_through".to_string(),
                    Value::Bool(true),
                );
            }
        }
        if let Some(transform) = &self.text_transform {
            extra.insert(
                "text_transform".to_string(),
                Value::String(transform.clone()),
            );
        }
        if let Some(align) = &self.vertical_align {
            extra.insert("vertical_align".to_string(), Value::String(align.clone()));
        }
        if let Some(baseline) = &self.alignment_baseline {
            extra.insert(
                "alignment_baseline".to_string(),
                Value::String(baseline.clone()),
            );
        }
        if let Some(raw) = &self.baseline_shift_raw {
            extra.insert("baseline_shift".to_string(), Value::String(raw.clone()));
        }
        if let Some(value) = self.keep_with_previous {
            extra.insert("keep_with_previous".to_string(), Value::Bool(value));
        }
        if let Some(right) = self.margin_right {
            extra.insert("margin_right".to_string(), Value::from(right));
        }
        if let Some(initial) = &self.initial_property_set {
            extra.insert(
                "initial_property_set".to_string(),
                Value::Object(initial.clone()),
            );
        }
        style.extra = extra;
        style
    }

    /// Overlays the inheritable properties set on `other` onto this style.
    fn merged_with(&self, other: &FoStyle) -> FoStyle {
        let mut merged = self.inherited();
        if other.font_name.is_some() {
            merged.font_name = other.font_name.clone();
        }
        if other.font_fallbacks.is_some() {
            merged.font_fallbacks = other.font_fallbacks.clone();
        }
        if other.font_size.is_some() {
            merged.font_size = other.font_size;
        }
        if other.fill_color.is_some() {
            merged.fill_color = other.fill_color.clone();
        }
        if other.font_weight.is_some() {
            merged.font_weight = other.font_weight.clone();
        }
        if other.font_style.is_some() {
            merged.font_style = other.font_style;
        }
        if other.line_spacing.is_some() {
            merged.line_spacing = other.line_spacing;
        }
        if other.line_pitch.is_some() {
            merged.line_pitch = other.line_pitch;
        }
        if other.align.is_some() {
            merged.align = other.align;
        }
        if other.widows.is_some() {
            merged.widows = other.widows;
        }
        if other.orphans.is_some() {
            merged.orphans = other.orphans;
        }
        if other.writing_mode.is_some() {
            merged.writing_mode = other.writing_mode;
        }
        if other.text_orientation.is_some() {
            merged.text_orientation = other.text_orientation;
        }
        if other.text_combine_upright.is_some() {
            merged.text_combine_upright = other.text_combine_upright;
        }
        if other.text_autospace.is_some() {
            merged.text_autospace = other.text_autospace;
        }
        if other.font_kerning.is_some() {
            merged.font_kerning = other.font_kerning;
        }
        if other.indent.is_some() {
            merged.indent = other.indent;
        }
        if other.text_transform.is_some() {
            merged.text_transform = other.text_transform.clone();
        }
        merged
    }

    /// The subset of properties that XSL-FO inherits into descendants.
    fn inherited(&self) -> FoStyle {
        FoStyle {
            font_name: self.font_name.clone(),
            font_fallbacks: self.font_fallbacks.clone(),
            font_size: self.font_size,
            fill_color: self.fill_color.clone(),
            font_weight: self.font_weight.clone(),
            font_style: self.font_style,
            line_spacing: self.line_spacing,
            line_pitch: self.line_pitch,
            align: self.align,
            widows: self.widows,
            orphans: self.orphans,
            writing_mode: self.writing_mode,
            text_orientation: self.text_orientation,
            text_combine_upright: self.text_combine_upright,
            text_autospace: self.text_autospace,
            font_kerning: self.font_kerning,
            indent: self.indent,
            text_transform: self.text_transform.clone(),
            ..FoStyle::default()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RenderMode {
    Body,
    Template,
}

enum BlockSegment {
    Runs(Vec<ParagraphRun>),
    Flow(Box<Flowable>),
}

#[derive(Default)]
struct InlineSink {
    segments: Vec<BlockSegment>,
    runs: Vec<ParagraphRun>,
}

impl InlineSink {
    fn push_run(&mut self, run: ParagraphRun) {
        if !run.text.is_empty() {
            self.runs.push(run);
        }
    }

    fn flush(&mut self) {
        if !self.runs.is_empty() {
            self.segments
                .push(BlockSegment::Runs(std::mem::take(&mut self.runs)));
        }
    }

    fn push_flow(&mut self, flowable: Flowable) {
        self.flush();
        self.segments.push(BlockSegment::Flow(Box::new(flowable)));
    }
}

struct PendingPageSequenceMaster {
    name: String,
    items: Vec<MasterItem>,
}

enum MasterItem {
    Single {
        master_reference: String,
    },
    Repeatable {
        master_reference: String,
        maximum_repeats: Option<u32>,
    },
    Alternatives(Vec<ConditionalMaster>),
}

struct ConditionalMaster {
    master_reference: String,
    page_position: Option<String>,
    odd_or_even: Option<String>,
    blank_or_not_blank: Option<String>,
}

struct StaticContent {
    flow_name: String,
    region: String,
    text: String,
    align: Option<Alignment>,
    furniture: Option<StaticFurniture>,
}

/// Resolves relative external resource references against `base_dir`.
/// Absolute paths, URI-qualified references (`file:`, `http:`, `data:`,
/// etc.) and missing base directories are returned unchanged.
fn percent_decode_uri(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hi = (bytes[index + 1] as char).to_digit(16);
            let lo = (bytes[index + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn resolve_resource_src(src: &str, base_dir: Option<&Path>) -> String {
    let trimmed = src.trim();
    // Absolute `file:` URIs resolve to local paths independently of the
    // base directory: FO written after image extraction (or by Java's
    // XSLT) embeds `url(file:////tmp/...)` paths that must be readable
    // even when no `--base-dir` was supplied.
    if let Some(rest) = trimmed.strip_prefix("file://") {
        let rest = percent_decode_uri(rest);
        // `file:///tmp/x` → `/tmp/x`; Java's XSLT emits
        // `url(file:////tmp/x)` (four slashes) for extracted assets.
        if let Some(stripped) = rest.strip_prefix("//") {
            return format!("/{}", stripped.trim_start_matches('/'));
        }
        return rest;
    }
    if let Some(rest) = trimmed.strip_prefix("file:") {
        let decoded = percent_decode_uri(rest.trim_start_matches("//"));
        if Path::new(&decoded).is_absolute() {
            return decoded;
        }
        if let Some(base) = base_dir {
            let relative = decoded.replace('/', std::path::MAIN_SEPARATOR_STR);
            return base.join(relative).to_string_lossy().into_owned();
        }
        return decoded;
    }
    if let Some(base) = base_dir {
        let path = Path::new(trimmed);
        let qualified = trimmed.contains("://") || trimmed.starts_with("data:");
        if !qualified && !path.is_absolute() {
            let relative = trimmed.replace('/', std::path::MAIN_SEPARATOR_STR);
            return base.join(relative).to_string_lossy().into_owned();
        }
    }
    trimmed.to_string()
}

#[derive(Default)]
struct Context {
    templates: BTreeMap<String, PageMaster>,
    flowables: Vec<Flowable>,
    page_master_reference: Option<String>,
    diagnostics: Vec<Diagnostic>,
    styles: BTreeMap<String, Style>,
    rules: Vec<Rule>,
    streams: Vec<StreamSpec>,
    targets: Vec<TargetSpec>,
    target_names: BTreeSet<String>,
    bookmarks: Vec<BookmarkSpec>,
    page_marks: BTreeMap<String, Vec<String>>,
    page_master_sequences: BTreeMap<String, Value>,
    region_precedence: BTreeMap<String, BTreeMap<String, bool>>,
    markers: BTreeMap<String, String>,
    static_content: BTreeMap<String, Value>,
    pending_psms: Vec<PendingPageSequenceMaster>,
    psm_default: BTreeMap<String, String>,
    title: Option<String>,
    languages: Vec<String>,
    country: Option<String>,
    style_counter: usize,
    footnote_counter: usize,
    instream_counter: usize,
    /// Inheritable style context (page-sequence, flow, enclosing block).
    base_style: FoStyle,
    /// PDF catalog declarations from `<fo:declarations>`.
    pdf_catalog: Map<String, Value>,
    /// Markers defined inside the table currently being compiled.
    table_markers: Option<BTreeMap<String, String>>,
    /// Page-sequence AXF attributes preserved for downstream consumers.
    axf_page_sequence: BTreeMap<String, Value>,
    /// Page-master writing modes (`writing-mode` on `fo:simple-page-master`).
    master_writing_modes: BTreeMap<String, WritingMode>,
    /// Base directory for relative external resource references.
    base_dir: Option<PathBuf>,
}

impl Context {
    fn diagnose(&mut self, code: &str, message: String) {
        if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
            self.diagnostics.push(diagnostic);
        }
    }

    fn bad_value(&mut self, element: &Element, property: &str, raw: &str) {
        self.diagnose(
            "ARO-FO-002",
            format!(
                "Unsupported XSL-FO property {property}=\"{raw}\" on <fo:{}>",
                element.name
            ),
        );
    }

    fn unsupported_property(&mut self, element: &Element, property: &str) {
        self.diagnose(
            "ARO-FO-002",
            format!(
                "Unsupported XSL-FO property {property} on <fo:{}>",
                element.name
            ),
        );
    }

    fn unsupported_element(&mut self, element: &Element) {
        let name = if element.prefix.is_empty() {
            format!("fo:{}", element.name)
        } else {
            format!("{}:{}", element.prefix, element.name)
        };
        let code = if is_vendor_element(element) {
            "ARO-FO-003"
        } else {
            "ARO-FO-001"
        };
        let message = if element.prefix == "axf" {
            axf::unsupported_message(&name, axf::lookup_local(&element.name))
        } else {
            format!("Unsupported XSL-FO element <{name}>")
        };
        self.diagnose(code, message);
    }

    fn check_attributes(&mut self, element: &Element, allowed: &[&str]) {
        for (key, _) in &element.attributes {
            if let Some((prefix, local)) = key.split_once(':') {
                if !prefix.is_empty() && prefix != "fo" {
                    if prefix == "axf" {
                        let message = match axf::lookup_local(local) {
                            Some(entry) if entry.status == axf::AxfStatus::Unsupported => {
                                axf::unsupported_message(key, Some(entry))
                            }
                            Some(entry) => format!(
                                "AXF extension {key} ({}, {}) is not mapped on <fo:{}>: {}",
                                entry.category.as_str(),
                                entry.status.as_str(),
                                element.name,
                                entry.rationale
                            ),
                            None => axf::unsupported_message(key, None),
                        };
                        self.diagnose("ARO-FO-003", message);
                    } else {
                        self.diagnose(
                            "ARO-FO-003",
                            format!("Unsupported XSL-FO vendor extension attribute {key}"),
                        );
                    }
                }
                continue;
            }
            if !allowed.contains(&key.as_str()) {
                self.diagnose(
                    "ARO-FO-002",
                    format!("Unsupported XSL-FO property {key} on <fo:{}>", element.name),
                );
            }
        }
    }

    fn length_attribute(&mut self, element: &Element, key: &str) -> Option<f64> {
        let raw = element.attr(key)?;
        match length(raw) {
            Some(value) => Some(value),
            None => {
                self.bad_value(element, key, raw);
                None
            }
        }
    }

    fn optional_length_attribute(&mut self, element: &Element, key: &str) -> Option<f64> {
        let raw = element.attr(key)?;
        if raw.trim() == "auto" {
            return None;
        }
        match length(raw) {
            Some(value) => Some(value),
            None => {
                self.bad_value(element, key, raw);
                None
            }
        }
    }

    /// `leader-length` accepts lengths and percentages (a percentage is
    /// resolved against a nominal 300pt measure).
    fn leader_length_attribute(&mut self, element: &Element) -> Option<f64> {
        let raw = element.attr("leader-length")?;
        let trimmed = raw.trim();
        if let Some(percent) = trimmed.strip_suffix('%') {
            if let Ok(value) = percent.trim().parse::<f64>() {
                if value.is_finite() && value >= 0.0 {
                    return Some(300.0 * value / 100.0);
                }
            }
            self.bad_value(element, "leader-length", raw);
            return None;
        }
        match length(trimmed) {
            Some(value) => Some(value),
            None => {
                self.bad_value(element, "leader-length", raw);
                None
            }
        }
    }

    fn usize_attribute(&mut self, element: &Element, key: &str) -> Option<usize> {
        let raw = element.attr(key)?;
        match raw.trim().parse::<usize>() {
            Ok(value) => Some(value),
            Err(_) => {
                self.bad_value(element, key, raw);
                None
            }
        }
    }

    /// Image dimensions accept lengths plus percentage and fit keywords
    /// (`100%`, `scale-down-to-fit`); percentages and fit keywords defer to
    /// the image's intrinsic size instead of producing a numeric length.
    fn optional_image_length(&mut self, element: &Element, key: &str) -> Option<f64> {
        let raw = element.attr(key)?;
        let trimmed = raw.trim();
        if matches!(
            trimmed,
            "auto" | "intrinsic" | "scale-down-to-fit" | "scale-to-fit" | "scale-up-to-fit"
        ) || trimmed.ends_with('%')
        {
            return None;
        }
        match length(trimmed) {
            Some(value) => Some(value),
            None => {
                self.bad_value(element, key, raw);
                None
            }
        }
    }

    /// Table column widths accept lengths, percentages and
    /// `proportional-column-width(n)`; proportional columns distribute the
    /// available width evenly when no explicit widths are present.
    fn optional_column_width(&mut self, element: &Element) -> Option<f64> {
        let raw = element.attr("column-width")?;
        let trimmed = raw.trim();
        if trimmed.starts_with("proportional-column-width(") || trimmed.ends_with('%') {
            return None;
        }
        match length(trimmed) {
            Some(value) => Some(value),
            None => {
                self.bad_value(element, "column-width", raw);
                None
            }
        }
    }

    // -----------------------------------------------------------------
    // Page masters and page-sequence-masters
    // -----------------------------------------------------------------

    fn compile_layout_master_set(&mut self, element: &Element) {
        self.check_attributes(element, &["id"]);
        for child in &element.children {
            let Node::Element(master) = child else {
                continue;
            };
            if !is_fo_element(master) {
                self.unsupported_element(master);
                continue;
            }
            match master.name.as_str() {
                "simple-page-master" => self.compile_page_master(master),
                "page-sequence-master" => self.compile_page_sequence_master(master),
                _ => self.unsupported_element(master),
            }
        }
    }

    fn compile_page_master(&mut self, element: &Element) {
        let name = element
            .attr("master-name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("page-{}", self.templates.len() + 1));
        let size = self.compile_page_size(element);
        let shorthand = self.length_attribute(element, "margin");
        let mut edges = BoxEdges::default();
        let side_keys = [
            ("margin-top", 0usize),
            ("margin-right", 1),
            ("margin-bottom", 2),
            ("margin-left", 3),
        ];
        let mut sides = [0.0f64; 4];
        for (key, index) in side_keys {
            let value = self
                .length_attribute(element, key)
                .or(shorthand)
                .unwrap_or(0.0)
                .max(0.0);
            sides[index] = value;
        }
        edges.top = Some(Length::Float(sides[0]));
        edges.right = Some(Length::Float(sides[1]));
        edges.bottom = Some(Length::Float(sides[2]));
        edges.left = Some(Length::Float(sides[3]));

        let mut regions = BTreeMap::new();
        regions.insert(
            "body".to_string(),
            RegionSpec {
                name: "body".to_string(),
                side: Some(RegionSide::Body),
                extent: None,
                margin: None,
                alignment: None,
            },
        );
        let mut columns: Option<Columns> = None;
        for child in &element.children {
            let Node::Element(region) = child else {
                continue;
            };
            if is_vendor_element(region) || !is_fo_element(region) {
                self.unsupported_element(region);
                continue;
            }
            match region.name.as_str() {
                "region-body" => {
                    let body_shorthand = self.length_attribute(region, "margin");
                    for (key, edge) in [
                        ("margin-top", &mut edges.top),
                        ("margin-right", &mut edges.right),
                        ("margin-bottom", &mut edges.bottom),
                        ("margin-left", &mut edges.left),
                    ] {
                        if let Some(value) = self.length_attribute(region, key).or(body_shorthand) {
                            add_edge_value(edge, value);
                        }
                    }
                    let region_name = region
                        .attr("region-name")
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .unwrap_or("body")
                        .to_string();
                    let alignment = match region.attr("display-align") {
                        Some(raw) => self.display_align_value(region, raw),
                        None => None,
                    };
                    let body_extent = self.length_attribute(region, "extent").map(Length::Float);
                    if let Some(spec) = regions.get_mut("body") {
                        spec.name = region_name;
                        spec.alignment = alignment;
                        spec.extent = body_extent;
                    }
                    let count = match region.attr("column-count") {
                        Some(raw) => match raw.trim().parse::<u32>() {
                            Ok(value) if value >= 1 => Some(value),
                            _ => {
                                self.bad_value(region, "column-count", raw);
                                None
                            }
                        },
                        None => None,
                    };
                    let gap = self.length_attribute(region, "column-gap");
                    if count.is_some() || gap.is_some() {
                        let previous_count = columns.as_ref().map(|c| c.count).unwrap_or(1);
                        columns = Some(Columns {
                            count: count.unwrap_or(previous_count),
                            gap: gap.map(length_value),
                            width: None,
                            rule: None,
                        });
                    }
                    self.check_attributes(
                        region,
                        &[
                            "region-name",
                            "margin",
                            "margin-top",
                            "margin-right",
                            "margin-bottom",
                            "margin-left",
                            "column-count",
                            "column-gap",
                            "display-align",
                            "extent",
                        ],
                    );
                }
                "region-before" | "region-after" | "region-start" | "region-end" => {
                    let (side, side_name) = match region.name.as_str() {
                        "region-before" => (RegionSide::Before, "before"),
                        "region-after" => (RegionSide::After, "after"),
                        "region-start" => (RegionSide::Start, "start"),
                        _ => (RegionSide::End, "end"),
                    };
                    let region_name = region
                        .attr("region-name")
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .unwrap_or(side_name)
                        .to_string();
                    let extent = self.length_attribute(region, "extent").unwrap_or(0.0);
                    let alignment = match region.attr("display-align") {
                        Some(raw) => self.display_align_value(region, raw),
                        None => None,
                    };
                    if let Some(raw) = region.attr("precedence") {
                        match raw.trim() {
                            "true" => {
                                self.region_precedence
                                    .entry(name.clone())
                                    .or_default()
                                    .insert(side_name.to_string(), true);
                            }
                            "false" => {
                                self.region_precedence
                                    .entry(name.clone())
                                    .or_default()
                                    .insert(side_name.to_string(), false);
                            }
                            _ => self.bad_value(region, "precedence", raw),
                        }
                    }
                    regions.insert(
                        side_name.to_string(),
                        RegionSpec {
                            name: region_name,
                            side: Some(side),
                            extent: Some(length_value(extent)),
                            margin: None,
                            alignment,
                        },
                    );
                    self.check_attributes(
                        region,
                        &["region-name", "extent", "display-align", "precedence"],
                    );
                }
                _ => self.unsupported_element(region),
            }
        }
        let bleed = self.compile_bleed(element);
        let marks = self.compile_marks(element);
        if !marks.is_empty() {
            self.page_marks.insert(name.clone(), marks);
        }
        if let Some(raw) = element.attr("writing-mode") {
            match parse_writing_mode(raw) {
                Some(mode) => {
                    self.master_writing_modes.insert(name.clone(), mode);
                }
                None => self.bad_value(element, "writing-mode", raw),
            }
        }
        self.check_attributes(
            element,
            &[
                "master-name",
                "writing-mode",
                "page-width",
                "page-height",
                "size",
                "margin",
                "margin-top",
                "margin-right",
                "margin-bottom",
                "margin-left",
                "bleed",
                "bleed-top",
                "bleed-right",
                "bleed-bottom",
                "bleed-left",
                "marks",
            ],
        );
        self.templates.insert(
            name,
            PageMaster {
                size,
                margins: Margins::Edges(edges),
                bleed,
                regions,
                columns,
                character_grid: None,
                furniture: None,
            },
        );
    }

    fn compile_page_size(&mut self, element: &Element) -> PageSize {
        let mut parsed = None;
        if let Some(raw) = element.attr("size") {
            match parse_page_size(raw) {
                Some(size) => parsed = Some(size),
                None => self.bad_value(element, "size", raw),
            }
        }
        let width = self.length_attribute(element, "page-width");
        let height = self.length_attribute(element, "page-height");
        match (width, height) {
            (Some(width), Some(height)) => PageSize::Custom(Size {
                width: width.max(0.0),
                height: height.max(0.0),
            }),
            (Some(width), None) => {
                let height = parsed
                    .as_ref()
                    .map(|size| {
                        let (_, height) = crate::geometry::page_size_pt(size);
                        height
                    })
                    .unwrap_or(DEFAULT_LETTER_HEIGHT);
                PageSize::Custom(Size {
                    width: width.max(0.0),
                    height,
                })
            }
            (None, Some(height)) => {
                let width = parsed
                    .as_ref()
                    .map(|size| {
                        let (width, _) = crate::geometry::page_size_pt(size);
                        width
                    })
                    .unwrap_or(DEFAULT_LETTER_WIDTH);
                PageSize::Custom(Size {
                    width,
                    height: height.max(0.0),
                })
            }
            (None, None) => parsed.unwrap_or(PageSize::Named(PageSizeName::Letter)),
        }
    }

    fn compile_bleed(&mut self, element: &Element) -> Option<Margins> {
        let shorthand = self.length_attribute(element, "bleed");
        let top = self.length_attribute(element, "bleed-top");
        let right = self.length_attribute(element, "bleed-right");
        let bottom = self.length_attribute(element, "bleed-bottom");
        let left = self.length_attribute(element, "bleed-left");
        if top.is_some() || right.is_some() || bottom.is_some() || left.is_some() {
            let default = shorthand.unwrap_or(0.0);
            Some(Margins::Edges(BoxEdges {
                top: Some(length_value(top.unwrap_or(default))),
                right: Some(length_value(right.unwrap_or(default))),
                bottom: Some(length_value(bottom.unwrap_or(default))),
                left: Some(length_value(left.unwrap_or(default))),
                start: None,
                end: None,
            }))
        } else {
            shorthand.map(|value| Margins::Single(length_value(value)))
        }
    }

    fn compile_marks(&mut self, element: &Element) -> Vec<String> {
        let Some(raw) = element.attr("marks") else {
            return Vec::new();
        };
        let mut marks = Vec::new();
        for token in raw.split_whitespace() {
            match token {
                "none" => marks.clear(),
                "crop" | "cross" => {
                    if !marks.iter().any(|existing| existing == token) {
                        marks.push(token.to_string());
                    }
                }
                _ => self.bad_value(element, "marks", token),
            }
        }
        marks
    }

    fn display_align_value(&mut self, element: &Element, raw: &str) -> Option<Alignment> {
        match raw.trim() {
            "auto" => None,
            "top" | "before" => Some(Alignment::Top),
            "bottom" | "after" => Some(Alignment::Bottom),
            "center" => Some(Alignment::Center),
            _ => {
                self.bad_value(element, "display-align", raw);
                None
            }
        }
    }

    fn compile_page_sequence_master(&mut self, element: &Element) {
        self.check_attributes(element, &["master-name"]);
        let name = element
            .attr("master-name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("page-sequence-master-{}", self.pending_psms.len() + 1));
        let mut items = Vec::new();
        for child in &element.children {
            let Node::Element(child_el) = child else {
                continue;
            };
            if !is_fo_element(child_el) {
                self.unsupported_element(child_el);
                continue;
            }
            match child_el.name.as_str() {
                "single-page-master-reference" => {
                    self.check_attributes(child_el, &["master-reference"]);
                    match child_el.attr("master-reference") {
                        Some(reference) => items.push(MasterItem::Single {
                            master_reference: reference.trim().to_string(),
                        }),
                        None => self.diagnose(
                            "ARO-FO-002",
                            "XSL-FO element <fo:single-page-master-reference> is missing master-reference"
                                .to_string(),
                        ),
                    }
                }
                "repeatable-page-master-reference" => {
                    self.check_attributes(child_el, &["master-reference", "maximum-repeats"]);
                    let maximum_repeats = match child_el.attr("maximum-repeats") {
                        Some(raw) => {
                            let trimmed = raw.trim();
                            if trimmed == "unbounded" {
                                None
                            } else {
                                match trimmed.parse::<u32>() {
                                    Ok(value) if value >= 1 => Some(value),
                                    _ => {
                                        self.bad_value(child_el, "maximum-repeats", raw);
                                        None
                                    }
                                }
                            }
                        }
                        None => None,
                    };
                    match child_el.attr("master-reference") {
                        Some(reference) => items.push(MasterItem::Repeatable {
                            master_reference: reference.trim().to_string(),
                            maximum_repeats,
                        }),
                        None => self.diagnose(
                            "ARO-FO-002",
                            "XSL-FO element <fo:repeatable-page-master-reference> is missing master-reference"
                                .to_string(),
                        ),
                    }
                }
                "repeatable-page-master-alternatives" => {
                    self.check_attributes(child_el, &[]);
                    let mut conditionals = Vec::new();
                    for conditional in &child_el.children {
                        let Node::Element(cond) = conditional else {
                            continue;
                        };
                        if is_vendor_element(cond) || !is_fo_element(cond) {
                            self.unsupported_element(cond);
                            continue;
                        }
                        if cond.name != "conditional-page-master-reference" {
                            self.unsupported_element(cond);
                            continue;
                        }
                        self.check_attributes(
                            cond,
                            &[
                                "master-reference",
                                "page-position",
                                "odd-or-even",
                                "blank-or-not-blank",
                            ],
                        );
                        let Some(reference) = cond
                            .attr("master-reference")
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                        else {
                            self.diagnose(
                                "ARO-FO-002",
                                "XSL-FO element <fo:conditional-page-master-reference> is missing master-reference"
                                    .to_string(),
                            );
                            continue;
                        };
                        let page_position = self.conditional_keyword(
                            cond,
                            "page-position",
                            &["first", "last", "rest", "any"],
                        );
                        let odd_or_even =
                            self.conditional_keyword(cond, "odd-or-even", &["odd", "even", "any"]);
                        let blank_or_not_blank = self.conditional_keyword(
                            cond,
                            "blank-or-not-blank",
                            &["blank", "not-blank", "any"],
                        );
                        conditionals.push(ConditionalMaster {
                            master_reference: reference.to_string(),
                            page_position,
                            odd_or_even,
                            blank_or_not_blank,
                        });
                    }
                    items.push(MasterItem::Alternatives(conditionals));
                }
                _ => self.unsupported_element(child_el),
            }
        }
        self.pending_psms
            .push(PendingPageSequenceMaster { name, items });
    }

    fn conditional_keyword(
        &mut self,
        element: &Element,
        key: &str,
        allowed: &[&str],
    ) -> Option<String> {
        let raw = element.attr(key)?;
        let trimmed = raw.trim();
        if allowed.contains(&trimmed) {
            Some(trimmed.to_string())
        } else {
            self.bad_value(element, key, raw);
            None
        }
    }

    fn resolve_page_sequence_masters(&mut self) {
        let pending = std::mem::take(&mut self.pending_psms);
        for master in pending {
            let mut entries = Vec::new();
            let mut default_master: Option<String> = None;
            for item in &master.items {
                match item {
                    MasterItem::Single { master_reference } => {
                        let Some(cloned) = self.templates.get(master_reference).cloned() else {
                            self.unknown_master_reference(
                                master_reference,
                                "single-page-master-reference",
                            );
                            continue;
                        };
                        default_master.get_or_insert_with(|| master_reference.clone());
                        self.templates
                            .entry(format!("{}:first", master.name))
                            .or_insert(cloned);
                        let mut object = Map::new();
                        object.insert("kind".to_string(), Value::String("single".to_string()));
                        object.insert(
                            "master_reference".to_string(),
                            Value::String(master_reference.clone()),
                        );
                        entries.push(Value::Object(object));
                    }
                    MasterItem::Repeatable {
                        master_reference,
                        maximum_repeats,
                    } => {
                        let Some(cloned) = self.templates.get(master_reference).cloned() else {
                            self.unknown_master_reference(
                                master_reference,
                                "repeatable-page-master-reference",
                            );
                            continue;
                        };
                        default_master.get_or_insert_with(|| master_reference.clone());
                        self.templates.entry(master.name.clone()).or_insert(cloned);
                        let mut object = Map::new();
                        object.insert("kind".to_string(), Value::String("repeatable".to_string()));
                        object.insert(
                            "master_reference".to_string(),
                            Value::String(master_reference.clone()),
                        );
                        if let Some(repeats) = maximum_repeats {
                            object.insert("maximum_repeats".to_string(), Value::from(*repeats));
                        }
                        entries.push(Value::Object(object));
                    }
                    MasterItem::Alternatives(conditionals) => {
                        for conditional in conditionals {
                            let Some(cloned) =
                                self.templates.get(&conditional.master_reference).cloned()
                            else {
                                self.unknown_master_reference(
                                    &conditional.master_reference,
                                    "conditional-page-master-reference",
                                );
                                continue;
                            };
                            default_master
                                .get_or_insert_with(|| conditional.master_reference.clone());
                            if conditional.page_position.as_deref() == Some("last") {
                                self.diagnose(
                                    "ARO-FO-002",
                                    "Unsupported XSL-FO value page-position=\"last\" on <fo:conditional-page-master-reference>"
                                        .to_string(),
                                );
                            }
                            let pseudo = match (
                                conditional.page_position.as_deref(),
                                conditional.odd_or_even.as_deref(),
                            ) {
                                (Some("first"), _) => Some("first"),
                                (_, Some("odd")) => Some("right"),
                                (_, Some("even")) => Some("left"),
                                _ => None,
                            };
                            let key = match pseudo {
                                Some(pseudo) => format!("{}:{pseudo}", master.name),
                                None => master.name.clone(),
                            };
                            self.templates.entry(key).or_insert(cloned);
                            let mut object = Map::new();
                            object.insert(
                                "kind".to_string(),
                                Value::String("conditional".to_string()),
                            );
                            object.insert(
                                "master_reference".to_string(),
                                Value::String(conditional.master_reference.clone()),
                            );
                            if let Some(value) = &conditional.page_position {
                                object.insert(
                                    "page_position".to_string(),
                                    Value::String(value.clone()),
                                );
                            }
                            if let Some(value) = &conditional.odd_or_even {
                                object.insert(
                                    "odd_or_even".to_string(),
                                    Value::String(value.clone()),
                                );
                            }
                            if let Some(value) = &conditional.blank_or_not_blank {
                                object.insert(
                                    "blank_or_not_blank".to_string(),
                                    Value::String(value.clone()),
                                );
                            }
                            entries.push(Value::Object(object));
                        }
                    }
                }
            }
            if let Some(default) = default_master {
                self.psm_default.insert(master.name.clone(), default);
            }
            if !entries.is_empty() {
                self.page_master_sequences
                    .insert(master.name.clone(), Value::Array(entries));
            }
        }
    }

    fn unknown_master_reference(&mut self, reference: &str, element: &str) {
        self.diagnose(
            "ARO-FO-002",
            format!("Unknown XSL-FO page master reference \"{reference}\" on <fo:{element}>"),
        );
    }

    // -----------------------------------------------------------------
    // Page sequences, static content and flows
    // -----------------------------------------------------------------

    /// Inheritable properties on `<fo:root>` (font-family, font-size,
    /// color, …) seed the document's base style.
    fn initialize_root_style(&mut self, root: &Element) {
        let style = self.apply_properties(root, &FoStyle::default(), &[]);
        self.base_style = style.inherited();
        if let Some(lang) = root
            .attr("xml:lang")
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !self.languages.contains(&lang.to_string()) {
                self.languages.push(lang.to_string());
            }
        }
    }

    fn compile_declarations(&mut self, element: &Element) {
        for child in &element.children {
            let Node::Element(node) = child else {
                continue;
            };
            if node.name == "catalog" {
                self.compile_pdf_catalog(node);
            }
        }
    }

    fn compile_pdf_catalog(&mut self, element: &Element) {
        for child in &element.children {
            let Node::Element(node) = child else {
                continue;
            };
            if node.name != "dictionary" {
                continue;
            }
            let Some(key) = node
                .attr("key")
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let mut map = Map::new();
            for item in &node.children {
                let Node::Element(entry) = item else {
                    continue;
                };
                let Some(name) = entry
                    .attr("key")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    continue;
                };
                let text = collapse_and_trim(&collect_all_text(entry));
                let value = match entry.name.as_str() {
                    "boolean" => Value::Bool(text.eq_ignore_ascii_case("true")),
                    "number" | "integer" => text
                        .parse::<f64>()
                        .map(Value::from)
                        .unwrap_or_else(|_| Value::String(text)),
                    _ => Value::String(text),
                };
                map.insert(name.to_string(), value);
            }
            self.pdf_catalog.insert(key.to_string(), Value::Object(map));
        }
    }

    fn compile_page_sequence(&mut self, element: &Element) {
        let mut sequence_style = self.apply_properties(
            element,
            &FoStyle::default(),
            &[
                "master-reference",
                "initial-page-number",
                "id",
                "language",
                "country",
                "force-page-count",
                "format",
            ],
        );
        for (key, value) in &sequence_style.extra {
            if key.starts_with("axf_") {
                self.axf_page_sequence.insert(key.clone(), value.clone());
            }
        }
        if let Some(raw) = element.attr("force-page-count") {
            if !matches!(
                raw.trim(),
                "auto" | "even" | "odd" | "end-on-even" | "end-on-odd" | "no-force"
            ) {
                self.bad_value(element, "force-page-count", raw);
            }
        }
        let master_reference = element
            .attr("master-reference")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(reference) = &master_reference {
            self.page_master_reference
                .get_or_insert_with(|| reference.clone());
        }
        if sequence_style.writing_mode.is_none() {
            if let Some(mode) = master_reference
                .as_deref()
                .and_then(|reference| self.master_writing_modes.get(reference).copied())
            {
                sequence_style.writing_mode = Some(mode);
            }
        }
        if let Some(language) = element.attr("language") {
            let language = language.trim().to_string();
            if !language.is_empty() && !self.languages.contains(&language) {
                self.languages.push(language);
            }
        }
        if let Some(country) = element.attr("country") {
            let country = country.trim().to_string();
            if !country.is_empty() {
                self.country = Some(country);
            }
        }
        let initial_page_number = match element.attr("initial-page-number") {
            Some(raw) => match raw.trim() {
                "auto" => None,
                trimmed => match trimmed.parse::<u32>() {
                    Ok(value) => Some(value),
                    Err(_) => {
                        self.bad_value(element, "initial-page-number", raw);
                        None
                    }
                },
            },
            None => None,
        };
        let page_number_format = element
            .attr("format")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(format) = &page_number_format {
            if !crate::numerals::is_supported_page_number_format(format) {
                self.bad_value(element, "format", format);
            }
        }
        let mut header_template: Option<String> = None;
        let mut footer_template: Option<String> = None;
        let mut header_align: Option<Alignment> = None;
        let mut footer_align: Option<Alignment> = None;
        let mut sequence_static: BTreeMap<String, (String, Option<Alignment>)> = BTreeMap::new();
        let mut sequence_static_furniture: BTreeMap<String, StaticFurniture> = BTreeMap::new();
        let mut sequence_flowables: Vec<Flowable> = Vec::new();
        let sequence_base = self.base_style.clone().merged_with(&sequence_style);
        let previous_base = std::mem::replace(&mut self.base_style, sequence_base);
        for child in &element.children {
            let Node::Element(node) = child else {
                continue;
            };
            if !is_fo_element(node) {
                self.unsupported_element(node);
                continue;
            }
            match node.name.as_str() {
                "title" => {
                    self.check_attributes(node, &["id"]);
                    let text = collapse_and_trim(&collect_all_text(node));
                    if !text.is_empty() && self.title.is_none() {
                        self.title = Some(text);
                    }
                }
                "static-content" => {
                    let content = self.compile_static_content(node);
                    sequence_static.insert(
                        content.flow_name.clone(),
                        (content.text.clone(), content.align),
                    );
                    if let Some(furniture) = content.furniture.clone() {
                        sequence_static_furniture.insert(content.flow_name.clone(), furniture);
                    }
                    let flow = Flow::Running(stream_running_name(&content.flow_name));
                    self.add_stream(flow, content.region.clone());
                    let mut object = Map::new();
                    object.insert("region".to_string(), Value::String(content.region.clone()));
                    object.insert("text".to_string(), Value::String(content.text.clone()));
                    self.static_content
                        .insert(content.flow_name.clone(), Value::Object(object));
                    let side = self
                        .region_side_for_flow_name(&content.flow_name)
                        .or_else(|| match content.region.as_str() {
                            "before" => Some("before".to_string()),
                            "after" => Some("after".to_string()),
                            _ => None,
                        });
                    match side.as_deref() {
                        Some("before") => {
                            header_template = Some(join_template(header_template, &content.text));
                            if header_align.is_none() {
                                header_align = content.align;
                            }
                        }
                        Some("after") => {
                            footer_template = Some(join_template(footer_template, &content.text));
                            if footer_align.is_none() {
                                footer_align = content.align;
                            }
                        }
                        _ => {}
                    }
                }
                "flow" => self.compile_flow(node, &mut sequence_flowables),
                "bookmark" => self.compile_bookmark(node, 1),
                _ => self.unsupported_element(node),
            }
        }
        while matches!(sequence_flowables.first(), Some(Flowable::PageBreak(_)))
            || matches!(
                (sequence_flowables.first(), sequence_flowables.get(1)),
                (
                    Some(Flowable::Spacer(spacer)),
                    Some(Flowable::PageBreak(_))
                ) if spacer.amount == 0.0
            )
        {
            sequence_flowables.remove(0);
        }
        let role = master_reference.unwrap_or_else(|| "body".to_string());
        self.base_style = previous_base;
        let mut start = PageSequenceStart::new(role);
        start.static_content = sequence_static;
        start.static_furniture = sequence_static_furniture;
        if let Some(template) = header_template {
            start = start.with_header_template(template);
        }
        if let Some(template) = footer_template {
            start = start.with_footer_template(template);
        }
        if let Some(align) = header_align {
            start = start.with_header_align(align);
        }
        if let Some(align) = footer_align {
            start = start.with_footer_align(align);
        }
        if let Some(number) = initial_page_number {
            start = start.with_initial_page_number(number);
        }
        if let Some(force) = element
            .attr("force-page-count")
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            start = start.with_force_page_count(force);
        }
        if let Some(format) = page_number_format {
            start = start.with_page_number_format(format);
        }
        if let Some(mode) = sequence_style.writing_mode {
            start = start.with_writing_mode(mode);
        }
        self.flowables.push(Flowable::PageSequence(start));
        self.flowables.extend(sequence_flowables);
    }

    fn compile_static_content(&mut self, element: &Element) -> StaticContent {
        let _ = self.apply_properties(
            element,
            &self.base_style.clone(),
            &["flow-name", "region-name"],
        );
        let flow_name = element
            .attr("flow-name")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("xsl-region-body")
            .to_string();
        let region = element
            .attr("region-name")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| region_from_flow_name(&flow_name));
        let mut parts: Vec<String> = Vec::new();
        let mut align: Option<Alignment> = None;
        let mut furniture: Option<StaticFurniture> = None;
        for child in &element.children {
            match child {
                Node::Element(node) => {
                    if is_fo_element(node) && node.name == "block-container" {
                        for inner in &node.children {
                            let Node::Element(block) = inner else {
                                continue;
                            };
                            if is_fo_element(block)
                                && matches!(block.name.as_str(), "block" | "block-container")
                            {
                                // A wrapper block around a table (the usual
                                // header layout: block-container > block
                                // padding-top > table) must keep the table's
                                // cell content; flattening the block text
                                // would drop empty elements such as
                                // fo:page-number.
                                let mut nested_tables: Vec<&Element> = Vec::new();
                                for inner in &block.children {
                                    if let Node::Element(nested) = inner {
                                        if is_fo_element(nested) && nested.name == "table" {
                                            nested_tables.push(nested);
                                        }
                                    }
                                }
                                if !nested_tables.is_empty() {
                                    for table in nested_tables {
                                        if furniture.is_none() {
                                            furniture =
                                                self.static_table_furniture(node, block, table);
                                        }
                                        let text = self.static_table_text(table);
                                        if !text.is_empty() {
                                            parts.push(text);
                                        }
                                    }
                                    continue;
                                }
                                let mut footnotes = Vec::new();
                                let (text, block_align) = self.block_text_and_align(
                                    block,
                                    RenderMode::Template,
                                    &mut footnotes,
                                );
                                if align.is_none() {
                                    align = block_align;
                                }
                                if furniture.is_none() && !text.is_empty() {
                                    let padding_bottom = block
                                        .attr("padding-bottom")
                                        .and_then(length)
                                        .unwrap_or(0.0);
                                    let space_leader = contains_space_leader(block);
                                    if padding_bottom > 0.0 || space_leader {
                                        let final_align = if space_leader {
                                            Some(Alignment::Right)
                                        } else {
                                            block_align
                                        };
                                        furniture = Some(StaticFurniture::text(
                                            text.clone(),
                                            final_align,
                                            static_font_size(node, block),
                                            static_font_family(node, block, &self.base_style),
                                            padding_bottom,
                                        ));
                                    }
                                }
                                parts.push(text);
                            } else if is_fo_element(block) && block.name == "table" {
                                let text = self.static_table_text(block);
                                if !text.is_empty() {
                                    parts.push(text);
                                }
                            } else if !is_fo_element(block) {
                                self.unsupported_element(block);
                            }
                        }
                    } else if is_fo_element(node) && node.name == "block" {
                        let mut footnotes = Vec::new();
                        let (text, block_align) =
                            self.block_text_and_align(node, RenderMode::Template, &mut footnotes);
                        if align.is_none() {
                            align = block_align;
                        }
                        parts.push(text);
                    } else if is_fo_element(node) && node.name == "table" {
                        let text = self.static_table_text(node);
                        if !text.is_empty() {
                            parts.push(text);
                        }
                    } else {
                        self.unsupported_element(node);
                    }
                }
                Node::Text(text) => {
                    let normalized = collapse_ws(text);
                    let trimmed = normalized.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed.to_string());
                    }
                }
            }
        }
        StaticContent {
            flow_name,
            region,
            text: parts.join("\n"),
            align,
            furniture,
        }
    }

    fn static_table_furniture(
        &mut self,
        container: &Element,
        wrapper: &Element,
        table: &Element,
    ) -> Option<StaticFurniture> {
        let mut weights: Vec<f64> = Vec::new();
        for child in &table.children {
            let Node::Element(node) = child else { continue };
            if is_fo_element(node) && node.name == "table-column" {
                let raw = node.attr("column-width").map(str::trim).unwrap_or("");
                let weight = raw
                    .strip_prefix("proportional-column-width(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    .and_then(|value| value.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite() && *value > 0.0);
                weights.push(weight?);
            }
        }
        if weights.is_empty() {
            return None;
        }
        let row = find_first_element(table, "table-row")?;
        let mut columns: Vec<Option<String>> = Vec::new();
        let mut aligns: Vec<Option<Alignment>> = Vec::new();
        for child in &row.children {
            let Node::Element(cell) = child else { continue };
            if !(is_fo_element(cell) && cell.name == "table-cell") {
                continue;
            }
            let cell_style = self.apply_properties(cell, &self.base_style.clone(), &[]);
            let mut cell_align = cell_style.align;
            let mut cell_parts: Vec<String> = Vec::new();
            for inner in &cell.children {
                let Node::Element(block) = inner else {
                    continue;
                };
                if is_fo_element(block)
                    && matches!(block.name.as_str(), "block" | "block-container")
                {
                    let mut footnotes = Vec::new();
                    let (text, block_align) =
                        self.block_text_and_align(block, RenderMode::Template, &mut footnotes);
                    if cell_align.is_none() {
                        cell_align = block_align;
                    }
                    if !text.is_empty() {
                        cell_parts.push(text);
                    }
                }
            }
            let text = cell_parts.join(" ").trim().to_string();
            columns.push(if text.is_empty() { None } else { Some(text) });
            aligns.push(cell_align);
        }
        if columns.len() != weights.len() {
            return None;
        }
        let padding_top = wrapper.attr("padding-top").and_then(length).unwrap_or(0.0);
        Some(StaticFurniture::columns(
            columns,
            weights,
            aligns,
            static_font_size(container, wrapper),
            static_font_family(container, wrapper, &self.base_style),
            padding_top,
        ))
    }

    fn static_table_text(&mut self, table: &Element) -> String {
        let mut rows: Vec<String> = Vec::new();
        for child in &table.children {
            let Node::Element(node) = child else {
                continue;
            };
            if !is_fo_element(node)
                || !matches!(
                    node.name.as_str(),
                    "table-body" | "table-header" | "table-footer"
                )
            {
                continue;
            }
            for row in &node.children {
                let Node::Element(row) = row else {
                    continue;
                };
                if !is_fo_element(row) || row.name != "table-row" {
                    continue;
                }
                let mut cells: Vec<String> = Vec::new();
                for cell in &row.children {
                    let Node::Element(cell) = cell else {
                        continue;
                    };
                    if !is_fo_element(cell) || cell.name != "table-cell" {
                        continue;
                    }
                    let mut cell_parts: Vec<String> = Vec::new();
                    for block in &cell.children {
                        let Node::Element(block) = block else {
                            continue;
                        };
                        if is_fo_element(block)
                            && matches!(block.name.as_str(), "block" | "block-container")
                        {
                            let mut footnotes = Vec::new();
                            let (text, _) = self.block_text_and_align(
                                block,
                                RenderMode::Template,
                                &mut footnotes,
                            );
                            if !text.is_empty() {
                                cell_parts.push(text);
                            }
                        }
                    }
                    let cell_text = cell_parts.join(" ");
                    if !cell_text.is_empty() {
                        cells.push(cell_text);
                    }
                }
                if !cells.is_empty() {
                    rows.push(cells.join(" "));
                }
            }
        }
        rows.join("\n")
    }

    /// Finds the page-master region side (`before`, `after`, …) whose
    /// `region-name` matches a `fo:static-content` flow name.
    fn region_side_for_flow_name(&self, flow_name: &str) -> Option<String> {
        for master in self.templates.values() {
            for (side, region) in &master.regions {
                if region.name == flow_name {
                    return Some(side.clone());
                }
            }
        }
        None
    }

    fn compile_flow(&mut self, element: &Element, out: &mut Vec<Flowable>) {
        let flow_style = self.apply_properties(element, &self.base_style.clone(), &["flow-name"]);
        let flow_name = element
            .attr("flow-name")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("xsl-region-body")
            .to_string();
        let region = region_from_flow_name(&flow_name);
        self.add_stream(Flow::Body, region);
        let flow_base = self.base_style.merged_with(&flow_style);
        let previous_base = std::mem::replace(&mut self.base_style, flow_base);
        self.compile_block_children(element, out);
        self.base_style = previous_base;
    }

    fn compile_block_children(&mut self, element: &Element, out: &mut Vec<Flowable>) {
        for child in &element.children {
            let Node::Element(node) = child else {
                continue;
            };
            let base = self.base_style.clone();
            if self.compile_block_level_element(node, &base, out) {
                continue;
            }
            if !is_fo_element(node) {
                self.unsupported_element(node);
                continue;
            }
            match node.name.as_str() {
                "external-graphic" => {
                    if let Some(image) = self.compile_image(node, false) {
                        out.push(Flowable::Image(image));
                    }
                }
                "instream-foreign-object" => {
                    if let Some(image) = self.compile_image(node, true) {
                        out.push(Flowable::Image(image));
                    }
                }
                "wrapper" => {
                    let wrapper_style = self.apply_properties(node, &base, &[]);
                    let previous_base =
                        std::mem::replace(&mut self.base_style, base.merged_with(&wrapper_style));
                    self.compile_block_children(node, out);
                    self.base_style = previous_base;
                }
                "bookmark" => self.compile_bookmark(node, 1),
                _ => self.unsupported_element(node),
            }
        }
    }

    /// Compiles a block-level element (block, block-container, list-block,
    /// table, fox:destination) with `base` as the inherited style context.
    /// Returns false when the element is not block-level content.
    fn compile_block_level_element(
        &mut self,
        node: &Element,
        base: &FoStyle,
        out: &mut Vec<Flowable>,
    ) -> bool {
        if is_vendor_element(node) {
            if node.prefix == "fox" && node.name == "destination" {
                self.register_destination(node);
                return true;
            }
            return false;
        }
        match node.name.as_str() {
            "block" => {
                let previous_base = std::mem::replace(&mut self.base_style, base.clone());
                let flowables = self.compile_block_flowables(node);
                self.base_style = previous_base;
                out.extend(flowables);
                true
            }
            "block-container" => {
                let previous_base = std::mem::replace(&mut self.base_style, base.clone());
                let flowable = self.compile_block_container(node);
                self.base_style = previous_base;
                out.push(flowable);
                true
            }
            "list-block" => {
                let previous_base = std::mem::replace(&mut self.base_style, base.clone());
                let flowable = self.compile_list_block(node);
                self.base_style = previous_base;
                out.push(Flowable::List(flowable));
                true
            }
            "table" => {
                let previous_base = std::mem::replace(&mut self.base_style, base.clone());
                let flowable = self.compile_table(node);
                self.base_style = previous_base;
                out.push(Flowable::Table(flowable));
                true
            }
            "wrapper" => {
                let has_block_children = node
                    .children
                    .iter()
                    .any(|child| matches!(child, Node::Element(e) if is_block_level_element(e)));
                if !has_block_children {
                    return false;
                }
                let wrapper_style = self.apply_properties(node, base, &[]);
                let previous_base =
                    std::mem::replace(&mut self.base_style, base.merged_with(&wrapper_style));
                self.compile_block_children(node, out);
                self.base_style = previous_base;
                true
            }
            _ => false,
        }
    }

    fn drain_inline_sink(
        &mut self,
        sink: &mut InlineSink,
        text_style: &TextStyle,
        anchor: Option<&str>,
        anchored: &mut bool,
        out: &mut Vec<Flowable>,
    ) {
        sink.flush();
        trim_segments(&mut sink.segments);
        for segment in std::mem::take(&mut sink.segments) {
            match segment {
                BlockSegment::Runs(runs) => {
                    if runs.is_empty() {
                        continue;
                    }
                    let mut flowable = TextFlowable::new(runs, text_style.clone());
                    if !*anchored {
                        if let Some(id) = anchor {
                            flowable = flowable.with_anchor_id(id.to_string());
                            *anchored = true;
                        }
                    }
                    out.push(Flowable::Text(flowable));
                }
                BlockSegment::Flow(flowable) => out.push(*flowable),
            }
        }
        sink.runs.clear();
    }

    fn compile_block_flowables(&mut self, block: &Element) -> Vec<Flowable> {
        let mut style = self.apply_properties(block, &self.base_style.clone(), &[]);
        for child in &block.children {
            if let Node::Element(node) = child {
                if is_fo_element(node) && node.name == "initial-property-set" {
                    let initial = self.apply_properties(node, &FoStyle::default(), &[]);
                    style.initial_property_set = Some(initial_property_map(&initial));
                }
            }
        }
        let anchor = block
            .attr("id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let text_style = style.to_text_style();
        let has_block_children = block
            .children
            .iter()
            .any(|child| matches!(child, Node::Element(node) if is_block_level_element(node)));
        let wrap_horizontal =
            has_block_children && (text_style.margin_left != 0.0 || text_style.margin_right != 0.0);
        let mut sink = InlineSink::default();
        let mut footnotes = Vec::new();
        let mut out: Vec<Flowable> = Vec::new();
        let mut anchored = false;
        let mut inline_emitted = false;
        let mut saw_block_child = false;
        let mut first_content_is_block = false;
        for child in &block.children {
            match child {
                Node::Text(text) => {
                    let normalized = normalize_text(text);
                    if !normalized.is_empty() {
                        sink.push_run(style.run(normalized, None, None));
                    }
                }
                Node::Element(node) => {
                    if is_fo_element(node) && node.name == "initial-property-set" {
                        continue;
                    }
                    if has_block_children && is_block_level_element(node) {
                        if !saw_block_child {
                            saw_block_child = true;
                            first_content_is_block = !inline_emitted && out.is_empty();
                        }
                        // Anonymous inline fragments between block children
                        // keep the block's leading margin only on the first
                        // fragment; the block's trailing margin belongs to
                        // the final content, not every intermediate line.
                        let mut drain_style = text_style.clone();
                        if inline_emitted {
                            drain_style.margin_top = 0.0;
                        }
                        drain_style.margin_bottom = 0.0;
                        if wrap_horizontal {
                            drain_style.margin_left = 0.0;
                            drain_style.margin_right = 0.0;
                        }
                        let before = out.len();
                        self.drain_inline_sink(
                            &mut sink,
                            &drain_style,
                            anchor.as_deref(),
                            &mut anchored,
                            &mut out,
                        );
                        if out.len() > before {
                            inline_emitted = true;
                        }
                        let base = style.inherited();
                        let _ = self.compile_block_level_element(node, &base, &mut out);
                    } else {
                        self.compile_inline_element(
                            node,
                            &style,
                            None,
                            RenderMode::Body,
                            &mut sink,
                            &mut footnotes,
                        );
                    }
                }
            }
        }
        let mut final_style = text_style.clone();
        if has_block_children && inline_emitted {
            final_style.margin_top = 0.0;
        }
        if wrap_horizontal {
            final_style.margin_left = 0.0;
            final_style.margin_right = 0.0;
        }
        let before_final = out.len();
        self.drain_inline_sink(
            &mut sink,
            &final_style,
            anchor.as_deref(),
            &mut anchored,
            &mut out,
        );
        let final_inline_emitted = out.len() > before_final;
        if has_block_children && saw_block_child {
            // A block's own margins collapse with its first/last content
            // when those are block-level children (no leading/trailing
            // inline fragment carried them).
            if first_content_is_block && !out.is_empty() {
                let top = text_style.margin_top;
                out[0].collapse_space_before(top);
            }
            if !final_inline_emitted && !out.is_empty() {
                let bottom = text_style.margin_bottom;
                if let Some(last) = out.last_mut() {
                    last.collapse_space_after(bottom);
                }
            }
        }
        if wrap_horizontal && !out.is_empty() {
            let mut group_style = text_style.clone();
            group_style.margin_top = 0.0;
            group_style.margin_bottom = 0.0;
            out = vec![Flowable::Group(
                GroupFlowable::new(out)
                    .with_style(group_style)
                    .with_keep_together(false),
            )];
        }
        let mut markers: Vec<Flowable> = footnotes
            .iter()
            .map(|footnote| Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(footnote.clone())))
            .collect();
        self.register_style(block, &style);
        let break_after_page = style.page_break_after.unwrap_or(false);
        if !has_block_children {
            // An empty block still occupies a flow position (for example
            // after a page break in FOP vertical fixtures); keep a
            // zero-height placeholder so page breaks and sequence
            // boundaries are preserved.
            if markers.is_empty() && out.is_empty() {
                // An empty block still occupies its vertical margins in
                // FOP. The FO generator emits `<fo:block
                // margin-bottom="12pt">` spacer blocks whose only content
                // is U+2028 LINE SEPARATOR; FOP treats that as a blank
                // line (full line height) within the block plus the
                // block's margins, which then collapse against adjacent
                // flowables' spacing.
                let content_height = if block.children.iter().any(|child| match child {
                    Node::Text(text) => text.chars().any(|c| c == '\u{2028}' || c == '\u{2029}'),
                    Node::Element(_) => false,
                }) {
                    text_style.line_height(&text_style.measurer())
                } else {
                    0.0
                };
                let spacer = Spacer::new(content_height)
                    .with_vertical_margins(text_style.margin_top, text_style.margin_bottom);
                markers.push(Flowable::Spacer(spacer));
            }
            markers.extend(out);
            if break_after_page {
                markers.push(Flowable::PageBreak(PageBreak::new()));
            }
            if let Some(id) = anchor.as_deref() {
                if !anchored && !attach_anchor_to_flowables(&mut markers, id) {
                    markers.insert(0, anchor_only_flowable(id, &text_style));
                }
            }
            return markers;
        }
        markers.extend(out);
        if break_after_page {
            markers.push(Flowable::PageBreak(PageBreak::new()));
        }
        if !anchored {
            if let Some(id) = anchor.as_deref() {
                if !attach_anchor_to_flowables(&mut markers, id) {
                    markers.insert(0, anchor_only_flowable(id, &text_style));
                }
            }
        }
        let _ = text_style;
        markers
    }

    fn compile_block_container(&mut self, element: &Element) -> Flowable {
        let structural = [
            "position",
            "absolute-position",
            "top",
            "left",
            "right",
            "bottom",
            "width",
            "height",
            "display-align",
        ];
        if let Some(raw) = element.attr("display-align") {
            if !matches!(raw.trim(), "auto" | "before" | "after" | "center") {
                self.bad_value(element, "display-align", raw);
            }
        }
        let style = self.apply_properties(element, &self.base_style.clone(), &structural);
        self.register_style(element, &style);
        let anchor_id = element
            .attr("id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let child_base = style.inherited();
        let previous_base = std::mem::replace(&mut self.base_style, child_base);
        let mut children = Vec::new();
        self.compile_block_children(element, &mut children);
        self.base_style = previous_base;
        if let Some(id) = anchor_id {
            if !attach_anchor_to_flowables(&mut children, &id) {
                children.insert(0, anchor_only_flowable(&id, &style.to_text_style()));
            }
        }
        let position = element
            .attr("absolute-position")
            .or_else(|| element.attr("position"))
            .map(str::trim);
        let positioned = match position {
            Some("absolute") | Some("fixed") => true,
            Some("auto") | Some("relative") | Some("static") | None => false,
            Some(other) => {
                self.bad_value(element, "position", other);
                false
            }
        };
        if positioned {
            let top = self
                .optional_length_attribute(element, "top")
                .unwrap_or(0.0);
            let left = self
                .optional_length_attribute(element, "left")
                .unwrap_or(0.0);
            let width = self
                .optional_length_attribute(element, "width")
                .unwrap_or(DEFAULT_LETTER_WIDTH);
            let height = self
                .optional_length_attribute(element, "height")
                .unwrap_or(0.0);
            Flowable::PositionedBlock(
                PositionedBlock::new(children, top, left, width.max(0.0), height.max(0.0))
                    .with_style(style.to_text_style()),
            )
        } else {
            let keep_together = style.keep_together.unwrap_or(false);
            let content_width = element.attr("width").and_then(length);
            let content_height = element.attr("height").and_then(length);
            let display_align = element
                .attr("display-align")
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            Flowable::Group(
                GroupFlowable::new(children)
                    .with_style(style.to_text_style())
                    .with_keep_together(keep_together)
                    .with_content_width(content_width)
                    .with_content_height(content_height)
                    .with_background_color(style.background_color.clone())
                    .with_borders(
                        block_border_side(&style.extra, "top"),
                        block_border_side(&style.extra, "right"),
                        block_border_side(&style.extra, "bottom"),
                        block_border_side(&style.extra, "left"),
                    )
                    .with_display_align(display_align),
            )
        }
    }

    fn block_text_and_align(
        &mut self,
        block: &Element,
        mode: RenderMode,
        footnotes: &mut Vec<Footnote>,
    ) -> (String, Option<Alignment>) {
        let structural: &[&str] = if block.name == "block-container" {
            &[
                "position",
                "absolute-position",
                "top",
                "left",
                "right",
                "bottom",
                "width",
                "height",
                "display-align",
            ]
        } else {
            &[]
        };
        let style = self.apply_properties(block, &self.base_style.clone(), structural);
        let align = style.align;
        let mut sink = InlineSink::default();
        for child in &block.children {
            match child {
                Node::Text(text) => {
                    let normalized = normalize_text(text);
                    if !normalized.is_empty() {
                        sink.push_run(style.run(normalized, None, None));
                    }
                }
                Node::Element(node) => {
                    if is_fo_element(node) && node.name == "initial-property-set" {
                        continue;
                    }
                    if is_vendor_element(node) && node.prefix == "fox" && node.name == "destination"
                    {
                        self.register_destination(node);
                        continue;
                    }
                    if is_fo_element(node)
                        && matches!(node.name.as_str(), "block" | "block-container")
                    {
                        let previous = std::mem::replace(&mut self.base_style, style.inherited());
                        let (nested_text, _) = self.block_text_and_align(node, mode, footnotes);
                        self.base_style = previous;
                        if !nested_text.is_empty() {
                            sink.push_run(style.run(nested_text, None, None));
                        }
                        continue;
                    }
                    if is_fo_element(node) && matches!(node.name.as_str(), "table" | "list-block") {
                        let text = collapse_and_trim(&collect_all_text(node));
                        if !text.is_empty() {
                            sink.push_run(style.run(text, None, None));
                        }
                        continue;
                    }
                    self.compile_inline_element(node, &style, None, mode, &mut sink, footnotes);
                }
            }
        }
        sink.flush();
        trim_segments(&mut sink.segments);
        let text = join_sink_text(&sink);
        (text.trim().to_string(), align)
    }

    // -----------------------------------------------------------------
    // Inline content
    // -----------------------------------------------------------------

    fn compile_inline_children(
        &mut self,
        element: &Element,
        style: &FoStyle,
        href: Option<&str>,
        mode: RenderMode,
        sink: &mut InlineSink,
        footnotes: &mut Vec<Footnote>,
    ) {
        for child in &element.children {
            match child {
                Node::Text(text) => {
                    let normalized = normalize_text(text);
                    if !normalized.is_empty() {
                        sink.push_run(style.run(normalized, href.map(str::to_string), None));
                    }
                }
                Node::Element(node) => {
                    self.compile_inline_element(node, style, href, mode, sink, footnotes);
                }
            }
        }
    }

    fn compile_inline_element(
        &mut self,
        node: &Element,
        style: &FoStyle,
        href: Option<&str>,
        mode: RenderMode,
        sink: &mut InlineSink,
        footnotes: &mut Vec<Footnote>,
    ) {
        if is_vendor_element(node) {
            if node.prefix == "fox" && node.name == "destination" {
                self.register_destination(node);
                return;
            }
            self.unsupported_element(node);
            return;
        }
        if !is_fo_element(node) {
            self.unsupported_element(node);
            return;
        }
        match node.name.as_str() {
            "inline" | "wrapper" => {
                let child_style = self.apply_properties(node, style, &[]);
                self.register_style(node, &child_style);
                self.compile_inline_children(node, &child_style, href, mode, sink, footnotes);
            }
            "basic-link" => {
                let link_style = self.apply_properties(
                    node,
                    style,
                    &["internal-destination", "external-destination", "alt-text"],
                );
                self.register_style(node, &link_style);
                let destination = node
                    .attr("internal-destination")
                    .map(|value| format!("#{}", value.trim().trim_start_matches('#')))
                    .or_else(|| node.attr("external-destination").map(clean_uri));
                let link_href = destination.as_deref().or(href);
                self.compile_inline_children(node, &link_style, link_href, mode, sink, footnotes);
            }
            "page-number" => {
                let child_style = self.apply_properties(node, style, &[]);
                self.register_style(node, &child_style);
                sink.push_run(child_style.run("%d".to_string(), href.map(str::to_string), None));
            }
            "page-number-citation" | "page-number-citation-last" => {
                let child_style = self.apply_properties(node, style, &["ref-id"]);
                self.register_style(node, &child_style);
                match node
                    .attr("ref-id")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    Some(reference) => {
                        let last = node.name == "page-number-citation-last";
                        self.register_citation_target(reference, last);
                        let token = if last {
                            format!("{{{{page-number-citation-last:{reference}}}}}")
                        } else {
                            format!("{{{{page-number-citation:{reference}}}}}")
                        };
                        sink.push_run(child_style.run(token, href.map(str::to_string), None));
                    }
                    None => self.diagnose(
                        "ARO-FO-002",
                        format!("XSL-FO element <fo:{}> is missing ref-id", node.name),
                    ),
                }
            }
            "leader" => {
                let structural = [
                    "leader-pattern",
                    "leader-length",
                    "leader-pattern-width",
                    "leader-alignment",
                    "rule-style",
                    "rule-thickness",
                ];
                let child_style = self.apply_properties(node, style, &structural);
                self.register_style(node, &child_style);
                let pattern = node
                    .attr("leader-pattern")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("dots");
                let leader_length = self.leader_length_attribute(node);
                match pattern {
                    "dots" => {
                        let font_size = child_style.to_text_style().font_size.max(1.0);
                        let span = leader_length.unwrap_or(36.0).max(0.0);
                        let count =
                            ((span / (font_size * 0.5)).round() as i64).clamp(1, 500) as usize;
                        let text = LEADER_CHAR.to_string().repeat(count);
                        let mut run = child_style.run(text, href.map(str::to_string), None);
                        run.is_leader = true;
                        sink.push_run(run);
                    }
                    "none" | "rule" | "space" => {}
                    other => self.bad_value(node, "leader-pattern", other),
                }
            }
            "footnote" => self.compile_footnote(node, style, sink, footnotes),
            "external-graphic" | "instream-foreign-object" => {
                let instream = node.name == "instream-foreign-object";
                if instream && self.extract_foreign_object_text(node, style, href, sink) {
                    // Inline MathML/SVG content extracted as text runs.
                } else if mode == RenderMode::Template {
                    if let Some(alt) = node.attr("alt-text").or_else(|| node.attr("alt")) {
                        let structural = [
                            "src",
                            "width",
                            "height",
                            "content-width",
                            "content-height",
                            "scaling",
                            "alt-text",
                            "alt",
                            "overflow",
                        ];
                        let child_style = self.apply_properties(node, style, &structural);
                        sink.push_run(child_style.run(
                            alt.to_string(),
                            href.map(str::to_string),
                            None,
                        ));
                    } else {
                        self.diagnose(
                            "ARO-FO-001",
                            format!(
                                "Unsupported XSL-FO element <fo:{}> in static content",
                                node.name
                            ),
                        );
                    }
                } else if let Some(image) = self.compile_image(node, instream) {
                    sink.push_flow(Flowable::Image(image));
                }
            }
            "marker" => {
                let marker_style = self.apply_properties(node, style, &["marker-class-name"]);
                match node
                    .attr("marker-class-name")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    Some(class) => {
                        let mut temp = InlineSink::default();
                        let mut nested = Vec::new();
                        self.compile_inline_children(
                            node,
                            &marker_style,
                            None,
                            RenderMode::Body,
                            &mut temp,
                            &mut nested,
                        );
                        temp.flush();
                        trim_segments(&mut temp.segments);
                        let text = join_sink_text(&temp).trim().to_string();
                        self.markers.entry(class.to_string()).or_insert(text);
                    }
                    None => self.diagnose(
                        "ARO-FO-002",
                        "XSL-FO element <fo:marker> is missing marker-class-name".to_string(),
                    ),
                }
            }
            "retrieve-marker" | "retrieve-table-marker" => {
                let child_style = self.apply_properties(node, style, &["retrieve-class-name"]);
                self.register_style(node, &child_style);
                match node
                    .attr("retrieve-class-name")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    Some(class) => {
                        if node.name == "retrieve-table-marker" {
                            let value = self
                                .table_markers
                                .as_ref()
                                .and_then(|markers| markers.get(class))
                                .cloned()
                                .unwrap_or_default();
                            if !value.is_empty() {
                                let text = if matches!(class, "table_number" | "table_continued") {
                                    format!("{{{{table_marker:{class}:{value}}}}}")
                                } else {
                                    value
                                };
                                sink.push_run(child_style.run(
                                    text,
                                    href.map(str::to_string),
                                    None,
                                ));
                            }
                        } else {
                            sink.push_run(child_style.run(
                                format!("{{{{retrieve-marker:{class}}}}}"),
                                href.map(str::to_string),
                                None,
                            ));
                        }
                    }
                    None => self.diagnose(
                        "ARO-FO-002",
                        format!(
                            "XSL-FO element <fo:{}> is missing retrieve-class-name",
                            node.name
                        ),
                    ),
                }
            }
            // FOP tolerates block-level children nested in inline content
            // (for example an fo:block-container Note inside an fo:inline
            // paragraph): pending inline runs end the current line and the
            // block flows as a separate block-level item.
            "block-container" | "block" | "list-block" | "table" => {
                let base = style.inherited();
                let mut flowables = Vec::new();
                if self.compile_block_level_element(node, &base, &mut flowables) {
                    for flowable in flowables {
                        sink.push_flow(flowable);
                    }
                } else {
                    self.unsupported_element(node);
                }
            }
            _ => self.unsupported_element(node),
        }
    }

    fn footnote_runs_blocks(
        &mut self,
        node: &Element,
        base: &FoStyle,
        footnotes: &mut Vec<Footnote>,
        runs: &mut Vec<ParagraphRun>,
        style_out: &mut Option<FoStyle>,
    ) {
        match node.name.as_str() {
            "block-container" => {
                let structural = [
                    "position",
                    "absolute-position",
                    "top",
                    "left",
                    "right",
                    "bottom",
                    "width",
                    "height",
                    "display-align",
                ];
                let block_style = self.apply_properties(node, base, &structural);
                for child in &node.children {
                    if let Node::Element(el) = child {
                        if is_fo_element(el)
                            && matches!(el.name.as_str(), "block" | "block-container")
                        {
                            self.footnote_runs_blocks(el, &block_style, footnotes, runs, style_out);
                        } else if is_vendor_element(el)
                            && el.prefix == "fox"
                            && el.name == "destination"
                        {
                            self.register_destination(el);
                        }
                    }
                }
            }
            "block" => {
                let block_style = self.apply_properties(node, base, &[]);
                let mut sink = InlineSink::default();
                for child in &node.children {
                    match child {
                        Node::Text(text) => {
                            let normalized = normalize_text(text);
                            if !normalized.is_empty() {
                                sink.push_run(block_style.run(normalized, None, None));
                            }
                        }
                        Node::Element(el) => {
                            if is_fo_element(el) && el.name == "initial-property-set" {
                                continue;
                            }
                            if is_vendor_element(el)
                                && el.prefix == "fox"
                                && el.name == "destination"
                            {
                                self.register_destination(el);
                                continue;
                            }
                            if is_fo_element(el)
                                && matches!(el.name.as_str(), "block" | "block-container")
                            {
                                sink.flush();
                                self.footnote_runs_blocks(
                                    el,
                                    &block_style,
                                    footnotes,
                                    runs,
                                    style_out,
                                );
                                for segment in sink.segments.drain(..) {
                                    if let BlockSegment::Runs(seg_runs) = segment {
                                        runs.extend(seg_runs);
                                    }
                                }
                                continue;
                            }
                            self.compile_inline_element(
                                el,
                                &block_style,
                                None,
                                RenderMode::Body,
                                &mut sink,
                                footnotes,
                            );
                        }
                    }
                }
                sink.flush();
                trim_segments(&mut sink.segments);
                for segment in sink.segments.drain(..) {
                    match segment {
                        BlockSegment::Runs(seg_runs) => runs.extend(seg_runs),
                        BlockSegment::Flow(flow) => {
                            if let Flowable::Text(text) = *flow {
                                runs.extend(text.runs.clone());
                            }
                        }
                    }
                }
                if style_out.is_none() {
                    *style_out = Some(block_style);
                }
            }
            _ => {}
        }
    }

    fn compile_footnote(
        &mut self,
        node: &Element,
        style: &FoStyle,
        sink: &mut InlineSink,
        footnotes: &mut Vec<Footnote>,
    ) {
        let footnote_base = self.apply_properties(node, style, &[]);
        let mut marker_runs: Vec<ParagraphRun> = Vec::new();
        let mut marker_style = footnote_base.clone();
        let mut body_paragraphs: Vec<String> = Vec::new();
        let mut body_runs: Vec<ParagraphRun> = Vec::new();
        let mut body_style: Option<FoStyle> = None;
        let mut id = node
            .attr("id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        for child in &node.children {
            match child {
                Node::Text(text) => {
                    let normalized = normalize_text(text);
                    if !normalized.trim().is_empty() {
                        marker_runs.push(marker_style.run(normalized, None, None));
                    }
                }
                Node::Element(child_el) => {
                    if !is_fo_element(child_el) {
                        self.unsupported_element(child_el);
                        continue;
                    }
                    match child_el.name.as_str() {
                        "footnote-body" => {
                            if id.is_none() {
                                id = child_el
                                    .attr("id")
                                    .map(str::trim)
                                    .filter(|value| !value.is_empty())
                                    .map(str::to_string);
                            }
                            let _ = self.apply_properties(child_el, &FoStyle::default(), &["id"]);
                            for block_child in &child_el.children {
                                match block_child {
                                    Node::Element(block)
                                        if is_fo_element(block)
                                            && matches!(
                                                block.name.as_str(),
                                                "block" | "block-container"
                                            ) =>
                                    {
                                        let mut nested = Vec::new();
                                        let before = body_runs.len();
                                        self.footnote_runs_blocks(
                                            block,
                                            &footnote_base,
                                            &mut nested,
                                            &mut body_runs,
                                            &mut body_style,
                                        );
                                        let text: String = body_runs[before..]
                                            .iter()
                                            .map(|run| run.text.as_str())
                                            .collect();
                                        if !text.trim().is_empty() {
                                            body_paragraphs.push(text.trim().to_string());
                                        }
                                    }
                                    Node::Element(other)
                                        if is_vendor_element(other)
                                            && other.prefix == "fox"
                                            && other.name == "destination" =>
                                    {
                                        self.register_destination(other);
                                    }
                                    Node::Element(other) => self.unsupported_element(other),
                                    Node::Text(_) => {}
                                }
                            }
                        }
                        "inline" => {
                            let inline_style = self.apply_properties(child_el, &marker_style, &[]);
                            self.register_style(child_el, &inline_style);
                            marker_style = inline_style.clone();
                            let mut temp = InlineSink::default();
                            let mut nested = Vec::new();
                            self.compile_inline_children(
                                child_el,
                                &inline_style,
                                None,
                                RenderMode::Body,
                                &mut temp,
                                &mut nested,
                            );
                            for segment in temp.segments {
                                if let BlockSegment::Runs(runs) = segment {
                                    marker_runs.extend(runs);
                                }
                            }
                            marker_runs.extend(temp.runs);
                        }
                        _ => self.unsupported_element(child_el),
                    }
                }
            }
        }
        let marker_text = marker_runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>()
            .trim()
            .to_string();
        let marker = if marker_text.is_empty() {
            self.footnote_counter += 1;
            self.footnote_counter.to_string()
        } else {
            marker_text
        };
        let mut footnote = Footnote::new(marker.clone(), body_paragraphs);
        if let Some(footnote_style) = body_style {
            if !body_runs.is_empty() {
                footnote = footnote.with_runs(body_runs, footnote_style.to_text_style());
            }
        }
        if let Some(id) = id {
            footnote = footnote.with_id(id);
        }
        footnotes.push(footnote);
        let shift = marker_style.baseline_shift.or(Some(BaselineShift::Sup));
        sink.push_run(marker_style.run(marker, None, shift));
    }

    fn register_destination(&mut self, node: &Element) {
        self.check_attributes(node, &["internal-destination"]);
        match node
            .attr("internal-destination")
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(destination) => {
                if self.target_names.insert(destination.to_string()) {
                    self.targets.push(TargetSpec {
                        name: destination.to_string(),
                        selector: selector_for(destination),
                        extra: Map::new(),
                    });
                }
            }
            None => self.diagnose(
                "ARO-FO-002",
                "XSL-FO element <fox:destination> is missing internal-destination".to_string(),
            ),
        }
    }

    fn register_citation_target(&mut self, reference: &str, last: bool) {
        let (name, kind) = if last {
            (format!("{reference}:last"), "page-number-citation-last")
        } else {
            (reference.to_string(), "page-number-citation")
        };
        if !self.target_names.insert(name.clone()) {
            return;
        }
        let mut extra = Map::new();
        extra.insert("fo_kind".to_string(), Value::String(kind.to_string()));
        extra.insert("ref_id".to_string(), Value::String(reference.to_string()));
        self.targets.push(TargetSpec {
            name,
            selector: selector_for(reference),
            extra,
        });
    }

    // -----------------------------------------------------------------
    // Lists, tables, images
    // -----------------------------------------------------------------

    fn compile_list_block(&mut self, element: &Element) -> ListFlowable {
        let style = self.apply_properties(
            element,
            &self.base_style.clone(),
            &[
                "provisional-distance-between-starts",
                "provisional-label-separation",
            ],
        );
        let marker_width = self.length_attribute(element, "provisional-distance-between-starts");
        let body_indent = self.length_attribute(element, "provisional-label-separation");
        let mut items: Vec<ListItem> = Vec::new();
        let mut all_numeric = true;
        let mut saw_label = false;
        let mut label_font_size: Option<f64> = None;
        for child in &element.children {
            let Node::Element(item) = child else {
                continue;
            };
            if !is_fo_element(item) {
                if is_vendor_element(item) && item.prefix == "fox" && item.name == "destination" {
                    self.register_destination(item);
                    continue;
                }
                self.unsupported_element(item);
                continue;
            }
            if item.name != "list-item" {
                self.unsupported_element(item);
                continue;
            }
            let item_style = self.apply_properties(item, &style, &[]);
            let mut label_text = String::new();
            let mut body_flowables: Vec<Flowable> = Vec::new();
            for part in &item.children {
                let Node::Element(part) = part else {
                    continue;
                };
                if !is_fo_element(part) {
                    self.unsupported_element(part);
                    continue;
                }
                match part.name.as_str() {
                    "list-item-label" => {
                        let label_style = self.apply_properties(part, &item_style, &[]);
                        self.register_style(part, &label_style);
                        let previous_base =
                            std::mem::replace(&mut self.base_style, label_style.inherited());
                        if label_font_size.is_none()
                            && !part.children.iter().all(|child| match child {
                                Node::Text(text) => text.trim().is_empty(),
                                Node::Element(element) => {
                                    collect_all_text(element).trim().is_empty()
                                }
                            })
                        {
                            label_font_size = Some(label_style.to_text_style().font_size);
                        }
                        let mut parts: Vec<String> = Vec::new();
                        for label_child in &part.children {
                            match label_child {
                                Node::Element(block)
                                    if is_fo_element(block) && block.name == "block" =>
                                {
                                    let mut nested = Vec::new();
                                    let (text, _) = self.block_text_and_align(
                                        block,
                                        RenderMode::Body,
                                        &mut nested,
                                    );
                                    if !text.is_empty() {
                                        parts.push(text);
                                    }
                                }
                                Node::Element(other) => self.unsupported_element(other),
                                Node::Text(text) => {
                                    let normalized = normalize_text(text);
                                    let trimmed = normalized.trim();
                                    if !trimmed.is_empty() {
                                        parts.push(trimmed.to_string());
                                    }
                                }
                            }
                        }
                        label_text = parts.join(" ").trim().to_string();
                        self.base_style = previous_base;
                    }
                    "list-item-body" => {
                        let body_style = self.apply_properties(part, &item_style, &[]);
                        let previous_base =
                            std::mem::replace(&mut self.base_style, body_style.inherited());
                        self.compile_block_children(part, &mut body_flowables);
                        self.base_style = previous_base;
                    }
                    _ => self.unsupported_element(part),
                }
            }
            if label_text.is_empty() {
                all_numeric = false;
            } else {
                saw_label = true;
                if !is_ordered_marker(&label_text) {
                    all_numeric = false;
                }
            }
            let marker = if label_text.is_empty() {
                ListMarker::Text(String::new())
            } else {
                ListMarker::Text(label_text)
            };
            let item_text_style = item_style.to_text_style();
            items.push(
                ListItem::new(marker, body_flowables)
                    .with_space_before(item_text_style.margin_top)
                    .with_space_after(item_text_style.margin_bottom),
            );
        }
        let kind = if saw_label && all_numeric {
            ListKind::Ordered
        } else {
            ListKind::Bullet
        };
        let mut list = ListFlowable::new(items)
            .with_kind(kind)
            .with_style(style.to_text_style())
            .with_body_indent(0.0);
        let list_font_size = list.style.font_size;
        if let Some(size) = label_font_size {
            if list_font_size > 0.0 {
                list = list.with_marker_scale(size / list_font_size);
            }
        }
        if let Some(width) = marker_width {
            if width > 0.0 {
                list = list.with_marker_width(width);
            }
        }
        if let Some(indent) = body_indent {
            if indent >= 0.0 {
                list = list.with_body_indent(indent);
            }
        }
        self.register_style(element, &style);
        list
    }

    fn compile_table(&mut self, element: &Element) -> TableFlowable {
        let style = self.apply_properties(
            element,
            &self.base_style.clone(),
            &["width", "table-layout", "table-omit-footer-at-break"],
        );
        if let Some(raw) = element.attr("width") {
            let trimmed = raw.trim();
            if !trimmed.ends_with('%') && length(trimmed).is_none() {
                self.bad_value(element, "width", raw);
            }
        }
        if let Some(raw) = element.attr("table-layout") {
            if !matches!(raw.trim(), "fixed" | "auto") {
                self.bad_value(element, "table-layout", raw);
            }
        }
        if let Some(raw) = element.attr("table-omit-footer-at-break") {
            if !matches!(raw.trim(), "true" | "false" | "always" | "never" | "auto") {
                self.bad_value(element, "table-omit-footer-at-break", raw);
            }
        }
        let table_base = self.base_style.merged_with(&style);
        let previous_base = std::mem::replace(&mut self.base_style, table_base);
        let previous_table_markers = self.table_markers.replace(collect_table_markers(element));
        let mut column_widths: Vec<Option<f64>> = Vec::new();
        let mut column_weights: Vec<Option<f64>> = Vec::new();
        let mut header_rows: Vec<TableRow> = Vec::new();
        let mut body_rows: Vec<TableRow> = Vec::new();
        let mut footnotes: Vec<TableFootnote> = Vec::new();
        let mut caption: Option<String> = None;
        for child in &element.children {
            let Node::Element(child_el) = child else {
                continue;
            };
            if !is_fo_element(child_el) {
                self.unsupported_element(child_el);
                continue;
            }
            match child_el.name.as_str() {
                "table-column" => {
                    let _ = self.apply_properties(
                        child_el,
                        &FoStyle::default(),
                        &["column-width", "number-columns-repeated"],
                    );
                    let raw_width = child_el.attr("column-width").map(str::trim);
                    let weight = raw_width.and_then(proportional_column_weight);
                    let width = if weight.is_some() {
                        None
                    } else {
                        self.optional_column_width(child_el)
                    };
                    let repeat = self
                        .usize_attribute(child_el, "number-columns-repeated")
                        .unwrap_or(1)
                        .max(1);
                    for _ in 0..repeat {
                        column_widths.push(width);
                        column_weights.push(weight);
                    }
                }
                "table-header" => {
                    self.compile_table_rows(child_el, &mut header_rows, &mut footnotes);
                }
                "table-body" => {
                    self.compile_table_rows(child_el, &mut body_rows, &mut footnotes);
                }
                "table-row" => {
                    body_rows.push(self.compile_table_row(child_el, &mut footnotes));
                }
                "table-caption" => {
                    self.check_attributes(child_el, &["id"]);
                    let text = collapse_and_trim(&collect_all_text(child_el));
                    if !text.is_empty() && caption.is_none() {
                        caption = Some(text);
                    }
                }
                _ => self.unsupported_element(child_el),
            }
        }
        let mut table = Table::new(header_rows, body_rows);
        if !column_widths.is_empty() {
            let max_columns = table
                .rows()
                .map(|row| row.cells.iter().map(|cell| cell.colspan).sum::<usize>())
                .max()
                .unwrap_or(0);
            if let Some(weights) = column_weights.iter().copied().collect::<Option<Vec<f64>>>() {
                if weights.len() == max_columns && max_columns > 0 {
                    table = table.with_column_weights(weights);
                }
            } else if let Some(widths) = column_widths.iter().copied().collect::<Option<Vec<f64>>>()
            {
                if widths.len() == max_columns && max_columns > 0 {
                    table = table.with_column_widths(widths);
                }
            }
        }
        if let Some(caption) = caption {
            table = table.with_caption(caption);
        }
        if !footnotes.is_empty() {
            table = table.with_footnotes(footnotes);
        }
        if let Some(id) = element
            .attr("id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            table = table.with_id(id.to_string());
        }
        let text_style = style.to_text_style();
        self.base_style = previous_base;
        self.table_markers = previous_table_markers;
        self.register_style(element, &style);
        TableFlowable::new(table)
            .with_style(text_style)
            .with_cell_padding(0.0)
    }

    fn compile_table_rows(
        &mut self,
        container: &Element,
        rows: &mut Vec<TableRow>,
        footnotes: &mut Vec<TableFootnote>,
    ) {
        self.check_attributes(container, &["id", "role"]);
        for child in &container.children {
            let Node::Element(row) = child else {
                continue;
            };
            if !is_fo_element(row) {
                self.unsupported_element(row);
                continue;
            }
            if row.name == "table-row" {
                rows.push(self.compile_table_row(row, footnotes));
            } else {
                self.unsupported_element(row);
            }
        }
    }

    fn compile_table_row(&mut self, row: &Element, footnotes: &mut Vec<TableFootnote>) -> TableRow {
        let row_style =
            self.apply_properties(row, &self.base_style.clone(), &["height", "min-height"]);
        let row_base = self.base_style.merged_with(&row_style);
        let previous_base = std::mem::replace(&mut self.base_style, row_base);
        let min_height = self
            .length_attribute(row, "height")
            .or_else(|| self.length_attribute(row, "min-height"))
            .unwrap_or(0.0);
        let mut cells = Vec::new();
        for child in &row.children {
            let Node::Element(cell) = child else {
                continue;
            };
            if !is_fo_element(cell) {
                self.unsupported_element(cell);
                continue;
            }
            if cell.name == "table-cell" {
                cells.push(self.compile_table_cell(cell, footnotes));
            } else {
                self.unsupported_element(cell);
            }
        }
        self.base_style = previous_base;
        let mut table_row = TableRow::new(cells);
        if min_height > 0.0 {
            table_row = table_row.with_min_height(min_height);
        }
        table_row
    }

    fn compile_table_cell(
        &mut self,
        cell_element: &Element,
        footnotes: &mut Vec<TableFootnote>,
    ) -> TableCell {
        let cell_style = self.apply_properties(
            cell_element,
            &self.base_style.clone(),
            &[
                "number-columns-spanned",
                "number-rows-spanned",
                "display-align",
            ],
        );
        let cell_base = self.base_style.merged_with(&cell_style);
        let previous_base = std::mem::replace(&mut self.base_style, cell_base);
        let colspan = self
            .usize_attribute(cell_element, "number-columns-spanned")
            .unwrap_or(1)
            .max(1);
        let rowspan = self
            .usize_attribute(cell_element, "number-rows-spanned")
            .unwrap_or(1)
            .max(1);
        let valign = match cell_element.attr("display-align") {
            Some(raw) => match raw.trim() {
                "auto" => None,
                trimmed => match vertical_align_from_display(trimmed) {
                    Some(value) => Some(value),
                    None => {
                        self.bad_value(cell_element, "display-align", raw);
                        None
                    }
                },
            },
            None => None,
        };
        let mut block_footnotes: Vec<Footnote> = Vec::new();
        let mut blocks: Vec<Flowable> = Vec::new();
        let text_style = cell_style.to_text_style();
        let has_block = cell_element.children.iter().any(|child| match child {
            Node::Element(element) => {
                (is_fo_element(element) && is_block_level_element(element))
                    || (is_vendor_element(element)
                        && element.prefix == "fox"
                        && element.name == "destination")
            }
            _ => false,
        });
        if has_block {
            let block_base = cell_style.inherited();
            let mut sink = InlineSink::default();
            for child in &cell_element.children {
                match child {
                    Node::Text(text) => {
                        let normalized = normalize_text(text);
                        if !normalized.is_empty() {
                            sink.push_run(cell_style.run(normalized, None, None));
                        }
                    }
                    Node::Element(element) => {
                        if !is_fo_element(element) {
                            if is_vendor_element(element)
                                && element.prefix == "fox"
                                && element.name == "destination"
                            {
                                self.register_destination(element);
                            } else {
                                self.unsupported_element(element);
                            }
                            continue;
                        }
                        match element.name.as_str() {
                            "marker" => {
                                let mut marker_sink = InlineSink::default();
                                let mut nested = Vec::new();
                                self.compile_inline_element(
                                    element,
                                    &cell_style,
                                    None,
                                    RenderMode::Body,
                                    &mut marker_sink,
                                    &mut nested,
                                );
                            }
                            "initial-property-set" => {}
                            _ if is_block_level_element(element) => {
                                let mut anchored = false;
                                self.drain_inline_sink(
                                    &mut sink,
                                    &text_style,
                                    None,
                                    &mut anchored,
                                    &mut blocks,
                                );
                                let _ = self.compile_block_level_element(
                                    element,
                                    &block_base,
                                    &mut blocks,
                                );
                            }
                            _ => {
                                self.compile_inline_element(
                                    element,
                                    &cell_style,
                                    None,
                                    RenderMode::Body,
                                    &mut sink,
                                    &mut block_footnotes,
                                );
                            }
                        }
                    }
                }
            }
            let mut anchored = false;
            self.drain_inline_sink(&mut sink, &text_style, None, &mut anchored, &mut blocks);
        } else {
            let mut sink = InlineSink::default();
            self.compile_inline_children(
                cell_element,
                &cell_style,
                None,
                RenderMode::Body,
                &mut sink,
                &mut block_footnotes,
            );
            let mut anchored = false;
            self.drain_inline_sink(&mut sink, &text_style, None, &mut anchored, &mut blocks);
        }
        // Table footnotes collected while compiling block children become
        // table footnotes rather than inline markers in the cell flow.
        for flowable in &blocks {
            if let Flowable::FootnoteMarker(marker) = flowable {
                block_footnotes.push(marker.footnote.clone());
            }
        }
        blocks.retain(|flowable| !matches!(flowable, Flowable::FootnoteMarker(_)));
        let mut paragraphs: Vec<String> = Vec::new();
        collect_flowable_paragraphs(&blocks, &mut paragraphs);
        self.base_style = previous_base;
        let mut cell = TableCell::new(paragraphs)
            .with_colspan(colspan)
            .with_rowspan(rowspan);
        cell.blocks = blocks;
        let extra_length = |key: &str| -> Option<f64> {
            cell_style
                .extra
                .get(key)
                .and_then(Value::as_str)
                .and_then(length)
        };
        let border_width = |key: &str| -> Option<f64> {
            cell_style
                .extra
                .get(key)
                .and_then(Value::as_str)
                .and_then(|raw| raw.split_whitespace().find_map(length))
        };
        let shorthand_border = border_width("border");
        let shorthands = extra_length("padding");
        cell.padding_left = extra_length("padding_left").or(shorthands).unwrap_or(0.0);
        cell.padding_right = extra_length("padding_right").or(shorthands).unwrap_or(0.0);
        cell.padding_top = extra_length("padding_top").or(shorthands).unwrap_or(0.0);
        cell.padding_bottom = extra_length("padding_bottom").or(shorthands).unwrap_or(0.0);
        cell.border_left = border_width("border_left")
            .or(shorthand_border)
            .unwrap_or(0.0);
        cell.border_right = border_width("border_right")
            .or(shorthand_border)
            .unwrap_or(0.0);
        cell.border_top = border_width("border_top")
            .or(shorthand_border)
            .unwrap_or(0.0);
        cell.border_bottom = border_width("border_bottom")
            .or(shorthand_border)
            .unwrap_or(0.0);
        if let Some(align) = cell_style.align {
            if !matches!(align, Alignment::Top | Alignment::Bottom) {
                cell = cell.with_align(align);
            }
        }
        if let Some(valign) = valign {
            cell = cell.with_valign(valign);
        }
        if let Some(key) = self.register_style(cell_element, &cell_style) {
            cell = cell.with_style_id(key);
        }
        for footnote in &block_footnotes {
            footnotes.push(TableFootnote::new(
                footnote.marker.clone(),
                footnote.body.clone(),
            ));
        }
        cell
    }

    /// Extracts inline MathML or SVG content of a foreign object as text
    /// runs: MathML via the shared MathML run extractor (`fox:actual-text`
    /// carries the serialized MathML), SVG from its `<text>` elements.
    fn extract_foreign_object_text(
        &mut self,
        node: &Element,
        style: &FoStyle,
        href: Option<&str>,
        sink: &mut InlineSink,
    ) -> bool {
        let has_math = node
            .children
            .iter()
            .any(|child| matches!(child, Node::Element(element) if element.name == "math"));
        if has_math {
            let extracted = node
                .attr("fox:actual-text")
                .map(|xml| crate::math_ml::extract_from_xml(xml, "math"))
                .unwrap_or_default();
            if !extracted.is_empty() {
                for math_run in extracted {
                    if math_run.text.is_empty() {
                        continue;
                    }
                    let mut run = style.run(math_run.text, href.map(str::to_string), None);
                    run.font_size_scale = math_run.font_size_scale;
                    run.baseline_shift = match math_run.baseline_shift {
                        crate::math_ml::BaselineShift::Normal => None,
                        crate::math_ml::BaselineShift::Sub => Some(BaselineShift::Sub),
                        crate::math_ml::BaselineShift::Sup => Some(BaselineShift::Sup),
                    };
                    sink.push_run(run);
                }
                return true;
            }
            let mut text = String::new();
            collect_text_nodes(node, &mut text);
            let normalized = collapse_ws(&text);
            let trimmed = normalized.trim();
            if !trimmed.is_empty() {
                sink.push_run(style.run(trimmed.to_string(), href.map(str::to_string), None));
            }
            return true;
        }
        let has_svg = node
            .children
            .iter()
            .any(|child| matches!(child, Node::Element(element) if element.name == "svg"));
        if has_svg {
            // Cover/lettering SVGs (doctype, docidentifier, edition) carry
            // display text; figure SVGs stay image flowables so their box
            // keeps its space in the flow.
            let alt = node
                .attr("alt-text")
                .or_else(|| node.attr("fox:alt-text"))
                .unwrap_or_default();
            if alt.starts_with("Figure") {
                return false;
            }
            let mut texts = Vec::new();
            collect_svg_texts(node, &mut texts);
            let joined = texts.join(" ");
            if joined.trim().is_empty() {
                return false;
            }
            sink.push_run(style.run(joined, href.map(str::to_string), None));
            return true;
        }
        false
    }

    fn compile_image(&mut self, element: &Element, instream: bool) -> Option<ImageFlowable> {
        let structural = [
            "src",
            "width",
            "height",
            "content-width",
            "content-height",
            "scaling",
            "alt-text",
            "actual-text",
            "alt",
            "overflow",
        ];
        let style = self.apply_properties(element, &self.base_style.clone(), &structural);
        self.register_style(element, &style);
        let width_attr = element.attr("width").map(|raw| raw.trim().to_string());
        let content_width_attr = element
            .attr("content-width")
            .map(|raw| raw.trim().to_string());
        let height_attr = element.attr("height").map(|raw| raw.trim().to_string());
        let content_height_attr = element
            .attr("content-height")
            .map(|raw| raw.trim().to_string());
        let mut width = self
            .optional_image_length(element, "width")
            .or_else(|| self.optional_image_length(element, "content-width"));
        let height = self
            .optional_image_length(element, "height")
            .or_else(|| self.optional_image_length(element, "content-height"));
        let mut width_percent: Option<f64> = None;
        let mut display_width: Option<f64> = None;
        let abs_height = height_attr
            .as_deref()
            .and_then(length)
            .or_else(|| content_height_attr.as_deref().and_then(length))
            .filter(|value| *value > 0.0);
        let mut inline_svg: Option<String> = None;
        let src = if instream {
            self.instream_counter += 1;
            let svg_element = element.children.iter().find_map(|child| match child {
                Node::Element(child_el) if child_el.name.eq_ignore_ascii_case("svg") => {
                    Some(child_el)
                }
                _ => None,
            });
            if let Some(svg_el) = svg_element {
                let serialized = serialize_svg_element(svg_el);
                let src = encode_svg_data_uri(&serialized);
                inline_svg = Some(serialized);
                src
            } else {
                format!("instream-foreign-object-{}", self.instream_counter)
            }
        } else {
            match element
                .attr("src")
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(src) => resolve_resource_src(&clean_uri(src), self.base_dir.as_deref()),
                None => {
                    self.diagnose(
                        "ARO-FO-002",
                        "XSL-FO element <fo:external-graphic> is missing src".to_string(),
                    );
                    return None;
                }
            }
        };
        let intrinsic = if instream {
            inline_svg
                .as_deref()
                .and_then(svg_intrinsic_size)
                .or_else(|| {
                    let side = width.or(height)?;
                    Some((side, side))
                })
        } else {
            image_intrinsic_size(&src)
        };
        let abs_content = content_width_attr
            .as_deref()
            .and_then(length)
            .filter(|value| *value > 0.0);
        let abs_width = width_attr
            .as_deref()
            .and_then(length)
            .filter(|value| *value > 0.0);
        let pct_width = width_attr
            .as_deref()
            .and_then(|raw| raw.strip_suffix('%'))
            .and_then(|raw| raw.trim().parse::<f64>().ok());
        let pct_content = content_width_attr
            .as_deref()
            .and_then(|raw| raw.strip_suffix('%'))
            .and_then(|raw| raw.trim().parse::<f64>().ok());
        if let Some(value) = abs_content.or(abs_width) {
            display_width = Some(value);
            width = Some(value);
        } else if let Some((iw, ih)) = intrinsic {
            if let Some(percent) = pct_content {
                // FOP resolves a percentage `content-width` against the
                // image's intrinsic (DPI-resolved) width.
                display_width = Some(iw * percent.max(0.0) / 100.0);
            } else if let Some(h) = abs_height {
                display_width = Some(if ih > 0.0 { h * iw / ih } else { iw });
            } else {
                // `width="100%"` sizes the image area; the content keeps
                // its intrinsic DPI-resolved size (clamped by actual_width).
                display_width = Some(iw);
            }
        } else if let Some(percent) = pct_content.or(pct_width) {
            width_percent = Some(percent.max(0.0));
        }
        let (natural_width, natural_height) = if let Some((iw, ih)) = intrinsic {
            (iw, ih)
        } else {
            let nw = width.or(height).unwrap_or(0.0).max(0.0);
            let nh = height.or(width).unwrap_or(0.0).max(0.0);
            (nw, nh)
        };
        let mut image = ImageFlowable::new(src, natural_width, natural_height);
        if let Some(percent) = width_percent {
            image = image.with_width_percent(percent);
        } else if let Some(display) = display_width.or(width) {
            image = image.with_display_width(display.max(0.0));
        }
        let non_uniform = element
            .attr("scaling")
            .map(str::trim)
            .is_some_and(|value| value.eq_ignore_ascii_case("non-uniform"));
        if non_uniform {
            if let Some(display_height) = abs_height {
                image = image.with_display_height(display_height.max(0.0));
            }
        }
        if let Some(alt) = element
            .attr("alt-text")
            .or_else(|| element.attr("alt"))
            .or_else(|| element.attr("fox:alt-text"))
        {
            image = image.with_alt(alt.to_string());
        }
        image = image.with_style(style.to_text_style());
        Some(image)
    }

    // -----------------------------------------------------------------
    // Bookmarks
    // -----------------------------------------------------------------

    fn compile_bookmark(&mut self, node: &Element, level: u32) {
        self.check_attributes(node, &["internal-destination", "id", "starting-state"]);
        if let Some(raw) = node.attr("starting-state") {
            if !matches!(raw.trim(), "show" | "hide") {
                self.bad_value(node, "starting-state", raw);
            }
        }
        let destination = node
            .attr("internal-destination")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let selector_name = match destination {
            Some(destination) => destination,
            None => {
                self.diagnose(
                    "ARO-FO-002",
                    "XSL-FO element <fo:bookmark> is missing internal-destination".to_string(),
                );
                "bookmark".to_string()
            }
        };
        let mut label: Option<String> = None;
        for child in &node.children {
            let Node::Element(child_el) = child else {
                continue;
            };
            if !is_fo_element(child_el) {
                self.unsupported_element(child_el);
                continue;
            }
            match child_el.name.as_str() {
                "bookmark-title" => {
                    self.check_attributes(child_el, &[]);
                    let text = collapse_and_trim(&collect_all_text(child_el));
                    if !text.is_empty() && label.is_none() {
                        label = Some(text);
                    }
                }
                "bookmark" => self.compile_bookmark(child_el, level + 1),
                _ => self.unsupported_element(child_el),
            }
        }
        self.bookmarks.push(BookmarkSpec {
            selector: selector_for(&selector_name),
            level: Some(level),
            label,
        });
    }

    // -----------------------------------------------------------------
    // Style properties
    // -----------------------------------------------------------------

    fn register_style(&mut self, element: &Element, style: &FoStyle) -> Option<String> {
        let common = style.to_common_style();
        if common == Style::default() {
            return None;
        }
        let base_key = element
            .attr("id")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                self.style_counter += 1;
                format!("fo-{}-{}", element.name, self.style_counter)
            });
        let mut key = base_key.clone();
        if self.styles.contains_key(&key) {
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{base_key}-{suffix}");
                if !self.styles.contains_key(&candidate) {
                    key = candidate;
                    break;
                }
                suffix += 1;
            }
        }
        self.styles.insert(key.clone(), common.clone());
        if let Ok(selector) = Selector::from_str(&selector_name(&key)) {
            self.rules.push(Rule {
                selector,
                style: common,
            });
        }
        Some(key)
    }

    fn apply_properties(
        &mut self,
        element: &Element,
        base: &FoStyle,
        structural: &[&str],
    ) -> FoStyle {
        let mut style = base.clone();
        for (raw_key, raw_value) in &element.attributes {
            let normalized: String = match raw_key.split_once(':') {
                Some((prefix, local)) => {
                    if prefix == "fo" {
                        local.to_string()
                    } else {
                        if prefix == "fox"
                            && matches!(local, "alt-text" | "title" | "actual-text" | "placement")
                        {
                            continue;
                        }
                        if prefix == "xml" {
                            continue;
                        }
                        if prefix == "axf" {
                            self.apply_axf_attribute(element, &mut style, local, raw_value);
                            continue;
                        }
                        self.diagnose(
                            "ARO-FO-003",
                            format!("Unsupported XSL-FO vendor extension attribute {raw_key}"),
                        );
                        continue;
                    }
                }
                None => raw_key.clone(),
            };
            let key = normalized.as_str();
            if key == "id" || structural.contains(&key) {
                continue;
            }
            self.apply_property(element, &mut style, key, raw_value);
        }
        style
    }

    fn apply_axf_attribute(
        &mut self,
        element: &Element,
        style: &mut FoStyle,
        local: &str,
        raw: &str,
    ) {
        let qualified = format!("axf:{local}");
        let Some(entry) = axf::lookup_local(local) else {
            self.diagnose("ARO-FO-003", axf::unsupported_message(&qualified, None));
            return;
        };
        match entry.status {
            axf::AxfStatus::Mapped => match local {
                "text-orientation" => {
                    self.apply_property(element, style, "text-orientation", raw);
                }
                "text-combine-horizontal" => {
                    self.apply_property(element, style, "text-combine-upright", raw);
                }
                "text-autospace" => {
                    let tokens = axf::parse_tokens(raw);
                    if tokens
                        .iter()
                        .any(|token| token == "none" || token == "no-autospace")
                    {
                        style.text_autospace = Some(false);
                    } else if !tokens.is_empty()
                        && tokens.iter().all(|token| {
                            matches!(
                                token.as_str(),
                                "normal" | "auto" | "ideograph-alpha" | "ideograph-numeric"
                            )
                        })
                    {
                        style.text_autospace = Some(true);
                    } else {
                        self.bad_value(element, &qualified, raw);
                    }
                }
                "kerning-mode" => match raw.trim().to_ascii_lowercase().as_str() {
                    "none" => style.font_kerning = Some(false),
                    "normal" | "auto" | "contextual" => style.font_kerning = Some(true),
                    _ => self.bad_value(element, &qualified, raw),
                },
                _ => {
                    style
                        .extra
                        .insert(axf::extra_key(local), axf::typed_value(local, raw));
                }
            },
            axf::AxfStatus::Preserved => {
                style
                    .extra
                    .insert(axf::extra_key(local), axf::typed_value(local, raw));
            }
            axf::AxfStatus::Unsupported => {
                self.diagnose(
                    "ARO-FO-003",
                    axf::unsupported_message(&qualified, Some(entry)),
                );
            }
        }
    }

    fn apply_property(&mut self, element: &Element, style: &mut FoStyle, key: &str, raw: &str) {
        if key == "border"
            || key == "padding"
            || key.starts_with("border-")
            || key.starts_with("padding-")
        {
            style
                .extra
                .insert(key.replace('-', "_"), Value::String(raw.to_string()));
            return;
        }
        match key {
            "font-family" => {
                let mut families = raw
                    .split(',')
                    .map(|family| {
                        family
                            .trim()
                            .trim_matches('"')
                            .trim_matches('\'')
                            .to_string()
                    })
                    .filter(|family| !family.is_empty());
                if let Some(first) = families.next() {
                    style.font_name = Some(first);
                    let rest: Vec<String> = families.collect();
                    style.font_fallbacks = if rest.is_empty() { None } else { Some(rest) };
                }
            }
            "font-size" => {
                let trimmed = raw.trim();
                if trimmed == "inherit" {
                    // keep the inherited size
                } else if let Some(percent) = trimmed.strip_suffix('%') {
                    match (percent.trim().parse::<f64>(), style.font_size) {
                        (Ok(percent), Some(base)) if percent > 0.0 => {
                            style.font_size = Some(base * percent / 100.0);
                        }
                        (Ok(_), _) => {}
                        _ => self.bad_value(element, key, raw),
                    }
                } else {
                    match length(trimmed) {
                        Some(value) => style.font_size = Some(value),
                        None => self.bad_value(element, key, raw),
                    }
                }
            }
            "font-weight" => match parse_font_weight(raw) {
                Some(value) => style.font_weight = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "font-style" => match raw.trim() {
                "normal" => style.font_style = Some(FontStyle::Normal),
                "italic" => style.font_style = Some(FontStyle::Italic),
                "oblique" => style.font_style = Some(FontStyle::Oblique),
                _ => self.bad_value(element, key, raw),
            },
            "color" => style.fill_color = Some(raw.to_string()),
            "background-color" => style.background_color = Some(raw.to_string()),
            "text-align" => match parse_alignment(raw) {
                Some(align) => style.align = Some(align),
                None => self.bad_value(element, key, raw),
            },
            "text-decoration" => self.apply_text_decoration(element, style, raw),
            "text-transform" => match raw.trim() {
                "none" | "capitalize" | "uppercase" | "lowercase" => {
                    style.text_transform = Some(raw.trim().to_string());
                }
                _ => self.bad_value(element, key, raw),
            },
            "text-align-last" => match raw.trim() {
                "auto" | "start" | "end" | "center" | "justify" | "left" | "right" => {
                    style.extra.insert(
                        "text_align_last".to_string(),
                        Value::String(raw.trim().to_string()),
                    );
                }
                _ => self.bad_value(element, key, raw),
            },
            "text-indent" => match length(raw) {
                Some(value) => style.indent = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "line-height" => self.apply_line_height(element, style, raw),
            "space-before" => match length(raw) {
                Some(value) => {
                    style.space_before.plain = Some(value);
                    style.margin_top = None;
                }
                None => self.bad_value(element, key, raw),
            },
            "space-after" => match length(raw) {
                Some(value) => {
                    style.space_after.plain = Some(value);
                    style.margin_bottom = None;
                }
                None => self.bad_value(element, key, raw),
            },
            _ if key.starts_with("space-before.") || key.starts_with("space-after.") => {
                self.apply_space_component(element, style, key, raw);
            }
            "start-indent" | "margin-left" => {
                let trimmed = raw.trim();
                if matches!(trimmed, "label-end()" | "body-start()") {
                    style.extra.insert(
                        "start_indent_function".to_string(),
                        Value::String(trimmed.to_string()),
                    );
                } else {
                    match length(trimmed) {
                        Some(value) => style.margin_left = Some(value),
                        None => self.bad_value(element, key, raw),
                    }
                }
            }
            "end-indent" | "margin-right" => {
                let trimmed = raw.trim();
                if matches!(trimmed, "label-end()" | "body-start()") {
                    style.extra.insert(
                        "end_indent_function".to_string(),
                        Value::String(trimmed.to_string()),
                    );
                } else {
                    match length(trimmed) {
                        Some(value) => style.margin_right = Some(value),
                        None => self.bad_value(element, key, raw),
                    }
                }
            }
            "margin" => match length(raw) {
                Some(value) => {
                    style.margin_top = Some(value);
                    style.margin_bottom = Some(value);
                    style.margin_left = Some(value);
                    style.margin_right = Some(value);
                }
                None => self.bad_value(element, key, raw),
            },
            "margin-top" => match length(raw) {
                Some(value) => {
                    style.margin_top = Some(value);
                    style.space_before = SpaceParts::default();
                }
                None => self.bad_value(element, key, raw),
            },
            "margin-bottom" => match length(raw) {
                Some(value) => {
                    style.margin_bottom = Some(value);
                    style.space_after = SpaceParts::default();
                }
                None => self.bad_value(element, key, raw),
            },
            "keep-together" => match parse_keyword_bool(raw) {
                Some(value) => style.keep_together = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "keep-with-next" => match parse_keyword_bool(raw) {
                Some(value) => style.keep_with_next = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "keep-with-previous" => match parse_keyword_bool(raw) {
                Some(value) => style.keep_with_previous = Some(value),
                None => self.bad_value(element, key, raw),
            },
            _ if key.starts_with("keep-with-next.")
                || key.starts_with("keep-with-previous.")
                || key.starts_with("keep-together.") =>
            {
                match parse_keyword_bool(raw) {
                    Some(value) => {
                        if key.ends_with(".within-page") {
                            if key.starts_with("keep-with-next.") {
                                style.keep_with_next = Some(value);
                            } else if key.starts_with("keep-with-previous.") {
                                style.keep_with_previous = Some(value);
                            } else {
                                style.keep_together = Some(value);
                            }
                        } else if key == "keep-together.within-line" {
                            style.keep_together_within_line = value;
                        }
                        style
                            .extra
                            .insert(key.replace(['.', '-'], "_"), Value::Bool(value));
                    }
                    None => self.bad_value(element, key, raw),
                }
            }
            "line-height-shift-adjustment" => match raw.trim() {
                "consider-shifts" | "disregard-shifts" => {
                    style.extra.insert(
                        "line_height_shift_adjustment".to_string(),
                        Value::String(raw.trim().to_string()),
                    );
                }
                _ => self.bad_value(element, key, raw),
            },
            "font-selection-strategy" => match raw.trim() {
                "auto" | "character-by-character" => {}
                _ => self.bad_value(element, key, raw),
            },
            "span" => match raw.trim() {
                "all" => {
                    style
                        .extra
                        .insert("span".to_string(), Value::String("all".to_string()));
                }
                other => match other.parse::<u32>() {
                    Ok(value) if value >= 1 => {
                        style.extra.insert("span".to_string(), Value::from(value));
                    }
                    _ => self.bad_value(element, key, raw),
                },
            },
            "reference-orientation" => match raw.trim().parse::<i32>() {
                Ok(value) if (-360..=360).contains(&value) => {
                    style
                        .extra
                        .insert("reference_orientation".to_string(), Value::from(value));
                }
                _ => self.bad_value(element, key, raw),
            },
            "break-before" => match parse_break_value(raw) {
                Some(value) => {
                    style.break_before = Some(value);
                    style.page_break_before = Some(value == BreakValue::Page);
                }
                None => self.bad_value(element, key, raw),
            },
            "break-after" => match parse_break_value(raw) {
                Some(value) => {
                    style.break_after = Some(value);
                    style.page_break_after = Some(value == BreakValue::Page);
                }
                None => self.bad_value(element, key, raw),
            },
            "break-inside" => match raw.trim() {
                "auto" => style.break_inside = Some(BreakValue::Auto),
                "avoid" => style.break_inside = Some(BreakValue::Avoid),
                _ => self.bad_value(element, key, raw),
            },
            "widows" => match raw.trim().parse::<u32>() {
                Ok(value) => style.widows = Some(value),
                Err(_) => self.bad_value(element, key, raw),
            },
            "orphans" => match raw.trim().parse::<u32>() {
                Ok(value) => style.orphans = Some(value),
                Err(_) => self.bad_value(element, key, raw),
            },
            "writing-mode" => match parse_writing_mode(raw) {
                Some(value) => style.writing_mode = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "text-orientation" => match TextOrientation::from_name(raw) {
                Some(value) => style.text_orientation = Some(value),
                None => self.bad_value(element, key, raw),
            },
            "text-combine-upright" | "text-combine-horizontal" => {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none") {
                    style.text_combine_upright = None;
                } else {
                    match TextCombineUpright::from_name(trimmed) {
                        Some(value) => style.text_combine_upright = Some(value),
                        None => self.bad_value(element, key, raw),
                    }
                }
            }
            "id" | "role" => {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    style
                        .extra
                        .insert(key.to_string(), Value::String(trimmed.to_string()));
                }
            }
            "text-autospace" => match raw.trim().to_ascii_lowercase().as_str() {
                "normal" | "auto" | "ideograph-alpha" | "ideograph-numeric" => {
                    style.text_autospace = Some(true)
                }
                "none" | "no-autospace" => style.text_autospace = Some(false),
                _ => self.bad_value(element, key, raw),
            },
            "font-kerning" => match raw.trim().to_ascii_lowercase().as_str() {
                "normal" | "auto" => style.font_kerning = Some(true),
                "none" => style.font_kerning = Some(false),
                _ => self.bad_value(element, key, raw),
            },
            "vertical-align" => self.apply_vertical_align(element, style, key, raw),
            "alignment-baseline" => self.apply_alignment_baseline(element, style, raw),
            "baseline-shift" => match raw.trim() {
                "baseline" => style.baseline_shift = None,
                "sub" => style.baseline_shift = Some(BaselineShift::Sub),
                "super" | "sup" => style.baseline_shift = Some(BaselineShift::Sup),
                other => {
                    if is_relative_length(other) {
                        style.baseline_shift_raw = Some(other.to_string());
                    } else {
                        self.bad_value(element, key, raw);
                    }
                }
            },
            _ => self.unsupported_property(element, key),
        }
    }

    fn apply_text_decoration(&mut self, element: &Element, style: &mut FoStyle, raw: &str) {
        let mut tokens = Vec::new();
        let mut underline = false;
        let mut overline = false;
        let mut line_through = false;
        let mut valid = true;
        let mut saw_token = false;
        for token in raw.split_whitespace() {
            saw_token = true;
            match token {
                "none" => {}
                "underline" => {
                    underline = true;
                    tokens.push(token.to_string());
                }
                "overline" => {
                    overline = true;
                    tokens.push(token.to_string());
                }
                "line-through" => {
                    line_through = true;
                    tokens.push(token.to_string());
                }
                _ => valid = false,
            }
        }
        if !valid || !saw_token {
            self.bad_value(element, "text-decoration", raw);
            return;
        }
        style.underline = Some(underline);
        style.overline = Some(overline);
        style.line_through = Some(line_through);
        style.text_decoration = Some(tokens);
    }

    fn apply_line_height(&mut self, element: &Element, style: &mut FoStyle, raw: &str) {
        let trimmed = raw.trim();
        if trimmed == "normal" {
            style.line_spacing = Some(1.2);
            return;
        }
        if let Some(percent) = trimmed.strip_suffix('%') {
            if let Ok(value) = percent.trim().parse::<f64>() {
                if value.is_finite() && value > 0.0 {
                    style.line_spacing = Some(value / 100.0);
                    return;
                }
            }
        }
        if let Ok(value) = trimmed.parse::<f64>() {
            if value.is_finite() && value > 0.0 {
                style.line_spacing = Some(value);
                return;
            }
        }
        if let Some(value) = length(trimmed) {
            style.line_pitch = Some(value);
            return;
        }
        self.bad_value(element, "line-height", raw);
    }

    fn apply_space_component(
        &mut self,
        element: &Element,
        style: &mut FoStyle,
        key: &str,
        raw: &str,
    ) {
        let (before, component) = if let Some(rest) = key.strip_prefix("space-before.") {
            (true, rest)
        } else if let Some(rest) = key.strip_prefix("space-after.") {
            (false, rest)
        } else {
            self.unsupported_property(element, key);
            return;
        };
        let extra_key = key.replace(['.', '-'], "_");
        match component {
            "minimum" | "maximum" | "optimum" => match length(raw) {
                Some(value) => {
                    let parts = if before {
                        &mut style.space_before
                    } else {
                        &mut style.space_after
                    };
                    match component {
                        "minimum" => parts.minimum = Some(value),
                        "maximum" => parts.maximum = Some(value),
                        _ => parts.optimum = Some(value),
                    }
                    style
                        .extra
                        .insert(extra_key, Value::String(raw.to_string()));
                }
                None => self.bad_value(element, key, raw),
            },
            "conditionality" => match raw.trim() {
                "discard" | "retain" | "scroll" => {
                    style
                        .extra
                        .insert(extra_key, Value::String(raw.trim().to_string()));
                }
                _ => self.bad_value(element, key, raw),
            },
            _ => self.unsupported_property(element, key),
        }
    }

    fn apply_vertical_align(
        &mut self,
        element: &Element,
        style: &mut FoStyle,
        key: &str,
        raw: &str,
    ) {
        match raw.trim() {
            "baseline" => style.baseline_shift = None,
            "sub" => style.baseline_shift = Some(BaselineShift::Sub),
            "super" => style.baseline_shift = Some(BaselineShift::Sup),
            "middle" | "top" | "bottom" | "text-top" | "text-bottom" => {
                style.vertical_align = Some(raw.trim().to_string());
            }
            other if is_relative_length(other) => {
                style.vertical_align = Some(other.to_string());
            }
            _ => self.bad_value(element, key, raw),
        }
    }

    fn apply_alignment_baseline(&mut self, element: &Element, style: &mut FoStyle, raw: &str) {
        match raw.trim() {
            "baseline" | "auto" => {}
            "sub" => style.baseline_shift = Some(BaselineShift::Sub),
            "super" => style.baseline_shift = Some(BaselineShift::Sup),
            "before-edge" | "after-edge" | "text-before-edge" | "text-after-edge" | "central"
            | "middle" | "ideographic" | "alphabetic" | "hanging" | "mathematical" => {
                style.alignment_baseline = Some(raw.trim().to_string());
            }
            _ => self.bad_value(element, "alignment-baseline", raw),
        }
    }

    // -----------------------------------------------------------------
    // Streams, targets and model assembly
    // -----------------------------------------------------------------

    fn add_stream(&mut self, flow: Flow, target: String) {
        let spec = StreamSpec {
            flow,
            target: StreamTarget::Name(target),
        };
        if !self.streams.contains(&spec) {
            self.streams.push(spec);
        }
    }

    fn build_layout_spec(&self) -> LayoutSpec {
        let mut generated_extra = Map::new();
        if !self.page_marks.is_empty() {
            let mut map = Map::new();
            for (master, marks) in &self.page_marks {
                map.insert(
                    master.clone(),
                    Value::Array(marks.iter().cloned().map(Value::String).collect()),
                );
            }
            generated_extra.insert("page_marks".to_string(), Value::Object(map));
        }
        if !self.page_master_sequences.is_empty() {
            let mut map = Map::new();
            for (name, sequence) in &self.page_master_sequences {
                map.insert(name.clone(), sequence.clone());
            }
            generated_extra.insert("page_master_sequence".to_string(), Value::Object(map));
        }
        if !self.region_precedence.is_empty() {
            let mut map = Map::new();
            for (master, regions) in &self.region_precedence {
                let mut inner = Map::new();
                for (region, precedence) in regions {
                    inner.insert(region.clone(), Value::Bool(*precedence));
                }
                map.insert(master.clone(), Value::Object(inner));
            }
            generated_extra.insert("region_precedence".to_string(), Value::Object(map));
        }
        if !self.markers.is_empty() {
            let mut map = Map::new();
            for (class, text) in &self.markers {
                map.insert(class.clone(), Value::String(text.clone()));
            }
            generated_extra.insert("markers".to_string(), Value::Object(map));
        }
        if !self.static_content.is_empty() {
            let mut map = Map::new();
            for (name, value) in &self.static_content {
                map.insert(name.clone(), value.clone());
            }
            generated_extra.insert("static_content".to_string(), Value::Object(map));
        }
        if !self.pdf_catalog.is_empty() {
            generated_extra.insert(
                "pdf_catalog".to_string(),
                Value::Object(self.pdf_catalog.clone()),
            );
        }
        if !self.axf_page_sequence.is_empty() {
            let mut map = Map::new();
            for (key, value) in &self.axf_page_sequence {
                map.insert(key.clone(), value.clone());
            }
            generated_extra.insert("axf_page_sequence".to_string(), Value::Object(map));
        }
        let targets = if self.targets.is_empty() {
            None
        } else {
            Some(self.targets.clone())
        };
        let bookmarks = if self.bookmarks.is_empty() {
            None
        } else {
            Some(self.bookmarks.clone())
        };
        let generated = if targets.is_some() || bookmarks.is_some() || !generated_extra.is_empty() {
            Some(Generated {
                counters: None,
                string_set: None,
                targets,
                bookmarks,
                index: None,
                extra: generated_extra,
            })
        } else {
            None
        };
        let mut publication_extra = Map::new();
        if let Some(country) = &self.country {
            publication_extra.insert("country".to_string(), Value::String(country.clone()));
        }
        let publication = if self.title.is_some()
            || !self.languages.is_empty()
            || !publication_extra.is_empty()
        {
            Some(PublicationSpec {
                title: self.title.clone(),
                issn: None,
                languages: if self.languages.is_empty() {
                    None
                } else {
                    Some(self.languages.clone())
                },
                content_types: None,
                templates: None,
                toc: None,
                extra: publication_extra,
            })
        } else {
            None
        };
        LayoutSpec {
            schema: "arrolio.layoutspec".to_string(),
            schema_version: "0.1.0".to_string(),
            page_masters: self.templates.clone(),
            styles: if self.styles.is_empty() {
                None
            } else {
                Some(self.styles.clone())
            },
            rules: if self.rules.is_empty() {
                None
            } else {
                Some(self.rules.clone())
            },
            streams: if self.streams.is_empty() {
                None
            } else {
                Some(self.streams.clone())
            },
            annotation_lanes: None,
            generated,
            layers: None,
            hierarchy: None,
            publication,
        }
    }
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

fn add_edge_value(edge: &mut Option<Length>, value: f64) {
    let current = edge
        .as_ref()
        .and_then(crate::geometry::length_to_pt)
        .unwrap_or(0.0);
    *edge = Some(Length::Float((current + value).max(0.0)));
}

fn collapse_and_trim(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collapse_ws(raw: &str) -> String {
    let mut out = String::new();
    let mut in_whitespace = false;
    for ch in raw.chars() {
        // XSL-FO white-space collapsing applies to XML whitespace only
        // (space, tab, CR, LF). Unicode spacing characters such as thin
        // space U+2009 and no-break space U+00A0 are preserved and rendered
        // through the font fallback chain, as FOP does.
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            if !in_whitespace {
                out.push(' ');
                in_whitespace = true;
            }
        } else {
            out.push(ch);
            in_whitespace = false;
        }
    }
    out
}

/// Normalizes FO content text the way FOP does for the default
/// `linefeed-treatment` / XML whitespace rules: every whitespace run
/// (including newlines and source indentation between inline elements)
/// collapses to a single space. Unicode LINE SEPARATOR (U+2028) and
/// PARAGRAPH SEPARATOR (U+2029) are mandatory line breaks in FOP's text
/// layout — the Metanorma FO generator uses U+2028 to separate flattened
/// list items and address lines — so they are preserved as internal
/// forced breaks.
fn normalize_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_whitespace = false;
    for ch in raw.chars() {
        if ch == '\u{2028}' || ch == '\u{2029}' {
            if out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            in_whitespace = true;
            continue;
        }
        // XSL-FO white-space collapsing applies to XML whitespace only
        // (space, tab, CR, LF). Unicode spacing characters such as thin
        // space U+2009 and no-break space U+00A0 are preserved and rendered
        // through the font fallback chain, as FOP does.
        if matches!(ch, ' ' | '\t' | '\r' | '\n') {
            if !in_whitespace {
                out.push(' ');
                in_whitespace = true;
            }
        } else {
            out.push(ch);
            in_whitespace = false;
        }
    }
    out
}

fn collect_all_text(element: &Element) -> String {
    let mut out = String::new();
    for child in &element.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(node) => out.push_str(&collect_all_text(node)),
        }
    }
    out
}

fn join_template(previous: Option<String>, next: &str) -> String {
    if previous.as_deref() == Some(next) {
        return next.to_string();
    }
    match previous {
        Some(previous) if !previous.is_empty() => {
            if next.is_empty() {
                previous
            } else {
                format!("{previous} {next}")
            }
        }
        _ => next.to_string(),
    }
}

fn join_sink_text(sink: &InlineSink) -> String {
    let mut out = String::new();
    for segment in &sink.segments {
        if let BlockSegment::Runs(runs) = segment {
            for run in runs {
                out.push_str(&run.text);
            }
        }
    }
    for run in &sink.runs {
        out.push_str(&run.text);
    }
    out
}

/// Concatenates every text node below `element` (document order).
fn collect_text_nodes(element: &Element, out: &mut String) {
    for child in &element.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(child_element) => collect_text_nodes(child_element, out),
        }
    }
}

/// Collects the text of each SVG `<text>` element (descendant `<tspan>`s
/// included) in document order.
fn collect_svg_texts(element: &Element, out: &mut Vec<String>) {
    for child in &element.children {
        let Node::Element(child_element) = child else {
            continue;
        };
        if child_element.name == "text" {
            let mut text = String::new();
            collect_text_nodes(child_element, &mut text);
            let normalized = collapse_ws(&text);
            let trimmed = normalized.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        } else {
            collect_svg_texts(child_element, out);
        }
    }
}

fn trim_segments(segments: &mut Vec<BlockSegment>) {
    {
        if let Some(runs) = segments.iter_mut().find_map(|segment| match segment {
            BlockSegment::Runs(runs) => Some(runs),
            BlockSegment::Flow(_) => None,
        }) {
            if let Some(run) = runs.first_mut() {
                run.text = run.text.trim_start().to_string();
            }
        }
    }
    {
        if let Some(runs) = segments.iter_mut().rev().find_map(|segment| match segment {
            BlockSegment::Runs(runs) => Some(runs),
            BlockSegment::Flow(_) => None,
        }) {
            if let Some(run) = runs.last_mut() {
                run.text = run.text.trim_end().to_string();
            }
        }
    }
    for segment in segments.iter_mut() {
        if let BlockSegment::Runs(runs) = segment {
            runs.retain(|run| !run.text.is_empty());
        }
    }
    segments.retain(|segment| match segment {
        BlockSegment::Runs(runs) => !runs.is_empty(),
        BlockSegment::Flow(_) => true,
    });
}

fn length_value(points: f64) -> Length {
    if points >= 0.0 {
        Length::Float(points)
    } else {
        Length::WithUnit {
            value: points,
            unit: LengthUnit::Pt,
        }
    }
}

fn parse_alignment(raw: &str) -> Option<Alignment> {
    match raw.trim() {
        "left" | "start" => Some(Alignment::Left),
        "right" | "end" => Some(Alignment::Right),
        "center" => Some(Alignment::Center),
        "justify" => Some(Alignment::Justify),
        _ => None,
    }
}

fn vertical_align_from_display(raw: &str) -> Option<VerticalAlign> {
    match raw.trim() {
        "top" | "before" => Some(VerticalAlign::Top),
        "center" => Some(VerticalAlign::Middle),
        "bottom" | "after" => Some(VerticalAlign::Bottom),
        _ => None,
    }
}

fn parse_font_weight(raw: &str) -> Option<FontWeight> {
    match raw.trim() {
        "normal" | "bold" | "bolder" | "lighter" => Some(FontWeight::Name(raw.trim().to_string())),
        other => other
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && (1.0..=1000.0).contains(value))
            .map(FontWeight::Number),
    }
}

fn parse_keyword_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "always" => Some(true),
        "auto" | "never" => Some(false),
        _ => None,
    }
}

fn parse_break_value(raw: &str) -> Option<BreakValue> {
    match raw.trim() {
        "auto" => Some(BreakValue::Auto),
        "page" => Some(BreakValue::Page),
        "column" => Some(BreakValue::Column),
        "region" => Some(BreakValue::Region),
        "avoid" => Some(BreakValue::Avoid),
        _ => None,
    }
}

fn parse_writing_mode(raw: &str) -> Option<WritingMode> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "lr_tb" | "lrtb" | "lr" => Some(WritingMode::LrTb),
        "rl_tb" | "rltb" | "rl" => Some(WritingMode::RlTb),
        "tb_rl" | "tbrl" | "tb" => Some(WritingMode::TbRl),
        "tb_lr" | "tblr" => Some(WritingMode::TbLr),
        _ => None,
    }
}

fn is_relative_length(raw: &str) -> bool {
    let trimmed = raw.trim();
    if let Some(value) = trimmed.strip_suffix('%') {
        return value.parse::<f64>().is_ok();
    }
    length(trimmed).is_some()
}

fn named_page_size(name: &str) -> Option<PageSizeName> {
    match name.to_ascii_lowercase().as_str() {
        "a3" => Some(PageSizeName::A3),
        "a4" => Some(PageSizeName::A4),
        "a5" => Some(PageSizeName::A5),
        "a6" => Some(PageSizeName::A6),
        "letter" => Some(PageSizeName::Letter),
        "legal" => Some(PageSizeName::Legal),
        "tabloid" => Some(PageSizeName::Tabloid),
        _ => None,
    }
}

fn parse_page_size(raw: &str) -> Option<PageSize> {
    let mut landscape = false;
    let mut portrait = false;
    let mut dimensions = Vec::new();
    for token in raw.split_whitespace() {
        match token.to_ascii_lowercase().as_str() {
            "landscape" => landscape = true,
            "portrait" => portrait = true,
            _ => dimensions.push(token),
        }
    }
    let swap = landscape && !portrait;
    match dimensions.as_slice() {
        [single] => {
            if let Some(name) = named_page_size(single) {
                if swap {
                    let (width, height) = crate::geometry::page_size_pt(&PageSize::Named(name));
                    return Some(PageSize::Custom(Size {
                        width: height,
                        height: width,
                    }));
                }
                return Some(PageSize::Named(name));
            }
            let side = length(single)?;
            Some(PageSize::Custom(Size {
                width: side,
                height: side,
            }))
        }
        [width, height] => {
            let width = length(width)?;
            let height = length(height)?;
            if swap {
                Some(PageSize::Custom(Size {
                    width: height,
                    height: width,
                }))
            } else {
                Some(PageSize::Custom(Size { width, height }))
            }
        }
        _ => None,
    }
}

fn region_from_flow_name(flow: &str) -> String {
    match flow.trim() {
        "xsl-region-body" => "body".to_string(),
        "xsl-region-before" => "before".to_string(),
        "xsl-region-after" => "after".to_string(),
        "xsl-region-start" => "start".to_string(),
        "xsl-region-end" => "end".to_string(),
        "" => "body".to_string(),
        other => other.to_string(),
    }
}

fn stream_running_name(flow: &str) -> String {
    let mut name = String::new();
    for ch in flow.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-' {
            name.push(ch);
        } else {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches('-').to_string();
    let mut out: String = trimmed.chars().take(200).collect();
    match out.chars().next() {
        Some(ch) if ch.is_ascii_lowercase() => {}
        Some(_) => out.insert(0, 'r'),
        None => out.push_str("static"),
    }
    out
}

fn selector_name(raw: &str) -> String {
    let mut cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        return "fo-style".to_string();
    }
    if !cleaned.as_bytes()[0].is_ascii_alphabetic() {
        cleaned.insert(0, 'f');
    }
    cleaned.truncate(250);
    cleaned
}

fn selector_for(raw: &str) -> Selector {
    let name = selector_name(raw);
    if let Ok(selector) = Selector::from_str(&name) {
        return selector;
    }
    Selector {
        items: vec![SelectorItem {
            name: "target".to_string(),
            pseudos: Vec::new(),
        }],
    }
}

fn clean_uri(raw: &str) -> String {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("url(")
        .and_then(|rest| rest.strip_suffix(')'))
        .map(str::trim)
        .unwrap_or(trimmed);
    inner.trim_matches(|ch| ch == '"' || ch == '\'').to_string()
}

fn as_ordered_marker_digits(text: &str) -> bool {
    let trimmed = text.trim().trim_end_matches(['.', ')']);
    !trimmed.is_empty() && trimmed.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_ordered_marker(text: &str) -> bool {
    as_ordered_marker_digits(text)
}

fn initial_property_map(style: &FoStyle) -> Map<String, Value> {
    let mut map = Map::new();
    if let Some(name) = &style.font_name {
        map.insert("font_family".to_string(), Value::String(name.clone()));
    }
    if let Some(size) = style.font_size {
        map.insert("font_size".to_string(), Value::from(size));
    }
    if let Some(weight) = &style.font_weight {
        map.insert(
            "font_weight".to_string(),
            serde_json::to_value(weight).unwrap_or(Value::Null),
        );
    }
    if let Some(font_style) = style.font_style {
        map.insert(
            "font_style".to_string(),
            serde_json::to_value(font_style).unwrap_or(Value::Null),
        );
    }
    if let Some(color) = &style.fill_color {
        map.insert("color".to_string(), Value::String(color.clone()));
    }
    map
}

/// Collects the non-empty marker values defined inside a table (the
/// zero-height marker row carries `table_number` / `table_continued`).
fn collect_table_markers(element: &Element) -> BTreeMap<String, String> {
    fn walk(element: &Element, markers: &mut BTreeMap<String, String>) {
        for child in &element.children {
            let Node::Element(node) = child else {
                continue;
            };
            if node.name == "marker" {
                if let Some(class) = node
                    .attr("marker-class-name")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    let text = collapse_and_trim(&collect_all_text(node));
                    if !text.is_empty() {
                        markers.insert(class.to_string(), text);
                    }
                }
            }
            walk(node, markers);
        }
    }
    let mut markers = BTreeMap::new();
    walk(element, &mut markers);
    markers
}

/// Parses `proportional-column-width(n)` (or a percentage) into a relative
/// column width weight.
fn proportional_column_weight(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix("proportional-column-width(") {
        return inner
            .strip_suffix(')')
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0);
    }
    trimmed
        .strip_suffix('%')
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
}

/// Parses an XSL-FO `border` shorthand (`0.5pt solid black`,
/// `1.25pt solid rgb(0, 21, 50)`) into a [`BorderSide`].
fn parse_border_shorthand(raw: &str) -> Option<crate::flowables::BorderSide> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "none" | "hidden") {
        return None;
    }
    let mut rest = trimmed;
    let mut width = 1.0;
    if let Some((first, tail)) = trimmed.split_once(char::is_whitespace) {
        let token = first.trim();
        match token {
            "thin" => width = 0.5,
            "medium" => width = 1.0,
            "thick" => width = 2.0,
            "none" | "hidden" => return None,
            other => match length(other) {
                Some(value) => width = value,
                None => width = 1.0,
            },
        }
        rest = tail.trim();
    }
    let style_keywords = [
        "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset",
    ];
    let mut color = String::new();
    for keyword in style_keywords {
        if let Some(position) = rest.find(keyword) {
            let after = rest[position + keyword.len()..].trim();
            if !after.is_empty() {
                color = after.to_string();
            }
            break;
        }
    }
    if rest.trim() == "none" || rest.trim() == "hidden" {
        return None;
    }
    if color.is_empty() {
        color = "black".to_string();
    }
    if width <= 0.0 {
        return None;
    }
    Some(crate::flowables::BorderSide { width, color })
}

fn block_border_side(
    extra: &BTreeMap<String, Value>,
    side: &str,
) -> Option<crate::flowables::BorderSide> {
    let specific = format!("border_{side}");
    extra
        .get(&specific)
        .or_else(|| extra.get("border"))
        .and_then(Value::as_str)
        .and_then(parse_border_shorthand)
}

fn find_first_element<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    for child in &element.children {
        if let Node::Element(node) = child {
            if node.name == name {
                return Some(node);
            }
            if let Some(found) = find_first_element(node, name) {
                return Some(found);
            }
        }
    }
    None
}

fn contains_space_leader(element: &Element) -> bool {
    for child in &element.children {
        if let Node::Element(node) = child {
            if is_fo_element(node)
                && node.name == "leader"
                && node.attr("leader-pattern").map(str::trim) == Some("space")
            {
                return true;
            }
            if contains_space_leader(node) {
                return true;
            }
        }
    }
    false
}

fn static_font_size(container: &Element, block: &Element) -> Option<f64> {
    for element in [block, container] {
        if let Some(raw) = element.attr("font-size").map(str::trim) {
            if let Some(value) = length(raw).filter(|value| *value > 0.0) {
                return Some(value);
            }
        }
    }
    None
}

fn static_font_family(container: &Element, block: &Element, base: &FoStyle) -> Option<String> {
    for element in [block, container] {
        if let Some(raw) = element.attr("font-family") {
            if let Some(first) = raw.split(',').next().map(str::trim) {
                let first = first.trim_matches(|ch| ch == '"' || ch == '\'');
                if !first.is_empty() {
                    return Some(first.to_string());
                }
            }
        }
    }
    base.font_name.clone()
}

fn length(raw: &str) -> Option<f64> {
    let text = raw.trim();
    let (number, factor) = if let Some(value) = text.strip_suffix("mm") {
        (value, 2.83464567)
    } else if let Some(value) = text.strip_suffix("cm") {
        (value, 28.3464567)
    } else if let Some(value) = text.strip_suffix("in") {
        (value, 72.0)
    } else if let Some(value) = text.strip_suffix("pt") {
        (value, 1.0)
    } else if let Some(value) = text.strip_suffix("pc") {
        (value, 12.0)
    } else if let Some(value) = text.strip_suffix("px") {
        (value, 0.75)
    } else {
        (text, 1.0)
    };
    number.parse::<f64>().ok().map(|value| value * factor)
}

fn anchor_only_flowable(id: &str, style: &TextStyle) -> Flowable {
    let mut style = style.clone();
    style.margin_top = 0.0;
    style.margin_bottom = 0.0;
    Flowable::Text(TextFlowable::new(Vec::new(), style).with_anchor_id(id.to_string()))
}

#[allow(clippy::collapsible_match)]
fn attach_anchor_to_flowables(flowables: &mut [Flowable], id: &str) -> bool {
    for flowable in flowables {
        match flowable {
            Flowable::Text(text) => {
                if text.anchor_id.is_none() {
                    text.anchor_id = Some(id.to_string());
                    return true;
                }
            }
            Flowable::Group(group) => {
                if attach_anchor_to_flowables(&mut group.parts, id) {
                    return true;
                }
            }
            Flowable::Figure(figure) => {
                if attach_anchor_to_flowables(&mut figure.parts, id) {
                    return true;
                }
            }
            Flowable::List(list) => {
                for item in &mut list.items {
                    if attach_anchor_to_flowables(&mut item.body, id) {
                        return true;
                    }
                }
            }
            Flowable::Table(table) => {
                for row in table
                    .table
                    .header
                    .iter_mut()
                    .chain(table.table.body.iter_mut())
                {
                    for cell in &mut row.cells {
                        if attach_anchor_to_flowables(&mut cell.blocks, id) {
                            table.rebuild_grid();
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Applies an XSL-FO `text-transform` value, leaving internal generated
/// placeholders (`{{...}}`) intact so placeholder resolution still sees
/// their lowercase tokens.
fn apply_text_transform(text: &str, transform: &str) -> String {
    if matches!(transform, "none") || text.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            out.push_str(&transform_plain(&rest[..start], transform));
            out.push_str(&rest[start..start + 2 + end + 2]);
            rest = &after[end + 2..];
        } else {
            break;
        }
    }
    out.push_str(&transform_plain(rest, transform));
    out
}

fn transform_plain(text: &str, transform: &str) -> String {
    match transform {
        "uppercase" => text.to_uppercase(),
        "lowercase" => text.to_lowercase(),
        "capitalize" => {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for ch in text.chars() {
                if ch.is_whitespace() {
                    word_start = true;
                    out.push(ch);
                } else if word_start {
                    for upper in ch.to_uppercase() {
                        out.push(upper);
                    }
                    word_start = false;
                } else {
                    out.push(ch);
                }
            }
            out
        }
        _ => text.to_string(),
    }
}

/// Decodes a `data:` URI into its MIME type and raw bytes.
pub(crate) fn decode_data_uri(src: &str) -> Option<(String, Vec<u8>)> {
    let rest = src.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let lower = meta.to_ascii_lowercase();
    if !lower.ends_with(";base64") {
        return None;
    }
    let mime = meta.split(';').next().unwrap_or("").to_ascii_lowercase();
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    Some((mime, bytes))
}

const DEFAULT_IMAGE_DPI: f64 = 96.0;

fn pixels_to_points(width: f64, height: f64, dpi_x: f64, dpi_y: f64) -> (f64, f64) {
    let dpi_x = if dpi_x > 0.0 {
        dpi_x
    } else {
        DEFAULT_IMAGE_DPI
    };
    let dpi_y = if dpi_y > 0.0 {
        dpi_y
    } else {
        DEFAULT_IMAGE_DPI
    };
    (width / dpi_x * 72.0, height / dpi_y * 72.0)
}

/// PNG intrinsic size in points, resolving the `pHYs` physical pixel
/// density (pixels per metre) and defaulting to 96 DPI.
fn png_intrinsic_size(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?) as f64;
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?) as f64;
    if width == 0.0 || height == 0.0 {
        return None;
    }
    let mut dpi_x = DEFAULT_IMAGE_DPI;
    let mut dpi_y = DEFAULT_IMAGE_DPI;
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        if kind == b"pHYs" && len >= 9 && pos + 8 + 9 <= bytes.len() {
            let data = &bytes[pos + 8..pos + 8 + len];
            let ppu_x = u32::from_be_bytes(data[0..4].try_into().ok()?) as f64;
            let ppu_y = u32::from_be_bytes(data[4..8].try_into().ok()?) as f64;
            if data[8] == 1 && ppu_x > 0.0 {
                dpi_x = ppu_x * 0.0254;
                dpi_y = if ppu_y > 0.0 { ppu_y * 0.0254 } else { dpi_x };
            }
            break;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        let next = pos.checked_add(12)?.checked_add(len)?;
        if next <= pos {
            break;
        }
        pos = next;
    }
    Some(pixels_to_points(width, height, dpi_x, dpi_y))
}

/// JPEG intrinsic size in points, resolving JFIF density units and
/// defaulting to 96 DPI.
fn jpeg_intrinsic_size(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut dpi_x = DEFAULT_IMAGE_DPI;
    let mut dpi_y = DEFAULT_IMAGE_DPI;
    let mut index = 2usize;
    while index + 4 <= bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if marker == 0xFF {
            index += 1;
            continue;
        }
        if matches!(marker, 0xD8 | 0xD9) || (0xD0..=0xD7).contains(&marker) {
            index += 2;
            continue;
        }
        let segment_len = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if segment_len < 2 {
            return None;
        }
        let payload_start = index + 4;
        let payload_end = index + 2 + segment_len;
        if payload_end > bytes.len() {
            break;
        }
        let payload = &bytes[payload_start..payload_end];
        if marker == 0xE0 && payload.len() >= 12 && &payload[0..5] == b"JFIF\0" {
            let units = payload[7];
            let dx = u16::from_be_bytes([payload[8], payload[9]]) as f64;
            let dy = u16::from_be_bytes([payload[10], payload[11]]) as f64;
            if dx > 0.0 {
                match units {
                    1 => {
                        dpi_x = dx;
                        dpi_y = if dy > 0.0 { dy } else { dx };
                    }
                    2 => {
                        dpi_x = dx * 2.54;
                        dpi_y = if dy > 0.0 { dy * 2.54 } else { dpi_x };
                    }
                    _ => {}
                }
            }
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
            && payload.len() >= 5
        {
            let height = u16::from_be_bytes([payload[1], payload[2]]) as f64;
            let width = u16::from_be_bytes([payload[3], payload[4]]) as f64;
            if width > 0.0 && height > 0.0 {
                return Some(pixels_to_points(width, height, dpi_x, dpi_y));
            }
            return None;
        }
        index = payload_end;
    }
    None
}

/// GIF logical-screen size in points at the default 96 DPI.
fn gif_intrinsic_size(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 10 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
        return None;
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as f64;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as f64;
    if width == 0.0 || height == 0.0 {
        return None;
    }
    Some(pixels_to_points(
        width,
        height,
        DEFAULT_IMAGE_DPI,
        DEFAULT_IMAGE_DPI,
    ))
}

/// Serializes a parsed instream SVG subtree back to standalone SVG XML.
fn serialize_svg_element(element: &Element) -> String {
    let mut out = String::new();
    serialize_svg_node(element, &mut out, true);
    out
}

fn serialize_svg_node(element: &Element, out: &mut String, root: bool) {
    out.push('<');
    if !element.prefix.is_empty() {
        out.push_str(&element.prefix);
        out.push(':');
    }
    out.push_str(&element.name);
    if root {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    for (key, value) in &element.attributes {
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        for character in value.chars() {
            match character {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                other => out.push(other),
            }
        }
        out.push('"');
    }
    if element.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in &element.children {
        match child {
            Node::Element(nested) => serialize_svg_node(nested, out, false),
            Node::Text(text) => {
                for character in text.chars() {
                    match character {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        other => out.push(other),
                    }
                }
            }
        }
    }
    out.push_str("</");
    if !element.prefix.is_empty() {
        out.push_str(&element.prefix);
        out.push(':');
    }
    out.push_str(&element.name);
    out.push('>');
}

fn encode_svg_data_uri(svg: &str) -> String {
    use base64::Engine as _;
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg.as_bytes())
    )
}

/// Parses the root `<svg>` element attributes without a full XML parser
/// (used for SVG intrinsic sizing from inline/data-URI/external sources).
fn svg_root_attributes(svg: &str) -> Vec<(String, String)> {
    let Some(start) = svg.find("<svg") else {
        return Vec::new();
    };
    let bytes = svg.as_bytes();
    let mut index = start + 4;
    let mut attributes = Vec::new();
    loop {
        while index < bytes.len() && (bytes[index] as char).is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] == b'>' || bytes[index] == b'/' {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !(bytes[index] as char).is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'>'
            && bytes[index] != b'/'
        {
            index += 1;
        }
        let name = svg[name_start..index].to_string();
        while index < bytes.len() && (bytes[index] as char).is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            continue;
        }
        index += 1;
        while index < bytes.len() && (bytes[index] as char).is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || (bytes[index] != b'"' && bytes[index] != b'\'') {
            continue;
        }
        let quote = bytes[index];
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value = svg[value_start..index].to_string();
        if index < bytes.len() {
            index += 1;
        }
        attributes.push((name, value));
    }
    attributes
}

fn svg_attribute(attributes: &[(String, String)], name: &str) -> Option<String> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

fn svg_length_points(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() || raw.ends_with('%') {
        return None;
    }
    let split = raw
        .char_indices()
        .find(|(_, character)| {
            !(*character == '+'
                || *character == '-'
                || *character == '.'
                || character.is_ascii_digit()
                || *character == 'e'
                || *character == 'E')
        })
        .map(|(index, _)| index)
        .unwrap_or(raw.len());
    let number: f64 = raw[..split].parse().ok()?;
    let unit = raw[split..].trim().to_ascii_lowercase();
    let factor = match unit.as_str() {
        "" | "px" => 0.75,
        "pt" => 1.0,
        "pc" => 12.0,
        "in" => 72.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "q" => 72.0 / 101.6,
        _ => return None,
    };
    Some(number * factor)
}

/// Intrinsic SVG size in points from the root `width`/`height` attributes
/// or the `viewBox` (user units treated as CSS px at 96 dpi).
fn svg_intrinsic_size(svg: &str) -> Option<(f64, f64)> {
    let attributes = svg_root_attributes(svg);
    let width = svg_attribute(&attributes, "width").and_then(|raw| svg_length_points(&raw));
    let height = svg_attribute(&attributes, "height").and_then(|raw| svg_length_points(&raw));
    let view_box: Option<Vec<f64>> = svg_attribute(&attributes, "viewBox").and_then(|raw| {
        let numbers: Vec<f64> = raw
            .split(|character: char| {
                character.is_ascii_whitespace() || character == ',' || character == ';'
            })
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse::<f64>().ok())
            .collect();
        (numbers.len() == 4).then_some(numbers)
    });
    match (width, height, view_box) {
        (Some(w), Some(h), _) if w > 0.0 && h > 0.0 => Some((w, h)),
        (Some(w), None, Some(vb)) if w > 0.0 && vb[2] > 0.0 => Some((w, w * vb[3] / vb[2])),
        (None, Some(h), Some(vb)) if h > 0.0 && vb[3] > 0.0 => Some((h * vb[2] / vb[3], h)),
        (_, _, Some(vb)) if vb[2] > 0.0 && vb[3] > 0.0 => Some((vb[2] * 0.75, vb[3] * 0.75)),
        _ => None,
    }
}

fn image_intrinsic_size(src: &str) -> Option<(f64, f64)> {
    let bytes = if let Some((_mime, bytes)) = decode_data_uri(src) {
        bytes
    } else {
        std::fs::read(src).ok()?
    };
    if let Some(size) = png_intrinsic_size(&bytes) {
        return Some(size);
    }
    if let Some(size) = jpeg_intrinsic_size(&bytes) {
        return Some(size);
    }
    if let Some(size) = gif_intrinsic_size(&bytes) {
        return Some(size);
    }
    let is_svg = src
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("data:image/svg")
        || std::path::Path::new(src)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    if is_svg {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            return svg_intrinsic_size(text);
        }
    }
    // WebP and other raster formats: ask claricle for intrinsic metrics
    // (CSS pixels → points at 96 dpi).
    if let Ok(metrics) = claricle::image_metrics(&bytes) {
        if metrics.width > 0 && metrics.height > 0 {
            let scale = 72.0 / 96.0;
            return Some((
                f64::from(metrics.width) * scale,
                f64::from(metrics.height) * scale,
            ));
        }
    }
    None
}

fn collect_flowable_paragraphs(flowables: &[Flowable], out: &mut Vec<String>) {
    for flowable in flowables {
        match flowable {
            Flowable::Text(text) => {
                let joined: String = text.runs.iter().map(|run| run.text.as_str()).collect();
                let trimmed = joined.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            Flowable::Heading(heading) => {
                let trimmed = heading.title.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            Flowable::List(list) => {
                for item in &list.items {
                    collect_flowable_paragraphs(&item.body, out);
                }
            }
            Flowable::Group(group) => collect_flowable_paragraphs(&group.parts, out),
            Flowable::Figure(figure) => collect_flowable_paragraphs(&figure.parts, out),
            Flowable::Table(table) => {
                for row in table.table.header.iter().chain(table.table.body.iter()) {
                    for cell in &row.cells {
                        if !cell.blocks.is_empty() {
                            collect_flowable_paragraphs(&cell.blocks, out);
                        } else {
                            for paragraph in &cell.paragraphs {
                                let trimmed = paragraph.trim();
                                if !trimmed.is_empty() {
                                    out.push(trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Resolves generated-content placeholders in a compiled FO flowable list:
/// `{{page-number-citation:<ref>}}` and
/// `{{page-number-citation-last:<ref>}}` against `targets` (target name ->
/// page number) and `{{retrieve-marker:<class>}}` against `markers`.
pub fn resolve_placeholders(
    flowables: &[Flowable],
    targets: &BTreeMap<String, u32>,
    markers: &BTreeMap<String, String>,
    page_count: Option<u32>,
) -> Vec<Flowable> {
    flowables
        .iter()
        .map(|flowable| resolve_flowable_placeholders(flowable, targets, markers, page_count))
        .collect()
}

fn resolve_flowable_placeholders(
    flowable: &Flowable,
    targets: &BTreeMap<String, u32>,
    markers: &BTreeMap<String, String>,
    page_count: Option<u32>,
) -> Flowable {
    let resolve = |text: &str| resolve_text_placeholders(text, targets, markers, page_count);
    match flowable {
        Flowable::Text(text) => {
            let mut text = text.clone();
            for run in &mut text.runs {
                run.text = resolve(&run.text);
            }
            Flowable::Text(text)
        }
        Flowable::Heading(heading) => {
            let mut heading = heading.clone();
            heading.title = resolve(&heading.title);
            if let Some(number) = &heading.number {
                heading.number = Some(resolve(number));
            }
            Flowable::Heading(heading)
        }
        Flowable::PageSequence(sequence) => {
            let mut sequence = sequence.clone();
            sequence.header_template = sequence.header_template.map(|template| resolve(&template));
            sequence.footer_template = sequence.footer_template.map(|template| resolve(&template));
            sequence.title_template = sequence.title_template.map(|template| resolve(&template));
            Flowable::PageSequence(sequence)
        }
        Flowable::Group(group) => {
            let mut group = group.clone();
            group.parts = resolve_placeholders(&group.parts, targets, markers, page_count);
            Flowable::Group(group)
        }
        Flowable::Figure(figure) => {
            let mut figure = figure.clone();
            figure.parts = resolve_placeholders(&figure.parts, targets, markers, page_count);
            Flowable::Figure(figure)
        }
        Flowable::List(list) => {
            let mut list = list.clone();
            for item in &mut list.items {
                if let ListMarker::Text(text) = &mut item.marker {
                    *text = resolve(text);
                }
                item.body = resolve_placeholders(&item.body, targets, markers, page_count);
            }
            Flowable::List(list)
        }
        Flowable::Table(table) => {
            let mut table = table.clone();
            table.caption_text = table.caption_text.map(|caption| resolve(&caption));
            for row in table
                .table
                .header
                .iter_mut()
                .chain(table.table.body.iter_mut())
            {
                for cell in &mut row.cells {
                    for paragraph in &mut cell.paragraphs {
                        *paragraph = resolve(paragraph);
                    }
                    cell.blocks = resolve_placeholders(&cell.blocks, targets, markers, page_count);
                }
            }
            table.rebuild_grid();
            for footnote in &mut table.table.footnotes {
                footnote.marker = resolve(&footnote.marker);
                for paragraph in &mut footnote.body {
                    *paragraph = resolve(paragraph);
                }
            }
            table.grid = crate::table::Grid::build(&table.table);
            Flowable::Table(table)
        }
        Flowable::FootnoteMarker(marker) => {
            let mut marker = marker.clone();
            marker.footnote.marker = resolve(&marker.footnote.marker);
            for paragraph in &mut marker.footnote.body {
                *paragraph = resolve(paragraph);
            }
            Flowable::FootnoteMarker(marker)
        }
        other => other.clone(),
    }
}

fn resolve_text_placeholders(
    text: &str,
    targets: &BTreeMap<String, u32>,
    markers: &BTreeMap<String, String>,
    page_count: Option<u32>,
) -> String {
    if !text.contains("{{") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let token = &after[..end];
        let replacement = if let Some(reference) = token.strip_prefix("page-number-citation:") {
            targets.get(reference.trim()).map(u32::to_string)
        } else if let Some(reference) = token.strip_prefix("page-number-citation-last:") {
            targets
                .get(reference.trim())
                .map(u32::to_string)
                .or_else(|| page_count.map(|count| count.to_string()))
        } else {
            token
                .strip_prefix("retrieve-marker:")
                .map(|class| markers.get(class.trim()).cloned().unwrap_or_default())
        };
        match replacement {
            Some(value) => {
                out.push_str(&rest[..start]);
                out.push_str(&value);
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[..start + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Marker defaults recorded by the front end (`Generated.extra["markers"]`).
pub fn compiled_markers(compiled: &FoCompile) -> BTreeMap<String, String> {
    let mut markers = BTreeMap::new();
    let Some(generated) = &compiled.layout_spec.generated else {
        return markers;
    };
    let Some(Value::Object(map)) = generated.extra.get("markers") else {
        return markers;
    };
    for (class, value) in map {
        markers.insert(
            class.clone(),
            value.as_str().unwrap_or_default().to_string(),
        );
    }
    markers
}

fn refresh_flowable_measurers(flowables: &mut [Flowable]) {
    for flowable in flowables {
        match flowable {
            Flowable::Text(text) => text.refresh_measurer(),
            Flowable::Heading(heading) => heading.refresh_measurer(),
            Flowable::Group(group) => refresh_flowable_measurers(&mut group.parts),
            Flowable::Figure(figure) => refresh_flowable_measurers(&mut figure.parts),
            Flowable::List(list) => {
                for item in &mut list.items {
                    refresh_flowable_measurers(&mut item.body);
                }
            }
            Flowable::PositionedBlock(block) => {
                refresh_flowable_measurers(&mut block.children);
            }
            Flowable::TwoColumnBlock(block) => {
                refresh_flowable_measurers(&mut block.left_flowables);
                refresh_flowable_measurers(&mut block.right_flowables);
            }
            Flowable::Table(table) => {
                for row in table
                    .table
                    .header
                    .iter_mut()
                    .chain(table.table.body.iter_mut())
                {
                    for cell in &mut row.cells {
                        refresh_flowable_measurers(&mut cell.blocks);
                    }
                }
                table.rebuild_grid();
            }
            _ => {}
        }
    }
}

fn collect_flowable_fonts(flowables: &[Flowable], names: &mut Vec<String>) {
    fn push(names: &mut Vec<String>, style: &TextStyle) {
        for name in std::iter::once(&style.font_name).chain(style.font_fallbacks.iter()) {
            if !name.is_empty() && !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    for flowable in flowables {
        match flowable {
            Flowable::Text(text) => push(names, &text.style),
            Flowable::Heading(heading) => push(names, heading.style()),
            Flowable::Group(group) => {
                push(names, &group.style);
                collect_flowable_fonts(&group.parts, names);
            }
            Flowable::Figure(figure) => {
                push(names, &figure.style);
                collect_flowable_fonts(&figure.parts, names);
            }
            Flowable::List(list) => {
                push(names, &list.style);
                for item in &list.items {
                    collect_flowable_fonts(&item.body, names);
                }
            }
            Flowable::Table(table) => {
                push(names, &table.style);
                for row in table.table.header.iter().chain(table.table.body.iter()) {
                    for cell in &row.cells {
                        collect_flowable_fonts(&cell.blocks, names);
                    }
                }
            }
            Flowable::TwoColumnBlock(block) => {
                push(names, &block.style);
                collect_flowable_fonts(&block.left_flowables, names);
                collect_flowable_fonts(&block.right_flowables, names);
            }
            Flowable::PositionedBlock(block) => {
                push(names, &block.style);
                collect_flowable_fonts(&block.children, names);
            }
            Flowable::TocLine(line) => push(names, &line.style),
            Flowable::Note(note) => push(names, &note.style),
            _ => {}
        }
    }
}

fn compiled_font_names(compiled: &FoCompile) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    collect_flowable_fonts(&compiled.flowables, &mut names);
    if let Some(styles) = &compiled.layout_spec.styles {
        for style in styles.values() {
            if let Some(font) = &style.font {
                if !font.is_empty() && !names.contains(font) {
                    names.push(font.clone());
                }
            }
            if let Some(fallbacks) = &style.font_fallbacks {
                for fallback in fallbacks {
                    if !fallback.is_empty() && !names.contains(fallback) {
                        names.push(fallback.clone());
                    }
                }
            }
        }
    }
    names
}

/// Resolves the compiled document's font families to TrueType paths through
/// the system font scanner (for renderer embedding).
pub fn compiled_font_paths(compiled: &FoCompile) -> BTreeMap<String, String> {
    compiled_font_paths_with_dirs(compiled, &[])
}

/// Resolves compiled font families using `font_dirs` before the default
/// system font directories.
pub fn compiled_font_paths_with_dirs(
    compiled: &FoCompile,
    font_dirs: &[PathBuf],
) -> BTreeMap<String, String> {
    let mut directories = font_dirs.to_vec();
    directories.extend(crate::font_scanner::default_directories());
    let mut paths = BTreeMap::new();
    let mut scanner: Option<crate::font_scanner::FontScanner> = None;
    for name in compiled_font_names(compiled) {
        if crate::font::Resolver::standard_14(&name) {
            continue;
        }
        let scan = scanner
            .get_or_insert_with(|| crate::font_scanner::FontScanner::new(directories.clone()));
        if let Some(path) = scan.resolve(&name) {
            paths.insert(name, path);
        }
    }
    paths
}

/// Resolves referenced font families through the system font scanner and
/// registers the found TrueType files in the metrics registry, mirroring
/// the flavor pipeline's `register_fonts`.
fn register_compiled_fonts(compiled: &FoCompile) {
    let registered = crate::fontmetrics::Registry::ttf_paths();
    let mut scanner: Option<crate::font_scanner::FontScanner> = None;
    for name in compiled_font_names(compiled) {
        if crate::font::Resolver::standard_14(&name) || registered.contains_key(&name) {
            continue;
        }
        let scan =
            scanner.get_or_insert_with(crate::font_scanner::FontScanner::with_default_directories);
        if let Some(path) = scan.resolve(&name) {
            crate::fontmetrics::Registry::register_ttf(&name, &path);
        }
    }
}

/// Lays out compiled FO flowables on `page_master_name` (defaults to
/// `compiled.default_page_master`) with multi-pass resolution of
/// `fo:page-number-citation` and `fo:retrieve-marker` placeholders.
pub fn layout_compiled(
    compiled: &FoCompile,
    page_master_name: Option<&str>,
    document: DocumentInfo,
) -> Result<ResolutionOutcome, ModelError> {
    let name = page_master_name.unwrap_or(&compiled.default_page_master);
    let master = compiled
        .layout_spec
        .page_masters
        .get(name)
        .ok_or_else(|| ModelError::Validation(format!("unknown page master `{name}`")))?;
    register_compiled_fonts(compiled);
    let markers = compiled_markers(compiled);
    let mut base_flowables = compiled.flowables.clone();
    refresh_flowable_measurers(&mut base_flowables);
    resolve_layout(
        DEFAULT_MAX_PASSES,
        ResolutionState::default(),
        |state, _pass| {
            let flowables =
                resolve_placeholders(&base_flowables, &state.targets, &markers, state.page_count);
            let mut context = FlowContext::new();
            let psm = layout_flowables_with_context_and_options(
                master,
                name,
                &flowables,
                document.clone(),
                Some(&compiled.layout_spec),
                &mut context,
                LayoutOptions {
                    retry_split_tail: true,
                },
            );
            Ok((psm, context))
        },
    )
}

/// Result of projecting a [`LayoutSpec`] back to XSL-FO 1.1 XML.
#[derive(Debug, Clone, PartialEq)]
pub struct FoEmit {
    pub xml: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Emits XSL-FO 1.1 XML for the subset of LayoutSpec that FO expresses,
/// reporting constructs with no FO representation as typed diagnostics.
pub fn emit(spec: &LayoutSpec) -> FoEmit {
    let mut emitter = FoEmitter::default();
    emitter.emit_spec(spec);
    FoEmit {
        xml: emitter.xml,
        diagnostics: emitter.diagnostics,
    }
}

#[derive(Default)]
struct FoEmitter {
    xml: String,
    diagnostics: Vec<Diagnostic>,
}

impl FoEmitter {
    fn warn(&mut self, message: impl Into<String>) {
        if let Ok(diagnostic) = Diagnostic::new("ARO-FO-001", Severity::Warning, message) {
            self.diagnostics.push(diagnostic);
        }
    }

    fn emit_spec(&mut self, spec: &LayoutSpec) {
        self.xml
            .push_str("<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n");
        self.xml.push_str("  <fo:layout-master-set>\n");
        for (name, master) in &spec.page_masters {
            self.emit_page_master(name, master);
        }
        self.xml.push_str("  </fo:layout-master-set>\n");
        let default_master = if spec.page_masters.contains_key("body") {
            "body".to_string()
        } else {
            spec.page_masters
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| "body".to_string())
        };
        self.xml.push_str(&format!(
            "  <fo:page-sequence master-reference=\"{}\">\n",
            xml_attr(&default_master)
        ));
        self.xml
            .push_str("    <fo:flow flow-name=\"xsl-region-body\"/>\n");
        self.xml.push_str("  </fo:page-sequence>\n");
        self.xml.push_str("</fo:root>\n");
        if spec.styles.is_some() {
            self.warn("FO emitter cannot express LayoutSpec styles without flow content");
        }
        if spec.rules.is_some() {
            self.warn("FO emitter cannot express LayoutSpec rules");
        }
        if spec.streams.is_some() {
            self.warn("FO emitter cannot express explicit stream specs");
        }
        if spec.generated.is_some() {
            self.warn("FO emitter cannot express generated content specs");
        }
        if spec.annotation_lanes.is_some() {
            self.warn("FO emitter cannot express annotation lanes");
        }
        if spec.layers.is_some() || spec.hierarchy.is_some() || spec.publication.is_some() {
            self.warn("FO emitter cannot express layers, hierarchy or publication specs");
        }
    }

    fn emit_page_master(&mut self, name: &str, master: &PageMaster) {
        let mut attributes = vec![format!("master-name=\"{}\"", xml_attr(name))];
        match &master.size {
            PageSize::Named(PageSizeName::A3) => attributes.push("size=\"A3\"".to_string()),
            PageSize::Named(PageSizeName::A4) => attributes.push("size=\"A4\"".to_string()),
            PageSize::Named(PageSizeName::A5) => attributes.push("size=\"A5\"".to_string()),
            PageSize::Named(PageSizeName::A6) => attributes.push("size=\"A6\"".to_string()),
            PageSize::Named(PageSizeName::Letter) => attributes.push("size=\"letter\"".to_string()),
            PageSize::Named(PageSizeName::Legal) => attributes.push("size=\"legal\"".to_string()),
            PageSize::Named(PageSizeName::Tabloid) => {
                attributes.push("size=\"tabloid\"".to_string())
            }
            PageSize::Custom(size) => {
                attributes.push(format!("page-width=\"{}pt\"", trim_fo(size.width)));
                attributes.push(format!("page-height=\"{}pt\"", trim_fo(size.height)));
            }
        }
        match &master.margins {
            Margins::Single(length) => {
                attributes.push(format!("margin=\"{}pt\"", trim_fo(length_pt_value(length))));
            }
            Margins::Edges(edges) => {
                for (attribute, value) in [
                    ("margin-top", &edges.top),
                    ("margin-right", &edges.right),
                    ("margin-bottom", &edges.bottom),
                    ("margin-left", &edges.left),
                ] {
                    if let Some(length) = value {
                        attributes.push(format!(
                            "{attribute}=\"{}pt\"",
                            trim_fo(length_pt_value(length))
                        ));
                    }
                }
                if let Some(start) = &edges.start {
                    attributes.push(format!(
                        "margin-left=\"{}pt\"",
                        trim_fo(length_pt_value(start))
                    ));
                }
                if let Some(end) = &edges.end {
                    attributes.push(format!(
                        "margin-right=\"{}pt\"",
                        trim_fo(length_pt_value(end))
                    ));
                }
            }
        }
        if let Some(bleed) = &master.bleed {
            match bleed {
                Margins::Single(length) => {
                    attributes.push(format!("bleed=\"{}pt\"", trim_fo(length_pt_value(length))))
                }
                Margins::Edges(_) => self.warn("FO emitter supports only single-length bleed"),
            }
        }
        self.xml.push_str(&format!(
            "    <fo:simple-page-master {}>\n",
            attributes.join(" ")
        ));

        let mut columns_attributes = String::new();
        if let Some(columns) = &master.columns {
            columns_attributes.push_str(&format!(" column-count=\"{}\"", columns.count));
            if let Some(gap) = &columns.gap {
                columns_attributes.push_str(&format!(
                    " column-gap=\"{}pt\"",
                    trim_fo(length_pt_value(gap))
                ));
            }
            if let Some(width) = &columns.width {
                columns_attributes.push_str(&format!(
                    " column-width=\"{}pt\"",
                    trim_fo(length_pt_value(width))
                ));
            }
            if columns.rule.is_some() {
                self.warn("FO emitter cannot express column rules");
            }
        }
        let body_region = master.regions.get("body").cloned();
        if let Some(region) = &body_region {
            if region.margin.is_some()
                || region.extent.is_some()
                || region.alignment.is_some()
                || region.side.is_some_and(|side| side != RegionSide::Body)
            {
                self.warn(format!(
                    "FO emitter cannot express extended body-region attributes on {name}"
                ));
            }
        }
        self.xml
            .push_str(&format!("      <fo:region-body{columns_attributes}/>\n"));
        for (region_name, region) in &master.regions {
            if region_name == "body" {
                continue;
            }
            let element = match region_name.as_str() {
                "before" => Some("region-before"),
                "after" => Some("region-after"),
                "start" => Some("region-start"),
                "end" => Some("region-end"),
                _ => None,
            };
            let Some(element) = element else {
                self.warn(format!(
                    "FO emitter cannot express page region {name}.{region_name}"
                ));
                continue;
            };
            let mut attrs = String::new();
            if let Some(extent) = &region.extent {
                attrs.push_str(&format!(
                    " extent=\"{}pt\"",
                    trim_fo(length_pt_value(extent))
                ));
            }
            if let Some(margin) = &region.margin {
                attrs.push_str(&format!(
                    " margin=\"{}pt\"",
                    trim_fo(length_pt_value(margin))
                ));
            }
            if let Some(alignment) = region.alignment {
                let value = match alignment {
                    Alignment::Top => "before",
                    Alignment::Center => "center",
                    Alignment::Bottom => "after",
                    _ => "before",
                };
                attrs.push_str(&format!(" display-align=\"{value}\""));
            }
            self.xml
                .push_str(&format!("      <fo:{element}{attrs}/>\n"));
        }
        if master.character_grid.is_some() || master.furniture.is_some() {
            self.warn(format!(
                "FO emitter cannot express character grid or furniture on {name}"
            ));
        }
        self.xml.push_str("    </fo:simple-page-master>\n");
    }
}

fn length_pt_value(length: &Length) -> f64 {
    match length {
        Length::Integer(value) => *value as f64,
        Length::Float(value) => *value,
        Length::WithUnit { value, unit } => match unit {
            LengthUnit::Pt => *value,
            LengthUnit::Mm => *value * 2.83464567,
            LengthUnit::Cm => *value * 28.3464567,
            LengthUnit::In => *value * 72.0,
            LengthUnit::Pc => *value * 12.0,
            LengthUnit::Em | LengthUnit::Rem => *value * 12.0,
            LengthUnit::Percent => *value,
        },
    }
}

fn trim_fo(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('.') && !text.contains('e') && !text.contains('E') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}
