//! Helvetica metrics for the plot writers: advance widths of the standard PDF font, the
//! WinAnsi byte of a character, and word wrapping for notes. The widths are the standard AFM
//! values of ASCII 32..126; other characters use a typical width.

/// Advance widths (1/1000 em) of ASCII 32..=126 in Helvetica.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // space .. /
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0..9
    278, 278, 584, 584, 584, 556, 1015, // : .. @
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // A..Z
    278, 278, 278, 469, 556, 333, // [ .. `
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // a..z
    334, 260, 334, 584, // { | } ~
];

/// Width of a character in em (1/1000 of the font size, as a fraction of 1).
pub fn char_width_em(c: char) -> f64 {
    match c {
        ' '..='~' => WIDTHS[c as usize - 0x20] as f64 / 1000.0,
        '\u{2014}' => 1.0,
        _ => 0.556,
    }
}

/// Width of a string in em.
pub fn width_em(s: &str) -> f64 {
    s.chars().map(char_width_em).sum()
}

/// The WinAnsi (PDF standard Windows) byte that shows `c`; characters the font cannot show become `?`.
pub fn winansi_byte(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2022}' => 0x95,
        '\t' => b' ',
        _ => b'?',
    }
}

/// Splits `text` into lines no wider than `max_mm` when set in `size_mm` (em). Existing line
/// breaks are kept; a word wider than the line gets a line of its own.
pub fn wrap(text: &str, size_mm: f64, max_mm: f64) -> Vec<String> {
    let mut out = vec![];
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && width_em(&candidate) * size_mm > max_mm {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_covers_printable_ascii() {
        assert_eq!(WIDTHS.len(), 95);
        assert_eq!(char_width_em('A'), 0.667);
        assert_eq!(char_width_em('0'), 0.556);
        assert_eq!(char_width_em(' '), 0.278);
        assert_eq!(char_width_em('i'), 0.222);
    }

    #[test]
    fn width_of_a_string_adds_its_characters() {
        assert!((width_em("Hi") - (0.722 + 0.222)).abs() < 1e-9);
        assert_eq!(width_em(""), 0.0);
    }

    #[test]
    fn winansi_maps_latin1_and_replaces_the_rest() {
        assert_eq!(winansi_byte('a'), b'a');
        assert_eq!(winansi_byte('\u{e0}'), 0xe0); // a with grave
        assert_eq!(winansi_byte('\u{2013}'), 0x96);
        assert_eq!(winansi_byte('\u{4e2d}'), b'?');
    }

    #[test]
    fn wrap_breaks_on_width_and_keeps_line_breaks() {
        let lines = wrap("aaa bbb ccc\nddd", 1.0, 1.5);
        assert_eq!(lines, vec!["aaa", "bbb", "ccc", "ddd"].into_iter().map(String::from).collect::<Vec<_>>());
        assert_eq!(wrap("short text", 1.0, 100.0), vec!["short text".to_string()]);
    }
}
