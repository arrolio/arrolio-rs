//! Publication model validation and the configurable content-type taxonomy
//! (design 14 §Publication model, design issue #30).
//!
//! A [`Publication`] is a series of [`Volume`](crate::content::Volume)s and
//! [`Issue`]s; each issue carries sections of
//! [`Article`]s tagged with a content-type `kind` (`article`, `editorial`,
//! `column`, `news`, `interview`, `report`, `booknotice`, `errata`,
//! `foreword`, `introduction`, …).
//!
//! The taxonomy is **data**. [`ContentTypeRegistry::builtin`] provides the
//! default taxonomy from design 14; a `LayoutSpec.publication.content_types`
//! list ([`crate::layoutspec::PublicationSpec`]) extends or overrides it via
//! [`ContentTypeRegistry::from_publication_spec`]. A new content type is a
//! registry entry, never a code change (OCP).
//!
//! [`validate_publication`] checks the structural rules of an issue model:
//! publication metadata (title, ISSN shape, languages), volume / issue /
//! section structure, declared content types and their required fields,
//! duplicate article ids (EN/FR pairs sharing an id in different languages
//! are allowed), article languages against the declared set, and continuous,
//! non-overlapping article page ranges consistent with the issue range.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::common::HierarchySchema;
use crate::content::{Article, Issue, Publication};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::hierarchy;
use crate::layoutspec::{ContentTypeSpec, PublicationSpec};

/// Content type assumed when an article does not declare a `kind`.
pub const DEFAULT_CONTENT_TYPE: &str = "article";

/// One entry in the configurable content-type taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentType {
    /// Canonical kind name (for example `article`, `column`, `news`).
    pub kind: String,
    /// Human-readable display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Articles of this type must carry a non-empty `title`.
    #[serde(default)]
    pub requires_title: bool,
    /// Articles of this type must carry a non-empty `byline`.
    #[serde(default)]
    pub requires_byline: bool,
    /// Whether issues list this type in tables of contents.
    #[serde(default = "default_toc")]
    pub toc: bool,
    /// Page-template hint selected by the layout layer for this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_template: Option<String>,
    /// Default body column count for articles of this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// Article elements that span all columns for this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spans: Option<Vec<String>>,
    /// Alternative kind spellings that resolve to this type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

fn default_toc() -> bool {
    true
}

impl ContentType {
    /// Creates a content type with permissive defaults: no label, no required
    /// fields, `toc: true`, no page template and no aliases.
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            label: None,
            requires_title: false,
            requires_byline: false,
            toc: true,
            page_template: None,
            columns: None,
            spans: None,
            aliases: Vec::new(),
        }
    }
}

fn builtin_type(
    kind: &str,
    label: &str,
    requires_title: bool,
    requires_byline: bool,
    toc: bool,
    aliases: &[&str],
) -> ContentType {
    ContentType {
        kind: kind.to_string(),
        label: Some(label.to_string()),
        requires_title,
        requires_byline,
        toc,
        page_template: None,
        columns: None,
        spans: None,
        aliases: aliases.iter().map(|alias| (*alias).to_string()).collect(),
    }
}

/// Open registry of content types: the default taxonomy composed with any
/// configured [`ContentTypeSpec`] overrides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentTypeRegistry {
    types: BTreeMap<String, ContentType>,
    aliases: BTreeMap<String, String>,
}

impl Default for ContentTypeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentTypeRegistry {
    /// Empty registry.
    pub fn new() -> Self {
        Self {
            types: BTreeMap::new(),
            aliases: BTreeMap::new(),
        }
    }

