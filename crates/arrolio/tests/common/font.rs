//! Synthetic TrueType font builder shared by the font subsystem and PDF
//! embedding integration tests.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const NUM_GLYPHS: usize = 7;
pub const ADVANCES: [u16; NUM_GLYPHS] = [500, 250, 600, 700, 550, 300, 600];
const EXTRA_ADVANCES: [u16; 2] = [650, 675];

#[derive(Clone, Copy, Debug)]
pub struct VerticalSpec<'a> {
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub number_of_v_metrics: u16,
    pub advances: &'a [u16],
    pub vorg_default_y: Option<i16>,
    pub vorg_origins: &'a [(u16, i16)],
}

#[derive(Clone, Copy, Debug)]
pub struct VariationSpec<'a> {
    /// Non-default UVS mappings `(base, selector, gid)`.
    pub non_default: &'a [(u32, u32, u16)],
    /// Default UVS ranges `(selector, start, additional_count)`.
    pub default_ranges: &'a [(u32, u32, u8)],
}

#[derive(Clone)]
pub struct FontSpec<'a> {
    pub family: &'a str,
    pub subfamily: &'a str,
    pub weight_class: u16,
    pub fs_selection: u16,
    pub number_of_h_metrics: u16,
    pub units_per_em: u16,
    pub cap_height: i16,
    pub extra_glyphs: usize,
    pub vertical: Option<VerticalSpec<'a>>,
    pub variations: Option<VariationSpec<'a>>,
    /// Optional raw `GSUB` table bytes (e.g. vertical `vert`/`vrt2`
    /// single substitutions).
    pub gsub: Option<&'a [u8]>,
    /// Optional raw `GPOS` table bytes (e.g. a `kern` feature with PairPos
    /// lookups).
    pub gpos: Option<&'a [u8]>,
    /// Optional raw legacy `kern` table bytes (Format 0 pairs).
    pub kern: Option<&'a [u8]>,
    /// Extra Unicode-to-glyph mappings merged into the `cmap` format 4
    /// subtable (BMP code points only), e.g. a CJK ideograph mapped to a
    /// glyph id added with `extra_glyphs`. Empty by default, leaving the
    /// generated font bytes unchanged.
    pub extra_cmap: &'a [(u32, u16)],
}

impl<'a> Default for FontSpec<'a> {
    fn default() -> Self {
        Self {
            family: "Test Family",
            subfamily: "Regular",
            weight_class: 400,
            fs_selection: 64,
            number_of_h_metrics: NUM_GLYPHS as u16,
            units_per_em: 1000,
            cap_height: 700,
            extra_glyphs: 0,
            vertical: None,
            variations: None,
            gsub: None,
            gpos: None,
            kern: None,
            extra_cmap: &[],
        }
    }
}

fn glyph_count(spec: &FontSpec<'_>) -> usize {
    NUM_GLYPHS + spec.extra_glyphs
}

