#[path = "common/schema.rs"]
mod schema;

use std::path::PathBuf;

use serde_json::json;

use arrolio::common::{HierarchyLevel, HierarchySchema, Numbering};
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content::{
    Article, Block, Content, Inline, Issue, Meta, Para, Publication, PublicationSection, Section,
    TextInline, Volume,
};
use arrolio::content_model::{Document, Metadata, Node, Section as RuntimeSection};
use arrolio::epub::render_epub;
use arrolio::flowables::Flowable;
use arrolio::generic_flow_builder::GenericFlowBuilder;
use arrolio::hierarchy;
use arrolio::layout_spec::Loader as FlavorLoader;
use arrolio::layoutspec::LayoutSpec as SchemaLayoutSpec;
use arrolio::psm::{BoxItem, LayoutDocument, Run};
use arrolio::render_html::render_reflowable_html;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn text(value: &str) -> Inline {
    Inline::Text(TextInline {
        text: value.to_string(),
    })
}

fn para(id: &str, value: &str) -> Block {
    Block::Para(Para {
        id: id.to_string(),
        inlines: vec![text(value)],
    })
}

fn section(id: &str, level: u32, title: &str, blocks: Vec<Block>) -> Block {
    Block::Section(Section {
        id: id.to_string(),
        level,
        level_name: None,
        index: None,
        label: None,
        title: vec![text(title)],
        blocks,
    })
}

fn make_content(body: Vec<Block>) -> Content {
    Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            title: Some("Hierarchy".to_string()),
            lang: Some("en".to_string()),
            ..Meta::default()
        },
        body,
        annotations: None,
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    }
}

fn level(name: &str) -> HierarchyLevel {
    HierarchyLevel {
        name: name.to_string(),
        label: None,
        numbering: None,
        prefix: None,
        suffix: None,
        toc: None,
        page_template: None,
        style: None,
    }
}

fn make_schema(levels: Vec<HierarchyLevel>) -> HierarchySchema {
    HierarchySchema { levels }
}

fn nested_content() -> Content {
    make_content(vec![
        section(
            "intro",
            1,
            "Introduction",
            vec![
                section("scope", 2, "Scope", vec![para("p-scope", "Scope body.")]),
                section(
                    "terms",
                    2,
                    "Terms",
                    vec![
                        section("detail", 3, "Detail", vec![]),
                        para("p-terms", "Terms body."),
                    ],
                ),
            ],
        ),
        section(
            "methods",
            1,
            "Methods",
            vec![section("design", 2, "Design", vec![])],
        ),
    ])
}

fn fixture_path(flavor: &str, file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
        .join(file)
}

fn fixture_dir(flavor: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/flavors")
        .join(flavor)
}

