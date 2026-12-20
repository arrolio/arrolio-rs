//! OpenType `GPOS` pair kerning (`kern` feature PairPos lookups) and
//! legacy `kern` table fallback.
//!
//! The parser reads raw font bytes and follows the OpenType layout rules
//! mirroring the `GSUB` vertical-substitution parser in [`crate::gsub`]:
//!
//! - The `kern` feature is looked up through ScriptList / LangSys
//!   records (non-`DFLT` scripts first, `DFLT` last) and falls back to a
//!   global FeatureList tag search when no LangSys exposes it.
//! - Lookup type 2 (`PairPos`) is supported in both Format 1 (explicit
//!   pair sets: coverage glyph → `secondGlyph` + value record) and
//!   Format 2 (class-based: `ClassDef1` / `ClassDef2` + class record
//!   matrix). Lookup type 9 (`ExtensionPos`) is unwrapped to the wrapped
//!   positioning lookup type.
//! - Value records are read according to `valueFormat1` / `valueFormat2`:
//!   every set field occupies 2 bytes (device-table fields are offsets and
//!   count as 2 bytes too), so the XAdvance field (bit `0x0004`) is
//!   located correctly and the other fields are skipped. Only XAdvance
//!   values are used for kerning.
//! - Lookups apply in the feature's lookup-index order, accumulating
//!   XAdvance across lookups. Within one lookup, the first subtable that
//!   covers the pair supplies its adjustment.
//! - When the `GPOS` table declares no `kern` pair adjustments, the legacy
//!   horizontal `kern` table (Format 0 subtables) is used instead, with
//!   values summed across subtables.

use std::collections::{BTreeMap, BTreeSet};

use ttf_parser::{RawFace, Tag};

/// Pair kerning parsed from a font's `GPOS` table (`kern` feature,
/// lookup type 2 `PairPos`, including `ExtensionPos` wrappers), with the
/// legacy `kern` table as a fallback when `GPOS` supplies no pair
/// adjustments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kerning {
    /// GPOS lookups in feature lookup-index order; each lookup holds its
    /// PairPos subtables in subtable order.
    lookups: Vec<Vec<PairSubtable>>,
    /// Legacy `kern` table Format 0 pairs `(left, right) -> x advance`.
    legacy: BTreeMap<(u16, u16), i32>,
    /// Unicode code point → glyph id map, used by
    /// [`Kerning::adjustment_for_chars`] when built from font data.
    cmap: BTreeMap<u32, u16>,
}

impl Kerning {
    /// Parses kerning from complete font program bytes: the `GPOS` table
    /// first, falling back to the legacy `kern` table when `GPOS` yields
    /// no pair adjustments. Also records the font's `cmap` for
    /// [`Kerning::adjustment_for_chars`].
    pub fn from_font_data(data: &[u8]) -> Self {
        let Some(face) = RawFace::parse(data, 0).ok() else {
            return Self::default();
        };
        let mut kerning = face
            .table(Tag::from_bytes(b"GPOS"))
            .map(Self::from_gpos_table)
            .unwrap_or_default();
        if kerning.lookups.is_empty() {
            if let Some(kern) = face.table(Tag::from_bytes(b"kern")) {
                kerning = Self::from_kern_table(kern);
            }
        }
        kerning.cmap = crate::font_tables::unicode_mappings(data);
        kerning
    }

    /// Parses kerning from an already-parsed `ttf-parser` face: the
    /// `GPOS` table first, the face's legacy `kern` table as a fallback,
    /// and the face's cmap for character-level lookups.
    pub fn from_font(face: &ttf_parser::Face<'_>) -> Self {
        let raw = face.raw_face();
        let mut kerning = raw
            .table(Tag::from_bytes(b"GPOS"))
            .map(Self::from_gpos_table)
            .unwrap_or_default();
        if kerning.lookups.is_empty() {
            if let Some(kern) = raw.table(Tag::from_bytes(b"kern")) {
                kerning = Self::from_kern_table(kern);
            }
        }
        kerning.cmap = crate::font_tables::unicode_mappings(raw.data);
        kerning
    }

