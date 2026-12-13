//! DXF reader and board import.
//!
//! Reading: ASCII DXF, group code / value pairs. Entities read: LINE, ARC, CIRCLE, LWPOLYLINE,
//! POLYLINE + VERTEX, SPLINE (fit points, or control points with the knots, approximated), ELLIPSE
//! (approximated), TEXT and MTEXT (plain text), INSERT of BLOCKs (nested, with scale, rotation, base
//! point and row/column arrays). Everything else is counted and reported as a warning. Units come from
//! `$INSUNITS` (0 = unknown, taken as millimetres with a warning). Block transforms and the units are
//! applied while reading, so `DxfShape` holds millimetres in the file's own y direction.
//!
//! Geometry: a bulge `b` on a vertex is the arc to the next vertex with tan(sweep / 4), positive for a
//! counter-clockwise sweep in the file's coordinates. Open LINE/ARC pieces are chained into loops when
//! their ends meet within a tolerance (`loops`); the largest closed loop of a layer is the outline.
//!
//! Board placement (`Placement`): board = scale * file + offset, with y mirrored by default
//! (`flip_y`), because the DXF written by `output::dxf` has y = height - board y (as Gerber does). A
//! mirror negates bulges. Arcs in the board are kept as `BoardArc` (exact); the board outline is a
//! polygon, so arcs there are flattened to within 1 nm.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;

use crate::interop::Imported;
use crate::model::{BoardArc, BoardLine, KeepOut, KeepOutRules, Layer, NetId, Pcb, PcbText};
use crate::units::{Nm, Pt};

/// One vertex in millimetres (file or board space) and the bulge of the segment that starts here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub x: f64,
    pub y: f64,
    pub bulge: f64,
}

/// A shape read from the file, in millimetres.
#[derive(Clone, Debug, PartialEq)]
pub enum DxfShape {
    /// An open polyline or a closed loop (LINE, ARC, CIRCLE, LWPOLYLINE, POLYLINE, SPLINE, ELLIPSE).
    Path { layer: String, closed: bool, verts: Vec<Vertex> },
    /// TEXT or MTEXT: position, height and rotation (degrees) in millimetres.
    Text {
        layer: String,
        pos: [f64; 2],
        height: f64,
        rot_deg: f64,
        text: String,
    },
}

impl DxfShape {
    pub fn layer(&self) -> &str {
        match self {
            DxfShape::Path { layer, .. } | DxfShape::Text { layer, .. } => layer,
        }
    }
}

/// Everything read from a file.
#[derive(Clone, Debug, Default)]
pub struct DxfFile {
    /// Millimetres per drawing unit (`$INSUNITS`; 1 when unknown).
    pub unit_mm: f64,
    /// Layer table: name and ACI colour (negative = layer off).
    pub layers: Vec<(String, i32)>,
    /// Entities read, by kind (INSERT children included).
    pub counts: BTreeMap<String, usize>,
    pub shapes: Vec<DxfShape>,
    pub warnings: Vec<String>,
}

/// Reads the shapes of a file. Errors become a warning and no shapes.
pub fn read(text: &str) -> Imported<Vec<DxfShape>> {
    match parse(text) {
        Ok(f) => Imported {
            value: f.shapes,
            warnings: f.warnings,
        },
        Err(e) => Imported {
            value: vec![],
            warnings: vec![e],
        },
    }
}

/// How a file lands on a board: board = scale * file + offset, y mirrored when `flip_y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub offset: [f64; 2],
    pub scale: f64,
    pub flip_y: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            offset: [0.0; 2],
            scale: 1.0,
            flip_y: true,
        }
    }
}

// ------------------------------------------------------------------ group codes

type Pair = (i32, String);

fn num(s: &str) -> f64 {
    s.trim().parse().unwrap_or(0.0)
}

/// Splits the text into group code / value pairs. Blank code lines are skipped.
fn pairs(text: &str) -> Result<Vec<Pair>, String> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let Some(code_line) = lines.next() {
        let code_line = code_line.trim();
        if code_line.is_empty() {
            continue;
        }
        let code: i32 = code_line.parse().map_err(|_| format!("bad group code '{code_line}'"))?;
        let value = lines.next().ok_or_else(|| format!("group code {code} has no value"))?;
        out.push((code, value.trim_end_matches('\r').to_string()));
    }
    Ok(out)
}

/// The entities of a section, each with its group pairs (the pairs after its code 0).
#[derive(Clone, Debug)]
struct Ent {
    kind: String,
    g: Vec<Pair>,
}

impl Ent {
    fn first(&self, c: i32) -> Option<&str> {
        self.g.iter().find(|p| p.0 == c).map(|p| p.1.as_str())
    }

    fn f(&self, c: i32) -> f64 {
        self.first(c).map(num).unwrap_or(0.0)
    }

    fn fd(&self, c: i32, default: f64) -> f64 {
        self.first(c).map(num).unwrap_or(default)
    }

    fn layer(&self) -> String {
        self.first(8).map(|s| s.trim().to_string()).unwrap_or_else(|| "0".into())
    }

    fn all(&self, c: i32) -> Vec<f64> {
        self.g.iter().filter(|p| p.0 == c).map(|p| num(&p.1)).collect()
    }
}

fn group(pairs: &[Pair]) -> Vec<Ent> {
    let mut out: Vec<Ent> = Vec::new();
    for (c, v) in pairs {
        if *c == 0 {
            out.push(Ent {
                kind: v.trim().to_string(),
                g: vec![],
            });
        } else if let Some(e) = out.last_mut() {
            e.g.push((*c, v.clone()));
        }
    }
    out
}

