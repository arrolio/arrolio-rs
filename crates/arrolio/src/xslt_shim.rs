//! Metanorma extension-function shim for XSLT -> XSL-FO transforms.
//!
//! Provides the small Java/Xalan helper subset used by the non-CSA flavor
//! stylesheets (OIML/EVS/ELF/WMO/IALA) through moxml's per-transform
//! `ExtensionFunctions` registry. Functions are registered on the engine
//! document of one transform and released with it, so no state leaks across
//! renders or threads. Xalan's `xalan:nodeset` alias is normalized to EXSLT
//! `exsl:node-set` at stylesheet compile time (see [`super::xslt::normalize_stylesheet`]).

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use fancy_regex::Regex;
#[cfg(not(target_arch = "wasm32"))]
use moxml::extension::{Arity, ExtensionFunction, ExtensionFunctions};

/// Failure raised by the Metanorma/Xalan helper subset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionError {
    message: String,
}

impl ExtensionError {
    /// Creates an error with the given message.
    pub fn new(message: impl Into<String>) -> Self {
        ExtensionError {
            message: message.into(),
        }
    }

    /// The error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ExtensionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ExtensionError {}

const IMAGE_TOKEN_PREFIX: &str = "__arrolio_img__:";
const DATE_TOKEN_PREFIX: &str = "__arrolio_date__:";
const DECODER_TOKEN: &str = "__arrolio_decoder__";
const B64_TOKEN_PREFIX: &str = "__arrolio_b64__:";

fn error(message: impl Into<String>) -> ExtensionError {
    ExtensionError::new(message)
}

/// Translates Java regex whitespace escapes (`\h`, `\v`) to the equivalent
/// Rust `regex` character classes used by Metanorma's XSL merge helpers.
/// Escapes inside a character class become class members; escapes outside a
/// class become standalone classes.
fn translate_java_regex(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut in_class = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'h' => out.push_str(if in_class { " \\t" } else { "[ \\t]" }),
                'v' => out.push_str(if in_class {
                    "\\x0B"
                } else {
                    "[\\n\\x0B\\f\\r]"
                }),
                ' ' => out.push(' '),
                'u' if i + 5 < chars.len()
                    && chars[i + 2..i + 6].iter().all(char::is_ascii_hexdigit) =>
                {
                    let hex: String = chars[i + 2..i + 6].iter().collect();
                    out.push_str(&format!("\\x{{{hex}}}"));
                    i += 6;
                    continue;
                }
                other => {
                    let escapable = other.is_ascii_alphanumeric()
                        || matches!(
                            other,
                            '.' | '+'
                                | '*'
                                | '?'
                                | '('
                                | ')'
                                | '|'
                                | '['
                                | ']'
                                | '{'
                                | '}'
                                | '^'
                                | '$'
                                | '\\'
                                | '-'
                        );
                    if escapable {
                        out.push('\\');
                    }
                    out.push(other);
                }
            }
            i += 2;
            continue;
        }
        if c == '[' {
            in_class = true;
        } else if c == ']' {
            in_class = false;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn compile_java_regex(pattern: &str) -> Result<Regex, ExtensionError> {
    let translated = translate_java_regex(pattern);
    Regex::new(&translated).map_err(|err| error(format!("invalid regex `{pattern}`: {err}")))
}

fn string_constructor(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn replace_all(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let pattern = args.get(1).map(String::as_str).unwrap_or("");
    let replacement = args.get(2).map(String::as_str).unwrap_or("");
    let regex = compile_java_regex(pattern)?;
    regex
        .try_replacen(input, 0, replacement)
        .map(|output| output.into_owned())
        .map_err(|err| error(format!("regex evaluation failed: {err}")))
}

fn matches(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let pattern = args.get(1).map(String::as_str).unwrap_or("");
    // Java's String.matches (and Xalan's java:matches binding) requires the
    // whole input to match the pattern, not a substring match. Anchor the
    // translated pattern so flavour XSL guards such as `java:matches(..., '_guid')`
    // behave as on the JVM.
    let anchored = format!("^(?:{pattern})$");
    let regex = compile_java_regex(&anchored)?;
    let matched = regex
        .is_match(input)
        .map_err(|err| error(format!("regex evaluation failed: {err}")))?;
    Ok(if matched { "true" } else { "false" }.to_string())
}

fn upper(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.to_uppercase())
        .unwrap_or_default())
}

