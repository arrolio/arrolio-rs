#[path = "common/schema.rs"]
mod schema;

use serde_json::{json, Value};

use arrolio::cham_adapter::{convert, convert_with_registry, from_slice, from_str};
use arrolio::common::ImageRef;
use arrolio::content::{
    AnnotationNature, AnnotationRole, Block, Content, Genre, Headword, Inline, NodeRefTarget,
    Payload, Target, TextInline, ValueOrInlines,
};
use arrolio::diagnostics::{DiagnosticSource, DiagnosticStage, Severity};
use arrolio::error::ModelError;
use arrolio::registry::{AnnotationKindRegistry, AnnotationKindSpec};

fn convert_valid(value: &Value) -> Content {
    let content = convert(value).expect("CHAM JSON converts");
    content.validate_envelope().expect("content envelope valid");
    let json = serde_json::to_value(&content).expect("content serializes");
    if let Err(error) = schema::validate("content", &json) {
        panic!(
            "content does not validate against content.schema.json: {error}\n{}",
            serde_json::to_string_pretty(&json).unwrap()
        );
    }
    content
}

fn plain_text(text: &str) -> Vec<Inline> {
    vec![Inline::Text(TextInline {
        text: text.to_string(),
    })]
}

#[test]
fn converts_poetry_metadata_markers_layers_and_hierarchy() {
    let input = json!({
        "meta": {
            "type": "primary",
            "id": 1,
            "title": "垓下歌",
            "contributors": [
                { "ref": "A001", "role": "author" },
                { "ref": "C040", "role": "annotator", "title": "顏師古" }
            ],
            "date": { "dynasty": "秦末", "circa": true },
            "genre": "poetry",
            "hierarchy": [{ "level": "篇", "index": 1, "label": "垓下歌" }]
        },
        "textBlocks": [
            { "sectionIndex": 0, "text": "力拔山兮氣蓋世" },
            { "sectionIndex": 0, "text": "時不利兮騅不逝" },
            { "sectionIndex": 0, "text": "騅不逝兮可奈何" },
            { "sectionIndex": 1, "text": "虞兮虞兮奈若何" }
        ],
        "markers": {
            "1": { "id": 1, "blockIndex": 1, "offset": 4, "length": 1, "text": "騅" }
        },
        "sections": [
            {
                "name": "注釋",
                "meta": {
                    "contributor": "C040",
                    "role": "annotator",
                    "dynasty": "唐",
                    "era": "開元",
                    "era_year": 15,
                    "iso": 727,
                    "nature": "gu"
                },
                "entries": [
                    {
                        "target": { "type": "marker", "markerId": 1 },
                        "kind": "meaning",
                        "headword": "騅",
                        "value": "項羽的馬名"
                    },
                    {
                        "target": "@title",
                        "kind": "pron",
                        "params": { "type": "hom", "lang": "yue" },
                        "headword": "垓",
                        "value": "該"
                    },
                    {
                        "target": "@full",
                        "kind": "commentary",
                        "value": "全詩詠嘆"
                    }
                ]
            }
        ]
    });
    let content = convert_valid(&input);

    // Document metadata.
    assert_eq!(content.meta.id.as_deref(), Some("cham-1"));
    assert_eq!(content.meta.title.as_deref(), Some("垓下歌"));
    assert_eq!(content.meta.genre, Some(Genre::Poetry));
    let contributors = content.meta.contributors.as_ref().expect("contributors");
    assert_eq!(contributors.len(), 2);
    assert_eq!(contributors[0].reference, "A001");
    assert_eq!(contributors[0].role.as_deref(), Some("author"));
    assert_eq!(contributors[1].reference, "C040");
    assert_eq!(contributors[1].extra.get("title"), Some(&json!("顏師古")));
    assert_eq!(
        content.meta.extra.get("date"),
        Some(&json!({ "dynasty": "秦末", "circa": true }))
    );
    assert!(content.meta.extra.contains_key("hierarchy"));

    // Hierarchy schema derived from the piece's hierarchy position.
    let hierarchy = content.hierarchy.as_ref().expect("hierarchy schema");
    assert_eq!(hierarchy.levels.len(), 1);
    assert_eq!(hierarchy.levels[0].name, "篇");

    // Body: one hierarchy Section wrapping two Stanzas of VerseLines.
    assert_eq!(content.body.len(), 1);
    let Block::Section(section) = &content.body[0] else {
        panic!("expected section block, got {:?}", content.body[0]);
    };
    assert_eq!(section.id, "sec-1");
    assert_eq!(section.level, 1);
    assert_eq!(section.level_name.as_deref(), Some("篇"));
    assert_eq!(section.index, Some(1));
    assert_eq!(section.label.as_deref(), Some("垓下歌"));
    assert_eq!(section.title, plain_text("垓下歌"));
    assert_eq!(section.blocks.len(), 2);
    let Block::Stanza(first_stanza) = &section.blocks[0] else {
        panic!("expected stanza, got {:?}", section.blocks[0]);
    };
    assert_eq!(first_stanza.id, "stanza-1");
    assert_eq!(first_stanza.blocks.len(), 3);
    let Block::VerseLine(second_line) = &first_stanza.blocks[1] else {
        panic!("expected verse line");
    };
    assert_eq!(second_line.id, "v-1");
    assert_eq!(second_line.inlines, plain_text("時不利兮騅不逝"));
    let Block::Stanza(second_stanza) = &section.blocks[1] else {
        panic!("expected second stanza");
    };
    assert_eq!(second_stanza.id, "stanza-2");
    assert_eq!(second_stanza.blocks.len(), 1);

    // Annotations: marker resolved on the marker-stripped verse text; kinds
    // get display order from the registry; layered with section metadata.
    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 3);
    assert_eq!(annotations[0].id, "ann-1");
    assert_eq!(annotations[0].kind, "meaning");
    assert_eq!(
        annotations[0].target,
        Target::CharRange {
            node: "v-1".to_string(),
            start: 4,
            end: 5,
            marker_id: Some(1)
        }
    );
    assert_eq!(
        annotations[0].headword,
        Some(Headword::Text("騅".to_string()))
    );
    assert_eq!(
        annotations[0].value,
        Some(ValueOrInlines::Text("項羽的馬名".to_string()))
    );
    assert_eq!(annotations[0].layer.as_deref(), Some("layer-1"));
    assert_eq!(annotations[0].contributor.as_deref(), Some("C040"));
    assert_eq!(annotations[0].order, Some(1));
    assert_eq!(annotations[0].display_order, Some(5));
    assert_eq!(
        annotations[1].target,
        Target::NodeRef {
            target: NodeRefTarget::Title
        }
    );
    assert_eq!(annotations[1].kind, "pron");
    assert_eq!(annotations[1].display_order, Some(1));
    assert_eq!(
        annotations[1]
            .params
            .as_ref()
            .and_then(|params| params.get("lang"))
            .map(String::as_str),
        Some("yue")
    );
    assert_eq!(
        annotations[2].target,
        Target::NodeRef {
            target: NodeRefTarget::Full
        }
    );
    assert_eq!(annotations[2].display_order, Some(8));
    assert_eq!(annotations[2].order, Some(3));

    // Layer converted from the annotation section metadata; classical
    // nature `gu` maps to the general `commentary` nature and the raw value
    // is preserved in resources.registry.
    let layers = content.annotation_layers.as_ref().expect("layers");
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].id, "layer-1");
    assert_eq!(layers[0].title, "注釋");
    assert_eq!(layers[0].contributor.as_deref(), Some("C040"));
    assert_eq!(layers[0].role, Some(AnnotationRole::Annotator));
    assert_eq!(layers[0].dynasty.as_deref(), Some("唐"));
    assert_eq!(layers[0].era.as_deref(), Some("開元"));
    assert_eq!(layers[0].era_year.as_deref(), Some("15"));
    assert_eq!(layers[0].iso.as_deref(), Some("727"));
    assert_eq!(layers[0].nature, Some(AnnotationNature::Commentary));

    let registry = content
        .resources
        .as_ref()
        .and_then(|resources| resources.registry.as_ref())
        .expect("resources registry");
    assert_eq!(registry["layers"]["layer-1"]["nature"], json!("gu"));
    assert_eq!(registry["layers"]["layer-1"]["role"], json!("annotator"));
    assert_eq!(registry["contributors"]["C040"]["ref"], json!("C040"));
    assert!(content.diagnostics.is_none());
}

