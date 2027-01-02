//! Multi-page PDF document assembly: the `/Pages` tree, shared font
//! dictionary, tagged structure tree (`/StructTreeRoot` + `/ParentTree`),
//! `/Outlines` built from recorded headings, optional content groups
//! (`/OCProperties` from the layer ops), `/Info` and the XMP `/Metadata`
//! stream.

use std::collections::{BTreeMap, BTreeSet};

use eikogram_pdf::model::{Document, Object, Value};

use crate::diagnostics::{Diagnostic, Severity};
use crate::error::Result;
use crate::flow_context::HeadingEntry;
use crate::pps::PagePresentation;

use super::{
    assemble, prepare_embedded_fonts, render_page, report_unembedded_fonts, EmbeddedFontRecord,
    LinkAnnotation, LinkTarget, PdfConformance, RenderOptions, RenderRegistries, RenderReport,
    RenderedPage,
};

const DEFAULT_PRODUCER: &str = "arrolio";
const DEFAULT_CREATOR_TOOL: &str = "arrolio";
/// PDF 2.0 standard structure namespace (ISO 32000-2 §14.8.6).
const PDF2_STRUCTURE_NAMESPACE: &str = "http://iso.org/pdf2/ssn";
/// Default catalog language when a conformance profile requires `/Lang` and
/// the metadata does not supply one.
const DEFAULT_LANGUAGE: &str = "en";
/// Built-in sRGB IEC61966-2.1 ICC destination profile (LittleCMS generated,
/// public domain), used by the PDF/A-4 output intent.
const SRGB_ICC_PROFILE: &[u8] = include_bytes!("../../data/srgb.icc");

/// One page of a multi-page PDF render.
pub struct PdfPage<'a> {
    pub presentation: &'a PagePresentation,
    pub width: f64,
    pub height: f64,
}

/// Document metadata for the `/Info` dictionary and XMP packet.
///
/// All fields are optional; the producer and creator tool default to
/// `"arrolio"` and no timestamps are emitted unless the caller supplies
/// them, so identical input yields byte-identical output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub producer: Option<String>,
    pub creator_tool: Option<String>,
    pub created_at: Option<String>,
    pub modified_at: Option<String>,
    /// Document language tag (BCP 47, e.g. `en` or `de-CH`) emitted as the
    /// catalog `/Lang` entry. Required by PDF/UA-2 and WTPDF, where it
    /// defaults to `en` when absent.
    pub lang: Option<String>,
}

/// Render a sequence of PPS pages as one multi-page PDF document.
///
/// The catalog references the `/Pages` tree, the structure tree (built from
/// the `BeginMarkedContent` ops when present), the optional content
/// configuration (`/OCProperties`, built from the layer ops when present),
/// the outline tree (built from `headings`), and the XMP metadata stream;
/// the trailer references the `/Info` dictionary.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the eikogram serializer fails.
pub fn render_document(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
) -> Result<Vec<u8>> {
    Ok(render_document_with_report(pages, metadata, headings)?.bytes)
}

/// Render a sequence of PPS pages as one multi-page PDF document, returning
/// the bytes and the renderer diagnostics emitted for skipped constructs.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the eikogram serializer fails.
pub fn render_document_with_report(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
) -> Result<RenderReport> {
    render_document_with_options_and_report(pages, metadata, headings, &RenderOptions::default())
}

/// Render a sequence of PPS pages as one multi-page PDF document with
/// embedding and conformance options.
///
/// When [`RenderOptions::font_paths`] supplies TrueType files for fonts
/// used by the pages, each font is subset and embedded as a
/// Type0/CIDFontType2 Identity-H font. Raster image draws are embedded as
/// XObject images. [`RenderOptions::conformance`] adds the profile's XMP
/// identification, catalog entries (`/OutputIntents` for PDF/A-4,
/// `/Lang`/`/ViewerPreferences` for PDF/UA-2 and WTPDF) and the PDF 2.0
/// structure namespace with a `Document` root structure element.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the eikogram serializer fails.
pub fn render_document_with_options(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
    options: &RenderOptions,
) -> Result<Vec<u8>> {
    Ok(render_document_with_options_and_report(pages, metadata, headings, options)?.bytes)
}

/// Render a sequence of PPS pages as one multi-page PDF document with
/// embedding options, returning the bytes and the renderer diagnostics.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the eikogram serializer fails.
pub fn render_document_with_options_and_report(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
    options: &RenderOptions,
) -> Result<RenderReport> {
    let (document, diagnostics) = build_document_object(pages, metadata, headings, options)?;
    let bytes = assemble(&document)?;
    Ok(RenderReport { bytes, diagnostics })
}

