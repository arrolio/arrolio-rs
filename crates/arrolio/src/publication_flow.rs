//! Publication issue → PSM/PDF layout pipeline (design 14, design issue #31).
//!
//! [`issue_flowables`] turns a publication [`Issue`]
//! (sections of [`Article`]s) into a deterministic list of engine
//! [`Flowable`]s driven by a [`LayoutSpec`] (page master and styles) and a
//! [`PublicationLayout`] (page templates, TOC options and the content-type
//! taxonomy):
//!
//! * **Cover page** — cover title, subtitle, issue line (volume, number,
//!   date), cover lines and issuers, followed by a page break.
//! * **Masthead page** — publication title, issue line, page range, ISSN,
//!   languages and masthead fields (issuer, publisher, editor, statement).
//! * **TOC page(s)** — section groups in the configured TOC order, article
//!   titles (and, at `toc.depth >= 3`, top-level article sections) with dot
//!   leaders and page numbers resolved from the actual layout pass
//!   ([`TocLineFlowable`]). Content types whose `toc` flag is false (for
//!   example `errata`) are skipped.
//! * **Section dividers** — one page per section with the section title.
//! * **Article open** — kicker, title (heading anchored for the TOC),
//!   subtitle, byline with affiliation superscripts and identifiers
//!   (ORCID/ROR), abstract, keywords, DOI, citation line and license.
//! * **Article body** — paragraphs with inline runs (spans, links,
//!   cross-references, ruby, note references), sections (subheadings),
//!   lists, tables, notes (sidebars), examples, figures and constructs
//!   (`pull-quote`, `sidebar`, `callout`, `column-break`). When the
//!   resolved page template has more than one column the body is wrapped in
//!   [`TwoColumnBlock`]s (title/abstract/byline stay outside, spanning the
//!   page, mirroring `column-span: all`); column breaks split the body into
//!   explicit column segments and the columns are balanced by measured
//!   height. The engine's [`TwoColumnBlock`] models two side-by-side
//!   columns, so templates configured with more than two columns fall back
//!   to two columns. Column-spanning body elements (`figure`, `table`,
//!   `pull-quote`) are placed inside the column stream because the flowable
//!   model has no column-span construct.
//! * **References** — rendered after the body as a labelled list.
//! * **Footnotes** — `NoteRef` inline references whose annotation is found
//!   in the article's `annotations` extension data emit a superscript marker
//!   run and a [`FootnoteMarkerFlowable`]; the engine lays the footnote body
//!   out at the page bottom.
//!
//! Drop caps (`PageTemplate::drop_cap`) are a CSS `::first-letter`
//! construct; the PSM text flow has no first-letter box, so the flag is
//! accepted without changing the paragraph style (a renderer-level
//! first-letter hook is left to a future PSM construct).
//!
//! [`layout_issue`] runs the multi-pass resolver
//! ([`crate::resolver::resolve_layout`]) so TOC page numbers are taken from
//! the previous pass's resolved target pages until a fixed point is
//! reached. [`render_issue_pdf`] lowers the resulting PSM to PPS and
//! renders a multi-page PDF with the publication title and language as
//! document metadata.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::common::{
    Alignment, BreakValue, DecorationKind, Direction, HierarchySchema, Indent, Rect,
    Style as CommonStyle,
};
use crate::content::{
    annotation_plain_text, inlines_plain_text, Annotation, Article, Block, Construct,
    FigureContent, Inline, Issue, List as ContentList, Note as ContentNote, Publication,
    PublicationSection, Section, Table as ContentTable, XrefTarget,
};
use crate::engine::layout_flowables_with_context;
use crate::error::{ModelError, Result};
use crate::flow_context::FlowContext;
use crate::flowables::{
    FigureFlowable, Flowable, Footnote, FootnoteMarkerFlowable, HeadingFlowable, ImageFlowable,
    ListFlowable, ListItem, ListKind, NoteFlowable, PageBreak, PageSequenceStart, TextFlowable,
    TextStyle, TocLineFlowable, TwoColumnBlock,
};
use crate::geometry::length_to_pt;
use crate::layoutspec::{LayoutSpec, PageMaster};
use crate::pps::lower_psm;
use crate::psm::{DocumentInfo, LayoutDocument};
use crate::publication::DEFAULT_CONTENT_TYPE;
use crate::publication_layout::{PageTemplate, PublicationLayout, TocOptions};
use crate::render_pdf::{
    render_document_with_options_and_report, DocumentMetadata, PdfPage, RenderOptions, RenderReport,
};
use crate::resolver::{resolve_layout, ConvergenceRecord, ResolutionState, DEFAULT_MAX_PASSES};
use crate::table::{
    Table as LayoutTable, TableCell as LayoutTableCell, TableFlowable, TableRow as LayoutTableRow,
};
use crate::textlayout::{BaselineShift, ParagraphRun};
use crate::toc_builder;

/// One table-of-contents entry produced by the issue flow builder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    /// Entry label (article title, or subsection heading title).
    pub title: String,
    /// Anchor id of the heading the entry points at.
    pub anchor: String,
    /// `1` for an article entry, `2` for a top-level article subsection.
    pub level: u32,
    /// Canonical content-type kind of the article (`article`, `column`, ...).
    pub kind: String,
    /// Title of the section group containing the entry.
    pub section: String,
    /// Page number shown in the TOC (resolved from the layout pass in
    /// [`layout_issue`]; the declared page range start in
    /// [`issue_flowables`]).
    pub page_number: u32,
}

/// Result of building the flowables for one publication issue.
#[derive(Debug, Clone)]
pub struct IssueFlowPlan {
    /// Flowables in reading order (cover, masthead, TOC, section dividers,
    /// articles).
    pub flowables: Vec<Flowable>,
    /// TOC entries in rendered order.
    pub toc: Vec<TocEntry>,
    /// Anchors assigned to heading flowables (cover, masthead, TOC, section
    /// dividers, article titles and article subsections), in document order.
    pub heading_ids: Vec<String>,
    /// The anchor → page-number map used for the TOC lines of this plan.
    pub page_numbers: BTreeMap<String, u32>,
}

/// Result of laying out a publication issue through the multi-pass resolver.
#[derive(Debug, Clone)]
pub struct IssueLayout {
    /// Final Paged Stream Model.
    pub document: LayoutDocument,
    /// Flow context of the final layout pass (heading entries and resolved
    /// target pages).
    pub context: FlowContext,
    /// The flow plan of the final pass, with resolved TOC page numbers.
    pub plan: IssueFlowPlan,
    /// Multi-pass convergence record.
    pub convergence: ConvergenceRecord,
}

/// Builds the flowable plan for `issue` with the default page-number map
/// (the declared article page-range starts).
///
/// The returned [`IssueFlowPlan`] contains the flowables in reading order,
/// the TOC entries (with declared page numbers), the heading anchors and
/// the anchor → page map used for the TOC lines. Use [`layout_issue`] to
/// resolve the TOC page numbers from the actual layout.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when `spec` has no page masters or
/// when the issue has no sections.
pub fn issue_flowables(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
) -> Result<IssueFlowPlan> {
    let pages = declared_page_numbers(issue);
    build_flow_plan(publication, issue, layout, spec, &pages)
}

/// Lays out `issue` through the multi-pass resolver and returns the final
/// Paged Stream Model. TOC page numbers are resolved from the actual layout
/// passes.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when `spec` has no page masters or
/// the issue has no sections, and propagates layout-pass errors.
pub fn layout_issue(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
) -> Result<LayoutDocument> {
    Ok(layout_issue_with_context(publication, issue, layout, spec)?.document)
}

/// Like [`layout_issue`], returning the final layout document, its flow
/// context, the final flow plan and the convergence record.
///
/// # Errors
///
/// Returns [`ModelError::Validation`] when `spec` has no page masters or
/// the issue has no sections, and propagates layout-pass errors.
pub fn layout_issue_with_context(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
) -> Result<IssueLayout> {
    layout_issue_inner(publication, issue, layout, spec, DEFAULT_MAX_PASSES)
}

/// Runs the layout passes with an explicit pass limit
/// (`ARO-ENGINE-004` is appended when the resolver does not converge).
///
/// # Errors
///
/// Same as [`layout_issue_with_context`].
pub fn layout_issue_with_max_passes(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
    max_passes: u32,
) -> Result<IssueLayout> {
    layout_issue_inner(publication, issue, layout, spec, max_passes)
}

/// Renders `issue` as multi-page PDF bytes using the default render options
/// (standard-14 fonts, no conformance claim) and the publication title and
/// primary language as document metadata.
///
/// # Errors
///
/// Same as [`layout_issue_with_context`], plus PDF rendering errors.
pub fn render_issue_pdf(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
) -> Result<Vec<u8>> {
    Ok(
        render_issue_pdf_with_options(publication, issue, layout, spec, &RenderOptions::default())?
            .bytes,
    )
}

