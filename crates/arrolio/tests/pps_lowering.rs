use std::fs;
use std::path::PathBuf;

use arrolio::common::{CharacterGrid, ImageRef, PathCommand, PathOp, Point, Rect, Size};
use arrolio::font_embed::VerticalMetrics;
use arrolio::language::{parse_pps, print_pps};
use arrolio::pps::{lower_psm, DrawBody, Op};
use arrolio::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, BoxRef, Image, LayoutDocument, Line, LineKind,
    Orientation, Path, Region, Run, StructChild, StructNamespace, StructNode, TextBlock,
    TextDirection, TextRun,
};

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

fn fixture(model: &str, name: &str) -> String {
    fs::read_to_string(schemas_dir().join("fixtures").join(model).join(name))
        .unwrap_or_else(|err| panic!("fixture {model}/{name} readable: {err}"))
}

#[test]
fn lowering_fixture_matches_expected_ops_and_resources() {
    let json = fixture("psm", "valid-minimal.json");
    let document: LayoutDocument = serde_json::from_str(&json).unwrap();
    let pages = lower_psm(&document);

    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    assert_eq!(page.schema, "arrolio.pps");
    assert_eq!(page.schema_version, "0.1.0");
    assert_eq!(page.page.number, 1);
    assert_eq!(page.page.page_master.as_deref(), Some("body"));

    assert!(matches!(
        &page.ops[0],
        Op::BeginMarkedContent { tag, mcid, struct_id }
            if tag == "P" && *mcid == 0 && struct_id == "struct-p"
    ));
    match &page.ops[1] {
        Op::GlyphText { run } => {
            assert_eq!(run.font, "F1");
            assert_eq!(run.text.as_deref(), Some("Hello, World!"));
            assert_eq!(run.advances, vec![3.5, 3.5]);
            assert_eq!(run.baseline, Point { x: 72.0, y: 84.0 });
            assert_eq!(run.size, Some(11.0));
        }
        other => panic!("expected glyph_text op, got {other:?}"),
    }
    assert!(matches!(&page.ops[2], Op::EndMarkedContent));

    let fonts = page.resources.fonts.as_ref().unwrap();
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts["F1"].name, "Times-Roman");
    assert_eq!(page.resources.images.as_ref().unwrap().len(), 0);
}

#[test]
fn glyph_runs_carry_deterministic_ids_anchors_and_ivs() {
    let json = fixture("psm", "valid-minimal.json");
    let mut document: LayoutDocument = serde_json::from_str(&json).unwrap();
    let mut block_id = String::new();
    for region in &mut document.pages[0].regions {
        if let Some(BoxItem::TextBlock(block)) = region.items.first_mut() {
            block_id = block.id.clone();
            if let Some(Run::TextRun(run)) = block.lines[0].items.first_mut() {
                run.id = "run-ivs".to_string();
                run.text = Some("A\u{E0100}".to_string());
            }
        }
    }
    document.anchors.push(Anchor {
        id: Some("anchor-ivs".to_string()),
        source: AnchorSource {
            node: "node-ivs".to_string(),
            offset_range: [0, 2],
        },
        page: 1,
        box_id: block_id,
        glyph_range: Some([0, 2]),
        kind: AnchorKind::Structure,
    });
    let pages = lower_psm(&document);
    let Op::GlyphText { run } = &pages[0].ops[1] else {
        panic!("expected glyph_text op");
    };
    assert_eq!(run.id.as_deref(), Some("run-ivs"));
    let anchors = run.anchors.as_deref().unwrap_or(&[]);
    assert!(anchors.contains(&"anchor-ivs".to_string()), "{anchors:?}");
    assert_eq!(run.variation_selectors, Some(vec![0xE0100]));
    let text = print_pps(&pages[0]).expect("prints");
    assert_eq!(parse_pps(&text).expect("parses"), pages[0]);
}

#[test]
fn page_character_grid_and_font_vertical_metrics_hooks_round_trip() {
    let grid = CharacterGrid {
        char_pitch: 18.0,
        line_pitch: 24.0,
        chars_per_line: 12,
        lines_per_page: 10,
    };
    let json = fixture("psm", "valid-minimal.json");
    let mut document: LayoutDocument = serde_json::from_str(&json).unwrap();
    document.pages[0].character_grid = Some(grid);
    let pages = lower_psm(&document);
    assert_eq!(pages[0].character_grid, Some(grid));

    let metrics = VerticalMetrics {
        default_advance: 1000,
        default_origin_y: 880,
        vertical_advances: vec![(2, 1000)],
        vertical_origins: vec![(2, 880)],
    };
    let mut page = pages[0].clone();
    for font in page.resources.fonts.as_mut().unwrap().values_mut() {
        font.vertical_metrics = Some(metrics.clone());
    }
    let text = print_pps(&page).expect("prints");
    let parsed = parse_pps(&text).expect("parses");
    assert_eq!(parsed, page);
    assert_eq!(
        parsed.resources.fonts.unwrap()["F1"].vertical_metrics,
        Some(metrics)
    );
}

