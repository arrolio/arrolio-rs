//! Glyph metrics for the 14 PDF standard Type 1 fonts from AFM data and
//! for TrueType/OpenType fonts, mirroring the Ruby `Arrolio::GlyphMeasurer`
//! / `FontMetrics::AfmMetrics` / `FontMetrics::TrueTypeMetrics` /
//! `FontMetrics::Registry`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use crate::error::{ModelError, Result};
use crate::font_tables;
use crate::gpos::Kerning;
use crate::gsub::{language_system_tag, LocalizedSubstitutions, VerticalSubstitutions};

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
    kern_pairs: HashMap<(u32, u32), f64>,
}

impl AfmMetrics {
    pub fn parse(font_name: &str, source: &str) -> Self {
        let mut ascender = 800.0;
        let mut descender = -200.0;
        let mut cap_height = 700.0;
        let mut widths = HashMap::new();
        let mut glyph_names: HashMap<String, u32> = HashMap::new();
        let mut unicode_widths: Vec<(char, f64)> = Vec::new();
        let mut kern_records: Vec<(String, String, f64)> = Vec::new();
        for line in source.lines() {
            if let Some(value) = line.strip_prefix("Ascender ") {
                ascender = value.trim().parse().unwrap_or(ascender);
            } else if let Some(value) = line.strip_prefix("Descender ") {
                descender = value.trim().parse().unwrap_or(descender);
            } else if let Some(value) = line.strip_prefix("CapHeight ") {
                cap_height = value.trim().parse().unwrap_or(cap_height);
            } else if line.starts_with("C ") {
                if let Some((code, width)) = parse_char_metric(line) {
                    if code >= 0 {
                        widths.insert(code as u32, width);
                        if let Some(name) = parse_char_name(line) {
                            glyph_names.insert(name.to_string(), code as u32);
                        }
                    }
                    if let Some(name) = parse_char_name(line) {
                        if let Some(character) = glyph_name_char(name) {
                            unicode_widths.push((character, width));
                        }
                    }
                }
            } else if let Some(rest) = line.strip_prefix("KPX ") {
                let mut fields = rest.split_whitespace();
                if let (Some(left), Some(right), Some(value)) =
                    (fields.next(), fields.next(), fields.next())
                {
                    if let Ok(value) = value.parse::<f64>() {
                        kern_records.push((left.to_string(), right.to_string(), value));
                    }
                }
            }
        }
        for (character, width) in unicode_widths {
            widths.insert(character as u32, width);
        }
        let mut kern_pairs = HashMap::new();
        for (left, right, value) in kern_records {
            if let (Some(&left_code), Some(&right_code)) =
                (glyph_names.get(&left), glyph_names.get(&right))
            {
                kern_pairs.insert((left_code, right_code), value);
            }
        }
        Self {
            font_name: font_name.to_string(),
            ascender,
            descender,
            cap_height,
            widths,
            kern_pairs,
        }
    }

    pub fn units_per_em(&self) -> f64 {
        UNITS_PER_EM
    }

    pub fn advance_width(&self, character: char) -> f64 {
        self.widths.get(&(character as u32)).copied().unwrap_or(0.0)
    }

    /// Kerning adjustment of the pair `(left, right)` in AFM font units
    /// from the font's `KPX` records (0 when the pair is absent).
    pub fn kern_pair(&self, left: char, right: char) -> f64 {
        self.kern_pairs
            .get(&(left as u32, right as u32))
            .copied()
            .unwrap_or(0.0)
    }

    /// Whether the AFM font covers `character`.
    ///
    /// The standard-14 metrics tables carry one `C`/`WX` record per encoded
    /// glyph, so the width table doubles as the coverage table.
    pub fn has_glyph(&self, character: char) -> bool {
        self.widths.contains_key(&(character as u32))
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

    /// AFM standard fonts carry no vertical metrics; fall back to the
    /// horizontal ascender.
    pub fn vertical_ascender(&self, font_size: f64) -> f64 {
        self.ascender(font_size)
    }

    /// AFM standard fonts carry no vertical metrics; fall back to the
    /// horizontal descender.
    pub fn vertical_descender(&self, font_size: f64) -> f64 {
        self.descender(font_size)
    }

    /// AFM standard fonts carry no vertical metrics; fall back to the
    /// horizontal ascender minus descender.
    pub fn vertical_height(&self, font_size: f64) -> f64 {
        self.vertical_ascender(font_size) - self.vertical_descender(font_size)
    }

    /// AFM standard fonts carry no vertical metrics; the default em
    /// advance applies.
    pub fn vertical_advance(&self, _character: char, font_size: f64) -> f64 {
        font_size
    }
}

fn parse_char_metric(line: &str) -> Option<(i64, f64)> {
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
        (Some(code), Some(width)) => Some((code, width)),
        _ => None,
    }
}

