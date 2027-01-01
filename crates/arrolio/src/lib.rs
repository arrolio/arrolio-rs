//! Arrolio model contract: Content → LayoutSpec → PSM → PPS.
//!
//! The model is the contract; every syntax (JSON, textual PSM/PPS languages,
//! XSL-FO, CSS Paged Media, IDML) is a projection into it.

#![forbid(unsafe_code)]

pub mod annotation_lanes;
pub mod asset_resolver;
pub mod axf;
pub mod canonical;
pub mod cham;
pub mod cham_adapter;
pub mod cjk_compose;
pub mod color;
pub mod column_set;
pub mod common;
pub mod compose;
pub mod config_driven_pipeline;
pub mod content;
pub mod content_bridge;
pub mod content_model;
pub mod contrast;
pub mod cross_reference;
pub mod css;
pub mod diagnostics;
pub mod diff;
pub mod embedded_block_extractor;
pub mod engine;
pub mod envelope;
pub mod epub;
pub mod error;
pub mod facade;
pub mod ffi;
pub mod flavor;
pub mod flow_context;
pub mod flowables;
pub mod fo;
pub mod fo_manifest;
pub mod fo_pdf;
pub mod font;
pub mod font_embed;
pub mod font_scanner;
mod font_tables;
pub mod fontmetrics;
pub mod frame;
pub mod frame_compose;
pub mod frame_document;
mod furniture;
pub mod generic_adapter;
pub mod generic_flow_builder;
pub mod geometry;
pub mod gpos;
pub mod gsub;
pub mod harness;
pub mod hierarchy;
pub mod hyphenation;
pub mod idml;
pub mod idml_frame;
pub mod language;
pub mod layout_spec;
pub mod layoutspec;
pub mod math_ml;
pub mod numerals;
pub mod pdf_round_trip;
pub mod pps;
pub mod provenance;
pub mod psm;
pub mod publication;
pub mod publication_flow;
pub mod publication_layout;
pub mod registry;
pub mod render_html;
pub mod render_pdf;
pub mod render_svg;
pub mod resolver;
pub mod signature_config;
pub mod stream;
pub mod style;
pub mod table;
pub mod text_direction;
pub mod textlayout;
pub mod toc_builder;
pub mod webpub;
#[cfg(not(target_arch = "wasm32"))]
pub mod xslt;
#[cfg(not(target_arch = "wasm32"))]
pub mod xslt_shim;
pub mod zip;

pub use annotation_lanes::{
    annotation_column_text_block_id, annotation_text_block_id, place_annotations,
    render_annotations,
};
pub use canonical::{canonical_compact_json, canonical_json, canonical_value};
pub use content::{annotation_plain_text, inlines_plain_text, Content};
pub use diagnostics::{
    Diagnostic, DiagnosticCodeEntry, DiagnosticCodeRegistry, DiagnosticSource,
    DiagnosticSourceObject, DiagnosticStage, DiagnosticsDocument, Severity,
};
pub use diff::{diff_json, DiffKind, DiffResult, Difference};
pub use envelope::{
    content_schema, diagnostics_schema, layoutspec_schema, pps_schema, psm_schema, schema_version,
    validate as validate_envelope, SchemaEnvelope, CONTENT_SCHEMA, DIAGNOSTICS_SCHEMA,
    KNOWN_SCHEMAS, LAYOUTSPEC_SCHEMA, PPS_SCHEMA, PSM_SCHEMA, SCHEMA_VERSION,
};
pub use error::{ModelError, Result};
pub use fo_manifest::normalized_manifest_json;
pub use fo_pdf::{render_pdf as render_fo_pdf, FoOutputProfile, FoRenderOptions, FoRenderReport};
pub use fontmetrics::GlyphMeasurer;
pub use geometry::{length_to_pt, page_size_pt, PageGeometry};
pub use idml::{parse_idml, to_idml, IdmlDocument, IDML_MIMETYPE};
pub use layoutspec::{Flow, LayoutSpec, PagePseudo, Selector, SelectorItem};
pub use numerals::{chinese_numeral, format_page_number, japanese_numeral, PageNumberFormat};
pub use pps::{lower_psm, lower_psm_with_diagnostics, PagePresentation};
pub use psm::{validate_psm, LayoutDocument};
pub use publication::{validate_publication, ContentType, ContentTypeRegistry};
pub use publication_flow::{
    issue_flowables, layout_issue, layout_issue_with_context, render_issue_pdf, IssueFlowPlan,
    IssueLayout, TocEntry,
};
pub use publication_layout::{PageLayout, PageTemplate, PublicationLayout, TocOptions};
pub use registry::{
    AnnotationKindRegistry, BoxRoleRegistry, HandlerRegistry, LaneKindSpec, LaneRegistry,
    LayoutHandler, LayoutHandlerRegistry,
};
pub use resolver::{
    resolve_layout, ConvergenceRecord, ResolutionOutcome, ResolutionState, DEFAULT_MAX_PASSES,
};
pub use webpub::render_manifest as render_webpub_manifest;
