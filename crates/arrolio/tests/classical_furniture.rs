use std::collections::BTreeMap;

use arrolio::common::{
    Alignment, CharacterGrid, Direction, Length, PathCommand, PathOp, Rect, WritingMode,
};
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{PageBreak, TextFlowable, TextStyle};
use arrolio::language::{parse_layoutspec, print_layoutspec};
use arrolio::layoutspec::{
    ClassicalFurniture, ColophonCorner, ColophonSpec, ColumnRulesSpec, Columns, FishTailPosition,
    FishTailSpec, FrameSpec, LayoutSpec, LeafCenterSide, LeafCenterSpec, Margins, PageMaster,
    PageSize, PageSizeName, RunningHeadSpec,
};
use arrolio::pps::{lower_psm, DrawBody, Op};
use arrolio::psm::{BoxItem, DocumentInfo, LayoutDocument, Path, Run, TextBlock};
use arrolio::render_pdf::render_pdf;
use arrolio::render_svg::render_svg;
use arrolio::textlayout::ParagraphRun;

const A4_WIDTH: f64 = 595.276;
const A4_HEIGHT: f64 = 841.89;
const MARGIN: f64 = 72.0;

fn base_master() -> PageMaster {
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

fn text_style(writing_mode: WritingMode) -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_fallbacks: Vec::new(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        text_indent: 0.0,
        fill_color: None,
        underline: false,
        overline: false,
        emphasis_dot: false,
        wavy: false,
        side_line: None,
        line_pitch: None,
        widows: 1,
        keep_together: false,
        keep_with_next: false,
        page_break_before: false,
        page_break_after: false,
        page: None,
        running: None,
        line_break: arrolio::flowables::LineBreak::Greedy,
        writing_mode,
        text_orientation: Default::default(),
        combine_upright: None,
        text_autospace: false,
        font_kerning: false,
        hyphenate: false,
        hyphenation_lang: None,
    }
}

fn text(content: &str, writing_mode: WritingMode) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, 10.0)],
        text_style(writing_mode),
    ))
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "老子".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

fn classical_furniture() -> ClassicalFurniture {
    ClassicalFurniture {
        writing_mode: Some(WritingMode::TbRl),
        frame: Some(FrameSpec {
            inset: Some(Length::Float(6.0)),
            stroke_width: Some(1.25),
            double: Some(true),
            gap: Some(2.0),
            color: Some("#000000".to_string()),
        }),
        column_rules: Some(ColumnRulesSpec {
            enabled: None,
            count: None,
            width: Some(0.75),
            inset: Some(Length::Float(0.0)),
            color: None,
        }),
        fish_tail: Some(FishTailSpec {
            position: Some(FishTailPosition::Both),
            size: Some(16.0),
            filled: Some(true),
        }),
        leaf_center: Some(LeafCenterSpec {
            width: Some(30.0),
            side: Some(LeafCenterSide::End),
            text: Some("卷一".to_string()),
            size: Some(9.0),
        }),
        running_head: Some(RunningHeadSpec {
            text: "{title} {volume}".to_string(),
            volume: Some("上".to_string()),
            size: Some(10.0),
            align: Some(Alignment::Center),
        }),
        colophon: Some(ColophonSpec {
            corner: Some(ColophonCorner::BottomLeft),
            rect: None,
            text: Some("牌記".to_string()),
            size: Some(9.0),
        }),
    }
}

fn classical_master() -> PageMaster {
    PageMaster {
        columns: Some(Columns {
            count: 4,
            gap: None,
            width: None,
            rule: None,
        }),
        furniture: Some(classical_furniture()),
        ..base_master()
    }
}