fn nav_html(html: &str) -> String {
    let start = html.find("<nav class=\"toc\"").expect("toc nav present");
    let rest = &html[start..];
    let end = rest
        .find("</nav>")
        .map(|index| index + 6)
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

fn document_text(document: &LayoutDocument) -> String {
    let mut out = String::new();
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                if let BoxItem::TextBlock(block) = item {
                    for line in &block.lines {
                        for run in &line.items {
                            if let Run::TextRun(run) = run {
                                if let Some(text) = &run.text {
                                    out.push_str(text);
                                    out.push('\n');
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Hierarchy application on schema Content
// ---------------------------------------------------------------------------

#[test]
fn applies_level_name_index_and_hierarchical_labels() {
    let mut schema_level_1 = level("part");
    schema_level_1.prefix = Some("Part ".to_string());
    let mut schema_level_2 = level("chapter");
    schema_level_2.suffix = Some(".".to_string());
    let schema_level_3 = level("section");
    let schema = make_schema(vec![schema_level_1, schema_level_2, schema_level_3]);

    let mut content = nested_content();
    hierarchy::apply_to_content(&mut content, &schema);

    assert_eq!(content.hierarchy.as_ref(), Some(&schema));

    let Block::Section(intro) = &content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name.as_deref(), Some("part"));
    assert_eq!(intro.index, Some(1));
    assert_eq!(intro.label.as_deref(), Some("Part 1"));

    let Block::Section(scope) = &intro.blocks[0] else {
        panic!("expected nested section");
    };
    assert_eq!(scope.level_name.as_deref(), Some("chapter"));
    assert_eq!(scope.index, Some(1));
    assert_eq!(scope.label.as_deref(), Some("1.1."));

    let Block::Section(terms) = &intro.blocks[1] else {
        panic!("expected nested section");
    };
    assert_eq!(terms.index, Some(2));
    assert_eq!(terms.label.as_deref(), Some("1.2."));
    let Block::Section(detail) = &terms.blocks[0] else {
        panic!("expected third-level section");
    };
    assert_eq!(detail.level_name.as_deref(), Some("section"));
    assert_eq!(detail.index, Some(1));
    assert_eq!(detail.label.as_deref(), Some("1.2.1"));

    let Block::Section(methods) = &content.body[1] else {
        panic!("expected second top-level section");
    };
    assert_eq!(methods.index, Some(2));
    assert_eq!(methods.label.as_deref(), Some("Part 2"));
    let Block::Section(design) = &methods.blocks[0] else {
        panic!("expected nested section");
    };
    assert_eq!(design.index, Some(1));
    assert_eq!(design.label.as_deref(), Some("2.1."));

    let json = serde_json::to_value(&content).expect("content serializes");
    schema::validate("content", &json).expect("applied content validates against the schema");
}

#[test]
fn applies_embedded_and_publication_hierarchy() {
    let schema = make_schema(vec![level("part"), level("chapter")]);

    let mut with_own = nested_content();
    with_own.hierarchy = Some(schema.clone());
    assert!(hierarchy::apply_content_hierarchy(&mut with_own));
    let Block::Section(intro) = &with_own.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name.as_deref(), Some("part"));
    assert_eq!(intro.label.as_deref(), Some("1"));

    let mut with_publication = nested_content();
    with_publication.publication = Some(Publication {
        title: "Journal".to_string(),
        issn: None,
        languages: None,
        hierarchy: Some(schema.clone()),
        volumes: None,
        extra: serde_json::Map::new(),
    });
    assert!(hierarchy::apply_content_hierarchy(&mut with_publication));
    assert_eq!(with_publication.hierarchy.as_ref(), Some(&schema));
    let Block::Section(intro) = &with_publication.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name.as_deref(), Some("part"));

    let mut without_schema = nested_content();
    assert!(!hierarchy::apply_content_hierarchy(&mut without_schema));
    let Block::Section(intro) = &without_schema.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name, None);
    assert_eq!(intro.label, None);
}

#[test]
fn applies_hierarchy_to_publication_article_bodies() {
    let mut schema_level_1 = level("section");
    schema_level_1.prefix = Some("§ ".to_string());
    let schema = make_schema(vec![schema_level_1, level("subsection")]);

    let mut content = make_content(vec![]);
    content.publication = Some(Publication {
        title: "Journal".to_string(),
        issn: None,
        languages: None,
        hierarchy: None,
        volumes: Some(vec![Volume {
            number: 1,
            issues: Some(vec![Issue {
                sections: Some(vec![PublicationSection {
                    kind: "article".to_string(),
                    title: "Articles".to_string(),
                    articles: Some(vec![Article {
                        id: "art-1".to_string(),
                        kind: None,
                        lang: None,
                        title: None,
                        subtitle: None,
                        kicker: None,
                        byline: None,
                        abstract_text: None,
                        keywords: None,
                        doi: None,
                        page_range: None,
                        license: None,
                        body: Some(vec![section(
                            "art-sec",
                            1,
                            "Intro",
                            vec![section("art-sub", 2, "Scope", vec![])],
                        )]),
                        references: None,
                        extra: serde_json::Map::new(),
                    }]),
                    extra: serde_json::Map::new(),
                }]),
                ..Issue::default()
            }]),
            extra: serde_json::Map::new(),
        }]),
        extra: serde_json::Map::new(),
    });
    hierarchy::apply_to_content(&mut content, &schema);

    let article = &content
        .publication
        .as_ref()
        .unwrap()
        .volumes
        .as_ref()
        .unwrap()[0]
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
    let Block::Section(first) = &body[0] else {
        panic!("expected article section");
    };
    assert_eq!(first.level_name.as_deref(), Some("section"));
    assert_eq!(first.index, Some(1));
    assert_eq!(first.label.as_deref(), Some("§ 1"));
    let Block::Section(sub) = &first.blocks[0] else {
        panic!("expected nested article section");
    };
    assert_eq!(sub.level_name.as_deref(), Some("subsection"));
    assert_eq!(sub.label.as_deref(), Some("1.1"));
}

#[test]
fn numbering_styles_cover_decimal_chinese_roman_alpha_none_and_structured() {
    let mut default = level("x");
    default.prefix = Some("第".to_string());
    default.suffix = Some("章".to_string());
    assert_eq!(
        hierarchy::format_label(&default, &[2, 1, 3]).as_deref(),
        Some("第2.1.3章")
    );

    let decimal = HierarchyLevel {
        numbering: Some(Numbering::Text("decimal".to_string())),
        ..level("x")
    };
    assert_eq!(
        hierarchy::format_label(&decimal, &[2, 1]).as_deref(),
        Some("2.1")
    );

    let chinese = HierarchyLevel {
        numbering: Some(Numbering::Text("cjk".to_string())),
        ..level("x")
    };
    assert_eq!(
        hierarchy::format_label(&chinese, &[2, 1, 3]).as_deref(),
        Some("二.一.三")
    );

    let structured = HierarchyLevel {
        numbering: Some(Numbering::Structured(
            json!({"style": "chinese", "sep": "·"})
                .as_object()
                .expect("object")
                .clone(),
        )),
        ..level("x")
    };
    assert_eq!(
        hierarchy::format_label(&structured, &[10, 2]).as_deref(),
        Some("十·二")
    );

    let roman = HierarchyLevel {
        numbering: Some(Numbering::Text("lower-roman".to_string())),
        ..level("x")
    };
    assert_eq!(
        hierarchy::format_label(&roman, &[2, 1]).as_deref(),
        Some("ii.i")
    );

    let alpha = HierarchyLevel {
        numbering: Some(Numbering::Text("upper-alpha".to_string())),
        ..level("x")
    };
    assert_eq!(
        hierarchy::format_label(&alpha, &[2, 1]).as_deref(),
        Some("B.A")
    );

    let none = HierarchyLevel {
        numbering: Some(Numbering::Text("none".to_string())),
        ..level("x")
    };
    assert_eq!(hierarchy::format_label(&none, &[1]), None);
}

#[test]
fn section_beyond_schema_depth_is_handled_gracefully() {
    let mut content = nested_content();
    let schema = make_schema(vec![level("part"), level("chapter")]);
    hierarchy::apply_to_content(&mut content, &schema);

    let Block::Section(intro) = &content.body[0] else {
        panic!("expected section");
    };
    let Block::Section(terms) = &intro.blocks[1] else {
        panic!("expected nested section");
    };
    let Block::Section(detail) = &terms.blocks[0] else {
        panic!("expected third-level section");
    };
    assert_eq!(detail.level_name, None);
    assert_eq!(detail.label, None);
    assert_eq!(detail.index, Some(1));

    // An empty schema leaves all level names untouched but still indexes.
    let mut content = nested_content();
    hierarchy::apply_to_content(&mut content, &make_schema(vec![]));
    let Block::Section(intro) = &content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name, None);
    assert_eq!(intro.label, None);
    assert_eq!(intro.index, Some(1));
}

// ---------------------------------------------------------------------------
// Rendering under two different hierarchy schemas
// ---------------------------------------------------------------------------

fn cham_schema() -> HierarchySchema {
    let mut bu = level("部");
    bu.numbering = Some(Numbering::Text("chinese".to_string()));
    let mut juan = level("卷");
    juan.numbering = Some(Numbering::Text("chinese".to_string()));
    make_schema(vec![bu, juan])
}

fn journal_schema() -> HierarchySchema {
    let mut volume = level("volume");
    volume.label = Some("Volume".to_string());
    volume.numbering = Some(Numbering::Text("upper-roman".to_string()));
    volume.prefix = Some("Volume ".to_string());
    let mut article = level("article");
    article.label = Some("Article".to_string());
    article.prefix = Some("Article ".to_string());
    article.suffix = Some(".".to_string());
    make_schema(vec![volume, article])
}

fn two_level_content() -> Content {
    make_content(vec![section(
        "foundations",
        1,
        "Foundations",
        vec![section("core", 2, "Core", vec![para("p-core", "Body.")])],
    )])
}

#[test]
fn same_content_renders_under_two_different_hierarchy_schemas() {
    let mut cham = two_level_content();
    hierarchy::apply_to_content(&mut cham, &cham_schema());
    let mut journal = two_level_content();
    hierarchy::apply_to_content(&mut journal, &journal_schema());

    let cham_html = render_reflowable_html(&cham);
    assert!(cham_html.contains("data-level-name=\"部\""));
    assert!(cham_html.contains("data-label=\"一\""));
    assert!(cham_html.contains("<h1>一 Foundations</h1>"));
    assert!(cham_html.contains("data-level-name=\"卷\""));
    assert!(cham_html.contains("data-label=\"一.一\""));
    assert!(cham_html.contains("<h2>一.一 Core</h2>"));
    assert!(cham_html.contains("<a href=\"#foundations\">一 Foundations</a>"));

    let journal_html = render_reflowable_html(&journal);
    assert!(journal_html.contains("data-level-name=\"volume\""));
    assert!(journal_html.contains("data-label=\"Volume I\""));
    assert!(journal_html.contains("<h1>Volume I Foundations</h1>"));
    assert!(journal_html.contains("data-level-name=\"article\""));
    assert!(journal_html.contains("data-label=\"Article 1.1.\""));
    assert!(journal_html.contains("<h2>Article 1.1. Core</h2>"));
    assert!(journal_html.contains("<a href=\"#foundations\">Volume I Foundations</a>"));

    assert_ne!(cham_html, journal_html);

    // The EPUB body and navigation carry the same schema-driven text.
    let cham_epub = render_epub(&cham).expect("cham epub");
    let journal_epub = render_epub(&journal).expect("journal epub");
    assert_ne!(cham_epub, journal_epub);
    let cham_epub_text = String::from_utf8_lossy(&cham_epub);
    assert!(cham_epub_text.contains("data-level-name=\"部\""));
    assert!(cham_epub_text.contains("content.xhtml#core"));
    let journal_epub_text = String::from_utf8_lossy(&journal_epub);
    assert!(journal_epub_text.contains("data-level-name=\"volume\""));
    assert!(journal_epub_text.contains("Volume I Foundations"));
}

#[test]
fn toc_and_epub_nav_respect_toc_false() {
    let mut level_1 = level("part");
    level_1.toc = Some(true);
    let mut level_2 = level("chapter");
    level_2.toc = Some(false);
    let schema = make_schema(vec![level_1, level_2]);

    let mut content = make_content(vec![
        section(
            "part-a",
            1,
            "Part A",
            vec![section("chap-a", 2, "Chapter A", vec![])],
        ),
        section("part-b", 1, "Part B", vec![]),
    ]);
    hierarchy::apply_to_content(&mut content, &schema);

    let html = render_reflowable_html(&content);
    let nav = nav_html(&html);
    assert!(nav.contains("Part A"));
    assert!(nav.contains("Part B"));
    assert!(
        !nav.contains("Chapter A"),
        "toc: false level omitted: {nav}"
    );
    // The body still renders the chapter heading.
    assert!(html.contains("data-level-name=\"chapter\""));
    assert!(html.contains("<h2>1.1 Chapter A</h2>"));

    let epub = render_epub(&content).expect("epub");
    let epub_text = String::from_utf8_lossy(&epub);
    assert!(epub_text.contains("content.xhtml#part-a"));
    assert!(epub_text.contains("content.xhtml#part-b"));
    assert!(!epub_text.contains("content.xhtml#chap-a"));
}

#[test]
fn heading_label_is_not_duplicated_when_title_already_has_it() {
    // Pre-existing label and title where the title equals the label (CHAM
    // style): rendered headings and TOC entries show it once.
    let content = make_content(vec![Block::Section(Section {
        id: "juan-1".to_string(),
        level: 1,
        level_name: Some("卷".to_string()),
        index: Some(1),
        label: Some("卷一".to_string()),
        title: vec![text("卷一")],
        blocks: vec![],
    })]);
    let html = render_reflowable_html(&content);
    assert!(html.contains("<h1>卷一</h1>"));
    assert!(!html.contains("<h1>卷一 卷一</h1>"));
    let nav = nav_html(&html);
    assert!(nav.contains(">卷一</a>"));
    assert_eq!(nav.matches("卷一").count(), 1);

    // A title that starts with the schema-derived label is also left alone.
    let mut level = level("juan");
    level.prefix = Some("卷".to_string());
    let mut content = make_content(vec![section("juan-1", 1, "Scope", vec![])]);
    hierarchy::apply_to_content(&mut content, &make_schema(vec![level]));
    let Block::Section(section) = &mut content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(section.label.as_deref(), Some("卷1"));
    section.title = vec![text("卷1 Scope")];

    let html = render_reflowable_html(&content);
    assert!(html.contains("<h1>卷1 Scope</h1>"));
    assert!(!html.contains("<h1>卷1 卷1 Scope</h1>"));
    let nav = nav_html(&html);
    assert!(nav.contains(">卷1 Scope</a>"));
    assert_eq!(nav.matches("卷1 Scope").count(), 1);
}

// ---------------------------------------------------------------------------
// Runtime model / flow builder / pipeline
// ---------------------------------------------------------------------------

fn runtime_document() -> Document {
    let intro = RuntimeSection::new()
        .with_title("Introduction")
        .with_level(1)
        .with_children(vec![
            Node::Section(RuntimeSection::new().with_title("Scope").with_level(2)),
            Node::Section(
                RuntimeSection::new()
                    .with_title("Terms")
                    .with_level(2)
                    .with_number("9.9"),
            ),
        ]);
    let methods = RuntimeSection::new().with_title("Methods").with_level(1);
    Document {
        sections: vec![intro, methods],
        preface: vec![RuntimeSection::new()
            .with_title("Foreword")
            .with_level(1)
            .with_number("P")],
        ..Document::default()
    }
}

#[test]
fn apply_to_document_sets_runtime_section_numbers() {
    let mut level_1 = level("part");
    level_1.prefix = Some("Part ".to_string());
    let mut level_2 = level("chapter");
    level_2.suffix = Some(".".to_string());
    let schema = make_schema(vec![level_1, level_2]);

    let mut document = runtime_document();
    hierarchy::apply_to_document(&mut document, &schema);

    assert_eq!(document.sections[0].number.as_deref(), Some("Part 1"));
    let Node::Section(scope) = &document.sections[0].children[0] else {
        panic!("expected nested section");
    };
    assert_eq!(scope.number.as_deref(), Some("1.1."));
    let Node::Section(terms) = &document.sections[0].children[1] else {
        panic!("expected nested section");
    };
    assert_eq!(terms.number.as_deref(), Some("1.2."));
    assert_eq!(document.sections[1].number.as_deref(), Some("Part 2"));
    // Front matter is left untouched.
    assert_eq!(document.preface[0].number.as_deref(), Some("P"));
}

#[test]
fn flow_builder_headings_come_from_layout_spec_hierarchy() {
    let path = fixture_path("sample", "layout_spec.yml");
    let base_spec =
        FlavorLoader::load(path.to_str().expect("utf-8 path")).expect("sample layout spec loads");

    let mut level_1 = level("part");
    level_1.prefix = Some("Part ".to_string());
    let mut level_2 = level("chapter");
    level_2.suffix = Some(".".to_string());
    let schema_a = make_schema(vec![level_1, level_2]);

    let mut level_1 = level("部");
    level_1.numbering = Some(Numbering::Text("chinese".to_string()));
    let mut level_2 = level("卷");
    level_2.numbering = Some(Numbering::Text("chinese".to_string()));
    let schema_b = make_schema(vec![level_1, level_2]);

    let document = runtime_document();
    let rules = "page_sequences:\n  - role: body\n";

    let builder_a = GenericFlowBuilder::from_yaml(
        base_spec.clone().with_hierarchy(Some(schema_a)),
        rules,
        None,
    )
    .expect("builder a");
    let flowables_a = builder_a.build(&document);
    let headings_a: Vec<String> = flowables_a
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Heading(heading) => Some(heading.full_text()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headings_a,
        vec![
            "Part 1 Introduction",
            "1.1. Scope",
            "1.2. Terms",
            "Part 2 Methods"
        ]
    );
    // Building does not mutate the caller's document.
    assert_eq!(document.sections[0].number, None);

    let builder_b =
        GenericFlowBuilder::from_yaml(base_spec.with_hierarchy(Some(schema_b)), rules, None)
            .expect("builder b");
    let flowables_b = builder_b.build(&document);
    let headings_b: Vec<String> = flowables_b
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Heading(heading) => Some(heading.full_text()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headings_b,
        vec![
            "一 Introduction",
            "一.一 Scope",
            "一.二 Terms",
            "二 Methods"
        ]
    );
    assert_ne!(headings_a, headings_b);
}

fn hierarchy_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Hierarchy test</title>
    <docidentifier>TEST 1</docidentifier>
  </bibdata>
  <sections>
    <clause id="c1">
      <fmt-title depth="1"><semx element="title">Introduction</semx></fmt-title>
      <p>First clause.</p>
      <clause id="c1-1">
        <fmt-title depth="2"><semx element="title">Scope</semx></fmt-title>
        <p>Nested clause.</p>
      </clause>
    </clause>
  </sections>
</doc>
"#
}

#[test]
fn pipeline_layout_spec_hierarchy_changes_psm_headings() {
    let mut level_1 = level("part");
    level_1.prefix = Some("Part ".to_string());
    let mut level_2 = level("chapter");
    level_2.suffix = Some(".".to_string());
    let schema_a = make_schema(vec![level_1, level_2]);

    let mut level_1 = level("volume");
    level_1.numbering = Some(Numbering::Text("chinese".to_string()));
    let mut level_2 = level("section");
    level_2.numbering = Some(Numbering::Text("none".to_string()));
    let schema_b = make_schema(vec![level_1, level_2]);

    let mut pipeline = ConfigDrivenPipeline::new(fixture_dir("sample")).expect("pipeline");
    pipeline.layout_spec.hierarchy = Some(schema_a);
    let outcome_a = pipeline
        .layout_with_resolution(hierarchy_xml(), &Metadata::new())
        .expect("layout a");
    let entries_a: Vec<(Option<String>, String)> = outcome_a
        .context
        .heading_entries
        .iter()
        .map(|entry| (entry.number.clone(), entry.title.clone()))
        .collect();
    assert_eq!(
        entries_a,
        vec![
            (Some("Part 1".to_string()), "Introduction".to_string()),
            (Some("1.1.".to_string()), "Scope".to_string()),
        ]
    );
    let text_a = document_text(&outcome_a.document);
    assert!(text_a.contains("Part 1 Introduction"));
    assert!(text_a.contains("1.1. Scope"));

    pipeline.layout_spec.hierarchy = Some(schema_b);
    let outcome_b = pipeline
        .layout_with_resolution(hierarchy_xml(), &Metadata::new())
        .expect("layout b");
    let entries_b: Vec<(Option<String>, String)> = outcome_b
        .context
        .heading_entries
        .iter()
        .map(|entry| (entry.number.clone(), entry.title.clone()))
        .collect();
    assert_eq!(
        entries_b,
        vec![
            (Some("一".to_string()), "Introduction".to_string()),
            (None, "Scope".to_string()),
        ]
    );
    let text_b = document_text(&outcome_b.document);
    assert!(text_b.contains("一 Introduction"));
    assert!(!text_b.contains("Part 1 Introduction"));
    assert_ne!(text_a, text_b);
}

fn hierarchy_xml_with_preface() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Hierarchy test</title>
    <docidentifier>TEST 1</docidentifier>
  </bibdata>
  <preface>
    <clause id="pref1">
      <fmt-title depth="1"><semx element="title">Foreword</semx></fmt-title>
      <p>Preface body.</p>
    </clause>
  </preface>
  <sections>
    <clause id="c1">
      <fmt-title depth="1"><semx element="title">Introduction</semx></fmt-title>
      <p>First clause.</p>
      <clause id="c1-1">
        <fmt-title depth="2"><semx element="title">Scope</semx></fmt-title>
        <p>Nested clause.</p>
      </clause>
    </clause>
  </sections>
</doc>
"#
}

