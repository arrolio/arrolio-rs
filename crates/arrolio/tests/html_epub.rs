use arrolio::common::{Direction, ImageRef, Point, Rect};
use arrolio::content::{
    Block, Construct, Content, Definition, Example, Figure, FigureContent, Formula, Inline, Link,
    List, ListItem, Meta, Note, NoteRef, Para, Part, Ruby, Section, Span, Stanza, Table, TableCell,
    TableRow, TextBlock, TextInline, VerseLine, Xref, XrefTarget,
};
use arrolio::epub::{
    render_epub, render_epub_with, render_fixed_layout_epub, render_fixed_layout_epub_from_psm,
    EpubMetadata, EpubOptions, DEFAULT_MODIFIED,
};
use arrolio::pps::{
    DrawBody, GlyphRun, Op, PagePresentation, PageRef, Resources, ShapeDraw, ShapeKind,
};
use arrolio::psm::{LayoutDocument, Orientation, TextDirection};
use arrolio::render_html::{
    fixed_layout_pages_from_psm, render_fixed_layout_html, render_fixed_layout_html_from_psm,
    render_html, render_reflowable_body, render_reflowable_html, render_reflowable_html_with,
    FixedLayoutHtmlOptions, FixedLayoutPage, ReflowableHtmlOptions,
};
use std::collections::BTreeMap;

fn text(value: &str) -> Inline {
    Inline::Text(TextInline {
        text: value.to_string(),
    })
}

fn para(id: &str, inlines: Vec<Inline>) -> Block {
    Block::Para(Para {
        id: id.to_string(),
        inlines,
    })
}

fn section(id: &str, level: u32, title: &str, blocks: Vec<Block>) -> Block {
    Block::Section(Section {
        id: id.to_string(),
        level,
        level_name: None,
        index: None,
        label: None,
        title: vec![text(title)],
        blocks,
    })
}