#[test]
fn maps_prose_hierarchy_and_nested_text_sections() {
    let input = json!({
        "hierarchy": ["卷"],
        "lang": "zh-Hant",
        "primary": {
            "meta": { "type": "primary", "id": "laozi-1", "title": "老子", "genre": "prose" },
            "textBlocks": [
                { "sectionIndex": 0, "text": "道可道", "textSectionIndex": 0 },
                { "sectionIndex": 0, "text": "非常道", "textSectionIndex": 1 },
                { "sectionIndex": 0, "text": "名可名", "textSectionIndex": 2 },
                { "sectionIndex": 1, "text": "非常名" }
            ],
            "textSections": [
                { "level": "卷", "label": "卷一", "index": 1, "startBlock": 0, "endBlock": 4 },
                { "level": "篇", "label": "第一篇", "index": 1, "startBlock": 1, "endBlock": 2 },
                { "level": "篇", "label": "第二篇", "index": 2, "startBlock": 2, "endBlock": 4 }
            ],
            "sections": []
        }
    });
    let content = convert_valid(&input);

    assert_eq!(content.meta.lang.as_deref(), Some("zh-Hant"));
    assert_eq!(content.meta.genre, Some(Genre::Prose));
    let hierarchy = content.hierarchy.as_ref().expect("hierarchy schema");
    let names: Vec<&str> = hierarchy
        .levels
        .iter()
        .map(|level| level.name.as_str())
        .collect();
    // Undeclared level "篇" is preserved by appending it to the schema.
    assert_eq!(names, vec!["卷", "篇"]);

    assert_eq!(content.body.len(), 1);
    let Block::Section(volume) = &content.body[0] else {
        panic!("expected outer section");
    };
    assert_eq!(volume.id, "sec-1");
    assert_eq!(volume.level, 1);
    assert_eq!(volume.level_name.as_deref(), Some("卷"));
    assert_eq!(volume.index, Some(1));
    assert_eq!(volume.label.as_deref(), Some("卷一"));
    assert_eq!(volume.title, plain_text("卷一"));
    assert_eq!(volume.blocks.len(), 3);

    // Block 0 is a direct child of 卷; blocks 1..3 nest in the 篇 sections.
    let Block::TextBlock(first) = &volume.blocks[0] else {
        panic!("expected first text block, got {:?}", volume.blocks[0]);
    };
    assert_eq!(first.id, "tb-0");
    assert_eq!(first.inlines, plain_text("道可道"));

    let Block::Section(first_chapter) = &volume.blocks[1] else {
        panic!("expected first chapter section");
    };
    assert_eq!(first_chapter.id, "sec-2");
    assert_eq!(first_chapter.level, 2);
    assert_eq!(first_chapter.level_name.as_deref(), Some("篇"));
    assert_eq!(first_chapter.index, Some(1));
    assert_eq!(first_chapter.title, plain_text("第一篇"));
    assert_eq!(first_chapter.blocks.len(), 1);
    let Block::TextBlock(chapter_block) = &first_chapter.blocks[0] else {
        panic!("expected chapter text block");
    };
    assert_eq!(chapter_block.id, "tb-1");

    let Block::Section(second_chapter) = &volume.blocks[2] else {
        panic!("expected second chapter section");
    };
    assert_eq!(second_chapter.id, "sec-3");
    assert_eq!(second_chapter.index, Some(2));
    assert_eq!(second_chapter.title, plain_text("第二篇"));
    assert_eq!(second_chapter.blocks.len(), 2);
    let Block::TextBlock(second_block) = &second_chapter.blocks[0] else {
        panic!("expected second chapter text block");
    };
    assert_eq!(second_block.id, "tb-2");
    let Block::TextBlock(third_block) = &second_chapter.blocks[1] else {
        panic!("expected range-assigned text block");
    };
    assert_eq!(third_block.id, "tb-3");
    assert_eq!(third_block.inlines, plain_text("非常名"));
}

