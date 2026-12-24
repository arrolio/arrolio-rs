#[path = "common/schema.rs"]
mod schema;

use std::fs;
use std::path::PathBuf;

use arrolio::common::ImageRef;
use arrolio::content::{
    Article, Block, Construct, Content, Figure, FigureContent, Inline, Issue, Link, List,
    ListItem as ContentListItem, NoteRef, Para, Publication, Span, Table, TableCell, TableRow,
    TextInline,
};
use arrolio::facade;
use arrolio::flowables::Flowable;
use arrolio::layoutspec::LayoutSpec;
use arrolio::psm::{BoxItem, LayoutDocument, Page, Run, TextBlock};
use arrolio::publication::validate_publication;
use arrolio::publication_flow::{
    issue_flowables, layout_issue, layout_issue_with_context, render_issue_pdf, IssueFlowPlan,
};
use arrolio::publication_layout::PublicationLayout;
use arrolio::ModelError;
use eikogram_pdf::model::{Document as PdfDocument, Value as PdfValue};
use serde_json::json;

fn fixture_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/publication/bulletin-2024-01.json");
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("{} readable: {err}", path.display()))
}

fn fixture_content() -> Content {
    serde_json::from_str(&fixture_text()).expect("bulletin 2024/01 fixture deserializes")
}

fn publication_and_issue(content: &Content) -> (&Publication, &Issue) {
    let publication = content.publication.as_ref().expect("publication present");
    let issue = &publication.volumes.as_ref().expect("volumes present")[0]
        .issues
        .as_ref()
        .expect("issues present")[0];
    (publication, issue)
}

fn spec_json() -> serde_json::Value {
    json!({
        "schema": "arrolio.layoutspec",
        "schema_version": "0.1.0",
        "page_masters": {
            "publication": {
                "size": "A4",
                "margins": { "top": 56, "bottom": 60, "left": 56, "right": 56 },
                "regions": { "body": { "name": "body" } }
            }
        },
        "styles": {
            "body": { "font": "Times-Roman", "size": 10.5, "align": "justify" },
            "article_title": { "font": "Times-Bold", "size": 20 }
        },
        "publication": {
            "title": "OIML Bulletin",
            "issn": "0473-2812",
            "languages": ["en", "fr"],
            "templates": {
                "default": { "columns": 2, "column_rule": true, "drop_cap": true },
                "article": {
                    "columns": 2,
                    "column_rule": true,
                    "drop_cap": true,
                    "spans": ["title", "subtitle", "abstract", "keywords", "figure", "table", "pull-quote"]
                },
                "column": { "columns": 2, "column_rule": true, "drop_cap": true },
                "interview": { "columns": 1, "drop_cap": false },
                "news": { "columns": 1, "drop_cap": false },
                "report": { "columns": 1, "drop_cap": false },
                "errata": { "columns": 1, "drop_cap": false },
                "booknotice": { "columns": 1, "drop_cap": false },
                "cover": { "layout": "cover" },
                "masthead": { "layout": "masthead" },
                "toc": { "layout": "toc", "leaders": true },
                "section-divider": { "layout": "section-divider" }
            },
            "toc": { "depth": 2, "leaders": true, "title": "Contents" }
        }
    })
}

fn bulletin_spec() -> LayoutSpec {
    serde_json::from_value(spec_json()).expect("layout spec deserializes")
}

fn bulletin_layout(spec: &LayoutSpec) -> PublicationLayout {
    PublicationLayout::from_layoutspec(spec)
}

fn run_text(run: &Run) -> Option<&str> {
    match run {
        Run::TextRun(run) => run.text.as_deref(),
        _ => None,
    }
}

fn block_text(block: &TextBlock) -> String {
    let lines: Vec<String> = block
        .lines
        .iter()
        .map(|line| {
            line.items
                .iter()
                .filter_map(run_text)
                .collect::<Vec<_>>()
                .join("")
        })
        .collect();
    lines.join(" ")
}

fn body_blocks(page: &Page) -> Vec<&TextBlock> {
    page.regions
        .iter()
        .filter(|region| region.name == "body")
        .flat_map(|region| region.items.iter())
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block),
            _ => None,
        })
        .collect()
}

fn normalize_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn body_text(page: &Page) -> String {
    body_blocks(page)
        .into_iter()
        .map(|block| normalize_ws(&block_text(block)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_block<'a>(page: &'a Page, needle: &str) -> &'a TextBlock {
    body_blocks(page)
        .into_iter()
        .find(|block| normalize_ws(&block_text(block)).contains(needle))
        .unwrap_or_else(|| {
            panic!(
                "no text block containing {needle:?} on page {}",
                page.number
            )
        })
}

fn anchor_page(document: &LayoutDocument, node: &str) -> Option<u32> {
    document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node == node)
        .map(|anchor| anchor.page)
}