#[test]
fn psm_toc_omits_toc_false_levels() {
    let mut level_1 = level("part");
    level_1.toc = Some(true);
    let mut level_2 = level("chapter");
    level_2.toc = Some(false);
    let schema = make_schema(vec![level_1, level_2]);

    let mut pipeline = ConfigDrivenPipeline::new(fixture_dir("sample")).expect("pipeline");
    pipeline.layout_spec.hierarchy = Some(schema);
    let psm = pipeline
        .layout_psm(hierarchy_xml_with_preface(), &Metadata::new())
        .expect("psm");
    let text = document_text(&psm);
    // Level 1 appears in the ToC and as the body heading.
    assert_eq!(text.matches("Introduction").count(), 2, "{text}");
    // Level 2 is omitted from the ToC but still rendered in the body heading.
    assert_eq!(text.matches("Scope").count(), 1, "{text}");
    assert!(!text.contains("1.1."), "{text}");
}

#[test]
fn facade_content_from_xml_applies_layout_spec_hierarchy() {
    let mut level_1 = level("part");
    level_1.prefix = Some("Part ".to_string());
    let mut level_2 = level("chapter");
    level_2.suffix = Some(".".to_string());
    let schema = make_schema(vec![level_1, level_2]);

    let mut pipeline = ConfigDrivenPipeline::new(fixture_dir("sample")).expect("pipeline");
    pipeline.layout_spec.hierarchy = Some(schema.clone());

    let content =
        arrolio::facade::content_from_xml(hierarchy_xml(), &pipeline).expect("content from xml");
    assert_eq!(content.hierarchy.as_ref(), Some(&schema));
    let Block::Section(intro) = &content.body[0] else {
        panic!("expected section");
    };
    assert_eq!(intro.level_name.as_deref(), Some("part"));
    assert_eq!(intro.index, Some(1));
    assert_eq!(intro.label.as_deref(), Some("Part 1"));
    let scope = intro
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Section(section) => Some(section),
            _ => None,
        })
        .expect("expected nested section");
    assert_eq!(scope.level_name.as_deref(), Some("chapter"));
    assert_eq!(scope.label.as_deref(), Some("1.1."));

    let html = render_reflowable_html(&content);
    assert!(html.contains("data-level-name=\"part\""));
    assert!(html.contains("<h1>Part 1 Introduction</h1>"));
    assert!(html.contains("<h2>1.1. Scope</h2>"));
}

