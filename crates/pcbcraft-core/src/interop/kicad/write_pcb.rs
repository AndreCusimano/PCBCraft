//! `Pcb` → `.kicad_pcb` text. Written from the public KiCad file-format
//! description (KiCad 8 grammar, file version 20240108); the layer ids, the UUID scheme and the
//! layout choices are PCBCraft's own.
//!
//! Frames: both programs use millimetres with y down. The board's origin sits at (100, 100) mm on
//! the KiCad page; footprint children are relative to their `(at ...)`. PCBCraft turns a footprint by
//! `rot_deg` clockwise on screen, KiCad by a counter-clockwise angle, so the file gets `-rot_deg`.
//! A bottom footprint is mirrored in x in the file (KiCad stores bottom parts already mirrored), and
//! its pads and graphics go to the bottom layers; pad angles are negated to match.
#![allow(unused_variables)]

use std::collections::HashMap;

use crate::interop::sexpr::{self, Sx};
use crate::model::*;
use crate::units::{Nm, Pt};

const FORMAT_VERSION: &str = "20240108";
/// Board origin on the KiCad page, in mm.
const ORIGIN_MM: f64 = 100.0;
const EDGE_WIDTH_MM: f64 = 0.05;
const COURTYARD_WIDTH_MM: f64 = 0.05;
const ZONE_HATCH_MM: f64 = 0.5;
const ZONE_MIN_THICKNESS_MM: f64 = 0.25;
const DEFAULT_MASK_CLEARANCE_MM: f64 = 0.05;
/// Font thickness as a share of the text height.
const TEXT_THICKNESS_RATIO: f64 = 0.15;

/// The `.kicad_pcb` text of a board.
pub fn write(pcb: &Pcb) -> String {
    let w = Writer::new(pcb);
    sexpr::write(&Sx::list("kicad_pcb", w.document()))
}

// ---------------------------------------------------------------- small builders

fn num(v: f64) -> Sx {
    Sx::num_atom(v)
}

fn mm(n: Nm) -> f64 {
    n.mm64()
}

/// Board point in mm on the KiCad page (the board origin is at `ORIGIN_MM`).
fn abs_pt(p: Pt) -> [f64; 2] {
    [mm(p[0]) + ORIGIN_MM, mm(p[1]) + ORIGIN_MM]
}

/// Point in mm relative to a footprint origin (no page offset).
fn rel_pt(p: Pt) -> [f64; 2] {
    [mm(p[0]), mm(p[1])]
}

/// Mirrors a footprint-frame point for a bottom footprint.
fn mirror(bottom: bool, p: [f64; 2]) -> [f64; 2] {
    if bottom {
        [-p[0], p[1]]
    } else {
        p
    }
}

fn point(head: &str, p: [f64; 2]) -> Sx {
    Sx::list(head, vec![num(p[0]), num(p[1])])
}

fn xy(p: [f64; 2]) -> Sx {
    point("xy", p)
}

fn pts(points: &[[f64; 2]]) -> Sx {
    Sx::list("pts", points.iter().map(|p| xy(*p)).collect())
}

/// `(at x y [angle])`; the angle is left out when it is zero.
fn at(p: [f64; 2], deg: f64) -> Sx {
    let a = deg.rem_euclid(360.0);
    let mut v = vec![num(p[0]), num(p[1])];
    if a != 0.0 {
        v.push(num(a));
    }
    Sx::list("at", v)
}

fn uuid_item(u: String) -> Sx {
    Sx::list("uuid", vec![Sx::str(u)])
}

fn layer_item(name: &str) -> Sx {
    Sx::list("layer", vec![Sx::str(name)])
}

fn stroke(width: f64) -> Sx {
    Sx::list("stroke", vec![Sx::list("width", vec![num(width)]), Sx::list("type", vec![Sx::atom("solid")])])
}

fn no_fill() -> Sx {
    Sx::list("fill", vec![Sx::atom("none")])
}

fn effects(size: f64, thickness: f64, hide: bool) -> Sx {
    let font = Sx::list(
        "font",
        vec![Sx::list("size", vec![num(size), num(size)]), Sx::list("thickness", vec![num(thickness)])],
    );
    let mut v = vec![font];
    if hide {
        v.push(Sx::atom("hide"));
    }
    Sx::list("effects", v)
}

fn text_thickness(height: f64) -> f64 {
    (height * TEXT_THICKNESS_RATIO).max(0.01)
}

fn property(key: &str, value: &str, pos: [f64; 2], layer: &str, hide: bool, id: String) -> Sx {
    Sx::list(
        "property",
        vec![
            Sx::str(key),
            Sx::str(value),
            at(pos, 0.0),
            layer_item(layer),
            uuid_item(id),
            effects(1.0, 0.15, hide),
        ],
    )
}

fn layer_row(id: u32, name: &str, ty: &str, alias: Option<&str>) -> Sx {
    let mut v = vec![Sx::atom(id.to_string()), Sx::str(name), Sx::atom(ty)];
    if let Some(a) = alias {
        v.push(Sx::str(a));
    }
    Sx::List(v)
}

/// The other side of a footprint-frame layer (top silk ↔ bottom silk and so on).
fn flip_side(l: Layer) -> Layer {
    match l {
        Layer::Top => Layer::Bottom,
        Layer::Bottom => Layer::Top,
        Layer::TopOverlay => Layer::BottomOverlay,
        Layer::BottomOverlay => Layer::TopOverlay,
        Layer::TopPaste => Layer::BottomPaste,
        Layer::BottomPaste => Layer::TopPaste,
        Layer::TopSolder => Layer::BottomSolder,
        Layer::BottomSolder => Layer::TopSolder,
        other => other,
    }
}

/// Arc as three-point pieces of at most 180 degrees, (start, mid, end) in page mm. Angles are
/// degrees, counter-clockwise from +x (PCBCraft convention): a point at angle t is c + r (cos t, sin t).
fn arc_chunks(c: [f64; 2], r: f64, a0: f64, a1: f64) -> Vec<([f64; 2], [f64; 2], [f64; 2])> {
    let sweep = a1 - a0;
    if sweep.abs() < 1e-9 {
        return vec![];
    }
    let n = (sweep.abs() / 180.0).ceil().max(1.0) as usize;
    let p = |t: f64| {
        let t = t.to_radians();
        [c[0] + r * t.cos(), c[1] + r * t.sin()]
    };
    (0..n)
        .map(|k| {
            let s = a0 + sweep * k as f64 / n as f64;
            let e = a0 + sweep * (k + 1) as f64 / n as f64;
            (p(s), p((s + e) / 2.0), p(e))
        })
        .collect()
}

/// Rotates `p` about `c` by `deg` (the same matrix as the board's fills use).
fn rotate_about(p: [f64; 2], c: [f64; 2], deg: f64) -> [f64; 2] {
    let (s, co) = deg.to_radians().sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [c[0] + dx * co - dy * s, c[1] + dx * s + dy * co]
}

// ---------------------------------------------------------------- UUIDs

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn tag_hash(tag: &str) -> u64 {
    tag.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Deterministic UUID-shaped id from an object kind and two numbers (a uid, an index).
fn uuid(tag: &str, a: u64, b: u64) -> String {
    let h1 = mix(mix(tag_hash(tag) ^ a) ^ b);
    let h2 = mix(h1 ^ tag_hash(tag).rotate_left(29) ^ 0x5851_F42D_4C95_7F2D);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        h1 >> 32,
        (h1 >> 16) & 0xffff,
        h1 & 0xffff,
        h2 >> 48,
        h2 & 0xffff_ffff_ffff
    )
}

/// Key of a footprint for its UUIDs: its uid, or a number from its index when it has none.
fn key(uid: u64, index: usize) -> u64 {
    if uid != 0 {
        uid
    } else {
        (1u64 << 40) | index as u64
    }
}

