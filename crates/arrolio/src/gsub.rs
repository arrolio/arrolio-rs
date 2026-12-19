//! OpenType `GSUB` parsing for vertical glyph substitution (`vert` /
//! `vrt2`).
//!
//! The parser reads a `GSUB` table from raw font bytes and resolves the
//! vertical feature following the OpenType layout rules:
//!
//! - `vrt2` is preferred over `vert` when both features exist; the
//!   `vert` feature is the fallback.
//! - A script's default LangSys (then its named LangSys records) is
//!   searched in ScriptList order, with the `DFLT` script as the final
//!   fallback; if no LangSys exposes the feature the FeatureList is
//!   searched by tag.
//! - Lookups are applied in the feature's lookup-index order, so chained
//!   lookups compose. Lookup type 1 (SingleSubst, both delta format 1
//!   and array format 2) and lookup type 7 (Extension wrapping another
//!   lookup type) are supported; other lookup types are ignored.

use std::collections::{BTreeMap, BTreeSet};

use ttf_parser::{RawFace, Tag};

/// Vertical glyph substitutions (`vrt2`, falling back to `vert`) parsed
/// from a font's `GSUB` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerticalSubstitutions {
    substitutions: BTreeMap<u16, u16>,
    feature: Option<&'static str>,
}

impl VerticalSubstitutions {
    /// Parses the `GSUB` table of a complete font program. Returns an
    /// empty map when the font has no `GSUB` table or the table is
    /// malformed.
    pub fn from_font(data: &[u8]) -> Self {
        let Some(face) = RawFace::parse(data, 0).ok() else {
            return Self::default();
        };
        let Some(table) = face.table(Tag::from_bytes(b"GSUB")) else {
            return Self::default();
        };
        Self::from_gsub_table(table)
    }

    /// Parses a raw `GSUB` table.
    pub fn from_gsub_table(table: &[u8]) -> Self {
        let Some(gsub) = Gsub::parse(table) else {
            return Self::default();
        };
        for (feature_tag, feature_name) in [(b"vrt2", "vrt2"), (b"vert", "vert")] {
            let Some(lookup_indices) = gsub.feature_lookup_indices(feature_tag) else {
                continue;
            };
            let substitutions = gsub.apply_lookups(&lookup_indices);
            if !substitutions.is_empty() {
                return Self {
                    substitutions,
                    feature: Some(feature_name),
                };
            }
        }
        Self::default()
    }

    /// Substitutes `glyph_id` with its vertical form, or returns
    /// `glyph_id` unchanged when no vertical substitution exists.
    pub fn substitute(&self, glyph_id: u16) -> u16 {
        self.substitutions
            .get(&glyph_id)
            .copied()
            .unwrap_or(glyph_id)
    }

    /// The full glyph-id substitution map.
    pub fn substitutions(&self) -> &BTreeMap<u16, u16> {
        &self.substitutions
    }

    /// The feature that supplied the substitution map (`"vrt2"` or
    /// `"vert"`), or `None` when the map is empty.
    pub fn feature(&self) -> Option<&'static str> {
        self.feature
    }

    /// True when the font declares no vertical substitutions.
    pub fn is_empty(&self) -> bool {
        self.substitutions.is_empty()
    }
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_i16(data: &[u8], offset: usize) -> Option<i16> {
    read_u16(data, offset).map(|value| value as i16)
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_tag(data: &[u8], offset: usize) -> Option<[u8; 4]> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some([bytes[0], bytes[1], bytes[2], bytes[3]])
}

struct Gsub<'a> {
    data: &'a [u8],
    script_list: usize,
    feature_list: usize,
    lookup_list: usize,
}

