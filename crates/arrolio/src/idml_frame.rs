//! IDML package ↔ typed [`FrameDocument`] mapping and frame-layout PDF
//! rendering.
//!
//! ZIP reads/writes go through omnizip ([`crate::zip`]); XML through
//! leptris. The importer is bounded by the ZIP limits in [`crate::zip`] and
//! [`MAX_IDML_PART_BYTES`]; unsupported or malformed parts produce typed
//! `ARO-IDML-*` diagnostics instead of panics.

use std::collections::{BTreeMap, BTreeSet};

use leptris::{Document as XmlDocument, Element};

use crate::common::{Point, Rect};
use crate::diagnostics::Diagnostic;
use crate::error::{ModelError, Result};
use crate::frame_document::{
    Affine, CellStyle, CharacterStyle, Color, Condition, DocumentMetadata, DocumentPreferences,
    FrameDocument, Gradient, GradientKind, GradientStop, Inline, Layer, Leading, ListSpec, Note,
    NoteKind, NoteRef, ObjectStyle, Page, PageItem, PageMargins, Paragraph, ParagraphStyle,
    PathGeometry, PathSegment, Spread, Story, StrokeAlignment, Swatch, TabAlign, TabStop, Table,
    TableCell, TableRow, TableRowType, TextAlign, TextWrap, VerticalJustification, WrapMode,
    WrapSide,
};
use crate::idml::{
    attr_string, attr_value, content_root, diagnose, format_number, local_name, parse_bool,
    parse_number, parse_xml_part, sanitize_id, xml_escape, IDML_MIMETYPE,
};
use crate::zip::{read_zip, write_zip};

/// Maximum XML part size accepted by the frame IDML importer (64 MiB).
pub const MAX_IDML_PART_BYTES: usize = 64 * 1024 * 1024;

/// Parsed IDML frame document plus typed mapping diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct IdmlFrameDocument {
    pub frame_document: FrameDocument,
    pub diagnostics: Vec<Diagnostic>,
}

/// Result of rendering an IDML package through the frame layout pipeline.
#[derive(Debug, Clone)]
pub struct IdmlFrameRender {
    pub bytes: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
    pub frame_document: FrameDocument,
    pub psm: crate::psm::LayoutDocument,
    pub pps: Vec<crate::pps::PagePresentation>,
}

struct IdAllocator {
    used: BTreeSet<String>,
    counters: BTreeMap<String, u32>,
}

impl IdAllocator {
    fn new() -> Self {
        Self {
            used: BTreeSet::new(),
            counters: BTreeMap::new(),
        }
    }

    fn assign(&mut self, raw: Option<&str>, prefix: &str) -> String {
        let candidate = raw
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.next(prefix));
        if self.used.insert(candidate.clone()) {
            return candidate;
        }
        let mut suffix = 2u32;
        loop {
            let unique = format!("{candidate}-{suffix}");
            if self.used.insert(unique.clone()) {
                return unique;
            }
            suffix += 1;
        }
    }

    fn next(&mut self, prefix: &str) -> String {
        let counter = self.counters.entry(prefix.to_string()).or_insert(0);
        loop {
            *counter += 1;
            let candidate = format!("{prefix}-{}", *counter);
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

fn warn(diagnostics: &mut Vec<Diagnostic>, path: &str, node: Option<&str>, message: String) {
    diagnose(diagnostics, "ARO-IDML-002", path, node, message);
}

fn bad_value(diagnostics: &mut Vec<Diagnostic>, path: &str, node: &str, message: String) {
    diagnose(diagnostics, "ARO-IDML-003", path, Some(node), message);
}

fn parse_part(
    entries: &BTreeMap<String, Vec<u8>>,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<XmlDocument> {
    let bytes = entries.get(path)?;
    if bytes.len() > MAX_IDML_PART_BYTES {
        diagnose(
            diagnostics,
            "ARO-IDML-006",
            path,
            None,
            format!(
                "IDML part `{path}` is {} bytes (limit {MAX_IDML_PART_BYTES})",
                bytes.len()
            ),
        );
        return None;
    }
    parse_xml_part(bytes, path, diagnostics)
}

/// Parses an IDML package into a typed [`FrameDocument`].
pub fn parse_idml_frame(bytes: &[u8]) -> Result<IdmlFrameDocument> {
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
    let mut ids = IdAllocator::new();
    let designmap_path = designmap_path(&entries);
    let designmap_doc =
        parse_part(&entries, &designmap_path, &mut diagnostics).ok_or_else(|| {
            ModelError::Validation(format!(
                "IDML package is missing or unreadable `{designmap_path}`"
            ))
        })?;
    let designmap_root = designmap_doc
        .root()
        .ok_or_else(|| ModelError::Validation("IDML designmap has no root element".to_string()))?;
    let document = content_root(designmap_root, "Document").unwrap_or(designmap_root);

    let mut spread_paths = Vec::new();
    let mut story_paths = Vec::new();
    let mut master_paths = Vec::new();
    let mut layers = Vec::new();
    let mut conditions = Vec::new();
    for child in document.children() {
        match local_name(child.name()) {
            "Layer" => layers.push(Layer {
                id: ids.assign(attr_value(&child, "Self"), "layer"),
                name: attr_string(&child, "Name").unwrap_or_else(|| "Layer".to_string()),
                visible: attr_bool(&child, "Visible").unwrap_or(true),
                locked: attr_bool(&child, "Locked").unwrap_or(false),
                printable: attr_bool(&child, "Printable").unwrap_or(true),
                conditions: Vec::new(),
            }),
            "Condition" => conditions.push(Condition {
                id: ids.assign(attr_value(&child, "Self"), "condition"),
                name: attr_string(&child, "Name").unwrap_or_else(|| "Condition".to_string()),
                visible: attr_bool(&child, "Visible").unwrap_or(true),
                printable: attr_bool(&child, "Printable").unwrap_or(true),
            }),
            "Spread" => {
                if let Some(src) = attr_string(&child, "src") {
                    spread_paths.push(src);
                }
            }
            "Story" => {
                if let Some(src) = attr_string(&child, "src") {
                    story_paths.push(src);
                }
            }
            "MasterSpread" => {
                if let Some(src) = attr_string(&child, "src") {
                    master_paths.push(src);
                }
            }
            _ => {}
        }
    }
    for (path, _) in &entries {
        if path.starts_with("Spreads/") && path.ends_with(".xml") && !spread_paths.contains(path) {
            spread_paths.push(path.clone());
        }
        if path.starts_with("MasterSpreads/")
            && path.ends_with(".xml")
            && !master_paths.contains(path)
        {
            master_paths.push(path.clone());
        }
        if path.starts_with("Stories/") && path.ends_with(".xml") && !story_paths.contains(path) {
            story_paths.push(path.clone());
        }
    }

    let title = attr_string(&document, "Name")
        .map(|name| name.trim_end_matches(".indd").trim().to_string())
        .filter(|value| !value.is_empty());
    let lang = attr_string(&document, "Language").filter(|value| !value.is_empty());
    let mut preferences = DocumentPreferences::default();
    if let Some(preferences_doc) =
        parse_part(&entries, "Resources/Preferences.xml", &mut diagnostics)
    {
        if let Some(root) = preferences_doc.root() {
            if let Some(pref) = find_first(&root, "DocumentPreference") {
                if let Some(width) = attr_f64(&pref, "PageWidth") {
                    preferences.page_width = width;
                }
                if let Some(height) = attr_f64(&pref, "PageHeight") {
                    preferences.page_height = height;
                }
                if let Some(facing) = attr_bool(&pref, "FacingPages") {
                    preferences.facing_pages = facing;
                }
            }
        }
    }

    let mut swatches = Vec::new();
    let mut swatch_ids = BTreeSet::new();
    let mut gradients = Vec::new();
    if let Some(graphic_doc) = parse_part(&entries, "Resources/Graphic.xml", &mut diagnostics) {
        if let Some(root) = graphic_doc.root() {
            collect_swatches(
                &root,
                "Resources/Graphic.xml",
                &mut ids,
                &mut swatches,
                &mut swatch_ids,
                &mut diagnostics,
            );
            collect_gradients(
                &root,
                "Resources/Graphic.xml",
                &mut ids,
                &swatches,
                &mut gradients,
                &mut diagnostics,
            );
        }
    }

    let mut parsed_styles = ParsedStyles::default();
    if let Some(styles_doc) = parse_part(&entries, "Resources/Styles.xml", &mut diagnostics) {
        if let Some(root) = styles_doc.root() {
            collect_styles(&root, &mut ids, &swatch_ids, &mut parsed_styles);
        }
    }
    let paragraphs_by_raw: BTreeMap<String, String> = parsed_styles
        .paragraphs
        .iter()
        .filter_map(|style| style.raw.clone().map(|raw| (raw, style.style.id.clone())))
        .collect();
    let characters_by_raw: BTreeMap<String, String> = parsed_styles
        .characters
        .iter()
        .filter_map(|style| style.raw.clone().map(|raw| (raw, style.style.id.clone())))
        .collect();
    let mut paragraph_styles = Vec::new();
    for entry in parsed_styles.paragraphs {
        let mut style = entry.style;
        if let Some(parent) = style.based_on.take() {
            style.based_on = paragraphs_by_raw.get(&parent).cloned();
        }
        paragraph_styles.push(style);
    }
    let mut character_styles = Vec::new();
    for entry in parsed_styles.characters {
        let mut style = entry.style;
        if let Some(parent) = style.based_on.take() {
            style.based_on = characters_by_raw.get(&parent).cloned();
        }
        character_styles.push(style);
    }
    let object_ids: BTreeSet<String> = parsed_styles
        .objects
        .iter()
        .map(|entry| entry.style.id.clone())
        .collect();
    let mut object_styles = Vec::new();
    for entry in parsed_styles.objects {
        let mut style = entry.style;
        if style
            .based_on
            .as_ref()
            .is_some_and(|parent| !object_ids.contains(parent))
        {
            style.based_on = None;
        }
        object_styles.push(style);
    }
    let cell_ids: BTreeSet<String> = parsed_styles
        .cells
        .iter()
        .map(|entry| entry.style.id.clone())
        .collect();
    let mut cell_styles = Vec::new();
    for entry in parsed_styles.cells {
        let mut style = entry.style;
        if style
            .based_on
            .as_ref()
            .is_some_and(|parent| !cell_ids.contains(parent))
        {
            style.based_on = None;
        }
        cell_styles.push(style);
    }
    let mut table_styles = Vec::new();
    for entry in parsed_styles.tables {
        let mut style = entry.style;
        for field in [
            &mut style.header_cell_style,
            &mut style.body_cell_style,
            &mut style.footer_cell_style,
        ] {
            if field
                .as_ref()
                .is_some_and(|reference| !cell_ids.contains(reference))
            {
                *field = None;
            }
        }
        table_styles.push(style);
    }

    let mut spreads = Vec::new();
    for path in &spread_paths {
        if let Some(doc) = parse_part(&entries, path, &mut diagnostics) {
            if let Some(spread) = parse_spread(
                &doc,
                path,
                &mut ids,
                &layers,
                &swatch_ids,
                false,
                &mut diagnostics,
            ) {
                spreads.push(spread);
            }
        }
    }
    let mut parent_spreads = Vec::new();
    for path in &master_paths {
        if let Some(doc) = parse_part(&entries, path, &mut diagnostics) {
            if let Some(spread) = parse_spread(
                &doc,
                path,
                &mut ids,
                &layers,
                &swatch_ids,
                true,
                &mut diagnostics,
            ) {
                if !spread.pages.is_empty() {
                    parent_spreads.push(spread);
                }
            }
        }
    }

    let mut stories = Vec::new();
    let mut story_ids = BTreeSet::new();
    for path in &story_paths {
        if let Some(doc) = parse_part(&entries, path, &mut diagnostics) {
            if let Some(story) = parse_story(
                &doc,
                path,
                &mut ids,
                &paragraphs_by_raw,
                &characters_by_raw,
                &mut diagnostics,
            ) {
                story_ids.insert(story.id.clone());
                stories.push(story);
            }
        }
    }

    // Drop references that do not resolve and enforce symmetric frame links.
    let pairs = link_pairs(&spreads, &parent_spreads);
    for spread in spreads.iter_mut().chain(parent_spreads.iter_mut()) {
        for item in &mut spread.items {
            clean_item_refs(item, &story_ids, &pairs, &mut diagnostics);
        }
    }

    let mut frame_document = FrameDocument::new();
    frame_document.metadata = DocumentMetadata {
        title,
        author: None,
        description: None,
        language: lang,
    };
    frame_document.preferences = preferences;
    frame_document.layers = layers;
    frame_document.conditions = conditions;
    frame_document.swatches = swatches;
    frame_document.gradients = gradients;
    frame_document.paragraph_styles = paragraph_styles;
    frame_document.character_styles = character_styles;
    frame_document.object_styles = object_styles;
    frame_document.table_styles = table_styles;
    frame_document.cell_styles = cell_styles;
    frame_document.parent_spreads = parent_spreads
        .into_iter()
        .map(ParsedSpread::into_parent)
        .collect();
    frame_document.spreads = spreads.into_iter().map(ParsedSpread::into_spread).collect();
    frame_document.stories = stories;
    if frame_document.spreads.is_empty() && frame_document.parent_spreads.is_empty() {
        warn(
            &mut diagnostics,
            "Spreads/",
            None,
            "IDML package contains no spread parts".to_string(),
        );
    }
    if frame_document.stories.is_empty() {
        warn(
            &mut diagnostics,
            "Stories/",
            None,
            "IDML package contains no story parts".to_string(),
        );
    }
    frame_document
        .validate()
        .map_err(|error| ModelError::Validation(format!("IDML frame model invalid: {error}")))?;
    Ok(IdmlFrameDocument {
        frame_document,
        diagnostics,
    })
}

fn collect_links(item: &PageItem, links: &mut BTreeMap<String, (Option<String>, Option<String>)>) {
    match item {
        PageItem::TextFrame {
            id,
            previous_frame,
            next_frame,
            ..
        } => {
            links.insert(id.clone(), (previous_frame.clone(), next_frame.clone()));
        }
        PageItem::Group { children, .. } => {
            for child in children {
                collect_links(child, links);
            }
        }
        _ => {}
    }
}

fn link_pairs(
    spreads: &[ParsedSpread],
    parents: &[ParsedSpread],
) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let mut map: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for spread in spreads.iter().chain(parents.iter()) {
        for item in &spread.items {
            collect_links(item, &mut map);
        }
    }
    let ids: Vec<String> = map.keys().cloned().collect();
    ids.into_iter()
        .map(|id| {
            let (prev, next) = map.get(&id).cloned().unwrap_or((None, None));
            let prev = prev.filter(|prev_id| {
                map.get(prev_id)
                    .is_some_and(|(_, other_next)| other_next.as_deref() == Some(&id))
            });
            let next = next.filter(|next_id| {
                map.get(next_id)
                    .is_some_and(|(other_prev, _)| other_prev.as_deref() == Some(&id))
            });
            (id, (prev, next))
        })
        .collect()
}

fn clean_item_refs(
    item: &mut PageItem,
    story_ids: &BTreeSet<String>,
    links: &BTreeMap<String, (Option<String>, Option<String>)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match item {
        PageItem::TextFrame {
            id,
            story_id,
            previous_frame,
            next_frame,
            ..
        } => {
            if let Some(story) = story_id.clone() {
                if !story_ids.contains(&story) {
                    diagnose(
                        diagnostics,
                        "ARO-IDML-004",
                        "Spreads/",
                        Some("TextFrame"),
                        format!("frame `{id}` references unknown story `{story}`"),
                    );
                    *story_id = None;
                }
            }
            if let Some((prev, next)) = links.get(id) {
                *previous_frame = prev.clone();
                *next_frame = next.clone();
            } else {
                *previous_frame = None;
                *next_frame = None;
            }
        }
        PageItem::Group { children, .. } => {
            for child in children {
                clean_item_refs(child, story_ids, links, diagnostics);
            }
        }
        _ => {}
    }
}

fn designmap_path(entries: &BTreeMap<String, Vec<u8>>) -> String {
    if entries.contains_key("designmap.xml") {
        return "designmap.xml".to_string();
    }
    if let Some(bytes) = entries.get("META-INF/container.xml") {
        if let Ok(doc) = XmlDocument::parse(bytes) {
            if let Some(root) = doc.root() {
                if let Some(rootfile) = find_first(&root, "Rootfile") {
                    if let Some(path) = attr_string(&rootfile, "full-path") {
                        return path;
                    }
                }
            }
        }
    }
    entries
        .keys()
        .find(|key| key.ends_with("designmap.xml"))
        .cloned()
        .unwrap_or_else(|| "designmap.xml".to_string())
}

fn find_first<'doc>(element: &Element<'doc>, name: &str) -> Option<Element<'doc>> {
    for child in element.children() {
        if local_name(child.name()) == name {
            return Some(child);
        }
        if let Some(found) = find_first(&child, name) {
            return Some(found);
        }
    }
    None
}