fn sample_content() -> Content {
    let rich_inlines = vec![
        text("Hello <world> & friends. "),
        Inline::Span(Span {
            id: Some("sp-1".to_string()),
            role: "emphasis".to_string(),
            inlines: vec![text("emphasized")],
        }),
        Inline::Link(Link {
            target: "https://example.org/?a=1&b=2".to_string(),
            inlines: vec![text("link")],
        }),
        Inline::Xref(Xref {
            target: XrefTarget::Text("sec-1".to_string()),
            text: Some("see section 1".to_string()),
        }),
        Inline::NoteRef(NoteRef {
            annotation_id: "ann-1".to_string(),
        }),
        Inline::Ruby(Ruby {
            base: vec![text("漢")],
            annotation: vec![text("かん")],
        }),
    ];
    let list_items = vec![
        ListItem {
            id: "li-1".to_string(),
            blocks: None,
            inlines: Some(vec![text("first")]),
        },
        ListItem {
            id: "li-2".to_string(),
            blocks: Some(vec![para("li-para", vec![text("second")])]),
            inlines: None,
        },
    ];
    let table = Table {
        id: "table-1".to_string(),
        header_rows: Some(1),
        rows: vec![
            TableRow {
                id: "row-1".to_string(),
                cells: vec![
                    TableCell {
                        id: "cell-1".to_string(),
                        blocks: None,
                        inlines: Some(vec![text("Head")]),
                        colspan: None,
                        rowspan: None,
                    },
                    TableCell {
                        id: "cell-2".to_string(),
                        blocks: None,
                        inlines: Some(vec![text("Span")]),
                        colspan: Some(2),
                        rowspan: None,
                    },
                ],
            },
            TableRow {
                id: "row-2".to_string(),
                cells: vec![
                    TableCell {
                        id: "cell-3".to_string(),
                        blocks: None,
                        inlines: Some(vec![text("Body")]),
                        colspan: None,
                        rowspan: Some(2),
                    },
                    TableCell {
                        id: "cell-4".to_string(),
                        blocks: Some(vec![para("cell-para", vec![text("Cell block")])]),
                        inlines: None,
                        colspan: None,
                        rowspan: None,
                    },
                ],
            },
        ],
    };
    let mut construct_data = serde_json::Map::new();
    construct_data.insert(
        "text".to_string(),
        serde_json::Value::String("Warning!".to_string()),
    );

    let nested = section(
        "sec-2",
        2,
        "Nested",
        vec![para("para-2", vec![text("Nested paragraph")])],
    );
    let body = vec![
        section(
            "sec-1",
            1,
            "Intro & <Overview>",
            vec![
                nested,
                para("para-1", rich_inlines),
                Block::List(List {
                    id: "list-1".to_string(),
                    ordered: Some(false),
                    items: list_items.clone(),
                }),
                Block::List(List {
                    id: "list-2".to_string(),
                    ordered: Some(true),
                    items: list_items,
                }),
                Block::Table(table),
                Block::Figure(Figure {
                    id: "fig-1".to_string(),
                    content: FigureContent::Image(ImageRef {
                        resource: "images/a.png".to_string(),
                        alt: Some("A & B".to_string()),
                        width: Some(10.0),
                        height: Some(20.0),
                    }),
                    caption: Some(vec![text("Caption")]),
                }),
                Block::Figure(Figure {
                    id: "fig-2".to_string(),
                    content: FigureContent::Drawing {
                        drawing: "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"10\" height=\"10\"/></svg>"
                            .to_string(),
                    },
                    caption: None,
                }),
                Block::Formula(Formula {
                    id: "formula-1".to_string(),
                    mathml: "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math>"
                        .to_string(),
                }),
                Block::Note(Note {
                    id: "note-1".to_string(),
                    blocks: vec![para("note-para", vec![text("A note")])],
                }),
                Block::Example(Example {
                    id: "example-1".to_string(),
                    blocks: vec![para("example-para", vec![text("An example")])],
                }),
                Block::Definition(Definition {
                    id: "definition-1".to_string(),
                    term: vec![text("Term")],
                    blocks: vec![para("def-para", vec![text("Meaning")])],
                }),
                Block::Stanza(Stanza {
                    id: "stanza-1".to_string(),
                    blocks: vec![Block::VerseLine(VerseLine {
                        id: "verse-1".to_string(),
                        inlines: vec![text("line one")],
                    })],
                }),
                Block::TextBlock(TextBlock {
                    id: "tb-1".to_string(),
                    inlines: vec![text("text block")],
                }),
                Block::Construct(Construct {
                    id: "construct-1".to_string(),
                    role: "admonition".to_string(),
                    data: Some(construct_data),
                }),
            ],
        ),
        Block::Part(Part {
            id: "part-1".to_string(),
            number: 1,
            group: None,
            title: Some("Part One".to_string()),
            source: None,
            blocks: Some(vec![para("part-para", vec![text("Part body")])]),
        }),
    ];

    Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            id: Some("sample-book".to_string()),
            title: Some("Sample <Book>".to_string()),
            lang: Some("en".to_string()),
            direction: Some(Direction::Ltr),
            genre: None,
            contributors: None,
            extra: serde_json::Map::new(),
        },
        body,
        annotations: None,
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

struct ZipEntry {
    name: String,
    method: u16,
    extra_len: u16,
    crc: u32,
    data: Vec<u8>,
}

fn read_zip(bytes: &[u8]) -> Vec<ZipEntry> {
    let mut entries = Vec::new();
    let mut offset = 0usize;
    while offset + 30 <= bytes.len() && read_u32(bytes, offset) == 0x0403_4b50 {
        let method = read_u16(bytes, offset + 8);
        let crc = read_u32(bytes, offset + 14);
        let compressed_size = read_u32(bytes, offset + 18) as usize;
        let uncompressed_size = read_u32(bytes, offset + 22) as usize;
        let name_len = read_u16(bytes, offset + 26) as usize;
        let extra_len = read_u16(bytes, offset + 28);
        let name_start = offset + 30;
        let name = String::from_utf8(bytes[name_start..name_start + name_len].to_vec())
            .expect("utf-8 zip entry name");
        let data_start = name_start + name_len + usize::from(extra_len);
        let data = bytes[data_start..data_start + compressed_size].to_vec();
        assert_eq!(compressed_size, uncompressed_size, "entries are stored");
        entries.push(ZipEntry {
            name,
            method,
            extra_len,
            crc,
            data,
        });
        offset = data_start + compressed_size;
    }
    let eocd = bytes.len() - 22;
    assert_eq!(read_u32(bytes, eocd), 0x0605_4b50, "EOCD signature");
    assert_eq!(
        usize::from(read_u16(bytes, eocd + 10)),
        entries.len(),
        "EOCD entry count"
    );
    assert_eq!(
        read_u32(bytes, eocd + 16) as usize,
        offset,
        "central directory offset"
    );
    entries
}

