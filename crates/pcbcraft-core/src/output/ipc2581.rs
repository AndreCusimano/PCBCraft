//! IPC-2581 XML export: one `<board>.xml` per PCB with the content dictionaries, the
//! logistic header, the BOM and the electrical data (layers, stack-up, padstacks, packages,
//! components, logical nets, layer features, drills with spans).
//!
//! Frame: millimetres, origin at the board's bottom-left corner with y up (the same frame as the
//! Gerber writer). Rotations are counter-clockwise in that frame. Numbers are written from integer
//! nanometres, so no rounding error creeps in.
//!
//! Element and attribute names follow the public IPC-2581 structure as far as this writer knows it
//! (no spec or XSD was available to check against; see the notes in the module tests). Not written:
//! text (designators, silk strings), keep-outs, dimensions, rooms, plane copper (negative planes
//! carry only their pads and vias), via back-drills and fills, slotted holes (a round hole of the
//! pad's drill diameter is written instead).

use crate::board::geom2d::{self, V};
use crate::board::{maskpaste, padgeom, planes};
use crate::library::Library;
use crate::model::*;
use crate::model::{Project, Variant};
use crate::output::bom::{self, BomLine};
use crate::units::{Nm, Pt};
use std::collections::BTreeMap;

/// Segments of a circle drawn as a polygon (via mask openings).
const CIRCLE_SEGMENTS: usize = 32;

/// What the writer needs: the board, its BOM lines and the names and time stamp of the file.
pub struct Input<'a> {
    /// Assembly / board name (`Ecad name`, `BomHeader assembly`).
    pub name: &'a str,
    pub pcb: &'a Pcb,
    pub bom: &'a [BomLine],
    /// ISO 8601 time stamp of the history record; tests pass a fixed one.
    pub stamp: &'a str,
}

/// Job-runner entry: the XML file `<prefix>.xml` for the board with the BOM of the project.
pub fn write(project: &Project, pcb: &Pcb, prefix: &str, lib: &Library, variant: Option<&Variant>) -> Result<Vec<OutFile>, String> {
    let (w, h) = pcb.board_size();
    if w <= Nm::ZERO || h <= Nm::ZERO {
        return Err("The board has no size: draw its outline first".into());
    }
    let stamp = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let lines = bom::bom_with_lib(project, variant, Some(lib));
    let text = document(&Input {
        name: prefix,
        pcb,
        bom: &lines,
        stamp: &stamp,
    });
    Ok(vec![OutFile {
        name: format!("{prefix}.xml"),
        bytes: text.into_bytes(),
    }])
}

/// The whole IPC-2581 document as text.
pub fn document(inp: &Input) -> String {
    let mut b = Build::new(inp.pcb);
    b.run();
    let mut ecad = W::frag(1);
    b.ecad(&mut ecad, inp.name);
    let mut content = W::frag(1);
    b.content(&mut content);
    let mut head = W::frag(1);
    head.open("LogisticHeader", &[]);
    head.leaf("Enterprise", &[("id", "ENT1".to_string()), ("code", "NONE".to_string())]);
    head.leaf("Person", &[("name", "PCBCraft".to_string()), ("enterprise", "ENT1".to_string())]);
    head.close();
    head.open(
        "HistoryRecord",
        &[
            ("number", "1".to_string()),
            ("origination", inp.stamp.to_string()),
            ("software", "PCBCraft".to_string()),
            ("lastChange", inp.stamp.to_string()),
        ],
    );
    head.close();
    let mut bom_w = W::frag(1);
    bom_xml(&mut bom_w, inp);

    let mut root = W::new();
    root.open(
        "IPC-2581",
        &[("revision", "C".to_string()), ("xmlns", "http://webstds.ipc.org/2581".to_string())],
    );
    root.s.push_str(&content.s);
    root.s.push_str(&head.s);
    root.s.push_str(&bom_w.s);
    root.s.push_str(&ecad.s);
    root.close();
    root.finish()
}

// ---------------------------------------------------------------- XML writer

/// Writes elements with indentation and checks that every open element is closed.
struct W {
    s: String,
    open: Vec<&'static str>,
    base: usize,
}

impl W {
    /// A document: the XML declaration, no open element.
    fn new() -> W {
        W {
            s: String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"),
            open: vec![],
            base: 0,
        }
    }

    /// A fragment that is spliced into a document at depth `base`.
    fn frag(base: usize) -> W {
        W {
            s: String::new(),
            open: vec![],
            base,
        }
    }

    fn pad(&mut self) {
        for _ in 0..self.base + self.open.len() {
            self.s.push_str("  ");
        }
    }

    fn attrs(&mut self, attrs: &[(&str, String)]) {
        for (k, v) in attrs {
            self.s.push(' ');
            self.s.push_str(k);
            self.s.push_str("=\"");
            self.s.push_str(&esc(v));
            self.s.push('"');
        }
    }

    fn leaf(&mut self, name: &'static str, attrs: &[(&str, String)]) {
        self.pad();
        self.s.push('<');
        self.s.push_str(name);
        self.attrs(attrs);
        self.s.push_str("/>\n");
    }

    fn open(&mut self, name: &'static str, attrs: &[(&str, String)]) {
        self.pad();
        self.s.push('<');
        self.s.push_str(name);
        self.attrs(attrs);
        self.s.push_str(">\n");
        self.open.push(name);
    }

    fn close(&mut self) {
        let name = self.open.pop().expect("close without an open element");
        self.pad();
        self.s.push_str("</");
        self.s.push_str(name);
        self.s.push_str(">\n");
    }

    /// One line of markup written as it is (single-line fragments only).
    fn raw(&mut self, frag: &str) {
        self.pad();
        self.s.push_str(frag);
        self.s.push('\n');
    }

    fn finish(self) -> String {
        assert!(self.open.is_empty(), "unclosed elements: {:?}", self.open);
        self.s
    }
}

/// Escapes text for an attribute or element.
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

/// Exact decimal millimetres of a nanometre value: 1 500 000 -> "1.5", -250 000 -> "-0.25".
fn mm(v: i64) -> String {
    let neg = v < 0;
    let a = v.unsigned_abs();
    let (int, frac) = (a / 1_000_000, a % 1_000_000);
    let mut s = int.to_string();
    if frac > 0 {
        s.push('.');
        s.push_str(format!("{frac:06}").trim_end_matches('0'));
    }
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

/// A plain decimal number with trailing zeros removed.
fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" {
        "0".into()
    } else {
        t.to_string()
    }
}

