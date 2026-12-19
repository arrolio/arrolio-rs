//! Golden `layout.json` suite: the Rust port of the Ruby
//! `scripts/layout_golden.rb` generator and its
//! `spec/arrolio/harness/layout_golden_spec.rb` examples.
//!
//! Builds a small deterministic PSM document from a fixed LayoutSpec: a text
//! page with a heading, inline runs and a footnote, a second text page, and a
//! manual page carrying rect/line/image boxes. The document goes through the
//! engine, is canonicalized, and validated against `schemas/psm.schema.json`;
//! the first lowered PPS page is validated against `schemas/pps.schema.json`.
//! Both are diffed against `tests/fixtures/golden/layout.json` and
//! `tests/fixtures/golden/page-1.pps.json`.
//!
//! Regenerate the goldens with:
//!   ARROLIO_UPDATE_GOLDEN=1 cargo test --test layout_golden

#[path = "common/schema.rs"]
mod schema;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;

use serde_json::Value;

use arrolio::canonical::canonical_json;
use arrolio::common::{
    Alignment, BoxEdges, Direction, ImageRef, Length, PathCommand, PathOp, Rect, Size,
    Style as CommonStyle,
};
use arrolio::diff::diff_json;
use arrolio::engine::layout_flowables;
use arrolio::flowables::{
    Flowable, Footnote, FootnoteMarkerFlowable, HeadingFlowable, PageBreak, TextFlowable, TextStyle,
};
use arrolio::layout_spec::{self, Loader};
use arrolio::layoutspec::{Flow, LayoutSpec, Margins, PageMaster, PageSize};
use arrolio::pps::lower_psm;
use arrolio::psm::{
    BoxItem, BoxRef, BreakKind, DocumentInfo, Fragment, Image, LayoutDocument, Page,
    Path as PsmPath, Region, StructChild, StructNamespace, StructNode,
};
use arrolio::textlayout::ParagraphRun;
use arrolio::{LAYOUTSPEC_SCHEMA, SCHEMA_VERSION};

const TITLE: &str = "Golden layout sample";
const PSM_GOLDEN: &str = "layout.json";
const PPS_GOLDEN: &str = "page-1.pps.json";
const LAYOUT_SPEC_YAML: &str = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
    margins: { top: 50, bottom: 70, left: 50, right: 50 }
styles:
  body: { font_name: Times-Roman, font_size: 11, line_spacing: 1.2 }
  heading_1: { parent: body, font_name: Times-Bold, font_size: 16 }
  strong: { parent: body, font_name: Times-Bold }
  em: { parent: body, font_name: Times-Italic }
  monospace: { parent: body, font_name: Courier }
  footnote: { parent: body, font_size: 9 }
";

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("golden")
}

fn golden_path(name: &str) -> PathBuf {
    golden_dir().join(name)
}

fn update_requested() -> bool {
    std::env::var("ARROLIO_UPDATE_GOLDEN").is_ok_and(|value| value == "1")
}

fn text_style(spec: &layout_spec::LayoutSpec, name: &str) -> TextStyle {
    TextStyle::from(&spec.resolve_style(name))
}

/// Resolves the Ruby-flavor `LayoutSpec` page template into the engine's
/// `PageMaster` (the same projection `config_driven_pipeline` uses).
fn page_master(spec: &layout_spec::LayoutSpec) -> PageMaster {
    let template = spec.page_template(None).expect("default page template");
    PageMaster {
        size: PageSize::Custom(Size {
            width: template.page_size.0,
            height: template.page_size.1,
        }),
        margins: Margins::Edges(BoxEdges {
            top: Some(Length::Float(template.margins.top)),
            right: Some(Length::Float(template.margins.right)),
            bottom: Some(Length::Float(template.margins.bottom)),
            left: Some(Length::Float(template.margins.left)),
            start: None,
            end: None,
        }),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: template.character_grid,
        furniture: None,
    }
}

