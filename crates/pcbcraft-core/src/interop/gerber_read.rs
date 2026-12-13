//! Reads Gerber (RS-274X with X2 attributes) and Excellon drill files back into geometry. It checks our own writers (`output::cam_compare`), feeds the CAM render and the
//! `gerber_read` MCP tool. Written from the public Gerber Layer Format Specification and the public
//! Excellon format descriptions.
//!
//! Gerber painting model: objects are painted in file order. A dark object unions into the image, a
//! clear object (LPC) subtracts from it. A region (G36/G37) is the even-odd combination of its
//! contours, so a contour inside another is a hole. Apertures: C, R, O, P with an optional circular
//! hole; macros (AM) with primitives 1, 4, 5, 7, 20, 21, 22, variables and arithmetic; block apertures
//! (AB) and step-and-repeat (SR) replay the objects recorded between their open and close. Arcs are
//! G02/G03 with G75 (multi-quadrant) or G74 (single-quadrant). A stroke (D01 with a non-region
//! aperture) is the sweep of the aperture along the path: the convex hull of the aperture at both
//! ends of each segment.
//!
//! Output is in the file's frame: nanometres, y as written (so our writer's bottom-left origin reads
//! back unchanged). Not handled, and warned: LR rotation, mirrored or scaled layers (LM, LS),
//! non-convex stroke apertures (their hull is used).

