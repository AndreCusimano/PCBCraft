//! Model file loaders: STL (binary and ASCII), Wavefront OBJ (with the .mtl colours when read
//! from a file), VRML 2.0 / 97 (Transform, Group, Anchor, Collision, Shape with IndexedFaceSet and
//! Material). One mesh per OBJ material or VRML Shape; a file with no triangles gives `Ok(vec![])`.
//! Units are taken as given (callers scale). Gzip-compressed `.wrl.gz` files are read through
//! `util::inflate`. VRML 1.0 (Separator, Coordinate3) is refused with an error.

use super::Mesh;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

type V3 = [f32; 3];
type Mat = [[f32; 4]; 4];

const GREY: [u8; 4] = [180, 180, 180, 255];
const GREY_F: f32 = 180.0 / 255.0;
const MAX_DEPTH: usize = 200;
const IDENT: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

// ---------------------------------------------------------------- shared helpers

fn new_mesh(color: [u8; 4]) -> Mesh {
    Mesh { color, ..Mesh::default() }
}

fn nonempty(m: Mesh) -> Vec<Mesh> {
    if m.indices.is_empty() {
        Vec::new()
    } else {
        vec![m]
    }
}

/// Parses a finite f32 (inf and NaN are rejected).
fn num(s: &str) -> Result<f32, String> {
    match s.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(format!("bad number '{s}'")),
    }
}

fn next_num<'a>(it: &mut impl Iterator<Item = &'a str>) -> Result<f32, String> {
    num(it.next().ok_or("unexpected end of data")?)
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Unit vector, or None when the vector is (nearly) zero or not finite.
fn unit(v: V3) -> Option<V3> {
    let l = dot(v, v).sqrt();
    if l.is_finite() && l > 1e-12 {
        Some(scale(v, 1.0 / l))
    } else {
        None
    }
}

/// Normal of the triangle a, b, c (counter-clockwise seen from the normal); +Z when degenerate.
fn face_normal(a: V3, b: V3, c: V3) -> V3 {
    unit(cross(sub(b, a), sub(c, a))).unwrap_or([0.0, 0.0, 1.0])
}

fn to_rgba(r: f32, g: f32, b: f32, a: f32) -> [u8; 4] {
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    [c(r), c(g), c(b), c(a)]
}

fn push_vertex(m: &mut Mesh, p: V3, n: V3) -> u32 {
    m.positions.push(p);
    m.normals.push(n);
    (m.positions.len() - 1) as u32
}

fn push_triangle(m: &mut Mesh, p: [V3; 3], n: [V3; 3]) {
    for (pk, nk) in p.into_iter().zip(n) {
        let i = push_vertex(m, pk, nk);
        m.indices.push(i);
    }
}

// ---------------------------------------------------------------- STL

/// Loads an STL file, binary or ASCII. A file whose size is exactly 84 + 50 * count is binary even
/// when its header starts with "solid" (many exporters do this).
pub fn load_stl(bytes: &[u8]) -> Result<Vec<Mesh>, String> {
    let len = bytes.len();
    let count = (len >= 84).then(|| u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize);
    let end_of = |n: usize| n.checked_mul(50).and_then(|x| x.checked_add(84));
    let exact = |n: usize| end_of(n) == Some(len);
    let fits = |n: usize| end_of(n).is_some_and(|end| end <= len);

    if let Some(n) = count.filter(|&n| exact(n)) {
        return stl_binary(&bytes[84..], n);
    }
    if starts_with_solid(bytes) {
        match stl_ascii(bytes) {
            Ok(meshes) => return Ok(meshes),
            Err(e) => match count.filter(|&n| fits(n)) {
                // Binary with trailing padding or garbage after the triangles.
                Some(n) => return stl_binary(&bytes[84..], n),
                None => return Err(e),
            },
        }
    }
    match count.filter(|&n| fits(n)) {
        Some(n) => stl_binary(&bytes[84..], n),
        None => Err("not an STL file (neither binary nor ASCII)".into()),
    }
}

fn starts_with_solid(bytes: &[u8]) -> bool {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(bytes.len());
    bytes[start..].starts_with(b"solid")
}

/// `data` starts after the 84-byte header and holds at least `n` triangles of 50 bytes.
fn stl_binary(data: &[u8], n: usize) -> Result<Vec<Mesh>, String> {
    let f = |o: usize| f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    let mut m = new_mesh(GREY);
    for t in 0..n {
        let o = t * 50;
        let v = |off: usize| -> V3 { [f(o + off), f(o + off + 4), f(o + off + 8)] };
        let file_n = v(0);
        let p = [v(12), v(24), v(36)];
        let finite = |a: &V3| a.iter().all(|x| x.is_finite());
        if !finite(&file_n) || !p.iter().all(finite) {
            return Err(format!("STL triangle {t} has non-finite coordinates"));
        }
        let n = unit(file_n).unwrap_or_else(|| face_normal(p[0], p[1], p[2]));
        push_triangle(&mut m, p, [n; 3]);
    }
    Ok(nonempty(m))
}

/// ASCII STL: the first line is the solid name; facets are `facet normal n Xn Yn Zn`, `outer loop`,
/// three `vertex X Y Z`, `endloop`, `endfacet`. Tokens are read in order, the layout is not checked.
fn stl_ascii(bytes: &[u8]) -> Result<Vec<Mesh>, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut toks = text.split_whitespace().skip(1).skip_while(|t| *t != "facet" && *t != "endsolid").peekable();
    let mut m = new_mesh(GREY);
    let mut normal: Option<V3> = None;
    let mut verts: Vec<V3> = Vec::with_capacity(3);
    while let Some(t) = toks.next() {
        match t {
            "facet" => {
                if !verts.is_empty() {
                    return Err("ASCII STL: facet with fewer than 3 vertices".into());
                }
                normal = None;
                if toks.peek() == Some(&"normal") {
                    toks.next();
                    normal = Some([next_num(&mut toks)?, next_num(&mut toks)?, next_num(&mut toks)?]);
                }
            }
            "vertex" => {
                verts.push([next_num(&mut toks)?, next_num(&mut toks)?, next_num(&mut toks)?]);
                if verts.len() == 3 {
                    let p = [verts[0], verts[1], verts[2]];
                    let n = normal.and_then(unit).unwrap_or_else(|| face_normal(p[0], p[1], p[2]));
                    push_triangle(&mut m, p, [n; 3]);
                    verts.clear();
                }
            }
            "endsolid" => break,
            _ => {}
        }
    }
    if !verts.is_empty() {
        return Err("ASCII STL: facet with fewer than 3 vertices".into());
    }
    Ok(nonempty(m))
}

