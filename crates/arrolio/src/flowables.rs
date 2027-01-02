//! Flowables (text, heading, image, spacer, page break, footnote marker,
//! list, note, group, figure, rotated text, positioned block, two-column
//! block) and block-margin collapse, mirroring Ruby `Arrolio::Flowables::*`
//! and `Engine::MarginCollapse`.

use std::collections::BTreeMap;

use crate::common::{Alignment, Rect, TextCombineUpright, TextOrientation, WritingMode};
use crate::fontmetrics::GlyphMeasurer;
use crate::layoutspec::LayoutSpec;
use crate::textlayout::Line;
use crate::textlayout::ParagraphRun;

pub use crate::table::TableFlowable;

pub const MATH_LINE_FACTOR: f64 = 1.9;

/// Points per millimetre (Ruby `FootnoteMarkerFlowable::MM_TO_PT`).
pub const MM_TO_PT: f64 = 2.83464567;
/// Gap between the footnote zone and the footnote block
/// (Ruby `FootnoteMarkerFlowable::ZONE_GAP`).
pub const ZONE_GAP: f64 = 20.0;

const DEFAULT_FOOTNOTE_FONT_SIZE: f64 = 9.0;
const DEFAULT_FOOTNOTE_MARGIN_BOTTOM_MM: f64 = 26.5;

/// Paragraph line-breaking strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineBreak {
    /// First-fit greedy breaking (Ruby `TextLayout::Greedy`).
    #[default]
    Greedy,
    /// Optimal Knuth-Plass breaking (`TextLayout::KnuthPlass`).
    KnuthPlass,
}

impl LineBreak {
    /// Parses a Ruby-style `line_break` name (`:greedy`, `:knuth_plass`).
    pub fn from_name(name: &str) -> Self {
        match name {
            "knuth_plass" | "knuth-plass" => LineBreak::KnuthPlass,
            _ => LineBreak::Greedy,
        }
    }
}

/// Overlap subtracted from the incoming flowable's consumption:
/// `min(previous space_after, current space_before)`.
pub fn margin_overlap(previous_space_after: f64, current_space_before: f64) -> f64 {
    previous_space_after.min(current_space_before)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub font_name: String,
    /// Font fallback chain tried per character when `font_name` has no
    /// glyph for it. Empty means no fallback chain (original behaviour).
    pub font_fallbacks: Vec<String>,
    pub font_size: f64,
    pub fill_color: Option<String>,
    pub underline: bool,
    /// Overline rule decoration.
    pub overline: bool,
    /// Emphasis marks — 著重號.
    pub emphasis_dot: bool,
    /// Wavy underline.
    pub wavy: bool,
    /// Side-line — 專名號 / 書名號 — side token (`under`, `over`,
    /// `left`, `right`, ...).
    pub side_line: Option<String>,
    /// Character-grid line pitch in points. When set, it overrides the
    /// font-metric line height so gridded pages lay out on the grid lines.
    pub line_pitch: Option<f64>,
    pub line_spacing: f64,
    pub align: Alignment,
    pub margin_top: f64,
    pub margin_bottom: f64,
    pub margin_left: f64,
    pub margin_right: f64,
    /// First-line offset (`text-indent` in XSL-FO): positive indents the
    /// first line, negative outdents it (hanging indent).
    pub text_indent: f64,
    pub widows: u32,
    pub keep_together: bool,
    pub keep_with_next: bool,
    pub page_break_before: bool,
    pub page_break_after: bool,
    /// Named page (`page: <name>`): switches the flow to the CSS named page
    /// master `<name>` when it differs from the active page's name, forcing
    /// a page break when the current page already carries content. `None`
    /// keeps the active named page (CSS `page` is inherited).
    pub page: Option<String>,
    /// Running element name (`position: running(<name>)`): the flowable is
    /// lifted out of the body flow and registers its text on the current
    /// page for `content: element(<name>)` margin boxes.
    pub running: Option<String>,
    pub line_break: LineBreak,
    /// Writing mode: `LrTb` (default) or a vertical mode (`TbRl` /
    /// `TbLr`) that lays the text out in columns.
    pub writing_mode: WritingMode,
    /// Vertical text orientation (CSS `text-orientation`), default
    /// `Mixed` (UAX #50 defaults).
    pub text_orientation: TextOrientation,
    /// Tate-chu-yoko combination (CSS `text-combine-upright`): combine
    /// runs of ASCII digits (or alphanumerics under `all`) into one em
    /// cell.
    pub combine_upright: Option<TextCombineUpright>,
    /// Han–Latin automatic spacing (中西文間隔; CSS `text-autospace:
    /// ideograph-alpha`): insert a quarter-em gap between a Han
    /// ideograph and an adjacent Latin letter or digit. Opt-in; false
    /// leaves metrics unchanged.
    pub text_autospace: bool,
    /// Horizontal pair kerning (`font_kerning` / CSS `font-kerning:
    /// normal | auto`): apply the font's OpenType `kern` feature (GPOS
    /// PairPos or legacy `kern` table) to adjacent character pairs in
    /// measurement and emitted advances. Opt-in; false leaves metrics
    /// unchanged.
    pub font_kerning: bool,
    /// Dictionary hyphenation (`hyphenate` / CSS `hyphens: auto`): allow
    /// line breaks inside words at hyphenator break points, inserting a
    /// hyphen at the line end. Opt-in; default off.
    pub hyphenate: bool,
    /// Language tag selecting a registered hyphenation pattern set
    /// (`hyphenation_lang`). `None` leaves the run unhyphenated unless a
    /// hyphenator is attached directly.
    pub hyphenation_lang: Option<String>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_name: "Helvetica".to_string(),
            font_fallbacks: Vec::new(),
            font_size: 12.0,
            fill_color: None,
            underline: false,
            overline: false,
            emphasis_dot: false,
            wavy: false,
            side_line: None,
            line_pitch: None,
            line_spacing: 1.2,
            align: Alignment::Left,
            margin_top: 0.0,
            margin_bottom: 0.0,
            margin_left: 0.0,
            margin_right: 0.0,
            text_indent: 0.0,
            widows: 1,
            keep_together: false,
            keep_with_next: false,
            page_break_before: false,
            page_break_after: false,
            page: None,
            running: None,
            line_break: LineBreak::Greedy,
            writing_mode: WritingMode::LrTb,
            text_orientation: TextOrientation::Mixed,
            combine_upright: None,
            text_autospace: false,
            font_kerning: false,
            hyphenate: false,
            hyphenation_lang: None,
        }
    }
}

impl TextStyle {
    /// A plain paragraph run sharing this style's size, text colour and
    /// decoration flags (Ruby `InlineRun.new(text, style: style)`).
    pub fn run(&self, text: impl Into<String>) -> ParagraphRun {
        let mut run = ParagraphRun::plain(text, self.font_size);
        run.font_fallbacks = self.font_fallbacks.clone();
        run.fill_color = self.fill_color.clone();
        run.underline = self.underline;
        run.overline = self.overline;
        run.emphasis_dot = self.emphasis_dot;
        run.wavy = self.wavy;
        run.side_line = self.side_line.clone();
        run.font_kerning = self.font_kerning;
        run.hyphenate = self.hyphenate;
        run.hyphenation_lang = self.hyphenation_lang.clone();
        run
    }

    /// A [`GlyphMeasurer`] for this style's font and fallback chain.
    pub fn measurer(&self) -> GlyphMeasurer {
        if self.font_fallbacks.is_empty() {
            GlyphMeasurer::new(&self.font_name)
        } else {
            GlyphMeasurer::new_with_fallbacks(&self.font_name, &self.font_fallbacks)
        }
    }

    /// Effective line height: the character-grid `line_pitch` when set to
    /// a positive finite value, otherwise the font-metric line height for
    /// `font_size * line_spacing`.
    pub fn line_height(&self, measurer: &GlyphMeasurer) -> f64 {
        match self.line_pitch {
            Some(pitch) if pitch.is_finite() && pitch > 0.0 => pitch,
            _ => measurer.line_height(self.font_size, self.line_spacing),
        }
    }
}