fn lower(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.to_lowercase())
        .unwrap_or_default())
}

fn trim(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.trim().to_string())
        .unwrap_or_default())
}

fn ends_with(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let suffix = args.get(1).map(String::as_str).unwrap_or("");
    Ok(if input.ends_with(suffix) {
        "true"
    } else {
        "false"
    }
    .to_string())
}

fn starts_with(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let prefix = args.get(1).map(String::as_str).unwrap_or("");
    Ok(if input.starts_with(prefix) {
        "true"
    } else {
        "false"
    }
    .to_string())
}

fn variables_get(
    state: &Arc<Mutex<BTreeMap<String, String>>>,
    args: &[String],
) -> Result<String, ExtensionError> {
    let key = args.first().map(String::as_str).unwrap_or("");
    let guard = state
        .lock()
        .map_err(|_| error("Variables state lock poisoned"))?;
    let value = guard.get(key).cloned().unwrap_or_default();
    if key == "num" && value.is_empty() {
        Ok("1".to_string())
    } else {
        Ok(value)
    }
}

fn character_upper(args: &[String]) -> Result<String, ExtensionError> {
    let value = args.first().map(String::as_str).unwrap_or("");
    Ok(value
        .chars()
        .next()
        .map(|first| first.to_uppercase().collect())
        .unwrap_or_default())
}

fn character_lower(args: &[String]) -> Result<String, ExtensionError> {
    let value = args.first().map(String::as_str).unwrap_or("");
    Ok(value
        .chars()
        .next()
        .map(|first| first.to_lowercase().collect())
        .unwrap_or_default())
}

fn character_is_upper(args: &[String]) -> Result<String, ExtensionError> {
    let is_upper = args
        .first()
        .and_then(|value| value.chars().next())
        .is_some_and(char::is_uppercase);
    Ok(if is_upper { "true" } else { "false" }.to_string())
}

fn character_is_lower(args: &[String]) -> Result<String, ExtensionError> {
    let is_lower = args
        .first()
        .and_then(|value| value.chars().next())
        .is_some_and(char::is_lowercase);
    Ok(if is_lower { "true" } else { "false" }.to_string())
}

fn character_to_chars(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("").trim();
    let code = raw
        .parse::<u32>()
        .map_err(|_| error(format!("invalid character codepoint `{raw}`")))?;
    let character = char::from_u32(code)
        .ok_or_else(|| error(format!("invalid character codepoint `{raw}`")))?;
    Ok(character.to_string())
}

fn integer_parse(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("").trim();
    let value = raw
        .parse::<i64>()
        .map_err(|_| error(format!("invalid integer `{raw}`")))?;
    Ok(value.to_string())
}

fn decode_base64(payload: &str) -> Option<Vec<u8>> {
    let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .ok()
}