// ---------------------------------------------------------------- writer

struct Writer<'a> {
    pcb: &'a Pcb,
    /// Inner copper of the stack by board layer: the k-th Mid-Layer from the top is `In{k}.Cu`.
    inner: HashMap<Layer, String>,
}

impl<'a> Writer<'a> {
    fn new(pcb: &'a Pcb) -> Self {
        let inner = pcb
            .stackup
            .copper_layers()
            .into_iter()
            .filter(|l| matches!(l, Layer::Mid(_)))
            .enumerate()
            .map(|(k, l)| (l, format!("In{}.Cu", k + 1)))
            .collect();
        Writer { pcb, inner }
    }

    /// KiCad canonical layer name of a board layer.
    fn layer_name(&self, l: Layer) -> String {
        match l {
            Layer::Top => "F.Cu".to_string(),
            Layer::Bottom => "B.Cu".to_string(),
            Layer::Mid(n) => self.inner.get(&l).cloned().unwrap_or_else(|| format!("In{n}.Cu")),
            Layer::TopOverlay => "F.SilkS".into(),
            Layer::BottomOverlay => "B.SilkS".into(),
            Layer::TopPaste => "F.Paste".into(),
            Layer::BottomPaste => "B.Paste".into(),
            Layer::TopSolder => "F.Mask".into(),
            Layer::BottomSolder => "B.Mask".into(),
            Layer::Mechanical(n) => format!("User.{n}"),
            Layer::KeepOut => "Eco2.User".into(),
            Layer::CourtyardTop => "F.CrtYd".into(),
            Layer::CourtyardBottom => "B.CrtYd".into(),
            Layer::AssemblyTop => "F.Fab".into(),
            Layer::AssemblyBottom => "B.Fab".into(),
            // Panel routes are written as the board outline, as KiCad panels do.
            Layer::RouteToolPath => "Edge.Cuts".into(),
            // KiCad draws the board outline and its cut-outs on Edge.Cuts.
            Layer::BoardCutout => "Edge.Cuts".into(),
            Layer::DrillGuide => "Eco1.User".into(),
            Layer::DrillDrawing => "Dwgs.User".into(),
            Layer::MultiLayer | Layer::Rooms => "Cmts.User".into(),
        }
    }

    fn copper_names(&self) -> Vec<String> {
        self.pcb.stackup.copper_layers().into_iter().map(|l| self.layer_name(l)).collect()
    }

