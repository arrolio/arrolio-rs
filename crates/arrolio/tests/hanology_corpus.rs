//! Hanology acceptance corpus + golden gate (arrolio/design#29, design 13
//! pass 5.2).
//!
//! Three works — 靜夜思 (poetry with pronunciation annotations), 老子 (prose
//! with 王弼 / 河上公 commentary layers and a 白話譯文 translation layer) and
//! 鹽鐵論 (prose with 文學 / 大夫 speaker and commentary layers) — are driven
//! from CHAM JSON through the CHAM adapter, laid out in vertical writing
//! (`tb_rl`) from the `fixtures/hanology/flavor` LayoutSpec (character grid,
//! annotation lanes, scholar layers), annotated through the lane placement
//! pass, lowered to PPS, and rendered to PDF and SVG.
//!
//! Golden artifacts (`<name>.content.json`, `golden/<name>.layout.json`,
//! `golden/<name>.pdf.json`) are regenerated with:
//!
//! ```text
//! ARROLIO_UPDATE_GOLDEN=1 cargo test --test hanology_corpus
//! ```

#[path = "common/schema.rs"]
mod schema;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;

use claricle_pdf::model::{Document as PdfDocument, Value as PdfValue};
use serde_json::{json, Value};

use arrolio::canonical::canonical_json;
use arrolio::cham_adapter;
use arrolio::common::{BoxEdges, Direction, Length, Size, WritingMode};
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content::{annotation_plain_text, Annotation, Block, Content, Inline};
use arrolio::diagnostics::Diagnostic;
use arrolio::diff::diff_json;
use arrolio::engine::layout_flowables;
use arrolio::facade;
use arrolio::flowables::{Flowable, HeadingFlowable, TextFlowable, TextStyle};
use arrolio::layout_spec::LayoutSpec as FlavorLayoutSpec;
use arrolio::layoutspec::{Margins, PageMaster, PageSize};
use arrolio::pps::{lower_psm, AnnotationOpKind, Op, PagePresentation};
use arrolio::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, DocumentInfo, LayoutDocument, Orientation, Run,
    TextBlock, TextDirection,
};
use arrolio::render_pdf::{render_document_with_report, DocumentMetadata, PdfPage};
use arrolio::render_svg::render_svg;
use arrolio::textlayout::vertical::upright;

// ---------------------------------------------------------------------------
// Corpus definition and fixture paths
// ---------------------------------------------------------------------------

struct CorpusItem {
    name: &'static str,
    title: &'static str,
    /// Laid-out text blocks in reading (flow) order: the section heading
    /// followed by the verse lines / prose blocks.
    expected_blocks: &'static [&'static str],
    /// Scholar/annotation layer ids and their layout-spec display names.
    expected_layers: &'static [(&'static str, &'static str)],
    annotation_count: usize,
}

const CORPUS: [CorpusItem; 3] = [
    CorpusItem {
        name: "jingyesi",
        title: "靜夜思",
        expected_blocks: &[
            "靜夜思",
            "床前明月光，",
            "疑是地上霜。",
            "舉頭望明月，",
            "低頭思故鄉。",
        ],
        expected_layers: &[
            ("jingyesi-pron", "靜夜思讀音"),
            ("jingyesi-notes", "靜夜思注釋"),
        ],
        annotation_count: 10,
    },
    CorpusItem {
        name: "laozi",
        title: "老子第一章",
        expected_blocks: &[
            "老子第一章",
            "道可道，非常道；",
            "名可名，非常名。",
            "無名天地之始；",
            "有名萬物之母。",
        ],
        expected_layers: &[
            ("laozi-notes", "老子注"),
            ("wangbi", "王弼註"),
            ("heshanggong", "河上公註"),
            ("laozi-translation", "白話譯文"),
        ],
        annotation_count: 16,
    },
    CorpusItem {
        name: "yantielun",
        title: "鹽鐵論本議",
        expected_blocks: &[
            "本議",
            "大夫曰：鹽鐵之利，所以佐百姓之急。",
            "文學曰：鹽鐵之法，非先王之道也。",
            "大夫曰：邊用不足，故興鹽鐵。",
            "文學曰：寧使邊民貧，不可以利亂義。",
        ],
        expected_layers: &[
            ("yantielun-notes", "鹽鐵論注"),
            ("wenxue", "文學"),
            ("dafu", "大夫"),
        ],
        annotation_count: 10,
    },
];

fn hanology_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("hanology")
}

fn flavor_dir() -> PathBuf {
    hanology_dir().join("flavor")
}

fn content_fixture_path(name: &str) -> PathBuf {
    hanology_dir().join(format!("{name}.content.json"))
}

fn layout_golden_path(name: &str) -> PathBuf {
    hanology_dir()
        .join("golden")
        .join(format!("{name}.layout.json"))
}

fn pdf_golden_path(name: &str) -> PathBuf {
    hanology_dir()
        .join("golden")
        .join(format!("{name}.pdf.json"))
}

fn update_requested() -> bool {
    std::env::var("ARROLIO_UPDATE_GOLDEN").is_ok_and(|value| value == "1")
}