/// Like [`render_issue_pdf`], with explicit render options, returning the
/// PDF bytes and the renderer diagnostics.
///
/// # Errors
///
/// Same as [`render_issue_pdf`].
pub fn render_issue_pdf_with_options(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
    options: &RenderOptions,
) -> Result<RenderReport> {
    let issue_layout = layout_issue_with_context(publication, issue, layout, spec)?;
    let psm = &issue_layout.document;
    let presentations = lower_psm(psm);
    let pages: Vec<PdfPage<'_>> = presentations
        .iter()
        .zip(psm.pages.iter())
        .map(|(presentation, page)| PdfPage {
            presentation,
            width: page.media_box.width,
            height: page.media_box.height,
        })
        .collect();
    let metadata = DocumentMetadata {
        title: Some(publication.title.clone()),
        lang: Some(issue_document_lang(publication, issue)),
        ..DocumentMetadata::default()
    };
    render_document_with_options_and_report(
        &pages,
        Some(&metadata),
        &issue_layout.context.heading_entries,
        options,
    )
}

// ---------------------------------------------------------------------------
// Layout driver
// ---------------------------------------------------------------------------

fn layout_issue_inner(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
    max_passes: u32,
) -> Result<IssueLayout> {
    let (master_name, master) = select_page_master(spec)?;
    validate_issue_shape(issue)?;
    let info = issue_document_info(publication, issue);
    let fallback_pages = declared_page_numbers(issue);
    let mut last_plan: Option<IssueFlowPlan> = None;
    let outcome = resolve_layout(max_passes, ResolutionState::default(), |state, _pass| {
        let mut pages = fallback_pages.clone();
        for (anchor, page) in &state.targets {
            pages.insert(anchor.clone(), *page);
        }
        let plan = build_flow_plan(publication, issue, layout, spec, &pages)?;
        let mut context = FlowContext::new();
        let document = layout_flowables_with_context(
            master,
            master_name,
            &plan.flowables,
            info.clone(),
            Some(spec),
            &mut context,
        );
        last_plan = Some(plan);
        Ok((document, context))
    })?;
    let plan = last_plan.ok_or_else(|| {
        ModelError::Validation("publication layout produced no layout passes".to_string())
    })?;
    Ok(IssueLayout {
        document: outcome.document,
        context: outcome.context,
        plan,
        convergence: outcome.convergence,
    })
}

fn select_page_master(spec: &LayoutSpec) -> Result<(&str, &PageMaster)> {
    if spec.page_masters.is_empty() {
        return Err(ModelError::Validation(
            "publication layout requires at least one page master in LayoutSpec.page_masters"
                .to_string(),
        ));
    }
    for key in ["publication", "body", "default"] {
        if let Some(master) = spec.page_masters.get(key) {
            return Ok((key, master));
        }
    }
    let (name, master) =
        spec.page_masters.iter().next().ok_or_else(|| {
            ModelError::Validation("LayoutSpec.page_masters is empty".to_string())
        })?;
    Ok((name.as_str(), master))
}

fn validate_issue_shape(issue: &Issue) -> Result<()> {
    if issue.sections.as_deref().unwrap_or(&[]).is_empty() {
        return Err(ModelError::Validation(
            "publication issue has no sections to lay out".to_string(),
        ));
    }
    Ok(())
}

fn issue_document_info(publication: &Publication, issue: &Issue) -> DocumentInfo {
    DocumentInfo {
        id: issue.pubid.clone(),
        title: publication.title.clone(),
        lang: issue_document_lang(publication, issue),
        direction: Direction::Ltr,
    }
}

fn issue_document_lang(publication: &Publication, issue: &Issue) -> String {
    if let Some(lang) = publication
        .languages
        .iter()
        .flatten()
        .map(|language| language.trim())
        .find(|language| !language.is_empty())
    {
        return lang.to_string();
    }
    if let Some(lang) = issue
        .sections
        .iter()
        .flatten()
        .flat_map(|section| section.articles.iter().flatten())
        .filter_map(|article| article.lang.as_deref())
        .map(str::trim)
        .find(|lang| !lang.is_empty())
    {
        return lang.to_string();
    }
    "und".to_string()
}

fn volume_number_for_issue(publication: &Publication, issue: &Issue) -> Option<i64> {
    for volume in publication.volumes.iter().flatten() {
        for candidate in volume.issues.iter().flatten() {
            if candidate == issue {
                return Some(volume.number);
            }
        }
    }
    for volume in publication.volumes.iter().flatten() {
        for candidate in volume.issues.iter().flatten() {
            if candidate.pubid.is_some() && candidate.pubid == issue.pubid {
                return Some(volume.number);
            }
        }
    }
    None
}

fn declared_page_numbers(issue: &Issue) -> BTreeMap<String, u32> {
    let mut pages = BTreeMap::new();
    for section in issue.sections.iter().flatten() {
        for article in section.articles.iter().flatten() {
            let anchor = article_anchor(article);
            let start = article.page_range.map(|range| range[0]).unwrap_or(0);
            pages.insert(anchor, start);
            if let Some(body) = &article.body {
                for block in body {
                    if let Block::Section(section) = block {
                        pages.entry(section.id.clone()).or_insert(start);
                    }
                }
            }
        }
    }
    pages
}

// ---------------------------------------------------------------------------
// Flow plan builder
// ---------------------------------------------------------------------------

fn build_flow_plan(
    publication: &Publication,
    issue: &Issue,
    layout: &PublicationLayout,
    spec: &LayoutSpec,
    pages: &BTreeMap<String, u32>,
) -> Result<IssueFlowPlan> {
    let (master_name, master) = select_page_master(spec)?;
    validate_issue_shape(issue)?;
    let geometry = master.geometry(master_name);
    let body = geometry.body().copied().ok_or_else(|| {
        ModelError::Validation("page master has no body region for publication layout".to_string())
    })?;
    let sheet = StyleSheet::new(spec.styles.as_ref());
    let mut builder = FlowPlanBuilder {
        publication,
        issue,
        volume_number: volume_number_for_issue(publication, issue),
        layout,
        sheet,
        pages,
        body,
        toc_options: layout.toc_options(issue),
        out: Vec::new(),
        toc_entries: Vec::new(),
        heading_ids: Vec::new(),
        article_ctx: ArticleContext::default(),
    };
    builder.build();
    Ok(IssueFlowPlan {
        flowables: builder.out,
        toc: builder.toc_entries,
        heading_ids: builder.heading_ids,
        page_numbers: pages.clone(),
    })
}

#[allow(clippy::large_enum_variant)]
enum BodyItem {
    Flow(Flowable),
    ColumnBreak,
}

struct FlowPlanBuilder<'a> {
    publication: &'a Publication,
    issue: &'a Issue,
    volume_number: Option<i64>,
    layout: &'a PublicationLayout,
    sheet: StyleSheet<'a>,
    pages: &'a BTreeMap<String, u32>,
    body: Rect,
    toc_options: TocOptions,
    out: Vec<Flowable>,
    toc_entries: Vec<TocEntry>,
    heading_ids: Vec<String>,
    article_ctx: ArticleContext,
}

