//! WCAG 2.2 1.4.3 contrast auditing over PPS pages.
//!
//! Machine-checkable contrast ratios are separated from the manual /
//! screen-reader checks that cannot be decided from colour data.

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::pps::{Op, PagePresentation};

/// Minimum contrast ratio for normal text (WCAG 2.2 1.4.3).
pub const NORMAL_REQUIRED: f64 = 4.5;
/// Minimum contrast ratio for large text (18pt, or 14pt bold).
pub const LARGE_REQUIRED: f64 = 3.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContrastResult {
    pub page: u32,
    pub element_id: String,
    pub foreground: String,
    pub background: String,
    pub ratio: f64,
    pub font_size: f64,
    pub large_text: bool,
    pub required: f64,
    pub passed: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineCheck {
    pub id: String,
    pub category: String,
    pub passed: bool,
    pub message: String,
    pub total: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManualCheck {
    pub id: String,
    pub category: String,
    pub description: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContrastReport {
    pub pages: usize,
    pub passed: bool,
    pub results: Vec<ContrastResult>,
    pub machine_checks: Vec<MachineCheck>,
    pub manual_checks: Vec<ManualCheck>,
}

/// Computes relative luminance for a CSS/XSL colour string.
pub fn relative_luminance(color: &str) -> Option<f64> {
    let parsed = Color::parse(color).unwrap_or_default();
    Some(luminance(parsed.red, parsed.green, parsed.blue))
}

fn luminance(red: f64, green: f64, blue: f64) -> f64 {
    let channel = |value: f64| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue)
}

/// WCAG contrast ratio between a foreground and background colour.
pub fn contrast_ratio(foreground: &str, background: &str) -> Option<f64> {
    let fg = Color::parse(foreground)?;
    let bg = Color::parse(background)?;
    let fg_l = luminance(fg.red, fg.green, fg.blue);
    let bg_l = luminance(bg.red, bg.green, bg.blue);
    let light = fg_l.max(bg_l);
    let dark = fg_l.min(bg_l);
    Some((light + 0.05) / (dark + 0.05))
}

fn large_text(font_size: f64, bold: bool) -> bool {
    font_size >= 18.0 || (bold && font_size >= 14.0)
}

fn evaluate(
    page: u32,
    element_id: String,
    foreground: &str,
    background: &str,
    font_size: f64,
    bold: bool,
) -> ContrastResult {
    let ratio = contrast_ratio(foreground, background).unwrap_or(0.0);
    let large = large_text(font_size, bold);
    let required = if large {
        LARGE_REQUIRED
    } else {
        NORMAL_REQUIRED
    };
    let passed = ratio + 1e-9 >= required;
    let message = if passed {
        format!("contrast {ratio:.2}:1 (required {required:.2}:1)")
    } else {
        format!("contrast {ratio:.2}:1 below WCAG 2.2 1.4.3 ({required:.2}:1 required)")
    };
    ContrastResult {
        page,
        element_id,
        foreground: foreground.to_string(),
        background: background.to_string(),
        ratio,
        font_size,
        large_text: large,
        required,
        passed,
        message,
    }
}

/// Audits the text runs of every PPS page against `background`.
pub fn audit(pages: &[PagePresentation], background: &str) -> ContrastReport {
    let mut results = Vec::new();
    for page in pages {
        let mut index = 0usize;
        for op in &page.ops {
            if let Op::GlyphText { run } = op {
                let style = run.style.clone().unwrap_or_default();
                let foreground = style.color.clone().unwrap_or_else(|| "black".to_string());
                let page_background = style
                    .background_color
                    .clone()
                    .unwrap_or_else(|| background.to_string());
                let size = run.size.unwrap_or(12.0);
                let bold = matches!(
                    style.font_weight,
                    Some(crate::common::FontWeight::Number(weight)) if weight >= 700.0
                ) || matches!(
                    style.font_weight,
                    Some(crate::common::FontWeight::Name(ref name))
                        if name.eq_ignore_ascii_case("bold")
                );
                let id = run
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("pg{}-run-{index}", page.page.number));
                results.push(evaluate(
                    page.page.number,
                    id,
                    &foreground,
                    &page_background,
                    size,
                    bold,
                ));
                index += 1;
            }
        }
    }
    let failed = results.iter().filter(|result| !result.passed).count();
    let report = ContrastReport {
        pages: pages.len(),
        passed: failed == 0,
        results,
        machine_checks: vec![MachineCheck {
            id: "wcag-1.4.3-contrast".to_string(),
            category: "machine".to_string(),
            passed: failed == 0,
            message: if failed == 0 {
                "all text runs meet WCAG 2.2 1.4.3".to_string()
            } else {
                format!("{failed} text run(s) below WCAG 2.2 1.4.3")
            },
            total: 0,
            failed,
        }],
        manual_checks: vec![
            ManualCheck {
                id: "wcag-1.1.1-non-text-content".to_string(),
                category: "manual".to_string(),
                description: "Verify alt text is meaningful for every figure and image."
                    .to_string(),
                status: "manual".to_string(),
            },
            ManualCheck {
                id: "wcag-1.3.1-info-and-relationships".to_string(),
                category: "manual".to_string(),
                description: "Verify structure tree reading order with a screen reader."
                    .to_string(),
                status: "manual".to_string(),
            },
            ManualCheck {
                id: "pdfua2-reading-order".to_string(),
                category: "manual".to_string(),
                description:
                    "Verify PDF/UA-2 tags, form labels and ActualText with assistive technology."
                        .to_string(),
                status: "manual".to_string(),
            },
        ],
    };
    ContrastReport {
        machine_checks: report
            .machine_checks
            .into_iter()
            .map(|mut check| {
                check.total = report.results.len();
                check
            })
            .collect(),
        ..report
    }
}
