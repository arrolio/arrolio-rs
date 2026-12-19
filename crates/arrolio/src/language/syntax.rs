//! The shared Arrolio model language: PARG grammar, tree decoder and
//! canonical printer.
//!
//! Parsing runs through the sealed PARG artifact compiled from
//! `crates/arrolio/grammars/arrolio-model.parg` (`parsanol::PargArtifact`):
//! the grammar
//! defines the syntax, this module decodes the frozen parse tree into the
//! `Value`/`Form`/`Document` AST the model layers consume, and prints the
//! canonical text projection. Grammar (EBNF):
//!
//! ```text
//! document  = dialect, string, "{", fields, "}" ;
//! dialect   = "psm" | "pps" ;
//! fields    = { (word | string), ":", value, [ "," ] } ;
//! value     = string | number | "true" | "false" | "null" | word
//!           | list | map | call | form ;
//! list      = "[", [ value, { [ "," ], value }, [ "," ] ], "]" ;
//! map       = "{", fields, "}" ;
//! call      = word, "(", [ value, { [ "," ], value } ], ")" ;
//! form      = word, "{", fields, "}" ;
//! word      = ident ;
//! ident     = ( letter | "_" ), { letter | digit | "_" | "." | "-" } ;
//! string    = '"', { char | escape }, '"' ;
//! number    = [ "-" ], digit, { digit }, [ ".", digit, { digit } ],
//!             [ ("e" | "E"), [ "+" | "-" ], digit, { digit } ] ;
//! ```
//!
//! `#` and `//` start end-of-line comments; whitespace is insignificant.
//! Bare words and quoted strings both project to JSON strings in the model;
//! the bare word form is the canonical spelling for enum-like values.

use std::sync::OnceLock;

use parsanol::{PargArtifact, PargError};
use serde_json::Number;
use serde_json::Value as Json;

use crate::error::{ModelError, Result};

const MODEL_GRAMMAR_ARTIFACT: &str = include_str!("../../grammars/artifacts/arrolio-model.json");

const VALUE_CAPTURES: [&str; 9] = [
    "str", "num", "bool", "null", "word", "list", "map", "call", "form",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Num(Number),
    Bool(bool),
    Null,
    Word(String),
    List(Vec<Value>),
    Map(Vec<(String, Value)>),
    Call(String, Vec<Value>),
    Form(Form),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub name: String,
    pub fields: Vec<(String, Value)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub dialect: String,
    pub version: String,
    pub fields: Vec<(String, Value)>,
}

pub(crate) fn language_error(message: impl Into<String>) -> ModelError {
    ModelError::Language {
        line: 0,
        column: 0,
        message: message.into(),
    }
}

fn artifact() -> &'static PargArtifact {
    static ARTIFACT: OnceLock<PargArtifact> = OnceLock::new();
    ARTIFACT.get_or_init(|| {
        PargArtifact::from_json(MODEL_GRAMMAR_ARTIFACT)
            .expect("embedded arrolio-model PARG artifact is valid")
    })
}

/// Parses a model-language document through the PARG artifact.
pub(crate) fn parse_document(input: &str) -> Result<Document> {
    let shape = artifact().parse_shape("main", input).map_err(parg_error)?;
    decode_document(&shape)
}

fn parg_error(error: PargError) -> ModelError {
    match error {
        PargError::ParseWire {
            line,
            column,
            message,
            ..
        } => ModelError::Language {
            line,
            column,
            message,
        },
        other => ModelError::Language {
            line: 1,
            column: 1,
            message: other.to_string(),
        },
    }
}

fn malformed(what: &str) -> ModelError {
    language_error(format!("malformed parse tree: {what}"))
}

/// The text, line and column of an input-span capture.
fn slice_of(node: &Json) -> Option<(&str, usize, usize)> {
    let object = node.as_object()?;
    let value = object.get("value")?.as_str()?;
    let line = object.get("line")?.as_u64()? as usize;
    let column = object.get("column")?.as_u64()? as usize;
    Some((value, line, column))
}