/// Windows checkouts may convert line endings; golden comparison is
/// byte-exact over LF-normalized text.
fn read_golden(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("golden {} readable: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn write_golden(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .unwrap_or_else(|error| panic!("create {}: {error}", parent.display()));
    }
    fs::write(path, contents).unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

// ---------------------------------------------------------------------------
// Content loading
// ---------------------------------------------------------------------------

fn cham_text(name: &str) -> String {
    let path = hanology_dir().join(format!("{name}.cham.json"));
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn cham_content(name: &str) -> Content {
    let content = cham_adapter::from_str(&cham_text(name))
        .unwrap_or_else(|error| panic!("{name}: CHAM JSON converts: {error}"));
    content
        .validate_envelope()
        .unwrap_or_else(|error| panic!("{name}: content envelope valid: {error}"));
    assert!(
        content.diagnostics.is_none(),
        "{name}: CHAM adapter diagnostics: {:?}",
        content.diagnostics
    );
    let value = serde_json::to_value(&content).expect("content serializes");
    if let Err(error) = schema::validate("content", &value) {
        panic!("{name}: content does not validate against content.schema.json: {error}");
    }
    content
}

fn content_from_fixture(name: &str) -> Content {
    let text = read_golden(&content_fixture_path(name));
    let value: Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{name}: content fixture is valid JSON: {error}"));
    if let Err(error) = schema::validate("content", &value) {
        panic!("{name}: content fixture does not validate: {error}");
    }
    serde_json::from_str(&text).expect("content fixture deserializes to Content")
}

// ---------------------------------------------------------------------------
// Content model → flowables (vertical writing)
// ---------------------------------------------------------------------------

fn text_style(spec: &FlavorLayoutSpec, name: &str) -> TextStyle {
    TextStyle::from(&spec.resolve_style(name))
}

fn inline_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Span(span) => out.push_str(&inline_text(&span.inlines)),
            Inline::Link(link) => out.push_str(&inline_text(&link.inlines)),
            Inline::Ruby(ruby) => {
                out.push_str(&inline_text(&ruby.base));
                out.push_str(&inline_text(&ruby.annotation));
            }
            Inline::Xref(xref) => out.push_str(xref.text.as_deref().unwrap_or_default()),
            Inline::NoteRef(note_ref) => out.push_str(&note_ref.annotation_id),
        }
    }
    out
}

fn content_flowables(content: &Content, spec: &FlavorLayoutSpec) -> Vec<Flowable> {
    let mut flowables = Vec::new();
    push_blocks(&content.body, spec, &mut flowables);
    flowables
}

fn push_blocks(blocks: &[Block], spec: &FlavorLayoutSpec, out: &mut Vec<Flowable>) {
    for block in blocks {
        match block {
            Block::Section(section) => {
                let heading = HeadingFlowable::new(
                    inline_text(&section.title),
                    text_style(spec, "heading_1"),
                )
                .with_level(section.level)
                .with_id(section.id.clone());
                out.push(Flowable::Heading(heading));
                push_blocks(&section.blocks, spec, out);
            }
            Block::Stanza(stanza) => push_blocks(&stanza.blocks, spec, out),
            Block::VerseLine(line) => {
                let style = text_style(spec, "verse");
                let text = inline_text(&line.inlines);
                let flowable =
                    TextFlowable::new(vec![style.run(text)], style).with_anchor_id(line.id.clone());
                out.push(Flowable::Text(flowable));
            }
            Block::TextBlock(text_block) => {
                let style = text_style(spec, "body");
                let text = inline_text(&text_block.inlines);
                let flowable = TextFlowable::new(vec![style.run(text)], style)
                    .with_anchor_id(text_block.id.clone());
                out.push(Flowable::Text(flowable));
            }
            Block::Para(paragraph) => {
                let style = text_style(spec, "body");
                let text = inline_text(&paragraph.inlines);
                let flowable = TextFlowable::new(vec![style.run(text)], style)
                    .with_anchor_id(paragraph.id.clone());
                out.push(Flowable::Text(flowable));
            }
            Block::Part(part) => {
                if let Some(title) = &part.title {
                    let heading =
                        HeadingFlowable::new(title.clone(), text_style(spec, "heading_1"))
                            .with_level(2);
                    out.push(Flowable::Heading(heading));
                }
                if let Some(blocks) = &part.blocks {
                    push_blocks(blocks, spec, out);
                }
            }
            other => panic!("unsupported content block in hanology corpus: {other:?}"),
        }
    }
}

/// Projects the flavor `PageTemplate` into the engine's `PageMaster` (the
/// same projection `config_driven_pipeline` and `layout_golden` use).
fn page_master(spec: &FlavorLayoutSpec) -> PageMaster {
    let template = spec.page_template(None).expect("default page template");
    PageMaster {
        size: PageSize::Custom(Size {
            width: template.page_size.0,
            height: template.page_size.1,
        }),
        margins: Margins::Edges(BoxEdges {
            top: Some(Length::Float(template.margins.top)),
            right: Some(Length::Float(template.margins.right)),
            bottom: Some(Length::Float(template.margins.bottom)),
            left: Some(Length::Float(template.margins.left)),
            start: None,
            end: None,
        }),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: template.character_grid,
        furniture: None,
    }
}

