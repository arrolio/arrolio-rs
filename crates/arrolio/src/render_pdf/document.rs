//! Multi-page PDF document assembly: the `/Pages` tree, shared font
//! dictionary, tagged structure tree (`/StructTreeRoot` + `/ParentTree`),
//! `/Outlines` built from recorded headings, `/Info` and the XMP
//! `/Metadata` stream.

use std::collections::{BTreeMap, BTreeSet};

use claricle_pdf::model::{Document, Object, Value};

use crate::diagnostics::Diagnostic;
use crate::error::Result;
use crate::flow_context::HeadingEntry;
use crate::pps::PagePresentation;

use super::{
    assemble, prepare_embedded_fonts, render_page, EmbeddedFontRecord, FontRegistry, ImageRegistry,
    LinkAnnotation, RenderOptions, RenderReport, RenderedPage,
};

const DEFAULT_PRODUCER: &str = "arrolio";
const DEFAULT_CREATOR_TOOL: &str = "arrolio";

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
}

/// Render a sequence of PPS pages as one multi-page PDF document.
///
/// The catalog references the `/Pages` tree, the structure tree (built from
/// the `BeginMarkedContent` ops when present), the outline tree (built from
/// `headings`), and the XMP metadata stream; the trailer references the
/// `/Info` dictionary.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the claricle serializer fails.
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
/// the claricle serializer fails.
pub fn render_document_with_report(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
) -> Result<RenderReport> {
    render_document_with_options_and_report(pages, metadata, headings, &RenderOptions::default())
}

