use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use arrolio::common::Point;
use arrolio::harness::pdf_diff::{pages_via_pdftotext, PdfDiff};
use arrolio::harness::pixel_diff::{
    compare_page_images, dimension_similarity, file_size_similarity, pdftoppm_available,
    ImageStats, PixelDiff,
};
use arrolio::harness::text_diff;
use arrolio::harness::text_extractor::{pdftotext_available, TextExtractor};
use arrolio::pps::{FontResource, GlyphRun, Op, PagePresentation, PageRef, Resources};
use arrolio::psm::{Orientation, TextDirection};
use arrolio::render_pdf::render_pdf;

fn temp_path(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "arrolio-harness-{}-{nanos}-{label}",
        std::process::id()
    ))
}

fn rendered_pdf_text() -> Vec<u8> {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        FontResource {
            name: "Times-Roman".to_string(),
            program: None,
            cid: None,
            widths: None,
            to_unicode: None,
            subset: None,
            embedded: None,
            vertical_metrics: None,
        },
    );
    let run = |text: &str, y: f64| Op::GlyphText {
        run: GlyphRun {
            font: "F1".to_string(),
            glyphs: None,
            text: Some(text.to_string()),
            advances: Vec::new(),
            offsets: None,
            direction: TextDirection::Ltr,
            orientation: Orientation::Upright,
            baseline: Point { x: 72.0, y },
            size: Some(11.0),
            style: None,
            decorations: None,
            id: None,
            anchors: None,
            variation_selectors: None,
        },
    };
    let page = PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number: 1,
            page_master: Some("body".to_string()),
        },
        ops: vec![run("alpha beta gamma", 100.0), run("delta epsilon", 120.0)],
        resources: Resources {
            fonts: Some(fonts),
            images: None,
            colours: None,
            layers: None,
        },
        character_grid: None,
    };
    render_pdf(&page, 595.28, 841.89).expect("renders fixture PDF")
}

fn write_fixture_pdf(label: &str) -> PathBuf {
    let path = temp_path(label).with_extension("pdf");
    fs::write(&path, rendered_pdf_text()).expect("write fixture PDF");
    path
}

// --- text_diff ---

#[test]
fn similarity_is_one_for_identical_text() {
    assert_eq!(
        text_diff::similarity("The load cell output", "the load cell output"),
        1.0
    );
}

#[test]
fn similarity_is_zero_when_either_side_is_empty() {
    assert_eq!(text_diff::similarity("", "anything"), 0.0);
    assert_eq!(text_diff::similarity("anything", ""), 0.0);
}

#[test]
fn similarity_is_one_when_both_sides_are_empty() {
    assert_eq!(text_diff::similarity("", ""), 1.0);
    assert_eq!(text_diff::similarity("!!!", "  "), 1.0);
}

#[test]
fn similarity_is_set_intersection_over_union_punctuation_insensitive() {
    // {load, cell} over {load, cell, mass} = 2/3.
    let value = text_diff::similarity("load, cell!", "load cell mass");
    assert!((value - 2.0 / 3.0).abs() < 1e-12, "{value}");
}

#[test]
fn tokens_lowercase_and_split_on_non_alphanumerics() {
    assert_eq!(
        text_diff::tokens("Load-Cell, Output_42!"),
        vec!["load", "cell", "output", "42"]
    );
}

#[test]
fn paragraphs_split_on_blank_or_whitespace_only_lines() {
    assert_eq!(text_diff::paragraphs("a\n\nb\n \nc"), vec!["a", "b", "c"]);
    assert_eq!(text_diff::paragraphs("one\ntwo"), vec!["one\ntwo"]);
    assert_eq!(
        text_diff::paragraphs("first\nline\n\n  second\nline  \n\nthird"),
        vec!["first\nline", "second\nline", "third"]
    );
    assert!(text_diff::paragraphs("  \n \n ").is_empty());
}

#[test]
fn match_paragraphs_pairs_each_ours_paragraph_with_best_unmatched_theirs() {
    let matches =
        text_diff::match_paragraphs("alpha beta\n\ngamma delta", "gamma delta\n\nalpha beta");
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().all(|entry| entry.similarity == 1.0));
    assert_eq!(matches[0].theirs.as_deref(), Some("alpha beta"));
    assert_eq!(matches[1].theirs.as_deref(), Some("gamma delta"));
}

#[test]
fn match_paragraphs_leaves_theirs_none_below_threshold() {
    let matches = text_diff::match_paragraphs("completely unrelated words", "alpha beta gamma");
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].theirs, None);
    assert_eq!(matches[0].similarity, 0.0);
    assert_eq!(matches[0].ours, "completely unrelated words");
}

