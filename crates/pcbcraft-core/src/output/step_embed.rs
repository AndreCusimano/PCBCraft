//! Source STEP models for the assembly writer: a footprint's model file that is a STEP file in
//! millimetres is copied into the assembly as its own B-rep, instead of its faceted mesh.
//!
//! Method: the DATA entities that the solids reach (through references) are re-emitted with new ids.
//! The board's 3D frame is right-handed with y = -(board y) (see `mesh3d::build`), while a library
//! model is placed through `mesh3d::build::model_body`, which mirrors y. A mirror is not a rigid
//! placement, so the B-rep itself is reflected (y negated in every 3D point and direction) and the
//! rest of the placement is a proper rotation. The rules, from the geometry of a reflection:
//! Rule: a point or direction: y negated;
//! Rule: a face's surface normal maps with the solid's outward normal for the analytic surfaces (their
//!   frames are rebuilt right-handed), so `same_sense` stays; a B-spline surface's normal is the
//!   cross product of its partials, which changes sign, so its `same_sense` flips;
//! Rule: a loop runs the other way round the mirrored normal, so every FACE_BOUND's orientation flips;
//! Rule: a circle or ellipse runs the other way (its frame is rebuilt right-handed), so the
//!   `same_sense` of its EDGE_CURVE flips; lines and B-spline curves keep their direction.
//! Surface and curve pieces outside the list above (revolutions, extrusions, offsets, trimmed
//! curves, oriented shells, plain faces) are not embedded: the footprint is drawn from its mesh.
//! Parameter-space curves (SURFACE_CURVE, SEAM_CURVE) are replaced by their 3D curve, so no 2D data
//! has to be reflected; the file is read with the Part 21 subset below (strings, enumerations,
//! references, lists, typed values, complex instances), written here from the public ISO 10303-21
//! syntax. No code from other programs.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use crate::mesh3d::model_paths::{self, ModelContext};
use crate::model::ModelRef;

/// A parameter of a Part 21 instance. Numbers, strings and enumerations are kept as their text.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// `$`
    Null,
    /// `*`
    Derived,
    /// `#n`
    Ref(u64),
    /// Number, string or enumeration, exactly as written.
    Raw(String),
    /// `( ... )`
    List(Vec<Arg>),
    /// `NAME(...)` used as a select value.
    Typed(String, Vec<Arg>),
}

/// One DATA instance: a simple one has one part, a complex one (`(A(..) B(..))`) several.
#[derive(Clone, Debug, PartialEq)]
pub struct Ent {
    pub parts: Vec<(String, Vec<Arg>)>,
}

impl Ent {
    fn has(&self, names: &[&str]) -> bool {
        self.parts.iter().any(|(n, _)| names.contains(&n.as_str()))
    }

    /// The parameters of the part called `name`.
    fn args(&self, name: &str) -> Option<&Vec<Arg>> {
        self.parts.iter().find(|(n, _)| n == name).map(|(_, a)| a)
    }

    fn args_mut(&mut self, name: &str) -> Option<&mut Vec<Arg>> {
        self.parts.iter_mut().find(|(n, _)| n == name).map(|(_, a)| a)
    }
}

/// A model ready to be written: its reachable instances (reflected, with source ids), its solids,
/// and the placement of the reflected model in the footprint-local 3D frame.
#[derive(Clone, Debug)]
pub struct Embed {
    pub ents: BTreeMap<u64, Ent>,
    pub roots: Vec<u64>,
    /// Rotation (row-major) and origin of the placement, both in the footprint-local 3D frame.
    pub rot: [[f64; 3]; 3],
    pub origin: [f64; 3],
}

