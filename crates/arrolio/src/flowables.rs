//! Text flowables and block-margin collapse, mirroring Ruby
//! `Arrolio::Flowables::TextFlowable`, `Flowable` and
//! `Engine::MarginCollapse`.

use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;
use crate::textlayout::knuth_plass::knuth_plass_layout;
use crate::textlayout::{greedy_layout, Line, ParagraphRun};

pub const MATH_LINE_FACTOR: f64 = 1.9;

/// Paragraph line-breaking strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineBreak {
    /// First-fit greedy breaking (Ruby `TextLayout::Greedy`).
    #[default]
    Greedy,
    /// Optimal Knuth-Plass breaking (`TextLayout::KnuthPlass`).
    KnuthPlass,
}

/// Overlap subtracted from the incoming flowable's consumption:
/// `min(previous space_after, current space_before)`.
pub fn margin_overlap(previous_space_after: f64, current_space_before: f64) -> f64 {
    previous_space_after.min(current_space_before)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub font_name: String,
    pub font_size: f64,
    pub line_spacing: f64,
    pub align: Alignment,
    pub margin_top: f64,
    pub margin_bottom: f64,
    pub widows: u32,
    pub line_break: LineBreak,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_name: "Helvetica".to_string(),
            font_size: 12.0,
            line_spacing: 1.2,
            align: Alignment::Left,
            margin_top: 0.0,
            margin_bottom: 0.0,
            widows: 1,
            line_break: LineBreak::Greedy,
        }
    }
}

/// A laid-out paragraph box in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTextBlock {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub lines: Vec<Line>,
    pub line_height: f64,
    pub hanging_indent: f64,
    pub line_heights: Vec<f64>,
    pub anchor_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TextFlowable {
    pub runs: Vec<ParagraphRun>,
    pub style: TextStyle,
    pub hanging_indent: f64,
    pub anchor_id: Option<String>,
    measurer: GlyphMeasurer,
}

impl TextFlowable {
    pub fn new(runs: Vec<ParagraphRun>, style: TextStyle) -> Self {
        let measurer = GlyphMeasurer::new(&style.font_name);
        Self {
            runs,
            style,
            hanging_indent: 0.0,
            anchor_id: None,
            measurer,
        }
    }

    pub fn with_measurer(mut self, measurer: GlyphMeasurer) -> Self {
        self.measurer = measurer;
        self
    }

    pub fn with_hanging_indent(mut self, hanging_indent: f64) -> Self {
        self.hanging_indent = hanging_indent;
        self
    }

    pub fn with_anchor_id(mut self, anchor_id: impl Into<String>) -> Self {
        self.anchor_id = Some(anchor_id.into());
        self
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn line_height(&self) -> f64 {
        self.measurer
            .line_height(self.style.font_size, self.style.line_spacing)
    }

    pub fn laid_out(&self, width: f64) -> Vec<Line> {
        let effective_width = width - self.hanging_indent;
        match self.style.line_break {
            LineBreak::KnuthPlass => knuth_plass_layout(
                &self.runs,
                &self.measurer,
                effective_width,
                self.style.align,
            ),
            LineBreak::Greedy => greedy_layout(
                &self.runs,
                &self.measurer,
                effective_width,
                self.style.align,
            ),
        }
    }

    fn text_height(&self, lines: &[Line]) -> f64 {
        let line_height = self.line_height();
        let math_lines = lines.iter().filter(|line| is_math_line(line)).count() as f64;
        lines.len() as f64 * line_height + math_lines * line_height * (MATH_LINE_FACTOR - 1.0)
    }

    pub fn height(&self, width: f64) -> f64 {
        let lines = self.laid_out(width);
        self.text_height(&lines) + self.space_before() + self.space_after()
    }

    /// Emits the paragraph box and its consumed height.
    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Option<PlacedTextBlock>, f64) {
        let lines = self.laid_out(width);
        let line_height = self.line_height();
        let text_height = self.text_height(&lines);
        let total = text_height + self.space_before() + self.space_after();
        if lines.is_empty() {
            return (None, total);
        }
        let text_y = y - self.space_before();
        let line_heights = lines
            .iter()
            .map(|line| {
                if is_math_line(line) {
                    line_height * MATH_LINE_FACTOR
                } else {
                    line_height
                }
            })
            .collect();
        let block = PlacedTextBlock {
            x,
            y: text_y - text_height,
            width,
            height: text_height,
            lines,
            line_height,
            hanging_indent: self.hanging_indent,
            line_heights,
            anchor_id: self.anchor_id.clone(),
        };
        (Some(block), total)
    }

    pub fn min_keep_height(&self, _width: f64) -> f64 {
        self.space_before() + self.style.widows.max(1) as f64 * self.line_height()
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TextFlowable>, Option<TextFlowable>) {
        let natural = self.height(width);
        if natural <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TextFlowable>, Option<TextFlowable>) {
        let lines = self.laid_out(width);
        let line_h = self.line_height();
        let available = remaining_height - self.space_before();
        let mut head_count = (available / line_h).floor() as isize;
        head_count = head_count.min(lines.len() as isize);
        if head_count < 1 && !lines.is_empty() {
            head_count = 1;
        }
        let head_count = head_count.max(0) as usize;
        let head_lines = &lines[..head_count];
        let tail_lines = &lines[head_count..];
        let head_runs = collect_runs(head_lines);
        let tail_runs = collect_runs(tail_lines);
        let head = build_flowable(head_runs, self);
        let tail = build_flowable(tail_runs, self);
        (head, tail)
    }
}

fn build_flowable(runs: Vec<ParagraphRun>, source: &TextFlowable) -> Option<TextFlowable> {
    if runs.is_empty() {
        return None;
    }
    let mut flowable =
        TextFlowable::new(runs, source.style.clone()).with_measurer(source.measurer.clone());
    flowable.hanging_indent = 0.0;
    Some(flowable)
}

fn collect_runs(lines: &[Line]) -> Vec<ParagraphRun> {
    let mut runs: Vec<ParagraphRun> = Vec::new();
    for line in lines {
        let first = line.placed_runs.first().map(|placed| placed.run.clone());
        if separator_needed(runs.last(), first.as_ref()) {
            if let Some(first_run) = &first {
                let mut separator = first_run.clone();
                separator.text = " ".to_string();
                runs.push(separator);
            }
        }
        for placed in &line.placed_runs {
            runs.push(placed.run.clone());
        }
    }
    runs
}

fn separator_needed(last_run: Option<&ParagraphRun>, first_run: Option<&ParagraphRun>) -> bool {
    let (Some(last), Some(first)) = (last_run, first_run) else {
        return false;
    };
    if last.text.ends_with('-') {
        return false;
    }
    if last.text.chars().last().is_some_and(char::is_whitespace)
        || first.text.chars().next().is_some_and(char::is_whitespace)
    {
        return false;
    }
    true
}

fn is_math_line(line: &Line) -> bool {
    line.placed_runs
        .iter()
        .any(|placed| contains_math_operator(&placed.run.text))
}

fn contains_math_operator(text: &str) -> bool {
    const OPERATORS: [char; 6] = [
        '\u{2264}', '\u{2265}', '\u{d7}', '\u{f7}', '\u{b1}', '\u{2212}',
    ];
    if text
        .chars()
        .any(|character| OPERATORS.contains(&character) || character == '\u{2260}')
    {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(2)
        .any(|pair| pair[0] == '+' && pair[1].is_ascii_digit())
}