fn page_by_number(document: &LayoutDocument, number: u32) -> &Page {
    document
        .pages
        .iter()
        .find(|page| page.number == number)
        .unwrap_or_else(|| panic!("page {number} exists"))
}

fn body_rect(page: &Page) -> &arrolio::common::Rect {
    &page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region")
        .rect
}

fn two_column_count(plan: &IssueFlowPlan) -> usize {
    plan.flowables
        .iter()
        .filter(|flowable| matches!(flowable, Flowable::TwoColumnBlock(_)))
        .count()
}

fn toc_lines(plan: &IssueFlowPlan) -> Vec<(String, u32)> {
    plan.flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::TocLine(line) => Some((line.title.clone(), line.page_number)),
            _ => None,
        })
        .collect()
}

fn toc_page_number_blocks(page: &Page, title: &str, page_number: u32) -> bool {
    let blocks: Vec<(String, arrolio::common::Rect)> = body_blocks(page)
        .into_iter()
        .map(|block| (block_text(block), block.rect))
        .collect();
    let number = page_number.to_string();
    let title_rects: Vec<arrolio::common::Rect> = blocks
        .iter()
        .filter(|(text, _)| text == title)
        .map(|(_, rect)| *rect)
        .collect();
    title_rects.iter().any(|title_rect| {
        blocks.iter().any(|(text, rect)| {
            *text == number && (rect.y - title_rect.y).abs() < 1.0 && rect.x > title_rect.x + 1.0
        })
    })
}

fn article_mut<'a>(content: &'a mut Content, id: &str, lang: &str) -> &'a mut Article {
    let publication = content.publication.as_mut().expect("publication");
    for volume in publication.volumes.iter_mut().flatten() {
        for issue in volume.issues.iter_mut().flatten() {
            for section in issue.sections.iter_mut().flatten() {
                for article in section.articles.iter_mut().flatten() {
                    if article.id == id && article.lang.as_deref() == Some(lang) {
                        return article;
                    }
                }
            }
        }
    }
    panic!("article {id} ({lang}) exists");
}

fn issue_mut(content: &mut Content) -> &mut Issue {
    let publication = content.publication.as_mut().expect("publication");
    let volume = &mut publication.volumes.as_mut().expect("volumes")[0];
    &mut volume.issues.as_mut().expect("issues")[0]
}

fn resolve<'a>(document: &'a PdfDocument, value: &'a PdfValue) -> &'a PdfValue {
    match value {
        PdfValue::Reference { oid, gen } => {
            &document
                .object(*oid, *gen)
                .unwrap_or_else(|| panic!("reference {oid} {gen} resolves"))
                .value
        }
        other => other,
    }
}

fn string_bytes(value: &PdfValue) -> Vec<u8> {
    value
        .as_bytes()
        .unwrap_or_else(|| panic!("expected a string, got {value:?}"))
        .to_vec()
}

#[test]
fn bulletin_2024_01_fixture_validates() {
    let content = fixture_content();
    let (publication, _) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let diagnostics = validate_publication(publication, spec.publication.as_ref());
    assert!(
        diagnostics.is_empty(),
        "bulletin 2024/01 fixture must validate cleanly: {diagnostics:?}"
    );
    content
        .validate_envelope()
        .expect("content envelope validates");
    let content_value = serde_json::to_value(&content).expect("content serializes");
    schema::validate("content", &content_value)
        .expect("bulletin fixture validates against content schema");
    schema::validate("layoutspec", &spec_json())
        .expect("publication layout configuration validates against layoutspec schema");
}

