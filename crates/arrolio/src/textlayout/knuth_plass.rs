//! Optimal paragraph line breaking via the Knuth-Plass dynamic
//! program, mirroring Ruby `Arrolio::TextLayout::KnuthPlass`
//! (`ItemBuilder`, `Item`, `Breaker`).
//!
//! Items are boxes (words), glue (inter-word space with stretch and
//! shrink) and penalties (potential breaks, including forced breaks).
//! The breaker minimizes total demerits over an active-node dynamic
//! program and returns the same `Line` shape as `greedy_layout`.

use std::sync::Arc;

use super::{
    cjk, measurer_for, next_char_in_runs, BaselineShift, HorizontalMeasure, InlineMeasure, Line,
    ParagraphRun, PlacedRun, RunDirection,
};
use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;
use crate::hyphenation::Hyphenator;
use crate::psm::Orientation;

/// Penalty attached to a hyphen break.
const HYPHEN_PENALTY: f64 = 50.0;
/// Lines with an adjustment ratio outside `[-1, TOLERANCE]` are
/// infeasible in the relaxed pass (forced breaks are always accepted).
const TOLERANCE: f64 = 5.0;
/// Strict first-pass stretch limit (Apache FOP `maxAdjustment = 1`).
const STRICT_TOLERANCE: f64 = 1.0;
/// Stretch added to every line during the emergency pass.
const EMERGENCY_STRETCH: f64 = 20.0;
/// Extra demerits for a flagged (hyphen) break (FOP
/// `KnuthPenalty.FLAGGED_PENALTY = 50`).
const FLAGGED_PENALTY: f64 = 50.0;
/// FOP `LineLayoutManager.DEFAULT_SPACE_WIDTH` (millipoints): 3.336pt.
const FOP_DEFAULT_SPACE_WIDTH: f64 = 3.336;
/// FOP gives start/end/center lines a constant stretch of
/// `3 * DEFAULT_SPACE_WIDTH` at the breaking space (and for centered text
/// at the paragraph start/end fillers), which drives its optimal line
/// breaking towards balanced lines for short centered/ragged text.
const FOP_LINE_STRETCH: f64 = 3.0 * FOP_DEFAULT_SPACE_WIDTH;
/// Demerit added when two consecutive lines fall into incompatible fitness
/// classes (FOP `incompatibleFitnessDemerit = 50`).
const INCOMPATIBLE_FITNESS_DEMERIT: f64 = 50.0;
/// Last-resort demerits for a forced break landing on an overfull line.
const OVERFULL_FORCED_PENALTY: f64 = 1_000_000_000.0;

/// One item in the Knuth-Plass model.
#[derive(Debug, Clone, PartialEq)]
enum Item {
    /// Unbreakable content (a word, hyphen part, glyph cluster).
    Box {
        width: f64,
        run_index: usize,
        char_offset: usize,
        char_length: usize,
        /// CJK pair adjustment (compression or autospace) of the box's
        /// last character toward the following character, included in
        /// `width`; removed when a line ends at this box.
        trailing_adjustment: f64,
        /// Half-advance line-end punctuation compression applied when a
        /// line ends at this box.
        line_end_compression: f64,
    },
    /// Inter-word space with stretchability and shrinkability.
    Glue {
        width: f64,
        stretch: f64,
        shrink: f64,
        /// Stretch contributed only when a line ends at this glue (FOP's
        /// breaking-space glue for non-justified alignment).
        break_stretch: f64,
        /// False when kinsoku prohibits breaking at this glue (before a
        /// line-start-prohibited character or after a
        /// line-end-prohibited one).
        breakable: bool,
        /// Source run of the whitespace piece (`usize::MAX` for the
        /// synthetic parfillskip glue).
        run_index: usize,
        /// Character offset/length of the whitespace piece in its run, so a
        /// glue run with distinct spacing metrics keeps its own text.
        char_offset: usize,
        char_length: usize,
    },
    /// A potential break point; `width` is any hyphen width.
    Penalty {
        width: f64,
        penalty: f64,
        flagged: bool,
        /// True for a dictionary hyphenation break: the hyphen is not in
        /// the source text and is inserted at the end of the preceding
        /// line when the breaker takes this penalty.
        hyphen: bool,
    },
}

impl Item {
    fn width(&self) -> f64 {
        match self {
            Item::Box { width, .. } | Item::Glue { width, .. } | Item::Penalty { width, .. } => {
                *width
            }
        }
    }

    fn is_box(&self) -> bool {
        matches!(self, Item::Box { .. })
    }
}

/// Per-run formatting identity used to merge adjacent boxes into one
/// placed run (the Ruby breaker groups by style/baseline/scale/href).
#[derive(Debug, Clone, PartialEq)]
struct Signature {
    no_break: bool,
    is_leader: bool,
    font: Option<String>,
    font_fallbacks: Vec<String>,
    font_size: f64,
    font_size_scale: f64,
    character_spacing: f64,
    word_spacing: f64,
    fill_color: Option<String>,
    underline: bool,
    overline: bool,
    emphasis_dot: bool,
    wavy: bool,
    side_line: Option<String>,
    baseline_shift: Option<BaselineShift>,
    href: Option<String>,
    vertical_orientation: Option<Orientation>,
    tate_chu_yoko: bool,
    font_kerning: bool,
    hyphenate: bool,
    hyphenation_lang: Option<String>,
    hyphenator: Option<Arc<Hyphenator>>,
}