impl<'a> Gsub<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        let major = read_u16(data, 0)?;
        if major != 1 {
            return None;
        }
        Some(Self {
            data,
            script_list: usize::from(read_u16(data, 4)?),
            feature_list: usize::from(read_u16(data, 6)?),
            lookup_list: usize::from(read_u16(data, 8)?),
        })
    }

    /// Resolves the lookup indices of `feature_tag`, preferring non-DFLT
    /// scripts (first matching script/LangSys) with `DFLT` as fallback
    /// and a global FeatureList tag search as the last resort.
    fn feature_lookup_indices(&self, feature_tag: &[u8; 4]) -> Option<Vec<u16>> {
        let feature_records = self.feature_records();
        let tag_matches = |index: u16| -> bool {
            feature_records
                .get(usize::from(index))
                .is_some_and(|(tag, _)| tag == feature_tag)
        };
        let mut scripts = self.script_records();
        scripts.sort_by_key(|(tag, _)| tag == b"DFLT");
        for (_, script_offset) in scripts {
            for lang_sys in self.lang_sys_tables(script_offset) {
                let indices = self.lang_sys_feature_indices(lang_sys);
                if let Some(&index) = indices.iter().find(|index| tag_matches(**index)) {
                    if let Some((_, feature_offset)) = feature_records.get(usize::from(index)) {
                        return Some(self.feature_lookup_list(*feature_offset));
                    }
                }
            }
        }
        let (_, feature_offset) = feature_records.iter().find(|(tag, _)| tag == feature_tag)?;
        Some(self.feature_lookup_list(*feature_offset))
    }

    fn script_records(&self) -> Vec<([u8; 4], usize)> {
        let mut records = Vec::new();
        let Some(count) = read_u16(self.data, self.script_list) else {
            return records;
        };
        for index in 0..usize::from(count) {
            let record = self.script_list + 2 + index * 6;
            let Some(tag) = read_tag(self.data, record) else {
                break;
            };
            let Some(offset) = read_u16(self.data, record + 4) else {
                break;
            };
            records.push((tag, self.script_list + usize::from(offset)));
        }
        records
    }

    /// Absolute positions of every LangSys table of the script at
    /// `script_offset`: the default LangSys first, then named LangSys
    /// records in file order.
    fn lang_sys_tables(&self, script_offset: usize) -> Vec<usize> {
        let mut tables = Vec::new();
        if let Some(offset) = read_u16(self.data, script_offset) {
            if offset != 0 {
                tables.push(script_offset + usize::from(offset));
            }
        }
        let Some(count) = read_u16(self.data, script_offset + 2) else {
            return tables;
        };
        for index in 0..usize::from(count) {
            let record = script_offset + 4 + index * 6;
            let Some(offset) = read_u16(self.data, record + 4) else {
                break;
            };
            tables.push(script_offset + usize::from(offset));
        }
        tables
    }

    fn lang_sys_feature_indices(&self, lang_sys: usize) -> Vec<u16> {
        let mut indices = Vec::new();
        let Some(required) = read_u16(self.data, lang_sys + 2) else {
            return indices;
        };
        if required != 0xFFFF {
            indices.push(required);
        }
        let Some(count) = read_u16(self.data, lang_sys + 4) else {
            return indices;
        };
        for index in 0..usize::from(count) {
            if let Some(value) = read_u16(self.data, lang_sys + 6 + index * 2) {
                indices.push(value);
            }
        }
        indices
    }

    /// `(tag, absolute Feature table offset)` for every FeatureRecord.
    fn feature_records(&self) -> Vec<([u8; 4], usize)> {
        let mut records = Vec::new();
        let Some(count) = read_u16(self.data, self.feature_list) else {
            return records;
        };
        for index in 0..usize::from(count) {
            let record = self.feature_list + 2 + index * 6;
            let Some(tag) = read_tag(self.data, record) else {
                break;
            };
            let Some(offset) = read_u16(self.data, record + 4) else {
                break;
            };
            records.push((tag, self.feature_list + usize::from(offset)));
        }
        records
    }

    fn feature_lookup_list(&self, feature_offset: usize) -> Vec<u16> {
        let mut indices = Vec::new();
        let Some(count) = read_u16(self.data, feature_offset + 2) else {
            return indices;
        };
        for index in 0..usize::from(count) {
            if let Some(value) = read_u16(self.data, feature_offset + 4 + index * 2) {
                indices.push(value);
            }
        }
        indices
    }

    /// Applies the lookups at `lookup_indices` in order to every glyph
    /// that any of them can substitute, composing chained substitutions.
    fn apply_lookups(&self, lookup_indices: &[u16]) -> BTreeMap<u16, u16> {
        let mut lookups: Vec<BTreeMap<u16, u16>> = Vec::new();
        for index in lookup_indices {
            let Some(lookup_offset) = self.lookup_offset(*index) else {
                continue;
            };
            let map = self.lookup_map(lookup_offset);
            if !map.is_empty() {
                lookups.push(map);
            }
        }
        let mut domains: BTreeSet<u16> = BTreeSet::new();
        for lookup in &lookups {
            domains.extend(lookup.keys().copied());
        }
        let mut composed = BTreeMap::new();
        for glyph in domains {
            let mut current = glyph;
            for lookup in &lookups {
                if let Some(&next) = lookup.get(&current) {
                    current = next;
                }
            }
            if current != glyph {
                composed.insert(glyph, current);
            }
        }
        composed
    }

    fn lookup_offset(&self, index: u16) -> Option<usize> {
        let count = read_u16(self.data, self.lookup_list)?;
        if index >= count {
            return None;
        }
        let offset = read_u16(self.data, self.lookup_list + 2 + usize::from(index) * 2)?;
        Some(self.lookup_list + usize::from(offset))
    }

    fn lookup_map(&self, lookup_offset: usize) -> BTreeMap<u16, u16> {
        let mut map = BTreeMap::new();
        let Some(lookup_type) = read_u16(self.data, lookup_offset) else {
            return map;
        };
        let Some(subtable_count) = read_u16(self.data, lookup_offset + 4) else {
            return map;
        };
        for index in 0..usize::from(subtable_count) {
            let Some(offset) = read_u16(self.data, lookup_offset + 6 + index * 2) else {
                break;
            };
            let subtable = lookup_offset + usize::from(offset);
            let mappings = self.subtable_map(lookup_type, subtable, 0);
            for (glyph, substitute) in mappings {
                map.entry(glyph).or_insert(substitute);
            }
        }
        map
    }

    /// Parses one lookup subtable. `depth` guards against extension
    /// lookups that nest indefinitely.
    fn subtable_map(&self, lookup_type: u16, offset: usize, depth: usize) -> BTreeMap<u16, u16> {
        if depth > 8 {
            return BTreeMap::new();
        }
        match lookup_type {
            1 => self.single_subst_map(offset),
            7 => {
                let Some(format) = read_u16(self.data, offset) else {
                    return BTreeMap::new();
                };
                if format != 1 {
                    return BTreeMap::new();
                }
                let Some(extension_type) = read_u16(self.data, offset + 2) else {
                    return BTreeMap::new();
                };
                let Some(extension_offset) = read_u32(self.data, offset + 4) else {
                    return BTreeMap::new();
                };
                let extended = offset.saturating_add(extension_offset as usize);
                self.subtable_map(extension_type, extended, depth + 1)
            }
            _ => BTreeMap::new(),
        }
    }

    fn single_subst_map(&self, offset: usize) -> BTreeMap<u16, u16> {
        let mut map = BTreeMap::new();
        let Some(format) = read_u16(self.data, offset) else {
            return map;
        };
        let Some(coverage_offset) = read_u16(self.data, offset + 2) else {
            return map;
        };
        let coverage = self.coverage_glyphs(offset + usize::from(coverage_offset));
        match format {
            1 => {
                let Some(delta) = read_i16(self.data, offset + 4) else {
                    return map;
                };
                for glyph in coverage {
                    map.insert(glyph, glyph.wrapping_add(delta as u16));
                }
            }
            2 => {
                let Some(count) = read_u16(self.data, offset + 4) else {
                    return map;
                };
                for (index, glyph) in coverage.into_iter().enumerate() {
                    if index >= usize::from(count) {
                        break;
                    }
                    let Some(substitute) = read_u16(self.data, offset + 6 + index * 2) else {
                        break;
                    };
                    map.insert(glyph, substitute);
                }
            }
            _ => {}
        }
        map
    }

    fn coverage_glyphs(&self, offset: usize) -> Vec<u16> {
        let mut glyphs = Vec::new();
        let Some(format) = read_u16(self.data, offset) else {
            return glyphs;
        };
        match format {
            1 => {
                let Some(count) = read_u16(self.data, offset + 2) else {
                    return glyphs;
                };
                for index in 0..usize::from(count) {
                    if let Some(glyph) = read_u16(self.data, offset + 4 + index * 2) {
                        glyphs.push(glyph);
                    }
                }
            }
            2 => {
                let Some(count) = read_u16(self.data, offset + 2) else {
                    return glyphs;
                };
                for index in 0..usize::from(count) {
                    let record = offset + 4 + index * 6;
                    let Some(start) = read_u16(self.data, record) else {
                        break;
                    };
                    let Some(end) = read_u16(self.data, record + 2) else {
                        break;
                    };
                    if start <= end {
                        glyphs.extend(start..=end);
                    }
                }
            }
            _ => {}
        }
        glyphs
    }
}