/// All captures named `name` in a parse-tree node.
///
/// The parsanol tree flattens a single capture into an object and
/// repeated captures into an array of capture objects, so one lookup
/// handles both shapes.
fn named<'a>(node: &'a Json, name: &str) -> Vec<&'a Json> {
    match node {
        Json::Array(items) => items.iter().flat_map(|item| named(item, name)).collect(),
        Json::Object(map) => map.get(name).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn one<'a>(node: &'a Json, name: &str) -> Result<&'a Json> {
    let mut captures = named(node, name);
    match captures.len() {
        1 => Ok(captures.remove(0)),
        _ => Err(malformed(name)),
    }
}

fn decode_document(shape: &Json) -> Result<Document> {
    let document = one(shape, "document")?;
    let (dialect_text, _, _) =
        slice_of(one(document, "dialect")?).ok_or_else(|| malformed("dialect"))?;
    let version = decode_string(one(document, "version")?)?;
    let fields = decode_fields(one(document, "fields")?)?;
    Ok(Document {
        dialect: dialect_text.to_string(),
        version,
        fields,
    })
}

fn decode_fields(node: &Json) -> Result<Vec<(String, Value)>> {
    if slice_of(node).is_some() {
        // Empty braces flatten to the raw "{}" span: no captures.
        return Ok(Vec::new());
    }
    let mut fields = Vec::new();
    for body in named(node, "field") {
        fields.push(decode_field(body)?);
    }
    Ok(fields)
}

fn decode_field(body: &Json) -> Result<(String, Value)> {
    let key_node = body.get("key").ok_or_else(|| malformed("field key"))?;
    let key = decode_token(key_node)?;
    let value = decode_value(body)?;
    Ok((key, value))
}

fn decode_value(node: &Json) -> Result<Value> {
    let object = node.as_object().ok_or_else(|| malformed("value"))?;
    for capture in VALUE_CAPTURES {
        if let Some(inner) = object.get(capture) {
            return decode_capture(capture, inner);
        }
    }
    Err(malformed("value"))
}

fn decode_capture(capture: &str, node: &Json) -> Result<Value> {
    match capture {
        "str" => Ok(Value::Str(decode_string(node)?)),
        "num" => decode_number(node).map(Value::Num),
        "bool" => {
            let (text, _, _) = slice_of(node).ok_or_else(|| malformed("bool"))?;
            match text {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err(malformed("bool")),
            }
        }
        "null" => Ok(Value::Null),
        "word" => Ok(Value::Word(decode_slice_text(node)?)),
        "list" => decode_list(node),
        "map" => Ok(Value::Map(decode_fields(node)?)),
        "call" => decode_call(node),
        "form" => decode_form(node),
        other => Err(malformed(other)),
    }
}

fn decode_slice_text(node: &Json) -> Result<String> {
    let (text, _, _) = slice_of(node).ok_or_else(|| malformed("slice"))?;
    Ok(text.to_string())
}

fn decode_token(node: &Json) -> Result<String> {
    let (text, line, column) = slice_of(node).ok_or_else(|| malformed("token"))?;
    if text.starts_with('"') {
        unescape_string(text, line, column)
    } else {
        Ok(text.to_string())
    }
}

fn decode_string(node: &Json) -> Result<String> {
    let (text, line, column) = slice_of(node).ok_or_else(|| malformed("string"))?;
    unescape_string(text, line, column)
}