impl Signature {
    fn of(run: &ParagraphRun) -> Self {
        Self {
            no_break: run.no_break,
            is_leader: run.is_leader,
            font: run.font.clone(),
            font_fallbacks: run.font_fallbacks.clone(),
            font_size: run.font_size,
            font_size_scale: run.font_size_scale,
            character_spacing: run.character_spacing,
            word_spacing: run.word_spacing,
            fill_color: run.fill_color.clone(),
            underline: run.underline,
            overline: run.overline,
            emphasis_dot: run.emphasis_dot,
            wavy: run.wavy,
            side_line: run.side_line.clone(),
            baseline_shift: run.baseline_shift,
            href: run.href.clone(),
            vertical_orientation: run.vertical_orientation,
            tate_chu_yoko: run.tate_chu_yoko,
            font_kerning: run.font_kerning,
            hyphenate: run.hyphenate,
            hyphenation_lang: run.hyphenation_lang.clone(),
            hyphenator: run.hyphenator.clone(),
        }
    }

    fn into_run(self, text: String) -> ParagraphRun {
        ParagraphRun {
            text,
            no_break: self.no_break,
            is_leader: self.is_leader,
            font: self.font,
            font_fallbacks: self.font_fallbacks,
            font_size: self.font_size,
            font_size_scale: self.font_size_scale,
            character_spacing: self.character_spacing,
            word_spacing: self.word_spacing,
            fill_color: self.fill_color,
            underline: self.underline,
            overline: self.overline,
            emphasis_dot: self.emphasis_dot,
            wavy: self.wavy,
            side_line: self.side_line,
            baseline_shift: self.baseline_shift,
            href: self.href,
            direction: None,
            vertical_orientation: self.vertical_orientation,
            tate_chu_yoko: self.tate_chu_yoko,
            font_kerning: self.font_kerning,
            hyphenate: self.hyphenate,
            hyphenation_lang: self.hyphenation_lang,
            hyphenator: self.hyphenator,
        }
    }
}

/// A run of same-signature text being merged into a single `PlacedRun`.
struct RunGroup {
    signature: Signature,
    text: String,
    x_offset: f64,
    chunk_widths: Vec<f64>,
}

/// A node in the dynamic-programming graph: a feasible break position.
struct Node {
    position: isize,
    line: usize,
    total_demerits: f64,
    fitness: i32,
    previous: Option<usize>,
}

/// The node arena plus the winning final node index.
struct Solution {
    nodes: Vec<Node>,
    final_node: usize,
}

/// Lays out a paragraph with the Knuth-Plass optimal line breaker.
///
/// Returns the same `Vec<Line>` shape as [`super::greedy_layout`].
pub fn knuth_plass_layout(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
) -> Vec<Line> {
    knuth_plass_layout_with_direction(runs, measurer, width, align, None)
}

/// Like [`knuth_plass_layout`], with an optional explicit paragraph base
/// direction overriding UAX #9 first-strong-character detection.
pub fn knuth_plass_layout_with_direction(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
) -> Vec<Line> {
    knuth_plass_layout_with_measure(
        runs,
        measurer,
        width,
        align,
        direction,
        &HorizontalMeasure::default(),
    )
}

pub(crate) fn knuth_plass_layout_with_measure(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
    measure: &dyn InlineMeasure,
) -> Vec<Line> {
    knuth_plass_layout_with_measure_widths(runs, measurer, width, width, align, direction, measure)
}

/// Knuth-Plass layout where the first line has available width `first_width`
/// (XSL-FO `text-indent`) and subsequent lines use `width`.
pub(crate) fn knuth_plass_layout_with_measure_widths(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    first_width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
    measure: &dyn InlineMeasure,
) -> Vec<Line> {
    let items = build_items(runs, measurer, measure, align);
    let line_widths = [first_width, width];
    let breaker = Breaker::new(&items, &line_widths, runs, align);
    super::bidi::reorder_lines_with_measure(breaker.layout(), runs, measurer, direction, measure)
}

fn measure_text(
    measurer: &GlyphMeasurer,
    run: &ParagraphRun,
    text: &str,
    measure: &dyn InlineMeasure,
) -> f64 {
    measure.text_width(measurer, run, text)
}

/// Ruby's `\s` is ASCII whitespace only.
fn is_ruby_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\u{b}' | '\u{c}' | '\r')
}

/// Characters treated as breakable whitespace pieces by the breaker.
/// Thin space U+2009 is emitted by metanorma around em dashes and is a
/// break opportunity in FOP's line-break status (fixed-width space), so
/// the breaker treats it as a glue piece while preserving its measured
/// (fallback-font) advance.
fn is_breakable_space(character: char) -> bool {
    is_ruby_whitespace(character) || character == '\u{2009}'
}

struct WordPiece {
    text: String,
    whitespace: bool,
    offset: usize,
}

