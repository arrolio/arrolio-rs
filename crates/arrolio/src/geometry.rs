//! Resolved page geometry: page masters compiled to concrete rectangles in
//! points (PDF-style bottom-left user space), mirroring the Ruby
//! `Arrolio::LayoutSpec::PageTemplate` computation.

use std::collections::BTreeMap;

use crate::common::{Length, LengthUnit, Rect};
use crate::error::{ModelError, Result};
use crate::layoutspec::{
    ColumnRule, Columns, LayoutSpec, Margins, PageMaster, PageSize, PageSizeName, RegionSide,
};

const MM_TO_PT: f64 = 2.83464567;
const CM_TO_PT: f64 = 28.3464567;
const IN_TO_PT: f64 = 72.0;
const PC_TO_PT: f64 = 12.0;
const DEFAULT_MARGIN: f64 = 72.0;
const LETTER: (f64, f64) = (612.0, 792.0);
/// Gap between body columns when `column-count` is declared without
/// `column-gap`: CSS `column-gap: normal` is one em of the default font
/// size (12pt).
const DEFAULT_COLUMN_GAP: f64 = 12.0;

#[derive(Debug, Clone, PartialEq)]
pub struct MarginsGeometry {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RegionExtents {
    pub before: f64,
    pub after: f64,
    pub start: f64,
    pub end: f64,
}

/// A page master with every length resolved to points and every standard
/// region rect computed (bottom-left origin, `y` grows upward).
#[derive(Debug, Clone, PartialEq)]
pub struct PageGeometry {
    pub page_master: String,
    pub media_box: Rect,
    pub margins: MarginsGeometry,
    pub region_extents: RegionExtents,
    pub regions: BTreeMap<String, Rect>,
    /// Multi-column division of the body region, when the page master
    /// declares `column-count` greater than one. `None` means single-column
    /// body flow.
    pub columns: Option<ColumnGeometry>,
}

/// Resolved multi-column body geometry: the body is divided into `count`
/// equal columns of `width` points separated by `gap` points (per
/// `ColumnSet`). `rule` carries the CSS `column-rule-*` declaration the
/// engine draws in the gaps between columns, when present.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnGeometry {
    pub count: u32,
    pub gap: f64,
    pub width: f64,
    pub rule: Option<ColumnRule>,
}

/// Resolves `PageMaster::columns` against the body width: `count` columns
/// divided as `(body width - gaps) / count`. Returns `None` for a
/// single-column declaration or when the gaps leave no usable column
/// width. `column-width` does not participate in the division — the body
/// is split equally among the declared `count` columns.
fn column_geometry(columns: &Columns, body_width: f64) -> Option<ColumnGeometry> {
    if columns.count < 2 || body_width <= 0.0 {
        return None;
    }
    let gap = columns
        .gap
        .as_ref()
        .and_then(length_to_pt)
        .filter(|gap| gap.is_finite() && *gap >= 0.0)
        .unwrap_or(DEFAULT_COLUMN_GAP);
    let width = (body_width - gap * f64::from(columns.count - 1)) / f64::from(columns.count);
    if width.is_nan() || width <= 0.0 {
        return None;
    }
    Some(ColumnGeometry {
        count: columns.count,
        gap,
        width,
        rule: columns.rule.clone(),
    })
}

impl PageGeometry {
    pub fn region(&self, name: &str) -> Option<&Rect> {
        self.regions.get(name)
    }

    pub fn body(&self) -> Option<&Rect> {
        self.regions.get("body")
    }
}

/// Converts an absolute layout length to points; relative units
/// (`em`, `rem`, `%`) return `None`.
pub fn length_to_pt(length: &Length) -> Option<f64> {
    match length {
        Length::Integer(value) => Some(*value as f64),
        Length::Float(value) => Some(*value),
        Length::WithUnit { value, unit } => match unit {
            LengthUnit::Pt => Some(*value),
            LengthUnit::Mm => Some(*value * MM_TO_PT),
            LengthUnit::Cm => Some(*value * CM_TO_PT),
            LengthUnit::In => Some(*value * IN_TO_PT),
            LengthUnit::Pc => Some(*value * PC_TO_PT),
            LengthUnit::Em | LengthUnit::Rem | LengthUnit::Percent => None,
        },
    }
}

