//! CJK and vertical composition core (DesignCraft `crates/compose` CJK port).
//!
//! Clean-room reimplementation informed by DesignCraft's ruby, kenten,
//! warichu, mojikumi, shatai and grid modules (MIT OR Apache-2.0; see
//! `docs/designcraft-attribution.md`). Existing Arrolio vertical/CJK
//! features (UAX #50 orientation, vertical text layout, kinsoku, tate-chu-
//! yoko, annotation lanes) live in [`crate::textlayout`]; this module adds
//! typed composition algorithms:
//!
//! * ruby annotation sizing, alignment (Jis/EqualAki/OneAki/FullJustify),
//!   overhang, parent spacing and auto-scaling;
//! * kenten (emphasis mark) placement for horizontal and vertical text;
//! * warichu (inline double-line notes) balanced row splitting;
//! * mojikumi punctuation compression/trim metrics;
//! * shatai (oblique) linear transforms and advance extent;
//! * baseline/frame grid gyoudori (行取り) band placement.

use serde::{Deserialize, Serialize};

use crate::error::{ModelError, Result};

// ---------------------------------------------------------------------------
// Ruby
// ---------------------------------------------------------------------------

/// Mono ruby gives each parent character its own reading; group ruby sets
/// one reading over the whole run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubyType {
    #[default]
    Group,
    PerCharacter,
}

/// How a ruby shorter than its parent is spread over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubyAlignment {
    Left,
    Center,
    Right,
    FullJustify,
    /// JIS 1-2-1: the space at each end is half the space between ruby characters.
    #[default]
    Jis,
    /// Space at each end equals the space between ruby characters.
    EqualAki,
    /// Half a ruby character inset at each end, the rest spread between characters.
    OneAki,
}

/// Ruby side relative to the parent text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubyPosition {
    #[default]
    AboveRight,
    BelowLeft,
}

/// How far a ruby longer than its parent may overhang neighbouring text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubyOverhang {
    None,
    #[default]
    OneRuby,
    HalfRuby,
    OneChar,
    HalfChar,
    NoLimit,
}

/// How parent characters are spaced when the ruby is longer than the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubyParentSpacing {
    NoAdjustment,
    BothSides,
    /// 1-2-1: end space is half the space between parent characters.
    #[default]
    Aki121,
    EqualAki,
    FullJustify,
}

/// Resolved ruby settings (DesignCraft `RubySpec` defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubySpec {
    #[serde(default)]
    pub kind: RubyType,
    #[serde(default)]
    pub alignment: RubyAlignment,
    #[serde(default)]
    pub position: RubyPosition,
    /// Ruby font size in points; `None` uses half the parent size.
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default = "default_scale")]
    pub x_scale: f64,
    #[serde(default = "default_scale")]
    pub y_scale: f64,
    #[serde(default)]
    pub overhang: RubyOverhang,
    #[serde(default)]
    pub parent_spacing: RubyParentSpacing,
    /// A ruby longer than its parent is first narrowed down to `scaling_min`.
    #[serde(default)]
    pub auto_scaling: bool,
    #[serde(default = "default_scaling_min")]
    pub scaling_min: f64,
}

fn default_scale() -> f64 {
    1.0
}

fn default_scaling_min() -> f64 {
    0.66
}

impl Default for RubySpec {
    fn default() -> Self {
        Self {
            kind: RubyType::Group,
            alignment: RubyAlignment::Jis,
            position: RubyPosition::AboveRight,
            size: None,
            x_scale: 1.0,
            y_scale: 1.0,
            overhang: RubyOverhang::OneRuby,
            parent_spacing: RubyParentSpacing::Aki121,
            auto_scaling: false,
            scaling_min: 0.66,
        }
    }
}

