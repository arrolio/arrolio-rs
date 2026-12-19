//! Integration tests for the font subsystem: TrueType metrics and the
//! metrics registry (Ruby `TrueTypeMetrics` / `FontMetrics::Registry`),
//! `FontScanner`, and `Font::Embedder` / `Font::TextEncoder`, exercised
//! on a synthetic TrueType font built in-process.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use arrolio::error::ModelError;
use arrolio::font_embed::{Embedder, TextEncoder};
use arrolio::font_scanner::{default_directories, read_font_info, FontScanner};
use arrolio::fontmetrics::{GlyphMeasurer, Metrics, Registry, TrueTypeMetrics};

const NUM_GLYPHS: usize = 7;
const ADVANCES: [u16; NUM_GLYPHS] = [500, 250, 600, 700, 550, 300, 600];

#[derive(Clone)]
struct FontSpec<'a> {
    family: &'a str,
    subfamily: &'a str,
    weight_class: u16,
    fs_selection: u16,
    number_of_h_metrics: u16,
    units_per_em: u16,
    cap_height: i16,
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
        }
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

fn glyf_and_loca() -> (Vec<u8>, Vec<u8>) {
    let glyphs = [
        simple_glyph(500, 700), // 0 .notdef
        Vec::new(),             // 1 space (empty)
        simple_glyph(600, 700), // 2 A
        simple_glyph(700, 700), // 3 B
        simple_glyph(550, 500), // 4 a
        simple_glyph(300, 300), // 5 acute
        composite_glyph(),      // 6 Aacute (A + acute)
    ];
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

fn maxp_table() -> Vec<u8> {
    let mut table = vec![0u8; 32];
    table[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    table[4..6].copy_from_slice(&(NUM_GLYPHS as u16).to_be_bytes());
    table
}

fn hmtx_table(spec: &FontSpec<'_>) -> Vec<u8> {
    let mut table = Vec::new();
    let count = usize::from(spec.number_of_h_metrics).min(NUM_GLYPHS);
    for advance in &ADVANCES[..count] {
        push_u16(&mut table, *advance);
        push_i16(&mut table, 0);
    }
    for _ in count..NUM_GLYPHS {
        push_i16(&mut table, 0); // left side bearing
    }
    table
}

fn cmap_table() -> Vec<u8> {
    let mappings: [(u16, u16); 7] = [
        (0x0020, 1), // space
        (0x0041, 2), // A
        (0x0042, 3), // B
        (0x0061, 4), // a
        (0x00A0, 1), // no-break space shares gid 1
        (0x00C1, 6), // Aacute composite
        (0x0301, 5), // combining acute
    ];
    let mut segments: Vec<(u16, u16)> = mappings.to_vec();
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
    let mut table = Vec::new();
    push_u16(&mut table, 0);
    push_u16(&mut table, 1);
    push_u16(&mut table, 3); // platformID
    push_u16(&mut table, 1); // encodingID
    push_u32(&mut table, 12); // offset
    table.extend_from_slice(&subtable);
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

fn build_font(spec: &FontSpec<'_>) -> Vec<u8> {
    let (glyf, loca) = glyf_and_loca();
    let tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap_table()),
        (*b"glyf", glyf),
        (*b"head", head_table(spec)),
        (*b"hhea", hhea_table(spec)),
        (*b"hmtx", hmtx_table(spec)),
        (*b"loca", loca),
        (*b"maxp", maxp_table()),
        (*b"name", name_table(spec)),
        (*b"OS/2", os2_table(spec)),
        (*b"post", post_table()),
    ];
    assemble_sfnt(tables)
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "arrolio-font-subsystem-{}-{name}",
        std::process::id()
    ))
}

fn write_font(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, bytes).expect("write fixture");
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