fn text_content(block: &TextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .filter_map(|run| match run {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .collect()
}

fn item_id(item: &BoxItem) -> Outcome<'_> {
    match item {
        BoxItem::Path(path) => Outcome::Path(path),
        BoxItem::TextBlock(block) => Outcome::Text(block),
        other => panic!("unexpected furniture item: {other:?}"),
    }
}

#[derive(Debug)]
enum Outcome<'a> {
    Path(&'a Path),
    Text(&'a TextBlock),
}

impl Outcome<'_> {
    fn id(&self) -> &str {
        match self {
            Outcome::Path(path) => &path.id,
            Outcome::Text(block) => &block.id,
        }
    }
}

fn page_items<'a>(page: &'a arrolio::psm::Page) -> Vec<Outcome<'a>> {
    page.regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region")
        .items
        .iter()
        .map(item_id)
        .collect()
}

fn find_path<'a>(page: &'a arrolio::psm::Page, id: &str) -> &'a Path {
    page_items(page)
        .into_iter()
        .find_map(|item| match item {
            Outcome::Path(path) if path.id == id => Some(path),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing path {id}"))
}

fn find_text<'a>(page: &'a arrolio::psm::Page, id: &str) -> &'a TextBlock {
    page_items(page)
        .into_iter()
        .find_map(|item| match item {
            Outcome::Text(block) if block.id == id => Some(block),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing text block {id}"))
}

fn has_id(page: &arrolio::psm::Page, id: &str) -> bool {
    page_items(page).iter().any(|item| item.id() == id)
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "{what}: {actual} != {expected}"
    );
}

fn assert_rect_close(actual: &Rect, expected: &Rect) {
    assert_close(actual.x, expected.x, "rect x");
    assert_close(actual.y, expected.y, "rect y");
    assert_close(actual.width, expected.width, "rect width");
    assert_close(actual.height, expected.height, "rect height");
}

fn body_rect() -> Rect {
    Rect {
        x: MARGIN,
        y: MARGIN,
        width: A4_WIDTH - 2.0 * MARGIN,
        height: A4_HEIGHT - 2.0 * MARGIN,
    }
}

fn frame_rect() -> Rect {
    let body = body_rect();
    Rect {
        x: body.x - 6.0,
        y: body.y - 6.0,
        width: body.width + 12.0,
        height: body.height + 12.0,
    }
}

fn points(command: &PathCommand) -> Vec<[f64; 2]> {
    command.points.clone().unwrap_or_default()
}

