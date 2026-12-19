//! Paragraph line breaking: first-fit greedy breaker mirroring the Ruby
//! `Arrolio::TextLayout::Greedy` / `BreakOpportunity` / `Line`.

use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;

mod bidi;
pub mod knuth_plass;
pub mod vertical;

pub use bidi::RunDirection;

/// Vertical baseline shift of a laid-out run (Ruby layout
/// `InlineRun#baseline_shift`: `:sub`, `:sup`, or `nil`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BaselineShift {
    Sub,
    Sup,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParagraphRun {
    pub text: String,
    pub font: Option<String>,
    pub font_size: f64,
    pub font_size_scale: f64,
    pub character_spacing: f64,
    pub word_spacing: f64,
    pub fill_color: Option<String>,
    pub underline: bool,
    /// Overline rule decoration.
    pub overline: bool,
    /// Emphasis marks — 著重號.
    pub emphasis_dot: bool,
    /// Wavy underline.
    pub wavy: bool,
    /// Side-line — 專名號 / 書名號 — side token (`under`, `over`,
    /// `left`, `right`, ...); `None` when unset.
    pub side_line: Option<String>,
    pub baseline_shift: Option<BaselineShift>,
    pub href: Option<String>,
    /// Resolved inline direction of the run. `None` on input means the
    /// direction is resolved by the UAX #9 bidi pass; layout sets
    /// `Some(Ltr)`/`Some(Rtl)` on every placed run. A run carrying `Some`
    /// on input also supplies the paragraph base direction when no
    /// explicit direction argument is given.
    pub direction: Option<RunDirection>,
}

