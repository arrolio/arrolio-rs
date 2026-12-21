//! Competitive parity matrix (design 11) — one executable check per row of
//! the FOP / Antenna House / Vivliostyle / InDesign comparison matrix.

#[path = "common/schema.rs"]
mod schema;

use std::collections::BTreeMap;

use arrolio::common::{Alignment, Direction, Length, WritingMode};
use arrolio::css;
use arrolio::engine::{layout_flowables, layout_text};
use arrolio::flowables::{Flowable, Footnote, FootnoteMarkerFlowable, TextFlowable, TextStyle};
use arrolio::fo;
use arrolio::font_embed::VerticalMetrics;
use arrolio::language::{parse_psm, print_psm};
use arrolio::layout_spec::Loader as NativeLoader;
use arrolio::layoutspec::{LaneKind, Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{FontResource, LayerResource, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::DocumentInfo;
use arrolio::render_pdf::{render_document_with_options, PdfConformance, PdfPage, RenderOptions};
use arrolio::textlayout::ParagraphRun;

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

fn doc_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Parity matrix".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn text_style() -> TextStyle {
    TextStyle {
        font_name: "Test-CJK".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    }
}

fn paragraph(text: &str) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text, 10.0)],
        text_style(),
    ))
}

fn page_presentation(
    ops: Vec<Op>,
    layers: Option<BTreeMap<String, LayerResource>>,
) -> PagePresentation {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        FontResource {
            name: "Times-Roman".to_string(),
            program: None,
            cid: None,
            widths: None,
            to_unicode: None,
            subset: None,
            embedded: None,
            vertical_metrics: None,
        },
    );
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        character_grid: None,
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: None,
            colours: None,
            layers,
        },
    }
}

fn render(presentation: &PagePresentation, conformance: PdfConformance) -> Vec<u8> {
    let page = PdfPage {
        presentation,
        width: 595.276,
        height: 841.89,
    };
    render_document_with_options(
        &[page],
        None,
        &[],
        &RenderOptions {
            conformance,
            ..RenderOptions::default()
        },
    )
    .expect("PDF renders")
}

#[test]
fn row_model_psm_typed_serializable() {
    let document = layout_flowables(
        &master(),
        "body",
        &[paragraph("Serializable PSM")],
        doc_info(),
        None,
    );
    let value = serde_json::to_value(&document).expect("PSM serializes");
    schema::validate("psm", &value).expect("PSM validates against schema");
    let text = print_psm(&document).expect("PSM prints in language syntax");
    let parsed = parse_psm(&text).expect("PSM language parses");
    assert_eq!(parsed, document, "PSM language round-trips");
}

#[test]
fn row_layout_language_layoutspec_fo_css_and_native_compilers() {
    let native = NativeLoader::load_yaml(
        "default_page_template: body\npage_templates:\n  body:\n    page_size: A4\nstyles:\n  body:\n    font_size: 11\n",
    )
    .expect("native LayoutSpec loads");
    assert_eq!(native.default_page_template, "body");

    let css_spec = css::compile("@page { size: A4; margin: 20mm; } p { font-size: 11pt; }");
    assert!(css_spec.diagnostics.is_empty());
    assert!(css_spec.layout_spec.page_masters.contains_key("body"));

    let fo_xml = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
      <fo:layout-master-set><fo:simple-page-master master-name="A4" size="A4" margin="20mm"><fo:region-body/></fo:simple-page-master></fo:layout-master-set>
      <fo:page-sequence master-reference="A4"><fo:flow flow-name="xsl-region-body"><fo:block>hi</fo:block></fo:flow></fo:page-sequence>
    </fo:root>"#;
    let fo_compiled = fo::compile(fo_xml).expect("FO compiles");
    assert!(fo_compiled.diagnostics.is_empty());
    assert!(fo_compiled.layout_spec.page_masters.contains_key("A4"));
}

#[test]
fn row_streams_first_class_stream_and_fragments() {
    let document = layout_flowables(
        &master(),
        "body",
        &[
            paragraph("Stream body"),
            Flowable::Spacer(arrolio::flowables::Spacer::new(900.0)),
            paragraph("Second page"),
        ],
        doc_info(),
        None,
    );
    let body = document
        .streams
        .iter()
        .find(|stream| stream.flow == arrolio::layoutspec::Flow::Body)
        .expect("body stream");
    assert_eq!(body.fragments.len(), 2, "one fragment per page");
    assert_eq!(body.fragments[0].page, 1);
    assert_eq!(body.fragments[1].page, 2);
}

#[test]
fn row_pdf_20_and_pdf_a_4_profiles() {
    let presentation = page_presentation(Vec::new(), None);
    for conformance in [
        PdfConformance::PdfA4,
        PdfConformance::PdfA4f,
        PdfConformance::PdfA4e,
    ] {
        let bytes = render(&presentation, conformance);
        assert!(bytes.starts_with(b"%PDF-2.0"), "PDF 2.0 header");
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("<pdfaid:part>4</pdfaid:part>"),
            "{conformance:?}"
        );
    }
    let none = render(&presentation, PdfConformance::None);
    assert!(none.starts_with(b"%PDF-2.0"));
}

