//! TrueType font embedding and Identity-H text encoding, mirroring Ruby
//! `Arrolio::Font::Embedder` and `Arrolio::Font::TextEncoder`.
//!
//! The Ruby embedder writes PDF objects through pdfrb; this module
//! instead returns plain data ([`EmbeddedFont`] / [`SubsetFont`]) for the
//! PDF renderer to serialize: a sparse TrueType subset whose glyph ids
//! are preserved (unused glyphs are emptied, `loca`/`glyf`/`cmap` are
//! rebuilt and checksums recomputed), per-glyph widths in 1000-unit PDF
//! glyph space, descriptor metrics and the ToUnicode CMap stream.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ttf_parser::{head, hhea, loca, maxp, os2, vorg, GlyphId};

use serde::{Deserialize, Serialize};

use crate::error::{ModelError, Result};
use crate::font_tables;
use crate::gsub::{language_system_tag, LocalizedSubstitutions, VerticalSubstitutions};

/// Whether `character` is a Unicode variation selector (VS1–VS16 in
/// U+FE00–U+FE0F or VS17–VS256 in U+E0100–U+E01EF).
pub fn is_variation_selector(character: char) -> bool {
    matches!(u32::from(character), 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

/// Vertical metrics for a PDF vertical font (`/DW2`, `/W2` and `/VORG` on
/// a CIDFontType2), in 1000-unit PDF glyph space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerticalMetrics {
    /// Default vertical advance (`DW2[0]`), the em advance.
    pub default_advance: i64,
    /// Default vertical origin Y (`DW2[1]` is `-default_origin_y`):
    /// the `VORG` default when present, else the `vhea` ascender, else
    /// the horizontal ascent.
    pub default_origin_y: i64,
    /// Sparse per-glyph vertical advances (`W2` `w1y`) from `vmtx`,
    /// sorted by glyph id. Empty when the font has no `vmtx`.
    pub vertical_advances: Vec<(u16, i64)>,
    /// Sparse per-glyph vertical origin Y overrides (`VORG`), sorted by
    /// glyph id. Empty when the font has no `VORG`.
    pub vertical_origins: Vec<(u16, i64)>,
}

impl Default for VerticalMetrics {
    fn default() -> Self {
        Self {
            default_advance: 1000,
            default_origin_y: 0,
            vertical_advances: Vec::new(),
            vertical_origins: Vec::new(),
        }
    }
}

impl VerticalMetrics {
    /// Vertical advance for `glyph_id`, falling back to the default.
    pub fn advance(&self, glyph_id: u16) -> i64 {
        self.vertical_advances
            .binary_search_by_key(&glyph_id, |(gid, _)| *gid)
            .map(|index| self.vertical_advances[index].1)
            .unwrap_or(self.default_advance)
    }

    /// Vertical origin Y for `glyph_id`, falling back to the default.
    pub fn origin_y(&self, glyph_id: u16) -> i64 {
        self.vertical_origins
            .binary_search_by_key(&glyph_id, |(gid, _)| *gid)
            .map(|index| self.vertical_origins[index].1)
            .unwrap_or(self.default_origin_y)
    }
}

/// A run of consecutive glyph ids sharing a `/W` width array entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidthRun {
    pub start_gid: u16,
    pub widths: Vec<i64>,
}

/// The result of subsetting a font for a set of codepoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsetFont {
    pub bytes: Vec<u8>,
    /// Original glyph id → subset glyph id. Sparse subsetting preserves
    /// glyph ids, so retained glyphs map to themselves.
    pub gid_map: BTreeMap<u16, u16>,
}

/// Everything a PDF renderer needs to emit a Type0 / CIDFontType2
/// Identity-H font.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedFont {
    pub base_font_name: String,
    /// The subset font program (`FontFile2` stream bytes).
    pub subset_bytes: Vec<u8>,
    /// Subset cmap: code point → subject glyph id.
    pub subset_cp_to_gid: BTreeMap<u32, u16>,
    /// Subset inverse cmap, preferring ASCII code points when several
    /// share a glyph.
    pub subset_gid_to_cp: BTreeMap<u16, u32>,
    /// Subset UVS mappings `(base code point, variation selector) ->`
    /// subset glyph id. Default UVS sequences resolve to the base glyph.
    pub subset_variation_to_gid: BTreeMap<(u32, u32), u16>,
    /// Original glyph id → subset glyph id (identity for sparse subsets).
    pub gid_map: BTreeMap<u16, u16>,
    /// Subset glyph id → advance width in 1000-unit PDF glyph space.
    pub widths: BTreeMap<u16, i64>,
    /// ToUnicode CMap stream bytes.
    pub to_unicode: Vec<u8>,
    pub font_bbox: [i64; 4],
    pub ascent: i64,
    pub descent: i64,
    pub cap_height: i64,
    /// Vertical metrics for PDF vertical writing (`/DW2`, `/W2`, `/VORG`).
    pub vertical_metrics: VerticalMetrics,
    /// Vertical glyph substitutions (`vert` / `vrt2`) from the source
    /// font's `GSUB` table, keyed by original glyph id.
    pub vertical_substitutions: BTreeMap<u16, u16>,
    /// Language-localized glyph substitutions (`locl`) retained in this
    /// subset, keyed by original glyph id. Empty when no language was
    /// requested or the font declares no `locl` mapping. When several
    /// languages are retained, the first mapping for each glyph wins.
    pub localized_substitutions: BTreeMap<u16, u16>,
}

impl EmbeddedFont {
    /// Groups the per-glyph widths into the compact `/W` array runs
    /// (`[start_gid, [w, ...], ...]`).
    pub fn width_runs(&self) -> Vec<WidthRun> {
        let mut runs: Vec<WidthRun> = Vec::new();
        for (&gid, &width) in &self.widths {
            match runs.last_mut() {
                Some(run)
                    if u32::from(gid) == u32::from(run.start_gid) + run.widths.len() as u32 =>
                {
                    run.widths.push(width);
                }
                _ => runs.push(WidthRun {
                    start_gid: gid,
                    widths: vec![width],
                }),
            }
        }
        runs
    }
}

#[derive(Debug, Clone)]
struct SubsetMaps {
    cp_to_gid: BTreeMap<u32, u16>,
    variation_to_gid: BTreeMap<(u32, u32), u16>,
}

struct SubsetBuild {
    closure: BTreeSet<u16>,
    bytes: Vec<u8>,
    gid_map: BTreeMap<u16, u16>,
    variation_to_gid: BTreeMap<(u32, u32), u16>,
}

/// Options for subsetting or embedding a font.
///
/// The default options retain no variation sequences, no vertical glyph
/// forms, and no language-localized glyph forms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmbedOptions<'a> {
    /// Ideographic Variation Sequences `(base, selector)` to retain.
    pub variations: &'a [(char, char)],
    /// Retain the vertical glyph substitutions (`vrt2` / `vert`) of every
    /// requested glyph.
    pub vertical: bool,
    /// BCP 47 language tag (e.g. `zh-Hant`) selecting `GSUB` `locl`
    /// localized glyph substitutions to retain.
    pub language: Option<&'a str>,
}

