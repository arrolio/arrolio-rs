//! Vertical writing: UAX #50 default text orientation, run segmentation
//! and column layout for `tb_rl` / `tb_lr`.
//!
//! Default text orientation follows [UAX #50 *Unicode Vertical Text
//! Layout*](https://www.unicode.org/reports/tr50/): characters whose
//! default orientation is upright (`U`) — Han ideographs and extensions,
//! Hiragana, Katakana, Hangul, Bopomofo, CJK symbols and punctuation,
//! fullwidth forms, vertical presentation forms — stay upright in a
//! vertical column; everything else (Latin, Greek, Cyrillic, digits, most
//! Latin punctuation, halfwidth forms) takes the rotated (`R`) fallback.
//! Explicit `text-orientation: upright` / `sideways` overrides are not
//! modelled in this slice.

use crate::common::{Alignment, WritingMode};
use crate::flowables::LineBreak;
use crate::fontmetrics::GlyphMeasurer;
use crate::psm::Orientation;

use super::knuth_plass::knuth_plass_layout;
use super::{greedy_layout, Line, ParagraphRun};

/// Whether `character` has the UAX #50 default upright (`U`) orientation.
///
/// This covers the CJK upright blocks; all other characters — Latin,
/// Greek, Cyrillic, digits, Latin punctuation and halfwidth forms — are
/// rotated by default.
pub fn upright(character: char) -> bool {
    let code = character as u32;
    matches!(
        code,
        0x1100..=0x11FF        // Hangul Jamo
        | 0x2E80..=0x2EFF      // CJK Radicals Supplement
        | 0x2F00..=0x2FDF      // Kangxi Radicals
        | 0x2FF0..=0x2FFF      // Ideographic Description Characters
        | 0x3000..=0x303F      // CJK Symbols and Punctuation
        | 0x3040..=0x309F      // Hiragana
        | 0x30A0..=0x30FF      // Katakana (including ー U+30FC)
        | 0x3100..=0x312F      // Bopomofo
        | 0x3130..=0x318F      // Hangul Compatibility Jamo
        | 0x3190..=0x319F      // Kanbun
        | 0x31A0..=0x31BF      // Bopomofo Extended
        | 0x31C0..=0x31EF      // CJK Strokes
        | 0x31F0..=0x31FF      // Katakana Phonetic Extensions
        | 0x3200..=0x32FF      // Enclosed CJK Letters and Months
        | 0x3300..=0x33FF      // CJK Compatibility
        | 0x3400..=0x4DBF      // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF      // CJK Unified Ideographs
        | 0xA960..=0xA97F      // Hangul Jamo Extended-A
        | 0xAC00..=0xD7A3      // Hangul Syllables
        | 0xD7B0..=0xD7FF      // Hangul Jamo Extended-B
        | 0xF900..=0xFAFF      // CJK Compatibility Ideographs
        | 0xFE10..=0xFE1F      // Vertical Forms
        | 0xFE30..=0xFE4F      // CJK Compatibility Forms
        | 0xFF01..=0xFF60      // Fullwidth Forms (ASCII and punctuation)
        | 0xFFE0..=0xFFE6      // Fullwidth signs
        | 0x1B000..=0x1B16F    // Kana Supplement / Kana Extended-A
        | 0x20000..=0x2EBEF    // CJK Unified Ideographs Extensions B-F
        | 0x2EBF0..=0x2EE5F    // CJK Unified Ideographs Extension I
        | 0x2F800..=0x2FA1F    // CJK Compatibility Ideographs Supplement
        | 0x30000..=0x323AF    // CJK Unified Ideographs Extensions G-H
    )
}

/// A paragraph run paired with its UAX #50 vertical orientation.
#[derive(Debug, Clone, PartialEq)]
pub struct OrientedRun {
    pub run: ParagraphRun,
    pub orientation: Orientation,
}