/// Result of laying out one ruby over its parent characters.
#[derive(Debug, Clone, PartialEq)]
pub struct RubyLayout {
    /// Ruby font size in points.
    pub ruby_size: f64,
    /// Effective width scale applied to the ruby advances.
    pub ruby_scale: f64,
    /// Parent width without extra spacing.
    pub parent_width: f64,
    /// Ruby width after scaling.
    pub ruby_width: f64,
    /// Ruby glyph positions relative to the parent start (x along the line).
    pub ruby_positions: Vec<f64>,
    /// Parent glyph positions after parent spacing.
    pub parent_positions: Vec<f64>,
    /// Extra space inserted before the first parent character.
    pub parent_spacing_before: f64,
    /// Extra space inserted after the last parent character.
    pub parent_spacing_after: f64,
    /// Extra space inserted between adjacent parent characters.
    pub parent_spacing_between: f64,
    /// Ruby protrusion past the parent start (after parent spacing).
    pub overhang_before: f64,
    /// Ruby protrusion past the parent end (after parent spacing).
    pub overhang_after: f64,
    /// Side of the parent text.
    pub position: RubyPosition,
}

fn check_advances(advances: &[f64], label: &str) -> Result<f64> {
    if advances.is_empty() {
        return Err(ModelError::Validation(format!(
            "{label} advances are empty"
        )));
    }
    let mut total = 0.0;
    for advance in advances {
        if !advance.is_finite() || *advance < 0.0 {
            return Err(ModelError::Validation(format!(
                "{label} advances must be finite and non-negative"
            )));
        }
        total += *advance;
    }
    Ok(total)
}

