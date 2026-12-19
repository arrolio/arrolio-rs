//! CHAM front end (subset): inline marker parsing mirroring the Ruby
//! `Arrolio::Frontend::Cham.parse_inline_markers`.

use std::collections::BTreeMap;

use crate::diagnostics::{Diagnostic, Severity};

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
                        push_diagnostic(
                            &mut diagnostics,
                            "ARO-CONTENT-001",
                            format!("Closing marker {{/{id}}} has no matching opening marker"),
                        );
                    }
                } else if open_markers.contains_key(&id) || ranges.contains_key(&id) {
                    push_diagnostic(
                        &mut diagnostics,
                        "ARO-CONTENT-002",
                        format!("Duplicate annotation marker id {id}"),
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
        push_diagnostic(
            &mut diagnostics,
            "ARO-CONTENT-001",
            format!("Opening marker {{{id}}} is never closed"),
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

fn push_diagnostic(diagnostics: &mut Vec<Diagnostic>, code: &str, message: String) {
    if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
        diagnostics.push(diagnostic);
    }
}
