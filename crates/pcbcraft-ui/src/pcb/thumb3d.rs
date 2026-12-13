//! 3/4 perspective thumbnails of the board Properties: a piece of the board seen from the front-right and above,
//! semi-transparent, with a via (barrel, pads on its copper layers, fill, tenting, back-drill) or a mechanical hole
//! (round or slot, plated wall, keep-out ring) through it. Drawn with the painter only: no 3D renderer.

use super::props_via::{connected_layers, pad_dia, span_layers};
use crate::model::{BoardHole, HoleShape, Layer, NetId, PadConnect, Pcb, StackKind, ViaFill};
use crate::ui_kit::pal;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};

/// Turn of the board about the vertical axis and the height of the eye above it (degrees).
const YAW_DEG: f32 = 32.0;
const PITCH_DEG: f32 = 32.0;
/// Distance of the eye, in board sizes: the smaller, the stronger the perspective.
const EYE_DIST: f32 = 4.5;
/// Points of a circle.
const SEG: usize = 40;

const FR4: Color32 = Color32::from_rgba_premultiplied(0x2c, 0x4a, 0x2c, 0x50);
const FR4_EDGE: Color32 = Color32::from_rgba_premultiplied(0x5e, 0x8a, 0x5e, 0xa0);
const BARREL: Color32 = Color32::from_rgba_premultiplied(0xa8, 0xa8, 0xa8, 0xb0);
/// Non-conductive plug (resin).
const PLUG: Color32 = Color32::from_rgba_premultiplied(0x6a, 0x6a, 0x5c, 0xe0);
const FILLED: Color32 = Color32::from_rgba_premultiplied(0x7a, 0x5c, 0x34, 0xd0);
const HOLE_DARK: Color32 = Color32::from_rgba_premultiplied(0x08, 0x0a, 0x0c, 0xe0);
const WALL: Color32 = Color32::from_rgba_premultiplied(0x1c, 0x2a, 0x1c, 0xc0);

/// A point of the scene in mm: x right, y away from the eye, z up (z = 0 is the bottom of the board).
type P3 = [f32; 3];

/// The camera: projects scene points into the thumbnail, fitted so that `extent` (the board piece) fills `rect`.
struct Cam {
    cos_y: f32,
    sin_y: f32,
    cos_p: f32,
    sin_p: f32,
    eye: f32,
    scale: f32,
    origin: Pos2,
}

impl Cam {
    /// A camera that fits the box `[-half, half]² × [0, height]` into `rect`.
    fn fit(rect: Rect, half: f32, height: f32) -> Cam {
        let (sin_y, cos_y) = YAW_DEG.to_radians().sin_cos();
        let (sin_p, cos_p) = PITCH_DEG.to_radians().sin_cos();
        let mut cam = Cam {
            cos_y,
            sin_y,
            cos_p,
            sin_p,
            eye: EYE_DIST * (2.0 * half).max(height),
            scale: 1.0,
            origin: Pos2::ZERO,
        };
        let mut lo = vec2(f32::MAX, f32::MAX);
        let mut hi = vec2(f32::MIN, f32::MIN);
        for x in [-half, half] {
            for y in [-half, half] {
                for z in [0.0, height] {
                    let q = cam.raw([x, y, z]);
                    lo = lo.min(q.to_vec2());
                    hi = hi.max(q.to_vec2());
                }
            }
        }
        let size = (hi - lo).max(vec2(1e-3, 1e-3));
        cam.scale = ((rect.width() - 12.0) / size.x).min((rect.height() - 12.0) / size.y);
        let mid = (lo + hi) / 2.0;
        cam.origin = rect.center() - mid * cam.scale;
        cam
    }

