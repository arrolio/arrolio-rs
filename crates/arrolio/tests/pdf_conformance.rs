use std::collections::BTreeMap;

use arrolio::common::{Point, Style};
use arrolio::pps::{FontResource, GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_pdf::{
    render_document, render_document_with_options, render_document_with_options_and_report,
    DocumentMetadata, PdfConformance, PdfPage, RenderOptions,
};
use claricle_pdf::model::{Document, Value};

fn times_fonts() -> BTreeMap<String, FontResource> {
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
    fonts
}

fn fonts_named(name: &str) -> BTreeMap<String, FontResource> {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        FontResource {
            name: name.to_string(),
            program: None,
            cid: None,
            widths: None,
            to_unicode: None,
            subset: None,
            embedded: None,
            vertical_metrics: None,
        },
    );
    fonts
}

fn presentation(
    number: u32,
    ops: Vec<Op>,
    fonts: BTreeMap<String, FontResource>,
) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn text_op(text: &str) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: "F1".to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances: Vec::new(),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point { x: 72.0, y: 100.0 },
            size: Some(12.0),
            style: Some(Style::default()),
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    }
}

fn marked_tags(tags: &[(&str, u32)]) -> Vec<Op> {
    let mut ops = Vec::new();
    for (tag, mcid) in tags {
        ops.push(Op::BeginMarkedContent {
            tag: (*tag).to_string(),
            mcid: *mcid,
            struct_id: format!("struct-{mcid}"),
        });
        ops.push(text_op("Body"));
        ops.push(Op::EndMarkedContent);
    }
    ops
}

fn page_with_tags(tags: &[(&str, u32)]) -> PagePresentation {
    presentation(1, marked_tags(tags), times_fonts())
}

fn pdf_page(page: &PagePresentation) -> PdfPage<'_> {
    PdfPage {
        presentation: page,
        width: 612.0,
        height: 792.0,
    }
}

fn metadata(lang: Option<&str>) -> DocumentMetadata {
    DocumentMetadata {
        lang: lang.map(str::to_string),
        ..DocumentMetadata::default()
    }
}

fn options(conformance: PdfConformance) -> RenderOptions {
    RenderOptions {
        conformance,
        ..RenderOptions::default()
    }
}

fn resolve<'a>(document: &'a Document, value: &'a Value) -> &'a Value {
    match value {
        Value::Reference { oid, gen } => {
            &document
                .object(*oid, *gen)
                .unwrap_or_else(|| panic!("reference {oid} {gen} resolves"))
                .value
        }
        other => other,
    }
}

fn catalog(document: &Document) -> &Value {
    let trailer = document.trailer.as_ref().expect("trailer dictionary");
    resolve(document, trailer.get(b"Root").expect("trailer Root"))
}