#[test]
fn issue_flowables_builds_cover_masthead_toc_and_article_sequence() {
    let content = fixture_content();
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let plan = issue_flowables(publication, issue, &layout, &spec).expect("flow plan builds");

    for expected in [
        "cover-title",
        "masthead",
        "toc",
        "section-0",
        "section-1",
        "section-2",
        "art-digital-metrology-en",
        "art-digital-metrology-fr",
        "art-standards-practice-en",
        "art-interview-director-en",
        "art-news-meetings-en",
        "art-report-dcc-en",
        "art-errata-2024-en",
        "art-booknotice-new-en",
    ] {
        assert!(
            plan.heading_ids.iter().any(|id| id == expected),
            "missing heading anchor {expected} in {:?}",
            plan.heading_ids
        );
    }

    // Page sequences: cover, masthead, toc, 3 section dividers and 8 articles.
    let roles: Vec<String> = plan
        .flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::PageSequence(sequence) => Some(sequence.role.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(roles[0], "cover");
    assert_eq!(roles[1], "masthead");
    assert_eq!(roles[2], "toc");
    assert_eq!(
        roles
            .iter()
            .filter(|role| role.as_str() == "section-divider")
            .count(),
        3
    );
    assert_eq!(
        roles
            .iter()
            .filter(|role| matches!(
                role.as_str(),
                "article" | "column" | "interview" | "news" | "report" | "errata" | "booknotice"
            ))
            .count(),
        8
    );

    // TOC entries: grouped in configured order, skipping `errata` (toc: false).
    let titles: Vec<&str> = plan.toc.iter().map(|entry| entry.title.as_str()).collect();
    for expected in [
        "Digital transformation in legal metrology",
        "La transformation numerique de la metrologie legale",
        "Standards in practice",
        "The future of metrology",
        "News and events",
        "Committee report: digital calibration certificates",
        "New publications",
    ] {
        assert!(
            titles.contains(&expected),
            "missing TOC entry {expected}: {titles:?}"
        );
    }
    assert!(
        !titles.contains(&"Errata"),
        "errata must not be listed in the TOC"
    );
    assert_eq!(plan.toc.len(), 7);
    let groups: Vec<&str> = plan
        .toc
        .iter()
        .map(|entry| entry.section.as_str())
        .collect();
    assert_eq!(groups[0], "Articles");
    assert_eq!(
        groups.iter().filter(|group| **group == "Articles").count(),
        3
    );
    assert_eq!(
        groups
            .iter()
            .filter(|group| **group == "News and Events")
            .count(),
        2
    );
    assert_eq!(
        groups
            .iter()
            .filter(|group| **group == "Reports and Announcements")
            .count(),
        2
    );
    let articles = groups
        .iter()
        .position(|group| *group == "Articles")
        .expect("articles group");
    let news = groups
        .iter()
        .position(|group| *group == "News and Events")
        .expect("news group");
    let reports = groups
        .iter()
        .position(|group| *group == "Reports and Announcements")
        .expect("reports group");
    assert!(
        articles < news && news < reports,
        "TOC groups follow issue.toc.groups"
    );

    // Declared page range starts seed the first-pass TOC page numbers.
    let first = plan
        .toc
        .iter()
        .find(|entry| entry.anchor == "art-digital-metrology-en")
        .expect("EN article TOC entry");
    assert_eq!(first.page_number, 1);
    assert_eq!(first.kind, "article");
    let column = plan
        .toc
        .iter()
        .find(|entry| entry.anchor == "art-standards-practice-en")
        .expect("column TOC entry");
    assert_eq!(column.page_number, 8);
    assert_eq!(column.kind, "column");

    // Three two-column templates produce two-column body blocks.
    assert_eq!(two_column_count(&plan), 3);
    assert_eq!(toc_lines(&plan).len(), plan.toc.len());
}

#[test]
fn layout_issue_resolves_toc_pages_and_renders_issue_furniture() {
    let content = fixture_content();
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let document = &issue_layout.document;
    let context = &issue_layout.context;
    let plan = &issue_layout.plan;

    assert!(
        issue_layout.convergence.converged,
        "TOC resolution must converge"
    );
    assert!(
        issue_layout.convergence.passes >= 2,
        "TOC page numbers require at least two passes: {:?}",
        issue_layout.convergence
    );
    assert_eq!(
        document.document.title, "OIML Bulletin",
        "PSM document title"
    );
    assert_eq!(document.document.lang, "en", "PSM document language");
    assert!(
        document.diagnostics.is_empty(),
        "issue layout must not produce engine diagnostics: {:?}",
        document.diagnostics
    );

    // Cover page (page 1) and masthead page (page 2).
    let cover_page = page_by_number(document, 1);
    let cover_text = body_text(cover_page);
    for expected in [
        "OIML Bulletin",
        "Digital transformation in legal metrology",
        "Volume 64 · No. 1 · 2024-01",
        "Standards in practice",
        "Committee report: digital calibration certificates",
        "International Organization of Legal Metrology",
    ] {
        assert!(
            cover_text.contains(expected),
            "cover missing {expected:?}: {cover_text}"
        );
    }
    assert!(!cover_text.contains("Contents"), "cover is its own page");

    let masthead_page = page_by_number(document, 2);
    let masthead_text = body_text(masthead_page);
    for expected in [
        "OIML Bulletin",
        "Volume 64 · No. 1 · 2024-01",
        "Pages 1-32",
        "ISSN 0473-2812",
        "en, fr",
        "International Organization of Legal Metrology",
        "Bureau International de Metrologie Legale",
        "Editorial Board",
    ] {
        assert!(
            masthead_text.contains(expected),
            "masthead missing {expected:?}: {masthead_text}"
        );
    }

    // TOC page: section groups, article titles and resolved page numbers.
    let toc_page_number = anchor_page(document, "toc").expect("toc heading anchor");
    assert_eq!(toc_page_number, 3, "TOC follows cover and masthead");
    let toc_page = page_by_number(document, toc_page_number);
    let toc_text = body_text(toc_page);
    assert!(toc_text.contains("Contents"));
    let articles_pos = toc_text.find("Articles").expect("articles group title");
    let news_pos = toc_text.find("News and Events").expect("news group title");
    let reports_pos = toc_text
        .find("Reports and Announcements")
        .expect("reports group title");
    assert!(articles_pos < news_pos && news_pos < reports_pos);
    assert!(
        !toc_text.contains("Errata"),
        "errata is excluded from the TOC"
    );

    let toc_flow_lines = toc_lines(plan);
    assert_eq!(toc_flow_lines.len(), plan.toc.len());
    for (entry, (title, page_number)) in plan.toc.iter().zip(toc_flow_lines.iter()) {
        assert_eq!(&entry.title, title);
        assert_eq!(entry.page_number, *page_number);
        let resolved = context
            .target_page(&entry.anchor)
            .unwrap_or_else(|| panic!("resolved page for anchor {}", entry.anchor));
        assert_eq!(
            entry.page_number, resolved,
            "TOC page number for {} must match the heading page",
            entry.anchor
        );
        assert_eq!(
            anchor_page(document, &entry.anchor),
            Some(resolved),
            "heading anchor {} must be on the resolved page",
            entry.anchor
        );
        let article_page = page_by_number(document, resolved);
        assert!(
            body_text(article_page).contains(&entry.title),
            "article heading {:?} must appear on page {resolved}: {}",
            entry.title,
            body_text(article_page)
        );
        assert!(
            toc_page_number_blocks(toc_page, &entry.title, resolved),
            "TOC line for {:?} must show page {resolved}",
            entry.title
        );
    }

    // Section divider pages carry the section titles and sit before their articles.
    for (index, title) in [
        (0usize, "Articles"),
        (1, "News and Events"),
        (2, "Reports and Announcements"),
    ] {
        let anchor = format!("section-{index}");
        let divider_page = anchor_page(document, &anchor)
            .unwrap_or_else(|| panic!("section divider {anchor} anchor present"));
        let divider_text = body_text(page_by_number(document, divider_page));
        assert!(
            divider_text.contains(title),
            "section divider {index} must contain {title:?}: {divider_text}"
        );
        assert!(
            !divider_text.contains("Digital transformation in legal metrology"),
            "section divider must not share its page with an article"
        );
    }

    // Articles appear on increasing page numbers across the issue.
    let article_anchors = [
        "art-digital-metrology-en",
        "art-digital-metrology-fr",
        "art-standards-practice-en",
        "art-interview-director-en",
        "art-news-meetings-en",
        "art-report-dcc-en",
        "art-errata-2024-en",
        "art-booknotice-new-en",
    ];
    let pages: Vec<u32> = article_anchors
        .iter()
        .map(|anchor| anchor_page(document, anchor).unwrap_or_else(|| panic!("anchor {anchor}")))
        .collect();
    assert!(
        pages.windows(2).all(|pair| pair[0] < pair[1]),
        "articles must start on increasing pages: {pages:?}"
    );
    let toc_pages: Vec<u32> = plan.toc.iter().map(|entry| entry.page_number).collect();
    assert!(
        toc_pages.windows(2).all(|pair| pair[0] < pair[1]),
        "TOC page numbers resolve across pages: {toc_pages:?}"
    );
}

#[test]
fn article_pages_show_article_open_two_columns_and_body_constructs() {
    let content = fixture_content();
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let document = &issue_layout.document;
    let plan = &issue_layout.plan;

    let en_page_number = anchor_page(document, "art-digital-metrology-en").expect("EN anchor");
    let en_page = page_by_number(document, en_page_number);
    let en_text = body_text(en_page);
    for expected in [
        "Legal metrology",
        "Digital transformation in legal metrology",
        "Software-controlled instruments and remote verification",
        "Jane Doe",
        "Paul Martin",
        "1 International Bureau of Legal Metrology",
        "2 Regional metrology laboratory",
        "ORCID 0000-0002-1825-0097",
        "ROR 02mhbdp94",
        "Legal metrology is undergoing a digital transformation driven by software-controlled measuring instruments and remote verification.",
        "Keywords: legal metrology, digital transformation, software-controlled instruments",
        "DOI: 10.5555/oiml.bulletin.2024.01.01",
        "Jane Doe, Paul Martin. Digital transformation in legal metrology. OIML Bulletin 64(1), 1-8, 2024-01.",
        "License: CC BY 4.0",
        "Digital transformation is reshaping legal metrology across every national service.",
        "Trustworthy measurement remains the foundation of fair trade and consumer protection.",
        "Software-controlled instruments require remote verification.",
        "OIML D 31 provides the general requirements for software-controlled measuring instruments.",
        "References",
        "[1] OIML D 31: General requirements for software controlled measuring instruments",
        "[2] OIML G 20: Guide for remote verification of measuring instruments",
    ] {
        assert!(en_text.contains(expected), "EN article page missing {expected:?}: {en_text}");
    }

    // Two-column body: the column-break places the third paragraph in the right column.
    let body = body_rect(en_page);
    let left_block = find_block(
        en_page,
        "Digital transformation is reshaping legal metrology",
    );
    let right_block = find_block(en_page, "Trustworthy measurement remains the foundation");
    assert!(
        (left_block.rect.x - body.x).abs() < 1.0,
        "left column starts at the body edge: {} vs {}",
        left_block.rect.x,
        body.x
    );
    let expected_right_x = body.x + body.width * 0.5;
    assert!(
        (right_block.rect.x - expected_right_x).abs() < 1.0,
        "right column starts at half the body width: {} vs {expected_right_x}",
        right_block.rect.x
    );
    assert!(right_block.rect.x > left_block.rect.x + body.width * 0.25);
    let pull_quote = find_block(
        en_page,
        "Software-controlled instruments require remote verification.",
    );
    assert!(
        pull_quote.rect.x >= expected_right_x - 1.0,
        "pull quote follows the column break into the right column"
    );
    let sidebar = find_block(en_page, "OIML D 31 provides the general requirements");
    assert!(
        sidebar.rect.x >= expected_right_x - 1.0,
        "sidebar note stays in the right column"
    );

    // Running head and folio furniture from the article page sequence.
    let header = en_page
        .regions
        .iter()
        .find(|region| region.name == "before")
        .expect("running-head region");
    let header_text: String = header
        .items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block_text(block)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        header_text.contains("Articles"),
        "running head carries the section title: {header_text:?}"
    );
    let footer = en_page
        .regions
        .iter()
        .find(|region| region.name == "after")
        .expect("folio region");
    let footer_text: String = footer
        .items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block_text(block)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        footer_text.contains(&en_page_number.to_string()),
        "folio shows the page number: {footer_text:?}"
    );

    // French member of the EN/FR pair renders on its own page with lang-carrying anchor.
    let fr_page_number = anchor_page(document, "art-digital-metrology-fr").expect("FR anchor");
    assert_ne!(fr_page_number, en_page_number);
    let fr_text = body_text(page_by_number(document, fr_page_number));
    for expected in [
        "La transformation numerique de la metrologie legale",
        "Jean Dupont",
        "Bureau international de metrologie legale",
        "Metrologie legale",
    ] {
        assert!(
            fr_text.contains(expected),
            "FR article page missing {expected:?}: {fr_text}"
        );
    }
    let fr_entry = plan
        .toc
        .iter()
        .find(|entry| entry.anchor == "art-digital-metrology-fr")
        .expect("FR TOC entry");
    assert_eq!(fr_entry.page_number, fr_page_number);

    // One-column article body spans the full body width.
    let interview_page_number =
        anchor_page(document, "art-interview-director-en").expect("interview anchor");
    let interview_page = page_by_number(document, interview_page_number);
    let interview_text = body_text(interview_page);
    for expected in [
        "The future of metrology",
        "A conversation with the BIML director",
        "About the BIML",
        "The International Bureau of Legal Metrology coordinates the OIML technical work.",
    ] {
        assert!(
            interview_text.contains(expected),
            "interview page missing {expected:?}: {interview_text}"
        );
    }
    let body_rect = body_rect(interview_page);
    let interview_block = find_block(
        interview_page,
        "International cooperation remains essential",
    );
    assert!(
        (interview_block.rect.x - body_rect.x).abs() < 1.0,
        "one-column body starts at the body edge"
    );
    assert!(
        interview_block.rect.width > body_rect.width * 0.9,
        "one-column body spans the full body width: {} vs {}",
        interview_block.rect.width,
        body_rect.width
    );

    // Column article (kind `column`): pull quote and sidebar are rendered too.
    let column_page_number =
        anchor_page(document, "art-standards-practice-en").expect("column anchor");
    let column_text = body_text(page_by_number(document, column_page_number));
    for expected in [
        "Standards in practice",
        "From recommendation to laboratory",
        "Standards only matter when they reach the laboratory bench.",
        "Calibration laboratories can request an OIML Certificate System evaluation for their instruments.",
        "Outlook",
    ] {
        assert!(
            column_text.contains(expected),
            "column article page missing {expected:?}: {column_text}"
        );
    }

    // Two-column body blocks carry both columns and the pull-quote/sidebar flowables.
    let blocks: Vec<&arrolio::flowables::TwoColumnBlock> = plan
        .flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::TwoColumnBlock(block) => Some(block),
            _ => None,
        })
        .collect();
    assert_eq!(blocks.len(), 3);
    assert!(blocks.iter().all(|block| !block.left_flowables.is_empty()));
    assert!(
        blocks.iter().any(|block| !block.right_flowables.is_empty()),
        "two-column articles place flowables in both columns"
    );
    let en_block = blocks
        .iter()
        .find(|block| {
            block.right_flowables.iter().any(|flowable| match flowable {
                Flowable::Text(text) => text
                    .runs
                    .iter()
                    .any(|run| run.text.contains("Software-controlled instruments require")),
                _ => false,
            })
        })
        .expect("EN article pull quote sits in the right column");
    assert!(
        en_block
            .left_flowables
            .iter()
            .any(|flowable| matches!(flowable, Flowable::Heading(_))),
        "article subsection heading starts the left column"
    );
    assert!(
        en_block
            .right_flowables
            .iter()
            .any(|flowable| matches!(flowable, Flowable::Note(_))),
        "sidebar note sits in the right column"
    );
}

