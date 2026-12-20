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
//! Explicit `text-orientation: upright` / `sideways` overrides and
//! tate-chu-yoko (`text-combine-upright`) combine runs are applied by
//! [`segment_runs_with`].
//!
//! Glyph advances along the column follow the writing axis: upright
//! glyphs use the font's vertical advance (`vmtx` through
//! [`GlyphMeasurer::vertical_advance`], with the em advance as fallback),
//! while rotated glyphs use their horizontal advance width. A
//! tate-chu-yoko group occupies a single em cell along the column.
//!
//! Tate-chu-yoko representation: [`segment_runs_with`] isolates a
//! 2–4 character ASCII digit (or, under `text-combine-upright: all`,
//! alphanumeric) group into its own [`ParagraphRun`] carrying
//! `tate_chu_yoko = true` and `vertical_orientation = Upright`; the
//! group's inline advance is one em (`tcy_cell_advance`, distributed
//! evenly across its characters in PSM per-glyph advances). PSM emission
//! marks the run by adding `text_combine_upright` (CSS keyword form) to
//! the run style's `extra` map.

use crate::common::{Alignment, Point, TextCombineUpright, TextOrientation, WritingMode};
use crate::flowables::LineBreak;
use crate::fontmetrics::GlyphMeasurer;
use crate::psm::Orientation;

use super::greedy_layout_with_measure;
use super::knuth_plass::knuth_plass_layout_with_measure;
use super::{InlineMeasure, Line, ParagraphRun};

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

/// Orientation of `character` under `text_orientation`: `Mixed` follows
/// UAX #50, `Upright` keeps every glyph upright and `Sideways` rotates
/// every glyph.
pub fn orientation_for_character(
    character: char,
    text_orientation: TextOrientation,
) -> Orientation {
    match text_orientation {
        TextOrientation::Mixed => {
            if upright(character) {
                Orientation::Upright
            } else {
                Orientation::Rotated
            }
        }
        TextOrientation::Upright => Orientation::Upright,
        TextOrientation::Sideways => Orientation::Rotated,
    }
}

/// Advance of one character along the vertical inline (column) axis:
/// upright glyphs use the font's vertical advance (`vmtx`) and rotated
/// glyphs use their horizontal advance width.
pub fn vertical_advance(
    measurer: &GlyphMeasurer,
    character: char,
    font_size: f64,
    orientation: Orientation,
) -> f64 {
    match orientation {
        Orientation::Upright => measurer.vertical_advance(character, font_size),
        Orientation::Rotated => measurer.advance_width(character, font_size),
    }
}

/// Inline advance of a tate-chu-yoko group: one em cell along the column.
pub fn tcy_cell_advance(font_size: f64) -> f64 {
    font_size
}

/// Placement shift of a CJK punctuation glyph inside its vertical em
/// cell, in points, in PSM canonical coordinates (x right, y down).
///
/// In vertical writing (`tb_rl` / `tb_lr`) the horizontal fallback forms
/// of `。` `、` `，` `．` `：` `；` sit in the lower-left of the horizontal
/// em box; under the upright vertical frame that is the upper-left of
/// the cell, so they are shifted right by half an em and up by a tenth
/// of an em toward the upper-right of the cell (右上). Other characters
/// keep their default position and return `None`.
pub fn vertical_punctuation_offset(character: char, font_size: f64) -> Option<Point> {
    let (x, y) = match character {
        '。' | '、' | '，' | '．' | '：' | '；' => (0.5, -0.1),
        _ => return None,
    };
    Some(Point {
        x: x * font_size,
        y: y * font_size,
    })
}

/// A paragraph run paired with its vertical orientation.
#[derive(Debug, Clone, PartialEq)]
pub struct OrientedRun {
    pub run: ParagraphRun,
    pub orientation: Orientation,
    /// True when the run is a tate-chu-yoko group combined into one em
    /// cell.
    pub tate_chu_yoko: bool,
}

/// Splits every run at UAX #50 orientation boundaries so that each
/// returned run is homogeneously upright or rotated, preserving every
/// style field on the cloned runs. Empty runs are dropped.
pub fn segment_runs(runs: &[ParagraphRun]) -> Vec<OrientedRun> {
    segment_runs_with(runs, TextOrientation::Mixed, None)
}