// ---------------------------------------------------------------------------
// LayoutSpec hierarchy schema round-trips
// ---------------------------------------------------------------------------

#[test]
fn flavor_layout_spec_loads_hierarchy_from_yaml() {
    let yaml = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
styles:
  body:
    font_name: Helvetica
hierarchy:
  levels:
    - name: part
      label: Part
      numbering:
        style: chinese
        sep: \"·\"
      prefix: \"第\"
      suffix: \"部\"
      toc: false
      page_template: cover
      style: heading
    - name: section
      numbering: decimal
";
    let spec = FlavorLoader::load_yaml(yaml).expect("layout spec loads");
    let hierarchy = spec.hierarchy.as_ref().expect("hierarchy loaded");
    assert_eq!(hierarchy.levels.len(), 2);
    assert_eq!(hierarchy.levels[0].name, "part");
    assert_eq!(hierarchy.levels[0].label.as_deref(), Some("Part"));
    assert_eq!(hierarchy.levels[0].prefix.as_deref(), Some("第"));
    assert_eq!(hierarchy.levels[0].suffix.as_deref(), Some("部"));
    assert_eq!(hierarchy.levels[0].toc, Some(false));
    assert_eq!(hierarchy.levels[0].page_template.as_deref(), Some("cover"));
    assert_eq!(hierarchy.levels[0].style.as_deref(), Some("heading"));
    assert!(matches!(
        hierarchy.levels[0].numbering,
        Some(Numbering::Structured(_))
    ));
    assert_eq!(
        hierarchy.levels[1].numbering,
        Some(Numbering::Text("decimal".to_string()))
    );

    let shorthand = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
styles:
  body:
    font_name: Helvetica
hierarchy:
  - volume
  - issue
";
    let spec = FlavorLoader::load_yaml(shorthand).expect("shorthand hierarchy loads");
    let names: Vec<&str> = spec
        .hierarchy
        .as_ref()
        .expect("hierarchy")
        .levels
        .iter()
        .map(|level| level.name.as_str())
        .collect();
    assert_eq!(names, vec!["volume", "issue"]);

    let invalid = "\
default_page_template: body
page_templates:
  body:
    page_size: A4
styles:
  body:
    font_name: Helvetica
hierarchy:
  levels:
    - name: \"\"
";
    assert!(FlavorLoader::load_yaml(invalid).is_err());
}

