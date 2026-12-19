#[path = "common/schema.rs"]
mod schema;

use std::fs;
use std::path::PathBuf;

use arrolio::content::{Content, Issue};
use arrolio::layoutspec::{ContentTypeSpec, PublicationSpec};
use arrolio::publication::validate_publication;
use arrolio::publication_layout::{PageLayout, PublicationLayout};
use arrolio::render_html::{
    render_publication_body_with, render_publication_html, render_publication_html_with,
};
use serde_json::{json, Map, Value};

fn fixture_text(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/publication")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("{} readable: {err}", path.display()))
}

fn fixture_content() -> Content {
    serde_json::from_str(&fixture_text("bulletin-2024-01.json"))
        .expect("bulletin 2024/01 fixture deserializes")
}

fn issue_mut(content: &mut Content) -> &mut Issue {
    let publication = content.publication.as_mut().expect("publication");
    let volume = &mut publication.volumes.as_mut().expect("volumes")[0];
    &mut volume.issues.as_mut().expect("issues")[0]
}

fn spec_from_json(value: Value) -> PublicationSpec {
    serde_json::from_value(value).expect("publication spec deserializes")
}

fn bulletin_spec() -> PublicationSpec {
    spec_from_json(json!({
        "title": "OIML Bulletin",
        "issn": "0473-2812",
        "languages": ["en", "fr"],
        "templates": {
            "default": {"columns": 2, "column_rule": true, "drop_cap": true},
            "article": {
                "columns": 2,
                "column_rule": true,
                "drop_cap": true,
                "spans": ["title", "subtitle", "abstract", "keywords", "figure", "table", "pull-quote"]
            },
            "column": {"columns": 2, "column_rule": true, "drop_cap": true},
            "interview": {"columns": 1, "drop_cap": false},
            "news": {"columns": 1, "drop_cap": false},
            "report": {"columns": 1, "drop_cap": false},
            "cover": {"layout": "cover"},
            "masthead": {"layout": "masthead"},
            "toc": {"layout": "toc", "leaders": true},
            "section-divider": {"layout": "section-divider"}
        },
        "toc": {"depth": 2, "leaders": true, "title": "Contents"}
    }))
}

fn bulletin_layout() -> PublicationLayout {
    PublicationLayout::from_publication_spec(Some(&bulletin_spec()))
}

fn article_slice<'a>(html: &'a str, id: &str) -> &'a str {
    let needle = format!("id=\"{id}\"");
    let start = html
        .find(&needle)
        .unwrap_or_else(|| panic!("article {id} present"));
    let end = html[start..]
        .find("</article>")
        .unwrap_or_else(|| panic!("article {id} closes"))
        + start
        + "</article>".len();
    &html[start..end]
}

#[test]
fn bulletin_2024_01_fixture_validates_with_zero_diagnostics() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication present");
    let diagnostics = validate_publication(publication, None);
    assert!(
        diagnostics.is_empty(),
        "bulletin 2024/01 fixture must validate cleanly: {diagnostics:?}"
    );
    content
        .validate_envelope()
        .expect("content envelope validates");
    let value = serde_json::to_value(&content).expect("content serializes");
    schema::validate("content", &value).expect("bulletin fixture validates against content schema");
}

