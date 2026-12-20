//! CHAM JSON → [`crate::content::Content`] adapter (design 13 pass 1, arrolio-rs #29).
//!
//! The adapter consumes the parsed output of cham-js — a serialized
//! `ChamDocument` or `ChamProject` (`packages/cham/src/types/core.ts` and
//! `types/output.ts`) — and projects it into the Arrolio Content model.
//!
//! # Input shape
//!
//! Two top-level shapes are accepted.
//!
//! **A single parsed document** (serialized cham-js `ChamDocument`,
//! `ChamParser.parse` / `parsePiece` output), detected by a top-level
//! `"meta"` object:
//!
//! ```json
//! {
//!   "meta": {
//!     "type": "primary",
//!     "id": 1,
//!     "title": "垓下歌",
//!     "contributors": [{ "ref": "A001", "role": "author" }],
//!     "date": { "dynasty": "秦末", "circa": true },
//!     "genre": "poetry",
//!     "hierarchy": [{ "level": "篇", "index": 1, "label": "垓下歌" }],
//!     "source": { "textRef": "shiji", "relation": "excerpt" }
//!   },
//!   "textBlocks": [
//!     { "sectionIndex": 0, "blockIndexInSection": 0, "text": "力拔山兮氣蓋世",
//!       "display": "力拔山兮氣蓋世", "source": "力拔山兮氣蓋世" }
//!   ],
//!   "markers": {
//!     "1": { "id": 1, "blockIndex": 1, "offset": 4, "length": 1, "text": "騅" }
//!   },
//!   "textSections": [
//!     { "level": "篇", "label": "垓下歌", "index": 1, "startBlock": 0, "endBlock": 4 }
//!   ],
//!   "sections": [
//!     {
//!       "name": "注釋",
//!       "meta": { "contributor": "C040", "role": "annotator", "dynasty": "唐",
//!                 "era": "開元", "era_year": 15, "iso": 727, "nature": "gu" },
//!       "entries": [
//!         { "target": { "type": "marker", "markerId": 1 }, "kind": "meaning",
//!           "params": {}, "headword": "騅", "value": "項羽的馬名" }
//!       ]
//!     }
//!   ],
//!   "parts": [
//!     { "meta": { "type": "part", "part": 1, "group": "論仁", "title": "論仁一",
//!                 "source": { "textRef": "lunyu", "relation": "excerpt" } },
//!       "textBlocks": [], "markers": {}, "sections": [] }
//!   ]
//! }
//! ```
//!
//! **A project bundle** (serialized cham-js `ChamProject`), detected by a
//! top-level `"primary"` object, with optional `"secondary"` layer documents
//! (each carrying `meta.type = "secondary"`, `base`, and file-level layer
//! metadata), plus optional `"hierarchy"`, `"lang"` and `"direction"`
//! extensions:
//!
//! ```json
//! {
//!   "primary": { "meta": { "...": "..." }, "textBlocks": [], "sections": [] },
//!   "secondary": [
//!     { "meta": { "type": "secondary", "base": "text.cham.md",
//!                 "contributor": "A010", "role": "annotator",
//!                 "dynasty": "三國（魏）", "nature": "commentary",
//!                 "label": "王弼註" },
//!       "textBlocks": [], "markers": {}, "sections": [] }
//!   ],
//!   "hierarchy": ["卷", "篇"],
//!   "lang": "zh-Hant"
//! }
//! ```
//!
//! Notes on the accepted fields (matching cham-js `types.d.ts`):
//!
//! * `markers` is the serialized marker table: either an object keyed by
//!   marker id or an array of marker objects.
//! * `meta.hierarchy` carries the piece's positions in the book hierarchy
//!   (`{level, index, label?, parent?}`); the optional project-level
//!   `hierarchy` is the ordered [`HierarchySchema`] level list (book.yaml
//!   `hierarchy`). Unknown levels are appended to the effective schema so
//!   they are preserved.
//! * `sections[*]` are annotation sections; each becomes an
//!   [`AnnotationLayer`] (per design 01: "a `##` annotation section").
//!   A section may carry an extension `"id"`; otherwise a deterministic id is
//!   generated (`layer-N`), or for secondary documents the layer metadata's
//!   `id` (with a section suffix when there are several).
//! * `target` is either the cham-js `AnnotationTarget` tagged object
//!   (`marker`, `verse`, `verse-all`, `text`, `title`, `full`) or a CHAM
//!   target string covering all 8 syntaxes (`{N}`, `@title`, `@full`,
//!   `@verse:N:C-E`, `@position:N:C-E`, `@v:N`, `@[text]`, `@N[text]`).
//! * `textBlocks[*].text` is the marker-stripped merged block text produced
//!   by cham-js: offsets are zero-based **character** offsets into that
//!   string (continuation line breaks removed, punctuation counted). Marker
//!   targets resolve through the marker table to `CharRange { node, start,
//!   end, marker_id }`; a marker that does not resolve falls back to
//!   `Target::Marker` with an `ARO-CONTENT-001` diagnostic.
//!
//! # Mapping
//!
//! * `meta` → [`Meta`] (`id` is sanitized to the schema id grammar; `date`,
//!   `source` and `hierarchy` positions ride in `meta.extra`).
//! * `textBlocks` → `VerseLine` blocks grouped into `Stanza`s by
//!   `sectionIndex` for `genre: poetry`, or `TextBlock` blocks otherwise.
//!   An optional per-block `spans` extension (`{ role, start, end }` with
//!   character offsets into `text`, non-overlapping) becomes
//!   `Inline::Span { role }` — the style role used for 專名號 / 書名號
//!   side-lines and 著重號 emphasis dots.
//! * `textSections` → nested [`Section`] blocks (`level_name`, `index`,
//!   `label`); `meta.hierarchy` positions wrap the body in Sections
//!   outermost → innermost.
//! * `parts` → [`Part`] blocks ordered by part number, each holding its own
//!   text blocks and annotations; part marker namespaces are independent.
//! * `sections[*].entries` → [`Annotation`] (`kind` kept verbatim from the
//!   open registry, `display_order` from [`AnnotationKindRegistry`], `order`
//!   within the section, `headword`/`value`/`params`, `layer`,
//!   `contributor`); `skqs-variant` `image` params become `Payload::Image`.
//! * Contributor and layer metadata are also recorded in
//!   `resources.registry` (`contributors`, `layers`), preserving raw CHAM
//!   role/nature/era values (e.g. classical natures such as `gu`).
//!
//! Unknown annotation kinds pass through unchanged (display order 99).
//! Malformed input (missing required fields, invalid genre, unsupported
//! target, bad field types) returns a typed [`ModelError`]. Unresolved
//! marker ranges are reported through `Content.diagnostics`.
//!
//! Lexicon precedence resolution (global lexicon default reading → inline →
//! subordinate) is available through [`convert_with_lexicon`] /
//! [`resolve_lexicon`]: the first reading per `type` in a `lexicon.yaml` map
//! becomes a `lexicon`-layer annotation, and explicit inline annotations of the
//! same kind at an overlapping range take precedence.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::cham::{parse_annotations, parse_target};
use crate::common::{Direction, HierarchyLevel, HierarchySchema, ImageRef};
use crate::content::{
    inlines_plain_text, Annotation, AnnotationLayer, AnnotationNature, AnnotationRole, Block,
    Content, Contributor, Genre, Headword, Inline, Meta, NodeRefTarget, Part, Payload, Resources,
    Section, Span, Stanza, Target, TextBlock, TextInline, ValueOrInlines, VerseLine,
};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::envelope::{content_schema, schema_version};
use crate::error::{ModelError, Result};
use crate::registry::AnnotationKindRegistry;

/// Converts a parsed CHAM JSON document (or project bundle) into a
/// [`Content`], using the built-in [`AnnotationKindRegistry`].
pub fn convert(value: &Value) -> Result<Content> {
    convert_with_registry(value, AnnotationKindRegistry::builtin())
}

/// Converts a parsed CHAM JSON document using a custom annotation kind
/// registry (for extended kind sets and display order).
pub fn convert_with_registry(value: &Value, registry: &AnnotationKindRegistry) -> Result<Content> {
    let piece = parse_piece(value)?;
    Converter::new(registry).convert(piece)
}

/// Parses CHAM JSON text and converts it to [`Content`].
pub fn from_str(json: &str) -> Result<Content> {
    let value: Value = serde_json::from_str(json)?;
    convert(&value)
}

/// Parses CHAM JSON bytes and converts them to [`Content`].
pub fn from_slice(bytes: &[u8]) -> Result<Content> {
    let value: Value = serde_json::from_slice(bytes)?;
    convert(&value)
}

/// Converts a parsed CHAM document and resolves default readings from a
/// global lexicon YAML (the CHAM `data/lexicon.yaml` registry).
pub fn convert_with_lexicon(value: &Value, lexicon_yaml: &str) -> Result<Content> {
    convert_with_registry_and_lexicon(value, AnnotationKindRegistry::builtin(), lexicon_yaml)
}

