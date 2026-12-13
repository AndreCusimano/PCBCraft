//! ISO 10303-21 ("Part 21") clear-text encoding: HEADER and DATA sections,
//! instances `#12=NAME(params);`, complex instances `#12=(A(..) B(..));`, parameters.
//! Clean-room: written from the public description of the clear-text syntax (strings with `''`,
//! the `\X\`, `\X2\`, `\X4\`, `\S\`, `\P?\` control directives, `\\` for a backslash).
#![allow(unused_variables)]

use std::collections::HashMap;

/// A parameter value.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    /// `#123`
    Ref(u64),
    Int(i64),
    Real(f64),
    /// `'text'` (with `''` and `\X\`/`\X2\` escapes decoded)
    Str(String),
    /// `.ENUM.` / `.T.` / `.F.` / `.U.`
    Enum(String),
    /// `( ... )`
    List(Vec<Param>),
    /// `TYPE_NAME(value)` used as a select value, e.g. `LENGTH_MEASURE(2.)`
    Typed(String, Box<Param>),
    /// `$`
    Null,
    /// `*`
    Derived,
}

/// One instance. A simple one has one (name, params) part; a complex instance has several parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: u64,
    pub parts: Vec<(String, Vec<Param>)>,
}

impl Entity {
    /// Name of a simple instance (first part's name, upper case).
    pub fn name(&self) -> &str {
        self.parts.first().map(|p| p.0.as_str()).unwrap_or("")
    }
    pub fn params(&self) -> &[Param] {
        self.parts.first().map(|p| p.1.as_slice()).unwrap_or(&[])
    }
    /// The parameters of the part called `name` (for complex instances).
    pub fn part(&self, name: &str) -> Option<&[Param]> {
        self.parts.iter().find(|p| p.0 == name).map(|p| p.1.as_slice())
    }
}

/// A parsed file: header entities (FILE_DESCRIPTION, FILE_NAME, FILE_SCHEMA) and data instances by id.
#[derive(Clone, Debug, Default)]
pub struct P21 {
    pub header: Vec<(String, Vec<Param>)>,
    pub entities: HashMap<u64, Entity>,
    /// Schema names from FILE_SCHEMA (e.g. "AUTOMOTIVE_DESIGN", "CONFIG_CONTROL_DESIGN", "AP242...").
    pub schemas: Vec<String>,
}

impl P21 {
    pub fn get(&self, id: u64) -> Option<&Entity> {
        self.entities.get(&id)
    }
    /// Every instance whose (first part) name is `name`.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Entity> + 'a {
        self.entities.values().filter(move |e| e.parts.iter().any(|p| p.0 == name))
    }
}

/// Parses a whole file. Errors name the line.
///
/// Tolerant of CRLF, tabs, Unicode blank characters (NBSP, BOM), comments anywhere a blank may
/// stand, and a missing END-ISO-10303-21 line. Duplicate instance numbers are an error.
pub fn parse(text: &str) -> Result<P21, String> {
    Parser {
        s: text,
        b: text.as_bytes(),
        pos: 0,
    }
    .file()
}

/// The text of a file's bytes: UTF-8 when valid, else ISO 8859-1 (the Part 21 default alphabet).
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers for readers of the parsed file
// ---------------------------------------------------------------------------------------------

/// Strips typed wrappers: `LENGTH_MEASURE(2.)` gives `Real(2.)`. Other values come back as they are.
pub fn deref(p: &Param) -> &Param {
    match p {
        Param::Typed(_, v) => deref(v),
        _ => p,
    }
}

/// The instance a reference points at (`#12`, also inside a typed wrapper).
pub fn ref_of(p: &Param) -> Option<u64> {
    match deref(p) {
        Param::Ref(n) => Some(*n),
        _ => None,
    }
}

/// Every reference in a list (other items are skipped). `None` when `p` is not a list.
pub fn refs(p: &Param) -> Option<Vec<u64>> {
    list(p).map(|v| v.iter().filter_map(ref_of).collect())
}