/// Solids that a model can be embedded from.
const ROOTS: [&str; 4] = ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "FACETED_BREP", "SHELL_BASED_SURFACE_MODEL"];
/// Surfaces that the reflection rules above cover.
const SURFACES: [&str; 6] = [
    "PLANE",
    "CYLINDRICAL_SURFACE",
    "CONICAL_SURFACE",
    "SPHERICAL_SURFACE",
    "TOROIDAL_SURFACE",
    "B_SPLINE_SURFACE_WITH_KNOTS",
];
/// Curves of edges that the reflection rules above cover.
const CURVES: [&str; 4] = ["LINE", "CIRCLE", "ELLIPSE", "B_SPLINE_CURVE_WITH_KNOTS"];
/// Edge curves that wrap a 3D curve with parameter-space data: replaced by the 3D curve.
const WRAPS: [&str; 3] = ["SURFACE_CURVE", "SEAM_CURVE", "BOUNDED_SURFACE_CURVE"];
/// Entities whose meaning the reflection does not cover.
const FORBIDDEN: [&str; 7] = [
    "ORIENTED_CLOSED_SHELL",
    "ORIENTED_OPEN_SHELL",
    "TRIMMED_CURVE",
    "SURFACE_OF_REVOLUTION",
    "SURFACE_OF_LINEAR_EXTRUSION",
    "OFFSET_SURFACE",
    "FACE",
];

// ---------------------------------------------------------------- Part 21 subset

