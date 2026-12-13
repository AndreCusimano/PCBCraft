//! S-expression reader and writer for the KiCad text formats. Written from the public
//! description of the format: lists in parentheses, bare atoms, double-quoted strings with
//! backslash escapes. No code from KiCad.

use std::fmt::Write as _;

/// One node: an atom (bare word or number), a quoted string, or a list.
#[derive(Clone, Debug, PartialEq)]
pub enum Sx {
    Atom(String),
    Str(String),
    List(Vec<Sx>),
}

impl Sx {
    /// The head word of a list (`(pad ...)` → "pad").
    pub fn head(&self) -> Option<&str> {
        match self {
            Sx::List(v) => v.first().and_then(|h| h.text()),
            _ => None,
        }
    }

    /// The items of a list (empty for atoms).
    pub fn items(&self) -> &[Sx] {
        match self {
            Sx::List(v) => v,
            _ => &[],
        }
    }

    /// Items after the head word.
    pub fn args(&self) -> &[Sx] {
        self.items().get(1..).unwrap_or(&[])
    }

    /// Text of an atom or string.
    pub fn text(&self) -> Option<&str> {
        match self {
            Sx::Atom(s) | Sx::Str(s) => Some(s),
            Sx::List(_) => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        self.text().and_then(|t| t.parse().ok())
    }

    /// The i-th argument (after the head) as text / number.
    pub fn arg(&self, i: usize) -> Option<&str> {
        self.args().get(i).and_then(|s| s.text())
    }
    pub fn arg_num(&self, i: usize) -> Option<f64> {
        self.args().get(i).and_then(|s| s.num())
    }

    /// First child list whose head is `name`.
    pub fn child(&self, name: &str) -> Option<&Sx> {
        self.args().iter().find(|c| c.head() == Some(name))
    }

    /// Every child list whose head is `name`.
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sx> + 'a {
        self.args().iter().filter(move |c| c.head() == Some(name))
    }

    /// `(name value)` child's first argument as text / number.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.child(name).and_then(|c| c.arg(0))
    }
    pub fn value_num(&self, name: &str) -> Option<f64> {
        self.child(name).and_then(|c| c.arg_num(0))
    }

    /// True when a bare atom `word` is among the arguments (flags like `hide`, `locked`).
    pub fn has_flag(&self, word: &str) -> bool {
        self.args().iter().any(|a| matches!(a, Sx::Atom(s) if s == word))
    }

    /// `(name x y)` child as a pair of numbers.
    pub fn xy(&self, name: &str) -> Option<(f64, f64)> {
        let c = self.child(name)?;
        Some((c.arg_num(0)?, c.arg_num(1)?))
    }

    // ---- building, for the writers
    pub fn list(head: &str, args: Vec<Sx>) -> Sx {
        let mut v = vec![Sx::Atom(head.into())];
        v.extend(args);
        Sx::List(v)
    }
    pub fn atom(s: impl Into<String>) -> Sx {
        Sx::Atom(s.into())
    }
    pub fn str(s: impl Into<String>) -> Sx {
        Sx::Str(s.into())
    }
    /// A number written without trailing zeros (KiCad style: `1.27`, `0`, `-0.5`).
    pub fn num_atom(v: f64) -> Sx {
        Sx::Atom(fmt_num(v))
    }
}

