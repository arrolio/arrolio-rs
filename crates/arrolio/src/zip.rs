//! ZIP archive support backed by `omnizip`.
//!
//! EPUB and IDML packages are written deterministically: `mimetype` first as
//! a stored entry, entries in caller order, and a fixed DOS timestamp so
//! identical inputs produce byte-identical archives. Reads use omnizip's
//! bounded archive reader with explicit entry/size limits and CRC validation.

use std::collections::BTreeMap;

use omnizip::archive_core::{
    crc32 as omnizip_crc32, ArchiveReader, ArchiveWriter, EntryKind, NewEntry, WriteOptions,
};
use omnizip::zip::{ZipMethod, ZipReader, ZipWriter};

use crate::error::{ModelError, Result};

/// Maximum number of entries accepted from an untrusted package.
const MAX_ZIP_ENTRIES: usize = 100_000;
/// Maximum uncompressed size of one entry (512 MiB).
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum total uncompressed bytes read from one package (2 GiB).
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// CRC-32 (IEEE 802.3) checksum used by ZIP entries.
pub fn crc32(data: &[u8]) -> u32 {
    omnizip_crc32(data)
}

fn zip_error(error: omnizip::archive_core::ArchiveError) -> ModelError {
    ModelError::Zip(error.to_string())
}

/// Write `entries` as a deterministic ZIP archive.
///
/// Entries are written in the given order as stored (uncompressed) entries
/// with a fixed DOS timestamp, so identical inputs produce byte-identical
/// archives. Callers that need `mimetype` first (EPUB, IDML) must pass it as
/// the first entry.
pub fn write_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let options = WriteOptions::deterministic().with_mtime(0);
    let mut writer = ZipWriter::new().with_method(ZipMethod::Store);
    for (name, data) in entries {
        let entry = NewEntry::file(name.as_str(), &options);
        writer.add_file(&entry, data, &options).map_err(zip_error)?;
    }
    writer.finish_bytes().map_err(zip_error)
}

/// Read a ZIP archive into a `name -> data` map (directory entries are
/// skipped).
///
/// Delegates parsing and decompression to omnizip; entries are bounded by
/// `MAX_ZIP_ENTRIES` (100,000), `MAX_ENTRY_BYTES` (512 MiB) and
/// `MAX_TOTAL_BYTES` (2 GiB), and CRC-32/size mismatches are rejected.
pub fn read_zip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    read_zip_with_limits(bytes, MAX_ZIP_ENTRIES, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES)
}

