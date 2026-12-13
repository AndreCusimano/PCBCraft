//! Mesh generators: the board as a solid (outline extruded by the stackup thickness, minus
//! drilled holes), copper / silkscreen as thin slabs on the two faces, and component bodies from
//! `Body3d` (box, cylinder, sphere, extruded polygon) placed with the footprint transform.
//!
//! Conventions (mm, z up):
//! - 3D x = board x, 3D y = -(board y). The board is drawn the way the 2D editor shows it, but seen
//!   from above the view is not mirrored (the 2D editor's y points down, 3D's points up).
//! - Board top surface at z = 0, bottom at z = -thickness (`stackup.total_thickness()`).
//! - Copper is a slab from 0.001 to 0.036 above the top face (mirrored below the bottom face),
//!   solder mask a green semi-opaque slab from the face up to 0.048 with the pad and via openings
//!   cut out, silkscreen a slab from 0.048 to 0.052 on top of the mask. Board text is not drawn
//!   (only lines, arcs, circles and the copper shapes).
//! - Every triangle is flat shaded and its three vertices carry its normal, so meshes are triangle
//!   soups: the same corner appears once per triangle. Watertightness is therefore checked by
//!   position, not by index (see the tests).
//! - Footprint bodies are built in a footprint-local 3D frame (x = footprint x, y = -footprint y,
//!   z up from the board top) by `body_mesh`, then placed by `footprint_meshes`: mirrored in x for
//!   bottom-side parts, turned by `rot_deg` (same sense as the 2D editor), moved to `pos`, and for a
//!   bottom part z becomes -thickness - z.

use super::model_paths::{self, ModelContext};
use super::text3d;
use super::Mesh;
use crate::board::{geom2d, maskpaste, padgeom};
use crate::model::primitive_graphics;
use crate::model::{resolve_anchor, Body3d, BodyKind, Footprint, FootprintDef, FpGraphic, Layer, ModelRef, Pcb, StackKind, TbAlign, TbVAlign, Via, ViaKind};
use crate::output::gerber::text_pen;
use crate::pcb_geom::text_style::{designator_plate, designator_strokes_mm};
use crate::units::{Nm, Pt};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::path::PathBuf;

pub const FR4_COLOR: [u8; 4] = [0x1c, 0x5a, 0x2a, 0xff];
const COPPER_COLOR: [u8; 4] = [0xc8, 0x9b, 0x4a, 0xff];
const SILK_COLOR: [u8; 4] = [0xf2, 0xf2, 0xec, 0xff];
/// Copper slab height range above the top face (and mirrored below the bottom face).
const CU_LO: f64 = 0.001;
const CU_HI: f64 = 0.036;
/// Solder mask slab top, above the copper (the mask runs down to the board face, under the copper).
const MASK_HI: f64 = 0.048;
/// Silkscreen slab top, above the mask.
const SILK_HI: f64 = 0.052;
/// Solder mask colour: green, semi-opaque, so the copper shows through it.
const MASK_COLOR: [u8; 4] = [0x0f, 0x6b, 0x3a, 0xb8];
/// Segments of a drilled hole's wall.
const HOLE_SEG: usize = 32;
/// Segments of a round copper land (vias, track joints).
const DISC_SEG: usize = 24;

type P2 = [f64; 2];
type P3 = [f64; 3];

/// A mesh with the name and kind an assistant sees in listings.
#[derive(Clone, Debug)]
pub struct NamedMesh {
    pub name: String,
    /// "board", "copper", "silk" or "body".
    pub kind: &'static str,
    pub mesh: Mesh,
}

/// Board solid: sides, top and bottom faces, holes as cylinders through it.
pub fn board_solid(pcb: &Pcb) -> Vec<Mesh> {
    board_solid_holes(pcb, true)
}

/// The board solid, with its drilled holes when `holes` is set (STEP "no holes").
pub fn board_solid_holes(pcb: &Pcb, holes: bool) -> Vec<Mesh> {
    let th = thickness(pcb);
    let outline = outline_3d(pcb);
    let drills = if holes { collect_drills(pcb, &outline) } else { Vec::new() };
    vec![board_solid_with(pcb, &outline, &drills, th)]
}

/// Copper (top/bottom) and silkscreen (top/bottom) as thin slabs just above/below the board faces.
/// Empty layers are left out.
pub fn board_layers(pcb: &Pcb) -> Vec<Mesh> {
    board_layers_holes(pcb, true)
}

/// The copper and silkscreen slabs, with the holes cut through the copper when `holes` is set.
pub fn board_layers_holes(pcb: &Pcb, holes: bool) -> Vec<Mesh> {
    let th = thickness(pcb);
    let outline = outline_3d(pcb);
    let drills = if holes { collect_drills(pcb, &outline) } else { Vec::new() };
    layers_for(pcb, &drills, th).named().into_iter().map(|(_, m)| m).collect()
}

/// One body in footprint-local 3D coordinates (x = footprint x, y = -footprint y, mm; z up from
/// the board top surface, standoff applied). `offset` is the body centre.
pub fn body_mesh(body: &Body3d) -> Mesh {
    let mut b = MeshB::new([body.color[0], body.color[1], body.color[2], body.alpha]);
    let c = [body.offset[0].mm64(), -body.offset[1].mm64()];
    let (w, d) = (body.size[0].mm64(), body.size[1].mm64());
    let z0 = body.standoff.mm64();
    let z1 = z0 + body.height.mm64();
    match &body.kind {
        BodyKind::Box => {
            let rect = [
                [c[0] - w / 2.0, c[1] - d / 2.0],
                [c[0] + w / 2.0, c[1] - d / 2.0],
                [c[0] + w / 2.0, c[1] + d / 2.0],
                [c[0] - w / 2.0, c[1] + d / 2.0],
            ];
            prism(&mut b, &rect, &[], z0, z1);
        }
        BodyKind::Cylinder => prism(&mut b, &circle(c, w / 2.0, 32), &[], z0, z1),
        BodyKind::Sphere => sphere(&mut b, [c[0], c[1], z0 + w / 2.0], w / 2.0),
        BodyKind::Extruded(pts) => {
            let poly: Vec<P2> = pts.iter().map(|p| [c[0] + p[0].mm64(), c[1] - p[1].mm64()]).collect();
            prism(&mut b, &poly, &[], z0, z1);
        }
    }
    b.finish()
}

/// Every body of a placed footprint, transformed to board coordinates (rotation, bottom side flip).
/// Bodies only: see `footprint_meshes_with` for the model files.
pub fn footprint_meshes(pcb: &Pcb, fp: &Footprint) -> Vec<Mesh> {
    footprint_meshes_with(pcb, fp, &ModelContext::default()).0
}

/// The meshes of a placed footprint: its 3D model files when at least one loads, otherwise its
/// procedural bodies. Also returns what was used and the references that were not (see `ModelOutcome`).
pub fn footprint_meshes_with(pcb: &Pcb, fp: &Footprint, ctx: &ModelContext) -> (Vec<Mesh>, ModelOutcome) {
    let Some(def) = pcb.def_of(fp) else {
        return (vec![], ModelOutcome::default());
    };
    let th = thickness(pcb);
    let (models, outcome) = footprint_models(def, ctx);
    // A model still being read is drawn as nothing (not as the bodies): the caller redraws when it is ready.
    let meshes = if models.is_empty() {
        if outcome.pending {
            vec![]
        } else {
            def.bodies.iter().map(|body| place_mesh(fp, th, body_mesh(body))).collect()
        }
    } else {
        models.into_iter().map(|m| place_mesh(fp, th, m)).collect()
    };
    (meshes, outcome)
}

/// What the 3D picture of one footprint is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelOutcome {
    /// Model files drawn instead of the bodies, as resolved, in the order of `FootprintDef.models`.
    pub used: Vec<PathBuf>,
    /// Model references that were not drawn (not found, STEP only, unreadable), with the reason.
    /// A note on a used model (e.g. VRML twin of a STEP reference) is listed here too.
    pub notes: Vec<String>,
    /// True when the procedural bodies are drawn (no model loaded).
    pub body_fallback: bool,
    /// True when a model is still being read (non-blocking callers only): it is not in `used`, and
    /// the callers redraw when it is ready (see `model_paths::Loader`).
    pub pending: bool,
}

/// The model files of a footprint definition, as meshes in the footprint-local 3D frame (x = x,
/// y = -y, z up from the board top, see `body_mesh`), and what was used.
pub fn footprint_models(def: &FootprintDef, ctx: &ModelContext) -> (Vec<Mesh>, ModelOutcome) {
    let mut meshes = Vec::new();
    let mut out = ModelOutcome::default();
    for mr in &def.models {
        if mr.scale.is_nan() || mr.scale <= 0.0 || mr.scale.is_infinite() {
            out.notes.push(format!("{}: the model scale must be a positive number", mr.path));
            continue;
        }
        let r = match model_paths::resolve(&mr.path, ctx) {
            Ok(r) => r,
            Err(e) => {
                out.notes.push(format!("{}: {e}", mr.path));
                continue;
            }
        };
        if let Some(n) = &r.note {
            out.notes.push(format!("{}: {n}", mr.path));
        }
        match model_paths::load_ctx(&r.file, ctx) {
            Ok(Some(list)) => {
                meshes.extend(list.iter().map(|m| model_body(m, mr)));
                out.used.push(r.file);
            }
            Ok(None) => out.pending = true,
            Err(e) => out.notes.push(format!("{}: {e}", mr.path)),
        }
    }
    out.body_fallback = meshes.is_empty() && !out.pending;
    (meshes, out)
}

/// A model mesh (KiCad library frame, mm, see `model_paths`) placed by its reference: scaled, turned
/// about X, Y and Z (the KiCad angles, degrees, applied in that order), then moved by the offset (mm).
/// The result is in the footprint-local 3D frame, the frame of the pads (footprint y mirrored).
///
/// The sense is KiCad's, which is the opposite of the right-hand rule for the same angle: a model
/// standing along +y (a Solid Edge or VRML "y up" model) with `rotate (xyz -90 0 0)` stands along +z.
/// The offset is not mirrored. Both were fitted to the pads of the user's KiCad library (SMD
/// packages sit on the board, pin headers and USB-C shells cover their pads; `model_paths` has the
/// figures).
pub fn model_body(m: &Mesh, mr: &ModelRef) -> Mesh {
    let r = rotation_xyz([-mr.rot_deg[0], -mr.rot_deg[1], -mr.rot_deg[2]]);
    let s = mr.scale as f64;
    let off = [mr.offset[0].mm64(), mr.offset[1].mm64(), mr.offset[2].mm64()];
    let mut out = m.clone();
    for p in out.positions.iter_mut() {
        let q = mat_vec(&r, [p[0] as f64 * s, p[1] as f64 * s, p[2] as f64 * s]);
        *p = [(q[0] + off[0]) as f32, (q[1] + off[1]) as f32, (q[2] + off[2]) as f32];
    }
    for n in out.normals.iter_mut() {
        let q = mat_vec(&r, [n[0] as f64, n[1] as f64, n[2] as f64]);
        let l = len3(q).max(1e-12);
        *n = [(q[0] / l) as f32, (q[1] / l) as f32, (q[2] / l) as f32];
    }
    // A proper rotation with a positive scale keeps the winding.
    out
}