// ---------------------------------------------------------------- OBJ

/// Loads OBJ text. Every material (`usemtl`) gives its own mesh, grey unless `load_file` read the
/// .mtl colours. `mtllib` lines are ignored here.
pub fn load_obj(text: &str) -> Result<Vec<Mesh>, String> {
    load_obj_with_materials(text, &HashMap::new())
}

/// Corner of a face: (1-based position index, optional 1-based normal index).
type Corner = (usize, Option<usize>);

/// Turns an OBJ index into a 1-based index; negative indices count back from `count`.
fn obj_index(s: &str, count: usize) -> Result<usize, String> {
    let i: i64 = s.parse().map_err(|_| format!("bad OBJ index '{s}'"))?;
    let r = if i > 0 {
        i
    } else if i < 0 {
        count as i64 + i + 1
    } else {
        0
    };
    if r < 1 {
        Err(format!("OBJ index {i} is out of range"))
    } else {
        Ok(r as usize)
    }
}

fn obj_corner(item: &str, npos: usize, nnrm: usize) -> Result<Corner, String> {
    let mut parts = item.split('/');
    let v = obj_index(parts.next().unwrap_or(""), npos)?;
    let _texture = parts.next();
    let vn = match parts.next() {
        Some(s) if !s.is_empty() => Some(obj_index(s, nnrm)?),
        _ => None,
    };
    if parts.next().is_some() {
        return Err(format!("bad OBJ vertex '{item}'"));
    }
    Ok((v, vn))
}

pub fn load_obj_with_materials(text: &str, mats: &HashMap<String, [u8; 4]>) -> Result<Vec<Mesh>, String> {
    let mut pos: Vec<V3> = Vec::new();
    let mut nrm: Vec<V3> = Vec::new();
    // Material names; index 0 is "no material".
    let mut mat_names: Vec<String> = vec![String::new()];
    let mut cur_mat = 0usize;
    let mut tris: Vec<(usize, [Corner; 3])> = Vec::new();

    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        let Some(kw) = it.next() else { continue };
        match kw {
            "v" => pos.push([next_num(&mut it)?, next_num(&mut it)?, next_num(&mut it)?]),
            "vn" => nrm.push([next_num(&mut it)?, next_num(&mut it)?, next_num(&mut it)?]),
            "usemtl" => {
                let name = line[kw.len()..].trim();
                cur_mat = match mat_names.iter().position(|n| n == name) {
                    Some(i) => i,
                    None => {
                        mat_names.push(name.to_string());
                        mat_names.len() - 1
                    }
                };
            }
            "f" => {
                let mut corners = Vec::new();
                for item in it {
                    corners.push(obj_corner(item, pos.len(), nrm.len())?);
                }
                if corners.len() < 3 {
                    return Err(format!("OBJ face with fewer than 3 vertices: '{line}'"));
                }
                // Fan triangulation.
                for i in 1..corners.len() - 1 {
                    tris.push((cur_mat, [corners[0], corners[i], corners[i + 1]]));
                }
            }
            _ => {}
        }
    }

    let mut meshes: Vec<Mesh> = Vec::new();
    let mut slot_of: HashMap<usize, usize> = HashMap::new();
    // (mesh slot, vertex, normal) -> vertex index, for corners that have an explicit normal.
    let mut shared: HashMap<(usize, usize, usize), u32> = HashMap::new();
    for (mat, corners) in &tris {
        let slot = match slot_of.get(mat) {
            Some(&s) => s,
            None => {
                let color = mats.get(&mat_names[*mat]).copied().unwrap_or(GREY);
                meshes.push(new_mesh(color));
                slot_of.insert(*mat, meshes.len() - 1);
                meshes.len() - 1
            }
        };
        let corners = *corners;
        let mut p = [[0.0f32; 3]; 3];
        for (k, &(v, _)) in corners.iter().enumerate() {
            if v > pos.len() {
                return Err(format!("OBJ vertex {v} is not defined"));
            }
            p[k] = pos[v - 1];
        }
        let fnorm = face_normal(p[0], p[1], p[2]);
        let m = &mut meshes[slot];
        let mut idx = [0u32; 3];
        for (k, &(v, vn)) in corners.iter().enumerate() {
            let explicit = match vn {
                Some(n) => {
                    if n > nrm.len() {
                        return Err(format!("OBJ normal {n} is not defined"));
                    }
                    unit(nrm[n - 1]).map(|u| (n, u))
                }
                None => None,
            };
            idx[k] = match explicit {
                Some((n, u)) => *shared.entry((slot, v, n)).or_insert_with(|| push_vertex(m, p[k], u)),
                None => push_vertex(m, p[k], fnorm),
            };
        }
        m.indices.extend_from_slice(&idx);
    }
    Ok(meshes.into_iter().filter(|m| !m.indices.is_empty()).collect())
}