use crate::board::geom2d::{self, Polygon, Shape};
use crate::interop::Imported;
use crate::units::{Nm, Pt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::PI;
use std::rc::Rc;

/// A point in the file's frame, nanometres.
pub type V = [f64; 2];

/// Chord error of sampled arcs and circles, nanometres (1 um).
const TOL_NM: f64 = 1_000.0;
const MM_NM: f64 = 1_000_000.0;
const INCH_NM: f64 = 25_400_000.0;
const TAU: f64 = 2.0 * PI;
/// Most warnings kept from one file.
const MAX_WARNINGS: usize = 200;

// ---------------------------------------------------------------- geometry helpers

/// Segments of a sweep of `sweep` radians on a circle of radius `r` (nm) within `TOL_NM`.
fn steps_for(r: f64, sweep: f64) -> usize {
    let step = if r > TOL_NM { 2.0 * (1.0 - TOL_NM / r).acos() } else { PI / 2.0 };
    ((sweep.abs() / step).ceil() as usize).clamp(2, 1 << 16)
}

/// Points on a circle of radius `r` about `c`, from angle `a0` over `sweep` radians, both ends included.
fn arc_pts(c: V, r: f64, a0: f64, sweep: f64) -> Vec<V> {
    let n = steps_for(r, sweep);
    (0..=n)
        .map(|k| {
            let a = a0 + sweep * k as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

fn circle_ring(c: V, r: f64) -> Vec<V> {
    let mut p = arc_pts(c, r, 0.0, TAU);
    p.pop();
    p
}

fn dist(a: V, b: V) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Convex hull (Andrew's monotone chain) of a point set, counter-clockwise, no repeated point.
fn hull(mut pts: Vec<V>) -> Vec<V> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: V, a: V, b: V| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut lo: Vec<V> = Vec::new();
    for &p in &pts {
        while lo.len() >= 2 && cross(lo[lo.len() - 2], lo[lo.len() - 1], p) <= 0.0 {
            lo.pop();
        }
        lo.push(p);
    }
    let mut up: Vec<V> = Vec::new();
    for &p in pts.iter().rev() {
        while up.len() >= 2 && cross(up[up.len() - 2], up[up.len() - 1], p) <= 0.0 {
            up.pop();
        }
        up.push(p);
    }
    lo.pop();
    up.pop();
    lo.extend(up);
    lo
}

fn to_pt(p: V) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

/// A ring as a one-polygon shape (a repeated closing point is dropped; fewer than 3 points is empty).
fn ring_shape(ring: &[V]) -> Shape {
    let mut r: Vec<V> = ring.to_vec();
    while r.len() > 1 && r.last() == r.first() {
        r.pop();
    }
    if r.len() < 3 {
        return vec![];
    }
    vec![Polygon {
        outer: r.iter().map(|p| to_pt(*p)).collect(),
        holes: vec![],
    }]
}

/// The shape moved by (dx, dy) nanometres.
fn shift(s: &Shape, dx: f64, dy: f64) -> Shape {
    let (dx, dy) = (dx.round() as i64, dy.round() as i64);
    let mv = |r: &Vec<Pt>| r.iter().map(|q| [Nm(q[0].0 + dx), Nm(q[1].0 + dy)]).collect::<Vec<Pt>>();
    s.iter()
        .map(|p| Polygon {
            outer: mv(&p.outer),
            holes: p.holes.iter().map(mv).collect(),
        })
        .collect()
}

/// Symmetric difference of two shapes.
fn xor(a: &Shape, b: &Shape) -> Shape {
    if a.is_empty() {
        return b.clone();
    }
    if b.is_empty() {
        return a.clone();
    }
    geom2d::difference(&geom2d::union(a, b), &geom2d::intersection(a, b))
}

/// Points of `ring` turned by `deg` degrees about the origin.
fn rot_pts(ring: Vec<V>, deg: f64) -> Vec<V> {
    if deg == 0.0 {
        return ring;
    }
    let (s, c) = deg.to_radians().sin_cos();
    ring.into_iter().map(|p| [p[0] * c - p[1] * s, p[0] * s + p[1] * c]).collect()
}

fn rect_ring(w: f64, h: f64) -> Vec<V> {
    vec![[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]]
}

fn obround_ring(w: f64, h: f64) -> Vec<V> {
    let r = w.min(h) / 2.0;
    let d = (w.max(h) - w.min(h)) / 2.0;
    let (c1, c2) = if w >= h { ([-d, 0.0], [d, 0.0]) } else { ([0.0, -d], [0.0, d]) };
    let mut pts = circle_ring(c1, r);
    pts.extend(circle_ring(c2, r));
    hull(pts)
}

// ---------------------------------------------------------------- painting

/// One painted object of a block or step-and-repeat, in its own frame.
#[derive(Clone)]
struct Paint {
    dark: bool,
    shape: Shape,
}

/// The image built so far. Dark objects gather in `pending` and are merged in one boolean pass when
/// a clear object or the end of the file needs the whole image.
#[derive(Default)]
struct Canvas {
    acc: Shape,
    pending: Shape,
}

impl Canvas {
    fn paint(&mut self, dark: bool, s: Shape) {
        if s.is_empty() {
            return;
        }
        if dark {
            self.pending.extend(s);
            if self.pending.len() >= 2048 {
                self.flush();
            }
        } else {
            self.flush();
            self.acc = geom2d::difference(&self.acc, &s);
        }
    }

    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.acc);
        all.append(&mut self.pending);
        self.acc = geom2d::normalize(&all);
    }
}

/// A block or step-and-repeat being recorded.
enum Rec {
    Block { code: u32, items: Vec<Paint> },
    Step { x: u32, y: u32, i: f64, j: f64, items: Vec<Paint> },
}

/// An aperture: its flash shape (local, centred on 0) and its outline for strokes, or a block.
enum Ap {
    Shape { local: Shape, outline: Vec<V> },
    Block(Vec<Paint>),
}

// ---------------------------------------------------------------- Gerber

/// What a Gerber file says about itself, counted while it is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GerberAttrs {
    /// Every `TF` attribute as (name, fields), in file order.
    pub file: Vec<(String, Vec<String>)>,
    /// `TF.FileFunction` text (e.g. "Copper,L1,Top").
    pub function: Option<String>,
    /// `TF.FilePolarity`.
    pub polarity: Option<String>,
    /// Objects per aperture function (`TA.AperFunction` in force); "" when none.
    pub objects_by_function: BTreeMap<String, usize>,
    /// Net names (`TO.N`) on objects.
    pub nets: BTreeSet<String>,
    /// Component references (`TO.C`) on objects.
    pub components: BTreeSet<String>,
    /// Pin references (`TO.P`) seen.
    pub pins: usize,
    /// Aperture definitions (`AD`) and block definitions (`AB`).
    pub apertures: usize,
    /// Aperture macro names (`AM`).
    pub macros: Vec<String>,
}

/// One Gerber file as geometry in the file frame, with its attribute summary.
#[derive(Clone, Debug, Default)]
pub struct GerberFile {
    pub shape: Shape,
    pub attrs: GerberAttrs,
    /// Objects drawn: flashes, strokes (one per D01 command) and regions.
    pub objects: usize,
}

impl GerberFile {
    /// Bounding box (min, max) of the shape in nanometres, or None when it is empty.
    pub fn bbox(&self) -> Option<(V, V)> {
        let mut min = [f64::MAX; 2];
        let mut max = [f64::MIN; 2];
        for p in &self.shape {
            for q in std::iter::once(&p.outer).chain(p.holes.iter()) {
                for pt in q {
                    min[0] = min[0].min(pt[0].0 as f64);
                    min[1] = min[1].min(pt[1].0 as f64);
                    max[0] = max[0].max(pt[0].0 as f64);
                    max[1] = max[1].max(pt[1].0 as f64);
                }
            }
        }
        (min[0] <= max[0]).then_some((min, max))
    }

    /// Area in mm² (outer rings minus holes).
    pub fn area_mm2(&self) -> f64 {
        geom2d::area_mm2(&self.shape)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interp {
    Linear,
    Cw,
    Ccw,
}

enum Tok {
    /// Extended command (between `%` marks), without the marks.
    Ext(String),
    /// Word block (up to `*`).
    Word(String),
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(s) = rest.strip_prefix('%') {
            match s.find('%') {
                Some(end) => {
                    out.push(Tok::Ext(s[..end].to_string()));
                    rest = &s[end + 1..];
                }
                None => {
                    out.push(Tok::Ext(s.to_string()));
                    break;
                }
            }
        } else {
            match rest.find('*') {
                Some(end) => {
                    let w = rest[..end].trim();
                    if !w.is_empty() {
                        out.push(Tok::Word(w.to_string()));
                    }
                    rest = &rest[end + 1..];
                }
                None => {
                    let w = rest.trim();
                    if !w.is_empty() {
                        out.push(Tok::Word(w.to_string()));
                    }
                    break;
                }
            }
        }
    }
    out
}

/// Letter and value pairs of a block: "X100Y-5.5D01" gives X/100, Y/-5.5, D/01. Letters are upper case.
fn words(s: &str) -> Vec<(char, String)> {
    let mut out: Vec<(char, String)> = Vec::new();
    for c in s.chars() {
        if c.is_ascii_alphabetic() {
            out.push((c.to_ascii_uppercase(), String::new()));
        } else if let Some((_, v)) = out.last_mut() {
            if !c.is_whitespace() {
                v.push(c);
            }
        }
    }
    out
}

/// A coordinate or distance text in file units to a number of file units: `dec` decimals, `total`
/// digits. `pad_right` means trailing zeros were left out (Gerber FS T, Excellon LZ), so the digits
/// are padded on the right; otherwise leading zeros were left out and the digits are already aligned.
fn parse_num(s: &str, dec: u32, total: u32, pad_right: bool) -> Option<f64> {
    if s.contains('.') {
        return s.parse::<f64>().ok();
    }
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if digits.is_empty() {
        return None;
    }
    let mut v = digits.parse::<i64>().ok()? as f64;
    if pad_right {
        v *= 10f64.powi(total.saturating_sub(digits.len() as u32) as i32);
    }
    let v = v / 10f64.powi(dec as i32);
    Some(if neg { -v } else { v })
}

/// Values of a macro expression: + - x / ( ), numbers and $n variables.
struct Ex<'a> {
    c: &'a [char],
    i: usize,
    vars: &'a HashMap<u32, f64>,
}

impl Ex<'_> {
    fn expr(&mut self) -> Result<f64, String> {
        let mut v = self.term()?;
        while let Some(&op) = self.c.get(self.i) {
            if op != '+' && op != '-' {
                break;
            }
            self.i += 1;
            let r = self.term()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Ok(v)
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut v = self.factor()?;
        while let Some(&op) = self.c.get(self.i) {
            if op != 'x' && op != 'X' && op != '/' {
                break;
            }
            self.i += 1;
            let r = self.factor()?;
            v = if op == '/' {
                if r == 0.0 {
                    return Err("division by zero in a macro".into());
                }
                v / r
            } else {
                v * r
            };
        }
        Ok(v)
    }

    fn factor(&mut self) -> Result<f64, String> {
        match self.c.get(self.i).copied() {
            Some('+') => {
                self.i += 1;
                self.factor()
            }
            Some('-') => {
                self.i += 1;
                Ok(-self.factor()?)
            }
            Some('(') => {
                self.i += 1;
                let v = self.expr()?;
                if self.c.get(self.i) != Some(&')') {
                    return Err("missing ')' in a macro".into());
                }
                self.i += 1;
                Ok(v)
            }
            Some('$') => {
                self.i += 1;
                let start = self.i;
                while self.c.get(self.i).is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
                let n: u32 = self.c[start..self.i].iter().collect::<String>().parse().map_err(|_| "bad macro variable")?;
                self.vars.get(&n).copied().ok_or_else(|| format!("macro variable ${n} is not set"))
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let start = self.i;
                while self.c.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                    self.i += 1;
                }
                self.c[start..self.i]
                    .iter()
                    .collect::<String>()
                    .parse::<f64>()
                    .map_err(|_| "bad number in a macro".into())
            }
            _ => Err("bad expression in a macro".into()),
        }
    }
}

