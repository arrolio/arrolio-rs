//! PPS layer/OCG op (design issue #37): model serde, PPS language round-trip,
//! PDF optional content groups, SVG/HTML layer groups and lowering.

use std::collections::BTreeMap;

use arrolio::common::{Direction, Point, Rect, Size};
use arrolio::language::{parse_pps, print_pps};
use arrolio::pps::{
    lower_psm, wrap_in_layer, DrawBody, FontResource, LayerResource, Op, PagePresentation, PageRef,
    Resources, ShapeDraw, ShapeKind,
};
use arrolio::psm::{
    BoxItem, DocumentInfo, LayoutDocument, Line, LineKind, Orientation, Page, Region, Run,
    StructNamespace, StructNode, TextBlock, TextDirection, TextRun,
};
use arrolio::render_html::render_html;
use arrolio::render_pdf::render_pdf;
use arrolio::render_svg::render_svg;
use claricle_pdf::model::{Document, Value};

fn rect() -> Rect {
    Rect {
        x: 10.0,
        y: 20.0,
        width: 30.0,
        height: 5.0,
    }
}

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

fn layer_page(ops: Vec<Op>, layers: Option<BTreeMap<String, LayerResource>>) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(times_fonts()),
            images: None,
            colours: None,
            layers,
        },
        character_grid: None,
    }
}