fn read_image_bytes(source: &str) -> Vec<u8> {
    let trimmed = source.trim();
    if let Some(rest) = trimmed.strip_prefix(B64_TOKEN_PREFIX) {
        return decode_base64(rest).unwrap_or_default();
    }
    if trimmed.starts_with("data:") {
        if let Some(index) = trimmed.find("base64,") {
            return decode_base64(&trimmed[index + 7..]).unwrap_or_default();
        }
        if let Some(index) = trimmed.find(',') {
            return trimmed.as_bytes()[index + 1..].to_vec();
        }
        return Vec::new();
    }
    let path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    std::fs::read(path).unwrap_or_default()
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn svg_attr(text: &str, name: &str) -> Option<u32> {
    for quote in ['"', '\''] {
        let needle = format!("{name}={quote}");
        if let Some(index) = text.find(&needle) {
            let rest = &text[index + needle.len()..];
            if let Some(end) = rest.find(quote) {
                let value = rest[..end].trim();
                let number: String = value
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(parsed) = number.parse::<f64>() {
                    if parsed > 0.0 {
                        return Some(parsed.round() as u32);
                    }
                }
            }
        }
    }
    None
}

fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 24 && bytes[..8] == *b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((width, height));
    }
    if bytes.len() >= 10 && (bytes[..6] == *b"GIF87a" || bytes[..6] == *b"GIF89a") {
        let width = u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32;
        let height = u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32;
        return Some((width, height));
    }
    if bytes.len() >= 26 && bytes[..2] == *b"BM" {
        let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
        let height = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
        return Some((width.unsigned_abs(), height.unsigned_abs()));
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2;
        while i + 8 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            let length = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            let is_sof = matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
            if is_sof {
                let height = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let width = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
                return Some((width, height));
            }
            if length < 2 {
                break;
            }
            i += 2 + length;
        }
        return None;
    }
    if bytes.len() >= 30 && bytes[..4] == *b"RIFF" && bytes[8..12] == *b"WEBP" {
        let chunk = &bytes[12..16];
        if chunk == b"VP8X" {
            let width = 1 + (bytes[24] as u32 | (bytes[25] as u32) << 8 | (bytes[26] as u32) << 16);
            let height =
                1 + (bytes[27] as u32 | (bytes[28] as u32) << 8 | (bytes[29] as u32) << 16);
            return Some((width, height));
        }
        if chunk == b"VP8 " {
            let width = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let height = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            return Some((width, height));
        }
    }
    let head = &bytes[..bytes.len().min(4096)];
    if let Ok(text) = std::str::from_utf8(head) {
        if text.contains("<svg") {
            if let (Some(width), Some(height)) = (svg_attr(text, "width"), svg_attr(text, "height"))
            {
                return Some((width, height));
            }
        }
    }
    None
}

fn image_dpi(bytes: &[u8]) -> u32 {
    if bytes.len() >= 8 && bytes[..8] == *b"\x89PNG\r\n\x1a\n" {
        let mut pos = 8usize;
        while pos + 12 <= bytes.len() {
            let length =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                    as usize;
            if &bytes[pos + 4..pos + 8] == b"pHYs" {
                if length >= 9 && pos + 17 <= bytes.len() {
                    let ppm = u32::from_be_bytes([
                        bytes[pos + 8],
                        bytes[pos + 9],
                        bytes[pos + 10],
                        bytes[pos + 11],
                    ]);
                    let unit = bytes[pos + 16];
                    if unit == 1 && ppm > 0 {
                        return ((ppm as f64) * 0.0254).round().max(1.0) as u32;
                    }
                }
                break;
            }
            let Some(next) = pos
                .checked_add(12)
                .and_then(|value| value.checked_add(length))
            else {
                break;
            };
            if length == 0 && &bytes[pos + 4..pos + 8] != b"IDAT" {
                break;
            }
            pos = next;
        }
    }
    if let Some(pos) = find_subsequence(bytes, b"JFIF\0") {
        if pos + 10 <= bytes.len() {
            let units = bytes[pos + 7];
            let density = u16::from_be_bytes([bytes[pos + 8], bytes[pos + 9]]) as f64;
            if units == 1 && density > 0.0 {
                return density.round() as u32;
            }
            if units == 2 && density > 0.0 {
                return (density * 2.54).round().max(1.0) as u32;
            }
        }
    }
    96
}

fn image_metrics(source: &str) -> Option<(f64, f64)> {
    let bytes = read_image_bytes(source);
    let (width_px, height_px) = image_dimensions(&bytes)?;
    let dpi = image_dpi(&bytes).max(1) as f64;
    let width_mm = width_px as f64 / dpi * 25.4;
    let height_mm = height_px as f64 / dpi * 25.4;
    if width_mm <= 0.0 || height_mm <= 0.0 {
        return None;
    }
    Some((width_mm, height_mm))
}

