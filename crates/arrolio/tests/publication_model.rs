#[path = "common/schema.rs"]
mod schema;

use std::fs;
use std::path::PathBuf;

use arrolio::common::{HierarchyLevel, HierarchySchema};
use arrolio::content::{Article, Block, Content, Issue, PublicationSection};
use arrolio::diagnostics::{Diagnostic, Severity};
use arrolio::epub::render_epub;
use arrolio::layoutspec::{ContentTypeSpec, PublicationSpec};
use arrolio::publication::{
    apply_publication_hierarchy, validate_publication, ContentType, ContentTypeRegistry,
    DEFAULT_CONTENT_TYPE,
};
use arrolio::render_html::{
    render_publication_body, render_publication_html, render_reflowable_html,
};

fn fixture_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/publication/bulletin-issue.json");
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("{} readable: {err}", path.display()))
}

fn fixture_content() -> Content {
    serde_json::from_str(&fixture_text()).expect("publication fixture deserializes")
}

fn has_code(diagnostics: &[Diagnostic], code: &str) -> bool {
    diagnostics.iter().any(|diagnostic| diagnostic.code == code)
}

fn articles_mut(content: &mut Content) -> Vec<&mut Article> {
    let publication = content.publication.as_mut().expect("publication");
    let mut articles = Vec::new();
    for volume in publication.volumes.iter_mut().flatten() {
        for issue in volume.issues.iter_mut().flatten() {
            for section in issue.sections.iter_mut().flatten() {
                articles.extend(section.articles.iter_mut().flatten());
            }
        }
    }
    articles
}

fn article_mut<'a>(content: &'a mut Content, id: &str, lang: &str) -> &'a mut Article {
    articles_mut(content)
        .into_iter()
        .find(|article| article.id == id && article.lang.as_deref() == Some(lang))
        .unwrap_or_else(|| panic!("article {id} ({lang}) exists"))
}

fn issue_mut(content: &mut Content) -> &mut Issue {
    let publication = content.publication.as_mut().expect("publication");
    let volume = &mut publication.volumes.as_mut().expect("volumes")[0];
    &mut volume.issues.as_mut().expect("issues")[0]
}

#[test]
fn bulletin_issue_fixture_validates_with_zero_diagnostics() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication present");
    let diagnostics = validate_publication(publication, None);
    assert!(
        diagnostics.is_empty(),
        "valid bulletin issue must validate cleanly: {diagnostics:?}"
    );
    content
        .validate_envelope()
        .expect("content envelope validates");
    let json = serde_json::to_value(&content).expect("content serializes");
    schema::validate("content", &json).expect("publication content validates against schema");
}

#[test]
fn fixture_round_trips_through_json_and_yaml() {
    let content = fixture_content();

    let json_text = serde_json::to_string(&content).expect("serializes to JSON");
    let from_json: Content = serde_json::from_str(&json_text).expect("deserializes from JSON");
    assert_eq!(content, from_json);

    let yaml_text = arrolio::style::serialize_yaml(&content).expect("serializes to YAML");
    let yaml_value = arrolio::style::parse_yaml(&yaml_text).expect("parses YAML");
    let from_yaml: Content = serde_json::from_value(yaml_value).expect("deserializes from YAML");
    assert_eq!(content, from_yaml);

    let json_value = serde_json::to_value(&from_yaml).expect("yaml model serializes");
    schema::validate("content", &json_value).expect("yaml round-trip validates against schema");
}