/// Rotation matrix for angles about X, Y and Z in degrees: Rz * Ry * Rx (X is applied first).
fn rotation_xyz(deg: [f32; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = (deg[0] as f64).to_radians().sin_cos();
    let (sy, cy) = (deg[1] as f64).to_radians().sin_cos();
    let (sz, cz) = (deg[2] as f64).to_radians().sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat_mul3(&rz, &mat_mul3(&ry, &rx))
}

fn mat_mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn mat_vec(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// The whole assembly: board solid, layers and all footprint bodies.
pub fn assembly(pcb: &Pcb) -> Vec<Mesh> {
    assembly_named(pcb).into_iter().map(|n| n.mesh).collect()
}

/// The assembly drawn with the model files of `ctx`, see `assembly_named_with`.
pub fn assembly_with(pcb: &Pcb, ctx: &ModelContext) -> Vec<Mesh> {
    assembly_named_with(pcb, ctx).into_iter().map(|n| n.mesh).collect()
}

/// The assembly with names, for listings: the board, the copper and silk slabs, and one mesh per
/// footprint body (named after the designator).
pub fn assembly_named(pcb: &Pcb) -> Vec<NamedMesh> {
    assembly_named_with(pcb, &ModelContext::default())
}

/// Name of a component's body meshes without the " body N" suffix: its designator, or
/// "Footprint <uid>" for a part without one. `view3d::designator_of` recovers it from a mesh name.
pub fn body_part_name(fp: &Footprint) -> String {
    if fp.designator.is_empty() {
        format!("Footprint {}", fp.uid)
    } else {
        fp.designator.clone()
    }
}

/// Whether the bodies of a component are drawn for `body_vis` (the View Configuration "3D Body"
/// eyes, [Top, Bottom]): a component on the bottom side follows the Bottom eye.
pub fn body_shown(bottom: bool, body_vis: [bool; 2]) -> bool {
    body_vis[usize::from(bottom)]
}

/// Names (see `body_part_name`) of the components whose bodies `body_vis` hides. Their board,
/// copper, silk and pads stay in the 3D view.
pub fn hidden_body_names(pcb: &Pcb, body_vis: [bool; 2]) -> HashSet<String> {
    pcb.footprints
        .iter()
        .filter(|fp| !body_shown(fp.bottom, body_vis))
        .map(body_part_name)
        .collect()
}

/// As `assembly_named`, with footprint model files resolved in `ctx`: a footprint whose model
/// loads is drawn from it, the others from their bodies.
pub fn assembly_named_with(pcb: &Pcb, ctx: &ModelContext) -> Vec<NamedMesh> {
    let th = thickness(pcb);
    let outline = outline_3d(pcb);
    let drills = collect_drills(pcb, &outline);
    let mut out = vec![NamedMesh {
        name: "Board".into(),
        kind: "board",
        mesh: board_solid_with(pcb, &outline, &drills, th),
    }];
    for (name, mesh) in layers_for(pcb, &drills, th).named() {
        let kind = if name.starts_with("Copper") || name.starts_with("Via") {
            "copper"
        } else if name.starts_with("Mask") {
            "mask"
        } else {
            "silk"
        };
        out.push(NamedMesh { name, kind, mesh });
    }
    for fp in pcb.footprints.iter().filter(|fp| !ctx.hidden.contains(&fp.designator)) {
        for (i, mesh) in footprint_meshes_with(pcb, fp, ctx).0.into_iter().enumerate() {
            out.push(NamedMesh {
                name: format!("{} body {}", body_part_name(fp), i + 1),
                kind: "body",
                mesh,
            });
        }
    }
    out
}

// ---------------------------------------------------------------- board solid

fn thickness(pcb: &Pcb) -> f64 {
    pcb.stackup.total_thickness().mm64()
}

/// Board outline in 3D plane coordinates (x, -y).
fn outline_3d(pcb: &Pcb) -> Vec<P2> {
    pcb.board_polygon().iter().map(|p| b3(pm(*p))).collect()
}

/// The board solid: the outline, less the closed Board Cutout shapes (through the whole board), with the drilled holes.
fn board_solid_with(pcb: &Pcb, outline: &[P2], drills: &[Drill], th: f64) -> Mesh {
    let mut b = MeshB::new(FR4_COLOR);
    let cut = cutout_shape(pcb);
    let drill_rings: Vec<Vec<P2>> = drills.iter().map(|d| d.ring.clone()).collect();
    if cut.is_empty() {
        prism(&mut b, outline, &drill_rings, -th, 0.0);
        return b.finish();
    }
    let base: geom2d::Shape = geom2d::union(
        &vec![geom2d::Polygon {
            outer: pcb.board_polygon(),
            holes: vec![],
        }],
        &vec![],
    );
    for p in geom2d::difference(&base, &cut) {
        let outer: Vec<P2> = p.outer.iter().map(|q| b3(pm(*q))).collect();
        let mut holes: Vec<Vec<P2>> = p.holes.iter().map(|h| h.iter().map(|q| b3(pm(*q))).collect()).collect();
        // The drilled holes that lie on this piece of the board.
        holes.extend(drill_rings.iter().zip(drills).filter(|(_, d)| drill_fits(&outer, d)).map(|(r, _)| r.clone()));
        prism(&mut b, &outer, &holes, -th, 0.0);
    }
    b.finish()
}

/// The closed Board Cutout shapes of the board (`Layer::BoardCutout` graphics), as one shape.
fn cutout_shape(pcb: &Pcb) -> geom2d::Shape {
    let rings: geom2d::Shape = pcb
        .graphics
        .iter()
        .filter(|g| g.layer == Layer::BoardCutout)
        .filter_map(|g| {
            let (pts, closed) = g.shape.outline_mm();
            (closed && pts.len() >= 3).then(|| geom2d::Polygon {
                outer: pts.iter().map(|p| [Nm::from_mm(p[0]), Nm::from_mm(p[1])]).collect(),
                holes: vec![],
            })
        })
        .collect();
    geom2d::union(&rings, &vec![])
}

/// A drilled hole in 3D plane coordinates: its outline (a circle, or a routed slot's stadium) and a
/// radius that bounds the outline about `c`.
#[derive(Clone, Debug)]
struct Drill {
    c: P2,
    r: f64,
    ring: Vec<P2>,
    /// A stadium (routed or drilled slot): its radius bounds the ring, so the fit and overlap tests use the ring.
    slot: bool,
}

impl Drill {
    /// A round drill of radius `r` at `c`.
    fn round(c: P2, r: f64) -> Drill {
        Drill {
            c,
            r,
            ring: circle(c, r, HOLE_SEG),
            slot: false,
        }
    }
}

/// The drill of a mechanical hole: a circle, or the stadium of a routed slot (board mm, turned by its
/// slot rotation, the same frame as the 2D view), in 3D plane coordinates.
fn mech_drill(h: &crate::model::BoardHole) -> Drill {
    let rad = h.diameter.mm64() / 2.0;
    let (a, b) = crate::pcb_geom::obj_hole::ends_mm(h);
    let (a, b) = ([a[0] as f64, a[1] as f64], [b[0] as f64, b[1] as f64]);
    if (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-9 {
        return Drill::round(b3(pm(h.pos)), rad);
    }
    let c = b3([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
    let half = dist2([a[0], a[1]], [b[0], b[1]]) / 2.0;
    // Stadium: the cap points of each end, going round once, in 3D plane coordinates.
    let (ta, tb) = (b3(a), b3(b));
    let d = [tb[0] - ta[0], tb[1] - ta[1]];
    let ang = d[1].atan2(d[0]);
    let n = HOLE_SEG / 2;
    let mut ring = Vec::with_capacity(2 * (n + 1));
    for i in 0..=n {
        let t = ang - std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        ring.push([tb[0] + rad * t.cos(), tb[1] + rad * t.sin()]);
    }
    for i in 0..=n {
        let t = ang + std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        ring.push([ta[0] + rad * t.cos(), ta[1] + rad * t.sin()]);
    }
    Drill {
        c,
        r: half + rad,
        ring,
        slot: true,
    }
}

/// The drill of a footprint pad: its round hole, or the stadium of its routed slot (the pad's hole outline from
/// `padgeom::pad_hole_shape`, turned with the pad and the footprint), in 3D plane coordinates.
fn pad_drill(pcb: &Pcb, fi: usize, fp: &Footprint, pad: &crate::model::PadDef, pi: usize) -> Drill {
    let c = fp_3d(fp, pm(pad.pos));
    if pad.slot <= pad.hole {
        return Drill::round(c, pad.hole.mm64() / 2.0);
    }
    let Some(poly) = padgeom::pad_hole_shape(pcb, fi, pi).into_iter().next() else {
        return Drill::round(c, pad.hole.mm64() / 2.0);
    };
    let mut ring: Vec<P2> = poly.outer.iter().map(|q| b3(pm(*q))).collect();
    if area2(&ring) < 0.0 {
        ring.reverse();
    }
    let r = ring.iter().map(|q| dist2(*q, c)).fold(0.0, f64::max);
    Drill { c, r, ring, slot: true }
}

/// Every drilled hole that lies fully inside the outline and does not overlap an earlier hole:
/// vias, through-hole pad holes and non-plated holes. Holes that break the outline are dropped.
fn collect_drills(pcb: &Pcb, outline: &[P2]) -> Vec<Drill> {
    let mut cand: Vec<Drill> = vec![];
    // Only through vias are holes of the board; blind, buried and micro vias are barrels (layers_for).
    for v in pcb.vias.iter().filter(|v| v.kind(&pcb.stackup) == ViaKind::Through) {
        if v.hole > Nm::ZERO {
            cand.push(Drill::round(b3(pm(v.pos)), v.hole.mm64() / 2.0));
        }
    }
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            if pad.hole > Nm::ZERO {
                cand.push(pad_drill(pcb, fi, fp, pad, pi));
            }
        }
        for (pos, d) in &def.npth {
            cand.push(Drill::round(fp_3d(fp, pm(*pos)), d.mm64() / 2.0));
        }
    }
    for h in &pcb.holes {
        cand.push(mech_drill(h));
    }
    let mut out: Vec<Drill> = vec![];
    for d in cand {
        let fit = if d.slot {
            point_in_ring(outline, d.c) && d.ring.iter().all(|q| point_in_ring(outline, *q))
        } else {
            fits(outline, d.c, d.r)
        };
        if d.r <= 0.0 || !fit {
            continue;
        }
        // Two holes overlap when their outlines do (a slot's bounding circle is too large to ask).
        let overlaps = |o: &Drill| {
            if o.slot || d.slot {
                o.ring.iter().any(|q| point_in_ring(&d.ring, *q)) || d.ring.iter().any(|q| point_in_ring(&o.ring, *q))
            } else {
                dist2(o.c, d.c) < o.r + d.r
            }
        };
        if out.iter().any(overlaps) {
            continue;
        }
        out.push(d);
    }
    out
}

// ---------------------------------------------------------------- layers

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tgt {
    Cu(Side),
    Silk(Side),
    Mask(Side),
}

/// Slab height range of a target, for a board of thickness `th`.
fn zr(t: Tgt, th: f64) -> (f64, f64) {
    match t {
        Tgt::Cu(Side::Top) => (CU_LO, CU_HI),
        Tgt::Cu(Side::Bottom) => (-th - CU_HI, -th - CU_LO),
        Tgt::Mask(Side::Top) => (0.0, MASK_HI),
        Tgt::Mask(Side::Bottom) => (-th - MASK_HI, -th),
        Tgt::Silk(Side::Top) => (MASK_HI, SILK_HI),
        Tgt::Silk(Side::Bottom) => (-th - SILK_HI, -th - MASK_HI),
    }
}

/// Z of the two ends of a via barrel (upper, lower), from the stack: the barrel runs through the
/// copper span of the via, from the top of its first copper layer to the bottom of its last one.
/// A back-drill from a side takes its stub away down to (not including) the keep layer. None when
/// nothing of the barrel is left (a span of one copper layer, or a back-drill that removes it all).
fn barrel_z(pcb: &Pcb, v: &Via) -> Option<(f64, f64)> {
    let stack = &pcb.stackup;
    let cu = stack.copper_layers();
    let ls = v.layers(stack);
    let (first, last) = (ls.first()?, ls.last()?);
    let (mut a, mut b) = (cu.iter().position(|c| c == first)?, cu.iter().position(|c| c == last)?);
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if let Some(bd) = v.backdrill {
        let k = cu.iter().position(|c| *c == bd.keep_layer)?;
        if bd.from_top {
            a = a.max(k);
        } else {
            b = b.min(k);
        }
    }
    if a >= b {
        return None;
    }
    // Depth of the top and bottom of each copper row, from the top of the stack (positive down).
    let (mut depth, mut tops, mut bottoms) = (0.0, vec![], vec![]);
    for row in &stack.layers {
        let t = row.thickness.mm64();
        if row.kind == StackKind::Copper {
            tops.push(depth);
            bottoms.push(depth + t);
        }
        depth += t;
    }
    Some((-*tops.get(a)?, -*bottoms.get(b)?))
}

/// The drills that cut the copper of target `t` (none on silk and mask).
fn cut_of(t: Tgt, drills: &[Drill]) -> &[Drill] {
    if matches!(t, Tgt::Cu(_)) {
        drills
    } else {
        &[]
    }
}

/// Where a feature on `layer` goes; `flip` swaps the sides (footprint on the bottom).
fn tgt_of(layer: Layer, flip: bool) -> Option<Tgt> {
    let l = if flip { layer.flipped() } else { layer };
    match l {
        Layer::Top => Some(Tgt::Cu(Side::Top)),
        Layer::Bottom => Some(Tgt::Cu(Side::Bottom)),
        Layer::TopOverlay => Some(Tgt::Silk(Side::Top)),
        Layer::BottomOverlay => Some(Tgt::Silk(Side::Bottom)),
        _ => None,
    }
}

struct Sink {
    cu_top: MeshB,
    cu_bot: MeshB,
    mask_top: MeshB,
    mask_bot: MeshB,
    silk_top: MeshB,
    silk_bot: MeshB,
    /// Inner walls of the blind, buried and micro via holes.
    barrel: MeshB,
}

impl Sink {
    fn get(&mut self, t: Tgt) -> &mut MeshB {
        match t {
            Tgt::Cu(Side::Top) => &mut self.cu_top,
            Tgt::Cu(Side::Bottom) => &mut self.cu_bot,
            Tgt::Mask(Side::Top) => &mut self.mask_top,
            Tgt::Mask(Side::Bottom) => &mut self.mask_bot,
            Tgt::Silk(Side::Top) => &mut self.silk_top,
            Tgt::Silk(Side::Bottom) => &mut self.silk_bot,
        }
    }

    /// Non-empty meshes with their names.
    fn named(self) -> Vec<(String, Mesh)> {
        let all = [
            ("Copper top", self.cu_top),
            ("Copper bottom", self.cu_bot),
            ("Mask top", self.mask_top),
            ("Mask bottom", self.mask_bot),
            ("Silk top", self.silk_top),
            ("Silk bottom", self.silk_bot),
            ("Via barrels", self.barrel),
        ];
        all.into_iter()
            .filter(|(_, b)| !b.is_empty())
            .map(|(n, b)| (n.to_string(), b.finish()))
            .collect()
    }
}

fn layers_for(pcb: &Pcb, drills: &[Drill], th: f64) -> Sink {
    let mut s = Sink {
        cu_top: MeshB::new(COPPER_COLOR),
        barrel: MeshB::new(COPPER_COLOR),
        cu_bot: MeshB::new(COPPER_COLOR),
        mask_top: MeshB::new(MASK_COLOR),
        mask_bot: MeshB::new(MASK_COLOR),
        silk_top: MeshB::new(SILK_COLOR),
        silk_bot: MeshB::new(SILK_COLOR),
    };
    // Copper and silk drawn by footprints: pads, and the graphics of the definition.
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        for pi in 0..def.pads.len() {
            // Copper of each outer side from the board model (shape per layer, stacks, custom outlines).
            for (layer, t) in [(Layer::Top, Tgt::Cu(Side::Top)), (Layer::Bottom, Tgt::Cu(Side::Bottom))] {
                let (z0, z1) = zr(t, th);
                for poly in padgeom::pad_shape_on(pcb, fi, pi, layer) {
                    let outer: Vec<P2> = poly.outer.iter().map(|q| b3(pm(*q))).collect();
                    let holes: Vec<Vec<P2>> = poly.holes.iter().map(|h| h.iter().map(|q| b3(pm(*q))).collect()).collect();
                    copper_prism(s.get(t), &outer, &holes, drills, z0, z1);
                }
            }
        }
        for g in &primitive_graphics(&def.graphics) {
            let (layer, pts, width, closed) = match g {
                FpGraphic::Rect { .. } => continue,
                FpGraphic::Line { layer, a, b, width } => (*layer, vec![pm(*a), pm(*b)], *width, false),
                FpGraphic::Circle { layer, c, r, width } => (*layer, circle(pm(*c), r.mm64(), 48), *width, true),
                FpGraphic::Arc {
                    layer,
                    c,
                    r,
                    start_deg,
                    end_deg,
                    width,
                } => (*layer, arc_pts(pm(*c), r.mm64(), *start_deg as f64, *end_deg as f64), *width, false),
            };
            if let Some(t) = tgt_of(layer, fp.bottom) {
                let pts: Vec<P2> = pts.iter().map(|p| fp_3d(fp, *p)).collect();
                let (z0, z1) = zr(t, th);
                extrude_line_cut(s.get(t), &pts, width.mm64(), closed, cut_of(t, drills), z0, z1);
            }
        }
    }
    // Board copper and silk.
    // Vias: the land on each outer side the span reaches. A through via's hole is one of `drills`;
    // a blind, buried or micro via cuts its own hole in the land and has a barrel over its depth.
    for v in &pcb.vias {
        let c = b3(pm(v.pos));
        let ring = circle(c, v.dia.mm64() / 2.0, DISC_SEG);
        let through = v.kind(&pcb.stackup) == ViaKind::Through;
        let hole = circle(c, v.hole.mm64() / 2.0, HOLE_SEG);
        let extra: Vec<Vec<P2>> = if through || v.hole <= Nm::ZERO { vec![] } else { vec![hole.clone()] };
        let sides = [
            (Tgt::Cu(Side::Top), v.on_layer(Layer::Top, &pcb.stackup)),
            (Tgt::Cu(Side::Bottom), v.on_layer(Layer::Bottom, &pcb.stackup)),
        ];
        for (t, on) in sides {
            if !on {
                continue;
            }
            let (z0, z1) = zr(t, th);
            copper_prism(s.get(t), &ring, &extra, drills, z0, z1);
        }
        if !through && v.hole > Nm::ZERO {
            if let Some((z_hi, z_lo)) = barrel_z(pcb, v) {
                // The hole's wall, seen from inside the hole: the same clockwise ring the board holes use.
                walls(&mut s.barrel, &cw(&hole), z_lo, z_hi);
            }
        }
    }
    // Plated mechanical holes: a copper barrel through the whole board, like a via's.
    for h in pcb.holes.iter().filter(|h| h.fab.plated && h.diameter > Nm::ZERO) {
        let d = mech_drill(h);
        if drill_fits(&outline_3d(pcb), &d) {
            walls(&mut s.barrel, &cw(&d.ring), -th, 0.0);
        }
    }
    // Solder mask over both faces, cut by the openings of the pads and vias.
    for (bottom, t) in [(false, Tgt::Mask(Side::Top)), (true, Tgt::Mask(Side::Bottom))] {
        let (z0, z1) = zr(t, th);
        mask_slab(s.get(t), pcb, bottom, z0, z1);
    }
    for tr in &pcb.tracks {
        let Some(t) = tgt_of(tr.layer, false) else { continue };
        let w = tr.width.mm64();
        let pts: Vec<P2> = tr.points.iter().map(|p| b3(pm(*p))).collect();
        let (z0, z1) = zr(t, th);
        extrude_ribbons_cut(s.get(t), &pts, w, false, drills, z0, z1);
        // Round joints and ends.
        for p in &pts {
            copper_prism(s.get(t), &circle(*p, w / 2.0, DISC_SEG), &[], drills, z0, z1);
        }
    }
    for a in &pcb.arcs {
        let Some(t) = tgt_of(a.layer, false) else { continue };
        let (start, end) = (a.start_deg as f64, a.end_deg as f64);
        let closed = end - start >= 359.9;
        let pts: Vec<P2> = arc_pts(pm(a.center), a.radius.mm64(), start, end).iter().map(|p| b3(*p)).collect();
        let (z0, z1) = zr(t, th);
        extrude_line_cut(s.get(t), &pts, a.width.mm64(), closed, drills, z0, z1);
    }
    for f in &pcb.fills {
        let Some(t) = tgt_of(f.layer, false) else { continue };
        let (lo, hi) = (pm(f.min), pm(f.max));
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let (hw, hh) = ((hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0);
        let cs = rot_cs(f.rot_deg);
        let poly: Vec<P2> = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]]
            .iter()
            .map(|q| b3(add(c, rotate(*q, cs))))
            .collect();
        let (z0, z1) = zr(t, th);
        copper_prism(s.get(t), &poly, &[], drills, z0, z1);
    }
    for r in &pcb.regions {
        let Some(t) = tgt_of(r.layer, false) else { continue };
        let outer: Vec<P2> = r.outline.iter().map(|p| b3(pm(*p))).collect();
        let holes: Vec<Vec<P2>> = r.cutouts.iter().map(|h| h.iter().map(|p| b3(pm(*p))).collect()).collect();
        let (z0, z1) = zr(t, th);
        copper_prism(s.get(t), &outer, &holes, drills, z0, z1);
    }
    for l in &pcb.lines {
        let Some(t) = tgt_of(l.layer, false) else { continue };
        let pts = [b3(pm(l.a)), b3(pm(l.b))];
        let (z0, z1) = zr(t, th);
        extrude_line_cut(s.get(t), &pts, l.width.mm64(), false, drills, z0, z1);
    }
    // Poured copper: each filled island with its holes, cut by the drilled holes like the other copper.
    for p in &pcb.pours {
        let Some(t) = tgt_of(p.layer, false) else { continue };
        let (z0, z1) = zr(t, th);
        for f in &p.filled {
            let outer: Vec<P2> = f.outer.iter().map(|q| b3(pm(*q))).collect();
            let holes: Vec<Vec<P2>> = f.holes.iter().map(|h| h.iter().map(|q| b3(pm(*q))).collect()).collect();
            copper_prism(s.get(t), &outer, &holes, drills, z0, z1);
        }
    }
    // Board graphics on the copper and overlay layers: outlines stroked at their pen, filled shapes as slabs.
    for g in &pcb.graphics {
        if matches!(g.shape, crate::model::BoardShapeKind::Image { .. }) {
            continue;
        }
        let Some(t) = tgt_of(g.layer, false) else { continue };
        let (z0, z1) = zr(t, th);
        let (pts, closed) = g.shape.outline_mm();
        let pts: Vec<P2> = pts.iter().map(|p| b3(*p)).collect();
        if pts.len() < 2 {
            continue;
        }
        if g.shape.is_filled() {
            match t {
                Tgt::Cu(_) => copper_prism(s.get(t), &pts, &[], drills, z0, z1),
                _ => prism(s.get(t), &pts, &[], z0, z1),
            }
        } else {
            extrude_line_cut(s.get(t), &pts, g.width.mm64().max(0.05), closed, cut_of(t, drills), z0, z1);
        }
    }
    // Texts: the board texts and the footprint texts on the overlays, and the designators of the footprints.
    // Texts are set in the 2D view's font (`text3d`); the point is in board mm, y down.
    for t in &pcb.texts {
        let text = crate::project::params::expand(&t.text, &pcb.param_scope);
        let anchor = resolve_anchor(t.style.as_ref(), (TbAlign::Center, TbVAlign::Middle));
        let polys = text3d::text_fill_mm(&text, t.height.mm64(), pm(t.pos), anchor, t.style.as_ref(), t.rot_deg as f64);
        draw_polys_3d(&mut s, t.layer, th, &polys);
    }
    for layer in [Layer::TopOverlay, Layer::BottomOverlay] {
        for bt in crate::pcb_geom::fp_texts::on_layer(pcb, layer) {
            let anchor = resolve_anchor(bt.style.as_ref(), (TbAlign::Center, TbVAlign::Middle));
            let polys = text3d::text_fill_mm(&bt.text, bt.height, bt.at, anchor, bt.style.as_ref(), bt.rot_deg as f64);
            draw_polys_3d(&mut s, bt.layer, th, &polys);
        }
    }
    for fp in &pcb.footprints {
        let Some(def) = pcb.def_of(fp) else { continue };
        let Some(plate) = designator_plate(fp, def) else { continue };
        // The designator goes on the silk of the side the part sits on. A top-side one is set in the 2D view's
        // font; a bottom-side one reads mirrored, so the 2D view draws it with the stroke font: the same strokes here.
        let side = if fp.bottom { Layer::BottomOverlay } else { Layer::TopOverlay };
        if plate.bottom {
            let strokes: Vec<Vec<P2>> = designator_strokes_mm(&plate)
                .into_iter()
                .map(|line| line.into_iter().map(b3).collect())
                .collect();
            draw_text_3d(&mut s, side, th, &strokes, plate.height as f64 * text_pen(plate.style.as_ref()));
        } else {
            draw_polys_3d(&mut s, side, th, &text3d::plate_fill_mm(&plate));
        }
    }
    s
}

/// The strokes of footprint `fp`'s designator on the 3D plane (mm), from the shared plate that the 2D view and the
/// Gerber silk use. None when the designator is hidden or empty.
pub fn designator_strokes_3d(fp: &Footprint, def: &FootprintDef) -> Option<Vec<Vec<P2>>> {
    let plate = designator_plate(fp, def)?;
    Some(
        designator_strokes_mm(&plate)
            .into_iter()
            .map(|line| line.into_iter().map(b3).collect())
            .collect(),
    )
}

/// Extrudes text outlines (board mm, from `text3d`) onto the slab of the side `layer` is on.
fn draw_polys_3d(s: &mut Sink, layer: Layer, th: f64, polys: &[text3d::Poly]) {
    let Some(t) = tgt_of(layer, false) else { return };
    let (z0, z1) = zr(t, th);
    for p in polys {
        let outer: Vec<P2> = p.outer.iter().map(|q| b3(*q)).collect();
        let holes: Vec<Vec<P2>> = p.holes.iter().map(|h| h.iter().map(|q| b3(*q)).collect()).collect();
        prism(s.get(t), &outer, &holes, z0, z1);
    }
}

/// Extrudes text strokes (3D frame) onto the slab of the side `layer` is on, `pen` mm wide.
fn draw_text_3d(s: &mut Sink, layer: Layer, th: f64, strokes: &[Vec<P2>], pen: f64) {
    let Some(t) = tgt_of(layer, false) else { return };
    let (z0, z1) = zr(t, th);
    for line in strokes {
        if line.len() >= 2 {
            extrude_ribbons(s.get(t), line, pen.max(0.05), false, z0, z1);
        }
    }
}

/// Solder mask of one side (`bottom` false = top) between z0 and z1: the board outline minus the mask
/// openings (pads and vias with an opening there, from `board::maskpaste`) and minus the holes that have no
/// pad (mechanical holes and footprint NPTH holes): a drill goes through the mask, so they show as holes.
fn mask_slab(b: &mut MeshB, pcb: &Pcb, bottom: bool, z0: f64, z1: f64) {
    let mut all: geom2d::Shape = maskpaste::mask_openings(pcb, bottom).into_iter().flat_map(|(_, s)| s).collect();
    all.extend(bare_hole_shapes(pcb));
    let open = geom2d::union(&all, &vec![]);
    for p in &geom2d::difference(&geom2d::board_shape(pcb), &open) {
        let outer: Vec<P2> = p.outer.iter().map(|q| b3(pm(*q))).collect();
        let holes: Vec<Vec<P2>> = p.holes.iter().map(|h| h.iter().map(|q| b3(pm(*q))).collect()).collect();
        prism(b, &outer, &holes, z0, z1);
    }
}

/// The holes without a pad, in board coordinates: mechanical holes (round, or a slot as two discs and the band
/// between them) and the NPTH holes of the footprints.
fn bare_hole_shapes(pcb: &Pcb) -> geom2d::Shape {
    let pt = |q: P2| -> crate::units::Pt { [Nm::from_mm(q[0]), Nm::from_mm(q[1])] };
    let disc = |c: P2, r: f64| geom2d::Polygon {
        outer: (0..HOLE_SEG)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / HOLE_SEG as f64;
                pt([c[0] + r * t.cos(), c[1] + r * t.sin()])
            })
            .collect(),
        holes: vec![],
    };
    let mut out = vec![];
    for h in pcb.holes.iter().filter(|h| h.diameter > Nm::ZERO) {
        let r = h.diameter.mm64() / 2.0;
        let (a, b) = crate::pcb_geom::obj_hole::ends_mm(h);
        let (a, b) = ([a[0] as f64, a[1] as f64], [b[0] as f64, b[1] as f64]);
        out.push(disc(a, r));
        let len = dist2(a, b);
        if len > 1e-9 {
            out.push(disc(b, r));
            let n = [-(b[1] - a[1]) / len * r, (b[0] - a[0]) / len * r];
            out.push(geom2d::Polygon {
                outer: vec![
                    pt([a[0] + n[0], a[1] + n[1]]),
                    pt([a[0] - n[0], a[1] - n[1]]),
                    pt([b[0] - n[0], b[1] - n[1]]),
                    pt([b[0] + n[0], b[1] + n[1]]),
                ],
                holes: vec![],
            });
        }
    }
    for fp in &pcb.footprints {
        let Some(def) = pcb.def_of(fp) else { continue };
        for (pos, d) in &def.npth {
            out.push(disc(fp_board(fp, pm(*pos)), d.mm64() / 2.0));
        }
    }
    out
}

