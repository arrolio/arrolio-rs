//! Vertical OpenType support: `GSUB` `vert` / `vrt2` parsing and
//! embedder / encoder / subset integration, plus vertical metrics in
//! column layout.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use arrolio::common::{Alignment, TextCombineUpright, TextOrientation, WritingMode};
use arrolio::flowables::LineBreak;
use arrolio::font_embed::{Embedder, TextEncoder};
use arrolio::fontmetrics::{GlyphMeasurer, Registry};
use arrolio::gsub::VerticalSubstitutions;
use arrolio::textlayout::vertical::{
    layout_vertical_with, segment_runs_with, tcy_cell_advance, VerticalLayoutOptions,
};
use arrolio::textlayout::ParagraphRun;

mod common;

use common::font::{build_font, write_font, FontSpec, VerticalSpec};

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "arrolio-vertical-fonts-{}-{name}",
        std::process::id()
    ))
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

fn coverage(glyphs: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, glyphs.len() as u16);
    for &glyph in glyphs {
        push_u16(&mut out, glyph);
    }
    out
}

fn single_delta(glyphs: &[u16], delta: i16) -> Vec<u8> {
    let cov = coverage(glyphs);
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, 6);
    push_i16(&mut out, delta);
    out.extend_from_slice(&cov);
    out
}

fn single_array(glyphs: &[u16], substitutes: &[u16]) -> Vec<u8> {
    assert_eq!(glyphs.len(), substitutes.len());
    let cov = coverage(glyphs);
    let header = 6 + 2 * substitutes.len();
    let mut out = Vec::new();
    push_u16(&mut out, 2);
    push_u16(&mut out, header as u16);
    push_u16(&mut out, substitutes.len() as u16);
    for &substitute in substitutes {
        push_u16(&mut out, substitute);
    }
    out.extend_from_slice(&cov);
    out
}

