//! CSS multi-column body flow: `@page { column-count / column-gap /
//! column-width / column-rule-* }` divides the engine's body region into
//! columns. Flow fills column 1, then column 2, ...; the page breaks only
//! after the last column. Column rules are drawn in the gaps as PSM path
//! boxes.

use arrolio::common::{Alignment, Direction};
use arrolio::css::compile;
use arrolio::engine::{layout_flowables, Flowable};
use arrolio::flowables::{TextFlowable, TextStyle};
use arrolio::psm::{BoxItem, DocumentInfo, Page};
use arrolio::textlayout::ParagraphRun;

fn text_style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Left,
        ..TextStyle::default()
    }
}

fn paragraph(content: &str) -> Flowable {
    Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(content, 10.0)],
        text_style(),
    ))
}

fn paragraphs(count: usize) -> Vec<Flowable> {
    (1..=count)
        .map(|index| paragraph(&format!("Paragraph {index}")))
        .collect()
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn body_items(page: &Page) -> &[BoxItem] {
    page.regions
        .iter()
        .find(|region| region.name == "body")
        .map(|region| region.items.as_slice())
        .unwrap_or(&[])
}

/// Left edges (canonical `x`) of every body text block on `page`, in
/// emission order.
fn text_block_xs(page: &Page) -> Vec<f64> {
    body_items(page)
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block.rect.x),
            _ => None,
        })
        .collect()
}

fn approx(left: f64, right: f64) -> bool {
    (left - right).abs() < 0.01
}

const TWO_COLUMN_CSS: &str = r#"
@page {
    size: A4;
    margin: 20mm;
    column-count: 2;
    column-gap: 12pt;
}
"#;

#[test]
fn body_columns_geometry_divides_the_body_width_into_equal_columns() {
    let compiled = compile(TWO_COLUMN_CSS);
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let geometry = master.geometry("body");
    let columns = geometry
        .columns
        .as_ref()
        .expect("body master declares two columns");
    assert_eq!(columns.count, 2);
    assert!(approx(columns.gap, 12.0));
    let body = geometry.body().expect("body region");
    let expected = (body.width - 12.0) / 2.0;
    assert!(
        approx(columns.width, expected),
        "column width {} != ({})/2",
        columns.width,
        body.width - 12.0
    );
}

#[test]
fn two_column_body_fills_column_one_then_column_two_on_one_page() {
    let compiled = compile(TWO_COLUMN_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let body = *master.geometry("body").body().expect("body region");
    let gap = 12.0;
    let column_two_x = body.x + (body.width - gap) / 2.0 + gap;

    // 80 one-line paragraphs fill column 1 (~60 lines) and spill into
    // column 2 on the same page without opening a second page.
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(80),
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert_eq!(document.pages.len(), 1, "two columns fit on one page");
    let xs = text_block_xs(&document.pages[0]);
    assert_eq!(xs.len(), 80);
    let first_column = xs.iter().filter(|x| approx(**x, body.x)).count();
    let second_column = xs.iter().filter(|x| approx(**x, column_two_x)).count();
    assert_eq!(
        first_column + second_column,
        xs.len(),
        "every block sits at a column edge: {xs:?}"
    );
    assert!(first_column > 0 && second_column > 0, "both columns used");
    // Column 1 fills before column 2 starts: emission order is column
    // order.
    let first_second_column = xs
        .iter()
        .position(|x| approx(*x, column_two_x))
        .expect("column two blocks");
    assert!(xs[..first_second_column].iter().all(|x| approx(*x, body.x)));
}

#[test]
fn two_column_body_breaks_the_page_only_after_the_last_column() {
    let compiled = compile(TWO_COLUMN_CSS);
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let body = *master.geometry("body").body().expect("body region");
    let gap = 12.0;
    let column_two_x = body.x + (body.width - gap) / 2.0 + gap;

    // ~150 lines overflow both columns of page 1 and continue on page 2 in
    // column 1.
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(150),
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert!(document.pages.len() >= 2, "content must spill to page 2");
    let page_one = &document.pages[0];
    let xs = text_block_xs(page_one);
    assert!(xs.iter().any(|x| approx(*x, body.x)));
    assert!(xs.iter().any(|x| approx(*x, column_two_x)));
    let page_two = &document.pages[1];
    let page_two_xs = text_block_xs(page_two);
    assert!(
        approx(page_two_xs[0], body.x),
        "page 2 restarts in column 1, got {}",
        page_two_xs[0]
    );
    // Every paragraph is emitted exactly once across the pages.
    let total: usize = document
        .pages
        .iter()
        .map(|page| text_block_xs(page).len())
        .sum();
    assert_eq!(total, 150);
}

#[test]
fn column_rule_longhands_draw_path_boxes_in_the_gap() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            column-count: 2;
            column-gap: 12pt;
            column-rule-width: 1pt;
            column-rule-color: #cc0000;
            column-rule-style: solid;
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let body = *master.geometry("body").body().expect("body region");
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(10),
        document_info(),
        Some(&compiled.layout_spec),
    );
    let page = &document.pages[0];
    let rules: Vec<_> = body_items(page)
        .iter()
        .filter_map(|item| match item {
            BoxItem::Path(path) if path.id.contains("column-rule") => Some(path),
            _ => None,
        })
        .collect();
    assert_eq!(rules.len(), 1, "two columns yield one rule");
    let rule = rules[0];
    let gap_center = body.x + (body.width - 12.0) / 2.0 + 6.0;
    assert!(
        approx(rule.rect.expect("rule rect").x, gap_center),
        "rule sits centred in the gap"
    );
    let style = rule.style.as_ref().expect("rule style");
    assert_eq!(
        style.extra.get("stroke_color").and_then(|v| v.as_str()),
        Some("#cc0000")
    );
    assert_eq!(
        style.extra.get("stroke_width").and_then(|v| v.as_f64()),
        Some(1.0)
    );
    assert!(document
        .diagnostics
        .iter()
        .all(|d| d.code != "ARO-ENGINE-005"));
}