#[test]
fn bulletin_2024_01_renders_cover_masthead_toc_sections_and_two_column_articles() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication");
    let layout = bulletin_layout();
    let html = render_publication_html_with(publication, &layout);
    assert_eq!(
        html,
        render_publication_html_with(publication, &layout),
        "publication HTML rendering must be deterministic"
    );

    for expected in [
        "<!DOCTYPE html>",
        "<html lang=\"en\">",
        "<title>OIML Bulletin</title>",
        "<style>",
        "class=\"issue-cover cover-page\" data-page-template=\"cover\"",
        "<h2 class=\"cover-title\">OIML Bulletin</h2>",
        "<p class=\"cover-subtitle\">Digital transformation in legal metrology</p>",
        "<li class=\"cover-line\">Digital transformation in legal metrology</li>",
        "<p class=\"cover-issuer\">International Organization of Legal Metrology</p>",
        "class=\"masthead-page\" data-page-template=\"masthead\"",
        "<h2 class=\"issue-masthead-title\">OIML Bulletin</h2>",
        "class=\"issue-line\">Volume 64 · No. 1 · 2024-01</p>",
        "class=\"masthead-issn\">ISSN 0473-2812</p>",
        "class=\"masthead-languages\">en, fr</p>",
        "class=\"masthead-publisher\">Bureau International de Metrologie Legale</p>",
        "class=\"toc-page\" data-page-template=\"toc\" data-layout=\"toc\" aria-label=\"Table of contents\"",
        "<h2 class=\"toc-title\">Contents</h2>",
        "<h3 class=\"toc-group-title\">Articles</h3>",
        "<span class=\"toc-entry-title\">Digital transformation in legal metrology</span><span class=\"toc-leaders\" aria-hidden=\"true\"></span><span class=\"toc-page-number\">1</span>",
        "<span class=\"toc-entry-title\">Standards in practice</span><span class=\"toc-leaders\" aria-hidden=\"true\"></span><span class=\"toc-page-number\">8</span>",
        "<span class=\"toc-entry-title\">Committee report: digital calibration certificates</span><span class=\"toc-leaders\" aria-hidden=\"true\"></span><span class=\"toc-page-number\">23</span>",
        "<h3 class=\"toc-group-title\">News and Events</h3>",
        "<h3 class=\"toc-group-title\">Reports and Announcements</h3>",
        "class=\"section-divider\" data-page-template=\"section-divider\"",
        "<h2 class=\"section-title\">Articles</h2>",
        "class=\"article-header article-open\"",
        "<p class=\"article-kicker\">Legal metrology</p>",
        "<h3 class=\"article-title\">Digital transformation in legal metrology</h3>",
        "<p class=\"article-subtitle\">Software-controlled instruments and remote verification</p>",
        "class=\"byline\"",
        "<sup class=\"affiliation-mark\" data-affiliation=\"1\">1</sup>",
        "<sup class=\"affiliation-mark\" data-affiliation=\"2\">2</sup>",
        "<span class=\"affiliation-name\">Regional metrology laboratory</span>",
        "<div class=\"article-abstract\"><p>",
        "<ul class=\"article-keywords\">",
        "<span class=\"doi\">10.5555/oiml.bulletin.2024.01.01</span>",
        "class=\"article-citation\">Jane Doe, Paul Martin. Digital transformation in legal metrology. OIML Bulletin 64(1), 1-8, 2024-01.",
        "<p class=\"article-license\">CC BY 4.0</p>",
        "<div class=\"article-body\">",
        "<p id=\"art-digital-en-para-1\" class=\"drop-cap\">",
        "<blockquote id=\"art-digital-en-pull-1\" class=\"pull-quote\">",
        "<footer class=\"pull-quote-attribution\">Jane Doe</footer>",
        "<aside id=\"art-digital-en-sidebar-1\" class=\"sidebar\">",
        "<aside id=\"art-interview-sidebar-1\" class=\"sidebar\">",
        "<p class=\"sidebar-title\">About the BIML</p>",
        "<div id=\"art-digital-en-break-1\" class=\"column-break\" aria-hidden=\"true\"></div>",
        "data-template=\"article\"",
        "data-template=\"column\"",
        "data-template=\"interview\"",
        "<article class=\"article\" id=\"art-digital-metrology-fr\" data-article-id=\"art-digital-metrology\" data-template=\"article\" data-content-type=\"article\" data-kind=\"article\" lang=\"fr\"",
        "<h3 class=\"article-title\">La transformation numerique de la metrologie legale</h3>",
        "class=\"article-references\"",
        "<span class=\"reference-label\">[1]</span>",
        "<span class=\"reference-text\">OIML D 31: General requirements for software controlled measuring instruments</span>",
        // Generated CSS: paged media, verso/recto running heads and folios.
        "@page {",
        "@page :left {",
        "@page :right {",
        "@top-left { content: string(publication-title); }",
        "@top-right { content: string(running-head); }",
        "@bottom-left { content: counter(page); }",
        "@bottom-right { content: counter(page); }",
        ".publication-title { string-set: publication-title content(); }",
        ".article-title { string-set: running-head content(); }",
        // Generated CSS: multi-column body, column span, balance, rule.
        ".article[data-template=\"article\"] {",
        "column-count: 2;",
        "column-rule: 0.5pt solid currentColor;",
        "column-fill: balance;",
        "  column-span: all;",
        ".article[data-template=\"interview\"] {",
        "column-count: 1;",
        // Generated CSS: article open constructs, TOC leaders, pull quotes.
        ".article-kicker, .kicker",
        ".byline {",
        ".drop-cap::first-letter",
        ".toc-leaders {",
        "leader('.') target-counter(attr(href), page);",
        ".pull-quote {",
        ".sidebar, .callout",
    ] {
        assert!(
            html.contains(expected),
            "missing {expected:?} in bulletin HTML:\n{html}"
        );
    }

    // The French member of the EN/FR pair carries its own lang and shared page range.
    let french = article_slice(&html, "art-digital-metrology-fr");
    assert!(french.contains("lang=\"fr\""));
    assert!(french.contains("data-page-start=\"1\" data-page-end=\"8\""));
    let english = article_slice(&html, "art-digital-metrology-en");
    assert!(english.contains("lang=\"en\""));
    assert!(english.contains("data-page-start=\"1\" data-page-end=\"8\""));
    // TOC links pair each language variant to its unique anchor.
    assert!(html.contains("<a href=\"#art-digital-metrology-en\" lang=\"en\">"));
    assert!(html.contains("<a href=\"#art-digital-metrology-fr\" lang=\"fr\">"));

    // Byline affiliation superscripts and the deduplicated affiliation list.
    assert_eq!(english.matches("<li class=\"affiliation\"").count(), 2);
    assert_eq!(
        english.matches("<sup class=\"affiliation-mark\"").count(),
        3
    );
    assert!(english.contains("data-affiliation=\"1,2\""));

    // Default entry points remain deterministic and embed the stylesheet.
    let default_html = render_publication_html(publication);
    assert_eq!(default_html, render_publication_html(publication));
    assert!(default_html.contains("<style>"));
    assert!(default_html.contains(".article[data-template=\"default\"] {"));
    let body = render_publication_body_with(publication, &layout);
    assert_eq!(body, render_publication_body_with(publication, &layout));
    assert!(body.contains("class=\"toc-page\""));
}

