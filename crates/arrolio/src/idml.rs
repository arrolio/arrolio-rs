//! IDML (InDesign Markup Language) front end and export.
//!
//! IDML is a ZIP package of XML parts (design 06): `mimetype`,
//! `META-INF/container.xml` → `designmap.xml`, `Resources/*.xml`,
//! `Spreads/Spread_*.xml` and `Stories/Story_*.xml`. XML is parsed through
//! libleptris via the `leptris` DOM face.
//!
//! # IDML → Content + LayoutSpec
//!
//! * `designmap.xml`: layers → [`LayoutSpec::layers`], spread/story references
//!   (document order), page size from `DocumentPreference`/`DocumentPreferences`
//!   (`PageWidth`/`PageHeight`), document title/language (`Name`/`Title`,
//!   `Language`), fallback for `Resources/Preferences.xml`.
//! * `Resources/Styles.xml`: every `ParagraphStyle` and `CharacterStyle`
//!   anywhere in the style groups maps to one entry of
//!   [`LayoutSpec::styles`], keyed by the style's `Self` id (falling back to
//!   `<kind>/<Name>`). `PointSize` → `size`, `Leading` → `leading`,
//!   `FillColor` → `color`, `FontStyle` → `font_style`/`font_weight`,
//!   `Justification` → `align`, `Underline` → `decoration`,
//!   `LeftIndent`/`RightIndent`/`FirstLineIndent` → structured `indent`,
//!   `SpaceBefore`/`SpaceAfter` → `space`, `KeepWithNext`/
//!   `KeepAllLinesTogether` → `keep`, `StartParagraph` → `breaks.before`,
//!   `Properties/AppliedFont` → `font`, `Properties/Leading` → `leading`,
//!   `Properties/BasedOn` → `extra["based_on"]`; a `Name` that differs from
//!   the key's derived name rides in `extra["name"]`.
//! * `Resources/Fonts.xml`: `FontFamily`/`Font` names build a font catalog; a
//!   style with no explicit `AppliedFont` whose `FontStyle` matches a unique
//!   catalog font style takes that family as `font`.
//! * `Stories/Story_*.xml`: each `ParagraphStyleRange` becomes a
//!   [`Block::Para`] whose inlines are one entry
//!   per `CharacterStyleRange` (`Content` text, `<Br/>` as `\n`). A named
//!   paragraph style wraps the paragraph's inlines in a
//!   [`Span`] whose `role` is the applied style
//!   key; a named character style wraps the run text the same way. Inline
//!   style attributes on a range synthesize an `…/Inline-<n>` style entry in
//!   `LayoutSpec.styles` (with `extra["based_on"]` for the applied style).
//!   `XMLElement`/`HyperlinkTextSource`/`Change` wrappers are transparent;
//!   unknown elements emit `ARO-IDML-002` and are skipped.
//! * `Spreads/Spread_*.xml`: `Page` `GeometricBounds` → page size,
//!   `MarginPreference` (`Top`/`Bottom`/`Left`/`Right`, `ColumnCount`,
//!   `ColumnGutter`) → margins/columns, `TextFrame` `ParentStory` +
//!   `PreviousTextFrame`/`NextTextFrame` threading → story flow order
//!   (paragraph order). The margins/columns also define the implicit `body`
//!   region; when a page has no `MarginPreference`, the first `TextFrame`
//!   bounds relative to the page supply the margins. Each page becomes a
//!   [`PageMaster`] keyed by `AppliedMaster` (else the spread `Self`, else
//!   `page-<n>`).
//!
//! The returned [`IdmlDocument`] carries typed diagnostics for missing parts
//! (`ARO-IDML-001`), unsupported elements (`ARO-IDML-002`), unsupported or
//! malformed values (`ARO-IDML-003`), unresolved references (`ARO-IDML-004`)
//! and unparsable XML parts (`ARO-IDML-005`). Only a non-ZIP package or a
//! missing/wrong `mimetype` fails with an error.
//!
//! # Content + LayoutSpec → IDML
//!
//! [`to_idml`] emits a deterministic minimal package: `mimetype` first and
//! stored, `META-INF/container.xml`, `designmap.xml`, `Resources/Styles.xml`,
//! `Resources/Fonts.xml`, `Resources/Preferences.xml`, `Stories/Story_u1.xml`
//! and one `Spreads/Spread_*.xml` per page master, with fixed timestamps and
//! sorted entry order. Content paragraphs become `ParagraphStyleRange`s and
//! runs become `CharacterStyleRange`s; paragraph-style spans
//! (`ParagraphStyle/…` roles) become `AppliedParagraphStyle`, other spans
//! become `AppliedCharacterStyle`. `\n` inside run text is emitted as `<Br/>`.
//!
//! # Lossy mapping
//!
//! * Content ids are regenerated from the story id and paragraph position.
//! * `Layer` `Visible`/`Locked`, `RegionSpec` geometry beyond the body
//!   margins, threaded multi-frame chains, rules, streams, annotations,
//!   tables/figures/formulas and other non-paragraph blocks have no IDML
//!   representation here.
//! * `Margins::Single` normalizes to per-edge margins; `StartParagraph`
//!   `NextOddPage`/`NextEvenPage` collapse to `NextPage`; relative style
//!   lengths (`em`/`%`) are not emitted.
//! * An unstyled paragraph references `ParagraphStyle/$ID/NormalParagraphStyle`
//!   implicitly; default built-in style definitions are preserved verbatim if
//!   present.

use std::collections::{BTreeMap, BTreeSet};

use leptris::{Document, Element};
use serde_json::Value;

use crate::common::{
    Alignment, BoxEdges, BreakValue, Breaks, DecorationKind, FontStyle, FontWeight, Indent, Keep,
    Length, Size, Space, Style,
};
use crate::content::{inlines_plain_text, Block, Content, Inline, Meta, Para, Span, TextInline};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::envelope::{content_schema, layoutspec_schema, schema_version};
use crate::error::{ModelError, Result};
use crate::geometry::{length_to_pt, page_size_pt};
use crate::layoutspec::{
    Columns, Layer, LayoutSpec, Margins, PageMaster, PageSize, RegionSide, RegionSpec,
};
use crate::zip::{read_zip, write_zip};

/// IDML package mimetype (`mimetype` entry contents).
pub const IDML_MIMETYPE: &str = "application/vnd.adobe.indesign-idml-package";

/// IDML's built-in default paragraph style reference.
pub const DEFAULT_PARAGRAPH_STYLE: &str = "ParagraphStyle/$ID/NormalParagraphStyle";

/// IDML's built-in default character style reference.
pub const DEFAULT_CHARACTER_STYLE: &str = "CharacterStyle/$ID/[No character style]";

const DEFAULT_PAGE_WIDTH: f64 = 612.0;
const DEFAULT_PAGE_HEIGHT: f64 = 792.0;

/// A parsed IDML package: Content, the compiled LayoutSpec and diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct IdmlDocument {
    /// The semantic document compiled from the story flow.
    pub content: Content,
    /// The layout model compiled from spreads, styles and fonts.
    pub layout_spec: LayoutSpec,
    /// Non-fatal mapping diagnostics (missing/unknown parts, ignored values).
    pub diagnostics: Vec<Diagnostic>,
}

impl IdmlDocument {
    /// Parse an IDML package (ZIP bytes) into Content + LayoutSpec.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        parse_idml(bytes)
    }

    /// Export this document back to a deterministic IDML package.
    pub fn export_idml(&self) -> Result<Vec<u8>> {
        to_idml(&self.content, &self.layout_spec)
    }
}