/// Parses a TrueType font and produces Type0/CIDFontType2 embedding data,
/// mirroring Ruby `Arrolio::Font::Embedder`.
#[derive(Debug, Clone)]
pub struct Embedder {
    font_path: PathBuf,
    base_font_name: String,
    face_index: u32,
    data: Vec<u8>,
    unicode_to_gid: BTreeMap<u32, u16>,
    variations: font_tables::VariationMappings,
    advances: Vec<u16>,
    vertical_advances: Option<Vec<u16>>,
    vertical_ascender: Option<i16>,
    vorg_default_y: Option<i16>,
    vorg_origins: BTreeMap<u16, i16>,
    gsub_data: Option<Vec<u8>>,
    vertical_substitutions: VerticalSubstitutions,
    units_per_em: u16,
    font_bbox: [i64; 4],
    ascent: i64,
    descent: i64,
    cap_height: i64,
    subset_maps: Option<SubsetMaps>,
}

impl Embedder {
    /// Loads `font_path`. When `base_font_name` is `None` the file stem
    /// is used, like Ruby's `File.basename(font_path, '.*')`.
    pub fn new(font_path: impl AsRef<Path>, base_font_name: Option<&str>) -> Result<Self> {
        let font_path = font_path.as_ref().to_path_buf();
        let data = std::fs::read(&font_path).map_err(|error| {
            ModelError::Validation(format!(
                "failed to read font {}: {error}",
                font_path.display()
            ))
        })?;
        let base_font_name = base_font_name.map(str::to_string).unwrap_or_else(|| {
            font_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "EmbeddedFont".to_string())
        });
        let face_index = font_tables::face_index_for_name(&data, &base_font_name);
        let face = font_tables::raw_face_at(&data, face_index).ok_or_else(|| {
            ModelError::Validation(format!("failed to parse font {}", font_path.display()))
        })?;
        let unicode_to_gid = font_tables::unicode_mappings_at(&data, face_index);
        let variations = font_tables::variation_mappings_at(&data, face_index);
        let advances = font_tables::glyph_advances(&face).unwrap_or_default();
        let vertical_advances = font_tables::vertical_glyph_advances(&face);
        let vhea_table =
            font_tables::table(&face, b"vhea").and_then(ttf_parser::vhea::Table::parse);
        let vertical_ascender = vhea_table.map(|table| table.ascender);
        let vorg_table = font_tables::table(&face, b"VORG").and_then(vorg::Table::parse);
        let (vorg_default_y, vorg_origins) = match vorg_table {
            Some(table) => {
                let mut origins = BTreeMap::new();
                for metric in table.metrics {
                    origins.insert(metric.glyph_id.0, metric.y);
                }
                (Some(table.default_y), origins)
            }
            None => (None, BTreeMap::new()),
        };
        let gsub_data = font_tables::table(&face, b"GSUB").map(|table| table.to_vec());
        let vertical_substitutions = gsub_data
            .as_deref()
            .map(VerticalSubstitutions::from_gsub_table)
            .unwrap_or_default();
        let head_table = font_tables::table(&face, b"head").and_then(head::Table::parse);
        let units_per_em = head_table.map(|head| head.units_per_em).unwrap_or(1000);
        let font_bbox = match head_table {
            Some(head) => {
                let scale = 1000.0_f64 / f64::from(units_per_em);
                [
                    (f64::from(head.global_bbox.x_min) * scale) as i64,
                    (f64::from(head.global_bbox.y_min) * scale) as i64,
                    (f64::from(head.global_bbox.x_max) * scale) as i64,
                    (f64::from(head.global_bbox.y_max) * scale) as i64,
                ]
            }
            None => [0, 0, 1000, 1000],
        };
        let hhea_table = font_tables::table(&face, b"hhea").and_then(hhea::Table::parse);
        let ascent = hhea_table
            .map(|table| scale_floor(i64::from(table.ascender), units_per_em))
            .unwrap_or(800);
        let descent = hhea_table
            .map(|table| scale_floor(i64::from(table.descender), units_per_em))
            .unwrap_or(-200);
        let cap_height = font_tables::table(&face, b"OS/2")
            .and_then(os2::Table::parse)
            .and_then(|table| table.capital_height())
            .map(|value| scale_floor(i64::from(value), units_per_em))
            .unwrap_or(700);
        Ok(Self {
            font_path,
            base_font_name,
            face_index,
            data,
            unicode_to_gid,
            variations,
            advances,
            vertical_advances,
            vertical_ascender,
            vorg_default_y,
            vorg_origins,
            gsub_data,
            vertical_substitutions,
            units_per_em,
            font_bbox,
            ascent,
            descent,
            cap_height,
            subset_maps: None,
        })
    }

    pub fn font_path(&self) -> &Path {
        &self.font_path
    }

    pub fn base_font_name(&self) -> &str {
        &self.base_font_name
    }

    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    pub fn font_bbox(&self) -> [i64; 4] {
        self.font_bbox
    }

    pub fn ascent(&self) -> i64 {
        self.ascent
    }

    pub fn descent(&self) -> i64 {
        self.descent
    }

    pub fn cap_height(&self) -> i64 {
        self.cap_height
    }

    /// Vertical advance in font units for `glyph_id` from `vmtx`, or the
    /// em advance (`units_per_em`) when the font has no vertical metrics.
    pub fn vertical_advance(&self, glyph_id: u16) -> u16 {
        self.vertical_advances
            .as_ref()
            .and_then(|advances| advances.get(usize::from(glyph_id)).copied())
            .unwrap_or(self.units_per_em)
    }

    /// The original `cmap` glyph id for `codepoint`, or 0 when absent.
    pub fn glyph_id_for_codepoint(&self, codepoint: u32) -> u16 {
        self.unicode_to_gid.get(&codepoint).copied().unwrap_or(0)
    }

    /// The font's `GSUB` vertical glyph substitutions (`vrt2` preferred
    /// over `vert`).
    pub fn vertical_substitutions(&self) -> &VerticalSubstitutions {
        &self.vertical_substitutions
    }

    /// The vertical-form glyph id for `glyph_id` (`vert` / `vrt2`), or
    /// `glyph_id` when the font has no vertical substitution.
    pub fn vertical_glyph_id(&self, glyph_id: u16) -> u16 {
        self.vertical_substitutions.substitute(glyph_id)
    }

    /// The original-font vertical-form glyph id for `codepoint`.
    pub fn vertical_glyph_id_for_codepoint(&self, codepoint: u32) -> u16 {
        self.vertical_glyph_id(self.glyph_id_for_codepoint(codepoint))
    }

    /// The original-font vertical-form glyph id for `codepoint` with an
    /// optional Ideographic Variation Sequence selector, applied after
    /// the variation glyph is selected.
    pub fn vertical_glyph_id_for_codepoint_with_variation(
        &self,
        codepoint: u32,
        variation_selector: Option<u32>,
    ) -> u16 {
        self.vertical_glyph_id(
            self.glyph_id_for_codepoint_with_variation(codepoint, variation_selector),
        )
    }

    /// The font's `GSUB` language-localized glyph substitutions (`locl`)
    /// for the BCP 47 `language` tag (e.g. `zh-Hant`).
    pub fn localized_substitutions(&self, language: &str) -> LocalizedSubstitutions {
        let Some(tag) = language_system_tag(language) else {
            return LocalizedSubstitutions::default();
        };
        self.gsub_data
            .as_deref()
            .map(|table| LocalizedSubstitutions::from_gsub_table(table, Some(tag)))
            .unwrap_or_default()
    }

    /// The localized-form glyph id for `glyph_id` (`GSUB` `locl`) in
    /// `language`, or `glyph_id` when the font has no localized form.
    pub fn localized_glyph_id(&self, language: &str, glyph_id: u16) -> u16 {
        self.localized_substitutions(language).substitute(glyph_id)
    }

    /// The original-font localized-form glyph id for `codepoint` in
    /// `language`.
    pub fn localized_glyph_id_for_codepoint(&self, language: &str, codepoint: u32) -> u16 {
        self.localized_glyph_id(language, self.glyph_id_for_codepoint(codepoint))
    }

    /// The original-font localized-form glyph id for `codepoint` with an
    /// optional Ideographic Variation Sequence selector, applying `locl`
    /// after the variation glyph is selected.
    pub fn localized_glyph_id_for_codepoint_with_variation(
        &self,
        language: &str,
        codepoint: u32,
        variation_selector: Option<u32>,
    ) -> u16 {
        self.localized_glyph_id(
            language,
            self.glyph_id_for_codepoint_with_variation(codepoint, variation_selector),
        )
    }

    /// The subset-state localized-form glyph id for `codepoint` after
    /// [`Embedder::embed`] / [`Embedder::embed_with_options`].
    pub fn subset_localized_gid_for_codepoint(&self, language: &str, codepoint: u32) -> u16 {
        self.localized_glyph_id(language, self.subset_gid_for_codepoint(codepoint))
    }

    /// The subset-state vertical-form glyph id for `codepoint` after
    /// [`Embedder::embed`] / [`Embedder::embed_with_variations_and_vertical`].
    pub fn subset_vertical_gid_for_codepoint(&self, codepoint: u32) -> u16 {
        self.subset_vertical_gid_for_codepoint_with_variation(codepoint, None)
    }

    /// Subset-state counterpart of
    /// [`Embedder::vertical_glyph_id_for_codepoint_with_variation`].
    pub fn subset_vertical_gid_for_codepoint_with_variation(
        &self,
        codepoint: u32,
        variation_selector: Option<u32>,
    ) -> u16 {
        self.vertical_glyph_id(
            self.subset_gid_for_codepoint_with_variation(codepoint, variation_selector),
        )
    }

    fn variation_gid(&self, base: u32, selector: u32) -> Option<u16> {
        self.variations.gid(base, selector, &self.unicode_to_gid)
    }

    fn subset_variation_gid(&self, base: u32, selector: u32) -> Option<u16> {
        match &self.subset_maps {
            Some(maps) => maps.variation_to_gid.get(&(base, selector)).copied(),
            None => self.variation_gid(base, selector),
        }
    }

    /// The original glyph id for the Ideographic Variation Sequence
    /// `base` + `selector`, or `None` when the font declares no UVS
    /// mapping for the pair. Default UVS sequences resolve to the base
    /// glyph.
    pub fn glyph_id_for_variation(&self, base: char, selector: char) -> Option<u16> {
        self.variation_gid(u32::from(base), u32::from(selector))
    }

    /// The glyph id for `codepoint`, applying `variation_selector` when
    /// given. An undefined variation sequence falls back to the base
    /// codepoint's glyph.
    pub fn glyph_id_for_codepoint_with_variation(
        &self,
        codepoint: u32,
        variation_selector: Option<u32>,
    ) -> u16 {
        match variation_selector {
            Some(selector) => self
                .variation_gid(codepoint, selector)
                .unwrap_or_else(|| self.glyph_id_for_codepoint(codepoint)),
            None => self.glyph_id_for_codepoint(codepoint),
        }
    }

    /// The glyph id to encode `codepoint` with: the subset cmap after
    /// [`Embedder::embed`], else the original cmap.
    pub fn subset_gid_for_codepoint(&self, codepoint: u32) -> u16 {
        match &self.subset_maps {
            Some(maps) => maps.cp_to_gid.get(&codepoint).copied().unwrap_or(0),
            None => self.glyph_id_for_codepoint(codepoint),
        }
    }

    /// The glyph id for the Ideographic Variation Sequence `base` +
    /// `selector` in the subset maps after [`Embedder::embed`] /
    /// [`Embedder::embed_with_variations`], else in the original font.
    pub fn subset_gid_for_variation(&self, base: char, selector: char) -> Option<u16> {
        self.subset_variation_gid(u32::from(base), u32::from(selector))
    }

    /// Subset-state counterpart of
    /// [`Embedder::glyph_id_for_codepoint_with_variation`].
    pub fn subset_gid_for_codepoint_with_variation(
        &self,
        codepoint: u32,
        variation_selector: Option<u32>,
    ) -> u16 {
        match variation_selector {
            Some(selector) => self
                .subset_variation_gid(codepoint, selector)
                .unwrap_or_else(|| self.subset_gid_for_codepoint(codepoint)),
            None => self.subset_gid_for_codepoint(codepoint),
        }
    }

    /// Subsets the font to the glyphs used by `codepoints` plus `.notdef`
    /// and composite components, preserving glyph ids.
    pub fn subset(&self, codepoints: &[u32]) -> Result<SubsetFont> {
        self.subset_with_variations(codepoints, &[])
    }

    /// Subsets the font to the glyphs used by `codepoints` and the
    /// Ideographic Variation Sequences `(base, selector)` plus `.notdef`
    /// and composite components, preserving glyph ids. Retained variation
    /// sequences are rebuilt into a `cmap` format 14 subtable.
    pub fn subset_with_variations(
        &self,
        codepoints: &[u32],
        variations: &[(char, char)],
    ) -> Result<SubsetFont> {
        self.subset_with_variations_and_vertical(codepoints, variations, false)
    }

    /// Like [`Embedder::subset_with_variations`], also retaining the
    /// vertical glyph substitutions (`vrt2` / `vert`) of every requested
    /// glyph when `vertical` is true.
    pub fn subset_with_variations_and_vertical(
        &self,
        codepoints: &[u32],
        variations: &[(char, char)],
        vertical: bool,
    ) -> Result<SubsetFont> {
        self.subset_with_options(
            codepoints,
            &EmbedOptions {
                variations,
                vertical,
                language: None,
            },
        )
    }

    /// Subsets the font retaining the glyphs selected by `options`:
    /// variation sequences, vertical substitutions (`vrt2` / `vert`) and
    /// language-localized substitutions (`locl`).
    pub fn subset_with_options(
        &self,
        codepoints: &[u32],
        options: &EmbedOptions<'_>,
    ) -> Result<SubsetFont> {
        let localized = self.localized_map(options.language);
        let localized_maps: Vec<&LocalizedSubstitutions> = localized.iter().collect();
        let build = self.build_subset(
            codepoints,
            options.variations,
            options.vertical,
            &localized_maps,
        )?;
        Ok(SubsetFont {
            bytes: build.bytes,
            gid_map: build.gid_map,
        })
    }

    /// Like [`Embedder::subset_with_options`], also retaining the localized
    /// glyph substitutions of every language in `languages`.
    pub fn subset_with_languages(
        &self,
        codepoints: &[u32],
        options: &EmbedOptions<'_>,
        languages: &[&str],
    ) -> Result<SubsetFont> {
        let localized_maps = self.localized_maps(languages);
        let refs: Vec<&LocalizedSubstitutions> = localized_maps.iter().collect();
        let build = self.build_subset(codepoints, options.variations, options.vertical, &refs)?;
        Ok(SubsetFont {
            bytes: build.bytes,
            gid_map: build.gid_map,
        })
    }

    /// Subsets the font and returns all Type0/CIDFontType2 embedding
    /// data. Also updates the subset cmap used by [`TextEncoder`].
    pub fn embed(&mut self, codepoints: &[u32]) -> Result<EmbeddedFont> {
        self.embed_with_variations(codepoints, &[])
    }

    /// Like [`Embedder::embed`], also retaining the vertical glyph
    /// substitutions of every requested glyph.
    pub fn embed_vertical(&mut self, codepoints: &[u32]) -> Result<EmbeddedFont> {
        self.embed_with_variations_and_vertical(codepoints, &[], true)
    }

    /// Like [`Embedder::embed`], also retaining the Ideographic Variation
    /// Sequences `(base, selector)`. Variation glyphs are added to the
    /// subset glyph closure and their `ToUnicode` entry maps back to the
    /// base code point (unless a normal code point already owns the
    /// glyph).
    pub fn embed_with_variations(
        &mut self,
        codepoints: &[u32],
        variations: &[(char, char)],
    ) -> Result<EmbeddedFont> {
        self.embed_with_variations_and_vertical(codepoints, variations, false)
    }

    /// Like [`Embedder::embed_with_variations`], also retaining the
    /// vertical glyph substitutions (`vrt2` / `vert`) of every requested
    /// glyph when `vertical` is true. Substituted glyphs are included in
    /// the subset closure, their widths, and `ToUnicode` (mapped back to
    /// the base code point unless another code point owns the glyph).
    pub fn embed_with_variations_and_vertical(
        &mut self,
        codepoints: &[u32],
        variations: &[(char, char)],
        vertical: bool,
    ) -> Result<EmbeddedFont> {
        self.embed_with_options(
            codepoints,
            &EmbedOptions {
                variations,
                vertical,
                language: None,
            },
        )
    }

    /// Like [`Embedder::embed_with_variations_and_vertical`], also
    /// retaining the language-localized glyph substitutions (`GSUB`
    /// `locl`) for `language` when given. `locl` selects the localized
    /// base glyph first; vertical substitution is then applied to that
    /// localized glyph. Localized and vertical glyphs are included in the
    /// subset closure, their widths, and `ToUnicode` (mapped back to the
    /// base code point unless another code point owns the glyph).
    pub fn embed_with_variations_and_vertical_and_language(
        &mut self,
        codepoints: &[u32],
        variations: &[(char, char)],
        vertical: bool,
        language: Option<&str>,
    ) -> Result<EmbeddedFont> {
        self.embed_with_options(
            codepoints,
            &EmbedOptions {
                variations,
                vertical,
                language,
            },
        )
    }

    /// Like [`Embedder::embed`], also retaining the language-localized
    /// glyph substitutions (`locl`) for `language`.
    pub fn embed_with_language(
        &mut self,
        codepoints: &[u32],
        language: &str,
    ) -> Result<EmbeddedFont> {
        self.embed_with_options(
            codepoints,
            &EmbedOptions {
                variations: &[],
                vertical: false,
                language: Some(language),
            },
        )
    }

    /// Embeds the font retaining the glyphs selected by `options`.
    pub fn embed_with_options(
        &mut self,
        codepoints: &[u32],
        options: &EmbedOptions<'_>,
    ) -> Result<EmbeddedFont> {
        let languages: Vec<&str> = options.language.into_iter().collect();
        self.embed_with_languages(codepoints, options, &languages)
    }

    /// Like [`Embedder::embed_with_options`], retaining localized glyphs
    /// for every language in `languages` (for example a document-level
    /// language plus per-run language overrides).
    pub fn embed_with_languages(
        &mut self,
        codepoints: &[u32],
        options: &EmbedOptions<'_>,
        languages: &[&str],
    ) -> Result<EmbeddedFont> {
        let localized_maps = self.localized_maps(languages);
        let refs: Vec<&LocalizedSubstitutions> = localized_maps.iter().collect();
        let build = self.build_subset(codepoints, options.variations, options.vertical, &refs)?;
        let cp_to_gid: BTreeMap<u32, u16> = self
            .unicode_to_gid
            .iter()
            .filter(|(_, gid)| build.closure.contains(gid))
            .map(|(codepoint, gid)| (*codepoint, *gid))
            .collect();
        let ordered = invert_prefer_ascii(&cp_to_gid);
        let mut gid_to_cp: BTreeMap<u16, u32> = ordered.iter().copied().collect();
        let mut to_unicode_order = ordered.clone();
        // Variation glyphs map back to their base code point in ToUnicode
        // unless a normal code point already owns the glyph.
        for (&(base, _selector), &gid) in &build.variation_to_gid {
            if let std::collections::btree_map::Entry::Vacant(entry) = gid_to_cp.entry(gid) {
                entry.insert(base);
                to_unicode_order.push((gid, base));
            }
        }
        // Localized and vertical substitution glyphs likewise map back to
        // their base code point (or variation's base code point) in
        // ToUnicode.
        if options.vertical || !refs.is_empty() {
            let mut candidates: Vec<(u16, u32)> = cp_to_gid
                .iter()
                .map(|(&codepoint, &gid)| (gid, codepoint))
                .collect();
            candidates.extend(
                build
                    .variation_to_gid
                    .iter()
                    .map(|(&(base, _selector), &gid)| (gid, base)),
            );
            for (gid, base_codepoint) in candidates {
                let mut record = |substituted: u16| {
                    if substituted != gid && build.closure.contains(&substituted) {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            gid_to_cp.entry(substituted)
                        {
                            entry.insert(base_codepoint);
                            to_unicode_order.push((substituted, base_codepoint));
                        }
                    }
                };
                if refs.is_empty() {
                    if options.vertical {
                        record(self.vertical_glyph_id(gid));
                    }
                    continue;
                }
                for map in &refs {
                    let localized = map.substitute(gid);
                    if localized != gid {
                        record(localized);
                    }
                    if options.vertical {
                        record(self.vertical_glyph_id(localized));
                    }
                }
            }
        }
        let units_per_em = i64::from(self.units_per_em.max(1));
        let mut widths = BTreeMap::new();
        for &(subset_gid, _) in &to_unicode_order {
            let advance = self
                .advances
                .get(usize::from(subset_gid))
                .copied()
                .unwrap_or(0);
            let width = (i64::from(advance) * 1000).div_euclid(units_per_em);
            widths.insert(subset_gid, width);
        }
        let retained_gids: Vec<u16> = to_unicode_order.iter().map(|(gid, _)| *gid).collect();
        let vertical_metrics = self.build_vertical_metrics(&retained_gids);
        let to_unicode = build_tounicode_stream(&to_unicode_order);
        let mut localized_substitutions = BTreeMap::new();
        for map in &localized_maps {
            for (&gid, &substituted) in map.substitutions() {
                localized_substitutions.entry(gid).or_insert(substituted);
            }
        }
        self.subset_maps = Some(SubsetMaps {
            cp_to_gid: cp_to_gid.clone(),
            variation_to_gid: build.variation_to_gid.clone(),
        });
        Ok(EmbeddedFont {
            base_font_name: self.base_font_name.clone(),
            subset_bytes: build.bytes,
            subset_cp_to_gid: cp_to_gid,
            subset_gid_to_cp: gid_to_cp,
            subset_variation_to_gid: build.variation_to_gid,
            gid_map: build.gid_map,
            widths,
            to_unicode,
            font_bbox: self.font_bbox,
            ascent: self.ascent,
            descent: self.descent,
            cap_height: self.cap_height,
            vertical_metrics,
            vertical_substitutions: self.vertical_substitutions.substitutions().clone(),
            localized_substitutions,
        })
    }

    fn localized_map(&self, language: Option<&str>) -> Option<LocalizedSubstitutions> {
        let language = language?;
        let map = self.localized_substitutions(language);
        (!map.is_empty()).then_some(map)
    }

    fn localized_maps(&self, languages: &[&str]) -> Vec<LocalizedSubstitutions> {
        let mut maps: Vec<LocalizedSubstitutions> = Vec::new();
        for language in languages {
            let map = self.localized_substitutions(language);
            if !map.is_empty() && !maps.contains(&map) {
                maps.push(map);
            }
        }
        maps
    }

    fn build_vertical_metrics(&self, gids: &[u16]) -> VerticalMetrics {
        let units_per_em = self.units_per_em.max(1);
        let default_advance = scale_floor(i64::from(units_per_em), units_per_em);
        let default_origin_y = match (self.vorg_default_y, self.vertical_ascender) {
            (Some(y), _) => scale_floor(i64::from(y), units_per_em),
            (None, Some(ascender)) => scale_floor(i64::from(ascender), units_per_em),
            (None, None) => self.ascent,
        };
        let mut vertical_advances = Vec::new();
        if let Some(advances) = &self.vertical_advances {
            for &gid in gids {
                let advance = advances
                    .get(usize::from(gid))
                    .copied()
                    .unwrap_or(units_per_em);
                vertical_advances.push((gid, scale_floor(i64::from(advance), units_per_em)));
            }
            vertical_advances.sort_unstable_by_key(|(gid, _)| *gid);
            vertical_advances.dedup_by_key(|(gid, _)| *gid);
        }
        let mut vertical_origins = Vec::new();
        for &gid in gids {
            if let Some(&y) = self.vorg_origins.get(&gid) {
                vertical_origins.push((gid, scale_floor(i64::from(y), units_per_em)));
            }
        }
        vertical_origins.sort_unstable_by_key(|(gid, _)| *gid);
        vertical_origins.dedup_by_key(|(gid, _)| *gid);
        VerticalMetrics {
            default_advance,
            default_origin_y,
            vertical_advances,
            vertical_origins,
        }
    }

    fn build_subset(
        &self,
        codepoints: &[u32],
        variations: &[(char, char)],
        vertical: bool,
        localized_maps: &[&LocalizedSubstitutions],
    ) -> Result<SubsetBuild> {
        let face = font_tables::raw_face_at(&self.data, self.face_index).ok_or_else(|| {
            ModelError::Validation(format!("failed to parse font {}", self.font_path.display()))
        })?;
        let maxp_table = font_tables::table(&face, b"maxp")
            .and_then(maxp::Table::parse)
            .ok_or_else(|| {
                ModelError::Validation("font is missing a valid maxp table".to_string())
            })?;
        let num_glyphs = maxp_table.number_of_glyphs.get();
        let head_bytes = font_tables::table(&face, b"head")
            .ok_or_else(|| ModelError::Validation("font is missing a head table".to_string()))?;
        let head_table = head::Table::parse(head_bytes)
            .ok_or_else(|| ModelError::Validation("font has a malformed head table".to_string()))?;
        let loca_bytes = font_tables::table(&face, b"loca")
            .ok_or_else(|| ModelError::Validation("font is missing a loca table".to_string()))?;
        let glyf_bytes = font_tables::table(&face, b"glyf")
            .ok_or_else(|| ModelError::Validation("font is missing a glyf table".to_string()))?;
        let loca_table = loca::Table::parse(
            maxp_table.number_of_glyphs,
            head_table.index_to_location_format,
            loca_bytes,
        )
        .ok_or_else(|| ModelError::Validation("font has a malformed loca table".to_string()))?;

        let mut requested: BTreeSet<u16> = codepoints
            .iter()
            .map(|codepoint| self.glyph_id_for_codepoint(*codepoint))
            .collect();
        for &(base, selector) in variations {
            if let Some(gid) = self.glyph_id_for_variation(base, selector) {
                requested.insert(gid);
            }
        }
        if !localized_maps.is_empty() {
            let base: Vec<u16> = requested.iter().copied().collect();
            for map in localized_maps {
                requested.extend(base.iter().map(|gid| map.substitute(*gid)));
            }
        }
        if vertical {
            let base: Vec<u16> = requested.iter().copied().collect();
            requested.extend(base.iter().map(|gid| self.vertical_glyph_id(*gid)));
        }
        requested.insert(0);
        for gid in &requested {
            if *gid >= num_glyphs {
                return Err(ModelError::Validation(format!(
                    "glyph id {gid} exceeds font's glyph count ({num_glyphs})"
                )));
            }
        }

        // Glyph closure: requested glyphs plus composite components.
        let mut closure: BTreeSet<u16> = BTreeSet::new();
        let mut queue: Vec<u16> = requested.into_iter().collect();
        while let Some(gid) = queue.pop() {
            if !closure.insert(gid) {
                continue;
            }
            let glyph = glyph_slice(glyf_bytes, &loca_table, gid, num_glyphs);
            if is_composite(glyph) {
                for component in composite_components(glyph) {
                    if component < num_glyphs && !closure.contains(&component) {
                        queue.push(component);
                    }
                }
            }
        }

        // Sparse glyf/loca: kept glyphs at their original ids, unused
        // glyph ids become empty ranges.
        let mut glyf_out = Vec::new();
        let mut loca_offsets = Vec::with_capacity(usize::from(num_glyphs) + 1);
        for gid in 0..num_glyphs {
            loca_offsets.push(glyf_out.len() as u32);
            if closure.contains(&gid) {
                glyf_out.extend_from_slice(glyph_slice(glyf_bytes, &loca_table, gid, num_glyphs));
                while glyf_out.len() % 4 != 0 {
                    glyf_out.push(0);
                }
            }
        }
        loca_offsets.push(glyf_out.len() as u32);
        let mut loca_out = Vec::with_capacity(loca_offsets.len() * 4);
        for offset in &loca_offsets {
            loca_out.extend_from_slice(&offset.to_be_bytes());
        }

        let mut tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
        let mut head_out = head_bytes.to_vec();
        if head_out.len() < 54 {
            return Err(ModelError::Validation(
                "font has a malformed head table".to_string(),
            ));
        }
        head_out[8..12].fill(0);
        head_out[50..52].copy_from_slice(&1i16.to_be_bytes());
        tables.insert(*b"head", head_out);
        for tag in [
            b"hhea", b"maxp", b"hmtx", b"name", b"post", b"vhea", b"vmtx", b"VORG",
        ] {
            if let Some(bytes) = font_tables::table(&face, tag) {
                tables.insert(*tag, bytes.to_vec());
            }
        }
        let cp_to_gid: BTreeMap<u32, u16> = self
            .unicode_to_gid
            .iter()
            .filter(|(_, gid)| closure.contains(gid))
            .map(|(codepoint, gid)| (*codepoint, *gid))
            .collect();

        // Retain UVS mappings whose glyphs survive in the subset.
        let mut non_default_variations = BTreeMap::new();
        for (&pair, &gid) in &self.variations.non_default {
            if gid != 0 && closure.contains(&gid) {
                non_default_variations.insert(pair, gid);
            }
        }
        let mut default_variations = BTreeSet::new();
        for &pair in &self.variations.default_sequences {
            if let Some(&gid) = self.unicode_to_gid.get(&pair.0) {
                if gid != 0 && closure.contains(&gid) {
                    default_variations.insert(pair);
                }
            }
        }
        let mut variation_to_gid = BTreeMap::new();
        for &(base, selector) in &default_variations {
            if let Some(&gid) = self.unicode_to_gid.get(&base) {
                variation_to_gid.insert((base, selector), gid);
            }
        }
        for (&pair, &gid) in &non_default_variations {
            variation_to_gid.insert(pair, gid);
        }
        tables.insert(
            *b"cmap",
            build_subset_cmap(&cp_to_gid, &default_variations, &non_default_variations),
        );
        tables.insert(*b"loca", loca_out);
        tables.insert(*b"glyf", glyf_out);
        let bytes = build_sfnt(tables);
        let gid_map = closure.iter().map(|gid| (*gid, *gid)).collect();
        Ok(SubsetBuild {
            closure,
            bytes,
            gid_map,
            variation_to_gid,
        })
    }
}

