//! Mechanical holes (Place > Hole; format 28): round non-plated holes through the board. A hole has
//! no copper and no net. The Excellon output puts it in the NPTH file, the 3D view cuts it, pours keep
//! clear of it, and the DRC hole rules see it. The Hole tool places one per click at the snapped
//! cursor, with the diameter `PcbState::hole_dia` (the last one used).
//!
//! Shared PCB code only calls into this file (one line per place, see `pcb/mod.rs`).

use crate::model::*;
use crate::sheet_geom::p2;
use crate::units::pt_mm;
use emath::{vec2, Pos2, Rect};
use std::f32::consts::{FRAC_PI_2, PI};

/// Segments of a half circle at each end of a slot (a round hole uses two, so a full circle).
pub const CAP_SEG: usize = 16;
/// Dash and gap of the keep-out ring, in screen px.
pub const DASH: f32 = 6.0;
pub const GAP: f32 = 4.0;

/// The two ends of a hole's centre line, in board mm. A round hole has both ends at its centre.
pub fn ends_mm(h: &BoardHole) -> ([f32; 2], [f32; 2]) {
    let c = pt_mm(h.pos);
    match h.shape {
        HoleShape::Round => (c, c),
        HoleShape::Slot { length, rot_deg } => {
            let half = ((length.mm() - h.diameter.mm()) / 2.0).max(0.0);
            let (s, co) = rot_deg.to_radians().sin_cos();
            let (dx, dy) = (co * half, s * half);
            ([c[0] - dx, c[1] - dy], [c[0] + dx, c[1] + dy])
        }
    }
}

/// Outline of a hole of radius `r` (screen px) whose centre line runs from `a` to `b`: a stadium, a
/// circle when a == b. Points go round once, without repeating the first.
pub fn stadium_pts(a: Pos2, b: Pos2, r: f32, n: usize) -> Vec<Pos2> {
    let d = b - a;
    let len = d.length();
    let u = if len > 1e-6 { d / len } else { vec2(1.0, 0.0) };
    let ang = u.y.atan2(u.x);
    let mut out = Vec::with_capacity(2 * (n + 1));
    for i in 0..=n {
        let t = ang - FRAC_PI_2 + PI * i as f32 / n as f32;
        out.push(b + vec2(t.cos(), t.sin()) * r);
    }
    for i in 0..=n {
        let t = ang + FRAC_PI_2 + PI * i as f32 / n as f32;
        out.push(a + vec2(t.cos(), t.sin()) * r);
    }
    out
}

/// Distance from `w` to the segment `a`-`b`.
pub fn dist_to_seg(w: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 < 1e-9 { 0.0 } else { ((w - a).dot(ab) / l2).clamp(0.0, 1.0) };
    (a + ab * t).distance(w)
}

/// The holes under `w` (board mm, within `tol`), the last one drawn first.
pub fn hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<usize> {
    pcb.holes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, h)| {
            let (a, b) = ends_mm(h);
            dist_to_seg(w, p2(a), p2(b)) <= h.diameter.mm() / 2.0 + tol
        })
        .map(|(i, _)| i)
        .collect()
}

/// Bounding box of a hole in board millimetres.
pub fn bbox(pcb: &Pcb, i: usize) -> Option<Rect> {
    let h = pcb.holes.get(i)?;
    let (a, b) = ends_mm(h);
    let r = h.diameter.mm() / 2.0;
    Some(Rect::from_two_pos(p2(a) - vec2(r, r), p2(b) + vec2(r, r)))
}