#[test]
fn classical_furniture_emits_frame_rules_fishtails_leaf_center_and_colophon() {
    let document = layout_flowables(
        &classical_master(),
        "body",
        &[text("正文", WritingMode::LrTb)],
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];

    // 版框 — outer and inner border (雙邊), expanded 6pt from the body rect.
    let frame = find_path(page, "pg1-furniture-frame");
    let frame_rect_expected = frame_rect();
    assert_rect_close(
        frame.rect.as_ref().expect("frame rect"),
        &frame_rect_expected,
    );
    assert_eq!(frame.role.as_deref(), Some("page-furniture-frame"));
    let frame_style = frame.style.as_ref().expect("frame style");
    assert_eq!(
        frame_style
            .extra
            .get("stroke_color")
            .and_then(|v| v.as_str()),
        Some("#000000")
    );
    assert_close(
        frame_style
            .extra
            .get("stroke_width")
            .and_then(|v| v.as_f64())
            .expect("frame stroke width"),
        1.25,
        "frame stroke width",
    );
    assert!(frame_style.extra.get("fill_color").is_none());
    assert_eq!(frame.path.len(), 5);
    assert_eq!(frame.path[0].op, PathOp::M);
    assert_eq!(points(&frame.path[0]), vec![[66.0, 66.0]]);
    assert_eq!(frame.path[4].op, PathOp::Z);

    let inner = find_path(page, "pg1-furniture-frame-inner");
    assert_rect_close(
        inner.rect.as_ref().expect("inner rect"),
        &Rect {
            x: 68.0,
            y: 68.0,
            width: frame_rect_expected.width - 4.0,
            height: frame_rect_expected.height - 4.0,
        },
    );
    assert_eq!(inner.role.as_deref(), Some("page-furniture-frame-inner"));

    // 版心 — leaf-center strip at the end (right) side of the frame.
    let strip_x = frame_rect_expected.x + frame_rect_expected.width - 30.0;
    let leaf = find_path(page, "pg1-furniture-leaf-center");
    assert_rect_close(
        leaf.rect.as_ref().expect("leaf center rect"),
        &Rect {
            x: strip_x,
            y: frame_rect_expected.y,
            width: 30.0,
            height: frame_rect_expected.height,
        },
    );
    let leaf_text = find_text(page, "pg1-furniture-leaf-center-text");
    assert_eq!(text_content(leaf_text), "卷一");
    assert_close(leaf_text.rect.x, strip_x, "leaf text x");
    assert_close(leaf_text.rect.width, 30.0, "leaf text width");

    // 界行 — 4 columns derived from PageMaster.columns.count -> 3 rules.
    let column_width = frame_rect_expected.width / 4.0;
    for boundary in 1..=3 {
        let id = format!("pg1-furniture-rule-{boundary}");
        let rule = find_path(page, &id);
        let rule_rect = rule.rect.as_ref().expect("rule rect");
        assert_close(
            rule_rect.x,
            frame_rect_expected.x + f64::from(boundary) * column_width,
            "rule x",
        );
        assert_close(rule_rect.y, frame_rect_expected.y, "rule y");
        assert_close(rule_rect.height, frame_rect_expected.height, "rule height");
        assert_eq!(rule.path.len(), 2);
        assert_eq!(
            points(&rule.path[0]),
            vec![[rule_rect.x, frame_rect_expected.y]]
        );
        assert_eq!(
            points(&rule.path[1]),
            vec![[
                rule_rect.x,
                frame_rect_expected.y + frame_rect_expected.height
            ]]
        );
        let style = rule.style.as_ref().expect("rule style");
        assert_close(
            style
                .extra
                .get("stroke_width")
                .and_then(|v| v.as_f64())
                .expect("rule stroke width"),
            0.75,
            "rule stroke width",
        );
        assert_eq!(
            style.extra.get("stroke_color").and_then(|v| v.as_str()),
            Some("#000000")
        );
    }

    // 魚尾 — filled top and bottom tails spanning the leaf-center strip.
    let top = find_path(page, "pg1-furniture-fishtail-top");
    let top_rect = top.rect.as_ref().expect("top tail rect");
    assert_rect_close(
        top_rect,
        &Rect {
            x: strip_x,
            y: frame_rect_expected.y,
            width: 30.0,
            height: 16.0,
        },
    );
    assert_eq!(top.path.len(), 6);
    assert_eq!(top.path[5].op, PathOp::Z);
    assert_eq!(points(&top.path[0]), vec![[strip_x, 66.0]]);
    assert_eq!(points(&top.path[1]), vec![[strip_x + 30.0, 66.0]]);
    assert_eq!(points(&top.path[2]), vec![[strip_x + 30.0, 82.0]]);
    assert_eq!(points(&top.path[3]), vec![[strip_x + 15.0, 73.2]]);
    assert_eq!(points(&top.path[4]), vec![[strip_x, 82.0]]);
    let top_style = top.style.as_ref().expect("top tail style");
    assert_eq!(
        top_style.extra.get("fill_color").and_then(|v| v.as_str()),
        Some("#000000")
    );
    assert!(top_style.extra.get("stroke_color").is_none());

    let bottom = find_path(page, "pg1-furniture-fishtail-bottom");
    let bottom_rect = bottom.rect.as_ref().expect("bottom tail rect");
    let frame_bottom = frame_rect_expected.y + frame_rect_expected.height;
    assert_rect_close(
        bottom_rect,
        &Rect {
            x: strip_x,
            y: frame_bottom - 16.0,
            width: 30.0,
            height: 16.0,
        },
    );
    assert_eq!(points(&bottom.path[0]), vec![[strip_x, frame_bottom]]);
    assert_eq!(
        points(&bottom.path[3]),
        vec![[strip_x + 15.0, frame_bottom - 16.0 + 16.0 * 0.55]]
    );

    // 書眉 — template text above the frame.
    let head = find_text(page, "pg1-furniture-running-head");
    assert_eq!(text_content(head), "老子 上");
    assert_eq!(head.role.as_deref(), Some("page-furniture-running-head"));
    assert_close(head.rect.x, frame_rect_expected.x, "running head x");
    assert_close(
        head.rect.width,
        frame_rect_expected.width,
        "running head width",
    );
    assert_eq!(head.lines[0].align, Some(Alignment::Center));
    assert_close(
        head.rect.y + head.rect.height,
        frame_rect_expected.y - 4.0,
        "running head bottom",
    );
    assert!(head.rect.y >= 0.0);

    // 牌記 — colophon box and text in the bottom-left frame corner.
    let colophon_box = find_path(page, "pg1-furniture-colophon-box");
    let box_rect = colophon_box.rect.as_ref().expect("colophon box rect");
    assert_close(box_rect.x, frame_rect_expected.x, "colophon box x");
    assert_close(
        box_rect.y + box_rect.height,
        frame_bottom,
        "colophon box bottom",
    );
    assert_close(
        box_rect.width,
        frame_rect_expected.width * 0.35,
        "colophon box width",
    );
    let colophon = find_text(page, "pg1-furniture-colophon");
    assert_eq!(text_content(colophon), "牌記");
    assert_eq!(colophon.role.as_deref(), Some("page-furniture-colophon"));
    assert!(colophon.rect.x >= box_rect.x - 1e-6);
    assert!(colophon.rect.y >= box_rect.y - 1e-6);
    assert!(colophon.rect.x + colophon.rect.width <= box_rect.x + box_rect.width + 1e-6);
    assert!(colophon.rect.y + colophon.rect.height <= box_rect.y + box_rect.height + 1e-6);

    // Structure tree carries only content, not furniture.
    let structure_ids: Vec<String> = document
        .structure
        .children
        .iter()
        .filter_map(|child| match child {
            arrolio::psm::StructChild::Node(node) => Some(node.id.clone()),
            arrolio::psm::StructChild::BoxRef(_) => None,
        })
        .collect();
    assert!(structure_ids.iter().all(|id| !id.contains("furniture")));

    // Every furniture id is unique.
    let mut ids: Vec<String> = page_items(page)
        .iter()
        .map(|i| i.id().to_string())
        .collect();
    let total = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), total);
}

