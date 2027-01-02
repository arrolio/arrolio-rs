//! Integration tests for the font subsystem: TrueType metrics and the
//! metrics registry (Ruby `TrueTypeMetrics` / `FontMetrics::Registry`),
//! `FontScanner`, and `Font::Embedder` / `Font::TextEncoder`, exercised
//! on a synthetic TrueType font built in-process.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arrolio::error::ModelError;
use arrolio::font_embed::{Embedder, TextEncoder, VerticalMetrics};
use arrolio::font_scanner::{default_directories, read_font_info, read_font_infos, FontScanner};
use arrolio::fontmetrics::{standard_metrics, GlyphMeasurer, Metrics, Registry, TrueTypeMetrics};

mod common;

use common::font::{build_font, write_font, FontSpec, VariationSpec, VerticalSpec};

/// Serialises tests that read or mutate the process-global metrics
/// registry so they never observe another test's temporary registrations.
static REGISTRY_LOCK: Mutex<()> = Mutex::new(());

fn lock_registry() -> std::sync::MutexGuard<'static, ()> {
    REGISTRY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "arrolio-font-subsystem-{}-{name}",
        std::process::id()
    ))
}

fn fixture_embedder(name: &str, spec: &FontSpec<'_>) -> (PathBuf, PathBuf) {
    let dir = temp_path(name);
    let path = dir.join("TestFont.ttf");
    write_font(&path, &build_font(spec));
    (dir, path)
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
fn true_type_metrics_reads_head_hhea_hmtx_cmap_and_os2() {
    let font = build_font(&FontSpec::default());
    let metrics = TrueTypeMetrics::from_bytes("TestMetrics", &font).expect("fixture parses");
    assert_eq!(metrics.font_name(), "TestMetrics");
    assert_eq!(metrics.units_per_em(), 1000.0);
    assert_eq!(metrics.advance_width(' '), 250.0);
    assert_eq!(metrics.advance_width('\u{00A0}'), 250.0);
    assert_eq!(metrics.advance_width('A'), 600.0);
    assert_eq!(metrics.advance_width('B'), 700.0);
    assert_eq!(metrics.advance_width('a'), 550.0);
    assert_eq!(metrics.advance_width('\u{00C1}'), 600.0);
    assert_eq!(metrics.advance_width('\u{0301}'), 300.0);
    assert_eq!(metrics.advance_width('Z'), 0.0);

    assert!((metrics.width_of_string("AB", 10.0) - 13.0).abs() < 1e-9);
    assert!((metrics.width_of_string("A", 12.0) - 7.2).abs() < 1e-9);
    assert!((metrics.ascender(12.0) - 9.6).abs() < 1e-9);
    assert!((metrics.descender(12.0) + 2.4).abs() < 1e-9);
    assert!((metrics.cap_height(12.0) - 8.4).abs() < 1e-9);
    assert!((metrics.line_height(12.0, 1.5) - 18.0).abs() < 1e-9);

    let spec = FontSpec {
        cap_height: 600,
        ..FontSpec::default()
    };
    let custom = TrueTypeMetrics::from_bytes("Custom", &build_font(&spec)).expect("fixture parses");
    assert!((custom.cap_height(10.0) - 6.0).abs() < 1e-9);
}

#[test]
fn true_type_metrics_scales_by_units_per_em_and_handles_short_hmtx() {
    let spec = FontSpec {
        units_per_em: 2048,
        ..FontSpec::default()
    };
    let metrics =
        TrueTypeMetrics::from_bytes("Scaled", &build_font(&spec)).expect("fixture parses");
    assert_eq!(metrics.units_per_em(), 2048.0);
    assert_eq!(metrics.advance_width('A'), 600.0);
    assert!((metrics.width_of_string("A", 10.0) - 600.0 * 10.0 / 2048.0).abs() < 1e-9);
    assert!((metrics.ascender(10.0) - 800.0 * 10.0 / 2048.0).abs() < 1e-9);
    assert!((metrics.descender(10.0) + 200.0 * 10.0 / 2048.0).abs() < 1e-9);
    assert!((metrics.cap_height(10.0) - 700.0 * 10.0 / 2048.0).abs() < 1e-9);
    assert!((metrics.line_height(10.0, 1.2) - 12.0).abs() < 1e-9);

    let short = FontSpec {
        number_of_h_metrics: 3,
        ..FontSpec::default()
    };
    let metrics =
        TrueTypeMetrics::from_bytes("Short", &build_font(&short)).expect("fixture parses");
    assert_eq!(metrics.advance_width('A'), 600.0); // gid 2 metric
    assert_eq!(metrics.advance_width('B'), 600.0); // gid 3 inherits the last advance
    assert_eq!(metrics.advance_width('a'), 600.0);
    assert_eq!(metrics.advance_width('\u{00C1}'), 600.0);
}

#[test]
fn true_type_metrics_loads_from_file_and_rejects_invalid_bytes() {
    let path = temp_path("metrics-file.ttf");
    write_font(&path, &build_font(&FontSpec::default()));
    let metrics = TrueTypeMetrics::from_file("FromFile", &path).expect("file loads");
    assert_eq!(metrics.advance_width('A'), 600.0);
    assert!((metrics.width_of_string("A", 10.0) - 6.0).abs() < 1e-9);
    let _ = fs::remove_file(&path);
    assert!(TrueTypeMetrics::from_file("Missing", &path).is_err());
    assert!(TrueTypeMetrics::from_bytes("Bad", b"not a font").is_err());
}

#[test]
fn registry_prefers_registered_ttf_and_handles_strict_missing_fonts() {
    let _guard = lock_registry();
    Registry::reset();
    let dir = temp_path("registry");
    let font_path = dir.join("TestFont.ttf");
    write_font(&font_path, &build_font(&FontSpec::default()));
    let font_path = font_path.to_string_lossy().into_owned();

    assert!(Registry::known("Times-Roman"));
    assert!(matches!(
        Registry::get("Times-Roman"),
        Some(Metrics::Afm(_))
    ));
    assert!(!Registry::known("Unknown-Font-For-Registry"));
    assert!(Registry::get("Unknown-Font-For-Registry").is_none());

    Registry::register_ttf("Test Metric Font", &font_path);
    assert_eq!(
        Registry::ttf_paths().get("Test Metric Font"),
        Some(&font_path)
    );
    match Registry::get("Test Metric Font") {
        Some(Metrics::TrueType(metrics)) => assert_eq!(metrics.advance_width('A'), 600.0),
        other => panic!("expected TrueType metrics, got {other:?}"),
    }
    let measurer = GlyphMeasurer::new("Test Metric Font");
    assert!(measurer.available());
    assert!((measurer.advance_width('A', 10.0) - 6.0).abs() < 1e-9);
    assert!((measurer.width_of_string("AB", 10.0) - 13.0).abs() < 1e-9);
    assert!((measurer.ascender(10.0) - 8.0).abs() < 1e-9);
    assert!((measurer.descender(10.0) + 2.0).abs() < 1e-9);
    assert!((measurer.cap_height(10.0) - 7.0).abs() < 1e-9);
    // TrueType line_height is font_size * line_spacing, not ascender-derived.
    assert!((measurer.line_height(10.0, 1.5) - 15.0).abs() < 1e-9);
    assert!((measurer.space_width(10.0) - 2.5).abs() < 1e-9);

    // Ruby width_of_string(font_name:) override.
    let mixed = GlyphMeasurer::new("Times-Roman");
    assert!(
        (mixed.width_of_string_with_font("A", 10.0, Some("Test Metric Font")) - 6.0).abs() < 1e-9
    );
    assert!((mixed.width_of_string_with_font("A", 10.0, None) - 7.22).abs() < 1e-9);
    let run = mixed.width_of_run_with_font("A A", 10.0, 2.0, 3.0, Some("Test Metric Font"));
    // base 6 + 2.5 + 6 = 14.5; 2 extra chars spacing 2 each; one word 3.
    assert!((run - 21.5).abs() < 1e-9);

    // A registered TTF wins even for a standard-14 name.
    Registry::register_ttf("Times-Roman", &font_path);
    let ttf_times = GlyphMeasurer::new("Times-Roman");
    assert!((ttf_times.width_of_string("A", 10.0) - 6.0).abs() < 1e-9);
    Registry::reset();
    assert!(Registry::ttf_paths().is_empty());
    let afm_times = GlyphMeasurer::new("Times-Roman");
    assert!((afm_times.width_of_string("A", 10.0) - 7.22).abs() < 1e-9);

    // Missing file registered for a standard-14 name falls back to AFM.
    Registry::register_ttf("Helvetica", "/does/not/exist-arrolio.ttf");
    assert!(matches!(Registry::get("Helvetica"), Some(Metrics::Afm(_))));
    Registry::reset();

    // register_ttf_all strict mode reports all missing files.
    let mut paths = BTreeMap::new();
    paths.insert("Present Font".to_string(), font_path.clone());
    paths.insert(
        "Missing Font".to_string(),
        "/does/not/exist-arrolio.ttf".to_string(),
    );
    let error = Registry::register_ttf_all(&paths, true).expect_err("strict mode fails");
    match error {
        ModelError::Render {
            message,
            missing_fonts,
        } => {
            assert_eq!(
                message,
                "strict mode: missing required font files: Missing Font=/does/not/exist-arrolio.ttf"
            );
            assert_eq!(
                missing_fonts,
                vec![(
                    "Missing Font".to_string(),
                    "/does/not/exist-arrolio.ttf".to_string()
                )]
            );
        }
        other => panic!("expected Render error, got {other}"),
    }
    // The valid entry is still registered even though strict mode failed.
    assert!(Registry::known("Present Font"));
    let mut lenient = BTreeMap::new();
    lenient.insert(
        "Missing Lenient".to_string(),
        "/does/not/exist-lenient.ttf".to_string(),
    );
    assert!(Registry::register_ttf_all(&lenient, false).is_ok());
    assert!(Registry::get("Missing Lenient").is_none());
    Registry::reset();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn font_scanner_indexes_families_and_resolves_lazily() {
    let root = temp_path("scanner");
    let dir_one = root.join("dir-one");
    let dir_two = root.join("dir-two");
    let lowercase = dir_one.join("fonts").join("TestFont.ttf");
    write_font(&lowercase, &build_font(&FontSpec::default()));
    let upper = dir_one.join("nested").join("Upper.TTF");
    write_font(
        &upper,
        &build_font(&FontSpec {
            family: "Bold Family",
            subfamily: "Negreta",
            weight_class: 700,
            fs_selection: 32,
            ..FontSpec::default()
        }),
    );
    let both = dir_one.join("Both.ttf");
    write_font(
        &both,
        &build_font(&FontSpec {
            family: "Both Family",
            weight_class: 800,
            fs_selection: 33,
            ..FontSpec::default()
        }),
    );
    // Lowercase `.ttf` files are scanned before `.TTF` files in one dir.
    let lower_dup = dir_one.join("z.ttf");
    write_font(
        &lower_dup,
        &build_font(&FontSpec {
            family: "Dup Family",
            ..FontSpec::default()
        }),
    );
    let upper_dup = dir_one.join("a.TTF");
    write_font(
        &upper_dup,
        &build_font(&FontSpec {
            family: "Dup Family",
            ..FontSpec::default()
        }),
    );
    let other = dir_two.join("Other.ttf");
    write_font(
        &other,
        &build_font(&FontSpec {
            family: "Other Family",
            ..FontSpec::default()
        }),
    );

    let mut scanner = FontScanner::new(vec![dir_one.clone(), dir_two.clone()]);
    assert!(scanner.index().is_none());
    assert_eq!(scanner.directories().len(), 2);
    assert_eq!(scanner.directories()[0], dir_one);
    assert_eq!(scanner.directories()[1], dir_two);

    let expected_lower = lowercase.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Test Family").as_deref(),
        Some(expected_lower.as_str())
    );
    assert!(scanner.index().is_some());
    assert_eq!(
        scanner.resolve("Test Family Regular").as_deref(),
        Some(expected_lower.as_str())
    );
    assert_eq!(
        scanner.resolve("TestFamily-Regular").as_deref(),
        Some(expected_lower.as_str())
    );
    assert_eq!(
        scanner.resolve("Test Family Typo").as_deref(),
        Some(expected_lower.as_str())
    );
    // Platform 0 name records are ignored in favour of platform 3.
    assert_eq!(scanner.resolve("Wrong Family"), None);

    let expected_upper = upper.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Bold Family").as_deref(),
        Some(expected_upper.as_str())
    );
    assert_eq!(
        scanner.resolve("Bold Family Negreta").as_deref(),
        Some(expected_upper.as_str())
    );
    assert_eq!(
        scanner.resolve("Bold Family Bold").as_deref(),
        Some(expected_upper.as_str())
    );
    assert_eq!(
        scanner.resolve("BoldFamily-Negreta").as_deref(),
        Some(expected_upper.as_str())
    );
    assert_eq!(
        scanner.resolve("Bold Family Typo").as_deref(),
        Some(expected_upper.as_str())
    );

    let expected_both = both.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Both Family Bold Italic").as_deref(),
        Some(expected_both.as_str())
    );

    let expected_dup = lower_dup.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Dup Family").as_deref(),
        Some(expected_dup.as_str())
    );

    let expected_other = other.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Other Family").as_deref(),
        Some(expected_other.as_str())
    );
    assert_eq!(scanner.resolve("Missing Family"), None);

    let built = scanner.build_index();
    assert_eq!(
        built.get("Test Family").map(String::as_str),
        Some(expected_lower.as_str())
    );

    let info = read_font_info(&upper).expect("valid font info");
    assert_eq!(info.family.as_deref(), Some("Bold Family"));
    assert_eq!(info.weight, Some(700));
    assert_eq!(info.style_suffix.as_deref(), Some("Bold"));
    assert_eq!(
        info.names,
        vec![
            "Bold Family".to_string(),
            "Bold Family Negreta".to_string(),
            "BoldFamily-Negreta".to_string(),
            "Bold Family Typo".to_string(),
        ]
    );
    let _ = fs::remove_dir_all(&root);
}

