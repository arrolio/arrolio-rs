//! Style definitions, registries and YAML loading mirroring Ruby
//! `Arrolio::Style::Definition`, `Arrolio::Style::Registry` and
//! `Arrolio::Style::Loader`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::common::{TextCombineUpright, TextOrientation, WritingMode};
use crate::error::{ModelError, Result};

/// A YAML-shaped scalar style attribute. Ruby symbols are represented as
/// plain strings.
#[derive(Debug, Clone, PartialEq)]
pub enum StyleValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl StyleValue {
    /// Converts a JSON/YAML value into a style scalar. Collections fall back
    /// to their JSON text representation.
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => StyleValue::Null,
            Value::Bool(flag) => StyleValue::Bool(*flag),
            Value::Number(number) => {
                if let Some(integer) = number.as_i64() {
                    StyleValue::Int(integer)
                } else if let Some(float) = number.as_f64() {
                    StyleValue::Float(float)
                } else {
                    StyleValue::Str(number.to_string())
                }
            }
            Value::String(text) => StyleValue::Str(text.clone()),
            other => StyleValue::Str(other.to_string()),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            StyleValue::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            StyleValue::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            StyleValue::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            StyleValue::Float(value) => Some(*value),
            StyleValue::Int(value) => Some(*value as f64),
            _ => None,
        }
    }
}

impl From<&str> for StyleValue {
    fn from(value: &str) -> Self {
        StyleValue::Str(value.to_string())
    }
}

impl From<String> for StyleValue {
    fn from(value: String) -> Self {
        StyleValue::Str(value)
    }
}

impl From<bool> for StyleValue {
    fn from(value: bool) -> Self {
        StyleValue::Bool(value)
    }
}

impl From<i64> for StyleValue {
    fn from(value: i64) -> Self {
        StyleValue::Int(value)
    }
}

impl From<f64> for StyleValue {
    fn from(value: f64) -> Self {
        StyleValue::Float(value)
    }
}

/// Ruby truthiness rule for keep flags: `true`, `"true"`, `"always"`, and
/// positive integers are true; everything else is false.
pub fn truthy(value: &StyleValue) -> bool {
    match value {
        StyleValue::Bool(true) => true,
        StyleValue::Str(text) if text == "true" || text == "always" => true,
        StyleValue::Int(integer) => *integer > 0,
        _ => false,
    }
}

pub fn string_value(value: &StyleValue) -> String {
    match value {
        StyleValue::Null => String::new(),
        StyleValue::Bool(flag) => flag.to_string(),
        StyleValue::Int(integer) => integer.to_string(),
        StyleValue::Float(float) => ruby_float_to_s(*float),
        StyleValue::Str(text) => text.clone(),
    }
}

pub fn float_value(value: &StyleValue) -> f64 {
    match value {
        StyleValue::Null => 0.0,
        StyleValue::Int(integer) => *integer as f64,
        StyleValue::Float(float) => *float,
        StyleValue::Str(text) => ruby_to_f(text),
        StyleValue::Bool(_) => 0.0,
    }
}

pub fn int_value(value: &StyleValue) -> i64 {
    match value {
        StyleValue::Null => 0,
        StyleValue::Int(integer) => *integer,
        StyleValue::Float(float) => *float as i64,
        StyleValue::Str(text) => ruby_to_i(text),
        StyleValue::Bool(_) => 0,
    }
}

/// Ruby `String#to_f`: parses the longest numeric prefix, returning 0.0 on
/// failure.
pub(crate) fn ruby_to_f(text: &str) -> f64 {
    match leading_number(text) {
        Some(prefix) => prefix.parse::<f64>().unwrap_or(0.0),
        None => 0.0,
    }
}

/// Ruby `String#to_i`: parses the longest integer prefix, returning 0 on
/// failure.
pub(crate) fn ruby_to_i(text: &str) -> i64 {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let start = index;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        index += 1;
    }
    let digits_start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == digits_start {
        return 0;
    }
    text[start..index].parse::<i64>().unwrap_or(0)
}