fn document_info(content: &Content) -> DocumentInfo {
    DocumentInfo {
        id: content.meta.id.clone(),
        title: content
            .meta
            .title
            .clone()
            .unwrap_or_else(|| "Untitled".to_string()),
        lang: content
            .meta
            .lang
            .clone()
            .unwrap_or_else(|| "zh-Hant".to_string()),
        direction: content.meta.direction.unwrap_or(Direction::Ltr),
    }
}

/// Adds the document-level anchor for `@full` (`NodeRefTarget::Full`) — the
/// engine has no flowable for the whole document, so the gate binds the
/// content meta id to the first laid-out block.
fn add_full_anchor(document: &mut LayoutDocument, content: &Content) {
    let Some(id) = content.meta.id.clone() else {
        return;
    };
    if document
        .anchors
        .iter()
        .any(|anchor| anchor.source.node == id)
    {
        return;
    }
    let Some(first) = document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node != id)
        .cloned()
    else {
        return;
    };
    let end = first
        .glyph_range
        .map(|range| range[1])
        .unwrap_or(first.source.offset_range[1]);
    // The whole-document target has no single box; bind its glyph span to
    // the first glyph of the first laid-out block so lane geometry stays
    // character-sized while the content range covers the document node.
    let glyph_range = first.glyph_range.map(|_| [0, 1]);
    document.anchors.push(Anchor {
        id: Some(format!("anchor-full-{id}")),
        source: AnchorSource {
            node: id.clone(),
            offset_range: [0, end],
        },
        page: first.page,
        box_id: first.box_id,
        glyph_range,
        kind: AnchorKind::Structure,
    });
}

// ---------------------------------------------------------------------------
// Pipeline emission
// ---------------------------------------------------------------------------

struct Emitted {
    content: Content,
    document: LayoutDocument,
    layout_json: String,
    pps: Vec<PagePresentation>,
    pdf: Vec<u8>,
    pdf_diagnostics: Vec<Diagnostic>,
    svgs: Vec<String>,
}

fn emit(item: &CorpusItem) -> Emitted {
    let pipeline = ConfigDrivenPipeline::new(flavor_dir()).expect("hanology flavor loads");
    let spec = &pipeline.layout_spec;
    let content = cham_content(item.name);
    let flowables = content_flowables(&content, spec);
    let master = page_master(spec);
    let info = document_info(&content);
    let mut document = layout_flowables(&master, "body", &flowables, info, None);
    add_full_anchor(&mut document, &content);
    let placement_diagnostics = pipeline.place_annotations(&mut document, &content);
    assert!(
        placement_diagnostics.is_empty(),
        "{}: annotation placement diagnostics: {placement_diagnostics:?}",
        item.name
    );
    let render_diagnostics = pipeline.render_annotations(&mut document, &content);
    assert!(
        render_diagnostics.is_empty(),
        "{}: annotation rendering diagnostics: {render_diagnostics:?}",
        item.name
    );
    let layout_value = serde_json::to_value(&document).expect("layout serializes");
    if let Err(error) = schema::validate("psm", &layout_value) {
        panic!(
            "{}: layout does not validate against psm.schema.json: {error}",
            item.name
        );
    }
    let layout_json = facade::layout_json(&document).expect("layout canonicalizes");
    let mut pps = lower_psm(&document);
    let layers = pipeline.annotation_layer_resources(&content);
    if !layers.is_empty() {
        for page in &mut pps {
            if page.resources.layers.is_some() {
                page.resources.layers = Some(layers.clone());
            }
        }
    }
    let metadata = DocumentMetadata {
        title: content.meta.title.clone(),
        author: content.meta.contributors.as_ref().and_then(|contributors| {
            contributors
                .iter()
                .find(|contributor| contributor.role.as_deref() == Some("author"))
                .map(|contributor| contributor.reference.clone())
        }),
        lang: content.meta.lang.clone(),
        ..DocumentMetadata::default()
    };
    let (pdf, pdf_diagnostics) = {
        let pdf_pages: Vec<PdfPage<'_>> = pps
            .iter()
            .zip(document.pages.iter())
            .map(|(presentation, page)| PdfPage {
                presentation,
                width: page.media_box.width,
                height: page.media_box.height,
            })
            .collect();
        let report = render_document_with_report(&pdf_pages, Some(&metadata), &[])
            .unwrap_or_else(|error| panic!("{}: renders PDF: {error}", item.name));
        (report.bytes, report.diagnostics)
    };
    let svgs = pps
        .iter()
        .zip(document.pages.iter())
        .map(|(presentation, page)| {
            render_svg(presentation, page.media_box.width, page.media_box.height)
        })
        .collect();
    Emitted {
        content,
        document,
        layout_json,
        pps,
        pdf,
        pdf_diagnostics,
        svgs,
    }
}

// ---------------------------------------------------------------------------
// Golden preparation
// ---------------------------------------------------------------------------