#[test]
fn maps_all_eight_target_syntaxes_and_unknown_kinds() {
    let input = json!({
        "meta": {
            "type": "primary",
            "id": "jingyesi",
            "title": "靜夜思",
            "genre": "prose"
        },
        "textBlocks": [
            { "sectionIndex": 0, "text": "床前明月光" },
            { "sectionIndex": 0, "text": "疑是地上霜" },
            { "sectionIndex": 0, "text": "舉頭望明月" }
        ],
        "markers": {
            "1": { "id": 1, "blockIndex": 0, "offset": 2, "length": 2 }
        },
        "sections": [
            {
                "name": "注釋",
                "entries": [
                    { "target": "{1}", "kind": "meaning", "value": "moon" },
                    { "target": "@title", "kind": "commentary", "value": "t" },
                    { "target": "@full", "kind": "commentary", "value": "f" },
                    { "target": "@verse:1:0-2", "kind": "meaning", "value": "v" },
                    { "target": "@position:2:1", "kind": "meaning", "value": "p" },
                    { "target": "@v:3", "kind": "meaning", "value": "all" },
                    { "target": "@[明月]", "kind": "allusion", "value": "q" },
                    { "target": "@2[明月]", "kind": "allusion", "value": "qh" },
                    { "target": { "type": "marker", "markerId": 1 }, "kind": "meaning", "value": "tm" },
                    { "target": { "type": "verse", "line": 1, "char": 0, "end": 2 }, "kind": "meaning", "value": "tv" },
                    { "target": { "type": "verse-all", "line": 3 }, "kind": "meaning", "value": "ta" },
                    { "target": { "type": "text", "quote": "明月", "verseHint": 2 }, "kind": "allusion", "value": "tq" },
                    { "target": { "type": "title" }, "kind": "commentary", "value": "tt" },
                    { "target": { "type": "full" }, "kind": "commentary", "value": "tf" },
                    {
                        "target": "@title",
                        "kind": "mystery-gloss",
                        "params": { "note": "x" },
                        "headword": "頭",
                        "value": "值"
                    }
                ]
            }
        ]
    });
    let content = convert_valid(&input);
    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 15);

    let marker_range = Target::CharRange {
        node: "tb-0".to_string(),
        start: 2,
        end: 4,
        marker_id: Some(1),
    };
    let title = Target::NodeRef {
        target: NodeRefTarget::Title,
    };
    let full = Target::NodeRef {
        target: NodeRefTarget::Full,
    };
    let verse_range = Target::VerseRange {
        line: 1,
        char: Some(0),
        end: Some(2),
        whole: None,
    };
    let position_range = Target::VerseRange {
        line: 2,
        char: Some(1),
        end: None,
        whole: None,
    };
    let whole_verse = Target::VerseRange {
        line: 3,
        char: None,
        end: None,
        whole: Some(true),
    };
    let quote = Target::TextQuote {
        quote: "明月".to_string(),
        verse_hint: None,
    };
    let hinted_quote = Target::TextQuote {
        quote: "明月".to_string(),
        verse_hint: Some(2),
    };

    // The 8 CHAM syntaxes as strings.
    assert_eq!(annotations[0].target, marker_range);
    assert_eq!(annotations[1].target, title);
    assert_eq!(annotations[2].target, full);
    assert_eq!(annotations[3].target, verse_range);
    assert_eq!(annotations[4].target, position_range);
    assert_eq!(annotations[5].target, whole_verse);
    assert_eq!(annotations[6].target, quote);
    assert_eq!(annotations[7].target, hinted_quote);

    // The cham-js typed AnnotationTarget objects map to the same variants.
    assert_eq!(annotations[8].target, marker_range);
    assert_eq!(annotations[9].target, verse_range);
    assert_eq!(annotations[10].target, whole_verse);
    assert_eq!(annotations[11].target, hinted_quote);
    assert_eq!(annotations[12].target, title);
    assert_eq!(annotations[13].target, full);

    // Unknown kinds stay open and round-trip unchanged.
    let unknown = &annotations[14];
    assert_eq!(unknown.kind, "mystery-gloss");
    assert_eq!(unknown.display_order, Some(99));
    assert_eq!(unknown.order, Some(15));
    assert_eq!(unknown.headword, Some(Headword::Text("頭".to_string())));
    assert_eq!(unknown.value, Some(ValueOrInlines::Text("值".to_string())));
    assert_eq!(
        unknown
            .params
            .as_ref()
            .and_then(|params| params.get("note"))
            .map(String::as_str),
        Some("x")
    );

    // Content JSON round-trips through serde unchanged.
    let serialized = serde_json::to_string(&content).expect("serialize content");
    let parsed: Content = serde_json::from_str(&serialized).expect("deserialize content");
    assert_eq!(parsed, content);
}

