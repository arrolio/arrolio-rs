//! CSS Paged Media front end (mirroring the Ruby `Arrolio::Frontend::Css`,
//! extended toward the design's full CSS Paged Media feature list):
//! `@page` rules (size, margins, bleed, marks, named pages and page
//! selectors), margin boxes (`@top-left`, …) compile to regions and running
//! content, style rules compile through a small cascade (selectors,
//! specificity, `!important`, inheritance) to `Style`s and content-role
//! `Rule`s, and paged-media constructs (`string-set`, counters,
//! `target-counter`, bookmarks, `float: footnote`, page floats, root
//! multicolumn, writing modes, `@font-face`, `@media print`, `@supports`)
//! compile into `Generated`/`PageMaster` fields.
//!
//! Mapping decisions (the model is fixed; CSS constructs without a model
//! field become typed diagnostics or typed `extra` entries):
//!
//! * `@page` → `PageMaster` named `body` (unnamed), or the named page.
//!   Page selectors (`:first`, `:left`, `:right`, `:nth(n)`) derive a
//!   page master keyed `<name>:<pseudo>` (e.g. `body:first`,
//!   `chapter:left`), layered over the named/base master.
//! * Margin boxes → `RegionSpec`s named after the at-rule
//!   (`top-center`, `bottom-right`, …) with side `before`/`after`/
//!   `start`/`end`/`footnote` and positional alignment. Their `content`
//!   expressions are stored in `generated.extra["running_content"]`
//!   (master → region → `{ "raw", "parts" }`), box styles in
//!   `generated.extra["margin_box_styles"]`.
//! * `marks` has no `PageMaster` field: stored in
//!   `generated.extra["page_marks"]` (master → `["crop", "cross"]`).
//! * `@font-face` has no model field: collected in
//!   `generated.extra["font_faces"]` (`family`, `src`, …).
//! * CSS selectors map to the content-role selector grammar (`name`
//!   `(:page-pseudo)*`): element `p` → `paragraph`, `h1`..`h6` → `h1`..`h6`,
//!   `blockquote` → `quote`, `figcaption`/`caption` → `caption`, `aside` →
//!   `note`, `pre`/`code` → `code`, `ul`/`ol`/`li` → `list`, `a` → `link`,
//!   `em` → `emphasis`, `strong` → `strong`, `span` → `inline`, unknown
//!   elements keep their element name as node type; `.x` → role `x`,
//!   `#x` → role `x`; compounds pick id > single class > type. Combinators,
//!   `*` and multi-class compounds have no flat content-role equivalent:
//!   they still participate in the cascade (styles map) but emit
//!   `ARO-CSS-003`.
//! * Unsupported at-rules/properties/values still emit typed
//!   ARO-CSS-001/002/003 diagnostics; nothing is silently dropped.
//! * `line-height` unitless multipliers compile against the resolved
//!   font size into `Style.leading` (points), matching the LayoutSpec
//!   `leading` length semantics.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use serde_json::{json, Map, Value};

use crate::common::{
    Alignment, BoxEdges, BreakValue, Breaks, DecorationKind, FontStyle, FontWeight, Indent, Keep,
    Length, Space, Style, TextCombineUpright, TextOrientation, WritingMode,
};
use crate::diagnostics::{Diagnostic, Severity};
use crate::layoutspec::{
    BookmarkSpec, ColumnRule, Columns, CounterSpec, Flow, Generated, LayoutSpec, Margins,
    PageMaster, PagePseudo, PageSize, PageSizeName, RegionSide, RegionSpec, Rule, Selector,
    SelectorItem, StreamSpec, StreamTarget, StringSetSpec, TargetSpec,
};

#[derive(Debug, Clone, PartialEq)]
pub struct CssCompile {
    pub layout_spec: LayoutSpec,
    pub diagnostics: Vec<Diagnostic>,
}

/// Compiles a CSS Paged Media stylesheet into a `LayoutSpec` plus typed
/// diagnostics.
pub fn compile(css: &str) -> CssCompile {
    let mut compiler = Compiler::default();
    compiler.parse_stylesheet(css);
    compiler.finish()
}

// ---------------------------------------------------------------------------
// Scanner helpers
// ---------------------------------------------------------------------------

fn strip_comments(css: &str) -> String {
    let chars: Vec<char> = css.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.get(index + 1) {
                    out.push(*next);
                    index += 2;
                    continue;
                }
            } else if ch == q {
                quote = None;
            }
            index += 1;
        } else if ch == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index + 1 < chars.len() && !(chars[index] == '*' && chars[index + 1] == '/') {
                index += 1;
            }
            index = (index + 2).min(chars.len());
        } else {
            if ch == '"' || ch == '\'' {
                quote = Some(ch);
            }
            out.push(ch);
            index += 1;
        }
    }
    out
}

fn skip_ws(chars: &[char], cursor: &mut usize) {
    while *cursor < chars.len() && chars[*cursor].is_whitespace() {
        *cursor += 1;
    }
}

fn read_ident(chars: &[char], cursor: &mut usize) -> String {
    let start = *cursor;
    while *cursor < chars.len()
        && (chars[*cursor].is_ascii_alphanumeric()
            || chars[*cursor] == '-'
            || chars[*cursor] == '_')
    {
        *cursor += 1;
    }
    chars[start..*cursor].iter().collect()
}

/// Reads a `{ ... }` block starting after the opening brace. Returns the
/// block text and whether the closing brace was found.
fn read_block(chars: &[char], cursor: &mut usize) -> (String, bool) {
    let mut depth = 1usize;
    let mut out = String::new();
    let mut quote: Option<char> = None;
    while *cursor < chars.len() {
        let ch = chars[*cursor];
        *cursor += 1;
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.get(*cursor) {
                    out.push(*next);
                    *cursor += 1;
                }
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            '{' => {
                depth += 1;
                out.push(ch);
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (out, true);
                }
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    (out, false)
}

/// Reads up to the next top-level occurrence of `{` (returning with the
/// cursor on the brace) or, when `stop_semicolon`, `;` or `}`.
fn read_prelude(chars: &[char], cursor: &mut usize, stop_semicolon: bool) -> String {
    let start = *cursor;
    let mut paren = 0usize;
    let mut quote: Option<char> = None;
    while *cursor < chars.len() {
        let ch = chars[*cursor];
        if let Some(q) = quote {
            if ch == '\\' {
                *cursor = (*cursor + 2).min(chars.len());
                continue;
            }
            if ch == q {
                quote = None;
            }
            *cursor += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                *cursor += 1;
            }
            '(' => {
                paren += 1;
                *cursor += 1;
            }
            ')' => {
                paren = paren.saturating_sub(1);
                *cursor += 1;
            }
            '{' if paren == 0 => break,
            ';' | '}' if stop_semicolon && paren == 0 => break,
            _ => *cursor += 1,
        }
    }
    chars[start..*cursor].iter().collect()
}

fn split_top_level(raw: &str, separator: char) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut paren = 0usize;
    let mut quote: Option<char> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            current.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.get(index + 1) {
                    current.push(*next);
                    index += 2;
                    continue;
                }
            } else if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' => {
                paren += 1;
                current.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                current.push(ch);
            }
            c if c == separator && paren == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
        index += 1;
    }
    parts.push(current);
    parts
}