/// Converts a Unicode string into a 2-byte-big-endian glyph-id sequence
/// for an Identity-H-encoded CIDFont, mirroring Ruby
/// `Arrolio::Font::TextEncoder`. An encoder configured with a language
/// applies the font's `locl` localized glyph substitutions, and a vertical
/// encoder additionally applies the font's `vrt2` / `vert` glyph
/// substitutions to every encoded glyph (after `locl`).
#[derive(Debug, Clone)]
pub struct TextEncoder<'a> {
    embedder: &'a Embedder,
    vertical: bool,
    language: Option<String>,
    localized: LocalizedSubstitutions,
}

impl<'a> TextEncoder<'a> {
    /// Creates a horizontal (non-vertical-substituting) encoder.
    pub fn new(embedder: &'a Embedder) -> Self {
        Self {
            embedder,
            vertical: false,
            language: None,
            localized: LocalizedSubstitutions::default(),
        }
    }

    /// Creates an encoder, enabling `vrt2` / `vert` vertical glyph
    /// substitution when `vertical` is true.
    pub fn with_vertical(embedder: &'a Embedder, vertical: bool) -> Self {
        Self::with_vertical_and_language(embedder, vertical, None)
    }

    /// Creates a horizontal encoder applying the font's `GSUB` `locl`
    /// localized glyph substitutions for `language` (a BCP 47 tag such as
    /// `zh-Hant`).
    pub fn with_language(embedder: &'a Embedder, language: &str) -> Self {
        Self::with_vertical_and_language(embedder, false, Some(language))
    }