/// Builds the eikogram-pdf [`Document`] for a sequence of PPS pages with
/// embedding options, returning the document and renderer diagnostics
/// without serializing it. Callers that need a prepress or conformance
/// writer (`eikogram_pdf::prepress`, `eikogram_pdf::writer`) use this
/// object directly.
pub(crate) fn build_document_object(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
    options: &RenderOptions,
) -> Result<(Document, Vec<Diagnostic>)> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let language = metadata
        .and_then(|metadata| metadata.lang.as_deref())
        .filter(|lang| !lang.is_empty())
        .map(str::to_string)
        .or_else(|| options.lang.clone().filter(|lang| !lang.is_empty()));
    let embedded = prepare_embedded_fonts(
        pages,
        &options.font_paths,
        language.as_deref(),
        &mut diagnostics,
    );
    let svg_fonts: std::sync::Arc<[Vec<u8>]> = {
        let mut seen = std::collections::BTreeSet::new();
        let mut blobs = Vec::new();
        for path in options.font_paths.values() {
            if seen.insert(path.clone()) {
                if let Ok(bytes) = std::fs::read(path) {
                    blobs.push(bytes);
                }
            }
        }
        blobs.into()
    };
    let mut registries = RenderRegistries::new(svg_fonts);
    let mut rendered: Vec<RenderedPage> = Vec::with_capacity(pages.len());
    for page in pages {
        rendered.push(render_page(
            page.presentation,
            page.width,
            page.height,
            &mut registries,
            &embedded,
            language.as_deref(),
            &mut diagnostics,
        )?);
    }
    if options.conformance.requires_embedded_fonts() {
        report_unembedded_fonts(pages, &embedded, options.conformance, &mut diagnostics);
    }

    let mut table = ObjectTable::new();
    let catalog_oid = table.reserve();
    let pages_oid = table.reserve();
    let mut page_oids = Vec::with_capacity(rendered.len());
    let mut content_oids = Vec::with_capacity(rendered.len());
    for _ in &rendered {
        page_oids.push(table.reserve());
        content_oids.push(table.reserve());
    }

    let mut font_entries: Vec<(Value, Value)> = Vec::new();
    for (resource, base) in registries.fonts.entries() {
        let oid = table.add(Value::Dictionary(vec![
            (name("Type"), name("Font")),
            (name("Subtype"), name("Type1")),
            (name("BaseFont"), name(base)),
            (name("Encoding"), name("WinAnsiEncoding")),
        ]));
        font_entries.push((Value::name(resource.as_bytes().to_vec()), reference(oid)));
    }
    for record in embedded.records() {
        let oid = add_embedded_font(&mut table, record);
        font_entries.push((
            Value::name(record.resource.as_bytes().to_vec()),
            reference(oid),
        ));
    }
    let font_dictionary = Value::Dictionary(font_entries);

    let mut xobject_oids: BTreeMap<String, i64> = BTreeMap::new();
    for image in registries.images.entries() {
        let oid = table.add(Value::Stream {
            dict: image.dict.clone(),
            bytes: image.bytes.clone(),
        });
        xobject_oids.insert(image.resource.clone(), oid);
    }

    let mut layer_oids: BTreeMap<String, i64> = BTreeMap::new();
    let mut ocg_refs: Vec<Value> = Vec::new();
    let mut layer_on_refs: Vec<Value> = Vec::new();
    let mut layer_off_refs: Vec<Value> = Vec::new();
    for entry in registries.layers.entries() {
        let oid = table.add(Value::Dictionary(vec![
            (name("Type"), name("OCG")),
            (name("Name"), pdf_text_string(&entry.name)),
        ]));
        layer_oids.insert(entry.resource.clone(), oid);
        let ocg_ref = reference(oid);
        ocg_refs.push(ocg_ref.clone());
        if entry.default_visible {
            layer_on_refs.push(ocg_ref);
        } else {
            layer_off_refs.push(ocg_ref);
        }
    }

    let mut page_annot_refs: Vec<Vec<Value>> = Vec::with_capacity(rendered.len());
    let mut annotation_links: Vec<AnnotationStructLink> = Vec::new();
    let mut next_struct_key = rendered.len() as i64;
    for (page_index, page) in rendered.iter().enumerate() {
        let mut refs = Vec::new();
        for annotation in &page.annotations {
            if let LinkTarget::Destination { page: destination } = &annotation.target {
                if *destination == 0 || *destination as usize > rendered.len() {
                    super::push_renderer_diagnostic(
                        &mut diagnostics,
                        Some((page_index + 1) as u32),
                        "ARO-RENDERER-006",
                        Severity::Error,
                        format!(
                            "link annotation destination page {destination} is out of range (1..={})",
                            rendered.len()
                        ),
                        None,
                        serde_json::Map::new(),
                    );
                    continue;
                }
            }
            let association = annotation.enclosing_mcid.map(|mcid| {
                let key = next_struct_key;
                next_struct_key += 1;
                (key, mcid)
            });
            let annot_oid = add_annotation(
                &mut table,
                annotation,
                association.map(|(key, _)| key),
                &page_oids,
            );
            if let Some((key, mcid)) = association {
                annotation_links.push(AnnotationStructLink {
                    page_index,
                    mcid,
                    key,
                    annot_oid,
                });
            }
            refs.push(reference(annot_oid));
        }
        page_annot_refs.push(refs);
    }

    let conformance = options.conformance;
    let structure = build_structure_tree(
        &mut table,
        pages,
        &page_oids,
        conformance.uses_pdf2_structure_namespace(),
        &annotation_links,
        next_struct_key,
    );
    let outlines_oid = build_outlines(
        &mut table,
        headings,
        pages,
        &page_oids,
        if conformance.uses_pdf2_structure_namespace() {
            structure.as_ref()
        } else {
            None
        },
    );

    let info_oid = if conformance.is_pdfa4() {
        None
    } else {
        Some(build_info(&mut table, metadata))
    };
    let metadata_oid = table.add(Value::Stream {
        dict: vec![
            (name("Type"), name("Metadata")),
            (name("Subtype"), name("XML")),
        ],
        bytes: build_xmp(metadata, conformance).into_bytes(),
    });

    for (index, page) in rendered.iter().enumerate() {
        let mut resource_entries: Vec<(Value, Value)> = Vec::new();
        if let Value::Dictionary(entries) = &font_dictionary {
            if !entries.is_empty() {
                resource_entries.push((name("Font"), font_dictionary.clone()));
            }
        }
        if !page.xobjects.is_empty() {
            let mut xobjects: Vec<(Value, Value)> = Vec::new();
            for image in registries.images.entries() {
                if !page.xobjects.contains(&image.resource) {
                    continue;
                }
                if let Some(oid) = xobject_oids.get(&image.resource) {
                    xobjects.push((name(&image.resource), reference(*oid)));
                }
            }
            if !xobjects.is_empty() {
                resource_entries.push((name("XObject"), Value::Dictionary(xobjects)));
            }
        }
        if !page.layers.is_empty() {
            let mut properties: Vec<(Value, Value)> = Vec::new();
            for entry in registries.layers.entries() {
                if !page.layers.contains(&entry.resource) {
                    continue;
                }
                if let Some(oid) = layer_oids.get(&entry.resource) {
                    properties.push((name(&entry.resource), reference(*oid)));
                }
            }
            if !properties.is_empty() {
                resource_entries.push((name("Properties"), Value::Dictionary(properties)));
            }
        }
        let resources = Value::Dictionary(resource_entries);

        let mut entries = vec![
            (name("Type"), name("Page")),
            (name("Parent"), reference(pages_oid)),
            (
                name("MediaBox"),
                Value::Array(vec![
                    Value::Integer(0),
                    Value::Integer(0),
                    real(page.width),
                    real(page.height),
                ]),
            ),
            (name("Resources"), resources),
            (name("Contents"), reference(content_oids[index])),
        ];
        if !page_annot_refs[index].is_empty() {
            entries.push((name("Annots"), Value::Array(page_annot_refs[index].clone())));
            entries.push((name("Tabs"), name("S")));
        }
        if structure
            .as_ref()
            .is_some_and(|structure| structure.pages_with_structure.contains(&index))
        {
            entries.push((name("StructParents"), Value::Integer(index as i64)));
        }
        table.put(page_oids[index], Value::Dictionary(entries));
        table.put(
            content_oids[index],
            Value::Stream {
                dict: Vec::new(),
                bytes: page.content.clone(),
            },
        );
    }

    table.put(
        pages_oid,
        Value::Dictionary(vec![
            (name("Type"), name("Pages")),
            (
                name("Kids"),
                Value::Array(page_oids.iter().map(|oid| reference(*oid)).collect()),
            ),
            (name("Count"), Value::Integer(rendered.len() as i64)),
        ]),
    );

    let mut catalog_entries = vec![
        (name("Type"), name("Catalog")),
        (name("Pages"), reference(pages_oid)),
        (name("Metadata"), reference(metadata_oid)),
    ];
    if let Some(structure) = &structure {
        catalog_entries.push((name("StructTreeRoot"), reference(structure.root_oid)));
    }
    if structure.is_some() || conformance.uses_pdf2_structure_namespace() {
        catalog_entries.push((
            name("MarkInfo"),
            Value::Dictionary(vec![(name("Marked"), Value::Boolean(true))]),
        ));
    }
    if let Some(outlines_oid) = outlines_oid {
        catalog_entries.push((name("Outlines"), reference(outlines_oid)));
    }
    let lang = metadata
        .and_then(|metadata| metadata.lang.as_deref())
        .filter(|lang| !lang.is_empty())
        .map(str::to_string)
        .or_else(|| options.lang.clone().filter(|lang| !lang.is_empty()))
        .or_else(|| {
            conformance
                .uses_pdf2_structure_namespace()
                .then(|| DEFAULT_LANGUAGE.to_string())
        });
    if let Some(lang) = lang {
        catalog_entries.push((name("Lang"), pdf_text_string(&lang)));
    }
    if conformance.uses_pdf2_structure_namespace() {
        catalog_entries.push((
            name("ViewerPreferences"),
            Value::Dictionary(vec![(name("DisplayDocTitle"), Value::Boolean(true))]),
        ));
    }
    if conformance.is_pdfa4() {
        let output_intent_oid = add_srgb_output_intent(&mut table);
        catalog_entries.push((
            name("OutputIntents"),
            Value::Array(vec![reference(output_intent_oid)]),
        ));
    }
    if conformance == PdfConformance::PdfA4f {
        let file_spec_oid = add_embedded_file(&mut table);
        catalog_entries.push((
            name("Names"),
            Value::Dictionary(vec![(
                name("EmbeddedFiles"),
                Value::Dictionary(vec![(
                    name("Names"),
                    Value::Array(vec![
                        pdf_text_string("arrolio.txt"),
                        reference(file_spec_oid),
                    ]),
                )]),
            )]),
        ));
    }
    if !ocg_refs.is_empty() {
        let mut default_entries = vec![
            (name("Order"), Value::Array(ocg_refs.clone())),
            (name("ON"), Value::Array(layer_on_refs)),
        ];
        if !layer_off_refs.is_empty() {
            default_entries.push((name("OFF"), Value::Array(layer_off_refs)));
        }
        catalog_entries.push((
            name("OCProperties"),
            Value::Dictionary(vec![
                (name("OCGs"), Value::Array(ocg_refs)),
                (name("D"), Value::Dictionary(default_entries)),
            ]),
        ));
    }
    table.put(catalog_oid, Value::Dictionary(catalog_entries));

    let size = table.next_oid;
    let mut document = Document {
        version: Some("2.0".to_string()),
        ..Document::default()
    };
    for object in table.objects.into_values() {
        document.insert(object);
    }
    let mut trailer_entries = vec![(name("Root"), reference(catalog_oid))];
    if let Some(info_oid) = info_oid {
        trailer_entries.push((name("Info"), reference(info_oid)));
    }
    trailer_entries.push((name("Size"), Value::Integer(size)));
    document.trailer = Some(Value::Dictionary(trailer_entries));
    Ok((document, diagnostics))
}

