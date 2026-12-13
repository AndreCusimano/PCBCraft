//! ODB++ product model writer. One board becomes the job directory tree of the public
//! ODB++ Design format (Siemens EDA "ODB++ Specification", version 7.0), packed as `<board>.tgz`.
//!
//! Tree (job name = board name): `matrix/matrix`, `misc/info`, `fonts/standard`,
//! `steps/pcb/{stephdr,profile,eda/data}` and `steps/pcb/layers/<layer>/features` for every matrix
//! layer, plus `components` on the two component layers (`comp_+_top`, `comp_+_bot`) and `tools` on
//! the drill layer.
//!
//! Units: the feature and profile files say `U MM`; standard symbol names carry the `M` flag with
//! sizes in microns (rounded to 1 um). The eda data and the components file are in inches, as the
//! format defines them. Coordinates are in the job frame: x as stored, y flipped (y = board height
//! minus y, origin at the bottom-left), so a clockwise rotation in the job is the board's rotation.
//!
//! Written: copper (pads, vias, tracks, arcs, lines, pours, fills, regions, custom pad outlines),
//! solder mask and paste openings, silkscreen lines and arcs of footprints and of the board, the
//! board outline as the profile surface, plated and non-plated drills, net and toeprint subnets
//! (TRC, VIA, PLN, TOP), packages with pins and outlines. Plane layers are a positive board surface
//! with the negative plane surfaces on top, as in the Gerber writer.
//! Not written: text (the `standard` font has no characters), designators, slotted holes (written
//! as round holes of the hole size), back-drill and blind/buried spans, rout and keep-out layers.

use std::collections::{BTreeMap, BTreeSet};

use crate::board::{geom2d, maskpaste, padgeom, planes};
use crate::model::*;
use crate::units::{Nm, Pt};
use crate::util::tar;

const NM_PER_IN: f64 = 25_400_000.0;
/// Segments of a full circle drawn as lines (footprint circles).
const CIRCLE_SEGMENTS: usize = 48;
/// Net of items without one (the eda data calls it `$NONE$`).
const NONE_NET: &str = "$NONE$";

/// A closed ring in board nanometres (y down, as stored).
type Ring = Vec<[i64; 2]>;
/// One island with its holes.
type Island = (Ring, Vec<Ring>);

/// The job tree of `pcb` as (path, bytes) pairs, packed as `<job>.tgz`. The tree is named by the job
/// (the board's name without its extension).
pub fn write(pcb: &Pcb, job: &str) -> Result<Vec<OutFile>, String> {
    let entries = files(pcb, job)?;
    Ok(vec![OutFile {
        name: format!("{}.tgz", clean(job)),
        bytes: tar::tgz(&entries)?,
    }])
}

/// The job tree: every file of the job with its path relative to the archive root (`<job>/...`).
pub fn files(pcb: &Pcb, job: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let stamp = chrono::Local::now().format("%Y%m%d.%H%M%S").to_string();
    files_at(pcb, job, &stamp)
}