/// Points of an arc, one every 5 degrees at most, from `a0` to `a1` (degrees).
fn arc_pts(c: P2, r: f64, a0: f64, a1: f64) -> Vec<P2> {
    let n = (((a1 - a0).abs() / 5.0).ceil() as usize).max(2);
    (0..=n)
        .map(|k| {
            let a = (a0 + (a1 - a0) * k as f64 / n as f64).to_radians();
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

// ---------------------------------------------------------------- footprints

/// Footprint-local point (mm) to board point (mm, y down): mirror for the bottom side, turn, move.
fn fp_board(fp: &Footprint, p: P2) -> P2 {
    add(pm(fp.pos), fp_lin(fp, p))
}

/// Mirror and turn only (a direction, or a point relative to the footprint origin).
fn fp_lin(fp: &Footprint, p: P2) -> P2 {
    let x = if fp.bottom { -p[0] } else { p[0] };
    rotate([x, p[1]], rot_cs(fp.rot_deg))
}

/// Footprint-local point to 3D plane coordinates.
fn fp_3d(fp: &Footprint, p: P2) -> P2 {
    b3(fp_board(fp, p))
}

/// Footprint-local 3D point (x, -y, z) to world 3D.
fn place_pt(fp: &Footprint, th: f64, p: P3) -> P3 {
    let q = fp_3d(fp, [p[0], -p[1]]);
    [q[0], q[1], if fp.bottom { -th - p[2] } else { p[2] }]
}

/// Footprint-local 3D direction to world 3D (no move).
fn place_dir(fp: &Footprint, n: P3) -> P3 {
    let q = b3(fp_lin(fp, [n[0], -n[1]]));
    [q[0], q[1], if fp.bottom { -n[2] } else { n[2] }]
}

fn place_mesh(fp: &Footprint, th: f64, mut m: Mesh) -> Mesh {
    // The transform reverses handedness only when its determinant is negative; it is +1 for
    // both sides, but check it so a change of the mapping cannot turn bodies inside out.
    let ex = place_dir(fp, [1.0, 0.0, 0.0]);
    let ey = place_dir(fp, [0.0, 1.0, 0.0]);
    let ez = place_dir(fp, [0.0, 0.0, 1.0]);
    let flip = dot3(cross3(ex, ey), ez) < 0.0;
    for p in m.positions.iter_mut() {
        let q = place_pt(fp, th, p.map(|v| v as f64));
        *p = q.map(|v| v as f32);
    }
    for n in m.normals.iter_mut() {
        let q = place_dir(fp, n.map(|v| v as f64));
        let l = len3(q).max(1e-12);
        *n = q.map(|v| (v / l) as f32);
    }
    if flip {
        for t in m.indices.chunks_mut(3) {
            t.swap(1, 2);
        }
    }
    m
}

/// The placement of a footprint as an affine map of footprint-local 3D points to board 3D
/// (for STEP instancing): the origin, and the images of the three unit axes (the columns of the
/// linear part). Same mapping as `place_mesh`, so instanced geometry lands where the meshes do.
pub fn footprint_placement(fp: &Footprint, th: f64) -> ([f64; 3], [[f64; 3]; 3]) {
    let o = place_pt(fp, th, [0.0; 3]);
    let col = |e: P3| {
        let q = place_pt(fp, th, e);
        [q[0] - o[0], q[1] - o[1], q[2] - o[2]]
    };
    (o, [col([1.0, 0.0, 0.0]), col([0.0, 1.0, 0.0]), col([0.0, 0.0, 1.0])])
}

// ---------------------------------------------------------------- mesh building

/// Triangle soup builder: every triangle gets its own three vertices carrying its normal.
struct MeshB {
    pos: Vec<[f32; 3]>,
    nor: Vec<[f32; 3]>,
    idx: Vec<u32>,
    color: [u8; 4],
}

impl MeshB {
    fn new(color: [u8; 4]) -> Self {
        MeshB {
            pos: vec![],
            nor: vec![],
            idx: vec![],
            color,
        }
    }

    fn is_empty(&self) -> bool {
        self.idx.is_empty()
    }

    /// One triangle with normal `n`; the vertex order is fixed so it is counter-clockwise seen
    /// from `n`. Zero-area triangles are skipped.
    fn tri(&mut self, p: [P3; 3], n: P3) {
        let (a, mut b, mut c) = (p[0], p[1], p[2]);
        let cr = cross3(sub3(b, a), sub3(c, a));
        let cl = len3(cr);
        if cl.is_nan() || cl <= 1e-12 {
            return;
        }
        let nl = len3(n);
        let n = if nl > 1e-12 { scale3(n, 1.0 / nl) } else { scale3(cr, 1.0 / cl) };
        if dot3(cr, n) < 0.0 {
            std::mem::swap(&mut b, &mut c);
        }
        let base = self.pos.len() as u32;
        for q in [a, b, c] {
            self.pos.push(q.map(|v| v as f32));
            self.nor.push(n.map(|v| v as f32));
        }
        self.idx.extend([base, base + 1, base + 2]);
    }

    /// Quad p0 p1 p2 p3 (in order around it) as two triangles.
    fn quad(&mut self, p: [P3; 4], n: P3) {
        self.tri([p[0], p[1], p[2]], n);
        self.tri([p[0], p[2], p[3]], n);
    }

    fn finish(self) -> Mesh {
        Mesh {
            positions: self.pos,
            normals: self.nor,
            indices: self.idx,
            color: self.color,
        }
    }
}

/// Side walls of a closed ring at heights z0..z1. The ring's material must be on its left
/// (counter-clockwise outer rings, clockwise holes), so the wall normal is the right-hand normal.
fn walls(b: &mut MeshB, ring: &[P2], z0: f64, z1: f64) {
    let n = ring.len();
    for i in 0..n {
        let (a, c) = (ring[i], ring[(i + 1) % n]);
        let d = sub2(c, a);
        let l = len2(d);
        if l < 1e-12 {
            continue;
        }
        let nrm = [d[1] / l, -d[0] / l, 0.0];
        b.quad([lift(a, z0), lift(c, z0), lift(c, z1), lift(a, z1)], nrm);
    }
}

/// Solid between z0 and z1 over a polygon with holes: both faces triangulated with the holes, and
/// the walls of the outline and of every hole.
fn prism(b: &mut MeshB, outer: &[P2], holes: &[Vec<P2>], z0: f64, z1: f64) {
    if outer.len() < 3 {
        return;
    }
    let outer = ccw(outer);
    let holes: Vec<Vec<P2>> = holes.iter().filter(|h| h.len() >= 3).map(|h| cw(h)).collect();
    for t in triangulate_with_holes(&outer, &holes) {
        b.tri([lift(t[0], z1), lift(t[1], z1), lift(t[2], z1)], [0.0, 0.0, 1.0]);
        b.tri([lift(t[0], z0), lift(t[1], z0), lift(t[2], z0)], [0.0, 0.0, -1.0]);
    }
    walls(b, &outer, z0, z1);
    for h in &holes {
        walls(b, h, z0, z1);
    }
}

/// A copper slab over `outer`, cut by `extra` holes (cutouts) and by every drilled hole whose
/// centre lies inside the shape and which fits in it.
fn copper_prism(b: &mut MeshB, outer: &[P2], extra: &[Vec<P2>], drills: &[Drill], z0: f64, z1: f64) {
    if outer.len() < 3 {
        return;
    }
    let mut holes: Vec<Vec<P2>> = extra.to_vec();
    let mut partial: Vec<Vec<P2>> = vec![];
    for d in drills {
        if drill_fits(outer, d) {
            if !extra.iter().any(|h| point_in_ring(h, d.c)) {
                holes.push(d.ring.clone());
            }
        } else if ring_touches(outer, &d.ring) {
            partial.push(d.ring.clone());
        }
    }
    if partial.is_empty() {
        prism(b, outer, &holes, z0, z1);
        return;
    }
    // A drill that crosses the edge of this copper (a track or pour edge, or a slot in a narrow pad) takes its
    // part of the copper away: the copper minus the drill outlines, piece by piece.
    let outer_c = ccw(outer);
    let subject = vec![geom2d::Polygon {
        outer: outer_c.iter().map(|q| to_pt(*q)).collect(),
        holes: holes.iter().map(|h| cw(h).iter().map(|q| to_pt(*q)).collect()).collect(),
    }];
    let cut: geom2d::Shape = partial
        .iter()
        .map(|r| geom2d::Polygon {
            outer: ccw(r).iter().map(|q| to_pt(*q)).collect(),
            holes: vec![],
        })
        .collect();
    for p in geom2d::difference(&subject, &cut) {
        let o: Vec<P2> = p.outer.iter().map(|q| from_pt(*q)).collect();
        let hs: Vec<Vec<P2>> = p.holes.iter().map(|h| h.iter().map(|q| from_pt(*q)).collect()).collect();
        prism(b, &o, &hs, z0, z1);
    }
}

/// A 3D plane point as a board point (units `Nm`), and back.
fn to_pt(q: P2) -> crate::units::Pt {
    [Nm::from_mm(q[0]), Nm::from_mm(q[1])]
}

fn from_pt(q: crate::units::Pt) -> P2 {
    [q[0].mm64(), q[1].mm64()]
}

/// The ring of a drill and the shape `outer` share some area: a vertex of one lies inside the other, or their
/// edges cross.
fn ring_touches(outer: &[P2], ring: &[P2]) -> bool {
    let bb = |r: &[P2]| {
        r.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), q| {
            ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
        })
    };
    let (olo, ohi) = bb(outer);
    let (rlo, rhi) = bb(ring);
    if rhi[0] < olo[0] || rlo[0] > ohi[0] || rhi[1] < olo[1] || rlo[1] > ohi[1] {
        return false;
    }
    if ring.iter().any(|q| point_in_ring(outer, *q)) || outer.iter().any(|q| point_in_ring(ring, *q)) {
        return true;
    }
    let (n, m) = (outer.len(), ring.len());
    (0..m).any(|j| (0..n).any(|i| seg_cross(ring[j], ring[(j + 1) % m], outer[i], outer[(i + 1) % n])))
}

/// A stroked line or arc of width `w`, with round ends and round joints: the ribbon of each segment plus a disc of
/// half the width at every vertex (the ends of an open line included). Used for lines, arcs and graphics.
#[cfg(test)]
fn extrude_line(b: &mut MeshB, pts: &[P2], w: f64, closed: bool, z0: f64, z1: f64) {
    extrude_line_cut(b, pts, w, closed, &[], z0, z1);
}

/// `extrude_line` with copper: the drills in `cut` are cut out of the ribbons and joints.
fn extrude_line_cut(b: &mut MeshB, pts: &[P2], w: f64, closed: bool, cut: &[Drill], z0: f64, z1: f64) {
    extrude_ribbons_cut(b, pts, w, closed, cut, z0, z1);
    if w > 0.0 {
        for p in pts {
            copper_prism(b, &circle(*p, w / 2.0, DISC_SEG), &[], cut, z0, z1);
        }
    }
}

/// A polyline drawn with width `w` as flat ribbons (one slab per segment, no joints).
fn extrude_ribbons(b: &mut MeshB, pts: &[P2], w: f64, closed: bool, z0: f64, z1: f64) {
    extrude_ribbons_cut(b, pts, w, closed, &[], z0, z1);
}

/// `extrude_ribbons` with copper: each segment's slab has the drills in `cut` taken out.
fn extrude_ribbons_cut(b: &mut MeshB, pts: &[P2], w: f64, closed: bool, cut: &[Drill], z0: f64, z1: f64) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let (a, c) = (pts[i], pts[(i + 1) % n]);
        let d = sub2(c, a);
        let l = len2(d);
        if l < 1e-12 {
            continue;
        }
        let h = w / 2.0;
        let nrm = [-d[1] / l * h, d[0] / l * h];
        let quad = [add(a, nrm), add(c, nrm), sub2(c, nrm), sub2(a, nrm)];
        copper_prism(b, &quad, &[], cut, z0, z1);
    }
}

