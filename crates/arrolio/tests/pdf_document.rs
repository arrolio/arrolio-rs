use std::collections::BTreeMap;

use arrolio::common::{Point, Rect, Style};
use arrolio::flow_context::HeadingEntry;
use arrolio::pps::{
    AnnotationOpKind, AnnotationTarget, FontResource, GlyphRun, Op, PagePresentation, PageRef,
    Resources,
};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_pdf::{
    render_document, render_document_with_options_and_report, DocumentMetadata, PdfPage,
    RenderOptions,
};
use eikogram_pdf::model::{Document, Value};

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

fn presentation(number: u32, ops: Vec<Op>) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(times_fonts()),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn text_op(text: &str, baseline_y: f64) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: "F1".to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances: Vec::new(),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point {
                x: 72.0,
                y: baseline_y,
            },
            size: Some(12.0),
            style: Some(Style::default()),
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    }
}

fn marked(tag: &str, mcid: u32, struct_id: &str, text: &str) -> Vec<Op> {
    vec![
        Op::BeginMarkedContent {
            tag: tag.to_string(),
            mcid,
            struct_id: struct_id.to_string(),
        },
        text_op(text, 100.0),
        Op::EndMarkedContent,
    ]
}

fn pages_fixture() -> (PagePresentation, PagePresentation) {
    let first = presentation(1, marked("paragraph", 0, "struct-p1", "First page body"));
    let second = presentation(2, marked("paragraph", 0, "struct-p2", "Second page body"));
    (first, second)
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

fn objects_of_type<'a>(document: &'a Document, type_name: &[u8]) -> Vec<(i64, &'a Value)> {
    let expected = Value::name(type_name.to_vec());
    let mut objects: Vec<(i64, &Value)> = document
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&expected))
        .map(|object| (object.oid, &object.value))
        .collect();
    objects.sort_by_key(|(oid, _)| *oid);
    objects
}

fn catalog(document: &Document) -> &Value {
    let trailer = document.trailer.as_ref().expect("trailer dictionary");
    let root = trailer.get(b"Root").expect("trailer Root");
    resolve(document, root)
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(number) => *number,
        other => panic!("expected integer, got {other:?}"),
    }
}

fn number(value: &Value) -> f64 {
    match value {
        Value::Integer(number) => *number as f64,
        Value::Real(number) => *number,
        other => panic!("expected number, got {other:?}"),
    }
}

fn string_bytes(value: &Value) -> Vec<u8> {
    value
        .as_bytes()
        .unwrap_or_else(|| panic!("expected a string, got {value:?}"))
        .to_vec()
}

fn parse_document(bytes: &[u8]) -> Document {
    assert!(bytes.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(bytes).trim_end().ends_with("%%EOF"));
    eikogram_pdf::parse(bytes).expect("rendered PDF parses")
}

#[test]
fn multi_page_document_has_pages_tree_and_page_content() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 612.0,
            height: 792.0,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);

    let page_objects = objects_of_type(&document, b"Page");
    assert_eq!(page_objects.len(), 2, "two page objects expected");

    let pages_objects = objects_of_type(&document, b"Pages");
    assert_eq!(pages_objects.len(), 1, "one /Pages node expected");
    let pages_dict = pages_objects[0].1;
    assert_eq!(pages_dict.get(b"Count"), Some(&Value::Integer(2)));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids array");
    };
    assert_eq!(kids.len(), 2);

    for (index, kid) in kids.iter().enumerate() {
        let page = resolve(&document, kid);
        assert_eq!(page.get(b"Type"), Some(&Value::name(b"Page")));
        let Some(Value::Array(media_box)) = page.get(b"MediaBox") else {
            panic!("page has no MediaBox");
        };
        assert_eq!(
            media_box.iter().map(number).collect::<Vec<_>>(),
            if index == 0 {
                vec![0.0, 0.0, 595.28, 841.89]
            } else {
                vec![0.0, 0.0, 612.0, 792.0]
            }
        );
        let contents = resolve(&document, page.get(b"Contents").expect("page Contents"));
        let Value::Stream { bytes, .. } = contents else {
            panic!("page content is not a stream: {contents:?}");
        };
        let text = String::from_utf8_lossy(bytes);
        assert!(
            text.contains(if index == 0 {
                "First page body"
            } else {
                "Second page body"
            }),
            "unexpected content stream: {text}"
        );
        assert!(text.contains("BDC"), "missing marked content: {text}");
        assert!(text.contains("EMC"), "missing marked content end: {text}");

        // Shared font dictionary: both pages reference the same font object.
        let resources = resolve(&document, page.get(b"Resources").expect("Resources"));
        let font_dict = resources.get(b"Font").expect("Font resources");
        let Value::Dictionary(font_entries) = font_dict else {
            panic!("Font resources are not a dictionary");
        };
        assert_eq!(font_entries.len(), 1);
        let font = resolve(&document, &font_entries[0].1);
        assert_eq!(font.get(b"BaseFont"), Some(&Value::name(b"Times-Roman")));
    }
}