/// Lays out ruby annotation positions over parent characters.
pub fn layout_ruby(
    parent_advances: &[f64],
    ruby_advances: &[f64],
    parent_size: f64,
    spec: &RubySpec,
) -> Result<RubyLayout> {
    if !parent_size.is_finite() || parent_size <= 0.0 {
        return Err(ModelError::Validation(
            "ruby parent size must be positive finite".to_string(),
        ));
    }
    if !spec.x_scale.is_finite()
        || spec.x_scale <= 0.0
        || !spec.y_scale.is_finite()
        || spec.y_scale <= 0.0
        || !spec.scaling_min.is_finite()
    {
        return Err(ModelError::Validation(
            "ruby scales must be positive finite".to_string(),
        ));
    }
    if spec
        .size
        .is_some_and(|size| !size.is_finite() || size <= 0.0)
    {
        return Err(ModelError::Validation(
            "ruby size must be positive finite".to_string(),
        ));
    }
    let parent_width = check_advances(parent_advances, "parent")?;
    if parent_width <= 0.0 {
        return Err(ModelError::Validation(
            "ruby parent width must be positive".to_string(),
        ));
    }
    let raw_ruby_width = check_advances(ruby_advances, "ruby")?;
    if raw_ruby_width <= 0.0 {
        return Err(ModelError::Validation(
            "ruby width must be positive".to_string(),
        ));
    }
    let ruby_size = spec
        .size
        .filter(|size| size.is_finite() && *size > 0.0)
        .map(|size| size.clamp(0.1, 1296.0))
        .unwrap_or(parent_size * 0.5);
    let mut scale = 1.0;
    let mut scaled_advances: Vec<f64> =
        ruby_advances.iter().map(|adv| adv * spec.x_scale).collect();
    let mut ruby_width: f64 = scaled_advances.iter().sum();
    if ruby_width > parent_width + 1e-9 && spec.auto_scaling {
        let min = spec.scaling_min.clamp(0.1, 1.0);
        scale = (parent_width / ruby_width).max(min);
        scaled_advances = scaled_advances.into_iter().map(|adv| adv * scale).collect();
        ruby_width = scaled_advances.iter().sum();
    }
    let count = scaled_advances.len();
    let mut ruby_positions = vec![0.0; count];
    let mut parent_spacing_before = 0.0;
    let mut parent_spacing_after = 0.0;
    let mut parent_spacing_between = 0.0;
    let mut overhang_before = 0.0;
    let mut overhang_after = 0.0;
    let parent_count = parent_advances.len();
    if ruby_width <= parent_width + 1e-9 {
        let extra = (parent_width - ruby_width).max(0.0);
        let mut x = match spec.alignment {
            RubyAlignment::Left => 0.0,
            RubyAlignment::Center => extra / 2.0,
            RubyAlignment::Right => extra,
            RubyAlignment::FullJustify => {
                if count > 1 {
                    let gap = extra / (count - 1) as f64;
                    for index in 0..count {
                        ruby_positions[index] =
                            scaled_advances[..index].iter().sum::<f64>() + gap * index as f64;
                    }
                    0.0
                } else {
                    extra / 2.0
                }
            }
            RubyAlignment::Jis => {
                if count > 1 {
                    0.0
                } else {
                    extra / 2.0
                }
            }
            RubyAlignment::EqualAki => {
                if count > 1 {
                    0.0
                } else {
                    extra / 2.0
                }
            }
            RubyAlignment::OneAki => 0.0,
        };
        if spec.alignment == RubyAlignment::Jis && count > 1 {
            let gap = extra / count as f64;
            x = gap / 2.0;
            for index in 0..count {
                ruby_positions[index] =
                    x + scaled_advances[..index].iter().sum::<f64>() + gap * index as f64;
            }
        } else if spec.alignment == RubyAlignment::EqualAki && count > 1 {
            let gap = extra / (count + 1) as f64;
            x = gap;
            for index in 0..count {
                ruby_positions[index] =
                    x + scaled_advances[..index].iter().sum::<f64>() + gap * index as f64;
            }
        } else if spec.alignment == RubyAlignment::OneAki && count > 1 {
            let inset = ruby_size * spec.x_scale * 0.5;
            if extra >= 2.0 * inset {
                let gap = (extra - 2.0 * inset) / (count - 1) as f64;
                x = inset;
                for index in 0..count {
                    ruby_positions[index] =
                        x + scaled_advances[..index].iter().sum::<f64>() + gap * index as f64;
                }
            } else {
                let gap = extra / count as f64;
                x = gap / 2.0;
                for index in 0..count {
                    ruby_positions[index] =
                        x + scaled_advances[..index].iter().sum::<f64>() + gap * index as f64;
                }
            }
        } else if !matches!(spec.alignment, RubyAlignment::FullJustify) || count <= 1 {
            let mut cursor = x;
            for index in 0..count {
                ruby_positions[index] = cursor;
                cursor += scaled_advances[index];
            }
        }
    } else {
        let excess = ruby_width - parent_width;
        let max_parent_advance = parent_advances.iter().copied().fold(0.0f64, f64::max);
        let max_ruby_advance = scaled_advances.iter().copied().fold(0.0f64, f64::max);
        let allowed_per_side = match spec.overhang {
            RubyOverhang::None => 0.0,
            RubyOverhang::OneRuby => max_ruby_advance,
            RubyOverhang::HalfRuby => max_ruby_advance * 0.5,
            RubyOverhang::OneChar => max_parent_advance,
            RubyOverhang::HalfChar => max_parent_advance * 0.5,
            RubyOverhang::NoLimit => excess,
        };
        let overhang_used = excess.min(allowed_per_side * 2.0);
        let remaining = (excess - overhang_used).max(0.0);
        if remaining > 1e-9 && spec.parent_spacing != RubyParentSpacing::NoAdjustment {
            match spec.parent_spacing {
                RubyParentSpacing::NoAdjustment => {}
                RubyParentSpacing::BothSides => {
                    parent_spacing_before = remaining / 2.0;
                    parent_spacing_after = remaining / 2.0;
                }
                RubyParentSpacing::Aki121 => {
                    if parent_count > 1 {
                        let gap = remaining / parent_count as f64;
                        parent_spacing_before = gap / 2.0;
                        parent_spacing_after = gap / 2.0;
                        parent_spacing_between = gap;
                    } else {
                        parent_spacing_before = remaining / 2.0;
                        parent_spacing_after = remaining / 2.0;
                    }
                }
                RubyParentSpacing::EqualAki => {
                    if parent_count > 1 {
                        let gap = remaining / (parent_count + 1) as f64;
                        parent_spacing_before = gap;
                        parent_spacing_after = gap;
                        parent_spacing_between = gap;
                    } else {
                        parent_spacing_before = remaining / 2.0;
                        parent_spacing_after = remaining / 2.0;
                    }
                }
                RubyParentSpacing::FullJustify => {
                    if parent_count > 1 {
                        parent_spacing_between = remaining / (parent_count - 1) as f64;
                    } else {
                        parent_spacing_before = remaining / 2.0;
                        parent_spacing_after = remaining / 2.0;
                    }
                }
            }
        }
        let expanded_parent_width = parent_width
            + parent_spacing_before
            + parent_spacing_after
            + parent_spacing_between * (parent_count.saturating_sub(1)) as f64;
        let start = (expanded_parent_width - ruby_width) / 2.0;
        let mut cursor = start;
        for (index, advance) in scaled_advances.iter().enumerate() {
            ruby_positions[index] = cursor;
            cursor += advance;
        }
        overhang_before = (-start).max(0.0);
        overhang_after = (cursor - expanded_parent_width).max(0.0);
    }
    let mut parent_positions = Vec::with_capacity(parent_count);
    let mut cursor = parent_spacing_before;
    for (index, advance) in parent_advances.iter().enumerate() {
        parent_positions.push(cursor);
        cursor += advance + parent_spacing_between;
        if index + 1 == parent_count {
            // trailing spacing is included in parent width accounting only.
        }
    }
    Ok(RubyLayout {
        ruby_size,
        ruby_scale: scale,
        parent_width,
        ruby_width,
        ruby_positions,
        parent_positions,
        parent_spacing_before,
        parent_spacing_after,
        parent_spacing_between,
        overhang_before,
        overhang_after,
        position: spec.position,
    })
}

