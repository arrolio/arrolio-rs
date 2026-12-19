//! Minimal XML reader shared by the front ends: elements, attributes and
//! text nodes. Comments, declarations, processing instructions and CDATA
//! are handled; namespace prefixes are split from local names; character
//! references are decoded in text and attribute values.

use crate::error::ModelError;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub prefix: String,
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

pub fn parse(xml: &str) -> Result<Element, ModelError> {
    let chars: Vec<char> = xml.chars().collect();
    let mut index = 0usize;
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    while index < chars.len() {
        if chars[index] == '<' {
            if chars.get(index + 1) == Some(&'?') {
                index = skip_until(&chars, index, "?>");
            } else if chars[index..].starts_with(&['<', '!', '-', '-']) {
                index = skip_until(&chars, index, "-->");
            } else if chars[index..].starts_with(&['<', '!', '[', 'C', 'D', 'A', 'T', 'A', '[']) {
                let content_start = index + 9;
                let (content_end, next) = match find_cdata_end(&chars, content_start) {
                    Some((content_end, next)) => (content_end, next),
                    None => (chars.len(), chars.len()),
                };
                let text: String = chars[content_start..content_end].iter().collect();
                if let Some(parent) = stack.last_mut() {
                    if !text.is_empty() {
                        parent.children.push(Node::Text(text));
                    }
                }
                index = next;
            } else if chars.get(index + 1) == Some(&'!') {
                index = skip_until(&chars, index, ">");
            } else if chars.get(index + 1) == Some(&'/') {
                index += 2;
                while index < chars.len() && chars[index] != '>' {
                    index += 1;
                }
                index += 1;
                if let Some(element) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(Node::Element(element));
                    } else {
                        root = Some(element);
                    }
                }
            } else {
                index += 1;
                let name_start = index;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && chars[index] != '>'
                    && chars[index] != '/'
                {
                    index += 1;
                }
                let qualified: String = chars[name_start..index].iter().collect();
                let (prefix, name) = match qualified.split_once(':') {
                    Some((prefix, name)) => (prefix.to_string(), name.to_string()),
                    None => (String::new(), qualified.clone()),
                };
                let mut attributes = Vec::new();
                loop {
                    while index < chars.len() && chars[index].is_whitespace() {
                        index += 1;
                    }
                    if index >= chars.len() || chars[index] == '>' || chars[index] == '/' {
                        break;
                    }
                    let key_start = index;
                    while index < chars.len()
                        && chars[index] != '='
                        && !chars[index].is_whitespace()
                    {
                        index += 1;
                    }
                    let key: String = chars[key_start..index].iter().collect();
                    while index < chars.len()
                        && (chars[index] == '=' || chars[index].is_whitespace())
                    {
                        index += 1;
                    }
                    if index < chars.len() && (chars[index] == '"' || chars[index] == '\'') {
                        let quote = chars[index];
                        index += 1;
                        let value_start = index;
                        while index < chars.len() && chars[index] != quote {
                            index += 1;
                        }
                        let value: String = chars[value_start..index].iter().collect();
                        index += 1;
                        if !key.starts_with("xmlns") {
                            attributes.push((key, decode_entities(&value)));
                        }
                    }
                }
                let self_closing = index < chars.len() && chars[index] == '/';
                if index < chars.len() && chars[index] == '/' {
                    index += 1;
                }
                if index < chars.len() && chars[index] == '>' {
                    index += 1;
                }
                let element = Element {
                    prefix,
                    name,
                    attributes,
                    children: Vec::new(),
                };
                if self_closing {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(Node::Element(element));
                    } else {
                        root = Some(element);
                    }
                } else {
                    stack.push(element);
                }
            }
        } else {
            let text_start = index;
            while index < chars.len() && chars[index] != '<' {
                index += 1;
            }
            let raw: String = chars[text_start..index].iter().collect();
            if !raw.is_empty() {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Text(decode_entities(&raw)));
                }
            }
        }
    }
    root.ok_or_else(|| ModelError::Validation("invalid XML: no root element".to_string()))
}

fn skip_until(chars: &[char], start: usize, terminator: &str) -> usize {
    let term: Vec<char> = terminator.chars().collect();
    let mut index = start;
    while index + term.len() <= chars.len() {
        if chars[index..index + term.len()] == term[..] {
            return index + term.len();
        }
        index += 1;
    }
    chars.len()
}

fn find_cdata_end(chars: &[char], start: usize) -> Option<(usize, usize)> {
    let mut index = start;
    while index + 3 <= chars.len() {
        if chars[index] == ']' && chars[index + 1] == ']' && chars[index + 2] == '>' {
            return Some((index, index + 3));
        }
        index += 1;
    }
    None
}

fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    while index < raw.len() {
        if bytes[index] == b'&' {
            if let Some(relative) = raw[index..].find(';') {
                let entity = &raw[index + 1..index + relative];
                if let Some(decoded) = decode_entity(entity) {
                    out.push_str(&decoded);
                    index += relative + 1;
                    continue;
                }
            }
        }
        let Some(character) = raw[index..].chars().next() else {
            break;
        };
        out.push(character);
        index += character.len_utf8();
    }
    out
}

fn decode_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let code = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                numeric.parse::<u32>().ok()?
            };
            char::from_u32(code).map(|character| character.to_string())
        }
    }
}