fn xmp(document: &Document) -> String {
    let stream = resolve(
        document,
        catalog(document)
            .get(b"Metadata")
            .expect("catalog Metadata"),
    );
    let Value::Stream { bytes, .. } = stream else {
        panic!("Metadata is not a stream");
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn string_bytes(value: &Value) -> Vec<u8> {
    value
        .as_bytes()
        .unwrap_or_else(|| panic!("expected a string, got {value:?}"))
        .to_vec()
}

fn stream_bytes(value: &Value) -> &[u8] {
    match value {
        Value::Stream { bytes, .. } => bytes,
        other => panic!("expected a stream, got {other:?}"),
    }
}

fn parse_document(bytes: &[u8]) -> Document {
    assert!(bytes.starts_with(b"%PDF-2.0"));
    assert!(String::from_utf8_lossy(bytes).trim_end().ends_with("%%EOF"));
    claricle_pdf::parse(bytes).expect("rendered PDF parses")
}

#[test]
fn pdf_a4_profiles_emit_identification_xmp_and_srgb_output_intent() {
    let cases = [
        (PdfConformance::PdfA4, None),
        (PdfConformance::PdfA4f, Some("F")),
        (PdfConformance::PdfA4e, Some("E")),
    ];
    for (conformance, expected_conformance) in cases {
        let page = page_with_tags(&[("paragraph", 0)]);
        let pages = [pdf_page(&page)];
        let bytes = render_document_with_options(&pages, None, &[], &options(conformance))
            .expect("renders document");
        let document = parse_document(&bytes);
        let xmp = xmp(&document);
        assert!(
            xmp.contains("xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\""),
            "{xmp}"
        );
        assert!(xmp.contains("<pdfaid:part>4</pdfaid:part>"), "{xmp}");
        assert!(xmp.contains("<pdfaid:rev>2020</pdfaid:rev>"), "{xmp}");
        match expected_conformance {
            Some(level) => assert!(
                xmp.contains(&format!("<pdfaid:conformance>{level}</pdfaid:conformance>")),
                "{xmp}"
            ),
            None => assert!(!xmp.contains("pdfaid:conformance"), "{xmp}"),
        }
        assert!(!xmp.contains("pdfuaid"), "{xmp}");
        assert!(!xmp.contains("pdfd:conformsTo"), "{xmp}");

        let catalog = catalog(&document);
        let Some(Value::Array(intents)) = catalog.get(b"OutputIntents") else {
            panic!("catalog has no OutputIntents array");
        };
        assert_eq!(intents.len(), 1);
        let intent = resolve(&document, &intents[0]);
        assert_eq!(intent.get(b"Type"), Some(&Value::name(b"OutputIntent")));
        assert_eq!(intent.get(b"S"), Some(&Value::name(b"GTS_PDFA1")));
        assert_eq!(
            string_bytes(
                intent
                    .get(b"OutputConditionIdentifier")
                    .expect("OutputConditionIdentifier")
            ),
            b"sRGB IEC61966-2.1".to_vec()
        );
        let profile_ref = intent.get(b"DestOutputProfile").expect("DestOutputProfile");
        let profile = resolve(&document, profile_ref);
        assert_eq!(profile.get(b"N"), Some(&Value::Integer(3)));
        let icc = stream_bytes(profile);
        assert_eq!(icc.len(), 588);
        let declared = u32::from_be_bytes([icc[0], icc[1], icc[2], icc[3]]) as usize;
        assert_eq!(declared, icc.len(), "ICC header size matches stream length");
        assert_eq!(&icc[12..16], b"mntr", "device class");
        assert_eq!(&icc[16..20], b"RGB ", "data colour space");
        assert_eq!(&icc[36..40], b"acsp", "ICC signature");

        // PDF/A-4 does not require /Lang or /ViewerPreferences.
        assert!(catalog.get(b"Lang").is_none());
        assert!(catalog.get(b"ViewerPreferences").is_none());
    }
}

#[test]
fn default_options_emit_no_conformance_claim() {
    let page = page_with_tags(&[("paragraph", 0), ("footnote", 1)]);
    let pages = [pdf_page(&page)];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let with_options = render_document_with_options(&pages, None, &[], &RenderOptions::default())
        .expect("renders document");
    assert_eq!(bytes, with_options, "default options match legacy render");

    let document = parse_document(&bytes);
    let xmp = xmp(&document);
    assert!(!xmp.contains("pdfaid"), "{xmp}");
    assert!(!xmp.contains("pdfuaid"), "{xmp}");
    assert!(!xmp.contains("pdfd:"), "{xmp}");

    let catalog = catalog(&document);
    assert!(catalog.get(b"OutputIntents").is_none());
    assert!(catalog.get(b"Lang").is_none());
    assert!(catalog.get(b"ViewerPreferences").is_none());
    let struct_root = resolve(
        &document,
        catalog.get(b"StructTreeRoot").expect("StructTreeRoot"),
    );
    assert!(struct_root.get(b"Namespaces").is_none());
    assert!(
        matches!(struct_root.get(b"K"), Some(Value::Array(_))),
        "default structure tree stays flat under the root"
    );
}

#[test]
fn pdf_ua2_emits_identification_catalog_keys_and_pdf2_namespace() {
    let page = page_with_tags(&[
        ("paragraph", 0),
        ("footnote", 1),
        ("quote", 2),
        ("heading", 3),
    ]);
    let pages = [pdf_page(&page)];
    let meta = metadata(Some("de-CH"));
    let bytes =
        render_document_with_options(&pages, Some(&meta), &[], &options(PdfConformance::PdfUa2))
            .expect("renders document");
    let document = parse_document(&bytes);
    let xmp = xmp(&document);
    assert!(
        xmp.contains("xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\""),
        "{xmp}"
    );
    assert!(xmp.contains("<pdfuaid:part>2</pdfuaid:part>"), "{xmp}");
    assert!(xmp.contains("<pdfuaid:rev>2024</pdfuaid:rev>"), "{xmp}");
    assert!(!xmp.contains("pdfaid"), "{xmp}");
    assert!(!xmp.contains("pdfd:conformsTo"), "{xmp}");

    let catalog = catalog(&document);
    assert_eq!(
        string_bytes(catalog.get(b"Lang").expect("catalog Lang")),
        b"de-CH".to_vec()
    );
    let preferences = resolve(
        &document,
        catalog
            .get(b"ViewerPreferences")
            .expect("catalog ViewerPreferences"),
    );
    assert_eq!(
        preferences.get(b"DisplayDocTitle"),
        Some(&Value::Boolean(true))
    );
    assert_eq!(
        catalog
            .get(b"MarkInfo")
            .and_then(|info| info.get(b"Marked")),
        Some(&Value::Boolean(true))
    );
    assert!(catalog.get(b"OutputIntents").is_none());

    let struct_root_ref = catalog
        .get(b"StructTreeRoot")
        .expect("catalog StructTreeRoot")
        .clone();
    let struct_root = resolve(&document, &struct_root_ref);
    let Some(Value::Array(namespaces)) = struct_root.get(b"Namespaces") else {
        panic!("StructTreeRoot has no Namespaces array");
    };
    assert_eq!(namespaces.len(), 1);
    let namespace_ref = namespaces[0].clone();
    let namespace = resolve(&document, &namespace_ref);
    assert_eq!(namespace.get(b"Type"), Some(&Value::name(b"Namespace")));
    assert_eq!(
        string_bytes(namespace.get(b"NS").expect("Namespace NS")),
        b"http://iso.org/pdf2/ssn".to_vec()
    );

    let document_ref = struct_root.get(b"K").expect("StructTreeRoot K").clone();
    let document_elem = resolve(&document, &document_ref);
    assert_eq!(
        document_elem.get(b"Type"),
        Some(&Value::name(b"StructElem"))
    );
    assert_eq!(document_elem.get(b"S"), Some(&Value::name(b"Document")));
    assert_eq!(document_elem.get(b"P"), Some(&struct_root_ref));
    assert_eq!(document_elem.get(b"NS"), Some(&namespace_ref));
    let Some(Value::Array(children)) = document_elem.get(b"K") else {
        panic!("Document element has no K array");
    };
    assert_eq!(children.len(), 4);

    let expected = [
        (b"P".as_slice(), true),
        (b"FENote".as_slice(), true),
        (b"BlockQuote".as_slice(), false),
        (b"H1".as_slice(), true),
    ];
    for (child_ref, (expected_type, pdf2_namespace)) in children.iter().zip(expected) {
        let child = resolve(&document, child_ref);
        assert_eq!(child.get(b"Type"), Some(&Value::name(b"StructElem")));
        assert_eq!(child.get(b"S"), Some(&Value::name(expected_type.to_vec())));
        assert_eq!(child.get(b"P"), Some(&document_ref));
        if pdf2_namespace {
            assert_eq!(child.get(b"NS"), Some(&namespace_ref));
        } else {
            assert!(
                child.get(b"NS").is_none(),
                "legacy type stays in the default PDF 1.7 namespace"
            );
        }
    }
}

#[test]
fn pdf_ua2_defaults_language_to_en_and_pdf_a4_uses_metadata_language() {
    let page = page_with_tags(&[("paragraph", 0)]);
    let pages = [pdf_page(&page)];

    let ua2 = render_document_with_options(&pages, None, &[], &options(PdfConformance::PdfUa2))
        .expect("renders document");
    let ua2_document = parse_document(&ua2);
    assert_eq!(
        string_bytes(catalog(&ua2_document).get(b"Lang").expect("Lang")),
        b"en".to_vec()
    );

    let meta = metadata(Some("fr"));
    let a4 =
        render_document_with_options(&pages, Some(&meta), &[], &options(PdfConformance::PdfA4))
            .expect("renders document");
    let a4_document = parse_document(&a4);
    assert_eq!(
        string_bytes(catalog(&a4_document).get(b"Lang").expect("Lang")),
        b"fr".to_vec()
    );

    let a4_no_lang =
        render_document_with_options(&pages, None, &[], &options(PdfConformance::PdfA4))
            .expect("renders document");
    assert!(catalog(&parse_document(&a4_no_lang)).get(b"Lang").is_none());
}

#[test]
fn wtpdf_profiles_emit_pdf_declarations_and_structure_requirements() {
    let page = page_with_tags(&[("paragraph", 0)]);
    let pages = [pdf_page(&page)];

    let reuse =
        render_document_with_options(&pages, None, &[], &options(PdfConformance::WtpdfReuse))
            .expect("renders document");
    let reuse_document = parse_document(&reuse);
    let reuse_xmp = xmp(&reuse_document);
    assert!(
        reuse_xmp.contains("xmlns:pdfd=\"http://pdfa.org/declarations/\""),
        "{reuse_xmp}"
    );
    assert!(
        reuse_xmp.contains(
            "<pdfd:conformsTo>http://pdfa.org/declarations/wtpdf#reuse1.0</pdfd:conformsTo>"
        ),
        "{reuse_xmp}"
    );
    assert!(!reuse_xmp.contains("accessibility1.0"), "{reuse_xmp}");
    assert!(!reuse_xmp.contains("pdfuaid"), "{reuse_xmp}");
    assert!(!reuse_xmp.contains("pdfaid"), "{reuse_xmp}");
    let reuse_catalog = catalog(&reuse_document);
    assert_eq!(
        string_bytes(reuse_catalog.get(b"Lang").expect("Lang")),
        b"en".to_vec()
    );
    assert_eq!(
        resolve(
            &reuse_document,
            reuse_catalog
                .get(b"ViewerPreferences")
                .expect("ViewerPreferences")
        )
        .get(b"DisplayDocTitle"),
        Some(&Value::Boolean(true))
    );
    let reuse_root = resolve(
        &reuse_document,
        reuse_catalog
            .get(b"StructTreeRoot")
            .expect("StructTreeRoot"),
    );
    let reuse_document_elem = resolve(&reuse_document, reuse_root.get(b"K").expect("root K"));
    assert_eq!(
        reuse_document_elem.get(b"S"),
        Some(&Value::name(b"Document"))
    );
    assert!(reuse_document_elem.get(b"NS").is_some());
    assert!(reuse_root.get(b"Namespaces").is_some());

    let accessibility = render_document_with_options(
        &pages,
        None,
        &[],
        &options(PdfConformance::WtpdfAccessibility),
    )
    .expect("renders document");
    let accessibility_document = parse_document(&accessibility);
    let accessibility_xmp = xmp(&accessibility_document);
    assert!(
        accessibility_xmp.contains(
            "<pdfd:conformsTo>http://pdfa.org/declarations/wtpdf#accessibility1.0</pdfd:conformsTo>"
        ),
        "{accessibility_xmp}"
    );
    assert!(
        !accessibility_xmp.contains("reuse1.0"),
        "{accessibility_xmp}"
    );
    assert!(
        accessibility_xmp.contains("<pdfuaid:part>2</pdfuaid:part>"),
        "{accessibility_xmp}"
    );
    assert!(
        accessibility_xmp.contains("<pdfuaid:rev>2024</pdfuaid:rev>"),
        "{accessibility_xmp}"
    );
    let accessibility_catalog = catalog(&accessibility_document);
    assert_eq!(
        accessibility_catalog
            .get(b"MarkInfo")
            .and_then(|info| info.get(b"Marked")),
        Some(&Value::Boolean(true))
    );
    assert!(accessibility_catalog.get(b"OutputIntents").is_none());
}

#[test]
fn conformance_profiles_report_unembedded_standard_fonts() {
    let page = page_with_tags(&[("paragraph", 0)]);
    let pages = [pdf_page(&page)];

    let report = render_document_with_options_and_report(
        &pages,
        None,
        &[],
        &options(PdfConformance::PdfA4f),
    )
    .expect("renders document");
    let font_diagnostics: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "ARO-RENDERER-002")
        .collect();
    assert_eq!(font_diagnostics.len(), 1, "{:?}", report.diagnostics);
    assert!(
        font_diagnostics[0].message.contains("not embedded"),
        "{}",
        font_diagnostics[0].message
    );
    assert!(
        font_diagnostics[0].message.contains("Times-Roman"),
        "{}",
        font_diagnostics[0].message
    );
    let Some(arrolio::diagnostics::DiagnosticSource::Structured(source)) =
        &font_diagnostics[0].source
    else {
        panic!("expected structured diagnostic source");
    };
    assert_eq!(
        source.extra.get("reason").and_then(|value| value.as_str()),
        Some("not_embedded")
    );
    assert_eq!(
        source
            .extra
            .get("conformance")
            .and_then(|value| value.as_str()),
        Some("pdfa4f")
    );

    let default_report =
        render_document_with_options_and_report(&pages, None, &[], &RenderOptions::default())
            .expect("renders document");
    assert!(default_report
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.code != "ARO-RENDERER-002"));

    // A font whose embed attempt already failed is reported once, not twice.
    let missing_page = presentation(
        1,
        marked_tags(&[("paragraph", 0)]),
        fonts_named("MissingFace"),
    );
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "MissingFace".to_string(),
        "/does/not/exist-arrolio.ttf".to_string(),
    );
    let missing_report = render_document_with_options_and_report(
        &[pdf_page(&missing_page)],
        None,
        &[],
        &RenderOptions {
            font_paths,
            conformance: PdfConformance::PdfA4,
            ..RenderOptions::default()
        },
    )
    .expect("renders document");
    let failed: Vec<_> = missing_report
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "ARO-RENDERER-002")
        .collect();
    assert_eq!(failed.len(), 1, "{:?}", missing_report.diagnostics);
    assert!(failed[0].message.contains("could not be embedded"));
}

#[test]
fn conformance_output_is_deterministic() {
    let page = page_with_tags(&[("paragraph", 0), ("footnote", 1)]);
    let pages = [pdf_page(&page)];
    let meta = metadata(Some("en"));
    for conformance in [
        PdfConformance::None,
        PdfConformance::PdfA4,
        PdfConformance::PdfA4f,
        PdfConformance::PdfA4e,
        PdfConformance::PdfUa2,
        PdfConformance::WtpdfReuse,
        PdfConformance::WtpdfAccessibility,
    ] {
        let first = render_document_with_options(&pages, Some(&meta), &[], &options(conformance))
            .expect("renders document");
        let second = render_document_with_options(&pages, Some(&meta), &[], &options(conformance))
            .expect("renders document");
        assert_eq!(first, second, "deterministic bytes for {conformance:?}");
    }
}
