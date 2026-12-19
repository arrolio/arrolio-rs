//! MathML inline-run extraction (mirroring Ruby
//! `Arrolio::MathML::InlineRunExtractor`).
//!
//! Walks a parsed MathML tree and emits [`InlineRun`] values, applying
//! `baseline_shift` and `font_size_scale` to match the math layout
//! semantics of each presentation element:
//!
//! - `<mi>`: italic math run (`math_identifier`)
//! - `<mn>`, `<mo>`, `<mtext>`, `<ms>`: regular math run (parent style)
//! - `<msub>`, `<msup>`, `<msubsup>`, `<munder>`, `<mover>`, `<munderover>`:
//!   base + shifted, scaled script runs
//! - `<mfrac>`: numerator + `/` + denominator
//! - `<mrow>`, `<mstyle>`, `<math>` and unknown elements: transparent
//!
//! XML parsing rides libleptris through the `leptris` crate's DOM face.

use leptris::{Document, Element};

/// Vertical baseline shift of an inline run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BaselineShift {
    /// Normal baseline (Ruby `BASELINE_NORMAL` = `nil`).
    Normal,
    /// Subscript baseline (Ruby `BASELINE_SUB` = `:sub`).
    Sub,
    /// Superscript baseline (Ruby `BASELINE_SUP` = `:sup`).
    Sup,
}

/// A single inline run of text.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineRun {
    pub text: String,
    pub style_id: String,
    pub href: Option<String>,
    pub baseline_shift: BaselineShift,
    pub font_size_scale: f64,
}

impl InlineRun {
    /// Create a run with default `href` (`None`), normal baseline and scale `1.0`.
    pub fn new(text: impl Into<String>, style_id: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style_id: style_id.into(),
            href: None,
            baseline_shift: BaselineShift::Normal,
            font_size_scale: 1.0,
        }
    }

    /// Whether this run is shifted to the subscript baseline.
    pub fn subscript(&self) -> bool {
        self.baseline_shift == BaselineShift::Sub
    }

    /// Whether this run is shifted to the superscript baseline.
    pub fn superscript(&self) -> bool {
        self.baseline_shift == BaselineShift::Sup
    }
}

/// Scale factor applied to sub/superscript runs (Ruby `sub_sup_scale`).
pub const SUB_SUP_SCALE: f64 = 0.7;

/// Scale `current_scale` by [`SUB_SUP_SCALE`], rounded to 4 decimals
/// (mirroring Ruby `(current_scale * 0.7).round(4)`).
fn reduce_scale(current_scale: f64) -> f64 {
    let scaled = current_scale * SUB_SUP_SCALE;
    (scaled * 10_000.0).round() / 10_000.0
}

/// Extracts [`InlineRun`]s from MathML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRunExtractor {
    pub base_style: String,
}

impl Default for InlineRunExtractor {
    fn default() -> Self {
        Self::new("math")
    }
}

impl InlineRunExtractor {
    /// Build an extractor whose non-identifier runs carry `base_style`.
    pub fn new(base_style: impl Into<String>) -> Self {
        Self {
            base_style: base_style.into(),
        }
    }

    /// Parse `xml` as MathML and extract the runs. Returns an empty `Vec`
    /// when the input is empty or cannot be parsed.
    pub fn extract_from_xml(&self, xml: &str) -> Vec<InlineRun> {
        extract_from_xml(xml, &self.base_style)
    }

    fn walk(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
    ) {
        match local_name(element) {
            "mi" => self.emit_text(element, runs, baseline, scale, "math_identifier"),
            "mn" | "mo" | "mtext" | "ms" => {
                self.emit_text(element, runs, baseline, scale, style_id)
            }
            "msub" | "munder" => {
                self.walk_script(element, runs, baseline, scale, style_id, BaselineShift::Sub)
            }
            "msup" | "mover" => {
                self.walk_script(element, runs, baseline, scale, style_id, BaselineShift::Sup)
            }
            "msubsup" | "munderover" => self.walk_subsup(element, runs, baseline, scale, style_id),
            "mfrac" => self.walk_fraction(element, runs, baseline, scale, style_id),
            // mrow, mstyle, math, semantics, menclose, mphantom, mpadded,
            // merror and unknown elements walk child elements transparently.
            _ => self.walk_children(element, runs, baseline, scale, style_id),
        }
    }

