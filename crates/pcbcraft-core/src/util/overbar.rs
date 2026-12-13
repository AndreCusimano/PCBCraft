//! Overbar notation for names and texts (negated signals such as `~{RESET}` in KiCad, `R\E\S\E\T\`).
//!
//! A backslash after a character marks that character as overbarred: `D\T\R\` shows DTR with a bar
//! over every letter, `EN\` shows EN with a bar over the N only. A doubled backslash `\\` is a literal
//! backslash. A lone backslash with no character before it is also a literal.
//!
//! The text stored in the data keeps the notation; drawing shows the plain text with the bars
//! (`lod`), and KiCad files use `~{...}` (`kicad_to_overbar` / `overbar_to_kicad`).

/// The characters of `s` with their overbar flag: `(character, overbarred)`. A literal backslash is
/// `('\\', false)` or overbarred like any other character.
pub fn parse_overbar(s: &str) -> Vec<(char, bool)> {
    let mut out: Vec<(char, bool)> = Vec::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push((c, false));
            continue;
        }
        match it.peek() {
            // `\\`: a literal backslash, not a marker.
            Some('\\') => {
                it.next();
                out.push(('\\', false));
            }
            // A marker after a character: that character gets the bar. Nothing before it: literal.
            _ => match out.last_mut() {
                Some(last) => last.1 = true,
                _ => out.push(('\\', false)),
            },
        }
    }
    out
}

/// The text to show: `s` without the markers (`\\` becomes `\`). For plain-text lists, where no bar is drawn.
pub fn display_text(s: &str) -> String {
    parse_overbar(s).into_iter().map(|(c, _)| c).collect()
}

/// The display text and, for each of its characters, whether it is overbarred.
pub fn split(s: &str) -> (String, Vec<bool>) {
    let parsed = parse_overbar(s);
    let text = parsed.iter().map(|(c, _)| *c).collect();
    let marks = parsed.iter().map(|(_, m)| *m).collect();
    (text, marks)
}

/// True when `s` uses the notation at all (a backslash somewhere): a fast check before drawing.
pub fn has_marks(s: &str) -> bool {
    s.contains('\\')
}

/// The ranges `[start, end)` of consecutive `true` values in `marks`: where the bars are drawn.
pub fn runs(marks: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &m) in marks.iter().enumerate() {
        match (m, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, marks.len()));
    }
    out
}

/// Vertical placement of an overbar for a character whose baseline is at `baseline` (y grows down) in
/// a font of `font_px` pixels: returns `(top, bottom)` of the bar. The bar sits just above the capital
/// letters (about 0.7 em high) and is 0.07 em thick.
pub fn bar_band(baseline: f32, font_px: f32) -> (f32, f32) {
    let bottom = baseline - 0.78 * font_px;
    let top = bottom - BAR_THICKNESS * font_px;
    (top, bottom)
}

/// Thickness of an overbar, as a fraction of the font size.
pub const BAR_THICKNESS: f32 = 0.07;

