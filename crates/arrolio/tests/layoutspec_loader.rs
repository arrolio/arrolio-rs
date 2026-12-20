use std::path::PathBuf;

use arrolio::common::{Alignment, WritingMode};
use arrolio::layout_spec::{
    parse_length, LayoutSpec, Loader, Margins, PageTemplate, PageTemplateSelector, RegionExtents,
    ScaleLength,
};
use arrolio::layoutspec::{ColophonCorner, FishTailPosition, LeafCenterSide};
use serde_json::json;

const MM: f64 = 2.83464567;

fn a4_template() -> PageTemplate {
    PageTemplate::new("body")
        .with_page_size(PageTemplate::A4)
        .with_margins(Margins {
            top: 75.0,
            right: 72.0,
            bottom: 75.0,
            left: 72.0,
        })
        .with_region_extents(RegionExtents {
            before: 51.0,
            after: 51.0,
            start: 0.0,
            end: 0.0,
        })
}

#[test]
fn body_region_spans_the_full_content_rectangle_regardless_of_extents() {
    let template = a4_template();
    let body = template.body_region();
    assert_eq!(body.name, "body");
    assert_eq!(body.x, 72.0);
    assert_eq!(body.y, 75.0);
    assert_eq!(body.width, PageTemplate::A4.0 - 144.0);
    assert_eq!(body.height, PageTemplate::A4.1 - 150.0);
    assert!(body.area() > 0.0);
    assert_eq!(template.width(), PageTemplate::A4.0);
    assert_eq!(template.height(), PageTemplate::A4.1);
}

#[test]
fn auxiliary_regions_sit_inside_the_margins() {
    let template = a4_template();
    let page_height = PageTemplate::A4.1;

    let before = template.region("before").expect("before region");
    assert_eq!(before.name, "before");
    assert_eq!(before.height, 51.0);
    assert_eq!(before.y, page_height - 75.0);
    assert!(before.y + before.height <= page_height);

    let after = template.region("after").expect("after region");
    assert_eq!(after.name, "after");
    assert_eq!(after.height, 51.0);
    assert!(after.y >= 0.0);
    assert!(after.y + after.height <= 75.0);

    assert!(template.region("missing").is_none());
}

#[test]
fn page_template_compares_by_name_size_margins_and_extents() {
    let template = a4_template();
    let same = a4_template();
    let other = PageTemplate::new("body")
        .with_page_size(PageTemplate::A4)
        .with_margins(Margins {
            top: 80.0,
            right: 72.0,
            bottom: 75.0,
            left: 72.0,
        })
        .with_region_extents(RegionExtents {
            before: 51.0,
            after: 51.0,
            start: 0.0,
            end: 0.0,
        });
    assert_eq!(template, same);
    assert_ne!(template, other);
}

#[test]
fn selector_single_template_mode_returns_default_for_all_pages() {
    let selector = PageTemplateSelector::new("body");
    assert_eq!(selector.name_for(1), "body");
    assert_eq!(selector.name_for(2), "body");
    assert_eq!(selector.name_for(99), "body");
    assert!(!selector.alternating());
}

#[test]
fn selector_odd_even_mode_alternates_templates() {
    let selector = PageTemplateSelector::new("body")
        .with_odd_template("odd_page")
        .with_even_template("even_page");
    assert_eq!(selector.name_for(1), "odd_page");
    assert_eq!(selector.name_for(3), "odd_page");
    assert_eq!(selector.name_for(5), "odd_page");
    assert_eq!(selector.name_for(2), "even_page");
    assert_eq!(selector.name_for(4), "even_page");
    assert_eq!(selector.name_for(6), "even_page");
    assert!(selector.alternating());
}

#[test]
fn selector_partial_odd_even_uses_default_for_missing_side() {
    let selector = PageTemplateSelector::new("body").with_odd_template("odd_page");
    assert_eq!(selector.name_for(1), "odd_page");
    assert_eq!(selector.name_for(2), "body");
    assert!(selector.alternating());
}

#[test]
fn selector_compares_by_value() {
    let a = PageTemplateSelector::new("body").with_odd_template("odd");
    let b = PageTemplateSelector::new("body").with_odd_template("odd");
    assert_eq!(a, b);
}

#[test]
fn scale_length_resolves_base_times_factor() {
    let scaled = ScaleLength::from_parts(12.0, 0.8);
    assert!((scaled.resolved() - 9.6).abs() < 0.001);
    assert_eq!(ScaleLength::new(10.0).resolved(), 10.0);

    let sl = ScaleLength::new(12.0);
    let half = sl.with_scale(0.5);
    assert_eq!(half.resolved(), 6.0);
    assert_eq!(half.base_value, 12.0);
    assert_eq!(sl.resolved(), 12.0);
    assert_eq!(
        ScaleLength::from_parts(10.0, 0.5),
        ScaleLength::from_parts(10.0, 0.5)
    );
}

