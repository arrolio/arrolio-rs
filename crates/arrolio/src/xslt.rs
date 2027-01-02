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
        let usable = !(content.contains('<')
            || value.is_empty()
            || value.contains('&')
            || value.contains('\'') && value.contains('"'));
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
            &format!("exsl:node-set(${var})/*"),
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
            let replacement = format!(
                "parse-xml(parse-json(serialize(exsl:node-set(${src})/*, map{{'method':'json'}})))"
            );
            out = out.replace(&needle, &replacement);
        }
    }
    out
}

/// Rewrites `parent::*[PRED]` to the equivalent `ancestor::*[1][PRED]`.
///
/// libleptris ignores predicates on the wildcard parent axis (so
/// `parent::*[local-name() = 'keep-together_within-line']` is always true),
/// while predicates on `ancestor::*[1]` evaluate correctly.
fn normalize_parent_predicates(stylesheet: &str) -> String {
    if !stylesheet.contains("parent::") {
        return stylesheet.to_string();
    }
    stylesheet
        .replace("parent::*[", "ancestor::*[1][")
        .replace("parent::node()[", "ancestor::node()[1][")
}

/// Normalizes legacy Xalan/EXSLT aliases and scalar parameter defaults used
/// by Metanorma flavor XSLs so libleptris can execute the source stylesheet
/// unchanged.
///
/// The stylesheet source files remain untouched; this is a deterministic
/// in-memory shim applied at compile time.
/// Rewrites prefixed QName node tests inside `xsl:key/@match` patterns
/// into namespace-aware wildcard tests. libleptris' key index does not
/// resolve prefixes in `xsl:key/@match` at present (`match="mn:fn"` never
/// matches), while `*[local-name()='fn' and namespace-uri()='...']` does.
fn normalize_key_match_patterns(stylesheet: &str) -> String {
    if !stylesheet.contains("xsl:key") || !stylesheet.contains("match=") {
        return stylesheet.to_string();
    }
    let namespaces = stylesheet_namespaces(stylesheet);
    if namespaces.is_empty() {
        return stylesheet.to_string();
    }
    let mut out = String::with_capacity(stylesheet.len() + 64);
    let mut cursor = 0usize;
    while let Some(relative) = stylesheet[cursor..].find("<xsl:key") {
        let start = cursor + relative;
        let after = &stylesheet[start + "<xsl:key".len()..];
        let Some(tag_end_rel) = after.find('>') else {
            break;
        };
        // Do not touch self-closing tags differently; the attribute sits
        // before `>` either way.
        let tag_end = start + "<xsl:key".len() + tag_end_rel;
        let tag = &stylesheet[start..tag_end];
        let rewritten_tag = rewrite_match_attribute(tag, &namespaces);
        out.push_str(&stylesheet[cursor..start]);
        out.push_str(&rewritten_tag);
        cursor = tag_end;
    }
    out.push_str(&stylesheet[cursor..]);
    out
}

fn stylesheet_namespaces(stylesheet: &str) -> BTreeMap<String, String> {
    let mut namespaces = BTreeMap::new();
    for tag in ["<xsl:stylesheet", "<xsl:transform"] {
        let Some(start) = stylesheet.find(tag) else {
            continue;
        };
        let rest = &stylesheet[start..];
        let Some(end) = rest.find('>') else {
            continue;
        };
        let root = &rest[..end];
        let bytes = root.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            if bytes[index] != b':' {
                index += 1;
                continue;
            }
            let Some(prefix_start) = root[..index]
                .rfind(|character: char| {
                    !character.is_ascii_alphanumeric() && character != '_' && character != '-'
                })
                .map(|position| position + 1)
                .or(Some(0))
            else {
                index += 1;
                continue;
            };
            let prefix = &root[prefix_start..index];
            if prefix != "xmlns" {
                index += 1;
                continue;
            }
            let after = &root[index + 1..];
            let Some(equal_rel) = after.find('=') else {
                index += 1;
                continue;
            };
            let name_part = &after[..equal_rel];
            if name_part.contains(char::is_whitespace) {
                index += 1;
                continue;
            }
            let name = &root[prefix_start..index + 1 + equal_rel];
            let value_rest = after[equal_rel + 1..].trim_start();
            let Some(quote) = value_rest
                .chars()
                .next()
                .filter(|c| *c == '"' || *c == '\'')
            else {
                index += 1;
                continue;
            };
            if let Some(close) = value_rest[1..].find(quote) {
                let uri = &value_rest[1..1 + close];
                if let Some(local_prefix) = name.strip_prefix("xmlns:") {
                    namespaces.insert(local_prefix.to_string(), uri.to_string());
                }
                // Jump past the namespace declaration.
                let consumed = root.len() - value_rest.len() + 1 + close + 1;
                index = consumed.max(index + 1);
            } else {
                index += 1;
            }
        }
        break;
    }
    namespaces
}