    /// Projection before fitting (y down on screen).
    fn raw(&self, p: P3) -> Pos2 {
        let x = p[0] * self.cos_y + p[1] * self.sin_y;
        let depth = -p[0] * self.sin_y + p[1] * self.cos_y;
        let up = p[2] * self.cos_p + depth * self.sin_p;
        let dist = depth * self.cos_p - p[2] * self.sin_p;
        let f = self.eye / (self.eye + dist);
        pos2(x * f, -up * f)
    }

    fn s(&self, p: P3) -> Pos2 {
        let q = self.raw(p);
        self.origin + q.to_vec2() * self.scale
    }
}

/// The convex hull of `pts` (monotone chain), for the silhouette of a cylinder.
fn hull(mut pts: Vec<Pos2>) -> Vec<Pos2> {
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut out: Vec<Pos2> = Vec::with_capacity(pts.len() + 1);
    for pass in 0..2 {
        let start = out.len();
        let iter: Box<dyn Iterator<Item = &Pos2>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// The outline at height `z` of a stadium from `a` to `b` (board mm, centred) with radius `r`; a circle when a = b.
fn ring(a: [f32; 2], b: [f32; 2], r: f32, z: f32) -> Vec<P3> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let ang = if len > 1e-6 { d[1].atan2(d[0]) } else { 0.0 };
    let half = SEG / 2;
    let mut out = Vec::with_capacity(SEG + 2);
    for (c, start) in [(b, ang - std::f32::consts::FRAC_PI_2), (a, ang + std::f32::consts::FRAC_PI_2)] {
        for i in 0..=half {
            let t = start + std::f32::consts::PI * i as f32 / half as f32;
            out.push([c[0] + r * t.cos(), c[1] + r * t.sin(), z]);
        }
    }
    out
}

fn fill(p: &Painter, cam: &Cam, pts: &[P3], col: Color32, edge: Stroke) {
    p.add(Shape::convex_polygon(pts.iter().map(|q| cam.s(*q)).collect(), col, edge));
}

/// A solid between `z0` and `z1` over the stadium (or circle) `a`-`b`, radius `r`: its silhouette, then its top.
fn prism(p: &Painter, cam: &Cam, (a, b, r): ([f32; 2], [f32; 2], f32), (z0, z1): (f32, f32), (side, top): (Color32, Color32)) {
    let mut pts: Vec<Pos2> = ring(a, b, r, z0).iter().map(|q| cam.s(*q)).collect();
    pts.extend(ring(a, b, r, z1).iter().map(|q| cam.s(*q)));
    p.add(Shape::convex_polygon(hull(pts), side, Stroke::NONE));
    fill(p, cam, &ring(a, b, r, z1), top, Stroke::NONE);
}

/// A square slab `[-half, half]²` between `z0` and `z1`: the faces the eye sees (front, right, top), translucent.
fn slab(p: &Painter, cam: &Cam, half: f32, z0: f32, z1: f32, col: Color32, edge: Color32) {
    let h = half;
    let st = Stroke::new(1.0_f32, edge);
    fill(p, cam, &[[-h, -h, z0], [h, -h, z0], [h, -h, z1], [-h, -h, z1]], col, Stroke::NONE);
    fill(p, cam, &[[h, -h, z0], [h, h, z0], [h, h, z1], [h, -h, z1]], col, Stroke::NONE);
    fill(p, cam, &[[-h, -h, z1], [h, -h, z1], [h, h, z1], [-h, h, z1]], col, st);
}

/// The outline of a square plane at `z` (a copper layer of the stack).
fn plane_edge(p: &Painter, cam: &Cam, half: f32, z: f32, col: Color32) {
    let h = half;
    let pts: Vec<Pos2> = [[-h, -h, z], [h, -h, z], [h, h, z], [-h, h, z]].iter().map(|q| cam.s(*q)).collect();
    p.add(Shape::closed_line(pts, Stroke::new(1.0_f32, col)));
}

/// How a via meets one copper layer: what the thumbnail draws there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Join {
    /// A pad, nothing joined to it.
    Bare,
    /// A track (or arc, fill) of the via's net leaves the pad.
    Track,
    /// Plane or pour copper of the via's net: joined solid, or through thermal relief spokes.
    Plane { relief: bool, track: bool },
    /// Plane or pour copper of another net (or No Connect): kept clear around the via.
    Clear { track: bool },
}

