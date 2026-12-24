//! Integration tests for PDF font and image embedding: TrueType fonts
//! subset through `font_embed` and emitted as Type0/CIDFontType2 objects,
//! raster images embedded as XObjects, graceful skipping of missing files,
//! and the config-driven pipeline wiring.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use arrolio::common::{Point, Rect};
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::fontmetrics::Registry;
use arrolio::pps::{
    DrawBody, FontResource, GlyphRun, ImageDraw, ImageFormat, ImageResource, Op, PagePresentation,
    PageRef, Resources,
};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_pdf::{render_pdf, render_pdf_with_options, RenderOptions};
use eikogram_pdf::model::{Document, Value};

use common::font::{build_font, write_font, FontSpec};

fn temp_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "arrolio-pdf-embedding-{}-{name}",
        std::process::id()
    ))
}

fn font_resource(name: &str) -> FontResource {
    FontResource {
        name: name.to_string(),
        program: None,
        cid: None,
        widths: None,
        to_unicode: None,
        subset: None,
        embedded: None,
        vertical_metrics: None,
    }
}

fn glyph_run(font: &str, text: &str, advances: Vec<f64>) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: font.to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances,
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point { x: 72.0, y: 50.0 },
            size: Some(12.0),
            style: None,
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    }
}

fn page(
    ops: Vec<Op>,
    fonts: BTreeMap<String, FontResource>,
    images: BTreeMap<String, ImageResource>,
) -> PagePresentation {
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops,
        resources: Resources {
            fonts: Some(fonts),
            images: Some(images),
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn resolve<'a>(document: &'a Document, value: &'a Value) -> &'a Value {
    match value {
        Value::Reference { oid, gen } => {
            &document
                .object(*oid, *gen)
                .unwrap_or_else(|| panic!("reference {oid} {gen} resolves"))
                .value
        }
        other => other,
    }
}

fn objects_of_type<'a>(document: &'a Document, type_name: &[u8]) -> Vec<(i64, &'a Value)> {
    let expected = Value::name(type_name.to_vec());
    let mut objects: Vec<(i64, &Value)> = document
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&expected))
        .map(|object| (object.oid, &object.value))
        .collect();
    objects.sort_by_key(|(oid, _)| *oid);
    objects
}

fn first_with_subtype<'a>(document: &'a Document, subtype: &[u8]) -> &'a Value {
    let expected = Value::name(subtype.to_vec());
    document
        .objects
        .values()
        .find(|object| object.value.get(b"Subtype") == Some(&expected))
        .map(|object| &object.value)
        .unwrap_or_else(|| {
            panic!(
                "no object with subtype {:?}",
                String::from_utf8_lossy(subtype)
            )
        })
}

fn content_bytes(document: &Document) -> Vec<u8> {
    let pages = objects_of_type(document, b"Page");
    assert_eq!(pages.len(), 1, "expected exactly one page");
    let contents = resolve(
        document,
        pages[0].1.get(b"Contents").expect("page Contents present"),
    );
    match contents {
        Value::Stream { bytes, .. } => bytes.clone(),
        other => panic!("contents is not a stream: {other:?}"),
    }
}

fn parse_document(bytes: &[u8]) -> Document {
    assert!(bytes.starts_with(b"%PDF-"), "missing PDF header");
    assert!(
        String::from_utf8_lossy(bytes).trim_end().ends_with("%%EOF"),
        "missing %%EOF"
    );
    eikogram_pdf::parse(bytes).expect("rendered PDF parses")
}

/// Concatenates the content streams of every page in a parsed document.
fn all_content(document: &Document) -> String {
    let mut out = String::new();
    for (_, page) in objects_of_type(document, b"Page") {
        let Some(contents) = page.get(b"Contents") else {
            continue;
        };
        if let Value::Stream { bytes, .. } = resolve(document, contents) {
            out.push_str(&String::from_utf8_lossy(bytes));
        }
    }
    out
}

