//! Page Presentation Stream (PPS): the rendering model.
//! A PPS is a pure function of a PSM page: no measurement, no line breaking,
//! no layout decisions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::{DecorationKind, PathCommand, Point, Rect, Style};
use crate::diagnostics::{
    Diagnostic, DiagnosticSource, DiagnosticSourceObject, DiagnosticStage, Severity,
};
use crate::envelope::{SchemaEnvelope, PPS_SCHEMA};
use crate::error::Result;
use crate::psm::{DecorationSide, Orientation, RunDecoration, RunDecorationKind, TextDirection};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PagePresentation {
    pub schema: String,
    pub schema_version: String,
    pub page: PageRef,
    /// Character grid (字格/行格) carried from the PSM page, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_grid: Option<crate::common::CharacterGrid>,
    pub ops: Vec<Op>,
    pub resources: Resources,
}

impl PagePresentation {
    /// Validate `schema`/`schema_version` against the PPS schema id and the
    /// supported version range.
    pub fn validate_envelope(&self) -> Result<()> {
        <Self as SchemaEnvelope>::validate_envelope(self)
    }
}

impl SchemaEnvelope for PagePresentation {
    const EXPECTED_SCHEMA: &'static str = PPS_SCHEMA;

    fn schema(&self) -> &str {
        &self.schema
    }

    fn schema_version(&self) -> &str {
        &self.schema_version
    }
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
    /// Optional content groups (OCG layers) referenced by `begin_layer` ops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<BTreeMap<String, LayerResource>>,
}

/// Optional content group (OCG layer) declared in the page resources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerResource {
    /// Display name of the layer; defaults to the layer id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the layer is visible by default; defaults to `true` when
    /// absent. `Some(false)` puts the OCG in the PDF `/OFF` array.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_visible: Option<bool>,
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
    /// Vertical metrics hook (vmtx/VORG-derived) for vertical writing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_metrics: Option<crate::font_embed::VerticalMetrics>,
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