/// Splits every run into homogeneously oriented pieces under explicit
/// vertical layout options (`text-orientation` and
/// `text-combine-upright`). When `combine_upright` is set, a run of
/// 2–4 consecutive ASCII digits (plus ASCII letters under `all`) becomes
/// its own upright tate-chu-yoko piece with `tate_chu_yoko = true`.
/// Empty runs are dropped.
pub fn segment_runs_with(
    runs: &[ParagraphRun],
    text_orientation: TextOrientation,
    combine_upright: Option<TextCombineUpright>,
) -> Vec<OrientedRun> {
    let mut segmented = Vec::new();
    for run in runs {
        let chars: Vec<char> = run.text.chars().collect();
        let mut pieces: Vec<(String, Orientation, bool)> = Vec::new();
        let mut index = 0usize;
        while index < chars.len() {
            if let Some(combine) = combine_upright {
                let allows_letters = combine.combines_letters();
                if is_tcy_character(chars[index], allows_letters) {
                    let max_length = combine.max_length();
                    let mut end = index;
                    while end < chars.len()
                        && end - index < max_length
                        && is_tcy_character(chars[end], allows_letters)
                    {
                        end += 1;
                    }
                    if end - index >= 2 {
                        let text: String = chars[index..end].iter().collect();
                        pieces.push((text, Orientation::Upright, true));
                        index = end;
                        continue;
                    }
                }
            }
            let orientation = orientation_for_character(chars[index], text_orientation);
            match pieces.last_mut() {
                Some((text, existing, false)) if *existing == orientation => {
                    text.push(chars[index]);
                }
                _ => pieces.push((chars[index].to_string(), orientation, false)),
            }
            index += 1;
        }
        for (text, orientation, tate_chu_yoko) in pieces {
            let mut piece = run.clone();
            piece.text = text;
            piece.vertical_orientation = Some(orientation);
            piece.tate_chu_yoko = tate_chu_yoko;
            segmented.push(OrientedRun {
                run: piece,
                orientation,
                tate_chu_yoko,
            });
        }
    }
    segmented
}

fn is_tcy_character(character: char, allows_letters: bool) -> bool {
    character.is_ascii_digit() || (allows_letters && character.is_ascii_alphabetic())
}

/// Orientation of a run produced by [`segment_runs`]: the first character
/// decides because the run is homogeneously oriented. Empty text yields
/// `None`.
pub fn orientation_for_text(text: &str) -> Option<Orientation> {
    orientation_for_text_with(text, TextOrientation::Mixed, None)
}

/// Orientation of `text` under the given vertical layout options. Text
/// itself is not split: the orientation of its first resulting piece is
/// returned. Empty text yields `None`.
pub fn orientation_for_text_with(
    text: &str,
    text_orientation: TextOrientation,
    combine_upright: Option<TextCombineUpright>,
) -> Option<Orientation> {
    let run = ParagraphRun::plain(text, 12.0);
    segment_runs_with(
        std::slice::from_ref(&run),
        text_orientation,
        combine_upright,
    )
    .first()
    .map(|oriented| oriented.orientation)
}

/// Vertical inline measurement: upright glyphs advance by their vertical
/// (`vmtx`) advance, rotated glyphs by their horizontal width, and
/// tate-chu-yoko groups by one em cell. Applies the CJK typographic
/// adjustments (punctuation compression and, when enabled, Han–Latin
/// automatic spacing).
struct VerticalMeasure {
    text_autospace: bool,
}

impl VerticalMeasure {
    fn char_advance(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        character: char,
        size: f64,
    ) -> f64 {
        if run.tate_chu_yoko {
            let total = run.text.chars().count().max(1) as f64;
            return tcy_cell_advance(size) / total;
        }
        let orientation = run
            .vertical_orientation
            .unwrap_or_else(|| orientation_for_character(character, TextOrientation::Mixed));
        vertical_advance(measurer, character, size, orientation)
    }
}

impl InlineMeasure for VerticalMeasure {
    fn char_break_width(
        &self,
        fallback: &GlyphMeasurer,
        _first_font_size: f64,
        run: &ParagraphRun,
        character: char,
    ) -> f64 {
        let size = run.font_size * run.font_size_scale;
        if run.tate_chu_yoko {
            let total = run.text.chars().count().max(1) as f64;
            return tcy_cell_advance(size) / total;
        }
        let measurer = super::measurer_for(run, fallback);
        self.char_advance(&measurer, run, character, size)
    }

    fn char_base_advance(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        character: char,
    ) -> f64 {
        let size = run.font_size * run.font_size_scale;
        self.char_advance(measurer, run, character, size)
    }

    fn text_autospace(&self) -> bool {
        self.text_autospace
    }

    /// Along a vertical column, only rotated runs kern: their inline
    /// advance is the horizontal advance width, so horizontal pair
    /// kerning applies. Upright glyphs and tate-chu-yoko groups do not
    /// kern.
    fn pair_kerning(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        left: char,
        right: char,
    ) -> f64 {
        if !run.font_kerning || run.tate_chu_yoko {
            return 0.0;
        }
        let orientation = run
            .vertical_orientation
            .unwrap_or_else(|| orientation_for_character(left, TextOrientation::Mixed));
        if orientation == Orientation::Rotated {
            measurer.kern(left, right, run.font_size * run.font_size_scale)
        } else {
            0.0
        }
    }

