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

/// Rewrites `xalan:evaluate($path_select)` where `$path_select` is a
/// conditional result-tree-fragment variable choosing between static
/// absolute paths (the EVS metadata context node pattern). The variable is
/// converted to copy the selected nodes, and the evaluate call becomes an
/// `exsl:node-set(...)` reference over that variable.
fn normalize_dynamic_evaluate(stylesheet: &str) -> String {
    if !stylesheet.contains("xalan:evaluate($") {
        return stylesheet.to_string();
    }
    let static_paths: HashMap<String, String> =
        static_path_variables(stylesheet).into_iter().collect();
    let mut out = stylesheet.to_string();
    let mut dynamic_vars: Vec<String> = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = out[cursor..].find("xalan:evaluate($") {
        let start = cursor + rel + "xalan:evaluate($".len();
        let name: String = out[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .collect();
        if !name.is_empty() && !static_paths.contains_key(&name) && !dynamic_vars.contains(&name) {
            dynamic_vars.push(name.clone());
        }
        cursor = start + name.len().max(1);
    }
    for var in dynamic_vars {
        let open = format!("<xsl:variable name=\"{var}\"");
        let Some(start) = out.find(&open) else {
            continue;
        };
        let after = start + open.len();
        let Some(tag_rel) = out[after..].find('>') else {
            continue;
        };
        let tag_end = after + tag_rel;
        let close = "</xsl:variable>";
        let Some(close_rel) = out[tag_end + 1..].find(close) else {
            continue;
        };
        let body_start = tag_end + 1;
        let body_end = body_start + close_rel;
        let body = &out[body_start..body_end];
        let mut new_body = body.to_string();
        for (name, path) in &static_paths {
            let value_of = format!("<xsl:value-of select=\"${name}\"/>");
            if new_body.contains(&value_of) {
                new_body =
                    new_body.replace(&value_of, &format!("<xsl:copy-of select=\"({path})\"/>"));
            }
        }
        if new_body == body {
            continue;
        }
        let mut rebuilt = String::with_capacity(out.len());
        rebuilt.push_str(&out[..body_start]);
        rebuilt.push_str(&new_body);
        rebuilt.push_str(&out[body_end..]);
        out = rebuilt;
        out = out.replace(
            &format!("xalan:evaluate(${var})"),
            &format!("exsl:node-set(${var})"),
        );
    }
    out
}

/// Rewrites `<xsl:variable name="x"><xsl:number .../></xsl:variable>`
/// into an equivalent `select` count expression.
///
/// libleptris's `xsl:number` instruction writes to the template output
/// stream but produces nothing when it is the content of a variable, so
/// numbering variables (such as the document ordinal `$num` in the
/// Metanorma stylesheets) evaluate to an empty string. Simple `level` /
/// `count` forms are translated to `count(...)` expressions; other forms
/// are left untouched.
fn normalize_number_variables(stylesheet: &str) -> String {
    const OPEN: &str = "<xsl:variable";
    const CLOSE: &str = "</xsl:variable>";
    if !stylesheet.contains("<xsl:number") {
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
        let Some(tag_rel) = stylesheet[after_name..].find('>') else {
            break;
        };
        let attr_text = &stylesheet[after_name..after_name + tag_rel];
        let open_tag = &stylesheet[start..after_name + tag_rel + 1];
        out.push_str(&stylesheet[cursor..start]);
        if attr_text.trim_end().ends_with('/') || attr_text.contains("select") {
            out.push_str(open_tag);
            cursor = after_name + tag_rel + 1;
            continue;
        }
        let content_start = after_name + tag_rel + 1;
        let Some(close_rel) = stylesheet[content_start..].find(CLOSE) else {
            out.push_str(open_tag);
            cursor = content_start;
            continue;
        };
        let content = stylesheet[content_start..content_start + close_rel].trim();
        let number_attrs = content
            .strip_prefix("<xsl:number")
            .and_then(|rest| rest.strip_suffix("/>"))
            .filter(|attrs| {
                !attrs.contains("from=") && !attrs.contains("value=") && !attrs.contains('&')
            })
            .filter(|_| attr_text.contains("name="));
        let expression = number_attrs.and_then(|attrs| {
            let count = attribute_value(attrs, "count")?;
            if count.contains('"') {
                return None;
            }
            let level = attribute_value(attrs, "level").unwrap_or_else(|| "single".to_string());
            match level.as_str() {
                "any" => Some(format!(
                    "count(preceding::{count} | ancestor-or-self::{count})"
                )),
                "single" => Some(format!("count(preceding-sibling::{count}) + 1")),
                _ => None,
            }
        });
        if let Some(expression) = expression {
            out.push_str(&open_tag[..open_tag.len() - 1]);
            out.push_str(&format!(" select=\"{}\"/>", expression));
            cursor = content_start + close_rel + CLOSE.len();
        } else {
            out.push_str(open_tag);
            cursor = content_start;
        }
    }
    out.push_str(&stylesheet[cursor..]);
    out
}

fn find_tag_end_from(stylesheet: &str, lt: usize) -> Option<usize> {
    let bytes = stylesheet.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = lt + 1;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'\'' || b == b'"' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn skip_markup_like(stylesheet: &str, lt: usize) -> Option<usize> {
    if stylesheet[lt..].starts_with("<!--") {
        return stylesheet[lt + 4..].find("-->").map(|r| lt + 4 + r + 3);
    }
    if stylesheet[lt..].starts_with("<![CDATA[") {
        return stylesheet[lt + 9..].find("]]>").map(|r| lt + 9 + r + 3);
    }
    if stylesheet[lt..].starts_with("<?") {
        return stylesheet[lt + 2..].find("?>").map(|r| lt + 2 + r + 2);
    }
    None
}

fn scan_element_end(stylesheet: &str, start: usize) -> Option<usize> {
    let mut pos = start;
    let mut depth = 0usize;
    loop {
        let lt = pos + stylesheet[pos..].find('<')?;
        if let Some(after) = skip_markup_like(stylesheet, lt) {
            pos = after;
            continue;
        }
        let gt = find_tag_end_from(stylesheet, lt)?;
        let inner = stylesheet[lt + 1..gt].trim_end();
        if inner.starts_with('/') {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(gt + 1);
            }
        } else if inner.ends_with('/') {
            if depth == 0 {
                return Some(gt + 1);
            }
        } else {
            depth += 1;
        }
        pos = gt + 1;
    }
}

struct TopLevelElement {
    start: usize,
    end: usize,
    is_global: bool,
}

struct GlobalVariable {
    text: String,
    name: String,
    simple: bool,
}

fn global_body_is_simple(body: &str, has_select: bool) -> bool {
    has_select || !(body.contains("<xsl:call-template") || body.contains("<xsl:apply-templates"))
}

fn variable_references(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut refs = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' {
            let start = i + 1;
            let first = bytes[start];
            if first.is_ascii_alphabetic() || first == b'_' {
                let mut end = start + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'_' | b'-' | b'.'))
                {
                    end += 1;
                }
                refs.push(text[start..end].to_string());
                i = end;
                continue;
            }
        }
        i += 1;
    }
    refs
}

