//! veraPDF conformance gates: renders a representative tagged PDF sample for
//! every `PdfConformance` profile and validates it with veraPDF.
//!
//! When `verapdf` is not installed on `PATH` the gate returns early so CI
//! without veraPDF still passes; locally (and in CI with veraPDF) every
//! profile must pass.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use arrolio::common::{Point, Rect, Style};
use arrolio::flow_context::HeadingEntry;
use arrolio::harness::verapdf::{flavour_for, validate_bytes, verapdf_available};
use arrolio::pps::{
    AnnotationOpKind, AnnotationTarget, FontResource, GlyphRun, Op, PagePresentation, PageRef,
    Resources,
};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_pdf::{
    render_document_with_options, DocumentMetadata, PdfConformance, PdfPage, RenderOptions,
};

use common::font::{build_font, write_font, FontSpec, NUM_GLYPHS};

const PROFILE_FONT: &str = "GateFamily";
const HEADING_TEXT: &str = "Chapter One";
const PARAGRAPH_TEXT: &str = "This is a tagged paragraph with embedded font text.";
const SUBHEADING_TEXT: &str = "Details";
const LINK_TEXT: &str = "Example link";
const TITLE_TEXT: &str = "Arrolio PDF conformance sample";

fn sample_texts() -> [&'static str; 5] {
    [
        HEADING_TEXT,
        PARAGRAPH_TEXT,
        SUBHEADING_TEXT,
        LINK_TEXT,
        TITLE_TEXT,
    ]
}

fn temp_path(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "arrolio-verapdf-gate-{}-{nanos}-{label}",
        std::process::id()
    ))
}

/// Writes a synthetic TrueType font whose cmap covers every character used
/// by the sample document. ASCII base mappings from `common::font` (`space`,
/// `A`, `B`, `a`) are kept; all remaining characters map onto extra glyphs.
fn write_sample_font(path: &Path) {
    let mut mapped = BTreeSet::new();
    for text in sample_texts() {
        for character in text.chars() {
            mapped.insert(character);
        }
    }
    let mut extra_mapping: Vec<(u32, u16)> = Vec::new();
    let mut next_gid = NUM_GLYPHS as u16;
    for character in mapped {
        if matches!(character, ' ' | 'A' | 'B' | 'a') {
            continue;
        }
        extra_mapping.push((u32::from(character), next_gid));
        next_gid += 1;
    }
    let extra_glyphs = extra_mapping.len();
    let spec = FontSpec {
        family: PROFILE_FONT,
        number_of_h_metrics: (NUM_GLYPHS + extra_glyphs) as u16,
        extra_glyphs,
        extra_cmap: &extra_mapping,
        ..FontSpec::default()
    };
    write_font(path, &build_font(&spec));
}

fn font_resource() -> FontResource {
    FontResource {
        name: PROFILE_FONT.to_string(),
        program: None,
        cid: None,
        widths: None,
        to_unicode: None,
        subset: None,
        embedded: None,
        vertical_metrics: None,
    }
}

