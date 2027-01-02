//! Paragraph line breaking: first-fit greedy breaker mirroring the Ruby
//! `Arrolio::TextLayout::Greedy` / `BreakOpportunity` / `Line`.

use std::sync::Arc;

use crate::common::Alignment;
use crate::fontmetrics::GlyphMeasurer;
use crate::hyphenation::{self, Hyphenator};
use crate::psm::Orientation;

mod bidi;
pub mod cjk;
pub mod kinsoku;
pub mod knuth_plass;
pub mod vertical;

pub use bidi::RunDirection;
pub use kinsoku::{line_end_prohibited, line_start_prohibited};

/// Measures inline-axis advances for line breaking. Horizontal layout
/// uses [`HorizontalMeasure`]; vertical layout supplies its own
/// implementation that reads vertical metrics and per-run vertical
/// orientation.
pub(crate) trait InlineMeasure {
    /// Width of `text`, a slice of `run`, excluding word spacing.
    fn text_width(&self, measurer: &GlyphMeasurer, run: &ParagraphRun, text: &str) -> f64;

    /// Width of one character of `run` for the line-break opportunity
    /// accumulation. Measured with the run's own font measurer and scaled
    /// font size, matching how placed runs are measured.
    fn char_break_width(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        character: char,
    ) -> f64 {
        let mut buffer = [0u8; 4];
        let text = character.encode_utf8(&mut buffer);
        measurer.width_of_run(
            text,
            run.font_size * run.font_size_scale,
            run.character_spacing,
            0.0,
        )
    }

    /// Base inline advance of one character of `run` (independent of
    /// character/word spacing and CJK adjustments), used to price
    /// punctuation compression.
    fn char_base_advance(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        character: char,
    ) -> f64 {
        measurer.advance_width(character, run.font_size * run.font_size_scale)
    }

    /// Pair kerning adjustment in points between `left` and `right` when
    /// the run has font kerning enabled; `0.0` otherwise. The default
    /// applies the font's OpenType `kern` / legacy `kern` pair through
    /// [`GlyphMeasurer::kern`]; vertical measurement overrides it to
    /// kern rotated runs only (upright glyphs do not kern along a column).
    fn pair_kerning(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        left: char,
        right: char,
    ) -> f64 {
        if run.font_kerning {
            measurer.kern(left, right, run.font_size * run.font_size_scale)
        } else {
            0.0
        }
    }

    /// Whether Han–Latin automatic spacing (中西文間隔) is applied.
    fn text_autospace(&self) -> bool {
        false
    }

    /// Applies CJK typographic adjustments to a character's base advance:
    /// adjacent-mark punctuation compression (halving the advance of a
    /// closing/full-stop mark followed by another full-width punctuation
    /// mark), the Han–Latin automatic spacing gap and pair kerning when
    /// enabled.
    fn adjust_char_width(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        character: char,
        next: Option<char>,
        base: f64,
    ) -> f64 {
        let mut width = base;
        if let Some(next_char) = next {
            if cjk::compresses_adjacent(character, next_char) {
                width -= 0.5 * base;
            }
            if self.text_autospace() && cjk::autospace_between(character, next_char) {
                width += cjk::AUTOSPACE_EM * run.font_size * run.font_size_scale;
            }
            width += self.pair_kerning(measurer, run, character, next_char);
        }
        width
    }

    /// Width of `text` including CJK typographic adjustments internal to
    /// the slice and, for its last character, toward `next`.
    fn measured_text_width(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        text: &str,
        next: Option<char>,
    ) -> f64 {
        let base = self.text_width(measurer, run, text);
        base + self.text_adjustments(measurer, run, text, next)
    }