fn fnv1a64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn pdf_golden_document(emitted: &Emitted) -> Value {
    json!({
        "bytes": emitted.pdf.len(),
        "fnv1a64": fnv1a64(&emitted.pdf),
        "pages": emitted.pps.len(),
    })
}

/// Rewrites the content fixtures and layout/PDF goldens once when
/// `ARROLIO_UPDATE_GOLDEN=1`; a no-op in the default check mode.
fn prepare_goldens() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if !update_requested() {
            return;
        }
        for item in &CORPUS {
            let content = cham_content(item.name);
            let content_json = facade::content_json(&content).expect("content canonicalizes");
            write_golden(&content_fixture_path(item.name), &content_json);
            let emitted = emit(item);
            write_golden(&layout_golden_path(item.name), &emitted.layout_json);
            let pdf_golden =
                canonical_json(&pdf_golden_document(&emitted)).expect("pdf golden canonicalizes");
            write_golden(&pdf_golden_path(item.name), &format!("{pdf_golden}\n"));
        }
    });
}

// ---------------------------------------------------------------------------
// PDF inspection helpers
// ---------------------------------------------------------------------------

fn parse_pdf(bytes: &[u8]) -> PdfDocument {
    assert!(
        bytes.starts_with(b"%PDF-"),
        "PDF header missing: {:?}",
        &bytes[..bytes.len().min(16)]
    );
    let trimmed = String::from_utf8_lossy(bytes);
    assert!(
        trimmed.trim_end().ends_with("%%EOF"),
        "PDF EOF marker missing"
    );
    assert!(bytes.len() > 1000, "PDF too short: {} bytes", bytes.len());
    claricle_pdf::parse(bytes).expect("rendered PDF parses")
}

fn resolve<'a>(document: &'a PdfDocument, value: &'a PdfValue) -> &'a PdfValue {
    match value {
        PdfValue::Reference { oid, gen } => {
            &document
                .object(*oid, *gen)
                .unwrap_or_else(|| panic!("reference {oid} {gen} resolves"))
                .value
        }
        other => other,
    }
}

fn catalog(document: &PdfDocument) -> &PdfValue {
    let trailer = document.trailer.as_ref().expect("trailer dictionary");
    let root = trailer.get(b"Root").expect("trailer Root");
    resolve(document, root)
}

fn page_objects(document: &PdfDocument) -> Vec<&PdfValue> {
    document
        .objects
        .values()
        .map(|object| &object.value)
        .filter(|value| value.get(b"Type") == Some(&PdfValue::name(b"Page")))
        .collect()
}

fn content_stream(document: &PdfDocument, page: &PdfValue) -> String {
    let contents = resolve(document, page.get(b"Contents").expect("page Contents"));
    let PdfValue::Stream { bytes, .. } = contents else {
        panic!("page content is not a stream: {contents:?}");
    };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Concatenates the character content of every SVG `<text>` element in
/// document order (vertical columns split punctuation into separate runs,
/// so a block's text is not necessarily one element).
fn svg_text_content(svg: &str) -> String {
    let mut out = String::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text ") {
        rest = &rest[start..];
        let Some(open_end) = rest.find('>') else {
            break;
        };
        rest = &rest[open_end + 1..];
        let Some(close) = rest.find("</text>") else {
            break;
        };
        out.push_str(&rest[..close]);
        rest = &rest[close + "</text>".len()..];
    }
    out
}