// ---------------------------------------------------------------------------
// Kenten (emphasis marks)
// ---------------------------------------------------------------------------

/// Kenten mark preset (JIS X 4051 / W3C JLReq).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KentenKind {
    #[default]
    SesameDot,
    WhiteSesameDot,
    Fisheye,
    BlackCircle,
    SmallBlackCircle,
    Bullseye,
    BlackTriangle,
    WhiteTriangle,
    WhiteCircle,
    SmallWhiteCircle,
    Custom,
}

impl KentenKind {
    /// Preset mark character; `None` for [`KentenKind::Custom`].
    pub fn mark(self) -> Option<&'static str> {
        Some(match self {
            Self::SesameDot => "\u{FE45}",
            Self::WhiteSesameDot => "\u{FE46}",
            Self::Fisheye => "\u{25C9}",
            Self::BlackCircle => "\u{25CF}",
            Self::SmallBlackCircle => "\u{2022}",
            Self::Bullseye => "\u{25CE}",
            Self::BlackTriangle => "\u{25B2}",
            Self::WhiteTriangle => "\u{25B3}",
            Self::WhiteCircle => "\u{25CB}",
            Self::SmallWhiteCircle => "\u{25E6}",
            Self::Custom => return None,
        })
    }
}

/// Longest custom kenten mark kept, in characters.
pub const KENTEN_MARK_MAX_CHARS: usize = 8;

/// Text of the kenten mark for `kind` and stored `custom` character (custom
/// marks are cut to 8 non-control characters; empty falls back to sesame dot).
pub fn kenten_mark(kind: KentenKind, custom: &str) -> String {
    let custom_text = || -> String {
        custom
            .chars()
            .filter(|ch| !ch.is_control())
            .take(KENTEN_MARK_MAX_CHARS)
            .collect()
    };
    let text = match kind {
        KentenKind::Custom => custom_text(),
        KentenKind::SesameDot if !custom.is_empty() => custom_text(),
        other => other.mark().unwrap_or_default().to_string(),
    };
    if text.is_empty() {
        "\u{FE45}".to_string()
    } else {
        text
    }
}

/// Side of the character where kenten sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KentenPosition {
    #[default]
    AboveRight,
    BelowLeft,
}

/// Placement along the character box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KentenAlignment {
    #[default]
    Center,
    Start,
}

/// Resolved kenten settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KentenSpec {
    #[serde(default)]
    pub kind: KentenKind,
    #[serde(default)]
    pub custom: String,
    /// Mark size in points; `None` is half the character size.
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default = "default_scale")]
    pub x_scale: f64,
    #[serde(default = "default_scale")]
    pub y_scale: f64,
    /// Points between character em box and mark box.
    #[serde(default)]
    pub distance: f64,
    #[serde(default)]
    pub position: KentenPosition,
    #[serde(default)]
    pub alignment: KentenAlignment,
}

impl Default for KentenSpec {
    fn default() -> Self {
        Self {
            kind: KentenKind::SesameDot,
            custom: String::new(),
            size: None,
            x_scale: 1.0,
            y_scale: 1.0,
            distance: 0.0,
            position: KentenPosition::AboveRight,
            alignment: KentenAlignment::Center,
        }
    }
}

/// One placed kenten mark relative to its character box origin.
#[derive(Debug, Clone, PartialEq)]
pub struct KentenPlacement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub mark: String,
    pub font_size: f64,
}

