//! Annotation text rendering and layer lowering tests (design 09, audit 13
//! pass 3): text extraction, horizontal/vertical PSM text blocks, PPS layer
//! wrapping, OCG/SVG layers and typed diagnostics.

use std::collections::BTreeMap;

use claricle_pdf::model::{Document as PdfDocument, Value as PdfValue};

use arrolio::annotation_lanes::{annotation_text_block_id, place_annotations, render_annotations};
use arrolio::common::{Alignment, Direction, Length, Rect};
use arrolio::content::{
    annotation_plain_text, inlines_plain_text, Annotation, Content, Inline, Link, Meta, NoteRef,
    Payload, Ruby, Span, Target, TextInline, ValueOrInlines, Xref, XrefTarget,
};
use arrolio::diagnostics::Severity;
use arrolio::engine::layout_flowables_with_context;
use arrolio::flow_context::FlowContext;
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::layoutspec::{
    Collision, LaneKind, LaneOrientation, LaneSpec, LayoutSpec, Margins, PageMaster, PageSize,
    PageSizeName,
};
use arrolio::pps::{lower_psm_with_diagnostics, AnnotationOpKind, Op};
use arrolio::psm::{
    BoxItem, DocumentInfo, LayoutDocument, Line, LineKind, Orientation, Page, Region, Run,
    StructNamespace, StructNode, TextBlock, TextDirection, TextRun,
};
use arrolio::render_pdf::{render_document_with_report, PdfPage};
use arrolio::render_svg::render_svg;
use arrolio::textlayout::ParagraphRun;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn vertical_style() -> TextStyle {
    TextStyle {
        font_name: "Han-Corpus".to_string(),
        font_size: 10.0,
        align: Alignment::Left,
        writing_mode: arrolio::common::WritingMode::TbRl,
        ..TextStyle::default()
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: Some("doc-1".to_string()),
        title: "註解測試".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

fn lane_spec(kind: LaneKind) -> LaneSpec {
    LaneSpec {
        lane: kind,
        size_ratio: Some(0.5),
        gap: Some(Length::Float(2.0)),
        orientation: Some(LaneOrientation::Upright),
        collision: Some(Collision::Stack),
        allow_break: None,
    }
}

fn layout_spec(lanes: Vec<(&str, LaneSpec)>) -> LayoutSpec {
    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: BTreeMap::new(),
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: Some(
            lanes
                .into_iter()
                .map(|(kind, spec)| (kind.to_string(), spec))
                .collect(),
        ),
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

fn default_lane_spec() -> LayoutSpec {
    layout_spec(vec![
        ("pron", lane_spec(LaneKind::Over)),
        ("commentary", lane_spec(LaneKind::Margin)),
        ("translation", lane_spec(LaneKind::InlineAfter)),
        ("see-also", lane_spec(LaneKind::Marker)),
    ])
}

#[allow(clippy::too_many_arguments)]
fn annotation(
    id: &str,
    kind: &str,
    node: &str,
    start: u32,
    end: u32,
    value: Option<ValueOrInlines>,
    payload: Option<Payload>,
    layer: Option<&str>,
) -> Annotation {
    Annotation {
        id: id.to_string(),
        target: Target::char_range(node, start, end),
        kind: kind.to_string(),
        params: None,
        headword: None,
        payload,
        value,
        layer: layer.map(str::to_string),
        order: None,
        display_order: None,
        contributor: None,
    }
}

fn make_content(annotations: Vec<Annotation>) -> Content {
    Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            id: Some("doc-1".to_string()),
            title: Some("註解測試".to_string()),
            lang: Some("zh-Hant".to_string()),
            direction: Some(Direction::Ltr),
            genre: None,
            contributors: None,
            extra: serde_json::Map::new(),
        },
        body: Vec::new(),
        annotations: Some(annotations),
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    }
}

/// Lays out one vertical column `靜夜思` with anchor node `v-0`.
fn vertical_document(spec: &LayoutSpec) -> LayoutDocument {
    let flowables: Vec<Flowable> =
        vec![
            TextFlowable::new(vec![ParagraphRun::plain("靜夜思", 10.0)], vertical_style())
                .with_anchor_id("v-0")
                .into(),
        ];
    let mut context = FlowContext::new();
    layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(spec),
        &mut context,
    )
}