/// Maps Adobe glyph names used by Windows-1252 / XSL-FO text to Unicode
/// so standard-14 AFM metrics resolve non-ASCII characters (copyright,
/// dashes, curly quotes, …) instead of falling back to a 0.5em guess.
fn glyph_name_char(name: &str) -> Option<char> {
    Some(match name {
        "exclamdown" => '\u{00a1}',
        "cent" => '\u{00a2}',
        "sterling" => '\u{00a3}',
        "currency" => '\u{00a4}',
        "yen" => '\u{00a5}',
        "brokenbar" => '\u{00a6}',
        "section" => '\u{00a7}',
        "dieresis" => '\u{00a8}',
        "copyright" => '\u{00a9}',
        "ordfeminine" => '\u{00aa}',
        "guillemotleft" => '\u{00ab}',
        "logicalnot" => '\u{00ac}',
        "registered" => '\u{00ae}',
        "macron" => '\u{00af}',
        "degree" => '\u{00b0}',
        "plusminus" => '\u{00b1}',
        "twosuperior" => '\u{00b2}',
        "threesuperior" => '\u{00b3}',
        "acute" => '\u{00b4}',
        "mu" => '\u{00b5}',
        "paragraph" => '\u{00b6}',
        "periodcentered" => '\u{00b7}',
        "cedilla" => '\u{00b8}',
        "onesuperior" => '\u{00b9}',
        "ordmasculine" => 'º',
        "guillemotright" => '\u{00bb}',
        "onequarter" => '\u{00bc}',
        "onehalf" => '\u{00bd}',
        "threequarters" => '\u{00be}',
        "questiondown" => '\u{00bf}',
        "nbspace" | "nonbreakingspace" => '\u{00a0}',
        "multiply" => '\u{00d7}',
        "divide" => '\u{00f7}',
        "Euro" => '\u{20ac}',
        "quoteleft" => '\u{2018}',
        "quoteright" => '\u{2019}',
        "quotedblleft" => '\u{201c}',
        "quotedblright" => '\u{201d}',
        "endash" => '\u{2013}',
        "emdash" => '\u{2014}',
        "bullet" => '\u{2022}',
        "ellipsis" => '\u{2026}',
        "trademark" => '\u{2122}',
        _ => return None,
    })
}

fn parse_char_name(line: &str) -> Option<&str> {
    for field in line.split(';') {
        let field = field.trim();
        if let Some(value) = field.strip_prefix("N ") {
            return Some(value.trim());
        }
    }
    None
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

/// Mirrors FOP's `OpenFont.convertTTFUnit2PDFUnit` (integer arithmetic
/// and truncation exactly as Java).
fn fop_convert_unit(value: i64, upem: i64) -> i64 {
    if value < 0 {
        let rest1 = value % upem;
        let storrest = 1000 * rest1;
        let ledd2 = if storrest != 0 { rest1 / storrest } else { 0 };
        -((-1000 * value) / upem - ledd2)
    } else {
        (value / upem) * 1000 + ((value % upem) * 1000) / upem
    }
}

/// FOP's `OpenFont.determineAscDesc` + `convertTTFUnit2PDFUnit` for
/// both vertical metrics, in per-mille em units.
fn fop_vertical_metrics_mille(
    os2: Option<&[u8]>,
    hhea: Option<(i32, i32)>,
    upem: i32,
) -> (i32, i32) {
    let (os2_asc, os2_desc) = os2
        .filter(|bytes| bytes.len() >= 72)
        .map(|bytes| {
            (
                i32::from(i16::from_be_bytes([bytes[68], bytes[69]])),
                i32::from(i16::from_be_bytes([bytes[70], bytes[71]])),
            )
        })
        .unwrap_or((0, 0));
    let (hhea_asc, hhea_desc) = hhea.unwrap_or((0, 0));
    let upem = i64::from(upem.max(1));
    let os2_box = i64::from(os2_asc) - i64::from(os2_desc);
    let hhea_box = i64::from(hhea_asc) - i64::from(hhea_desc);
    let (ascender, descender) = if os2_asc > 0 && os2_box <= upem {
        (os2_asc, os2_desc)
    } else if hhea_asc > 0 && hhea_box <= upem {
        (hhea_asc, hhea_desc)
    } else if os2_asc > 0 {
        (os2_asc, os2_desc)
    } else {
        (hhea_asc, hhea_desc)
    };
    let ascender = i32::try_from(fop_convert_unit(i64::from(ascender), upem)).unwrap_or(0);
    let descender = i32::try_from(fop_convert_unit(i64::from(descender), upem)).unwrap_or(0);
    (ascender, descender)
}

/// Glyph-width lookup from a TrueType/OpenType font file, mirroring Ruby
/// `Arrolio::FontMetrics::TrueTypeMetrics`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrueTypeMetrics {
    font_name: String,
    units_per_em: u16,
    cmap: BTreeMap<u32, u16>,
    advances: Option<Vec<u16>>,
    ascender: Option<i16>,
    descender: Option<i16>,
    /// FOP's chosen ascender/descender in per-mille em units
    /// (`OpenFont.determineAscDesc` + `convertTTFUnit2PDFUnit`). FOP's
    /// line box uses these vertical metrics for each inline box, so
    /// runs in another face (e.g. Arial Bold inside an Arial/Black
    /// paragraph) can grow the line beyond the paragraph line-height.
    fop_ascender_mille: i32,
    fop_descender_mille: i32,
    cap_height: Option<i16>,
    vertical_advances: Option<Vec<u16>>,
    vertical_ascender: Option<i16>,
    vertical_descender: Option<i16>,
    gsub_data: Option<Vec<u8>>,
    vertical_substitutions: VerticalSubstitutions,
    kerning: Kerning,
}