#[test]
fn converts_multi_part_piece_ordered_by_number() {
    let input = json!({
        "meta": { "type": "primary", "id": "lunyu", "title": "論語選", "genre": "prose" },
        "textBlocks": [],
        "parts": [
            {
                "meta": { "type": "part", "part": 2, "group": "論仁", "title": "論仁二",
                          "source": { "textRef": "lunyu", "relation": "excerpt",
                                      "range": { "chapter": "里仁第四" } } },
                "textBlocks": [{ "sectionIndex": 0, "text": "子曰仁" }],
                "markers": { "1": { "id": 1, "blockIndex": 0, "offset": 2, "length": 1 } },
                "sections": [
                    {
                        "name": "注釋",
                        "meta": { "contributor": "C001", "role": "editor", "nature": "annotation" },
                        "entries": [
                            { "target": "{1}", "kind": "meaning", "value": "仁者愛人" }
                        ]
                    }
                ]
            },
            {
                "meta": { "type": "part", "part": 1, "group": "論仁", "title": "論仁一" },
                "textBlocks": [{ "sectionIndex": 0, "text": "子曰孝" }],
                "markers": {},
                "sections": []
            }
        ]
    });
    let content = convert_valid(&input);
    assert_eq!(content.body.len(), 2);

    let Block::Part(first) = &content.body[0] else {
        panic!("expected first part, got {:?}", content.body[0]);
    };
    assert_eq!(first.id, "part-1");
    assert_eq!(first.number, 1);
    assert_eq!(first.group.as_deref(), Some("論仁"));
    assert_eq!(first.title.as_deref(), Some("論仁一"));
    assert_eq!(first.source, None);
    let first_blocks = first.blocks.as_ref().expect("part blocks");
    assert_eq!(first_blocks.len(), 1);
    let Block::TextBlock(first_text) = &first_blocks[0] else {
        panic!("expected part text block");
    };
    assert_eq!(first_text.id, "part1-tb-0");
    assert_eq!(first_text.inlines, plain_text("子曰孝"));

    let Block::Part(second) = &content.body[1] else {
        panic!("expected second part");
    };
    assert_eq!(second.id, "part-2");
    assert_eq!(second.number, 2);
    assert_eq!(second.title.as_deref(), Some("論仁二"));
    let source = second.source.as_deref().expect("part source");
    assert!(source.contains("\"textRef\":\"lunyu\""));
    assert!(source.contains("\"chapter\":\"里仁第四\""));
    let second_blocks = second.blocks.as_ref().expect("part blocks");
    let Block::TextBlock(second_text) = &second_blocks[0] else {
        panic!("expected part text block");
    };
    assert_eq!(second_text.id, "part2-tb-0");

    // Part annotations use the part's own marker namespace and block ids.
    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 1);
    assert_eq!(
        annotations[0].target,
        Target::CharRange {
            node: "part2-tb-0".to_string(),
            start: 2,
            end: 3,
            marker_id: Some(1)
        }
    );
    assert_eq!(annotations[0].kind, "meaning");
    assert_eq!(annotations[0].display_order, Some(5));
    assert_eq!(annotations[0].layer.as_deref(), Some("layer-1"));
    assert_eq!(annotations[0].contributor.as_deref(), Some("C001"));

    let layers = content.annotation_layers.as_ref().expect("layers");
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].id, "layer-1");
    assert_eq!(layers[0].role, Some(AnnotationRole::Editor));
    assert_eq!(layers[0].nature, Some(AnnotationNature::Annotation));
}