fn advance_for(glyph_index: usize) -> u16 {
    match glyph_index {
        index if index < NUM_GLYPHS => ADVANCES[index],
        index => EXTRA_ADVANCES
            .get(index - NUM_GLYPHS)
            .copied()
            .unwrap_or(600),
    }
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_i16(out: &mut Vec<u8>, value: i16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn simple_glyph(width: i16, height: i16) -> Vec<u8> {
    let mut glyph = Vec::new();
    push_i16(&mut glyph, 1); // numberOfContours
    push_i16(&mut glyph, 0); // xMin
    push_i16(&mut glyph, 0); // yMin
    push_i16(&mut glyph, width); // xMax
    push_i16(&mut glyph, height); // yMax
    push_u16(&mut glyph, 3); // endPtsOfContours
    push_u16(&mut glyph, 0); // instructionLength
    glyph.extend_from_slice(&[0x01; 4]); // on-curve, 16-bit deltas
    for delta in [0i16, width, 0, -width] {
        push_i16(&mut glyph, delta);
    }
    for delta in [0i16, 0, height, 0] {
        push_i16(&mut glyph, delta);
    }
    glyph
}

fn composite_glyph() -> Vec<u8> {
    let mut glyph = Vec::new();
    push_i16(&mut glyph, -1); // composite
    push_i16(&mut glyph, 0);
    push_i16(&mut glyph, 0);
    push_i16(&mut glyph, 700);
    push_i16(&mut glyph, 750);
    // component A (gid 2) at (0, 0), MORE_COMPONENTS set
    push_u16(&mut glyph, 0x0023);
    push_u16(&mut glyph, 2);
    push_i16(&mut glyph, 0);
    push_i16(&mut glyph, 0);
    // component acute (gid 5) at (350, 0)
    push_u16(&mut glyph, 0x0003);
    push_u16(&mut glyph, 5);
    push_i16(&mut glyph, 350);
    push_i16(&mut glyph, 0);
    glyph
}

fn glyf_and_loca(spec: &FontSpec<'_>) -> (Vec<u8>, Vec<u8>) {
    let mut glyphs = vec![
        simple_glyph(500, 700), // 0 .notdef
        Vec::new(),             // 1 space (empty)
        simple_glyph(600, 700), // 2 A
        simple_glyph(700, 700), // 3 B
        simple_glyph(550, 500), // 4 a
        simple_glyph(300, 300), // 5 acute
        composite_glyph(),      // 6 Aacute (A + acute)
    ];
    for index in NUM_GLYPHS..glyph_count(spec) {
        glyphs.push(simple_glyph(advance_for(index) as i16, 700));
    }
    let mut glyf = Vec::new();
    let mut offsets = Vec::new();
    for glyph in &glyphs {
        offsets.push(glyf.len() as u32);
        glyf.extend_from_slice(glyph);
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    offsets.push(glyf.len() as u32);
    let mut loca = Vec::new();
    for offset in offsets {
        push_u32(&mut loca, offset);
    }
    (glyf, loca)
}

fn head_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = vec![0u8; 54];
    table[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    table[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    table[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    table[18..20].copy_from_slice(&spec.units_per_em.to_be_bytes());
    table[36..38].copy_from_slice(&0i16.to_be_bytes());
    table[38..40].copy_from_slice(&(-200i16).to_be_bytes());
    table[40..42].copy_from_slice(&700i16.to_be_bytes());
    table[42..44].copy_from_slice(&800i16.to_be_bytes());
    table[46..48].copy_from_slice(&8u16.to_be_bytes());
    table[50..52].copy_from_slice(&1i16.to_be_bytes()); // long loca
    table
}

fn hhea_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = vec![0u8; 36];
    table[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    table[4..6].copy_from_slice(&800i16.to_be_bytes());
    table[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    table[34..36].copy_from_slice(&spec.number_of_h_metrics.to_be_bytes());
    table
}

fn maxp_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = vec![0u8; 32];
    table[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    let count = glyph_count(spec) as u16;
    table[4..6].copy_from_slice(&count.to_be_bytes());
    table
}

fn hmtx_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = Vec::new();
    let count = usize::from(spec.number_of_h_metrics).min(glyph_count(spec));
    for index in 0..count {
        push_u16(&mut table, advance_for(index));
        push_i16(&mut table, 0);
    }
    for _ in count..glyph_count(spec) {
        push_i16(&mut table, 0); // left side bearing
    }
    table
}

fn vhea_table(vertical: &VerticalSpec<'_>) -> Vec<u8> {
    let mut table = vec![0u8; 36];
    table[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    table[4..6].copy_from_slice(&vertical.ascender.to_be_bytes());
    table[6..8].copy_from_slice(&vertical.descender.to_be_bytes());
    table[8..10].copy_from_slice(&vertical.line_gap.to_be_bytes());
    table[34..36].copy_from_slice(&vertical.number_of_v_metrics.to_be_bytes());
    table
}

fn vmtx_table(vertical: &VerticalSpec<'_>, glyph_count: usize) -> Vec<u8> {
    let mut table = Vec::new();
    let count = usize::from(vertical.number_of_v_metrics).min(glyph_count);
    for index in 0..count {
        let advance = vertical.advances.get(index).copied().unwrap_or(0);
        push_u16(&mut table, advance);
        push_i16(&mut table, 0);
    }
    for _ in count..glyph_count {
        push_i16(&mut table, 0);
    }
    table
}

fn vorg_table(vertical: &VerticalSpec<'_>) -> Vec<u8> {
    let mut origins = vertical.vorg_origins.to_vec();
    origins.sort_unstable_by_key(|(gid, _)| *gid);
    let mut table = Vec::new();
    push_u32(&mut table, 0x0001_0000);
    push_i16(&mut table, vertical.vorg_default_y.unwrap_or(0));
    push_u16(&mut table, origins.len() as u16);
    for (gid, y) in origins {
        push_u16(&mut table, gid);
        push_i16(&mut table, y);
    }
    table
}

fn build_format_4_subtable(spec: &FontSpec<'_>) -> Vec<u8> {
    let base_mappings: [(u16, u16); 7] = [
        (0x0020, 1), // space
        (0x0041, 2), // A
        (0x0042, 3), // B
        (0x0061, 4), // a
        (0x00A0, 1), // no-break space shares gid 1
        (0x00C1, 6), // Aacute composite
        (0x0301, 5), // combining acute
    ];
    let mut mapped: BTreeMap<u16, u16> = base_mappings.into_iter().collect();
    for &(codepoint, gid) in spec.extra_cmap {
        if let Ok(codepoint) = u16::try_from(codepoint) {
            if codepoint != 0xFFFF {
                mapped.insert(codepoint, gid);
            }
        }
    }
    let mut segments: Vec<(u16, u16)> = mapped.into_iter().collect();
    segments.push((0xFFFF, 0));
    let seg_count = segments.len();
    let seg_count_x2 = (seg_count * 2) as u16;
    let entry_selector = (usize::BITS - 1 - seg_count.leading_zeros()) as u16;
    let search_range = (2u32 << entry_selector) as u16;
    let range_shift = seg_count_x2 - search_range;
    let mut subtable = Vec::new();
    push_u16(&mut subtable, 4);
    push_u16(&mut subtable, 0); // length patched below
    push_u16(&mut subtable, 0);
    push_u16(&mut subtable, seg_count_x2);
    push_u16(&mut subtable, search_range);
    push_u16(&mut subtable, entry_selector);
    push_u16(&mut subtable, range_shift);
    for (codepoint, _) in &segments {
        push_u16(&mut subtable, *codepoint);
    }
    push_u16(&mut subtable, 0);
    for (codepoint, _) in &segments {
        push_u16(&mut subtable, *codepoint);
    }
    for (codepoint, gid) in &segments {
        push_u16(&mut subtable, gid.wrapping_sub(*codepoint));
    }
    for _ in &segments {
        push_u16(&mut subtable, 0);
    }
    let length = subtable.len() as u16;
    subtable[2..4].copy_from_slice(&length.to_be_bytes());
    subtable
}

fn push_u24(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes()[1..]);
}

#[derive(Default)]
struct SelectorVariations {
    defaults: Vec<(u32, u8)>,
    non_defaults: Vec<(u32, u16)>,
}

fn build_format_14_subtable(variations: &VariationSpec<'_>) -> Vec<u8> {
    let mut selectors: BTreeMap<u32, SelectorVariations> = BTreeMap::new();
    for &(selector, start, additional) in variations.default_ranges {
        selectors
            .entry(selector)
            .or_default()
            .defaults
            .push((start, additional));
    }
    for &(base, selector, gid) in variations.non_default {
        selectors
            .entry(selector)
            .or_default()
            .non_defaults
            .push((base, gid));
    }
    let header_size = 10 + 11 * selectors.len();
    let mut out = Vec::new();
    push_u16(&mut out, 14);
    push_u32(&mut out, 0);
    push_u32(&mut out, selectors.len() as u32);
    let mut body = Vec::new();
    for (selector, mut selector_variations) in selectors {
        let mut default_offset = 0u32;
        if !selector_variations.defaults.is_empty() {
            default_offset = (header_size + body.len()) as u32;
            push_u32(&mut body, selector_variations.defaults.len() as u32);
            for (start, additional) in selector_variations.defaults {
                push_u24(&mut body, start);
                body.push(additional);
            }
        }
        let mut non_default_offset = 0u32;
        if !selector_variations.non_defaults.is_empty() {
            non_default_offset = (header_size + body.len()) as u32;
            selector_variations
                .non_defaults
                .sort_unstable_by_key(|(base, _)| *base);
            push_u32(&mut body, selector_variations.non_defaults.len() as u32);
            for (base, gid) in selector_variations.non_defaults {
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

fn cmap_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut subtables: Vec<(u16, u16, Vec<u8>)> = vec![(3, 1, build_format_4_subtable(spec))];
    if let Some(variations) = &spec.variations {
        subtables.push((0, 5, build_format_14_subtable(variations)));
    }
    let mut table = Vec::new();
    push_u16(&mut table, 0);
    push_u16(&mut table, subtables.len() as u16);
    let mut offset = 4 + 8 * subtables.len();
    let mut offsets = Vec::new();
    for (_, _, subtable) in &subtables {
        offsets.push(offset);
        offset += subtable.len();
    }
    for ((platform, encoding, _), subtable_offset) in subtables.iter().zip(offsets) {
        push_u16(&mut table, *platform);
        push_u16(&mut table, *encoding);
        push_u32(&mut table, subtable_offset as u32);
    }
    for (_, _, subtable) in subtables {
        table.extend_from_slice(&subtable);
    }
    table
}

fn os2_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = vec![0u8; 96];
    table[0..2].copy_from_slice(&4u16.to_be_bytes()); // version 4
    table[4..6].copy_from_slice(&spec.weight_class.to_be_bytes());
    table[62..64].copy_from_slice(&spec.fs_selection.to_be_bytes());
    table[86..88].copy_from_slice(&500i16.to_be_bytes()); // sxHeight
    table[88..90].copy_from_slice(&spec.cap_height.to_be_bytes());
    table
}

fn name_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let full = format!("{} {}", spec.family, spec.subfamily);
    let postscript = format!(
        "{}-{}",
        spec.family.replace(' ', ""),
        spec.subfamily.replace(' ', "")
    );
    let typographic = format!("{} Typo", spec.family);
    let records = [
        (0u16, 4u16, 0u16, 1u16, "Wrong Family".to_string()),
        (3, 1, 0x0409, 1, spec.family.to_string()),
        (3, 1, 0x0409, 2, spec.subfamily.to_string()),
        (3, 1, 0x0409, 4, full),
        (3, 1, 0x0409, 6, postscript),
        (3, 1, 0x0409, 16, typographic),
    ];
    let mut storage = Vec::new();
    let mut record_bytes = Vec::new();
    for (platform, encoding, language, id, text) in &records {
        let encoded: Vec<u8> = text
            .encode_utf16()
            .flat_map(|unit| unit.to_be_bytes())
            .collect();
        push_u16(&mut record_bytes, *platform);
        push_u16(&mut record_bytes, *encoding);
        push_u16(&mut record_bytes, *language);
        push_u16(&mut record_bytes, *id);
        push_u16(&mut record_bytes, encoded.len() as u16);
        push_u16(&mut record_bytes, storage.len() as u16);
        storage.extend_from_slice(&encoded);
    }
    let mut table = Vec::new();
    push_u16(&mut table, 0);
    push_u16(&mut table, records.len() as u16);
    push_u16(&mut table, (6 + 12 * records.len()) as u16);
    table.extend_from_slice(&record_bytes);
    table.extend_from_slice(&storage);
    table
}

fn post_table() -> Vec<u8> {
    let mut table = vec![0u8; 32];
    table[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    table
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    for chunk in data.chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum = sum.wrapping_add(u32::from_be_bytes(word));
    }
    sum
}

fn assemble_sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let num_tables = tables.len();
    let entry_selector = u32::BITS - 1 - (num_tables as u32).leading_zeros();
    let search_range = (1u32 << entry_selector) * 16;
    let range_shift = num_tables as u32 * 16 - search_range;
    let mut out = Vec::new();
    push_u32(&mut out, 0x0001_0000);
    push_u16(&mut out, num_tables as u16);
    push_u16(&mut out, search_range as u16);
    push_u16(&mut out, entry_selector as u16);
    push_u16(&mut out, range_shift as u16);
    let mut offset = 12 + 16 * num_tables;
    let mut records = Vec::new();
    let mut body = Vec::new();
    let mut head_offset = None;
    for (tag, data) in &tables {
        records.push((*tag, checksum(data), offset as u32, data.len() as u32));
        if tag == b"head" {
            head_offset = Some(offset);
        }
        let padded = (data.len() + 3) & !3;
        body.extend_from_slice(data);
        body.resize(body.len() + (padded - data.len()), 0);
        offset += padded;
    }
    for (tag, sum, table_offset, length) in records {
        out.extend_from_slice(&tag);
        push_u32(&mut out, sum);
        push_u32(&mut out, table_offset);
        push_u32(&mut out, length);
    }
    out.extend_from_slice(&body);
    if let Some(head_offset) = head_offset {
        let total = checksum(&out);
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(total);
        out[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

pub fn build_font(spec: &FontSpec<'_>) -> Vec<u8> {
    let (glyf, loca) = glyf_and_loca(spec);
    let count = glyph_count(spec);
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap_table(spec)),
        (*b"glyf", glyf),
        (*b"head", head_table(spec)),
        (*b"hhea", hhea_table(spec)),
        (*b"hmtx", hmtx_table(spec)),
        (*b"loca", loca),
        (*b"maxp", maxp_table(spec)),
        (*b"name", name_table(spec)),
        (*b"OS/2", os2_table(spec)),
        (*b"post", post_table()),
    ];
    if let Some(gsub) = spec.gsub {
        tables.push((*b"GSUB", gsub.to_vec()));
    }
    if let Some(gpos) = spec.gpos {
        tables.push((*b"GPOS", gpos.to_vec()));
    }
    if let Some(kern) = spec.kern {
        tables.push((*b"kern", kern.to_vec()));
    }
    if let Some(vertical) = &spec.vertical {
        tables.push((*b"vhea", vhea_table(vertical)));
        tables.push((*b"vmtx", vmtx_table(vertical, count)));
        if vertical.vorg_default_y.is_some() || !vertical.vorg_origins.is_empty() {
            tables.push((*b"VORG", vorg_table(vertical)));
        }
    }
    assemble_sfnt(tables)
}

pub fn write_font(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, bytes).expect("write fixture");
}

/// Feature record for [`build_gsub`].
pub struct GsubFeatureDef<'a> {
    pub tag: &'a str,
    pub lookups: &'a [u16],
}

/// Named LangSys record for [`GsubScriptDef`].
pub struct GsubLangSysDef<'a> {
    pub tag: &'a str,
    pub features: &'a [u16],
}

/// Script record for [`build_gsub`]: a default LangSys plus optional named
/// LangSys records (e.g. `ZHT ` for Traditional Chinese `locl`).
pub struct GsubScriptDef<'a> {
    pub tag: &'a str,
    pub default_features: &'a [u16],
    pub lang_systems: &'a [GsubLangSysDef<'a>],
}

fn gsub_coverage(glyphs: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, glyphs.len() as u16);
    for &glyph in glyphs {
        push_u16(&mut out, glyph);
    }
    out
}