impl TrueTypeMetrics {
    pub fn from_file(font_name: &str, path: &Path) -> Result<Self> {
        let data = std::fs::read(path).map_err(|error| {
            ModelError::Validation(format!(
                "failed to read font '{font_name}' from {}: {error}",
                path.display()
            ))
        })?;
        Self::from_bytes(font_name, &data)
    }

    pub fn from_bytes(font_name: &str, data: &[u8]) -> Result<Self> {
        let face_index = font_tables::face_index_for_name(data, font_name);
        let face = font_tables::raw_face_at(data, face_index)
            .ok_or_else(|| ModelError::Validation(format!("failed to parse font '{font_name}'")))?;
        let units_per_em = font_tables::table(&face, b"head")
            .and_then(ttf_parser::head::Table::parse)
            .map(|head| head.units_per_em)
            .unwrap_or(1000);
        let cmap = font_tables::unicode_mappings_at(data, face_index);
        let advances = font_tables::glyph_advances(&face);
        let hhea_table = font_tables::table(&face, b"hhea");
        let hhea = hhea_table.and_then(ttf_parser::hhea::Table::parse);
        let os2_bytes = font_tables::table(&face, b"OS/2");
        let cap_height = os2_bytes
            .and_then(ttf_parser::os2::Table::parse)
            .map(|os2| os2.capital_height().unwrap_or(700));
        let (fop_ascender_mille, fop_descender_mille) = fop_vertical_metrics_mille(
            os2_bytes,
            hhea.map(|table| (i32::from(table.ascender), i32::from(table.descender))),
            i32::from(units_per_em),
        );
        let vertical_advances = font_tables::vertical_glyph_advances(&face);
        let vhea = font_tables::table(&face, b"vhea").and_then(ttf_parser::vhea::Table::parse);
        let vertical_substitutions = font_tables::table(&face, b"GSUB")
            .map(VerticalSubstitutions::from_gsub_table)
            .unwrap_or_default();
        let gsub_data = font_tables::table(&face, b"GSUB").map(|table| table.to_vec());
        let mut kerning = font_tables::table(&face, b"GPOS")
            .map(Kerning::from_gpos_table)
            .unwrap_or_default();
        if kerning.is_empty() {
            if let Some(kern) = font_tables::table(&face, b"kern") {
                kerning = Kerning::from_kern_table(kern);
            }
        }
        kerning.set_cmap(cmap.clone());
        Ok(Self {
            font_name: font_name.to_string(),
            units_per_em,
            cmap,
            advances,
            ascender: hhea.map(|table| table.ascender),
            descender: hhea.map(|table| table.descender),
            fop_ascender_mille,
            fop_descender_mille,
            cap_height,
            vertical_advances,
            vertical_ascender: vhea.map(|table| table.ascender),
            vertical_descender: vhea.map(|table| table.descender),
            gsub_data,
            vertical_substitutions,
            kerning,
        })
    }

    /// FOP's chosen vertical metrics in per-mille em units:
    /// `(ascender, descender)`; descender may be positive for fonts like
    /// Arial Black whose OS/2 `sTypoDescender` is anomalous.
    pub fn fop_vertical_metrics_mille(&self) -> (i32, i32) {
        (self.fop_ascender_mille, self.fop_descender_mille)
    }

    /// Extra line height FOP adds to a line containing a leader when the
    /// paragraph font's chosen descender is positive.
    pub fn leader_extra(&self, font_size: f64) -> f64 {
        if self.fop_descender_mille > 0 {
            f64::from(self.fop_descender_mille) * font_size / 1000.0
        } else {
            0.0
        }
    }

    pub fn font_name(&self) -> &str {
        &self.font_name
    }

    pub fn units_per_em(&self) -> f64 {
        f64::from(self.units_per_em)
    }

    /// Advance width of `character` in font units (0 when absent).
    pub fn advance_width(&self, character: char) -> f64 {
        let Some(gid) = self.cmap.get(&(character as u32)).copied() else {
            return 0.0;
        };
        let Some(advances) = &self.advances else {
            return 0.0;
        };
        f64::from(advances.get(gid as usize).copied().unwrap_or(0))
    }

    /// Whether the font's Unicode `cmap` maps `character` to a glyph.
    pub fn has_glyph(&self, character: char) -> bool {
        self.cmap.contains_key(&(character as u32))
    }

    /// The font's parsed pair kerning (`GPOS` `kern` feature, legacy
    /// `kern` table fallback).
    pub fn kerning(&self) -> &Kerning {
        &self.kerning
    }

    /// Kerning adjustment in font units for the glyphs that `left` and
    /// `right` map to (0 when either character is unmapped or the pair is
    /// unkerned).
    pub fn kern_pair_units(&self, left: char, right: char) -> i32 {
        let Some(left_gid) = self.cmap.get(&(left as u32)).copied() else {
            return 0;
        };
        let Some(right_gid) = self.cmap.get(&(right as u32)).copied() else {
            return 0;
        };
        self.kerning.adjustment(left_gid, right_gid)
    }

