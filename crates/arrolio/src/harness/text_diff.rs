//! Text similarity helpers for PDF comparison, mirroring Ruby
//! `Arrolio::Harness::TextDiff`.
//!
//! Similarity is Jaccard overlap over lowercased alphanumeric token sets;
//! paragraph matching pairs each "ours" paragraph with its best unused
//! "theirs" paragraph above a 0.3 similarity threshold.

use std::collections::BTreeSet;

/// Lowercases `text`, replaces every non-alphanumeric/non-whitespace
/// character with a space, and splits on whitespace.
pub fn tokens(text: &str) -> Vec<String> {
    let cleaned: String = text
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character.is_whitespace() {
                character
            } else {
                ' '
            }
        })
        .collect();
    cleaned.split_whitespace().map(str::to_string).collect()
}

/// Jaccard similarity of the token sets: 1.0 when both texts are empty,
/// 0.0 when exactly one is empty.
pub fn similarity(a: &str, b: &str) -> f64 {
    let ta: BTreeSet<String> = tokens(a).into_iter().collect();
    let tb: BTreeSet<String> = tokens(b).into_iter().collect();
    if ta.is_empty() && tb.is_empty() {
        return 1.0;
    }
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let intersection = ta.intersection(&tb).count();
    let union = ta.union(&tb).count();
    intersection as f64 / union as f64
}

/// Splits text on blank (or whitespace-only) lines, trimming each
/// paragraph and dropping empty ones.
pub fn paragraphs(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut pieces: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'\n' {
            index += 1;
            continue;
        }
        let mut end = index + 1;
        while end < bytes.len() && bytes[end].is_ascii_whitespace() {
            end += 1;
        }
        // Ruby `\n\s*\n`: look for the last newline in the whitespace run
        // after the opening newline (regex backtracking finds it).
        let last_newline = bytes[index + 1..end]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map(|offset| index + 1 + offset);
        match last_newline {
            Some(newline) => {
                pieces.push(&text[start..index]);
                start = newline + 1;
                index = newline + 1;
            }
            None => {
                index += 1;
            }
        }
    }
    pieces.push(&text[start..]);
    pieces
        .into_iter()
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(str::to_string)
        .collect()
}

/// One "ours" paragraph paired with its best matching "theirs" paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphMatch {
    pub ours: String,
    pub theirs: Option<String>,
    pub similarity: f64,
}

/// Pairs each "ours" paragraph with its best unused "theirs" paragraph
/// whose similarity is at least 0.3; unmatched paragraphs carry
/// `theirs: None` and `similarity: 0.0`.
pub fn match_paragraphs(ours: &str, theirs: &str) -> Vec<ParagraphMatch> {
    let ours_paragraphs = paragraphs(ours);
    let theirs_paragraphs = paragraphs(theirs);
    let mut used = vec![false; theirs_paragraphs.len()];

    ours_paragraphs
        .into_iter()
        .map(|ours_paragraph| {
            let mut best_index: Option<usize> = None;
            let mut best_similarity = 0.0;
            for (index, theirs_paragraph) in theirs_paragraphs.iter().enumerate() {
                if used[index] {
                    continue;
                }
                let score = similarity(&ours_paragraph, theirs_paragraph);
                if score > best_similarity {
                    best_similarity = score;
                    best_index = Some(index);
                }
            }

            if let Some(index) = best_index {
                if best_similarity >= 0.3 {
                    used[index] = true;
                    return ParagraphMatch {
                        theirs: Some(theirs_paragraphs[index].clone()),
                        ours: ours_paragraph,
                        similarity: best_similarity,
                    };
                }
            }
            ParagraphMatch {
                ours: ours_paragraph,
                theirs: None,
                similarity: 0.0,
            }
        })
        .collect()
}