fn text_op(text: &str, baseline_y: f64, size: f64) -> Op {
    Op::GlyphText {
        run: GlyphRun {
            font: "F1".to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances: Vec::new(),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point {
                x: 72.0,
                y: baseline_y,
            },
            size: Some(size),
            style: Some(Style::default()),
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    }
}

fn marked(tag: &str, mcid: u32, text: &str, baseline_y: f64, size: f64) -> Vec<Op> {
    vec![
        Op::BeginMarkedContent {
            tag: tag.to_string(),
            mcid,
            struct_id: format!("struct-{mcid}"),
        },
        text_op(text, baseline_y, size),
        Op::EndMarkedContent,
    ]
}

fn sample_presentation() -> PagePresentation {
    let mut fonts = BTreeMap::new();
    fonts.insert("F1".to_string(), font_resource());
    let mut ops = Vec::new();
    ops.extend(marked("heading1", 0, HEADING_TEXT, 90.0, 18.0));
    ops.extend(marked("paragraph", 1, PARAGRAPH_TEXT, 130.0, 12.0));
    ops.extend(marked("heading2", 2, SUBHEADING_TEXT, 170.0, 14.0));
    ops.push(Op::BeginMarkedContent {
        tag: "link".to_string(),
        mcid: 3,
        struct_id: "struct-3".to_string(),
    });
    ops.push(text_op(LINK_TEXT, 210.0, 12.0));
    ops.push(Op::BeginAnnotation {
        kind: AnnotationOpKind::Link,
        id: Some("link-1".to_string()),
        rect: Some(Rect {
            x: 72.0,
            y: 198.0,
            width: 80.0,
            height: 18.0,
        }),
        struct_parent: Some(0),
        target: Some(AnnotationTarget::Text(
            "https://example.org/conformance".to_string(),
        )),
    });
    ops.push(Op::EndAnnotation {
        id: Some("link-1".to_string()),
    });
    ops.push(Op::EndMarkedContent);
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
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

fn sample_metadata() -> DocumentMetadata {
    DocumentMetadata {
        title: Some(TITLE_TEXT.to_string()),
        lang: Some("en".to_string()),
        created_at: Some("2026-01-01T00:00:00Z".to_string()),
        modified_at: Some("2026-01-02T00:00:00Z".to_string()),
        ..DocumentMetadata::default()
    }
}

fn render_sample(font_path: &Path, conformance: PdfConformance) -> Vec<u8> {
    let presentation = sample_presentation();
    let pages = [PdfPage {
        presentation: &presentation,
        width: 612.0,
        height: 792.0,
    }];
    let headings = [
        HeadingEntry::new(HEADING_TEXT, 1, 1).with_id("struct-0"),
        HeadingEntry::new(SUBHEADING_TEXT, 2, 1).with_id("struct-2"),
    ];
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        PROFILE_FONT.to_string(),
        font_path.to_string_lossy().into_owned(),
    );
    let options = RenderOptions {
        font_paths,
        conformance,
        ..RenderOptions::default()
    };
    render_document_with_options(&pages, Some(&sample_metadata()), &headings, &options)
        .expect("sample document renders")
}

#[test]
fn flavour_for_maps_all_conformance_profiles() {
    assert_eq!(flavour_for(PdfConformance::None), None);
    assert_eq!(flavour_for(PdfConformance::PdfA4), Some("4"));
    assert_eq!(flavour_for(PdfConformance::PdfA4f), Some("4f"));
    assert_eq!(flavour_for(PdfConformance::PdfA4e), Some("4e"));
    assert_eq!(flavour_for(PdfConformance::PdfUa2), Some("ua2"));
    assert_eq!(flavour_for(PdfConformance::WtpdfReuse), Some("wt1r"));
    assert_eq!(
        flavour_for(PdfConformance::WtpdfAccessibility),
        Some("wt1a")
    );
}

#[test]
fn sample_pdf_passes_all_verapdf_conformance_profiles() {
    if !verapdf_available() {
        return;
    }
    let font_path = temp_path("font").with_extension("ttf");
    write_sample_font(&font_path);
    let conformances = [
        PdfConformance::PdfA4,
        PdfConformance::PdfA4f,
        PdfConformance::PdfA4e,
        PdfConformance::PdfUa2,
        PdfConformance::WtpdfReuse,
        PdfConformance::WtpdfAccessibility,
    ];
    let mut failures = Vec::new();
    for conformance in conformances {
        let flavour = flavour_for(conformance).expect("flavour for conformance");
        let bytes = render_sample(&font_path, conformance);
        let report = validate_bytes(&bytes, flavour).expect("verapdf runs");
        if !report.compliant {
            failures.push(format!(
                "{conformance:?} (flavour `{flavour}`) failed {} rule(s):\n  {}",
                report.failed_rules.len(),
                report.failed_rules.join("\n  ")
            ));
        }
    }
    let _ = fs::remove_file(&font_path);
    assert!(
        failures.is_empty(),
        "veraPDF conformance failures:\n{}",
        failures.join("\n")
    );
}
