//! Multi-pass resolution: run layout passes until the state that feeds
//! back into layout reaches a fixed point.
//!
//! The state compared between consecutive passes is the resolved
//! [`ResolutionState`]: recorded heading entries (ToC entries and their
//! page numbers, therefore ToC line count), first-seen citation pages,
//! resolved target page numbers, total page count, and active
//! `generated.string_set` values per page. When the limit
//! ([`DEFAULT_MAX_PASSES`], configurable per pipeline) is reached without
//! convergence, an `ARO-ENGINE-004` diagnostic is appended to the final
//! document.

use std::collections::BTreeMap;

use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::error::{ModelError, Result};
use crate::flow_context::{FlowContext, HeadingEntry};
use crate::layoutspec::{Generated, PagePseudo, Selector, SelectorItem, StringSetSpec};
use crate::psm::LayoutDocument;

/// Default bound on layout passes before the resolver reports
/// non-convergence (`ARO-ENGINE-004`).
pub const DEFAULT_MAX_PASSES: u32 = 8;

/// The resolved state that feeds back into the next layout pass.
///
/// Two consecutive passes converge when their states are equal: heading
/// page numbers (and therefore ToC content/line count) are stable,
/// citation and target page numbers agree, the page count is unchanged,
/// and running string values are unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolutionState {
    /// Heading entries recorded during the pass, in document order
    /// (including page numbers).
    pub headings: Vec<HeadingEntry>,
    /// First-seen citation pages recorded during the pass.
    pub citations: BTreeMap<String, u32>,
    /// Resolved target page numbers (content/heading/footnote anchors and
    /// named generated targets).
    pub targets: BTreeMap<String, u32>,
    /// Total page count produced by the pass.
    pub page_count: Option<u32>,
    /// Active `string_set` values per page: `name -> (page -> value)`.
    pub strings: BTreeMap<String, BTreeMap<u32, String>>,
}

impl ResolutionState {
    /// Projects the pass-produced [`FlowContext`] onto the feedback state.
    pub fn from_context(context: &FlowContext) -> Self {
        let mut strings: BTreeMap<String, BTreeMap<u32, String>> = BTreeMap::new();
        for page in &context.pages {
            for (name, value) in &page.strings {
                strings
                    .entry(name.clone())
                    .or_default()
                    .insert(page.number, value.clone());
            }
        }
        Self {
            headings: context.heading_entries.clone(),
            citations: context.citations.clone(),
            targets: context.target_pages.clone(),
            page_count: context.page_count,
            strings,
        }
    }

    /// Resolved page number for `target_id`, if any.
    pub fn target_page(&self, target_id: &str) -> Option<u32> {
        self.targets.get(target_id).copied()
    }

    /// Number of ToC lines the state implies (one per heading entry).
    pub fn toc_line_count(&self) -> usize {
        self.headings.len()
    }
}

/// Record of the resolution loop outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvergenceRecord {
    /// Whether two consecutive passes produced identical resolved state.
    pub converged: bool,
    /// Number of layout passes that ran.
    pub passes: u32,
    /// Configured pass limit.
    pub max_passes: u32,
    /// Page count of each pass, in order.
    pub page_counts: Vec<u32>,
}

/// Result of the fixed-point resolver: the final layout document, its
/// layout context, the final resolved state and the convergence record.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolutionOutcome {
    pub document: LayoutDocument,
    pub context: FlowContext,
    pub state: ResolutionState,
    pub convergence: ConvergenceRecord,
}

impl ResolutionOutcome {
    /// Whether the final state is a fixed point (a stable state).
    pub fn is_stable(&self) -> bool {
        self.convergence.converged
    }

    /// Resolved page number for `target_id` in the final pass.
    pub fn target_page(&self, target_id: &str) -> Option<u32> {
        self.context.target_page(target_id)
    }

    /// Diagnostics produced by the final layout pass.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.document.diagnostics
    }
}