/// Combines standalone TrueType fonts into a TrueType Collection with a
/// shared table area and one table directory per face, rewriting table
/// offsets to TTC-absolute positions.
fn build_ttc(fonts: &[Vec<u8>]) -> Vec<u8> {
    let header_len = 12 + 4 * fonts.len();
    let dirs: Vec<Vec<u8>> = fonts
        .iter()
        .map(|font| {
            let num_tables = u16::from_be_bytes([font[4], font[5]]) as usize;
            font[..12 + num_tables * 16].to_vec()
        })
        .collect();
    let dirs_total: usize = dirs.iter().map(Vec::len).sum();
    let data_start = (header_len + dirs_total + 3) & !3;
    let mut face_offsets = Vec::with_capacity(fonts.len());
    let mut cursor = header_len;
    for dir in &dirs {
        face_offsets.push(cursor as u32);
        cursor += dir.len();
    }
    let mut header = Vec::with_capacity(12 + 4 * fonts.len());
    header.extend_from_slice(b"ttcf");
    header.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    header.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
    for offset in &face_offsets {
        header.extend_from_slice(&offset.to_be_bytes());
    }
    let mut out = header;
    let mut data = vec![0u8; data_start - header_len - dirs_total];
    let mut data_cursor = data_start;
    for (font, dir) in fonts.iter().zip(dirs.iter()) {
        let mut rewritten = dir.clone();
        let num_tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        for index in 0..num_tables {
            let record = 12 + index * 16;
            let old_offset = u32::from_be_bytes([
                font[record + 8],
                font[record + 9],
                font[record + 10],
                font[record + 11],
            ]) as usize;
            let length = u32::from_be_bytes([
                font[record + 12],
                font[record + 13],
                font[record + 14],
                font[record + 15],
            ]) as usize;
            let aligned = (data_cursor + 3) & !3;
            data.resize(data.len() + (aligned - data_cursor), 0);
            data_cursor = aligned;
            let absolute = data_cursor as u32;
            rewritten[record + 8..record + 12].copy_from_slice(&absolute.to_be_bytes());
            data.extend_from_slice(&font[old_offset..old_offset + length]);
            data_cursor += length;
        }
        out.extend_from_slice(&rewritten);
    }
    out.resize(data_start, 0);
    out.extend_from_slice(&data);
    out
}