    /// Creates an encoder applying `locl` localized glyph substitution
    /// for `language` (when given) and optionally `vrt2` / `vert`
    /// vertical substitution. `locl` is applied first, then vertical
    /// substitution to the localized glyph.
    pub fn with_vertical_and_language(
        embedder: &'a Embedder,
        vertical: bool,
        language: Option<&str>,
    ) -> Self {
        let localized = language
            .map(|language| embedder.localized_substitutions(language))
            .unwrap_or_default();
        Self {
            embedder,
            vertical,
            language: language.map(str::to_string),
            localized,
        }
    }

    pub fn embedder(&self) -> &'a Embedder {
        self.embedder
    }

    /// Whether horizontal glyph substitution is replaced by vertical
    /// `vrt2` / `vert` substitution.
    pub fn vertical(&self) -> bool {
        self.vertical
    }

    /// The BCP 47 language tag selected for `locl` substitution, if any.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// The localized glyph substitutions resolved for this encoder's
    /// language.
    pub fn localized_substitutions(&self) -> &LocalizedSubstitutions {
        &self.localized
    }

    /// Encodes `text` as big-endian glyph ids. A base character followed
    /// by a variation selector (`U+FE00`–`U+FE0F` or `U+E0100`–`U+E01EF`)
    /// is emitted as a single glyph id resolved through the font's UVS
    /// mapping (falling back to the base glyph when the sequence is
    /// undefined); the selector itself is not encoded. With a language,
    /// each glyph id is replaced by its `locl` substitute; in vertical
    /// mode it is then replaced by its `vrt2` / `vert` substitute.
    pub fn encode(&self, text: &str) -> Vec<u8> {
        self.encode_with(text, self.vertical)
    }

    /// Encodes `text` with vertical `vrt2` / `vert` glyph substitution,
    /// regardless of this encoder's configured mode.
    pub fn encode_vertical(&self, text: &str) -> Vec<u8> {
        self.encode_with(text, true)
    }

    fn encode_with(&self, text: &str, vertical: bool) -> Vec<u8> {
        let characters: Vec<char> = text.chars().collect();
        let mut bytes = Vec::with_capacity(characters.len() * 2);
        let mut index = 0;
        while index < characters.len() {
            let character = characters[index];
            let mut gid = if !is_variation_selector(character) {
                if let Some(&selector) = characters
                    .get(index + 1)
                    .filter(|next| is_variation_selector(**next))
                {
                    let gid = self.embedder.subset_gid_for_codepoint_with_variation(
                        u32::from(character),
                        Some(u32::from(selector)),
                    );
                    index += 2;
                    gid
                } else {
                    let gid = self.embedder.subset_gid_for_codepoint(u32::from(character));
                    index += 1;
                    gid
                }
            } else {
                let gid = self.embedder.subset_gid_for_codepoint(u32::from(character));
                index += 1;
                gid
            };
            if !self.localized.is_empty() {
                gid = self.localized.substitute(gid);
            }
            if vertical {
                gid = self.embedder.vertical_glyph_id(gid);
            }
            bytes.extend_from_slice(&gid.to_be_bytes());
        }
        bytes
    }
}