fn eval_expr(s: &str, vars: &HashMap<u32, f64>) -> Result<f64, String> {
    let chars: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    let mut e = Ex { c: &chars, i: 0, vars };
    let v = e.expr()?;
    if e.i != chars.len() {
        return Err(format!("bad expression '{s}'"));
    }
    Ok(v)
}

/// One aperture macro primitive: its shape, whether it is dark, and its outline points.
fn primitive(code: u32, p: &[f64], s: f64) -> Result<(Shape, bool, Vec<V>), String> {
    let at = |k: usize| p.get(k).copied().ok_or_else(|| format!("macro primitive {code} needs parameter {}", k + 1));
    let done = |ring: Vec<V>, dark: bool| (ring_shape(&ring), dark, ring);
    match code {
        1 => {
            let dark = at(0)? >= 0.5;
            let ring = circle_ring([at(2)? * s, at(3)? * s], at(1)? * s / 2.0);
            Ok(done(ring, dark))
        }
        4 => {
            let dark = at(0)? >= 0.5;
            let n = at(1)?.max(0.0) as usize;
            let mut pts: Vec<V> = Vec::with_capacity(n + 1);
            for k in 0..=n {
                pts.push([at(2 + 2 * k)? * s, at(3 + 2 * k)? * s]);
            }
            let rot = at(4 + 2 * n)?;
            if pts.len() > 1 && pts.first() == pts.last() {
                pts.pop();
            }
            Ok(done(rot_pts(pts, rot), dark))
        }
        5 => {
            let dark = at(0)? >= 0.5;
            let n = at(1)?.max(3.0) as usize;
            let (c, d, rot) = ([at(2)? * s, at(3)? * s], at(4)? * s, at(5)?);
            let ring = (0..n)
                .map(|k| {
                    let a = (rot + 360.0 * k as f64 / n as f64).to_radians();
                    [c[0] + d / 2.0 * a.cos(), c[1] + d / 2.0 * a.sin()]
                })
                .collect();
            Ok(done(ring, dark))
        }
        7 => {
            let c = [at(0)? * s, at(1)? * s];
            let (od, id, gap, rot) = (at(2)? * s, at(3)? * s, at(4)? * s, at(5)?);
            let outer = circle_ring(c, od / 2.0);
            let mut shape = geom2d::difference(&ring_shape(&outer), &ring_shape(&circle_ring(c, id / 2.0)));
            let arm = od * 1.2;
            for (w, h) in [(arm, gap), (gap, arm)] {
                let bar: Vec<V> = rot_pts(rect_ring(w, h), rot).into_iter().map(|q| [q[0] + c[0], q[1] + c[1]]).collect();
                shape = geom2d::difference(&shape, &ring_shape(&bar));
            }
            Ok((shape, true, outer))
        }
        20 => {
            let dark = at(0)? >= 0.5;
            let w = at(1)? * s;
            let (a, b) = ([at(2)? * s, at(3)? * s], [at(4)? * s, at(5)? * s]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy).max(1e-9);
            let (nx, ny) = (-dy / len * w / 2.0, dx / len * w / 2.0);
            let ring = vec![[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]];
            Ok(done(rot_pts(ring, at(6)?), dark))
        }
        21 => {
            let dark = at(0)? >= 0.5;
            let (w, h, c) = (at(1)? * s, at(2)? * s, [at(3)? * s, at(4)? * s]);
            let ring: Vec<V> = rect_ring(w, h).into_iter().map(|q| [q[0] + c[0], q[1] + c[1]]).collect();
            Ok(done(rot_pts(ring, at(5)?), dark))
        }
        22 => {
            let dark = at(0)? >= 0.5;
            let (w, h, x, y) = (at(1)? * s, at(2)? * s, at(3)? * s, at(4)? * s);
            let ring = vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
            Ok(done(rot_pts(ring, at(5)?), dark))
        }
        other => Err(format!("macro primitive {other} is not supported")),
    }
}

/// An aperture macro instance: its local shape (after its primitives in order) and its outline.
fn eval_macro(body: &[String], params: &[f64], s: f64) -> Result<(Shape, Vec<V>), String> {
    let mut vars: HashMap<u32, f64> = params.iter().enumerate().map(|(k, v)| (k as u32 + 1, *v)).collect();
    let mut acc: Shape = vec![];
    let mut cloud: Vec<V> = vec![];
    for line in body {
        let line = line.trim();
        if line.is_empty() || line.starts_with('0') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('$') {
            let (lhs, rhs) = rest.split_once('=').ok_or("macro variable without '='")?;
            let idx: u32 = lhs.trim().parse().map_err(|_| "bad macro variable")?;
            let val = eval_expr(rhs, &vars)?;
            vars.insert(idx, val);
            continue;
        }
        let (code, rest) = line.split_once(',').unwrap_or((line, ""));
        let code: u32 = code.trim().parse().map_err(|_| format!("bad macro primitive '{line}'"))?;
        let p: Vec<f64> = rest
            .split(',')
            .filter(|e| !e.trim().is_empty())
            .map(|e| eval_expr(e, &vars))
            .collect::<Result<_, _>>()?;
        let (prim, dark, pts) = primitive(code, &p, s)?;
        if dark {
            cloud.extend(pts);
            acc = geom2d::union(&acc, &prim);
        } else {
            acc = geom2d::difference(&acc, &prim);
        }
    }
    Ok((acc, hull(cloud)))
}

/// A standard aperture (C, R, O, P) with its optional circular hole: flash shape and outline.
/// `v` holds the raw parameters in file units, `s` is nanometres per file unit.
fn std_ap(name: &str, v: &[f64], s: f64) -> Option<(Shape, Vec<V>)> {
    let g = |k: usize| v.get(k).map(|x| x * s);
    let (ring, hole) = match name {
        "C" => (circle_ring([0.0, 0.0], g(0)? / 2.0), g(1)),
        "R" => (rect_ring(g(0)?, g(1)?), g(2)),
        "O" => (obround_ring(g(0)?, g(1)?), g(2)),
        "P" => {
            let d = g(0)?;
            let n = *v.get(1)? as usize;
            if !(3..=64).contains(&n) {
                return None;
            }
            let rot = v.get(2).copied().unwrap_or(0.0);
            let ring: Vec<V> = (0..n)
                .map(|k| {
                    let a = (rot + 360.0 * k as f64 / n as f64).to_radians();
                    [d / 2.0 * a.cos(), d / 2.0 * a.sin()]
                })
                .collect();
            (ring, g(3))
        }
        _ => return None,
    };
    let mut local = ring_shape(&ring);
    if let Some(h) = hole.filter(|h| *h > 0.0) {
        local = geom2d::difference(&local, &ring_shape(&circle_ring([0.0, 0.0], h / 2.0)));
    }
    Some((local, hull(ring)))
}

