//! Config-driven flavor pipeline mirroring Ruby
//! `Arrolio::ConfigDrivenPipeline`: load a flavor directory
//! (`manifest.yml`, `layout_spec.yml`, `adapter_rules.yml`,
//! `flow_rules.yml`), run the generic adapter and flow builder, lay out
//! through the paged engine, populate the ToC on the preface page, lower
//! PSM → PPS and render PDF bytes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value};

use crate::asset_resolver::AssetResolver;
use crate::common::{Alignment, BoxEdges, Direction, Length, Size, Style};
use crate::content::Content;
use crate::content_model::Metadata;
use crate::diagnostics::Diagnostic;
use crate::engine::{layout_flowables_with_context_and_options, LayoutOptions};
use crate::error::{ModelError, Result};
use crate::flavor::Manifest;
use crate::flow_context::{FlowContext, HeadingEntry};
use crate::flowables::{Flowable, Spacer, TextStyle, TocLineFlowable};
use crate::font_scanner::FontScanner;
use crate::fontmetrics;
use crate::generic_adapter::GenericAdapter;
use crate::generic_flow_builder::{FlowRules, GenericFlowBuilder};
use crate::layout_spec::{self, LayoutSpec};
use crate::layoutspec::{
    Collision, LaneKind, LaneOrientation, Margins as SpecMargins, PageMaster, PageSize, RegionSide,
    RegionSpec,
};
use crate::pps::{lower_psm, LayerResource};
use crate::psm::{DocumentInfo, LayoutDocument};
use crate::render_pdf::{
    render_document_with_options_and_report, DocumentMetadata, PageRange, PdfPage, RenderOptions,
    RenderReport,
};
use crate::resolver::{self, ResolutionOutcome, ResolutionState, DEFAULT_MAX_PASSES};
use crate::style;
use crate::toc_builder;

/// Loaded flavor configuration and pipeline options.
#[derive(Debug, Clone)]
pub struct ConfigDrivenPipeline {
    pub flavor_dir: PathBuf,
    pub layout_spec: LayoutSpec,
    pub adapter_rules: Value,
    pub flow_rules: Value,
    pub manifest: Option<Manifest>,
    pub input_path: Option<String>,
    pub extra_image_dirs: Vec<String>,
    pub logo_path: Option<String>,
    pub strict: bool,
    /// Maximum layout passes run by the multi-pass resolver before it
    /// reports non-convergence (`ARO-ENGINE-004`).
    pub max_passes: u32,
}

impl ConfigDrivenPipeline {
    /// Loads the flavor directory: manifest (optional — a missing or invalid
    /// manifest is ignored like Ruby's rescued `FlavorError`), layout spec
    /// (relative `font_paths` resolved against the flavor directory), adapter
    /// rules and flow rules.
    pub fn new(flavor_dir: impl AsRef<Path>) -> Result<Self> {
        let flavor_dir = absolute_path(flavor_dir.as_ref())?;
        let manifest = Manifest::load(&flavor_dir).ok();
        let layout_spec = load_layout_spec(&flavor_dir)?;
        let adapter_rules = load_yaml_file(&flavor_dir, "adapter_rules.yml")?;
        let flow_rules = load_yaml_file(&flavor_dir, "flow_rules.yml")?;
        Ok(Self {
            flavor_dir,
            layout_spec,
            adapter_rules,
            flow_rules,
            manifest,
            input_path: None,
            extra_image_dirs: Vec::new(),
            logo_path: None,
            strict: false,
            max_passes: DEFAULT_MAX_PASSES,
        })
    }

    /// Loads the flavor from in-memory sources instead of a directory.
    ///
    /// Used by embedders without a filesystem (WebAssembly) and by FFI
    /// callers that ship the flavor configuration as text. Relative
    /// `font_paths` are left as given (there is no flavor directory to
    /// resolve them against). The manifest is not loaded.
    pub fn from_sources(
        flavor_name: impl Into<String>,
        layout_spec_yml: &str,
        adapter_rules_yml: &str,
        flow_rules_yml: &str,
    ) -> Result<Self> {
        let layout_source = non_null_yaml(style::parse_yaml(layout_spec_yml)?);
        let layout_spec = layout_spec::Loader::build_from_hash(&layout_source)?;
        let adapter_rules = non_null_yaml(style::parse_yaml(adapter_rules_yml)?);
        let flow_rules = non_null_yaml(style::parse_yaml(flow_rules_yml)?);
        Ok(Self {
            flavor_dir: PathBuf::from(flavor_name.into()),
            layout_spec,
            adapter_rules,
            flow_rules,
            manifest: None,
            input_path: None,
            extra_image_dirs: Vec::new(),
            logo_path: None,
            strict: false,
            max_passes: DEFAULT_MAX_PASSES,
        })
    }

