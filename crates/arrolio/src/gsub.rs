//! OpenType `GSUB` parsing for glyph substitution features: vertical forms
//! (`vert` / `vrt2`) and language-localized forms (`locl`).
//!
//! The parser reads a `GSUB` table from raw font bytes and resolves a
//! feature following the OpenType layout rules:
//!
//! - Vertical substitution prefers `vrt2` over `vert` when both features
//!   exist; the `vert` feature is the fallback.
//! - A script's default LangSys (then its named LangSys records) is
//!   searched in ScriptList order, with the `DFLT` script as the final
//!   fallback; if no LangSys exposes the feature the FeatureList is
//!   searched by tag.
//! - Localized substitution (`locl`) selects the script's named LangSys
//!   matching the requested OpenType language-system tag (for example
//!   `ZHT ` for Traditional Chinese), falling back to the script's
//!   default LangSys and then the `DFLT` script.
//! - Lookups are applied in the feature's lookup-index order, so chained
//!   lookups compose. Lookup type 1 (SingleSubst, both delta format 1
//!   and array format 2) and lookup type 7 (Extension wrapping another
//!   lookup type) are supported; other lookup types are ignored.

use std::collections::{BTreeMap, BTreeSet};

use ttf_parser::{RawFace, Tag};

/// Maps a BCP 47 language tag to the OpenType language-system tag used by
/// `GSUB` `locl` LangSys records.
///
/// Supported mappings:
///
/// - `zh-Hant`, `zh-Hant-TW`, `zh-TW` → `ZHT ` (Chinese Traditional)
/// - `zh-Hant-HK`, `zh-Hant-MO`, `zh-HK`, `zh-MO` → `ZHH ` (Chinese,
///   Hong Kong SAR)
/// - `zh-Hans`, `zh-CN`, `zh-SG`, `zh-MY` → `ZHS ` (Chinese Simplified)
/// - `ja`, `ja-JP`, … → `JAN ` (Japanese)
/// - `ko`, `ko-KR`, … → `KOR ` (Korean)
///
/// Returns `None` for languages without a mapped language-system tag.
pub fn language_system_tag(language: &str) -> Option<&'static str> {
    let normalized = language.trim().replace('_', "-").to_ascii_lowercase();
    let mut subtags = normalized.split('-').filter(|part| !part.is_empty());
    let primary = subtags.next()?;
    let subtags: Vec<&str> = subtags.collect();
    let has = |value: &str| subtags.contains(&value);
    match primary {
        "zh" => {
            if has("hant") {
                if has("hk") || has("mo") {
                    Some("ZHH ")
                } else {
                    Some("ZHT ")
                }
            } else if has("hans") {
                Some("ZHS ")
            } else if has("tw") {
                Some("ZHT ")
            } else if has("hk") || has("mo") {
                Some("ZHH ")
            } else if has("cn") || has("sg") || has("my") {
                Some("ZHS ")
            } else {
                None
            }
        }
        "ja" => Some("JAN "),
        "ko" => Some("KOR "),
        _ => None,
    }
}

fn parse_language_tag(tag: &str) -> Option<[u8; 4]> {
    let bytes = tag.as_bytes();
    if bytes.is_empty() || bytes.len() > 4 {
        return None;
    }
    let mut padded = [b' '; 4];
    padded[..bytes.len()].copy_from_slice(bytes);
    Some(padded)
}

fn language_tag_string(tag: [u8; 4]) -> String {
    String::from_utf8_lossy(&tag).into_owned()
}

/// Language-localized glyph substitutions (`locl`) selected for one
/// OpenType language system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalizedSubstitutions {
    substitutions: BTreeMap<u16, u16>,
    language_tag: Option<String>,
}

impl LocalizedSubstitutions {
    /// Parses the `GSUB` table of a complete font program for the BCP 47
    /// `language` (see [`language_system_tag`]). Returns an empty map when
    /// the language has no language-system tag, the font has no `GSUB`
    /// table, or the table declares no `locl` feature for the language.
    pub fn from_font(data: &[u8], language: &str) -> Self {
        let Some(tag) = language_system_tag(language) else {
            return Self::default();
        };
        let Some(face) = RawFace::parse(data, 0).ok() else {
            return Self::default();
        };
        let Some(table) = face.table(Tag::from_bytes(b"GSUB")) else {
            return Self::default();
        };
        Self::from_gsub_table(table, Some(tag))
    }

    /// Like [`LocalizedSubstitutions::from_font`], reading the `GSUB`
    /// table from an already parsed `ttf-parser` face.
    pub fn from_ttf_face(face: &ttf_parser::Face<'_>, language: &str) -> Self {
        let Some(tag) = language_system_tag(language) else {
            return Self::default();
        };
        let Some(table) = face.raw_face().table(Tag::from_bytes(b"GSUB")) else {
            return Self::default();
        };
        Self::from_gsub_table(table, Some(tag))
    }