/// What via `vi` meets on copper layer `l`: a negative plane or a pour under the via first (same net: joined as
/// the via's, the pour's or the rule's connection says; else kept clear), then a track of its net.
pub(crate) fn join_on(pcb: &Pcb, vi: usize, l: Layer, tracks: &[Layer]) -> Join {
    let Some(v) = pcb.vias.get(vi) else { return Join::Bare };
    let track = tracks.contains(&l);
    let at = pos2(v.pos[0].mm(), v.pos[1].mm());
    let own = v.net != NetId::NONE;
    let plane = pcb.stackup.layers.iter().find(|r| r.kind == StackKind::Copper && r.layer == Some(l) && r.plane);
    let pour = pcb
        .pours
        .iter()
        .find(|q| q.layer == l && super::poly::point_in_polygon(&q.outline.iter().map(|p| pos2(p[0].mm(), p[1].mm())).collect::<Vec<_>>(), at));
    let mode = if let Some(row) = plane {
        (own && row.plane_net == v.net).then_some(v.connect)
    } else if let Some(q) = pour {
        (own && q.net == v.net).then(|| crate::board::pour::connect_mode(pcb, q, crate::model::BoardItem::Via(vi)))
    } else {
        return if track { Join::Track } else { Join::Bare };
    };
    match mode {
        None | Some(PadConnect::NoConnect) => Join::Clear { track },
        Some(m) => Join::Plane {
            relief: m == PadConnect::Relief,
            track,
        },
    }
}

