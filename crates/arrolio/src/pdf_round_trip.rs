//! File-level PDF read-back and round-trip serialization.
//!
//! Reads classic cross-reference tables and PDF 1.5+ cross-reference
//! streams (including compressed object streams) into
//! [`eikogram_pdf::Document`], and writes a valid classic-xref PDF with
//! the same objects, streams, and trailer entries. Content streams are
//! carried byte-for-byte with their `/Filter` dictionaries intact, so a
//! parsed PDF round-trips without changing its page content.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;

use eikogram_pdf::{Document, Object, Parser, Tokenizer, Value};
use flate2::read::ZlibDecoder;

use crate::error::{ModelError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    Free,
    Offset { offset: usize, gen: i64 },
    Compressed { stream: i64, index: usize },
}

struct XrefSectionData {
    entries: Vec<(i64, Location)>,
    trailer: Vec<(Value, Value)>,
    xref_stream_oid: Option<i64>,
}

fn pdf_error(message: impl Into<String>) -> ModelError {
    ModelError::Validation(message.into())
}

/// Parses PDF bytes into a [`Document`], supporting classic xref tables,
/// xref streams, incremental `/Prev` chains, and compressed object streams.
pub fn parse_pdf(bytes: &[u8]) -> Result<Document> {
    let version = pdf_version(bytes);
    let startxref = find_startxref(bytes)?;
    let mut locations: BTreeMap<i64, Location> = BTreeMap::new();
    let mut trailer_entries: Option<Vec<(Value, Value)>> = None;
    let mut xref_stream_oids: BTreeSet<i64> = BTreeSet::new();
    let mut seen_offsets: BTreeSet<usize> = BTreeSet::new();
    let mut next_offset = Some(startxref);

    while let Some(offset) = next_offset {
        if !seen_offsets.insert(offset) {
            break;
        }
        let section = read_xref_section(bytes, offset)?;
        let section_prev = dict_int(&section.trailer, b"Prev");
        for (oid, location) in section.entries {
            locations.entry(oid).or_insert(location);
        }
        if let Some(oid) = section.xref_stream_oid {
            xref_stream_oids.insert(oid);
        }
        match &mut trailer_entries {
            Some(trailer) => {
                for (key, value) in section.trailer {
                    if !trailer.iter().any(|(existing, _)| existing == &key) {
                        trailer.push((key, value));
                    }
                }
            }
            None => trailer_entries = Some(section.trailer),
        }
        next_offset = section_prev.and_then(|value| usize::try_from(value).ok());
    }

    let Some(trailer_entries) = trailer_entries else {
        return Err(pdf_error("PDF has no cross-reference section"));
    };

    let mut normal_objects: BTreeMap<i64, (i64, Value)> = BTreeMap::new();
    for (oid, location) in &locations {
        if let Location::Offset { offset, gen } = location {
            let (parsed_oid, _parsed_gen, value) =
                parse_indirect_at(bytes, *offset).map_err(|error| {
                    pdf_error(format!("cannot parse object {oid} at {offset}: {error}"))
                })?;
            if parsed_oid != *oid {
                return Err(pdf_error(format!(
                    "xref entry for object {oid} points to object {parsed_oid}"
                )));
            }
            normal_objects.insert(*oid, (*gen, value));
        }
    }

    let mut compressed_groups: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (oid, location) in &locations {
        if let Location::Compressed { stream, .. } = location {
            compressed_groups.entry(*stream).or_default().push(*oid);
        }
    }
    let mut compressed_objects: BTreeMap<i64, Value> = BTreeMap::new();
    for (stream_oid, target_oids) in &compressed_groups {
        let Some((
            _,
            Value::Stream {
                dict,
                bytes: stream_bytes,
            },
        )) = normal_objects.get(stream_oid)
        else {
            return Err(pdf_error(format!(
                "compressed object stream {stream_oid} is missing"
            )));
        };
        let decoded = decode_stream(dict, stream_bytes)?;
        let count = dict_int(dict, b"N")
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| pdf_error(format!("object stream {stream_oid} has no /N")))?;
        let first = dict_int(dict, b"First")
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| pdf_error(format!("object stream {stream_oid} has no /First")))?;
        if first > decoded.len() {
            return Err(pdf_error(format!(
                "object stream {stream_oid} /First exceeds stream length"
            )));
        }
        let header_ints = parse_ascii_ints(&decoded[..first]);
        if header_ints.len() < count * 2 {
            return Err(pdf_error(format!(
                "object stream {stream_oid} header has {} entries for {count} objects",
                header_ints.len() / 2
            )));
        }
        for index in 0..count {
            let object_number = header_ints[index * 2];
            let relative_offset = header_ints[index * 2 + 1];
            let start = first
                .checked_add(usize::try_from(relative_offset).map_err(|_| {
                    pdf_error(format!("object stream {stream_oid} has a negative offset"))
                })?)
                .ok_or_else(|| pdf_error(format!("object stream {stream_oid} offset overflow")))?;
            if start > decoded.len() {
                return Err(pdf_error(format!(
                    "object stream {stream_oid} object {object_number} starts past end"
                )));
            }
            let mut parser = Parser::new(Tokenizer::at(&decoded, start));
            let value = parser.parse_value()?.ok_or_else(|| {
                pdf_error(format!(
                    "object stream {stream_oid} object {object_number} is empty"
                ))
            })?;
            compressed_objects.insert(object_number, value);
        }
        for target in target_oids {
            if !compressed_objects.contains_key(target) {
                return Err(pdf_error(format!(
                    "object stream {stream_oid} did not contain compressed object {target}"
                )));
            }
        }
    }

    let mut structural_oids = xref_stream_oids;
    structural_oids.extend(compressed_groups.keys().copied());
    let mut objects = HashMap::new();
    for (oid, (gen, value)) in normal_objects {
        if structural_oids.contains(&oid) {
            continue;
        }
        objects.insert(oid, Object::indirect(value, oid, gen));
    }
    for (oid, value) in compressed_objects {
        if structural_oids.contains(&oid) {
            continue;
        }
        objects.insert(oid, Object::indirect(value, oid, 0));
    }

    Ok(Document {
        version,
        linearization: None,
        xref: None,
        objects,
        trailer: Some(Value::Dictionary(trailer_entries)),
    })
}