fn decode_pdf_text_string(value: &PdfValue) -> String {
    match value {
        PdfValue::LiteralString(bytes) | PdfValue::HexString(bytes) => {
            if bytes.starts_with(&[0xFE, 0xFF]) {
                let units: Vec<u16> = bytes[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .collect();
                String::from_utf16(&units).expect("UTF-16BE PDF string")
            } else {
                String::from_utf8_lossy(bytes).into_owned()
            }
        }
        other => panic!("expected a PDF text string, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn committed_content_fixtures_match_the_cham_adapter() {
    prepare_goldens();
    for item in &CORPUS {
        let content = cham_content(item.name);
        let actual = serde_json::to_value(&content).expect("content serializes");
        let golden = content_from_fixture(item.name);
        assert_eq!(golden, content, "{}: content fixture drift", item.name);
        let golden_value: Value =
            serde_json::from_str(&read_golden(&content_fixture_path(item.name)))
                .expect("content fixture JSON");
        let result = diff_json(&golden_value, &actual);
        assert!(
            result.differences.is_empty(),
            "{}: content fixture differs from the CHAM adapter output: {:?} \
             (regenerate with ARROLIO_UPDATE_GOLDEN=1 cargo test --test hanology_corpus)",
            item.name,
            result.differences
        );
    }
}

#[test]
fn committed_layout_goldens_match_the_emitted_layout() {
    prepare_goldens();
    for item in &CORPUS {
        let emitted = emit(item);
        let golden_text = read_golden(&layout_golden_path(item.name));
        let golden: Value =
            serde_json::from_str(&golden_text).expect("layout golden is valid JSON");
        if let Err(error) = schema::validate("psm", &golden) {
            panic!(
                "{}: layout golden does not validate against psm.schema.json: {error}",
                item.name
            );
        }
        let actual: Value =
            serde_json::from_str(&emitted.layout_json).expect("emitted layout JSON parses");
        let result = diff_json(&golden, &actual);
        assert!(
            result.differences.is_empty(),
            "{}: layout golden differs: {:?} \
             (regenerate with ARROLIO_UPDATE_GOLDEN=1 cargo test --test hanology_corpus)",
            item.name,
            result.differences
        );
        assert_eq!(
            golden_text, emitted.layout_json,
            "{}: canonical layout bytes differ from the golden",
            item.name
        );
    }
}

#[test]
fn committed_pdf_digests_match_the_rendered_pdf() {
    prepare_goldens();
    for item in &CORPUS {
        let emitted = emit(item);
        assert!(
            emitted.pdf_diagnostics.is_empty(),
            "{}: unexpected renderer diagnostics: {:?}",
            item.name,
            emitted.pdf_diagnostics
        );
        let golden_text = read_golden(&pdf_golden_path(item.name));
        let golden: Value = serde_json::from_str(&golden_text).expect("pdf golden is valid JSON");
        let actual = pdf_golden_document(&emitted);
        assert_eq!(
            golden, actual,
            "{}: PDF render differs from the golden digest \
             (regenerate with ARROLIO_UPDATE_GOLDEN=1 cargo test --test hanology_corpus)",
            item.name
        );
    }
}

/// Laid-out body text blocks in the `body` region (annotation text blocks are
/// excluded; see [`annotation_blocks`]).
fn text_blocks(document: &LayoutDocument) -> Vec<&TextBlock> {
    document
        .pages
        .iter()
        .flat_map(|page| &page.regions)
        .filter(|region| region.name == "body")
        .flat_map(|region| &region.items)
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) if block.role.as_deref() != Some("annotation") => Some(block),
            _ => None,
        })
        .collect()
}

/// Rendered annotation text blocks (role `annotation`), in page order.
fn annotation_blocks(document: &LayoutDocument) -> Vec<&TextBlock> {
    document
        .pages
        .iter()
        .flat_map(|page| &page.regions)
        .flat_map(|region| &region.items)
        .filter_map(|item| match item {
            BoxItem::TextBlock(block) if block.role.as_deref() == Some("annotation") => Some(block),
            _ => None,
        })
        .collect()
}

fn block_text(block: &TextBlock) -> String {
    block
        .lines
        .iter()
        .flat_map(|line| &line.items)
        .filter_map(|run| match run {
            Run::TextRun(run) => run.text.as_deref(),
            _ => None,
        })
        .collect()
}

fn expected_lane(kind: &str) -> &'static str {
    match kind {
        "pron" | "pinyin" | "bpmf" | "jyutping" | "fanqie" | "zhiyin" | "tone" => "over",
        "commentary" => "margin",
        "translation" | "speaker" => "inline_after",
        "collation" | "variant" => "interlinear",
        "skqs-variant" => "margin",
        "see-also" => "marker",
        _ => "annotation",
    }
}