    /// Parses a raw `GPOS` table: resolves the `kern` feature and parses
    /// its PairPos (Format 1 and 2) and `ExtensionPos` lookups in feature
    /// lookup order.
    pub fn from_gpos_table(table: &[u8]) -> Self {
        let Some(gpos) = Gpos::parse(table) else {
            return Self::default();
        };
        let Some(lookup_indices) = gpos.feature_lookup_indices(b"kern") else {
            return Self::default();
        };
        Self {
            lookups: gpos.pair_lookups(&lookup_indices),
            ..Self::default()
        }
    }

    /// Parses a raw legacy `kern` table (horizontal Format 0 subtables).
    pub fn from_kern_table(table: &[u8]) -> Self {
        Self {
            legacy: legacy_pairs(table),
            ..Self::default()
        }
    }

    /// Attaches a `cmap` mapping so [`Kerning::adjustment_for_chars`] can
    /// resolve characters to glyph ids.
    pub(crate) fn set_cmap(&mut self, cmap: BTreeMap<u32, u16>) {
        self.cmap = cmap;
    }

    /// True when the font declares no pair kerning adjustments.
    pub fn is_empty(&self) -> bool {
        self.lookups.is_empty() && self.legacy.is_empty()
    }

    /// Kerning adjustment of the glyph pair `(left_gid, right_gid)` in
    /// font units. GPOS lookups apply in feature lookup order and their
    /// XAdvance values accumulate; within a lookup the first matching
    /// subtable supplies the adjustment. Without GPOS pair lookups the
    /// legacy `kern` table value is returned. Unkerned pairs return 0.
    pub fn adjustment(&self, left_gid: u16, right_gid: u16) -> i32 {
        if !self.lookups.is_empty() {
            let mut total = 0i32;
            for subtables in &self.lookups {
                for subtable in subtables {
                    if let Some(value) = subtable.adjustment(left_gid, right_gid) {
                        total = total.saturating_add(value);
                        break;
                    }
                }
            }
            total
        } else {
            self.legacy
                .get(&(left_gid, right_gid))
                .copied()
                .unwrap_or(0)
        }
    }

    /// Kerning adjustment in font units for the glyphs that `left` and
    /// `right` map to through the font's `cmap`. Returns `None` when
    /// either character has no glyph in the font (or when the kerning was
    /// parsed from a bare `GPOS`/`kern` table without a font cmap).
    pub fn adjustment_for_chars(&self, left: char, right: char) -> Option<i32> {
        let left_gid = *self.cmap.get(&(left as u32))?;
        let right_gid = *self.cmap.get(&(right as u32))?;
        Some(self.adjustment(left_gid, right_gid))
    }
}

/// One PairPos subtable, reduced to XAdvance adjustments.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PairSubtable {
    /// PairPos Format 1: `left glyph -> right glyph -> x advance`.
    Format1 {
        pairs: BTreeMap<u16, BTreeMap<u16, i32>>,
    },
    /// PairPos Format 2: coverage-gated class matrix.
    Format2 {
        coverage: BTreeSet<u16>,
        class1: ClassDef,
        class2: ClassDef,
        class1_count: u16,
        class2_count: u16,
        /// Row-major matrix (`class1 * class2_count + class2`) of summed
        /// value record XAdvances.
        values: Vec<i32>,
    },
}

impl PairSubtable {
    fn adjustment(&self, left: u16, right: u16) -> Option<i32> {
        match self {
            PairSubtable::Format1 { pairs } => pairs.get(&left)?.get(&right).copied(),
            PairSubtable::Format2 {
                coverage,
                class1,
                class2,
                class1_count,
                class2_count,
                values,
            } => {
                if !coverage.contains(&left) {
                    return None;
                }
                let class1_value = class1.class(left);
                let class2_value = class2.class(right);
                if class1_value >= *class1_count || class2_value >= *class2_count {
                    return Some(0);
                }
                let index = usize::from(class1_value) * usize::from(*class2_count)
                    + usize::from(class2_value);
                Some(values.get(index).copied().unwrap_or(0))
            }
        }
    }
}