fn placed<'a>(document: &'a LayoutDocument, id: &str) -> &'a arrolio::psm::PlacedAnnotation {
    document
        .annotations
        .iter()
        .find(|placed| placed.annotation == id)
        .unwrap_or_else(|| panic!("annotation `{id}` was not placed"))
}

fn annotation_block<'a>(document: &'a LayoutDocument, id: &str) -> &'a TextBlock {
    let block_id = annotation_text_block_id(id);
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                if let BoxItem::TextBlock(block) = item {
                    if block.id == block_id {
                        return block;
                    }
                }
            }
        }
    }
    panic!("annotation block `{block_id}` was not rendered")
}

fn sample_annotations() -> Vec<Annotation> {
    vec![
        annotation(
            "a-pron",
            "pron",
            "v-0",
            0,
            2,
            Some(ValueOrInlines::Text("注音".to_string())),
            None,
            Some("scholar-a"),
        ),
        annotation(
            "a-comment",
            "commentary",
            "v-0",
            0,
            1,
            Some(ValueOrInlines::Text("批".to_string())),
            None,
            Some("scholar-b"),
        ),
        annotation(
            "a-trans",
            "translation",
            "v-0",
            0,
            1,
            Some(ValueOrInlines::Text("白".to_string())),
            None,
            Some("scholar-a"),
        ),
        annotation(
            "a-marker",
            "see-also",
            "v-0",
            0,
            1,
            Some(ValueOrInlines::Text("1".to_string())),
            None,
            None,
        ),
    ]
}

// ---------------------------------------------------------------------------
// Text extraction
// ---------------------------------------------------------------------------

#[test]
fn annotation_plain_text_extracts_value_and_payload_variants() {
    let value_text = annotation(
        "a1",
        "pron",
        "v-0",
        0,
        1,
        Some(ValueOrInlines::Text("  míng  ".to_string())),
        None,
        None,
    );
    assert_eq!(annotation_plain_text(&value_text).as_deref(), Some("míng"));

    let inlines = vec![
        Inline::Text(TextInline {
            text: "A".to_string(),
        }),
        Inline::Span(Span {
            id: None,
            role: "em".to_string(),
            inlines: vec![Inline::Text(TextInline {
                text: "B".to_string(),
            })],
        }),
        Inline::Link(Link {
            target: "https://example.org".to_string(),
            inlines: vec![Inline::Text(TextInline {
                text: "C".to_string(),
            })],
        }),
        Inline::Xref(Xref {
            target: XrefTarget::Text("ignored".to_string()),
            text: Some("D".to_string()),
        }),
        Inline::Xref(Xref {
            target: XrefTarget::Text("E".to_string()),
            text: None,
        }),
        Inline::NoteRef(NoteRef {
            annotation_id: "N".to_string(),
        }),
        Inline::Ruby(Ruby {
            base: vec![Inline::Text(TextInline {
                text: "R".to_string(),
            })],
            annotation: vec![Inline::Text(TextInline {
                text: "reading".to_string(),
            })],
        }),
    ];
    // Ruby flattens to its base text; spans/links recurse; xrefs use their
    // display text or text target; note refs contribute their annotation id.
    assert_eq!(inlines_plain_text(&inlines), "ABCDENR");
    let value_inlines = annotation(
        "a2",
        "meaning",
        "v-0",
        0,
        1,
        Some(ValueOrInlines::Inlines(inlines)),
        None,
        None,
    );
    assert_eq!(
        annotation_plain_text(&value_inlines).as_deref(),
        Some("ABCDENR")
    );

    let payload_text = annotation(
        "a3",
        "meaning",
        "v-0",
        0,
        1,
        None,
        Some(Payload::Text("  payload text  ".to_string())),
        None,
    );
    assert_eq!(
        annotation_plain_text(&payload_text).as_deref(),
        Some("payload text")
    );

    let payload_inlines = annotation(
        "a4",
        "meaning",
        "v-0",
        0,
        1,
        None,
        Some(Payload::Inlines(vec![Inline::Text(TextInline {
            text: "inline payload".to_string(),
        })])),
        None,
    );
    assert_eq!(
        annotation_plain_text(&payload_inlines).as_deref(),
        Some("inline payload")
    );

    let payload_image = annotation(
        "a5",
        "skqs-variant",
        "v-0",
        0,
        1,
        None,
        Some(Payload::Image(arrolio::common::ImageRef {
            resource: "img/glyph.png".to_string(),
            alt: Some("glyph".to_string()),
            width: None,
            height: None,
        })),
        None,
    );
    assert_eq!(annotation_plain_text(&payload_image), None);

    // Value wins when both are present; an empty value falls back to payload.
    let both = annotation(
        "a6",
        "meaning",
        "v-0",
        0,
        1,
        Some(ValueOrInlines::Text("value".to_string())),
        Some(Payload::Text("payload".to_string())),
        None,
    );
    assert_eq!(annotation_plain_text(&both).as_deref(), Some("value"));
    let empty_value = annotation(
        "a7",
        "meaning",
        "v-0",
        0,
        1,
        Some(ValueOrInlines::Text("   ".to_string())),
        Some(Payload::Text("payload".to_string())),
        None,
    );
    assert_eq!(
        annotation_plain_text(&empty_value).as_deref(),
        Some("payload")
    );

    let empty = annotation("a8", "meaning", "v-0", 0, 1, None, None, None);
    assert_eq!(annotation_plain_text(&empty), None);
}