    /// CJK typographic adjustments for `text`: adjacent-mark compression
    /// and Han–Latin autospacing between characters inside the slice,
    /// plus the pair between the last character and `next`.
    fn text_adjustments(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        text: &str,
        next: Option<char>,
    ) -> f64 {
        let chars: Vec<char> = text.chars().collect();
        let mut adjustment = 0.0;
        let gap = cjk::AUTOSPACE_EM * run.font_size * run.font_size_scale;
        for (index, &character) in chars.iter().enumerate() {
            let following = if index + 1 < chars.len() {
                Some(chars[index + 1])
            } else {
                next
            };
            let Some(next_char) = following else {
                continue;
            };
            if cjk::compresses_adjacent(character, next_char) {
                adjustment -= 0.5 * self.char_base_advance(measurer, run, character);
            }
            if self.text_autospace() && cjk::autospace_between(character, next_char) {
                adjustment += gap;
            }
            adjustment += self.pair_kerning(measurer, run, character, next_char);
        }
        adjustment
    }

    /// Width of `text` including the run's word spacing and CJK
    /// typographic adjustments.
    fn run_width(&self, measurer: &GlyphMeasurer, run: &ParagraphRun, text: &str) -> f64 {
        self.measured_run_width(measurer, run, text, None)
    }

    /// Width of `text` including the run's word spacing, CJK typographic
    /// adjustments internal to the text and the pair adjustment toward
    /// the character `next` that follows it.
    fn measured_run_width(
        &self,
        measurer: &GlyphMeasurer,
        run: &ParagraphRun,
        text: &str,
        next: Option<char>,
    ) -> f64 {
        let base = self.measured_text_width(measurer, run, text, next);
        let words = text
            .chars()
            .filter(|character| *character == ' ' || *character == '\u{a0}')
            .count() as f64;
        base + run.word_spacing * words
    }
}

/// Default horizontal inline measurement.
pub(crate) struct HorizontalMeasure {
    text_autospace: bool,
}

impl HorizontalMeasure {
    pub(crate) fn new(text_autospace: bool) -> Self {
        Self { text_autospace }
    }
}

impl Default for HorizontalMeasure {
    fn default() -> Self {
        Self::new(false)
    }
}

impl InlineMeasure for HorizontalMeasure {
    fn text_width(&self, measurer: &GlyphMeasurer, run: &ParagraphRun, text: &str) -> f64 {
        measurer.width_of_run(
            text,
            run.font_size * run.font_size_scale,
            run.character_spacing,
            0.0,
        )
    }

    fn text_autospace(&self) -> bool {
        self.text_autospace
    }
}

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
    /// True when the run belongs to an XSL-FO inline with
    /// `keep-together.within-line="always"`: the line breaker must not
    /// break inside it (and between adjacent runs that share the flag).
    pub no_break: bool,
    /// True when this run was produced by an `fo:leader` (dots pattern).
    /// FOP places leader baseline boxes at the line bottom, which affects
    /// line height when the paragraph font has an anomalous positive
    /// descender; line layout uses this flag to mirror that behaviour.
    pub is_leader: bool,
    pub font: Option<String>,
    /// Font fallback chain for this run: font names tried per character
    /// when `font` (or the paragraph font) has no glyph for it. Empty
    /// means no fallback chain.
    pub font_fallbacks: Vec<String>,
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
    /// Resolved vertical-writing orientation of the run. `None` on input
    /// means the run has not been through vertical segmentation; vertical
    /// layout sets `Some` on every placed run so the line breakers keep
    /// upright and rotated runs distinct and the PSM emitter can recover
    /// each placed run's orientation.
    pub vertical_orientation: Option<Orientation>,
    /// True when the run is a tate-chu-yoko group: a 2–4 character
    /// ASCII digit (or, under `text-combine-upright: all`, alphanumeric)
    /// run laid out upright in a single em cell. Vertical segmentation
    /// isolates the group into its own run and sets this flag; PSM
    /// emission records the group in the run style.
    pub tate_chu_yoko: bool,
    /// Whether horizontal pair kerning is enabled for this run (OpenType
    /// `kern` feature / legacy `kern` table). Off by default.
    pub font_kerning: bool,
    /// Whether dictionary hyphenation is enabled for this run. Off by
    /// default; breaks are added only when a [`Hyphenator`] is attached
    /// or `hyphenation_lang` resolves in the global registry.
    pub hyphenate: bool,
    /// Language tag selecting a registered hyphenation pattern set
    /// (see [`crate::hyphenation::hyphenator`]).
    pub hyphenation_lang: Option<String>,
    /// Explicit hyphenator attached to the run (takes precedence over
    /// `hyphenation_lang`).
    pub hyphenator: Option<Arc<Hyphenator>>,
}