    fn net_name(&self, id: NetId) -> Option<&'a str> {
        self.pcb.net(id).map(|n| n.name.as_str())
    }

    fn props(&self, net: NetId, layer: Option<Layer>) -> ObjectProps {
        ObjectProps {
            net: self.net_name(net).map(str::to_string),
            net_classes: self.pcb.net(net).map_or_else(Vec::new, |n| n.all_classes().map(str::to_string).collect()),
            layer,
            ..Default::default()
        }
    }

    fn net_item(&self, id: NetId) -> Sx {
        Sx::list("net", vec![num(id.0 as f64)])
    }

    fn document(&self) -> Vec<Sx> {
        let pcb = self.pcb;
        let mut out = vec![
            Sx::list("version", vec![Sx::atom(FORMAT_VERSION)]),
            Sx::list("generator", vec![Sx::str("pcbcraft")]),
            Sx::list("general", vec![Sx::list("thickness", vec![num(mm(pcb.stackup.total_thickness()))])]),
            Sx::list("paper", vec![Sx::str(self.paper())]),
            self.layers_table(),
            self.setup(),
        ];
        out.push(Sx::list("net", vec![num(0.0), Sx::str("")]));
        let mut nets: Vec<&Net> = pcb.nets.iter().collect();
        nets.sort_by_key(|n| n.id);
        for n in nets {
            out.push(Sx::list("net", vec![num(n.id.0 as f64), Sx::str(n.name.as_str())]));
        }
        for (i, f) in pcb.footprints.iter().enumerate() {
            out.push(self.footprint(i, f));
        }
        for (i, t) in pcb.tracks.iter().enumerate() {
            out.extend(self.track(i, t));
        }
        for (i, a) in pcb.arcs.iter().enumerate() {
            out.extend(self.board_arc(i, a));
        }
        for (i, v) in pcb.vias.iter().enumerate() {
            out.push(self.via(i, v));
        }
        self.zones(&mut out);
        self.graphics(&mut out);
        out
    }

    /// Smallest ISO sheet (landscape) that holds the board at its page offset.
    fn paper(&self) -> &'static str {
        // The far corner, not the size: the sheet has to reach the board's largest x and y.
        let (w, h) = self.pcb.board_max();
        let (w, h) = (ORIGIN_MM + mm(w) + 10.0, ORIGIN_MM + mm(h) + 10.0);
        for (name, pw, ph) in [("A4", 297.0, 210.0), ("A3", 420.0, 297.0), ("A2", 594.0, 420.0)] {
            if w <= pw && h <= ph {
                return name;
            }
        }
        "A1"
    }

    fn layers_table(&self) -> Sx {
        let inner = self.inner.len() as u32;
        let mut rows = vec![layer_row(0, "F.Cu", "signal", None)];
        for k in 1..=inner {
            rows.push(layer_row(k, &format!("In{k}.Cu"), "signal", None));
        }
        let fixed: [(u32, &str, &str, Option<&str>); 19] = [
            (31, "B.Cu", "signal", None),
            (32, "B.Adhes", "user", Some("B.Adhesive")),
            (33, "F.Adhes", "user", Some("F.Adhesive")),
            (34, "B.Paste", "user", None),
            (35, "F.Paste", "user", None),
            (36, "B.SilkS", "user", Some("B.Silkscreen")),
            (37, "F.SilkS", "user", Some("F.Silkscreen")),
            (38, "B.Mask", "user", None),
            (39, "F.Mask", "user", None),
            (40, "Dwgs.User", "user", Some("User.Drawings")),
            (41, "Cmts.User", "user", Some("User.Comments")),
            (42, "Eco1.User", "user", Some("User.Eco1")),
            (43, "Eco2.User", "user", Some("User.Eco2")),
            (44, "Edge.Cuts", "user", None),
            (45, "Margin", "user", None),
            (46, "B.CrtYd", "user", Some("B.Courtyard")),
            (47, "F.CrtYd", "user", Some("F.Courtyard")),
            (48, "B.Fab", "user", None),
            (49, "F.Fab", "user", None),
        ];
        for (id, name, ty, alias) in fixed {
            rows.push(layer_row(id, name, ty, alias));
        }
        for n in 1..=16u32 {
            rows.push(layer_row(49 + n, &format!("User.{n}"), "user", None));
        }
        Sx::list("layers", rows)
    }

    fn setup(&self) -> Sx {
        let clearance = match self.pcb.rules.rule_for("SolderMaskExpansion", &ObjectProps::default()) {
            Some(Rule {
                kind: RuleKind::SolderMaskExpansion { expansion },
                ..
            }) => mm(*expansion),
            _ => DEFAULT_MASK_CLEARANCE_MM,
        };
        Sx::list("setup", vec![self.stackup(), Sx::list("pad_to_mask_clearance", vec![num(clearance)])])
    }

    fn stackup(&self) -> Sx {
        let mut rows = vec![];
        let mut dielectrics = 0;
        for row in &self.pcb.stackup.layers {
            let t = mm(row.thickness);
            let thickness = |t: f64| Sx::list("thickness", vec![num(t)]);
            match row.kind {
                StackKind::Copper => {
                    let Some(l) = row.layer else { continue };
                    rows.push(Sx::list(
                        "layer",
                        vec![Sx::str(self.layer_name(l)), Sx::list("type", vec![Sx::str("copper")]), thickness(t)],
                    ));
                }
                StackKind::Dielectric => {
                    dielectrics += 1;
                    let ty = if row.dielectric_type.eq_ignore_ascii_case("prepreg") {
                        "prepreg"
                    } else {
                        "core"
                    };
                    let mut v = vec![Sx::str(format!("dielectric {dielectrics}")), Sx::list("type", vec![Sx::str(ty)]), thickness(t)];
                    if !row.material.is_empty() {
                        v.push(Sx::list("material", vec![Sx::str(row.material.as_str())]));
                    }
                    if row.dk > 0.0 {
                        v.push(Sx::list("epsilon_r", vec![num(row.dk as f64)]));
                    }
                    if row.df > 0.0 {
                        v.push(Sx::list("loss_tangent", vec![num(row.df as f64)]));
                    }
                    rows.push(Sx::list("layer", v));
                }
                StackKind::SolderMask | StackKind::Overlay | StackKind::Paste => {
                    let Some(l) = row.layer else { continue };
                    let top = l.is_top_side();
                    let side = if top { "Top" } else { "Bottom" };
                    let ty = match row.kind {
                        StackKind::SolderMask => format!("{side} Solder Mask"),
                        StackKind::Overlay => format!("{side} Silk Screen"),
                        _ => format!("{side} Solder Paste"),
                    };
                    let mut v = vec![Sx::str(self.layer_name(l)), Sx::list("type", vec![Sx::str(ty)])];
                    if t > 0.0 {
                        v.push(thickness(t));
                    }
                    rows.push(Sx::list("layer", v));
                }
            }
        }
        rows.push(Sx::list("copper_finish", vec![Sx::str("None")]));
        rows.push(Sx::list("dielectric_constraints", vec![Sx::atom("no")]));
        Sx::list("stackup", rows)
    }

    // ------------------------------------------------------------ footprints

    fn footprint(&self, index: usize, f: &Footprint) -> Sx {
        let pcb = self.pcb;
        let key = key(f.uid, index);
        let bottom = f.bottom;
        let side = if bottom { "B.Cu" } else { "F.Cu" };
        let mut items = vec![
            Sx::str(format!("PCBCraft:{}", f.footprint)),
            layer_item(side),
            uuid_item(uuid("footprint", key, 0)),
            at(abs_pt(f.pos), -(f.rot_deg as f64)),
        ];
        let Some(def) = pcb.def_of(f) else {
            return Sx::list("footprint", items);
        };
        if !def.description.is_empty() {
            items.push(Sx::list("descr", vec![Sx::str(def.description.as_str())]));
        }

        // Courtyard as a rectangle from the definition's bounding box; labels above and below it.
        let (c0, c1) = (rel_pt(def.courtyard[0]), rel_pt(def.courtyard[1]));
        let has_court = def.courtyard != [[Nm::ZERO; 2]; 2];
        let (ymin, ymax) = (c0[1].min(c1[1]), c0[1].max(c1[1]));
        let (ref_y, val_y) = if has_court { (ymin - 1.0, ymax + 1.0) } else { (-2.0, 2.0) };
        items.push(property(
            "Reference",
            &f.designator,
            [0.0, ref_y],
            if bottom { "B.SilkS" } else { "F.SilkS" },
            !def.show_designator,
            uuid("fp-reference", key, 0),
        ));
        items.push(property(
            "Value",
            &f.comment,
            [0.0, val_y],
            if bottom { "B.Fab" } else { "F.Fab" },
            false,
            uuid("fp-value", key, 0),
        ));

        let through = def.pads.iter().any(|p| p.hole > Nm::ZERO || p.layers == PadLayers::Through) || !def.npth.is_empty();
        items.push(Sx::list("attr", vec![Sx::atom(if through { "through_hole" } else { "smd" })]));

        for (i, g) in def.graphics.iter().enumerate() {
            items.extend(self.fp_graphic(bottom, key, i, g));
        }
        for (i, t) in def.texts.iter().enumerate() {
            let h = mm(t.height);
            // The reader keeps `${REFERENCE}` and `${VALUE}` as the designator and value tokens.
            let text = t
                .text
                .replace(crate::model::DESIGNATOR_TOKEN, "${REFERENCE}")
                .replace(crate::model::VALUE_TOKEN, "${VALUE}");
            // The reader turns the file angle into the definition's turn as -(file - footprint angle).
            let file_angle = -(f.rot_deg as f64) - t.rot_deg as f64;
            items.push(Sx::list(
                "fp_text",
                vec![
                    Sx::atom("user"),
                    Sx::str(text),
                    at(rel_pt(t.pos), file_angle),
                    layer_item(&self.layer_name(t.layer)),
                    uuid_item(uuid("fp-text", key, i as u64)),
                    effects(h, text_thickness(h), false),
                ],
            ));
        }
        if has_court {
            let a = mirror(bottom, c0);
            let b = mirror(bottom, c1);
            let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
            let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
            items.push(Sx::list(
                "fp_rect",
                vec![
                    point("start", [x0, y0]),
                    point("end", [x1, y1]),
                    stroke(COURTYARD_WIDTH_MM),
                    no_fill(),
                    layer_item(if bottom { "B.CrtYd" } else { "F.CrtYd" }),
                    uuid_item(uuid("courtyard", key, 0)),
                ],
            ));
        }

        for (i, pd) in def.pads.iter().enumerate() {
            items.push(self.pad(f, key, i, pd));
        }
        for (i, (c, d)) in def.npth.iter().enumerate() {
            let p = mirror(bottom, rel_pt(*c));
            let dia = mm(*d);
            items.push(Sx::list(
                "pad",
                vec![
                    Sx::str(""),
                    Sx::atom("np_thru_hole"),
                    Sx::atom("circle"),
                    at(p, 0.0),
                    Sx::list("size", vec![num(dia), num(dia)]),
                    Sx::list("drill", vec![num(dia)]),
                    Sx::list("layers", vec![Sx::str("*.Cu"), Sx::str("*.Mask")]),
                    uuid_item(uuid("npth", key, i as u64)),
                ],
            ));
        }
        for m in &def.models {
            let o = [mm(m.offset[0]), mm(m.offset[1]), mm(m.offset[2])];
            let x = mirror(bottom, [o[0], o[1]])[0];
            let xyz = |a: f64, b: f64, c: f64| Sx::list("xyz", vec![num(a), num(b), num(c)]);
            items.push(Sx::list(
                "model",
                vec![
                    Sx::str(m.path.as_str()),
                    Sx::list("at", vec![xyz(x, o[1], o[2])]),
                    Sx::list("scale", vec![xyz(m.scale as f64, m.scale as f64, m.scale as f64)]),
                    Sx::list("rotate", vec![xyz(m.rot_deg[0] as f64, m.rot_deg[1] as f64, m.rot_deg[2] as f64)]),
                ],
            ));
        }
        Sx::list("footprint", items)
    }

    fn fp_graphic(&self, bottom: bool, key: u64, i: usize, g: &FpGraphic) -> Vec<Sx> {
        let layer_of = |l: Layer| self.layer_name(if bottom { flip_side(l) } else { l });
        let u = |k: u64| uuid_item(uuid("fp-graphic", key, i as u64 * 1000 + k));
        match g {
            FpGraphic::Rect { .. } => g
                .primitives()
                .iter()
                .enumerate()
                .flat_map(|(k, s)| self.fp_graphic(bottom, key, i * 4 + k, s))
                .collect(),
            FpGraphic::Line { layer, a, b, width } => vec![Sx::list(
                "fp_line",
                vec![
                    point("start", mirror(bottom, rel_pt(*a))),
                    point("end", mirror(bottom, rel_pt(*b))),
                    stroke(mm(*width)),
                    layer_item(&layer_of(*layer)),
                    u(0),
                ],
            )],
            FpGraphic::Circle { layer, c, r, width } => {
                let (cc, rr) = (rel_pt(*c), mm(*r));
                vec![Sx::list(
                    "fp_circle",
                    vec![
                        point("center", mirror(bottom, cc)),
                        point("end", mirror(bottom, [cc[0] + rr, cc[1]])),
                        stroke(mm(*width)),
                        no_fill(),
                        layer_item(&layer_of(*layer)),
                        u(0),
                    ],
                )]
            }
            FpGraphic::Arc {
                layer,
                c,
                r,
                start_deg,
                end_deg,
                width,
            } => arc_chunks(rel_pt(*c), mm(*r), *start_deg as f64, *end_deg as f64)
                .into_iter()
                .enumerate()
                .map(|(k, (s, m, e))| {
                    Sx::list(
                        "fp_arc",
                        vec![
                            point("start", mirror(bottom, s)),
                            point("mid", mirror(bottom, m)),
                            point("end", mirror(bottom, e)),
                            stroke(mm(*width)),
                            layer_item(&layer_of(*layer)),
                            u(k as u64 + 1),
                        ],
                    )
                })
                .collect(),
        }
    }

    fn pad(&self, f: &Footprint, key: u64, index: usize, pd: &PadDef) -> Sx {
        let bottom = f.bottom;
        let through = pd.hole > Nm::ZERO || pd.layers == PadLayers::Through;
        // Component side of the pad: the definition's Top side, flipped for a bottom footprint.
        let top_side = (pd.layers == PadLayers::Top) != bottom;
        let theta = pd.rot_deg as f64;
        // The file's pad angle includes the footprint's angle (KiCad sign, `-rot_deg`). The pad's own turn is
        // stored as -(file pad angle - footprint angle) on the front, and as (file - footprint) on the back,
        // where the definition's pad turns were negated on import: the inverse of `kicad_turn_to_pcb`.
        let footprint_angle = -(f.rot_deg as f64);
        let angle = footprint_angle + if bottom { theta } else { -theta };
        let shape = if !pd.custom.is_empty() {
            "custom"
        } else {
            match pd.shape {
                PadShape::Rect if pd.corner_radius.0 > 0 => "roundrect",
                PadShape::Rect => "rect",
                PadShape::Round => "circle",
                PadShape::Slot => "oval",
                PadShape::Custom => "rect",
            }
        };
        let layers: Vec<&str> = if pd.layers == PadLayers::Through {
            vec!["*.Cu", "*.Mask"]
        } else if top_side {
            if pd.paste {
                vec!["F.Cu", "F.Mask", "F.Paste"]
            } else {
                vec!["F.Cu", "F.Mask"]
            }
        } else if pd.paste {
            vec!["B.Cu", "B.Mask", "B.Paste"]
        } else {
            vec!["B.Cu", "B.Mask"]
        };
        let mut items = vec![
            Sx::str(pd.number.as_str()),
            Sx::atom(if through { "thru_hole" } else { "smd" }),
            Sx::atom(shape),
            at(mirror(bottom, rel_pt(pd.pos)), angle),
            Sx::list("size", vec![num(mm(pd.size[0])), num(mm(pd.size[1]))]),
        ];
        if pd.hole > Nm::ZERO {
            let hole = mm(pd.hole);
            if pd.slot > pd.hole {
                items.push(Sx::list("drill", vec![Sx::atom("oval"), num(mm(pd.slot)), num(hole)]));
            } else {
                items.push(Sx::list("drill", vec![num(hole)]));
            }
        }
        items.push(Sx::list("layers", layers.into_iter().map(Sx::str).collect()));
        if let (PadShape::Rect, true) = (pd.shape, pd.corner_radius.0 > 0 && pd.custom.is_empty()) {
            items.push(Sx::list("roundrect_rratio", vec![num(pd.corner_ratio())]));
        }
        if pd.mask_expansion != Nm::ZERO {
            items.push(Sx::list("solder_mask_margin", vec![num(mm(pd.mask_expansion))]));
        }
        if let Some(e) = pd.paste_expansion {
            items.push(Sx::list("solder_paste_margin", vec![num(mm(e))]));
        }
        if !pd.custom.is_empty() {
            let outline: Vec<[f64; 2]> = pd.custom.iter().map(|q| mirror(bottom, rel_pt(*q))).collect();
            items.push(Sx::list(
                "primitives",
                vec![Sx::list(
                    "gr_poly",
                    vec![pts(&outline), Sx::list("width", vec![num(0.0)]), Sx::list("fill", vec![Sx::atom("yes")])],
                )],
            ));
        }
        if let Some((_, id)) = f.pad_nets.iter().find(|(n, _)| *n == pd.number) {
            if let Some(name) = self.net_name(*id) {
                items.push(Sx::list("net", vec![num(id.0 as f64), Sx::str(name)]));
            }
        }
        items.push(uuid_item(uuid("pad", key, index as u64)));
        Sx::list("pad", items)
    }

    // ------------------------------------------------------------ copper

    fn track(&self, index: usize, t: &Track) -> Vec<Sx> {
        let layer = self.layer_name(t.layer);
        let width = mm(t.width);
        t.points
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] != w[1])
            .map(|(k, w)| {
                Sx::list(
                    "segment",
                    vec![
                        point("start", abs_pt(w[0])),
                        point("end", abs_pt(w[1])),
                        Sx::list("width", vec![num(width)]),
                        layer_item(&layer),
                        self.net_item(t.net),
                        uuid_item(uuid("segment", index as u64, k as u64)),
                    ],
                )
            })
            .collect()
    }

    /// Arcs on copper become `arc` (with their net); other arcs become `gr_arc` on their layer.
    fn board_arc(&self, index: usize, a: &BoardArc) -> Vec<Sx> {
        let copper = a.layer.is_copper();
        let layer = self.layer_name(a.layer);
        let width = mm(a.width);
        arc_chunks(abs_pt(a.center), mm(a.radius), a.start_deg as f64, a.end_deg as f64)
            .into_iter()
            .enumerate()
            .map(|(k, (s, m, e))| {
                let u = uuid_item(uuid("arc", index as u64, k as u64));
                if copper {
                    Sx::list(
                        "arc",
                        vec![
                            point("start", s),
                            point("mid", m),
                            point("end", e),
                            Sx::list("width", vec![num(width)]),
                            layer_item(&layer),
                            self.net_item(a.net),
                            u,
                        ],
                    )
                } else {
                    Sx::list(
                        "gr_arc",
                        vec![point("start", s), point("mid", m), point("end", e), stroke(width), layer_item(&layer), u],
                    )
                }
            })
            .collect()
    }

    fn via(&self, index: usize, v: &Via) -> Sx {
        let mut items = vec![];
        match v.kind(&self.pcb.stackup) {
            ViaKind::Blind | ViaKind::Buried => items.push(Sx::atom("blind")),
            ViaKind::Micro => items.push(Sx::atom("micro")),
            ViaKind::Through => {}
        }
        items.push(point("at", abs_pt(v.pos)));
        items.push(Sx::list("size", vec![num(mm(v.dia))]));
        items.push(Sx::list("drill", vec![num(mm(v.hole))]));
        items.push(Sx::list("layers", vec![Sx::str(self.layer_name(v.from)), Sx::str(self.layer_name(v.to))]));
        let mut tent = vec![];
        if v.tented[0] {
            tent.push(Sx::atom("front"));
        }
        if v.tented[1] {
            tent.push(Sx::atom("back"));
        }
        if !tent.is_empty() {
            items.push(Sx::list("tenting", tent));
        }
        items.push(self.net_item(v.net));
        items.push(uuid_item(uuid("via", index as u64, 0)));
        Sx::list("via", items)
    }

    /// A copper pour (or a copper fill of the board's net) as a zone; KiCad refills it on opening.
    fn pour_zone(&self, u: String, net: NetId, layer: Layer, outline: &[Pt], priority: u32, name: &str) -> Sx {
        let props = self.props(net, Some(layer));
        let clearance = mm(self.pcb.rules.pour_clearance(&props));
        let (thermal, spoke, gap, _) = self.pcb.rules.pour_connect(&props);
        let mut items = vec![self.net_item(net), Sx::list("net_name", vec![Sx::str(self.net_name(net).unwrap_or(""))])];
        if !name.is_empty() {
            items.push(Sx::list("name", vec![Sx::str(name)]));
        }
        items.push(layer_item(&self.layer_name(layer)));
        items.push(uuid_item(u));
        items.push(Sx::list("hatch", vec![Sx::atom("edge"), num(ZONE_HATCH_MM)]));
        if priority > 0 {
            items.push(Sx::list("priority", vec![num(priority as f64)]));
        }
        let mut connect = vec![];
        if !thermal {
            connect.push(Sx::atom("full"));
        }
        connect.push(Sx::list("clearance", vec![num(clearance)]));
        items.push(Sx::list("connect_pads", connect));
        items.push(Sx::list("min_thickness", vec![num(ZONE_MIN_THICKNESS_MM)]));
        items.push(Sx::list("filled_areas_thickness", vec![Sx::atom("no")]));
        let mut fill = vec![Sx::atom("yes")];
        if thermal {
            fill.push(Sx::list("thermal_gap", vec![num(mm(gap))]));
            fill.push(Sx::list("thermal_bridge_width", vec![num(mm(spoke))]));
        }
        items.push(Sx::list("fill", fill));
        let poly: Vec<[f64; 2]> = outline.iter().map(|q| abs_pt(*q)).collect();
        items.push(Sx::list("polygon", vec![pts(&poly)]));
        Sx::list("zone", items)
    }

    /// Keep-out area: a keep-out zone over the copper layers it covers.
    fn keepout_zone(&self, u: String, layers: Vec<String>, k: &KeepOut) -> Sx {
        let flag = |allowed: bool| Sx::atom(if allowed { "allowed" } else { "not_allowed" });
        let r = k.rules;
        let poly: Vec<[f64; 2]> = k.outline.iter().map(|q| abs_pt(*q)).collect();
        Sx::list(
            "zone",
            vec![
                Sx::list("net", vec![num(0.0)]),
                Sx::list("net_name", vec![Sx::str("")]),
                Sx::list("layers", layers.into_iter().map(Sx::str).collect()),
                uuid_item(u),
                Sx::list("hatch", vec![Sx::atom("edge"), num(ZONE_HATCH_MM)]),
                Sx::list("connect_pads", vec![Sx::list("clearance", vec![num(0.0)])]),
                Sx::list("min_thickness", vec![num(ZONE_MIN_THICKNESS_MM)]),
                Sx::list(
                    "keepout",
                    vec![
                        Sx::list("tracks", vec![flag(!r.tracks)]),
                        Sx::list("vias", vec![flag(!r.vias)]),
                        Sx::list("pads", vec![flag(!r.pads)]),
                        Sx::list("copperpour", vec![flag(!r.copper_pours)]),
                        Sx::list("footprints", vec![flag(!r.components)]),
                    ],
                ),
                Sx::list("polygon", vec![pts(&poly)]),
            ],
        )
    }

    fn zones(&self, out: &mut Vec<Sx>) {
        let pcb = self.pcb;
        for (i, p) in pcb.pours.iter().enumerate() {
            out.push(self.pour_zone(uuid("pour", i as u64, 0), p.net, p.layer, &p.outline, p.priority, &p.name));
        }
        // Negative planes: the plane net over the whole board, then the split areas on top of it.
        let board = pcb.board_polygon();
        for (i, row) in pcb.stackup.layers.iter().enumerate() {
            if row.kind == StackKind::Copper && row.plane && !row.plane_net.is_none() {
                if let Some(l) = row.layer {
                    out.push(self.pour_zone(uuid("plane", i as u64, 0), row.plane_net, l, &board, 0, ""));
                }
            }
        }
        for (i, s) in pcb.plane_splits.iter().enumerate() {
            out.push(self.pour_zone(uuid("plane-split", i as u64, 0), s.net, s.layer, &s.outline, 1, ""));
        }
        for (i, f) in pcb.fills.iter().enumerate() {
            let (cx, cy) = ((mm(f.min[0]) + mm(f.max[0])) / 2.0, (mm(f.min[1]) + mm(f.max[1])) / 2.0);
            let (x0, y0, x1, y1) = (mm(f.min[0]), mm(f.min[1]), mm(f.max[0]), mm(f.max[1]));
            let corners: Vec<Pt> = vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y1)],
                [Nm::from_mm(x0), Nm::from_mm(y1)],
            ];
            let turned: Vec<Pt> = corners
                .iter()
                .map(|q| {
                    let r = rotate_about(rel_pt(*q), [cx, cy], f.rot_deg as f64);
                    [Nm::from_mm(r[0]), Nm::from_mm(r[1])]
                })
                .collect();
            if f.layer.is_copper() {
                out.push(self.pour_zone(uuid("fill", i as u64, 0), f.net, f.layer, &turned, 0, ""));
            }
        }
        for (i, k) in pcb.keepouts.iter().enumerate() {
            let u = uuid("keepout", i as u64, 0);
            match k.layer {
                Some(l) if !l.is_copper() => {}
                Some(l) => out.push(self.keepout_zone(u, vec![self.layer_name(l)], k)),
                None => out.push(self.keepout_zone(u, self.copper_names(), k)),
            }
        }
    }

    // ------------------------------------------------------------ board graphics

    fn gr_poly(&self, u: String, layer: &str, points: &[[f64; 2]]) -> Sx {
        Sx::list(
            "gr_poly",
            vec![
                pts(points),
                stroke(0.0),
                Sx::list("fill", vec![Sx::atom("solid")]),
                layer_item(layer),
                uuid_item(u),
            ],
        )
    }

    /// Board outline on Edge.Cuts: the polygon's edges, or the rounded rectangle as four lines and
    /// four quarter arcs.
    fn edge(&self) -> Vec<Sx> {
        let pcb = self.pcb;
        let line = |i: usize, a: [f64; 2], b: [f64; 2]| {
            Sx::list(
                "gr_line",
                vec![
                    point("start", a),
                    point("end", b),
                    stroke(EDGE_WIDTH_MM),
                    layer_item("Edge.Cuts"),
                    uuid_item(uuid("edge", i as u64, 0)),
                ],
            )
        };
        let arc = |i: usize, a: [f64; 2], m: [f64; 2], b: [f64; 2]| {
            Sx::list(
                "gr_arc",
                vec![
                    point("start", a),
                    point("mid", m),
                    point("end", b),
                    stroke(EDGE_WIDTH_MM),
                    layer_item("Edge.Cuts"),
                    uuid_item(uuid("edge", i as u64, 0)),
                ],
            )
        };
        let mut out = vec![];
        match &pcb.outline {
            Some(poly) => {
                let n = poly.len();
                for i in 0..n {
                    out.push(line(i, abs_pt(poly[i]), abs_pt(poly[(i + 1) % n])));
                }
            }
            None => {
                let (w, h) = (mm(pcb.board_w), mm(pcb.board_h));
                let r = mm(pcb.corner).max(0.0).min(w / 2.0).min(h / 2.0);
                let o = |x: f64, y: f64| [x + ORIGIN_MM, y + ORIGIN_MM];
                if r <= 0.0 {
                    let c = [o(0.0, 0.0), o(w, 0.0), o(w, h), o(0.0, h)];
                    for i in 0..4 {
                        out.push(line(i, c[i], c[(i + 1) % 4]));
                    }
                } else {
                    let d = r * std::f64::consts::FRAC_1_SQRT_2;
                    // Corners clockwise from the top-left arc's end; each arc's mid point is 45 degrees in.
                    out.push(line(0, o(r, 0.0), o(w - r, 0.0)));
                    out.push(arc(1, o(w - r, 0.0), o(w - r + d, r - d), o(w, r)));
                    out.push(line(2, o(w, r), o(w, h - r)));
                    out.push(arc(3, o(w, h - r), o(w - r + d, h - r + d), o(w - r, h)));
                    out.push(line(4, o(w - r, h), o(r, h)));
                    out.push(arc(5, o(r, h), o(r - d, h - r + d), o(0.0, h - r)));
                    out.push(line(6, o(0.0, h - r), o(0.0, r)));
                    out.push(arc(7, o(0.0, r), o(r - d, r - d), o(r, 0.0)));
                }
            }
        }
        out
    }

    fn dimension(&self, index: usize, d: &Dimension) -> Option<Sx> {
        let (a, b) = (abs_pt(d.a), abs_pt(d.b));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 0.0 {
            return None;
        }
        // Positive offset lies to the left of a -> b (PCBCraft); the text sits at the dimension line.
        let off = mm(d.offset);
        let (nx, ny) = (-dy / len, dx / len);
        let mid = [(a[0] + b[0]) / 2.0 + nx * off, (a[1] + b[1]) / 2.0 + ny * off];
        let text = d.text.clone().unwrap_or_else(|| format!("{len:.2}"));
        let th = mm(d.text_height);
        let lw = mm(d.line_width);
        Some(Sx::list(
            "dimension",
            vec![
                Sx::list("type", vec![Sx::atom("aligned")]),
                layer_item(&self.layer_name(d.layer)),
                uuid_item(uuid("dimension", index as u64, 0)),
                Sx::list("pts", vec![xy(a), xy(b)]),
                Sx::list("height", vec![num(off)]),
                Sx::list(
                    "format",
                    vec![
                        Sx::list("prefix", vec![Sx::str("")]),
                        Sx::list("suffix", vec![Sx::str("")]),
                        Sx::list("units", vec![num(3.0)]),
                        Sx::list("units_format", vec![num(0.0)]),
                        Sx::list("precision", vec![num(2.0)]),
                    ],
                ),
                Sx::list(
                    "style",
                    vec![
                        Sx::list("thickness", vec![num(lw)]),
                        Sx::list("arrow_length", vec![num(1.27)]),
                        Sx::list("text_position_mode", vec![num(0.0)]),
                        Sx::list("extension_height", vec![num(0.58642)]),
                        Sx::list("extension_offset", vec![num(0.5)]),
                        Sx::atom("keep_text_aligned"),
                    ],
                ),
                Sx::list(
                    "gr_text",
                    vec![
                        Sx::str(text),
                        at(mid, 0.0),
                        layer_item(&self.layer_name(d.layer)),
                        uuid_item(uuid("dimension-text", index as u64, 0)),
                        effects(th, text_thickness(th), false),
                    ],
                ),
            ],
        ))
    }

    fn graphics(&self, out: &mut Vec<Sx>) {
        let pcb = self.pcb;
        out.extend(self.edge());
        for (i, l) in pcb.lines.iter().enumerate() {
            out.push(Sx::list(
                "gr_line",
                vec![
                    point("start", abs_pt(l.a)),
                    point("end", abs_pt(l.b)),
                    stroke(mm(l.width)),
                    layer_item(&self.layer_name(l.layer)),
                    uuid_item(uuid("line", i as u64, 0)),
                ],
            ));
        }
        for (i, f) in pcb.fills.iter().enumerate() {
            if f.layer.is_copper() {
                continue; // copper fills are zones (see `zones`)
            }
            let (x0, y0, x1, y1) = (mm(f.min[0]), mm(f.min[1]), mm(f.max[0]), mm(f.max[1]));
            let c = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
            let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            let poly: Vec<[f64; 2]> = corners
                .iter()
                .map(|q| {
                    let r = rotate_about(*q, c, f.rot_deg as f64);
                    [r[0] + ORIGIN_MM, r[1] + ORIGIN_MM]
                })
                .collect();
            out.push(self.gr_poly(uuid("fill-graphic", i as u64, 0), &self.layer_name(f.layer), &poly));
        }
        for (i, r) in pcb.regions.iter().enumerate() {
            if r.layer.is_copper() {
                out.push(self.pour_zone(uuid("region", i as u64, 0), r.net, r.layer, &r.outline, 0, ""));
            } else {
                let poly: Vec<[f64; 2]> = r.outline.iter().map(|q| abs_pt(*q)).collect();
                out.push(self.gr_poly(uuid("region-graphic", i as u64, 0), &self.layer_name(r.layer), &poly));
            }
        }
        for (i, k) in pcb.keepouts.iter().enumerate() {
            if let Some(l) = k.layer.filter(|l| !l.is_copper()) {
                let poly: Vec<[f64; 2]> = k.outline.iter().map(|q| abs_pt(*q)).collect();
                out.push(self.gr_poly(uuid("keepout-graphic", i as u64, 0), &self.layer_name(l), &poly));
            }
        }
        for (i, t) in pcb.texts.iter().enumerate() {
            let h = mm(t.height);
            out.push(Sx::list(
                "gr_text",
                vec![
                    Sx::str(t.text.as_str()),
                    at(abs_pt(t.pos), -(t.rot_deg as f64)),
                    layer_item(&self.layer_name(t.layer)),
                    uuid_item(uuid("text", i as u64, 0)),
                    effects(h, text_thickness(h), false),
                ],
            ));
        }
        for (i, d) in pcb.dimensions.iter().enumerate() {
            out.extend(self.dimension(i, d));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Sx {
        sexpr::parse(text).expect("writer output parses")
    }

    fn layer_of(x: &Sx) -> Option<&str> {
        x.value("layer")
    }

    /// A 4-layer board (the demo board with an inner stack) and a blind via from Top to Mid-Layer 1.
    fn blind_via_board() -> Pcb {
        let mut pcb = crate::model::demo_pcb();
        pcb.stackup = Stackup::with_copper_layers(4);
        pcb.vias.push(Via {
            pos: [Nm::from_mm(50.0), Nm::from_mm(20.0)],
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.2),
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Default::default()
        });
        pcb
    }

    /// Every object kind the writer knows: pours, keep-outs, planes, arcs, fills, regions, texts,
    /// dimensions, a custom pad, a slotted hole, a non-plated hole, a model, and a bottom part.
    fn rich_board() -> Pcb {
        let mut pcb = crate::model::demo_pcb_with_nets();
        let gnd = pcb.net_by_name("GND").unwrap();
        let vcc = pcb.net_by_name("VCC").unwrap();
        let mm = Nm::from_mm;
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![[mm(x0), mm(y0)], [mm(x1), mm(y0)], [mm(x1), mm(y1)], [mm(x0), mm(y1)]];
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND pour".into(),
            layer: Layer::Bottom,
            net: gnd,
            outline: rect(0.5, 0.5, 79.5, 63.5),
            priority: 1,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: rect(70.0, 2.0, 78.0, 6.0),
            rules: KeepOutRules::default(),
        });
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::TopOverlay),
            outline: rect(2.0, 2.0, 6.0, 6.0),
            rules: KeepOutRules::default(),
        });
        pcb.stackup = Stackup::with_copper_layers(4);
        pcb.stackup.layers.iter_mut().filter(|l| l.layer == Some(Layer::Mid(1))).for_each(|l| {
            l.plane = true;
            l.plane_net = gnd;
        });
        pcb.plane_splits.push(PlaneSplit {
            layer: Layer::Mid(2),
            net: vcc,
            outline: rect(10.0, 10.0, 30.0, 20.0),
        });
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: gnd,
            center: [mm(60.0), mm(40.0)],
            radius: mm(3.0),
            start_deg: 0.0,
            end_deg: 360.0,
            width: mm(0.25),
        });
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Mechanical(2),
            net: NetId::NONE,
            center: [mm(40.0), mm(40.0)],
            radius: mm(5.0),
            start_deg: 30.0,
            end_deg: 120.0,
            width: mm(0.1),
        });
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: vcc,
            min: [mm(5.0), mm(5.0)],
            max: [mm(8.0), mm(7.0)],
            rot_deg: 30.0,
        });
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Mechanical(3),
            net: NetId::NONE,
            min: [mm(5.0), mm(50.0)],
            max: [mm(9.0), mm(52.0)],
            rot_deg: 0.0,
        });
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Mechanical(2),
            net: NetId::NONE,
            outline: rect(60.0, 50.0, 70.0, 58.0),
            cutouts: vec![],
            generated: None,
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: [mm(0.0), mm(0.0)],
            b: [mm(80.0), mm(0.0)],
            width: mm(0.1),
        });
        pcb.dimensions.push(Dimension {
            locked: false,
            units: crate::model::DimUnits::Mm,
            precision: 2,
            layer: Layer::Mechanical(1),
            a: [mm(0.0), mm(64.0)],
            b: [mm(80.0), mm(64.0)],
            offset: mm(3.0),
            text_height: mm(1.5),
            line_width: mm(0.1),
            text: None,
        });
        // A footprint with every pad and graphic kind, placed on the back.
        let custom = PadDef {
            number: "1".into(),
            pos: [mm(-1.0), mm(0.0)],
            size: [mm(1.0), mm(1.0)],
            shape: PadShape::Rect,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            custom: vec![[mm(-0.5), mm(-0.5)], [mm(0.5), mm(-0.5)], [mm(0.5), mm(0.5)], [mm(-0.5), mm(0.5)]],
            mask_expansion: mm(0.1),
            paste_expansion: Some(mm(-0.05)),
            ..Default::default()
        };
        let slot = PadDef {
            number: "2".into(),
            pos: [mm(1.0), mm(0.0)],
            size: [mm(1.8), mm(1.8)],
            shape: PadShape::Rect,
            corner_radius: mm(0.45),
            hole: mm(0.8),
            layers: PadLayers::Through,
            slot: mm(1.6),
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "TEST-MIX".into(),
            description: "Test footprint".into(),
            prefix: "X".into(),
            pads: vec![custom, slot],
            graphics: vec![
                FpGraphic::Line {
                    layer: Layer::TopOverlay,
                    a: [mm(-2.0), mm(-1.5)],
                    b: [mm(2.0), mm(-1.5)],
                    width: mm(0.12),
                },
                FpGraphic::Circle {
                    layer: Layer::TopOverlay,
                    c: [mm(0.0), mm(1.5)],
                    r: mm(0.4),
                    width: mm(0.1),
                },
                FpGraphic::Arc {
                    layer: Layer::TopOverlay,
                    c: [mm(0.0), mm(0.0)],
                    r: mm(2.2),
                    start_deg: 200.0,
                    end_deg: 340.0,
                    width: mm(0.12),
                },
            ],
            courtyard: [[mm(-3.0), mm(-2.0)], [mm(3.0), mm(2.0)]],
            courtyard_estimated: false,
            npth: vec![([mm(-2.0), mm(1.5)], mm(1.2))],
            bodies: vec![],
            show_designator: true,
            net_ties: vec![],
            models: vec![ModelRef {
                path: "${KICAD8_3DMODEL_DIR}/x.step".into(),
                offset: [mm(0.0), mm(0.0), mm(0.5)],
                rot_deg: [0.0; 3],
                scale: 1.0,
            }],
            texts: vec![],
        };
        pcb.fp_defs.insert("TEST-MIX".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 4242,
            footprint: "TEST-MIX".into(),
            designator: "X1".into(),
            comment: "mix".into(),
            pos: [mm(60.0), mm(20.0)],
            rot_deg: 45.0,
            bottom: true,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), gnd), ("2".into(), vcc)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.vias[0].tented = [true, false];
        pcb
    }

    #[test]
    fn rich_board_has_every_object_kind() {
        let x = parse(&write(&rich_board()));
        let on = |head: &str, layer: &str| x.children(head).filter(|c| layer_of(c) == Some(layer)).count();
        // Pour, plane, plane split, copper fill and the keep-out with every layer; the keep-out on
        // one layer is a graphic polygon instead.
        assert_eq!(x.children("zone").count(), 5);
        assert_eq!(x.children("zone").filter(|z| z.child("keepout").is_some()).count(), 1);
        assert_eq!(on("gr_poly", "User.2"), 1, "non-copper region");
        assert_eq!(
            x.children("gr_arc").filter(|a| layer_of(a) == Some("User.2")).count(),
            1,
            "a 90 degree arc is one piece"
        );
        assert_eq!(x.children("arc").count(), 2, "full copper circle as two arcs");
        assert_eq!(x.children("dimension").count(), 1);
        let fp = x.children("footprint").last().unwrap();
        assert_eq!(fp.value("layer"), Some("B.Cu"));
        assert_eq!(fp.children("pad").count(), 3, "two pads and one hole");
        assert!(fp.children("pad").any(|p| p.arg(2) == Some("custom")));
        assert!(fp.children("pad").any(|p| p.child("drill").is_some_and(|d| d.has_flag("oval"))));
        assert!(fp.children("pad").any(|p| p.arg(0) == Some("")));
        assert!(fp.child("model").is_some());
    }

    #[test]
    fn demo_board_writes_and_reads_back() {
        let pcb = crate::model::demo_pcb_with_nets();
        let text = write(&pcb);
        assert_eq!(text, write(&pcb), "output is deterministic");
        let x = parse(&text);
        assert_eq!(x.head(), Some("kicad_pcb"));
        assert_eq!(x.value("version"), Some("20240108"));
        assert_eq!(x.value("generator"), Some("pcbcraft"));
        assert_eq!(x.child("general").unwrap().value_num("thickness"), Some(1.6));
        assert_eq!(x.child("setup").unwrap().value_num("pad_to_mask_clearance"), Some(0.05));

        assert_eq!(x.children("footprint").count(), pcb.footprints.len());
        let segments: usize = pcb.tracks.iter().map(|t| t.points.windows(2).filter(|w| w[0] != w[1]).count()).sum();
        assert_eq!(x.children("segment").count(), segments);
        assert_eq!(x.children("via").count(), pcb.vias.len());
        assert_eq!(x.children("net").count(), pcb.nets.len() + 1, "nets plus the empty net 0");

        // The board origin sits at (100, 100) mm: SW1 is at (14, 14) on the board.
        let sw1 = x.children("footprint").next().unwrap();
        assert_eq!(sw1.xy("at"), Some((114.0, 114.0)));
        // Its pads: four-point courtyard rectangle on F.CrtYd, pad 1 on the front copper.
        assert!(sw1.children("fp_rect").any(|r| layer_of(r) == Some("F.CrtYd")));

        // Rounded rectangle outline: four lines and four arcs on Edge.Cuts.
        let edge = |head: &str| x.children(head).filter(|c| layer_of(c) == Some("Edge.Cuts")).count();
        assert_eq!(edge("gr_line"), 4);
        assert_eq!(edge("gr_arc"), 4);

        // C1 is a top part turned a quarter turn: KiCad turns counter-clockwise, so the file says 270.
        let c1 = x.children("footprint").nth(8).unwrap();
        assert_eq!(c1.value("layer"), Some("F.Cu"));
        assert_eq!(c1.child("at").unwrap().arg_num(2), Some(270.0));
        let pad = c1.children("pad").next().unwrap();
        assert_eq!(pad.arg(1), Some("smd"));
        assert!(pad.child("layers").unwrap().args().iter().any(|l| l.text() == Some("F.Cu")));

        // The VCC track keeps its net number.
        let vcc = pcb.net_by_name("VCC").unwrap().0 as f64;
        let vcc_segment = x.children("segment").find(|s| s.child("net").and_then(|n| n.arg_num(0)) == Some(vcc));
        assert!(vcc_segment.is_some());
    }

    /// Angles equal modulo a full turn.
    fn same_turn(a: f64, b: f64) -> bool {
        let d = (a - b).rem_euclid(360.0);
        d < 1e-3 || 360.0 - d < 1e-3
    }

    #[test]
    fn footprint_pad_and_text_angles_round_trip() {
        let mut pcb = crate::model::demo_pcb();
        // Footprint 0 turned 90 with a rotated rectangular pad, a footprint text and a board text.
        pcb.footprints[0].bottom = false;
        pcb.footprints[0].rot_deg = 90.0;
        let name = pcb.footprints[0].footprint.clone();
        let def = pcb.fp_defs.get_mut(&name).expect("definition");
        def.pads[0].shape = PadShape::Rect;
        def.pads[0].size = [Nm::from_mm(1.2), Nm::from_mm(0.6)];
        def.pads[0].rot_deg = 30.0;
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(0.5), Nm::from_mm(-1.0)],
            text: "R-TEXT".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 45.0,
            style: None,
        });
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 60.0,
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(30.0), Nm::from_mm(30.0)],
            text: "BOARD".into(),
            height: Nm::from_mm(1.0),
            style: None,
        });

        let text = write(&pcb);
        // The file: footprint at -90, its pad at footprint angle + own angle = -90 - 30 = -120 (240), the
        // board text at -60 (300), the footprint text at -90 - 45 = -135 (225).
        let x = parse(&text);
        let fp0 = x.children("footprint").next().unwrap();
        assert_eq!(fp0.child("at").unwrap().arg_num(2), Some(270.0));
        assert_eq!(fp0.children("pad").next().unwrap().child("at").unwrap().arg_num(2), Some(240.0));
        let fp_text = fp0.children("fp_text").find(|t| t.arg(1) == Some("R-TEXT")).expect("footprint text");
        assert_eq!(fp_text.child("at").unwrap().arg_num(2), Some(225.0));
        let board_text = x.children("gr_text").find(|t| t.arg(0) == Some("BOARD")).expect("board text");
        assert_eq!(board_text.child("at").unwrap().arg_num(2), Some(300.0));

        let back = crate::interop::kicad::pcb::read(&text).expect("reads back").value;
        assert_eq!(back.footprints.len(), pcb.footprints.len());
        for (a, b) in pcb.footprints.iter().zip(&back.footprints) {
            assert!(same_turn(a.rot_deg as f64, b.rot_deg as f64), "footprint turn {} vs {}", a.rot_deg, b.rot_deg);
            let (da, db) = (pcb.def_of(a).unwrap(), back.def_of(b).unwrap());
            let (wa, wb) = (crate::pcb_geom::pads_world(&pcb, a), crate::pcb_geom::pads_world(&back, b));
            assert_eq!(wa.len(), wb.len());
            for (p, q) in wa.iter().zip(&wb) {
                assert!((p.x - q.x).abs() < 1e-3 && (p.y - q.y).abs() < 1e-3, "pad at {p:?} vs {q:?}");
            }
            for (pa, pb) in da.pads.iter().zip(&db.pads) {
                assert!(same_turn(pa.rot_deg as f64, pb.rot_deg as f64), "pad turn {} vs {}", pa.rot_deg, pb.rot_deg);
                assert!(same_turn((a.rot_deg + pa.rot_deg) as f64, (b.rot_deg + pb.rot_deg) as f64), "pad world turn");
            }
            for (ta, tb) in da.texts.iter().zip(&db.texts) {
                assert!(
                    same_turn(ta.rot_deg as f64, tb.rot_deg as f64),
                    "footprint text turn {} vs {}",
                    ta.rot_deg,
                    tb.rot_deg
                );
                assert_eq!(ta.text, tb.text);
            }
        }
        let board = back.texts.iter().find(|t| t.text == "BOARD").expect("board text");
        assert!(same_turn(board.rot_deg as f64, 60.0), "board text turn {}", board.rot_deg);
    }

    #[test]
    fn bottom_footprint_is_mirrored_onto_the_back() {
        let mut pcb = crate::model::demo_pcb();
        // C1 (index 8) turned to the back: its pads and silk go to B.Cu, x mirrored in the file.
        pcb.footprints[8].bottom = true;
        pcb.footprints[8].rot_deg = 0.0;
        let x = parse(&write(&pcb));
        let c1 = x.children("footprint").nth(8).unwrap();
        assert_eq!(c1.value("layer"), Some("B.Cu"));
        assert_eq!(c1.child("at").unwrap().arg_num(2), None);
        let pad1 = c1.children("pad").next().unwrap();
        // The pad at x = -0.8 mm of the definition lands at +0.8 mm on the back.
        assert_eq!(pad1.child("at").unwrap().arg_num(0), Some(0.8));
        assert!(pad1.child("layers").unwrap().args().iter().any(|l| l.text() == Some("B.Cu")));
        assert!(c1.children("fp_line").any(|l| layer_of(l) == Some("B.SilkS")));
    }

    #[test]
    fn four_layer_board_with_blind_via() {
        let pcb = blind_via_board();
        let x = parse(&write(&pcb));

        assert!((x.child("general").unwrap().value_num("thickness").unwrap() - 1.6).abs() < 1e-9);
        let layers: Vec<&str> = x.child("layers").unwrap().args().iter().filter_map(|e| e.arg(0)).collect();
        assert!(layers.contains(&"F.Cu") && layers.contains(&"In1.Cu") && layers.contains(&"In2.Cu") && layers.contains(&"B.Cu"));
        assert!(!layers.contains(&"In3.Cu"));

        let stack = x.child("setup").unwrap().child("stackup").unwrap();
        let copper = stack.children("layer").filter(|l| l.value("type") == Some("copper")).count();
        assert_eq!(copper, 4);
        assert_eq!(stack.children("layer").filter(|l| l.value("type") == Some("core")).count(), 3);

        let blind = x.children("via").find(|v| v.has_flag("blind")).expect("a blind via");
        let span: Vec<&str> = blind.child("layers").unwrap().args().iter().filter_map(|s| s.text()).collect();
        assert_eq!(span, vec!["F.Cu", "In1.Cu"]);
        assert_eq!(blind.xy("at"), Some((150.0, 120.0)));
        assert_eq!(blind.value_num("drill"), Some(0.2));
    }

    #[test]
    fn an_outline_away_from_the_origin_is_written_where_it_is() {
        let mut pcb = Pcb::default();
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        let text = write(&pcb);
        let edge: Vec<&str> = text.split("(gr_line").skip(1).filter(|b| b.contains("\"Edge.Cuts\"")).collect();
        assert_eq!(edge.len(), 4, "{text}");
        // KiCad's y is down as ours: every corner is the outline's corner plus the page offset.
        for (x, y) in [(110, 120), (170, 120), (170, 160), (110, 160)] {
            assert!(edge.iter().any(|l| l.contains(&format!("(start {x} {y})"))), "corner ({x}, {y}) in {edge:?}");
        }
        assert!(text.contains("(paper \"A4\")"));
    }

    #[test]
    fn rounded_corner_arcs_lie_on_the_corner_circle() {
        // The default outline's corner arc: centre (W-r, r), mid point 45 degrees in.
        let pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(10.0),
            corner: Nm::from_mm(2.0),
            ..Pcb::default()
        };
        let x = parse(&write(&pcb));
        let arc = x.children("gr_arc").next().unwrap();
        let (s, m, e) = (arc.xy("start").unwrap(), arc.xy("mid").unwrap(), arc.xy("end").unwrap());
        assert_eq!(s, (118.0, 100.0));
        assert_eq!(e, (120.0, 102.0));
        let d = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((m.0 - (118.0 + d)).abs() < 1e-6 && (m.1 - (102.0 - d)).abs() < 1e-6);
    }
}