#[test]
fn renders_issue_pdf_deterministically_with_metadata() {
    let content = fixture_content();
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let bytes = render_issue_pdf(publication, issue, &layout, &spec).expect("renders issue PDF");
    let again = render_issue_pdf(publication, issue, &layout, &spec).expect("renders again");
    assert_eq!(
        bytes, again,
        "PDF rendering must be deterministic for identical input"
    );
    assert!(!bytes.is_empty());
    assert!(bytes.starts_with(b"%PDF"), "PDF starts with %PDF header");
    assert!(bytes.len() > 10_000, "multi-page issue PDF is substantial");

    let pdf = eikogram_pdf::parse(&bytes).expect("rendered PDF parses");
    let page_count = pdf
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&PdfValue::name(b"Page")))
        .count();
    assert_eq!(
        page_count,
        issue_layout.document.pages.len(),
        "PDF page count matches PSM pages"
    );

    let trailer = pdf.trailer.as_ref().expect("trailer dictionary");
    let info = resolve(&pdf, trailer.get(b"Info").expect("trailer Info dictionary"));
    assert_eq!(
        string_bytes(info.get(b"Title").expect("Info Title")),
        b"OIML Bulletin".to_vec()
    );
    let catalog = resolve(&pdf, trailer.get(b"Root").expect("trailer Root"));
    assert_eq!(
        string_bytes(catalog.get(b"Lang").expect("catalog Lang")),
        b"en".to_vec()
    );

    // Facade wrappers derive the publication layout from spec.publication.
    let facade_document =
        facade::layout_publication(publication, issue, &spec).expect("facade publication layout");
    assert_eq!(
        facade_document.pages.len(),
        issue_layout.document.pages.len()
    );
    let facade_pdf =
        facade::render_publication_pdf(publication, issue, &spec).expect("facade publication PDF");
    assert_eq!(
        facade_pdf, bytes,
        "facade PDF matches the explicit-layout render"
    );
}