fn scale_floor(value: i64, units_per_em: u16) -> i64 {
    let units = i64::from(units_per_em.max(1));
    (value * 1000).div_euclid(units)
}

fn glyph_slice<'a>(glyf: &'a [u8], loca: &loca::Table<'_>, gid: u16, num_glyphs: u16) -> &'a [u8] {
    if gid >= num_glyphs {
        return &[];
    }
    match loca.glyph_range(GlyphId(gid)) {
        Some(range) => glyf.get(range).unwrap_or(&[]),
        None => &[],
    }
}

fn is_composite(glyph: &[u8]) -> bool {
    glyph.len() >= 2 && i16::from_be_bytes([glyph[0], glyph[1]]) < 0
}

fn composite_components(glyph: &[u8]) -> Vec<u16> {
    let mut components = Vec::new();
    if !is_composite(glyph) || glyph.len() < 10 {
        return components;
    }
    let mut offset = 10usize;
    while offset + 4 <= glyph.len() {
        let flags = u16::from_be_bytes([glyph[offset], glyph[offset + 1]]);
        let component = u16::from_be_bytes([glyph[offset + 2], glyph[offset + 3]]);
        components.push(component);
        offset += 4;
        offset += if flags & 0x0001 != 0 { 4 } else { 2 };
        if flags & 0x0008 != 0 {
            offset += 2;
        } else if flags & 0x0040 != 0 {
            offset += 4;
        } else if flags & 0x0080 != 0 {
            offset += 8;
        }
        if flags & 0x0020 == 0 {
            break;
        }
    }
    components
}