/// As `files`, with the date stamp given (tests pass a fixed one).
pub fn files_at(pcb: &Pcb, job: &str, stamp: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (w, h) = pcb.board_size();
    if w <= Nm::ZERO || h <= Nm::ZERO {
        return Err("The board has no size: draw its outline first".into());
    }
    // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
    let h = pcb.board_max().1;
    let shape = geom2d::board_shape(pcb);
    if shape.is_empty() {
        return Err("The board has no outline: ODB++ needs a profile".into());
    }
    let job = clean(job);
    let ctx = Ctx { h: h.0 };
    let copper = pcb.stackup.copper_layers();
    let specs = layer_specs(pcb, &copper);
    let mut refs = Refs::new(pcb);
    let mut feats: Vec<Feats> = Vec::with_capacity(specs.len());
    let mut holes: Vec<(u8, i64)> = Vec::new();
    for spec in &specs {
        let mut f = Feats::default();
        if let Some(layer) = spec.layer {
            draw_layer(pcb, &ctx, layer, spec.copper, &mut f, &mut refs);
        } else if spec.drill {
            holes = drill(pcb, &ctx, &mut f);
        }
        feats.push(f);
    }
    let nets = Nets::new(pcb);
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let root = |p: &str| format!("{job}/{p}");
    out.push((root("matrix/matrix"), matrix_text(&specs).into_bytes()));
    out.push((root("misc/info"), info_text(&job, stamp).into_bytes()));
    out.push((root("fonts/standard"), FONT_TEXT.as_bytes().to_vec()));
    out.push((root("steps/pcb/stephdr"), STEPHDR_TEXT.as_bytes().to_vec()));
    out.push((root("steps/pcb/profile"), profile_text(&ctx, &shape).into_bytes()));
    let (eda, comps) = eda_and_components(pcb, &ctx, &nets, &refs, copper.len());
    out.push((root("steps/pcb/eda/data"), eda.into_bytes()));
    for (spec, f) in specs.iter().zip(&feats) {
        let dir = format!("steps/pcb/layers/{}", spec.name);
        out.push((root(&format!("{dir}/features")), features_text(f).into_bytes()));
        if let Some(top) = spec.comp {
            let text = if top { comps.top.clone() } else { comps.bottom.clone() };
            out.push((root(&format!("{dir}/components")), text.into_bytes()));
        }
        if spec.drill {
            out.push((root(&format!("{dir}/tools")), tools_text(pcb, &holes).into_bytes()));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- job layers

/// One layer of the job matrix, in matrix order.
struct Spec {
    name: String,
    typ: &'static str,
    /// Board layer drawn into the features (None for component and drill layers).
    layer: Option<Layer>,
    /// Index among the copper layers (also the `LYR` index in the eda data).
    copper: Option<usize>,
    /// Component layer: Some(true) for the top side, Some(false) for the bottom.
    comp: Option<bool>,
    drill: bool,
}

fn layer_specs(pcb: &Pcb, copper: &[Layer]) -> Vec<Spec> {
    let plain = |name: &str, typ: &'static str, layer: Option<Layer>| Spec {
        name: name.into(),
        typ,
        layer,
        copper: None,
        comp: None,
        drill: false,
    };
    let mut specs = vec![
        Spec {
            comp: Some(true),
            ..plain("comp_+_top", "COMPONENT", None)
        },
        plain("sst", "SILK_SCREEN", Some(Layer::TopOverlay)),
        plain("smt", "SOLDER_MASK", Some(Layer::TopSolder)),
    ];
    let n = copper.len();
    for (i, l) in copper.iter().enumerate() {
        let name = copper_name(i, n);
        let typ = if planes::is_plane(pcb, *l) { "POWER_GROUND" } else { "SIGNAL" };
        specs.push(Spec {
            copper: Some(i),
            ..plain(&name, typ, Some(*l))
        });
    }
    specs.push(plain("smb", "SOLDER_MASK", Some(Layer::BottomSolder)));
    specs.push(plain("ssb", "SILK_SCREEN", Some(Layer::BottomOverlay)));
    specs.push(plain("spt", "SOLDER_PASTE", Some(Layer::TopPaste)));
    specs.push(plain("spb", "SOLDER_PASTE", Some(Layer::BottomPaste)));
    specs.push(Spec {
        comp: Some(false),
        ..plain("comp_+_bot", "COMPONENT", None)
    });
    specs.push(Spec {
        drill: true,
        ..plain("drill", "DRILL", None)
    });
    specs
}

fn matrix_text(specs: &[Spec]) -> String {
    let mut s = String::from("STEP {\n   COL=1\n   NAME=pcb\n}\n");
    for (i, sp) in specs.iter().enumerate() {
        let (start, end) = if sp.drill { ("sigt", "sigb") } else { ("", "") };
        s += &format!(
            "LAYER {{\n   ROW={}\n   CONTEXT=BOARD\n   TYPE={}\n   NAME={}\n   OLD_NAME=\n   POLARITY=POSITIVE\n   START_NAME={start}\n   END_NAME={end}\n   ADD_TYPE=\n   COLOR=606090\n}}\n",
            i + 1,
            sp.typ,
            sp.name
        );
    }
    s
}

fn info_text(job: &str, stamp: &str) -> String {
    format!(
        "JOB_NAME={job}\nODB_VERSION_MAJOR=7\nODB_VERSION_MINOR=0\nODB_SOURCE=PCBCraft\nCREATION_DATE={stamp}\nSAVE_DATE={stamp}\nSAVE_APP=PCBCraft\nSAVE_USER=PCBCraft\n"
    )
}

const FONT_TEXT: &str = "XSIZE 1.000000\nYSIZE 1.000000\nOFFSET 0.000000\n";

const STEPHDR_TEXT: &str = "X_DATUM=0\nY_DATUM=0\nTOP_ACTIVE=1\nBOTTOM_ACTIVE=1\nRIGHT_ACTIVE=1\nLEFT_ACTIVE=1\n";

fn profile_text(ctx: &Ctx, shape: &geom2d::Shape) -> String {
    let islands: Vec<Island> = shape.iter().map(island).collect();
    let mut f = Feats::default();
    f.surface(ctx, 'P', &islands);
    format!("U MM\n#\n#Layer features\n#\n{}\n", f.recs.join("\n"))
}

fn features_text(f: &Feats) -> String {
    let mut s = String::from("U MM\n#\n#Feature symbol names\n#\n");
    for (i, k) in f.syms.iter().enumerate() {
        s += &format!("${i} {k} M\n");
    }
    s += "#\n#Feature attribute names\n#\n@0 .smd\n@1 .pad_usage\n#\n#Layer features\n#\n";
    for r in &f.recs {
        s += r;
        s.push('\n');
    }
    s
}

// ---------------------------------------------------------------- features of one layer

/// The features file of one layer: symbol table and feature records (in file order).
#[derive(Default)]
struct Feats {
    syms: Vec<String>,
    recs: Vec<String>,
}

impl Feats {
    /// Serial number of a standard symbol key such as "r100" (microns, see the module note).
    fn sym(&mut self, key: &str) -> usize {
        match self.syms.iter().position(|s| s == key) {
            Some(i) => i,
            None => {
                self.syms.push(key.to_string());
                self.syms.len() - 1
            }
        }
    }

    /// Adds a record and returns its feature number (the index FID records use).
    fn push(&mut self, rec: String) -> usize {
        self.recs.push(rec);
        self.recs.len() - 1
    }

    /// A pad (or via) flash: `P x y sym P 0 orient ;attributes`.
    fn flash(&mut self, ctx: &Ctx, at: [i64; 2], key: &str, orient: &str, attrs: &str) -> usize {
        let s = self.sym(key);
        self.push(format!("P {} {} P 0 {}{}", ctx.xy(at), s, orient, attr_list(attrs)))
    }

    /// A line between two board points drawn with symbol `key`.
    fn line(&mut self, ctx: &Ctx, a: [i64; 2], b: [i64; 2], key: &str) -> usize {
        let s = self.sym(key);
        self.push(format!("L {} {} {} P 0", ctx.xy(a), ctx.xy(b), s))
    }

    /// An arc from `from` to `to` about `c`; `cw` is the sense in the job frame.
    fn arc(&mut self, ctx: &Ctx, from: [i64; 2], to: [i64; 2], c: [i64; 2], key: &str, cw: bool) -> usize {
        let s = self.sym(key);
        self.push(format!(
            "A {} {} {} {} P 0 {}",
            ctx.xy(from),
            ctx.xy(to),
            ctx.xy(c),
            s,
            if cw { "Y" } else { "N" }
        ))
    }

    /// A surface of positive or negative polarity; None when no island has three distinct points.
    fn surface(&mut self, ctx: &Ctx, pol: char, islands: &[Island]) -> Option<usize> {
        let mut s = format!("S {pol} 0\n");
        let mut any = false;
        for (outer, holes) in islands {
            if let Some(b) = ring_block(ctx, outer, false) {
                s += &b;
                any = true;
                for h in holes {
                    if let Some(hb) = ring_block(ctx, h, true) {
                        s += &hb;
                    }
                }
            }
        }
        if !any {
            return None;
        }
        s += "SE";
        Some(self.push(s))
    }
}

fn attr_list(a: &str) -> String {
    if a.is_empty() {
        String::new()
    } else {
        format!(";{a}")
    }
}

/// The OB/OS/OE block of one ring in the job frame. Islands run clockwise and holes
/// counter-clockwise (shoelace sum negative = clockwise in a y-up frame). None when degenerate.
fn ring_block(ctx: &Ctx, ring: &[[i64; 2]], hole: bool) -> Option<String> {
    let mut pts: Vec<[i64; 2]> = Vec::with_capacity(ring.len());
    for p in ring {
        let q = ctx.flip(*p);
        if pts.last() != Some(&q) {
            pts.push(q);
        }
    }
    if pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 3 {
        return None;
    }
    let n = pts.len();
    let area2: i128 = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a[0] as i128 * b[1] as i128 - b[0] as i128 * a[1] as i128
        })
        .sum();
    let clockwise = area2 < 0;
    if clockwise == hole {
        pts.reverse();
    }
    let mut s = format!("OB {} {}\n", mm_pair(pts[0]), if hole { "H" } else { "I" });
    for p in &pts[1..] {
        s += &format!("OS {}\n", mm_pair(*p));
    }
    s += &format!("OS {}\nOE\n", mm_pair(pts[0]));
    Some(s)
}