fn split_whitespace_top_level(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut paren = 0usize;
    let mut quote: Option<char> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            current.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.get(index + 1) {
                    current.push(*next);
                    index += 2;
                    continue;
                }
            } else if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '(' => {
                paren += 1;
                current.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                current.push(ch);
            }
            c if c.is_whitespace() && paren == 0 => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
        index += 1;
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn unquote(raw: &str) -> String {
    let text = raw.trim();
    if text.len() >= 2 {
        let starts = text.starts_with('"') || text.starts_with('\'');
        let ends = text.ends_with('"') || text.ends_with('\'');
        if starts && ends {
            return text[1..text.len() - 1].to_string();
        }
    }
    text.to_string()
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '-')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Names accepted by the LayoutSpec selector grammar.
fn is_role_name(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Parses a CSS length (non-negative) into points. Bare numbers are points.
fn length_pt(raw: &str) -> Option<f64> {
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
    let parsed = number.trim().parse::<f64>().ok()?;
    if !parsed.is_finite() || parsed < 0.0 {
        return None;
    }
    Some(parsed * factor)
}

fn parse_non_negative_f64(raw: &str) -> Option<f64> {
    let parsed = raw.trim().parse::<f64>().ok()?;
    if parsed.is_finite() && parsed >= 0.0 {
        Some(parsed)
    } else {
        None
    }
}

fn parse_positive_u32(raw: &str) -> Option<u32> {
    let value = raw.trim().parse::<u32>().ok()?;
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

fn number_value(value: f64) -> Value {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn length_value(value: f64) -> Length {
    Length::Float(value)
}

fn push_diag(diagnostics: &mut Vec<Diagnostic>, code: &str, message: String) {
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
        diagnostics.push(diagnostic);
    }
}

// ---------------------------------------------------------------------------
// Selector model and parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum SimpleSelector {
    Universal,
    Type(String),
    Class(String),
    Id(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Compound {
    parts: Vec<SimpleSelector>,
}

impl Compound {
    fn specificity(&self) -> (u32, u32, u32) {
        let mut specificity = (0u32, 0u32, 0u32);
        for part in &self.parts {
            match part {
                SimpleSelector::Id(_) => specificity.0 += 1,
                SimpleSelector::Class(_) => specificity.1 += 1,
                SimpleSelector::Type(_) => specificity.2 += 1,
                SimpleSelector::Universal => {}
            }
        }
        specificity
    }

    fn type_name(&self) -> Option<&str> {
        self.parts.iter().find_map(|part| match part {
            SimpleSelector::Type(name) => Some(name.as_str()),
            _ => None,
        })
    }

    fn id(&self) -> Option<&str> {
        self.parts.iter().find_map(|part| match part {
            SimpleSelector::Id(name) => Some(name.as_str()),
            _ => None,
        })
    }

    fn has_class(&self, name: &str) -> bool {
        self.parts
            .iter()
            .any(|part| matches!(part, SimpleSelector::Class(class) if class == name))
    }

    fn display(&self) -> String {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                SimpleSelector::Universal => out.push('*'),
                SimpleSelector::Type(name) => out.push_str(name),
                SimpleSelector::Class(name) => {
                    out.push('.');
                    out.push_str(name);
                }
                SimpleSelector::Id(name) => {
                    out.push('#');
                    out.push_str(name);
                }
            }
        }
        out
    }

    fn matches_target(&self, target: &Compound) -> bool {
        if self.parts.is_empty() {
            return false;
        }
        for part in &self.parts {
            match part {
                SimpleSelector::Universal => {}
                SimpleSelector::Type(name) => match target.type_name() {
                    Some(target_type) if target_type.eq_ignore_ascii_case(name) => {}
                    _ => return false,
                },
                SimpleSelector::Class(name) => {
                    if !target.has_class(name) {
                        return false;
                    }
                }
                SimpleSelector::Id(name) => {
                    if target.id() != Some(name.as_str()) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    /// Connection to the previous compound; `None` for the first segment.
    combinator: Option<Combinator>,
    compound: Compound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ComplexSelector {
    segments: Vec<Segment>,
}

impl ComplexSelector {
    fn specificity(&self) -> (u32, u32, u32) {
        let mut total = (0u32, 0u32, 0u32);
        for segment in &self.segments {
            let part = segment.compound.specificity();
            total.0 += part.0;
            total.1 += part.1;
            total.2 += part.2;
        }
        total
    }

    fn canonical_text(&self) -> String {
        let mut out = String::new();
        for (index, segment) in self.segments.iter().enumerate() {
            if index > 0 {
                match segment.combinator {
                    Some(Combinator::Child) => out.push_str(" > "),
                    _ => out.push(' '),
                }
            }
            out.push_str(&segment.compound.display());
        }
        out
    }

    fn canonical_prefix(&self, count: usize) -> String {
        let mut out = String::new();
        for (index, segment) in self.segments.iter().take(count).enumerate() {
            if index > 0 {
                match segment.combinator {
                    Some(Combinator::Child) => out.push_str(" > "),
                    _ => out.push(' '),
                }
            }
            out.push_str(&segment.compound.display());
        }
        out
    }

    fn matches_target(&self, target: &ComplexSelector) -> bool {
        fn match_at(
            rule: &ComplexSelector,
            target: &ComplexSelector,
            rule_index: usize,
            target_index: usize,
        ) -> bool {
            if !rule.segments[rule_index]
                .compound
                .matches_target(&target.segments[target_index].compound)
            {
                return false;
            }
            if rule_index == 0 {
                return true;
            }
            match rule.segments[rule_index].combinator {
                Some(Combinator::Child) => {
                    target_index > 0
                        && target.segments[target_index].combinator == Some(Combinator::Child)
                        && match_at(rule, target, rule_index - 1, target_index - 1)
                }
                Some(Combinator::Descendant) => (0..target_index)
                    .rev()
                    .any(|index| match_at(rule, target, rule_index - 1, index)),
                None => false,
            }
        }
        if self.segments.is_empty() || target.segments.is_empty() {
            return false;
        }
        match_at(
            self,
            target,
            self.segments.len() - 1,
            target.segments.len() - 1,
        )
    }
}

fn parse_complex_selector(raw: &str) -> Result<ComplexSelector, ()> {
    let chars: Vec<char> = raw.trim().chars().collect();
    if chars.is_empty() {
        return Err(());
    }
    let mut segments: Vec<Segment> = Vec::new();
    let mut current = Compound::default();
    let mut combinator_for_current: Option<Combinator> = None;
    let mut saw_ws = false;
    let mut index = 0usize;
    let flush = |segments: &mut Vec<Segment>,
                 current: &mut Compound,
                 combinator_for_current: &mut Option<Combinator>|
     -> Result<(), ()> {
        if current.parts.is_empty() {
            return Err(());
        }
        let combinator = if segments.is_empty() {
            if combinator_for_current.is_some() {
                return Err(());
            }
            None
        } else {
            Some(
                combinator_for_current
                    .take()
                    .unwrap_or(Combinator::Descendant),
            )
        };
        let taken = std::mem::take(current);
        segments.push(Segment {
            combinator,
            compound: taken,
        });
        Ok(())
    };
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            if !current.parts.is_empty() {
                saw_ws = true;
            }
            index += 1;
            continue;
        }
        if ch == '>' {
            if current.parts.is_empty() {
                return Err(());
            }
            flush(&mut segments, &mut current, &mut combinator_for_current)?;
            combinator_for_current = Some(Combinator::Child);
            saw_ws = false;
            index += 1;
            continue;
        }
        if ch == ',' || ch == ':' || ch == '[' || ch == ']' || ch == '+' || ch == '~' || ch == '=' {
            return Err(());
        }
        if current.parts.is_empty() && !segments.is_empty() && combinator_for_current.is_none() {
            combinator_for_current = Some(if saw_ws {
                Combinator::Descendant
            } else {
                return Err(());
            });
        }
        if !current.parts.is_empty() && saw_ws {
            flush(&mut segments, &mut current, &mut combinator_for_current)?;
            combinator_for_current = Some(Combinator::Descendant);
        }
        saw_ws = false;
        match ch {
            '*' => {
                current.parts.push(SimpleSelector::Universal);
                index += 1;
            }
            '.' | '#' => {
                let is_id = ch == '#';
                index += 1;
                let start = index;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric()
                        || chars[index] == '-'
                        || chars[index] == '_')
                {
                    index += 1;
                }
                if index == start {
                    return Err(());
                }
                let name: String = chars[start..index].iter().collect();
                if is_id {
                    current.parts.push(SimpleSelector::Id(name));
                } else {
                    current.parts.push(SimpleSelector::Class(name));
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                if current
                    .parts
                    .iter()
                    .any(|part| matches!(part, SimpleSelector::Type(_)))
                {
                    return Err(());
                }
                let start = index;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric()
                        || chars[index] == '-'
                        || chars[index] == '_')
                {
                    index += 1;
                }
                let name: String = chars[start..index].iter().collect();
                current
                    .parts
                    .push(SimpleSelector::Type(name.to_ascii_lowercase()));
            }
            _ => return Err(()),
        }
    }
    if current.parts.is_empty() {
        return Err(());
    }
    flush(&mut segments, &mut current, &mut combinator_for_current)?;
    Ok(ComplexSelector { segments })
}

fn element_role(name: &str) -> &str {
    match name {
        "p" => "paragraph",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => name,
        "blockquote" => "quote",
        "caption" | "figcaption" => "caption",
        "figure" => "figure",
        "aside" => "note",
        "pre" | "code" => "code",
        "ul" | "ol" | "li" => "list",
        "a" => "link",
        "em" => "emphasis",
        "strong" => "strong",
        "span" => "inline",
        "dt" => "term",
        "dd" => "definition",
        "tr" => "table-row",
        "td" | "th" => "table-cell",
        "body" => "body",
        other => other,
    }
}

/// Maps a CSS selector to a LayoutSpec content-role selector. Returns
/// `None` when the flat `name (:page-pseudo)*` grammar cannot express it
/// (combinators, universal selectors, multi-class compounds).
fn selector_role(selector: &ComplexSelector) -> Option<Selector> {
    if selector.segments.len() != 1 {
        return None;
    }
    let compound = &selector.segments[0].compound;
    let mut id: Option<&str> = None;
    let mut class: Option<&str> = None;
    let mut class_count = 0usize;
    let mut type_name: Option<&str> = None;
    for part in &compound.parts {
        match part {
            SimpleSelector::Id(name) => id = Some(name),
            SimpleSelector::Class(name) => {
                class = Some(name);
                class_count += 1;
            }
            SimpleSelector::Type(name) => type_name = Some(name),
            SimpleSelector::Universal => {}
        }
    }
    let role = if let Some(name) = id {
        name.to_string()
    } else if class_count == 1 {
        class.unwrap_or_default().to_string()
    } else if class_count > 1 {
        return None;
    } else {
        element_role(type_name?).to_string()
    };
    if !is_role_name(&role) {
        return None;
    }
    let selector = Selector {
        items: vec![SelectorItem {
            name: role,
            pseudos: Vec::new(),
        }],
    };
    // Re-validate through the grammar to guarantee schema conformance.
    Selector::from_str(&selector.to_string()).ok()
}

// ---------------------------------------------------------------------------
// Cascade model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum LineHeightValue {
    Multiplier(f64),
    Length(f64),
}

#[derive(Debug, Clone, PartialEq)]
enum SlotValue {
    Text(String),
    TextList(Vec<String>),
    LengthPt(f64),
    LineHeight(LineHeightValue),
    FontWeight(FontWeight),
    FontStyle(FontStyle),
    Align(Alignment),
    Decoration(DecorationKind),
    WritingMode(WritingMode),
    TextOrientation(TextOrientation),
    CombineUpright(Option<TextCombineUpright>),
    Break(BreakValue),
    Bool(bool),
    Uint(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    important: bool,
    specificity: (u32, u32, u32),
    order: usize,
}

#[derive(Debug, Clone)]
struct ParsedDeclaration {
    slot: String,
    value: SlotValue,
    important: bool,
    order: usize,
}

#[derive(Debug, Clone)]
struct StyleRule {
    selector: ComplexSelector,
    declarations: Vec<ParsedDeclaration>,
}

struct DeclarationContext<'a> {
    selector_text: &'a str,
    selector: &'a ComplexSelector,
    role: Option<&'a Selector>,
    specificity: (u32, u32, u32),
}

#[derive(Debug, Clone)]
struct BookmarkState {
    level: Option<(Priority, Option<u32>)>,
    label: Option<(Priority, String)>,
}

#[derive(Debug, Clone)]
struct FontFace {
    family: String,
    src: Option<String>,
    weight: Option<String>,
    style: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct RunningContent {
    raw: String,
    parts: Vec<Value>,
}

#[derive(Debug, Clone, Default)]
struct PageAccumulator {
    size: Option<PageSize>,
    margin_top: Option<Length>,
    margin_right: Option<Length>,
    margin_bottom: Option<Length>,
    margin_left: Option<Length>,
    margin_start: Option<Length>,
    margin_end: Option<Length>,
    bleed: Option<Margins>,
    column_count: Option<u32>,
    column_gap: Option<Length>,
    column_width: Option<Length>,
    column_rule_width: Option<Length>,
    column_rule_color: Option<String>,
    column_rule_style: Option<String>,
    regions: BTreeMap<String, RegionSpec>,
    running_content: BTreeMap<String, RunningContent>,
    region_styles: BTreeMap<String, Style>,
    marks: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
struct NestedAtRule {
    name: String,
    body: Option<String>,
    closed: bool,
}

struct ContentEffects {
    counters: Vec<(String, Option<String>)>,
    targets: Vec<TargetRequest>,
}

struct TargetRequest {
    attribute: String,
    counter: String,
    style: Option<String>,
}

#[derive(Default)]
struct Compiler {
    diagnostics: Vec<Diagnostic>,
    order: usize,
    rules: Vec<StyleRule>,
    selector_order: Vec<String>,
    selector_objects: BTreeMap<String, ComplexSelector>,
    selector_roles: BTreeMap<String, Option<Selector>>,
    reported_selectors: BTreeSet<String>,
    page_accumulators: BTreeMap<String, PageAccumulator>,
    font_faces: Vec<FontFace>,
    counters: BTreeMap<String, CounterSpec>,
    counter_increments: Vec<Value>,
    string_sets: BTreeMap<(String, String), (Priority, StringSetSpec)>,
    targets: Vec<TargetSpec>,
    target_keys: BTreeSet<String>,
    bookmarks: BTreeMap<String, BookmarkState>,
    streams: BTreeMap<String, StreamSpec>,
    /// Running element names declared by `position: running(<name>)`
    /// rules; `content: element(<name>)` references are validated
    /// against this set at finalize time.
    running_names: BTreeSet<String>,
}

impl Compiler {
    fn diag(&mut self, code: &str, message: String) {
        push_diag(&mut self.diagnostics, code, message);
    }

    fn parse_stylesheet(&mut self, css: &str) {
        let stripped = strip_comments(css);
        let chars: Vec<char> = stripped.chars().collect();
        let mut cursor = 0usize;
        self.parse_chars(&chars, &mut cursor);
    }

    fn parse_chars(&mut self, chars: &[char], cursor: &mut usize) {
        while *cursor < chars.len() {
            skip_ws(chars, cursor);
            if *cursor >= chars.len() {
                break;
            }
            if chars[*cursor] == '}' {
                *cursor += 1;
                self.diag(
                    "ARO-CSS-003",
                    "Malformed CSS rule: unexpected }".to_string(),
                );
                continue;
            }
            if chars[*cursor] == '@' {
                *cursor += 1;
                let name = read_ident(chars, cursor).to_ascii_lowercase();
                if name.is_empty() {
                    self.diag("ARO-CSS-002", "Malformed CSS at-rule".to_string());
                    continue;
                }
                let prelude = read_prelude(chars, cursor, true);
                if *cursor >= chars.len() {
                    self.diag("ARO-CSS-002", format!("Unterminated @{name} rule"));
                    break;
                }
                if chars[*cursor] == ';' {
                    *cursor += 1;
                    self.handle_at_rule(&name, &prelude, None);
                } else if chars[*cursor] == '{' {
                    *cursor += 1;
                    let (body, closed) = read_block(chars, cursor);
                    if !closed {
                        self.diag("ARO-CSS-002", "Unterminated CSS block".to_string());
                    }
                    self.handle_at_rule(&name, &prelude, Some(&body));
                } else {
                    *cursor += 1;
                    self.diag("ARO-CSS-002", format!("Malformed CSS at-rule @{name}"));
                }
                continue;
            }
            let selector_text = read_prelude(chars, cursor, true);
            let trimmed = selector_text.trim().to_string();
            if *cursor >= chars.len() {
                if !trimmed.is_empty() {
                    self.diag("ARO-CSS-003", format!("Malformed CSS rule: {trimmed}"));
                }
                break;
            }
            if chars[*cursor] != '{' {
                if !trimmed.is_empty() {
                    self.diag("ARO-CSS-003", format!("Malformed CSS rule: {trimmed}"));
                }
                *cursor += 1;
                continue;
            }
            *cursor += 1;
            let (body, closed) = read_block(chars, cursor);
            if !closed {
                self.diag("ARO-CSS-002", "Unterminated CSS block".to_string());
            }
            if !trimmed.is_empty() {
                self.qualified_rule(&trimmed, &body);
            }
        }
    }

    fn handle_at_rule(&mut self, name: &str, prelude: &str, body: Option<&str>) {
        match name {
            "page" => {
                if let Some(body) = body {
                    self.page_rule(prelude, body);
                } else {
                    self.diag("ARO-CSS-002", "Unterminated @page rule".to_string());
                }
            }
            "media" => {
                if let Some(body) = body {
                    if media_matches_print(prelude) {
                        self.parse_nested_stylesheet(body);
                    } else {
                        self.diag(
                            "ARO-CSS-002",
                            format!("Unsupported CSS media query @media {}", prelude.trim()),
                        );
                    }
                } else {
                    self.diag("ARO-CSS-002", "Unterminated @media rule".to_string());
                }
            }
            "supports" => {
                if let Some(body) = body {
                    // Support queries are assumed satisfied: the evaluator
                    // compiles the inner rules into the model.
                    self.parse_nested_stylesheet(body);
                } else {
                    self.diag("ARO-CSS-002", "Unterminated @supports rule".to_string());
                }
            }
            "font-face" => {
                if let Some(body) = body {
                    self.font_face(body);
                } else {
                    self.diag("ARO-CSS-002", "Unterminated @font-face rule".to_string());
                }
            }
            other => self.diag("ARO-CSS-002", format!("Unsupported CSS at-rule @{other}")),
        }
    }

    fn parse_nested_stylesheet(&mut self, body: &str) {
        let stripped = strip_comments(body);
        let chars: Vec<char> = stripped.chars().collect();
        let mut cursor = 0usize;
        self.parse_chars(&chars, &mut cursor);
    }

    fn font_face(&mut self, body: &str) {
        let (declarations, _) = parse_block_items(body);
        let mut family: Option<String> = None;
        let mut src: Option<String> = None;
        let mut weight: Option<String> = None;
        let mut style: Option<String> = None;
        for chunk in declarations {
            let Some((property, value, _)) = split_declaration_text(&chunk) else {
                self.diag(
                    "ARO-CSS-001",
                    "Malformed CSS declaration in @font-face".to_string(),
                );
                continue;
            };
            match property.as_str() {
                "font-family" => {
                    let first = split_top_level(&value, ',')
                        .into_iter()
                        .next()
                        .unwrap_or_default();
                    family = Some(unquote(&first));
                }
                "src" => src = Some(value.trim().to_string()),
                "font-weight" => weight = Some(value.trim().to_string()),
                "font-style" => style = Some(value.trim().to_string()),
                other => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property {other} in @font-face"),
                ),
            }
        }
        if let Some(family) = family.filter(|family| !family.is_empty()) {
            self.font_faces.push(FontFace {
                family,
                src,
                weight,
                style,
            });
        } else {
            self.diag(
                "ARO-CSS-001",
                "@font-face requires a font-family declaration".to_string(),
            );
        }
    }

    fn qualified_rule(&mut self, selector_text: &str, body: &str) {
        let (declaration_chunks, _) = parse_block_items(body);
        let mut raw_declarations = Vec::new();
        for chunk in &declaration_chunks {
            match split_declaration_text(chunk) {
                Some(parsed) => raw_declarations.push(parsed),
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Malformed CSS declaration in selector {selector_text}"),
                ),
            }
        }
        for raw_selector in split_top_level(selector_text, ',') {
            let candidate = raw_selector.trim();
            if candidate.is_empty() {
                continue;
            }
            let selector = match parse_complex_selector(candidate) {
                Ok(selector) => selector,
                Err(()) => {
                    if self.reported_selectors.insert(candidate.to_string()) {
                        self.diag(
                            "ARO-CSS-003",
                            format!("Unsupported CSS selector {candidate}"),
                        );
                    }
                    continue;
                }
            };
            let key = selector.canonical_text();
            let role = selector_role(&selector);
            if role.is_none() && self.reported_selectors.insert(key.clone()) {
                self.diag(
                    "ARO-CSS-003",
                    format!("CSS selector {key} has no content-role selector equivalent"),
                );
            }
            if !self.selector_objects.contains_key(&key) {
                self.selector_objects.insert(key.clone(), selector.clone());
                self.selector_roles.insert(key.clone(), role.clone());
                self.selector_order.push(key.clone());
            }
            let specificity = selector.specificity();
            let mut declarations = Vec::new();
            for (property, value, important) in &raw_declarations {
                self.apply_raw_declaration(
                    &DeclarationContext {
                        selector_text: &key,
                        selector: &selector,
                        role: role.as_ref(),
                        specificity,
                    },
                    property,
                    value,
                    *important,
                    &mut declarations,
                );
            }
            self.rules.push(StyleRule {
                selector,
                declarations,
            });
        }
    }

    fn apply_raw_declaration(
        &mut self,
        context: &DeclarationContext<'_>,
        property: &str,
        value: &str,
        important: bool,
        declarations: &mut Vec<ParsedDeclaration>,
    ) {
        self.order += 1;
        let order = self.order;
        match property {
            "string-set" => {
                if let Some(role) = context.role {
                    self.parse_string_set(role, value, important, context.specificity, order);
                }
                return;
            }
            "counter-reset" => {
                self.parse_counter_reset(value);
                return;
            }
            "counter-increment" => {
                self.parse_counter_increment(value, context.role);
                return;
            }
            "bookmark-level" => {
                if let Some(role) = context.role {
                    self.parse_bookmark_level(role, value, important, context.specificity, order);
                }
                return;
            }
            "bookmark-label" => {
                if let Some(role) = context.role {
                    self.parse_bookmark_label(role, value, important, context.specificity, order);
                }
                return;
            }
            "content" => {
                match parse_content_expression(value) {
                    Ok((_parts, effects)) => {
                        self.apply_content_effects(context.selector, context.role, &effects);
                        declarations.push(ParsedDeclaration {
                            slot: "content".to_string(),
                            value: SlotValue::Text(value.trim().to_string()),
                            important,
                            order,
                        });
                    }
                    Err(message) => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property content={value} in selector {}: {message}",
                            context.selector_text
                        ),
                    ),
                }
                return;
            }
            _ => {}
        }
        match parse_style_property(property, value) {
            Ok(parsed) => {
                for (slot, slot_value) in parsed {
                    if slot == "running" {
                        if let SlotValue::Text(name) = &slot_value {
                            self.running_names.insert(name.clone());
                        }
                    }
                    declarations.push(ParsedDeclaration {
                        slot,
                        value: slot_value,
                        important,
                        order,
                    });
                }
            }
            Err(parse_problem) => self.diag(
                "ARO-CSS-001",
                format!(
                    "Unsupported CSS property {property}={value} in selector {}{}",
                    context.selector_text,
                    parse_problem.suffix()
                ),
            ),
        }
    }

    fn parse_string_set(
        &mut self,
        role: &Selector,
        value: &str,
        important: bool,
        specificity: (u32, u32, u32),
        order: usize,
    ) {
        let role_key = role.to_string();
        let priority = Priority {
            important,
            specificity,
            order,
        };
        for chunk in split_top_level(value, ',') {
            let chunk = chunk.trim();
            if chunk.is_empty() {
                continue;
            }
            let mut tokens = chunk.splitn(2, char::is_whitespace);
            let Some(name_raw) = tokens.next() else {
                continue;
            };
            let name = name_raw.trim();
            if !is_role_name(name) {
                self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property string-set={value}"),
                );
                continue;
            }
            let expression = tokens.next().unwrap_or("").trim();
            if expression.is_empty() {
                self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property string-set={value}"),
                );
                continue;
            }
            let stored = if expression.eq_ignore_ascii_case("content()") {
                None
            } else if expression.starts_with('"') || expression.starts_with('\'') {
                Some(unquote(expression))
            } else {
                Some(expression.to_string())
            };
            let spec = StringSetSpec {
                name: name.to_string(),
                selector: role.clone(),
                value: stored,
            };
            let key = (role_key.clone(), name.to_string());
            let replace = match self.string_sets.get(&key) {
                Some((existing, _)) => priority >= *existing,
                None => true,
            };
            if replace {
                self.string_sets.insert(key, (priority, spec));
            }
        }
    }

    fn ensure_counter(&mut self, name: &str, style: Option<&str>, initial: Option<i64>) {
        if name.is_empty() {
            return;
        }
        let entry = self
            .counters
            .entry(name.to_string())
            .or_insert_with(|| CounterSpec {
                name: name.to_string(),
                style: None,
                initial: None,
            });
        if let Some(style) = style.filter(|style| !style.is_empty()) {
            if entry.style.is_none() {
                entry.style = Some(style.to_string());
            }
        }
        if let Some(initial) = initial {
            entry.initial = Some(initial);
        }
    }

    fn parse_counter_reset(&mut self, value: &str) {
        let tokens = split_whitespace_top_level(value);
        let mut index = 0;
        while index < tokens.len() {
            let name = tokens[index].trim();
            index += 1;
            if name.eq_ignore_ascii_case("none") {
                continue;
            }
            if !is_ident(name) {
                self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property counter-reset={value}"),
                );
                continue;
            }
            let mut initial = 0i64;
            if index < tokens.len() {
                if let Ok(parsed) = tokens[index].trim().parse::<i64>() {
                    initial = parsed;
                    index += 1;
                }
            }
            let style = self.counters.get(name).and_then(|spec| spec.style.clone());
            self.ensure_counter(name, style.as_deref(), Some(initial));
        }
    }

    fn parse_counter_increment(&mut self, value: &str, role: Option<&Selector>) {
        let tokens = split_whitespace_top_level(value);
        let mut index = 0;
        while index < tokens.len() {
            let name = tokens[index].trim();
            index += 1;
            if name.eq_ignore_ascii_case("none") {
                continue;
            }
            if !is_ident(name) {
                self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property counter-increment={value}"),
                );
                continue;
            }
            let mut increment = 1i64;
            if index < tokens.len() {
                if let Ok(parsed) = tokens[index].trim().parse::<i64>() {
                    increment = parsed;
                    index += 1;
                }
            }
            if !self.counters.contains_key(name) {
                self.ensure_counter(name, None, None);
            }
            let mut entry = Map::new();
            entry.insert("name".to_string(), Value::String(name.to_string()));
            entry.insert("increment".to_string(), Value::from(increment));
            if let Some(role) = role {
                entry.insert("selector".to_string(), Value::String(role.to_string()));
            }
            self.counter_increments.push(Value::Object(entry));
        }
    }

    fn parse_bookmark_level(
        &mut self,
        role: &Selector,
        value: &str,
        important: bool,
        specificity: (u32, u32, u32),
        order: usize,
    ) {
        let key = role.to_string();
        let priority = Priority {
            important,
            specificity,
            order,
        };
        let level = if value.trim().eq_ignore_ascii_case("none") {
            None
        } else {
            match parse_positive_u32(value) {
                Some(level) => Some(level),
                None => {
                    self.diag(
                        "ARO-CSS-001",
                        format!("Unsupported CSS property bookmark-level={value}"),
                    );
                    return;
                }
            }
        };
        let state = self.bookmarks.entry(key).or_insert(BookmarkState {
            level: None,
            label: None,
        });
        let replace = state
            .level
            .as_ref()
            .is_none_or(|(existing, _)| priority >= *existing);
        if replace {
            state.level = Some((priority, level));
        }
    }

    fn parse_bookmark_label(
        &mut self,
        role: &Selector,
        value: &str,
        important: bool,
        specificity: (u32, u32, u32),
        order: usize,
    ) {
        let key = role.to_string();
        let priority = Priority {
            important,
            specificity,
            order,
        };
        let label = bookmark_label_text(value);
        let state = self.bookmarks.entry(key).or_insert(BookmarkState {
            level: None,
            label: None,
        });
        let replace = state
            .label
            .as_ref()
            .is_none_or(|(existing, _)| priority >= *existing);
        if replace {
            state.label = Some((priority, label));
        }
    }

    fn apply_content_effects(
        &mut self,
        selector: &ComplexSelector,
        role: Option<&Selector>,
        effects: &ContentEffects,
    ) {
        for (name, style) in &effects.counters {
            let existing = self.counters.get(name).and_then(|spec| spec.style.clone());
            let style = style.clone().or(existing);
            self.ensure_counter(name, style.as_deref(), None);
        }
        for request in &effects.targets {
            let existing = self
                .counters
                .get(&request.counter)
                .and_then(|spec| spec.style.clone());
            let style = request.style.clone().or(existing);
            self.ensure_counter(&request.counter, style.as_deref(), None);
            let (name, owner_selector) = match role {
                Some(role) => (role.to_string(), role.clone()),
                None => {
                    let fallback = selector_role(selector);
                    let Some(fallback) = fallback else {
                        continue;
                    };
                    (fallback.to_string(), fallback)
                }
            };
            self.add_target(name, owner_selector, request);
        }
    }

    fn add_target(&mut self, name: String, selector: Selector, request: &TargetRequest) {
        let mut extra = Map::new();
        extra.insert(
            "attribute".to_string(),
            Value::String(request.attribute.clone()),
        );
        extra.insert(
            "counter".to_string(),
            Value::String(request.counter.clone()),
        );
        if let Some(style) = &request.style {
            extra.insert("format".to_string(), Value::String(style.clone()));
        }
        let key = format!(
            "{name}|{selector}|{}|{}|{:?}",
            request.attribute, request.counter, request.style
        );
        if !self.target_keys.insert(key) {
            return;
        }
        self.targets.push(TargetSpec {
            name,
            selector,
            extra,
        });
    }

    fn add_stream(&mut self, flow: Flow, target: Vec<String>) {
        let target = if target.len() == 1 {
            StreamTarget::Name(target[0].clone())
        } else {
            StreamTarget::Chain(target)
        };
        let key = format!("{flow}|{target:?}");
        self.streams
            .entry(key)
            .or_insert(StreamSpec { flow, target });
    }
}

