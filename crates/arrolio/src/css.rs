//! CSS Paged Media front end (first Rust slice, mirroring the Ruby
//! `Arrolio::Frontend::Css`): `@page` rules compile to `PageMaster`s and
//! simple style rules compile to `Style`s. Unsupported at-rules, selectors
//! and properties become typed ARO-CSS-001/002/003 diagnostics.

use std::collections::BTreeMap;

use crate::common::{Alignment, BoxEdges, Length, Style};
use crate::diagnostics::{Diagnostic, Severity};
use crate::layoutspec::{
    LayoutSpec, Margins, PageMaster, PageSize, PageSizeName, RegionSide, RegionSpec,
};

#[derive(Debug, Clone, PartialEq)]
pub struct CssCompile {
    pub layout_spec: LayoutSpec,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn compile(css: &str) -> CssCompile {
    let text = strip_comments(css);
    let mut templates: BTreeMap<String, PageMaster> = BTreeMap::new();
    let mut styles: BTreeMap<String, Style> = BTreeMap::new();
    let mut diagnostics = Vec::new();
    let mut cursor = 0usize;
    let bytes: Vec<char> = text.chars().collect();
    while cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        if bytes[cursor] == '@' {
            cursor += 1;
            let name_start = cursor;
            while cursor < bytes.len() && (bytes[cursor].is_alphanumeric() || bytes[cursor] == '-')
            {
                cursor += 1;
            }
            let name: String = bytes[name_start..cursor]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            let prelude_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != '{' && bytes[cursor] != ';' {
                cursor += 1;
            }
            let prelude: String = bytes[prelude_start..cursor].iter().collect();
            if cursor < bytes.len() && bytes[cursor] == ';' {
                cursor += 1;
                if name != "page" {
                    push(
                        &mut diagnostics,
                        "ARO-CSS-002",
                        format!("Unsupported CSS at-rule @{name}"),
                    );
                }
            } else if cursor < bytes.len() {
                cursor += 1;
                let body = read_block(&bytes, &mut cursor);
                if name == "page" {
                    page_rule(&prelude, &body, &mut templates, &mut diagnostics);
                } else {
                    push(
                        &mut diagnostics,
                        "ARO-CSS-002",
                        format!("Unsupported CSS at-rule @{name}"),
                    );
                }
            }
        } else {
            let selector_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != '{' {
                cursor += 1;
            }
            let selector_text: String = bytes[selector_start..cursor].iter().collect();
            if cursor >= bytes.len() {
                break;
            }
            cursor += 1;
            let body = read_block(&bytes, &mut cursor);
            qualified_rule(&selector_text, &body, &mut styles, &mut diagnostics);
        }
    }
    if templates.is_empty() {
        templates.insert("body".to_string(), default_body_master());
    }
    let layout_spec = LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: templates,
        styles: Some(styles),
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    };
    CssCompile {
        layout_spec,
        diagnostics,
    }
}

fn strip_comments(css: &str) -> String {
    let chars: Vec<char> = css.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(chars.len());
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn read_block(chars: &[char], cursor: &mut usize) -> String {
    let mut depth = 1usize;
    let mut out = String::new();
    while *cursor < chars.len() {
        let character = chars[*cursor];
        *cursor += 1;
        if character == '{' {
            depth += 1;
            out.push(character);
        } else if character == '}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
            out.push(character);
        } else {
            out.push(character);
        }
    }
    out
}

fn default_body_master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Edges(BoxEdges {
            top: Some(Length::Integer(72)),
            right: Some(Length::Integer(72)),
            bottom: Some(Length::Integer(72)),
            left: Some(Length::Integer(72)),
            start: None,
            end: None,
        }),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
    }
}

fn page_rule(
    prelude: &str,
    body: &str,
    templates: &mut BTreeMap<String, PageMaster>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let trimmed = prelude.trim();
    let name = if trimmed.is_empty() {
        "body".to_string()
    } else if trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        trimmed.to_string()
    } else {
        push(
            diagnostics,
            "ARO-CSS-003",
            format!("Unsupported @page selector {trimmed}"),
        );
        return;
    };
    let mut master = templates.remove(&name).unwrap_or_else(default_body_master);
    for statement in top_level_statements(body) {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        if statement.starts_with('@') {
            let at_name: String = statement
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect();
            push(
                diagnostics,
                "ARO-CSS-002",
                format!("Unsupported CSS at-rule @{at_name} inside @page"),
            );
            continue;
        }
        let Some((property, value)) = statement.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim();
        match property.as_str() {
            "size" => apply_size(&mut master, value, diagnostics),
            "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
                apply_margin(&mut master, &property, value, diagnostics)
            }
            _ => push(
                diagnostics,
                "ARO-CSS-001",
                format!("Unsupported CSS property {property} in @page"),
            ),
        }
    }
    templates.insert(name, master);
}