/// Lays out kenten marks for character advances at `char_size` points.
/// Horizontal text places marks above/below; vertical text places them
/// right/left of the em box.
pub fn layout_kenten(
    char_advances: &[f64],
    char_size: f64,
    spec: &KentenSpec,
    horizontal: bool,
) -> Result<Vec<KentenPlacement>> {
    if !char_size.is_finite()
        || char_size <= 0.0
        || !spec.x_scale.is_finite()
        || spec.x_scale <= 0.0
        || !spec.y_scale.is_finite()
        || spec.y_scale <= 0.0
        || !spec.distance.is_finite()
    {
        return Err(ModelError::Validation(
            "kenten requires positive finite char size and scales".to_string(),
        ));
    }
    if spec
        .size
        .is_some_and(|size| !size.is_finite() || size <= 0.0)
    {
        return Err(ModelError::Validation(
            "kenten size must be positive finite".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(char_advances.len());
    let mark = kenten_mark(spec.kind, &spec.custom);
    let size = spec
        .size
        .filter(|size| size.is_finite() && *size > 0.0)
        .map(|size| size.clamp(0.1, 1296.0))
        .unwrap_or(char_size * 0.5);
    let width = size * spec.x_scale;
    let height = size * spec.y_scale;
    for advance in char_advances {
        if !advance.is_finite() || *advance < 0.0 {
            return Err(ModelError::Validation(
                "kenten advances must be finite and non-negative".to_string(),
            ));
        }
        if *advance == 0.0 {
            out.push(KentenPlacement {
                x: 0.0,
                y: 0.0,
                width,
                height,
                mark: mark.clone(),
                font_size: size,
            });
            continue;
        }
        if horizontal {
            let x = match spec.alignment {
                KentenAlignment::Center => (advance - width) / 2.0,
                KentenAlignment::Start => 0.0,
            };
            let y = match spec.position {
                KentenPosition::AboveRight => -(height + spec.distance),
                KentenPosition::BelowLeft => spec.distance,
            };
            out.push(KentenPlacement {
                x,
                y,
                width,
                height,
                mark: mark.clone(),
                font_size: size,
            });
        } else {
            let y = match spec.alignment {
                KentenAlignment::Center => (advance - height) / 2.0,
                KentenAlignment::Start => 0.0,
            };
            let x = match spec.position {
                KentenPosition::AboveRight => char_size + spec.distance,
                KentenPosition::BelowLeft => -(width + spec.distance),
            };
            out.push(KentenPlacement {
                x,
                y,
                width,
                height,
                mark: mark.clone(),
                font_size: size,
            });
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Warichu
// ---------------------------------------------------------------------------

/// Alignment of warichu rows inside the run block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarichuAlignment {
    #[default]
    Auto,
    Left,
    Center,
    Right,
    Justify,
}

/// Warichu settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WarichuSpec {
    /// Preferred number of rows (2 default; capped by glyph count).
    #[serde(default = "default_warichu_lines")]
    pub lines: u32,
    #[serde(default)]
    pub alignment: WarichuAlignment,
    /// Row font size; `None` uses half the parent size.
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default)]
    pub line_gap: f64,
}

fn default_warichu_lines() -> u32 {
    2
}

impl Default for WarichuSpec {
    fn default() -> Self {
        Self {
            lines: 2,
            alignment: WarichuAlignment::Auto,
            size: None,
            line_gap: 0.0,
        }
    }
}

/// One warichu row range over glyph indices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WarichuRow {
    pub start: usize,
    pub end: usize,
    pub width: f64,
}

/// Result of laying out a warichu run.
#[derive(Debug, Clone, PartialEq)]
pub struct WarichuLayout {
    pub rows: Vec<WarichuRow>,
    pub line_size: f64,
    pub line_gap: f64,
    pub total_width: f64,
    pub height: f64,
    pub alignment: WarichuAlignment,
}

/// Splits a warichu run into balanced rows minimizing the sum of squared row
/// widths. Returns `None` when the advances are invalid or empty.
pub fn layout_warichu(
    glyph_advances: &[f64],
    parent_size: f64,
    spec: &WarichuSpec,
) -> Result<WarichuLayout> {
    if !parent_size.is_finite() || parent_size <= 0.0 {
        return Err(ModelError::Validation(
            "warichu parent size must be positive finite".to_string(),
        ));
    }
    if !spec.line_gap.is_finite() || spec.line_gap < 0.0 {
        return Err(ModelError::Validation(
            "warichu line gap must be finite and non-negative".to_string(),
        ));
    }
    if spec.lines == 0 {
        return Err(ModelError::Validation(
            "warichu needs at least one row".to_string(),
        ));
    }
    if spec
        .size
        .is_some_and(|size| !size.is_finite() || size <= 0.0)
    {
        return Err(ModelError::Validation(
            "warichu size must be positive finite".to_string(),
        ));
    }
    let _total = check_advances(glyph_advances, "warichu")?;
    let n = glyph_advances.len();
    let rows_wanted = (spec.lines as usize).min(n).max(1);
    let mut prefix = vec![0.0f64; n + 1];
    for (index, advance) in glyph_advances.iter().enumerate() {
        prefix[index + 1] = prefix[index] + advance;
    }
    let width = |start: usize, end: usize| prefix[end] - prefix[start];
    let mut dp = vec![vec![f64::INFINITY; n + 1]; rows_wanted + 1];
    let mut previous = vec![vec![0usize; n + 1]; rows_wanted + 1];
    dp[0][0] = 0.0;
    for row in 1..=rows_wanted {
        for end in 1..=n {
            for start in 0..end {
                let prior = dp[row - 1][start];
                if !prior.is_finite() {
                    continue;
                }
                let row_width = width(start, end);
                let cost = prior + row_width * row_width;
                if cost < dp[row][end] - 1e-9 {
                    dp[row][end] = cost;
                    previous[row][end] = start;
                }
            }
        }
    }
    let mut best_rows = 0usize;
    let mut best_cost = f64::INFINITY;
    for (row, costs) in dp.iter().enumerate().skip(1) {
        if costs[n] < best_cost - 1e-9 {
            best_cost = costs[n];
            best_rows = row;
        }
    }
    if best_rows == 0 {
        return Ok(WarichuLayout {
            rows: vec![WarichuRow {
                start: 0,
                end: n,
                width: width(0, n),
            }],
            line_size: spec.size.unwrap_or(parent_size * 0.5),
            line_gap: spec.line_gap,
            total_width: width(0, n),
            height: spec.size.unwrap_or(parent_size * 0.5),
            alignment: spec.alignment,
        });
    }
    let mut ranges = Vec::new();
    let mut end = n;
    let mut row = best_rows;
    while end > 0 && row > 0 {
        let start = previous[row][end];
        ranges.push(WarichuRow {
            start,
            end,
            width: width(start, end),
        });
        end = start;
        row -= 1;
    }
    ranges.reverse();
    let total_width = ranges.iter().map(|row| row.width).fold(0.0f64, f64::max);
    let line_size = spec.size.unwrap_or(parent_size * 0.5);
    let height =
        ranges.len() as f64 * line_size + (ranges.len().saturating_sub(1)) as f64 * spec.line_gap;
    Ok(WarichuLayout {
        rows: ranges,
        line_size,
        line_gap: spec.line_gap,
        total_width,
        height,
        alignment: spec.alignment,
    })
}

// ---------------------------------------------------------------------------
// Mojikumi
// ---------------------------------------------------------------------------

/// Mojikumi compression settings and amounts (in em fractions).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MojikumiSettings {
    pub compress_opening: bool,
    pub compress_closing: bool,
    pub compress_middle_dot: bool,
    pub trim_ideographic_space: bool,
    /// Closing punctuation trailing trim at line end / between punctuation.
    pub punctuation_shrink_em: f64,
    /// Middle dot compression.
    pub middle_dot_shrink_em: f64,
    /// Ideographic space shrink capacity.
    pub ideographic_space_shrink_em: f64,
    /// Ideographic space stretch capacity.
    pub ideographic_space_stretch_em: f64,
}

