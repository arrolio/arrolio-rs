use arrolio::css::{compile, emit};
use arrolio::fo;
use arrolio::layoutspec::LayoutSpec;

const CSS: &str = r#"
@page {
  size: A4;
  margin: 20mm;
  bleed: 3mm;
  column-count: 2;
  column-gap: 6mm;
  column-rule-width: 1pt;
  column-rule-color: #000000;
  column-rule-style: solid;
}
@page cover { size: 148mm 210mm; }
p {
  font-family: "Times-Roman", "Helvetica";
  font-size: 10pt;
  line-height: 12pt;
  color: #222222;
  background-color: #ffffff;
  font-weight: bold;
  font-style: italic;
  text-align: justify;
  text-decoration: underline;
  text-indent: 8pt;
  margin-top: 6pt;
  margin-bottom: 3pt;
  break-before: page;
  break-inside: avoid;
  keep-with-next: true;
  keep-together: true;
  writing-mode: vertical-rl;
  text-orientation: upright;
  text-combine-upright: digits 2;
  text-autospace: ideograph-alpha;
  font-kerning: normal;
  hyphens: auto;
}
"#;

#[test]
fn css_emitter_round_trips_supported_layout_spec() {
    let first = compile(CSS);
    assert!(first.diagnostics.is_empty(), "{:?}", first.diagnostics);
    let emitted = emit(&first.layout_spec);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let second = compile(&emitted.css);
    assert!(
        second.diagnostics.is_empty(),
        "{:?}\n{}",
        second.diagnostics,
        emitted.css
    );
    assert_eq!(second.layout_spec, first.layout_spec);
}

const FO_XML: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm" bleed="3mm">
      <fo:region-body margin-top="10mm" column-count="2" column-gap="6mm"/>
      <fo:region-before extent="12mm" display-align="bottom"/>
      <fo:region-after extent="8mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body"/>
  </fo:page-sequence>
</fo:root>
"#;

#[test]
fn fo_emitter_round_trips_page_masters() {
    let compiled = fo::compile(FO_XML).expect("compiles");
    let spec = LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: compiled.layout_spec.page_masters.clone(),
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    };
    let emitted = fo::emit(&spec);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let round = fo::compile(&emitted.xml).expect("emitted FO compiles");
    assert_eq!(round.layout_spec.page_masters, spec.page_masters);
}