#[test]
fn default_content_type_taxonomy_covers_design_14_kinds() {
    let registry = ContentTypeRegistry::builtin();
    for kind in [
        "article",
        "editorial",
        "column",
        "news",
        "interview",
        "report",
        "booknotice",
        "errata",
        "foreword",
        "introduction",
    ] {
        assert!(registry.is_known(kind), "missing content type {kind}");
        assert_eq!(registry.resolve_kind(kind), Some(kind));
        let content_type = registry.resolve(kind).expect("content type resolves");
        assert!(content_type.label.is_some(), "{kind} has a label");
        assert_eq!(registry.classify(kind), Some(content_type));
    }
    assert_eq!(registry.resolve_kind("news-events"), Some("news"));
    assert_eq!(registry.resolve_kind("book-notice"), Some("booknotice"));
    assert_eq!(registry.resolve_kind("committee-report"), Some("report"));

    let article = registry.resolve("article").expect("article");
    assert!(article.requires_title);
    assert!(article.requires_byline);
    assert!(article.toc);
    let errata = registry.resolve("errata").expect("errata");
    assert!(!errata.requires_title);
    assert!(!errata.toc);

    let custom = ContentType::new("custom");
    assert_eq!(custom.kind, "custom");
    assert!(custom.toc);
    assert!(!custom.requires_title);
    assert!(!custom.requires_byline);

    assert!(registry.len() >= 10);
    assert!(ContentTypeRegistry::new().is_empty());
    assert_eq!(ContentTypeRegistry::default().len(), 0);
    assert_eq!(DEFAULT_CONTENT_TYPE, "article");
}

#[test]
fn unknown_content_kind_produces_diagnostic() {
    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").kind = Some("mystery-kind".to_string());
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    let diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CONTENT-014")
        .unwrap_or_else(|| panic!("expected ARO-CONTENT-014 in {diagnostics:?}"));
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(diagnostic.message.contains("mystery-kind"));
}

#[test]
fn configured_taxonomy_accepts_custom_kind_and_rejects_undeclared() {
    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").kind = Some("podcast".to_string());
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-014"));

    let spec = PublicationSpec {
        title: None,
        issn: None,
        languages: None,
        content_types: Some(vec![
            ContentTypeSpec::Detailed {
                kind: "podcast".to_string(),
                label: Some("Podcast".to_string()),
                requires_title: Some(true),
                requires_byline: Some(false),
                toc: Some(true),
                aliases: Some(vec!["pod".to_string()]),
                page_template: Some("column".to_string()),
                columns: Some(2),
                spans: Some(vec!["title".to_string(), "abstract".to_string()]),
                extra: serde_json::Map::new(),
            },
            ContentTypeSpec::Name("newsletter".to_string()),
        ]),
        templates: None,
        toc: None,
        extra: serde_json::Map::new(),
    };
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), Some(&spec));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    // An alias resolves to the canonical configured kind.
    article_mut(&mut content, "art-editorial-2024", "en").kind = Some("pod".to_string());
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), Some(&spec));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    // A bare configured name is accepted with default metadata.
    article_mut(&mut content, "art-editorial-2024", "en").kind = Some("newsletter".to_string());
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), Some(&spec));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    // A configured type can require fields.
    {
        let article = article_mut(&mut content, "art-editorial-2024", "en");
        article.kind = Some("podcast".to_string());
        article.title = None;
    }
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), Some(&spec));
    let missing_title = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CONTENT-015")
        .unwrap_or_else(|| panic!("expected ARO-CONTENT-015 in {diagnostics:?}"));
    assert!(missing_title.message.contains("title"));
    assert!(missing_title.message.contains("podcast"));

    let registry = ContentTypeRegistry::from_publication_spec(Some(&spec));
    assert_eq!(registry.resolve_kind("pod"), Some("podcast"));
    let podcast = registry.resolve("podcast").expect("podcast registered");
    assert_eq!(podcast.label.as_deref(), Some("Podcast"));
    assert_eq!(podcast.page_template.as_deref(), Some("column"));
    assert!(registry.is_known("newsletter"));
    assert!(registry.is_known("article"));

    // The LayoutSpec serialization with extended content-types still validates.
    let layoutspec = serde_json::json!({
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
            "content_types": [
                "article",
                {
                    "kind": "podcast",
                    "label": "Podcast",
                    "requires_title": true,
                    "requires_byline": false,
                    "toc": true,
                    "aliases": ["pod"],
                    "page_template": "column"
                }
            ]
        }
    });
    schema::validate("layoutspec", &layoutspec)
        .expect("extended content type metadata validates against the LayoutSpec schema");
}