struct Lex<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Lex<'a> {
    fn ws(&mut self) {
        loop {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.b[self.i..].starts_with(b"/*") {
                match find(&self.b[self.i + 2..], b"*/") {
                    Some(k) => self.i += 2 + k + 2,
                    None => self.i = self.b.len(),
                }
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", c as char, self.i))
        }
    }

    fn name(&mut self) -> Result<String, String> {
        self.ws();
        let s = self.i;
        while self.i < self.b.len() && (self.b[self.i].is_ascii_alphanumeric() || self.b[self.i] == b'_') {
            self.i += 1;
        }
        if s == self.i || self.b[s].is_ascii_digit() {
            return Err(format!("expected a name at byte {s}"));
        }
        Ok(String::from_utf8_lossy(&self.b[s..self.i]).to_ascii_uppercase())
    }

    fn arg(&mut self) -> Result<Arg, String> {
        let c = self.peek().ok_or("unexpected end of data")?;
        match c {
            b'$' => {
                self.i += 1;
                Ok(Arg::Null)
            }
            b'*' => {
                self.i += 1;
                Ok(Arg::Derived)
            }
            b'#' => {
                self.i += 1;
                let s = self.i;
                while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                let n = std::str::from_utf8(&self.b[s..self.i]).ok().and_then(|t| t.parse().ok());
                Ok(Arg::Ref(n.ok_or_else(|| format!("bad reference at byte {s}"))?))
            }
            b'\'' => {
                let s = self.i;
                self.i += 1;
                loop {
                    match self.b.get(self.i) {
                        None => return Err("unclosed string".into()),
                        Some(b'\'') if self.b.get(self.i + 1) == Some(&b'\'') => self.i += 2,
                        Some(b'\'') => {
                            self.i += 1;
                            break;
                        }
                        Some(_) => self.i += 1,
                    }
                }
                Ok(Arg::Raw(String::from_utf8_lossy(&self.b[s..self.i]).into_owned()))
            }
            b'.' if self.b.get(self.i + 1).is_some_and(|c| c.is_ascii_alphabetic()) => {
                let s = self.i;
                self.i += 1;
                while self.i < self.b.len() && self.b[self.i] != b'.' {
                    self.i += 1;
                }
                self.i += 1;
                Ok(Arg::Raw(String::from_utf8_lossy(&self.b[s..self.i.min(self.b.len())]).into_owned()))
            }
            b'(' => {
                self.i += 1;
                Ok(Arg::List(self.args_until(b')')?))
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                let s = self.i;
                while self.i < self.b.len() && (self.b[self.i].is_ascii_alphanumeric() || b"+-.".contains(&self.b[self.i])) {
                    self.i += 1;
                }
                Ok(Arg::Raw(String::from_utf8_lossy(&self.b[s..self.i]).into_owned()))
            }
            _ => {
                let n = self.name()?;
                self.expect(b'(')?;
                Ok(Arg::Typed(n, self.args_until(b')')?))
            }
        }
    }

    /// Comma-separated arguments up to `close` (consumed).
    fn args_until(&mut self, close: u8) -> Result<Vec<Arg>, String> {
        let mut out = Vec::new();
        if self.peek() == Some(close) {
            self.i += 1;
            return Ok(out);
        }
        loop {
            out.push(self.arg()?);
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(c) if c == close => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => return Err(format!("expected ',' or '{}' at byte {}", close as char, self.i)),
            }
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The instances of the DATA section, by id.
pub fn parse_data(text: &str) -> Result<BTreeMap<u64, Ent>, String> {
    let start = text.find("\nDATA;").map(|k| k + 6).ok_or("no DATA section")?;
    let mut lx = Lex { b: text.as_bytes(), i: start };
    let mut out = BTreeMap::new();
    loop {
        if lx.peek().is_none() || lx.b[lx.i..].starts_with(b"ENDSEC") {
            break;
        }
        lx.expect(b'#')?;
        let s = lx.i;
        while lx.i < lx.b.len() && lx.b[lx.i].is_ascii_digit() {
            lx.i += 1;
        }
        let id: u64 = std::str::from_utf8(&lx.b[s..lx.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or("bad entity number")?;
        lx.expect(b'=')?;
        let mut parts = Vec::new();
        if lx.peek() == Some(b'(') {
            lx.i += 1;
            loop {
                if lx.peek() == Some(b')') {
                    lx.i += 1;
                    break;
                }
                let n = lx.name()?;
                lx.expect(b'(')?;
                parts.push((n, lx.args_until(b')')?));
            }
        } else {
            let n = lx.name()?;
            lx.expect(b'(')?;
            parts.push((n, lx.args_until(b')')?));
        }
        lx.expect(b';')?;
        if out.insert(id, Ent { parts }).is_some() {
            return Err(format!("entity #{id} is defined twice"));
        }
    }
    Ok(out)
}

/// Writes an instance body (without `#n=` and `;`), with references mapped by `map`.
pub fn ser_ent(e: &Ent, map: &dyn Fn(u64) -> usize) -> String {
    let mut out = String::new();
    let complex = e.parts.len() > 1;
    if complex {
        out.push('(');
    }
    for (n, args) in &e.parts {
        out.push_str(n);
        out.push('(');
        for (k, a) in args.iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            ser_arg(a, map, &mut out);
        }
        out.push(')');
    }
    if complex {
        out.push(')');
    }
    out
}

fn ser_arg(a: &Arg, map: &dyn Fn(u64) -> usize, out: &mut String) {
    match a {
        Arg::Null => out.push('$'),
        Arg::Derived => out.push('*'),
        Arg::Ref(r) => out.push_str(&format!("#{}", map(*r))),
        Arg::Raw(s) => out.push_str(s),
        Arg::List(v) | Arg::Typed(_, v) => {
            if let Arg::Typed(n, _) = a {
                out.push_str(n);
            }
            out.push('(');
            for (k, x) in v.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                ser_arg(x, map, out);
            }
            out.push(')');
        }
    }
}

fn refs_of(a: &Arg, out: &mut Vec<u64>) {
    match a {
        Arg::Ref(r) => out.push(*r),
        Arg::List(v) | Arg::Typed(_, v) => v.iter().for_each(|x| refs_of(x, out)),
        _ => {}
    }
}

fn ref_at(e: &Ent, name: &str, k: usize) -> Option<u64> {
    match e.args(name)?.get(k)? {
        Arg::Ref(r) => Some(*r),
        _ => None,
    }
}

// ---------------------------------------------------------------- embedding

fn num(a: &Arg) -> Option<f64> {
    match a {
        Arg::Raw(s) => s.parse().ok(),
        _ => None,
    }
}

fn flag(a: &Arg) -> Option<bool> {
    match a {
        Arg::Raw(s) if s == ".T." => Some(true),
        Arg::Raw(s) if s == ".F." => Some(false),
        _ => None,
    }
}

fn flip_last(args: &mut [Arg]) {
    if let Some(last) = args.last_mut() {
        if let Some(b) = flag(last) {
            *last = Arg::Raw(if b { ".F.".into() } else { ".T.".into() });
        }
    }
}

/// True when the STEP text is in millimetres (and not in inches or metres).
pub fn is_millimetres(text: &str) -> bool {
    text.contains("SI_UNIT(.MILLI.,.METRE.)") && !text.contains("CONVERSION_BASED_UNIT") && !text.contains(".INCH.")
}

/// Embeds a STEP text with the placement of a model reference: `rot_deg` and `offset_mm` as in
/// `ModelRef` (the same meaning as `mesh3d::build::model_body`), `scale` must be 1.
pub fn embed_text(text: &str, rot_deg: [f32; 3], offset_mm: [f64; 3], scale: f32) -> Result<Embed, String> {
    if scale != 1.0 {
        return Err("the model scale is not 1, so the STEP geometry cannot be placed as it is".into());
    }
    if !is_millimetres(text) {
        return Err("the STEP model is not in millimetres".into());
    }
    let mut ents = parse_data(text)?;
    let roots: Vec<u64> = ents.iter().filter(|(_, e)| e.has(&ROOTS)).map(|(id, _)| *id).collect();
    if roots.is_empty() {
        return Err("the STEP model has no solid or shell".into());
    }

    // Edge curves with parameter-space wrappers get the 3D curve instead.
    let edges: Vec<u64> = ents.iter().filter(|(_, e)| e.has(&["EDGE_CURVE"])).map(|(id, _)| *id).collect();
    for id in edges {
        for _ in 0..4 {
            let Some(g) = ref_at(&ents[&id], "EDGE_CURVE", 3) else { break };
            let Some(w) = ents.get(&g) else { break };
            if !w.has(&WRAPS) {
                break;
            }
            let c = ref_at(w, w.parts[0].0.as_str(), 1).ok_or("a surface curve without its 3D curve")?;
            if let Some(a) = ents.get_mut(&id).and_then(|e| e.args_mut("EDGE_CURVE")) {
                a[3] = Arg::Ref(c);
            }
        }
    }

    // Styles of the solids come along (colour of the model).
    let styled: Vec<u64> = ents
        .iter()
        .filter(|(_, e)| e.has(&["STYLED_ITEM"]) && ref_at(e, "STYLED_ITEM", 2).is_some_and(|r| roots.contains(&r)))
        .map(|(id, _)| *id)
        .collect();

    let mut start: Vec<u64> = roots.clone();
    start.extend(styled);
    let reach = reachable(&ents, &start);

    // Check what is covered.
    for id in &reach {
        let e = &ents[id];
        if e.has(&FORBIDDEN) {
            return Err(format!("the STEP model uses {}, which is not embedded", e.parts[0].0));
        }
        if e.has(&["ADVANCED_FACE", "FACE_SURFACE"]) {
            let s = ref_at(e, &e.parts[0].0, 2).ok_or("a face without a surface")?;
            if !ents.get(&s).is_some_and(|x| x.has(&SURFACES)) {
                return Err("the STEP model has a surface that is not embedded".into());
            }
        }
        if e.has(&["EDGE_CURVE"]) {
            let c = ref_at(e, "EDGE_CURVE", 3).ok_or("an edge without a curve")?;
            if !ents.get(&c).is_some_and(|x| x.has(&CURVES)) {
                return Err("the STEP model has an edge curve that is not embedded".into());
            }
        }
    }

    // Which instances flip their sense (see the module notes).
    let mut flip_face = BTreeSet::new();
    let mut flip_edge = BTreeSet::new();
    for id in &reach {
        let e = &ents[id];
        if e.has(&["ADVANCED_FACE", "FACE_SURFACE"]) {
            let s = ref_at(e, &e.parts[0].0, 2).unwrap_or(0);
            if ents.get(&s).is_some_and(|x| x.has(&["B_SPLINE_SURFACE_WITH_KNOTS"])) {
                flip_face.insert(*id);
            }
        }
        if e.has(&["EDGE_CURVE"]) {
            let c = ref_at(e, "EDGE_CURVE", 3).unwrap_or(0);
            if ents.get(&c).is_some_and(|x| x.has(&["CIRCLE", "ELLIPSE"])) {
                flip_edge.insert(*id);
            }
        }
    }

    // Reflect y: points and directions, and the orientation flags above.
    let mut out = BTreeMap::new();
    for id in &reach {
        let mut e = ents[id].clone();
        let name = e.parts[0].0.clone();
        for (n, args) in e.parts.iter_mut() {
            match n.as_str() {
                "CARTESIAN_POINT" | "DIRECTION" => {
                    if let Some(Arg::List(v)) = args.get_mut(1) {
                        if v.len() == 3 {
                            if let Some(y) = num(&v[1]) {
                                v[1] = Arg::Raw(real64(-y));
                            }
                        }
                    }
                }
                "FACE_BOUND" | "FACE_OUTER_BOUND" => flip_last(args),
                "ADVANCED_FACE" | "FACE_SURFACE" if flip_face.contains(id) => flip_last(args),
                "EDGE_CURVE" if flip_edge.contains(id) => flip_last(args),
                _ => {}
            }
        }
        let _ = name;
        out.insert(*id, e);
    }

    // Placement: model_body's mirror of y, conjugated, so the reflected B-rep is placed rigidly.
    let r = rotation_xyz(rot_deg);
    let s = [1.0, -1.0, 1.0];
    let mut rot = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            rot[i][j] = s[i] * r[i][j] * s[j];
        }
    }
    let origin = [offset_mm[0] * s[0], offset_mm[1] * s[1], offset_mm[2] * s[2]];
    Ok(Embed { ents: out, roots, rot, origin })
}