    pub fn with_input_path(mut self, input_path: impl Into<String>) -> Self {
        self.input_path = Some(input_path.into());
        self
    }

    pub fn with_extra_image_dirs<I, S>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_image_dirs = dirs.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_logo_path(mut self, logo_path: impl Into<String>) -> Self {
        self.logo_path = Some(logo_path.into());
        self
    }

    pub fn with_strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    pub fn with_max_passes(mut self, max_passes: u32) -> Self {
        self.max_passes = max_passes;
        self
    }

    /// Projects the named page template (or the flavor's default template
    /// when `template_name` is `None`) into the engine's [`PageMaster`],
    /// carrying the template's character grid, columns and classical page
    /// furniture.
    pub fn page_master(&self, template_name: Option<&str>) -> Result<PageMaster> {
        let template = self.layout_spec.page_template(template_name)?;
        Ok(page_master_from_template(template))
    }

    /// Runs the layout passes and returns the typed Paged Stream Model.
    pub fn layout_psm(&self, xml: &str, metadata: &Metadata) -> Result<LayoutDocument> {
        let (outcome, _metadata) = self.layout_pages_resolved(xml, metadata)?;
        Ok(outcome.document)
    }

    /// Runs the multi-pass resolver and returns the final PSM document,
    /// its layout context and the convergence record.
    pub fn layout_with_resolution(
        &self,
        xml: &str,
        metadata: &Metadata,
    ) -> Result<ResolutionOutcome> {
        let (outcome, _metadata) = self.layout_pages_resolved(xml, metadata)?;
        Ok(outcome)
    }

    /// Like [`Self::layout_with_resolution`], but also returns the merged
    /// document metadata (the XML document's metadata overlaid with the
    /// caller's `metadata`).
    pub fn layout_with_resolution_and_metadata(
        &self,
        xml: &str,
        metadata: &Metadata,
    ) -> Result<(ResolutionOutcome, Metadata)> {
        self.layout_pages_resolved(xml, metadata)
    }

    /// Places the annotations of a content document into the annotation
    /// lanes of a laid-out PSM document, using this flavor's
    /// `annotation_lanes` configuration.
    ///
    /// Wraps [`crate::annotation_lanes::place_annotations`]: existing placed
    /// annotations (for example footnotes) are untouched, new placements are
    /// appended to `document.annotations` and unresolved targets are
    /// appended to `document.diagnostics` and returned.
    pub fn place_annotations(
        &self,
        document: &mut LayoutDocument,
        content: &Content,
    ) -> Vec<Diagnostic> {
        let spec = engine_layout_spec(&self.layout_spec);
        crate::annotation_lanes::place_annotations(document, content, &spec)
    }

    /// Renders the placed annotations of `content` as PSM text blocks using
    /// this flavor's annotation lane configuration and annotation style.
    ///
    /// Wraps [`crate::annotation_lanes::render_annotations`]; call it after
    /// [`Self::place_annotations`]. Unresolved anchors/pages and annotations
    /// without text are returned as diagnostics and appended to
    /// `document.diagnostics`.
    pub fn render_annotations(
        &self,
        document: &mut LayoutDocument,
        content: &Content,
    ) -> Vec<Diagnostic> {
        let spec = engine_layout_spec(&self.layout_spec);
        crate::annotation_lanes::render_annotations(document, content, Some(&spec))
    }

    /// Builds the PPS layer resources for this flavor's declared layers plus
    /// the content's `annotation_layers` titles.
    pub fn annotation_layer_resources(&self, content: &Content) -> BTreeMap<String, LayerResource> {
        let mut layers = BTreeMap::new();
        for layer in &self.layout_spec.layers {
            if let Some(id) = &layer.id {
                layers.insert(
                    id.clone(),
                    LayerResource {
                        name: layer.name.clone(),
                        default_visible: layer.default,
                    },
                );
            }
        }
        if let Some(content_layers) = &content.annotation_layers {
            for layer in content_layers {
                layers
                    .entry(layer.id.clone())
                    .or_insert_with(|| LayerResource {
                        name: Some(layer.title.clone()),
                        default_visible: None,
                    });
            }
        }
        layers
    }