    /// The default taxonomy from design 14: `article`, `editorial`, `column`,
    /// `news`, `interview`, `report`, `booknotice`, `errata`, `foreword` and
    /// `introduction`, including documented aliases such as `news-events`.
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<ContentTypeRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let mut registry = Self::new();
            for content_type in [
                builtin_type("article", "Article", true, true, true, &[]),
                builtin_type("editorial", "Editorial", true, false, true, &[]),
                builtin_type("column", "Column", true, true, true, &[]),
                builtin_type(
                    "news",
                    "News & Events",
                    true,
                    false,
                    true,
                    &["news-events", "events"],
                ),
                builtin_type("interview", "Interview", true, false, true, &[]),
                builtin_type(
                    "report",
                    "Report",
                    true,
                    false,
                    true,
                    &["meeting-report", "committee-report"],
                ),
                builtin_type(
                    "booknotice",
                    "Book Notice",
                    true,
                    false,
                    true,
                    &["book-notice", "announcements"],
                ),
                builtin_type("errata", "Errata", false, false, false, &[]),
                builtin_type("foreword", "Foreword", true, false, true, &[]),
                builtin_type("introduction", "Introduction", true, false, true, &[]),
            ] {
                registry.register(content_type);
            }
            registry
        })
    }

    /// Composes the default taxonomy with the `content_types` configured on
    /// `spec` (`LayoutSpec.publication.content_types`). A configured entry
    /// adds a new kind or overrides the metadata of an existing one.
    pub fn from_publication_spec(spec: Option<&PublicationSpec>) -> Self {
        let mut registry = Self::builtin().clone();
        if let Some(spec) = spec {
            if let Some(content_types) = &spec.content_types {
                for content_type in content_types {
                    registry.apply_spec(content_type);
                }
            }
        }
        registry
    }

    /// Registers (or replaces) a content type; aliases of a replaced type are
    /// dropped and re-registered from the new entry.
    pub fn register(&mut self, content_type: ContentType) -> Option<ContentType> {
        let key = normalize_kind(&content_type.kind);
        if key.is_empty() {
            return None;
        }
        let aliases = content_type.aliases.clone();
        let previous = self.types.insert(key.clone(), content_type);
        self.aliases.retain(|_, target| target != &key);
        for alias in aliases {
            let alias_key = normalize_kind(&alias);
            if !alias_key.is_empty() && alias_key != key {
                self.aliases.insert(alias_key, key.clone());
            }
        }
        previous
    }

    /// Applies one configured [`ContentTypeSpec`]: a bare name declares a
    /// type with default metadata, a detailed entry merges its metadata over
    /// the existing entry (or creates a new type).
    pub fn apply_spec(&mut self, spec: &ContentTypeSpec) {
        match spec {
            ContentTypeSpec::Name(name) => {
                if !normalize_kind(name).is_empty() && !self.is_known(name) {
                    self.register(ContentType::new(name.clone()));
                }
            }
            ContentTypeSpec::Detailed {
                kind,
                label,
                requires_title,
                requires_byline,
                toc,
                aliases,
                page_template,
                columns,
                spans,
                extra: _,
            } => {
                let mut content_type = self
                    .resolve(kind)
                    .cloned()
                    .unwrap_or_else(|| ContentType::new(kind.clone()));
                if let Some(label) = label {
                    content_type.label = Some(label.clone());
                }
                if let Some(requires_title) = requires_title {
                    content_type.requires_title = *requires_title;
                }
                if let Some(requires_byline) = requires_byline {
                    content_type.requires_byline = *requires_byline;
                }
                if let Some(toc) = toc {
                    content_type.toc = *toc;
                }
                if let Some(page_template) = page_template {
                    content_type.page_template = Some(page_template.clone());
                }
                if let Some(columns) = columns {
                    content_type.columns = Some((*columns).max(1));
                }
                if let Some(spans) = spans {
                    content_type.spans = Some(spans.clone());
                }
                if let Some(aliases) = aliases {
                    content_type.aliases = aliases.clone();
                }
                self.register(content_type);
            }
        }
    }

    /// Resolves `kind` (case-insensitively, trimmed) or one of its aliases to
    /// the content-type entry.
    pub fn resolve(&self, kind: &str) -> Option<&ContentType> {
        let key = normalize_kind(kind);
        if key.is_empty() {
            return None;
        }
        if let Some(content_type) = self.types.get(&key) {
            return Some(content_type);
        }
        let canonical = self.aliases.get(&key)?;
        self.types.get(canonical)
    }

    /// Alias for [`ContentTypeRegistry::resolve`].
    pub fn classify(&self, kind: &str) -> Option<&ContentType> {
        self.resolve(kind)
    }

    /// Canonical kind name for `kind` or one of its aliases.
    pub fn resolve_kind(&self, kind: &str) -> Option<&str> {
        self.resolve(kind)
            .map(|content_type| content_type.kind.as_str())
    }

    /// Whether `kind` (or an alias) is declared by this registry.
    pub fn is_known(&self, kind: &str) -> bool {
        self.resolve(kind).is_some()
    }

    /// All registered content types in canonical kind order.
    pub fn kinds(&self) -> impl Iterator<Item = (&String, &ContentType)> {
        self.types.iter()
    }

    /// Number of registered content types.
    pub fn len(&self) -> usize {
        self.types.len()
    }

    /// Whether the registry has no content types.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

