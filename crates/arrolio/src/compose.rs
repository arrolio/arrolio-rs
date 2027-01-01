//! Line-level text composition core (DesignCraft `crates/compose` port).
//!
//! Clean-room reimplementation informed by DesignCraft's `breaker`, `tabs`
//! and `optical` composition rules (MIT OR Apache-2.0; see
//! `docs/designcraft-attribution.md`). Glyph advances come from the
//! Fontisan GSUB/GPOS shaping path used elsewhere in Arrolio; this module
//! operates on shaped advances and implements:
//!
//! * prioritized elastic justification (`word -> letter -> glyph` tiers, see
//!   [`tiered_ratio`] and [`justify_glyphs`]);
//! * balanced ragged line breaking ([`balanced_ragged_breaks`]);
//! * tab stops with left/center/right/decimal alignment
//!   ([`place_segments`]);
//! * paragraph rules and shading geometry ([`paragraph_rule_geometry`]);
//! * optical margin punctuation hang ([`hang`], [`optical_hang_left`],
//!   [`optical_hang_right`]).
//!
//! Existing greedy and Knuth-Plass line breakers, dictionary hyphenation,
//! bidi resolution and CJK kinsoku live in [`crate::textlayout`]; this module
//! adds the justification and paragraph-level pieces on top of them.

use crate::common::Rect;
use crate::error::{ModelError, Result};

/// Relative cost of using each elastic tier (word, letter, glyph).
pub const TIER_COST: [f64; 3] = [1.0, 0.75, 1.0];

/// Room a CJK character gives a justified line stretched past every tier.
const CJK_OVERFLOW: f64 = 0.25;

/// Minimum stretch of a word space (fraction of its width) used to rate
/// overflow past the maximum word spacing (`133% - 100%`).
const OVERFLOW_STRETCH: f64 = 0.33;

/// Spacing parameters (DesignCraft `Spacing` defaults).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    pub justify: bool,
    /// Justify the last line as well (Fully Justified).
    pub justify_last: bool,
    pub word_min: f64,
    pub word_desired: f64,
    pub word_max: f64,
    /// Letter spacing as fractions of the space width.
    pub letter_min: f64,
    pub letter_desired: f64,
    pub letter_max: f64,
    /// Horizontal glyph scaling (`1.0` = 100%).
    pub glyph_min: f64,
    pub glyph_desired: f64,
    pub glyph_max: f64,
    pub hyphen_penalty: f64,
    pub hyphen_limit: u32,
    /// Ragged-right stretchability (points) for unjustified paragraphs.
    pub ragged_stretch: f64,
    /// Hyphenation zone (points, unjustified text only).
    pub hyph_zone: f64,
    /// Optical margin alignment.
    pub optical: bool,
    /// Type size the optical hang amounts are set for.
    pub optical_size: Option<f64>,
    /// Korean text breaks between syllables.
    pub korean_char_breaks: bool,
    /// JIS X 4051 kinsoku policy (0 adjustment, 1 push-in, 2 push-out, 3 push-out only).
    pub kinsoku_priority: u8,
    /// Paragraph contains CJK text.
    pub kinsoku_cjk: bool,
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            justify: false,
            justify_last: false,
            word_min: 0.8,
            word_desired: 1.0,
            word_max: 1.33,
            letter_min: 0.0,
            letter_desired: 0.0,
            letter_max: 0.0,
            glyph_min: 1.0,
            glyph_desired: 1.0,
            glyph_max: 1.0,
            hyphen_penalty: 275.0,
            hyphen_limit: 3,
            ragged_stretch: 24.0,
            hyph_zone: 0.0,
            optical: false,
            optical_size: None,
            korean_char_breaks: false,
            kinsoku_priority: 1,
            kinsoku_cjk: false,
        }
    }
}

