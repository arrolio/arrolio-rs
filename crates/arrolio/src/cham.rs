//! CHAM front end (subset) mirroring Ruby `Arrolio::Frontend::Cham`:
//! inline marker parsing plus CHAM annotation-entry parsing.
//!
//! Diagnostics use the shared Rust [`Diagnostic`] model: the Ruby
//! `Psm::Diagnostic.new(code:, severity: 'warning', message:, source: {...})`
//! maps to `Diagnostic` with `Severity::Warning` and a structured
//! [`DiagnosticSource`] carrying `stage: content` and (for malformed
//! entries) `path: <line number>`.

use std::collections::BTreeMap;

use crate::content::{Annotation, Headword, NodeRefTarget, Target, ValueOrInlines};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};

#[derive(Debug, Clone, PartialEq)]
pub struct ChamMarkers {
    pub stripped_text: String,
    pub ranges: BTreeMap<u32, (usize, usize)>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ChamMarkers {
    pub fn range(&self, id: u32) -> Option<(usize, usize)> {
        self.ranges.get(&id).copied()
    }
}

/// Result of `parse_annotations`: parsed annotations plus typed
/// diagnostics for malformed entry lines.
#[derive(Debug, Clone, PartialEq)]
pub struct ChamAnnotations {
    pub annotations: Vec<Annotation>,
    pub diagnostics: Vec<Diagnostic>,
}

const DIRECTIVES: [&str; 7] = [
    "contributor",
    "role",
    "dynasty",
    "era",
    "era_year",
    "iso",
    "nature",
];

/// Strips `{N}` / `{/N}` markers and returns half-open character offsets on
/// the clean text. Duplicate ids emit ARO-CONTENT-002; unmatched or
/// unclosed markers emit ARO-CONTENT-001.
pub fn parse_inline_markers(text: &str) -> ChamMarkers {
    let chars: Vec<char> = text.chars().collect();
    let mut stripped = String::new();
    let mut stripped_len = 0usize;
    let mut open_markers: BTreeMap<u32, usize> = BTreeMap::new();
    let mut ranges: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let marker = parse_marker(&chars, index);
        match marker {
            Some((closing, id, consumed)) => {
                if closing {
                    if let Some(start) = open_markers.remove(&id) {
                        ranges.insert(id, (start, stripped_len));
                    } else {
                        push_content_diagnostic(
                            &mut diagnostics,
                            "ARO-CONTENT-001",
                            format!("Closing marker {{/{id}}} has no matching opening marker"),
                            None,
                        );
                    }
                } else if open_markers.contains_key(&id) || ranges.contains_key(&id) {
                    push_content_diagnostic(
                        &mut diagnostics,
                        "ARO-CONTENT-002",
                        format!("Duplicate annotation marker id {id}"),
                        None,
                    );
                } else {
                    open_markers.insert(id, stripped_len);
                }
                index += consumed;
            }
            None => {
                stripped.push(chars[index]);
                stripped_len += 1;
                index += 1;
            }
        }
    }
    for id in open_markers.keys() {
        push_content_diagnostic(
            &mut diagnostics,
            "ARO-CONTENT-001",
            format!("Opening marker {{{id}}} is never closed"),
            None,
        );
    }
    ChamMarkers {
        stripped_text: stripped,
        ranges,
        diagnostics,
    }
}

fn parse_marker(chars: &[char], index: usize) -> Option<(bool, u32, usize)> {
    if chars.get(index) != Some(&'{') {
        return None;
    }
    let mut cursor = index + 1;
    let closing = chars.get(cursor) == Some(&'/');
    if closing {
        cursor += 1;
    }
    let digits_start = cursor;
    while matches!(chars.get(cursor), Some(character) if character.is_ascii_digit()) {
        cursor += 1;
    }
    if cursor == digits_start || chars.get(cursor) != Some(&'}') {
        return None;
    }
    let digits: String = chars[digits_start..cursor].iter().collect();
    let id: u32 = digits.parse().ok()?;
    Some((closing, id, cursor + 1 - index))
}

/// Parses CHAM annotation-entry lines, skipping blank lines, headings,
/// frontmatter and section directives (`@contributor: ...`, `@role: ...`).
pub fn parse_annotations(text: &str) -> ChamAnnotations {
    let mut annotations = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
            continue;
        }
        if directive_line(line) {
            continue;
        }
        if let Some(entry) = parse_entry(line, line_number, &mut diagnostics) {
            annotations.push(entry);
        }
    }
    ChamAnnotations {
        annotations,
        diagnostics,
    }
}

/// Parses a CHAM target spelling into the content model's [`Target`]:
/// `{N}` -> `Marker`, `@title`/`@full` -> `NodeRef`,
/// `@verse:N:C-E`/`@position:N:C-E`/`@v:N` -> `VerseRange`,
/// `[text]`/`N[text]` -> `TextQuote`.
pub fn parse_target(raw: &str) -> Option<Target> {
    if let Some(inner) = raw
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        if is_digits(inner) {
            let marker_id = inner.parse::<u32>().ok()?;
            return Some(Target::Marker { marker_id });
        }
        return None;
    }
    if let Some(rest) = raw.strip_prefix('@') {
        return match rest {
            "title" => Some(Target::NodeRef {
                target: NodeRefTarget::Title,
            }),
            "full" => Some(Target::NodeRef {
                target: NodeRefTarget::Full,
            }),
            other => parse_at_target(other),
        };
    }
    if raw.starts_with('[') {
        return parse_quoted_target(None, raw);
    }
    let digit_len = raw.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if digit_len > 0 {
        let digits = &raw[..digit_len];
        let rest = &raw[digit_len..];
        if rest.starts_with('[') {
            let verse_hint = digits.parse::<u32>().ok()?;
            return parse_quoted_target(Some(verse_hint), rest);
        }
    }
    None
}