fn media_matches_print(prelude: &str) -> bool {
    let trimmed = prelude.trim();
    if trimmed.is_empty() {
        return true;
    }
    for query in split_top_level(trimmed, ',') {
        let query = query.trim();
        if query.is_empty() {
            return true;
        }
        let mut tokens = query.split_whitespace();
        let first = tokens.next().unwrap_or("");
        if first.eq_ignore_ascii_case("not") {
            continue;
        }
        let media_type = if first.eq_ignore_ascii_case("only") {
            tokens.next().unwrap_or("")
        } else {
            first
        };
        if media_type.is_empty()
            || media_type.eq_ignore_ascii_case("print")
            || media_type.eq_ignore_ascii_case("all")
        {
            return true;
        }
    }
    false
}

fn parse_block_items(body: &str) -> (Vec<String>, Vec<NestedAtRule>) {
    let chars: Vec<char> = body.chars().collect();
    let mut cursor = 0usize;
    let mut declarations = Vec::new();
    let mut nested = Vec::new();
    while cursor < chars.len() {
        skip_ws(&chars, &mut cursor);
        if cursor >= chars.len() {
            break;
        }
        if chars[cursor] == ';' {
            cursor += 1;
            continue;
        }
        if chars[cursor] == '@' {
            cursor += 1;
            let name = read_ident(&chars, &mut cursor).to_ascii_lowercase();
            let prelude = read_prelude(&chars, &mut cursor, true);
            if cursor >= chars.len() {
                let _ = prelude;
                nested.push(NestedAtRule {
                    name,
                    body: None,
                    closed: false,
                });
                break;
            }
            if chars[cursor] == ';' {
                cursor += 1;
                let _ = prelude;
                nested.push(NestedAtRule {
                    name,
                    body: None,
                    closed: true,
                });
            } else if chars[cursor] == '{' {
                cursor += 1;
                let (block, closed) = read_block(&chars, &mut cursor);
                let _ = prelude;
                nested.push(NestedAtRule {
                    name,
                    body: Some(block),
                    closed,
                });
            } else {
                cursor += 1;
            }
            continue;
        }
        let start = cursor;
        let mut paren = 0usize;
        let mut quote: Option<char> = None;
        while cursor < chars.len() {
            let ch = chars[cursor];
            if let Some(q) = quote {
                if ch == '\\' {
                    cursor = (cursor + 2).min(chars.len());
                    continue;
                }
                if ch == q {
                    quote = None;
                }
                cursor += 1;
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    cursor += 1;
                }
                '(' => {
                    paren += 1;
                    cursor += 1;
                }
                ')' => {
                    paren = paren.saturating_sub(1);
                    cursor += 1;
                }
                ';' if paren == 0 => break,
                _ => cursor += 1,
            }
        }
        let text: String = chars[start..cursor].iter().collect();
        if cursor < chars.len() && chars[cursor] == ';' {
            cursor += 1;
        }
        if !text.trim().is_empty() {
            declarations.push(text);
        }
    }
    (declarations, nested)
}

fn split_declaration_text(chunk: &str) -> Option<(String, String, bool)> {
    let chars: Vec<char> = chunk.chars().collect();
    let mut quote: Option<char> = None;
    let mut paren = 0usize;
    let mut colon: Option<usize> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            if ch == '\\' {
                index += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            ':' if paren == 0 && colon.is_none() => {
                colon = Some(index);
                index += 1;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    let colon = colon?;
    let property: String = chars[..colon]
        .iter()
        .collect::<String>()
        .trim()
        .to_ascii_lowercase();
    if property.is_empty() {
        return None;
    }
    let raw_value: String = chars[colon + 1..].iter().collect();
    let mut value = raw_value.trim().to_string();
    let mut important = false;
    let lower = value.to_ascii_lowercase();
    if let Some(position) = lower.rfind('!') {
        if lower[position + 1..].trim() == "important" {
            important = true;
            value = value[..position].trim_end().to_string();
        }
    }
    Some((property, value, important))
}

#[derive(Debug)]
enum PropertyProblem {
    Unsupported,
    Invalid,
}

impl PropertyProblem {
    fn suffix(&self) -> &'static str {
        match self {
            PropertyProblem::Unsupported => "",
            PropertyProblem::Invalid => " (unsupported value)",
        }
    }
}

/// Parses the `column-rule` shorthand (`width || style || color`, in any
/// order) into its three longhand values — width in points, the style
/// keyword and the colour token. Returns `None` when a token is not a
/// length, a supported style keyword or a colour token.
fn parse_column_rule_shorthand(
    value: &str,
) -> Option<(Option<f64>, Option<String>, Option<String>)> {
    let tokens = split_whitespace_top_level(value);
    if tokens.is_empty() {
        return None;
    }
    let mut width = None;
    let mut style = None;
    let mut color = None;
    for token in tokens {
        let lower = token.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "solid" | "dashed" | "dotted" | "double" | "none"
        ) {
            if style.is_some() {
                return None;
            }
            style = Some(lower);
        } else if let Some(length) = length_pt(&token) {
            if width.is_some() {
                return None;
            }
            width = Some(length);
        } else if token.starts_with('#')
            || token.contains('(')
            || (!token.is_empty() && token.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        {
            if color.is_some() {
                return None;
            }
            color = Some(token);
        } else {
            return None;
        }
    }
    Some((width, style, color))
}

/// Parses the CSS `position` property: `running(<name>)` declares a
/// running element (`running` slot); every other position value is
/// unsupported. A malformed `running()` argument is invalid.
fn parse_position_property(value: &str) -> Result<Vec<(String, SlotValue)>, PropertyProblem> {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"running(") {
        if bytes.len() < 9 || bytes[bytes.len() - 1] != b')' {
            return Err(PropertyProblem::Invalid);
        }
        let name = trimmed[8..trimmed.len() - 1].trim();
        if is_ident(name) {
            return Ok(vec![(
                "running".to_string(),
                SlotValue::Text(name.to_string()),
            )]);
        }
        return Err(PropertyProblem::Invalid);
    }
    Err(PropertyProblem::Unsupported)
}