/// UV sphere, centre `c` (3D), radius `r`.
fn sphere(b: &mut MeshB, c: P3, r: f64) {
    let (nl, ns) = (10usize, 20usize);
    let pt = |i: usize, j: usize| -> P3 {
        let th = PI * i as f64 / nl as f64;
        let ph = 2.0 * PI * j as f64 / ns as f64;
        [c[0] + r * th.sin() * ph.cos(), c[1] + r * th.sin() * ph.sin(), c[2] + r * th.cos()]
    };
    for i in 0..nl {
        for j in 0..ns {
            let q = [pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1)];
            let mid = scale3(q.iter().fold([0.0; 3], |s, p| add3(s, *p)), 0.25);
            b.quad(q, sub3(mid, c));
        }
    }
}

/// Places a footprint-local mesh of one body on the board (see `place_mesh`).
fn lift(p: P2, z: f64) -> P3 {
    [p[0], p[1], z]
}

// ---------------------------------------------------------------- polygons with holes

/// Triangulates a polygon with holes (2D). `outer` and `holes` are closed rings without a repeated
/// last point, in either orientation. Holes are joined to the outline with bridges, then the
/// resulting ring is ear-clipped. Returns counter-clockwise triangles whose areas add up to the
/// outer area minus the holes.
pub fn triangulate_with_holes(outer: &[P2], holes: &[Vec<P2>]) -> Vec<[P2; 3]> {
    let total = outer.len() + holes.iter().map(Vec::len).sum::<usize>();
    if total > TILE_POINTS && outer.len() >= 3 {
        return triangulate_tiled(outer, holes, total);
    }
    triangulate_direct(outer, holes)
}

/// Above this many points (outline and holes) a polygon is cut into grid cells first: the ear clipping
/// is quadratic in the points of one ring, so a board with hundreds of drilled holes took seconds.
const TILE_POINTS: usize = 600;

/// `triangulate_with_holes` of a large polygon: cut into a grid of cells of about `TILE_POINTS / 3`
/// points each (an intersection with each cell, the holes that reach it only), each cell
/// triangulated on its own. The cells share their edges, so the triangles cover the same area.
fn triangulate_tiled(outer: &[P2], holes: &[Vec<P2>], total: usize) -> Vec<[P2; 3]> {
    let bb = |r: &[P2]| {
        r.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), p| {
            ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
        })
    };
    let (lo, hi) = bb(outer);
    let g = ((total as f64 / (TILE_POINTS as f64 / 3.0)).sqrt().ceil() as usize).clamp(2, 64);
    let (cw_, ch) = ((hi[0] - lo[0]) / g as f64, (hi[1] - lo[1]) / g as f64);
    let hole_bb: Vec<([f64; 2], [f64; 2])> = holes.iter().map(|h| bb(h)).collect();
    let outer_pt: Vec<crate::units::Pt> = ccw(outer).iter().map(|q| to_pt(*q)).collect();
    let mut tris = vec![];
    for iy in 0..g {
        for ix in 0..g {
            // The last cell ends on the bounds exactly (no rounding gap).
            let x0 = lo[0] + cw_ * ix as f64;
            let x1 = if ix + 1 == g { hi[0] } else { lo[0] + cw_ * (ix + 1) as f64 };
            let y0 = lo[1] + ch * iy as f64;
            let y1 = if iy + 1 == g { hi[1] } else { lo[1] + ch * (iy + 1) as f64 };
            let hs: Vec<Vec<crate::units::Pt>> = holes
                .iter()
                .zip(&hole_bb)
                .filter(|(h, (a, b))| h.len() >= 3 && a[0] <= x1 && b[0] >= x0 && a[1] <= y1 && b[1] >= y0)
                .map(|(h, _)| cw(h).iter().map(|q| to_pt(*q)).collect())
                .collect();
            let subject = vec![geom2d::Polygon {
                outer: outer_pt.clone(),
                holes: hs,
            }];
            let cell = vec![geom2d::Polygon {
                outer: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].iter().map(|q| to_pt(*q)).collect(),
                holes: vec![],
            }];
            for p in geom2d::intersection(&subject, &cell) {
                let o: Vec<P2> = p.outer.iter().map(|q| from_pt(*q)).collect();
                let h: Vec<Vec<P2>> = p.holes.iter().map(|h| h.iter().map(|q| from_pt(*q)).collect()).collect();
                tris.extend(triangulate_direct(&o, &h));
            }
        }
    }
    tris
}

/// The ear clipping of `triangulate_with_holes` on the whole polygon at once.
fn triangulate_direct(outer: &[P2], holes: &[Vec<P2>]) -> Vec<[P2; 3]> {
    if outer.len() < 3 {
        return vec![];
    }
    let outer_ring = ccw(outer);
    let mut pts: Vec<P2> = outer_ring.clone();
    let n = pts.len();
    let mut ring: Vec<usize> = (0..n).collect();
    let mut edges: Vec<(usize, usize)> = (0..n).map(|i| (i, (i + 1) % n)).collect();
    let mut holes: Vec<Vec<P2>> = holes.iter().filter(|h| h.len() >= 3).map(|h| cw(h)).collect();
    holes.sort_by(|a, b| max_x(b).total_cmp(&max_x(a)));
    // Every hole's points and edges go in first, so a bridge is checked against all of them.
    let mut loops: Vec<Vec<usize>> = vec![];
    for h in &holes {
        let base = pts.len();
        let m = h.len();
        pts.extend_from_slice(h);
        loops.push((base..base + m).collect());
        for i in 0..m {
            edges.push((base + i, base + (i + 1) % m));
        }
    }
    for hid in &loops {
        let m = hid.len();
        let j0 = (0..m).max_by(|&a, &b| pts[hid[a]][0].total_cmp(&pts[hid[b]][0])).unwrap_or(0);
        let hv = hid[j0];
        let hp = pts[hv];
        let k = bridge_slot(&pts, &edges, &ring, hp, &outer_ring, &holes);
        let rv = ring[k];
        edges.push((rv, hv));
        let mut nr = Vec::with_capacity(ring.len() + m + 2);
        nr.extend_from_slice(&ring[..=k]);
        nr.extend((0..=m).map(|t| hid[(j0 + t) % m]));
        nr.push(rv);
        nr.extend_from_slice(&ring[k + 1..]);
        ring = nr;
    }
    ear_clip(&pts, ring, &holes)
}

/// The ring position where the bridge from the hole point `hp` joins the ring. A vertex may appear
/// more than once in the ring (after an earlier bridge), and the bridge must leave inside the corner
/// of the copy it is spliced at, so a position counts when `in_corner` and `visible` both hold. Nearest
/// first. Without such a position: the nearest visible one, else the nearest.
fn bridge_slot(pts: &[P2], edges: &[(usize, usize)], ring: &[usize], hp: P2, outer: &[P2], holes: &[Vec<P2>]) -> usize {
    let m = ring.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| dist2(pts[ring[a]], hp).total_cmp(&dist2(pts[ring[b]], hp)));
    let corner_ok = |k: usize| in_corner(pts[ring[(k + m - 1) % m]], pts[ring[k]], pts[ring[(k + 1) % m]], hp);
    let vis = |k: usize| visible(pts, edges, hp, pts[ring[k]], outer, holes);
    order
        .iter()
        .copied()
        .find(|&k| corner_ok(k) && vis(k))
        .or_else(|| order.iter().copied().find(|&k| vis(k)))
        .unwrap_or(order[0])
}

/// Whether `q` lies inside the interior angle at `v` of a counter-clockwise ring whose neighbours are `p`
/// (before) and `n` (after).
fn in_corner(p: P2, v: P2, n: P2, q: P2) -> bool {
    let (a, b) = (orient(p, v, q), orient(v, n, q));
    if orient(p, v, n) > 0.0 {
        a >= 0.0 && b >= 0.0
    } else {
        a >= 0.0 || b >= 0.0
    }
}

/// Ear clipping of a ring of point ids (may repeat ids where bridges touch). `holes` are the hole
/// rings, used only by the fallback that clips a corner when no ear is found.
fn ear_clip(pts: &[P2], mut ring: Vec<usize>, holes: &[Vec<P2>]) -> Vec<[P2; 3]> {
    let mut tris = vec![];
    let mut i = 0usize;
    let mut stuck = 0usize;
    while ring.len() > 3 {
        let m = ring.len();
        i %= m;
        let (ia, ic) = ((i + m - 1) % m, (i + 1) % m);
        let (a, b, c) = (pts[ring[ia]], pts[ring[i]], pts[ring[ic]]);
        let o = orient(a, b, c);
        if o.abs() <= 1e-12 {
            // Zero-area corner: drop it, the area does not change.
            ring.remove(i);
            stuck = 0;
            continue;
        }
        if o > 0.0 && is_ear(pts, &ring, ia, i, ic) {
            tris.push([a, b, c]);
            ring.remove(i);
            stuck = 0;
        } else {
            i = (i + 1) % m;
            stuck += 1;
            if stuck > m {
                // No ear anywhere (a degenerate input): clip a corner that is safe, or stop.
                let Some(k) = (0..m).find(|&k| clip_ok(pts, &ring, holes, k)) else { break };
                let (p, q, r) = (pts[ring[(k + m - 1) % m]], pts[ring[k]], pts[ring[(k + 1) % m]]);
                tris.push([p, q, r]);
                ring.remove(k);
                i = k;
                stuck = 0;
            }
        }
    }
    if ring.len() == 3 {
        let (a, b, c) = (pts[ring[0]], pts[ring[1]], pts[ring[2]]);
        if orient(a, b, c) > 0.0 {
            tris.push([a, b, c]);
        }
    }
    tris
}