#[test]
fn structure_tree_and_parent_tree_are_built_from_marked_content() {
    let first = presentation(
        1,
        vec![
            Op::BeginMarkedContent {
                tag: "paragraph".to_string(),
                mcid: 0,
                struct_id: "struct-p".to_string(),
            },
            text_op("Paragraph", 100.0),
            Op::EndMarkedContent,
            Op::BeginMarkedContent {
                tag: "heading1".to_string(),
                mcid: 1,
                struct_id: "struct-h".to_string(),
            },
            text_op("Heading", 130.0),
            Op::EndMarkedContent,
        ],
    );
    let second = presentation(
        2,
        vec![
            Op::BeginMarkedContent {
                tag: "Figure".to_string(),
                mcid: 0,
                struct_id: "struct-f".to_string(),
            },
            Op::EndMarkedContent,
        ],
    );
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 595.28,
            height: 841.89,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);

    let catalog = catalog(&document);
    assert_eq!(
        catalog
            .get(b"MarkInfo")
            .and_then(|info| info.get(b"Marked")),
        Some(&Value::Boolean(true))
    );
    let struct_root_ref = catalog
        .get(b"StructTreeRoot")
        .expect("catalog StructTreeRoot")
        .clone();
    let struct_root = resolve(&document, &struct_root_ref);
    assert_eq!(
        struct_root.get(b"Type"),
        Some(&Value::name(b"StructTreeRoot"))
    );
    let Some(Value::Array(struct_refs)) = struct_root.get(b"K") else {
        panic!("StructTreeRoot K is not an array");
    };
    assert_eq!(struct_refs.len(), 3);

    let pages_dict = resolve(&document, catalog.get(b"Pages").expect("catalog Pages"));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids");
    };
    let page_refs: Vec<Value> = kids.clone();

    let expected = [
        (b"P".as_slice(), 0i64, 0usize),
        (b"H1".as_slice(), 1, 0),
        (b"Figure".as_slice(), 0, 1),
    ];
    for (struct_ref, (expected_type, expected_mcid, page_index)) in struct_refs.iter().zip(expected)
    {
        let element = resolve(&document, struct_ref);
        assert_eq!(element.get(b"Type"), Some(&Value::name(b"StructElem")));
        assert_eq!(
            element.get(b"S"),
            Some(&Value::name(expected_type.to_vec()))
        );
        assert_eq!(
            element.get(b"K"),
            Some(&Value::Integer(expected_mcid)),
            "MCID mismatch"
        );
        assert_eq!(element.get(b"P"), Some(&struct_root_ref));
        assert_eq!(element.get(b"Pg"), Some(&page_refs[page_index]));
    }

    // ParentTree: number tree keyed by page index, arrays indexed by MCID.
    let parent_tree = resolve(
        &document,
        struct_root.get(b"ParentTree").expect("ParentTree"),
    );
    let Some(Value::Array(nums)) = parent_tree.get(b"Nums") else {
        panic!("ParentTree has no Nums array");
    };
    assert_eq!(nums.len(), 4, "two pages with marked content");
    assert_eq!(
        struct_root.get(b"ParentTreeNextKey"),
        Some(&Value::Integer(2))
    );

    assert_eq!(integer(&nums[0]), 0);
    let Value::Array(first_array) = &nums[1] else {
        panic!("parent tree array for page 0");
    };
    assert_eq!(first_array.len(), 2);
    assert_eq!(first_array[0], struct_refs[0]);
    assert_eq!(first_array[1], struct_refs[1]);
    assert_eq!(integer(&nums[2]), 1);
    let Value::Array(second_array) = &nums[3] else {
        panic!("parent tree array for page 1");
    };
    assert_eq!(second_array.len(), 1);
    assert_eq!(second_array[0], struct_refs[2]);

    // Each page carries its StructParents key.
    for (index, page_ref) in page_refs.iter().enumerate() {
        let page = resolve(&document, page_ref);
        assert_eq!(
            page.get(b"StructParents"),
            Some(&Value::Integer(index as i64)),
            "page {index} StructParents"
        );
    }
}