impl FlowPlanBuilder<'_> {
    fn build(&mut self) {
        self.build_cover();
        self.page_break();
        self.build_masthead();
        self.page_break();
        self.build_toc();
        self.page_break();
        self.build_sections();
    }

    fn page_break(&mut self) {
        if !matches!(self.out.last(), Some(Flowable::PageBreak(_))) {
            self.out.push(Flowable::PageBreak(PageBreak::new()));
        }
    }

    fn page_for(&self, anchor: &str) -> u32 {
        self.pages.get(anchor).copied().unwrap_or(0)
    }

    fn text_flowable(&self, style_name: &str, text: impl Into<String>) -> TextFlowable {
        let style = self.sheet.style(style_name);
        let text = text.into();
        TextFlowable::new(vec![run_for(&style, &text, None, None)], style)
    }

    fn make_heading(
        &mut self,
        style_name: &str,
        text: impl Into<String>,
        level: u32,
        id: Option<String>,
    ) -> Flowable {
        let style = self.sheet.style(style_name);
        let mut heading = HeadingFlowable::new(text, style).with_level(level);
        if let Some(id) = id {
            self.heading_ids.push(id.clone());
            heading = heading.with_id(id);
        }
        Flowable::Heading(heading)
    }

    fn push_heading(
        &mut self,
        style_name: &str,
        text: impl Into<String>,
        level: u32,
        id: Option<String>,
    ) {
        let heading = self.make_heading(style_name, text, level, id);
        self.out.push(heading);
    }

    fn push_text(&mut self, style_name: &str, text: impl Into<String>) {
        let flowable = self.text_flowable(style_name, text);
        self.out.push(Flowable::Text(flowable));
    }

    fn issue_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(volume) = self.volume_number {
            parts.push(format!("Volume {volume}"));
        }
        if let Some(number) = non_empty(self.issue.number.as_deref()) {
            parts.push(format!("No. {number}"));
        }
        if let Some(date) = non_empty(self.issue.date.as_deref()) {
            parts.push(date.to_string());
        }
        parts.join(" · ")
    }

    // ---- cover ----

    fn build_cover(&mut self) {
        self.out
            .push(Flowable::PageSequence(PageSequenceStart::new("cover")));
        let cover = self.issue.cover.as_ref();
        let title = cover
            .and_then(|map| map.get("title"))
            .and_then(Value::as_str)
            .and_then(|title| non_empty(Some(title)))
            .unwrap_or(&self.publication.title)
            .to_string();
        self.push_heading("cover_title", title, 1, Some("cover-title".to_string()));
        if let Some(subtitle) = cover
            .and_then(|map| map.get("subtitle"))
            .and_then(Value::as_str)
            .and_then(|subtitle| non_empty(Some(subtitle)))
        {
            self.push_text("cover_subtitle", subtitle);
        }
        let issue_line = self.issue_line();
        if !issue_line.is_empty() {
            self.push_text("cover_issue_line", issue_line);
        }
        if let Some(cover_map) = cover {
            for line in cover_map
                .get("cover_lines")
                .map(value_text_list)
                .unwrap_or_default()
            {
                self.push_text("cover_line", line);
            }
            let issuers = cover_map
                .get("issuers")
                .or_else(|| cover_map.get("issuer"))
                .map(value_text_list)
                .unwrap_or_default();
            for issuer in issuers {
                self.push_text("cover_issuer", issuer);
            }
        }
    }

    // ---- masthead ----

    fn build_masthead(&mut self) {
        self.out
            .push(Flowable::PageSequence(PageSequenceStart::new("masthead")));
        let masthead = self.issue.masthead.as_ref();
        let title = masthead
            .and_then(|map| map.get("title"))
            .and_then(Value::as_str)
            .and_then(|title| non_empty(Some(title)))
            .unwrap_or(&self.publication.title)
            .to_string();
        self.push_heading(
            "masthead_title",
            title.clone(),
            1,
            Some("masthead".to_string()),
        );
        if !title
            .trim()
            .eq_ignore_ascii_case(self.publication.title.trim())
        {
            self.push_text("masthead_publication_title", self.publication.title.clone());
        }
        let issue_line = self.issue_line();
        if !issue_line.is_empty() {
            self.push_text("masthead_issue_line", issue_line);
        }
        if let Some([start, end]) = self.issue.page_range {
            self.push_text("masthead_meta", format!("Pages {start}-{end}"));
        }
        if let Some(issn) = non_empty(self.publication.issn.as_deref()) {
            self.push_text("masthead_meta", format!("ISSN {issn}"));
        }
        let languages: Vec<&str> = self
            .publication
            .languages
            .iter()
            .flatten()
            .map(String::as_str)
            .map(str::trim)
            .filter(|language| !language.is_empty())
            .collect();
        if !languages.is_empty() {
            self.push_text("masthead_meta", languages.join(", "));
        }
        if let Some(masthead_map) = masthead {
            for key in ["issuer", "issuers", "publisher", "editor", "statement"] {
                if let Some(value) = masthead_map.get(key) {
                    for text in value_text_list(value) {
                        self.push_text("masthead_meta", text);
                    }
                }
            }
        }
    }

    // ---- TOC ----

    fn build_toc(&mut self) {
        let mut sequence = PageSequenceStart::new("toc");
        sequence.header_template = Some(self.publication.title.clone());
        sequence.footer_template = Some("%d".to_string());
        self.out.push(Flowable::PageSequence(sequence));
        self.push_heading(
            "toc_title",
            self.toc_options.title.clone(),
            1,
            Some("toc".to_string()),
        );
        let entries = self.toc_entries();
        for (group_title, entries) in entries {
            self.push_text("toc_group", group_title);
            for entry in entries {
                self.push_toc_line(&entry);
                self.toc_entries.push(entry);
            }
        }
    }

    fn toc_entries(&self) -> Vec<(String, Vec<TocEntry>)> {
        let mut groups = Vec::new();
        for section in ordered_toc_sections(self.issue, &self.toc_options) {
            let mut entries = Vec::new();
            for article in section.articles.iter().flatten() {
                let kind = article_kind(article);
                if !self.layout.is_toc_included(kind) {
                    continue;
                }
                let canonical_kind = self.layout.canonical_kind(kind);
                let anchor = article_anchor(article);
                let title = article_title(article);
                entries.push(TocEntry {
                    title: title.clone(),
                    anchor: anchor.clone(),
                    level: 1,
                    kind: canonical_kind.clone(),
                    section: section.title.clone(),
                    page_number: self.page_for(&anchor),
                });
                if self.toc_options.depth >= 3 {
                    for block in article.body.iter().flatten() {
                        if let Block::Section(subsection) = block {
                            entries.push(TocEntry {
                                title: section_heading_text(
                                    subsection,
                                    self.publication.hierarchy.as_ref(),
                                ),
                                anchor: subsection.id.clone(),
                                level: 2,
                                kind: canonical_kind.clone(),
                                section: section.title.clone(),
                                page_number: self.page_for(&subsection.id),
                            });
                        }
                    }
                }
            }
            if !entries.is_empty() {
                groups.push((section.title.clone(), entries));
            }
        }
        groups
    }

    fn push_toc_line(&mut self, entry: &TocEntry) {
        let style_id = toc_builder::style_id_for(entry.level, &BTreeMap::new());
        let style = self.sheet.style(&style_id);
        let flowable = if self.toc_options.leaders {
            Flowable::TocLine(
                TocLineFlowable::new(entry.title.clone(), entry.page_number, style)
                    .with_level(entry.level),
            )
        } else {
            let text = format!("{} {}", entry.title, entry.page_number);
            Flowable::Text(TextFlowable::new(
                vec![run_for(&style, &text, None, None)],
                style,
            ))
        };
        self.out.push(flowable);
    }

    // ---- sections and articles ----

    fn build_sections(&mut self) {
        let sections: Vec<&PublicationSection> = self.issue.sections.iter().flatten().collect();
        let section_count = sections.len();
        for (section_index, section) in sections.iter().enumerate() {
            let mut sequence = PageSequenceStart::new("section-divider");
            sequence.footer_template = Some("%d".to_string());
            self.out.push(Flowable::PageSequence(sequence));
            let anchor = format!("section-{section_index}");
            self.push_heading("section_title", section.title.clone(), 1, Some(anchor));
            let articles: Vec<&Article> = section.articles.iter().flatten().collect();
            let article_count = articles.len();
            if article_count > 0 {
                self.page_break();
            }
            for (article_index, article) in articles.iter().enumerate() {
                let more = article_index + 1 < article_count || section_index + 1 < section_count;
                self.build_article(article, section);
                if more {
                    self.page_break();
                }
            }
            if article_count == 0 && section_index + 1 < section_count {
                self.page_break();
            }
        }
    }

    fn build_article(&mut self, article: &Article, section: &PublicationSection) {
        let kind = article_kind(article);
        let resolved = self.layout.template_for_kind(kind);
        let mut sequence = PageSequenceStart::new(resolved.name.clone());
        sequence.header_template = Some(section.title.clone());
        sequence.footer_template = Some("%d".to_string());
        self.out.push(Flowable::PageSequence(sequence));

        self.build_article_open(article, &resolved.template);

        self.article_ctx = ArticleContext::new(article);
        let body_items = article
            .body
            .as_deref()
            .map(|blocks| self.blocks_items(blocks))
            .unwrap_or_default();
        self.article_ctx = ArticleContext::default();
        self.emit_body_items(body_items, resolved.template.columns);

        self.build_references(article);
    }

    fn build_article_open(&mut self, article: &Article, template: &PageTemplate) {
        let anchor = article_anchor(article);
        if let Some(kicker) = non_empty(article.kicker.as_deref()) {
            self.push_text("article_kicker", kicker.to_string());
        }
        let title = article_title(article);
        self.push_heading("article_title", title, 2, Some(anchor.clone()));
        if let Some(subtitle) = non_empty(article.subtitle.as_deref()) {
            self.push_text("article_subtitle", subtitle.to_string());
        }
        self.build_byline(article, template);
        if let Some(abstract_text) = non_empty(article.abstract_text.as_deref()) {
            self.push_text("article_abstract", abstract_text.to_string());
        }
        let keywords: Vec<&str> = article
            .keywords
            .iter()
            .flatten()
            .map(String::as_str)
            .map(str::trim)
            .filter(|keyword| !keyword.is_empty())
            .collect();
        if !keywords.is_empty() {
            self.push_text(
                "article_keywords",
                format!("Keywords: {}", keywords.join(", ")),
            );
        }
        if let Some(doi) = non_empty(article.doi.as_deref()) {
            self.push_text("article_doi", format!("DOI: {doi}"));
        }
        if let Some(citation) = self.citation_line(article) {
            self.push_text("article_citation", citation);
        }
        if let Some(license) = non_empty(article.license.as_deref()) {
            self.push_text("article_license", format!("License: {license}"));
        }
    }

    fn build_byline(&mut self, article: &Article, template: &PageTemplate) {
        let Some(byline) = article.byline.as_ref() else {
            return;
        };
        let authors = parse_byline_authors(byline);
        if authors.is_empty() {
            if let Some(name) = non_empty(byline.get("name").and_then(Value::as_str)) {
                self.push_text("byline", name.to_string());
            }
            return;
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
        let byline_style = self.sheet.style("byline");
        let author_style = self.sheet.style("byline_author");
        let mut runs = Vec::new();
        for (index, (author, author_marks)) in authors.iter().zip(marks.iter()).enumerate() {
            if index > 0 {
                runs.push(run_for(&byline_style, ", ", None, None));
            }
            if let Some(name) = &author.name {
                runs.push(run_for(&author_style, name, None, None));
            }
            if template.affiliations && !author_marks.is_empty() {
                let numbers: Vec<String> = author_marks
                    .iter()
                    .map(|index| (index + 1).to_string())
                    .collect();
                let mut sup_style = byline_style.clone();
                sup_style.font_size *= 0.7;
                runs.push(run_for(
                    &sup_style,
                    &numbers.join(","),
                    Some(BaselineShift::Sup),
                    None,
                ));
            }
        }
        if !runs.is_empty() {
            self.out
                .push(Flowable::Text(TextFlowable::new(runs, byline_style)));
        }
        if template.affiliations && !affiliation_ids.is_empty() {
            for (index, affiliation) in affiliation_ids.iter().enumerate() {
                self.push_text("affiliation", format!("{} {}", index + 1, affiliation));
            }
            for author in &authors {
                let mut identifiers = Vec::new();
                if let Some(orcid) = &author.orcid {
                    identifiers.push(format!("ORCID {orcid}"));
                }
                if let Some(ror) = &author.ror {
                    identifiers.push(format!("ROR {ror}"));
                }
                if identifiers.is_empty() {
                    continue;
                }
                let line = match &author.name {
                    Some(name) => format!("{name}: {}", identifiers.join(" · ")),
                    None => identifiers.join(" · "),
                };
                self.push_text("affiliation", line);
            }
        }
    }

    fn citation_line(&self, article: &Article) -> Option<String> {
        let mut pieces: Vec<String> = Vec::new();
        let authors = byline_author_names(article.byline.as_ref());
        if !authors.is_empty() {
            pieces.push(format!("{}.", authors.join(", ")));
        }
        if let Some(title) = non_empty(article.title.as_deref()) {
            pieces.push(format!("{title}."));
        }
        let mut source = self.publication.title.clone();
        if let Some(volume) = self.volume_number {
            source.push_str(&format!(" {volume}"));
        }
        if let Some(number) = non_empty(self.issue.number.as_deref()) {
            source.push_str(&format!("({number})"));
        }
        if let Some([start, end]) = article.page_range {
            source.push_str(&format!(", {start}-{end}"));
        }
        if let Some(date) = non_empty(self.issue.date.as_deref()) {
            source.push_str(&format!(", {date}"));
        }
        source.push('.');
        pieces.push(source);
        if let Some(doi) = non_empty(article.doi.as_deref()) {
            pieces.push(format!("DOI: {doi}."));
        }
        Some(pieces.join(" "))
    }

    fn build_references(&mut self, article: &Article) {
        let Some(references) = &article.references else {
            return;
        };
        let entries: Vec<(Option<String>, String)> = references
            .iter()
            .filter_map(|reference| {
                let text = ["text", "title", "citation"]
                    .iter()
                    .find_map(|key| reference.get(*key).and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|text| !text.is_empty())?
                    .to_string();
                let label = reference
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|label| !label.is_empty())
                    .map(str::to_string);
                Some((label, text))
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        self.push_text("references_title", "References");
        for (label, text) in entries {
            let line = match label {
                Some(label) => format!("{label} {text}"),
                None => text,
            };
            self.push_text("reference", line);
        }
    }

    // ---- body blocks ----

    fn emit_body_items(&mut self, items: Vec<BodyItem>, columns: u32) {
        if items.is_empty() {
            return;
        }
        if columns <= 1 {
            for item in items {
                match item {
                    BodyItem::Flow(flowable) => self.out.push(flowable),
                    BodyItem::ColumnBreak => self.out.push(Flowable::PageBreak(PageBreak::new())),
                }
            }
            return;
        }
        let style = self.sheet.style("body");
        let footnote_style = self.sheet.style("footnote");
        let column_width = self.body.width * 0.5;
        let blocks = pack_two_column(items, column_width, self.body.height, style, footnote_style);
        self.out.extend(blocks);
    }

    fn blocks_items(&mut self, blocks: &[Block]) -> Vec<BodyItem> {
        let mut items = Vec::new();
        for block in blocks {
            self.block_items(block, &mut items);
        }
        items
    }

    fn block_items(&mut self, block: &Block, items: &mut Vec<BodyItem>) {
        match block {
            Block::Section(section) => {
                let text = section_heading_text(section, self.publication.hierarchy.as_ref());
                let style_name = heading_style_name(section.level);
                let level = (section.level + 2).clamp(2, 6);
                let heading = self.make_heading(&style_name, text, level, Some(section.id.clone()));
                items.push(BodyItem::Flow(heading));
                for child in &section.blocks {
                    self.block_items(child, items);
                }
            }
            Block::Para(para) => {
                let (runs, footnotes) = self.inline_runs(&para.inlines);
                let style = self.sheet.style("body");
                let mut flowable = TextFlowable::new(runs, style);
                if !para.id.trim().is_empty() {
                    flowable = flowable.with_anchor_id(para.id.clone());
                }
                items.push(BodyItem::Flow(Flowable::Text(flowable)));
                self.push_footnote_markers(footnotes, items);
            }
            Block::List(list) => {
                let flowable = self.list_flowable(list);
                items.push(BodyItem::Flow(flowable));
            }
            Block::Table(table) => {
                let flowable = self.table_flowable(table);
                items.push(BodyItem::Flow(flowable));
            }
            Block::Note(note) => {
                let flowable = self.note_flowable(note, "Sidebar", "sidebar");
                items.push(BodyItem::Flow(flowable));
            }
            Block::Example(example) => {
                let body_items = self.blocks_items(&example.blocks);
                let body = flatten_items(body_items, false);
                let style = self.sheet.style("callout");
                let flowable = NoteFlowable::block("Example", body, style);
                items.push(BodyItem::Flow(Flowable::Note(flowable)));
            }
            Block::Figure(figure) => {
                items.push(BodyItem::Flow(self.figure_flowable(figure)));
            }
            Block::Formula(formula) => {
                let style = self.sheet.style("monospace");
                let mut flowable =
                    TextFlowable::new(vec![run_for(&style, &formula.mathml, None, None)], style);
                if !formula.id.trim().is_empty() {
                    flowable = flowable.with_anchor_id(formula.id.clone());
                }
                items.push(BodyItem::Flow(Flowable::Text(flowable)));
            }
            Block::Definition(definition) => {
                let term = inlines_plain_text(&definition.term);
                if !term.trim().is_empty() {
                    let style = self.sheet.style("strong");
                    items.push(BodyItem::Flow(Flowable::Text(TextFlowable::new(
                        vec![run_for(&style, &term, None, None)],
                        style,
                    ))));
                }
                for child in &definition.blocks {
                    self.block_items(child, items);
                }
            }
            Block::VerseLine(verse) => {
                let (runs, footnotes) = self.inline_runs(&verse.inlines);
                let style = self.sheet.style("body");
                let mut flowable = TextFlowable::new(runs, style);
                if !verse.id.trim().is_empty() {
                    flowable = flowable.with_anchor_id(verse.id.clone());
                }
                items.push(BodyItem::Flow(Flowable::Text(flowable)));
                self.push_footnote_markers(footnotes, items);
            }
            Block::Stanza(stanza) => {
                for child in &stanza.blocks {
                    self.block_items(child, items);
                }
            }
            Block::TextBlock(text_block) => {
                let (runs, footnotes) = self.inline_runs(&text_block.inlines);
                let style = self.sheet.style("body");
                let mut flowable = TextFlowable::new(runs, style);
                if !text_block.id.trim().is_empty() {
                    flowable = flowable.with_anchor_id(text_block.id.clone());
                }
                items.push(BodyItem::Flow(Flowable::Text(flowable)));
                self.push_footnote_markers(footnotes, items);
            }
            Block::Part(part) => {
                if let Some(title) = non_empty(part.title.as_deref()) {
                    let style = self.sheet.style("heading_1");
                    let mut heading = HeadingFlowable::new(title.to_string(), style).with_level(1);
                    if !part.id.trim().is_empty() {
                        self.heading_ids.push(part.id.clone());
                        heading = heading.with_id(part.id.clone());
                    }
                    items.push(BodyItem::Flow(Flowable::Heading(heading)));
                }
                if let Some(blocks) = &part.blocks {
                    for child in blocks {
                        self.block_items(child, items);
                    }
                }
            }
            Block::Construct(construct) => self.construct_items(construct, items),
        }
    }

    fn push_footnote_markers(&mut self, footnotes: Vec<Footnote>, items: &mut Vec<BodyItem>) {
        for footnote in footnotes {
            let marker =
                FootnoteMarkerFlowable::new(footnote).with_style(self.sheet.style("footnote"));
            items.push(BodyItem::Flow(Flowable::FootnoteMarker(marker)));
        }
    }

    fn inline_runs(&mut self, inlines: &[Inline]) -> (Vec<ParagraphRun>, Vec<Footnote>) {
        let mut runs = Vec::new();
        let mut footnotes = Vec::new();
        let base_style = self.sheet.style("body");
        self.push_inlines(inlines, &base_style, None, None, &mut runs, &mut footnotes);
        (runs, footnotes)
    }

    fn push_inlines(
        &mut self,
        inlines: &[Inline],
        style: &TextStyle,
        shift: Option<BaselineShift>,
        href: Option<&str>,
        runs: &mut Vec<ParagraphRun>,
        footnotes: &mut Vec<Footnote>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(text) => {
                    if !text.text.is_empty() {
                        runs.push(run_for(style, &text.text, shift, href));
                    }
                }
                Inline::Span(span) => {
                    let role = span.role.trim().to_ascii_lowercase();
                    let (span_style, span_shift) = match role.as_str() {
                        "em" | "italic" | "emphasis" => (self.sheet.style("em"), shift),
                        "strong" | "bold" => (self.sheet.style("strong"), shift),
                        "code" | "monospace" | "tt" => (self.sheet.style("monospace"), shift),
                        "sup" | "superscript" => (style.clone(), Some(BaselineShift::Sup)),
                        "sub" | "subscript" => (style.clone(), Some(BaselineShift::Sub)),
                        "small" | "small-print" => {
                            let mut small = style.clone();
                            small.font_size *= 0.85;
                            (small, shift)
                        }
                        _ => (style.clone(), shift),
                    };
                    self.push_inlines(
                        &span.inlines,
                        &span_style,
                        span_shift,
                        href,
                        runs,
                        footnotes,
                    );
                }
                Inline::Link(link) => {
                    let mut linked = style.clone();
                    linked.underline = true;
                    self.push_inlines(
                        &link.inlines,
                        &linked,
                        shift,
                        Some(&link.target),
                        runs,
                        footnotes,
                    );
                }
                Inline::Xref(xref) => {
                    let text = match &xref.text {
                        Some(text) => text.clone(),
                        None => match &xref.target {
                            XrefTarget::Text(target) => target.clone(),
                            XrefTarget::Structured(_) => String::new(),
                        },
                    };
                    if !text.is_empty() {
                        runs.push(run_for(style, &text, shift, href));
                    }
                }
                Inline::Ruby(ruby) => {
                    self.push_inlines(&ruby.base, style, shift, href, runs, footnotes);
                }
                Inline::NoteRef(note_ref) => {
                    let marker = self.article_ctx.marker_for(&note_ref.annotation_id);
                    let mut sup_style = style.clone();
                    sup_style.font_size *= 0.7;
                    runs.push(run_for(
                        &sup_style,
                        &marker.to_string(),
                        Some(BaselineShift::Sup),
                        href,
                    ));
                    if let Some(footnote) = self
                        .article_ctx
                        .footnote_for(&note_ref.annotation_id, marker)
                    {
                        footnotes.push(footnote);
                    }
                }
            }
        }
    }

    fn list_flowable(&mut self, list: &ContentList) -> Flowable {
        let mut items = Vec::new();
        for item in &list.items {
            let body: Vec<Flowable> = if let Some(blocks) = &item.blocks {
                let body_items = self.blocks_items(blocks);
                flatten_items(body_items, false)
            } else if let Some(inlines) = &item.inlines {
                let (runs, footnotes) = self.inline_runs(inlines);
                let style = self.sheet.style("list_item");
                let mut flowable = TextFlowable::new(runs, style);
                if !item.id.trim().is_empty() {
                    flowable = flowable.with_anchor_id(item.id.clone());
                }
                let mut flowables = vec![Flowable::Text(flowable)];
                for footnote in footnotes {
                    flowables.push(Flowable::FootnoteMarker(
                        FootnoteMarkerFlowable::new(footnote)
                            .with_style(self.sheet.style("footnote")),
                    ));
                }
                flowables
            } else {
                Vec::new()
            };
            items.push(ListItem::default_marker(body));
        }
        let kind = if list.ordered.unwrap_or(false) {
            ListKind::Ordered
        } else {
            ListKind::Bullet
        };
        let style = self.sheet.style("body");
        Flowable::List(ListFlowable::new(items).with_kind(kind).with_style(style))
    }

    fn table_flowable(&mut self, table: &ContentTable) -> Flowable {
        let header_count = table.header_rows.unwrap_or(0) as usize;
        let mut header = Vec::new();
        let mut body = Vec::new();
        for (index, row) in table.rows.iter().enumerate() {
            let cells: Vec<LayoutTableCell> = row
                .cells
                .iter()
                .map(|cell| {
                    let paragraphs = if let Some(blocks) = &cell.blocks {
                        blocks_text_lines(blocks)
                    } else if let Some(inlines) = &cell.inlines {
                        vec![inlines_plain_text(inlines)]
                    } else {
                        Vec::new()
                    };
                    let mut layout_cell = LayoutTableCell::new(paragraphs);
                    if let Some(colspan) = cell.colspan.filter(|span| *span > 1) {
                        layout_cell = layout_cell.with_colspan(colspan as usize);
                    }
                    if let Some(rowspan) = cell.rowspan.filter(|span| *span > 1) {
                        layout_cell = layout_cell.with_rowspan(rowspan as usize);
                    }
                    layout_cell
                })
                .collect();
            let layout_row = LayoutTableRow::new(cells);
            if index < header_count {
                header.push(layout_row);
            } else {
                body.push(layout_row);
            }
        }
        let mut layout_table = LayoutTable::new(header, body);
        if !table.id.trim().is_empty() {
            layout_table = layout_table.with_id(table.id.clone());
        }
        let style = self.sheet.style("table_cell");
        Flowable::Table(TableFlowable::new(layout_table).with_style(style))
    }

    fn note_flowable(&mut self, note: &ContentNote, label: &str, style_name: &str) -> Flowable {
        let body_items = self.blocks_items(&note.blocks);
        let body = flatten_items(body_items, false);
        let style = self.sheet.style(style_name);
        Flowable::Note(NoteFlowable::block(label.to_string(), body, style))
    }

    fn figure_flowable(&mut self, figure: &crate::content::Figure) -> Flowable {
        let figure_flowable = match &figure.content {
            FigureContent::Image(image) => {
                let width = image.width.filter(|width| *width > 0.0).unwrap_or(120.0);
                let height = image.height.filter(|height| *height > 0.0).unwrap_or(90.0);
                let mut image_flowable = ImageFlowable::new(image.resource.clone(), width, height);
                if let Some(alt) = &image.alt {
                    image_flowable = image_flowable.with_alt(alt.clone());
                }
                Flowable::Image(image_flowable)
            }
            FigureContent::Drawing { drawing } => {
                Flowable::Text(self.text_flowable("monospace", drawing.clone()))
            }
        };
        if let Some(caption) = &figure.caption {
            let caption_text = inlines_plain_text(caption);
            if !caption_text.trim().is_empty() {
                let caption_flowable = Flowable::Text(self.text_flowable("caption", caption_text));
                return Flowable::Figure(FigureFlowable::new(figure_flowable, caption_flowable));
            }
        }
        figure_flowable
    }

    fn construct_items(&mut self, construct: &Construct, items: &mut Vec<BodyItem>) {
        let role = construct.role.trim().to_ascii_lowercase();
        match role.as_str() {
            "pull-quote" | "pullquote" => {
                if let Some(text) = construct_data_str(construct, &["text", "quote"]) {
                    let style = self.sheet.style("pull_quote");
                    let mut flowable =
                        TextFlowable::new(vec![run_for(&style, &text, None, None)], style);
                    if !construct.id.trim().is_empty() {
                        flowable = flowable.with_anchor_id(construct.id.clone());
                    }
                    items.push(BodyItem::Flow(Flowable::Text(flowable)));
                }
                if let Some(attribution) = construct_data_str(construct, &["attribution", "source"])
                {
                    let flowable = self.text_flowable("pull_quote_attribution", attribution);
                    items.push(BodyItem::Flow(Flowable::Text(flowable)));
                }
            }
            "sidebar" | "callout" => {
                if let Some(title) = construct_data_str(construct, &["title"]) {
                    let mut flowable = self.text_flowable("sidebar_title", title);
                    if !construct.id.trim().is_empty() {
                        flowable = flowable.with_anchor_id(construct.id.clone());
                    }
                    items.push(BodyItem::Flow(Flowable::Text(flowable)));
                }
                if let Some(text) = construct_data_str(construct, &["text", "body"]) {
                    let style_name = if role == "callout" {
                        "callout"
                    } else {
                        "sidebar"
                    };
                    let flowable = self.text_flowable(style_name, text);
                    items.push(BodyItem::Flow(Flowable::Text(flowable)));
                }
                if let Some(blocks_value) =
                    construct.data.as_ref().and_then(|data| data.get("blocks"))
                {
                    if let Ok(blocks) = serde_json::from_value::<Vec<Block>>(blocks_value.clone()) {
                        for child in &blocks {
                            self.block_items(child, items);
                        }
                    }
                }
            }
            "column-break" => items.push(BodyItem::ColumnBreak),
            _ => {
                if let Some(text) = construct_data_str(construct, &["text", "body"]) {
                    items.push(BodyItem::Flow(Flowable::Text(
                        self.text_flowable("body", text),
                    )));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Two-column packing
// ---------------------------------------------------------------------------

fn flatten_items(items: Vec<BodyItem>, column_break_as_page: bool) -> Vec<Flowable> {
    items
        .into_iter()
        .filter_map(|item| match item {
            BodyItem::Flow(flowable) => Some(flowable),
            BodyItem::ColumnBreak => {
                column_break_as_page.then(|| Flowable::PageBreak(PageBreak::new()))
            }
        })
        .collect()
}

/// Packs body items into balanced two-column blocks. Column breaks split the
/// body into explicit column segments; unbroken bodies are balanced near half
/// the total measured height. Columns taller than a page are split into
/// further column pairs.
///
/// Footnote markers are hoisted out of the columns and re-emitted as
/// top-level flowables right after the block they belong to: the engine only
/// registers page footnotes for top-level [`Flowable::FootnoteMarker`]
/// entries.
fn pack_two_column(
    items: Vec<BodyItem>,
    column_width: f64,
    max_height: f64,
    style: TextStyle,
    footnote_style: TextStyle,
) -> Vec<Flowable> {
    let mut segments: Vec<Vec<Flowable>> = vec![Vec::new()];
    for item in items {
        match item {
            BodyItem::Flow(flowable) => {
                if let Some(segment) = segments.last_mut() {
                    segment.push(flowable);
                }
            }
            BodyItem::ColumnBreak => segments.push(Vec::new()),
        }
    }
    segments.retain(|segment| !segment.is_empty());
    if segments.is_empty() {
        return Vec::new();
    }
    let columns: Vec<ColumnContent> = if segments.len() == 1 {
        let flows = segments.into_iter().next().unwrap_or_default();
        match balance_two_columns(&flows, column_width, max_height) {
            Some(balanced) => balanced,
            None => pack_segment(flows, column_width, max_height),
        }
    } else {
        let mut columns = Vec::new();
        for segment in segments {
            columns.extend(pack_segment(segment, column_width, max_height));
        }
        columns
    };
    let mut blocks = Vec::new();
    let mut columns = columns.into_iter();
    while let Some(left) = columns.next() {
        let right = columns.next().unwrap_or_default();
        let block = TwoColumnBlock::new(left.flows, right.flows)
            .with_left_ratio(0.5)
            .with_style(style.clone());
        blocks.push(Flowable::TwoColumnBlock(block));
        for footnote in left.markers.into_iter().chain(right.markers) {
            blocks.push(Flowable::FootnoteMarker(
                FootnoteMarkerFlowable::new(footnote).with_style(footnote_style.clone()),
            ));
        }
    }
    blocks
}

#[derive(Default)]
struct ColumnContent {
    flows: Vec<Flowable>,
    markers: Vec<Footnote>,
}

fn split_marker(flowable: Flowable) -> std::result::Result<Flowable, Footnote> {
    match flowable {
        Flowable::FootnoteMarker(marker) => Err(marker.footnote),
        other => Ok(other),
    }
}

fn balance_two_columns(
    flows: &[Flowable],
    column_width: f64,
    max_height: f64,
) -> Option<Vec<ColumnContent>> {
    let mut content_heights = Vec::new();
    let mut content_count = 0usize;
    for flowable in flows {
        if matches!(flowable, Flowable::FootnoteMarker(_)) {
            continue;
        }
        content_heights.push(flowable.height(column_width));
        content_count += 1;
    }
    if content_count == 0 {
        let mut column = ColumnContent::default();
        for flowable in flows {
            match split_marker(flowable.clone()) {
                Ok(flowable) => column.flows.push(flowable),
                Err(footnote) => column.markers.push(footnote),
            }
        }
        return Some(vec![column]);
    }
    let total: f64 = content_heights.iter().sum();
    let target = total / 2.0;
    let mut left_count = 0usize;
    let mut left_height = 0.0;
    for (index, height) in content_heights.iter().enumerate() {
        if index + 1 < content_count && left_height < target {
            left_count += 1;
            left_height += height;
        } else {
            break;
        }
    }
    if left_count == 0 {
        left_count = 1;
        left_height = content_heights[0];
    }
    let right_height: f64 = content_heights.iter().skip(left_count).sum();
    if left_height > max_height + 1e-6 || right_height > max_height + 1e-6 {
        return None;
    }
    let mut left = ColumnContent::default();
    let mut right = ColumnContent::default();
    let mut content_index = 0usize;
    for flowable in flows {
        match split_marker(flowable.clone()) {
            Err(footnote) => {
                if content_index <= left_count && content_index < content_count {
                    left.markers.push(footnote);
                } else {
                    right.markers.push(footnote);
                }
            }
            Ok(flowable) => {
                if content_index < left_count {
                    left.flows.push(flowable);
                } else {
                    right.flows.push(flowable);
                }
                content_index += 1;
            }
        }
    }
    Some(vec![left, right])
}

fn pack_segment(flows: Vec<Flowable>, column_width: f64, max_height: f64) -> Vec<ColumnContent> {
    let mut columns: Vec<ColumnContent> = Vec::new();
    let mut current = ColumnContent::default();
    let mut current_height = 0.0;
    for flowable in flows {
        match split_marker(flowable) {
            Err(footnote) => current.markers.push(footnote),
            Ok(flowable) => {
                let height = flowable.height(column_width);
                if !current.flows.is_empty() && current_height + height > max_height + 1e-6 {
                    columns.push(std::mem::take(&mut current));
                    current_height = 0.0;
                }
                current_height += height;
                current.flows.push(flowable);
            }
        }
    }
    if !current.flows.is_empty() || !current.markers.is_empty() {
        columns.push(current);
    }
    columns
}

// ---------------------------------------------------------------------------
// Article metadata helpers
// ---------------------------------------------------------------------------

fn article_kind(article: &Article) -> &str {
    article
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .unwrap_or(DEFAULT_CONTENT_TYPE)
}

fn article_title(article: &Article) -> String {
    non_empty(article.title.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| article.id.clone())
}

fn article_anchor(article: &Article) -> String {
    match non_empty(article.lang.as_deref()) {
        Some(lang) => format!("{}-{}", article.id, lang.to_ascii_lowercase()),
        None => article.id.clone(),
    }
}

fn heading_style_name(level: u32) -> String {
    match level.clamp(1, 3) {
        1 => "heading_1".to_string(),
        2 => "heading_2".to_string(),
        _ => "heading_3".to_string(),
    }
}

fn section_heading_text(section: &Section, hierarchy: Option<&HierarchySchema>) -> String {
    let title = inlines_plain_text(&section.title);
    if hierarchy.is_none() {
        return title;
    }
    let Some(label) = section
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
    else {
        return title;
    };
    let trimmed = title.trim();
    if trimmed == label {
        return title;
    }
    if let Some(rest) = trimmed.strip_prefix(label) {
        if rest.chars().next().is_some_and(char::is_whitespace) {
            return title;
        }
    }
    if trimmed.is_empty() {
        label.to_string()
    } else {
        format!("{label} {title}")
    }
}

fn ordered_toc_sections<'a>(issue: &'a Issue, toc: &TocOptions) -> Vec<&'a PublicationSection> {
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
            if section.kind.eq_ignore_ascii_case(group) || section.title.eq_ignore_ascii_case(group)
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

struct BylineAuthor {
    name: Option<String>,
    affiliations: Vec<String>,
    orcid: Option<String>,
    ror: Option<String>,
}

fn parse_byline_authors(byline: &serde_json::Map<String, Value>) -> Vec<BylineAuthor> {
    let author_values: &[Value] = byline
        .get("authors")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut authors = Vec::new();
    for author in author_values {
        let Some(map) = author.as_object() else {
            continue;
        };
        let name = map
            .get("name")
            .and_then(Value::as_str)
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string);
        let affiliations = map
            .get("affiliation")
            .or_else(|| map.get("affiliations"))
            .map(value_affiliations)
            .unwrap_or_default();
        let orcid = map
            .get("orcid")
            .and_then(Value::as_str)
            .and_then(|text| non_empty(Some(text)))
            .map(str::to_string);
        let ror = map
            .get("ror")
            .and_then(Value::as_str)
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

fn value_affiliations(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => non_empty(Some(text))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        Value::Array(items) => items.iter().flat_map(value_affiliations).collect(),
        Value::Object(map) => map
            .get("name")
            .and_then(Value::as_str)
            .and_then(|text| non_empty(Some(text)))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn byline_author_names(byline: Option<&serde_json::Map<String, Value>>) -> Vec<String> {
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
            .and_then(Value::as_str)
            .and_then(|text| non_empty(Some(text)))
        {
            names.push(name.to_string());
        }
    }
    names
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn value_text_list(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => non_empty(Some(text))
            .map(|text| vec![text.to_string()])
            .unwrap_or_default(),
        Value::Array(items) => items.iter().flat_map(value_text_list).collect(),
        Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("title"))
            .or_else(|| map.get("name"))
            .map(value_text_list)
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn construct_data_str(construct: &Construct, keys: &[&str]) -> Option<String> {
    let data = construct.data.as_ref()?;
    keys.iter()
        .find_map(|key| data.get(*key))
        .and_then(Value::as_str)
        .and_then(|text| non_empty(Some(text)))
        .map(str::to_string)
}

fn blocks_text_lines(blocks: &[Block]) -> Vec<String> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            Block::Para(para) => lines.push(inlines_plain_text(&para.inlines)),
            Block::Section(section) => lines.extend(blocks_text_lines(&section.blocks)),
            Block::Note(note) => lines.extend(blocks_text_lines(&note.blocks)),
            Block::Example(example) => lines.extend(blocks_text_lines(&example.blocks)),
            Block::Stanza(stanza) => lines.extend(blocks_text_lines(&stanza.blocks)),
            Block::TextBlock(text_block) => lines.push(inlines_plain_text(&text_block.inlines)),
            _ => {}
        }
    }
    lines
}

fn run_for(
    style: &TextStyle,
    text: &str,
    shift: Option<BaselineShift>,
    href: Option<&str>,
) -> ParagraphRun {
    let mut run = style.run(text.to_string());
    run.font = Some(style.font_name.clone());
    run.font_fallbacks = style.font_fallbacks.clone();
    run.font_size = style.font_size;
    run.fill_color = style.fill_color.clone();
    run.underline = style.underline;
    run.overline = style.overline;
    run.emphasis_dot = style.emphasis_dot;
    run.wavy = style.wavy;
    run.side_line = style.side_line.clone();
    run.baseline_shift = shift;
    run.href = href.map(str::to_string);
    run.font_kerning = style.font_kerning;
    run.hyphenate = style.hyphenate;
    run.hyphenation_lang = style.hyphenation_lang.clone();
    run
}

// ---------------------------------------------------------------------------
// Per-article footnote state
// ---------------------------------------------------------------------------

struct ArticleContext {
    annotations: BTreeMap<String, Annotation>,
    marks: BTreeMap<String, u32>,
    next_mark: u32,
}

impl Default for ArticleContext {
    fn default() -> Self {
        Self {
            annotations: BTreeMap::new(),
            marks: BTreeMap::new(),
            next_mark: 1,
        }
    }
}

impl ArticleContext {
    fn new(article: &Article) -> Self {
        let mut annotations = BTreeMap::new();
        if let Some(Value::Array(items)) = article.extra.get("annotations") {
            for item in items {
                if let Ok(annotation) = serde_json::from_value::<Annotation>(item.clone()) {
                    annotations.insert(annotation.id.clone(), annotation);
                }
            }
        }
        Self {
            annotations,
            marks: BTreeMap::new(),
            next_mark: 1,
        }
    }

    fn marker_for(&mut self, annotation_id: &str) -> u32 {
        if let Some(mark) = self.marks.get(annotation_id) {
            return *mark;
        }
        let mark = self.next_mark;
        self.next_mark = mark + 1;
        self.marks.insert(annotation_id.to_string(), mark);
        mark
    }

    fn footnote_for(&self, annotation_id: &str, marker: u32) -> Option<Footnote> {
        let annotation = self.annotations.get(annotation_id)?;
        let text = annotation_plain_text(annotation)?;
        Some(Footnote::new(marker.to_string(), vec![text]).with_id(annotation.id.clone()))
    }
}

// ---------------------------------------------------------------------------
// Style sheet: built-in publication styles overlaid by LayoutSpec.styles
// ---------------------------------------------------------------------------

struct StyleSheet<'a> {
    styles: Option<&'a BTreeMap<String, CommonStyle>>,
}

impl<'a> StyleSheet<'a> {
    fn new(styles: Option<&'a BTreeMap<String, CommonStyle>>) -> Self {
        Self { styles }
    }

    fn style(&self, name: &str) -> TextStyle {
        let mut style = self.base_style(name);
        if let Some(common) = self.lookup(name) {
            apply_common_style(&mut style, common);
        }
        style
    }

    fn lookup(&self, name: &str) -> Option<&'a CommonStyle> {
        let styles = self.styles?;
        if let Some(style) = styles.get(name) {
            return Some(style);
        }
        let alternate = if name.contains('_') {
            name.replace('_', "-")
        } else {
            name.replace('-', "_")
        };
        styles.get(&alternate)
    }

    fn base_style(&self, name: &str) -> TextStyle {
        if let Some(style) = builtin_style(name) {
            return style;
        }
        if name.starts_with("heading_") {
            return builtin_style("heading_2").unwrap_or_default();
        }
        let mut body = builtin_style("body").unwrap_or_default();
        if let Some(common) = self.lookup("body") {
            apply_common_style(&mut body, common);
        }
        body
    }
}