    /// Runs the full pipeline and returns multi-page PDF bytes.
    pub fn render(&self, xml: &str, metadata: &Metadata) -> Result<Vec<u8>> {
        let options = RenderOptions {
            font_paths: self.resolved_font_paths_for_renderer(),
            ..RenderOptions::default()
        };
        Ok(self.render_with_options(xml, metadata, &options)?.bytes)
    }

    /// Runs the full pipeline and returns a PDF containing only the pages of
    /// `range` (1-based inclusive), with the flavor's resolved fonts.
    pub fn render_pages(
        &self,
        xml: &str,
        metadata: &Metadata,
        range: PageRange,
    ) -> Result<Vec<u8>> {
        let options = RenderOptions {
            font_paths: self.resolved_font_paths_for_renderer(),
            page_range: Some(range),
            ..RenderOptions::default()
        };
        Ok(self.render_with_options(xml, metadata, &options)?.bytes)
    }

    /// Runs the full pipeline and returns one 1-based page as a single-page
    /// PDF, with the flavor's resolved fonts.
    pub fn render_page(&self, xml: &str, metadata: &Metadata, page: u32) -> Result<Vec<u8>> {
        self.render_pages(xml, metadata, PageRange::new(page, page))
    }

    /// Runs the full pipeline with explicit render options (font embedding,
    /// conformance profile) and returns the PDF bytes plus the renderer
    /// diagnostics.
    ///
    /// Font paths are taken from `options` verbatim; callers that want the
    /// flavor's resolved fonts should start from
    /// [`Self::resolved_font_paths_for_renderer`].
    pub fn render_with_options(
        &self,
        xml: &str,
        metadata: &Metadata,
        options: &RenderOptions,
    ) -> Result<RenderReport> {
        let (outcome, document_metadata) = self.layout_pages_resolved(xml, metadata)?;
        let psm = outcome.document;
        let context = outcome.context;
        let presentations = lower_psm(&psm);
        let page_range = options
            .page_range
            .map(|range| range.indices(psm.pages.len()))
            .transpose()?;
        let pdf_pages: Vec<PdfPage<'_>> = presentations
            .iter()
            .zip(psm.pages.iter())
            .enumerate()
            .filter(|(index, _)| {
                page_range.is_none_or(|(start, end)| *index >= start && *index < end)
            })
            .map(|(_, (presentation, page))| PdfPage {
                presentation,
                width: page.media_box.width,
                height: page.media_box.height,
            })
            .collect();
        let mut headings = context.heading_entries;
        if let Some((start, end)) = page_range {
            let first = u32::try_from(start + 1).unwrap_or(u32::MAX);
            let last = u32::try_from(end).unwrap_or(u32::MAX);
            let shift = u32::try_from(start).unwrap_or(u32::MAX);
            headings = headings
                .into_iter()
                .filter(|heading| heading.page_number >= first && heading.page_number <= last)
                .map(|mut heading| {
                    heading.page_number = heading.page_number.saturating_sub(shift);
                    heading
                })
                .collect();
        }
        let document_metadata = DocumentMetadata {
            title: metadata_string(&document_metadata, "title"),
            author: metadata_string(&document_metadata, "author"),
            lang: metadata_string(&document_metadata, "lang")
                .or_else(|| (!psm.document.lang.is_empty()).then(|| psm.document.lang.clone())),
            ..DocumentMetadata::default()
        };
        render_document_with_options_and_report(
            &pdf_pages,
            Some(&document_metadata),
            &headings,
            options,
        )
    }

