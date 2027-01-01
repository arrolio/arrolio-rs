//! Java-free XSLT -> XSL-FO -> PDF pipeline tests via moxml/leptris.

use std::collections::BTreeMap;

use arrolio::fo_pdf::FoRenderOptions;
use arrolio::xslt::{normalize_stylesheet, render_xslt_pdf, transform};

const SOURCE: &str = r#"<?xml version="1.0"?>
<doc><title>XSLT sample</title><body>Hello from XML</body></doc>
"#;

const STYLESHEET: &str = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:param name="banner"/>
  <xsl:template match="/doc">
    <fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
      <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
          <fo:region-body/>
        </fo:simple-page-master>
      </fo:layout-master-set>
      <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
          <fo:block font-family="Times-Roman" font-size="12pt">
            <xsl:value-of select="/doc/title"/>
          </fo:block>
          <fo:block font-family="Times-Roman" font-size="11pt">
            <xsl:value-of select="$banner"/> - <xsl:value-of select="/doc/body"/>
          </fo:block>
        </fo:flow>
      </fo:page-sequence>
    </fo:root>
  </xsl:template>
</xsl:stylesheet>
"#;

#[test]
fn xslt_transforms_xml_to_fo_and_renders_pdf() {
    let mut params = BTreeMap::new();
    params.insert("banner".to_string(), "Rendered".to_string());
    let transformed = transform(SOURCE, STYLESHEET, &params).expect("XSLT transform works");
    assert!(
        transformed.output.contains("fo:root"),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("XSLT sample"),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("Rendered"),
        "{}",
        transformed.output
    );
    let (_, report) = render_xslt_pdf(SOURCE, STYLESHEET, &params, &FoRenderOptions::default())
        .expect("XSLT renders to PDF");
    assert!(report.bytes.starts_with(b"%PDF-"));
    assert_eq!(report.psm.pages.len(), 1);
    let again = render_xslt_pdf(SOURCE, STYLESHEET, &params, &FoRenderOptions::default())
        .expect("second render");
    assert_eq!(report.bytes, again.1.bytes);
}

#[test]
fn xslt_reports_typed_errors() {
    assert!(transform(SOURCE, "<not-a-stylesheet>", &BTreeMap::new()).is_err());
    assert!(transform("<broken", STYLESHEET, &BTreeMap::new()).is_err());
}

#[test]
fn legacy_xalan_nodeset_stylesheets_are_normalized_to_exslt() {
    let source = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:xalan="http://xml.apache.org/xalan">
  <xsl:template match="/">
    <out><xsl:variable name="rtf"><a>hello</a></xsl:variable>
      <xsl:value-of select="xalan:nodeset($rtf)/a"/></out>
  </xsl:template>
</xsl:stylesheet>"#;
    let normalized = normalize_stylesheet(source);
    assert!(normalized.contains("exsl:node-set"));
    assert!(normalized.contains("xmlns:exsl=\"http://exslt.org/common\""));
    let transformed = transform("<doc/>", source, &BTreeMap::new()).expect("xalan shim transforms");
    assert!(
        transformed.output.contains("hello"),
        "{}",
        transformed.output
    );
}
