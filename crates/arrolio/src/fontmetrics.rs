//! Glyph metrics for the 14 PDF standard Type 1 fonts from AFM data,
//! mirroring the Ruby `Arrolio::GlyphMeasurer` / `FontMetrics::AfmMetrics`.

use std::collections::HashMap;
use std::sync::OnceLock;

const UNITS_PER_EM: f64 = 1000.0;

const AFM_TABLE: &[(&str, &str)] = &[
    ("Courier", include_str!("../data/afm/Courier.afm")),
    ("Courier-Bold", include_str!("../data/afm/Courier-Bold.afm")),
    (
        "Courier-BoldOblique",
        include_str!("../data/afm/Courier-BoldOblique.afm"),
    ),
    (
        "Courier-Oblique",
        include_str!("../data/afm/Courier-Oblique.afm"),
    ),
    ("Helvetica", include_str!("../data/afm/Helvetica.afm")),
    (
        "Helvetica-Bold",
        include_str!("../data/afm/Helvetica-Bold.afm"),
    ),
    (
        "Helvetica-BoldOblique",
        include_str!("../data/afm/Helvetica-BoldOblique.afm"),
    ),
    (
        "Helvetica-Oblique",
        include_str!("../data/afm/Helvetica-Oblique.afm"),
    ),
    ("Symbol", include_str!("../data/afm/Symbol.afm")),
    ("Times-Bold", include_str!("../data/afm/Times-Bold.afm")),
    (
        "Times-BoldItalic",
        include_str!("../data/afm/Times-BoldItalic.afm"),
    ),
    ("Times-Italic", include_str!("../data/afm/Times-Italic.afm")),
    ("Times-Roman", include_str!("../data/afm/Times-Roman.afm")),
    ("ZapfDingbats", include_str!("../data/afm/ZapfDingbats.afm")),
];

#[derive(Debug, Clone, PartialEq)]
pub struct AfmMetrics {
    pub font_name: String,
    pub ascender: f64,
    pub descender: f64,
    pub cap_height: f64,
    widths: HashMap<u32, f64>,
}

impl AfmMetrics {
    pub fn parse(font_name: &str, source: &str) -> Self {
        let mut ascender = 800.0;
        let mut descender = -200.0;
        let mut cap_height = 700.0;
        let mut widths = HashMap::new();
        for line in source.lines() {
            if let Some(value) = line.strip_prefix("Ascender ") {
                ascender = value.trim().parse().unwrap_or(ascender);
            } else if let Some(value) = line.strip_prefix("Descender ") {
                descender = value.trim().parse().unwrap_or(descender);
            } else if let Some(value) = line.strip_prefix("CapHeight ") {
                cap_height = value.trim().parse().unwrap_or(cap_height);
            } else if line.starts_with("C ") {
                if let Some((code, width)) = parse_char_metric(line) {
                    widths.insert(code, width);
                }
            }
        }
        Self {
            font_name: font_name.to_string(),
            ascender,
            descender,
            cap_height,
            widths,
        }
    }

    pub fn advance_width(&self, character: char) -> f64 {
        self.widths.get(&(character as u32)).copied().unwrap_or(0.0)
    }

    pub fn width_of_string(&self, text: &str, font_size: f64) -> f64 {
        let scale = font_size / UNITS_PER_EM;
        text.chars()
            .map(|character| self.advance_width(character) * scale)
            .sum()
    }

    pub fn ascender(&self, font_size: f64) -> f64 {
        self.ascender * font_size / UNITS_PER_EM
    }

    pub fn descender(&self, font_size: f64) -> f64 {
        self.descender * font_size / UNITS_PER_EM
    }

    pub fn cap_height(&self, font_size: f64) -> f64 {
        self.cap_height * font_size / UNITS_PER_EM
    }

    pub fn line_height(&self, font_size: f64, line_spacing: f64) -> f64 {
        (self.ascender - self.descender) * font_size / UNITS_PER_EM * line_spacing
    }
}

fn parse_char_metric(line: &str) -> Option<(u32, f64)> {
    let mut code = None;
    let mut width = None;
    for field in line.split(';') {
        let field = field.trim();
        if let Some(value) = field.strip_prefix("C ") {
            code = value.trim().parse::<i64>().ok();
        } else if let Some(value) = field.strip_prefix("WX ") {
            width = value.trim().parse::<f64>().ok();
        }
    }
    match (code, width) {
        (Some(code), Some(width)) if code >= 0 => Some((code as u32, width)),
        _ => None,
    }
}

fn standard_fonts() -> &'static HashMap<&'static str, AfmMetrics> {
    static FONTS: OnceLock<HashMap<&'static str, AfmMetrics>> = OnceLock::new();
    FONTS.get_or_init(|| {
        AFM_TABLE
            .iter()
            .map(|(name, source)| (*name, AfmMetrics::parse(name, source)))
            .collect()
    })
}

pub fn standard_metrics(font_name: &str) -> Option<&'static AfmMetrics> {
    standard_fonts().get(font_name)
}

/// Measures text in a standard-14 font, or falls back to the Ruby
/// estimate (0.5em per character) for unknown fonts.
#[derive(Debug, Clone)]
pub struct GlyphMeasurer {
    font_name: String,
    metrics: Option<&'static AfmMetrics>,
}

impl GlyphMeasurer {
    pub fn new(font_name: &str) -> Self {
        Self {
            font_name: font_name.to_string(),
            metrics: standard_metrics(font_name),
        }
    }

    pub fn available(&self) -> bool {
        self.metrics.is_some()
    }

    pub fn font_name(&self) -> &str {
        &self.font_name
    }

    pub fn advance_width(&self, character: char, font_size: f64) -> f64 {
        match self.metrics {
            Some(metrics) => metrics.advance_width(character) * font_size / UNITS_PER_EM,
            None => font_size * 0.5,
        }
    }

    pub fn width_of_string(&self, text: &str, font_size: f64) -> f64 {
        match self.metrics {
            Some(metrics) => metrics.width_of_string(text, font_size),
            None => text.chars().count() as f64 * font_size * 0.5,
        }
    }

    pub fn width_of_run(
        &self,
        text: &str,
        font_size: f64,
        character_spacing: f64,
        word_spacing: f64,
    ) -> f64 {
        let base = self.width_of_string(text, font_size);
        let character_count = text.chars().count() as f64;
        let word_count = text
            .chars()
            .filter(|character| *character == ' ' || *character == '\u{a0}')
            .count() as f64;
        base + character_spacing * (character_count - 1.0).max(0.0) + word_spacing * word_count
    }

    pub fn ascender(&self, font_size: f64) -> f64 {
        self.metrics
            .map(|metrics| metrics.ascender(font_size))
            .unwrap_or(font_size * 0.8)
    }

    pub fn descender(&self, font_size: f64) -> f64 {
        self.metrics
            .map(|metrics| metrics.descender(font_size))
            .unwrap_or(-font_size * 0.2)
    }

    pub fn cap_height(&self, font_size: f64) -> f64 {
        self.metrics
            .map(|metrics| metrics.cap_height(font_size))
            .unwrap_or(font_size * 0.7)
    }

    pub fn line_height(&self, font_size: f64, line_spacing: f64) -> f64 {
        match self.metrics {
            Some(metrics) => metrics.line_height(font_size, line_spacing),
            None => font_size * 1.2,
        }
    }
}