impl ParagraphRun {
    pub fn plain(text: impl Into<String>, font_size: f64) -> Self {
        Self {
            text: text.into(),
            no_break: false,
            is_leader: false,
            font: None,
            font_fallbacks: Vec::new(),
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
            vertical_orientation: None,
            tate_chu_yoko: false,
            font_kerning: false,
            hyphenate: false,
            hyphenation_lang: None,
            hyphenator: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    Start,
    Soft,
    /// Optional dictionary hyphenation break: breaking here inserts a
    /// hyphen at the end of the preceding line.
    Hyphen,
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
    let primary = run.font.as_deref().unwrap_or(fallback.font_name());
    if !run.font_fallbacks.is_empty() {
        return GlyphMeasurer::new_with_fallbacks(primary, &run.font_fallbacks);
    }
    match &run.font {
        Some(name) if name != fallback.font_name() => GlyphMeasurer::new(name),
        _ => fallback.clone(),
    }
}

/// UAX #14 line-break opportunities in `text` as character offsets of the
/// first character after each allowed break, filtered by kinsoku shori
/// (no break before a line-start-prohibited character and none after a
/// line-end-prohibited character; breaks are only removed, never added).
/// Mandatory breaks (newline) and the end-of-text break are excluded:
/// callers represent those explicitly.
pub(crate) fn uax14_break_cuts(text: &str) -> Vec<usize> {
    let char_starts: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    let char_count = char_starts.len();
    let chars: Vec<char> = text.chars().collect();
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
        if !kinsoku::break_allowed(&chars, cut) {
            continue;
        }
        if cuts.last().copied() != Some(cut) {
            cuts.push(cut);
        }
    }
    cuts
}

/// The hyphenator for `run`: an attached [`Hyphenator`] wins, otherwise
/// the run's `hyphenation_lang` is looked up in the global registry.
/// Returns `None` when hyphenation is disabled or unresolved.
pub(crate) fn run_hyphenator(run: &ParagraphRun) -> Option<Arc<Hyphenator>> {
    if !run.hyphenate {
        return None;
    }
    if let Some(hyphenator) = &run.hyphenator {
        return Some(hyphenator.clone());
    }
    run.hyphenation_lang
        .as_deref()
        .and_then(hyphenation::hyphenator)
}

/// Allowed hyphenation cuts inside every ASCII alphabetic word of `text`,
/// as character offsets relative to `text`.
pub(crate) fn hyphenation_cuts(text: &str, hyphenator: &Hyphenator) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let mut cuts = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if !chars[index].is_ascii_alphabetic() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && chars[index].is_ascii_alphabetic() {
            index += 1;
        }
        let word: String = chars[start..index].iter().collect();
        for boundary in hyphenator.hyphenate(&word) {
            let cut = start + boundary;
            if cut > start && cut < index && !cuts.contains(&cut) {
                cuts.push(cut);
            }
        }
    }
    cuts
}

/// All candidate break positions in the run sequence, following Unicode
/// UAX #14 (CJK ideographs break between each other; kinsoku opening and
/// closing punctuation stays attached) plus explicit forced breaks at
/// newlines. The candidates are further filtered by
/// [`kinsoku::line_start_prohibited`] / [`kinsoku::line_end_prohibited`]
/// (no break before a closing mark, none after an opening mark).
/// Runs with hyphenation enabled add [`BreakKind::Hyphen`] candidates at
/// dictionary hyphenation points inside ASCII alphabetic words; without
/// hyphenation only the explicit break opportunities encoded in the text
/// (U+00AD soft hyphen, hyphen/em-dash breaks from UAX #14) are present.
pub fn break_opportunities(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
) -> Vec<BreakOpportunity> {
    break_opportunities_with_measure(runs, measurer, &HorizontalMeasure::default())
}