#[test]
fn invalid_publication_layout_configuration_returns_typed_error() {
    let content = fixture_content();
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);

    let empty_masters: LayoutSpec = serde_json::from_value(json!({
        "schema": "arrolio.layoutspec",
        "schema_version": "0.1.0",
        "page_masters": {}
    }))
    .expect("empty page-master spec deserializes");
    let error = layout_issue(publication, issue, &layout, &empty_masters)
        .expect_err("no page masters must fail");
    assert!(
        matches!(error, ModelError::Validation(_)),
        "typed validation error: {error:?}"
    );
    let error = issue_flowables(publication, issue, &layout, &empty_masters)
        .expect_err("issue_flowables also requires a page master");
    assert!(matches!(error, ModelError::Validation(_)));
    let error = render_issue_pdf(publication, issue, &layout, &empty_masters)
        .expect_err("render requires a page master");
    assert!(matches!(error, ModelError::Validation(_)));

    let mut empty_issue = issue.clone();
    empty_issue.sections = None;
    let error = layout_issue(publication, &empty_issue, &layout, &spec)
        .expect_err("issue with no sections must fail");
    assert!(matches!(error, ModelError::Validation(_)));
    let error = issue_flowables(publication, &empty_issue, &layout, &spec)
        .expect_err("issue with no sections must fail in flow building");
    assert!(matches!(error, ModelError::Validation(_)));
}