    /// Kerning adjustment of the pair `(left, right)` scaled by
    /// `font_size` (0 when the pair is unkerned or a character is absent).
    pub fn kern_pair(&self, left: char, right: char, font_size: f64) -> f64 {
        let units = self.kern_pair_units(left, right);
        if units == 0 {
            return 0.0;
        }
        f64::from(units) * font_size / self.units_per_em()
    }

    pub fn width_of_string(&self, text: &str, font_size: f64) -> f64 {
        let scale = font_size / self.units_per_em();
        text.chars()
            .map(|character| self.advance_width(character) * scale)
            .sum()
    }

    pub fn ascender(&self, font_size: f64) -> f64 {
        match self.ascender {
            Some(value) => (f64::from(value) / self.units_per_em()) * font_size,
            None => font_size * 0.8,
        }
    }

    pub fn descender(&self, font_size: f64) -> f64 {
        match self.descender {
            Some(value) => (f64::from(value) / self.units_per_em()) * font_size,
            None => -font_size * 0.2,
        }
    }

    pub fn cap_height(&self, font_size: f64) -> f64 {
        match self.cap_height {
            Some(value) => (f64::from(value) / self.units_per_em()) * font_size,
            None => font_size * 0.7,
        }
    }

    /// CSS/XSL convention: line-height is a multiplier of font-size, not
    /// derived from the ascender/descender ratio.
    pub fn line_height(&self, font_size: f64, line_spacing: f64) -> f64 {
        font_size * line_spacing
    }

    /// Vertical ascender scaled by `font_size`. Falls back to the
    /// horizontal ascender (or 800 units) when the font has no `vhea`.
    pub fn vertical_ascender(&self, font_size: f64) -> f64 {
        let value = self
            .vertical_ascender
            .unwrap_or(self.ascender.unwrap_or(800));
        (f64::from(value) / self.units_per_em()) * font_size
    }

    /// Vertical descender scaled by `font_size`. Falls back to the
    /// horizontal descender (or -200 units) when the font has no `vhea`.
    pub fn vertical_descender(&self, font_size: f64) -> f64 {
        let value = self
            .vertical_descender
            .unwrap_or(self.descender.unwrap_or(-200));
        (f64::from(value) / self.units_per_em()) * font_size
    }

    /// Vertical em height (`vhea` ascender minus descender), falling back
    /// to the fallback vertical ascender/descender difference.
    pub fn vertical_height(&self, font_size: f64) -> f64 {
        self.vertical_ascender(font_size) - self.vertical_descender(font_size)
    }

    /// Vertical advance of `gid` scaled by `font_size`. Uses `vmtx` when
    /// present and the em advance (`units_per_em`) otherwise. `gid` is
    /// taken as-is (already resolved through the vertical substitution
    /// map when applicable).
    pub fn vertical_advance_by_gid(&self, gid: u16, font_size: f64) -> f64 {
        let advance = self
            .vertical_advances
            .as_ref()
            .and_then(|advances| advances.get(usize::from(gid)).copied())
            .unwrap_or(self.units_per_em);
        f64::from(advance) * font_size / self.units_per_em()
    }

    /// Vertical-form glyph id for `character` (`vrt2` / `vert`
    /// substitution applied to the cmap glyph), or `None` when the
    /// character is not in the font's cmap.
    pub fn vertical_glyph_id(&self, character: char) -> Option<u16> {
        let gid = self.cmap.get(&(character as u32)).copied()?;
        Some(self.vertical_substitutions.substitute(gid))
    }

    /// The font's vertical glyph substitutions (`vrt2` preferred over
    /// `vert`).
    pub fn vertical_substitutions(&self) -> &VerticalSubstitutions {
        &self.vertical_substitutions
    }

    /// The font's language-localized glyph substitutions (`GSUB` `locl`)
    /// for the BCP 47 `language` tag (e.g. `zh-Hant`), parsed on demand
    /// from the `GSUB` table stored at construction.
    pub fn localized_substitutions(&self, language: &str) -> LocalizedSubstitutions {
        let Some(tag) = language_system_tag(language) else {
            return LocalizedSubstitutions::default();
        };
        self.gsub_data
            .as_deref()
            .map(|table| LocalizedSubstitutions::from_gsub_table(table, Some(tag)))
            .unwrap_or_default()
    }

    /// Advance width of a glyph id in font units (0 when absent).
    pub fn advance_width_by_gid(&self, gid: u16) -> f64 {
        self.advances
            .as_ref()
            .and_then(|advances| advances.get(usize::from(gid)).copied())
            .map(f64::from)
            .unwrap_or(0.0)
    }

    /// Localized glyph id for `character` in `language` (`locl`
    /// substitution applied to the cmap glyph), or `None` when the
    /// character is not in the font's cmap.
    pub fn localized_glyph_id(&self, language: &str, character: char) -> Option<u16> {
        let gid = self.cmap.get(&(character as u32)).copied()?;
        Some(self.localized_substitutions(language).substitute(gid))
    }