#[test]
fn match_paragraphs_never_reuses_a_theirs_paragraph() {
    let matches = text_diff::match_paragraphs("alpha\n\nalpha", "alpha\n\nother words here");
    let used: Vec<&str> = matches
        .iter()
        .filter_map(|entry| entry.theirs.as_deref())
        .collect();
    let mut unique = used.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(used.len(), unique.len());
    assert_eq!(matches[1].theirs, None);
}

// --- text_extractor ---

#[test]
fn split_by_page_mirrors_ruby_form_feed_splitting() {
    assert_eq!(TextExtractor::split_by_page("one\ntwo"), vec!["one\ntwo"]);
    assert_eq!(
        TextExtractor::split_by_page("page one\u{000C}page two\u{000C}"),
        vec!["page one", "page two"]
    );
    assert_eq!(
        TextExtractor::split_by_page("a\u{000C}\u{000C}b"),
        vec!["a", "", "b"]
    );
    assert_eq!(
        TextExtractor::split_by_page("a\u{000C}b\u{000C}  "),
        vec!["a", "b"]
    );
    assert_eq!(TextExtractor::split_by_page("\u{000C}"), vec![""]);
}

#[test]
fn extractor_is_safe_for_missing_files_and_absent_tools() {
    let extractor = TextExtractor::new("/nonexistent/path/arrolio.pdf");
    assert_eq!(extractor.path(), "/nonexistent/path/arrolio.pdf");
    assert!(extractor.pages(false).is_empty());
    assert!(extractor.pages(true).is_empty());
    assert_eq!(extractor.full_text(false), "");
    assert_eq!(extractor.word_count(), 0);
    // Availability probing must not panic whether or not poppler is installed.
    let _ = pdftotext_available();
    let _ = TextExtractor::pdftotext_available();
}

#[test]
fn pages_extracts_rendered_text_when_pdftotext_is_available() {
    if !pdftotext_available() {
        return;
    }
    let path = write_fixture_pdf("extractor");
    let extractor = TextExtractor::new(path.to_string_lossy());
    let pages = extractor.pages(false);
    assert_eq!(pages.len(), 1, "{pages:?}");
    assert!(pages[0].contains("alpha"), "{pages:?}");
    assert!(pages[0].contains("delta"), "{pages:?}");
    assert_eq!(extractor.word_count(), 5);

    let layout_pages = extractor.pages(true);
    assert_eq!(layout_pages.len(), 1, "{layout_pages:?}");
    assert!(layout_pages[0].contains("alpha"), "{layout_pages:?}");
    assert!(extractor.full_text(false).contains("gamma"));

    let _ = fs::remove_file(&path);
}

// --- pdf_diff ---

#[test]
fn pdf_diff_keeps_paths_and_is_graceful_for_missing_files() {
    let diff = PdfDiff::new("/nonexistent/ours.pdf", "/nonexistent/theirs.pdf");
    assert_eq!(diff.ours_path(), "/nonexistent/ours.pdf");
    assert_eq!(diff.theirs_path(), "/nonexistent/theirs.pdf");
    let result = diff.call();
    assert_eq!(result.ours_pages, 0);
    assert_eq!(result.theirs_pages, 0);
    assert_eq!(result.page_count_delta, 0);
    assert!(result.per_page.is_empty());
    assert_eq!(result.overall_similarity, 0.0);

    let report = diff.report();
    assert!(
        report.contains("ours: 0 pages, theirs: 0 pages (delta +0)"),
        "{report}"
    );
    assert!(report.contains("overall similarity: 0.0%"), "{report}");
    assert!(report.ends_with('\n'), "{report}");
}

#[test]
fn pages_via_pdftotext_is_safe_for_missing_files() {
    assert!(pages_via_pdftotext("/nonexistent/arrolio.pdf").is_empty());
}

#[test]
fn pdf_diff_scores_identical_rendered_pdfs_at_one_when_available() {
    if !pdftotext_available() {
        return;
    }
    let ours = write_fixture_pdf("pdfdiff-ours");
    let theirs = write_fixture_pdf("pdfdiff-theirs");
    let diff = PdfDiff::new(ours.to_string_lossy(), theirs.to_string_lossy());
    let result = diff.call();
    assert_eq!(result.ours_pages, 1);
    assert_eq!(result.theirs_pages, 1);
    assert_eq!(result.page_count_delta, 0);
    assert_eq!(result.per_page.len(), 1);
    let page = &result.per_page[0];
    assert_eq!(page.number, 1);
    assert_eq!(page.similarity, 1.0);
    assert!(page.missing.is_empty());
    assert!(page.extra.is_empty());
    assert_eq!(result.overall_similarity, 1.0);

    let _ = fs::remove_file(&ours);
    let _ = fs::remove_file(&theirs);
}

