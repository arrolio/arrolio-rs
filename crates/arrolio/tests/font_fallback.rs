//! Font fallback chain (design #16 / #28): glyph coverage queries,
//! per-character font resolution, style plumbing, and PSM/PPS/PDF run
//! splitting across the resolved fonts.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde_json::json;

use arrolio::common::{Direction, Length, WritingMode};
use arrolio::content_model::{Document, InlineRun, Metadata, Node, Paragraph, Section};
use arrolio::css;
use arrolio::engine::{layout_flowables, layout_text};
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::fontmetrics::{
    resolve_font_for_char, standard_metrics, GlyphMeasurer, Registry, TrueTypeMetrics,
};
use arrolio::generic_flow_builder::GenericFlowBuilder;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{lower_psm, Op};
use arrolio::psm::{BoxItem, DocumentInfo, Orientation, Run, TextBlock, TextDirection, TextRun};
use arrolio::render_pdf::{render_pdf_with_options_and_report, RenderOptions};
use arrolio::style::{Definition, Loader as StyleLoader};
use arrolio::textlayout::ParagraphRun;

mod common;

use common::font::{build_font, write_font, FontSpec, NUM_GLYPHS};

const FONT_A: &str = "FallbackLatin";
const FONT_B: &str = "FallbackHan";
const HAN: char = '\u{6F22}';
const ZI: char = '\u{5B57}';
const LATIN_CMAP: [(u32, u16); 1] = [(0x5B57, 8)];
const HAN_CMAP: [(u32, u16); 1] = [(0x6F22, 7)];
/// Font A `A` advance in font units.
const ADV_A: f64 = 600.0;
/// Font A extra glyph 8 (`字`) advance in font units.
const ADV_ZI: f64 = 675.0;
/// Font B extra glyph 7 (`漢`) advance in font units.
const ADV_HAN: f64 = 650.0;

fn font_a_spec() -> FontSpec<'static> {
    FontSpec {
        extra_glyphs: 2,
        number_of_h_metrics: (NUM_GLYPHS + 2) as u16,
        extra_cmap: &LATIN_CMAP,
        ..FontSpec::default()
    }
}

fn font_b_spec() -> FontSpec<'static> {
    FontSpec {
        extra_glyphs: 1,
        number_of_h_metrics: (NUM_GLYPHS + 1) as u16,
        extra_cmap: &HAN_CMAP,
        ..FontSpec::default()
    }
}

fn pt(units: f64, font_size: f64) -> f64 {
    units * font_size / 1000.0
}

/// Serialises tests that read or mutate the process-global metrics
/// registry so they never observe another test's temporary registrations.
static REGISTRY_LOCK: Mutex<()> = Mutex::new(());

struct FontFixtures {
    _guard: MutexGuard<'static, ()>,
    dir: PathBuf,
    path_a: PathBuf,
    path_b: PathBuf,
}

