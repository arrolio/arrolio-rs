//! Publication page templates and magazine/academic layout configuration
//! (design 14 §Magazine/academic page constructs, design issue #31).
//!
//! Templates are **data**: `LayoutSpec.publication.templates` maps a
//! template name to a [`PageTemplate`] definition. A content type selects a
//! template through its `page_template` (`template`) field (or a template
//! keyed by the canonical content-type kind), and the built-in `default`
//! template is the fallback. Issue furniture templates live under the
//! reserved template names `cover`, `masthead`, `toc` and `section-divider`
//! (their [`PageLayout`] is inferred from the name when `layout` is omitted).
//!
//! [`PublicationLayout::css`] emits the deterministic stylesheet for an
//! issue: paged-media rules (`@page`, verso/recto running heads and folios),
//! per-template multi-column rules (`column-count`, `column-rule`,
//! `column-fill`, `column-span`), article-open constructs (kicker, byline,
//! drop cap), pull quotes, sidebars and TOC dot leaders.
//!
//! No content-type kind list is hard-coded here: the taxonomy comes from
//! [`ContentTypeRegistry`] and the templates come from the specification.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::content::Issue;
use crate::layoutspec::{LayoutSpec, PublicationSpec};
use crate::publication::{ContentTypeRegistry, DEFAULT_CONTENT_TYPE};

/// Page layout kind of a [`PageTemplate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageLayout {
    /// Article page (multi-column body with the article-open construct).
    #[default]
    Article,
    /// Issue cover page (full-bleed title, cover lines, issuers).
    Cover,
    /// Issue masthead page (publication title, ISSN, languages, issue line).
    Masthead,
    /// Table-of-contents page (section groups, article titles, page numbers).
    Toc,
    /// Section divider page.
    SectionDivider,
}

/// One page-template definition in `LayoutSpec.publication.templates`.
///
/// Missing fields take the defaults documented on each field; when a
/// template is declared in configuration, unspecified fields inherit from
/// the built-in template for its layout (see
/// [`PublicationLayout::from_publication_spec`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageTemplate {
    /// What kind of page this template lays out.
    #[serde(default)]
    pub layout: PageLayout,
    /// Number of body columns for article pages (`column-count`).
    #[serde(default = "default_columns")]
    pub columns: u32,
    /// Draw a rule between body columns (`column-rule`).
    #[serde(default)]
    pub column_rule: bool,
    /// CSS column gap length (defaults to `1.5em` when columns > 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_gap: Option<String>,
    /// Apply the `drop-cap` class to the first article body paragraph.
    #[serde(default)]
    pub drop_cap: bool,
    /// Render byline affiliation superscripts and the affiliation list.
    #[serde(default = "default_true")]
    pub affiliations: bool,
    /// Emit verso/recto running-head rules for this template.
    #[serde(default = "default_true")]
    pub running_head: bool,
    /// Emit folio (`counter(page)`) rules for this template.
    #[serde(default = "default_true")]
    pub folios: bool,
    /// Emit TOC dot leaders for this template.
    #[serde(default = "default_true")]
    pub leaders: bool,
    /// Article elements that span all columns (`title`, `abstract`,
    /// `figure`, `table`, `pull-quote`, …).
    #[serde(default = "default_spans")]
    pub spans: Vec<String>,
    /// Open-shape extra template fields (round-tripped unchanged).
    #[serde(flatten, default)]
    pub extra: Map<String, Value>,
}

fn default_columns() -> u32 {
    2
}

fn default_true() -> bool {
    true
}

fn default_spans() -> Vec<String> {
    [
        "title", "subtitle", "byline", "abstract", "keywords", "figure", "table",
    ]
    .iter()
    .map(|span| (*span).to_string())
    .collect()
}

impl Default for PageTemplate {
    fn default() -> Self {
        Self::article()
    }
}