fn unescape_string(raw: &str, line: usize, column: usize) -> Result<String> {
    let error = |message: String| ModelError::Language {
        line,
        column,
        message,
    };
    let mut chars = raw.chars().peekable();
    if chars.next() != Some('"') {
        return Err(error("unterminated string".to_string()));
    }
    let mut out = String::new();
    loop {
        let Some(ch) = chars.next() else {
            return Err(error("unterminated string".to_string()));
        };
        match ch {
            '"' => return Ok(out),
            '\\' => {
                let Some(escaped) = chars.next() else {
                    return Err(error("unterminated escape".to_string()));
                };
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let code = read_hex4(&mut chars, line, column)?;
                        let scalar = if (0xD800..=0xDBFF).contains(&code) {
                            if chars.next() == Some('\\') && chars.next() == Some('u') {
                                let low = read_hex4(&mut chars, line, column)?;
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
                                } else {
                                    return Err(error("invalid low surrogate".to_string()));
                                }
                            } else {
                                return Err(error("unpaired high surrogate".to_string()));
                            }
                        } else {
                            code
                        };
                        let character = char::from_u32(scalar)
                            .ok_or_else(|| error("invalid unicode escape".to_string()))?;
                        out.push(character);
                    }
                    other => return Err(error(format!("unknown escape `\\{other}`"))),
                }
            }
            c if (c as u32) < 0x20 => return Err(error("control character in string".to_string())),
            other => out.push(other),
        }
    }
}

fn read_hex4(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    line: usize,
    column: usize,
) -> Result<u32> {
    let error = |message: String| ModelError::Language {
        line,
        column,
        message,
    };
    let mut value = 0u32;
    for _ in 0..4 {
        let Some(ch) = chars.next() else {
            return Err(error("incomplete unicode escape".to_string()));
        };
        let digit = ch
            .to_digit(16)
            .ok_or_else(|| error("invalid hex digit in unicode escape".to_string()))?;
        value = value * 16 + digit;
    }
    Ok(value)
}

fn decode_number(node: &Json) -> Result<Number> {
    let (text, line, column) = slice_of(node).ok_or_else(|| malformed("number"))?;
    let error = |message: String| ModelError::Language {
        line,
        column,
        message,
    };
    let is_float = text.contains('.') || text.contains('e') || text.contains('E');
    if is_float {
        let value: f64 = text
            .parse()
            .map_err(|_| error(format!("invalid number `{text}`")))?;
        Number::from_f64(value).ok_or_else(|| error(format!("non-finite number `{text}`")))
    } else if let Ok(value) = text.parse::<i64>() {
        Ok(Number::from(value))
    } else if let Ok(value) = text.parse::<u64>() {
        Ok(Number::from(value))
    } else {
        Err(error(format!("invalid number `{text}`")))
    }
}

fn decode_list(node: &Json) -> Result<Value> {
    if slice_of(node).is_some() {
        return Ok(Value::List(Vec::new()));
    }
    let mut items = Vec::new();
    for item in named(node, "item") {
        items.push(decode_value(item)?);
    }
    Ok(Value::List(items))
}

fn decode_call(node: &Json) -> Result<Value> {
    let name = decode_slice_text(one(node, "name")?)?;
    let mut args = Vec::new();
    for arg in named(node, "arg") {
        args.push(decode_value(arg)?);
    }
    Ok(Value::Call(name, args))
}

fn decode_form(node: &Json) -> Result<Value> {
    let name = decode_slice_text(one(node, "name")?)?;
    let mut fields = Vec::new();
    for body in named(node, "field") {
        fields.push(decode_field(body)?);
    }
    Ok(Value::Form(Form { name, fields }))
}

pub(crate) fn print_document(document: &Document) -> String {
    let mut out = String::new();
    out.push_str(&document.dialect);
    out.push(' ');
    out.push_str(&quote(&document.version));
    if document.fields.is_empty() {
        out.push_str(" {}\n");
    } else {
        out.push_str(" {\n");
        write_fields(&document.fields, 1, &mut out);
        out.push_str("}\n");
    }
    out
}

fn write_fields(fields: &[(String, Value)], indent: usize, out: &mut String) {
    for (key, value) in fields {
        push_indent(out, indent);
        out.push_str(&format_key(key));
        out.push_str(": ");
        write_value(value, indent, out);
        out.push('\n');
    }
}