#[test]
fn corpus_lays_out_vertically_right_to_left_with_placed_annotations() {
    prepare_goldens();
    for item in &CORPUS {
        let emitted = emit(item);
        let document = &emitted.document;
        let content = &emitted.content;
        assert!(
            !document.pages.is_empty(),
            "{}: expected at least one page",
            item.name
        );
        assert!(
            document.diagnostics.is_empty(),
            "{}: unexpected layout diagnostics: {:?}",
            item.name,
            document.diagnostics
        );
        for page in &document.pages {
            assert!(
                page.character_grid.is_some(),
                "{}: page character grid missing",
                item.name
            );
        }

        // Vertically-set text blocks in reading (flow) order: the heading
        // then each verse line / prose block.
        let blocks = text_blocks(document);
        let texts: Vec<String> = blocks.iter().map(|block| block_text(block)).collect();
        let expected: Vec<String> = item
            .expected_blocks
            .iter()
            .map(|text| (*text).to_string())
            .collect();
        assert_eq!(texts, expected, "{}: laid-out block text", item.name);
        assert!(
            blocks.len() >= 2,
            "{}: expected a heading and body blocks",
            item.name
        );

        let mut previous_x: Option<f64> = None;
        for block in &blocks {
            let style = block.style.as_ref().expect("text block style");
            assert_eq!(
                style.writing_mode,
                Some(WritingMode::TbRl),
                "{}: block {} is not tb_rl",
                item.name,
                block.id
            );
            assert!(!block.lines.is_empty(), "{}: empty block", item.name);
            let xs: Vec<f64> = block.lines.iter().map(|line| line.baseline.x).collect();
            assert!(
                xs.windows(2).all(|pair| pair[0] > pair[1]),
                "{}: block {} columns must progress right-to-left: {xs:?}",
                item.name,
                block.id
            );
            if let Some(previous) = previous_x {
                assert!(
                    block.rect.x < previous,
                    "{}: blocks must progress right-to-left ({} at {} after {})",
                    item.name,
                    block.id,
                    block.rect.x,
                    previous
                );
            }
            previous_x = Some(block.rect.x);
            for line in &block.lines {
                for run in &line.items {
                    let Run::TextRun(run) = run else {
                        panic!("{}: expected a text run", item.name);
                    };
                    assert_eq!(run.direction, TextDirection::Ttb);
                    let text = run.text.as_deref().expect("run text");
                    assert!(
                        !text.is_empty(),
                        "{}: empty run in block {}",
                        item.name,
                        block.id
                    );
                    for character in text.chars() {
                        assert_eq!(
                            run.orientation == Orientation::Upright,
                            upright(character),
                            "{}: orientation mismatch for {character:?} in {}",
                            item.name,
                            block.id
                        );
                    }
                    assert_eq!(
                        run.advances.as_ref().map(Vec::len),
                        Some(text.chars().count()),
                        "{}: per-character advances for {text:?}",
                        item.name
                    );
                }
            }
        }
        // The poem/prose text is present in the canonical layout JSON.
        assert!(emitted.layout_json.contains("\"ttb\""));
        assert!(emitted.layout_json.contains("\"tb_rl\""));
        assert!(emitted.layout_json.contains(item.title));

        // Annotation placement.
        let content_annotations: BTreeMap<&str, &Annotation> = content
            .annotations
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|annotation| (annotation.id.as_str(), annotation))
            .collect();
        assert_eq!(
            content_annotations.len(),
            item.annotation_count,
            "{}: fixture annotation count",
            item.name
        );
        assert_eq!(
            document.annotations.len(),
            item.annotation_count,
            "{}: placed annotation count",
            item.name
        );
        let mut placed_layers = BTreeSet::new();
        let anchor_ids: BTreeSet<&str> = document
            .anchors
            .iter()
            .filter_map(|anchor| anchor.id.as_deref())
            .collect();
        for placed in &document.annotations {
            let annotation = content_annotations
                .get(placed.annotation.as_str())
                .unwrap_or_else(|| {
                    panic!("{}: unknown annotation {}", item.name, placed.annotation)
                });
            assert_eq!(placed.kind, annotation.kind);
            assert_eq!(placed.layer, annotation.layer);
            assert_eq!(
                placed.lane,
                expected_lane(&annotation.kind),
                "{}: lane for {} ({})",
                item.name,
                placed.annotation,
                annotation.kind
            );
            assert_eq!(
                placed.orientation,
                Some(Orientation::Upright),
                "{}: orientation for {}",
                item.name,
                placed.annotation
            );
            assert!(
                placed.base_range.is_some(),
                "{}: base range for {}",
                item.name,
                placed.annotation
            );
            assert!(
                anchor_ids.contains(placed.anchor.as_str()),
                "{}: anchor {} missing",
                item.name,
                placed.anchor
            );
            let rect = placed.rect;
            assert!(
                rect.x.is_finite()
                    && rect.y.is_finite()
                    && rect.width.is_finite()
                    && rect.height.is_finite()
                    && rect.width > 0.0
                    && rect.height > 0.0,
                "{}: invalid annotation rect for {}: {rect:?}",
                item.name,
                placed.annotation
            );
            let page = document
                .pages
                .iter()
                .find(|page| {
                    document.anchors.iter().any(|anchor| {
                        anchor.id.as_deref() == Some(placed.anchor.as_str())
                            && anchor.page == page.number
                    })
                })
                .expect("annotation anchor page");
            // Vertical base spans follow the character run down the column,
            // not the whole column height.
            assert!(
                rect.height < page.media_box.height / 2.0,
                "{}: vertical lane rect for {} spans a full column: {rect:?}",
                item.name,
                placed.annotation
            );
            assert!(
                rect.x >= 0.0
                    && rect.y >= 0.0
                    && rect.x + rect.width <= page.media_box.width + 1e-6
                    && rect.y + rect.height <= page.media_box.height + 1e-6,
                "{}: annotation rect for {} leaves the page: {rect:?}",
                item.name,
                placed.annotation
            );
            let anchor = document
                .anchors
                .iter()
                .find(|anchor| anchor.id.as_deref() == Some(placed.anchor.as_str()))
                .unwrap_or_else(|| panic!("{}: anchor {} missing", item.name, placed.anchor));
            let anchor_block = blocks
                .iter()
                .find(|block| block.id.as_str() == anchor.box_id.as_str())
                .unwrap_or_else(|| panic!("{}: anchor block {} missing", item.name, anchor.box_id));
            if placed.lane == "over" {
                // Vertical ruby sits to the right of the base glyph inside
                // the column's line slot.
                let column_right = anchor_block.rect.x + anchor_block.rect.width;
                assert!(
                    rect.x >= anchor_block.rect.x && rect.x + rect.width <= column_right + 1e-6,
                    "{}: over lane for {} escapes the column slot: {rect:?} vs {:?}",
                    item.name,
                    placed.annotation,
                    anchor_block.rect
                );
            }
            let layer = placed.layer.as_deref().unwrap_or_else(|| {
                panic!(
                    "{}: annotation {} has no layer",
                    item.name, placed.annotation
                )
            });
            placed_layers.insert(layer.to_string());
        }
        let expected_layers: BTreeSet<String> = item
            .expected_layers
            .iter()
            .map(|(id, _)| (*id).to_string())
            .collect();
        assert_eq!(
            placed_layers, expected_layers,
            "{}: placed annotation layers",
            item.name
        );

        // Rendered annotation text blocks: one `ann-{id}` block per placed
        // annotation, or two vertical sub-column blocks (`ann-{id}-c1` /
        // `ann-{id}-c2`) for a long `inline_after` annotation. Each block
        // carries its rect, layer and role; vertical column lanes are `ttb`
        // runs with real per-character advances, page-level lanes stay
        // horizontal.
        let rendered: BTreeMap<&str, &TextBlock> = annotation_blocks(document)
            .into_iter()
            .map(|block| (block.id.as_str(), block))
            .collect();
        let mut rendered_count = 0usize;
        for placed in &document.annotations {
            let base_id = arrolio::annotation_lanes::annotation_text_block_id(&placed.annotation);
            let mut blocks: Vec<(String, &TextBlock)> = Vec::new();
            if let Some(block) = rendered.get(base_id.as_str()) {
                blocks.push((base_id.clone(), block));
            }
            for column in [1u32, 2] {
                let column_id = arrolio::annotation_lanes::annotation_column_text_block_id(
                    &placed.annotation,
                    column,
                );
                if let Some(block) = rendered.get(column_id.as_str()) {
                    blocks.push((column_id, block));
                }
            }
            assert!(
                !blocks.is_empty(),
                "{}: missing annotation block {base_id}",
                item.name
            );
            rendered_count += blocks.len();
            let annotation = content_annotations
                .get(placed.annotation.as_str())
                .expect("content annotation");
            let expected_text = annotation_plain_text(annotation).unwrap_or_else(|| {
                panic!(
                    "{}: annotation {} has no text",
                    item.name, placed.annotation
                )
            });
            let split = blocks.len() > 1;
            let mut actual_text = String::new();
            for (block_id, block) in &blocks {
                assert_eq!(block.role.as_deref(), Some("annotation"));
                if split {
                    let rect = block.rect;
                    let lane = placed.rect;
                    assert!(
                        rect.x >= lane.x - 1e-6
                            && rect.y >= lane.y - 1e-6
                            && rect.x + rect.width <= lane.x + lane.width + 1e-6
                            && rect.y + rect.height <= lane.y + lane.height + 1e-6,
                        "{}: split sub-column {block_id} for {} leaves the lane rect: {rect:?} vs {lane:?}",
                        item.name,
                        placed.annotation
                    );
                } else {
                    assert_eq!(block.rect, placed.rect);
                }
                assert_eq!(block.layer, placed.layer);
                assert!(!block.lines.is_empty(), "{}: empty {block_id}", item.name);
                actual_text.push_str(&block_text(block));
                let vertical = matches!(
                    placed.lane.as_str(),
                    "over" | "under" | "interlinear" | "inline_after" | "marker"
                );
                for line in &block.lines {
                    assert!(line.baseline.x.is_finite() && line.baseline.y.is_finite());
                    assert!(line.size.width.is_finite() && line.size.height.is_finite());
                    for run in &line.items {
                        let Run::TextRun(run) = run else {
                            panic!("{}: expected a text run in {block_id}", item.name);
                        };
                        let text = run.text.as_deref().expect("annotation run text");
                        assert!(!text.is_empty(), "{}: empty run in {block_id}", item.name);
                        assert_eq!(
                            run.direction,
                            if vertical {
                                TextDirection::Ttb
                            } else {
                                TextDirection::Ltr
                            },
                            "{}: direction of {} ({}) in {block_id}",
                            item.name,
                            placed.annotation,
                            placed.lane
                        );
                        assert_eq!(
                            run.advances.as_ref().map(Vec::len),
                            Some(text.chars().count()),
                            "{}: per-character advances for {text:?} in {block_id}",
                            item.name
                        );
                        assert!(
                            run.advances.as_ref().is_some_and(|advances| advances
                                .iter()
                                .all(|advance| advance.is_finite() && *advance > 0.0)),
                            "{}: positive advances for {text:?} in {block_id}",
                            item.name
                        );
                    }
                }
            }
            assert_eq!(
                actual_text, expected_text,
                "{}: annotation text for {}",
                item.name, placed.annotation
            );
        }
        assert_eq!(
            rendered.len(),
            rendered_count,
            "{}: every rendered annotation block belongs to a placed annotation",
            item.name
        );
    }
}