/// Minimal v0 `LayoutSpec` carrying the footnote style the engine's PSM
/// emitter reads (the Ruby emitter takes the flavor spec directly).
fn engine_layout_spec(spec: &layout_spec::LayoutSpec) -> LayoutSpec {
    let footnote = spec.resolve_style("footnote");
    let mut styles = BTreeMap::new();
    styles.insert(
        "footnote".to_string(),
        CommonStyle {
            font: Some(footnote.font_name.clone()),
            size: Some(Length::Float(footnote.font_size)),
            align: Some(Alignment::Left),
            ..CommonStyle::default()
        },
    );
    LayoutSpec {
        schema: LAYOUTSPEC_SCHEMA.to_string(),
        schema_version: SCHEMA_VERSION.to_string(),
        page_masters: BTreeMap::new(),
        styles: Some(styles),
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

fn styled_run(style: &TextStyle, text: &str) -> ParagraphRun {
    let mut run = style.run(text);
    run.font = Some(style.font_name.clone());
    run
}

fn text_flowable(text: &str, style: &TextStyle) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![styled_run(style, text)],
        style.clone(),
    ))
}

fn inline_runs_flowable(
    body: &TextStyle,
    strong: &TextStyle,
    em: &TextStyle,
    monospace: &TextStyle,
) -> Flowable {
    let runs = vec![
        styled_run(body, "Inline runs: "),
        styled_run(strong, "bold"),
        styled_run(body, ", "),
        styled_run(em, "italic"),
        styled_run(body, " and "),
        styled_run(monospace, "monospace"),
        styled_run(body, "."),
    ];
    Flowable::Text(TextFlowable::new(runs, body.clone()))
}

fn golden_flowables(
    body: &TextStyle,
    heading: &TextStyle,
    strong: &TextStyle,
    em: &TextStyle,
    monospace: &TextStyle,
    footnote: &TextStyle,
) -> Vec<Flowable> {
    let footnote_content = Footnote::new("1", vec!["A footnote body.".to_string()]).with_id("fn-1");
    vec![
        Flowable::Heading(
            HeadingFlowable::new("Introduction", heading.clone())
                .with_level(1)
                .with_number("1")
                .with_id("sec-1"),
        ),
        text_flowable("Hello, golden world.", body),
        inline_runs_flowable(body, strong, em, monospace),
        Flowable::FootnoteMarker(
            FootnoteMarkerFlowable::new(footnote_content).with_style(footnote.clone()),
        ),
        Flowable::PageBreak(PageBreak::new()),
        Flowable::Heading(
            HeadingFlowable::new("Details", heading.clone())
                .with_level(1)
                .with_number("2")
                .with_id("sec-2"),
        ),
        text_flowable("Another clause body.", body),
    ]
}

/// Converts a bottom-left (PDF-style) box into canonical top-left geometry.
fn bottom_left_rect(x: f64, y: f64, width: f64, height: f64, page_height: f64) -> Rect {
    Rect {
        x,
        y: page_height - (y + height),
        width,
        height,
    }
}

fn stroke_style(stroke_width: f64) -> CommonStyle {
    let mut style = CommonStyle::default();
    style
        .extra
        .insert("stroke_color".to_string(), Value::from("black"));
    style
        .extra
        .insert("stroke_width".to_string(), Value::from(stroke_width));
    style
}

fn rect_path(id: &str, outline: Rect, stroke_width: f64) -> PsmPath {
    let x0 = outline.x;
    let y0 = outline.y;
    let x1 = outline.x + outline.width;
    let y1 = outline.y + outline.height;
    PsmPath {
        id: id.to_string(),
        role: None,
        rect: Some(outline),
        path: vec![
            PathCommand {
                op: PathOp::M,
                points: Some(vec![[x0, y0]]),
            },
            PathCommand {
                op: PathOp::L,
                points: Some(vec![[x1, y0]]),
            },
            PathCommand {
                op: PathOp::L,
                points: Some(vec![[x1, y1]]),
            },
            PathCommand {
                op: PathOp::L,
                points: Some(vec![[x0, y1]]),
            },
            PathCommand {
                op: PathOp::Z,
                points: None,
            },
        ],
        style: Some(stroke_style(stroke_width)),
    }
}