#[test]
fn template_config_selects_page_template_and_changes_markup_and_css() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication");

    let layout_a = PublicationLayout::from_publication_spec(Some(&spec_from_json(json!({
        "templates": {
            "article": {"columns": 2, "column_rule": true, "drop_cap": true}
        }
    }))));
    let spec_b = spec_from_json(json!({
        "content_types": [
            {"kind": "article", "template": "feature", "requires_title": true}
        ],
        "templates": {
            "feature": {"layout": "article", "columns": 3, "column_rule": true, "drop_cap": false}
        }
    }));
    // `template` is accepted as an alias for `page_template`.
    let article_type = spec_b
        .content_types
        .as_ref()
        .and_then(|types| {
            types.iter().find_map(|spec| match spec {
                ContentTypeSpec::Detailed {
                    kind,
                    page_template,
                    ..
                } if kind == "article" => Some(page_template.clone()),
                _ => None,
            })
        })
        .flatten();
    assert_eq!(article_type.as_deref(), Some("feature"));
    let layout_b = PublicationLayout::from_publication_spec(Some(&spec_b));

    let resolved_a = layout_a.template_for_kind("article");
    assert_eq!(resolved_a.name, "article");
    assert_eq!(resolved_a.template.columns, 2);
    assert!(resolved_a.template.drop_cap);
    let resolved_b = layout_b.template_for_kind("article");
    assert_eq!(resolved_b.name, "feature");
    assert_eq!(resolved_b.template.columns, 3);
    assert!(!resolved_b.template.drop_cap);

    let html_a = render_publication_html_with(publication, &layout_a);
    let html_b = render_publication_html_with(publication, &layout_b);
    assert!(html_a.contains(".article[data-template=\"article\"] {"));
    assert!(html_a.contains("column-count: 2;"));
    assert!(html_b.contains(".article[data-template=\"feature\"] {"));
    assert!(html_b.contains("column-count: 3;"));
    assert!(!html_b.contains(".article[data-template=\"article\"] {"));

    let slice_a = article_slice(&html_a, "art-digital-metrology-en");
    assert!(slice_a.contains("data-template=\"article\""));
    assert!(slice_a.contains("class=\"drop-cap\""));
    let slice_b = article_slice(&html_b, "art-digital-metrology-en");
    assert!(slice_b.contains("data-template=\"feature\""));
    assert!(!slice_b.contains("class=\"drop-cap\""));
    // The template change only affects the selected content type; the CSS
    // still carries the default template for the other kinds.
    assert!(html_b.contains(".article[data-template=\"default\"] {"));
}

#[test]
fn content_type_columns_and_spans_override_template_rules() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication");
    let spec = spec_from_json(json!({
        "content_types": [
            {"kind": "news", "columns": 1, "spans": ["figure", "table"]}
        ]
    }));
    let layout = PublicationLayout::from_publication_spec(Some(&spec));
    let resolved = layout.template_for_kind("news");
    assert_eq!(resolved.template.columns, 1);
    assert_eq!(
        resolved.template.spans,
        vec!["figure".to_string(), "table".to_string()]
    );

    let html = render_publication_html_with(publication, &layout);
    assert!(html.contains(".article[data-content-type=\"news\"] {"));
    assert!(html.contains(".article[data-content-type=\"news\"] figure {"));
    assert!(html.contains(".article[data-content-type=\"news\"] table {"));
    // Override rules are emitted after the template rules they refine.
    let template_index = html
        .find(".article[data-template=\"default\"] {")
        .expect("template rule present");
    let override_index = html
        .find(".article[data-content-type=\"news\"] {")
        .expect("override rule present");
    assert!(override_index > template_index);

    let news = article_slice(&html, "art-news-meetings-en");
    assert!(news.contains("data-content-type=\"news\""));
}