// --- pixel_diff ---

#[test]
fn pixel_diff_defaults_to_72_dpi_and_keeps_paths() {
    let diff = PixelDiff::new("ours.pdf", "theirs.pdf");
    assert_eq!(diff.ours_path(), "ours.pdf");
    assert_eq!(diff.theirs_path(), "theirs.pdf");
    assert_eq!(diff.dpi(), 72);
    assert_eq!(diff.with_dpi(150).dpi(), 150);
}

#[test]
fn pixel_diff_returns_empty_result_for_missing_files() {
    let diff = PixelDiff::new("/nonexistent/ours.pdf", "/nonexistent/theirs.pdf");
    let result = diff.call();
    assert_eq!(result.ours_pages, 0);
    assert_eq!(result.theirs_pages, 0);
    assert!(result.per_page_similarity.is_empty());
    assert_eq!(result.overall_similarity, 0.0);
}

#[test]
fn pixel_similarity_formulas_match_ruby() {
    let a = ImageStats {
        width: 100,
        height: 100,
        size: Some(500),
    };
    let b = ImageStats {
        width: 200,
        height: 100,
        size: Some(1000),
    };
    // width diff 100/200 = 0.5, height diff 0 → 1 - 0.25.
    assert!((dimension_similarity(&a, &b) - 0.75).abs() < 1e-12);
    assert!((file_size_similarity(&a, &b) - 0.5).abs() < 1e-12);
    assert!((compare_page_images(Some(&a), Some(&b)) - 0.65).abs() < 1e-12);
    assert_eq!(compare_page_images(Some(&a), Some(&a)), 1.0);
}

#[test]
fn pixel_compare_zero_and_missing_cases() {
    assert_eq!(compare_page_images(None, None), 0.0);
    let valid = ImageStats {
        width: 10,
        height: 10,
        size: Some(100),
    };
    assert_eq!(compare_page_images(Some(&valid), None), 0.0);
    let zero_width = ImageStats {
        width: 0,
        height: 10,
        size: Some(100),
    };
    assert_eq!(compare_page_images(Some(&valid), Some(&zero_width)), 0.0);

    let no_size_a = ImageStats {
        width: 10,
        height: 10,
        size: None,
    };
    let no_size_b = ImageStats {
        width: 10,
        height: 10,
        size: None,
    };
    assert_eq!(file_size_similarity(&no_size_a, &no_size_b), 1.0);
    assert_eq!(file_size_similarity(&valid, &no_size_a), 0.0);
    let zero_size = ImageStats {
        width: 10,
        height: 10,
        size: Some(0),
    };
    assert_eq!(file_size_similarity(&valid, &zero_size), 0.0);
}

#[test]
fn image_stats_reads_png_dimensions_and_reports_missing_files() {
    let missing = ImageStats::read(Path::new("/nonexistent/arrolio.png"));
    assert_eq!(
        missing,
        ImageStats {
            width: 0,
            height: 0,
            size: None
        }
    );

    let path = temp_path("image").with_extension("png");
    {
        let file = fs::File::create(&path).expect("create png");
        let mut encoder = png::Encoder::new(file, 3, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write png header");
        writer
            .write_image_data(&[0u8; 3 * 2 * 4])
            .expect("write png pixels");
        writer.finish().expect("finish png");
    }
    let stats = ImageStats::read(&path);
    assert_eq!(stats.width, 3);
    assert_eq!(stats.height, 2);
    assert!(stats.size.is_some_and(|size| size > 0));
    let _ = fs::remove_file(&path);
}

#[test]
fn pixel_diff_scores_identical_rendered_pdfs_at_one_when_available() {
    if !pdftoppm_available() {
        return;
    }
    let ours = write_fixture_pdf("pixeldiff-ours");
    let theirs = write_fixture_pdf("pixeldiff-theirs");
    let diff = PixelDiff::new(ours.to_string_lossy(), theirs.to_string_lossy()).with_dpi(72);
    let result = diff.call();
    assert_eq!(result.ours_pages, 1, "{result:?}");
    assert_eq!(result.theirs_pages, 1, "{result:?}");
    assert_eq!(result.per_page_similarity.len(), 1, "{result:?}");
    assert_eq!(result.per_page_similarity[0], 1.0);
    assert_eq!(result.overall_similarity, 1.0);

    let _ = fs::remove_file(&ours);
    let _ = fs::remove_file(&theirs);
}