#[test]
fn outlines_nest_headings_and_point_at_page_refs() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 612.0,
            height: 792.0,
        },
    ];
    let headings = [
        HeadingEntry::new("Introduction", 1, 1).with_number("1"),
        HeadingEntry::new("Scope", 2, 1).with_number("1.1"),
        HeadingEntry::new("Terms", 2, 2).with_number("1.2"),
        HeadingEntry::new("Missing page", 1, 9),
        HeadingEntry::new("Details", 1, 2).with_number("2"),
    ];
    let bytes = render_document(&pages, None, &headings).expect("renders document");
    let document = parse_document(&bytes);

    let catalog = catalog(&document);
    let outlines_ref = catalog.get(b"Outlines").expect("catalog Outlines").clone();
    let outlines = resolve(&document, &outlines_ref);
    assert_eq!(outlines.get(b"Type"), Some(&Value::name(b"Outlines")));
    assert_eq!(outlines.get(b"Count"), Some(&Value::Integer(4)));

    let pages_dict = resolve(&document, catalog.get(b"Pages").expect("catalog Pages"));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids");
    };
    let page_refs: Vec<Value> = kids.clone();

    let first_item_ref = outlines.get(b"First").expect("Outlines First").clone();
    let last_item_ref = outlines.get(b"Last").expect("Outlines Last").clone();
    let introduction = resolve(&document, &first_item_ref);
    assert_eq!(
        introduction
            .get(b"Title")
            .and_then(|title| title.as_bytes()),
        Some(b"1 Introduction".as_slice())
    );
    assert_eq!(introduction.get(b"Parent"), Some(&outlines_ref));
    assert_eq!(introduction.get(b"Next"), Some(&last_item_ref));
    assert_eq!(introduction.get(b"Count"), Some(&Value::Integer(2)));
    assert_eq!(introduction.get(b"Prev"), None);

    let Some(Value::Array(dest)) = introduction.get(b"Dest") else {
        panic!("outline item has no Dest array");
    };
    assert_eq!(dest[0], page_refs[0]);
    assert_eq!(dest[1], Value::name(b"XYZ"));
    assert_eq!(number(&dest[2]), 0.0);
    assert_eq!(number(&dest[3]), 841.89);
    assert_eq!(dest[4], Value::Null);

    let scope_ref = introduction
        .get(b"First")
        .expect("Introduction First")
        .clone();
    let terms_ref = introduction
        .get(b"Last")
        .expect("Introduction Last")
        .clone();
    let scope = resolve(&document, &scope_ref);
    assert_eq!(
        scope.get(b"Title").and_then(|title| title.as_bytes()),
        Some(b"1.1 Scope".as_slice())
    );
    assert_eq!(scope.get(b"Parent"), Some(&first_item_ref));
    assert_eq!(scope.get(b"Next"), Some(&terms_ref));
    assert_eq!(scope.get(b"Prev"), None);
    let Some(Value::Array(scope_dest)) = scope.get(b"Dest") else {
        panic!("Scope Dest");
    };
    assert_eq!(scope_dest[0], page_refs[0]);

    let terms = resolve(&document, &terms_ref);
    assert_eq!(
        terms.get(b"Title").and_then(|title| title.as_bytes()),
        Some(b"1.2 Terms".as_slice())
    );
    assert_eq!(terms.get(b"Parent"), Some(&first_item_ref));
    assert_eq!(terms.get(b"Prev"), Some(&scope_ref));
    assert_eq!(terms.get(b"Next"), None);
    let Some(Value::Array(terms_dest)) = terms.get(b"Dest") else {
        panic!("Terms Dest");
    };
    assert_eq!(terms_dest[0], page_refs[1]);
    assert_eq!(number(&terms_dest[3]), 792.0);

    let details = resolve(&document, &last_item_ref);
    assert_eq!(
        details.get(b"Title").and_then(|title| title.as_bytes()),
        Some(b"2 Details".as_slice())
    );
    assert_eq!(details.get(b"Parent"), Some(&outlines_ref));
    assert_eq!(details.get(b"Prev"), Some(&first_item_ref));
    assert_eq!(details.get(b"Next"), None);
    assert_eq!(details.get(b"First"), None);
    let Some(Value::Array(details_dest)) = details.get(b"Dest") else {
        panic!("Details Dest");
    };
    assert_eq!(details_dest[0], page_refs[1]);
}