impl From<&crate::style::Definition> for TextStyle {
    /// Projects a Ruby `Style::Definition` onto the flowable style
    /// surface. Alignment and line-break names are parsed; negative
    /// widows clamp to zero.
    fn from(definition: &crate::style::Definition) -> Self {
        Self {
            font_name: definition.font_name.clone(),
            font_fallbacks: definition.font_fallbacks.clone(),
            font_size: definition.font_size,
            fill_color: definition.fill_color_string(),
            underline: definition.underline,
            overline: definition.overline,
            emphasis_dot: definition.emphasis_dot,
            wavy: definition.wavy,
            side_line: definition.side_line.clone(),
            line_pitch: None,
            line_spacing: definition.line_spacing,
            align: Alignment::from_name(&definition.align).unwrap_or(Alignment::Left),
            margin_top: definition.margin_top,
            margin_bottom: definition.margin_bottom,
            margin_left: definition.margin_left,
            margin_right: definition.margin_right,
            text_indent: 0.0,
            widows: u32::try_from(definition.widows.max(0)).unwrap_or(u32::MAX),
            keep_together: definition.keep_together,
            keep_with_next: definition.keep_with_next,
            page_break_before: definition.page_break_before,
            page_break_after: definition.page_break_after,
            page: definition.page.clone(),
            running: definition.running.clone(),
            line_break: LineBreak::from_name(&definition.line_break),
            writing_mode: definition.writing_mode.unwrap_or(WritingMode::LrTb),
            text_orientation: definition
                .text_orientation
                .unwrap_or(TextOrientation::Mixed),
            combine_upright: definition.text_combine_upright,
            text_autospace: definition.text_autospace,
            font_kerning: definition.font_kerning,
            hyphenate: definition.hyphenate,
            hyphenation_lang: definition.hyphenation_lang.clone(),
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
    pub first_line_indent: f64,
    pub line_heights: Vec<f64>,
    /// Distance from the top of each line slot to where the baseline
    /// sits relative to the base line height (non-zero only for math
    /// lines, whose taller slot shifts the baseline down). Leader-only
    /// extra line height is added below the baseline and leaves this
    /// drop unchanged.
    pub line_drops: Vec<f64>,
    pub anchor_id: Option<String>,
    /// Font ascender used to place the baseline inside each line slot,
    /// captured from this paragraph's own style/measurer so callers that
    /// only hold an enclosing table style (e.g. table cell emission) do
    /// not shift the baseline.
    pub baseline_ascent: f64,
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
    pub fn new(mut runs: Vec<ParagraphRun>, style: TextStyle) -> Self {
        if style.font_kerning {
            for run in &mut runs {
                run.font_kerning = true;
            }
        }
        if style.hyphenate {
            for run in &mut runs {
                run.hyphenate = true;
                if run.hyphenation_lang.is_none() {
                    run.hyphenation_lang = style.hyphenation_lang.clone();
                }
            }
        }
        let measurer = style.measurer();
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

    /// Replaces the runs of this flowable (builder style), keeping the
    /// style, hanging indent, anchor id and measurer.
    pub fn with_runs(mut self, runs: Vec<ParagraphRun>) -> Self {
        self.runs = if self.style.font_kerning || self.style.hyphenate {
            runs.into_iter()
                .map(|mut run| {
                    if self.style.font_kerning {
                        run.font_kerning = true;
                    }
                    if self.style.hyphenate {
                        run.hyphenate = true;
                        if run.hyphenation_lang.is_none() {
                            run.hyphenation_lang = self.style.hyphenation_lang.clone();
                        }
                    }
                    run
                })
                .collect()
        } else {
            runs
        };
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
        self.style.line_height(&self.measurer)
    }

    /// Rebuilds the cached glyph measurer from the current style, after a
    /// later font registration makes richer metrics available.
    pub fn refresh_measurer(&mut self) {
        self.measurer = self.style.measurer();
    }

    pub fn laid_out(&self, width: f64) -> Vec<Line> {
        let effective_width = width - self.hanging_indent;
        let first_width = effective_width - self.style.text_indent;
        let measure = crate::textlayout::HorizontalMeasure::new(self.style.text_autospace);
        match self.style.line_break {
            LineBreak::KnuthPlass => {
                crate::textlayout::knuth_plass::knuth_plass_layout_with_measure_widths(
                    &self.runs,
                    &self.measurer,
                    effective_width,
                    first_width,
                    self.style.align,
                    None,
                    &measure,
                )
            }
            LineBreak::Greedy => crate::textlayout::greedy_layout_with_measure_widths(
                &self.runs,
                &self.measurer,
                effective_width,
                first_width,
                self.style.align,
                None,
                &measure,
            ),
        }
    }

    /// FOP line-box extent beyond the paragraph line-height for `line`.
    /// Returns `(extra_total, extra_lead)`: FOP computes each line's BPD
    /// from the largest ascent above and descent below the baseline
    /// among all inline boxes (using FOP's per-font vertical metrics),
    /// while the block's half-leading is derived from the paragraph
    /// font's own font box. A run in another face (for example Arial
    /// Bold inside an Arial/Black paragraph) therefore stretches the
    /// line. Results are `(total, extra_above_baseline)`; the remainder
    /// of `total - extra_above_baseline` is appended below the baseline.
    fn fop_line_extents(&self, line: &Line) -> (f64, f64) {
        let Some((base_asc, base_desc)) = self.measurer.fop_vertical_metrics_mille() else {
            // AFM/unknown paragraph fonts keep the plain line-height.
            return (0.0, 0.0);
        };
        let base_size = self.style.font_size;
        let base_lead = f64::from(base_asc) * base_size / 1000.0;
        let base_follow = -f64::from(base_desc) * base_size / 1000.0;
        let mut line_lead = base_lead;
        let mut line_follow = base_follow;
        for placed in &line.placed_runs {
            let run = &placed.run;
            if run.is_leader {
                // FOP's leader inline area is a baseline-aligned box of
                // depth zero (its baseline sits at the box bottom), so it
                // can raise the line's follow extent to zero but never
                // adds descent.
                if line_follow < 0.0 {
                    line_follow = 0.0;
                }
                continue;
            }
            let (asc, desc) = run_fop_metrics(run, &self.measurer);
            let size = run.font_size * run.font_size_scale;
            let altitude = f64::from(asc) * size / 1000.0;
            let depth = -f64::from(desc) * size / 1000.0;
            if altitude > line_lead {
                line_lead = altitude;
            }
            if depth > line_follow {
                line_follow = depth;
            }
        }
        let extra_lead = (line_lead - base_lead).max(0.0);
        let extra_follow = (line_follow - base_follow).max(0.0);
        (extra_lead + extra_follow, extra_lead)
    }

    /// Height of the line slot for each laid-out line, including the math
    /// line factor and FOP's font-box extent.
    fn line_slot_heights(&self, lines: &[Line]) -> Vec<f64> {
        let line_height = self.line_height();
        lines
            .iter()
            .map(|line| {
                let (fop_extra, _) = self.fop_line_extents(line);
                let slot = if is_math_line(line) {
                    line_height * MATH_LINE_FACTOR
                } else {
                    line_height
                };
                slot + fop_extra
            })
            .collect()
    }

    /// Baseline drop inside each line slot: math lines keep their slot
    /// but shift the baseline down by the extra height; FOP's line-box
    /// growth above the baseline (`extra_lead`) shifts the baseline down
    /// by that amount while extra descent is appended below it.
    fn line_baseline_drops(&self, lines: &[Line]) -> Vec<f64> {
        let line_height = self.line_height();
        lines
            .iter()
            .map(|line| {
                let (_, extra_lead) = self.fop_line_extents(line);
                let math_drop = if is_math_line(line) {
                    line_height * (MATH_LINE_FACTOR - 1.0)
                } else {
                    0.0
                };
                extra_lead + math_drop
            })
            .collect()
    }

    fn text_height(&self, lines: &[Line]) -> f64 {
        self.line_slot_heights(lines).into_iter().sum()
    }

    pub fn height(&self, width: f64) -> f64 {
        let lines = self.laid_out(width);
        self.text_height(&lines) + self.space_before() + self.space_after()
    }

    /// Emits the paragraph box and its consumed height.
    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Option<PlacedTextBlock>, f64) {
        let lines = self.laid_out(width);
        let line_height = self.line_height();
        let line_heights = self.line_slot_heights(&lines);
        let line_drops = self.line_baseline_drops(&lines);
        let text_height: f64 = line_heights.iter().sum();
        let total = text_height + self.space_before() + self.space_after();
        if lines.is_empty() {
            return (None, total);
        }
        let text_y = y - self.space_before();
        let block = PlacedTextBlock {
            x,
            y: text_y - text_height,
            width,
            height: text_height,
            lines,
            line_height,
            hanging_indent: self.hanging_indent,
            first_line_indent: self.style.text_indent,
            line_heights,
            line_drops,
            anchor_id: self.anchor_id.clone(),
            baseline_ascent: self.measurer.ascender(self.style.font_size),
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
        let available = remaining_height - self.space_before();
        let slot_heights = self.line_slot_heights(&lines);
        let mut head_count = 0usize;
        let mut consumed = 0.0;
        for slot in &slot_heights {
            if consumed + *slot <= available + 1e-9 {
                consumed += *slot;
                head_count += 1;
            } else {
                break;
            }
        }
        if head_count < 1 {
            // Not even one line fits the remainder: the whole flowable
            // moves to the next page rather than overflowing the region.
            if !lines.is_empty() {
                return (None, Some(self.clone()));
            }
            head_count = 0;
        }
        let head_lines = &lines[..head_count];
        let tail_lines = &lines[head_count..];
        let head_runs = collect_runs(head_lines);
        let tail_runs = collect_runs(tail_lines);
        let mut head = build_flowable(head_runs, self);
        let mut tail = build_flowable(tail_runs, self);
        if let Some(head) = head.as_mut() {
            head.anchor_id = self.anchor_id.clone();
        }
        if let Some(tail) = tail.as_mut() {
            tail.anchor_id = None;
        }
        (head, tail)
    }
}

/// FOP vertical metrics `(ascender, descender)` in per-mille em units
/// for `run`'s font face, falling back to the paragraph measurer's font
/// when the run inherits it or names an unregistered face.
fn run_fop_metrics(run: &ParagraphRun, fallback: &GlyphMeasurer) -> (i32, i32) {
    if let Some(name) = run.font.as_deref() {
        if let Some(metrics) = crate::fontmetrics::Registry::get(name) {
            if let Some(pair) = metrics.fop_vertical_metrics_mille() {
                return pair;
            }
        }
    }
    fallback.fop_vertical_metrics_mille().unwrap_or((0, 0))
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
    let mut previous_forced = false;
    for line in lines {
        let first = line.placed_runs.first().map(|placed| placed.run.clone());
        if !runs.is_empty() {
            if previous_forced {
                // A line ended by an explicit break must keep that break
                // when the paragraph is re-flowed from collected runs.
                if let Some(mut separator) = first.clone().or_else(|| runs.last().cloned()) {
                    separator.text = "\n".to_string();
                    runs.push(separator);
                }
            } else if separator_needed(runs.last(), first.as_ref()) {
                if let Some(first_run) = &first {
                    let mut separator = first_run.clone();
                    separator.text = " ".to_string();
                    runs.push(separator);
                }
            }
        }
        for placed in &line.placed_runs {
            runs.push(placed.run.clone());
        }
        previous_forced = line.ends_paragraph;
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

/// A box emitted by a flowable, in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum PlacedBox {
    Text(PlacedTextBlock),
    Image(PlacedImage),
    /// Boxed: a rotated text box carries a full `TextStyle`, which would
    /// otherwise dominate the size of this enum.
    RotatedText(Box<PlacedRotatedText>),
    Rect(PlacedRect),
}

/// A placed rectangle outline (table cell border) in PDF-style
/// (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub stroke_width: f64,
    pub stroke_color: Option<String>,
    pub fill_color: Option<String>,
}

/// A placed rotated-text box in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRotatedText {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub text: String,
    pub angle: f64,
    pub line_height: f64,
    pub style: TextStyle,
}

/// A placed image box in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedImage {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub src: String,
    pub alt: Option<String>,
}

/// Vertical space (`Flowables::Spacer`): splittable across pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Spacer {
    pub amount: f64,
    /// Vertical margins carried by the spacer (for example the margins
    /// of an empty XSL-FO block); collapsed with neighbouring margins by
    /// the page engine like any other flowable's.
    pub space_before: f64,
    pub space_after: f64,
}

impl Spacer {
    pub fn new(amount: f64) -> Self {
        Self {
            amount,
            space_before: 0.0,
            space_after: 0.0,
        }
    }

    pub fn with_vertical_margins(mut self, before: f64, after: f64) -> Self {
        self.space_before = before.max(0.0);
        self.space_after = after.max(0.0);
        self
    }

    pub fn height(&self, _width: f64) -> f64 {
        self.amount + self.space_before + self.space_after
    }

    pub fn emit(&self, _x: f64, _y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), self.height(0.0))
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn space_before(&self) -> f64 {
        self.space_before
    }

    pub fn space_after(&self) -> f64 {
        self.space_after
    }

    pub fn split(&self, width: f64, remaining_height: f64) -> (Option<Spacer>, Option<Spacer>) {
        if self.height(0.0) <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(&self, _width: f64, remaining_height: f64) -> (Option<Spacer>, Option<Spacer>) {
        if self.height(0.0) <= remaining_height {
            (Some(self.clone()), None)
        } else if remaining_height <= 1e-9 {
            (None, Some(self.clone()))
        } else {
            let head_content = (remaining_height - self.space_before - self.space_after).max(0.0);
            if head_content <= 0.0 && self.amount > 0.0 {
                return (None, Some(self.clone()));
            }
            let head = Spacer::new(head_content.min(self.amount))
                .with_vertical_margins(self.space_before, 0.0);
            let tail_amount = (self.amount - head_content).max(0.0);
            let tail = if tail_amount > 0.0 {
                Spacer::new(tail_amount).with_vertical_margins(0.0, self.space_after)
            } else {
                Spacer::new(0.0).with_vertical_margins(0.0, self.space_after)
            };
            (Some(head), Some(tail))
        }
    }
}

/// A zero-height flowable that forces the next content onto a new page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageBreak;

impl PageBreak {
    pub fn new() -> Self {
        Self
    }

    pub fn height(&self, _width: f64) -> f64 {
        0.0
    }

    pub fn emit(&self, _x: f64, _y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), 0.0)
    }

    pub fn page_break_after(&self) -> bool {
        true
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        0.0
    }

    pub fn space_after(&self) -> f64 {
        0.0
    }
}

/// Structured margin furniture compiled from a static-content table or
/// positioned footer block (font size, padding, column grid). When present
/// the engine lays the header/footer out with its real column geometry
/// instead of the plain text template string.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticFurniture {
    /// Column texts for a table-valued static content (empty for a plain
    /// block footer). `%d` placeholders are substituted with the page
    /// number.
    pub columns: Vec<Option<String>>,
    /// Relative column widths (XSL-FO `proportional-column-width()`).
    pub weights: Vec<f64>,
    /// Per-column alignment (`None` follows the block alignment).
    pub column_aligns: Vec<Option<Alignment>>,
    /// Plain text for non-column furniture.
    pub text: Option<String>,
    pub align: Option<Alignment>,
    pub font_size: Option<f64>,
    pub font_family: Option<String>,
    pub padding_top: f64,
    pub padding_bottom: f64,
}

impl StaticFurniture {
    pub fn columns(
        columns: Vec<Option<String>>,
        weights: Vec<f64>,
        column_aligns: Vec<Option<Alignment>>,
        font_size: Option<f64>,
        font_family: Option<String>,
        padding_top: f64,
    ) -> Self {
        Self {
            columns,
            weights,
            column_aligns,
            text: None,
            align: None,
            font_size,
            font_family,
            padding_top,
            padding_bottom: 0.0,
        }
    }

    pub fn text(
        text: String,
        align: Option<Alignment>,
        font_size: Option<f64>,
        font_family: Option<String>,
        padding_bottom: f64,
    ) -> Self {
        Self {
            columns: Vec::new(),
            weights: Vec::new(),
            column_aligns: Vec::new(),
            text: Some(text),
            align,
            font_size,
            font_family,
            padding_top: 0.0,
            padding_bottom,
        }
    }
}

/// Switches the active page sequence: role plus running header/footer
/// templates apply to subsequent pages until the next
/// `PageSequenceStart`. Consumes zero flow height and forces a page
/// break when the current page already has content (engine-handled).
/// Mirrors Ruby `Flowables::PageSequenceStart`.
#[derive(Debug, Clone)]
pub struct PageSequenceStart {
    pub role: String,
    pub header_template: Option<String>,
    pub footer_template: Option<String>,
    /// `None` means "no flavor opinion": the engine picks left/right
    /// from page parity (odd pages right, even pages left).
    pub header_align: Option<Alignment>,
    pub footer_align: Alignment,
    pub initial_page_number: Option<u32>,
    pub title_template: Option<String>,
    /// XSL-FO `force-page-count` (`end-on-even`, `end-on-odd`, …).
    pub force_page_count: Option<String>,
    /// XSL-FO page-number `format` token (for example `一` for Japanese
    /// numerals); absent means decimal digits.
    pub page_number_format: Option<String>,
    /// Writing mode active for the sequence (page-master `writing-mode`);
    /// absent means horizontal.
    pub writing_mode: Option<WritingMode>,
    /// Static-content templates keyed by XSL-FO flow name (`header-odd`,
    /// `footer-even`, …), with their text and alignment. The engine picks
    /// the template matching the active page master's region name.
    pub static_content: BTreeMap<String, (String, Option<Alignment>)>,
    /// Structured layout for table headers / padded footers, keyed by flow
    /// name. The engine prefers this over the plain text template when the
    /// active region's flow name matches.
    pub static_furniture: BTreeMap<String, StaticFurniture>,
}

impl PageSequenceStart {
    pub fn new(role: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            header_template: None,
            footer_template: None,
            header_align: None,
            footer_align: Alignment::Center,
            initial_page_number: None,
            title_template: None,
            force_page_count: None,
            page_number_format: None,
            writing_mode: None,
            static_content: BTreeMap::new(),
            static_furniture: BTreeMap::new(),
        }
    }

    pub fn with_force_page_count(mut self, force_page_count: impl Into<String>) -> Self {
        self.force_page_count = Some(force_page_count.into());
        self
    }

    pub fn with_header_template(mut self, template: impl Into<String>) -> Self {
        self.header_template = Some(template.into());
        self
    }

    pub fn with_footer_template(mut self, template: impl Into<String>) -> Self {
        self.footer_template = Some(template.into());
        self
    }

    pub fn with_header_align(mut self, align: Alignment) -> Self {
        self.header_align = Some(align);
        self
    }

    pub fn with_footer_align(mut self, align: Alignment) -> Self {
        self.footer_align = align;
        self
    }

    pub fn with_initial_page_number(mut self, page_number: u32) -> Self {
        self.initial_page_number = Some(page_number);
        self
    }

    pub fn with_title_template(mut self, template: impl Into<String>) -> Self {
        self.title_template = Some(template.into());
        self
    }

    pub fn with_page_number_format(mut self, format: impl Into<String>) -> Self {
        self.page_number_format = Some(format.into());
        self
    }

    pub fn with_writing_mode(mut self, writing_mode: WritingMode) -> Self {
        self.writing_mode = Some(writing_mode);
        self
    }

    pub fn height(&self, _width: f64) -> f64 {
        0.0
    }

    pub fn emit(&self, _x: f64, _y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), 0.0)
    }

    pub fn page_break_after(&self) -> bool {
        false
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        0.0
    }

    pub fn space_after(&self) -> f64 {
        0.0
    }
}