impl Spacing {
    /// Whether the push-out-only kinsoku policy disables end-of-line shrink.
    pub fn push_out_only(&self) -> bool {
        self.kinsoku_cjk && self.kinsoku_priority == 3
    }

    /// Overflow stretch unit for rating lines stretched past every tier.
    pub fn space_overflow(&self) -> f64 {
        let span = (self.word_max - self.word_desired).max(0.0);
        if span > 0.0 {
            span
        } else {
            OVERFLOW_STRETCH
        }
    }
}

/// Effective adjustment ratio for `d` points of stretch (`d > 0`) or shrink
/// (`d < 0`), consuming tiers in priority order. Returns `(r, feasible)`;
/// shrinking beyond all tiers is infeasible.
pub fn tiered_ratio(d: f64, y: [f64; 3], z: [f64; 3], over: f64) -> (f64, bool) {
    const EPS: f64 = 1e-9;
    if d.abs() < EPS {
        return (0.0, true);
    }
    let (mut rem, cap) = if d > 0.0 { (d, y) } else { (-d, z) };
    let mut r = 0.0;
    for tier in 0..3 {
        if cap[tier] > EPS && rem > EPS {
            let take = rem.min(cap[tier]);
            r += TIER_COST[tier] * take / cap[tier];
            rem -= take;
        }
    }
    if d < 0.0 {
        return (-r, rem <= 1e-6);
    }
    if rem > 1e-6 {
        let unit = if over > EPS {
            over
        } else {
            cap.iter().sum::<f64>()
        };
        r = if unit > EPS {
            r + rem / unit
        } else {
            f64::INFINITY
        };
    }
    (r, true)
}

/// One shaped glyph advance entering line justification.
#[derive(Debug, Clone, PartialEq)]
pub struct ComposeGlyph {
    /// Natural advance in points.
    pub advance: f64,
    /// Source character when known (for hang/CJK classification).
    pub ch: Option<char>,
    /// Whether this glyph is a breakable word space.
    pub is_space: bool,
    /// CJK mojikumi stretch (fraction of the em/advance).
    pub moji_stretch: f64,
    /// CJK mojikumi shrink (fraction of the em/advance).
    pub moji_shrink: f64,
    /// Glyph advance is fixed (tate-chu-yoko group, locked spacing).
    pub locked_advance: bool,
}

impl ComposeGlyph {
    /// A normal glyph with its natural advance.
    pub fn new(advance: f64, ch: Option<char>) -> Self {
        Self {
            advance,
            ch,
            is_space: ch.is_some_and(char::is_whitespace),
            moji_stretch: 0.0,
            moji_shrink: 0.0,
            locked_advance: false,
        }
    }

    /// A word-space glyph.
    pub fn space(advance: f64) -> Self {
        Self {
            advance,
            ch: Some(' '),
            is_space: true,
            moji_stretch: 0.0,
            moji_shrink: 0.0,
            locked_advance: false,
        }
    }
}

/// Result of justified line distribution.
#[derive(Debug, Clone, PartialEq)]
pub struct JustifyResult {
    /// Adjustment applied to each glyph's advance (same order as input).
    pub adjustments: Vec<f64>,
    /// Total stretch/shrink consumed from each tier (word, letter, glyph).
    pub tier_used: [f64; 3],
    /// Effective adjustment ratio from [`tiered_ratio`].
    pub ratio: f64,
    /// Whether the requested width is attainable within elastic limits.
    pub feasible: bool,
}