fn entry<'a>(entries: &'a [ZipEntry], name: &str) -> &'a ZipEntry {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("missing zip entry {name}"))
}

fn entry_text(entries: &[ZipEntry], name: &str) -> String {
    String::from_utf8(entry(entries, name).data.clone()).expect("utf-8 entry")
}

fn sample_presentation(number: u32) -> PagePresentation {
    let mut fonts = BTreeMap::new();
    fonts.insert(
        "F1".to_string(),
        arrolio::pps::FontResource {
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
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: "0.1.0".to_string(),
        page: PageRef {
            number,
            page_master: None,
        },
        ops: vec![
            Op::Draw {
                body: DrawBody::Shape(ShapeDraw {
                    shape: ShapeKind::Rect,
                    rect: Rect {
                        x: 10.0,
                        y: 20.0,
                        width: 30.0,
                        height: 5.0,
                    },
                    style: None,
                }),
            },
            Op::GlyphText {
                run: GlyphRun {
                    font: "F1".to_string(),
                    glyphs: None,
                    text: Some(format!("Page {number}")),
                    advances: vec![7.0],
                    offsets: None,
                    direction: TextDirection::Ltr,
                    orientation: Orientation::Upright,
                    baseline: Point { x: 12.0, y: 34.0 },
                    size: Some(10.0),
                    style: None,
                    decorations: None,
                    id: None,
                    anchors: None,
                    variation_selectors: None,
                },
            },
        ],
        resources: Resources {
            fonts: Some(fonts),
            images: Some(BTreeMap::new()),
            colours: None,
            layers: None,
        },
        character_grid: None,
    }
}

#[test]
fn reflowable_html_projects_semantic_structure() {
    let content = sample_content();
    let html = render_reflowable_html(&content);

    assert!(html.starts_with("<!DOCTYPE html>\n"));
    assert!(html.contains("<html lang=\"en\" dir=\"ltr\">"));
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(html.contains("<title>Sample &lt;Book&gt;</title>"));

    // Sections and clamped heading levels.
    assert!(html.contains(
        "<section id=\"sec-1\" class=\"section\" data-level=\"1\">\n<h1>Intro &amp; &lt;Overview&gt;</h1>"
    ));
    assert!(
        html.contains("<section id=\"sec-2\" class=\"section\" data-level=\"2\">\n<h2>Nested</h2>")
    );

    // Paragraph and inline projections.
    assert!(html.contains("<p id=\"para-1\">Hello &lt;world&gt; &amp; friends. "));
    assert!(html
        .contains("<span class=\"emphasis\" data-role=\"emphasis\" id=\"sp-1\">emphasized</span>"));
    assert!(html.contains("<a href=\"https://example.org/?a=1&amp;b=2\">link</a>"));
    assert!(
        html.contains("<a class=\"xref\" href=\"#sec-1\" data-target=\"sec-1\">see section 1</a>")
    );
    assert!(html
        .contains("<a class=\"noteref\" href=\"#ann-1\" data-annotation-id=\"ann-1\">ann-1</a>"));
    assert!(html.contains("<ruby><rb>漢</rb><rt>かん</rt></ruby>"));

    // Lists (unordered and ordered).
    assert!(html.contains("<ul id=\"list-1\">\n<li id=\"li-1\">first</li>"));
    assert!(html.contains("<li id=\"li-2\"><p id=\"li-para\">second</p>\n</li>"));
    assert!(html.contains("<ol id=\"list-2\">"));

    // Table with thead/tbody, th, colspan and rowspan.
    assert!(html.contains("<table id=\"table-1\">\n<thead>"));
    assert!(html.contains("<th id=\"cell-1\" scope=\"col\">Head</th>"));
    assert!(html.contains("<th id=\"cell-2\" colspan=\"2\" scope=\"col\">Span</th>"));
    assert!(html.contains("<tbody>"));
    assert!(html.contains("<td id=\"cell-3\" rowspan=\"2\">Body</td>"));
    assert!(html.contains("<td id=\"cell-4\"><p id=\"cell-para\">Cell block</p>\n</td>"));

    // Figures: raster image with alt, inline SVG drawing, captions.
    assert!(html.contains("<figure id=\"fig-1\">\n<img src=\"images/a.png\" alt=\"A &amp; B\"/>"));
    assert!(html.contains("<figcaption>Caption</figcaption>"));
    assert!(html.contains("<figure id=\"fig-2\">\n<svg xmlns=\"http://www.w3.org/2000/svg\">"));

    // Formula MathML pass-through, note, example, definition.
    assert!(html.contains(
        "<div id=\"formula-1\" class=\"formula\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math></div>"
    ));
    assert!(html.contains("<aside id=\"note-1\" class=\"note\">"));
    assert!(html.contains("<aside id=\"example-1\" class=\"example\">"));
    assert!(html
        .contains("<dl id=\"definition-1\">\n<dt>Term</dt>\n<dd>\n<p id=\"def-para\">Meaning</p>"));

    // Verse, stanza, text block, part, construct.
    assert!(html.contains("<div id=\"stanza-1\" class=\"stanza\">"));
    assert!(html.contains("<div id=\"verse-1\" class=\"verse-line\">line one</div>"));
    assert!(html.contains("<div id=\"tb-1\" class=\"text-block\">text block</div>"));
    assert!(html.contains(
        "<section id=\"part-1\" class=\"part\" data-number=\"1\">\n<h1 class=\"part-title\">Part One</h1>"
    ));
    assert!(html.contains(
        "<div id=\"construct-1\" class=\"construct\" data-role=\"admonition\">Warning!</div>"
    ));

    // TOC nav from headings.
    assert!(html.contains("<nav class=\"toc\" aria-label=\"Table of contents\">"));
    assert!(html.contains(
        "<li class=\"toc-level-1\"><a href=\"#sec-1\">Intro &amp; &lt;Overview&gt;</a></li>"
    ));
    assert!(html.contains("<li class=\"toc-level-2\"><a href=\"#sec-2\">Nested</a></li>"));
    assert!(html.contains("<li class=\"toc-level-1\"><a href=\"#part-1\">Part One</a></li>"));

    // Escaping and the layout boundary.
    assert!(html.contains("&lt;world&gt;"));
    assert!(!html.contains("<world>"));
    assert!(!html.contains("position:absolute"));
    assert!(!html.contains("position: absolute"));
    assert!(!html.contains("<style>"));
}

#[test]
fn reflowable_html_clamps_heading_levels() {
    let content = Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            title: Some("Levels".to_string()),
            lang: Some("en".to_string()),
            ..Meta::default()
        },
        body: vec![
            section("deep", 9, "Deep", vec![]),
            section("shallow", 0, "Shallow", vec![]),
        ],
        annotations: None,
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    };
    let html = render_reflowable_html(&content);
    assert!(html.contains("<h6>Deep</h6>"));
    assert!(html.contains("<h1>Shallow</h1>"));
    assert!(!html.contains("<h9>"));
    assert!(!html.contains("<h0>"));
}