fn line_path(id: &str, start: [f64; 2], end: [f64; 2], stroke_width: f64) -> PsmPath {
    let outline = Rect {
        x: start[0].min(end[0]),
        y: start[1].min(end[1]),
        width: (end[0] - start[0]).abs(),
        height: (end[1] - start[1]).abs(),
    };
    PsmPath {
        id: id.to_string(),
        role: None,
        rect: Some(outline),
        path: vec![
            PathCommand {
                op: PathOp::M,
                points: Some(vec![start]),
            },
            PathCommand {
                op: PathOp::L,
                points: Some(vec![end]),
            },
        ],
        style: Some(stroke_style(stroke_width)),
    }
}

fn image_box(id: &str, rect: Rect, resource: &str) -> Image {
    Image {
        id: id.to_string(),
        role: None,
        rect,
        image: ImageRef {
            resource: resource.to_string(),
            alt: None,
            width: None,
            height: None,
        },
        style: None,
    }
}

/// Third page: shapes cannot come from the text engine, so it is a manual
/// PSM page carrying rect/line/image boxes (mirrors Ruby `manual_page`).
fn manual_page(number: u32, media_box: Rect) -> Page {
    let page_height = media_box.height;
    let items = vec![
        BoxItem::Path(rect_path(
            &format!("pg{number}-body-b0"),
            bottom_left_rect(60.0, 500.0, 100.0, 20.0, page_height),
            1.0,
        )),
        BoxItem::Path(line_path(
            &format!("pg{number}-body-b1"),
            [60.0, page_height - 400.0],
            [200.0, page_height - 400.0],
            0.5,
        )),
        BoxItem::Image(image_box(
            &format!("pg{number}-body-b2"),
            bottom_left_rect(60.0, 300.0, 100.0, 50.0, page_height),
            "assets/fig.png",
        )),
    ];
    Page {
        id: Some(format!("pg{number}")),
        number,
        page_master: "body".to_string(),
        media_box,
        crop_box: None,
        bleed_box: None,
        rotation: None,
        regions: vec![Region {
            name: "body".to_string(),
            rect: bottom_left_rect(50.0, 50.0, 495.0, 700.0, page_height),
            items,
        }],
        character_grid: None,
    }
}

/// Appends the manual page to the engine's PSM document: page, body stream
/// fragment (closing the previous page's fragment with a page break), and the
/// image's structure node.
fn append_manual_page(document: &mut LayoutDocument) {
    let number = u32::try_from(document.pages.len() + 1).expect("page count fits u32");
    let media_box = document.pages[0].media_box;
    let page = manual_page(number, media_box);
    let item_count = u32::try_from(page.regions[0].items.len()).expect("item count fits u32");
    document.pages.push(page);
    let body_stream = document
        .streams
        .iter_mut()
        .find(|stream| stream.flow == Flow::Body)
        .expect("body stream exists");
    if let Some(last) = body_stream.fragments.last_mut() {
        last.break_kind = BreakKind::Page;
    }
    body_stream.fragments.push(Fragment {
        id: Some(format!("frag-{number}")),
        page: number,
        region: "body".to_string(),
        item_range: [0, item_count],
        break_kind: BreakKind::None,
        continuation: None,
    });
    document
        .structure
        .children
        .push(StructChild::Node(StructNode {
            id: format!("struct-pg{number}-body-b2"),
            role: "Figure".to_string(),
            namespace: StructNamespace::Ssn20,
            children: vec![StructChild::BoxRef(BoxRef {
                box_id: format!("pg{number}-body-b2"),
            })],
            alt: None,
            actual_text: None,
            lang: None,
        }));
}

fn golden_document() -> LayoutDocument {
    let spec = Loader::load_yaml(LAYOUT_SPEC_YAML).expect("golden layout spec loads");
    let body = text_style(&spec, "body");
    let heading = text_style(&spec, "heading_1");
    let strong = text_style(&spec, "strong");
    let em = text_style(&spec, "em");
    let monospace = text_style(&spec, "monospace");
    let footnote = text_style(&spec, "footnote");
    let flowables = golden_flowables(&body, &heading, &strong, &em, &monospace, &footnote);
    let master = page_master(&spec);
    let engine_spec = engine_layout_spec(&spec);
    let info = DocumentInfo {
        id: None,
        title: TITLE.to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    };
    let mut document = layout_flowables(&master, "body", &flowables, info, Some(&engine_spec));
    append_manual_page(&mut document);
    document
}