#[test]
fn missing_required_fields_produce_diagnostics() {
    let mut content = fixture_content();
    article_mut(&mut content, "art-digital-metrology", "en").title = None;
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    let missing_title = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CONTENT-015")
        .unwrap_or_else(|| panic!("expected ARO-CONTENT-015 in {diagnostics:?}"));
    assert_eq!(missing_title.severity, Severity::Error);
    assert!(missing_title.message.contains("title"));

    let mut content = fixture_content();
    article_mut(&mut content, "art-column-standards", "en").byline = None;
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-CONTENT-015"
            && diagnostic.message.contains("byline")));

    // An unknown kind reports the taxonomy error instead of cascading
    // required-field errors it cannot know about.
    let mut content = fixture_content();
    {
        let article = article_mut(&mut content, "art-editorial-2024", "en");
        article.kind = Some("mystery".to_string());
        article.title = None;
    }
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-014"));
    assert!(!has_code(&diagnostics, "ARO-CONTENT-015"));
}

#[test]
fn page_range_gap_overlap_inverted_and_issue_range_diagnostics() {
    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").page_range = Some([9, 12]);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-019"));
    assert!(!has_code(&diagnostics, "ARO-CONTENT-018"));

    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").page_range = Some([7, 12]);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-018"));

    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").page_range = Some([12, 12]);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-017"));

    let mut content = fixture_content();
    issue_mut(&mut content).page_range = Some([1, 20]);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-020"));

    // The EN/FR pair shares its range [1..8); the valid fixture is clean.
    let content = fixture_content();
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(!has_code(&diagnostics, "ARO-CONTENT-018"));
}

#[test]
fn duplicate_article_ids_and_language_warnings() {
    let mut content = fixture_content();
    let duplicate = article_mut(&mut content, "art-editorial-2024", "en").clone();
    issue_mut(&mut content).sections.as_mut().unwrap()[0]
        .articles
        .as_mut()
        .unwrap()
        .push(duplicate);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    let duplicate_diagnostic = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CONTENT-016")
        .unwrap_or_else(|| panic!("expected ARO-CONTENT-016 in {diagnostics:?}"));
    assert_eq!(duplicate_diagnostic.severity, Severity::Error);
    assert!(duplicate_diagnostic.message.contains("art-editorial-2024"));

    // The same id in different languages is an EN/FR pair, not a duplicate.
    let content = fixture_content();
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(!has_code(&diagnostics, "ARO-CONTENT-016"));

    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").lang = Some("de".to_string());
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    let language = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "ARO-CONTENT-021")
        .unwrap_or_else(|| panic!("expected ARO-CONTENT-021 in {diagnostics:?}"));
    assert_eq!(language.severity, Severity::Warning);
    assert!(language.message.contains("de"));
}

#[test]
fn publication_metadata_and_structure_diagnostics() {
    let mut content = fixture_content();
    {
        let publication = content.publication.as_mut().unwrap();
        publication.title = "   ".to_string();
        publication.issn = Some("1234-567".to_string());
        publication.languages = None;
    }
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    for code in ["ARO-CONTENT-006", "ARO-CONTENT-007", "ARO-CONTENT-008"] {
        assert!(
            has_code(&diagnostics, code),
            "missing {code} in {diagnostics:?}"
        );
    }

    let mut content = fixture_content();
    content.publication.as_mut().unwrap().volumes = None;
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-009"));

    let mut content = fixture_content();
    {
        let publication = content.publication.as_mut().unwrap();
        let volume = &mut publication.volumes.as_mut().unwrap()[0];
        volume.issues = None;
    }
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-010"));

    let mut content = fixture_content();
    {
        let issue = issue_mut(&mut content);
        issue.pubid = None;
        issue.date = Some(" ".to_string());
        issue.number = None;
    }
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-011"));

    let mut content = fixture_content();
    issue_mut(&mut content).sections = Some(vec![]);
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-012"));

    let mut content = fixture_content();
    issue_mut(&mut content)
        .sections
        .as_mut()
        .unwrap()
        .push(PublicationSection {
            kind: "empty".to_string(),
            title: "Empty".to_string(),
            articles: Some(vec![]),
            extra: serde_json::Map::new(),
        });
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-013"));

    let mut content = fixture_content();
    article_mut(&mut content, "art-editorial-2024", "en").id = "  ".to_string();
    let diagnostics = validate_publication(content.publication.as_ref().unwrap(), None);
    assert!(has_code(&diagnostics, "ARO-CONTENT-022"));
}

