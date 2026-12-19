//! EPUB 3 packaging for both output modes.
//!
//! Boundary (same as [`crate::render_html`]):
//!
//! * **Reflowable EPUB** packages the Content + CSS projection
//!   ([`crate::render_html::render_reflowable_body`]): semantic XHTML,
//!   a separate stylesheet, and a navigation document built from Content
//!   headings. No PSM/PPS layout data is used.
//! * **Fixed-layout EPUB** packages PSM/PPS pages at their layout geometry
//!   ([`FixedLayoutPage`]): one pre-paginated XHTML document per page with
//!   a viewport of the page's PSM media-box size.
//!
//! The ZIP container is written in a fixed entry order with fixed
//! timestamps and stored (uncompressed) entries, so identical inputs produce
//! byte-identical EPUBs.

use std::fmt::Write as _;

use crate::content::Content;
use crate::error::{ModelError, Result};
use crate::psm::LayoutDocument;
use crate::render_html::{
    collect_headings, escape, fixed_layout_pages_from_psm, render_html, render_reflowable_body,
    FixedLayoutPage,
};

/// Deterministic default `dcterms:modified` timestamp (never "now").
pub const DEFAULT_MODIFIED: &str = "2000-01-01T00:00:00Z";

const EPUB_MIMETYPE: &str = "application/epub+zip";
const OPF_PATH: &str = "OEBPS/content.opf";
const NAV_PATH: &str = "OEBPS/nav.xhtml";
const CONTENT_PATH: &str = "OEBPS/content.xhtml";
const STYLE_PATH: &str = "OEBPS/style.css";

/// Fixed DOS timestamp (1980-01-01 00:00:00) for deterministic ZIP entries.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