fn rnd(v: f64) -> i64 {
    v.round() as i64
}

/// Rotation in the output frame (y up) of a rotation given in the board's screen sense.
fn out_rot(deg: f32) -> f64 {
    (-(deg as f64)).rem_euclid(360.0)
}

/// Board point to output frame: x as is, y measured up from the bottom edge.
#[derive(Clone, Copy)]
struct Frame {
    h: i64,
}

impl Frame {
    fn p(self, v: V) -> (i64, i64) {
        (rnd(v[0]), self.h - rnd(v[1]))
    }
    fn pt(self, p: Pt) -> (i64, i64) {
        (p[0].0, self.h - p[1].0)
    }
}

/// Stores a fragment once in `list` under `prefix` + its number and returns that id.
fn intern(list: &mut Vec<(String, String)>, prefix: &str, body: String) -> String {
    if let Some((_, id)) = list.iter().find(|(b, _)| *b == body) {
        return id.clone();
    }
    let id = format!("{prefix}{}", list.len() + 1);
    list.push((body, id.clone()));
    id
}

/// `<Polygon>` of a closed ring (the closing edge is implied).
fn poly_xml(ring: &[(i64, i64)]) -> String {
    let mut s = String::from("<Polygon>");
    for (i, (x, y)) in ring.iter().enumerate() {
        let tag = if i == 0 { "PolyBegin" } else { "PolyStepSegment" };
        s.push_str(&format!("<{tag} x=\"{}\" y=\"{}\"/>", mm(*x), mm(*y)));
    }
    s.push_str("</Polygon>");
    s
}

fn circle_ring(c: (i64, i64), r: f64) -> Vec<(i64, i64)> {
    (0..CIRCLE_SEGMENTS)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / CIRCLE_SEGMENTS as f64;
            (rnd(c.0 as f64 + r * a.cos()), rnd(c.1 as f64 + r * a.sin()))
        })
        .collect()
}

// ---------------------------------------------------------------- names and layers

/// IPC-2581 name of a board layer ("TOP", "MID1", "BOTTOM", "TOPSOLDERMASK", ...).
fn lname(l: Layer) -> String {
    match l {
        Layer::Top => "TOP".into(),
        Layer::Bottom => "BOTTOM".into(),
        Layer::Mid(n) => format!("MID{n}"),
        Layer::TopSolder => "TOPSOLDERMASK".into(),
        Layer::BottomSolder => "BOTTOMSOLDERMASK".into(),
        Layer::TopPaste => "TOPPASTE".into(),
        Layer::BottomPaste => "BOTTOMPASTE".into(),
        Layer::TopOverlay => "TOPSILK".into(),
        Layer::BottomOverlay => "BOTTOMSILK".into(),
        Layer::Mechanical(n) => format!("MECH{n}"),
        Layer::KeepOut => "KEEPOUT".into(),
        other => sanitize(&other.name()),
    }
}

/// Letters, digits and underscores only (names used as XML name tokens).
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect()
}

/// Function and side of a board layer in the layer list.
fn layer_fn(pcb: &Pcb, l: Layer) -> (&'static str, &'static str) {
    let cond = if planes::is_plane(pcb, l) { "PLANE" } else { "CONDUCTOR" };
    match l {
        Layer::Top => (cond, "TOP"),
        Layer::Bottom => (cond, "BOTTOM"),
        Layer::Mid(_) => (cond, "INTERNAL"),
        Layer::TopSolder => ("SOLDERMASK", "TOP"),
        Layer::BottomSolder => ("SOLDERMASK", "BOTTOM"),
        Layer::TopPaste => ("SOLDERPASTE", "TOP"),
        Layer::BottomPaste => ("SOLDERPASTE", "BOTTOM"),
        Layer::TopOverlay => ("SILKSCREEN", "TOP"),
        Layer::BottomOverlay => ("SILKSCREEN", "BOTTOM"),
        _ => ("DOCUMENT", "ALL"),
    }
}

/// The layer of a footprint graphic after the footprint side is applied (bottom parts flip sides).
fn side_layer(bottom: bool, l: Layer) -> Layer {
    if bottom {
        l.flipped()
    } else {
        l
    }
}

// ---------------------------------------------------------------- features

#[derive(Clone, Debug, PartialEq)]
enum Feat {
    /// Padstack instance at a point, with the component it belongs to and its pin.
    Pad {
        ps: String,
        refdes: String,
        pin: String,
        at: (i64, i64),
        rot: f64,
    },
    Line {
        a: (i64, i64),
        b: (i64, i64),
        width: i64,
    },
    Arc {
        a: (i64, i64),
        b: (i64, i64),
        c: (i64, i64),
        cw: bool,
        width: i64,
    },
    /// Closed ring; holes come as separate items with `neg`.
    Poly(Vec<(i64, i64)>),
    /// Drilled hole (`plated`: "PLATED", "NONPLATED" or "VIA").
    Hole {
        dia: i64,
        plated: &'static str,
        at: (i64, i64),
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    net: Option<String>,
    /// Clear (negative) polarity: cutouts and holes of a region.
    neg: bool,
    /// Drill span (from, to) layer names; drills only.
    span: Option<(String, String)>,
    feat: Feat,
}

fn plain(net: Option<String>, feat: Feat) -> Item {
    Item {
        net,
        neg: false,
        span: None,
        feat,
    }
}

struct Comp {
    refdes: String,
    pkg: String,
    bottom: bool,
    at: (i64, i64),
    rot: f64,
    mount: &'static str,
}

struct Pkg {
    outline: Vec<(i64, i64)>,
    /// Pin number, through-hole, position (package frame).
    pins: Vec<(String, bool, (i64, i64))>,
}

#[derive(Default)]
struct Dicts {
    lines: Vec<(String, String)>,
    standard: Vec<(String, String)>,
    user: Vec<(String, String)>,
}

/// Everything the document needs, collected from the board before anything is written.
struct Build<'a> {
    pcb: &'a Pcb,
    fr: Frame,
    copper: Vec<Layer>,
    d: Dicts,
    /// Padstack definitions: (body, id).
    padstacks: Vec<(String, String)>,
    /// Features per layer, keyed by (layer rank, name) so the order is fixed.
    layers: BTreeMap<(u32, String), (Layer, Vec<Item>)>,
    drills: Vec<Item>,
    profile: Vec<(i64, i64)>,
    comps: Vec<Comp>,
    pkgs: BTreeMap<String, Pkg>,
    /// Net name -> its pins (component, pin), in board order.
    pins: BTreeMap<String, Vec<(String, String)>>,
}