#[test]
fn reflowable_html_embeds_css_and_honours_options() {
    let content = sample_content();
    let options = ReflowableHtmlOptions {
        css: Some("body { font-family: serif; }".to_string()),
        ..ReflowableHtmlOptions::default()
    };
    let html = render_reflowable_html_with(&content, &options);
    assert!(html.contains("<style>\nbody { font-family: serif; }\n</style>"));
    assert!(html.contains("<nav class=\"toc\""));

    let no_toc = ReflowableHtmlOptions {
        toc: false,
        title: Some("Override Title".to_string()),
        lang: Some("fr".to_string()),
        ..ReflowableHtmlOptions::default()
    };
    let html = render_reflowable_html_with(&content, &no_toc);
    assert!(!html.contains("<nav class=\"toc\""));
    assert!(html.contains("<html lang=\"fr\" dir=\"ltr\">"));
    assert!(html.contains("<title>Override Title</title>"));
    assert!(!html.contains("<style>"));

    // The bare body fragment contains the same semantic blocks but no wrapper.
    let body = render_reflowable_body(&content);
    assert!(body.contains("<section id=\"sec-1\""));
    assert!(!body.contains("<!DOCTYPE html>"));
    assert!(!body.contains("position:absolute"));
}

#[test]
fn fixed_layout_html_document_retains_psm_geometry() {
    let pages = vec![
        FixedLayoutPage::new(sample_presentation(1), 200.0, 100.0),
        FixedLayoutPage::new(sample_presentation(2), 300.0, 150.0),
    ];
    let options = FixedLayoutHtmlOptions {
        title: "Fixed Book".to_string(),
        lang: "en".to_string(),
        css: Some(".arrolio-page { margin: 0 auto; }".to_string()),
    };
    let html = render_fixed_layout_html(&pages);
    assert!(html.starts_with("<!DOCTYPE html>\n"));
    assert!(html.contains("<html lang=\"und\">"));
    assert!(html.contains("<title>Fixed Layout</title>"));
    assert!(html.contains("<div class=\"arrolio-fixed-layout\">"));
    assert!(html.contains(
        "data-page=\"1\" style=\"position:relative;width:200pt;height:100pt;overflow:hidden\""
    ));
    assert!(html.contains(
        "data-page=\"2\" style=\"position:relative;width:300pt;height:150pt;overflow:hidden\""
    ));
    assert!(html.contains(
        "<div style=\"position:absolute;left:10pt;top:20pt;width:30pt;height:5pt;background:transparent;\"></div>"
    ));
    assert!(html.contains("font-family:'Times-Roman';font-size:10pt"));
    assert!(html.contains("Page 1"));

    let with_options = arrolio::render_html::render_fixed_layout_html_with(&pages, &options);
    assert!(with_options.contains("<title>Fixed Book</title>"));
    assert!(with_options.contains("<style>\n.arrolio-page { margin: 0 auto; }\n</style>"));

    // PSM fixture drives per-page geometry from the media box.
    let psm: LayoutDocument = serde_json::from_str(include_str!(
        "../../../schemas/fixtures/psm/valid-minimal.json"
    ))
    .expect("valid PSM fixture");
    let pages = fixed_layout_pages_from_psm(&psm);
    assert_eq!(pages.len(), psm.pages.len());
    for (fixed, page) in pages.iter().zip(psm.pages.iter()) {
        assert_eq!(fixed.width, page.media_box.width);
        assert_eq!(fixed.height, page.media_box.height);
    }
    let html = render_fixed_layout_html_from_psm(&psm);
    assert!(html.contains("<title>Minimal document</title>"));
    let page = &psm.pages[0];
    assert!(html.contains(&format!(
        "width:{}pt;height:{}pt",
        page.media_box.width, page.media_box.height
    )));
    assert!(html.contains(&format!("data-page=\"{}\"", page.number)));
}