/// Parse an IDML package into [`IdmlDocument`].
///
/// Fails only when `bytes` is not a valid ZIP archive or the package is
/// missing/incorrectly labelled with the IDML `mimetype`. Everything else is
/// reported as typed diagnostics on the returned document.
pub fn parse_idml(bytes: &[u8]) -> Result<IdmlDocument> {
    let entries = read_zip(bytes)?;
    let mimetype = entries
        .get("mimetype")
        .ok_or_else(|| ModelError::Validation("IDML package is missing mimetype".to_string()))?;
    if mimetype.as_slice() != IDML_MIMETYPE.as_bytes() {
        return Err(ModelError::Validation(format!(
            "unexpected IDML mimetype: {}",
            String::from_utf8_lossy(mimetype).trim()
        )));
    }

    let mut diagnostics = Vec::new();
    let designmap_path = resolve_designmap_path(&entries, &mut diagnostics);
    let designmap = match entries.get(&designmap_path) {
        Some(data) => parse_designmap(data, &designmap_path, &mut diagnostics).unwrap_or_default(),
        None => {
            diagnose(
                &mut diagnostics,
                "ARO-IDML-001",
                &designmap_path,
                None,
                format!("IDML package is missing `{designmap_path}`; continuing with package scan"),
            );
            DesignMapInfo::default()
        }
    };

    let mut preferences = PreferencesInfo::default();
    if let Some(data) = entries.get("Resources/Preferences.xml") {
        preferences = parse_preferences(data, "Resources/Preferences.xml", &mut diagnostics);
    }
    let page_width = designmap.page_width.or(preferences.page_width);
    let page_height = designmap.page_height.or(preferences.page_height);
    let lang = designmap.lang.clone().or(preferences.lang.clone());

    let font_catalog = match entries.get("Resources/Fonts.xml") {
        Some(data) => parse_fonts(data, "Resources/Fonts.xml", &mut diagnostics),
        None => {
            diagnose(
                &mut diagnostics,
                "ARO-IDML-001",
                "Resources/Fonts.xml",
                None,
                "IDML package is missing `Resources/Fonts.xml`".to_string(),
            );
            FontCatalog::default()
        }
    };

    let mut styles = match entries.get("Resources/Styles.xml") {
        Some(data) => parse_styles(
            data,
            "Resources/Styles.xml",
            &font_catalog,
            &mut diagnostics,
        ),
        None => {
            diagnose(
                &mut diagnostics,
                "ARO-IDML-001",
                "Resources/Styles.xml",
                None,
                "IDML package is missing `Resources/Styles.xml`".to_string(),
            );
            BTreeMap::new()
        }
    };
    let mut derived = DerivedStyles::default();

    // ---- spreads (pages, margins, text frames) ----
    let mut spread_paths = designmap.spread_paths.clone();
    append_entry_paths(&entries, &mut spread_paths, "Spreads/", ".xml");
    if spread_paths.is_empty() {
        diagnose(
            &mut diagnostics,
            "ARO-IDML-001",
            "Spreads/",
            None,
            "IDML package contains no spread parts".to_string(),
        );
    }
    let mut spreads = Vec::new();
    for path in &spread_paths {
        let Some(data) = entries.get(path) else {
            diagnose(
                &mut diagnostics,
                "ARO-IDML-004",
                path,
                None,
                format!("spread part `{path}` is referenced but not present in the package"),
            );
            continue;
        };
        if let Some(spread) = parse_spread(data, path, &mut diagnostics) {
            spreads.push(spread);
        }
    }

    // ---- stories ----
    let mut story_paths = designmap.story_paths.clone();
    append_entry_paths(&entries, &mut story_paths, "Stories/", ".xml");
    if story_paths.is_empty() {
        diagnose(
            &mut diagnostics,
            "ARO-IDML-001",
            "Stories/",
            None,
            "IDML package contains no story parts".to_string(),
        );
    }
    let mut stories: Vec<ParsedStory> = Vec::new();
    let mut seen_story_paths: BTreeSet<String> = BTreeSet::new();
    for path in &story_paths {
        if !seen_story_paths.insert(path.clone()) {
            continue;
        }
        let Some(data) = entries.get(path) else {
            diagnose(
                &mut diagnostics,
                "ARO-IDML-004",
                path,
                None,
                format!("story part `{path}` is referenced but not present in the package"),
            );
            continue;
        };
        if let Some(story) = parse_story(
            data,
            path,
            &font_catalog,
            &mut styles,
            &mut derived,
            &mut diagnostics,
        ) {
            stories.push(story);
        }
    }

    // ---- story flow order from text frames ----
    let story_order = resolve_story_order(&spreads, &stories, &mut diagnostics);

    // ---- Content ----
    let mut body = Vec::new();
    let mut seen_paragraph_ids: BTreeSet<String> = BTreeSet::new();
    let stories_by_id: BTreeMap<&str, &ParsedStory> = stories
        .iter()
        .map(|story| (story.id.as_str(), story))
        .collect();
    for story_id in &story_order {
        let Some(story) = stories_by_id.get(story_id.as_str()) else {
            continue;
        };
        let prefix = sanitize_id(&story.id);
        for (index, inlines) in story.paras.iter().enumerate() {
            let base = format!("{prefix}-p{}", index + 1);
            let mut id = base.clone();
            let mut suffix = 2u32;
            while !seen_paragraph_ids.insert(id.clone()) {
                id = format!("{base}-{suffix}");
                suffix += 1;
            }
            body.push(Block::Para(Para {
                id,
                inlines: inlines.clone(),
            }));
        }
    }
    let content = Content {
        schema: content_schema(),
        schema_version: schema_version(),
        meta: Meta {
            id: None,
            title: designmap.title.clone(),
            lang,
            direction: None,
            genre: None,
            contributors: None,
            extra: serde_json::Map::new(),
        },
        body,
        annotations: None,
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    };

    // ---- LayoutSpec ----
    let mut page_masters = BTreeMap::new();
    for (index, spread) in spreads.iter().enumerate() {
        let first_frame_bounds = spread.frames.iter().find_map(|frame| frame.bounds);
        for (page_index, page) in spread.pages.iter().enumerate() {
            let key = page_master_key(page, &spread.self_id, index * 16 + page_index + 1);
            if page_masters.contains_key(&key) {
                continue;
            }
            let bounds = match page.bounds {
                Some(bounds) => bounds,
                None => {
                    let width = page_width.unwrap_or(DEFAULT_PAGE_WIDTH);
                    let height = page_height.unwrap_or(DEFAULT_PAGE_HEIGHT);
                    if page_width.is_none() && page_height.is_none() {
                        diagnose(
                            &mut diagnostics,
                            "ARO-IDML-003",
                            "Spreads/",
                            Some("Page"),
                            "IDML page has no GeometricBounds; using default page size".to_string(),
                        );
                    }
                    [0.0, 0.0, height, width]
                }
            };
            let page_rect = normalize_bounds(bounds);
            let margins = page
                .margins
                .or(spread.margins)
                .or_else(|| first_frame_bounds.map(|frame| margins_from_frame(page_rect, frame)))
                .unwrap_or(EdgeMargins::default());
            let columns = page.columns.clone().or_else(|| spread.columns.clone());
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
            page_masters.insert(
                key,
                PageMaster {
                    size: PageSize::Custom(Size {
                        width: page_rect.width,
                        height: page_rect.height,
                    }),
                    margins: Margins::Edges(BoxEdges {
                        top: Some(Length::Float(margins.top)),
                        right: Some(Length::Float(margins.right)),
                        bottom: Some(Length::Float(margins.bottom)),
                        left: Some(Length::Float(margins.left)),
                        start: None,
                        end: None,
                    }),
                    bleed: None,
                    regions,
                    columns,
                    character_grid: None,
                    furniture: None,
                },
            );
        }
    }
    if page_masters.is_empty() {
        let width = page_width.unwrap_or(DEFAULT_PAGE_WIDTH);
        let height = page_height.unwrap_or(DEFAULT_PAGE_HEIGHT);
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
        page_masters.insert(
            "page".to_string(),
            PageMaster {
                size: PageSize::Custom(Size { width, height }),
                margins: Margins::Edges(BoxEdges {
                    top: Some(Length::Float(0.0)),
                    right: Some(Length::Float(0.0)),
                    bottom: Some(Length::Float(0.0)),
                    left: Some(Length::Float(0.0)),
                    start: None,
                    end: None,
                }),
                bleed: None,
                regions,
                columns: None,
                character_grid: None,
                furniture: None,
            },
        );
    }

    let layout_spec = LayoutSpec {
        schema: layoutspec_schema(),
        schema_version: schema_version(),
        page_masters,
        styles: if styles.is_empty() {
            None
        } else {
            Some(styles)
        },
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: if designmap.layers.is_empty() {
            None
        } else {
            Some(designmap.layers)
        },
        hierarchy: None,
        publication: None,
    };

    Ok(IdmlDocument {
        content,
        layout_spec,
        diagnostics,
    })
}

/// Export `content` + `spec` as a deterministic minimal IDML package.
///
/// The package contains `mimetype` (first, stored), `META-INF/container.xml`,
/// `designmap.xml`, `Resources/{Styles,Fonts,Preferences}.xml`,
/// `Stories/Story_u1.xml` and one `Spreads/Spread_*.xml` per page master.
/// Identical inputs always produce byte-identical output.
pub fn to_idml(content: &Content, spec: &LayoutSpec) -> Result<Vec<u8>> {
    exporter::export(content, spec)
}

// ===========================================================================
// Diagnostics
// ===========================================================================

pub(crate) fn diagnose(
    diagnostics: &mut Vec<Diagnostic>,
    code: &str,
    path: &str,
    node: Option<&str>,
    message: String,
) {
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
        let source = DiagnosticSource::Structured(DiagnosticSourceObject {
            stage: Some(DiagnosticStage::FrontendIdml),
            node: node.map(str::to_string),
            path: Some(path.to_string()),
            page: None,
            extra: serde_json::Map::new(),
        });
        diagnostics.push(diagnostic.with_source(source));
    }
}

// ===========================================================================
// XML / value helpers
// ===========================================================================

pub(crate) fn local_name(qname: &str) -> &str {
    qname.rsplit_once(':').map_or(qname, |(_, local)| local)
}

pub(crate) fn parse_xml_part(
    bytes: &[u8],
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Document> {
    match Document::parse(bytes) {
        Ok(document) => Some(document),
        Err(error) => {
            diagnose(
                diagnostics,
                "ARO-IDML-005",
                path,
                None,
                format!("IDML XML part `{path}` could not be parsed: {error}"),
            );
            None
        }
    }
}

fn find_descendant<'doc>(element: &Element<'doc>, name: &str) -> Option<Element<'doc>> {
    for child in element.children() {
        if local_name(child.name()) == name {
            return Some(child);
        }
        if let Some(found) = find_descendant(&child, name) {
            return Some(found);
        }
    }
    None
}

/// Find the package content element named `name`: an `idPkg:<name>` wrapper
/// contains a direct `<name>` child with the same local name, while a bare
/// root is the element itself.
pub(crate) fn content_root<'doc>(root: Element<'doc>, name: &str) -> Option<Element<'doc>> {
    if local_name(root.name()) == name {
        for child in root.children() {
            if local_name(child.name()) == name {
                return Some(child);
            }
        }
        return Some(root);
    }
    find_descendant(&root, name)
}