#[test]
fn column_rules_derive_count_from_columns_then_character_grid() {
    // columns.count = 3 -> 2 rules.
    let master = PageMaster {
        columns: Some(Columns {
            count: 3,
            gap: None,
            width: None,
            rule: None,
        }),
        character_grid: Some(CharacterGrid {
            char_pitch: 10.0,
            line_pitch: 100.0,
            chars_per_line: 20,
            lines_per_page: 10,
        }),
        furniture: Some(ClassicalFurniture {
            writing_mode: Some(WritingMode::TbRl),
            column_rules: Some(ColumnRulesSpec {
                enabled: None,
                count: None,
                width: None,
                inset: None,
                color: None,
            }),
            ..ClassicalFurniture::default()
        }),
        ..base_master()
    };
    let document = layout_flowables(
        &master,
        "body",
        &[text("正文", WritingMode::TbRl)],
        document_info(),
        None,
    );
    let page = &document.pages[0];
    assert!(has_id(page, "pg1-furniture-rule-1"));
    assert!(has_id(page, "pg1-furniture-rule-2"));
    assert!(!has_id(page, "pg1-furniture-rule-3"));

    // Without columns.count, vertical writing derives from the character
    // grid's line_pitch across the body width: floor(451.276 / 100) = 4
    // columns -> 3 rules.
    let grid_master = PageMaster {
        columns: None,
        character_grid: master.character_grid,
        furniture: master.furniture.clone(),
        ..base_master()
    };
    let document = layout_flowables(
        &grid_master,
        "body",
        &[text("正文", WritingMode::TbRl)],
        document_info(),
        None,
    );
    let page = &document.pages[0];
    let body = body_rect();
    let column_width = body.width / 4.0;
    for boundary in 1..=3 {
        let rule = find_path(page, &format!("pg1-furniture-rule-{boundary}"));
        let rect = rule.rect.as_ref().expect("rule rect");
        assert_close(
            rect.x,
            body.x + f64::from(boundary) * column_width,
            "rule x",
        );
    }
    assert!(!has_id(page, "pg1-furniture-rule-4"));

    // Explicit count overrides both.
    let explicit_master = PageMaster {
        columns: Some(Columns {
            count: 4,
            gap: None,
            width: None,
            rule: None,
        }),
        character_grid: master.character_grid,
        furniture: Some(ClassicalFurniture {
            writing_mode: Some(WritingMode::TbRl),
            column_rules: Some(ColumnRulesSpec {
                enabled: Some(true),
                count: Some(2),
                width: None,
                inset: None,
                color: None,
            }),
            ..ClassicalFurniture::default()
        }),
        ..base_master()
    };
    let document = layout_flowables(
        &explicit_master,
        "body",
        &[text("正文", WritingMode::TbRl)],
        document_info(),
        None,
    );
    let page = &document.pages[0];
    assert!(has_id(page, "pg1-furniture-rule-1"));
    assert!(!has_id(page, "pg1-furniture-rule-2"));

    // enabled: false suppresses the rules.
    let disabled_master = PageMaster {
        furniture: Some(ClassicalFurniture {
            writing_mode: Some(WritingMode::TbRl),
            column_rules: Some(ColumnRulesSpec {
                enabled: Some(false),
                count: Some(4),
                width: None,
                inset: None,
                color: None,
            }),
            ..ClassicalFurniture::default()
        }),
        ..base_master()
    };
    let document = layout_flowables(
        &disabled_master,
        "body",
        &[text("正文", WritingMode::TbRl)],
        document_info(),
        None,
    );
    assert!(page_items(&document.pages[0])
        .iter()
        .all(|item| !item.id().contains("furniture-rule")));
}