/// A SingleSubst format 1 subtable (`glyph + delta`).
pub fn gsub_single_delta(glyphs: &[u16], delta: i16) -> Vec<u8> {
    let coverage = gsub_coverage(glyphs);
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, 6);
    push_i16(&mut out, delta);
    out.extend_from_slice(&coverage);
    out
}

/// A SingleSubst format 2 subtable (`glyphs[i] -> substitutes[i]`).
pub fn gsub_single_array(glyphs: &[u16], substitutes: &[u16]) -> Vec<u8> {
    assert_eq!(glyphs.len(), substitutes.len());
    let coverage = gsub_coverage(glyphs);
    let header = 6 + 2 * substitutes.len();
    let mut out = Vec::new();
    push_u16(&mut out, 2);
    push_u16(&mut out, header as u16);
    push_u16(&mut out, substitutes.len() as u16);
    for &substitute in substitutes {
        push_u16(&mut out, substitute);
    }
    out.extend_from_slice(&coverage);
    out
}

/// Wraps a subtable in a GSUB Extension (lookup type 7, format 1) subtable.
pub fn gsub_extension_wrapped(subtable: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, 1);
    push_u32(&mut out, 8);
    out.extend_from_slice(&subtable);
    out
}

/// A GSUB Lookup table with the given type and subtables.
pub fn gsub_lookup_table(lookup_type: u16, subtables: &[Vec<u8>]) -> Vec<u8> {
    let header = 6 + 2 * subtables.len();
    let mut out = Vec::new();
    push_u16(&mut out, lookup_type);
    push_u16(&mut out, 0);
    push_u16(&mut out, subtables.len() as u16);
    let mut offset = header;
    for subtable in subtables {
        push_u16(&mut out, offset as u16);
        offset += subtable.len();
    }
    for subtable in subtables {
        out.extend_from_slice(subtable);
    }
    out
}

