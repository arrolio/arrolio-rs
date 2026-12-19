//! Minimal deterministic ZIP archive support.
//!
//! The package formats this crate writes (EPUB, IDML) are ZIP archives. The
//! writer emits stored (uncompressed) entries with a fixed DOS timestamp so
//! identical inputs produce byte-identical archives. The reader parses the
//! End of Central Directory record, the Central Directory and each local file
//! header, and supports both stored (method 0) and raw-deflate (method 8)
//! entries. Malformed archives are rejected with [`ModelError::Zip`].
//!
//! ZIP64, encrypted entries and multi-disk archives are not supported and are
//! rejected with a typed error.

use std::collections::BTreeMap;
use std::io::Read;

use flate2::read::DeflateDecoder;

use crate::error::{ModelError, Result};

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_DIRECTORY_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_HEADER_SIGNATURE: u32 = 0x0403_4b50;

/// Fixed DOS timestamp (1980-01-01 00:00:00) for deterministic ZIP entries.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;

const STORED_METHOD: u16 = 0;
const DEFLATE_METHOD: u16 = 8;

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

/// CRC-32 (IEEE 802.3) checksum used by ZIP entries.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        let index = ((crc ^ u32::from(*byte)) & 0xFF) as usize;
        crc = CRC32_TABLE[index] ^ (crc >> 8);
    }
    !crc
}