// ---------------------------------------------------------------------------
// Horizontal and vertical text blocks
// ---------------------------------------------------------------------------

#[test]
fn renders_horizontal_and_vertical_annotation_text_blocks() {
    let spec = default_lane_spec();
    let mut document = vertical_document(&spec);
    let content = make_content(sample_annotations());
    let placement = place_annotations(&mut document, &content, &spec);
    assert!(placement.is_empty(), "placement: {placement:?}");

    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert!(diagnostics.is_empty(), "render: {diagnostics:?}");
    assert!(
        document.diagnostics.is_empty(),
        "unexpected ledger diagnostics: {:?}",
        document.diagnostics
    );

    let expected_direction = [
        ("a-pron", "over", TextDirection::Ttb),
        ("a-comment", "margin", TextDirection::Ltr),
        ("a-trans", "inline_after", TextDirection::Ttb),
        ("a-marker", "marker", TextDirection::Ttb),
    ];
    for (id, lane, direction) in expected_direction {
        let placed_annotation = placed(&document, id);
        assert_eq!(placed_annotation.lane, lane);
        let block = annotation_block(&document, id);
        assert_eq!(block.id, format!("ann-{id}"));
        assert_eq!(block.role.as_deref(), Some("annotation"));
        assert_eq!(block.rect, placed_annotation.rect);
        assert_eq!(block.layer, placed_annotation.layer);
        assert!(!block.lines.is_empty(), "{id}: empty annotation block");

        let rect = placed_annotation.rect;
        let mut saw_run = false;
        for line in &block.lines {
            assert!(
                line.baseline.x >= rect.x - 1e-6
                    && line.baseline.x <= rect.x + rect.width + 1e-6
                    && line.baseline.y >= rect.y - 1e-6
                    && line.baseline.y <= rect.y + rect.height + 1e-6,
                "{id}: line baseline {} outside rect {rect:?}",
                line.id
            );
            assert!(line.size.width.is_finite() && line.size.height.is_finite());
            for run in &line.items {
                let Run::TextRun(run) = run else {
                    panic!("{id}: expected a text run");
                };
                saw_run = true;
                let text = run.text.as_deref().expect("run text");
                assert_eq!(run.direction, direction, "{id}: run direction");
                assert_eq!(
                    run.advances.as_ref().map(Vec::len),
                    Some(text.chars().count()),
                    "{id}: per-character advances for {text:?}"
                );
                assert!(
                    run.advances.as_ref().is_some_and(|advances| advances
                        .iter()
                        .all(|advance| advance.is_finite() && *advance > 0.0)),
                    "{id}: positive advances for {text:?}"
                );
                assert_eq!(run.font, "Han-Corpus");
                assert_eq!(run.size, 5.0, "{id}: font size = 10 * 0.5");
            }
        }
        assert!(saw_run, "{id}: no text runs");
    }

    // The block for a vertical column lane is vertical-writing; the margin
    // lane stays horizontal.
    let over = annotation_block(&document, "a-pron");
    assert_eq!(
        over.style.as_ref().and_then(|style| style.writing_mode),
        Some(arrolio::common::WritingMode::TbRl)
    );
    let comment = annotation_block(&document, "a-comment");
    assert_eq!(
        comment.style.as_ref().and_then(|style| style.writing_mode),
        Some(arrolio::common::WritingMode::LrTb)
    );

    // Deterministic double-run: rendering an already-rendered document is a
    // no-op and a second fresh layout produces identical blocks.
    let again = render_annotations(&mut document, &content, Some(&spec));
    assert!(again.is_empty());
    let first_json = serde_json::to_value(&document).expect("serializes");
    let mut document2 = vertical_document(&spec);
    place_annotations(&mut document2, &content, &spec);
    render_annotations(&mut document2, &content, Some(&spec));
    let second_json = serde_json::to_value(&document2).expect("serializes");
    assert_eq!(first_json, second_json);
}