/// Gerber reader state.
struct Gb {
    scale: f64,
    dec: [u32; 2],
    total: [u32; 2],
    pad_right: bool,
    absolute: bool,
    interp: Interp,
    multi: bool,
    region: bool,
    contour: Vec<V>,
    contours: Vec<Vec<V>>,
    cur: V,
    last_d: u32,
    dark: bool,
    ap: Option<u32>,
    apertures: HashMap<u32, Rc<Ap>>,
    /// Aperture function (`TA.AperFunction`) in force when each aperture was defined.
    ap_func: HashMap<u32, String>,
    macros: HashMap<String, Vec<String>>,
    canvas: Canvas,
    recs: Vec<Rec>,
    func: Option<String>,
    net: Option<String>,
    comp: Option<String>,
    ended: bool,
    out: GerberFile,
    warns: Vec<String>,
}

impl Gb {
    fn new() -> Gb {
        Gb {
            scale: MM_NM,
            dec: [5, 5],
            total: [7, 7],
            pad_right: false,
            absolute: true,
            interp: Interp::Linear,
            multi: true,
            region: false,
            contour: vec![],
            contours: vec![],
            cur: [0.0; 2],
            last_d: 0,
            dark: true,
            ap: None,
            apertures: HashMap::new(),
            ap_func: HashMap::new(),
            macros: HashMap::new(),
            canvas: Canvas::default(),
            recs: vec![],
            func: None,
            net: None,
            comp: None,
            ended: false,
            out: GerberFile::default(),
            warns: vec![],
        }
    }

    fn warn(&mut self, s: impl Into<String>) {
        if self.warns.len() < MAX_WARNINGS {
            self.warns.push(s.into());
        }
    }

    fn num(&self, s: &str, axis: usize) -> Option<f64> {
        parse_num(s, self.dec[axis], self.total[axis], self.pad_right).map(|v| v * self.scale)
    }

    /// Paints into the innermost recording, or onto the image.
    fn emit(&mut self, dark: bool, s: Shape) {
        if s.is_empty() {
            return;
        }
        match self.recs.last_mut() {
            Some(Rec::Block { items, .. }) | Some(Rec::Step { items, .. }) => items.push(Paint { dark, shape: s }),
            None => self.canvas.paint(dark, s),
        }
    }

    /// Replays recorded objects moved by (dx, dy).
    fn replay(&mut self, items: &[Paint], dx: f64, dy: f64) {
        for p in items {
            let s = shift(&p.shape, dx, dy);
            self.emit(p.dark, s);
        }
    }

    /// Counts one object for the attribute summary.
    fn object(&mut self, func: &str) {
        self.out.objects += 1;
        *self.out.attrs.objects_by_function.entry(func.to_string()).or_insert(0) += 1;
        if let Some(n) = &self.net {
            self.out.attrs.nets.insert(n.clone());
        }
        if let Some(c) = &self.comp {
            self.out.attrs.components.insert(c.clone());
        }
    }

    fn finish(mut self) -> Imported<GerberFile> {
        if self.region {
            self.warn("region not closed (G37 missing)");
            self.end_region();
        }
        while let Some(rec) = self.recs.pop() {
            self.warn("block or step-and-repeat not closed");
            let items = match rec {
                Rec::Block { items, .. } | Rec::Step { items, .. } => items,
            };
            self.replay(&items, 0.0, 0.0);
        }
        let mut canvas = std::mem::take(&mut self.canvas);
        canvas.flush();
        self.out.shape = canvas.acc;
        Imported {
            value: self.out,
            warnings: self.warns,
        }
    }

    fn ext(&mut self, body: &str) {
        let body = body.trim();
        if let Some(m) = body.strip_prefix("AM") {
            self.macro_def(m);
            return;
        }
        for c in body.split('*') {
            let c = c.trim();
            if !c.is_empty() {
                self.ext_one(c);
            }
        }
    }

    fn ext_one(&mut self, c: &str) {
        if c == "MOMM" {
            self.scale = MM_NM;
        } else if c == "MOIN" {
            self.scale = INCH_NM;
        } else if c.starts_with("FS") {
            self.set_format(c);
        } else if let Some(b) = c.strip_prefix("AD") {
            self.add_aperture(b);
        } else if c == "LPD" {
            self.dark = true;
        } else if c == "LPC" {
            self.dark = false;
        } else if let Some(a) = c.strip_prefix("TF.") {
            self.file_attr(a);
        } else if let Some(a) = c.strip_prefix("TA.") {
            if let Some(v) = a.strip_prefix("AperFunction,") {
                self.func = Some(v.to_string());
            }
        } else if let Some(a) = c.strip_prefix("TO.") {
            self.object_attr(a);
        } else if c == "TD" {
            self.net = None;
            self.comp = None;
            self.func = None;
        } else if c == "TD.AperFunction" {
            self.func = None;
        } else if c == "TD.N" {
            self.net = None;
        } else if c == "TD.C" {
            self.comp = None;
        } else if let Some(s) = c.strip_prefix("SR") {
            self.step(s);
        } else if let Some(s) = c.strip_prefix("AB") {
            self.block(s);
        } else if c.starts_with("LR") && c != "LR0" || c.starts_with("LM") && c != "LM N" && c != "LMN" || c.starts_with("LS") && c != "LS1" {
            self.warn(format!("%{c}% (layer transform) is not applied"));
        } else if ["IN", "LN", "IP", "IR", "OF", "SF", "MI", "AS", "PF", "LM", "LR", "LS"]
            .iter()
            .any(|p| c.starts_with(p))
        {
            // Names and offsets of the file: nothing to paint.
        } else {
            self.warn(format!("%{c}% is not supported"));
        }
    }

    fn file_attr(&mut self, a: &str) {
        let (name, rest) = a.split_once(',').unwrap_or((a, ""));
        let fields: Vec<String> = rest.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
        match name {
            "FileFunction" => self.out.attrs.function = Some(rest.to_string()),
            "FilePolarity" => self.out.attrs.polarity = Some(rest.to_string()),
            _ => {}
        }
        self.out.attrs.file.push((name.to_string(), fields));
    }

    fn object_attr(&mut self, a: &str) {
        if let Some(v) = a.strip_prefix("N,") {
            self.net = Some(v.to_string());
        } else if let Some(v) = a.strip_prefix("C,") {
            self.comp = Some(v.to_string());
        } else if a.starts_with("P,") {
            self.out.attrs.pins += 1;
        }
    }