/// Serializes a [`Document`] to PDF bytes with a classic xref table.
pub fn write_pdf(document: &Document) -> Vec<u8> {
    let mut out = Vec::new();
    let version = document.version.as_deref().unwrap_or("1.7");
    out.extend_from_slice(format!("%PDF-{version}\n").as_bytes());
    out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

    let mut offsets: BTreeMap<i64, usize> = BTreeMap::new();
    let mut max_oid = 0i64;
    for (oid, object) in &document.objects {
        if *oid <= 0 {
            continue;
        }
        let indirect = Object::indirect(object.value.clone(), *oid, object.gen);
        offsets.insert(*oid, out.len());
        out.extend_from_slice(&eikogram_pdf::serialize_indirect(&indirect));
        max_oid = max_oid.max(*oid);
    }

    let xref_position = out.len();
    out.extend_from_slice(b"xref\n");
    out.extend_from_slice(format!("0 {}\n", max_oid + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for oid in 1..=max_oid {
        if let Some(offset) = offsets.get(&oid) {
            let gen = document
                .objects
                .get(&oid)
                .map(|object| object.gen)
                .unwrap_or(0);
            out.extend_from_slice(format!("{offset:010} {gen:05} n \n").as_bytes());
        } else {
            out.extend_from_slice(b"0000000000 65535 f \n");
        }
    }

    let mut trailer_entries: Vec<(Value, Value)> = Vec::new();
    if let Some(Value::Dictionary(entries)) = &document.trailer {
        for (key, value) in entries {
            if let Value::Name(name) = key {
                if matches!(
                    name.as_slice(),
                    b"Size"
                        | b"Prev"
                        | b"XRefStm"
                        | b"Type"
                        | b"W"
                        | b"Index"
                        | b"Filter"
                        | b"DecodeParms"
                        | b"Length"
                ) {
                    continue;
                }
            }
            trailer_entries.push((key.clone(), value.clone()));
        }
    }
    trailer_entries.push((Value::name(b"Size"), Value::Integer(max_oid + 1)));
    let trailer = Value::Dictionary(trailer_entries);
    out.extend_from_slice(b"trailer\n");
    out.extend_from_slice(&eikogram_pdf::serialize(&trailer).unwrap_or_default());
    out.extend_from_slice(b"\nstartxref\n");
    out.extend_from_slice(format!("{xref_position}\n%%EOF\n").as_bytes());
    out
}

/// Convenience round-trip: parse PDF bytes and serialize them back.
pub fn round_trip(bytes: &[u8]) -> Result<Vec<u8>> {
    let document = parse_pdf(bytes)?;
    Ok(write_pdf(&document))
}

fn parse_indirect_at(bytes: &[u8], offset: usize) -> Result<(i64, i64, Value)> {
    if offset >= bytes.len() {
        return Err(pdf_error(format!(
            "object offset {offset} is past end of file"
        )));
    }
    let mut parser = Parser::new(Tokenizer::at(bytes, offset));
    parser
        .parse_indirect_object()?
        .ok_or_else(|| pdf_error(format!("no indirect object at offset {offset}")))
}

fn read_xref_section(bytes: &[u8], offset: usize) -> Result<XrefSectionData> {
    let cursor = skip_whitespace_and_comments(bytes, offset);
    if bytes
        .get(cursor..)
        .is_some_and(|rest| rest.starts_with(b"xref"))
    {
        parse_classic_xref(bytes, cursor + 4)
    } else {
        parse_xref_stream(bytes, cursor)
    }
}

fn parse_classic_xref(bytes: &[u8], mut cursor: usize) -> Result<XrefSectionData> {
    let mut entries = Vec::new();
    loop {
        cursor = skip_whitespace_and_comments(bytes, cursor);
        if bytes
            .get(cursor..)
            .is_some_and(|rest| rest.starts_with(b"trailer"))
        {
            cursor += b"trailer".len();
            break;
        }
        let (start, after_start) = read_integer(bytes, cursor)?;
        let (count, after_count) = read_integer(bytes, after_start)?;
        cursor = after_count;
        let count =
            usize::try_from(count).map_err(|_| pdf_error("negative xref subsection size"))?;
        for index in 0..count {
            cursor = skip_spaces(bytes, cursor);
            let (entry_offset, after_offset) = read_integer(bytes, cursor)?;
            let (generation, after_gen) = read_integer(bytes, after_offset)?;
            let marker_pos = skip_spaces(bytes, after_gen);
            let marker = *bytes
                .get(marker_pos)
                .ok_or_else(|| pdf_error("truncated xref entry"))?;
            cursor = marker_pos + 1;
            let oid = start
                .checked_add(index as i64)
                .ok_or_else(|| pdf_error("xref object number overflow"))?;
            let location = if marker == b'n' {
                Location::Offset {
                    offset: usize::try_from(entry_offset)
                        .map_err(|_| pdf_error("negative xref object offset"))?,
                    gen: generation,
                }
            } else if marker == b'f' {
                Location::Free
            } else {
                return Err(pdf_error(format!(
                    "unexpected xref entry marker {:?}",
                    marker as char
                )));
            };
            entries.push((oid, location));
        }
    }
    let value = {
        let mut parser = Parser::new(Tokenizer::at(bytes, cursor));
        parser
            .parse_value()?
            .ok_or_else(|| pdf_error("missing trailer dictionary"))?
    };
    let Value::Dictionary(trailer) = value else {
        return Err(pdf_error("trailer is not a dictionary"));
    };
    Ok(XrefSectionData {
        entries,
        trailer,
        xref_stream_oid: None,
    })
}

fn parse_xref_stream(bytes: &[u8], offset: usize) -> Result<XrefSectionData> {
    let (oid, _gen, value) = parse_indirect_at(bytes, offset)?;
    let Value::Stream {
        dict,
        bytes: stream_bytes,
    } = value
    else {
        return Err(pdf_error(format!(
            "cross-reference object at {offset} is not a stream"
        )));
    };
    let is_xref = dict_name(&dict, b"Type").as_deref() == Some(&b"XRef"[..]);
    if !is_xref {
        return Err(pdf_error(format!(
            "object {oid} at startxref offset is not an xref stream"
        )));
    }
    let decoded = decode_stream(&dict, &stream_bytes)?;
    let widths =
        dict_int_array(&dict, b"W").ok_or_else(|| pdf_error("xref stream has no /W array"))?;
    if widths.len() != 3 {
        return Err(pdf_error("xref stream /W must have three entries"));
    }
    let size = dict_int(&dict, b"Size")
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| pdf_error("xref stream has no /Size"))?;
    let index = dict_int_array(&dict, b"Index").unwrap_or_else(|| vec![0, size as i64]);
    if !index.len().is_multiple_of(2) {
        return Err(pdf_error("xref stream /Index must have even length"));
    }
    let widths: Vec<usize> = widths
        .into_iter()
        .map(|width| usize::try_from(width).map_err(|_| pdf_error("negative xref /W width")))
        .collect::<Result<Vec<_>>>()?;
    let entry_width = widths.iter().sum::<usize>();
    if entry_width == 0 {
        return Err(pdf_error("xref stream /W entry width is zero"));
    }
    let mut entries = Vec::new();
    let mut cursor = 0usize;
    for pair in index.chunks(2) {
        let start = pair[0];
        let count =
            usize::try_from(pair[1]).map_err(|_| pdf_error("negative xref subsection count"))?;
        for item in 0..count {
            let entry = decoded
                .get(cursor..cursor + entry_width)
                .ok_or_else(|| pdf_error("xref stream data is shorter than its /Index declares"))?;
            let mut field_cursor = 0usize;
            let field_type = read_be_field(entry, &mut field_cursor, widths[0]).unwrap_or(1);
            let field2 = read_be_field(entry, &mut field_cursor, widths[1]).unwrap_or(0);
            let field3 = read_be_field(entry, &mut field_cursor, widths[2]).unwrap_or(0);
            cursor += entry_width;
            let oid = start
                .checked_add(i64::try_from(item).map_err(|_| pdf_error("xref count overflow"))?)
                .ok_or_else(|| pdf_error("xref object number overflow"))?;
            let location = match field_type {
                0 => Location::Free,
                1 => Location::Offset {
                    offset: usize::try_from(field2)
                        .map_err(|_| pdf_error("negative xref object offset"))?,
                    gen: i64::try_from(field3)
                        .map_err(|_| pdf_error("xref generation overflow"))?,
                },
                2 => Location::Compressed {
                    stream: i64::try_from(field2)
                        .map_err(|_| pdf_error("object stream number overflow"))?,
                    index: usize::try_from(field3)
                        .map_err(|_| pdf_error("object stream index overflow"))?,
                },
                other => {
                    return Err(pdf_error(format!("unknown xref stream entry type {other}")));
                }
            };
            entries.push((oid, location));
        }
    }
    Ok(XrefSectionData {
        entries,
        trailer: dict,
        xref_stream_oid: Some(oid),
    })
}

fn read_be_field(entry: &[u8], cursor: &mut usize, width: usize) -> Option<u64> {
    if width == 0 {
        return None;
    }
    let slice = entry.get(*cursor..*cursor + width)?;
    *cursor += width;
    let mut value = 0u64;
    for byte in slice {
        value = (value << 8) | u64::from(*byte);
    }
    Some(value)
}

fn decode_stream(dict: &[(Value, Value)], bytes: &[u8]) -> Result<Vec<u8>> {
    let filters = match dict.get_value(b"Filter") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Name(name)) => vec![name.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Name(name) => Ok(name.clone()),
                _ => Err(pdf_error("stream /Filter array must contain names")),
            })
            .collect::<Result<Vec<_>>>()?,
        Some(_) => return Err(pdf_error("stream /Filter must be a name or array")),
    };
    let mut data = bytes.to_vec();
    for filter in filters {
        match filter.as_slice() {
            b"FlateDecode" | b"Fl" => {
                let mut decoder = ZlibDecoder::new(data.as_slice());
                let mut decoded = Vec::new();
                decoder
                    .read_to_end(&mut decoded)
                    .map_err(|error| pdf_error(format!("FlateDecode failed: {error}")))?;
                data = decoded;
            }
            other => {
                return Err(pdf_error(format!(
                    "unsupported PDF stream filter {}",
                    String::from_utf8_lossy(other)
                )));
            }
        }
    }
    Ok(data)
}

