//! Normalized golden manifests for FO-XML → PDF output.
//!
//! The manifest is the cross-implementation comparison contract shared with
//! MXG and eikogram-pdf: PDF structure is read back with `pdf_round_trip`
//! (eikogram-pdf's COS parser), fonts come from the actual PDF font
//! dictionaries, page boxes come from the PDF page tree, and text comes from
//! the laid-out PSM text runs per page.

use std::collections::{BTreeMap, BTreeSet};

use eikogram_pdf::model::{Document, Value};
use serde_json::{json, Value as Json};

use crate::error::Result;
use crate::fo_pdf::{FoOutputProfile, FoRenderOptions, FoRenderReport};
use crate::provenance::sha256_hex;
use crate::psm::{BoxItem, Line, Run, TextRun};

/// Rounds a coordinate to six decimal places (manifest normalization).
fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn round_rect(rect: [f64; 4]) -> [f64; 4] {
    [
        round6(rect[0]),
        round6(rect[1]),
        round6(rect[2]),
        round6(rect[3]),
    ]
}

fn deref<'a>(document: &'a Document, value: &'a Value) -> &'a Value {
    match value {
        Value::Reference { oid, .. } => document
            .objects
            .get(oid)
            .map(|object| &object.value)
            .unwrap_or(value),
        other => other,
    }
}

fn name_text(value: &Value) -> Option<String> {
    match value {
        Value::Name(name) => Some(String::from_utf8_lossy(name).into_owned()),
        _ => None,
    }
}

fn string_bytes(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::LiteralString(bytes) | Value::HexString(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

fn rect_from_value(value: &Value) -> Option<[f64; 4]> {
    let Value::Array(items) = value else {
        return None;
    };
    if items.len() < 4 {
        return None;
    }
    let mut out = [0.0f64; 4];
    for (index, item) in items.iter().take(4).enumerate() {
        out[index] = match item {
            Value::Integer(int) => *int as f64,
            Value::Real(real) => *real,
            _ => return None,
        };
    }
    Some(out)
}

fn page_box(document: &Document, page: &eikogram_pdf::Page<'_>, key: &[u8]) -> Option<[f64; 4]> {
    page.dict()
        .get(key)
        .map(|value| deref(document, value))
        .and_then(rect_from_value)
}

/// Extracts text runs from PSM boxes in layout order.
fn collect_box_text(item: &BoxItem, out: &mut Vec<String>) {
    match item {
        BoxItem::TextBlock(block) => {
            for line in &block.lines {
                collect_line_text(line, out);
            }
        }
        BoxItem::Line(line) => collect_line_text(line, out),
        BoxItem::TextRun(run) => collect_run_text(run, out),
        BoxItem::InlineBox(inline) => {
            if let Some(children) = &inline.children {
                for child in children {
                    collect_box_text(child, out);
                }
            }
        }
        BoxItem::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    if let Some(items) = &cell.items {
                        for child in items {
                            collect_box_text(child, out);
                        }
                    }
                }
            }
        }
        BoxItem::Group(group) => {
            for child in &group.children {
                collect_box_text(child, out);
            }
        }
        _ => {}
    }
}