fn leading_number(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let start = index;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        index += 1;
    }
    let integer_start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    let mut has_digit = index > integer_start;
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        let fraction_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index > fraction_start {
            has_digit = true;
        }
    }
    if !has_digit {
        return None;
    }
    let exponent_start = index;
    if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
        let mut cursor = index + 1;
        if cursor < bytes.len() && (bytes[cursor] == b'+' || bytes[cursor] == b'-') {
            cursor += 1;
        }
        let digits_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor > digits_start {
            index = cursor;
        } else {
            index = exponent_start;
        }
    }
    let prefix = &text[start..index];
    if prefix.ends_with('.') {
        Some(&text[start..index - 1])
    } else {
        Some(prefix)
    }
}

fn ruby_float_to_s(value: f64) -> String {
    if value.is_finite() && value.trunc() == value && value.abs() < 1e16 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

/// Ruby `Arrolio::Style::Definition`: an immutable style value object.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub font_name: String,
    /// Font fallback chain tried per character when the primary font has
    /// no glyph for it (`font_fallbacks` / `font-fallbacks`). Empty means
    /// no fallback chain.
    pub font_fallbacks: Vec<String>,
    pub font_size: f64,
    pub fill_color: Option<StyleValue>,
    pub stroke_color: Option<StyleValue>,
    pub line_spacing: f64,
    pub align: String,
    pub valign: String,
    pub margin_top: f64,
    pub margin_right: f64,
    pub margin_bottom: f64,
    pub margin_left: f64,
    pub padding_top: f64,
    pub padding_right: f64,
    pub padding_bottom: f64,
    pub padding_left: f64,
    pub character_spacing: f64,
    pub word_spacing: f64,
    pub line_break: String,
    pub keep_together: bool,
    pub page_break_before: bool,
    pub page_break_after: bool,
    pub keep_with_next: bool,
    pub widows: i64,
    pub orphans: i64,
    pub parent: Option<String>,
    pub underline: bool,
    /// Overline rule decoration (`overline: true`).
    pub overline: bool,
    /// Emphasis marks — 著重號 (`emphasis_dot: true`).
    pub emphasis_dot: bool,
    /// Wavy underline — 波浪線 (`wavy: true`).
    pub wavy: bool,
    /// Side line — 專名號 / 書名號 (`side_line: under | over | left |
    /// right | ...`), or `true` for the horizontal default `under`.
    pub side_line: Option<String>,
    /// Writing mode (`writing_mode` / `writing-mode`): `lr_tb`, `rl_tb`,
    /// `tb_rl`, `tb_lr` or the CSS spellings `horizontal-tb`,
    /// `vertical-rl`, `vertical-lr`.
    pub writing_mode: Option<WritingMode>,
    /// Vertical text orientation (`text_orientation` / `text-orientation`):
    /// `mixed`, `upright` or `sideways`.
    pub text_orientation: Option<TextOrientation>,
    /// Tate-chu-yoko combination (`text_combine_upright` /
    /// `text-combine-upright`): `all`, `digits`, or `digits N`.
    pub text_combine_upright: Option<TextCombineUpright>,
    /// Han–Latin automatic spacing (中西文間隔; `text_autospace` /
    /// `text-autospace: ideograph-alpha`): a quarter-em gap between a
    /// Han ideograph and an adjacent Latin letter/digit. Default off.
    pub text_autospace: bool,
    /// Horizontal pair kerning (`font_kerning` / `font-kerning`, CSS
    /// `normal`/`auto` → true, `none` → false): applies the font's
    /// OpenType `kern` feature (GPOS PairPos or legacy `kern` table) to
    /// adjacent character pairs. Default off.
    pub font_kerning: bool,
    /// Dictionary hyphenation (`hyphenate` / `hyphens: auto`): allow line
    /// breaks inside words at hyphenator break points, inserting a hyphen
    /// at the line end. Opt-in; default off.
    pub hyphenate: bool,
    /// Language tag selecting a registered hyphenation pattern set
    /// (`hyphenation_lang` / `hyphenation-lang`), e.g. `en`. `None` when
    /// unset; no built-in dictionaries are registered by default.
    pub hyphenation_lang: Option<String>,
    /// Named page (`page: <name>`): the named page master this style's
    /// flowables switch to. `None` when unset or `auto`.
    pub page: Option<String>,
    /// Running element name (`position: running(<name>)`): the flowable is
    /// lifted out of flow into the named running element.
    pub running: Option<String>,
    pub text_transform: Option<StyleValue>,
}