/// Runs `pass` repeatedly until two consecutive passes yield the same
/// [`ResolutionState`], or `max_passes` layout passes have run.
///
/// `pass` receives the previous pass's resolved state (default/empty on
/// the first pass) and the 1-based pass number, and returns the laid-out
/// document plus its [`FlowContext`]. The returned document is the final
/// pass's output; when the loop fails to converge, an `ARO-ENGINE-004`
/// diagnostic is appended to `document.diagnostics`.
pub fn resolve_layout<F>(
    max_passes: u32,
    initial: ResolutionState,
    mut pass: F,
) -> Result<ResolutionOutcome>
where
    F: FnMut(&ResolutionState, u32) -> Result<(LayoutDocument, FlowContext)>,
{
    let max_passes = max_passes.max(1);
    let mut input = initial;
    let mut previous: Option<ResolutionState> = None;
    let mut page_counts = Vec::new();
    let mut last: Option<(LayoutDocument, FlowContext, ResolutionState)> = None;
    let mut converged = false;
    let mut passes = 0;
    for pass_index in 1..=max_passes {
        passes = pass_index;
        let (document, context) = pass(&input, pass_index)?;
        let state = ResolutionState::from_context(&context);
        page_counts.push(
            context
                .page_count
                .unwrap_or_else(|| u32::try_from(document.pages.len()).unwrap_or(u32::MAX)),
        );
        let stable = previous.as_ref().is_some_and(|prev| prev == &state);
        previous = Some(state.clone());
        input = state.clone();
        last = Some((document, context, state));
        if stable {
            converged = true;
            break;
        }
    }
    let Some((mut document, context, state)) = last else {
        return Err(ModelError::Validation(
            "multi-pass resolver ran no layout passes".to_string(),
        ));
    };
    let convergence = ConvergenceRecord {
        converged,
        passes,
        max_passes,
        page_counts,
    };
    if !converged {
        append_non_convergence_diagnostic(&mut document, &convergence)?;
    }
    Ok(ResolutionOutcome {
        document,
        context,
        state,
        convergence,
    })
}

fn append_non_convergence_diagnostic(
    document: &mut LayoutDocument,
    record: &ConvergenceRecord,
) -> Result<()> {
    let mut extra = serde_json::Map::new();
    extra.insert("passes".to_string(), serde_json::Value::from(record.passes));
    extra.insert(
        "max_passes".to_string(),
        serde_json::Value::from(record.max_passes),
    );
    extra.insert(
        "page_counts".to_string(),
        serde_json::Value::Array(
            record
                .page_counts
                .iter()
                .map(|count| serde_json::Value::from(*count))
                .collect(),
        ),
    );
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Engine),
        page: None,
        extra,
        ..DiagnosticSourceObject::default()
    });
    let message = format!(
        "multi-pass resolution did not converge after {} pass(es) (limit {})",
        record.passes, record.max_passes
    );
    let diagnostic =
        Diagnostic::new("ARO-ENGINE-004", Severity::Error, message)?.with_source(source);
    document.diagnostics.push(diagnostic);
    Ok(())
}

/// Evaluates `generated.string_set` against the laid-out heading entries
/// and returns the active string values per page (`page index -> name ->
/// value`).
///
/// Supported selectors (matched against heading entries): `heading` /
/// `headings` for any heading, `h1`..`h6` and `heading_1`..`heading_6`
/// (also `heading-1`..`heading-6`) for a heading level. Optional page
/// pseudo-classes (`:first`, `:left` = even page, `:right` = odd page,
/// `:nth(n)` = page `n`) filter by the matched heading's page number;
/// other selector names match nothing. The value is the true `value` when
/// given (with `content()` / `content` meaning the heading text),
/// otherwise the heading's `"number title"` text. A value takes effect on
/// the matched heading's page and carries forward to later pages until
/// replaced (last match on a page wins).
pub fn resolve_page_strings(
    generated: Option<&Generated>,
    headings: &[HeadingEntry],
    page_count: usize,
) -> Vec<BTreeMap<String, String>> {
    let mut pages = vec![BTreeMap::new(); page_count];
    let Some(specs) = generated.and_then(|spec| spec.string_set.as_deref()) else {
        return pages;
    };
    if specs.is_empty() {
        return pages;
    }
    let mut current: BTreeMap<String, String> = BTreeMap::new();
    for (index, entry) in pages.iter_mut().enumerate() {
        let page_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        for heading in headings
            .iter()
            .filter(|heading| heading.page_number == page_number)
        {
            for spec in specs {
                if selector_matches_heading(&spec.selector, heading) {
                    current.insert(spec.name.clone(), string_set_value(spec, heading));
                }
            }
        }
        *entry = current.clone();
    }
    pages
}

fn selector_matches_heading(selector: &Selector, heading: &HeadingEntry) -> bool {
    selector
        .items
        .iter()
        .any(|item| selector_item_matches_heading(item, heading))
}

fn selector_item_matches_heading(item: &SelectorItem, heading: &HeadingEntry) -> bool {
    selector_name_matches_heading(&item.name, heading.level)
        && item
            .pseudos
            .iter()
            .all(|pseudo| page_pseudo_matches(pseudo, heading.page_number))
}