/// Sequential indirect-object table.
struct ObjectTable {
    objects: BTreeMap<i64, Object>,
    next_oid: i64,
}

impl ObjectTable {
    fn new() -> Self {
        ObjectTable {
            objects: BTreeMap::new(),
            next_oid: 1,
        }
    }

    fn reserve(&mut self) -> i64 {
        let oid = self.next_oid;
        self.next_oid += 1;
        oid
    }

    fn put(&mut self, oid: i64, value: Value) {
        self.objects.insert(oid, Object::indirect(value, oid, 0));
    }

    fn add(&mut self, value: Value) -> i64 {
        let oid = self.reserve();
        self.put(oid, value);
        oid
    }
}

fn name(text: &str) -> Value {
    Value::name(text.as_bytes().to_vec())
}

fn real(value: f64) -> Value {
    Value::Real(value)
}

fn reference(oid: i64) -> Value {
    Value::Reference { oid, gen: 0 }
}

/// Emits the Type0 / CIDFontType2 / FontDescriptor / FontFile2 / ToUnicode
/// object chain for an embedded TrueType font, mirroring Ruby
/// `Arrolio::Font::Embedder#embed`. Returns the Type0 font object number.
fn add_embedded_font(table: &mut ObjectTable, record: &EmbeddedFontRecord) -> i64 {
    let embedded = &record.embedded;
    let base_font = name(&embedded.base_font_name);
    let font_file_oid = table.add(Value::Stream {
        dict: vec![(
            name("Length1"),
            Value::Integer(embedded.subset_bytes.len() as i64),
        )],
        bytes: embedded.subset_bytes.clone(),
    });
    let descriptor_oid = table.add(Value::Dictionary(vec![
        (name("Type"), name("FontDescriptor")),
        (name("FontName"), base_font.clone()),
        (name("Flags"), Value::Integer(32)),
        (
            name("FontBBox"),
            Value::Array(
                embedded
                    .font_bbox
                    .iter()
                    .map(|value| Value::Integer(*value))
                    .collect(),
            ),
        ),
        (name("ItalicAngle"), Value::Integer(0)),
        (name("Ascent"), Value::Integer(embedded.font_bbox[3])),
        (name("Descent"), Value::Integer(embedded.font_bbox[1])),
        (name("CapHeight"), Value::Integer(embedded.cap_height)),
        (name("StemV"), Value::Integer(80)),
        (name("FontFile2"), reference(font_file_oid)),
    ]));
    let mut widths: Vec<Value> = Vec::new();
    for run in embedded.width_runs() {
        widths.push(Value::Integer(i64::from(run.start_gid)));
        widths.push(Value::Array(
            run.widths
                .iter()
                .map(|width| Value::Integer(*width))
                .collect(),
        ));
    }
    let cid_font_oid = table.add(Value::Dictionary(vec![
        (name("Type"), name("Font")),
        (name("Subtype"), name("CIDFontType2")),
        (name("BaseFont"), base_font.clone()),
        (
            name("CIDSystemInfo"),
            Value::Dictionary(vec![
                (name("Registry"), Value::LiteralString(b"Adobe".to_vec())),
                (name("Ordering"), Value::LiteralString(b"Identity".to_vec())),
                (name("Supplement"), Value::Integer(0)),
            ]),
        ),
        (name("CIDToGIDMap"), name("Identity")),
        (name("FontDescriptor"), reference(descriptor_oid)),
        (name("W"), Value::Array(widths)),
    ]));
    let tounicode_oid = table.add(Value::Stream {
        dict: Vec::new(),
        bytes: embedded.to_unicode.clone(),
    });
    table.add(Value::Dictionary(vec![
        (name("Type"), name("Font")),
        (name("Subtype"), name("Type0")),
        (name("BaseFont"), base_font),
        (name("Encoding"), name("Identity-H")),
        (
            name("DescendantFonts"),
            Value::Array(vec![reference(cid_font_oid)]),
        ),
        (name("ToUnicode"), reference(tounicode_oid)),
    ]))
}

