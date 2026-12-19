//! HTML renderers for both output modes, with an explicit boundary.
//!
//! * **Reflowable** HTML/EPUB is a projection of the **Content model + CSS**:
//!   semantic blocks become semantic HTML elements and the caller supplies
//!   the stylesheet. It never reads PSM/PPS geometry and never emits
//!   absolute positioning (`position:absolute`).
//! * **Fixed-layout** HTML/EPUB is a projection of **PSM/PPS**: each PPS
//!   page becomes an absolutely positioned page fragment at its layout
//!   geometry (points, canonical top-left origin).
//!
//! The two paths share only text escaping; no layout information flows from
//! PSM into the reflowable output.

use crate::common::{Direction, HierarchySchema, PathOp};
use crate::content::{
    Article, Block, Construct, Content, FigureContent, Inline, Issue, List, Publication,
    PublicationSection, Section, Table, TableCell, TableRow, Xref, XrefTarget,
};
use crate::hierarchy;
use crate::pps::{
    layer_display_name, AnnotationOpKind, AnnotationTarget, DrawBody, GlyphRun, Op,
    PagePresentation, ShapeKind,
};
use crate::psm::LayoutDocument;
use crate::publication::DEFAULT_CONTENT_TYPE;
use crate::publication_layout::{PageTemplate, PublicationLayout};

// ---------------------------------------------------------------------------
// Fixed-layout slice (PPS → absolutely positioned page fragment)
// ---------------------------------------------------------------------------

/// Render one PPS page as an absolutely positioned HTML fragment in
/// canonical top-left points. This is the fixed-layout path: geometry comes
/// from PSM/PPS, never from the Content model.
pub fn render_html(page: &PagePresentation, width: f64, height: f64) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "<div class=\"arrolio-page\" data-page=\"{}\" style=\"position:relative;width:{width}pt;height:{height}pt;overflow:hidden\">\n",
        page.page.number
    ));
    let mut open = 0usize;
    let mut open_layers = 0usize;
    let mut annotation_closers: Vec<&'static str> = Vec::new();
    for op in &page.ops {
        match op {
            Op::Draw { body } => out.push_str(&draw_body(body, page, width, height)),
            Op::GlyphText { run } => out.push_str(&glyph_text(run, page)),
            Op::BeginMarkedContent {
                tag,
                mcid,
                struct_id,
            } => {
                out.push_str(&format!(
                    "<div data-tag=\"{}\" data-mcid=\"{mcid}\" data-struct-id=\"{}\">\n",
                    escape(tag),
                    escape(struct_id)
                ));
                open += 1;
            }
            Op::EndMarkedContent => {
                if open > 0 {
                    out.push_str("</div>\n");
                    open -= 1;
                }
            }
            Op::BeginAnnotation {
                kind, id, target, ..
            } => {
                let id_attr = id
                    .as_ref()
                    .map(|value| format!(" id=\"{}\"", escape(value)))
                    .unwrap_or_default();
                match kind {
                    AnnotationOpKind::Note => {
                        let annotation_attr = id
                            .as_ref()
                            .map(|value| format!(" data-annotation=\"{}\"", escape(value)))
                            .unwrap_or_default();
                        out.push_str(&format!(
                            "<div data-kind=\"note\"{annotation_attr}{id_attr}>\n"
                        ));
                        annotation_closers.push("</div>\n");
                    }
                    _ => {
                        let href = match (kind, target) {
                            (AnnotationOpKind::Link, Some(AnnotationTarget::Text(text))) => {
                                text.clone()
                            }
                            (_, Some(AnnotationTarget::Structured(map))) => map
                                .get("href")
                                .and_then(|value| value.as_str())
                                .unwrap_or("")
                                .to_string(),
                            _ => String::new(),
                        };
                        out.push_str(&format!("<a href=\"{}\"{id_attr}>\n", escape(&href)));
                        annotation_closers.push("</a>\n");
                    }
                }
            }
            Op::EndAnnotation { .. } => {
                if let Some(closer) = annotation_closers.pop() {
                    out.push_str(closer);
                }
            }
            Op::BeginLayer { layer, name } => {
                let layer_name = layer_display_name(&page.resources, layer, name.as_deref());
                out.push_str(&format!(
                    "<div data-layer=\"{}\" data-layer-name=\"{}\">\n",
                    escape(layer),
                    escape(&layer_name)
                ));
                open_layers += 1;
            }
            Op::EndLayer { .. } => {
                if open_layers > 0 {
                    out.push_str("</div>\n");
                    open_layers -= 1;
                }
            }
        }
    }
    for _ in 0..open_layers {
        out.push_str("</div>\n");
    }
    for closer in annotation_closers.into_iter().rev() {
        out.push_str(closer);
    }
    out.push_str("</div>\n");
    out
}

fn draw_body(body: &DrawBody, page: &PagePresentation, width: f64, height: f64) -> String {
    match body {
        DrawBody::Shape(shape) => {
            let rect = shape.rect;
            let background = shape
                .style
                .as_ref()
                .and_then(|style| {
                    style
                        .extra
                        .get("fill_color")
                        .and_then(|value| value.as_str())
                        .map(str::to_string)
                        .or_else(|| style.color.clone())
                })
                .unwrap_or_else(|| "transparent".to_string());
            let extra = match shape.shape {
                ShapeKind::Ellipse => "border-radius:50%;",
                ShapeKind::Line => "height:0;border-top:1px solid black;",
                _ => "",
            };
            format!(
                "<div style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt;background:{};{}\"></div>\n",
                rect.x, rect.y, rect.width, rect.height, escape(&background), extra
            )
        }
        DrawBody::Path(path) => {
            let d: Vec<String> = path
                .path
                .iter()
                .map(|command| {
                    let mut part = match command.op {
                        PathOp::M => "M",
                        PathOp::L => "L",
                        PathOp::C => "C",
                        PathOp::Q => "Q",
                        PathOp::Z => "Z",
                    }
                    .to_string();
                    if let Some(points) = &command.points {
                        for pair in points {
                            part.push_str(&format!(" {} {}", pair[0], pair[1]));
                        }
                    }
                    part
                })
                .collect();
            format!(
                "<svg style=\"position:absolute;left:0;top:0\" width=\"{width}\" height=\"{height}\"><path d=\"{}\" stroke=\"black\" fill=\"none\"/></svg>\n",
                escape(&d.join(" "))
            )
        }
        DrawBody::Image(image) => {
            let href = page
                .resources
                .images
                .as_ref()
                .and_then(|images| images.get(&image.image))
                .map(|resource| resource.image_ref.clone())
                .unwrap_or_default();
            format!(
                "<img src=\"{}\" style=\"position:absolute;left:{}pt;top:{}pt;width:{}pt;height:{}pt\"/>\n",
                escape(&href),
                image.rect.x,
                image.rect.y,
                image.rect.width,
                image.rect.height
            )
        }
    }
}

fn glyph_text(run: &GlyphRun, page: &PagePresentation) -> String {
    let text = run.text.clone().unwrap_or_default();
    let font_name = page
        .resources
        .fonts
        .as_ref()
        .and_then(|fonts| fonts.get(&run.font))
        .map(|font| font.name.clone())
        .unwrap_or_else(|| run.font.clone());
    let size = run.size.unwrap_or(12.0);
    let top = run.baseline.y - size * 0.8;
    format!(
        "<span style=\"position:absolute;left:{}pt;top:{}pt;font-family:'{}';font-size:{}pt;white-space:pre\">{}</span>\n",
        run.baseline.x,
        top,
        escape(&font_name),
        size,
        escape(&text)
    )
}

