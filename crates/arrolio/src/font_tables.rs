//! Low-level TrueType table helpers shared by the font metrics, scanner,
//! and embedding modules. Mirrors the Fontisan table reads the Ruby
//! implementation performs.

use std::collections::BTreeMap;

use ttf_parser::cmap;
use ttf_parser::{GlyphId, PlatformId, RawFace, Tag};

pub(crate) fn raw_face(data: &[u8]) -> Option<RawFace<'_>> {
    RawFace::parse(data, 0).ok()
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
    let mut mappings = BTreeMap::new();
    let Some(face) = raw_face(data) else {
        return mappings;
    };
    let Some(cmap_data) = table(&face, b"cmap") else {
        return mappings;
    };
    let Some(cmap_table) = cmap::Table::parse(cmap_data) else {
        return mappings;
    };
    let subtables: Vec<cmap::Subtable> = cmap_table.subtables.into_iter().collect();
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
    if !matches!(
        chosen.format,
        cmap::Format::SegmentMappingToDeltaValues(_) | cmap::Format::SegmentedCoverage(_)
    ) {
        return mappings;
    }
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
