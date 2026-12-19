//! XSL-FO 1.1 front end (first Rust slice, mirroring Ruby
//! `Arrolio::Frontend::Fo::Compiler`): `fo:simple-page-master` compiles to
//! `PageMaster`s and `fo:block` elements compile to `TextFlowable`s.
//! Unsupported elements/properties/vendor extensions emit typed
//! ARO-FO-001/002/003 diagnostics. XML parsing rides libleptris through
//! the `leptris` crate's SAX face.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use leptris::sax;

use crate::common::{Alignment, BoxEdges, Length};
use crate::diagnostics::{Diagnostic, Severity};
use crate::flowables::{TextFlowable, TextStyle};
use crate::layoutspec::{
    LayoutSpec, Margins, PageMaster, PageSize, PageSizeName, RegionSide, RegionSpec,
};
use crate::textlayout::ParagraphRun;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Element {
    prefix: String,
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
struct TreeBuilder {
    stack: Vec<Element>,
    root: Option<Element>,
}

impl TreeBuilder {
    fn start(&mut self, qname: &str, attributes: &[(String, String)]) {
        let (prefix, name) = match qname.split_once(':') {
            Some((prefix, name)) => (prefix.to_string(), name.to_string()),
            None => (String::new(), qname.to_string()),
        };
        let attributes = attributes
            .iter()
            .filter(|(key, _)| !key.starts_with("xmlns"))
            .cloned()
            .collect();
        self.stack.push(Element {
            prefix,
            name,
            attributes,
            children: Vec::new(),
        });
    }

    fn text(&mut self, text: &str) {
        if let Some(parent) = self.stack.last_mut() {
            if !text.is_empty() {
                parent.children.push(Node::Text(text.to_string()));
            }
        }
    }

    fn end(&mut self) {
        if let Some(element) = self.stack.pop() {
            if let Some(parent) = self.stack.last_mut() {
                parent.children.push(Node::Element(element));
            } else {
                self.root = Some(element);
            }
        }
    }
}

fn parse_xml(xml: &str) -> Result<Element, crate::error::ModelError> {
    let builder = Rc::new(RefCell::new(TreeBuilder::default()));
    let mut handler = sax::Handler::default();
    {
        let builder = Rc::clone(&builder);
        handler.start_element = Some(Box::new(move |qname, attributes| {
            builder.borrow_mut().start(qname, attributes);
        }));
    }
    {
        let builder = Rc::clone(&builder);
        handler.end_element = Some(Box::new(move |_| builder.borrow_mut().end()));
    }
    {
        let builder = Rc::clone(&builder);
        handler.characters = Some(Box::new(move |text| builder.borrow_mut().text(text)));
    }
    {
        let builder = Rc::clone(&builder);
        handler.cdata = Some(Box::new(move |text| builder.borrow_mut().text(text)));
    }
    sax::parse(xml.as_bytes(), &mut handler).map_err(|error| {
        crate::error::ModelError::Validation(format!("FO front end could not parse XML: {error}"))
    })?;
    let mut builder = builder.borrow_mut();
    builder.root.take().ok_or_else(|| {
        crate::error::ModelError::Validation("FO front end expects an fo:root document".to_string())
    })
}

#[derive(Debug, Clone)]
pub struct FoCompile {
    pub layout_spec: LayoutSpec,
    pub flowables: Vec<TextFlowable>,
    pub default_page_master: String,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn compile(xml: &str) -> Result<FoCompile, crate::error::ModelError> {
    let root = parse_xml(xml)?;
    if root.name != "root" {
        return Err(crate::error::ModelError::Validation(
            "FO front end expects an fo:root document".to_string(),
        ));
    }
    let mut context = Context::default();
    for child in &root.children {
        if let Node::Element(element) = child {
            match element.name.as_str() {
                "layout-master-set" => {
                    for master in &element.children {
                        if let Node::Element(master) = master {
                            if master.name == "simple-page-master" {
                                context.compile_page_master(master);
                            } else {
                                context.unsupported_element(master);
                            }
                        }
                    }
                }
                "page-sequence" => context.compile_page_sequence(element),
                other => context.diagnose(
                    "ARO-FO-001",
                    format!("Unsupported XSL-FO element <fo:{other}>"),
                ),
            }
        }
    }
    let default_page_master = context
        .page_master_reference
        .clone()
        .filter(|name| context.templates.contains_key(name))
        .or_else(|| context.templates.keys().next().cloned())
        .ok_or_else(|| {
            crate::error::ModelError::Validation(
                "FO front end found no fo:simple-page-master".to_string(),
            )
        })?;
    let layout_spec = LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: context.templates,
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    };
    Ok(FoCompile {
        layout_spec,
        flowables: context.flowables,
        default_page_master,
        diagnostics: context.diagnostics,
    })
}

#[derive(Default)]
struct Context {
    templates: BTreeMap<String, PageMaster>,
    flowables: Vec<TextFlowable>,
    page_master_reference: Option<String>,
    diagnostics: Vec<Diagnostic>,
}

impl Context {
    fn diagnose(&mut self, code: &str, message: String) {
        if let Ok(diagnostic) = Diagnostic::new(code, Severity::Warning, message) {
            self.diagnostics.push(diagnostic);
        }
    }

    fn unsupported_element(&mut self, element: &Element) {
        let name = if element.prefix.is_empty() {
            format!("fo:{}", element.name)
        } else {
            format!("{}:{}", element.prefix, element.name)
        };
        let code = if !element.prefix.is_empty() && element.prefix != "fo" {
            "ARO-FO-003"
        } else {
            "ARO-FO-001"
        };
        self.diagnose(code, format!("Unsupported XSL-FO element <{name}>"));
    }

    fn check_attributes(&mut self, element: &Element, allowed: &[&str]) {
        for (key, _) in &element.attributes {
            if let Some((prefix, _)) = key.split_once(':') {
                if !prefix.is_empty() && prefix != "fo" {
                    self.diagnose(
                        "ARO-FO-003",
                        format!("Unsupported XSL-FO vendor extension attribute {key}"),
                    );
                }
                continue;
            }
            if !allowed.contains(&key.as_str()) {
                self.diagnose(
                    "ARO-FO-002",
                    format!("Unsupported XSL-FO property {key} on <fo:{}>", element.name),
                );
            }
        }
    }

    fn compile_page_master(&mut self, element: &Element) {
        let name = element.attr("master-name").unwrap_or("page").to_string();
        let size = match (
            element.attr("page-width").and_then(length),
            element.attr("page-height").and_then(length),
        ) {
            (Some(width), Some(height)) => PageSize::Custom(crate::common::Size { width, height }),
            _ => PageSize::Named(PageSizeName::Letter),
        };
        let shorthand = element.attr("margin").and_then(length).unwrap_or(0.0);
        let side = |key: &str| element.attr(key).and_then(length).unwrap_or(shorthand);
        let mut edges = BoxEdges {
            top: Some(Length::Float(side("margin-top"))),
            right: Some(Length::Float(side("margin-right"))),
            bottom: Some(Length::Float(side("margin-bottom"))),
            left: Some(Length::Float(side("margin-left"))),
            start: None,
            end: None,
        };
        let mut regions = BTreeMap::new();
        regions.insert(
            "body".to_string(),
            RegionSpec {
                name: "body".to_string(),
                side: Some(RegionSide::Body),
                extent: None,
                margin: None,
                alignment: None,
            },
        );
        for child in &element.children {
            let Node::Element(region) = child else {
                continue;
            };
            let Some(side) = (match region.name.as_str() {
                "region-body" => None,
                "region-before" => Some(RegionSide::Before),
                "region-after" => Some(RegionSide::After),
                "region-start" => Some(RegionSide::Start),
                "region-end" => Some(RegionSide::End),
                _ => {
                    self.unsupported_element(region);
                    continue;
                }
            }) else {
                // region-body margins shrink the body region: added to page margins.
                let body_shorthand = region.attr("margin").and_then(length).unwrap_or(0.0);
                let add = |edge: &mut Option<Length>, key: &str| {
                    let value = region.attr(key).and_then(length).unwrap_or(body_shorthand);
                    let current = edge
                        .as_ref()
                        .and_then(crate::geometry::length_to_pt)
                        .unwrap_or(0.0);
                    *edge = Some(Length::Float(current + value));
                };
                add(&mut edges.top, "margin-top");
                add(&mut edges.right, "margin-right");
                add(&mut edges.bottom, "margin-bottom");
                add(&mut edges.left, "margin-left");
                self.check_attributes(
                    region,
                    &[
                        "region-name",
                        "margin",
                        "margin-top",
                        "margin-right",
                        "margin-bottom",
                        "margin-left",
                    ],
                );
                continue;
            };
            let extent = region.attr("extent").and_then(length).unwrap_or(0.0);
            let side_name = match side {
                RegionSide::Before => "before",
                RegionSide::After => "after",
                RegionSide::Start => "start",
                _ => "end",
            };
            regions.insert(
                side_name.to_string(),
                RegionSpec {
                    name: side_name.to_string(),
                    side: Some(side),
                    extent: Some(Length::Float(extent)),
                    margin: None,
                    alignment: None,
                },
            );
            self.check_attributes(region, &["region-name", "extent"]);
        }
        self.check_attributes(
            element,
            &[
                "master-name",
                "page-width",
                "page-height",
                "margin",
                "margin-top",
                "margin-right",
                "margin-bottom",
                "margin-left",
            ],
        );
        self.templates.insert(
            name,
            PageMaster {
                size,
                margins: Margins::Edges(edges),
                bleed: None,
                regions,
                columns: None,
                character_grid: None,
            },
        );
    }

    fn compile_page_sequence(&mut self, element: &Element) {
        if let Some(reference) = element.attr("master-reference") {
            self.page_master_reference
                .get_or_insert_with(|| reference.to_string());
        }
        self.check_attributes(element, &["master-reference"]);
        for child in &element.children {
            let Node::Element(flow) = child else { continue };
            if flow.name != "flow" {
                self.unsupported_element(flow);
                continue;
            }
            self.check_attributes(flow, &["flow-name"]);
            for item in &flow.children {
                let Node::Element(block) = item else { continue };
                if block.name == "block" {
                    self.compile_block(block);
                } else {
                    self.unsupported_element(block);
                }
            }
        }
    }

    fn compile_block(&mut self, block: &Element) {
        let mut style = TextStyle::default();
        for (key, value) in &block.attributes {
            if key.contains(':') {
                self.diagnose(
                    "ARO-FO-003",
                    format!("Unsupported XSL-FO vendor extension attribute {key}"),
                );
                continue;
            }
            match key.as_str() {
                "font-family" => style.font_name = value.clone(),
                "font-size" => match length(value) {
                    Some(size) => style.font_size = size,
                    None => self.diagnose(
                        "ARO-FO-002",
                        format!("Unsupported XSL-FO property font-size=\"{value}\" on <fo:block>"),
                    ),
                },
                "text-align" => match value.as_str() {
                    "left" | "start" => style.align = Alignment::Left,
                    "right" | "end" => style.align = Alignment::Right,
                    "center" => style.align = Alignment::Center,
                    "justify" => style.align = Alignment::Justify,
                    other => self.diagnose(
                        "ARO-FO-002",
                        format!("Unsupported XSL-FO property text-align=\"{other}\" on <fo:block>"),
                    ),
                },
                "space-before" => match length(value) {
                    Some(value) => style.margin_top = value,
                    None => self.diagnose(
                        "ARO-FO-002",
                        format!(
                            "Unsupported XSL-FO property space-before=\"{value}\" on <fo:block>"
                        ),
                    ),
                },
                "space-after" => match length(value) {
                    Some(value) => style.margin_bottom = value,
                    None => self.diagnose(
                        "ARO-FO-002",
                        format!(
                            "Unsupported XSL-FO property space-after=\"{value}\" on <fo:block>"
                        ),
                    ),
                },
                other => self.diagnose(
                    "ARO-FO-002",
                    format!("Unsupported XSL-FO property {other} on <fo:block>"),
                ),
            }
        }
        let mut text = String::new();
        self.collect_text(block, &mut text);
        let trimmed = collapse_and_trim(&text);
        if !trimmed.is_empty() {
            let run = ParagraphRun {
                text: trimmed,
                font: Some(style.font_name.clone()),
                font_size: style.font_size,
                font_size_scale: 1.0,
                character_spacing: 0.0,
                word_spacing: 0.0,
                fill_color: style.fill_color.clone(),
                underline: style.underline,
                overline: style.overline,
                emphasis_dot: style.emphasis_dot,
                wavy: style.wavy,
                side_line: style.side_line.clone(),
                baseline_shift: None,
                href: None,
                direction: None,
            };
            self.flowables.push(TextFlowable::new(vec![run], style));
        }
    }

    fn collect_text(&mut self, element: &Element, out: &mut String) {
        for child in &element.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Element(node) => {
                    if node.name == "inline" && (node.prefix.is_empty() || node.prefix == "fo") {
                        self.collect_text(node, out);
                    } else {
                        self.unsupported_element(node);
                    }
                }
            }
        }
    }
}

fn collapse_and_trim(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn length(raw: &str) -> Option<f64> {
    let text = raw.trim();
    let (number, factor) = if let Some(value) = text.strip_suffix("mm") {
        (value, 2.83464567)
    } else if let Some(value) = text.strip_suffix("cm") {
        (value, 28.3464567)
    } else if let Some(value) = text.strip_suffix("in") {
        (value, 72.0)
    } else if let Some(value) = text.strip_suffix("pt") {
        (value, 1.0)
    } else if let Some(value) = text.strip_suffix("pc") {
        (value, 12.0)
    } else if let Some(value) = text.strip_suffix("px") {
        (value, 0.75)
    } else {
        (text, 1.0)
    };
    number.parse::<f64>().ok().map(|value| value * factor)
}