impl Default for Definition {
    fn default() -> Self {
        Definition {
            font_name: "Helvetica".to_string(),
            font_fallbacks: Vec::new(),
            font_size: 12.0,
            fill_color: None,
            stroke_color: None,
            line_spacing: 1.2,
            align: "left".to_string(),
            valign: "top".to_string(),
            margin_top: 0.0,
            margin_right: 0.0,
            margin_bottom: 0.0,
            margin_left: 0.0,
            padding_top: 0.0,
            padding_right: 0.0,
            padding_bottom: 0.0,
            padding_left: 0.0,
            character_spacing: 0.0,
            word_spacing: 0.0,
            line_break: "greedy".to_string(),
            keep_together: false,
            page_break_before: false,
            page_break_after: false,
            keep_with_next: false,
            widows: 1,
            orphans: 1,
            parent: None,
            underline: false,
            overline: false,
            emphasis_dot: false,
            wavy: false,
            side_line: None,
            writing_mode: None,
            text_orientation: None,
            text_combine_upright: None,
            text_autospace: false,
            font_kerning: false,
            hyphenate: false,
            hyphenation_lang: None,
            page: None,
            running: None,
            text_transform: None,
        }
    }
}

impl Definition {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a definition from a style attribute map, applying the Ruby
    /// defaults for unspecified keys and coercing values like
    /// `Definition#initialize`.
    pub fn from_map(attrs: &BTreeMap<String, StyleValue>) -> Self {
        let mut merged: BTreeMap<String, StyleValue> = default_map();
        for (key, value) in attrs {
            merged.insert(normalized_style_key(key).to_string(), value.clone());
        }
        let get = |key: &str| merged.get(key).cloned().unwrap_or(StyleValue::Null);
        let float = |key: &str| float_value(&get(key));
        let flag = |key: &str| truthy(&get(key));
        let optional = |key: &str| match get(key) {
            StyleValue::Null => None,
            value => Some(value),
        };
        Definition {
            font_name: string_value(&get("font_name")),
            font_fallbacks: font_fallbacks_value(&get("font_fallbacks")),
            font_size: float("font_size"),
            fill_color: optional("fill_color"),
            stroke_color: optional("stroke_color"),
            line_spacing: float("line_spacing"),
            align: string_value(&get("align")),
            valign: string_value(&get("valign")),
            margin_top: float("margin_top"),
            margin_right: float("margin_right"),
            margin_bottom: float("margin_bottom"),
            margin_left: float("margin_left"),
            padding_top: float("padding_top"),
            padding_right: float("padding_right"),
            padding_bottom: float("padding_bottom"),
            padding_left: float("padding_left"),
            character_spacing: float("character_spacing"),
            word_spacing: float("word_spacing"),
            line_break: string_value(&get("line_break")),
            keep_together: flag("keep_together"),
            page_break_before: flag("page_break_before"),
            page_break_after: flag("page_break_after"),
            keep_with_next: flag("keep_with_next"),
            widows: int_value(&get("widows")),
            orphans: int_value(&get("orphans")),
            parent: match get("parent") {
                StyleValue::Null => None,
                value => Some(string_value(&value)),
            },
            underline: flag("underline"),
            overline: flag("overline"),
            emphasis_dot: flag("emphasis_dot"),
            wavy: flag("wavy"),
            side_line: side_line_value(&get("side_line")),
            writing_mode: writing_mode_value(&get("writing_mode")),
            text_orientation: text_orientation_value(&get("text_orientation")),
            text_combine_upright: text_combine_upright_value(&get("text_combine_upright")),
            text_autospace: text_autospace_value(&get("text_autospace")),
            font_kerning: font_kerning_value(&get("font_kerning")),
            hyphenate: hyphenate_value(&get("hyphenate")),
            hyphenation_lang: hyphenation_lang_value(&get("hyphenation_lang")),
            page: page_value(&get("page")),
            running: running_value(&get("running")),
            text_transform: optional("text_transform"),
        }
    }