#[test]
fn header_footer_and_cover_logo_configs_are_exposed_as_maps() {
    let yaml = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
header_footer:
  margin_top: 30
  margin_bottom: 30
  font_name: Garamond
  font_size: 10.0
  rule_width: 1.0
cover_logo:
  width_mm: 40
  aspect_ratio: 0.5
  margin_mm: 20
styles:
  body:
    font_name: Helvetica
flows:
  main:
    region: body
";
    let spec = Loader::load_yaml(yaml).expect("layout spec loads");
    assert_eq!(
        spec.header_footer_config.get("font_name"),
        Some(&json!("Garamond"))
    );
    assert_eq!(
        spec.header_footer_config.get("margin_top"),
        Some(&json!(30))
    );
    assert_eq!(
        spec.header_footer_config.get("rule_width"),
        Some(&json!(1.0))
    );
    assert_eq!(
        spec.header_footer_config.get("font_size"),
        Some(&json!(10.0))
    );
    assert_eq!(spec.cover_logo_config.get("width_mm"), Some(&json!(40)));
    assert_eq!(
        spec.cover_logo_config.get("aspect_ratio"),
        Some(&json!(0.5))
    );
    assert_eq!(spec.cover_logo_config.get("margin_mm"), Some(&json!(20)));
    assert!(spec.font_manifest_config.is_empty());

    let other = Loader::load_yaml(yaml).expect("layout spec loads");
    assert_eq!(spec.header_footer_config, other.header_footer_config);
    assert_eq!(spec.cover_logo_config, other.cover_logo_config);
}

#[test]
fn omitted_configs_default_to_empty_maps() {
    let spec = Loader::load_yaml(
        "\
default_page_template: body
page_templates:
  body:
    page_size: A4
styles:
  body:
    font_name: Helvetica
",
    )
    .expect("layout spec loads");
    assert!(spec.header_footer_config.is_empty());
    assert!(spec.cover_logo_config.is_empty());
    assert!(spec.font_manifest_config.is_empty());
    assert!(spec.annotation_lanes.is_empty());
    assert!(spec.layers.is_empty());
}

#[test]
fn loads_annotation_lanes_as_typed_values() {
    let yaml = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
styles:
  body:
    font_name: Times-Roman
annotation_lanes:
  pron:
    lane: over
    size_ratio: 0.5
    gap: 1mm
    orientation: upright
    collision: stack
    allow_break: false
  commentary:
    lane: annotation
    collision: shift
layers:
  - id: layer-guoju
    name: 郭璞注
    default: true
  - id: layer-wangbi
    name: 王弼注
    conditions: [commentary]
";
    let spec = Loader::load_yaml(yaml).expect("layout spec loads");
    let lane = spec.lane_for("pron").expect("pron lane");
    assert_eq!(lane.lane.as_deref(), Some("over"));
    assert_eq!(lane.size_ratio, Some(0.5));
    assert!((lane.gap.expect("gap parsed") - 2.8346).abs() < 0.01);
    assert_eq!(lane.orientation.as_deref(), Some("upright"));
    assert_eq!(lane.collision.as_deref(), Some("stack"));
    assert_eq!(lane.allow_break, Some(false));

    assert_eq!(
        spec.lane_for("commentary")
            .and_then(|lane| lane.lane.as_deref()),
        Some("annotation")
    );
    assert!(spec.lane_for("unknown").is_none());
    assert!(arrolio::layout_spec::LaneSpec::LANES.contains(&"inline_after"));
    assert!(arrolio::layout_spec::LaneSpec::LANES.contains(&"side-line"));

    assert_eq!(spec.layers.len(), 2);
    assert_eq!(spec.layers[0].id.as_deref(), Some("layer-guoju"));
    assert_eq!(spec.layers[1].id.as_deref(), Some("layer-wangbi"));
    assert_eq!(spec.layers[0].name.as_deref(), Some("郭璞注"));
    assert_eq!(spec.layers[0].default, Some(true));
    assert!(spec.layers[0].conditions.is_empty());
    assert_eq!(spec.layers[1].conditions, vec!["commentary".to_string()]);
}