fn attr_bool(element: &Element<'_>, name: &str) -> Option<bool> {
    attr_value(element, name).and_then(parse_bool)
}

fn attr_f64(element: &Element<'_>, name: &str) -> Option<f64> {
    attr_value(element, name).and_then(parse_number)
}

fn normalize_rect(bounds: [f64; 4]) -> Rect {
    let [top, left, bottom, right] = bounds;
    Rect {
        x: left.min(right),
        y: top.min(bottom),
        width: (right - left).abs(),
        height: (bottom - top).abs(),
    }
}

fn parse_transform(raw: &str) -> Affine {
    let values: Vec<f64> = raw
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .filter_map(parse_number)
        .collect();
    if values.len() == 6 && values.iter().all(|value| value.is_finite()) {
        Affine([
            values[0], values[1], values[2], values[3], values[4], values[5],
        ])
    } else {
        Affine::identity()
    }
}

fn parse_inset(raw: &str) -> Option<[f64; 4]> {
    let values: Vec<f64> = raw
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .filter_map(parse_number)
        .collect();
    match values.as_slice() {
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        [a] => Some([*a, *a, *a, *a]),
        _ => None,
    }
}

fn collect_swatches(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    swatches: &mut Vec<Swatch>,
    swatch_ids: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match local_name(element.name()) {
        "Color" => {
            let id = ids.assign(attr_value(element, "Self"), "color");
            let name = attr_string(element, "Name").unwrap_or_else(|| id.clone());
            let color = parse_color(element).unwrap_or_else(|| {
                bad_value(
                    diagnostics,
                    path,
                    "Color",
                    format!("Color `{name}` has unsupported ColorValue"),
                );
                Color::Gray { value: 0.0 }
            });
            if swatch_ids.insert(id.clone()) {
                swatches.push(Swatch { id, name, color });
            }
        }
        "Swatch" => {
            let id = ids.assign(attr_value(element, "Self"), "swatch");
            let name = attr_string(element, "Name").unwrap_or_else(|| id.clone());
            if swatch_ids.insert(id.clone()) {
                swatches.push(Swatch {
                    id,
                    name,
                    color: Color::None,
                });
            }
        }
        _ => {}
    }
    for child in element.children() {
        collect_swatches(&child, path, ids, swatches, swatch_ids, diagnostics);
    }
}