fn selector_name_matches_heading(name: &str, level: u32) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "heading" | "headings" => true,
        "h1" | "heading_1" | "heading-1" => level == 1,
        "h2" | "heading_2" | "heading-2" => level == 2,
        "h3" | "heading_3" | "heading-3" => level == 3,
        "h4" | "heading_4" | "heading-4" => level == 4,
        "h5" | "heading_5" | "heading-5" => level == 5,
        "h6" | "heading_6" | "heading-6" => level == 6,
        _ => false,
    }
}

fn page_pseudo_matches(pseudo: &PagePseudo, page_number: u32) -> bool {
    match pseudo {
        PagePseudo::First => page_number == 1,
        PagePseudo::Left => page_number.is_multiple_of(2),
        PagePseudo::Right => !page_number.is_multiple_of(2),
        // Blankness is a page-content property, not derivable from the page
        // number alone; heading selectors never match a blank page.
        PagePseudo::Blank => false,
        PagePseudo::Nth(n) => page_number == *n,
    }
}

fn string_set_value(spec: &StringSetSpec, heading: &HeadingEntry) -> String {
    match spec.value.as_deref() {
        Some(value) if !value.is_empty() && value != "content()" && value != "content" => {
            value.to_string()
        }
        _ => match &heading.number {
            Some(number) => format!("{number} {}", heading.title),
            None => heading.title.clone(),
        },
    }
}

/// Resolves named `generated.targets` against heading entries: each
/// target name maps to the page of the first heading matched by its
/// selector (same selector support as [`resolve_page_strings`]).
pub fn resolve_named_targets(
    generated: Option<&Generated>,
    headings: &[HeadingEntry],
) -> BTreeMap<String, u32> {
    let mut targets = BTreeMap::new();
    let Some(specs) = generated.and_then(|spec| spec.targets.as_deref()) else {
        return targets;
    };
    for spec in specs {
        if let Some(heading) = headings
            .iter()
            .find(|heading| selector_matches_heading(&spec.selector, heading))
        {
            targets.insert(spec.name.clone(), heading.page_number);
        }
    }
    targets
}

/// Applies the compiled CSS `bookmark-level` / `bookmark-label`
/// declarations (`generated.bookmarks`) to the recorded heading entries.
///
/// A bookmark spec matches a heading through the same selector rules as
/// [`resolve_page_strings`] (first matching spec wins). A spec with a
/// `level` overrides the heading's outline level; a literal `label`
/// replaces the outline title (the `content()` / `content` keywords keep
/// the heading text); a spec without a level (`bookmark-level: none`)
/// removes the heading from the outline. Headings no spec matches keep
/// their recorded level and title.
pub fn apply_bookmarks(
    generated: Option<&Generated>,
    headings: &[HeadingEntry],
) -> Vec<HeadingEntry> {
    let Some(specs) = generated.and_then(|spec| spec.bookmarks.as_deref()) else {
        return headings.to_vec();
    };
    if specs.is_empty() {
        return headings.to_vec();
    }
    let mut bookmarks = Vec::with_capacity(headings.len());
    for heading in headings {
        let Some(spec) = specs
            .iter()
            .find(|spec| selector_matches_heading(&spec.selector, heading))
        else {
            bookmarks.push(heading.clone());
            continue;
        };
        let Some(level) = spec.level else {
            continue;
        };
        let mut adjusted = heading.clone();
        adjusted.level = level;
        if let Some(label) = spec.label.as_deref() {
            let label = label.trim();
            if !label.is_empty() && label != "content()" && label != "content" {
                adjusted.title = label.to_string();
                adjusted.number = None;
            }
        }
        bookmarks.push(adjusted);
    }
    bookmarks
}

/// Resolves `generated.counters` per page (`page index -> name ->
/// formatted value`).
///
/// The `page` counter increments from `initial` (default `1`) with the
/// page number, the built-in `pages` counter formats to the document page
/// count, and every other declared counter holds its `initial` (default
/// `0`) value. For a heading-aware resolution that also applies the
/// compiled `counter-increment` operators, see
/// [`resolve_page_counters_with_headings`].
/// Styles: `decimal` (default), `decimal-leading-zero`, `lower-roman`,
/// `upper-roman`, `lower-alpha`/`lower-latin`,
/// `upper-alpha`/`upper-latin`, and `chinese`/`cjk` (Chinese numerals:
/// 一, 二, 三, …, 十, …).
pub fn resolve_page_counters(
    generated: Option<&Generated>,
    page_count: usize,
) -> Vec<BTreeMap<String, String>> {
    resolve_page_counters_with_headings(generated, &[], page_count)
}

