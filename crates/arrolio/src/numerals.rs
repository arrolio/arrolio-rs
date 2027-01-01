//! Chinese numeral formatting (一、二、三 …), used for Chinese numeral
//! page numbers and counter styles.

/// Converts `value` to its Chinese numeral spelling using 零/一…九/十/百/
/// 千/萬/億 (Traditional Chinese forms for the section units).
///
/// Examples: `1` → 一, `10` → 十, `11` → 十一, `20` → 二十, `101` →
/// 一百零一, `110` → 一百一十, `1000` → 一千, `10000` → 一萬, `0` → 零.
pub fn chinese_numeral(value: u32) -> String {
    if value == 0 {
        return "零".to_string();
    }
    const SECTION_UNITS: [&str; 3] = ["", "萬", "億"];
    let mut sections = [0u32; 3];
    let mut remaining = value;
    for section in &mut sections {
        *section = remaining % 10_000;
        remaining /= 10_000;
    }
    let mut out = String::new();
    let mut started = false;
    let mut zero_pending = false;
    for index in (0..sections.len()).rev() {
        let group = sections[index];
        if group == 0 {
            if started {
                zero_pending = true;
            }
            continue;
        }
        if started && (zero_pending || group < 1000) {
            out.push('零');
        }
        out.push_str(&four_digit_group(group, !started));
        out.push_str(SECTION_UNITS[index]);
        started = true;
        zero_pending = false;
    }
    out
}

fn four_digit_group(group: u32, omit_leading_one: bool) -> String {
    const PLACES: [(u32, &str); 4] = [(1000, "千"), (100, "百"), (10, "十"), (1, "")];
    let mut out = String::new();
    let mut zero_pending = false;
    for (place, unit) in PLACES {
        let digit = (group / place) % 10;
        if digit == 0 {
            if !out.is_empty() {
                zero_pending = true;
            }
            continue;
        }
        if zero_pending {
            out.push('零');
            zero_pending = false;
        }
        if place == 10 && digit == 1 && omit_leading_one && out.is_empty() {
            out.push('十');
        } else {
            out.push(digit_character(digit));
            out.push_str(unit);
        }
    }
    out
}

fn digit_character(digit: u32) -> char {
    match digit {
        1 => '一',
        2 => '二',
        3 => '三',
        4 => '四',
        5 => '五',
        6 => '六',
        7 => '七',
        8 => '八',
        _ => '九',
    }
}

// ---------------------------------------------------------------------------
// Japanese numerals and XSL-FO / XSLT page-number formats
// ---------------------------------------------------------------------------

const JAPANESE_NUMERALS: [&str; 10] = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"];

const JAPANESE_PLACES: [(u64, &str); 6] = [
    (1_000_000_000_000, "兆"),
    (100_000_000, "億"),
    (10_000, "万"),
    (1_000, "千"),
    (100, "百"),
    (10, "十"),
];

/// Converts `value` to Japanese kanji numerals, mirroring the Metanorma FOP
/// fork's `JapaneseToNumbers.numToWord` (the XSL-FO `format="一"` page-number
/// formatter).
///
/// Irregularities are the FOP reference behavior: `十`/`百` drop a leading
/// `一` (`10` → `十`, `100` → `百`), and a standalone `千` drops its leading
/// `一` (`1000` → `千`) while higher units keep it (`10_000_000` →
/// `一千万`). `0` formats as the empty string, matching the reference.
pub fn japanese_numeral(value: u64) -> String {
    japanese_numeral_recursive(value, false)
}

fn japanese_numeral_recursive(number: u64, recursive: bool) -> String {
    let mut out = String::new();
    let mut counter = number;
    for (place, kanji) in JAPANESE_PLACES {
        let unit = counter / place;
        counter -= unit * place;
        if unit == 0 {
            continue;
        }
        let mut unit_str = if unit > 9 {
            format!("{}{kanji}", japanese_numeral_recursive(unit, true))
        } else {
            format!("{}{kanji}", JAPANESE_NUMERALS[unit as usize])
        };
        if (kanji == "十" || kanji == "百") && unit_str.starts_with('一') {
            unit_str = kanji.to_string();
        }
        if kanji == "千" && !recursive && out.is_empty() && unit_str.starts_with("一千") {
            unit_str = unit_str.strip_prefix('一').unwrap_or(&unit_str).to_string();
        }
        out.push_str(&unit_str);
    }
    if let Some(digit) = JAPANESE_NUMERALS.get(counter as usize) {
        out.push_str(digit);
    }
    out
}