#[test]
fn maps_multi_scholar_secondary_layers_and_contributor_registry() {
    let input = json!({
        "primary": {
            "meta": {
                "type": "primary",
                "id": "laozi-1",
                "title": "第一章",
                "contributors": [{ "ref": "Laozi", "role": "author" }],
                "genre": "prose"
            },
            "textBlocks": [
                { "sectionIndex": 0, "text": "道可道", "textSectionIndex": 0 },
                { "sectionIndex": 0, "text": "非常道", "textSectionIndex": 0 }
            ],
            "markers": {
                "1": { "id": 1, "blockIndex": 0, "offset": 0, "length": 1 }
            },
            "sections": [
                {
                    "id": "primary-notes",
                    "name": "注釋",
                    "meta": { "contributor": "C010", "role": "annotator", "nature": "annotation" },
                    "entries": [
                        { "target": "{1}", "kind": "meaning", "value": "宇宙本源" }
                    ]
                }
            ]
        },
        "secondary": [
            {
                "meta": {
                    "type": "secondary",
                    "base": "text.cham.md",
                    "contributor": "A010",
                    "role": "annotator",
                    "dynasty": "三國（魏）",
                    "nature": "commentary",
                    "label": "王弼註"
                },
                "textBlocks": [],
                "markers": {},
                "sections": [
                    {
                        "name": "注釋",
                        "meta": {},
                        "entries": [
                            { "target": "{1}", "kind": "commentary", "value": "可道之道" }
                        ]
                    }
                ]
            },
            {
                "meta": {
                    "type": "secondary",
                    "base": "text.cham.md",
                    "id": "modern-trans",
                    "contributor": "A050",
                    "role": "translator",
                    "nature": "translation",
                    "label": "白話譯文"
                },
                "textBlocks": [],
                "markers": {},
                "sections": [
                    {
                        "name": "注釋",
                        "meta": {},
                        "entries": [
                            { "target": "{1}", "kind": "translation", "value": "可以說出的道" }
                        ]
                    }
                ]
            }
        ]
    });
    let content = convert_valid(&input);

    // Body comes only from the primary document.
    assert_eq!(content.body.len(), 2);
    let Block::TextBlock(first) = &content.body[0] else {
        panic!("expected text block");
    };
    assert_eq!(first.id, "tb-0");
    assert_eq!(first.inlines, plain_text("道可道"));

    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 3);
    let marker_range = Target::CharRange {
        node: "tb-0".to_string(),
        start: 0,
        end: 1,
        marker_id: Some(1),
    };
    assert_eq!(annotations[0].target, marker_range);
    assert_eq!(annotations[0].layer.as_deref(), Some("primary-notes"));
    assert_eq!(annotations[0].contributor.as_deref(), Some("C010"));
    assert_eq!(annotations[0].display_order, Some(5));

    assert_eq!(annotations[1].target, marker_range);
    assert_eq!(annotations[1].layer.as_deref(), Some("layer-1"));
    assert_eq!(annotations[1].contributor.as_deref(), Some("A010"));
    assert_eq!(annotations[1].display_order, Some(8));

    assert_eq!(annotations[2].target, marker_range);
    assert_eq!(annotations[2].layer.as_deref(), Some("modern-trans"));
    assert_eq!(annotations[2].contributor.as_deref(), Some("A050"));
    assert_eq!(annotations[2].display_order, Some(9));

    let layers = content.annotation_layers.as_ref().expect("layers");
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[0].id, "primary-notes");
    assert_eq!(layers[0].title, "注釋");
    assert_eq!(layers[0].nature, Some(AnnotationNature::Annotation));

    assert_eq!(layers[1].id, "layer-1");
    assert_eq!(layers[1].title, "王弼註");
    assert_eq!(layers[1].contributor.as_deref(), Some("A010"));
    assert_eq!(layers[1].role, Some(AnnotationRole::Annotator));
    assert_eq!(layers[1].dynasty.as_deref(), Some("三國（魏）"));
    assert_eq!(layers[1].nature, Some(AnnotationNature::Commentary));

    assert_eq!(layers[2].id, "modern-trans");
    assert_eq!(layers[2].title, "白話譯文");
    assert_eq!(layers[2].contributor.as_deref(), Some("A050"));
    assert_eq!(layers[2].role, Some(AnnotationRole::Translator));
    assert_eq!(layers[2].nature, Some(AnnotationNature::Translation));

    let registry = content
        .resources
        .as_ref()
        .and_then(|resources| resources.registry.as_ref())
        .expect("resources registry");
    assert_eq!(registry["contributors"]["Laozi"]["ref"], json!("Laozi"));
    assert_eq!(registry["contributors"]["Laozi"]["role"], json!("author"));
    assert_eq!(
        registry["contributors"]["A010"]["dynasty"],
        json!("三國（魏）")
    );
    assert_eq!(
        registry["contributors"]["A050"]["role"],
        json!("translator")
    );
    assert_eq!(registry["layers"]["layer-1"]["nature"], json!("commentary"));
    assert_eq!(
        registry["layers"]["modern-trans"]["nature"],
        json!("translation")
    );
}