/// A `ClassDef` table: glyph id → class value (0 when not covered).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassDef {
    Array { start: u16, classes: Vec<u16> },
    Ranges(Vec<(u16, u16, u16)>),
}

impl ClassDef {
    fn class(&self, glyph: u16) -> u16 {
        match self {
            ClassDef::Array { start, classes } => {
                if glyph < *start {
                    return 0;
                }
                let index = usize::from(glyph - start);
                classes.get(index).copied().unwrap_or(0)
            }
            ClassDef::Ranges(ranges) => ranges
                .iter()
                .find(|(start, end, _)| *start <= glyph && glyph <= *end)
                .map(|(_, _, class)| *class)
                .unwrap_or(0),
        }
    }
}

/// Legacy `kern` table Format 0 pairs; other formats are skipped.
fn legacy_pairs(table: &[u8]) -> BTreeMap<(u16, u16), i32> {
    let mut pairs: BTreeMap<(u16, u16), i32> = BTreeMap::new();
    let Some(kern) = ttf_parser::kern::Table::parse(table) else {
        return pairs;
    };
    for subtable in kern.subtables {
        if !subtable.horizontal || subtable.has_cross_stream || subtable.has_state_machine {
            continue;
        }
        if let ttf_parser::kern::Format::Format0(format0) = subtable.format {
            for pair in format0.pairs {
                if pair.value == 0 {
                    continue;
                }
                let entry = pairs.entry((pair.left().0, pair.right().0)).or_insert(0);
                *entry = entry.saturating_add(i32::from(pair.value));
            }
        }
    }
    pairs
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_tag(data: &[u8], offset: usize) -> Option<[u8; 4]> {
    let bytes = data.get(offset..offset.checked_add(4)?)?;
    Some([bytes[0], bytes[1], bytes[2], bytes[3]])
}

struct Gpos<'a> {
    data: &'a [u8],
    script_list: usize,
    feature_list: usize,
    lookup_list: usize,
}

impl<'a> Gpos<'a> {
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

    fn lookup_offset(&self, index: u16) -> Option<usize> {
        let count = read_u16(self.data, self.lookup_list)?;
        if index >= count {
            return None;
        }
        let offset = read_u16(self.data, self.lookup_list + 2 + usize::from(index) * 2)?;
        Some(self.lookup_list + usize::from(offset))
    }

    fn pair_lookups(&self, lookup_indices: &[u16]) -> Vec<Vec<PairSubtable>> {
        let mut lookups = Vec::new();
        for index in lookup_indices {
            let Some(lookup_offset) = self.lookup_offset(*index) else {
                continue;
            };
            let subtables = self.lookup_subtables(lookup_offset);
            if !subtables.is_empty() {
                lookups.push(subtables);
            }
        }
        lookups
    }

    fn lookup_subtables(&self, lookup_offset: usize) -> Vec<PairSubtable> {
        let mut subtables = Vec::new();
        let Some(lookup_type) = read_u16(self.data, lookup_offset) else {
            return subtables;
        };
        let Some(subtable_count) = read_u16(self.data, lookup_offset + 4) else {
            return subtables;
        };
        for index in 0..usize::from(subtable_count) {
            let Some(offset) = read_u16(self.data, lookup_offset + 6 + index * 2) else {
                break;
            };
            let subtable = lookup_offset + usize::from(offset);
            self.parse_lookup_subtable(lookup_type, subtable, 0, &mut subtables);
        }
        subtables
    }