/// A real number (an integer counts too).
pub fn real(p: &Param) -> Option<f64> {
    match deref(p) {
        Param::Real(x) => Some(*x),
        Param::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// The items of a list.
pub fn list(p: &Param) -> Option<&[Param]> {
    match deref(p) {
        Param::List(v) => Some(v),
        _ => None,
    }
}

/// The text of a string parameter.
pub fn string(p: &Param) -> Option<&str> {
    match deref(p) {
        Param::Str(s) => Some(s),
        _ => None,
    }
}

/// The name of an enumeration (`.MILLI.` gives `MILLI`).
pub fn enum_name(p: &Param) -> Option<&str> {
    match deref(p) {
        Param::Enum(s) => Some(s),
        _ => None,
    }
}

/// `.T.` / `.F.` as a boolean; `.U.` (unknown) and everything else give None.
pub fn boolean(p: &Param) -> Option<bool> {
    match enum_name(p)? {
        "T" => Some(true),
        "F" => Some(false),
        _ => None,
    }
}

/// Factor of a SI prefix, as a power of ten.
fn si_prefix_exp(name: &str) -> Option<i32> {
    Some(match name {
        "EXA" => 18,
        "PETA" => 15,
        "TERA" => 12,
        "GIGA" => 9,
        "MEGA" => 6,
        "KILO" => 3,
        "HECTO" => 2,
        "DECA" => 1,
        "DECI" => -1,
        "CENTI" => -2,
        "MILLI" => -3,
        "MICRO" => -6,
        "NANO" => -9,
        "PICO" => -12,
        "FEMTO" => -15,
        "ATTO" => -18,
        _ => return None,
    })
}

/// Millimetres per unit of the length unit entity `id` (SI metre with a prefix, or a conversion
/// based unit such as INCH whose factor is a LENGTH_MEASURE in another length unit).
fn length_unit_mm(file: &P21, id: u64, depth: u32) -> Option<f64> {
    if depth > 4 {
        return None;
    }
    let e = file.get(id)?;
    if let Some(p) = e.part("SI_UNIT") {
        if !matches!(p.get(1).map(deref), Some(Param::Enum(n)) if n.as_str() == "METRE") {
            return None;
        }
        let exp = match p.first().map(deref) {
            None | Some(Param::Null) => 0,
            Some(Param::Enum(n)) => si_prefix_exp(n)?,
            _ => return None,
        };
        // one unit = 10^exp m = 10^(exp+3) mm
        return Some(10f64.powi(exp + 3));
    }
    if let Some(p) = e.part("CONVERSION_BASED_UNIT") {
        let measure = file.get(ref_of(p.get(1)?)?)?;
        let mw = measure.part("LENGTH_MEASURE_WITH_UNIT")?;
        let value = real(mw.first()?)?;
        let unit = length_unit_mm(file, ref_of(mw.get(1)?)?, depth + 1)?;
        return Some(value * unit);
    }
    None
}

/// Millimetres per file length unit: the factor to multiply a length value of the file by to get mm.
/// Reads the first LENGTH_UNIT instance (by number) that is an SI metre with a prefix, or a
/// CONVERSION_BASED_UNIT such as INCH. Without one, 1.0 (the files this program writes use mm).
pub fn unit_scale_to_mm(file: &P21) -> f64 {
    let mut ids: Vec<u64> = file.entities.values().filter(|e| e.part("LENGTH_UNIT").is_some()).map(|e| e.id).collect();
    ids.sort_unstable();
    ids.into_iter().find_map(|id| length_unit_mm(file, id, 0)).unwrap_or(1.0)
}

/// Radians per file plane-angle unit of the unit entity `id` (SI radian, or a conversion based unit such
/// as DEGREE whose factor is a PLANE_ANGLE_MEASURE in another plane-angle unit).
fn angle_unit_rad(file: &P21, id: u64, depth: u32) -> Option<f64> {
    if depth > 4 {
        return None;
    }
    let e = file.get(id)?;
    if let Some(p) = e.part("SI_UNIT") {
        if !matches!(p.get(1).map(deref), Some(Param::Enum(n)) if n.as_str() == "RADIAN") {
            return None;
        }
        return Some(1.0);
    }
    if let Some(p) = e.part("CONVERSION_BASED_UNIT") {
        let measure = file.get(ref_of(p.get(1)?)?)?;
        let mw = measure.part("PLANE_ANGLE_MEASURE_WITH_UNIT")?;
        let value = real(mw.first()?)?;
        let unit = angle_unit_rad(file, ref_of(mw.get(1)?)?, depth + 1)?;
        return Some(value * unit);
    }
    None
}

/// Radians per plane-angle unit of the file (the first PLANE_ANGLE_UNIT by number that is a radian or a
/// conversion of one, e.g. DEGREE). None when the file declares no usable plane-angle unit.
pub fn angle_scale_to_rad(file: &P21) -> Option<f64> {
    let mut ids: Vec<u64> = file.entities.values().filter(|e| e.part("PLANE_ANGLE_UNIT").is_some()).map(|e| e.id).collect();
    ids.sort_unstable();
    ids.into_iter().find_map(|id| angle_unit_rad(file, id, 0))
}

/// Colours of styled items: representation item number → [r, g, b, a] (0..=255). The colour is the
/// first COLOUR_RGB or DRAUGHTING_PRE_DEFINED_COLOUR met in the STYLED_ITEM's presentation styles
/// (STYLED_ITEM → PRESENTATION_STYLE_ASSIGNMENT → SURFACE_STYLE_USAGE → SURFACE_SIDE_STYLE →
/// SURFACE_STYLE_FILL_AREA → FILL_AREA_STYLE → FILL_AREA_STYLE_COLOUR → colour, and the rendering
/// and curve style variants). A SURFACE_STYLE_TRANSPARENT gives the alpha as 1 - transparency.
pub fn colours(file: &P21) -> HashMap<u64, [u8; 4]> {
    let mut ids: Vec<u64> = file.all("STYLED_ITEM").map(|e| e.id).collect();
    ids.sort_unstable();
    let mut out = HashMap::new();
    for id in ids {
        let Some(params) = file.get(id).and_then(|e| e.part("STYLED_ITEM")) else {
            continue;
        };
        let Some(item) = params.get(2).and_then(ref_of) else { continue };
        if out.contains_key(&item) {
            continue;
        }
        let mut st = StyleFind::default();
        if let Some(styles) = params.get(1) {
            walk_style(file, styles, 0, &mut st);
        }
        if let Some([r, g, b]) = st.colour {
            let a = st.transparency.map_or(255.0, |t| (1.0 - t.clamp(0.0, 1.0)) * 255.0);
            out.insert(item, [r, g, b, a.round() as u8]);
        }
    }
    out
}

#[derive(Default)]
struct StyleFind {
    colour: Option<[u8; 3]>,
    transparency: Option<f64>,
}

fn unit_byte(v: f64) -> u8 {
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

fn predefined_colour(name: &str) -> Option<[u8; 3]> {
    Some(match name.to_ascii_lowercase().as_str() {
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        "red" => [255, 0, 0],
        "green" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        _ => return None,
    })
}

fn walk_style(file: &P21, p: &Param, depth: u32, st: &mut StyleFind) {
    if depth > 12 {
        return;
    }
    match p {
        Param::List(v) => v.iter().for_each(|x| walk_style(file, x, depth, st)),
        Param::Typed(_, v) => walk_style(file, v, depth, st),
        Param::Ref(id) => {
            let Some(e) = file.get(*id) else { return };
            for (name, params) in &e.parts {
                match name.as_str() {
                    "COLOUR_RGB" if st.colour.is_none() => {
                        let c: Option<Vec<f64>> = params.iter().skip(1).take(3).map(real).collect();
                        if let Some(c) = c.filter(|c| c.len() == 3) {
                            st.colour = Some([unit_byte(c[0]), unit_byte(c[1]), unit_byte(c[2])]);
                        }
                    }
                    "DRAUGHTING_PRE_DEFINED_COLOUR" if st.colour.is_none() => {
                        if let Some(c) = params.first().and_then(string).and_then(predefined_colour) {
                            st.colour = Some(c);
                        }
                    }
                    "SURFACE_STYLE_TRANSPARENT" if st.transparency.is_none() => {
                        st.transparency = params.first().and_then(real);
                    }
                    "PRESENTATION_STYLE_ASSIGNMENT"
                    | "SURFACE_STYLE_USAGE"
                    | "SURFACE_SIDE_STYLE"
                    | "SURFACE_STYLE_FILL_AREA"
                    | "FILL_AREA_STYLE"
                    | "FILL_AREA_STYLE_COLOUR"
                    | "SURFACE_STYLE_RENDERING"
                    | "SURFACE_STYLE_RENDERING_WITH_PROPERTIES"
                    | "CURVE_STYLE" => params.iter().for_each(|x| walk_style(file, x, depth + 1, st)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// The parser: a byte scanner over the text, recursive descent for the grammar.
// ---------------------------------------------------------------------------------------------

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
}

fn find(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

/// Bytes of a keyword or name (letters, digits, `_`, and `-` for `ISO-10303-21`).
fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

impl<'a> Parser<'a> {
    fn line_of(&self, pos: usize) -> usize {
        1 + self.b[..pos.min(self.b.len())].iter().filter(|&&c| c == b'\n').count()
    }

    fn fail<T>(&self, pos: usize, msg: impl std::fmt::Display) -> Result<T, String> {
        Err(format!("line {}: {msg}", self.line_of(pos)))
    }

    /// Skips blanks (ASCII, Unicode white space, BOM) and `/* */` comments.
    fn skip_ws(&mut self) -> Result<(), String> {
        while let Some(&c) = self.b.get(self.pos) {
            match c {
                b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => self.pos += 1,
                b'/' if self.b.get(self.pos + 1) == Some(&b'*') => match find(self.b, self.pos + 2, b"*/") {
                    Some(e) => self.pos = e + 2,
                    None => return self.fail(self.pos, "unterminated /* comment"),
                },
                c if c >= 0x80 => match self.s.get(self.pos..).and_then(|t| t.chars().next()) {
                    Some(ch) if ch.is_whitespace() || ch == '\u{feff}' => self.pos += ch.len_utf8(),
                    _ => break,
                },
                _ => break,
            }
        }
        Ok(())
    }

    /// The next significant byte (after blanks), without consuming it.
    fn peek(&mut self) -> Result<Option<u8>, String> {
        self.skip_ws()?;
        Ok(self.b.get(self.pos).copied())
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        match self.peek()? {
            Some(x) if x == c => {
                self.pos += 1;
                Ok(())
            }
            Some(x) => self.fail(self.pos, format!("expected '{}', found '{}'", c as char, x as char)),
            None => self.fail(self.pos, format!("expected '{}', found end of file", c as char)),
        }
    }

    /// Whether the keyword `kw` starts at the current position (case-insensitive, whole word).
    fn at_keyword(&self, kw: &str) -> bool {
        let end = self.pos + kw.len();
        self.b.get(self.pos..end).is_some_and(|w| w.eq_ignore_ascii_case(kw.as_bytes())) && !self.b.get(end).is_some_and(|&c| is_word_byte(c))
    }

    /// A word at the current position (no blanks skipped); empty when there is none.
    fn word(&mut self) -> &'a str {
        let s = self.s;
        let st = self.pos;
        while self.b.get(self.pos).is_some_and(|&c| is_word_byte(c)) {
            self.pos += 1;
        }
        &s[st..self.pos]
    }

    /// A name (keyword) after blanks, upper-cased.
    fn name(&mut self) -> Result<String, String> {
        self.skip_ws()?;
        let at = self.pos;
        let w = self.word();
        match w.bytes().next() {
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => Ok(w.to_ascii_uppercase()),
            _ => self.fail(at, "expected a name"),
        }
    }

    /// Decimal digits after `#` (or in a reference).
    fn number_u64(&mut self) -> Result<u64, String> {
        let st = self.pos;
        while self.b.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        if st == self.pos {
            return self.fail(st, "expected digits after '#'");
        }
        let s = self.s;
        s[st..self.pos].parse().or_else(|_| self.fail(st, "instance number too large"))
    }

    fn file(&mut self) -> Result<P21, String> {
        let mut out = P21::default();
        self.skip_ws()?;
        let at = self.pos;
        if !self.at_keyword("ISO-10303-21") {
            return self.fail(at, "not an ISO 10303-21 file (missing ISO-10303-21;)");
        }
        self.pos += "ISO-10303-21".len();
        self.expect(b';')?;
        loop {
            self.skip_ws()?;
            if self.pos >= self.b.len() {
                break; // tolerated: no END-ISO-10303-21 line
            }
            let at = self.pos;
            let w = self.name()?;
            match w.as_str() {
                "END-ISO-10303-21" => {
                    self.expect(b';')?;
                    break;
                }
                "HEADER" => {
                    self.expect(b';')?;
                    self.header(&mut out)?;
                }
                "DATA" => {
                    if self.peek()? == Some(b'(') {
                        self.params()?; // DATA('name') and similar: not used
                    }
                    self.expect(b';')?;
                    self.data(&mut out)?;
                }
                "ANCHOR" | "REFERENCE" | "SIGNATURE" => {
                    self.expect(b';')?;
                    self.skip_section()?;
                }
                other => return self.fail(at, format!("unknown section '{other}'")),
            }
        }
        Ok(out)
    }

    fn header(&mut self, out: &mut P21) -> Result<(), String> {
        loop {
            self.skip_ws()?;
            if self.pos >= self.b.len() {
                return self.fail(self.pos, "HEADER section not closed by ENDSEC;");
            }
            if self.at_keyword("ENDSEC") {
                self.pos += "ENDSEC".len();
                return self.expect(b';');
            }
            let name = self.name()?;
            let params = self.params()?;
            self.expect(b';')?;
            if name == "FILE_SCHEMA" {
                out.schemas = schema_names(&params);
            }
            out.header.push((name, params));
        }
    }

    /// Skips statements up to ENDSEC; (ANCHOR, REFERENCE and SIGNATURE sections are not used).
    fn skip_section(&mut self) -> Result<(), String> {
        loop {
            self.skip_ws()?;
            if self.pos >= self.b.len() {
                return self.fail(self.pos, "section not closed by ENDSEC;");
            }
            if self.at_keyword("ENDSEC") {
                self.pos += "ENDSEC".len();
                return self.expect(b';');
            }
            self.skip_statement()?;
        }
    }

    /// Skips one statement up to its `;` (strings and parentheses respected).
    fn skip_statement(&mut self) -> Result<(), String> {
        let mut depth = 0usize;
        loop {
            self.skip_ws()?;
            let Some(c) = self.b.get(self.pos).copied() else {
                return self.fail(self.pos, "unexpected end of file");
            };
            self.pos += 1;
            match c {
                b'\'' => {
                    self.string()?;
                }
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => return Ok(()),
                _ => {}
            }
        }
    }

    fn data(&mut self, out: &mut P21) -> Result<(), String> {
        loop {
            self.skip_ws()?;
            let c = self.b.get(self.pos).copied();
            match c {
                None => return Ok(()), // tolerated: no ENDSEC at the end of the file
                Some(b'#') => self.instance(out)?,
                Some(_) => {
                    if self.at_keyword("ENDSEC") {
                        self.pos += "ENDSEC".len();
                        return self.expect(b';');
                    }
                    return self.fail(self.pos, "expected an instance #n=... or ENDSEC;");
                }
            }
        }
    }

    /// `#n=NAME(params);` or `#n=(NAME(params) NAME(params) ...);`
    fn instance(&mut self, out: &mut P21) -> Result<(), String> {
        let at = self.pos;
        self.pos += 1; // '#'
        let id = self.number_u64()?;
        self.expect(b'=')?;
        let parts = if self.peek()? == Some(b'(') {
            self.pos += 1;
            let mut parts = Vec::new();
            loop {
                match self.peek()? {
                    Some(b')') => {
                        self.pos += 1;
                        break;
                    }
                    Some(_) => {
                        let n = self.name()?;
                        let p = self.params()?;
                        parts.push((n, p));
                    }
                    None => return self.fail(at, format!("complex instance #{id} not closed")),
                }
            }
            if parts.is_empty() {
                return self.fail(at, format!("empty complex instance #{id}"));
            }
            parts
        } else {
            let n = self.name()?;
            vec![(n, self.params()?)]
        };
        self.expect(b';')?;
        if out.entities.contains_key(&id) {
            return self.fail(at, format!("duplicate instance #{id}"));
        }
        out.entities.insert(id, Entity { id, parts });
        Ok(())
    }

    /// `( p, p, ... )`; empty `()` is allowed.
    fn params(&mut self) -> Result<Vec<Param>, String> {
        self.expect(b'(')?;
        let mut v = Vec::new();
        if self.peek()? == Some(b')') {
            self.pos += 1;
            return Ok(v);
        }
        loop {
            v.push(self.param()?);
            match self.peek()? {
                Some(b',') => self.pos += 1,
                Some(b')') => {
                    self.pos += 1;
                    return Ok(v);
                }
                Some(c) => return self.fail(self.pos, format!("expected ',' or ')' in a list, found '{}'", c as char)),
                None => return self.fail(self.pos, "parameter list not closed"),
            }
        }
    }

    fn param(&mut self) -> Result<Param, String> {
        let at = self.pos;
        let Some(c) = self.peek()? else {
            return self.fail(at, "expected a parameter, found end of file");
        };
        match c {
            b'$' => {
                self.pos += 1;
                Ok(Param::Null)
            }
            b'*' => {
                self.pos += 1;
                Ok(Param::Derived)
            }
            b'#' => {
                self.pos += 1;
                Ok(Param::Ref(self.number_u64()?))
            }
            b'\'' => {
                self.pos += 1;
                Ok(Param::Str(self.string()?))
            }
            b'"' => self.binary(),
            b'(' => Ok(Param::List(self.params()?)),
            b'.' if self.b.get(self.pos + 1).is_some_and(u8::is_ascii_digit) => self.number(),
            b'.' => self.enum_value(),
            b'+' | b'-' | b'0'..=b'9' => self.number(),
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let n = self.name()?;
                if self.peek()? != Some(b'(') {
                    return self.fail(at, format!("'{n}' must be followed by '('"));
                }
                let mut inner = self.params()?;
                // one value is the usual case; several items (not valid Part 21) become a list
                let val = if inner.len() == 1 { inner.swap_remove(0) } else { Param::List(inner) };
                Ok(Param::Typed(n, Box::new(val)))
            }
            _ => self.fail(at, format!("unexpected character '{}' in a parameter list", c as char)),
        }
    }

    /// String body; the opening quote is already consumed.
    fn string(&mut self) -> Result<String, String> {
        let s = self.s;
        let b = self.b;
        let open = self.pos - 1;
        let mut out = String::new();
        loop {
            let Some(c) = b.get(self.pos).copied() else {
                return self.fail(open, "unterminated string");
            };
            match c {
                b'\'' if b.get(self.pos + 1) == Some(&b'\'') => {
                    out.push('\'');
                    self.pos += 2;
                }
                b'\'' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => self.control(&mut out)?,
                _ => {
                    let end = b[self.pos..].iter().position(|&x| x == b'\'' || x == b'\\').map_or(b.len(), |i| self.pos + i);
                    out.push_str(&s[self.pos..end]);
                    self.pos = end;
                }
            }
        }
    }

    /// Hex digits at `at`, `n` of them.
    fn hex(&self, at: usize, n: usize) -> Result<u32, String> {
        let mut v = 0u32;
        for i in 0..n {
            match self.b.get(at + i).and_then(|&c| (c as char).to_digit(16)) {
                Some(d) => v = v * 16 + d,
                None => return self.fail(at, "bad hex digits in a string escape"),
            }
        }
        Ok(v)
    }

    /// A backslash inside a string at `self.pos`: `\\`, or a control directive.
    /// Pages other than the Latin-1 page (`\PB\` ... `\PI\`) are read as Latin-1: the directive is
    /// consumed but the other ISO 8859 code pages are not converted.
    fn control(&mut self, out: &mut String) -> Result<(), String> {
        let b = self.b;
        let p = self.pos;
        let at = |i: usize| b.get(i).copied();
        match (at(p + 1), at(p + 2)) {
            (Some(b'\\'), _) => {
                out.push('\\');
                self.pos += 2;
            }
            // \X\hh: one byte
            (Some(b'X'), Some(b'\\')) => {
                let v = self.hex(p + 3, 2)?;
                out.push(char::from(v as u8));
                self.pos = p + 5;
            }
            // \X2\hhhh...\X0\: UCS-2 units (surrogate pairs combined)
            (Some(b'X'), Some(b'2')) if at(p + 3) == Some(b'\\') => {
                let mut units = Vec::new();
                let mut q = p + 4;
                while !b.get(q..).is_some_and(|t| t.starts_with(b"\\X0\\")) {
                    units.push(self.hex(q, 4)? as u16);
                    q += 4;
                }
                out.extend(char::decode_utf16(units).map(|r| r.unwrap_or('\u{fffd}')));
                self.pos = q + 4;
            }
            // \X4\hhhhhhhh...\X0\: UCS-4 code points
            (Some(b'X'), Some(b'4')) if at(p + 3) == Some(b'\\') => {
                let mut q = p + 4;
                while !b.get(q..).is_some_and(|t| t.starts_with(b"\\X0\\")) {
                    let cp = self.hex(q, 8)?;
                    out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                    q += 8;
                }
                self.pos = q + 4;
            }
            // \S\c: the character c with the high bit set (Latin-1 upper half)
            (Some(b'S'), Some(b'\\')) => {
                let Some(x) = at(p + 3) else {
                    return self.fail(p, "\\S\\ at the end of the file");
                };
                out.push(char::from_u32(x as u32 + 128).unwrap_or('\u{fffd}'));
                self.pos = p + 4;
            }
            // \P?\: code page letter A..I
            (Some(b'P'), Some(c)) if (b'A'..=b'I').contains(&c) && at(p + 3) == Some(b'\\') => {
                self.pos = p + 4;
            }
            _ => {
                // not a directive: keep the backslash
                out.push('\\');
                self.pos += 1;
            }
        }
        Ok(())
    }

    /// Binary value `"0A3F"`: returned as the hex text (no binary variant in `Param`).
    fn binary(&mut self) -> Result<Param, String> {
        let s = self.s;
        let at = self.pos;
        let st = self.pos + 1;
        match self.b[st..].iter().position(|&c| c == b'"') {
            Some(e) => {
                self.pos = st + e + 1;
                Ok(Param::Str(s[st..st + e].to_string()))
            }
            None => self.fail(at, "unterminated binary value"),
        }
    }

    /// `.NAME.` (upper-cased).
    fn enum_value(&mut self) -> Result<Param, String> {
        let s = self.s;
        let at = self.pos;
        let st = self.pos + 1;
        let mut e = st;
        while self.b.get(e).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            e += 1;
        }
        if e == st || self.b.get(e) != Some(&b'.') {
            return self.fail(at, "malformed enumeration (expected .NAME.)");
        }
        self.pos = e + 1;
        Ok(Param::Enum(s[st..e].to_ascii_uppercase()))
    }

    /// Integer or real: `[+-]digits[.digits][E[+-]digits]`, `1.`, `.5`, `-0.`, `1.E-3`.
    fn number(&mut self) -> Result<Param, String> {
        let b = self.b;
        let s = self.s;
        let st = self.pos;
        let mut p = st;
        if matches!(b.get(p), Some(b'+') | Some(b'-')) {
            p += 1;
        }
        let mut digits = 0usize;
        let mut real = false;
        while b.get(p).is_some_and(u8::is_ascii_digit) {
            p += 1;
            digits += 1;
        }
        if b.get(p) == Some(&b'.') {
            real = true;
            p += 1;
            while b.get(p).is_some_and(u8::is_ascii_digit) {
                p += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            return self.fail(st, "malformed number");
        }
        if matches!(b.get(p), Some(b'E') | Some(b'e')) {
            let mut q = p + 1;
            if matches!(b.get(q), Some(b'+') | Some(b'-')) {
                q += 1;
            }
            if !b.get(q).is_some_and(u8::is_ascii_digit) {
                return self.fail(st, "malformed exponent in a number");
            }
            while b.get(q).is_some_and(u8::is_ascii_digit) {
                q += 1;
            }
            real = true;
            p = q;
        }
        self.pos = p;
        let tok = &s[st..p];
        let as_real = || tok.parse::<f64>().map(Param::Real).or_else(|_| self.fail(st, format!("bad number '{tok}'")));
        if real {
            as_real()
        } else {
            match tok.parse::<i64>() {
                Ok(i) => Ok(Param::Int(i)),
                Err(_) => as_real(),
            }
        }
    }
}

/// Schema names of FILE_SCHEMA: the first word of each string (before a blank or an object id `{`).
fn schema_names(params: &[Param]) -> Vec<String> {
    fn walk(p: &Param, out: &mut Vec<String>) {
        match p {
            Param::Str(s) => {
                if let Some(t) = s.split(|c: char| c.is_whitespace() || c == '{').find(|t| !t.is_empty()) {
                    out.push(t.to_ascii_uppercase());
                }
            }
            Param::List(v) => v.iter().for_each(|x| walk(x, out)),
            Param::Typed(_, v) => walk(v, out),
            _ => {}
        }
    }
    let mut out = Vec::new();
    params.iter().for_each(|p| walk(p, &mut out));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('test file'),'2;1');\n\
        FILE_NAME('t.step','2026-01-01T00:00:00',(''),(''),'','','');\n\
        FILE_SCHEMA(('AP214_AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n";
    const TAIL: &str = "\nENDSEC;\nEND-ISO-10303-21;\n";

    fn doc(data: &str) -> String {
        format!("{HEAD}{data}{TAIL}")
    }

    fn one(data: &str) -> Entity {
        let f = parse(&doc(data)).expect("parse");
        f.entities.values().next().expect("one entity").clone()
    }

    #[test]
    fn header_and_schema() {
        let f = parse(&doc("#1=PERSON('x');")).unwrap();
        let names: Vec<&str> = f.header.iter().map(|h| h.0.as_str()).collect();
        assert_eq!(names, ["FILE_DESCRIPTION", "FILE_NAME", "FILE_SCHEMA"]);
        assert_eq!(f.schemas, ["AP214_AUTOMOTIVE_DESIGN"]);
        assert_eq!(f.get(1).unwrap().name(), "PERSON");
    }

    #[test]
    fn all_parameter_kinds() {
        let e = one("#7=TEST('a',12,-3,1.5,1.,.5,-0.,1.E-3,+4,.T.,#2,$,*,(1,(),#3),LENGTH_MEASURE(2.),LENGTH_MEASURE( ( 1 ) ),\"0A3F\");");
        assert_eq!(e.id, 7);
        let p = e.params();
        assert_eq!(p.len(), 17);
        assert_eq!(p[0], Param::Str("a".into()));
        assert_eq!(p[1], Param::Int(12));
        assert_eq!(p[2], Param::Int(-3));
        assert_eq!(p[3], Param::Real(1.5));
        assert_eq!(p[4], Param::Real(1.0));
        assert_eq!(p[5], Param::Real(0.5));
        assert_eq!(p[6], Param::Real(0.0));
        assert!(matches!(p[6], Param::Real(x) if x.is_sign_negative()));
        assert_eq!(p[7], Param::Real(0.001));
        assert_eq!(p[8], Param::Int(4));
        assert_eq!(p[9], Param::Enum("T".into()));
        assert_eq!(p[10], Param::Ref(2));
        assert_eq!(p[11], Param::Null);
        assert_eq!(p[12], Param::Derived);
        assert_eq!(p[13], Param::List(vec![Param::Int(1), Param::List(vec![]), Param::Ref(3)]));
        assert_eq!(p[14], Param::Typed("LENGTH_MEASURE".into(), Box::new(Param::Real(2.0))));
        assert_eq!(p[15], Param::Typed("LENGTH_MEASURE".into(), Box::new(Param::List(vec![Param::Int(1)]))));
        assert_eq!(p[16], Param::Str("0A3F".into()));
    }

    #[test]
    fn empty_parameter_list_and_names_are_upper_case() {
        let e = one("#1=origin_thing();");
        assert_eq!(e.name(), "ORIGIN_THING");
        assert!(e.params().is_empty());
    }

    #[test]
    fn complex_instance_parts() {
        let f = parse(&doc(
            "#3=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4))REPRESENTATION_CONTEXT('',''));\n#4=ORIGIN();",
        ))
        .unwrap();
        let e = f.get(3).unwrap();
        let names: Vec<&str> = e.parts.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(
            names,
            [
                "GEOMETRIC_REPRESENTATION_CONTEXT",
                "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
                "REPRESENTATION_CONTEXT"
            ]
        );
        assert_eq!(e.name(), "GEOMETRIC_REPRESENTATION_CONTEXT");
        assert_eq!(e.part("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT").unwrap(), [Param::List(vec![Param::Ref(4)])]);
        assert_eq!(f.all("ORIGIN").count(), 1);
        assert_eq!(f.all("REPRESENTATION_CONTEXT").count(), 1);
    }

    #[test]
    fn blanks_comments_crlf_and_bom() {
        let text = format!(
            "\u{feff}/* lead */ ISO-10303-21 ;\r\nHEADER; /* x */\r\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\r\nENDSEC;\r\nDATA;\r\n#1 = /* in */ PERSON ( 'x' /*c*/ ,\t 2 ) ;\r\n#2=\u{a0}PERSON(#1);\r\n\u{3000}ENDSEC;\r\nEND-ISO-10303-21;\r\n"
        );
        let f = parse(&text).unwrap();
        assert_eq!(f.schemas, ["AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"]);
        assert_eq!(f.get(1).unwrap().params(), [Param::Str("x".into()), Param::Int(2)]);
        assert_eq!(f.get(2).unwrap().params(), [Param::Ref(1)]);
    }

    #[test]
    fn string_escapes() {
        let e = one(concat!(
            "#1=S('it''s','\\X\\E9','\\X2\\00E900680069\\X0\\','\\X2\\D83DDE00\\X0\\',",
            "'\\X4\\0001F600\\X0\\','\\S\\A','a\\\\b','\\PB\\\\X\\41','\\X\\0A','\\X2\\00e9\\X0\\x');",
        ));
        let s: Vec<&str> = e.params().iter().map(|p| string(p).unwrap()).collect();
        assert_eq!(s[0], "it's");
        assert_eq!(s[1], "\u{e9}");
        assert_eq!(s[2], "\u{e9}hi");
        assert_eq!(s[3], "\u{1F600}");
        assert_eq!(s[4], "\u{1F600}");
        assert_eq!(s[5], "\u{c1}");
        assert_eq!(s[6], "a\\b");
        assert_eq!(s[7], "A");
        assert_eq!(s[8], "\n");
        assert_eq!(s[9], "\u{e9}x");
    }

    #[test]
    fn errors_name_the_line() {
        let text = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A(1);\n#2=B(1 2);\nENDSEC;\nEND-ISO-10303-21;\n";
        let e = parse(text).unwrap_err();
        assert!(e.contains("line 6"), "{e}");

        let e = parse("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A('abc\n").unwrap_err();
        assert!(e.contains("unterminated") && e.contains("line 5"), "{e}");

        let e = parse(&doc("#1=A();\n#1=B();")).unwrap_err();
        assert!(e.contains("duplicate"), "{e}");

        assert!(parse("HEADER;ENDSEC;").unwrap_err().contains("line 1"));
        assert!(parse("ISO-10303-21;\nFOO;\n").unwrap_err().contains("unknown section"));
        assert!(parse(&doc("#1=A(.T;")).is_err());
        assert!(parse(&doc("#1=(A());")).is_ok());
        assert!(parse(&doc("#1=(  );")).is_err());
    }

    #[test]
    fn missing_end_marker_is_tolerated() {
        let f = parse("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=A();\nENDSEC;\n").unwrap();
        assert_eq!(f.entities.len(), 1);
    }

    #[test]
    fn anchor_section_is_skipped() {
        let f = parse("ISO-10303-21;\nHEADER;\nENDSEC;\nANCHOR;\n#1='tag';\nENDSEC;\nDATA;\n#2=A();\nENDSEC;\nEND-ISO-10303-21;\n").unwrap();
        assert!(f.get(2).is_some());
    }

    fn unit_file(data: &str) -> P21 {
        parse(&doc(data)).unwrap()
    }

    #[test]
    fn length_unit_millimetre_and_others() {
        let mm = unit_file("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));");
        assert!((unit_scale_to_mm(&mm) - 1.0).abs() < 1e-12);
        let m = unit_file("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));");
        assert!((unit_scale_to_mm(&m) - 1000.0).abs() < 1e-9);
        let um = unit_file("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MICRO.,.METRE.));");
        assert!((unit_scale_to_mm(&um) - 0.001).abs() < 1e-12);
        let cm = unit_file("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));");
        assert!((unit_scale_to_mm(&cm) - 10.0).abs() < 1e-9);
        let none = unit_file("#1=A();");
        assert_eq!(unit_scale_to_mm(&none), 1.0);
    }

    #[test]
    fn length_unit_inch() {
        let f = unit_file(
            "#10=(CONVERSION_BASED_UNIT('INCH',#11)LENGTH_UNIT()NAMED_UNIT(#12));\n\
             #11=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#13);\n\
             #12=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
             #13=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));",
        );
        assert!((unit_scale_to_mm(&f) - 25.4).abs() < 1e-9);
        let f = unit_file(
            "#10=(CONVERSION_BASED_UNIT('INCH',#11)LENGTH_UNIT()NAMED_UNIT(#12));\n\
             #11=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#13);\n\
             #13=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));",
        );
        assert!((unit_scale_to_mm(&f) - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn colours_through_the_style_chain() {
        let f = unit_file(
            "#20=COLOUR_RGB('',0.2,0.4,0.6);\n\
             #21=FILL_AREA_STYLE_COLOUR('',#20);\n\
             #22=FILL_AREA_STYLE('',(#21));\n\
             #23=SURFACE_STYLE_FILL_AREA(#22);\n\
             #25=SURFACE_STYLE_TRANSPARENT(0.25);\n\
             #24=SURFACE_SIDE_STYLE('',(#23,#25));\n\
             #26=SURFACE_STYLE_USAGE(.BOTH.,#24);\n\
             #27=PRESENTATION_STYLE_ASSIGNMENT((#26));\n\
             #28=STYLED_ITEM('',(#27),#40);\n\
             #40=MANIFOLD_SOLID_BREP('',#41);\n\
             #52=DRAUGHTING_PRE_DEFINED_COLOUR('blue');\n\
             #51=FILL_AREA_STYLE_COLOUR('',#52);\n\
             #54=FILL_AREA_STYLE('',(#51));\n\
             #53=SURFACE_STYLE_FILL_AREA(#54);\n\
             #55=SURFACE_SIDE_STYLE('',(#53));\n\
             #56=SURFACE_STYLE_USAGE(.BOTH.,#55);\n\
             #57=PRESENTATION_STYLE_ASSIGNMENT((#56));\n\
             #58=STYLED_ITEM('',(#57),#50);\n\
             #59=STYLED_ITEM('',(#60),#61);\n\
             #60=PRESENTATION_STYLE_ASSIGNMENT((#62));\n\
             #62=CURVE_STYLE('',#63,$,#64);\n\
             #64=SURFACE_STYLE_FILL_AREA(#65);",
        );
        let c = colours(&f);
        assert_eq!(c.len(), 2, "{c:?}");
        assert_eq!(c[&40], [51, 102, 153, 191]);
        assert_eq!(c[&50], [0, 0, 255, 255]);
    }

    #[test]
    fn helpers() {
        let t = Param::Typed("LENGTH_MEASURE".into(), Box::new(Param::Real(2.5)));
        assert_eq!(real(&t), Some(2.5));
        assert_eq!(real(&Param::Int(3)), Some(3.0));
        assert_eq!(real(&Param::Null), None);
        let r = Param::Typed("X".into(), Box::new(Param::Ref(5)));
        assert_eq!(ref_of(&r), Some(5));
        assert_eq!(ref_of(&Param::Ref(9)), Some(9));
        assert_eq!(ref_of(&Param::Int(9)), None);
        let l = Param::List(vec![Param::Ref(1), Param::Null, Param::Ref(2)]);
        assert_eq!(refs(&l), Some(vec![1, 2]));
        assert_eq!(list(&l).map(|v| v.len()), Some(3));
        assert_eq!(boolean(&Param::Enum("F".into())), Some(false));
        assert_eq!(enum_name(&Param::Enum("MILLI".into())), Some("MILLI"));
        assert_eq!(string(&Param::Str("a".into())), Some("a"));
    }
}