    /// Parses a raw `GSUB` table for an OpenType language-system tag (e.g.
    /// `Some("ZHT ")`, padded to four bytes; `None` selects the default
    /// LangSys only).
    pub fn from_gsub_table(table: &[u8], language_tag: Option<&str>) -> Self {
        let Some(gsub) = Gsub::parse(table) else {
            return Self::default();
        };
        let requested = language_tag.and_then(parse_language_tag);
        let Some((lookup_indices, matched_tag)) = gsub.locl_lookup_indices(requested) else {
            return Self::default();
        };
        let substitutions = gsub.apply_lookups(&lookup_indices);
        if substitutions.is_empty() {
            return Self::default();
        }
        Self {
            substitutions,
            language_tag: matched_tag.map(language_tag_string),
        }
    }

    /// Parses a raw `GSUB` table for a BCP 47 `language` tag.
    pub fn from_gsub_table_for_language(table: &[u8], language: &str) -> Self {
        Self::from_gsub_table(table, language_system_tag(language))
    }

    /// Substitutes `glyph_id` with its language-localized form, or returns
    /// `glyph_id` unchanged when no localized substitution exists.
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

    /// The matched OpenType language-system tag (e.g. `"ZHT "`), or `None`
    /// when the default LangSys was used or no substitution was found.
    pub fn language_tag(&self) -> Option<&str> {
        self.language_tag.as_deref()
    }

    /// True when the font declares no localized substitutions for the
    /// selected language.
    pub fn is_empty(&self) -> bool {
        self.substitutions.is_empty()
    }
}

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
        let mut scripts = self.script_records();
        scripts.sort_by_key(|(tag, _)| tag == b"DFLT");
        for (_, script_offset) in scripts {
            for lang_sys in self.lang_sys_tables(script_offset) {
                if let Some(indices) =
                    self.lookup_list_for_feature_in_lang_sys(lang_sys, feature_tag)
                {
                    return Some(indices);
                }
            }
        }
        let (_, feature_offset) = feature_records.iter().find(|(tag, _)| tag == feature_tag)?;
        Some(self.feature_lookup_list(*feature_offset))
    }

    /// Resolves `locl` lookup indices for `language_tag`: a named
    /// LangSys record with that tag (non-DFLT scripts first), then the
    /// default LangSys of each script (non-DFLT first), then `DFLT`.
    /// Returns the lookup indices and the matched language-system tag
    /// (`None` when a default LangSys supplied the feature).
    fn locl_lookup_indices(
        &self,
        language_tag: Option<[u8; 4]>,
    ) -> Option<(Vec<u16>, Option<[u8; 4]>)> {
        let feature_tag = b"locl";
        let mut scripts = self.script_records();
        scripts.sort_by_key(|(tag, _)| tag == b"DFLT");
        if let Some(requested) = language_tag {
            for (_, script_offset) in &scripts {
                for (tag, lang_sys) in self.named_lang_sys_tables(*script_offset) {
                    if tag == requested {
                        if let Some(indices) =
                            self.lookup_list_for_feature_in_lang_sys(lang_sys, feature_tag)
                        {
                            return Some((indices, Some(tag)));
                        }
                    }
                }
            }
        }
        for (_, script_offset) in &scripts {
            if let Some(lang_sys) = self.default_lang_sys(*script_offset) {
                if let Some(indices) =
                    self.lookup_list_for_feature_in_lang_sys(lang_sys, feature_tag)
                {
                    return Some((indices, None));
                }
            }
        }
        None
    }

    /// Lookup indices of the first feature tagged `feature_tag` referenced
    /// by `lang_sys`, or `None` when the LangSys does not reference it.
    fn lookup_list_for_feature_in_lang_sys(
        &self,
        lang_sys: usize,
        feature_tag: &[u8; 4],
    ) -> Option<Vec<u16>> {
        let feature_records = self.feature_records();
        let indices = self.lang_sys_feature_indices(lang_sys);
        let &index = indices.iter().find(|index| {
            feature_records
                .get(usize::from(**index))
                .is_some_and(|(tag, _)| tag == feature_tag)
        })?;
        let (_, feature_offset) = feature_records.get(usize::from(index))?;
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
        if let Some(default) = self.default_lang_sys(script_offset) {
            tables.push(default);
        }
        tables.extend(
            self.named_lang_sys_tables(script_offset)
                .into_iter()
                .map(|(_, offset)| offset),
        );
        tables
    }

    /// Absolute position of the script's DefaultLangSys table, or `None`
    /// when the offset is zero.
    fn default_lang_sys(&self, script_offset: usize) -> Option<usize> {
        let offset = read_u16(self.data, script_offset)?;
        if offset == 0 {
            return None;
        }
        Some(script_offset + usize::from(offset))
    }

    /// `(LangSysTag, absolute LangSys offset)` for the script's named
    /// LangSys records in file order.
    fn named_lang_sys_tables(&self, script_offset: usize) -> Vec<([u8; 4], usize)> {
        let mut tables = Vec::new();
        let Some(count) = read_u16(self.data, script_offset + 2) else {
            return tables;
        };
        for index in 0..usize::from(count) {
            let record = script_offset + 4 + index * 6;
            let Some(tag) = read_tag(self.data, record) else {
                break;
            };
            let Some(offset) = read_u16(self.data, record + 4) else {
                break;
            };
            tables.push((tag, script_offset + usize::from(offset)));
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