fn image_scale_metrics(source: &str, width_eff: &str, height_eff: &str) -> Option<(f64, f64, f64)> {
    let (width_mm, height_mm) = image_metrics(source)?;
    let width_effective_mm = width_eff.trim().parse::<f64>().ok()?;
    let height_effective_mm = height_eff.trim().parse::<f64>().ok()?;
    let scale_x = if width_effective_mm > 0.0 && width_mm > width_effective_mm {
        width_effective_mm / width_mm
    } else {
        1.0
    };
    let scale_y = if height_effective_mm > 0.0 && height_mm * scale_x > height_effective_mm {
        height_effective_mm / (height_mm * scale_x)
    } else {
        1.0
    };
    let scale = if scale_y != 1.0 {
        scale_x * scale_y
    } else {
        scale_x
    };
    Some((width_mm, height_mm, scale))
}

fn image_scale(args: &[String]) -> Result<String, ExtensionError> {
    let source = args.first().map(String::as_str).unwrap_or("");
    let width_eff = args.get(1).map(String::as_str).unwrap_or("");
    let height_eff = args.get(2).map(String::as_str).unwrap_or("");
    let Some((_, _, scale)) = image_scale_metrics(source, width_eff, height_eff) else {
        return Ok("100".to_string());
    };
    Ok(format!("{}", (scale * 100.0).round() as i64))
}

fn image_width(args: &[String]) -> Result<String, ExtensionError> {
    let source = args.first().map(String::as_str).unwrap_or("");
    let width_eff = args.get(1).map(String::as_str).unwrap_or("");
    let height_eff = args.get(2).map(String::as_str).unwrap_or("");
    let Some((width_mm, _, scale)) = image_scale_metrics(source, width_eff, height_eff) else {
        return Ok("0".to_string());
    };
    Ok(format!("{:.1}", width_mm * scale))
}

fn convert_webp(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn image_read(args: &[String]) -> Result<String, ExtensionError> {
    let source = args.first().map(String::as_str).unwrap_or("");
    let bytes = read_image_bytes(source);
    let (width, height) = image_dimensions(&bytes).unwrap_or((0, 0));
    Ok(format!("{IMAGE_TOKEN_PREFIX}{width}:{height}"))
}

fn image_token_dimension(args: &[String], width: bool) -> Result<String, ExtensionError> {
    let token = args.first().map(String::as_str).unwrap_or("");
    let payload = token.strip_prefix(IMAGE_TOKEN_PREFIX).unwrap_or("");
    let mut parts = payload.split(':');
    let width_part = parts.next().and_then(|value| value.parse::<u32>().ok());
    let height_part = parts.next().and_then(|value| value.parse::<u32>().ok());
    let value = if width { width_part } else { height_part }.unwrap_or(0);
    Ok(value.to_string())
}

fn base64_decoder(_args: &[String]) -> Result<String, ExtensionError> {
    Ok(DECODER_TOKEN.to_string())
}

fn base64_decode(args: &[String]) -> Result<String, ExtensionError> {
    let payload = args.get(1).map(String::as_str).unwrap_or("");
    Ok(format!("{B64_TOKEN_PREFIX}{payload}"))
}

fn byte_array_stream(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn now_millis() -> u128 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    }
    #[cfg(target_arch = "wasm32")]
    {
        0
    }
}

fn date_new(_args: &[String]) -> Result<String, ExtensionError> {
    Ok(format!("{DATE_TOKEN_PREFIX}{}", now_millis()))
}

fn date_get_time(args: &[String]) -> Result<String, ExtensionError> {
    let token = args.first().map(String::as_str).unwrap_or("");
    let millis = token
        .strip_prefix(DATE_TOKEN_PREFIX)
        .and_then(|value| value.parse::<u128>().ok())
        .unwrap_or(0);
    Ok(millis.to_string())
}