/// The character immediately after `(run_index, char_offset)` in the
/// paragraph's run sequence (crossing into following runs).
pub(crate) fn next_char_in_runs(
    runs: &[ParagraphRun],
    run_index: usize,
    char_offset: usize,
) -> Option<char> {
    let mut current_run = run_index;
    let mut offset = char_offset;
    while current_run < runs.len() {
        if let Some(run) = runs.get(current_run) {
            if let Some(character) = run.text.chars().nth(offset) {
                return Some(character);
            }
        }
        current_run += 1;
        offset = 0;
    }
    None
}

/// Flattened paragraph break scan: the break opportunities plus the
/// per-character measurement needed to apply CJK typographic line-end
/// rules (boundary pair adjustments and line-end punctuation
/// compression).
pub(crate) struct BreakScan {
    pub(crate) opportunities: Vec<BreakOpportunity>,
    pub(crate) cuts: Vec<usize>,
    /// Hyphen advance contributed when a line ends at the corresponding
    /// opportunity (zero except at [`BreakKind::Hyphen`] opportunities).
    pub(crate) hyphen_widths: Vec<f64>,
    chars: Vec<char>,
    widths: Vec<f64>,
    base_widths: Vec<f64>,
    width_before: Vec<f64>,
}

impl BreakScan {
    /// Width of the line spanning character cuts `[start_cut, end_cut)`:
    /// the cumulative prefix width plus any trailing hyphen advance minus
    /// the pair adjustment that straddles the end boundary (it belongs to
    /// the next line) and the line-end punctuation compression of the
    /// last character.
    pub(crate) fn line_width_with_hyphen(
        &self,
        start_cut: usize,
        end_cut: usize,
        hyphen_width: f64,
    ) -> f64 {
        if end_cut <= start_cut {
            return 0.0;
        }
        let raw = self.width_before[end_cut] - self.width_before[start_cut] + hyphen_width;
        raw - self.boundary_pair_adjustment(end_cut) - self.line_end_compression(end_cut)
    }

    /// Pair adjustment (compression or autospace) attributed to the last
    /// character of the line toward the first character after it. It is
    /// included in the cumulative widths but does not belong to the
    /// line that breaks before that character.
    fn boundary_pair_adjustment(&self, cut: usize) -> f64 {
        if cut == 0 || cut >= self.chars.len() || cut > self.widths.len() {
            return 0.0;
        }
        self.widths[cut - 1] - self.base_widths[cut - 1]
    }

    fn line_end_compression(&self, cut: usize) -> f64 {
        if cut == 0 || cut > self.chars.len() {
            return 0.0;
        }
        let last = self.chars[cut - 1];
        if cjk::is_line_end_compressible(last) {
            0.5 * self.base_widths[cut - 1]
        } else {
            0.0
        }
    }
}

