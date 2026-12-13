//! Schematic geometry: pin and body positions, bounding boxes and hit-testing.

use crate::model::*;
use emath::{pos2, vec2, Pos2, Rect, Vec2};

pub const F_WIRE: usize = super::obj_kind::SheetKind::Wires.idx();

pub const F_LABEL: usize = super::obj_kind::SheetKind::NetLabels.idx();

pub const F_PARAM: usize = super::obj_kind::SheetKind::Parameters.idx();

pub const F_TEXT: usize = super::obj_kind::SheetKind::Texts.idx();

pub fn rot_v(v: Vec2, r: u8) -> Vec2 {
    match r % 4 {
        0 => v,
        1 => vec2(-v.y, v.x),
        2 => -v,
        _ => vec2(v.y, -v.x),
    }
}

/// The sign pair of a placed part's mirror on its own frame: x and y flip when `mirror_x` and `mirror_y` are set.
pub fn part_flip(p: &Part) -> [f32; 2] {
    [if p.mirror_x { -1.0 } else { 1.0 }, if p.mirror_y { -1.0 } else { 1.0 }]
}

/// A point of a placed part's symbol frame (relative to the part's origin) on the sheet: mirrored, then turned.
pub fn part_local(p: &Part, v: Vec2) -> Vec2 {
    let f = part_flip(p);
    rot_v(vec2(v.x * f[0], v.y * f[1]), p.rot)
}

/// The quarter-turn count of `deg` when it is a multiple of 90 degrees.
pub fn quarter_turns(deg: f32) -> Option<u8> {
    let q = deg / 90.0;
    ((q - q.round()).abs() < 1e-4).then(|| (q.round() as i64).rem_euclid(4) as u8)
}

/// Turns `v` by `deg` degrees with the sense of `rot_v` (a quarter turn maps +x to +y).
/// Multiples of 90 use the exact quarter-turn path.
pub fn rot_deg_v(v: Vec2, deg: f32) -> Vec2 {
    match quarter_turns(deg) {
        Some(q) => rot_v(v, q),
        None => {
            let (s, c) = deg.to_radians().sin_cos();
            vec2(v.x * c - v.y * s, v.x * s + v.y * c)
        }
    }
}

pub fn p2(a: [f32; 2]) -> Pos2 {
    pos2(a[0], a[1])
}

pub fn snap(w: Pos2, g: f32) -> Pos2 {
    pos2((w.x / g).round() * g, (w.y / g).round() * g)
}

/// `snap` on the grid of `g` that passes through `origin` (the template's grid origin); the grid lines are
/// `origin + n * g`. With the origin at (0, 0) this is `snap`.
pub fn snap_to(w: Pos2, g: f32, origin: Pos2) -> Pos2 {
    origin + snap(w - origin.to_vec2(), g).to_vec2()
}

pub fn local_bbox(def: &SymbolDef) -> Rect {
    Rect::from_min_max(p2(def.bbox[0]), p2(def.bbox[1]))
}

/// Bounding box of a placed part. A part whose symbol is missing has no size: a point at its origin.
pub fn world_bbox(sheet: &Sheet, p: &Part) -> Rect {
    let c = p2(p.pos);
    let Some(def) = sheet.symbol_of(p) else {
        return Rect::from_min_size(c, Vec2::ZERO);
    };
    let b = local_bbox(&def.view(p.alt, p.part));
    let pts = [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].map(|q| c + part_local(p, q.to_vec2()));
    let mut r = Rect::from_points(&pts);
    // A power port: its name box is part of the object too (its own look moves it by the anchor, else the side it sits on).
    if sheet.is_power(p) {
        for spot in super::text_style::power_name(sheet, p) {
            let legacy = TextStyle {
                align: spot.legacy.0,
                valign: spot.legacy.1,
                ..TextStyle::default()
            };
            let style = p.name_style.as_ref().unwrap_or(&legacy);
            r = r.union(super::text_style::sheet_box(
                p2(spot.at),
                &p.value,
                super::text_style::size_or(Some(style), spot.size),
                style,
                0,
            ));
        }
    }
    r
}

/// Pin tips of a placed part in sheet coordinates: the pins of its unit (for the single-part view, every pin of
/// every part at its place in that view), in definition order.
pub fn pins_world(sheet: &Sheet, p: &Part) -> Vec<Pos2> {
    let Some(def) = sheet.symbol_of(p) else { return vec![] };
    def.view(p.alt, p.part)
        .pins
        .iter()
        .map(|pd| p2(p.pos) + part_local(p, vec2(pd.pos[0], pd.pos[1])))
        .collect()
}

pub fn label_rect(l: &NetLabel) -> Rect {
    // A styled or turned label: its text box hangs around its point by the anchor, turned with it.
    if !super::text_style::label_is_plain(l) {
        let (at, s, rot) = super::text_style::label_frame(l);
        return super::text_style::sheet_box(at, &l.text, super::text_style::size_or(Some(&s), 8.0), &s, rot);
    }
    // The box grows with the label's own size (8 units as before).
    let k = super::text_style::size_or(l.style.as_ref(), 8.0) / 8.0;
    let w = l.text.chars().count() as f32 * 5.5 * k + 2.0;
    Rect::from_min_max(pos2(l.pos[0], l.pos[1] - 10.0 * k), pos2(l.pos[0] + w, l.pos[1] + 1.0))
}

/// The corners of a rectangle in order around it (top-left, top-right, bottom-right, bottom-left).
pub fn rect_corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

pub fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t).distance(p)
}

pub fn fit_rect(offset: &mut Vec2, zoom: &mut f32, rect: Rect, bb: Rect, margin: f32) {
    let z = (rect.width() / (bb.width() + 2.0 * margin)).min(rect.height() / (bb.height() + 2.0 * margin));
    *zoom = z.clamp(0.1, 12.0);
    *offset = (rect.center() - rect.min) - bb.center().to_vec2() * *zoom;
}

/// The part of the canvas `rect` that the floating bars leave visible: `top` points kept free at the top (the tool
/// bar) and `bottom` at the bottom (the info boxes). The whole canvas when that leaves nothing.
pub fn free_rect(rect: Rect, top: f32, bottom: f32) -> Rect {
    let free = Rect::from_min_max(rect.min + Vec2::new(0.0, top), rect.max - Vec2::new(0.0, bottom));
    if free.height() >= 1.0 {
        free
    } else {
        rect
    }
}

/// `fit_rect` into the part of `rect` the floating bars leave visible (`free_rect`): `bb` is centred between the
/// tool bar and the info boxes, with equal gaps above and below. `offset` stays relative to `rect.min`.
pub fn fit_rect_inset(offset: &mut Vec2, zoom: &mut f32, rect: Rect, top: f32, bottom: f32, bb: Rect, margin: f32) {
    let free = free_rect(rect, top, bottom);
    fit_rect(offset, zoom, free, bb, margin);
    *offset += free.min - rect.min;
}