fn apply_size(master: &mut PageMaster, value: &str, diagnostics: &mut Vec<Diagnostic>) {
    let tokens: Vec<&str> = value.split_whitespace().collect();
    let named = tokens
        .iter()
        .find(|token| matches!(token.to_ascii_lowercase().as_str(), "a4" | "letter"));
    if let Some(named_token) = named {
        let mut size = if named_token.eq_ignore_ascii_case("letter") {
            PageSize::Named(PageSizeName::Letter)
        } else {
            PageSize::Named(PageSizeName::A4)
        };
        if tokens
            .iter()
            .any(|token| token.eq_ignore_ascii_case("landscape"))
        {
            if let PageSize::Named(PageSizeName::A4) = size {
                size = PageSize::Custom(crate::common::Size {
                    width: 841.89,
                    height: 595.276,
                });
            }
        }
        master.size = size;
        return;
    }
    let lengths: Vec<Option<f64>> = tokens.iter().map(|token| length(token)).collect();
    if lengths.len() == 2 {
        if let (Some(width), Some(height)) = (lengths[0], lengths[1]) {
            master.size = PageSize::Custom(crate::common::Size { width, height });
            return;
        }
    }
    push(
        diagnostics,
        "ARO-CSS-001",
        format!("Unsupported CSS @page size {value}"),
    );
}

fn apply_margin(
    master: &mut PageMaster,
    property: &str,
    value: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(parsed) = length(value) else {
        push(
            diagnostics,
            "ARO-CSS-001",
            format!("Unsupported CSS length {value}"),
        );
        return;
    };
    let length = Length::Float(parsed);
    let edges = match &mut master.margins {
        Margins::Edges(edges) => edges,
        Margins::Single(_) => {
            master.margins = Margins::Edges(BoxEdges::default());
            match &mut master.margins {
                Margins::Edges(edges) => edges,
                Margins::Single(_) => unreachable!(),
            }
        }
    };
    match property {
        "margin" => {
            edges.top = Some(length.clone());
            edges.right = Some(length.clone());
            edges.bottom = Some(length.clone());
            edges.left = Some(length);
        }
        "margin-top" => edges.top = Some(length),
        "margin-right" => edges.right = Some(length),
        "margin-bottom" => edges.bottom = Some(length),
        "margin-left" => edges.left = Some(length),
        _ => {}
    }
}

fn top_level_statements(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '{' {
            index += 1;
            let nested = read_block(&chars, &mut index);
            current.push('{');
            current.push_str(&nested);
            current.push('}');
        } else if character == ';' {
            statements.push(std::mem::take(&mut current));
            index += 1;
        } else {
            current.push(character);
            index += 1;
        }
    }
    if !current.trim().is_empty() {
        statements.push(current);
    }
    statements
}

fn qualified_rule(
    selector_text: &str,
    body: &str,
    styles: &mut BTreeMap<String, Style>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let declarations: Vec<(String, String)> = top_level_statements(body)
        .into_iter()
        .filter_map(|statement| {
            let (property, value) = statement.split_once(':')?;
            Some((
                property.trim().to_ascii_lowercase(),
                value.trim().to_string(),
            ))
        })
        .collect();
    for raw_selector in selector_text.split(',') {
        let selector = raw_selector.trim();
        if selector.is_empty() {
            continue;
        }
        let valid = selector
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '.' || c == '#')
            && selector
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '#');
        if !valid {
            push(
                diagnostics,
                "ARO-CSS-003",
                format!("Unsupported CSS selector {selector}"),
            );
            continue;
        }
        let style = styles.entry(selector.to_string()).or_default();
        for (property, value) in &declarations {
            apply_style_declaration(style, property, value, selector, diagnostics);
        }
    }
}

fn apply_style_declaration(
    style: &mut Style,
    property: &str,
    value: &str,
    selector: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match property {
        "font-family" => {
            style.font = Some(value.trim_matches(|c| c == '"' || c == '\'').to_string())
        }
        "font-size" => match length(value) {
            Some(size) => style.size = Some(Length::Float(size)),
            None => push(
                diagnostics,
                "ARO-CSS-001",
                format!("Unsupported CSS property {property}={value} in selector {selector}"),
            ),
        },
        "color" => style.color = Some(value.to_string()),
        "text-align" => match value {
            "left" | "start" => style.align = Some(Alignment::Left),
            "right" | "end" => style.align = Some(Alignment::Right),
            "center" => style.align = Some(Alignment::Center),
            "justify" => style.align = Some(Alignment::Justify),
            _ => push(
                diagnostics,
                "ARO-CSS-001",
                format!("Unsupported CSS property {property}={value} in selector {selector}"),
            ),
        },
        _ => push(
            diagnostics,
            "ARO-CSS-001",
            format!("Unsupported CSS property {property}={value} in selector {selector}"),
        ),
    }
}

fn length(raw: &str) -> Option<f64> {
    let text = raw.trim();
    let (number, factor) = if let Some(value) = text.strip_suffix("mm") {
        (value, 2.83464567)
    } else if let Some(value) = text.strip_suffix("cm") {
        (value, 28.3464567)
    } else if let Some(value) = text.strip_suffix("in") {
        (value, 72.0)
    } else if let Some(value) = text.strip_suffix("pt") {
        (value, 1.0)
    } else if let Some(value) = text.strip_suffix("pc") {
        (value, 12.0)
    } else if let Some(value) = text.strip_suffix("px") {
        (value, 0.75)
    } else {
        (text, 1.0)
    };
    number.parse::<f64>().ok().map(|value| value * factor)
}

fn push(diagnostics: &mut Vec<Diagnostic>, code: &str, message: String) {
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
        diagnostics.push(diagnostic);
    }
}