#[test]
fn maps_registry_kinds_to_display_order_and_skqs_variant_payload() {
    let registry = AnnotationKindRegistry::builtin();
    let mut entries = Vec::new();
    for (kind, _spec) in registry.kinds() {
        let mut entry = json!({
            "target": "@title",
            "kind": kind,
            "value": format!("value for {kind}")
        });
        if kind == "skqs-variant" {
            entry["params"] = json!({ "image": "skqs/glyph.svg", "unicode": "U+8F38" });
            entry["headword"] = json!("輸");
        }
        entries.push(entry);
    }
    entries.push(json!({ "target": "@title", "kind": "custom-unknown", "value": "unknown" }));
    let input = json!({
        "meta": { "type": "primary", "id": "kinds", "title": "種類", "genre": "prose" },
        "sections": [{ "name": "注釋", "entries": entries }]
    });
    let content = convert_valid(&input);
    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), registry.kinds().count() + 1);
    for (index, (kind, spec)) in registry.kinds().enumerate() {
        assert_eq!(annotations[index].kind, *kind);
        assert_eq!(
            annotations[index].display_order,
            Some(i64::from(spec.display_order)),
            "display_order for {kind}"
        );
        assert_eq!(
            annotations[index].order,
            Some(i64::try_from(index + 1).unwrap())
        );
        if kind == "skqs-variant" {
            assert_eq!(
                annotations[index].payload,
                Some(Payload::Image(ImageRef {
                    resource: "skqs/glyph.svg".to_string(),
                    alt: Some("U+8F38".to_string()),
                    width: None,
                    height: None,
                }))
            );
            let params = annotations[index].params.as_ref().expect("params");
            assert_eq!(
                params.get("image").map(String::as_str),
                Some("skqs/glyph.svg")
            );
        }
    }
    let unknown = annotations.last().expect("unknown kind annotation");
    assert_eq!(unknown.kind, "custom-unknown");
    assert_eq!(unknown.display_order, Some(99));
}