#[test]
fn column_rule_shorthand_compiles_and_draws_the_rule() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            column-count: 2;
            column-gap: 12pt;
            column-rule: 2pt solid #224466;
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(5),
        document_info(),
        Some(&compiled.layout_spec),
    );
    let rule = body_items(&document.pages[0])
        .iter()
        .find_map(|item| match item {
            BoxItem::Path(path) if path.id.contains("column-rule") => Some(path),
            _ => None,
        })
        .expect("column rule path");
    let style = rule.style.as_ref().expect("rule style");
    assert_eq!(
        style.extra.get("stroke_color").and_then(|v| v.as_str()),
        Some("#224466")
    );
    assert_eq!(
        style.extra.get("stroke_width").and_then(|v| v.as_f64()),
        Some(2.0)
    );
}

#[test]
fn unsupported_column_rule_style_draws_solid_and_records_a_diagnostic() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            column-count: 2;
            column-gap: 12pt;
            column-rule-width: 1pt;
            column-rule-style: dashed;
        }
        "#,
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(5),
        document_info(),
        Some(&compiled.layout_spec),
    );
    let diagnostic = document
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-ENGINE-005")
        .expect("unsupported column-rule-style diagnostic");
    assert!(diagnostic.message.contains("dashed"));
    let rules = body_items(&document.pages[0])
        .iter()
        .filter(|item| matches!(item, BoxItem::Path(path) if path.id.contains("column-rule")))
        .count();
    assert_eq!(rules, 1, "the rule still draws as a solid stroke");
}

#[test]
fn column_rule_none_draws_no_rule() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            column-count: 2;
            column-gap: 12pt;
            column-rule-style: none;
        }
        "#,
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(5),
        document_info(),
        Some(&compiled.layout_spec),
    );
    let rules = body_items(&document.pages[0])
        .iter()
        .filter(|item| matches!(item, BoxItem::Path(path) if path.id.contains("column-rule")))
        .count();
    assert_eq!(rules, 0);
}

#[test]
fn per_page_master_can_override_the_body_column_count() {
    let compiled = compile(
        r#"
        @page {
            size: A4;
            margin: 20mm;
            column-count: 2;
            column-gap: 12pt;
        }
        @page :first {
            column-count: 1;
        }
        "#,
    );
    assert!(
        compiled.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let master = compiled
        .layout_spec
        .page_masters
        .get("body")
        .expect("body master");
    let body = *master.geometry("body").body().expect("body region");
    // Page 1 is single-column (~60 lines); the rest fills two columns.
    let document = layout_flowables(
        master,
        "body",
        &paragraphs(140),
        document_info(),
        Some(&compiled.layout_spec),
    );
    assert!(document.pages.len() >= 2);
    let page_one_xs = text_block_xs(&document.pages[0]);
    assert!(
        page_one_xs.iter().all(|x| approx(*x, body.x)),
        "page 1 uses the single-column :first master"
    );
    let page_two_xs = text_block_xs(&document.pages[1]);
    assert!(
        page_two_xs.iter().any(|x| approx(*x, body.x))
            && page_two_xs.iter().any(|x| !approx(*x, body.x)),
        "page 2 uses the two-column base master"
    );
}