trait DictExt {
    fn get_value(&self, key: &[u8]) -> Option<&Value>;
}

impl DictExt for [(Value, Value)] {
    fn get_value(&self, key: &[u8]) -> Option<&Value> {
        self.iter()
            .find(|(entry_key, _)| matches!(entry_key, Value::Name(name) if name == key))
            .map(|(_, value)| value)
    }
}

fn dict_int(dict: &[(Value, Value)], key: &[u8]) -> Option<i64> {
    match dict.get_value(key)? {
        Value::Integer(value) => Some(*value),
        _ => None,
    }
}

fn dict_name(dict: &[(Value, Value)], key: &[u8]) -> Option<Vec<u8>> {
    match dict.get_value(key)? {
        Value::Name(name) => Some(name.clone()),
        _ => None,
    }
}

fn dict_int_array(dict: &[(Value, Value)], key: &[u8]) -> Option<Vec<i64>> {
    let Value::Array(items) = dict.get_value(key)? else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            Value::Integer(value) => Some(*value),
            _ => None,
        })
        .collect()
}

fn parse_ascii_ints(bytes: &[u8]) -> Vec<i64> {
    std::str::from_utf8(bytes)
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|token| token.parse::<i64>().ok())
        .collect()
}

fn pdf_version(bytes: &[u8]) -> Option<String> {
    let window = &bytes[..bytes.len().min(1024)];
    let position = window.windows(5).position(|window| window == b"%PDF-")?;
    let text = &window[position + 5..];
    let end = text
        .iter()
        .position(|byte| !byte.is_ascii_digit() && *byte != b'.')
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&text[..end]).into_owned())
}