fn parse_style_property(
    property: &str,
    value: &str,
) -> Result<Vec<(String, SlotValue)>, PropertyProblem> {
    let trimmed = value.trim();
    let single =
        |slot: &str, slot_value: SlotValue| -> Result<Vec<(String, SlotValue)>, PropertyProblem> {
            Ok(vec![(slot.to_string(), slot_value)])
        };
    match property {
        "font-family" => {
            let families: Vec<String> = split_top_level(trimmed, ',')
                .into_iter()
                .map(|family| unquote(&family))
                .filter(|family| !family.is_empty())
                .collect();
            if families.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                Ok(vec![
                    ("font".to_string(), SlotValue::Text(families[0].clone())),
                    (
                        "font_fallbacks".to_string(),
                        SlotValue::TextList(families[1..].to_vec()),
                    ),
                ])
            }
        }
        "font-size" => match length_pt(trimmed) {
            Some(size) => single("size", SlotValue::LengthPt(size)),
            None => Err(PropertyProblem::Invalid),
        },
        "line-height" => match parse_line_height(trimmed) {
            Some(line_height) => single("leading", SlotValue::LineHeight(line_height)),
            None => Err(PropertyProblem::Invalid),
        },
        "color" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("color", SlotValue::Text(trimmed.to_string()))
            }
        }
        "background-color" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("background_color", SlotValue::Text(trimmed.to_string()))
            }
        }
        "font-weight" => {
            let lower = trimmed.to_ascii_lowercase();
            match lower.as_str() {
                "normal" | "bold" | "bolder" | "lighter" => single(
                    "font_weight",
                    SlotValue::FontWeight(FontWeight::Name(lower)),
                ),
                other => match other.parse::<f64>() {
                    Ok(number) if number.is_finite() && (0.0..=1000.0).contains(&number) => single(
                        "font_weight",
                        SlotValue::FontWeight(FontWeight::Number(number)),
                    ),
                    _ => Err(PropertyProblem::Invalid),
                },
            }
        }
        "font-style" => match trimmed.to_ascii_lowercase().as_str() {
            "normal" => single("font_style", SlotValue::FontStyle(FontStyle::Normal)),
            "italic" => single("font_style", SlotValue::FontStyle(FontStyle::Italic)),
            "oblique" => single("font_style", SlotValue::FontStyle(FontStyle::Oblique)),
            _ => Err(PropertyProblem::Invalid),
        },
        "text-align" => match parse_alignment(trimmed) {
            Some(align) => single("align", SlotValue::Align(align)),
            None => Err(PropertyProblem::Invalid),
        },
        "text-decoration" => match trimmed.to_ascii_lowercase().as_str() {
            "underline" => single(
                "decoration",
                SlotValue::Decoration(DecorationKind::Underline),
            ),
            "overline" => single(
                "decoration",
                SlotValue::Decoration(DecorationKind::Overline),
            ),
            "none" => Ok(Vec::new()),
            _ => Err(PropertyProblem::Invalid),
        },
        "text-indent" => match length_pt(trimmed) {
            Some(length) => single("indent", SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "margin-top" | "margin-block-start" => match length_pt(trimmed) {
            Some(length) => single("space_before", SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "margin-bottom" | "margin-block-end" => match length_pt(trimmed) {
            Some(length) => single("space_after", SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "margin-left" | "margin-inline-start" => match length_pt(trimmed) {
            Some(length) => single("margin_left", SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "margin-right" | "margin-inline-end" => match length_pt(trimmed) {
            Some(length) => single("margin_right", SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "margin" => {
            let tokens = split_whitespace_top_level(trimmed);
            let lengths: Option<Vec<f64>> = tokens.iter().map(|token| length_pt(token)).collect();
            let Some(lengths) = lengths else {
                return Err(PropertyProblem::Invalid);
            };
            let (top, right, bottom, left) = match lengths.as_slice() {
                [one] => (*one, *one, *one, *one),
                [vertical, horizontal] => (*vertical, *horizontal, *vertical, *horizontal),
                [top, horizontal, bottom] => (*top, *horizontal, *bottom, *horizontal),
                [top, right, bottom, left] => (*top, *right, *bottom, *left),
                _ => return Err(PropertyProblem::Invalid),
            };
            Ok(vec![
                ("space_before".to_string(), SlotValue::LengthPt(top)),
                ("margin_right".to_string(), SlotValue::LengthPt(right)),
                ("space_after".to_string(), SlotValue::LengthPt(bottom)),
                ("margin_left".to_string(), SlotValue::LengthPt(left)),
            ])
        }
        "margin-block" => {
            let tokens = split_whitespace_top_level(trimmed);
            let lengths: Option<Vec<f64>> = tokens.iter().map(|token| length_pt(token)).collect();
            let Some(lengths) = lengths else {
                return Err(PropertyProblem::Invalid);
            };
            let (start, end) = match lengths.as_slice() {
                [one] => (*one, *one),
                [start, end] => (*start, *end),
                _ => return Err(PropertyProblem::Invalid),
            };
            Ok(vec![
                ("space_before".to_string(), SlotValue::LengthPt(start)),
                ("space_after".to_string(), SlotValue::LengthPt(end)),
            ])
        }
        "margin-inline" => {
            let tokens = split_whitespace_top_level(trimmed);
            let lengths: Option<Vec<f64>> = tokens.iter().map(|token| length_pt(token)).collect();
            let Some(lengths) = lengths else {
                return Err(PropertyProblem::Invalid);
            };
            let (start, end) = match lengths.as_slice() {
                [one] => (*one, *one),
                [start, end] => (*start, *end),
                _ => return Err(PropertyProblem::Invalid),
            };
            Ok(vec![
                ("margin_left".to_string(), SlotValue::LengthPt(start)),
                ("margin_right".to_string(), SlotValue::LengthPt(end)),
            ])
        }
        "break-before" | "page-break-before" => {
            match parse_break_value(trimmed, property.starts_with("page-")) {
                Some(value) => single("break_before", SlotValue::Break(value)),
                None => Err(PropertyProblem::Invalid),
            }
        }
        "break-after" | "page-break-after" => {
            match parse_break_value(trimmed, property.starts_with("page-")) {
                Some(value) => single("break_after", SlotValue::Break(value)),
                None => Err(PropertyProblem::Invalid),
            }
        }
        "break-inside" => match trimmed.to_ascii_lowercase().as_str() {
            "auto" => single("break_inside", SlotValue::Break(BreakValue::Auto)),
            "avoid" | "avoid-page" | "avoid-column" | "avoid-region" => {
                single("break_inside", SlotValue::Break(BreakValue::Avoid))
            }
            _ => Err(PropertyProblem::Invalid),
        },
        "keep-with-next" => match parse_keep_bool(trimmed) {
            Some(flag) => single("keep_with_next", SlotValue::Bool(flag)),
            None => Err(PropertyProblem::Invalid),
        },
        "keep-together" => match parse_keep_bool(trimmed) {
            Some(flag) => single("keep_together", SlotValue::Bool(flag)),
            None => Err(PropertyProblem::Invalid),
        },
        "widows" | "orphans" => match trimmed.parse::<u32>() {
            Ok(number) => single(property, SlotValue::Uint(number)),
            Err(_) => Err(PropertyProblem::Invalid),
        },
        "page" => {
            if trimmed.eq_ignore_ascii_case("auto") {
                // `page: auto` is the initial value: no named page.
                Ok(Vec::new())
            } else if is_ident(trimmed) {
                single("page", SlotValue::Text(trimmed.to_string()))
            } else {
                Err(PropertyProblem::Invalid)
            }
        }
        "position" => parse_position_property(trimmed),
        "float" => match trimmed.to_ascii_lowercase().as_str() {
            "footnote" | "top" | "bottom" | "left" | "right" | "inside" | "outside"
            | "inline-start" | "inline-end" | "none" => {
                single("float", SlotValue::Text(trimmed.to_ascii_lowercase()))
            }
            _ => Err(PropertyProblem::Invalid),
        },
        "writing-mode" => match trimmed.to_ascii_lowercase().as_str() {
            "horizontal-tb" | "lr-tb" | "lrtb" => {
                single("writing_mode", SlotValue::WritingMode(WritingMode::LrTb))
            }
            "vertical-rl" | "tb-rl" | "tbrl" => {
                single("writing_mode", SlotValue::WritingMode(WritingMode::TbRl))
            }
            "vertical-lr" | "tb-lr" | "tblr" => {
                single("writing_mode", SlotValue::WritingMode(WritingMode::TbLr))
            }
            _ => Err(PropertyProblem::Invalid),
        },
        "text-transform" => match trimmed.to_ascii_lowercase().as_str() {
            "none" | "uppercase" | "lowercase" | "capitalize" | "full-width" | "full-size-kana" => {
                single(
                    "text_transform",
                    SlotValue::Text(trimmed.to_ascii_lowercase()),
                )
            }
            _ => Err(PropertyProblem::Invalid),
        },
        "letter-spacing" | "word-spacing" => {
            let slot = property.replace('-', "_");
            if trimmed.eq_ignore_ascii_case("normal") {
                single(&slot, SlotValue::Text("normal".to_string()))
            } else {
                match length_pt(trimmed) {
                    Some(length) => single(&slot, SlotValue::LengthPt(length)),
                    None => Err(PropertyProblem::Invalid),
                }
            }
        }
        "text-orientation" => match TextOrientation::from_name(trimmed) {
            Some(orientation) => {
                single("text_orientation", SlotValue::TextOrientation(orientation))
            }
            None => Err(PropertyProblem::Invalid),
        },
        "text-combine-upright" => {
            let lower = trimmed.to_ascii_lowercase();
            if lower == "none" {
                single("text_combine_upright", SlotValue::CombineUpright(None))
            } else {
                match TextCombineUpright::from_name(&lower) {
                    Some(combine) => single(
                        "text_combine_upright",
                        SlotValue::CombineUpright(Some(combine)),
                    ),
                    None => Err(PropertyProblem::Invalid),
                }
            }
        }
        "text-autospace" => {
            let lower = trimmed.to_ascii_lowercase();
            let tokens: Vec<&str> = lower.split_whitespace().collect();
            let valid = !tokens.is_empty()
                && tokens.iter().all(|token| {
                    matches!(
                        *token,
                        "normal"
                            | "none"
                            | "auto"
                            | "no-autospace"
                            | "ideograph-alpha"
                            | "ideograph-numeric"
                    )
                });
            if !valid {
                Err(PropertyProblem::Invalid)
            } else {
                let enabled = tokens.iter().any(|token| {
                    matches!(
                        *token,
                        "normal" | "auto" | "ideograph-alpha" | "ideograph-numeric"
                    )
                });
                single("text_autospace", SlotValue::Bool(enabled))
            }
        }
        "font-kerning" => match trimmed.to_ascii_lowercase().as_str() {
            "normal" | "auto" => single("font_kerning", SlotValue::Bool(true)),
            "none" => single("font_kerning", SlotValue::Bool(false)),
            _ => Err(PropertyProblem::Invalid),
        },
        "hyphens" => match trimmed.to_ascii_lowercase().as_str() {
            "auto" => single("hyphenate", SlotValue::Bool(true)),
            "manual" | "none" => single("hyphenate", SlotValue::Bool(false)),
            _ => Err(PropertyProblem::Invalid),
        },
        "text-emphasis" | "text-emphasis-style" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("text_emphasis", SlotValue::Text(trimmed.to_string()))
            }
        }
        "text-emphasis-position" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single(
                    "text_emphasis_position",
                    SlotValue::Text(trimmed.to_string()),
                )
            }
        }
        "ruby-position" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("ruby_position", SlotValue::Text(trimmed.to_string()))
            }
        }
        "ruby-align" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("ruby_align", SlotValue::Text(trimmed.to_string()))
            }
        }
        "direction" => match trimmed.to_ascii_lowercase().as_str() {
            "ltr" | "rtl" => single("direction", SlotValue::Text(trimmed.to_ascii_lowercase())),
            _ => Err(PropertyProblem::Invalid),
        },
        "inline-size" | "block-size" | "inset-inline-start" | "inset-inline-end"
        | "inset-block-start" | "inset-block-end" => match length_pt(trimmed) {
            Some(length) => single(&property.replace('-', "_"), SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "inset-inline" | "inset-block" => {
            let tokens = split_whitespace_top_level(trimmed);
            let lengths: Option<Vec<f64>> = tokens.iter().map(|token| length_pt(token)).collect();
            let Some(lengths) = lengths else {
                return Err(PropertyProblem::Invalid);
            };
            let (start, end) = match lengths.as_slice() {
                [one] => (*one, *one),
                [start, end] => (*start, *end),
                _ => return Err(PropertyProblem::Invalid),
            };
            let prefix = property.replace('-', "_");
            Ok(vec![
                (format!("{prefix}_start"), SlotValue::LengthPt(start)),
                (format!("{prefix}_end"), SlotValue::LengthPt(end)),
            ])
        }
        "column-count" => match parse_positive_u32(trimmed) {
            Some(count) => single("column_count", SlotValue::Uint(count)),
            None => Err(PropertyProblem::Invalid),
        },
        "column-gap" | "column-width" | "column-rule-width" => match length_pt(trimmed) {
            Some(length) => single(&property.replace('-', "_"), SlotValue::LengthPt(length)),
            None => Err(PropertyProblem::Invalid),
        },
        "column-rule-color" => {
            if trimmed.is_empty() {
                Err(PropertyProblem::Invalid)
            } else {
                single("column_rule_color", SlotValue::Text(trimmed.to_string()))
            }
        }
        "column-rule-style" => match trimmed.to_ascii_lowercase().as_str() {
            "solid" | "dashed" | "dotted" | "double" | "none" => single(
                "column_rule_style",
                SlotValue::Text(trimmed.to_ascii_lowercase()),
            ),
            _ => Err(PropertyProblem::Invalid),
        },
        "column-rule" => match parse_column_rule_shorthand(trimmed) {
            Some((width, style, color)) => {
                let mut slots = Vec::new();
                if let Some(width) = width {
                    slots.push(("column_rule_width".to_string(), SlotValue::LengthPt(width)));
                }
                if let Some(style) = style {
                    slots.push(("column_rule_style".to_string(), SlotValue::Text(style)));
                }
                if let Some(color) = color {
                    slots.push(("column_rule_color".to_string(), SlotValue::Text(color)));
                }
                Ok(slots)
            }
            None => Err(PropertyProblem::Invalid),
        },
        _ => Err(PropertyProblem::Unsupported),
    }
}

fn parse_line_height(value: &str) -> Option<LineHeightValue> {
    let text = value.trim();
    if text.eq_ignore_ascii_case("normal") {
        return Some(LineHeightValue::Multiplier(1.2));
    }
    if let Some(percent) = text.strip_suffix('%') {
        let number = parse_non_negative_f64(percent)?;
        return Some(LineHeightValue::Multiplier(number / 100.0));
    }
    if text.chars().all(|c| c.is_ascii_digit() || c == '.') && !text.is_empty() {
        return parse_non_negative_f64(text).map(LineHeightValue::Multiplier);
    }
    length_pt(text).map(LineHeightValue::Length)
}

fn parse_alignment(value: &str) -> Option<Alignment> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Alignment::Left),
        "right" | "end" => Some(Alignment::Right),
        "center" => Some(Alignment::Center),
        "justify" => Some(Alignment::Justify),
        _ => None,
    }
}

fn parse_break_value(value: &str, _page_break: bool) -> Option<BreakValue> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(BreakValue::Auto),
        "page" => Some(BreakValue::Page),
        "always" => Some(BreakValue::Page),
        "left" | "right" | "recto" | "verso" => Some(BreakValue::Page),
        "column" => Some(BreakValue::Column),
        "region" => Some(BreakValue::Region),
        "avoid" | "avoid-page" | "avoid-column" | "avoid-region" => Some(BreakValue::Avoid),
        _ => None,
    }
}

fn parse_keep_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "always" | "true" | "yes" | "1" => Some(true),
        "auto" | "false" | "no" | "never" | "0" | "avoid" => Some(false),
        _ => None,
    }
}

fn bookmark_label_text(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        unquote(trimmed)
    } else {
        trimmed.to_string()
    }
}

fn read_quoted(chars: &[char], start: usize) -> Result<(String, usize), String> {
    let quote = chars[start];
    let mut index = start + 1;
    let mut out = String::new();
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            if let Some(next) = chars.get(index + 1) {
                out.push(*next);
                index += 2;
                continue;
            }
        }
        if ch == quote {
            return Ok((out, index + 1));
        }
        out.push(ch);
        index += 1;
    }
    Err("unterminated string".to_string())
}

fn read_parens(chars: &[char], start: usize) -> Result<(String, usize), String> {
    let mut depth = 1usize;
    let mut index = start + 1;
    let mut out = String::new();
    let mut quote: Option<char> = None;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' {
                if let Some(next) = chars.get(index + 1) {
                    out.push(*next);
                    index += 2;
                    continue;
                }
            } else if ch == q {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            '(' => {
                depth += 1;
                out.push(ch);
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((out, index + 1));
                }
                out.push(ch);
            }
            _ => out.push(ch),
        }
        index += 1;
    }
    Err("unterminated function call".to_string())
}

fn parse_content_expression(raw: &str) -> Result<(Vec<Value>, ContentEffects), String> {
    let trimmed = raw.trim();
    let mut effects = ContentEffects {
        counters: Vec::new(),
        targets: Vec::new(),
    };
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("normal")
    {
        return Ok((Vec::new(), effects));
    }
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    let mut parts = Vec::new();
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let ch = chars[index];
        if ch == '"' || ch == '\'' {
            let (text, next) = read_quoted(&chars, index)?;
            index = next;
            parts.push(json!({"kind": "text", "value": text}));
        } else if ch.is_ascii_alphabetic() || ch == '_' || ch == '-' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || chars[index] == '_'
                    || chars[index] == '-')
            {
                index += 1;
            }
            let name: String = chars[start..index]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            let mut look = index;
            while look < chars.len() && chars[look].is_whitespace() {
                look += 1;
            }
            if look < chars.len() && chars[look] == '(' {
                let (args, next) = read_parens(&chars, look)?;
                index = next;
                if let Some(part) = parse_content_function(&name, &args, &mut effects)? {
                    parts.push(part);
                }
            } else {
                return Err(format!("unsupported content keyword {name}"));
            }
        } else {
            return Err(format!("unexpected character {ch:?}"));
        }
    }
    Ok((parts, effects))
}

