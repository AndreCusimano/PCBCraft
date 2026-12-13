//! Pad shapes per layer: the one source of pad copper, mask, paste and drill geometry
//! for the 2D view, the Gerber writer, DRC (through `geom2d::item_shape`) and the 3D copper.
//!
//! Frames: a pad's `pos`, `shape`/`size` and `custom` points are in the footprint's own frame
//! (component side up). The pad's `rot_deg` turns its outline about the pad centre first; then
//! `geom2d::place` mirrors a bottom footprint, turns it by the footprint rotation and moves it.
//!
//! Pad stacks (through pads only): `shape`/`size`/`custom` describe the copper on the component
//! side of the definition, `stack.bottom` the copper on the other outer side and `stack.inner` the
//! inner copper (`Layer::Mid`). A board layer reaches these positions through the footprint side:
//! a bottom footprint shows its component side on the board bottom.

use crate::board::geom2d::{self, Shape, V};
use crate::model::{Footprint, Layer, NetId, PadDef, PadLayers, PadMask, PadShape, Pcb};
use crate::units::{Nm, Pt};

const NO_CUSTOM: &[Pt] = &[];

/// Copper position of a pad outline in the footprint frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pos {
    /// Component side of the definition.
    Top,
    /// The other outer side.
    Bottom,
    /// Inner copper.
    Inner,
}

/// The footprint-frame position a board layer shows.
fn pos_of(fp: &Footprint, layer: Layer) -> Pos {
    let top_side = matches!(layer, Layer::Top | Layer::TopSolder | Layer::TopPaste);
    match layer {
        Layer::Mid(_) => Pos::Inner,
        _ if top_side != fp.bottom => Pos::Top,
        _ => Pos::Bottom,
    }
}

/// Shape, size and custom outline a pad has at `pos`. Inner and bottom copper of a through pad
/// use the stack entry when there is one; everything else uses the pad's own outline.
fn outline_at(pad: &PadDef, through: bool, pos: Pos) -> (PadShape, [Nm; 2], &[Pt]) {
    match (through, pos, pad.stack) {
        (true, Pos::Bottom, Some(s)) => (s.bottom.0, s.bottom.1, NO_CUSTOM),
        (true, Pos::Inner, Some(s)) => (s.inner.0, s.inner.1, NO_CUSTOM),
        _ => (pad.shape, pad.size, &pad.custom),
    }
}

/// Outline of a pad outline in board coordinates. Round pads are circles as wide as their first
/// size; a `Custom` outline (or any non-empty `custom` list) replaces the shape, turned with the pad.
/// A `Rect` or custom outline is rounded at every corner by the pad's `corner_radius`
/// (`geom2d::fillet_polygon`). `grow` (nm) is added to every side, as a mask or paste expansion:
/// a sharp rectangle stays sharp (the Gerber aperture is a sharp rectangle); a rounded one keeps its
/// radius grown by `grow`. A slot keeps its ends as half the short side, grown by `grow`.
fn ring(fp: &Footprint, pad: &PadDef, shape: PadShape, size: [Nm; 2], custom: &[Pt], grow: Nm) -> Vec<V> {
    let centre = geom2d::v(pad.pos);
    let place_local = |local: Vec<V>| -> Vec<V> {
        local
            .into_iter()
            .map(|q| {
                let t = geom2d::rot(q, pad.rot_deg);
                geom2d::place(fp, [centre[0] + t[0], centre[1] + t[1]])
            })
            .collect()
    };
    let g = grow.0 as f64;
    let radius = if pad.corner_radius.0 > 0 { pad.corner_radius.0 as f64 + g } else { 0.0 };
    if !custom.is_empty() {
        let pts: Vec<V> = custom.iter().map(|q| geom2d::v(*q)).collect();
        return place_local(geom2d::fillet_polygon(&pts, radius));
    }
    let w = size[0].0 as f64 / 2.0 + g;
    let h = size[1].0 as f64 / 2.0 + g;
    if w <= 0.0 || h <= 0.0 {
        return vec![];
    }
    match shape {
        PadShape::Round => geom2d::circle(geom2d::place(fp, centre), w),
        PadShape::Slot => place_local(geom2d::rounded_rect(w, h, size[0].0.min(size[1].0) as f64 / 2.0 + g)),
        PadShape::Rect | PadShape::Custom => {
            let corners = [[w, -h], [w, h], [-w, h], [-w, -h]];
            place_local(geom2d::fillet_polygon(&corners, radius))
        }
    }
}