fn rewrite_match_attribute(tag: &str, namespaces: &BTreeMap<String, String>) -> String {
    let Some(match_at) = tag.find("match=") else {
        return tag.to_string();
    };
    let value_start = match_at + "match=".len();
    let rest = &tag[value_start..];
    let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
        return tag.to_string();
    };
    let Some(close) = rest[1..].find(quote) else {
        return tag.to_string();
    };
    let pattern = &rest[1..1 + close];
    if !pattern.contains(':') || pattern.contains('$') && pattern.contains("local-name()") {
        return tag.to_string();
    }
    let rewritten = rewrite_pattern_qnames(pattern, namespaces);
    if rewritten == pattern {
        return tag.to_string();
    }
    format!(
        "{}match={}{}{}{}",
        &tag[..match_at],
        quote,
        rewritten,
        quote,
        &tag[value_start + 1 + close + 1..]
    )
}

fn rewrite_pattern_qnames(pattern: &str, namespaces: &BTreeMap<String, String>) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 64);
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\'' || ch == '"' {
            let quote = ch;
            out.push(ch);
            index += 1;
            while index < chars.len() {
                out.push(chars[index]);
                if chars[index] == quote {
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        if is_name_start(ch) {
            let mut end = index + 1;
            while end < chars.len() && is_name_char(chars[end]) {
                end += 1;
            }
            if end + 1 < chars.len() && chars[end] == ':' && is_name_start(chars[end + 1]) {
                let prefix: String = chars[index..end].iter().collect();
                let mut local_end = end + 1;
                while local_end < chars.len() && is_name_char(chars[local_end]) {
                    local_end += 1;
                }
                let local: String = chars[end + 1..local_end].iter().collect();
                let followed_by_call = local_end < chars.len() && chars[local_end] == '(';
                if let Some(uri) = namespaces.get(&prefix) {
                    if !followed_by_call {
                        out.push_str(&format!(
                            "*[local-name()='{}' and namespace-uri()='{}']",
                            local, uri
                        ));
                        index = local_end;
                        continue;
                    }
                }
            }
            out.extend(&chars[index..end]);
            index = end;
            continue;
        }
        out.push(ch);
        index += 1;
    }
    out
}

fn is_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.'
}

/// Rewrites `$var = 'true'` / `$var = 'false'` comparisons as
/// `string($var) = '...'`. libleptris compares a boolean-typed variable
/// against a string numerically (`true()` vs `'true'` -> false), while XSLT
/// 1.0 boolean conversion makes `true() = 'true'` true. Wrapping plain
/// variable references in `string()` preserves string comparisons and
/// repairs boolean flag tests.
fn normalize_boolean_flag_comparisons(stylesheet: &str) -> String {
    if !stylesheet.contains("'true'") && !stylesheet.contains("'false'") {
        return stylesheet.to_string();
    }
    let bytes = stylesheet.as_bytes();
    let mut out = String::with_capacity(stylesheet.len() + 32);
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'$' {
            let ch = stylesheet[index..].chars().next().unwrap();
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        let name_start = index + 1;
        let mut name_end = name_start;
        if name_end < bytes.len()
            && (bytes[name_end].is_ascii_alphabetic() || bytes[name_end] == b'_')
        {
            name_end += 1;
            while name_end < bytes.len()
                && (bytes[name_end].is_ascii_alphanumeric()
                    || matches!(bytes[name_end], b'_' | b'-' | b'.'))
            {
                name_end += 1;
            }
        }
        if name_end == name_start {
            out.push('$');
            index += 1;
            continue;
        }
        let mut cursor = name_end;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let op = if bytes[cursor..].starts_with(b"!=") {
            Some("!=")
        } else if bytes[cursor..].starts_with(b"=") {
            Some("=")
        } else {
            None
        };
        let Some(op) = op else {
            out.push_str(&stylesheet[index..name_end]);
            index = name_end;
            continue;
        };
        cursor += op.len();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let Some(quote) = bytes
            .get(cursor)
            .copied()
            .filter(|b| *b == b'\'' || *b == b'"')
        else {
            out.push_str(&stylesheet[index..name_end]);
            index = name_end;
            continue;
        };
        let literal_start = cursor;
        cursor += 1;
        let literal_end = cursor;
        while cursor < bytes.len() && bytes[cursor] != quote {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            out.push_str(&stylesheet[index..name_end]);
            index = name_end;
            continue;
        }
        let literal = &stylesheet[literal_start..=cursor];
        let value = &stylesheet[literal_end..cursor];
        if value == "true" || value == "false" {
            let name = &stylesheet[name_start..name_end];
            out.push_str(&format!("string(${name}) {op} {literal}"));
            index = cursor + 1;
        } else {
            out.push_str(&stylesheet[index..name_end]);
            index = name_end;
        }
    }
    out
}