fn write_value(value: &Value, indent: usize, out: &mut String) {
    if is_inline(value) {
        out.push_str(&inline_text(value));
        return;
    }
    match value {
        Value::List(items) => {
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                push_indent(out, indent + 1);
                write_value(item, indent + 1, out);
                if index + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        Value::Form(form) => {
            out.push_str(&form.name);
            if form.fields.is_empty() {
                return;
            }
            out.push_str(" {\n");
            write_fields(&form.fields, indent + 1, out);
            push_indent(out, indent);
            out.push('}');
        }
        Value::Map(fields) => {
            out.push_str("{\n");
            write_fields(fields, indent + 1, out);
            push_indent(out, indent);
            out.push('}');
        }
        _ => out.push_str(&inline_text(value)),
    }
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

fn is_inline(value: &Value) -> bool {
    match value {
        Value::Str(_) | Value::Num(_) | Value::Bool(_) | Value::Null | Value::Word(_) => true,
        Value::List(items) => items.iter().all(is_inline),
        Value::Map(fields) => fields.iter().all(|(_, value)| is_inline(value)),
        Value::Call(_, args) => args.iter().all(is_inline),
        Value::Form(_) => false,
    }
}

fn inline_text(value: &Value) -> String {
    match value {
        Value::Str(text) => quote(text),
        Value::Num(number) => number.to_string(),
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::Null => "null".to_string(),
        Value::Word(word) => word.clone(),
        Value::List(items) => {
            let inner: Vec<String> = items.iter().map(inline_text).collect();
            format!("[{}]", inner.join(", "))
        }
        Value::Map(fields) => {
            let inner: Vec<String> = fields
                .iter()
                .map(|(key, value)| format!("{}: {}", format_key(key), inline_text(value)))
                .collect();
            format!("{{{}}}", inner.join(", "))
        }
        Value::Call(name, args) => {
            let inner: Vec<String> = args.iter().map(inline_text).collect();
            format!("{name}({})", inner.join(", "))
        }
        Value::Form(form) => form.name.clone(),
    }
}

fn format_key(key: &str) -> String {
    if is_ident(key) && !matches!(key, "true" | "false" | "null") {
        key.to_string()
    } else {
        quote(key)
    }
}

pub(crate) fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphabetic() || ch == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-')
}

pub(crate) fn word_or_quoted(text: &str) -> Value {
    if is_ident(text) && !matches!(text, "true" | "false" | "null") {
        Value::Word(text.to_string())
    } else {
        Value::Str(text.to_string())
    }
}

pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub(crate) fn json_to_value(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(flag) => Value::Bool(*flag),
        serde_json::Value::Number(number) => Value::Num(number.clone()),
        serde_json::Value::String(text) => Value::Str(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(json_to_value).collect()),
        serde_json::Value::Object(map) => Value::Map(
            map.iter()
                .map(|(key, value)| (key.clone(), json_to_value(value)))
                .collect(),
        ),
    }
}

pub(crate) fn value_to_json<F>(value: &Value, form_to_json: &F) -> Result<serde_json::Value>
where
    F: Fn(&Form) -> Result<serde_json::Value>,
{
    use serde_json::Value as Json;
    match value {
        Value::Str(text) => Ok(Json::String(text.clone())),
        Value::Num(number) => Ok(Json::Number(number.clone())),
        Value::Bool(flag) => Ok(Json::Bool(*flag)),
        Value::Null => Ok(Json::Null),
        Value::Word(word) => Ok(Json::String(word.clone())),
        Value::List(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(value_to_json(item, form_to_json)?);
            }
            Ok(Json::Array(out))
        }
        Value::Map(fields) => {
            let mut map = serde_json::Map::new();
            for (key, field_value) in fields {
                if map.contains_key(key) {
                    return Err(language_error(format!("duplicate field `{key}`")));
                }
                map.insert(key.clone(), value_to_json(field_value, form_to_json)?);
            }
            Ok(Json::Object(map))
        }
        Value::Call(name, args) => call_to_json(name, args),
        Value::Form(form) => form_to_json(form),
    }
}

