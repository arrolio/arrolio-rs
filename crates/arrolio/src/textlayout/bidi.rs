//! Unicode Bidirectional Algorithm (UAX #9) reordering for laid-out
//! lines: resolves the paragraph base direction and per-character
//! embedding levels, then orders each line's placement runs visually.

use unicode_bidi::{Level, ParagraphBidiInfo};

use super::{chunk_widths, measurer_for, Line, ParagraphRun, PlacedRun};
use crate::fontmetrics::GlyphMeasurer;

/// Resolved inline direction of a laid-out [`ParagraphRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RunDirection {
    /// Left-to-right.
    #[default]
    Ltr,
    /// Right-to-left.
    Rtl,
}

impl RunDirection {
    /// True for [`RunDirection::Rtl`].
    pub fn is_rtl(self) -> bool {
        matches!(self, RunDirection::Rtl)
    }
}

fn level_for(direction: RunDirection) -> Level {
    match direction {
        RunDirection::Ltr => Level::ltr(),
        RunDirection::Rtl => Level::rtl(),
    }
}

/// Resolves the paragraph base direction. An explicit direction wins — the
/// `explicit` argument first, then any run carrying a `Some` direction —
/// otherwise UAX #9 rules P2/P3 select the direction of the first strong
/// character across the paragraph's runs; neutral-only text defaults to
/// LTR (rule P3).
pub(crate) fn base_direction(
    runs: &[ParagraphRun],
    explicit: Option<RunDirection>,
) -> RunDirection {
    if let Some(direction) = explicit {
        return direction;
    }
    if let Some(direction) = runs.iter().find_map(|run| run.direction) {
        return direction;
    }
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    match unicode_bidi::get_base_direction_full(text.as_str()) {
        unicode_bidi::Direction::Rtl => RunDirection::Rtl,
        _ => RunDirection::Ltr,
    }
}

/// Reorders every laid-out line into visual order following UAX #9 rules
/// L1/L2. Placement runs are split at level-run boundaries; each resulting
/// run carries its resolved direction while keeping its text in logical
/// order (the renderer reverses right-to-left runs when drawing).
pub(crate) fn reorder_lines(
    lines: Vec<Line>,
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    explicit: Option<RunDirection>,
) -> Vec<Line> {
    let base = level_for(base_direction(runs, explicit));
    lines
        .into_iter()
        .map(|line| reorder_line(line, base, measurer))
        .collect()
}

fn reorder_line(mut line: Line, base: Level, measurer: &GlyphMeasurer) -> Line {
    let original = std::mem::take(&mut line.placed_runs);
    let mut text = String::new();
    let mut cells: Vec<(usize, char)> = Vec::new();
    for (placed_index, placed) in original.iter().enumerate() {
        for character in placed.run.text.chars() {
            text.push(character);
            cells.push((placed_index, character));
        }
    }
    if cells.is_empty() {
        return line;
    }
    let info = ParagraphBidiInfo::new(&text, Some(base));
    if !info.levels.iter().any(|level| level.is_rtl()) {
        line.placed_runs = original
            .into_iter()
            .map(|mut placed| {
                placed.run.direction = Some(RunDirection::Ltr);
                placed
            })
            .collect();
        return line;
    }

    let char_starts: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    let char_at = |byte: usize| -> usize {
        if byte >= text.len() {
            cells.len()
        } else {
            char_starts.partition_point(|start| *start < byte)
        }
    };
    let (levels, visual_runs) = info.visual_runs(0..text.len());
    let mut reordered: Vec<PlacedRun> = Vec::new();
    let mut x_offset = 0.0;
    for range in visual_runs {
        let start = char_at(range.start);
        let end = char_at(range.end);
        if start >= end {
            continue;
        }
        let direction = match levels.get(range.start) {
            Some(level) if level.is_rtl() => RunDirection::Rtl,
            _ => RunDirection::Ltr,
        };
        let mut chunk_start = start;
        while chunk_start < end {
            let placed_index = cells[chunk_start].0;
            let mut chunk_end = chunk_start + 1;
            while chunk_end < end && cells[chunk_end].0 == placed_index {
                chunk_end += 1;
            }
            let mut sub_run = original[placed_index].run.clone();
            sub_run.text = cells[chunk_start..chunk_end]
                .iter()
                .map(|(_, character)| *character)
                .collect();
            sub_run.direction = Some(direction);
            let run_measurer = measurer_for(&sub_run, measurer);
            let widths = chunk_widths(&sub_run, &run_measurer);
            let run_width = run_measurer.width_of_run(
                &sub_run.text,
                sub_run.font_size * sub_run.font_size_scale,
                sub_run.character_spacing,
                sub_run.word_spacing,
            );
            reordered.push(PlacedRun {
                run: sub_run,
                x_offset,
                chunk_widths: widths,
            });
            x_offset += run_width;
            chunk_start = chunk_end;
        }
    }
    line.placed_runs = reordered;
    line
}