const DEFAULT_CSS: &str = "\
body { margin: 1em; }
nav.toc { margin-bottom: 2em; }
aside.note, aside.example { margin: 1em 0; padding-left: 1em; border-left: 2px solid #888; }
.verse-line { white-space: pre-wrap; }
";

const DEFAULT_FIXED_LAYOUT_CSS: &str = "\
body { margin: 0; }
.arrolio-page { margin: 0; }
";

/// EPUB package metadata. All fields are emitted verbatim (escaped) into the
/// OPF metadata block; `modified` must be a CCYY-MM-DDThh:mm:ssZ timestamp.
#[derive(Debug, Clone, PartialEq)]
pub struct EpubMetadata {
    pub identifier: String,
    pub title: String,
    pub language: String,
    pub modified: String,
}

impl EpubMetadata {
    /// Derive deterministic metadata from a Content document.
    ///
    /// The identifier comes from `meta.id` when present, otherwise from a
    /// deterministic FNV-1a digest of title + language. The modified
    /// timestamp is [`DEFAULT_MODIFIED`] (not the current time).
    pub fn from_content(content: &Content) -> Self {
        let title = content
            .meta
            .title
            .clone()
            .or_else(|| {
                content
                    .publication
                    .as_ref()
                    .map(|publication| publication.title.clone())
            })
            .unwrap_or_else(|| "Untitled".to_string());
        let language = content
            .meta
            .lang
            .clone()
            .or_else(|| {
                content
                    .publication
                    .as_ref()
                    .and_then(|publication| publication.languages.as_ref())
                    .and_then(|languages| languages.first().cloned())
            })
            .unwrap_or_else(|| "und".to_string());
        let identifier = match content.meta.id.as_deref() {
            Some(id) if !id.is_empty() => format!("urn:arrolio:{id}"),
            _ => format!(
                "urn:arrolio:doc:{:016x}",
                fnv1a64(&[title.as_str(), language.as_str()])
            ),
        };
        Self {
            identifier,
            title,
            language,
            modified: DEFAULT_MODIFIED.to_string(),
        }
    }

    /// Derive deterministic metadata from a PSM layout document.
    pub fn from_document(document: &LayoutDocument) -> Self {
        let info = &document.document;
        let language = if info.lang.is_empty() {
            "und".to_string()
        } else {
            info.lang.clone()
        };
        let identifier = match info.id.as_deref() {
            Some(id) if !id.is_empty() => format!("urn:arrolio:{id}"),
            _ => format!(
                "urn:arrolio:doc:{:016x}",
                fnv1a64(&[info.title.as_str(), language.as_str()])
            ),
        };
        Self {
            identifier,
            title: info.title.clone(),
            language,
            modified: DEFAULT_MODIFIED.to_string(),
        }
    }
}

/// Options for reflowable EPUB generation.
#[derive(Debug, Clone, PartialEq)]
pub struct EpubOptions {
    pub metadata: EpubMetadata,
    /// Optional CSS written to `OEBPS/style.css` in place of the default.
    pub css: Option<String>,
    /// Include Content headings in the navigation document (default true).
    pub toc: bool,
}

impl EpubOptions {
    /// Default options derived from the Content document.
    pub fn for_content(content: &Content) -> Self {
        Self {
            metadata: EpubMetadata::from_content(content),
            css: None,
            toc: true,
        }
    }
}

/// Package a Content document as a reflowable EPUB 3 with default options.
pub fn render_epub(content: &Content) -> Result<Vec<u8>> {
    let options = EpubOptions::for_content(content);
    render_epub_with(content, &options)
}

/// Package a Content document as a reflowable EPUB 3.
///
/// The body is the Content + CSS projection: no PSM/PPS geometry is read or
/// emitted.
pub fn render_epub_with(content: &Content, options: &EpubOptions) -> Result<Vec<u8>> {
    let metadata = &options.metadata;
    let language = escape(&metadata.language);
    let title = escape(&metadata.title);

    let content_xhtml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{language}\" lang=\"{language}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{title}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n<main class=\"arrolio-content\">\n{}</main>\n</body>\n</html>\n",
        render_reflowable_body(content)
    );

    let mut nav_entries: Vec<(String, String)> = Vec::new();
    if options.toc {
        for heading in collect_headings(content) {
            nav_entries.push((format!("content.xhtml#{}", heading.id), heading.title));
        }
    }
    if nav_entries.is_empty() {
        nav_entries.push(("content.xhtml".to_string(), metadata.title.clone()));
    }
    let nav = nav_xhtml(metadata, &nav_entries, None);

    let mut manifest = String::new();
    manifest.push_str(&manifest_item(
        "nav",
        "nav.xhtml",
        "application/xhtml+xml",
        Some("nav"),
    ));
    manifest.push_str(&manifest_item(
        "content",
        "content.xhtml",
        "application/xhtml+xml",
        None,
    ));
    manifest.push_str(&manifest_item("style", "style.css", "text/css", None));
    let spine = spine_items(&["nav", "content"]);
    let opf = package_xhtml(metadata, &metadata_xml(metadata, ""), &manifest, &spine);

    let css = options
        .css
        .clone()
        .unwrap_or_else(|| DEFAULT_CSS.to_string());
    let entries = vec![
        ("mimetype".to_string(), EPUB_MIMETYPE.as_bytes().to_vec()),
        (
            "META-INF/container.xml".to_string(),
            container_xml().into_bytes(),
        ),
        (OPF_PATH.to_string(), opf.into_bytes()),
        (NAV_PATH.to_string(), nav.into_bytes()),
        (CONTENT_PATH.to_string(), content_xhtml.into_bytes()),
        (STYLE_PATH.to_string(), css.into_bytes()),
    ];
    Ok(build_zip(&entries))
}

/// Package fixed-layout pages (lowered from PSM/PPS) as a pre-paginated
/// EPUB 3 with default CSS.
pub fn render_fixed_layout_epub(
    pages: &[FixedLayoutPage],
    metadata: &EpubMetadata,
) -> Result<Vec<u8>> {
    render_fixed_layout_epub_with(pages, metadata, None)
}

