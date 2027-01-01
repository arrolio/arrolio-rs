//! AXF (`axf:*`) compatibility catalog and FO frontend integration tests.

use serde_json::json;

use arrolio::axf::{
    catalog, catalog_error, extra_key, lookup, lookup_local, parse_tokens, typed_value,
    unsupported_message, AxfCategory, AxfKind, AxfStatus, AXF_NAMESPACE, REGISTRY,
};
use arrolio::common::{TextCombineUpright, TextOrientation};
use arrolio::flowables::{Flowable, TextFlowable};
use arrolio::fo::compile;

const AXF_FO: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"
         xmlns:axf="http://www.antennahouse.com/names/XSL/Extensions">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4"
      axf:page-number-prefix="A-"
      axf:kansuji-style="traditional"
      axf:reverse-page-number="true"
      axf:assumed-page-number="99">
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="axf-block" font-family="Times-Roman" font-size="10pt"
          axf:text-orientation="upright"
          axf:text-combine-horizontal="digits 2"
          axf:text-autospace="ideograph-alpha ideograph-numeric"
          axf:kerning-mode="normal"
          axf:punctuation-trim="start end adjacent"
          axf:line-break="strict"
          axf:keep-together-within-dimension="100vh"
          axf:footnote-position="before">縦書き12</fo:block>
      <fo:block id="axf-invalid" axf:text-autospace="bogus" axf:kerning-mode="bogus">x</fo:block>
      <fo:block id="axf-unsupported" axf:field-name="field1">form</fo:block>
      <fo:block id="axf-unknown" axf:not-an-extension="1">unknown</fo:block>
      <axf:ruby><axf:ruby-base>漢字</axf:ruby-base><axf:ruby-text>かんじ</axf:ruby-text></axf:ruby>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

#[test]
fn catalog_is_complete_and_classified() {
    assert_eq!(catalog_error(), None);
    let entries = catalog();
    assert!(!entries.is_empty());
    let mut names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(total, names.len(), "AXF catalog names are unique");
    assert_eq!(REGISTRY, "arrolio.axf-compat");
    assert!(AXF_NAMESPACE.ends_with("/XSL/Extensions"));

    let mapped = entries
        .iter()
        .filter(|entry| entry.status == AxfStatus::Mapped)
        .count();
    let preserved = entries
        .iter()
        .filter(|entry| entry.status == AxfStatus::Preserved)
        .count();
    let unsupported = entries
        .iter()
        .filter(|entry| entry.status == AxfStatus::Unsupported)
        .count();
    assert_eq!(mapped + preserved + unsupported, entries.len());
    assert!(mapped >= 4);
    assert!(preserved >= 100);
    assert!(unsupported >= 50);

    let orientation = lookup("axf:text-orientation").expect("mapped extension");
    assert_eq!(orientation.kind, AxfKind::Property);
    assert_eq!(orientation.category, AxfCategory::VerticalCjk);
    assert_eq!(orientation.status, AxfStatus::Mapped);
    assert_eq!(
        orientation.target.as_deref(),
        Some("style.text_orientation")
    );

    let combine = lookup_local("text-combine-horizontal").expect("lookup by local name");
    assert_eq!(combine.status, AxfStatus::Mapped);
    let autospace = lookup("axf:text-autospace").expect("autospace");
    assert_eq!(autospace.status, AxfStatus::Mapped);

    let prefix = lookup("axf:page-number-prefix").expect("page numbering");
    assert_eq!(prefix.category, AxfCategory::PageNumbering);
    assert_eq!(prefix.status, AxfStatus::Preserved);
    let kansuji = lookup("axf:kansuji-style").expect("kansuji");
    assert_eq!(kansuji.category, AxfCategory::VerticalCjk);
    assert_eq!(kansuji.status, AxfStatus::Preserved);
    let trim = lookup("axf:punctuation-trim").expect("punctuation trim");
    assert_eq!(trim.status, AxfStatus::Preserved);

    let ruby = lookup("axf:ruby").expect("ruby element");
    assert_eq!(ruby.kind, AxfKind::Element);
    assert_eq!(ruby.status, AxfStatus::Unsupported);
    assert!(!ruby.rationale.is_empty());
    let field = lookup("axf:field-name").expect("form field");
    assert_eq!(field.category, AxfCategory::Forms);
    assert_eq!(field.status, AxfStatus::Unsupported);
    assert!(lookup("axf:not-an-extension").is_none());
}