    /// Localized vertical-form glyph id for `character` in `language`:
    /// `locl` first, then `vrt2` / `vert` on the localized glyph.
    pub fn localized_vertical_glyph_id(&self, language: &str, character: char) -> Option<u16> {
        let gid = self.localized_glyph_id(language, character)?;
        Some(self.vertical_substitutions.substitute(gid))
    }

    /// Advance width of `character` in font units after `locl`
    /// substitution for `language` (0 when the character is not in the
    /// font's cmap).
    pub fn localized_advance_width(&self, language: &str, character: char) -> f64 {
        match self.localized_glyph_id(language, character) {
            Some(gid) => self.advance_width_by_gid(gid),
            None => 0.0,
        }
    }

    /// Vertical advance of `character` scaled by `font_size`, using the
    /// vertical-form glyph when the font substitutes one (0 when the
    /// character is not in the font's cmap).
    pub fn vertical_advance(&self, character: char, font_size: f64) -> f64 {
        let Some(gid) = self.cmap.get(&(character as u32)).copied() else {
            return 0.0;
        };
        let gid = self.vertical_substitutions.substitute(gid);
        self.vertical_advance_by_gid(gid, font_size)
    }
}

/// A resolved metrics instance: AFM standard-14 or TrueType.
#[derive(Debug, Clone)]
pub enum Metrics {
    Afm(&'static AfmMetrics),
    TrueType(Arc<TrueTypeMetrics>),
}

impl Metrics {
    pub fn font_name(&self) -> &str {
        match self {
            Metrics::Afm(metrics) => &metrics.font_name,
            Metrics::TrueType(metrics) => metrics.font_name(),
        }
    }

    pub fn units_per_em(&self) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.units_per_em(),
            Metrics::TrueType(metrics) => metrics.units_per_em(),
        }
    }

    pub fn advance_width(&self, character: char) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.advance_width(character),
            Metrics::TrueType(metrics) => metrics.advance_width(character),
        }
    }

    /// Whether the resolved font has a glyph for `character` (AFM width
    /// table for standard-14 fonts, Unicode `cmap` for TrueType fonts).
    pub fn has_glyph(&self, character: char) -> bool {
        match self {
            Metrics::Afm(metrics) => metrics.has_glyph(character),
            Metrics::TrueType(metrics) => metrics.has_glyph(character),
        }
    }

    /// Pair kerning adjustment for `(left, right)` scaled by `font_size`
    /// (AFM `KPX` records for standard-14 fonts, `GPOS` / legacy `kern`
    /// for TrueType fonts; 0 when unkerned).
    pub fn kern_pair(&self, left: char, right: char, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => {
                metrics.kern_pair(left, right) * font_size / metrics.units_per_em()
            }
            Metrics::TrueType(metrics) => metrics.kern_pair(left, right, font_size),
        }
    }

    pub fn width_of_string(&self, text: &str, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.width_of_string(text, font_size),
            Metrics::TrueType(metrics) => metrics.width_of_string(text, font_size),
        }
    }

    pub fn ascender(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.ascender(font_size),
            Metrics::TrueType(metrics) => metrics.ascender(font_size),
        }
    }

    pub fn descender(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.descender(font_size),
            Metrics::TrueType(metrics) => metrics.descender(font_size),
        }
    }

    /// FOP's vertical metrics in per-mille em units; `None` for
    /// standard-14 AFM metrics (the engine keeps the plain line-height
    /// behaviour for those).
    pub fn fop_vertical_metrics_mille(&self) -> Option<(i32, i32)> {
        match self {
            Metrics::Afm(_) => None,
            Metrics::TrueType(metrics) => Some(metrics.fop_vertical_metrics_mille()),
        }
    }

    /// Extra line height FOP adds to a line containing a leader for this
    /// font (zero for standard-14 AFM metrics).
    pub fn leader_extra(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(_) => 0.0,
            Metrics::TrueType(metrics) => metrics.leader_extra(font_size),
        }
    }

    pub fn cap_height(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.cap_height(font_size),
            Metrics::TrueType(metrics) => metrics.cap_height(font_size),
        }
    }

    pub fn line_height(&self, font_size: f64, line_spacing: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.line_height(font_size, line_spacing),
            Metrics::TrueType(metrics) => metrics.line_height(font_size, line_spacing),
        }
    }

    pub fn vertical_ascender(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.vertical_ascender(font_size),
            Metrics::TrueType(metrics) => metrics.vertical_ascender(font_size),
        }
    }

    pub fn vertical_descender(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.vertical_descender(font_size),
            Metrics::TrueType(metrics) => metrics.vertical_descender(font_size),
        }
    }

    pub fn vertical_height(&self, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.vertical_height(font_size),
            Metrics::TrueType(metrics) => metrics.vertical_height(font_size),
        }
    }

    pub fn vertical_advance(&self, character: char, font_size: f64) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.vertical_advance(character, font_size),
            Metrics::TrueType(metrics) => metrics.vertical_advance(character, font_size),
        }
    }

    /// Vertical-form glyph id for `character`, when the font has `GSUB`
    /// vertical substitutions.
    pub fn vertical_glyph_id(&self, character: char) -> Option<u16> {
        match self {
            Metrics::Afm(_) => None,
            Metrics::TrueType(metrics) => metrics.vertical_glyph_id(character),
        }
    }

    /// Localized glyph id for `character` in `language`, when the font has
    /// `GSUB` `locl` substitutions. Standard-14 AFM fonts carry no `GSUB`
    /// table, so this is always `None` for them.
    pub fn localized_glyph_id(&self, language: &str, character: char) -> Option<u16> {
        match self {
            Metrics::Afm(_) => None,
            Metrics::TrueType(metrics) => metrics.localized_glyph_id(language, character),
        }
    }

    /// Advance width of `character` in font units after `locl`
    /// substitution for `language`. AFM fonts ignore `language`.
    pub fn localized_advance_width(&self, language: &str, character: char) -> f64 {
        match self {
            Metrics::Afm(metrics) => metrics.advance_width(character),
            Metrics::TrueType(metrics) => metrics.localized_advance_width(language, character),
        }
    }
}