// ---------------------------------------------------------------------------
// Layer lowering, PDF OCGs and SVG layer groups
// ---------------------------------------------------------------------------

#[test]
fn lowering_wraps_annotation_text_in_balanced_layers_and_note_spans() {
    let spec = default_lane_spec();
    let mut document = vertical_document(&spec);
    let content = make_content(sample_annotations());
    place_annotations(&mut document, &content, &spec);
    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert!(diagnostics.is_empty(), "render: {diagnostics:?}");

    let (pps, pps_diagnostics) = lower_psm_with_diagnostics(&document);
    assert!(
        pps_diagnostics.is_empty(),
        "lowering diagnostics: {pps_diagnostics:?}"
    );
    assert_eq!(pps.len(), 1);
    let page = &pps[0];
    assert_eq!(
        page.resources
            .layers
            .as_ref()
            .map(|layers| layers.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["scholar-a".to_string(), "scholar-b".to_string()])
    );

    // Balanced layers and note annotation spans; every annotation glyph run
    // sits inside the matching layer span.
    let mut depth = 0i32;
    let mut open_annotation: Option<String> = None;
    let mut open_layer: Option<String> = None;
    let mut layer_span_glyphs: BTreeMap<String, usize> = BTreeMap::new();
    let mut note_ids: Vec<String> = Vec::new();
    for op in &page.ops {
        match op {
            Op::BeginLayer { layer, .. } => {
                assert_eq!(depth, 0, "layers must not nest in this fixture");
                depth += 1;
                open_layer = Some(layer.clone());
            }
            Op::EndLayer { layer } => {
                assert_eq!(depth, 1);
                assert_eq!(layer.as_deref(), open_layer.as_deref());
                depth -= 1;
                open_layer = None;
            }
            Op::BeginAnnotation { kind, id, rect, .. } => {
                assert_eq!(*kind, AnnotationOpKind::Note);
                let id = id.clone().expect("annotation id");
                assert!(rect.is_some());
                open_annotation = Some(id.clone());
                note_ids.push(id);
            }
            Op::EndAnnotation { id } => {
                assert_eq!(id.as_deref(), open_annotation.as_deref());
                open_annotation = None;
            }
            Op::GlyphText { .. } => {
                if let Some(layer) = &open_layer {
                    *layer_span_glyphs.entry(layer.clone()).or_default() += 1;
                }
            }
            _ => {}
        }
    }
    assert_eq!(depth, 0, "unbalanced layer ops");
    assert!(open_layer.is_none());
    assert!(open_annotation.is_none());
    assert_eq!(note_ids.len(), 4, "one note span per placed annotation");
    assert!(
        layer_span_glyphs.values().all(|count| *count > 0),
        "every layer span contains annotation glyph runs: {layer_span_glyphs:?}"
    );

    // The PPS language round-trips the note annotation op kind.
    let text = arrolio::language::print_pps(page).expect("prints");
    assert!(text.contains("kind: note"), "{text}");
    let parsed = arrolio::language::parse_pps(&text).expect("parses");
    assert_eq!(&parsed, page);
}

fn parse_pdf(bytes: &[u8]) -> PdfDocument {
    assert!(bytes.starts_with(b"%PDF-"));
    claricle_pdf::parse(bytes).expect("PDF parses")
}