fn scan_breaks(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
) -> BreakScan {
    let run_measurers: Vec<GlyphMeasurer> =
        runs.iter().map(|run| measurer_for(run, measurer)).collect();
    let mut text = String::new();
    let mut chars: Vec<char> = Vec::new();
    let mut owners: Vec<(usize, usize)> = Vec::new();
    let mut run_starts: Vec<usize> = Vec::with_capacity(runs.len());
    for (run_index, run) in runs.iter().enumerate() {
        run_starts.push(chars.len());
        for (char_offset, character) in run.text.chars().enumerate() {
            text.push(character);
            chars.push(character);
            owners.push((run_index, char_offset));
        }
    }
    let mut widths: Vec<f64> = Vec::with_capacity(chars.len());
    let mut base_widths: Vec<f64> = Vec::with_capacity(chars.len());
    for (global_index, &character) in chars.iter().enumerate() {
        let (run_index, _) = owners[global_index];
        let run = &runs[run_index];
        if character == '\n' || character == '\u{2028}' || character == '\u{200b}' {
            widths.push(0.0);
            base_widths.push(0.0);
            continue;
        }
        let run_measurer = &run_measurers[run_index];
        let base = measure.char_break_width(run_measurer, run, character);
        let next = chars.get(global_index + 1).copied();
        widths.push(measure.adjust_char_width(run_measurer, run, character, next, base));
        base_widths.push(base);
    }
    // `width_before[i]` is the cumulative width of characters with global
    // index `< i`. Newlines and zero width spaces contribute no width,
    // matching the legacy breaker.
    let mut width_before = Vec::with_capacity(chars.len() + 1);
    width_before.push(0.0);
    let mut cumulative = 0.0;
    for width in &widths {
        cumulative += *width;
        width_before.push(cumulative);
    }

    // Break points inside (or between adjacent runs of) an inline with
    // `keep-together.within-line="always"` are suppressed; a cut at the
    // very start of a no-break run is allowed when the preceding run is
    // not itself no-break, and a cut at the very end of the last no-break
    // run is allowed because the next owner is not no-break.
    let suppressed_by_no_break = |cut: usize| -> bool {
        let Some(&(run_index, _)) = owners.get(cut) else {
            return false;
        };
        let run = &runs[run_index];
        let run_start = run_starts[run_index];
        if run.no_break && cut > run_start {
            return true;
        }
        if run.no_break && cut == run_start {
            if let Some(&(prev_run, _)) = cut.checked_sub(1).and_then(|i| owners.get(i)) {
                if runs[prev_run].no_break {
                    return true;
                }
            }
        }
        false
    };
    let mut pending: Vec<(usize, u8, f64, BreakOpportunity)> = Vec::new();
    for cut in uax14_break_cuts(&text) {
        if suppressed_by_no_break(cut) {
            continue;
        }
        if let Some(&(run_index, char_offset)) = owners.get(cut) {
            pending.push((
                cut,
                0,
                0.0,
                BreakOpportunity {
                    run_index,
                    char_offset,
                    width_before: width_before[cut],
                    kind: BreakKind::Soft,
                },
            ));
        }
    }
    for (run_index, run) in runs.iter().enumerate() {
        if run.no_break {
            continue;
        }
        let Some(hyphenator) = run_hyphenator(run) else {
            continue;
        };
        let run_start = run_starts[run_index];
        let run_measurer = measurer_for(run, measurer);
        let hyphen_width = measure.measured_text_width(&run_measurer, run, "-", None);
        for local_cut in hyphenation_cuts(&run.text, &hyphenator) {
            let cut = run_start + local_cut;
            if let Some(&(owner_run, char_offset)) = owners.get(cut) {
                pending.push((
                    cut,
                    0,
                    hyphen_width,
                    BreakOpportunity {
                        run_index: owner_run,
                        char_offset,
                        width_before: width_before[cut] + hyphen_width,
                        kind: BreakKind::Hyphen,
                    },
                ));
            }
        }
    }
    for (global_index, &character) in chars.iter().enumerate() {
        if character == '\n' || character == '\u{2028}' {
            if let Some(&(run_index, char_offset)) = owners.get(global_index) {
                pending.push((
                    global_index,
                    1,
                    0.0,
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
    pending.sort_by_key(|(position, priority, _, _)| (*position, *priority));
    let mut deduped: Vec<(usize, u8, f64, BreakOpportunity)> = Vec::with_capacity(pending.len());
    for entry in pending {
        if let Some(last) = deduped.last_mut() {
            if last.0 == entry.0 {
                let keep_new = match (last.3.kind, entry.3.kind) {
                    (_, BreakKind::Forced) => true,
                    (BreakKind::Forced, _) => false,
                    (BreakKind::Soft, BreakKind::Hyphen) => true,
                    _ => false,
                };
                if keep_new {
                    *last = entry;
                }
                continue;
            }
        }
        deduped.push(entry);
    }

    let mut opportunities = Vec::with_capacity(deduped.len() + 2);
    let mut cuts = Vec::with_capacity(deduped.len() + 2);
    let mut hyphen_widths = Vec::with_capacity(deduped.len() + 2);
    opportunities.push(BreakOpportunity {
        run_index: 0,
        char_offset: 0,
        width_before: 0.0,
        kind: BreakKind::Start,
    });
    cuts.push(0);
    hyphen_widths.push(0.0);
    for (position, _, hyphen_width, opportunity) in deduped {
        opportunities.push(opportunity);
        cuts.push(position);
        hyphen_widths.push(hyphen_width);
    }
    opportunities.push(BreakOpportunity {
        run_index: runs.len(),
        char_offset: 0,
        width_before: cumulative,
        kind: BreakKind::End,
    });
    cuts.push(chars.len());
    hyphen_widths.push(0.0);
    BreakScan {
        opportunities,
        cuts,
        hyphen_widths,
        chars,
        widths,
        base_widths,
        width_before,
    }
}

pub(crate) fn break_opportunities_with_measure(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
) -> Vec<BreakOpportunity> {
    scan_breaks(runs, measurer, measure).opportunities
}

fn line_width_for(scan: &BreakScan, start_index: usize, end_index: usize) -> f64 {
    if start_index >= end_index {
        return 0.0;
    }
    let start_cut = scan.cuts.get(start_index).copied().unwrap_or(0);
    let end_cut = scan
        .cuts
        .get(end_index)
        .copied()
        .unwrap_or(scan.chars.len());
    let hyphen_width = scan.hyphen_widths.get(end_index).copied().unwrap_or(0.0);
    scan.line_width_with_hyphen(start_cut, end_cut, hyphen_width)
}

/// Width used for line-fitting decisions: like [`line_width_for`] but
/// ignores trailing spaces at the break opportunity (FOP does not count
/// the space a line breaks at against the line measure).
fn line_fit_width(scan: &BreakScan, start_index: usize, end_index: usize) -> f64 {
    if start_index >= end_index {
        return 0.0;
    }
    let start_cut = scan.cuts.get(start_index).copied().unwrap_or(0);
    let end_cut = scan
        .cuts
        .get(end_index)
        .copied()
        .unwrap_or(scan.chars.len());
    let mut trimmed_end = end_cut.min(scan.chars.len());
    while trimmed_end > start_cut && matches!(scan.chars[trimmed_end - 1], ' ' | '\t') {
        trimmed_end -= 1;
    }
    let hyphen_width = scan.hyphen_widths.get(end_index).copied().unwrap_or(0.0);
    scan.line_width_with_hyphen(start_cut, trimmed_end, hyphen_width)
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
    greedy_layout_with_measure(
        runs,
        measurer,
        width,
        align,
        direction,
        &HorizontalMeasure::default(),
    )
}

pub(crate) fn greedy_layout_with_measure(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
    measure: &dyn InlineMeasure,
) -> Vec<Line> {
    greedy_layout_with_measure_widths(runs, measurer, width, width, align, direction, measure)
}

/// Greedy line layout where the first line has a different available
/// `first_width` (XSL-FO `text-indent`); subsequent lines use `width`.
pub(crate) fn greedy_layout_with_measure_widths(
    runs: &[ParagraphRun],
    measurer: &GlyphMeasurer,
    width: f64,
    first_width: f64,
    align: Alignment,
    direction: Option<RunDirection>,
    measure: &dyn InlineMeasure,
) -> Vec<Line> {
    let mut scan = scan_breaks(runs, measurer, measure);
    if scan.opportunities.len() <= 1 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    let mut index = 1usize;
    while index < scan.opportunities.len() {
        let line_width = if line_start == 0 { first_width } else { width };
        if scan.opportunities[index].kind == BreakKind::Forced {
            let width_used = line_width_for(&scan, line_start, index);
            emit_line(
                &mut lines,
                &scan.opportunities,
                line_start,
                index,
                runs,
                measurer,
                line_width,
                align,
                true,
                measure,
                width_used,
            );
            let forced = scan.opportunities[index].clone();
            let forced_cut = scan.cuts[index];
            scan.opportunities.insert(
                index + 1,
                BreakOpportunity {
                    run_index: forced.run_index,
                    char_offset: forced.char_offset + 1,
                    width_before: forced.width_before,
                    kind: BreakKind::Start,
                },
            );
            scan.cuts.insert(index + 1, forced_cut + 1);
            scan.hyphen_widths.insert(index + 1, 0.0);
            line_start = index + 1;
            index += 2;
            continue;
        }
        let overflow = line_fit_width(&scan, line_start, index) > line_width;
        if overflow && index - line_start > 1 {
            let width_used = line_width_for(&scan, line_start, index - 1);
            emit_line(
                &mut lines,
                &scan.opportunities,
                line_start,
                index - 1,
                runs,
                measurer,
                line_width,
                align,
                false,
                measure,
                width_used,
            );
            line_start = index - 1;
        }
        index += 1;
    }
    if line_start < scan.opportunities.len() - 1 {
        let last = scan.opportunities.last().unwrap();
        let previous_width = if line_start > 0 {
            scan.opportunities[line_start - 1].width_before
        } else {
            0.0
        };
        if last.width_before > previous_width || lines.is_empty() {
            let end_index = scan.opportunities.len() - 1;
            let width_used = line_width_for(&scan, line_start, end_index);
            let last_width = if line_start == 0 { first_width } else { width };
            emit_line(
                &mut lines,
                &scan.opportunities,
                line_start,
                end_index,
                runs,
                measurer,
                last_width,
                align,
                true,
                measure,
                width_used,
            );
        }
    }
    bidi::reorder_lines_with_measure(lines, runs, measurer, direction, measure)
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
    measure: &dyn InlineMeasure,
    width_used: f64,
) {
    let placed = build_placed_runs(
        opportunities,
        start_index,
        end_index,
        runs,
        measurer,
        measure,
    );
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
    measure: &dyn InlineMeasure,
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
        let mut slice: String = chars[s_off..e_off].iter().collect();
        if slice.is_empty() {
            continue;
        }
        if end_opportunity.kind == BreakKind::Hyphen && run_index == end_run {
            slice.push('-');
        }
        let mut sub_run = run.clone();
        sub_run.text = slice;
        let run_measurer = measurer_for(run, measurer);
        // The last run of the line hands no measurement context to the
        // next line; an intermediate run measures its trailing pair
        // against the first character of the following run.
        let next = if run_index == end_run {
            None
        } else {
            next_char_in_runs(runs, run_index, e_off)
        };
        let widths = chunk_widths_with_next(&sub_run, &run_measurer, measure, next);
        let run_width = measure.measured_run_width(&run_measurer, &sub_run, &sub_run.text, next);
        placed.push(PlacedRun {
            run: sub_run,
            x_offset,
            chunk_widths: widths,
        });
        x_offset += run_width;
    }
    placed
}

pub(crate) fn chunk_widths(
    run: &ParagraphRun,
    measurer: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
) -> Vec<f64> {
    chunk_widths_with_next(run, measurer, measure, None)
}

fn chunk_widths_with_next(
    run: &ParagraphRun,
    measurer: &GlyphMeasurer,
    measure: &dyn InlineMeasure,
    next: Option<char>,
) -> Vec<f64> {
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
        .enumerate()
        .map(|(index, chunk)| {
            let following = chunks
                .get(index + 1)
                .and_then(|following| following.chars().next())
                .or(if index + 1 == chunks.len() {
                    next
                } else {
                    None
                });
            measure.measured_text_width(measurer, run, chunk, following)
        })
        .collect()
}
