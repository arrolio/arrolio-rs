//! Shared value types: canonical geometry, lengths, hierarchy, style vocabulary.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::numerals::chinese_numeral;

pub type Id = String;

/// Canonical geometry: points (1/72 in), origin top-left, x right, y down.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LengthUnit {
    Pt,
    Mm,
    Cm,
    In,
    Pc,
    Em,
    Rem,
    #[serde(rename = "%")]
    Percent,
}

/// A layout length: bare numbers are points; an object carries an explicit unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Length {
    Integer(i64),
    Float(f64),
    WithUnit { value: f64, unit: LengthUnit },
}

impl Length {
    /// The length in points when it is directly expressible in points.
    pub fn as_pt(&self) -> Option<f64> {
        match self {
            Length::Integer(v) => Some(*v as f64),
            Length::Float(v) => Some(*v),
            Length::WithUnit { value, unit } => match unit {
                LengthUnit::Pt => Some(*value),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BoxEdges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Length>,
}

/// Half-open `[start, end)` index range.
pub type IndexRange = [u32; 2];

pub type CoordinatePair = [f64; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathOp {
    M,
    L,
    C,
    Q,
    Z,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathCommand {
    pub op: PathOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<CoordinatePair>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WritingMode {
    LrTb,
    RlTb,
    TbRl,
    TbLr,
}

impl WritingMode {
    pub fn vertical(self) -> bool {
        matches!(self, WritingMode::TbRl | WritingMode::TbLr)
    }

    pub fn rtl(self) -> bool {
        matches!(self, WritingMode::RlTb | WritingMode::TbRl)
    }

    pub fn ltr(self) -> bool {
        matches!(self, WritingMode::LrTb | WritingMode::TbLr)
    }

    /// Inline progression direction as a 2D vector (x right, y down).
    pub fn inline_direction(self) -> [i32; 2] {
        match self {
            WritingMode::LrTb => [1, 0],
            WritingMode::RlTb => [-1, 0],
            WritingMode::TbRl => [0, 1],
            WritingMode::TbLr => [0, -1],
        }
    }

    /// Block progression direction as a 2D vector (x right, y down).
    pub fn block_direction(self) -> [i32; 2] {
        match self {
            WritingMode::LrTb | WritingMode::RlTb => [0, 1],
            WritingMode::TbRl => [-1, 0],
            WritingMode::TbLr => [1, 0],
        }
    }

    /// Parses XSL-FO/CSS writing-mode spellings (`lr-tb` / `lr_tb` / `lrtb`
    /// / `lr` / `horizontal-tb`, `vertical-rl` / `tb-rl`, `vertical-lr` /
    /// `tb-lr`, ...); returns `None` for unknown values.
    pub fn from_name(value: &str) -> Option<WritingMode> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "lr_tb" | "lrtb" | "lr" | "horizontal_tb" => Some(WritingMode::LrTb),
            "rl_tb" | "rltb" | "rl" => Some(WritingMode::RlTb),
            "tb_rl" | "tbrl" | "tb" | "vertical_rl" => Some(WritingMode::TbRl),
            "tb_lr" | "tblr" | "vertical_lr" => Some(WritingMode::TbLr),
            _ => None,
        }
    }

    /// Canonical `snake_case` spelling (`lr_tb`, `rl_tb`, `tb_rl`, `tb_lr`).
    pub fn as_str(self) -> &'static str {
        match self {
            WritingMode::LrTb => "lr_tb",
            WritingMode::RlTb => "rl_tb",
            WritingMode::TbRl => "tb_rl",
            WritingMode::TbLr => "tb_lr",
        }
    }

    /// Parses XSL-FO/CSS spellings; unknown values fall back to `LrTb`.
    pub fn parse(value: &str) -> WritingMode {
        Self::from_name(value).unwrap_or(WritingMode::LrTb)
    }
}

/// CSS `text-orientation` for vertical writing: `mixed` follows UAX #50
/// defaults, `upright` turns every glyph upright, `sideways` rotates
/// every glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOrientation {
    #[default]
    Mixed,
    Upright,
    Sideways,
}

impl TextOrientation {
    /// Parses CSS `text-orientation` keywords (`mixed`, `upright`,
    /// `sideways`, `sideways-right`); unknown values return `None`.
    pub fn from_name(value: &str) -> Option<TextOrientation> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "mixed" => Some(TextOrientation::Mixed),
            "upright" => Some(TextOrientation::Upright),
            "sideways" | "sideways_right" => Some(TextOrientation::Sideways),
            _ => None,
        }
    }

    /// Canonical `snake_case` spelling (`mixed`, `upright`, `sideways`).
    pub fn as_str(self) -> &'static str {
        match self {
            TextOrientation::Mixed => "mixed",
            TextOrientation::Upright => "upright",
            TextOrientation::Sideways => "sideways",
        }
    }

    /// Parses CSS spellings; unknown values fall back to `Mixed`.
    pub fn parse(value: &str) -> TextOrientation {
        Self::from_name(value).unwrap_or(TextOrientation::Mixed)
    }
}

/// CSS `text-combine-upright` (tate-chu-yoko): `all` combines runs of
/// ASCII alphanumeric characters, `digits <n>` combines runs of up to
/// `n` ASCII digits (CSS `digits` defaults to 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCombineUpright {
    /// Combine ASCII alphanumeric runs.
    All,
    /// Combine runs of at most `n` ASCII digits.
    Digits(u32),
}

