//! Kinsoku shori (禁則処理): CJK line-breaking prohibitions.
//!
//! Two prohibition classes control where a line may break:
//!
//! * **行頭禁則** ([`line_start_prohibited`]) — characters that may not
//!   begin a line: closing brackets and quotes, commas, full stops, the
//!   other sentence marks, ellipsis-like marks, iteration marks, the
//!   prolonged sound mark and small kana (non-starters).
//! * **行末禁則** ([`line_end_prohibited`]) — characters that may not end
//!   a line: opening brackets and quotes.
//!
//! [`break_allowed`] combines both: a break between two characters is
//! removed when the following character is line-start-prohibited or the
//! preceding character is line-end-prohibited. Breaks are only ever
//! removed, never added (push-out / 追い出し behaviour: the preceding
//! character travels down with the punctuation instead).

/// Whether `character` may not start a line (行頭禁則).
///
/// Covers closing brackets and quotes, the Chinese/Japanese sentence
/// punctuation `、。，．：；？！`, closing curly quotes and ellipses,
/// iteration and prolonged-sound marks, and small kana (JIS X 4051 /
/// JLREQ treat small kana as non-starters).
pub fn line_start_prohibited(character: char) -> bool {
    matches!(
        character,
        // 、。‥… · full stops / commas / sentence marks
        '、' | '。' | '‥' | '…'
        | '，' | '．' | '：' | '；' | '？' | '！'
        // closing brackets and quotes
        | '」' | '』' | '）' | '］' | '｝'
        | '〉' | '》' | '】' | '〕' | '〗' | '〙' | '〛'
        | '﹚' | '﹜' | '﹞'
        | '”' | '’'
        // middle dots
        | '・' | '･'
        // iteration marks and the prolonged sound mark
        | '々' | '〆' | 'ー' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ'
        // small kana (non-starters)
        | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ'
        | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ'
    )
}

/// Whether `character` may not end a line (行末禁則): opening brackets
/// and quotes.
pub fn line_end_prohibited(character: char) -> bool {
    matches!(
        character,
        '「' | '『'
            | '（'
            | '［'
            | '｛'
            | '〈'
            | '《'
            | '【'
            | '〔'
            | '〖'
            | '〘'
            | '〚'
            | '﹙'
            | '﹛'
            | '﹝'
            | '“'
            | '‘'
    )
}

/// Whether a line break at character index `cut` in `chars` is allowed
/// under kinsoku. `cut` is the index of the first character after the
/// break; out-of-range positions are treated as allowed (the boundaries
/// of the text are not kinsoku-controlled).
pub fn break_allowed(chars: &[char], cut: usize) -> bool {
    if cut == 0 || cut >= chars.len() {
        return true;
    }
    let next = chars[cut..]
        .iter()
        .copied()
        .find(|character| !character.is_whitespace())
        .unwrap_or(chars[cut]);
    let previous = chars[..cut]
        .iter()
        .rev()
        .copied()
        .find(|character| !character.is_whitespace())
        .unwrap_or(chars[cut - 1]);
    !line_start_prohibited(next) && !line_end_prohibited(previous)
}

/// Filters candidate break cuts, removing those prohibited by kinsoku.
/// No cut is ever added.
pub fn filter_cuts(chars: &[char], cuts: Vec<usize>) -> Vec<usize> {
    cuts.into_iter()
        .filter(|&cut| break_allowed(chars, cut))
        .collect()
}