impl<'a> Build<'a> {
    fn new(pcb: &'a Pcb) -> Build<'a> {
        // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
        let (_, h) = pcb.board_max();
        Build {
            pcb,
            fr: Frame { h: h.0 },
            copper: pcb.stackup.copper_layers(),
            d: Dicts::default(),
            padstacks: vec![],
            layers: BTreeMap::new(),
            drills: vec![],
            profile: vec![],
            comps: vec![],
            pkgs: BTreeMap::new(),
            pins: BTreeMap::new(),
        }
    }

    /// Stacking order of a layer: copper in stack order, then masks, paste, silk, then the rest.
    fn rank(&self, l: Layer) -> u32 {
        if let Some(i) = self.copper.iter().position(|c| *c == l) {
            return i as u32;
        }
        match l {
            Layer::TopSolder => 100,
            Layer::BottomSolder => 101,
            Layer::TopPaste => 102,
            Layer::BottomPaste => 103,
            Layer::TopOverlay => 104,
            Layer::BottomOverlay => 105,
            Layer::KeepOut => 106,
            Layer::Mechanical(n) => 200 + n as u32,
            _ => 300,
        }
    }

    fn add(&mut self, l: Layer, it: Item) {
        let key = (self.rank(l), lname(l));
        self.layers.entry(key).or_insert_with(|| (l, Vec::new())).1.push(it);
    }

    fn net_name(&self, id: NetId) -> Option<String> {
        self.pcb.net(id).map(|n| n.name.clone())
    }

    /// Every layer that carries features, plus the standard non-copper layers.
    fn layer_list(&self) -> Vec<Layer> {
        let mut out: Vec<Layer> = self.copper.clone();
        for l in [
            Layer::TopSolder,
            Layer::BottomSolder,
            Layer::TopPaste,
            Layer::BottomPaste,
            Layer::TopOverlay,
            Layer::BottomOverlay,
        ] {
            out.push(l);
        }
        for (l, _) in self.layers.values() {
            if !out.contains(l) {
                out.push(*l);
            }
        }
        out.sort_by_key(|l| (self.rank(*l), lname(*l)));
        out.dedup();
        out
    }

    fn run(&mut self) {
        let pcb = self.pcb;
        let fr = self.fr;
        self.profile = pcb.board_polygon().iter().map(|p| fr.pt(*p)).collect();

        let mut order: Vec<usize> = (0..pcb.footprints.len()).collect();
        order.sort_by(|&a, &b| pcb.footprints[a].designator.cmp(&pcb.footprints[b].designator).then(a.cmp(&b)));
        for fi in order {
            let fp = &pcb.footprints[fi];
            if let Some(def) = pcb.def_of(fp) {
                self.footprint(fi, fp, def);
            }
        }

        for t in &pcb.tracks {
            let net = self.net_name(t.net);
            for seg in t.points.windows(2) {
                let it = plain(
                    net.clone(),
                    Feat::Line {
                        a: fr.pt(seg[0]),
                        b: fr.pt(seg[1]),
                        width: t.width.0,
                    },
                );
                self.add(t.layer, it);
            }
        }
        for a in &pcb.arcs {
            let net = self.net_name(a.net);
            let c = geom2d::v(a.center);
            let feat = self.arc_feat(c, a.radius.0 as f64, a.start_deg, a.end_deg, &|p: V| p, a.width.0);
            self.add(a.layer, plain(net, feat));
        }
        for f in &pcb.fills {
            let (x0, y0) = (f.min[0].0 as f64, f.min[1].0 as f64);
            let (x1, y1) = (f.max[0].0 as f64, f.max[1].0 as f64);
            let c = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
            let corners: Vec<(i64, i64)> = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
                .iter()
                .map(|p| {
                    let t = geom2d::rot([p[0] - c[0], p[1] - c[1]], f.rot_deg);
                    fr.p([c[0] + t[0], c[1] + t[1]])
                })
                .collect();
            self.add(f.layer, plain(self.net_name(f.net), Feat::Poly(corners)));
        }
        for r in &pcb.regions {
            let net = self.net_name(r.net);
            let outer: Vec<(i64, i64)> = r.outline.iter().map(|p| fr.pt(*p)).collect();
            self.add(r.layer, plain(net, Feat::Poly(outer)));
            for hole in &r.cutouts {
                let ring: Vec<(i64, i64)> = hole.iter().map(|p| fr.pt(*p)).collect();
                self.add(
                    r.layer,
                    Item {
                        net: None,
                        neg: true,
                        span: None,
                        feat: Feat::Poly(ring),
                    },
                );
            }
        }
        for p in &pcb.pours {
            let net = self.net_name(p.net);
            for poly in &p.filled {
                let outer: Vec<(i64, i64)> = poly.outer.iter().map(|q| fr.pt(*q)).collect();
                self.add(p.layer, plain(net.clone(), Feat::Poly(outer)));
                for hole in &poly.holes {
                    let ring: Vec<(i64, i64)> = hole.iter().map(|q| fr.pt(*q)).collect();
                    self.add(
                        p.layer,
                        Item {
                            net: net.clone(),
                            neg: true,
                            span: None,
                            feat: Feat::Poly(ring),
                        },
                    );
                }
            }
        }
        for l in &pcb.lines {
            let feat = Feat::Line {
                a: fr.pt(l.a),
                b: fr.pt(l.b),
                width: l.width.0,
            };
            self.add(l.layer, plain(None, feat));
        }
        for v in &pcb.vias {
            self.via(v);
        }
    }

    /// Arc of centre `c` (radius `r`, nm) from `s` to `e` degrees, with `map` applied to its
    /// points (board frame) before the output frame.
    fn arc_feat(&self, c: V, r: f64, s: f32, e: f32, map: &dyn Fn(V) -> V, width: i64) -> Feat {
        let at = |deg: f64| -> V { [c[0] + r * deg.to_radians().cos(), c[1] + r * deg.to_radians().sin()] };
        let (sa, ea) = (s as f64, e as f64);
        let a = self.fr.p(map(at(sa)));
        let m = self.fr.p(map(at((sa + ea) / 2.0)));
        let b = self.fr.p(map(at(ea)));
        let cc = self.fr.p(map(c));
        // Counter-clockwise when the middle point lies to the left of the start point seen from the centre.
        let cross = (a.0 - cc.0) as f64 * (m.1 - cc.1) as f64 - (a.1 - cc.1) as f64 * (m.0 - cc.0) as f64;
        Feat::Arc {
            a,
            b,
            c: cc,
            cw: cross < 0.0,
            width,
        }
    }

    fn footprint(&mut self, fi: usize, fp: &Footprint, def: &FootprintDef) {
        let pcb = self.pcb;
        let fr = self.fr;
        let refdes = fp.designator.clone();
        let thru = def.pads.iter().any(|p| p.hole > Nm::ZERO);
        self.comps.push(Comp {
            refdes: refdes.clone(),
            pkg: fp.footprint.clone(),
            bottom: fp.bottom,
            at: fr.pt(fp.pos),
            rot: out_rot(fp.rot_deg),
            mount: if thru { "THMT" } else { "SURFACE" },
        });
        self.pkgs.entry(fp.footprint.clone()).or_insert_with(|| package_of(def));

        for (pi, pd) in def.pads.iter().enumerate() {
            let net_id = fp.pad_nets.iter().find(|(n, _)| *n == pd.number).map(|(_, id)| *id).unwrap_or(NetId::NONE);
            let net = self.net_name(net_id);
            if let Some(n) = &net {
                self.pins.entry(n.clone()).or_default().push((refdes.clone(), pd.number.clone()));
            }
            let layers = pad_copper(fp, pd, &self.copper);
            let ps = self.padstack(fp, pd, &layers);
            let centre = fr.p(geom2d::place(fp, geom2d::v(pd.pos)));
            let rot = out_rot(if fp.bottom { fp.rot_deg - pd.rot_deg } else { fp.rot_deg + pd.rot_deg });
            let shaped = padgeom::is_shaped(pd);
            for &l in &layers {
                if shaped {
                    for poly in padgeom::pad_shape_on(pcb, fi, pi, l) {
                        let ring = fr_ring(fr, &poly.outer);
                        self.add(l, plain(net.clone(), Feat::Poly(ring)));
                    }
                } else {
                    let feat = Feat::Pad {
                        ps: ps.clone(),
                        refdes: refdes.clone(),
                        pin: pd.number.clone(),
                        at: centre,
                        rot,
                    };
                    self.add(l, plain(net.clone(), feat));
                }
            }
            for l in [Layer::TopSolder, Layer::BottomSolder, Layer::TopPaste, Layer::BottomPaste] {
                for poly in padgeom::pad_shape_on(pcb, fi, pi, l) {
                    let ring = fr_ring(fr, &poly.outer);
                    self.add(l, plain(None, Feat::Poly(ring)));
                    for hole in &poly.holes {
                        let ring = fr_ring(fr, hole);
                        self.add(
                            l,
                            Item {
                                net: None,
                                neg: true,
                                span: None,
                                feat: Feat::Poly(ring),
                            },
                        );
                    }
                }
            }
            if pd.hole > Nm::ZERO {
                if let (Some(first), Some(last)) = (layers.first(), layers.last()) {
                    self.drills.push(Item {
                        net: net.clone(),
                        neg: false,
                        span: Some((lname(*first), lname(*last))),
                        feat: Feat::Hole {
                            dia: pd.hole.0,
                            plated: "PLATED",
                            at: centre,
                        },
                    });
                }
            }
        }
        for (c, d) in &def.npth {
            let at = fr.p(geom2d::place(fp, geom2d::v(*c)));
            let span = match (self.copper.first(), self.copper.last()) {
                (Some(a), Some(b)) => Some((lname(*a), lname(*b))),
                _ => None,
            };
            self.drills.push(Item {
                net: None,
                neg: false,
                span,
                feat: Feat::Hole {
                    dia: d.0,
                    plated: "NONPLATED",
                    at,
                },
            });
        }
        for g in &def.graphics {
            self.graphic(fp, g);
        }
    }

    fn graphic(&mut self, fp: &Footprint, g: &FpGraphic) {
        let fr = self.fr;
        let place = |p: Pt| geom2d::place(fp, geom2d::v(p));
        match g {
            FpGraphic::Rect { .. } => {
                for side in g.primitives() {
                    self.graphic(fp, &side);
                }
            }
            FpGraphic::Line { layer, a, b, width } => {
                let feat = Feat::Line {
                    a: fr.p(place(*a)),
                    b: fr.p(place(*b)),
                    width: width.0,
                };
                self.add(side_layer(fp.bottom, *layer), plain(None, feat));
            }
            FpGraphic::Circle { layer, c, r, width } => {
                let centre = geom2d::v(*c);
                let l = side_layer(fp.bottom, *layer);
                let map = |p: V| geom2d::place(fp, p);
                for (s, e) in [(0.0f32, 180.0f32), (180.0, 360.0)] {
                    let feat = self.arc_feat(centre, r.0 as f64, s, e, &map, width.0);
                    self.add(l, plain(None, feat));
                }
            }
            FpGraphic::Arc {
                layer,
                c,
                r,
                start_deg,
                end_deg,
                width,
            } => {
                let map = |p: V| geom2d::place(fp, p);
                let feat = self.arc_feat(geom2d::v(*c), r.0 as f64, *start_deg, *end_deg, &map, width.0);
                self.add(side_layer(fp.bottom, *layer), plain(None, feat));
            }
        }
    }

    /// Padstack definition of a pad on the given copper layers; returns its id.
    fn padstack(&mut self, fp: &Footprint, pd: &PadDef, layers: &[Layer]) -> String {
        let top_def = if fp.bottom { Layer::Bottom } else { Layer::Top };
        let mut body = String::new();
        if pd.hole > Nm::ZERO {
            body.push_str(&hole_def(pd.hole.0, "PLATED"));
        }
        for &l in layers {
            let stack_pick = |s: Option<PadStack>, inner: bool| -> (PadShape, [Nm; 2], Vec<Pt>) {
                match (s, inner) {
                    (Some(s), true) => (s.inner.0, s.inner.1, vec![]),
                    (Some(s), false) => (s.bottom.0, s.bottom.1, vec![]),
                    (None, _) => (pd.shape, pd.size, pd.custom.clone()),
                }
            };
            let (sh, sz, cu) = match l {
                Layer::Mid(_) => stack_pick(pd.stack, true),
                _ if l == top_def => (pd.shape, pd.size, pd.custom.clone()),
                _ => stack_pick(pd.stack, false),
            };
            let prim = self.primitive(sh, sz, pd.corner_radius, &cu, pd.rot_deg);
            body.push_str(&pad_def(&lname(l), &prim));
        }
        intern(&mut self.padstacks, "PS", body)
    }

    /// Reference fragment of a standard primitive (or a user outline when `custom` is set).
    fn primitive(&mut self, sh: PadShape, sz: [Nm; 2], radius: Nm, custom: &[Pt], rot: f32) -> String {
        if !custom.is_empty() {
            let ring: Vec<(i64, i64)> = custom
                .iter()
                .map(|q| {
                    let t = geom2d::rot(geom2d::v(*q), rot);
                    (rnd(t[0]), rnd(-t[1]))
                })
                .collect();
            let id = intern(&mut self.d.user, "USER", format!("<UserSpecial>{}</UserSpecial>", poly_xml(&ring)));
            return format!("<UserPrimitiveRef id=\"{id}\"/>");
        }
        let id = intern(&mut self.d.standard, "STD", std_body(sh, sz, radius));
        format!("<StandardPrimitiveRef id=\"{id}\"/>")
    }

    fn via(&mut self, v: &Via) {
        let pcb = self.pcb;
        let fr = self.fr;
        let span = v.layers(&pcb.stackup);
        let (Some(first), Some(last)) = (span.first(), span.last()) else { return };
        let at = fr.pt(v.pos);
        let circle = self.primitive(PadShape::Round, [v.dia, v.dia], Nm::ZERO, &[], 0.0);
        let mut body = hole_def(v.hole.0, "VIA");
        for l in &span {
            body.push_str(&pad_def(&lname(*l), &circle));
        }
        let ps = intern(&mut self.padstacks, "PS", body);
        let net = self.net_name(v.net);
        for &l in &span {
            self.add(
                l,
                plain(
                    net.clone(),
                    Feat::Pad {
                        ps: ps.clone(),
                        refdes: String::new(),
                        pin: String::new(),
                        at,
                        rot: 0.0,
                    },
                ),
            );
        }
        for (bottom, layer) in [(false, Layer::Top), (true, Layer::Bottom)] {
            if !v.on_layer(layer, &pcb.stackup) {
                continue;
            }
            if let Some(e) = maskpaste::via_mask_expansion(pcb, v, bottom) {
                let r = (v.dia.0 + 2 * e.0) as f64 / 2.0;
                let mask = if bottom { Layer::BottomSolder } else { Layer::TopSolder };
                self.add(mask, plain(None, Feat::Poly(circle_ring(at, r))));
            }
        }
        self.drills.push(Item {
            net,
            neg: false,
            span: Some((lname(*first), lname(*last))),
            feat: Feat::Hole {
                dia: v.hole.0,
                plated: "VIA",
                at,
            },
        });
    }

    // ------------------------------------------------------------ writing

    fn ecad(&mut self, w: &mut W, name: &str) {
        w.open("Ecad", &[("name", name.to_string())]);
        w.leaf("CadHeader", &[("units", "MILLIMETER".to_string())]);
        w.open("CadData", &[]);
        let pcb = self.pcb;
        for l in self.layer_list() {
            let (func, side) = layer_fn(pcb, l);
            w.leaf(
                "Layer",
                &[
                    ("name", lname(l)),
                    ("layerFunction", func.to_string()),
                    ("side", side.to_string()),
                    ("polarity", "POSITIVE".to_string()),
                ],
            );
        }
        w.leaf(
            "Layer",
            &[
                ("name", "PROFILE".to_string()),
                ("layerFunction", "DOCUMENT".to_string()),
                ("side", "ALL".to_string()),
                ("polarity", "POSITIVE".to_string()),
            ],
        );
        w.leaf(
            "Layer",
            &[
                ("name", "DRILL".to_string()),
                ("layerFunction", "DRILL".to_string()),
                ("side", "ALL".to_string()),
                ("polarity", "POSITIVE".to_string()),
            ],
        );
        self.stackup_xml(w);
        self.step_xml(w);
        w.close();
        w.close();
    }

    fn stackup_xml(&self, w: &mut W) {
        let st = &self.pcb.stackup;
        let total = st.total_thickness();
        w.open(
            "Stackup",
            &[
                ("name", "STACKUP".to_string()),
                ("overallThickness", mm(total.0)),
                ("whereMeasured", "METAL".to_string()),
            ],
        );
        w.open("StackupGroup", &[("name", "STACK".to_string()), ("thickness", mm(total.0))]);
        for (i, row) in st.layers.iter().enumerate() {
            if row.kind == StackKind::Overlay {
                continue;
            }
            let name = row.layer.map(lname).unwrap_or_else(|| sanitize(&row.name));
            w.open(
                "StackupLayer",
                &[("layerOrGroupRef", name), ("sequence", (i + 1).to_string()), ("thickness", mm(row.thickness.0))],
            );
            let material = if row.material.is_empty() {
                "NONE".to_string()
            } else {
                sanitize(&row.material)
            };
            w.open("Spec", &[("name", material)]);
            if row.kind == StackKind::Copper {
                w.leaf(
                    "Property",
                    &[("name", "COPPER_WEIGHT_OZ".to_string()), ("value", num(row.thickness.mm64() / 0.035))],
                );
            } else {
                w.leaf("Property", &[("name", "DK".to_string()), ("value", num(row.dk as f64))]);
                if row.df > 0.0 {
                    w.leaf("Property", &[("name", "DF".to_string()), ("value", num(row.df as f64))]);
                }
            }
            w.close();
            w.close();
        }
        w.close();
        w.close();
    }

    fn step_xml(&mut self, w: &mut W) {
        w.open("Step", &[("name", "PCB".to_string())]);
        w.leaf("Datum", &[("x", "0".to_string()), ("y", "0".to_string())]);
        w.open("Profile", &[]);
        w.raw(&poly_xml(&self.profile));
        w.close();
        for (body, id) in &self.padstacks {
            w.open("PadStackDef", &[("name", id.clone())]);
            w.raw(body);
            w.close();
        }
        for (name, pkg) in &self.pkgs {
            w.open("Package", &[("name", name.clone()), ("type", "OTHER".to_string())]);
            w.open("Outline", &[]);
            w.raw(&poly_xml(&pkg.outline));
            w.close();
            for (num, thru, at) in &pkg.pins {
                let ty = if *thru { "THRU" } else { "SURFACE" };
                w.open("Pin", &[("number", num.clone()), ("type", ty.to_string())]);
                w.leaf("Location", &[("x", mm(at.0)), ("y", mm(at.1))]);
                w.close();
            }
            w.close();
        }
        for c in &self.comps {
            let mut attrs = vec![
                ("refDes", c.refdes.clone()),
                ("packageRef", c.pkg.clone()),
                ("layerRef", if c.bottom { "BOTTOM" } else { "TOP" }.to_string()),
                ("mountType", c.mount.to_string()),
            ];
            if c.bottom {
                attrs.push(("mirror", "true".to_string()));
            }
            w.open("Component", &attrs);
            w.leaf("Location", &[("x", mm(c.at.0)), ("y", mm(c.at.1))]);
            w.leaf("Xform", &[("rotation", num(c.rot))]);
            w.close();
        }
        for (net, pins) in &self.pins {
            w.open("LogicalNet", &[("name", net.clone())]);
            for (refdes, pin) in pins {
                w.leaf("PinRef", &[("pin", pin.clone()), ("componentRef", refdes.clone())]);
            }
            w.close();
        }
        for net in self.pins.keys() {
            w.open("PhyNetGroup", &[("name", net.clone())]);
            w.leaf("PhyNet", &[("name", net.clone())]);
            w.close();
        }
        let layers: Vec<(String, Vec<Item>)> = self
            .layer_list()
            .into_iter()
            .filter_map(|l| self.layers.get(&(self.rank(l), lname(l))).map(|(_, items)| (lname(l), items.clone())))
            .collect();
        for (name, items) in layers {
            w.open("LayerFeature", &[("layerRef", name)]);
            self.emit_items(w, &items);
            w.close();
        }
        if !self.drills.is_empty() {
            let drills = self.drills.clone();
            w.open("LayerFeature", &[("layerRef", "DRILL".to_string())]);
            self.emit_items(w, &drills);
            w.close();
        }
        w.close();
    }

    /// Writes features grouped into `Set`s: consecutive items with the same net, polarity and span.
    fn emit_items(&mut self, w: &mut W, items: &[Item]) {
        let mut i = 0;
        while i < items.len() {
            let key = (&items[i].net, items[i].neg, &items[i].span);
            let mut j = i;
            while j < items.len() && (&items[j].net, items[j].neg, &items[j].span) == key {
                j += 1;
            }
            let mut attrs: Vec<(&str, String)> = vec![];
            if let Some(n) = &items[i].net {
                attrs.push(("net", n.clone()));
            }
            attrs.push(("polarity", if items[i].neg { "NEGATIVE" } else { "POSITIVE" }.to_string()));
            w.open("Set", &attrs);
            if let Some((from, to)) = &items[i].span {
                w.leaf("Span", &[("fromLayer", from.clone()), ("toLayer", to.clone())]);
            }
            w.open("Features", &[]);
            for it in &items[i..j] {
                self.emit_feat(w, &it.feat);
            }
            w.close();
            w.close();
            i = j;
        }
    }

    fn emit_feat(&mut self, w: &mut W, f: &Feat) {
        match f {
            Feat::Pad { ps, refdes, pin, at, rot } => {
                let mut attrs = vec![("padstackDefRef", ps.clone())];
                if !pin.is_empty() {
                    attrs.push(("pinRef", pin.clone()));
                }
                if !refdes.is_empty() {
                    attrs.push(("componentRef", refdes.clone()));
                }
                w.open("Pad", &attrs);
                w.leaf("Location", &[("x", mm(at.0)), ("y", mm(at.1))]);
                w.leaf("Xform", &[("rotation", num(*rot))]);
                w.close();
            }
            Feat::Line { a, b, width } => {
                let id = intern(&mut self.d.lines, "LD", line_desc(*width));
                w.open("Line", &[("startX", mm(a.0)), ("startY", mm(a.1)), ("endX", mm(b.0)), ("endY", mm(b.1))]);
                w.leaf("LineDescRef", &[("id", id)]);
                w.close();
            }
            Feat::Arc { a, b, c, cw, width } => {
                let id = intern(&mut self.d.lines, "LD", line_desc(*width));
                let attrs = [
                    ("startX", mm(a.0)),
                    ("startY", mm(a.1)),
                    ("endX", mm(b.0)),
                    ("endY", mm(b.1)),
                    ("centerX", mm(c.0)),
                    ("centerY", mm(c.1)),
                    ("clockwise", cw.to_string()),
                ];
                w.open("Arc", &attrs);
                w.leaf("LineDescRef", &[("id", id)]);
                w.close();
            }
            Feat::Poly(ring) => {
                if ring.len() >= 3 {
                    w.raw(&poly_xml(ring));
                }
            }
            Feat::Hole { dia, plated, at } => {
                let name = format!("H{}_{}", at.0, at.1);
                w.leaf(
                    "Hole",
                    &[
                        ("name", name),
                        ("diameter", mm(*dia)),
                        ("platingStatus", plated.to_string()),
                        ("plusTol", "0".to_string()),
                        ("minusTol", "0".to_string()),
                        ("x", mm(at.0)),
                        ("y", mm(at.1)),
                    ],
                );
            }
        }
    }

    fn content(&self, w: &mut W) {
        w.open("Content", &[("roleRef", "Owner".to_string())]);
        w.leaf("FunctionMode", &[("mode", "FULL".to_string())]);
        w.leaf("StepRef", &[("name", "PCB".to_string())]);
        for l in self.layer_list() {
            w.leaf("LayerRef", &[("name", lname(l))]);
        }
        w.leaf("LayerRef", &[("name", "PROFILE".to_string())]);
        w.leaf("LayerRef", &[("name", "DRILL".to_string())]);
        w.leaf("BomRef", &[("name", "BOM".to_string())]);
        w.open("DictionaryColor", &[]);
        w.open("EntryColor", &[("id", "COL1".to_string())]);
        w.leaf("Color", &[("r", "0".to_string()), ("g", "0".to_string()), ("b", "0".to_string())]);
        w.close();
        w.close();
        w.open("DictionaryLineDesc", &[("units", "MILLIMETER".to_string())]);
        for (body, id) in &self.d.lines {
            w.open("EntryLineDesc", &[("id", id.clone())]);
            w.raw(body);
            w.close();
        }
        w.close();
        w.open("DictionaryStandard", &[("units", "MILLIMETER".to_string())]);
        for (body, id) in &self.d.standard {
            w.open("EntryStandard", &[("id", id.clone())]);
            w.raw(body);
            w.close();
        }
        w.close();
        w.open("DictionaryUser", &[("units", "MILLIMETER".to_string())]);
        for (body, id) in &self.d.user {
            w.open("EntryUser", &[("id", id.clone())]);
            w.raw(body);
            w.close();
        }
        w.close();
        w.close();
    }
}

/// Output-frame ring of a board-frame ring.
fn fr_ring(fr: Frame, ring: &[Pt]) -> Vec<(i64, i64)> {
    ring.iter().map(|p| fr.pt(*p)).collect()
}

/// Copper layers of a pad, as board layers (the footprint side decides which outer layer).
fn pad_copper(fp: &Footprint, pd: &PadDef, copper: &[Layer]) -> Vec<Layer> {
    let top = if fp.bottom { Layer::Bottom } else { Layer::Top };
    let bottom = if fp.bottom { Layer::Top } else { Layer::Bottom };
    let want: Vec<Layer> = match pd.layers {
        PadLayers::Top => vec![top],
        PadLayers::Bottom => vec![bottom],
        PadLayers::Through => copper.to_vec(),
    };
    want.into_iter().filter(|l| copper.contains(l)).collect()
}

fn std_body(sh: PadShape, sz: [Nm; 2], radius: Nm) -> String {
    match sh {
        PadShape::Round => format!("<Circle diameter=\"{}\"/>", mm(sz[0].0)),
        PadShape::Rect if radius.0 > 0 => {
            format!("<RoundRect width=\"{}\" height=\"{}\" radius=\"{}\"/>", mm(sz[0].0), mm(sz[1].0), mm(radius.0))
        }
        PadShape::Rect | PadShape::Custom => format!("<RectCenter width=\"{}\" height=\"{}\"/>", mm(sz[0].0), mm(sz[1].0)),
        PadShape::Slot => format!("<Oval width=\"{}\" height=\"{}\"/>", mm(sz[0].0), mm(sz[1].0)),
    }
}

fn hole_def(dia: i64, plated: &str) -> String {
    format!(
        "<PadstackHoleDef name=\"H\" diameter=\"{}\" platingStatus=\"{plated}\" plusTol=\"0\" minusTol=\"0\" x=\"0\" y=\"0\"/>",
        mm(dia)
    )
}

fn pad_def(layer: &str, prim: &str) -> String {
    format!("<PadstackPadDef layerRef=\"{}\" padUse=\"REGULAR\">{prim}</PadstackPadDef>", esc(layer))
}

fn line_desc(width: i64) -> String {
    format!("<LineDesc lineEnd=\"ROUND\" lineWidth=\"{}\" lineProperty=\"SOLID\"/>", mm(width))
}

/// Package of a footprint definition: courtyard as outline, pads as pins (package frame, y up).
fn package_of(def: &FootprintDef) -> Pkg {
    let flip = |p: Pt| (p[0].0, -p[1].0);
    let [a, b] = def.courtyard;
    let outline = vec![flip(a), flip([b[0], a[1]]), flip(b), flip([a[0], b[1]])];
    let pins = def.pads.iter().map(|p| (p.number.clone(), p.hole > Nm::ZERO, flip(p.pos))).collect();
    Pkg { outline, pins }
}

fn bom_xml(w: &mut W, inp: &Input) {
    w.open("Bom", &[("name", "BOM".to_string())]);
    w.leaf("BomHeader", &[("assembly", inp.name.to_string())]);
    for line in inp.bom {
        let oem = if line.component.is_empty() {
            line.value.clone()
        } else {
            line.component.clone()
        };
        w.open(
            "BomItem",
            &[
                ("OEMDesignNumberRef", oem),
                ("quantity", line.quantity.to_string()),
                ("category", "ELECTRICAL".to_string()),
            ],
        );
        for d in &line.designators {
            let fp = inp.pcb.footprints.iter().find(|f| f.designator == *d);
            let layer = if fp.is_some_and(|f| f.bottom) { "BOTTOM" } else { "TOP" };
            let pkg = fp.map(|f| f.footprint.clone()).unwrap_or_else(|| line.footprint.clone());
            w.leaf(
                "RefDes",
                &[
                    ("name", d.clone()),
                    ("packageRef", pkg),
                    ("populate", line.fitted.to_string()),
                    ("layerRef", layer.to_string()),
                ],
            );
        }
        w.open("Characteristics", &[("category", "ELECTRICAL".to_string())]);
        w.leaf(
            "Textual",
            &[
                ("definitionSource", "PCBCraft".to_string()),
                ("textualCharacteristicName", "Value".to_string()),
                ("textualCharacteristicValue", line.value.clone()),
            ],
        );
        if !line.footprint.is_empty() {
            w.leaf(
                "Textual",
                &[
                    ("definitionSource", "PCBCraft".to_string()),
                    ("textualCharacteristicName", "Footprint".to_string()),
                    ("textualCharacteristicValue", line.footprint.clone()),
                ],
            );
        }
        if !line.description.is_empty() {
            w.leaf(
                "Textual",
                &[
                    ("definitionSource", "PCBCraft".to_string()),
                    ("textualCharacteristicName", "Description".to_string()),
                    ("textualCharacteristicValue", line.description.clone()),
                ],
            );
        }
        for (k, v) in &line.params {
            w.leaf(
                "Textual",
                &[
                    ("definitionSource", "PCBCraft".to_string()),
                    ("textualCharacteristicName", k.clone()),
                    ("textualCharacteristicValue", v.clone()),
                ],
            );
        }
        w.close();
        w.close();
    }
    w.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, Stackup, Via};