fn file_new(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn file_path_value(raw: &str) -> &str {
    raw.strip_prefix("file://").unwrap_or(raw)
}

fn file_exists(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("");
    let exists = !raw.is_empty() && Path::new(file_path_value(raw)).exists();
    Ok(if exists { "true" } else { "false" }.to_string())
}

fn file_to_path(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn files_delete_if_exists(_args: &[String]) -> Result<String, ExtensionError> {
    Ok("false".to_string())
}

fn filename_from_path(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("");
    let normalized = raw.replace('\\', "/");
    let name = normalized.rsplit('/').next().unwrap_or("");
    Ok(name.to_string())
}

fn unescape_xml(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("");
    let mut out = raw
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'");
    out = out.replace("&amp;", "&");
    Ok(out)
}

fn uri_from_path(args: &[String]) -> Result<String, ExtensionError> {
    let raw = args.first().map(String::as_str).unwrap_or("");
    let normalized = raw.replace('\\', "/");
    let mut out = String::with_capacity(normalized.len());
    for byte in normalized.as_bytes() {
        let allowed = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'/'
            );
        if allowed {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Ok(out)
}

fn string_width(args: &[String]) -> Result<String, ExtensionError> {
    let text = args.first().map(String::as_str).unwrap_or("");
    let width = (text.chars().count() as f64 * 5.0) as i64 * 100;
    Ok(width.to_string())
}

fn string_width_by_font_size(args: &[String]) -> Result<String, ExtensionError> {
    let text = args.first().map(String::as_str).unwrap_or("");
    let size = args
        .get(2)
        .and_then(|value| value.trim().parse::<f64>().ok())
        .unwrap_or(10.0);
    let width = text.chars().count() as f64 * size * 0.5;
    Ok(format!("{width:.2}"))
}

fn syntax_highlight(_args: &[String]) -> Result<String, ExtensionError> {
    Ok(String::new())
}

fn parse_css(_args: &[String]) -> Result<String, ExtensionError> {
    Ok(String::new())
}

fn variables_set(
    state: &Arc<Mutex<BTreeMap<String, String>>>,
    args: &[String],
) -> Result<String, ExtensionError> {
    let key = args.first().map(String::as_str).unwrap_or("");
    let value = args.get(1).map(String::as_str).unwrap_or("");
    let mut guard = state
        .lock()
        .map_err(|_| error("Variables state lock poisoned"))?;
    guard.insert(key.to_string(), value.to_string());
    Ok(String::new())
}

#[cfg(not(target_arch = "wasm32"))]
fn moxml_extension_error(error: ExtensionError) -> moxml::extension::ExtensionError {
    moxml::extension::ExtensionError::new(error.message())
}

/// Wraps a string-valued helper for moxml's extension-function registry.
#[cfg(not(target_arch = "wasm32"))]
fn native_wrap<F>(
    handler: F,
) -> impl Fn(&[String]) -> std::result::Result<String, moxml::extension::ExtensionError>
       + Send
       + Sync
       + 'static
where
    F: Fn(&[String]) -> Result<String, ExtensionError> + Send + Sync + 'static,
{
    move |args| handler(args).map_err(moxml_extension_error)
}

/// Builds the per-transform Metanorma/Xalan Java helper function registry.
/// The registry is created for one transform and dropped with its options;
/// the Variables map inside is therefore per-render state and cannot leak
/// between documents or threads.
#[cfg(not(target_arch = "wasm32"))]
pub fn extension_functions() -> ExtensionFunctions {
    let variables: Arc<Mutex<BTreeMap<String, String>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let get_state = Arc::clone(&variables);
    let set_state = Arc::clone(&variables);
    ExtensionFunctions::new()
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.global.Variables.getVariable",
                move |args: &[String]| {
                    variables_get(&get_state, args).map_err(moxml_extension_error)
                },
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.global.Variables.setVariable",
                move |args: &[String]| {
                    variables_set(&set_state, args).map_err(moxml_extension_error)
                },
            )
            .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new("java:java.lang.String.new", native_wrap(string_constructor))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:replaceAll", native_wrap(replace_all))
                .with_arity(Arity::exact(3)),
        )
        .with(
            ExtensionFunction::new("java:matches", native_wrap(matches))
                .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new("java:toUpperCase", native_wrap(upper))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:toLowerCase", native_wrap(lower))
                .with_arity(Arity::exact(1)),
        )
        .with(ExtensionFunction::new("java:trim", native_wrap(trim)).with_arity(Arity::exact(1)))
        .with(
            ExtensionFunction::new("java:endsWith", native_wrap(ends_with))
                .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new("java:startsWith", native_wrap(starts_with))
                .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Character.toUpperCase",
                native_wrap(character_upper),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Character.toLowerCase",
                native_wrap(character_lower),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Character.isUpperCase",
                native_wrap(character_is_upper),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Character.isLowerCase",
                native_wrap(character_is_lower),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Character.toChars",
                native_wrap(character_to_chars),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.lang.Integer.parseInt",
                native_wrap(integer_parse),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:java.util.Date.new", native_wrap(date_new))
                .with_arity(Arity::exact(0)),
        )
        .with(
            ExtensionFunction::new("java:getTime", native_wrap(date_get_time))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:java.io.File.new", native_wrap(file_new))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:exists", native_wrap(file_exists))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:toPath", native_wrap(file_to_path))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.nio.file.Files.deleteIfExists",
                native_wrap(files_delete_if_exists),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new("java:javax.imageio.ImageIO.read", native_wrap(image_read))
                .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:getWidth",
                native_wrap(|args: &[String]| image_token_dimension(args, true)),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:getHeight",
                native_wrap(|args: &[String]| image_token_dimension(args, false)),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.util.Base64.getDecoder",
                native_wrap(base64_decoder),
            )
            .with_arity(Arity::exact(0)),
        )
        .with(
            ExtensionFunction::new("java:decode", native_wrap(base64_decode))
                .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new(
                "java:java.io.ByteArrayInputStream.new",
                native_wrap(byte_array_stream),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.utils.ImageUtils.getImageScale",
                native_wrap(image_scale),
            )
            .with_arity(Arity::exact(3)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.utils.ImageUtils.getImageWidth",
                native_wrap(image_width),
            )
            .with_arity(Arity::exact(3)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.utils.ImageUtils.convertWebPtoPNG",
                native_wrap(convert_webp),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.getFilenameFromPath",
                native_wrap(filename_from_path),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.unescape",
                native_wrap(unescape_xml),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.getURIFromPath",
                native_wrap(uri_from_path),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.getStringWidth",
                native_wrap(string_width),
            )
            .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.getStringWidthByFontSize",
                native_wrap(string_width_by_font_size),
            )
            .with_arity(Arity::exact(3)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.syntaxHighlight",
                native_wrap(syntax_highlight),
            )
            .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.Util.parseCSS",
                native_wrap(parse_css),
            )
            .with_arity(Arity::exact(1)),
        )
}