fn base_text_style(font: &str, size: f64, align: Alignment) -> TextStyle {
    TextStyle {
        font_name: font.to_string(),
        font_size: size,
        align,
        ..TextStyle::default()
    }
}

fn builtin_style(name: &str) -> Option<TextStyle> {
    let style = match name {
        "publication_title" => {
            let mut style = base_text_style("Times-Bold", 28.0, Alignment::Center);
            style.margin_bottom = 12.0;
            style
        }
        "cover_title" => {
            let mut style = base_text_style("Times-Bold", 36.0, Alignment::Center);
            style.margin_top = 48.0;
            style.margin_bottom = 10.0;
            style
        }
        "cover_subtitle" => {
            let mut style = base_text_style("Times-Italic", 18.0, Alignment::Center);
            style.margin_bottom = 10.0;
            style
        }
        "cover_issue_line" => {
            let mut style = base_text_style("Times-Roman", 14.0, Alignment::Center);
            style.margin_bottom = 18.0;
            style
        }
        "cover_line" => {
            let mut style = base_text_style("Times-Roman", 13.0, Alignment::Center);
            style.margin_bottom = 6.0;
            style
        }
        "cover_issuer" => {
            let mut style = base_text_style("Times-Roman", 11.0, Alignment::Center);
            style.margin_top = 24.0;
            style
        }
        "masthead_title" => {
            let mut style = base_text_style("Times-Bold", 26.0, Alignment::Center);
            style.margin_bottom = 8.0;
            style
        }
        "masthead_publication_title" => {
            let mut style = base_text_style("Times-Bold", 18.0, Alignment::Center);
            style.margin_bottom = 6.0;
            style
        }
        "masthead_issue_line" => {
            let mut style = base_text_style("Times-Roman", 13.0, Alignment::Center);
            style.margin_bottom = 3.0;
            style
        }
        "masthead_meta" => {
            let mut style = base_text_style("Times-Roman", 10.5, Alignment::Center);
            style.margin_bottom = 2.0;
            style
        }
        "toc_title" => {
            let mut style = base_text_style("Times-Bold", 20.0, Alignment::Left);
            style.margin_bottom = 10.0;
            style
        }
        "toc_group" => {
            let mut style = base_text_style("Times-Bold", 11.0, Alignment::Left);
            style.margin_top = 10.0;
            style.margin_bottom = 4.0;
            style
        }
        "toc_entry" => {
            let mut style = base_text_style("Times-Roman", 10.5, Alignment::Left);
            style.margin_bottom = 2.0;
            style
        }
        "toc_entry_sub" => {
            let mut style = base_text_style("Times-Roman", 9.5, Alignment::Left);
            style.margin_left = 14.0;
            style.margin_bottom = 1.0;
            style
        }
        "section_title" => {
            let mut style = base_text_style("Times-Bold", 24.0, Alignment::Left);
            style.margin_top = 48.0;
            style.margin_bottom = 8.0;
            style
        }
        "article_kicker" => {
            let mut style = base_text_style("Times-Bold", 9.0, Alignment::Left);
            style.margin_bottom = 2.0;
            style.keep_with_next = true;
            style
        }
        "article_title" => {
            let mut style = base_text_style("Times-Bold", 22.0, Alignment::Left);
            style.margin_bottom = 4.0;
            style.keep_with_next = true;
            style
        }
        "article_subtitle" => {
            let mut style = base_text_style("Times-Italic", 13.0, Alignment::Left);
            style.margin_bottom = 6.0;
            style.keep_with_next = true;
            style
        }
        "byline" => {
            let mut style = base_text_style("Times-Roman", 11.0, Alignment::Left);
            style.margin_bottom = 2.0;
            style
        }
        "byline_author" => base_text_style("Times-Bold", 11.0, Alignment::Left),
        "affiliation" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Left);
            style.margin_bottom = 1.0;
            style
        }
        "article_abstract" => {
            let mut style = base_text_style("Times-Italic", 10.5, Alignment::Left);
            style.margin_top = 4.0;
            style.margin_bottom = 4.0;
            style
        }
        "article_keywords" => {
            let mut style = base_text_style("Times-Roman", 9.5, Alignment::Left);
            style.margin_bottom = 2.0;
            style
        }
        "article_doi" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Left);
            style.margin_bottom = 1.0;
            style
        }
        "article_citation" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Left);
            style.margin_bottom = 1.0;
            style
        }
        "article_license" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Left);
            style.margin_bottom = 6.0;
            style
        }
        "body" => {
            let mut style = base_text_style("Times-Roman", 10.5, Alignment::Justify);
            style.margin_bottom = 6.0;
            style
        }
        "list_item" => {
            let mut style = base_text_style("Times-Roman", 10.5, Alignment::Left);
            style.margin_bottom = 3.0;
            style
        }
        "em" => base_text_style("Times-Italic", 10.5, Alignment::Left),
        "strong" => base_text_style("Times-Bold", 10.5, Alignment::Left),
        "monospace" => base_text_style("Courier", 10.0, Alignment::Left),
        "heading_1" => {
            let mut style = base_text_style("Times-Bold", 14.0, Alignment::Left);
            style.margin_top = 8.0;
            style.margin_bottom = 4.0;
            style.keep_with_next = true;
            style
        }
        "heading_2" => {
            let mut style = base_text_style("Times-Bold", 12.0, Alignment::Left);
            style.margin_top = 6.0;
            style.margin_bottom = 3.0;
            style.keep_with_next = true;
            style
        }
        "heading_3" => {
            let mut style = base_text_style("Times-Bold", 11.0, Alignment::Left);
            style.margin_top = 5.0;
            style.margin_bottom = 2.0;
            style.keep_with_next = true;
            style
        }
        "pull_quote" => {
            let mut style = base_text_style("Times-Italic", 14.0, Alignment::Center);
            style.margin_top = 10.0;
            style.margin_bottom = 2.0;
            style
        }
        "pull_quote_attribution" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Center);
            style.margin_bottom = 8.0;
            style
        }
        "sidebar" => {
            let mut style = base_text_style("Times-Roman", 9.5, Alignment::Left);
            style.margin_left = 8.0;
            style.margin_bottom = 4.0;
            style
        }
        "sidebar_title" => {
            let mut style = base_text_style("Times-Bold", 10.0, Alignment::Left);
            style.margin_top = 6.0;
            style.margin_left = 8.0;
            style.margin_bottom = 2.0;
            style
        }
        "callout" => {
            let mut style = base_text_style("Times-Roman", 9.5, Alignment::Left);
            style.margin_left = 8.0;
            style.margin_bottom = 4.0;
            style
        }
        "caption" => {
            let mut style = base_text_style("Times-Italic", 9.0, Alignment::Left);
            style.margin_bottom = 6.0;
            style
        }
        "references_title" => {
            let mut style = base_text_style("Times-Bold", 11.0, Alignment::Left);
            style.margin_top = 8.0;
            style.margin_bottom = 2.0;
            style
        }
        "reference" => {
            let mut style = base_text_style("Times-Roman", 9.0, Alignment::Left);
            style.margin_left = 10.0;
            style.margin_bottom = 1.0;
            style
        }
        "footnote" => base_text_style("Times-Roman", 9.0, Alignment::Left),
        "table_cell" => base_text_style("Times-Roman", 9.5, Alignment::Left),
        _ => return None,
    };
    Some(style)
}