#[allow(clippy::large_enum_variant)]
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
    /// Begin an optional content group (layer) marked-content sequence.
    BeginLayer {
        /// Layer id, the key into `resources.layers` when declared.
        layer: String,
        /// Op-local display name, used when the layer resource declares none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// End the current layer marked-content sequence.
    EndLayer {
        /// Layer id echoed from the matching `BeginLayer`, when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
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
    /// Deterministic PSM text-run id for source mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// PSM anchor ids whose source ranges intersect this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchors: Option<Vec<String>>,
    /// Variation selectors (U+FE00–U+FE0F / U+E0100–U+E01EF) in the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation_selectors: Option<Vec<u32>>,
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
    /// Run decorations carried from the PSM `TextRun` (`underline`,
    /// `overline`, `side-line`, `emphasis-dot`, `wavy`) with their sides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decorations: Option<Vec<crate::psm::RunDecoration>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationOpKind {
    Link,
    Field,
    /// A PSM placed annotation's text body (`PlacedAnnotation`): emitted as a
    /// semantic annotation span around its layer and text ops; PDF renders it
    /// as content (glyph text + OCG layer), not as a link annotation.
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AnnotationTarget {
    Text(String),
    Structured(serde_json::Map<String, Value>),
}

/// Wrap `ops` in a layer: `BeginLayer { layer }` before and
/// `EndLayer { layer: Some(layer) }` after.
///
/// The layer id is the key into `PagePresentation::resources.layers` when a
/// [`LayerResource`] is declared; without a resource the layer renders with
/// the id as its display name and is visible by default.
pub fn wrap_in_layer(mut ops: Vec<Op>, layer: &str) -> Vec<Op> {
    let mut wrapped = Vec::with_capacity(ops.len() + 2);
    wrapped.push(Op::BeginLayer {
        layer: layer.to_string(),
        name: None,
    });
    wrapped.append(&mut ops);
    wrapped.push(Op::EndLayer {
        layer: Some(layer.to_string()),
    });
    wrapped
}

/// Resolve a layer's display name: the declared [`LayerResource`] name,
/// then the op-local name, then the layer id itself.
pub(crate) fn layer_display_name(
    resources: &Resources,
    layer: &str,
    op_name: Option<&str>,
) -> String {
    resources
        .layers
        .as_ref()
        .and_then(|layers| layers.get(layer))
        .and_then(|resource| resource.name.as_deref())
        .filter(|name| !name.is_empty())
        .or_else(|| op_name.filter(|name| !name.is_empty()))
        .unwrap_or(layer)
        .to_string()
}

/// Pure lowering of a PSM document into PPS pages: no measurement, no
/// line breaking, no layout decisions.
///
/// PSM constructs with no PPS lowering are skipped; use
/// [`lower_psm_with_diagnostics`] to receive the `ARO-PPS-001` diagnostics
/// for them.
pub fn lower_psm(document: &crate::psm::LayoutDocument) -> Vec<PagePresentation> {
    lower_psm_with_diagnostics(document).0
}

/// Like [`lower_psm`], also returning the `ARO-PPS-001` diagnostics emitted
/// for PSM constructs the lowering has no PPS op for.
pub fn lower_psm_with_diagnostics(
    document: &crate::psm::LayoutDocument,
) -> (Vec<PagePresentation>, Vec<Diagnostic>) {
    let mut context = LoweringContext {
        struct_ids: index_structure(&document.structure),
        annotation_blocks: index_annotation_blocks(&document.annotations),
        anchors: index_anchors(&document.anchors),
        ..LoweringContext::default()
    };
    for page in &document.pages {
        for region in &page.regions {
            for item in &region.items {
                context.index_item(item);
            }
        }
    }
    let resources = Resources {
        fonts: Some(
            context
                .fonts
                .iter()
                .map(|(name, id)| {
                    (
                        id.clone(),
                        FontResource {
                            name: name.clone(),
                            program: None,
                            cid: None,
                            widths: None,
                            to_unicode: None,
                            subset: None,
                            embedded: None,
                            vertical_metrics: None,
                        },
                    )
                })
                .collect(),
        ),
        images: Some(
            context
                .images
                .iter()
                .map(|(resource, id)| (id.clone(), image_resource(resource)))
                .collect(),
        ),
        colours: None,
        layers: (!context.layers.is_empty()).then(|| context.layers.clone()),
    };
    let mut diagnostics = Vec::new();
    let pages = document
        .pages
        .iter()
        .map(|page| {
            lower_page(
                page,
                &context,
                &resources,
                &document.schema_version,
                &mut diagnostics,
            )
        })
        .collect();
    (pages, diagnostics)
}

fn push_pps_lowering_diagnostic(
    diagnostics: &mut Vec<Diagnostic>,
    page: u32,
    kind: &str,
    box_id: Option<&str>,
) {
    let mut extra = serde_json::Map::new();
    extra.insert("kind".to_string(), Value::String(kind.to_string()));
    if let Some(box_id) = box_id {
        extra.insert("box".to_string(), Value::String(box_id.to_string()));
    }
    let source = DiagnosticSource::Structured(DiagnosticSourceObject {
        stage: Some(DiagnosticStage::Pps),
        page: Some(page),
        extra,
        ..DiagnosticSourceObject::default()
    });
    if let Ok(diagnostic) = Diagnostic::new(
        "ARO-PPS-001",
        Severity::Error,
        format!("PSM construct `{kind}` has no PPS lowering; skipped"),
    ) {
        diagnostics.push(diagnostic.with_source(source));
    }
}

#[derive(Default)]
struct LoweringContext {
    fonts: BTreeMap<String, String>,
    images: BTreeMap<String, String>,
    struct_ids: BTreeMap<String, String>,
    /// Layer ids declared by PSM text blocks (`TextBlock.layer`).
    layers: BTreeMap<String, LayerResource>,
    /// Placed annotations keyed by their rendered text block id.
    annotation_blocks: BTreeMap<String, crate::psm::PlacedAnnotation>,
    /// PSM anchors keyed by the box id they attach to.
    anchors: BTreeMap<String, Vec<AnchorRef>>,
}

impl LoweringContext {
    fn index_item(&mut self, item: &crate::psm::BoxItem) {
        use crate::psm::{BoxItem, Run};
        match item {
            BoxItem::TextBlock(block) => {
                if let Some(layer) = block.layer.as_deref().filter(|layer| !layer.is_empty()) {
                    self.layers
                        .entry(layer.to_string())
                        .or_insert_with(|| LayerResource {
                            name: None,
                            default_visible: None,
                        });
                }
                for line in &block.lines {
                    for run in &line.items {
                        if let Run::TextRun(text) = run {
                            self.register_font(&text.font);
                        }
                    }
                }
            }
            BoxItem::TextRun(run) => self.register_font(&run.font),
            BoxItem::Image(image) => self.register_image(&image.image.resource),
            BoxItem::InlineBox(inline) => {
                if let Some(children) = &inline.children {
                    for child in children {
                        self.index_item(child);
                    }
                }
            }
            BoxItem::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        if let Some(items) = &cell.items {
                            for child in items {
                                self.index_item(child);
                            }
                        }
                    }
                }
            }
            BoxItem::Group(group) => {
                for child in &group.children {
                    self.index_item(child);
                }
            }
            _ => {}
        }
    }

    fn register_font(&mut self, name: &str) {
        if self.fonts.contains_key(name) {
            return;
        }
        let id = format!("F{}", self.fonts.len() + 1);
        self.fonts.insert(name.to_string(), id);
    }

    fn register_image(&mut self, resource: &str) {
        if self.images.contains_key(resource) {
            return;
        }
        let id = format!("I{}", self.images.len() + 1);
        self.images.insert(resource.to_string(), id);
    }
}