#[derive(Default)]
struct RegistryState {
    ttf_paths: BTreeMap<String, String>,
    cache: BTreeMap<String, Option<Metrics>>,
}

fn registry_state() -> &'static RwLock<RegistryState> {
    static STATE: OnceLock<RwLock<RegistryState>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(RegistryState::default()))
}

fn with_registry_write<T>(operation: impl FnOnce(&mut RegistryState) -> T) -> T {
    let mut guard = registry_state()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    operation(&mut guard)
}

/// Process-global metrics cache keyed by font name, mirroring Ruby
/// `Arrolio::FontMetrics::Registry`. A registered TTF file takes priority
/// over the standard-14 AFM data; a failed TTF load falls back to AFM or
/// `None` instead of raising.
pub struct Registry;

impl Registry {
    pub fn register_ttf(font_name: &str, path: &str) {
        with_registry_write(|state| {
            state
                .ttf_paths
                .insert(font_name.to_string(), path.to_string());
            state.cache.remove(font_name);
        });
    }

    /// Registers every `(font_name, path)` pair. In strict mode, returns a
    /// [`ModelError::Render`] listing every missing font file after all
    /// paths have been registered.
    pub fn register_ttf_all(paths: &BTreeMap<String, String>, strict: bool) -> Result<()> {
        let mut missing: Vec<(String, String)> = Vec::new();
        with_registry_write(|state| {
            for (name, path) in paths {
                state.ttf_paths.insert(name.clone(), path.clone());
                state.cache.remove(name);
                if strict && !Path::new(path).exists() {
                    missing.push((name.clone(), path.clone()));
                }
            }
        });
        if strict && !missing.is_empty() {
            let detail = missing
                .iter()
                .map(|(name, path)| format!("{name}={path}"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ModelError::Render {
                message: format!("strict mode: missing required font files: {detail}"),
                missing_fonts: missing,
            });
        }
        Ok(())
    }

    pub fn get(font_name: &str) -> Option<Metrics> {
        with_registry_write(|state| {
            if let Some(cached) = state.cache.get(font_name) {
                return cached.clone();
            }
            let ttf_path = state.ttf_paths.get(font_name).cloned();
            let metrics = match ttf_path {
                Some(path) if Path::new(&path).exists() => {
                    match TrueTypeMetrics::from_file(font_name, Path::new(&path)) {
                        Ok(metrics) => Some(Metrics::TrueType(Arc::new(metrics))),
                        Err(_) => standard_metrics(font_name).map(Metrics::Afm),
                    }
                }
                _ => standard_metrics(font_name).map(Metrics::Afm),
            };
            state.cache.insert(font_name.to_string(), metrics.clone());
            metrics
        })
    }

    pub fn reset() {
        with_registry_write(|state| {
            state.ttf_paths.clear();
            state.cache.clear();
        });
    }

    pub fn known(font_name: &str) -> bool {
        Self::get(font_name).is_some()
    }

    pub fn ttf_paths() -> BTreeMap<String, String> {
        with_registry_write(|state| state.ttf_paths.clone())
    }
}

/// Resolves the font that covers `character` in a fallback chain: returns
/// `primary` when its metrics have a glyph for `character`, otherwise the
/// first font in `fallbacks` whose metrics cover it, otherwise `primary`.
///
/// Fonts are looked up through the process-global [`Registry`], so
/// registered TrueType fonts take priority over the standard-14 AFM data.
pub fn resolve_font_for_char(primary: &str, fallbacks: &[String], character: char) -> String {
    if Registry::get(primary).is_some_and(|metrics| metrics.has_glyph(character)) {
        return primary.to_string();
    }
    for fallback in fallbacks {
        if Registry::get(fallback).is_some_and(|metrics| metrics.has_glyph(character)) {
            return fallback.clone();
        }
    }
    primary.to_string()
}

#[derive(Debug, Clone)]
struct FallbackFont {
    font_name: String,
    metrics: Option<Metrics>,
}

fn has_glyph(metrics: Option<&Metrics>, character: char) -> bool {
    metrics.is_some_and(|metrics| metrics.has_glyph(character))
}

/// Measures text in a registered TrueType font, a standard-14 font, or
/// falls back to the Ruby estimate (0.5em per character) for unknown
/// fonts.
///
/// A measurer may carry a per-character font fallback chain (see
/// [`GlyphMeasurer::with_fallbacks`]): characters the primary font does
/// not cover are measured with the first fallback font that has a glyph
/// for them. With an empty chain (the default) every measurement is
/// identical to the single-font behaviour.
#[derive(Debug, Clone)]
pub struct GlyphMeasurer {
    font_name: String,
    metrics: Option<Metrics>,
    fallbacks: Vec<FallbackFont>,
}

impl GlyphMeasurer {
    pub fn new(font_name: &str) -> Self {
        Self {
            font_name: font_name.to_string(),
            metrics: Registry::get(font_name),
            fallbacks: Vec::new(),
        }
    }