fn collect_line_text(line: &Line, out: &mut Vec<String>) {
    for item in &line.items {
        match item {
            Run::TextRun(run) => collect_run_text(run, out),
            Run::InlineBox(inline) => {
                if let Some(children) = &inline.children {
                    for child in children {
                        collect_box_text(child, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_run_text(run: &TextRun, out: &mut Vec<String>) {
    if let Some(text) = &run.text {
        if !text.is_empty() {
            out.push(text.clone());
        }
    }
}

fn decode_font_name(raw: &str) -> (String, bool) {
    let bytes = raw.as_bytes();
    if bytes.len() > 7 && bytes[6] == b'+' && bytes[..6].iter().all(u8::is_ascii_uppercase) {
        (raw[7..].to_string(), true)
    } else {
        (raw.to_string(), false)
    }
}

fn font_descriptor<'a>(doc: &'a Document, font: &'a Value) -> Option<&'a Value> {
    if let Some(descriptor) = font.get(b"FontDescriptor") {
        return Some(deref(doc, descriptor));
    }
    if let Some(descendants) = font.get(b"DescendantFonts") {
        let descendants = deref(doc, descendants);
        if let Value::Array(items) = descendants {
            if let Some(first) = items.first() {
                let descendant = deref(doc, first);
                if let Some(descriptor) = descendant.get(b"FontDescriptor") {
                    return Some(deref(doc, descriptor));
                }
                return Some(descendant);
            }
        }
    }
    None
}

fn collect_page_fonts(
    doc: &Document,
    page: &eikogram_pdf::Page<'_>,
    fonts: &mut BTreeMap<String, Json>,
) {
    let Some(resources) = page.resources() else {
        return;
    };
    let resources = deref(doc, resources);
    let Some(font_dict) = resources.get(b"Font") else {
        return;
    };
    let font_dict = deref(doc, font_dict);
    let Value::Dictionary(entries) = font_dict else {
        return;
    };
    for (_, font_ref) in entries {
        let font = deref(doc, font_ref);
        let base = font
            .get(b"BaseFont")
            .and_then(name_text)
            .unwrap_or_else(|| "unknown".to_string());
        let subtype = font
            .get(b"Subtype")
            .and_then(name_text)
            .unwrap_or_else(|| "unknown".to_string());
        let (name, subset) = decode_font_name(&base);
        let embedded = font_descriptor(doc, font).is_some_and(|descriptor| {
            [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
                .iter()
                .any(|key| descriptor.get(key).is_some())
        });
        fonts.insert(
            name.clone(),
            json!({
                "name": name,
                "embedded": embedded,
                "subset": subset,
                "type": subtype,
            }),
        );
    }
}

fn collect_structure_tags(doc: &Document) -> Vec<String> {
    let mut tags = BTreeSet::new();
    for object in doc.objects.values() {
        let value = &object.value;
        if value.get(b"Type").and_then(name_text).as_deref() != Some("StructElem") {
            continue;
        }
        if let Some(tag) = value.get(b"S").and_then(name_text) {
            tags.insert(tag);
        }
    }
    tags.into_iter().collect()
}

fn collect_links(doc: &Document, pages: &[eikogram_pdf::Page<'_>]) -> Vec<Json> {
    let mut links = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let Some(annots) = page.dict().get(b"Annots") else {
            continue;
        };
        let annots = deref(doc, annots);
        let Value::Array(items) = annots else {
            continue;
        };
        for item in items {
            let annot = deref(doc, item);
            if annot.get(b"Subtype").and_then(name_text).as_deref() != Some("Link") {
                continue;
            }
            let rect = annot
                .get(b"Rect")
                .map(|value| deref(doc, value))
                .and_then(rect_from_value)
                .map(round_rect)
                .unwrap_or([0.0; 4]);
            let action = annot.get(b"A").map(|value| deref(doc, value));
            let uri = action
                .and_then(|action| action.get(b"URI"))
                .and_then(string_bytes)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let (target, kind) = match uri {
                Some(uri) => (uri, "external"),
                None => (
                    annot
                        .get(b"Dest")
                        .map(|value| format!("{value:?}"))
                        .unwrap_or_default(),
                    "internal",
                ),
            };
            links.push(json!({
                "page": index + 1,
                "rect": rect,
                "target": target,
                "kind": kind,
            }));
        }
    }
    links
}

fn collect_outline_items(doc: &Document, pages: &[eikogram_pdf::Page<'_>]) -> Vec<Json> {
    let Some(catalog) = doc.catalog() else {
        return Vec::new();
    };
    let Some(outlines) = catalog.get(b"Outlines") else {
        return Vec::new();
    };
    let outlines = deref(doc, outlines);
    let page_index: BTreeMap<i64, u32> = pages
        .iter()
        .enumerate()
        .filter_map(|(index, page)| page.oid().map(|oid| (oid, index as u32 + 1)))
        .collect();
    let mut result = Vec::new();
    let mut current = outlines.get(b"First").map(|value| deref(doc, value));
    while let Some(item) = current {
        let title = item
            .get(b"Title")
            .and_then(string_bytes)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let page = item
            .get(b"Dest")
            .map(|value| deref(doc, value))
            .and_then(|dest| match dest {
                Value::Array(items) => items.first().and_then(|first| match first {
                    Value::Reference { oid, .. } => page_index.get(oid).copied(),
                    Value::Integer(index) => u32::try_from(*index + 1).ok(),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or(1);
        result.push(json!({"level": 1, "title": title, "page": page}));
        current = item.get(b"Next").map(|value| deref(doc, value));
    }
    result
}

fn output_intent(doc: &Document) -> Option<Json> {
    let catalog = doc.catalog()?;
    let intents = catalog.get(b"OutputIntents")?;
    let intents = deref(doc, intents);
    let Value::Array(items) = intents else {
        return None;
    };
    let intent = deref(doc, items.first()?);
    let identifier = intent
        .get(b"OutputConditionIdentifier")
        .and_then(string_bytes)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let condition = intent
        .get(b"OutputCondition")
        .and_then(string_bytes)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let icc_sha256 = intent
        .get(b"DestOutputProfile")
        .map(|value| deref(doc, value))
        .and_then(|profile| match profile {
            Value::Stream { dict, bytes } => Some(sha256_hex(
                &eikogram_pdf::filters::decode_stream(dict, bytes)
                    .unwrap_or_else(|_| bytes.clone()),
            )),
            _ => None,
        });
    Some(json!({
        "identifier": identifier,
        "condition": condition,
        "icc_sha256": icc_sha256,
    }))
}

fn xmp_sha256(doc: &Document) -> Option<String> {
    let catalog = doc.catalog()?;
    let metadata = deref(doc, catalog.get(b"Metadata")?);
    match metadata {
        Value::Stream { dict, bytes } => Some(sha256_hex(
            &eikogram_pdf::filters::decode_stream(dict, bytes).unwrap_or_else(|_| bytes.clone()),
        )),
        _ => None,
    }
}

fn profile_conformance(profile: FoOutputProfile) -> &'static str {
    match profile {
        FoOutputProfile::Pdf => "none",
        FoOutputProfile::PdfA4 => "PDF/A-4",
        FoOutputProfile::PdfA4f => "PDF/A-4f",
        FoOutputProfile::PdfA4e => "PDF/A-4e",
        FoOutputProfile::PdfUa2 => "PDF/UA-2",
        FoOutputProfile::WtpdfReuse => "WTPDF 1.0 reuse",
        FoOutputProfile::WtpdfAccessibility => "WTPDF 1.0 accessibility",
        FoOutputProfile::PdfA2b => "PDF/A-2b",
        FoOutputProfile::PdfX4 => "PDF/X-4",
        FoOutputProfile::PdfX1a2003 => "PDF/X-1a:2003",
    }
}

fn severity_label(severity: crate::diagnostics::Severity) -> &'static str {
    match severity {
        crate::diagnostics::Severity::Error => "error",
        crate::diagnostics::Severity::Warning => "warning",
        crate::diagnostics::Severity::Info => "info",
    }
}

/// Builds the normalized golden manifest JSON for an FO-XML → PDF render.
pub fn normalized_manifest_json(
    fo_xml: &str,
    fixture_name: &str,
    options: &FoRenderOptions,
    report: &FoRenderReport,
) -> Result<String> {
    let document = crate::pdf_round_trip::parse_pdf(&report.bytes)?;
    let pages = document.pages();

    let mut geometry = Vec::with_capacity(pages.len());
    let mut page_sizes = Vec::with_capacity(pages.len());
    let mut fonts: BTreeMap<String, Json> = BTreeMap::new();
    let mut texts_by_page: Vec<Vec<String>> = Vec::with_capacity(report.psm.pages.len());
    for (index, page) in pages.iter().enumerate() {
        let media = page
            .media_box()
            .or_else(|| page_box(&document, page, b"MediaBox"))
            .unwrap_or([0.0, 0.0, 0.0, 0.0]);
        let media = round_rect(media);
        page_sizes.push(json!([
            round6(media[2] - media[0]),
            round6(media[3] - media[1])
        ]));
        let crop = page_box(&document, page, b"CropBox").map(round_rect);
        let bleed = page_box(&document, page, b"BleedBox").map(round_rect);
        let trim = page_box(&document, page, b"TrimBox")
            .or_else(|| page_box(&document, page, b"ArtBox"))
            .map(round_rect);
        geometry.push(json!({
            "page": index + 1,
            "media_box": media,
            "crop_box": crop,
            "bleed_box": bleed,
            "trim_box": trim,
        }));
        collect_page_fonts(&document, page, &mut fonts);
        let mut texts = Vec::new();
        if let Some(psm_page) = report.psm.pages.get(index) {
            for region in &psm_page.regions {
                for item in &region.items {
                    collect_box_text(item, &mut texts);
                }
            }
        }
        texts_by_page.push(texts);
    }
    let text_hashes: Vec<String> = texts_by_page
        .iter()
        .map(|texts| sha256_hex(texts.join("\n").as_bytes()))
        .collect();

    let mut diagnostics: BTreeMap<(String, String), usize> = BTreeMap::new();
    for diagnostic in &report.diagnostics {
        let key = (
            diagnostic.code.clone(),
            severity_label(diagnostic.severity).to_string(),
        );
        *diagnostics.entry(key).or_insert(0) += 1;
    }
    let diagnostics: Vec<Json> = diagnostics
        .into_iter()
        .map(
            |((code, severity), count)| json!({"code": code, "severity": severity, "count": count}),
        )
        .collect();

    let mut metadata = serde_json::Map::new();
    if let Some(title) = &options.metadata.title {
        metadata.insert("title".to_string(), json!(title));
    }
    if let Some(author) = &options.metadata.author {
        metadata.insert("author".to_string(), json!(author));
    }
    if let Some(lang) = &options.metadata.lang {
        metadata.insert("lang".to_string(), json!(lang));
    }
    let mut input_options = serde_json::Map::new();
    input_options.insert("profile".to_string(), json!(options.profile.name()));
    if !metadata.is_empty() {
        input_options.insert("metadata".to_string(), Json::Object(metadata));
    }
    if !options.font_dirs.is_empty() {
        input_options.insert(
            "font_dirs".to_string(),
            json!(options
                .font_dirs
                .iter()
                .map(|path| path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned()))
                .collect::<Vec<_>>()),
        );
    }
    if !options.font_paths.is_empty() {
        let mut normalized = serde_json::Map::new();
        for (name, path) in &options.font_paths {
            let basename = std::path::Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            normalized.insert(name.clone(), json!(basename));
        }
        input_options.insert("font_paths".to_string(), Json::Object(normalized));
    }

    let manifest = json!({
        "fixture": fixture_name,
        "fo_sha256": sha256_hex(fo_xml.as_bytes()),
        "input_options": Json::Object(input_options),
        "pdf": {
            "pages": pages.len(),
            "page_size_pt": page_sizes,
            "page_texts_sha256_by_page": text_hashes,
            "geometry_boxes": geometry,
            "fonts": fonts.into_values().collect::<Vec<_>>(),
            "outlines": collect_outline_items(&document, &pages),
            "links": collect_links(&document, &pages),
            "images": Vec::<Json>::new(),
            "structure_tags": collect_structure_tags(&document),
            "profile": {
                "name": options.profile.name(),
                "conformance": profile_conformance(options.profile),
                "output_intent": output_intent(&document),
                "xmp_sha": xmp_sha256(&document),
            },
        },
        "diagnostics": diagnostics,
        "deterministic_run_sha256": sha256_hex(&report.bytes),
        "tool": {
            "name": "arrolio",
            "version": env!("CARGO_PKG_VERSION"),
        },
    });
    let mut text = crate::canonical::canonical_json(&manifest)?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Builds the normalized manifest for an existing report and FO source.
pub fn manifest_from_report(
    fo_xml: &str,
    fixture_name: &str,
    options: &FoRenderOptions,
    report: &FoRenderReport,
) -> Result<String> {
    normalized_manifest_json(fo_xml, fixture_name, options, report)
}