#[test]
fn font_scanner_and_metrics_read_ttc_faces() {
    let root = temp_path("ttc-scanner");
    let path = root.join("Collection.ttc");
    let regular = build_font(&FontSpec::default());
    let math = build_font(&FontSpec {
        family: "Collection Math",
        units_per_em: 2000,
        ..FontSpec::default()
    });
    let collection = build_ttc(&[regular, math]);
    // The TTC fixture parses as a collection with two faces.
    fs::create_dir_all(&root).expect("create fixture dir");
    fs::write(&path, &collection).expect("write ttc");
    let infos = read_font_infos(&path);
    assert_eq!(infos.len(), 2);
    assert_eq!(infos[0].family.as_deref(), Some("Test Family"));
    assert_eq!(infos[1].family.as_deref(), Some("Collection Math"));

    let mut scanner = FontScanner::new(vec![root.clone()]);
    let expected = path.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Test Family").as_deref(),
        Some(expected.as_str())
    );
    assert_eq!(
        scanner.resolve("Collection Math").as_deref(),
        Some(expected.as_str())
    );
    let math_metrics =
        TrueTypeMetrics::from_file("Collection Math", &path).expect("math face parses");
    assert_eq!(math_metrics.units_per_em(), 2000.0);
    let regular_metrics =
        TrueTypeMetrics::from_file("Test Family", &path).expect("regular face parses");
    assert_eq!(regular_metrics.units_per_em(), 1000.0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn font_scanner_ignores_invalid_fonts_missing_dirs_and_defaults() {
    let root = temp_path("scanner-invalid");
    let valid_dir = root.join("valid");
    let valid = valid_dir.join("Good.ttf");
    write_font(
        &valid,
        &build_font(&FontSpec {
            family: "Good Family",
            ..FontSpec::default()
        }),
    );
    let broken = valid_dir.join("Broken.ttf");
    write_font(&broken, b"not a font");
    let missing_dir = root.join("missing");
    let mut scanner = FontScanner::new(vec![missing_dir, valid_dir]);
    let good = valid.to_string_lossy().into_owned();
    assert_eq!(
        scanner.resolve("Good Family").as_deref(),
        Some(good.as_str())
    );
    assert_eq!(scanner.resolve("Broken"), None);
    assert!(read_font_info(&broken).is_none());

    let defaults = default_directories();
    assert!(defaults.contains(&PathBuf::from("/Library/Fonts")));
    assert!(defaults.contains(&PathBuf::from("/System/Library/Fonts")));
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        assert!(defaults.contains(&home.join(".fontist").join("fonts")));
        assert!(defaults.contains(&home.join("Library").join("Fonts")));
        assert_eq!(defaults.len(), 4);
    }
    let default_scanner = FontScanner::default();
    assert_eq!(default_scanner.directories(), defaults.as_slice());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn embedder_reads_cmap_and_text_encoder_emits_glyph_ids() {
    let (dir, path) = fixture_embedder("embed-basic", &FontSpec::default());
    let embedder = Embedder::new(&path, Some("TestFamily")).expect("embedder loads");
    assert_eq!(embedder.font_path(), path.as_path());
    assert_eq!(embedder.base_font_name(), "TestFamily");
    assert_eq!(embedder.units_per_em(), 1000);
    assert_eq!(embedder.font_bbox(), [0, -200, 700, 800]);
    assert_eq!(embedder.ascent(), 800);
    assert_eq!(embedder.descent(), -200);
    assert_eq!(embedder.cap_height(), 700);
    assert_eq!(embedder.glyph_id_for_codepoint(u32::from('A')), 2);
    assert_eq!(embedder.glyph_id_for_codepoint(u32::from(' ')), 1);
    assert_eq!(embedder.glyph_id_for_codepoint(0x00A0), 1);
    assert_eq!(embedder.glyph_id_for_codepoint(0x00C1), 6);
    assert_eq!(embedder.glyph_id_for_codepoint(u32::from('Z')), 0);
    assert_eq!(embedder.subset_gid_for_codepoint(u32::from('A')), 2);
    assert_eq!(embedder.subset_gid_for_codepoint(u32::from('Z')), 0);

    let encoder = TextEncoder::new(&embedder);
    assert_eq!(encoder.embedder().base_font_name(), "TestFamily");
    assert_eq!(encoder.encode(" A"), vec![0x00, 0x01, 0x00, 0x02]);
    assert_eq!(encoder.encode("\u{00C1}Z"), vec![0x00, 0x06, 0x00, 0x00]);

    let default_name = Embedder::new(&path, None).expect("embedder loads");
    assert_eq!(default_name.base_font_name(), "TestFont");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embedder_sparse_subsets_keeps_used_outlines_and_builds_tounicode() {
    let (dir, path) = fixture_embedder("embed-subset", &FontSpec::default());
    let mut embedder = Embedder::new(&path, Some("TestFamily")).expect("embedder loads");
    let embedded = embedder.embed(&[0x00C1, 0x00A0]).expect("font embeds");

    // Requested: U+00C1 → gid 6 (composite A + acute), U+00A0 → gid 1.
    // Closure: 0, 1, 2, 5, 6.
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (1, 1), (2, 2), (5, 5), (6, 6)])
    );
    assert_eq!(
        embedded.subset_cp_to_gid,
        BTreeMap::<u32, u16>::from([
            (0x0020, 1),
            (0x0041, 2),
            (0x00A0, 1),
            (0x00C1, 6),
            (0x0301, 5),
        ])
    );
    // ASCII preference: space (U+0020) wins over NO-BREAK SPACE (U+00A0).
    assert_eq!(
        embedded.subset_gid_to_cp,
        BTreeMap::<u16, u32>::from([(1, 0x0020), (2, 0x0041), (5, 0x0301), (6, 0x00C1)])
    );
    assert_eq!(
        embedded.widths,
        BTreeMap::<u16, i64>::from([(1, 250), (2, 600), (5, 300), (6, 600)])
    );
    let runs = embedded.width_runs();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].start_gid, 1);
    assert_eq!(runs[0].widths, vec![250, 600]);
    assert_eq!(runs[1].start_gid, 5);
    assert_eq!(runs[1].widths, vec![300, 600]);

    let expected_cmap = concat!(
        "/CIDInit /ProcSet findresource begin\n",
        "12 dict begin\n",
        "begincmap\n",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n",
        "/CMapName /Adobe-Identity-UCS def\n",
        "/CMapType 2 def\n",
        "1 begincodespacerange\n",
        "<0000> <FFFF>\n",
        "endcodespacerange\n",
        "4 beginbfchar\n",
        "<0001> <0020>\n",
        "<0002> <0041>\n",
        "<0006> <00C1>\n",
        "<0005> <0301>\n",
        "endbfchar\n",
        "endcmap\n",
        "CMapName currentdict /CMap defineresource pop\n",
        "end\n",
        "end\n",
    );
    assert_eq!(
        String::from_utf8(embedded.to_unicode.clone()).expect("CMap is UTF-8"),
        expected_cmap
    );

    // The subset is parseable, keeps glyph ids and kept outlines.
    let face = ttf_parser::Face::parse(&embedded.subset_bytes, 0).expect("subset parses");
    assert_eq!(face.number_of_glyphs(), 7);
    assert_eq!(face.glyph_index('A'), Some(ttf_parser::GlyphId(2)));
    assert_eq!(face.glyph_index('\u{00C1}'), Some(ttf_parser::GlyphId(6)));
    assert_eq!(face.glyph_index('\u{0301}'), Some(ttf_parser::GlyphId(5)));
    assert_eq!(face.glyph_index('\u{00A0}'), Some(ttf_parser::GlyphId(1)));
    assert_eq!(face.glyph_index('B'), None);
    assert_eq!(face.glyph_index('a'), None);

    let mut builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(2), &mut builder)
        .is_some());
    assert!(builder.segments > 0);
    builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(6), &mut builder)
        .is_some());
    assert!(builder.segments > 0);
    builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(5), &mut builder)
        .is_some());
    builder = OutlineCounter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(3), &mut builder)
        .is_none());
    assert_eq!(builder.segments, 0);

    // After embed the subset cmap decides encoding: unrequested glyphs
    // map to 0.
    assert_eq!(embedder.subset_gid_for_codepoint(u32::from('A')), 2);
    assert_eq!(embedder.subset_gid_for_codepoint(u32::from('B')), 0);
    let encoder = TextEncoder::new(&embedder);
    assert_eq!(encoder.encode(" A"), vec![0x00, 0x01, 0x00, 0x02]);
    assert_eq!(encoder.encode("B"), vec![0x00, 0x00]);

    // The public subset() keeps gids and drops unused/composite outlines.
    let subset = embedder.subset(&[u32::from('A')]).expect("subset builds");
    assert_eq!(subset.gid_map, BTreeMap::<u16, u16>::from([(0, 0), (2, 2)]));
    let subset_face = ttf_parser::Face::parse(&subset.bytes, 0).expect("subset parses");
    assert_eq!(subset_face.glyph_index('A'), Some(ttf_parser::GlyphId(2)));
    assert_eq!(subset_face.glyph_index('\u{00C1}'), None);
    assert!(subset.bytes.len() < embedded.subset_bytes.len());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embedder_scales_descriptor_metrics_and_widths_by_units_per_em() {
    let spec = FontSpec {
        units_per_em: 2048,
        ..FontSpec::default()
    };
    let (dir, path) = fixture_embedder("embed-scaling", &spec);
    let mut embedder = Embedder::new(&path, Some("Scaled")).expect("embedder loads");
    assert_eq!(embedder.units_per_em(), 2048);
    // bbox uses float scaling truncated toward zero (Ruby Float#to_i).
    assert_eq!(embedder.font_bbox(), [0, -97, 341, 390]);
    // hhea metrics and widths use integer division floored (Ruby Integer#/).
    assert_eq!(embedder.ascent(), 390);
    assert_eq!(embedder.descent(), -98);
    assert_eq!(embedder.cap_height(), 341);
    let embedded = embedder.embed(&[u32::from('A')]).expect("font embeds");
    assert_eq!(embedded.widths.get(&2), Some(&292));
    assert_eq!(embedded.ascent, 390);
    assert_eq!(embedded.descent, -98);
    assert_eq!(embedded.cap_height, 341);
    assert_eq!(embedded.font_bbox, [0, -97, 341, 390]);
    assert_eq!(embedded.base_font_name, "Scaled");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn true_type_metrics_reads_vertical_metrics_and_falls_back() {
    let _guard = lock_registry();
    let advances = [1000u16, 500, 950, 1000, 850, 850, 850];
    let spec = FontSpec {
        vertical: Some(VerticalSpec {
            ascender: 880,
            descender: -120,
            line_gap: 0,
            number_of_v_metrics: 5,
            advances: &advances,
            vorg_default_y: None,
            vorg_origins: &[],
        }),
        ..FontSpec::default()
    };
    let metrics =
        TrueTypeMetrics::from_bytes("Vertical", &build_font(&spec)).expect("fixture parses");
    assert!((metrics.vertical_ascender(10.0) - 8.8).abs() < 1e-9);
    assert!((metrics.vertical_descender(10.0) + 1.2).abs() < 1e-9);
    assert!((metrics.vertical_height(10.0) - 10.0).abs() < 1e-9);
    assert!((metrics.vertical_advance(' ', 10.0) - 5.0).abs() < 1e-9);
    assert!((metrics.vertical_advance('A', 10.0) - 9.5).abs() < 1e-9);
    assert!((metrics.vertical_advance('a', 10.0) - 8.5).abs() < 1e-9);
    // Glyph ids beyond numberOfVMetrics inherit the last vmtx advance.
    assert!((metrics.vertical_advance('\u{00C1}', 10.0) - 8.5).abs() < 1e-9);
    assert_eq!(metrics.vertical_advance('Z', 10.0), 0.0);
    assert!((metrics.vertical_advance_by_gid(2, 10.0) - 9.5).abs() < 1e-9);
    assert!((metrics.vertical_advance_by_gid(6, 10.0) - 8.5).abs() < 1e-9);

    let metrics = Metrics::TrueType(Arc::new(metrics));
    assert!((metrics.vertical_ascender(10.0) - 8.8).abs() < 1e-9);
    assert!((metrics.vertical_descender(10.0) + 1.2).abs() < 1e-9);
    assert!((metrics.vertical_height(10.0) - 10.0).abs() < 1e-9);
    assert!((metrics.vertical_advance('A', 10.0) - 9.5).abs() < 1e-9);

    // Absent vhea/vmtx: horizontal ascender/descender and the em advance.
    let fallback = TrueTypeMetrics::from_bytes("Fallback", &build_font(&FontSpec::default()))
        .expect("fixture parses");
    assert!((fallback.vertical_ascender(10.0) - 8.0).abs() < 1e-9);
    assert!((fallback.vertical_descender(10.0) + 2.0).abs() < 1e-9);
    assert!((fallback.vertical_height(10.0) - 10.0).abs() < 1e-9);
    assert!((fallback.vertical_advance('A', 10.0) - 10.0).abs() < 1e-9);

    // AFM standard fonts fall back to horizontal metrics and em advance.
    let afm = Metrics::Afm(standard_metrics("Times-Roman").expect("standard font"));
    assert!((afm.vertical_ascender(10.0) - 6.83).abs() < 1e-9);
    assert!((afm.vertical_descender(10.0) + 2.17).abs() < 1e-9);
    assert!((afm.vertical_height(10.0) - 9.0).abs() < 1e-9);
    assert!((afm.vertical_advance('A', 10.0) - 10.0).abs() < 1e-9);

    let afm_measurer = GlyphMeasurer::new("Times-Roman");
    assert!((afm_measurer.vertical_ascender(10.0) - 6.83).abs() < 1e-9);
    assert!((afm_measurer.vertical_descender(10.0) + 2.17).abs() < 1e-9);
    assert!((afm_measurer.vertical_height(10.0) - 9.0).abs() < 1e-9);
    assert!((afm_measurer.vertical_advance('A', 10.0) - 10.0).abs() < 1e-9);
    let unknown = GlyphMeasurer::new("Unknown-Vertical-Font");
    assert!((unknown.vertical_ascender(10.0) - 8.0).abs() < 1e-9);
    assert!((unknown.vertical_descender(10.0) + 2.0).abs() < 1e-9);
    assert!((unknown.vertical_height(10.0) - 10.0).abs() < 1e-9);
    assert!((unknown.vertical_advance('A', 10.0) - 10.0).abs() < 1e-9);
}

#[test]
fn embedder_carries_vertical_metrics_vmtx_and_vorg() {
    let advances = [1000u16, 500, 950, 1000, 850, 850, 850];
    let origins = [(2u16, 880i16), (5, 850)];
    let spec = FontSpec {
        vertical: Some(VerticalSpec {
            ascender: 880,
            descender: -120,
            line_gap: 0,
            number_of_v_metrics: 5,
            advances: &advances,
            vorg_default_y: Some(900),
            vorg_origins: &origins,
        }),
        ..FontSpec::default()
    };
    let (dir, path) = fixture_embedder("embed-vertical", &spec);
    let mut embedder = Embedder::new(&path, Some("Vertical")).expect("embedder loads");
    assert_eq!(embedder.vertical_advance(2), 950);
    assert_eq!(embedder.vertical_advance(6), 850);

    let embedded = embedder
        .embed(&[u32::from('A'), u32::from('a')])
        .expect("font embeds");
    let vertical = &embedded.vertical_metrics;
    assert_eq!(vertical.default_advance, 1000);
    assert_eq!(vertical.default_origin_y, 900);
    assert_eq!(vertical.vertical_advances, vec![(2, 950), (4, 850)]);
    assert_eq!(vertical.vertical_origins, vec![(2, 880)]);
    assert_eq!(vertical.advance(2), 950);
    assert_eq!(vertical.advance(3), 1000);
    assert_eq!(vertical.origin_y(2), 880);
    assert_eq!(vertical.origin_y(4), 900);

    // The subset keeps the vertical tables and glyph ids.
    let face = ttf_parser::Face::parse(&embedded.subset_bytes, 0).expect("subset parses");
    assert_eq!(face.vertical_ascender(), Some(880));
    assert_eq!(face.vertical_descender(), Some(-120));
    assert_eq!(face.glyph_ver_advance(ttf_parser::GlyphId(2)), Some(950));
    assert_eq!(face.glyph_y_origin(ttf_parser::GlyphId(2)), Some(880));

    // Fonts without vhea/vmtx/VORG fall back to horizontal ascent and em
    // advances.
    let (plain_dir, plain_path) = fixture_embedder("embed-no-vertical", &FontSpec::default());
    let mut plain = Embedder::new(&plain_path, Some("Plain")).expect("embedder loads");
    assert_eq!(plain.vertical_advance(2), 1000);
    let embedded = plain.embed(&[u32::from('A')]).expect("font embeds");
    assert_eq!(
        embedded.vertical_metrics,
        VerticalMetrics {
            default_advance: 1000,
            default_origin_y: 800,
            vertical_advances: Vec::new(),
            vertical_origins: Vec::new(),
        }
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&plain_dir);
}

#[test]
fn embedder_resolves_and_embeds_ideographic_variation_sequences() {
    let spec = FontSpec {
        number_of_h_metrics: 9,
        extra_glyphs: 2,
        variations: Some(VariationSpec {
            non_default: &[(0x0041, 0xE0100, 7), (0x0042, 0xE0100, 8)],
            default_ranges: &[(0xFE00, 0x0041, 1)],
        }),
        ..FontSpec::default()
    };
    let (dir, path) = fixture_embedder("embed-ivs", &spec);
    let mut embedder = Embedder::new(&path, Some("IVS")).expect("embedder loads");

    assert_eq!(embedder.glyph_id_for_variation('A', '\u{E0100}'), Some(7));
    assert_eq!(embedder.glyph_id_for_variation('B', '\u{E0100}'), Some(8));
    assert_eq!(embedder.glyph_id_for_variation('A', '\u{FE00}'), Some(2));
    assert_eq!(embedder.glyph_id_for_variation('B', '\u{FE00}'), Some(3));
    assert_eq!(embedder.glyph_id_for_variation('A', '\u{FE01}'), None);
    assert_eq!(embedder.glyph_id_for_variation('A', '\u{E01EF}'), None);
    assert_eq!(embedder.glyph_id_for_variation('Z', '\u{E0100}'), None);
    assert_eq!(
        embedder.glyph_id_for_codepoint_with_variation(u32::from('A'), Some(0xE0100)),
        7
    );
    assert_eq!(
        embedder.glyph_id_for_codepoint_with_variation(u32::from('A'), Some(0xFE00)),
        2
    );
    assert_eq!(
        embedder.glyph_id_for_codepoint_with_variation(u32::from('A'), Some(0xFE01)),
        2
    );
    assert_eq!(
        embedder.glyph_id_for_codepoint_with_variation(u32::from('A'), None),
        2
    );

    let encoder = TextEncoder::new(&embedder);
    // A base plus variation selector encodes to one glyph, not two.
    assert_eq!(encoder.encode("A\u{E0100}"), vec![0x00, 0x07]);
    assert_eq!(encoder.encode("B\u{E0100}"), vec![0x00, 0x08]);
    assert_eq!(encoder.encode("A\u{FE00}"), vec![0x00, 0x02]);
    assert_eq!(encoder.encode("A\u{E0100}A"), vec![0x00, 0x07, 0x00, 0x02]);
    // Undefined sequences fall back to the base glyph (selector dropped).
    assert_eq!(encoder.encode("A\u{E01EF}"), vec![0x00, 0x02]);
    assert_eq!(encoder.encode("B\u{FE00}"), vec![0x00, 0x03]);

    let embedded = embedder
        .embed_with_variations(&[u32::from('A'), u32::from('a')], &[('A', '\u{E0100}')])
        .expect("font embeds");
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2), (4, 4), (7, 7)])
    );
    assert_eq!(
        embedded.subset_variation_to_gid,
        BTreeMap::<(u32, u32), u16>::from([((0x0041, 0xE0100), 7), ((0x0041, 0xFE00), 2),])
    );
    // Variation glyphs map back to their base code point in ToUnicode.
    assert_eq!(embedded.subset_gid_to_cp.get(&7), Some(&0x0041));
    assert_eq!(embedded.widths.get(&7), Some(&650));
    let cmap = String::from_utf8(embedded.to_unicode.clone()).expect("CMap is UTF-8");
    assert!(cmap.contains("<0007> <0041>"));

    // The subset is parseable and keeps the format 14 subtable.
    let face = ttf_parser::Face::parse(&embedded.subset_bytes, 0).expect("subset parses");
    assert_eq!(face.number_of_glyphs(), 9);
    assert_eq!(face.glyph_index('A'), Some(ttf_parser::GlyphId(2)));
    assert_eq!(
        face.glyph_variation_index('A', '\u{E0100}'),
        Some(ttf_parser::GlyphId(7))
    );
    assert_eq!(
        face.glyph_variation_index('A', '\u{FE00}'),
        Some(ttf_parser::GlyphId(2))
    );
    assert_eq!(
        face.glyph_variation_index('B', '\u{E0100}'),
        None,
        "variation glyph for B was not retained"
    );

    assert_eq!(embedder.subset_gid_for_variation('A', '\u{E0100}'), Some(7));
    assert_eq!(embedder.subset_gid_for_variation('A', '\u{FE00}'), Some(2));
    assert_eq!(embedder.subset_gid_for_variation('B', '\u{FE00}'), None);
    assert_eq!(
        embedder.subset_gid_for_codepoint_with_variation(u32::from('A'), Some(0xE0100)),
        7
    );
    let encoder = TextEncoder::new(&embedder);
    assert_eq!(encoder.encode("A\u{E0100}"), vec![0x00, 0x07]);
    assert_eq!(encoder.encode("A\u{FE00}"), vec![0x00, 0x02]);
    assert_eq!(encoder.encode("A\u{E0100}A"), vec![0x00, 0x07, 0x00, 0x02]);

    // A variation-only subset keeps the variant glyph and its UVS mapping.
    let subset = embedder
        .subset_with_variations(&[], &[('A', '\u{E0100}')])
        .expect("subset builds");
    assert_eq!(subset.gid_map, BTreeMap::<u16, u16>::from([(0, 0), (7, 7)]));
    let subset_face = ttf_parser::Face::parse(&subset.bytes, 0).expect("subset parses");
    assert_eq!(
        subset_face.glyph_variation_index('A', '\u{E0100}'),
        Some(ttf_parser::GlyphId(7))
    );
    assert_eq!(subset_face.glyph_index('A'), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embedder_without_cmap_format_14_falls_back_to_base_glyph() {
    let (dir, path) = fixture_embedder("embed-no-ivs", &FontSpec::default());
    let mut embedder = Embedder::new(&path, Some("Plain")).expect("embedder loads");
    assert_eq!(embedder.glyph_id_for_variation('A', '\u{E0100}'), None);
    assert_eq!(
        embedder.glyph_id_for_codepoint_with_variation(u32::from('A'), Some(0xE0100)),
        2
    );
    let encoder = TextEncoder::new(&embedder);
    assert_eq!(encoder.encode("A\u{E0100}"), vec![0x00, 0x02]);
    assert_eq!(encoder.encode("A\u{FE00}"), vec![0x00, 0x02]);
    assert_eq!(encoder.encode("A"), vec![0x00, 0x02]);
    let embedded = embedder.embed(&[u32::from('A')]).expect("font embeds");
    assert!(embedded.subset_variation_to_gid.is_empty());
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2)])
    );
    let _ = fs::remove_dir_all(&dir);
}