#[test]
fn unfilled_fish_tail_is_stroked_and_centered_without_leaf_center() {
    let master = PageMaster {
        furniture: Some(ClassicalFurniture {
            fish_tail: Some(FishTailSpec {
                position: Some(FishTailPosition::Top),
                size: Some(10.0),
                filled: Some(false),
            }),
            ..ClassicalFurniture::default()
        }),
        ..base_master()
    };
    let document = layout_flowables(
        &master,
        "body",
        &[text("A", WritingMode::LrTb)],
        document_info(),
        None,
    );
    let page = &document.pages[0];
    let body = body_rect();
    let tail = find_path(page, "pg1-furniture-fishtail-top");
    let rect = tail.rect.as_ref().expect("tail rect");
    assert_close(rect.x, body.x + (body.width - 10.0) / 2.0, "tail x");
    assert_close(rect.y, body.y, "tail y");
    assert_close(rect.width, 10.0, "tail width");
    assert_close(rect.height, 10.0, "tail height");
    let style = tail.style.as_ref().expect("tail style");
    assert!(style.extra.get("fill_color").is_none());
    assert_eq!(
        style.extra.get("stroke_color").and_then(|v| v.as_str()),
        Some("#000000")
    );
    assert!(!has_id(page, "pg1-furniture-fishtail-bottom"));
    // No frame configured: the body rectangle is used as the furniture area.
    assert!(!has_id(page, "pg1-furniture-frame"));
}