/// `c` with its alpha set to `a` (premultiplied again).
fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Paints the 3/4 view of via `vi` in `rect`: the stack-up as a semi-transparent board piece, the barrel (fill,
/// back-drill), and on each copper layer what the via meets there (`join_on`): its pad (or none where unused pads
/// are removed), a track, a plane or pour joined solid or by relief spokes, or kept clear; tenting on the outer
/// pads. Copper and mask take the View Configuration colours `col`.
pub fn via(p: &Painter, rect: Rect, pcb: &Pcb, vi: usize, col: &dyn Fn(Layer) -> Color32) {
    p.rect_filled(rect, 2.0, pal::FIELD);
    let Some(v) = pcb.vias.get(vi) else { return };
    let stack = &pcb.stackup;
    let total = stack.total_thickness().mm();
    if total <= 0.0 || stack.layers.is_empty() {
        return;
    }
    let cu = stack.copper_layers();
    let span = span_layers(v, &cu);
    let max_pad = cu.iter().map(|l| pad_dia(stack, v, *l).mm()).fold(v.dia.mm(), f32::max);
    // The board piece: a few pads wide; thin stacks are drawn at least half as tall as wide, so the layers show.
    let half = (max_pad * 1.8).max(total * 0.6);
    let zk = (half / total).max(1.0);
    let mut rows: Vec<(f32, f32)> = vec![];
    let mut z = total * zk;
    for r in &stack.layers {
        let t = r.thickness.mm() * zk;
        rows.push((z - t, z));
        z -= t;
    }
    let label_w = 48.0;
    let draw = Rect::from_min_max(rect.min + vec2(label_w, 0.0), rect.max - vec2(label_w, 0.0));
    let cam = Cam::fit(draw, half, total * zk);
    let row_of = |l: Layer| stack.layers.iter().position(|r| r.kind == StackKind::Copper && r.layer == Some(l));
    let mid = |l: Layer| row_of(l).map(|i| (rows[i].0 + rows[i].1) / 2.0);
    let o = [0.0, 0.0];

    // The board, bottom row first, translucent; the masks in the solder layers' colours.
    for (i, (r, &(z0, z1))) in stack.layers.iter().zip(&rows).enumerate().rev() {
        match r.kind {
            StackKind::Dielectric => slab(p, &cam, half, z0, z1, FR4, FR4_EDGE),
            StackKind::SolderMask => {
                let side = if i < stack.layers.len() / 2 { Layer::TopSolder } else { Layer::BottomSolder };
                slab(p, &cam, half, z0, z1, alpha(col(side), 0x40), alpha(col(side), 0x90));
            }
            _ => {}
        }
    }
    let (Some(&first), Some(&last)) = (span.first(), span.last()) else { return };
    let (Some(rf), Some(rl)) = (row_of(first), row_of(last)) else { return };
    // Barrel over the span; a back-drill bores the stub out wider, from its side up to the kept layer.
    let (mut bar_top, mut bar_bot) = (rows[rf].1, rows[rl].0);
    let mut drilled: Option<(f32, f32, f32)> = None;
    if let Some(bd) = v.backdrill {
        if let Some(k) = row_of(bd.keep_layer) {
            if bd.from_top {
                drilled = Some((rows[k].1, rows[rf].1, bd.dia.mm() / 2.0));
                bar_top = rows[k].1;
            } else {
                drilled = Some((rows[rl].0, rows[k].0, bd.dia.mm() / 2.0));
                bar_bot = rows[k].0;
            }
        }
    }
    let in_barrel = |z: f32| z <= bar_top + 1e-4 && z >= bar_bot - 1e-4;
    let r_hole = v.hole.mm() / 2.0;
    let (core, mouth) = match v.fill {
        ViaFill::None => (BARREL, HOLE_DARK),
        ViaFill::Plugged => (PLUG, PLUG),
        ViaFill::Filled | ViaFill::FilledCapped => (FILLED, FILLED),
    };
    if let Some((z0, z1, r)) = drilled {
        prism(p, &cam, (o, o, r.max(r_hole)), (z0, z1), (alpha(HOLE_DARK, 0xa0), HOLE_DARK));
    }
    if bar_top > bar_bot {
        prism(p, &cam, (o, o, r_hole), (bar_bot, bar_top), (core, mouth));
    }

    // Each copper layer, bottom first: its plane edge, plane or pour copper, the track, the pad.
    let tracks = connected_layers(pcb, v);
    let last_i = cu.len().saturating_sub(1);
    for (i, l) in cu.iter().enumerate().rev() {
        let Some(zc) = mid(*l) else { continue };
        let c = col(*l);
        plane_edge(p, &cam, half, zc, alpha(c, 0xc0));
        let through = span.contains(l) && in_barrel(zc);
        let inner = i != 0 && i != last_i;
        let join = if through { join_on(pcb, vi, *l, &tracks) } else { Join::Bare };
        // A pad is used when a track or the plane / pour of its net joins it.
        let used = tracks.contains(l) || matches!(join, Join::Plane { .. });
        let has_pad = through && !(v.remove_unused_pads && inner && !used);
        let rp = if has_pad { pad_dia(stack, v, *l).mm() / 2.0 } else { r_hole };
        let gap = (rp * 0.45).max(0.12);
        match join {
            Join::Plane { relief, .. } => {
                let h = half;
                fill(p, &cam, &[[-h, -h, zc], [h, -h, zc], [h, h, zc], [-h, h, zc]], alpha(c, 0x55), Stroke::NONE);
                if relief {
                    fill(p, &cam, &ring(o, o, rp + gap, zc), alpha(pal::FIELD, 0xe0), Stroke::NONE);
                    let w = (rp * 0.35).max(0.08);
                    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                        let (px, py) = (-dy * w / 2.0, dx * w / 2.0);
                        let (r0, r1) = (rp * 0.8, rp + gap * 1.05);
                        let quad = [
                            [dx * r0 + px, dy * r0 + py, zc],
                            [dx * r1 + px, dy * r1 + py, zc],
                            [dx * r1 - px, dy * r1 - py, zc],
                            [dx * r0 - px, dy * r0 - py, zc],
                        ];
                        fill(p, &cam, &quad, alpha(c, 0xe0), Stroke::NONE);
                    }
                }
            }
            Join::Clear { .. } => {
                let h = half;
                fill(p, &cam, &[[-h, -h, zc], [h, -h, zc], [h, h, zc], [-h, h, zc]], alpha(c, 0x55), Stroke::NONE);
                fill(p, &cam, &ring(o, o, rp + gap, zc), alpha(pal::FIELD, 0xe0), Stroke::NONE);
            }
            _ => {}
        }
        if matches!(join, Join::Track | Join::Plane { track: true, .. } | Join::Clear { track: true }) {
            // A track leaving the pad towards the right edge of the piece.
            let w = (rp * 0.7).max(0.1);
            fill(
                p,
                &cam,
                &[[0.0, -w / 2.0, zc], [half, -w / 2.0, zc], [half, w / 2.0, zc], [0.0, w / 2.0, zc]],
                alpha(c, 0xe0),
                Stroke::NONE,
            );
        }
        if has_pad {
            fill(p, &cam, &ring(o, o, rp, zc), alpha(c, 0xf0), Stroke::NONE);
            let outer = *l == first || *l == last;
            let capped = v.fill == ViaFill::FilledCapped && outer;
            if !capped {
                fill(p, &cam, &ring(o, o, r_hole, zc), mouth, Stroke::NONE);
            }
        } else if through {
            fill(p, &cam, &ring(o, o, r_hole, zc), mouth, Stroke::NONE);
        }
        let at = cam.s([half, half, zc]);
        p.text(pos2(at.x + 6.0, at.y), Align2::LEFT_CENTER, short(l), FontId::proportional(10.5), pal::WEAK);
    }
    // Tenting: the side's solder mask over its outer pad.
    for (side, l, mask) in [(0, first, Layer::TopSolder), (1, last, Layer::BottomSolder)] {
        if v.tented[side] {
            if let Some(zc) = mid(l) {
                let rp = pad_dia(stack, v, l).mm() / 2.0 * 1.15;
                fill(p, &cam, &ring(o, o, rp, zc), alpha(col(mask), 0xc0), Stroke::new(1.0_f32, col(mask)));
            }
        }
    }
}