/// Distributes `target_width - natural_width` across glyphs using the three
/// elastic tiers in priority order (word spaces, letter spacing, glyph
/// scaling), plus CJK mojikumi elasticity in the word tier. Shrinking beyond
/// the available shrink is infeasible and leaves glyphs unadjusted.
pub fn justify_glyphs(
    glyphs: &[ComposeGlyph],
    target_width: f64,
    spacing: &Spacing,
) -> JustifyResult {
    let natural: f64 = glyphs.iter().map(|glyph| glyph.advance).sum();
    let d = target_width - natural;
    if glyphs.is_empty() || d.abs() < 1e-9 {
        return JustifyResult {
            adjustments: vec![0.0; glyphs.len()],
            tier_used: [0.0; 3],
            ratio: 0.0,
            feasible: true,
        };
    }
    let space_width = glyphs
        .iter()
        .find(|glyph| glyph.is_space && glyph.advance > 0.0 && !glyph.locked_advance)
        .map(|glyph| glyph.advance / spacing.word_desired.max(0.01))
        .unwrap_or(0.0);
    let push_out_only = spacing.push_out_only();
    let mut stretch = vec![[0.0f64; 3]; glyphs.len()];
    let mut shrink = vec![[0.0f64; 3]; glyphs.len()];
    for (index, glyph) in glyphs.iter().enumerate() {
        if glyph.locked_advance || glyph.advance <= 0.0 {
            continue;
        }
        if glyph.is_space {
            let moji_stretch = if spacing.justify {
                glyph.moji_stretch.max(0.0) * glyph.advance
            } else {
                0.0
            };
            let moji_shrink = if push_out_only {
                0.0
            } else {
                glyph.moji_shrink.max(0.0) * glyph.advance
            };
            if spacing.justify {
                stretch[index][0] = glyph.advance
                    * (spacing.word_max - spacing.word_desired).max(0.0)
                    + moji_stretch;
            }
            if !push_out_only {
                shrink[index][0] = glyph.advance
                    * (spacing.word_desired - spacing.word_min).max(0.0)
                    + moji_shrink;
            }
            continue;
        }
        if spacing.justify {
            stretch[index][0] = glyph.moji_stretch.max(0.0) * glyph.advance;
            stretch[index][1] =
                space_width * (spacing.letter_max - spacing.letter_desired).max(0.0);
            stretch[index][2] =
                glyph.advance * (spacing.glyph_max - spacing.glyph_desired).max(0.0);
        }
        if !push_out_only {
            shrink[index][0] = glyph.moji_shrink.max(0.0) * glyph.advance;
            shrink[index][1] = space_width * (spacing.letter_desired - spacing.letter_min).max(0.0);
            shrink[index][2] = glyph.advance * (spacing.glyph_desired - spacing.glyph_min).max(0.0);
        }
    }
    let mut total_stretch = [0.0f64; 3];
    let mut total_shrink = [0.0f64; 3];
    for index in 0..glyphs.len() {
        for tier in 0..3 {
            total_stretch[tier] += stretch[index][tier];
            total_shrink[tier] += shrink[index][tier];
        }
    }
    let (ratio, feasible) = tiered_ratio(d, total_stretch, total_shrink, spacing.space_overflow());
    if !feasible {
        return JustifyResult {
            adjustments: vec![0.0; glyphs.len()],
            tier_used: [0.0; 3],
            ratio,
            feasible: false,
        };
    }
    let mut adjustments = vec![0.0f64; glyphs.len()];
    let mut tier_used = [0.0f64; 3];
    if d > 0.0 {
        let mut remaining = d;
        for tier in 0..3 {
            let cap = total_stretch[tier];
            if cap <= 1e-9 || remaining <= 1e-9 {
                continue;
            }
            let take = remaining.min(cap);
            tier_used[tier] += take;
            for index in 0..glyphs.len() {
                if stretch[index][tier] > 0.0 {
                    adjustments[index] += take * stretch[index][tier] / cap;
                }
            }
            remaining -= take;
        }
        if remaining > 1e-6 {
            // Beyond every tier: word spaces grow further, or glyphs stretch
            // evenly when the line has no word spaces (CJK lines).
            let word_capacity: f64 = (0..glyphs.len())
                .filter(|index| glyphs[*index].is_space && !glyphs[*index].locked_advance)
                .map(|index| spacing.space_overflow() * glyphs[index].advance)
                .sum();
            if word_capacity > 1e-9 {
                tier_used[0] += remaining;
                for index in 0..glyphs.len() {
                    if glyphs[index].is_space && !glyphs[index].locked_advance {
                        adjustments[index] +=
                            remaining * spacing.space_overflow() * glyphs[index].advance
                                / word_capacity;
                    }
                }
            } else {
                let cjk_capacity: f64 = glyphs
                    .iter()
                    .filter(|glyph| !glyph.locked_advance && !glyph.is_space)
                    .map(|glyph| glyph.advance * CJK_OVERFLOW)
                    .sum();
                if cjk_capacity > 1e-9 {
                    tier_used[0] += remaining;
                    for (index, glyph) in glyphs.iter().enumerate() {
                        if !glyph.locked_advance && !glyph.is_space {
                            adjustments[index] +=
                                remaining * glyph.advance * CJK_OVERFLOW / cjk_capacity;
                        }
                    }
                } else {
                    return JustifyResult {
                        adjustments: vec![0.0; glyphs.len()],
                        tier_used,
                        ratio: f64::INFINITY,
                        feasible: false,
                    };
                }
            }
        }
    } else {
        let mut remaining = -d;
        for tier in 0..3 {
            let cap = total_shrink[tier];
            if cap <= 1e-9 || remaining <= 1e-9 {
                continue;
            }
            let take = remaining.min(cap);
            tier_used[tier] += take;
            for index in 0..glyphs.len() {
                if shrink[index][tier] > 0.0 {
                    adjustments[index] -= take * shrink[index][tier] / cap;
                }
            }
            remaining -= take;
        }
    }
    JustifyResult {
        adjustments,
        tier_used,
        ratio,
        feasible,
    }
}