#[test]
fn reflowable_epub_zip_structure_metadata_and_nav() {
    let content = sample_content();
    let bytes = render_epub(&content).expect("epub bytes");
    let entries = read_zip(&bytes);
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "mimetype",
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/content.xhtml",
            "OEBPS/style.css",
        ]
    );

    let mimetype = &entries[0];
    assert_eq!(mimetype.method, 0, "mimetype is stored");
    assert_eq!(mimetype.extra_len, 0, "mimetype has no extra field");
    assert_eq!(mimetype.data, b"application/epub+zip");
    assert_eq!(mimetype.crc, 0x2cab_616f);

    let container = entry_text(&entries, "META-INF/container.xml");
    assert!(container.contains("full-path=\"OEBPS/content.opf\""));
    assert!(container.contains("media-type=\"application/oebps-package+xml\""));

    let opf = entry_text(&entries, "OEBPS/content.opf");
    assert!(opf.contains("<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\""));
    assert!(opf.contains("<dc:identifier id=\"pub-id\">urn:arrolio:sample-book</dc:identifier>"));
    assert!(opf.contains("<dc:title>Sample &lt;Book&gt;</dc:title>"));
    assert!(opf.contains("<dc:language>en</dc:language>"));
    assert!(opf.contains("<meta property=\"dcterms:modified\">2000-01-01T00:00:00Z</meta>"));
    assert!(opf.contains("property=\"schema:accessMode\""));
    assert!(opf.contains("property=\"schema:accessModeSufficient\""));
    assert!(opf.contains("property=\"schema:accessibilityFeature\""));
    assert!(opf.contains("property=\"schema:accessibilityHazard\""));
    assert!(opf.contains("property=\"schema:accessibilitySummary\""));
    assert!(opf.contains("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>"));
    assert!(opf.contains(
        "<item id=\"content\" href=\"content.xhtml\" media-type=\"application/xhtml+xml\"/>"
    ));
    assert!(opf.contains("<item id=\"style\" href=\"style.css\" media-type=\"text/css\"/>"));
    assert!(opf.contains("<itemref idref=\"nav\"/>"));
    assert!(opf.contains("<itemref idref=\"content\"/>"));
    assert!(!opf.contains("rendition:layout"));

    let nav = entry_text(&entries, "OEBPS/nav.xhtml");
    assert!(nav.contains("xmlns:epub=\"http://www.idpf.org/2007/ops\""));
    assert!(nav.contains("<nav epub:type=\"toc\" id=\"toc\">"));
    assert!(nav.contains("<a href=\"content.xhtml#sec-1\">Intro &amp; &lt;Overview&gt;</a>"));
    assert!(nav.contains("<a href=\"content.xhtml#sec-2\">Nested</a>"));
    assert!(nav.contains("<a href=\"content.xhtml#part-1\">Part One</a>"));

    let content_xhtml = entry_text(&entries, "OEBPS/content.xhtml");
    assert!(content_xhtml.contains("xmlns=\"http://www.w3.org/1999/xhtml\""));
    assert!(content_xhtml.contains("<title>Sample &lt;Book&gt;</title>"));
    assert!(
        content_xhtml.contains("<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>")
    );
    assert!(content_xhtml.contains("<section id=\"sec-1\" class=\"section\""));
    assert!(content_xhtml.contains("<table id=\"table-1\">"));
    assert!(content_xhtml.contains("&lt;world&gt;"));
    assert!(!content_xhtml.contains("<nav class=\"toc\""));
    assert!(!content_xhtml.contains("position:absolute"));
    assert!(!nav.contains("position:absolute"));

    let css = entry_text(&entries, "OEBPS/style.css");
    assert!(css.contains("body { margin: 1em; }"));
    assert!(!css.contains("position:absolute"));

    // Deterministic output.
    let again = render_epub(&content).expect("epub bytes again");
    assert_eq!(bytes, again);
}