#[test]
fn typed_values_and_messages() {
    assert_eq!(extra_key("page-number-prefix"), "axf_page_number_prefix");
    assert_eq!(
        parse_tokens("Start  end\tadjacent"),
        vec!["start", "end", "adjacent"]
    );
    assert_eq!(
        typed_value("punctuation-trim", "start end"),
        json!(["start", "end"])
    );
    assert_eq!(typed_value("punctuation-trim", "all"), json!("all"));
    assert_eq!(typed_value("reverse-page-number", "true"), json!(true));
    assert_eq!(typed_value("reverse-page-number", "false"), json!(false));
    assert_eq!(typed_value("page-number-prefix", " A- "), json!("A-"));
    let known = lookup("axf:field-name").expect("field");
    let message = unsupported_message("axf:field-name", Some(known));
    assert!(message.contains("axf:field-name"));
    assert!(message.contains("forms"));
    assert!(message.contains(&known.rationale));
    let unknown = unsupported_message("axf:not-an-extension", None);
    assert!(unknown.contains("Unknown AXF extension axf:not-an-extension"));
}

#[test]
fn fo_frontend_maps_preserves_and_diagnoses_axf() {
    let compiled = compile(AXF_FO).expect("FO compiles");

    // Mapped vertical/CJK properties reach TextStyle.
    let blocks: Vec<&TextFlowable> = compiled
        .flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(blocks.len(), 4);
    let first = blocks[0];
    assert_eq!(first.style.text_orientation, TextOrientation::Upright);
    assert_eq!(
        first.style.combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    assert!(first.style.text_autospace);
    assert!(first.style.font_kerning);

    // Preserved vertical/CJK attributes stay as typed model extras.
    let styles = compiled
        .layout_spec
        .styles
        .as_ref()
        .expect("styles registered");
    let style = styles.get("axf-block").expect("mapped block style");
    assert_eq!(
        style.extra.get("axf_punctuation_trim"),
        Some(&json!(["start", "end", "adjacent"]))
    );
    assert_eq!(style.extra.get("axf_line_break"), Some(&json!("strict")));
    assert_eq!(
        style.extra.get("axf_keep_together_within_dimension"),
        Some(&json!("100vh"))
    );
    assert_eq!(
        style.extra.get("axf_footnote_position"),
        Some(&json!("before"))
    );

    // Page-sequence page-numbering attributes are preserved on the
    // generated config.
    let generated = compiled
        .layout_spec
        .generated
        .as_ref()
        .expect("generated config");
    let axf_sequence = generated
        .extra
        .get("axf_page_sequence")
        .and_then(|value| value.as_object())
        .expect("axf_page_sequence extras");
    assert_eq!(
        axf_sequence.get("axf_page_number_prefix"),
        Some(&json!("A-"))
    );
    assert_eq!(
        axf_sequence.get("axf_kansuji_style"),
        Some(&json!("traditional"))
    );
    assert_eq!(
        axf_sequence.get("axf_reverse_page_number"),
        Some(&json!(true))
    );
    assert_eq!(
        axf_sequence.get("axf_assumed_page_number"),
        Some(&json!("99"))
    );

    // Unsupported and unknown AXF receive typed ARO-FO-003 diagnostics with
    // extension names and rationale; mapped/preserved ones do not.
    let messages: Vec<(&str, &str)> = compiled
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert!(
        messages.iter().any(|(code, message)| *code == "ARO-FO-003"
            && message.contains("axf:field-name")
            && message.contains("forms")),
        "unsupported field extension diagnosed: {messages:?}"
    );
    assert!(
        messages.iter().any(|(code, message)| *code == "ARO-FO-003"
            && message.starts_with("Unsupported AXF extension axf:ruby")),
        "unsupported ruby element diagnosed: {messages:?}"
    );
    assert!(
        messages.iter().any(|(code, message)| *code == "ARO-FO-003"
            && message.contains("Unknown AXF extension axf:not-an-extension")),
        "unknown extension diagnosed: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|(code, message)| *code == "ARO-FO-002" && message.contains("axf:text-autospace")),
        "invalid mapped autospace value diagnosed: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|(code, message)| *code == "ARO-FO-002" && message.contains("axf:kerning-mode")),
        "invalid mapped kerning value diagnosed: {messages:?}"
    );
    for (code, message) in &messages {
        if *code == "ARO-FO-003" {
            assert!(
                !message.contains("axf:text-orientation")
                    && !message.contains("axf:punctuation-trim")
                    && !message.contains("axf:page-number-prefix")
                    && !message.contains("axf:kansuji-style"),
                "mapped/preserved extension diagnosed: {message}"
            );
        }
    }
}