#[test]
fn metadata_info_and_xmp_are_emitted_deterministically() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 595.28,
            height: 841.89,
        },
    ];
    let metadata = DocumentMetadata {
        title: Some("Sample & \"Doc\"".to_string()),
        author: Some("A <B>".to_string()),
        producer: None,
        creator_tool: None,
        created_at: Some("2026-12-19T00:00:00Z".to_string()),
        modified_at: None,
        lang: None,
    };
    let bytes = render_document(&pages, Some(&metadata), &[]).expect("renders document");
    let again = render_document(&pages, Some(&metadata), &[]).expect("renders document again");
    assert_eq!(bytes, again, "document rendering must be deterministic");

    let document = parse_document(&bytes);

    let trailer = document.trailer.as_ref().expect("trailer");
    let info_ref = trailer.get(b"Info").expect("trailer Info");
    let info = resolve(&document, info_ref);
    assert_eq!(
        string_bytes(info.get(b"Title").expect("Info Title")),
        b"Sample & \"Doc\"".to_vec()
    );
    assert_eq!(
        string_bytes(info.get(b"Author").expect("Info Author")),
        b"A <B>".to_vec()
    );
    assert_eq!(
        string_bytes(info.get(b"Creator").expect("Info Creator")),
        b"arrolio".to_vec()
    );
    assert_eq!(
        string_bytes(info.get(b"Producer").expect("Info Producer")),
        b"arrolio".to_vec()
    );
    assert_eq!(
        string_bytes(info.get(b"CreationDate").expect("Info CreationDate")),
        b"2026-12-19T00:00:00Z".to_vec()
    );
    assert!(info.get(b"ModDate").is_none());

    let catalog = catalog(&document);
    let metadata_stream = resolve(
        &document,
        catalog.get(b"Metadata").expect("catalog Metadata"),
    );
    assert_eq!(
        metadata_stream.get(b"Type"),
        Some(&Value::name(b"Metadata"))
    );
    assert_eq!(metadata_stream.get(b"Subtype"), Some(&Value::name(b"XML")));
    let Value::Stream {
        bytes: xmp_bytes, ..
    } = metadata_stream
    else {
        panic!("Metadata is not a stream");
    };
    let xmp = String::from_utf8_lossy(xmp_bytes);
    assert!(xmp.contains("<?xpacket begin=\"\u{FEFF}\""), "{xmp}");
    assert!(xmp.contains("<?xpacket end=\"w\"?>"), "{xmp}");
    assert!(
        xmp.contains("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Sample &amp; &quot;Doc&quot;</rdf:li></rdf:Alt></dc:title>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<dc:creator><rdf:Seq><rdf:li>A &lt;B&gt;</rdf:li></rdf:Seq></dc:creator>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<pdf:Producer>arrolio</pdf:Producer>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmp:CreatorTool>arrolio</xmp:CreatorTool>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmp:CreateDate>2026-12-19T00:00:00Z</xmp:CreateDate>"),
        "{xmp}"
    );
    assert!(!xmp.contains("xmp:ModifyDate"), "{xmp}");
}