#[test]
fn lowering_result_round_trips_through_the_pps_language() {
    let json = fixture("psm", "valid-minimal.json");
    let document: LayoutDocument = serde_json::from_str(&json).unwrap();
    let page = lower_psm(&document).into_iter().next().unwrap();
    let text = print_pps(&page).expect("prints");
    let parsed = parse_pps(&text).expect("parses");
    assert_eq!(parsed, page);
}

fn line(id: &str, baseline: Point) -> Line {
    Line {
        kind: LineKind::Line,
        id: id.to_string(),
        baseline,
        size: Size {
            width: 40.0,
            height: 12.0,
        },
        items: vec![Run::TextRun(TextRun {
            id: format!("{id}-r"),
            font: "Times-Roman".to_string(),
            size: 11.0,
            text: Some("A".to_string()),
            glyphs: None,
            advances: Some(vec![7.0]),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            style: None,
            decorations: None,
        })],
        align: None,
    }
}

fn struct_node(id: &str, box_id: &str) -> StructNode {
    StructNode {
        id: id.to_string(),
        role: "Figure".to_string(),
        namespace: StructNamespace::Ssn20,
        children: vec![StructChild::BoxRef(BoxRef {
            box_id: box_id.to_string(),
        })],
        alt: None,
        actual_text: None,
        lang: None,
    }
}

#[test]
fn lowering_handles_images_paths_groups_and_mcids() {
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 50.0,
    };
    let image = Image {
        id: "img-1".to_string(),
        role: None,
        rect,
        image: ImageRef {
            resource: "assets/fig.jpg".to_string(),
            alt: None,
            width: None,
            height: None,
        },
        style: None,
    };
    let path = Path {
        id: "path-1".to_string(),
        role: None,
        rect: Some(rect),
        path: vec![
            PathCommand {
                op: PathOp::M,
                points: Some(vec![[0.0, 0.0]]),
            },
            PathCommand {
                op: PathOp::Z,
                points: None,
            },
        ],
        style: None,
    };
    let text = TextBlock {
        id: "block-1".to_string(),
        role: None,
        rect,
        lines: vec![line("l1", Point { x: 1.0, y: 2.0 })],
        style: None,
        character_grid: None,
        layer: None,
    };
    let page = arrolio::psm::Page {
        id: None,
        number: 2,
        page_master: "body".to_string(),
        media_box: Rect {
            x: 0.0,
            y: 0.0,
            width: 595.0,
            height: 842.0,
        },
        crop_box: None,
        bleed_box: None,
        rotation: None,
        regions: vec![Region {
            name: "body".to_string(),
            rect,
            items: vec![
                BoxItem::Image(image.clone()),
                BoxItem::Path(path.clone()),
                BoxItem::Group(arrolio::psm::Group {
                    id: "group-1".to_string(),
                    role: None,
                    rect,
                    children: vec![BoxItem::TextBlock(text)],
                    style: None,
                }),
            ],
        }],
        character_grid: None,
    };
    let document = LayoutDocument {
        schema: "arrolio.psm".to_string(),
        schema_version: "0.1.0".to_string(),
        document: arrolio::psm::DocumentInfo {
            id: None,
            title: "t".to_string(),
            lang: "en".to_string(),
            direction: arrolio::common::Direction::Ltr,
        },
        pages: vec![page],
        streams: Vec::new(),
        anchors: Vec::new(),
        structure: StructNode {
            id: "struct-root".to_string(),
            role: "Document".to_string(),
            namespace: StructNamespace::Ssn20,
            children: vec![StructChild::Node(struct_node("struct-img", "img-1"))],
            alt: None,
            actual_text: None,
            lang: None,
        },
        annotations: Vec::new(),
        diagnostics: Vec::new(),
    };
    let lowered = lower_psm(&document);
    let page = &lowered[0];
    let tags: Vec<(&str, u32)> = page
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::BeginMarkedContent { tag, mcid, .. } => Some((tag.as_str(), *mcid)),
            _ => None,
        })
        .collect();
    assert_eq!(tags, vec![("Figure", 0)]);
    let draws: Vec<&DrawBody> = page
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Draw { body } => Some(body),
            _ => None,
        })
        .collect();
    assert_eq!(draws.len(), 2);
    match draws[0] {
        DrawBody::Image(draw) => {
            assert_eq!(draw.image, "I1");
            assert_eq!(draw.rect, rect);
        }
        other => panic!("expected image draw, got {other:?}"),
    }
    assert!(matches!(draws[1], DrawBody::Path(_)));

    let images = page.resources.images.as_ref().unwrap();
    assert_eq!(images["I1"].format, arrolio::pps::ImageFormat::Jpeg);
    assert_eq!(images["I1"].image_ref, "assets/fig.jpg");
    let fonts = page.resources.fonts.as_ref().unwrap();
    assert_eq!(fonts["F1"].name, "Times-Roman");
}