/// Render a sequence of PPS pages as one multi-page PDF document with
/// embedding options.
///
/// When [`RenderOptions::font_paths`] supplies TrueType files for fonts
/// used by the pages, each font is subset and embedded as a
/// Type0/CIDFontType2 Identity-H font. Raster image draws are embedded as
/// XObject images.
///
/// # Errors
///
/// Returns [`crate::error::ModelError::Validation`] when any page size is
/// not a finite positive number, and [`crate::error::ModelError::Pdf`] when
/// the claricle serializer fails.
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
/// the claricle serializer fails.
pub fn render_document_with_options_and_report(
    pages: &[PdfPage<'_>],
    metadata: Option<&DocumentMetadata>,
    headings: &[HeadingEntry],
    options: &RenderOptions,
) -> Result<RenderReport> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let embedded = prepare_embedded_fonts(pages, &options.font_paths, &mut diagnostics);
    let mut fonts = FontRegistry::new();
    let mut images = ImageRegistry::new();
    let mut rendered: Vec<RenderedPage> = Vec::with_capacity(pages.len());
    for page in pages {
        rendered.push(render_page(
            page.presentation,
            page.width,
            page.height,
            &mut fonts,
            &mut images,
            &embedded,
            &mut diagnostics,
        )?);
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
    for (resource, base) in fonts.entries() {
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
    for image in images.entries() {
        let oid = table.add(Value::Stream {
            dict: image.dict.clone(),
            bytes: image.bytes.clone(),
        });
        xobject_oids.insert(image.resource.clone(), oid);
    }

    let mut page_annot_refs: Vec<Vec<Value>> = Vec::with_capacity(rendered.len());
    for page in &rendered {
        let mut refs = Vec::new();
        for annotation in &page.annotations {
            refs.push(reference(add_annotation(&mut table, annotation)));
        }
        page_annot_refs.push(refs);
    }

    let (struct_tree_oid, pages_with_structure) =
        build_structure_tree(&mut table, pages, &page_oids);
    let outlines_oid = build_outlines(&mut table, headings, pages, &page_oids);

    let info_oid = build_info(&mut table, metadata);
    let metadata_oid = table.add(Value::Stream {
        dict: vec![
            (name("Type"), name("Metadata")),
            (name("Subtype"), name("XML")),
        ],
        bytes: build_xmp(metadata).into_bytes(),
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
            for image in images.entries() {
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
        }
        if pages_with_structure.contains(&index) {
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
    if let Some(root_oid) = struct_tree_oid {
        catalog_entries.push((name("StructTreeRoot"), reference(root_oid)));
        catalog_entries.push((
            name("MarkInfo"),
            Value::Dictionary(vec![(name("Marked"), Value::Boolean(true))]),
        ));
    }
    if let Some(outlines_oid) = outlines_oid {
        catalog_entries.push((name("Outlines"), reference(outlines_oid)));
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
    document.trailer = Some(Value::Dictionary(vec![
        (name("Root"), reference(catalog_oid)),
        (name("Info"), reference(info_oid)),
        (name("Size"), Value::Integer(size)),
    ]));
    let bytes = assemble(&document)?;
    Ok(RenderReport { bytes, diagnostics })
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
        (name("Ascent"), Value::Integer(embedded.ascent)),
        (name("Descent"), Value::Integer(embedded.descent)),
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

fn add_annotation(table: &mut ObjectTable, annotation: &LinkAnnotation) -> i64 {
    let [x1, y1, x2, y2] = annotation.rect;
    table.add(Value::Dictionary(vec![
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
        (
            name("A"),
            Value::Dictionary(vec![
                (name("S"), name("URI")),
                (name("URI"), Value::LiteralString(annotation.uri.clone())),
            ]),
        ),
    ]))
}

struct StructEntry {
    tag: String,
    page_index: usize,
    mcid: u32,
}

fn collect_struct_entries(pages: &[PdfPage<'_>]) -> Vec<StructEntry> {
    let mut entries = Vec::new();
    for (page_index, page) in pages.iter().enumerate() {
        for op in &page.presentation.ops {
            if let crate::pps::Op::BeginMarkedContent { tag, mcid, .. } = op {
                entries.push(StructEntry {
                    tag: tag.clone(),
                    page_index,
                    mcid: *mcid,
                });
            }
        }
    }
    entries
}

/// Map a marked-content tag / PSM role to a standard PDF structure type
/// (mirroring Ruby `StructureTreeBuilder::STRUCT_TYPES`). Unknown tags fall
/// back to `P`, matching Ruby's `STRUCT_TYPES.fetch(type, :P)`.
fn structure_type_for(tag: &str) -> String {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return "P".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    for (role, standard) in STRUCT_TYPES {
        if lower == *role || lower == standard.to_ascii_lowercase() {
            return (*standard).to_string();
        }
    }
    "P".to_string()
}

/// Standard PDF structure types from PDF 1.7 Table 10.20 keyed by PSM role.
const STRUCT_TYPES: &[(&str, &str)] = &[
    ("document", "Document"),
    ("part", "Part"),
    ("section", "Sect"),
    ("heading", "H"),
    ("heading1", "H1"),
    ("heading2", "H2"),
    ("heading3", "H3"),
    ("heading4", "H4"),
    ("heading5", "H5"),
    ("heading6", "H6"),
    ("paragraph", "P"),
    ("text", "P"),
    ("table", "Table"),
    ("table_row", "TR"),
    ("table_header", "TH"),
    ("table_data", "TD"),
    ("list", "L"),
    ("list_item", "LI"),
    ("figure", "Figure"),
    ("caption", "Caption"),
    ("footnote", "Footnote"),
    ("link", "Link"),
    ("quote", "BlockQuote"),
    ("code", "Code"),
];

/// Build the tagged structure tree: one `/StructElem` per marked-content
/// occurrence (flat tree, parented to the `/StructTreeRoot`), plus the
/// `/ParentTree` number tree mapping each page's MCIDs to their elements.
/// Returns the root object number and the set of pages carrying
/// `StructParents` entries.
fn build_structure_tree(
    table: &mut ObjectTable,
    pages: &[PdfPage<'_>],
    page_oids: &[i64],
) -> (Option<i64>, BTreeSet<usize>) {
    let entries = collect_struct_entries(pages);
    if entries.is_empty() {
        return (None, BTreeSet::new());
    }

    let root_oid = table.reserve();
    let elem_oids: Vec<i64> = entries.iter().map(|_| table.reserve()).collect();

    let mut per_page: BTreeMap<usize, BTreeMap<u32, i64>> = BTreeMap::new();
    for (entry, oid) in entries.iter().zip(elem_oids.iter()) {
        per_page
            .entry(entry.page_index)
            .or_default()
            .insert(entry.mcid, *oid);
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
    let parent_tree_oid = table.add(Value::Dictionary(vec![(name("Nums"), Value::Array(nums))]));

    for (entry, oid) in entries.iter().zip(elem_oids.iter()) {
        let struct_type = structure_type_for(&entry.tag);
        table.put(
            *oid,
            Value::Dictionary(vec![
                (name("Type"), name("StructElem")),
                (name("S"), Value::name(struct_type.into_bytes())),
                (name("P"), reference(root_oid)),
                (name("Pg"), reference(page_oids[entry.page_index])),
                (name("K"), Value::Integer(i64::from(entry.mcid))),
            ]),
        );
    }

    table.put(
        root_oid,
        Value::Dictionary(vec![
            (name("Type"), name("StructTreeRoot")),
            (
                name("K"),
                Value::Array(elem_oids.iter().map(|oid| reference(*oid)).collect()),
            ),
            (name("ParentTree"), reference(parent_tree_oid)),
            (
                name("ParentTreeNextKey"),
                Value::Integer(pages.len() as i64),
            ),
        ]),
    );
    (Some(root_oid), pages_with_structure)
}

struct OutlineNode {
    title: String,
    page_index: usize,
    page_height: f64,
    level: u32,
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
        entries.push((
            name("Dest"),
            Value::Array(vec![
                reference(page_oids[node.page_index]),
                name("XYZ"),
                Value::Integer(0),
                real(node.page_height),
                Value::Null,
            ]),
        ));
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

fn build_xmp(metadata: Option<&DocumentMetadata>) -> String {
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
