//! Java-free XSLT -> XSL-FO -> PDF pipeline via moxml/leptris.
//!
//! XML parsing and XSLT transformation are provided by `moxml::xslt`
//! (backed by libleptris's XSLT processor); the resulting XSL-FO 1.1 tree
//! flows through Arrolio's FO front end, layout engine and eikogram-pdf
//! renderer. No JVM is invoked.

use std::collections::{BTreeMap, HashMap};

use crate::diagnostics::Diagnostic;
use crate::error::{ModelError, Result};
use crate::fo_pdf::{render_pdf, FoRenderOptions, FoRenderReport};

/// Output of an XSLT transformation before FO layout.
#[derive(Debug, Clone, PartialEq)]
pub struct XsltTransform {
    /// Serialized transform output (usually XSL-FO 1.1 XML).
    pub output: String,
    /// Diagnostics emitted while preparing or transforming.
    pub diagnostics: Vec<Diagnostic>,
}

/// Rewrites text-only `<xsl:param name="x">value</xsl:param>` defaults to
/// the equivalent `select="'value'"` form.
///
/// libleptris's XSLT processor currently emits result-tree-fragment default
/// content as text at the call site and does not bind it to the parameter;
/// flavor stylesheets declare simple scalar defaults (for example
/// `text_align` or `flow_name`) in this form. Parameters with child elements
/// or entity references are left untouched. The source stylesheet is not
/// modified; the rewrite happens in memory at compile time.
fn normalize_content_params(stylesheet: &str) -> String {
    const OPEN: &str = "<xsl:param";
    const CLOSE: &str = "</xsl:param>";
    if !stylesheet.contains(OPEN) {
        return stylesheet.to_string();
    }
    let mut out = String::with_capacity(stylesheet.len());
    let mut cursor = 0;
    while let Some(rel) = stylesheet[cursor..].find(OPEN) {
        let start = cursor + rel;
        let after_name = start + OPEN.len();
        let boundary = stylesheet[after_name..].chars().next();
        if !matches!(boundary, Some(c) if c.is_whitespace() || c == '>') {
            out.push_str(&stylesheet[cursor..after_name]);
            cursor = after_name;
            continue;
        }
        let rest = &stylesheet[after_name..];
        let Some(tag_len) = rest.find('>') else {
            break;
        };
        let attr_text = &rest[..tag_len];
        let open_tag = &stylesheet[start..after_name + tag_len + 1];
        let self_closing = attr_text.trim_end().ends_with('/');
        out.push_str(&stylesheet[cursor..start]);
        if self_closing || attr_text.contains("select") || !attr_text.contains("name=") {
            out.push_str(open_tag);
            cursor = after_name + tag_len + 1;
            continue;
        }
        let content_start = after_name + tag_len + 1;
        let Some(close_rel) = stylesheet[content_start..].find(CLOSE) else {
            out.push_str(open_tag);
            cursor = content_start;
            continue;
        };
        let content = &stylesheet[content_start..content_start + close_rel];
        let value = content.trim();
        let usable = !content.contains('<')
            && !value.is_empty()
            && !value.contains('&')
            && !(value.contains('\'') && value.contains('"'));
        if !usable {
            out.push_str(open_tag);
            cursor = content_start;
            continue;
        }
        let quoted = if value.contains('\'') {
            format!("\"{value}\"")
        } else {
            format!("'{value}'")
        };
        let escaped = quoted
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;");
        out.push_str(&open_tag[..open_tag.len() - 1]);
        out.push_str(" select=\"");
        out.push_str(&escaped);
        out.push_str("\"/>");
        cursor = content_start + close_rel + CLOSE.len();
    }
    out.push_str(&stylesheet[cursor..]);
    out
}

/// Normalizes legacy Xalan/EXSLT aliases and scalar parameter defaults used
/// by Metanorma flavor XSLs so libleptris can execute the source stylesheet
/// unchanged.
///
/// The stylesheet source files remain untouched; this is a deterministic
/// in-memory shim applied at compile time.
pub fn normalize_stylesheet(stylesheet: &str) -> String {
    let mut out = normalize_content_params(stylesheet);
    if out.contains("xalan:") {
        out = out
            .replace("xalan:nodeset", "exsl:node-set")
            .replace("xalan:tokenize", "str:tokenize");
    }
    let mut additions = Vec::new();
    if out.contains("exsl:node-set") && !out.contains("xmlns:exsl=") {
        additions.push("xmlns:exsl=\"http://exslt.org/common\"");
    }
    if out.contains("str:tokenize") && !out.contains("xmlns:str=") {
        additions.push("xmlns:str=\"http://exslt.org/strings\"");
    }
    if additions.is_empty() {
        return out;
    }
    for tag in ["<xsl:stylesheet", "<xsl:transform"] {
        if let Some(start) = out.find(tag) {
            let rest = &out[start..];
            if let Some(end) = rest.find('>') {
                let insert_at = start + end;
                let attrs = format!(" {}", additions.join(" "));
                out.insert_str(insert_at, &attrs);
                break;
            }
        }
    }
    out
}

/// Transforms an XML source document with an XSLT stylesheet via moxml /
/// libleptris and returns the serialized output (typically XSL-FO).
pub fn transform(
    xml: &str,
    stylesheet: &str,
    params: &BTreeMap<String, String>,
) -> Result<XsltTransform> {
    let document = moxml::document::Document::parse(xml.as_bytes()).map_err(|error| {
        ModelError::Validation(format!("XSLT source XML parse failed: {error}"))
    })?;
    let normalized = normalize_stylesheet(stylesheet);
    let sheet = moxml::xslt::Stylesheet::compile(&normalized).map_err(|error| {
        ModelError::Validation(format!("XSLT stylesheet compile failed: {error}"))
    })?;
    let parameter_map: HashMap<String, String> = params
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let functions = crate::xslt_shim::extension_functions();
    let options = moxml::xslt::TransformOptions::new()
        .with_params(&parameter_map)
        .with_functions(&functions);
    let output = sheet
        .apply_to_string_with_options(&document, &options)
        .map_err(|error| ModelError::Validation(format!("XSLT transform failed: {error}")))?;
    Ok(XsltTransform {
        output,
        diagnostics: Vec::new(),
    })
}

/// Transforms XML with XSLT and renders the resulting XSL-FO 1.1 to PDF.
pub fn render_xslt_pdf(
    xml: &str,
    stylesheet: &str,
    params: &BTreeMap<String, String>,
    options: &FoRenderOptions,
) -> Result<(XsltTransform, FoRenderReport)> {
    let transformed = transform(xml, stylesheet, params)?;
    let report = render_pdf(&transformed.output, options)?;
    Ok((transformed, report))
}

/// Transforms XML with XSLT and returns only the PDF report.
pub fn render_xslt_pdf_report(
    xml: &str,
    stylesheet: &str,
    params: &BTreeMap<String, String>,
    options: &FoRenderOptions,
) -> Result<FoRenderReport> {
    Ok(render_xslt_pdf(xml, stylesheet, params, options)?.1)
}
