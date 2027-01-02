//! Low-level TrueType table helpers shared by the font metrics, scanner,
//! and embedding modules. Mirrors the Fontisan table reads the Ruby
//! implementation performs.

use std::collections::{BTreeMap, BTreeSet};

use ttf_parser::cmap;
use ttf_parser::{hmtx, maxp, vhea, GlyphId, PlatformId, RawFace, Tag};

pub(crate) fn raw_face_at(data: &[u8], face_index: u32) -> Option<RawFace<'_>> {
    RawFace::parse(data, face_index).ok()
}

/// Number of faces in a font file: the collection count for a TrueType
/// Collection (`.ttc`), `1` for a single-face font.
pub(crate) fn fonts_in_collection(data: &[u8]) -> u32 {
    ttf_parser::fonts_in_collection(data).unwrap_or(1)
}

fn collection_name(face: &ttf_parser::Face<'_>, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .find(|name| name.name_id == id && name.platform_id == PlatformId::Windows)
        .map(|name| {
            let units: Vec<u16> = name
                .name
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            let mut text = String::from_utf16_lossy(&units);
            if name.name.len() % 2 == 1 {
                text.push('\u{FFFD}');
            }
            text.trim_matches(|character: char| {
                character == '\0' || character.is_ascii_whitespace()
            })
            .to_string()
        })
}

fn normalize_font_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

/// Selects the face in a TrueType Collection matching `font_name`
/// (family, full, PostScript or typographic name), falling back to face
/// `0` for single-face files or when nothing matches.
pub(crate) fn face_index_for_name(data: &[u8], font_name: &str) -> u32 {
    let count = fonts_in_collection(data);
    if count <= 1 {
        return 0;
    }
    let wanted = normalize_font_name(font_name);
    if wanted.is_empty() {
        return 0;
    }
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(data, index) else {
            continue;
        };
        let mut candidates: Vec<String> = Vec::new();
        for id in [1u16, 2, 4, 6, 16, 17] {
            if let Some(name) = collection_name(&face, id) {
                candidates.push(name);
            }
        }
        if let (Some(family), Some(subfamily)) =
            (collection_name(&face, 1), collection_name(&face, 2))
        {
            candidates.push(format!("{family} {subfamily}"));
        }
        if candidates
            .iter()
            .any(|candidate| normalize_font_name(candidate) == wanted)
        {
            return index;
        }
    }
    0
}

pub(crate) fn table<'a>(face: &RawFace<'a>, tag: &[u8; 4]) -> Option<&'a [u8]> {
    face.table(Tag::from_bytes(tag))
}

/// Unicode code point → glyph id map using the same subtable priority as
/// Fontisan's `Cmap#unicode_mappings`: Microsoft UCS-4 (platform 3,
/// encoding 10), then Microsoft BMP (3, 1), then any Unicode-platform
/// subtable; only format 4 and format 12 subtables are read, and glyph 0
/// mappings are omitted.
pub(crate) fn unicode_mappings(data: &[u8]) -> BTreeMap<u32, u16> {
    unicode_mappings_at(data, 0)
}

pub(crate) fn unicode_mappings_at(data: &[u8], face_index: u32) -> BTreeMap<u32, u16> {
    let mut mappings = BTreeMap::new();
    let Some(face) = raw_face_at(data, face_index) else {
        return mappings;
    };
    let Some(cmap_data) = table(&face, b"cmap") else {
        return mappings;
    };
    let Some(cmap_table) = cmap::Table::parse(cmap_data) else {
        return mappings;
    };
    let subtables: Vec<cmap::Subtable> = cmap_table
        .subtables
        .into_iter()
        .filter(|subtable| {
            matches!(
                subtable.format,
                cmap::Format::SegmentMappingToDeltaValues(_) | cmap::Format::SegmentedCoverage(_)
            )
        })
        .collect();
    let chosen = subtables
        .iter()
        .find(|subtable| subtable.platform_id == PlatformId::Windows && subtable.encoding_id == 10)
        .or_else(|| {
            subtables.iter().find(|subtable| {
                subtable.platform_id == PlatformId::Windows && subtable.encoding_id == 1
            })
        })
        .or_else(|| {
            subtables
                .iter()
                .find(|subtable| subtable.platform_id == PlatformId::Unicode)
        });
    let Some(chosen) = chosen.copied() else {
        return mappings;
    };
    chosen.codepoints(|codepoint| {
        if let Some(gid) = chosen.glyph_index(codepoint) {
            if gid.0 != 0 {
                mappings.insert(codepoint, gid.0);
            }
        }
    });
    mappings
}

/// Advance widths for every glyph id, from `hhea` (`numberOfHMetrics`),
/// `maxp` (`numGlyphs`) and `hmtx`. Returns `None` when one of the tables
/// is missing or malformed.
pub(crate) fn glyph_advances(face: &RawFace<'_>) -> Option<Vec<u16>> {
    let hhea = ttf_parser::hhea::Table::parse(table(face, b"hhea")?)?;
    let maxp = ttf_parser::maxp::Table::parse(table(face, b"maxp")?)?;
    let hmtx = ttf_parser::hmtx::Table::parse(
        hhea.number_of_metrics,
        maxp.number_of_glyphs,
        table(face, b"hmtx")?,
    )?;
    let count = usize::from(maxp.number_of_glyphs.get());
    Some(
        (0..count)
            .map(|gid| hmtx.advance(GlyphId(gid as u16)).unwrap_or(0))
            .collect(),
    )
}