#[test]
fn metadata_defaults_have_no_timestamps_and_no_title() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 595.28,
            height: 841.89,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);

    let trailer = document.trailer.as_ref().expect("trailer");
    let info = resolve(&document, trailer.get(b"Info").expect("trailer Info"));
    assert_eq!(
        string_bytes(info.get(b"Producer").expect("Info Producer")),
        b"arrolio".to_vec()
    );
    assert_eq!(
        string_bytes(info.get(b"Creator").expect("Info Creator")),
        b"arrolio".to_vec()
    );
    assert!(info.get(b"Title").is_none());
    assert!(info.get(b"Author").is_none());
    assert!(info.get(b"CreationDate").is_none());
    assert!(info.get(b"ModDate").is_none());

    let catalog = catalog(&document);
    let metadata_stream = resolve(
        &document,
        catalog.get(b"Metadata").expect("catalog Metadata"),
    );
    let Value::Stream {
        bytes: xmp_bytes, ..
    } = metadata_stream
    else {
        panic!("Metadata is not a stream");
    };
    let xmp = String::from_utf8_lossy(xmp_bytes);
    assert!(
        xmp.contains("<pdf:Producer>arrolio</pdf:Producer>"),
        "{xmp}"
    );
    assert!(!xmp.contains("dc:title"), "{xmp}");
    assert!(!xmp.contains("xmp:CreateDate"), "{xmp}");
    assert!(!xmp.contains("xmp:ModifyDate"), "{xmp}");
}

#[test]
fn non_ascii_metadata_uses_utf16_pdf_strings() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 595.28,
            height: 841.89,
        },
    ];
    let metadata = DocumentMetadata {
        title: Some("Título".to_string()),
        ..DocumentMetadata::default()
    };
    let bytes = render_document(&pages, Some(&metadata), &[]).expect("renders document");
    let document = parse_document(&bytes);

    let trailer = document.trailer.as_ref().expect("trailer");
    let info = resolve(&document, trailer.get(b"Info").expect("trailer Info"));
    let Some(Value::HexString(encoded)) = info.get(b"Title") else {
        panic!("non-ASCII Title should be a hex string");
    };
    assert_eq!(&encoded[..2], &[0xFE, 0xFF]);
    let units: Vec<u16> = encoded[2..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "Título");

    let catalog = catalog(&document);
    let metadata_stream = resolve(
        &document,
        catalog.get(b"Metadata").expect("catalog Metadata"),
    );
    let Value::Stream {
        bytes: xmp_bytes, ..
    } = metadata_stream
    else {
        panic!("Metadata is not a stream");
    };
    let xmp = String::from_utf8_lossy(xmp_bytes);
    assert!(xmp.contains("Título"), "{xmp}");
}

#[test]
fn documents_without_marked_content_omit_the_structure_tree() {
    let plain = presentation(1, vec![text_op("No tags", 100.0)]);
    let pages = [PdfPage {
        presentation: &plain,
        width: 612.0,
        height: 792.0,
    }];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);
    assert!(catalog.get(b"StructTreeRoot").is_none());
    assert!(catalog.get(b"MarkInfo").is_none());
    assert!(catalog.get(b"Outlines").is_none());
}

#[test]
fn invalid_page_size_is_an_error() {
    let (first, second) = pages_fixture();
    let pages = [
        PdfPage {
            presentation: &first,
            width: 595.28,
            height: 841.89,
        },
        PdfPage {
            presentation: &second,
            width: 0.0,
            height: 792.0,
        },
    ];
    assert!(render_document(&pages, None, &[]).is_err());
}

