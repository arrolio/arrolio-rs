//! Page-range rendering: `RenderOptions.page_range` slices the lowered
//! pages (renumbering heading entries), `ConfigDrivenPipeline::render_pages`
//! / `render_page` and the CLI `--pages` option expose it, and out-of-range
//! requests are rejected.

use std::path::PathBuf;
use std::process::Command;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::facade;
use arrolio::render_pdf::{PageRange, RenderOptions};

fn flavor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample")
}

fn multi_page_xml() -> String {
    let mut body = String::new();
    for section in 1..=8 {
        body.push_str(&format!(
            "<clause id=\"c{section}\">\n<fmt-title depth=\"1\"><semx element=\"autonum\">{section}</semx><tab/><semx element=\"title\">Section {section}</semx></fmt-title>\n"
        ));
        for paragraph in 0..40 {
            body.push_str(&format!(
                "<p>Paragraph {paragraph} of section {section}. Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.</p>\n"
            ));
        }
        body.push_str("</clause>\n");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<doc xmlns=\"https://example.org/ns\" type=\"presentation\">\n  <bibdata type=\"standard\">\n    <title language=\"en\" type=\"main\">Page range test</title>\n    <docidentifier>TEST 2</docidentifier>\n    <edition>1</edition>\n  </bibdata>\n  <sections>\n{body}  </sections>\n</doc>\n"
    )
}

fn pdf_page_count(bytes: &[u8]) -> usize {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let expected = eikogram_pdf::model::Value::name(b"Page".to_vec());
    document
        .objects
        .values()
        .filter(|object| object.value.get(b"Type") == Some(&expected))
        .count()
}

#[test]
fn page_range_parse_accepts_the_documented_forms() {
    assert_eq!(PageRange::parse("5").unwrap(), PageRange::new(5, 5));
    assert_eq!(PageRange::parse("2-4").unwrap(), PageRange::new(2, 4));
    assert_eq!(PageRange::parse(" 2 - 4 ").unwrap(), PageRange::new(2, 4));
    assert_eq!(PageRange::parse("2-").unwrap(), PageRange::new(2, u32::MAX));
    assert_eq!(PageRange::parse("-3").unwrap(), PageRange::new(1, 3));
    assert_eq!(PageRange::parse(" 7 ").unwrap(), PageRange::new(7, 7));
}

#[test]
fn page_range_parse_rejects_invalid_forms() {
    for input in ["", "0", "0-2", "4-2", "abc", "-", "1-2-3", "2-x", "x-2"] {
        assert!(
            PageRange::parse(input).is_err(),
            "range {input:?} should be rejected"
        );
    }
}

#[test]
fn page_range_indices_resolve_and_reject_out_of_range() {
    assert_eq!(PageRange::new(2, 4).indices(5).unwrap(), (1, 4));
    assert_eq!(PageRange::new(2, u32::MAX).indices(5).unwrap(), (1, 5));
    assert_eq!(PageRange::new(1, 5).indices(5).unwrap(), (0, 5));
    assert!(PageRange::new(6, 6).indices(5).is_err());
    assert!(PageRange::new(1, 6).indices(5).is_err());
    assert!(PageRange::new(1, 1).indices(0).is_err());
}

#[test]
fn render_pages_returns_only_the_selected_pages() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let xml = multi_page_xml();
    let metadata = Metadata::new();
    let full = pipeline.render(&xml, &metadata).expect("renders full PDF");
    let page_count = pdf_page_count(&full);
    assert!(
        page_count >= 4,
        "expected a multi-page document, got {page_count}"
    );

    let range = PageRange::parse("2-3").unwrap();
    let pdf = pipeline
        .render_pages(&xml, &metadata, range)
        .expect("renders page range");
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(pdf_page_count(&pdf), 2, "range 2-3 gives two pages");
    let again = pipeline
        .render_pages(&xml, &metadata, range)
        .expect("renders page range again");
    assert_eq!(pdf, again, "page-range render is deterministic");

    let single = pipeline
        .render_page(&xml, &metadata, 2)
        .expect("renders page 2");
    assert_eq!(pdf_page_count(&single), 1);
    assert_eq!(
        single,
        pipeline
            .render_pages(&xml, &metadata, PageRange::new(2, 2))
            .unwrap(),
        "render_page is a one-page range"
    );

    let open_ended = PageRange::parse("2-").unwrap();
    let tail = pipeline
        .render_pages(&xml, &metadata, open_ended)
        .expect("renders open-ended range");
    assert_eq!(pdf_page_count(&tail), page_count - 1);

    // The full render uses no page range.
    let options = RenderOptions::default();
    assert_eq!(options.page_range, None);
}

#[test]
fn render_pages_rejects_out_of_range_requests() {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("pipeline loads");
    let xml = multi_page_xml();
    let metadata = Metadata::new();
    let full = pipeline.render(&xml, &metadata).expect("renders full PDF");
    let page_count = u32::try_from(pdf_page_count(&full)).expect("page count fits");
    let error = pipeline
        .render_pages(
            &xml,
            &metadata,
            PageRange::new(page_count + 1, page_count + 1),
        )
        .expect_err("out-of-range request is rejected");
    let message = error.to_string();
    assert!(
        message.contains("outside") && message.contains("page document"),
        "unexpected error: {message}"
    );
    let report = facade::render_pdf_report_for_pages(
        &xml,
        &pipeline,
        &metadata,
        arrolio::render_pdf::PdfConformance::None,
        Some(PageRange::new(1, page_count + 1)),
    );
    assert!(report.is_err());
}

#[test]
fn cli_render_pages_option_limits_the_pdf_and_validates() {
    let temp = std::env::temp_dir().join(format!("arrolio-page-range-{}", std::process::id()));
    std::fs::create_dir_all(&temp).expect("temp dir");
    let xml_path = temp.join("input.xml");
    std::fs::write(&xml_path, multi_page_xml()).expect("xml writes");
    let pdf_path = temp.join("range.pdf");
    let flavor = flavor_dir();

    let output = Command::new(env!("CARGO_BIN_EXE_arrolio"))
        .args([
            "render",
            "--flavor",
            flavor.to_str().unwrap(),
            xml_path.to_str().unwrap(),
            "--pages",
            "2-3",
            "-o",
            pdf_path.to_str().unwrap(),
        ])
        .output()
        .expect("arrolio binary runs");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(&pdf_path).expect("PDF written");
    assert_eq!(pdf_page_count(&bytes), 2);

    let invalid = Command::new(env!("CARGO_BIN_EXE_arrolio"))
        .args([
            "render",
            "--flavor",
            flavor.to_str().unwrap(),
            xml_path.to_str().unwrap(),
            "--pages",
            "4-2",
        ])
        .output()
        .expect("arrolio binary runs");
    assert_eq!(invalid.status.code(), Some(2), "usage error exit code");

    let unsupported = Command::new(env!("CARGO_BIN_EXE_arrolio"))
        .args([
            "render",
            "--flavor",
            flavor.to_str().unwrap(),
            xml_path.to_str().unwrap(),
            "--format",
            "html",
            "--pages",
            "1",
        ])
        .output()
        .expect("arrolio binary runs");
    assert_eq!(unsupported.status.code(), Some(2));

    let _ = std::fs::remove_dir_all(&temp);
}
