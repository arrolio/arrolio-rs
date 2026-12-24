//! OpenType horizontal pair kerning: GPOS `kern` feature PairPos lookups
//! (Format 1 and Format 2, ExtensionPos), legacy `kern` table fallback,
//! measurement/PSM/PDF integration, and style opt-in wiring.

use std::collections::BTreeMap;
use std::path::PathBuf;

use arrolio::common::{Alignment, Direction, Length, TextOrientation, WritingMode};
use arrolio::css;
use arrolio::engine::{layout_flowables, layout_text};
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::fontmetrics::{standard_metrics, GlyphMeasurer, Registry, TrueTypeMetrics};
use arrolio::gpos::Kerning;
use arrolio::language::print_psm;
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::{lower_psm, Op};
use arrolio::psm::{BoxItem, DocumentInfo, Orientation, Run, TextBlock, TextRun};
use arrolio::render_pdf::render_pdf_with_report;
use arrolio::style::{Definition, Loader as StyleLoader};
use arrolio::textlayout::knuth_plass::knuth_plass_layout;
use arrolio::textlayout::{break_opportunities, greedy_layout, ParagraphRun};

mod common;

use common::font::{build_font, write_font, FontSpec};

/// Extra Unicode-to-glyph mapping: `V` (U+0056) maps to extra glyph 7.
static V_CMAP: [(u32, u16); 1] = [(0x0056, 7)];

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("arrolio-kerning-{}-{name}", std::process::id()))
}

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Kerning".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    }
}

fn body_block(document: &arrolio::psm::LayoutDocument) -> &TextBlock {
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let item = region.items.first().expect("body item");
    match item {
        BoxItem::TextBlock(block) => block,
        other => panic!("expected text block, got {other:?}"),
    }
}

fn text_runs(block: &TextBlock) -> Vec<&TextRun> {
    block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .map(|item| match item {
            Run::TextRun(run) => run,
            other => panic!("expected text run, got {other:?}"),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Synthetic GPOS / kern table builders
// ---------------------------------------------------------------------------

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_i16(out: &mut Vec<u8>, value: i16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn coverage_format1(glyphs: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, glyphs.len() as u16);
    for &glyph in glyphs {
        push_u16(&mut out, glyph);
    }
    out
}

fn class_def_format1(start: u16, classes: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, start);
    push_u16(&mut out, classes.len() as u16);
    for &class in classes {
        push_u16(&mut out, class);
    }
    out
}

fn class_def_format2(ranges: &[(u16, u16, u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 2);
    push_u16(&mut out, ranges.len() as u16);
    for &(start, end, class) in ranges {
        push_u16(&mut out, start);
        push_u16(&mut out, end);
        push_u16(&mut out, class);
    }
    out
}

/// Writes a ValueRecord for `format`: every set bit occupies 2 bytes;
/// only the XAdvance bit (0x0004) carries `x_advance`, the rest are zero
/// placeholders (placement/advance/device-offset fields).
fn write_value_record(out: &mut Vec<u8>, format: u16, x_advance: i16) {
    for bit in 0..8u16 {
        let mask = 1u16 << bit;
        if format & mask == 0 {
            continue;
        }
        if mask == 0x0004 {
            push_i16(out, x_advance);
        } else {
            push_u16(out, 0);
        }
    }
}

fn pairpos_format1(
    entries: &[(u16, &[(u16, i16)])],
    value_format1: u16,
    value_format2: u16,
) -> Vec<u8> {
    let lefts: Vec<u16> = entries.iter().map(|(left, _)| *left).collect();
    let coverage = coverage_format1(&lefts);
    let mut pair_sets = Vec::new();
    for (_, pairs) in entries {
        let mut pair_set = Vec::new();
        push_u16(&mut pair_set, pairs.len() as u16);
        for &(second, x_advance) in *pairs {
            push_u16(&mut pair_set, second);
            write_value_record(&mut pair_set, value_format1, x_advance);
            write_value_record(&mut pair_set, value_format2, 0);
        }
        pair_sets.push(pair_set);
    }
    let header_len = 10 + 2 * entries.len();
    let pair_sets_len: usize = pair_sets.iter().map(Vec::len).sum();
    let coverage_offset = header_len + pair_sets_len;
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, coverage_offset as u16);
    push_u16(&mut out, value_format1);
    push_u16(&mut out, value_format2);
    push_u16(&mut out, entries.len() as u16);
    let mut offset = header_len;
    for pair_set in &pair_sets {
        push_u16(&mut out, offset as u16);
        offset += pair_set.len();
    }
    for pair_set in &pair_sets {
        out.extend_from_slice(pair_set);
    }
    out.extend_from_slice(&coverage);
    out
}

fn pairpos_format2(
    coverage_glyphs: &[u16],
    class1: &[u8],
    class2: &[u8],
    class1_count: u16,
    class2_count: u16,
    value_format1: u16,
    values: &[i16],
) -> Vec<u8> {
    assert_eq!(
        values.len(),
        usize::from(class1_count) * usize::from(class2_count)
    );
    let coverage = coverage_format1(coverage_glyphs);
    let mut records = Vec::new();
    for &value in values {
        write_value_record(&mut records, value_format1, value);
        write_value_record(&mut records, 0, 0);
    }
    let coverage_offset = 16 + records.len();
    let class1_offset = coverage_offset + coverage.len();
    let class2_offset = class1_offset + class1.len();
    let mut out = Vec::new();
    push_u16(&mut out, 2);
    push_u16(&mut out, coverage_offset as u16);
    push_u16(&mut out, value_format1);
    push_u16(&mut out, 0);
    push_u16(&mut out, class1_offset as u16);
    push_u16(&mut out, class2_offset as u16);
    push_u16(&mut out, class1_count);
    push_u16(&mut out, class2_count);
    out.extend_from_slice(&records);
    out.extend_from_slice(&coverage);
    out.extend_from_slice(class1);
    out.extend_from_slice(class2);
    out
}

fn lookup_table(lookup_type: u16, subtables: &[Vec<u8>]) -> Vec<u8> {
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

/// Wraps `subtable` in a GPOS ExtensionPos (lookup type 9) subtable
/// extending PairPos (lookup type 2).
fn extension_wrapped(subtable: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, 2);
    push_u32(&mut out, 8);
    out.extend_from_slice(subtable);
    out
}

struct FeatureDef<'a> {
    tag: &'a str,
    lookups: &'a [u16],
}

struct ScriptDef<'a> {
    tag: &'a str,
    default_features: &'a [u16],
}

