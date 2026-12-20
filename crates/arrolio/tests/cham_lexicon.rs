use arrolio::cham_adapter::{convert_with_lexicon, resolve_lexicon};
use arrolio::content::{Block, Content, Target};

const CHAM: &str = r#"{
  "meta": { "type": "primary", "title": "Lexicon test", "lang": "zh-Hant", "genre": "prose" },
  "textBlocks": [
    { "text": "騅不行", "sectionIndex": 0 },
    { "text": "行行", "sectionIndex": 0 }
  ],
  "markers": {
    "1": { "id": 1, "blockIndex": 0, "offset": 0, "length": 1 },
    "2": { "id": 2, "blockIndex": 1, "offset": 0, "length": 1 }
  },
  "sections": [
    {
      "name": "notes",
      "entries": [
        { "target": { "type": "marker", "markerId": 1 }, "kind": "meaning", "value": "horse" },
        {
          "target": { "type": "marker", "markerId": 2 },
          "kind": "pron",
          "value": "inline"
        }
      ]
    }
  ]
}"#;

const LEXICON: &str = r#"
騅:
  pron:
    - type:hom lang:yue [錐]
    - type:jyut lang:yue [zeoi1]
    - type:pinyin lang:cmn [zhuī]
    - type:pinyin lang:cmn [duplicate]
行:
  pron:
    - type:pinyin lang:cmn [xíng]
    - type:pinyin lang:cmn [háng]
"#;

fn collect_blocks(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::TextBlock(text) => out.push(text.id.clone()),
            Block::VerseLine(line) => out.push(line.id.clone()),
            Block::Stanza(stanza) => collect_blocks(&stanza.blocks, out),
            Block::Section(section) => collect_blocks(&section.blocks, out),
            Block::Part(part) => {
                if let Some(blocks) = &part.blocks {
                    collect_blocks(blocks, out);
                }
            }
            _ => {}
        }
    }
}

fn block_id(content: &Content, index: usize) -> String {
    let mut ids = Vec::new();
    collect_blocks(&content.body, &mut ids);
    ids.get(index)
        .cloned()
        .unwrap_or_else(|| panic!("missing text block {index}"))
}

fn covers(annotation: &arrolio::content::Annotation, node: &str, start: u32, end: u32) -> bool {
    matches!(
        &annotation.target,
        Target::CharRange {
            node: target_node,
            start: target_start,
            end: target_end,
            ..
        } if target_node == node && *target_start == start && *target_end == end
    )
}

#[test]
fn lexicon_generates_first_default_per_type_and_inline_pron_overrides() {
    let value: serde_json::Value = serde_json::from_str(CHAM).unwrap();
    let content = convert_with_lexicon(&value, LEXICON).expect("converts");
    let annotations = content.annotations.as_ref().expect("annotations");
    let ledger: Vec<&arrolio::content::Annotation> = annotations
        .iter()
        .filter(|annotation| annotation.layer.as_deref() == Some("lexicon"))
        .collect();
    assert_eq!(ledger.len(), 5, "3 readings for 騅 + 2 unshadowed 行");

    let first_block = block_id(&content, 0);
    let zhui: Vec<_> = ledger
        .iter()
        .filter(|annotation| covers(annotation, &first_block, 0, 1))
        .collect();
    assert_eq!(zhui.len(), 3);
    let values: Vec<String> = zhui
        .iter()
        .map(|annotation| match annotation.value.as_ref().unwrap() {
            arrolio::content::ValueOrInlines::Text(text) => text.clone(),
            other => panic!("unexpected value {other:?}"),
        })
        .collect();
    assert!(values.contains(&"錐".to_string()));
    assert!(values.contains(&"zeoi1".to_string()));
    assert!(values.contains(&"zhuī".to_string()));
    assert!(!values.contains(&"duplicate".to_string()));

    let second_block = block_id(&content, 1);
    let explicit: Vec<_> = annotations
        .iter()
        .filter(|annotation| {
            annotation.kind == "pron" && annotation.layer.as_deref() != Some("lexicon")
        })
        .collect();
    assert_eq!(explicit.len(), 1);
    assert!(covers(explicit[0], &second_block, 0, 1));

    let lex_xing: Vec<_> = ledger
        .iter()
        .filter(|annotation| annotation.kind == "pron")
        .filter(|annotation| covers(annotation, &second_block, 1, 2))
        .collect();
    assert_eq!(lex_xing.len(), 1);
    match lex_xing[0].value.as_ref().unwrap() {
        arrolio::content::ValueOrInlines::Text(text) => assert_eq!(text, "xíng"),
        other => panic!("unexpected value {other:?}"),
    }
    let params = lex_xing[0].params.as_ref().expect("params");
    assert_eq!(params.get("type").map(String::as_str), Some("pinyin"));
    assert_eq!(params.get("lang").map(String::as_str), Some("cmn"));

    let layers = content.annotation_layers.as_ref().expect("layers");
    assert!(layers.iter().any(|layer| layer.id == "lexicon"));
    assert!(content.diagnostics.is_none());
}

#[test]
fn different_kinds_coexist_and_malformed_entries_are_diagnosed() {
    let value: serde_json::Value = serde_json::from_str(CHAM).unwrap();
    let mut content = convert_with_lexicon(&value, LEXICON).expect("converts");
    let first_block = block_id(&content, 0);
    let at_zhui: Vec<_> = content
        .annotations
        .as_ref()
        .unwrap()
        .iter()
        .filter(|annotation| covers(annotation, &first_block, 0, 1))
        .collect();
    assert!(at_zhui
        .iter()
        .any(|annotation| annotation.kind == "meaning"));
    assert_eq!(
        at_zhui
            .iter()
            .filter(|annotation| annotation.kind == "pron")
            .count(),
        3
    );

    let bad = "行:\n  pron:\n    - \"no bracket\"\n";
    resolve_lexicon(&mut content, bad).expect("lexicon parse is diagnostic, not fatal");
    let diagnostics = content.diagnostics.expect("diagnostics");
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-CONTENT-001"
            && diagnostic.message.contains("lexicon entry 行.pron[0]")));
}

#[test]
fn empty_lexicon_is_a_no_op() {
    let value: serde_json::Value = serde_json::from_str(CHAM).unwrap();
    let content = convert_with_lexicon(&value, "").expect("converts");
    assert!(content
        .annotations
        .as_ref()
        .unwrap()
        .iter()
        .all(|annotation| annotation.layer.as_deref() != Some("lexicon")));
    assert!(content
        .annotation_layers
        .as_ref()
        .map(|layers| layers.iter().all(|layer| layer.id != "lexicon"))
        .unwrap_or(true));
    assert!(content.diagnostics.is_none());
}