impl Default for MojikumiSettings {
    fn default() -> Self {
        Self {
            compress_opening: true,
            compress_closing: true,
            compress_middle_dot: true,
            trim_ideographic_space: true,
            punctuation_shrink_em: 0.5,
            middle_dot_shrink_em: 0.25,
            ideographic_space_shrink_em: 0.5,
            ideographic_space_stretch_em: 0.5,
        }
    }
}

/// Per-character mojikumi metrics.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MojikumiMetrics {
    /// Natural advance before trimming.
    pub advance: f64,
    /// Adjustable shrink capacity (points).
    pub shrink: f64,
    /// Adjustable stretch capacity (points).
    pub stretch: f64,
    /// Leading blank removed when the glyph starts a line.
    pub leading_trim: f64,
    /// Trailing blank removed when the glyph ends a line.
    pub trailing_trim: f64,
}

/// Whether `ch` is full-width opening punctuation.
pub fn is_opening_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '（' | '「'
            | '『'
            | '【'
            | '〔'
            | '〈'
            | '《'
            | '｛'
            | '［'
            | '〘'
            | '〖'
            | '‘'
            | '“'
            | '('
            | '['
            | '{'
    )
}

/// Whether `ch` is full-width closing punctuation.
pub fn is_closing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '、' | '。'
            | '，'
            | '．'
            | '・'
            | '：'
            | '；'
            | '？'
            | '！'
            | '）'
            | '」'
            | '』'
            | '】'
            | '〕'
            | '〉'
            | '》'
            | '｝'
            | '］'
            | '〙'
            | '〗'
            | '’'
            | '”'
            | ')'
            | ']'
            | '}'
            | ','
            | '.'
            | ':'
            | ';'
            | '?'
            | '!'
    )
}