fn parse_at_target(rest: &str) -> Option<Target> {
    if let Some(line) = rest.strip_prefix("v:") {
        if is_digits(line) {
            let line = line.parse::<u32>().ok()?;
            return Some(Target::VerseRange {
                line,
                char: None,
                end: None,
                whole: Some(true),
            });
        }
        return None;
    }
    let body = rest
        .strip_prefix("verse:")
        .or_else(|| rest.strip_prefix("position:"))?;
    let mut parts = body.split(':');
    let line_text = parts.next()?;
    let char_text = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !is_digits(line_text) {
        return None;
    }
    let line = line_text.parse::<u32>().ok()?;
    let (char_digits, end_digits) = match char_text.split_once('-') {
        Some((start, end)) => (start, Some(end)),
        None => (char_text, None),
    };
    if !is_digits(char_digits) {
        return None;
    }
    let char_position = char_digits.parse::<u32>().ok()?;
    let end = match end_digits {
        Some(text) => {
            if !is_digits(text) {
                return None;
            }
            Some(text.parse::<u32>().ok()?)
        }
        None => None,
    };
    Some(Target::VerseRange {
        line,
        char: Some(char_position),
        end,
        whole: None,
    })
}

fn parse_quoted_target(verse_hint: Option<u32>, bracketed: &str) -> Option<Target> {
    let inner = bracketed.strip_prefix('[')?.strip_suffix(']')?;
    if inner.contains(']') {
        return None;
    }
    Some(Target::TextQuote {
        quote: inner.to_string(),
        verse_hint,
    })
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn directive_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('@') else {
        return false;
    };
    if DIRECTIVES.contains(&rest) {
        return true;
    }
    let mut chars = rest.chars();
    let mut saw_letter = false;
    while let Some(character) = chars.next() {
        if character.is_ascii_lowercase() || character == '_' {
            saw_letter = true;
            continue;
        }
        if character == ':' {
            return saw_letter && matches!(chars.next(), Some(next) if next.is_whitespace());
        }
        return false;
    }
    false
}

fn parse_entry(
    line: &str,
    line_number: usize,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Annotation> {
    let Some(bracket_start) = line.find('[') else {
        push_malformed(diagnostics, line_number, "missing [value] bracket");
        return None;
    };
    let mut head = line[..bracket_start].split_whitespace();
    let Some(target_raw) = head.next() else {
        push_malformed(diagnostics, line_number, "expected target and kind");
        return None;
    };
    let Some(kind) = head.next() else {
        push_malformed(diagnostics, line_number, "expected target and kind");
        return None;
    };
    let Some(target) = parse_target(target_raw) else {
        push_malformed(
            diagnostics,
            line_number,
            &format!("unsupported target {target_raw}"),
        );
        return None;
    };
    let params = parse_params(head, line_number, diagnostics);
    let brackets = scan_brackets(&line[bracket_start..]);
    if brackets.is_empty() || brackets.len() > 2 {
        push_malformed(
            diagnostics,
            line_number,
            "expected one or two [value] brackets",
        );
        return None;
    }
    let headword = if brackets.len() == 2 {
        Some(brackets[0].clone())
    } else {
        None
    };
    let value = brackets.last().expect("bracket list is non-empty").clone();
    Some(build_annotation(
        line_number,
        target,
        kind,
        params,
        headword,
        value,
    ))
}

fn parse_params<'a>(
    tokens: impl Iterator<Item = &'a str>,
    line_number: usize,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<String, String> {
    let mut params = BTreeMap::new();
    for token in tokens {
        let split_at = token.find(['=', ':']);
        match split_at {
            Some(index) => {
                let key = &token[..index];
                let raw = &token[index + 1..];
                if key.is_empty() {
                    push_malformed(
                        diagnostics,
                        line_number,
                        &format!("malformed param {token}"),
                    );
                } else {
                    params.insert(key.to_string(), raw.to_string());
                }
            }
            None => push_malformed(
                diagnostics,
                line_number,
                &format!("malformed param {token}"),
            ),
        }
    }
    params
}

fn scan_brackets(text: &str) -> Vec<String> {
    let mut brackets = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'[' {
            if let Some(offset) = text[index + 1..].find(']') {
                let content_end = index + 1 + offset;
                brackets.push(text[index + 1..content_end].to_string());
                index = content_end + 1;
                continue;
            }
            break;
        }
        index += 1;
    }
    brackets
}

fn build_annotation(
    line_number: usize,
    target: Target,
    kind: &str,
    params: BTreeMap<String, String>,
    headword: Option<String>,
    value: String,
) -> Annotation {
    Annotation {
        id: format!("cham-{line_number}"),
        target,
        kind: kind.to_string(),
        params: Some(params),
        headword: headword.map(Headword::Text),
        payload: None,
        value: Some(ValueOrInlines::Text(value)),
        layer: None,
        order: None,
        display_order: None,
        contributor: None,
    }
}

fn push_malformed(diagnostics: &mut Vec<Diagnostic>, line_number: usize, reason: &str) {
    let message = format!("Malformed CHAM annotation entry on line {line_number}: {reason}");
    push_content_diagnostic(
        diagnostics,
        "ARO-CONTENT-001",
        message,
        Some(line_number.to_string()),
    );
}

fn push_content_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    code: &str,
    message: String,
    path: Option<String>,
) {
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Content),
        path,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
        diagnostics.push(diagnostic.with_source(source));
    }
}