#[test]
fn layoutspec_hierarchy_json_round_trips_and_validates() {
    let value = json!({
        "schema": "arrolio.layoutspec",
        "schema_version": "0.1.0",
        "page_masters": {
            "body": {
                "size": "A4",
                "margins": 72,
                "regions": {"body": {"name": "body", "side": "body"}}
            }
        },
        "hierarchy": {
            "levels": [
                {
                    "name": "volume",
                    "label": "Volume",
                    "numbering": "upper-roman",
                    "prefix": "Vol. ",
                    "suffix": ".",
                    "toc": true,
                    "page_template": "cover",
                    "style": "heading"
                },
                {
                    "name": "article",
                    "numbering": {"style": "chinese", "sep": "·"},
                    "toc": false
                }
            ]
        }
    });
    schema::validate("layoutspec", &value).expect("layoutspec with hierarchy validates");

    let spec: SchemaLayoutSpec = serde_json::from_value(value.clone()).expect("deserializes");
    let hierarchy = spec.hierarchy.as_ref().expect("hierarchy");
    assert_eq!(hierarchy.levels[0].name, "volume");
    assert_eq!(hierarchy.levels[0].prefix.as_deref(), Some("Vol. "));
    assert_eq!(hierarchy.levels[0].toc, Some(true));
    assert_eq!(
        hierarchy.levels[0].numbering,
        Some(Numbering::Text("upper-roman".to_string()))
    );
    assert_eq!(
        hierarchy::format_label(&hierarchy.levels[1], &[2, 1]).as_deref(),
        Some("二·一")
    );

    let serialized = serde_json::to_value(&spec).expect("serializes");
    assert_eq!(serialized["hierarchy"], value["hierarchy"]);
    schema::validate("layoutspec", &serialized).expect("serialized spec validates");
    let reparsed: SchemaLayoutSpec = serde_json::from_value(serialized).expect("re-deserializes");
    assert_eq!(reparsed, spec);
}