fn parse_content_function(
    name: &str,
    args: &str,
    effects: &mut ContentEffects,
) -> Result<Option<Value>, String> {
    let mut object = Map::new();
    match name {
        "content" => {
            if !args.trim().is_empty() {
                return Err("content() takes no arguments".to_string());
            }
            object.insert("kind".to_string(), Value::String("content".to_string()));
        }
        "string" => {
            let parts = split_top_level(args, ',');
            let raw_name = parts.first().map(|part| unquote(part)).unwrap_or_default();
            if !is_ident(raw_name.trim()) {
                return Err("string() requires a custom identifier".to_string());
            }
            object.insert("kind".to_string(), Value::String("string".to_string()));
            object.insert(
                "name".to_string(),
                Value::String(raw_name.trim().to_string()),
            );
            if let Some(policy) = parts.get(1).map(|part| unquote(part)) {
                if !policy.trim().is_empty() {
                    object.insert(
                        "policy".to_string(),
                        Value::String(policy.trim().to_string()),
                    );
                }
            }
        }
        "counter" => {
            let parts = split_top_level(args, ',');
            let counter = parts
                .first()
                .map(|part| unquote(part))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !is_ident(&counter) {
                return Err("counter() requires a counter name".to_string());
            }
            let style = parts
                .get(1)
                .map(|part| unquote(part))
                .map(|style| style.trim().to_string())
                .filter(|style| !style.is_empty());
            effects.counters.push((counter.clone(), style.clone()));
            object.insert("kind".to_string(), Value::String("counter".to_string()));
            object.insert("name".to_string(), Value::String(counter));
            if let Some(style) = style {
                object.insert("style".to_string(), Value::String(style));
            }
        }
        "counters" => {
            let parts = split_top_level(args, ',');
            let counter = parts
                .first()
                .map(|part| unquote(part))
                .unwrap_or_default()
                .trim()
                .to_string();
            let separator = parts.get(1).map(|part| unquote(part)).unwrap_or_default();
            if !is_ident(&counter) {
                return Err("counters() requires a counter name".to_string());
            }
            let style = parts
                .get(2)
                .map(|part| unquote(part))
                .map(|style| style.trim().to_string())
                .filter(|style| !style.is_empty());
            effects.counters.push((counter.clone(), style.clone()));
            object.insert("kind".to_string(), Value::String("counters".to_string()));
            object.insert("name".to_string(), Value::String(counter));
            object.insert(
                "separator".to_string(),
                Value::String(separator.to_string()),
            );
            if let Some(style) = style {
                object.insert("style".to_string(), Value::String(style));
            }
        }
        "target-counter" => {
            let parts = split_top_level(args, ',');
            let first = parts.first().map(String::as_str).unwrap_or("").trim();
            let attribute = parse_attr_argument(first)?;
            let counter = parts
                .get(1)
                .map(|part| unquote(part))
                .unwrap_or_default()
                .trim()
                .to_string();
            if !is_ident(&counter) {
                return Err("target-counter() requires a counter name".to_string());
            }
            let style = parts
                .get(2)
                .map(|part| unquote(part))
                .map(|style| style.trim().to_string())
                .filter(|style| !style.is_empty());
            effects.targets.push(TargetRequest {
                attribute: attribute.clone(),
                counter: counter.clone(),
                style: style.clone(),
            });
            object.insert(
                "kind".to_string(),
                Value::String("target-counter".to_string()),
            );
            object.insert("attribute".to_string(), Value::String(attribute));
            object.insert("counter".to_string(), Value::String(counter));
            if let Some(style) = style {
                object.insert("style".to_string(), Value::String(style));
            }
        }
        "leader" => {
            let value = unquote(args);
            if value.trim().is_empty() {
                return Err("leader() requires a pattern".to_string());
            }
            object.insert("kind".to_string(), Value::String("leader".to_string()));
            object.insert("value".to_string(), Value::String(value.trim().to_string()));
        }
        "element" => {
            let parts = split_top_level(args, ',');
            let raw_name = parts.first().map(|part| unquote(part)).unwrap_or_default();
            let name = raw_name.trim();
            if !is_ident(name) {
                return Err("element() requires a custom identifier".to_string());
            }
            object.insert("kind".to_string(), Value::String("element".to_string()));
            object.insert("name".to_string(), Value::String(name.to_string()));
            if let Some(policy) = parts.get(1).map(|part| unquote(part)) {
                if !policy.trim().is_empty() {
                    object.insert(
                        "policy".to_string(),
                        Value::String(policy.trim().to_string()),
                    );
                }
            }
        }
        "attr" => {
            let value = unquote(args);
            if !is_ident(value.trim()) {
                return Err("attr() requires an attribute name".to_string());
            }
            object.insert("kind".to_string(), Value::String("attr".to_string()));
            object.insert("name".to_string(), Value::String(value.trim().to_string()));
        }
        "url" => {
            let value = unquote(args);
            object.insert("kind".to_string(), Value::String("url".to_string()));
            object.insert("value".to_string(), Value::String(value.trim().to_string()));
        }
        other => return Err(format!("unsupported content function {other}()")),
    }
    Ok(Some(Value::Object(object)))
}

fn parse_attr_argument(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("attr(")
        .or_else(|| trimmed.strip_prefix("ATTR("))
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(|| "target-counter() expects attr(...) as its target".to_string())?;
    let name = inner
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c| c == '"' || c == '\'');
    if !is_ident(name) {
        return Err("attr() requires an attribute name".to_string());
    }
    Ok(name.to_string())
}

// ---------------------------------------------------------------------------
// @page rules, page selectors, margin boxes
// ---------------------------------------------------------------------------

struct PageSelectorKey {
    key: String,
    name: String,
    pseudos: Vec<PagePseudo>,
}

fn parse_page_selector(input: &str) -> Result<PageSelectorKey, ()> {
    let chars: Vec<char> = input.trim().chars().collect();
    if chars.is_empty() {
        return Err(());
    }
    let mut index = 0usize;
    let mut name = "body".to_string();
    if chars[index].is_ascii_alphabetic() {
        let start = index;
        while index < chars.len()
            && (chars[index].is_ascii_alphanumeric() || chars[index] == '-' || chars[index] == '_')
        {
            index += 1;
        }
        name = chars[start..index].iter().collect();
    }
    let mut pseudos = Vec::new();
    while index < chars.len() {
        if chars[index] != ':' {
            return Err(());
        }
        index += 1;
        let start = index;
        while index < chars.len() && chars[index] != ':' {
            index += 1;
        }
        let pseudo: String = chars[start..index]
            .iter()
            .collect::<String>()
            .trim()
            .to_ascii_lowercase();
        let parsed = match pseudo.as_str() {
            "first" => PagePseudo::First,
            "left" => PagePseudo::Left,
            "right" => PagePseudo::Right,
            "blank" => PagePseudo::Blank,
            other => {
                let inner = other
                    .strip_prefix("nth(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    .ok_or(())?;
                let digits = inner.trim();
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(());
                }
                PagePseudo::Nth(digits.parse::<u32>().map_err(|_| ())?)
            }
        };
        pseudos.push(parsed);
    }
    let mut key = name.clone();
    for pseudo in &pseudos {
        key.push(':');
        key.push_str(&pseudo.to_string());
    }
    Ok(PageSelectorKey { key, name, pseudos })
}

fn page_selector_for_key(key: &PageSelectorKey) -> Selector {
    Selector {
        items: vec![SelectorItem {
            name: key.name.clone(),
            pseudos: key.pseudos.clone(),
        }],
    }
}

fn named_page_size(name: &str) -> Option<(PageSizeName, f64, f64)> {
    match name {
        "a3" => Some((PageSizeName::A3, 841.89, 1190.55)),
        "a4" => Some((PageSizeName::A4, 595.276, 841.89)),
        "a5" => Some((PageSizeName::A5, 419.528, 595.276)),
        "a6" => Some((PageSizeName::A6, 297.638, 419.528)),
        "letter" => Some((PageSizeName::Letter, 612.0, 792.0)),
        "legal" => Some((PageSizeName::Legal, 612.0, 1008.0)),
        "tabloid" => Some((PageSizeName::Tabloid, 792.0, 1224.0)),
        _ => None,
    }
}

fn apply_page_size(value: &str) -> Option<PageSize> {
    let tokens = split_whitespace_top_level(value);
    let mut landscape = false;
    let mut portrait = false;
    let mut dimensions = Vec::new();
    for token in tokens {
        match token.to_ascii_lowercase().as_str() {
            "landscape" => landscape = true,
            "portrait" => portrait = true,
            _ => dimensions.push(token),
        }
    }
    let swap = landscape && !portrait;
    match dimensions.as_slice() {
        [single] => {
            let lower = single.to_ascii_lowercase();
            if let Some((name, width, height)) = named_page_size(&lower) {
                if swap {
                    return Some(PageSize::Custom(crate::common::Size {
                        width: height,
                        height: width,
                    }));
                }
                return Some(PageSize::Named(name));
            }
            let side = length_pt(single)?;
            Some(PageSize::Custom(crate::common::Size {
                width: side,
                height: side,
            }))
        }
        [first, second] => {
            let width = length_pt(first)?;
            let height = length_pt(second)?;
            if swap {
                Some(PageSize::Custom(crate::common::Size {
                    width: height,
                    height: width,
                }))
            } else {
                Some(PageSize::Custom(crate::common::Size { width, height }))
            }
        }
        _ => None,
    }
}

fn margin_box_geometry(name: &str) -> Option<(RegionSide, Alignment)> {
    match name {
        "top-left-corner" | "top-left" => Some((RegionSide::Before, Alignment::Left)),
        "top-center" => Some((RegionSide::Before, Alignment::Center)),
        "top-right" | "top-right-corner" => Some((RegionSide::Before, Alignment::Right)),
        "bottom-left-corner" | "bottom-left" => Some((RegionSide::After, Alignment::Left)),
        "bottom-center" => Some((RegionSide::After, Alignment::Center)),
        "bottom-right" | "bottom-right-corner" => Some((RegionSide::After, Alignment::Right)),
        "left-top" => Some((RegionSide::Start, Alignment::Top)),
        "left-middle" => Some((RegionSide::Start, Alignment::Center)),
        "left-bottom" => Some((RegionSide::Start, Alignment::Bottom)),
        "right-top" => Some((RegionSide::End, Alignment::Top)),
        "right-middle" => Some((RegionSide::End, Alignment::Center)),
        "right-bottom" => Some((RegionSide::End, Alignment::Bottom)),
        _ => None,
    }
}

impl Compiler {
    fn page_rule(&mut self, prelude: &str, body: &str) {
        let keys: Vec<PageSelectorKey> = if prelude.trim().is_empty() {
            vec![PageSelectorKey {
                key: "body".to_string(),
                name: "body".to_string(),
                pseudos: Vec::new(),
            }]
        } else {
            let mut parsed = Vec::new();
            for raw in split_top_level(prelude, ',') {
                let candidate = raw.trim();
                if candidate.is_empty() {
                    continue;
                }
                match parse_page_selector(candidate) {
                    Ok(key) => parsed.push(key),
                    Err(()) => self.diag(
                        "ARO-CSS-003",
                        format!("Unsupported @page selector {candidate}"),
                    ),
                }
            }
            if parsed.is_empty() {
                return;
            }
            parsed
        };
        let (declaration_chunks, nested) = parse_block_items(body);
        for key in keys {
            let mut accumulator = self.page_accumulators.remove(&key.key).unwrap_or_default();
            for chunk in &declaration_chunks {
                match split_declaration_text(chunk) {
                    Some((property, value, _)) => {
                        self.apply_page_declaration(&mut accumulator, &property, &value)
                    }
                    None => self.diag(
                        "ARO-CSS-001",
                        format!("Malformed CSS declaration in @page {}", key.key),
                    ),
                }
            }
            for nested_rule in &nested {
                self.apply_page_nested(&mut accumulator, &key, nested_rule);
            }
            self.page_accumulators.insert(key.key, accumulator);
        }
    }

