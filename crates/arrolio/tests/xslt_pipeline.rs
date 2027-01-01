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

#[test]
fn metanorma_java_extension_helpers_are_registered_per_transform() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:java="http://xml.apache.org/xalan/java">
  <xsl:template match="/">
    <out upper="{java:toUpperCase('hello')}" lower="{java:toLowerCase('WORLD')}"
         trimmed="{java:trim('  x  ')}" replaced="{java:replaceAll(java:java.lang.String.new('a1b2'), '\d', '')}"
         matched="{java:matches('abc123', '\d+')}" ended="{java:endsWith('report.pdf', '.pdf')}"/>
  </xsl:template>
</xsl:stylesheet>"#;
    let transformed = transform("<doc/>", sheet, &BTreeMap::new()).expect("java helpers transform");
    assert!(
        transformed.output.contains("upper=\"HELLO\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("lower=\"world\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("trimmed=\"x\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("replaced=\"ab\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("matched=\"true\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("ended=\"true\""),
        "{}",
        transformed.output
    );
}

#[test]
fn metanorma_variables_state_is_per_transform() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:java="http://xml.apache.org/xalan/java">
  <xsl:template match="/">
    <out>
      <default><xsl:value-of select="java:org.metanorma.fop.global.Variables.getVariable('num')"/></default>
      <set><xsl:value-of select="java:org.metanorma.fop.global.Variables.setVariable('num', '7')"/></set>
      <after><xsl:value-of select="java:org.metanorma.fop.global.Variables.getVariable('num')"/></after>
      <missing><xsl:value-of select="java:org.metanorma.fop.global.Variables.getVariable('other')"/></missing>
    </out>
  </xsl:template>
</xsl:stylesheet>"#;
    let first = transform("<doc/>", sheet, &BTreeMap::new()).expect("variables transform");
    assert!(
        first.output.contains("<default>1</default>"),
        "{}",
        first.output
    );
    assert!(
        first.output.contains("<after>7</after>"),
        "{}",
        first.output
    );
    assert!(
        first.output.contains("<missing></missing>") || first.output.contains("<missing/>"),
        "{}",
        first.output
    );
    let second = transform("<doc/>", sheet, &BTreeMap::new()).expect("fresh transform");
    assert!(
        second.output.contains("<default>1</default>"),
        "{}",
        second.output
    );
    assert!(
        second.output.contains("<after>7</after>"),
        "{}",
        second.output
    );
}

#[test]
fn scalar_param_defaults_are_bound_without_leaking_text() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template match="/">
    <out><xsl:call-template name="styled"/></out>
  </xsl:template>
  <xsl:template name="styled">
    <xsl:param name="text_align">left</xsl:param>
    <xsl:param name="flow_name">header-even</xsl:param>
    <cell align="{$text_align}" flow="{$flow_name}"/>
  </xsl:template>
</xsl:stylesheet>"#;
    let transformed = transform("<doc/>", sheet, &BTreeMap::new()).expect("param defaults");
    assert!(
        transformed.output.contains("<out><cell"),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("align=\"left\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("flow=\"header-even\""),
        "{}",
        transformed.output
    );
    assert!(
        !transformed.output.contains("<out>left"),
        "{}",
        transformed.output
    );
    assert!(
        !transformed.output.contains("<out>header-even"),
        "{}",
        transformed.output
    );
}

#[test]
fn character_helpers_match_java_character_semantics() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:java="http://xml.apache.org/xalan/java">
  <xsl:template match="/">
    <out upper="{java:java.lang.Character.toUpperCase('a')}"
         lower="{java:java.lang.Character.toLowerCase('Z')}"
         isupper="{java:java.lang.Character.isUpperCase('A')}"
         islower="{java:java.lang.Character.isLowerCase('a')}"
         chars="{java:java.lang.Character.toChars(65)}"
         parsed="{java:java.lang.Integer.parseInt(' 42 ')}"/>
  </xsl:template>
</xsl:stylesheet>"#;
    let transformed = transform("<doc/>", sheet, &BTreeMap::new()).expect("character helpers");
    assert!(
        transformed.output.contains("upper=\"A\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("lower=\"z\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("isupper=\"true\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("islower=\"true\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("chars=\"A\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("parsed=\"42\""),
        "{}",
        transformed.output
    );
}

#[test]
fn static_xalan_evaluate_aliases_resolve_to_direct_paths() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:xalan="http://xml.apache.org/xalan">
  <xsl:variable name="prefix" select="'p'"/>
  <xsl:variable name="ctx">/root/item</xsl:variable>
  <xsl:variable name="nested">/root/item/detail</xsl:variable>
  <xsl:template match="/">
    <out id="{xalan:evaluate($ctx)/@id}" n="{xalan:evaluate(concat('/', $nested))/@value}"/>
  </xsl:template>
</xsl:stylesheet>"#;
    let transformed = transform(
        "<root><item id='42'><detail value='7'/></item></root>",
        sheet,
        &BTreeMap::new(),
    )
    .expect("static evaluate");
    assert!(
        transformed.output.contains("id=\"42\""),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("n=\"7\""),
        "{}",
        transformed.output
    );
}

#[test]
fn redirect_write_scratch_roundtrip_reads_are_normalized() {
    let sheet = r#"<?xml version="1.0"?>
<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:redirect="http://xml.apache.org/xalan/redirect"
  xmlns:xalan="http://xml.apache.org/xalan"
  extension-element-prefixes="redirect">
  <xsl:template match="/">
    <xsl:variable name="body"><x><quote id="q1">hello</quote></x></xsl:variable>
    <xsl:variable name="body_file" select="concat('body_', '1.xml')"/>
    <redirect:write file="{$body_file}">
      <xsl:copy-of select="$body"/>
    </redirect:write>
    <out><xsl:copy-of select="document($body_file)"/></out>
    <xsl:variable name="more"><xsl:copy-of select="document($body_file)"/></xsl:variable>
    <extra><xsl:for-each select="xalan:nodeset($more)//quote"><v><xsl:value-of select="@id"/></v></xsl:for-each></extra>
  </xsl:template>
</xsl:stylesheet>"#;
    let transformed = transform("<doc/>", sheet, &BTreeMap::new()).expect("redirect roundtrip");
    assert!(
        transformed.output.contains("hello"),
        "{}",
        transformed.output
    );
    assert!(
        transformed.output.contains("<v>q1</v>") || transformed.output.contains("<v>q1</v>"),
        "{}",
        transformed.output
    );
}