/// The copper of a plain round or oval pad on `layer` as a centre line with a radius: (a, b, r),
/// with `a == b` for a round pad. None for other shapes, custom outlines and pads with no copper
/// there. Used by the analytic clearance (`board::prim`); the same geometry as `pad_shape_on`.
pub fn round_copper_on(pcb: &Pcb, fp: usize, pad: usize, layer: Layer) -> Option<(V, V, f64)> {
    let f = pcb.footprints.get(fp)?;
    let pd = pcb.def_of(f)?.pads.get(pad)?;
    if !pd.custom.is_empty() {
        return None;
    }
    let through = pd.layers == PadLayers::Through;
    let (shape, size, _) = outline_at(pd, through, pos_of(f, layer));
    let centre = geom2d::v(pd.pos);
    let (w, h) = (size[0].0 as f64 / 2.0, size[1].0 as f64 / 2.0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // Local centre line of the outline, turned with the pad and placed on the board.
    let to_board = |t: V| {
        let r = geom2d::rot(t, pd.rot_deg);
        geom2d::place(f, [centre[0] + r[0], centre[1] + r[1]])
    };
    match shape {
        PadShape::Round => Some((to_board([0.0, 0.0]), to_board([0.0, 0.0]), w)),
        PadShape::Slot => {
            // The stadium's radius is the short half size; its centre line runs along the long side.
            let r = w.min(h);
            let (a, b) = if w >= h {
                ([-(w - r), 0.0], [w - r, 0.0])
            } else {
                ([0.0, -(h - r)], [0.0, h - r])
            };
            Some((to_board(a), to_board(b), r))
        }
        _ => None,
    }
}

/// Whether a pad has a custom outline or a pad stack (its copper is then drawn per layer here).
pub fn is_shaped(pad: &PadDef) -> bool {
    !pad.custom.is_empty() || pad.stack.is_some()
}

/// Shape of pad `pad` of footprint `fp` (indexes into `pcb.footprints` and the definition's pads)
/// on board layer `layer`: copper on Top, Mid and Bottom, mask on the solder layers (grown by the
/// mask expansion), paste on the paste layers. Empty when the pad has nothing on that layer.
pub fn pad_shape_on(pcb: &Pcb, fp: usize, pad: usize, layer: Layer) -> Shape {
    let Some(f) = pcb.footprints.get(fp) else { return vec![] };
    let Some(def) = pcb.def_of(f) else { return vec![] };
    let Some(pd) = def.pads.get(pad) else { return vec![] };
    let through = pd.layers == PadLayers::Through;
    let bottom = (pd.layers == PadLayers::Bottom) != f.bottom;
    let copper = match layer {
        Layer::Top => through || !bottom,
        Layer::Bottom => through || bottom,
        Layer::Mid(_) => through,
        _ => false,
    };
    // A tented pad has no mask opening on either side.
    let exposed = pd.mask == PadMask::Exposed;
    let mask = exposed
        && match layer {
            Layer::TopSolder => through || !bottom,
            Layer::BottomSolder => through || bottom,
            _ => false,
        };
    let paste = match layer {
        Layer::TopPaste => !through && pd.paste && !bottom,
        Layer::BottomPaste => !through && pd.paste && bottom,
        _ => false,
    };
    if !(copper || mask || paste) {
        return vec![];
    }
    let pos = pos_of(f, layer);
    let (shape, size, custom) = outline_at(pd, through, pos);
    // Mask and paste openings grow by their resolved expansion (pad override, rules, default: board::maskpaste).
    let grow = if mask {
        super::maskpaste::mask_expansion(pcb, f, pd)
    } else if paste {
        super::maskpaste::paste_expansion(pcb, f, pd)
    } else {
        Nm::ZERO
    };
    // A library outline grows by offsetting; a generated pad grows analytically (see `ring`).
    let base = ring(f, pd, shape, size, custom, if custom.is_empty() { grow } else { Nm::ZERO });
    if matches!(layer, Layer::Mid(_)) && pd.stack.is_some_and(|s| s.remove_unused_inner) && !inner_connected(pcb, f, pd, layer, &base) {
        return vec![];
    }
    if !custom.is_empty() && grow != Nm::ZERO {
        return geom2d::offset(&geom2d::poly(base), grow);
    }
    if custom.is_empty() {
        geom2d::poly(base)
    } else {
        geom2d::normalize(&geom2d::poly(base))
    }
}

/// The drilled hole of a pad in board coordinates: a round hole of `pad.hole`, or an oblong slot
/// when `pad.slot` is longer than the hole (total length, along the pad's own x axis). Empty for
/// SMD pads.
pub fn pad_hole_shape(pcb: &Pcb, fp: usize, pad: usize) -> Shape {
    let Some(f) = pcb.footprints.get(fp) else { return vec![] };
    let Some(def) = pcb.def_of(f) else { return vec![] };
    let Some(pd) = def.pads.get(pad) else { return vec![] };
    if pd.hole <= Nm::ZERO {
        return vec![];
    }
    let r = pd.hole.0 as f64 / 2.0;
    let centre = geom2d::v(pd.pos);
    let half = (pd.slot.0 as f64 - pd.hole.0 as f64) / 2.0;
    if half <= 0.0 {
        return geom2d::poly(geom2d::circle(geom2d::place(f, centre), r));
    }
    let end = |s: f64| {
        let t = geom2d::rot([s, 0.0], pd.rot_deg + pd.hole_rot_deg);
        geom2d::place(f, [centre[0] + t[0], centre[1] + t[1]])
    };
    geom2d::poly(geom2d::capsule(end(-half), end(half), r))
}

// ---------------------------------------------------------------- inner ring connectivity

/// Whether the inner ring of a through pad on `layer` connects to something: a plane of the pad's
/// net on that layer, or a track or via of the same net touching the ring there. Without a net the
/// ring connects to nothing.
fn inner_connected(pcb: &Pcb, fp: &Footprint, pad: &PadDef, layer: Layer, ring: &[V]) -> bool {
    let net = pcb.pad_net(fp, &pad.number);
    if net == NetId::NONE {
        return false;
    }
    if pcb.stackup.layers.iter().any(|l| l.layer == Some(layer) && l.plane && l.plane_net == net) {
        return true;
    }
    let tracks = pcb.tracks.iter().filter(|t| t.layer == layer && t.net == net).any(|t| {
        let pts: Vec<V> = t.points.iter().map(|p| geom2d::v(*p)).collect();
        let r = t.width.0 as f64 / 2.0;
        match pts.len() {
            0 => false,
            1 => near_ring(ring, pts[0], pts[0], r),
            _ => pts.windows(2).any(|w| near_ring(ring, w[0], w[1], r)),
        }
    });
    if tracks {
        return true;
    }
    let idx = |l: Layer| pcb.stackup.copper_index(l);
    let here = idx(layer);
    pcb.vias.iter().filter(|v| v.net == net).any(|v| {
        let spans = match (idx(v.from), idx(v.to), here) {
            (Some(a), Some(b), Some(h)) => h >= a.min(b) && h <= a.max(b),
            _ => false,
        };
        let c = geom2d::v(v.pos);
        spans && near_ring(ring, c, c, v.dia.0 as f64 / 2.0)
    })
}

/// Whether the segment `a`-`b` (with half width `r`) lies inside the ring or within `r` of it.
fn near_ring(ring: &[V], a: V, b: V, r: f64) -> bool {
    if inside(ring, a) || inside(ring, b) {
        return true;
    }
    (0..ring.len()).any(|i| seg_dist(a, b, ring[i], ring[(i + 1) % ring.len()]) <= r)
}

/// Even-odd point in polygon test.
fn inside(ring: &[V], p: V) -> bool {
    let mut hit = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            hit = !hit;
        }
    }
    hit
}