/// Reorders top-level stylesheet variables and parameters so that
/// dependencies evaluate before their users.
///
/// libleptris evaluates global variables sequentially in document order and
/// pre-binds later globals with an empty placeholder, so a forward reference
/// silently yields an empty value. The Metanorma stylesheet set declares
/// constants after the large intermediate-tree globals that consume them
/// (directly or through called templates). Scalar/constant globals are moved
/// before tree-building globals, with dependency edges breaking ties;
/// XSLT declares no observable global evaluation order, so the rewrite is
/// semantically neutral. The source stylesheet is not modified.
fn normalize_global_order(stylesheet: &str) -> String {
    let root_tag = if stylesheet.contains("<xsl:stylesheet") {
        "xsl:stylesheet"
    } else if stylesheet.contains("<xsl:transform") {
        "xsl:transform"
    } else {
        return stylesheet.to_string();
    };
    let open_needle = format!("<{root_tag}");
    let close_needle = format!("</{root_tag}>");
    let Some(root_start) = stylesheet.find(&open_needle) else {
        return stylesheet.to_string();
    };
    let Some(root_open_end) = find_tag_end_from(stylesheet, root_start).map(|idx| idx + 1) else {
        return stylesheet.to_string();
    };
    let Some(root_close) = stylesheet.rfind(&close_needle) else {
        return stylesheet.to_string();
    };
    if root_close < root_open_end {
        return stylesheet.to_string();
    }
    let mut elements = Vec::new();
    let mut globals: Vec<GlobalVariable> = Vec::new();
    let mut pos = root_open_end;
    while pos < root_close {
        let Some(rel) = stylesheet[pos..root_close].find('<') else {
            break;
        };
        let lt = pos + rel;
        if let Some(after) = skip_markup_like(stylesheet, lt) {
            pos = after;
            continue;
        }
        let Some(gt) = find_tag_end_from(stylesheet, lt) else {
            break;
        };
        if stylesheet[lt + 1..].starts_with('/') {
            break;
        }
        let Some(end) = scan_element_end(stylesheet, lt) else {
            break;
        };
        let inner = stylesheet[lt + 1..gt].trim_start();
        let tag = inner
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let attributes = &stylesheet[lt + 1..gt];
        let is_global = matches!(tag, "xsl:variable" | "xsl:param")
            && attribute_value(attributes, "name").is_some();
        if is_global {
            let name = attribute_value(attributes, "name").unwrap_or_default();
            let has_select = attributes.contains("select=");
            let close_marker = format!("</{tag}>");
            let content_end = if end >= close_marker.len()
                && stylesheet[end - close_marker.len()..end].starts_with(&close_marker)
            {
                end - close_marker.len()
            } else {
                end
            };
            let body = if gt < content_end {
                &stylesheet[gt + 1..content_end]
            } else {
                ""
            };
            globals.push(GlobalVariable {
                text: stylesheet[lt..end].to_string(),
                name,
                simple: global_body_is_simple(body, has_select),
            });
        }
        elements.push(TopLevelElement {
            start: lt,
            end,
            is_global,
        });
        pos = end;
    }
    if globals.len() < 2 {
        return stylesheet.to_string();
    }
    let name_to_index: HashMap<&str, usize> = globals
        .iter()
        .enumerate()
        .map(|(index, global)| (global.name.as_str(), index))
        .collect();
    let count = globals.len();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];
    for (index, global) in globals.iter().enumerate() {
        for reference in variable_references(&global.text) {
            if let Some(&dependency) = name_to_index.get(reference.as_str()) {
                if dependency != index && !adjacency[dependency].contains(&index) {
                    adjacency[dependency].push(index);
                    indegree[index] += 1;
                }
            }
        }
    }
    let priority = |index: usize| (u8::from(!globals[index].simple), index);
    let mut remaining = vec![true; count];
    let mut order = Vec::with_capacity(count);
    while order.len() < count {
        let ready = (0..count)
            .filter(|&index| remaining[index] && indegree[index] == 0)
            .min_by_key(|&index| priority(index))
            .or_else(|| {
                (0..count)
                    .filter(|&index| remaining[index])
                    .min_by_key(|&index| priority(index))
            });
        let Some(pick) = ready else {
            break;
        };
        remaining[pick] = false;
        for &dependent in &adjacency[pick] {
            if remaining[dependent] {
                indegree[dependent] = indegree[dependent].saturating_sub(1);
            }
        }
        order.push(pick);
    }
    if order.len() != count {
        return stylesheet.to_string();
    }
    let mut out = String::with_capacity(stylesheet.len());
    let mut cursor = 0;
    let mut slot = 0;
    for element in &elements {
        out.push_str(&stylesheet[cursor..element.start]);
        if element.is_global {
            if let Some(&global_index) = order.get(slot) {
                out.push_str(&globals[global_index].text);
            } else {
                out.push_str(&stylesheet[element.start..element.end]);
            }
            slot += 1;
        } else {
            out.push_str(&stylesheet[element.start..element.end]);
        }
        cursor = element.end;
    }
    out.push_str(&stylesheet[cursor..]);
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
    out = normalize_number_variables(&out);
    out = normalize_static_evaluate(&out);
    out = normalize_dynamic_evaluate(&out);
    out = normalize_redirect_documents(&out);
    out = normalize_global_order(&out);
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
    let normalized = normalize_stylesheet(stylesheet);
    #[cfg(not(target_arch = "wasm32"))]
    let output = {
        let document = moxml::document::Document::parse(xml.as_bytes()).map_err(|error| {
            ModelError::Validation(format!("XSLT source XML parse failed: {error}"))
        })?;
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
        sheet
            .apply_to_string_with_options(&document, &options)
            .map_err(|error| ModelError::Validation(format!("XSLT transform failed: {error}")))?
    };
    #[cfg(target_arch = "wasm32")]
    let output = {
        // moxml's XSLT module is native-only, but libleptris's XSLT engine
        // (including extension functions) is linked into the wasm build, so
        // drive it through the leptris crate directly.
        let document = leptris::Document::parse(xml.as_bytes()).map_err(|error| {
            ModelError::Validation(format!("XSLT source XML parse failed: {error}"))
        })?;
        let mut sheet =
            leptris::xslt::Stylesheet::compile(normalized.as_bytes()).map_err(|error| {
                ModelError::Validation(format!("XSLT stylesheet compile failed: {error}"))
            })?;
        crate::xslt_shim::register_wasm_functions(&mut sheet).map_err(|error| {
            ModelError::Validation(format!("XSLT extension registration failed: {error}"))
        })?;
        // The engine treats parameter values as XPath expressions
        // (libxslt convention); quote every value as a string literal.
        let quoted: Vec<(String, String)> = params
            .iter()
            .map(|(name, value)| {
                let escaped = value.replace('\'', "'\\''");
                (name.clone(), format!("'{escaped}'"))
            })
            .collect();
        let pairs: Vec<(&str, &str)> = quoted
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        sheet
            .apply_string_with_params(&document, &pairs)
            .map_err(|error| ModelError::Validation(format!("XSLT transform failed: {error}")))?
    };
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