/// Adds `select="node()"` to bare `<xsl:apply-templates>` instructions.
/// libleptris applies nothing when the default select is used against the
/// root node of a temporary result-tree document (created with
/// `exsl:node-set`); the explicit `node()` child step works.
fn normalize_default_apply_select(stylesheet: &str) -> String {
    if !stylesheet.contains("<xsl:apply-templates") {
        return stylesheet.to_string();
    }
    let mut out = String::with_capacity(stylesheet.len() + 256);
    let mut cursor = 0usize;
    while let Some(relative) = stylesheet[cursor..].find("<xsl:apply-templates") {
        let start = cursor + relative;
        let after = &stylesheet[start + "<xsl:apply-templates".len()..];
        let Some(end_rel) = after.find('>') else {
            break;
        };
        let tag_end = start + "<xsl:apply-templates".len() + end_rel;
        let tag = &stylesheet[start..tag_end];
        let has_select = tag
            .split(|c: char| c.is_whitespace() || c == '=')
            .any(|part| part == "select");
        out.push_str(&stylesheet[cursor..start]);
        if has_select {
            out.push_str(tag);
        } else {
            let insert_at = tag.len();
            if tag.ends_with('/') {
                out.push_str(&tag[..insert_at - 1]);
                out.push_str(" select=\"node()\"/");
            } else {
                out.push_str(tag);
                out.push_str(" select=\"node()\"");
            }
        }
        cursor = tag_end;
    }
    out.push_str(&stylesheet[cursor..]);
    out
}

pub fn normalize_stylesheet(stylesheet: &str) -> String {
    let mut out = normalize_content_params(stylesheet);
    out = normalize_default_apply_select(&out);
    out = normalize_key_match_patterns(&out);
    // libleptris resolves key() against the principal source document even
    // when the context node lives in a temporary result-tree document
    // (Metanorma applies templates to `exsl:node-set($updated_xml)`), so
    // `generate-id(.)=generate-id(key(...)[1])` uniqueness tests never match
    // there. Compare the stable `@id` carried into the rebuilt document.
    out = out.replace(
        "generate-id(.)=generate-id(key('kfn',@reference)[1])",
        "@id = key('kfn',@reference)[1]/@id",
    );
    out = normalize_boolean_flag_comparisons(&out);
    out = out.replace("not(@hidden) = 'true'", "not(@hidden)");
    out = out.replace("not(@hidden)='true'", "not(@hidden)");
    out = normalize_number_variables(&out);
    out = normalize_static_evaluate(&out);
    out = normalize_dynamic_evaluate(&out);
    out = normalize_redirect_documents(&out);
    out = normalize_parent_predicates(&out);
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
        return strip_stylesheet_whitespace(&out);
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
    strip_stylesheet_whitespace(&out)
}

/// XSLT 1.0 stylesheet whitespace stripping: whitespace-only text nodes in
/// the stylesheet are removed unless an ancestor carries
/// `xml:space="preserve"` or the text is inside `xsl:text` (or a CDATA
/// section). The Java/Xalan pipeline strips them; keeping template
/// indentation leaks newlines into generated strings and changes
/// string-length() computations in the stylesheet.
fn strip_stylesheet_whitespace(stylesheet: &str) -> String {
    let bytes = stylesheet.as_bytes();
    let mut out = String::with_capacity(stylesheet.len());
    let mut stack: Vec<bool> = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let Some(rel) = stylesheet[index..].find('<') else {
            let text = &stylesheet[index..];
            let preserve = stack.last().copied().unwrap_or(false);
            if preserve || !is_xml_whitespace_only(text) {
                out.push_str(text);
            }
            break;
        };
        let lt = index + rel;
        if lt > index {
            let text = &stylesheet[index..lt];
            let preserve = stack.last().copied().unwrap_or(false);
            if preserve || !is_xml_whitespace_only(text) {
                out.push_str(text);
            }
        }
        let rest = &stylesheet[lt..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map(|pos| pos + 3).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            index = lt + end;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").map(|pos| pos + 3).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            index = lt + end;
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest.find("?>").map(|pos| pos + 2).unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            index = lt + end;
            continue;
        }
        if rest.starts_with("<!") {
            let end = scan_tag_end(rest);
            out.push_str(&rest[..end]);
            index = lt + end;
            continue;
        }
        let end = scan_tag_end(rest);
        let tag = &rest[..end];
        out.push_str(tag);
        let closing = tag.starts_with("</");
        let self_closing = tag.ends_with("/>");
        if closing {
            stack.pop();
        } else if !self_closing {
            let name_end = tag[1..]
                .find(|character: char| {
                    character.is_ascii_whitespace() || character == '>' || character == '/'
                })
                .map(|pos| pos + 1)
                .unwrap_or(tag.len());
            let name = &tag[1..name_end];
            let parent_preserve = stack.last().copied().unwrap_or(false);
            let preserve = parent_preserve
                || name == "xsl:text"
                || tag.contains("xml:space=\"preserve\"")
                || tag.contains("xml:space='preserve'");
            stack.push(preserve);
        }
        index = lt + end;
    }
    out
}