    fn apply_page_declaration(
        &mut self,
        accumulator: &mut PageAccumulator,
        property: &str,
        value: &str,
    ) {
        match property {
            "size" => match apply_page_size(value) {
                Some(size) => accumulator.size = Some(size),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS @page size {value}")),
            },
            "margin" => {
                let tokens = split_whitespace_top_level(value);
                let lengths: Option<Vec<f64>> =
                    tokens.iter().map(|token| length_pt(token)).collect();
                let Some(lengths) = lengths else {
                    self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}"));
                    return;
                };
                let (top, right, bottom, left) = match lengths.as_slice() {
                    [one] => (*one, *one, *one, *one),
                    [vertical, horizontal] => (*vertical, *horizontal, *vertical, *horizontal),
                    [top, horizontal, bottom] => (*top, *horizontal, *bottom, *horizontal),
                    [top, right, bottom, left] => (*top, *right, *bottom, *left),
                    _ => {
                        self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}"));
                        return;
                    }
                };
                accumulator.margin_top = Some(length_value(top));
                accumulator.margin_right = Some(length_value(right));
                accumulator.margin_bottom = Some(length_value(bottom));
                accumulator.margin_left = Some(length_value(left));
            }
            "margin-top" | "margin-block-start" => match length_pt(value) {
                Some(length) => accumulator.margin_top = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "margin-bottom" | "margin-block-end" => match length_pt(value) {
                Some(length) => accumulator.margin_bottom = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "margin-left" => match length_pt(value) {
                Some(length) => accumulator.margin_left = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "margin-right" => match length_pt(value) {
                Some(length) => accumulator.margin_right = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "margin-inline-start" => match length_pt(value) {
                Some(length) => accumulator.margin_start = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "margin-inline-end" => match length_pt(value) {
                Some(length) => accumulator.margin_end = Some(length_value(length)),
                None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
            },
            "bleed" => {
                if value.trim().eq_ignore_ascii_case("auto") {
                    return;
                }
                match length_pt(value) {
                    Some(length) => {
                        accumulator.bleed = Some(Margins::Single(Length::Float(length)));
                    }
                    None => self.diag("ARO-CSS-001", format!("Unsupported CSS length {value}")),
                }
            }
            "marks" => {
                let tokens = split_whitespace_top_level(value);
                let mut marks = Vec::new();
                let mut valid = !tokens.is_empty();
                for token in tokens {
                    match token.to_ascii_lowercase().as_str() {
                        "crop" | "cross" => marks.push(token.to_ascii_lowercase()),
                        "none" => {
                            marks.clear();
                        }
                        _ => {
                            valid = false;
                        }
                    }
                }
                if valid {
                    accumulator.marks = Some(marks);
                } else {
                    self.diag(
                        "ARO-CSS-001",
                        format!("Unsupported CSS @page marks {value}"),
                    );
                }
            }
            "column-count" => match parse_positive_u32(value) {
                Some(count) => accumulator.column_count = Some(count),
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-count={value} in @page"),
                ),
            },
            "column-gap" => match length_pt(value) {
                Some(length) => accumulator.column_gap = Some(length_value(length)),
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-gap={value} in @page"),
                ),
            },
            "column-width" => match length_pt(value) {
                Some(length) => accumulator.column_width = Some(length_value(length)),
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-width={value} in @page"),
                ),
            },
            "column-rule-width" => match length_pt(value) {
                Some(length) => accumulator.column_rule_width = Some(length_value(length)),
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-rule-width={value} in @page"),
                ),
            },
            "column-rule-color" => {
                if value.trim().is_empty() {
                    self.diag(
                        "ARO-CSS-001",
                        format!("Unsupported CSS property column-rule-color={value} in @page"),
                    );
                } else {
                    accumulator.column_rule_color = Some(value.trim().to_string());
                }
            }
            "column-rule-style" => match value.trim().to_ascii_lowercase().as_str() {
                "solid" | "dashed" | "dotted" | "double" | "none" => {
                    accumulator.column_rule_style = Some(value.trim().to_ascii_lowercase());
                }
                _ => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-rule-style={value} in @page"),
                ),
            },
            "column-rule" => match parse_column_rule_shorthand(value) {
                Some((width, style, color)) => {
                    if let Some(width) = width {
                        accumulator.column_rule_width = Some(length_value(width));
                    }
                    if let Some(style) = style {
                        accumulator.column_rule_style = Some(style);
                    }
                    if let Some(color) = color {
                        accumulator.column_rule_color = Some(color);
                    }
                }
                None => self.diag(
                    "ARO-CSS-001",
                    format!("Unsupported CSS property column-rule={value} in @page"),
                ),
            },
            other => self.diag(
                "ARO-CSS-001",
                format!("Unsupported CSS property {other} in @page"),
            ),
        }
    }

    fn apply_page_nested(
        &mut self,
        accumulator: &mut PageAccumulator,
        key: &PageSelectorKey,
        nested: &NestedAtRule,
    ) {
        if !nested.closed {
            self.diag("ARO-CSS-002", "Unterminated CSS block in @page".to_string());
            return;
        }
        if nested.name != "footnote" && margin_box_geometry(&nested.name).is_none() {
            self.diag(
                "ARO-CSS-002",
                format!("Unsupported CSS at-rule @{} inside @page", nested.name),
            );
            return;
        }
        let Some(body) = nested.body.as_deref() else {
            self.diag(
                "ARO-CSS-002",
                format!("Unsupported CSS at-rule @{} inside @page", nested.name),
            );
            return;
        };
        let (side, default_alignment) = if nested.name == "footnote" {
            (RegionSide::Footnote, None)
        } else {
            match margin_box_geometry(&nested.name) {
                Some((side, alignment)) => (side, Some(alignment)),
                None => return,
            }
        };
        if nested.name == "footnote" {
            self.add_stream(Flow::Footnote, vec!["footnote".to_string()]);
        }
        let (declaration_chunks, inner_nested) = parse_block_items(body);
        for inner in &inner_nested {
            self.diag(
                "ARO-CSS-002",
                format!(
                    "Unsupported CSS at-rule @{} inside @{}",
                    inner.name, nested.name
                ),
            );
        }
        let mut running: Option<RunningContent> = None;
        let mut width_extent: Option<Length> = None;
        let mut height_extent: Option<Length> = None;
        let mut margin: Option<Length> = None;
        let mut alignment = default_alignment;
        let mut style_slots: BTreeMap<String, SlotValue> = BTreeMap::new();
        for chunk in &declaration_chunks {
            let Some((property, value, _)) = split_declaration_text(chunk) else {
                self.diag(
                    "ARO-CSS-001",
                    format!("Malformed CSS declaration in @{}", nested.name),
                );
                continue;
            };
            match property.as_str() {
                "content" => match parse_content_expression(&value) {
                    Ok((parts, effects)) => {
                        self.apply_page_content_effects(key, &nested.name, &effects);
                        running = Some(RunningContent {
                            raw: value.trim().to_string(),
                            parts,
                        });
                    }
                    Err(message) => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property content={value} in @{}: {message}",
                            nested.name
                        ),
                    ),
                },
                "width" | "min-width" | "max-width" => match length_pt(&value) {
                    Some(length) => width_extent = Some(Length::Float(length)),
                    None => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property {property}={value} in @{}",
                            nested.name
                        ),
                    ),
                },
                "height" | "min-height" | "max-height" => match length_pt(&value) {
                    Some(length) => height_extent = Some(Length::Float(length)),
                    None => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property {property}={value} in @{}",
                            nested.name
                        ),
                    ),
                },
                "margin" => {
                    let tokens = split_whitespace_top_level(&value);
                    let lengths: Option<Vec<f64>> =
                        tokens.iter().map(|token| length_pt(token)).collect();
                    match lengths.and_then(|lengths| lengths.first().copied()) {
                        Some(length) => margin = Some(Length::Float(length)),
                        None => self.diag(
                            "ARO-CSS-001",
                            format!(
                                "Unsupported CSS property margin={value} in @{}",
                                nested.name
                            ),
                        ),
                    }
                }
                "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
                    match length_pt(&value) {
                        Some(length) => margin = Some(Length::Float(length)),
                        None => self.diag(
                            "ARO-CSS-001",
                            format!(
                                "Unsupported CSS property {property}={value} in @{}",
                                nested.name
                            ),
                        ),
                    }
                }
                "text-align" => match parse_alignment(&value) {
                    Some(parsed) => alignment = Some(parsed),
                    None => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property text-align={value} in @{}",
                            nested.name
                        ),
                    ),
                },
                "vertical-align" => match value.trim().to_ascii_lowercase().as_str() {
                    "top" => alignment = Some(Alignment::Top),
                    "middle" | "center" => alignment = Some(Alignment::Center),
                    "bottom" => alignment = Some(Alignment::Bottom),
                    _ => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property vertical-align={value} in @{}",
                            nested.name
                        ),
                    ),
                },
                _ => match parse_style_property(&property, &value) {
                    Ok(parsed) => {
                        for (slot, slot_value) in parsed {
                            style_slots.insert(slot, slot_value);
                        }
                    }
                    Err(problem) => self.diag(
                        "ARO-CSS-001",
                        format!(
                            "Unsupported CSS property {property}={value} in @{}{}",
                            nested.name,
                            problem.suffix()
                        ),
                    ),
                },
            }
        }
        let extent = match side {
            RegionSide::Before | RegionSide::After | RegionSide::Footnote => {
                height_extent.or(width_extent)
            }
            RegionSide::Start | RegionSide::End => width_extent.or(height_extent),
            _ => height_extent.or(width_extent),
        };
        let name = nested.name.clone();
        match accumulator.regions.get_mut(&name) {
            Some(region) => {
                region.side = Some(side);
                if extent.is_some() {
                    region.extent = extent;
                }
                if margin.is_some() {
                    region.margin = margin;
                }
                if alignment.is_some() {
                    region.alignment = alignment;
                }
            }
            None => {
                accumulator.regions.insert(
                    name.clone(),
                    RegionSpec {
                        name: name.clone(),
                        side: Some(side),
                        extent,
                        margin,
                        alignment,
                    },
                );
            }
        }
        if let Some(running) = running {
            accumulator.running_content.insert(name.clone(), running);
        }
        let style = finalize_style(&style_slots);
        if style != Style::default() {
            accumulator.region_styles.insert(name, style);
        }
    }

    fn apply_page_content_effects(
        &mut self,
        key: &PageSelectorKey,
        region_name: &str,
        effects: &ContentEffects,
    ) {
        for (name, style) in &effects.counters {
            let existing = self.counters.get(name).and_then(|spec| spec.style.clone());
            let style = style.clone().or(existing);
            self.ensure_counter(name, style.as_deref(), None);
        }
        let owner = page_selector_for_key(key);
        for request in &effects.targets {
            let existing = self
                .counters
                .get(&request.counter)
                .and_then(|spec| spec.style.clone());
            let style = request.style.clone().or(existing);
            self.ensure_counter(&request.counter, style.as_deref(), None);
            self.add_target(region_name.to_string(), owner.clone(), request);
        }
    }
}

// ---------------------------------------------------------------------------
// Finalization: cascade, styles, page masters, generated content
// ---------------------------------------------------------------------------

const INHERITABLE_SLOTS: [&str; 15] = [
    "font",
    "font_fallbacks",
    "font_kerning",
    "hyphenate",
    "hyphenation_lang",
    "size",
    "color",
    "align",
    "leading",
    "writing_mode",
    "text_orientation",
    "text_combine_upright",
    "text_autospace",
    "font_weight",
    "font_style",
];

fn cascade_map(target: &ComplexSelector, rules: &[StyleRule]) -> BTreeMap<String, SlotValue> {
    let mut winners: BTreeMap<String, (Priority, SlotValue)> = BTreeMap::new();
    for rule in rules {
        if !rule.selector.matches_target(target) {
            continue;
        }
        let specificity = rule.selector.specificity();
        for declaration in &rule.declarations {
            let priority = Priority {
                important: declaration.important,
                specificity,
                order: declaration.order,
            };
            let replace = match winners.get(&declaration.slot) {
                Some((existing, _)) => priority >= *existing,
                None => true,
            };
            if replace {
                winners.insert(
                    declaration.slot.clone(),
                    (priority, declaration.value.clone()),
                );
            }
        }
    }
    winners
        .into_iter()
        .map(|(slot, (_, value))| (slot, value))
        .collect()
}

fn parent_target_key(
    key: &str,
    selector: &ComplexSelector,
    selectors: &BTreeMap<String, ComplexSelector>,
) -> Option<String> {
    if selector.segments.len() > 1 {
        for count in (1..selector.segments.len()).rev() {
            let prefix = selector.canonical_prefix(count);
            if selectors.contains_key(&prefix) {
                return Some(prefix);
            }
        }
    }
    if key != "body" && selectors.contains_key("body") {
        Some("body".to_string())
    } else {
        None
    }
}

fn resolve_target_map(
    key: &str,
    selectors: &BTreeMap<String, ComplexSelector>,
    rules: &[StyleRule],
    resolved: &mut BTreeMap<String, BTreeMap<String, SlotValue>>,
    visiting: &mut BTreeSet<String>,
) -> BTreeMap<String, SlotValue> {
    if let Some(map) = resolved.get(key) {
        return map.clone();
    }
    let Some(selector) = selectors.get(key) else {
        return BTreeMap::new();
    };
    let mut map = cascade_map(selector, rules);
    if visiting.insert(key.to_string()) {
        if let Some(parent) = parent_target_key(key, selector, selectors) {
            let parent_map = resolve_target_map(&parent, selectors, rules, resolved, visiting);
            for slot in INHERITABLE_SLOTS {
                if !map.contains_key(slot) {
                    if let Some(value) = parent_map.get(slot) {
                        map.insert(slot.to_string(), value.clone());
                    }
                }
            }
        }
        visiting.remove(key);
    }
    resolved.insert(key.to_string(), map.clone());
    map
}

fn is_root_selector(selector: &ComplexSelector) -> bool {
    if selector.segments.len() != 1 {
        return false;
    }
    let parts = &selector.segments[0].compound.parts;
    if parts.len() != 1 {
        return false;
    }
    match &parts[0] {
        SimpleSelector::Universal => true,
        SimpleSelector::Type(name) => name == "body" || name == "html",
        _ => false,
    }
}

fn columns_from_slots(map: &BTreeMap<String, SlotValue>) -> Option<Columns> {
    let column_slots = [
        "column_count",
        "column_gap",
        "column_width",
        "column_rule_width",
        "column_rule_color",
        "column_rule_style",
    ];
    if !column_slots.iter().any(|slot| map.contains_key(*slot)) {
        return None;
    }
    let count = match map.get("column_count") {
        Some(SlotValue::Uint(count)) => *count,
        _ => 1,
    };
    let length = |slot: &str| match map.get(slot) {
        Some(SlotValue::LengthPt(value)) => Some(Length::Float(*value)),
        _ => None,
    };
    let text = |slot: &str| match map.get(slot) {
        Some(SlotValue::Text(text)) => Some(text.clone()),
        _ => None,
    };
    let rule = if map.contains_key("column_rule_width")
        || map.contains_key("column_rule_color")
        || map.contains_key("column_rule_style")
    {
        Some(ColumnRule {
            width: length("column_rule_width"),
            color: text("column_rule_color"),
            style: text("column_rule_style"),
        })
    } else {
        None
    };
    Some(Columns {
        count,
        gap: length("column_gap"),
        width: length("column_width"),
        rule,
    })
}

fn slot_to_json(value: &SlotValue) -> Option<Value> {
    match value {
        SlotValue::Text(text) => Some(Value::String(text.clone())),
        SlotValue::TextList(items) => Some(Value::Array(
            items.iter().cloned().map(Value::String).collect(),
        )),
        SlotValue::LengthPt(number) => Some(number_value(*number)),
        SlotValue::Uint(number) => Some(Value::from(*number)),
        SlotValue::Bool(flag) => Some(Value::Bool(*flag)),
        _ => None,
    }
}

fn finalize_style(map: &BTreeMap<String, SlotValue>) -> Style {
    let mut style = Style::default();
    let font_size = match map.get("size") {
        Some(SlotValue::LengthPt(size)) => Some(*size),
        _ => None,
    };
    let mut extra = Map::new();
    for (slot, value) in map {
        match slot.as_str() {
            "font" => {
                if let SlotValue::Text(text) = value {
                    style.font = Some(text.clone());
                }
            }
            "font_fallbacks" => {
                if let SlotValue::TextList(items) = value {
                    style.font_fallbacks = (!items.is_empty()).then(|| items.clone());
                }
            }
            "size" => {
                if let SlotValue::LengthPt(size) = value {
                    style.size = Some(Length::Float(*size));
                }
            }
            "leading" => {
                if let SlotValue::LineHeight(line_height) = value {
                    let points = match line_height {
                        LineHeightValue::Multiplier(multiplier) => {
                            font_size.unwrap_or(12.0) * multiplier
                        }
                        LineHeightValue::Length(points) => *points,
                    };
                    style.leading = Some(Length::Float(points));
                }
            }
            "color" => {
                if let SlotValue::Text(color) = value {
                    style.color = Some(color.clone());
                }
            }
            "background_color" => {
                if let SlotValue::Text(color) = value {
                    style.background_color = Some(color.clone());
                }
            }
            "font_weight" => {
                if let SlotValue::FontWeight(weight) = value {
                    style.font_weight = Some(weight.clone());
                }
            }
            "font_style" => {
                if let SlotValue::FontStyle(font_style) = value {
                    style.font_style = Some(*font_style);
                }
            }
            "align" => {
                if let SlotValue::Align(align) = value {
                    style.align = Some(*align);
                }
            }
            "decoration" => {
                if let SlotValue::Decoration(decoration) = value {
                    style.decoration = Some(*decoration);
                }
            }
            "writing_mode" => {
                if let SlotValue::WritingMode(mode) = value {
                    style.writing_mode = Some(*mode);
                }
            }
            "text_orientation" => {
                if let SlotValue::TextOrientation(orientation) = value {
                    style.text_orientation = Some(*orientation);
                }
            }
            "text_combine_upright" => {
                if let SlotValue::CombineUpright(combine) = value {
                    style.text_combine_upright = *combine;
                }
            }
            "text_autospace" => {
                if let SlotValue::Bool(flag) = value {
                    style.text_autospace = Some(*flag);
                }
            }
            "font_kerning" => {
                if let SlotValue::Bool(flag) = value {
                    style.font_kerning = Some(*flag);
                }
            }
            "hyphenate" => {
                if let SlotValue::Bool(flag) = value {
                    style.hyphenate = Some(*flag);
                }
            }
            "hyphenation_lang" => {
                if let SlotValue::Text(text) = value {
                    style.hyphenation_lang = Some(text.clone());
                }
            }
            "indent" => {
                if let SlotValue::LengthPt(indent) = value {
                    style.indent = Some(Indent::Length(Length::Float(*indent)));
                }
            }
            "space_before" => {
                if let SlotValue::LengthPt(value) = value {
                    let space = style.space.get_or_insert(Space {
                        before: None,
                        after: None,
                    });
                    space.before = Some(Length::Float(*value));
                }
            }
            "space_after" => {
                if let SlotValue::LengthPt(value) = value {
                    let space = style.space.get_or_insert(Space {
                        before: None,
                        after: None,
                    });
                    space.after = Some(Length::Float(*value));
                }
            }
            "break_before" => {
                if let SlotValue::Break(value) = value {
                    let breaks = style.breaks.get_or_insert(Breaks {
                        before: None,
                        after: None,
                        inside: None,
                    });
                    breaks.before = Some(*value);
                }
            }
            "break_after" => {
                if let SlotValue::Break(value) = value {
                    let breaks = style.breaks.get_or_insert(Breaks {
                        before: None,
                        after: None,
                        inside: None,
                    });
                    breaks.after = Some(*value);
                }
            }
            "break_inside" => {
                if let SlotValue::Break(value) = value {
                    let breaks = style.breaks.get_or_insert(Breaks {
                        before: None,
                        after: None,
                        inside: None,
                    });
                    breaks.inside = Some(*value);
                }
            }
            "keep_with_next" => {
                if let SlotValue::Bool(flag) = value {
                    let keep = style.keep.get_or_insert(Keep {
                        with_next: None,
                        together: None,
                        first: None,
                        last: None,
                        widows: None,
                        orphans: None,
                    });
                    keep.with_next = Some(*flag);
                }
            }
            "keep_together" => {
                if let SlotValue::Bool(flag) = value {
                    let keep = style.keep.get_or_insert(Keep {
                        with_next: None,
                        together: None,
                        first: None,
                        last: None,
                        widows: None,
                        orphans: None,
                    });
                    keep.together = Some(*flag);
                }
            }
            "widows" => {
                if let SlotValue::Uint(value) = value {
                    let keep = style.keep.get_or_insert(Keep {
                        with_next: None,
                        together: None,
                        first: None,
                        last: None,
                        widows: None,
                        orphans: None,
                    });
                    keep.widows = Some(*value);
                }
            }
            "orphans" => {
                if let SlotValue::Uint(value) = value {
                    let keep = style.keep.get_or_insert(Keep {
                        with_next: None,
                        together: None,
                        first: None,
                        last: None,
                        widows: None,
                        orphans: None,
                    });
                    keep.orphans = Some(*value);
                }
            }
            _ => {
                if let Some(json) = slot_to_json(value) {
                    extra.insert(slot.clone(), json);
                }
            }
        }
    }
    style.extra = extra;
    style
}