/// A contiguous half-open line range over word indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    pub start: usize,
    pub end: usize,
}

impl LineRange {
    /// Number of words in the line.
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    /// Whether the range is empty.
    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }
}

/// Balanced ragged line breaking over word widths (`space` between words).
/// Minimizes the sum of squared line slack including the last line, so lines
/// are balanced rather than first-fit full. Returns `None` when a word is
/// wider than the measure or the input is empty.
pub fn balanced_ragged_breaks(
    word_widths: &[f64],
    space: f64,
    measure: f64,
) -> Option<Vec<LineRange>> {
    if word_widths.is_empty()
        || !measure.is_finite()
        || measure <= 0.0
        || !space.is_finite()
        || space < 0.0
    {
        return None;
    }
    if word_widths
        .iter()
        .any(|width| !width.is_finite() || *width < 0.0 || *width > measure + 1e-9)
    {
        return None;
    }
    let n = word_widths.len();
    let mut prefix = vec![0.0f64; n + 1];
    for (index, width) in word_widths.iter().enumerate() {
        prefix[index + 1] = prefix[index] + width;
    }
    let line_width = |start: usize, end: usize| -> f64 {
        prefix[end] - prefix[start] + space * (end - start - 1) as f64
    };
    let mut best = vec![(f64::INFINITY, 0usize); n + 1];
    let mut previous = vec![0usize; n + 1];
    best[0] = (0.0, 0);
    for end in 1..=n {
        for start in 0..end {
            if !best[start].0.is_finite() {
                continue;
            }
            let width = line_width(start, end);
            if width > measure + 1e-9 {
                continue;
            }
            let slack = (measure - width).max(0.0);
            let cost = best[start].0 + slack * slack;
            let lines = best[start].1 + 1;
            let replace = cost < best[end].0 - 1e-9
                || ((cost - best[end].0).abs() <= 1e-9 && lines < best[end].1);
            if replace {
                best[end] = (cost, lines);
                previous[end] = start;
            }
        }
    }
    if !best[n].0.is_finite() {
        return None;
    }
    let mut ranges = Vec::new();
    let mut end = n;
    while end > 0 {
        let start = previous[end];
        ranges.push(LineRange { start, end });
        end = start;
    }
    ranges.reverse();
    Some(ranges)
}