/// Converts a parsed CHAM document with a custom annotation kind registry and
/// resolves default readings from a global lexicon YAML.
pub fn convert_with_registry_and_lexicon(
    value: &Value,
    registry: &AnnotationKindRegistry,
    lexicon_yaml: &str,
) -> Result<Content> {
    let mut content = convert_with_registry(value, registry)?;
    resolve_lexicon_with_registry(&mut content, lexicon_yaml, registry)?;
    Ok(content)
}

/// Adds lexicon-derived pronunciation annotations to an existing [`Content`]
/// using the built-in annotation kind registry.
pub fn resolve_lexicon(content: &mut Content, lexicon_yaml: &str) -> Result<()> {
    resolve_lexicon_with_registry(content, lexicon_yaml, AnnotationKindRegistry::builtin())
}

/// Resolves global-lexicon defaults into [`Content`] annotations.
///
/// * The first reading for each `type` is the default reading for a lexicon
///   key; additional readings of the same type are ignored.
/// * Lexicon defaults are scanned over every text block in the body and carry
///   the layer id `lexicon`, distinguishing them from explicit annotations.
/// * Explicit annotations of the same kind at an overlapping target range take
///   precedence (inline overrides lexicon); different kinds coexist.
/// * Malformed lexicon entries produce typed `ARO-CONTENT-001` diagnostics.
pub fn resolve_lexicon_with_registry(
    content: &mut Content,
    lexicon_yaml: &str,
    registry: &AnnotationKindRegistry,
) -> Result<()> {
    let mut diagnostics = Vec::new();
    let lexicon = parse_lexicon(lexicon_yaml, &mut diagnostics)?;
    if lexicon.is_empty() {
        append_content_diagnostics(content, diagnostics);
        return Ok(());
    }
    let mut blocks = Vec::new();
    collect_lexicon_blocks(&content.body, &mut blocks);
    let existing = content.annotations.clone().unwrap_or_default();
    let mut next_id = existing
        .iter()
        .filter_map(|annotation| annotation.id.strip_prefix("ann-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let mut next_order = existing
        .iter()
        .filter_map(|annotation| annotation.order)
        .max()
        .unwrap_or(0)
        + 1;
    let mut generated = Vec::new();
    for (word, defaults) in &lexicon {
        let key_chars: Vec<char> = word.chars().collect();
        if key_chars.is_empty() {
            continue;
        }
        for (block_id, text) in &blocks {
            let text_chars: Vec<char> = text.chars().collect();
            if text_chars.len() < key_chars.len() {
                continue;
            }
            for start in 0..=(text_chars.len() - key_chars.len()) {
                if text_chars[start..start + key_chars.len()] != key_chars[..] {
                    continue;
                }
                let end = start + key_chars.len();
                for default in defaults {
                    let (start, end) = (start as u32, end as u32);
                    if explicit_overlaps(&existing, &default.kind, block_id, start, end) {
                        continue;
                    }
                    generated.push(Annotation {
                        id: format!("ann-{next_id}"),
                        target: Target::CharRange {
                            node: block_id.clone(),
                            start,
                            end,
                            marker_id: None,
                        },
                        kind: default.kind.clone(),
                        params: default.params.clone(),
                        headword: default.headword.clone(),
                        payload: default.payload.clone(),
                        value: default.value.clone(),
                        layer: Some(LEXICON_LAYER_ID.to_string()),
                        order: Some(next_order),
                        display_order: Some(i64::from(registry.display_order(&default.kind))),
                        contributor: None,
                    });
                    next_id += 1;
                    next_order += 1;
                }
            }
        }
    }
    if generated.is_empty() {
        append_content_diagnostics(content, diagnostics);
        return Ok(());
    }
    let mut annotations = existing;
    annotations.extend(generated);
    content.annotations = Some(annotations);
    let mut layers = content.annotation_layers.take().unwrap_or_default();
    if !layers.iter().any(|layer| layer.id == LEXICON_LAYER_ID) {
        layers.push(AnnotationLayer {
            id: LEXICON_LAYER_ID.to_string(),
            title: "Global lexicon".to_string(),
            contributor: None,
            role: None,
            dynasty: None,
            era: None,
            era_year: None,
            iso: None,
            nature: None,
        });
    }
    content.annotation_layers = Some(layers);
    append_content_diagnostics(content, diagnostics);
    Ok(())
}

const LEXICON_LAYER_ID: &str = "lexicon";

#[derive(Clone)]
struct LexiconDefault {
    kind: String,
    params: Option<BTreeMap<String, String>>,
    headword: Option<Headword>,
    payload: Option<Payload>,
    value: Option<ValueOrInlines>,
}

fn parse_lexicon(
    lexicon_yaml: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<BTreeMap<String, Vec<LexiconDefault>>> {
    let value = crate::style::parse_yaml(lexicon_yaml)?;
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let Some(root) = value.as_object() else {
        return Err(ModelError::Validation(
            "lexicon YAML must be a mapping of words to annotation entries".to_string(),
        ));
    };
    let mut lexicon = BTreeMap::new();
    for (word, kinds) in root {
        let Some(kinds) = kinds.as_object() else {
            return Err(ModelError::Validation(format!(
                "lexicon entry {word:?} must be a mapping of kinds"
            )));
        };
        let mut defaults = Vec::new();
        for (kind, entries) in kinds {
            let entries = entries.as_array().ok_or_else(|| {
                ModelError::Validation(format!("lexicon entry {word:?}.{kind:?} must be a list"))
            })?;
            let mut seen_types = BTreeSet::new();
            for (index, entry) in entries.iter().enumerate() {
                let Some(entry_text) = entry.as_str() else {
                    push_lexicon_diagnostic(
                        diagnostics,
                        &format!("lexicon entry {word}.{kind}[{index}] must be a string"),
                        Some(format!("lexicon.{word}.{kind}[{index}]")),
                    );
                    continue;
                };
                let line = format!("{{1}} {kind} {entry_text}");
                let parsed = parse_annotations(&line);
                if parsed.annotations.is_empty() {
                    let message = parsed
                        .diagnostics
                        .first()
                        .map(|d| d.message.clone())
                        .unwrap_or_else(|| "could not parse lexicon entry".to_string());
                    push_lexicon_diagnostic(
                        diagnostics,
                        &format!("lexicon entry {word}.{kind}[{index}]: {message}"),
                        Some(format!("lexicon.{word}.{kind}[{index}]")),
                    );
                    continue;
                }
                let annotation = &parsed.annotations[0];
                let reading_type = annotation
                    .params
                    .as_ref()
                    .and_then(|params| params.get("type"))
                    .cloned()
                    .unwrap_or_else(|| kind.clone());
                if !seen_types.insert(reading_type) {
                    continue;
                }
                defaults.push(LexiconDefault {
                    kind: annotation.kind.clone(),
                    params: annotation.params.clone(),
                    headword: annotation.headword.clone(),
                    payload: annotation.payload.clone(),
                    value: annotation.value.clone(),
                });
            }
        }
        if !defaults.is_empty() {
            lexicon.insert(word.clone(), defaults);
        }
    }
    Ok(lexicon)
}

fn push_lexicon_diagnostic(diagnostics: &mut Vec<Diagnostic>, message: &str, path: Option<String>) {
    if let Ok(diagnostic) = Diagnostic::new("ARO-CONTENT-001", Severity::Warning, message) {
        let source = DiagnosticSource::Structured(DiagnosticSourceObject {
            stage: Some(DiagnosticStage::Content),
            path,
            ..DiagnosticSourceObject::default()
        });
        diagnostics.push(diagnostic.with_source(source));
    }
}

fn append_content_diagnostics(content: &mut Content, diagnostics: Vec<Diagnostic>) {
    if diagnostics.is_empty() {
        return;
    }
    match &mut content.diagnostics {
        Some(existing) => existing.extend(diagnostics),
        None => content.diagnostics = Some(diagnostics),
    }
}

fn explicit_overlaps(
    annotations: &[Annotation],
    kind: &str,
    node: &str,
    start: u32,
    end: u32,
) -> bool {
    annotations.iter().any(|annotation| {
        annotation.kind == kind
            && match &annotation.target {
                Target::CharRange {
                    node: target_node,
                    start: target_start,
                    end: target_end,
                    ..
                } => target_node == node && *target_start < end && start < *target_end,
                _ => false,
            }
    })
}

fn collect_lexicon_blocks(blocks: &[Block], out: &mut Vec<(String, String)>) {
    for block in blocks {
        match block {
            Block::Section(section) => collect_lexicon_blocks(&section.blocks, out),
            Block::Para(paragraph) => {
                out.push((paragraph.id.clone(), inlines_plain_text(&paragraph.inlines)));
            }
            Block::List(list) => {
                for item in &list.items {
                    if let Some(blocks) = &item.blocks {
                        collect_lexicon_blocks(blocks, out);
                    }
                    if let Some(inlines) = &item.inlines {
                        out.push((item.id.clone(), inlines_plain_text(inlines)));
                    }
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(blocks) = &cell.blocks {
                            collect_lexicon_blocks(blocks, out);
                        }
                        if let Some(inlines) = &cell.inlines {
                            out.push((cell.id.clone(), inlines_plain_text(inlines)));
                        }
                    }
                }
            }
            Block::Note(note) => collect_lexicon_blocks(&note.blocks, out),
            Block::Example(example) => collect_lexicon_blocks(&example.blocks, out),
            Block::Definition(definition) => {
                out.push((definition.id.clone(), inlines_plain_text(&definition.term)));
                collect_lexicon_blocks(&definition.blocks, out);
            }
            Block::VerseLine(line) => {
                out.push((line.id.clone(), inlines_plain_text(&line.inlines)));
            }
            Block::Stanza(stanza) => collect_lexicon_blocks(&stanza.blocks, out),
            Block::TextBlock(text) => {
                out.push((text.id.clone(), inlines_plain_text(&text.inlines)));
            }
            Block::Part(part) => {
                if let Some(blocks) = &part.blocks {
                    collect_lexicon_blocks(blocks, out);
                }
            }
            Block::Figure(_) | Block::Formula(_) | Block::Construct(_) => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Input model (serialized cham-js parse output)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ProjectInput {
    primary: DocumentInput,
    #[serde(default, alias = "layers")]
    secondary: Vec<DocumentInput>,
    #[serde(default)]
    hierarchy: Option<Value>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    direction: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct DocumentInput {
    #[serde(default)]
    meta: MetaInput,
    #[serde(default, rename = "textBlocks", alias = "text_blocks")]
    text_blocks: Vec<TextBlockInput>,
    #[serde(default)]
    markers: MarkersInput,
    #[serde(default, rename = "textSections", alias = "text_sections")]
    text_sections: Vec<TextSectionInput>,
    #[serde(default)]
    sections: Vec<AnnotationSectionInput>,
    #[serde(default)]
    parts: Vec<PartInput>,
}

#[derive(Debug, Default, Deserialize)]
struct MetaInput {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<Value>,
    title: Option<String>,
    contributors: Option<Vec<ContributorInput>>,
    date: Option<Value>,
    source: Option<Value>,
    genre: Option<String>,
    hierarchy: Option<Vec<HierarchyPositionInput>>,
    lang: Option<String>,
    direction: Option<String>,
    base: Option<String>,
    contributor: Option<String>,
    role: Option<String>,
    dynasty: Option<String>,
    era: Option<String>,
    #[serde(rename = "eraCode", alias = "era_code")]
    era_code: Option<String>,
    #[serde(rename = "era_year", alias = "eraYear")]
    era_year: Option<Value>,
    iso: Option<Value>,
    nature: Option<String>,
    label: Option<String>,
    #[serde(rename = "part")]
    part: Option<i64>,
    group: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ContributorInput {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct HierarchyPositionInput {
    level: String,
    index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct TextBlockInput {
    text: String,
    #[serde(default, rename = "sectionIndex", alias = "section_index")]
    section_index: usize,
    #[serde(default, rename = "textSectionIndex", alias = "text_section_index")]
    text_section_index: Option<usize>,
    /// Arrolio inline-span extension: character ranges of `text` mapped to
    /// `Inline::Span { role }` (e.g. `proper_name` for 專名號 side-lines,
    /// `emphasis` for 著重號 dots).
    #[serde(default)]
    spans: Vec<TextBlockSpanInput>,
}

#[derive(Debug, Clone, Deserialize)]
struct TextBlockSpanInput {
    role: String,
    start: u32,
    end: u32,
}

#[derive(Debug, Deserialize)]
struct TextSectionInput {
    level: String,
    #[serde(default)]
    label: Option<String>,
    index: u32,
    #[serde(rename = "startBlock", alias = "start_block")]
    start_block: i64,
    #[serde(rename = "endBlock", alias = "end_block")]
    end_block: i64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum MarkersInput {
    Map(BTreeMap<String, MarkerInput>),
    List(Vec<MarkerInput>),
}

impl Default for MarkersInput {
    fn default() -> Self {
        MarkersInput::Map(BTreeMap::new())
    }
}

#[derive(Debug, Deserialize)]
struct MarkerInput {
    #[serde(default)]
    id: Option<u32>,
    #[serde(rename = "blockIndex", alias = "block_index")]
    block_index: u32,
    offset: u32,
    #[serde(default)]
    length: u32,
}

#[derive(Debug, Deserialize)]
struct AnnotationSectionInput {
    name: String,
    #[serde(default)]
    meta: SectionMetaInput,
    #[serde(default)]
    entries: Vec<AnnotationEntryInput>,
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SectionMetaInput {
    contributor: Option<String>,
    role: Option<String>,
    dynasty: Option<String>,
    era: Option<String>,
    #[serde(rename = "eraCode", alias = "era_code")]
    era_code: Option<String>,
    #[serde(rename = "era_year", alias = "eraYear")]
    era_year: Option<Value>,
    iso: Option<Value>,
    nature: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnnotationEntryInput {
    target: Value,
    kind: String,
    #[serde(default)]
    params: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    headword: Option<String>,
    #[serde(default)]
    value: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PartInput {
    meta: MetaInput,
    #[serde(default, rename = "textBlocks", alias = "text_blocks")]
    text_blocks: Vec<TextBlockInput>,
    #[serde(default)]
    markers: MarkersInput,
    #[serde(default, rename = "textSections", alias = "text_sections")]
    text_sections: Vec<TextSectionInput>,
    #[serde(default)]
    sections: Vec<AnnotationSectionInput>,
}

struct PieceInput {
    primary: DocumentInput,
    secondary: Vec<DocumentInput>,
    hierarchy: Option<Value>,
    lang: Option<String>,
    direction: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetaKind {
    Primary,
    Secondary,
    Part,
}

fn parse_piece(value: &Value) -> Result<PieceInput> {
    let Some(object) = value.as_object() else {
        return Err(ModelError::Validation(
            "CHAM JSON input must be an object".to_string(),
        ));
    };
    if object.contains_key("primary") {
        let project: ProjectInput = serde_json::from_value(value.clone())?;
        Ok(PieceInput {
            primary: project.primary,
            secondary: project.secondary,
            hierarchy: project.hierarchy,
            lang: project.lang,
            direction: project.direction,
        })
    } else if object.contains_key("meta") {
        let document: DocumentInput = serde_json::from_value(value.clone())?;
        Ok(PieceInput {
            primary: document,
            secondary: Vec::new(),
            hierarchy: None,
            lang: None,
            direction: None,
        })
    } else {
        Err(ModelError::Validation(
            "CHAM JSON input must be a serialized ChamDocument (with \"meta\") or ChamProject (with \"primary\")".to_string(),
        ))
    }
}

fn classify_meta(meta: &MetaInput) -> Result<MetaKind> {
    let declared = match meta.kind.as_deref() {
        None => None,
        Some(raw) => Some(match raw.trim() {
            "primary" => MetaKind::Primary,
            "secondary" => MetaKind::Secondary,
            "part" => MetaKind::Part,
            other => {
                return Err(ModelError::Validation(format!(
                    "unsupported CHAM meta type \"{other}\""
                )))
            }
        }),
    };
    let inferred = if meta.base.is_some() {
        MetaKind::Secondary
    } else if meta.part.is_some() {
        MetaKind::Part
    } else {
        MetaKind::Primary
    };
    match declared {
        Some(declared) if declared != inferred => Err(ModelError::Validation(format!(
            "CHAM meta type \"{}\" conflicts with its base/part fields",
            meta.kind.as_deref().unwrap_or_default()
        ))),
        _ => Ok(inferred),
    }
}

fn meta_id_string(value: &Value, context: &str) -> Result<String> {
    match value {
        Value::String(text) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(ModelError::Validation(format!(
            "{context} must be a string or number"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Hierarchy levels
// ---------------------------------------------------------------------------

fn empty_hierarchy_level(name: &str) -> HierarchyLevel {
    HierarchyLevel {
        name: name.to_string(),
        label: None,
        numbering: None,
        prefix: None,
        suffix: None,
        toc: None,
        page_template: None,
        style: None,
    }
}

fn parse_hierarchy_schema(value: &Value) -> Result<Vec<HierarchyLevel>> {
    match value {
        Value::Array(items) => items.iter().map(parse_hierarchy_level).collect(),
        Value::Object(map) => match map.get("levels") {
            Some(levels) => parse_hierarchy_schema(levels),
            None => Err(ModelError::Validation(
                "CHAM hierarchy object must have a \"levels\" array".to_string(),
            )),
        },
        _ => Err(ModelError::Validation(
            "CHAM hierarchy must be an array of level names or hierarchy level objects".to_string(),
        )),
    }
}

fn parse_hierarchy_level(value: &Value) -> Result<HierarchyLevel> {
    match value {
        Value::String(name) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(ModelError::Validation(
                    "CHAM hierarchy level name must not be empty".to_string(),
                ));
            }
            Ok(empty_hierarchy_level(trimmed))
        }
        Value::Object(_) => {
            let level: HierarchyLevel = serde_json::from_value(value.clone())?;
            if level.name.trim().is_empty() {
                return Err(ModelError::Validation(
                    "CHAM hierarchy level name must not be empty".to_string(),
                ));
            }
            Ok(level)
        }
        _ => Err(ModelError::Validation(
            "CHAM hierarchy level must be a string or an object with \"name\"".to_string(),
        )),
    }
}

fn ensure_level(levels: &mut Vec<HierarchyLevel>, name: &str) {
    let name = name.trim();
    if !name.is_empty() && !levels.iter().any(|level| level.name == name) {
        levels.push(empty_hierarchy_level(name));
    }
}

fn ensure_position_levels(
    levels: &mut Vec<HierarchyLevel>,
    positions: &[HierarchyPositionInput],
) -> Result<()> {
    for position in positions {
        if position.level.trim().is_empty() {
            return Err(ModelError::Validation(
                "CHAM hierarchy level name must not be empty".to_string(),
            ));
        }
        ensure_level(levels, &position.level);
    }
    Ok(())
}

fn ensure_section_levels(
    levels: &mut Vec<HierarchyLevel>,
    sections: &[TextSectionInput],
) -> Result<()> {
    for section in sections {
        if section.level.trim().is_empty() {
            return Err(ModelError::Validation(
                "CHAM text section level name must not be empty".to_string(),
            ));
        }
        ensure_level(levels, &section.level);
    }
    Ok(())
}

fn level_depth(levels: &[HierarchyLevel], name: &str) -> Option<u32> {
    levels
        .iter()
        .position(|level| level.name == name)
        .and_then(|index| u32::try_from(index + 1).ok())
}

// ---------------------------------------------------------------------------
// Converter state
// ---------------------------------------------------------------------------

struct Converter<'a> {
    registry: &'a AnnotationKindRegistry,
    diagnostics: Vec<Diagnostic>,
    annotation_layers: Vec<AnnotationLayer>,
    annotations: Vec<Annotation>,
    contributors_raw: BTreeMap<String, Value>,
    layers_raw: BTreeMap<String, Value>,
    used_layer_ids: BTreeSet<String>,
    section_counter: u32,
    stanza_counter: u32,
    layer_counter: u32,
    annotation_counter: u32,
}

impl<'a> Converter<'a> {
    fn new(registry: &'a AnnotationKindRegistry) -> Self {
        Self {
            registry,
            diagnostics: Vec::new(),
            annotation_layers: Vec::new(),
            annotations: Vec::new(),
            contributors_raw: BTreeMap::new(),
            layers_raw: BTreeMap::new(),
            used_layer_ids: BTreeSet::new(),
            section_counter: 0,
            stanza_counter: 0,
            layer_counter: 0,
            annotation_counter: 0,
        }
    }

    fn convert(mut self, piece: PieceInput) -> Result<Content> {
        let primary = &piece.primary;
        if classify_meta(&primary.meta)? != MetaKind::Primary {
            return Err(ModelError::Validation(
                "CHAM input primary document must carry primary metadata".to_string(),
            ));
        }
        for (index, document) in piece.secondary.iter().enumerate() {
            if classify_meta(&document.meta)? != MetaKind::Secondary {
                return Err(ModelError::Validation(format!(
                    "CHAM secondary document {index} must carry secondary metadata (base or type: \"secondary\")"
                )));
            }
        }
        let title = primary.meta.title.clone().ok_or_else(|| {
            ModelError::Validation(
                "CHAM primary metadata is missing required field: title".to_string(),
            )
        })?;
        let genre = primary.meta.genre.as_deref().map(parse_genre).transpose()?;
        let block_genre = genre.unwrap_or(Genre::Prose);

        let mut levels = match &piece.hierarchy {
            Some(value) => parse_hierarchy_schema(value)?,
            None => Vec::new(),
        };
        let positions: &[HierarchyPositionInput] = primary.meta.hierarchy.as_deref().unwrap_or(&[]);
        ensure_position_levels(&mut levels, positions)?;
        ensure_section_levels(&mut levels, &primary.text_sections)?;
        for part in &primary.parts {
            ensure_section_levels(&mut levels, &part.text_sections)?;
        }

        let meta = self.build_meta(&piece, &title, genre)?;

        let primary_output = self.convert_body_blocks(
            &primary.text_blocks,
            &primary.text_sections,
            "",
            block_genre,
            &levels,
        )?;
        let primary_markers = self.build_marker_table(&primary.markers, "primary")?;
        let primary_context = TargetContext {
            markers: primary_markers,
            block_ids: primary_output.node_ids.clone(),
            block_lengths: primary_output.node_lengths.clone(),
        };

        let primary_fallback = LayerFallback::default();
        self.convert_sections(&primary.sections, &primary_fallback, &primary_context, "")?;

        for (index, document) in piece.secondary.iter().enumerate() {
            let fallback = LayerFallback::from_meta(&document.meta, "secondary")?;
            let prefix = format!("secondary[{index}].");
            self.convert_sections(&document.sections, &fallback, &primary_context, &prefix)?;
        }

        let mut part_entries: Vec<(i64, &PartInput)> = Vec::new();
        for part in &primary.parts {
            let number = part.meta.part.ok_or_else(|| {
                ModelError::Validation(
                    "CHAM part metadata is missing required field: part".to_string(),
                )
            })?;
            if number < 1 {
                return Err(ModelError::Validation(format!(
                    "CHAM part number must be a positive integer, got {number}"
                )));
            }
            part_entries.push((number, part));
        }
        part_entries.sort_by_key(|(number, _)| *number);
        for pair in part_entries.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(ModelError::Validation(format!(
                    "duplicate CHAM part number {}",
                    pair[0].0
                )));
            }
        }

        let mut body = primary_output.blocks;
        for (number, part) in part_entries {
            let prefix = format!("part{number}-");
            let output = self.convert_body_blocks(
                &part.text_blocks,
                &part.text_sections,
                &prefix,
                block_genre,
                &levels,
            )?;
            let markers = self.build_marker_table(&part.markers, &format!("part[{number}]"))?;
            let context = TargetContext {
                markers,
                block_ids: output.node_ids.clone(),
                block_lengths: output.node_lengths.clone(),
            };
            let fallback = LayerFallback::default();
            self.convert_sections(
                &part.sections,
                &fallback,
                &context,
                &format!("part[{number}]."),
            )?;
            let source = match &part.meta.source {
                Some(value) if !value.is_null() => Some(source_string(value)?),
                _ => None,
            };
            body.push(Block::Part(Part {
                id: sanitize_id(&format!("part-{number}")),
                number,
                group: part.meta.group.clone(),
                title: part.meta.title.clone(),
                source,
                blocks: Some(output.blocks),
            }));
        }

        let body = self.wrap_hierarchy(body, positions, &levels);
        let hierarchy = if levels.is_empty() {
            None
        } else {
            Some(HierarchySchema { levels })
        };

        let mut registry = Map::new();
        if !self.contributors_raw.is_empty() {
            let contributors: Map<String, Value> = std::mem::take(&mut self.contributors_raw)
                .into_iter()
                .collect();
            registry.insert("contributors".to_string(), Value::Object(contributors));
        }
        if !self.layers_raw.is_empty() {
            let layers: Map<String, Value> =
                std::mem::take(&mut self.layers_raw).into_iter().collect();
            registry.insert("layers".to_string(), Value::Object(layers));
        }
        let resources = if registry.is_empty() {
            None
        } else {
            Some(Resources {
                assets: None,
                registry: Some(registry),
                extra: Map::new(),
            })
        };

        let annotations = if self.annotations.is_empty() {
            None
        } else {
            Some(self.annotations)
        };
        let annotation_layers = if self.annotation_layers.is_empty() {
            None
        } else {
            Some(self.annotation_layers)
        };
        let diagnostics = if self.diagnostics.is_empty() {
            None
        } else {
            Some(self.diagnostics)
        };

        Ok(Content {
            schema: content_schema(),
            schema_version: schema_version(),
            meta,
            body,
            annotations,
            annotation_layers,
            hierarchy,
            publication: None,
            resources,
            diagnostics,
        })
    }

    fn build_meta(
        &mut self,
        piece: &PieceInput,
        title: &str,
        genre: Option<Genre>,
    ) -> Result<Meta> {
        let primary = &piece.primary.meta;
        let id = match &primary.id {
            Some(value) => Some(sanitize_id(&meta_id_string(value, "primary meta id")?)),
            None => None,
        };
        let lang = primary.lang.clone().or_else(|| piece.lang.clone());
        let direction_raw = primary
            .direction
            .clone()
            .or_else(|| piece.direction.clone());
        let direction = match direction_raw.as_deref() {
            None => None,
            Some(raw) => Some(parse_direction(raw)?),
        };
        let contributors = match &primary.contributors {
            Some(list) if !list.is_empty() => {
                let mut contributors = Vec::with_capacity(list.len());
                for contributor in list {
                    if contributor.reference.trim().is_empty() {
                        return Err(ModelError::Validation(
                            "CHAM contributor is missing a non-empty \"ref\"".to_string(),
                        ));
                    }
                    let id = sanitize_id(&contributor.reference);
                    let mut extra = Map::new();
                    if let Some(contributor_title) = &contributor.title {
                        extra.insert(
                            "title".to_string(),
                            Value::String(contributor_title.clone()),
                        );
                    }
                    let mut raw = Map::new();
                    raw.insert(
                        "ref".to_string(),
                        Value::String(contributor.reference.clone()),
                    );
                    if let Some(role) = &contributor.role {
                        raw.insert("role".to_string(), Value::String(role.clone()));
                    }
                    if let Some(contributor_title) = &contributor.title {
                        raw.insert(
                            "title".to_string(),
                            Value::String(contributor_title.clone()),
                        );
                    }
                    self.contributors_raw
                        .entry(id.clone())
                        .or_insert_with(|| Value::Object(raw));
                    contributors.push(Contributor {
                        reference: id,
                        role: contributor.role.clone(),
                        extra,
                    });
                }
                Some(contributors)
            }
            _ => None,
        };
        let mut extra = Map::new();
        if let Some(date) = &primary.date {
            if !date.is_null() {
                extra.insert("date".to_string(), date.clone());
            }
        }
        if let Some(source) = &primary.source {
            if !source.is_null() {
                extra.insert("source".to_string(), source.clone());
            }
        }
        if let Some(positions) = &primary.hierarchy {
            if !positions.is_empty() {
                extra.insert("hierarchy".to_string(), serde_json::to_value(positions)?);
            }
        }
        Ok(Meta {
            id,
            title: Some(title.to_string()),
            lang,
            direction,
            genre,
            contributors,
            extra,
        })
    }

    // ---- body ----

    fn convert_body_blocks(
        &mut self,
        blocks: &[TextBlockInput],
        text_sections: &[TextSectionInput],
        prefix: &str,
        genre: Genre,
        levels: &[HierarchyLevel],
    ) -> Result<BodyOutput> {
        let poetry = genre == Genre::Poetry;
        let mut node_ids = Vec::with_capacity(blocks.len());
        let mut node_lengths = Vec::with_capacity(blocks.len());
        let mut leaves = Vec::with_capacity(blocks.len());
        let mut stanza_keys = Vec::with_capacity(blocks.len());
        for (index, block) in blocks.iter().enumerate() {
            let id = if poetry {
                format!("{prefix}v-{index}")
            } else {
                format!("{prefix}tb-{index}")
            };
            node_lengths.push(u32::try_from(block.text.chars().count()).unwrap_or(u32::MAX));
            let inlines = text_block_inlines(block)?;
            let leaf = if poetry {
                Block::VerseLine(VerseLine {
                    id: id.clone(),
                    inlines,
                })
            } else {
                Block::TextBlock(TextBlock {
                    id: id.clone(),
                    inlines,
                })
            };
            leaves.push(leaf);
            node_ids.push(id);
            stanza_keys.push(block.section_index);
        }
        let (mut slots, roots) = build_section_slots(text_sections, levels)?;
        let top_blocks = assign_blocks(blocks, &mut slots);
        let mut entries: Vec<Entry> = top_blocks
            .into_iter()
            .map(|index| Entry {
                position: i64::try_from(index).unwrap_or(i64::MAX),
                kind: EntryKind::Block(index),
            })
            .collect();
        for root in roots {
            entries.push(Entry {
                position: section_position(&slots[root]),
                kind: EntryKind::Section(root),
            });
        }
        let rendered = self.render_entries(entries, &slots, &leaves, &stanza_keys, poetry);
        Ok(BodyOutput {
            blocks: rendered,
            node_ids,
            node_lengths,
        })
    }

    fn render_entries(
        &mut self,
        mut entries: Vec<Entry>,
        slots: &[SectionSlot<'_>],
        leaves: &[Block],
        stanza_keys: &[usize],
        poetry: bool,
    ) -> Vec<Block> {
        sort_entries(&mut entries);
        let mut out = Vec::new();
        let mut pending: Vec<Block> = Vec::new();
        let mut pending_key: Option<usize> = None;
        for entry in entries {
            match entry.kind {
                EntryKind::Block(index) => {
                    let Some(leaf) = leaves.get(index) else {
                        continue;
                    };
                    if poetry {
                        let key = stanza_keys.get(index).copied().unwrap_or(index);
                        if pending_key.is_some_and(|current| current != key) {
                            self.flush_stanza(&mut pending, &mut out);
                        }
                        pending_key = Some(key);
                        pending.push(leaf.clone());
                    } else {
                        out.push(leaf.clone());
                    }
                }
                EntryKind::Section(slot_index) => {
                    if poetry {
                        self.flush_stanza(&mut pending, &mut out);
                        pending_key = None;
                    }
                    let section =
                        self.render_section_slot(slot_index, slots, leaves, stanza_keys, poetry);
                    out.push(section);
                }
            }
        }
        if poetry {
            self.flush_stanza(&mut pending, &mut out);
        }
        out
    }

    fn render_section_slot(
        &mut self,
        slot_index: usize,
        slots: &[SectionSlot<'_>],
        leaves: &[Block],
        stanza_keys: &[usize],
        poetry: bool,
    ) -> Block {
        let Some(slot) = slots.get(slot_index) else {
            return Block::TextBlock(TextBlock {
                id: self.next_section_id(),
                inlines: Vec::new(),
            });
        };
        let id = self.next_section_id();
        let mut entries: Vec<Entry> = slot
            .direct_blocks
            .iter()
            .map(|&index| Entry {
                position: i64::try_from(index).unwrap_or(i64::MAX),
                kind: EntryKind::Block(index),
            })
            .collect();
        for &child in &slot.children {
            if let Some(child_slot) = slots.get(child) {
                entries.push(Entry {
                    position: section_position(child_slot),
                    kind: EntryKind::Section(child),
                });
            }
        }
        let blocks = self.render_entries(entries, slots, leaves, stanza_keys, poetry);
        Block::Section(Section {
            id,
            level: slot.depth,
            level_name: Some(slot.input.level.trim().to_string()),
            index: Some(slot.input.index),
            label: slot.input.label.clone(),
            title: title_inlines(&slot.input.label),
            blocks,
        })
    }

    fn flush_stanza(&mut self, pending: &mut Vec<Block>, out: &mut Vec<Block>) {
        if pending.is_empty() {
            return;
        }
        let blocks = std::mem::take(pending);
        let id = self.next_stanza_id();
        out.push(Block::Stanza(Stanza { id, blocks }));
    }

    fn wrap_hierarchy(
        &mut self,
        blocks: Vec<Block>,
        positions: &[HierarchyPositionInput],
        levels: &[HierarchyLevel],
    ) -> Vec<Block> {
        if positions.is_empty() {
            return blocks;
        }
        let mut ordered: Vec<(u32, usize, &HierarchyPositionInput)> = positions
            .iter()
            .enumerate()
            .map(|(index, position)| {
                (
                    level_depth(levels, position.level.trim()).unwrap_or(1),
                    index,
                    position,
                )
            })
            .collect();
        ordered.sort_by_key(|(depth, index, _)| (*depth, *index));
        let ids: Vec<String> = ordered.iter().map(|_| self.next_section_id()).collect();
        let mut out = blocks;
        for ((depth, _, position), id) in ordered.into_iter().rev().zip(ids.into_iter().rev()) {
            out = vec![Block::Section(Section {
                id,
                level: depth,
                level_name: Some(position.level.trim().to_string()),
                index: Some(position.index),
                label: position.label.clone(),
                title: title_inlines(&position.label),
                blocks: out,
            })];
        }
        out
    }

    // ---- markers & targets ----

    fn build_marker_table(
        &mut self,
        markers: &MarkersInput,
        path: &str,
    ) -> Result<BTreeMap<u32, MarkerInfo>> {
        let mut table = BTreeMap::new();
        match markers {
            MarkersInput::Map(entries) => {
                for (key, marker) in entries {
                    let id = match marker.id {
                        Some(id) => id,
                        None => key.parse::<u32>().map_err(|_| {
                            ModelError::Validation(format!(
                                "CHAM marker key \"{key}\" in {path} is not a numeric marker id"
                            ))
                        })?,
                    };
                    table.insert(id, marker_info(marker));
                }
            }
            MarkersInput::List(entries) => {
                for marker in entries {
                    let id = marker.id.ok_or_else(|| {
                        ModelError::Validation(format!("CHAM marker in {path} is missing its id"))
                    })?;
                    if table.insert(id, marker_info(marker)).is_some() {
                        self.push_diagnostic(
                            "ARO-CONTENT-002",
                            Severity::Error,
                            format!("Duplicate annotation marker id {id} in {path}"),
                            Some(path.to_string()),
                        );
                    }
                }
            }
        }
        Ok(table)
    }

    fn resolve_marker(&mut self, marker_id: u32, context: &TargetContext, path: &str) -> Target {
        let Some(marker) = context.markers.get(&marker_id) else {
            self.push_diagnostic(
                "ARO-CONTENT-001",
                Severity::Warning,
                format!(
                    "Annotation target {{{marker_id}}} at {path} does not resolve to any content range"
                ),
                Some(path.to_string()),
            );
            return Target::Marker { marker_id };
        };
        let Some(node) = context.block_ids.get(marker.block_index) else {
            self.push_diagnostic(
                "ARO-CONTENT-001",
                Severity::Warning,
                format!(
                    "Annotation target {{{marker_id}}} at {path} references text block {} which does not exist",
                    marker.block_index
                ),
                Some(path.to_string()),
            );
            return Target::Marker { marker_id };
        };
        let end = marker.offset.saturating_add(marker.length);
        if let Some(length) = context.block_lengths.get(marker.block_index) {
            if end > *length {
                self.push_diagnostic(
                    "ARO-CONTENT-003",
                    Severity::Error,
                    format!(
                        "Annotation target {{{marker_id}}} at {path} covers offsets {}..{} outside the marker-stripped text length {length}",
                        marker.offset, end
                    ),
                    Some(path.to_string()),
                );
            }
        }
        Target::CharRange {
            node: node.clone(),
            start: marker.offset,
            end,
            marker_id: Some(marker_id),
        }
    }

    fn resolve_target(
        &mut self,
        raw: &Value,
        context: &TargetContext,
        path: &str,
    ) -> Result<Target> {
        let parsed = match raw {
            Value::String(text) => parse_target_string(text).ok_or_else(|| {
                ModelError::Validation(format!(
                    "unsupported CHAM annotation target \"{text}\" at {path}"
                ))
            })?,
            Value::Object(map) => parse_target_object(map, path)?,
            _ => {
                return Err(ModelError::Validation(format!(
                    "CHAM annotation target at {path} must be a string or an object"
                )))
            }
        };
        match parsed {
            ParsedTarget::Marker(marker_id) => {
                if marker_id == 0 {
                    return Err(ModelError::Validation(format!(
                        "CHAM marker id must be a positive integer at {path}"
                    )));
                }
                Ok(self.resolve_marker(marker_id, context, path))
            }
            ParsedTarget::NodeRef(target) => Ok(Target::NodeRef { target }),
            ParsedTarget::VerseRange {
                line,
                char,
                end,
                whole,
            } => Ok(Target::VerseRange {
                line,
                char,
                end,
                whole,
            }),
            ParsedTarget::TextQuote { quote, verse_hint } => {
                if quote.is_empty() {
                    return Err(ModelError::Validation(format!(
                        "CHAM text-quote target at {path} must have a non-empty quote"
                    )));
                }
                Ok(Target::TextQuote { quote, verse_hint })
            }
        }
    }

    fn push_diagnostic(
        &mut self,
        code: &str,
        severity: Severity,
        message: String,
        path: Option<String>,
    ) {
        if let Ok(diagnostic) = Diagnostic::new(code, severity, message) {
            let source = DiagnosticSource::Structured(DiagnosticSourceObject {
                stage: Some(DiagnosticStage::Content),
                path,
                ..DiagnosticSourceObject::default()
            });
            self.diagnostics.push(diagnostic.with_source(source));
        }
    }

    // ---- annotation sections / layers ----

    fn convert_sections(
        &mut self,
        sections: &[AnnotationSectionInput],
        fallback: &LayerFallback,
        context: &TargetContext,
        path_prefix: &str,
    ) -> Result<()> {
        let total = sections.len();
        for (section_index, section) in sections.iter().enumerate() {
            self.convert_section(
                section,
                section_index,
                total,
                fallback,
                context,
                path_prefix,
            )?;
        }
        Ok(())
    }

    fn convert_section(
        &mut self,
        section: &AnnotationSectionInput,
        section_index: usize,
        total_sections: usize,
        fallback: &LayerFallback,
        context: &TargetContext,
        path_prefix: &str,
    ) -> Result<()> {
        if section.name.trim().is_empty() {
            return Err(ModelError::Validation(
                "CHAM annotation section name must not be empty".to_string(),
            ));
        }
        let layer_id = if let Some(explicit) = &section.id {
            if explicit.trim().is_empty() {
                return Err(ModelError::Validation(
                    "CHAM annotation section id must not be empty".to_string(),
                ));
            }
            sanitize_id(explicit)
        } else if let Some(document_id) = &fallback.id {
            let raw = if total_sections == 1 {
                document_id.clone()
            } else {
                format!("{document_id}-{}", section_index + 1)
            };
            sanitize_id(&raw)
        } else {
            self.next_layer_id()
        };
        if !self.used_layer_ids.insert(layer_id.clone()) {
            return Err(ModelError::Validation(format!(
                "duplicate CHAM annotation layer id \"{layer_id}\""
            )));
        }

        let title = fallback
            .label
            .clone()
            .filter(|label| !label.trim().is_empty())
            .unwrap_or_else(|| section.name.clone());
        let contributor_raw = merged_string(&section.meta.contributor, &fallback.contributor);
        let contributor = contributor_raw
            .filter(|value| !value.trim().is_empty())
            .map(|value| sanitize_id(&value));
        let role_raw = merged_string(&section.meta.role, &fallback.role);
        let dynasty = merged_string(&section.meta.dynasty, &fallback.dynasty);
        let era = merged_string(&section.meta.era, &fallback.era);
        let era_code = merged_string(&section.meta.era_code, &fallback.era_code);
        let era_year = match &section.meta.era_year {
            Some(value) if !value.is_null() => Some(scalar_to_string(value, "era_year")?),
            _ => fallback.era_year.clone(),
        };
        let iso = match &section.meta.iso {
            Some(value) if !value.is_null() => Some(scalar_to_string(value, "iso")?),
            _ => fallback.iso.clone(),
        };
        let nature_raw = merged_string(&section.meta.nature, &fallback.nature);

        let metadata = LayerMetadata {
            title,
            section_name: section.name.clone(),
            contributor: contributor.clone(),
            role: role_raw.clone(),
            dynasty: dynasty.clone(),
            era: era.clone(),
            era_code,
            era_year: era_year.clone(),
            iso: iso.clone(),
            nature: nature_raw.clone(),
        };
        self.record_layer_metadata(&layer_id, &metadata);

        self.annotation_layers.push(AnnotationLayer {
            id: layer_id.clone(),
            title: metadata.title,
            contributor: metadata.contributor,
            role: metadata.role.as_deref().and_then(parse_role),
            dynasty: metadata.dynasty,
            era: metadata.era,
            era_year: metadata.era_year,
            iso: metadata.iso,
            nature: metadata.nature.as_deref().and_then(parse_nature),
        });

        for (entry_index, entry) in section.entries.iter().enumerate() {
            let path = format!("{path_prefix}sections[{section_index}].entries[{entry_index}]");
            let annotation = self.convert_entry(
                entry,
                &layer_id,
                contributor.as_deref(),
                i64::try_from(entry_index + 1).unwrap_or(i64::MAX),
                context,
                &path,
            )?;
            self.annotations.push(annotation);
        }
        Ok(())
    }

    fn record_layer_metadata(&mut self, layer_id: &str, metadata: &LayerMetadata) {
        let mut raw = Map::new();
        raw.insert("title".to_string(), Value::String(metadata.title.clone()));
        raw.insert(
            "section".to_string(),
            Value::String(metadata.section_name.clone()),
        );
        if let Some(contributor) = &metadata.contributor {
            raw.insert(
                "contributor".to_string(),
                Value::String(contributor.clone()),
            );
        }
        if let Some(role) = &metadata.role {
            raw.insert("role".to_string(), Value::String(role.clone()));
        }
        if let Some(dynasty) = &metadata.dynasty {
            raw.insert("dynasty".to_string(), Value::String(dynasty.clone()));
        }
        if let Some(era) = &metadata.era {
            raw.insert("era".to_string(), Value::String(era.clone()));
        }
        if let Some(era_code) = &metadata.era_code {
            raw.insert("era_code".to_string(), Value::String(era_code.clone()));
        }
        if let Some(era_year) = &metadata.era_year {
            raw.insert("era_year".to_string(), Value::String(era_year.clone()));
        }
        if let Some(iso) = &metadata.iso {
            raw.insert("iso".to_string(), Value::String(iso.clone()));
        }
        if let Some(nature) = &metadata.nature {
            raw.insert("nature".to_string(), Value::String(nature.clone()));
        }
        self.layers_raw
            .insert(layer_id.to_string(), Value::Object(raw));

        if let Some(id) = &metadata.contributor {
            let mut fields = Map::new();
            if let Some(role) = &metadata.role {
                fields.insert("role".to_string(), Value::String(role.clone()));
            }
            if let Some(dynasty) = &metadata.dynasty {
                fields.insert("dynasty".to_string(), Value::String(dynasty.clone()));
            }
            if let Some(era) = &metadata.era {
                fields.insert("era".to_string(), Value::String(era.clone()));
            }
            if let Some(era_year) = &metadata.era_year {
                fields.insert("era_year".to_string(), Value::String(era_year.clone()));
            }
            if let Some(iso) = &metadata.iso {
                fields.insert("iso".to_string(), Value::String(iso.clone()));
            }
            if let Some(nature) = &metadata.nature {
                fields.insert("nature".to_string(), Value::String(nature.clone()));
            }
            if !fields.is_empty() {
                self.contributors_raw
                    .entry(id.clone())
                    .or_insert_with(|| Value::Object(fields));
            }
        }
    }

    fn convert_entry(
        &mut self,
        entry: &AnnotationEntryInput,
        layer_id: &str,
        contributor: Option<&str>,
        order: i64,
        context: &TargetContext,
        path: &str,
    ) -> Result<Annotation> {
        let kind = entry.kind.trim();
        if kind.is_empty() {
            return Err(ModelError::Validation(format!(
                "CHAM annotation at {path} has an empty kind"
            )));
        }
        let target = self.resolve_target(&entry.target, context, path)?;
        let mut params = BTreeMap::new();
        if let Some(raw_params) = &entry.params {
            for (key, value) in raw_params {
                params.insert(
                    key.clone(),
                    scalar_to_string(value, &format!("{path}.params.{key}"))?,
                );
            }
        }
        let params = if params.is_empty() {
            None
        } else {
            Some(params)
        };
        let payload = if kind == "skqs-variant" {
            params
                .as_ref()
                .and_then(|map| map.get("image"))
                .map(|resource| {
                    Payload::Image(ImageRef {
                        resource: resource.clone(),
                        alt: params.as_ref().and_then(|map| map.get("unicode")).cloned(),
                        width: None,
                        height: None,
                    })
                })
        } else {
            None
        };
        let id = self.next_annotation_id();
        let display_order = i64::from(self.registry.display_order(kind));
        Ok(Annotation {
            id,
            target,
            kind: kind.to_string(),
            params,
            headword: entry.headword.clone().map(Headword::Text),
            payload,
            value: entry.value.clone().map(ValueOrInlines::Text),
            layer: Some(layer_id.to_string()),
            order: Some(order),
            display_order: Some(display_order),
            contributor: contributor.map(str::to_string),
        })
    }

    fn next_layer_id(&mut self) -> String {
        loop {
            self.layer_counter += 1;
            let id = format!("layer-{}", self.layer_counter);
            if !self.used_layer_ids.contains(&id) {
                return id;
            }
        }
    }

    fn next_section_id(&mut self) -> String {
        self.section_counter += 1;
        format!("sec-{}", self.section_counter)
    }

    fn next_stanza_id(&mut self) -> String {
        self.stanza_counter += 1;
        format!("stanza-{}", self.stanza_counter)
    }

    fn next_annotation_id(&mut self) -> String {
        self.annotation_counter += 1;
        format!("ann-{}", self.annotation_counter)
    }
}

// ---------------------------------------------------------------------------
// Body helpers
// ---------------------------------------------------------------------------

struct BodyOutput {
    blocks: Vec<Block>,
    node_ids: Vec<String>,
    node_lengths: Vec<u32>,
}

struct MarkerInfo {
    block_index: usize,
    offset: u32,
    length: u32,
}

struct TargetContext {
    markers: BTreeMap<u32, MarkerInfo>,
    block_ids: Vec<String>,
    block_lengths: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
struct LayerMetadata {
    title: String,
    section_name: String,
    contributor: Option<String>,
    role: Option<String>,
    dynasty: Option<String>,
    era: Option<String>,
    era_code: Option<String>,
    era_year: Option<String>,
    iso: Option<String>,
    nature: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct LayerFallback {
    id: Option<String>,
    label: Option<String>,
    contributor: Option<String>,
    role: Option<String>,
    dynasty: Option<String>,
    era: Option<String>,
    era_code: Option<String>,
    era_year: Option<String>,
    iso: Option<String>,
    nature: Option<String>,
}

impl LayerFallback {
    fn from_meta(meta: &MetaInput, kind: &str) -> Result<Self> {
        let id = match &meta.id {
            Some(value) => Some(meta_id_string(value, &format!("{kind} meta id"))?),
            None => None,
        };
        let label = meta
            .label
            .clone()
            .filter(|text| !text.trim().is_empty())
            .or_else(|| meta.title.clone().filter(|text| !text.trim().is_empty()));
        let era_year = match &meta.era_year {
            Some(value) if !value.is_null() => Some(scalar_to_string(value, "era_year")?),
            _ => None,
        };
        let iso = match &meta.iso {
            Some(value) if !value.is_null() => Some(scalar_to_string(value, "iso")?),
            _ => None,
        };
        Ok(Self {
            id,
            label,
            contributor: meta.contributor.clone(),
            role: meta.role.clone(),
            dynasty: meta.dynasty.clone(),
            era: meta.era.clone(),
            era_code: meta.era_code.clone(),
            era_year,
            iso,
            nature: meta.nature.clone(),
        })
    }
}

fn marker_info(marker: &MarkerInput) -> MarkerInfo {
    MarkerInfo {
        block_index: usize::try_from(marker.block_index).unwrap_or(usize::MAX),
        offset: marker.offset,
        length: marker.length,
    }
}

struct SectionSlot<'a> {
    input: &'a TextSectionInput,
    depth: u32,
    children: Vec<usize>,
    direct_blocks: Vec<usize>,
}

fn build_section_slots<'a>(
    sections: &'a [TextSectionInput],
    levels: &[HierarchyLevel],
) -> Result<(Vec<SectionSlot<'a>>, Vec<usize>)> {
    let mut slots: Vec<SectionSlot<'a>> = Vec::with_capacity(sections.len());
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let level = section.level.trim();
        if level.is_empty() {
            return Err(ModelError::Validation(
                "CHAM text section level name must not be empty".to_string(),
            ));
        }
        let depth = level_depth(levels, level).unwrap_or(1);
        while stack.last().is_some_and(|&top| slots[top].depth >= depth) {
            stack.pop();
        }
        let parent = stack.last().copied();
        slots.push(SectionSlot {
            input: section,
            depth,
            children: Vec::new(),
            direct_blocks: Vec::new(),
        });
        match parent {
            Some(parent) => slots[parent].children.push(index),
            None => roots.push(index),
        }
        stack.push(index);
    }
    Ok((slots, roots))
}

fn text_block_inlines(block: &TextBlockInput) -> Result<Vec<Inline>> {
    if block.spans.is_empty() {
        return Ok(vec![Inline::Text(TextInline {
            text: block.text.clone(),
        })]);
    }
    let chars: Vec<char> = block.text.chars().collect();
    let mut spans: Vec<&TextBlockSpanInput> = block.spans.iter().collect();
    spans.sort_by_key(|span| (span.start, span.end));
    let mut inlines = Vec::new();
    let mut cursor = 0usize;
    for span in spans {
        let role = span.role.trim();
        if role.is_empty() {
            return Err(ModelError::Validation(
                "CHAM text block span requires a non-empty \"role\"".to_string(),
            ));
        }
        let start = span.start as usize;
        let end = span.end as usize;
        if start < cursor || end <= start || end > chars.len() {
            return Err(ModelError::Validation(format!(
                "CHAM text block span role \"{role}\" has invalid character range {}..{} for block text of {} characters",
                span.start,
                span.end,
                chars.len()
            )));
        }
        if start > cursor {
            inlines.push(Inline::Text(TextInline {
                text: chars[cursor..start].iter().collect(),
            }));
        }
        inlines.push(Inline::Span(Span {
            id: None,
            role: span.role.clone(),
            inlines: vec![Inline::Text(TextInline {
                text: chars[start..end].iter().collect(),
            })],
        }));
        cursor = end;
    }
    if cursor < chars.len() {
        inlines.push(Inline::Text(TextInline {
            text: chars[cursor..].iter().collect(),
        }));
    }
    Ok(inlines)
}

fn assign_blocks(blocks: &[TextBlockInput], slots: &mut [SectionSlot<'_>]) -> Vec<usize> {
    let mut top_blocks = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let slot_index = block
            .text_section_index
            .filter(|&slot| slot < slots.len())
            .or_else(|| slot_for_range(index, slots));
        match slot_index {
            Some(slot_index) => slots[slot_index].direct_blocks.push(index),
            None => top_blocks.push(index),
        }
    }
    top_blocks
}

fn slot_for_range(block_index: usize, slots: &[SectionSlot<'_>]) -> Option<usize> {
    let position = i64::try_from(block_index).unwrap_or(i64::MAX);
    let mut best: Option<(u32, usize)> = None;
    for (slot_index, slot) in slots.iter().enumerate() {
        let start = slot.input.start_block;
        let end = slot.input.end_block;
        let within = start >= 0 && position >= start && (end < 0 || position < end);
        if within {
            let candidate = (slot.depth, slot_index);
            if best.is_none_or(|current| candidate > current) {
                best = Some(candidate);
            }
        }
    }
    best.map(|(_, slot_index)| slot_index)
}

fn section_position(slot: &SectionSlot<'_>) -> i64 {
    if slot.input.start_block >= 0 {
        slot.input.start_block
    } else {
        slot.direct_blocks
            .first()
            .map(|&index| i64::try_from(index).unwrap_or(i64::MAX))
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
enum EntryKind {
    Block(usize),
    Section(usize),
}

#[derive(Clone, Copy)]
struct Entry {
    position: i64,
    kind: EntryKind,
}

fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by_key(|entry| {
        let (rank, index) = match entry.kind {
            EntryKind::Section(index) => (0usize, index),
            EntryKind::Block(index) => (1usize, index),
        };
        (entry.position, rank, index)
    });
}

fn title_inlines(label: &Option<String>) -> Vec<Inline> {
    match label {
        Some(label) if !label.is_empty() => vec![Inline::Text(TextInline {
            text: label.clone(),
        })],
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Target parsing
// ---------------------------------------------------------------------------

enum ParsedTarget {
    Marker(u32),
    NodeRef(NodeRefTarget),
    VerseRange {
        line: u32,
        char: Option<u32>,
        end: Option<u32>,
        whole: Option<bool>,
    },
    TextQuote {
        quote: String,
        verse_hint: Option<u32>,
    },
}

fn parse_target_object(map: &Map<String, Value>, path: &str) -> Result<ParsedTarget> {
    let target_type = map.get("type").and_then(Value::as_str).ok_or_else(|| {
        ModelError::Validation(format!(
            "CHAM annotation target object at {path} requires a string \"type\""
        ))
    })?;
    match target_type {
        "marker" => {
            let id = required_u32(map, &["markerId", "marker_id"], "markerId", path)?;
            Ok(ParsedTarget::Marker(id))
        }
        "verse" => {
            let line = required_u32(map, &["line"], "line", path)?;
            let char = optional_u32(map, &["char"], path)?;
            let end = optional_u32(map, &["end"], path)?;
            Ok(ParsedTarget::VerseRange {
                line,
                char,
                end,
                whole: None,
            })
        }
        "verse-all" => {
            let line = required_u32(map, &["line"], "line", path)?;
            Ok(ParsedTarget::VerseRange {
                line,
                char: None,
                end: None,
                whole: Some(true),
            })
        }
        "text" => {
            let quote = map.get("quote").and_then(Value::as_str).ok_or_else(|| {
                ModelError::Validation(format!(
                    "CHAM text target at {path} requires a string \"quote\""
                ))
            })?;
            if quote.is_empty() {
                return Err(ModelError::Validation(format!(
                    "CHAM text target at {path} must have a non-empty \"quote\""
                )));
            }
            let verse_hint = optional_u32(map, &["verseHint", "verse_hint"], path)?;
            Ok(ParsedTarget::TextQuote {
                quote: quote.to_string(),
                verse_hint,
            })
        }
        "title" => Ok(ParsedTarget::NodeRef(NodeRefTarget::Title)),
        "full" => Ok(ParsedTarget::NodeRef(NodeRefTarget::Full)),
        other => Err(ModelError::Validation(format!(
            "unsupported CHAM annotation target type \"{other}\" at {path}"
        ))),
    }
}

fn required_u32(map: &Map<String, Value>, names: &[&str], label: &str, path: &str) -> Result<u32> {
    let value = names
        .iter()
        .find_map(|name| map.get(*name))
        .ok_or_else(|| {
            ModelError::Validation(format!(
                "CHAM annotation target at {path} requires \"{label}\""
            ))
        })?;
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| {
            ModelError::Validation(format!(
                "CHAM annotation target \"{label}\" at {path} must be a non-negative integer"
            ))
        })
}

fn optional_u32(map: &Map<String, Value>, names: &[&str], path: &str) -> Result<Option<u32>> {
    let Some(value) = names.iter().find_map(|name| map.get(*name)) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .map(Some)
        .ok_or_else(|| {
            ModelError::Validation(format!(
                "CHAM annotation target \"{}\" at {path} must be a non-negative integer",
                names.first().copied().unwrap_or("field")
            ))
        })
}

/// Parses a CHAM target string covering all 8 syntaxes. Reuses
/// [`crate::cham::parse_target`] for the forms it already handles and adds
/// the `@[quote]` / `@N[quote]` / `@verse:L` / `@position:L` spellings from
/// the cham-js target parser.
fn parse_target_string(raw: &str) -> Option<ParsedTarget> {
    let text = raw.trim();
    if let Some(target) = parse_target(text) {
        return match target {
            Target::Marker { marker_id } => Some(ParsedTarget::Marker(marker_id)),
            Target::NodeRef { target } => Some(ParsedTarget::NodeRef(target)),
            Target::VerseRange {
                line,
                char,
                end,
                whole,
            } => Some(ParsedTarget::VerseRange {
                line,
                char,
                end,
                whole,
            }),
            Target::TextQuote { quote, verse_hint } => {
                Some(ParsedTarget::TextQuote { quote, verse_hint })
            }
            Target::CharRange { .. } => None,
        };
    }
    let rest = text.strip_prefix('@')?;
    if let Some(after) = rest.strip_prefix('[') {
        let quote = after.strip_suffix(']')?;
        if quote.is_empty() || quote.contains(']') {
            return None;
        }
        return Some(ParsedTarget::TextQuote {
            quote: quote.to_string(),
            verse_hint: None,
        });
    }
    let digits_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits_len > 0 {
        let digits = &rest[..digits_len];
        if let Some(after) = rest[digits_len..].strip_prefix('[') {
            let quote = after.strip_suffix(']')?;
            if quote.is_empty() || quote.contains(']') {
                return None;
            }
            let hint = digits.parse::<u32>().ok()?;
            return Some(ParsedTarget::TextQuote {
                quote: quote.to_string(),
                verse_hint: Some(hint),
            });
        }
    }
    for prefix in ["verse:", "position:"] {
        if let Some(spec) = rest.strip_prefix(prefix) {
            if !spec.is_empty() && spec.bytes().all(|byte| byte.is_ascii_digit()) {
                let line = spec.parse::<u32>().ok()?;
                return Some(ParsedTarget::VerseRange {
                    line,
                    char: Some(0),
                    end: None,
                    whole: None,
                });
            }
            return None;
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn parse_genre(raw: &str) -> Result<Genre> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "poetry" => Ok(Genre::Poetry),
        "prose" => Ok(Genre::Prose),
        "mixed" => Ok(Genre::Mixed),
        "drama" => Ok(Genre::Drama),
        other => Err(ModelError::Validation(format!(
            "unsupported CHAM genre \"{other}\""
        ))),
    }
}

fn parse_direction(raw: &str) -> Result<Direction> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ltr" => Ok(Direction::Ltr),
        "rtl" => Ok(Direction::Rtl),
        other => Err(ModelError::Validation(format!(
            "unsupported CHAM direction \"{other}\""
        ))),
    }
}

fn parse_role(raw: &str) -> Option<AnnotationRole> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "annotator" | "commentator" => Some(AnnotationRole::Annotator),
        "translator" => Some(AnnotationRole::Translator),
        "editor" => Some(AnnotationRole::Editor),
        _ => None,
    }
}

fn parse_nature(raw: &str) -> Option<AnnotationNature> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "annotation" => Some(AnnotationNature::Annotation),
        "commentary" | "zhuan" | "gu" | "zhu" | "zhangju" | "jian" | "jijie" | "jizhu" | "shu"
        | "zhengyi" | "yinyi" | "kaozheng" | "pingdian" => Some(AnnotationNature::Commentary),
        "translation" => Some(AnnotationNature::Translation),
        "exegesis" => Some(AnnotationNature::Exegesis),
        "notes" => Some(AnnotationNature::Notes),
        _ => None,
    }
}

fn merged_string(primary: &Option<String>, fallback: &Option<String>) -> Option<String> {
    primary.clone().or_else(|| fallback.clone())
}

fn scalar_to_string(value: &Value, field: &str) -> Result<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Null => Ok(String::new()),
        _ => Err(ModelError::Validation(format!(
            "CHAM field {field} must be a scalar value"
        ))),
    }
}

fn source_string(source: &Value) -> Result<String> {
    match source {
        Value::String(text) => Ok(text.clone()),
        other => Ok(serde_json::to_string(other)?),
    }
}

fn is_valid_id(text: &str) -> bool {
    if text.is_empty() || text.len() > 256 {
        return false;
    }
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-'))
}

fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Normalizes an id to the Content schema id grammar
/// (`^[A-Za-z_][A-Za-z0-9_.:-]*$`). Ids that already conform are returned
/// unchanged; otherwise a deterministic ascii form is built, with a stable
/// FNV-1a suffix when characters had to be replaced.
fn sanitize_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if is_valid_id(trimmed) {
        return trimmed.to_string();
    }
    let mut cleaned = String::with_capacity(trimmed.len());
    let mut replaced = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-') {
            cleaned.push(ch);
        } else {
            replaced = true;
            if !cleaned.ends_with('-') {
                cleaned.push('-');
            }
        }
    }
    let cleaned = cleaned.trim_matches('-');
    let mut candidate = if cleaned.is_empty() {
        String::new()
    } else if cleaned
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
    {
        cleaned.to_string()
    } else {
        format!("cham-{cleaned}")
    };
    if candidate.len() > 200 {
        candidate.truncate(200);
    }
    if replaced || candidate.is_empty() {
        if candidate.is_empty() {
            format!("cham-{}", fnv1a_hex(trimmed))
        } else {
            format!("{candidate}-{}", fnv1a_hex(trimmed))
        }
    } else {
        candidate
    }
}
