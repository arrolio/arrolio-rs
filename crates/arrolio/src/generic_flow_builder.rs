//! Runtime content tree → layout flowable conversion mirroring Ruby
//! `Arrolio::GenericFlowBuilder` and its extracted emission modules
//! (`Sequences`, `Terms`, `Notes`, `Figures`, `Lists`, `Bibliography`,
//! `Tables`).
//!
//! The builder is configuration-driven: a flavor's `flow_rules.yml`
//! (parsed YAML value) drives page sequences, cover content, spacing and
//! marker geometry, while a [`LayoutSpec`] resolves named styles into
//! [`TextStyle`] values.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Map, Value};

use crate::asset_resolver::AssetResolver;
use crate::common::Alignment;
use crate::content_model::{
    self, BaselineShift, BibliographyItem, Document, Example, FigureGroup, Image as ContentImage,
    List as ContentList, Node, Note, Paragraph, Section, Table as ContentTable, TermEntry,
};
use crate::error::{ModelError, Result};
use crate::flowables::{
    FigureFlowable, Flowable, Footnote as LayoutFootnote, FootnoteMarkerFlowable, GroupFlowable,
    HeadingFlowable, ImageFlowable, ListFlowable, ListItem, ListKind, ListMarker, NoteFlowable,
    NoteLabelMode, PageBreak, PageSequenceStart, Spacer, TextFlowable, TextStyle,
};
use crate::fontmetrics::GlyphMeasurer;
use crate::layout_spec::LayoutSpec;
use crate::style::Definition;
use crate::table::{self, TableFlowable, TableFootnote, VerticalAlign};
use crate::textlayout::{BaselineShift as LayoutBaselineShift, ParagraphRun};

/// Ruby `GenericFlowBuilder::Figures::INLINE_SVG_PREFIX`.
pub const INLINE_SVG_PREFIX: &str = "inline-svg:";
/// Points per CSS pixel for SVG intrinsic dimensions (`LayoutSpec::Loader::PX_TO_PT`).
pub const SVG_PX_TO_PT: f64 = 0.75;

/// Input accepted as flow rules: a parsed value, YAML text, or a YAML path.
///
/// Ruby treats a `String` as a path; [`FlowRules::yaml`] selects text
/// explicitly instead.
#[derive(Debug, Clone)]
pub enum FlowRules {
    Value(Value),
    Yaml(String),
    Path(PathBuf),
}

impl FlowRules {
    pub fn value(value: Value) -> Self {
        FlowRules::Value(value)
    }

    pub fn yaml(yaml: impl Into<String>) -> Self {
        FlowRules::Yaml(yaml.into())
    }

    pub fn path(path: impl Into<PathBuf>) -> Self {
        FlowRules::Path(path.into())
    }

    fn load(self) -> Result<Value> {
        match self {
            FlowRules::Value(value) => Ok(value),
            FlowRules::Yaml(yaml) => Ok(normalize_rules(crate::style::parse_yaml(&yaml)?)),
            FlowRules::Path(path) => {
                let source = std::fs::read_to_string(&path).map_err(|error| {
                    ModelError::Validation(format!(
                        "could not read flow rules {}: {error}",
                        path.display()
                    ))
                })?;
                Ok(normalize_rules(crate::style::parse_yaml(&source)?))
            }
        }
    }
}

impl From<Value> for FlowRules {
    fn from(value: Value) -> Self {
        FlowRules::Value(value)
    }
}

impl From<PathBuf> for FlowRules {
    fn from(path: PathBuf) -> Self {
        FlowRules::Path(path)
    }
}

impl From<&Path> for FlowRules {
    fn from(path: &Path) -> Self {
        FlowRules::Path(path.to_path_buf())
    }
}

impl From<&str> for FlowRules {
    fn from(path: &str) -> Self {
        FlowRules::Path(PathBuf::from(path))
    }
}

impl From<String> for FlowRules {
    fn from(path: String) -> Self {
        FlowRules::Path(PathBuf::from(path))
    }
}

fn normalize_rules(value: Value) -> Value {
    if value.is_null() {
        Value::Object(Map::new())
    } else {
        value
    }
}

/// Configuration-driven builder from a runtime content document to
/// layout flowables.
#[derive(Debug, Clone)]
pub struct GenericFlowBuilder {
    layout_spec: LayoutSpec,
    rules: Value,
    asset_resolver: AssetResolver,
}

impl GenericFlowBuilder {
    /// Builds a builder from a layout spec, flow rules (value, YAML text,
    /// or path) and an optional asset resolver.
    pub fn new(
        layout_spec: LayoutSpec,
        rules: impl Into<FlowRules>,
        asset_resolver: Option<AssetResolver>,
    ) -> Result<Self> {
        let rules = rules.into().load()?;
        Ok(Self {
            layout_spec,
            rules,
            asset_resolver: asset_resolver
                .unwrap_or_else(|| AssetResolver::new(Vec::<String>::new())),
        })
    }

    /// Builds a builder loading the flow rules from a YAML file path.
    pub fn from_path(
        layout_spec: LayoutSpec,
        path: impl AsRef<Path>,
        asset_resolver: Option<AssetResolver>,
    ) -> Result<Self> {
        Self::new(layout_spec, FlowRules::path(path.as_ref()), asset_resolver)
    }

    /// Builds a builder from flow-rules YAML text.
    pub fn from_yaml(
        layout_spec: LayoutSpec,
        yaml: &str,
        asset_resolver: Option<AssetResolver>,
    ) -> Result<Self> {
        Self::new(layout_spec, FlowRules::yaml(yaml), asset_resolver)
    }

    /// Builds a builder from already-parsed flow rules.
    pub fn from_value(
        layout_spec: LayoutSpec,
        rules: Value,
        asset_resolver: Option<AssetResolver>,
    ) -> Result<Self> {
        Self::new(layout_spec, FlowRules::value(rules), asset_resolver)
    }

    pub fn layout_spec(&self) -> &LayoutSpec {
        &self.layout_spec
    }

    pub fn rules(&self) -> &Value {
        &self.rules
    }

    pub fn asset_resolver(&self) -> &AssetResolver {
        &self.asset_resolver
    }

    /// Converts `document` into the flowable list for the layout engine.
    pub fn build(&self, document: &Document) -> Vec<Flowable> {
        // A LayoutSpec `hierarchy` schema drives section heading numbers:
        // apply it to a copy of the runtime document so the builder's
        // `section.number` inputs reflect the configured hierarchy.
        let numbered = self.layout_spec.hierarchy.as_ref().map(|schema| {
            let mut document = document.clone();
            crate::hierarchy::apply_to_document(&mut document, schema);
            document
        });
        let document = numbered.as_ref().unwrap_or(document);
        let context = BuildContext {
            builder: self,
            document,
        };
        context.build()
    }