/// Vertical advance heights for every glyph id, from `vhea`
/// (`numberOfVMetrics`), `maxp` (`numGlyphs`) and `vmtx`. Returns `None`
/// when one of the tables is missing or malformed.
pub(crate) fn vertical_glyph_advances(face: &RawFace<'_>) -> Option<Vec<u16>> {
    let vhea = vhea::Table::parse(table(face, b"vhea")?)?;
    let maxp = maxp::Table::parse(table(face, b"maxp")?)?;
    let vmtx = hmtx::Table::parse(
        vhea.number_of_metrics,
        maxp.number_of_glyphs,
        table(face, b"vmtx")?,
    )?;
    let count = usize::from(maxp.number_of_glyphs.get());
    Some(
        (0..count)
            .map(|gid| vmtx.advance(GlyphId(gid as u16)).unwrap_or(0))
            .collect(),
    )
}

/// Unicode Variation Sequence mappings parsed from `cmap` format 14.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VariationMappings {
    /// Default UVS sequences `(base code point, variation selector)` that
    /// resolve to the base code point's default glyph.
    pub(crate) default_sequences: BTreeSet<(u32, u32)>,
    /// Non-default UVS mappings `(base, selector) -> glyph id`.
    pub(crate) non_default: BTreeMap<(u32, u32), u16>,
}

impl VariationMappings {
    /// Resolves `(base, selector)` to a glyph id, using `unicode` for
    /// default UVS sequences. Returns `None` when the sequence is not
    /// declared or resolves to glyph 0.
    pub(crate) fn gid(
        &self,
        base: u32,
        selector: u32,
        unicode: &BTreeMap<u32, u16>,
    ) -> Option<u16> {
        if let Some(&gid) = self.non_default.get(&(base, selector)) {
            return (gid != 0).then_some(gid);
        }
        if self.default_sequences.contains(&(base, selector)) {
            return unicode.get(&base).copied().filter(|gid| *gid != 0);
        }
        None
    }
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u24(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(3)?)?;
    Some((u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Parses every `cmap` format 14 (Unicode Variation Sequences) subtable
/// in the font. The format is documented in the OpenType spec: a header
/// of `varSelector` records points at `defaultUVS` ranges and
/// `nonDefaultUVS` mappings, with all offsets relative to the subtable.
pub(crate) fn variation_mappings_at(data: &[u8], face_index: u32) -> VariationMappings {
    let mut mappings = VariationMappings::default();
    let Some(face) = raw_face_at(data, face_index) else {
        return mappings;
    };
    let Some(cmap_data) = table(&face, b"cmap") else {
        return mappings;
    };
    let Some(record_count) = read_u16(cmap_data, 2) else {
        return mappings;
    };
    let mut offsets = BTreeSet::new();
    for index in 0..usize::from(record_count) {
        let record_offset = 4 + index * 8;
        let Some(subtable_offset) = read_u32(cmap_data, record_offset + 4) else {
            break;
        };
        let offset = subtable_offset as usize;
        if read_u16(cmap_data, offset) == Some(14) {
            offsets.insert(offset);
        }
    }
    for offset in offsets {
        let Some(subtable) = cmap_data.get(offset..) else {
            continue;
        };
        parse_format_14(subtable, &mut mappings);
    }
    mappings
}

fn parse_format_14(data: &[u8], mappings: &mut VariationMappings) {
    let Some(length) = read_u32(data, 2) else {
        return;
    };
    let length = (length as usize).min(data.len());
    let data = data.get(..length).unwrap_or(data);
    let Some(record_count) = read_u32(data, 6) else {
        return;
    };
    let max_records = data.len().saturating_sub(10) / 11;
    let record_count = (record_count as usize).min(max_records);
    for record in 0..record_count {
        let record_offset = 10 + record * 11;
        let Some(selector) = read_u24(data, record_offset) else {
            return;
        };
        let Some(default_offset) = read_u32(data, record_offset + 3) else {
            return;
        };
        let Some(non_default_offset) = read_u32(data, record_offset + 7) else {
            return;
        };
        if default_offset != 0 {
            parse_default_uvs(data, default_offset as usize, selector, mappings);
        }
        if non_default_offset != 0 {
            parse_non_default_uvs(data, non_default_offset as usize, selector, mappings);
        }
    }
}

fn parse_default_uvs(data: &[u8], offset: usize, selector: u32, mappings: &mut VariationMappings) {
    let Some(table) = data.get(offset..) else {
        return;
    };
    let Some(count) = read_u32(table, 0) else {
        return;
    };
    let count = (count as usize).min(table.len().saturating_sub(4) / 4);
    for index in 0..count {
        let entry = 4 + index * 4;
        let Some(start) = read_u24(table, entry) else {
            return;
        };
        let Some(additional) = table.get(entry + 3).copied() else {
            return;
        };
        let end = start.saturating_add(u32::from(additional));
        for base in start..=end {
            mappings.default_sequences.insert((base, selector));
        }
    }
}

fn parse_non_default_uvs(
    data: &[u8],
    offset: usize,
    selector: u32,
    mappings: &mut VariationMappings,
) {
    let Some(table) = data.get(offset..) else {
        return;
    };
    let Some(count) = read_u32(table, 0) else {
        return;
    };
    let count = (count as usize).min(table.len().saturating_sub(4) / 5);
    for index in 0..count {
        let entry = 4 + index * 5;
        let Some(base) = read_u24(table, entry) else {
            return;
        };
        let Some(gid) = read_u16(table, entry + 3) else {
            return;
        };
        mappings.non_default.insert((base, selector), gid);
    }
}