fn image_resource(resource: &str) -> ImageResource {
    let lower = resource.to_ascii_lowercase();
    let format = if lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.starts_with("data:image/jpeg")
    {
        ImageFormat::Jpeg
    } else if lower.ends_with(".jp2") {
        ImageFormat::Jpeg2000
    } else if lower.ends_with(".svg") || lower.starts_with("data:image/svg") {
        ImageFormat::Svg
    } else {
        ImageFormat::Png
    };
    ImageResource {
        format,
        image_ref: resource.to_string(),
        width: None,
        height: None,
    }
}

fn index_structure(node: &crate::psm::StructNode) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    collect_struct_ids(node, &mut map);
    map
}

/// Maps rendered annotation text block ids to their placed annotation: the
/// single `ann-{id}` block, plus the `ann-{id}-c1` / `ann-{id}-c2`
/// sub-column blocks of a split vertical `inline_after` annotation.
fn index_annotation_blocks(
    annotations: &[crate::psm::PlacedAnnotation],
) -> BTreeMap<String, crate::psm::PlacedAnnotation> {
    let mut blocks = BTreeMap::new();
    for placed in annotations {
        for id in [
            crate::annotation_lanes::annotation_text_block_id(&placed.annotation),
            crate::annotation_lanes::annotation_column_text_block_id(&placed.annotation, 1),
            crate::annotation_lanes::annotation_column_text_block_id(&placed.annotation, 2),
        ] {
            blocks.insert(id, placed.clone());
        }
    }
    blocks
}

#[derive(Clone)]
struct AnchorRef {
    id: String,
    range: Option<[u32; 2]>,
}

fn index_anchors(anchors: &[crate::psm::Anchor]) -> BTreeMap<String, Vec<AnchorRef>> {
    let mut map: BTreeMap<String, Vec<AnchorRef>> = BTreeMap::new();
    for anchor in anchors {
        let id = anchor
            .id
            .clone()
            .unwrap_or_else(|| format!("anchor-{}", anchor.box_id));
        map.entry(anchor.box_id.clone())
            .or_default()
            .push(AnchorRef {
                id,
                range: anchor.glyph_range,
            });
    }
    map
}

fn collect_struct_ids(node: &crate::psm::StructNode, map: &mut BTreeMap<String, String>) {
    if node.id.starts_with("struct-") && node.children.len() == 1 {
        if let crate::psm::StructChild::BoxRef(box_ref) = &node.children[0] {
            map.insert(box_ref.box_id.clone(), node.id.clone());
        }
    }
    for child in &node.children {
        if let crate::psm::StructChild::Node(child_node) = child {
            collect_struct_ids(child_node, map);
        }
    }
}