/// Clipping the corner at ring position `k` is safe: it is convex, no other ring point lies in its
/// triangle, and the triangle's centroid lies in no hole.
fn clip_ok(pts: &[P2], ring: &[usize], holes: &[Vec<P2>], k: usize) -> bool {
    let m = ring.len();
    let (ip, inx) = ((k + m - 1) % m, (k + 1) % m);
    let (p, q, r) = (pts[ring[ip]], pts[ring[k]], pts[ring[inx]]);
    if orient(p, q, r) <= 0.0 {
        return false;
    }
    let centroid = [(p[0] + q[0] + r[0]) / 3.0, (p[1] + q[1] + r[1]) / 3.0];
    if holes.iter().any(|h| point_in_ring(h, centroid)) {
        return false;
    }
    ring.iter().enumerate().all(|(j, &id)| {
        if j == ip || j == k || j == inx {
            return true;
        }
        let s = pts[id];
        if s == p || s == q || s == r {
            return true;
        }
        !(orient(p, q, s) >= 0.0 && orient(q, r, s) >= 0.0 && orient(r, p, s) >= 0.0)
    })
}

/// The corner at ring position `ib` is an ear when no other ring point lies in its triangle.
fn is_ear(pts: &[P2], ring: &[usize], ia: usize, ib: usize, ic: usize) -> bool {
    let (a, b, c) = (pts[ring[ia]], pts[ring[ib]], pts[ring[ic]]);
    ring.iter().enumerate().all(|(k, &id)| {
        if k == ia || k == ib || k == ic {
            return true;
        }
        let p = pts[id];
        if p == a || p == b || p == c {
            return true;
        }
        !(orient(a, b, p) >= 0.0 && orient(b, c, p) >= 0.0 && orient(c, a, p) >= 0.0)
    })
}

/// A bridge from `a` to `b` is usable when no edge crosses it, no point of the ring or of a hole lies
/// on it (other than its own ends), neither end touches an edge it is not an end of, and its middle is
/// inside the outline and outside every hole.
fn visible(pts: &[P2], edges: &[(usize, usize)], a: P2, b: P2, outer: &[P2], holes: &[Vec<P2>]) -> bool {
    const EPS: f64 = 1e-9;
    if pts.iter().any(|&p| p != a && p != b && dist_seg(p, a, b) < EPS) {
        return false;
    }
    for &(i, j) in edges {
        let (p, q) = (pts[i], pts[j]);
        if seg_cross(a, b, p, q) {
            return false;
        }
        for e in [a, b] {
            if e != p && e != q && dist_seg(e, p, q) < EPS {
                return false;
            }
        }
    }
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    point_in_ring(outer, mid) && !holes.iter().any(|h| point_in_ring(h, mid))
}

fn max_x(ring: &[P2]) -> f64 {
    ring.iter().map(|p| p[0]).fold(f64::MIN, f64::max)
}

// ---------------------------------------------------------------- 2D helpers

fn pm(p: Pt) -> P2 {
    [p[0].mm64(), p[1].mm64()]
}

/// Board point (mm, y down) to 3D plane coordinates.
fn b3(p: P2) -> P2 {
    [p[0], -p[1]]
}

fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub2(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn len2(a: P2) -> f64 {
    a[0].hypot(a[1])
}

fn dist2(a: P2, b: P2) -> f64 {
    len2(sub2(a, b))
}

fn sub3(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add3(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(a: P3, s: f64) -> P3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot3(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len3(a: P3) -> f64 {
    dot3(a, a).sqrt()
}

/// Rotation by `deg` with the sense of `sheet::rot_deg_v` (a quarter turn maps +x to +y); the
/// multiples of 90 degrees are exact.
fn rot_cs(deg: f32) -> (f64, f64) {
    let q = deg as f64 / 90.0;
    let qr = q.round();
    if (q - qr).abs() < 1e-4 {
        return match (qr as i64).rem_euclid(4) {
            0 => (1.0, 0.0),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
    }
    let t = (deg as f64).to_radians();
    (t.cos(), t.sin())
}

fn rotate(p: P2, cs: (f64, f64)) -> P2 {
    [p[0] * cs.0 - p[1] * cs.1, p[0] * cs.1 + p[1] * cs.0]
}

/// Twice the signed area (positive when counter-clockwise in the xy plane).
fn area2(r: &[P2]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i][0] * r[(i + 1) % n][1] - r[(i + 1) % n][0] * r[i][1]).sum()
}

fn ccw(r: &[P2]) -> Vec<P2> {
    let mut v = r.to_vec();
    if area2(&v) < 0.0 {
        v.reverse();
    }
    v
}

fn cw(r: &[P2]) -> Vec<P2> {
    let mut v = r.to_vec();
    if area2(&v) > 0.0 {
        v.reverse();
    }
    v
}

/// Counter-clockwise circle, `n` points, centre `c`.
fn circle(c: P2, r: f64, n: usize) -> Vec<P2> {
    (0..n)
        .map(|k| {
            let a = 2.0 * PI * k as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// Positive when c is left of a->b.
fn orient(a: P2, b: P2, c: P2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Segments a-b and c-d cross at a point interior to both.
fn seg_cross(a: P2, b: P2, c: P2, d: P2) -> bool {
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    o1 * o2 < 0.0 && o3 * o4 < 0.0
}

/// Even-odd rule.
fn point_in_ring(ring: &[P2], p: P2) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_seg(p: P2, a: P2, b: P2) -> f64 {
    let d = sub2(b, a);
    let l2 = dot3([d[0], d[1], 0.0], [d[0], d[1], 0.0]);
    let t = if l2 > 0.0 { ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2 } else { 0.0 };
    let t = t.clamp(0.0, 1.0);
    dist2(p, add(a, [d[0] * t, d[1] * t]))
}

/// A circle of centre `c`, radius `r` lies inside the ring (its centre inside and clear of the edges).
fn fits(ring: &[P2], c: P2, r: f64) -> bool {
    let n = ring.len();
    point_in_ring(ring, c) && (0..n).all(|i| dist_seg(c, ring[i], ring[(i + 1) % n]) > r)
}

/// The drill lies inside the shape `outer`. A round drill is tested as its circle; a slot is tested by its ring
/// (its bounding radius is far larger than the slot, so a circle test would reject slots that fit): the centre and
/// every ring point inside, and no ring edge crossing an edge of the outline.
fn drill_fits(outer: &[P2], d: &Drill) -> bool {
    if !d.slot {
        return fits(outer, d.c, d.r);
    }
    let (n, m) = (outer.len(), d.ring.len());
    if n < 3 || m < 3 || !point_in_ring(outer, d.c) || !d.ring.iter().all(|q| point_in_ring(outer, *q)) {
        return false;
    }
    (0..m).all(|j| {
        let (a, b) = (d.ring[j], d.ring[(j + 1) % m]);
        (0..n).all(|i| !seg_cross(a, b, outer[i], outer[(i + 1) % n]))
    })
}

#[cfg(any(test, feature = "test-support"))]
pub mod tests {
    use super::*;
    #[cfg(test)]
    use crate::mesh3d::model_paths::ModelContext;
    #[cfg(test)]
    use crate::model::Via;
    #[cfg(test)]
    use crate::model::{demo_pcb, BoardHole, HoleShape, ModelRef};
    use crate::model::{Footprint, FootprintDef, Pcb};
    #[cfg(test)]
    use std::collections::HashMap;

    #[test]
    fn a_mechanical_slot_has_a_band_one_radius_wide_between_its_ends() {
        // Routed slot 6 x 2 mm, centre (5, 5), along x: the band between the two discs runs from x 3 to 7, 1 mm
        // either side of the centre line (the mask and paste openings of a bare hole).
        let mut pcb = Pcb::default();
        pcb.holes.push(BoardHole {
            shape: HoleShape::Slot {
                length: Nm::from_mm(6.0),
                rot_deg: 0.0,
            },
            fab: Default::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            diameter: Nm::from_mm(2.0),
        });
        let shape = bare_hole_shapes(&pcb);
        assert_eq!(shape.len(), 3, "two discs and the band");
        for q in &shape[2].outer {
            let (x, y) = (q[0].mm64(), q[1].mm64());
            assert!((x - 3.0).abs() < 1e-6 || (x - 7.0).abs() < 1e-6, "band end x {x}");
            assert!((y - 4.0).abs() < 1e-6 || (y - 6.0).abs() < 1e-6, "band side y {y}");
        }
    }

    #[test]
    fn close_holes_that_do_not_overlap_are_both_cut() {
        // Two 0.6 mm holes 0.7 mm apart do not touch: both drills stay.
        let outline = Some(vec![
            [Nm::ZERO, Nm::ZERO],
            [Nm::from_mm(20.0), Nm::ZERO],
            [Nm::from_mm(20.0), Nm::from_mm(20.0)],
            [Nm::ZERO, Nm::from_mm(20.0)],
        ]);
        let mut pcb = Pcb { outline, ..Default::default() };
        pcb.holes.push(BoardHole {
            shape: HoleShape::Round,
            fab: Default::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            diameter: Nm::from_mm(0.6),
        });
        pcb.holes.push(BoardHole {
            shape: HoleShape::Round,
            fab: Default::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [Nm::from_mm(5.7), Nm::from_mm(5.0)],
            diameter: Nm::from_mm(0.6),
        });
        let outline: Vec<P2> = outline_3d(&pcb);
        assert_eq!(collect_drills(&pcb, &outline).len(), 2);
        pcb.holes[1].pos = [Nm::from_mm(5.4), Nm::from_mm(5.0)];
        assert_eq!(collect_drills(&pcb, &outline).len(), 1, "0.4 mm apart the two holes overlap");
    }

    #[test]
    fn usbc_shield_slot_is_cut_as_a_stadium_not_a_circle() {
        // ConnUSB-C_16p at (10, 10), shield pad at (-4.32, 0) with a 0.6 mm hole, 1.7 mm slot, 90 degree pad turn:
        // the 3D drill runs along board y (3D y -10.85 .. -9.15) and is 0.6 mm wide (3D x 5.38 .. 5.98).
        let def: FootprintDef = serde_json::from_str(include_str!("../../tests/fixtures/usbc_16p_footprint.json")).unwrap();
        let outline = Some(vec![
            [Nm::ZERO, Nm::ZERO],
            [Nm::from_mm(20.0), Nm::ZERO],
            [Nm::from_mm(20.0), Nm::from_mm(20.0)],
            [Nm::ZERO, Nm::from_mm(20.0)],
        ]);
        let mut pcb = Pcb { outline, ..Default::default() };
        pcb.fp_defs.insert("USBC".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "USBC".into(),
            designator: "J1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        let outline: Vec<P2> = outline_3d(&pcb);
        let drills = collect_drills(&pcb, &outline);
        let d = drills.iter().find(|d| dist2(d.c, [5.68, -10.0]) < 1e-3).expect("the shield pad has a drill");
        let (lo, hi) = d.ring.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(lo, hi), q| {
            ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
        });
        assert!((lo[0] - 5.38).abs() < 5e-3 && (hi[0] - 5.98).abs() < 5e-3, "x {lo:?} {hi:?}");
        assert!((lo[1] + 10.85).abs() < 5e-3 && (hi[1] + 9.15).abs() < 5e-3, "y {lo:?} {hi:?}");
        // A stadium: its area is the slot's 1.1 x 0.6 mm middle plus a disc of 0.6 mm.
        let area = area2(&d.ring).abs() / 2.0;
        assert!((area - (1.1 * 0.6 + PI * 0.09)).abs() < 2e-2, "area {area}");
    }

    #[test]
    fn body_visibility_selects_components_by_side() {
        let mut pcb = demo_pcb();
        assert!(pcb.footprints.len() >= 2, "the demo has parts");
        pcb.footprints.truncate(2);
        for (i, f) in pcb.footprints.iter_mut().enumerate() {
            f.bottom = i == 1;
        }
        let top = body_part_name(&pcb.footprints[0]);
        let bottom = body_part_name(&pcb.footprints[1]);
        let hidden = |vis: [bool; 2]| {
            let mut v: Vec<String> = hidden_body_names(&pcb, vis).into_iter().collect();
            v.sort();
            v
        };
        assert!(hidden([true, true]).is_empty(), "both eyes on: every body is drawn");
        assert_eq!(hidden([false, true]), vec![top.clone()], "Top off hides the top-side part only");
        assert_eq!(hidden([true, false]), vec![bottom.clone()], "Bottom off hides the bottom-side part only");
        let mut both = vec![top.clone(), bottom.clone()];
        both.sort();
        assert_eq!(hidden([false, false]), both, "both off hides both sides");
        assert!(body_shown(false, [true, false]) && !body_shown(true, [true, false]));
        assert!(!body_shown(false, [false, true]) && body_shown(true, [false, true]));
        // Hidden names are the designators, so they match the mesh names of the bodies.
        assert!(assembly_named_with(&pcb, &ModelContext::default())
            .iter()
            .any(|p| p.name.starts_with(&format!("{top} body "))));
    }

    #[test]
    fn parts_not_mounted_in_the_variant_get_no_bodies() {
        let pcb = demo_pcb();
        let body_names = |hidden: &[&str]| -> Vec<String> {
            let ctx = ModelContext {
                hidden: hidden.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            };
            assembly_named_with(&pcb, &ctx)
                .into_iter()
                .map(|m| m.name)
                .filter(|n| n.contains(" body "))
                .collect()
        };
        let all = body_names(&[]);
        let r1 = all.iter().filter(|n| n.starts_with("R1 body")).count();
        assert!(r1 > 0, "the demo R1 has bodies: {all:?}");
        let without = body_names(&["R1", "C2"]);
        assert!(without.iter().all(|n| !n.starts_with("R1 body") && !n.starts_with("C2 body")), "{without:?}");
        assert_eq!(without.len(), all.len() - r1 - all.iter().filter(|n| n.starts_with("C2 body")).count());
    }

    /// One triangle (1,0,0) (0,0,0) (0,1,0) with normal +z, in the model's own frame.
    #[cfg(test)]
    fn one_tri() -> Mesh {
        Mesh {
            positions: vec![[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            color: [200, 10, 10, 255],
        }
    }

    #[cfg(test)]
    const TRI_STL: &str = "solid t\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex 1 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid t\n";

    #[test]
    fn model_transform_scales_turns_and_moves_without_mirror() {
        // Triangle (0,0,0) (1,0,0) (0,1,0), scale 2, KiCad turn -90 about Z, offset (10, 2, 0) mm.
        // KiCad's sense: the model turns by +90 about Z, so +x goes to +y. The offset is added as it is.
        let mut tri = Mesh::default();
        tri.positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        tri.normals = vec![[0.0, 0.0, 1.0]; 3];
        tri.indices = vec![0, 1, 2];
        let mr = ModelRef {
            path: "x.wrl".into(),
            offset: [mm(10.0), mm(2.0), mm(0.0)],
            rot_deg: [0.0, 0.0, -90.0],
            scale: 2.0,
        };
        let m = model_body(&tri, &mr);
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(close(m.positions[0], [10.0, 2.0, 0.0]), "{:?}", m.positions[0]);
        assert!(close(m.positions[1], [10.0, 4.0, 0.0]), "{:?}", m.positions[1]);
        assert!(close(m.positions[2], [8.0, 2.0, 0.0]), "{:?}", m.positions[2]);
        assert_eq!(m.indices, vec![0, 1, 2]);
        assert!(close(m.normals[0], [0.0, 0.0, 1.0]));
    }

    #[test]
    fn kicad_turn_of_minus_90_about_x_stands_a_y_up_model_up() {
        // A Solid Edge / VRML model is y up. KiCad's rotate (xyz -90 0 0) stands it on the board: +y -> +z.
        let mr = ModelRef {
            path: "x".into(),
            offset: [mm(0.0); 3],
            rot_deg: [-90.0, 0.0, 0.0],
            scale: 1.0,
        };
        let mut m = one_tri();
        m.positions = vec![[0.0, 1.0, 0.0]; 3];
        let p = model_body(&m, &mr).positions[0];
        assert!((p[2] - 1.0).abs() < 1e-5 && p[1].abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn footprint_models_fall_back_to_bodies_and_record_notes() {
        let dir = std::env::temp_dir().join(format!("pcbcraft_build_models_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("tri.stl");
        std::fs::write(&stl, TRI_STL).unwrap();
        let ctx = ModelContext::default();
        let zero = [mm(0.0); 3];
        let mut def = FootprintDef::default();
        def.models.push(ModelRef {
            path: stl.display().to_string(),
            offset: zero,
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        let (meshes, out) = footprint_models(&def, &ctx);
        assert_eq!(meshes.len(), 1);
        assert!(!out.body_fallback);
        assert_eq!(out.used, vec![stl.clone()]);
        assert!(out.notes.is_empty());
        // A missing model and a STEP-only model leave the footprint on its bodies, with notes.
        std::fs::write(dir.join("only.step"), b"ISO-10303-21;").unwrap();
        def.models = vec![
            ModelRef {
                path: dir.join("gone.wrl").display().to_string(),
                offset: zero,
                rot_deg: [0.0; 3],
                scale: 1.0,
            },
            ModelRef {
                path: dir.join("only.step").display().to_string(),
                offset: zero,
                rot_deg: [0.0; 3],
                scale: 1.0,
            },
        ];
        let (meshes, out) = footprint_models(&def, &ctx);
        assert!(meshes.is_empty() && out.body_fallback && out.used.is_empty());
        assert_eq!(out.notes.len(), 2, "{:?}", out.notes);
        // Scale must be positive.
        def.models = vec![ModelRef {
            path: stl.display().to_string(),
            offset: zero,
            rot_deg: [0.0; 3],
            scale: 0.0,
        }];
        assert!(footprint_models(&def, &ctx).1.notes[0].contains("scale"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placed_footprint_uses_its_model_instead_of_the_bodies() {
        let mut pcb = demo_pcb();
        let fp = pcb.footprints[0].clone();
        let key = fp.footprint.clone();
        let dir = std::env::temp_dir().join(format!("pcbcraft_build_placed_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("tri.stl");
        std::fs::write(&stl, TRI_STL).unwrap();
        let ctx = ModelContext::default();
        let (bodies, out) = footprint_meshes_with(&pcb, &fp, &ctx);
        assert!(out.body_fallback && bodies.len() == pcb.fp_defs[&key].bodies.len());
        pcb.fp_defs.get_mut(&key).unwrap().models.push(ModelRef {
            path: stl.display().to_string(),
            offset: [mm(0.0); 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        let (meshes, out) = footprint_meshes_with(&pcb, &fp, &ctx);
        assert_eq!(meshes.len(), 1, "the model replaces the bodies");
        assert!(!out.body_fallback);
        // The assembly names the model part after the designator, so picking still works.
        let parts = assembly_named_with(&pcb, &ctx);
        let want = format!("{} body 1", fp.designator);
        assert!(parts.iter().any(|p| p.name == want));
        let _ = std::fs::remove_dir_all(&dir);
    }

    pub fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Triangles of the named assembly mesh `name` (0 when it is not there).
    #[cfg(test)]
    fn named_tris(list: &[NamedMesh], name: &str) -> usize {
        list.iter().find(|n| n.name == name).map_or(0, |n| n.mesh.triangle_count())
    }

    /// Area (mm²) of the flat faces that look up (normal +z), of a named mesh.
    #[cfg(test)]
    fn up_area(list: &[NamedMesh], name: &str) -> f64 {
        let Some(n) = list.iter().find(|n| n.name == name) else { return 0.0 };
        let m = &n.mesh;
        m.indices
            .chunks(3)
            .filter(|t| t.iter().all(|&i| m.normals[i as usize][2] > 0.99))
            .map(|t| {
                let p: Vec<P3> = t.iter().map(|&i| m.positions[i as usize].map(f64::from)).collect();
                0.5 * len3(cross3(sub3(p[1], p[0]), sub3(p[2], p[0])))
            })
            .sum()
    }

    #[test]
    fn pours_graphics_and_texts_are_in_the_board_3d() {
        use crate::model::{BoardGraphic, BoardShapeKind, NetId, PcbText, Pour, PourPoly};
        let mut pcb = rect_board();
        let base = assembly_named(&pcb);
        let (cu0, silk0) = (named_tris(&base, "Copper top"), named_tris(&base, "Silk top"));
        let sq = |x0: f64, y0: f64, s: f64| vec![[mm(x0), mm(y0)], [mm(x0 + s), mm(y0)], [mm(x0 + s), mm(y0 + s)], [mm(x0), mm(y0 + s)]];
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: sq(0.0, 0.0, 80.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: sq(5.0, 5.0, 40.0),
                holes: vec![],
            }],
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.2),
            shape: BoardShapeKind::Rect {
                min: [mm(50.0), mm(10.0)],
                max: [mm(70.0), mm(14.0)],
                filled: true,
                r: crate::units::Nm::ZERO,
            },
        });
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [mm(10.0), mm(40.0)],
            text: "AB".into(),
            height: mm(3.0),
            style: None,
        });
        let with = assembly_named(&pcb);
        assert!(named_tris(&with, "Copper top") > cu0, "the pour is copper");
        assert!(named_tris(&with, "Silk top") > silk0, "the overlay graphic and the text are silk");
        // The pour is 40 mm square: its top face is in the copper, the board face is not counted there.
        assert!(
            (up_area(&with, "Copper top") - 1600.0).abs() < 1.0,
            "pour area {}",
            up_area(&with, "Copper top")
        );
    }

    #[test]
    fn a_closed_board_cutout_is_cut_through_the_board() {
        use crate::model::{BoardGraphic, BoardShapeKind};
        let mut pcb = rect_board();
        let solid = |p: &Pcb| up_area(&assembly_named(p), "Board");
        let whole = solid(&pcb);
        assert!((whole - 4800.0).abs() < 1.0, "the board face {whole}");
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::BoardCutout,
            width: mm(0.1),
            shape: BoardShapeKind::Rect {
                min: [mm(30.0), mm(20.0)],
                max: [mm(40.0), mm(30.0)],
                filled: false,
                r: crate::units::Nm::ZERO,
            },
        });
        let cut = solid(&pcb);
        assert!((whole - cut - 100.0).abs() < 1.0, "a 10 x 10 mm cutout comes out of the board: {cut}");
        // A cutout on another layer is not a cut.
        pcb.graphics.clear();
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.1),
            shape: BoardShapeKind::Rect {
                min: [mm(30.0), mm(20.0)],
                max: [mm(40.0), mm(30.0)],
                filled: false,
                r: crate::units::Nm::ZERO,
            },
        });
        assert!((solid(&pcb) - whole).abs() < 1.0);
    }

    /// An 80 x 60 mm rectangle with square corners, 1.6 mm thick.
    pub fn rect_board() -> Pcb {
        Pcb {
            board_w: mm(80.0),
            board_h: mm(60.0),
            corner: mm(0.0),
            ..Pcb::default()
        }
    }

    #[cfg(test)]
    fn via(x: f64, y: f64, hole: f64) -> Via {
        Via {
            pos: [mm(x), mm(y)],
            dia: mm(hole + 0.6),
            hole: mm(hole),
            net: Default::default(),
            ..Default::default()
        }
    }

    #[cfg(test)]
    /// Quantized position key, so triangle-soup vertices that coincide are the same point.
    fn key(p: [f32; 3]) -> [i64; 3] {
        p.map(|v| (v as f64 * 1e4).round() as i64)
    }

    /// Every directed edge appears once and its reverse appears once: a closed, consistently
    /// oriented surface.
    #[cfg(test)]
    fn is_watertight(m: &Mesh) -> bool {
        let mut count: HashMap<([i64; 3], [i64; 3]), usize> = HashMap::new();
        for t in m.indices.chunks(3) {
            let p: Vec<[i64; 3]> = t.iter().map(|&i| key(m.positions[i as usize])).collect();
            for k in 0..3 {
                *count.entry((p[k], p[(k + 1) % 3])).or_default() += 1;
            }
        }
        count.iter().all(|(&(a, b), &n)| n == 1 && count.get(&(b, a)) == Some(&1))
    }

    #[cfg(test)]
    fn area_of(tris: &[[P2; 3]]) -> f64 {
        tris.iter().map(|t| area2(t).abs() / 2.0).sum()
    }

    #[cfg(test)]
    fn top_face_area(m: &Mesh) -> f64 {
        let mut sum = 0.0;
        for t in m.indices.chunks(3) {
            let p: Vec<[f32; 3]> = t.iter().map(|&i| m.positions[i as usize]).collect();
            if p.iter().all(|q| q[2].abs() < 1e-6) && m.normals[t[0] as usize][2] > 0.99 {
                let a = sub3([p[1][0] as f64, p[1][1] as f64, 0.0], [p[0][0] as f64, p[0][1] as f64, 0.0]);
                let b = sub3([p[2][0] as f64, p[2][1] as f64, 0.0], [p[0][0] as f64, p[0][1] as f64, 0.0]);
                sum += cross3(a, b)[2].abs() / 2.0;
            }
        }
        sum
    }

    #[cfg(test)]
    fn check_normals(m: &Mesh) {
        assert!(
            m.normals.iter().all(|n| (len3(n.map(|v| v as f64)) - 1.0).abs() < 1e-4),
            "normals must be unit length"
        );
        assert_eq!(m.positions.len(), m.normals.len());
    }

    /// Each triangle's geometric normal agrees with its stored normal.
    #[cfg(test)]
    fn check_outward(m: &Mesh) {
        for t in m.indices.chunks(3) {
            let p: Vec<P3> = t.iter().map(|&i| m.positions[i as usize].map(|v| v as f64)).collect();
            let c = cross3(sub3(p[1], p[0]), sub3(p[2], p[0]));
            let n = m.normals[t[0] as usize].map(|v| v as f64);
            assert!(dot3(c, n) >= -1e-9, "triangle faces against its normal");
        }
    }

    #[test]
    fn board_solid_of_a_rectangle_has_the_expected_bounds() {
        let pcb = rect_board();
        let solid = board_solid(&pcb);
        assert_eq!(solid.len(), 1);
        let (lo, hi) = solid[0].bounds();
        assert!((lo[0] - 0.0).abs() < 1e-4 && (hi[0] - 80.0).abs() < 1e-4);
        assert!((lo[1] + 60.0).abs() < 1e-4 && (hi[1] - 0.0).abs() < 1e-4);
        assert!((lo[2] + 1.6).abs() < 1e-3 && (hi[2] - 0.0).abs() < 1e-4);
        assert_eq!(solid[0].color, FR4_COLOR);
        check_normals(&solid[0]);
        check_outward(&solid[0]);
    }

    #[test]
    fn plain_board_is_watertight() {
        assert!(is_watertight(&board_solid(&rect_board())[0]));
    }

    #[test]
    fn board_with_one_hole_is_watertight_and_loses_the_hole_area() {
        let mut pcb = rect_board();
        pcb.vias.push(via(40.0, 30.0, 2.0));
        let m = &board_solid(&pcb)[0];
        assert!(is_watertight(m), "hole walls and faces must close");
        check_outward(m);
        // Radius 1 mm, 32 chords: the hole's polygon area, not the exact circle.
        let poly = 16.0 * (2.0 * PI / 32.0).sin();
        let top = top_face_area(m);
        assert!((top - (4800.0 - poly)).abs() < 1e-3, "top area {top}");
        assert!((top - (4800.0 - PI)).abs() < 0.05, "top area {top} should be near 4800 - pi");
    }

    /// A mechanical hole at (x, y) mm: round, or a slot of overall `slot` mm along x, plated or not.
    #[cfg(test)]
    fn mech(x: f64, y: f64, d: f64, plated: bool, slot: Option<f64>) -> crate::model::BoardHole {
        crate::model::BoardHole {
            shape: slot.map_or(crate::model::HoleShape::Round, |l| crate::model::HoleShape::Slot {
                length: mm(l),
                rot_deg: 0.0,
            }),
            fab: crate::model::HoleFab { plated, ..Default::default() },
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [mm(x), mm(y)],
            diameter: mm(d),
        }
    }

    #[test]
    fn mechanical_slot_cuts_the_board_as_a_stadium() {
        let mut pcb = rect_board();
        pcb.holes.push(mech(40.0, 30.0, 2.0, false, Some(6.0)));
        let m = &board_solid(&pcb)[0];
        assert!(is_watertight(m), "slot walls and faces must close");
        // Centre line 4 mm (6 - 2) plus a 2 mm wide round end: 2 x 4 + pi, about 11.1 mm2, with the chords of the caps.
        let top = top_face_area(m);
        assert!((4800.0 - top - (8.0 + PI)).abs() < 0.2, "slot area {}", 4800.0 - top);
    }

    #[cfg(test)]
    /// The "Via barrels" mesh of the board (where the plated holes' barrels go), if any.
    fn barrels(pcb: &Pcb) -> Option<Mesh> {
        assembly_named(pcb).into_iter().find(|n| n.name == "Via barrels").map(|n| n.mesh)
    }

    #[test]
    fn plated_mechanical_hole_has_a_barrel_and_a_plain_one_does_not() {
        let plated = Pcb {
            holes: vec![mech(40.0, 30.0, 2.0, true, None)],
            ..rect_board()
        };
        let m = barrels(&plated).expect("a plated hole has a barrel");
        let zs: Vec<f32> = m.positions.iter().map(|p| p[2]).collect();
        let (lo, hi) = (zs.iter().cloned().fold(f32::MAX, f32::min), zs.iter().cloned().fold(f32::MIN, f32::max));
        assert!(hi - lo > 0.5, "the barrel runs through the board, {lo}..{hi}");
        assert!(barrels(&Pcb {
            holes: vec![mech(40.0, 30.0, 2.0, false, None)],
            ..rect_board()
        })
        .is_none());
        // A plated slot gets a barrel too.
        assert!(barrels(&Pcb {
            holes: vec![mech(40.0, 30.0, 2.0, true, Some(6.0))],
            ..rect_board()
        })
        .is_some());
    }

    #[test]
    fn several_holes_and_a_concave_outline_are_watertight() {
        let mut pcb = rect_board();
        pcb.set_outline(vec![
            [mm(0.0), mm(0.0)],
            [mm(80.0), mm(0.0)],
            [mm(80.0), mm(30.0)],
            [mm(40.0), mm(30.0)],
            [mm(40.0), mm(60.0)],
            [mm(0.0), mm(60.0)],
        ])
        .unwrap();
        pcb.vias.push(via(10.0, 10.0, 1.0));
        pcb.vias.push(via(20.0, 50.0, 1.0));
        pcb.vias.push(via(60.0, 10.0, 1.0));
        pcb.vias.push(via(30.0, 40.0, 2.0));
        let m = &board_solid(&pcb)[0];
        assert!(is_watertight(m));
        check_outward(m);
    }

    #[test]
    fn hole_outside_the_board_is_left_out() {
        let mut pcb = rect_board();
        pcb.vias.push(via(0.2, 30.0, 2.0));
        let with = board_solid(&pcb)[0].triangle_count();
        let without = board_solid(&rect_board())[0].triangle_count();
        assert_eq!(with, without);
    }

    #[test]
    fn triangulation_with_holes_covers_the_area() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]];
        let tris = triangulate_with_holes(&outer, &[hole]);
        assert!((area_of(&tris) - 96.0).abs() < 1e-9);
        assert!(tris.iter().all(|t| orient(t[0], t[1], t[2]) > 0.0), "counter-clockwise");
        // L shape with two holes.
        let l = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]];
        let h1 = vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]];
        let h2 = vec![[1.0, 6.0], [3.0, 6.0], [3.0, 8.0], [1.0, 8.0]];
        let tris = triangulate_with_holes(&l, &[h1, h2]);
        assert!((area_of(&tris) - (64.0 - 1.0 - 4.0)).abs() < 1e-9);
    }

    /// A board-sized outline with 400 drilled holes (12 800 hole points) goes through the cell grid: the
    /// triangles still add up to the outline minus the holes, none lies in a hole, and it is fast.
    #[test]
    fn many_holes_are_triangulated_in_cells() {
        let outer = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 80.0], [60.0, 80.0], [60.0, 60.0], [0.0, 60.0]];
        let mut holes = vec![];
        for i in 0..20 {
            for j in 0..20 {
                let c = [2.0 + i as f64 * 4.9, 1.5 + j as f64 * 2.9];
                holes.push(circle(c, 0.6, 32));
            }
        }
        let t = std::time::Instant::now();
        check_triangulation(&outer, &holes);
        assert!(t.elapsed().as_secs_f64() < 2.0, "took {:?}", t.elapsed());
    }

    /// A stadium of width `w` and overall length `len`, centred at `c`, along y (closed ring).
    #[cfg(test)]
    fn stadium_y(c: P2, w: f64, len: f64) -> Vec<P2> {
        let (r, half, n) = (w / 2.0, (len - w) / 2.0, 16usize);
        let mut ring = vec![];
        for i in 0..=n {
            let t = PI * i as f64 / n as f64;
            ring.push([c[0] + r * t.cos(), c[1] + half + r * t.sin()]);
        }
        for i in 0..=n {
            let t = PI + PI * i as f64 / n as f64;
            ring.push([c[0] + r * t.cos(), c[1] - half + r * t.sin()]);
        }
        ring
    }

    /// The two triangulation checks: the areas add up to outline minus holes, and no triangle centre
    /// lies inside a hole.
    #[cfg(test)]
    fn check_triangulation(outer: &[P2], holes: &[Vec<P2>]) {
        let tris = triangulate_with_holes(outer, holes);
        let hole_area: f64 = holes.iter().map(|h| area2(h).abs() / 2.0).sum();
        let want = area2(outer).abs() / 2.0 - hole_area;
        let got = area_of(&tris);
        assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "area {got} != outline minus holes {want}");
        for t in &tris {
            let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0];
            assert!(!holes.iter().any(|h| point_in_ring(h, c)), "triangle centred at {c:?} lies in a hole");
        }
    }

    #[test]
    fn usb_c_style_board_with_many_holes_is_triangulated_around_every_hole() {
        let outer = vec![[0.0, -20.0], [60.0, -20.0], [60.0, -60.0], [0.0, -60.0]];
        let mut holes: Vec<Vec<P2>> = vec![];
        holes.push(circle([30.0, -28.0], 0.15, HOLE_SEG));
        holes.push(circle([30.0, -33.0], 0.15, HOLE_SEG));
        for x in [28.8, 30.0, 31.2] {
            for y in [-38.8, -40.0, -41.2] {
                holes.push(circle([x, y], 0.15, HOLE_SEG));
            }
        }
        for c in [[4.0, -24.0], [56.0, -24.0], [56.0, -56.0], [4.0, -56.0]] {
            holes.push(circle(c, 1.6, HOLE_SEG));
        }
        holes.push(circle([32.89, -25.25], 0.325, HOLE_SEG));
        holes.push(circle([27.11, -25.25], 0.325, HOLE_SEG));
        for (c, len) in [([34.32, -25.75], 1.7), ([34.32, -21.57], 1.4), ([25.68, -25.75], 1.7), ([25.68, -21.57], 1.4)] {
            holes.push(stadium_y(c, 0.6, len));
        }
        assert_eq!(holes.len(), 21);
        check_triangulation(&outer, &holes);
    }

    #[test]
    fn random_circles_in_a_rectangle_are_triangulated_around_every_hole() {
        // Fixed-seed LCG (Knuth's MMIX constants): the same runs every time.
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let outer = vec![[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]];
        for _run in 0..50 {
            let want = 10 + (next() * 31.0) as usize;
            let mut circles: Vec<(P2, f64)> = vec![];
            let mut attempts = 0;
            while circles.len() < want && attempts < 20_000 {
                attempts += 1;
                let r = 0.4 + next() * 2.6;
                let c = [r + next() * (60.0 - 2.0 * r), r + next() * (40.0 - 2.0 * r)];
                if circles.iter().all(|&(d, e)| dist2(c, d) > r + e + 0.1) {
                    circles.push((c, r));
                }
            }
            assert!(circles.len() >= 10);
            let holes: Vec<Vec<P2>> = circles.iter().map(|&(c, r)| circle(c, r, 24)).collect();
            check_triangulation(&outer, &holes);
        }
    }

    #[test]
    fn box_body_has_twelve_triangles_and_its_bounds() {
        let body = Body3d {
            kind: BodyKind::Box,
            offset: [mm(1.0), mm(0.0)],
            size: [mm(4.0), mm(2.0)],
            height: mm(1.0),
            standoff: mm(0.5),
            color: [10, 20, 30],
            alpha: 200,
        };
        let m = body_mesh(&body);
        assert_eq!(m.triangle_count(), 12);
        assert_eq!(m.color, [10, 20, 30, 200]);
        let (lo, hi) = m.bounds();
        assert!((lo[0] + 1.0).abs() < 1e-6 && (hi[0] - 3.0).abs() < 1e-6);
        assert!((lo[1] + 1.0).abs() < 1e-6 && (hi[1] - 1.0).abs() < 1e-6);
        assert!((lo[2] - 0.5).abs() < 1e-6 && (hi[2] - 1.5).abs() < 1e-6);
        check_normals(&m);
        check_outward(&m);
        assert!(is_watertight(&m));
    }

    #[test]
    fn cylinder_sphere_and_extruded_bodies_are_closed() {
        let base = |kind: BodyKind| Body3d {
            kind,
            offset: [mm(0.0), mm(0.0)],
            size: [mm(2.0), mm(2.0)],
            height: mm(1.0),
            standoff: mm(0.0),
            color: [1, 2, 3],
            alpha: 255,
        };
        let cyl = body_mesh(&base(BodyKind::Cylinder));
        assert!(is_watertight(&cyl));
        check_outward(&cyl);
        let sph = body_mesh(&base(BodyKind::Sphere));
        check_normals(&sph);
        let (lo, hi) = sph.bounds();
        assert!((hi[2] - lo[2] - 2.0).abs() < 1e-3, "sphere diameter");
        let tri = vec![[mm(-1.0), mm(-1.0)], [mm(1.0), mm(-1.0)], [mm(0.0), mm(1.0)]];
        let ext = body_mesh(&base(BodyKind::Extruded(tri)));
        assert!(is_watertight(&ext));
        check_outward(&ext);
    }

    pub fn one_body_footprint(bottom: bool, rot: f32, pos: [f64; 2]) -> (Pcb, Footprint) {
        let body = Body3d {
            kind: BodyKind::Box,
            offset: [mm(0.0), mm(0.0)],
            size: [mm(4.0), mm(1.0)],
            height: mm(1.0),
            standoff: mm(0.0),
            color: [200, 0, 0],
            alpha: 255,
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "TEST".into(),
            description: String::new(),
            prefix: "U".into(),
            pads: vec![],
            graphics: vec![],
            courtyard: [[mm(-3.0), mm(-3.0)], [mm(3.0), mm(3.0)]],
            npth: vec![],
            bodies: vec![body],
            show_designator: true,
            ..Default::default()
        };
        let mut pcb = rect_board();
        pcb.fp_defs.insert("TEST".into(), def);
        let fp = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "TEST".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [mm(pos[0]), mm(pos[1])],
            rot_deg: rot,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        pcb.footprints.push(fp.clone());
        (pcb, fp)
    }

    pub fn bbox_of(lines: &[Vec<[f64; 2]>]) -> [f64; 4] {
        let pts: Vec<[f64; 2]> = lines.iter().flatten().copied().collect();
        let xs = pts.iter().map(|p| p[0]);
        let ys = pts.iter().map(|p| p[1]);
        [
            xs.clone().fold(f64::MAX, f64::min),
            xs.fold(f64::MIN, f64::max),
            ys.clone().fold(f64::MAX, f64::min),
            ys.fold(f64::MIN, f64::max),
        ]
    }

    /// Box [x0, y0, x1, y1] of the 3D silk (`Silk top` or `Silk bottom`) of `pcb`, in board mm (3D y flipped back).
    pub fn silk_box_board(pcb: &Pcb, name: &str) -> Option<[f64; 4]> {
        let th = thickness(pcb);
        let (lo, hi) = layers_for(pcb, &[], th).named().into_iter().find(|(n, _)| n == name)?.1.bounds();
        Some([lo[0] as f64, -(hi[1] as f64), hi[0] as f64, -(lo[1] as f64)])
    }

    #[test]
    fn the_3d_designator_is_the_shared_plate_placement() {
        // Offset, part turned 90, designator turned 45, bottom side: the 3D strokes are the shared strokes, lifted to
        // the 3D plane (y flipped), so their box matches the one the Gerber silk and the plate give (0.01 mm).
        let (mut pcb, _) = one_body_footprint(true, 90.0, [10.0, 10.0]);
        pcb.footprints[0].designator_offset = Some([mm(1.0), mm(0.5)]);
        pcb.footprints[0].designator_rot = 45.0;
        let fp = pcb.footprints[0].clone();
        let def = pcb.def_of(&fp).expect("def").clone();
        let plate = crate::pcb_geom::text_style::designator_plate(&fp, &def).expect("plate");
        let shared = crate::pcb_geom::text_style::designator_strokes_mm(&plate);
        let d3 = designator_strokes_3d(&fp, &def).expect("3D strokes");
        let (a, b) = (bbox_of(&shared), bbox_of(&d3));
        // 3D y is board y flipped: [x0, x1, y0, y1] of the board becomes [x0, x1, -y1, -y0].
        let flipped = [a[0], a[1], -a[3], -a[2]];
        for k in 0..4 {
            assert!((flipped[k] - b[k]).abs() < 0.01, "box {flipped:?} vs 3D {b:?}");
        }
        assert_eq!(shared.len(), d3.len());
        // The anchor: 1 mm right and 0.5 mm down in the part's frame, mirrored for the bottom, then turned 90.
        assert!((plate.at.x - 9.5).abs() < 1e-4 && (plate.at.y - 9.0).abs() < 1e-4, "anchor {:?}", plate.at);
        assert_eq!(plate.rot_deg, 45.0);
        // A hidden designator has no strokes.
        pcb.footprints[0].designator.clear();
        assert!(designator_strokes_3d(&pcb.footprints[0], &def).is_none());
    }

    #[test]
    fn rotated_footprint_body_is_turned_about_its_origin() {
        let (pcb, fp) = one_body_footprint(false, 90.0, [10.0, 10.0]);
        let ms = footprint_meshes(&pcb, &fp);
        assert_eq!(ms.len(), 1);
        let m = &ms[0];
        let (lo, hi) = m.bounds();
        // 4 mm along x becomes 4 mm along board y; board y maps to -y in 3D.
        assert!((lo[0] - 9.5).abs() < 1e-4 && (hi[0] - 10.5).abs() < 1e-4, "x {lo:?} {hi:?}");
        assert!((lo[1] + 12.0).abs() < 1e-4 && (hi[1] + 8.0).abs() < 1e-4, "y {lo:?} {hi:?}");
        check_normals(m);
        check_outward(m);
    }

    #[test]
    fn unrotated_top_body_sits_on_the_board() {
        let (pcb, fp) = one_body_footprint(false, 0.0, [10.0, 10.0]);
        let m = &footprint_meshes(&pcb, &fp)[0];
        let (lo, hi) = m.bounds();
        assert!((lo[0] - 8.0).abs() < 1e-4 && (hi[0] - 12.0).abs() < 1e-4);
        assert!((lo[1] + 10.5).abs() < 1e-4 && (hi[1] + 9.5).abs() < 1e-4);
        assert!((lo[2] - 0.0).abs() < 1e-6 && (hi[2] - 1.0).abs() < 1e-6);
        check_outward(m);
    }

    #[test]
    fn bottom_footprint_body_is_below_the_board() {
        let (pcb, fp) = one_body_footprint(true, 0.0, [10.0, 10.0]);
        let m = &footprint_meshes(&pcb, &fp)[0];
        let (lo, hi) = m.bounds();
        let th = 1.6;
        assert!((lo[2] + th + 1.0).abs() < 1e-4 && (hi[2] + th).abs() < 1e-4, "z {lo:?} {hi:?}");
        check_normals(m);
        check_outward(m);
        assert!(is_watertight(m));
    }

    #[test]
    fn assembly_of_the_demo_board_builds_and_has_unit_normals() {
        let pcb = demo_pcb();
        let parts = assembly_named(&pcb);
        assert!(parts.len() > 3);
        assert_eq!(parts[0].kind, "board");
        for p in &parts {
            assert!(p.mesh.triangle_count() > 0, "{} is empty", p.name);
            check_normals(&p.mesh);
        }
        let board = &parts[0].mesh;
        assert!((board.bounds().1[2]).abs() < 1e-4, "board top at z = 0");
    }

    #[test]
    fn bottom_side_footprint_bodies_hang_below_on_the_demo_board() {
        let pcb = demo_pcb();
        for fp in pcb.footprints.iter().filter(|f| f.bottom) {
            for m in footprint_meshes(&pcb, fp) {
                assert!(m.bounds().1[2] <= -pcb.stackup.total_thickness().mm() + 1e-3);
            }
        }
    }

    #[test]
    fn solder_mask_is_a_green_slab_with_openings_for_vias() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(10.0),
            board_h: Nm::from_mm(10.0),
            ..Pcb::default()
        };
        let mask_top = |p: &Pcb| assembly_named(p).into_iter().find(|n| n.name == "Mask top").expect("mask top");
        let plain = mask_top(&pcb);
        assert_eq!(plain.kind, "mask");
        assert_eq!(plain.mesh.color, MASK_COLOR);
        // An untented via has an opening: the mask face gets a hole and more triangles.
        pcb.vias.push(Via {
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            ..Default::default()
        });
        let open = mask_top(&pcb);
        assert!(open.mesh.triangle_count() > plain.mesh.triangle_count());
        // Tented on top: no opening, so the face is the plain board face again.
        pcb.vias[0].tented = [true, false];
        assert_eq!(mask_top(&pcb).mesh.triangle_count(), plain.mesh.triangle_count());
        // The mask lies on the copper: its slab goes from the top face up to MASK_HI.
        assert!(plain.mesh.bounds().1[2] <= MASK_HI as f32 + 1e-4);
    }
}

