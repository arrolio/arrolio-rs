//! Page Presentation Stream (PPS): the rendering model.
//! A PPS is a pure function of a PSM page: no measurement, no line breaking,
//! no layout decisions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::{PathCommand, Point, Rect, Style};
use crate::psm::{Orientation, TextDirection};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PagePresentation {
    pub schema: String,
    pub schema_version: String,
    pub page: PageRef,
    pub ops: Vec<Op>,
    pub resources: Resources,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageRef {
    pub number: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_master: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Resources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fonts: Option<BTreeMap<String, FontResource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<BTreeMap<String, ImageResource>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colours: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontResource {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widths: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_unicode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Jpeg,
    Jpeg2000,
    Svg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageResource {
    pub format: ImageFormat,
    #[serde(rename = "ref")]
    pub image_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Draw {
        body: DrawBody,
    },
    GlyphText {
        run: GlyphRun,
    },
    BeginMarkedContent {
        tag: String,
        mcid: u32,
        struct_id: String,
    },
    EndMarkedContent,
    BeginAnnotation {
        kind: AnnotationOpKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Rect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        struct_parent: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<AnnotationTarget>,
    },
    EndAnnotation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

/// eikogram DrawBody: Shape | Path | Image (raster).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DrawBody {
    Shape(ShapeDraw),
    Path(PathDraw),
    Image(ImageDraw),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Polygon,
    Line,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeDraw {
    pub shape: ShapeKind,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathDraw {
    pub path: Vec<PathCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageDraw {
    pub image: String,
    pub rect: Rect,
}

/// Glyph-level text run: font resource ref, glyph ids and/or text, per-glyph
/// advances and offsets, direction, orientation, baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlyphRun {
    pub font: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyphs: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub advances: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Point>>,
    pub direction: TextDirection,
    pub orientation: Orientation,
    pub baseline: Point,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationOpKind {
    Link,
    Field,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AnnotationTarget {
    Text(String),
    Structured(serde_json::Map<String, Value>),
}