/// Like [`resolve_page_counters`], also applying the compiled
/// `counter-increment` operators (`generated.extra["counter_increments"]`).
///
/// Each compiled entry carries the counter name, its increment and
/// (optionally) the selector role that increments it. Headings are walked
/// in document order; a counter is incremented for every heading on the
/// page whose level matches the selector role (same selector support as
/// [`resolve_page_strings`]), and each page records the value reached after
/// that page's headings.
pub fn resolve_page_counters_with_headings(
    generated: Option<&Generated>,
    headings: &[HeadingEntry],
    page_count: usize,
) -> Vec<BTreeMap<String, String>> {
    let mut pages = vec![BTreeMap::new(); page_count];
    let Some(generated) = generated else {
        return pages;
    };
    let Some(specs) = generated.counters.as_deref() else {
        return pages;
    };
    if specs.is_empty() {
        return pages;
    }
    let increments = counter_increments(generated);
    let mut running: BTreeMap<String, i64> = specs
        .iter()
        .filter(|spec| spec.name != "page" && spec.name != "pages")
        .map(|spec| (spec.name.clone(), spec.initial.unwrap_or(0)))
        .collect();
    for (index, entry) in pages.iter_mut().enumerate() {
        let page_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        for heading in headings
            .iter()
            .filter(|heading| heading.page_number == page_number)
        {
            for increment in &increments {
                if increment.matches_heading(heading) {
                    *running.entry(increment.name.clone()).or_insert(0) += increment.amount;
                }
            }
        }
        for spec in specs {
            let value = match spec.name.as_str() {
                "page" => spec.initial.unwrap_or(1) + i64::from(page_number) - 1,
                "pages" => i64::try_from(page_count).unwrap_or(0),
                _ => *running
                    .get(&spec.name)
                    .unwrap_or(&spec.initial.unwrap_or(0)),
            };
            entry.insert(
                spec.name.clone(),
                format_counter(value, spec.style.as_deref()),
            );
        }
    }
    pages
}

/// One compiled `counter-increment: <name> <amount>` operator.
struct CounterIncrement {
    name: String,
    amount: i64,
    selector: Option<String>,
}

impl CounterIncrement {
    fn matches_heading(&self, heading: &HeadingEntry) -> bool {
        match &self.selector {
            Some(selector) => selector_name_matches_heading(selector, heading.level),
            None => true,
        }
    }
}

fn counter_increments(generated: &Generated) -> Vec<CounterIncrement> {
    let Some(serde_json::Value::Array(entries)) = generated.extra.get("counter_increments") else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| {
            let object = entry.as_object()?;
            let name = object.get("name")?.as_str()?.to_string();
            let amount = object
                .get("increment")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(1);
            let selector = object
                .get("selector")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            Some(CounterIncrement {
                name,
                amount,
                selector,
            })
        })
        .collect()
}

/// Formats a counter value in a CSS counter style.
pub fn format_counter(value: i64, style: Option<&str>) -> String {
    let style = style.unwrap_or("decimal").to_ascii_lowercase();
    match style.as_str() {
        "lower-roman" => roman(value)
            .map(|text| text.to_ascii_lowercase())
            .unwrap_or_else(|| value.to_string()),
        "upper-roman" => roman(value).unwrap_or_else(|| value.to_string()),
        "lower-alpha" | "lower-latin" => alphabetic(value)
            .map(|text| text.to_ascii_lowercase())
            .unwrap_or_else(|| value.to_string()),
        "upper-alpha" | "upper-latin" => alphabetic(value).unwrap_or_else(|| value.to_string()),
        "decimal-leading-zero" => format!("{value:02}"),
        "chinese" | "cjk" | "lower-chinese" | "upper-chinese" => u32::try_from(value)
            .map(crate::numerals::chinese_numeral)
            .unwrap_or_else(|_| value.to_string()),
        _ => value.to_string(),
    }
}

fn roman(mut value: i64) -> Option<String> {
    if !(1..=3999).contains(&value) {
        return None;
    }
    const TABLE: &[(i64, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(amount, symbol) in TABLE {
        while value >= amount {
            out.push_str(symbol);
            value -= amount;
        }
    }
    Some(out)
}

fn alphabetic(mut value: i64) -> Option<String> {
    if value <= 0 {
        return None;
    }
    let mut bytes = Vec::new();
    while value > 0 {
        value -= 1;
        bytes.push(b'a' + u8::try_from(value % 26).ok()?);
        value /= 26;
    }
    bytes.reverse();
    String::from_utf8(bytes).ok()
}