#[cfg(test)]
mod hdi_tests {
    use super::*;
    use crate::model::{BackDrill, Stackup, Via};

    fn board_with(v: Via) -> Pcb {
        Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            stackup: Stackup::with_copper_layers(4),
            vias: vec![v],
            ..Pcb::default()
        }
    }

    fn via_at(from: Layer, to: Layer) -> Via {
        Via {
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            from,
            to,
            ..Default::default()
        }
    }

    fn barrel(pcb: &Pcb) -> Option<Mesh> {
        assembly_named(pcb).into_iter().find(|n| n.name == "Via barrels").map(|n| n.mesh)
    }

    /// Lowest and highest z of a mesh.
    fn z_range(m: &Mesh) -> (f32, f32) {
        m.positions.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[2]), hi.max(p[2])))
    }

    #[test]
    fn through_via_is_a_board_hole_and_has_no_barrel() {
        assert!(barrel(&board_with(via_at(Layer::Top, Layer::Bottom))).is_none());
    }

    #[test]
    fn buried_via_barrel_spans_only_its_own_depth() {
        let pcb = board_with(via_at(Layer::Mid(1), Layer::Mid(2)));
        let m = barrel(&pcb).expect("buried via barrel");
        let (lo, hi) = z_range(&m);
        let th = thickness(&pcb) as f32;
        // Below the top copper and the first dielectric, and above the bottom copper.
        assert!(hi < -0.1 && lo > -th + 0.1, "lo {lo} hi {hi} thickness {th}");
    }

    #[test]
    fn backdrill_shortens_the_barrel_from_its_side() {
        let plain = via_at(Layer::Top, Layer::Mid(2));
        let mut backed = plain.clone();
        backed.backdrill = Some(BackDrill {
            from_top: true,
            keep_layer: Layer::Mid(1),
            dia: Nm::from_mm(0.8),
        });
        let (_, hi_plain) = z_range(&barrel(&board_with(plain)).expect("barrel"));
        let (lo_b, hi_b) = z_range(&barrel(&board_with(backed)).expect("shorter barrel"));
        // The stub from the top is gone: the barrel starts at the top of Mid1, lower than the top copper.
        assert!(hi_b < hi_plain - 0.05, "plain {hi_plain} backdrilled {hi_b}");
        assert!(lo_b < hi_b);
    }

    #[test]
    fn backdrill_that_removes_the_whole_span_leaves_no_barrel() {
        let mut v = via_at(Layer::Mid(1), Layer::Mid(2));
        v.backdrill = Some(BackDrill {
            from_top: true,
            keep_layer: Layer::Mid(2),
            dia: Nm::from_mm(0.8),
        });
        assert!(barrel(&board_with(v)).is_none());
    }

    /// A mechanical hole goes through the solder mask: the mask loses a disc of the hole's size (it used to cover it).
    #[test]
    fn a_mechanical_hole_opens_the_mask() {
        let area = |pcb: &Pcb| {
            let mut b = MeshB::new(MASK_COLOR);
            mask_slab(&mut b, pcb, false, 0.0, MASK_HI);
            let m = b.finish();
            m.indices
                .chunks(3)
                .map(|t| {
                    let p = [m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]];
                    if p.iter().any(|v| (v[2] - MASK_HI as f32).abs() > 1e-6) {
                        return 0.0;
                    }
                    ((p[1][0] - p[0][0]) as f64 * (p[2][1] - p[0][1]) as f64 - (p[2][0] - p[0][0]) as f64 * (p[1][1] - p[0][1]) as f64).abs() / 2.0
                })
                .sum::<f64>()
        };
        let mut pcb = crate::model::demo_pcb();
        pcb.holes.clear();
        let before = area(&pcb);
        let pos = [Nm::from_mm(3.0), Nm::from_mm(3.0)];
        pcb.holes.push(crate::model::BoardHole {
            shape: crate::model::HoleShape::Round,
            fab: Default::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos,
            diameter: Nm::from_mm(2.0),
        });
        let lost = before - area(&pcb);
        assert!((lost - std::f64::consts::PI).abs() < 0.05, "mask lost {lost} mm2, a 2 mm disc is pi");
    }

    /// The top solder mask face of the demo board covers the board minus the mask openings and bare holes: its
    /// triangles add up to that area (within 0.1 %), none overlap, and every edge is shared by at
    /// most two of them (so no crack or doubled face is left in the mesh).
    #[test]
    fn mask_top_face_is_board_minus_openings() {
        let pcb = crate::model::demo_pcb();
        let mut b = MeshB::new(MASK_COLOR);
        mask_slab(&mut b, &pcb, false, 0.0, MASK_HI);
        let m = b.finish();
        let top_z = MASK_HI as f32;
        let mut area = 0.0;
        let mut signed = 0.0;
        let mut edges: std::collections::HashMap<((i64, i64), (i64, i64)), usize> = Default::default();
        let q = |p: [f32; 3]| ((p[0] as f64 * 1e6).round() as i64, (p[1] as f64 * 1e6).round() as i64);
        for t in m.indices.chunks(3) {
            let p = [m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]];
            if p.iter().any(|v| (v[2] - top_z).abs() > 1e-6) {
                continue;
            }
            let (a, b2, c) = (p[0], p[1], p[2]);
            let s = ((b2[0] - a[0]) as f64 * (c[1] - a[1]) as f64 - (c[0] - a[0]) as f64 * (b2[1] - a[1]) as f64) / 2.0;
            // Normals point up on the top face: the triangle is counter-clockwise seen from +z.
            assert!(s > 0.0, "top triangle not counter-clockwise");
            signed += s;
            area += s.abs();
            for k in 0..3 {
                let (u, v) = (q(p[k]), q(p[(k + 1) % 3]));
                let key = if u < v { (u, v) } else { (v, u) };
                *edges.entry(key).or_default() += 1;
            }
        }
        let board = geom2d::board_shape(&pcb);
        let mut all: geom2d::Shape = maskpaste::mask_openings(&pcb, false).into_iter().flat_map(|(_, s)| s).collect();
        all.extend(bare_hole_shapes(&pcb));
        let open = geom2d::intersection(&geom2d::union(&all, &vec![]), &board);
        let expected = geom2d::area_mm2(&board) - geom2d::area_mm2(&open);
        assert!(expected > 4000.0, "demo board area {expected}");
        assert!((area - expected).abs() <= expected * 1e-3, "top area {area} vs board - openings {expected}");
        assert!((signed - area).abs() < 1e-6, "overlapping triangles: signed {signed} abs {area}");
        assert!(edges.values().all(|&n| n <= 2), "an edge shared by more than two triangles");
    }
}