/// Replaces KiCad notation with ours: `~{ABC}` becomes `A\B\C\`, `~ABC~` (the old KiCad form) the
/// same. A tilde without its closing partner stays as it is. A backslash in the input becomes `\\`.
pub fn kicad_to_overbar(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            out.push_str("\\\\");
            i += 1;
            continue;
        }
        if c == '~' {
            // `~{...}`: the braces hold the barred text. The old form `~...~` ends at the next tilde.
            let (open, close) = if chars.get(i + 1) == Some(&'{') { (i + 2, '}') } else { (i + 1, '~') };
            if let Some(rel) = chars[open..].iter().position(|&x| x == close) {
                let end = open + rel;
                if end == open {
                    // `~{}` has no text to bar: kept as it is.
                    out.push_str("~{}");
                    i = end + 1;
                    continue;
                }
                for &b in &chars[open..end] {
                    if b == '\\' {
                        out.push_str("\\\\");
                    } else {
                        out.push(b);
                    }
                    out.push('\\');
                }
                i = end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// The inverse of `kicad_to_overbar`: runs of overbarred characters become `~{...}`, a literal
/// backslash is written as a plain `\` (KiCad has no escape).
pub fn overbar_to_kicad(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut open = false;
    for (c, bar) in parse_overbar(s) {
        if bar && !open {
            out.push_str("~{");
            open = true;
        } else if !bar && open {
            out.push('}');
            open = false;
        }
        out.push(c);
    }
    if open {
        out.push('}');
    }
    out
}

/// The library files that hold symbol names, texts and component parameters.
const CONVERT_FILES: [&str; 2] = ["Symbols.json", "Components.json"];

/// Converts the KiCad `~{…}` notation in the symbol and component files of a library folder to the
/// overbar notation. Returns the number of strings changed per file. Nothing is written when `dry_run`;
/// otherwise each changed file is first saved as `<name>.bak-overbar` (an existing backup is kept).
pub fn convert_library(dir: &std::path::Path, dry_run: bool) -> Result<Vec<(&'static str, usize)>, String> {
    let mut out = Vec::new();
    for name in CONVERT_FILES {
        let path = dir.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                out.push((name, 0));
                continue;
            }
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let mut v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
        let n = convert_strings(&mut v);
        if n > 0 && !dry_run {
            let bak = dir.join(format!("{name}.bak-overbar"));
            if !bak.exists() {
                std::fs::write(&bak, &text).map_err(|e| format!("{}: {e}", bak.display()))?;
            }
            let pretty = serde_json::to_string_pretty(&v).map_err(|e| format!("{name}: {e}"))?;
            std::fs::write(&path, pretty + "\n").map_err(|e| format!("{name}: {e}"))?;
        }
        out.push((name, n));
    }
    Ok(out)
}

/// Converts every string value holding `~{` (the strings that have KiCad notation); returns how many changed.
fn convert_strings(v: &mut serde_json::Value) -> usize {
    use serde_json::Value;
    match v {
        Value::String(s) if s.contains("~{") => {
            let t = kicad_to_overbar(s);
            if t == *s {
                0
            } else {
                *s = t;
                1
            }
        }
        Value::Array(a) => a.iter_mut().map(convert_strings).sum(),
        Value::Object(o) => o.values_mut().map(convert_strings).sum(),
        _ => 0,
    }
}

/// `pcbcraft --convert-overbars <library folder> [--dry-run]`: prints the texts changed per file.
pub fn cli(args: &[String], i: usize) -> i32 {
    let Some(dir) = args.get(i + 1).filter(|a| !a.starts_with("--")).cloned() else {
        eprintln!("usage: pcbcraft --convert-overbars <library folder> [--dry-run]");
        return 2;
    };
    let dry = args.iter().any(|a| a == "--dry-run");
    match convert_library(std::path::Path::new(&dir), dry) {
        Ok(counts) => {
            for (name, n) in &counts {
                println!("{name}: {n} texts changed");
            }
            let total: usize = counts.iter().map(|c| c.1).sum();
            println!("total {total}{}", if dry { " (dry run, nothing written)" } else { "" });
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_folder_is_converted_with_backups() {
        let dir = std::env::temp_dir().join(format!("overbar-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sym = r#"{"format":4,"symbols":[{"name":"FTDI","pins":[{"name":"~{DTR}","number":"1"},{"name":"GND","number":"2"}],"graphics":[{"text":"~{RESET} ~{CS}_A"}]}]}"#;
        let comp = r#"{"format":4,"components":[{"name":"X","params":[["Note","~{EN}"],["Plain","VCC"]]}]}"#;
        std::fs::write(dir.join("Symbols.json"), sym).unwrap();
        std::fs::write(dir.join("Components.json"), comp).unwrap();
        // Dry run: counts, nothing written.
        let counts = convert_library(&dir, true).unwrap();
        assert_eq!(counts, vec![("Symbols.json", 2), ("Components.json", 1)]);
        assert_eq!(std::fs::read_to_string(dir.join("Symbols.json")).unwrap(), sym);
        assert!(!dir.join("Symbols.json.bak-overbar").exists());
        // Real run: backups, then the new notation.
        convert_library(&dir, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("Symbols.json.bak-overbar")).unwrap(), sym);
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("Symbols.json")).unwrap()).unwrap();
        assert_eq!(v["symbols"][0]["pins"][0]["name"], "D\\T\\R\\");
        assert_eq!(v["symbols"][0]["pins"][1]["name"], "GND");
        assert_eq!(v["symbols"][0]["graphics"][0]["text"], "R\\E\\S\\E\\T\\ C\\S\\_A");
        let c: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("Components.json")).unwrap()).unwrap();
        assert_eq!(c["components"][0]["params"][0][1], "E\\N\\");
        assert_eq!(c["components"][0]["params"][1][1], "VCC");
        // A second run changes nothing and keeps the first backup.
        assert_eq!(convert_library(&dir, false).unwrap(), vec![("Symbols.json", 0), ("Components.json", 0)]);
        assert_eq!(std::fs::read_to_string(dir.join("Symbols.json.bak-overbar")).unwrap(), sym);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn bars(s: &str) -> String {
        parse_overbar(s).iter().map(|(c, m)| if *m { format!("{c}^") } else { c.to_string() }).collect()
    }

    #[test]
    fn parse_marks_each_character_before_a_backslash() {
        assert_eq!(bars("D\\T\\R\\"), "D^T^R^");
        assert_eq!(bars("EN\\"), "EN^");
        assert_eq!(bars("R\\E\\S\\E\\T\\"), "R^E^S^E^T^");
        assert_eq!(bars("PLAIN"), "PLAIN");
    }

    #[test]
    fn double_backslash_is_literal() {
        assert_eq!(parse_overbar("A\\\\B"), vec![('A', false), ('\\', false), ('B', false)]);
        assert_eq!(parse_overbar("\\\\"), vec![('\\', false)]);
        // Escape then marker: the literal backslash itself is barred.
        assert_eq!(parse_overbar("\\\\\\"), vec![('\\', true)]);
        // A lone backslash at the start has nothing to mark.
        assert_eq!(parse_overbar("\\A"), vec![('\\', false), ('A', false)]);
    }

    #[test]
    fn display_drops_markers() {
        assert_eq!(display_text("D\\T\\R\\"), "DTR");
        assert_eq!(display_text("EN\\"), "EN");
        assert_eq!(display_text("A\\\\B"), "A\\B");
        assert_eq!(display_text("~{DTR}"), "~{DTR}");
        let (t, m) = split("C\\S\\_A");
        assert_eq!(t, "CS_A");
        assert_eq!(m, vec![true, true, false, false]);
    }

    #[test]
    fn kicad_groups_become_marks() {
        assert_eq!(kicad_to_overbar("~{DTR}"), "D\\T\\R\\");
        assert_eq!(kicad_to_overbar("~{CS}_A"), "C\\S\\_A");
        assert_eq!(kicad_to_overbar("~{RI}~{DCD}"), "R\\I\\D\\C\\D\\");
        assert_eq!(overbar_to_kicad("R\\I\\D\\C\\D\\"), "~{RIDCD}");
        assert_eq!(kicad_to_overbar("x ~{A B}"), "x A\\ \\B\\");
        // The old KiCad form.
        assert_eq!(kicad_to_overbar("~ABC~"), "A\\B\\C\\");
    }

    #[test]
    fn kicad_plain_text_is_unchanged() {
        for s in ["VCC", "GND_1", "R~1", "~", "~{open", "a ~ b", "3V3"] {
            assert_eq!(kicad_to_overbar(s), s, "{s}");
        }
        // A literal backslash in KiCad text is escaped for ours.
        assert_eq!(kicad_to_overbar("a\\b"), "a\\\\b");
    }

    #[test]
    fn kicad_round_trip() {
        for s in ["~{DTR}", "~{CS}_A", "~{RIDCD}", "plain", "x ~{A B} y", "a\\b", "~{}"] {
            assert_eq!(overbar_to_kicad(&kicad_to_overbar(s)), s, "{s}");
        }
        assert_eq!(overbar_to_kicad("C\\S\\_A"), "~{CS}_A");
        assert_eq!(overbar_to_kicad("D\\T\\R\\"), "~{DTR}");
    }

    #[test]
    fn runs_are_consecutive_marks() {
        assert_eq!(runs(&[true, true, false, true]), vec![(0, 2), (3, 4)]);
        assert_eq!(runs(&[false, false]), Vec::<(usize, usize)>::new());
        assert_eq!(runs(&[true, true, true]), vec![(0, 3)]);
    }

    #[test]
    fn bar_sits_above_capitals() {
        let (top, bottom) = bar_band(10.0, 10.0);
        assert!(bottom < 10.0 - 0.7 * 10.0, "bar must clear the capitals");
        assert!((bottom - top - BAR_THICKNESS * 10.0).abs() < 1e-4);
        // Bar thickness scales with the size.
        let (t2, b2) = bar_band(20.0, 20.0);
        assert!(((b2 - t2) / (bottom - top) - 2.0).abs() < 1e-4);
    }
}