pub(crate) fn attr_value<'doc>(element: &Element<'doc>, name: &str) -> Option<&'doc str> {
    element
        .attribute(name)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn attr_string(element: &Element<'_>, name: &str) -> Option<String> {
    attr_value(element, name).map(str::to_string)
}

pub(crate) fn parse_number(raw: &str) -> Option<f64> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

pub(crate) fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

fn attr_bool(element: &Element<'_>, name: &str) -> Option<bool> {
    attr_value(element, name).and_then(parse_bool)
}

fn attr_f64(
    element: &Element<'_>,
    name: &str,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<f64> {
    let raw = attr_value(element, name)?;
    match parse_number(raw) {
        Some(value) => Some(value),
        None => {
            diagnose(
                diagnostics,
                "ARO-IDML-003",
                path,
                Some(local_name(element.name())),
                format!(
                    "IDML attribute {name}=\"{raw}\" on <{}> is not a number",
                    local_name(element.name())
                ),
            );
            None
        }
    }
}

pub(crate) fn parse_bounds(raw: &str) -> Option<[f64; 4]> {
    let mut values = [0.0f64; 4];
    let mut tokens = raw.split_whitespace();
    for slot in &mut values {
        *slot = parse_number(tokens.next()?)?;
    }
    if tokens.next().is_some() {
        return None;
    }
    Some(values)
}

pub(crate) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let value = if value == 0.0 { 0.0 } else { value };
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub(crate) fn sanitize_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut cleaned = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-') {
            cleaned.push(ch);
        } else if !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() {
        return "story".to_string();
    }
    if cleaned
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
    {
        cleaned.to_string()
    } else {
        format!("s-{cleaned}")
    }
}

fn is_default_style_ref(kind: &str, value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value == "n" {
        return true;
    }
    let last = value.rsplit('/').next().unwrap_or(value);
    match kind {
        "ParagraphStyle" => matches!(
            last,
            "$ID/[No paragraph style]"
                | "[No paragraph style]"
                | "$ID/NormalParagraphStyle"
                | "NormalParagraphStyle"
                | "[Basic Paragraph]"
        ),
        "CharacterStyle" => matches!(
            last,
            "$ID/[No character style]" | "[No character style]" | "[None]"
        ),
        _ => false,
    }
}

// ===========================================================================
// Package part discovery
// ===========================================================================

fn resolve_designmap_path(
    entries: &BTreeMap<String, Vec<u8>>,
    diagnostics: &mut Vec<Diagnostic>,
) -> String {
    let fallback = "designmap.xml".to_string();
    let Some(bytes) = entries.get("META-INF/container.xml") else {
        diagnose(
            diagnostics,
            "ARO-IDML-001",
            "META-INF/container.xml",
            None,
            "IDML package is missing `META-INF/container.xml`; using `designmap.xml`".to_string(),
        );
        return fallback;
    };
    let Some(document) = parse_xml_part(bytes, "META-INF/container.xml", diagnostics) else {
        return fallback;
    };
    let Some(root) = document.root() else {
        return fallback;
    };
    let Some(rootfile) = find_descendant(&root, "rootfile") else {
        return fallback;
    };
    attr_string(&rootfile, "full-path").unwrap_or(fallback)
}

fn append_entry_paths(
    entries: &BTreeMap<String, Vec<u8>>,
    paths: &mut Vec<String>,
    prefix: &str,
    suffix: &str,
) {
    let mut seen: BTreeSet<String> = paths.iter().cloned().collect();
    for name in entries.keys() {
        if name.starts_with(prefix) && name.ends_with(suffix) && seen.insert(name.clone()) {
            paths.push(name.clone());
        }
    }
}

// ===========================================================================
// designmap.xml / Preferences.xml
// ===========================================================================

#[derive(Default)]
struct DesignMapInfo {
    story_paths: Vec<String>,
    spread_paths: Vec<String>,
    layers: Vec<Layer>,
    title: Option<String>,
    lang: Option<String>,
    page_width: Option<f64>,
    page_height: Option<f64>,
}

#[derive(Default)]
struct PreferencesInfo {
    page_width: Option<f64>,
    page_height: Option<f64>,
    lang: Option<String>,
}