/// The ids reachable from `start` through references (the start ids included).
fn reachable(ents: &BTreeMap<u64, Ent>, start: &[u64]) -> BTreeSet<u64> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<u64> = start.to_vec();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(e) = ents.get(&id) else { continue };
        let mut refs = Vec::new();
        for (_, args) in &e.parts {
            args.iter().for_each(|a| refs_of(a, &mut refs));
        }
        stack.extend(refs);
    }
    seen
}

/// Finds the STEP file a model reference names: the path itself, then (for other formats) its
/// `.step`/`.stp` twin, relative to the project folder and the library folder.
pub fn find_step(path: &str, ctx: &ModelContext) -> Result<PathBuf, String> {
    let expanded = model_paths::expand_vars(path.trim(), ctx)?;
    if expanded.is_empty() {
        return Err("the model path is empty".into());
    }
    let given = PathBuf::from(&expanded);
    let starts: Vec<PathBuf> = if given.is_absolute() {
        vec![given]
    } else {
        let bases: Vec<&PathBuf> = ctx.project_dir.iter().chain(ctx.library_dir.iter()).collect();
        if bases.is_empty() {
            vec![given]
        } else {
            bases.iter().map(|b| b.join(&given)).collect()
        }
    };
    for s in starts {
        let mut cands: Vec<PathBuf> = vec![s.clone()];
        if !model_paths::is_step(&s) {
            cands.push(s.with_extension("step"));
            cands.push(s.with_extension("stp"));
        }
        if let Some(c) = cands.into_iter().find(|c| c.is_file() && model_paths::is_step(c)) {
            return Ok(c);
        }
    }
    Err(format!("no STEP file for {path}"))
}