fn resolve<'a>(document: &'a PdfDocument, value: &'a PdfValue) -> &'a PdfValue {
    match value {
        PdfValue::Reference { oid, gen } => {
            &document
                .object(*oid, *gen)
                .unwrap_or_else(|| panic!("reference {oid} {gen} resolves"))
                .value
        }
        other => other,
    }
}

#[test]
fn pdf_and_svg_render_annotation_text_inside_layers() {
    let spec = default_lane_spec();
    let mut document = vertical_document(&spec);
    let content = make_content(sample_annotations());
    place_annotations(&mut document, &content, &spec);
    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert!(diagnostics.is_empty(), "render: {diagnostics:?}");
    let (pps, _) = lower_psm_with_diagnostics(&document);
    let page = &pps[0];
    let media = document.pages[0].media_box;

    let pdf_pages = [PdfPage {
        presentation: page,
        width: media.width,
        height: media.height,
    }];
    let report = render_document_with_report(&pdf_pages, None, &[])
        .unwrap_or_else(|error| panic!("renders PDF: {error}"));
    assert!(
        report.diagnostics.is_empty(),
        "PDF diagnostics: {:?}",
        report.diagnostics
    );
    let pdf = parse_pdf(&report.bytes);
    let catalog = resolve(
        &pdf,
        pdf.trailer
            .as_ref()
            .expect("trailer")
            .get(b"Root")
            .expect("Root"),
    );
    let oc_properties = catalog
        .get(b"OCProperties")
        .expect("catalog has /OCProperties");
    let Some(PdfValue::Array(ocgs)) = oc_properties.get(b"OCGs") else {
        panic!("/OCProperties has no /OCGs array");
    };
    assert_eq!(ocgs.len(), 2, "one OCG per distinct annotation layer");

    let page_object = pdf
        .objects
        .values()
        .map(|object| &object.value)
        .find(|value| value.get(b"Type") == Some(&PdfValue::name(b"Page")))
        .expect("page object");
    let contents = resolve(&pdf, page_object.get(b"Contents").expect("page contents"));
    let PdfValue::Stream { bytes, .. } = contents else {
        panic!("page content stream");
    };
    let stream = String::from_utf8_lossy(bytes).into_owned();
    assert!(stream.contains("/OC /MC1 BDC"), "{stream}");
    assert!(stream.contains("/OC /MC2 BDC"), "{stream}");
    // Every layer marked-content sequence contains glyph text before its EMC.
    for segment in stream.split("/OC /").skip(1) {
        let block = segment.split("EMC").next().unwrap_or("");
        assert!(
            block.contains(" Tj"),
            "layer span has no glyph text: {block}"
        );
    }
    assert_eq!(
        stream.matches("/OC /MC").count(),
        3,
        "annotation text blocks with layers render one layer span each"
    );

    // SVG: layer groups with names and the annotation text content.
    let svg = render_svg(page, media.width, media.height);
    assert!(svg.contains("data-layer=\"scholar-a\""));
    assert!(svg.contains("data-layer=\"scholar-b\""));
    assert!(svg.contains("data-layer-name=\"scholar-a\""));
    assert!(svg.contains("data-layer-name=\"scholar-b\""));
    assert!(svg.contains("data-kind=\"note\""));
    assert!(svg.contains("注音"));
    assert!(svg.contains("批"));
    assert!(svg.contains("白"));
    assert!(svg.ends_with("</svg>\n"));
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[test]
fn unrenderable_annotations_emit_typed_diagnostics() {
    // No text: value and payload absent.
    let spec = default_lane_spec();
    let mut document = vertical_document(&spec);
    let content = make_content(vec![annotation(
        "no-text",
        "pron",
        "v-0",
        0,
        1,
        None,
        None,
        Some("scholar-a"),
    )]);
    let placement = place_annotations(&mut document, &content, &spec);
    assert!(placement.is_empty(), "placement: {placement:?}");
    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, "ARO-CONTENT-023");
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(document.diagnostics.len(), 1);
    assert_eq!(document.diagnostics[0].code, "ARO-CONTENT-023");
    assert!(
        document
            .pages
            .iter()
            .flat_map(|page| &page.regions)
            .flat_map(|region| &region.items)
            .all(|item| !matches!(item, BoxItem::TextBlock(block) if block.role.as_deref() == Some("annotation"))),
        "no block is rendered without text"
    );

    // Unresolved anchor: the placed annotation names an anchor that does not
    // exist in the document.
    let mut document = vertical_document(&spec);
    let content = make_content(vec![annotation(
        "dangling",
        "pron",
        "v-0",
        0,
        1,
        Some(ValueOrInlines::Text("音".to_string())),
        None,
        None,
    )]);
    place_annotations(&mut document, &content, &spec);
    document.annotations[0].anchor = "missing-anchor".to_string();
    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, "ARO-PSM-004");
    assert_eq!(diagnostics[0].severity, Severity::Error);

    // Unresolved page: the anchor exists but points at a missing page.
    let mut document = vertical_document(&spec);
    place_annotations(&mut document, &content, &spec);
    let anchor_id = document.annotations[0].anchor.clone();
    if let Some(anchor) = document
        .anchors
        .iter_mut()
        .find(|anchor| anchor.id.as_deref() == Some(anchor_id.as_str()))
    {
        anchor.page = 99;
    }
    let diagnostics = render_annotations(&mut document, &content, Some(&spec));
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0].code, "ARO-PSM-004");
    assert_eq!(diagnostics[0].severity, Severity::Error);
}