#[test]
fn toc_depth_three_lists_subsections_with_resolved_pages() {
    let mut content = fixture_content();
    issue_mut(&mut content).toc = Some(
        json!({
            "depth": 3,
            "leaders": true,
            "groups": ["Articles", "News and Events", "Reports"]
        })
        .as_object()
        .cloned()
        .expect("toc object"),
    );
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let document = &issue_layout.document;
    let context = &issue_layout.context;
    let plan = &issue_layout.plan;

    for expected in [
        "Introduction",
        "From recommendation to bench",
        "Outlook",
        "Global alignment",
        "Committee meetings",
        "Summary",
    ] {
        assert!(
            plan.toc
                .iter()
                .any(|entry| entry.level == 2 && entry.title == expected),
            "depth-3 TOC missing subsection {expected:?}: {:?}",
            plan.toc
        );
    }
    let toc_page_number = anchor_page(document, "toc").expect("toc anchor");
    let toc_page = page_by_number(document, toc_page_number);
    let lines = toc_lines(plan);
    assert_eq!(lines.len(), plan.toc.len());
    for entry in &plan.toc {
        let resolved = context
            .target_page(&entry.anchor)
            .unwrap_or_else(|| panic!("resolved page for {}", entry.anchor));
        assert_eq!(entry.page_number, resolved, "TOC page for {}", entry.anchor);
        assert_eq!(anchor_page(document, &entry.anchor), Some(resolved));
        assert!(
            toc_page_number_blocks(toc_page, &entry.title, resolved),
            "TOC line {:?} shows page {resolved}",
            entry.title
        );
    }
    // Subsection entries belong to the same page as their article's body section.
    let intro = plan
        .toc
        .iter()
        .find(|entry| entry.level == 2 && entry.anchor == "art-digital-en-sec-1")
        .expect("EN Introduction subsection entry");
    assert_eq!(
        intro.page_number,
        anchor_page(document, "art-digital-metrology-en").expect("EN article page")
    );
}