#[test]
fn minimal_lane_spec_defaults_to_empty_collections() {
    let minimal = Loader::load_yaml(
        "\
default_page_template: body
page_templates:
  body: { page_size: A4 }
styles:
  body: { font_name: Times-Roman }
",
    )
    .expect("layout spec loads");
    assert!(minimal.annotation_lanes.is_empty());
    assert!(minimal.layers.is_empty());
}

#[test]
fn loads_sample_flavor_fixture_with_styles_and_parent_chains() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors/sample/layout_spec.yml");
    let spec = Loader::load(path.to_str().expect("utf-8 path")).expect("fixture loads");

    assert_eq!(spec.default_page_template, "body");
    let template = spec.page_template(None).expect("default template");
    assert_eq!(template.name, "body");
    assert_eq!(template.page_size, PageTemplate::A4);
    assert!((template.margins.top - 26.5 * MM).abs() < 0.01);
    assert!((template.margins.bottom - 26.5 * MM).abs() < 0.01);
    assert!((template.margins.left - 25.5 * MM).abs() < 0.01);
    assert!((template.margins.right - 25.5 * MM).abs() < 0.01);
    assert!((template.region_extents.before - 18.0 * MM).abs() < 0.01);
    assert!((template.region_extents.after - 18.0 * MM).abs() < 0.01);

    let body = spec.resolve_style("body");
    assert_eq!(body.font_name, "Helvetica");
    assert_eq!(body.font_size, 11.0);
    assert_eq!(body.line_spacing, 1.2);
    assert_eq!(body.align, "left");
    assert_eq!(body.margin_bottom, 8.0);

    let heading = spec.resolve_style("heading_1");
    assert_eq!(heading.font_name, "Helvetica-Bold");
    assert_eq!(heading.font_size, 14.0);
    assert!(heading.keep_together);
    assert_eq!(heading.align, "left");

    let table_header = spec.resolve_style("table_header_cell");
    assert_eq!(table_header.font_name, "Helvetica-Bold");
    assert_eq!(table_header.font_size, 10.0);
    assert_eq!(table_header.margin_top, 2.0);
    assert_eq!(table_header.margin_bottom, 2.0);

    let flow = spec.flow("main").expect("main flow");
    assert_eq!(flow.name, None);
    assert_eq!(flow.region.as_deref(), Some("body"));
    assert_eq!(flow.default_style_id.as_deref(), Some("body"));
    assert!(spec.flow("missing").is_none());

    assert_eq!(
        spec.header_footer_config.get("font_name"),
        Some(&json!("Helvetica"))
    );
    assert_eq!(spec.cover_logo_config.get("width_mm"), Some(&json!(35.0)));
}

#[test]
fn custom_page_sizes_margins_extents_and_character_grid_load() {
    let yaml = "\
default_page_template: body
page_templates:
  body:
    page_size: [500, 700]
    margins:
      top: 10mm
      right: 1cm
      bottom: 1in
      left: 8px
    region_extents:
      before: 5mm
      after: 2pt
    character_grid:
      char_pitch: 10mm
      line_pitch: 12pt
      chars_per_line: 30
      lines_per_page: 40
styles:
  body: {}
flows:
  main: body
";
    let spec = Loader::load_yaml(yaml).expect("layout spec loads");
    let template = spec.page_template(None).expect("default template");
    assert_eq!(template.page_size, (500.0, 700.0));
    assert_eq!(template.margins.top, 10.0 * MM);
    assert_eq!(template.margins.right, 28.3464567);
    assert_eq!(template.margins.bottom, 72.0);
    assert_eq!(template.margins.left, 6.0);
    assert_eq!(template.region_extents.before, 5.0 * MM);
    assert_eq!(template.region_extents.after, 2.0);
    let grid = template.character_grid.expect("character grid");
    assert_eq!(grid.char_pitch, 10.0 * MM);
    assert_eq!(grid.line_pitch, 12.0);
    assert_eq!(grid.chars_per_line, 30);
    assert_eq!(grid.lines_per_page, 40);

    let flow = spec.flow("main").expect("main flow");
    assert_eq!(flow.region.as_deref(), Some("body"));
    assert_eq!(flow.name, None);
}