fn default_body_region() -> RegionSpec {
    RegionSpec {
        name: "body".to_string(),
        side: Some(RegionSide::Body),
        extent: None,
        margin: None,
        alignment: None,
    }
}

fn base_page_master() -> PageMaster {
    let mut regions = BTreeMap::new();
    regions.insert("body".to_string(), default_body_region());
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
        regions,
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn apply_margins(master: &mut PageMaster, accumulator: &PageAccumulator) {
    let (mut top, mut right, mut bottom, mut left, mut start, mut end) = match &master.margins {
        Margins::Edges(edges) => (
            edges.top.clone(),
            edges.right.clone(),
            edges.bottom.clone(),
            edges.left.clone(),
            edges.start.clone(),
            edges.end.clone(),
        ),
        Margins::Single(single) => (
            Some(single.clone()),
            Some(single.clone()),
            Some(single.clone()),
            Some(single.clone()),
            None,
            None,
        ),
    };
    if let Some(value) = &accumulator.margin_top {
        top = Some(value.clone());
    }
    if let Some(value) = &accumulator.margin_right {
        right = Some(value.clone());
    }
    if let Some(value) = &accumulator.margin_bottom {
        bottom = Some(value.clone());
    }
    if let Some(value) = &accumulator.margin_left {
        left = Some(value.clone());
    }
    if let Some(value) = &accumulator.margin_start {
        start = Some(value.clone());
    }
    if let Some(value) = &accumulator.margin_end {
        end = Some(value.clone());
    }
    master.margins = Margins::Edges(BoxEdges {
        top,
        right,
        bottom,
        left,
        start,
        end,
    });
}

fn apply_columns(master: &mut PageMaster, accumulator: &PageAccumulator) {
    let has_columns = accumulator.column_count.is_some()
        || accumulator.column_gap.is_some()
        || accumulator.column_width.is_some()
        || accumulator.column_rule_width.is_some()
        || accumulator.column_rule_color.is_some()
        || accumulator.column_rule_style.is_some();
    if !has_columns {
        return;
    }
    let existing = master.columns.clone();
    let count = accumulator
        .column_count
        .or_else(|| existing.as_ref().map(|columns| columns.count))
        .unwrap_or(1);
    let gap = accumulator
        .column_gap
        .clone()
        .or_else(|| existing.as_ref().and_then(|columns| columns.gap.clone()));
    let width = accumulator
        .column_width
        .clone()
        .or_else(|| existing.as_ref().and_then(|columns| columns.width.clone()));
    let existing_rule = existing.and_then(|columns| columns.rule);
    let rule = if accumulator.column_rule_width.is_some()
        || accumulator.column_rule_color.is_some()
        || accumulator.column_rule_style.is_some()
    {
        Some(ColumnRule {
            width: accumulator
                .column_rule_width
                .clone()
                .or_else(|| existing_rule.as_ref().and_then(|rule| rule.width.clone())),
            color: accumulator
                .column_rule_color
                .clone()
                .or_else(|| existing_rule.as_ref().and_then(|rule| rule.color.clone())),
            style: accumulator
                .column_rule_style
                .clone()
                .or_else(|| existing_rule.as_ref().and_then(|rule| rule.style.clone())),
        })
    } else {
        existing_rule
    };
    master.columns = Some(Columns {
        count,
        gap,
        width,
        rule,
    });
}

fn apply_page_accumulator(master: &mut PageMaster, accumulator: &PageAccumulator) {
    if let Some(size) = &accumulator.size {
        master.size = size.clone();
    }
    apply_margins(master, accumulator);
    if let Some(bleed) = &accumulator.bleed {
        master.bleed = Some(bleed.clone());
    }
    apply_columns(master, accumulator);
    for (name, region) in &accumulator.regions {
        master.regions.insert(name.clone(), region.clone());
    }
}

fn build_page_masters(
    accumulators: &BTreeMap<String, PageAccumulator>,
    root_columns: Option<&Columns>,
    referenced_pages: &BTreeSet<String>,
) -> BTreeMap<String, PageMaster> {
    let base_accumulator = accumulators.get("body").cloned().unwrap_or_default();
    let mut base = base_page_master();
    apply_page_accumulator(&mut base, &base_accumulator);
    if base.columns.is_none() {
        if let Some(columns) = root_columns {
            base.columns = Some(columns.clone());
        }
    }
    let mut masters: BTreeMap<String, PageMaster> = BTreeMap::new();
    masters.insert("body".to_string(), base.clone());
    let mut named: BTreeSet<String> = referenced_pages.iter().cloned().collect();
    for key in accumulators.keys() {
        if key != "body" && !key.contains(':') {
            named.insert(key.clone());
        }
    }
    for name in &named {
        let mut master = base.clone();
        if let Some(accumulator) = accumulators.get(name) {
            apply_page_accumulator(&mut master, accumulator);
        }
        masters.insert(name.clone(), master);
    }
    let mut pseudo_keys: Vec<&String> = accumulators
        .keys()
        .filter(|key| key.contains(':'))
        .collect();
    pseudo_keys.sort();
    for key in pseudo_keys {
        let base_name = key.split_once(':').map(|(base, _)| base).unwrap_or("body");
        let mut master = masters
            .get(base_name)
            .cloned()
            .unwrap_or_else(|| base.clone());
        if let Some(accumulator) = accumulators.get(key) {
            apply_page_accumulator(&mut master, accumulator);
        }
        masters.insert(key.clone(), master);
    }
    masters
}

impl Compiler {
    fn finish(mut self) -> CssCompile {
        let selectors = self.selector_objects.clone();
        let selector_roles = self.selector_roles.clone();
        let rules_snapshot = self.rules.clone();
        let order = self.selector_order.clone();
        let mut resolved_maps: BTreeMap<String, BTreeMap<String, SlotValue>> = BTreeMap::new();
        let mut visiting: BTreeSet<String> = BTreeSet::new();
        for key in &order {
            resolve_target_map(
                key,
                &selectors,
                &rules_snapshot,
                &mut resolved_maps,
                &mut visiting,
            );
        }
        let mut styles_map: BTreeMap<String, Style> = BTreeMap::new();
        let mut rules_out: Vec<Rule> = Vec::new();
        let mut page_names: BTreeSet<String> = BTreeSet::new();
        let mut root_columns: Option<Columns> = None;
        let mut wants_footnote = false;
        let mut wants_float = false;
        for key in &order {
            let Some(selector) = selectors.get(key) else {
                continue;
            };
            let Some(mut resolved) = resolved_maps.remove(key) else {
                continue;
            };
            if is_root_selector(selector) {
                if let Some(columns) = columns_from_slots(&resolved) {
                    root_columns = Some(columns);
                }
                for slot in [
                    "column_count",
                    "column_gap",
                    "column_width",
                    "column_rule_width",
                    "column_rule_color",
                    "column_rule_style",
                ] {
                    resolved.remove(slot);
                }
            }
            let style = finalize_style(&resolved);
            if let Some(Value::String(page)) = style.extra.get("page") {
                page_names.insert(page.clone());
            }
            if let Some(Value::String(float)) = style.extra.get("float") {
                match float.as_str() {
                    "footnote" => wants_footnote = true,
                    "top" | "bottom" | "left" | "right" | "inside" | "outside" | "inline-start"
                    | "inline-end" => wants_float = true,
                    _ => {}
                }
            }
            if let Some(role) = selector_roles.get(key).cloned().flatten() {
                rules_out.push(Rule {
                    selector: role,
                    style: style.clone(),
                });
            }
            styles_map.insert(key.clone(), style);
        }
        if wants_footnote {
            self.add_stream(Flow::Footnote, vec!["footnote".to_string()]);
            self.page_accumulators
                .entry("body".to_string())
                .or_default()
                .regions
                .entry("footnote".to_string())
                .or_insert_with(|| RegionSpec {
                    name: "footnote".to_string(),
                    side: Some(RegionSide::Footnote),
                    extent: None,
                    margin: None,
                    alignment: None,
                });
        }
        if wants_float {
            self.add_stream(Flow::Float, vec!["body".to_string()]);
        }
        let masters =
            build_page_masters(&self.page_accumulators, root_columns.as_ref(), &page_names);
        let base_accumulator = self
            .page_accumulators
            .get("body")
            .cloned()
            .unwrap_or_default();
        let mut running_extra = Map::new();
        let mut margin_box_styles_extra = Map::new();
        let mut marks_extra = Map::new();
        for master_key in masters.keys() {
            let mut running: BTreeMap<String, RunningContent> =
                base_accumulator.running_content.clone();
            let mut region_styles: BTreeMap<String, Style> = base_accumulator.region_styles.clone();
            let mut marks = base_accumulator.marks.clone();
            let merge = |accumulator: &PageAccumulator,
                         running: &mut BTreeMap<String, RunningContent>,
                         region_styles: &mut BTreeMap<String, Style>| {
                for (region, content) in &accumulator.running_content {
                    running.insert(region.clone(), content.clone());
                }
                for (region, style) in &accumulator.region_styles {
                    region_styles.insert(region.clone(), style.clone());
                }
            };
            if let Some((base_name, _)) = master_key.split_once(':') {
                if let Some(accumulator) = self.page_accumulators.get(base_name) {
                    merge(accumulator, &mut running, &mut region_styles);
                    if accumulator.marks.is_some() {
                        marks = accumulator.marks.clone();
                    }
                }
            }
            if master_key != "body" {
                if let Some(accumulator) = self.page_accumulators.get(master_key) {
                    merge(accumulator, &mut running, &mut region_styles);
                    if accumulator.marks.is_some() {
                        marks = accumulator.marks.clone();
                    }
                }
            }
            if !running.is_empty() {
                let mut region_map = Map::new();
                for (region, content) in running {
                    let mut entry = Map::new();
                    entry.insert("raw".to_string(), Value::String(content.raw));
                    entry.insert("parts".to_string(), Value::Array(content.parts));
                    region_map.insert(region, Value::Object(entry));
                }
                running_extra.insert(master_key.clone(), Value::Object(region_map));
            }
            if !region_styles.is_empty() {
                let mut style_map = Map::new();
                for (region, style) in region_styles {
                    if let Ok(value) = serde_json::to_value(&style) {
                        style_map.insert(region, value);
                    }
                }
                margin_box_styles_extra.insert(master_key.clone(), Value::Object(style_map));
            }
            if let Some(marks) = marks.filter(|marks| !marks.is_empty()) {
                marks_extra.insert(
                    master_key.clone(),
                    Value::Array(marks.into_iter().map(Value::String).collect()),
                );
            }
        }
        let mut generated_extra = Map::new();
        if !self.font_faces.is_empty() {
            let mut faces = Vec::new();
            for face in &self.font_faces {
                let mut object = Map::new();
                object.insert("family".to_string(), Value::String(face.family.clone()));
                if let Some(src) = &face.src {
                    object.insert("src".to_string(), Value::String(src.clone()));
                }
                if let Some(weight) = &face.weight {
                    object.insert("weight".to_string(), Value::String(weight.clone()));
                }
                if let Some(style) = &face.style {
                    object.insert("style".to_string(), Value::String(style.clone()));
                }
                faces.push(Value::Object(object));
            }
            generated_extra.insert("font_faces".to_string(), Value::Array(faces));
        }
        // Every `element(<name>)` margin-box reference must name a running
        // element declared by some `position: running(<name>)` rule.
        let referenced_running: BTreeSet<String> = running_extra
            .values()
            .filter_map(Value::as_object)
            .flat_map(|regions| regions.values())
            .filter_map(|entry| entry.get("parts").and_then(Value::as_array))
            .flatten()
            .filter(|part| part.get("kind").and_then(Value::as_str) == Some("element"))
            .filter_map(|part| part.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        for name in referenced_running {
            if !self.running_names.contains(&name) {
                self.diag(
                    "ARO-CSS-004",
                    format!(
                        "Running element `{name}` referenced by element({name}) is not declared by any position: running({name}) rule"
                    ),
                );
            }
        }
        if !running_extra.is_empty() {
            generated_extra.insert("running_content".to_string(), Value::Object(running_extra));
        }
        if !margin_box_styles_extra.is_empty() {
            generated_extra.insert(
                "margin_box_styles".to_string(),
                Value::Object(margin_box_styles_extra),
            );
        }
        if !marks_extra.is_empty() {
            generated_extra.insert("page_marks".to_string(), Value::Object(marks_extra));
        }
        if !self.counter_increments.is_empty() {
            generated_extra.insert(
                "counter_increments".to_string(),
                Value::Array(self.counter_increments.clone()),
            );
        }
        let counters: Vec<CounterSpec> = self.counters.values().cloned().collect();
        let string_set: Vec<StringSetSpec> = self
            .string_sets
            .values()
            .map(|(_, spec)| spec.clone())
            .collect();
        let targets = self.targets.clone();
        let mut bookmarks = Vec::new();
        for (key, state) in &self.bookmarks {
            let Some(selector) = Selector::from_str(key).ok() else {
                continue;
            };
            // `bookmark-level: none` is kept as a spec without a level so
            // the engine can suppress matching headings from the outline.
            let suppressed = matches!(&state.level, Some((_, None)));
            let level = match &state.level {
                Some((_, Some(level))) => Some(*level),
                _ => None,
            };
            let label = state.label.as_ref().map(|(_, label)| label.clone());
            if !suppressed && level.is_none() && label.is_none() {
                continue;
            }
            bookmarks.push(BookmarkSpec {
                selector,
                level,
                label,
            });
        }
        let generated = if !counters.is_empty()
            || !string_set.is_empty()
            || !targets.is_empty()
            || !bookmarks.is_empty()
            || !generated_extra.is_empty()
        {
            Some(Generated {
                counters: if counters.is_empty() {
                    None
                } else {
                    Some(counters)
                },
                string_set: if string_set.is_empty() {
                    None
                } else {
                    Some(string_set)
                },
                targets: if targets.is_empty() {
                    None
                } else {
                    Some(targets)
                },
                bookmarks: if bookmarks.is_empty() {
                    None
                } else {
                    Some(bookmarks)
                },
                index: None,
                extra: generated_extra,
            })
        } else {
            None
        };
        let streams: Vec<StreamSpec> = self.streams.values().cloned().collect();
        let layout_spec = LayoutSpec {
            schema: "arrolio.layoutspec".to_string(),
            schema_version: "0.1.0".to_string(),
            page_masters: masters,
            styles: Some(styles_map),
            rules: if rules_out.is_empty() {
                None
            } else {
                Some(rules_out)
            },
            streams: if streams.is_empty() {
                None
            } else {
                Some(streams)
            },
            annotation_lanes: None,
            generated,
            layers: None,
            hierarchy: None,
            publication: None,
        };
        CssCompile {
            layout_spec,
            diagnostics: self.diagnostics,
        }
    }
}

// === END ===

/// Result of projecting a [`LayoutSpec`] back to CSS Paged Media text.
#[derive(Debug, Clone, PartialEq)]
pub struct CssEmit {
    pub css: String,
    pub diagnostics: Vec<Diagnostic>,
}

/// Emits CSS Paged Media for the subset of LayoutSpec that CSS expresses,
/// reporting constructs with no CSS representation as typed diagnostics.
pub fn emit(spec: &LayoutSpec) -> CssEmit {
    let mut emitter = Emitter::default();
    emitter.emit_spec(spec);
    CssEmit {
        css: emitter.css,
        diagnostics: emitter.diagnostics,
    }
}

#[derive(Default)]
struct Emitter {
    css: String,
    diagnostics: Vec<Diagnostic>,
}

impl Emitter {
    fn warn(&mut self, message: impl Into<String>) {
        if let Ok(diagnostic) = Diagnostic::new("ARO-CSS-002", Severity::Warning, message) {
            self.diagnostics.push(diagnostic);
        }
    }

    fn emit_spec(&mut self, spec: &LayoutSpec) {
        for (name, master) in &spec.page_masters {
            self.emit_page_master(name, master);
        }
        if let Some(styles) = &spec.styles {
            for (selector, style) in styles {
                self.emit_style_rule(selector, style);
            }
        }
        if spec.styles.is_none() {
            if let Some(rules) = &spec.rules {
                for rule in rules {
                    if let Some(selector) = role_css_selector(&rule.selector) {
                        self.emit_style_rule(&selector, &rule.style);
                    } else {
                        self.warn(format!(
                            "CSS emitter cannot express selector {}",
                            rule.selector
                        ));
                    }
                }
            }
        }
        if spec.streams.is_some() {
            self.warn("CSS emitter cannot express explicit stream specs");
        }
        if spec.generated.is_some() {
            self.warn("CSS emitter cannot express generated content specs");
        }
        if spec.annotation_lanes.is_some() {
            self.warn("CSS emitter cannot express annotation lanes");
        }
        if spec.layers.is_some() || spec.hierarchy.is_some() || spec.publication.is_some() {
            self.warn("CSS emitter cannot express layers, hierarchy or publication specs");
        }
    }

    fn emit_page_master(&mut self, name: &str, master: &PageMaster) {
        let selector = page_selector(name);
        let mut declarations = Vec::new();
        if let Some(size) = page_size_css(&master.size) {
            declarations.push(format!("size: {size}"));
        } else {
            self.warn(format!("CSS @page size cannot express {name} page size"));
        }
        match &master.margins {
            Margins::Single(length) => {
                declarations.push(format!("margin: {}", length_css(length)));
            }
            Margins::Edges(edges) => {
                if let Some(top) = &edges.top {
                    declarations.push(format!("margin-top: {}", length_css(top)));
                }
                if let Some(right) = &edges.right {
                    declarations.push(format!("margin-right: {}", length_css(right)));
                }
                if let Some(bottom) = &edges.bottom {
                    declarations.push(format!("margin-bottom: {}", length_css(bottom)));
                }
                if let Some(left) = &edges.left {
                    declarations.push(format!("margin-left: {}", length_css(left)));
                }
                if let Some(start) = &edges.start {
                    declarations.push(format!("margin-inline-start: {}", length_css(start)));
                }
                if let Some(end) = &edges.end {
                    declarations.push(format!("margin-inline-end: {}", length_css(end)));
                }
            }
        }
        if let Some(bleed) = &master.bleed {
            match bleed {
                Margins::Single(length) => {
                    declarations.push(format!("bleed: {}", length_css(length)))
                }
                Margins::Edges(_) => self.warn("CSS bleed supports only a single length"),
            }
        }
        if let Some(columns) = &master.columns {
            declarations.push(format!("column-count: {}", columns.count));
            if let Some(gap) = &columns.gap {
                declarations.push(format!("column-gap: {}", length_css(gap)));
            }
            if let Some(width) = &columns.width {
                declarations.push(format!("column-width: {}", length_css(width)));
            }
            if let Some(rule) = &columns.rule {
                if let Some(width) = &rule.width {
                    declarations.push(format!("column-rule-width: {}", length_css(width)));
                }
                if let Some(color) = &rule.color {
                    declarations.push(format!("column-rule-color: {color}"));
                }
                if let Some(style) = &rule.style {
                    declarations.push(format!("column-rule-style: {style}"));
                }
            }
        }
        for (region_name, region) in &master.regions {
            let default_body = region_name == "body"
                && matches!(region.side, None | Some(RegionSide::Body))
                && region.extent.is_none()
                && region.margin.is_none()
                && region.alignment.is_none();
            if !default_body {
                self.warn(format!(
                    "CSS emitter cannot express page region {name}.{region_name}"
                ));
            }
        }
        if master.character_grid.is_some() || master.furniture.is_some() {
            self.warn(format!(
                "CSS emitter cannot express character grid or furniture on {name}"
            ));
        }
        if declarations.is_empty() {
            self.css.push_str(&format!("{selector} {{}}\n"));
        } else {
            self.css.push_str(&format!("{selector} {{\n"));
            for declaration in declarations {
                self.css.push_str(&format!("  {declaration};\n"));
            }
            self.css.push_str("}\n");
        }
    }

    fn emit_style_rule(&mut self, selector: &str, style: &Style) {
        let mut declarations = Vec::new();
        if let Some(font) = &style.font {
            let mut families = vec![quote_font_family(font)];
            if let Some(fallbacks) = &style.font_fallbacks {
                families.extend(fallbacks.iter().map(|family| quote_font_family(family)));
            }
            declarations.push(format!("font-family: {}", families.join(", ")));
        }
        if let Some(size) = &style.size {
            declarations.push(format!("font-size: {}", length_css(size)));
        }
        if let Some(leading) = &style.leading {
            declarations.push(format!("line-height: {}", length_css(leading)));
        }
        if let Some(color) = &style.color {
            declarations.push(format!("color: {color}"));
        }
        if let Some(color) = &style.background_color {
            declarations.push(format!("background-color: {color}"));
        }
        if let Some(weight) = &style.font_weight {
            match weight {
                FontWeight::Number(number) => declarations.push(format!("font-weight: {number}")),
                FontWeight::Name(name) => declarations.push(format!("font-weight: {name}")),
            }
        }
        if let Some(font_style) = style.font_style {
            let value = match font_style {
                FontStyle::Normal => "normal",
                FontStyle::Italic => "italic",
                FontStyle::Oblique => "oblique",
            };
            declarations.push(format!("font-style: {value}"));
        }
        if let Some(align) = style.align {
            if let Some(value) = alignment_css(align) {
                declarations.push(format!("text-align: {value}"));
            } else {
                self.warn("CSS emitter cannot express vertical alignment as text-align");
            }
        }
        if let Some(decoration) = style.decoration {
            match decoration {
                DecorationKind::Underline => {
                    declarations.push("text-decoration: underline".to_string())
                }
                DecorationKind::Overline => {
                    declarations.push("text-decoration: overline".to_string())
                }
                _ => self.warn("CSS emitter cannot express this decoration kind"),
            }
        }
        if let Some(mode) = style.writing_mode {
            match writing_mode_css(mode) {
                Some(value) => declarations.push(format!("writing-mode: {value}")),
                None => self.warn("CSS emitter cannot express rl_tb writing mode"),
            }
        }
        if let Some(orientation) = style.text_orientation {
            declarations.push(format!("text-orientation: {}", orientation.as_str()));
        }
        if let Some(combine) = style.text_combine_upright {
            let value = match combine {
                TextCombineUpright::All => "all".to_string(),
                TextCombineUpright::Digits(count) => format!("digits {count}"),
            };
            declarations.push(format!("text-combine-upright: {value}"));
        }
        if let Some(autospace) = style.text_autospace {
            declarations.push(format!(
                "text-autospace: {}",
                if autospace { "ideograph-alpha" } else { "none" }
            ));
        }
        if let Some(kerning) = style.font_kerning {
            declarations.push(format!(
                "font-kerning: {}",
                if kerning { "normal" } else { "none" }
            ));
        }
        if let Some(hyphenate) = style.hyphenate {
            declarations.push(format!(
                "hyphens: {}",
                if hyphenate { "auto" } else { "manual" }
            ));
        }
        if style.hyphenation_lang.is_some() {
            self.warn("CSS emitter cannot express hyphenation_lang");
        }
        if let Some(indent) = &style.indent {
            match indent {
                Indent::Length(length) => {
                    declarations.push(format!("text-indent: {}", length_css(length)));
                }
                Indent::Structured(_) => self.warn("CSS emitter cannot express structured indent"),
            }
        }
        if let Some(space) = &style.space {
            if let Some(before) = &space.before {
                declarations.push(format!("margin-top: {}", length_css(before)));
            }
            if let Some(after) = &space.after {
                declarations.push(format!("margin-bottom: {}", length_css(after)));
            }
        }
        if let Some(breaks) = &style.breaks {
            if let Some(before) = breaks.before {
                declarations.push(format!("break-before: {}", break_css(before)));
            }
            if let Some(after) = breaks.after {
                declarations.push(format!("break-after: {}", break_css(after)));
            }
            if let Some(inside) = breaks.inside {
                declarations.push(format!("break-inside: {}", break_css(inside)));
            }
        }
        if let Some(keep) = &style.keep {
            if let Some(with_next) = keep.with_next {
                declarations.push(format!("keep-with-next: {with_next}"));
            }
            if let Some(together) = keep.together {
                declarations.push(format!("keep-together: {together}"));
            }
            if let Some(first) = keep.first {
                declarations.push(format!("widows: {first}"));
            }
            if let Some(last) = keep.last {
                declarations.push(format!("orphans: {last}"));
            }
        }
        for (key, value) in &style.extra {
            let property = key.replace('_', "-");
            match value {
                Value::String(text) => declarations.push(format!("{property}: {text}")),
                Value::Number(number) => declarations.push(format!("{property}: {number}")),
                Value::Bool(flag) => declarations.push(format!("{property}: {flag}")),
                _ => self.warn(format!("CSS emitter cannot express property {key}")),
            }
        }
        if declarations.is_empty() {
            self.css.push_str(&format!("{selector} {{}}\n"));
        } else {
            self.css.push_str(&format!("{selector} {{\n"));
            for declaration in declarations {
                self.css.push_str(&format!("  {declaration};\n"));
            }
            self.css.push_str("}\n");
        }
    }
}

fn page_selector(name: &str) -> String {
    if name == "body" {
        "@page".to_string()
    } else if let Some(rest) = name.strip_prefix("body:") {
        format!("@page{rest}")
    } else {
        format!("@page {name}")
    }
}

fn page_size_css(size: &PageSize) -> Option<String> {
    match size {
        PageSize::Named(name) => Some(
            match name {
                PageSizeName::A3 => "a3",
                PageSizeName::A4 => "a4",
                PageSizeName::A5 => "a5",
                PageSizeName::A6 => "a6",
                PageSizeName::Letter => "letter",
                PageSizeName::Legal => "legal",
                PageSizeName::Tabloid => "tabloid",
            }
            .to_string(),
        ),
        PageSize::Custom(size) => Some(format!(
            "{}pt {}pt",
            trim_float(size.width),
            trim_float(size.height)
        )),
    }
}

fn length_css(length: &Length) -> String {
    match length {
        Length::Integer(value) => format!("{value}pt"),
        Length::Float(value) => format!("{}pt", trim_float(*value)),
        Length::WithUnit { value, unit } => {
            let suffix = match unit {
                crate::common::LengthUnit::Pt => "pt",
                crate::common::LengthUnit::Mm => "mm",
                crate::common::LengthUnit::Cm => "cm",
                crate::common::LengthUnit::In => "in",
                crate::common::LengthUnit::Pc => "pc",
                crate::common::LengthUnit::Em => "em",
                crate::common::LengthUnit::Rem => "rem",
                crate::common::LengthUnit::Percent => "%",
            };
            format!("{}{suffix}", trim_float(*value))
        }
    }
}

fn trim_float(value: f64) -> String {
    let text = format!("{value}");
    if text.contains('.') && !text.contains('e') && !text.contains('E') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

fn quote_font_family(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\\\""))
}

fn alignment_css(align: Alignment) -> Option<&'static str> {
    match align {
        Alignment::Left => Some("left"),
        Alignment::Right => Some("right"),
        Alignment::Center => Some("center"),
        Alignment::Justify => Some("justify"),
        Alignment::Start => Some("start"),
        Alignment::End => Some("end"),
        Alignment::Top | Alignment::Bottom => None,
    }
}