#[test]
fn note_ref_annotations_emit_footnote_markers_and_page_footnotes() {
    let mut content = fixture_content();
    {
        let article = article_mut(&mut content, "art-digital-metrology", "en");
        article.body = Some(vec![Block::Para(Para {
            id: "art-digital-en-foot-para".to_string(),
            inlines: vec![
                Inline::Text(TextInline {
                    text: "Digital instruments require traceable calibration".to_string(),
                }),
                Inline::NoteRef(NoteRef {
                    annotation_id: "fn-digital-1".to_string(),
                }),
                Inline::Text(TextInline {
                    text: ".".to_string(),
                }),
            ],
        })]);
        article.extra.insert(
            "annotations".to_string(),
            json!([
                {
                    "id": "fn-digital-1",
                    "target": {
                        "type": "char_range",
                        "node": "art-digital-en-foot-para",
                        "start": 0,
                        "end": 9
                    },
                    "kind": "footnote",
                    "value": "Footnote body: OIML D 31."
                }
            ]),
        );
    }
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let document = &issue_layout.document;
    assert!(
        issue_layout
            .plan
            .flowables
            .iter()
            .any(|flowable| matches!(flowable, Flowable::FootnoteMarker(_))),
        "body NoteRef emits a FootnoteMarker flowable"
    );
    let page_number = anchor_page(document, "art-digital-metrology-en").expect("EN article page");
    let page = page_by_number(document, page_number);
    let footnote_region = page
        .regions
        .iter()
        .find(|region| region.name == "footnote")
        .expect("footnote region on the article page");
    let footnote_text: String = footnote_region
        .items
        .iter()
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) => Some(block_text(block)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        normalize_ws(&footnote_text).contains("Footnote body: OIML D 31."),
        "footnote body is laid out at the page bottom: {footnote_text:?}"
    );
    assert!(
        document
            .annotations
            .iter()
            .any(|annotation| annotation.annotation == "fn-digital-1"
                && annotation.kind == "footnote"),
        "footnote annotation placed: {:?}",
        document.annotations
    );
    let body = body_text(page);
    assert!(
        body.contains("Digital instruments require traceable calibration"),
        "paragraph text present: {body}"
    );
}

