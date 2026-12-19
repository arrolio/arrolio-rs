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

use ttf_parser::{head, hhea, loca, maxp, os2, GlyphId};

use crate::error::{ModelError, Result};
use crate::font_tables;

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
}

struct SubsetBuild {
    closure: BTreeSet<u16>,
    bytes: Vec<u8>,
    gid_map: BTreeMap<u16, u16>,
}

/// Parses a TrueType font and produces Type0/CIDFontType2 embedding data,
/// mirroring Ruby `Arrolio::Font::Embedder`.
#[derive(Debug, Clone)]
pub struct Embedder {
    font_path: PathBuf,
    base_font_name: String,
    data: Vec<u8>,
    unicode_to_gid: BTreeMap<u32, u16>,
    advances: Vec<u16>,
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
        let face = font_tables::raw_face(&data).ok_or_else(|| {
            ModelError::Validation(format!("failed to parse font {}", font_path.display()))
        })?;
        let unicode_to_gid = font_tables::unicode_mappings(&data);
        let advances = font_tables::glyph_advances(&face).unwrap_or_default();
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
        let base_font_name = base_font_name.map(str::to_string).unwrap_or_else(|| {
            font_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "EmbeddedFont".to_string())
        });
        Ok(Self {
            font_path,
            base_font_name,
            data,
            unicode_to_gid,
            advances,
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

    /// The original `cmap` glyph id for `codepoint`, or 0 when absent.
    pub fn glyph_id_for_codepoint(&self, codepoint: u32) -> u16 {
        self.unicode_to_gid.get(&codepoint).copied().unwrap_or(0)
    }

    /// The glyph id to encode `codepoint` with: the subset cmap after
    /// [`Embedder::embed`], else the original cmap.
    pub fn subset_gid_for_codepoint(&self, codepoint: u32) -> u16 {
        match &self.subset_maps {
            Some(maps) => maps.cp_to_gid.get(&codepoint).copied().unwrap_or(0),
            None => self.glyph_id_for_codepoint(codepoint),
        }
    }

    /// Subsets the font to the glyphs used by `codepoints` plus `.notdef`
    /// and composite components, preserving glyph ids.
    pub fn subset(&self, codepoints: &[u32]) -> Result<SubsetFont> {
        let build = self.build_subset(codepoints)?;
        Ok(SubsetFont {
            bytes: build.bytes,
            gid_map: build.gid_map,
        })
    }

    /// Subsets the font and returns all Type0/CIDFontType2 embedding
    /// data. Also updates the subset cmap used by [`TextEncoder`].
    pub fn embed(&mut self, codepoints: &[u32]) -> Result<EmbeddedFont> {
        let build = self.build_subset(codepoints)?;
        let cp_to_gid: BTreeMap<u32, u16> = self
            .unicode_to_gid
            .iter()
            .filter(|(_, gid)| build.closure.contains(gid))
            .map(|(codepoint, gid)| (*codepoint, *gid))
            .collect();
        let ordered = invert_prefer_ascii(&cp_to_gid);
        let gid_to_cp: BTreeMap<u16, u32> = ordered.iter().copied().collect();
        let units_per_em = i64::from(self.units_per_em.max(1));
        let mut widths = BTreeMap::new();
        for &(subset_gid, codepoint) in &ordered {
            let Some(&original_gid) = self.unicode_to_gid.get(&codepoint) else {
                continue;
            };
            let advance = self
                .advances
                .get(original_gid as usize)
                .copied()
                .unwrap_or(0);
            let width = (i64::from(advance) * 1000).div_euclid(units_per_em);
            widths.insert(subset_gid, width);
        }
        let to_unicode = build_tounicode_stream(&ordered);
        self.subset_maps = Some(SubsetMaps {
            cp_to_gid: cp_to_gid.clone(),
        });
        Ok(EmbeddedFont {
            base_font_name: self.base_font_name.clone(),
            subset_bytes: build.bytes,
            subset_cp_to_gid: cp_to_gid,
            subset_gid_to_cp: gid_to_cp,
            gid_map: build.gid_map,
            widths,
            to_unicode,
            font_bbox: self.font_bbox,
            ascent: self.ascent,
            descent: self.descent,
            cap_height: self.cap_height,
        })
    }

    fn build_subset(&self, codepoints: &[u32]) -> Result<SubsetBuild> {
        let face = font_tables::raw_face(&self.data).ok_or_else(|| {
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
        for tag in [b"hhea", b"maxp", b"hmtx", b"name", b"post"] {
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
        tables.insert(*b"cmap", build_subset_cmap(&cp_to_gid));
        tables.insert(*b"loca", loca_out);
        tables.insert(*b"glyf", glyf_out);
        let bytes = build_sfnt(tables);
        let gid_map = closure.iter().map(|gid| (*gid, *gid)).collect();
        Ok(SubsetBuild {
            closure,
            bytes,
            gid_map,
        })
    }
}

/// Converts a Unicode string into a 2-byte-big-endian glyph-id sequence
/// for an Identity-H-encoded CIDFont, mirroring Ruby
/// `Arrolio::Font::TextEncoder`.
#[derive(Debug, Clone, Copy)]
pub struct TextEncoder<'a> {
    embedder: &'a Embedder,
}

impl<'a> TextEncoder<'a> {
    pub fn new(embedder: &'a Embedder) -> Self {
        Self { embedder }
    }

    pub fn embedder(&self) -> &'a Embedder {
        self.embedder
    }

    pub fn encode(&self, text: &str) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(text.chars().count() * 2);
        for character in text.chars() {
            let gid = self.embedder.subset_gid_for_codepoint(u32::from(character));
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
        .map(|(gid, codepoint)| format!("<{gid:04X}> <{codepoint:04X}>"))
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
/// `Cmap::Builder`: a format 4 subtable for BMP code points and a
/// format 12 subtable when supplementary-plane code points are present.
fn build_subset_cmap(mappings: &BTreeMap<u32, u16>) -> Vec<u8> {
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