// ---------------------------------------------------------------------------
// Fixed-layout document wrapper (PSM/PPS pages → full HTML document)
// ---------------------------------------------------------------------------

/// A fixed-layout page: a PPS page plus the page box it was laid out in
/// (points, canonical top-left origin).
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLayoutPage {
    pub presentation: PagePresentation,
    pub width: f64,
    pub height: f64,
}

impl FixedLayoutPage {
    pub fn new(presentation: PagePresentation, width: f64, height: f64) -> Self {
        Self {
            presentation,
            width,
            height,
        }
    }
}

/// Lower a PSM document page-by-page to fixed-layout pages, taking each
/// page's width and height from the PSM `media_box`.
pub fn fixed_layout_pages_from_psm(document: &LayoutDocument) -> Vec<FixedLayoutPage> {
    crate::pps::lower_psm(document)
        .into_iter()
        .zip(document.pages.iter())
        .map(|(presentation, page)| FixedLayoutPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect()
}

/// Options for the full fixed-layout HTML document wrapper.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedLayoutHtmlOptions {
    pub title: String,
    pub lang: String,
    /// Optional CSS embedded in a `<style>` element.
    pub css: Option<String>,
}

impl Default for FixedLayoutHtmlOptions {
    fn default() -> Self {
        Self {
            title: "Fixed Layout".to_string(),
            lang: "und".to_string(),
            css: None,
        }
    }
}

/// Render fixed-layout pages as a full HTML5 document. Each page keeps its
/// PSM geometry (absolutely positioned at its page box in points).
pub fn render_fixed_layout_html(pages: &[FixedLayoutPage]) -> String {
    render_fixed_layout_html_with(pages, &FixedLayoutHtmlOptions::default())
}

/// Render fixed-layout pages as a full HTML5 document with explicit options.
pub fn render_fixed_layout_html_with(
    pages: &[FixedLayoutPage],
    options: &FixedLayoutHtmlOptions,
) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!(
        "<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n",
        escape(&options.lang),
        escape(&options.title)
    ));
    if let Some(css) = &options.css {
        out.push_str("<style>\n");
        out.push_str(css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</style>\n");
    }
    out.push_str("</head>\n<body>\n<div class=\"arrolio-fixed-layout\">\n");
    for fixed in pages {
        out.push_str(&render_html(&fixed.presentation, fixed.width, fixed.height));
    }
    out.push_str("</div>\n</body>\n</html>\n");
    out
}

/// Lower a PSM document and render it as a full fixed-layout HTML document,
/// taking document metadata from the PSM document info and page geometry
/// from each page's `media_box`.
pub fn render_fixed_layout_html_from_psm(document: &LayoutDocument) -> String {
    let pages = fixed_layout_pages_from_psm(document);
    let options = FixedLayoutHtmlOptions {
        title: document.document.title.clone(),
        lang: document.document.lang.clone(),
        css: None,
    };
    render_fixed_layout_html_with(&pages, &options)
}

// ---------------------------------------------------------------------------
// Reflowable projection (Content + CSS → semantic HTML)
// ---------------------------------------------------------------------------

/// Options for the reflowable HTML projection.
#[derive(Debug, Clone, PartialEq)]
pub struct ReflowableHtmlOptions {
    /// Optional CSS stylesheet embedded in a `<style>` element.
    pub css: Option<String>,
    /// Emit a `<nav class="toc">` built from Section/Part headings.
    pub toc: bool,
    /// Overrides `content.meta.title`.
    pub title: Option<String>,
    /// Overrides `content.meta.lang`.
    pub lang: Option<String>,
}

impl Default for ReflowableHtmlOptions {
    fn default() -> Self {
        Self {
            css: None,
            toc: true,
            title: None,
            lang: None,
        }
    }
}

/// A heading collected from the Content tree for TOC/nav generation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeadingEntry {
    pub level: u32,
    pub id: String,
    pub title: String,
}

/// Collect Section and Part headings from a Content tree, in document
/// order. Titles are plain text (safe to reuse as link labels) and include
/// the section's schema-derived label when an active hierarchy is present
/// and the title does not already carry it. Sections at a level whose active
/// hierarchy sets `toc: false` are omitted (their descendants are still
/// collected).
pub(crate) fn collect_headings(content: &Content) -> Vec<HeadingEntry> {
    let hierarchy = hierarchy::effective_hierarchy(content);
    let mut headings = Vec::new();
    collect_headings_from_blocks(&content.body, hierarchy, &mut headings);
    headings
}