fn call_to_json(name: &str, args: &[Value]) -> Result<serde_json::Value> {
    use serde_json::Value as Json;
    match name {
        "rect" => {
            expect_arity(name, args, 4)?;
            let nums = numbers(args, name)?;
            let mut map = serde_json::Map::new();
            map.insert("x".to_string(), Json::Number(nums[0].clone()));
            map.insert("y".to_string(), Json::Number(nums[1].clone()));
            map.insert("width".to_string(), Json::Number(nums[2].clone()));
            map.insert("height".to_string(), Json::Number(nums[3].clone()));
            Ok(Json::Object(map))
        }
        "point" => {
            expect_arity(name, args, 2)?;
            let nums = numbers(args, name)?;
            let mut map = serde_json::Map::new();
            map.insert("x".to_string(), Json::Number(nums[0].clone()));
            map.insert("y".to_string(), Json::Number(nums[1].clone()));
            Ok(Json::Object(map))
        }
        "size" => {
            expect_arity(name, args, 2)?;
            let nums = numbers(args, name)?;
            let mut map = serde_json::Map::new();
            map.insert("width".to_string(), Json::Number(nums[0].clone()));
            map.insert("height".to_string(), Json::Number(nums[1].clone()));
            Ok(Json::Object(map))
        }
        "grid" => {
            expect_arity(name, args, 4)?;
            let nums = numbers(args, name)?;
            let mut map = serde_json::Map::new();
            map.insert("char_pitch".to_string(), Json::Number(nums[0].clone()));
            map.insert("line_pitch".to_string(), Json::Number(nums[1].clone()));
            map.insert("chars_per_line".to_string(), Json::Number(nums[2].clone()));
            map.insert("lines_per_page".to_string(), Json::Number(nums[3].clone()));
            Ok(Json::Object(map))
        }
        "range" => {
            expect_arity(name, args, 2)?;
            let nums = numbers(args, name)?;
            Ok(Json::Array(vec![
                Json::Number(nums[0].clone()),
                Json::Number(nums[1].clone()),
            ]))
        }
        "M" | "L" | "C" | "Q" => {
            if !args.len().is_multiple_of(2) {
                return Err(language_error(format!(
                    "`{name}` expects coordinate pairs, got {} arguments",
                    args.len()
                )));
            }
            let nums = numbers(args, name)?;
            let points: Vec<Json> = nums
                .chunks(2)
                .map(|pair| {
                    Json::Array(vec![
                        Json::Number(pair[0].clone()),
                        Json::Number(pair[1].clone()),
                    ])
                })
                .collect();
            let mut map = serde_json::Map::new();
            map.insert("op".to_string(), Json::String(name.to_string()));
            map.insert("points".to_string(), Json::Array(points));
            Ok(Json::Object(map))
        }
        "Z" => {
            expect_arity(name, args, 0)?;
            let mut map = serde_json::Map::new();
            map.insert("op".to_string(), Json::String("Z".to_string()));
            Ok(Json::Object(map))
        }
        other => Err(language_error(format!("unknown constructor `{other}`"))),
    }
}

fn numbers(args: &[Value], name: &str) -> Result<Vec<Number>> {
    args.iter()
        .map(|arg| match arg {
            Value::Num(number) => Ok(number.clone()),
            _ => Err(language_error(format!(
                "`{name}` expects numeric arguments"
            ))),
        })
        .collect()
}

fn expect_arity(name: &str, args: &[Value], count: usize) -> Result<()> {
    if args.len() == count {
        Ok(())
    } else {
        Err(language_error(format!(
            "`{name}` expects {count} arguments, got {}",
            args.len()
        )))
    }
}

pub(crate) fn object_from_fields<F>(
    fields: &[(String, Value)],
    allowed: &[&str],
    form_to_json: &F,
) -> Result<serde_json::Map<String, serde_json::Value>>
where
    F: Fn(&Form) -> Result<serde_json::Value>,
{
    let mut map = serde_json::Map::new();
    for (key, value) in fields {
        if !allowed.contains(&key.as_str()) {
            return Err(language_error(format!("unknown field `{key}`")));
        }
        map.insert(key.clone(), value_to_json(value, form_to_json)?);
    }
    Ok(map)
}

pub(crate) fn required_field(
    map: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<serde_json::Value> {
    map.get(key)
        .cloned()
        .ok_or_else(|| language_error(format!("missing required field `{key}`")))
}