/// Xalan's `java:` namespace URI used by the Metanorma Java helper calls.
#[cfg(target_arch = "wasm32")]
const JAVA_NS: &str = "http://xml.apache.org/xalan/java";

/// Registers the Metanorma/Xalan Java helper subset on a libleptris XSLT
/// stylesheet for the WebAssembly runtime (moxml's XSLT wrapper is
/// native-only, so the wasm path binds the same helpers directly through
/// the `leptris::xslt::Stylesheet` extension-function API).
///
/// The Variables map is shared by the `getVariable` / `setVariable`
/// registrations for the lifetime of this stylesheet handle; `transform`
/// compiles a fresh stylesheet per call, so no state leaks between
/// transforms.
#[cfg(target_arch = "wasm32")]
pub fn register_wasm_functions(
    stylesheet: &mut leptris::xslt::Stylesheet,
) -> std::result::Result<(), String> {
    use leptris::xslt::{FnCall, FnError, FnReturn};

    fn call_args(call: &FnCall<'_>) -> Vec<String> {
        (0..call.arg_count())
            .map(|index| call.arg_string(index).unwrap_or_default().to_string())
            .collect()
    }

    fn register_fn<F>(
        stylesheet: &mut leptris::xslt::Stylesheet,
        local: &str,
        arity: i32,
        handler: F,
    ) -> std::result::Result<(), String>
    where
        F: Fn(&[String]) -> Result<String, ExtensionError> + Send + Sync + 'static,
    {
        stylesheet
            .register_function(JAVA_NS, local, arity, arity, move |call| {
                let args = call_args(call);
                handler(&args)
                    .map(FnReturn::String)
                    .map_err(|error| FnError::message(error.message()))
            })
            .map_err(|error| error.to_string())
    }

    let variables: Arc<Mutex<BTreeMap<String, String>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let get_state = Arc::clone(&variables);
    let set_state = Arc::clone(&variables);

    stylesheet
        .register_function(
            JAVA_NS,
            "org.metanorma.fop.global.Variables.getVariable",
            1,
            1,
            move |call| {
                let args = call_args(call);
                variables_get(&get_state, &args)
                    .map(FnReturn::String)
                    .map_err(|error| FnError::message(error.message()))
            },
        )
        .map_err(|error| error.to_string())?;
    stylesheet
        .register_function(
            JAVA_NS,
            "org.metanorma.fop.global.Variables.setVariable",
            2,
            2,
            move |call| {
                let args = call_args(call);
                variables_set(&set_state, &args)
                    .map(FnReturn::String)
                    .map_err(|error| FnError::message(error.message()))
            },
        )
        .map_err(|error| error.to_string())?;

    type SimpleHandler = fn(&[String]) -> Result<String, ExtensionError>;
    type SimpleEntry = (&'static str, i32, SimpleHandler);
    let simple: &[SimpleEntry] = &[
        ("java.lang.String.new", 1, string_constructor),
        ("replaceAll", 3, replace_all),
        ("matches", 2, matches),
        ("toUpperCase", 1, upper),
        ("toLowerCase", 1, lower),
        ("trim", 1, trim),
        ("endsWith", 2, ends_with),
        ("startsWith", 2, starts_with),
        ("java.lang.Character.toUpperCase", 1, character_upper),
        ("java.lang.Character.toLowerCase", 1, character_lower),
        ("java.lang.Character.isUpperCase", 1, character_is_upper),
        ("java.lang.Character.isLowerCase", 1, character_is_lower),
        ("java.lang.Character.toChars", 1, character_to_chars),
        ("java.lang.Integer.parseInt", 1, integer_parse),
        ("java.util.Date.new", 0, date_new),
        ("getTime", 1, date_get_time),
        ("java.io.File.new", 1, file_new),
        ("exists", 1, file_exists),
        ("toPath", 1, file_to_path),
        (
            "java.nio.file.Files.deleteIfExists",
            1,
            files_delete_if_exists,
        ),
        ("javax.imageio.ImageIO.read", 1, image_read),
        ("java.util.Base64.getDecoder", 0, base64_decoder),
        ("decode", 2, base64_decode),
        ("java.io.ByteArrayInputStream.new", 1, byte_array_stream),
        (
            "org.metanorma.fop.utils.ImageUtils.getImageScale",
            3,
            image_scale,
        ),
        (
            "org.metanorma.fop.utils.ImageUtils.getImageWidth",
            3,
            image_width,
        ),
        (
            "org.metanorma.fop.utils.ImageUtils.convertWebPtoPNG",
            1,
            convert_webp,
        ),
        (
            "org.metanorma.fop.Util.getFilenameFromPath",
            1,
            filename_from_path,
        ),
        ("org.metanorma.fop.Util.unescape", 1, unescape_xml),
        ("org.metanorma.fop.Util.getURIFromPath", 1, uri_from_path),
        ("org.metanorma.fop.Util.getStringWidth", 2, string_width),
        (
            "org.metanorma.fop.Util.getStringWidthByFontSize",
            3,
            string_width_by_font_size,
        ),
        (
            "org.metanorma.fop.Util.syntaxHighlight",
            2,
            syntax_highlight,
        ),
        ("org.metanorma.fop.Util.parseCSS", 1, parse_css),
    ];
    for (local, arity, handler) in simple {
        register_fn(stylesheet, local, *arity, *handler)?;
    }
    register_fn(stylesheet, "getWidth", 1, |args| {
        image_token_dimension(args, true)
    })?;
    register_fn(stylesheet, "getHeight", 1, |args| {
        image_token_dimension(args, false)
    })?;
    Ok(())
}
