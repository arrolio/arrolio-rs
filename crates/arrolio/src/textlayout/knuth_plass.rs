//! Optimal paragraph line breaking via the Knuth-Plass dynamic
//! program, mirroring Ruby `Arrolio::TextLayout::KnuthPlass`
//! (`ItemBuilder`, `Item`, `Breaker`).
//!
//! Items are boxes (words), glue (inter-word space with stretch and
//! shrink) and penalties (potential breaks, including forced breaks).
//! The breaker minimizes total demerits over an active-node dynamic
//! program and returns the same `Line` shape as `greedy_layout`.

use super::{
    measurer_for, BaselineShift, HorizontalMeasure, InlineMeasure, Line, ParagraphRun, PlacedRun,
    RunDirection,
};
use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;
use crate::psm::Orientation;

/// Penalty attached to a hyphen break.
const HYPHEN_PENALTY: f64 = 50.0;
/// Lines with an adjustment ratio outside `[-1, TOLERANCE]` are
/// infeasible (forced breaks are always accepted).
const TOLERANCE: f64 = 2.5;
/// Stretch added to every line during the emergency pass.
const EMERGENCY_STRETCH: f64 = 20.0;
/// Extra demerits for a flagged (hyphen) break.
const FLAGGED_PENALTY: f64 = 3000.0;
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
    },
    /// Inter-word space with stretchability and shrinkability.
    Glue {
        width: f64,
        stretch: f64,
        shrink: f64,
    },
    /// A potential break point; `width` is any hyphen width.
    Penalty {
        width: f64,
        penalty: f64,
        flagged: bool,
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
    font: Option<String>,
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
}

impl Signature {
    fn of(run: &ParagraphRun) -> Self {
        Self {
            font: run.font.clone(),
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
        }
    }