/// Computes default JLReq/InDesign-style mojikumi metrics for one character.
pub fn mojikumi_metrics(
    ch: char,
    advance: f64,
    em: f64,
    at_line_start: bool,
    at_line_end: bool,
    adjacent_punctuation: bool,
    settings: &MojikumiSettings,
) -> MojikumiMetrics {
    if !advance.is_finite() || !em.is_finite() || advance <= 0.0 || em <= 0.0 {
        return MojikumiMetrics::default();
    }
    let mut metrics = MojikumiMetrics {
        advance,
        ..MojikumiMetrics::default()
    };
    if ch == '\u{3000}' && settings.trim_ideographic_space {
        metrics.shrink = (em * settings.ideographic_space_shrink_em.max(0.0)).min(advance);
        metrics.stretch = em * settings.ideographic_space_stretch_em.max(0.0);
        return metrics;
    }
    if ch == '・' && settings.compress_middle_dot {
        metrics.shrink = (em * settings.middle_dot_shrink_em.max(0.0)).min(advance);
        return metrics;
    }
    if is_opening_punctuation(ch) && settings.compress_opening {
        if at_line_start {
            metrics.leading_trim = (em * settings.punctuation_shrink_em.max(0.0)).min(advance);
        }
        return metrics;
    }
    if is_closing_punctuation(ch) && settings.compress_closing {
        let amount = (em * settings.punctuation_shrink_em.max(0.0)).min(advance);
        if at_line_end {
            metrics.trailing_trim = amount;
        }
        if adjacent_punctuation {
            metrics.shrink = amount;
        }
    }
    metrics
}

// ---------------------------------------------------------------------------
// Shatai (oblique)
// ---------------------------------------------------------------------------

/// Shatai (Japanese phototypesetting oblique) transform.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shatai {
    /// Compression across the angle as a fraction of the em (`0 < m <= 0.9`).
    pub magnification: f64,
    /// Degrees counter-clockwise from the line direction, in `[0, 180)`.
    pub angle: f64,
    pub adjust_rotation: bool,
    pub adjust_tsume: bool,
}

/// Largest compression kept: the em box never collapses to a line.
pub const MAX_SHATAI_MAGNIFICATION: f64 = 0.9;

impl Shatai {
    /// Builds shatai from a magnification percentage (`0` disables), angle and
    /// adjustment flags. Returns `None` when the magnification is off/invalid.
    pub fn from_percent(
        percent: f64,
        angle: f64,
        adjust_rotation: bool,
        adjust_tsume: bool,
    ) -> Option<Self> {
        if !percent.is_finite() || percent <= 0.0 {
            return None;
        }
        let angle = if angle.is_finite() {
            angle.rem_euclid(180.0)
        } else {
            45.0
        };
        Some(Self {
            magnification: (percent / 100.0).min(MAX_SHATAI_MAGNIFICATION),
            angle,
            adjust_rotation,
            adjust_tsume,
        })
    }