/// A section heading: optional number + title text, anchored by `id`.
/// Mirrors Ruby `Flowables::HeadingFlowable < TextFlowable`.
#[derive(Debug, Clone)]
pub struct HeadingFlowable {
    pub level: u32,
    pub number: Option<String>,
    pub title: String,
    pub id: Option<String>,
    /// Gap in points between the heading number and its title (0 keeps a
    /// single plain space).
    pub number_gap: f64,
    style: TextStyle,
    text: TextFlowable,
}

impl HeadingFlowable {
    pub fn new(title: impl Into<String>, style: TextStyle) -> Self {
        let mut heading = Self {
            level: 1,
            number: None,
            title: title.into(),
            id: None,
            number_gap: 0.0,
            text: TextFlowable::new(Vec::new(), style.clone()),
            style,
        };
        heading.rebuild();
        heading
    }

    pub fn with_level(mut self, level: u32) -> Self {
        self.level = level;
        self
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self.rebuild();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self.rebuild();
        self
    }

    /// Sets the gap in points between the heading number and title. The
    /// separating space's advance is expanded to reach `gap`.
    pub fn with_number_gap(mut self, gap: f64) -> Self {
        self.number_gap = gap;
        self.rebuild();
        self
    }

    fn rebuild(&mut self) {
        let runs = match (&self.number, self.number_gap > 0.0) {
            (Some(number), true) => {
                let base = self
                    .style
                    .measurer()
                    .width_of_string("\u{200b}\u{200b}", self.style.font_size);
                let mut gap = self.style.run("\u{200b}\u{200b}");
                gap.character_spacing = (self.number_gap - base).max(0.0);
                vec![
                    self.style.run(number.clone()),
                    gap,
                    self.style.run(self.title.clone()),
                ]
            }
            _ => vec![self.style.run(self.full_text())],
        };
        let mut text = TextFlowable::new(runs, self.style.clone());
        if let Some(id) = &self.id {
            text = text.with_anchor_id(id.clone());
        }
        self.text = text;
    }

    /// The heading text: `"number title"` when numbered, otherwise `title`.
    pub fn full_text(&self) -> String {
        match &self.number {
            Some(number) => format!("{number} {}", self.title),
            None => self.title.clone(),
        }
    }

    pub fn text(&self) -> &TextFlowable {
        &self.text
    }

    /// Rebuilds the cached glyph measurer from the current style.
    pub fn refresh_measurer(&mut self) {
        self.text.refresh_measurer();
    }

    /// Returns a copy with the top margin suppressed (space-before is
    /// discarded at the top of a naturally broken page).
    pub fn without_space_before(&self) -> Self {
        let mut heading = self.clone();
        heading.style.margin_top = 0.0;
        heading.rebuild();
        heading
    }

    pub fn style(&self) -> &TextStyle {
        &self.style
    }