impl TextCombineUpright {
    /// Parses CSS keywords (`all`, `digits`, `digits <n>`); `none` and
    /// unknown values return `None`.
    pub fn from_name(value: &str) -> Option<TextCombineUpright> {
        let lower = value.trim().to_ascii_lowercase();
        match lower.as_str() {
            "all" => Some(TextCombineUpright::All),
            "digits" => Some(TextCombineUpright::Digits(2)),
            other => {
                let rest = other.strip_prefix("digits ")?;
                let count = rest.trim().parse::<u32>().ok()?;
                (1..=4)
                    .contains(&count)
                    .then_some(TextCombineUpright::Digits(count))
            }
        }
    }

    /// CSS keyword spelling (`all`, `digits`, or `digits <n>`).
    pub fn css_value(self) -> String {
        match self {
            TextCombineUpright::All => "all".to_string(),
            TextCombineUpright::Digits(count) => format!("digits {count}"),
        }
    }

    /// Maximum length of a combined group (2–4 per the CSS range,
    /// clamped to the 2–4 character tate-chu-yoko budget).
    pub fn max_length(self) -> usize {
        match self {
            TextCombineUpright::All => 4,
            TextCombineUpright::Digits(count) => (count as usize).clamp(1, 4),
        }
    }

    /// Whether ASCII letters may join a combined group besides digits.
    pub fn combines_letters(self) -> bool {
        matches!(self, TextCombineUpright::All)
    }
}

impl std::fmt::Display for TextCombineUpright {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.css_value())
    }
}

impl Serialize for TextCombineUpright {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.css_value())
    }
}

impl<'de> Deserialize<'de> for TextCombineUpright {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        TextCombineUpright::from_name(&value).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown text-combine-upright value: {value}"))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Ltr,
    Rtl,
}

/// 字格/行格 — character grid pitch and counts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CharacterGrid {
    pub char_pitch: f64,
    pub line_pitch: f64,
    pub chars_per_line: u32,
    pub lines_per_page: u32,
}

impl CharacterGrid {
    /// Width in points of one full grid line:
    /// `char_pitch * chars_per_line`.
    pub fn line_width(&self) -> f64 {
        self.char_pitch * f64::from(self.chars_per_line)
    }

    /// Height in points of one full grid page:
    /// `line_pitch * lines_per_page`.
    pub fn page_height(&self) -> f64 {
        self.line_pitch * f64::from(self.lines_per_page)
    }

    /// Whether both pitches are finite positive lengths and both counts
    /// are non-zero.
    pub fn is_valid(&self) -> bool {
        self.char_pitch.is_finite()
            && self.char_pitch > 0.0
            && self.line_pitch.is_finite()
            && self.line_pitch > 0.0
            && self.chars_per_line > 0
            && self.lines_per_page > 0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Numbering {
    Text(String),
    Structured(serde_json::Map<String, Value>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HierarchyLevel {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbering: Option<Numbering>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toc: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// Configurable text hierarchy. Never hard-code a level list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HierarchySchema {
    pub levels: Vec<HierarchyLevel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FontWeight {
    Number(f64),
    Name(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    Left,
    Right,
    Center,
    Justify,
    Start,
    End,
    Top,
    Bottom,
}

impl Alignment {
    /// Parses a Ruby-style alignment name (`:left`, `"justify"`, ...).
    /// Unknown names return `None`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Alignment::Left),
            "right" => Some(Alignment::Right),
            "center" => Some(Alignment::Center),
            "justify" => Some(Alignment::Justify),
            "start" => Some(Alignment::Start),
            "end" => Some(Alignment::End),
            "top" => Some(Alignment::Top),
            "bottom" => Some(Alignment::Bottom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecorationKind {
    Underline,
    Overline,
    SideLine,
    EmphasisDot,
    Wavy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Indent {
    Length(Length),
    Structured(serde_json::Map<String, Value>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Space {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Length>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BreakValue {
    Auto,
    Page,
    Column,
    Region,
    Avoid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breaks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<BreakValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<BreakValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<BreakValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with_next: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub together: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widows: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orphans: Option<u32>,
}

/// Typographic/decorative style. The vocabulary is open: construct registries
/// add properties without a schema edit (`extra` captures them).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Style {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Fallback font family names tried per character when `font` has no
    /// glyph for it (the tail of a CSS `font-family` list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_fallbacks: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<FontWeight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<FontStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Alignment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoration: Option<DecorationKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing_mode: Option<WritingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_orientation: Option<TextOrientation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_combine_upright: Option<TextCombineUpright>,
    /// Han–Latin automatic spacing (中西文間隔; CSS
    /// `text-autospace: ideograph-alpha`). `Some(true)` inserts a
    /// quarter-em gap between a Han ideograph and an adjacent Latin
    /// letter/digit; absent/false leaves metrics unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_autospace: Option<bool>,
    /// Horizontal pair kerning (CSS `font-kerning: normal | auto` →
    /// `Some(true)`, `none` → `Some(false)`). Absent leaves metrics
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_kerning: Option<bool>,
    /// Dictionary hyphenation (CSS `hyphens: auto` → `Some(true)`,
    /// `manual`/`none` → `Some(false)`). Absent leaves hyphenation off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hyphenate: Option<bool>,
    /// Language tag selecting a registered hyphenation pattern set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hyphenation_lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indent: Option<Indent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<Space>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaks: Option<Breaks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<Keep>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

/// Reference back to the Content model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ContentRef {
    Id(String),
    Node {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset_range: Option<IndexRange>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageRef {
    pub resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}