#[test]
fn page_template_loads_columns_and_classical_furniture() {
    let yaml = "\
default_page_template: classical
page_templates:
  classical:
    page_size: A4
    columns:
      count: 12
    furniture:
      writing_mode: tb_rl
      frame:
        inset: 6
        stroke_width: 1.25
        double: true
        gap: 2
        color: \"#000000\"
      column_rules:
        enabled: true
        width: 0.75
      fish_tail:
        position: both
        size: 16
        filled: true
      leaf_center:
        width: 28
        side: start
        text: 卷一
        size: 9
      running_head:
        text: \"{title} {volume}\"
        volume: 上
        size: 10
        align: center
      colophon:
        corner: bottom_left
        text: 牌記
        size: 9
styles:
  body: {}
";
    let spec = Loader::load_yaml(yaml).expect("layout spec loads");
    let template = spec
        .page_template(Some("classical"))
        .expect("classical template");
    assert_eq!(
        template.columns.as_ref().map(|columns| columns.count),
        Some(12)
    );
    let furniture = template.furniture.as_ref().expect("classical furniture");
    assert_eq!(furniture.writing_mode, Some(WritingMode::TbRl));
    let frame = furniture.frame.as_ref().expect("frame");
    assert_eq!(frame.double, Some(true));
    assert_eq!(frame.stroke_width, Some(1.25));
    assert_eq!(frame.gap, Some(2.0));
    let rules = furniture.column_rules.as_ref().expect("column rules");
    assert_eq!(rules.enabled, Some(true));
    assert_eq!(rules.width, Some(0.75));
    let fish = furniture.fish_tail.as_ref().expect("fish tail");
    assert_eq!(fish.position, Some(FishTailPosition::Both));
    assert_eq!(fish.size, Some(16.0));
    assert_eq!(fish.filled, Some(true));
    let leaf = furniture.leaf_center.as_ref().expect("leaf center");
    assert_eq!(leaf.width, Some(28.0));
    assert_eq!(leaf.side, Some(LeafCenterSide::Start));
    assert_eq!(leaf.text.as_deref(), Some("卷一"));
    let head = furniture.running_head.as_ref().expect("running head");
    assert_eq!(head.text, "{title} {volume}");
    assert_eq!(head.volume.as_deref(), Some("上"));
    assert_eq!(head.align, Some(Alignment::Center));
    let colophon = furniture.colophon.as_ref().expect("colophon");
    assert_eq!(colophon.corner, Some(ColophonCorner::BottomLeft));
    assert_eq!(colophon.text.as_deref(), Some("牌記"));
}

#[test]
fn named_page_sizes_and_length_units_parse_like_ruby() {
    assert_eq!(parse_length(&json!(12)).expect("number"), 12.0);
    assert_eq!(parse_length(&json!(12.5)).expect("float"), 12.5);
    assert!((parse_length(&json!("10mm")).expect("mm") - 10.0 * MM).abs() < 1e-9);
    assert!((parse_length(&json!("1cm")).expect("cm") - 28.3464567).abs() < 1e-9);
    assert_eq!(parse_length(&json!("1in")).expect("in"), 72.0);
    assert_eq!(parse_length(&json!("2pt")).expect("pt"), 2.0);
    assert_eq!(parse_length(&json!("8px")).expect("px"), 6.0);
    assert_eq!(parse_length(&json!("12")).expect("bare"), 12.0);
    assert!(parse_length(&json!("abc")).is_err());

    let spec = Loader::load_yaml(
        "default_page_template: body\npage_templates:\n  body:\n    page_size: A5\n",
    )
    .expect("A5 spec loads");
    let width = spec.page_template(None).expect("template").width();
    let height = spec.page_template(None).expect("template").height();
    assert!((width - 148.0 * MM).abs() < 0.01);
    assert!((height - 210.0 * MM).abs() < 0.01);

    let fallback = Loader::load_yaml(
        "default_page_template: body\npage_templates:\n  body:\n    page_size: Wat\n",
    )
    .expect("unknown size falls back to letter");
    assert_eq!(
        fallback.page_template(None).expect("template").page_size,
        PageTemplate::LETTER
    );
}

#[test]
fn loader_validates_default_page_template() {
    let defaulted = Loader::load_yaml("page_templates:\n  body:\n    page_size: A4\n")
        .expect("first template becomes the default");
    assert_eq!(defaulted.default_page_template, "body");

    let missing_default = Loader::load_yaml(
        "default_page_template: missing\npage_templates:\n  body:\n    page_size: A4\n",
    );
    assert!(missing_default.is_err());

    let no_templates = Loader::load_yaml("styles:\n  body: {}\n");
    assert!(no_templates.is_err());

    let spec = defaulted;
    assert!(spec.page_template(Some("missing")).is_err());
    assert!(spec.page_template(None).is_ok());

    let empty: LayoutSpec = Loader::load_yaml(
        "default_page_template: body\npage_templates:\n  body: {}\nstyles:\n  body:\n    font_name: Helvetica\n",
    )
    .expect("minimal spec loads");
    assert_eq!(empty.resolve_style("body").font_name, "Helvetica");
    assert_eq!(empty.resolve_style("unknown").font_name, "Helvetica");
}