fn normalize_kind(kind: &str) -> String {
    kind.trim().to_ascii_lowercase()
}

/// Applies `schema` to every article body in `publication` and records the
/// schema on the publication.
pub fn apply_publication_hierarchy(publication: &mut Publication, schema: &HierarchySchema) {
    if let Some(volumes) = &mut publication.volumes {
        for volume in volumes {
            if let Some(issues) = &mut volume.issues {
                for issue in issues {
                    if let Some(sections) = &mut issue.sections {
                        for section in sections {
                            if let Some(articles) = &mut section.articles {
                                for article in articles {
                                    if let Some(body) = &mut article.body {
                                        hierarchy::apply_to_blocks(body, schema);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    publication.hierarchy = Some(schema.clone());
}

/// Validates a publication (series → volumes → issues → sections → articles)
/// against the structural rules of design 14 using the effective taxonomy:
/// the built-in content types composed with `spec.content_types` when a
/// [`PublicationSpec`] is supplied.
///
/// Returns an empty vector for a valid bulletin issue model. Diagnostics are
/// content-stage [`Diagnostic`]s with paths into the publication tree.
pub fn validate_publication(
    publication: &Publication,
    spec: Option<&PublicationSpec>,
) -> Vec<Diagnostic> {
    let registry = ContentTypeRegistry::from_publication_spec(spec);
    let mut diagnostics = Vec::new();

    if publication.title.trim().is_empty() {
        push_diagnostic(
            &mut diagnostics,
            "ARO-CONTENT-006",
            Severity::Error,
            "publication title is missing or empty",
            "publication.title",
            Map::new(),
        );
    }

    if let Some(issn) = &publication.issn {
        let trimmed = issn.trim();
        if !is_issn_shape(trimmed) {
            push_diagnostic(
                &mut diagnostics,
                "ARO-CONTENT-007",
                Severity::Error,
                format!("publication ISSN `{issn}` is malformed; expected NNNN-NNNX"),
                "publication.issn",
                string_extra("issn", issn),
            );
        }
    }

    let declared_languages: BTreeSet<String> = publication
        .languages
        .as_ref()
        .map(|languages| {
            languages
                .iter()
                .map(|language| language.trim().to_ascii_lowercase())
                .filter(|language| !language.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if declared_languages.is_empty() {
        push_diagnostic(
            &mut diagnostics,
            "ARO-CONTENT-008",
            Severity::Warning,
            "publication declares no languages",
            "publication.languages",
            Map::new(),
        );
    }

    let volumes = publication.volumes.as_deref().unwrap_or(&[]);
    if volumes.is_empty() {
        push_diagnostic(
            &mut diagnostics,
            "ARO-CONTENT-009",
            Severity::Error,
            "publication has no volumes",
            "publication.volumes",
            Map::new(),
        );
    }

    for (volume_index, volume) in volumes.iter().enumerate() {
        let volume_path = format!("publication.volumes[{volume_index}]");
        let issues = volume.issues.as_deref().unwrap_or(&[]);
        if issues.is_empty() {
            let mut extra = Map::new();
            extra.insert("volume".to_string(), Value::from(volume.number));
            push_diagnostic(
                &mut diagnostics,
                "ARO-CONTENT-010",
                Severity::Error,
                format!("volume {} has no issues", volume.number),
                &volume_path,
                extra,
            );
        }
        for (issue_index, issue) in issues.iter().enumerate() {
            let issue_path = format!("{volume_path}.issues[{issue_index}]");
            validate_issue(
                issue,
                &issue_path,
                &registry,
                &declared_languages,
                &mut diagnostics,
            );
        }
    }

    diagnostics
}

struct ArticleEntry<'a> {
    article: &'a Article,
    path: String,
}

fn validate_issue(
    issue: &Issue,
    issue_path: &str,
    registry: &ContentTypeRegistry,
    declared_languages: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut missing = Vec::new();
    if is_blank(issue.pubid.as_deref()) {
        missing.push("pubid");
    }
    if is_blank(issue.date.as_deref()) {
        missing.push("date");
    }
    if is_blank(issue.number.as_deref()) {
        missing.push("number");
    }
    if !missing.is_empty() {
        push_diagnostic(
            diagnostics,
            "ARO-CONTENT-011",
            Severity::Error,
            format!("issue is missing required metadata: {}", missing.join(", ")),
            issue_path,
            Map::new(),
        );
    }

    let sections = issue.sections.as_deref().unwrap_or(&[]);
    if sections.is_empty() {
        push_diagnostic(
            diagnostics,
            "ARO-CONTENT-012",
            Severity::Error,
            "issue has no sections",
            issue_path,
            Map::new(),
        );
    }

    let mut articles: Vec<ArticleEntry<'_>> = Vec::new();
    for (section_index, section) in sections.iter().enumerate() {
        let section_path = format!("{issue_path}.sections[{section_index}]");
        let section_articles = section.articles.as_deref().unwrap_or(&[]);
        if section_articles.is_empty() {
            push_diagnostic(
                diagnostics,
                "ARO-CONTENT-013",
                Severity::Warning,
                format!("publication section `{}` has no articles", section.title),
                &section_path,
                string_extra("section", &section.title),
            );
        }
        for (article_index, article) in section_articles.iter().enumerate() {
            articles.push(ArticleEntry {
                article,
                path: format!("{section_path}.articles[{article_index}]"),
            });
        }
    }

    for entry in &articles {
        let article = entry.article;
        if article.id.trim().is_empty() {
            push_diagnostic(
                diagnostics,
                "ARO-CONTENT-022",
                Severity::Error,
                "article id is empty",
                &entry.path,
                Map::new(),
            );
        }

        let kind = article
            .kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .unwrap_or(DEFAULT_CONTENT_TYPE);
        match registry.resolve(kind) {
            Some(content_type) => {
                if content_type.requires_title && is_blank(article.title.as_deref()) {
                    push_diagnostic(
                        diagnostics,
                        "ARO-CONTENT-015",
                        Severity::Error,
                        format!(
                            "article `{}` of content type `{}` is missing required field: title",
                            article.id, content_type.kind
                        ),
                        &entry.path,
                        field_extra("article", &article.id, "title", &content_type.kind),
                    );
                }
                if content_type.requires_byline && !has_byline(article.byline.as_ref()) {
                    push_diagnostic(
                        diagnostics,
                        "ARO-CONTENT-015",
                        Severity::Error,
                        format!(
                            "article `{}` of content type `{}` is missing required field: byline",
                            article.id, content_type.kind
                        ),
                        &entry.path,
                        field_extra("article", &article.id, "byline", &content_type.kind),
                    );
                }
            }
            None => {
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-014",
                    Severity::Error,
                    format!(
                        "article `{}` has content type `{kind}` not declared by the content-type taxonomy",
                        article.id
                    ),
                    &entry.path,
                    field_extra("article", &article.id, "kind", kind),
                );
            }
        }

        if let Some(lang) = article
            .lang
            .as_deref()
            .map(str::trim)
            .filter(|lang| !lang.is_empty())
        {
            if !declared_languages.is_empty()
                && !declared_languages.contains(&lang.to_ascii_lowercase())
            {
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-021",
                    Severity::Warning,
                    format!(
                        "article `{}` language `{lang}` is not declared by the publication",
                        article.id
                    ),
                    &entry.path,
                    field_extra("article", &article.id, "lang", lang),
                );
            }
        }
    }

    validate_article_ids(&articles, issue_path, diagnostics);
    validate_page_ranges(&articles, issue, issue_path, diagnostics);
}

fn validate_article_ids(
    articles: &[ArticleEntry<'_>],
    issue_path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut by_id: BTreeMap<&str, Vec<&ArticleEntry<'_>>> = BTreeMap::new();
    for entry in articles {
        if entry.article.id.trim().is_empty() {
            continue;
        }
        by_id
            .entry(entry.article.id.as_str())
            .or_default()
            .push(entry);
    }
    for (id, group) in by_id {
        if group.len() < 2 {
            continue;
        }
        // EN/FR pairs share an id across distinct languages; that is the
        // intended pairing shape, not a duplicate.
        let mut seen_languages = BTreeSet::new();
        let mut paired = true;
        for entry in &group {
            let Some(lang) = entry
                .article
                .lang
                .as_deref()
                .map(str::trim)
                .filter(|lang| !lang.is_empty())
            else {
                paired = false;
                break;
            };
            if !seen_languages.insert(lang.to_ascii_lowercase()) {
                paired = false;
                break;
            }
        }
        if !paired {
            let path = group
                .get(1)
                .map(|entry| entry.path.as_str())
                .unwrap_or(issue_path);
            push_diagnostic(
                diagnostics,
                "ARO-CONTENT-016",
                Severity::Error,
                format!(
                    "duplicate article id `{id}` within issue (article ids must be unique per language)"
                ),
                path,
                string_extra("article", id),
            );
        }
    }
}

struct RangeItem<'a> {
    start: u32,
    end: u32,
    lang: Option<&'a str>,
    id: &'a str,
    path: &'a str,
}

fn validate_page_ranges(
    articles: &[ArticleEntry<'_>],
    issue: &Issue,
    issue_path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(issue_range) = issue.page_range {
        if issue_range[0] >= issue_range[1] {
            push_diagnostic(
                diagnostics,
                "ARO-CONTENT-017",
                Severity::Error,
                format!(
                    "issue page range [{}..{}) is empty or inverted",
                    issue_range[0], issue_range[1]
                ),
                format!("{issue_path}.page_range"),
                Map::new(),
            );
        }
    }

    let mut items: Vec<RangeItem<'_>> = Vec::new();
    for entry in articles {
        let Some(range) = entry.article.page_range else {
            continue;
        };
        if range[0] >= range[1] {
            push_diagnostic(
                diagnostics,
                "ARO-CONTENT-017",
                Severity::Error,
                format!(
                    "article `{}` page range [{}..{}) is empty or inverted",
                    entry.article.id, range[0], range[1]
                ),
                format!("{}.page_range", entry.path),
                string_extra("article", &entry.article.id),
            );
            continue;
        }
        if let Some(issue_range) = issue.page_range {
            if issue_range[0] < issue_range[1]
                && (range[0] < issue_range[0] || range[1] > issue_range[1])
            {
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-020",
                    Severity::Error,
                    format!(
                        "article `{}` page range [{}..{}) lies outside the issue page range [{}..{})",
                        entry.article.id,
                        range[0],
                        range[1],
                        issue_range[0],
                        issue_range[1]
                    ),
                    format!("{}.page_range", entry.path),
                    string_extra("article", &entry.article.id),
                );
            }
        }
        items.push(RangeItem {
            start: range[0],
            end: range[1],
            lang: entry
                .article
                .lang
                .as_deref()
                .map(str::trim)
                .filter(|lang| !lang.is_empty()),
            id: &entry.article.id,
            path: entry.path.as_str(),
        });
    }
    items.sort_by_key(|item| (item.start, item.end));

    // Group identical ranges: an EN/FR pair may share its page range.
    let mut groups: Vec<(u32, u32, Vec<&RangeItem<'_>>)> = Vec::new();
    for item in &items {
        if let Some((start, end, group)) = groups.last_mut() {
            if *start == item.start && *end == item.end {
                group.push(item);
                continue;
            }
        }
        groups.push((item.start, item.end, vec![item]));
    }

    for (start, end, group) in &groups {
        let mut seen_languages = BTreeSet::new();
        for item in group {
            let language = item
                .lang
                .map(str::trim)
                .filter(|language| !language.is_empty())
                .map(str::to_ascii_lowercase);
            let distinct = match language {
                Some(language) => seen_languages.insert(language),
                None => false,
            };
            if !distinct {
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-018",
                    Severity::Error,
                    format!(
                        "article `{}` page range [{start}..{end}) overlaps another article in the same language",
                        item.id
                    ),
                    format!("{}.page_range", item.path),
                    string_extra("article", item.id),
                );
            }
        }
    }

    let mut previous: Option<(u32, u32)> = None;
    for (start, end, group) in &groups {
        if let Some((previous_start, previous_end)) = previous {
            let item = group.first().copied();
            if *start < previous_end {
                let id = item.map(|item| item.id).unwrap_or("");
                let path = item
                    .map(|item| format!("{}.page_range", item.path))
                    .unwrap_or_else(|| format!("{issue_path}.page_range"));
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-018",
                    Severity::Error,
                    format!(
                        "article `{id}` page range [{start}..{end}) overlaps the previous article range [{previous_start}..{previous_end})"
                    ),
                    path,
                    string_extra("article", id),
                );
            } else if *start > previous_end {
                let first_path = group
                    .first()
                    .map(|item| format!("{}.page_range", item.path))
                    .unwrap_or_else(|| issue_path.to_string());
                push_diagnostic(
                    diagnostics,
                    "ARO-CONTENT-019",
                    Severity::Warning,
                    format!(
                        "gap in issue page ranges: [{start}..{end}) follows [{previous_start}..{previous_end})"
                    ),
                    first_path,
                    Map::new(),
                );
            }
        }
        previous = Some((*start, *end));
    }
}

fn push_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    code: &str,
    severity: Severity,
    message: impl Into<String>,
    path: impl Into<String>,
    extra: Map<String, Value>,
) {
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Content),
        path: Some(path.into()),
        extra,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(code, severity, message) {
        diagnostics.push(diagnostic.with_source(source));
    }
}

fn string_extra(key: &str, value: &str) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert(key.to_string(), Value::String(value.to_string()));
    extra
}

fn field_extra(article_key: &str, article: &str, field: &str, value: &str) -> Map<String, Value> {
    let mut extra = string_extra(article_key, article);
    extra.insert("field".to_string(), Value::String(field.to_string()));
    extra.insert("value".to_string(), Value::String(value.to_string()));
    extra
}

fn is_blank(value: Option<&str>) -> bool {
    value.map(|text| text.trim().is_empty()).unwrap_or(true)
}

fn has_byline(byline: Option<&Map<String, Value>>) -> bool {
    let Some(byline) = byline else {
        return false;
    };
    match byline.get("authors") {
        Some(Value::Array(authors)) => !authors.is_empty(),
        Some(_) => false,
        None => !byline.is_empty(),
    }
}

/// ISSN shape `NNNN-NNNC` (`C` a digit or `X`). The check digit is not
/// recomputed here.
fn is_issn_shape(issn: &str) -> bool {
    let bytes = issn.as_bytes();
    bytes.len() == 9
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..8].iter().all(u8::is_ascii_digit)
        && (bytes[8].is_ascii_digit() || bytes[8] == b'X' || bytes[8] == b'x')
}