    /// Linear part in glyph space (y up) as `[a, b, c, d]` where
    /// `x' = a x + c y` and `y' = b x + d y`.
    pub fn linear(&self, along_y: bool) -> [f64; 4] {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let m = self.magnification;
        let (a, b, cc, d) = (
            1.0 - m * sin * sin,
            m * sin * cos,
            m * sin * cos,
            1.0 - m * cos * cos,
        );
        if !self.adjust_rotation {
            return [a, b, cc, d];
        }
        let phi = if along_y { cc.atan2(d) } else { -b.atan2(a) };
        let (sp, cp) = phi.sin_cos();
        [
            cp * a - sp * b,
            sp * a + cp * b,
            cp * cc - sp * d,
            sp * cc + cp * d,
        ]
    }

    /// Em box extent along the line after the transform, relative to before
    /// (the advance factor of Adjust Tsume). `w`, `h`: em box width/height.
    pub fn extent(&self, along_y: bool, w: f64, h: f64) -> f64 {
        let [a, b, c, d] = self.linear(along_y);
        if along_y {
            if h <= 0.0 {
                1.0
            } else {
                (b.abs() * w + d.abs() * h) / h
            }
        } else if w <= 0.0 {
            1.0
        } else {
            (a.abs() * w + c.abs() * h) / w
        }
    }
}

// ---------------------------------------------------------------------------
// Grid (gyoudori 行取り)
// ---------------------------------------------------------------------------

/// Most grid lines one line or paragraph takes (input-derived bound).
pub const MAX_GYOUDORI: u32 = 100;

/// Point of a line placed on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CharacterAlignment {
    #[default]
    Baseline,
    EmTop,
    EmCenter,
    EmBottom,
    IcfTop,
    IcfBottom,
}

/// Grid band placement request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridBand {
    /// Block's first reference point without the grid.
    pub natural: f64,
    /// Highest the first reference point may go.
    pub floor: f64,
    /// First grid line not taken by earlier lines.
    pub free: Option<f64>,
    /// Space before still to add.
    pub pending: f64,
    /// Gyoudori is fixed: band starts right after the previous one.
    pub fixed: bool,
    /// Grid lines the band takes (1 for an ordinary line).
    pub lines: u32,
    /// From first to last reference point (0 for one line).
    pub span: f64,
    /// Frame-grid placement at the band reference instead of the first line.
    pub at_reference: bool,
}

/// Grid lines a block of reference points `span` apart needs, at least `n`.
pub fn gyoudori_lines(span: f64, increment: f64, requested: u32) -> u32 {
    let need = if increment > 0.0 && span.is_finite() && span > 0.0 {
        (span / increment + 1e-6).floor() + 1.0
    } else {
        1.0
    };
    let need = need.min(f64::from(MAX_GYOUDORI)) as u32;
    need.max(requested).clamp(1, MAX_GYOUDORI)
}

fn grid_index_at(y: f64, start: f64, increment: f64) -> f64 {
    ((y - start) / increment - 1e-6).ceil()
}

/// Places a band on the grid `(start, increment)` and returns the block's
/// first reference point paired with the next free grid line.
pub fn place_band(grid: (f64, f64), reference: CharacterAlignment, band: &GridBand) -> (f64, f64) {
    let (start, increment) = grid;
    if !increment.is_finite() || increment <= 0.0 {
        return (band.natural, band.natural);
    }
    let lines = f64::from(band.lines.clamp(1, MAX_GYOUDORI));
    let room = ((lines - 1.0) * increment - band.span).max(0.0);
    let offset = match reference {
        CharacterAlignment::EmTop | CharacterAlignment::IcfTop => 0.0,
        CharacterAlignment::EmCenter => room / 2.0,
        CharacterAlignment::Baseline
        | CharacterAlignment::EmBottom
        | CharacterAlignment::IcfBottom => room,
    };
    let from_natural = grid_index_at(
        band.natural - if band.at_reference { offset } else { 0.0 },
        start,
        increment,
    );
    let k = match band.free {
        Some(y) if band.fixed => grid_index_at(y + band.pending.max(0.0), start, increment),
        Some(y) => from_natural.max(grid_index_at(y, start, increment)),
        None => from_natural,
    };
    let k = k.max(grid_index_at(band.floor - offset, start, increment));
    let first = start + k * increment;
    (first + offset, first + lines * increment)
}