#[test]
fn reports_diagnostics_for_unresolved_and_out_of_range_markers() {
    let input = json!({
        "meta": { "type": "primary", "id": "diag", "title": "診斷", "genre": "prose" },
        "textBlocks": [{ "sectionIndex": 0, "text": "力拔山兮" }],
        "markers": {
            "1": { "id": 1, "blockIndex": 0, "offset": 3, "length": 3 },
            "2": { "id": 2, "blockIndex": 5, "offset": 0, "length": 1 }
        },
        "sections": [
            {
                "name": "注釋",
                "entries": [
                    { "target": "{9}", "kind": "meaning", "value": "missing" },
                    { "target": "{1}", "kind": "meaning", "value": "overflow" },
                    { "target": "{2}", "kind": "meaning", "value": "badblock" }
                ]
            }
        ]
    });
    let content = convert_valid(&input);
    let annotations = content.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.len(), 3);
    assert_eq!(annotations[0].target, Target::Marker { marker_id: 9 });
    assert_eq!(
        annotations[1].target,
        Target::CharRange {
            node: "tb-0".to_string(),
            start: 3,
            end: 6,
            marker_id: Some(1)
        }
    );
    assert_eq!(annotations[2].target, Target::Marker { marker_id: 2 });

    let diagnostics = content.diagnostics.as_ref().expect("diagnostics");
    assert_eq!(diagnostics.len(), 3);
    let codes: Vec<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(
        codes,
        vec!["ARO-CONTENT-001", "ARO-CONTENT-003", "ARO-CONTENT-001"]
    );
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[1].severity, Severity::Error);
    assert_eq!(diagnostics[2].severity, Severity::Warning);
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        match &diagnostic.source {
            Some(DiagnosticSource::Structured(source)) => {
                assert_eq!(source.stage, Some(DiagnosticStage::Content));
                assert_eq!(
                    source.path.as_deref(),
                    Some(format!("sections[0].entries[{index}]").as_str())
                );
            }
            other => panic!("expected structured source, got {other:?}"),
        }
    }
}

fn assert_validation_error(input: &Value, needle: &str) {
    match convert(input) {
        Err(ModelError::Validation(message)) => {
            assert!(
                message.contains(needle),
                "expected validation message containing {needle:?}, got {message:?}"
            );
        }
        Err(other) => panic!("expected validation error, got {other}"),
        Ok(_) => panic!("expected validation error, got Ok"),
    }
}

#[test]
fn rejects_malformed_input_with_typed_errors() {
    assert!(matches!(
        convert(&json!("not an object")),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        convert(&json!({})),
        Err(ModelError::Validation(_))
    ));
    assert_validation_error(
        &json!({ "meta": { "type": "primary", "id": 1, "genre": "poetry" } }),
        "title",
    );
    assert_validation_error(
        &json!({ "meta": { "type": "primary", "id": 1, "title": "x", "genre": "essay" } }),
        "genre",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "sections": [{ "name": "注釋", "entries": [
                { "target": { "type": "bogus" }, "kind": "meaning", "value": "x" }
            ] }]
        }),
        "target type",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "sections": [{ "name": "注釋", "entries": [
                { "target": "@title", "kind": "", "value": "x" }
            ] }]
        }),
        "empty kind",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "sections": [{ "name": "注釋", "entries": [
                { "target": "@[]", "kind": "meaning", "value": "x" }
            ] }]
        }),
        "target",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "sections": [{ "name": "注釋", "entries": [
                { "target": { "type": "marker", "markerId": 0 }, "kind": "meaning", "value": "x" }
            ] }]
        }),
        "positive integer",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "parts": [{ "meta": { "type": "part", "title": "缺失" }, "textBlocks": [] }]
        }),
        "missing required field: part",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "parts": [{ "meta": { "type": "part", "part": 0 }, "textBlocks": [] }]
        }),
        "positive integer",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "parts": [
                { "meta": { "type": "part", "part": 1 }, "textBlocks": [] },
                { "meta": { "type": "part", "part": 1 }, "textBlocks": [] }
            ]
        }),
        "duplicate CHAM part number",
    );
    assert_validation_error(
        &json!({
            "hierarchy": 5,
            "primary": { "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" } }
        }),
        "hierarchy",
    );
    assert_validation_error(
        &json!({
            "primary": { "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" } },
            "direction": "up"
        }),
        "direction",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "sections": [
                { "id": "same", "name": "一", "entries": [] },
                { "id": "same", "name": "二", "entries": [] }
            ]
        }),
        "duplicate CHAM annotation layer id",
    );
    assert_validation_error(
        &json!({
            "primary": { "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" } },
            "secondary": [{ "meta": { "type": "primary", "title": "bad" } }]
        }),
        "secondary",
    );
    let invalid_types = json!({
        "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
        "textBlocks": "not an array"
    });
    assert!(matches!(convert(&invalid_types), Err(ModelError::Json(_))));
}