    /// Parses one lookup subtable for `lookup_type`; `depth` guards
    /// against extension lookups that nest indefinitely.
    fn parse_lookup_subtable(
        &self,
        lookup_type: u16,
        offset: usize,
        depth: usize,
        out: &mut Vec<PairSubtable>,
    ) {
        if depth > 8 {
            return;
        }
        match lookup_type {
            2 => {
                if let Some(subtable) = parse_pairpos(self.data, offset) {
                    out.push(subtable);
                }
            }
            9 => {
                if read_u16(self.data, offset) != Some(1) {
                    return;
                }
                let Some(extension_type) = read_u16(self.data, offset + 2) else {
                    return;
                };
                let Some(extension_offset) = read_u32(self.data, offset + 4) else {
                    return;
                };
                let extended = offset.saturating_add(extension_offset as usize);
                self.parse_lookup_subtable(extension_type, extended, depth + 1, out);
            }
            _ => {}
        }
    }
}

fn parse_pairpos(data: &[u8], offset: usize) -> Option<PairSubtable> {
    match read_u16(data, offset)? {
        1 => parse_pairpos_format1(data, offset),
        2 => parse_pairpos_format2(data, offset),
        _ => None,
    }
}

fn parse_pairpos_format1(data: &[u8], offset: usize) -> Option<PairSubtable> {
    let coverage_offset = usize::from(read_u16(data, offset + 2)?);
    let value_format1 = read_u16(data, offset + 4)?;
    let value_format2 = read_u16(data, offset + 6)?;
    let pair_set_count = usize::from(read_u16(data, offset + 8)?);
    let coverage = parse_coverage(data, offset + coverage_offset)?;
    let size1 = value_record_size(value_format1);
    let size2 = value_record_size(value_format2);
    let record_size = 2 + size1 + size2;
    let mut pairs: BTreeMap<u16, BTreeMap<u16, i32>> = BTreeMap::new();
    for (index, left) in coverage.iter().enumerate().take(pair_set_count) {
        let Some(pair_set_offset) = read_u16(data, offset + 10 + index * 2) else {
            continue;
        };
        let pair_set = offset + usize::from(pair_set_offset);
        let Some(record_count) = read_u16(data, pair_set) else {
            continue;
        };
        let mut right_pairs = BTreeMap::new();
        for record_index in 0..usize::from(record_count) {
            let record = pair_set + 2 + record_index * record_size;
            let Some(second_glyph) = read_u16(data, record) else {
                break;
            };
            let Some(value1) = value_x_advance(data, record + 2, value_format1) else {
                break;
            };
            let Some(value2) = value_x_advance(data, record + 2 + size1, value_format2) else {
                break;
            };
            right_pairs.insert(second_glyph, value1 + value2);
        }
        if !right_pairs.is_empty() {
            pairs.insert(*left, right_pairs);
        }
    }
    Some(PairSubtable::Format1 { pairs })
}

fn parse_pairpos_format2(data: &[u8], offset: usize) -> Option<PairSubtable> {
    let coverage_offset = usize::from(read_u16(data, offset + 2)?);
    let value_format1 = read_u16(data, offset + 4)?;
    let value_format2 = read_u16(data, offset + 6)?;
    let class1_offset = usize::from(read_u16(data, offset + 8)?);
    let class2_offset = usize::from(read_u16(data, offset + 10)?);
    let class1_count = read_u16(data, offset + 12)?;
    let class2_count = read_u16(data, offset + 14)?;
    let coverage = parse_coverage(data, offset + coverage_offset)?;
    let class1 = parse_class_def(data, offset + class1_offset)?;
    let class2 = parse_class_def(data, offset + class2_offset)?;
    let size1 = value_record_size(value_format1);
    let size2 = value_record_size(value_format2);
    let record_size = size1 + size2;
    let count1 = usize::from(class1_count);
    let count2 = usize::from(class2_count);
    let total = count1.checked_mul(count2)?;
    let records_start = offset + 16;
    let last = records_start.checked_add(total.checked_mul(record_size)?)?;
    if last > data.len() {
        return None;
    }
    let mut values = Vec::with_capacity(total);
    for class1_index in 0..count1 {
        for class2_index in 0..count2 {
            let record = records_start + (class1_index * count2 + class2_index) * record_size;
            let value1 = value_x_advance(data, record, value_format1)?;
            let value2 = value_x_advance(data, record + size1, value_format2)?;
            values.push(value1 + value2);
        }
    }
    Some(PairSubtable::Format2 {
        coverage: coverage.into_iter().collect(),
        class1,
        class2,
        class1_count,
        class2_count,
        values,
    })
}

