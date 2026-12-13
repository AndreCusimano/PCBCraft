//! Point objects of a schematic sheet: junctions, No-ERC markers, ports, off-sheet connectors and
//! free text. Each one is anchored at `pos`, its electrical point, and its body grows from there.

use super::flag;
use super::geom::{p2, rot_v};
use super::text_style::body_shift;
use crate::model::*;
use emath::{pos2, vec2, Pos2, Rect, Vec2};

/// Height of a port body, in sheet units.
pub const PORT_H: f32 = 10.0;
/// Radius of a junction dot in screen pixels at zoom 1 (the same dot the wire junctions use).
pub const DOT_PX: f32 = 2.5;

/// A point of a body, given in local units (rot 0), turned by `rot` and moved to `pos`.
pub fn at(pos: [f32; 2], rot: u8, local: Vec2) -> Pos2 {
    p2(pos) + rot_v(local, rot)
}

/// Outline of a port in sheet coordinates, the flag of `flag` (shared with the sheet entries and the plots). The
/// connection point is `pos`; at rot 0 the body extends to the right by its length (`flag::port_len`: the width, never
/// shorter than the name), its left-middle square on the point. A style's anchor moves the body so that its own square
/// sits on the point instead (`text_style::body_shift`). An input points at the connected end, an output points away
/// from it, a bidirectional port at both ends, and an unspecified one is a plain box. `far` is true when the port is
/// connected at its far end (see `port_io::connected_far`), so the tips swap ends.
pub fn port_outline_at(p: &Port, far: bool) -> Vec<Pos2> {
    let (w, k) = (port_len(p), PORT_H / 2.0);
    let sh = body_shift(p.style.as_ref(), w, PORT_H);
    let tips = if far { flag::swap_tips(flag::port_tips(p.io)) } else { flag::port_tips(p.io) };
    flag::flag_points([sh.x, sh.y], [1.0, 0.0], w, k, tips)
        .into_iter()
        .map(|[x, y]| at(p.pos, p.rot, vec2(x, y)))
        .collect()
}

/// The length of a port's body as drawn.
pub fn port_len(p: &Port) -> f32 {
    flag::port_len(p.width, &p.name)
}

/// The far end of a port's body: where its length handle sits.
pub fn port_far_end(p: &Port) -> Pos2 {
    let w = port_len(p);
    at(p.pos, p.rot, vec2(w, 0.0) + body_shift(p.style.as_ref(), w, PORT_H))
}

/// The two connection points of a port: its own point `pos` and the far end of its body. A wire on either
/// end joins the port's net; a port is a connection point at both.
pub fn port_ends(p: &Port) -> [[f32; 2]; 2] {
    let f = port_far_end(p);
    [p.pos, [f.x, f.y]]
}

/// Where the name of a port is centred: the middle of its body.
pub fn port_centre(p: &Port) -> Pos2 {
    let w = port_len(p);
    at(p.pos, p.rot, vec2(w / 2.0, 0.0) + body_shift(p.style.as_ref(), w, PORT_H))
}

pub fn port_bbox(p: &Port) -> Rect {
    port_bbox_at(p, false)
}

/// The box of a port's outline with its arrow at the connected end `far` (the hit box and the selection box).
pub fn port_bbox_at(p: &Port, far: bool) -> Rect {
    Rect::from_points(&port_outline_at(p, far))
}

/// Length of an off-sheet connector body: room for its name and the two chevrons.
pub fn off_sheet_len(o: &OffSheet) -> f32 {
    (o.name.chars().count() as f32 * 5.0 + 22.0).max(26.0)
}

/// Height of an off-sheet connector body (sheet units).
pub const OFF_SHEET_H: f32 = 8.0;

/// The move of an off-sheet connector's body from its drawn-as-before place (see `body_shift`).
pub fn off_sheet_shift(o: &OffSheet) -> Vec2 {
    body_shift(o.style.as_ref(), off_sheet_len(o), OFF_SHEET_H)
}

pub fn off_sheet_outline(o: &OffSheet) -> Vec<Pos2> {
    let l = off_sheet_len(o);
    let sh = off_sheet_shift(o);
    [(0.0, 0.0), (6.0, -4.0), (l, -4.0), (l, 4.0), (6.0, 4.0)]
        .iter()
        .map(|&(x, y)| at(o.pos, o.rot, vec2(x, y) + sh))
        .collect()
}

pub fn off_sheet_bbox(o: &OffSheet) -> Rect {
    Rect::from_points(&off_sheet_outline(o))
}

/// Box of a text object in sheet units. `pos` is its bottom-left corner as displayed; odd rotations
/// stand the text up (1 reads upwards, 3 downwards).
pub fn text_rect(t: &SchText) -> Rect {
    if let Some(s) = &t.style {
        return super::text_style::sheet_box(p2(t.pos), &t.text, t.size, s, t.rot);
    }
    // The lines hang down from the point (the first line's top is one size above it); a text turned to
    // read up grows to the right, one reading down grows to the left of the point.
    let block = super::text_style::text_size(&t.text, t.size);
    let (w, h) = (block.x, block.y);
    let [x, y] = t.pos;
    match t.rot % 4 {
        1 => Rect::from_min_size(pos2(x, y - w), vec2(h, w)),
        3 => Rect::from_min_size(pos2(x + t.size - h, y - w), vec2(h, w)),
        _ => Rect::from_min_size(pos2(x, y - t.size), vec2(w, h)),
    }
}

/// Hit-testing of the point objects: a dot for junctions and No-ERC markers, a box for the rest.
pub fn near(w: Pos2, at: Pos2, tol: f32) -> bool {
    w.distance(at) <= tol
}

pub fn boxed(w: Pos2, r: Rect, tol: f32) -> bool {
    r.expand(tol * 0.5).contains(w)
}
