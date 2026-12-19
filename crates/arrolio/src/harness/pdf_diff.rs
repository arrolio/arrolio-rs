//! Page-by-page PDF text comparison, mirroring Ruby
//! `Arrolio::Harness::PdfDiff`.
//!
//! Extracts text from both PDFs via `pdftotext`, then scores each page's
//! paragraph matches. The Ruby fallback to `Pdfrb::Task::ExtractText` has
//! no Rust equivalent; when `pdftotext` is unavailable the page lists are
//! empty and the comparison is an empty result.

use std::process::Command;

use super::text_diff;
use super::text_extractor::pdftotext_available;

/// Overall result of comparing two PDFs.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfDiffResult {
    pub ours_pages: usize,
    pub theirs_pages: usize,
    pub page_count_delta: i64,
    pub per_page: Vec<PageResult>,
    pub overall_similarity: f64,
}

/// Per-page comparison result.
#[derive(Debug, Clone, PartialEq)]
pub struct PageResult {
    pub number: usize,
    pub ours_text: String,
    pub theirs_text: String,
    pub similarity: f64,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
}

/// Compares two PDFs page by page on extracted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfDiff {
    ours_path: String,
    theirs_path: String,
}

impl PdfDiff {
    pub fn new(ours_path: impl Into<String>, theirs_path: impl Into<String>) -> Self {
        Self {
            ours_path: ours_path.into(),
            theirs_path: theirs_path.into(),
        }
    }

    pub fn ours_path(&self) -> &str {
        &self.ours_path
    }

    pub fn theirs_path(&self) -> &str {
        &self.theirs_path
    }

    /// Compares every page of both PDFs, computing per-page paragraph
    /// matches, missing/extra paragraphs and overall similarity.
    pub fn call(&self) -> PdfDiffResult {
        let ours = self.pages_of(&self.ours_path);
        let theirs = self.pages_of(&self.theirs_path);
        let mut per_page = Vec::new();
        let max_len = ours.len().max(theirs.len());
        for index in 0..max_len {
            let number = index + 1;
            let ours_text = ours.get(index).cloned().unwrap_or_default();
            let theirs_text = theirs.get(index).cloned().unwrap_or_default();
            let matches = text_diff::match_paragraphs(&ours_text, &theirs_text);
            let similarity = if ours_text.is_empty() && theirs_text.is_empty() {
                1.0
            } else if ours_text.is_empty() || theirs_text.is_empty() {
                0.0
            } else {
                let total: f64 = matches.iter().map(|entry| entry.similarity).sum();
                total / matches.len().max(1) as f64
            };
            let missing: Vec<String> = matches
                .iter()
                .filter(|entry| entry.theirs.is_none())
                .map(|entry| entry.ours.clone())
                .collect();
            let extra: Vec<String> = text_diff::paragraphs(&theirs_text)
                .into_iter()
                .filter(|paragraph| {
                    !matches
                        .iter()
                        .any(|entry| entry.theirs.as_deref() == Some(paragraph.as_str()))
                })
                .collect();
            per_page.push(PageResult {
                number,
                ours_text,
                theirs_text,
                similarity,
                missing,
                extra,
            });
        }
        let overall = if per_page.is_empty() {
            0.0
        } else {
            let total: f64 = per_page.iter().map(|page| page.similarity).sum();
            total / per_page.len() as f64
        };
        PdfDiffResult {
            ours_pages: ours.len(),
            theirs_pages: theirs.len(),
            page_count_delta: ours.len() as i64 - theirs.len() as i64,
            per_page,
            overall_similarity: overall,
        }
    }

    /// Human-readable diff report (first 3 missing/extra paragraphs per
    /// page below 95% similarity).
    pub fn report(&self) -> String {
        self.report_with_limit(3)
    }

    /// Human-readable diff report with a custom per-page missing/extra
    /// paragraph limit.
    pub fn report_with_limit(&self, max_per_page: usize) -> String {
        let result = self.call();
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "ours: {} pages, theirs: {} pages (delta {:+})",
            result.ours_pages, result.theirs_pages, result.page_count_delta
        ));
        lines.push(format!(
            "overall similarity: {:.1}%",
            result.overall_similarity * 100.0
        ));
        lines.push(String::new());
        for page in &result.per_page {
            lines.push(format!(
                "Page {}: similarity {:.1}%  (missing {}, extra {})",
                page.number,
                page.similarity * 100.0,
                page.missing.len(),
                page.extra.len()
            ));
            if page.similarity >= 0.95 {
                continue;
            }
            for text in page.missing.iter().take(max_per_page) {
                lines.push(format!("  MISSING: {}", truncate(text, 100)));
            }
            for text in page.extra.iter().take(max_per_page) {
                lines.push(format!("  EXTRA:   {}", truncate(text, 100)));
            }
        }
        let mut report = lines.join("\n");
        report.push('\n');
        report
    }

    fn pages_of(&self, path: &str) -> Vec<String> {
        if pdftotext_available() {
            pages_via_pdftotext(path)
        } else {
            Vec::new()
        }
    }
}

/// Extracts pages via `pdftotext -enc UTF-8 <path> -`, splitting on
/// form-feed and dropping trailing empty pages like Ruby's default
/// `String#split("\f")`.
pub fn pages_via_pdftotext(path: &str) -> Vec<String> {
    let Ok(output) = Command::new("pdftotext")
        .args(["-enc", "UTF-8", path, "-"])
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut pages: Vec<String> = text.split('\u{000C}').map(str::to_string).collect();
    while pages.last().is_some_and(|page| page.is_empty()) {
        pages.pop();
    }
    pages
}

fn truncate(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max {
        let prefix: String = collapsed.chars().take(max).collect();
        format!("{prefix}\u{2026}")
    } else {
        collapsed
    }
}