/// Splits every run at UAX #50 orientation boundaries so that each
/// returned run is homogeneously upright or rotated, preserving every
/// style field on the cloned runs. Empty runs are dropped.
pub fn segment_runs(runs: &[ParagraphRun]) -> Vec<OrientedRun> {
    let mut segmented = Vec::new();
    for run in runs {
        let mut current = String::new();
        let mut current_orientation: Option<Orientation> = None;
        for character in run.text.chars() {
            let orientation = if upright(character) {
                Orientation::Upright
            } else {
                Orientation::Rotated
            };
            if let Some(existing) = current_orientation {
                if existing != orientation {
                    let mut piece = run.clone();
                    piece.text = std::mem::take(&mut current);
                    segmented.push(OrientedRun {
                        run: piece,
                        orientation: existing,
                    });
                }
            }
            current_orientation = Some(orientation);
            current.push(character);
        }
        if let Some(orientation) = current_orientation {
            let mut piece = run.clone();
            piece.text = current;
            segmented.push(OrientedRun {
                run: piece,
                orientation,
            });
        }
    }
    segmented
}

/// Orientation of a run produced by [`segment_runs`]: the first character
/// decides because the run is homogeneously oriented. Empty text yields
/// `None`.
pub fn orientation_for_text(text: &str) -> Option<Orientation> {
    text.chars().next().map(|character| {
        if upright(character) {
            Orientation::Upright
        } else {
            Orientation::Rotated
        }
    })
}

/// One vertical column: the column's text laid out along the inline
/// (vertical) axis, its offset from the block's left edge and its
/// advance (the line height).
#[derive(Debug, Clone, PartialEq)]
pub struct VerticalColumn {
    pub line: Line,
    /// Left edge of the column relative to the block's left edge.
    pub x: f64,
    /// Column advance along the block axis (the line height).
    pub width: f64,
}

/// The result of laying a vertical text block out into columns.
#[derive(Debug, Clone, PartialEq)]
pub struct VerticalLayout {
    /// Columns in logical reading order: the first column is the first
    /// one read (`tb_rl`: rightmost; `tb_lr`: leftmost).
    pub columns: Vec<VerticalColumn>,
    /// Total block width: `columns.len() * line_height`.
    pub width: f64,
    /// Column length limit along the vertical inline axis.
    pub height: f64,
    pub line_height: f64,
    pub writing_mode: WritingMode,
}

/// Lays `runs` out into vertical columns whose inline length is at most
/// `column_length` points.
///
/// The line breaker runs over the orientation-segmented runs with
/// `column_length` as its measure: each laid-out [`Line`] becomes a
/// column, advancing along the inline axis by the same glyph widths as
/// horizontal text. Columns are ordered in logical reading order and
/// carry block-relative x offsets: `tb_rl` columns progress from the
/// right edge leftwards, `tb_lr` columns from the left edge rightwards.
pub fn layout_vertical(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    writing_mode: WritingMode,
    column_length: f64,
    line_height: f64,
    align: Alignment,
    line_break: LineBreak,
) -> VerticalLayout {
    let segmented = segment_runs(runs);
    let oriented: Vec<ParagraphRun> = segmented.into_iter().map(|item| item.run).collect();
    let lines = match line_break {
        LineBreak::KnuthPlass => knuth_plass_layout(&oriented, measurer, column_length, align),
        LineBreak::Greedy => greedy_layout(&oriented, measurer, column_length, align),
    };
    let count = lines.len();
    let total_width = count as f64 * line_height;
    let columns = lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let x = match writing_mode {
                WritingMode::TbLr => index as f64 * line_height,
                _ => (count - 1 - index) as f64 * line_height,
            };
            VerticalColumn {
                line,
                x,
                width: line_height,
            }
        })
        .collect();
    VerticalLayout {
        columns,
        width: total_width,
        height: if count == 0 { 0.0 } else { column_length },
        line_height,
        writing_mode,
    }
}