    pub fn height(&self, width: f64) -> f64 {
        self.text.height(width)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Option<PlacedTextBlock>, f64) {
        self.text.emit(x, y, width)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// One table-of-contents line: title + dot leader + right-aligned page
/// number. Mirrors Ruby `Flowables::TocLineFlowable`.
#[derive(Debug, Clone)]
pub struct TocLineFlowable {
    pub title: String,
    pub label: Option<String>,
    pub label_column: f64,
    pub page_number: u32,
    pub level: u32,
    pub style: TextStyle,
}

impl TocLineFlowable {
    pub const LEADER_CHAR: char = '.';
    /// Points between the title/page number and the leader run.
    pub const LEADER_GAP: f64 = 4.0;

    pub fn new(title: impl Into<String>, page_number: u32, style: TextStyle) -> Self {
        Self {
            title: title.into(),
            label: None,
            label_column: 0.0,
            page_number,
            level: 1,
            style,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_label_column(mut self, label_column: f64) -> Self {
        self.label_column = label_column;
        self
    }

    pub fn with_level(mut self, level: u32) -> Self {
        self.level = level;
        self
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn line_height(&self) -> f64 {
        let measurer = self.style.measurer();
        self.style.line_height(&measurer)
    }

    pub fn height(&self, _width: f64) -> f64 {
        self.line_height()
    }

    fn left_style(&self) -> TextStyle {
        TextStyle {
            align: Alignment::Left,
            ..self.style.clone()
        }
    }

    fn text_box(&self, text: &str, x: f64, y: f64, width: f64) -> Option<PlacedTextBlock> {
        let style = self.left_style();
        let run = style.run(text.to_string());
        let flowable = TextFlowable::new(vec![run], style);
        flowable.emit(x, y, width).0
    }

    /// Emits the title box, the right-aligned page-number box, and the
    /// optional dot-leader box. Consumes the line height.
    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let measurer = self.style.measurer();
        let line_h = self.line_height();
        let indent = self.style.margin_left;
        let line_x = x + indent;
        let width = width - indent;
        let page_str = self.page_number.to_string();
        let label_w = self
            .label
            .as_ref()
            .map(|label| measurer.width_of_string(label, self.style.font_size));
        let title_x = match (&self.label, label_w) {
            (Some(_), Some(width)) => {
                if self.label_column > 0.0 {
                    line_x + self.label_column
                } else {
                    line_x + width + Self::LEADER_GAP
                }
            }
            _ => line_x,
        };
        let title_w = measurer.width_of_string(&self.title, self.style.font_size);
        let page_w = measurer.width_of_string(&page_str, self.style.font_size);
        let page_x = line_x + width - page_w;
        let leader_w = page_x - (title_x + title_w + Self::LEADER_GAP);

        let mut boxes = Vec::new();
        if let Some(label) = &self.label {
            let label_w = label_w.unwrap_or(0.0);
            if let Some(block) = self.text_box(label, line_x, y, label_w) {
                boxes.push(PlacedBox::Text(block));
            }
        }
        if let Some(block) = self.text_box(&self.title, title_x, y, title_w) {
            boxes.push(PlacedBox::Text(block));
        }
        if let Some(block) = self.text_box(&page_str, page_x, y, page_w) {
            boxes.push(PlacedBox::Text(block));
        }
        if leader_w > 0.0 {
            let dot_w =
                measurer.width_of_string(&Self::LEADER_CHAR.to_string(), self.style.font_size);
            if dot_w > 0.0 {
                let count = (leader_w / dot_w).floor() as usize;
                if count > 0 {
                    let leader_text = Self::LEADER_CHAR.to_string().repeat(count);
                    if let Some(block) = self.text_box(
                        &leader_text,
                        title_x + title_w + Self::LEADER_GAP,
                        y,
                        leader_w,
                    ) {
                        boxes.push(PlacedBox::Text(block));
                    }
                }
            }
        }
        (boxes, line_h)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Scales an image to `display_width`, or to the available width when
/// `display_width` is unset or wider, preserving the aspect ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageFlowable {
    pub src: String,
    pub natural_width: f64,
    pub natural_height: f64,
    pub display_width: Option<f64>,
    /// Explicit display height for `scaling="non-uniform"` or explicit
    /// `content-height`/`height` targets; when unset the aspect ratio is
    /// preserved from the display width.
    pub display_height: Option<f64>,
    /// Display width as a percentage of the available width (XSL-FO
    /// `width="100%"` / `content-width="74%"`); takes precedence over
    /// `display_width`.
    pub width_percent: Option<f64>,
    pub alt: Option<String>,
    pub style: TextStyle,
}

impl ImageFlowable {
    pub fn new(src: impl Into<String>, natural_width: f64, natural_height: f64) -> Self {
        Self {
            src: src.into(),
            natural_width,
            natural_height,
            display_width: None,
            display_height: None,
            width_percent: None,
            alt: None,
            style: TextStyle::default(),
        }
    }

    pub fn with_display_width(mut self, display_width: f64) -> Self {
        self.display_width = Some(display_width);
        self
    }

    pub fn with_display_height(mut self, display_height: f64) -> Self {
        self.display_height = Some(display_height);
        self
    }

    pub fn with_width_percent(mut self, width_percent: f64) -> Self {
        self.width_percent = Some(width_percent);
        self
    }

    pub fn with_alt(mut self, alt: impl Into<String>) -> Self {
        self.alt = Some(alt.into());
        self
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn actual_width(&self, width: f64) -> f64 {
        if let Some(percent) = self.width_percent {
            return (width * percent / 100.0).max(0.0);
        }
        match self.display_width {
            Some(display_width) if display_width < width => display_width,
            _ => width,
        }
    }

    pub fn height(&self, width: f64) -> f64 {
        if let Some(display_height) = self.display_height {
            return display_height.max(0.0);
        }
        if self.natural_width == 0.0 {
            return 0.0;
        }
        let actual_w = self.actual_width(width);
        actual_w * (self.natural_height / self.natural_width)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        if self.natural_width == 0.0 && self.display_height.is_none() {
            return (Vec::new(), 0.0);
        }
        let actual_w = self.actual_width(width);
        let actual_h = match self.display_height {
            Some(display_height) => display_height.max(0.0),
            None if self.natural_width == 0.0 => 0.0,
            None => actual_w * (self.natural_height / self.natural_width),
        };
        let offset = match self.style.align {
            Alignment::Center => (width - actual_w).max(0.0) / 2.0,
            Alignment::Right => (width - actual_w).max(0.0),
            _ => 0.0,
        };
        let placed = PlacedImage {
            x: x + offset,
            y: y - actual_h,
            width: actual_w,
            height: actual_h,
            src: self.src.clone(),
            alt: self.alt.clone(),
        };
        (vec![PlacedBox::Image(placed)], actual_h)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Content of a footnote: its marker, paragraph body text and optional id.
#[derive(Debug, Clone, PartialEq)]
pub struct Footnote {
    pub marker: String,
    pub body: Vec<String>,
    pub id: Option<String>,
    /// Pre-styled body runs compiled from an XSL-FO footnote body (preserves
    /// the superscript label inline and the body block style). When present
    /// the body is rendered from these runs instead of the plain `body`
    /// strings.
    pub runs: Option<Vec<ParagraphRun>>,
    /// Style of the footnote body block (font, line height, margins).
    pub style: Option<Box<TextStyle>>,
}

impl Footnote {
    pub fn new(marker: impl Into<String>, body: Vec<String>) -> Self {
        Self {
            marker: marker.into(),
            body,
            id: None,
            runs: None,
            style: None,
        }
    }

    pub fn with_runs(mut self, runs: Vec<ParagraphRun>, style: TextStyle) -> Self {
        self.runs = Some(runs);
        self.style = Some(Box::new(style));
        self
    }

    pub fn from_text(marker: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(marker, vec![body.into()])
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Body paragraphs joined with a single space (Ruby `body_text`).
    pub fn body_text(&self) -> String {
        self.body.join(" ")
    }
}

/// A laid-out footnote block: the footnote and its emitted text boxes
/// (PDF bottom-left coordinates).
#[derive(Debug, Clone, PartialEq)]
pub struct FootnoteBlock {
    pub footnote: Footnote,
    pub boxes: Vec<PlacedTextBlock>,
}

/// Page-level inputs to the shared footnote layout policy
/// (Ruby `page.footnotes` / `page.body_region` / `page.width`).
#[derive(Debug, Clone)]
pub struct FootnotePage {
    pub footnotes: Vec<Footnote>,
    pub body: Option<Rect>,
    pub page_width: f64,
}

/// Anchors a footnote to the page it is referenced on and reserves the
/// vertical space its body needs at the page bottom.
#[derive(Debug, Clone)]
pub struct FootnoteMarkerFlowable {
    pub footnote: Footnote,
    pub style: TextStyle,
}

impl FootnoteMarkerFlowable {
    pub const MM_TO_PT: f64 = crate::flowables::MM_TO_PT;
    pub const ZONE_GAP: f64 = crate::flowables::ZONE_GAP;

    pub fn new(footnote: Footnote) -> Self {
        let style = footnote.style.as_deref().cloned().unwrap_or(TextStyle {
            font_size: DEFAULT_FOOTNOTE_FONT_SIZE,
            ..TextStyle::default()
        });
        Self { footnote, style }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    /// The footnote as it renders at the page bottom: marker + ")" prefix,
    /// body paragraphs joined, footnote style and a 2pt gap after.
    pub fn body_flowable(footnote: &Footnote, style: &TextStyle) -> TextFlowable {
        if let Some(runs) = &footnote.runs {
            let footnote_style = TextStyle {
                margin_top: 0.0,
                ..style.clone()
            };
            return TextFlowable::new(runs.clone(), footnote_style);
        }
        let footnote_style = TextStyle {
            margin_top: 0.0,
            margin_bottom: 2.0,
            ..style.clone()
        };
        let mut runs = vec![footnote_style.run(format!("{}) ", footnote.marker))];
        for paragraph in &footnote.body {
            runs.push(footnote_style.run(paragraph.clone()));
        }
        TextFlowable::new(runs, footnote_style)
    }

    /// Resolves the `footnote` style from the layout spec, falling back to
    /// the default footnote style (9pt).
    pub fn footnote_style(layout_spec: Option<&LayoutSpec>) -> TextStyle {
        let mut style = TextStyle {
            font_size: DEFAULT_FOOTNOTE_FONT_SIZE,
            ..TextStyle::default()
        };
        let Some(definition) = layout_spec
            .and_then(|spec| spec.styles.as_ref())
            .and_then(|styles| styles.get("footnote"))
        else {
            return style;
        };
        if let Some(font) = &definition.font {
            style.font_name = font.clone();
        }
        if let Some(fallbacks) = &definition.font_fallbacks {
            style.font_fallbacks = fallbacks.clone();
        }
        if let Some(size) = definition
            .size
            .as_ref()
            .and_then(crate::geometry::length_to_pt)
        {
            style.font_size = size;
        }
        if let Some(align) = definition.align {
            style.align = align;
        }
        style
    }

    /// Bottom margin in points; the Rust `LayoutSpec` does not carry a
    /// header/footer block yet, so this is Ruby's default 26.5mm.
    pub fn margin_bottom(_layout_spec: Option<&LayoutSpec>) -> f64 {
        DEFAULT_FOOTNOTE_MARGIN_BOTTOM_MM * MM_TO_PT
    }

    /// Lays out the page's footnote bodies as boxes in PDF (bottom-left)
    /// coordinates. The renderer and the PSM emitter share this single
    /// policy so the drawn block and the layout model agree.
    pub fn laid_out(page: &FootnotePage, layout_spec: Option<&LayoutSpec>) -> Vec<FootnoteBlock> {
        if page.footnotes.is_empty() {
            return Vec::new();
        }
        let default_style = Self::footnote_style(layout_spec);
        let (x, width) = match &page.body {
            Some(body) => (body.x, body.width),
            None => (page.page_width * 0.075, page.page_width * 0.85),
        };
        let flowables: Vec<TextFlowable> = page
            .footnotes
            .iter()
            .map(|footnote| {
                let style = footnote.style.as_deref().unwrap_or(&default_style);
                Self::body_flowable(footnote, style)
            })
            .collect();
        let total: f64 = flowables.iter().map(|flow| flow.height(width)).sum();
        // FO footnotes anchor to the bottom of the body region (their last
        // block's margin-bottom ends at the body bottom); the Ruby layout
        // path keeps the historical margin+zone-gap anchor.
        let styled = page
            .footnotes
            .iter()
            .any(|footnote| footnote.style.is_some());
        let base_bottom = if styled {
            page.body
                .as_ref()
                .map(|body| body.y)
                .unwrap_or_else(|| Self::margin_bottom(layout_spec) + ZONE_GAP)
        } else {
            Self::margin_bottom(layout_spec) + ZONE_GAP
        };
        let mut y = base_bottom + total;
        page.footnotes
            .iter()
            .zip(flowables.iter())
            .map(|(footnote, flow)| {
                let (block, _) = flow.emit(x, y, width);
                y -= flow.height(width);
                FootnoteBlock {
                    footnote: footnote.clone(),
                    boxes: block.into_iter().collect(),
                }
            })
            .collect()
    }

    pub fn height(&self, width: f64) -> f64 {
        Self::body_flowable(&self.footnote, &self.style).height(width)
    }

    /// Emits nothing into the body area: the consumed height frees the
    /// bottom zone where the footnote body is drawn.
    pub fn emit(&self, _x: f64, _y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), self.height(width))
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Default marker flavour for a [`ListFlowable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListKind {
    /// Square bullet (`■`).
    #[default]
    Bullet,
    /// Ordered marker (`1.`, `2.`, …).
    Ordered,
    /// Any other flavour (bullet `•`).
    Other,
}

/// The marker in a list item's marker column.
#[derive(Debug, Clone, Default)]
pub enum ListMarker {
    /// No explicit marker: use [`ListFlowable::default_marker`].
    #[default]
    Default,
    /// Plain string marker; an empty string emits nothing.
    Text(String),
    /// A nested flowable rendered in the marker column.
    Flowable(Box<Flowable>),
}

impl ListMarker {
    pub fn text(text: impl Into<String>) -> Self {
        ListMarker::Text(text.into())
    }

    pub fn flowable(flowable: impl Into<Flowable>) -> Self {
        ListMarker::Flowable(Box::new(flowable.into()))
    }
}

impl From<&str> for ListMarker {
    fn from(value: &str) -> Self {
        ListMarker::Text(value.to_string())
    }
}

impl From<String> for ListMarker {
    fn from(value: String) -> Self {
        ListMarker::Text(value)
    }
}

impl From<Flowable> for ListMarker {
    fn from(flowable: Flowable) -> Self {
        ListMarker::Flowable(Box::new(flowable))
    }
}

impl From<TextFlowable> for ListMarker {
    fn from(flowable: TextFlowable) -> Self {
        ListMarker::Flowable(Box::new(Flowable::Text(flowable)))
    }
}

/// One item of a [`ListFlowable`]: a marker and its body flowables.
#[derive(Debug, Clone)]
pub struct ListItem {
    pub marker: ListMarker,
    pub body: Vec<Flowable>,
    /// `fo:list-item` space-before (margin-top), included in the item box.
    pub space_before: f64,
    /// `fo:list-item` space-after (margin-bottom), included in the item box.
    pub space_after: f64,
}

impl ListItem {
    pub fn new(
        marker: impl Into<ListMarker>,
        body: impl IntoIterator<Item = impl Into<Flowable>>,
    ) -> Self {
        Self {
            marker: marker.into(),
            body: body.into_iter().map(Into::into).collect(),
            space_before: 0.0,
            space_after: 0.0,
        }
    }

    pub fn with_space_before(mut self, space_before: f64) -> Self {
        self.space_before = space_before.max(0.0);
        self
    }

    pub fn with_space_after(mut self, space_after: f64) -> Self {
        self.space_after = space_after.max(0.0);
        self
    }

    /// An item with no explicit marker (uses the list's default marker).
    pub fn default_marker(body: impl IntoIterator<Item = impl Into<Flowable>>) -> Self {
        Self::new(ListMarker::Default, body)
    }
}

impl From<(ListMarker, Vec<Flowable>)> for ListItem {
    fn from((marker, body): (ListMarker, Vec<Flowable>)) -> Self {
        Self {
            marker,
            body,
            space_before: 0.0,
            space_after: 0.0,
        }
    }
}

impl From<(&str, Vec<Flowable>)> for ListItem {
    fn from((marker, body): (&str, Vec<Flowable>)) -> Self {
        Self {
            marker: ListMarker::Text(marker.to_string()),
            body,
            space_before: 0.0,
            space_after: 0.0,
        }
    }
}

impl From<(Option<String>, Vec<Flowable>)> for ListItem {
    fn from((marker, body): (Option<String>, Vec<Flowable>)) -> Self {
        let marker = match marker {
            Some(text) => ListMarker::Text(text),
            None => ListMarker::Default,
        };
        Self {
            marker,
            body,
            space_before: 0.0,
            space_after: 0.0,
        }
    }
}

/// Hanging-indent list. Each item has a marker column (fixed width) and a
/// body column (wraps under body, not marker). Mirrors Ruby
/// `Flowables::ListFlowable`.
#[derive(Debug, Clone)]
pub struct ListFlowable {
    pub items: Vec<ListItem>,
    pub kind: ListKind,
    pub style: TextStyle,
    pub marker_width: f64,
    pub body_indent: f64,
    pub marker_indent: f64,
    pub item_spacing: f64,
    /// Scale applied to the list style's font size for string markers
    /// (Ruby multiplies by `0.6`).
    pub marker_scale: f64,
}

impl ListFlowable {
    pub fn new(items: impl IntoIterator<Item = impl Into<ListItem>>) -> Self {
        Self {
            items: items.into_iter().map(Into::into).collect(),
            kind: ListKind::Bullet,
            style: TextStyle::default(),
            marker_width: 18.0,
            body_indent: 6.0,
            marker_indent: 0.0,
            item_spacing: 0.0,
            marker_scale: 0.6,
        }
    }

    pub fn ordered(items: impl IntoIterator<Item = impl Into<ListItem>>) -> Self {
        Self::new(items).with_kind(ListKind::Ordered)
    }

    pub fn with_kind(mut self, kind: ListKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_marker_width(mut self, marker_width: f64) -> Self {
        self.marker_width = marker_width;
        self
    }

    pub fn with_body_indent(mut self, body_indent: f64) -> Self {
        self.body_indent = body_indent;
        self
    }

    pub fn with_marker_indent(mut self, marker_indent: f64) -> Self {
        self.marker_indent = marker_indent;
        self
    }

    pub fn with_item_spacing(mut self, item_spacing: f64) -> Self {
        self.item_spacing = item_spacing;
        self
    }

    /// Sets the font-size scale applied to string markers (default `0.6`).
    pub fn with_marker_scale(mut self, marker_scale: f64) -> Self {
        self.marker_scale = marker_scale;
        self
    }

    pub fn body_width(&self, width: f64) -> f64 {
        width - self.marker_indent - self.marker_width - self.body_indent
    }

    pub fn default_marker(&self, index: usize) -> String {
        match self.kind {
            ListKind::Ordered => format!("{}.", index + 1),
            ListKind::Bullet => "\u{25A0}".to_string(),
            ListKind::Other => "\u{2022}".to_string(),
        }
    }

    /// The style of a string marker: the list style at `marker_scale`
    /// times font size (0.6× by default, matching Ruby).
    pub fn marker_style(&self) -> TextStyle {
        TextStyle {
            font_size: self.style.font_size * self.marker_scale,
            margin_top: 0.0,
            margin_bottom: 0.0,
            ..self.style.clone()
        }
    }

    /// The text flowable emitted for a plain string marker.
    pub fn marker_flowable(&self, text: impl Into<String>) -> TextFlowable {
        let style = self.marker_style();
        let run = style.run(text.into());
        TextFlowable::new(vec![run], style)
    }

    pub fn height(&self, width: f64) -> f64 {
        let body_width = self.body_width(width);
        let body_h: f64 = self
            .items
            .iter()
            .map(|item| item_height(item, body_width))
            .sum();
        body_h
            + self.items.len().saturating_sub(1) as f64 * self.item_spacing
            + self.space_before()
            + self.space_after()
    }

    /// What must stay with a preceding keep-with-next flowable: the first
    /// item's first body flowable keep content (typically its first line),
    /// matching FOP keep-with-next (the whole first item is not required;
    /// a long list item can split across the page boundary).
    pub fn min_keep_height(&self, width: f64) -> f64 {
        let body_width = self.body_width(width);
        self.items
            .first()
            .map(|item| {
                item.space_before
                    + item
                        .body
                        .first()
                        .map(|flowable| flowable.min_keep_height(body_width))
                        .unwrap_or(0.0)
            })
            .unwrap_or(0.0)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let mut boxes = Vec::new();
        let mut cursor = y - self.space_before();
        let marker_x = x + self.marker_indent;
        let body_x = x + self.marker_indent + self.marker_width + self.body_indent;
        let body_width = self.body_width(width);
        let mut consumed = 0.0;

        for (idx, item) in self.items.iter().enumerate() {
            let marker_y = cursor - list_marker_baseline_offset(self, item);
            match &item.marker {
                ListMarker::Default => {
                    let marker = self.default_marker(idx);
                    if !marker.is_empty() {
                        let (marker_boxes, _) =
                            self.marker_flowable(marker).emit(marker_x, marker_y, width);
                        if let Some(block) = marker_boxes {
                            boxes.push(PlacedBox::Text(block));
                        }
                    }
                }
                ListMarker::Text(marker) => {
                    if !marker.is_empty() {
                        let (marker_boxes, _) = self
                            .marker_flowable(marker.clone())
                            .emit(marker_x, marker_y, width);
                        if let Some(block) = marker_boxes {
                            boxes.push(PlacedBox::Text(block));
                        }
                    }
                }
                ListMarker::Flowable(marker) => {
                    let (marker_boxes, _) = marker.emit(marker_x, marker_y, width);
                    boxes.extend(marker_boxes);
                }
            }

            let item_h = emit_item_body(&mut boxes, item, body_x, cursor, body_width);
            cursor -= item_h;
            if idx + 1 < self.items.len() && self.item_spacing > 0.0 {
                cursor -= self.item_spacing;
            }
            consumed += item_h;
        }
        consumed += self.items.len().saturating_sub(1) as f64 * self.item_spacing;
        consumed += self.space_before() + self.space_after();
        (boxes, consumed)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<ListFlowable>, Option<ListFlowable>) {
        if self.height(width) <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<ListFlowable>, Option<ListFlowable>) {
        let mut head_items = Vec::new();
        let mut tail_items = Vec::new();
        let mut used = self.space_before();
        let body_width = self.body_width(width);
        for item in &self.items {
            let item_h = item_height(item, body_width);
            let spacing = if head_items.is_empty() {
                0.0
            } else {
                self.item_spacing
            };
            if used + spacing + item_h <= remaining_height + 1e-9 || head_items.is_empty() {
                head_items.push(item.clone());
                used += spacing + item_h;
            } else {
                tail_items.push(item.clone());
            }
        }
        let mut head = if head_items.is_empty() {
            None
        } else {
            Some(self.rebuild(head_items))
        };
        let mut tail = if tail_items.is_empty() {
            None
        } else {
            Some(self.rebuild(tail_items))
        };
        if let Some(head_list) = head.as_mut() {
            // Page-break margins: the head ends the page, the tail starts
            // the next one; neither re-applies the list's block margins.
            // The spacing between the last head item and the first tail
            // item stays with the head so a tail retried on the same page
            // keeps the original item pitch.
            head_list.style.margin_bottom = self.item_spacing;
        }
        if let Some(tail_list) = tail.as_mut() {
            tail_list.style.margin_top = 0.0;
        }
        (head, tail)
    }

    fn rebuild(&self, items: Vec<ListItem>) -> ListFlowable {
        ListFlowable {
            items,
            kind: self.kind,
            style: self.style.clone(),
            marker_width: self.marker_width,
            body_indent: self.body_indent,
            marker_indent: self.marker_indent,
            item_spacing: self.item_spacing,
            marker_scale: self.marker_scale,
        }
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Vertical offset (in PDF y-up points, subtracted from the item top)
/// that aligns a scaled list marker's baseline with the first body
/// line's baseline when the marker font size differs.
pub(crate) fn list_marker_baseline_offset(list: &ListFlowable, item: &ListItem) -> f64 {
    let body_style = item
        .body
        .first()
        .and_then(|flowable| match flowable {
            Flowable::Text(text) => Some(&text.style),
            _ => None,
        })
        .unwrap_or(&list.style);
    let body_ascender = body_style.measurer().ascender(body_style.font_size);
    let marker_ascender = match &item.marker {
        ListMarker::Flowable(flowable) => match flowable.as_ref() {
            Flowable::Text(text) => text.style.measurer().ascender(text.style.font_size),
            _ => return 0.0,
        },
        _ => {
            let marker_style = list.marker_style();
            marker_style.measurer().ascender(marker_style.font_size)
        }
    };
    (body_ascender - marker_ascender).max(0.0)
}

/// Height of one list item's body flowables with adjoining margins
/// collapsed like the paged engine does. Mirrors FOP's
/// `ListItemLayoutManager`, which resolves the body element list as a new
/// reference area: conditional spaces at the body edges (first flowable's
/// space-before, last flowable's space-after) are discarded, while the
/// list-item's own margin (space-before/space-after) is kept.
pub(crate) fn list_item_height(item: &ListItem, width: f64) -> f64 {
    let count = item.body.len();
    let mut total = 0.0;
    let mut previous_space_after = 0.0;
    for (index, flowable) in item.body.iter().enumerate() {
        let height = flowable.height(width);
        let overlap = if index == 0 {
            0.0
        } else {
            margin_overlap(previous_space_after, flowable.space_before())
        };
        let mut part = height - overlap;
        if index == 0 {
            part -= flowable.space_before();
        }
        if index + 1 == count {
            part -= flowable.space_after();
        }
        total += part.max(0.0);
        previous_space_after = flowable.space_after();
    }
    total + item.space_before + item.space_after
}

fn item_height(item: &ListItem, width: f64) -> f64 {
    list_item_height(item, width)
}

/// Emits one list item's body flowables at `y`, collapsing margins
/// between consecutive body flowables and discarding the body edge
/// margins like [`list_item_height`]. Returns the item box height
/// including the list-item's own space-before/space-after.
fn emit_item_body(boxes: &mut Vec<PlacedBox>, item: &ListItem, x: f64, y: f64, width: f64) -> f64 {
    let count = item.body.len();
    let mut cursor = y - item.space_before;
    let mut consumed = item.space_before;
    let mut previous_space_after = 0.0;
    for (index, flowable) in item.body.iter().enumerate() {
        let overlap = if index == 0 {
            0.0
        } else {
            margin_overlap(previous_space_after, flowable.space_before())
        };
        let height = flowable.height(width);
        let skip_before = if index == 0 {
            flowable.space_before()
        } else {
            0.0
        };
        let (body_boxes, _) = flowable.emit(x, cursor + overlap + skip_before, width);
        boxes.extend(body_boxes);
        let mut consumed_height = height - overlap - skip_before;
        if index + 1 == count {
            consumed_height -= flowable.space_after();
        }
        let consumed_height = consumed_height.max(0.0);
        cursor -= consumed_height;
        consumed += consumed_height;
        previous_space_after = flowable.space_after();
    }
    consumed + item.space_after
}

/// Label layout for a [`NoteFlowable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoteLabelMode {
    /// Italic label in the marker column, body wraps on the same line.
    #[default]
    Hanging,
    /// Label on its own line at the column edge, body indented below.
    Block,
}

/// Gap between a block note's label line and its body (Ruby
/// `NoteFlowable::BLOCK_LABEL_GAP`).
pub const BLOCK_LABEL_GAP: f64 = 6.0;

/// Note / example callout. Mirrors Ruby `Flowables::NoteFlowable`.
#[derive(Debug, Clone)]
pub struct NoteFlowable {
    pub label_mode: NoteLabelMode,
    pub label_text: String,
    pub style: TextStyle,
    pub marker_width: f64,
    pub body_indent: f64,
    pub label_style: Option<TextStyle>,
    body: Vec<Flowable>,
    hanging_list: Option<ListFlowable>,
    block_label: Option<TextFlowable>,
}

impl NoteFlowable {
    pub const BLOCK_LABEL_GAP: f64 = BLOCK_LABEL_GAP;

    pub fn new(
        label_text: impl Into<String>,
        body: impl IntoIterator<Item = impl Into<Flowable>>,
        style: TextStyle,
    ) -> Self {
        let mut note = Self {
            label_mode: NoteLabelMode::Hanging,
            label_text: label_text.into(),
            style,
            marker_width: 22.0,
            body_indent: 6.0,
            label_style: None,
            body: body.into_iter().map(Into::into).collect(),
            hanging_list: None,
            block_label: None,
        };
        note.rebuild();
        note
    }

    pub fn hanging(
        label_text: impl Into<String>,
        body: impl IntoIterator<Item = impl Into<Flowable>>,
        style: TextStyle,
    ) -> Self {
        Self::new(label_text, body, style)
    }

    pub fn block(
        label_text: impl Into<String>,
        body: impl IntoIterator<Item = impl Into<Flowable>>,
        style: TextStyle,
    ) -> Self {
        Self::new(label_text, body, style).with_label_mode(NoteLabelMode::Block)
    }

    pub fn with_label_mode(mut self, label_mode: NoteLabelMode) -> Self {
        self.label_mode = label_mode;
        self.rebuild();
        self
    }

    pub fn with_marker_width(mut self, marker_width: f64) -> Self {
        self.marker_width = marker_width;
        self.rebuild();
        self
    }

    pub fn with_body_indent(mut self, body_indent: f64) -> Self {
        self.body_indent = body_indent;
        self.rebuild();
        self
    }

    pub fn with_label_style(mut self, label_style: TextStyle) -> Self {
        self.label_style = Some(label_style);
        self.rebuild();
        self
    }

    pub fn body(&self) -> &[Flowable] {
        &self.body
    }

    pub fn hanging_list(&self) -> Option<&ListFlowable> {
        self.hanging_list.as_ref()
    }

    pub fn block_label(&self) -> Option<&TextFlowable> {
        self.block_label.as_ref()
    }

    pub fn block_indent(&self) -> f64 {
        self.body_indent
    }

    fn effective_label_style(&self) -> TextStyle {
        self.label_style
            .clone()
            .unwrap_or_else(|| self.style.clone())
    }

    fn marker_flowable(&self) -> TextFlowable {
        let style = self.effective_label_style();
        if self.label_text.is_empty() {
            // Split continuation: no marker, body stays at the note's
            // established body column.
            return TextFlowable::new(Vec::new(), style);
        }
        let run = style.run(format!("{} ", self.label_text));
        TextFlowable::new(vec![run], style)
    }

    fn block_label_flowable(&self) -> TextFlowable {
        let style = self.effective_label_style();
        let run = style.run(format!("{}:", self.label_text));
        TextFlowable::new(vec![run], style)
    }

    fn rebuild(&mut self) {
        self.hanging_list = None;
        self.block_label = None;
        match self.label_mode {
            NoteLabelMode::Hanging => {
                let marker = self.marker_flowable();
                let item = ListItem {
                    marker: ListMarker::Flowable(Box::new(Flowable::Text(marker))),
                    body: self.body.clone(),
                    space_before: 0.0,
                    space_after: 0.0,
                };
                // The hanging list is the note's own line layout, not a
                // separate block; block margins belong to the note.
                let mut list_style = self.style.clone();
                list_style.margin_top = 0.0;
                list_style.margin_bottom = 0.0;
                self.hanging_list = Some(ListFlowable {
                    items: vec![item],
                    kind: ListKind::Other,
                    style: list_style,
                    marker_width: self.marker_width,
                    body_indent: self.body_indent,
                    marker_indent: 0.0,
                    item_spacing: 0.0,
                    marker_scale: 0.6,
                });
            }
            NoteLabelMode::Block => {
                if !self.label_text.is_empty() {
                    self.block_label = Some(self.block_label_flowable());
                }
            }
        }
    }

    pub fn height(&self, width: f64) -> f64 {
        let content = match self.label_mode {
            NoteLabelMode::Hanging => self
                .hanging_list
                .as_ref()
                .map(|list| list.height(width))
                .unwrap_or(0.0),
            NoteLabelMode::Block => self.block_height(width),
        };
        content + self.style.margin_top + self.style.margin_bottom
    }

    fn block_height(&self, width: f64) -> f64 {
        let (label_h, gap) = match &self.block_label {
            Some(label) => (label.height(width), BLOCK_LABEL_GAP),
            None => (0.0, 0.0),
        };
        let body_h: f64 = self
            .body
            .iter()
            .map(|flowable| flowable.height(width - self.body_indent))
            .sum();
        label_h + gap + body_h
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let margins = self.style.margin_top + self.style.margin_bottom;
        let top = y - self.style.margin_top;
        match self.label_mode {
            NoteLabelMode::Hanging => self
                .hanging_list
                .as_ref()
                .map(|list| {
                    let (boxes, consumed) = list.emit(x, top, width);
                    (boxes, consumed + margins)
                })
                .unwrap_or((Vec::new(), margins)),
            NoteLabelMode::Block => {
                let (boxes, consumed) = self.block_emit(x, top, width);
                (boxes, consumed + margins)
            }
        }
    }

    fn block_emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let mut boxes = Vec::new();
        let mut consumed = 0.0;
        let mut cursor = y;
        if let Some(label) = &self.block_label {
            let (label_box, label_h) = label.emit(x, cursor, width);
            if let Some(block) = label_box {
                boxes.push(PlacedBox::Text(block));
            }
            cursor -= label_h + BLOCK_LABEL_GAP;
            consumed += label_h + BLOCK_LABEL_GAP;
        }
        for flowable in &self.body {
            let (child_boxes, child_h) =
                flowable.emit(x + self.body_indent, cursor, width - self.body_indent);
            boxes.extend(child_boxes);
            cursor -= child_h;
            consumed += child_h;
        }
        (boxes, consumed)
    }

    /// Notes split across page breaks at body-flowable boundaries (and
    /// inside a body flowable when it is itself splittable), matching
    /// XSL-FO reference pagination: a note's remaining bullets/paragraphs
    /// continue on the next page without repeating the label.
    pub fn splittable(&self) -> bool {
        true
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<NoteFlowable>, Option<NoteFlowable>) {
        self.do_split(width, remaining_height)
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<NoteFlowable>, Option<NoteFlowable>) {
        if self.height(width) <= remaining_height {
            return (Some(self.clone()), None);
        }
        if remaining_height <= 1e-9 {
            return (None, Some(self.clone()));
        }
        match self.label_mode {
            NoteLabelMode::Hanging => self.split_hanging(width, remaining_height),
            NoteLabelMode::Block => self.split_block(width, remaining_height),
        }
    }

    fn split_hanging(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<NoteFlowable>, Option<NoteFlowable>) {
        let Some(list) = self.hanging_list.as_ref() else {
            return (None, Some(self.clone()));
        };
        let Some(item) = list.items.first() else {
            return (None, Some(self.clone()));
        };
        let body_width = list.body_width(width);
        let available = remaining_height - self.style.margin_top;
        let (head_body, tail_body) = split_body_parts(&item.body, body_width, available);
        if head_body.is_empty() {
            return (None, Some(self.clone()));
        }
        let mut head = self.clone();
        head.body = head_body;
        head.rebuild();
        let Some(mut tail) = self.continuation(tail_body) else {
            return (Some(head), None);
        };
        tail.marker_width = 0.0;
        tail.body_indent = self.marker_width + self.body_indent;
        tail.rebuild();
        head.style.margin_bottom = 0.0;
        (Some(head), Some(tail))
    }

    fn split_block(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<NoteFlowable>, Option<NoteFlowable>) {
        let (label_h, gap) = match &self.block_label {
            Some(label) => (label.height(width), BLOCK_LABEL_GAP),
            None => (0.0, 0.0),
        };
        let available = remaining_height - self.style.margin_top - label_h - gap;
        let (head_body, tail_body) =
            split_body_parts(&self.body, width - self.body_indent, available);
        if head_body.is_empty() {
            return (None, Some(self.clone()));
        }
        let mut head = self.clone();
        head.body = head_body;
        head.rebuild();
        let Some(mut tail) = self.continuation(tail_body) else {
            return (Some(head), None);
        };
        head.style.margin_bottom = 0.0;
        tail.style.margin_top = 0.0;
        (Some(head), Some(tail))
    }

    fn continuation(&self, tail_body: Vec<Flowable>) -> Option<NoteFlowable> {
        if tail_body.is_empty() {
            return None;
        }
        let mut tail = self.clone();
        tail.body = tail_body;
        tail.label_text.clear();
        tail.style.margin_top = 0.0;
        tail.rebuild();
        Some(tail)
    }

    pub fn min_keep_height(&self, width: f64) -> f64 {
        match self.label_mode {
            NoteLabelMode::Hanging => self
                .hanging_list
                .as_ref()
                .map(|list| list.min_keep_height(width))
                .unwrap_or(0.0),
            NoteLabelMode::Block => 0.0,
        }
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

fn emit_parts(parts: &[Flowable], x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
    let mut boxes = Vec::new();
    let mut consumed = 0.0;
    let mut cursor = y;
    for part in parts {
        let part_h = part.height(width);
        let (part_boxes, _) = part.emit(x, cursor, width);
        boxes.extend(part_boxes);
        cursor -= part_h;
        consumed += part_h;
    }
    (boxes, consumed)
}

/// Splits a flowable list at `remaining_height`: whole parts stay in the
/// head while they fit; the first overflowing part is split recursively
/// when it is splittable and not keep-together, with the rest following
/// it into the tail.
fn split_body_parts(
    parts: &[Flowable],
    width: f64,
    remaining_height: f64,
) -> (Vec<Flowable>, Vec<Flowable>) {
    let mut head = Vec::new();
    let mut tail = Vec::new();
    if remaining_height <= 1e-9 {
        return (head, parts.to_vec());
    }
    let mut used = 0.0;
    for (index, part) in parts.iter().enumerate() {
        if !tail.is_empty() {
            tail.push(part.clone());
            continue;
        }
        let part_h = part.height(width);
        if used + part_h <= remaining_height + 1e-9 {
            head.push(part.clone());
            used += part_h;
            continue;
        }
        let remaining = remaining_height - used;
        if remaining > 1e-9
            && part.splittable()
            && !part.keep_together()
            && !matches!(part, Flowable::Spacer(_))
        {
            let (part_head, part_tail) = part.split(width, remaining);
            if let Some(part_head) = part_head {
                if part_head.height(width) <= remaining + 1e-9 {
                    head.push(part_head);
                    if let Some(part_tail) = part_tail {
                        tail.push(part_tail);
                    }
                    tail.extend(parts[index + 1..].iter().cloned());
                    return (head, tail);
                }
            }
        }
        tail.push(part.clone());
    }
    (head, tail)
}

fn split_parts(
    parts: &[Flowable],
    width: f64,
    remaining_height: f64,
) -> (Vec<Flowable>, Vec<Flowable>) {
    split_body_parts(parts, width, remaining_height)
}

/// One border edge of a block-level box (from an XSL-FO `border-*`
/// shorthand such as `0.5pt solid black`).
#[derive(Debug, Clone, PartialEq)]
pub struct BorderSide {
    pub width: f64,
    pub color: String,
}

/// A keep-together composite: the whole group moves to the next page when
/// it does not fit the remainder; groups taller than a full page split at
/// child boundaries. Mirrors Ruby `Flowables::GroupFlowable`.
#[derive(Debug, Clone)]
pub struct GroupFlowable {
    pub parts: Vec<Flowable>,
    pub style: TextStyle,
    pub keep_together: bool,
    /// Optional fixed content width (fo:block-container width): children
    /// are measured and emitted against `min(available, content_width)`.
    pub content_width: Option<f64>,
    /// Optional fixed content height (fo:block-container height): the
    /// group occupies at least this height.
    pub content_height: Option<f64>,
    /// XSL-FO `background-color` painted behind the block-container box.
    pub background_color: Option<String>,
    pub border_top: Option<BorderSide>,
    pub border_right: Option<BorderSide>,
    pub border_bottom: Option<BorderSide>,
    pub border_left: Option<BorderSide>,
    /// `display-align` within the fixed content height (`before` / `center`
    /// / `after`).
    pub display_align: Option<String>,
}

impl GroupFlowable {
    pub fn new(parts: impl IntoIterator<Item = impl Into<Flowable>>) -> Self {
        Self {
            parts: parts.into_iter().map(Into::into).collect(),
            style: TextStyle::default(),
            keep_together: true,
            content_width: None,
            content_height: None,
            background_color: None,
            border_top: None,
            border_right: None,
            border_bottom: None,
            border_left: None,
            display_align: None,
        }
    }

    pub fn with_background_color(mut self, color: Option<String>) -> Self {
        self.background_color = color;
        self
    }

    pub fn with_borders(
        mut self,
        top: Option<BorderSide>,
        right: Option<BorderSide>,
        bottom: Option<BorderSide>,
        left: Option<BorderSide>,
    ) -> Self {
        self.border_top = top;
        self.border_right = right;
        self.border_bottom = bottom;
        self.border_left = left;
        self
    }

    pub fn with_display_align(mut self, display_align: Option<String>) -> Self {
        self.display_align = display_align;
        self
    }

    /// Height of the stacked parts before the `content_height` minimum.
    pub(crate) fn stacked_parts_height(&self, width: f64) -> f64 {
        let mut total = 0.0;
        let mut previous_space_after = 0.0;
        for (index, part) in self.parts.iter().enumerate() {
            let overlap = if index == 0 {
                0.0
            } else {
                margin_overlap(previous_space_after, part.space_before())
            };
            total += part.height(width) - overlap;
            previous_space_after = part.space_after();
        }
        total
    }

    pub fn with_content_width(mut self, width: Option<f64>) -> Self {
        self.content_width = width.filter(|width| width.is_finite() && *width > 0.0);
        self
    }

    pub fn with_content_height(mut self, height: Option<f64>) -> Self {
        self.content_height = height.filter(|height| height.is_finite() && *height > 0.0);
        self
    }

    pub fn inner_width(&self, width: f64) -> f64 {
        match self.content_width {
            Some(configured) => width.min(configured).max(0.0),
            None => width,
        }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_keep_together(mut self, keep_together: bool) -> Self {
        self.keep_together = keep_together;
        self
    }

    pub fn height(&self, width: f64) -> f64 {
        let width = self.inner_width(width);
        let mut total = self.stacked_parts_height(width);
        if let Some(configured) = self.content_height {
            total = total.max(configured);
        }
        total
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let width = self.inner_width(width);
        let parts_h = self.stacked_parts_height(width);
        let used_h = match self.content_height {
            Some(configured) => parts_h.max(configured),
            None => parts_h,
        };
        let bottom = y - used_h;
        let mut boxes = Vec::new();
        let mut paint_rect = |bottom: f64, height: f64, fill: Option<String>| {
            if height > 0.0 && width > 0.0 {
                boxes.push(PlacedBox::Rect(PlacedRect {
                    x,
                    y: bottom,
                    width,
                    height,
                    stroke_width: 0.0,
                    stroke_color: None,
                    fill_color: fill,
                }));
            }
        };
        if self.background_color.is_some() {
            paint_rect(bottom, used_h, self.background_color.clone());
        }
        if let Some(side) = &self.border_top {
            paint_rect(y - side.width, side.width, Some(side.color.clone()));
        }
        if let Some(side) = &self.border_bottom {
            paint_rect(bottom, side.width, Some(side.color.clone()));
        }
        if let Some(side) = &self.border_left {
            if used_h > 0.0 && width > 0.0 {
                boxes.push(PlacedBox::Rect(PlacedRect {
                    x,
                    y: bottom,
                    width: side.width,
                    height: used_h,
                    stroke_width: 0.0,
                    stroke_color: None,
                    fill_color: Some(side.color.clone()),
                }));
            }
        }
        if let Some(side) = &self.border_right {
            if used_h > 0.0 && width > 0.0 {
                boxes.push(PlacedBox::Rect(PlacedRect {
                    x: x + width - side.width,
                    y: bottom,
                    width: side.width,
                    height: used_h,
                    stroke_width: 0.0,
                    stroke_color: None,
                    fill_color: Some(side.color.clone()),
                }));
            }
        }
        let slack = (used_h - parts_h).max(0.0);
        let offset = match self.display_align.as_deref() {
            Some("after") => slack,
            Some("center") => slack / 2.0,
            _ => 0.0,
        };
        let mut consumed = 0.0;
        let mut cursor = y - offset;
        let mut previous_space_after = 0.0;
        for (index, part) in self.parts.iter().enumerate() {
            let overlap = if index == 0 {
                0.0
            } else {
                margin_overlap(previous_space_after, part.space_before())
            };
            let part_h = part.height(width);
            let (part_boxes, _) = part.emit(x, cursor + overlap, width);
            boxes.extend(part_boxes);
            let step = part_h - overlap;
            cursor -= step;
            consumed += step;
            previous_space_after = part.space_after();
        }
        consumed += offset;
        if let Some(configured) = self.content_height {
            consumed = consumed.max(configured);
        }
        (boxes, consumed)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<GroupFlowable>, Option<GroupFlowable>) {
        if self.height(width) <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<GroupFlowable>, Option<GroupFlowable>) {
        let (head, tail) = split_parts(&self.parts, self.inner_width(width), remaining_height);
        let head = if head.is_empty() {
            None
        } else {
            Some(self.rebuild(head))
        };
        let tail = if tail.is_empty() {
            None
        } else {
            Some(self.rebuild(tail))
        };
        (head, tail)
    }

    fn rebuild(&self, parts: Vec<Flowable>) -> GroupFlowable {
        GroupFlowable {
            parts,
            style: self.style.clone(),
            keep_together: self.keep_together,
            content_width: self.content_width,
            content_height: self.content_height,
            background_color: self.background_color.clone(),
            border_top: self.border_top.clone(),
            border_right: self.border_right.clone(),
            border_bottom: self.border_bottom.clone(),
            border_left: self.border_left.clone(),
            display_align: self.display_align.clone(),
        }
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// A figure is atomic: the image and its caption never split across a page
/// boundary (keep-together). Mirrors Ruby `Flowables::FigureFlowable`.
#[derive(Debug, Clone)]
pub struct FigureFlowable {
    pub parts: Vec<Flowable>,
    pub style: TextStyle,
    pub keep_together: bool,
}

impl FigureFlowable {
    pub fn new(image: impl Into<Flowable>, caption: impl Into<Flowable>) -> Self {
        Self {
            parts: vec![image.into(), caption.into()],
            style: TextStyle::default(),
            keep_together: true,
        }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn image(&self) -> &Flowable {
        self.parts.first().expect("figure has an image")
    }

    pub fn caption(&self) -> &Flowable {
        self.parts.last().expect("figure has a caption")
    }

    pub fn parts(&self) -> &[Flowable] {
        &self.parts
    }

    pub fn height(&self, width: f64) -> f64 {
        self.parts.iter().map(|part| part.height(width)).sum()
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        emit_parts(&self.parts, x, y, width)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<FigureFlowable>, Option<FigureFlowable>) {
        if self.height(width) <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<FigureFlowable>, Option<FigureFlowable>) {
        let (head, tail) = split_parts(&self.parts, width, remaining_height);
        let head = if head.is_empty() {
            None
        } else {
            Some(self.rebuild(head))
        };
        let tail = if tail.is_empty() {
            None
        } else {
            Some(self.rebuild(tail))
        };
        (head, tail)
    }

    fn rebuild(&self, parts: Vec<Flowable>) -> FigureFlowable {
        FigureFlowable {
            parts,
            style: self.style.clone(),
            keep_together: self.keep_together,
        }
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Text rendered at a fixed rotation around its baseline. Consumes zero
/// vertical flow space. Mirrors Ruby `Flowables::RotatedText`.
#[derive(Debug, Clone)]
pub struct RotatedText {
    pub text: String,
    pub angle: f64,
    pub style: TextStyle,
}

impl RotatedText {
    pub fn new(text: impl Into<String>, style: TextStyle) -> Self {
        Self {
            text: text.into(),
            angle: 90.0,
            style,
        }
    }

    pub fn with_angle(mut self, angle: f64) -> Self {
        self.angle = angle;
        self
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn line_height(&self) -> f64 {
        let measurer = self.style.measurer();
        self.style.line_height(&measurer)
    }

    pub fn height(&self, _width: f64) -> f64 {
        self.line_height()
    }

    pub fn emit(&self, x: f64, y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        let line_h = self.line_height();
        let measurer = self.style.measurer();
        let text_w = measurer.width_of_string(&self.text, self.style.font_size);
        let placed = PlacedRotatedText {
            x,
            y: y - line_h,
            width: text_w,
            height: line_h,
            text: self.text.clone(),
            angle: self.angle,
            line_height: line_h,
            style: self.style.clone(),
        };
        (vec![PlacedBox::RotatedText(Box::new(placed))], 0.0)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Absolute-positioned container for fixed page-relative placements.
/// Consumes zero flow height. Mirrors Ruby `Flowables::PositionedBlock`.
#[derive(Debug, Clone)]
pub struct PositionedBlock {
    pub children: Vec<Flowable>,
    pub top: f64,
    pub left: f64,
    pub width: f64,
    pub height_value: f64,
    pub style: TextStyle,
}

impl PositionedBlock {
    pub fn new(
        children: impl IntoIterator<Item = impl Into<Flowable>>,
        top: f64,
        left: f64,
        width: f64,
        height_value: f64,
    ) -> Self {
        Self {
            children: children.into_iter().map(Into::into).collect(),
            top,
            left,
            width,
            height_value,
            style: TextStyle::default(),
        }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn height_value(&self) -> f64 {
        self.height_value
    }

    pub fn height(&self, _width: f64) -> f64 {
        0.0
    }

    pub fn emit(&self, x: f64, y: f64, _region_width: f64) -> (Vec<PlacedBox>, f64) {
        // Ruby's page-top approximation: page_top = y + |y|.
        let page_top = y + y.abs();
        let block_y = page_top - self.top - self.height_value;
        let block_x = x + self.left;
        let mut boxes = Vec::new();
        let mut cursor = block_y + self.height_value;
        for child in &self.children {
            let (child_boxes, consumed) = child.emit(block_x, cursor, self.width);
            boxes.extend(child_boxes);
            cursor -= consumed;
        }
        (boxes, 0.0)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Two flowable columns side by side. Mirrors Ruby
/// `Flowables::TwoColumnBlock`.
#[derive(Debug, Clone)]
pub struct TwoColumnBlock {
    pub left_flowables: Vec<Flowable>,
    pub right_flowables: Vec<Flowable>,
    pub left_ratio: f64,
    pub style: TextStyle,
}

impl TwoColumnBlock {
    pub fn new(
        left_flowables: impl IntoIterator<Item = impl Into<Flowable>>,
        right_flowables: impl IntoIterator<Item = impl Into<Flowable>>,
    ) -> Self {
        Self {
            left_flowables: left_flowables.into_iter().map(Into::into).collect(),
            right_flowables: right_flowables.into_iter().map(Into::into).collect(),
            left_ratio: 0.5,
            style: TextStyle::default(),
        }
    }

    pub fn with_left_ratio(mut self, left_ratio: f64) -> Self {
        self.left_ratio = left_ratio;
        self
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    pub fn height(&self, width: f64) -> f64 {
        let left_w = width * self.left_ratio;
        let right_w = width * (1.0 - self.left_ratio);
        let left_h: f64 = self
            .left_flowables
            .iter()
            .map(|flowable| flowable.height(left_w))
            .sum();
        let right_h: f64 = self
            .right_flowables
            .iter()
            .map(|flowable| flowable.height(right_w))
            .sum();
        left_h.max(right_h)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let left_w = width * self.left_ratio;
        let right_w = width * (1.0 - self.left_ratio);
        let right_x = x + left_w;
        let mut boxes = Vec::new();

        let mut left_cursor = y;
        for flowable in &self.left_flowables {
            let (fboxes, consumed) = flowable.emit(x, left_cursor, left_w);
            boxes.extend(fboxes);
            left_cursor -= consumed;
        }

        let mut right_cursor = y;
        for flowable in &self.right_flowables {
            let (fboxes, consumed) = flowable.emit(right_x, right_cursor, right_w);
            boxes.extend(fboxes);
            right_cursor -= consumed;
        }

        let consumed = (y - left_cursor).max(y - right_cursor);
        (boxes, consumed)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// A heterogeneous flowable for the mixed-flowable paged engine.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Flowable {
    Text(TextFlowable),
    Heading(HeadingFlowable),
    Image(ImageFlowable),
    Spacer(Spacer),
    PageBreak(PageBreak),
    PageSequence(PageSequenceStart),
    FootnoteMarker(FootnoteMarkerFlowable),
    List(ListFlowable),
    Note(NoteFlowable),
    Group(GroupFlowable),
    Figure(FigureFlowable),
    RotatedText(RotatedText),
    PositionedBlock(PositionedBlock),
    TwoColumnBlock(TwoColumnBlock),
    Table(TableFlowable),
    TocLine(TocLineFlowable),
}

impl Flowable {
    /// Left/right horizontal margins carried by this flowable's style.
    /// Expands this flowable's top margin to at least `extra` (used when
    /// an XSL-FO block's own top margin collapses with a first block-level
    /// child instead of a leading inline fragment).
    pub fn collapse_space_before(&mut self, extra: f64) {
        if extra <= 0.0 {
            return;
        }
        match self {
            Flowable::Text(flowable) => {
                flowable.style.margin_top = flowable.style.margin_top.max(extra);
            }
            Flowable::Heading(heading) => {
                heading.style.margin_top = heading.style.margin_top.max(extra);
            }
            Flowable::Image(image) => image.style.margin_top = image.style.margin_top.max(extra),
            Flowable::Spacer(spacer) => spacer.space_before = spacer.space_before.max(extra),
            Flowable::List(list) => list.style.margin_top = list.style.margin_top.max(extra),
            Flowable::Note(note) => note.style.margin_top = note.style.margin_top.max(extra),
            Flowable::Group(group) => group.style.margin_top = group.style.margin_top.max(extra),
            Flowable::Figure(figure) => {
                figure.style.margin_top = figure.style.margin_top.max(extra);
            }
            Flowable::RotatedText(rotated) => {
                rotated.style.margin_top = rotated.style.margin_top.max(extra);
            }
            Flowable::PositionedBlock(block) => {
                block.style.margin_top = block.style.margin_top.max(extra);
            }
            Flowable::TwoColumnBlock(block) => {
                block.style.margin_top = block.style.margin_top.max(extra);
            }
            Flowable::Table(table) => table.style.margin_top = table.style.margin_top.max(extra),
            Flowable::TocLine(line) => line.style.margin_top = line.style.margin_top.max(extra),
            _ => {}
        }
    }

    /// Expands this flowable's bottom margin to at least `extra` (used when
    /// an XSL-FO block's own bottom margin collapses with a last
    /// block-level child instead of a trailing inline fragment).
    pub fn collapse_space_after(&mut self, extra: f64) {
        if extra <= 0.0 {
            return;
        }
        match self {
            Flowable::Text(flowable) => {
                flowable.style.margin_bottom = flowable.style.margin_bottom.max(extra);
            }
            Flowable::Heading(heading) => {
                heading.style.margin_bottom = heading.style.margin_bottom.max(extra);
            }
            Flowable::Image(image) => {
                image.style.margin_bottom = image.style.margin_bottom.max(extra);
            }
            Flowable::Spacer(spacer) => spacer.space_after = spacer.space_after.max(extra),
            Flowable::List(list) => list.style.margin_bottom = list.style.margin_bottom.max(extra),
            Flowable::Note(note) => note.style.margin_bottom = note.style.margin_bottom.max(extra),
            Flowable::Group(group) => {
                group.style.margin_bottom = group.style.margin_bottom.max(extra);
            }
            Flowable::Figure(figure) => {
                figure.style.margin_bottom = figure.style.margin_bottom.max(extra);
            }
            Flowable::RotatedText(rotated) => {
                rotated.style.margin_bottom = rotated.style.margin_bottom.max(extra);
            }
            Flowable::PositionedBlock(block) => {
                block.style.margin_bottom = block.style.margin_bottom.max(extra);
            }
            Flowable::TwoColumnBlock(block) => {
                block.style.margin_bottom = block.style.margin_bottom.max(extra);
            }
            Flowable::Table(table) => {
                table.style.margin_bottom = table.style.margin_bottom.max(extra);
            }
            Flowable::TocLine(line) => {
                line.style.margin_bottom = line.style.margin_bottom.max(extra)
            }
            _ => {}
        }
    }

    pub fn horizontal_margins(&self) -> (f64, f64) {
        match self {
            Flowable::Text(flowable) => (flowable.style.margin_left, flowable.style.margin_right),
            Flowable::Heading(heading) => {
                (heading.style().margin_left, heading.style().margin_right)
            }
            Flowable::Image(image) => (image.style.margin_left, image.style.margin_right),
            Flowable::List(list) => (list.style.margin_left, list.style.margin_right),
            Flowable::Note(note) => (note.style.margin_left, note.style.margin_right),
            Flowable::Group(group) => (group.style.margin_left, group.style.margin_right),
            Flowable::Figure(figure) => (figure.style.margin_left, figure.style.margin_right),
            Flowable::RotatedText(rotated) => {
                (rotated.style.margin_left, rotated.style.margin_right)
            }
            Flowable::TwoColumnBlock(block) => (block.style.margin_left, block.style.margin_right),
            Flowable::Table(table) => (table.style.margin_left, table.style.margin_right),
            _ => (0.0, 0.0),
        }
    }

    pub fn height(&self, width: f64) -> f64 {
        let (left, right) = self.horizontal_margins();
        let width = (width - left - right).max(0.0);
        match self {
            Flowable::Text(flowable) => flowable.height(width),
            Flowable::Heading(heading) => heading.height(width),
            Flowable::Image(image) => image.height(width),
            Flowable::Spacer(spacer) => spacer.height(width),
            Flowable::PageBreak(_) => 0.0,
            Flowable::PageSequence(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.height(width),
            Flowable::List(list) => list.height(width),
            Flowable::Note(note) => note.height(width),
            Flowable::Group(group) => group.height(width),
            Flowable::Figure(figure) => figure.height(width),
            Flowable::RotatedText(rotated) => rotated.height(width),
            Flowable::PositionedBlock(positioned) => positioned.height(width),
            Flowable::TwoColumnBlock(block) => block.height(width),
            Flowable::Table(table) => table.height(width),
            Flowable::TocLine(line) => line.height(width),
        }
    }

    pub fn space_before(&self) -> f64 {
        match self {
            Flowable::Text(flowable) => flowable.space_before(),
            Flowable::Heading(heading) => heading.space_before(),
            Flowable::Image(image) => image.space_before(),
            Flowable::Spacer(spacer) => spacer.space_before(),
            Flowable::PageBreak(_) => 0.0,
            Flowable::PageSequence(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.space_before(),
            Flowable::List(list) => list.space_before(),
            Flowable::Note(note) => note.space_before(),
            Flowable::Group(group) => group.space_before(),
            Flowable::Figure(figure) => figure.space_before(),
            Flowable::RotatedText(rotated) => rotated.space_before(),
            Flowable::PositionedBlock(positioned) => positioned.space_before(),
            Flowable::TwoColumnBlock(block) => block.space_before(),
            Flowable::Table(table) => table.space_before(),
            Flowable::TocLine(line) => line.space_before(),
        }
    }

    pub fn space_after(&self) -> f64 {
        match self {
            Flowable::Text(flowable) => flowable.space_after(),
            Flowable::Heading(heading) => heading.space_after(),
            Flowable::Image(image) => image.space_after(),
            Flowable::Spacer(spacer) => spacer.space_after(),
            Flowable::PageBreak(_) => 0.0,
            Flowable::PageSequence(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.space_after(),
            Flowable::List(list) => list.space_after(),
            Flowable::Note(note) => note.space_after(),
            Flowable::Group(group) => group.space_after(),
            Flowable::Figure(figure) => figure.space_after(),
            Flowable::RotatedText(rotated) => rotated.space_after(),
            Flowable::PositionedBlock(positioned) => positioned.space_after(),
            Flowable::TwoColumnBlock(block) => block.space_after(),
            Flowable::Table(table) => table.space_after(),
            Flowable::TocLine(line) => line.space_after(),
        }
    }

    pub fn page_break_after(&self) -> bool {
        match self {
            Flowable::PageBreak(_) => true,
            Flowable::Text(flowable) => flowable.style.page_break_after,
            Flowable::Heading(heading) => heading.style().page_break_after,
            Flowable::FootnoteMarker(marker) => marker.style.page_break_after,
            Flowable::List(list) => list.style.page_break_after,
            Flowable::Note(note) => note.style.page_break_after,
            Flowable::Group(group) => group.style.page_break_after,
            Flowable::Figure(figure) => figure.style.page_break_after,
            Flowable::RotatedText(rotated) => rotated.style.page_break_after,
            Flowable::PositionedBlock(positioned) => positioned.style.page_break_after,
            Flowable::TwoColumnBlock(block) => block.style.page_break_after,
            Flowable::Table(table) => table.style.page_break_after,
            Flowable::TocLine(line) => line.style.page_break_after,
            Flowable::Image(image) => image.style.page_break_after,
            Flowable::Spacer(_) | Flowable::PageSequence(_) => false,
        }
    }

    pub fn page_break_before(&self) -> bool {
        match self {
            Flowable::Text(flowable) => flowable.style.page_break_before,
            Flowable::Heading(heading) => heading.style().page_break_before,
            Flowable::FootnoteMarker(marker) => marker.style.page_break_before,
            Flowable::List(list) => list.style.page_break_before,
            Flowable::Note(note) => note.style.page_break_before,
            Flowable::Group(group) => group.style.page_break_before,
            Flowable::Figure(figure) => figure.style.page_break_before,
            Flowable::RotatedText(rotated) => rotated.style.page_break_before,
            Flowable::PositionedBlock(positioned) => positioned.style.page_break_before,
            Flowable::TwoColumnBlock(block) => block.style.page_break_before,
            Flowable::Table(table) => table.style.page_break_before,
            Flowable::TocLine(line) => line.style.page_break_before,
            Flowable::Image(image) => image.style.page_break_before,
            Flowable::Spacer(_) | Flowable::PageBreak(_) => false,
            Flowable::PageSequence(_) => false,
        }
    }

    /// The flowable's named page (`page: <name>`), when it requests a
    /// named page master.
    pub fn named_page(&self) -> Option<&str> {
        let style = match self {
            Flowable::Text(flowable) => &flowable.style,
            Flowable::Heading(heading) => heading.style(),
            Flowable::FootnoteMarker(marker) => &marker.style,
            Flowable::List(list) => &list.style,
            Flowable::Note(note) => &note.style,
            Flowable::Group(group) => &group.style,
            Flowable::Figure(figure) => &figure.style,
            Flowable::RotatedText(rotated) => &rotated.style,
            Flowable::PositionedBlock(positioned) => &positioned.style,
            Flowable::TwoColumnBlock(block) => &block.style,
            Flowable::Table(table) => &table.style,
            Flowable::TocLine(line) => &line.style,
            Flowable::Image(image) => &image.style,
            Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => {
                return None
            }
        };
        style.page.as_deref()
    }

    /// The flowable's running element name (`position: running(<name>)`),
    /// when the flowable is lifted out of flow into a running header or
    /// footer.
    pub fn running_element(&self) -> Option<&str> {
        let style = match self {
            Flowable::Text(flowable) => &flowable.style,
            Flowable::Heading(heading) => heading.style(),
            Flowable::FootnoteMarker(marker) => &marker.style,
            Flowable::List(list) => &list.style,
            Flowable::Note(note) => &note.style,
            Flowable::Group(group) => &group.style,
            Flowable::Figure(figure) => &figure.style,
            Flowable::RotatedText(rotated) => &rotated.style,
            Flowable::PositionedBlock(positioned) => &positioned.style,
            Flowable::TwoColumnBlock(block) => &block.style,
            Flowable::Table(table) => &table.style,
            Flowable::TocLine(line) => &line.style,
            Flowable::Image(image) => &image.style,
            Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => {
                return None
            }
        };
        style.running.as_deref()
    }

    /// Clone with the flowable's leading margin (`space_before`) cleared.
    pub fn without_space_before(&self) -> Flowable {
        match self {
            Flowable::Text(flowable) => {
                let mut flowable = flowable.clone();
                flowable.style.margin_top = 0.0;
                Flowable::Text(flowable)
            }
            Flowable::Heading(heading) => Flowable::Heading(heading.without_space_before()),
            Flowable::List(list) => {
                let mut list = list.clone();
                list.style.margin_top = 0.0;
                Flowable::List(list)
            }
            Flowable::Note(note) => {
                let mut note = note.clone();
                note.style.margin_top = 0.0;
                Flowable::Note(note)
            }
            Flowable::Table(table) => {
                let mut table = table.clone();
                table.style.margin_top = 0.0;
                Flowable::Table(table)
            }
            Flowable::Image(image) => {
                let mut image = image.clone();
                image.style.margin_top = 0.0;
                Flowable::Image(image)
            }
            Flowable::Figure(figure) => {
                let mut figure = figure.clone();
                figure.style.margin_top = 0.0;
                Flowable::Figure(figure)
            }
            Flowable::TocLine(line) => {
                let mut line = line.clone();
                line.style.margin_top = 0.0;
                Flowable::TocLine(line)
            }
            Flowable::Group(group) => {
                let mut group = group.clone();
                group.style.margin_top = 0.0;
                if let Some(first) = group.parts.first_mut() {
                    *first = first.without_space_before();
                }
                Flowable::Group(group)
            }
            other => other.clone(),
        }
    }

    pub fn splittable(&self) -> bool {
        match self {
            Flowable::Text(flowable) => flowable.splittable(),
            Flowable::Heading(_) => true,
            Flowable::Image(image) => image.splittable(),
            Flowable::Spacer(spacer) => spacer.splittable(),
            Flowable::PageBreak(page_break) => page_break.splittable(),
            Flowable::PageSequence(sequence) => sequence.splittable(),
            Flowable::FootnoteMarker(marker) => marker.splittable(),
            Flowable::List(list) => list.splittable(),
            Flowable::Note(note) => note.splittable(),
            Flowable::Group(group) => group.splittable(),
            Flowable::Figure(figure) => figure.splittable(),
            Flowable::RotatedText(rotated) => rotated.splittable(),
            Flowable::PositionedBlock(positioned) => positioned.splittable(),
            Flowable::TwoColumnBlock(block) => block.splittable(),
            Flowable::Table(table) => table.splittable(),
            Flowable::TocLine(line) => line.splittable(),
        }
    }

    /// Keep-together: move the whole flowable to the next page when it does
    /// not fit the remainder but does fit a full page.
    pub fn keep_together(&self) -> bool {
        match self {
            Flowable::Text(flowable) => flowable.style.keep_together,
            Flowable::Heading(heading) => heading.style().keep_together,
            Flowable::FootnoteMarker(marker) => marker.style.keep_together,
            Flowable::List(list) => list.style.keep_together,
            Flowable::Note(note) => note.style.keep_together,
            Flowable::Group(group) => group.keep_together || group.style.keep_together,
            Flowable::Figure(figure) => figure.keep_together || figure.style.keep_together,
            Flowable::RotatedText(rotated) => rotated.style.keep_together,
            Flowable::PositionedBlock(positioned) => positioned.style.keep_together,
            Flowable::TwoColumnBlock(block) => block.style.keep_together,
            Flowable::Table(table) => table.style.keep_together,
            Flowable::TocLine(line) => line.style.keep_together,
            Flowable::Image(image) => image.style.keep_together,
            Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => false,
        }
    }

    /// Keep-with-next: stay on the same page as the following flowable.
    pub fn keep_with_next(&self) -> bool {
        match self {
            Flowable::Text(flowable) => flowable.style.keep_with_next,
            Flowable::Heading(heading) => heading.style().keep_with_next,
            Flowable::FootnoteMarker(marker) => marker.style.keep_with_next,
            Flowable::List(list) => list.style.keep_with_next,
            Flowable::Note(note) => note.style.keep_with_next,
            Flowable::Group(group) => group.style.keep_with_next,
            Flowable::Figure(figure) => figure.style.keep_with_next,
            Flowable::RotatedText(rotated) => rotated.style.keep_with_next,
            Flowable::PositionedBlock(positioned) => positioned.style.keep_with_next,
            Flowable::TwoColumnBlock(block) => block.style.keep_with_next,
            Flowable::Table(table) => table.style.keep_with_next,
            Flowable::TocLine(line) => line.style.keep_with_next,
            Flowable::Image(image) => image.style.keep_with_next,
            Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => false,
        }
    }

    /// Height that must stay on the same page as a preceding
    /// keep-with-next flowable: the first line for text/headings, the
    /// first item for lists, the caption+header+first welded group for
    /// tables, and the whole flowable otherwise.
    pub fn min_keep_height(&self, width: f64) -> f64 {
        let (left, right) = self.horizontal_margins();
        let inner_width = (width - left - right).max(0.0);
        match self {
            Flowable::Text(text) => text.min_keep_height(inner_width),
            Flowable::Heading(heading) => heading.text().min_keep_height(inner_width),
            Flowable::List(list) => list.min_keep_height(inner_width),
            Flowable::Note(note) => note.min_keep_height(inner_width),
            Flowable::Table(table) => table.min_keep_height(inner_width),
            _ => self.height(width),
        }
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        let (left, right) = self.horizontal_margins();
        let x = x + left;
        let width = (width - left - right).max(0.0);
        match self {
            Flowable::Text(flowable) => {
                let (block, consumed) = flowable.emit(x, y, width);
                (block.map(PlacedBox::Text).into_iter().collect(), consumed)
            }
            Flowable::Heading(heading) => {
                let (block, consumed) = heading.emit(x, y, width);
                (block.map(PlacedBox::Text).into_iter().collect(), consumed)
            }
            Flowable::Image(image) => image.emit(x, y, width),
            Flowable::Spacer(spacer) => spacer.emit(x, y, width),
            Flowable::PageBreak(page_break) => page_break.emit(x, y, width),
            Flowable::PageSequence(sequence) => sequence.emit(x, y, width),
            Flowable::FootnoteMarker(marker) => marker.emit(x, y, width),
            Flowable::List(list) => list.emit(x, y, width),
            Flowable::Note(note) => note.emit(x, y, width),
            Flowable::Group(group) => group.emit(x, y, width),
            Flowable::Figure(figure) => figure.emit(x, y, width),
            Flowable::RotatedText(rotated) => rotated.emit(x, y, width),
            Flowable::PositionedBlock(positioned) => positioned.emit(x, y, width),
            Flowable::TwoColumnBlock(block) => block.emit(x, y, width),
            Flowable::Table(table) => table.emit(x, y, width),
            Flowable::TocLine(line) => line.emit(x, y, width),
        }
    }

    pub fn split(&self, width: f64, remaining_height: f64) -> (Option<Flowable>, Option<Flowable>) {
        let (left, right) = self.horizontal_margins();
        let width = (width - left - right).max(0.0);
        match self {
            Flowable::Text(flowable) => {
                let (head, tail) = flowable.split(width, remaining_height);
                (head.map(Flowable::Text), tail.map(Flowable::Text))
            }
            Flowable::Heading(heading) => {
                let (head, tail) = heading.text().split(width, remaining_height);
                (head.map(Flowable::Text), tail.map(Flowable::Text))
            }
            Flowable::Spacer(spacer) => {
                let (head, tail) = spacer.split(width, remaining_height);
                (head.map(Flowable::Spacer), tail.map(Flowable::Spacer))
            }
            Flowable::List(list) => {
                let (head, tail) = list.split(width, remaining_height);
                (head.map(Flowable::List), tail.map(Flowable::List))
            }
            Flowable::Note(note) => {
                let (head, tail) = note.split(width, remaining_height);
                (head.map(Flowable::Note), tail.map(Flowable::Note))
            }
            Flowable::Group(group) => {
                let (head, tail) = group.split(width, remaining_height);
                (head.map(Flowable::Group), tail.map(Flowable::Group))
            }
            Flowable::Figure(figure) => {
                let (head, tail) = figure.split(width, remaining_height);
                (head.map(Flowable::Figure), tail.map(Flowable::Figure))
            }
            Flowable::Table(table) => {
                let (head, tail) = table.split(width, remaining_height);
                (head.map(Flowable::Table), tail.map(Flowable::Table))
            }
            Flowable::Image(_)
            | Flowable::PageBreak(_)
            | Flowable::PageSequence(_)
            | Flowable::FootnoteMarker(_)
            | Flowable::RotatedText(_)
            | Flowable::PositionedBlock(_)
            | Flowable::TwoColumnBlock(_)
            | Flowable::TocLine(_) => (Some(self.clone()), None),
        }
    }
}

impl From<TextFlowable> for Flowable {
    fn from(flowable: TextFlowable) -> Self {
        Flowable::Text(flowable)
    }
}

impl From<HeadingFlowable> for Flowable {
    fn from(flowable: HeadingFlowable) -> Self {
        Flowable::Heading(flowable)
    }
}

impl From<ImageFlowable> for Flowable {
    fn from(flowable: ImageFlowable) -> Self {
        Flowable::Image(flowable)
    }
}

impl From<Spacer> for Flowable {
    fn from(flowable: Spacer) -> Self {
        Flowable::Spacer(flowable)
    }
}

impl From<PageBreak> for Flowable {
    fn from(flowable: PageBreak) -> Self {
        Flowable::PageBreak(flowable)
    }
}

impl From<PageSequenceStart> for Flowable {
    fn from(flowable: PageSequenceStart) -> Self {
        Flowable::PageSequence(flowable)
    }
}

impl From<FootnoteMarkerFlowable> for Flowable {
    fn from(flowable: FootnoteMarkerFlowable) -> Self {
        Flowable::FootnoteMarker(flowable)
    }
}

impl From<ListFlowable> for Flowable {
    fn from(flowable: ListFlowable) -> Self {
        Flowable::List(flowable)
    }
}

impl From<NoteFlowable> for Flowable {
    fn from(flowable: NoteFlowable) -> Self {
        Flowable::Note(flowable)
    }
}

impl From<GroupFlowable> for Flowable {
    fn from(flowable: GroupFlowable) -> Self {
        Flowable::Group(flowable)
    }
}

impl From<FigureFlowable> for Flowable {
    fn from(flowable: FigureFlowable) -> Self {
        Flowable::Figure(flowable)
    }
}

impl From<RotatedText> for Flowable {
    fn from(flowable: RotatedText) -> Self {
        Flowable::RotatedText(flowable)
    }
}

impl From<PositionedBlock> for Flowable {
    fn from(flowable: PositionedBlock) -> Self {
        Flowable::PositionedBlock(flowable)
    }
}

impl From<TwoColumnBlock> for Flowable {
    fn from(flowable: TwoColumnBlock) -> Self {
        Flowable::TwoColumnBlock(flowable)
    }
}

impl From<TableFlowable> for Flowable {
    fn from(flowable: TableFlowable) -> Self {
        Flowable::Table(flowable)
    }
}

impl From<TocLineFlowable> for Flowable {
    fn from(flowable: TocLineFlowable) -> Self {
        Flowable::TocLine(flowable)
    }
}

impl Flowable {
    /// Applies a page's character grid to every text style this flowable
    /// carries. The grid's `line_pitch` becomes the effective line height
    /// of gridded text so baselines land on the grid's lines; non-grid
    /// layouts are unchanged.
    pub fn apply_character_grid(&mut self, grid: crate::common::CharacterGrid) {
        if !grid.line_pitch.is_finite() || grid.line_pitch <= 0.0 {
            return;
        }
        match self {
            Flowable::Text(text) => apply_line_pitch(&mut text.style, grid.line_pitch),
            Flowable::Heading(heading) => {
                apply_line_pitch(&mut heading.style, grid.line_pitch);
                apply_line_pitch(&mut heading.text.style, grid.line_pitch);
            }
            Flowable::Image(image) => apply_line_pitch(&mut image.style, grid.line_pitch),
            Flowable::Spacer(_) | Flowable::PageBreak(_) | Flowable::PageSequence(_) => {}
            Flowable::FootnoteMarker(marker) => {
                apply_line_pitch(&mut marker.style, grid.line_pitch);
            }
            Flowable::List(list) => {
                apply_line_pitch(&mut list.style, grid.line_pitch);
                for item in &mut list.items {
                    if let ListMarker::Flowable(marker) = &mut item.marker {
                        marker.apply_character_grid(grid);
                    }
                    for body in &mut item.body {
                        body.apply_character_grid(grid);
                    }
                }
            }
            Flowable::Note(note) => note.apply_character_grid(grid),
            Flowable::Group(group) => {
                apply_line_pitch(&mut group.style, grid.line_pitch);
                for part in &mut group.parts {
                    part.apply_character_grid(grid);
                }
            }
            Flowable::Figure(figure) => {
                apply_line_pitch(&mut figure.style, grid.line_pitch);
                for part in &mut figure.parts {
                    part.apply_character_grid(grid);
                }
            }
            Flowable::RotatedText(rotated) => {
                apply_line_pitch(&mut rotated.style, grid.line_pitch);
            }
            Flowable::PositionedBlock(block) => {
                apply_line_pitch(&mut block.style, grid.line_pitch);
                for child in &mut block.children {
                    child.apply_character_grid(grid);
                }
            }
            Flowable::TwoColumnBlock(block) => {
                apply_line_pitch(&mut block.style, grid.line_pitch);
                for flowable in &mut block.left_flowables {
                    flowable.apply_character_grid(grid);
                }
                for flowable in &mut block.right_flowables {
                    flowable.apply_character_grid(grid);
                }
            }
            Flowable::Table(table) => {
                apply_line_pitch(&mut table.style, grid.line_pitch);
                if let Some(caption_style) = &mut table.caption_style {
                    apply_line_pitch(caption_style, grid.line_pitch);
                }
            }
            Flowable::TocLine(line) => {
                apply_line_pitch(&mut line.style, grid.line_pitch);
            }
        }
    }
}

fn apply_line_pitch(style: &mut TextStyle, line_pitch: f64) {
    style.line_pitch = Some(line_pitch);
}

impl NoteFlowable {
    fn apply_character_grid(&mut self, grid: crate::common::CharacterGrid) {
        if !grid.line_pitch.is_finite() || grid.line_pitch <= 0.0 {
            return;
        }
        apply_line_pitch(&mut self.style, grid.line_pitch);
        if let Some(label_style) = &mut self.label_style {
            apply_line_pitch(label_style, grid.line_pitch);
        }
        for flowable in &mut self.body {
            flowable.apply_character_grid(grid);
        }
        self.rebuild();
    }
}