#[test]
fn publication_hierarchy_applies_to_article_bodies() {
    let mut content = fixture_content();
    let schema = HierarchySchema {
        levels: vec![HierarchyLevel {
            name: "section".to_string(),
            label: None,
            numbering: None,
            prefix: Some("§ ".to_string()),
            suffix: None,
            toc: Some(true),
            page_template: None,
            style: None,
        }],
    };
    apply_publication_hierarchy(content.publication.as_mut().unwrap(), &schema);
    let publication = content.publication.as_ref().unwrap();
    assert_eq!(publication.hierarchy.as_ref(), Some(&schema));
    let article = &publication.volumes.as_ref().unwrap()[0]
        .issues
        .as_ref()
        .unwrap()[0]
        .sections
        .as_ref()
        .unwrap()[0]
        .articles
        .as_ref()
        .unwrap()[0];
    let body = article.body.as_ref().expect("article body");
    let Block::Section(section) = &body[0] else {
        panic!("expected article section");
    };
    assert_eq!(section.level_name.as_deref(), Some("section"));
    assert_eq!(section.label.as_deref(), Some("§ 1"));
}

#[test]
fn publication_renders_html_and_epub_with_article_metadata() {
    let content = fixture_content();
    let publication = content.publication.as_ref().expect("publication");

    let html = render_publication_html(publication);
    assert_eq!(html, render_publication_html(publication), "deterministic");
    for expected in [
        "<!DOCTYPE html>",
        "<title>OIML Bulletin</title>",
        "class=\"masthead\"",
        "ISSN 0473-2812",
        "class=\"publication-section\" data-kind=\"articles\"",
        "class=\"section-title\">Articles</h2>",
        "class=\"article-kicker\">Legal metrology</p>",
        "class=\"article-title\">Digital transformation in legal metrology</h3>",
        "class=\"article-subtitle\">Software-controlled instruments and remote verification</p>",
        "class=\"byline\"",
        "Jane Doe",
        "International Bureau of Legal Metrology",
        "data-orcid=\"0000-0002-1825-0097\"",
        "data-ror=\"02mhbdp94\"",
        "class=\"article-abstract\"",
        "Legal metrology is undergoing a digital transformation",
        "class=\"article-keywords\"",
        "<li>legal metrology</li>",
        "class=\"article-doi\"",
        "10.5555/oiml.bulletin.2024.01",
        "class=\"article-body\"",
        "Digital transformation is reshaping legal metrology.",
        "data-kind=\"errata\"",
        "lang=\"fr\"",
        "data-pubid=\"OIML-BULLETIN-2024-01\"",
        "data-page-start=\"1\" data-page-end=\"28\"",
    ] {
        assert!(
            html.contains(expected),
            "missing {expected:?} in publication HTML:\n{html}"
        );
    }

    let body = render_publication_body(publication);
    assert_eq!(body, render_publication_body(publication));
    assert!(body.contains("Digital transformation in legal metrology"));

    let reflowable = render_reflowable_html(&content);
    assert!(reflowable.contains("<title>OIML Bulletin 2024/01</title>"));
    assert!(reflowable
        .contains("class=\"article-title\">Digital transformation in legal metrology</h3>"));
    assert!(reflowable.contains("Digital transformation is reshaping legal metrology."));

    let epub = render_epub(&content).expect("epub renders");
    let epub_text = String::from_utf8_lossy(&epub);
    assert!(epub_text.contains("Digital transformation in legal metrology"));
    assert!(epub_text.contains("Legal metrology is undergoing a digital transformation"));
    assert!(epub_text.contains("Digital transformation is reshaping legal metrology."));
    assert_eq!(epub, render_epub(&content).expect("epub renders again"));
}