impl Drop for FontFixtures {
    fn drop(&mut self) {
        Registry::reset();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn setup_fonts(name: &str) -> FontFixtures {
    let guard = REGISTRY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Registry::reset();
    let dir = std::env::temp_dir().join(format!(
        "arrolio-font-fallback-{}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create fixture dir");
    let path_a = dir.join("FallbackLatin.ttf");
    let path_b = dir.join("FallbackHan.ttf");
    write_font(&path_a, &build_font(&font_a_spec()));
    write_font(&path_b, &build_font(&font_b_spec()));
    let path_a_string = path_a.to_string_lossy().into_owned();
    let path_b_string = path_b.to_string_lossy().into_owned();
    Registry::register_ttf(FONT_A, &path_a_string);
    Registry::register_ttf(FONT_B, &path_b_string);
    FontFixtures {
        _guard: guard,
        dir,
        path_a,
        path_b,
    }
}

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

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Font fallback".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

fn fallback_style(writing_mode: WritingMode) -> TextStyle {
    TextStyle {
        font_name: FONT_A.to_string(),
        font_fallbacks: vec![FONT_B.to_string()],
        font_size: 10.0,
        writing_mode,
        ..TextStyle::default()
    }
}

fn body_block(document: &arrolio::psm::LayoutDocument) -> &TextBlock {
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let item = region.items.first().expect("body item");
    match item {
        BoxItem::TextBlock(block) => block,
        other => panic!("expected text block, got {other:?}"),
    }
}

fn text_runs(block: &TextBlock) -> Vec<&TextRun> {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .map(|item| match item {
            Run::TextRun(run) => run,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect()
}

#[test]
fn coverage_queries_and_fallback_resolution() {
    let _fixtures = setup_fonts("coverage");
    let metrics_a =
        TrueTypeMetrics::from_bytes(FONT_A, &build_font(&font_a_spec())).expect("font A parses");
    let metrics_b =
        TrueTypeMetrics::from_bytes(FONT_B, &build_font(&font_b_spec())).expect("font B parses");
    assert!(metrics_a.has_glyph('A'));
    assert!(metrics_a.has_glyph(ZI));
    assert!(!metrics_a.has_glyph(HAN));
    assert!(metrics_b.has_glyph(HAN));
    assert!(!metrics_b.has_glyph(ZI));

    let afm = standard_metrics("Times-Roman").expect("standard font");
    assert!(afm.has_glyph('A'));
    assert!(!afm.has_glyph(HAN));

    let resolved = Registry::get(FONT_A).expect("registered metrics");
    assert!(resolved.has_glyph('A'));
    assert!(!resolved.has_glyph(HAN));

    let fallbacks = vec![FONT_B.to_string()];
    assert_eq!(resolve_font_for_char(FONT_A, &fallbacks, 'A'), FONT_A);
    assert_eq!(resolve_font_for_char(FONT_A, &fallbacks, ZI), FONT_A);
    assert_eq!(resolve_font_for_char(FONT_A, &fallbacks, HAN), FONT_B);
    assert_eq!(resolve_font_for_char(FONT_A, &[], HAN), FONT_A);
    assert_eq!(
        resolve_font_for_char("Unknown-Font", &fallbacks, HAN),
        FONT_B
    );

    let plain = GlyphMeasurer::new(FONT_A);
    assert!(plain.has_glyph('A'));
    assert!(!plain.has_glyph(HAN));
    assert_eq!(plain.resolve_font_for_char(HAN), FONT_A);
    let chain = plain.with_fallbacks(&fallbacks);
    assert!(chain.has_glyph(HAN));
    assert_eq!(chain.resolve_font_for_char('A'), FONT_A);
    assert_eq!(chain.resolve_font_for_char(ZI), FONT_A);
    assert_eq!(chain.resolve_font_for_char(HAN), FONT_B);
    assert_eq!(chain.fallback_font_names(), fallbacks);
}

#[test]
fn fallback_measurer_measures_each_character_with_resolved_font() {
    let _fixtures = setup_fonts("measure");
    let plain = GlyphMeasurer::new(FONT_A);
    let fallbacks = vec![FONT_B.to_string()];
    let chain = GlyphMeasurer::new_with_fallbacks(FONT_A, &fallbacks);
    let a = pt(ADV_A, 10.0);
    let zi = pt(ADV_ZI, 10.0);
    let han = pt(ADV_HAN, 10.0);

    assert!((plain.width_of_string("A", 10.0) - a).abs() < 1e-9);
    assert!((plain.width_of_string("A漢", 10.0) - a).abs() < 1e-9);
    assert!((chain.width_of_string("A漢", 10.0) - (a + han)).abs() < 1e-9);
    assert!((chain.width_of_string("A字漢", 10.0) - (a + zi + han)).abs() < 1e-9);
    assert!((chain.width_of_run("A漢", 10.0, 0.0, 0.0) - (a + han)).abs() < 1e-9);
    assert!((chain.width_of_run("A漢", 10.0, 2.0, 0.0) - (a + han + 2.0)).abs() < 1e-9);
    assert!((chain.width_of_string_with_font("A漢", 10.0, Some(FONT_A)) - (a + han)).abs() < 1e-9);
    assert!((chain.width_of_string_with_font("A漢", 10.0, None) - (a + han)).abs() < 1e-9);
    assert!((chain.advance_width(HAN, 10.0) - han).abs() < 1e-9);
    assert!((chain.advance_width(ZI, 10.0) - zi).abs() < 1e-9);
    assert_eq!(plain.advance_width(HAN, 10.0), 0.0);
    assert!((chain.vertical_advance(HAN, 10.0) - 10.0).abs() < 1e-9);
    assert!((chain.vertical_advance(ZI, 10.0) - 10.0).abs() < 1e-9);
    assert_eq!(plain.vertical_advance(HAN, 10.0), 0.0);

    let style = fallback_style(WritingMode::LrTb);
    let style_measurer = style.measurer();
    assert!(style_measurer.has_glyph(HAN));
    assert!((style_measurer.width_of_string("A漢", 10.0) - (a + han)).abs() < 1e-9);
}

#[test]
fn style_definition_text_style_and_css_parse_font_fallbacks() {
    let registry = StyleLoader::load(
        "list:\n  font_name: FallbackLatin\n  font_fallbacks: [FallbackHan, FallbackExt]\ncomma:\n  font_name: FallbackLatin\n  font-fallbacks: \"FallbackHan, FallbackExt\"\nsingle:\n  font-fallbacks: FallbackHan\nempty:\n  font_fallbacks: \"\"\n",
    )
    .expect("YAML loads");
    let list = registry.resolve("list");
    let expected = vec!["FallbackHan".to_string(), "FallbackExt".to_string()];
    assert_eq!(list.font_fallbacks, expected);
    assert_eq!(registry.resolve("comma").font_fallbacks, expected);
    assert_eq!(
        registry.resolve("single").font_fallbacks,
        vec!["FallbackHan".to_string()]
    );
    assert!(registry.resolve("empty").font_fallbacks.is_empty());
    assert!(Definition::default().font_fallbacks.is_empty());
    assert_eq!(Definition::from_map(&list.to_map()), list);

    let style = TextStyle::from(&list);
    assert_eq!(style.font_fallbacks, expected);
    let run = style.run("A漢");
    assert_eq!(run.font_fallbacks, expected);
    assert!(ParagraphRun::plain("A", 10.0).font_fallbacks.is_empty());

    let compiled = css::compile(
        "body { font-family: \"FallbackLatin\", \"FallbackHan\", serif; }\np { font-family: \"FallbackHan\"; }",
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    let body = styles.get("body").expect("body style");
    assert_eq!(body.font.as_deref(), Some("FallbackLatin"));
    assert_eq!(
        body.font_fallbacks,
        Some(vec!["FallbackHan".to_string(), "serif".to_string()])
    );
    let paragraph = styles.get("p").expect("paragraph style");
    assert_eq!(paragraph.font.as_deref(), Some("FallbackHan"));
    assert_eq!(paragraph.font_fallbacks, None);
}

#[test]
fn generic_flow_builder_projects_font_fallbacks_to_styles_and_runs() {
    const LAYOUT: &str = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
    margins:
      top: 72
      bottom: 72
      left: 72
      right: 72
styles:
  body:
    font_name: FallbackLatin
    font_size: 11
    font_fallbacks: [FallbackHan]
  inline:
    parent: body
flows:
  main:
    region: body
    default_style_id: body
";
    let flow_rules_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("flavors")
        .join("sample")
        .join("flow_rules.yml");
    let flow_rules = fs::read_to_string(flow_rules_path).expect("flow rules readable");

    let paragraph = Paragraph::new(vec![InlineRun::new("A漢")]).with_style_id("body");
    let section = Section::new()
        .with_level(1)
        .with_children(vec![Node::Paragraph(paragraph)]);
    let mut metadata: Metadata = BTreeMap::new();
    metadata.insert("docidentifier".to_string(), json!("X"));
    let document = Document::new(metadata, vec![section]);

    let spec = arrolio::layout_spec::Loader::load_yaml(LAYOUT).expect("layout spec loads");
    let builder = GenericFlowBuilder::from_yaml(spec, &flow_rules, None).expect("builder builds");
    let flowables = builder.build(&document);
    let text = flowables
        .iter()
        .find_map(|flowable| match flowable {
            Flowable::Text(text)
                if text
                    .runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>()
                    == "A漢" =>
            {
                Some(text)
            }
            _ => None,
        })
        .expect("paragraph flowable");
    assert_eq!(text.style.font_name, FONT_A);
    assert_eq!(text.style.font_fallbacks, vec![FONT_B.to_string()]);
    let run = text.runs.first().expect("run");
    assert_eq!(run.font.as_deref(), Some(FONT_A));
    assert_eq!(run.font_fallbacks, vec![FONT_B.to_string()]);
}

#[test]
fn engine_splits_paragraph_runs_by_resolved_fallback_font() {
    let _fixtures = setup_fonts("engine-horizontal");
    let style = fallback_style(WritingMode::LrTb);
    let flowable = TextFlowable::new(vec![style.run("A字漢")], style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let block = body_block(&document);
    let runs = text_runs(block);
    let texts: Vec<Option<&str>> = runs.iter().map(|run| run.text.as_deref()).collect();
    assert_eq!(texts, vec![Some("A字"), Some("漢")]);
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[1].font, FONT_B);
    let advances_a = runs[0].advances.as_ref().expect("advances");
    let advances_han = runs[1].advances.as_ref().expect("advances");
    assert_eq!(advances_a.len(), 2);
    assert_eq!(advances_han.len(), 1);
    let a = pt(ADV_A, 10.0);
    let zi = pt(ADV_ZI, 10.0);
    let han = pt(ADV_HAN, 10.0);
    assert!((advances_a[0] - a).abs() < 1e-9);
    assert!((advances_a[1] - zi).abs() < 1e-9);
    assert!((advances_han[0] - han).abs() < 1e-9);
    assert!((block.lines[0].size.width - (a + zi + han)).abs() < 1e-6);

    // Without fallbacks the run stays whole and the missing ideograph
    // advances zero in the primary font.
    let plain_style = TextStyle {
        font_name: FONT_A.to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("A漢", 10.0)], plain_style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[0].text.as_deref(), Some("A漢"));
    let advances = runs[0].advances.as_ref().expect("advances");
    assert!((advances[0] - a).abs() < 1e-9);
    assert_eq!(advances[1], 0.0);

    // Fallbacks set but every character covered by the primary font does
    // not split the run.
    let mut covered = fallback_style(WritingMode::LrTb);
    covered.font_fallbacks = vec![FONT_B.to_string()];
    let flowable = TextFlowable::new(vec![covered.run("A字")], covered);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[0].text.as_deref(), Some("A字"));
}

#[test]
fn vertical_engine_splits_upright_runs_by_resolved_fallback_font() {
    let _fixtures = setup_fonts("engine-vertical");
    let style = fallback_style(WritingMode::TbRl);
    let flowable = Flowable::Text(TextFlowable::new(vec![style.run("字漢")], style.clone()));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    assert!(
        document.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        document.diagnostics
    );
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].text.as_deref(), Some("字"));
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[1].text.as_deref(), Some("漢"));
    assert_eq!(runs[1].font, FONT_B);
    for run in &runs {
        assert_eq!(run.orientation, Orientation::Upright);
        assert_eq!(run.direction, TextDirection::Ttb);
        let advances = run.advances.as_ref().expect("advances");
        assert_eq!(advances.len(), 1);
        assert!((advances[0] - 10.0).abs() < 1e-9, "{advances:?}");
    }

    // Mixed orientation: the rotated Latin glyph resolves to the primary
    // font and the upright ideograph to the fallback.
    let flowable = Flowable::Text(TextFlowable::new(vec![style.run("A漢")], style));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0].text.as_deref(), Some("A"));
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[0].orientation, Orientation::Rotated);
    assert_eq!(runs[1].text.as_deref(), Some("漢"));
    assert_eq!(runs[1].font, FONT_B);
    assert_eq!(runs[1].orientation, Orientation::Upright);
    let a_advance = runs[0].advances.as_ref().expect("advances")[0];
    assert!((a_advance - pt(ADV_A, 10.0)).abs() < 1e-9);
    let han_advance = runs[1].advances.as_ref().expect("advances")[0];
    assert!((han_advance - 10.0).abs() < 1e-9);

    // Without fallbacks the upright run stays whole and the missing
    // ideograph measures zero vertically in the primary font.
    let plain_style = TextStyle {
        font_name: FONT_A.to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::TbRl,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("字漢", 10.0)],
        plain_style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].font, FONT_A);
    assert_eq!(runs[0].text.as_deref(), Some("字漢"));
    let advances = runs[0].advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 2);
    assert!((advances[0] - 10.0).abs() < 1e-9);
    assert_eq!(advances[1], 0.0);
}