fn build_script_list(scripts: &[ScriptDef<'_>]) -> Vec<u8> {
    let tables: Vec<Vec<u8>> = scripts
        .iter()
        .map(|script| {
            let mut lang_sys = Vec::new();
            push_u16(&mut lang_sys, 0);
            push_u16(&mut lang_sys, 0xFFFF);
            push_u16(&mut lang_sys, script.default_features.len() as u16);
            for &index in script.default_features {
                push_u16(&mut lang_sys, index);
            }
            let mut table = Vec::new();
            push_u16(&mut table, 4);
            push_u16(&mut table, 0);
            table.extend_from_slice(&lang_sys);
            table
        })
        .collect();
    let mut out = Vec::new();
    push_u16(&mut out, scripts.len() as u16);
    let header = 2 + 6 * scripts.len();
    let mut offset = header;
    for (script, table) in scripts.iter().zip(&tables) {
        out.extend_from_slice(script.tag.as_bytes());
        push_u16(&mut out, offset as u16);
        offset += table.len();
    }
    for table in &tables {
        out.extend_from_slice(table);
    }
    out
}

fn build_feature_list(features: &[FeatureDef<'_>]) -> Vec<u8> {
    let tables: Vec<Vec<u8>> = features
        .iter()
        .map(|feature| {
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

fn build_lookup_list(lookups: &[Vec<u8>]) -> Vec<u8> {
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

fn build_gpos(
    features: &[FeatureDef<'_>],
    scripts: &[ScriptDef<'_>],
    lookups: &[Vec<u8>],
) -> Vec<u8> {
    let script_list = build_script_list(scripts);
    let feature_list = build_feature_list(features);
    let lookup_list = build_lookup_list(lookups);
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

fn build_kern(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut sorted = pairs.to_vec();
    sorted.sort_unstable_by_key(|(left, right, _)| (u32::from(*left) << 16) | u32::from(*right));
    let body_len = 8 + 6 * sorted.len();
    let mut out = Vec::new();
    push_u16(&mut out, 0); // version
    push_u16(&mut out, 1); // nTables
    push_u16(&mut out, 0); // subtable version
    push_u16(&mut out, (6 + body_len) as u16);
    out.push(0); // format 0
    out.push(0x01); // coverage: horizontal
    push_u16(&mut out, sorted.len() as u16);
    push_u16(&mut out, 0); // searchRange
    push_u16(&mut out, 0); // entrySelector
    push_u16(&mut out, 0); // rangeShift
    for (left, right, value) in sorted {
        push_u16(&mut out, left);
        push_u16(&mut out, right);
        push_i16(&mut out, value);
    }
    out
}

// ---------------------------------------------------------------------------
// Font fixtures
// ---------------------------------------------------------------------------

/// Synthetic font (1000 units/em): `A` gid 2 (600), `B` gid 3 (700),
/// `V` gid 7 (650, via `extra_cmap`).
fn kern_font_spec<'a>(gpos: Option<&'a [u8]>, kern: Option<&'a [u8]>) -> FontSpec<'a> {
    FontSpec {
        number_of_h_metrics: 8,
        extra_glyphs: 1,
        gpos,
        kern,
        extra_cmap: &V_CMAP,
        ..FontSpec::default()
    }
}

fn register_font(name: &str, spec: &FontSpec<'_>) -> (PathBuf, PathBuf) {
    let dir = temp_path(name);
    let path = dir.join("TestFont.ttf");
    write_font(&path, &build_font(spec));
    Registry::register_ttf(name, path.to_string_lossy().as_ref());
    (dir, path)
}

/// GPOS `kern` table with a single PairPos Format 1 lookup giving
/// `A + V = -80` units.
fn av_kern_gpos() -> Vec<u8> {
    let a_pairs = [(7u16, -80i16)];
    let pairpos = pairpos_format1(&[(2u16, &a_pairs[..])], 0x0004, 0);
    build_gpos(
        &[FeatureDef {
            tag: "kern",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[lookup_table(2, &[pairpos])],
    )
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn gpos_pairpos_format1_parses_pairs_and_skips_other_value_fields() {
    let a_pairs = [(7u16, -80i16), (3u16, 30i16)];
    let b_pairs = [(7u16, -25i16)];
    // Every ValueRecord field bit set: placements, advances and the four
    // device-table offsets all occupy 2 bytes and must be skipped to reach
    // XAdvance (and the end of the record).
    let value_format1 = 0x0001 | 0x0002 | 0x0004 | 0x0008 | 0x0010 | 0x0020 | 0x0040 | 0x0080;
    let pairpos = pairpos_format1(
        &[(2u16, &a_pairs[..]), (3u16, &b_pairs[..])],
        value_format1,
        0,
    );
    let gpos = build_gpos(
        &[FeatureDef {
            tag: "kern",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[lookup_table(2, &[pairpos])],
    );
    let kerning = Kerning::from_gpos_table(&gpos);
    assert!(!kerning.is_empty());
    assert_eq!(kerning.adjustment(2, 7), -80);
    assert_eq!(kerning.adjustment(2, 3), 30);
    assert_eq!(kerning.adjustment(3, 7), -25);
    assert_eq!(kerning.adjustment(2, 2), 0);
    assert_eq!(kerning.adjustment(99, 99), 0);
    // No cmap attached when parsed from a bare table.
    assert_eq!(kerning.adjustment_for_chars('A', 'V'), None);

    let font_bytes = build_font(&kern_font_spec(Some(&gpos), None));
    let from_data = Kerning::from_font_data(&font_bytes);
    assert_eq!(from_data.adjustment(2, 7), -80);
    assert_eq!(from_data.adjustment_for_chars('A', 'V'), Some(-80));
    assert_eq!(from_data.adjustment_for_chars('A', 'B'), Some(30));
    assert_eq!(from_data.adjustment_for_chars('A', 'Z'), None);
    assert!(Kerning::from_font_data(&[]).is_empty());
    assert!(Kerning::from_gpos_table(&[]).is_empty());

    let face = ttf_parser::Face::parse(&font_bytes, 0).expect("fixture font parses");
    let from_face = Kerning::from_font(&face);
    assert_eq!(from_face.adjustment_for_chars('A', 'V'), Some(-80));
}

#[test]
fn gpos_kern_feature_uses_dflt_fallback_extension_and_accumulates_lookups() {
    let a_pairs = [(7u16, -80i16)];
    let first = pairpos_format1(&[(2u16, &a_pairs[..])], 0x0004, 0);
    let second_a_pairs = [(7u16, -20i16)];
    let second_b_pairs = [(7u16, -10i16)];
    let second = pairpos_format1(
        &[(2u16, &second_a_pairs[..]), (3u16, &second_b_pairs[..])],
        0x0004,
        0,
    );
    let lookups = vec![
        lookup_table(1, &[]),
        lookup_table(9, &[extension_wrapped(&first)]),
        lookup_table(2, &[second]),
    ];
    // The first script exposes only `locl`; `DFLT` exposes `kern`, whose
    // lookups run in order: ExtensionPos-wrapped PairPos then PairPos.
    let gpos = build_gpos(
        &[
            FeatureDef {
                tag: "locl",
                lookups: &[0],
            },
            FeatureDef {
                tag: "kern",
                lookups: &[1, 2],
            },
        ],
        &[
            ScriptDef {
                tag: "latn",
                default_features: &[0],
            },
            ScriptDef {
                tag: "DFLT",
                default_features: &[1],
            },
        ],
        &lookups,
    );
    let kerning = Kerning::from_gpos_table(&gpos);
    assert_eq!(kerning.adjustment(2, 7), -100);
    assert_eq!(kerning.adjustment(3, 7), -10);
    assert_eq!(kerning.adjustment(2, 3), 0);

    // A non-DFLT script exposing `kern` is preferred over `DFLT`.
    let latin_pairs = [(7u16, -60i16)];
    let latin = pairpos_format1(&[(2u16, &latin_pairs[..])], 0x0004, 0);
    let dflt_pairs = [(7u16, -20i16)];
    let dflt = pairpos_format1(&[(2u16, &dflt_pairs[..])], 0x0004, 0);
    let script_order = build_gpos(
        &[
            FeatureDef {
                tag: "kern",
                lookups: &[0],
            },
            FeatureDef {
                tag: "kern",
                lookups: &[1],
            },
        ],
        &[
            ScriptDef {
                tag: "latn",
                default_features: &[0],
            },
            ScriptDef {
                tag: "DFLT",
                default_features: &[1],
            },
        ],
        &[lookup_table(2, &[latin]), lookup_table(2, &[dflt])],
    );
    assert_eq!(
        Kerning::from_gpos_table(&script_order).adjustment(2, 7),
        -60
    );

    // Without a `kern` feature no kerning is parsed.
    let no_kern = build_gpos(
        &[FeatureDef {
            tag: "locl",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &lookups,
    );
    assert!(Kerning::from_gpos_table(&no_kern).is_empty());
}

#[test]
fn gpos_pairpos_format2_class_based_kerning() {
    let class1 = class_def_format1(2, &[1, 2, 1]);
    let class2 = class_def_format2(&[(7, 7, 1), (3, 3, 2)]);
    let mut values = vec![0i16; 9];
    values[4] = -70; // class1 1 (A, a), class2 1 (V)
    values[7] = -40; // class1 2 (B), class2 1 (V)
    values[5] = -30; // class1 1 (A, a), class2 2 (B)
                     // Include placement + device fields in the value format so the
                     // class record stride skips them.
    let value_format = 0x0001 | 0x0004 | 0x0080;
    let pairpos = pairpos_format2(&[2, 3], &class1, &class2, 3, 3, value_format, &values);
    let gpos = build_gpos(
        &[FeatureDef {
            tag: "kern",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[lookup_table(2, &[pairpos])],
    );
    let kerning = Kerning::from_gpos_table(&gpos);
    assert_eq!(kerning.adjustment(2, 7), -70);
    assert_eq!(kerning.adjustment(3, 7), -40);
    assert_eq!(kerning.adjustment(2, 3), -30);
    assert_eq!(kerning.adjustment(3, 3), 0);
    // Glyph 4 (`a`) is in ClassDef1 (class 1) but not covered: the
    // coverage gate blocks it.
    assert_eq!(kerning.adjustment(4, 7), 0);
    // Unlisted second glyph is class 0.
    assert_eq!(kerning.adjustment(2, 2), 0);

    let font_bytes = build_font(&kern_font_spec(Some(&gpos), None));
    let metrics = TrueTypeMetrics::from_bytes("Format2Metrics", &font_bytes).expect("parses");
    assert_eq!(metrics.kern_pair_units('A', 'V'), -70);
    assert!((metrics.kern_pair('A', 'V', 10.0) + 0.7).abs() < 1e-9);
    assert_eq!(metrics.kerning().adjustment_for_chars('A', 'V'), Some(-70));
    assert_eq!(metrics.kerning().adjustment(4, 7), 0);
}

#[test]
fn legacy_kern_table_fallback_and_gpos_precedence() {
    let kern = build_kern(&[(2, 7, -40), (2, 3, -50)]);
    let legacy_kerning = Kerning::from_kern_table(&kern);
    assert_eq!(legacy_kerning.adjustment(2, 7), -40);
    assert_eq!(legacy_kerning.adjustment(2, 3), -50);
    assert_eq!(legacy_kerning.adjustment(3, 2), 0);
    assert!(Kerning::from_kern_table(&[]).is_empty());

    let legacy_font = build_font(&kern_font_spec(None, Some(&kern)));
    let from_data = Kerning::from_font_data(&legacy_font);
    assert_eq!(from_data.adjustment(2, 7), -40);
    assert_eq!(from_data.adjustment_for_chars('A', 'V'), Some(-40));
    let face = ttf_parser::Face::parse(&legacy_font, 0).expect("fixture font parses");
    let from_face = Kerning::from_font(&face);
    assert_eq!(from_face.adjustment_for_chars('A', 'V'), Some(-40));
    let metrics = TrueTypeMetrics::from_bytes("LegacyKern", &legacy_font).expect("parses");
    assert_eq!(metrics.kern_pair_units('A', 'V'), -40);
    assert!((metrics.kern_pair('A', 'V', 10.0) + 0.4).abs() < 1e-9);

    // GPOS pair adjustments take precedence over the legacy table: the
    // GPOS pair wins and a legacy-only pair is not consulted.
    let gpos = av_kern_gpos();
    let both_font = build_font(&kern_font_spec(Some(&gpos), Some(&kern)));
    let metrics = TrueTypeMetrics::from_bytes("BothKern", &both_font).expect("parses");
    assert_eq!(metrics.kern_pair_units('A', 'V'), -80);
    assert!((metrics.kern_pair('A', 'V', 10.0) + 0.8).abs() < 1e-9);
    assert_eq!(metrics.kern_pair_units('A', 'B'), 0);
}

#[test]
fn glyph_measurer_kern_scales_true_type_and_afm_pairs() {
    let gpos = av_kern_gpos();
    let spec = kern_font_spec(Some(&gpos), None);
    let (_dir, _path) = register_font("KerningScale", &spec);
    let measurer = GlyphMeasurer::new("KerningScale");
    assert!((measurer.kern('A', 'V', 10.0) + 0.8).abs() < 1e-9);
    assert!((measurer.kern('A', 'V', 20.0) + 1.6).abs() < 1e-9);
    assert_eq!(measurer.kern('V', 'A', 10.0), 0.0);
    assert_eq!(measurer.kern('A', 'Z', 10.0), 0.0);
    assert_eq!(
        GlyphMeasurer::new("KerningMissing").kern('A', 'V', 10.0),
        0.0
    );

    // Standard-14 AFM `KPX` records.
    let times = standard_metrics("Times-Roman").expect("Times-Roman present");
    assert_eq!(times.kern_pair('A', 'V'), -135.0);
    let times_measurer = GlyphMeasurer::new("Times-Roman");
    assert!((times_measurer.kern('A', 'V', 10.0) + 1.35).abs() < 1e-9);
    let helvetica = GlyphMeasurer::new("Helvetica");
    assert!((helvetica.kern('A', 'V', 10.0) + 0.7).abs() < 1e-9);
    assert_eq!(times_measurer.kern('A', 'B', 10.0), 0.0);
}

#[test]
fn kerning_changes_measured_and_laid_out_widths() {
    let gpos = av_kern_gpos();
    let spec = kern_font_spec(Some(&gpos), None);
    let (_dir, _path) = register_font("KerningMeasure", &spec);
    let measurer = GlyphMeasurer::new("KerningMeasure");

    // A = 600, V = 650 units at 10pt → 6.0 + 6.5 = 12.5pt; with A+V = -80
    // units → 11.7pt.
    let plain_run = ParagraphRun::plain("AV", 10.0);
    let plain_lines = greedy_layout(
        std::slice::from_ref(&plain_run),
        &measurer,
        100.0,
        Alignment::Left,
    );
    assert_eq!(plain_lines.len(), 1);
    assert!((plain_lines[0].width - 12.5).abs() < 1e-9);

    let mut kern_run = ParagraphRun::plain("AV", 10.0);
    kern_run.font_kerning = true;
    let kern_lines = greedy_layout(
        std::slice::from_ref(&kern_run),
        &measurer,
        100.0,
        Alignment::Left,
    );
    assert!((kern_lines[0].width - 11.7).abs() < 1e-9);
    let chunk_total: f64 = kern_lines[0].placed_runs[0].chunk_widths.iter().sum();
    assert!((chunk_total - 11.7).abs() < 1e-9);

    let knuth = knuth_plass_layout(
        std::slice::from_ref(&kern_run),
        &measurer,
        100.0,
        Alignment::Left,
    );
    assert_eq!(knuth.len(), 1);
    assert!((knuth[0].width - 11.7).abs() < 1e-9);
    let chunks: f64 = knuth[0].placed_runs[0].chunk_widths.iter().sum();
    assert!((chunks - 11.7).abs() < 1e-9);

    let opportunities = break_opportunities(std::slice::from_ref(&kern_run), &measurer);
    let end = opportunities.last().expect("end opportunity");
    assert!((end.width_before - 11.7).abs() < 1e-9);

    // "AV AV": plain 12.5 + 2.5 + 12.5 = 27.5; kerned 11.7 + 2.5 + 11.7 =
    // 25.9. A 26pt measure fits only with kerning.
    let plain_two = ParagraphRun::plain("AV AV", 10.0);
    let mut kern_two = ParagraphRun::plain("AV AV", 10.0);
    kern_two.font_kerning = true;
    assert_eq!(
        greedy_layout(&[plain_two], &measurer, 26.0, Alignment::Left).len(),
        2
    );
    assert_eq!(
        greedy_layout(&[kern_two], &measurer, 26.0, Alignment::Left).len(),
        1
    );

    // TextStyle opt-in propagates to plain runs through TextFlowable.
    let style = TextStyle {
        font_name: "KerningMeasure".to_string(),
        font_size: 10.0,
        font_kerning: true,
        ..TextStyle::default()
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], style.clone());
    assert!((flowable.laid_out(100.0)[0].width - 11.7).abs() < 1e-9);
    let plain_style = TextStyle {
        font_kerning: false,
        ..style
    };
    let baseline = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], plain_style);
    assert!((baseline.laid_out(100.0)[0].width - 12.5).abs() < 1e-9);
}

#[test]
fn style_definition_and_css_parse_font_kerning() {
    let registry = StyleLoader::load(
        "kern:\n  font_kerning: true\nhyphen:\n  font-kerning: normal\nauto:\n  font_kerning: auto\nnone:\n  font_kerning: none\n",
    )
    .expect("YAML loads");
    assert!(registry.resolve("kern").font_kerning);
    assert!(registry.resolve("hyphen").font_kerning);
    assert!(registry.resolve("auto").font_kerning);
    assert!(!registry.resolve("none").font_kerning);
    assert!(!Definition::default().font_kerning);
    let definition = registry.resolve("kern");
    assert_eq!(Definition::from_map(&definition.to_map()), definition);
    assert!(TextStyle::from(&definition).font_kerning);
    assert!(TextStyle::from(&definition).run("AV").font_kerning);
    assert!(!ParagraphRun::plain("AV", 10.0).font_kerning);

    let compiled = css::compile(
        "body { font-kerning: normal; }\np { font-kerning: none; }\nq { font-kerning: auto; }\nr { font-kerning: bogus; }",
    );
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert_eq!(styles.get("body").and_then(|s| s.font_kerning), Some(true));
    assert_eq!(styles.get("p").and_then(|s| s.font_kerning), Some(false));
    assert_eq!(styles.get("q").and_then(|s| s.font_kerning), Some(true));
    let paragraph = styles.get("p").expect("p style");
    assert_eq!(paragraph.font_kerning, Some(false));
    assert!(
        compiled
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("font-kerning")),
        "invalid font-kerning value should be diagnosed: {:?}",
        compiled.diagnostics
    );
}

#[test]
fn kerning_emits_psm_advances_horizontal_vertical_and_justified() {
    let gpos = av_kern_gpos();
    let spec = kern_font_spec(Some(&gpos), None);
    let (_dir, _path) = register_font("KerningEmit", &spec);
    let style = TextStyle {
        font_name: "KerningEmit".to_string(),
        font_size: 10.0,
        font_kerning: true,
        ..TextStyle::default()
    };

    // Horizontal run: A advance 6.0 - 0.8 = 5.2, V advance 6.5.
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], style.clone());
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text.as_deref(), Some("AV"));
    let advances = runs[0].advances.as_ref().expect("advances");
    assert_eq!(advances.len(), 2);
    assert!((advances[0] - 5.2).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 6.5).abs() < 1e-9, "{advances:?}");
    assert!((block.lines[0].size.width - 11.7).abs() < 1e-6);
    assert_eq!(
        block.style.as_ref().and_then(|style| style.font_kerning),
        Some(true)
    );

    // Kerning disabled: identical advances to the baseline.
    let plain_style = TextStyle {
        font_kerning: false,
        ..style.clone()
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], plain_style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let advances = text_runs(block)[0].advances.as_ref().expect("advances");
    assert!((advances[0] - 6.0).abs() < 1e-9);
    assert!((advances[1] - 6.5).abs() < 1e-9);
    assert!((block.lines[0].size.width - 12.5).abs() < 1e-6);
    assert_eq!(
        block.style.as_ref().and_then(|style| style.font_kerning),
        None
    );

    // Kerning applies across a run boundary on the same line: the pair is
    // added to the earlier run's last glyph.
    let mut first = ParagraphRun::plain("A", 10.0);
    first.font_kerning = true;
    let mut second = ParagraphRun::plain("V", 10.0);
    second.font_kerning = true;
    let flowable = TextFlowable::new(vec![first, second], style.clone());
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].text.as_deref(), Some("A"));
    assert_eq!(runs[1].text.as_deref(), Some("V"));
    assert!(
        (runs[0].advances.as_ref().expect("advances")[0] - 5.2).abs() < 1e-9,
        "{:?}",
        runs[0].advances
    );
    assert!(
        (runs[1].advances.as_ref().expect("advances")[0] - 6.5).abs() < 1e-9,
        "{:?}",
        runs[1].advances
    );
    assert!((block.lines[0].size.width - 11.7).abs() < 1e-6);

    // Vertical writing: rotated runs advance along their horizontal
    // widths, so kerning applies ([5.2, 6.5]); upright runs use vertical
    // advances and do not kern ([10.0, 10.0]).
    let vertical_style = TextStyle {
        writing_mode: WritingMode::TbRl,
        ..style.clone()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("AV", 10.0)],
        vertical_style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].orientation, Orientation::Rotated);
    let advances = runs[0].advances.as_ref().expect("advances");
    assert!((advances[0] - 5.2).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 6.5).abs() < 1e-9, "{advances:?}");

    let upright_style = TextStyle {
        writing_mode: WritingMode::TbRl,
        text_orientation: TextOrientation::Upright,
        ..style.clone()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain("AV", 10.0)],
        upright_style,
    ));
    let document = layout_flowables(&master(), "body", &[flowable], document_info(), None);
    let block = body_block(&document);
    let runs = text_runs(block);
    assert_eq!(runs[0].orientation, Orientation::Upright);
    let advances = runs[0].advances.as_ref().expect("advances");
    assert!((advances[0] - 10.0).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 10.0).abs() < 1e-9, "{advances:?}");

    // Justified line: the natural width includes kerning, so the space
    // stretch fills the measure exactly.
    let justify_style = TextStyle {
        align: Alignment::Justify,
        ..style
    };
    let flowable = TextFlowable::new(vec![ParagraphRun::plain("AV AV", 10.0)], justify_style);
    let document = layout_text(&master(), "body", &[flowable], document_info());
    let block = body_block(&document);
    let run = text_runs(block)[0];
    assert_eq!(run.text.as_deref(), Some("AV AV"));
    let advances = run.advances.as_ref().expect("advances");
    let natural = 11.7 + 2.5 + 11.7;
    let stretch = block.lines[0].size.width - natural;
    assert!((advances[0] - 5.2).abs() < 1e-9, "{advances:?}");
    assert!((advances[1] - 6.5).abs() < 1e-9, "{advances:?}");
    assert!((advances[2] - (2.5 + stretch)).abs() < 1e-6, "{advances:?}");
    assert!((advances[3] - 5.2).abs() < 1e-9, "{advances:?}");
    assert!((advances[4] - 6.5).abs() < 1e-9, "{advances:?}");
    let total: f64 = advances.iter().sum();
    assert!((total - block.lines[0].size.width).abs() < 1e-6);
}

#[test]
fn kerning_disabled_matches_baseline_psm_and_pdf_renders_cleanly() {
    let gpos = av_kern_gpos();
    let spec = kern_font_spec(Some(&gpos), None);
    let (_dir, _path) = register_font("KerningBaseline", &spec);
    let style = TextStyle {
        font_name: "KerningBaseline".to_string(),
        font_size: 10.0,
        ..TextStyle::default()
    };

    let default_flowable = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], style.clone());
    let default_document = layout_text(&master(), "body", &[default_flowable], document_info());
    let explicit_style = TextStyle {
        font_kerning: false,
        ..style
    };
    let explicit_flowable =
        TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], explicit_style);
    let explicit_document = layout_text(&master(), "body", &[explicit_flowable], document_info());
    assert_eq!(
        print_psm(&default_document).expect("prints PSM"),
        print_psm(&explicit_document).expect("prints PSM")
    );
    let advances = text_runs(body_block(&default_document))[0]
        .advances
        .as_ref()
        .expect("advances");
    assert!((advances[0] - 6.0).abs() < 1e-9);
    assert!((advances[1] - 6.5).abs() < 1e-9);

    let pages = lower_psm(&default_document);
    let media = default_document.pages[0].media_box;
    let first = render_pdf_with_report(&pages[0], media.width, media.height).expect("renders");
    let second = render_pdf_with_report(&pages[0], media.width, media.height).expect("renders");
    assert_eq!(first.bytes, second.bytes);
    assert!(
        first.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        first.diagnostics
    );
}