fn gsub_lang_sys(features: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 0); // lookupOrder
    push_u16(&mut out, 0xFFFF); // requiredFeatureIndex
    push_u16(&mut out, features.len() as u16);
    for &index in features {
        push_u16(&mut out, index);
    }
    out
}

fn gsub_script_list(scripts: &[GsubScriptDef<'_>]) -> Vec<u8> {
    let tables: Vec<Vec<u8>> = scripts
        .iter()
        .map(|script| {
            let default_lang_sys = gsub_lang_sys(script.default_features);
            let named: Vec<Vec<u8>> = script
                .lang_systems
                .iter()
                .map(|lang_sys| {
                    assert_eq!(lang_sys.tag.len(), 4, "LangSys tags are four bytes");
                    gsub_lang_sys(lang_sys.features)
                })
                .collect();
            let header_size = 4 + 6 * script.lang_systems.len();
            let mut offset = header_size + default_lang_sys.len();
            let mut table = Vec::new();
            push_u16(&mut table, header_size as u16);
            push_u16(&mut table, script.lang_systems.len() as u16);
            for (lang_sys, bytes) in script.lang_systems.iter().zip(&named) {
                table.extend_from_slice(lang_sys.tag.as_bytes());
                push_u16(&mut table, offset as u16);
                offset += bytes.len();
            }
            table.extend_from_slice(&default_lang_sys);
            for bytes in &named {
                table.extend_from_slice(bytes);
            }
            table
        })
        .collect();
    let mut out = Vec::new();
    push_u16(&mut out, scripts.len() as u16);
    let header = 2 + 6 * scripts.len();
    let mut offset = header;
    for (script, table) in scripts.iter().zip(&tables) {
        assert_eq!(script.tag.len(), 4, "Script tags are four bytes");
        out.extend_from_slice(script.tag.as_bytes());
        push_u16(&mut out, offset as u16);
        offset += table.len();
    }
    for table in &tables {
        out.extend_from_slice(table);
    }
    out
}

fn gsub_feature_list(features: &[GsubFeatureDef<'_>]) -> Vec<u8> {
    let tables: Vec<Vec<u8>> = features
        .iter()
        .map(|feature| {
            assert_eq!(feature.tag.len(), 4, "Feature tags are four bytes");
            let mut table = Vec::new();
            push_u16(&mut table, 0);
            push_u16(&mut table, feature.lookups.len() as u16);
            for &index in feature.lookups {
                push_u16(&mut table, index);
            }
            table
        })
        .collect();
    let mut out = Vec::new();
    push_u16(&mut out, features.len() as u16);
    let header = 2 + 6 * features.len();
    let mut offset = header;
    for (feature, table) in features.iter().zip(&tables) {
        out.extend_from_slice(feature.tag.as_bytes());
        push_u16(&mut out, offset as u16);
        offset += table.len();
    }
    for table in &tables {
        out.extend_from_slice(table);
    }
    out
}

fn gsub_lookup_list(lookups: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, lookups.len() as u16);
    let header = 2 + 2 * lookups.len();
    let mut offset = header;
    for lookup in lookups {
        push_u16(&mut out, offset as u16);
        offset += lookup.len();
    }
    for lookup in lookups {
        out.extend_from_slice(lookup);
    }
    out
}

/// Builds a synthetic raw `GSUB` table with the given features, scripts
/// (default and named LangSys records) and lookups.
pub fn build_gsub(
    features: &[GsubFeatureDef<'_>],
    scripts: &[GsubScriptDef<'_>],
    lookups: &[Vec<u8>],
) -> Vec<u8> {
    let script_list = gsub_script_list(scripts);
    let feature_list = gsub_feature_list(features);
    let lookup_list = gsub_lookup_list(lookups);
    let mut out = Vec::new();
    push_u32(&mut out, 0x0001_0000);
    let script_offset = 10u16;
    let feature_offset = script_offset + script_list.len() as u16;
    let lookup_offset = feature_offset + feature_list.len() as u16;
    push_u16(&mut out, script_offset);
    push_u16(&mut out, feature_offset);
    push_u16(&mut out, lookup_offset);
    out.extend_from_slice(&script_list);
    out.extend_from_slice(&feature_list);
    out.extend_from_slice(&lookup_list);
    out
}