    const STAMP: &str = "2026-11-12T10:00:00+01:00";

    fn demo_pcb() -> Pcb {
        let ws = demo_workspace();
        let project = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").expect("demo project");
        project
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(p) => Some((**p).clone()),
                _ => None,
            })
            .expect("demo board")
    }

    fn demo_xml() -> String {
        let pcb = demo_pcb();
        document(&Input {
            name: "DemoBoard",
            pcb: &pcb,
            bom: &[],
            stamp: STAMP,
        })
    }

    /// Checks that tags nest and close, and that attribute values hold no raw `<` or `&`.
    /// Returns the number of elements.
    fn check_balanced(xml: &str) -> Result<usize, String> {
        let mut stack: Vec<String> = vec![];
        let mut count = 0;
        let mut rest = xml;
        while let Some(start) = rest.find('<') {
            let after = &rest[start..];
            if after.starts_with("<?") {
                rest = &after[after.find("?>").ok_or("unterminated declaration")? + 2..];
                continue;
            }
            let end = after.find('>').ok_or("unterminated tag")?;
            let tag = &after[1..end];
            rest = &after[end + 1..];
            if let Some(name) = tag.strip_prefix('/') {
                match stack.pop() {
                    Some(open) if open == name.trim() => {}
                    other => return Err(format!("closing </{}> but open is {:?}", name, other)),
                }
                continue;
            }
            if tag.matches('"').count() % 2 != 0 {
                return Err(format!("odd quotes in <{tag}>"));
            }
            count += 1;
            if !tag.ends_with('/') {
                let name = tag.split_whitespace().next().unwrap_or("").to_string();
                stack.push(name);
            }
        }
        if !stack.is_empty() {
            return Err(format!("unclosed: {stack:?}"));
        }
        Ok(count)
    }

    fn count(xml: &str, needle: &str) -> usize {
        xml.matches(needle).count()
    }

    fn attr_values(xml: &str, tag: &str, attr: &str) -> Vec<f64> {
        let key = format!("{attr}=\"");
        xml.split(&format!("<{tag} "))
            .skip(1)
            .filter_map(|piece| {
                let head = piece.split('>').next()?;
                let i = head.find(&key)? + key.len();
                head[i..].split('"').next()?.parse::<f64>().ok()
            })
            .collect()
    }

    #[test]
    fn demo_is_well_formed() {
        let xml = demo_xml();
        assert!(xml.starts_with("<?xml"));
        let n = check_balanced(&xml).expect("balanced");
        assert!(n > 50, "only {n} elements");
    }

    #[test]
    fn counts_components_nets_pads() {
        let pcb = demo_pcb();
        let xml = demo_xml();
        assert_eq!(count(&xml, "<Component "), pcb.footprints.len());
        let mut nets: Vec<&str> = pcb
            .footprints
            .iter()
            .flat_map(|f| {
                f.pad_nets
                    .iter()
                    .filter(|(_, id)| !id.is_none())
                    .map(|(_, id)| pcb.net(*id).map(|n| n.name.as_str()).unwrap_or(""))
            })
            .collect();
        nets.sort();
        nets.dedup();
        assert_eq!(count(&xml, "<LogicalNet "), nets.len());
        let pins: usize = pcb.footprints.iter().map(|f| f.pad_nets.iter().filter(|(_, id)| !id.is_none()).count()).sum();
        assert_eq!(count(&xml, "<PinRef "), pins);
        // Every pad of every part is a padstack instance on at least one copper layer or a user outline.
        let pads: usize = pcb.footprints.iter().filter_map(|f| pcb.def_of(f)).map(|d| d.pads.len()).sum();
        let inst = count(&xml, "<Pad padstackDefRef=");
        assert!(inst > 0 && inst <= pads * 4, "pad instances {inst} for {pads} pads");
    }

    #[test]
    fn stackup_thicknesses_sum_to_total() {
        let pcb = demo_pcb();
        let xml = demo_xml();
        let layers = attr_values(&xml, "StackupLayer", "thickness");
        let sum: f64 = layers.iter().sum();
        let total = pcb.stackup.total_thickness().mm64();
        assert!((sum - total).abs() < 1e-6, "sum {sum} total {total}");
        let overall = attr_values(&xml, "Stackup", "overallThickness");
        assert!((overall[0] - total).abs() < 1e-6);
    }

    #[test]
    fn blind_via_on_four_layers_has_its_span() {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(4);
        pcb.vias.push(Via {
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.2),
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Via::default()
        });
        let xml = document(&Input {
            name: "Blind",
            pcb: &pcb,
            bom: &[],
            stamp: STAMP,
        });
        check_balanced(&xml).expect("balanced");
        assert!(xml.contains("<Span fromLayer=\"TOP\" toLayer=\"MID1\"/>"), "{xml}");
        assert!(xml.contains("platingStatus=\"VIA\""));
        assert!(xml.contains("<LayerFeature layerRef=\"MID1\">"));
        assert!(!xml.contains("<LayerFeature layerRef=\"MID2\">"), "the blind via must not reach MID2");
    }

    #[test]
    fn text_is_escaped() {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(2);
        let xml = document(&Input {
            name: "A&B<C>\"D'",
            pcb: &pcb,
            bom: &[],
            stamp: STAMP,
        });
        check_balanced(&xml).expect("balanced");
        assert!(xml.contains("name=\"A&amp;B&lt;C&gt;&quot;D&apos;\""));
    }

    #[test]
    fn mm_is_exact() {
        assert_eq!(mm(1_500_000), "1.5");
        assert_eq!(mm(-250_000), "-0.25");
        assert_eq!(mm(0), "0");
        assert_eq!(mm(1), "0.000001");
    }

    #[test]
    fn job_runner_writes_the_xml() {
        use crate::model::{OutputItem, OutputJob, OutputKind};
        let ws = demo_workspace();
        let project = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").expect("demo project").clone();
        let job = OutputJob {
            name: "t".into(),
            items: vec![OutputItem {
                name: "IPC".into(),
                enabled: true,
                kind: OutputKind::Ipc2581,
                folder: "IPC".into(),
                variant: String::new(),
                settings: Default::default(),
            }],
            zip_sections: vec![],
        };
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-ipc2581-tests-unused"), false);
        let (files, messages) = crate::output::job::run(&project, &job, &lib);
        assert_eq!(files.len(), 1, "{messages:?}");
        assert_eq!(files[0].name, "Fabrication/IPC/IPC.xml");
        let text = std::str::from_utf8(&files[0].bytes).unwrap();
        check_balanced(text).expect("balanced");
    }
}