fn lower_page(
    page: &crate::psm::Page,
    context: &LoweringContext,
    resources: &Resources,
    schema_version: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> PagePresentation {
    let mut ops = Vec::new();
    let mut mcid = 0u32;
    for region in &page.regions {
        for item in &region.items {
            mcid = lower_item(item, &mut ops, context, mcid, page.number, diagnostics);
        }
    }
    PagePresentation {
        schema: "arrolio.pps".to_string(),
        schema_version: schema_version.to_string(),
        page: PageRef {
            number: page.number,
            page_master: Some(page.page_master.clone()),
        },
        character_grid: page.character_grid,
        ops,
        resources: resources.clone(),
    }
}

fn lower_item(
    item: &crate::psm::BoxItem,
    ops: &mut Vec<Op>,
    context: &LoweringContext,
    mcid: u32,
    page: u32,
    diagnostics: &mut Vec<Diagnostic>,
) -> u32 {
    use crate::psm::BoxItem;
    match item {
        BoxItem::TextBlock(block) => {
            let annotation = context.annotation_blocks.get(&block.id);
            let annotation_id = annotation.map(|placed| placed.annotation.clone());
            if let Some(placed) = annotation {
                ops.push(Op::BeginAnnotation {
                    kind: AnnotationOpKind::Note,
                    id: Some(placed.annotation.clone()),
                    rect: Some(placed.rect),
                    struct_parent: None,
                    target: None,
                });
            }
            let layer = block
                .layer
                .as_deref()
                .filter(|layer| !layer.is_empty())
                .map(str::to_string);
            if let Some(layer) = &layer {
                ops.push(Op::BeginLayer {
                    layer: layer.clone(),
                    name: None,
                });
            }
            let next = lower_text_block(block, ops, context, mcid, page, diagnostics);
            if let Some(layer) = layer {
                ops.push(Op::EndLayer { layer: Some(layer) });
            }
            if annotation_id.is_some() {
                ops.push(Op::EndAnnotation { id: annotation_id });
            }
            next
        }
        BoxItem::Image(image) => lower_image(image, ops, context, mcid),
        BoxItem::Path(path) => {
            ops.push(Op::Draw {
                body: DrawBody::Path(PathDraw {
                    path: path.path.clone(),
                    style: path.style.clone(),
                }),
            });
            mcid
        }
        BoxItem::Group(group) => group.children.iter().fold(mcid, |current, child| {
            lower_item(child, ops, context, current, page, diagnostics)
        }),
        BoxItem::TextRun(run) => {
            push_pps_lowering_diagnostic(diagnostics, page, "text_run", Some(&run.id));
            mcid
        }
        BoxItem::Line(line) => {
            push_pps_lowering_diagnostic(diagnostics, page, "line", Some(&line.id));
            mcid
        }
        BoxItem::InlineBox(inline) => {
            push_pps_lowering_diagnostic(diagnostics, page, "inline_box", Some(&inline.id));
            mcid
        }
        BoxItem::PathRun(run) => {
            push_pps_lowering_diagnostic(diagnostics, page, "path_run", Some(&run.id));
            mcid
        }
        BoxItem::ImageRun(run) => {
            push_pps_lowering_diagnostic(diagnostics, page, "image_run", Some(&run.id));
            mcid
        }
        BoxItem::Table(table) => {
            push_pps_lowering_diagnostic(diagnostics, page, "table", Some(&table.id));
            mcid
        }
    }
}

/// The single-kind `Style.decoration` projection: set only when exactly
/// one decoration is present; multiple decorations ride in the
/// `GlyphRun.decorations` list.
fn single_decoration_kind(decorations: &[crate::psm::RunDecoration]) -> Option<DecorationKind> {
    match decorations {
        [only] => Some(match only.kind {
            crate::psm::RunDecorationKind::Underline => DecorationKind::Underline,
            crate::psm::RunDecorationKind::Overline => DecorationKind::Overline,
            crate::psm::RunDecorationKind::SideLine => DecorationKind::SideLine,
            crate::psm::RunDecorationKind::EmphasisDot => DecorationKind::EmphasisDot,
            crate::psm::RunDecorationKind::Wavy => DecorationKind::Wavy,
        }),
        _ => None,
    }
}

fn lower_text_block(
    block: &crate::psm::TextBlock,
    ops: &mut Vec<Op>,
    context: &LoweringContext,
    mut mcid: u32,
    page: u32,
    diagnostics: &mut Vec<Diagnostic>,
) -> u32 {
    use crate::psm::Run;
    let struct_id = context.struct_ids.get(&block.id);
    if let Some(struct_id) = struct_id {
        ops.push(Op::BeginMarkedContent {
            tag: "P".to_string(),
            mcid,
            struct_id: struct_id.clone(),
        });
        mcid += 1;
    }
    let block_anchors = context.anchors.get(&block.id);
    let mut char_offset = 0u32;
    for line in &block.lines {
        for run in &line.items {
            match run {
                Run::TextRun(text) => {
                    let (baseline, offsets) = shifted_baseline(line.baseline, text);
                    let mut style = text.style.clone();
                    if let Some(decorations) = &text.decorations {
                        if let Some(kind) = single_decoration_kind(decorations) {
                            let target = style.get_or_insert_with(Style::default);
                            if target.decoration.is_none() {
                                target.decoration = Some(kind);
                            }
                        }
                    }
                    let link = text
                        .style
                        .as_ref()
                        .and_then(|style| style.extra.get("href"))
                        .and_then(|value| value.as_str())
                        .filter(|href| !href.is_empty())
                        .map(str::to_string);
                    let annotation_id = link.as_ref().map(|_| format!("link-{}", text.id));
                    if let Some(href) = link {
                        let char_count = text
                            .text
                            .as_deref()
                            .map_or(0, |value| value.chars().count());
                        ops.push(Op::BeginAnnotation {
                            kind: AnnotationOpKind::Link,
                            id: annotation_id.clone(),
                            rect: Some(Rect {
                                x: baseline.x,
                                y: baseline.y - text.size,
                                width: char_count as f64 * text.size * 0.5,
                                height: text.size + 2.0,
                            }),
                            struct_parent: None,
                            target: Some(AnnotationTarget::Text(href)),
                        });
                    }
                    let char_count = text
                        .text
                        .as_deref()
                        .map(|value| value.chars().count() as u32)
                        .or_else(|| text.glyphs.as_ref().map(|glyphs| glyphs.len() as u32))
                        .unwrap_or(0);
                    let run_range = [char_offset, char_offset + char_count];
                    let anchors = run_anchors(block_anchors, run_range);
                    let variation_selectors = variation_selectors(text.text.as_deref());
                    char_offset += char_count;
                    ops.push(Op::GlyphText {
                        run: GlyphRun {
                            font: context.fonts.get(&text.font).cloned().unwrap_or_default(),
                            id: Some(text.id.clone()),
                            anchors,
                            variation_selectors,
                            glyphs: text.glyphs.clone(),
                            text: text.text.clone(),
                            advances: text.advances.clone().unwrap_or_default(),
                            offsets,
                            direction: text.direction,
                            orientation: text.orientation,
                            baseline,
                            size: Some(text.size),
                            style,
                            decorations: text.decorations.clone(),
                        },
                    });
                    if let Some(id) = annotation_id {
                        ops.push(Op::EndAnnotation { id: Some(id) });
                    }
                }
                Run::InlineBox(inline) => {
                    push_pps_lowering_diagnostic(diagnostics, page, "inline_box", Some(&inline.id));
                }
                Run::PathRun(path) => {
                    push_pps_lowering_diagnostic(diagnostics, page, "path_run", Some(&path.id));
                }
                Run::ImageRun(image) => {
                    push_pps_lowering_diagnostic(diagnostics, page, "image_run", Some(&image.id));
                }
            }
        }
    }
    if struct_id.is_some() {
        ops.push(Op::EndMarkedContent);
    }
    mcid
}

/// Anchor ids attached to a run: anchors without a glyph range attach to the
/// whole block; ranged anchors attach when their range intersects the run.
fn run_anchors(block_anchors: Option<&Vec<AnchorRef>>, run: [u32; 2]) -> Option<Vec<String>> {
    let anchors: Vec<String> = block_anchors?
        .iter()
        .filter(|anchor| match anchor.range {
            None => true,
            Some([start, end]) => start < run[1] && run[0] < end,
        })
        .map(|anchor| anchor.id.clone())
        .collect();
    (!anchors.is_empty()).then_some(anchors)
}

fn variation_selectors(text: Option<&str>) -> Option<Vec<u32>> {
    let selectors: Vec<u32> = text?
        .chars()
        .map(u32::from)
        .filter(|cp| matches!(*cp, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF))
        .collect();
    (!selectors.is_empty()).then_some(selectors)
}

/// Folds a uniform run offset carried in the PSM `TextRun.offsets` array
/// into the run baseline: the first sub/superscript baseline shift and
/// the per-run horizontal offset within the line are stored as one point
/// there (canonical top-left coordinates, y down) and consumed here.
/// Non-uniform offsets (per-glyph positioning) pass through untouched.
fn shifted_baseline(base: Point, run: &crate::psm::TextRun) -> (Point, Option<Vec<Point>>) {
    let Some(offsets) = run.offsets.as_deref() else {
        return (base, None);
    };
    if let Some(first) = offsets.first() {
        let uniform = offsets
            .iter()
            .all(|point| point.x == first.x && point.y == first.y);
        if uniform && (first.x != 0.0 || first.y != 0.0) {
            return (
                Point {
                    x: base.x + first.x,
                    y: base.y + first.y,
                },
                None,
            );
        }
    }
    (base, run.offsets.clone())
}

fn lower_image(
    image: &crate::psm::Image,
    ops: &mut Vec<Op>,
    context: &LoweringContext,
    mut mcid: u32,
) -> u32 {
    let struct_id = context.struct_ids.get(&image.id);
    if let Some(struct_id) = struct_id {
        ops.push(Op::BeginMarkedContent {
            tag: "Figure".to_string(),
            mcid,
            struct_id: struct_id.clone(),
        });
        mcid += 1;
    }
    let image_id = context
        .images
        .get(&image.image.resource)
        .cloned()
        .unwrap_or_default();
    ops.push(Op::Draw {
        body: DrawBody::Image(ImageDraw {
            image: image_id,
            rect: image.rect,
        }),
    });
    if struct_id.is_some() {
        ops.push(Op::EndMarkedContent);
    }
    mcid
}

/// The decorations a glyph run draws: the explicit `decorations` list when
/// present, otherwise the single legacy `style.decoration` projection.
pub(crate) fn effective_decorations(run: &GlyphRun) -> Vec<RunDecoration> {
    if let Some(decorations) = &run.decorations {
        if !decorations.is_empty() {
            return decorations.clone();
        }
    }
    run.style
        .as_ref()
        .and_then(|style| style.decoration)
        .map(|kind| {
            vec![RunDecoration {
                kind: match kind {
                    DecorationKind::Underline => RunDecorationKind::Underline,
                    DecorationKind::Overline => RunDecorationKind::Overline,
                    DecorationKind::SideLine => RunDecorationKind::SideLine,
                    DecorationKind::EmphasisDot => RunDecorationKind::EmphasisDot,
                    DecorationKind::Wavy => RunDecorationKind::Wavy,
                },
                side: None,
                style: None,
            }]
        })
        .unwrap_or_default()
}

/// Whether a decoration side selects the frame's positive local `y` side:
/// above the baseline in horizontal runs (PDF y up) and to the right of
/// the column in upright vertical runs.
pub(crate) fn decoration_side_above(side: Option<DecorationSide>) -> bool {
    matches!(
        side,
        Some(
            DecorationSide::Over
                | DecorationSide::Top
                | DecorationSide::End
                | DecorationSide::Right
        )
    )
}

/// The `(a, b, c, d)` basis of a run's text matrix in PDF user space
/// (origin bottom-left, y up). Local `+x` advances along the run's text
/// direction; local `+y` is the glyph-up direction.
///
/// * horizontal (`ltr`/`rtl` upright) — `(1, 0, 0, 1)`
/// * upright vertical (`ttb` upright) — `(0, -1, 1, 0)`
/// * rotated — `(0, 1, -1, 0)`
///
/// The SVG renderer flips the `b` and `d` components because its canvas is
/// y-down.
pub(crate) fn text_matrix_frame(
    orientation: Orientation,
    direction: TextDirection,
) -> (f64, f64, f64, f64) {
    match (orientation, direction) {
        (Orientation::Rotated, _) => (0.0, 1.0, -1.0, 0.0),
        (Orientation::Upright, TextDirection::Ttb) => (0.0, -1.0, 1.0, 0.0),
        _ => (1.0, 0.0, 0.0, 1.0),
    }
}
