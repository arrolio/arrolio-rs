//! Web Publication manifest (JSON-LD) for the streamed projection.
//!
//! A manifest is a pure projection of the [`Content`] model — like the
//! reflowable HTML and EPUB renderers it never reads PSM/PPS geometry. The
//! reading order, resources, metadata and nested table of contents are
//! derived deterministically from the document, so repeated runs are
//! byte-identical.

use serde_json::{json, Map, Value};

use crate::canonical::canonical_json;
use crate::content::Content;
use crate::epub::EpubMetadata;
use crate::error::Result;
use crate::render_html::collect_headings;

/// `@context` of the Readium Web Publication manifest.
pub const WEBPUB_CONTEXT: &str = "https://readium.org/webpub-manifest/context.jsonld";
/// Reading-order document packaged next to the manifest.
pub const CONTENT_HREF: &str = "content.xhtml";
/// Stylesheet packaged next to the manifest.
pub const STYLE_HREF: &str = "style.css";
/// File name of the manifest itself (the self link target).
pub const MANIFEST_HREF: &str = "manifest.jsonld";

struct TocNode {
    href: String,
    title: String,
    level: u32,
    children: Vec<TocNode>,
}

/// Renders the Web Publication manifest for a [`Content`] document as
/// canonical (sorted-key pretty) JSON with a trailing newline.
pub fn render_manifest(content: &Content) -> Result<String> {
    let metadata = EpubMetadata::from_content(content);
    let mut manifest = Map::new();
    manifest.insert("@context".to_string(), json!(WEBPUB_CONTEXT));
    manifest.insert(
        "metadata".to_string(),
        json!({
            "@type": "http://schema.org/Book",
            "title": metadata.title,
            "identifier": metadata.identifier,
            "language": metadata.language,
            "modified": metadata.modified,
        }),
    );
    manifest.insert(
        "readingOrder".to_string(),
        json!([{ "href": CONTENT_HREF, "type": "text/html" }]),
    );
    manifest.insert(
        "resources".to_string(),
        json!([{ "href": STYLE_HREF, "type": "text/css" }]),
    );
    let toc = toc_entries(content);
    if !toc.is_empty() {
        manifest.insert("toc".to_string(), Value::Array(toc));
    }
    manifest.insert(
        "links".to_string(),
        json!([{ "rel": "self", "href": MANIFEST_HREF, "type": "application/webpub+json" }]),
    );

    let mut text = canonical_json(&Value::Object(manifest))?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn toc_entries(content: &Content) -> Vec<Value> {
    let mut roots: Vec<TocNode> = Vec::new();
    let mut stack: Vec<TocNode> = Vec::new();
    for heading in collect_headings(content) {
        let node = TocNode {
            href: format!("{CONTENT_HREF}#{}", heading.id),
            title: heading.title,
            level: heading.level,
            children: Vec::new(),
        };
        while let Some(top) = stack.last() {
            if top.level < node.level {
                break;
            }
            let finished = stack.pop().expect("stack is non-empty");
            close_node(&mut stack, &mut roots, finished);
        }
        stack.push(node);
    }
    while let Some(finished) = stack.pop() {
        close_node(&mut stack, &mut roots, finished);
    }
    roots.iter().map(node_to_value).collect()
}

fn close_node(stack: &mut [TocNode], roots: &mut Vec<TocNode>, finished: TocNode) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(finished),
        None => roots.push(finished),
    }
}

fn node_to_value(node: &TocNode) -> Value {
    let mut map = Map::new();
    map.insert("href".to_string(), json!(node.href));
    map.insert("title".to_string(), json!(node.title));
    if !node.children.is_empty() {
        map.insert(
            "children".to_string(),
            Value::Array(node.children.iter().map(node_to_value).collect()),
        );
    }
    Value::Object(map)
}