/// Formats a number with at most 6 decimals and no trailing zeros.
pub fn fmt_num(v: f64) -> String {
    let v = if v.abs() < 5e-7 { 0.0 } else { v };
    let mut s = format!("{v:.6}");
    while s.contains('.') && (s.ends_with('0') || s.ends_with('.')) {
        s.pop();
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// Parses one or more top-level expressions. Errors carry the byte offset.
pub fn parse_all(text: &str) -> Result<Vec<Sx>, String> {
    let b = text.as_bytes();
    let mut i = 0;
    let mut out = vec![];
    loop {
        skip_ws(b, &mut i);
        if i >= b.len() {
            return Ok(out);
        }
        out.push(parse_at(b, &mut i)?);
    }
}

/// Parses exactly one top-level expression (the usual KiCad file).
pub fn parse(text: &str) -> Result<Sx, String> {
    let mut all = parse_all(text)?;
    match all.len() {
        1 => Ok(all.remove(0)),
        0 => Err("empty file".into()),
        n => Err(format!("expected one expression, found {n}")),
    }
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() {
        match b[*i] {
            b' ' | b'\t' | b'\r' | b'\n' => *i += 1,
            // `#` line comments appear in some hand-written files; KiCad itself doesn't write them.
            b'#' if *i == 0 || b[*i - 1] == b'\n' => {
                while *i < b.len() && b[*i] != b'\n' {
                    *i += 1;
                }
            }
            _ => break,
        }
    }
}

fn parse_at(b: &[u8], i: &mut usize) -> Result<Sx, String> {
    skip_ws(b, i);
    match b.get(*i) {
        None => Err("unexpected end of file".into()),
        Some(b'(') => {
            *i += 1;
            let mut v = vec![];
            loop {
                skip_ws(b, i);
                match b.get(*i) {
                    None => return Err(format!("unclosed list starting before byte {}", *i)),
                    Some(b')') => {
                        *i += 1;
                        return Ok(Sx::List(v));
                    }
                    _ => v.push(parse_at(b, i)?),
                }
            }
        }
        Some(b')') => Err(format!("unexpected ')' at byte {}", *i)),
        Some(b'"') => {
            *i += 1;
            let mut s: Vec<u8> = vec![];
            loop {
                match b.get(*i) {
                    None => return Err("unclosed string".into()),
                    Some(b'"') => {
                        *i += 1;
                        break;
                    }
                    Some(b'\\') => {
                        let c = b.get(*i + 1).copied().ok_or("unclosed string")?;
                        s.push(match c {
                            b'n' => b'\n',
                            b't' => b'\t',
                            b'r' => b'\r',
                            other => other,
                        });
                        *i += 2;
                    }
                    Some(&c) => {
                        s.push(c);
                        *i += 1;
                    }
                }
            }
            Ok(Sx::Str(String::from_utf8_lossy(&s).into_owned()))
        }
        Some(_) => {
            let start = *i;
            while *i < b.len() && !matches!(b[*i], b' ' | b'\t' | b'\r' | b'\n' | b'(' | b')' | b'"') {
                *i += 1;
            }
            Ok(Sx::Atom(String::from_utf8_lossy(&b[start..*i]).into_owned()))
        }
    }
}

/// Writes an expression in the KiCad layout: a list whose items are all atoms/strings stays on one
/// line; otherwise each child list goes on its own line, indented by two spaces per level.
pub fn write(x: &Sx) -> String {
    let mut out = String::new();
    write_at(x, 0, &mut out);
    out.push('\n');
    out
}

fn quote(s: &str) -> String {
    let mut q = String::with_capacity(s.len() + 2);
    q.push('"');
    for c in s.chars() {
        match c {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            '\n' => q.push_str("\\n"),
            _ => q.push(c),
        }
    }
    q.push('"');
    q
}

fn write_at(x: &Sx, depth: usize, out: &mut String) {
    match x {
        Sx::Atom(s) => out.push_str(s),
        Sx::Str(s) => out.push_str(&quote(s)),
        Sx::List(v) => {
            let flat = v.iter().all(|c| !matches!(c, Sx::List(_)))
                || (v.len() <= 4 && v.iter().all(|c| c.items().iter().all(|g| !matches!(g, Sx::List(_)))) && line_len(x) < 100);
            out.push('(');
            for (k, c) in v.iter().enumerate() {
                if flat || !matches!(c, Sx::List(_)) {
                    if k > 0 {
                        out.push(' ');
                    }
                    write_at(c, depth + 1, out);
                } else {
                    out.push('\n');
                    for _ in 0..depth + 1 {
                        out.push_str("  ");
                    }
                    write_at(c, depth + 1, out);
                }
            }
            if !flat && v.iter().any(|c| matches!(c, Sx::List(_))) {
                out.push('\n');
                for _ in 0..depth {
                    out.push_str("  ");
                }
            }
            out.push(')');
        }
    }
}

fn line_len(x: &Sx) -> usize {
    let mut s = String::new();
    let _ = write!(s, "{x:?}");
    s.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lists_atoms_and_strings() {
        let x = parse(r#"(kicad_symbol_lib (version 20231120) (symbol "R" (pin passive line (at 0 3.81 270) (name "~" (effects (font (size 1.27 1.27))))) (property "Value" "R\"x\"")))"#).unwrap();
        assert_eq!(x.head(), Some("kicad_symbol_lib"));
        assert_eq!(x.value_num("version"), Some(20231120.0));
        let sym = x.child("symbol").unwrap();
        assert_eq!(sym.arg(0), Some("R"));
        let pin = sym.child("pin").unwrap();
        assert_eq!(pin.arg(0), Some("passive"));
        let at = pin.child("at").unwrap();
        assert_eq!((at.arg_num(0), at.arg_num(1), at.arg_num(2)), (Some(0.0), Some(3.81), Some(270.0)));
        assert_eq!(sym.child("property").unwrap().arg(1), Some("R\"x\""));
    }

    #[test]
    fn round_trip_keeps_the_tree() {
        let src = r#"(footprint "R_0603" (layer "F.Cu") (pad "1" smd roundrect (at -0.825 0) (size 0.8 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.25)) (fp_text reference "REF**" (at 0 -1.43) (layer "F.SilkS") hide))"#;
        let x = parse(src).unwrap();
        let again = parse(&write(&x)).unwrap();
        assert_eq!(x, again);
        assert!(x.child("fp_text").unwrap().has_flag("hide"));
    }

    #[test]
    fn errors_are_reported() {
        assert!(parse("(a (b)").is_err());
        assert!(parse("(a))").is_err());
        assert!(parse("\"open").is_err());
    }

    #[test]
    fn numbers_are_written_short() {
        assert_eq!(fmt_num(1.270000), "1.27");
        assert_eq!(fmt_num(-0.0000001), "0");
        assert_eq!(fmt_num(3.0), "3");
    }
}
