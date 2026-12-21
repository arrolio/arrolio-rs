//! Determinism gate (design 11): the same Content + LayoutSpec must
//! produce identical layout.json (PSM), PPS and PDF bytes across runs and
//! across independent compilations of the same source.

use arrolio::common::Direction;
use arrolio::fo;
use arrolio::pps::lower_psm;
use arrolio::psm::DocumentInfo;
use arrolio::render_pdf::{render_document_with_options, PdfPage, RenderOptions};

const FO: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
      <fo:region-before extent="10mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:static-content flow-name="xsl-region-before">
      <fo:block text-align="center">Determinism <fo:page-number/></fo:block>
    </fo:static-content>
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="14pt" font-weight="bold">Heading</fo:block>
      <fo:block font-family="Times-Roman" font-size="10pt" line-height="1.3">
        A paragraph with <fo:inline font-style="italic">styled inline</fo:inline> text that
        wraps across more than one line to exercise the line breaker on a narrow measure so the
        layout is stable.
      </fo:block>
      <fo:list-block provisional-distance-between-starts="18pt" provisional-label-separation="4pt">
        <fo:list-item>
          <fo:list-item-label><fo:block>1.</fo:block></fo:list-item-label>
          <fo:list-item-body><fo:block>First item</fo:block></fo:list-item-body>
        </fo:list-item>
        <fo:list-item>
          <fo:list-item-label><fo:block>2.</fo:block></fo:list-item-label>
          <fo:list-item-body><fo:block>Second item</fo:block></fo:list-item-body>
        </fo:list-item>
      </fo:list-block>
      <fo:table table-layout="fixed" width="100%">
        <fo:table-column column-width="proportional-column-width(1)"/>
        <fo:table-column column-width="proportional-column-width(2)"/>
        <fo:table-header>
          <fo:table-row><fo:table-cell><fo:block>Key</fo:block></fo:table-cell><fo:table-cell><fo:block>Value</fo:block></fo:table-cell></fo:table-row>
        </fo:table-header>
        <fo:table-body>
          <fo:table-row><fo:table-cell><fo:block>A</fo:block></fo:table-cell><fo:table-cell><fo:block>1</fo:block></fo:table-cell></fo:table-row>
        </fo:table-body>
      </fo:table>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Determinism".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn render(compiled: &fo::FoCompile) -> (String, String, Vec<u8>) {
    let outcome = fo::layout_compiled(compiled, None, document_info()).expect("FO layout");
    let psm_json = serde_json::to_string(&outcome.document).expect("PSM serializes");
    let pps = lower_psm(&outcome.document);
    let pps_json = serde_json::to_string(&pps).expect("PPS serializes");
    let pages: Vec<PdfPage<'_>> = pps
        .iter()
        .zip(outcome.document.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let bytes = render_document_with_options(&pages, None, &[], &RenderOptions::default())
        .expect("PDF renders");
    (psm_json, pps_json, bytes)
}

#[test]
fn same_layoutspec_produces_identical_layout_pps_and_pdf_bytes() {
    let first_compile = fo::compile(FO).expect("compiles");
    let second_compile = fo::compile(FO).expect("compiles again");
    assert_eq!(first_compile.layout_spec, second_compile.layout_spec);
    assert_eq!(
        serde_json::to_string(&first_compile.layout_spec).unwrap(),
        serde_json::to_string(&second_compile.layout_spec).unwrap()
    );

    let (psm_a, pps_a, pdf_a) = render(&first_compile);
    let (psm_b, pps_b, pdf_b) = render(&first_compile);
    assert_eq!(
        psm_a, psm_b,
        "layout.json must be byte-identical across runs"
    );
    assert_eq!(pps_a, pps_b, "PPS must be byte-identical across runs");
    assert_eq!(pdf_a, pdf_b, "PDF bytes must be identical across runs");

    // An independently compiled LayoutSpec+flowables yields the same bytes.
    let (psm_c, pps_c, pdf_c) = render(&second_compile);
    assert_eq!(psm_a, psm_c);
    assert_eq!(pps_a, pps_c);
    assert_eq!(pdf_a, pdf_c);
}