impl PageTemplate {
    /// The built-in article template: two columns with a rule, balanced
    /// columns, drop cap, affiliation list, running heads, folios, and the
    /// standard column-span elements.
    pub fn article() -> Self {
        Self {
            layout: PageLayout::Article,
            columns: default_columns(),
            column_rule: true,
            column_gap: Some("1.5em".to_string()),
            drop_cap: true,
            affiliations: true,
            running_head: true,
            folios: true,
            leaders: true,
            spans: default_spans(),
            extra: Map::new(),
        }
    }

    fn for_layout(layout: PageLayout) -> Self {
        match layout {
            PageLayout::Article => Self::article(),
            other => Self {
                layout: other,
                columns: 1,
                column_rule: false,
                column_gap: None,
                drop_cap: false,
                affiliations: false,
                running_head: false,
                folios: false,
                leaders: other == PageLayout::Toc,
                spans: Vec::new(),
                extra: Map::new(),
            },
        }
    }
}

/// TOC options merged from `PublicationSpec.toc` and `Issue.toc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocOptions {
    /// TOC depth: `2` lists section groups and article titles; `3` also
    /// lists top-level article sections.
    pub depth: u32,
    /// Use dot leaders between entry titles and page numbers.
    pub leaders: bool,
    /// TOC heading text.
    pub title: String,
    /// Optional section ordering hints (matched against section kind or
    /// title, case-insensitively); unmatched sections follow in document
    /// order.
    pub groups: Vec<String>,
}

impl Default for TocOptions {
    fn default() -> Self {
        Self {
            depth: 2,
            leaders: true,
            title: "Contents".to_string(),
            groups: Vec::new(),
        }
    }
}

impl TocOptions {
    fn apply(&mut self, map: &Map<String, Value>) {
        if let Some(depth) = map.get("depth").and_then(Value::as_u64) {
            self.depth = depth as u32;
        }
        if let Some(leaders) = map.get("leaders").and_then(Value::as_bool) {
            self.leaders = leaders;
        }
        if let Some(title) = map
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
        {
            self.title = title.to_string();
        }
        if let Some(groups) = map.get("groups") {
            self.groups = value_strings(groups);
        }
    }
}

fn value_strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Object(map) => map
                    .get("kind")
                    .or_else(|| map.get("title"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                _ => None,
            })
            .filter(|text| !text.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// A template patch parsed from configuration; unspecified fields inherit
/// the base template for the template's layout.
#[derive(Debug, Deserialize)]
struct TemplatePatch {
    #[serde(default)]
    layout: Option<PageLayout>,
    #[serde(default)]
    columns: Option<u32>,
    #[serde(default)]
    column_rule: Option<bool>,
    #[serde(default)]
    column_gap: Option<String>,
    #[serde(default)]
    drop_cap: Option<bool>,
    #[serde(default)]
    affiliations: Option<bool>,
    #[serde(default)]
    running_head: Option<bool>,
    #[serde(default)]
    folios: Option<bool>,
    #[serde(default)]
    leaders: Option<bool>,
    #[serde(default)]
    spans: Option<Vec<String>>,
    #[serde(flatten, default)]
    extra: Map<String, Value>,
}

/// The template selected for an article content type.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTemplate {
    /// Template name emitted as `data-template` and used in CSS selectors.
    pub name: String,
    /// Fully merged template definition (base + content-type overrides).
    pub template: PageTemplate,
    /// Canonical content-type kind (the input kind when unknown).
    pub content_type: String,
}

/// Resolved publication layout: templates, TOC options and the effective
/// content-type taxonomy.
///
/// Build it from `LayoutSpec.publication` with
/// [`PublicationLayout::from_publication_spec`] (or
/// [`PublicationLayout::from_layoutspec`]), or use the built-in defaults
/// with [`PublicationLayout::default`].
#[derive(Debug, Clone, PartialEq)]
pub struct PublicationLayout {
    templates: BTreeMap<String, PageTemplate>,
    toc: TocOptions,
    registry: ContentTypeRegistry,
}