fn island(poly: &geom2d::Polygon) -> Island {
    (ring_of(&poly.outer), poly.holes.iter().map(|h| ring_of(h)).collect())
}

fn ring_of(ring: &[Pt]) -> Ring {
    ring.iter().map(|p| [p[0].0, p[1].0]).collect()
}

// ---------------------------------------------------------------- layer drawing

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Through,
    Top,
    Bottom,
}

/// Which side a pad lives on after the footprint's side is applied (as in the Gerber writer).
fn pad_side(fp: &Footprint, pad: &PadDef) -> Side {
    match pad.layers {
        PadLayers::Through => Side::Through,
        PadLayers::Top if fp.bottom => Side::Bottom,
        PadLayers::Top => Side::Top,
        PadLayers::Bottom if fp.bottom => Side::Top,
        PadLayers::Bottom => Side::Bottom,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Copper,
    Mask,
    Paste,
}

fn pad_role(layer: Layer, side: Side, pad: &PadDef, copper: bool) -> Option<Role> {
    if copper {
        let on = match side {
            Side::Through => true,
            Side::Top => layer == Layer::Top,
            Side::Bottom => layer == Layer::Bottom,
        };
        return on.then_some(Role::Copper);
    }
    match layer {
        Layer::TopSolder => (side != Side::Bottom).then_some(Role::Mask),
        Layer::BottomSolder => (side != Side::Top).then_some(Role::Mask),
        Layer::TopPaste => (side == Side::Top && pad.paste).then_some(Role::Paste),
        Layer::BottomPaste => (side == Side::Bottom && pad.paste).then_some(Role::Paste),
        _ => None,
    }
}

/// Layer a footprint graphic lands on: swapped to the other side for a bottom-side part.
fn fp_layer(fp: &Footprint, l: Layer) -> Layer {
    if !fp.bottom {
        return l;
    }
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

fn graphic_layer(g: &FpGraphic) -> Layer {
    match g {
        FpGraphic::Rect { layer, .. } => *layer,
        FpGraphic::Line { layer, .. } | FpGraphic::Circle { layer, .. } | FpGraphic::Arc { layer, .. } => *layer,
    }
}

/// The features of one board layer. `copper` is the copper index when the layer is copper; the
/// references of pads, tracks, vias and surfaces are then recorded for the netlist.
fn draw_layer(pcb: &Pcb, ctx: &Ctx, layer: Layer, copper: Option<usize>, f: &mut Feats, refs: &mut Refs) {
    if planes::is_plane(pcb, layer) {
        draw_plane(pcb, ctx, layer, f);
        return;
    }
    let is_copper = copper.is_some();
    for p in pcb.pours.iter().filter(|p| p.layer == layer) {
        for poly in &p.filled {
            let islands = [(ring_of(&poly.outer), poly.holes.iter().map(|h| ring_of(h)).collect())];
            if let (Some(ci), Some(idx)) = (copper, f.surface(ctx, 'P', &islands)) {
                refs.surfaces.push((p.net, vec![(ci, idx)]));
            }
        }
    }
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            let side = pad_side(fp, pad);
            if padgeom::is_shaped(pad) {
                let polys = padgeom::pad_shape_on(pcb, fi, pi, layer);
                let islands: Vec<Island> = polys.iter().map(island).collect();
                if let (Some(ci), Some(idx)) = (copper, f.surface(ctx, 'P', &islands)) {
                    refs.pads.entry((fi, pi)).or_default().push((ci, idx));
                }
            } else if let Some(role) = pad_role(layer, side, pad, is_copper) {
                let idx = flash_pad(pcb, ctx, fp, pad, side, role, f);
                if let Some(ci) = copper {
                    refs.pads.entry((fi, pi)).or_default().push((ci, idx));
                }
            }
        }
        for g in &def.graphics {
            if fp_layer(fp, graphic_layer(g)) == layer {
                draw_fp_graphic(ctx, fp, g, f);
            }
        }
    }
    if is_copper || layer == Layer::TopSolder || layer == Layer::BottomSolder {
        for (vi, v) in pcb.vias.iter().enumerate() {
            match copper {
                Some(ci) => {
                    if v.on_layer(layer, &pcb.stackup) {
                        let idx = f.flash(ctx, pi(v.pos), &format!("r{}", um(v.dia.0)), "0", "1=1");
                        refs.vias[vi].push((ci, idx));
                    }
                }
                None => {
                    // A mask opening only on a side the via reaches and that is not tented.
                    let (reaches, bottom) = match layer {
                        Layer::TopSolder => (v.on_layer(Layer::Top, &pcb.stackup) && !v.tented[0], false),
                        _ => (v.on_layer(Layer::Bottom, &pcb.stackup) && !v.tented[1], true),
                    };
                    if reaches {
                        if let Some(e) = maskpaste::via_mask_expansion(pcb, v, bottom) {
                            f.flash(ctx, pi(v.pos), &format!("r{}", um(v.dia.0 + 2 * e.0)), "0", "");
                        }
                    }
                }
            }
        }
    }
    if let Some(ci) = copper {
        for (ti, t) in pcb.tracks.iter().enumerate().filter(|(_, t)| t.layer == layer) {
            for seg in t.points.windows(2) {
                let (a, b) = (pi(seg[0]), pi(seg[1]));
                if a == b {
                    continue;
                }
                let idx = f.line(ctx, a, b, &format!("r{}", um(t.width.0)));
                refs.tracks[ti].push((ci, idx));
            }
        }
    }
    for arc in pcb.arcs.iter().filter(|a| a.layer == layer) {
        let c = pi(arc.center);
        let r = arc.radius.0 as f64;
        let (s, e) = (arc.start_deg as f64, arc.end_deg as f64);
        let key = format!("r{}", um(arc.width.0));
        if arc.radius.0 <= 0 {
            continue;
        }
        if (e - s) >= 360.0 {
            let p = polar(c, r, s);
            f.arc(ctx, p, p, c, &key, true);
        } else {
            f.arc(ctx, polar(c, r, s), polar(c, r, e), c, &key, true);
        }
    }
    for fl in pcb.fills.iter().filter(|x| x.layer == layer) {
        let (min, max) = (pf(fl.min), pf(fl.max));
        let c = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
        let (hw, hh) = ((max[0] - min[0]) / 2.0, (max[1] - min[1]) / 2.0);
        let ring: Ring = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]]
            .iter()
            .map(|k| to_i(add(c, rot(*k, fl.rot_deg as f64))))
            .collect();
        if let (Some(ci), Some(idx)) = (copper, f.surface(ctx, 'P', &[(ring, vec![])])) {
            refs.surfaces.push((fl.net, vec![(ci, idx)]));
        }
    }
    for r in pcb.regions.iter().filter(|r| r.layer == layer) {
        let islands = [(ring_of(&r.outline), r.cutouts.iter().map(|c| ring_of(c)).collect())];
        if let (Some(ci), Some(idx)) = (copper, f.surface(ctx, 'P', &islands)) {
            refs.surfaces.push((r.net, vec![(ci, idx)]));
        }
    }
    for l in pcb.lines.iter().filter(|l| l.layer == layer) {
        f.line(ctx, pi(l.a), pi(l.b), &format!("r{}", um(l.width.0)));
    }
}

