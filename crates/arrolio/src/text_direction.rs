//! Unicode text direction detection mirroring Ruby
//! `Arrolio::TextDirection`: the UAX #9 paragraph-level detection
//! (simplified) plus the RTL range tables. Base direction and embedding
//! levels use the `unicode-bidi` crate's UAX #9 implementation.

use crate::common::Direction;
use unicode_bidi::Level;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedDirection {
    Ltr,
    Rtl,
    Mixed,
}

/// Resolves the UAX #9 paragraph base direction (rules P2/P3): an explicit
/// direction wins; otherwise the direction of the first strong character
/// across `text` is used, skipping paragraph separators; neutral-only text
/// defaults to LTR (rule P3).
pub fn base_direction(text: &str, explicit: Option<Direction>) -> Direction {
    if let Some(direction) = explicit {
        return direction;
    }
    match unicode_bidi::get_base_direction_full(text) {
        unicode_bidi::Direction::Rtl => Direction::Rtl,
        _ => Direction::Ltr,
    }
}

/// Resolves UAX #9 embedding levels for a paragraph: one level per
/// character in logical order (even levels are left-to-right, odd levels
/// right-to-left).
pub fn paragraph_levels(text: &str, explicit: Option<Direction>) -> Vec<u8> {
    let level = match base_direction(text, explicit) {
        Direction::Ltr => Level::ltr(),
        Direction::Rtl => Level::rtl(),
    };
    let info = unicode_bidi::ParagraphBidiInfo::new(text, Some(level));
    text.char_indices()
        .map(|(index, _)| info.levels[index].number())
        .collect()
}

/// Returns `text` reordered for display following UAX #9 rules L1/L2:
/// right-to-left runs are reversed and level runs appear in visual order.
pub fn visual_order(text: &str, explicit: Option<Direction>) -> String {
    let level = match base_direction(text, explicit) {
        Direction::Ltr => Level::ltr(),
        Direction::Rtl => Level::rtl(),
    };
    let info = unicode_bidi::ParagraphBidiInfo::new(text, Some(level));
    info.reorder_line(0..text.len()).into_owned()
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
    !(code < 0x0041 || rtl(character) || neutral(character))
}

pub fn neutral(character: char) -> bool {
    character.is_whitespace() || character.is_ascii_digit() || !character.is_alphabetic()
}

pub fn reverse_for_rtl(text: &str) -> String {
    text.chars().rev().collect()
}