    /// Collects the font paths handed to the PDF renderer, mirroring Ruby
    /// `ConfigDrivenPipeline#resolved_font_paths_for_renderer`:
    /// `layout_spec.font_paths` merged with `FontScanner` results for font
    /// names referenced by the layout styles, keeping only paths that exist
    /// on disk (`font::Resolver` existence semantics). Standard-14 family
    /// names are left to the standard-font path instead of scanning the
    /// system font directories.
    pub fn resolved_font_paths_for_renderer(&self) -> BTreeMap<String, String> {
        let font_manifest = if self.layout_spec.font_manifest_config.is_empty() {
            None
        } else {
            let mut map = Map::new();
            for (key, value) in &self.layout_spec.font_manifest_config {
                map.insert(key.clone(), value.clone());
            }
            Some(crate::font::Manifest::from_json(&Value::Object(map)))
        };
        let mut resolver =
            crate::font::Resolver::new(font_manifest, self.layout_spec.font_paths.clone(), false);
        let mut merged = BTreeMap::new();
        for font_name in self.collect_referenced_font_names() {
            if merged.contains_key(&font_name) {
                continue;
            }
            if let Some(path) = resolver.resolve(&font_name) {
                if Path::new(&path).is_file() {
                    merged.insert(font_name, path);
                    continue;
                }
            }
            if crate::font::Resolver::standard_14(&font_name) {
                continue;
            }
            if let Some(path) = scanner_resolve(&font_name) {
                if Path::new(&path).is_file() {
                    merged.insert(font_name, path);
                }
            }
        }
        for (name, path) in &self.layout_spec.font_paths {
            if Path::new(path).is_file() {
                merged.entry(name.clone()).or_insert_with(|| path.clone());
            }
        }
        merged
    }

    /// Backwards-compatible alias of
    /// [`ConfigDrivenPipeline::resolved_font_paths_for_renderer`].
    pub fn resolved_font_paths(&self) -> BTreeMap<String, String> {
        self.resolved_font_paths_for_renderer()
    }

    /// Registers the layout spec's font files in the process-global
    /// [`fontmetrics::Registry`] and resolves referenced style font names
    /// through [`FontScanner`], mirroring Ruby
    /// `ConfigDrivenPipeline#register_fonts` (`FontMetrics::Registry` +
    /// `resolve_fonts_via_fontist`).
    pub(crate) fn register_fonts(&self) -> Result<()> {
        fontmetrics::Registry::register_ttf_all(&self.layout_spec.font_paths, self.strict)?;
        let registered = fontmetrics::Registry::ttf_paths();
        for font_name in self.collect_referenced_font_names() {
            if registered.contains_key(&font_name) || crate::font::Resolver::standard_14(&font_name)
            {
                continue;
            }
            if let Some(path) = scanner_resolve(&font_name) {
                fontmetrics::Registry::register_ttf(&font_name, &path);
            }
        }
        Ok(())
    }