    fn set_format(&mut self, c: &str) {
        let s = &c[2..];
        self.pad_right = s.starts_with('T');
        let (Some(xi), Some(yi)) = (s.find('X'), s.find('Y')) else {
            self.warn(format!("%{c}% has no X and Y"));
            return;
        };
        let xd: Vec<u32> = s[xi + 1..yi].chars().filter_map(|ch| ch.to_digit(10)).collect();
        let yd: Vec<u32> = s[yi + 1..].chars().filter_map(|ch| ch.to_digit(10)).collect();
        if xd.len() == 2 {
            self.total[0] = xd[0] + xd[1];
            self.dec[0] = xd[1];
        }
        if yd.len() == 2 {
            self.total[1] = yd[0] + yd[1];
            self.dec[1] = yd[1];
        }
    }

    fn add_aperture(&mut self, body: &str) {
        let rest = body.trim_start_matches('D');
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(code) = digits.parse::<u32>() else {
            self.warn(format!("bad aperture definition D{rest}"));
            return;
        };
        let tail = &rest[digits.len()..];
        let (name, params) = tail.split_once(',').unwrap_or((tail, ""));
        let vals: Vec<f64> = params.split('X').filter_map(|p| p.trim().parse::<f64>().ok()).collect();
        let built = if let Some(b) = self.macros.get(name).cloned() {
            match eval_macro(&b, &vals, self.scale) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.warn(format!("aperture D{code} ({name}): {e}"));
                    None
                }
            }
        } else {
            match std_ap(name, &vals, self.scale) {
                Some(v) => Some(v),
                None => {
                    self.warn(format!("aperture D{code}: shape '{name}' or its parameters are not supported"));
                    None
                }
            }
        };
        if let Some((local, outline)) = built {
            self.ap_func.insert(code, self.func.clone().unwrap_or_default());
            self.apertures.insert(code, Rc::new(Ap::Shape { local, outline }));
            self.out.attrs.apertures += 1;
        }
    }

    fn macro_def(&mut self, m: &str) {
        let mut parts = m.split('*');
        let name = parts.next().unwrap_or("").trim().to_string();
        let body: Vec<String> = parts.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        self.out.attrs.macros.push(name.clone());
        self.macros.insert(name, body);
    }

    fn block(&mut self, s: &str) {
        if s.is_empty() {
            match self.recs.pop() {
                Some(Rec::Block { code, items }) => {
                    self.ap_func.insert(code, self.func.clone().unwrap_or_default());
                    self.apertures.insert(code, Rc::new(Ap::Block(items)));
                    self.out.attrs.apertures += 1;
                }
                Some(other) => {
                    self.recs.push(other);
                    self.warn("AB closes while a step-and-repeat is open");
                }
                None => self.warn("AB closes a block that was not opened"),
            }
        } else {
            match s.trim_start_matches('D').parse::<u32>() {
                Ok(code) => self.recs.push(Rec::Block { code, items: vec![] }),
                Err(_) => self.warn(format!("bad block aperture AB{s}")),
            }
        }
    }

    fn step(&mut self, s: &str) {
        if let Some(Rec::Step { .. }) = self.recs.last() {
            if let Some(Rec::Step { x, y, i, j, items }) = self.recs.pop() {
                for ix in 0..x {
                    for iy in 0..y {
                        self.replay(&items, ix as f64 * i, iy as f64 * j);
                    }
                }
            }
            return;
        }
        let (mut x, mut y, mut i, mut j) = (1u32, 1u32, 0.0, 0.0);
        for (c, v) in words(s) {
            match c {
                'X' => x = v.parse().unwrap_or(1),
                'Y' => y = v.parse().unwrap_or(1),
                'I' => i = v.parse::<f64>().unwrap_or(0.0) * self.scale,
                'J' => j = v.parse::<f64>().unwrap_or(0.0) * self.scale,
                _ => {}
            }
        }
        self.recs.push(Rec::Step {
            x: x.max(1),
            y: y.max(1),
            i,
            j,
            items: vec![],
        });
    }

    fn word(&mut self, w: &str) {
        let t = w.trim_start();
        if t.starts_with("G04") || t.starts_with("G4 ") {
            return;
        }
        let (mut x, mut y, mut i, mut j) = (None::<String>, None::<String>, None::<String>, None::<String>);
        let mut d: Option<u32> = None;
        for (c, v) in words(t) {
            match c {
                'G' => self.g_code(v.parse().unwrap_or(u32::MAX)),
                'X' => x = Some(v),
                'Y' => y = Some(v),
                'I' => i = Some(v),
                'J' => j = Some(v),
                'D' => d = v.parse().ok(),
                'M' if v.parse::<u32>().ok() == Some(2) => self.ended = true,
                _ => {}
            }
        }
        if x.is_none() && y.is_none() && d.is_none() {
            return;
        }
        let code = d.unwrap_or(self.last_d);
        if code == 0 {
            self.warn("coordinates before any D code");
            return;
        }
        if code >= 10 {
            self.ap = Some(code);
            return;
        }
        let nx = match &x {
            Some(s) => match self.num(s, 0) {
                Some(v) if self.absolute => v,
                Some(v) => self.cur[0] + v,
                None => self.cur[0],
            },
            None => self.cur[0],
        };
        let ny = match &y {
            Some(s) => match self.num(s, 1) {
                Some(v) if self.absolute => v,
                Some(v) => self.cur[1] + v,
                None => self.cur[1],
            },
            None => self.cur[1],
        };
        let to = [nx, ny];
        self.last_d = code;
        match code {
            1 => {
                let io = i.and_then(|s| self.num(&s, 0)).unwrap_or(0.0);
                let jo = j.and_then(|s| self.num(&s, 1)).unwrap_or(0.0);
                self.draw(to, io, jo);
            }
            2 => self.move_to(to),
            3 => self.flash(to),
            _ => self.warn(format!("D{code} is not supported")),
        }
    }

    fn g_code(&mut self, g: u32) {
        match g {
            1 => self.interp = Interp::Linear,
            2 => self.interp = Interp::Cw,
            3 => self.interp = Interp::Ccw,
            36 => {
                self.region = true;
                self.contour.clear();
                self.contours.clear();
            }
            37 => self.end_region(),
            74 => self.multi = false,
            75 => self.multi = true,
            90 => self.absolute = true,
            91 => self.absolute = false,
            54 | 70 | 71 => {}
            _ => self.warn(format!("G{g} is not supported")),
        }
    }

    /// Centre of a single-quadrant arc: the one of the four sign choices whose distances to both
    /// ends agree best.
    fn single_center(from: V, to: V, io: f64, jo: f64) -> V {
        let mut best = [from[0] + io.abs(), from[1] + jo.abs()];
        let mut best_err = f64::MAX;
        for sx in [1.0, -1.0] {
            for sy in [1.0, -1.0] {
                let c = [from[0] + sx * io.abs(), from[1] + sy * jo.abs()];
                let err = (dist(c, from) - dist(c, to)).abs();
                if err < best_err {
                    best_err = err;
                    best = c;
                }
            }
        }
        best
    }

    /// Points of the arc from `from` to `to`, both included, sampled within `TOL_NM`.
    fn arc(&self, from: V, to: V, io: f64, jo: f64, ccw: bool) -> Vec<V> {
        let center = if self.multi {
            [from[0] + io, from[1] + jo]
        } else {
            Self::single_center(from, to, io, jo)
        };
        let r = dist(center, from);
        if r < 1.0 {
            return vec![from, to];
        }
        let a0 = (from[1] - center[1]).atan2(from[0] - center[0]);
        let a1 = (to[1] - center[1]).atan2(to[0] - center[0]);
        let sweep = if dist(from, to) < 1.0 {
            if ccw {
                TAU
            } else {
                -TAU
            }
        } else if ccw {
            (a1 - a0).rem_euclid(TAU)
        } else {
            -((a0 - a1).rem_euclid(TAU))
        };
        let n = steps_for(r, sweep);
        (0..=n)
            .map(|k| {
                if k == 0 {
                    from
                } else if k == n {
                    to
                } else {
                    let a = a0 + sweep * k as f64 / n as f64;
                    [center[0] + r * a.cos(), center[1] + r * a.sin()]
                }
            })
            .collect()
    }

    fn draw(&mut self, to: V, io: f64, jo: f64) {
        let from = self.cur;
        let pts = match self.interp {
            Interp::Linear => vec![from, to],
            Interp::Cw => self.arc(from, to, io, jo, false),
            Interp::Ccw => self.arc(from, to, io, jo, true),
        };
        if self.region {
            if self.contour.is_empty() {
                self.contour.push(from);
            }
            self.contour.extend_from_slice(&pts[1..]);
        } else {
            self.stroke(&pts);
        }
        self.cur = to;
    }

    /// Sweeps the current aperture along `pts`: one object.
    fn stroke(&mut self, pts: &[V]) {
        let Some(code) = self.ap else {
            self.warn("draw without an aperture");
            return;
        };
        let Some(ap) = self.apertures.get(&code).cloned() else {
            self.warn(format!("aperture D{code} is not defined"));
            return;
        };
        let Ap::Shape { outline, .. } = &*ap else {
            self.warn(format!("draw with block aperture D{code} is not supported"));
            return;
        };
        let func = self.ap_func.get(&code).cloned().unwrap_or_default();
        self.object(&func);
        let dark = self.dark;
        for seg in pts.windows(2) {
            let mut cloud = Vec::with_capacity(outline.len() * 2);
            for p in outline {
                cloud.push([p[0] + seg[0][0], p[1] + seg[0][1]]);
                cloud.push([p[0] + seg[1][0], p[1] + seg[1][1]]);
            }
            let s = ring_shape(&hull(cloud));
            self.emit(dark, s);
        }
    }

    fn move_to(&mut self, to: V) {
        if self.region {
            let c = std::mem::take(&mut self.contour);
            if c.len() >= 2 {
                self.contours.push(c);
            }
        }
        self.cur = to;
    }

    fn flash(&mut self, at: V) {
        self.cur = at;
        if self.region {
            self.warn("flash inside a region");
            return;
        }
        let Some(code) = self.ap else {
            self.warn("flash without an aperture");
            return;
        };
        let Some(ap) = self.apertures.get(&code).cloned() else {
            self.warn(format!("aperture D{code} is not defined"));
            return;
        };
        let func = self.ap_func.get(&code).cloned().unwrap_or_default();
        self.object(&func);
        match &*ap {
            Ap::Shape { local, .. } => {
                let s = shift(local, at[0], at[1]);
                let dark = self.dark;
                self.emit(dark, s);
            }
            Ap::Block(items) => self.replay(items, at[0], at[1]),
        }
    }

    /// Closes the region: the even-odd combination of its contours, painted with the polarity in force.
    fn end_region(&mut self) {
        let c = std::mem::take(&mut self.contour);
        if c.len() >= 2 {
            self.contours.push(c);
        }
        let contours = std::mem::take(&mut self.contours);
        self.region = false;
        let mut s: Shape = vec![];
        for c in &contours {
            s = xor(&s, &ring_shape(c));
        }
        if s.is_empty() {
            return;
        }
        let func = self.func.clone().unwrap_or_default();
        self.object(&func);
        let dark = self.dark;
        self.emit(dark, s);
    }
}

