use eframe::egui::{text::LayoutJob, Color32, FontId, TextFormat};

const KEYWORDS: &[&str] = &[
    "and",
    "array",
    "begin",
    "boolean",
    "case",
    "const",
    "div",
    "do",
    "downto",
    "else",
    "end",
    "false",
    "for",
    "function",
    "if",
    "implementation",
    "integer",
    "interface",
    "mod",
    "not",
    "of",
    "or",
    "procedure",
    "program",
    "real",
    "record",
    "repeat",
    "string",
    "then",
    "to",
    "true",
    "type",
    "unit",
    "until",
    "uses",
    "var",
    "while",
    "with",
];

/// Colours a Pascal-style script: keywords, comments, strings and numbers.
pub fn highlight(src: &str, dark: bool, size: f32) -> LayoutJob {
    let (normal, kw, comment, string, number) = if dark {
        (
            Color32::from_rgb(0xd8, 0xd8, 0xd8),
            Color32::from_rgb(0x6c, 0xa8, 0xf0),
            Color32::from_rgb(0x6a, 0x99, 0x55),
            Color32::from_rgb(0xe0, 0xa0, 0x70),
            Color32::from_rgb(0xb5, 0xce, 0xa8),
        )
    } else {
        (
            Color32::from_rgb(0x20, 0x20, 0x20),
            Color32::from_rgb(0x00, 0x30, 0xb0),
            Color32::from_rgb(0x2e, 0x7d, 0x32),
            Color32::from_rgb(0xa0, 0x30, 0x20),
            Color32::from_rgb(0x80, 0x40, 0x90),
        )
    };
    let font = FontId::monospace(size);
    let mut job = LayoutJob::default();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let c = rest.chars().next().unwrap();
        let (len, color) = if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), comment)
        } else if c == '{' {
            (rest.find('}').map(|p| p + 1).unwrap_or(rest.len()), comment)
        } else if c == '\'' {
            (rest[1..].find('\'').map(|p| p + 2).unwrap_or(rest.len()), string)
        } else if c.is_ascii_digit() {
            (rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.')).unwrap_or(rest.len()), number)
        } else if c.is_alphabetic() || c == '_' {
            let l = rest.find(|ch: char| !(ch.is_alphanumeric() || ch == '_')).unwrap_or(rest.len());
            let word = rest[..l].to_ascii_lowercase();
            (l, if KEYWORDS.contains(&word.as_str()) { kw } else { normal })
        } else {
            (c.len_utf8(), normal)
        };
        job.append(
            &rest[..len],
            0.0,
            TextFormat {
                font_id: font.clone(),
                color,
                ..Default::default()
            },
        );
        i += len;
    }
    job
}

/// Very small script runner: checks Begin/End balance and collects every
/// `ShowMessage('...')` call. Returns (output lines, problems).
pub fn run(src: &str) -> (Vec<String>, Vec<String>) {
    let lower = src.to_ascii_lowercase();
    let mut out = vec![];
    let mut problems = vec![];

    let mut start = 0;
    while let Some(p) = lower[start..].find("showmessage(") {
        let at = start + p + "showmessage(".len();
        let rest = src[at..].trim_start();
        if let Some(body) = rest.strip_prefix('\'') {
            match body.find('\'') {
                Some(end) => out.push(body[..end].to_string()),
                None => problems.push("Unterminated string in ShowMessage".to_string()),
            }
        }
        start = at;
    }

    let (begins, ends) = block_balance(&lower);
    if begins != ends {
        problems.push(format!("Unbalanced blocks: {begins} Begin and {ends} End"));
    }
    (out, problems)
}

pub fn block_balance(lower: &str) -> (usize, usize) {
    let mut begins = 0;
    let mut ends = 0;
    let mut in_comment = false;
    for word in lower.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '{' || c == '}')) {
        if word.starts_with('{') {
            in_comment = true;
        }
        if !in_comment {
            match word {
                "begin" | "case" | "record" => begins += 1,
                "end" => ends += 1,
                _ => {}
            }
        }
        if word.contains('}') {
            in_comment = false;
        }
    }
    (begins, ends)
}
