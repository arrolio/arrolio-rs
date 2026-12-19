//! Lexer, recursive-descent parser and canonical printer for the shared
//! Arrolio model language.
//!
//! Grammar (EBNF):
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

use serde_json::Number;

use crate::error::{ModelError, Result};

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

fn syntax_error(line: usize, column: usize, message: impl Into<String>) -> ModelError {
    ModelError::Language {
        line,
        column,
        message: message.into(),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Num(Number),
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LParen,
    RParen,
    Colon,
    Comma,
}

type Spanned = (Token, usize, usize);

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
}

impl Lexer {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(ch) if ch.is_whitespace() => {
                    self.advance();
                }
                Some('#') => {
                    while let Some(ch) = self.peek() {
                        if ch == '\n' {
                            break;
                        }
                        self.advance();
                    }
                }
                Some('/') if self.peek_at(1) == Some('/') => {
                    while let Some(ch) = self.peek() {
                        if ch == '\n' {
                            break;
                        }
                        self.advance();
                    }
                }
                _ => break,
            }
        }
    }

    fn next_token(&mut self) -> Result<Option<Spanned>> {
        self.skip_trivia();
        let Some(ch) = self.peek() else {
            return Ok(None);
        };
        let (line, column) = (self.line, self.column);
        let token = match ch {
            '{' => {
                self.advance();
                Token::LBrace
            }
            '}' => {
                self.advance();
                Token::RBrace
            }
            '[' => {
                self.advance();
                Token::LBracket
            }
            ']' => {
                self.advance();
                Token::RBracket
            }
            '(' => {
                self.advance();
                Token::LParen
            }
            ')' => {
                self.advance();
                Token::RParen
            }
            ':' => {
                self.advance();
                Token::Colon
            }
            ',' => {
                self.advance();
                Token::Comma
            }
            '"' => Token::Str(self.lex_string(line, column)?),
            c if c.is_ascii_digit()
                || (c == '-' && self.peek_at(1).is_some_and(|d| d.is_ascii_digit())) =>
            {
                Token::Num(self.lex_number(line, column)?)
            }
            c if c.is_ascii_alphabetic() || c == '_' => Token::Ident(self.lex_ident()),
            other => {
                return Err(syntax_error(
                    line,
                    column,
                    format!("unexpected character {other:?}"),
                ))
            }
        };
        Ok(Some((token, line, column)))
    }

    fn lex_ident(&mut self) -> String {
        let mut out = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-' {
                out.push(ch);
                self.advance();
            } else {
                break;
            }
        }
        out
    }

    fn lex_number(&mut self, line: usize, column: usize) -> Result<Number> {
        let start = self.pos;
        if self.peek() == Some('-') {
            self.advance();
        }
        while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
            self.advance();
        }
        let mut is_float = false;
        if self.peek() == Some('.') {
            is_float = true;
            self.advance();
            if !matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                return Err(syntax_error(
                    line,
                    column,
                    "expected digit after decimal point",
                ));
            }
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.advance();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            is_float = true;
            self.advance();
            if matches!(self.peek(), Some('+' | '-')) {
                self.advance();
            }
            if !matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                return Err(syntax_error(line, column, "expected exponent digits"));
            }
            while matches!(self.peek(), Some(ch) if ch.is_ascii_digit()) {
                self.advance();
            }
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        if is_float {
            let value: f64 = text
                .parse()
                .map_err(|_| syntax_error(line, column, format!("invalid number `{text}`")))?;
            Number::from_f64(value)
                .ok_or_else(|| syntax_error(line, column, format!("non-finite number `{text}`")))
        } else if let Ok(value) = text.parse::<i64>() {
            Ok(Number::from(value))
        } else if let Ok(value) = text.parse::<u64>() {
            Ok(Number::from(value))
        } else {
            Err(syntax_error(
                line,
                column,
                format!("invalid number `{text}`"),
            ))
        }
    }

    fn lex_string(&mut self, line: usize, column: usize) -> Result<String> {
        self.advance();
        let mut out = String::new();
        loop {
            let Some(ch) = self.advance() else {
                return Err(syntax_error(line, column, "unterminated string"));
            };
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let Some(escaped) = self.advance() else {
                        return Err(syntax_error(line, column, "unterminated escape"));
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
                            let code = self.lex_hex4(line, column)?;
                            let scalar = if (0xD800..=0xDBFF).contains(&code) {
                                if self.peek() == Some('\\') && self.peek_at(1) == Some('u') {
                                    self.advance();
                                    self.advance();
                                    let low = self.lex_hex4(line, column)?;
                                    if (0xDC00..=0xDFFF).contains(&low) {
                                        0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
                                    } else {
                                        return Err(syntax_error(
                                            line,
                                            column,
                                            "invalid low surrogate",
                                        ));
                                    }
                                } else {
                                    return Err(syntax_error(
                                        line,
                                        column,
                                        "unpaired high surrogate",
                                    ));
                                }
                            } else {
                                code
                            };
                            let character = char::from_u32(scalar).ok_or_else(|| {
                                syntax_error(line, column, "invalid unicode escape")
                            })?;
                            out.push(character);
                        }
                        other => {
                            return Err(syntax_error(
                                line,
                                column,
                                format!("unknown escape `\\{other}`"),
                            ))
                        }
                    }
                }
                c if (c as u32) < 0x20 => {
                    return Err(syntax_error(line, column, "control character in string"))
                }
                other => out.push(other),
            }
        }
    }

    fn lex_hex4(&mut self, line: usize, column: usize) -> Result<u32> {
        let mut value = 0u32;
        for _ in 0..4 {
            let Some(ch) = self.advance() else {
                return Err(syntax_error(line, column, "incomplete unicode escape"));
            };
            let digit = ch
                .to_digit(16)
                .ok_or_else(|| syntax_error(line, column, "invalid hex digit in unicode escape"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }
}

fn tokenize(input: &str) -> Result<Vec<Spanned>> {
    let mut lexer = Lexer::new(input);
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token()? {
        tokens.push(token);
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Spanned>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|(token, _, _)| token)
    }

    fn here(&self) -> (usize, usize) {
        match self.tokens.get(self.pos) {
            Some((_, line, column)) => (*line, *column),
            None => self
                .tokens
                .last()
                .map(|(_, line, column)| (*line, *column))
                .unwrap_or((1, 1)),
        }
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).map(|(token, _, _)| token.clone());
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn parse_document(&mut self) -> Result<Document> {
        let (line, column) = self.here();
        let dialect = match self.next() {
            Some(Token::Ident(word)) => word,
            _ => return Err(syntax_error(line, column, "expected dialect (psm or pps)")),
        };
        let (line, column) = self.here();
        let version = match self.next() {
            Some(Token::Str(word)) => word,
            _ => return Err(syntax_error(line, column, "expected quoted schema version")),
        };
        let (line, column) = self.here();
        if self.next() != Some(Token::LBrace) {
            return Err(syntax_error(line, column, "expected `{`"));
        }
        let fields = self.parse_fields()?;
        if let Some((_, line, column)) = self.tokens.get(self.pos) {
            return Err(syntax_error(
                *line,
                *column,
                "unexpected trailing tokens after document",
            ));
        }
        Ok(Document {
            dialect,
            version,
            fields,
        })
    }

    fn parse_fields(&mut self) -> Result<Vec<(String, Value)>> {
        let mut fields = Vec::new();
        loop {
            if matches!(self.peek(), Some(Token::RBrace)) {
                self.next();
                break;
            }
            if self.peek().is_none() {
                let (line, column) = self.here();
                return Err(syntax_error(
                    line,
                    column,
                    "unterminated block, expected `}`",
                ));
            }
            let (line, column) = self.here();
            let key = match self.next() {
                Some(Token::Ident(word)) => word,
                Some(Token::Str(word)) => word,
                _ => return Err(syntax_error(line, column, "expected field name")),
            };
            let (line, column) = self.here();
            if self.next() != Some(Token::Colon) {
                return Err(syntax_error(
                    line,
                    column,
                    format!("expected `:` after `{key}`"),
                ));
            }
            let value = self.parse_value()?;
            fields.push((key, value));
            if matches!(self.peek(), Some(Token::Comma)) {
                self.next();
            }
        }
        Ok(fields)
    }

    fn parse_value(&mut self) -> Result<Value> {
        let (line, column) = self.here();
        match self.next() {
            None => Err(syntax_error(line, column, "expected a value")),
            Some(Token::Str(text)) => Ok(Value::Str(text)),
            Some(Token::Num(number)) => Ok(Value::Num(number)),
            Some(Token::LBracket) => self.parse_list(),
            Some(Token::LBrace) => Ok(Value::Map(self.parse_fields()?)),
            Some(Token::Ident(word)) => self.parse_ident_value(word),
            Some(_) => Err(syntax_error(line, column, "expected a value")),
        }
    }

    fn parse_list(&mut self) -> Result<Value> {
        let mut items = Vec::new();
        loop {
            if matches!(self.peek(), Some(Token::RBracket)) {
                self.next();
                break;
            }
            if self.peek().is_none() {
                let (line, column) = self.here();
                return Err(syntax_error(
                    line,
                    column,
                    "unterminated list, expected `]`",
                ));
            }
            items.push(self.parse_value()?);
            if matches!(self.peek(), Some(Token::Comma)) {
                self.next();
            }
        }
        Ok(Value::List(items))
    }

    fn parse_ident_value(&mut self, word: String) -> Result<Value> {
        match word.as_str() {
            "true" => return Ok(Value::Bool(true)),
            "false" => return Ok(Value::Bool(false)),
            "null" => return Ok(Value::Null),
            _ => {}
        }
        if matches!(self.peek(), Some(Token::LParen)) {
            self.next();
            let mut args = Vec::new();
            loop {
                if matches!(self.peek(), Some(Token::RParen)) {
                    self.next();
                    break;
                }
                if self.peek().is_none() {
                    let (line, column) = self.here();
                    return Err(syntax_error(
                        line,
                        column,
                        "unterminated call, expected `)`",
                    ));
                }
                args.push(self.parse_value()?);
                if matches!(self.peek(), Some(Token::Comma)) {
                    self.next();
                }
            }
            return Ok(Value::Call(word, args));
        }
        if matches!(self.peek(), Some(Token::LBrace)) {
            self.next();
            let fields = self.parse_fields()?;
            return Ok(Value::Form(Form { name: word, fields }));
        }
        Ok(Value::Word(word))
    }
}

pub(crate) fn parse_document(input: &str) -> Result<Document> {
    let tokens = tokenize(input)?;
    let mut parser = Parser { tokens, pos: 0 };
    parser.parse_document()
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