fn parse_color(element: &Element<'_>) -> Option<Color> {
    let raw = attr_value(element, "ColorValue")?;
    let values: Vec<f64> = raw
        .trim_matches(|c| c == '[' || c == ']')
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .filter_map(parse_number)
        .collect();
    let space = attr_string(element, "Space")
        .or_else(|| attr_string(element, "Model"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    match (space.as_str(), values.as_slice()) {
        ("cmyk", [c, m, y, k]) => Some(Color::Cmyk {
            c: c / 100.0,
            m: m / 100.0,
            y: y / 100.0,
            k: k / 100.0,
        }),
        ("rgb", [r, g, b]) => Some(Color::Rgb {
            r: r / 255.0,
            g: g / 255.0,
            b: b / 255.0,
        }),
        ("lab", [l, a, b]) => Some(Color::Lab {
            l: *l,
            a: *a,
            b: *b,
        }),
        (_, [value]) => Some(Color::Gray {
            value: value / 100.0,
        }),
        _ => None,
    }
}

fn collect_gradients(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    swatches: &[Swatch],
    gradients: &mut Vec<Gradient>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if local_name(element.name()) == "Gradient" {
        let id = ids.assign(attr_value(element, "Self"), "gradient");
        let name = attr_string(element, "Name").unwrap_or_else(|| id.clone());
        let kind = match attr_string(element, "Type").as_deref() {
            Some("Radial") => GradientKind::Radial,
            _ => GradientKind::Linear,
        };
        let mut stops = Vec::new();
        for child in element.children() {
            if local_name(child.name()) != "GradientStop" {
                continue;
            }
            let Some(color_id) = attr_string(&child, "StopColor") else {
                continue;
            };
            if !swatches.iter().any(|swatch| swatch.id == color_id) {
                continue;
            }
            let location = attr_f64(&child, "Location").unwrap_or(0.0) / 100.0;
            if (0.0..=1.0).contains(&location) {
                stops.push(GradientStop {
                    position: location,
                    color_id,
                    opacity: 1.0,
                });
            }
        }
        stops.sort_by(|a, b| {
            a.position
                .partial_cmp(&b.position)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if stops.len() >= 2 {
            gradients.push(Gradient {
                id,
                name,
                kind,
                stops,
            });
        } else {
            bad_value(
                diagnostics,
                path,
                "Gradient",
                format!("Gradient `{name}` has fewer than two stops"),
            );
        }
    }
    for child in element.children() {
        collect_gradients(&child, path, ids, swatches, gradients, diagnostics);
    }
}

#[derive(Default)]
struct StyleEntry<T> {
    raw: Option<String>,
    style: T,
}

#[derive(Default)]
struct ParsedStyles {
    paragraphs: Vec<StyleEntry<ParagraphStyle>>,
    characters: Vec<StyleEntry<CharacterStyle>>,
    objects: Vec<StyleEntry<ObjectStyle>>,
    tables: Vec<StyleEntry<crate::frame_document::TableStyle>>,
    cells: Vec<StyleEntry<CellStyle>>,
}

fn collect_styles(
    element: &Element<'_>,
    ids: &mut IdAllocator,
    swatch_ids: &BTreeSet<String>,
    styles: &mut ParsedStyles,
) {
    let kind = local_name(element.name());
    if matches!(
        kind,
        "ParagraphStyle" | "CharacterStyle" | "ObjectStyle" | "TableStyle" | "CellStyle"
    ) {
        let raw = attr_value(element, "Self").map(str::to_string);
        let id = ids.assign(raw.as_deref(), &kind.to_ascii_lowercase());
        let name = attr_string(element, "Name").unwrap_or_else(|| id.clone());
        let based_on = attr_string(element, "BasedOn").filter(|value| {
            !value.is_empty()
                && value != "$ID/NormalParagraphStyle"
                && value != "$ID/[No character style]"
                && value != "$ID/[None]"
        });
        let fill = attr_string(element, "FillColor").filter(|value| swatch_ids.contains(value));
        let stroke = attr_string(element, "StrokeColor").filter(|value| swatch_ids.contains(value));
        match kind {
            "ParagraphStyle" => {
                let leading = attr_value(element, "Leading").and_then(|raw| {
                    if raw.eq_ignore_ascii_case("auto") {
                        Some(Leading::Auto)
                    } else {
                        parse_number(raw).map(Leading::Fixed)
                    }
                });
                let mut tab_stops = Vec::new();
                if let Some(tabs) = find_first(element, "TabList") {
                    for tab in tabs.children() {
                        if local_name(tab.name()) == "ListItem" {
                            if let Some(position) = attr_f64(&tab, "Position") {
                                tab_stops.push(TabStop {
                                    position,
                                    align: map_tab_align(attr_value(&tab, "Alignment")),
                                    leader: attr_string(&tab, "Leader")
                                        .filter(|value| !value.is_empty()),
                                });
                            }
                        }
                    }
                }
                let list =
                    attr_string(element, "BulletsAndNumberingListType").map(|kind| ListSpec {
                        kind,
                        level: attr_f64(element, "NumberingLevel").unwrap_or(0.0).max(0.0) as u32,
                        marker_character: None,
                    });
                styles.paragraphs.push(StyleEntry {
                    raw,
                    style: ParagraphStyle {
                        id,
                        name,
                        based_on,
                        font_family: applied_font(element),
                        font_style: attr_string(element, "FontStyle"),
                        point_size: attr_f64(element, "PointSize").filter(|size| *size > 0.0),
                        leading,
                        justification: attr_value(element, "Justification")
                            .and_then(map_justification),
                        left_indent: attr_f64(element, "LeftIndent"),
                        right_indent: attr_f64(element, "RightIndent"),
                        first_line_indent: attr_f64(element, "FirstLineIndent"),
                        space_before: attr_f64(element, "SpaceBefore"),
                        space_after: attr_f64(element, "SpaceAfter"),
                        hyphenate: attr_bool(element, "Hyphenation"),
                        keep_with_next: attr_bool(element, "KeepWithNext"),
                        keep_all_lines_together: attr_bool(element, "KeepAllLinesTogether"),
                        align_to_baseline: attr_bool(element, "AlignToBaseline"),
                        fill_color: fill,
                        tab_stops,
                        list,
                    },
                });
            }
            "CharacterStyle" => styles.characters.push(StyleEntry {
                raw,
                style: CharacterStyle {
                    id,
                    name,
                    based_on,
                    font_family: applied_font(element),
                    font_style: attr_string(element, "FontStyle"),
                    point_size: attr_f64(element, "PointSize").filter(|size| *size > 0.0),
                    fill_color: fill,
                    underline: attr_bool(element, "Underline"),
                    strike_thru: attr_bool(element, "StrikeThru"),
                    tracking: attr_f64(element, "Tracking"),
                    baseline_shift: attr_f64(element, "BaselineShift"),
                    no_break: attr_bool(element, "NoBreak"),
                },
            }),
            "ObjectStyle" => styles.objects.push(StyleEntry {
                raw,
                style: ObjectStyle {
                    id,
                    name,
                    based_on,
                    fill_color: fill,
                    stroke_color: stroke,
                    stroke_weight: attr_f64(element, "StrokeWeight").filter(|w| *w >= 0.0),
                    stroke_alignment: attr_value(element, "EndStrokeAlignment")
                        .and_then(map_stroke_alignment),
                    opacity: attr_f64(element, "FillTint")
                        .map(|tint| (tint / 100.0).clamp(0.0, 1.0)),
                },
            }),
            "TableStyle" => styles.tables.push(StyleEntry {
                raw,
                style: crate::frame_document::TableStyle {
                    id,
                    name,
                    based_on,
                    header_cell_style: cell_style_ref(element, "HeaderRegionCellStyle"),
                    body_cell_style: cell_style_ref(element, "BodyRegionCellStyle"),
                    footer_cell_style: cell_style_ref(element, "FooterRegionCellStyle"),
                    border_stroke_color: stroke,
                    border_stroke_weight: attr_f64(element, "TopBorderStrokeWeight")
                        .filter(|w| *w >= 0.0),
                },
            }),
            "CellStyle" => styles.cells.push(StyleEntry {
                raw,
                style: CellStyle {
                    id,
                    name,
                    based_on,
                    fill_color: fill,
                    vertical_justification: attr_value(element, "VerticalJustification")
                        .and_then(map_vertical_justification),
                    insets: attr_f64(element, "TopInset").map(|top| {
                        [
                            top.max(0.0),
                            attr_f64(element, "RightInset").unwrap_or(0.0).max(0.0),
                            attr_f64(element, "BottomInset").unwrap_or(0.0).max(0.0),
                            attr_f64(element, "LeftInset").unwrap_or(0.0).max(0.0),
                        ]
                    }),
                },
            }),
            _ => {}
        }
        return;
    }
    for child in element.children() {
        collect_styles(&child, ids, swatch_ids, styles);
    }
}

fn applied_font(element: &Element<'_>) -> Option<String> {
    find_first(element, "AppliedFont")
        .and_then(|font| font.text().map(str::to_string))
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn cell_style_ref(element: &Element<'_>, name: &str) -> Option<String> {
    attr_string(element, name)
        .or_else(|| find_first(element, name).and_then(|child| child.text().map(str::to_string)))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn map_justification(raw: &str) -> Option<TextAlign> {
    match raw.trim() {
        "LeftAlign" => Some(TextAlign::Left),
        "CenterAlign" => Some(TextAlign::Center),
        "RightAlign" => Some(TextAlign::Right),
        "LeftJustified" => Some(TextAlign::LeftJustify),
        "FullyJustified" => Some(TextAlign::Justify),
        "CenterJustified" => Some(TextAlign::CenterJustify),
        "RightJustified" => Some(TextAlign::RightJustify),
        _ => None,
    }
}

fn map_tab_align(raw: Option<&str>) -> TabAlign {
    match raw.unwrap_or_default().trim() {
        "CenterAlign" => TabAlign::Center,
        "RightAlign" => TabAlign::Right,
        "DecimalAlign" => TabAlign::Decimal,
        _ => TabAlign::Left,
    }
}

fn map_stroke_alignment(raw: &str) -> Option<StrokeAlignment> {
    match raw.trim() {
        "CenterAlignment" | "Center" => Some(StrokeAlignment::Center),
        "InsideAlignment" | "Inside" => Some(StrokeAlignment::Inside),
        "OutsideAlignment" | "Outside" => Some(StrokeAlignment::Outside),
        _ => None,
    }
}

fn map_vertical_justification(raw: &str) -> Option<VerticalJustification> {
    match raw.trim() {
        "TopAlign" => Some(VerticalJustification::Top),
        "CenterAlign" => Some(VerticalJustification::Center),
        "BottomAlign" => Some(VerticalJustification::Bottom),
        "JustifyAlign" => Some(VerticalJustification::Justify),
        _ => None,
    }
}

struct ParsedSpread {
    id: String,
    name: String,
    pages: Vec<Page>,
    items: Vec<PageItem>,
}

impl ParsedSpread {
    fn into_spread(self) -> Spread {
        Spread {
            id: self.id,
            name: self.name,
            pages: self.pages,
            items: self.items,
            parent: None,
        }
    }

    fn into_parent(self) -> crate::frame_document::ParentSpread {
        crate::frame_document::ParentSpread {
            id: self.id,
            name: self.name,
            pages: self.pages,
            items: self.items,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_spread(
    document: &XmlDocument,
    path: &str,
    ids: &mut IdAllocator,
    layers: &[Layer],
    swatches: &BTreeSet<String>,
    is_master: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<ParsedSpread> {
    let root = document.root()?;
    let spread_el = if is_master {
        content_root(root, "MasterSpread")?
    } else {
        content_root(root, "Spread")?
    };
    let id = ids.assign(
        attr_value(&spread_el, "Self"),
        if is_master { "master" } else { "spread" },
    );
    let name = attr_string(&spread_el, "Name").unwrap_or_else(|| id.clone());
    let spread_margins = spread_el
        .children()
        .find(|child| local_name(child.name()) == "MarginPreference")
        .map(|child| parse_margins(&child))
        .unwrap_or_default();
    let mut pages = Vec::new();
    let mut items = Vec::new();
    for child in spread_el.children() {
        match local_name(child.name()) {
            "Page" => {
                let page_id = ids.assign(attr_value(&child, "Self"), "page");
                let bounds = attr_value(&child, "GeometricBounds")
                    .and_then(crate::idml::parse_bounds)
                    .map(normalize_rect)
                    .unwrap_or(Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 595.276,
                        height: 841.89,
                    });
                let margins = child
                    .children()
                    .find(|c| local_name(c.name()) == "MarginPreference")
                    .map(|c| parse_margins(&c))
                    .unwrap_or_else(|| spread_margins.clone());
                pages.push(Page {
                    id: page_id,
                    name: attr_string(&child, "Name").unwrap_or_else(|| "1".to_string()),
                    bounds,
                    margins,
                    master_page: None,
                });
            }
            "TextFrame" | "Rectangle" | "Oval" | "Polygon" | "GraphicLine" | "Image" | "Group" => {
                if let Some(item) =
                    parse_page_item(&child, path, ids, layers, swatches, diagnostics)
                {
                    items.push(item);
                }
            }
            _ => {}
        }
    }
    Some(ParsedSpread {
        id,
        name,
        pages,
        items,
    })
}

fn parse_margins(element: &Element<'_>) -> PageMargins {
    PageMargins {
        top: attr_f64(element, "Top").unwrap_or(36.0),
        bottom: attr_f64(element, "Bottom").unwrap_or(36.0),
        left: attr_f64(element, "Left").unwrap_or(36.0),
        right: attr_f64(element, "Right").unwrap_or(36.0),
        columns: attr_f64(element, "ColumnCount")
            .map(|value| value.max(1.0) as u32)
            .unwrap_or(1),
        column_gutter: attr_f64(element, "ColumnGutter").unwrap_or(12.0),
    }
}

fn layer_ref(element: &Element<'_>, layers: &[Layer]) -> Option<String> {
    let raw = attr_string(element, "ItemLayer")?;
    layers
        .iter()
        .find(|layer| layer.id == raw)
        .map(|layer| layer.id.clone())
}

fn parse_page_item(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    layers: &[Layer],
    swatches: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<PageItem> {
    let kind = local_name(element.name());
    let bounds = attr_value(element, "GeometricBounds")
        .and_then(crate::idml::parse_bounds)
        .map(normalize_rect)
        .unwrap_or(Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
    let transform = attr_value(element, "ItemTransform")
        .map(parse_transform)
        .unwrap_or_default();
    let layer_id = layer_ref(element, layers);
    match kind {
        "TextFrame" => Some(PageItem::TextFrame {
            id: ids.assign(attr_value(element, "Self"), "frame"),
            story_id: attr_string(element, "ParentStory")
                .filter(|value| !value.is_empty() && value != "n"),
            bounds,
            transform,
            previous_frame: attr_string(element, "PreviousTextFrame")
                .filter(|value| !value.is_empty() && value != "n"),
            next_frame: attr_string(element, "NextTextFrame")
                .filter(|value| !value.is_empty() && value != "n"),
            columns: attr_f64(element, "TextColumnCount").map(|value| value.max(1.0) as u32),
            inset: attr_value(element, "InsetSpacing").and_then(parse_inset),
            vertical_justification: attr_value(element, "VerticalJustification")
                .and_then(map_vertical_justification)
                .unwrap_or_default(),
            first_baseline_offset: attr_f64(element, "FirstBaselineOffset")
                .or_else(|| attr_f64(element, "MinimumFirstBaselineOffset"))
                .unwrap_or(0.0),
            text_wrap: parse_text_wrap(element),
            frame_grid: parse_frame_grid(element),
            fill_color: clean_color(attr_string(element, "FillColor"), swatches),
            stroke_color: clean_color(attr_string(element, "StrokeColor"), swatches),
            layer_id,
            conditions: Vec::new(),
        }),
        "Rectangle" | "Oval" | "Polygon" => {
            if let Some(image) = direct_child(element, "Image") {
                return Some(parse_image_item(
                    &image,
                    element,
                    attr_value(element, "Self"),
                    bounds,
                    transform,
                    layer_id,
                    ids,
                ));
            }
            Some(PageItem::Shape {
                id: ids.assign(attr_value(element, "Self"), "shape"),
                bounds,
                transform,
                path: parse_path_geometry(element),
                fill_color: clean_color(attr_string(element, "FillColor"), swatches),
                stroke_color: clean_color(attr_string(element, "StrokeColor"), swatches),
                stroke_weight: attr_f64(element, "StrokeWeight").unwrap_or(0.0).max(0.0),
                text_wrap: parse_text_wrap(element),
                layer_id,
                conditions: Vec::new(),
            })
        }
        "GraphicLine" => {
            let (start, end) = parse_line_points(element, bounds);
            Some(PageItem::GraphicLine {
                id: ids.assign(attr_value(element, "Self"), "line"),
                start,
                end,
                transform,
                stroke_color: clean_color(attr_string(element, "StrokeColor"), swatches),
                stroke_weight: attr_f64(element, "StrokeWeight").unwrap_or(1.0).max(0.0),
                layer_id,
                conditions: Vec::new(),
            })
        }
        "Image" => Some(parse_image_item(
            element,
            element,
            attr_value(element, "Self"),
            bounds,
            transform,
            layer_id,
            ids,
        )),
        "Group" => {
            let mut children = Vec::new();
            for child in element.children() {
                if matches!(
                    local_name(child.name()),
                    "TextFrame"
                        | "Rectangle"
                        | "Oval"
                        | "Polygon"
                        | "GraphicLine"
                        | "Image"
                        | "Group"
                ) {
                    if let Some(item) =
                        parse_page_item(&child, path, ids, layers, swatches, diagnostics)
                    {
                        children.push(item);
                    }
                }
            }
            Some(PageItem::Group {
                id: ids.assign(attr_value(element, "Self"), "group"),
                transform,
                children,
                layer_id,
                conditions: Vec::new(),
            })
        }
        _ => None,
    }
}

fn parse_image_item(
    image: &Element<'_>,
    container: &Element<'_>,
    raw_id: Option<&str>,
    bounds: Rect,
    transform: Affine,
    layer_id: Option<String>,
    ids: &mut IdAllocator,
) -> PageItem {
    let id = ids.assign(raw_id.or(attr_value(image, "Self")), "image");
    let asset_uri = find_first(image, "Link")
        .and_then(|link| attr_string(&link, "LinkResourceURI"))
        .or_else(|| attr_string(image, "ImageTypeName"))
        .unwrap_or_default();
    let alt = attr_string(container, "Alt").filter(|value| !value.is_empty());
    PageItem::Image {
        id,
        bounds,
        transform,
        asset_uri,
        alt,
        text_wrap: parse_text_wrap(container),
        layer_id,
        conditions: Vec::new(),
    }
}

fn clean_color(raw: Option<String>, swatches: &BTreeSet<String>) -> Option<String> {
    raw.filter(|value| swatches.contains(value))
}

fn direct_child<'doc>(element: &Element<'doc>, name: &str) -> Option<Element<'doc>> {
    element
        .children()
        .find(|child| local_name(child.name()) == name)
}

fn parse_text_wrap(element: &Element<'_>) -> TextWrap {
    let Some(pref) = direct_child(element, "TextWrapPreference") else {
        return TextWrap::default();
    };
    let mode = attr_value(&pref, "TextWrapMode")
        .or_else(|| attr_value(&pref, "Mode"))
        .map(|raw| match raw {
            "BoundingBoxTextWrap" => WrapMode::BoundingBox,
            "ContourTextWrap" => WrapMode::Contour,
            _ => WrapMode::None,
        })
        .unwrap_or_default();
    let side = attr_value(&pref, "TextWrapSide")
        .map(|raw| match raw {
            "LeftSide" => WrapSide::LeftSide,
            "RightSide" => WrapSide::RightSide,
            "SideAwayFromSpine" => WrapSide::SideAwayFromSpine,
            "LargestArea" => WrapSide::LargestArea,
            _ => WrapSide::BothSides,
        })
        .unwrap_or_default();
    let offsets = direct_child(&pref, "TextWrapOffset")
        .map(|child| {
            [
                attr_f64(&child, "Top").unwrap_or(0.0),
                attr_f64(&child, "Bottom").unwrap_or(0.0),
                attr_f64(&child, "Left").unwrap_or(0.0),
                attr_f64(&child, "Right").unwrap_or(0.0),
            ]
        })
        .unwrap_or([0.0; 4]);
    TextWrap {
        mode,
        side,
        offsets,
        invert: attr_bool(&pref, "Inverse").unwrap_or(false),
    }
}

fn parse_frame_grid(element: &Element<'_>) -> Option<crate::frame_document::FrameGrid> {
    let grid = find_first(element, "GridDataInformation")?;
    Some(crate::frame_document::FrameGrid {
        baseline_start: attr_f64(&grid, "GridStartingPoint").unwrap_or(0.0),
        baseline_division: attr_f64(&grid, "PointSize").unwrap_or(12.0).max(0.0),
        baseline_grid_shown: attr_bool(&grid, "VerticalGridShown").unwrap_or(false),
        character_grid_size: attr_f64(&grid, "PointSize").filter(|value| *value > 0.0),
        character_grid_shown: attr_bool(&grid, "HorizontalGridShown").unwrap_or(false),
    })
}

fn parse_path_geometry(element: &Element<'_>) -> PathGeometry {
    let Some(path_type) =
        find_first(element, "GeometryPathType").or_else(|| find_first(element, "PathGeometry"))
    else {
        return PathGeometry::default();
    };
    let mut segments = Vec::new();
    if let Some(array) = find_first(&path_type, "PathPointArray") {
        for point in array.children() {
            if local_name(point.name()) != "PathPointType" {
                continue;
            }
            let Some(anchor) = attr_value(&point, "Anchor").and_then(parse_point) else {
                continue;
            };
            if segments.is_empty() {
                segments.push(PathSegment::MoveTo { to: anchor });
            } else {
                segments.push(PathSegment::LineTo { to: anchor });
            }
        }
    }
    PathGeometry { segments }
}

fn parse_point(raw: &str) -> Option<Point> {
    let values: Vec<f64> = raw
        .split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .filter_map(parse_number)
        .collect();
    match values.as_slice() {
        [x, y] => Some(Point { x: *x, y: *y }),
        _ => None,
    }
}

fn parse_line_points(element: &Element<'_>, bounds: Rect) -> (Point, Point) {
    let points: Vec<Point> = find_first(element, "PathPointArray")
        .into_iter()
        .flat_map(|array| array.children())
        .filter(|child| local_name(child.name()) == "PathPointType")
        .filter_map(|child| attr_value(&child, "Anchor").and_then(parse_point))
        .collect();
    match points.as_slice() {
        [start, end, ..] => (*start, *end),
        _ => (
            Point {
                x: bounds.x,
                y: bounds.y,
            },
            Point {
                x: bounds.x + bounds.width,
                y: bounds.y + bounds.height,
            },
        ),
    }
}

fn parse_story(
    document: &XmlDocument,
    path: &str,
    ids: &mut IdAllocator,
    paragraphs_by_raw: &BTreeMap<String, String>,
    characters_by_raw: &BTreeMap<String, String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Story> {
    let root = document.root()?;
    let story_el = content_root(root, "Story")?;
    let mut story = Story {
        id: ids.assign(attr_value(&story_el, "Self"), "story"),
        paragraphs: Vec::new(),
        notes: Vec::new(),
        anchored_items: Vec::new(),
    };
    collect_story_children(
        &story_el,
        path,
        ids,
        paragraphs_by_raw,
        characters_by_raw,
        &mut story,
        diagnostics,
    );
    Some(story)
}

#[allow(clippy::too_many_arguments)]
fn collect_story_children(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    paragraphs_by_raw: &BTreeMap<String, String>,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for node in element.as_node().children() {
        let Some(child) = node.element() else {
            continue;
        };
        match local_name(child.name()) {
            "ParagraphStyleRange" => {
                let mut paragraph = Paragraph {
                    style_id: attr_string(&child, "AppliedParagraphStyle")
                        .as_deref()
                        .and_then(|raw| paragraphs_by_raw.get(raw))
                        .cloned(),
                    inlines: Vec::new(),
                };
                collect_runs(
                    &child,
                    path,
                    ids,
                    characters_by_raw,
                    story,
                    &mut paragraph.inlines,
                    diagnostics,
                );
                story.paragraphs.push(paragraph);
            }
            "XMLElement" | "HyperlinkTextSource" | "Change" => {
                collect_story_children(
                    &child,
                    path,
                    ids,
                    paragraphs_by_raw,
                    characters_by_raw,
                    story,
                    diagnostics,
                );
            }
            "Note" | "Footnote" | "Endnote" => {
                if let Some(note_ref) = parse_note(
                    &child,
                    path,
                    ids,
                    paragraphs_by_raw,
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    story.paragraphs.push(Paragraph {
                        style_id: None,
                        inlines: vec![note_ref],
                    });
                }
            }
            "Table" => {
                if let Some(table) = parse_table(
                    &child,
                    path,
                    ids,
                    paragraphs_by_raw,
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    story.paragraphs.push(Paragraph {
                        style_id: None,
                        inlines: vec![Inline::Table(table)],
                    });
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_runs(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    out: &mut Vec<Inline>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for node in element.as_node().children() {
        let Some(child) = node.element() else {
            continue;
        };
        match local_name(child.name()) {
            "CharacterStyleRange" => {
                let style_id = attr_string(&child, "AppliedCharacterStyle")
                    .as_deref()
                    .and_then(|raw| characters_by_raw.get(raw))
                    .cloned();
                collect_character_range(
                    &child,
                    path,
                    ids,
                    style_id,
                    characters_by_raw,
                    story,
                    out,
                    diagnostics,
                );
            }
            "Content" => {
                if let Some(text) = child.text() {
                    if !text.is_empty() {
                        out.push(Inline::Text {
                            text: text.to_string(),
                            style_id: None,
                        });
                    }
                }
            }
            "Br" => out.push(Inline::Break),
            "Tab" => out.push(Inline::Tab),
            "Note" | "Footnote" | "Endnote" => {
                if let Some(note_ref) = parse_note(
                    &child,
                    path,
                    ids,
                    &BTreeMap::new(),
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    out.push(note_ref);
                }
            }
            "Table" => {
                if let Some(table) = parse_table(
                    &child,
                    path,
                    ids,
                    &BTreeMap::new(),
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    out.push(Inline::Table(table));
                }
            }
            "HyperlinkTextSource" => {
                let href = attr_string(&child, "Source")
                    .or_else(|| attr_string(&child, "Destination"))
                    .unwrap_or_else(|| attr_string(&child, "Self").unwrap_or_default());
                let mut children = Vec::new();
                collect_runs(
                    &child,
                    path,
                    ids,
                    characters_by_raw,
                    story,
                    &mut children,
                    diagnostics,
                );
                if !href.is_empty() && !children.is_empty() {
                    out.push(Inline::Hyperlink { href, children });
                } else {
                    out.extend(children);
                }
            }
            "XMLElement" | "Change" => {
                collect_runs(
                    &child,
                    path,
                    ids,
                    characters_by_raw,
                    story,
                    out,
                    diagnostics,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_character_range(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    style_id: Option<String>,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    out: &mut Vec<Inline>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for node in element.as_node().children() {
        let Some(child) = node.element() else {
            continue;
        };
        match local_name(child.name()) {
            "Content" => {
                if let Some(text) = child.text() {
                    if !text.is_empty() {
                        out.push(Inline::Text {
                            text: text.to_string(),
                            style_id: style_id.clone(),
                        });
                    }
                }
            }
            "Br" => out.push(Inline::Break),
            "Tab" => out.push(Inline::Tab),
            "HyperlinkTextSource" => {
                let href = attr_string(&child, "Source")
                    .or_else(|| attr_string(&child, "Destination"))
                    .unwrap_or_else(|| attr_string(&child, "Self").unwrap_or_default());
                let mut children = Vec::new();
                collect_character_range(
                    &child,
                    path,
                    ids,
                    style_id.clone(),
                    characters_by_raw,
                    story,
                    &mut children,
                    diagnostics,
                );
                if !href.is_empty() && !children.is_empty() {
                    out.push(Inline::Hyperlink { href, children });
                } else {
                    out.extend(children);
                }
            }
            "Note" | "Footnote" | "Endnote" => {
                if let Some(note_ref) = parse_note(
                    &child,
                    path,
                    ids,
                    &BTreeMap::new(),
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    out.push(note_ref);
                }
            }
            "Table" => {
                if let Some(table) = parse_table(
                    &child,
                    path,
                    ids,
                    &BTreeMap::new(),
                    characters_by_raw,
                    story,
                    diagnostics,
                ) {
                    out.push(Inline::Table(table));
                }
            }
            "XMLElement" | "Change" => {
                collect_character_range(
                    &child,
                    path,
                    ids,
                    style_id.clone(),
                    characters_by_raw,
                    story,
                    out,
                    diagnostics,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_note(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    paragraphs_by_raw: &BTreeMap<String, String>,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Inline> {
    let id = ids.assign(attr_value(element, "Self"), "note");
    let mut note = Note {
        id: id.clone(),
        kind: if matches!(local_name(element.name()), "Endnote")
            || attr_string(element, "NoteType").as_deref() == Some("Endnote")
            || attr_string(element, "NoteType").as_deref() == Some("EndnoteType")
        {
            NoteKind::Endnote
        } else {
            NoteKind::Footnote
        },
        marker: attr_string(element, "Marker").filter(|value| !value.is_empty()),
        paragraphs: Vec::new(),
    };
    for child in element.children() {
        match local_name(child.name()) {
            "ParagraphStyleRange" | "NoteParagraphStyleRange" => {
                let mut paragraph = Paragraph {
                    style_id: attr_string(&child, "AppliedParagraphStyle")
                        .as_deref()
                        .and_then(|raw| paragraphs_by_raw.get(raw))
                        .cloned(),
                    inlines: Vec::new(),
                };
                collect_runs(
                    &child,
                    path,
                    ids,
                    characters_by_raw,
                    story,
                    &mut paragraph.inlines,
                    diagnostics,
                );
                note.paragraphs.push(paragraph);
            }
            "Content" => {
                if let Some(text) = child.text() {
                    note.paragraphs.push(Paragraph {
                        style_id: None,
                        inlines: vec![Inline::Text {
                            text: text.to_string(),
                            style_id: None,
                        }],
                    });
                }
            }
            _ => {}
        }
    }
    if note.paragraphs.is_empty() {
        warn(
            diagnostics,
            path,
            Some("Note"),
            format!("Note `{id}` has no paragraphs; skipped"),
        );
        return None;
    }
    story.notes.push(note);
    Some(Inline::NoteRef(NoteRef { note_id: id }))
}

#[allow(clippy::too_many_arguments)]
fn parse_table(
    element: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    paragraphs_by_raw: &BTreeMap<String, String>,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Table> {
    let id = ids.assign(attr_value(element, "Self"), "table");
    let mut column_widths = Vec::new();
    for child in element.children() {
        if local_name(child.name()) == "Column" {
            if let Some(width) = attr_f64(&child, "SingleColumnWidth") {
                column_widths.push(width.max(0.0));
            }
        }
    }
    let mut rows_map: BTreeMap<usize, BTreeMap<usize, TableCell>> = BTreeMap::new();
    for child in element.children() {
        match local_name(child.name()) {
            "Cell" => {
                insert_cell(
                    &child,
                    path,
                    ids,
                    paragraphs_by_raw,
                    characters_by_raw,
                    story,
                    &mut rows_map,
                    diagnostics,
                );
            }
            "Row" => {
                for cell in child.children() {
                    if local_name(cell.name()) == "Cell" {
                        insert_cell(
                            &cell,
                            path,
                            ids,
                            paragraphs_by_raw,
                            characters_by_raw,
                            story,
                            &mut rows_map,
                            diagnostics,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    if rows_map.is_empty() {
        warn(
            diagnostics,
            path,
            Some("Table"),
            format!("Table `{id}` has no cells; skipped"),
        );
        return None;
    }
    let header_rows = attr_f64(element, "HeaderRowCount").unwrap_or(0.0).max(0.0) as usize;
    let footer_rows = attr_f64(element, "FooterRowCount").unwrap_or(0.0).max(0.0) as usize;
    let row_count = rows_map.keys().max().copied().unwrap_or(0) + 1;
    let mut rows = Vec::with_capacity(row_count);
    for row_index in 0..row_count {
        let row_type = if row_index < header_rows {
            TableRowType::Header
        } else if footer_rows > 0 && row_index >= row_count.saturating_sub(footer_rows) {
            TableRowType::Footer
        } else {
            TableRowType::Body
        };
        let cells = rows_map
            .remove(&row_index)
            .map(|cells| cells.into_values().collect())
            .unwrap_or_default();
        rows.push(TableRow {
            row_type,
            min_height: None,
            cells,
        });
    }
    if column_widths.is_empty() {
        let max_cols = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        column_widths = vec![72.0; max_cols];
    }
    Some(Table {
        id,
        style_id: attr_string(element, "AppliedTableStyle")
            .filter(|value| !value.is_empty() && value != "TableStyle/$ID/[Basic Table]"),
        column_widths,
        rows,
    })
}

#[allow(clippy::too_many_arguments)]
fn insert_cell(
    cell: &Element<'_>,
    path: &str,
    ids: &mut IdAllocator,
    paragraphs_by_raw: &BTreeMap<String, String>,
    characters_by_raw: &BTreeMap<String, String>,
    story: &mut Story,
    rows_map: &mut BTreeMap<usize, BTreeMap<usize, TableCell>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let name = attr_string(cell, "Name").unwrap_or_else(|| "0:0".to_string());
    let mut parts = name.split(':');
    let row = parts
        .next()
        .and_then(|part| part.parse::<usize>().ok())
        .unwrap_or(0);
    let col = parts
        .next()
        .and_then(|part| part.parse::<usize>().ok())
        .unwrap_or(0);
    let mut paragraphs = Vec::new();
    for child in cell.children() {
        if matches!(
            local_name(child.name()),
            "ParagraphStyleRange" | "NoteParagraphStyleRange"
        ) {
            let mut paragraph = Paragraph {
                style_id: attr_string(&child, "AppliedParagraphStyle")
                    .as_deref()
                    .and_then(|raw| paragraphs_by_raw.get(raw))
                    .cloned(),
                inlines: Vec::new(),
            };
            collect_runs(
                &child,
                path,
                ids,
                characters_by_raw,
                story,
                &mut paragraph.inlines,
                diagnostics,
            );
            paragraphs.push(paragraph);
        }
    }
    if paragraphs.is_empty() {
        paragraphs.push(Paragraph::default());
    }
    let row_span = attr_f64(cell, "RowSpan").unwrap_or(1.0).max(1.0) as u32;
    let col_span = attr_f64(cell, "ColumnSpan").unwrap_or(1.0).max(1.0) as u32;
    rows_map.entry(row).or_default().insert(
        col,
        TableCell {
            row_span,
            column_span: col_span,
            style_id: None,
            paragraphs,
            fill_color: None,
        },
    );
}

// ===========================================================================
// Export
// ===========================================================================

/// Exports a [`FrameDocument`] as a deterministic IDML package.
///
/// `mimetype` is the first stored entry; all entries use fixed timestamps and
/// stable ids derived from the frame document. Identical documents produce
/// byte-identical archives.
pub fn to_idml_frame(document: &FrameDocument) -> Result<Vec<u8>> {
    document.validate()?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push(("mimetype".to_string(), IDML_MIMETYPE.as_bytes().to_vec()));
    entries.push((
        "META-INF/container.xml".to_string(),
        br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="designmap.xml" media-type="application/vnd.adobe.indesign-idml-package+xml"/></rootfiles></container>
"#
        .to_vec(),
    ));
    entries.push((
        "Resources/Preferences.xml".to_string(),
        preferences_xml(document).into_bytes(),
    ));
    entries.push((
        "Resources/Graphic.xml".to_string(),
        graphic_xml(document).into_bytes(),
    ));
    entries.push((
        "Resources/Styles.xml".to_string(),
        styles_xml(document).into_bytes(),
    ));
    entries.push((
        "Resources/Fonts.xml".to_string(),
        fonts_xml(document).into_bytes(),
    ));
    for parent in &document.parent_spreads {
        entries.push((
            format!("MasterSpreads/MasterSpread_{}.xml", file_stem(&parent.id)),
            spread_xml(&parent.id, &parent.name, &parent.pages, &parent.items, true).into_bytes(),
        ));
    }
    for spread in &document.spreads {
        entries.push((
            format!("Spreads/Spread_{}.xml", file_stem(&spread.id)),
            spread_xml(
                &spread.id,
                &spread.name,
                &spread.pages,
                &spread.items,
                false,
            )
            .into_bytes(),
        ));
    }
    for story in &document.stories {
        entries.push((
            format!("Stories/Story_{}.xml", file_stem(&story.id)),
            story_xml(story).into_bytes(),
        ));
    }
    entries.push((
        "designmap.xml".to_string(),
        designmap_xml(document).into_bytes(),
    ));
    write_zip(&entries)
}

/// Renders an IDML package through the frame layout pipeline to PDF.
pub fn render_idml_frame_pdf(bytes: &[u8]) -> Result<IdmlFrameRender> {
    let parsed = parse_idml_frame(bytes)?;
    let document = parsed.frame_document;
    let story = document.stories.first().ok_or_else(|| {
        ModelError::Validation("IDML package has no story to lay out".to_string())
    })?;
    let (psm, pps) = document.layout_story(&story.id)?;
    let mut diagnostics = parsed.diagnostics;
    diagnostics.extend(psm.diagnostics.iter().cloned());
    let metadata = crate::render_pdf::DocumentMetadata {
        title: document.metadata.title.clone(),
        lang: document.metadata.language.clone(),
        ..crate::render_pdf::DocumentMetadata::default()
    };
    let pdf_pages: Vec<crate::render_pdf::PdfPage<'_>> = pps
        .iter()
        .zip(psm.pages.iter())
        .map(|(presentation, page)| crate::render_pdf::PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let report = crate::render_pdf::render_document_with_options_and_report(
        &pdf_pages,
        Some(&metadata),
        &[],
        &crate::render_pdf::RenderOptions::default(),
    )?;
    diagnostics.extend(report.diagnostics);
    Ok(IdmlFrameRender {
        bytes: report.bytes,
        diagnostics,
        frame_document: document,
        psm,
        pps,
    })
}

fn file_stem(id: &str) -> String {
    sanitize_id(id)
}

fn preferences_xml(document: &FrameDocument) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:Preferences xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n  <DocumentPreference PageWidth=\"{}\" PageHeight=\"{}\" FacingPages=\"{}\" PagesPerDocument=\"1\" />\n</idPkg:Preferences>\n",
        format_number(document.preferences.page_width),
        format_number(document.preferences.page_height),
        bool_str(document.preferences.facing_pages),
    )
}

fn graphic_xml(document: &FrameDocument) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:Graphic xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n");
    for swatch in &document.swatches {
        match swatch.color {
            Color::None => out.push_str(&format!(
                "  <Swatch Self=\"{}\" Name=\"{}\" />\n",
                xml_escape(&swatch.id),
                xml_escape(&swatch.name)
            )),
            Color::Cmyk { c, m, y, k } => out.push_str(&format!(
                "  <Color Self=\"{}\" Name=\"{}\" Model=\"Process\" Space=\"CMYK\" ColorValue=\"[{} {} {} {}]\" />\n",
                xml_escape(&swatch.id),
                xml_escape(&swatch.name),
                format_number(c * 100.0),
                format_number(m * 100.0),
                format_number(y * 100.0),
                format_number(k * 100.0)
            )),
            Color::Rgb { r, g, b } => out.push_str(&format!(
                "  <Color Self=\"{}\" Name=\"{}\" Model=\"Process\" Space=\"RGB\" ColorValue=\"[{} {} {}]\" />\n",
                xml_escape(&swatch.id),
                xml_escape(&swatch.name),
                format_number(r * 255.0),
                format_number(g * 255.0),
                format_number(b * 255.0)
            )),
            Color::Gray { value } => out.push_str(&format!(
                "  <Color Self=\"{}\" Name=\"{}\" Model=\"Process\" Space=\"Gray\" ColorValue=\"[{}]\" />\n",
                xml_escape(&swatch.id),
                xml_escape(&swatch.name),
                format_number(value * 100.0)
            )),
            Color::Lab { l, a, b } => out.push_str(&format!(
                "  <Color Self=\"{}\" Name=\"{}\" Model=\"Process\" Space=\"LAB\" ColorValue=\"[{} {} {}]\" />\n",
                xml_escape(&swatch.id),
                xml_escape(&swatch.name),
                format_number(l),
                format_number(a),
                format_number(b)
            )),
        }
    }
    for gradient in &document.gradients {
        out.push_str(&format!(
            "  <Gradient Self=\"{}\" Name=\"{}\" Type=\"{}\">\n",
            xml_escape(&gradient.id),
            xml_escape(&gradient.name),
            match gradient.kind {
                GradientKind::Linear => "Linear",
                GradientKind::Radial => "Radial",
            }
        ));
        for stop in &gradient.stops {
            out.push_str(&format!(
                "    <GradientStop StopColor=\"{}\" Location=\"{}\" Midpoint=\"50\" />\n",
                xml_escape(&stop.color_id),
                format_number(stop.position * 100.0)
            ));
        }
        out.push_str("  </Gradient>\n");
    }
    out.push_str("</idPkg:Graphic>\n");
    out
}

fn styles_xml(document: &FrameDocument) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:Styles xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n  <RootParagraphStyleGroup Self=\"ParagraphStyleGroup\">\n");
    for style in &document.paragraph_styles {
        out.push_str(&format!(
            "    <ParagraphStyle Self=\"{}\" Name=\"{}\"{}",
            xml_escape(&style.id),
            xml_escape(&style.name),
            style_attr("BasedOn", style.based_on.as_deref())
        ));
        out.push_str(&style_attr("FontStyle", style.font_style.as_deref()));
        push_f64_attr(&mut out, "PointSize", style.point_size);
        if let Some(leading) = style.leading {
            match leading {
                Leading::Auto => out.push_str(" Leading=\"Auto\""),
                Leading::Fixed(value) => {
                    out.push_str(&format!(" Leading=\"{}\"", format_number(value)))
                }
            }
        }
        if let Some(justification) = style.justification {
            out.push_str(&format!(
                " Justification=\"{}\"",
                justification_id(justification)
            ));
        }
        push_f64_attr(&mut out, "LeftIndent", style.left_indent);
        push_f64_attr(&mut out, "RightIndent", style.right_indent);
        push_f64_attr(&mut out, "FirstLineIndent", style.first_line_indent);
        push_f64_attr(&mut out, "SpaceBefore", style.space_before);
        push_f64_attr(&mut out, "SpaceAfter", style.space_after);
        push_bool_attr(&mut out, "Hyphenation", style.hyphenate);
        push_bool_attr(&mut out, "KeepWithNext", style.keep_with_next);
        push_bool_attr(
            &mut out,
            "KeepAllLinesTogether",
            style.keep_all_lines_together,
        );
        push_bool_attr(&mut out, "AlignToBaseline", style.align_to_baseline);
        if let Some(color) = &style.fill_color {
            out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
        }
        out.push_str(">\n");
        if let Some(font) = &style.font_family {
            out.push_str(&format!(
                "      <Properties><AppliedFont type=\"string\">{}</AppliedFont></Properties>\n",
                xml_escape(font)
            ));
        }
        if !style.tab_stops.is_empty() {
            out.push_str("      <TabList>");
            for tab in &style.tab_stops {
                out.push_str(&format!(
                    "<ListItem Position=\"{}\" Alignment=\"{}\"{} />",
                    format_number(tab.position),
                    tab_align_id(tab.align),
                    tab.leader
                        .as_ref()
                        .map(|leader| format!(" Leader=\"{}\"", xml_escape(leader)))
                        .unwrap_or_default()
                ));
            }
            out.push_str("</TabList>\n");
        }
        out.push_str("    </ParagraphStyle>\n");
    }
    out.push_str(
        "  </RootParagraphStyleGroup>\n  <RootCharacterStyleGroup Self=\"CharacterStyleGroup\">\n",
    );
    for style in &document.character_styles {
        out.push_str(&format!(
            "    <CharacterStyle Self=\"{}\" Name=\"{}\"{}",
            xml_escape(&style.id),
            xml_escape(&style.name),
            style_attr("BasedOn", style.based_on.as_deref())
        ));
        out.push_str(&style_attr("FontStyle", style.font_style.as_deref()));
        push_f64_attr(&mut out, "PointSize", style.point_size);
        if let Some(color) = &style.fill_color {
            out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
        }
        push_bool_attr(&mut out, "Underline", style.underline);
        push_bool_attr(&mut out, "StrikeThru", style.strike_thru);
        push_f64_attr(&mut out, "Tracking", style.tracking);
        push_f64_attr(&mut out, "BaselineShift", style.baseline_shift);
        push_bool_attr(&mut out, "NoBreak", style.no_break);
        out.push_str(">\n");
        if let Some(font) = &style.font_family {
            out.push_str(&format!(
                "      <Properties><AppliedFont type=\"string\">{}</AppliedFont></Properties>\n",
                xml_escape(font)
            ));
        }
        out.push_str("    </CharacterStyle>\n");
    }
    out.push_str(
        "  </RootCharacterStyleGroup>\n  <RootObjectStyleGroup Self=\"ObjectStyleGroup\">\n",
    );
    for style in &document.object_styles {
        out.push_str(&format!(
            "    <ObjectStyle Self=\"{}\" Name=\"{}\"{}",
            xml_escape(&style.id),
            xml_escape(&style.name),
            style_attr("BasedOn", style.based_on.as_deref())
        ));
        if let Some(color) = &style.fill_color {
            out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
        }
        if let Some(color) = &style.stroke_color {
            out.push_str(&format!(" StrokeColor=\"{}\"", xml_escape(color)));
        }
        push_f64_attr(&mut out, "StrokeWeight", style.stroke_weight);
        push_f64_attr(
            &mut out,
            "FillTint",
            style.opacity.map(|value| value * 100.0),
        );
        out.push_str(" />\n");
    }
    out.push_str("  </RootObjectStyleGroup>\n  <RootTableStyleGroup Self=\"TableStyleGroup\">\n");
    for style in &document.table_styles {
        out.push_str(&format!(
            "    <TableStyle Self=\"{}\" Name=\"{}\"{}",
            xml_escape(&style.id),
            xml_escape(&style.name),
            style_attr("BasedOn", style.based_on.as_deref())
        ));
        if let Some(color) = &style.border_stroke_color {
            out.push_str(&format!(" StrokeColor=\"{}\"", xml_escape(color)));
        }
        out.push_str(&style_attr(
            "HeaderRegionCellStyle",
            style.header_cell_style.as_deref(),
        ));
        out.push_str(&style_attr(
            "BodyRegionCellStyle",
            style.body_cell_style.as_deref(),
        ));
        out.push_str(&style_attr(
            "FooterRegionCellStyle",
            style.footer_cell_style.as_deref(),
        ));
        push_f64_attr(
            &mut out,
            "TopBorderStrokeWeight",
            style.border_stroke_weight,
        );
        out.push_str(" />\n");
    }
    out.push_str("  </RootTableStyleGroup>\n  <RootCellStyleGroup Self=\"CellStyleGroup\">\n");
    for style in &document.cell_styles {
        out.push_str(&format!(
            "    <CellStyle Self=\"{}\" Name=\"{}\"{}",
            xml_escape(&style.id),
            xml_escape(&style.name),
            style_attr("BasedOn", style.based_on.as_deref())
        ));
        if let Some(color) = &style.fill_color {
            out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
        }
        if let Some(justification) = style.vertical_justification {
            out.push_str(&format!(
                " VerticalJustification=\"{}\"",
                vertical_justification_id(justification)
            ));
        }
        if let Some(insets) = style.insets {
            out.push_str(&format!(
                " TopInset=\"{}\" RightInset=\"{}\" BottomInset=\"{}\" LeftInset=\"{}\"",
                format_number(insets[0]),
                format_number(insets[1]),
                format_number(insets[2]),
                format_number(insets[3])
            ));
        }
        out.push_str(" />\n");
    }
    out.push_str("  </RootCellStyleGroup>\n</idPkg:Styles>\n");
    out
}

fn fonts_xml(document: &FrameDocument) -> String {
    let mut families: BTreeSet<String> = BTreeSet::new();
    for style in &document.paragraph_styles {
        if let Some(font) = &style.font_family {
            families.insert(font.clone());
        }
    }
    for style in &document.character_styles {
        if let Some(font) = &style.font_family {
            families.insert(font.clone());
        }
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:Fonts xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n");
    for family in &families {
        let stem = sanitize_id(family);
        out.push_str(&format!(
            "  <FontFamily Self=\"ff_{stem}\" Name=\"{}\"><Font Self=\"font_{stem}\" FontFamily=\"{}\" FontStyleName=\"Regular\" /></FontFamily>\n",
            xml_escape(family),
            xml_escape(family)
        ));
    }
    out.push_str("</idPkg:Fonts>\n");
    out
}

fn designmap_xml(document: &FrameDocument) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Document xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\"");
    if let Some(title) = &document.metadata.title {
        out.push_str(&format!(" Name=\"{}\"", xml_escape(title)));
    }
    if let Some(lang) = &document.metadata.language {
        out.push_str(&format!(" Language=\"{}\"", xml_escape(lang)));
    }
    out.push_str(">\n  <idPkg:Graphic src=\"Resources/Graphic.xml\" />\n  <idPkg:Fonts src=\"Resources/Fonts.xml\" />\n  <idPkg:Styles src=\"Resources/Styles.xml\" />\n  <idPkg:Preferences src=\"Resources/Preferences.xml\" />\n");
    for layer in &document.layers {
        out.push_str(&format!(
            "  <Layer Self=\"{}\" Name=\"{}\" Visible=\"{}\" Locked=\"{}\" Printable=\"{}\" />\n",
            xml_escape(&layer.id),
            xml_escape(&layer.name),
            bool_str(layer.visible),
            bool_str(layer.locked),
            bool_str(layer.printable)
        ));
    }
    for condition in &document.conditions {
        out.push_str(&format!(
            "  <Condition Self=\"{}\" Name=\"{}\" Visible=\"{}\" Printable=\"{}\" />\n",
            xml_escape(&condition.id),
            xml_escape(&condition.name),
            bool_str(condition.visible),
            bool_str(condition.printable)
        ));
    }
    for parent in &document.parent_spreads {
        out.push_str(&format!(
            "  <idPkg:MasterSpread src=\"MasterSpreads/MasterSpread_{}.xml\" />\n",
            xml_escape(&file_stem(&parent.id))
        ));
    }
    for spread in &document.spreads {
        out.push_str(&format!(
            "  <idPkg:Spread src=\"Spreads/Spread_{}.xml\" />\n",
            xml_escape(&file_stem(&spread.id))
        ));
    }
    for story in &document.stories {
        out.push_str(&format!(
            "  <idPkg:Story src=\"Stories/Story_{}.xml\" />\n",
            xml_escape(&file_stem(&story.id))
        ));
    }
    out.push_str("</Document>\n");
    out
}

fn spread_xml(id: &str, name: &str, pages: &[Page], items: &[PageItem], master: bool) -> String {
    let wrapper = if master { "MasterSpread" } else { "Spread" };
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:{wrapper} xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n  <{wrapper} Self=\"{}\" Name=\"{}\">\n",
        xml_escape(id),
        xml_escape(name)
    );
    for page in pages {
        out.push_str(&format!(
            "    <Page Self=\"{}\" Name=\"{}\" GeometricBounds=\"{}\"{}>\n      <MarginPreference Top=\"{}\" Bottom=\"{}\" Left=\"{}\" Right=\"{}\" ColumnCount=\"{}\" ColumnGutter=\"{}\" />\n    </Page>\n",
            xml_escape(&page.id),
            xml_escape(&page.name),
            bounds_attr(&page.bounds),
            page.master_page
                .as_ref()
                .map(|master| format!(" AppliedMaster=\"{}\"", xml_escape(master)))
                .unwrap_or_default(),
            format_number(page.margins.top),
            format_number(page.margins.bottom),
            format_number(page.margins.left),
            format_number(page.margins.right),
            page.margins.columns,
            format_number(page.margins.column_gutter)
        ));
    }
    for item in items {
        emit_item(item, &mut out, 4);
    }
    out.push_str(&format!("  </{wrapper}>\n</idPkg:{wrapper}>\n"));
    out
}

fn emit_item(item: &PageItem, out: &mut String, indent: usize) {
    let pad = " ".repeat(indent);
    match item {
        PageItem::TextFrame {
            id,
            story_id,
            bounds,
            transform,
            previous_frame,
            next_frame,
            columns,
            inset,
            vertical_justification,
            first_baseline_offset,
            fill_color,
            stroke_color,
            layer_id,
            ..
        } => {
            out.push_str(&format!(
                "{pad}<TextFrame Self=\"{}\" ParentStory=\"{}\" PreviousTextFrame=\"{}\" NextTextFrame=\"{}\" GeometricBounds=\"{}\" ItemTransform=\"{}\" FirstBaselineOffset=\"{}\"",
                xml_escape(id),
                xml_escape(story_id.as_deref().unwrap_or("n")),
                xml_escape(previous_frame.as_deref().unwrap_or("n")),
                xml_escape(next_frame.as_deref().unwrap_or("n")),
                bounds_attr(bounds),
                transform_attr(transform),
                format_number(*first_baseline_offset)
            ));
            if let Some(columns) = columns {
                out.push_str(&format!(" TextColumnCount=\"{columns}\""));
            }
            if let Some(inset) = inset {
                out.push_str(&format!(
                    " InsetSpacing=\"{} {} {} {}\"",
                    format_number(inset[0]),
                    format_number(inset[1]),
                    format_number(inset[2]),
                    format_number(inset[3])
                ));
            }
            if let Some(color) = fill_color {
                out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
            }
            if let Some(color) = stroke_color {
                out.push_str(&format!(" StrokeColor=\"{}\"", xml_escape(color)));
            }
            if let Some(layer) = layer_id {
                out.push_str(&format!(" ItemLayer=\"{}\"", xml_escape(layer)));
            }
            if *vertical_justification != VerticalJustification::Top {
                out.push_str(&format!(
                    " VerticalJustification=\"{}\"",
                    vertical_justification_id(*vertical_justification)
                ));
            }
            out.push_str(" />\n");
        }
        PageItem::Shape {
            id,
            bounds,
            transform,
            fill_color,
            stroke_color,
            stroke_weight,
            path,
            layer_id,
            ..
        } => {
            out.push_str(&format!(
                "{pad}<Rectangle Self=\"{}\" GeometricBounds=\"{}\" ItemTransform=\"{}\" StrokeWeight=\"{}\"",
                xml_escape(id),
                bounds_attr(bounds),
                transform_attr(transform),
                format_number(*stroke_weight)
            ));
            if let Some(color) = fill_color {
                out.push_str(&format!(" FillColor=\"{}\"", xml_escape(color)));
            }
            if let Some(color) = stroke_color {
                out.push_str(&format!(" StrokeColor=\"{}\"", xml_escape(color)));
            }
            if let Some(layer) = layer_id {
                out.push_str(&format!(" ItemLayer=\"{}\"", xml_escape(layer)));
            }
            if path.segments.is_empty() {
                out.push_str(" />\n");
            } else {
                out.push_str(">\n");
                emit_path(path, out, indent + 2);
                out.push_str(&format!("{pad}</Rectangle>\n"));
            }
        }
        PageItem::GraphicLine {
            id,
            start,
            end,
            transform,
            stroke_color,
            stroke_weight,
            layer_id,
            ..
        } => {
            let bounds = Rect {
                x: start.x.min(end.x),
                y: start.y.min(end.y),
                width: (end.x - start.x).abs(),
                height: (end.y - start.y).abs(),
            };
            out.push_str(&format!(
                "{pad}<GraphicLine Self=\"{}\" GeometricBounds=\"{}\" ItemTransform=\"{}\" StrokeWeight=\"{}\"",
                xml_escape(id),
                bounds_attr(&bounds),
                transform_attr(transform),
                format_number(*stroke_weight)
            ));
            if let Some(color) = stroke_color {
                out.push_str(&format!(" StrokeColor=\"{}\"", xml_escape(color)));
            }
            if let Some(layer) = layer_id {
                out.push_str(&format!(" ItemLayer=\"{}\"", xml_escape(layer)));
            }
            out.push_str(">\n");
            out.push_str(&format!(
                "{pad}  <Properties><PathGeometry><GeometryPathType PathOpen=\"true\"><PathPointArray><PathPointType Anchor=\"{} {}\" /><PathPointType Anchor=\"{} {}\" /></PathPointArray></GeometryPathType></PathGeometry></Properties>\n",
                format_number(start.x),
                format_number(start.y),
                format_number(end.x),
                format_number(end.y)
            ));
            out.push_str(&format!("{pad}</GraphicLine>\n"));
        }
        PageItem::Image {
            id,
            bounds,
            transform,
            asset_uri,
            alt,
            layer_id,
            ..
        } => {
            out.push_str(&format!(
                "{pad}<Image Self=\"{}\" GeometricBounds=\"{}\" ItemTransform=\"{}\" ImageTypeName=\"{}\" Alt=\"{}\"",
                xml_escape(id),
                bounds_attr(bounds),
                transform_attr(transform),
                xml_escape(asset_uri),
                xml_escape(alt.as_deref().unwrap_or_default())
            ));
            if let Some(layer) = layer_id {
                out.push_str(&format!(" ItemLayer=\"{}\"", xml_escape(layer)));
            }
            out.push_str(" />\n");
        }
        PageItem::Group {
            id,
            transform,
            children,
            layer_id,
            ..
        } => {
            out.push_str(&format!(
                "{pad}<Group Self=\"{}\" ItemTransform=\"{}\"{}>\n",
                xml_escape(id),
                transform_attr(transform),
                layer_id
                    .as_ref()
                    .map(|layer| format!(" ItemLayer=\"{}\"", xml_escape(layer)))
                    .unwrap_or_default()
            ));
            for child in children {
                emit_item(child, out, indent + 2);
            }
            out.push_str(&format!("{pad}</Group>\n"));
        }
    }
}

fn emit_path(path: &PathGeometry, out: &mut String, indent: usize) {
    let pad = " ".repeat(indent);
    out.push_str(&format!(
        "{pad}<Properties><PathGeometry><GeometryPathType PathOpen=\"false\"><PathPointArray>"
    ));
    for segment in &path.segments {
        let point = match segment {
            PathSegment::MoveTo { to } | PathSegment::LineTo { to } => Some(*to),
            PathSegment::CurveTo { to, .. } => Some(*to),
            PathSegment::Close => None,
        };
        if let Some(point) = point {
            out.push_str(&format!(
                "<PathPointType Anchor=\"{} {}\" />",
                format_number(point.x),
                format_number(point.y)
            ));
        }
    }
    out.push_str("</PathPointArray></GeometryPathType></PathGeometry></Properties>\n");
}

fn story_xml(story: &Story) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<idPkg:Story xmlns:idPkg=\"http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging\" DOMVersion=\"15.1\">\n  <Story Self=\"{}\">\n",
        xml_escape(&story.id)
    );
    let mut emitted_notes: BTreeSet<String> = BTreeSet::new();
    for paragraph in &story.paragraphs {
        out.push_str("    <ParagraphStyleRange");
        if let Some(style) = &paragraph.style_id {
            out.push_str(&format!(" AppliedParagraphStyle=\"{}\"", xml_escape(style)));
        }
        out.push_str(">\n");
        emit_inlines(&paragraph.inlines, story, &mut emitted_notes, &mut out, 6);
        out.push_str("    </ParagraphStyleRange>\n");
    }
    out.push_str("  </Story>\n</idPkg:Story>\n");
    out
}

fn emit_inlines(
    inlines: &[Inline],
    story: &Story,
    emitted_notes: &mut BTreeSet<String>,
    out: &mut String,
    indent: usize,
) {
    let pad = " ".repeat(indent);
    for inline in inlines {
        match inline {
            Inline::Text { text, style_id } => {
                out.push_str(&format!(
                    "{pad}<CharacterStyleRange{}><Content>{}</Content></CharacterStyleRange>\n",
                    style_id
                        .as_ref()
                        .map(|style| format!(" AppliedCharacterStyle=\"{}\"", xml_escape(style)))
                        .unwrap_or_default(),
                    xml_escape(text)
                ));
            }
            Inline::Break => {
                out.push_str(&format!(
                    "{pad}<CharacterStyleRange><Br /></CharacterStyleRange>\n"
                ));
            }
            Inline::Tab => {
                out.push_str(&format!(
                    "{pad}<CharacterStyleRange><Tab /></CharacterStyleRange>\n"
                ));
            }
            Inline::NoteRef(NoteRef { note_id }) => {
                if let Some(note) = story.notes.iter().find(|note| note.id == *note_id) {
                    if emitted_notes.insert(note.id.clone()) {
                        out.push_str(&format!(
                            "{pad}<Note Self=\"{}\" NoteType=\"{}\"{}>\n",
                            xml_escape(&note.id),
                            match note.kind {
                                NoteKind::Footnote => "Footnote",
                                NoteKind::Endnote => "Endnote",
                            },
                            note.marker
                                .as_ref()
                                .map(|marker| format!(" Marker=\"{}\"", xml_escape(marker)))
                                .unwrap_or_default()
                        ));
                        for paragraph in &note.paragraphs {
                            out.push_str(&format!("{pad}  <ParagraphStyleRange"));
                            if let Some(style) = &paragraph.style_id {
                                out.push_str(&format!(
                                    " AppliedParagraphStyle=\"{}\"",
                                    xml_escape(style)
                                ));
                            }
                            out.push_str(">\n");
                            emit_inlines(&paragraph.inlines, story, emitted_notes, out, indent + 4);
                            out.push_str(&format!("{pad}  </ParagraphStyleRange>\n"));
                        }
                        out.push_str(&format!("{pad}</Note>\n"));
                    }
                }
            }
            Inline::AnchoredItemRef { anchored_id } => {
                out.push_str(&format!(
                    "{pad}<CharacterStyleRange><Content>{}</Content></CharacterStyleRange>\n",
                    xml_escape(anchored_id)
                ));
            }
            Inline::Hyperlink { href, children } => {
                out.push_str(&format!(
                    "{pad}<HyperlinkTextSource Self=\"{}\" Source=\"{}\">\n",
                    xml_escape(&format!("hl-{}", sanitize_id(href))),
                    xml_escape(href)
                ));
                emit_inlines(children, story, emitted_notes, out, indent + 2);
                out.push_str(&format!("{pad}</HyperlinkTextSource>\n"));
            }
            Inline::Table(table) => emit_table(table, story, emitted_notes, out, indent),
        }
    }
}

fn emit_table(
    table: &Table,
    story: &Story,
    emitted_notes: &mut BTreeSet<String>,
    out: &mut String,
    indent: usize,
) {
    let pad = " ".repeat(indent);
    let header_count = table
        .rows
        .iter()
        .take_while(|row| row.row_type == TableRowType::Header)
        .count();
    let footer_count = table
        .rows
        .iter()
        .rev()
        .take_while(|row| row.row_type == TableRowType::Footer)
        .count();
    let max_cols = table
        .rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0);
    out.push_str(&format!(
        "{pad}<Table Self=\"{}\" HeaderRowCount=\"{}\" FooterRowCount=\"{}\" BodyRowCount=\"{}\" ColumnCount=\"{}\"",
        xml_escape(&table.id),
        header_count,
        footer_count,
        table.rows.len().saturating_sub(header_count + footer_count),
        table.column_widths.len().max(max_cols)
    ));
    if let Some(style) = &table.style_id {
        out.push_str(&format!(" AppliedTableStyle=\"{}\"", xml_escape(style)));
    }
    out.push_str(">\n");
    for (index, width) in table.column_widths.iter().enumerate() {
        out.push_str(&format!(
            "{pad}  <Column Name=\"{index}\" SingleColumnWidth=\"{}\" />\n",
            format_number(*width)
        ));
    }
    for (row_index, row) in table.rows.iter().enumerate() {
        for (col_index, cell) in row.cells.iter().enumerate() {
            out.push_str(&format!(
                "{pad}  <Cell Self=\"{}-r{}c{}\" Name=\"{row_index}:{col_index}\" RowSpan=\"{}\" ColumnSpan=\"{}\">\n",
                xml_escape(&table.id),
                row_index,
                col_index,
                cell.row_span.max(1),
                cell.column_span.max(1)
            ));
            for paragraph in &cell.paragraphs {
                out.push_str(&format!("{pad}    <ParagraphStyleRange"));
                if let Some(style) = &paragraph.style_id {
                    out.push_str(&format!(" AppliedParagraphStyle=\"{}\"", xml_escape(style)));
                }
                out.push_str(">\n");
                emit_inlines(&paragraph.inlines, story, emitted_notes, out, indent + 6);
                out.push_str(&format!("{pad}    </ParagraphStyleRange>\n"));
            }
            out.push_str(&format!("{pad}  </Cell>\n"));
        }
    }
    out.push_str(&format!("{pad}</Table>\n"));
}

fn bounds_attr(rect: &Rect) -> String {
    format!(
        "{} {} {} {}",
        format_number(rect.y),
        format_number(rect.x),
        format_number(rect.y + rect.height),
        format_number(rect.x + rect.width)
    )
}

fn transform_attr(transform: &Affine) -> String {
    transform
        .0
        .iter()
        .map(|value| format_number(*value))
        .collect::<Vec<_>>()
        .join(" ")
}

fn bool_str(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn style_attr(name: &str, value: Option<&str>) -> String {
    value
        .map(|value| format!(" {name}=\"{}\"", xml_escape(value)))
        .unwrap_or_default()
}

fn push_f64_attr(out: &mut String, name: &str, value: Option<f64>) {
    if let Some(value) = value {
        out.push_str(&format!(" {name}=\"{}\"", format_number(value)));
    }
}

fn push_bool_attr(out: &mut String, name: &str, value: Option<bool>) {
    if let Some(value) = value {
        out.push_str(&format!(" {name}=\"{}\"", bool_str(value)));
    }
}

fn justification_id(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "LeftAlign",
        TextAlign::Center => "CenterAlign",
        TextAlign::Right => "RightAlign",
        TextAlign::Justify => "FullyJustified",
        TextAlign::LeftJustify => "LeftJustified",
        TextAlign::RightJustify => "RightJustified",
        TextAlign::CenterJustify => "CenterJustified",
    }
}

fn tab_align_id(align: TabAlign) -> &'static str {
    match align {
        TabAlign::Left => "LeftAlign",
        TabAlign::Center => "CenterAlign",
        TabAlign::Right => "RightAlign",
        TabAlign::Decimal => "DecimalAlign",
    }
}

fn vertical_justification_id(value: VerticalJustification) -> &'static str {
    match value {
        VerticalJustification::Top => "TopAlign",
        VerticalJustification::Center => "CenterAlign",
        VerticalJustification::Bottom => "BottomAlign",
        VerticalJustification::Justify => "JustifyAlign",
    }
}