/// Colours of a .mtl file: name -> RGBA (`Kd` for the colour, `d` or `1 - Tr` for alpha).
pub fn parse_mtl(text: &str) -> HashMap<String, [u8; 4]> {
    let mut vals: HashMap<String, [f32; 4]> = HashMap::new();
    let mut cur: Option<String> = None;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let Some(kw) = line.split_whitespace().next() else { continue };
        let rest = line[kw.len()..].trim();
        match kw {
            "newmtl" => {
                vals.insert(rest.to_string(), [GREY_F, GREY_F, GREY_F, 1.0]);
                cur = Some(rest.to_string());
            }
            "Kd" | "d" | "Tr" => {
                let Some(name) = &cur else { continue };
                let Some(e) = vals.get_mut(name) else { continue };
                let v: Vec<f32> = rest.split_whitespace().filter_map(|s| num(s).ok()).collect();
                if kw == "Kd" && v.len() >= 3 {
                    e[0] = v[0];
                    e[1] = v[1];
                    e[2] = v[2];
                } else if kw == "d" && !v.is_empty() {
                    e[3] = v[0];
                } else if kw == "Tr" && !v.is_empty() {
                    e[3] = 1.0 - v[0];
                }
            }
            _ => {}
        }
    }
    vals.into_iter().map(|(k, c)| (k, to_rgba(c[0], c[1], c[2], c[3]))).collect()
}

/// Reads the .mtl files named by `mtllib` in the OBJ (or `<stem>.mtl` when there is none), next to
/// the OBJ. Missing files are ignored: those materials stay grey.
fn obj_materials(path: &Path, text: &str) -> HashMap<String, [u8; 4]> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut libs: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("mtllib")?.trim();
            (!rest.is_empty()).then(|| rest.to_string())
        })
        .collect();
    if libs.is_empty() {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            libs.push(format!("{stem}.mtl"));
        }
    }
    let mut mats = HashMap::new();
    for lib in libs {
        if let Ok(bytes) = std::fs::read(dir.join(&lib)) {
            for (k, v) in parse_mtl(&String::from_utf8_lossy(&bytes)) {
                mats.entry(k).or_insert(v);
            }
        }
    }
    mats
}

// ---------------------------------------------------------------- VRML

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Num(f32),
    Str(String),
    LBrack,
    RBrack,
    LBrace,
    RBrace,
}

fn classify(w: String) -> Result<Tok, String> {
    if w.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
        return Ok(Tok::Num(num(&w)?));
    }
    Ok(Tok::Word(w))
}

fn tokenize(text: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            _ if c.is_whitespace() || c == ',' => {
                chars.next();
            }
            '#' => {
                for ch in chars.by_ref() {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                }
            }
            '[' | ']' | '{' | '}' => {
                chars.next();
                out.push(match c {
                    '[' => Tok::LBrack,
                    ']' => Tok::RBrack,
                    '{' => Tok::LBrace,
                    _ => Tok::RBrace,
                });
            }
            '"' => {
                chars.next();
                let mut s = String::new();
                loop {
                    match chars.next() {
                        None => return Err("unterminated string".into()),
                        Some('"') => break,
                        Some('\\') => {
                            if let Some(e) = chars.next() {
                                s.push(e);
                            }
                        }
                        Some(ch) => s.push(ch),
                    }
                }
                out.push(Tok::Str(s));
            }
            _ => {
                let mut w = String::new();
                while let Some(&ch) = chars.peek() {
                    if ch.is_whitespace() || matches!(ch, ',' | '#' | '[' | ']' | '{' | '}' | '"') {
                        break;
                    }
                    w.push(ch);
                    chars.next();
                }
                out.push(classify(w)?);
            }
        }
    }
    Ok(out)
}

/// A field value. Runs of numbers are one `Nums` (SFVec3f, SFRotation, MFFloat, ...).
#[derive(Debug)]
#[allow(dead_code)] // parsed VRML values are kept for the whole value tree
enum Val {
    Nums(Vec<f32>),
    Str(String),
    Word(String),
    List(Vec<Val>),
    Node(Rc<VNode>),
    Null,
}

#[derive(Debug)]
struct VNode {
    typ: String,
    fields: Vec<(String, Val)>,
}

impl VNode {
    /// The last value given for a field (a later one overrides an earlier one).
    fn field(&self, name: &str) -> Option<&Val> {
        self.fields.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    defs: HashMap<String, Rc<VNode>>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.pos + k)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn skip_tokens(&mut self, n: usize) -> Result<(), String> {
        self.pos += n;
        if self.pos > self.toks.len() {
            Err("unexpected end of file".into())
        } else {
            Ok(())
        }
    }

    fn name(&mut self) -> Result<String, String> {
        match self.bump() {
            Some(Tok::Word(w)) => Ok(w),
            _ => Err("expected a name".into()),
        }
    }

    /// Skips one balanced group that starts at the current token ([...] or {...}).
    fn skip_group(&mut self) -> Result<(), String> {
        let mut stack: Vec<Tok> = Vec::new();
        loop {
            let t = self.bump().ok_or("unexpected end of file")?;
            match t {
                Tok::LBrace => stack.push(Tok::RBrace),
                Tok::LBrack => stack.push(Tok::RBrack),
                Tok::RBrace | Tok::RBrack => match stack.pop() {
                    Some(ref open) if *open == t => {}
                    _ => return Err("unbalanced brackets".into()),
                },
                _ => {}
            }
            if stack.len() > MAX_DEPTH {
                return Err("nesting too deep".into());
            }
            if stack.is_empty() {
                return Ok(());
            }
        }
    }

    /// Skips a PROTO or EXTERNPROTO declaration (prototypes are not expanded).
    fn skip_proto(&mut self, external: bool) -> Result<(), String> {
        self.pos += 1; // keyword
        self.name()?;
        if !matches!(self.peek(), Some(Tok::LBrack)) {
            return Err("PROTO without an interface list".into());
        }
        self.skip_group()?;
        if external {
            let url = match self.peek() {
                Some(Tok::Str(_)) => 1,
                Some(Tok::LBrack) => 2,
                _ => 0,
            };
            match url {
                1 => self.pos += 1,
                2 => self.skip_group()?,
                _ => return Err("EXTERNPROTO without a URL".into()),
            }
        } else {
            if !matches!(self.peek(), Some(Tok::LBrace)) {
                return Err("PROTO without a body".into());
            }
            self.skip_group()?;
        }
        Ok(())
    }