fn find_startxref(bytes: &[u8]) -> Result<usize> {
    let start = bytes.len().saturating_sub(1024);
    let window = &bytes[start..];
    let relative = window
        .windows(9)
        .rposition(|window| window == b"startxref")
        .ok_or_else(|| pdf_error("PDF has no startxref"))?;
    let position = start + relative + 9;
    let (offset, _) = read_integer(bytes, position)?;
    usize::try_from(offset).map_err(|_| pdf_error("startxref is negative"))
}

fn read_integer(bytes: &[u8], start: usize) -> Result<(i64, usize)> {
    let mut cursor = skip_spaces(bytes, start);
    let negative = bytes.get(cursor) == Some(&b'-');
    if negative || bytes.get(cursor) == Some(&b'+') {
        cursor += 1;
    }
    let digit_start = cursor;
    while bytes.get(cursor).is_some_and(|byte| byte.is_ascii_digit()) {
        cursor += 1;
    }
    if cursor == digit_start {
        return Err(pdf_error(format!("expected integer at offset {start}")));
    }
    let text = std::str::from_utf8(&bytes[digit_start..cursor])
        .map_err(|_| pdf_error("non-UTF8 integer"))?;
    let mut value: i64 = text
        .parse()
        .map_err(|_| pdf_error(format!("invalid integer at offset {start}")))?;
    if negative {
        value = -value;
    }
    Ok((value, cursor))
}