/// The embedded form of one model reference of a footprint (reads the STEP file).
pub fn embed_model(mr: &ModelRef, ctx: &ModelContext) -> Result<Embed, String> {
    let file = find_step(&mr.path, ctx)?;
    let text = fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let off = [mr.offset[0].mm64(), mr.offset[1].mm64(), mr.offset[2].mm64()];
    embed_text(&text, mr.rot_deg, off, mr.scale).map_err(|e| format!("{}: {e}", mr.path))
}

/// Rotation about X, Y and Z in degrees: Rz * Ry * Rx (as `mesh3d::build`).
fn rotation_xyz(deg: [f32; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = (deg[0] as f64).to_radians().sin_cos();
    let (sy, cy) = (deg[1] as f64).to_radians().sin_cos();
    let (sz, cz) = (deg[2] as f64).to_radians().sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat_mul(&rz, &mat_mul(&ry, &rx))
}

fn mat_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// A Part 21 real from f64 (shortest digits that read back), always with a decimal point.
pub fn real64(v: f64) -> String {
    let v = if v.is_finite() { v + 0.0 } else { 0.0 };
    if v == 0.0 {
        return "0.".into();
    }
    let a = v.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{v}");
        if s.contains('.') {
            s
        } else {
            s + "."
        }
    } else {
        let s = format!("{v:E}");
        match s.split_once('E') {
            Some((m, e)) if !m.contains('.') => format!("{m}.E{e}"),
            _ => s,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A box with corners (x0..x1, y0..y1, z0..z1) as a MANIFOLD_SOLID_BREP, millimetres, written
    /// by hand from the public entity structure (vertices, lines, planes, loops, faces, shell).
    pub fn tiny_box_step(c: [f64; 6]) -> String {
        let [x0, x1, y0, y1, z0, z1] = c;
        let corners = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ];
        let mut d: Vec<String> = Vec::new();
        // Ids: entity k of `d` is #(k+2); #1 is the unit line.
        let mut add = |s: String| {
            d.push(s);
            d.len() + 1
        };
        let pts: Vec<usize> = corners
            .iter()
            .map(|p| add(format!("CARTESIAN_POINT('',({},{},{}))", real64(p[0]), real64(p[1]), real64(p[2]))))
            .collect();
        let verts: Vec<usize> = pts.iter().map(|p| add(format!("VERTEX_POINT('',#{p})"))).collect();
        // Edges: LINE from the first corner along the direction to the second.
        let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        // Edge (key) -> (EDGE_CURVE id, id of its start corner).
        let mut edge_of: Vec<((usize, usize), (usize, usize))> = Vec::new();
        let mut edge = |a: usize, b: usize, add: &mut dyn FnMut(String) -> usize| -> (usize, usize) {
            let key = (a.min(b), a.max(b));
            if let Some((_, e)) = edge_of.iter().find(|(k, _)| *k == key) {
                return *e;
            }
            let p = corners[a];
            let q = corners[b];
            let v = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let dir = add(format!("DIRECTION('',({},{},{}))", real64(v[0] / l), real64(v[1] / l), real64(v[2] / l)));
            let vec_ = add(format!("VECTOR('',#{dir},{})", real64(l)));
            let line = add(format!("LINE('',#{},#{vec_})", pts[a]));
            let e = add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", verts[a], verts[b]));
            edge_of.push((key, (e, a)));
            (e, a)
        };
        let mut faces = Vec::new();
        for q in quads {
            let mut oriented = Vec::new();
            for k in 0..4 {
                let (a, b) = (q[k], q[(k + 1) % 4]);
                let (e, start) = edge(a, b, &mut add);
                // The loop runs a -> b: forward when the edge's own start corner is a.
                let forward = start == a;
                oriented.push(add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if forward { ".T." } else { ".F." })));
            }
            let lp = add(format!(
                "EDGE_LOOP('',({}))",
                oriented.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
            ));
            let bound = add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            let p0 = corners[q[0]];
            let p1 = corners[q[1]];
            let p2 = corners[q[2]];
            let (u, w) = ([p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]], [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]]);
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let nd = add(format!("DIRECTION('',({},{},{}))", real64(n[0] / l), real64(n[1] / l), real64(n[2] / l)));
            let ud = add(format!(
                "DIRECTION('',({},{},{}))",
                real64(u[0] / (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt()),
                real64(u[1] / (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt()),
                real64(u[2] / (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt())
            ));
            let ax = add(format!("AXIS2_PLACEMENT_3D('',#{},#{nd},#{ud})", pts[q[0]]));
            let plane = add(format!("PLANE('',#{ax})"));
            faces.push(add(format!("ADVANCED_FACE('',(#{bound}),#{plane},.T.)")));
        }
        let shell = add(format!(
            "CLOSED_SHELL('',({}))",
            faces.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
        ));
        add(format!("MANIFOLD_SOLID_BREP('box',#{shell})"));
        let mut out = String::from("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('box'),'2;1');\nFILE_NAME('box.step','',(''),(''),'','','');\n");
        out.push_str("FILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\n");
        out.push_str("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n");
        for (k, line) in d.iter().enumerate() {
            out.push_str(&format!("#{}={};\n", k + 2, line));
        }
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        out
    }

    fn coords(e: &BTreeMap<u64, Ent>) -> Vec<[f64; 3]> {
        e.values()
            .filter(|x| x.parts[0].0 == "CARTESIAN_POINT")
            .map(|x| match &x.parts[0].1[1] {
                Arg::List(v) => [num(&v[0]).unwrap(), num(&v[1]).unwrap(), num(&v[2]).unwrap()],
                _ => panic!("point"),
            })
            .collect()
    }

    #[test]
    fn parser_reads_strings_enums_refs_lists_and_complex_parts() {
        let text = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('it''s',(1.,-2.5E-3,0.));\n#2=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#3=FACE_BOUND('',#1,.F.);\nENDSEC;\nEND-ISO-10303-21;\n";
        let e = parse_data(text).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!(e[&1].parts[0].1[0], Arg::Raw("'it''s'".into()));
        assert_eq!(e[&2].parts.len(), 3);
        assert_eq!(e[&3].parts[0].1[1], Arg::Ref(1));
        assert_eq!(e[&3].parts[0].1[2], Arg::Raw(".F.".into()));
        assert_eq!(ser_ent(&e[&3], &|r| r as usize + 10), "FACE_BOUND('',#11,.F.)");
    }

    #[test]
    fn real64_has_a_decimal_point() {
        assert_eq!(real64(14.0), "14.");
        assert_eq!(real64(-0.5), "-0.5");
        assert_eq!(real64(1e-5), "1.E-5");
        assert_eq!(real64(-0.0), "0.");
    }

    #[test]
    fn units_must_be_millimetres() {
        assert!(is_millimetres("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))"));
        assert!(!is_millimetres("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.))"));
        assert!(!is_millimetres("SI_UNIT(.MILLI.,.METRE.) CONVERSION_BASED_UNIT('INCH')"));
    }

    #[test]
    fn hand_written_box_embeds_reflected_and_placed() {
        // x 1..3, y 2..5, z 0..4 in the model; the footprint-local frame is y-mirrored.
        let text = tiny_box_step([1.0, 3.0, 2.0, 5.0, 0.0, 4.0]);
        let e = embed_text(&text, [0.0; 3], [0.0; 3], 1.0).expect("embeds");
        assert_eq!(e.roots.len(), 1);
        assert!(e.ents.values().any(|x| x.parts[0].0 == "MANIFOLD_SOLID_BREP"));
        // Every point's y is negated: the box is now at y -5..-2.
        let ys: Vec<f64> = coords(&e.ents).iter().map(|p| p[1]).collect();
        assert!(ys.iter().all(|y| (-5.0..=-2.0).contains(y)), "{ys:?}");
        assert!(ys.iter().any(|y| *y == -5.0) && ys.iter().any(|y| *y == -2.0));
        // Identity rotation, origin 0: the placement is the mirror of y, conjugated.
        assert_eq!(e.rot, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert_eq!(e.origin, [0.0; 3]);
    }

    #[test]
    fn embedding_is_closed_and_refs_defined() {
        let text = tiny_box_step([0.0, 2.0, 0.0, 1.0, 0.0, 3.0]);
        let e = embed_text(&text, [0.0; 3], [0.0; 3], 1.0).unwrap();
        let ids: BTreeSet<u64> = e.ents.keys().copied().collect();
        for x in e.ents.values() {
            let mut refs = Vec::new();
            for (_, a) in &x.parts {
                a.iter().for_each(|v| refs_of(v, &mut refs));
            }
            for r in refs {
                assert!(ids.contains(&r), "#{r} is not embedded");
            }
        }
    }

    #[test]
    fn scale_and_inch_models_are_refused() {
        let text = tiny_box_step([0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        assert!(embed_text(&text, [0.0; 3], [0.0; 3], 2.0).is_err());
        let inch = text.replace("SI_UNIT(.MILLI.,.METRE.)", "CONVERSION_BASED_UNIT('INCH',#9)");
        assert!(embed_text(&inch, [0.0; 3], [0.0; 3], 1.0).is_err());
    }

    #[test]
    fn planar_faces_keep_their_sense_and_bounds_flip() {
        let text = tiny_box_step([0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        let e = embed_text(&text, [0.0; 3], [0.0; 3], 1.0).unwrap();
        // Planes keep same_sense (their frames are rebuilt right-handed) ...
        assert!(e
            .ents
            .values()
            .filter(|x| x.parts[0].0 == "ADVANCED_FACE")
            .all(|x| x.parts[0].1[3] == Arg::Raw(".T.".into())));
        // ... and every outer bound runs the other way round after the mirror.
        assert!(e
            .ents
            .values()
            .filter(|x| x.parts[0].0 == "FACE_OUTER_BOUND")
            .all(|x| x.parts[0].1[2] == Arg::Raw(".F.".into())));
        // Lines keep their sense.
        assert!(e
            .ents
            .values()
            .filter(|x| x.parts[0].0 == "EDGE_CURVE")
            .all(|x| x.parts[0].1[4] == Arg::Raw(".T.".into())));
    }
}