/// Builds GID → code point, preferring ASCII code points when several
/// share a glyph (Ruby `invert_prefer_ascii`). Returns entries in the
/// order glyphs are first encountered.
fn invert_prefer_ascii(cp_to_gid: &BTreeMap<u32, u16>) -> Vec<(u16, u32)> {
    let mut order: Vec<u16> = Vec::new();
    let mut result: BTreeMap<u16, u32> = BTreeMap::new();
    for (&codepoint, &gid) in cp_to_gid {
        match result.get(&gid).copied() {
            None => {
                result.insert(gid, codepoint);
                order.push(gid);
            }
            Some(existing) if codepoint < 0x80 && existing >= 0x80 => {
                result.insert(gid, codepoint);
            }
            Some(_) => {}
        }
    }
    order
        .into_iter()
        .filter_map(|gid| result.get(&gid).map(|codepoint| (gid, *codepoint)))
        .collect()
}

fn build_tounicode_stream(gid_to_cp: &[(u16, u32)]) -> Vec<u8> {
    let mut lines: Vec<String> = vec![
        "/CIDInit /ProcSet findresource begin".to_string(),
        "12 dict begin".to_string(),
        "begincmap".to_string(),
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def".to_string(),
        "/CMapName /Adobe-Identity-UCS def".to_string(),
        "/CMapType 2 def".to_string(),
        "1 begincodespacerange".to_string(),
        "<0000> <FFFF>".to_string(),
        "endcodespacerange".to_string(),
    ];
    let entries: Vec<String> = gid_to_cp
        .iter()
        .map(|(gid, codepoint)| format!("<{gid:04X}> <{}>", to_unicode_hex(*codepoint)))
        .collect();
    for chunk in entries.chunks(100) {
        lines.push(format!("{} beginbfchar", chunk.len()));
        lines.extend(chunk.iter().cloned());
        lines.push("endbfchar".to_string());
    }
    lines.push("endcmap".to_string());
    lines.push("CMapName currentdict /CMap defineresource pop".to_string());
    lines.push("end".to_string());
    lines.push("end".to_string());
    let mut stream = lines.join("\n");
    stream.push('\n');
    stream.into_bytes()
}