#[test]
fn reflowable_epub_options_override_metadata_css_and_toc() {
    let content = sample_content();
    let options = EpubOptions {
        metadata: EpubMetadata {
            identifier: "urn:isbn:9780000000000".to_string(),
            title: "Custom & Title".to_string(),
            language: "zh-Hant".to_string(),
            modified: "2024-01-02T03:04:05Z".to_string(),
        },
        css: Some("p { color: red; }".to_string()),
        toc: false,
    };
    let bytes = render_epub_with(&content, &options).expect("epub bytes");
    let entries = read_zip(&bytes);
    let opf = entry_text(&entries, "OEBPS/content.opf");
    assert!(opf.contains("<dc:identifier id=\"pub-id\">urn:isbn:9780000000000</dc:identifier>"));
    assert!(opf.contains("<dc:title>Custom &amp; Title</dc:title>"));
    assert!(opf.contains("<dc:language>zh-Hant</dc:language>"));
    assert!(opf.contains("<meta property=\"dcterms:modified\">2024-01-02T03:04:05Z</meta>"));
    assert_eq!(entry_text(&entries, "OEBPS/style.css"), "p { color: red; }");

    let nav = entry_text(&entries, "OEBPS/nav.xhtml");
    assert!(!nav.contains("content.xhtml#sec-1"));
    assert!(nav.contains("<a href=\"content.xhtml\">Custom &amp; Title</a>"));
}

#[test]
fn epub_metadata_defaults_are_deterministic() {
    let mut content = sample_content();
    content.meta.id = None;
    let metadata = EpubMetadata::from_content(&content);
    assert!(metadata.identifier.starts_with("urn:arrolio:doc:"));
    assert_eq!(metadata.modified, DEFAULT_MODIFIED);
    assert_eq!(metadata.title, "Sample <Book>");
    assert_eq!(metadata.language, "en");
    assert_eq!(metadata, EpubMetadata::from_content(&content));

    let without_title = Content {
        meta: Meta::default(),
        ..content
    };
    let metadata = EpubMetadata::from_content(&without_title);
    assert_eq!(metadata.title, "Untitled");
    assert_eq!(metadata.language, "und");
}