    fn walk_children(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
    ) {
        for child in element.children() {
            self.walk(&child, runs, baseline, scale, style_id);
        }
    }

    fn emit_text(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
    ) {
        let Some(text) = element.text() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        runs.push(InlineRun {
            text: text.to_string(),
            style_id: style_id.to_string(),
            href: None,
            baseline_shift: baseline,
            font_size_scale: scale,
        });
    }

    /// For `<msub>`/`<msup>`/`<munder>`/`<mover>`: the first child element is
    /// the base (walked at the current baseline/scale); the second is the
    /// script (walked at `script_baseline` and reduced scale).
    fn walk_script(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
        script_baseline: BaselineShift,
    ) {
        let children: Vec<Element<'_>> = element.children().collect();
        if let Some(base) = children.first() {
            self.walk(base, runs, baseline, scale, style_id);
        }
        if let Some(script) = children.get(1) {
            self.walk(script, runs, script_baseline, reduce_scale(scale), style_id);
        }
    }

    /// For `<msubsup>`/`<munderover>`: base + sub + sup.
    fn walk_subsup(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
    ) {
        let children: Vec<Element<'_>> = element.children().collect();
        if let Some(base) = children.first() {
            self.walk(base, runs, baseline, scale, style_id);
        }
        if let Some(sub) = children.get(1) {
            self.walk(sub, runs, BaselineShift::Sub, reduce_scale(scale), style_id);
        }
        if let Some(sup) = children.get(2) {
            self.walk(sup, runs, BaselineShift::Sup, reduce_scale(scale), style_id);
        }
    }

    /// For `<mfrac>`: numerator at superscript baseline + reduced scale, then
    /// `/` at the current baseline/scale, then denominator at subscript
    /// baseline + reduced scale.
    fn walk_fraction(
        &self,
        element: &Element<'_>,
        runs: &mut Vec<InlineRun>,
        baseline: BaselineShift,
        scale: f64,
        style_id: &str,
    ) {
        let children: Vec<Element<'_>> = element.children().collect();
        let child_scale = reduce_scale(scale);
        if let Some(numerator) = children.first() {
            self.walk(numerator, runs, BaselineShift::Sup, child_scale, style_id);
        }
        runs.push(InlineRun {
            text: "/".to_string(),
            style_id: style_id.to_string(),
            href: None,
            baseline_shift: baseline,
            font_size_scale: scale,
        });
        if let Some(denominator) = children.get(1) {
            self.walk(denominator, runs, BaselineShift::Sub, child_scale, style_id);
        }
    }
}

/// Local element name (namespace prefixes stripped, if any).
fn local_name<'doc>(element: &Element<'doc>) -> &'doc str {
    match element.name().rsplit_once(':') {
        Some((_, local)) => local,
        None => element.name(),
    }
}

/// Parse `xml` as MathML and extract the runs with `base_style` for
/// non-identifier runs. Returns an empty `Vec` if parsing fails (mirroring
/// Ruby `InlineRunExtractor.extract_from_xml`, which never raises).
pub fn extract_from_xml(xml: &str, base_style: &str) -> Vec<InlineRun> {
    if xml.is_empty() {
        return Vec::new();
    }
    let Ok(document) = Document::parse(xml.as_bytes()) else {
        return Vec::new();
    };
    let Some(root) = document.root() else {
        return Vec::new();
    };
    let extractor = InlineRunExtractor::new(base_style);
    let mut runs = Vec::new();
    extractor.walk(&root, &mut runs, BaselineShift::Normal, 1.0, base_style);
    runs
}