/// Reads a Gerber file (RS-274X, X2 attributes included) into geometry in the file frame.
pub fn read_gerber(text: &str) -> Imported<GerberFile> {
    let mut g = Gb::new();
    for t in tokens(text) {
        if g.ended {
            break;
        }
        match t {
            Tok::Ext(b) => g.ext(&b),
            Tok::Word(w) => g.word(&w),
        }
    }
    g.finish()
}

// ---------------------------------------------------------------- Excellon

/// One drilled hole (a round hole, or a routed slot when `end` is set), in the file frame, nm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillHit {
    pub x: i64,
    pub y: i64,
    pub dia: i64,
    pub tool: u32,
    pub end: Option<(i64, i64)>,
}

/// A routed path (M15 ... M16) cut with a tool of diameter `dia`, nm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillRoute {
    pub pts: Vec<(i64, i64)>,
    pub dia: i64,
    pub tool: u32,
}

/// One Excellon drill file.
#[derive(Clone, Debug, Default)]
pub struct DrillFile {
    pub holes: Vec<DrillHit>,
    pub routes: Vec<DrillRoute>,
    /// Tool number to diameter in nm.
    pub tools: BTreeMap<u32, i64>,
    pub inch: bool,
    /// `TF.FileFunction` from the `; #@!` comments, when present.
    pub function: Option<String>,
    /// Plating from the file function (`Plated` true, `NonPlated` false).
    pub plated: Option<bool>,
    /// Comment lines (without the `;`).
    pub comments: Vec<String>,
}