#[test]
fn structure_tree_covers_every_ruby_standard_role() {
    let roles: [(&str, &str); 20] = [
        ("document", "Document"),
        ("part", "Part"),
        ("section", "Sect"),
        ("heading", "H"),
        ("heading1", "H1"),
        ("heading2", "H2"),
        ("heading3", "H3"),
        ("paragraph", "P"),
        ("table", "Table"),
        ("table_row", "TR"),
        ("table_header", "TH"),
        ("table_data", "TD"),
        ("list", "L"),
        ("list_item", "LI"),
        ("figure", "Figure"),
        ("caption", "Caption"),
        ("footnote", "Footnote"),
        ("link", "Link"),
        ("quote", "BlockQuote"),
        ("code", "Code"),
    ];
    let mut ops = Vec::new();
    for (index, (role, _)) in roles.iter().enumerate() {
        ops.push(Op::BeginMarkedContent {
            tag: (*role).to_string(),
            mcid: index as u32,
            struct_id: format!("struct-{index}"),
        });
        ops.push(Op::EndMarkedContent);
    }
    ops.push(Op::BeginMarkedContent {
        tag: "unknown".to_string(),
        mcid: roles.len() as u32,
        struct_id: "struct-unknown".to_string(),
    });
    ops.push(Op::EndMarkedContent);
    let page = presentation(1, ops);
    let pages = [PdfPage {
        presentation: &page,
        width: 612.0,
        height: 792.0,
    }];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);
    let struct_root = resolve(
        &document,
        catalog
            .get(b"StructTreeRoot")
            .expect("catalog StructTreeRoot"),
    );
    let Some(Value::Array(struct_refs)) = struct_root.get(b"K") else {
        panic!("StructTreeRoot K is not an array");
    };
    assert_eq!(struct_refs.len(), roles.len() + 1);
    for (struct_ref, (role, expected)) in struct_refs.iter().zip(roles) {
        let element = resolve(&document, struct_ref);
        assert_eq!(
            element.get(b"S"),
            Some(&Value::name(expected.as_bytes().to_vec())),
            "structure type for role {role}"
        );
    }
    let unknown = resolve(&document, &struct_refs[roles.len()]);
    assert_eq!(unknown.get(b"S"), Some(&Value::name(b"P")));

    // Every marked-content op emits a balanced BDC/EMC pair with its MCID.
    let page_object = objects_of_type(&document, b"Page");
    let page_value = page_object[0].1;
    let contents = resolve(
        &document,
        page_value.get(b"Contents").expect("page Contents"),
    );
    let Value::Stream { bytes, .. } = contents else {
        panic!("page content is not a stream");
    };
    let content = String::from_utf8_lossy(bytes);
    assert_eq!(content.matches("BDC").count(), roles.len() + 1);
    assert_eq!(content.matches("EMC").count(), roles.len() + 1);
    assert!(
        content.contains("/paragraph << /MCID 7 >> BDC"),
        "{content}"
    );
    assert!(content.contains("/code << /MCID 19 >> BDC"), "{content}");
}