impl Default for PublicationLayout {
    fn default() -> Self {
        let mut templates = BTreeMap::new();
        templates.insert("default".to_string(), PageTemplate::article());
        templates.insert(
            "cover".to_string(),
            PageTemplate::for_layout(PageLayout::Cover),
        );
        templates.insert(
            "masthead".to_string(),
            PageTemplate::for_layout(PageLayout::Masthead),
        );
        templates.insert("toc".to_string(), PageTemplate::for_layout(PageLayout::Toc));
        templates.insert(
            "section-divider".to_string(),
            PageTemplate::for_layout(PageLayout::SectionDivider),
        );
        Self {
            templates,
            toc: TocOptions::default(),
            registry: ContentTypeRegistry::builtin().clone(),
        }
    }
}

impl PublicationLayout {
    /// Builds the layout from a [`PublicationSpec`] (the `publication`
    /// section of a [`LayoutSpec`]): the content-type taxonomy, template
    /// definitions and TOC options are all read from data. `None` yields
    /// the built-in defaults.
    pub fn from_publication_spec(spec: Option<&PublicationSpec>) -> Self {
        let mut layout = Self {
            registry: ContentTypeRegistry::from_publication_spec(spec),
            ..Self::default()
        };
        let Some(spec) = spec else {
            return layout;
        };
        if let Some(toc) = &spec.toc {
            layout.toc.apply(toc);
        }
        if let Some(templates) = &spec.templates {
            for (name, value) in templates {
                if !value.is_object() {
                    continue;
                }
                let Ok(patch) = serde_json::from_value::<TemplatePatch>(value.clone()) else {
                    continue;
                };
                let inferred = furniture_layout_for_key(name);
                let base_layout = match (patch.layout, inferred) {
                    (Some(layout), _) => layout,
                    (None, Some(layout)) => layout,
                    (None, None) => PageLayout::Article,
                };
                let mut template = PageTemplate::for_layout(base_layout);
                template.apply_patch(&patch);
                layout.templates.insert(name.clone(), template);
            }
        }
        layout
    }

    /// Builds the layout from a full [`LayoutSpec`]'s `publication` section.
    pub fn from_layoutspec(spec: &LayoutSpec) -> Self {
        Self::from_publication_spec(spec.publication.as_ref())
    }

    /// The template definitions keyed by template name (including the
    /// built-in `default`, `cover`, `masthead`, `toc` and `section-divider`
    /// entries).
    pub fn templates(&self) -> &BTreeMap<String, PageTemplate> {
        &self.templates
    }

    /// The specification-level TOC options.
    pub fn toc(&self) -> &TocOptions {
        &self.toc
    }

    /// The effective content-type registry (built-in taxonomy composed with
    /// `PublicationSpec.content_types`).
    pub fn registry(&self) -> &ContentTypeRegistry {
        &self.registry
    }

    /// TOC options for one issue: specification-level options overridden by
    /// the issue's own `toc` object.
    pub fn toc_options(&self, issue: &Issue) -> TocOptions {
        let mut toc = self.toc.clone();
        if let Some(map) = &issue.toc {
            toc.apply(map);
        }
        toc
    }

    /// Canonical content-type kind for `kind` (empty kind resolves to
    /// `article`; unknown kinds are returned trimmed).
    pub fn canonical_kind(&self, kind: &str) -> String {
        let trimmed = kind.trim();
        if trimmed.is_empty() {
            return DEFAULT_CONTENT_TYPE.to_string();
        }
        self.registry
            .resolve_kind(trimmed)
            .unwrap_or(trimmed)
            .to_string()
    }

    /// Whether articles of `kind` are listed in the table of contents
    /// (from the content-type's `toc` flag, defaulting to true).
    pub fn is_toc_included(&self, kind: &str) -> bool {
        let trimmed = kind.trim();
        let lookup = if trimmed.is_empty() {
            DEFAULT_CONTENT_TYPE
        } else {
            trimmed
        };
        self.registry
            .resolve(lookup)
            .map(|content_type| content_type.toc)
            .unwrap_or(true)
    }