#[test]
fn from_str_from_slice_and_custom_registry_display_order() {
    let document = json!({
        "meta": { "type": "primary", "id": "helpers", "title": "助手", "genre": "prose" },
        "sections": [
            {
                "name": "注釋",
                "entries": [
                    { "target": "@title", "kind": "custom-gloss", "value": "gloss" }
                ]
            }
        ]
    });
    let text = serde_json::to_string(&document).expect("serialize input");

    let from_text = from_str(&text).expect("from_str converts");
    let from_bytes = from_slice(text.as_bytes()).expect("from_slice converts");
    let direct = convert(&document).expect("convert converts");
    assert_eq!(from_text, direct);
    assert_eq!(from_bytes, direct);
    assert_eq!(
        from_text.annotations.as_ref().expect("annotations")[0].display_order,
        Some(99)
    );

    let mut custom = AnnotationKindRegistry::builtin().clone();
    custom.register(
        "custom-gloss",
        AnnotationKindSpec {
            display_order: 13,
            output_kind: Some("custom-gloss".to_string()),
            family: Some("custom".to_string()),
            suggested_lane: Some("margin".to_string()),
            required_params: Vec::new(),
            optional_params: Vec::new(),
        },
    );
    let content = convert_with_registry(&document, &custom).expect("custom registry converts");
    assert_eq!(
        content.annotations.as_ref().expect("annotations")[0].display_order,
        Some(13)
    );
    schema::validate("content", &serde_json::to_value(&content).unwrap())
        .expect("custom registry content validates");
}

#[test]
fn converts_text_block_inline_spans_and_validates_ranges() {
    let document = json!({
        "meta": { "type": "primary", "id": "spans", "title": "三字經", "genre": "prose" },
        "textBlocks": [
            {
                "sectionIndex": 0,
                "text": "昔孟母，擇鄰處。",
                "spans": [{ "role": "proper_name", "start": 1, "end": 3 }]
            },
            {
                "sectionIndex": 0,
                "text": "竇燕山，有義方。",
                "spans": [
                    { "role": "proper_name", "start": 0, "end": 3 },
                    { "role": "emphasis", "start": 5, "end": 7 }
                ]
            }
        ]
    });
    let content = convert_valid(&document);
    let Block::TextBlock(block) = &content.body[0] else {
        panic!("expected a text block, got {:?}", content.body[0]);
    };
    assert_eq!(block.inlines.len(), 3);
    assert_eq!(block.inlines[0], plain_text("昔")[0]);
    let Inline::Span(span) = &block.inlines[1] else {
        panic!("expected span, got {:?}", block.inlines[1]);
    };
    assert_eq!(span.role, "proper_name");
    assert_eq!(span.inlines, plain_text("孟母"));
    assert_eq!(block.inlines[2], plain_text("，擇鄰處。")[0]);

    let Block::TextBlock(second) = &content.body[1] else {
        panic!("expected second text block");
    };
    assert_eq!(second.inlines.len(), 4);
    let Inline::Span(proper) = &second.inlines[0] else {
        panic!("expected proper-name span");
    };
    assert_eq!(proper.role, "proper_name");
    assert_eq!(proper.inlines, plain_text("竇燕山"));
    assert_eq!(second.inlines[1], plain_text("，有")[0]);
    let Inline::Span(emphasis) = &second.inlines[2] else {
        panic!("expected emphasis span");
    };
    assert_eq!(emphasis.role, "emphasis");
    assert_eq!(emphasis.inlines, plain_text("義方"));
    assert_eq!(second.inlines[3], plain_text("。")[0]);

    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "textBlocks": [
                { "text": "ab", "spans": [{ "role": "r", "start": 0, "end": 3 }] }
            ]
        }),
        "invalid character range",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "textBlocks": [
                { "text": "abcd", "spans": [
                    { "role": "a", "start": 0, "end": 3 },
                    { "role": "b", "start": 2, "end": 4 }
                ] }
            ]
        }),
        "invalid character range",
    );
    assert_validation_error(
        &json!({
            "meta": { "type": "primary", "id": 1, "title": "x", "genre": "prose" },
            "textBlocks": [
                { "text": "ab", "spans": [{ "role": " ", "start": 0, "end": 1 }] }
            ]
        }),
        "non-empty",
    );
}