#[test]
fn embeds_truetype_font_as_type0_and_encodes_hex_glyph_ids() {
    let dir = temp_dir("font");
    let font_path = dir.join("TestFamily.ttf");
    write_font(&font_path, &build_font(&FontSpec::default()));

    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource("TestFamily"));
    let presentation = page(
        vec![
            // Whole-run encoding: "AB" → glyph ids 2, 3.
            glyph_run("F1", "AB", Vec::new()),
            // Per-glyph Tm path: each character encodes its own glyph id.
            glyph_run("F1", "AB", vec![7.2, 8.4]),
        ],
        fonts,
        BTreeMap::new(),
    );
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "TestFamily".to_string(),
        font_path.to_string_lossy().into_owned(),
    );
    let options = RenderOptions {
        font_paths,
        ..RenderOptions::default()
    };
    let bytes = render_pdf_with_options(&presentation, 200.0, 100.0, &options).expect("renders");
    let text = String::from_utf8_lossy(&bytes);

    assert!(text.contains("/Subtype /Type0"), "{text}");
    assert!(text.contains("/Subtype /CIDFontType2"));
    assert!(text.contains("/FontFile2"));
    assert!(text.contains("/ToUnicode"));
    assert!(text.contains("/Encoding /Identity-H"));
    assert!(text.contains("/BaseFont /TestFamily"));
    assert!(text.contains("/CIDToGIDMap /Identity"));

    let document = parse_document(&bytes);
    assert_eq!(objects_of_type(&document, b"Page").len(), 1);
    assert_eq!(objects_of_type(&document, b"FontDescriptor").len(), 1);
    let type0 = first_with_subtype(&document, b"Type0");
    assert_eq!(type0.get(b"Subtype"), Some(&Value::name(b"Type0".to_vec())));
    assert_eq!(
        type0.get(b"Encoding"),
        Some(&Value::name(b"Identity-H".to_vec()))
    );

    let descendants = match type0.get(b"DescendantFonts") {
        Some(Value::Array(items)) => items.clone(),
        other => panic!("DescendantFonts missing: {other:?}"),
    };
    assert_eq!(descendants.len(), 1);
    let cid_font = resolve(&document, &descendants[0]);
    assert_eq!(
        cid_font.get(b"Subtype"),
        Some(&Value::name(b"CIDFontType2".to_vec()))
    );
    assert_eq!(
        cid_font.get(b"CIDToGIDMap"),
        Some(&Value::name(b"Identity".to_vec()))
    );
    let widths = match cid_font.get(b"W") {
        Some(Value::Array(items)) => items.clone(),
        other => panic!("W missing: {other:?}"),
    };
    assert_eq!(widths.len(), 2);
    assert_eq!(widths[0], Value::Integer(2));
    match &widths[1] {
        Value::Array(values) => {
            assert_eq!(values, &vec![Value::Integer(600), Value::Integer(700)]);
        }
        other => panic!("W widths are not an array: {other:?}"),
    }

    let descriptor = resolve(
        &document,
        cid_font
            .get(b"FontDescriptor")
            .expect("FontDescriptor present"),
    );
    assert_eq!(
        descriptor.get(b"Type"),
        Some(&Value::name(b"FontDescriptor".to_vec()))
    );
    assert_eq!(
        descriptor.get(b"FontName"),
        Some(&Value::name(b"TestFamily".to_vec()))
    );
    assert_eq!(descriptor.get(b"StemV"), Some(&Value::Integer(80)));
    let font_file = resolve(
        &document,
        descriptor.get(b"FontFile2").expect("FontFile2 present"),
    );
    let Value::Stream {
        dict,
        bytes: subset,
    } = font_file
    else {
        panic!("FontFile2 is not a stream: {font_file:?}");
    };
    assert!(dict.iter().any(|(key, value)| {
        key == &Value::name(b"Length1".to_vec()) && matches!(value, Value::Integer(_))
    }));
    assert!(!subset.is_empty());
    let face = ttf_parser::Face::parse(subset, 0).expect("embedded subset parses");
    assert_eq!(face.glyph_index('A'), Some(ttf_parser::GlyphId(2)));
    assert_eq!(face.glyph_index('B'), Some(ttf_parser::GlyphId(3)));

    let tounicode = resolve(
        &document,
        type0.get(b"ToUnicode").expect("ToUnicode present"),
    );
    let Value::Stream { bytes, .. } = tounicode else {
        panic!("ToUnicode is not a stream: {tounicode:?}");
    };
    let cmap = String::from_utf8_lossy(bytes);
    assert!(cmap.contains("begincmap"), "{cmap}");
    assert!(cmap.contains("<0002> <0041>"), "{cmap}");
    assert!(cmap.contains("<0003> <0042>"), "{cmap}");

    let content = String::from_utf8(content_bytes(&document)).expect("content is UTF-8");
    assert!(content.contains("/EF1 12 Tf"), "{content}");
    assert!(content.contains("<00020003> Tj"), "{content}");
    assert!(content.contains("<0002> Tj"), "{content}");
    assert!(content.contains("<0003> Tj"), "{content}");
    assert!(!content.contains("(A) Tj"), "{content}");

    let _ = fs::remove_dir_all(&dir);
}