    fn into_run(self, text: String) -> ParagraphRun {
        ParagraphRun {
            text,
            font: self.font,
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
    knuth_plass_layout_with_measure(runs, measurer, width, align, direction, &HorizontalMeasure)
}

pub(crate) fn knuth_plass_layout_with_measure(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
    measure: &dyn InlineMeasure,
) -> Vec<Line> {
    let items = build_items(runs, measurer, measure);
    let line_widths = [width];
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
        let whitespace = is_ruby_whitespace(character);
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
) -> Vec<Item> {
    let mut items = Vec::new();
    for (run_index, run) in runs.iter().enumerate() {
        build_items_for_run(run, run_index, measurer, measure, &mut items);
    }
    // Parfillskip: zero-width glue with infinite stretch before the
    // FINISHED penalty, so short final lines are always feasible.
    items.push(Item::Glue {
        width: 0.0,
        stretch: f64::INFINITY,
        shrink: 0.0,
    });
    items.push(Item::Penalty {
        width: 0.0,
        penalty: f64::NEG_INFINITY,
        flagged: false,
    });
    items
}

fn build_items_for_run(
    run: &ParagraphRun,
    run_index: usize,
    fallback: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    if run.text.is_empty() {
        return;
    }
    let run_measurer = measurer_for(run, fallback);
    if run.text.contains('\n') {
        build_newline_items(run, run_index, &run_measurer, &run.text, measure, items);
    } else {
        build_word_items(run, run_index, &run_measurer, &run.text, 0, measure, items);
    }
}

/// A run with embedded newlines wraps within each segment and places
/// a forced break between segments.
fn build_newline_items(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let segments: Vec<&str> = text.split('\n').collect();
    let mut base = 0usize;
    for (index, segment) in segments.iter().enumerate() {
        if !segment.is_empty() {
            build_word_items(run, run_index, run_measurer, segment, base, measure, items);
        }
        base += segment.chars().count() + 1;
        if index + 1 < segments.len() {
            items.push(Item::Penalty {
                width: 0.0,
                penalty: f64::NEG_INFINITY,
                flagged: false,
            });
        }
    }
}

fn build_word_items(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    base_offset: usize,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let space_width = measure_text(run_measurer, run, " ", measure);
    let stretch = space_width * 0.5;
    let shrink = space_width * 0.33;
    for piece in word_pieces(text, base_offset) {
        if piece.whitespace {
            let width = measure_text(run_measurer, run, &piece.text, measure);
            items.push(Item::Glue {
                width,
                stretch,
                shrink,
            });
        } else if piece.text.contains('-') {
            build_hyphenated_word(
                run,
                run_index,
                run_measurer,
                &piece.text,
                piece.offset,
                measure,
                items,
            );
        } else if !piece.text.is_empty() {
            push_word_boxes(
                run,
                run_index,
                run_measurer,
                &piece.text,
                piece.offset,
                measure,
                items,
            );
        }
    }
}

/// Splits a word piece at UAX #14 break opportunities (between CJK
/// ideographs, after certain punctuation) into boxes separated by
/// zero-width penalties, so the optimal breaker can break there while
/// kinsoku prohibitions encoded by UAX #14 stay intact.
fn push_word_boxes(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    text: &str,
    offset: usize,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0usize;
    let mut cuts = super::uax14_break_cuts(text);
    cuts.push(chars.len());
    for cut in cuts {
        if cut <= start || cut > chars.len() {
            continue;
        }
        let segment: String = chars[start..cut].iter().collect();
        let width = measure_text(run_measurer, run, &segment, measure);
        items.push(Item::Box {
            width,
            run_index,
            char_offset: offset + start,
            char_length: cut - start,
        });
        if cut < chars.len() {
            items.push(Item::Penalty {
                width: 0.0,
                penalty: 0.0,
                flagged: false,
            });
        }
        start = cut;
    }
}

/// Splits a hyphenated word into boxes with a flagged penalty after
/// each hyphen (the hyphen stays on the preceding line).
fn build_hyphenated_word(
    run: &ParagraphRun,
    run_index: usize,
    run_measurer: &GlyphMeasurer,
    word: &str,
    offset: usize,
    measure: &dyn InlineMeasure,
    items: &mut Vec<Item>,
) {
    let mut part_offset = offset;
    let mut chunk = String::new();
    let mut chunk_start = offset;
    for character in word.chars() {
        if character == '-' {
            if !chunk.is_empty() {
                let char_length = chunk.chars().count();
                let width = measure_text(run_measurer, run, &chunk, measure);
                items.push(Item::Box {
                    width,
                    run_index,
                    char_offset: chunk_start,
                    char_length,
                });
                part_offset += char_length;
                chunk.clear();
            }
            let hyphen_width = measure_text(run_measurer, run, "-", measure);
            items.push(Item::Box {
                width: hyphen_width,
                run_index,
                char_offset: part_offset,
                char_length: 1,
            });
            items.push(Item::Penalty {
                width: 0.0,
                penalty: HYPHEN_PENALTY,
                flagged: true,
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
        let width = measure_text(run_measurer, run, &chunk, measure);
        items.push(Item::Box {
            width,
            run_index,
            char_offset: chunk_start,
            char_length,
        });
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
            let width = prefix_width.last().copied().unwrap_or(0.0) + item.width();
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
        let first = self.solve(0.0, TOLERANCE);
        let solution = if self.feasible(first.as_ref()) {
            first
        } else {
            self.solve(EMERGENCY_STRETCH, f64::INFINITY)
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
            let Some(candidate) = best else {
                continue;
            };
            let is_forced = matches!(
                self.items[index],
                Item::Penalty { penalty, .. } if penalty == f64::NEG_INFINITY
            );
            let node_index = nodes.len();
            nodes.push(candidate);
            if is_forced {
                // A forced break must be taken: no earlier active node
                // may span across it.
                active.clear();
                active.push(node_index);
            } else {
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
    fn feasible(&self, solution: Option<&Solution>) -> bool {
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
                0.0,
            );
            if ratio.abs() > TOLERANCE {
                return false;
            }
            previous_item = break_pos;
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
            previous_item = break_pos;
        }
        lines
    }

    fn feasible_break(&self, index: usize) -> bool {
        match &self.items[index] {
            Item::Penalty { penalty, .. } => *penalty != f64::INFINITY,
            Item::Glue { .. } => index > 0 && self.items[index - 1].is_box(),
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
        let mut ratio =
            self.adjustment_ratio(line_width, width, line_start, break_pos, emergency_stretch);
        if !is_forced && (ratio > stretch_limit || ratio < -1.0) {
            return None;
        }
        // A forced break on an overfull line keeps its overfull penalty even
        // when the adjustment ratio is negative infinity (no shrinkable
        // glue, e.g. an unbroken CJK run); otherwise it would be mistaken
        // for a perfectly fitting line.
        let overfull = is_forced && ratio < -1.0;
        if ratio.is_infinite() {
            ratio = 0.0;
        }
        let mut demerits = self.demerits_for(ratio, break_pos);
        if overfull {
            demerits += OVERFULL_FORCED_PENALTY;
        }
        let total = node.total_demerits + demerits;
        Some(Node {
            position: break_pos as isize,
            line: node.line + 1,
            total_demerits: total,
            previous: Some(node_index),
        })
    }

    /// Adjustment ratio: how stretched (positive) or shrunk (negative)
    /// a line is. 0 is a perfect fit.
    fn adjustment_ratio(
        &self,
        natural_width: f64,
        target_width: f64,
        line_start: usize,
        line_end: usize,
        emergency_stretch: f64,
    ) -> f64 {
        let glue_stretch = self.line_stretch(line_start, line_end) + emergency_stretch;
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
        let penalty = match &self.items[break_pos] {
            Item::Penalty { penalty, .. } => *penalty,
            _ => 0.0,
        };
        // Shrink (ratio < 0) is free; stretch badness is cubic and capped.
        let badness = if ratio < 0.0 {
            0.0
        } else {
            (100.0 * ratio.powi(3)).clamp(0.0, 10_000.0).trunc()
        };
        let base = if penalty.is_infinite() {
            (1.0 + badness).powi(2)
        } else if penalty >= 0.0 {
            (1.0 + badness + penalty).powi(2)
        } else {
            (1.0 + badness).powi(2) - penalty.powi(2)
        };
        let flagged = match &self.items[break_pos] {
            Item::Penalty { flagged: true, .. } => FLAGGED_PENALTY,
            _ => 0.0,
        };
        base + flagged
    }

    /// Sum of widths from `start` to `stop` (exclusive), discarding
    /// trailing glue at the break point.
    fn compute_line_width(&self, start: usize, stop: usize) -> f64 {
        if start >= stop {
            return 0.0;
        }
        match self.last_box_index_in(start, stop) {
            Some(last_box) if last_box >= start => {
                self.prefix_width[last_box + 1] - self.prefix_width[start]
            }
            _ => 0.0,
        }
    }

    fn last_box_index_in(&self, start: usize, stop: usize) -> Option<usize> {
        (start..stop)
            .rev()
            .find(|&index| self.items[index].is_box())
    }

    fn first_box_index_in(&self, start: usize, stop: usize) -> Option<usize> {
        (start..stop).find(|&index| self.items[index].is_box())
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
        let first_box = self
            .first_box_index_in(start_item, stop_item)
            .unwrap_or(start_item);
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
                            x_offset: self.item_offset(first_box, index),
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
                Item::Glue { width, .. } => {
                    if last_box.is_some_and(|last| index < last) {
                        if let Some(current) = group.as_mut() {
                            current.text.push(' ');
                            open_width += *width;
                            close_pending = true;
                        }
                    }
                }
                Item::Penalty { .. } => {}
            }
        }
        if let Some(mut current) = group {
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