    pub fn from_pairs<I, K>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, StyleValue)>,
        K: Into<String>,
    {
        let mut attrs = BTreeMap::new();
        for (key, value) in pairs {
            attrs.insert(key.into(), value);
        }
        Self::from_map(&attrs)
    }

    /// Returns a new definition with the overrides merged over `self`
    /// (Ruby `Definition#with`).
    pub fn with<I, K>(&self, overrides: I) -> Self
    where
        I: IntoIterator<Item = (K, StyleValue)>,
        K: Into<String>,
    {
        let mut attrs = self.to_map();
        for (key, value) in overrides {
            attrs.insert(key.into(), value);
        }
        Self::from_map(&attrs)
    }

    pub fn space_before(&self) -> f64 {
        self.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.margin_bottom
    }

    /// `fill_color` when it is a string, mirroring the Ruby emitter's
    /// `style.fill_color if style.fill_color.is_a?(String)` projection
    /// onto the PSM style `color` field.
    pub fn fill_color_string(&self) -> Option<String> {
        self.fill_color
            .as_ref()
            .and_then(StyleValue::as_str)
            .map(str::to_string)
    }

    /// Returns the full attribute map (`Definition#to_h` shape).
    pub fn to_map(&self) -> BTreeMap<String, StyleValue> {
        let mut map = BTreeMap::new();
        map.insert(
            "font_name".to_string(),
            StyleValue::Str(self.font_name.clone()),
        );
        map.insert(
            "font_fallbacks".to_string(),
            StyleValue::Str(self.font_fallbacks.join(", ")),
        );
        map.insert("font_size".to_string(), StyleValue::Float(self.font_size));
        map.insert(
            "fill_color".to_string(),
            self.fill_color.clone().unwrap_or(StyleValue::Null),
        );
        map.insert(
            "stroke_color".to_string(),
            self.stroke_color.clone().unwrap_or(StyleValue::Null),
        );
        map.insert(
            "line_spacing".to_string(),
            StyleValue::Float(self.line_spacing),
        );
        map.insert("align".to_string(), StyleValue::Str(self.align.clone()));
        map.insert("valign".to_string(), StyleValue::Str(self.valign.clone()));
        for (key, value) in [
            ("margin_top", self.margin_top),
            ("margin_right", self.margin_right),
            ("margin_bottom", self.margin_bottom),
            ("margin_left", self.margin_left),
            ("padding_top", self.padding_top),
            ("padding_right", self.padding_right),
            ("padding_bottom", self.padding_bottom),
            ("padding_left", self.padding_left),
            ("character_spacing", self.character_spacing),
            ("word_spacing", self.word_spacing),
        ] {
            map.insert(key.to_string(), StyleValue::Float(value));
        }
        map.insert(
            "line_break".to_string(),
            StyleValue::Str(self.line_break.clone()),
        );
        for (key, value) in [
            ("keep_together", self.keep_together),
            ("page_break_before", self.page_break_before),
            ("page_break_after", self.page_break_after),
            ("keep_with_next", self.keep_with_next),
        ] {
            map.insert(key.to_string(), StyleValue::Bool(value));
        }
        map.insert("widows".to_string(), StyleValue::Int(self.widows));
        map.insert("orphans".to_string(), StyleValue::Int(self.orphans));
        map.insert(
            "parent".to_string(),
            match &self.parent {
                Some(parent) => StyleValue::Str(parent.clone()),
                None => StyleValue::Null,
            },
        );
        map.insert("underline".to_string(), StyleValue::Bool(self.underline));
        map.insert("overline".to_string(), StyleValue::Bool(self.overline));
        map.insert(
            "emphasis_dot".to_string(),
            StyleValue::Bool(self.emphasis_dot),
        );
        map.insert("wavy".to_string(), StyleValue::Bool(self.wavy));
        map.insert(
            "side_line".to_string(),
            match &self.side_line {
                Some(side) => StyleValue::Str(side.clone()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "writing_mode".to_string(),
            match self.writing_mode {
                Some(mode) => StyleValue::Str(mode.as_str().to_string()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "text_orientation".to_string(),
            match self.text_orientation {
                Some(orientation) => StyleValue::Str(orientation.as_str().to_string()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "text_combine_upright".to_string(),
            match self.text_combine_upright {
                Some(combine) => StyleValue::Str(combine.css_value()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "text_autospace".to_string(),
            StyleValue::Bool(self.text_autospace),
        );
        map.insert(
            "font_kerning".to_string(),
            StyleValue::Bool(self.font_kerning),
        );
        map.insert("hyphenate".to_string(), StyleValue::Bool(self.hyphenate));
        map.insert(
            "hyphenation_lang".to_string(),
            match &self.hyphenation_lang {
                Some(lang) => StyleValue::Str(lang.clone()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "page".to_string(),
            match &self.page {
                Some(page) => StyleValue::Str(page.clone()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "running".to_string(),
            match &self.running {
                Some(running) => StyleValue::Str(running.clone()),
                None => StyleValue::Null,
            },
        );
        map.insert(
            "text_transform".to_string(),
            self.text_transform.clone().unwrap_or(StyleValue::Null),
        );
        map
    }
}

/// Normalizes hyphenated style attribute keys (`writing-mode`,
/// `text-orientation`, `text-combine-upright`) to their `snake_case`
/// field spellings.
fn normalized_style_key(key: &str) -> &str {
    match key {
        "font-fallbacks" => "font_fallbacks",
        "writing-mode" => "writing_mode",
        "text-orientation" => "text_orientation",
        "text-combine-upright" => "text_combine_upright",
        "text-autospace" => "text_autospace",
        "font-kerning" => "font_kerning",
        "hyphens" => "hyphenate",
        "hyphenation-lang" => "hyphenation_lang",
        "page-name" => "page",
        other => other,
    }
}

/// Normalizes the `font_fallbacks` style attribute (`font_fallbacks` or
/// `font-fallbacks`): accepts a YAML/JSON list (arriving as the JSON
/// array text from [`StyleValue::from_json`]) or a comma-separated
/// string. Blank entries are dropped; blank/unset values yield an empty
/// chain.
fn font_fallbacks_value(value: &StyleValue) -> Vec<String> {
    match value {
        StyleValue::Null => Vec::new(),
        StyleValue::Str(text) => parse_font_fallbacks_text(text),
        other => parse_font_fallbacks_text(&string_value(other)),
    }
}

fn parse_font_fallbacks_text(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        if let Ok(serde_json::Value::Array(items)) =
            serde_json::from_str::<serde_json::Value>(trimmed)
        {
            return items
                .iter()
                .filter_map(|item| item.as_str())
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect();
        }
    }
    trimmed
        .split(',')
        .map(|item| {
            item.trim()
                .trim_matches(|character| character == '"' || character == '\'')
                .trim()
                .to_string()
        })
        .filter(|item| !item.is_empty())
        .collect()
}

/// Normalizes the `text_autospace` style attribute (`text_autospace` or
/// `text-autospace`): `true`, `auto`, `normal`, `ideograph-alpha` and
/// `ideograph-numeric` (including combinations) enable Han–Latin
/// automatic spacing; `false`/`none`/`no-autospace`/blank disable it.
fn text_autospace_value(value: &StyleValue) -> bool {
    match value {
        StyleValue::Null => false,
        StyleValue::Bool(flag) => *flag,
        StyleValue::Str(text) => {
            let lower = text.trim().to_ascii_lowercase();
            match lower.as_str() {
                "" | "false" | "none" | "no-autospace" | "off" => false,
                "true" | "auto" | "on" | "normal" | "yes" => true,
                other => other
                    .split_whitespace()
                    .any(|token| token.starts_with("ideograph-")),
            }
        }
        other => truthy(other),
    }
}

/// Normalizes the `font_kerning` style attribute (`font_kerning` or
/// `font-kerning`): `true`, `"true"`, `"auto"`, `"normal"`, `"on"` and
/// `"yes"` enable pair kerning; `false`/`"none"`/`"off"`/blank disable it.
fn font_kerning_value(value: &StyleValue) -> bool {
    match value {
        StyleValue::Null => false,
        StyleValue::Bool(flag) => *flag,
        StyleValue::Str(text) => {
            let lower = text.trim().to_ascii_lowercase();
            match lower.as_str() {
                "" | "false" | "none" | "off" | "no" => false,
                "true" | "auto" | "normal" | "on" | "yes" => true,
                _ => false,
            }
        }
        other => truthy(other),
    }
}

/// Normalizes the `hyphenate` style attribute (`hyphenate`, `hyphens`):
/// `true`, `"true"`, `"auto"`, `"always"`, `"on"` and `"yes"` enable
/// dictionary hyphenation; `false`/`"none"`/`"manual"`/`"off"`/blank
/// disable it.
fn hyphenate_value(value: &StyleValue) -> bool {
    match value {
        StyleValue::Null => false,
        StyleValue::Bool(flag) => *flag,
        StyleValue::Str(text) => {
            let lower = text.trim().to_ascii_lowercase();
            matches!(lower.as_str(), "true" | "auto" | "always" | "on" | "yes")
        }
        other => truthy(other),
    }
}

/// Normalizes the `hyphenation_lang` style attribute: a non-blank language
/// tag is kept verbatim; blank and `none`/`false` values yield `None`.
/// Normalizes the `running` style attribute: a running element name, or
/// `None` when unset or blank.
fn running_value(value: &StyleValue) -> Option<String> {
    match value {
        StyleValue::Str(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

/// Normalizes the `page` style attribute: a named page master name, or
/// `None` for unset / `auto`.
fn page_value(value: &StyleValue) -> Option<String> {
    match value {
        StyleValue::Str(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

fn hyphenation_lang_value(value: &StyleValue) -> Option<String> {
    match value {
        StyleValue::Null => None,
        StyleValue::Bool(_) => None,
        StyleValue::Str(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("none")
                || trimmed.eq_ignore_ascii_case("false")
            {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        other => {
            let text = string_value(other);
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }
}

/// Normalizes the `text_orientation` style attribute (`text_orientation`
/// or `text-orientation`): CSS keywords map to [`TextOrientation`];
/// unknown or blank values yield `None`.
fn text_orientation_value(value: &StyleValue) -> Option<TextOrientation> {
    match value {
        StyleValue::Null => None,
        StyleValue::Str(text) => TextOrientation::from_name(text),
        other => TextOrientation::from_name(&string_value(other)),
    }
}

/// Normalizes the `text_combine_upright` style attribute
/// (`text_combine_upright` or `text-combine-upright`): CSS keywords map
/// to [`TextCombineUpright`]; `none`, false, blank and unknown values
/// yield `None`.
fn text_combine_upright_value(value: &StyleValue) -> Option<TextCombineUpright> {
    match value {
        StyleValue::Null => None,
        StyleValue::Bool(false) => None,
        StyleValue::Bool(true) => Some(TextCombineUpright::All),
        StyleValue::Str(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("none")
                || trimmed.eq_ignore_ascii_case("false")
            {
                None
            } else {
                TextCombineUpright::from_name(trimmed)
            }
        }
        other => TextCombineUpright::from_name(&string_value(other)),
    }
}

/// Normalizes the `writing_mode` style attribute (`writing_mode` or
/// `writing-mode`): recognised mode names map to [`WritingMode`]; unknown
/// or blank values yield `None`.
fn writing_mode_value(value: &StyleValue) -> Option<WritingMode> {
    match value {
        StyleValue::Null => None,
        StyleValue::Str(text) => WritingMode::from_name(text),
        other => WritingMode::from_name(&string_value(other)),
    }
}

/// Normalizes the `side_line` style attribute: `true` / `"true"` /
/// `"auto"` / `"horizontal"` select the horizontal default `under`,
/// `"vertical"` selects `left`, and any other side name is kept verbatim
/// for the emitter to resolve.
fn side_line_value(value: &StyleValue) -> Option<String> {
    match value {
        StyleValue::Null => None,
        StyleValue::Bool(false) => None,
        StyleValue::Bool(true) => Some("under".to_string()),
        StyleValue::Str(text) => match text.trim() {
            "" | "false" => None,
            "true" | "always" | "yes" | "auto" | "horizontal" => Some("under".to_string()),
            "vertical" => Some("left".to_string()),
            other => Some(other.to_string()),
        },
        other => Some(string_value(other)),
    }
}

fn default_map() -> BTreeMap<String, StyleValue> {
    Definition::default().to_map()
}

/// Ruby `Arrolio::Style::Registry`: named style overrides resolved along
/// parent chains with cycle protection.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Registry {
    overrides: BTreeMap<String, BTreeMap<String, StyleValue>>,
}

impl Registry {
    pub fn new(overrides: BTreeMap<String, BTreeMap<String, StyleValue>>) -> Self {
        Self { overrides }
    }

    /// Registers or replaces a named style override; returns the
    /// normalized name.
    pub fn register(
        &mut self,
        name: impl Into<String>,
        attrs: BTreeMap<String, StyleValue>,
    ) -> String {
        let name = name.into();
        self.overrides.insert(name.clone(), attrs);
        name
    }

    /// Resolves a style name, returning the default definition for unknown
    /// names.
    pub fn resolve(&self, name: &str) -> Definition {
        self.resolve_with_fallback(name, Definition::default())
    }

    /// Resolves a style name, returning `fallback` when the name is not
    /// registered.
    pub fn resolve_with_fallback(&self, name: &str, fallback: Definition) -> Definition {
        if !self.overrides.contains_key(name) {
            return fallback;
        }
        let mut chain: Vec<&BTreeMap<String, StyleValue>> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut cursor = Some(name.to_string());
        while let Some(key) = cursor {
            if !self.overrides.contains_key(&key) || !seen.insert(key.clone()) {
                break;
            }
            let attrs = &self.overrides[&key];
            chain.push(attrs);
            cursor = attrs.get("parent").and_then(parent_name);
        }
        let mut merged: BTreeMap<String, StyleValue> = BTreeMap::new();
        for attrs in chain.iter().rev() {
            for (key, value) in attrs.iter() {
                merged.insert(normalized_style_key(key).to_string(), value.clone());
            }
        }
        merged.remove("parent");
        Definition::from_map(&merged)
    }

    pub fn names(&self) -> Vec<String> {
        self.overrides.keys().cloned().collect()
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.overrides.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<&BTreeMap<String, StyleValue>> {
        self.overrides.get(name)
    }

    pub fn overrides(&self) -> &BTreeMap<String, BTreeMap<String, StyleValue>> {
        &self.overrides
    }
}

fn parent_name(value: &StyleValue) -> Option<String> {
    match value {
        StyleValue::Null => None,
        StyleValue::Str(text) => Some(text.clone()),
        other => Some(string_value(other)),
    }
}

fn attrs_from_value(value: &Value) -> BTreeMap<String, StyleValue> {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.clone(), StyleValue::from_json(value)))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// Ruby `Arrolio::Style::Loader`.
pub struct Loader;

impl Loader {
    /// Loads a style registry from a YAML document.
    pub fn load(source: &str) -> Result<Registry> {
        let value = parse_yaml(source)?;
        Ok(Self::load_value(&value))
    }

    /// Loads a style registry from an already-parsed JSON/YAML value.
    pub fn load_value(value: &Value) -> Registry {
        match value {
            Value::Object(map) => {
                let overrides = map
                    .iter()
                    .map(|(name, attrs)| (name.clone(), attrs_from_value(attrs)))
                    .collect();
                Registry::new(overrides)
            }
            _ => Registry::new(BTreeMap::new()),
        }
    }

    pub fn load_hash(overrides: BTreeMap<String, BTreeMap<String, StyleValue>>) -> Registry {
        Registry::new(overrides)
    }
}

/// Parses a YAML document into a [`Value`]. Empty/comment-only documents
/// produce `Value::Null`.
pub fn parse_yaml(source: &str) -> Result<Value> {
    if yaml_is_empty(source) {
        return Ok(Value::Null);
    }
    yeptris::from_str::<Value>(source)
        .map_err(|error| ModelError::Validation(format!("could not parse YAML: {error}")))
}

/// Serializes any serde value to YAML text using the shared YAML emitter.
pub fn serialize_yaml<T: serde::Serialize + ?Sized>(value: &T) -> Result<String> {
    let yaml_value = yeptris::to_value(value).map_err(|error| {
        ModelError::Validation(format!("could not convert value to YAML: {error}"))
    })?;
    yeptris::to_string(&yaml_value)
        .map_err(|error| ModelError::Validation(format!("could not serialize YAML: {error}")))
}

fn yaml_is_empty(source: &str) -> bool {
    source.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..."
    })
}