fn apply_common_style(target: &mut TextStyle, style: &CommonStyle) {
    if let Some(font) = &style.font {
        target.font_name = font.clone();
    }
    if let Some(fallbacks) = &style.font_fallbacks {
        target.font_fallbacks = fallbacks.clone();
    }
    if let Some(size) = style.size.as_ref().and_then(length_to_pt) {
        if size > 0.0 {
            target.font_size = size;
        }
    }
    if let Some(leading) = style.leading.as_ref().and_then(length_to_pt) {
        if target.font_size > 0.0 && leading > 0.0 {
            target.line_spacing = leading / target.font_size;
        }
    }
    if let Some(color) = &style.color {
        target.fill_color = Some(color.clone());
    }
    if let Some(align) = style.align {
        target.align = match align {
            Alignment::Left | Alignment::Start => Alignment::Left,
            Alignment::Right | Alignment::End => Alignment::Right,
            Alignment::Center => Alignment::Center,
            Alignment::Justify => Alignment::Justify,
            Alignment::Top | Alignment::Bottom => target.align,
        };
    }
    if let Some(decoration) = style.decoration {
        match decoration {
            DecorationKind::Underline => target.underline = true,
            DecorationKind::Overline => target.overline = true,
            DecorationKind::EmphasisDot => target.emphasis_dot = true,
            DecorationKind::Wavy => target.wavy = true,
            DecorationKind::SideLine => {
                target.side_line = Some("under".to_string());
            }
        }
    }
    if let Some(mode) = style.writing_mode {
        target.writing_mode = mode;
    }
    if let Some(orientation) = style.text_orientation {
        target.text_orientation = orientation;
    }
    if let Some(combine) = style.text_combine_upright {
        target.combine_upright = Some(combine);
    }
    if let Some(autospace) = style.text_autospace {
        target.text_autospace = autospace;
    }
    if let Some(kerning) = style.font_kerning {
        target.font_kerning = kerning;
    }
    if let Some(hyphenate) = style.hyphenate {
        target.hyphenate = hyphenate;
    }
    if let Some(lang) = &style.hyphenation_lang {
        target.hyphenation_lang = Some(lang.clone());
    }
    if let Some(page) = style.extra.get("page").and_then(|value| value.as_str()) {
        if !page.trim().is_empty() && !page.eq_ignore_ascii_case("auto") {
            target.page = Some(page.to_string());
        }
    }
    if let Some(running) = style.extra.get("running").and_then(|value| value.as_str()) {
        if !running.trim().is_empty() {
            target.running = Some(running.trim().to_string());
        }
    }
    if let Some(space) = &style.space {
        if let Some(before) = space.before.as_ref().and_then(length_to_pt) {
            target.margin_top = before;
        }
        if let Some(after) = space.after.as_ref().and_then(length_to_pt) {
            target.margin_bottom = after;
        }
    }
    if let Some(Indent::Length(indent)) = &style.indent {
        if let Some(left) = length_to_pt(indent) {
            target.margin_left = left;
        }
    }
    if let Some(breaks) = &style.breaks {
        if breaks.before == Some(BreakValue::Page) {
            target.page_break_before = true;
        }
        if breaks.after == Some(BreakValue::Page) {
            target.page_break_after = true;
        }
    }
    if let Some(keep) = &style.keep {
        if let Some(with_next) = keep.with_next {
            target.keep_with_next = with_next;
        }
        if let Some(together) = keep.together {
            target.keep_together = together;
        }
        if let Some(widows) = keep.widows {
            target.widows = widows;
        }
    }
}