// ---------------------------------------------------------------------------
// PSM layer field serde
// ---------------------------------------------------------------------------

fn minimal_psm(text_block: TextBlock) -> LayoutDocument {
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 50.0,
    };
    LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document: DocumentInfo {
            id: None,
            title: "layered".to_string(),
            lang: "en".to_string(),
            direction: Direction::Ltr,
        },
        pages: vec![Page {
            id: None,
            number: 1,
            page_master: "body".to_string(),
            media_box: rect,
            crop_box: None,
            bleed_box: None,
            rotation: None,
            regions: vec![Region {
                name: "body".to_string(),
                rect,
                items: vec![BoxItem::TextBlock(text_block)],
            }],
            character_grid: None,
        }],
        streams: Vec::new(),
        anchors: Vec::new(),
        structure: StructNode {
            id: "struct-root".to_string(),
            role: "Document".to_string(),
            namespace: StructNamespace::Ssn20,
            children: Vec::new(),
            alt: None,
            actual_text: None,
            lang: None,
        },
        annotations: Vec::new(),
        diagnostics: Vec::new(),
    }
}

#[test]
fn psm_text_block_layer_is_optional_and_skipped_when_absent() {
    let line = Line {
        kind: LineKind::Line,
        id: "l1".to_string(),
        baseline: arrolio::common::Point { x: 1.0, y: 2.0 },
        size: arrolio::common::Size {
            width: 10.0,
            height: 10.0,
        },
        items: vec![Run::TextRun(TextRun {
            id: "r1".to_string(),
            font: "Han-Corpus".to_string(),
            size: 5.0,
            text: Some("注".to_string()),
            glyphs: None,
            advances: Some(vec![2.5]),
            offsets: None,
            direction: TextDirection::Ttb,
            orientation: Orientation::Upright,
            style: None,
            decorations: None,
        })],
        align: Some(Alignment::Left),
    };
    let mut block = TextBlock {
        id: "b1".to_string(),
        role: None,
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        },
        lines: vec![line],
        style: None,
        character_grid: None,
        layer: None,
    };
    let plain = serde_json::to_value(minimal_psm(block.clone())).expect("serializes");
    assert!(
        plain["pages"][0]["regions"][0]["items"][0]
            .get("layer")
            .is_none(),
        "layer is skipped when None"
    );

    block.layer = Some("scholar-a".to_string());
    let document = minimal_psm(block);
    let layered = serde_json::to_value(&document).expect("serializes");
    assert_eq!(
        layered["pages"][0]["regions"][0]["items"][0]["layer"],
        "scholar-a"
    );
    let text = arrolio::language::print_psm(&document).expect("prints");
    assert!(text.contains("layer: \"scholar-a\""), "{text}");
    assert_eq!(
        arrolio::language::parse_psm(&text).expect("parses"),
        document
    );
}