fn skip_spaces(bytes: &[u8], mut cursor: usize) -> usize {
    while bytes
        .get(cursor)
        .is_some_and(|byte| matches!(byte, b'\0' | b'\t' | b'\n' | b'\x0c' | b'\r' | b' '))
    {
        cursor += 1;
    }
    cursor
}

fn skip_whitespace_and_comments(bytes: &[u8], mut cursor: usize) -> usize {
    loop {
        let next = skip_spaces(bytes, cursor);
        if bytes.get(next) == Some(&b'%') {
            let mut comment_end = next;
            while bytes
                .get(comment_end)
                .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
            {
                comment_end += 1;
            }
            cursor = comment_end;
        } else {
            return next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn deflate(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).expect("writes compressed bytes");
        encoder.finish().expect("finishes compressed stream")
    }

    #[test]
    fn classic_pdf_round_trips_objects_and_trailer() {
        let mut document = Document {
            version: Some("1.7".to_string()),
            linearization: None,
            xref: None,
            objects: HashMap::new(),
            trailer: Some(Value::Dictionary(vec![(
                Value::name(b"Root"),
                Value::Reference { oid: 1, gen: 0 },
            )])),
        };
        document.objects.insert(
            1,
            Object::indirect(
                Value::Dictionary(vec![
                    (Value::name(b"Type"), Value::name(b"Catalog")),
                    (Value::name(b"Pages"), Value::Reference { oid: 2, gen: 0 }),
                ]),
                1,
                0,
            ),
        );
        document.objects.insert(
            2,
            Object::indirect(
                Value::Dictionary(vec![
                    (Value::name(b"Type"), Value::name(b"Pages")),
                    (Value::name(b"Kids"), Value::Array(Vec::new())),
                    (Value::name(b"Count"), Value::Integer(0)),
                ]),
                2,
                0,
            ),
        );
        let bytes = write_pdf(&document);
        let parsed = parse_pdf(&bytes).expect("classic PDF parses");
        assert_eq!(parsed.version.as_deref(), Some("1.7"));
        assert_eq!(parsed.objects.len(), 2);
        assert_eq!(
            parsed.objects.get(&1).expect("catalog").value.get(b"Type"),
            Some(&Value::name(b"Catalog"))
        );
        assert_eq!(
            parsed.objects.get(&2).expect("pages").value.get(b"Count"),
            Some(&Value::Integer(0))
        );
        assert!(
            eikogram_pdf::parse(&bytes).is_ok(),
            "classic writer output parses"
        );
    }

    #[test]
    fn xref_stream_and_object_stream_pdf_round_trips() {
        let object_one = b"<< /Type /Catalog /Pages 2 0 R >>";
        let object_two = b"<< /Type /Pages /Kids [] /Count 0 >>";
        let header = format!("1 0 2 {}\n", object_one.len() + 1).into_bytes();
        let mut object_stream_content = header.clone();
        object_stream_content.extend_from_slice(object_one);
        object_stream_content.extend_from_slice(b"\n");
        object_stream_content.extend_from_slice(object_two);
        let compressed_object_stream = deflate(&object_stream_content);

        let mut out = b"%PDF-1.7\n".to_vec();
        let object_stream_offset = out.len();
        out.extend_from_slice(
            format!(
                "4 0 obj\n<< /Type /ObjStm /N 2 /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                header.len(),
                compressed_object_stream.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&compressed_object_stream);
        out.extend_from_slice(b"\nendstream\nendobj\n");

        let xref_offset = out.len();
        let xref_entries: [(u8, u16, u8); 5] = [
            (0, 0, 0),
            (2, 4, 0),
            (2, 4, 1),
            (1, u16::try_from(xref_offset).expect("xref offset fits"), 0),
            (
                1,
                u16::try_from(object_stream_offset).expect("object stream offset fits"),
                0,
            ),
        ];
        let mut xref_data = Vec::new();
        for (kind, field2, field3) in xref_entries {
            xref_data.push(kind);
            xref_data.extend_from_slice(&field2.to_be_bytes());
            xref_data.push(field3);
        }
        let compressed_xref = deflate(&xref_data);
        out.extend_from_slice(
            format!(
                "3 0 obj\n<< /Type /XRef /Size 5 /Root 1 0 R /W [1 2 1] /Index [0 5] /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed_xref.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&compressed_xref);
        out.extend_from_slice(
            format!("\nendstream\nendobj\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
        );

        let parsed = parse_pdf(&out).expect("xref-stream PDF parses");
        assert_eq!(parsed.version.as_deref(), Some("1.7"));
        assert_eq!(parsed.objects.len(), 2);
        assert!(!parsed.objects.contains_key(&3));
        assert!(!parsed.objects.contains_key(&4));
        assert_eq!(
            parsed.objects.get(&1).expect("catalog").value.get(b"Type"),
            Some(&Value::name(b"Catalog"))
        );
        assert_eq!(
            parsed.objects.get(&2).expect("pages").value.get(b"Type"),
            Some(&Value::name(b"Pages"))
        );
        let written = write_pdf(&parsed);
        let reparsed = parse_pdf(&written).expect("written PDF parses");
        assert_eq!(reparsed.objects.len(), 2);
        assert_eq!(
            reparsed
                .objects
                .get(&1)
                .expect("catalog")
                .value
                .get(b"Type"),
            Some(&Value::name(b"Catalog"))
        );
        assert!(eikogram_pdf::parse(&written).is_ok(), "written xref parses");
    }

    #[test]
    fn incremental_update_chain_merges_all_sections() {
        let mut out = b"%PDF-1.4\n".to_vec();
        let off1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Revision 1 >>\nendobj\n");
        let off4 = out.len();
        out.extend_from_slice(b"4 0 obj\n<< /Kept true >>\nendobj\n");
        let xref1 = out.len();
        out.extend_from_slice(
            format!(
                "xref\n0 2\n0000000000 65535 f \n{off1:010} 00000 n \n\
                 4 1\n{off4:010} 00000 n \ntrailer\n<< /Size 5 /Root 1 0 R >>\n"
            )
            .as_bytes(),
        );

        let off1b = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Revision 2 >>\nendobj\n");
        let off2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Revision 1 >>\nendobj\n");
        let xref2 = out.len();
        out.extend_from_slice(
            format!(
                "xref\n1 2\n{off1b:010} 00000 n \n{off2:010} 00000 n \n\
                 trailer\n<< /Size 5 /Prev {xref1} >>\n"
            )
            .as_bytes(),
        );

        let off2b = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Revision 2 >>\nendobj\n");
        let off3 = out.len();
        out.extend_from_slice(b"3 0 obj\n<< /Revision 1 >>\nendobj\n");
        let xref3 = out.len();
        out.extend_from_slice(
            format!(
                "xref\n2 2\n{off2b:010} 00000 n \n{off3:010} 00000 n \n\
                 trailer\n<< /Size 5 /Prev {xref2} >>\n\
                 startxref\n{xref3}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let parsed = parse_pdf(&out).expect("incremental PDF parses");
        assert_eq!(
            parsed
                .objects
                .get(&1)
                .expect("object 1")
                .value
                .get(b"Revision"),
            Some(&Value::Integer(2))
        );
        assert_eq!(
            parsed
                .objects
                .get(&2)
                .expect("object 2")
                .value
                .get(b"Revision"),
            Some(&Value::Integer(2))
        );
        assert_eq!(
            parsed
                .objects
                .get(&3)
                .expect("object 3")
                .value
                .get(b"Revision"),
            Some(&Value::Integer(1))
        );
        assert_eq!(
            parsed.objects.get(&4).expect("object 4").value.get(b"Kept"),
            Some(&Value::Boolean(true))
        );
        let Some(Value::Dictionary(trailer)) = &parsed.trailer else {
            panic!("parsed trailer is a dictionary");
        };
        assert_eq!(
            trailer.get_value(b"Root"),
            Some(&Value::Reference { oid: 1, gen: 0 })
        );
    }
}