/// Write `entries` as a deterministic ZIP archive.
///
/// Entries are written in the given order as stored (uncompressed) entries
/// with a fixed DOS timestamp, so identical inputs produce byte-identical
/// archives. Callers that need `mimetype` first (EPUB, IDML) must pass it as
/// the first entry.
pub fn write_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() as u16;

        // Local file header (stored, no extra field, fixed DOS timestamp).
        out.extend_from_slice(&LOCAL_HEADER_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&STORED_METHOD.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header.
        central.extend_from_slice(&CENTRAL_DIRECTORY_SIGNATURE.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&STORED_METHOD.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    let count = entries.len() as u16;

    // End of central directory record.
    out.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Read a ZIP archive into a `name -> data` map (directory entries are
/// skipped).
///
/// Supports stored (method 0) and deflate (method 8) entries. Each entry's
/// uncompressed size and CRC-32 are verified. Malformed archives, encrypted
/// entries, ZIP64 sentinels and unsupported compression methods return a
/// [`ModelError::Zip`].
pub fn read_zip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let eocd = find_end_of_central_directory(bytes)
        .ok_or_else(|| ModelError::Zip("missing end of central directory record".to_string()))?;
    let disk = read_u16(bytes, eocd + 4)?;
    let central_disk = read_u16(bytes, eocd + 6)?;
    if disk != 0 || central_disk != 0 {
        return Err(ModelError::Zip(
            "multi-disk ZIP archives are not supported".to_string(),
        ));
    }
    let entries_on_disk = read_u16(bytes, eocd + 8)?;
    let total_entries = read_u16(bytes, eocd + 10)?;
    if entries_on_disk != total_entries {
        return Err(ModelError::Zip(
            "ZIP entry count mismatch between disks".to_string(),
        ));
    }
    let central_size = read_u32(bytes, eocd + 12)?;
    let central_offset = read_u32(bytes, eocd + 16)?;
    if central_size == u32::MAX || central_offset == u32::MAX || total_entries == u16::MAX {
        return Err(ModelError::Zip(
            "ZIP64 archives are not supported".to_string(),
        ));
    }
    let central_start = central_offset as usize;
    let central_end = central_start
        .checked_add(central_size as usize)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| ModelError::Zip("central directory out of bounds".to_string()))?;

    let mut entries = BTreeMap::new();
    let mut cursor = central_start;
    for _ in 0..total_entries {
        if cursor + 46 > central_end {
            return Err(ModelError::Zip(
                "truncated central directory entry".to_string(),
            ));
        }
        if read_u32(bytes, cursor)? != CENTRAL_DIRECTORY_SIGNATURE {
            return Err(ModelError::Zip(
                "bad central directory signature".to_string(),
            ));
        }
        let flags = read_u16(bytes, cursor + 8)?;
        let method = read_u16(bytes, cursor + 10)?;
        let expected_crc = read_u32(bytes, cursor + 16)?;
        let compressed_size = read_u32(bytes, cursor + 20)?;
        let uncompressed_size = read_u32(bytes, cursor + 24)?;
        let name_len = read_u16(bytes, cursor + 28)? as usize;
        let extra_len = read_u16(bytes, cursor + 30)? as usize;
        let comment_len = read_u16(bytes, cursor + 32)? as usize;
        let local_offset = read_u32(bytes, cursor + 42)?;
        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .filter(|end| *end <= central_end)
            .ok_or_else(|| ModelError::Zip("central directory name out of bounds".to_string()))?;
        let name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| ModelError::Zip("ZIP entry name is not valid UTF-8".to_string()))?
            .to_string();
        cursor = name_end
            .checked_add(extra_len)
            .and_then(|value| value.checked_add(comment_len))
            .filter(|end| *end <= central_end)
            .ok_or_else(|| ModelError::Zip("central directory entry out of bounds".to_string()))?;

        // Directory entries carry no data.
        if name.ends_with('/') {
            continue;
        }
        if flags & 0x0001 != 0 {
            return Err(ModelError::Zip(format!(
                "encrypted ZIP entry `{name}` is not supported"
            )));
        }
        if compressed_size == u32::MAX || uncompressed_size == u32::MAX {
            return Err(ModelError::Zip(format!(
                "ZIP64 entry `{name}` is not supported"
            )));
        }

        let local = local_offset as usize;
        if local + 30 > bytes.len() {
            return Err(ModelError::Zip(format!(
                "local header for `{name}` out of bounds"
            )));
        }
        if read_u32(bytes, local)? != LOCAL_HEADER_SIGNATURE {
            return Err(ModelError::Zip(format!(
                "bad local file header signature for `{name}`"
            )));
        }
        let local_name_len = read_u16(bytes, local + 26)? as usize;
        let local_extra_len = read_u16(bytes, local + 28)? as usize;
        let data_start = local
            .checked_add(30)
            .and_then(|value| value.checked_add(local_name_len))
            .and_then(|value| value.checked_add(local_extra_len))
            .filter(|start| *start <= bytes.len())
            .ok_or_else(|| ModelError::Zip(format!("data offset for `{name}` out of bounds")))?;
        let data_end = data_start
            .checked_add(compressed_size as usize)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| ModelError::Zip(format!("data for `{name}` out of bounds")))?;
        let compressed = &bytes[data_start..data_end];
        let data = match method {
            STORED_METHOD => compressed.to_vec(),
            DEFLATE_METHOD => {
                let mut decoder = DeflateDecoder::new(compressed);
                let mut decoded = Vec::with_capacity(uncompressed_size as usize);
                decoder.read_to_end(&mut decoded).map_err(|error| {
                    ModelError::Zip(format!(
                        "deflate entry `{name}` could not be decoded: {error}"
                    ))
                })?;
                decoded
            }
            other => {
                return Err(ModelError::Zip(format!(
                    "unsupported compression method {other} for entry `{name}`"
                )));
            }
        };
        if data.len() != uncompressed_size as usize {
            return Err(ModelError::Zip(format!(
                "size mismatch for entry `{name}`: expected {uncompressed_size}, found {}",
                data.len()
            )));
        }
        if crc32(&data) != expected_crc {
            return Err(ModelError::Zip(format!("CRC mismatch for entry `{name}`")));
        }
        entries.insert(name, data);
    }
    Ok(entries)
}

fn find_end_of_central_directory(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let last = bytes.len() - 22;
    let first = last.saturating_sub(0xFFFF);
    for offset in (first..=last).rev() {
        if read_u32(bytes, offset).ok() != Some(EOCD_SIGNATURE) {
            continue;
        }
        let comment_len = match read_u16(bytes, offset + 20) {
            Ok(value) => value as usize,
            Err(_) => continue,
        };
        if offset + 22 + comment_len == bytes.len() {
            return Some(offset);
        }
    }
    None
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| ModelError::Zip("truncated ZIP archive".to_string()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| ModelError::Zip("truncated ZIP archive".to_string()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}