    fn parse_top(&mut self) -> Result<Vec<Rc<VNode>>, String> {
        let mut roots = Vec::new();
        while let Some(t) = self.peek().cloned() {
            match t {
                Tok::Word(w) if w == "ROUTE" => self.skip_tokens(4)?,
                Tok::Word(w) if w == "PROTO" || w == "EXTERNPROTO" => self.skip_proto(w == "EXTERNPROTO")?,
                Tok::Word(w) => {
                    let is_node = matches!(w.as_str(), "DEF" | "USE" | "NULL") || matches!(self.peek_at(1), Some(Tok::LBrace));
                    if !is_node {
                        return Err(format!("unexpected '{w}' at top level"));
                    }
                    if let Val::Node(n) = self.object(0)? {
                        roots.push(n);
                    }
                }
                other => return Err(format!("unexpected {other:?} at top level")),
            }
        }
        Ok(roots)
    }

    /// A node (`Type { ... }`), a `DEF name <node>` or a `USE name`.
    fn object(&mut self, depth: usize) -> Result<Val, String> {
        if depth > MAX_DEPTH {
            return Err("nesting too deep".into());
        }
        let w = self.name()?;
        match w.as_str() {
            "NULL" => Ok(Val::Null),
            "USE" => {
                let n = self.name()?;
                self.defs.get(&n).cloned().map(Val::Node).ok_or_else(|| format!("USE of unknown name '{n}'"))
            }
            "DEF" => {
                let n = self.name()?;
                let v = self.object(depth + 1)?;
                if let Val::Node(node) = &v {
                    self.defs.insert(n, node.clone());
                }
                Ok(v)
            }
            typ => {
                if !matches!(self.bump(), Some(Tok::LBrace)) {
                    return Err(format!("expected '{{' after '{typ}'"));
                }
                let fields = self.body(depth + 1)?;
                Ok(Val::Node(Rc::new(VNode { typ: typ.to_string(), fields })))
            }
        }
    }