fn read_zip_with_limits(
    bytes: &[u8],
    max_entries: usize,
    max_entry_bytes: u64,
    max_total_bytes: u64,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut reader = ZipReader::from_bytes(bytes).map_err(zip_error)?;
    let metadata = reader.entries().map_err(zip_error)?;
    if metadata.len() > max_entries {
        return Err(ModelError::Zip(format!(
            "ZIP archive contains {} entries (limit {max_entries})",
            metadata.len()
        )));
    }
    let mut entries = BTreeMap::new();
    let mut total: u64 = 0;
    for (index, entry) in metadata.iter().enumerate() {
        if entry.name.ends_with('/') || matches!(entry.kind, EntryKind::Directory) {
            continue;
        }
        if let Some(size) = entry.size {
            if size > max_entry_bytes {
                return Err(ModelError::Zip(format!(
                    "ZIP entry `{}` is too large ({size} bytes)",
                    entry.name
                )));
            }
            total = total.saturating_add(size);
            if total > max_total_bytes {
                return Err(ModelError::Zip(format!(
                    "ZIP package expands past the {max_total_bytes}-byte total limit"
                )));
            }
        }
        let data = reader.read_entry(index).map_err(zip_error)?;
        if data.len() as u64 > max_entry_bytes {
            return Err(ModelError::Zip(format!(
                "ZIP entry `{}` exceeds the {max_entry_bytes}-byte limit",
                entry.name
            )));
        }
        entries.insert(entry.name.clone(), data);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDML_MIMETYPE: &[u8] = b"application/vnd.adobe.indesign-idml-package";

    fn sample_entries() -> Vec<(String, Vec<u8>)> {
        vec![
            ("mimetype".to_string(), IDML_MIMETYPE.to_vec()),
            ("designmap.xml".to_string(), b"<Document/>".to_vec()),
            ("Stories/Story_u1.xml".to_string(), b"<Story/>".to_vec()),
        ]
    }

    fn local_header_offset(bytes: &[u8], name: &str) -> usize {
        let signature = 0x0403_4b50u32.to_le_bytes();
        let mut offset = 0;
        while offset + 30 <= bytes.len() {
            if bytes[offset..offset + 4] == signature {
                let name_len =
                    u16::from_le_bytes([bytes[offset + 26], bytes[offset + 27]]) as usize;
                if bytes.get(offset + 30..offset + 30 + name_len) == Some(name.as_bytes()) {
                    return offset;
                }
            }
            offset += 1;
        }
        panic!("no local header for `{name}`");
    }

    #[test]
    fn writes_stored_mimetype_first_without_extra_fields() {
        let entries = sample_entries();
        let bytes = write_zip(&entries).expect("ZIP encodes");
        let offset = local_header_offset(&bytes, "mimetype");
        assert_eq!(offset, 0, "mimetype must be the first local entry");
        let method = u16::from_le_bytes([bytes[offset + 8], bytes[offset + 9]]);
        assert_eq!(method, 0, "mimetype must be stored");
        let extra_len = u16::from_le_bytes([bytes[offset + 28], bytes[offset + 29]]);
        assert_eq!(extra_len, 0, "mimetype must not carry extra fields");
        let name_len = u16::from_le_bytes([bytes[offset + 26], bytes[offset + 27]]) as usize;
        let data_start = offset + 30 + name_len;
        assert_eq!(
            &bytes[data_start..data_start + IDML_MIMETYPE.len()],
            IDML_MIMETYPE
        );
        assert!(local_header_offset(&bytes, "designmap.xml") > data_start);
        assert!(
            local_header_offset(&bytes, "Stories/Story_u1.xml")
                > local_header_offset(&bytes, "designmap.xml")
        );
    }

    #[test]
    fn output_is_deterministic() {
        let entries = sample_entries();
        let first = write_zip(&entries).expect("ZIP encodes");
        let second = write_zip(&entries).expect("ZIP encodes");
        assert_eq!(first, second);
    }

    #[test]
    fn roundtrips_large_parts_in_archive_order() {
        let payload: Vec<u8> = (0..(2 * 1024 * 1024u32))
            .map(|index| (index % 251) as u8)
            .collect();
        let entries = vec![
            ("mimetype".to_string(), IDML_MIMETYPE.to_vec()),
            ("Resources/Image_large.bin".to_string(), payload.clone()),
            ("designmap.xml".to_string(), b"<Document/>".to_vec()),
        ];
        let bytes = write_zip(&entries).expect("ZIP encodes");
        assert!(
            local_header_offset(&bytes, "Resources/Image_large.bin")
                < local_header_offset(&bytes, "designmap.xml")
        );
        let parsed = read_zip(&bytes).expect("ZIP decodes");
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed.get("Resources/Image_large.bin").map(Vec::as_slice),
            Some(payload.as_slice())
        );
        assert_eq!(
            parsed.get("mimetype").map(Vec::as_slice),
            Some(IDML_MIMETYPE)
        );
    }

    #[test]
    fn rejects_malformed_archives() {
        assert!(read_zip(b"not a zip").is_err());
        let bytes = write_zip(&sample_entries()).expect("ZIP encodes");
        assert!(read_zip(&bytes[..bytes.len() / 2]).is_err());
    }

    #[test]
    fn enforces_entry_and_size_limits() {
        let entries = sample_entries();
        let bytes = write_zip(&entries).expect("ZIP encodes");
        assert!(read_zip_with_limits(&bytes, 2, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES).is_err());
        assert!(
            read_zip_with_limits(&bytes, MAX_ZIP_ENTRIES, 4, MAX_TOTAL_BYTES).is_err(),
            "entry size limit"
        );
        assert!(
            read_zip_with_limits(&bytes, MAX_ZIP_ENTRIES, MAX_ENTRY_BYTES, 16).is_err(),
            "total size limit"
        );
        let parsed = read_zip_with_limits(&bytes, 3, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES)
            .expect("entries fit within limits");
        assert_eq!(parsed.len(), 3);
    }
}