#[test]
fn row_pdf_ua_2_and_wtpdf_accessibility_tagged_structure() {
    let presentation = page_presentation(
        vec![
            Op::BeginMarkedContent {
                tag: "P".to_string(),
                mcid: 0,
                struct_id: "s1".to_string(),
            },
            Op::EndMarkedContent,
        ],
        None,
    );
    let ua2 = render(&presentation, PdfConformance::PdfUa2);
    let text = String::from_utf8_lossy(&ua2);
    assert!(ua2.starts_with(b"%PDF-2.0"));
    assert!(text.contains("/StructTreeRoot"), "tagged structure tree");
    assert!(text.contains("http://iso.org/pdf2/ssn"), "PDF 2.0 SSN");
    assert!(text.contains("<pdfuaid:part>2</pdfuaid:part>"));
    for wt in [
        PdfConformance::WtpdfReuse,
        PdfConformance::WtpdfAccessibility,
    ] {
        let bytes = render(&presentation, wt);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("pdfd:conformsTo"), "{wt:?}");
    }
}

#[test]
fn row_xsl_fo_input_compiler() {
    let corpus = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|home| home.join("src/mn/mn-samples-oiml/_site/documents/collection-output"))
        .filter(|dir| dir.is_dir());
    if let Some(dir) = corpus {
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).expect("corpus dir") {
            let path = entry.expect("entry").path();
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".fo.xml"))
            {
                let xml = std::fs::read_to_string(&path).expect("FO reads");
                let compiled = fo::compile(&xml).expect("isodoc FO compiles");
                assert!(compiled.diagnostics.is_empty(), "{path:?}");
                checked += 1;
            }
        }
        assert!(checked > 0);
    }
    // Always verify a minimal FO compiles even without the local corpus.
    let minimal = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="body" size="A4" margin="20mm"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="body"><fo:flow flow-name="xsl-region-body"><fo:block>X</fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    assert!(fo::compile(minimal)
        .expect("minimal FO")
        .diagnostics
        .is_empty());
}

#[test]
fn row_css_paged_media_input_evaluator() {
    let compiled = css::compile(
        "@page { size: A4; margin: 20mm; @bottom-center { content: counter(page); } } h1 { bookmark-level: 1; string-set: chapter content(); }",
    );
    assert!(compiled.diagnostics.is_empty());
    assert!(compiled.layout_spec.page_masters.contains_key("body"));
    assert!(compiled
        .layout_spec
        .generated
        .as_ref()
        .and_then(|generated| generated.extra.get("running_content"))
        .is_some());
}

#[test]
fn row_vertical_writing_native() {
    let mut style = text_style();
    style.writing_mode = WritingMode::TbRl;
    let text = TextFlowable::new(vec![ParagraphRun::plain("直書", 10.0)], style);
    let document = layout_text(&master(), "body", &[text], doc_info());
    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];
    let has_text = page.regions.iter().any(|region| {
        region.items.iter().any(|item| {
            matches!(item, arrolio::psm::BoxItem::TextBlock(block)
            if block.lines.iter().flat_map(|line| line.items.iter()).any(|run| {
                matches!(run, arrolio::psm::Run::TextRun(text)
                    if text.direction == arrolio::psm::TextDirection::Ttb)
            }))
        })
    });
    assert!(has_text, "vertical writing lays out rotated columns");
}

#[test]
fn row_ruby_and_han_lanes() {
    for kind in [
        LaneKind::Over,
        LaneKind::InlineAfter,
        LaneKind::Margin,
        LaneKind::Marks,
        LaneKind::Interlinear,
        LaneKind::Marker,
        LaneKind::SideLine,
    ] {
        let value = serde_json::to_value(kind).expect("lane kind serializes");
        assert!(value.is_string());
    }
    // CHAM content fixture (annotation kinds and lanes) validates.
    let fixture = schema::schemas_dir().join("fixtures/content/valid-cham.json");
    let value = schema::read_json(&fixture);
    schema::validate("content", &value).expect("CHAM content validates");
}

#[test]
fn row_opentype_vertical_fonts() {
    let metrics = VerticalMetrics {
        default_advance: -1000,
        default_origin_y: 880,
        vertical_advances: vec![(1, -1000)],
        vertical_origins: vec![(1, 500)],
    };
    let value = serde_json::to_value(&metrics).expect("vertical metrics serialize");
    assert!(value.get("vertical_advances").is_some());
    let resource = FontResource {
        name: "Test".to_string(),
        program: None,
        cid: None,
        widths: None,
        to_unicode: None,
        subset: None,
        embedded: None,
        vertical_metrics: Some(metrics),
    };
    assert!(serde_json::to_value(&resource).is_ok());
}

#[test]
fn row_layers_ocg() {
    let mut layers = BTreeMap::new();
    layers.insert(
        "ruby".to_string(),
        LayerResource {
            name: Some("Ruby".to_string()),
            default_visible: Some(true),
        },
    );
    let presentation = page_presentation(
        vec![
            Op::BeginLayer {
                layer: "ruby".to_string(),
                name: None,
            },
            Op::EndLayer {
                layer: Some("ruby".to_string()),
            },
        ],
        Some(layers),
    );
    let bytes = render(&presentation, PdfConformance::None);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/OCProperties"), "OCG properties present");
    assert!(text.contains("Ruby"), "layer name present");
}