/// Resolves a page size to `(width, height)` points.
pub fn page_size_pt(size: &PageSize) -> (f64, f64) {
    match size {
        PageSize::Named(name) => match name {
            PageSizeName::A3 => (297.0 * MM_TO_PT, 420.0 * MM_TO_PT),
            PageSizeName::A4 => (595.276, 841.89),
            PageSizeName::A5 => (148.0 * MM_TO_PT, 210.0 * MM_TO_PT),
            PageSizeName::A6 => (105.0 * MM_TO_PT, 148.0 * MM_TO_PT),
            PageSizeName::Letter => LETTER,
            PageSizeName::Legal => (612.0, 1008.0),
            PageSizeName::Tabloid => (792.0, 1224.0),
        },
        PageSize::Custom(size) => {
            if size.width > 0.0 && size.height > 0.0 {
                (size.width, size.height)
            } else {
                LETTER
            }
        }
    }
}

fn margins_pt(margins: &Margins) -> MarginsGeometry {
    match margins {
        Margins::Single(length) => {
            let value = length_to_pt(length).unwrap_or(DEFAULT_MARGIN);
            MarginsGeometry {
                top: value,
                right: value,
                bottom: value,
                left: value,
            }
        }
        Margins::Edges(edges) => {
            let right = edge_value(&edges.right)
                .or_else(|| edge_value(&edges.end))
                .unwrap_or(DEFAULT_MARGIN);
            let left = edge_value(&edges.left)
                .or_else(|| edge_value(&edges.start))
                .unwrap_or(DEFAULT_MARGIN);
            MarginsGeometry {
                top: edge_value(&edges.top).unwrap_or(DEFAULT_MARGIN),
                right,
                bottom: edge_value(&edges.bottom).unwrap_or(DEFAULT_MARGIN),
                left,
            }
        }
    }
}

fn edge_value(edge: &Option<Length>) -> Option<f64> {
    edge.as_ref().and_then(length_to_pt)
}

fn side_from_name(name: &str) -> Option<RegionSide> {
    match name {
        "before" => Some(RegionSide::Before),
        "after" => Some(RegionSide::After),
        "start" => Some(RegionSide::Start),
        "end" => Some(RegionSide::End),
        _ => None,
    }
}

fn region_extents(master: &PageMaster) -> RegionExtents {
    let mut extents = RegionExtents::default();
    for region in master.regions.values() {
        let kind = region.side.or_else(|| side_from_name(&region.name));
        let Some(kind) = kind else { continue };
        let Some(extent) = region.extent.as_ref().and_then(length_to_pt) else {
            continue;
        };
        match kind {
            RegionSide::Before => extents.before = extent,
            RegionSide::After => extents.after = extent,
            RegionSide::Start => extents.start = extent,
            RegionSide::End => extents.end = extent,
            _ => {}
        }
    }
    extents
}

impl PageMaster {
    /// Resolves this page master into concrete page and region rects.
    pub fn geometry(&self, name: &str) -> PageGeometry {
        let (width, height) = page_size_pt(&self.size);
        let margins = margins_pt(&self.margins);
        let extents = region_extents(self);
        let inner_w = width - margins.left - margins.right;
        let inner_h = height - margins.top - margins.bottom;
        let mut regions = BTreeMap::new();
        regions.insert(
            "body".to_string(),
            Rect {
                x: margins.left,
                y: margins.bottom,
                width: inner_w,
                height: inner_h,
            },
        );
        regions.insert(
            "before".to_string(),
            Rect {
                x: margins.left,
                y: height - margins.top,
                width: inner_w,
                height: extents.before,
            },
        );
        regions.insert(
            "after".to_string(),
            Rect {
                x: margins.left,
                y: margins.bottom - extents.after,
                width: inner_w,
                height: extents.after,
            },
        );
        regions.insert(
            "start".to_string(),
            Rect {
                x: margins.left,
                y: margins.bottom + extents.after,
                width: extents.start,
                height: inner_h,
            },
        );
        regions.insert(
            "end".to_string(),
            Rect {
                x: width - margins.right - extents.end,
                y: margins.bottom + extents.after,
                width: extents.end,
                height: inner_h,
            },
        );
        let columns = self
            .columns
            .as_ref()
            .and_then(|columns| column_geometry(columns, inner_w));
        PageGeometry {
            page_master: name.to_string(),
            media_box: Rect {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            margins,
            region_extents: extents,
            regions,
            columns,
        }
    }
}

impl LayoutSpec {
    /// Resolves a named page master, or fails with a typed error.
    pub fn page_geometry(&self, name: &str) -> Result<PageGeometry> {
        let master = self
            .page_masters
            .get(name)
            .ok_or_else(|| ModelError::Validation(format!("unknown page master `{name}`")))?;
        Ok(master.geometry(name))
    }
}