/// Tab alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

/// Tab stop with optional leader character.
#[derive(Debug, Clone, PartialEq)]
pub struct TabStop {
    pub position: f64,
    pub align: TabAlign,
    pub leader: Option<char>,
}

/// Measured segment entering tab placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabSegment {
    pub width: f64,
    /// Width of the prefix before the decimal separator (for decimal tabs).
    pub decimal_prefix_width: Option<f64>,
}

/// Horizontal placement of one tab segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedSegment {
    pub x: f64,
    pub width: f64,
}

/// Places tab-separated text segments from `base_x` against sorted tab
/// stops; stops not covering the demanded position advance by `default_tab`.
pub fn place_segments(
    base_x: f64,
    segments: &[TabSegment],
    stops: &[TabStop],
    default_tab: f64,
) -> Result<Vec<PlacedSegment>> {
    if !base_x.is_finite()
        || !default_tab.is_finite()
        || default_tab <= 0.0
        || segments
            .iter()
            .any(|segment| !segment.width.is_finite() || segment.width < 0.0)
        || stops
            .iter()
            .any(|stop| !stop.position.is_finite() || stop.position <= 0.0)
    {
        return Err(ModelError::Validation(
            "tab placement requires finite non-negative widths and a positive default tab".into(),
        ));
    }
    let mut sorted: Vec<&TabStop> = stops.iter().collect();
    sorted.sort_by(|a, b| a.position.total_cmp(&b.position));
    let mut placed = Vec::with_capacity(segments.len());
    let mut cursor = base_x;
    for (index, segment) in segments.iter().enumerate() {
        if index == 0 {
            placed.push(PlacedSegment {
                x: cursor,
                width: segment.width,
            });
            cursor += segment.width;
            continue;
        }
        let mut stop_position = sorted
            .iter()
            .map(|stop| stop.position)
            .find(|position| *position > cursor + 1e-9)
            .unwrap_or_else(|| {
                let steps = ((cursor + 1e-9 - base_x) / default_tab).floor() + 1.0;
                base_x + steps * default_tab
            });
        let stop = sorted
            .iter()
            .find(|stop| (stop.position - stop_position).abs() <= 1e-9)
            .copied();
        if stop.is_none() {
            stop_position = sorted
                .iter()
                .map(|stop| stop.position)
                .find(|position| *position > cursor + 1e-9)
                .unwrap_or(stop_position);
        }
        let align = stop.map(|stop| stop.align).unwrap_or(TabAlign::Left);
        let x = match align {
            TabAlign::Left => stop_position,
            TabAlign::Center => stop_position - segment.width / 2.0,
            TabAlign::Right => stop_position - segment.width,
            TabAlign::Decimal => {
                stop_position - segment.decimal_prefix_width.unwrap_or(segment.width)
            }
        };
        placed.push(PlacedSegment {
            x,
            width: segment.width,
        });
        cursor = x + segment.width;
    }
    Ok(placed)
}

/// Rule stroke style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuleStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// Paragraph rule line.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleLine {
    pub offset: f64,
    pub width: f64,
    pub style: RuleStyle,
    pub color: Option<String>,
}

/// Paragraph shading.
#[derive(Debug, Clone, PartialEq)]
pub struct Shading {
    pub color: String,
    pub tint: f64,
}

/// Paragraph rules and shading decoration.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParagraphRules {
    pub above: Option<RuleLine>,
    pub below: Option<RuleLine>,
    pub shading: Option<Shading>,
}

/// Geometry emitted for paragraph rules/shading.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleGeometry {
    pub rect: Rect,
    pub style: RuleStyle,
    pub color: Option<String>,
}