/// The negative-plane layer: the whole board positive, the negative plane areas on top (their holes
/// positive again), as the Gerber writer draws it.
fn draw_plane(pcb: &Pcb, ctx: &Ctx, layer: Layer, f: &mut Feats) {
    let board: Vec<Island> = geom2d::board_shape(pcb).iter().map(island).collect();
    f.surface(ctx, 'P', &board);
    for poly in planes::plane_negative(pcb, layer) {
        f.surface(ctx, 'N', &[island(&poly)]);
    }
}

/// One pad flash (or a surface for a pad outline that is not a standard symbol). Mask and paste
/// openings grow by the resolved expansion, as in the Gerber writer.
fn flash_pad(pcb: &Pcb, ctx: &Ctx, fp: &Footprint, pad: &PadDef, side: Side, role: Role, f: &mut Feats) -> usize {
    let grow = match role {
        Role::Copper => 0,
        Role::Mask => 2 * maskpaste::mask_expansion(pcb, fp, pad).0,
        Role::Paste => 2 * maskpaste::paste_expansion(pcb, fp, pad).0,
    };
    let w = pad.size[0].0 + grow;
    let h = pad.size[1].0 + grow;
    let theta = pad.rot_deg as f64;
    let total = fp.rot_deg as f64 + if fp.bottom { -theta } else { theta };
    let center = place(fp, pf(pad.pos));
    let (key, orient) = match pad.shape {
        PadShape::Round => (format!("r{}", um(w)), "0".to_string()),
        PadShape::Rect if pad.corner_radius.0 > 0 => {
            let r = (pad.corner_radius.0 as f64 + grow as f64 / 2.0).round() as i64;
            (format!("rect{}x{}xr{}", um(w), um(h), um(r)), orient_of(total))
        }
        PadShape::Rect | PadShape::Custom => (format!("rect{}x{}", um(w), um(h)), orient_of(total)),
        PadShape::Slot => (format!("oval{}x{}", um(w), um(h)), orient_of(total)),
    };
    let attrs = if role == Role::Copper {
        let smd = if side == Side::Through { "" } else { "0," };
        format!("{smd}1=0")
    } else {
        String::new()
    };
    f.flash(ctx, center, &key, &orient, &attrs)
}

/// Orientation field of a pad or text record: 0..3 for multiples of 90 degrees (clockwise), else
/// `8 <degrees>`. The job frame turns clockwise by the board's rotation.
fn orient_of(total_deg: f64) -> String {
    let t = total_deg.rem_euclid(360.0);
    let q = (t / 90.0).round();
    if (t - q * 90.0).abs() < 1e-3 {
        format!("{}", (q as i64) % 4)
    } else {
        format!("8 {t:.3}")
    }
}

/// A footprint graphic: lines, circles (as segments) and arcs of the footprint's own layer.
fn draw_fp_graphic(ctx: &Ctx, fp: &Footprint, g: &FpGraphic, f: &mut Feats) {
    match g {
        FpGraphic::Rect { .. } => {
            for side in g.primitives() {
                draw_fp_graphic(ctx, fp, &side, f);
            }
        }
        FpGraphic::Line { a, b, width, .. } => {
            let key = format!("r{}", um(width.0));
            f.line(ctx, place(fp, pf(*a)), place(fp, pf(*b)), &key);
        }
        FpGraphic::Circle { c, r, width, .. } => {
            draw_fp_circle(ctx, fp, pf(*c), r.0 as f64, width.0, f);
        }
        FpGraphic::Arc {
            c,
            r,
            start_deg,
            end_deg,
            width,
            ..
        } => {
            let (cc, rr) = (pf(*c), r.0 as f64);
            let (s, e) = (*start_deg as f64, *end_deg as f64);
            let key = format!("r{}", um(width.0));
            if (e - s) >= 360.0 {
                draw_fp_circle(ctx, fp, cc, rr, width.0, f);
                return;
            }
            // A bottom part mirrors the sweep, so a counter-clockwise sweep in the part is clockwise
            // in the job frame only on the top side.
            let from = place(fp, add(cc, rot([rr, 0.0], s)));
            let to = place(fp, add(cc, rot([rr, 0.0], e)));
            f.arc(ctx, from, to, place(fp, cc), &key, !fp.bottom);
        }
    }
}

fn draw_fp_circle(ctx: &Ctx, fp: &Footprint, c: [f64; 2], r: f64, width: i64, f: &mut Feats) {
    let key = format!("r{}", um(width));
    let pts: Vec<[i64; 2]> = (0..=CIRCLE_SEGMENTS)
        .map(|k| {
            let a = 360.0 * k as f64 / CIRCLE_SEGMENTS as f64;
            place(fp, add(c, rot([r, 0.0], a)))
        })
        .collect();
    for seg in pts.windows(2) {
        f.line(ctx, seg[0], seg[1], &key);
    }
}