/// The pairs of each section, by name (HEADER, TABLES, BLOCKS, ENTITIES, ...).
fn sections(pairs: &[Pair]) -> Vec<(String, Vec<Pair>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < pairs.len() {
        if pairs[i].0 == 0 && pairs[i].1.trim() == "SECTION" && pairs[i + 1].0 == 2 {
            let name = pairs[i + 1].1.trim().to_string();
            let start = i + 2;
            let mut end = start;
            while end < pairs.len() && !(pairs[end].0 == 0 && pairs[end].1.trim() == "ENDSEC") {
                end += 1;
            }
            out.push((name, pairs[start..end].to_vec()));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// Millimetres per drawing unit of an `$INSUNITS` code, None when the code is not a length we know.
fn unit_mm(code: i32) -> Option<f64> {
    Some(match code {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1_000_000.0,
        8 => 0.0000254,
        9 => 0.0254,
        10 => 914.4,
        11 => 0.0000001,
        12 => 0.000001,
        13 => 0.001,
        14 => 100.0,
        15 => 10_000.0,
        16 => 100_000.0,
        17 => 1_000_000_000_000.0,
        _ => return None,
    })
}

// ------------------------------------------------------------------ matrices

/// Affine map [a b c d e f]: x' = a x + c y + e, y' = b x + d y + f.
type Mat = [f64; 6];

const IDENT: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `p` after `q` (q is applied first).
fn mul(p: Mat, q: Mat) -> Mat {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

fn app(m: Mat, p: [f64; 2]) -> [f64; 2] {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

fn det(m: Mat) -> f64 {
    m[0] * m[3] - m[1] * m[2]
}

fn translate(x: f64, y: f64) -> Mat {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

/// A rotation (degrees) combined with uniform scale or mirror: arcs stay arcs under it.
fn similar(m: Mat) -> bool {
    let eps = 1e-9;
    ((m[0] - m[3]).abs() < eps && (m[1] + m[2]).abs() < eps) || ((m[0] + m[3]).abs() < eps && (m[1] - m[2]).abs() < eps)
}

// ------------------------------------------------------------------ parsing

struct Block {
    base: [f64; 2],
    ents: Vec<Ent>,
}

struct Conv<'a> {
    blocks: &'a HashMap<String, Block>,
    unit: f64,
    out: Vec<DxfShape>,
    counts: BTreeMap<String, usize>,
    warnings: Vec<String>,
    unsupported: BTreeMap<String, usize>,
}

/// Reads a whole file. Entities keep their order; blocks are expanded at each INSERT.
pub fn parse(text: &str) -> Result<DxfFile, String> {
    let all = pairs(text)?;
    let secs = sections(&all);
    let mut file = DxfFile::default();

    let mut insunits = 0;
    if let Some((_, hdr)) = secs.iter().find(|(n, _)| n == "HEADER") {
        for i in 0..hdr.len() {
            if hdr[i].0 == 9 && hdr[i].1.trim() == "$INSUNITS" {
                if let Some(p) = hdr.get(i + 1).filter(|p| p.0 == 70) {
                    insunits = num(&p.1) as i32;
                }
            }
        }
    }
    let unit = match unit_mm(insunits) {
        Some(u) => u,
        None => {
            file.warnings.push(format!("$INSUNITS {insunits} is not a length; taken as millimetres"));
            1.0
        }
    };
    if insunits == 0 {
        file.warnings.push("no drawing units in the file (INSUNITS 0): taken as millimetres".into());
    }
    file.unit_mm = unit;

    if let Some((_, tables)) = secs.iter().find(|(n, _)| n == "TABLES") {
        for e in group(tables) {
            if e.kind == "LAYER" {
                let colour = e.first(62).map(|c| num(c) as i32).unwrap_or(7);
                file.layers.push((e.first(2).unwrap_or("").trim().to_string(), colour));
            }
        }
    }

    // Blocks: BLOCK ... ENDBLK groups of entities.
    let mut blocks: HashMap<String, Block> = HashMap::new();
    if let Some((_, bsec)) = secs.iter().find(|(n, _)| n == "BLOCKS") {
        let mut current: Option<String> = None;
        for e in group(bsec) {
            match e.kind.as_str() {
                "BLOCK" => {
                    let name = e.first(2).unwrap_or("").trim().to_string();
                    blocks.insert(
                        name.clone(),
                        Block {
                            base: [e.f(10), e.f(20)],
                            ents: vec![],
                        },
                    );
                    current = Some(name);
                }
                "ENDBLK" => current = None,
                _ => {
                    if let Some(b) = current.as_ref().and_then(|n| blocks.get_mut(n)) {
                        b.ents.push(e);
                    }
                }
            }
        }
    }

    let ents = secs.iter().find(|(n, _)| n == "ENTITIES").map(|(_, p)| group(p)).unwrap_or_default();
    let mut conv = Conv {
        blocks: &blocks,
        unit,
        out: vec![],
        counts: BTreeMap::new(),
        warnings: vec![],
        unsupported: BTreeMap::new(),
    };
    conv.list(&ents, IDENT, None, 0);
    for (kind, n) in &conv.unsupported {
        conv.warnings.push(format!("{n} {kind} entities not read (not supported)"));
    }
    file.counts = conv.counts;
    file.shapes = conv.out;
    file.warnings.extend(conv.warnings);
    Ok(file)
}

impl<'a> Conv<'a> {
    fn list(&mut self, ents: &[Ent], m: Mat, parent: Option<&str>, depth: u32) {
        let mut i = 0;
        while i < ents.len() {
            let e = &ents[i];
            let lay = resolve(e, parent);
            match e.kind.as_str() {
                "VERTEX" | "SEQEND" => {}
                "POLYLINE" => {
                    *self.counts.entry("POLYLINE".into()).or_insert(0) += 1;
                    let mut j = i + 1;
                    let mut verts = Vec::new();
                    while j < ents.len() && ents[j].kind == "VERTEX" {
                        verts.push(Vertex {
                            x: ents[j].f(10),
                            y: ents[j].f(20),
                            bulge: ents[j].f(42),
                        });
                        j += 1;
                    }
                    if j < ents.len() && ents[j].kind == "SEQEND" {
                        j += 1;
                    }
                    let flags = e.f(70) as i64;
                    if flags & (16 | 32 | 64) != 0 {
                        self.warnings.push("polygon meshes and fit curves in POLYLINE not read".into());
                    } else {
                        self.emit(&lay, flags & 1 == 1, verts, m);
                    }
                    i = j;
                    continue;
                }
                _ => self.entity(e, &lay, m, depth),
            }
            i += 1;
        }
    }

    fn entity(&mut self, e: &Ent, lay: &str, m: Mat, depth: u32) {
        *self.counts.entry(e.kind.clone()).or_insert(0) += 1;
        match e.kind.as_str() {
            "LINE" => {
                let a = Vertex {
                    x: e.f(10),
                    y: e.f(20),
                    bulge: 0.0,
                };
                let b = Vertex {
                    x: e.f(11),
                    y: e.f(21),
                    bulge: 0.0,
                };
                self.emit(lay, false, vec![a, b], m);
            }
            "ARC" => {
                let (c, r) = ([e.f(10), e.f(20)], e.f(40));
                let (s, en) = (e.f(50).to_radians(), e.f(51).to_radians());
                let mut sweep = en - s;
                while sweep <= 0.0 {
                    sweep += 2.0 * PI;
                }
                let p0 = Vertex {
                    x: c[0] + r * s.cos(),
                    y: c[1] + r * s.sin(),
                    bulge: bulge_of(sweep),
                };
                let p1 = Vertex {
                    x: c[0] + r * en.cos(),
                    y: c[1] + r * en.sin(),
                    bulge: 0.0,
                };
                self.emit(lay, false, vec![p0, p1], m);
            }
            "CIRCLE" => {
                let (c, r) = ([e.f(10), e.f(20)], e.f(40));
                let a = Vertex {
                    x: c[0] + r,
                    y: c[1],
                    bulge: 1.0,
                };
                let b = Vertex {
                    x: c[0] - r,
                    y: c[1],
                    bulge: 1.0,
                };
                self.emit(lay, true, vec![a, b], m);
            }
            "LWPOLYLINE" => {
                let mut verts: Vec<Vertex> = Vec::new();
                for (c, v) in &e.g {
                    match c {
                        10 => verts.push(Vertex { x: num(v), y: 0.0, bulge: 0.0 }),
                        20 => {
                            if let Some(l) = verts.last_mut() {
                                l.y = num(v);
                            }
                        }
                        42 => {
                            if let Some(l) = verts.last_mut() {
                                l.bulge = num(v);
                            }
                        }
                        _ => {}
                    }
                }
                let closed = (e.f(70) as i64) & 1 == 1;
                self.emit(lay, closed, verts, m);
            }
            "SPLINE" => {
                let closed = (e.f(70) as i64) & 1 == 1;
                let degree = e.fd(71, 3.0).max(1.0) as usize;
                let fit = points(e, 11, 21);
                let ctrl = points(e, 10, 20);
                let pts = if fit.len() >= 2 {
                    fit
                } else if ctrl.len() > degree {
                    let knots = e.all(40);
                    spline_points(&ctrl, degree, &knots)
                } else {
                    ctrl
                };
                self.warnings.push("SPLINE approximated by a polyline".into());
                let verts: Vec<Vertex> = pts.iter().map(|p| Vertex { x: p[0], y: p[1], bulge: 0.0 }).collect();
                self.emit(lay, closed, verts, m);
            }
            "ELLIPSE" => {
                let c = [e.f(10), e.f(20)];
                let major = [e.f(11), e.f(21)];
                let ratio = e.fd(40, 1.0);
                let (t0, mut t1) = (e.f(41), e.fd(42, 2.0 * PI));
                while t1 <= t0 {
                    t1 += 2.0 * PI;
                }
                let full = (t1 - t0 - 2.0 * PI).abs() < 1e-9;
                let minor = [-major[1] * ratio, major[0] * ratio];
                let n = 256usize;
                let steps = if full { n } else { n + 1 };
                let verts: Vec<Vertex> = (0..steps)
                    .map(|k| {
                        let t = t0 + (t1 - t0) * k as f64 / n as f64;
                        Vertex {
                            x: c[0] + major[0] * t.cos() + minor[0] * t.sin(),
                            y: c[1] + major[1] * t.cos() + minor[1] * t.sin(),
                            bulge: 0.0,
                        }
                    })
                    .collect();
                self.warnings.push("ELLIPSE approximated by a polyline".into());
                self.emit(lay, full, verts, m);
            }
            "TEXT" | "MTEXT" => {
                let text = if e.kind == "MTEXT" {
                    let mut s: String = e.g.iter().filter(|p| p.0 == 3).map(|p| p.1.as_str()).collect();
                    s.push_str(e.first(1).unwrap_or(""));
                    s.replace("\\P", " ")
                } else {
                    e.first(1).unwrap_or("").to_string()
                };
                let pos = app(m, [e.f(10), e.f(20)]);
                let angle = m[1].atan2(m[0]).to_degrees();
                let rot = if det(m) < 0.0 { angle - e.f(50) } else { angle + e.f(50) };
                let scale = det(m).abs().sqrt();
                self.out.push(DxfShape::Text {
                    layer: lay.to_string(),
                    pos: [pos[0] * self.unit, pos[1] * self.unit],
                    height: e.fd(40, 2.5) * scale * self.unit,
                    rot_deg: rot,
                    text,
                });
            }
            "INSERT" => self.insert(e, lay, m, depth),
            "POINT" | "VIEWPORT" => {}
            other => {
                *self.unsupported.entry(other.to_string()).or_insert(0) += 1;
            }
        }
    }

    fn insert(&mut self, e: &Ent, lay: &str, m: Mat, depth: u32) {
        if depth > 8 {
            self.warnings.push("blocks nested deeper than 8 levels skipped".into());
            return;
        }
        let blocks = self.blocks;
        let name = e.first(2).unwrap_or("").trim().to_string();
        let Some(block) = blocks.get(&name) else {
            self.warnings.push(format!("INSERT of unknown block '{name}'"));
            return;
        };
        let ins = [e.f(10), e.f(20)];
        let (sx, sy) = (e.fd(41, 1.0), e.fd(42, 1.0));
        let (s, c) = e.fd(50, 0.0).to_radians().sin_cos();
        let cols = (e.fd(70, 1.0).max(1.0)) as usize;
        let rows = (e.fd(71, 1.0).max(1.0)) as usize;
        let (dx, dy) = (e.fd(44, 0.0), e.fd(45, 0.0));
        let cols = cols.min(10_000 / rows.max(1)).max(1);
        let rot: Mat = [c, s, -s, c, 0.0, 0.0];
        let scale: Mat = [sx, 0.0, 0.0, sy, 0.0, 0.0];
        let base = translate(-block.base[0], -block.base[1]);
        let to_ins = translate(ins[0], ins[1]);
        for i in 0..cols {
            for j in 0..rows {
                let off = translate(i as f64 * dx, j as f64 * dy);
                // block point -> minus base -> scale -> array offset -> rotate -> insert point -> outer m
                let local = mul(mul(mul(mul(mul(to_ins, rot), off), scale), base), IDENT);
                let total = mul(m, local);
                self.list(&block.ents, total, Some(lay), depth + 1);
            }
        }
    }

    /// Adds a path given in file units: transforms it with `m` (keeping bulges when `m` is a
    /// similarity, else flattening it), converts to millimetres and stores it.
    fn emit(&mut self, lay: &str, closed: bool, verts: Vec<Vertex>, m: Mat) {
        if verts.len() < 2 {
            return;
        }
        let u = self.unit;
        if similar(m) {
            let flip = det(m) < 0.0;
            let out = verts
                .iter()
                .map(|v| {
                    let p = app(m, [v.x, v.y]);
                    Vertex {
                        x: p[0] * u,
                        y: p[1] * u,
                        bulge: if flip { -v.bulge } else { v.bulge },
                    }
                })
                .collect();
            self.out.push(DxfShape::Path {
                layer: lay.to_string(),
                closed,
                verts: out,
            });
        } else {
            let pts = flatten(&verts, closed, 1e-6 / u);
            let out = pts
                .iter()
                .map(|p| {
                    let q = app(m, *p);
                    Vertex {
                        x: q[0] * u,
                        y: q[1] * u,
                        bulge: 0.0,
                    }
                })
                .collect();
            self.out.push(DxfShape::Path {
                layer: lay.to_string(),
                closed,
                verts: out,
            });
        }
    }
}

/// The layer an entity draws on: layer "0" inside an INSERT takes the INSERT's layer.
fn resolve(e: &Ent, parent: Option<&str>) -> String {
    let l = e.layer();
    match parent {
        Some(p) if l == "0" => p.to_string(),
        _ => l,
    }
}

fn bulge_of(sweep: f64) -> f64 {
    (sweep / 4.0).tan()
}

/// Points of a list of coordinates: code `cx` starts a point, `cy` gives its second coordinate.
fn points(e: &Ent, cx: i32, cy: i32) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for (c, v) in &e.g {
        if *c == cx {
            out.push([num(v), 0.0]);
        } else if *c == cy {
            if let Some(p) = out.last_mut() {
                p[1] = num(v);
            }
        }
    }
    out
}

/// Samples a B-spline (de Boor). Knots: those given when they match the count, else clamped uniform.
fn spline_points(ctrl: &[[f64; 2]], p: usize, knots: &[f64]) -> Vec<[f64; 2]> {
    let n = ctrl.len();
    let knots: Vec<f64> = if knots.len() == n + p + 1 {
        knots.to_vec()
    } else {
        let interior = n - p - 1;
        let mut k = vec![0.0; p + 1];
        for i in 1..=interior {
            k.push(i as f64 / (interior + 1) as f64);
        }
        k.extend(std::iter::repeat_n(1.0, p + 1));
        k
    };
    let (t0, t1) = (knots[p], knots[n]);
    let samples = (n * 16).max(64);
    (0..=samples)
        .map(|s| {
            let t = if s == samples { t1 } else { t0 + (t1 - t0) * s as f64 / samples as f64 };
            // Span k with knots[k] <= t < knots[k+1], within [p, n-1].
            let mut k = p;
            while k < n - 1 && knots[k + 1] <= t {
                k += 1;
            }
            let mut d: Vec<[f64; 2]> = (0..=p).map(|j| ctrl[j + k - p]).collect();
            for r in 1..=p {
                for j in (r..=p).rev() {
                    let i = j + k - p;
                    let den = knots[i + p + 1 - r] - knots[i];
                    let a = if den.abs() < 1e-15 { 0.0 } else { (t - knots[i]) / den };
                    d[j] = [(1.0 - a) * d[j - 1][0] + a * d[j][0], (1.0 - a) * d[j - 1][1] + a * d[j][1]];
                }
            }
            d[p]
        })
        .collect()
}

// ------------------------------------------------------------------ geometry

/// Centre, radius, start angle (degrees) and sweep (degrees, signed) of the arc from `a` to `b`.
pub fn arc_geometry(a: Vertex, b: Vertex) -> ([f64; 2], f64, f64, f64) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let bl = a.bulge;
    let k = (1.0 - bl * bl) / (4.0 * bl);
    let mid = [(a.x + b.x) / 2.0, (a.y + b.y) / 2.0];
    let centre = [mid[0] - dy * k, mid[1] + dx * k];
    let c = dx.hypot(dy);
    let r = c * (1.0 + bl * bl) / (4.0 * bl.abs());
    let start = (a.y - centre[1]).atan2(a.x - centre[0]).to_degrees();
    let sweep = (4.0 * bl.atan()).to_degrees();
    (centre, r, start, sweep)
}

/// Points along a path: each bulged segment is sampled to within `tol`. For a closed path the
/// closing point is not repeated.
pub fn flatten(verts: &[Vertex], closed: bool, tol: f64) -> Vec<[f64; 2]> {
    let n = verts.len();
    if n == 0 {
        return vec![];
    }
    let segs = if closed { n } else { n - 1 };
    let mut out = Vec::new();
    for i in 0..segs {
        let (a, b) = (verts[i], verts[(i + 1) % n]);
        if a.bulge.abs() < 1e-12 {
            out.push([a.x, a.y]);
            continue;
        }
        let c = (b.x - a.x).hypot(b.y - a.y);
        if c < 1e-15 {
            out.push([a.x, a.y]);
            continue;
        }
        let (centre, r, start, sweep) = arc_geometry(a, b);
        let theta = sweep.to_radians();
        let step = if tol < r { (2.0 * (1.0 - tol / r).acos()).min(PI / 4.0) } else { PI / 4.0 };
        let steps = ((theta.abs() / step.max(1e-4)).ceil() as usize).max(1);
        let a0 = start.to_radians();
        for k in 0..steps {
            let t = a0 + theta * k as f64 / steps as f64;
            out.push([centre[0] + r * t.cos(), centre[1] + r * t.sin()]);
        }
    }
    if !closed {
        out.push([verts[n - 1].x, verts[n - 1].y]);
    }
    out
}

/// Area of a closed path in mm² (flattened, shoelace).
pub fn area(verts: &[Vertex]) -> f64 {
    let p = flatten(verts, true, 1e-6);
    let n = p.len();
    let twice: f64 = (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum();
    twice.abs() / 2.0
}

fn reversed(v: Vec<Vertex>) -> Vec<Vertex> {
    let n = v.len();
    (0..n)
        .map(|k| {
            let src = n - 1 - k;
            let bulge = if src >= 1 { -v[src - 1].bulge } else { 0.0 };
            Vertex {
                x: v[src].x,
                y: v[src].y,
                bulge,
            }
        })
        .collect()
}

/// Closed loops of a layer. Closed paths are taken as they are; open LINE/ARC/polyline pieces are
/// chained where one end meets another within `tol` (mm). Pieces that do not close are dropped.
pub fn loops(shapes: &[DxfShape], layer: &str, tol: f64) -> Vec<Vec<Vertex>> {
    let near = |a: Vertex, b: Vertex| (a.x - b.x).hypot(a.y - b.y) <= tol;
    let mut out: Vec<Vec<Vertex>> = Vec::new();
    let mut chains: Vec<Vec<Vertex>> = Vec::new();
    for s in shapes {
        if let DxfShape::Path { layer: l, closed, verts } = s {
            if !l.eq_ignore_ascii_case(layer) || verts.len() < 2 {
                continue;
            }
            if *closed {
                out.push(verts.clone());
            } else {
                chains.push(verts.clone());
            }
        }
    }
    while let Some(mut c) = chains.pop() {
        let mut closed = false;
        loop {
            let first = c[0];
            let last = c[c.len() - 1];
            if c.len() >= 2 && near(first, last) {
                c.pop();
                closed = true;
                break;
            }
            let pos = |f: &dyn Fn(&Vec<Vertex>) -> bool| chains.iter().position(f);
            if let Some(j) = pos(&|d| near(d[0], last)) {
                let d = chains.remove(j);
                c.last_mut().unwrap().bulge = d[0].bulge;
                c.extend_from_slice(&d[1..]);
            } else if let Some(j) = pos(&|d| near(d[d.len() - 1], last)) {
                let d = reversed(chains.remove(j));
                c.last_mut().unwrap().bulge = d[0].bulge;
                c.extend_from_slice(&d[1..]);
            } else if let Some(j) = pos(&|d| near(d[d.len() - 1], first)) {
                let mut d = chains.remove(j);
                d.pop();
                d.extend_from_slice(&c);
                c = d;
            } else if let Some(j) = pos(&|d| near(d[0], first)) {
                let mut d = reversed(chains.remove(j));
                d.pop();
                d.extend_from_slice(&c);
                c = d;
            } else {
                break;
            }
        }
        if closed {
            out.push(c);
        }
    }
    out
}

/// The loop with the largest area on a layer (see `loops`).
pub fn largest_loop(shapes: &[DxfShape], layer: &str, tol: f64) -> Option<Vec<Vertex>> {
    loops(shapes, layer, tol).into_iter().max_by(|a, b| area(a).total_cmp(&area(b)))
}

// ------------------------------------------------------------------ board import

fn place_pt(p: [f64; 2], pl: Placement, h: f64) -> [f64; 2] {
    let y = if pl.flip_y { h - pl.scale * p[1] } else { pl.scale * p[1] };
    [pl.scale * p[0] + pl.offset[0], y + pl.offset[1]]
}

/// Vertices in board millimetres.
fn place_verts(v: &[Vertex], pl: Placement, h: f64) -> Vec<Vertex> {
    let sign = if pl.flip_y { -1.0 } else { 1.0 };
    v.iter()
        .map(|q| {
            let p = place_pt([q.x, q.y], pl, h);
            Vertex {
                x: p[0],
                y: p[1],
                bulge: sign * q.bulge,
            }
        })
        .collect()
}

fn nm(v: f64) -> Nm {
    Nm::from_mm(v)
}

fn board_pt(p: [f64; 2]) -> Pt {
    [nm(p[0]), nm(p[1])]
}

/// Sets the board outline from the largest closed loop of a DXF layer. The board's height is taken
/// before the change, so a file written from the same board lands in the same place. Returns the number
/// of corners of the new outline. Arcs are flattened to within 1 nm.
pub fn import_outline(pcb: &mut Pcb, shapes: &[DxfShape], layer: &str, tol: f64, pl: Placement) -> Result<usize, String> {
    let lp = largest_loop(shapes, layer, tol).ok_or_else(|| format!("no closed loop on DXF layer '{layer}'"))?;
    let h = pcb.board_max().1.mm64();
    let board = place_verts(&lp, pl, h);
    let poly: Vec<Pt> = flatten(&board, true, 1e-6).into_iter().map(board_pt).collect();
    let n = poly.len();
    pcb.set_outline(poly)?;
    Ok(n)
}

/// What an import placed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphicsReport {
    pub lines: usize,
    pub arcs: usize,
    pub keepouts: usize,
    pub texts: usize,
    pub skipped: usize,
}

/// Imports the shapes of a DXF layer onto a board layer: segments become `BoardLine`s and bulged
/// segments `BoardArc`s of `width`; texts become `PcbText`s. Target `Layer::KeepOut` makes keep-outs
/// (one per closed loop, "every layer"); open pieces and texts are skipped.
pub fn import_graphics(pcb: &mut Pcb, shapes: &[DxfShape], dxf_layer: &str, target: Layer, width: Nm, pl: Placement) -> GraphicsReport {
    let h = pcb.board_max().1.mm64();
    let mut rep = GraphicsReport::default();
    for s in shapes {
        if !s.layer().eq_ignore_ascii_case(dxf_layer) {
            continue;
        }
        match s {
            DxfShape::Path { closed, verts, .. } => {
                if verts.len() < 2 {
                    rep.skipped += 1;
                    continue;
                }
                let bv = place_verts(verts, pl, h);
                if target == Layer::KeepOut {
                    if !*closed {
                        rep.skipped += 1;
                        continue;
                    }
                    let outline: Vec<Pt> = flatten(&bv, true, 1e-6).into_iter().map(board_pt).collect();
                    pcb.keepouts.push(KeepOut {
                        locked: false,
                        layer: None,
                        outline,
                        rules: KeepOutRules::default(),
                    });
                    rep.keepouts += 1;
                    continue;
                }
                let n = bv.len();
                let count = if *closed { n } else { n - 1 };
                for i in 0..count {
                    let (a, b) = (bv[i], bv[(i + 1) % n]);
                    if a.bulge.abs() < 1e-12 {
                        pcb.lines.push(BoardLine {
                            locked: false,
                            layer: target,
                            a: board_pt([a.x, a.y]),
                            b: board_pt([b.x, b.y]),
                            width,
                        });
                        rep.lines += 1;
                    } else {
                        let (centre, r, start, sweep) = arc_geometry(a, b);
                        let s0 = if sweep > 0.0 { start } else { start + sweep };
                        let s0 = s0.rem_euclid(360.0);
                        pcb.arcs.push(BoardArc {
                            locked: false,
                            layer: target,
                            net: NetId::NONE,
                            center: board_pt(centre),
                            radius: nm(r),
                            start_deg: s0 as f32,
                            end_deg: (s0 + sweep.abs()) as f32,
                            width,
                        });
                        rep.arcs += 1;
                    }
                }
            }
            DxfShape::Text { pos, height, text, .. } => {
                if target == Layer::KeepOut {
                    rep.skipped += 1;
                    continue;
                }
                let p = place_pt(*pos, pl, h);
                pcb.texts.push(PcbText {
                    locked: false,
                    rot_deg: 0.0,
                    layer: target,
                    pos: board_pt(p),
                    text: text.clone(),
                    height: nm(height * pl.scale),
                    style: None,
                });
                rep.texts += 1;
            }
        }
    }
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb;

    /// A file with the given ENTITIES (group code and value on alternate lines), no header.
    fn file(entities: &str) -> String {
        format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
    }

    /// The same with a header giving the units.
    fn file_units(insunits: i32, entities: &str) -> String {
        format!("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{insunits}\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n")
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    fn lwpoly(layer: &str, closed: bool, verts: &[(f64, f64, f64)]) -> String {
        let mut s = format!("0\nLWPOLYLINE\n8\n{layer}\n90\n{}\n70\n{}\n", verts.len(), u8::from(closed));
        for (x, y, b) in verts {
            s += &format!("10\n{x}\n20\n{y}\n");
            if *b != 0.0 {
                s += &format!("42\n{b}\n");
            }
        }
        s
    }

    #[test]
    fn bulge_arc_passes_through_the_half_circle() {
        // Semicircle from (0,0) to (2,0), counter-clockwise: centre (1,0), through (1,-1).
        let text = file(&lwpoly("L", false, &[(0.0, 0.0, 1.0), (2.0, 0.0, 0.0)]));
        let f = parse(&text).unwrap();
        let DxfShape::Path { verts, closed, .. } = &f.shapes[0] else {
            panic!("path expected")
        };
        assert!(!closed);
        let pts = flatten(verts, false, 1e-6);
        // The samples lie on the circle of radius 1 about (1,0) and reach its lowest point (1,-1).
        assert!(pts.iter().all(|p| ((p[0] - 1.0).hypot(p[1]) - 1.0).abs() <= 1e-9), "points lie on the circle");
        let lowest = pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        assert!(lowest < -0.9999, "the arc must reach (1,-1): lowest y {lowest}");
    }

    #[test]
    fn inch_file_scales_to_millimetres() {
        let text = file_units(1, &lwpoly("OUT", true, &[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0)]));
        let f = parse(&text).unwrap();
        assert!(close(f.unit_mm, 25.4, 1e-12));
        let DxfShape::Path { verts, .. } = &f.shapes[0] else { panic!() };
        assert!(close(verts[2].x, 25.4, 1e-9) && close(verts[2].y, 25.4, 1e-9), "{verts:?}");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    }

    #[test]
    fn unknown_units_are_millimetres_with_a_warning() {
        let f = parse(&file(&lwpoly("OUT", true, &[(0.0, 0.0, 0.0), (5.0, 0.0, 0.0), (5.0, 5.0, 0.0)]))).unwrap();
        assert_eq!(f.unit_mm, 1.0);
        assert!(f.warnings.iter().any(|w| w.contains("INSUNITS 0")), "{:?}", f.warnings);
    }

    #[test]
    fn insert_applies_scale_rotation_and_base_point() {
        // Block "B": base (1,0); a line (1,0)->(2,0). INSERT at (10,5), rotated 90, scale 2.
        let text = format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n8\n0\n2\nB\n10\n1\n20\n0\n0\nLINE\n8\n0\n10\n1\n20\n0\n11\n2\n21\n0\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nINSERT\n8\nTOP\n2\nB\n10\n10\n20\n5\n41\n2\n42\n2\n50\n90\n0\nENDSEC\n0\nEOF\n"
        );
        let f = parse(&text).unwrap();
        assert_eq!(f.shapes.len(), 1, "{:?}", f.warnings);
        let DxfShape::Path { layer, verts, .. } = &f.shapes[0] else { panic!() };
        assert_eq!(layer, "TOP", "layer 0 of a block takes the INSERT layer");
        // Block point (1,0) maps to the insert point (10,5); (2,0) -> scale 2 from base: (3,0)... see below.
        // (1,0): minus base = (0,0) -> (10,5). (2,0): minus base = (1,0) -> scale (2,0) -> rot 90 (0,2) -> (10,7).
        assert!(close(verts[0].x, 10.0, 1e-9) && close(verts[0].y, 5.0, 1e-9), "{verts:?}");
        assert!(close(verts[1].x, 10.0, 1e-9) && close(verts[1].y, 7.0, 1e-9), "{verts:?}");
    }

    #[test]
    fn chaining_joins_pieces_with_small_gaps() {
        // Square 0..10 made of four lines whose ends are 0.05 mm apart.
        let e = "0\nLINE\n8\nO\n10\n0\n20\n0\n11\n10\n21\n0.05\n\
                 0\nLINE\n8\nO\n10\n10.05\n20\n0\n11\n10\n21\n10\n\
                 0\nLINE\n8\nO\n10\n10\n20\n10\n11\n0\n21\n10.05\n\
                 0\nLINE\n8\nO\n10\n0.0\n20\n10.0\n11\n0\n21\n0\n";
        let f = parse(&file(e)).unwrap();
        assert!(largest_loop(&f.shapes, "O", 0.01).is_none(), "gaps larger than the tolerance do not chain");
        let lp = largest_loop(&f.shapes, "O", 0.1).expect("a loop");
        assert_eq!(lp.len(), 4, "{lp:?}");
        assert!(close(area(&lp), 100.0, 0.5), "area {}", area(&lp));
    }

    #[test]
    fn chaining_keeps_arc_bulges() {
        // Lower half of a circle radius 5 at origin (LINE + ARC pieces) closed by a line along y=0.
        let e = "0\nARC\n8\nO\n10\n0\n20\n0\n40\n5\n50\n180\n51\n360\n\
                 0\nLINE\n8\nO\n10\n5\n20\n0\n11\n-5\n21\n0.02\n";
        let f = parse(&file(e)).unwrap();
        let lp = largest_loop(&f.shapes, "O", 0.05).expect("loop");
        assert!(close(area(&lp), 25.0 * PI / 2.0, 0.01), "area {}", area(&lp));
    }

    #[test]
    fn spline_and_ellipse_are_sampled() {
        let e = "0\nELLIPSE\n8\nE\n10\n0\n20\n0\n11\n4\n21\n0\n40\n0.5\n41\n0\n42\n6.283185307179586\n\
                 0\nSPLINE\n8\nS\n70\n0\n71\n3\n11\n0\n21\n0\n11\n5\n21\n5\n11\n10\n21\n0\n";
        let f = parse(&file(e)).unwrap();
        let ell = f.shapes.iter().find(|s| s.layer() == "E").unwrap();
        let DxfShape::Path { verts, closed, .. } = ell else { panic!() };
        assert!(closed);
        assert!(verts.iter().all(|v| (v.x * v.x / 16.0 + v.y * v.y / 4.0 - 1.0).abs() < 1e-6));
        let spl = f.shapes.iter().find(|s| s.layer() == "S").unwrap();
        let DxfShape::Path { verts, .. } = spl else { panic!() };
        assert!(verts.len() >= 3);
        assert!(f.warnings.iter().any(|w| w.contains("ELLIPSE")));
    }

    /// Export of a board, then read back.
    fn export(pcb: &Pcb) -> DxfFile {
        let text = crate::output::dxf::write(pcb, &[]).unwrap();
        parse(&text).unwrap()
    }

    #[test]
    fn export_then_reimport_outline_is_exact_for_a_polygon() {
        let mut pcb = demo_pcb();
        let poly: Vec<Pt> = [(0.0, 0.0), (60.0, 0.0), (60.0, 20.0), (30.0, 20.0), (30.0, 40.0), (0.0, 40.0)]
            .iter()
            .map(|(x, y)| [Nm::from_mm(*x), Nm::from_mm(*y)])
            .collect();
        pcb.set_outline(poly.clone()).unwrap();
        let f = export(&pcb);
        // Copper is HATCH, which the reader reports but does not read; the outline is unaffected.
        assert!(f.warnings.iter().all(|w| w.contains("HATCH")), "{:?}", f.warnings);
        let lp = largest_loop(&f.shapes, crate::output::dxf::OUTLINE_LAYER, 0.001).expect("outline loop");
        assert_eq!(lp.len(), poly.len());
        // Re-import into the same board after clearing its outline.
        let mut back = pcb.clone();
        back.outline = None;
        let n = import_outline(&mut back, &f.shapes, crate::output::dxf::OUTLINE_LAYER, 0.001, Placement::default()).unwrap();
        assert_eq!(n, poly.len());
        let got = back.outline.clone().unwrap();
        for (a, b) in got.iter().zip(poly.iter()) {
            assert!((a[0].0 - b[0].0).abs() <= 1000 && (a[1].0 - b[1].0).abs() <= 1000, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn an_outline_away_from_the_origin_exports_y_up_and_reimports_in_place() {
        let mut pcb = demo_pcb();
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let poly = vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)];
        pcb.set_outline(poly.clone()).unwrap();
        let f = export(&pcb);
        // DXF y = largest board y - board y: x keeps 10..70, the bottom edge (y 60) is DXF y 0.
        let mut xs = vec![];
        let mut ys = vec![];
        for s in f.shapes.iter().filter(|s| s.layer().eq_ignore_ascii_case(crate::output::dxf::OUTLINE_LAYER)) {
            if let DxfShape::Path { verts, .. } = s {
                xs.extend(verts.iter().map(|v| v.x));
                ys.extend(verts.iter().map(|v| v.y));
            }
        }
        let span = |v: &[f64]| (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max));
        assert_eq!(span(&xs), (10.0, 70.0));
        assert_eq!(span(&ys), (0.0, 40.0));
        let mut back = pcb.clone();
        import_outline(&mut back, &f.shapes, crate::output::dxf::OUTLINE_LAYER, 0.001, Placement::default()).unwrap();
        let mut got = back.outline.unwrap();
        let mut want = poly;
        got.sort();
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn export_then_reimport_rounded_rectangle_within_a_micron() {
        let mut pcb = demo_pcb();
        pcb.outline = None;
        let (w, h, r) = (pcb.board_w.mm64(), pcb.board_h.mm64(), pcb.corner.mm64());
        let f = export(&pcb);
        let mut back = pcb.clone();
        import_outline(&mut back, &f.shapes, crate::output::dxf::OUTLINE_LAYER, 0.001, Placement::default()).unwrap();
        let got: Vec<[f64; 2]> = back.outline.clone().unwrap().iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect();
        // Every point is on the boundary of the rounded rectangle, within 1 um.
        let corners = [(r, r), (w - r, r), (w - r, h - r), (r, h - r)];
        for p in &got {
            let on_edge = p[0].abs() < 1e-6 || (p[0] - w).abs() < 1e-6 || p[1].abs() < 1e-6 || (p[1] - h).abs() < 1e-6;
            let on_arc = corners.iter().any(|c| {
                let d = (p[0] - c.0).hypot(p[1] - c.1);
                d >= r - 1e-6
                    && d <= r + 1e-6
                    && (p[0] - c.0).signum() * (p[0] - (w / 2.0)).signum() >= 0.0
                    && (p[1] - c.1).signum() * (p[1] - h / 2.0).signum() >= 0.0
            });
            assert!(on_edge || on_arc, "point {p:?} is off the outline");
        }
        // The area is the rectangle less the four corner squares' missing quarter discs.
        let exact = w * h - (4.0 - PI) * r * r;
        let as_verts: Vec<Vertex> = got.iter().map(|p| Vertex { x: p[0], y: p[1], bulge: 0.0 }).collect();
        let poly_area = area(&as_verts);
        assert!((poly_area - exact).abs() < 1e-3, "{poly_area} vs {exact}");
    }

    #[test]
    fn graphics_import_places_lines_arcs_keepouts_and_texts() {
        let mut pcb = demo_pcb();
        let text = file(&format!(
            "{}0\nTEXT\n8\nM\n10\n1\n20\n2\n40\n1.5\n1\nHELLO\n",
            lwpoly("M", true, &[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0), (10.0, 10.0, 0.0), (0.0, 10.0, 0.0)])
        ));
        let f = parse(&text).unwrap();
        let before = (pcb.lines.len(), pcb.keepouts.len(), pcb.texts.len());
        let rep = import_graphics(
            &mut pcb,
            &f.shapes,
            "M",
            Layer::Mechanical(1),
            Nm::from_mm(0.1),
            Placement {
                flip_y: false,
                ..Default::default()
            },
        );
        assert_eq!(rep.lines, 4);
        assert_eq!(rep.texts, 1, "the TEXT on layer M is imported as text");
        assert_eq!(pcb.lines.len(), before.0 + 4);
        assert_eq!(pcb.texts.len(), before.2 + 1);
        let ko = import_graphics(&mut pcb, &f.shapes, "M", Layer::KeepOut, Nm::ZERO, Placement::default());
        assert_eq!(ko.keepouts, 1);
        assert_eq!(pcb.keepouts.len(), before.1 + 1);
    }

    #[test]
    fn offset_and_flip_place_the_outline() {
        let text = file(&lwpoly("OUT", true, &[(0.0, 0.0, 0.0), (10.0, 0.0, 0.0), (10.0, 5.0, 0.0), (0.0, 5.0, 0.0)]));
        let f = parse(&text).unwrap();
        let mut pcb = demo_pcb();
        pcb.outline = None;
        let h = pcb.board_max().1.mm64();
        import_outline(
            &mut pcb,
            &f.shapes,
            "OUT",
            0.001,
            Placement {
                offset: [2.0, 3.0],
                scale: 1.0,
                flip_y: true,
            },
        )
        .unwrap();
        let got = pcb.outline.clone().unwrap();
        // With the mirror, y = h - y, then the offset.
        assert!(got.iter().all(|p| p[0].mm64() >= 2.0 - 1e-6 && p[0].mm64() <= 12.0 + 1e-6));
        assert!(got.iter().any(|p| (p[1].mm64() - (h - 0.0 + 3.0)).abs() < 1e-6), "{got:?}");
    }

    #[test]
    fn unknown_entities_are_reported() {
        let f = parse(&file("0\nHATCH\n8\nX\n0\nLINE\n8\nX\n10\n0\n20\n0\n11\n1\n21\n1\n")).unwrap();
        assert_eq!(f.shapes.len(), 1);
        assert!(f.warnings.iter().any(|w| w.contains("HATCH")), "{:?}", f.warnings);
    }
}