fn parse_designmap(
    bytes: &[u8],
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<DesignMapInfo> {
    let document = parse_xml_part(bytes, path, diagnostics)?;
    let root = document.root()?;
    let document_element = if local_name(root.name()) == "Document" {
        root
    } else {
        find_descendant(&root, "Document")?
    };
    let mut info = DesignMapInfo {
        title: attr_string(&document_element, "Name")
            .or_else(|| attr_string(&document_element, "Title")),
        lang: attr_string(&document_element, "Language")
            .or_else(|| attr_string(&document_element, "Lang"))
            .or_else(|| attr_string(&document_element, "DocumentLanguage")),
        ..DesignMapInfo::default()
    };

    for child in document_element.children() {
        match local_name(child.name()) {
            "Layer" => {
                let id = attr_string(&child, "Self")
                    .unwrap_or_else(|| format!("layer-{}", info.layers.len() + 1));
                let name = attr_string(&child, "Name");
                let default =
                    attr_bool(&child, "Default").or_else(|| attr_bool(&child, "IsDefault"));
                // Visible/Locked are parsed for validity but have no
                // LayoutSpec::Layer field (documented lossy mapping).
                let _visible = attr_bool(&child, "Visible");
                let _locked = attr_bool(&child, "Locked");
                info.layers.push(Layer {
                    id,
                    name,
                    default,
                    conditions: None,
                });
            }
            "DocumentPreference" | "DocumentPreferences" => {
                if let Some(width) = attr_f64(&child, "PageWidth", path, diagnostics) {
                    info.page_width = Some(width);
                }
                if let Some(height) = attr_f64(&child, "PageHeight", path, diagnostics) {
                    info.page_height = Some(height);
                }
                if info.lang.is_none() {
                    info.lang = attr_string(&child, "Language")
                        .or_else(|| attr_string(&child, "DocumentLanguage"))
                        .or_else(|| attr_string(&child, "Lang"));
                }
            }
            "Spread" => {
                if let Some(src) = attr_string(&child, "src") {
                    info.spread_paths.push(src);
                }
            }
            "Story" => {
                if let Some(src) = attr_string(&child, "src") {
                    info.story_paths.push(src);
                }
            }
            _ => {}
        }
    }
    Some(info)
}

fn parse_preferences(
    bytes: &[u8],
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> PreferencesInfo {
    let mut info = PreferencesInfo::default();
    let Some(document) = parse_xml_part(bytes, path, diagnostics) else {
        return info;
    };
    let Some(root) = document.root() else {
        return info;
    };
    let Some(preference) = find_descendant(&root, "DocumentPreference")
        .or_else(|| find_descendant(&root, "DocumentPreferences"))
    else {
        return info;
    };
    info.page_width = attr_f64(&preference, "PageWidth", path, diagnostics);
    info.page_height = attr_f64(&preference, "PageHeight", path, diagnostics);
    info.lang = attr_string(&preference, "Language")
        .or_else(|| attr_string(&preference, "DocumentLanguage"))
        .or_else(|| attr_string(&preference, "Lang"));
    info
}

// ===========================================================================
// Resources/Fonts.xml
// ===========================================================================

#[derive(Default)]
struct FontCatalog {
    families: BTreeSet<String>,
    by_style: BTreeMap<String, BTreeSet<String>>,
    by_font_name: BTreeMap<String, String>,
}

impl FontCatalog {
    fn resolve_element(&self, element: &Element<'_>) -> Option<String> {
        let raw = attr_value(element, "FontStyle")?;
        if let Some(family) = self.by_font_name.get(raw) {
            return Some(family.clone());
        }
        let families = self.by_style.get(raw)?;
        if families.len() == 1 {
            families.iter().next().cloned()
        } else {
            None
        }
    }
}

fn parse_fonts(bytes: &[u8], path: &str, diagnostics: &mut Vec<Diagnostic>) -> FontCatalog {
    let mut catalog = FontCatalog::default();
    let Some(document) = parse_xml_part(bytes, path, diagnostics) else {
        return catalog;
    };
    let Some(root) = document.root() else {
        return catalog;
    };
    collect_fonts(&root, &mut catalog);
    catalog
}

fn collect_fonts(element: &Element<'_>, catalog: &mut FontCatalog) {
    let name = local_name(element.name());
    if name == "FontFamily" {
        if let Some(family) = attr_string(element, "Name") {
            catalog.families.insert(family.clone());
            for child in element.children() {
                if local_name(child.name()) != "Font" {
                    continue;
                }
                let family_name =
                    attr_string(&child, "FontFamily").unwrap_or_else(|| family.clone());
                catalog.families.insert(family_name.clone());
                if let Some(style_name) = attr_string(&child, "FontStyleName") {
                    catalog
                        .by_style
                        .entry(style_name)
                        .or_default()
                        .insert(family_name.clone());
                }
                for key in ["Name", "PostScriptName"] {
                    if let Some(full) = attr_string(&child, key) {
                        catalog
                            .by_font_name
                            .entry(full)
                            .or_insert_with(|| family_name.clone());
                    }
                }
            }
        }
        return;
    }
    for child in element.children() {
        collect_fonts(&child, catalog);
    }
}

// ===========================================================================
// Resources/Styles.xml (and inline style ranges)
// ===========================================================================

struct PropertiesInfo {
    font: Option<String>,
    leading: Option<f64>,
    based_on: Option<String>,
}

fn scan_properties(element: &Element<'_>) -> PropertiesInfo {
    let mut info = PropertiesInfo {
        font: None,
        leading: None,
        based_on: None,
    };
    for child in element.children() {
        if local_name(child.name()) != "Properties" {
            continue;
        }
        for property in child.children() {
            match local_name(property.name()) {
                "AppliedFont" => {
                    if let Some(text) = property.text() {
                        let text = text.trim();
                        if !text.is_empty() {
                            info.font = Some(text.to_string());
                        }
                    }
                }
                "BasedOn" => {
                    if let Some(text) = property.text() {
                        let text = text.trim();
                        if !text.is_empty() {
                            info.based_on = Some(text.to_string());
                        }
                    }
                }
                "Leading" => {
                    if let Some(text) = property.text() {
                        if let Some(value) = parse_number(text) {
                            info.leading = Some(value);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    info
}

fn map_justification(raw: &str) -> Option<Alignment> {
    match raw.trim() {
        "LeftAlign" | "LeftToRight" => Some(Alignment::Left),
        "RightAlign" | "RightToLeft" => Some(Alignment::Right),
        "CenterAlign" => Some(Alignment::Center),
        "LeftJustified" | "RightJustified" | "CenterJustified" | "FullyJustified" => {
            Some(Alignment::Justify)
        }
        _ => None,
    }
}

fn map_start_paragraph(raw: &str) -> Option<Option<BreakValue>> {
    match raw.trim() {
        "Anywhere" => Some(None),
        "NextPage" | "NextOddPage" | "NextEvenPage" => Some(Some(BreakValue::Page)),
        "NextColumn" => Some(Some(BreakValue::Column)),
        "NextFrame" => Some(Some(BreakValue::Region)),
        _ => None,
    }
}

fn apply_font_style(style: &mut Style, raw: &str) {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("italic") {
        style.font_style = Some(FontStyle::Italic);
    } else if lower.contains("oblique") {
        style.font_style = Some(FontStyle::Oblique);
    } else if lower == "regular" || lower == "normal" {
        style.font_style = Some(FontStyle::Normal);
    }
    if lower.contains("bold") {
        style.font_weight = Some(FontWeight::Name("bold".to_string()));
    }
}

fn parse_style_attributes(
    element: &Element<'_>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Style {
    let mut style = Style::default();
    if let Some(raw) = attr_value(element, "PointSize") {
        match parse_number(raw) {
            Some(value) => style.size = Some(Length::Float(value)),
            None => diagnose_bad_value(diagnostics, path, element, "PointSize", raw),
        }
    }
    if let Some(raw) = attr_value(element, "Leading") {
        if !raw.eq_ignore_ascii_case("auto") {
            match parse_number(raw) {
                Some(value) => style.leading = Some(Length::Float(value)),
                None => diagnose_bad_value(diagnostics, path, element, "Leading", raw),
            }
        }
    }
    if let Some(raw) = attr_value(element, "FillColor") {
        style.color = Some(raw.to_string());
    }
    if let Some(raw) = attr_value(element, "FontStyle") {
        apply_font_style(&mut style, raw);
    }
    if let Some(raw) = attr_value(element, "Justification") {
        match map_justification(raw) {
            Some(alignment) => style.align = Some(alignment),
            None => diagnose_bad_value(diagnostics, path, element, "Justification", raw),
        }
    }
    if let Some(raw) = attr_value(element, "Underline") {
        if parse_bool(raw) == Some(true) {
            style.decoration = Some(DecorationKind::Underline);
        }
    }
    let left = attr_f64(element, "LeftIndent", path, diagnostics);
    let right = attr_f64(element, "RightIndent", path, diagnostics);
    let first_line = attr_f64(element, "FirstLineIndent", path, diagnostics);
    if left.is_some() || right.is_some() || first_line.is_some() {
        let mut map = serde_json::Map::new();
        if let Some(value) = left {
            map.insert(
                "left".to_string(),
                Value::Number(serde_json::Number::from_f64(value).unwrap_or(0.into())),
            );
        }
        if let Some(value) = right {
            map.insert(
                "right".to_string(),
                Value::Number(serde_json::Number::from_f64(value).unwrap_or(0.into())),
            );
        }
        if let Some(value) = first_line {
            map.insert(
                "first_line".to_string(),
                Value::Number(serde_json::Number::from_f64(value).unwrap_or(0.into())),
            );
        }
        style.indent = Some(Indent::Structured(map));
    }
    let before = attr_f64(element, "SpaceBefore", path, diagnostics);
    let after = attr_f64(element, "SpaceAfter", path, diagnostics);
    if before.is_some() || after.is_some() {
        style.space = Some(Space {
            before: before.map(Length::Float),
            after: after.map(Length::Float),
        });
    }
    let with_next = attr_bool(element, "KeepWithNext");
    let together = attr_bool(element, "KeepAllLinesTogether");
    if with_next.is_some() || together.is_some() {
        style.keep = Some(Keep {
            with_next,
            together,
            first: None,
            last: None,
            widows: None,
            orphans: None,
        });
    }
    if let Some(raw) = attr_value(element, "StartParagraph") {
        match map_start_paragraph(raw) {
            Some(Some(value)) => {
                style.breaks = Some(Breaks {
                    before: Some(value),
                    after: None,
                    inside: None,
                });
            }
            Some(None) => {}
            None => diagnose_bad_value(diagnostics, path, element, "StartParagraph", raw),
        }
    }
    style
}

fn diagnose_bad_value(
    diagnostics: &mut Vec<Diagnostic>,
    path: &str,
    element: &Element<'_>,
    attribute: &str,
    raw: &str,
) {
    diagnose(
        diagnostics,
        "ARO-IDML-003",
        path,
        Some(local_name(element.name())),
        format!(
            "unsupported IDML value {attribute}=\"{raw}\" on <{}>",
            local_name(element.name())
        ),
    );
}

fn parse_styles(
    bytes: &[u8],
    path: &str,
    fonts: &FontCatalog,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<String, Style> {
    let mut styles = BTreeMap::new();
    let Some(document) = parse_xml_part(bytes, path, diagnostics) else {
        return styles;
    };
    let Some(root) = document.root() else {
        return styles;
    };
    collect_styles(&root, path, fonts, diagnostics, &mut styles);
    styles
}

fn collect_styles(
    element: &Element<'_>,
    path: &str,
    fonts: &FontCatalog,
    diagnostics: &mut Vec<Diagnostic>,
    styles: &mut BTreeMap<String, Style>,
) {
    let kind = match local_name(element.name()) {
        "ParagraphStyle" => Some("ParagraphStyle"),
        "CharacterStyle" => Some("CharacterStyle"),
        _ => None,
    };
    if let Some(kind) = kind {
        if let Some((key, style)) = parse_style_definition(element, kind, path, fonts, diagnostics)
        {
            styles.entry(key).or_insert(style);
        }
        return;
    }
    for child in element.children() {
        collect_styles(&child, path, fonts, diagnostics, styles);
    }
}

fn parse_style_definition(
    element: &Element<'_>,
    kind: &str,
    path: &str,
    fonts: &FontCatalog,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(String, Style)> {
    let name_attr = attr_string(element, "Name");
    let key = attr_string(element, "Self")
        .or_else(|| name_attr.as_ref().map(|name| format!("{kind}/{name}")))
        .unwrap_or_else(|| format!("{kind}/Style-1"));
    let mut style = parse_style_attributes(element, path, diagnostics);
    let properties = scan_properties(element);
    if style.font.is_none() {
        style.font = properties.font.or_else(|| fonts.resolve_element(element));
    }
    if style.leading.is_none() {
        if let Some(leading) = properties.leading {
            style.leading = Some(Length::Float(leading));
        }
    }
    let based_on = attr_string(element, "BasedOn").or(properties.based_on);
    if let Some(based_on) = based_on {
        style
            .extra
            .insert("based_on".to_string(), Value::String(based_on));
    }
    let prefix = format!("{kind}/");
    let derived = key.strip_prefix(&prefix).unwrap_or(&key).to_string();
    if let Some(name) = name_attr {
        if name != derived {
            style.extra.insert("name".to_string(), Value::String(name));
        }
    }
    Some((key, style))
}

#[derive(Default)]
struct DerivedStyles {
    paragraph: usize,
    character: usize,
}

fn derive_style(
    styles: &mut BTreeMap<String, Style>,
    counter: &mut usize,
    kind: &str,
    mut style: Style,
    based_on: Option<&str>,
) -> String {
    let mut key;
    loop {
        *counter += 1;
        key = format!("{kind}/Inline-{counter}");
        if !styles.contains_key(&key) {
            break;
        }
    }
    if let Some(based_on) = based_on {
        style
            .extra
            .entry("based_on".to_string())
            .or_insert_with(|| Value::String(based_on.to_string()));
    }
    styles.insert(key.clone(), style);
    key
}

// ===========================================================================
// Stories
// ===========================================================================

struct ParsedStory {
    id: String,
    paras: Vec<Vec<Inline>>,
}

fn parse_story(
    bytes: &[u8],
    path: &str,
    fonts: &FontCatalog,
    styles: &mut BTreeMap<String, Style>,
    derived: &mut DerivedStyles,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedStory> {
    let document = parse_xml_part(bytes, path, diagnostics)?;
    let root = document.root()?;
    let story = match content_root(root, "Story") {
        Some(story) => story,
        None => {
            diagnose(
                diagnostics,
                "ARO-IDML-003",
                path,
                Some("Story"),
                format!("IDML story part `{path}` has no <Story> element"),
            );
            return None;
        }
    };
    let id = attr_string(&story, "Self").unwrap_or_else(|| {
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".xml");
        stem.to_string()
    });
    let mut paras = Vec::new();
    collect_story_paragraphs(
        &story,
        path,
        fonts,
        styles,
        derived,
        diagnostics,
        &mut paras,
    );
    Some(ParsedStory { id, paras })
}

fn collect_story_paragraphs(
    element: &Element<'_>,
    path: &str,
    fonts: &FontCatalog,
    styles: &mut BTreeMap<String, Style>,
    derived: &mut DerivedStyles,
    diagnostics: &mut Vec<Diagnostic>,
    paras: &mut Vec<Vec<Inline>>,
) {
    for child in element.children() {
        let name = local_name(child.name());
        match name {
            "ParagraphStyleRange" => {
                let inlines = parse_paragraph(&child, path, fonts, styles, derived, diagnostics);
                paras.push(inlines);
            }
            "StoryPreference" | "InCopyExportOption" | "Properties" => {}
            "XMLElement" | "HyperlinkTextSource" | "Change" => {
                collect_story_paragraphs(&child, path, fonts, styles, derived, diagnostics, paras);
            }
            other => unsupported_element(diagnostics, path, other),
        }
    }
}

fn parse_paragraph(
    element: &Element<'_>,
    path: &str,
    fonts: &FontCatalog,
    styles: &mut BTreeMap<String, Style>,
    derived: &mut DerivedStyles,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Inline> {
    let applied = attr_string(element, "AppliedParagraphStyle");
    let applied_key = applied.filter(|value| !is_default_style_ref("ParagraphStyle", value));

    let mut inline_style = parse_style_attributes(element, path, diagnostics);
    let properties = scan_properties(element);
    if inline_style.font.is_none() {
        inline_style.font = properties.font.or_else(|| fonts.resolve_element(element));
    }
    if inline_style.leading.is_none() {
        inline_style.leading = properties.leading.map(Length::Float);
    }
    let role = if inline_style != Style::default() {
        Some(derive_style(
            styles,
            &mut derived.paragraph,
            "ParagraphStyle",
            inline_style,
            applied_key.as_deref(),
        ))
    } else {
        applied_key
    };

    let mut inlines = Vec::new();
    collect_paragraph_runs(
        element,
        path,
        fonts,
        styles,
        derived,
        diagnostics,
        &mut inlines,
    );
    if let Some(role) = role {
        vec![Inline::Span(Span {
            id: None,
            role,
            inlines,
        })]
    } else {
        inlines
    }
}

fn collect_paragraph_runs(
    element: &Element<'_>,
    path: &str,
    fonts: &FontCatalog,
    styles: &mut BTreeMap<String, Style>,
    derived: &mut DerivedStyles,
    diagnostics: &mut Vec<Diagnostic>,
    out: &mut Vec<Inline>,
) {
    for child in element.children() {
        let name = local_name(child.name());
        match name {
            "CharacterStyleRange" => {
                if let Some(inline) = parse_run(&child, path, fonts, styles, derived, diagnostics) {
                    out.push(inline);
                }
            }
            "XMLElement" | "HyperlinkTextSource" | "Change" => {
                collect_paragraph_runs(&child, path, fonts, styles, derived, diagnostics, out);
            }
            "Properties" => {}
            other => unsupported_element(diagnostics, path, other),
        }
    }
}

fn parse_run(
    element: &Element<'_>,
    path: &str,
    fonts: &FontCatalog,
    styles: &mut BTreeMap<String, Style>,
    derived: &mut DerivedStyles,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Inline> {
    let applied = attr_string(element, "AppliedCharacterStyle");
    let applied_key = applied.filter(|value| !is_default_style_ref("CharacterStyle", value));

    let mut inline_style = parse_style_attributes(element, path, diagnostics);
    let properties = scan_properties(element);
    if inline_style.font.is_none() {
        inline_style.font = properties.font.or_else(|| fonts.resolve_element(element));
    }
    if inline_style.leading.is_none() {
        inline_style.leading = properties.leading.map(Length::Float);
    }
    let role = if inline_style != Style::default() {
        Some(derive_style(
            styles,
            &mut derived.character,
            "CharacterStyle",
            inline_style,
            applied_key.as_deref(),
        ))
    } else {
        applied_key
    };

    let mut text = String::new();
    collect_run_text(element, path, diagnostics, &mut text);
    if text.is_empty() {
        return None;
    }
    match role {
        Some(role) => Some(Inline::Span(Span {
            id: None,
            role,
            inlines: vec![Inline::Text(TextInline { text })],
        })),
        None => Some(Inline::Text(TextInline { text })),
    }
}

fn collect_run_text(
    element: &Element<'_>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
    text: &mut String,
) {
    for child in element.children() {
        match local_name(child.name()) {
            "Content" => {
                if let Some(value) = child.text() {
                    text.push_str(value);
                }
            }
            "Br" => text.push('\n'),
            "Properties" => {}
            "XMLElement" | "HyperlinkTextSource" | "Change" => {
                collect_run_text(&child, path, diagnostics, text);
            }
            other => unsupported_element(diagnostics, path, other),
        }
    }
}

fn unsupported_element(diagnostics: &mut Vec<Diagnostic>, path: &str, name: &str) {
    diagnose(
        diagnostics,
        "ARO-IDML-002",
        path,
        Some(name),
        format!("unsupported IDML element <{name}>; skipped"),
    );
}

// ===========================================================================
// Spreads
// ===========================================================================

#[derive(Clone, Copy, Default)]
struct EdgeMargins {
    top: f64,
    right: f64,
    bottom: f64,
    left: f64,
}

struct ParsedPage {
    self_id: Option<String>,
    applied_master: Option<String>,
    bounds: Option<[f64; 4]>,
    margins: Option<EdgeMargins>,
    columns: Option<Columns>,
}

struct FrameInfo {
    id: Option<String>,
    parent_story: Option<String>,
    previous: Option<String>,
    next: Option<String>,
    bounds: Option<[f64; 4]>,
}

#[derive(Default)]
struct ParsedSpread {
    self_id: Option<String>,
    pages: Vec<ParsedPage>,
    margins: Option<EdgeMargins>,
    columns: Option<Columns>,
    frames: Vec<FrameInfo>,
}

fn parse_spread(
    bytes: &[u8],
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedSpread> {
    let document = parse_xml_part(bytes, path, diagnostics)?;
    let root = document.root()?;
    let spread = content_root(root, "Spread")?;
    let mut parsed = ParsedSpread {
        self_id: attr_string(&spread, "Self"),
        ..ParsedSpread::default()
    };
    for child in spread.children() {
        match local_name(child.name()) {
            "Page" => {
                if let Some(page) = parse_page(&child, path, diagnostics) {
                    parsed.pages.push(page);
                }
            }
            "TextFrame" => parsed
                .frames
                .push(parse_text_frame(&child, path, diagnostics)),
            "MarginPreference" => {
                let (margins, columns) = parse_margin_preference(&child, path, diagnostics);
                if parsed.margins.is_none() {
                    parsed.margins = Some(margins);
                }
                if parsed.columns.is_none() {
                    parsed.columns = columns;
                }
            }
            name if is_ignored_spread_element(name) => {}
            other => unsupported_element(diagnostics, path, other),
        }
    }
    Some(parsed)
}

fn is_ignored_spread_element(name: &str) -> bool {
    matches!(
        name,
        "FlattenerPreference"
            | "Properties"
            | "SpreadPreference"
            | "Guide"
            | "Rectangle"
            | "Oval"
            | "Polygon"
            | "GraphicLine"
            | "Group"
            | "Image"
            | "PDF"
            | "EPSText"
            | "Button"
            | "Movie"
            | "Sound"
            | "TextWrapPreference"
    )
}

fn parse_page(
    element: &Element<'_>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedPage> {
    let bounds = match attr_value(element, "GeometricBounds") {
        Some(raw) => match parse_bounds(raw) {
            Some(bounds) => Some(bounds),
            None => {
                diagnose_bad_value(diagnostics, path, element, "GeometricBounds", raw);
                None
            }
        },
        None => None,
    };
    let mut page = ParsedPage {
        self_id: attr_string(element, "Self"),
        applied_master: attr_string(element, "AppliedMaster")
            .filter(|value| !value.is_empty() && value != "n"),
        bounds,
        margins: None,
        columns: None,
    };
    for child in element.children() {
        match local_name(child.name()) {
            "MarginPreference" => {
                let (margins, columns) = parse_margin_preference(&child, path, diagnostics);
                if page.margins.is_none() {
                    page.margins = Some(margins);
                }
                if page.columns.is_none() {
                    page.columns = columns;
                }
            }
            "Properties" | "GridDataInformation" => {}
            other => unsupported_element(diagnostics, path, other),
        }
    }
    Some(page)
}

fn parse_text_frame(
    element: &Element<'_>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> FrameInfo {
    let bounds = match attr_value(element, "GeometricBounds") {
        Some(raw) => match parse_bounds(raw) {
            Some(bounds) => Some(bounds),
            None => {
                diagnose_bad_value(diagnostics, path, element, "GeometricBounds", raw);
                None
            }
        },
        None => None,
    };
    let link =
        |name: &str| attr_string(element, name).filter(|value| !value.is_empty() && value != "n");
    FrameInfo {
        id: attr_string(element, "Self"),
        parent_story: link("ParentStory"),
        previous: link("PreviousTextFrame"),
        next: link("NextTextFrame"),
        bounds,
    }
}

fn parse_margin_preference(
    element: &Element<'_>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> (EdgeMargins, Option<Columns>) {
    let margins = EdgeMargins {
        top: attr_f64(element, "Top", path, diagnostics).unwrap_or(0.0),
        right: attr_f64(element, "Right", path, diagnostics).unwrap_or(0.0),
        bottom: attr_f64(element, "Bottom", path, diagnostics).unwrap_or(0.0),
        left: attr_f64(element, "Left", path, diagnostics).unwrap_or(0.0),
    };
    let count = match attr_value(element, "ColumnCount") {
        Some(raw) => match raw.parse::<u32>() {
            Ok(value) if value >= 1 => Some(value),
            _ => {
                diagnose_bad_value(diagnostics, path, element, "ColumnCount", raw);
                None
            }
        },
        None => None,
    };
    let gutter = attr_f64(element, "ColumnGutter", path, diagnostics);
    let columns = if count.is_some() || gutter.is_some() {
        Some(Columns {
            count: count.unwrap_or(1),
            gap: gutter.map(Length::Float),
            width: None,
            rule: None,
        })
    } else {
        None
    };
    (margins, columns)
}

#[derive(Clone, Copy)]
struct PageRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    bottom: f64,
    right: f64,
}

fn normalize_bounds(bounds: [f64; 4]) -> PageRect {
    let [top, left, bottom, right] = bounds;
    let y = top.min(bottom);
    let x = left.min(right);
    let height = (bottom - top).abs();
    let width = (right - left).abs();
    PageRect {
        x,
        y,
        width,
        height,
        bottom: y + height,
        right: x + width,
    }
}

fn margins_from_frame(page: PageRect, frame: [f64; 4]) -> EdgeMargins {
    let [top, left, bottom, right] = frame;
    EdgeMargins {
        top: (top - page.y).max(0.0),
        right: (page.right - right).max(0.0),
        bottom: (page.bottom - bottom).max(0.0),
        left: (left - page.x).max(0.0),
    }
}

fn page_master_key(page: &ParsedPage, spread_self: &Option<String>, ordinal: usize) -> String {
    if let Some(master) = &page.applied_master {
        return master.clone();
    }
    if let Some(spread) = spread_self {
        return spread.clone();
    }
    if let Some(self_id) = &page.self_id {
        return self_id.clone();
    }
    format!("page-{ordinal}")
}

fn resolve_story_order(
    spreads: &[ParsedSpread],
    stories: &[ParsedStory],
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<String> {
    let story_ids: BTreeSet<&str> = stories.iter().map(|story| story.id.as_str()).collect();
    let frame_ids: BTreeSet<&str> = spreads
        .iter()
        .flat_map(|spread| spread.frames.iter())
        .filter_map(|frame| frame.id.as_deref())
        .collect();

    for spread in spreads {
        for frame in &spread.frames {
            for link in [&frame.previous, &frame.next].into_iter().flatten() {
                if !frame_ids.contains(link.as_str()) {
                    diagnose(
                        diagnostics,
                        "ARO-IDML-004",
                        "Spreads/",
                        Some("TextFrame"),
                        format!("text frame reference `{link}` does not resolve to a frame"),
                    );
                }
            }
            if let Some(story) = &frame.parent_story {
                if !story_ids.contains(story.as_str()) {
                    diagnose(
                        diagnostics,
                        "ARO-IDML-004",
                        "Spreads/",
                        Some("TextFrame"),
                        format!("text frame ParentStory `{story}` does not resolve to a story"),
                    );
                }
            }
        }
    }

    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    for spread in spreads {
        for frame in &spread.frames {
            if frame.previous.is_some() {
                continue;
            }
            if let Some(story) = &frame.parent_story {
                if story_ids.contains(story.as_str()) && seen.insert(story.clone()) {
                    order.push(story.clone());
                }
            }
        }
    }
    for story in stories {
        if seen.insert(story.id.clone()) {
            order.push(story.id.clone());
        }
    }
    order
}

// ===========================================================================
// Export
// ===========================================================================

mod exporter {
    use super::*;

    pub(super) fn export(content: &Content, spec: &LayoutSpec) -> Result<Vec<u8>> {
        let paragraphs = collect_paragraphs(&content.body);
        let styles = spec.styles.clone().unwrap_or_default();
        let mut paragraph_used: BTreeSet<String> = BTreeSet::new();
        let mut character_used: BTreeSet<String> = BTreeSet::new();
        for inlines in &paragraphs {
            let (para_style, inner) = split_paragraph_style(inlines, &styles);
            if let Some(role) = para_style {
                paragraph_used.insert(role.to_string());
            }
            let mut runs = Vec::new();
            collect_runs(inner, None, &mut runs);
            for (style, _) in &runs {
                if let Some(role) = style {
                    character_used.insert((*role).to_string());
                }
            }
        }

        let (width, height) = first_page_size(spec);
        let stories = stories_xml(&paragraphs, &styles);
        let styles_part = styles_xml(&styles, &paragraph_used, &character_used);
        let fonts_part = fonts_xml(&styles);
        let designmap = designmap_xml(content, spec, width, height);
        let preferences = preferences_xml(content, width, height);
        let spreads = spreads_xml(spec);

        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        entries.insert(
            "META-INF/container.xml".to_string(),
            container_xml().into_bytes(),
        );
        entries.insert("designmap.xml".to_string(), designmap.into_bytes());
        entries.insert("Resources/Styles.xml".to_string(), styles_part.into_bytes());
        entries.insert("Resources/Fonts.xml".to_string(), fonts_part.into_bytes());
        entries.insert(
            "Resources/Preferences.xml".to_string(),
            preferences.into_bytes(),
        );
        entries.insert("Stories/Story_u1.xml".to_string(), stories.into_bytes());
        for (index, spread) in spreads.into_iter().enumerate() {
            entries.insert(
                format!("Spreads/Spread_s{}.xml", index + 1),
                spread.into_bytes(),
            );
        }

        let mut ordered: Vec<(String, Vec<u8>)> = Vec::with_capacity(entries.len() + 1);
        ordered.push(("mimetype".to_string(), IDML_MIMETYPE.as_bytes().to_vec()));
        for (name, data) in entries {
            if name == "mimetype" {
                continue;
            }
            ordered.push((name, data));
        }
        write_zip(&ordered)
    }

    fn collect_paragraphs(blocks: &[Block]) -> Vec<&[Inline]> {
        let mut out = Vec::new();
        collect_blocks(blocks, &mut out);
        out
    }

    fn collect_blocks<'a>(blocks: &'a [Block], out: &mut Vec<&'a [Inline]>) {
        for block in blocks {
            match block {
                Block::Para(para) => out.push(&para.inlines),
                Block::Section(section) => {
                    if !section.title.is_empty() {
                        out.push(&section.title);
                    }
                    collect_blocks(&section.blocks, out);
                }
                Block::List(list) => {
                    for item in &list.items {
                        if let Some(inlines) = &item.inlines {
                            out.push(inlines);
                        }
                        if let Some(blocks) = &item.blocks {
                            collect_blocks(blocks, out);
                        }
                    }
                }
                Block::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            if let Some(inlines) = &cell.inlines {
                                out.push(inlines);
                            }
                            if let Some(blocks) = &cell.blocks {
                                collect_blocks(blocks, out);
                            }
                        }
                    }
                }
                Block::Figure(figure) => {
                    if let Some(caption) = &figure.caption {
                        if !caption.is_empty() {
                            out.push(caption);
                        }
                    }
                }
                Block::Note(note) => collect_blocks(&note.blocks, out),
                Block::Example(example) => collect_blocks(&example.blocks, out),
                Block::Definition(definition) => {
                    if !definition.term.is_empty() {
                        out.push(&definition.term);
                    }
                    collect_blocks(&definition.blocks, out);
                }
                Block::VerseLine(line) => out.push(&line.inlines),
                Block::Stanza(stanza) => collect_blocks(&stanza.blocks, out),
                Block::TextBlock(text_block) => out.push(&text_block.inlines),
                Block::Part(part) => {
                    if let Some(blocks) = &part.blocks {
                        collect_blocks(blocks, out);
                    }
                }
                Block::Formula(_) | Block::Construct(_) => {}
            }
        }
    }

    /// Split an optional leading paragraph-style span (`ParagraphStyle/…`
    /// role, or a resolved non-character style key) from the paragraph's runs.
    fn split_paragraph_style<'a>(
        inlines: &'a [Inline],
        styles: &BTreeMap<String, Style>,
    ) -> (Option<&'a str>, &'a [Inline]) {
        if inlines.len() == 1 {
            if let Inline::Span(span) = &inlines[0] {
                let role = span.role.as_str();
                let paragraph_like = role.starts_with("ParagraphStyle/")
                    || (!role.starts_with("CharacterStyle/") && styles.contains_key(role));
                if paragraph_like {
                    if is_default_style_ref("ParagraphStyle", role) {
                        return (None, &span.inlines);
                    }
                    return (Some(role), &span.inlines);
                }
            }
        }
        (None, inlines)
    }

    fn collect_runs<'a>(
        inlines: &'a [Inline],
        style: Option<&'a str>,
        out: &mut Vec<(Option<&'a str>, String)>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(text) => {
                    if !text.text.is_empty() {
                        out.push((style, text.text.clone()));
                    }
                }
                Inline::Span(span) => {
                    let next = Some(span.role.as_str());
                    if span
                        .inlines
                        .iter()
                        .all(|inner| matches!(inner, Inline::Text(_)))
                    {
                        let text = inlines_plain_text(&span.inlines);
                        if !text.is_empty() {
                            out.push((next, text));
                        }
                    } else {
                        collect_runs(&span.inlines, next, out);
                    }
                }
                Inline::Link(link) => collect_runs(&link.inlines, style, out),
                Inline::Ruby(ruby) => collect_runs(&ruby.base, style, out),
                other => {
                    let text = inlines_plain_text(std::slice::from_ref(other));
                    if !text.is_empty() {
                        out.push((style, text));
                    }
                }
            }
        }
    }

    fn stories_xml(paragraphs: &[&[Inline]], styles: &BTreeMap<String, Style>) -> String {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<idPkg:Story xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\">\n\
  <Story Self=\"u1\" StoryTitle=\"$ID/\">\n\
    <StoryPreference FrameType=\"TextFrameType\" StoryOrientation=\"Horizontal\" StoryDirection=\"LeftToRightDirection\"/>\n",
        );
        for inlines in paragraphs {
            let (para_style, inner) = split_paragraph_style(inlines, styles);
            let applied = match para_style {
                Some(style) => Some(style.to_string()),
                None if styles.contains_key(DEFAULT_PARAGRAPH_STYLE) => {
                    Some(DEFAULT_PARAGRAPH_STYLE.to_string())
                }
                None => None,
            };
            xml.push_str("    <ParagraphStyleRange");
            if let Some(applied) = applied {
                xml.push_str(&format!(
                    " AppliedParagraphStyle=\"{}\"",
                    xml_escape(&applied)
                ));
            }
            xml.push_str(">\n");
            let mut runs = Vec::new();
            collect_runs(inner, None, &mut runs);
            for (style, text) in runs {
                xml.push_str("      <CharacterStyleRange");
                if let Some(style) = style {
                    xml.push_str(&format!(" AppliedCharacterStyle=\"{}\"", xml_escape(style)));
                }
                xml.push('>');
                write_run_text(&mut xml, &text);
                xml.push_str("</CharacterStyleRange>\n");
            }
            xml.push_str("    </ParagraphStyleRange>\n");
        }
        xml.push_str("  </Story>\n</idPkg:Story>\n");
        xml
    }

    fn write_run_text(xml: &mut String, text: &str) {
        let mut first = true;
        for segment in text.split('\n') {
            if !first {
                xml.push_str("<Br/>");
            }
            if !segment.is_empty() {
                xml.push_str("<Content>");
                xml.push_str(&xml_escape(segment));
                xml.push_str("</Content>");
            }
            first = false;
        }
    }

    fn styles_xml(
        styles: &BTreeMap<String, Style>,
        paragraph_used: &BTreeSet<String>,
        character_used: &BTreeSet<String>,
    ) -> String {
        let mut paragraph = String::new();
        let mut character = String::new();
        for (key, style) in styles {
            let is_character = if key.starts_with("CharacterStyle/") {
                true
            } else if key.starts_with("ParagraphStyle/") {
                false
            } else {
                character_used.contains(key) && !paragraph_used.contains(key)
            };
            let element = if is_character {
                "CharacterStyle"
            } else {
                "ParagraphStyle"
            };
            let name = style
                .extra
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let prefix = format!("{element}/");
                    key.strip_prefix(&prefix).unwrap_or(key).to_string()
                });
            let mut xml = String::new();
            xml.push_str(&format!(
                "    <{element} Self=\"{}\" Name=\"{}\"",
                xml_escape(key),
                xml_escape(&name)
            ));
            write_style_attributes(&mut xml, style);
            let mut properties = String::new();
            if let Some(based_on) = style.extra.get("based_on").and_then(Value::as_str) {
                properties.push_str(&format!(
                    "        <BasedOn type=\"string\">{}</BasedOn>\n",
                    xml_escape(based_on)
                ));
            }
            if let Some(font) = &style.font {
                if !font.is_empty() {
                    properties.push_str(&format!(
                        "        <AppliedFont type=\"string\">{}</AppliedFont>\n",
                        xml_escape(font)
                    ));
                }
            }
            if let Some(leading) = style.leading.as_ref().and_then(length_to_pt) {
                properties.push_str(&format!(
                    "        <Leading type=\"unit\">{}</Leading>\n",
                    format_number(leading)
                ));
            }
            if properties.is_empty() {
                xml.push_str("/>\n");
            } else {
                xml.push_str(">\n      <Properties>\n");
                xml.push_str(&properties);
                xml.push_str(&format!("      </Properties>\n    </{element}>\n"));
            }
            if is_character {
                character.push_str(&xml);
            } else {
                paragraph.push_str(&xml);
            }
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<idPkg:Styles xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\">\n\
  <RootParagraphStyleGroup Self=\"g1\">\n\
{paragraph}\
  </RootParagraphStyleGroup>\n\
  <RootCharacterStyleGroup Self=\"g2\">\n\
{character}\
  </RootCharacterStyleGroup>\n\
</idPkg:Styles>\n"
        )
    }

    fn write_style_attributes(xml: &mut String, style: &Style) {
        if let Some(size) = style.size.as_ref().and_then(length_to_pt) {
            push_attr(xml, "PointSize", &format_number(size));
        }
        if let Some(color) = &style.color {
            push_attr(xml, "FillColor", color);
        }
        if let Some(alignment) = style.align {
            let value = match alignment {
                Alignment::Left | Alignment::Start => Some("LeftAlign"),
                Alignment::Right | Alignment::End => Some("RightAlign"),
                Alignment::Center => Some("CenterAlign"),
                Alignment::Justify => Some("FullyJustified"),
                Alignment::Top | Alignment::Bottom => None,
            };
            if let Some(value) = value {
                push_attr(xml, "Justification", value);
            }
        }
        if let Some(value) = font_style_value(style) {
            push_attr(xml, "FontStyle", &value);
        }
        if style.decoration == Some(DecorationKind::Underline) {
            push_attr(xml, "Underline", "true");
        }
        match &style.indent {
            Some(Indent::Length(length)) => {
                if let Some(value) = length_to_pt(length) {
                    push_attr(xml, "LeftIndent", &format_number(value));
                }
            }
            Some(Indent::Structured(map)) => {
                for (key, attribute) in [
                    ("left", "LeftIndent"),
                    ("right", "RightIndent"),
                    ("first_line", "FirstLineIndent"),
                ] {
                    if let Some(value) = map.get(key).and_then(Value::as_f64) {
                        push_attr(xml, attribute, &format_number(value));
                    }
                }
            }
            None => {}
        }
        if let Some(space) = &style.space {
            if let Some(value) = space.before.as_ref().and_then(length_to_pt) {
                push_attr(xml, "SpaceBefore", &format_number(value));
            }
            if let Some(value) = space.after.as_ref().and_then(length_to_pt) {
                push_attr(xml, "SpaceAfter", &format_number(value));
            }
        }
        if let Some(keep) = &style.keep {
            if let Some(value) = keep.with_next {
                push_attr(xml, "KeepWithNext", if value { "true" } else { "false" });
            }
            if let Some(value) = keep.together {
                push_attr(
                    xml,
                    "KeepAllLinesTogether",
                    if value { "true" } else { "false" },
                );
            }
        }
        if let Some(breaks) = &style.breaks {
            if let Some(before) = breaks.before {
                let value = match before {
                    BreakValue::Page => Some("NextPage"),
                    BreakValue::Column => Some("NextColumn"),
                    BreakValue::Region => Some("NextFrame"),
                    BreakValue::Auto | BreakValue::Avoid => None,
                };
                if let Some(value) = value {
                    push_attr(xml, "StartParagraph", value);
                }
            }
        }
    }

    fn push_attr(xml: &mut String, name: &str, value: &str) {
        xml.push_str(&format!(" {name}=\"{}\"", xml_escape(value)));
    }

    fn font_style_value(style: &Style) -> Option<String> {
        let bold = match &style.font_weight {
            Some(FontWeight::Name(name)) => name.eq_ignore_ascii_case("bold"),
            Some(FontWeight::Number(weight)) => *weight >= 600.0,
            None => false,
        };
        let value = match (style.font_style, bold) {
            (Some(FontStyle::Italic), true) => "Bold Italic",
            (Some(FontStyle::Italic), false) => "Italic",
            (Some(FontStyle::Oblique), true) => "Bold Oblique",
            (Some(FontStyle::Oblique), false) => "Oblique",
            (Some(FontStyle::Normal), true) => "Bold",
            (Some(FontStyle::Normal), false) => "Regular",
            (None, true) => "Bold",
            (None, false) => return None,
        };
        Some(value.to_string())
    }

    fn fonts_xml(styles: &BTreeMap<String, Style>) -> String {
        let mut families: BTreeSet<String> = BTreeSet::new();
        for style in styles.values() {
            if let Some(font) = &style.font {
                let font = font.trim();
                if !font.is_empty() {
                    families.insert(font.to_string());
                }
            }
        }
        let mut body = String::new();
        for (index, family) in families.iter().enumerate() {
            let ordinal = index + 1;
            body.push_str(&format!(
                "  <FontFamily Self=\"FontFamily-{ordinal}\" Name=\"{escaped}\">\n",
                escaped = xml_escape(family)
            ));
            body.push_str(&format!(
                "    <Font Self=\"Font-{ordinal}\" FontFamily=\"{escaped}\" Name=\"{escaped} Regular\" PostScriptName=\"{escaped}-Regular\" FontStyleName=\"Regular\" FontType=\"OpenTypeCFF\" Status=\"Installed\"/>\n",
                escaped = xml_escape(family)
            ));
            body.push_str("  </FontFamily>\n");
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<idPkg:Fonts xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\">\n\
{body}</idPkg:Fonts>\n"
        )
    }

    fn designmap_xml(content: &Content, spec: &LayoutSpec, width: f64, height: f64) -> String {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Document xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\" Self=\"d\" StoryList=\"u1\"",
        );
        if let Some(title) = content.meta.title.as_deref() {
            push_attr(&mut xml, "Name", title);
        }
        if let Some(lang) = content.meta.lang.as_deref() {
            push_attr(&mut xml, "Language", lang);
        }
        xml.push_str(">\n");
        xml.push_str("  <idPkg:Styles src=\"Resources/Styles.xml\"/>\n");
        xml.push_str("  <idPkg:Fonts src=\"Resources/Fonts.xml\"/>\n");
        xml.push_str("  <idPkg:Preferences src=\"Resources/Preferences.xml\"/>\n");
        let default_layer;
        let layers: &[Layer] = match &spec.layers {
            Some(layers) if !layers.is_empty() => layers,
            _ => {
                default_layer = [Layer {
                    id: "layer-1".to_string(),
                    name: Some("Layer 1".to_string()),
                    default: None,
                    conditions: None,
                }];
                &default_layer
            }
        };
        for layer in layers {
            let name = layer.name.clone().unwrap_or_else(|| layer.id.clone());
            xml.push_str(&format!(
                "  <Layer Self=\"{}\" Name=\"{}\" Visible=\"true\" Locked=\"false\"",
                xml_escape(&layer.id),
                xml_escape(&name)
            ));
            if let Some(default) = layer.default {
                xml.push_str(&format!(" Default=\"{default}\""));
            }
            xml.push_str("/>\n");
        }
        xml.push_str(&format!(
            "  <DocumentPreference PageWidth=\"{}\" PageHeight=\"{}\" PagesPerDocument=\"1\" FacingPages=\"false\" PageOrientation=\"{}\"",
            format_number(width),
            format_number(height),
            orientation(width, height)
        ));
        if let Some(lang) = content.meta.lang.as_deref() {
            push_attr(&mut xml, "Language", lang);
        }
        xml.push_str("/>\n");
        let spread_count = spec.page_masters.len().max(1);
        for index in 1..=spread_count {
            xml.push_str(&format!(
                "  <idPkg:Spread src=\"Spreads/Spread_s{index}.xml\"/>\n"
            ));
        }
        xml.push_str("  <idPkg:Story src=\"Stories/Story_u1.xml\"/>\n");
        xml.push_str("</Document>\n");
        xml
    }

    fn preferences_xml(content: &Content, width: f64, height: f64) -> String {
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<idPkg:Preferences xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\">\n  <DocumentPreference",
        );
        xml.push_str(&format!(
            " PageWidth=\"{}\" PageHeight=\"{}\" PagesPerDocument=\"1\" FacingPages=\"false\" PageOrientation=\"{}\"",
            format_number(width),
            format_number(height),
            orientation(width, height)
        ));
        if let Some(lang) = content.meta.lang.as_deref() {
            push_attr(&mut xml, "Language", lang);
        }
        xml.push_str("/>\n</idPkg:Preferences>\n");
        xml
    }

    fn orientation(width: f64, height: f64) -> &'static str {
        if height >= width {
            "Portrait"
        } else {
            "Landscape"
        }
    }

    fn container_xml() -> String {
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
  <rootfiles>\n\
    <rootfile full-path=\"designmap.xml\" media-type=\"application/vnd.adobe.indesign-idml-package+xml\"/>\n\
  </rootfiles>\n\
</container>\n"
            .to_string()
    }

    fn first_page_size(spec: &LayoutSpec) -> (f64, f64) {
        if let Some(master) = spec.page_masters.values().next() {
            let (width, height) = page_size_pt(&master.size);
            (
                positive_or(width, DEFAULT_PAGE_WIDTH),
                positive_or(height, DEFAULT_PAGE_HEIGHT),
            )
        } else {
            (DEFAULT_PAGE_WIDTH, DEFAULT_PAGE_HEIGHT)
        }
    }

    fn positive_or(value: f64, fallback: f64) -> f64 {
        if value.is_finite() && value > 0.0 {
            value
        } else {
            fallback
        }
    }

    fn margins_pt(margins: &Margins) -> (f64, f64, f64, f64) {
        let non_negative = |value: Option<f64>| value.unwrap_or(0.0).max(0.0);
        match margins {
            Margins::Single(length) => {
                let value = non_negative(length_to_pt(length));
                (value, value, value, value)
            }
            Margins::Edges(edges) => (
                non_negative(edges.top.as_ref().and_then(length_to_pt)),
                non_negative(
                    edges
                        .right
                        .as_ref()
                        .or(edges.end.as_ref())
                        .and_then(length_to_pt),
                ),
                non_negative(edges.bottom.as_ref().and_then(length_to_pt)),
                non_negative(
                    edges
                        .left
                        .as_ref()
                        .or(edges.start.as_ref())
                        .and_then(length_to_pt),
                ),
            ),
        }
    }

    fn default_page_master() -> PageMaster {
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
        PageMaster {
            size: PageSize::Custom(Size {
                width: DEFAULT_PAGE_WIDTH,
                height: DEFAULT_PAGE_HEIGHT,
            }),
            margins: Margins::Edges(BoxEdges {
                top: Some(Length::Float(0.0)),
                right: Some(Length::Float(0.0)),
                bottom: Some(Length::Float(0.0)),
                left: Some(Length::Float(0.0)),
                start: None,
                end: None,
            }),
            bleed: None,
            regions,
            columns: None,
            character_grid: None,
            furniture: None,
        }
    }

    fn spreads_xml(spec: &LayoutSpec) -> Vec<String> {
        let masters: Vec<(String, PageMaster)> = if spec.page_masters.is_empty() {
            vec![("page".to_string(), default_page_master())]
        } else {
            spec.page_masters
                .iter()
                .map(|(key, master)| (key.clone(), master.clone()))
                .collect()
        };
        let count = masters.len();
        let mut out = Vec::new();
        for (index, (key, master)) in masters.iter().enumerate() {
            let spread_id = format!("s{}", index + 1);
            let page_id = format!("p{}", index + 1);
            let frame_id = format!("tf{}", index + 1);
            let previous = if index == 0 {
                "n".to_string()
            } else {
                format!("tf{index}")
            };
            let next = if index + 1 == count {
                "n".to_string()
            } else {
                format!("tf{}", index + 2)
            };
            let (width, height) = page_size_pt(&master.size);
            let width = positive_or(width, DEFAULT_PAGE_WIDTH);
            let height = positive_or(height, DEFAULT_PAGE_HEIGHT);
            let (top, right, bottom, left) = margins_pt(&master.margins);
            let frame_top = top;
            let frame_left = left;
            let frame_bottom = (height - bottom).max(frame_top);
            let frame_right = (width - right).max(frame_left);
            let mut xml = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<idPkg:Spread xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"17.0\">\n",
            );
            xml.push_str(&format!(
                "  <Spread Self=\"{spread_id}\" PageCount=\"1\">\n"
            ));
            xml.push_str(&format!(
                "    <Page Self=\"{page_id}\" Name=\"{}\" GeometricBounds=\"0 0 {} {}\" AppliedMaster=\"{}\">\n",
                index + 1,
                format_number(height),
                format_number(width),
                xml_escape(key)
            ));
            xml.push_str(&format!(
                "      <MarginPreference Top=\"{}\" Bottom=\"{}\" Left=\"{}\" Right=\"{}\"",
                format_number(top),
                format_number(bottom),
                format_number(left),
                format_number(right)
            ));
            if let Some(columns) = &master.columns {
                xml.push_str(&format!(" ColumnCount=\"{}\"", columns.count));
                if let Some(gap) = columns.gap.as_ref().and_then(length_to_pt) {
                    xml.push_str(&format!(" ColumnGutter=\"{}\"", format_number(gap)));
                }
            }
            xml.push_str("/>\n    </Page>\n");
            xml.push_str(&format!(
                "    <TextFrame Self=\"{frame_id}\" ParentStory=\"u1\" PreviousTextFrame=\"{previous}\" NextTextFrame=\"{next}\" ContentType=\"TextType\" GeometricBounds=\"{} {} {} {}\"/>\n",
                format_number(frame_top),
                format_number(frame_left),
                format_number(frame_bottom),
                format_number(frame_right)
            ));
            xml.push_str("  </Spread>\n</idPkg:Spread>\n");
            out.push(xml);
        }
        out
    }
}
