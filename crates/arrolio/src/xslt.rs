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

/// Extracts a double-quoted attribute value from a start-tag attribute
/// fragment such as ` name="x" select="y"`.
fn attribute_value(attributes: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let mut search = attributes;
    let mut offset = 0;
    while let Some(rel) = search.find(&needle) {
        let index = offset + rel;
        let preceded_by_space = index == 0
            || attributes[..index]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let value_start = index + needle.len();
        if preceded_by_space {
            let value_end = attributes[value_start..].find('"')?;
            return Some(attributes[value_start..value_start + value_end].to_string());
        }
        offset = value_start;
        search = &attributes[offset..];
    }
    None
}

/// Collects top-level text-only `<xsl:variable name="x">/path/...</xsl:variable>`
/// definitions whose value is an absolute location path.
fn static_path_variables(stylesheet: &str) -> Vec<(String, String)> {
    const OPEN: &str = "<xsl:variable";
    const CLOSE: &str = "</xsl:variable>";
    let mut variables = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = stylesheet[cursor..].find(OPEN) {
        let start = cursor + rel;
        let after_name = start + OPEN.len();
        let boundary = stylesheet[after_name..].chars().next();
        if !matches!(boundary, Some(c) if c.is_whitespace() || c == '>') {
            cursor = after_name;
            continue;
        }
        let Some(tag_rel) = stylesheet[after_name..].find('>') else {
            break;
        };
        let attr_text = &stylesheet[after_name..after_name + tag_rel];
        let content_start = after_name + tag_rel + 1;
        if attr_text.trim_end().ends_with('/') {
            cursor = content_start;
            continue;
        }
        let Some(close_rel) = stylesheet[content_start..].find(CLOSE) else {
            break;
        };
        let content = &stylesheet[content_start..content_start + close_rel];
        let value = content.trim();
        if !attr_text.contains("select")
            && !content.contains('<')
            && !value.is_empty()
            && !value.contains('&')
            && value.starts_with('/')
        {
            if let Some(name) = attribute_value(attr_text, "name") {
                variables.push((name, value.to_string()));
            }
        }
        cursor = content_start + close_rel + CLOSE.len();
    }
    variables
}

/// Rewrites `xalan:evaluate($path)` calls whose variable is a static
/// absolute location path into the equivalent direct XPath expression.
/// Xalan's dynamic evaluation extension has no libleptris equivalent; the
/// flavor stylesheets only use it to select the metadata context node from
/// constant path strings.
fn normalize_static_evaluate(stylesheet: &str) -> String {
    if !stylesheet.contains("xalan:evaluate") {
        return stylesheet.to_string();
    }
    let mut out = stylesheet.to_string();
    for (name, path) in static_path_variables(&out) {
        let concat_call = format!("xalan:evaluate(concat('/', ${name}))");
        if out.contains(&concat_call) {
            out = out.replace(&concat_call, &format!("(/{path})"));
        }
        let direct_call = format!("xalan:evaluate(${name})");
        if out.contains(&direct_call) {
            out = out.replace(&direct_call, &format!("({path})"));
        }
    }
    out
}

/// Rewrites `document($path)` reads of temporary files written through
/// Xalan's `<redirect:write file="{$path}">` extension into direct
/// node-set references to the written variable.
///
/// libleptris does not implement the redirect extension; the Metanorma
/// stylesheets use it solely as a scratch serialize/parse round trip for
/// intermediate result-tree fragments. The source stylesheet is untouched
/// and the rewrite stays in memory.
fn normalize_redirect_documents(stylesheet: &str) -> String {
    if !stylesheet.contains("redirect:write") || !stylesheet.contains("document($") {
        return stylesheet.to_string();
    }
    let mut mappings: Vec<(String, String)> = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = stylesheet[cursor..].find("<redirect:write") {
        let start = cursor + rel;
        let after = start + "<redirect:write".len();
        let boundary = stylesheet[after..].chars().next();
        if !matches!(boundary, Some(c) if c.is_whitespace() || c == '>') {
            cursor = after;
            continue;
        }
        let Some(tag_rel) = stylesheet[after..].find('>') else {
            break;
        };
        let attrs = &stylesheet[after..after + tag_rel];
        let body_start = after + tag_rel + 1;
        if attrs.trim_end().ends_with('/') {
            cursor = body_start;
            continue;
        }
        let Some(close_rel) = stylesheet[body_start..].find("</redirect:write>") else {
            break;
        };
        let body = &stylesheet[body_start..body_start + close_rel];
        if let Some(file) = attribute_value(attrs, "file") {
            let file = file.trim();
            if let Some(var) = file.strip_prefix("{$").and_then(|s| s.strip_suffix('}')) {
                if let Some(copy_at) = body.find("<xsl:copy-of") {
                    let after_copy = copy_at + "<xsl:copy-of".len();
                    if let Some(end_rel) = body[after_copy..].find('>') {
                        let copy_attrs = &body[after_copy..after_copy + end_rel];
                        if let Some(select) = attribute_value(copy_attrs, "select") {
                            let select = select.trim();
                            if let Some(src) = select.strip_prefix('$') {
                                if !src.is_empty()
                                    && src
                                        .chars()
                                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                                {
                                    mappings.push((var.to_string(), src.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }
        cursor = body_start + close_rel + "</redirect:write>".len();
    }
    let mut out = stylesheet.to_string();
    for (var, src) in mappings {
        let needle = format!("document(${var})");
        if out.contains(&needle) {
            out = out.replace(&needle, &format!("exsl:node-set(${src})"));
        }
    }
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
    out = normalize_static_evaluate(&out);
    out = normalize_redirect_documents(&out);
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