    fn text_width(&self, measurer: &GlyphMeasurer, run: &ParagraphRun, text: &str) -> f64 {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return 0.0;
        }
        let size = run.font_size * run.font_size_scale;
        if run.tate_chu_yoko {
            let total = run.text.chars().count().max(1) as f64;
            return tcy_cell_advance(size) * chars.len() as f64 / total;
        }
        let orientation = run
            .vertical_orientation
            .unwrap_or_else(|| orientation_for_character(chars[0], TextOrientation::Mixed));
        let mut total: f64 = chars
            .iter()
            .map(|character| vertical_advance(measurer, *character, size, orientation))
            .sum();
        total += run.character_spacing * (chars.len() as f64 - 1.0).max(0.0);
        total
    }
}

/// Options for vertical column layout: `text-orientation`,
/// `text-combine-upright` and Han–Latin automatic spacing (中西文間隔).
///
/// `text_autospace` is opt-in (default off) on both horizontal and
/// vertical text so metrics stay deterministic and existing layouts are
/// unchanged; set it via the style's `text_autospace` flag (YAML/CSS
/// `text-autospace: ideograph-alpha`) or directly here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VerticalLayoutOptions {
    pub text_orientation: TextOrientation,
    pub combine_upright: Option<TextCombineUpright>,
    pub text_autospace: bool,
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

impl VerticalLayout {
    /// Returns the sub-layout spanning columns `start..end` in logical
    /// reading order, with column block-axis offsets recomputed for the
    /// subset and `width` covering only those columns. The column length
    /// (`height`) and line height are preserved; an empty range yields an
    /// empty layout with zero width and height. Out-of-range bounds are
    /// clamped to the column list.
    pub fn column_slice(&self, start: usize, end: usize) -> VerticalLayout {
        let end = end.min(self.columns.len());
        let start = start.min(end);
        let slice = &self.columns[start..end];
        let count = slice.len();
        let total_width: f64 = slice.iter().map(|column| column.width).sum();
        let columns = slice
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let x = match self.writing_mode {
                    WritingMode::TbLr => index as f64 * self.line_height,
                    _ => (count - 1 - index) as f64 * self.line_height,
                };
                VerticalColumn {
                    line: column.line.clone(),
                    x,
                    width: column.width,
                }
            })
            .collect();
        VerticalLayout {
            columns,
            width: if count == 0 { 0.0 } else { total_width },
            height: if count == 0 { 0.0 } else { self.height },
            line_height: self.line_height,
            writing_mode: self.writing_mode,
        }
    }
}

/// Reconstructs the paragraph runs of `columns` in logical reading order
/// by concatenating each column's placed runs.
///
/// Unlike horizontal line collection no space separator is inserted
/// between columns: a vertical column break falls between characters of
/// the same text, so the concatenation preserves the exact text content
/// and order for continuation on the next page.
pub fn collect_column_runs(columns: &[VerticalColumn]) -> Vec<ParagraphRun> {
    let mut runs = Vec::new();
    for column in columns {
        for placed in &column.line.placed_runs {
            if !placed.run.text.is_empty() {
                runs.push(placed.run.clone());
            }
        }
    }
    runs
}

/// Lays `runs` out into vertical columns whose inline length is at most
/// `column_length` points, using the default `mixed` text orientation
/// and no tate-chu-yoko combination.
pub fn layout_vertical(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    writing_mode: WritingMode,
    column_length: f64,
    line_height: f64,
    align: Alignment,
    line_break: LineBreak,
) -> VerticalLayout {
    layout_vertical_with(
        runs,
        measurer,
        writing_mode,
        column_length,
        line_height,
        align,
        line_break,
        VerticalLayoutOptions::default(),
    )
}

/// Lays `runs` out into vertical columns whose inline length is at most
/// `column_length` points under the given vertical layout options.
///
/// Runs are segmented at orientation and tate-chu-yoko boundaries, then
/// the chosen line breaker measures along the vertical inline axis:
/// upright glyphs advance by their vertical (`vmtx`) advance (the em
/// advance when the font has no vertical metrics), rotated glyphs by
/// their horizontal advance width, and a tate-chu-yoko group by one em
/// cell. Each laid-out [`Line`] becomes a column. Columns are ordered in
/// logical reading order and carry block-relative x offsets: `tb_rl`
/// columns progress from the right edge leftwards, `tb_lr` columns from
/// the left edge rightwards.
#[allow(clippy::too_many_arguments)]
pub fn layout_vertical_with(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    writing_mode: WritingMode,
    column_length: f64,
    line_height: f64,
    align: Alignment,
    line_break: LineBreak,
    options: VerticalLayoutOptions,
) -> VerticalLayout {
    let segmented = segment_runs_with(runs, options.text_orientation, options.combine_upright);
    let oriented: Vec<ParagraphRun> = segmented.into_iter().map(|item| item.run).collect();
    let measure = VerticalMeasure {
        text_autospace: options.text_autospace,
    };
    let lines = match line_break {
        LineBreak::KnuthPlass => knuth_plass_layout_with_measure(
            &oriented,
            measurer,
            column_length,
            align,
            None,
            &measure,
        ),
        LineBreak::Greedy => {
            greedy_layout_with_measure(&oriented, measurer, column_length, align, None, &measure)
        }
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
