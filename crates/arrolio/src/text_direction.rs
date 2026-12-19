//! Unicode text direction detection mirroring Ruby
//! `Arrolio::TextDirection`: the UAX #9 paragraph-level detection
//! (simplified) plus the RTL range tables.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedDirection {
    Ltr,
    Rtl,
    Mixed,
}

const RTL_RANGES: [(u32, u32); 8] = [
    (0x0590, 0x05FF),
    (0x0600, 0x06FF),
    (0x0700, 0x074F),
    (0x0750, 0x077F),
    (0x08A0, 0x08FF),
    (0xFB1D, 0xFB4F),
    (0xFB50, 0xFDFF),
    (0xFE70, 0xFEFF),
];

pub fn detect(text: &str) -> DetectedDirection {
    if text.is_empty() {
        return DetectedDirection::Ltr;
    }
    let rtl_count = text.chars().filter(|c| rtl(*c)).count();
    let ltr_count = text.chars().filter(|c| ltr(*c)).count();
    if rtl_count == 0 {
        return DetectedDirection::Ltr;
    }
    if ltr_count == 0 {
        return DetectedDirection::Rtl;
    }
    let ratio = rtl_count as f64 / (rtl_count + ltr_count) as f64;
    if ratio > 0.6 {
        DetectedDirection::Rtl
    } else if ratio < 0.3 {
        DetectedDirection::Ltr
    } else {
        DetectedDirection::Mixed
    }
}

pub fn rtl(character: char) -> bool {
    let code = character as u32;
    RTL_RANGES
        .iter()
        .any(|(start, end)| code >= *start && code <= *end)
}

pub fn ltr(character: char) -> bool {
    let code = character as u32;
    if code < 0x0041 || rtl(character) || neutral(character) {
        return false;
    }
    true
}

pub fn neutral(character: char) -> bool {
    character.is_whitespace() || character.is_ascii_digit() || !character.is_alphabetic()
}

pub fn reverse_for_rtl(text: &str) -> String {
    text.chars().rev().collect()
}