    /// The fields of a node, up to its closing brace. ROUTE statements are skipped.
    fn body(&mut self, depth: usize) -> Result<Vec<(String, Val)>, String> {
        if depth > MAX_DEPTH {
            return Err("nesting too deep".into());
        }
        let mut fields = Vec::new();
        loop {
            match self.peek().cloned() {
                None => return Err("missing '}'".into()),
                Some(Tok::RBrace) => {
                    self.pos += 1;
                    return Ok(fields);
                }
                Some(Tok::Word(w)) if w == "ROUTE" => self.skip_tokens(4)?,
                Some(Tok::Word(name)) => {
                    self.pos += 1;
                    let v = self.value(depth + 1)?;
                    fields.push((name, v));
                }
                Some(other) => return Err(format!("unexpected {other:?} inside a node")),
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Val, String> {
        if depth > MAX_DEPTH {
            return Err("nesting too deep".into());
        }
        match self.peek().cloned() {
            Some(Tok::Num(_)) => {
                let mut v = Vec::new();
                while let Some(Tok::Num(n)) = self.peek().cloned() {
                    v.push(n);
                    self.pos += 1;
                }
                Ok(Val::Nums(v))
            }
            Some(Tok::Str(s)) => {
                self.pos += 1;
                Ok(Val::Str(s))
            }
            Some(Tok::LBrack) => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    match self.peek().cloned() {
                        Some(Tok::RBrack) => {
                            self.pos += 1;
                            break;
                        }
                        None => return Err("missing ']'".into()),
                        Some(_) => items.push(self.value(depth + 1)?),
                    }
                }
                Ok(Val::List(items))
            }
            Some(Tok::Word(w)) => {
                let is_object = matches!(w.as_str(), "DEF" | "USE" | "NULL") || matches!(self.peek_at(1), Some(Tok::LBrace));
                if is_object {
                    self.object(depth + 1)
                } else {
                    self.pos += 1;
                    Ok(Val::Word(w))
                }
            }
            other => Err(format!("expected a field value, found {other:?}")),
        }
    }
}

fn collect_nums(v: &Val, out: &mut Vec<f32>) {
    match v {
        Val::Nums(n) => out.extend_from_slice(n),
        Val::List(l) => l.iter().for_each(|x| collect_nums(x, out)),
        _ => {}
    }
}

fn flat_nums(v: Option<&Val>) -> Vec<f32> {
    let mut out = Vec::new();
    if let Some(v) = v {
        collect_nums(v, &mut out);
    }
    out
}

fn nodes_of(v: Option<&Val>) -> Vec<Rc<VNode>> {
    match v {
        Some(Val::Node(n)) => vec![n.clone()],
        Some(Val::List(l)) => l
            .iter()
            .filter_map(|x| match x {
                Val::Node(n) => Some(n.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn node_of(v: Option<&Val>) -> Option<Rc<VNode>> {
    nodes_of(v).into_iter().next()
}

fn flag(n: &VNode, name: &str, default: bool) -> bool {
    match n.field(name) {
        Some(Val::Word(w)) => match w.as_str() {
            "TRUE" => true,
            "FALSE" => false,
            _ => default,
        },
        _ => default,
    }
}

/// Numeric field with exactly `default.len()` values (the default when absent).
fn fixed(n: &VNode, name: &str, default: &[f32]) -> Result<Vec<f32>, String> {
    match n.field(name) {
        None => Ok(default.to_vec()),
        Some(v) => {
            let mut out = Vec::new();
            collect_nums(v, &mut out);
            if out.len() == default.len() {
                Ok(out)
            } else {
                Err(format!("field '{name}' needs {} values, has {}", default.len(), out.len()))
            }
        }
    }
}

fn v3(n: &VNode, name: &str, default: V3) -> Result<V3, String> {
    let v = fixed(n, name, &default)?;
    Ok([v[0], v[1], v[2]])
}

fn v4(n: &VNode, name: &str, default: [f32; 4]) -> Result<[f32; 4], String> {
    let v = fixed(n, name, &default)?;
    Ok([v[0], v[1], v[2], v[3]])
}

/// Index values must be whole numbers.
fn ints(v: &[f32]) -> Result<Vec<i64>, String> {
    v.iter()
        .map(|&f| {
            if f.fract() == 0.0 && f.abs() < 1e9 {
                Ok(f as i64)
            } else {
                Err(format!("'{f}' is not an index"))
            }
        })
        .collect()
}

fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    let mut r = [[0.0f32; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

fn mat_translate(t: V3) -> Mat {
    let mut m = IDENT;
    m[0][3] = t[0];
    m[1][3] = t[1];
    m[2][3] = t[2];
    m
}

fn mat_scale(s: V3) -> Mat {
    let mut m = IDENT;
    m[0][0] = s[0];
    m[1][1] = s[1];
    m[2][2] = s[2];
    m
}

/// Rotation about `axis` by `angle` radians (Rodrigues); identity for a zero axis.
fn mat_rotate(axis: V3, angle: f32) -> Mat {
    let Some([x, y, z]) = unit(axis) else {
        return IDENT;
    };
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn xform_point(m: &Mat, p: V3) -> V3 {
    let row = |i: usize| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3];
    [row(0), row(1), row(2)]
}

/// Mirror-safe normal transform: A^-T n, with the sign of det(A) folded in and the result unit.
fn xform_normal(m: &Mat, n: V3) -> V3 {
    let col = |k: usize| [m[0][k], m[1][k], m[2][k]];
    let (a1, a2, a3) = (col(0), col(1), col(2));
    let w = add(scale(cross(a2, a3), n[0]), add(scale(cross(a3, a1), n[1]), scale(cross(a1, a2), n[2])));
    let w = if dot(a1, cross(a2, a3)) < 0.0 { scale(w, -1.0) } else { w };
    unit(w).unwrap_or(n)
}

fn mirrored(m: &Mat) -> bool {
    let col = |k: usize| [m[0][k], m[1][k], m[2][k]];
    dot(col(0), cross(col(1), col(2))) < 0.0
}

/// Transform node: T * C * R * SR * S * SR^-1 * C^-1.
fn transform_matrix(n: &VNode) -> Result<Mat, String> {
    let t = v3(n, "translation", [0.0; 3])?;
    let c = v3(n, "center", [0.0; 3])?;
    let r = v4(n, "rotation", [0.0, 0.0, 1.0, 0.0])?;
    let so = v4(n, "scaleOrientation", [0.0, 0.0, 1.0, 0.0])?;
    let s = v3(n, "scale", [1.0; 3])?;
    let so_axis = [so[0], so[1], so[2]];
    let parts = [
        mat_translate(t),
        mat_translate(c),
        mat_rotate([r[0], r[1], r[2]], r[3]),
        mat_rotate(so_axis, so[3]),
        mat_scale(s),
        mat_rotate(so_axis, -so[3]),
        mat_translate([-c[0], -c[1], -c[2]]),
    ];
    Ok(parts.iter().fold(IDENT, |acc, m| mat_mul(&acc, m)))
}

fn shape_color(shape: &VNode) -> Result<[u8; 4], String> {
    let Some(app) = node_of(shape.field("appearance")) else {
        return Ok(GREY);
    };
    let Some(mat) = node_of(app.field("material")) else {
        return Ok(GREY);
    };
    let d = v3(&mat, "diffuseColor", [0.8; 3])?;
    let t = fixed(&mat, "transparency", &[0.0])?[0];
    Ok(to_rgba(d[0], d[1], d[2], 1.0 - t))
}

/// One Shape with an IndexedFaceSet geometry, transformed by `m`. None for other geometries or
/// shapes without triangles.
fn shape_mesh(shape: &VNode, m: &Mat) -> Result<Option<Mesh>, String> {
    let Some(geom) = node_of(shape.field("geometry")) else {
        return Ok(None);
    };
    if geom.typ != "IndexedFaceSet" {
        return Ok(None);
    }
    let color = shape_color(shape)?;

    let coord = node_of(geom.field("coord"));
    let raw_points = flat_nums(coord.as_ref().and_then(|c| c.field("point")));
    if !raw_points.len().is_multiple_of(3) {
        return Err("IndexedFaceSet point list is not a multiple of 3".into());
    }
    let points: Vec<V3> = raw_points.as_chunks::<3>().0.to_vec();
    let coord_index = ints(&flat_nums(geom.field("coordIndex")))?;

    let normal = node_of(geom.field("normal"));
    let raw_normals = flat_nums(normal.as_ref().and_then(|n| n.field("vector")));
    if !raw_normals.len().is_multiple_of(3) {
        return Err("Normal vector list is not a multiple of 3".into());
    }
    let normals: Vec<V3> = raw_normals.as_chunks::<3>().0.to_vec();
    let normal_index = ints(&flat_nums(geom.field("normalIndex")))?;
    let per_vertex = flag(&geom, "normalPerVertex", true);
    let ccw = flag(&geom, "ccw", true);

    // Polygons: (face number, corners as (point index, position in coordIndex)).
    let mut polys: Vec<(usize, Vec<(usize, usize)>)> = Vec::new();
    let mut cur: Vec<(usize, usize)> = Vec::new();
    for (k, &i) in coord_index.iter().enumerate() {
        if i < 0 {
            if !cur.is_empty() {
                polys.push((polys.len(), std::mem::take(&mut cur)));
            }
        } else {
            let vi = i as usize;
            if vi >= points.len() {
                return Err(format!("coordIndex {vi} is outside the {} points", points.len()));
            }
            cur.push((vi, k));
        }
    }
    if !cur.is_empty() {
        polys.push((polys.len(), cur));
    }

    let wp: Vec<V3> = points.iter().map(|p| xform_point(m, *p)).collect();
    let wn: Vec<V3> = normals.iter().map(|n| xform_normal(m, *n)).collect();
    // A reversed winding (ccw FALSE) and a mirroring transform each flip the triangles.
    let flip = !ccw ^ mirrored(m);
    let mut mesh = new_mesh(color);
    for (face, corners) in &polys {
        for t in 1..corners.len().saturating_sub(1) {
            let mut tri = [corners[0], corners[t], corners[t + 1]];
            if flip {
                tri.swap(1, 2);
            }
            let p = tri.map(|(vi, _)| wp[vi]);
            let fnorm = face_normal(p[0], p[1], p[2]);
            let nrm: [V3; 3] = if normals.is_empty() {
                [fnorm; 3]
            } else if per_vertex {
                let mut out = [fnorm; 3];
                for (o, &(vi, k)) in out.iter_mut().zip(tri.iter()) {
                    let ni: i64 = if normal_index.is_empty() {
                        vi as i64
                    } else {
                        *normal_index.get(k).ok_or("normalIndex is shorter than coordIndex")?
                    };
                    let ni = usize::try_from(ni).ok().filter(|&x| x < normals.len()).ok_or("normal index out of range")?;
                    *o = unit(wn[ni]).unwrap_or(fnorm);
                }
                out
            } else {
                let fi: i64 = if normal_index.is_empty() {
                    *face as i64
                } else {
                    *normal_index.get(*face).ok_or("normalIndex is shorter than the face list")?
                };
                let ni = usize::try_from(fi).ok().filter(|&x| x < normals.len()).ok_or("normal index out of range")?;
                [unit(wn[ni]).unwrap_or(fnorm); 3]
            };
            push_triangle(&mut mesh, p, nrm);
        }
    }
    Ok(if mesh.indices.is_empty() { None } else { Some(mesh) })
}

fn children(n: &VNode, m: &Mat, out: &mut Vec<Mesh>, depth: usize) -> Result<(), String> {
    for c in nodes_of(n.field("children")) {
        walk(&c, m, out, depth + 1)?;
    }
    Ok(())
}

fn walk(n: &VNode, parent: &Mat, out: &mut Vec<Mesh>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("scene nested too deeply".into());
    }
    match n.typ.as_str() {
        "Group" | "Anchor" | "Collision" => children(n, parent, out, depth),
        "Transform" => {
            let m = mat_mul(parent, &transform_matrix(n)?);
            children(n, &m, out, depth)
        }
        "Shape" => {
            if let Some(mesh) = shape_mesh(n, parent)? {
                out.push(mesh);
            }
            Ok(())
        }
        // Unknown nodes (and their children) are skipped.
        _ => Ok(()),
    }
}

/// Loads VRML 2.0 / 97 text. Each Shape with an IndexedFaceSet becomes one mesh; its colour is the
/// Material diffuseColor (alpha from transparency). DEF/USE share nodes.
pub fn load_vrml(text: &str) -> Result<Vec<Mesh>, String> {
    if text.trim_start_matches('\u{feff}').starts_with("#VRML V1.0") {
        return Err("VRML 1.0 models are not supported (only VRML 2.0 / 97): re-export the model as VRML 2.0, STL or OBJ".into());
    }
    let mut p = Parser {
        toks: tokenize(text)?,
        pos: 0,
        defs: HashMap::new(),
    };
    let roots = p.parse_top()?;
    let mut out = Vec::new();
    for r in &roots {
        walk(r, &IDENT, &mut out, 0)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------- file

/// Picks the loader from the file extension (stl, obj, wrl, vrml). OBJ reads the .mtl colours
/// next to the file.
pub fn load_file(path: &Path) -> Result<Vec<Mesh>, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    // `.wrl.gz` / `.vrml.gz`: the gzip layer is removed first (RFC 1952, see util::inflate).
    let gzipped = ext == "gz";
    if gzipped {
        let inner = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if !(inner.ends_with(".wrl") || inner.ends_with(".vrml")) {
            return Err(format!("unsupported compressed model '{}' (only .wrl.gz and .vrml.gz)", path.display()));
        }
    } else if !matches!(ext.as_str(), "stl" | "obj" | "wrl" | "vrml") {
        return Err(format!("unsupported model format '.{ext}' (use stl, obj, wrl or vrml)"));
    }
    let raw = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let bytes = if gzipped { crate::util::inflate::gunzip(&raw)? } else { raw };
    match ext.as_str() {
        "stl" => load_stl(&bytes),
        "obj" => {
            let text = String::from_utf8_lossy(&bytes);
            let mats = obj_materials(path, &text);
            load_obj_with_materials(&text, &mats)
        }
        _ => load_vrml(&String::from_utf8_lossy(&bytes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE_V: [V3; 8] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    /// Quads of the cube, counter-clockwise seen from outside.
    const CUBE_Q: [[usize; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [0, 4, 7, 3], [1, 2, 6, 5]];

    /// The 12 triangles of the cube (two per quad, same winding).
    fn cube_tris() -> Vec<[V3; 3]> {
        let mut out = Vec::new();
        for q in CUBE_Q {
            out.push([CUBE_V[q[0]], CUBE_V[q[1]], CUBE_V[q[2]]]);
            out.push([CUBE_V[q[0]], CUBE_V[q[2]], CUBE_V[q[3]]]);
        }
        out
    }

    fn bin_stl(header: &str, zero_normals: bool) -> Vec<u8> {
        let mut b = vec![0u8; 80];
        b[..header.len()].copy_from_slice(header.as_bytes());
        b.extend_from_slice(&12u32.to_le_bytes());
        for t in cube_tris() {
            let n = if zero_normals { [0.0; 3] } else { face_normal(t[0], t[1], t[2]) };
            for v in std::iter::once(n).chain(t) {
                for c in v {
                    b.extend_from_slice(&c.to_le_bytes());
                }
            }
            b.extend_from_slice(&[0, 0]);
        }
        b
    }

    /// Every triangle's normal points away from the cube centre and is unit length.
    fn assert_outward_cube(m: &Mesh) {
        assert_eq!(m.triangle_count(), 12);
        for tri in m.indices.chunks(3) {
            let a = m.positions[tri[0] as usize];
            let b = m.positions[tri[1] as usize];
            let c = m.positions[tri[2] as usize];
            let centroid = scale(add(add(a, b), c), 1.0 / 3.0);
            let n = m.normals[tri[0] as usize];
            assert!((dot(n, n) - 1.0).abs() < 1e-4, "normal not unit: {n:?}");
            assert!(dot(n, sub(centroid, [0.5; 3])) > 0.0, "inward normal {n:?}");
        }
    }

    #[test]
    fn stl_binary_cube() {
        let meshes = load_stl(&bin_stl("binary cube", false)).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].color, GREY);
        assert_eq!(meshes[0].bounds(), ([0.0; 3], [1.0; 3]));
        assert_outward_cube(&meshes[0]);
    }

    #[test]
    fn stl_binary_zero_normals_are_computed() {
        let meshes = load_stl(&bin_stl("zero normals", true)).unwrap();
        assert_outward_cube(&meshes[0]);
    }

    #[test]
    fn stl_ascii_uses_file_normal_and_computes_zero_one() {
        // The first facet's normal (-Z) differs from its winding (+Z): the file's normal wins.
        let text = "solid tri\n\
            facet normal 0 0 -1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex 0 1 0\n endloop\nendfacet\n\
            facet normal 0 0 0\n outer loop\n  vertex 0 0 0\n  vertex 0 1 0\n  vertex 0 0 1\n endloop\nendfacet\n\
            endsolid tri\n";
        let meshes = load_stl(text.as_bytes()).unwrap();
        assert_eq!(meshes.len(), 1);
        let m = &meshes[0];
        assert_eq!(m.triangle_count(), 2);
        assert_eq!(m.normals[0], [0.0, 0.0, -1.0]);
        // Zero normal: computed from (0,0,0),(0,1,0),(0,0,1) -> +X.
        assert_eq!(m.normals[3], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn stl_ascii_looking_binary_is_binary() {
        // Header starts with "solid" but the size is exactly 84 + 50 * 12: binary.
        let meshes = load_stl(&bin_stl("solid looks like ascii", false)).unwrap();
        assert_eq!(meshes[0].triangle_count(), 12);
        assert_outward_cube(&meshes[0]);
    }

    #[test]
    fn stl_malformed_is_err() {
        assert!(load_stl(b"hello").is_err());
        assert!(load_stl(b"solid x\nfacet normal 1 2").is_err());
        let bad = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0\nendloop\nendfacet\nendsolid x";
        assert!(load_stl(bad.as_bytes()).is_err());
        let inf = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 1e40 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid x";
        assert!(load_stl(inf.as_bytes()).is_err());
    }

    fn cube_obj_negative() -> String {
        let mut s = String::from("# cube with negative indices\n");
        for v in CUBE_V {
            s += &format!("v {} {} {}\n", v[0], v[1], v[2]);
        }
        for q in CUBE_Q {
            s += "f";
            for i in q {
                // 0-based i is -(8 - i) counting back from the 8 vertices.
                s += &format!(" {}", i as i64 - 8);
            }
            s += "\n";
        }
        s
    }

    #[test]
    fn obj_cube_negative_indices_and_quads() {
        let meshes = load_obj(&cube_obj_negative()).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_outward_cube(&meshes[0]);
        assert_eq!(meshes[0].bounds(), ([0.0; 3], [1.0; 3]));
    }

    #[test]
    fn obj_index_forms_and_normals() {
        let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvn 0 0 -1\n\
                    f 1/1/1 2/1/1 3/1/1\nf 1 2 3\nf 1//1 2//1 3//1\n";
        let m = &load_obj(text).unwrap()[0];
        assert_eq!(m.triangle_count(), 3);
        // Explicit normal (-Z) for the first and third triangles, face normal (+Z) for the middle.
        let tri_normal = |t: usize| m.normals[m.indices[3 * t] as usize];
        assert_eq!(tri_normal(0), [0.0, 0.0, -1.0]);
        assert_eq!(tri_normal(1), [0.0, 0.0, 1.0]);
        assert_eq!(tri_normal(2), [0.0, 0.0, -1.0]);
    }

    #[test]
    fn obj_usemtl_splits_meshes() {
        let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nv 2 0 0\nv 2 1 0\n\
                    usemtl red\nf 1 2 3\nusemtl blue\nf 4 5 6\nusemtl red\nf 1 3 2\n";
        let mut mats = HashMap::new();
        mats.insert("red".to_string(), [255, 0, 0, 255]);
        mats.insert("blue".to_string(), [0, 0, 255, 255]);
        let meshes = load_obj_with_materials(text, &mats).unwrap();
        assert_eq!(meshes.len(), 2);
        assert_eq!(meshes[0].color, [255, 0, 0, 255]);
        assert_eq!(meshes[0].triangle_count(), 2);
        assert_eq!(meshes[1].color, [0, 0, 255, 255]);
        assert_eq!(meshes[1].triangle_count(), 1);
        // Plain load_obj ignores mtllib and colours everything grey.
        assert_eq!(load_obj(text).unwrap()[0].color, GREY);
    }

    #[test]
    fn obj_malformed_is_err() {
        assert!(load_obj("f 1 2 3").is_err()); // no vertices
        assert!(load_obj("v 0 0 0\nv 1 0 0\nf 1 2").is_err()); // two corners
        assert!(load_obj("v 0 0 0\nf 1/2/3/4 1 1").is_err()); // too many parts
        assert!(load_obj("v 0 x 0").is_err());
        assert!(load_obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 0").is_err()); // index 0
    }

    #[test]
    fn obj_file_reads_mtl_colour() {
        let dir = std::env::temp_dir().join(format!("pcbcraft_meshload_obj_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let obj = dir.join("tri.obj");
        std::fs::write(&obj, "mtllib tri.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl red\nf 1 2 3\n").unwrap();
        std::fs::write(dir.join("tri.mtl"), "newmtl red\nKd 1 0 0\nd 0.5\n").unwrap();
        let meshes = load_file(&obj).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].color, [255, 0, 0, 128]);
    }

    const VRML_TWO: &str = r#"#VRML V2.0 utf8
Transform {
  translation 10 0 0
  children [
    Shape {
      appearance Appearance { material Material { diffuseColor 1 0 0 } }
      geometry IndexedFaceSet {
        coord Coordinate { point [ 0 0 0, 1 0 0, 0 1 0 ] }
        coordIndex [ 0 1 2 -1 ]
      }
    }
    Shape {
      appearance Appearance { material Material { diffuseColor 0 0 1 transparency 0.25 } }
      geometry IndexedFaceSet {
        coord Coordinate { point [ 0 0 0 0 1 0 0 0 1 ] }
        coordIndex [ 0 2 1 -1 ]
      }
    }
  ]
}
"#;

    #[test]
    fn vrml_transform_and_two_shapes_with_colours() {
        let meshes = load_vrml(VRML_TWO).unwrap();
        assert_eq!(meshes.len(), 2);
        assert_eq!(meshes[0].color, [255, 0, 0, 255]);
        assert_eq!(meshes[1].color, [0, 0, 255, 191]);
        // The translation is applied to both shapes.
        assert_eq!(meshes[0].bounds(), ([10.0, 0.0, 0.0], [11.0, 1.0, 0.0]));
        assert_eq!(meshes[1].bounds().0[0], 10.0);
        assert_eq!(meshes[0].triangle_count(), 1);
    }

    #[test]
    fn vrml_def_use_reuses_nodes() {
        let text = "#VRML V2.0 utf8\n\
            DEF Red Material { diffuseColor 1 0 0 }\n\
            DEF Pts Coordinate { point [ 0 0 0 1 0 0 0 1 0 ] }\n\
            Group { children [\n\
              Shape { appearance Appearance { material USE Red } geometry IndexedFaceSet { coord USE Pts coordIndex [0 1 2 -1] } }\n\
              Shape { appearance Appearance { material USE Red } geometry IndexedFaceSet { coord USE Pts coordIndex [2 1 0 -1] } }\n\
            ] }\n";
        let meshes = load_vrml(text).unwrap();
        assert_eq!(meshes.len(), 2);
        assert!(meshes.iter().all(|m| m.color == [255, 0, 0, 255]));
        // Second shape uses the same points in reverse order and so the opposite face normal.
        assert_eq!(meshes[1].positions[0], meshes[0].positions[2]);
        assert_eq!(meshes[1].positions[2], meshes[0].positions[0]);
        assert_eq!(meshes[1].normals[0], scale(meshes[0].normals[0], -1.0));
    }

    #[test]
    fn vrml_unknown_node_is_skipped() {
        let shape = "Shape { geometry IndexedFaceSet { coord Coordinate { point [0 0 0 1 0 0 0 1 0] } coordIndex [0 1 2 -1] } }";
        let text = format!(
            "#VRML V2.0 utf8\nBillboard {{ axisOfRotation 0 1 0 children [ {shape} ] }}\n\
             NavigationInfo {{ type [ \"EXAMINE\" \"ANY\" ] headlight TRUE }}\n{shape}\n"
        );
        let meshes = load_vrml(&text).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].color, GREY); // no appearance: grey
    }

    #[test]
    fn vrml_malformed_is_err() {
        let cases = [
            "Transform { translation 1 2",
            "Shape { geometry IndexedFaceSet { coord Coordinate { point [0 0 0 1 0 0] } coordIndex [0 1 5 -1] } }",
            "Shape { geometry IndexedFaceSet { coord Coordinate { point [0 0 0 1] } } }",
            "Shape { appearance USE Missing }",
            "}",
            "Transform { translation 1 2 3 4 }",
            "Shape { geometry IndexedFaceSet { coordIndex [0 1 2 -1] } }",
            "Shape { geometry IndexedFaceSet { coord Coordinate { point [0 0 0 1 0 0 0 1 0] } coordIndex [0 1 2.5 -1] } }",
            "Shape {",
            "@@@",
            "Shape { geometry IndexedFaceSet { coord Coordinate { point [1e40 0 0] } } }",
            "PROTO Foo [ field SFFloat x 0 ] {",
        ];
        for c in cases {
            assert!(load_vrml(c).is_err(), "should be an error: {c}");
        }
    }

    #[test]
    fn truncated_inputs_never_panic() {
        let obj = cube_obj_negative();
        let stl = bin_stl("truncate me", false);
        for i in 0..obj.len() {
            let _ = load_obj(&obj[..i]);
        }
        for i in 0..VRML_TWO.len() {
            let _ = load_vrml(&VRML_TWO[..i]);
        }
        for i in 0..stl.len() {
            let _ = load_stl(&stl[..i]);
        }
    }

    #[test]
    fn load_file_rejects_unknown_and_gzip() {
        assert!(load_file(Path::new("/nonexistent/model.wrl.gz")).is_err());
        assert!(load_file(Path::new("/nonexistent/model.step")).is_err());
        assert!(load_file(Path::new("/nonexistent/model.tar.gz")).unwrap_err().contains("compressed"));
    }
}