#[test]
fn pdf_and_svg_render_deterministically_with_scholar_layers() {
    prepare_goldens();
    for item in &CORPUS {
        let first = emit(item);
        let second = emit(item);
        assert_eq!(
            first.layout_json, second.layout_json,
            "{}: layout JSON is deterministic",
            item.name
        );
        assert_eq!(
            first.pdf, second.pdf,
            "{}: PDF render is deterministic",
            item.name
        );
        assert_eq!(
            first.svgs, second.svgs,
            "{}: SVG render is deterministic",
            item.name
        );

        // PDF structure, text rendering and layered optional content groups.
        let pdf = parse_pdf(&first.pdf);
        let catalog = catalog(&pdf);
        let oc_properties = catalog
            .get(b"OCProperties")
            .unwrap_or_else(|| panic!("{}: catalog has /OCProperties", item.name));
        let Some(PdfValue::Array(ocgs)) = oc_properties.get(b"OCGs") else {
            panic!("{}: /OCProperties has no /OCGs array", item.name);
        };
        assert_eq!(
            ocgs.len(),
            item.expected_layers.len(),
            "{}: one OCG per annotation layer",
            item.name
        );
        let mut ocg_names: BTreeSet<String> = BTreeSet::new();
        for ocg in ocgs {
            let ocg = resolve(&pdf, ocg);
            assert_eq!(ocg.get(b"Type"), Some(&PdfValue::name(b"OCG")));
            let name = ocg
                .get(b"Name")
                .unwrap_or_else(|| panic!("{}: OCG has a /Name", item.name));
            ocg_names.insert(decode_pdf_text_string(name));
        }
        let expected_names: BTreeSet<String> = item
            .expected_layers
            .iter()
            .map(|(_, name)| (*name).to_string())
            .collect();
        assert_eq!(ocg_names, expected_names, "{}: OCG layer names", item.name);

        let pages = page_objects(&pdf);
        assert_eq!(
            pages.len(),
            first.pps.len(),
            "{}: one PDF page per PPS page",
            item.name
        );
        let content = content_stream(&pdf, pages[0]);
        assert!(
            content.contains("0 -1 1 0"),
            "{}: vertical upright text matrix missing",
            item.name
        );
        assert!(content.contains("BT\n"), "{}: no text objects", item.name);
        assert!(
            content.contains(" Tj\n"),
            "{}: no text-showing operators",
            item.name
        );
        let glyph_ops: usize = first
            .pps
            .iter()
            .flat_map(|page| &page.ops)
            .filter(|op| matches!(op, Op::GlyphText { .. }))
            .count();
        assert!(
            glyph_ops > item.annotation_count,
            "{}: expected laid-out text plus annotation text ops",
            item.name
        );
        assert_eq!(
            content.matches("BT\n").count(),
            glyph_ops,
            "{}: every glyph op renders a text object",
            item.name
        );
        let note_annotations = first
            .pps
            .iter()
            .flat_map(|page| &page.ops)
            .filter(|op| {
                matches!(
                    op,
                    Op::BeginAnnotation {
                        kind: AnnotationOpKind::Note,
                        ..
                    }
                )
            })
            .count();
        let rendered_annotation_blocks = annotation_blocks(&first.document);
        let layered_annotation_blocks = rendered_annotation_blocks
            .iter()
            .filter(|block| {
                block
                    .layer
                    .as_deref()
                    .is_some_and(|layer| !layer.is_empty())
            })
            .count();
        assert_eq!(
            note_annotations,
            rendered_annotation_blocks.len(),
            "{}: every rendered annotation block lowers to a note annotation span",
            item.name
        );
        let begin_layers = first
            .pps
            .iter()
            .flat_map(|page| &page.ops)
            .filter(|op| matches!(op, Op::BeginLayer { .. }))
            .count();
        let end_layers = first
            .pps
            .iter()
            .flat_map(|page| &page.ops)
            .filter(|op| matches!(op, Op::EndLayer { .. }))
            .count();
        assert_eq!(
            begin_layers, end_layers,
            "{}: layer spans are balanced",
            item.name
        );
        let layer_markers = content.matches("/OC /MC").count();
        assert_eq!(
            layer_markers, layered_annotation_blocks,
            "{}: every placed annotation renders inside its layer",
            item.name
        );

        // SVG carries the vertical text and the scholar layer groups.
        assert_eq!(first.svgs.len(), first.pps.len());
        let svg = &first.svgs[0];
        assert!(svg.ends_with("</svg>\n"), "{}: SVG envelope", item.name);
        for (layer, name) in item.expected_layers {
            assert!(
                svg.contains(&format!("data-layer=\"{layer}\"")),
                "{}: SVG missing layer group {layer}",
                item.name
            );
            assert!(
                svg.contains(&format!("data-layer-name=\"{name}\"")),
                "{}: SVG missing layer name {name}",
                item.name
            );
        }
        let expected_text: String = item.expected_blocks.concat();
        assert!(
            svg_text_content(svg).starts_with(&expected_text),
            "{}: SVG text content does not start with the laid-out corpus text",
            item.name
        );
    }
}

#[test]
fn emitting_the_corpus_twice_is_byte_identical() {
    prepare_goldens();
    for item in &CORPUS {
        let first = emit(item);
        let second = emit(item);
        assert_eq!(first.layout_json, second.layout_json);
        assert_eq!(first.pdf, second.pdf);
        assert_eq!(first.svgs, second.svgs);
        assert_eq!(first.pps, second.pps);
    }
}