fn write_tiny_png(path: &Path) {
    let file = fs::File::create(path).expect("create PNG fixture");
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut header = encoder.write_header().expect("PNG header");
    header
        .write_image_data(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0])
        .expect("PNG pixels");
}

/// Minimal JPEG: SOI + SOF0 declaring 3x2 RGB + EOI.
const TINY_JPEG: &[u8] = &[
    0xFF, 0xD8, // SOI
    0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x02, 0x00, 0x03, 0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01,
    0x03, 0x11, 0x01, // SOF0: 8-bit, 2 rows, 3 cols, 3 components
    0xFF, 0xD9, // EOI
];

#[test]
fn embeds_png_and_jpeg_images_as_xobjects() {
    let dir = temp_dir("images");
    fs::create_dir_all(&dir).expect("create fixture dir");
    let png_path = dir.join("tiny.png");
    let jpeg_path = dir.join("tiny.jpg");
    write_tiny_png(&png_path);
    fs::write(&jpeg_path, TINY_JPEG).expect("write JPEG fixture");

    let mut images = BTreeMap::new();
    images.insert(
        "I1".to_string(),
        ImageResource {
            format: ImageFormat::Png,
            image_ref: png_path.to_string_lossy().into_owned(),
            width: None,
            height: None,
        },
    );
    images.insert(
        "I2".to_string(),
        ImageResource {
            format: ImageFormat::Jpeg,
            image_ref: jpeg_path.to_string_lossy().into_owned(),
            width: None,
            height: None,
        },
    );
    let presentation = page(
        vec![
            Op::Draw {
                body: DrawBody::Image(ImageDraw {
                    image: "I1".to_string(),
                    rect: Rect {
                        x: 10.0,
                        y: 20.0,
                        width: 30.0,
                        height: 40.0,
                    },
                }),
            },
            Op::Draw {
                body: DrawBody::Image(ImageDraw {
                    image: "I2".to_string(),
                    rect: Rect {
                        x: 50.0,
                        y: 60.0,
                        width: 20.0,
                        height: 10.0,
                    },
                }),
            },
        ],
        BTreeMap::new(),
        images,
    );
    let bytes = render_pdf(&presentation, 100.0, 100.0).expect("renders");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/Subtype /Image"), "{text}");
    assert!(text.contains("/Filter /FlateDecode"));
    assert!(text.contains("/Filter /DCTDecode"));
    assert!(text.contains("/ColorSpace /DeviceRGB"));
    assert!(text.contains("/Width 2"));
    assert!(text.contains("/Height 2"));
    assert!(text.contains("/Width 3"));
    assert!(text.contains("/Height 2"));

    let document = parse_document(&bytes);
    assert_eq!(objects_of_type(&document, b"Page").len(), 1);

    let content = String::from_utf8(content_bytes(&document)).expect("content is UTF-8");
    // PNG rect flips to y = 100 - (20 + 40) = 40; JPEG to y = 100 - (60 + 10) = 30.
    assert!(content.contains("30 0 0 40 10 40 cm"), "{content}");
    assert!(content.contains("/Im1 Do"), "{content}");
    assert!(content.contains("20 0 0 10 50 30 cm"), "{content}");
    assert!(content.contains("/Im2 Do"), "{content}");
    assert!(content.contains("\nq\n"), "{content}");
    assert!(content.contains("\nQ\n"), "{content}");

    // Page resources carry both XObject entries.
    let pages = objects_of_type(&document, b"Page");
    let resources = resolve(
        &document,
        pages[0]
            .1
            .get(b"Resources")
            .expect("page Resources present"),
    );
    let xobjects = resources.get(b"XObject").expect("XObject dictionary");
    assert!(xobjects.get(b"Im1").is_some());
    assert!(xobjects.get(b"Im2").is_some());

    // The Flate stream decompresses to the original 2x2 RGB pixel data.
    let image_stream = document
        .objects
        .values()
        .find_map(|object| match &object.value {
            Value::Stream { dict, bytes }
                if dict.iter().any(|(key, value)| {
                    key == &Value::name(b"Filter".to_vec())
                        && value == &Value::name(b"FlateDecode".to_vec())
                }) =>
            {
                Some(bytes.clone())
            }
            _ => None,
        })
        .expect("flate image stream");
    use std::io::Read;
    let mut decoder = flate2::read::ZlibDecoder::new(image_stream.as_slice());
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).expect("inflate pixels");
    assert_eq!(decoded, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);

    // The DCT stream carries the original JPEG bytes verbatim.
    let jpeg_stream = document
        .objects
        .values()
        .find_map(|object| match &object.value {
            Value::Stream { dict, bytes }
                if dict.iter().any(|(key, value)| {
                    key == &Value::name(b"Filter".to_vec())
                        && value == &Value::name(b"DCTDecode".to_vec())
                }) =>
            {
                Some(bytes.clone())
            }
            _ => None,
        })
        .expect("jpeg image stream");
    assert_eq!(jpeg_stream, TINY_JPEG);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_font_and_image_files_are_skipped() {
    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource("MissingFace"));
    let mut images = BTreeMap::new();
    images.insert(
        "I1".to_string(),
        ImageResource {
            format: ImageFormat::Png,
            image_ref: "/does/not/exist-arrolio.png".to_string(),
            width: Some(10),
            height: Some(10),
        },
    );
    let presentation = page(
        vec![
            glyph_run("F1", "A", Vec::new()),
            Op::Draw {
                body: DrawBody::Image(ImageDraw {
                    image: "I1".to_string(),
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0,
                    },
                }),
            },
        ],
        fonts,
        images,
    );
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "MissingFace".to_string(),
        "/does/not/exist-arrolio.ttf".to_string(),
    );
    let bytes = render_pdf_with_options(
        &presentation,
        100.0,
        100.0,
        &RenderOptions {
            font_paths,
            ..RenderOptions::default()
        },
    )
    .expect("missing files do not fail the render");
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("/Subtype /Type0"), "{text}");
    assert!(!text.contains("/Subtype /Image"), "{text}");
    assert!(text.contains("/BaseFont /Helvetica"), "{text}");

    let document = parse_document(&bytes);
    assert_eq!(objects_of_type(&document, b"Page").len(), 1);
    let content = String::from_utf8(content_bytes(&document)).expect("content is UTF-8");
    assert!(content.contains("(A) Tj"), "{content}");
    assert!(!content.contains(" Do"), "{content}");
}