fn add_annotation(
    table: &mut ObjectTable,
    annotation: &LinkAnnotation,
    struct_parent: Option<i64>,
    page_oids: &[i64],
) -> i64 {
    let [x1, y1, x2, y2] = annotation.rect;
    let action = match &annotation.target {
        LinkTarget::Uri(uri) => Value::Dictionary(vec![
            (name("S"), name("URI")),
            (name("URI"), Value::LiteralString(uri.clone())),
        ]),
        LinkTarget::Destination { page } => {
            let page_oid = page_oids
                .get((*page).saturating_sub(1) as usize)
                .copied()
                .unwrap_or(0);
            Value::Dictionary(vec![
                (name("S"), name("GoTo")),
                (
                    name("D"),
                    Value::Array(vec![reference(page_oid), name("Fit")]),
                ),
            ])
        }
    };
    let mut entries = vec![
        (name("Type"), name("Annot")),
        (name("Subtype"), name("Link")),
        (
            name("Rect"),
            Value::Array(vec![real(x1), real(y1), real(x2), real(y2)]),
        ),
        (
            name("Border"),
            Value::Array(vec![
                Value::Integer(0),
                Value::Integer(0),
                Value::Integer(0),
            ]),
        ),
        (name("F"), Value::Integer(4)),
        (name("A"), action),
    ];
    if let Some(key) = struct_parent {
        entries.push((name("StructParent"), Value::Integer(key)));
    }
    table.add(Value::Dictionary(entries))
}