    /// Builds a measurer for `font_name` with a per-character fallback
    /// chain consulted in order when the primary font has no glyph.
    pub fn new_with_fallbacks(font_name: &str, fallbacks: &[String]) -> Self {
        let mut measurer = Self::new(font_name);
        measurer.fallbacks = fallbacks
            .iter()
            .map(|name| FallbackFont {
                font_name: name.clone(),
                metrics: Registry::get(name),
            })
            .collect();
        measurer
    }

    /// Returns a copy of this measurer carrying `fallbacks` as its
    /// per-character fallback chain.
    pub fn with_fallbacks(&self, fallbacks: &[String]) -> Self {
        Self {
            font_name: self.font_name.clone(),
            metrics: self.metrics.clone(),
            fallbacks: fallbacks
                .iter()
                .map(|name| FallbackFont {
                    font_name: name.clone(),
                    metrics: Registry::get(name),
                })
                .collect(),
        }
    }

    /// The fallback font names configured on this measurer, in order.
    pub fn fallback_font_names(&self) -> Vec<String> {
        self.fallbacks
            .iter()
            .map(|fallback| fallback.font_name.clone())
            .collect()
    }

    pub fn available(&self) -> bool {
        self.metrics.is_some()
    }

    pub fn font_name(&self) -> &str {
        &self.font_name
    }

    pub fn metrics(&self) -> Option<&Metrics> {
        self.metrics.as_ref()
    }

    /// Extra line height FOP adds to a line containing a leader for the
    /// primary font, given the paragraph font size in points.
    pub fn leader_extra(&self, font_size: f64) -> f64 {
        self.metrics
            .as_ref()
            .map(|metrics| metrics.leader_extra(font_size))
            .unwrap_or(0.0)
    }

    /// FOP's vertical metrics `(ascender, descender)` in per-mille em
    /// units for the primary font, or `None` for AFM/unknown fonts.
    pub fn fop_vertical_metrics_mille(&self) -> Option<(i32, i32)> {
        self.metrics
            .as_ref()
            .and_then(|metrics| metrics.fop_vertical_metrics_mille())
    }

    /// Whether the primary font or any fallback font covers `character`.
    pub fn has_glyph(&self, character: char) -> bool {
        if self
            .metrics
            .as_ref()
            .is_some_and(|metrics| metrics.has_glyph(character))
        {
            return true;
        }
        self.fallbacks
            .iter()
            .any(|fallback| has_glyph(fallback.metrics.as_ref(), character))
    }

    /// The font name that covers `character`: the primary font when it has
    /// a glyph, otherwise the first fallback covering it, otherwise the
    /// primary font.
    pub fn resolve_font_for_char(&self, character: char) -> String {
        if self
            .metrics
            .as_ref()
            .is_some_and(|metrics| metrics.has_glyph(character))
        {
            return self.font_name.clone();
        }
        for fallback in &self.fallbacks {
            if has_glyph(fallback.metrics.as_ref(), character) {
                return fallback.font_name.clone();
            }
        }
        self.font_name.clone()
    }

    /// Metrics for `character`: the primary font's when the fallback chain
    /// is empty or covers the character, otherwise the first fallback
    /// covering it (falling back to the primary font's metrics). Returns
    /// `None` for unknown fonts so callers use the 0.5em estimate.
    fn metrics_for_char(&self, character: char) -> Option<&Metrics> {
        if self.fallbacks.is_empty() {
            return self.metrics.as_ref();
        }
        if self
            .metrics
            .as_ref()
            .is_some_and(|metrics| metrics.has_glyph(character))
        {
            return self.metrics.as_ref();
        }
        for fallback in &self.fallbacks {
            if has_glyph(fallback.metrics.as_ref(), character) {
                return fallback.metrics.as_ref();
            }
        }
        self.metrics.as_ref()
    }

    pub fn advance_width(&self, character: char, font_size: f64) -> f64 {
        match self.metrics_for_char(character) {
            Some(metrics) => metrics.advance_width(character) * font_size / metrics.units_per_em(),
            None => font_size * 0.5,
        }
    }