fn extension_wrapped(subtable: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    push_u16(&mut out, 1);
    push_u16(&mut out, 1);
    push_u32(&mut out, 8);
    out.extend_from_slice(&subtable);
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

fn build_gsub(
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

#[test]
fn gsub_parses_single_subst_delta_and_array_formats() {
    let gsub = build_gsub(
        &[FeatureDef {
            tag: "vert",
            lookups: &[0, 1],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[
            lookup_table(1, &[single_delta(&[2, 3], 10)]),
            lookup_table(1, &[single_array(&[4, 5], &[24, 25])]),
        ],
    );
    let substitutions = VerticalSubstitutions::from_gsub_table(&gsub);
    assert_eq!(substitutions.feature(), Some("vert"));
    assert_eq!(
        substitutions.substitutions(),
        &BTreeMap::from([(2, 12), (3, 13), (4, 24), (5, 25)])
    );
    assert_eq!(substitutions.substitute(2), 12);
    assert_eq!(substitutions.substitute(5), 25);
    assert_eq!(substitutions.substitute(9), 9);
}

#[test]
fn gsub_prefers_vrt2_over_vert_and_falls_back_to_vert() {
    let both = build_gsub(
        &[
            FeatureDef {
                tag: "vert",
                lookups: &[0],
            },
            FeatureDef {
                tag: "vrt2",
                lookups: &[1],
            },
        ],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0, 1],
        }],
        &[
            lookup_table(1, &[single_delta(&[2], 10)]),
            lookup_table(1, &[single_array(&[2], &[22])]),
        ],
    );
    let substitutions = VerticalSubstitutions::from_gsub_table(&both);
    assert_eq!(substitutions.feature(), Some("vrt2"));
    assert_eq!(substitutions.substitute(2), 22);

    let vert_only = build_gsub(
        &[FeatureDef {
            tag: "vert",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[lookup_table(1, &[single_delta(&[2], 10)])],
    );
    let substitutions = VerticalSubstitutions::from_gsub_table(&vert_only);
    assert_eq!(substitutions.feature(), Some("vert"));
    assert_eq!(substitutions.substitute(2), 12);
}

#[test]
fn gsub_selects_first_script_with_feature_and_falls_back_to_dflt() {
    // First script's LangSys references only `locl`; the second script
    // references `vert`, so the second script supplies the mapping.
    let first_with_feature = build_gsub(
        &[
            FeatureDef {
                tag: "locl",
                lookups: &[],
            },
            FeatureDef {
                tag: "vert",
                lookups: &[0],
            },
        ],
        &[
            ScriptDef {
                tag: "latn",
                default_features: &[0],
            },
            ScriptDef {
                tag: "hani",
                default_features: &[1],
            },
        ],
        &[lookup_table(1, &[single_delta(&[2], 10)])],
    );
    assert_eq!(
        VerticalSubstitutions::from_gsub_table(&first_with_feature).substitute(2),
        12
    );

    // Two scripts expose `vrt2`; the first script in ScriptList order
    // wins.
    let first_script_wins = build_gsub(
        &[
            FeatureDef {
                tag: "vrt2",
                lookups: &[0],
            },
            FeatureDef {
                tag: "vrt2",
                lookups: &[1],
            },
        ],
        &[
            ScriptDef {
                tag: "latn",
                default_features: &[0],
            },
            ScriptDef {
                tag: "hani",
                default_features: &[1],
            },
        ],
        &[
            lookup_table(1, &[single_array(&[2], &[22])]),
            lookup_table(1, &[single_array(&[2], &[33])]),
        ],
    );
    assert_eq!(
        VerticalSubstitutions::from_gsub_table(&first_script_wins).substitute(2),
        22
    );

    // No non-DFLT script exposes the feature: DFLT is the fallback.
    let dflt_fallback = build_gsub(
        &[
            FeatureDef {
                tag: "locl",
                lookups: &[],
            },
            FeatureDef {
                tag: "vert",
                lookups: &[0],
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
        &[lookup_table(1, &[single_delta(&[2], 10)])],
    );
    assert_eq!(
        VerticalSubstitutions::from_gsub_table(&dflt_fallback).substitute(2),
        12
    );
}

#[test]
fn gsub_extension_lookup_and_chained_lookups_compose() {
    let lookups = vec![
        lookup_table(7, &[extension_wrapped(single_delta(&[10], 10))]),
        lookup_table(1, &[single_array(&[20], &[30])]),
    ];
    let gsub = build_gsub(
        &[FeatureDef {
            tag: "vrt2",
            lookups: &[0, 1],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &lookups,
    );
    let substitutions = VerticalSubstitutions::from_gsub_table(&gsub);
    assert_eq!(substitutions.substitute(10), 30);
    assert_eq!(substitutions.substitute(20), 30);
    assert_eq!(substitutions.substitute(99), 99);
    assert!(VerticalSubstitutions::from_gsub_table(&[]).is_empty());
}

#[derive(Default)]
struct OutlineCounter {
    segments: usize,
}

impl ttf_parser::OutlineBuilder for OutlineCounter {
    fn move_to(&mut self, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn line_to(&mut self, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn quad_to(&mut self, _x1: f32, _y1: f32, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn curve_to(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn close(&mut self) {
        self.segments += 1;
    }
}

#[test]
fn embedder_and_encoder_apply_vertical_substitution_and_subset_includes_it() {
    // Glyphs 2 ('A') and 3 ('B') map to the extra glyphs 7 and 8.
    let gsub = build_gsub(
        &[FeatureDef {
            tag: "vrt2",
            lookups: &[0],
        }],
        &[ScriptDef {
            tag: "DFLT",
            default_features: &[0],
        }],
        &[lookup_table(1, &[single_delta(&[2, 3], 5)])],
    );
    let spec = FontSpec {
        number_of_h_metrics: 9,
        extra_glyphs: 2,
        gsub: Some(&gsub),
        ..FontSpec::default()
    };
    let dir = temp_path("embed-vertical-gsub");
    let path = dir.join("TestFont.ttf");
    write_font(&path, &build_font(&spec));
    let mut embedder = Embedder::new(&path, Some("VerticalGSUB")).expect("embedder loads");

    assert_eq!(embedder.vertical_substitutions().feature(), Some("vrt2"));
    assert_eq!(embedder.vertical_glyph_id(2), 7);
    assert_eq!(embedder.vertical_glyph_id(3), 8);
    assert_eq!(embedder.vertical_glyph_id(99), 99);
    assert_eq!(embedder.vertical_glyph_id_for_codepoint(u32::from('A')), 7);

    {
        let horizontal = TextEncoder::new(&embedder);
        assert!(!horizontal.vertical());
        assert_eq!(horizontal.encode("AB"), vec![0x00, 0x02, 0x00, 0x03]);
        let vertical = TextEncoder::with_vertical(&embedder, true);
        assert!(vertical.vertical());
        assert_eq!(vertical.encode("AB"), vec![0x00, 0x07, 0x00, 0x08]);
        assert_eq!(
            horizontal.encode_vertical("AB"),
            vec![0x00, 0x07, 0x00, 0x08]
        );
    }

    let embedded = embedder
        .embed_with_variations_and_vertical(&[u32::from('A')], &[], true)
        .expect("font embeds");
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2), (7, 7)])
    );
    assert_eq!(embedded.subset_gid_to_cp.get(&7), Some(&0x0041));
    assert_eq!(embedded.widths.get(&7), Some(&650));
    assert!(String::from_utf8(embedded.to_unicode.clone())
        .expect("CMap is UTF-8")
        .contains("<0007> <0041>"));
    assert_eq!(
        embedded.vertical_substitutions,
        BTreeMap::from([(2, 7), (3, 8)])
    );

    let face = ttf_parser::Face::parse(&embedded.subset_bytes, 0).expect("subset parses");
    assert_eq!(face.number_of_glyphs(), 9);
    let mut builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(7), &mut builder)
        .is_some());
    assert!(builder.segments > 0);
    builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(3), &mut builder)
        .is_none());
    assert_eq!(builder.segments, 0);

    assert_eq!(
        embedder.subset_vertical_gid_for_codepoint(u32::from('A')),
        7
    );
    let vertical = TextEncoder::with_vertical(&embedder, true);
    assert_eq!(vertical.encode("A"), vec![0x00, 0x07]);

    // Vertical retention is opt-in: a plain embed keeps only the base
    // glyph, and the vertical encoder then still substitutes (the
    // substituted glyph is simply absent from that subset).
    let mut plain = Embedder::new(&path, Some("VerticalGSUB")).expect("embedder loads");
    let plain_embedded = plain.embed(&[u32::from('A')]).expect("font embeds");
    assert_eq!(
        plain_embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2)])
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn vertical_layout_uses_vertical_advances_for_upright_and_laid_out_digits_as_tcy() {
    // Unknown font: upright vertical advance is the em (10pt), rotated
    // horizontal advance is 0.5em (5pt).
    let measurer = GlyphMeasurer::new("Test-CJK");
    let runs = vec![ParagraphRun::plain("漢abc字", 10.0)];

    let mixed = layout_vertical_with(
        &runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions::default(),
    );
    assert_eq!(mixed.columns.len(), 1);
    let mixed_column = &mixed.columns[0];
    let mixed_text: String = mixed_column
        .line
        .placed_runs
        .iter()
        .map(|placed| placed.run.text.as_str())
        .collect();
    assert_eq!(mixed_text, "漢abc字");
    // 漢 10 + a/b/c 5 each + 字 10 = 35, not 5pt per upright glyph.
    assert!((mixed_column.line.width - 35.0).abs() < 1e-9);

    // Knuth-Plass keeps upright and rotated runs separate and measures
    // them on the same vertical axis.
    let knuth = layout_vertical_with(
        &runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::KnuthPlass,
        VerticalLayoutOptions::default(),
    );
    let knuth_column = &knuth.columns[0];
    let knuth_pieces: Vec<(&str, Option<arrolio::psm::Orientation>)> = knuth_column
        .line
        .placed_runs
        .iter()
        .map(|placed| (placed.run.text.as_str(), placed.run.vertical_orientation))
        .collect();
    assert_eq!(
        knuth_pieces,
        vec![
            ("漢", Some(arrolio::psm::Orientation::Upright)),
            ("abc", Some(arrolio::psm::Orientation::Rotated)),
            ("字", Some(arrolio::psm::Orientation::Upright)),
        ]
    );
    assert!((knuth_column.line.width - 35.0).abs() < 1e-9);

    let tcy_runs = vec![ParagraphRun::plain("漢123字", 10.0)];
    let combined = layout_vertical_with(
        &tcy_runs,
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions {
            text_orientation: TextOrientation::Mixed,
            combine_upright: Some(TextCombineUpright::All),
            text_autospace: false,
        },
    );
    let combined_column = &combined.columns[0];
    let pieces: Vec<(&str, Option<arrolio::psm::Orientation>, bool)> = combined_column
        .line
        .placed_runs
        .iter()
        .map(|placed| {
            (
                placed.run.text.as_str(),
                placed.run.vertical_orientation,
                placed.run.tate_chu_yoko,
            )
        })
        .collect();
    assert_eq!(
        pieces,
        vec![
            ("漢", Some(arrolio::psm::Orientation::Upright), false),
            ("123", Some(arrolio::psm::Orientation::Upright), true),
            ("字", Some(arrolio::psm::Orientation::Upright), false),
        ]
    );
    // 漢 10 + tcy cell 10 + 字 10 = 30 (digits alone would be 3 × 5 = 15).
    assert!((combined_column.line.width - 30.0).abs() < 1e-9);
    assert_eq!(tcy_cell_advance(10.0), 10.0);
}

#[test]
fn vertical_layout_reads_vmtx_for_upright_glyphs_and_horizontal_width_for_rotated() {
    // Glyph 2 ('A') has horizontal advance 600 but vertical advance 950
    // (vmtx); at 10pt upright it advances 9.5pt, rotated 6pt.
    let spec = FontSpec {
        vertical: Some(VerticalSpec {
            ascender: 880,
            descender: -120,
            line_gap: 0,
            number_of_v_metrics: 7,
            advances: &[500, 250, 950, 700, 550, 300, 600],
            vorg_default_y: None,
            vorg_origins: &[],
        }),
        ..FontSpec::default()
    };
    let dir = temp_path("layout-vmtx");
    let path = dir.join("VerticalMetrics.ttf");
    write_font(&path, &build_font(&spec));
    Registry::register_ttf("LayoutVerticalMetrics", path.to_string_lossy().as_ref());
    let measurer = GlyphMeasurer::new("LayoutVerticalMetrics");
    assert!((measurer.vertical_advance('A', 10.0) - 9.5).abs() < 1e-9);
    assert!((measurer.advance_width('A', 10.0) - 6.0).abs() < 1e-9);

    let run = ParagraphRun::plain("AA", 10.0);
    let upright = layout_vertical_with(
        std::slice::from_ref(&run),
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions {
            text_orientation: TextOrientation::Upright,
            combine_upright: None,
            text_autospace: false,
        },
    );
    assert!((upright.columns[0].line.width - 19.0).abs() < 1e-9);

    let rotated = layout_vertical_with(
        std::slice::from_ref(&run),
        &measurer,
        WritingMode::TbRl,
        100.0,
        12.0,
        Alignment::Left,
        LineBreak::Greedy,
        VerticalLayoutOptions {
            text_orientation: TextOrientation::Mixed,
            combine_upright: None,
            text_autospace: false,
        },
    );
    assert!((rotated.columns[0].line.width - 12.0).abs() < 1e-9);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn segment_runs_with_treats_text_orientation_overrides_and_combine_digits() {
    let run = ParagraphRun::plain("漢12a字", 10.0);
    let pieces = segment_runs_with(
        std::slice::from_ref(&run),
        TextOrientation::Mixed,
        Some(TextCombineUpright::All),
    );
    let keys: Vec<(&str, arrolio::psm::Orientation, bool)> = pieces
        .iter()
        .map(|piece| {
            (
                piece.run.text.as_str(),
                piece.orientation,
                piece.tate_chu_yoko,
            )
        })
        .collect();
    // Under `all`, "12a" forms one combined group.
    assert_eq!(
        keys,
        vec![
            ("漢", arrolio::psm::Orientation::Upright, false),
            ("12a", arrolio::psm::Orientation::Upright, true),
            ("字", arrolio::psm::Orientation::Upright, false),
        ]
    );

    let digits_only = ParagraphRun::plain("12ab", 10.0);
    let pieces = segment_runs_with(
        std::slice::from_ref(&digits_only),
        TextOrientation::Mixed,
        Some(TextCombineUpright::Digits(2)),
    );
    let keys: Vec<(&str, arrolio::psm::Orientation, bool)> = pieces
        .iter()
        .map(|piece| {
            (
                piece.run.text.as_str(),
                piece.orientation,
                piece.tate_chu_yoko,
            )
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("12", arrolio::psm::Orientation::Upright, true),
            ("ab", arrolio::psm::Orientation::Rotated, false),
        ]
    );

    let latin = ParagraphRun::plain("abc漢", 10.0);
    let upright = segment_runs_with(std::slice::from_ref(&latin), TextOrientation::Upright, None);
    assert_eq!(
        upright
            .iter()
            .map(|piece| (piece.run.text.as_str(), piece.orientation))
            .collect::<Vec<_>>(),
        vec![("abc漢", arrolio::psm::Orientation::Upright)]
    );
    let sideways = segment_runs_with(
        std::slice::from_ref(&latin),
        TextOrientation::Sideways,
        None,
    );
    assert_eq!(
        sideways
            .iter()
            .map(|piece| (piece.run.text.as_str(), piece.orientation))
            .collect::<Vec<_>>(),
        vec![("abc漢", arrolio::psm::Orientation::Rotated)]
    );
    assert_eq!(
        TextOrientation::from_name("sideways-right"),
        Some(TextOrientation::Sideways)
    );
    assert_eq!(
        TextOrientation::from_name("mixed"),
        Some(TextOrientation::Mixed)
    );
    assert_eq!(TextOrientation::from_name("bogus"), None);
    assert_eq!(
        TextCombineUpright::from_name("digits 2"),
        Some(TextCombineUpright::Digits(2))
    );
    assert_eq!(TextCombineUpright::from_name("none"), None);
}