#[cfg(test)]
mod extrude_line_tests {
    use super::*;

    /// A 2-segment 1 mm line (corner at (10, 0)) reaches 0.5 mm past each end along the end segment's direction,
    /// and every vertex of the mesh lies within 0.5 mm of the polyline (round ends and joints, no overshoot).
    #[test]
    fn line_ends_are_round_half_width_beyond_the_end_points() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let mut b = MeshB::new([255, 255, 255, 255]);
        extrude_line(&mut b, &pts, 1.0, false, 0.0, 0.1);
        let xy: Vec<[f64; 2]> = b.pos.iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
        // The start point's cap: 0.5 mm before (0, 0) along -x (the first segment runs along +x).
        let min_x = xy.iter().map(|q| q[0]).fold(f64::MAX, f64::min);
        assert!((min_x + 0.5).abs() < 1e-3, "start cap reaches {min_x}");
        // The end point's cap: 0.5 mm past (10, 10) along +y (the last segment runs along +y).
        let max_y = xy.iter().map(|q| q[1]).fold(f64::MIN, f64::max);
        assert!((max_y - 10.5).abs() < 1e-3, "end cap reaches {max_y}");
        for q in &xy {
            let d = dist_to_polyline(*q, &pts);
            assert!(d <= 0.5 + 1e-3, "{q:?} is {d} from the line");
        }
    }

    fn dist_to_polyline(q: [f64; 2], pts: &[[f64; 2]]) -> f64 {
        pts.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (q[0] - a[0] - t * dx).hypot(q[1] - a[1] - t * dy)
            })
            .fold(f64::MAX, f64::min)
    }
}

#[cfg(test)]
mod drill_cover_tests {
    use super::*;
    use crate::model::{BoardHole, Footprint, FootprintDef, HoleShape, NetId, PadDef, PadLayers, PadShape, Pcb, Region, Track, Via};

    pub fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// A 20 x 20 mm board, no cutout.
    fn board() -> Pcb {
        let outline = Some(vec![[Nm::ZERO, Nm::ZERO], [mm(20.0), Nm::ZERO], [mm(20.0), mm(20.0)], [Nm::ZERO, mm(20.0)]]);
        Pcb { outline, ..Default::default() }
    }

    /// The usbc fixture footprint with its pads and NPTH replaced by `pads` and `npth`.
    fn def_with(pads: Vec<PadDef>, npth: Vec<(Pt, Nm)>) -> FootprintDef {
        let mut def: FootprintDef = serde_json::from_str(include_str!("../../tests/fixtures/usbc_16p_footprint.json")).unwrap();
        def.pads = pads;
        def.npth = npth;
        def
    }

    fn place(pcb: &mut Pcb, def: FootprintDef, at: [f64; 2], rot: f32) {
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: pcb.footprints.len() as u64 + 1,
            footprint: "T".into(),
            designator: "J1".into(),
            comment: String::new(),
            pos: [mm(at[0]), mm(at[1])],
            rot_deg: rot,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    fn round_pad(hole: f64, dia: f64) -> PadDef {
        PadDef {
            number: "1".into(),
            pos: [Nm::ZERO, Nm::ZERO],
            size: [mm(dia), mm(dia)],
            shape: PadShape::Round,
            hole: mm(hole),
            layers: PadLayers::Through,
            ..Default::default()
        }
    }

    /// Every mesh the 3D view draws for the board (not the component bodies), as (name, mesh).
    fn board_meshes(pcb: &Pcb) -> Vec<(String, Mesh)> {
        assembly_named(pcb).into_iter().filter(|n| n.kind != "body").map(|n| (n.name, n.mesh)).collect()
    }

    /// Horizontal triangles (all three corners at one z) whose centroid lies inside a drill: each one is a face
    /// that closes a hole. Returns (mesh name, centroid, z) for each.
    fn faces_over_drills(pcb: &Pcb) -> Vec<(String, [f64; 2], f32)> {
        let outline = outline_3d(pcb);
        let drills = collect_drills(pcb, &outline);
        let mut out = vec![];
        for (name, m) in board_meshes(pcb) {
            for t in m.indices.chunks(3) {
                let p: Vec<[f32; 3]> = t.iter().map(|&i| m.positions[i as usize]).collect();
                if p[0][2] != p[1][2] || p[1][2] != p[2][2] {
                    continue;
                }
                let c = [(p[0][0] + p[1][0] + p[2][0]) as f64 / 3.0, (p[0][1] + p[1][1] + p[2][1]) as f64 / 3.0];
                if drills.iter().any(|d| point_in_ring(&d.ring, c)) {
                    out.push((name.clone(), c, p[0][2]));
                }
            }
        }
        out
    }

    fn assert_open(pcb: &Pcb, what: &str) {
        let bad = faces_over_drills(pcb);
        assert!(bad.is_empty(), "{what}: {} horizontal faces close a drill, first {:?}", bad.len(), bad.first());
    }

    #[test]
    fn round_tht_pad_hole_is_open_in_every_layer() {
        let mut pcb = board();
        place(&mut pcb, def_with(vec![round_pad(1.0, 2.0)], vec![]), [10.0, 10.0], 0.0);
        assert_eq!(collect_drills(&pcb, &outline_3d(&pcb)).len(), 1);
        assert_open(&pcb, "round THT pad");
    }

    #[test]
    fn usbc_slot_pad_is_open_in_every_layer() {
        let mut pcb = board();
        let pad = PadDef {
            number: "S".into(),
            pos: [mm(-4.32), Nm::ZERO],
            size: [mm(2.1), mm(1.0)],
            shape: PadShape::Rect,
            hole: mm(0.6),
            slot: mm(1.7),
            hole_rot_deg: 0.0,
            rot_deg: 90.0,
            layers: PadLayers::Through,
            ..Default::default()
        };
        let pad = PadDef { rot_deg: 90.0, ..pad };
        place(&mut pcb, def_with(vec![pad], vec![]), [10.0, 10.0], 0.0);
        assert_eq!(collect_drills(&pcb, &outline_3d(&pcb)).len(), 1);
        assert_open(&pcb, "slotted pad");
    }

    #[test]
    fn through_via_is_open_in_every_layer() {
        let mut pcb = board();
        pcb.vias.push(Via {
            pos: [mm(10.0), mm(10.0)],
            dia: mm(0.6),
            hole: mm(0.3),
            ..Default::default()
        });
        assert_open(&pcb, "through via");
    }

    #[test]
    fn track_ending_on_a_via_leaves_the_hole_open() {
        // A 0.2 mm track ends on a via: its joint disc (r 0.1) is smaller than the hole (r 0.15), so the joint
        // used to close the hole.
        let mut pcb = board();
        pcb.vias.push(Via {
            pos: [mm(10.0), mm(10.0)],
            dia: mm(0.6),
            hole: mm(0.3),
            ..Default::default()
        });
        pcb.tracks.push(Track {
            layer: Layer::Top,
            width: mm(0.2),
            points: vec![[mm(5.0), mm(10.0)], [mm(10.0), mm(10.0)]],
            net: NetId::NONE,
            locked: false,
        });
        assert_open(&pcb, "track on a via");
    }

    #[test]
    fn track_crossing_a_hole_cuts_the_track() {
        // A 0.5 mm track runs over a 1 mm hole: the track's slab has the hole in it.
        let mut pcb = board();
        pcb.holes.push(mech(10.0, 5.0, 1.0, false, None));
        pcb.tracks.push(Track {
            layer: Layer::Top,
            width: mm(0.5),
            points: vec![[mm(5.0), mm(5.0)], [mm(15.0), mm(5.0)]],
            net: NetId::NONE,
            locked: false,
        });
        assert_open(&pcb, "track over a hole");
    }

    #[test]
    fn copper_region_edge_through_a_hole_is_cut_by_it() {
        // A hole across the edge of a copper region: the part of the hole on the copper is open.
        let mut pcb = board();
        pcb.holes.push(mech(12.0, 8.0, 1.0, false, None));
        let corner = |x: f64, y: f64| [mm(x), mm(y)];
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![corner(5.0, 5.0), corner(12.0, 5.0), corner(12.0, 12.0), corner(5.0, 12.0)],
            cutouts: vec![],
            generated: None,
        });
        assert_open(&pcb, "region edge through a hole");
    }

    /// A mechanical hole at (x, y) mm: round, or a slot of overall `slot` mm along x.
    fn mech(x: f64, y: f64, d: f64, plated: bool, slot: Option<f64>) -> BoardHole {
        BoardHole {
            shape: slot.map_or(HoleShape::Round, |l| HoleShape::Slot { length: mm(l), rot_deg: 0.0 }),
            fab: crate::model::HoleFab { plated, ..Default::default() },
            net: NetId::NONE,
            locked: false,
            pos: [mm(x), mm(y)],
            diameter: mm(d),
        }
    }

    #[test]
    fn npth_is_open_in_every_layer() {
        let mut pcb = board();
        place(&mut pcb, def_with(vec![], vec![([Nm::ZERO, Nm::ZERO], mm(1.5))]), [10.0, 10.0], 0.0);
        assert_eq!(collect_drills(&pcb, &outline_3d(&pcb)).len(), 1);
        assert_open(&pcb, "NPTH");
    }

    #[test]
    fn mechanical_holes_round_and_slot_are_open_in_every_layer() {
        let mut pcb = board();
        pcb.holes.push(BoardHole {
            shape: HoleShape::Round,
            fab: Default::default(),
            net: NetId::NONE,
            locked: false,
            pos: [mm(5.0), mm(5.0)],
            diameter: mm(1.0),
        });
        pcb.holes.push(BoardHole {
            shape: HoleShape::Slot { length: mm(6.0), rot_deg: 0.0 },
            fab: Default::default(),
            net: NetId::NONE,
            locked: false,
            pos: [mm(12.0), mm(15.0)],
            diameter: mm(2.0),
        });
        assert_open(&pcb, "mechanical holes");
    }
}