fn rect_op() -> Op {
    Op::Draw {
        body: DrawBody::Shape(ShapeDraw {
            shape: ShapeKind::Rect,
            rect: rect(),
            style: None,
        }),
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

fn parse_document(bytes: &[u8]) -> Document {
    assert!(bytes.starts_with(b"%PDF-"));
    claricle_pdf::parse(bytes).expect("rendered PDF parses")
}

fn catalog(document: &Document) -> &Value {
    let trailer = document.trailer.as_ref().expect("trailer dictionary");
    let root = trailer.get(b"Root").expect("trailer Root");
    resolve(document, root)
}

fn page_object(document: &Document) -> &Value {
    document
        .objects
        .values()
        .map(|object| &object.value)
        .find(|value| value.get(b"Type") == Some(&Value::name(b"Page")))
        .expect("a /Type /Page object")
}

fn content_stream(document: &Document) -> String {
    let page = page_object(document);
    let contents = resolve(document, page.get(b"Contents").expect("page Contents"));
    let Value::Stream { bytes, .. } = contents else {
        panic!("page content is not a stream: {contents:?}");
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn layers_fixture() -> PagePresentation {
    let mut layers = BTreeMap::new();
    layers.insert(
        "commentary".to_string(),
        LayerResource {
            name: Some("Commentary".to_string()),
            default_visible: None,
        },
    );
    layers.insert(
        "collation".to_string(),
        LayerResource {
            name: Some("Collation".to_string()),
            default_visible: Some(false),
        },
    );
    layer_page(
        vec![
            Op::BeginLayer {
                layer: "commentary".to_string(),
                name: None,
            },
            rect_op(),
            Op::BeginLayer {
                layer: "collation".to_string(),
                name: None,
            },
            rect_op(),
            Op::EndLayer {
                layer: Some("collation".to_string()),
            },
            Op::EndLayer {
                layer: Some("commentary".to_string()),
            },
        ],
        Some(layers),
    )
}

#[test]
fn layer_ops_and_resources_serde_round_trip() {
    let mut layers = BTreeMap::new();
    layers.insert(
        "commentary".to_string(),
        LayerResource {
            name: Some("Commentary".to_string()),
            default_visible: Some(false),
        },
    );
    let page = layer_page(
        vec![
            Op::BeginLayer {
                layer: "commentary".to_string(),
                name: Some("Op Name".to_string()),
            },
            rect_op(),
            Op::BeginLayer {
                layer: "notes".to_string(),
                name: None,
            },
            Op::EndLayer {
                layer: Some("notes".to_string()),
            },
            Op::EndLayer { layer: None },
        ],
        Some(layers),
    );

    let json = serde_json::to_value(&page).unwrap();
    assert_eq!(json["ops"][0]["op"], "begin_layer");
    assert_eq!(json["ops"][0]["layer"], "commentary");
    assert_eq!(json["ops"][0]["name"], "Op Name");
    assert_eq!(json["ops"][2]["op"], "begin_layer");
    assert!(json["ops"][2].get("name").is_none());
    assert_eq!(json["ops"][3]["op"], "end_layer");
    assert_eq!(json["ops"][3]["layer"], "notes");
    assert_eq!(json["ops"][4], serde_json::json!({ "op": "end_layer" }));
    assert_eq!(
        json["resources"]["layers"]["commentary"]["name"],
        "Commentary"
    );
    assert_eq!(
        json["resources"]["layers"]["commentary"]["default_visible"],
        false
    );

    let parsed: PagePresentation = serde_json::from_value(json).unwrap();
    assert_eq!(parsed, page);

    // Absent `layers` resources and an `end_layer` without an id are valid.
    let minimal = serde_json::json!({
        "schema": "arrolio.pps",
        "schema_version": "0.1.0",
        "page": { "number": 1 },
        "ops": [{ "op": "end_layer" }],
        "resources": {}
    });
    let parsed: PagePresentation = serde_json::from_value(minimal).unwrap();
    assert!(parsed.resources.layers.is_none());
    assert_eq!(
        parsed.ops,
        vec![Op::EndLayer { layer: None }],
        "end_layer defaults its optional layer id"
    );
}

#[test]
fn pps_language_round_trips_layers() {
    let page = layers_fixture();
    let text = print_pps(&page).expect("prints");
    assert!(text.contains("begin_layer {"), "{text}");
    assert!(text.contains("layer: \"commentary\""), "{text}");
    assert!(text.contains("end_layer {"), "{text}");
    assert!(text.contains("layers: {"), "{text}");
    assert!(text.contains("default_visible: false"), "{text}");

    let parsed = parse_pps(&text).expect("parses");
    assert_eq!(parsed, page);
    assert_eq!(print_pps(&parsed).unwrap(), text);

    // Bare `end_layer` and a `begin_layer` without a name parse too.
    let bare = parse_pps(
        "pps \"0.1.0\" {\n  page: { number: 1 }\n  ops: [ begin_layer { layer: \"l1\" } end_layer ]\n  resources: {}\n}\n",
    )
    .expect("parses");
    assert_eq!(
        bare.ops,
        vec![
            Op::BeginLayer {
                layer: "l1".to_string(),
                name: None,
            },
            Op::EndLayer { layer: None },
        ]
    );
}

#[test]
fn pdf_emits_ocg_properties_and_balanced_marked_content() {
    let page = layers_fixture();
    let bytes = render_pdf(&page, 200.0, 100.0).expect("renders");
    let document = parse_document(&bytes);
    let catalog = catalog(&document);

    let oc_properties = catalog
        .get(b"OCProperties")
        .expect("catalog has /OCProperties");
    let Some(Value::Array(ocgs)) = oc_properties.get(b"OCGs") else {
        panic!("/OCProperties has no /OCGs array");
    };
    assert_eq!(ocgs.len(), 2, "one OCG per distinct layer");

    let first = resolve(&document, &ocgs[0]);
    let second = resolve(&document, &ocgs[1]);
    assert_eq!(first.get(b"Type"), Some(&Value::name(b"OCG")));
    assert_eq!(second.get(b"Type"), Some(&Value::name(b"OCG")));
    assert_eq!(
        first.get(b"Name").and_then(|name| name.as_bytes()),
        Some(b"Commentary".as_slice()),
        "first OCG is the first layer in op order"
    );
    assert_eq!(
        second.get(b"Name").and_then(|name| name.as_bytes()),
        Some(b"Collation".as_slice())
    );

    let default = oc_properties.get(b"D").expect("/OCProperties /D");
    let Some(Value::Array(order)) = default.get(b"Order") else {
        panic!("/D has no /Order array");
    };
    assert_eq!(order, ocgs, "/Order lists the OCGs in registration order");
    let Some(Value::Array(on)) = default.get(b"ON") else {
        panic!("/D has no /ON array");
    };
    assert_eq!(on.len(), 1);
    assert_eq!(resolve(&document, &on[0]), first);
    let Some(Value::Array(off)) = default.get(b"OFF") else {
        panic!("/D has no /OFF array");
    };
    assert_eq!(off.len(), 1);
    assert_eq!(resolve(&document, &off[0]), second);

    // Page resources expose the OCGs under /Properties as /MC1, /MC2.
    let page = page_object(&document);
    let resources = resolve(&document, page.get(b"Resources").expect("Resources"));
    let properties = resources.get(b"Properties").expect("Resources /Properties");
    assert_eq!(
        resolve(&document, properties.get(b"MC1").expect("MC1 property")),
        first
    );
    assert_eq!(
        resolve(&document, properties.get(b"MC2").expect("MC2 property")),
        second
    );

    let content = content_stream(&document);
    let markers: Vec<&str> = content
        .lines()
        .filter(|line| line.contains("BDC") || line.trim() == "EMC")
        .collect();
    assert_eq!(
        markers,
        vec!["/OC /MC1 BDC", "/OC /MC2 BDC", "EMC", "EMC"],
        "nested layers balance their marked-content sequences: {content}"
    );
}

#[test]
fn pdf_without_layers_has_no_oc_properties() {
    let page = layer_page(vec![rect_op()], None);
    let bytes = render_pdf(&page, 100.0, 100.0).expect("renders");
    let document = parse_document(&bytes);
    assert!(catalog(&document).get(b"OCProperties").is_none());
    let content = content_stream(&document);
    assert!(!content.contains("/OC "), "{content}");
}

#[test]
fn pdf_registers_a_shared_layer_once_across_pages() {
    use arrolio::render_pdf::{render_document, PdfPage};

    let first = layers_fixture();
    let mut second = layers_fixture();
    second.page.number = 2;
    let pages = [
        PdfPage {
            presentation: &first,
            width: 200.0,
            height: 100.0,
        },
        PdfPage {
            presentation: &second,
            width: 200.0,
            height: 100.0,
        },
    ];
    let bytes = render_document(&pages, None, &[]).expect("renders");
    let document = parse_document(&bytes);
    let oc_properties = catalog(&document)
        .get(b"OCProperties")
        .expect("OCProperties");
    let Some(Value::Array(ocgs)) = oc_properties.get(b"OCGs") else {
        panic!("no /OCGs");
    };
    assert_eq!(ocgs.len(), 2, "layers are registered once per document");

    for object in document
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&Value::name(b"Page")))
    {
        let resources = resolve(&document, object.value.get(b"Resources").unwrap());
        let properties = resources.get(b"Properties").expect("Properties");
        assert!(properties.get(b"MC1").is_some());
        assert!(properties.get(b"MC2").is_some());
    }
}

#[test]
fn svg_wraps_layers_in_data_layer_groups() {
    let mut layers = BTreeMap::new();
    layers.insert(
        "commentary".to_string(),
        LayerResource {
            name: Some("A < B & \"C\"".to_string()),
            default_visible: None,
        },
    );
    let page = layer_page(
        vec![
            Op::BeginLayer {
                layer: "commentary".to_string(),
                name: None,
            },
            rect_op(),
            Op::BeginLayer {
                layer: "inner".to_string(),
                name: Some("Inner".to_string()),
            },
            rect_op(),
            Op::EndLayer {
                layer: Some("inner".to_string()),
            },
            Op::BeginLayer {
                layer: "plain".to_string(),
                name: None,
            },
            Op::EndLayer {
                layer: Some("plain".to_string()),
            },
            Op::EndLayer {
                layer: Some("commentary".to_string()),
            },
        ],
        Some(layers),
    );
    let svg = render_svg(&page, 200.0, 100.0);
    assert!(
        svg.contains(
            "<g data-layer=\"commentary\" data-layer-name=\"A &lt; B &amp; &quot;C&quot;\">"
        ),
        "{svg}"
    );
    assert!(svg.contains("<g data-layer=\"inner\" data-layer-name=\"Inner\">"));
    assert!(
        svg.contains("<g data-layer=\"plain\" data-layer-name=\"plain\">"),
        "a layer without a resource or op name falls back to its id"
    );
    assert_eq!(svg.matches("data-layer=").count(), 3);
    assert_eq!(svg.matches("</g>").count(), 3);
    assert!(svg.ends_with("</svg>\n"));
}

#[test]
fn html_wraps_layers_in_data_layer_divs() {
    let page = layers_fixture();
    let html = render_html(&page, 200.0, 100.0);
    assert!(html.contains("<div data-layer=\"commentary\" data-layer-name=\"Commentary\">"));
    assert!(html.contains("<div data-layer=\"collation\" data-layer-name=\"Collation\">"));
    assert_eq!(html.matches("data-layer=").count(), 2);
}

fn psm_document() -> LayoutDocument {
    let media_box = Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 100.0,
    };
    let rect = Rect {
        x: 10.0,
        y: 20.0,
        width: 100.0,
        height: 20.0,
    };
    let line = Line {
        kind: LineKind::Line,
        id: "line-1".to_string(),
        baseline: Point { x: 10.0, y: 34.0 },
        size: Size {
            width: 100.0,
            height: 14.0,
        },
        items: vec![Run::TextRun(TextRun {
            id: "run-1".to_string(),
            font: "Times-Roman".to_string(),
            size: 11.0,
            text: Some("Layered".to_string()),
            glyphs: None,
            advances: Some(vec![7.0]),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            style: None,
            decorations: None,
        })],
        align: None,
    };
    let block = TextBlock {
        id: "block-1".to_string(),
        role: None,
        rect,
        lines: vec![line],
        style: None,
        character_grid: None,
        layer: None,
    };
    let page = Page {
        id: None,
        number: 1,
        page_master: "body".to_string(),
        media_box,
        crop_box: None,
        bleed_box: None,
        rotation: None,
        regions: vec![Region {
            name: "body".to_string(),
            rect,
            items: vec![BoxItem::TextBlock(block)],
        }],
        character_grid: None,
    };
    LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document: DocumentInfo {
            id: None,
            title: "Layered".to_string(),
            lang: "en".to_string(),
            direction: Direction::Ltr,
        },
        pages: vec![page],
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
fn lowering_wraps_ops_in_a_layer_and_renders_pdf_and_svg() {
    let document = psm_document();
    let mut page = lower_psm(&document).into_iter().next().expect("one page");
    page.ops = wrap_in_layer(page.ops, "commentary");
    page.resources.layers = Some(BTreeMap::from([(
        "commentary".to_string(),
        LayerResource {
            name: Some("Commentary".to_string()),
            default_visible: Some(false),
        },
    )]));

    assert!(matches!(
        page.ops.first(),
        Some(Op::BeginLayer { layer, name: None }) if layer == "commentary"
    ));
    assert!(matches!(
        page.ops.last(),
        Some(Op::EndLayer { layer: Some(layer) }) if layer == "commentary"
    ));

    let text = print_pps(&page).expect("prints");
    assert_eq!(parse_pps(&text).expect("parses"), page);

    let svg = render_svg(&page, 200.0, 100.0);
    assert!(svg.contains("<g data-layer=\"commentary\" data-layer-name=\"Commentary\">"));
    assert!(svg.contains("Layered"));
    assert_eq!(svg.matches("</g>").count(), 1);

    let bytes = render_pdf(&page, 200.0, 100.0).expect("renders");
    let pdf = parse_document(&bytes);
    let oc_properties = catalog(&pdf).get(b"OCProperties").expect("OCProperties");
    let Some(Value::Array(ocgs)) = oc_properties.get(b"OCGs") else {
        panic!("no /OCGs");
    };
    assert_eq!(ocgs.len(), 1);
    let ocg = resolve(&pdf, &ocgs[0]);
    assert_eq!(ocg.get(b"Type"), Some(&Value::name(b"OCG")));
    assert_eq!(
        ocg.get(b"Name").and_then(|name| name.as_bytes()),
        Some(b"Commentary".as_slice())
    );

    let default = oc_properties.get(b"D").expect("/D");
    let Some(Value::Array(on)) = default.get(b"ON") else {
        panic!("no /ON");
    };
    assert!(on.is_empty(), "default-off layer must not be in /ON");
    let Some(Value::Array(off)) = default.get(b"OFF") else {
        panic!("no /OFF");
    };
    assert_eq!(off.len(), 1);
    assert_eq!(resolve(&pdf, &off[0]), ocg);

    let content = content_stream(&pdf);
    assert!(content.contains("/OC /MC1 BDC"), "{content}");
    assert_eq!(content.matches("EMC").count(), 1, "{content}");
    assert!(content.contains("(Layered) Tj"), "{content}");
}