/// Package fixed-layout pages (lowered from PSM/PPS) as a pre-paginated
/// EPUB 3, optionally replacing the default stylesheet.
pub fn render_fixed_layout_epub_with(
    pages: &[FixedLayoutPage],
    metadata: &EpubMetadata,
    css: Option<&str>,
) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Err(ModelError::Validation(
            "fixed-layout EPUB requires at least one page".to_string(),
        ));
    }
    for (index, page) in pages.iter().enumerate() {
        if !page.width.is_finite()
            || !page.height.is_finite()
            || page.width <= 0.0
            || page.height <= 0.0
        {
            return Err(ModelError::Validation(format!(
                "fixed-layout page {} has invalid geometry {}x{}",
                index + 1,
                page.width,
                page.height
            )));
        }
    }

    let language = escape(&metadata.language);
    let title = escape(&metadata.title);
    let mut manifest = String::new();
    manifest.push_str(&manifest_item(
        "nav",
        "nav.xhtml",
        "application/xhtml+xml",
        Some("nav"),
    ));
    let mut spine_ids: Vec<String> = Vec::new();
    let mut nav_entries: Vec<(String, String)> = Vec::new();
    let mut page_entries: Vec<(String, Vec<u8>)> = Vec::new();
    let first_viewport = (pages[0].width, pages[0].height);
    for (index, page) in pages.iter().enumerate() {
        let page_id = format!("page-{:03}", index + 1);
        let file_name = format!("page-{:03}.xhtml", index + 1);
        manifest.push_str(&manifest_item(
            &page_id,
            &file_name,
            "application/xhtml+xml",
            None,
        ));
        spine_ids.push(page_id);
        let page_title = format!(
            "{} - Page {}",
            metadata.title, page.presentation.page.number
        );
        let page_xhtml = fixed_layout_page_xhtml(
            &page.presentation,
            page.width,
            page.height,
            &escape(&page_title),
            &language,
            &title,
        );
        page_entries.push((format!("OEBPS/{file_name}"), page_xhtml.into_bytes()));
        nav_entries.push((file_name, format!("Page {}", page.presentation.page.number)));
    }
    manifest.push_str(&manifest_item("style", "style.css", "text/css", None));

    let nav = nav_xhtml(metadata, &nav_entries, Some(first_viewport));
    let mut spine_refs = vec!["nav".to_string()];
    spine_refs.extend(spine_ids);
    let spine = spine_items(&spine_refs.iter().map(String::as_str).collect::<Vec<_>>());
    let extra_metadata = "    <meta property=\"rendition:layout\">pre-paginated</meta>\n";
    let opf = package_xhtml(
        metadata,
        &metadata_xml(metadata, extra_metadata),
        &manifest,
        &spine,
    );

    let css = css.unwrap_or(DEFAULT_FIXED_LAYOUT_CSS);
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".to_string(), EPUB_MIMETYPE.as_bytes().to_vec()),
        (
            "META-INF/container.xml".to_string(),
            container_xml().into_bytes(),
        ),
        (OPF_PATH.to_string(), opf.into_bytes()),
        (NAV_PATH.to_string(), nav.into_bytes()),
    ];
    entries.extend(page_entries);
    entries.push((STYLE_PATH.to_string(), css.as_bytes().to_vec()));
    Ok(build_zip(&entries))
}

/// Lower a PSM document to fixed-layout pages and package them as a
/// pre-paginated EPUB 3, taking metadata from the PSM document info and page
/// geometry from each page's `media_box`.
pub fn render_fixed_layout_epub_from_psm(document: &LayoutDocument) -> Result<Vec<u8>> {
    let pages = fixed_layout_pages_from_psm(document);
    let metadata = EpubMetadata::from_document(document);
    render_fixed_layout_epub(&pages, &metadata)
}

fn container_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
  <rootfiles>\n\
    <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n\
  </rootfiles>\n\
</container>\n"
        .to_string()
}

fn manifest_item(id: &str, href: &str, media_type: &str, properties: Option<&str>) -> String {
    match properties {
        Some(properties) => format!(
            "    <item id=\"{id}\" href=\"{href}\" media-type=\"{media_type}\" properties=\"{properties}\"/>\n"
        ),
        None => {
            format!("    <item id=\"{id}\" href=\"{href}\" media-type=\"{media_type}\"/>\n")
        }
    }
}

fn spine_items(ids: &[&str]) -> String {
    let mut out = String::new();
    for id in ids {
        let _ = writeln!(out, "    <itemref idref=\"{id}\"/>");
    }
    out
}