#[test]
fn colophon_default_corner_follows_writing_mode() {
    let furniture = || ClassicalFurniture {
        colophon: Some(ColophonSpec {
            corner: None,
            rect: None,
            text: Some("牌記".to_string()),
            size: Some(9.0),
        }),
        ..ClassicalFurniture::default()
    };
    let body = body_rect();

    // Horizontal layout: default corner is bottom-right.
    let horizontal = PageMaster {
        furniture: Some(furniture()),
        ..base_master()
    };
    let document = layout_flowables(
        &horizontal,
        "body",
        &[text("A", WritingMode::LrTb)],
        document_info(),
        None,
    );
    let box_rect = *find_path(&document.pages[0], "pg1-furniture-colophon-box")
        .rect
        .as_ref()
        .expect("colophon box rect");
    assert_close(
        box_rect.x + box_rect.width,
        body.x + body.width,
        "horizontal colophon right",
    );
    assert_close(
        box_rect.y + box_rect.height,
        body.y + body.height,
        "horizontal colophon bottom",
    );

    // Vertical text infers tb_rl: default corner is bottom-left.
    let document = layout_flowables(
        &horizontal,
        "body",
        &[text("正文", WritingMode::TbRl)],
        document_info(),
        None,
    );
    let box_rect = *find_path(&document.pages[0], "pg1-furniture-colophon-box")
        .rect
        .as_ref()
        .expect("colophon box rect");
    assert_close(box_rect.x, body.x, "vertical colophon left");
    assert_close(
        box_rect.y + box_rect.height,
        body.y + body.height,
        "vertical colophon bottom",
    );
}

#[test]
fn furniture_ids_are_per_page_and_deterministic() {
    let flowables = vec![
        text("A", WritingMode::LrTb),
        Flowable::PageBreak(PageBreak::new()),
        text("B", WritingMode::LrTb),
    ];
    let document = layout_flowables(
        &classical_master(),
        "body",
        &flowables,
        document_info(),
        None,
    );
    assert_eq!(document.pages.len(), 2);
    for page in &document.pages {
        let number = page.number;
        for suffix in [
            "frame",
            "frame-inner",
            "leaf-center",
            "leaf-center-text",
            "rule-1",
            "rule-2",
            "rule-3",
            "fishtail-top",
            "fishtail-bottom",
            "running-head",
            "colophon-box",
            "colophon",
        ] {
            let id = format!("pg{number}-furniture-{suffix}");
            assert!(has_id(page, &id), "missing {id}");
        }
        // 9 paths + 3 text blocks + 1 content text block.
        assert_eq!(page_items(page).len(), 13);
    }
    let first = find_path(&document.pages[0], "pg1-furniture-frame");
    let second = find_path(&document.pages[1], "pg2-furniture-frame");
    assert_eq!(first.rect, second.rect);
    let json = serde_json::to_string(&document).expect("serializes");
    assert_eq!(
        json,
        serde_json::to_string(&document).expect("reserializes")
    );
}

#[test]
fn furniture_json_yaml_and_language_round_trip() {
    let mut masters = BTreeMap::new();
    masters.insert("classical".to_string(), classical_master());
    let spec = LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: masters,
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    };

    let json = serde_json::to_string(&spec).expect("spec serializes");
    assert!(json.contains("\"furniture\""));
    let parsed: LayoutSpec = serde_json::from_str(&json).expect("JSON round-trip");
    assert_eq!(parsed, spec);

    let yaml = arrolio::style::serialize_yaml(&spec).expect("YAML serializes");
    let value = arrolio::style::parse_yaml(&yaml).expect("YAML parses");
    let from_yaml: LayoutSpec = serde_json::from_value(value).expect("YAML round-trip");
    assert_eq!(from_yaml, spec);

    let text = print_layoutspec(&spec).expect("language prints");
    let from_language = parse_layoutspec(&text).expect("language parses");
    assert_eq!(from_language, spec);

    // Schema fixture deserializes with the full furniture vocabulary.
    let fixture = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/fixtures/layoutspec/valid-classical-furniture.json"),
    )
    .expect("fixture readable");
    let fixture_spec: LayoutSpec = serde_json::from_str(&fixture).expect("fixture deserializes");
    let master = &fixture_spec.page_masters["classical"];
    let furniture = master.furniture.as_ref().expect("fixture furniture");
    assert_eq!(furniture.writing_mode, Some(WritingMode::TbRl));
    assert_eq!(furniture.frame.as_ref().and_then(|f| f.double), Some(true));
    assert_eq!(
        furniture
            .colophon
            .as_ref()
            .and_then(|c| c.rect.as_ref())
            .map(|rect| rect.width),
        Some(120.0)
    );
}