/// Distance between two segments (zero when they cross).
fn seg_dist(a: V, b: V, c: V, d: V) -> f64 {
    let cross = |o: V, p: V, q: V| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        return 0.0;
    }
    [pt_seg(a, c, d), pt_seg(b, c, d), pt_seg(c, a, b), pt_seg(d, a, b)]
        .into_iter()
        .fold(f64::MAX, f64::min)
}

/// Distance from point `p` to segment `a`-`b`.
fn pt_seg(p: V, a: V, b: V) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    (p[0] - (a[0] + t * dx)).hypot(p[1] - (a[1] + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, FootprintDef, NetId, PadDef, PadLayers, PadShape, PadStack, Track};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn mpt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    fn pad(number: &str, x: f64, y: f64, w: f64, h: f64, layers: PadLayers) -> PadDef {
        PadDef {
            number: number.into(),
            pos: mpt(x, y),
            size: [mm(w), mm(h)],
            shape: PadShape::Rect,
            hole: if layers == PadLayers::Through { mm(0.8) } else { Nm::ZERO },
            layers,
            rot_deg: 0.0,
            paste: layers != PadLayers::Through,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// A board with one footprint "T" at `pos`, with the given rotation, side and pad nets.
    fn board(pads: Vec<PadDef>, pos: (f64, f64), rot: f32, bottom: bool, nets: Vec<(&str, NetId)>) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert(
            "T".into(),
            FootprintDef {
                layers: Default::default(),
                name: "T".into(),
                prefix: "U".into(),
                pads,
                ..Default::default()
            },
        );
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "T".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: mpt(pos.0, pos.1),
            rot_deg: rot,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: nets.into_iter().map(|(p, n)| (p.to_string(), n)).collect(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    /// A board with one footprint of definition `def` placed at `pos`.
    fn board_of_def(def: FootprintDef, pos: (f64, f64), rot: f32, bottom: bool) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "T".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: mpt(pos.0, pos.1),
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
        });
        pcb
    }

    /// Bounds (x0, y0, x1, y1) of the outer rings of a shape, in mm.
    fn bbox(s: &Shape) -> (f64, f64, f64, f64) {
        let pts: Vec<V> = s.iter().flat_map(|p| p.outer.iter().map(|q| [q[0].mm64(), q[1].mm64()])).collect();
        let x0 = pts.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        let x1 = pts.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
        let y0 = pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let y1 = pts.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        (x0, y0, x1, y1)
    }

    fn area(s: &Shape) -> f64 {
        geom2d::area_mm2(s)
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn rotated_custom_pad_turns_with_the_pad_and_the_footprint() {
        // A 2 x 1 mm outline from the pad centre. Turned 90 degrees it is 1 wide and 2 high.
        let outline = vec![mpt(0.0, 0.0), mpt(2.0, 0.0), mpt(2.0, 1.0), mpt(0.0, 1.0)];
        let mut by_pad = pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Top);
        by_pad.custom = outline.clone();
        by_pad.rot_deg = 90.0;
        let pcb = board(vec![by_pad], (10.0, 10.0), 0.0, false, vec![]);
        let s = pad_shape_on(&pcb, 0, 0, Layer::Top);
        assert_eq!(s.len(), 1);
        let (x0, y0, x1, y1) = bbox(&s);
        assert!(close(x0, 9.0, 1e-6) && close(x1, 10.0, 1e-6), "x {x0} {x1}");
        assert!(close(y0, 10.0, 1e-6) && close(y1, 12.0, 1e-6), "y {y0} {y1}");
        assert!(close(area(&s), 2.0, 1e-6));

        // The same turn from the footprint instead of the pad gives the same outline.
        let mut plain = pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Top);
        plain.custom = outline;
        let by_fp = board(vec![plain.clone()], (10.0, 10.0), 90.0, false, vec![]);
        assert_eq!(bbox(&pad_shape_on(&by_fp, 0, 0, Layer::Top)), (x0, y0, x1, y1));

        // A bottom footprint mirrors x: the outline sits at x 8 .. 10 on the bottom copper.
        let flipped = board(vec![plain], (10.0, 10.0), 0.0, true, vec![]);
        let (fx0, fy0, fx1, fy1) = bbox(&pad_shape_on(&flipped, 0, 0, Layer::Bottom));
        assert!(close(fx0, 8.0, 1e-6) && close(fx1, 10.0, 1e-6), "mirrored x {fx0} {fx1}");
        assert!(close(fy0, 10.0, 1e-6) && close(fy1, 11.0, 1e-6), "y {fy0} {fy1}");
        assert!(pad_shape_on(&flipped, 0, 0, Layer::Top).is_empty());
    }

    #[test]
    fn inner_copper_uses_the_stack_and_differs_from_the_top() {
        let mut p = pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Through);
        p.stack = Some(PadStack {
            inner: (PadShape::Slot, [mm(2.0), mm(1.0)]),
            bottom: (PadShape::Round, [mm(1.4), mm(1.4)]),
            remove_unused_inner: false,
        });
        let pcb = board(vec![p], (0.0, 0.0), 0.0, false, vec![]);
        assert!(
            close(area(&pad_shape_on(&pcb, 0, 0, Layer::Top)), 1.0, 1e-6),
            "top keeps the pad's own rectangle"
        );
        // Stadium 2 x 1 mm: a 1 x 1 mm middle plus a half-disc of radius 0.5 at each end.
        let inner = area(&pad_shape_on(&pcb, 0, 0, Layer::Mid(1)));
        assert!(close(inner, 1.0 + std::f64::consts::PI * 0.25, 2e-2), "inner area {inner}");
        let bottom = area(&pad_shape_on(&pcb, 0, 0, Layer::Bottom));
        assert!(close(bottom, std::f64::consts::PI * 0.49, 2e-2), "bottom area {bottom}");
    }

    #[test]
    fn tented_pad_has_no_mask_opening_and_an_exposed_one_does() {
        let mut p = pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Top);
        let exposed = board(vec![p.clone()], (10.0, 10.0), 0.0, false, vec![]);
        assert!(!pad_shape_on(&exposed, 0, 0, Layer::TopSolder).is_empty());
        p.mask = PadMask::Tented;
        let tented = board(vec![p.clone()], (10.0, 10.0), 0.0, false, vec![]);
        assert!(pad_shape_on(&tented, 0, 0, Layer::TopSolder).is_empty(), "tented: no opening");
        assert!(!pad_shape_on(&tented, 0, 0, Layer::Top).is_empty(), "the copper stays");
    }

    #[test]
    fn slot_turn_adds_to_the_pad_turn() {
        let mut p = pad("1", 0.0, 0.0, 2.0, 2.0, PadLayers::Through);
        p.hole = mm(1.0);
        p.slot = mm(3.0);
        p.hole_rot_deg = 90.0;
        let pcb = board(vec![p], (10.0, 10.0), 0.0, false, vec![]);
        let (_, y0, _, y1) = bbox(&pad_hole_shape(&pcb, 0, 0));
        assert!(close(y0, 8.5, 5e-3) && close(y1, 11.5, 5e-3), "y {y0} {y1}");
    }

    #[test]
    fn usbc_shield_pad_hole_is_a_turned_slot_on_the_board() {
        // ConnUSB-C_16p: the shield pad at (-4.32, 0) has a 0.6 mm hole, 1.7 mm slot and a 90 degree pad turn,
        // so the slot runs along board y: x -4.62 .. -4.02, y -0.85 .. 0.85.
        let def: FootprintDef = serde_json::from_str(include_str!("../../tests/fixtures/usbc_16p_footprint.json")).unwrap();
        let shield = def.pads.iter().position(|p| p.number == "SH" && p.pos[0].mm() < 0.0).unwrap();
        let plain = board_of_def(def.clone(), (10.0, 10.0), 0.0, false);
        let (x0, y0, x1, y1) = bbox(&pad_hole_shape(&plain, 0, shield));
        assert!(close(x0, 5.38, 5e-3) && close(x1, 5.98, 5e-3), "x {x0} {x1}");
        assert!(close(y0, 9.15, 5e-3) && close(y1, 10.85, 5e-3), "y {y0} {y1}");
        assert!((area(&pad_hole_shape(&plain, 0, shield)) - (1.1 * 0.6 + std::f64::consts::PI * 0.09)).abs() < 2e-2);
        // A bottom footprint mirrors x, a footprint turned 90 degrees turns the slot to board x.
        let bottom = board_of_def(def.clone(), (10.0, 10.0), 0.0, true);
        let (bx0, _, bx1, _) = bbox(&pad_hole_shape(&bottom, 0, shield));
        assert!(close(bx0, 14.02, 5e-3) && close(bx1, 14.62, 5e-3), "mirrored x {bx0} {bx1}");
        let turned = board_of_def(def, (10.0, 10.0), 90.0, false);
        let (tx0, ty0, tx1, ty1) = bbox(&pad_hole_shape(&turned, 0, shield));
        // The footprint turn moves the pad centre to (10, 5.68) and the slot to board x.
        assert!(close(tx0, 9.15, 5e-3) && close(tx1, 10.85, 5e-3), "turned x {tx0} {tx1}");
        assert!(close(ty0, 5.38, 5e-3) && close(ty1, 5.98, 5e-3), "turned y {ty0} {ty1}");
    }

    #[test]
    fn slot_hole_is_an_oblong_of_the_slot_length_and_turns_with_the_pad() {
        let mut p = pad("1", 0.0, 0.0, 2.0, 2.0, PadLayers::Through);
        p.hole = mm(1.0);
        p.slot = mm(3.0);
        let pcb = board(vec![p.clone()], (10.0, 10.0), 0.0, false, vec![]);
        let hole = pad_hole_shape(&pcb, 0, 0);
        // Two 1 mm half-discs and a 2 x 1 mm middle: 2 + pi/4 mm2.
        assert!(close(area(&hole), 2.0 + std::f64::consts::PI * 0.25, 1e-2), "area {}", area(&hole));
        let (x0, _, x1, _) = bbox(&hole);
        assert!(close(x0, 8.5, 5e-3) && close(x1, 11.5, 5e-3), "x {x0} {x1}");

        p.rot_deg = 90.0;
        let turned = board(vec![p], (10.0, 10.0), 0.0, false, vec![]);
        let (_, y0, _, y1) = bbox(&pad_hole_shape(&turned, 0, 0));
        assert!(close(y0, 8.5, 5e-3) && close(y1, 11.5, 5e-3), "y {y0} {y1}");

        // A round hole when there is no slot, and nothing for an SMD pad.
        let round = board(vec![pad("1", 0.0, 0.0, 2.0, 2.0, PadLayers::Through)], (0.0, 0.0), 0.0, false, vec![]);
        assert!(close(area(&pad_hole_shape(&round, 0, 0)), std::f64::consts::PI * 0.16, 1e-2));
        let smd = board(vec![pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Top)], (0.0, 0.0), 0.0, false, vec![]);
        assert!(pad_hole_shape(&smd, 0, 0).is_empty());
    }

    #[test]
    fn unused_inner_ring_is_removed_unless_a_track_plane_or_via_of_its_net_reaches_it() {
        let net = NetId(7);
        let mut p = pad("1", 0.0, 0.0, 1.0, 1.0, PadLayers::Through);
        p.stack = Some(PadStack {
            inner: (PadShape::Round, [mm(1.6), mm(1.6)]),
            bottom: (PadShape::Rect, [mm(1.0), mm(1.0)]),
            remove_unused_inner: true,
        });
        let mut pcb = board(vec![p.clone()], (10.0, 10.0), 0.0, false, vec![("1", net)]);
        assert!(pad_shape_on(&pcb, 0, 0, Layer::Mid(1)).is_empty(), "no track: no inner ring");
        // Copper of another net on the inner layer does not connect the pad.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Mid(1),
            width: mm(0.2),
            points: vec![mpt(8.0, 10.0), mpt(12.0, 10.0)],
            net: NetId(3),
        });
        assert!(pad_shape_on(&pcb, 0, 0, Layer::Mid(1)).is_empty(), "other net: still removed");
        // A track of the pad's net that crosses the ring keeps it.
        pcb.tracks[0].net = net;
        assert!(!pad_shape_on(&pcb, 0, 0, Layer::Mid(1)).is_empty(), "same net: ring kept");
        // Without remove_unused_inner the ring stays even when nothing connects.
        let mut keep = p;
        keep.stack = keep.stack.map(|s| PadStack {
            remove_unused_inner: false,
            ..s
        });
        let kept = board(vec![keep], (10.0, 10.0), 0.0, false, vec![("1", net)]);
        assert!(!pad_shape_on(&kept, 0, 0, Layer::Mid(1)).is_empty());
    }
}