struct StructEntry {
    tag: String,
    page_index: usize,
    mcid: u32,
    struct_id: String,
}

/// Associates a link annotation with the structure element of its enclosing
/// marked-content sequence, linking them through a parent-tree key and an
/// `OBJR` object reference.
struct AnnotationStructLink {
    page_index: usize,
    mcid: u32,
    key: i64,
    annot_oid: i64,
}

/// Built tagged structure tree and the lookups needed by outlines and
/// annotation associations.
struct StructureTree {
    root_oid: i64,
    pages_with_structure: BTreeSet<usize>,
    /// Struct node id (`struct_id`) → structure element object number.
    struct_ids: BTreeMap<String, i64>,
    /// Page index → first structure element on that page.
    page_first_elem: BTreeMap<usize, i64>,
    /// The single `Document` root element in the PDF 2.0 namespace.
    document_oid: Option<i64>,
}

fn collect_struct_entries(pages: &[PdfPage<'_>]) -> Vec<StructEntry> {
    let mut entries = Vec::new();
    for (page_index, page) in pages.iter().enumerate() {
        for op in &page.presentation.ops {
            if let crate::pps::Op::BeginMarkedContent {
                tag,
                mcid,
                struct_id,
            } = op
            {
                entries.push(StructEntry {
                    tag: tag.clone(),
                    page_index,
                    mcid: *mcid,
                    struct_id: struct_id.clone(),
                });
            }
        }
    }
    entries
}

/// Map a marked-content tag / PSM role to a standard PDF structure type via
/// the open [`crate::registry::BoxRoleRegistry`] (which owns the table that
/// mirrors Ruby `StructureTreeBuilder::STRUCT_TYPES`). Unknown tags fall back
/// to `P`, matching Ruby's `STRUCT_TYPES.fetch(type, :P)`.
fn structure_type_for(tag: &str) -> String {
    crate::registry::BoxRoleRegistry::builtin().structure_type(tag)
}

/// Map a PDF 1.7 structure type to the PDF 2.0 standard structure namespace.
/// Returns the type name and whether the element belongs to the PDF 2.0
/// namespace (false keeps it in the default PDF 1.7 namespace, where legacy
/// types such as `BlockQuote` and `Code` remain valid). `Footnote` maps to
/// the PDF 2.0 `FENote` type and the unlevelled `H` maps to `H1`, which
/// WTPDF requires instead of `H`.
fn pdf2_structure_type(pdf17_type: &str) -> (String, bool) {
    match pdf17_type {
        "Footnote" => ("FENote".to_string(), true),
        "H" => ("H1".to_string(), true),
        "BlockQuote" | "Code" => (pdf17_type.to_string(), false),
        other => (other.to_string(), true),
    }
}

/// Build the tagged structure tree: one `/StructElem` per marked-content
/// occurrence (flat tree, parented to the `/StructTreeRoot`), plus the
/// `/ParentTree` number tree mapping each page's MCIDs to their elements.
/// When `pdf2_namespace` is set (PDF/UA-2, WTPDF) the elements live in a
/// single `Document` root structure element in the PDF 2.0 standard
/// structure namespace declared in `/StructTreeRoot /Namespaces`.
/// Annotations that sit inside a marked-content sequence are attached to
/// that sequence's structure element as `/OBJR` children and their
/// `/StructParent` keys are added to the parent tree.
fn build_structure_tree(
    table: &mut ObjectTable,
    pages: &[PdfPage<'_>],
    page_oids: &[i64],
    pdf2_namespace: bool,
    annotation_links: &[AnnotationStructLink],
    next_key: i64,
) -> Option<StructureTree> {
    let entries = collect_struct_entries(pages);
    if entries.is_empty() {
        return None;
    }

    let root_oid = table.reserve();
    let elem_oids: Vec<i64> = entries.iter().map(|_| table.reserve()).collect();

    let mut per_page: BTreeMap<usize, BTreeMap<u32, i64>> = BTreeMap::new();
    let mut page_first_elem: BTreeMap<usize, i64> = BTreeMap::new();
    let mut struct_ids: BTreeMap<String, i64> = BTreeMap::new();
    for (entry, oid) in entries.iter().zip(elem_oids.iter()) {
        per_page
            .entry(entry.page_index)
            .or_default()
            .insert(entry.mcid, *oid);
        page_first_elem.entry(entry.page_index).or_insert(*oid);
        if !entry.struct_id.is_empty() {
            struct_ids.entry(entry.struct_id.clone()).or_insert(*oid);
        }
    }

    let mut annotation_targets: BTreeMap<(usize, u32), Vec<i64>> = BTreeMap::new();
    let mut annotation_nums: Vec<(i64, i64)> = Vec::new();
    for link in annotation_links {
        if let Some(elem_oid) = per_page
            .get(&link.page_index)
            .and_then(|mcids| mcids.get(&link.mcid))
        {
            annotation_targets
                .entry((link.page_index, link.mcid))
                .or_default()
                .push(link.annot_oid);
            annotation_nums.push((link.key, *elem_oid));
        }
    }

    let mut nums: Vec<Value> = Vec::new();
    let mut pages_with_structure = BTreeSet::new();
    for (page_index, mcids) in &per_page {
        pages_with_structure.insert(*page_index);
        let max_mcid = mcids.keys().copied().max().unwrap_or(0);
        let mut array = vec![Value::Null; max_mcid as usize + 1];
        for (mcid, oid) in mcids {
            array[*mcid as usize] = reference(*oid);
        }
        nums.push(Value::Integer(*page_index as i64));
        nums.push(Value::Array(array));
    }
    for (key, elem_oid) in &annotation_nums {
        nums.push(Value::Integer(*key));
        nums.push(reference(*elem_oid));
    }
    let parent_tree_oid = table.add(Value::Dictionary(vec![(name("Nums"), Value::Array(nums))]));

    let namespace_oid = pdf2_namespace.then(|| {
        table.add(Value::Dictionary(vec![
            (name("Type"), name("Namespace")),
            (
                name("NS"),
                Value::LiteralString(PDF2_STRUCTURE_NAMESPACE.as_bytes().to_vec()),
            ),
        ]))
    });
    let document_oid = pdf2_namespace.then(|| table.reserve());
    let parent_oid = document_oid.unwrap_or(root_oid);

    for (entry, oid) in entries.iter().zip(elem_oids.iter()) {
        let base_type = structure_type_for(&entry.tag);
        let (struct_type, in_pdf2_namespace) = if pdf2_namespace {
            pdf2_structure_type(&base_type)
        } else {
            (base_type, false)
        };
        let k_value = match annotation_targets.get(&(entry.page_index, entry.mcid)) {
            Some(annot_oids) if !annot_oids.is_empty() => {
                let mut kids = vec![Value::Integer(i64::from(entry.mcid))];
                for annot_oid in annot_oids {
                    kids.push(Value::Dictionary(vec![
                        (name("Type"), name("OBJR")),
                        (name("Obj"), reference(*annot_oid)),
                        (name("Pg"), reference(page_oids[entry.page_index])),
                    ]));
                }
                Value::Array(kids)
            }
            _ => Value::Integer(i64::from(entry.mcid)),
        };
        let mut elem_entries = vec![
            (name("Type"), name("StructElem")),
            (name("S"), Value::name(struct_type.into_bytes())),
            (name("P"), reference(parent_oid)),
            (name("Pg"), reference(page_oids[entry.page_index])),
            (name("K"), k_value),
        ];
        if in_pdf2_namespace {
            if let Some(namespace_oid) = namespace_oid {
                elem_entries.push((name("NS"), reference(namespace_oid)));
            }
        }
        table.put(*oid, Value::Dictionary(elem_entries));
    }

    if let (Some(document_oid), Some(namespace_oid)) = (document_oid, namespace_oid) {
        table.put(
            document_oid,
            Value::Dictionary(vec![
                (name("Type"), name("StructElem")),
                (name("S"), name("Document")),
                (name("P"), reference(root_oid)),
                (name("NS"), reference(namespace_oid)),
                (
                    name("K"),
                    Value::Array(elem_oids.iter().map(|oid| reference(*oid)).collect()),
                ),
            ]),
        );
    }

    let kids = match document_oid {
        Some(document_oid) => reference(document_oid),
        None => Value::Array(elem_oids.iter().map(|oid| reference(*oid)).collect()),
    };
    let mut root_entries = vec![
        (name("Type"), name("StructTreeRoot")),
        (name("K"), kids),
        (name("ParentTree"), reference(parent_tree_oid)),
        (name("ParentTreeNextKey"), Value::Integer(next_key)),
    ];
    if let Some(namespace_oid) = namespace_oid {
        root_entries.push((
            name("Namespaces"),
            Value::Array(vec![reference(namespace_oid)]),
        ));
    }
    table.put(root_oid, Value::Dictionary(root_entries));
    Some(StructureTree {
        root_oid,
        pages_with_structure,
        struct_ids,
        page_first_elem,
        document_oid,
    })
}

/// Add the PDF/A-4f embedded file (`arrolio.txt`, MIME `text/plain`) and
/// return its file specification object number.
fn add_embedded_file(table: &mut ObjectTable) -> i64 {
    let content = b"Arrolio PDF/A-4f embedded file\n".to_vec();
    let stream_oid = table.add(Value::Stream {
        dict: vec![
            (name("Type"), name("EmbeddedFile")),
            (name("Subtype"), Value::name(b"text/plain".to_vec())),
            (
                name("Params"),
                Value::Dictionary(vec![(name("Size"), Value::Integer(content.len() as i64))]),
            ),
        ],
        bytes: content,
    });
    table.add(Value::Dictionary(vec![
        (name("Type"), name("Filespec")),
        (name("F"), pdf_text_string("arrolio.txt")),
        (name("UF"), pdf_text_string("arrolio.txt")),
        (name("AFRelationship"), name("Unspecified")),
        (
            name("EF"),
            Value::Dictionary(vec![
                (name("F"), reference(stream_oid)),
                (name("UF"), reference(stream_oid)),
            ]),
        ),
    ]))
}

/// Add a PDF/A-4 sRGB `OutputIntent` dictionary with the embedded
/// destination ICC profile; returns its object number.
fn add_srgb_output_intent(table: &mut ObjectTable) -> i64 {
    let profile_oid = table.add(Value::Stream {
        dict: vec![(name("N"), Value::Integer(3))],
        bytes: SRGB_ICC_PROFILE.to_vec(),
    });
    let condition = Value::LiteralString(b"sRGB IEC61966-2.1".to_vec());
    table.add(Value::Dictionary(vec![
        (name("Type"), name("OutputIntent")),
        (name("S"), name("GTS_PDFA1")),
        (name("OutputConditionIdentifier"), condition.clone()),
        (name("Info"), condition),
        (
            name("RegistryName"),
            Value::LiteralString(b"http://www.color.org".to_vec()),
        ),
        (name("DestOutputProfile"), reference(profile_oid)),
    ]))
}

struct OutlineNode {
    title: String,
    page_index: usize,
    page_height: f64,
    level: u32,
    /// Optional structure node id (`HeadingEntry::id`) used to target a
    /// structure destination.
    struct_id: Option<String>,
    parent: Option<usize>,
    children: Vec<usize>,
    prev: Option<usize>,
    next: Option<usize>,
}

fn outline_title(heading: &HeadingEntry) -> String {
    match heading.number.as_deref() {
        Some(number) if !number.is_empty() => format!("{number} {}", heading.title),
        _ => heading.title.clone(),
    }
}

fn build_outline_nodes(headings: &[HeadingEntry], pages: &[PdfPage<'_>]) -> Vec<OutlineNode> {
    let mut nodes: Vec<OutlineNode> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for heading in headings {
        let Some(index) = heading
            .page_number
            .checked_sub(1)
            .map(|number| number as usize)
        else {
            continue;
        };
        let Some(page) = pages.get(index) else {
            continue;
        };
        while let Some(&top) = stack.last() {
            if nodes[top].level >= heading.level {
                stack.pop();
            } else {
                break;
            }
        }
        let parent = stack.last().copied();
        let node_index = nodes.len();
        nodes.push(OutlineNode {
            title: outline_title(heading),
            page_index: index,
            page_height: page.height,
            level: heading.level,
            struct_id: heading.id.clone(),
            parent,
            children: Vec::new(),
            prev: None,
            next: None,
        });
        match parent {
            Some(parent_index) => nodes[parent_index].children.push(node_index),
            None => roots.push(node_index),
        }
        stack.push(node_index);
    }
    link_siblings(&mut nodes, &roots);
    let children_lists: Vec<Vec<usize>> = nodes.iter().map(|node| node.children.clone()).collect();
    for children in &children_lists {
        link_siblings(&mut nodes, children);
    }
    nodes
}

fn link_siblings(nodes: &mut [OutlineNode], siblings: &[usize]) {
    for pair in siblings.windows(2) {
        nodes[pair[0]].next = Some(pair[1]);
        nodes[pair[1]].prev = Some(pair[0]);
    }
}

/// Build the `/Outlines` tree from heading entries, nested by heading level
/// (siblings for equal levels, children for deeper levels). Returns the
/// outline root object number, or `None` when no heading resolves to a page.
fn build_outlines(
    table: &mut ObjectTable,
    headings: &[HeadingEntry],
    pages: &[PdfPage<'_>],
    page_oids: &[i64],
    structure: Option<&StructureTree>,
) -> Option<i64> {
    let nodes = build_outline_nodes(headings, pages);
    if nodes.is_empty() {
        return None;
    }

    let root_oid = table.reserve();
    let item_oids: Vec<i64> = nodes.iter().map(|_| table.reserve()).collect();
    let mut counts = vec![0usize; nodes.len()];
    for index in (0..nodes.len()).rev() {
        counts[index] = nodes[index]
            .children
            .iter()
            .map(|child| counts[*child] + 1)
            .sum();
    }
    let roots: Vec<usize> = (0..nodes.len())
        .filter(|index| nodes[*index].parent.is_none())
        .collect();

    for (index, node) in nodes.iter().enumerate() {
        let mut entries = vec![
            (name("Type"), name("Outlines")),
            (name("Title"), pdf_text_string(&node.title)),
            (
                name("Parent"),
                reference(
                    node.parent
                        .map(|parent| item_oids[parent])
                        .unwrap_or(root_oid),
                ),
            ),
        ];
        if let Some(prev) = node.prev {
            entries.push((name("Prev"), reference(item_oids[prev])));
        }
        if let Some(next) = node.next {
            entries.push((name("Next"), reference(item_oids[next])));
        }
        let page_destination = Value::Array(vec![
            reference(page_oids[node.page_index]),
            name("XYZ"),
            Value::Integer(0),
            real(node.page_height),
            Value::Null,
        ]);
        let structure_target = structure.and_then(|structure| {
            node.struct_id
                .as_deref()
                .and_then(|id| structure.struct_ids.get(id).copied())
                .or_else(|| structure.page_first_elem.get(&node.page_index).copied())
                .or(structure.document_oid)
        });
        let destination = match structure_target {
            Some(elem_oid) => Value::Dictionary(vec![
                (name("D"), page_destination),
                (
                    name("SD"),
                    Value::Array(vec![reference(elem_oid), name("Fit")]),
                ),
            ]),
            None => page_destination,
        };
        entries.push((name("Dest"), destination));
        if !node.children.is_empty() {
            let first = node.children[0];
            let last = *node.children.last().unwrap_or(&first);
            entries.push((name("First"), reference(item_oids[first])));
            entries.push((name("Last"), reference(item_oids[last])));
            entries.push((name("Count"), Value::Integer(counts[index] as i64)));
        }
        table.put(item_oids[index], Value::Dictionary(entries));
    }

    let first = roots[0];
    let last = *roots.last().unwrap_or(&first);
    table.put(
        root_oid,
        Value::Dictionary(vec![
            (name("Type"), name("Outlines")),
            (name("First"), reference(item_oids[first])),
            (name("Last"), reference(item_oids[last])),
            (name("Count"), Value::Integer(nodes.len() as i64)),
        ]),
    );
    Some(root_oid)
}

fn build_info(table: &mut ObjectTable, metadata: Option<&DocumentMetadata>) -> i64 {
    let mut entries: Vec<(Value, Value)> = Vec::new();
    if let Some(title) = metadata.and_then(|metadata| metadata.title.as_deref()) {
        entries.push((name("Title"), pdf_text_string(title)));
    }
    if let Some(author) = metadata.and_then(|metadata| metadata.author.as_deref()) {
        entries.push((name("Author"), pdf_text_string(author)));
    }
    let creator = metadata
        .and_then(|metadata| metadata.creator_tool.as_deref())
        .unwrap_or(DEFAULT_CREATOR_TOOL);
    entries.push((name("Creator"), pdf_text_string(creator)));
    let producer = metadata
        .and_then(|metadata| metadata.producer.as_deref())
        .unwrap_or(DEFAULT_PRODUCER);
    entries.push((name("Producer"), pdf_text_string(producer)));
    if let Some(created) = metadata.and_then(|metadata| metadata.created_at.as_deref()) {
        entries.push((name("CreationDate"), pdf_text_string(created)));
    }
    if let Some(modified) = metadata.and_then(|metadata| metadata.modified_at.as_deref()) {
        entries.push((name("ModDate"), pdf_text_string(modified)));
    }
    table.add(Value::Dictionary(entries))
}

fn build_xmp(metadata: Option<&DocumentMetadata>, conformance: PdfConformance) -> String {
    let title = metadata.and_then(|metadata| metadata.title.as_deref());
    let author = metadata.and_then(|metadata| metadata.author.as_deref());
    let mut descriptions = String::new();
    if title.is_some() || author.is_some() {
        let mut inner = String::new();
        if let Some(title) = title {
            inner.push_str(&format!(
                "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>",
                escape_xml(title)
            ));
        }
        if let Some(author) = author {
            inner.push_str(&format!(
                "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>",
                escape_xml(author)
            ));
        }
        descriptions.push_str(&format!(
            "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">{inner}</rdf:Description>"
        ));
    }
    let producer = metadata
        .and_then(|metadata| metadata.producer.as_deref())
        .unwrap_or(DEFAULT_PRODUCER);
    descriptions.push_str(&format!(
        "<rdf:Description rdf:about=\"\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"><pdf:Producer>{}</pdf:Producer></rdf:Description>",
        escape_xml(producer)
    ));
    let creator_tool = metadata
        .and_then(|metadata| metadata.creator_tool.as_deref())
        .unwrap_or(DEFAULT_CREATOR_TOOL);
    let mut xmp_inner = format!(
        "<xmp:CreatorTool>{}</xmp:CreatorTool>",
        escape_xml(creator_tool)
    );
    if let Some(created) = metadata.and_then(|metadata| metadata.created_at.as_deref()) {
        xmp_inner.push_str(&format!(
            "<xmp:CreateDate>{}</xmp:CreateDate>",
            escape_xml(created)
        ));
    }
    if let Some(modified) = metadata.and_then(|metadata| metadata.modified_at.as_deref()) {
        xmp_inner.push_str(&format!(
            "<xmp:ModifyDate>{}</xmp:ModifyDate>",
            escape_xml(modified)
        ));
    }
    descriptions.push_str(&format!(
        "<rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">{xmp_inner}</rdf:Description>"
    ));
    match conformance {
        PdfConformance::PdfA4 | PdfConformance::PdfA4f | PdfConformance::PdfA4e => {
            let mut inner =
                String::from("<pdfaid:part>4</pdfaid:part><pdfaid:rev>2020</pdfaid:rev>");
            match conformance {
                PdfConformance::PdfA4f => {
                    inner.push_str("<pdfaid:conformance>F</pdfaid:conformance>");
                }
                PdfConformance::PdfA4e => {
                    inner.push_str("<pdfaid:conformance>E</pdfaid:conformance>");
                }
                _ => {}
            }
            descriptions.push_str(&format!(
                "<rdf:Description rdf:about=\"\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">{inner}</rdf:Description>"
            ));
        }
        PdfConformance::PdfUa2 | PdfConformance::WtpdfAccessibility => {
            descriptions.push_str(
                "<rdf:Description rdf:about=\"\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"><pdfuaid:part>2</pdfuaid:part><pdfuaid:rev>2024</pdfuaid:rev></rdf:Description>",
            );
        }
        PdfConformance::None | PdfConformance::WtpdfReuse => {}
    }
    if matches!(
        conformance,
        PdfConformance::WtpdfReuse | PdfConformance::WtpdfAccessibility
    ) {
        let uri = if matches!(conformance, PdfConformance::WtpdfReuse) {
            "http://pdfa.org/declarations/wtpdf#reuse1.0"
        } else {
            "http://pdfa.org/declarations/wtpdf#accessibility1.0"
        };
        descriptions.push_str(&format!(
            "<rdf:Description rdf:about=\"\" xmlns:pdfd=\"http://pdfa.org/declarations/\"><pdfd:declarations><rdf:Bag><rdf:li rdf:parseType=\"Resource\"><pdfd:conformsTo>{uri}</pdfd:conformsTo></rdf:li></rdf:Bag></pdfd:declarations></rdf:Description>"
        ));
    }
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{descriptions}</rdf:RDF></x:xmpmeta>\n\
         <?xpacket end=\"w\"?>"
    )
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Encode a PDF text string: plain literal bytes when ASCII, otherwise
/// UTF-16BE with a BOM byte order mark as a hex string (PDF 1.7 §7.9.2.2).
fn pdf_text_string(text: &str) -> Value {
    if text.is_ascii() {
        return Value::LiteralString(text.as_bytes().to_vec());
    }
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFE, 0xFF]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Value::HexString(bytes)
}