    /// Pair kerning adjustment for `(left, right)` scaled by `font_size`.
    /// With a fallback chain, kerning applies only when both characters
    /// resolve to the same font; unknown fonts and unkerned pairs return
    /// 0.
    pub fn kern(&self, left: char, right: char, font_size: f64) -> f64 {
        if self.fallbacks.is_empty() {
            return self
                .metrics
                .as_ref()
                .map(|metrics| metrics.kern_pair(left, right, font_size))
                .unwrap_or(0.0);
        }
        let left_font = self.resolve_font_for_char(left);
        if left_font != self.resolve_font_for_char(right) {
            return 0.0;
        }
        let metrics = if left_font == self.font_name {
            self.metrics.as_ref()
        } else {
            self.fallbacks
                .iter()
                .find(|fallback| fallback.font_name == left_font)
                .and_then(|fallback| fallback.metrics.as_ref())
        };
        metrics
            .map(|metrics| metrics.kern_pair(left, right, font_size))
            .unwrap_or(0.0)
    }

    pub fn width_of_string(&self, text: &str, font_size: f64) -> f64 {
        if self.fallbacks.is_empty() {
            return match &self.metrics {
                Some(metrics) => metrics.width_of_string(text, font_size),
                None => text.chars().count() as f64 * font_size * 0.5,
            };
        }
        text.chars()
            .map(|character| self.advance_width(character, font_size))
            .sum()
    }

    /// Ruby `GlyphMeasurer#width_of_string(font_name:)`: a paragraph-level
    /// measurer can price a run that carries another font name. The
    /// measurer's fallback chain applies to the resolved font as well.
    pub fn width_of_string_with_font(
        &self,
        text: &str,
        font_size: f64,
        font_name: Option<&str>,
    ) -> f64 {
        match font_name {
            None => self.width_of_string(text, font_size),
            Some(name) if name == self.font_name => self.width_of_string(text, font_size),
            Some(name) => {
                if self.fallbacks.is_empty() {
                    match Registry::get(name) {
                        Some(metrics) => metrics.width_of_string(text, font_size),
                        None => text.chars().count() as f64 * font_size * 0.5,
                    }
                } else {
                    let fallbacks = self.fallback_font_names();
                    GlyphMeasurer::new_with_fallbacks(name, &fallbacks)
                        .width_of_string(text, font_size)
                }
            }
        }
    }

    pub fn width_of_run(
        &self,
        text: &str,
        font_size: f64,
        character_spacing: f64,
        word_spacing: f64,
    ) -> f64 {
        self.width_of_run_with_font(text, font_size, character_spacing, word_spacing, None)
    }

    pub fn width_of_run_with_font(
        &self,
        text: &str,
        font_size: f64,
        character_spacing: f64,
        word_spacing: f64,
        font_name: Option<&str>,
    ) -> f64 {
        let base = self.width_of_string_with_font(text, font_size, font_name);
        let character_count = text.chars().count() as f64;
        let word_count = text
            .chars()
            .filter(|character| *character == ' ' || *character == '\u{a0}')
            .count() as f64;
        base + character_spacing * (character_count - 1.0).max(0.0) + word_spacing * word_count
    }

    pub fn ascender(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.ascender(font_size),
            None => font_size * 0.8,
        }
    }

    pub fn descender(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.descender(font_size),
            None => -font_size * 0.2,
        }
    }

    pub fn cap_height(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.cap_height(font_size),
            None => font_size * 0.7,
        }
    }

    pub fn line_height(&self, font_size: f64, line_spacing: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.line_height(font_size, line_spacing),
            None => font_size * 1.2,
        }
    }

    pub fn vertical_ascender(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.vertical_ascender(font_size),
            None => font_size * 0.8,
        }
    }

    pub fn vertical_descender(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.vertical_descender(font_size),
            None => -font_size * 0.2,
        }
    }

    pub fn vertical_height(&self, font_size: f64) -> f64 {
        match &self.metrics {
            Some(metrics) => metrics.vertical_height(font_size),
            None => font_size,
        }
    }

    pub fn vertical_advance(&self, character: char, font_size: f64) -> f64 {
        match self.metrics_for_char(character) {
            Some(metrics) => metrics.vertical_advance(character, font_size),
            None => font_size,
        }
    }

    /// Vertical-form glyph id for `character`, or `None` when the
    /// resolved metrics have no vertical substitution or the character
    /// is unknown.
    pub fn vertical_glyph_id(&self, character: char) -> Option<u16> {
        self.metrics_for_char(character)
            .and_then(|metrics| metrics.vertical_glyph_id(character))
    }

    /// Localized glyph id for `character` in `language` (a BCP 47 tag such
    /// as `zh-Hant`), or `None` when the resolved metrics have no `locl`
    /// substitution for it or the character is unknown.
    pub fn localized_glyph_id(&self, language: &str, character: char) -> Option<u16> {
        self.metrics_for_char(character)
            .and_then(|metrics| metrics.localized_glyph_id(language, character))
    }

    /// Advance width of `character` scaled by `font_size` after `locl`
    /// substitution for `language`. Unknown fonts fall back to the 0.5em
    /// per-character estimate.
    pub fn localized_advance_width(&self, language: &str, character: char, font_size: f64) -> f64 {
        match self.metrics_for_char(character) {
            Some(metrics) => {
                metrics.localized_advance_width(language, character) * font_size
                    / metrics.units_per_em()
            }
            None => font_size * 0.5,
        }
    }

    pub fn space_width(&self, font_size: f64) -> f64 {
        self.advance_width(' ', font_size)
    }
}