    /// Font names referenced by any layout style, in style-registry order,
    /// deduplicated (Ruby `collect_referenced_font_names`).
    fn collect_referenced_font_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for style_name in self.layout_spec.styles.names() {
            let definition = self.layout_spec.resolve_style(&style_name);
            for name in std::iter::once(&definition.font_name).chain(&definition.font_fallbacks) {
                if !name.is_empty() && !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        names
    }

    /// Runs the layout passes to a fixed point through the multi-pass
    /// resolver. Each pass rebuilds the ToC from the previous pass's
    /// heading page numbers and re-lays out; convergence is the stable
    /// state. Returns the final document, context, metadata.
    fn layout_pages_resolved(
        &self,
        xml: &str,
        metadata: &Metadata,
    ) -> Result<(ResolutionOutcome, Metadata)> {
        let adapter =
            GenericAdapter::new(self.adapter_rules.clone(), Some(self.layout_spec.clone()))?;
        let document = adapter.convert(xml)?;
        let mut document_metadata = document.metadata.clone();
        for (key, value) in metadata {
            document_metadata.insert(key.clone(), value.clone());
        }
        // Register the layout spec font files in the metrics registry and
        // resolve referenced style font names through the font scanner
        // (Ruby `register_fonts`).
        self.register_fonts()?;
        let mut extra_dirs = self.extra_image_dirs.clone();
        extra_dirs.push(self.flavor_dir.to_string_lossy().into_owned());
        let resolver = AssetResolver::from_input_path(self.input_path.as_deref(), &extra_dirs);
        let builder = GenericFlowBuilder::new(
            self.layout_spec.clone(),
            FlowRules::Value(self.flow_rules.clone()),
            Some(resolver),
        )?;
        let base_flowables = builder.build(&document);

        let page_master_name = self.layout_spec.default_page_template.clone();
        let master = self.page_master(Some(&page_master_name))?;
        let engine_layout_spec = engine_layout_spec(&self.layout_spec);
        let info = document_info(&document_metadata);
        let outcome = resolver::resolve_layout(
            self.max_passes,
            ResolutionState::default(),
            |state, _pass| {
                let mut context = FlowContext::new();
                let options = LayoutOptions {
                    retry_split_tail: true,
                };
                let psm = if self.toc_uses_overlay() {
                    let mut psm = layout_flowables_with_context_and_options(
                        &master,
                        &page_master_name,
                        &base_flowables,
                        info.clone(),
                        Some(&engine_layout_spec),
                        &mut context,
                        options,
                    );
                    self.overlay_toc(&mut psm, &context, &state.headings);
                    psm
                } else {
                    let flowables = self.flowables_with_resolution(&base_flowables, state);
                    layout_flowables_with_context_and_options(
                        &master,
                        &page_master_name,
                        &flowables,
                        info.clone(),
                        Some(&engine_layout_spec),
                        &mut context,
                        options,
                    )
                };
                Ok((psm, context))
            },
        )?;
        Ok((outcome, document_metadata))
    }

    /// `flow_rules.toc.mode: overlay` places ToC lines on the first
    /// `preface` page after layout without reflowing it (Ruby
    /// `populate_toc` semantics, including overflow-clipped entries). The
    /// default `flow` mode inserts the lines as flowables at the start of
    /// the preface sequence so they paginate and shift later content.
    fn toc_uses_overlay(&self) -> bool {
        self.flow_rules
            .get("toc")
            .and_then(Value::as_object)
            .and_then(|toc| toc.get("mode"))
            .and_then(Value::as_str)
            .is_some_and(|mode| mode == "overlay")
    }

    /// Builds one pass's flowables: the base flowables with the ToC lines
    /// (built from the previous pass's heading page numbers) inserted at
    /// the start of the first `preface` page sequence.
    fn flowables_with_resolution(
        &self,
        base: &[Flowable],
        state: &ResolutionState,
    ) -> Vec<Flowable> {
        let toc_flowables = self.toc_flowables(&state.headings);
        if toc_flowables.is_empty() {
            return base.to_vec();
        }
        let Some(preface_index) = base.iter().position(|flowable| {
            matches!(flowable, Flowable::PageSequence(sequence) if sequence.role == "preface")
        }) else {
            return base.to_vec();
        };
        let mut flowables = Vec::with_capacity(base.len() + toc_flowables.len() + 1);
        flowables.extend(base[..=preface_index].iter().cloned());
        let top_offset = self.toc_top_offset();
        if top_offset > 0.0 {
            flowables.push(Flowable::Spacer(Spacer::new(top_offset)));
        }
        flowables.extend(toc_flowables.into_iter().map(Flowable::TocLine));
        flowables.extend(base[preface_index + 1..].iter().cloned());
        flowables
    }

    /// Overlays the ToC lines built from the previous pass's heading page
    /// numbers onto the first `preface` page without reflowing the page,
    /// mirroring Ruby `ConfigDrivenPipeline#populate_toc`.
    fn overlay_toc(
        &self,
        document: &mut LayoutDocument,
        context: &FlowContext,
        headings: &[HeadingEntry],
    ) {
        let toc_flowables = self.toc_flowables(headings);
        if toc_flowables.is_empty() {
            return;
        }
        let Some(page_index) = context.pages.iter().position(|page| page.role == "preface") else {
            return;
        };
        let top_offset = self.toc_top_offset();
        crate::engine::overlay_toc_lines(document, page_index, "body", top_offset, &toc_flowables);
    }

    fn toc_flowables(&self, entries: &[HeadingEntry]) -> Vec<TocLineFlowable> {
        let hierarchy = self.layout_spec.hierarchy.as_ref();
        let toc_rules = self.flow_rules.get("toc").and_then(Value::as_object);
        let max_depth = toc_rules
            .and_then(|toc| toc.get("max_depth"))
            .and_then(Value::as_u64)
            .and_then(|depth| u32::try_from(depth).ok());
        let excluded_titles: Vec<String> = toc_rules
            .and_then(|toc| toc.get("exclude_titles"))
            .and_then(Value::as_array)
            .map(|items| items.iter().map(value_string).collect())
            .unwrap_or_default();
        let entries: Vec<HeadingEntry> = entries
            .iter()
            .filter(|entry| {
                hierarchy.is_none_or(|schema| crate::hierarchy::toc_included(schema, entry.level))
                    && max_depth.is_none_or(|depth| entry.level <= depth)
                    && !excluded_titles.iter().any(|title| title == &entry.title)
            })
            .cloned()
            .collect();
        if entries.is_empty() {
            return Vec::new();
        }
        let styles = self.toc_styles();
        let label_column = toc_rules
            .and_then(|toc| toc.get("label_column"))
            .filter(|value| !matches!(value, Value::Null | Value::Bool(false)))
            .map(value_to_f)
            .unwrap_or(0.0);
        let layout_spec = &self.layout_spec;
        toc_builder::build_flowables(&entries, &styles, |id| {
            TextStyle::from(&layout_spec.resolve_style(id))
        })
        .into_iter()
        .map(|line| line.with_label_column(label_column))
        .collect()
    }

    fn toc_styles(&self) -> BTreeMap<String, String> {
        let mut styles = BTreeMap::new();
        if let Some(map) = self
            .flow_rules
            .get("toc")
            .and_then(Value::as_object)
            .and_then(|toc| toc.get("styles"))
            .and_then(Value::as_object)
        {
            for (key, value) in map {
                styles.insert(key.clone(), value_string(value));
            }
        }
        styles
    }

    fn toc_top_offset(&self) -> f64 {
        self.flow_rules
            .get("toc")
            .and_then(Value::as_object)
            .and_then(|toc| toc.get("top_offset"))
            .filter(|value| !matches!(value, Value::Null | Value::Bool(false)))
            .map(value_to_f)
            .unwrap_or(40.0)
    }
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|error| {
        ModelError::Validation(format!(
            "could not resolve flavor path {}: {error}",
            path.display()
        ))
    })
}