    /// Resolves the template for an article of `kind`:
    ///
    /// 1. the content type's `page_template` name, when set;
    /// 2. a template keyed by the canonical kind;
    /// 3. the `default` template;
    /// 4. the built-in article template.
    ///
    /// Content-type `columns`/`spans` overrides are applied on top of the
    /// selected template.
    pub fn template_for_kind(&self, kind: &str) -> ResolvedTemplate {
        let trimmed = kind.trim();
        let lookup = if trimmed.is_empty() {
            DEFAULT_CONTENT_TYPE
        } else {
            trimmed
        };
        let content_type = self.registry.resolve(lookup);
        let canonical = content_type
            .map(|content_type| content_type.kind.clone())
            .unwrap_or_else(|| lookup.to_string());
        let requested = content_type
            .and_then(|content_type| content_type.page_template.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let candidate = requested
            .or_else(|| {
                self.templates
                    .get(&canonical)
                    .filter(|template| template.layout == PageLayout::Article)
                    .map(|_| canonical.clone())
            })
            .unwrap_or_else(|| "default".to_string());
        let (name, mut template) = match self
            .templates
            .get(&candidate)
            .filter(|template| template.layout == PageLayout::Article)
        {
            Some(template) => (candidate, template.clone()),
            None => match self
                .templates
                .get("default")
                .filter(|template| template.layout == PageLayout::Article)
            {
                Some(template) => ("default".to_string(), template.clone()),
                None => ("default".to_string(), PageTemplate::article()),
            },
        };
        if let Some(content_type) = content_type {
            if let Some(columns) = content_type.columns {
                template.columns = columns.max(1);
            }
            if let Some(spans) = &content_type.spans {
                template.spans = spans.clone();
            }
        }
        ResolvedTemplate {
            name,
            template,
            content_type: canonical,
        }
    }

    /// Deterministic stylesheet derived from the templates, TOC options and
    /// content-type overrides. Includes the paged-media rules (`@page`, verso
    /// and recto running heads / folios), per-template multi-column rules,
    /// article-open constructs, pull quotes, sidebars and TOC dot leaders.
    pub fn css(&self) -> String {
        let mut out = String::new();
        out.push_str(
            "/* Arrolio publication stylesheet: generated from publication templates. */\n",
        );

        let article_templates: Vec<(&String, &PageTemplate)> = self
            .templates
            .iter()
            .filter(|(_, template)| template.layout == PageLayout::Article)
            .collect();
        let running_heads = article_templates
            .iter()
            .any(|(_, template)| template.running_head);
        let folios = article_templates
            .iter()
            .any(|(_, template)| template.folios);

        out.push_str("@page {\n  size: A4;\n  margin: 16mm 14mm 18mm 14mm;\n");
        if running_heads {
            out.push_str("  @top-center { content: string(running-head); }\n");
        }
        if folios {
            out.push_str("  @bottom-center { content: counter(page); }\n");
        }
        out.push_str("}\n");
        if running_heads || folios {
            out.push_str("@page :left {\n");
            if running_heads {
                out.push_str("  @top-left { content: string(publication-title); }\n");
            }
            if folios {
                out.push_str("  @bottom-left { content: counter(page); }\n");
            }
            out.push_str("}\n");
            out.push_str("@page :right {\n");
            if running_heads {
                out.push_str("  @top-right { content: string(running-head); }\n");
            }
            if folios {
                out.push_str("  @bottom-right { content: counter(page); }\n");
            }
            out.push_str("}\n");
        }
        if running_heads {
            out.push_str(
                ".publication-title { string-set: publication-title content(); }\n\
                 .article-title { string-set: running-head content(); }\n\
                 .section-title { string-set: running-head content(); }\n",
            );
        }

        for (name, template) in &article_templates {
            let attribute = css_attr(name);
            let columns = template.columns.max(1);
            out.push_str(&format!(
                ".article[data-template=\"{attribute}\"] {{\n  column-count: {columns};\n"
            ));
            if columns > 1 {
                let gap = template
                    .column_gap
                    .as_deref()
                    .map(str::trim)
                    .filter(|gap| !gap.is_empty() && safe_css_value(gap))
                    .unwrap_or("1.5em");
                out.push_str(&format!("  column-gap: {gap};\n"));
                if template.column_rule {
                    out.push_str("  column-rule: 0.5pt solid currentColor;\n");
                }
            }
            out.push_str("  column-fill: balance;\n}\n");
            out.push_str(&format!(
                ".article[data-template=\"{attribute}\"] > .article-open {{\n  column-span: all;\n}}\n"
            ));
            for span in &template.spans {
                if let Some(selector) = span_selector(span) {
                    out.push_str(&format!(
                        ".article[data-template=\"{attribute}\"] {selector} {{\n  column-span: all;\n}}\n"
                    ));
                }
            }
        }

        // Content-type `columns` / `spans` overrides are emitted after the
        // template rules so they win for the matching canonical kind.
        for (kind, content_type) in self.registry.kinds() {
            if content_type.columns.is_none() && content_type.spans.is_none() {
                continue;
            }
            let resolved = self.template_for_kind(kind);
            let attribute = css_attr(kind);
            if let Some(columns) = content_type.columns {
                let columns = columns.max(1);
                out.push_str(&format!(
                    ".article[data-content-type=\"{attribute}\"] {{\n  column-count: {columns};\n"
                ));
                if columns > 1 {
                    let gap = resolved
                        .template
                        .column_gap
                        .as_deref()
                        .map(str::trim)
                        .filter(|gap| !gap.is_empty() && safe_css_value(gap))
                        .unwrap_or("1.5em");
                    out.push_str(&format!("  column-gap: {gap};\n"));
                    if resolved.template.column_rule {
                        out.push_str("  column-rule: 0.5pt solid currentColor;\n");
                    }
                }
                out.push_str("  column-fill: balance;\n}\n");
            }
            if let Some(spans) = &content_type.spans {
                for span in spans {
                    if let Some(selector) = span_selector(span) {
                        out.push_str(&format!(
                            ".article[data-content-type=\"{attribute}\"] {selector} {{\n  column-span: all;\n}}\n"
                        ));
                    }
                }
            }
        }

        out.push_str(
            "body { margin: 0; font-family: Georgia, 'Times New Roman', serif; line-height: 1.4; }\n\
             .arrolio-publication { max-width: 62em; margin: 0 auto; padding: 1em; }\n\
             .publication-title { font-size: 2em; margin: 0; }\n\
             .issue-cover, .masthead-page, .toc-page, .section-divider { break-after: page; }\n\
             .article { break-before: page; }\n\
             .issue-cover { min-height: 100vh; padding: 2em; }\n\
             .cover-title { font-size: 2.6em; margin: 0; }\n\
             .cover-lines { list-style: none; padding: 0; }\n\
             .cover-line { font-size: 1.2em; margin: 0.4em 0; }\n\
             .toc-title { font-size: 1.6em; }\n\
             .toc-group-title { font-size: 1.05em; text-transform: uppercase; letter-spacing: 0.06em; }\n\
             .toc-list { list-style: none; padding: 0; margin: 0 0 1em; }\n\
             .toc-entry a { display: flex; align-items: baseline; color: inherit; text-decoration: none; }\n\
             .toc-leaders { flex: 1 1 auto; min-width: 1em; margin: 0 0.4em; border-bottom: 1px dotted currentColor; }\n\
             .toc-page-number { flex: 0 0 auto; font-variant-numeric: tabular-nums; }\n\
             .toc-sublist { list-style: none; padding-left: 1.5em; }\n\
             .toc-subentry { margin-left: 1.5em; font-size: 0.92em; }\n\
             @media print {\n  .toc-leaders { border-bottom: none; }\n  .toc-entry a::after { content: leader('.') target-counter(attr(href), page); }\n}\n\
             .article-open, .article-header { margin-bottom: 1em; }\n\
             .article-kicker, .kicker { text-transform: uppercase; letter-spacing: 0.08em; font-size: 0.8em; font-weight: bold; }\n\
             .article-title { font-size: 1.8em; margin: 0.2em 0; }\n\
             .article-subtitle { font-size: 1.15em; font-style: italic; margin: 0.2em 0; }\n\
             .byline { margin: 0.5em 0; }\n\
             .byline .author { font-weight: bold; }\n\
             .author sup.affiliation-mark { font-size: 0.7em; vertical-align: super; }\n\
             .affiliations { font-size: 0.85em; list-style: none; padding: 0; margin: 0.3em 0; }\n\
             .affiliation-number { font-weight: bold; margin-right: 0.3em; }\n\
             .article-abstract { font-size: 0.95em; }\n\
             .article-keywords { font-size: 0.9em; list-style: none; padding: 0; }\n\
             .article-doi, .article-citation { font-size: 0.85em; }\n\
             .drop-cap::first-letter { float: left; font-size: 3.2em; line-height: 0.85; padding-right: 0.08em; font-weight: bold; }\n\
             .pull-quote { margin: 1em 0; padding: 0.5em 1em; border-left: 3pt solid currentColor; font-size: 1.25em; font-style: italic; break-inside: avoid; }\n\
             .pull-quote-attribution { font-size: 0.8em; font-style: normal; }\n\
             .sidebar, .callout { margin: 1em 0; padding: 0.75em; border: 0.5pt solid currentColor; break-inside: avoid; }\n\
             .sidebar-title { font-weight: bold; }\n\
             .column-break { break-before: column; }\n\
             .article-body figure, .article-body table { break-inside: avoid; }\n\
             .article-references { font-size: 0.85em; }\n",
        );
        out
    }
}

impl PageTemplate {
    fn apply_patch(&mut self, patch: &TemplatePatch) {
        if let Some(layout) = patch.layout {
            self.layout = layout;
        }
        if let Some(columns) = patch.columns {
            self.columns = columns.max(1);
        }
        if let Some(column_rule) = patch.column_rule {
            self.column_rule = column_rule;
        }
        if let Some(column_gap) = &patch.column_gap {
            self.column_gap = Some(column_gap.clone());
        }
        if let Some(drop_cap) = patch.drop_cap {
            self.drop_cap = drop_cap;
        }
        if let Some(affiliations) = patch.affiliations {
            self.affiliations = affiliations;
        }
        if let Some(running_head) = patch.running_head {
            self.running_head = running_head;
        }
        if let Some(folios) = patch.folios {
            self.folios = folios;
        }
        if let Some(leaders) = patch.leaders {
            self.leaders = leaders;
        }
        if let Some(spans) = &patch.spans {
            self.spans = spans.clone();
        }
        for (key, value) in &patch.extra {
            self.extra.insert(key.clone(), value.clone());
        }
    }
}

fn furniture_layout_for_key(name: &str) -> Option<PageLayout> {
    match name {
        "cover" => Some(PageLayout::Cover),
        "masthead" => Some(PageLayout::Masthead),
        "toc" => Some(PageLayout::Toc),
        "section-divider" | "section_divider" => Some(PageLayout::SectionDivider),
        _ => None,
    }
}

fn span_selector(token: &str) -> Option<&'static str> {
    match token.trim() {
        "title" => Some(".article-title"),
        "subtitle" => Some(".article-subtitle"),
        "byline" => Some(".byline"),
        "abstract" => Some(".article-abstract"),
        "keywords" => Some(".article-keywords"),
        "doi" => Some(".article-doi"),
        "figure" => Some("figure"),
        "table" => Some("table"),
        "pull-quote" | "pullquote" => Some(".pull-quote"),
        "sidebar" => Some(".sidebar"),
        "callout" => Some(".callout"),
        _ => None,
    }
}

fn css_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

fn safe_css_value(value: &str) -> bool {
    !value
        .chars()
        .any(|character| matches!(character, ';' | '{' | '}' | '\n' | '\r'))
}