impl ParagraphRun {
    pub fn plain(text: impl Into<String>, font_size: f64) -> Self {
        Self {
            text: text.into(),
            font: None,
            font_size,
            font_size_scale: 1.0,
            character_spacing: 0.0,
            word_spacing: 0.0,
            fill_color: None,
            underline: false,
            overline: false,
            emphasis_dot: false,
            wavy: false,
            side_line: None,
            baseline_shift: None,
            href: None,
            direction: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    Start,
    Soft,
    Forced,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BreakOpportunity {
    pub run_index: usize,
    pub char_offset: usize,
    pub width_before: f64,
    pub kind: BreakKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRun {
    pub run: ParagraphRun,
    pub x_offset: f64,
    pub chunk_widths: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub placed_runs: Vec<PlacedRun>,
    pub width: f64,
    pub max_width: f64,
    pub align: Alignment,
    /// True when the line terminates a paragraph: either the paragraph's
    /// final line or a line ended by an explicit forced break. Justified
    /// lines that end a paragraph stay at their natural width.
    pub ends_paragraph: bool,
}

impl Line {
    pub fn empty(&self) -> bool {
        self.placed_runs.is_empty()
    }

    pub fn x_offset(&self) -> f64 {
        match self.align {
            Alignment::Center => (self.max_width - self.width) / 2.0,
            Alignment::Right => self.max_width - self.width,
            _ => 0.0,
        }
    }

    pub fn justified(&self) -> bool {
        self.align == Alignment::Justify
    }

    pub fn justify_stretch(&self) -> f64 {
        if !self.justified() {
            return 0.0;
        }
        let gaps: f64 = self
            .placed_runs
            .iter()
            .map(|placed| placed.run.text.chars().filter(|c| *c == ' ').count() as f64)
            .sum();
        if gaps == 0.0 {
            return 0.0;
        }
        (self.max_width - self.width) / gaps
    }
}

fn measurer_for(run: &ParagraphRun, fallback: &GlyphMeasurer) -> GlyphMeasurer {
    match &run.font {
        Some(name) if name != fallback.font_name() => GlyphMeasurer::new(name),
        _ => fallback.clone(),
    }
}

fn char_width(
    measurer: &GlyphMeasurer,
    character: char,
    font_size: f64,
    character_spacing: f64,
) -> f64 {
    measurer.width_of_run(&character.to_string(), font_size, character_spacing, 0.0)
}

/// UAX #14 line-break opportunities in `text` as character offsets of the
/// first character after each allowed break. Mandatory breaks (newline)
/// and the end-of-text break are excluded: callers represent those
/// explicitly.
pub(crate) fn uax14_break_cuts(text: &str) -> Vec<usize> {
    let char_starts: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    let char_count = char_starts.len();
    let mut cuts: Vec<usize> = Vec::new();
    for (byte_index, opportunity) in unicode_linebreak::linebreaks(text) {
        if opportunity != unicode_linebreak::BreakOpportunity::Allowed
            || byte_index == 0
            || byte_index >= text.len()
        {
            continue;
        }
        let cut = char_starts.partition_point(|&start| start < byte_index);
        if cut == 0 || cut >= char_count {
            continue;
        }
        if cuts.last().copied() != Some(cut) {
            cuts.push(cut);
        }
    }
    cuts
}

/// All candidate break positions in the run sequence, following Unicode
/// UAX #14 (CJK ideographs break between each other; kinsoku opening and
/// closing punctuation stays attached) plus explicit forced breaks at
/// newlines. Hyphenation is limited to the explicit break opportunities
/// encoded in the text (U+00AD soft hyphen, hyphen/em-dash breaks from
/// UAX #14); dictionary-driven hyphenation is not enabled by default.
pub fn break_opportunities(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
) -> Vec<BreakOpportunity> {
    let font_size = runs.first().map(|run| run.font_size).unwrap_or(12.0);
    let mut text = String::new();
    let mut chars: Vec<char> = Vec::new();
    let mut owners: Vec<(usize, usize)> = Vec::new();
    for (run_index, run) in runs.iter().enumerate() {
        for (char_offset, character) in run.text.chars().enumerate() {
            text.push(character);
            chars.push(character);
            owners.push((run_index, char_offset));
        }
    }
    // `width_before[i]` is the cumulative width of characters with global
    // index `< i`. Newlines and zero width spaces contribute no width,
    // matching the legacy breaker.
    let mut width_before = Vec::with_capacity(chars.len() + 1);
    width_before.push(0.0);
    let mut cumulative = 0.0;
    for (global_index, &character) in chars.iter().enumerate() {
        let spacing = owners
            .get(global_index)
            .and_then(|(run_index, _)| runs.get(*run_index))
            .map(|run| run.character_spacing)
            .unwrap_or(0.0);
        if character != '\n' && character != '\u{200b}' {
            cumulative += char_width(measurer, character, font_size, spacing);
        }
        width_before.push(cumulative);
    }

    let mut pending: Vec<(usize, u8, BreakOpportunity)> = Vec::new();
    for cut in uax14_break_cuts(&text) {
        if let Some(&(run_index, char_offset)) = owners.get(cut) {
            pending.push((
                cut,
                0,
                BreakOpportunity {
                    run_index,
                    char_offset,
                    width_before: width_before[cut],
                    kind: BreakKind::Soft,
                },
            ));
        }
    }
    for (global_index, &character) in chars.iter().enumerate() {
        if character == '\n' {
            if let Some(&(run_index, char_offset)) = owners.get(global_index) {
                pending.push((
                    global_index,
                    1,
                    BreakOpportunity {
                        run_index,
                        char_offset,
                        width_before: width_before[global_index],
                        kind: BreakKind::Forced,
                    },
                ));
            }
        }
    }
    pending.sort_by_key(|(position, priority, _)| (*position, *priority));

    let mut opportunities = Vec::with_capacity(pending.len() + 2);
    opportunities.push(BreakOpportunity {
        run_index: 0,
        char_offset: 0,
        width_before: 0.0,
        kind: BreakKind::Start,
    });
    opportunities.extend(pending.into_iter().map(|(_, _, opportunity)| opportunity));
    opportunities.push(BreakOpportunity {
        run_index: runs.len(),
        char_offset: 0,
        width_before: cumulative,
        kind: BreakKind::End,
    });
    opportunities
}

/// First-fit greedy line layout (linear time, FOP's default).
pub fn greedy_layout(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
) -> Vec<Line> {
    greedy_layout_with_direction(runs, measurer, width, align, None)
}

/// Like [`greedy_layout`], with an optional explicit paragraph base
/// direction overriding UAX #9 first-strong-character detection.
pub fn greedy_layout_with_direction(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
) -> Vec<Line> {
    let mut opportunities = break_opportunities(runs, measurer);
    if opportunities.len() <= 1 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    let mut index = 1usize;
    while index < opportunities.len() {
        if opportunities[index].kind == BreakKind::Forced {
            emit_line(
                &mut lines,
                &opportunities,
                line_start,
                index,
                runs,
                measurer,
                width,
                align,
                true,
            );
            let forced = opportunities[index].clone();
            opportunities.insert(
                index + 1,
                BreakOpportunity {
                    run_index: forced.run_index,
                    char_offset: forced.char_offset + 1,
                    width_before: forced.width_before,
                    kind: BreakKind::Start,
                },
            );
            line_start = index + 1;
            index += 2;
            continue;
        }
        let overflow =
            opportunities[index].width_before - opportunities[line_start].width_before > width;
        if overflow && index - line_start > 1 {
            emit_line(
                &mut lines,
                &opportunities,
                line_start,
                index - 1,
                runs,
                measurer,
                width,
                align,
                false,
            );
            line_start = index - 1;
        }
        index += 1;
    }
    if line_start < opportunities.len() - 1 {
        let last = opportunities.last().unwrap();
        let previous_width = if line_start > 0 {
            opportunities[line_start - 1].width_before
        } else {
            0.0
        };
        if last.width_before > previous_width || lines.is_empty() {
            emit_line(
                &mut lines,
                &opportunities,
                line_start,
                opportunities.len() - 1,
                runs,
                measurer,
                width,
                align,
                true,
            );
        }
    }
    bidi::reorder_lines(lines, runs, measurer, direction)
}

#[allow(clippy::too_many_arguments)]
fn emit_line(
    lines: &mut Vec<Line>,
    opportunities: &[BreakOpportunity],
    start_index: usize,
    end_index: usize,
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    ends_paragraph: bool,
) {
    let placed = build_placed_runs(opportunities, start_index, end_index, runs, measurer);
    let width_used =
        opportunities[end_index].width_before - opportunities[start_index].width_before;
    lines.push(Line {
        placed_runs: placed,
        width: width_used,
        max_width: width,
        align,
        ends_paragraph,
    });
}

fn build_placed_runs(
    opportunities: &[BreakOpportunity],
    start_index: usize,
    end_index: usize,
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
) -> Vec<PlacedRun> {
    if start_index >= end_index {
        return Vec::new();
    }
    let start_opportunity = &opportunities[start_index];
    let end_opportunity = opportunities
        .get(end_index)
        .unwrap_or(opportunities.last().unwrap());
    let start_run = start_opportunity.run_index;
    let start_offset = start_opportunity.char_offset;
    let end_run = end_opportunity.run_index;
    let end_offset = end_opportunity.char_offset;

    let mut placed = Vec::new();
    let mut x_offset = 0.0;
    for run_index in start_run..=end_run {
        let Some(run) = runs.get(run_index) else {
            continue;
        };
        let chars: Vec<char> = run.text.chars().collect();
        let s_off = if run_index == start_run {
            start_offset
        } else {
            0
        };
        let e_off = if run_index == end_run {
            end_offset
        } else {
            chars.len()
        };
        if s_off >= e_off || e_off > chars.len() {
            continue;
        }
        let slice: String = chars[s_off..e_off].iter().collect();
        if slice.is_empty() {
            continue;
        }
        let mut sub_run = run.clone();
        sub_run.text = slice;
        let run_measurer = measurer_for(run, measurer);
        let widths = chunk_widths(&sub_run, &run_measurer);
        let run_width = run_measurer.width_of_run(
            &sub_run.text,
            sub_run.font_size * sub_run.font_size_scale,
            sub_run.character_spacing,
            sub_run.word_spacing,
        );
        placed.push(PlacedRun {
            run: sub_run,
            x_offset,
            chunk_widths: widths,
        });
        x_offset += run_width;
    }
    placed
}

fn chunk_widths(run: &ParagraphRun, measurer: &GlyphMeasurer) -> Vec<f64> {
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous_whitespace = false;
    for character in run.text.chars() {
        if previous_whitespace && !character.is_whitespace() && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(character);
        previous_whitespace = character.is_whitespace();
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
        .iter()
        .map(|chunk| {
            measurer.width_of_run(
                chunk,
                run.font_size * run.font_size_scale,
                run.character_spacing,
                0.0,
            )
        })
        .collect()
}