#[test]
fn pipeline_embeds_fonts_from_layout_spec_font_paths() {
    Registry::reset();
    let dir = temp_dir("pipeline");
    fs::create_dir_all(&dir).expect("create flavor dir");
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample");
    for name in ["adapter_rules.yml", "flow_rules.yml", "manifest.yml"] {
        fs::copy(sample.join(name), dir.join(name)).expect("copy flavor file");
    }
    let font_path = dir.join("TestFamily.ttf");
    write_font(&font_path, &build_font(&FontSpec::default()));

    let layout_spec = fs::read_to_string(sample.join("layout_spec.yml"))
        .expect("read layout")
        .replace("\r\n", "\n");
    let marker = "styles:\n  body:\n    font_name: Helvetica";
    assert!(layout_spec.contains(marker));
    let replaced = layout_spec.replace(
        marker,
        &format!(
            "font_paths:\n  TestFamily: {}\nstyles:\n  body:\n    font_name: TestFamily",
            font_path.display()
        ),
    );
    fs::write(dir.join("layout_spec.yml"), replaced).expect("write layout spec");

    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Embed test</title>
    <docidentifier>TEST 1</docidentifier>
    <edition>1</edition>
  </bibdata>
  <sections>
    <clause id="c1">
      <fmt-title depth="1"><semx element="title">Introduction</semx></fmt-title>
      <p>AB</p>
    </clause>
  </sections>
</doc>
"#;
    let pipeline = ConfigDrivenPipeline::new(&dir).expect("pipeline loads");
    let resolved = pipeline.resolved_font_paths_for_renderer();
    assert_eq!(
        resolved.get("TestFamily").map(String::as_str),
        Some(font_path.to_string_lossy().as_ref())
    );
    let pdf = pipeline.render(xml, &Metadata::new()).expect("renders PDF");
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Subtype /Type0"), "{text}");
    assert!(text.contains("/Subtype /CIDFontType2"));
    assert!(text.contains("/FontFile2"));
    assert!(text.contains("/ToUnicode"));
    let document = parse_document(&pdf);
    assert!(!objects_of_type(&document, b"Page").is_empty());
    let content = all_content(&document);
    assert!(
        content.contains("<00020003> Tj")
            || (content.contains("<0002> Tj") && content.contains("<0003> Tj")),
        "{content}"
    );

    Registry::reset();
    let _ = fs::remove_dir_all(&dir);
}