/// Size in bytes of a ValueRecord with the fields selected by `format`.
/// Every set bit (placements, advances, and device-table offsets) occupies
/// two bytes.
fn value_record_size(format: u16) -> usize {
    (0..8u16).filter(|bit| format & (1u16 << bit) != 0).count() * 2
}

/// Reads the XAdvance field (bit `0x0004`) of a ValueRecord, skipping the
/// other fields according to `format`.
fn value_x_advance(data: &[u8], offset: usize, format: u16) -> Option<i32> {
    let mut cursor = offset;
    let mut x_advance = 0i32;
    for bit in 0..8u16 {
        let mask = 1u16 << bit;
        if format & mask == 0 {
            continue;
        }
        let value = read_u16(data, cursor)?;
        if mask == 0x0004 {
            x_advance = i32::from(value as i16);
        }
        cursor += 2;
    }
    Some(x_advance)
}

/// Parses a Coverage table into glyph ids in coverage-index order.
fn parse_coverage(data: &[u8], offset: usize) -> Option<Vec<u16>> {
    match read_u16(data, offset)? {
        1 => {
            let count = usize::from(read_u16(data, offset + 2)?);
            let mut glyphs = Vec::with_capacity(count);
            for index in 0..count {
                glyphs.push(read_u16(data, offset + 4 + index * 2)?);
            }
            Some(glyphs)
        }
        2 => {
            let range_count = usize::from(read_u16(data, offset + 2)?);
            let mut covered: Vec<(u16, u16)> = Vec::new();
            for index in 0..range_count {
                let record = offset + 4 + index * 6;
                let start = read_u16(data, record)?;
                let end = read_u16(data, record + 2)?;
                let start_index = read_u16(data, record + 4)?;
                if end < start {
                    continue;
                }
                for (step, glyph) in (start..=end).enumerate() {
                    let coverage_index = u32::from(start_index).saturating_add(step as u32);
                    if coverage_index <= u32::from(u16::MAX) {
                        covered.push((coverage_index as u16, glyph));
                    }
                }
            }
            covered.sort_by_key(|(coverage_index, _)| *coverage_index);
            let mut glyphs = Vec::new();
            for (expected, (coverage_index, glyph)) in covered.into_iter().enumerate() {
                if usize::from(coverage_index) != expected {
                    break;
                }
                glyphs.push(glyph);
            }
            Some(glyphs)
        }
        _ => None,
    }
}

fn parse_class_def(data: &[u8], offset: usize) -> Option<ClassDef> {
    match read_u16(data, offset)? {
        1 => {
            let start = read_u16(data, offset + 2)?;
            let count = usize::from(read_u16(data, offset + 4)?);
            let mut classes = Vec::with_capacity(count);
            for index in 0..count {
                classes.push(read_u16(data, offset + 6 + index * 2)?);
            }
            Some(ClassDef::Array { start, classes })
        }
        2 => {
            let range_count = usize::from(read_u16(data, offset + 2)?);
            let mut ranges = Vec::with_capacity(range_count);
            for index in 0..range_count {
                let record = offset + 4 + index * 6;
                let start = read_u16(data, record)?;
                let end = read_u16(data, record + 2)?;
                let class = read_u16(data, record + 4)?;
                ranges.push((start, end, class));
            }
            Some(ClassDef::Ranges(ranges))
        }
        _ => None,
    }
}