#[test]
fn toc_groups_order_sections_and_skip_non_toc_kinds() {
    let mut content = fixture_content();
    let issue = issue_mut(&mut content);
    issue.toc = Some(
        json!({
            "depth": 2,
            "leaders": true,
            "groups": ["Reports", "News and Events", "Articles"]
        })
        .as_object()
        .cloned()
        .unwrap_or_else(Map::new),
    );
    let publication = content.publication.as_ref().expect("publication");
    let layout = bulletin_layout();
    let html = render_publication_html_with(publication, &layout);

    let toc_start = html.find("<nav class=\"toc-page\"").expect("toc present");
    let toc_end = html[toc_start..]
        .find("</nav>")
        .map(|offset| toc_start + offset)
        .expect("toc closes");
    let toc = &html[toc_start..toc_end];

    let reports = toc
        .find("<h3 class=\"toc-group-title\">Reports and Announcements</h3>")
        .expect("reports group");
    let news = toc
        .find("<h3 class=\"toc-group-title\">News and Events</h3>")
        .expect("news group");
    let articles = toc
        .find("<h3 class=\"toc-group-title\">Articles</h3>")
        .expect("articles group");
    assert!(
        reports < news && news < articles,
        "toc groups follow issue.toc.groups: {toc}"
    );
    // Errata has `toc: false` in the built-in taxonomy and is not listed.
    assert!(!toc.contains(">Errata<"));
    assert!(!toc.contains("<span class=\"toc-page-number\">28</span>"));
    // Page numbers come from article page ranges.
    assert!(toc.contains("<span class=\"toc-page-number\">23</span>"));
    assert!(toc.contains("<span class=\"toc-page-number\">29</span>"));

    // Depth 3 lists top-level article sections as TOC sub-entries.
    let mut content = fixture_content();
    if let Some(toc_map) = issue_mut(&mut content).toc.as_mut() {
        toc_map.insert("depth".to_string(), json!(3));
    }
    let publication = content.publication.as_ref().expect("publication");
    let html = render_publication_html_with(publication, &layout);
    assert!(html.contains("<li class=\"toc-subentry\"><a href=\"#art-digital-en-sec-1\" lang=\"en\">Introduction</a></li>"));
    assert!(html.contains("From recommendation to bench"));
}

#[test]
fn publication_layout_spec_schema_accepts_template_configuration() {
    let layoutspec = json!({
        "schema": "arrolio.layoutspec",
        "schema_version": "0.1.0",
        "page_masters": {
            "body": {
                "size": "A4",
                "margins": 72,
                "regions": { "body": { "name": "body" } }
            }
        },
        "publication": {
            "title": "OIML Bulletin",
            "languages": ["en", "fr"],
            "content_types": [
                "article",
                {
                    "kind": "column",
                    "template": "feature",
                    "columns": 2,
                    "spans": ["title", "abstract", "figure"]
                }
            ],
            "templates": {
                "feature": {
                    "layout": "article",
                    "columns": 3,
                    "column_rule": true,
                    "column_gap": "1.5em",
                    "drop_cap": true,
                    "affiliations": true,
                    "running_head": true,
                    "folios": true,
                    "leaders": true,
                    "spans": ["title", "abstract", "figure", "table"]
                },
                "cover": { "layout": "cover" },
                "masthead": { "layout": "masthead" },
                "toc": { "layout": "toc", "leaders": true },
                "section-divider": { "layout": "section-divider" }
            },
            "toc": { "depth": 3, "leaders": true, "title": "Contents" }
        }
    });
    schema::validate("layoutspec", &layoutspec)
        .expect("publication template configuration validates against the LayoutSpec schema");

    let layout = PublicationLayout::from_publication_spec(Some(&spec_from_json(json!({
        "templates": {
            "feature": {"columns": 3, "column_rule": true, "drop_cap": true},
            "cover": {"layout": "cover"}
        },
        "toc": {"depth": 3, "leaders": true, "title": "Contents"}
    }))));
    assert_eq!(
        layout
            .templates()
            .get("cover")
            .map(|template| template.layout),
        Some(PageLayout::Cover)
    );
    assert_eq!(layout.toc().depth, 3);
    assert_eq!(layout.toc().title, "Contents");
    assert!(layout
        .templates()
        .values()
        .any(|template| template.columns == 3));
}