#[test]
fn no_furniture_leaves_output_unchanged() {
    let plain = base_master();
    let document = layout_flowables(
        &plain,
        "body",
        &[text("A", WritingMode::LrTb)],
        document_info(),
        None,
    );
    assert!(page_items(&document.pages[0])
        .iter()
        .all(|item| !item.id().contains("furniture")));

    let serialized = serde_json::to_string(&plain).expect("master serializes");
    assert!(!serialized.contains("furniture"));

    let explicit_none = PageMaster {
        furniture: None,
        ..plain.clone()
    };
    let other = layout_flowables(
        &explicit_none,
        "body",
        &[text("A", WritingMode::LrTb)],
        document_info(),
        None,
    );
    assert_eq!(document, other);
}

#[test]
fn classical_furniture_renders_filled_fishtails_and_stroked_frame_in_pdf_and_svg() {
    let document: LayoutDocument = layout_flowables(
        &classical_master(),
        "body",
        &[text("正文", WritingMode::LrTb)],
        document_info(),
        None,
    );
    let presentations = lower_psm(&document);
    assert_eq!(presentations.len(), 1);
    let presentation = &presentations[0];
    let path_ops = presentation
        .ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                Op::Draw {
                    body: DrawBody::Path(_)
                }
            )
        })
        .count();
    assert_eq!(path_ops, 9);

    let bytes = render_pdf(presentation, A4_WIDTH, A4_HEIGHT).expect("renders PDF");
    assert!(bytes.starts_with(b"%PDF-"));
    let again = render_pdf(presentation, A4_WIDTH, A4_HEIGHT).expect("renders PDF again");
    assert_eq!(bytes, again, "PDF bytes are deterministic");

    let content = content_stream(&bytes);
    let lines: Vec<&str> = content.lines().map(str::trim).collect();
    let fills = lines.iter().filter(|line| **line == "f").count();
    let strokes = lines.iter().filter(|line| **line == "S").count();
    assert_eq!(fills, 2, "two filled fish tails:\n{content}");
    assert_eq!(
        strokes, 7,
        "two frame borders, one leaf center, three rules, one colophon box:\n{content}"
    );

    let svg = render_svg(presentation, A4_WIDTH, A4_HEIGHT);
    assert_eq!(
        svg,
        render_svg(presentation, A4_WIDTH, A4_HEIGHT),
        "SVG output is deterministic"
    );
    assert!(
        svg.contains("stroke-width=\"1.25\""),
        "frame stroke width present:\n{svg}"
    );
    assert!(
        svg.contains("fill=\"none\""),
        "stroke-only frame and rules are not filled:\n{svg}"
    );
    assert!(
        svg.contains("fill=\"#000000\""),
        "filled fish tails and colophon text are filled black:\n{svg}"
    );
}

fn content_stream(bytes: &[u8]) -> String {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let object = document.objects.get(&4).expect("content stream object");
    match &object.value {
        eikogram_pdf::Value::Stream { bytes, .. } => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("content object is not a stream: {other:?}"),
    }
}
