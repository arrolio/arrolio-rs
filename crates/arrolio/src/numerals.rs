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