fn package_xhtml(
    metadata: &EpubMetadata,
    metadata_block: &str,
    manifest: &str,
    spine: &str,
) -> String {
    let language = escape(&metadata.language);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\" xml:lang=\"{language}\" prefix=\"rendition: http://www.idpf.org/vocab/rendition/#\">\n\
{metadata_block}\
  <manifest>\n\
{manifest}\
  </manifest>\n\
  <spine>\n\
{spine}\
  </spine>\n\
</package>\n"
    )
}

fn metadata_xml(metadata: &EpubMetadata, extra_metadata: &str) -> String {
    let identifier = escape(&metadata.identifier);
    let title = escape(&metadata.title);
    let language = escape(&metadata.language);
    let modified = escape(&metadata.modified);
    format!(
        "  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
    <dc:identifier id=\"pub-id\">{identifier}</dc:identifier>\n\
    <dc:title>{title}</dc:title>\n\
    <dc:language>{language}</dc:language>\n\
    <meta property=\"dcterms:modified\">{modified}</meta>\n\
{extra_metadata}\
    <meta property=\"schema:accessMode\">textual</meta>\n\
    <meta property=\"schema:accessModeSufficient\">textual</meta>\n\
    <meta property=\"schema:accessibilityFeature\">alternativeText</meta>\n\
    <meta property=\"schema:accessibilityFeature\">tableOfContents</meta>\n\
    <meta property=\"schema:accessibilityFeature\">structuralNavigation</meta>\n\
    <meta property=\"schema:accessibilityHazard\">none</meta>\n\
    <meta property=\"schema:accessibilitySummary\">Semantic HTML generated by Arrolio.</meta>\n\
  </metadata>\n"
    )
}

fn nav_xhtml(
    metadata: &EpubMetadata,
    entries: &[(String, String)],
    viewport: Option<(f64, f64)>,
) -> String {
    let language = escape(&metadata.language);
    let viewport_meta = match viewport {
        Some((width, height)) => {
            format!("<meta name=\"viewport\" content=\"width={width} height={height}\"/>\n")
        }
        None => String::new(),
    };
    let mut list = String::new();
    for (href, label) in entries {
        let _ = writeln!(
            list,
            "<li><a href=\"{}\">{}</a></li>",
            escape(href),
            escape(label)
        );
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{language}\" lang=\"{language}\">\n\
<head>\n\
<meta charset=\"utf-8\"/>\n\
<title>Contents</title>\n\
{viewport_meta}\
<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n\
</head>\n\
<body>\n\
<nav epub:type=\"toc\" id=\"toc\">\n\
<h1>Contents</h1>\n\
<ol>\n\
{list}\
</ol>\n\
</nav>\n\
</body>\n\
</html>\n"
    )
}

fn fixed_layout_page_xhtml(
    page: &crate::pps::PagePresentation,
    width: f64,
    height: f64,
    escaped_title: &str,
    language: &str,
    escaped_book_title: &str,
) -> String {
    let fragment = render_html(page, width, height);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{language}\" lang=\"{language}\">\n\
<head>\n\
<meta charset=\"utf-8\"/>\n\
<title>{escaped_title}</title>\n\
<meta name=\"viewport\" content=\"width={width} height={height}\"/>\n\
<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n\
</head>\n\
<body>\n\
<div class=\"arrolio-fixed-layout\" data-page=\"{page_number}\" data-book-title=\"{escaped_book_title}\">\n\
{fragment}\
</div>\n\
</body>\n\
</html>\n",
        page_number = page.page.number
    )
}

fn fnv1a64(parts: &[&str]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

// ---------------------------------------------------------------------------
// Minimal deterministic ZIP writer (stored entries, fixed timestamp)
// ---------------------------------------------------------------------------

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        let index = ((crc ^ u32::from(*byte)) & 0xFF) as usize;
        crc = CRC32_TABLE[index] ^ (crc >> 8);
    }
    !crc
}

fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() as u16;

        // Local file header (stored, no extra field, fixed DOS timestamp).
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header.
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    let count = entries.len() as u16;

    // End of central directory record.
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