/// Computes paragraph rule rectangles from a block rectangle; rules sit
/// outside the block by their offset (above: negative y; below: positive y).
pub fn paragraph_rule_geometry(block: Rect, rules: &ParagraphRules) -> Result<Vec<RuleGeometry>> {
    if [block.x, block.y, block.width, block.height]
        .iter()
        .any(|value| !value.is_finite())
        || block.width < 0.0
        || block.height < 0.0
    {
        return Err(ModelError::Validation(
            "paragraph block rectangle must be finite and non-negative".into(),
        ));
    }
    let mut out = Vec::new();
    for (rule, above) in [(&rules.above, true), (&rules.below, false)] {
        let Some(rule) = rule else { continue };
        if !rule.offset.is_finite()
            || !rule.width.is_finite()
            || rule.offset < 0.0
            || rule.width < 0.0
        {
            return Err(ModelError::Validation(
                "paragraph rule offset and width must be finite and non-negative".into(),
            ));
        }
        let y = if above {
            block.y - rule.offset - rule.width
        } else {
            block.y + block.height + rule.offset
        };
        out.push(RuleGeometry {
            rect: Rect {
                x: block.x,
                y,
                width: block.width,
                height: rule.width,
            },
            style: rule.style,
            color: rule.color.clone(),
        });
    }
    if let Some(shading) = &rules.shading {
        if !(0.0..=1.0).contains(&shading.tint) || !shading.tint.is_finite() {
            return Err(ModelError::Validation(
                "paragraph shading tint must be within 0..=1".into(),
            ));
        }
        out.push(RuleGeometry {
            rect: block,
            style: RuleStyle::Solid,
            color: Some(shading.color.clone()),
        });
    }
    Ok(out)
}

/// Optical margin protrusion of `ch` as fractions of its advance:
/// `(left edge, right edge)`.
pub fn hang(ch: char) -> (f64, f64) {
    match ch {
        '.' | ',' => (0.0, 1.0),
        '-' | '\u{2010}' | '\u{2011}' | '\u{AD}' => (0.75, 0.75),
        '\'' | '"' | '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}' | '\u{201A}'
        | '\u{201E}' | '\u{2039}' | '\u{203A}' | '\u{00AB}' | '\u{00BB}' => (1.0, 1.0),
        '\u{2013}' | '\u{2014}' => (0.5, 0.5),
        ':' | ';' => (0.0, 0.5),
        '!' | '?' => (0.0, 0.2),
        '*' => (0.3, 0.3),
        '(' | '[' | '{' => (0.1, 0.0),
        ')' | ']' | '}' => (0.0, 0.1),
        'A' | 'V' | 'W' | 'Y' | 'v' | 'w' | 'y' | 'T' => (0.05, 0.05),
        'O' | 'C' | 'G' | 'Q' | 'o' | 'c' => (0.03, 0.03),
        _ => (0.0, 0.0),
    }
}

/// Optical left hang in points (0 without optical margin alignment).
pub fn optical_hang_left(ch: char, advance: f64, glyph_size: f64, spacing: &Spacing) -> f64 {
    if !spacing.optical || !advance.is_finite() || advance <= 0.0 {
        return 0.0;
    }
    let scale = spacing
        .optical_size
        .filter(|size| size.is_finite() && glyph_size.is_finite() && glyph_size > 0.0)
        .map(|size| size / glyph_size)
        .unwrap_or(1.0);
    hang(ch).0 * advance * scale
}

/// Optical right hang in points (0 without optical margin alignment).
pub fn optical_hang_right(ch: char, advance: f64, glyph_size: f64, spacing: &Spacing) -> f64 {
    if !spacing.optical || !advance.is_finite() || advance <= 0.0 {
        return 0.0;
    }
    let scale = spacing
        .optical_size
        .filter(|size| size.is_finite() && glyph_size.is_finite() && glyph_size > 0.0)
        .map(|size| size / glyph_size)
        .unwrap_or(1.0);
    hang(ch).1 * advance * scale
}