    /// Width of a bibliography marker (`tag` + space) in the resolved
    /// `bibitem_marker` style font (Ruby `marker_width_of`).
    pub fn marker_width_of(&self, tag: &str) -> f64 {
        if tag.is_empty() {
            return 0.0;
        }
        let definition = self.layout_spec.resolve_style("bibitem_marker");
        let measurer = if definition.font_fallbacks.is_empty() {
            GlyphMeasurer::new(&definition.font_name)
        } else {
            GlyphMeasurer::new_with_fallbacks(&definition.font_name, &definition.font_fallbacks)
        };
        measurer.width_of_string(&format!("{tag} "), definition.font_size)
    }
}

struct BuildContext<'a> {
    builder: &'a GenericFlowBuilder,
    document: &'a Document,
}

struct ListGeometry {
    marker_indent: f64,
    marker_width: f64,
    body_indent: f64,
    item_spacing: f64,
    marker_scale: f64,
}

struct TableGeometry {
    min_row_height: f64,
    cell_padding: f64,
    cell_padding_top: Option<f64>,
    footnote_font_size: Option<f64>,
}

impl BuildContext<'_> {
    // ---- build / sequences ----

    fn build(&self) -> Vec<Flowable> {
        let mut flowables = Vec::new();
        for sequence in self.page_sequences() {
            let Some(sequence) = sequence.as_object() else {
                continue;
            };
            let role = sequence.get("role").map(ruby_to_s).unwrap_or_default();
            let source = self.content_for(&role);
            if role != "cover" && role != "back_of_cover" && source.is_empty() {
                continue;
            }
            let start = self.sequence_start(sequence);
            let has_title_template = start.title_template.is_some();
            flowables.push(Flowable::PageSequence(start));
            // The part-title overlay is the document title block when the
            // adapter extracted one; otherwise it still consumes space.
            if has_title_template {
                match &self.document.title_block {
                    Some(title_block) => {
                        flowables.push(Flowable::Text(self.paragraph_flowable(title_block, false)));
                    }
                    None => flowables.push(Flowable::Spacer(Spacer::new(self.title_block_space()))),
                }
            }
            self.build_sequence_content(source, sequence, &mut flowables);
            if sequence.get("page_break_after").is_some_and(ruby_truthy) {
                flowables.push(Flowable::PageBreak(PageBreak::new()));
            }
        }
        self.append_endnotes(&mut flowables);
        flowables
    }

    fn page_sequences(&self) -> &[Value] {
        self.builder
            .rules
            .get("page_sequences")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn title_block_space(&self) -> f64 {
        match self
            .builder
            .rules
            .get("title")
            .and_then(|title| title.get("block_space"))
        {
            Some(value) if ruby_truthy(value) => value_to_f(value),
            _ => 0.0,
        }
    }

    fn content_for(&self, role: &str) -> &[Section] {
        match role {
            "preface" => &self.document.preface,
            "body" => &self.document.sections,
            "bibliography" => &self.document.bibliography,
            _ => &[],
        }
    }

    fn sequence_start(&self, sequence: &Map<String, Value>) -> PageSequenceStart {
        let role = sequence.get("role").map(ruby_to_s).unwrap_or_default();
        let title = if role == "body" {
            self.title_text()
        } else {
            None
        };
        let mut start = PageSequenceStart::new(role);
        start.header_template = self.interpolate(sequence.get("header"));
        start.footer_template = sequence
            .get("footer")
            .filter(|value| !value.is_null())
            .map(ruby_to_s);
        start.header_align = sequence
            .get("header_align")
            .filter(|value| ruby_truthy(value))
            .and_then(|value| Alignment::from_name(&ruby_to_s(value)));
        start.footer_align = sequence
            .get("footer_align")
            .filter(|value| ruby_truthy(value))
            .and_then(|value| Alignment::from_name(&ruby_to_s(value)))
            .unwrap_or(Alignment::Center);
        start.initial_page_number = sequence.get("initial_page_number").and_then(value_to_u32);
        start.title_template = title;
        start
    }

    fn build_sequence_content(
        &self,
        source: &[Section],
        sequence: &Map<String, Value>,
        out: &mut Vec<Flowable>,
    ) {
        let build_content = sequence
            .get("build_content")
            .map(ruby_to_s)
            .unwrap_or_default();
        if build_content == "cover_content" {
            self.build_cover_content(out);
        } else {
            let between_breaks = self.preface_clause_breaks(sequence);
            self.build_sections(source, out, between_breaks);
        }
    }

    fn preface_clause_breaks(&self, sequence: &Map<String, Value>) -> bool {
        let role = sequence.get("role").map(ruby_to_s).unwrap_or_default();
        role == "preface"
            && self
                .dig_truthy(&["preface", "page_break_between_clauses"])
                .is_some_and(ruby_truthy)
    }

    /// The first body page opens with the part title
    /// (`"Part {n} - {title}"`) when the docidentifier carries a trailing
    /// part number.
    fn title_text(&self) -> Option<String> {
        let title_block = self.document.title_block.as_ref()?;
        let text = title_block.text().trim().to_string();
        if text.is_empty() {
            return None;
        }
        let docidentifier = self
            .document
            .metadata
            .get("docidentifier")
            .map(ruby_to_s)
            .unwrap_or_default();
        match trailing_part_number(&docidentifier) {
            Some(part) => Some(format!("Part {part} - {text}")),
            None => Some(text),
        }
    }

    fn build_cover_content(&self, out: &mut Vec<Flowable>) {
        let entries = self
            .builder
            .rules
            .get("cover_content")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for entry in entries {
            let Some(entry) = entry.as_object() else {
                continue;
            };
            if !self.condition_matches(entry.get("when")) {
                continue;
            }
            match entry
                .get("type")
                .map(ruby_to_s)
                .unwrap_or_default()
                .as_str()
            {
                "spacer" => {
                    let size = entry.get("size").map(value_to_f).unwrap_or(0.0);
                    out.push(Flowable::Spacer(Spacer::new(size)));
                }
                "text" => {
                    let style_id = entry.get("style").map(ruby_to_s).unwrap_or_default();
                    let mut definition = self.resolve(&style_id);
                    if let Some(align) = entry.get("align") {
                        definition.align = ruby_to_s(align);
                    }
                    let text = self.interpolate(entry.get("source")).unwrap_or_default();
                    let style = TextStyle::from(&definition);
                    let run = paragraph_run_with_definition(&text, &definition);
                    out.push(Flowable::Text(TextFlowable::new(vec![run], style)));
                }
                _ => {}
            }
        }
    }

    fn append_endnotes(&self, flowables: &mut Vec<Flowable>) {
        if self.document.footnotes.is_empty() {
            return;
        }
        if !self.builder.rules.get("endnotes").is_some_and(ruby_truthy) {
            return;
        }
        flowables.push(Flowable::PageSequence(PageSequenceStart::new("endnotes")));
        for footnote in &self.document.footnotes {
            let body: Vec<Flowable> = footnote
                .body
                .iter()
                .filter_map(|node| match node {
                    Node::Paragraph(paragraph) => {
                        Some(Flowable::Text(self.paragraph_flowable(paragraph, false)))
                    }
                    _ => None,
                })
                .collect();
            let note = NoteFlowable::new(
                footnote.marker.clone(),
                body,
                self.resolve_text_style(&footnote.style_id),
            )
            .with_marker_width(22.0);
            flowables.push(Flowable::Note(note));
        }
    }

    // ---- sections ----

    fn build_sections(&self, sections: &[Section], out: &mut Vec<Flowable>, between_breaks: bool) {
        let section_rules = self.rules_object("section");
        let break_between = section_rules
            .and_then(|rules| rules.get("insert_page_break_before"))
            .is_some_and(ruby_truthy);
        let break_numbers: Vec<String> = section_rules
            .and_then(|rules| rules.get("page_break_before_numbers"))
            .and_then(Value::as_array)
            .map(|items| items.iter().map(ruby_to_s).collect())
            .unwrap_or_default();
        for (index, section) in sections.iter().enumerate() {
            let number = section.number.as_deref().unwrap_or("");
            let forced = break_numbers.iter().any(|candidate| candidate == number);
            let needs_break = (break_between || forced || between_breaks)
                && index > 0
                && !bibliography_section(section);
            if needs_break {
                out.push(Flowable::PageBreak(PageBreak::new()));
            }
            self.build_section_with_first(section, out, index == 0);
        }
    }

    /// Builds a section; `first_clause` is true when the section is the
    /// first clause among its parent's children (FO drops the sibling
    /// clause space-before rule for that case).
    fn build_section_with_first(
        &self,
        section: &Section,
        out: &mut Vec<Flowable>,
        first_clause: bool,
    ) {
        if section.heading() {
            let title = section.title.clone().unwrap_or_default();
            let mut definition = self.resolve(&section.title_style_id);
            if first_clause {
                if let Some(overrides) = self.dig_object(&["heading", "first_clause_space_before"])
                {
                    if let Some(value) = overrides
                        .get(&section.level.to_string())
                        .filter(|entry| ruby_truthy(entry))
                    {
                        definition.margin_top = value_to_f(value);
                    }
                }
            }
            let style = TextStyle::from(&definition);
            let mut heading = HeadingFlowable::new(title, style).with_level(section.level);
            if let Some(number) = &section.number {
                heading = heading.with_number(number.clone());
            }
            let gap = self.heading_number_gap(section.level);
            if gap > 0.0 {
                heading = heading.with_number_gap(gap);
            }
            if let Some(id) = &section.id {
                heading = heading.with_id(id.clone());
            }
            out.push(Flowable::Heading(heading));
        }

        let children: Vec<Node> = if !section.heading() && section.number.is_some() {
            prefix_number(section.number.as_deref().unwrap_or(""), &section.children)
        } else {
            section.children.clone()
        };
        let mut seen_section = false;
        for (index, child) in children.iter().enumerate() {
            let followed_by_keep = children.get(index + 1).is_some_and(keeps_with_previous);
            if let Node::Section(nested) = child {
                self.build_section_with_first(nested, out, !seen_section);
                seen_section = true;
            } else {
                self.append_child(child, out, true, followed_by_keep, false);
            }
        }
    }

    /// Gap between a heading's number and title from `heading.number_gap`
    /// (a scalar applies to every level; a mapping keys levels and
    /// `default`).
    fn heading_number_gap(&self, level: u32) -> f64 {
        let Some(value) = self.dig_truthy(&["heading", "number_gap"]) else {
            return 0.0;
        };
        if let Some(map) = value.as_object() {
            return map
                .get(&level.to_string())
                .or_else(|| map.get("default"))
                .filter(|entry| ruby_truthy(entry))
                .map(value_to_f)
                .unwrap_or(0.0);
        }
        value_to_f(value)
    }

    // ---- dispatch ----

    fn append_child(
        &self,
        child: &Node,
        out: &mut Vec<Flowable>,
        standalone: bool,
        followed_by_keep: bool,
        in_term: bool,
    ) {
        match child {
            Node::Paragraph(paragraph) => {
                let mut flowable = self.paragraph_flowable(paragraph, standalone);
                if followed_by_keep {
                    flowable.style.keep_with_next = true;
                }
                out.push(Flowable::Text(flowable));
                self.emit_footnote_markers_for(paragraph, out);
            }
            Node::Note(note) => {
                let mut note_flowable = self.note_flowable(note);
                if in_term {
                    // The term note_spacing spacers below encode the note's
                    // block spacing; do not also add the note style margins.
                    note_flowable.style.margin_top = 0.0;
                    note_flowable.style.margin_bottom = 0.0;
                }
                let term = self.rules_object("term");
                let before = if in_term {
                    map_f64(term, "note_spacing", 0.0)
                } else {
                    0.0
                };
                let after = if in_term {
                    map_f64(term, "note_spacing_after", before)
                } else {
                    0.0
                };
                let mut parts: Vec<Flowable> = Vec::new();
                if before > 0.0 {
                    parts.push(Flowable::Spacer(Spacer::new(before)));
                }
                parts.push(Flowable::Note(note_flowable));
                if after > 0.0 {
                    parts.push(Flowable::Spacer(Spacer::new(after)));
                }
                if parts.len() == 1 {
                    if let Some(part) = parts.pop() {
                        out.push(part);
                    }
                } else {
                    let style = TextStyle::from(&Definition::default());
                    let group = GroupFlowable::new(parts)
                        .with_style(style)
                        .with_keep_together(false);
                    out.push(Flowable::Group(group));
                }
            }
            Node::Example(example) => out.push(Flowable::Note(self.example_flowable(example))),
            Node::FigureGroup(group) => self.figure_group_flowable(group, out),
            Node::TermEntry(entry) => self.term_entry_flowable(entry, out),
            Node::BibliographyItem(item) => self.bibliography_item_flowable(item, out),
            Node::Section(section) => self.build_section_with_first(section, out, false),
            Node::Table(table) => out.push(Flowable::Table(self.table_flowable(table))),
            Node::List(list) => out.push(Flowable::List(self.list_flowable(list, None))),
            Node::Image(image) => out.push(Flowable::Image(self.image_flowable(image))),
            Node::Preformatted(preformatted) => {
                out.push(Flowable::Text(self.preformatted_flowable(preformatted)));
            }
            Node::PageBreak(_) => out.push(Flowable::PageBreak(PageBreak::new())),
            _ => {}
        }
    }

    fn emit_footnote_markers_for(&self, paragraph: &Paragraph, out: &mut Vec<Flowable>) {
        if paragraph.footnote_refs.is_empty() {
            return;
        }
        if !self
            .builder
            .rules
            .get("page_bottom_footnotes")
            .is_some_and(ruby_truthy)
        {
            return;
        }
        for ref_id in &paragraph.footnote_refs {
            let Some(footnote) = self.document.footnotes.iter().find(|footnote| {
                footnote.id.as_deref() == Some(ref_id.as_str()) || footnote.marker == *ref_id
            }) else {
                continue;
            };
            let mut layout_footnote =
                LayoutFootnote::new(footnote.marker.clone(), content_footnote_body(footnote));
            if let Some(id) = &footnote.id {
                layout_footnote = layout_footnote.with_id(id.clone());
            }
            let marker = FootnoteMarkerFlowable::new(layout_footnote)
                .with_style(self.resolve_text_style("footnote"));
            out.push(Flowable::FootnoteMarker(marker));
        }
    }

    // ---- paragraph / inline runs ----

    fn paragraph_flowable(&self, paragraph: &Paragraph, standalone: bool) -> TextFlowable {
        let runs = paragraph
            .inline_runs
            .iter()
            .map(|run| self.layout_run(run))
            .collect();
        let mut definition = self.resolve(&paragraph.style_id);
        if standalone && paragraph.style_id == "body" {
            definition.margin_bottom = self
                .dig_truthy(&["paragraph", "standalone_margin_bottom"])
                .map(value_to_f)
                .unwrap_or(10.0);
        }
        let style = TextStyle::from(&definition);
        let mut flowable = TextFlowable::new(runs, style);
        if let Some(id) = &paragraph.id {
            flowable = flowable.with_anchor_id(id.clone());
        }
        flowable
    }

    fn layout_run(&self, run: &content_model::InlineRun) -> ParagraphRun {
        let definition = self.resolve(&run.style_id);
        ParagraphRun {
            text: run.text.clone(),
            no_break: false,
            is_leader: false,
            font: Some(definition.font_name.clone()),
            font_fallbacks: definition.font_fallbacks.clone(),
            font_size: definition.font_size,
            font_size_scale: run.font_size_scale,
            character_spacing: definition.character_spacing,
            word_spacing: definition.word_spacing,
            fill_color: definition.fill_color_string(),
            underline: definition.underline,
            overline: definition.overline,
            emphasis_dot: definition.emphasis_dot,
            wavy: definition.wavy,
            side_line: definition.side_line.clone(),
            baseline_shift: match run.baseline_shift {
                BaselineShift::Normal => None,
                BaselineShift::Sub => Some(LayoutBaselineShift::Sub),
                BaselineShift::Sup => Some(LayoutBaselineShift::Sup),
            },
            href: run.href.clone(),
            direction: None,
            vertical_orientation: None,
            tate_chu_yoko: false,
            font_kerning: definition.font_kerning,
            hyphenate: definition.hyphenate,
            hyphenation_lang: definition.hyphenation_lang.clone(),
            hyphenator: None,
        }
    }

    fn preformatted_flowable(&self, preformatted: &content_model::Preformatted) -> TextFlowable {
        let definition = self.resolve("preformatted");
        let style = TextStyle::from(&definition);
        let mut runs = Vec::new();
        for (index, line) in preformatted.lines.iter().enumerate() {
            let text = if line.is_empty() { " " } else { line.as_str() };
            runs.push(paragraph_run_with_definition(text, &definition));
            if index + 1 < preformatted.lines.len() {
                runs.push(paragraph_run_with_definition("\n", &definition));
            }
        }
        TextFlowable::new(runs, style)
    }

    // ---- shared resolution / template helpers ----

    fn resolve(&self, style_id: &str) -> Definition {
        self.builder.layout_spec.resolve_style(style_id)
    }

    fn resolve_text_style(&self, style_id: &str) -> TextStyle {
        TextStyle::from(&self.resolve(style_id))
    }

    fn rules_object(&self, key: &str) -> Option<&Map<String, Value>> {
        self.builder
            .rules
            .get(key)
            .filter(|value| ruby_truthy(value))
            .and_then(Value::as_object)
    }

    fn dig_truthy(&self, path: &[&str]) -> Option<&Value> {
        let mut current = &self.builder.rules;
        for key in path {
            current = current.get(*key)?;
        }
        Some(current).filter(|value| ruby_truthy(value))
    }

    fn dig_object(&self, path: &[&str]) -> Option<&Map<String, Value>> {
        self.dig_truthy(path).and_then(Value::as_object)
    }

    fn condition_matches(&self, condition: Option<&Value>) -> bool {
        let Some(condition) = condition else {
            return true;
        };
        if condition.is_null() {
            return true;
        }
        match ruby_to_s(condition).as_str() {
            "title_part_present" => self.cover_present("title_part"),
            "title_intro_present" => self.cover_present("title_intro"),
            "title_complementary_present" => self.cover_present("title_complementary"),
            other => other
                .strip_suffix("_present")
                .is_some_and(|key| self.cover_present(key)),
        }
    }

    fn cover_present(&self, key: &str) -> bool {
        self.document
            .cover
            .as_ref()
            .and_then(|cover| cover.get(key))
            .map(ruby_to_s)
            .is_some_and(|value| !value.is_empty())
    }

    fn interpolate(&self, template: Option<&Value>) -> Option<String> {
        let template = template?;
        if template.is_null() {
            return None;
        }
        Some(interpolate_template(&ruby_to_s(template), self.document))
    }

    // ---- terms ----

    fn term_entry_flowable(&self, entry: &TermEntry, out: &mut Vec<Flowable>) {
        let term = self.rules_object("term");
        // The FO definition container holds the definition paragraphs/lists;
        // termnotes are siblings after it. FO keeps the term number and
        // title with the definition container's first child block (incl. its
        // margins); the container may then split before a later child.
        let container_items = entry
            .definition
            .iter()
            .take_while(|node| !matches!(node, Node::Note(_)))
            .count();
        let mut head: Vec<Flowable> = Vec::new();
        if let Some(number) = &entry.number {
            let mut definition = self.resolve("term");
            definition.margin_top = map_f64(term, "number_space_before", 12.0);
            definition.margin_bottom = 0.0;
            definition.line_spacing =
                map_f64(term, "preferred_line_spacing", definition.line_spacing);
            let style = TextStyle::from(&definition);
            let run = paragraph_run_with_definition(number, &definition);
            head.push(Flowable::Text(TextFlowable::new(vec![run], style)));
        }
        if let Some(preferred) = &entry.preferred {
            let mut definition = self.resolve("term");
            definition.margin_top = 0.0;
            definition.margin_bottom = map_f64(term, "preferred_space_after", 6.0);
            definition.line_spacing =
                map_f64(term, "preferred_line_spacing", definition.line_spacing);
            let style = TextStyle::from(&definition);
            let runs: Vec<ParagraphRun> = term_node_inline_runs(preferred)
                .iter()
                .map(|run| self.layout_run(run))
                .collect();
            head.push(Flowable::Text(TextFlowable::new(runs, style)));
        }
        if container_items > 0 {
            self.append_child(&entry.definition[0], &mut head, false, false, true);
            self.widen_first_definition_widows(&mut head);
        }
        if !head.is_empty() {
            let last_after = head.last().map(Flowable::space_after).unwrap_or(0.0);
            let style = TextStyle {
                margin_bottom: last_after,
                ..TextStyle::default()
            };
            let group = GroupFlowable::new(head)
                .with_style(style)
                .with_keep_together(true);
            out.push(Flowable::Group(group));
        }
        let first_remaining = if container_items > 0 { 1 } else { 0 };
        for (index, item) in entry.definition.iter().enumerate().skip(first_remaining) {
            self.append_child(item, out, false, false, true);
            if index == 0 {
                self.widen_first_definition_widows(out);
            } else {
                self.apply_sibling_spacing(out);
            }
        }
        if let Some(source) = &entry.source {
            let source_style_id = node_style_id(source, "term");
            let mut definition = self.resolve(source_style_id);
            definition.margin_top = map_f64(term, "source_space_before", 2.0);
            definition.margin_bottom = map_f64(term, "source_space_after", 2.0);
            let style = TextStyle::from(&definition);
            let runs: Vec<ParagraphRun> = term_node_inline_runs(source)
                .iter()
                .map(|run| self.layout_run(run))
                .collect();
            out.push(Flowable::Text(TextFlowable::new(runs, style)));
        }
    }

    fn widen_first_definition_widows(&self, out: &mut [Flowable]) {
        let widows = map_f64(self.rules_object("term"), "definition_widows", 1.0) as i64;
        if widows <= 1 {
            return;
        }
        let widows_u32 = u32::try_from(widows).unwrap_or(u32::MAX);
        let replacement = match out.last() {
            Some(Flowable::Text(last)) => {
                let mut style = last.style.clone();
                style.widows = widows_u32;
                Some(TextFlowable::new(last.runs.clone(), style))
            }
            _ => None,
        };
        if let Some(replacement) = replacement {
            if let Some(slot) = out.last_mut() {
                *slot = Flowable::Text(replacement);
            }
        }
    }

    fn apply_sibling_spacing(&self, out: &mut [Flowable]) {
        let spacing = map_f64(
            self.rules_object("term"),
            "definition_paragraph_space_before",
            0.0,
        );
        if spacing == 0.0 || out.is_empty() {
            return;
        }
        let replacement = match out.last() {
            Some(Flowable::Text(last)) => {
                let mut style = last.style.clone();
                style.margin_top = spacing;
                Some(TextFlowable::new(last.runs.clone(), style))
            }
            _ => None,
        };
        if let Some(replacement) = replacement {
            if let Some(slot) = out.last_mut() {
                *slot = Flowable::Text(replacement);
            }
        }
    }

    // ---- notes / examples ----

    fn note_flowable(&self, note: &Note) -> NoteFlowable {
        let body: Vec<Flowable> = note
            .body
            .iter()
            .filter_map(|node| self.note_body_flowable(node))
            .collect();
        let body = self.with_note_body_spacing(body);
        NoteFlowable::new(
            self.formatted_note_label(&note.label),
            body,
            self.resolve_text_style(&note.style_id),
        )
        .with_label_style(self.resolve_text_style("note_label"))
    }

    fn note_body_flowable(&self, node: &Node) -> Option<Flowable> {
        match node {
            Node::List(list) => Some(Flowable::List(self.list_flowable(list, Some("note")))),
            Node::Paragraph(paragraph) => {
                Some(Flowable::Text(self.paragraph_flowable(paragraph, false)))
            }
            _ => None,
        }
    }

    fn with_note_body_spacing(&self, body: Vec<Flowable>) -> Vec<Flowable> {
        let spacing = self
            .dig_truthy(&["note", "body_spacing"])
            .map(value_to_f)
            .unwrap_or(0.0);
        if spacing == 0.0 || body.len() < 2 {
            return body;
        }
        let last_index = body.len() - 1;
        let mut spaced = Vec::with_capacity(body.len() * 2 - 1);
        for (index, flowable) in body.into_iter().enumerate() {
            spaced.push(flowable);
            if index < last_index {
                spaced.push(Flowable::Spacer(Spacer::new(spacing)));
            }
        }
        spaced
    }

    fn formatted_note_label(&self, label: &str) -> String {
        if label.is_empty() {
            return String::new();
        }
        let suffix = self
            .dig_truthy(&["note", "label_suffix"])
            .map(ruby_to_s)
            .unwrap_or_else(|| ":".to_string());
        let trimmed = label.trim();
        let without_colon = trimmed.strip_suffix(':').unwrap_or(trimmed);
        let stripped = without_colon.trim();
        if stripped.is_empty() {
            return String::new();
        }
        if suffix.starts_with(':') {
            format!("{stripped}{suffix} ")
        } else {
            format!("{stripped} {suffix} ")
        }
    }

    fn example_flowable(&self, example: &Example) -> NoteFlowable {
        let body: Vec<Flowable> = example
            .body
            .iter()
            .filter_map(|node| match node {
                Node::Paragraph(paragraph) => {
                    Some(Flowable::Text(self.paragraph_flowable(paragraph, false)))
                }
                _ => None,
            })
            .collect();
        NoteFlowable::new(
            example.label.clone(),
            body,
            self.resolve_text_style(&example.style_id),
        )
        .with_body_indent(35.4)
        .with_label_mode(NoteLabelMode::Block)
    }

    // ---- figures / images ----

    fn figure_group_flowable(&self, group: &FigureGroup, out: &mut Vec<Flowable>) {
        let figure = self.rules_object("figure");
        let caption_gap = map_f64(figure, "caption_gap", 0.0);
        let block_gap = map_f64(figure, "block_gap", 0.0);

        let image = group.image.as_ref().map(|image| self.image_flowable(image));
        let caption = group.caption.as_ref().map(|caption| {
            let mut definition = self.resolve("figure_caption");
            definition.margin_top = caption_gap;
            let style = TextStyle::from(&definition);
            let runs = caption
                .inline_runs
                .iter()
                .map(|run| paragraph_run_with_definition(&run.text, &definition))
                .collect();
            TextFlowable::new(runs, style)
        });
        let Some(image) = image else {
            if let Some(caption) = caption {
                out.push(Flowable::Text(caption));
            }
            return;
        };
        let image = with_block_gap(image, block_gap);
        if let Some(caption) = caption {
            out.push(Flowable::Figure(FigureFlowable::new(
                Flowable::Image(image),
                Flowable::Text(caption),
            )));
        } else {
            out.push(Flowable::Image(image));
        }
    }

    fn image_flowable(&self, image: &ContentImage) -> ImageFlowable {
        let source = self.resolve_image_source(image);
        let image_rules = self.rules_object("image");
        let default_width = image_rules
            .and_then(|rules| rules.get("default_natural_width"))
            .filter(|value| ruby_truthy(value))
            .map(value_to_f)
            .unwrap_or(400.0);
        let default_height = image_rules
            .and_then(|rules| rules.get("default_natural_height"))
            .filter(|value| ruby_truthy(value))
            .map(value_to_f)
            .unwrap_or(300.0);
        let max_width = image_rules
            .and_then(|rules| rules.get("max_display_width"))
            .filter(|value| ruby_truthy(value))
            .map(value_to_f)
            .unwrap_or(106.0);
        let natural_width = image
            .width
            .or_else(|| svg_dimension(&source, "width"))
            .unwrap_or(default_width);
        let natural_height = image
            .height
            .or_else(|| svg_dimension(&source, "height"))
            .unwrap_or(default_height);
        let display_width = image.width.unwrap_or(natural_width).min(max_width);
        let mut flowable = ImageFlowable::new(source, natural_width, natural_height)
            .with_display_width(display_width);
        if let Some(alt) = &image.alt {
            flowable = flowable.with_alt(alt.clone());
        }
        let definition = self.resolve(&image.style_id);
        let mut style = TextStyle::from(&definition);
        if let Some(align) = self
            .dig_truthy(&["figure", "image_align"])
            .and_then(|value| Alignment::from_name(&ruby_to_s(value)))
        {
            style.align = align;
        }
        flowable.with_style(style)
    }

    fn resolve_image_source(&self, image: &ContentImage) -> String {
        if image.src.starts_with(INLINE_SVG_PREFIX) {
            write_inline_svg(&image.src)
        } else {
            self.builder.asset_resolver.resolve(&image.src)
        }
    }

    // ---- lists ----

    fn list_flowable(&self, list: &ContentList, container: Option<&str>) -> ListFlowable {
        // FO spacing for top-level bullet/ordered lists: list-block
        // margin-top 8pt + space-after 6pt, with li paragraphs carrying a
        // 6pt bottom margin when another item follows and the 8pt base
        // paragraph margin on the last item.
        let apply_spacing =
            container.is_none() && matches!(list.kind.as_str(), "bullet" | "ordered");
        let margin_between = if apply_spacing {
            self.dig_truthy(&["list", "item_paragraph_margin_between"])
                .map(value_to_f)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let margin_last = if apply_spacing {
            self.dig_truthy(&["list", "item_paragraph_margin_last"])
                .map(value_to_f)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let item_count = list.items.len();
        let items: Vec<ListItem> = list
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let marker = item
                    .marker
                    .clone()
                    .unwrap_or_else(|| self.default_marker(list, index, container));
                let paragraph_margin = if index + 1 == item_count {
                    margin_last
                } else {
                    margin_between
                };
                let body: Vec<Flowable> = item
                    .content
                    .iter()
                    .flat_map(|node| self.flowable_for_list_content(node, paragraph_margin))
                    .collect();
                ListItem::new(ListMarker::Text(marker), body)
            })
            .collect();
        let kind = match list.kind.as_str() {
            "ordered" => ListKind::Ordered,
            "bullet" => ListKind::Bullet,
            _ => ListKind::Other,
        };
        let geometry = self.list_geometry(&list.kind, container);
        let mut style = self.resolve_text_style(&list.style_id);
        if apply_spacing {
            style.margin_top = self
                .dig_truthy(&["list", "space_before"])
                .map(value_to_f)
                .unwrap_or(0.0);
            style.margin_bottom = self
                .dig_truthy(&["list", "space_after"])
                .map(value_to_f)
                .unwrap_or(0.0);
        } else {
            style.margin_top = 0.0;
            style.margin_bottom = 0.0;
        }
        ListFlowable::new(items)
            .with_kind(kind)
            .with_style(style)
            .with_marker_indent(geometry.marker_indent)
            .with_marker_width(geometry.marker_width)
            .with_body_indent(geometry.body_indent)
            .with_item_spacing(geometry.item_spacing)
            .with_marker_scale(geometry.marker_scale)
    }

    fn flowable_for_list_content(
        &self,
        content: &Node,
        paragraph_margin_bottom: f64,
    ) -> Vec<Flowable> {
        match content {
            Node::Paragraph(paragraph) => {
                let mut flowable = self.paragraph_flowable(paragraph, false);
                flowable.style.margin_bottom = paragraph_margin_bottom;
                vec![Flowable::Text(flowable)]
            }
            Node::List(list) => vec![Flowable::List(self.list_flowable(list, None))],
            _ => Vec::new(),
        }
    }

    fn list_geometry(&self, kind: &str, container: Option<&str>) -> ListGeometry {
        let mut merged: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(list) = self.dig_object(&["list"]) {
            for (key, value) in list {
                if !value.is_object() {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        if let Some(geometry) = self.dig_object(&["list", "geometry"]) {
            for (key, value) in geometry {
                merged.insert(key.clone(), value.clone());
            }
            if let Some(kind_map) = geometry.get(kind).and_then(Value::as_object) {
                for (key, value) in kind_map {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        if container == Some("note") {
            if let Some(note_list) = self.dig_object(&["note", "list"]) {
                for (key, value) in note_list {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        let fetch = |key: &str, default: f64| -> f64 {
            match merged.get(key) {
                Some(value) => value_to_f(value),
                None => default,
            }
        };
        ListGeometry {
            marker_indent: fetch("marker_indent", 0.0),
            marker_width: fetch("marker_width", 18.0),
            body_indent: fetch("body_indent", 6.0),
            item_spacing: fetch("item_spacing", 0.0),
            marker_scale: fetch("marker_scale", 0.6),
        }
    }

    fn default_marker(&self, list: &ContentList, index: usize, container: Option<&str>) -> String {
        if list.ordered() {
            let format = self
                .dig_object(&["list", "defaults"])
                .and_then(|defaults| defaults.get("ordered_marker"))
                .filter(|value| ruby_truthy(value))
                .map(ruby_to_s)
                .unwrap_or_else(|| "%d.".to_string());
            return format.replacen("%d", &(index + 1).to_string(), 1);
        }
        if container == Some("note") {
            if let Some(marker) = self
                .dig_object(&["note", "list"])
                .and_then(|nested| nested.get("bullet_marker"))
                .filter(|value| ruby_truthy(value))
            {
                return ruby_to_s(marker);
            }
        }
        self.dig_object(&["list", "defaults"])
            .and_then(|defaults| defaults.get("bullet_marker"))
            .filter(|value| ruby_truthy(value))
            .map(ruby_to_s)
            .unwrap_or_else(|| "\u{25A0} ".to_string())
    }

    // ---- bibliography ----

    fn bibliography_item_flowable(&self, item: &BibliographyItem, out: &mut Vec<Flowable>) {
        let tag = item.tag.as_deref().unwrap_or("");
        let body_paragraph = bibliography_body_paragraph(item);
        if tag.is_empty() {
            out.push(Flowable::Text(
                self.paragraph_flowable(&body_paragraph, false),
            ));
            return;
        }
        let body = self.paragraph_flowable(&body_paragraph, false);
        let marker_width = map_f64(self.rules_object("bibliography"), "marker_width", 24.0);
        let note = NoteFlowable::new(
            tag.to_string(),
            vec![Flowable::Text(body)],
            self.resolve_text_style(&item.style_id),
        )
        .with_label_style(self.resolve_text_style("bibitem_marker"))
        .with_marker_width(marker_width);
        out.push(Flowable::Note(note));
    }

    // ---- tables ----

    fn table_flowable(&self, table: &ContentTable) -> TableFlowable {
        let mut layout_table = content_table_to_layout(table);
        if let Some(weights) = self.table_column_weights(table) {
            layout_table = layout_table.with_column_weights(weights);
        }
        let mut flowable =
            TableFlowable::new(layout_table).with_style(self.resolve_text_style(&table.style_id));
        if let Some(runs) = self.caption_runs_for(table) {
            flowable = flowable.with_caption_runs(runs);
        }
        let caption_definition = self.resolve("figure_caption");
        flowable = flowable.with_caption_style(TextStyle::from(&caption_definition));
        let geometry = self.table_geometry();
        flowable = flowable
            .with_min_row_height(geometry.min_row_height)
            .with_cell_padding(geometry.cell_padding);
        if let Some(cell_padding_top) = geometry.cell_padding_top {
            flowable = flowable.with_cell_padding_top(cell_padding_top);
        }
        if let Some(footnote_font_size) = geometry.footnote_font_size {
            flowable = flowable.with_footnote_font_size(footnote_font_size);
        }
        flowable
    }

    fn table_column_weights(&self, table: &ContentTable) -> Option<Vec<f64>> {
        let id = table.id.as_deref()?;
        let weights = self
            .dig_truthy(&["table", "column_weights_by_id", id])?
            .as_array()?;
        let parsed: Vec<f64> = weights.iter().map(value_to_f).collect();
        if parsed.is_empty() {
            None
        } else {
            Some(parsed)
        }
    }

    fn caption_runs_for(&self, table: &ContentTable) -> Option<Vec<ParagraphRun>> {
        let caption = table.caption.as_ref()?;
        Some(self.paragraph_flowable(caption, false).runs)
    }

    fn table_geometry(&self) -> TableGeometry {
        let config = self.rules_object("table");
        let footnote_font_size = config
            .and_then(|rules| rules.get("footnote_font_size"))
            .filter(|value| !value.is_null())
            .map(value_to_f);
        TableGeometry {
            min_row_height: map_f64(config, "min_row_height", 0.0),
            cell_padding: map_f64(config, "cell_padding", 2.0),
            cell_padding_top: config
                .and_then(|rules| rules.get("cell_padding_top"))
                .filter(|value| !value.is_null())
                .map(value_to_f),
            footnote_font_size,
        }
    }
}

// ---- free helpers ----

fn bibliography_section(section: &Section) -> bool {
    section
        .children
        .iter()
        .any(|child| matches!(child, Node::BibliographyItem(_)))
}

fn keeps_with_previous(child: &Node) -> bool {
    matches!(child, Node::Table(_) | Node::List(_))
}

fn prefix_number(number: &str, children: &[Node]) -> Vec<Node> {
    if children.is_empty() || !matches!(children[0], Node::Paragraph(_)) {
        return children.to_vec();
    }
    let mut updated = children.to_vec();
    if let Node::Paragraph(first) = &children[0] {
        let mut runs = Vec::with_capacity(first.inline_runs.len() + 1);
        runs.push(content_model::InlineRun::styled(
            format!("{number} "),
            "caption_label",
        ));
        runs.extend(first.inline_runs.iter().cloned());
        let mut paragraph = Paragraph::new(runs).with_style_id(first.style_id.clone());
        paragraph.id = first.id.clone();
        paragraph.footnote_refs = first.footnote_refs.clone();
        updated[0] = Node::Paragraph(paragraph);
    }
    updated
}

fn bibliography_body_paragraph(item: &BibliographyItem) -> Paragraph {
    let mut runs = Vec::new();
    if let Some(formattedref) = &item.formattedref {
        runs.extend(formattedref.inline_runs.iter().map(|run| {
            content_model::InlineRun::new(run.text.clone()).with_style_id(run.style_id.clone())
        }));
    }
    let mut paragraph = Paragraph::new(runs).with_style_id(item.style_id.clone());
    if let Some(id) = &item.id {
        paragraph = paragraph.with_id(id.clone());
    }
    paragraph
}

fn content_footnote_body(footnote: &content_model::Footnote) -> Vec<String> {
    footnote
        .body
        .iter()
        .filter_map(|node| match node {
            Node::Paragraph(paragraph) => Some(paragraph.text()),
            _ => None,
        })
        .collect()
}

fn term_node_inline_runs(node: &Node) -> Vec<content_model::InlineRun> {
    match node {
        Node::Paragraph(paragraph) => paragraph.inline_runs.clone(),
        Node::Text(text) => vec![content_model::InlineRun::new(text.clone())],
        _ => Vec::new(),
    }
}

fn node_style_id<'a>(node: &'a Node, default: &'a str) -> &'a str {
    match node {
        Node::Paragraph(paragraph) => paragraph.style_id.as_str(),
        _ => default,
    }
}

fn with_block_gap(mut image: ImageFlowable, gap: f64) -> ImageFlowable {
    if gap == 0.0 {
        return image;
    }
    image.style.margin_top += gap;
    image
}

fn paragraph_run_with_definition(text: &str, definition: &Definition) -> ParagraphRun {
    ParagraphRun {
        text: text.to_string(),
        no_break: false,
        is_leader: false,
        font: Some(definition.font_name.clone()),
        font_fallbacks: definition.font_fallbacks.clone(),
        font_size: definition.font_size,
        font_size_scale: 1.0,
        character_spacing: definition.character_spacing,
        word_spacing: definition.word_spacing,
        fill_color: definition.fill_color_string(),
        underline: definition.underline,
        overline: definition.overline,
        emphasis_dot: definition.emphasis_dot,
        wavy: definition.wavy,
        side_line: definition.side_line.clone(),
        baseline_shift: None,
        href: None,
        direction: None,
        vertical_orientation: None,
        tate_chu_yoko: false,
        font_kerning: definition.font_kerning,
        hyphenate: definition.hyphenate,
        hyphenation_lang: definition.hyphenation_lang.clone(),
        hyphenator: None,
    }
}

fn content_table_to_layout(table: &ContentTable) -> table::Table {
    let header = table.header.iter().map(content_row_to_layout).collect();
    let body = table.body.iter().map(content_row_to_layout).collect();
    let mut layout = table::Table::new(header, body);
    if let Some(widths) = &table.column_widths {
        layout = layout.with_column_widths(widths.clone());
    }
    layout = layout.with_style_id(table.style_id.clone());
    if let Some(id) = &table.id {
        layout = layout.with_id(id.clone());
    }
    if let Some(caption) = &table.caption {
        layout = layout.with_caption(caption.text());
    }
    let footnotes: Vec<TableFootnote> = table
        .footnotes
        .iter()
        .map(content_footnote_to_table_footnote)
        .collect();
    layout.with_footnotes(footnotes)
}

fn content_row_to_layout(row: &content_model::TableRow) -> table::TableRow {
    table::TableRow::new(row.cells.iter().map(content_cell_to_layout))
        .with_min_height(row.min_height)
}

fn content_cell_to_layout(cell: &content_model::TableCell) -> table::TableCell {
    let paragraphs: Vec<String> = cell
        .content
        .iter()
        .filter_map(|node| match node {
            Node::Paragraph(paragraph) => Some(paragraph.text()),
            _ => None,
        })
        .collect();
    let mut layout = table::TableCell::new(paragraphs)
        .with_colspan(usize::try_from(cell.colspan).unwrap_or(usize::MAX))
        .with_rowspan(usize::try_from(cell.rowspan).unwrap_or(usize::MAX))
        .with_style_id(cell.style_id.clone());
    if let Some(align) = &cell.align {
        if let Some(align) = Alignment::from_name(align) {
            layout = layout.with_align(align);
        }
    }
    if let Some(valign) = &cell.valign {
        if let Some(valign) = parse_vertical_align(valign) {
            layout = layout.with_valign(valign);
        }
    }
    layout
}

fn parse_vertical_align(name: &str) -> Option<VerticalAlign> {
    match name {
        "top" => Some(VerticalAlign::Top),
        "middle" => Some(VerticalAlign::Middle),
        "bottom" => Some(VerticalAlign::Bottom),
        _ => None,
    }
}

fn content_footnote_to_table_footnote(footnote: &content_model::Footnote) -> TableFootnote {
    TableFootnote::new(footnote.marker.clone(), content_footnote_body(footnote))
}

fn trailing_part_number(docidentifier: &str) -> Option<&str> {
    let (_, tail) = docidentifier.rsplit_once('-')?;
    if !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()) {
        Some(tail)
    } else {
        None
    }
}

fn interpolate_template(template: &str, document: &Document) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find('}') {
            Some(close) if close > 0 && after[close..].starts_with("}}") => {
                let key = after[..close].trim();
                out.push_str(&metadata_lookup(document, key));
                rest = &after[close + 2..];
            }
            _ => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn metadata_lookup(document: &Document, key: &str) -> String {
    if let Some(value) = document
        .metadata
        .get(key)
        .filter(|value| ruby_truthy(value))
    {
        return ruby_to_s(value);
    }
    if let Some(value) = document
        .cover
        .as_ref()
        .and_then(|cover| cover.get(key))
        .filter(|value| ruby_truthy(value))
    {
        return ruby_to_s(value);
    }
    String::new()
}

fn write_inline_svg(prefixed: &str) -> String {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let svg_xml = prefixed.strip_prefix(INLINE_SVG_PREFIX).unwrap_or(prefixed);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!("arrolio-svg-{}-{id}", std::process::id()));
    if std::fs::create_dir_all(&directory).is_ok() {
        let path = directory.join("figure.svg");
        if std::fs::write(&path, svg_xml).is_ok() {
            return path.to_string_lossy().into_owned();
        }
    }
    prefixed.to_string()
}

fn svg_dimension(source: &str, name: &str) -> Option<f64> {
    let path = Path::new(source);
    if !path.exists() || !source.to_ascii_lowercase().ends_with(".svg") {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let pattern = format!("{name}=");
    let mut offset = 0usize;
    while offset < text.len() {
        let found = text[offset..].find(&pattern)?;
        let value_start = offset + found + pattern.len();
        let rest = &text[value_start..];
        let mut chars = rest.chars();
        if matches!(chars.next(), Some('"' | '\'')) {
            let digits: String = chars
                .take_while(|character| character.is_ascii_digit() || *character == '.')
                .collect();
            if !digits.is_empty() {
                return Some(crate::style::ruby_to_f(&digits) * SVG_PX_TO_PT);
            }
        }
        offset = value_start;
    }
    None
}

fn ruby_to_s(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn ruby_truthy(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

fn value_to_f(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::String(text) => crate::style::ruby_to_f(text),
        _ => 0.0,
    }
}

fn value_to_u32(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|v| u32::try_from(v).ok()),
        Value::String(text) => u32::try_from(crate::style::ruby_to_i(text)).ok(),
        _ => None,
    }
}

fn map_f64(map: Option<&Map<String, Value>>, key: &str, default: f64) -> f64 {
    match map.and_then(|map| map.get(key)) {
        Some(value) => value_to_f(value),
        None => default,
    }
}