struct Emitted {
    document: LayoutDocument,
    psm_json: String,
    pps_json: String,
}

fn emit() -> Emitted {
    let document = golden_document();
    let psm_json = canonical_json(&document).expect("PSM canonicalizes");
    let pages = lower_psm(&document);
    let first = pages.first().expect("lowering yields a first page");
    let pps_json = canonical_json(first).expect("PPS canonicalizes");
    Emitted {
        document,
        psm_json,
        pps_json,
    }
}

fn write_golden(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .unwrap_or_else(|error| panic!("create {}: {error}", parent.display()));
    }
    fs::write(path, contents).unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

/// Windows checkouts may convert line endings; the golden comparison is
/// byte-exact over LF-normalized text.
fn read_golden(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("golden {} readable: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn parse_golden(path: &Path) -> Value {
    serde_json::from_str(&read_golden(path))
        .unwrap_or_else(|error| panic!("golden {} is valid JSON: {error}", path.display()))
}

/// Rewrites both goldens once when `ARROLIO_UPDATE_GOLDEN=1`; a no-op in the
/// default check mode (the working tree stays untouched).
fn prepare_goldens() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if update_requested() {
            let emitted = emit();
            write_golden(&golden_path(PSM_GOLDEN), &emitted.psm_json);
            write_golden(&golden_path(PPS_GOLDEN), &emitted.pps_json);
        }
    });
}

#[test]
fn committed_psm_golden_is_schema_valid() {
    prepare_goldens();
    let golden = parse_golden(&golden_path(PSM_GOLDEN));

    assert_eq!(golden["schema"], "arrolio.psm");
    assert_eq!(golden["schema_version"], SCHEMA_VERSION);
    assert_eq!(golden["document"]["title"], TITLE);
    if let Err(error) = schema::validate("psm", &golden) {
        panic!("PSM golden should validate against psm.schema.json: {error}");
    }
    let pages = golden["pages"].as_array().expect("pages is an array");
    assert!(pages.len() >= 2);
    assert_eq!(pages.len(), 3);
    let manual_items = pages[2]["regions"][0]["items"]
        .as_array()
        .expect("manual page body items");
    let kinds: Vec<&str> = manual_items
        .iter()
        .map(|item| item["type"].as_str().expect("item type"))
        .collect();
    assert_eq!(kinds, vec!["path", "path", "image"]);
}

#[test]
fn reemitting_the_golden_has_zero_differences() {
    prepare_goldens();
    let golden = parse_golden(&golden_path(PSM_GOLDEN));
    let emitted = emit();
    let actual: Value = serde_json::from_str(&emitted.psm_json).expect("emitted PSM JSON parses");

    let result = diff_json(&golden, &actual);
    assert!(result.differences.is_empty(), "{:?}", result.differences);
    assert!(result.equal);
}

#[test]
fn matches_committed_golden_bytes_after_canonicalization() {
    prepare_goldens();
    let emitted = emit();
    let canonical = canonical_json(&emitted.document).expect("PSM canonicalizes");

    assert_eq!(canonical, read_golden(&golden_path(PSM_GOLDEN)));
}

#[test]
fn committed_first_page_pps_golden_matches_lowered_page() {
    prepare_goldens();
    let pps = parse_golden(&golden_path(PPS_GOLDEN));
    let emitted = emit();
    let actual: Value = serde_json::from_str(&emitted.pps_json).expect("emitted PPS JSON parses");

    if let Err(error) = schema::validate("pps", &pps) {
        panic!("PPS golden should validate against pps.schema.json: {error}");
    }
    assert_eq!(pps["page"]["number"], 1);
    let result = diff_json(&pps, &actual);
    assert!(result.differences.is_empty(), "{:?}", result.differences);
    assert!(result.equal);
    let pages = lower_psm(&emitted.document);
    let canonical = canonical_json(&pages[0]).expect("PPS canonicalizes");
    assert_eq!(canonical, read_golden(&golden_path(PPS_GOLDEN)));
}

#[test]
fn emitting_twice_is_deterministic_for_psm_and_pps() {
    let first = emit();
    let second = emit();

    assert_eq!(first.psm_json, second.psm_json);
    assert_eq!(first.pps_json, second.pps_json);
}
