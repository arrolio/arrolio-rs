use arrolio::common::{TextCombineUpright, TextOrientation};
use arrolio::flowables::{Flowable, TextFlowable};
use arrolio::fo::compile;
use arrolio::geometry::length_to_pt;
use arrolio::layoutspec::PageSize;

const XML: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body margin-top="10mm"/>
      <fo:region-before extent="12mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="10pt" text-align="justify" space-before="6pt">
        Hello <fo:inline>world</fo:inline>.
      </fo:block>
      <fo:block hyphenate="true">Unsupported property here.</fo:block>
      <fo:float/>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

fn mm() -> f64 {
    2.83464567
}

#[test]
fn compiles_page_masters_blocks_and_diagnostics() {
    let compiled = compile(XML).expect("compiles");
    assert_eq!(compiled.default_page_master, "A4");
    let master = compiled
        .layout_spec
        .page_masters
        .get("A4")
        .expect("A4 master");
    match &master.size {
        PageSize::Custom(size) => {
            assert!((size.width - 210.0 * mm()).abs() < 0.01);
            assert!((size.height - 297.0 * mm()).abs() < 0.01);
        }
        other => panic!("expected custom size, got {other:?}"),
    }
    let geometry = master.geometry("A4");
    assert!((geometry.margins.top - 30.0 * mm()).abs() < 0.01);
    assert!((geometry.region_extents.before - 12.0 * mm()).abs() < 0.01);
    let _ = length_to_pt;

    assert_eq!(compiled.flowables.len(), 3);
    let sequence = match &compiled.flowables[0] {
        Flowable::PageSequence(sequence) => sequence,
        other => panic!("expected page sequence start, got {other:?}"),
    };
    assert_eq!(sequence.role, "A4");
    let first: &TextFlowable = match &compiled.flowables[1] {
        Flowable::Text(flowable) => flowable,
        other => panic!("expected text flowable, got {other:?}"),
    };
    assert_eq!(first.style.font_name, "Times-Roman");
    assert_eq!(first.style.font_size, 10.0);
    assert_eq!(first.style.align, arrolio::common::Alignment::Justify);
    assert_eq!(first.style.margin_top, 6.0);
    let text: String = first.runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(text, "Hello world.");

    let codes: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert_eq!(codes, vec!["ARO-FO-002", "ARO-FO-001"]);
}

#[test]
fn rejects_documents_without_fo_root() {
    assert!(compile("<html/>").is_err());
}

#[test]
fn compiles_vertical_text_orientation_and_tate_chu_yoko() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="10pt" writing-mode="tb-rl" text-orientation="upright" text-combine-upright="digits 2">縦書き12</fo:block>
      <fo:block text-combine-horizontal="all">縦書き34</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    let blocks: Vec<&TextFlowable> = compiled
        .flowables
        .iter()
        .filter_map(|flowable| match flowable {
            Flowable::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].style.text_orientation, TextOrientation::Upright);
    assert_eq!(
        blocks[0].style.combine_upright,
        Some(TextCombineUpright::Digits(2))
    );
    assert_eq!(
        blocks[1].style.combine_upright,
        Some(TextCombineUpright::All)
    );
    assert_eq!(blocks[1].style.text_orientation, TextOrientation::Mixed);
}