/// Reads an Excellon drill file: header (METRIC/INCH, LZ/TZ, tool definitions), drills, G85 slots,
/// G00/G01 moves and routed paths (M15 starts a path, M16 ends it). Coordinates are in the file frame.
/// A decimal point in a number is taken as written; without one the digits follow the zero
/// suppression (TZ by default) and 3.3 metric or 2.4 inch digits.
pub fn read_excellon(text: &str) -> Imported<DrillFile> {
    let mut f = DrillFile::default();
    let mut warns: Vec<String> = Vec::new();
    let mut scale = MM_NM;
    let mut dec = 3u32;
    let mut pad_right = false;
    let mut absolute = true;
    let mut move_only = false;
    let mut tool = 0u32;
    let mut cur = [0f64; 2];
    let mut routing: Option<(Vec<V>, i64, u32)> = None;
    let mut ended = false;
    let num = |s: &str, scale: f64, dec: u32, pad_right: bool| parse_num(s, dec, 6, pad_right).map(|v| v * scale);

    for raw in text.lines() {
        if ended {
            break;
        }
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(c) = line.strip_prefix(';') {
            let c = c.trim();
            if let Some(func) = c.strip_prefix("#@! TF.FileFunction,") {
                f.function = Some(func.to_string());
                f.plated = if func.contains("NonPlated") {
                    Some(false)
                } else if func.contains("Plated") {
                    Some(true)
                } else {
                    None
                };
            }
            f.comments.push(c.to_string());
            continue;
        }
        if line == "%" || line == "M48" || line.starts_with("FMAT") {
            continue;
        }
        if line.starts_with("METRIC") || line.starts_with("INCH") || line == "M71" || line == "M72" {
            f.inch = line.starts_with("INCH") || line == "M72";
            scale = if f.inch { INCH_NM } else { MM_NM };
            dec = if f.inch { 4 } else { 3 };
            if line.contains("LZ") {
                pad_right = true;
            } else if line.contains("TZ") {
                pad_right = false;
            }
            continue;
        }
        let (head, tail) = match line.find("G85") {
            Some(k) => (&line[..k], Some(&line[k + 3..])),
            None => (line, None),
        };
        let (mut sel, mut cdia) = (None::<u32>, None::<f64>);
        let (mut xv, mut yv) = (None::<String>, None::<String>);
        let (mut m15, mut m16) = (false, false);
        for (c, v) in words(head) {
            match c {
                'M' => match v.parse::<u32>().unwrap_or(0) {
                    15 => m15 = true,
                    16 => m16 = true,
                    30 | 0 => ended = true,
                    _ => {}
                },
                'G' => match v.parse::<u32>().unwrap_or(99) {
                    0 => move_only = true,
                    1 | 2 | 3 | 5 => move_only = false,
                    90 => absolute = true,
                    91 => absolute = false,
                    _ => {}
                },
                'T' => sel = v.parse().ok(),
                'C' => cdia = v.parse().ok(),
                'X' => xv = Some(v),
                'Y' => yv = Some(v),
                _ => {}
            }
        }
        if let (Some(t), Some(c)) = (sel, cdia) {
            f.tools.insert(t, (c * scale).round() as i64);
        }
        if let Some(t) = sel {
            tool = t;
        }
        let dia = f.tools.get(&tool).copied().unwrap_or(0);
        let before = cur;
        let moved = xv.is_some() || yv.is_some();
        let axis = |s: &Option<String>, base: f64| -> f64 {
            match s.as_deref().and_then(|t| num(t, scale, dec, pad_right)) {
                Some(v) if absolute => v,
                Some(v) => base + v,
                None => base,
            }
        };
        let p = [axis(&xv, cur[0]), axis(&yv, cur[1])];
        if m15 {
            routing = Some((vec![before], dia, tool));
        }
        if let Some(t) = tail {
            let (mut tx, mut ty) = (None::<String>, None::<String>);
            for (c, v) in words(t) {
                match c {
                    'X' => tx = Some(v),
                    'Y' => ty = Some(v),
                    _ => {}
                }
            }
            let e = [axis(&tx, p[0]), axis(&ty, p[1])];
            f.holes.push(DrillHit {
                x: p[0].round() as i64,
                y: p[1].round() as i64,
                dia,
                tool,
                end: Some((e[0].round() as i64, e[1].round() as i64)),
            });
            cur = e;
        } else if moved {
            if move_only && routing.is_some() {
                // A tool-up move ends the path; the next cut starts at the new position.
                if let Some((path, d, t)) = routing.take() {
                    if path.len() >= 2 {
                        let pts = path.iter().map(|q| (q[0].round() as i64, q[1].round() as i64)).collect();
                        f.routes.push(DrillRoute { pts, dia: d, tool: t });
                    }
                    routing = Some((vec![p], d, t));
                }
            } else if let Some((path, _, _)) = routing.as_mut() {
                path.push(p);
            } else if !move_only {
                f.holes.push(DrillHit {
                    x: p[0].round() as i64,
                    y: p[1].round() as i64,
                    dia,
                    tool,
                    end: None,
                });
            }
            cur = p;
        }
        if m16 {
            if let Some((path, d, t)) = routing.take() {
                if path.len() >= 2 {
                    let pts = path.iter().map(|q| (q[0].round() as i64, q[1].round() as i64)).collect();
                    f.routes.push(DrillRoute { pts, dia: d, tool: t });
                }
            }
        }
    }
    if routing.is_some() {
        warns.push("routed path not closed (M16 missing)".into());
    }
    Imported { value: f, warnings: warns }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(s: &Shape) -> f64 {
        geom2d::area_mm2(s)
    }

    /// Reads a body with the standard header of our writers around it.
    fn gbr(body: &str) -> Imported<GerberFile> {
        read_gerber(&format!(
            "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.5*%\n%ADD11R,2X1*%\n%ADD12O,3X1*%\n%ADD13P,2X5X0*%\n{body}\nM02*\n"
        ))
    }

    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn standard_flashes_have_their_area() {
        let f = gbr("D10*\nX0Y0D03*\nD11*\nX5000000Y0D03*\nD12*\nX10000000Y0D03*\nD13*\nX15000000Y0D03*");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        // Circle of diameter 0.5; rectangle 2 x 1; obround 3 x 1 (rectangle 2 x 1 plus two half discs of
        // diameter 1); pentagon with circumscribed diameter 2 (area n/2 * r^2 * sin(2 pi / n), r = 1).
        let circle = PI * 0.25 * 0.25;
        let rect = 2.0;
        let obround = 2.0 + PI * 0.25;
        let pentagon = 5.0 / 2.0 * (2.0 * PI / 5.0).sin();
        let total = area(&f.value.shape);
        assert!(near(total, circle + rect + obround + pentagon, 0.01), "total {total}");
        assert_eq!(f.value.objects, 4);
    }

    #[test]
    fn clear_polarity_cuts_the_image() {
        let f = gbr("%LPD*%\nG36*\nX0Y0D02*\nX10000000Y0D01*\nX10000000Y10000000D01*\nX0Y10000000D01*\nX0Y0D01*\nG37*\n%LPC*%\nG36*\nX2000000Y2000000D02*\nX8000000Y2000000D01*\nX8000000Y8000000D01*\nX2000000Y8000000D01*\nX2000000Y2000000D01*\nG37*\n%LPD*%");
        assert!(near(area(&f.value.shape), 100.0 - 36.0, 0.01), "area {}", area(&f.value.shape));
    }

    #[test]
    fn region_with_a_second_contour_is_a_hole() {
        let f = gbr("G36*\nX0Y0D02*\nX10000000Y0D01*\nX10000000Y10000000D01*\nX0Y10000000D01*\nX0Y0D01*\nX2000000Y2000000D02*\nX8000000Y2000000D01*\nX8000000Y8000000D01*\nX2000000Y8000000D01*\nX2000000Y2000000D01*\nG37*");
        assert!(near(area(&f.value.shape), 64.0, 0.01), "area {}", area(&f.value.shape));
        assert_eq!(f.value.shape.len(), 1);
        assert_eq!(f.value.shape[0].holes.len(), 1);
    }

    #[test]
    fn stroke_with_round_aperture_is_a_capsule() {
        // A 10 mm draw with a 0.5 mm circle: a band of width 0.5 plus the two round ends (one disc).
        let f = gbr("D10*\nX0Y0D02*\nX10000000Y0D01*");
        let expect = 0.5 * 10.0 + PI * 0.0625;
        assert!(near(area(&f.value.shape), expect, 0.02), "area {} expect {expect}", area(&f.value.shape));
    }

    #[test]
    fn arcs_in_both_modes() {
        // Half circle, radius 5 mm, drawn as a 0.2 mm stroke: its centre line length is pi * 5.
        let f = gbr("G75*\nD10*\nX5000000Y0D02*\nG03*\nX-5000000Y0I-5000000J0D01*\nG01*");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        assert!(near(area(&f.value.shape), 0.5 * PI * 5.0 + PI * 0.0625, 0.05), "area {}", area(&f.value.shape));
        // Same arc in single-quadrant mode is a quarter of the sweep (the centre is found from the signs).
        let g = gbr("G74*\nD10*\nX5000000Y0D02*\nG03*\nX0Y5000000I-5000000J0D01*\nG01*");
        assert!(
            near(area(&g.value.shape), 0.5 * PI * 5.0 / 2.0 + PI * 0.0625, 0.05),
            "area {}",
            area(&g.value.shape)
        );
    }

    #[test]
    fn macro_circle_and_outline_with_variables() {
        let f = read_gerber("%FSLAX46Y46*%\n%MOMM*%\n%AMDONUT*\n1,1,$1,0,0*\n$2=$1x0.5*\n1,0,$2,0,0*\n%\n%ADD10DONUT,2X1*%\nD10*\nX0Y0D03*\nM02*\n");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        // Circle of diameter 2 with a clear circle of diameter 1: pi*(1 - 0.25).
        assert!(near(area(&f.value.shape), PI * 0.75, 0.01), "area {}", area(&f.value.shape));
    }

    #[test]
    fn macro_thermal_has_gaps() {
        let f = read_gerber("%FSLAX46Y46*%\n%MOMM*%\n%AMTH*\n7,0,0,2,1,0.4,0*%\n%ADD10TH*%\nD10*\nX0Y0D03*\nM02*\n");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        let ring = PI * (1.0 - 0.25);
        let a = area(&f.value.shape);
        assert!(a < ring && a > ring - 1.0, "thermal area {a}");
    }

    #[test]
    fn step_and_repeat_replays_the_block() {
        let f = gbr("%SRX3Y2I5J4*%\nD10*\nX0Y0D03*\n%SRX1Y1I0J0*%\nM02*");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        assert_eq!(f.value.shape.len(), 6);
        assert!(near(area(&f.value.shape), 6.0 * PI * 0.0625, 0.01));
    }

    #[test]
    fn block_aperture_flashes_its_contents() {
        let f = gbr("%ABD20*%\nD11*\nX0Y0D03*\n%AB*%\nD20*\nX10000000Y0D03*\nX20000000Y0D03*");
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
        assert_eq!(f.value.shape.len(), 2);
        assert!(near(area(&f.value.shape), 4.0, 0.01));
    }

    #[test]
    fn attributes_are_summarised() {
        let f = read_gerber(
            "%TF.FileFunction,Copper,L1,Top*%\n%TF.FilePolarity,Positive*%\n%TA.AperFunction,ComponentPad*%\n%ADD10C,0.5*%\n%TD.AperFunction*%\n%TO.N,GND*%\n%TO.C,R1*%\nD10*\nX0Y0D03*\n%TD*%\nM02*",
        );
        assert_eq!(f.value.attrs.function.as_deref(), Some("Copper,L1,Top"));
        assert_eq!(f.value.attrs.polarity.as_deref(), Some("Positive"));
        assert!(f.value.attrs.nets.contains("GND"));
        assert!(f.value.attrs.components.contains("R1"));
        assert_eq!(f.value.attrs.objects_by_function.get("ComponentPad"), Some(&1));
    }

    #[test]
    fn leading_zero_omitted_numbers_read_back() {
        assert_eq!(parse_num("1234567", 6, 10, false), Some(1.234567));
        assert_eq!(parse_num("-5", 6, 10, false), Some(-0.000005));
        // Trailing zeros left out: "0005" with 10 digits is 0005.000000.
        assert_eq!(parse_num("0005", 6, 10, true), Some(5.0));
        assert_eq!(parse_num("1.25", 6, 10, false), Some(1.25));
    }

    fn drl(body: &str) -> DrillFile {
        read_excellon(&format!("M48\nMETRIC,TZ\nT1C0.300\nT2C1.000\n%\nG90\nG05\n{body}\nM30\n")).value
    }

    #[test]
    fn excellon_drills_and_tools() {
        let f = drl("T1\nX1.000Y2.500\nX3.250Y-1.000\nT2\nX0Y0");
        assert_eq!(f.tools.get(&1), Some(&300_000));
        assert_eq!(f.tools.get(&2), Some(&1_000_000));
        assert_eq!(f.holes.len(), 3);
        assert_eq!(
            f.holes[0],
            DrillHit {
                x: 1_000_000,
                y: 2_500_000,
                dia: 300_000,
                tool: 1,
                end: None
            }
        );
        assert_eq!(f.holes[2].dia, 1_000_000);
    }

    #[test]
    fn excellon_slots_and_routes() {
        let f = drl("T1\nX1.000Y1.000G85X3.000Y1.000\nM15\nG00X5.000Y5.000\nG01X6.000Y5.000\nG01X6.000Y6.000\nM16");
        assert_eq!(f.holes.len(), 1);
        assert_eq!(f.holes[0].end, Some((3_000_000, 1_000_000)));
        assert_eq!(f.routes.len(), 1);
        assert_eq!(f.routes[0].pts.len(), 3);
        assert_eq!(f.routes[0].dia, 300_000);
    }

    #[test]
    fn excellon_inch_and_plating_comment() {
        let f = read_excellon("; #@! TF.FileFunction,NonPlated,1,2,NPTH\nM48\nINCH,LZ\nT1C0.0250\n%\nT1\nX0.5Y0.5\nM30\n").value;
        assert_eq!(f.plated, Some(false));
        assert!(f.inch);
        assert_eq!(f.tools.get(&1), Some(&635_000));
        assert_eq!(f.holes[0].x, 12_700_000);
    }
}
