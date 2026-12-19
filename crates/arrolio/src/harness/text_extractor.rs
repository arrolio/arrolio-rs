//! PDF text extraction via poppler's `pdftotext`, mirroring Ruby
//! `Arrolio::Harness::TextExtractor`.
//!
//! Extraction degrades safely to empty results when `pdftotext` is not
//! installed or fails.

use std::process::Command;

/// Whether `pdftotext` (poppler) is available on `PATH`.
pub fn pdftotext_available() -> bool {
    super::tool_on_path("pdftotext")
}

/// Extracts text from PDF files for diff/matching, one string per page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextExtractor {
    path: String,
}

impl TextExtractor {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether `pdftotext` (poppler) is available on `PATH`.
    pub fn pdftotext_available() -> bool {
        pdftotext_available()
    }

    /// Returns one string per page, using raw mode by default and
    /// `pdftotext -layout` when `layout` is true. Returns an empty vector
    /// when the tool is unavailable, the command fails, or the file cannot
    /// be read.
    pub fn pages(&self, layout: bool) -> Vec<String> {
        if !pdftotext_available() {
            return Vec::new();
        }
        let mut command = Command::new("pdftotext");
        if layout {
            command.arg("-layout");
        }
        command.arg("-q").arg(&self.path).arg("-");
        let Ok(output) = command.output() else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Self::split_by_page(&text)
    }

    /// All text as a single string with pages joined by form-feed `\x0c`.
    pub fn full_text(&self, layout: bool) -> String {
        self.pages(layout).join("\u{000C}")
    }

    /// Word count across all pages (raw layout mode).
    pub fn word_count(&self) -> usize {
        self.pages(false)
            .iter()
            .map(|page| page.split_whitespace().count())
            .sum()
    }

    /// Splits `pdftotext` output into pages on form-feed characters,
    /// dropping a trailing empty page produced by a trailing form-feed
    /// (matching Ruby `TextExtractor#split_by_page`).
    pub fn split_by_page(text: &str) -> Vec<String> {
        if !text.contains('\u{000C}') {
            return vec![text.to_string()];
        }
        let mut pages: Vec<String> = text.split('\u{000C}').map(str::to_string).collect();
        if pages.len() > 1 && pages.last().is_some_and(|page| page.trim().is_empty()) {
            pages.pop();
        }
        pages
    }
}