#[test]
fn link_annotations_record_rect_uri_and_flush_per_page() {
    let first = presentation(
        1,
        vec![
            Op::BeginAnnotation {
                kind: AnnotationOpKind::Link,
                id: Some("link-a".to_string()),
                rect: Some(Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 12.0,
                }),
                struct_parent: None,
                target: Some(AnnotationTarget::Text("https://example.org/a".to_string())),
            },
            Op::EndAnnotation {
                id: Some("link-a".to_string()),
            },
            Op::BeginAnnotation {
                kind: AnnotationOpKind::Link,
                id: Some("link-b".to_string()),
                rect: Some(Rect {
                    x: 100.0,
                    y: 50.0,
                    width: 40.0,
                    height: 10.0,
                }),
                struct_parent: None,
                target: Some(AnnotationTarget::Text("https://example.org/b".to_string())),
            },
            Op::EndAnnotation {
                id: Some("link-b".to_string()),
            },
        ],
    );
    let second = presentation(2, vec![text_op("No links here", 100.0)]);
    let pages = [
        PdfPage {
            presentation: &first,
            width: 612.0,
            height: 792.0,
        },
        PdfPage {
            presentation: &second,
            width: 612.0,
            height: 792.0,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);
    let pages_dict = resolve(&document, catalog.get(b"Pages").expect("catalog Pages"));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids");
    };
    assert_eq!(kids.len(), 2);

    let first_page = resolve(&document, &kids[0]);
    let Some(Value::Array(annots)) = first_page.get(b"Annots") else {
        panic!("first page has no Annots array");
    };
    assert_eq!(annots.len(), 2);

    // Rect is flipped into PDF user space from the top-left rects.
    let expected = [
        ([10.0, 760.0, 40.0, 772.0], "https://example.org/a"),
        ([100.0, 732.0, 140.0, 742.0], "https://example.org/b"),
    ];
    for (annot_ref, (rect, uri)) in annots.iter().zip(expected) {
        let annot = resolve(&document, annot_ref);
        assert_eq!(annot.get(b"Type"), Some(&Value::name(b"Annot")));
        assert_eq!(annot.get(b"Subtype"), Some(&Value::name(b"Link")));
        let Some(Value::Array(rect_values)) = annot.get(b"Rect") else {
            panic!("annotation has no Rect");
        };
        assert_eq!(
            rect_values.iter().map(number).collect::<Vec<_>>(),
            rect.to_vec()
        );
        let Some(Value::Array(border)) = annot.get(b"Border") else {
            panic!("annotation has no Border");
        };
        assert_eq!(
            border,
            &vec![Value::Integer(0), Value::Integer(0), Value::Integer(0)]
        );
        let action = resolve(&document, annot.get(b"A").expect("annotation A"));
        assert_eq!(action.get(b"S"), Some(&Value::name(b"URI")));
        assert_eq!(
            string_bytes(action.get(b"URI").expect("action URI")),
            uri.as_bytes().to_vec()
        );
    }

    // Flushing clears the pending list: the second page has no /Annots.
    let second_page = resolve(&document, &kids[1]);
    assert!(second_page.get(b"Annots").is_none());
    assert_eq!(objects_of_type(&document, b"Annot").len(), 2);
}

#[test]
fn goto_link_annotations_target_a_destination_page() {
    let target = AnnotationTarget::Structured(
        serde_json::json!({ "goto": { "page": 2 } })
            .as_object()
            .expect("object target")
            .clone(),
    );
    let first = presentation(
        1,
        vec![
            Op::BeginAnnotation {
                kind: AnnotationOpKind::Link,
                id: Some("link-goto".to_string()),
                rect: Some(Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 12.0,
                }),
                struct_parent: None,
                target: Some(target),
            },
            Op::EndAnnotation {
                id: Some("link-goto".to_string()),
            },
        ],
    );
    let second = presentation(2, vec![text_op("Destination page", 100.0)]);
    let pages = [
        PdfPage {
            presentation: &first,
            width: 612.0,
            height: 792.0,
        },
        PdfPage {
            presentation: &second,
            width: 612.0,
            height: 792.0,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders document");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);
    let pages_dict = resolve(&document, catalog.get(b"Pages").expect("catalog Pages"));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids");
    };
    let first_page = resolve(&document, &kids[0]);
    let Some(Value::Array(annots)) = first_page.get(b"Annots") else {
        panic!("first page has no Annots array");
    };
    assert_eq!(annots.len(), 1);
    let annot = resolve(&document, &annots[0]);
    assert_eq!(annot.get(b"Subtype"), Some(&Value::name(b"Link")));
    let action = resolve(&document, annot.get(b"A").expect("annotation A"));
    assert_eq!(action.get(b"S"), Some(&Value::name(b"GoTo")));
    let Some(Value::Array(destination)) = action.get(b"D") else {
        panic!("GoTo action has no D destination");
    };
    assert_eq!(destination.len(), 2);
    assert_eq!(destination[0], kids[1]);
    assert_eq!(destination[1], Value::name(b"Fit"));
}