/// Formats a code point as PDF ToUnicode UTF-16BE hex, using a surrogate
/// pair for supplementary-plane code points.
fn to_unicode_hex(codepoint: u32) -> String {
    match char::from_u32(codepoint) {
        Some(character) => {
            let mut buffer = [0u16; 2];
            character
                .encode_utf16(&mut buffer)
                .iter()
                .map(|unit| format!("{unit:04X}"))
                .collect()
        }
        None => format!("{codepoint:04X}"),
    }
}

struct BmpSegment {
    start_cp: u16,
    end_cp: u16,
    start_gid: u16,
}

struct CmapGroup {
    start_cp: u32,
    end_cp: u32,
    start_gid: u32,
}

/// Rebuilds a `cmap` table for the subset, mirroring Fontisan's
/// `Cmap::Builder`: a format 4 subtable for BMP code points, a format 12
/// subtable when supplementary-plane code points are present, and a
/// format 14 subtable when UVS mappings are retained.
fn build_subset_cmap(
    mappings: &BTreeMap<u32, u16>,
    default_variations: &BTreeSet<(u32, u32)>,
    non_default_variations: &BTreeMap<(u32, u32), u16>,
) -> Vec<u8> {
    let fallback: BTreeMap<u32, u16> = BTreeMap::from([(0u32, 0u16)]);
    let mappings = if mappings.is_empty() {
        &fallback
    } else {
        mappings
    };
    let bmp: BTreeMap<u32, u16> = mappings
        .iter()
        .filter(|(codepoint, _)| **codepoint <= 0xFFFF)
        .map(|(codepoint, gid)| (*codepoint, *gid))
        .collect();
    let has_supplementary = mappings.keys().any(|codepoint| *codepoint > 0xFFFF);
    let mut subtables: Vec<Vec<u8>> = Vec::new();
    let mut records: Vec<(u16, u16, usize)> = Vec::new();
    if !bmp.is_empty() {
        subtables.push(build_format_4(&bmp));
        let index = subtables.len() - 1;
        records.push((3, 1, index));
        records.push((0, 3, index));
    }
    if has_supplementary {
        subtables.push(build_format_12(mappings));
        let index = subtables.len() - 1;
        records.push((3, 10, index));
        records.push((0, 4, index));
    }
    if !default_variations.is_empty() || !non_default_variations.is_empty() {
        subtables.push(build_format_14(default_variations, non_default_variations));
        let index = subtables.len() - 1;
        records.push((0, 5, index));
    }
    let mut out = Vec::new();
    push_u16(&mut out, 0);
    push_u16(&mut out, records.len() as u16);
    let base = 4 + 8 * records.len();
    let mut offsets = Vec::with_capacity(subtables.len());
    let mut running = base;
    for subtable in &subtables {
        offsets.push(running);
        running += subtable.len();
    }
    for (platform, encoding, index) in records {
        push_u16(&mut out, platform);
        push_u16(&mut out, encoding);
        push_u32(&mut out, offsets[index] as u32);
    }
    for subtable in subtables {
        out.extend_from_slice(&subtable);
    }
    out
}

