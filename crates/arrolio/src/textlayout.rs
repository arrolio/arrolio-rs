//! Paragraph line breaking: first-fit greedy breaker mirroring the Ruby
//! `Arrolio::TextLayout::Greedy` / `BreakOpportunity` / `Line`.

use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;

pub mod knuth_plass;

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

/// All candidate break positions in the run sequence.
pub fn break_opportunities(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
) -> Vec<BreakOpportunity> {
    let font_size = runs.first().map(|run| run.font_size).unwrap_or(12.0);
    let mut opportunities = vec![BreakOpportunity {
        run_index: 0,
        char_offset: 0,
        width_before: 0.0,
        kind: BreakKind::Start,
    }];
    let mut cumulative = 0.0;
    for (run_index, run) in runs.iter().enumerate() {
        let chars: Vec<char> = run.text.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            let character = chars[index];
            if character == '\n' {
                opportunities.push(BreakOpportunity {
                    run_index,
                    char_offset: index,
                    width_before: cumulative,
                    kind: BreakKind::Forced,
                });
                index += 1;
                continue;
            }
            if character == ' ' || matches!(character, '-' | '\u{2014}' | '\u{00ad}') {
                cumulative += char_width(measurer, character, font_size, run.character_spacing);
                opportunities.push(BreakOpportunity {
                    run_index,
                    char_offset: index + 1,
                    width_before: cumulative,
                    kind: BreakKind::Soft,
                });
                index += 1;
                continue;
            }
            if character == '\u{200b}' {
                opportunities.push(BreakOpportunity {
                    run_index,
                    char_offset: index,
                    width_before: cumulative,
                    kind: BreakKind::Soft,
                });
                index += 1;
                continue;
            }
            cumulative += char_width(measurer, character, font_size, run.character_spacing);
            index += 1;
        }
    }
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
    lines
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