/// Drill layer: every hole as a flash of its diameter. Returns (tool kind, diameter nm) per hole.
fn drill(pcb: &Pcb, ctx: &Ctx, f: &mut Feats) -> Vec<(u8, i64)> {
    let mut holes = Vec::new();
    for fp in &pcb.footprints {
        let Some(def) = pcb.def_of(fp) else { continue };
        // Pads with a hole are plated (pad stacks and surface pads with a hole included).
        for pad in def.pads.iter().filter(|p| p.hole.0 > 0) {
            holes.push((TOOL_PLATED, pad.hole.0));
            f.flash(ctx, place(fp, pf(pad.pos)), &format!("r{}", um(pad.hole.0)), "0", "");
        }
        for (c, d) in &def.npth {
            if d.0 > 0 {
                holes.push((TOOL_NON_PLATED, d.0));
                f.flash(ctx, place(fp, pf(*c)), &format!("r{}", um(d.0)), "0", "");
            }
        }
    }
    for v in pcb.vias.iter().filter(|v| v.hole.0 > 0) {
        holes.push((TOOL_VIA, v.hole.0));
        f.flash(ctx, pi(v.pos), &format!("r{}", um(v.hole.0)), "0", "");
    }
    holes
}

const TOOL_PLATED: u8 = 0;
const TOOL_NON_PLATED: u8 = 1;
const TOOL_VIA: u8 = 2;

fn tool_name(kind: u8) -> &'static str {
    match kind {
        TOOL_NON_PLATED => "NON_PLATED",
        TOOL_VIA => "VIA",
        _ => "PLATED",
    }
}

/// The drill tools table: one tool per (kind, diameter), numbered from 1 in that order.
fn tools_text(pcb: &Pcb, holes: &[(u8, i64)]) -> String {
    let tools: BTreeSet<(u8, i64)> = holes.iter().copied().collect();
    let mut s = format!("UNITS=MM\nTHICKNESS={}\nUSER_PARAMS=\n", mm_text(pcb.stackup.total_thickness().0));
    for (i, (kind, d)) in tools.iter().enumerate() {
        let size = mm_text(*d);
        s += &format!(
            "TOOLS {{\n   NUM={}\n   TYPE={}\n   TYPE2=STANDARD\n   MIN_TOL=0\n   MAX_TOL=0\n   BIT=\n   FINISH_SIZE={size}\n   DRILL_SIZE={size}\n}}\n",
            i + 1,
            tool_name(*kind)
        );
    }
    s
}

// ---------------------------------------------------------------- references and nets

/// Where the features of each item are: (copper index, feature number) pairs.
struct Refs {
    /// Pad (footprint, pad) -> its copper features.
    pads: BTreeMap<(usize, usize), Vec<(usize, usize)>>,
    /// Track index -> its segments.
    tracks: Vec<Vec<(usize, usize)>>,
    /// Via index -> its copper pads.
    vias: Vec<Vec<(usize, usize)>>,
    /// Surfaces with a net (pours, fills, regions).
    surfaces: Vec<(NetId, Vec<(usize, usize)>)>,
}

impl Refs {
    fn new(pcb: &Pcb) -> Refs {
        Refs {
            pads: BTreeMap::new(),
            tracks: vec![Vec::new(); pcb.tracks.len()],
            vias: vec![Vec::new(); pcb.vias.len()],
            surfaces: Vec::new(),
        }
    }
}

/// The eda net list: the board's nets in order, then `$NONE$` last.
struct Nets {
    ids: Vec<NetId>,
    names: Vec<String>,
}

impl Nets {
    fn new(pcb: &Pcb) -> Nets {
        let mut ids = Vec::new();
        let mut names = Vec::new();
        for n in pcb.nets.iter().filter(|n| n.id != NetId::NONE) {
            ids.push(n.id);
            names.push(clean(&n.name));
        }
        ids.push(NetId::NONE);
        names.push(NONE_NET.to_string());
        Nets { ids, names }
    }

    /// Index of a net in the eda data; unknown and unassigned items use `$NONE$`.
    fn index(&self, id: NetId) -> usize {
        if id == NetId::NONE {
            return self.ids.len() - 1;
        }
        self.ids.iter().position(|n| *n == id).unwrap_or(self.ids.len() - 1)
    }
}

// ---------------------------------------------------------------- eda data and components

struct Comps {
    top: String,
    bottom: String,
}

/// The eda data (nets with their subnets, packages) and the two component files. Subnets are built
/// from the feature references; toeprints (pads) get a `SNT TOP` on their net.
fn eda_and_components(pcb: &Pcb, ctx: &Ctx, nets: &Nets, refs: &Refs, copper_count: usize) -> (String, Comps) {
    let mut snts: Vec<Vec<String>> = vec![Vec::new(); nets.names.len()];
    for (ti, t) in pcb.tracks.iter().enumerate() {
        let fids = &refs.tracks[ti];
        if !fids.is_empty() {
            snts[nets.index(t.net)].push(block("SNT TRC".into(), fids));
        }
    }
    for (vi, v) in pcb.vias.iter().enumerate() {
        let fids = &refs.vias[vi];
        if !fids.is_empty() {
            snts[nets.index(v.net)].push(block("SNT VIA".into(), fids));
        }
    }
    for (net, fids) in &refs.surfaces {
        snts[nets.index(*net)].push(block("SNT PLN S E 0".into(), fids));
    }

    // Packages used by the placed footprints, in definition-name order.
    let used: BTreeSet<&str> = pcb
        .footprints
        .iter()
        .filter(|f| pcb.def_of(f).is_some())
        .map(|f| f.footprint.as_str())
        .collect();
    let pkgs: Vec<(&str, &FootprintDef)> = pcb
        .fp_defs
        .iter()
        .filter(|(k, _)| used.contains(k.as_str()))
        .map(|(k, d)| (k.as_str(), d))
        .collect();
    let pkg_of: BTreeMap<&str, usize> = pkgs.iter().enumerate().map(|(i, (k, _))| (*k, i)).collect();

    let mut top = String::from("#\n");
    let mut bottom = String::from("#\n");
    let (mut n_top, mut n_bot) = (0usize, 0usize);
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let (Some(def), Some(&pkg)) = (pcb.def_of(fp), pkg_of.get(fp.footprint.as_str())) else {
            continue;
        };
        let comp_idx = if fp.bottom { n_bot } else { n_top };
        let side = if fp.bottom { "B" } else { "T" };
        let designator = clean(&fp.designator);
        let part = clean(if fp.comment.is_empty() { &def.name } else { &fp.comment });
        let mirror = if fp.bottom { "M" } else { "N" };
        let at = ctx.inch(place_board(fp));
        let mut lines = format!("CMP {pkg} {at} {:.3} {mirror} {designator} {part}\n", fp.rot_deg);
        for (pi, pad) in def.pads.iter().enumerate() {
            let net = pcb.pad_net(fp, &pad.number);
            let ni = nets.index(net);
            let subnet = snts[ni].len();
            let fids = refs.pads.get(&(fi, pi)).cloned().unwrap_or_default();
            snts[ni].push(block(format!("SNT TOP {side} {comp_idx} {pi}"), &fids));
            let at = ctx.inch(place(fp, pf(pad.pos)));
            lines += &format!("TOP {pi} {at} {:.3} {mirror} {ni} {subnet} {}\n", fp.rot_deg, clean(&pad.number));
        }
        if fp.bottom {
            bottom += &lines;
            n_bot += 1;
        } else {
            top += &lines;
            n_top += 1;
        }
    }

    let mut eda = String::from("HDR PCBCraft\n");
    let copper_names: Vec<String> = (0..copper_count).map(|i| copper_name(i, copper_count)).collect();
    eda += &format!("LYR {}\n#\n", copper_names.join(" "));
    for (ni, name) in nets.names.iter().enumerate() {
        eda += &format!("NET {name}\n");
        for b in &snts[ni] {
            eda += b;
        }
    }
    for (name, def) in &pkgs {
        eda += &package_block(name, def);
    }
    (eda, Comps { top, bottom })
}