#[test]
fn fixed_layout_epub_pages_keep_psm_geometry() {
    let pages = vec![
        FixedLayoutPage::new(sample_presentation(1), 200.0, 100.0),
        FixedLayoutPage::new(sample_presentation(2), 300.0, 150.0),
    ];
    let metadata = EpubMetadata {
        identifier: "urn:test:fixed".to_string(),
        title: "Fixed Book".to_string(),
        language: "en".to_string(),
        modified: DEFAULT_MODIFIED.to_string(),
    };
    let bytes = render_fixed_layout_epub(&pages, &metadata).expect("fixed epub bytes");
    let entries = read_zip(&bytes);
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "mimetype",
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/page-001.xhtml",
            "OEBPS/page-002.xhtml",
            "OEBPS/style.css",
        ]
    );

    let opf = entry_text(&entries, "OEBPS/content.opf");
    assert!(opf.contains("<meta property=\"rendition:layout\">pre-paginated</meta>"));
    assert!(opf.contains(
        "<item id=\"page-001\" href=\"page-001.xhtml\" media-type=\"application/xhtml+xml\"/>"
    ));
    assert!(opf.contains(
        "<item id=\"page-002\" href=\"page-002.xhtml\" media-type=\"application/xhtml+xml\"/>"
    ));
    assert!(opf.contains("<itemref idref=\"nav\"/>"));
    assert!(opf.contains("<itemref idref=\"page-001\"/>"));
    assert!(opf.contains("<itemref idref=\"page-002\"/>"));

    let nav = entry_text(&entries, "OEBPS/nav.xhtml");
    assert!(nav.contains("<nav epub:type=\"toc\" id=\"toc\">"));
    assert!(nav.contains("<a href=\"page-001.xhtml\">Page 1</a>"));
    assert!(nav.contains("<a href=\"page-002.xhtml\">Page 2</a>"));
    assert!(nav.contains("<meta name=\"viewport\" content=\"width=200 height=100\"/>"));

    let page_1 = entry_text(&entries, "OEBPS/page-001.xhtml");
    assert!(page_1.contains("<meta name=\"viewport\" content=\"width=200 height=100\"/>"));
    assert!(page_1.contains("width:200pt;height:100pt"));
    assert!(page_1.contains("position:absolute;left:10pt;top:20pt"));
    assert!(page_1.contains("Page 1"));
    let page_2 = entry_text(&entries, "OEBPS/page-002.xhtml");
    assert!(page_2.contains("<meta name=\"viewport\" content=\"width=300 height=150\"/>"));
    assert!(page_2.contains("width:300pt;height:150pt"));

    let again = render_fixed_layout_epub(&pages, &metadata).expect("fixed epub bytes again");
    assert_eq!(bytes, again);

    // Empty and malformed page sets are typed errors.
    assert!(render_fixed_layout_epub(&[], &metadata).is_err());
    let bad = vec![FixedLayoutPage::new(sample_presentation(1), 0.0, 100.0)];
    assert!(render_fixed_layout_epub(&bad, &metadata).is_err());
}

#[test]
fn fixed_layout_epub_from_psm_uses_media_box() {
    let psm: LayoutDocument = serde_json::from_str(include_str!(
        "../../../schemas/fixtures/psm/valid-minimal.json"
    ))
    .expect("valid PSM fixture");
    let bytes = render_fixed_layout_epub_from_psm(&psm).expect("fixed epub bytes");
    let entries = read_zip(&bytes);
    let opf = entry_text(&entries, "OEBPS/content.opf");
    assert!(opf.contains("<dc:title>Minimal document</dc:title>"));
    assert!(opf.contains("<dc:language>en</dc:language>"));
    assert!(opf.contains("rendition:layout"));
    let page = &psm.pages[0];
    let page_xhtml = entry_text(&entries, "OEBPS/page-001.xhtml");
    assert!(page_xhtml.contains(&format!(
        "<meta name=\"viewport\" content=\"width={} height={}\"/>",
        page.media_box.width, page.media_box.height
    )));
    assert!(page_xhtml.contains(&format!(
        "width:{}pt;height:{}pt",
        page.media_box.width, page.media_box.height
    )));
}

#[test]
fn fixed_layout_render_html_fragment_is_unchanged() {
    // The single-page fragment stays absolutely positioned (fixed-layout path).
    let fragment = render_html(&sample_presentation(3), 200.0, 100.0);
    assert!(fragment.starts_with("<div class=\"arrolio-page\" data-page=\"3\""));
    assert!(fragment.contains("position:relative;width:200pt;height:100pt"));
    assert!(fragment.contains("position:absolute"));
}