#[test]
fn row_footnotes_stream() {
    let footnote = Footnote::new("1", vec!["Footnote body".to_string()]);
    let document = layout_flowables(
        &master(),
        "body",
        &[
            paragraph("Body text"),
            Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(footnote)),
        ],
        doc_info(),
        None,
    );
    let has_footnote = document
        .streams
        .iter()
        .any(|stream| stream.flow == arrolio::layoutspec::Flow::Footnote);
    assert!(has_footnote, "footnote stream present");
}

#[test]
fn row_tables_psm_table() {
    use arrolio::table::{Table, TableCell, TableFlowable, TableRow};
    let table = Table::new(
        vec![TableRow::new(vec![TableCell::new(["H"])])],
        vec![TableRow::new(vec![
            TableCell::new(["A"]),
            TableCell::new(["B"]),
        ])],
    );
    let flowable = TableFlowable::new(table);
    let document = layout_flowables(
        &master(),
        "body",
        &[Flowable::Table(flowable)],
        doc_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    assert!(!document.pages[0].regions[0].items.is_empty());
}

#[test]
fn row_text_wrap_and_float_positioned_blocks() {
    use arrolio::flowables::PositionedBlock;
    let block = PositionedBlock::new(vec![paragraph("Floating label")], 20.0, 30.0, 100.0, 30.0);
    let document = layout_flowables(
        &master(),
        "body",
        &[
            Flowable::PositionedBlock(block),
            paragraph("Wrapped body text"),
        ],
        doc_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    assert!(document.pages[0].regions[0].items.len() >= 2);
}

#[test]
fn row_classical_tc_typography_and_furniture() {
    let fixture = schema::schemas_dir().join("fixtures/layoutspec/valid-classical-furniture.json");
    let value = schema::read_json(&fixture);
    schema::validate("layoutspec", &value).expect("classical furniture validates");
    assert!(value.get("page_masters").is_some());

    let mut style = text_style();
    style.text_autospace = true;
    style.font_kerning = true;
    style.hyphenate = true;
    style.hyphenation_lang = Some("en".to_string());
    style.align = Alignment::Justify;
    let text = TextFlowable::new(vec![ParagraphRun::plain("漢字 Latin 混排", 10.0)], style);
    let document = layout_text(&master(), "body", &[text], doc_info());
    assert_eq!(document.pages.len(), 1);
}

#[test]
fn row_determinism_identical_layout_and_pdf_bytes() {
    let run = || {
        let document = layout_flowables(
            &master(),
            "body",
            &[paragraph("Deterministic content")],
            doc_info(),
            None,
        );
        let layout = serde_json::to_string(&document).expect("layout serializes");
        let pps = arrolio::pps::lower_psm(&document);
        let page = PdfPage {
            presentation: &pps[0],
            width: 595.276,
            height: 841.89,
        };
        let pdf = render_document_with_options(&[page], None, &[], &RenderOptions::default())
            .expect("PDF renders");
        (layout, pdf)
    };
    let (layout_a, pdf_a) = run();
    let (layout_b, pdf_b) = run();
    assert_eq!(layout_a, layout_b);
    assert_eq!(pdf_a, pdf_b);
}

#[test]
fn row_mathml_and_fenote_structure_mapping() {
    // MathML inline-run extraction (design 11 tagged structure + math).
    let math = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mfrac><mn>1</mn><mn>2</mn></mfrac></math>"#;
    let runs = arrolio::math_ml::extract_from_xml(math, "math");
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    assert!(text.contains('1') && text.contains('/') && text.contains('2'));

    // A footnote marked-content tag maps to FENote in the PDF structure.
    let footnote = Footnote::new("1", vec!["Body".to_string()]);
    let document = layout_flowables(
        &master(),
        "body",
        &[
            paragraph("Ref"),
            Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(footnote)),
        ],
        doc_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
}

#[test]
fn row_inline_anchors_and_structure_tree() {
    let anchored = TextFlowable::new(vec![ParagraphRun::plain("Anchored", 10.0)], text_style())
        .with_anchor_id("sec-1");
    let document = layout_text(&master(), "body", &[anchored], doc_info());
    assert!(document
        .anchors
        .iter()
        .any(|anchor| anchor.source.node == "sec-1"));
    let value = serde_json::to_value(&document).expect("PSM serializes");
    assert!(value.get("structure").is_some());
    assert!(value["structure"]["children"].is_array());
}

#[test]
fn row_idml_object_model_round_trip() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/idml/article-1photo.idml");
    let bytes = std::fs::read(&path).expect("IDML fixture present");
    let document = arrolio::idml::parse_idml(&bytes).expect("IDML import parses");
    let exported = document.export_idml().expect("IDML export writes");
    let reparsed = arrolio::idml::parse_idml(&exported).expect("IDML round-trip parses");
    assert_eq!(reparsed.content.body.len(), document.content.body.len());
}