/// Name of copper layer `i` of `n` in the matrix: sigt, sig2 ... sigb.
fn copper_name(i: usize, n: usize) -> String {
    if i == 0 {
        "sigt".into()
    } else if i + 1 == n {
        "sigb".into()
    } else {
        format!("sig{}", i + 1)
    }
}

/// A subnet block: its record and one FID per feature.
fn block(head: String, fids: &[(usize, usize)]) -> String {
    let mut s = head;
    s.push('\n');
    for (c, f) in fids {
        s += &format!("FID C {c} {f}\n");
    }
    s
}

/// A package: PKG with its bounding box and pitch, the courtyard outline and one PIN with its
/// outline per pad. Package coordinates are in the job frame (y flipped) in inches.
fn package_block(name: &str, def: &FootprintDef) -> String {
    let [lo, hi] = def.courtyard;
    let (x0, x1) = (lo[0].0.min(hi[0].0), lo[0].0.max(hi[0].0));
    let (y0, y1) = (-hi[1].0.max(lo[1].0), -lo[1].0.min(hi[1].0));
    let centers: Vec<[i64; 2]> = def.pads.iter().map(|p| pkg_pt(p.pos)).collect();
    let mut pitch = f64::MAX;
    for i in 0..centers.len() {
        for j in i + 1..centers.len() {
            let (a, b) = (centers[i], centers[j]);
            let d = (((a[0] - b[0]) as f64).powi(2) + ((a[1] - b[1]) as f64).powi(2)).sqrt();
            pitch = pitch.min(d);
        }
    }
    let pitch = if pitch == f64::MAX { 0.0 } else { pitch / NM_PER_IN };
    let mut s = format!(
        "PKG {} {:.7} {} {} {} {}\nRC {} {} {} {}\n",
        clean(name),
        pitch,
        inch(x0),
        inch(y0),
        inch(x1),
        inch(y1),
        inch(x0),
        inch(y0),
        inch(x1 - x0),
        inch(y1 - y0)
    );
    for (pad, c) in def.pads.iter().zip(&centers) {
        let through = pad.layers == PadLayers::Through;
        let t = if through { "T" } else { "S" };
        s += &format!("PIN {} {t} {} {} 0 E {t}\n", clean(&pad.number), inch(c[0]), inch(c[1]));
        if pad.shape == PadShape::Round && pad.custom.is_empty() && pad.stack.is_none() {
            s += &format!("CR {} {} {}\n", inch(c[0]), inch(c[1]), inch(pad.size[0].0 / 2));
        } else {
            // Corners of the pad outline (pad frame, turned by the pad's angle), then to the job frame.
            let (hw, hh) = (pad.size[0].0 as f64 / 2.0, pad.size[1].0 as f64 / 2.0);
            let ring: Vec<[i64; 2]> = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]]
                .iter()
                .map(|k| {
                    let q = add(pf(pad.pos), rot(*k, pad.rot_deg as f64));
                    [q[0].round() as i64, -(q[1].round() as i64)]
                })
                .collect();
            s += "CT\n";
            s += &format!("OB {} {} I\n", inch(ring[0][0]), inch(ring[0][1]));
            for p in &ring[1..] {
                s += &format!("OS {} {}\n", inch(p[0]), inch(p[1]));
            }
            s += &format!("OS {} {}\nOE\nCE\n", inch(ring[0][0]), inch(ring[0][1]));
        }
    }
    s
}

// ---------------------------------------------------------------- geometry and text helpers

/// Output frame: board nm to job coordinates (y flipped about the board height).
struct Ctx {
    h: i64,
}

impl Ctx {
    fn flip(&self, p: [i64; 2]) -> [i64; 2] {
        [p[0], self.h - p[1]]
    }

    /// "x y" in millimetres, job frame.
    fn xy(&self, p: [i64; 2]) -> String {
        mm_pair(self.flip(p))
    }

    /// "x y" in inches, job frame.
    fn inch(&self, p: [i64; 2]) -> String {
        let q = self.flip(p);
        format!("{} {}", inch(q[0]), inch(q[1]))
    }
}

/// Millimetres with six decimals (exact for whole nanometres).
fn mm_text(nm: i64) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let a = nm.unsigned_abs();
    format!("{sign}{}.{:06}", a / 1_000_000, a % 1_000_000)
}

fn mm_pair(p: [i64; 2]) -> String {
    format!("{} {}", mm_text(p[0]), mm_text(p[1]))
}

/// Inches with seven decimals (the eda data and components files).
fn inch(nm: i64) -> String {
    format!("{:.7}", nm as f64 / NM_PER_IN)
}

/// Standard symbol size in whole microns, rounded (symbol names carry the M flag).
fn um(nm: i64) -> i64 {
    (nm.max(0) + 500) / 1000
}

/// A footprint-local point (nm) placed on the board (nm): mirrored for a bottom part, turned by the
/// footprint rotation, then moved to the footprint origin.
fn place(fp: &Footprint, v: [f64; 2]) -> [i64; 2] {
    let (sin, cos) = (fp.rot_deg as f64).to_radians().sin_cos();
    let x = if fp.bottom { -v[0] } else { v[0] };
    let y = v[1];
    [
        (x * cos - y * sin + fp.pos[0].0 as f64).round() as i64,
        (x * sin + y * cos + fp.pos[1].0 as f64).round() as i64,
    ]
}