/// A short layer name for the labels ("Top", "Mid 1", "Bottom").
fn short(l: &Layer) -> String {
    match l {
        Layer::Top => "Top".into(),
        Layer::Bottom => "Bottom".into(),
        Layer::Mid(n) => format!("Mid {n}"),
        other => other.name(),
    }
}

/// Paints the 3/4 view of hole `h` (index `hi`) through the board in `rect`: the board piece, the hole (or slot)
/// cut through it with a plated wall and copper rings or a bare wall, the copper of a pour or plane on the outer
/// layers kept clear around it (or joined, for a plated hole of the pour's net), the keep-out ring, and "After
/// assembly" when it is drilled then. Copper takes the View Configuration colours `col`.
pub fn hole(p: &Painter, rect: Rect, pcb: &Pcb, h: &BoardHole, col: &dyn Fn(Layer) -> Color32) {
    p.rect_filled(rect, 2.0, pal::FIELD);
    let r = h.diameter.mm() / 2.0;
    let (a, b) = match h.shape {
        HoleShape::Round => ([0.0, 0.0], [0.0, 0.0]),
        HoleShape::Slot { length, rot_deg } => {
            let half = ((length.mm() - h.diameter.mm()) / 2.0).max(0.0);
            let (s, c) = rot_deg.to_radians().sin_cos();
            // Board y is down; the view's y runs away from the eye: the slot turns the same way as on the board.
            ([-c * half, s * half], [c * half, -s * half])
        }
    };
    let ko = h.fab.keepout.mm();
    let reach = (a[0].abs().max(a[1].abs()) + r + ko).max(r);
    let total = pcb.stackup.total_thickness().mm().max(0.4);
    let half = (reach * 1.6).max(total * 0.8);
    let height = total * (half / total).clamp(1.0, 1.6) * 0.6;
    let cam = Cam::fit(rect, half, height);
    slab(p, &cam, half, 0.0, height, FR4, FR4_EDGE);
    // Copper on the outer layers where a pour or plane covers the hole: kept clear by the keep-out ring (at least
    // a small gap), or joined when the hole is plated and of the copper's net.
    let at = pos2(h.pos[0].mm(), h.pos[1].mm());
    let h2 = half;
    for (l, z) in [(Layer::Bottom, 0.0), (Layer::Top, height)] {
        let pour = pcb
            .pours
            .iter()
            .find(|q| q.layer == l && super::poly::point_in_polygon(&q.outline.iter().map(|p| pos2(p[0].mm(), p[1].mm())).collect::<Vec<_>>(), at));
        let plane = pcb
            .stackup
            .layers
            .iter()
            .find(|row| row.kind == StackKind::Copper && row.layer == Some(l) && row.plane);
        let net = pour.map(|q| q.net).or(plane.map(|row| row.plane_net));
        let Some(net) = net else { continue };
        let c = col(l);
        fill(p, &cam, &[[-h2, -h2, z], [h2, -h2, z], [h2, h2, z], [-h2, h2, z]], alpha(c, 0x55), Stroke::NONE);
        let joined = h.fab.plated && net != NetId::NONE && net == h.net;
        if !joined {
            fill(p, &cam, &ring(a, b, r + ko.max(r * 0.3), z), alpha(pal::FIELD, 0xe0), Stroke::NONE);
        }
    }
    // The wall of the hole seen through the board, then its openings.
    let wall = if h.fab.plated { BARREL } else { WALL };
    prism(p, &cam, (a, b, r), (0.0, height), (wall, HOLE_DARK));
    if h.fab.plated {
        let ring_r = r + (r * 0.25).max(0.1);
        for (l, z) in [(Layer::Bottom, 0.0), (Layer::Top, height)] {
            let outer: Vec<Pos2> = ring(a, b, ring_r, z).iter().map(|q| cam.s(*q)).collect();
            p.add(Shape::convex_polygon(outer, alpha(col(l), 0xf0), Stroke::NONE));
        }
    }
    fill(p, &cam, &ring(a, b, r, height), HOLE_DARK, Stroke::new(1.0_f32, super::draw2d::PAD_HOLE));
    if ko > 0.0 {
        let pts: Vec<Pos2> = ring(a, b, r + ko, height).iter().map(|q| cam.s(*q)).collect();
        super::obj_hole::dashed_closed(p, &pts, super::draw2d::PAD_HOLE);
    }
    if h.fab.after_assembly {
        p.text(
            rect.right_top() + vec2(-6.0, 4.0),
            Align2::RIGHT_TOP,
            "After assembly",
            FontId::proportional(11.0),
            pal::WEAK,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_near_corner_is_lower_than_the_far_one() {
        let cam = Cam::fit(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 120.0)), 1.0, 1.0);
        let near = cam.s([1.0, -1.0, 0.0]);
        let far = cam.s([-1.0, 1.0, 0.0]);
        assert!(near.y > far.y, "the eye is above the board: far points are higher");
        assert!(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 120.0)).expand(1.0).contains(cam.s([1.0, 1.0, 1.0])));
    }

    #[test]
    fn hull_of_two_circles_is_convex_and_holds_them() {
        let pts: Vec<Pos2> = (0..8).map(|i| pos2((i as f32).cos(), (i as f32).sin())).chain([pos2(5.0, 0.0)]).collect();
        let h = hull(pts);
        assert!(h.contains(&pos2(5.0, 0.0)));
        assert!(h.len() >= 4);
    }
}