fn collect_headings_from_blocks(
    blocks: &[Block],
    hierarchy: Option<&HierarchySchema>,
    headings: &mut Vec<HeadingEntry>,
) {
    for block in blocks {
        match block {
            Block::Section(section) => {
                let included =
                    hierarchy.is_none_or(|schema| hierarchy::toc_included(schema, section.level));
                if included {
                    headings.push(HeadingEntry {
                        level: section.level.clamp(1, 6),
                        id: section.id.clone(),
                        title: heading_text(section, hierarchy.is_some()),
                    });
                }
                collect_headings_from_blocks(&section.blocks, hierarchy, headings);
            }
            Block::Part(part) => {
                if let Some(title) = &part.title {
                    headings.push(HeadingEntry {
                        level: 1,
                        id: part.id.clone(),
                        title: title.clone(),
                    });
                }
                if let Some(blocks) = &part.blocks {
                    collect_headings_from_blocks(blocks, hierarchy, headings);
                }
            }
            Block::Note(note) => collect_headings_from_blocks(&note.blocks, hierarchy, headings),
            Block::Example(example) => {
                collect_headings_from_blocks(&example.blocks, hierarchy, headings)
            }
            Block::Definition(definition) => {
                collect_headings_from_blocks(&definition.blocks, hierarchy, headings)
            }
            Block::Stanza(stanza) => {
                collect_headings_from_blocks(&stanza.blocks, hierarchy, headings)
            }
            Block::List(list) => {
                for item in &list.items {
                    if let Some(blocks) = &item.blocks {
                        collect_headings_from_blocks(blocks, hierarchy, headings);
                    }
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(blocks) = &cell.blocks {
                            collect_headings_from_blocks(blocks, hierarchy, headings);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The section's label when labels are active (a hierarchy schema is in
/// force) and the label is not already present at the start of the title.
fn heading_label(section: &Section, show_label: bool) -> Option<&str> {
    if !show_label {
        return None;
    }
    let label = section.label.as_deref()?.trim();
    if label.is_empty() {
        return None;
    }
    let title = inline_plain_text(&section.title);
    let title = title.trim();
    if title == label {
        return None;
    }
    if let Some(rest) = title.strip_prefix(label) {
        if rest.chars().next().is_some_and(char::is_whitespace) {
            return None;
        }
    }
    Some(label)
}

/// Plain-text heading title for TOC/nav labels, including the section label
/// when labels are active and the title does not already carry it.
fn heading_text(section: &Section, show_label: bool) -> String {
    let title = inline_plain_text(&section.title);
    match heading_label(section, show_label) {
        Some(label) if title.trim().is_empty() => label.to_string(),
        Some(label) => format!("{label} {title}"),
        None => title,
    }
}

/// Rendered heading contents, including the section label when labels are
/// active and the title does not already carry it.
fn heading_contents(section: &Section, show_label: bool) -> String {
    let Some(label) = heading_label(section, show_label) else {
        return render_inlines(&section.title);
    };
    if inline_plain_text(&section.title).trim().is_empty() {
        escape(label)
    } else {
        format!("{} {}", escape(label), render_inlines(&section.title))
    }
}

/// Render the Content body as a reflowable semantic HTML fragment (no
/// document wrapper, no layout geometry).
///
/// When the Content carries a [`Publication`], its issue tree (masthead,
/// sections, article headers and article bodies) is rendered after the body
/// blocks so EPUB and reflowable HTML consumers see the publication content.
pub fn render_reflowable_body(content: &Content) -> String {
    let hierarchy = hierarchy::effective_hierarchy(content);
    let mut out = render_blocks(&content.body, hierarchy);
    if let Some(publication) = &content.publication {
        out.push_str(&render_publication_body_with_layout_and_hierarchy(
            publication,
            &PublicationLayout::default(),
            hierarchy,
        ));
    }
    out
}

/// Render a publication (series → volumes → issues → sections → articles)
/// as a semantic HTML fragment: masthead with title/ISSN, issue furniture
/// (cover, masthead page, TOC page, section dividers), and article headers
/// (kicker, title, subtitle, byline with affiliations, abstract, keywords,
/// DOI, citation, license) above each rendered article body.
///
/// Article bodies use the publication's own `hierarchy` schema when present
/// and the default [`PublicationLayout`]. Output is deterministic for a
/// given publication.
pub fn render_publication_body(publication: &Publication) -> String {
    render_publication_body_with(publication, &PublicationLayout::default())
}

/// Render a publication as a semantic HTML fragment with an explicit
/// [`PublicationLayout`] (template definitions, TOC options and content-type
/// taxonomy from `LayoutSpec.publication`).
pub fn render_publication_body_with(
    publication: &Publication,
    layout: &PublicationLayout,
) -> String {
    render_publication_body_with_layout_and_hierarchy(
        publication,
        layout,
        publication.hierarchy.as_ref(),
    )
}

fn render_publication_body_with_layout_and_hierarchy(
    publication: &Publication,
    layout: &PublicationLayout,
    hierarchy: Option<&HierarchySchema>,
) -> String {
    PublicationRenderer {
        publication,
        layout,
        hierarchy,
    }
    .render()
}

struct PublicationRenderer<'a> {
    publication: &'a Publication,
    layout: &'a PublicationLayout,
    hierarchy: Option<&'a HierarchySchema>,
}

impl<'a> PublicationRenderer<'a> {
    fn render(&self) -> String {
        let mut out = String::new();
        out.push_str("<article class=\"publication\">\n");
        out.push_str("<header class=\"masthead\">\n");
        out.push_str(&format!(
            "<h1 class=\"publication-title\">{}</h1>\n",
            escape(&self.publication.title)
        ));
        if let Some(issn) = non_empty(self.publication.issn.as_deref()) {
            out.push_str(&format!(
                "<p class=\"publication-issn\">ISSN {}</p>\n",
                escape(issn)
            ));
        }
        if let Some(languages) = &self.publication.languages {
            let languages: Vec<&str> = languages
                .iter()
                .map(String::as_str)
                .filter(|language| !language.trim().is_empty())
                .collect();
            if !languages.is_empty() {
                out.push_str(&format!(
                    "<p class=\"publication-languages\">{}</p>\n",
                    escape(&languages.join(", "))
                ));
            }
        }
        out.push_str("</header>\n");
        if let Some(volumes) = &self.publication.volumes {
            for volume in volumes {
                out.push_str(&format!(
                    "<section class=\"volume\" data-number=\"{}\">\n",
                    volume.number
                ));
                out.push_str(&format!(
                    "<h2 class=\"volume-title\">Volume {}</h2>\n",
                    volume.number
                ));
                if let Some(issues) = &volume.issues {
                    for issue in issues {
                        out.push_str(&self.render_issue(issue, volume.number));
                    }
                }
                out.push_str("</section>\n");
            }
        }
        out.push_str("</article>\n");
        out
    }

    fn render_issue(&self, issue: &Issue, volume_number: i64) -> String {
        let mut attrs = String::from("<section class=\"issue\"");
        if let Some(pubid) = non_empty(issue.pubid.as_deref()) {
            attrs.push_str(&format!(" data-pubid=\"{}\"", escape(pubid)));
        }
        if let Some(date) = non_empty(issue.date.as_deref()) {
            attrs.push_str(&format!(" data-date=\"{}\"", escape(date)));
        }
        if let Some(number) = non_empty(issue.number.as_deref()) {
            attrs.push_str(&format!(" data-number=\"{}\"", escape(number)));
        }
        if let Some([start, end]) = issue.page_range {
            attrs.push_str(&format!(
                " data-page-start=\"{start}\" data-page-end=\"{end}\""
            ));
        }
        attrs.push_str(">\n");

        let mut out = attrs;
        out.push_str(&self.render_cover(issue, volume_number));
        out.push_str(&self.render_masthead_page(issue, volume_number));
        out.push_str(&self.render_toc(issue));
        if let Some(sections) = &issue.sections {
            for section in sections {
                out.push_str(&self.render_section(section, issue, volume_number));
            }
        }
        out.push_str("</section>\n");
        out
    }

    fn issue_line(&self, issue: &Issue, volume_number: i64) -> String {
        let mut parts = vec![format!("Volume {volume_number}")];
        if let Some(number) = non_empty(issue.number.as_deref()) {
            parts.push(format!("No. {number}"));
        }
        if let Some(date) = non_empty(issue.date.as_deref()) {
            parts.push(date.to_string());
        }
        parts.join(" · ")
    }

    fn render_cover(&self, issue: &Issue, volume_number: i64) -> String {
        let cover = issue.cover.as_ref();
        let title = cover
            .and_then(|map| map.get("title"))
            .and_then(serde_json::Value::as_str)
            .and_then(|title| non_empty(Some(title)))
            .unwrap_or(&self.publication.title)
            .to_string();
        let subtitle = cover
            .and_then(|map| map.get("subtitle"))
            .and_then(serde_json::Value::as_str)
            .and_then(|subtitle| non_empty(Some(subtitle)));
        let cover_lines: Vec<String> = cover
            .and_then(|map| map.get("cover_lines"))
            .map(value_text_list)
            .unwrap_or_default();
        let issuers: Vec<String> = cover
            .and_then(|map| map.get("issuers").or_else(|| map.get("issuer")))
            .map(value_text_list)
            .unwrap_or_default();

        let mut out = String::new();
        out.push_str(
            "<section class=\"issue-cover cover-page\" data-page-template=\"cover\" data-layout=\"cover\">\n",
        );
        out.push_str(&format!(
            "<h2 class=\"cover-title\">{}</h2>\n",
            escape(&title)
        ));
        if let Some(subtitle) = subtitle {
            out.push_str(&format!(
                "<p class=\"cover-subtitle\">{}</p>\n",
                escape(subtitle)
            ));
        }
        out.push_str(&format!(
            "<p class=\"cover-issue-line\">{}</p>\n",
            escape(&self.issue_line(issue, volume_number))
        ));
        if !cover_lines.is_empty() {
            out.push_str("<ul class=\"cover-lines\">\n");
            for line in &cover_lines {
                out.push_str(&format!("<li class=\"cover-line\">{}</li>\n", escape(line)));
            }
            out.push_str("</ul>\n");
        }
        for issuer in &issuers {
            out.push_str(&format!(
                "<p class=\"cover-issuer\">{}</p>\n",
                escape(issuer)
            ));
        }
        out.push_str("</section>\n");
        out
    }

    fn render_masthead_page(&self, issue: &Issue, volume_number: i64) -> String {
        let masthead = issue.masthead.as_ref();
        let masthead_title = masthead
            .and_then(|map| map.get("title"))
            .and_then(serde_json::Value::as_str)
            .and_then(|title| non_empty(Some(title)))
            .unwrap_or(&self.publication.title);

        let mut out = String::new();
        out.push_str(
            "<section class=\"masthead-page\" data-page-template=\"masthead\" data-layout=\"masthead\">\n",
        );
        out.push_str("<header class=\"issue-header\">\n");
        out.push_str(&format!(
            "<h2 class=\"issue-masthead-title\">{}</h2>\n",
            escape(masthead_title)
        ));
        out.push_str(&format!(
            "<p class=\"issue-line\">{}</p>\n",
            escape(&self.issue_line(issue, volume_number))
        ));
        if let Some([start, end]) = issue.page_range {
            out.push_str(&format!(
                "<p class=\"issue-page-range\">Pages {start}-{end}</p>\n"
            ));
        }
        out.push_str("</header>\n");
        out.push_str(&format!(
            "<h3 class=\"masthead-title\">{}</h3>\n",
            escape(&self.publication.title)
        ));
        if let Some(issn) = non_empty(self.publication.issn.as_deref()) {
            out.push_str(&format!(
                "<p class=\"masthead-issn\">ISSN {}</p>\n",
                escape(issn)
            ));
        }
        if let Some(languages) = &self.publication.languages {
            let languages: Vec<&str> = languages
                .iter()
                .map(String::as_str)
                .filter(|language| !language.trim().is_empty())
                .collect();
            if !languages.is_empty() {
                out.push_str(&format!(
                    "<p class=\"masthead-languages\">{}</p>\n",
                    escape(&languages.join(", "))
                ));
            }
        }
        if let Some(masthead) = masthead {
            for key in ["issuer", "issuers", "publisher", "editor", "statement"] {
                if let Some(value) = masthead.get(key) {
                    for text in value_text_list(value) {
                        out.push_str(&format!(
                            "<p class=\"masthead-{key}\">{}</p>\n",
                            escape(&text)
                        ));
                    }
                }
            }
        }
        out.push_str("</section>\n");
        out
    }

    fn render_toc(&self, issue: &Issue) -> String {
        let toc = self.layout.toc_options(issue);
        let mut out = String::new();
        out.push_str(
            "<nav class=\"toc-page\" data-page-template=\"toc\" data-layout=\"toc\" aria-label=\"Table of contents\">\n",
        );
        out.push_str(&format!(
            "<h2 class=\"toc-title\">{}</h2>\n",
            escape(&toc.title)
        ));
        for section in self.toc_sections(issue, &toc) {
            let articles: Vec<&Article> = section
                .articles
                .iter()
                .flatten()
                .filter(|article| {
                    self.layout
                        .is_toc_included(article.kind.as_deref().unwrap_or(DEFAULT_CONTENT_TYPE))
                })
                .collect();
            if articles.is_empty() {
                continue;
            }
            out.push_str(&format!(
                "<div class=\"toc-group\" data-kind=\"{}\">\n",
                escape(&section.kind)
            ));
            out.push_str(&format!(
                "<h3 class=\"toc-group-title\">{}</h3>\n",
                escape(&section.title)
            ));
            out.push_str("<ul class=\"toc-list\">\n");
            for article in articles {
                out.push_str(&self.render_toc_entry(article, &toc));
            }
            out.push_str("</ul>\n</div>\n");
        }
        out.push_str("</nav>\n");
        out
    }

    fn toc_sections<'b>(
        &self,
        issue: &'b Issue,
        toc: &crate::publication_layout::TocOptions,
    ) -> Vec<&'b PublicationSection> {
        let sections: Vec<&PublicationSection> = issue.sections.iter().flatten().collect();
        if toc.groups.is_empty() {
            return sections;
        }
        let mut used = vec![false; sections.len()];
        let mut ordered = Vec::with_capacity(sections.len());
        for group in &toc.groups {
            let group = group.trim();
            if group.is_empty() {
                continue;
            }
            for (index, section) in sections.iter().enumerate() {
                if used[index] {
                    continue;
                }
                if section.kind.eq_ignore_ascii_case(group)
                    || section.title.eq_ignore_ascii_case(group)
                {
                    used[index] = true;
                    ordered.push(*section);
                }
            }
        }
        for (index, section) in sections.iter().enumerate() {
            if !used[index] {
                ordered.push(*section);
            }
        }
        ordered
    }

    fn render_toc_entry(
        &self,
        article: &Article,
        toc: &crate::publication_layout::TocOptions,
    ) -> String {
        let kind = article
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .unwrap_or(DEFAULT_CONTENT_TYPE);
        let anchor = article_anchor(article);
        let title = non_empty(article.title.as_deref()).unwrap_or(&article.id);
        let lang = non_empty(article.lang.as_deref());
        let lang_attr = lang
            .map(|lang| format!(" lang=\"{}\"", escape(lang)))
            .unwrap_or_default();

        let mut attrs = format!("<li class=\"toc-entry\" data-kind=\"{}\"", escape(kind));
        if let Some(lang) = lang {
            attrs.push_str(&format!(" data-lang=\"{}\"", escape(lang)));
        }
        if let Some([start, end]) = article.page_range {
            attrs.push_str(&format!(
                " data-page-start=\"{start}\" data-page-end=\"{end}\""
            ));
        }
        let mut out = format!("{attrs}>\n");
        out.push_str(&format!(
            "<a href=\"#{}\"{lang_attr}><span class=\"toc-entry-title\">{}</span>",
            escape(&anchor),
            escape(title)
        ));
        if toc.leaders {
            out.push_str("<span class=\"toc-leaders\" aria-hidden=\"true\"></span>");
        }
        out.push_str("<span class=\"toc-page-number\">");
        if let Some([start, _]) = article.page_range {
            out.push_str(&start.to_string());
        }
        out.push_str("</span></a>\n");
        if toc.depth >= 3 {
            let mut subentries = String::new();
            if let Some(body) = &article.body {
                for block in body {
                    if let Block::Section(section) = block {
                        subentries.push_str(&format!(
                            "<li class=\"toc-subentry\"><a href=\"#{}\"{lang_attr}>{}</a></li>\n",
                            escape(&section.id),
                            escape(&heading_text(section, self.hierarchy.is_some()))
                        ));
                    }
                }
            }
            if !subentries.is_empty() {
                out.push_str("<ul class=\"toc-sublist\">\n");
                out.push_str(&subentries);
                out.push_str("</ul>\n");
            }
        }
        out.push_str("</li>\n");
        out
    }

    fn render_section(
        &self,
        section: &PublicationSection,
        issue: &Issue,
        volume_number: i64,
    ) -> String {
        let mut out = format!(
            "<section class=\"publication-section\" data-kind=\"{}\">\n",
            escape(&section.kind)
        );
        out.push_str(
            "<header class=\"section-divider\" data-page-template=\"section-divider\" data-layout=\"section-divider\">\n",
        );
        out.push_str(&format!(
            "<h2 class=\"section-title\">{}</h2>\n",
            escape(&section.title)
        ));
        out.push_str("</header>\n");
        if let Some(articles) = &section.articles {
            for article in articles {
                out.push_str(&self.render_article(article, issue, volume_number));
            }
        }
        out.push_str("</section>\n");
        out
    }

    fn render_article(&self, article: &Article, issue: &Issue, volume_number: i64) -> String {
        let kind = article
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .unwrap_or(DEFAULT_CONTENT_TYPE);
        let resolved = self.layout.template_for_kind(kind);
        let anchor = article_anchor(article);

        let mut attrs = format!(
            "<article class=\"article\" id=\"{}\" data-article-id=\"{}\" data-template=\"{}\" data-content-type=\"{}\"",
            escape(&anchor),
            escape(&article.id),
            escape(&resolved.name),
            escape(&resolved.content_type)
        );
        if let Some(kind) = non_empty(article.kind.as_deref()) {
            attrs.push_str(&format!(" data-kind=\"{}\"", escape(kind)));
        }
        if let Some(lang) = non_empty(article.lang.as_deref()) {
            attrs.push_str(&format!(" lang=\"{}\"", escape(lang)));
        }
        if let Some([start, end]) = article.page_range {
            attrs.push_str(&format!(
                " data-page-start=\"{start}\" data-page-end=\"{end}\""
            ));
        }
        attrs.push_str(">\n");

        let mut out = attrs;
        out.push_str("<header class=\"article-header article-open\">\n");
        if let Some(kicker) = non_empty(article.kicker.as_deref()) {
            out.push_str(&format!(
                "<p class=\"article-kicker\">{}</p>\n",
                escape(kicker)
            ));
        }
        if let Some(title) = non_empty(article.title.as_deref()) {
            out.push_str(&format!(
                "<h3 class=\"article-title\">{}</h3>\n",
                escape(title)
            ));
        }
        if let Some(subtitle) = non_empty(article.subtitle.as_deref()) {
            out.push_str(&format!(
                "<p class=\"article-subtitle\">{}</p>\n",
                escape(subtitle)
            ));
        }
        if let Some(byline) = &article.byline {
            out.push_str(&render_byline(byline, &resolved.template, &anchor));
        }
        if let Some(abstract_text) = non_empty(article.abstract_text.as_deref()) {
            out.push_str(&format!(
                "<div class=\"article-abstract\"><p>{}</p></div>\n",
                escape(abstract_text)
            ));
        }
        if let Some(keywords) = &article.keywords {
            let keywords: Vec<&str> = keywords
                .iter()
                .map(String::as_str)
                .filter(|keyword| !keyword.trim().is_empty())
                .collect();
            if !keywords.is_empty() {
                out.push_str("<ul class=\"article-keywords\">\n");
                for keyword in keywords {
                    out.push_str(&format!("<li>{}</li>\n", escape(keyword)));
                }
                out.push_str("</ul>\n");
            }
        }
        if let Some(doi) = non_empty(article.doi.as_deref()) {
            out.push_str(&format!(
                "<p class=\"article-doi\">DOI: <span class=\"doi\">{}</span></p>\n",
                escape(doi)
            ));
        }
        if let Some(citation) = self.citation_line(article, issue, volume_number) {
            out.push_str(&format!(
                "<p class=\"article-citation\">{}</p>\n",
                escape(&citation)
            ));
        }
        if let Some(license) = non_empty(article.license.as_deref()) {
            out.push_str(&format!(
                "<p class=\"article-license\">{}</p>\n",
                escape(license)
            ));
        }
        out.push_str("</header>\n");
        if let Some(body) = &article.body {
            if !body.is_empty() {
                let drop_cap_id = if resolved.template.drop_cap {
                    first_para_id(body).map(str::to_string)
                } else {
                    None
                };
                out.push_str("<div class=\"article-body\">\n");
                out.push_str(&render_article_blocks(
                    body,
                    self.hierarchy,
                    drop_cap_id.as_deref(),
                ));
                out.push_str("</div>\n");
            }
        }
        out.push_str(&render_references(article));
        out.push_str("</article>\n");
        out
    }

    fn citation_line(
        &self,
        article: &Article,
        issue: &Issue,
        volume_number: i64,
    ) -> Option<String> {
        let mut pieces: Vec<String> = Vec::new();
        let authors = byline_author_names(article.byline.as_ref());
        if !authors.is_empty() {
            pieces.push(format!("{}.", authors.join(", ")));
        }
        if let Some(title) = non_empty(article.title.as_deref()) {
            pieces.push(format!("{title}."));
        }
        let mut source = format!("{} {volume_number}", self.publication.title);
        if let Some(number) = non_empty(issue.number.as_deref()) {
            source.push_str(&format!("({number})"));
        }
        if let Some([start, end]) = article.page_range {
            source.push_str(&format!(", {start}-{end}"));
        }
        if let Some(date) = non_empty(issue.date.as_deref()) {
            source.push_str(&format!(", {date}"));
        }
        source.push('.');
        pieces.push(source);
        if let Some(doi) = non_empty(article.doi.as_deref()) {
            pieces.push(format!("DOI: {doi}."));
        }
        Some(pieces.join(" "))
    }
}

/// Render a publication as a full deterministic reflowable HTML5 document
/// with the default [`PublicationLayout`] and its generated stylesheet
/// embedded in a `<style>` element.
pub fn render_publication_html(publication: &Publication) -> String {
    render_publication_html_with(publication, &PublicationLayout::default())
}

/// Render a publication as a full deterministic reflowable HTML5 document
/// with an explicit [`PublicationLayout`]: cover, masthead page, TOC page,
/// section dividers, article-open constructs and multi-column article bodies,
/// with the stylesheet derived from the template configuration embedded in
/// the document head.
pub fn render_publication_html_with(
    publication: &Publication,
    layout: &PublicationLayout,
) -> String {
    let lang = publication
        .languages
        .as_ref()
        .and_then(|languages| {
            languages
                .iter()
                .map(String::as_str)
                .find(|language| !language.trim().is_empty())
        })
        .unwrap_or("und");
    let css = layout.css();
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!(
        "<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>\n",
        escape(lang),
        escape(&publication.title)
    ));
    out.push_str(&css);
    if !css.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("</style>\n</head>\n<body>\n<main class=\"arrolio-publication\">\n");
    out.push_str(&render_publication_body_with(publication, layout));
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn value_text_list(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => non_empty(Some(text))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        serde_json::Value::Array(items) => items.iter().flat_map(value_text_list).collect(),
        serde_json::Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("title"))
            .or_else(|| map.get("name"))
            .map(value_text_list)
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn article_anchor(article: &Article) -> String {
    match non_empty(article.lang.as_deref()) {
        Some(lang) => format!("{}-{}", article.id, lang.to_ascii_lowercase()),
        None => article.id.clone(),
    }
}

struct BylineAuthor {
    name: Option<String>,
    affiliations: Vec<String>,
    orcid: Option<String>,
    ror: Option<String>,
}

fn parse_byline_authors(byline: &serde_json::Map<String, serde_json::Value>) -> Vec<BylineAuthor> {
    let author_values: &[serde_json::Value] = byline
        .get("authors")
        .and_then(|value| value.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut authors = Vec::new();
    for author in author_values {
        let Some(map) = author.as_object() else {
            continue;
        };
        let name = map
            .get("name")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string);
        let affiliations = map
            .get("affiliation")
            .or_else(|| map.get("affiliations"))
            .map(value_affiliations)
            .unwrap_or_default();
        let orcid = map
            .get("orcid")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string);
        let ror = map
            .get("ror")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string);
        if name.is_none() && affiliations.is_empty() && orcid.is_none() && ror.is_none() {
            continue;
        }
        authors.push(BylineAuthor {
            name,
            affiliations,
            orcid,
            ror,
        });
    }
    authors
}

fn value_affiliations(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => non_empty(Some(text))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        serde_json::Value::Array(items) => items.iter().flat_map(value_affiliations).collect(),
        serde_json::Value::Object(map) => map
            .get("name")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn byline_author_names(byline: Option<&serde_json::Map<String, serde_json::Value>>) -> Vec<String> {
    let Some(byline) = byline else {
        return Vec::new();
    };
    let mut names: Vec<String> = parse_byline_authors(byline)
        .into_iter()
        .filter_map(|author| author.name)
        .collect();
    if names.is_empty() {
        if let Some(name) = byline
            .get("name")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
        {
            names.push(name.to_string());
        }
    }
    names
}

fn render_byline(
    byline: &serde_json::Map<String, serde_json::Value>,
    template: &PageTemplate,
    anchor: &str,
) -> String {
    let authors = parse_byline_authors(byline);
    if authors.is_empty() {
        if let Some(name) = byline
            .get("name")
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
        {
            return format!(
                "<p class=\"byline\"><span class=\"author\"><span class=\"author-name\">{}</span></span></p>\n",
                escape(name)
            );
        }
        return String::new();
    }

    let mut affiliation_ids: Vec<String> = Vec::new();
    let mut marks: Vec<Vec<usize>> = Vec::with_capacity(authors.len());
    for author in &authors {
        let mut author_marks = Vec::new();
        for affiliation in &author.affiliations {
            let index = match affiliation_ids
                .iter()
                .position(|known| known == affiliation)
            {
                Some(index) => index,
                None => {
                    affiliation_ids.push(affiliation.clone());
                    affiliation_ids.len() - 1
                }
            };
            if !author_marks.contains(&index) {
                author_marks.push(index);
            }
        }
        marks.push(author_marks);
    }

    let mut rendered_authors = Vec::new();
    for (author, author_marks) in authors.iter().zip(marks.iter()) {
        let mut attrs = String::new();
        if let Some(orcid) = &author.orcid {
            attrs.push_str(&format!(" data-orcid=\"{}\"", escape(orcid)));
        }
        if let Some(ror) = &author.ror {
            attrs.push_str(&format!(" data-ror=\"{}\"", escape(ror)));
        }
        if template.affiliations && !author_marks.is_empty() {
            let numbers: Vec<String> = author_marks
                .iter()
                .map(|index| (index + 1).to_string())
                .collect();
            attrs.push_str(&format!(
                " data-affiliation=\"{}\"",
                escape(&numbers.join(","))
            ));
        }
        let mut inner = String::new();
        if let Some(name) = &author.name {
            inner.push_str(&format!(
                "<span class=\"author-name\">{}</span>",
                escape(name)
            ));
        }
        if template.affiliations {
            for index in author_marks {
                let number = index + 1;
                inner.push_str(&format!(
                    "<sup class=\"affiliation-mark\" data-affiliation=\"{number}\">{number}</sup>"
                ));
            }
        }
        if inner.is_empty() {
            continue;
        }
        rendered_authors.push(format!("<span class=\"author\"{attrs}>{inner}</span>"));
    }
    if rendered_authors.is_empty() {
        if let Some(name) = non_empty(byline.get("name").and_then(|value| value.as_str())) {
            return format!(
                "<p class=\"byline\"><span class=\"author\"><span class=\"author-name\">{}</span></span></p>\n",
                escape(name)
            );
        }
        return String::new();
    }

    let mut out = String::from("<p class=\"byline\">\n");
    for (index, author) in rendered_authors.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(author);
    }
    out.push_str("\n</p>\n");
    if template.affiliations && !affiliation_ids.is_empty() {
        out.push_str("<ol class=\"affiliations\">\n");
        for (index, affiliation) in affiliation_ids.iter().enumerate() {
            let number = index + 1;
            out.push_str(&format!(
                "<li class=\"affiliation\" id=\"{anchor}-affiliation-{number}\" data-affiliation=\"{number}\"><span class=\"affiliation-number\">{number}</span><span class=\"affiliation-name\">{}</span></li>\n",
                escape(affiliation)
            ));
        }
        out.push_str("</ol>\n");
    }
    out
}

fn first_para_id(blocks: &[Block]) -> Option<&str> {
    for block in blocks {
        match block {
            Block::Para(para) => return Some(&para.id),
            Block::Section(section) => {
                if let Some(id) = first_para_id(&section.blocks) {
                    return Some(id);
                }
            }
            Block::Part(part) => {
                if let Some(blocks) = &part.blocks {
                    if let Some(id) = first_para_id(blocks) {
                        return Some(id);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn render_article_blocks(
    blocks: &[Block],
    hierarchy: Option<&HierarchySchema>,
    drop_cap_id: Option<&str>,
) -> String {
    let mut out = String::new();
    for block in blocks {
        match block {
            Block::Section(section) => {
                let level = section.level.clamp(1, 6);
                let mut attrs = format!(
                    "<section id=\"{}\" class=\"section\" data-level=\"{}\"",
                    escape(&section.id),
                    section.level
                );
                if let Some(level_name) = section
                    .level_name
                    .as_deref()
                    .filter(|name| !name.is_empty())
                {
                    attrs.push_str(&format!(" data-level-name=\"{}\"", escape(level_name)));
                }
                if let Some(label) = section.label.as_deref().filter(|label| !label.is_empty()) {
                    attrs.push_str(&format!(" data-label=\"{}\"", escape(label)));
                }
                out.push_str(&format!("{attrs}>\n"));
                out.push_str(&format!(
                    "<h{level}>{}</h{level}>\n",
                    heading_contents(section, hierarchy.is_some())
                ));
                out.push_str(&render_article_blocks(
                    &section.blocks,
                    hierarchy,
                    drop_cap_id,
                ));
                out.push_str("</section>\n");
            }
            Block::Para(para) => {
                if drop_cap_id == Some(para.id.as_str()) {
                    out.push_str(&format!(
                        "<p id=\"{}\" class=\"drop-cap\">{}</p>\n",
                        escape(&para.id),
                        render_inlines(&para.inlines)
                    ));
                } else {
                    out.push_str(&render_block(block, hierarchy));
                }
            }
            Block::Note(note) => {
                out.push_str(&format!(
                    "<aside id=\"{}\" class=\"sidebar\">\n{}</aside>\n",
                    escape(&note.id),
                    render_article_blocks(&note.blocks, hierarchy, None)
                ));
            }
            Block::Example(example) => {
                out.push_str(&format!(
                    "<aside id=\"{}\" class=\"callout example\">\n{}</aside>\n",
                    escape(&example.id),
                    render_article_blocks(&example.blocks, hierarchy, None)
                ));
            }
            Block::Construct(construct) => {
                out.push_str(&render_article_construct(construct, block, hierarchy));
            }
            _ => out.push_str(&render_block(block, hierarchy)),
        }
    }
    out
}

fn render_article_construct(
    construct: &Construct,
    block: &Block,
    hierarchy: Option<&HierarchySchema>,
) -> String {
    let data = construct.data.as_ref();
    let data_text = |keys: &[&str]| -> Option<String> {
        let data = data?;
        keys.iter()
            .find_map(|key| data.get(*key))
            .and_then(|value| value.as_str())
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string)
    };
    match construct.role.as_str() {
        "pull-quote" | "pullquote" => {
            let mut out = format!(
                "<blockquote id=\"{}\" class=\"pull-quote\">\n",
                escape(&construct.id)
            );
            if let Some(text) = data_text(&["text", "quote"]) {
                out.push_str(&format!("<p>{}</p>\n", escape(&text)));
            }
            if let Some(attribution) = data_text(&["attribution", "source"]) {
                out.push_str(&format!(
                    "<footer class=\"pull-quote-attribution\">{}</footer>\n",
                    escape(&attribution)
                ));
            }
            out.push_str("</blockquote>\n");
            out
        }
        "sidebar" | "callout" => {
            let class = if construct.role == "sidebar" {
                "sidebar"
            } else {
                "callout"
            };
            let mut out = format!(
                "<aside id=\"{}\" class=\"{class}\">\n",
                escape(&construct.id)
            );
            if let Some(title) = data_text(&["title"]) {
                out.push_str(&format!(
                    "<p class=\"sidebar-title\">{}</p>\n",
                    escape(&title)
                ));
            }
            if let Some(text) = data_text(&["text", "body"]) {
                out.push_str(&format!("<p>{}</p>\n", escape(&text)));
            }
            out.push_str("</aside>\n");
            out
        }
        "column-break" => format!(
            "<div id=\"{}\" class=\"column-break\" aria-hidden=\"true\"></div>\n",
            escape(&construct.id)
        ),
        _ => render_block(block, hierarchy),
    }
}

fn render_references(article: &Article) -> String {
    let Some(references) = &article.references else {
        return String::new();
    };
    let reference_text = |reference: &serde_json::Map<String, serde_json::Value>| {
        ["text", "title", "citation"]
            .iter()
            .find_map(|key| reference.get(*key))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let entries: Vec<&serde_json::Map<String, serde_json::Value>> = references
        .iter()
        .filter(|reference| reference_text(reference).is_some())
        .collect();
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "<section class=\"article-references\">\n<h4 class=\"references-title\">References</h4>\n<ol class=\"references\">\n",
    );
    for reference in entries {
        let label = reference
            .get("label")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|label| !label.is_empty());
        out.push_str("<li class=\"reference\"");
        if let Some(label) = label {
            out.push_str(&format!(" data-label=\"{}\"", escape(label)));
        }
        out.push('>');
        if let Some(label) = label {
            out.push_str(&format!(
                "<span class=\"reference-label\">{}</span> ",
                escape(label)
            ));
        }
        if let Some(text) = reference_text(reference) {
            out.push_str(&format!(
                "<span class=\"reference-text\">{}</span>",
                escape(&text)
            ));
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ol>\n</section>\n");
    out
}

/// Render a Content document as a full reflowable HTML5 document with
/// default options (TOC enabled, no embedded CSS).
pub fn render_reflowable_html(content: &Content) -> String {
    render_reflowable_html_with(content, &ReflowableHtmlOptions::default())
}

/// Render a Content document as a full reflowable HTML5 document. Layout
/// comes exclusively from the semantic blocks and the optional caller CSS —
/// never from PSM/PPS.
pub fn render_reflowable_html_with(content: &Content, options: &ReflowableHtmlOptions) -> String {
    let lang = options
        .lang
        .clone()
        .or_else(|| content.meta.lang.clone())
        .unwrap_or_else(|| "und".to_string());
    let title = options
        .title
        .clone()
        .or_else(|| content.meta.title.clone())
        .or_else(|| {
            content
                .publication
                .as_ref()
                .map(|publication| publication.title.clone())
        })
        .unwrap_or_else(|| "Untitled".to_string());
    let dir = match content.meta.direction {
        Some(Direction::Ltr) => " dir=\"ltr\"",
        Some(Direction::Rtl) => " dir=\"rtl\"",
        None => "",
    };
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n");
    out.push_str(&format!(
        "<html lang=\"{}\"{dir}>\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n",
        escape(&lang),
        escape(&title)
    ));
    if let Some(css) = &options.css {
        out.push_str("<style>\n");
        out.push_str(css);
        if !css.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("</style>\n");
    }
    out.push_str("</head>\n<body>\n");
    if options.toc {
        let headings = collect_headings(content);
        if !headings.is_empty() {
            out.push_str(&render_toc(&headings, ""));
        }
    }
    out.push_str("<main class=\"arrolio-content\">\n");
    out.push_str(&render_reflowable_body(content));
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn render_toc(headings: &[HeadingEntry], href_prefix: &str) -> String {
    let mut out = String::new();
    out.push_str("<nav class=\"toc\" aria-label=\"Table of contents\">\n<h2>Contents</h2>\n<ol>\n");
    for heading in headings {
        let href = format!("{href_prefix}#{}", heading.id);
        out.push_str(&format!(
            "<li class=\"toc-level-{}\"><a href=\"{}\">{}</a></li>\n",
            heading.level,
            escape(&href),
            escape(&heading.title)
        ));
    }
    out.push_str("</ol>\n</nav>\n");
    out
}

fn render_blocks(blocks: &[Block], hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = String::new();
    for block in blocks {
        out.push_str(&render_block(block, hierarchy));
    }
    out
}

fn render_block(block: &Block, hierarchy: Option<&HierarchySchema>) -> String {
    match block {
        Block::Section(section) => {
            let level = section.level.clamp(1, 6);
            let mut attrs = format!(
                "<section id=\"{}\" class=\"section\" data-level=\"{}\"",
                escape(&section.id),
                section.level
            );
            if let Some(level_name) = section
                .level_name
                .as_deref()
                .filter(|name| !name.is_empty())
            {
                attrs.push_str(&format!(" data-level-name=\"{}\"", escape(level_name)));
            }
            if let Some(label) = section.label.as_deref().filter(|label| !label.is_empty()) {
                attrs.push_str(&format!(" data-label=\"{}\"", escape(label)));
            }
            let mut out = format!("{attrs}>\n");
            out.push_str(&format!(
                "<h{level}>{}</h{level}>\n",
                heading_contents(section, hierarchy.is_some())
            ));
            out.push_str(&render_blocks(&section.blocks, hierarchy));
            out.push_str("</section>\n");
            out
        }
        Block::Para(para) => format!(
            "<p id=\"{}\">{}</p>\n",
            escape(&para.id),
            render_inlines(&para.inlines)
        ),
        Block::List(list) => render_list(list, hierarchy),
        Block::Table(table) => render_table(table, hierarchy),
        Block::Figure(figure) => {
            let mut out = format!("<figure id=\"{}\">\n", escape(&figure.id));
            match &figure.content {
                FigureContent::Image(image) => {
                    let alt = image.alt.as_deref().unwrap_or("");
                    out.push_str(&format!(
                        "<img src=\"{}\" alt=\"{}\"/>\n",
                        escape(&image.resource),
                        escape(alt)
                    ));
                }
                FigureContent::Drawing { drawing } => {
                    let trimmed = drawing.trim();
                    if trimmed.to_ascii_lowercase().starts_with("<svg") {
                        out.push_str(trimmed);
                        out.push('\n');
                    } else {
                        out.push_str(&format!(
                            "<div class=\"drawing\">{}</div>\n",
                            escape(drawing)
                        ));
                    }
                }
            }
            if let Some(caption) = &figure.caption {
                out.push_str(&format!(
                    "<figcaption>{}</figcaption>\n",
                    render_inlines(caption)
                ));
            }
            out.push_str("</figure>\n");
            out
        }
        Block::Formula(formula) => {
            let math = formula.mathml.trim();
            let mathml = if math.starts_with("<math") {
                formula.mathml.clone()
            } else {
                format!(
                    "<math xmlns=\"http://www.w3.org/1998/Math/MathML\">{}</math>",
                    formula.mathml
                )
            };
            format!(
                "<div id=\"{}\" class=\"formula\">{mathml}</div>\n",
                escape(&formula.id)
            )
        }
        Block::Note(note) => format!(
            "<aside id=\"{}\" class=\"note\">\n{}</aside>\n",
            escape(&note.id),
            render_blocks(&note.blocks, hierarchy)
        ),
        Block::Example(example) => format!(
            "<aside id=\"{}\" class=\"example\">\n{}</aside>\n",
            escape(&example.id),
            render_blocks(&example.blocks, hierarchy)
        ),
        Block::Definition(definition) => format!(
            "<dl id=\"{}\">\n<dt>{}</dt>\n<dd>\n{}</dd>\n</dl>\n",
            escape(&definition.id),
            render_inlines(&definition.term),
            render_blocks(&definition.blocks, hierarchy)
        ),
        Block::VerseLine(line) => format!(
            "<div id=\"{}\" class=\"verse-line\">{}</div>\n",
            escape(&line.id),
            render_inlines(&line.inlines)
        ),
        Block::Stanza(stanza) => format!(
            "<div id=\"{}\" class=\"stanza\">\n{}</div>\n",
            escape(&stanza.id),
            render_blocks(&stanza.blocks, hierarchy)
        ),
        Block::TextBlock(text_block) => format!(
            "<div id=\"{}\" class=\"text-block\">{}</div>\n",
            escape(&text_block.id),
            render_inlines(&text_block.inlines)
        ),
        Block::Part(part) => {
            let mut out = format!(
                "<section id=\"{}\" class=\"part\" data-number=\"{}\">\n",
                escape(&part.id),
                part.number
            );
            if let Some(title) = &part.title {
                out.push_str(&format!(
                    "<h1 class=\"part-title\">{}</h1>\n",
                    escape(title)
                ));
            }
            if let Some(blocks) = &part.blocks {
                out.push_str(&render_blocks(blocks, hierarchy));
            }
            out.push_str("</section>\n");
            out
        }
        Block::Construct(construct) => {
            let mut inner = String::new();
            if let Some(data) = &construct.data {
                if let Some(text) = data.get("text").and_then(|value| value.as_str()) {
                    inner = escape(text);
                }
            }
            format!(
                "<div id=\"{}\" class=\"construct\" data-role=\"{}\">{inner}</div>\n",
                escape(&construct.id),
                escape(&construct.role)
            )
        }
    }
}

fn render_list(list: &List, hierarchy: Option<&HierarchySchema>) -> String {
    let tag = if list.ordered.unwrap_or(false) {
        "ol"
    } else {
        "ul"
    };
    let mut out = format!("<{tag} id=\"{}\">\n", escape(&list.id));
    for item in &list.items {
        out.push_str(&format!("<li id=\"{}\">", escape(&item.id)));
        if let Some(inlines) = &item.inlines {
            out.push_str(&render_inlines(inlines));
        }
        if let Some(blocks) = &item.blocks {
            out.push_str(&render_blocks(blocks, hierarchy));
        }
        out.push_str("</li>\n");
    }
    out.push_str(&format!("</{tag}>\n"));
    out
}

fn render_table(table: &Table, hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = format!("<table id=\"{}\">\n", escape(&table.id));
    let header_count = table
        .header_rows
        .map_or(0, |count| count as usize)
        .min(table.rows.len());
    let (header_rows, body_rows) = table.rows.split_at(header_count);
    if !header_rows.is_empty() {
        out.push_str("<thead>\n");
        for row in header_rows {
            out.push_str(&render_table_row(row, true, hierarchy));
        }
        out.push_str("</thead>\n");
    }
    if !body_rows.is_empty() {
        out.push_str("<tbody>\n");
        for row in body_rows {
            out.push_str(&render_table_row(row, false, hierarchy));
        }
        out.push_str("</tbody>\n");
    }
    out.push_str("</table>\n");
    out
}

fn render_table_row(row: &TableRow, header: bool, hierarchy: Option<&HierarchySchema>) -> String {
    let mut out = format!("<tr id=\"{}\">", escape(&row.id));
    for cell in &row.cells {
        out.push_str(&render_table_cell(cell, header, hierarchy));
    }
    out.push_str("</tr>\n");
    out
}

fn render_table_cell(
    cell: &TableCell,
    header: bool,
    hierarchy: Option<&HierarchySchema>,
) -> String {
    let tag = if header { "th" } else { "td" };
    let mut attrs = format!(" id=\"{}\"", escape(&cell.id));
    if let Some(colspan) = cell.colspan {
        if colspan > 0 {
            attrs.push_str(&format!(" colspan=\"{colspan}\""));
        }
    }
    if let Some(rowspan) = cell.rowspan {
        if rowspan > 0 {
            attrs.push_str(&format!(" rowspan=\"{rowspan}\""));
        }
    }
    if header {
        attrs.push_str(" scope=\"col\"");
    }
    let mut inner = String::new();
    if let Some(inlines) = &cell.inlines {
        inner.push_str(&render_inlines(inlines));
    }
    if let Some(blocks) = &cell.blocks {
        inner.push_str(&render_blocks(blocks, hierarchy));
    }
    format!("<{tag}{attrs}>{inner}</{tag}>\n")
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        out.push_str(&render_inline(inline));
    }
    out
}

fn render_inline(inline: &Inline) -> String {
    match inline {
        Inline::Text(text) => escape(&text.text),
        Inline::Span(span) => {
            let role = escape(&span.role);
            let id = span
                .id
                .as_deref()
                .map(|id| format!(" id=\"{}\"", escape(id)))
                .unwrap_or_default();
            format!(
                "<span class=\"{role}\" data-role=\"{role}\"{id}>{}</span>",
                render_inlines(&span.inlines)
            )
        }
        Inline::Link(link) => format!(
            "<a href=\"{}\">{}</a>",
            escape(&link.target),
            render_inlines(&link.inlines)
        ),
        Inline::Xref(xref) => {
            let (target, href, label) = xref_parts(xref);
            format!(
                "<a class=\"xref\" href=\"{}\" data-target=\"{}\">{}</a>",
                escape(&href),
                escape(&target),
                escape(&label)
            )
        }
        Inline::NoteRef(note_ref) => {
            let id = escape(&note_ref.annotation_id);
            format!("<a class=\"noteref\" href=\"#{id}\" data-annotation-id=\"{id}\">{id}</a>")
        }
        Inline::Ruby(ruby) => format!(
            "<ruby><rb>{}</rb><rt>{}</rt></ruby>",
            render_inlines(&ruby.base),
            render_inlines(&ruby.annotation)
        ),
    }
}

/// Resolve an Xref into `(data-target, href, label)`.
fn xref_parts(xref: &Xref) -> (String, String, String) {
    match &xref.target {
        XrefTarget::Text(target) => {
            let href = resolve_xref_href(target);
            let label = xref.text.clone().unwrap_or_else(|| target.clone());
            (target.clone(), href, label)
        }
        XrefTarget::Structured(map) => {
            let lookup = |key: &str| {
                map.get(key)
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            };
            let raw_target = lookup("target")
                .or_else(|| lookup("id"))
                .or_else(|| lookup("node"))
                .or_else(|| lookup("href"))
                .unwrap_or_default();
            let href = match lookup("href") {
                Some(href) => href,
                None => resolve_xref_href(&raw_target),
            };
            let label = xref
                .text
                .clone()
                .or_else(|| lookup("text"))
                .unwrap_or_else(|| raw_target.clone());
            (raw_target, href, label)
        }
    }
}

fn resolve_xref_href(target: &str) -> String {
    if target.starts_with('#') || target.contains(':') || target.contains('/') {
        target.to_string()
    } else {
        format!("#{target}")
    }
}

/// Plain-text projection of inline content (used for TOC/nav labels, where
/// nested anchors are not allowed).
fn inline_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Span(span) => out.push_str(&inline_plain_text(&span.inlines)),
            Inline::Link(link) => out.push_str(&inline_plain_text(&link.inlines)),
            Inline::Xref(xref) => out.push_str(&xref_parts(xref).2),
            Inline::NoteRef(note_ref) => out.push_str(&note_ref.annotation_id),
            Inline::Ruby(ruby) => {
                out.push_str(&inline_plain_text(&ruby.base));
                out.push_str(&inline_plain_text(&ruby.annotation));
            }
        }
    }
    out
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