/// Splits text into alternating word and whitespace pieces (the Ruby
/// `text.split(/(\s+)/)` behaviour), tracking character offsets.
fn word_pieces(text: &str, base_offset: usize) -> Vec<WordPiece> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut current_whitespace = false;
    let mut current_start = base_offset;
    for (offset, character) in (base_offset..).zip(text.chars()) {
        let whitespace = is_breakable_space(character);
        if current.is_empty() {
            current_whitespace = whitespace;
            current_start = offset;
        } else if whitespace != current_whitespace {
            pieces.push(WordPiece {
                text: std::mem::take(&mut current),
                whitespace: current_whitespace,
                offset: current_start,
            });
            current_whitespace = whitespace;
            current_start = offset;
        }
        current.push(character);
    }
    if !current.is_empty() {
        pieces.push(WordPiece {
            text: current,
            whitespace: current_whitespace,
            offset: current_start,
        });
    }
    pieces
}

fn build_items(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
    align: Alignment,
) -> Vec<Item> {
    let mut items = Vec::new();
    for (run_index, run) in runs.iter().enumerate() {
        let next_run_char = next_char_in_runs(runs, run_index + 1, 0);
        build_items_for_run(
            run,
            run_index,
            measurer,
            next_run_char,
            measure,
            align,
            &mut items,
        );
    }
    // Parfillskip: zero-width glue with infinite stretch before the
    // FINISHED penalty, so short final lines are always feasible. FOP only
    // uses an infinite filler for justified text; non-justified text gets
    // a finite line width filler (see `Breaker::line_extra_stretch`).
    if align == Alignment::Justify {
        items.push(Item::Glue {
            width: 0.0,
            stretch: f64::INFINITY,
            shrink: 0.0,
            break_stretch: 0.0,
            breakable: true,
            run_index: usize::MAX,
            char_offset: 0,
            char_length: 0,
        });
    }
    items.push(Item::Penalty {
        width: 0.0,
        penalty: f64::NEG_INFINITY,
        flagged: false,
        hyphen: false,
    });
    items
}

fn build_items_for_run(
    run: &ParagraphRun,
    run_index: usize,
    fallback: &GlyphMeasurer,
    next_run_char: Option<char>,
    measure: &dyn InlineMeasure,
    align: Alignment,
    items: &mut Vec<Item>,
) {
    if run.text.is_empty() {
        return;
    }
    let run_measurer = measurer_for(run, fallback);
    if run
        .text
        .chars()
        .any(|character| character == '\n' || character == '\u{2028}')
    {
        build_newline_items(
            run,
            run_index,
            &run_measurer,
            &run.text,
            next_run_char,
            measure,
            align,
            items,
        );
    } else {
        build_word_items(
            run,
            run_index,
            &run_measurer,
            &run.text,
            0,
            next_run_char,
            measure,
            align,
            items,
        );
    }
}