fn writing_mode_css(mode: WritingMode) -> Option<&'static str> {
    match mode {
        WritingMode::LrTb => Some("horizontal-tb"),
        WritingMode::TbRl => Some("vertical-rl"),
        WritingMode::TbLr => Some("vertical-lr"),
        WritingMode::RlTb => None,
    }
}

fn break_css(value: BreakValue) -> &'static str {
    match value {
        BreakValue::Auto => "auto",
        BreakValue::Page => "page",
        BreakValue::Column => "column",
        BreakValue::Region => "region",
        BreakValue::Avoid => "avoid",
    }
}

fn role_css_selector(selector: &Selector) -> Option<String> {
    [selector].into_iter().find_map(|selector| {
        let [item] = selector.items.as_slice() else {
            return None;
        };
        if !item.pseudos.is_empty() {
            return None;
        }
        match item.name.as_str() {
            "paragraph" => Some("p".to_string()),
            "quote" => Some("blockquote".to_string()),
            "caption" => Some("caption".to_string()),
            "figure" => Some("figure".to_string()),
            "note" => Some("aside".to_string()),
            "code" => Some("pre".to_string()),
            "list" => Some("ul".to_string()),
            "link" => Some("a".to_string()),
            "emphasis" => Some("em".to_string()),
            "strong" => Some("strong".to_string()),
            "inline" => Some("span".to_string()),
            "term" => Some("dt".to_string()),
            "definition" => Some("dd".to_string()),
            "table-row" => Some("tr".to_string()),
            "table-cell" => Some("td".to_string()),
            "body" => Some("body".to_string()),
            name if name.starts_with('h') && name.len() == 2 => Some(name.to_string()),
            _ => None,
        }
    })
}