/// XSL-FO / XSLT page-number format tokens recognized by Arrolio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageNumberFormat {
    /// `1`: decimal digits.
    Decimal,
    /// `01`, `001`, …: zero-padded decimal digits of the token width.
    DecimalPadded(usize),
    /// `一` (U+4E00): Japanese kanji numerals (FOP fork formatter).
    Japanese,
    /// `i`: lowercase roman numerals.
    LowerRoman,
    /// `I`: uppercase roman numerals.
    UpperRoman,
    /// `a`: lowercase alphabetic sequence.
    LowerAlpha,
    /// `A`: uppercase alphabetic sequence.
    UpperAlpha,
}

impl PageNumberFormat {
    /// Parses an XSL-FO `format` attribute value; `None` means decimal.
    /// Returns `None` for unsupported format tokens.
    pub fn parse(format: Option<&str>) -> Option<Self> {
        let Some(raw) = format else {
            return Some(Self::Decimal);
        };
        let token = raw.trim();
        if token.is_empty() || token == "1" {
            return Some(Self::Decimal);
        }
        match token {
            "一" => return Some(Self::Japanese),
            "i" => return Some(Self::LowerRoman),
            "I" => return Some(Self::UpperRoman),
            "a" => return Some(Self::LowerAlpha),
            "A" => return Some(Self::UpperAlpha),
            _ => {}
        }
        let chars: Vec<char> = token.chars().collect();
        if chars.len() > 1
            && chars.last() == Some(&'1')
            && chars[..chars.len() - 1]
                .iter()
                .all(|character| *character == '0')
        {
            return Some(Self::DecimalPadded(chars.len()));
        }
        None
    }

    /// Formats `value` with this format.
    pub fn format(self, value: u32) -> String {
        match self {
            Self::Decimal => value.to_string(),
            Self::DecimalPadded(width) => {
                let digits = value.to_string();
                if digits.len() >= width {
                    digits
                } else {
                    let mut out = String::with_capacity(width);
                    for _ in 0..(width - digits.len()) {
                        out.push('0');
                    }
                    out.push_str(&digits);
                    out
                }
            }
            Self::Japanese => japanese_numeral(u64::from(value)),
            Self::LowerRoman => roman_numeral(i64::from(value))
                .map(|text| text.to_ascii_lowercase())
                .unwrap_or_else(|| value.to_string()),
            Self::UpperRoman => {
                roman_numeral(i64::from(value)).unwrap_or_else(|| value.to_string())
            }
            Self::LowerAlpha => alphabetic_numeral(i64::from(value))
                .map(|text| text.to_ascii_lowercase())
                .unwrap_or_else(|| value.to_string()),
            Self::UpperAlpha => alphabetic_numeral(i64::from(value))
                .map(|text| text.to_ascii_uppercase())
                .unwrap_or_else(|| value.to_string()),
        }
    }
}

/// Whether `format` is a supported XSL-FO page-number `format` attribute.
pub fn is_supported_page_number_format(format: &str) -> bool {
    PageNumberFormat::parse(Some(format)).is_some()
}

/// Formats `page_number` using the XSL-FO `format` token; unsupported or
/// absent tokens fall back to decimal digits.
pub fn format_page_number(page_number: u32, format: Option<&str>) -> String {
    PageNumberFormat::parse(format)
        .unwrap_or(PageNumberFormat::Decimal)
        .format(page_number)
}

/// Roman numeral for `1..=3999`.
pub fn roman_numeral(mut value: i64) -> Option<String> {
    if !(1..=3999).contains(&value) {
        return None;
    }
    const TABLE: &[(i64, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(amount, symbol) in TABLE {
        while value >= amount {
            out.push_str(symbol);
            value -= amount;
        }
    }
    Some(out)
}

/// Lowercase alphabetic sequence (`1` → `"a"`, `26` → `"z"`, `27` → `"aa"`).
pub fn alphabetic_numeral(mut value: i64) -> Option<String> {
    if value <= 0 {
        return None;
    }
    let mut bytes = Vec::new();
    while value > 0 {
        value -= 1;
        bytes.push(b'a' + u8::try_from(value % 26).ok()?);
        value /= 26;
    }
    bytes.reverse();
    String::from_utf8(bytes).ok()
}