/// A run with embedded newlines wraps within each segment and places
/// a forced break between segments.
#[allow(clippy::too_many_arguments)]
fn build_newline_items(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    next_run_char: Option<char>,
    measure: &dyn InlineMeasure,
    align: Alignment,
    items: &mut Vec<Item>,
) {
    let segments: Vec<&str> = text.split(['\n', '\u{2028}']).collect();
    let mut base = 0usize;
    for (index, segment) in segments.iter().enumerate() {
        let is_last = index + 1 == segments.len();
        if !segment.is_empty() {
            build_word_items(
                run,
                run_index,
                run_measurer,
                segment,
                base,
                if is_last { next_run_char } else { None },
                measure,
                align,
                items,
            );
        }
        base += segment.chars().count() + 1;
        if !is_last {
            items.push(Item::Penalty {
                width: 0.0,
                penalty: f64::NEG_INFINITY,
                flagged: false,
                hyphen: false,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_word_items(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    base_offset: usize,
    next_after_text: Option<char>,
    measure: &dyn InlineMeasure,
    align: Alignment,
    items: &mut Vec<Item>,
) {
    let space_width = measure_text(run_measurer, run, " ", measure);
    // FOP's TextLayoutManager.getElementsForBreakingSpace: justified text
    // uses stretchable/shrinkable glue (half the space width to stretch, a
    // third to shrink); start/end/center text uses rigid inter-word spaces
    // (the `+3D - 3D`/`-6D + 3D` auxiliary glue pair nets to zero stretch)
    // with a constant `3 * DEFAULT_SPACE_WIDTH` stretch at the breaking
    // space only.
    let justified = align == Alignment::Justify;
    let stretch = if justified { space_width * 0.5 } else { 0.0 };
    let shrink = if justified { space_width * 0.33 } else { 0.0 };
    let break_stretch = if justified { 0.0 } else { FOP_LINE_STRETCH };
    let text_chars: Vec<char> = text.chars().collect();
    let pieces = word_pieces(text, base_offset);
    for (piece_index, piece) in pieces.iter().enumerate() {
        if piece.whitespace {
            let width = measure_text(run_measurer, run, &piece.text, measure);
            let breakable = !run.no_break && is_kinsoku_breakable(&pieces, piece_index);
            items.push(Item::Glue {
                width,
                stretch,
                shrink,
                break_stretch,
                breakable,
                run_index,
                char_offset: piece.offset,
                char_length: piece.text.chars().count(),
            });
        } else if piece.text.contains('-') && !run.no_break {
            let local_end = piece
                .offset
                .saturating_sub(base_offset)
                .saturating_add(piece.text.chars().count());
            let next_after = text_chars.get(local_end).copied().or(next_after_text);
            build_hyphenated_word(
                run,
                run_index,
                run_measurer,
                &piece.text,
                piece.offset,
                next_after,
                measure,
                items,
            );
        } else if !piece.text.is_empty() {
            let piece_length = piece.text.chars().count();
            let local_end = piece
                .offset
                .saturating_sub(base_offset)
                .saturating_add(piece_length);
            let next_after = text_chars.get(local_end).copied().or(next_after_text);
            push_word_boxes(
                run,
                run_index,
                run_measurer,
                &piece.text,
                piece.offset,
                next_after,
                measure,
                items,
            );
        }
    }
}

/// Whether breaking at whitespace piece `piece_index` is allowed under
/// kinsoku: false when the preceding word ends with a line-end-prohibited
/// character or the following word starts with a line-start-prohibited
/// character.
fn is_kinsoku_breakable(pieces: &[WordPiece], piece_index: usize) -> bool {
    let after_line_end_prohibited = piece_index
        .checked_sub(1)
        .and_then(|index| pieces.get(index))
        .filter(|previous| !previous.whitespace)
        .and_then(|previous| previous.text.chars().last())
        .is_some_and(super::kinsoku::line_end_prohibited);
    let before_line_start_prohibited = pieces
        .get(piece_index + 1)
        .filter(|next| !next.whitespace)
        .and_then(|next| next.text.chars().next())
        .is_some_and(super::kinsoku::line_start_prohibited);
    !after_line_end_prohibited && !before_line_start_prohibited
}

/// Splits a word piece at UAX #14 break opportunities (between CJK
/// ideographs, after certain punctuation) and dictionary hyphenation
/// break points into boxes separated by penalties, so the optimal
/// breaker can break there while kinsoku prohibitions stay intact.
/// Hyphenation breaks carry the hyphen advance and insert a trailing
/// hyphen at the end of the preceding line.
#[allow(clippy::too_many_arguments)]
fn push_word_boxes(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    offset: usize,
    next_after_piece: Option<char>,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let chars: Vec<char> = text.chars().collect();
    let hyphenator = super::run_hyphenator(run);
    let hyphen_width = if hyphenator.is_some() {
        measure.measured_text_width(run_measurer, run, "-", None)
    } else {
        0.0
    };
    let mut cuts: Vec<(usize, bool)> = if run.no_break {
        Vec::new()
    } else {
        super::uax14_break_cuts(text)
            .into_iter()
            .map(|cut| (cut, false))
            .collect()
    };
    if !run.no_break {
        if let Some(hyphenator) = &hyphenator {
            for cut in super::hyphenation_cuts(text, hyphenator) {
                if let Some(existing) = cuts.iter_mut().find(|(existing, _)| *existing == cut) {
                    existing.1 = true;
                } else {
                    cuts.push((cut, true));
                }
            }
        }
    }
    cuts.sort_by_key(|(cut, _)| *cut);
    cuts.push((chars.len(), false));
    let mut start = 0usize;
    for (cut, hyphen_break) in cuts {
        if cut <= start || cut > chars.len() {
            continue;
        }
        let segment: String = chars[start..cut].iter().collect();
        let next_after = chars.get(cut).copied().or(next_after_piece);
        let (width, trailing_adjustment, line_end_compression) =
            box_metrics(measure, run_measurer, run, &segment, next_after);
        items.push(Item::Box {
            width,
            run_index,
            char_offset: offset + start,
            char_length: cut - start,
            trailing_adjustment,
            line_end_compression,
        });
        if cut < chars.len() {
            if hyphen_break {
                items.push(Item::Penalty {
                    width: hyphen_width,
                    penalty: HYPHEN_PENALTY,
                    flagged: true,
                    hyphen: true,
                });
            } else {
                items.push(Item::Penalty {
                    width: 0.0,
                    penalty: 0.0,
                    flagged: false,
                    hyphen: false,
                });
            }
        }
        start = cut;
    }
}

/// Measures a box segment: base width plus CJK typographic adjustments
/// internal to the segment and toward `next_after`, returning the total,
/// the trailing pair adjustment of the last character and the line-end
/// punctuation compression of the segment.
fn box_metrics(
    measure: &dyn InlineMeasure,
    measurer: &GlyphMeasurer,
    run: &ParagraphRun,
    segment: &str,
    next_after: Option<char>,
) -> (f64, f64, f64) {
    let base = measure_text(measurer, run, segment, measure);
    let adjustment = measure.text_adjustments(measurer, run, segment, next_after);
    let trailing_adjustment = segment
        .chars()
        .last()
        .map(|last| {
            let mut buffer = [0u8; 4];
            let text = last.encode_utf8(&mut buffer);
            measure.text_adjustments(measurer, run, text, next_after)
        })
        .unwrap_or(0.0);
    let line_end_compression = segment
        .chars()
        .last()
        .map(|character| {
            if cjk::is_line_end_compressible(character) {
                0.5 * measure.char_base_advance(measurer, run, character)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    (base + adjustment, trailing_adjustment, line_end_compression)
}

/// Splits a hyphenated word into boxes with a flagged penalty after
/// each hyphen (the hyphen stays on the preceding line).
#[allow(clippy::too_many_arguments)]
fn build_hyphenated_word(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    word: &str,
    offset: usize,
    next_after_word: Option<char>,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let chars: Vec<char> = word.chars().collect();
    let mut part_offset = offset;
    let mut chunk = String::new();
    let mut chunk_start = offset;
    for (index, &character) in chars.iter().enumerate() {
        let next_char = chars.get(index + 1).copied().or(next_after_word);
        if character == '-' {
            if !chunk.is_empty() {
                let char_length = chunk.chars().count();
                let (width, trailing_adjustment, line_end_compression) =
                    box_metrics(measure, run_measurer, run, &chunk, Some('-'));
                items.push(Item::Box {
                    width,
                    run_index,
                    char_offset: chunk_start,
                    char_length,
                    trailing_adjustment,
                    line_end_compression,
                });
                part_offset += char_length;
                chunk.clear();
            }
            let (width, trailing_adjustment, line_end_compression) =
                box_metrics(measure, run_measurer, run, "-", next_char);
            items.push(Item::Box {
                width,
                run_index,
                char_offset: part_offset,
                char_length: 1,
                trailing_adjustment,
                line_end_compression,
            });
            items.push(Item::Penalty {
                width: 0.0,
                penalty: HYPHEN_PENALTY,
                flagged: true,
                hyphen: false,
            });
            part_offset += 1;
            chunk_start = part_offset;
        } else {
            if chunk.is_empty() {
                chunk_start = part_offset;
            }
            chunk.push(character);
        }
    }
    if !chunk.is_empty() {
        let char_length = chunk.chars().count();
        let (width, trailing_adjustment, line_end_compression) =
            box_metrics(measure, run_measurer, run, &chunk, next_after_word);
        items.push(Item::Box {
            width,
            run_index,
            char_offset: chunk_start,
            char_length,
            trailing_adjustment,
            line_end_compression,
        });
    }
}

fn fitness_class(ratio: f64) -> i32 {
    if ratio < -0.5 {
        0
    } else if ratio <= 0.5 {
        1
    } else if ratio <= 1.0 {
        2
    } else {
        3
    }
}

struct Breaker<'a> {
    items: &'a [Item],
    line_widths: &'a [f64],
    runs: &'a [ParagraphRun],
    align: Alignment,
    prefix_width: Vec<f64>,
    prefix_stretch: Vec<f64>,
    prefix_shrink: Vec<f64>,
}

impl<'a> Breaker<'a> {
    fn new(
        items: &'a [Item],
        line_widths: &'a [f64],
        runs: &'a [ParagraphRun],
        align: Alignment,
    ) -> Self {
        let mut prefix_width = Vec::with_capacity(items.len() + 1);
        let mut prefix_stretch = Vec::with_capacity(items.len() + 1);
        let mut prefix_shrink = Vec::with_capacity(items.len() + 1);
        prefix_width.push(0.0);
        prefix_stretch.push(0.0);
        prefix_shrink.push(0.0);
        for item in items {
            let (stretch, shrink) = match item {
                Item::Glue {
                    stretch, shrink, ..
                } => (*stretch, *shrink),
                _ => (0.0, 0.0),
            };
            // Penalty width is counted only when a line breaks here, so
            // it stays out of the running prefix sums.
            let width = prefix_width.last().copied().unwrap_or(0.0)
                + match item {
                    Item::Penalty { .. } => 0.0,
                    _ => item.width(),
                };
            prefix_width.push(width);
            prefix_stretch.push(prefix_stretch.last().copied().unwrap_or(0.0) + stretch);
            prefix_shrink.push(prefix_shrink.last().copied().unwrap_or(0.0) + shrink);
        }
        Self {
            items,
            line_widths,
            runs,
            align,
            prefix_width,
            prefix_stretch,
            prefix_shrink,
        }
    }

    fn layout(&self) -> Vec<Line> {
        let strict = self.solve(0.0, STRICT_TOLERANCE);
        let solution = if self.feasible(strict.as_ref(), STRICT_TOLERANCE) {
            strict
        } else {
            let relaxed = self.solve(0.0, TOLERANCE);
            if self.feasible(relaxed.as_ref(), TOLERANCE) {
                relaxed
            } else {
                // FOP's third pass raises the threshold to 20 (without
                // adding emergency stretch) before giving up; keep the
                // em-stretch fallback for lines that cannot meet even that.
                let forced = self.solve(0.0, 20.0);
                if self.feasible(forced.as_ref(), 20.0) {
                    forced
                } else {
                    self.solve(EMERGENCY_STRETCH, f64::INFINITY)
                }
            }
        };
        let Some(solution) = solution else {
            return Vec::new();
        };
        self.build_lines(&solution)
    }

    /// Active-node dynamic programming over feasible break positions.
    fn solve(&self, emergency_stretch: f64, stretch_limit: f64) -> Option<Solution> {
        let mut nodes = vec![Node {
            position: -1,
            line: 0,
            total_demerits: 0.0,
            fitness: 1,
            previous: None,
        }];
        let mut active: Vec<usize> = vec![0];
        for index in 0..self.items.len() {
            if !self.feasible_break(index) {
                continue;
            }
            let mut best: Option<Node> = None;
            for &active_index in &active {
                let node = &nodes[active_index];
                if let Some(candidate) =
                    self.try_break(node, active_index, index, emergency_stretch, stretch_limit)
                {
                    let replace = match &best {
                        None => true,
                        Some(current) => candidate.total_demerits < current.total_demerits,
                    };
                    if replace {
                        best = Some(candidate);
                    }
                }
            }
            let is_forced = matches!(
                self.items[index],
                Item::Penalty { penalty, .. } if penalty == f64::NEG_INFINITY
            );
            if is_forced {
                // FOP's BreakingAlgorithm deactivates every active node at
                // a forced break whether or not that break is within the
                // current threshold; if no node can end the line here the
                // pass fails and the next threshold / forcing pass retries.
                active.clear();
            }
            if let Some(candidate) = best {
                let node_index = nodes.len();
                nodes.push(candidate);
                active.push(node_index);
            }
        }
        let final_position = self.items.len() as isize - 1;
        let mut final_node: Option<usize> = None;
        for &index in &active {
            if nodes[index].position != final_position {
                continue;
            }
            match final_node {
                None => final_node = Some(index),
                Some(current) if nodes[index].total_demerits < nodes[current].total_demerits => {
                    final_node = Some(index);
                }
                _ => {}
            }
        }
        final_node.map(|final_node| Solution { nodes, final_node })
    }

    /// True when the solution contains no line whose adjustment ratio
    /// escaped `TOLERANCE` via a forced break.
    fn feasible(&self, solution: Option<&Solution>, limit: f64) -> bool {
        let Some(solution) = solution else {
            return false;
        };
        let mut previous_item = 0usize;
        for (line_index, break_pos) in self.reconstruct_breaks(solution).into_iter().enumerate() {
            let natural = self.compute_line_width(previous_item, break_pos);
            let ratio = self.adjustment_ratio(
                natural,
                self.line_width_for(line_index),
                previous_item,
                break_pos,
                line_index,
                0.0,
            );
            if ratio < -1.0 || ratio > limit {
                return false;
            }
            previous_item = break_pos + 1;
        }
        true
    }

    fn build_lines(&self, solution: &Solution) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut previous_item = 0usize;
        for (line_index, break_pos) in self.reconstruct_breaks(solution).into_iter().enumerate() {
            let width = self.line_width_for(line_index);
            let placed = self.build_placed_runs(previous_item, break_pos);
            let ends_paragraph = matches!(
                self.items[break_pos],
                Item::Penalty { penalty, .. } if penalty == f64::NEG_INFINITY
            );
            lines.push(Line {
                placed_runs: placed,
                width: self.compute_line_width(previous_item, break_pos),
                max_width: width,
                align: self.align,
                ends_paragraph,
            });
            previous_item = break_pos + 1;
        }
        lines
    }

    fn feasible_break(&self, index: usize) -> bool {
        match &self.items[index] {
            Item::Penalty { penalty, .. } => *penalty != f64::INFINITY,
            Item::Glue { breakable, .. } => {
                *breakable && index > 0 && self.items[index - 1].is_box()
            }
            Item::Box { .. } => false,
        }
    }

    fn try_break(
        &self,
        node: &Node,
        node_index: usize,
        break_pos: usize,
        emergency_stretch: f64,
        stretch_limit: f64,
    ) -> Option<Node> {
        let item = &self.items[break_pos];
        let width = self.line_width_for(node.line);
        let line_start = (node.position + 1) as usize;
        let line_width = self.compute_line_width(line_start, break_pos);
        let is_forced = matches!(
            item,
            Item::Penalty { penalty, .. } if *penalty == f64::NEG_INFINITY
        );
        let mut ratio = self.adjustment_ratio(
            line_width,
            width,
            line_start,
            break_pos,
            node.line,
            emergency_stretch,
        );
        let force_mode = stretch_limit.is_infinite();
        // FOP activates a forced break only when its adjustment ratio is
        // within the current threshold; only the last (forcing) pass
        // accepts out-of-threshold breaks.
        let exceeds = ratio < -1.0 || ratio > stretch_limit;
        if exceeds && !(force_mode && is_forced) {
            return None;
        }
        // A forced break on an overfull line keeps its overfull penalty even
        // when the adjustment ratio is negative infinity (no shrinkable
        // glue, e.g. an unbroken CJK run); otherwise it would be mistaken
        // for a perfectly fitting line.
        let overfull = force_mode && is_forced && ratio < -1.0;
        if ratio.is_infinite() {
            ratio = 0.0;
        }
        let fitness = fitness_class(ratio);
        let mut demerits = self.demerits_for(ratio, break_pos);
        if (fitness - node.fitness).abs() > 1 {
            demerits += INCOMPATIBLE_FITNESS_DEMERIT;
        }
        if overfull {
            demerits += OVERFULL_FORCED_PENALTY;
        }
        let total = node.total_demerits + demerits;
        Some(Node {
            position: break_pos as isize,
            line: node.line + 1,
            total_demerits: total,
            fitness,
            previous: Some(node_index),
        })
    }

    /// Total stretch available to a line, following FOP's
    /// `TextLayoutManager`/`LineLayoutManager` glue model: justified text
    /// uses the space glue stretch; start/end/center text has rigid
    /// inter-word spaces, a constant stretch at a breaking space, and the
    /// paragraph filler glues (a constant for centered text, the full line
    /// width for the last line of start/end text).
    fn line_glue_stretch(&self, line_start: usize, line_end: usize, line_index: usize) -> f64 {
        let base = self.line_stretch(line_start, line_end);
        if self.align == Alignment::Justify {
            return base;
        }
        // An explicit line break (a forced penalty inside the paragraph,
        // which FOP turns into a separate Knuth sequence) ends the current
        // paragraph segment and receives the same end-of-paragraph line
        // filler as the final penalty.
        let finished = matches!(
            self.items.get(line_end),
            Some(Item::Penalty { penalty, .. }) if *penalty == f64::NEG_INFINITY
        );
        match self.align {
            Alignment::Center => {
                // FOP gives every line of a centered paragraph a constant
                // stretch: the paragraph start glue (+3D), the paragraph
                // end glue (+3D) and each breaking space (+3D break glue
                // with the -6D/+3D auxiliary pair netting to +3D at the
                // start of the following line) together leave each line
                // with `6 * DEFAULT_SPACE_WIDTH` stretch.
                base + 2.0 * FOP_LINE_STRETCH
            }
            Alignment::Left | Alignment::Right | Alignment::Start | Alignment::End => {
                if finished {
                    self.line_width_for(line_index).max(base)
                } else if let Some(Item::Glue { break_stretch, .. }) = self.items.get(line_end) {
                    base + break_stretch
                } else {
                    base
                }
            }
            Alignment::Justify => base,
            _ => base,
        }
    }

    /// Adjustment ratio: how stretched (positive) or shrunk (negative)
    /// a line is. 0 is a perfect fit.
    fn adjustment_ratio(
        &self,
        natural_width: f64,
        target_width: f64,
        line_start: usize,
        line_end: usize,
        line_index: usize,
        emergency_stretch: f64,
    ) -> f64 {
        let glue_stretch =
            self.line_glue_stretch(line_start, line_end, line_index) + emergency_stretch;
        let glue_shrink = self.line_shrink(line_start, line_end);
        if natural_width < target_width {
            if glue_stretch > 0.0 {
                (target_width - natural_width) / glue_stretch
            } else {
                f64::INFINITY
            }
        } else if natural_width > target_width {
            if glue_shrink > 0.0 {
                (target_width - natural_width) / glue_shrink
            } else {
                f64::NEG_INFINITY
            }
        } else {
            0.0
        }
    }

    fn demerits_for(&self, ratio: f64, break_pos: usize) -> f64 {
        // FOP `BreakingAlgorithm.computeDemerits`: f = 1 + 100*|r|^3.
        let f_base = 1.0 + 100.0 * ratio.abs().powi(3);
        let (penalty, flagged) = match &self.items[break_pos] {
            Item::Penalty {
                penalty, flagged, ..
            } => (*penalty, *flagged),
            _ => (0.0, false),
        };
        let mut demerits = if penalty == f64::NEG_INFINITY {
            f_base * f_base
        } else if penalty >= 0.0 {
            let f = f_base + penalty;
            f * f
        } else {
            f_base * f_base - penalty * penalty
        };
        if flagged {
            // Consecutive flagged breaks get the repeated-flag demerit.
            if matches!(
                self.items.get(break_pos.wrapping_sub(1)),
                Some(Item::Penalty { flagged: true, .. })
            ) {
                demerits += FLAGGED_PENALTY;
            }
        }
        demerits
    }

    /// Sum of widths from `start` to `stop` (exclusive), discarding
    /// trailing glue at the break point and applying the CJK line-end
    /// rules: the last box's trailing pair adjustment toward the next
    /// character is removed, and a line-ending punctuation mark's
    /// advance is compressed by half.
    fn compute_line_width(&self, start: usize, stop: usize) -> f64 {
        if start >= stop {
            return 0.0;
        }
        let penalty_width = match self.items.get(stop) {
            Some(Item::Penalty { width, .. }) => *width,
            _ => 0.0,
        };
        match self.last_box_index_in(start, stop) {
            Some(last_box) if last_box >= start => {
                let raw = self.prefix_width[last_box + 1] - self.prefix_width[start];
                let box_width = match &self.items[last_box] {
                    Item::Box {
                        trailing_adjustment,
                        line_end_compression,
                        ..
                    } => raw - trailing_adjustment - line_end_compression,
                    _ => raw,
                };
                box_width + penalty_width
            }
            _ => 0.0,
        }
    }

    fn last_box_index_in(&self, start: usize, stop: usize) -> Option<usize> {
        (start..stop)
            .rev()
            .find(|&index| self.items[index].is_box())
    }

    fn line_stretch(&self, line_start: usize, line_end: usize) -> f64 {
        self.prefix_stretch[line_end] - self.prefix_stretch[line_start]
    }

    fn line_shrink(&self, line_start: usize, line_end: usize) -> f64 {
        self.prefix_shrink[line_end] - self.prefix_shrink[line_start]
    }

    fn line_width_for(&self, line_index: usize) -> f64 {
        if self.line_widths.is_empty() {
            return 0.0;
        }
        self.line_widths[line_index.min(self.line_widths.len() - 1)]
    }

    fn item_offset(&self, start_item: usize, item_index: usize) -> f64 {
        self.prefix_width[item_index] - self.prefix_width[start_item]
    }

    fn reconstruct_breaks(&self, solution: &Solution) -> Vec<usize> {
        let mut breaks = Vec::new();
        let mut node = Some(solution.final_node);
        while let Some(index) = node {
            let current = &solution.nodes[index];
            if let Some(previous) = current.previous {
                breaks.push(current.position as usize);
                node = Some(previous);
            } else {
                node = None;
            }
        }
        breaks.reverse();
        breaks
    }

    /// Merges contiguous Box + Glue items into `PlacedRun`s, starting a
    /// new group whenever the formatting signature changes.
    fn build_placed_runs(&self, start_item: usize, stop_item: usize) -> Vec<PlacedRun> {
        let last_box = self.last_box_index_in(start_item, stop_item);
        let (hyphen_end, hyphen_width) = match self.items.get(stop_item) {
            Some(Item::Penalty {
                width,
                hyphen: true,
                ..
            }) => (true, *width),
            _ => (false, 0.0),
        };
        let mut placed = Vec::new();
        let mut group: Option<RunGroup> = None;
        let mut open_width = 0.0;
        let mut close_pending = false;

        for index in start_item..stop_item {
            let item = &self.items[index];
            if let Item::Glue { stretch, .. } = item {
                if stretch.is_infinite() {
                    continue;
                }
            }
            match item {
                Item::Box {
                    width,
                    run_index,
                    char_offset,
                    char_length,
                    ..
                } => {
                    let Some(run) = self.runs.get(*run_index) else {
                        continue;
                    };
                    let Some(slice) = char_slice(&run.text, *char_offset, *char_length) else {
                        continue;
                    };
                    if slice.is_empty() {
                        continue;
                    }
                    let signature = Signature::of(run);
                    let start_new_group = group.as_ref().is_none_or(|g| g.signature != signature);
                    if start_new_group {
                        if let Some(existing) = group.take() {
                            flush_placed_group(&mut placed, existing);
                        }
                        group = Some(RunGroup {
                            signature,
                            text: String::new(),
                            x_offset: self.item_offset(start_item, index),
                            chunk_widths: Vec::new(),
                        });
                        open_width = 0.0;
                        close_pending = false;
                    }
                    let Some(current) = group.as_mut() else {
                        continue;
                    };
                    if close_pending {
                        current.chunk_widths.push(open_width);
                        open_width = 0.0;
                        close_pending = false;
                    }
                    current.text.push_str(&slice);
                    open_width += *width;
                }
                Item::Glue {
                    width,
                    run_index,
                    char_offset,
                    char_length,
                    ..
                } => {
                    if last_box.is_some_and(|last| index < last) {
                        let glue_run = self
                            .runs
                            .get(*run_index)
                            .filter(|_| *run_index != usize::MAX);
                        let glue_signature = glue_run.map(Signature::of);
                        if group.is_none() {
                            // First item of the line is a preserved leading
                            // space (FOP keeps inline leading spaces such as
                            // the space before a list-item label); open a
                            // run group for it so it is rendered.
                            if let (Some(run), Some(signature)) = (glue_run, glue_signature) {
                                let text = char_slice(&run.text, *char_offset, *char_length)
                                    .unwrap_or_default();
                                if !text.is_empty() {
                                    group = Some(RunGroup {
                                        signature,
                                        text,
                                        x_offset: self.item_offset(start_item, index),
                                        chunk_widths: Vec::new(),
                                    });
                                    open_width = *width;
                                    close_pending = true;
                                }
                            }
                            continue;
                        }
                        let distinct = group.as_ref().is_some_and(|current| {
                            glue_signature
                                .as_ref()
                                .is_some_and(|signature| &current.signature != signature)
                        });
                        if distinct {
                            if let Some(existing) = group.take() {
                                flush_placed_group(&mut placed, existing);
                            }
                            if let (Some(run), Some(signature)) = (glue_run, glue_signature) {
                                let text = char_slice(&run.text, *char_offset, *char_length)
                                    .unwrap_or_default();
                                group = Some(RunGroup {
                                    signature,
                                    text,
                                    x_offset: self.item_offset(start_item, index),
                                    chunk_widths: Vec::new(),
                                });
                                open_width = *width;
                                close_pending = true;
                            }
                            continue;
                        }
                        if let Some(current) = group.as_mut() {
                            // Preserve the source whitespace piece text
                            // (thin space U+2009, multiple spaces) rather
                            // than substituting an ASCII space: rendering
                            // re-measures this text through the font
                            // fallback chain, so substituting `' '` would
                            // disagree with the glue width measured here.
                            let glue_text = glue_run
                                .and_then(|run| char_slice(&run.text, *char_offset, *char_length))
                                .filter(|text| !text.is_empty())
                                .unwrap_or_else(|| " ".to_string());
                            current.text.push_str(&glue_text);
                            open_width += *width;
                            close_pending = true;
                        }
                    }
                }
                Item::Penalty { .. } => {}
            }
        }
        if let Some(mut current) = group {
            if hyphen_end {
                current.text.push('-');
                open_width += hyphen_width;
            }
            if close_pending || open_width > 0.0 {
                current.chunk_widths.push(open_width);
            }
            flush_placed_group(&mut placed, current);
        }
        placed
    }
}

fn char_slice(text: &str, offset: usize, length: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if offset > chars.len() {
        return None;
    }
    let end = offset.saturating_add(length).min(chars.len());
    Some(chars[offset..end].iter().collect())
}

fn flush_placed_group(placed: &mut Vec<PlacedRun>, group: RunGroup) {
    if group.text.is_empty() {
        return;
    }
    placed.push(PlacedRun {
        run: group.signature.into_run(group.text),
        x_offset: group.x_offset,
        chunk_widths: group.chunk_widths,
    });
}