#[test]
fn article_body_converts_lists_tables_figures_and_inline_runs() {
    let mut content = fixture_content();
    {
        let article = article_mut(&mut content, "art-digital-metrology", "en");
        article.body = Some(vec![
            Block::Para(Para {
                id: "art-digital-en-format-para".to_string(),
                inlines: vec![
                    Inline::Span(Span {
                        id: None,
                        role: "em".to_string(),
                        inlines: vec![Inline::Text(TextInline {
                            text: "Emphasised phrase".to_string(),
                        })],
                    }),
                    Inline::Text(TextInline {
                        text: " and ".to_string(),
                    }),
                    Inline::Link(Link {
                        target: "https://example.org/reference".to_string(),
                        inlines: vec![Inline::Text(TextInline {
                            text: "linked source".to_string(),
                        })],
                    }),
                    Inline::Text(TextInline {
                        text: ".".to_string(),
                    }),
                ],
            }),
            Block::List(List {
                id: "art-digital-en-list".to_string(),
                ordered: Some(true),
                items: vec![
                    ContentListItem {
                        id: "list-item-1".to_string(),
                        blocks: None,
                        inlines: Some(vec![Inline::Text(TextInline {
                            text: "First item".to_string(),
                        })]),
                    },
                    ContentListItem {
                        id: "list-item-2".to_string(),
                        blocks: None,
                        inlines: Some(vec![Inline::Text(TextInline {
                            text: "Second item".to_string(),
                        })]),
                    },
                ],
            }),
            Block::Table(Table {
                id: "art-digital-en-table".to_string(),
                header_rows: Some(1),
                rows: vec![
                    TableRow {
                        id: "row-1".to_string(),
                        cells: vec![
                            TableCell {
                                id: "cell-1".to_string(),
                                blocks: None,
                                inlines: Some(vec![Inline::Text(TextInline {
                                    text: "Header A".to_string(),
                                })]),
                                colspan: None,
                                rowspan: None,
                            },
                            TableCell {
                                id: "cell-2".to_string(),
                                blocks: None,
                                inlines: Some(vec![Inline::Text(TextInline {
                                    text: "Header B".to_string(),
                                })]),
                                colspan: None,
                                rowspan: None,
                            },
                        ],
                    },
                    TableRow {
                        id: "row-2".to_string(),
                        cells: vec![
                            TableCell {
                                id: "cell-3".to_string(),
                                blocks: None,
                                inlines: Some(vec![Inline::Text(TextInline {
                                    text: "Cell A".to_string(),
                                })]),
                                colspan: None,
                                rowspan: None,
                            },
                            TableCell {
                                id: "cell-4".to_string(),
                                blocks: None,
                                inlines: Some(vec![Inline::Text(TextInline {
                                    text: "Cell B".to_string(),
                                })]),
                                colspan: None,
                                rowspan: None,
                            },
                        ],
                    },
                ],
            }),
            Block::Figure(Figure {
                id: "art-digital-en-figure".to_string(),
                content: FigureContent::Image(ImageRef {
                    resource: "assets/figure.png".to_string(),
                    alt: Some("Figure alt text".to_string()),
                    width: Some(80.0),
                    height: Some(50.0),
                }),
                caption: Some(vec![Inline::Text(TextInline {
                    text: "Figure caption".to_string(),
                })]),
            }),
            Block::Construct(Construct {
                id: "art-digital-en-callout".to_string(),
                role: "callout".to_string(),
                data: Some(
                    json!({
                        "title": "Callout title",
                        "text": "Callout body text."
                    })
                    .as_object()
                    .cloned()
                    .expect("callout data object"),
                ),
            }),
        ]);
    }
    let (publication, issue) = publication_and_issue(&content);
    let spec = bulletin_spec();
    let layout = bulletin_layout(&spec);
    let issue_layout =
        layout_issue_with_context(publication, issue, &layout, &spec).expect("issue lays out");
    let plan = &issue_layout.plan;
    let two_column_flows: Vec<&Flowable> = plan
        .flowables
        .iter()
        .flat_map(|flowable| match flowable {
            Flowable::TwoColumnBlock(block) => block
                .left_flowables
                .iter()
                .chain(block.right_flowables.iter())
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert!(two_column_flows
        .iter()
        .any(|flowable| matches!(flowable, Flowable::List(_))));
    assert!(two_column_flows
        .iter()
        .any(|flowable| matches!(flowable, Flowable::Table(_))));
    assert!(two_column_flows
        .iter()
        .any(|flowable| matches!(flowable, Flowable::Figure(_))));
    let page_number =
        anchor_page(&issue_layout.document, "art-digital-metrology-en").expect("EN anchor");
    let page = page_by_number(&issue_layout.document, page_number);
    let text = body_text(page);
    for expected in [
        "Emphasised phrase and linked source.",
        "First item",
        "Second item",
        "Header A",
        "Header B",
        "Cell A",
        "Cell B",
        "Figure caption",
        "Callout title",
        "Callout body text.",
    ] {
        assert!(
            text.contains(expected),
            "formatted body missing {expected:?}: {text}"
        );
    }
}