#[test]
fn pdf_embeds_fallback_font_per_run_without_missing_glyph_diagnostic() {
    let fixtures = setup_fonts("pdf");
    let style = fallback_style(WritingMode::LrTb);
    let flowable = TextFlowable::new(vec![style.run("A字漢")], style);
    let psm = layout_text(&master(), "body", &[flowable], document_info());
    assert!(
        psm.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        psm.diagnostics
    );
    let pages = lower_psm(&psm);
    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    let fonts = page.resources.fonts.as_ref().expect("font resources");
    let mut font_names: Vec<&str> = fonts.values().map(|font| font.name.as_str()).collect();
    font_names.sort_unstable();
    let mut expected_names = vec![FONT_A, FONT_B];
    expected_names.sort_unstable();
    assert_eq!(font_names, expected_names);
    let glyph_runs: Vec<&arrolio::pps::GlyphRun> = page
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::GlyphText { run } => Some(run),
            _ => None,
        })
        .collect();
    assert_eq!(glyph_runs.len(), 2, "{glyph_runs:?}");
    let combined: String = glyph_runs
        .iter()
        .filter_map(|run| run.text.as_deref())
        .collect();
    assert_eq!(combined, "A字漢");
    let name_of = |key: &str| {
        fonts
            .get(key)
            .map(|font| font.name.clone())
            .unwrap_or_else(|| key.to_string())
    };
    assert_eq!(name_of(&glyph_runs[0].font), FONT_A);
    assert_eq!(name_of(&glyph_runs[1].font), FONT_B);

    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        FONT_A.to_string(),
        fixtures.path_a.to_string_lossy().into_owned(),
    );
    font_paths.insert(
        FONT_B.to_string(),
        fixtures.path_b.to_string_lossy().into_owned(),
    );
    let options = RenderOptions {
        font_paths,
        ..RenderOptions::default()
    };
    let media = psm.pages[0].media_box;
    let report = render_pdf_with_options_and_report(page, media.width, media.height, &options)
        .expect("renders PDF");
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "ARO-RENDERER-001"),
        "fallback-covered glyphs must not report missing glyphs: {:?}",
        report.diagnostics
    );
    assert!(
        report.diagnostics.is_empty(),
        "unexpected renderer diagnostics: {:?}",
        report.diagnostics
    );
    let text = String::from_utf8_lossy(&report.bytes);
    assert!(text.contains("/BaseFont /FallbackLatin"), "{text}");
    assert!(text.contains("/BaseFont /FallbackHan"), "{text}");
    let parsed = eikogram_pdf::parse(&report.bytes).expect("rendered PDF parses");
    let type0 = eikogram_pdf::model::Value::name(b"Type0".to_vec());
    let embedded = parsed
        .objects
        .values()
        .filter(|object| object.value.get(b"Subtype") == Some(&type0))
        .count();
    assert_eq!(embedded, 2);
}