/// True when `text` consists only of XML whitespace (space, tab, CR, LF).
/// Unicode separators and spaces such as U+2028 LINE SEPARATOR, U+2029
/// PARAGRAPH SEPARATOR and U+00A0 NO-BREAK SPACE are significant stylesheet
/// text content (Metanorma stylesheets define variables holding them) and
/// must not be dropped by whitespace stripping.
fn is_xml_whitespace_only(text: &str) -> bool {
    text.chars()
        .all(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n'))
}

fn scan_tag_end(tag: &str) -> usize {
    let bytes = tag.as_bytes();
    let mut quote: Option<u8> = None;
    for (offset, byte) in bytes.iter().enumerate() {
        match quote {
            Some(active) if *byte == active => quote = None,
            Some(_) => {}
            None if *byte == b'"' || *byte == b'\'' => quote = Some(*byte),
            None if *byte == b'>' => return offset + 1,
            None => {}
        }
    }
    tag.len()
}

/// Transforms an XML source document with an XSLT stylesheet via moxml /
/// libleptris and returns the serialized output (typically XSL-FO).
pub fn transform(
    xml: &str,
    stylesheet: &str,
    params: &BTreeMap<String, String>,
) -> Result<XsltTransform> {
    transform_with_base_uri(xml, stylesheet, params, None)
}

/// Transforms an XML source document with an XSLT stylesheet, resolving the
/// stylesheet's relative `xsl:import` / `xsl:include` and `document()`
/// references against `stylesheet_base_uri` (normally the absolute path or
/// `file:` URI of the main stylesheet). `None` keeps the engine's default
/// (current working directory) resolution.
pub fn transform_with_base_uri(
    xml: &str,
    stylesheet: &str,
    params: &BTreeMap<String, String>,
    stylesheet_base_uri: Option<&str>,
) -> Result<XsltTransform> {
    let normalized = normalize_stylesheet(stylesheet);
    #[cfg(not(target_arch = "wasm32"))]
    let output = {
        let document = moxml::document::Document::parse(xml.as_bytes()).map_err(|error| {
            ModelError::Validation(format!("XSLT source XML parse failed: {error}"))
        })?;
        let sheet = match stylesheet_base_uri {
            Some(base_uri) => {
                let options = moxml::xslt::CompileOptions::new().base_uri(base_uri);
                moxml::xslt::Stylesheet::compile_with_options(&normalized, &options)
            }
            None => moxml::xslt::Stylesheet::compile(&normalized),
        }
        .map_err(|error| {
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
        let _ = stylesheet_base_uri;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_stylesheet_whitespace_preserves_unicode_separators_and_nbsp() {
        let sheet = "<xsl:stylesheet xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
  <xsl:variable name=\"linebreak\">\u{2028}</xsl:variable>\n\
  <xsl:variable name=\"nbsp\">\u{00a0}</xsl:variable>\n\
  <xsl:template match=\"/\">\n    <out><xsl:text>\n</xsl:text><xsl:value-of select=\"$linebreak\"/></out>\n  </xsl:template>\n\
</xsl:stylesheet>\n";
        let stripped = strip_stylesheet_whitespace(sheet);
        assert!(stripped.contains("name=\"linebreak\">\u{2028}</xsl:variable>"));
        assert!(stripped.contains("name=\"nbsp\">\u{00a0}</xsl:variable>"));
        assert!(!stripped.contains("\n  <xsl:variable"));
    }
}
