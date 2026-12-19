//! CJK typographic measurement rules: punctuation compression (標點擠壓)
//! and Han–Latin automatic spacing (中西文間隔).
//!
//! All rules are keyed on CJK characters, so Latin-only text is
//! completely unaffected (every predicate returns `false` and every
//! adjustment is zero).

/// Default automatic spacing between a Han ideograph and an adjacent
/// Latin letter or digit, as a fraction of the em (中西文間隔).
pub const AUTOSPACE_EM: f64 = 0.25;

/// Whether `character` is a Han ideograph (CJK Unified Ideographs and
/// extensions, compatibility ideographs).
pub fn is_han_ideograph(character: char) -> bool {
    matches!(
        character as u32,
        0x3400..=0x4DBF        // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF      // CJK Unified Ideographs
        | 0xF900..=0xFAFF      // CJK Compatibility Ideographs
        | 0x20000..=0x2EBEF    // Extensions B–F
        | 0x2EBF0..=0x2EE5F    // Extension I
        | 0x2F800..=0x2FA1F    // Compatibility Ideographs Supplement
        | 0x30000..=0x323AF    // Extensions G–H
    )
}

/// Whether `character` is a Latin letter or ASCII digit for the purpose
/// of Han–Latin automatic spacing.
pub fn is_latin_alphanumeric(character: char) -> bool {
    character.is_ascii_alphanumeric()
}

/// Whether `character` is a full-width/CJK punctuation mark.
pub fn is_fullwidth_punctuation(character: char) -> bool {
    matches!(
        character,
        '、' | '。' | '‥' | '…' | '—' | '‘' | '’' | '“' | '”'
        | '〈'..='〛'
        | '・'
        | '︐'..='︙'
        | '︰'
        | '﹁' | '﹂' | '﹏'
        | '﹙'..='﹞'
        | '！'..='／'
        | '：'..='＠'
        | '［'..='｀'
        | '｛'..='･'
    )
}

/// Whether `character` is a closing bracket/quote or full-stop-like mark
/// whose advance may compress in CJK typography.
pub fn is_closing_or_full_stop(character: char) -> bool {
    matches!(
        character,
        '、' | '。'
            | '，'
            | '．'
            | '：'
            | '；'
            | '？'
            | '！'
            | '‥'
            | '…'
            | '’'
            | '”'
            | '」'
            | '』'
            | '）'
            | '］'
            | '｝'
            | '〉'
            | '》'
            | '】'
            | '〕'
            | '〗'
            | '〙'
            | '〛'
            | '﹚'
            | '﹜'
            | '﹞'
    )
}

/// Whether `character`, as a line-ending mark, compresses to half its
/// advance (line-end punctuation compression).
pub fn is_line_end_compressible(character: char) -> bool {
    is_closing_or_full_stop(character)
}

/// Whether the advance of `character` is halved because `next` is
/// another full-width punctuation mark (adjacent-mark compression,
/// 標點擠壓).
pub fn compresses_adjacent(character: char, next: char) -> bool {
    is_closing_or_full_stop(character) && is_fullwidth_punctuation(next)
}

/// Whether automatic spacing is inserted between `prev` and `next`: a
/// Han ideograph adjacent to a Latin letter or digit, in either
/// direction.
pub fn autospace_between(prev: char, next: char) -> bool {
    (is_han_ideograph(prev) && is_latin_alphanumeric(next))
        || (is_latin_alphanumeric(prev) && is_han_ideograph(next))
}

/// Automatic spacing advance in points between `prev` and `next` when
/// `enabled` is true.
pub fn autospace_advance(prev: char, next: char, font_size: f64, enabled: bool) -> f64 {
    if enabled && autospace_between(prev, next) {
        AUTOSPACE_EM * font_size
    } else {
        0.0
    }
}