#[test]
fn goto_link_with_out_of_range_page_emits_diagnostic() {
    let target = AnnotationTarget::Structured(
        serde_json::json!({ "goto": 9 })
            .as_object()
            .expect("object target")
            .clone(),
    );
    let page = presentation(
        1,
        vec![
            Op::BeginAnnotation {
                kind: AnnotationOpKind::Link,
                id: Some("link-bad-goto".to_string()),
                rect: Some(Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 30.0,
                    height: 12.0,
                }),
                struct_parent: None,
                target: Some(target),
            },
            Op::EndAnnotation {
                id: Some("link-bad-goto".to_string()),
            },
        ],
    );
    let pages = [PdfPage {
        presentation: &page,
        width: 612.0,
        height: 792.0,
    }];
    let report =
        render_document_with_options_and_report(&pages, None, &[], &RenderOptions::default())
            .expect("renders document");
    assert!(
        report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-RENDERER-006"
                && diagnostic.message.contains("out of range")),
        "missing out-of-range diagnostic: {:?}",
        report.diagnostics
    );
    let document = parse_document(&report.bytes);
    let catalog = catalog(&document);
    let pages_dict = resolve(&document, catalog.get(b"Pages").expect("catalog Pages"));
    let Some(Value::Array(kids)) = pages_dict.get(b"Kids") else {
        panic!("/Pages has no Kids");
    };
    let first_page = resolve(&document, &kids[0]);
    assert!(first_page.get(b"Annots").is_none());
}

#[test]
fn xmp_emits_all_namespaces_modify_date_and_escapes_values() {
    let page = presentation(1, marked("paragraph", 0, "struct-p", "Body"));
    let pages = [PdfPage {
        presentation: &page,
        width: 612.0,
        height: 792.0,
    }];
    let metadata = DocumentMetadata {
        title: Some("A & B < C > D".to_string()),
        author: Some("Jane \"Doe\"".to_string()),
        producer: Some("P&Q <tools>".to_string()),
        creator_tool: Some("Tool \"X\" & Y".to_string()),
        created_at: Some("2026-01-02T03:04:05Z".to_string()),
        modified_at: Some("2026-02-03T04:05:06Z".to_string()),
        lang: None,
    };
    let bytes = render_document(&pages, Some(&metadata), &[]).expect("renders document");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);
    let metadata_stream = resolve(
        &document,
        catalog.get(b"Metadata").expect("catalog Metadata"),
    );
    let Value::Stream {
        bytes: xmp_bytes, ..
    } = metadata_stream
    else {
        panic!("Metadata is not a stream");
    };
    let xmp = String::from_utf8_lossy(xmp_bytes);
    assert!(xmp.contains("<?xpacket begin=\"\u{FEFF}\""), "{xmp}");
    assert!(xmp.contains("<?xpacket end=\"w\"?>"), "{xmp}");
    assert!(xmp.contains("xmlns:rdf="), "{xmp}");
    assert!(xmp.contains("xmlns:dc="), "{xmp}");
    assert!(xmp.contains("xmlns:pdf="), "{xmp}");
    assert!(xmp.contains("xmlns:xmp="), "{xmp}");
    assert!(xmp.contains("A &amp; B &lt; C &gt; D"), "{xmp}");
    assert!(!xmp.contains("A & B < C > D"), "{xmp}");
    assert!(xmp.contains("Jane &quot;Doe&quot;"), "{xmp}");
    assert!(xmp.contains("<dc:title>"), "{xmp}");
    assert!(xmp.contains("<dc:creator>"), "{xmp}");
    assert!(
        xmp.contains("<pdf:Producer>P&amp;Q &lt;tools&gt;</pdf:Producer>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmp:CreatorTool>Tool &quot;X&quot; &amp; Y</xmp:CreatorTool>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmp:CreateDate>2026-01-02T03:04:05Z</xmp:CreateDate>"),
        "{xmp}"
    );
    assert!(
        xmp.contains("<xmp:ModifyDate>2026-02-03T04:05:06Z</xmp:ModifyDate>"),
        "{xmp}"
    );
}