/// Shared lazily-built [`FontScanner`] over the default font directories.
fn default_font_scanner() -> &'static Mutex<FontScanner> {
    static SCANNER: OnceLock<Mutex<FontScanner>> = OnceLock::new();
    SCANNER.get_or_init(|| Mutex::new(FontScanner::with_default_directories()))
}

fn scanner_resolve(font_name: &str) -> Option<String> {
    let mut scanner = default_font_scanner()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    scanner.resolve(font_name)
}

fn load_yaml_file(flavor_dir: &Path, filename: &str) -> Result<Value> {
    let path = flavor_dir.join(filename);
    let source = std::fs::read_to_string(&path).map_err(|error| {
        ModelError::Validation(format!("could not read {}: {error}", path.display()))
    })?;
    Ok(non_null_yaml(style::parse_yaml(&source)?))
}

fn non_null_yaml(value: Value) -> Value {
    if value.is_null() {
        Value::Object(Map::new())
    } else {
        value
    }
}

fn load_layout_spec(flavor_dir: &Path) -> Result<LayoutSpec> {
    let mut source = load_yaml_file(flavor_dir, "layout_spec.yml")?;
    resolve_font_paths(&mut source, flavor_dir);
    layout_spec::Loader::build_from_hash(&source)
}

fn resolve_font_paths(source: &mut Value, flavor_dir: &Path) {
    let Some(font_paths) = source.get_mut("font_paths").and_then(Value::as_object_mut) else {
        return;
    };
    for path_value in font_paths.values_mut() {
        let raw = value_string(path_value);
        let resolved = if raw.starts_with('/') {
            raw
        } else {
            flavor_dir.join(&raw).to_string_lossy().into_owned()
        };
        *path_value = Value::String(resolved);
    }
}

/// Projects the flavor layout spec onto the schema-side `LayoutSpec` surface
/// the paged engine consumes for footnote styling and annotation lanes.
pub(crate) fn engine_layout_spec(flavor: &LayoutSpec) -> crate::layoutspec::LayoutSpec {
    let footnote = flavor.resolve_style("footnote");
    let mut styles = BTreeMap::new();
    styles.insert(
        "footnote".to_string(),
        Style {
            font: Some(footnote.font_name.clone()),
            font_fallbacks: (!footnote.font_fallbacks.is_empty())
                .then(|| footnote.font_fallbacks.clone()),
            size: Some(Length::Float(footnote.font_size)),
            align: Alignment::from_name(&footnote.align),
            ..Style::default()
        },
    );
    if flavor.styles.contains_key("annotation") {
        let annotation = flavor.resolve_style("annotation");
        styles.insert(
            "annotation".to_string(),
            Style {
                font: Some(annotation.font_name.clone()),
                font_fallbacks: (!annotation.font_fallbacks.is_empty())
                    .then(|| annotation.font_fallbacks.clone()),
                size: Some(Length::Float(annotation.font_size)),
                align: Alignment::from_name(&annotation.align),
                ..Style::default()
            },
        );
    }
    let mut annotation_lanes = BTreeMap::new();
    for (kind, lane) in &flavor.annotation_lanes {
        annotation_lanes.insert(
            kind.clone(),
            crate::layoutspec::LaneSpec {
                lane: lane
                    .lane
                    .as_deref()
                    .and_then(parse_lane_kind)
                    .unwrap_or(LaneKind::Annotation),
                size_ratio: lane.size_ratio,
                gap: lane.gap.map(Length::Float),
                orientation: lane.orientation.as_deref().and_then(parse_lane_orientation),
                collision: lane.collision.as_deref().and_then(parse_collision),
                allow_break: lane.allow_break,
            },
        );
    }
    crate::layoutspec::LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: BTreeMap::new(),
        styles: Some(styles),
        rules: None,
        streams: None,
        annotation_lanes: Some(annotation_lanes),
        generated: flavor.generated.clone(),
        layers: None,
        hierarchy: flavor.hierarchy.clone(),
        publication: None,
    }
}