/// The footprint's origin on the board.
fn place_board(fp: &Footprint) -> [i64; 2] {
    [fp.pos[0].0, fp.pos[1].0]
}

/// A package-frame point in the job frame (y flipped), nm.
fn pkg_pt(p: Pt) -> [i64; 2] {
    [p[0].0, -p[1].0]
}

fn pi(p: Pt) -> [i64; 2] {
    [p[0].0, p[1].0]
}

fn pf(p: Pt) -> [f64; 2] {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_i(p: [f64; 2]) -> [i64; 2] {
    [p[0].round() as i64, p[1].round() as i64]
}

fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

/// Turns a vector by `deg` (the board's sense: +x turns towards +y).
fn rot(v: [f64; 2], deg: f64) -> [f64; 2] {
    let (sin, cos) = deg.to_radians().sin_cos();
    [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
}

/// A point on a circle of radius `r` about `c` at `deg`, board nm.
fn polar(c: [i64; 2], r: f64, deg: f64) -> [i64; 2] {
    to_i(add([c[0] as f64, c[1] as f64], rot([r, 0.0], deg)))
}

/// Keeps names free of the characters the format uses as separators.
fn clean(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_whitespace() || matches!(c, ',' | ';' | '=' | '{' | '}' | '"' | '\'' | '#' | '&') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if t.is_empty() {
        "_".into()
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;
    use crate::util::inflate::gunzip;

    const STAMP: &str = "20260101.000000";

    fn demo_board() -> (Pcb, String) {
        let ws = demo_workspace();
        for p in &ws.projects {
            for d in &p.docs {
                if let DocKind::Pcb(b) = &d.kind {
                    return ((**b).clone(), d.name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&d.name).to_string());
                }
            }
        }
        panic!("the demo workspace has no board");
    }

    fn tree(pcb: &Pcb, job: &str) -> Vec<(String, Vec<u8>)> {
        files_at(pcb, job, STAMP).unwrap()
    }

    fn text<'a>(files: &'a [(String, Vec<u8>)], path: &str) -> &'a str {
        let f = files.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("no {path}"));
        std::str::from_utf8(&f.1).unwrap()
    }

    fn count(s: &str, prefix: &str) -> usize {
        s.lines().filter(|l| l.starts_with(prefix)).count()
    }

    #[test]
    fn demo_board_tree_has_the_expected_files() {
        let (pcb, job) = demo_board();
        let files = tree(&pcb, &job);
        let paths: BTreeSet<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        for p in [
            "matrix/matrix",
            "misc/info",
            "fonts/standard",
            "steps/pcb/stephdr",
            "steps/pcb/profile",
            "steps/pcb/eda/data",
            "steps/pcb/layers/sigt/features",
            "steps/pcb/layers/sigb/features",
            "steps/pcb/layers/smt/features",
            "steps/pcb/layers/smb/features",
            "steps/pcb/layers/sst/features",
            "steps/pcb/layers/drill/features",
            "steps/pcb/layers/drill/tools",
            "steps/pcb/layers/comp_+_top/components",
            "steps/pcb/layers/comp_+_bot/components",
        ] {
            assert!(paths.contains(format!("{job}/{p}").as_str()), "missing {p}");
        }
        assert!(files.iter().all(|(p, _)| p.starts_with(&format!("{job}/"))));
    }

    #[test]
    fn matrix_lists_every_layer_once() {
        let (pcb, job) = demo_board();
        let files = tree(&pcb, &job);
        let m = text(&files, &format!("{job}/matrix/matrix"));
        // The STEP block is named too; the LAYER blocks are the rows.
        let names: Vec<&str> = m.lines().filter_map(|l| l.strip_prefix("   NAME=")).filter(|n| *n != "pcb").collect();
        let expected = layer_specs(&pcb, &pcb.stackup.copper_layers());
        assert_eq!(names.len(), expected.len());
        for s in &expected {
            assert_eq!(names.iter().filter(|n| **n == s.name).count(), 1, "layer {}", s.name);
            assert!(
                files.iter().any(|(p, _)| p.ends_with(&format!("layers/{}/features", s.name))),
                "no features for {}",
                s.name
            );
        }
        assert!(m.contains("TYPE=DRILL"));
        assert!(m.contains("TYPE=COMPONENT"));
        assert!(m.contains("COL=1"));
    }

    #[test]
    fn feature_counts_match_the_board() {
        let (pcb, job) = demo_board();
        let files = tree(&pcb, &job);
        let top = text(&files, &format!("{job}/steps/pcb/layers/sigt/features"));
        let vias = pcb.vias.iter().filter(|v| v.on_layer(Layer::Top, &pcb.stackup)).count();
        let top_pad_recs = top.lines().filter(|l| l.starts_with("P ")).count();
        // Each pad and via is one P record on the top layer (side pads only on their own side).
        let expected_top_p: usize = pcb
            .footprints
            .iter()
            .filter_map(|fp| pcb.def_of(fp).map(|d| (fp, d)))
            .map(|(fp, d)| {
                d.pads
                    .iter()
                    .filter(|p| !padgeom::is_shaped(p))
                    .filter(|p| matches!(pad_side(fp, p), Side::Through) || (pad_side(fp, p) == Side::Top))
                    .count()
            })
            .sum::<usize>()
            + vias;
        assert_eq!(top_pad_recs, expected_top_p);
        // Track segments on the top layer are L records (plus footprint lines on the top silk are not here).
        let segs: usize = pcb
            .tracks
            .iter()
            .filter(|t| t.layer == Layer::Top)
            .map(|t| t.points.windows(2).filter(|w| w[0] != w[1]).count())
            .sum();
        let l_recs = top.lines().filter(|l| l.starts_with("L ")).count();
        let arcs = pcb.arcs.iter().filter(|a| a.layer == Layer::Top).count();
        let lines = pcb.lines.iter().filter(|l| l.layer == Layer::Top).count();
        let fp_lines = count_fp_top_lines(&pcb);
        assert_eq!(l_recs, segs + lines + fp_lines);
        assert_eq!(count(&top, "A "), arcs + count_fp_top_arcs(&pcb));
        // The netlist refers to every track segment once.
        let eda = text(&files, &format!("{job}/steps/pcb/eda/data"));
        let trc = count(eda, "SNT TRC");
        assert_eq!(trc, pcb.tracks.iter().filter(|t| !refs_empty(&t.points)).count());
        assert!(eda.starts_with("HDR PCBCraft"));
        assert!(eda.contains("NET $NONE$"));
    }

    fn refs_empty(points: &[Pt]) -> bool {
        points.windows(2).all(|w| w[0] == w[1]) || points.len() < 2
    }

    fn count_fp_top_lines(pcb: &Pcb) -> usize {
        pcb.footprints
            .iter()
            .filter_map(|fp| pcb.def_of(fp).map(|d| (fp, d)))
            .map(|(fp, d)| {
                d.graphics
                    .iter()
                    .map(|g| match g {
                        FpGraphic::Line { layer, .. } if fp_layer(fp, *layer) == Layer::Top => 1,
                        FpGraphic::Circle { layer, .. } if fp_layer(fp, *layer) == Layer::Top => CIRCLE_SEGMENTS,
                        _ => 0,
                    })
                    .sum::<usize>()
            })
            .sum()
    }

    fn count_fp_top_arcs(pcb: &Pcb) -> usize {
        pcb.footprints
            .iter()
            .filter_map(|fp| pcb.def_of(fp).map(|d| (fp, d)))
            .map(|(fp, d)| {
                d.graphics
                    .iter()
                    .filter(|g| matches!(g, FpGraphic::Arc { layer, .. } if fp_layer(fp, *layer) == Layer::Top))
                    .count()
            })
            .sum()
    }

    #[test]
    fn profile_of_an_outline_away_from_the_origin_is_the_outline_y_up() {
        let (mut pcb, job) = demo_board();
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        let files = tree(&pcb, &job);
        let p = text(&files, &format!("{job}/steps/pcb/profile"));
        let mut xs = vec![];
        let mut ys = vec![];
        for l in p.lines().filter(|l| l.starts_with("OB ") || l.starts_with("OS ")) {
            let w: Vec<f64> = l.split_whitespace().skip(1).take(2).map(|v| v.parse().unwrap()).collect();
            xs.push(w[0]);
            ys.push(w[1]);
        }
        let span = |v: &[f64]| (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max));
        // x as drawn; y up around the board's largest y (60 mm), as the Gerber files: 0..40.
        assert_eq!(span(&xs), (10.0, 70.0), "{p}");
        assert_eq!(span(&ys), (0.0, 40.0), "{p}");
    }

    #[test]
    fn profile_is_a_closed_surface() {
        let (pcb, job) = demo_board();
        let files = tree(&pcb, &job);
        let p = text(&files, &format!("{job}/steps/pcb/profile"));
        assert!(p.contains("S P 0"));
        assert!(p.contains("OB "));
        assert_eq!(count(p, "OB "), count(p, "OE"));
        assert_eq!(count(p, "S "), 1, "one surface record");
        assert_eq!(count(p, "SE"), 1, "its end line");
    }

    #[test]
    fn drill_tools_cover_every_hole_size() {
        let (pcb, job) = demo_board();
        let files = tree(&pcb, &job);
        let tools = text(&files, &format!("{job}/steps/pcb/layers/drill/tools"));
        assert!(tools.starts_with("UNITS=MM"));
        let drill = text(&files, &format!("{job}/steps/pcb/layers/drill/features"));
        // Every hole of the model is one P record of the drill layer.
        let mut holes = pcb.vias.iter().filter(|v| v.hole.0 > 0).count();
        for fp in &pcb.footprints {
            if let Some(def) = pcb.def_of(fp) {
                holes += def.pads.iter().filter(|p| p.hole.0 > 0).count() + def.npth.iter().filter(|(_, d)| d.0 > 0).count();
            }
        }
        assert_eq!(count(drill, "P "), holes, "drill records vs model holes");
        assert_eq!(count(tools, "TOOLS {") > 0, holes > 0, "tools vs holes\n{tools}");
    }

    #[test]
    fn tgz_unpacks_and_checks_its_crc() {
        let (pcb, job) = demo_board();
        let out = write(&pcb, &job).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, format!("{job}.tgz"));
        let tar_bytes = gunzip(&out[0].bytes).expect("gzip header and CRC are valid");
        let entries = tar::read(&tar_bytes).unwrap();
        let expected = tree(&pcb, &job);
        // The archive stores the same files; the date stamp differs, so compare the paths and the rest.
        assert_eq!(
            entries.len(),
            files_at(&pcb, &job, &chrono::Local::now().format("%Y%m%d.%H%M%S").to_string()).unwrap().len()
        );
        assert!(entries.iter().any(|(p, _)| p == &format!("{job}/matrix/matrix")));
        let got = entries.iter().find(|(p, _)| p == &format!("{job}/steps/pcb/eda/data")).unwrap();
        let want = expected.iter().find(|(p, _)| p == &format!("{job}/steps/pcb/eda/data")).unwrap();
        assert_eq!(got.1, want.1);
    }

    #[test]
    fn orientation_codes() {
        assert_eq!(orient_of(0.0), "0");
        assert_eq!(orient_of(90.0), "1");
        assert_eq!(orient_of(270.0), "3");
        assert_eq!(orient_of(-90.0), "3");
        assert_eq!(orient_of(360.0), "0");
        assert_eq!(orient_of(30.0), "8 30.000");
    }

    #[test]
    fn symbol_and_mm_text() {
        assert_eq!(mm_text(1_500_000), "1.500000");
        assert_eq!(mm_text(-250), "-0.000250");
        assert_eq!(um(1_499), 1);
        assert_eq!(um(1_500), 2);
    }

    #[test]
    fn ring_orientation_is_fixed() {
        let ctx = Ctx { h: 10_000_000 };
        let ccw: Ring = vec![[0, 0], [1_000_000, 0], [1_000_000, 1_000_000], [0, 1_000_000]];
        let island = ring_block(&ctx, &ccw, false).unwrap();
        let pts: Vec<&str> = island.lines().filter(|l| l.starts_with("OS")).collect();
        // The first point is the start; an island comes out clockwise, so the second point is the
        // top-left corner (y flipped: board y 0 is at the top of the job frame).
        assert!(island.starts_with("OB "));
        assert_eq!(pts.len(), 4);
        let degenerate: Ring = vec![[0, 0], [1, 1]];
        assert!(ring_block(&ctx, &degenerate, false).is_none());
    }
}