fn content_stream(bytes: &[u8]) -> String {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let mut out = String::new();
    for object in document.objects.values() {
        if let eikogram_pdf::Value::Stream { bytes, .. } = &object.value {
            let text = String::from_utf8_lossy(bytes);
            if text.contains("BT") && text.contains("Tm") {
                out.push_str(&text);
            }
        }
    }
    out
}

fn tm_positions(content: &str) -> Vec<(f64, f64)> {
    content
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_suffix(" Tm")?;
            let fields: Vec<&str> = rest.split_whitespace().collect();
            if fields.len() != 6 {
                return None;
            }
            Some((fields[4].parse().ok()?, fields[5].parse().ok()?))
        })
        .collect()
}

#[test]
fn kerning_pdf_render_places_glyphs_at_kerned_offsets() {
    let gpos = av_kern_gpos();
    let spec = kern_font_spec(Some(&gpos), None);
    let (_dir, _path) = register_font("KerningPdf", &spec);
    let styled = |kerning: bool| TextStyle {
        font_name: "KerningPdf".to_string(),
        font_size: 10.0,
        font_kerning: kerning,
        ..TextStyle::default()
    };

    let render = |kerning: bool| -> (arrolio::render_pdf::RenderReport, f64, f64, f64) {
        let flowable = TextFlowable::new(vec![ParagraphRun::plain("AV", 10.0)], styled(kerning));
        let document = layout_text(&master(), "body", &[flowable], document_info());
        let pages = lower_psm(&document);
        let page = &pages[0];
        let glyph = page
            .ops
            .iter()
            .find_map(|op| match op {
                Op::GlyphText { run } if run.text.as_deref() == Some("AV") => Some(run),
                _ => None,
            })
            .expect("glyph run for AV");
        assert_eq!(glyph.advances.len(), 2);
        let media = document.pages[0].media_box;
        let report = render_pdf_with_report(page, media.width, media.height).expect("renders");
        assert!(
            report.diagnostics.is_empty(),
            "unexpected renderer diagnostics: {:?}",
            report.diagnostics
        );
        (
            report,
            glyph.baseline.x,
            media.height - glyph.baseline.y,
            glyph.advances[0],
        )
    };

    let (kerned, x, y, first_advance) = render(true);
    assert!((first_advance - 5.2).abs() < 1e-9);
    let content = content_stream(&kerned.bytes);
    let positions = tm_positions(&content);
    assert!(
        positions
            .iter()
            .any(|(tx, ty)| (tx - x).abs() < 1e-3 && (ty - y).abs() < 1e-3),
        "first glyph at ({x}, {y}) missing from {positions:?}\n{content}"
    );
    assert!(
        positions
            .iter()
            .any(|(tx, ty)| (tx - (x + 5.2)).abs() < 1e-3 && (ty - y).abs() < 1e-3),
        "kerned second glyph at ({}, {y}) missing from {positions:?}\n{content}",
        x + 5.2
    );

    let (plain, x, y, first_advance) = render(false);
    assert!((first_advance - 6.0).abs() < 1e-9);
    let plain_content = content_stream(&plain.bytes);
    let plain_positions = tm_positions(&plain_content);
    assert!(
        plain_positions
            .iter()
            .any(|(tx, ty)| (tx - (x + 6.0)).abs() < 1e-3 && (ty - y).abs() < 1e-3),
        "unkerned second glyph at ({}, {y}) missing from {plain_positions:?}",
        x + 6.0
    );
    assert!(
        !plain_positions
            .iter()
            .any(|(tx, ty)| (tx - (x + 5.2)).abs() < 1e-3 && (ty - y).abs() < 1e-3),
        "unkerned render must not place the second glyph at the kerned offset"
    );
}
