//! Performance budget gate: a ~100-page document lays out, lowers to PPS
//! and renders to PDF deterministically within the CI budget.

use std::collections::BTreeMap;
use std::time::Instant;

use arrolio::common::{Alignment, Direction, Length, WritingMode};
use arrolio::engine::layout_flowables;
use arrolio::flowables::{Flowable, LineBreak, PageBreak, TextFlowable, TextStyle};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::lower_psm;
use arrolio::psm::DocumentInfo;
use arrolio::render_pdf::{render_document_with_options, PdfPage, RenderOptions};
use arrolio::textlayout::ParagraphRun;

const PAGES: usize = 100;
const PARAGRAPHS_PER_PAGE: usize = 6;
const BUDGET_SECS: f64 = 120.0;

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

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        line_spacing: 1.2,
        align: Alignment::Justify,
        line_break: LineBreak::Greedy,
        writing_mode: WritingMode::LrTb,
        widows: 1,
        ..TextStyle::default()
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Performance budget".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn flowables() -> Vec<Flowable> {
    let text_style = style();
    let mut flowables = Vec::new();
    for page in 0..PAGES {
        if page > 0 {
            flowables.push(Flowable::PageBreak(PageBreak::new()));
        }
        for paragraph in 0..PARAGRAPHS_PER_PAGE {
            let body = "The paged media engine lays out long documents deterministically with bounded work per page."
                .repeat(3);
            let text = format!("Page {page} paragraph {paragraph}. {body}");
            flowables.push(Flowable::Text(TextFlowable::new(
                vec![ParagraphRun::plain(&text, 10.0)],
                text_style.clone(),
            )));
        }
    }
    flowables
}

#[test]
fn hundred_page_document_meets_layout_and_render_budget() {
    let started = Instant::now();
    let document = layout_flowables(&master(), "body", &flowables(), document_info(), None);
    assert_eq!(document.pages.len(), PAGES);
    let pps = lower_psm(&document);
    let pages: Vec<PdfPage<'_>> = pps
        .iter()
        .zip(document.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let first = render_document_with_options(&pages, None, &[], &RenderOptions::default())
        .expect("the 100-page document renders");
    let second = render_document_with_options(&pages, None, &[], &RenderOptions::default())
        .expect("the 100-page document renders deterministically");
    assert_eq!(first, second, "PDF bytes are deterministic");
    assert!(first.starts_with(b"%PDF-"));
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "performance budget: {PAGES} pages laid out, lowered and rendered twice in {elapsed:.2}s (budget {BUDGET_SECS:.0}s)"
    );
    assert!(
        elapsed <= BUDGET_SECS,
        "{PAGES}-page layout+render took {elapsed:.2}s, above the {BUDGET_SECS:.0}s budget"
    );
}