fn build_format_4(bmp: &BTreeMap<u32, u16>) -> Vec<u8> {
    let mut segments: Vec<BmpSegment> = Vec::new();
    for (&codepoint, &gid) in bmp {
        let codepoint = codepoint as u16;
        match segments.last_mut() {
            Some(current)
                if u32::from(codepoint) == u32::from(current.end_cp) + 1
                    && u32::from(gid)
                        == u32::from(current.start_gid)
                            + (u32::from(codepoint) - u32::from(current.start_cp)) =>
            {
                current.end_cp = codepoint;
            }
            _ => segments.push(BmpSegment {
                start_cp: codepoint,
                end_cp: codepoint,
                start_gid: gid,
            }),
        }
    }
    segments.push(BmpSegment {
        start_cp: 0xFFFF,
        end_cp: 0xFFFF,
        start_gid: 0,
    });
    let seg_count = segments.len();
    let seg_count_x2 = (seg_count * 2) as u16;
    let entry_selector = (usize::BITS - 1 - seg_count.leading_zeros()) as u16;
    let search_range = (2u32 << entry_selector) as u16;
    let range_shift = seg_count_x2 - search_range;
    let mut out = Vec::new();
    push_u16(&mut out, 4);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, seg_count_x2);
    push_u16(&mut out, search_range);
    push_u16(&mut out, entry_selector);
    push_u16(&mut out, range_shift);
    for segment in &segments {
        push_u16(&mut out, segment.end_cp);
    }
    push_u16(&mut out, 0);
    for segment in &segments {
        push_u16(&mut out, segment.start_cp);
    }
    for segment in &segments {
        push_u16(&mut out, segment.start_gid.wrapping_sub(segment.start_cp));
    }
    for _ in &segments {
        push_u16(&mut out, 0);
    }
    let length = out.len() as u16;
    out[2..4].copy_from_slice(&length.to_be_bytes());
    out
}

fn build_format_14(
    default_variations: &BTreeSet<(u32, u32)>,
    non_default_variations: &BTreeMap<(u32, u32), u16>,
) -> Vec<u8> {
    let mut default_by_selector: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &(base, selector) in default_variations {
        default_by_selector.entry(selector).or_default().push(base);
    }
    let mut non_default_by_selector: BTreeMap<u32, Vec<(u32, u16)>> = BTreeMap::new();
    for (&(base, selector), &gid) in non_default_variations {
        non_default_by_selector
            .entry(selector)
            .or_default()
            .push((base, gid));
    }
    let mut selectors: BTreeSet<u32> = default_by_selector.keys().copied().collect();
    selectors.extend(non_default_by_selector.keys().copied());
    let header_size = 10 + 11 * selectors.len();
    let mut out = Vec::new();
    push_u16(&mut out, 14);
    push_u32(&mut out, 0);
    push_u32(&mut out, selectors.len() as u32);
    let mut body = Vec::new();
    for selector in selectors {
        let defaults = default_by_selector.remove(&selector).unwrap_or_default();
        let mut non_defaults = non_default_by_selector
            .remove(&selector)
            .unwrap_or_default();
        let mut default_offset = 0u32;
        if !defaults.is_empty() {
            default_offset = (header_size + body.len()) as u32;
            let ranges = default_uvs_ranges(&defaults);
            push_u32(&mut body, ranges.len() as u32);
            for (start, additional) in ranges {
                push_u24(&mut body, start);
                body.push(additional);
            }
        }
        let mut non_default_offset = 0u32;
        if !non_defaults.is_empty() {
            non_default_offset = (header_size + body.len()) as u32;
            non_defaults.sort_unstable_by_key(|(base, _)| *base);
            push_u32(&mut body, non_defaults.len() as u32);
            for (base, gid) in non_defaults {
                push_u24(&mut body, base);
                push_u16(&mut body, gid);
            }
        }
        push_u24(&mut out, selector);
        push_u32(&mut out, default_offset);
        push_u32(&mut out, non_default_offset);
    }
    out.extend_from_slice(&body);
    let length = out.len() as u32;
    out[2..6].copy_from_slice(&length.to_be_bytes());
    out
}

fn default_uvs_ranges(bases: &[u32]) -> Vec<(u32, u8)> {
    let mut sorted = bases.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<(u32, u8)> = Vec::new();
    for base in sorted {
        match ranges.last_mut() {
            Some((start, additional))
                if u64::from(*start) + u64::from(*additional) + 1 == u64::from(base)
                    && *additional < u8::MAX =>
            {
                *additional += 1;
            }
            _ => ranges.push((base, 0)),
        }
    }
    ranges
}

fn build_format_12(mappings: &BTreeMap<u32, u16>) -> Vec<u8> {
    let mut groups: Vec<CmapGroup> = Vec::new();
    for (&codepoint, &gid) in mappings {
        let gid = u32::from(gid);
        match groups.last_mut() {
            Some(current)
                if codepoint == current.end_cp + 1
                    && gid == current.start_gid + (codepoint - current.start_cp) =>
            {
                current.end_cp = codepoint;
            }
            _ => groups.push(CmapGroup {
                start_cp: codepoint,
                end_cp: codepoint,
                start_gid: gid,
            }),
        }
    }
    let mut out = Vec::new();
    push_u16(&mut out, 12);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, groups.len() as u32);
    for group in &groups {
        push_u32(&mut out, group.start_cp);
        push_u32(&mut out, group.end_cp);
        push_u32(&mut out, group.start_gid);
    }
    let length = out.len() as u32;
    out[4..8].copy_from_slice(&length.to_be_bytes());
    out
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_u24(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes()[1..]);
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn table_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn build_sfnt(tables: BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let num_tables = tables.len();
    let (search_range, entry_selector, range_shift) = if num_tables == 0 {
        (0u16, 0u16, 0u16)
    } else {
        let entry_selector = u32::BITS - 1 - (num_tables as u32).leading_zeros();
        let search_range = (1u32 << entry_selector) * 16;
        let range_shift = num_tables as u32 * 16 - search_range;
        (
            search_range as u16,
            entry_selector as u16,
            range_shift as u16,
        )
    };
    let mut out = Vec::new();
    push_u32(&mut out, 0x0001_0000);
    push_u16(&mut out, num_tables as u16);
    push_u16(&mut out, search_range);
    push_u16(&mut out, entry_selector);
    push_u16(&mut out, range_shift);
    let mut offset = 12 + 16 * num_tables;
    let mut head_offset = None;
    let mut records = Vec::with_capacity(num_tables);
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let checksum = table_checksum(data);
        records.push((*tag, checksum, offset as u32, data.len() as u32));
        if tag == b"head" {
            head_offset = Some(offset);
        }
        body.extend_from_slice(data);
        let padded = (data.len() + 3) & !3;
        body.resize(body.len() + (padded - data.len()), 0);
        offset += padded;
    }
    for (tag, checksum, table_offset, length) in records {
        out.extend_from_slice(&tag);
        push_u32(&mut out, checksum);
        push_u32(&mut out, table_offset);
        push_u32(&mut out, length);
    }
    out.extend_from_slice(&body);
    if let Some(head_offset) = head_offset {
        let total = table_checksum(&out);
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(total);
        out[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}