fn parse_lane_kind(name: &str) -> Option<LaneKind> {
    match name {
        "over" => Some(LaneKind::Over),
        "under" => Some(LaneKind::Under),
        "inline_after" => Some(LaneKind::InlineAfter),
        "margin" => Some(LaneKind::Margin),
        "marks" => Some(LaneKind::Marks),
        "interlinear" => Some(LaneKind::Interlinear),
        "marker" => Some(LaneKind::Marker),
        "side-line" | "side_line" => Some(LaneKind::SideLine),
        "annotation" => Some(LaneKind::Annotation),
        _ => None,
    }
}

fn parse_lane_orientation(name: &str) -> Option<LaneOrientation> {
    match name {
        "upright" => Some(LaneOrientation::Upright),
        "rotated" => Some(LaneOrientation::Rotated),
        "auto" => Some(LaneOrientation::Auto),
        _ => None,
    }
}

fn parse_collision(name: &str) -> Option<Collision> {
    match name {
        "stack" => Some(Collision::Stack),
        "shift" => Some(Collision::Shift),
        "overlap" => Some(Collision::Overlap),
        "drop" => Some(Collision::Drop),
        _ => None,
    }
}

pub(crate) fn page_master_from_template(template: &layout_spec::PageTemplate) -> PageMaster {
    let mut regions = BTreeMap::new();
    let extents = [
        ("before", RegionSide::Before, template.region_extents.before),
        ("after", RegionSide::After, template.region_extents.after),
        ("start", RegionSide::Start, template.region_extents.start),
        ("end", RegionSide::End, template.region_extents.end),
    ];
    for (name, side, extent) in extents {
        regions.insert(
            name.to_string(),
            RegionSpec {
                name: name.to_string(),
                side: Some(side),
                extent: Some(Length::Float(extent)),
                margin: None,
                alignment: None,
            },
        );
    }
    PageMaster {
        size: PageSize::Custom(Size {
            width: template.page_size.0,
            height: template.page_size.1,
        }),
        margins: SpecMargins::Edges(BoxEdges {
            top: Some(Length::Float(template.margins.top)),
            right: Some(Length::Float(template.margins.right)),
            bottom: Some(Length::Float(template.margins.bottom)),
            left: Some(Length::Float(template.margins.left)),
            start: None,
            end: None,
        }),
        bleed: None,
        regions,
        columns: template.columns.clone(),
        character_grid: template.character_grid,
        furniture: template.furniture.clone(),
    }
}

pub(crate) fn document_info(metadata: &Metadata) -> DocumentInfo {
    let title = metadata_string(metadata, "title").unwrap_or_else(|| "Untitled".to_string());
    let lang = metadata_string(metadata, "lang").unwrap_or_else(|| "en".to_string());
    let direction = match metadata_string(metadata, "direction").as_deref() {
        Some("rtl") => Direction::Rtl,
        _ => Direction::Ltr,
    };
    DocumentInfo {
        id: None,
        title,
        lang,
        direction,
    }
}

fn metadata_string(metadata: &Metadata, key: &str) -> Option<String> {
    metadata
        .get(key)
        .filter(|value| !matches!(value, Value::Null | Value::Bool(false)))
        .map(value_string)
}

fn value_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn value_to_f(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        Value::String(text) => crate::style::ruby_to_f(text),
        _ => 0.0,
    }
}
