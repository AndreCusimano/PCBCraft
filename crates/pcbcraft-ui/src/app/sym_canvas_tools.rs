//! Edits of the symbol canvas (the Symbols document), as plain functions on a `SymbolDef`: placing pins, lines,
//! polylines, rectangles, circles, arcs, polygons and texts; hit testing and rectangle selection; moving (already
//! snapped by the caller), turning, deleting, copying and pasting; the handles of the shapes (drag a vertex, a corner,
//! a side, a radius, an arc end) and the vertices of polylines and polygons; and the undo history. Positions are in
//! the definition's own units (sub-units, 10 per U); the canvas works in U and converts at its edge.
//! An object's box covers the whole object: a pin with its number and name, a text as it is measured (`Measure`).
//! The canvas itself (`sym_canvas.rs`) draws and reads the pointer.

use crate::model::{
    legacy_align, part_letter, pin_dir_vec, pin_name_place, pin_number_place, text_anchor, text_box, text_box_turned, FillMode, PinDef, PinType, SymGraphic,
    SymStroke, SymStyle, SymbolDef, TextAlign, TextStyle, PIN_TEXT_SIZE, SUB_PER_U,
};

/// Sub-units of one U (the grid unit of the canvas).
pub const UNIT: f32 = SUB_PER_U;
/// Length of a new pin: one U.
pub const PIN_LEN: f32 = UNIT;
/// Size of a new text, in sub-units (0.6 U).
pub const TEXT_SIZE: f32 = 6.0;

/// One object of the symbol: a pin or a graphic, by its index in the definition. A segment `Seg(gi, k)` is the part of
/// the polyline `gi` from its point `k` to its point `k + 1`: a click on a polyline picks the segment under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Pin(usize),
    Graphic(usize),
    Seg(usize, usize),
}

/// The objects of a symbol that are cut, copied and pasted together.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub pins: Vec<PinDef>,
    pub graphics: Vec<SymGraphic>,
    /// Where the copied objects were (sub-units): a paste lands the same offset from the pointer.
    pub at: [f32; 2],
}

/// The size of a text as the canvas draws it. `size` is the text's size in sub-units and the result is its box
/// (width, height) in sub-units, with the text's `style`. The canvas measures the real galley (`canvas` module);
/// `Estimate` is a plain estimate, for places without a painter.
pub trait Measure {
    fn text(&self, text: &str, size: f32, style: Option<&TextStyle>) -> [f32; 2];
}

/// The estimate of a text's box: 0.6 of its size per character, 1.2 of its size high (for the tests).
#[cfg(test)]
pub struct Estimate;

#[cfg(test)]
impl Measure for Estimate {
    fn text(&self, text: &str, size: f32, _style: Option<&TextStyle>) -> [f32; 2] {
        [text.chars().count() as f32 * size * 0.6, size * 1.2]
    }
}

/// Snaps a value (sub-units) to a grid step given in U.
pub fn snap(v: f32, step_u: f32) -> f32 {
    let s = step_u * UNIT;
    (v / s).round() * s
}

/// Snaps a point (sub-units) to a grid step given in U.
pub fn snap_pt(p: [f32; 2], step_u: f32) -> [f32; 2] {
    [snap(p[0], step_u), snap(p[1], step_u)]
}

/// Whether an item still exists in the definition.
pub fn valid(def: &SymbolDef, it: Item) -> bool {
    match it {
        Item::Pin(i) => i < def.pins.len(),
        Item::Graphic(i) => i < def.graphics.len(),
        Item::Seg(gi, k) => matches!(def.graphics.get(gi), Some(SymGraphic::Polyline { pts, .. }) if k + 1 < pts.len()),
    }
}

/// The unit vector of a pin direction (0 = +x, 1 = +y, 2 = -x, 3 = -y).
pub fn dir_vec(dir: u8) -> [f32; 2] {
    pin_dir_vec(dir)
}

/// The smallest pin number (as text, from 1) that no pin of the symbol has.
pub fn next_pin_number(def: &SymbolDef) -> String {
    (1..)
        .map(|n| n.to_string())
        .find(|n| !def.pins.iter().any(|p| &p.number == n))
        .unwrap_or_default()
}

/// A new pin with its tip at `at`, pointing its body to +x, numbered next. Its number is shown, its name is not.
#[cfg(test)]
pub fn new_pin(def: &SymbolDef, at: [f32; 2]) -> PinDef {
    new_pin_dir(def, at, 0)
}

/// `new_pin` pointing its body in direction `dir` (0 = +x, 1 = +y, 2 = -x, 3 = -y).
pub fn new_pin_dir(def: &SymbolDef, at: [f32; 2], dir: u8) -> PinDef {
    PinDef {
        number: next_pin_number(def),
        name: String::new(),
        ptype: PinType::Passive,
        pos: at,
        len: PIN_LEN,
        dir: dir % 4,
        show_number: true,
        show_name: false,
        part: 0,
    }
}

/// Places a pin at `at`. Pins are the only objects that must sit on whole U (the caller snaps them).
#[cfg(test)]
pub fn add_pin(def: &mut SymbolDef, at: [f32; 2]) -> Item {
    add_pin_dir(def, at, 0)
}

/// Places a pin at `at` pointing its body in direction `dir`.
pub fn add_pin_dir(def: &mut SymbolDef, at: [f32; 2], dir: u8) -> Item {
    let p = new_pin_dir(def, at, dir);
    def.pins.push(p);
    Item::Pin(def.pins.len() - 1)
}

/// The style of a new closed shape: filled with the body colour, like the symbols of the library.
fn closed_style() -> SymStyle {
    SymStyle {
        fill: Some(FillMode::Body),
        ..SymStyle::default()
    }
}

/// Adds a line from `a` to `b` (sub-units).
pub fn add_line(def: &mut SymbolDef, a: [f32; 2], b: [f32; 2]) -> Item {
    def.graphics.push(SymGraphic::Line {
        a,
        b,
        stroke: SymStroke::Line,
        style: SymStyle::default(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds a polyline through `pts`.
pub fn add_polyline(def: &mut SymbolDef, pts: Vec<[f32; 2]>) -> Item {
    def.graphics.push(SymGraphic::Polyline {
        pts,
        stroke: SymStroke::Line,
        style: SymStyle::default(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds a filled polygon through `pts` (the Line tool closes an unfilled one, `add_closed_line`).
#[cfg(test)]
pub fn add_polygon(def: &mut SymbolDef, pts: Vec<[f32; 2]>) -> Item {
    def.graphics.push(SymGraphic::Polygon {
        pts,
        filled: true,
        style: closed_style(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds a rectangle with corners `a` and `b`, whatever their order.
pub fn add_rect(def: &mut SymbolDef, a: [f32; 2], b: [f32; 2]) -> Item {
    let min = [a[0].min(b[0]), a[1].min(b[1])];
    let max = [a[0].max(b[0]), a[1].max(b[1])];
    def.graphics.push(SymGraphic::Rect {
        min,
        max,
        filled: true,
        r: 0.0,
        style: closed_style(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds an ellipse with centre `c` and radii `r` (sub-units), filled with the body colour like a circle.
pub fn add_ellipse(def: &mut SymbolDef, c: [f32; 2], r: [f32; 2]) -> Item {
    def.graphics.push(SymGraphic::Ellipse {
        c,
        r,
        filled: true,
        style: closed_style(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// The parametric angle (degrees) of the point `p` on the ellipse of centre `c` and radii `r`, as the schematic's
/// elliptical arc tool takes it (`sheet::obj_ops::ell_angle`).
pub fn ell_angle(p: [f32; 2], c: [f32; 2], r: [f32; 2]) -> f32 {
    crate::sheet::ell_angle(eframe::egui::pos2(p[0], p[1]), eframe::egui::pos2(c[0], c[1]), r)
}

/// The elliptical arc of centre `c` and radii `r` from the point `s` to the point `e`, counter-clockwise in the
/// symbol's axes (as `arc_through`). None when a radius is zero.
pub fn ell_arc_through(c: [f32; 2], r: [f32; 2], s: [f32; 2], e: [f32; 2]) -> Option<SymGraphic> {
    if r[0] < 1e-3 || r[1] < 1e-3 {
        return None;
    }
    let start = ell_angle(s, c, r);
    let sweep = (ell_angle(e, c, r) - start).rem_euclid(360.0);
    if sweep < 1e-3 {
        return None;
    }
    Some(SymGraphic::EllArc {
        c,
        r,
        start_deg: start,
        end_deg: start + sweep,
        style: SymStyle::default(),
    })
}

/// Adds a Bezier chain through the points `pts` (its complete segments: 4 points, then 3 per segment, see
/// `bezier_len`). None when there is no complete segment.
pub fn add_bezier(def: &mut SymbolDef, pts: &[[f32; 2]]) -> Option<Item> {
    let n = crate::model::bezier_len(pts.len());
    if n < 4 {
        return None;
    }
    def.graphics.push(SymGraphic::Bezier {
        pts: pts[..n].to_vec(),
        style: SymStyle::default(),
    });
    Some(Item::Graphic(def.graphics.len() - 1))
}

/// Adds an open line through `pts`: a plain line for two points, a polyline for more. None for fewer than two.
pub fn add_open_line(def: &mut SymbolDef, pts: Vec<[f32; 2]>) -> Option<Item> {
    match pts.as_slice() {
        [] | [_] => None,
        [a, b] => Some(add_line(def, *a, *b)),
        _ => Some(add_polyline(def, pts)),
    }
}

/// Adds a polyline through `pts` closed back to its first point, not filled (a polyline closed on its start).
pub fn add_closed_line(def: &mut SymbolDef, pts: Vec<[f32; 2]>) -> Item {
    def.graphics.push(SymGraphic::Polygon {
        pts,
        filled: false,
        style: SymStyle::default(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds a circle with centre `c` and radius `r`.
pub fn add_circle(def: &mut SymbolDef, c: [f32; 2], r: f32) -> Item {
    def.graphics.push(SymGraphic::Circle {
        c,
        r,
        filled: true,
        style: closed_style(),
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// The arc through three points: centre `c`, start `s` (its radius) and end `e`, drawn counter-clockwise (in the
/// symbol's axes) from `s` to `e`. None when the points do not make an arc.
pub fn arc_through(c: [f32; 2], s: [f32; 2], e: [f32; 2]) -> Option<SymGraphic> {
    let r = dist(s, c);
    if r < 1e-3 {
        return None;
    }
    let a0 = angle_of(c, s);
    let sweep = (angle_of(c, e) - a0).rem_euclid(360.0);
    if sweep < 1e-3 {
        return None;
    }
    Some(SymGraphic::Arc {
        c,
        r,
        start_deg: a0,
        end_deg: a0 + sweep,
        style: SymStyle::default(),
    })
}

/// Adds an arc through three points (see `arc_through`); None when the points do not make one.
pub fn add_arc(def: &mut SymbolDef, c: [f32; 2], s: [f32; 2], e: [f32; 2]) -> Option<Item> {
    let g = arc_through(c, s, e)?;
    def.graphics.push(g);
    Some(Item::Graphic(def.graphics.len() - 1))
}

/// Adds a text at `at`, reading `text`, with its left side at the point, turned `rot` quarter turns about it.
pub fn add_text(def: &mut SymbolDef, at: [f32; 2], text: &str, rot: u8) -> Item {
    def.graphics.push(SymGraphic::Text {
        pos: at,
        text: text.into(),
        size: TEXT_SIZE,
        align: TextAlign::LeftCenter,
        style: None,
        part: 0,
        rot,
        upright: false,
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Distance from `q` to the segment `a`..`b`.
fn seg_dist(q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    dist(q, seg_proj(q, a, b))
}

/// The point of the segment `a`..`b` nearest to `q`.
fn seg_proj(q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1e-9 {
        0.0
    } else {
        (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    [a[0] + t * dx, a[1] + t * dy]
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The angle (degrees, counter-clockwise in the symbol's axes) of the point `p` seen from `c`.
fn angle_of(c: [f32; 2], p: [f32; 2]) -> f32 {
    (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees()
}

/// Even-odd test: is `q` inside the closed polygon `pts`?
fn inside(pts: &[[f32; 2]], q: [f32; 2]) -> bool {
    let mut inside = false;
    let n = pts.len();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + n - 1) % n]);
        if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// The corners of a rectangle, in order: bottom-left, bottom-right, top-right, top-left (by the page's axes).
fn corners(min: [f32; 2], max: [f32; 2]) -> [[f32; 2]; 4] {
    [min, [max[0], min[1]], max, [min[0], max[1]]]
}

/// The smallest box (min, max) around some points. None for no points.
fn box_of(pts: &[[f32; 2]]) -> Option<([f32; 2], [f32; 2])> {
    let first = *pts.first()?;
    let mn = pts.iter().fold(first, |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
    let mx = pts.iter().fold(first, |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
    Some((mn, mx))
}

/// Distance from `q` to the box `pts` (zero inside it).
fn box_dist(q: [f32; 2], pts: &[[f32; 2]]) -> f32 {
    let Some((mn, mx)) = box_of(pts) else { return f32::MAX };
    let dx = (mn[0] - q[0]).max(0.0).max(q[0] - mx[0]);
    let dy = (mn[1] - q[1]).max(0.0).max(q[1] - mx[1]);
    (dx * dx + dy * dy).sqrt()
}

/// The box of a pin's number and of its name as the canvas draws them (only the shown ones with text).
fn pin_label_boxes(p: &PinDef, m: &dyn Measure) -> Vec<[[f32; 2]; 4]> {
    let mut out = vec![];
    if p.show_number && !p.number.is_empty() {
        let pl = pin_number_place(p, 0);
        let s = m.text(&p.number, PIN_TEXT_SIZE, None);
        out.push(text_box(pl.at, s, pl.align, pl.valign, pl.turned));
    }
    if p.show_name && !p.name.is_empty() {
        let pl = pin_name_place(p, 0);
        let s = m.text(&p.name, PIN_TEXT_SIZE, None);
        out.push(text_box(pl.at, s, pl.align, pl.valign, pl.turned));
    }
    out
}

/// The box of a graphic text as drawn: `{value}` is the symbol's default value.
fn text_graphic_box(g: &SymGraphic, value: &str, m: &dyn Measure) -> Option<[[f32; 2]; 4]> {
    let SymGraphic::Text {
        pos,
        text,
        size,
        align,
        style,
        rot,
        ..
    } = g
    else {
        return None;
    };
    let shown = text.replace("{value}", value);
    let s = m.text(&shown, *size, style.as_ref());
    let (h, v) = text_anchor(*align, style.as_ref());
    Some(text_box_turned(*pos, s, h, v, *rot))
}

/// The points that bound a pin as drawn: its tip, the end of its line, and the corners of its number and name.
fn pin_points(p: &PinDef, m: &dyn Measure) -> Vec<[f32; 2]> {
    let d = dir_vec(p.dir);
    let mut pts = vec![p.pos, [p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]];
    for b in pin_label_boxes(p, m) {
        pts.extend(b);
    }
    pts
}

/// Distance from `q` to a pin: to the box that holds its line, its number and its name (zero inside it). The
/// selection outline of the canvas is this same box, so a click anywhere in the outline takes the pin.
fn pin_dist(p: &PinDef, q: [f32; 2], m: &dyn Measure) -> f32 {
    box_dist(q, &pin_points(p, m))
}

/// Distance from `q` to a graphic (its outline; a filled shape also counts its inside as touched).
fn graphic_dist(g: &SymGraphic, q: [f32; 2], value: &str, m: &dyn Measure) -> f32 {
    match g {
        SymGraphic::Line { a, b, .. } => seg_dist(q, *a, *b),
        SymGraphic::Polyline { pts, .. } => pts.windows(2).map(|w| seg_dist(q, w[0], w[1])).fold(f32::MAX, f32::min),
        SymGraphic::Polygon { pts, filled, style } => {
            let edge = (0..pts.len()).map(|i| seg_dist(q, pts[i], pts[(i + 1) % pts.len()])).fold(f32::MAX, f32::min);
            if style.fill_mode(*filled) != FillMode::None && inside(pts, q) {
                return 0.0;
            }
            edge
        }
        SymGraphic::Rect { min, max, filled, style, .. } => {
            if let Some((pts, _)) = g.curve_outline() {
                return outline_dist(&pts, true, style.fill_mode(*filled) != FillMode::None, q);
            }
            let cs = corners(*min, *max);
            let edge = (0..4).map(|i| seg_dist(q, cs[i], cs[(i + 1) % 4])).fold(f32::MAX, f32::min);
            if style.fill_mode(*filled) != FillMode::None && q[0] >= min[0] && q[0] <= max[0] && q[1] >= min[1] && q[1] <= max[1] {
                return 0.0;
            }
            edge
        }
        SymGraphic::Circle { c, r, filled, style } => {
            let d = dist(q, *c);
            if style.fill_mode(*filled) != FillMode::None && d <= *r {
                0.0
            } else {
                (d - r).abs()
            }
        }
        SymGraphic::Arc { .. } => {
            let pts = arc_points(g);
            pts.windows(2).map(|w| seg_dist(q, w[0], w[1])).fold(f32::MAX, f32::min)
        }
        SymGraphic::Ellipse { filled, style, .. } => {
            let pts = g.curve_outline().map_or(vec![], |(p, _)| p);
            outline_dist(&pts, true, style.fill_mode(*filled) != FillMode::None, q)
        }
        SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. } => outline_dist(&g.curve_outline().map_or(vec![], |(p, _)| p), false, false, q),
        SymGraphic::Text { .. } => text_graphic_box(g, value, m).map_or(f32::MAX, |b| box_dist(q, &b)),
    }
}

/// Distance from `q` to the outline `pts` (closed back to its start when `closed`); zero inside a filled closed one.
fn outline_dist(pts: &[[f32; 2]], closed: bool, filled: bool, q: [f32; 2]) -> f32 {
    if pts.is_empty() {
        return f32::MAX;
    }
    if closed && filled && inside(pts, q) {
        return 0.0;
    }
    let n = pts.len();
    let segs = if closed { n } else { n - 1 };
    (0..segs).map(|i| seg_dist(q, pts[i], pts[(i + 1) % n])).fold(dist(q, pts[0]), f32::min)
}

/// The path a selected object is outlined along (sub-units) and whether it closes: a line or polyline its points, a
/// polygon and a rectangle their outline, a circle and an arc their curve, a pin its line from the tip. None for a
/// text (outlined by its box).
pub fn outline_path(def: &SymbolDef, it: Item) -> Option<(Vec<[f32; 2]>, bool)> {
    match it {
        Item::Pin(i) => {
            let p = def.pins.get(i)?;
            let d = match p.dir % 4 {
                0 => [1.0, 0.0],
                1 => [0.0, 1.0],
                2 => [-1.0, 0.0],
                _ => [0.0, -1.0],
            };
            Some((vec![p.pos, [p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]], false))
        }
        Item::Graphic(i) => match def.graphics.get(i)? {
            SymGraphic::Line { a, b, .. } => Some((vec![*a, *b], false)),
            SymGraphic::Polyline { pts, .. } => Some((pts.clone(), false)),
            SymGraphic::Polygon { pts, .. } => Some((pts.clone(), true)),
            g @ SymGraphic::Rect { min, max, .. } => Some(g.curve_outline().unwrap_or_else(|| (corners(*min, *max).to_vec(), true))),
            g @ (SymGraphic::Ellipse { .. } | SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. }) => g.curve_outline(),
            SymGraphic::Circle { c, r, .. } => {
                const STEPS: usize = 48;
                Some((
                    (0..STEPS)
                        .map(|k| {
                            let a = std::f32::consts::TAU * k as f32 / STEPS as f32;
                            [c[0] + r * a.cos(), c[1] + r * a.sin()]
                        })
                        .collect(),
                    true,
                ))
            }
            g @ SymGraphic::Arc { .. } => Some((arc_points(g), false)),
            SymGraphic::Text { .. } => None,
        },
        Item::Seg(gi, k) => match def.graphics.get(gi)? {
            SymGraphic::Polyline { pts, .. } => Some((vec![*pts.get(k)?, *pts.get(k + 1)?], false)),
            _ => None,
        },
    }
}

/// The points of an arc, from its start to its end (sampled: the arc is short in a symbol).
pub fn arc_points(g: &SymGraphic) -> Vec<[f32; 2]> {
    let SymGraphic::Arc { c, r, start_deg, end_deg, .. } = g else { return vec![] };
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|i| {
            let a = (start_deg + (end_deg - start_deg) * i as f32 / STEPS as f32).to_radians();
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// The object under `q` (sub-units) within `tol`; pins win over graphics, the top-most graphic wins.
#[cfg(test)]
pub fn hit(def: &SymbolDef, q: [f32; 2], tol: f32, m: &dyn Measure) -> Option<Item> {
    hit_where(def, q, tol, m, |_| true)
}

/// `hit` among the objects `ok` accepts (the canvas takes only the objects of the part it shows). A polyline is hit
/// on its nearest segment (`Item::Seg`); the other graphics are whole.
pub fn hit_where(def: &SymbolDef, q: [f32; 2], tol: f32, m: &dyn Measure, ok: impl Fn(Item) -> bool) -> Option<Item> {
    for (i, p) in def.pins.iter().enumerate().rev() {
        if pin_dist(p, q, m) <= tol && ok(Item::Pin(i)) {
            return Some(Item::Pin(i));
        }
    }
    for (i, g) in def.graphics.iter().enumerate().rev() {
        if let SymGraphic::Polyline { pts, .. } = g {
            if let Some((k, d)) = nearest_seg(pts, q) {
                if d <= tol && ok(Item::Seg(i, k)) {
                    return Some(Item::Seg(i, k));
                }
            }
        } else if graphic_dist(g, q, &def.default_value, m) <= tol && ok(Item::Graphic(i)) {
            return Some(Item::Graphic(i));
        }
    }
    None
}

/// The objects lying inside the rectangle `mn`..`mx` (sub-units): those whose whole box (`item_bounds`) is inside.
#[cfg(test)]
pub fn in_rect(def: &SymbolDef, mn: [f32; 2], mx: [f32; 2], m: &dyn Measure) -> Vec<Item> {
    in_rect_where(def, mn, mx, m, |_| true)
}

/// `in_rect` among the objects `ok` accepts.
pub fn in_rect_where(def: &SymbolDef, mn: [f32; 2], mx: [f32; 2], m: &dyn Measure, ok: impl Fn(Item) -> bool) -> Vec<Item> {
    let inn = |p: [f32; 2]| p[0] >= mn[0] && p[0] <= mx[0] && p[1] >= mn[1] && p[1] <= mx[1];
    let all = (0..def.pins.len()).map(Item::Pin).chain((0..def.graphics.len()).map(Item::Graphic));
    all.filter(|it| ok(*it) && item_points(def, *it, m).is_some_and(|pts| pts.iter().all(|p| inn(*p))))
        .collect()
}

/// The points that define a graphic (its corners, vertices, the sampled arc, a text's box; a circle its box).
fn points_of(g: &SymGraphic, value: &str, m: &dyn Measure) -> Vec<[f32; 2]> {
    match g {
        SymGraphic::Line { a, b, .. } => vec![*a, *b],
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.clone(),
        SymGraphic::Rect { min, max, .. } => corners(*min, *max).to_vec(),
        SymGraphic::Circle { c, r, .. } => vec![[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]],
        SymGraphic::Arc { .. } => arc_points(g),
        SymGraphic::Ellipse { .. } | SymGraphic::EllArc { .. } | SymGraphic::Bezier { .. } => g.curve_outline().map_or(vec![], |(p, _)| p),
        SymGraphic::Text { .. } => text_graphic_box(g, value, m).map_or(vec![], |b| b.to_vec()),
    }
}

/// The points that bound one object (sub-units): a pin's tip, body end and its number and name boxes; a graphic's
/// points. None when the object does not exist.
fn item_points(def: &SymbolDef, it: Item, m: &dyn Measure) -> Option<Vec<[f32; 2]>> {
    match it {
        Item::Pin(i) => Some(pin_points(def.pins.get(i)?, m)),
        Item::Graphic(i) => {
            let g = def.graphics.get(i)?;
            Some(points_of(g, &def.default_value, m))
        }
        Item::Seg(gi, k) => match def.graphics.get(gi)? {
            SymGraphic::Polyline { pts, .. } => Some(vec![*pts.get(k)?, *pts.get(k + 1)?]),
            _ => None,
        },
    }
}

/// The box of everything in the symbol (sub-units): every object's box. None when it is empty.
pub fn bounds(def: &SymbolDef, m: &dyn Measure) -> Option<([f32; 2], [f32; 2])> {
    bounds_where(def, m, |_| true)
}

/// `bounds` of the objects `ok` accepts.
pub fn bounds_where(def: &SymbolDef, m: &dyn Measure, ok: impl Fn(Item) -> bool) -> Option<([f32; 2], [f32; 2])> {
    let mut pts: Vec<[f32; 2]> = vec![];
    for it in (0..def.pins.len()).map(Item::Pin).chain((0..def.graphics.len()).map(Item::Graphic)) {
        if ok(it) {
            pts.extend(item_points(def, it, m).unwrap_or_default());
        }
    }
    box_of(&pts)
}

/// The box (corners, sub-units, in order around the text) and the anchor of a graphic text as drawn; None for the
/// other items (a pin's number and name are not selected apart from the pin).
pub fn text_outline(def: &SymbolDef, it: Item, m: &dyn Measure) -> Option<([[f32; 2]; 4], [f32; 2])> {
    let Item::Graphic(i) = it else { return None };
    let g = def.graphics.get(i)?;
    let SymGraphic::Text { pos, .. } = g else { return None };
    Some((text_graphic_box(g, &def.default_value, m)?, *pos))
}

/// The box of one object (sub-units), its number and name included; None when it does not exist.
pub fn item_bounds(def: &SymbolDef, it: Item, m: &dyn Measure) -> Option<([f32; 2], [f32; 2])> {
    box_of(&item_points(def, it, m)?)
}

/// The centre of the box of the items (sub-units); None for no items.
pub fn centre(def: &SymbolDef, items: &[Item], m: &dyn Measure) -> Option<[f32; 2]> {
    let boxes: Vec<([f32; 2], [f32; 2])> = items.iter().filter_map(|it| item_bounds(def, *it, m)).collect();
    let first = boxes.first()?;
    let mn = boxes.iter().fold(first.0, |m, b| [m[0].min(b.0[0]), m[1].min(b.0[1])]);
    let mx = boxes.iter().fold(first.1, |m, b| [m[0].max(b.1[0]), m[1].max(b.1[1])]);
    Some([(mn[0] + mx[0]) / 2.0, (mn[1] + mx[1]) / 2.0])
}

/// The point Space turns the items about: the anchor of a lone text (it turns about its own anchor), else the
/// centre of the items' box (as `centre`).
pub fn turn_centre(def: &SymbolDef, items: &[Item], m: &dyn Measure) -> Option<[f32; 2]> {
    match items {
        [Item::Graphic(i)] => match def.graphics.get(*i) {
            Some(SymGraphic::Text { pos, .. }) => Some(*pos),
            _ => centre(def, items, m),
        },
        _ => centre(def, items, m),
    }
}

/// Moves the items by `d` (sub-units; the caller snaps it).
pub fn move_items(def: &mut SymbolDef, items: &[Item], d: [f32; 2]) {
    let shift = |p: &mut [f32; 2]| {
        p[0] += d[0];
        p[1] += d[1];
    };
    for it in items {
        match *it {
            Item::Pin(i) => {
                if let Some(p) = def.pins.get_mut(i) {
                    shift(&mut p.pos);
                }
            }
            Item::Graphic(i) => {
                if let Some(g) = def.graphics.get_mut(i) {
                    move_graphic(g, &shift);
                }
            }
            Item::Seg(..) => {}
        }
    }
    for (gi, v) in seg_vertices(items) {
        if let Some(SymGraphic::Polyline { pts, .. }) = def.graphics.get_mut(gi) {
            if let Some(p) = pts.get_mut(v) {
                shift(p);
            }
        }
    }
}

/// The vertices (graphic, point index) that the segments among `items` move or turn, each once. A polyline that is
/// selected whole moves as a graphic, so its segments add nothing.
fn seg_vertices(items: &[Item]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = vec![];
    for it in items {
        let Item::Seg(gi, k) = *it else { continue };
        if items.contains(&Item::Graphic(gi)) {
            continue;
        }
        for v in [k, k + 1] {
            if !out.contains(&(gi, v)) {
                out.push((gi, v));
            }
        }
    }
    out
}

fn move_graphic(g: &mut SymGraphic, shift: &dyn Fn(&mut [f32; 2])) {
    match g {
        SymGraphic::Line { a, b, .. } => {
            shift(a);
            shift(b);
        }
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.iter_mut().for_each(shift),
        SymGraphic::Rect { min, max, .. } => {
            shift(min);
            shift(max);
        }
        SymGraphic::Circle { c, .. } | SymGraphic::Arc { c, .. } | SymGraphic::Ellipse { c, .. } | SymGraphic::EllArc { c, .. } => shift(c),
        SymGraphic::Bezier { pts, .. } => pts.iter_mut().for_each(shift),
        SymGraphic::Text { pos, .. } => shift(pos),
    }
}

/// A counter-clockwise quarter turn of `p` about `c`, as seen on the screen (y points down, so +x goes to -y).
fn turn(p: [f32; 2], c: [f32; 2]) -> [f32; 2] {
    [c[0] + (p[1] - c[1]), c[1] - (p[0] - c[0])]
}

/// One Space turn of a pin direction (0 = +x, 1 = +y, 2 = -x, 3 = -y, screen sense): counter-clockwise, so
/// the direction minus one quarter.
pub fn turn_pin_dir(dir: u8) -> u8 {
    (dir + 3) % 4
}

/// Turns the items (Space) a quarter turn counter-clockwise: graphics about `c`; a pin keeps its tip and
/// changes its direction.
pub fn rotate_items(def: &mut SymbolDef, items: &[Item], c: [f32; 2]) {
    for it in items {
        match *it {
            Item::Pin(i) => {
                if let Some(p) = def.pins.get_mut(i) {
                    p.dir = turn_pin_dir(p.dir);
                }
            }
            Item::Graphic(i) => {
                if let Some(g) = def.graphics.get_mut(i) {
                    turn_graphic(g, c);
                }
            }
            Item::Seg(..) => {}
        }
    }
    for (gi, v) in seg_vertices(items) {
        if let Some(SymGraphic::Polyline { pts, .. }) = def.graphics.get_mut(gi) {
            if let Some(p) = pts.get_mut(v) {
                *p = turn(*p, c);
            }
        }
    }
}

fn turn_graphic(g: &mut SymGraphic, c: [f32; 2]) {
    match g {
        SymGraphic::Line { a, b, .. } => {
            *a = turn(*a, c);
            *b = turn(*b, c);
        }
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.iter_mut().for_each(|p| *p = turn(*p, c)),
        SymGraphic::Rect { min, max, .. } => {
            let cs = corners(*min, *max).map(|p| turn(p, c));
            let mn = cs.iter().fold(cs[0], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
            let mx = cs.iter().fold(cs[0], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
            *min = mn;
            *max = mx;
        }
        SymGraphic::Circle { c: cc, .. } => *cc = turn(*cc, c),
        // Angles run clockwise on the screen (y down): a counter-clockwise turn subtracts a quarter.
        SymGraphic::Arc { c: cc, start_deg, end_deg, .. } => {
            *cc = turn(*cc, c);
            *start_deg -= 90.0;
            *end_deg -= 90.0;
        }
        // An ellipse turned a quarter swaps its radii; an elliptical arc also takes a quarter off its parametric
        // angles, as a circular arc does.
        SymGraphic::Ellipse { c: cc, r, .. } => {
            *cc = turn(*cc, c);
            r.swap(0, 1);
        }
        SymGraphic::EllArc {
            c: cc, r, start_deg, end_deg, ..
        } => {
            *cc = turn(*cc, c);
            r.swap(0, 1);
            *start_deg -= 90.0;
            *end_deg -= 90.0;
        }
        SymGraphic::Bezier { pts, .. } => pts.iter_mut().for_each(|p| *p = turn(*p, c)),
        // The text keeps its anchor turn about `c` like any point; its own turn is about that anchor.
        SymGraphic::Text { pos, rot, .. } => {
            *pos = turn(*pos, c);
            *rot = crate::model::turn_ccw_rot(*rot);
        }
    }
}

/// The pieces of a polyline with points `pts` left when its segments `cut` are removed: each piece is its points in
/// order (two or more), and consecutive kept segments make one piece.
fn pieces_without(pts: &[[f32; 2]], cut: &[usize]) -> Vec<Vec<[f32; 2]>> {
    let mut out: Vec<Vec<[f32; 2]>> = vec![];
    let mut cur: Option<Vec<[f32; 2]>> = None;
    for k in 0..pts.len().saturating_sub(1) {
        if cut.contains(&k) {
            out.extend(cur.take());
        } else {
            match cur.as_mut() {
                Some(p) => p.push(pts[k + 1]),
                None => cur = Some(vec![pts[k], pts[k + 1]]),
            }
        }
    }
    out.extend(cur);
    out
}

/// A polyline of `pts` with the look of `stroke` and `style`: a line when it has two points only.
fn piece_graphic(pts: Vec<[f32; 2]>, stroke: SymStroke, style: SymStyle) -> SymGraphic {
    match pts.as_slice() {
        [a, b] => SymGraphic::Line { a: *a, b: *b, stroke, style },
        _ => SymGraphic::Polyline { pts, stroke, style },
    }
}

/// Deletes the items (pins and graphics, by index, from the back so the others keep theirs). A segment cuts its
/// polyline: the pieces left stay (the first in place, the others added at the end); a piece of one segment is a line;
/// a polyline with no segment left is removed.
pub fn delete_items(def: &mut SymbolDef, items: &[Item]) {
    let mut pins: Vec<usize> = items.iter().filter_map(|it| if let Item::Pin(i) = it { Some(*i) } else { None }).collect();
    let mut graphics: Vec<usize> = items.iter().filter_map(|it| if let Item::Graphic(i) = it { Some(*i) } else { None }).collect();
    let mut segs: Vec<(usize, usize)> = items
        .iter()
        .filter_map(|it| if let Item::Seg(gi, k) = it { Some((*gi, *k)) } else { None })
        .collect();
    pins.sort_unstable();
    pins.dedup();
    graphics.sort_unstable();
    graphics.dedup();
    segs.sort_unstable();
    segs.dedup();
    let (np, ng) = (def.pins.len(), def.graphics.len());
    let mut cut_gis: Vec<usize> = segs.iter().map(|(gi, _)| *gi).filter(|gi| *gi < ng).collect();
    cut_gis.dedup();
    for gi in cut_gis {
        if graphics.contains(&gi) {
            continue;
        }
        let cut: Vec<usize> = segs.iter().filter(|(g, _)| *g == gi).map(|(_, k)| *k).collect();
        let Some(SymGraphic::Polyline { pts, stroke, style }) = def.graphics.get(gi).cloned() else {
            continue;
        };
        let mut pieces = pieces_without(&pts, &cut).into_iter();
        match pieces.next() {
            Some(first) => {
                def.graphics[gi] = piece_graphic(first, stroke, style.clone());
                def.graphics.extend(pieces.map(|p| piece_graphic(p, stroke, style.clone())));
            }
            None => graphics.push(gi),
        }
    }
    for i in pins.into_iter().rev().filter(|i| *i < np) {
        def.pins.remove(i);
    }
    for i in graphics.into_iter().rev().filter(|i| *i < ng) {
        def.graphics.remove(i);
    }
}

/// Copies the items (the pins and graphics, and the point they are measured from). A segment is copied as a line.
pub fn copy_items(def: &SymbolDef, items: &[Item], m: &dyn Measure) -> Clip {
    let mut clip = Clip::default();
    for it in items {
        match *it {
            Item::Pin(i) => clip.pins.extend(def.pins.get(i).cloned()),
            Item::Graphic(i) => clip.graphics.extend(def.graphics.get(i).cloned()),
            Item::Seg(gi, k) => {
                if let Some(SymGraphic::Polyline { pts, stroke, style }) = def.graphics.get(gi) {
                    if let (Some(a), Some(b)) = (pts.get(k), pts.get(k + 1)) {
                        clip.graphics.push(SymGraphic::Line {
                            a: *a,
                            b: *b,
                            stroke: *stroke,
                            style: style.clone(),
                        });
                    }
                }
            }
        }
    }
    let part = SymbolDef {
        pins: clip.pins.clone(),
        graphics: clip.graphics.clone(),
        default_value: def.default_value.clone(),
        ..empty_def()
    };
    clip.at = bounds(&part, m).map_or([0.0, 0.0], |(mn, _)| mn);
    clip
}

fn empty_def() -> SymbolDef {
    SymbolDef {
        name: String::new(),
        description: String::new(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[0.0, 0.0], [0.0, 0.0]],
        pins: vec![],
        graphics: vec![],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

/// Pastes a copy with its top-left point `d` away from where it was copied. A pin keeps its number when no pin of the
/// symbol has it; a pin whose number is taken (the copy's own original, or another pin) gets the next free number.
pub fn paste(def: &mut SymbolDef, clip: &Clip, d: [f32; 2]) -> Vec<Item> {
    let mut items = vec![];
    for p in &clip.pins {
        let mut p = p.clone();
        p.pos = [p.pos[0] + d[0], p.pos[1] + d[1]];
        if def.pins.iter().any(|q| q.number == p.number) {
            p.number = next_pin_number(def);
        }
        def.pins.push(p);
        items.push(Item::Pin(def.pins.len() - 1));
    }
    for g in &clip.graphics {
        let mut g = g.clone();
        move_graphic(&mut g, &|p: &mut [f32; 2]| {
            p[0] += d[0];
            p[1] += d[1];
        });
        def.graphics.push(g);
        items.push(Item::Graphic(def.graphics.len() - 1));
    }
    items
}

/// Sets the number of pin `i`; refused when it is empty or another pin has it.
pub fn set_pin_number(def: &mut SymbolDef, i: usize, number: &str) -> Result<(), String> {
    let number = number.trim();
    if number.is_empty() {
        return Err("A pin needs a number".into());
    }
    if def.pins.iter().enumerate().any(|(k, p)| k != i && p.number == number) {
        return Err(format!("Another pin is number {number}"));
    }
    if let Some(p) = def.pins.get_mut(i) {
        p.number = number.to_string();
    }
    Ok(())
}

/// Sets the fill of a closed shape: its mode, and the older `filled` flag that goes with it.
pub fn set_fill(g: &mut SymGraphic, mode: FillMode) {
    match g {
        SymGraphic::Polygon { filled, style, .. }
        | SymGraphic::Rect { filled, style, .. }
        | SymGraphic::Circle { filled, style, .. }
        | SymGraphic::Ellipse { filled, style, .. } => {
            style.fill = Some(mode);
            *filled = mode != FillMode::None;
        }
        _ => {}
    }
}

/// A point the pointer drags to change a selected shape. The `usize` of `Vertex`, `Corner` and `Side` is the index of
/// the point (see `handles`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// A vertex of a line (0 and 1), of a polyline or of a polygon.
    Vertex(usize),
    /// A corner of a rectangle, in the order of `corners`.
    Corner(usize),
    /// The middle of a side of a rectangle: 0 = the bottom side, 1 = right, 2 = top, 3 = left (the bottom and top are
    /// the sides of the smaller and larger y).
    Side(usize),
    /// The centre of a circle or an arc.
    Centre,
    /// The radius of a circle (on its right) or of an arc (at the middle of its sweep).
    Radius,
    /// The start point of an arc.
    Start,
    /// The end point of an arc.
    End,
    /// The x radius of an ellipse or an elliptical arc (on its right).
    RadiusX,
    /// The y radius of an ellipse or an elliptical arc (below its centre, +y).
    RadiusY,
}

/// The handles of graphic `gi` with their places (sub-units): none for pins and texts.
pub fn handles(def: &SymbolDef, gi: usize) -> Vec<(Handle, [f32; 2])> {
    let Some(g) = def.graphics.get(gi) else { return vec![] };
    match g {
        SymGraphic::Line { a, b, .. } => vec![(Handle::Vertex(0), *a), (Handle::Vertex(1), *b)],
        SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.iter().enumerate().map(|(i, p)| (Handle::Vertex(i), *p)).collect(),
        SymGraphic::Rect { min, max, .. } => {
            let cs = corners(*min, *max);
            let mut out: Vec<(Handle, [f32; 2])> = cs.iter().enumerate().map(|(i, p)| (Handle::Corner(i), *p)).collect();
            for i in 0..4 {
                let (a, b) = (cs[i], cs[(i + 1) % 4]);
                out.push((Handle::Side(i), [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]));
            }
            out
        }
        SymGraphic::Circle { c, r, .. } => vec![(Handle::Centre, *c), (Handle::Radius, [c[0] + r, c[1]])],
        SymGraphic::Arc { c, r, start_deg, end_deg, .. } => {
            let at = |deg: f32| {
                let a = deg.to_radians();
                [c[0] + r * a.cos(), c[1] + r * a.sin()]
            };
            vec![
                (Handle::Centre, *c),
                (Handle::Start, at(*start_deg)),
                (Handle::End, at(*end_deg)),
                (Handle::Radius, at((start_deg + end_deg) / 2.0)),
            ]
        }
        SymGraphic::Ellipse { c, r, .. } => vec![
            (Handle::Centre, *c),
            (Handle::RadiusX, [c[0] + r[0], c[1]]),
            (Handle::RadiusY, [c[0], c[1] + r[1]]),
        ],
        SymGraphic::EllArc { c, r, start_deg, end_deg, .. } => {
            let at = |deg: f32| {
                let a = deg.to_radians();
                [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
            };
            vec![
                (Handle::Centre, *c),
                (Handle::Start, at(*start_deg)),
                (Handle::End, at(*end_deg)),
                (Handle::RadiusX, [c[0] + r[0], c[1]]),
                (Handle::RadiusY, [c[0], c[1] + r[1]]),
            ]
        }
        SymGraphic::Bezier { pts, .. } => pts.iter().enumerate().map(|(i, p)| (Handle::Vertex(i), *p)).collect(),
        SymGraphic::Text { .. } => vec![],
    }
}

/// The pointer over handle `h` of graphic `gi` (`hover_cursor`, as on the sheet and the board): the resize arrow the
/// handle moves along (a line's end along the line, a rectangle's side across it, a corner on its diagonal, a radius
/// out from the centre), the all-scroll cross for a vertex between two segments, the move cross for a centre.
pub fn handle_cursor(def: &SymbolDef, gi: usize, h: Handle) -> eframe::egui::CursorIcon {
    use crate::canvas::hover_cursor::{handle_cursor as along, vertex_cursor};
    use eframe::egui::CursorIcon;
    let d = |a: [f32; 2], b: [f32; 2]| [b[0] - a[0], b[1] - a[1]];
    let Some(g) = def.graphics.get(gi) else { return CursorIcon::Default };
    match (g, h) {
        (SymGraphic::Line { a, b, .. }, Handle::Vertex(i)) => {
            if i == 0 {
                along(d(*a, *b))
            } else {
                along(d(*b, *a))
            }
        }
        (SymGraphic::Polyline { pts, .. }, Handle::Vertex(i)) => {
            let mut dirs = vec![];
            if i > 0 {
                dirs.push(d(pts[i], pts[i - 1]));
            }
            if i + 1 < pts.len() {
                dirs.push(d(pts[i], pts[i + 1]));
            }
            vertex_cursor(&dirs)
        }
        (SymGraphic::Polygon { .. }, Handle::Vertex(_)) => CursorIcon::AllScroll,
        (SymGraphic::Rect { min, max, .. }, Handle::Corner(i)) => {
            let c = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
            along(d(c, corners(*min, *max)[i]))
        }
        (SymGraphic::Rect { .. }, Handle::Side(i)) => {
            if i % 2 == 0 {
                CursorIcon::ResizeVertical
            } else {
                CursorIcon::ResizeHorizontal
            }
        }
        (SymGraphic::Circle { c, .. } | SymGraphic::Arc { c, .. }, Handle::Radius) => {
            let at = handles(def, gi).into_iter().find(|(k, _)| *k == Handle::Radius).map_or(*c, |(_, p)| p);
            along(d(*c, at))
        }
        (_, Handle::RadiusX) => CursorIcon::ResizeHorizontal,
        (_, Handle::RadiusY) => CursorIcon::ResizeVertical,
        (_, Handle::Centre) => CursorIcon::Move,
        _ => CursorIcon::AllScroll,
    }
}

/// Moves handle `h` of graphic `gi` to `to` (sub-units; the caller snaps it). A rectangle keeps its corners in order
/// (a dragged edge past the opposite one turns the rectangle the right way round). False when the handle does not
/// fit the graphic, or the move would leave the shape empty.
pub fn move_handle(def: &mut SymbolDef, gi: usize, h: Handle, to: [f32; 2]) -> bool {
    let Some(g) = def.graphics.get_mut(gi) else { return false };
    match (g, h) {
        (SymGraphic::Line { a, .. }, Handle::Vertex(0)) => *a = to,
        (SymGraphic::Line { b, .. }, Handle::Vertex(1)) => *b = to,
        (SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. }, Handle::Vertex(k)) => match pts.get_mut(k) {
            Some(p) => *p = to,
            None => return false,
        },
        (SymGraphic::Bezier { pts, .. }, Handle::Vertex(k)) => match pts.get_mut(k) {
            Some(p) => *p = to,
            None => return false,
        },
        (SymGraphic::Ellipse { c, .. } | SymGraphic::EllArc { c, .. }, Handle::Centre) => *c = to,
        (SymGraphic::Ellipse { c, r, .. } | SymGraphic::EllArc { c, r, .. }, Handle::RadiusX | Handle::RadiusY) => {
            let k = if h == Handle::RadiusX { 0 } else { 1 };
            let d = (to[k] - c[k]).abs();
            if d <= 0.0 {
                return false;
            }
            r[k] = d;
        }
        (SymGraphic::EllArc { c, r, start_deg, end_deg, .. }, Handle::Start | Handle::End) => {
            // The other end stays: the sweep runs on from the start, counter-clockwise, as the tool draws it.
            let a = ell_angle(to, *c, *r);
            let (s, e) = if h == Handle::Start { (a, *end_deg) } else { (*start_deg, a) };
            let sweep = (e - s).rem_euclid(360.0);
            if sweep < 1e-3 {
                return false;
            }
            *start_deg = s;
            *end_deg = s + sweep;
        }
        (SymGraphic::Rect { min, max, .. }, h) => {
            // xs[0], ys[0]: the lower edges; xs[1], ys[1]: the upper ones. Normalised after the move.
            let (mut xs, mut ys) = ([min[0], max[0]], [min[1], max[1]]);
            match h {
                Handle::Corner(k) => {
                    xs[if k == 0 || k == 3 { 0 } else { 1 }] = to[0];
                    ys[if k == 0 || k == 1 { 0 } else { 1 }] = to[1];
                }
                Handle::Side(0) => ys[0] = to[1],
                Handle::Side(2) => ys[1] = to[1],
                Handle::Side(1) => xs[1] = to[0],
                Handle::Side(3) => xs[0] = to[0],
                _ => return false,
            }
            *min = [xs[0].min(xs[1]), ys[0].min(ys[1])];
            *max = [xs[0].max(xs[1]), ys[0].max(ys[1])];
        }
        (SymGraphic::Circle { c, .. }, Handle::Centre) => *c = to,
        (SymGraphic::Circle { c, r, .. }, Handle::Radius) => {
            let d = dist(to, *c);
            if d <= 0.0 {
                return false;
            }
            *r = d;
        }
        (SymGraphic::Arc { c, .. }, Handle::Centre) => *c = to,
        (SymGraphic::Arc { c, r, .. }, Handle::Radius) => {
            let d = dist(to, *c);
            if d <= 0.0 {
                return false;
            }
            *r = d;
        }
        (SymGraphic::Arc { c, r, start_deg, end_deg, .. }, Handle::Start) => {
            // The end stays where it is: the sweep from the new start to it.
            let d = dist(to, *c);
            let a = angle_of(*c, to);
            let sweep = (*end_deg - a).rem_euclid(360.0);
            if d <= 0.0 || sweep < 1e-3 {
                return false;
            }
            *r = d;
            *start_deg = a;
            *end_deg = a + sweep;
        }
        (SymGraphic::Arc { c, r, start_deg, end_deg, .. }, Handle::End) => {
            let d = dist(to, *c);
            let a = angle_of(*c, to);
            let sweep = (a - *start_deg).rem_euclid(360.0);
            if d <= 0.0 || sweep < 1e-3 {
                return false;
            }
            *r = d;
            *end_deg = *start_deg + sweep;
        }
        _ => return false,
    }
    true
}

/// Removes vertex `k` of the polyline or polygon `gi`: a polyline keeps two points, a polygon three. False when it
/// cannot (the minimum, or no such vertex).
pub fn remove_vertex(def: &mut SymbolDef, gi: usize, k: usize) -> bool {
    match def.graphics.get_mut(gi) {
        Some(SymGraphic::Polyline { pts, .. }) if pts.len() > 2 && k < pts.len() => {
            pts.remove(k);
            true
        }
        Some(SymGraphic::Polygon { pts, .. }) if pts.len() > 3 && k < pts.len() => {
            pts.remove(k);
            true
        }
        _ => false,
    }
}

/// The handles of a selected object with the graphic they move (sub-units): a graphic's own (`handles`), and a
/// segment's two ends (its vertices `k` and `k + 1`). None for a pin.
pub fn item_handles(def: &SymbolDef, it: Item) -> Vec<(usize, Handle, [f32; 2])> {
    match it {
        Item::Pin(_) => vec![],
        Item::Graphic(gi) => handles(def, gi).into_iter().map(|(h, p)| (gi, h, p)).collect(),
        Item::Seg(gi, k) => match def.graphics.get(gi) {
            Some(SymGraphic::Polyline { pts, .. }) => [k, k + 1].into_iter().filter_map(|v| pts.get(v).map(|p| (gi, Handle::Vertex(v), *p))).collect(),
            _ => vec![],
        },
    }
}

/// The handle under `q` (sub-units) within `tol`, among the handles of the selected objects.
pub fn handle_at(def: &SymbolDef, sel: &[Item], q: [f32; 2], tol: f32) -> Option<(usize, Handle)> {
    for it in sel {
        for (gi, h, p) in item_handles(def, *it) {
            if dist(q, p) <= tol {
                return Some((gi, h));
            }
        }
    }
    None
}

/// The segment of the polyline `pts` nearest to `q`: its index and the distance. None for fewer than two points.
fn nearest_seg(pts: &[[f32; 2]], q: [f32; 2]) -> Option<(usize, f32)> {
    pts.windows(2)
        .enumerate()
        .map(|(k, w)| (k, seg_dist(q, w[0], w[1])))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The chain that the line or polyline `gi` belongs to, as sorted graphic indices: every line and polyline that joins
/// it end to end, transitively (an end point of one is an end or a vertex of the chain so far). A graphic that is not a
/// line or polyline is a chain of its own.
pub fn chain_of(def: &SymbolDef, gi: usize) -> Vec<usize> {
    fn vertices(g: &SymGraphic) -> Vec<[f32; 2]> {
        match g {
            SymGraphic::Line { a, b, .. } => vec![*a, *b],
            SymGraphic::Polyline { pts, .. } => pts.clone(),
            _ => vec![],
        }
    }
    fn ends(g: &SymGraphic) -> Vec<[f32; 2]> {
        match g {
            SymGraphic::Line { a, b, .. } => vec![*a, *b],
            SymGraphic::Polyline { pts, .. } => pts.first().into_iter().chain(pts.last()).copied().collect(),
            _ => vec![],
        }
    }
    let Some(start) = def
        .graphics
        .get(gi)
        .filter(|g| matches!(g, SymGraphic::Line { .. } | SymGraphic::Polyline { .. }))
    else {
        return vec![gi];
    };
    let mut chain = vec![gi];
    let mut points = vertices(start);
    let mut grew = true;
    while grew {
        grew = false;
        for (j, g) in def.graphics.iter().enumerate() {
            if chain.contains(&j) || !matches!(g, SymGraphic::Line { .. } | SymGraphic::Polyline { .. }) {
                continue;
            }
            if ends(g).iter().any(|e| points.contains(e)) {
                chain.push(j);
                points.extend(vertices(g));
                grew = true;
            }
        }
    }
    chain.sort_unstable();
    chain
}

// ---- Parts: an object is in part 0 (common to all parts) or in part 1.. (its letter A, B, ...) ----

/// The part an object is in (0 = common to all parts).
pub fn item_part(def: &SymbolDef, it: Item) -> u8 {
    match it {
        Item::Pin(i) => def.pins.get(i).map_or(0, |p| p.part),
        Item::Graphic(i) | Item::Seg(i, _) => def.graphics.get(i).map_or(0, SymGraphic::part),
    }
}

/// Puts an object into part `part` (0 = common to all parts).
pub fn set_item_part(def: &mut SymbolDef, it: Item, part: u8) {
    match it {
        Item::Pin(i) => {
            if let Some(p) = def.pins.get_mut(i) {
                p.part = part;
            }
        }
        Item::Graphic(i) | Item::Seg(i, _) => {
            if let Some(g) = def.graphics.get_mut(i) {
                set_graphic_part(g, part);
            }
        }
    }
}

fn set_graphic_part(g: &mut SymGraphic, part: u8) {
    crate::model::set_graphic_part(g, part);
}

/// Whether the canvas of part `view` edits the object: every object of a symbol with one part, else the objects
/// of that part (`view` 0 = "All parts": the common objects).
pub fn editable(def: &SymbolDef, it: Item, view: u8) -> bool {
    def.parts_count() <= 1 || item_part(def, it) == view
}

/// Whether the canvas of part `view` draws the object grey: a common object seen from a part (not editable there).
pub fn greyed(def: &SymbolDef, it: Item, view: u8) -> bool {
    view != 0 && def.parts_count() > 1 && item_part(def, it) == 0
}

/// Whether the canvas of part `view` draws the object at all (edited or grey).
pub fn shown(def: &SymbolDef, it: Item, view: u8) -> bool {
    editable(def, it, view) || greyed(def, it, view)
}

/// A copy of the definition with only the objects `ok` accepts (its other fields as they are).
pub fn keep_items(def: &SymbolDef, ok: impl Fn(Item) -> bool) -> SymbolDef {
    let pins = def.pins.iter().enumerate().filter(|(i, _)| ok(Item::Pin(*i))).map(|(_, p)| p.clone()).collect();
    let graphics = def
        .graphics
        .iter()
        .enumerate()
        .filter(|(i, _)| ok(Item::Graphic(*i)))
        .map(|(_, g)| g.clone())
        .collect();
    SymbolDef { pins, graphics, ..def.clone() }
}

// ---- Several objects: the shared look and its edits (the Properties of a multi-selection) ----

/// The graphic indices of the selection, each once: a graphic selected whole, or the polyline of a selected segment.
pub fn graphics_of(items: &[Item]) -> Vec<usize> {
    let mut out: Vec<usize> = items
        .iter()
        .filter_map(|it| if let Item::Graphic(gi) | Item::Seg(gi, _) = it { Some(*gi) } else { None })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The pin indices of the selection.
pub fn pins_of(items: &[Item]) -> Vec<usize> {
    items.iter().filter_map(|it| if let Item::Pin(i) = it { Some(*i) } else { None }).collect()
}

/// The style of a graphic (None for a text, which has none).
pub fn style_of(g: &SymGraphic) -> Option<&SymStyle> {
    g.style()
}

/// The style of a graphic, mutable (None for a text).
pub fn style_mut(g: &mut SymGraphic) -> Option<&mut SymStyle> {
    g.style_mut()
}

/// The fill mode of a closed shape (None for the others).
pub fn fill_mode_of(g: &SymGraphic) -> FillMode {
    match g {
        SymGraphic::Polygon { style, filled, .. }
        | SymGraphic::Rect { style, filled, .. }
        | SymGraphic::Circle { style, filled, .. }
        | SymGraphic::Ellipse { style, filled, .. } => style.fill_mode(*filled),
        _ => FillMode::None,
    }
}

/// Whether a graphic is a closed shape that can be filled (a polygon or closed line, a rectangle, a circle or an
/// ellipse).
pub fn fillable(g: &SymGraphic) -> bool {
    matches!(
        g,
        SymGraphic::Polygon { .. } | SymGraphic::Rect { .. } | SymGraphic::Circle { .. } | SymGraphic::Ellipse { .. }
    )
}

/// The look of a text as the Properties show it: its style, or the default look at its legacy anchor.
pub fn text_look(g: &SymGraphic) -> Option<TextStyle> {
    let SymGraphic::Text { align, style, .. } = g else { return None };
    let (h, v) = text_anchor(*align, None);
    Some(style.clone().unwrap_or_else(|| TextStyle {
        align: h,
        valign: v,
        ..TextStyle::default()
    }))
}

/// Sets `slot` to `v`; true when it changed.
pub fn set_if<T: PartialEq>(slot: &mut T, v: T) -> bool {
    if *slot == v {
        return false;
    }
    *slot = v;
    true
}

/// Applies `f` to each graphic of `gis`; true when one of them changed.
pub fn each_graphic(def: &mut SymbolDef, gis: &[usize], mut f: impl FnMut(&mut SymGraphic) -> bool) -> bool {
    let mut changed = false;
    for gi in gis {
        if let Some(g) = def.graphics.get_mut(*gi) {
            changed |= f(g);
        }
    }
    changed
}

/// Sets the outline width (U, None = the stroke kind's) of the styled graphics of `gis`.
pub fn set_width(def: &mut SymbolDef, gis: &[usize], w: Option<f32>) -> bool {
    each_graphic(def, gis, |g| style_mut(g).is_some_and(|s| set_if(&mut s.width, w)))
}

/// Sets the outline colour (None = the schematic's) of the styled graphics of `gis`.
pub fn set_line_colour(def: &mut SymbolDef, gis: &[usize], c: Option<[u8; 4]>) -> bool {
    each_graphic(def, gis, |g| style_mut(g).is_some_and(|s| set_if(&mut s.line_color, c)))
}

/// Sets the fill of the fillable graphics of `gis`.
pub fn set_fill_mode(def: &mut SymbolDef, gis: &[usize], mode: FillMode) -> bool {
    each_graphic(def, gis, |g| {
        if fillable(g) && fill_mode_of(g) != mode {
            set_fill(g, mode);
            true
        } else {
            false
        }
    })
}

/// Sets the body fill colour (None = the schematic's) of the fillable graphics of `gis`.
pub fn set_fill_colour(def: &mut SymbolDef, gis: &[usize], c: Option<[u8; 4]>) -> bool {
    each_graphic(def, gis, |g| fillable(g) && style_mut(g).is_some_and(|s| set_if(&mut s.fill_color, c)))
}

/// Sets the stroke kind of the lines and polylines of `gis`.
pub fn set_stroke(def: &mut SymbolDef, gis: &[usize], s: SymStroke) -> bool {
    each_graphic(def, gis, |g| match g {
        SymGraphic::Line { stroke, .. } | SymGraphic::Polyline { stroke, .. } => set_if(stroke, s),
        _ => false,
    })
}

/// Sets the radius of the circles of `gis` (sub-units).
pub fn set_radius(def: &mut SymbolDef, gis: &[usize], radius: f32) -> bool {
    each_graphic(def, gis, |g| match g {
        SymGraphic::Circle { r, .. } => set_if(r, radius),
        _ => false,
    })
}

/// Sets the corner radius of the rectangles of `gis` (sub-units, 0 = square corners).
pub fn set_corner_radius(def: &mut SymbolDef, gis: &[usize], radius: f32) -> bool {
    each_graphic(def, gis, |g| match g {
        SymGraphic::Rect { r, .. } => set_if(r, radius.max(0.0)),
        _ => false,
    })
}

/// Sets the height of the texts of `gis` (sub-units).
pub fn set_text_size(def: &mut SymbolDef, gis: &[usize], size: f32) -> bool {
    each_graphic(def, gis, |g| match g {
        SymGraphic::Text { size: s, .. } => set_if(s, size),
        _ => false,
    })
}

/// Edits the look of a text (its style, made at its legacy anchor when it has none). True when it changed; the
/// legacy alignment follows the anchor, as the schematic's texts do.
pub fn edit_look(g: &mut SymGraphic, f: impl Fn(&mut TextStyle)) -> bool {
    let Some(before) = text_look(g) else { return false };
    let mut s = before.clone();
    f(&mut s);
    if s == before {
        return false;
    }
    if let SymGraphic::Text { style, align, .. } = g {
        *align = legacy_align(s.align, s.valign);
        *style = Some(s);
    }
    true
}

/// Edits the look of every text of `gis`; true when one changed.
pub fn edit_looks(def: &mut SymbolDef, gis: &[usize], f: impl Fn(&mut TextStyle)) -> bool {
    each_graphic(def, gis, |g| edit_look(g, &f))
}

/// Edits the pins `pins` (indices) with `f`; true when one changed.
pub fn edit_pins(def: &mut SymbolDef, pins: &[usize], f: impl Fn(&mut PinDef) -> bool) -> bool {
    let mut changed = false;
    for i in pins {
        if let Some(p) = def.pins.get_mut(*i) {
            changed |= f(p);
        }
    }
    changed
}

/// The box (sub-units) around the items: the union of their boxes. None for no item.
pub fn items_box(def: &SymbolDef, items: &[Item], m: &dyn Measure) -> Option<([f32; 2], [f32; 2])> {
    items.iter().filter_map(|it| item_bounds(def, *it, m)).fold(None, |acc, (mn, mx)| {
        Some(match acc {
            None => (mn, mx),
            Some((a, b)) => ([a[0].min(mn[0]), a[1].min(mn[1])], [b[0].max(mx[0]), b[1].max(mx[1])]),
        })
    })
}

/// How many objects are in part `part`.
pub fn part_items(def: &SymbolDef, part: u8) -> usize {
    def.pins.iter().filter(|p| p.part == part).count() + def.graphics.iter().filter(|g| g.part() == part).count()
}

/// A symbol with one part becomes part A: its objects (common until now) move into part 1. A symbol that has
/// parts already is left as it is.
pub fn adopt_as_part_a(def: &mut SymbolDef) {
    if def.parts_count() > 1 {
        return;
    }
    for p in &mut def.pins {
        p.part = 1;
    }
    for g in &mut def.graphics {
        set_graphic_part(g, 1);
    }
}

/// Adds an empty part after the last one; returns its number.
pub fn add_part(def: &mut SymbolDef) -> Result<u8, String> {
    let n = def.parts_count().checked_add(1).ok_or("A symbol has at most 255 parts")?;
    def.parts = n;
    if !def.part_offsets.is_empty() {
        // The stored offsets stay; the new part takes its automatic place after them.
        def.part_offsets = def.part_offsets_resolved();
    }
    Ok(n)
}

/// Moves part `part` by `d` (sub-units) and no other part: the All canvas drags a part this way. Nothing happens
/// for part 0 or a part that does not exist.
pub fn shift_part(def: &mut SymbolDef, part: u8, d: [f32; 2]) {
    let o = def.part_offset(part);
    def.set_part_offset(part, [o[0] + d[0], o[1] + d[1]]);
}

/// Deletes part `part` and its objects; the later parts move down one letter. A symbol keeps one part: the last
/// one is refused. When one part is left, its objects are common to all, as a symbol with one part has them.
pub fn delete_part(def: &mut SymbolDef, part: u8) -> Result<(), String> {
    let count = def.parts_count();
    if part == 0 || part > count {
        return Err("There is no such part".into());
    }
    if count <= 1 {
        return Err("A symbol keeps at least one part".into());
    }
    let offsets = def.part_offsets_resolved();
    def.pins.retain(|p| p.part != part);
    def.graphics.retain(|g| g.part() != part);
    for p in def.pins.iter_mut().filter(|p| p.part > part) {
        p.part -= 1;
    }
    for g in def.graphics.iter_mut().filter(|g| g.part() > part) {
        let q = g.part();
        set_graphic_part(g, q - 1);
    }
    def.parts = count - 1;
    if def.parts <= 1 {
        for p in &mut def.pins {
            p.part = 0;
        }
        for g in &mut def.graphics {
            set_graphic_part(g, 0);
        }
        def.part_offsets.clear();
    } else if !def.part_offsets.is_empty() {
        // The deleted part's offset goes; the later parts keep theirs.
        let mut kept = offsets;
        kept.remove(part as usize - 1);
        def.part_offsets = kept;
    }
    Ok(())
}

/// Copies part `part` (its pins and graphics, not the common ones) into a new part after the last; the copied pins
/// get the smallest free numbers. Returns the new part's number.
pub fn duplicate_part(def: &mut SymbolDef, part: u8) -> Result<u8, String> {
    if part == 0 || part > def.parts_count() {
        return Err("There is no such part".into());
    }
    let new = add_part(def)?;
    let pins: Vec<PinDef> = def.pins.iter().filter(|p| p.part == part).cloned().collect();
    for mut p in pins {
        p.part = new;
        p.number = next_pin_number(def);
        def.pins.push(p);
    }
    let graphics: Vec<SymGraphic> = def.graphics.iter().filter(|g| g.part() == part).cloned().collect();
    for mut g in graphics {
        set_graphic_part(&mut g, new);
        def.graphics.push(g);
    }
    Ok(new)
}

/// The name of part `part` in the menus: "All" for 0 (the common objects), else its letter.
pub fn part_name(part: u8) -> String {
    if part == 0 {
        "All".into()
    } else {
        part_letter(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::builtin_symbol;

    fn blank() -> SymbolDef {
        SymbolDef {
            bbox: [[0.0, 0.0], [0.0, 0.0]],
            ..empty_def()
        }
    }

    fn est() -> Estimate {
        Estimate
    }

    /// A pin at `pos` pointing `dir`, numbered "1", with its number shown and no name.
    fn pin_at(pos: [f32; 2], dir: u8) -> PinDef {
        PinDef {
            number: "1".into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir,
            show_number: true,
            show_name: false,
            part: 0,
        }
    }

    #[test]
    fn a_text_selection_box_is_the_turned_text_box_and_its_anchor_is_the_text_point() {
        let mut def = blank();
        let m = est();
        for rot in 0..4 {
            let it = add_text(&mut def, [10.0, 20.0], "AB", rot);
            let (corners, anchor) = text_outline(&def, it, &m).expect("a text");
            assert_eq!(anchor, [10.0, 20.0]);
            let (mn, mx) = item_bounds(&def, it, &m).expect("bounds");
            let xs = corners.map(|q| q[0]);
            let ys = corners.map(|q| q[1]);
            let cmin = [xs.iter().copied().fold(f32::MAX, f32::min), ys.iter().copied().fold(f32::MAX, f32::min)];
            let cmax = [xs.iter().copied().fold(f32::MIN, f32::max), ys.iter().copied().fold(f32::MIN, f32::max)];
            assert!(
                (cmin[0] - mn[0]).abs() < 1e-4 && (cmin[1] - mn[1]).abs() < 1e-4,
                "rot {rot}: {cmin:?} vs {mn:?}"
            );
            assert!(
                (cmax[0] - mx[0]).abs() < 1e-4 && (cmax[1] - mx[1]).abs() < 1e-4,
                "rot {rot}: {cmax:?} vs {mx:?}"
            );
        }
        // Only graphic texts have one: a pin is outlined by its own box.
        assert!(text_outline(&def, Item::Pin(0), &m).is_none());
    }

    #[test]
    fn pins_snap_to_whole_units_and_shapes_to_the_chosen_step() {
        assert_eq!(snap(13.0, 1.0), 10.0);
        assert_eq!(snap(16.0, 1.0), 20.0);
        assert_eq!(snap(13.0, 0.5), 15.0);
        assert_eq!(snap(12.0, 0.1), 12.0);
        assert_eq!(snap_pt([-14.0, 26.0], 1.0), [-10.0, 30.0]);
    }

    #[test]
    fn pins_are_numbered_from_the_smallest_free_number() {
        let mut d = blank();
        assert_eq!(add_pin(&mut d, [0.0, 0.0]), Item::Pin(0));
        add_pin(&mut d, [0.0, 10.0]);
        d.pins.remove(0);
        assert_eq!(d.pins[0].number, "2");
        assert_eq!(next_pin_number(&d), "1");
        let p = &d.pins[0];
        assert!(p.show_number && !p.show_name && p.len == PIN_LEN && p.ptype == PinType::Passive);
    }

    #[test]
    fn a_pin_placed_while_the_direction_is_set_points_that_way() {
        let mut d = blank();
        add_pin_dir(&mut d, [0.0, 0.0], 3);
        assert_eq!(d.pins[0].dir, 3);
        assert_eq!(new_pin_dir(&d, [0.0, 0.0], 2).dir, 2);
    }

    #[test]
    fn a_pin_turns_its_direction_and_keeps_its_tip() {
        let mut d = blank();
        add_pin(&mut d, [20.0, 30.0]);
        // One counter-clockwise Space: a pin pointing right (0) points up (3, -y on the screen).
        rotate_items(&mut d, &[Item::Pin(0)], [0.0, 0.0]);
        assert_eq!(d.pins[0].dir, 3);
        assert_eq!(d.pins[0].pos, [20.0, 30.0]);
        for _ in 0..3 {
            rotate_items(&mut d, &[Item::Pin(0)], [0.0, 0.0]);
        }
        assert_eq!(d.pins[0].dir, 0);
    }

    #[test]
    fn a_rectangle_and_its_fill_modes_serialize_and_hit() {
        let mut d = blank();
        let it = add_rect(&mut d, [10.0, 10.0], [0.0, 0.0]);
        // Filled with the body by default: a click inside hits it.
        assert_eq!(hit(&d, [5.0, 5.0], 2.0, &est()), Some(it));
        set_fill(&mut d.graphics[0], FillMode::None);
        assert_eq!(hit(&d, [5.0, 5.0], 2.0, &est()), None);
        assert_eq!(hit(&d, [0.0, 5.0], 2.0, &est()), Some(it), "the edge still hits");
        set_fill(&mut d.graphics[0], FillMode::Border);
        assert!(matches!(&d.graphics[0], SymGraphic::Rect { filled: true, style, .. } if style.fill == Some(FillMode::Border)));
    }

    #[test]
    fn hit_prefers_pins_and_rect_selection_takes_what_is_inside() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        add_line(&mut d, [-5.0, 0.0], [5.0, 0.0]);
        assert_eq!(hit(&d, [0.0, 0.0], 2.0, &est()), Some(Item::Pin(0)));
        assert_eq!(hit(&d, [-3.0, 0.5], 1.0, &est()), Some(Item::Graphic(0)));
        assert_eq!(hit(&d, [50.0, 50.0], 2.0, &est()), None);
        let got = in_rect(&d, [-20.0, -20.0], [20.0, 20.0], &est());
        assert_eq!(got, vec![Item::Pin(0), Item::Graphic(0)]);
        assert!(in_rect(&d, [-20.0, -20.0], [-10.0, 20.0], &est()).is_empty());
    }

    #[test]
    fn a_pin_is_hit_on_its_number_and_name_and_its_box_covers_them() {
        let mut d = blank();
        d.pins.push(PinDef {
            name: "CLK".into(),
            show_name: true,
            ..pin_at([0.0, 0.0], 0)
        });
        // The number sits above the line (at x 5, y -1 .. -8.2); a point well above the line hits the pin there.
        assert_eq!(hit(&d, [5.0, -4.0], 1.0, &est()), Some(Item::Pin(0)));
        // Without its number shown the box shrinks to the line and the name: a point 4 U-units above misses.
        d.pins[0].show_number = false;
        assert_eq!(hit(&d, [5.0, -4.0], 1.0, &est()), Some(Item::Pin(0)), "the box between the line and the name");
        assert_eq!(hit(&d, [5.0, -8.0], 1.0, &est()), None);
        // The box of the pin with its name reaches the name (inside the body, past the body end).
        d.pins[0].show_number = true;
        let (mn, mx) = item_bounds(&d, Item::Pin(0), &est()).unwrap();
        assert!(mn[1] <= -8.0 && mx[0] >= 10.0 + 2.0, "{mn:?} {mx:?}");
    }

    #[test]
    fn a_vertical_pin_number_sits_to_the_left_of_its_line() {
        let mut d = blank();
        d.pins.push(pin_at([0.0, 0.0], 1));
        // Pointing down: the line runs from (0,0) to (0,10); the number is left of it, so a point left of the line hits.
        assert_eq!(hit(&d, [-4.0, 5.0], 1.0, &est()), Some(Item::Pin(0)));
        assert_eq!(hit(&d, [4.0, 5.0], 1.0, &est()), None, "nothing on the right of a vertical pin");
    }

    #[test]
    fn a_selection_box_takes_a_pin_only_when_its_number_is_inside_too() {
        let mut d = blank();
        d.pins.push(pin_at([0.0, 0.0], 0));
        // The number reaches up to y -8.2: a box from y -5 down misses the pin; one that covers the number takes it.
        assert!(in_rect(&d, [-2.0, -5.0], [12.0, 5.0], &est()).is_empty());
        assert_eq!(in_rect(&d, [-2.0, -10.0], [12.0, 5.0], &est()), vec![Item::Pin(0)]);
    }

    #[test]
    fn a_hollow_shape_is_hit_on_its_outline_and_a_filled_one_inside_too() {
        let mut d = blank();
        add_rect(&mut d, [0.0, 0.0], [10.0, 10.0]);
        set_fill(&mut d.graphics[0], FillMode::None);
        assert_eq!(hit(&d, [5.0, 5.0], 1.0, &est()), None, "hollow: the middle is not the shape");
        assert_eq!(
            hit(&d, [10.4, 5.0], 1.0, &est()),
            Some(Item::Graphic(0)),
            "hollow: its edge within the tolerance"
        );
        set_fill(&mut d.graphics[0], FillMode::Body);
        assert_eq!(hit(&d, [5.0, 5.0], 1.0, &est()), Some(Item::Graphic(0)), "filled: the inside too");
        // A polygon follows the same rule.
        let mut p = blank();
        add_polygon(&mut p, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        if let SymGraphic::Polygon { style, .. } = &mut p.graphics[0] {
            style.fill = Some(FillMode::None);
        }
        assert_eq!(hit(&p, [5.0, 5.0], 1.0, &est()), None);
        assert_eq!(hit(&p, [0.0, 5.0], 1.0, &est()), Some(Item::Graphic(0)));
    }

    #[test]
    fn a_text_is_hit_and_boxed_by_its_measured_size_and_anchor() {
        let mut d = blank();
        let it = add_text(&mut d, [10.0, 0.0], "ABCD", 0);
        // Estimate: 4 characters at 6 sub-units = 14.4 wide, 7.2 high, left middle on (10,0).
        let (mn, mx) = item_bounds(&d, it, &est()).unwrap();
        assert!((mn[0] - 10.0).abs() < 1e-4 && (mx[0] - 24.4).abs() < 1e-3, "{mn:?} {mx:?}");
        assert!((mn[1] + 3.6).abs() < 1e-3 && (mx[1] - 3.6).abs() < 1e-3);
        assert_eq!(hit(&d, [20.0, 3.0], 0.5, &est()), Some(it));
        assert_eq!(hit(&d, [30.0, 0.0], 0.5, &est()), None);
        // A right-bottom anchored text on the same point hangs to the left and up.
        if let SymGraphic::Text { style, .. } = &mut d.graphics[0] {
            *style = Some(TextStyle {
                align: crate::model::TbAlign::Right,
                valign: crate::model::TbVAlign::Bottom,
                ..TextStyle::default()
            });
        }
        let (mn, mx) = item_bounds(&d, it, &est()).unwrap();
        assert!(
            (mx[0] - 10.0).abs() < 1e-4 && (mx[1] - 0.0).abs() < 1e-4 && (mn[0] + 4.4).abs() < 1e-3,
            "{mn:?} {mx:?}"
        );
    }

    #[test]
    fn a_text_turns_its_own_quarter_about_its_anchor_and_with_the_group_otherwise() {
        let mut d = blank();
        let it = add_text(&mut d, [10.0, 0.0], "ABCD", 0);
        // A lone text turns about its anchor: the point stays, its turn goes up by one.
        let c = turn_centre(&d, &[it], &est()).unwrap();
        assert_eq!(c, [10.0, 0.0]);
        rotate_items(&mut d, &[it], c);
        assert!(
            matches!(&d.graphics[0], SymGraphic::Text { pos, rot: 3, .. } if *pos == [10.0, 0.0]),
            "{:?}",
            d.graphics[0]
        );
        // Its box is turned with it: 14.4 x 7.2 at the anchor becomes 7.2 wide and 14.4 high, standing on the anchor
        // and reading up the screen (a counter-clockwise turn).
        let (mn, mx) = item_bounds(&d, it, &est()).unwrap();
        assert!((mn[0] - 6.4).abs() < 1e-3 && (mx[0] - 13.6).abs() < 1e-3, "{mn:?} {mx:?}");
        assert!((mn[1] + 14.4).abs() < 1e-3 && (mx[1] - 0.0).abs() < 1e-3, "{mn:?} {mx:?}");
        // In a group the text turns about the group's centre like a point, and its turn goes up too.
        let line = add_line(&mut d, [0.0, 0.0], [0.0, 10.0]);
        rotate_items(&mut d, &[it, line], [0.0, 0.0]);
        // The anchor (10, 0) turns about the origin counter-clockwise: to (0, -10).
        assert!(
            matches!(&d.graphics[0], SymGraphic::Text { pos, rot: 2, .. } if pos[0].abs() < 1e-4 && (pos[1] + 10.0).abs() < 1e-4),
            "{:?}",
            d.graphics[0]
        );
        // A text placed with a turn carries it.
        add_text(&mut d, [0.0, 0.0], "T", 3);
        assert!(matches!(d.graphics.last(), Some(SymGraphic::Text { rot: 3, .. })));
    }

    #[test]
    fn a_turn_during_a_move_is_the_turn_of_the_moved_selection() {
        // The move's copy is turned about the selection's centre and then moved by the drag. That is the turn of the
        // selection where it is on screen, so the turn and the move do not fight each other.
        let mut d = blank();
        let it = add_line(&mut d, [0.0, 0.0], [20.0, 0.0]);
        let mut turned = d.clone();
        let c = turn_centre(&turned, &[it], &est()).unwrap();
        rotate_items(&mut turned, &[it], c);
        move_items(&mut turned, &[it], [0.0, 5.0]);
        // Counter-clockwise about (10, 0): the line runs from (10, 10) to (10, -10), then moves down 5.
        assert_eq!(
            turned.graphics[0],
            SymGraphic::Line {
                a: [10.0, 15.0],
                b: [10.0, -5.0],
                stroke: SymStroke::Line,
                style: SymStyle::default()
            }
        );
    }

    #[test]
    fn move_and_rotate_graphics_about_a_centre() {
        let mut d = blank();
        let it = add_line(&mut d, [10.0, 0.0], [20.0, 0.0]);
        move_items(&mut d, &[it], [0.0, 10.0]);
        assert_eq!(
            d.graphics[0],
            SymGraphic::Line {
                a: [10.0, 10.0],
                b: [20.0, 10.0],
                stroke: SymStroke::Line,
                style: SymStyle::default()
            }
        );
        rotate_items(&mut d, &[it], [10.0, 10.0]);
        match &d.graphics[0] {
            SymGraphic::Line { a, b, .. } => {
                assert!(dist(*a, [10.0, 10.0]) < 1e-4);
                // (20, 10) is (10, 0) from the centre: a counter-clockwise quarter turn gives (0, -10) from it.
                assert!(dist(*b, [10.0, 0.0]) < 1e-4, "{b:?}");
            }
            _ => panic!("a line"),
        }
    }

    #[test]
    fn delete_then_undo_restores_the_definition() {
        let mut d = builtin_symbol("Resistor").unwrap();
        let before = d.clone();
        let mut h = crate::history::Steps::default();
        let items = [Item::Pin(0), Item::Graphic(0)];
        h.record(before.clone());
        delete_items(&mut d, &items);
        assert_eq!(d.pins.len(), 1);
        assert!(h.step_undo(&mut d));
        assert_eq!(d, before);
        assert!(h.step_redo(&mut d));
        assert_eq!(d.pins.len(), 1);
    }

    #[test]
    fn copy_and_paste_renumber_the_pins() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        let it = Item::Pin(0);
        let clip = copy_items(&d, &[it], &est());
        let items = paste(&mut d, &clip, [30.0, 0.0]);
        assert_eq!(items, vec![Item::Pin(1)]);
        assert_eq!(d.pins[1].number, "2");
        assert_eq!(d.pins[1].pos, [30.0, 0.0]);
    }

    #[test]
    fn pin_numbers_stay_unique() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        add_pin(&mut d, [0.0, 10.0]);
        assert!(set_pin_number(&mut d, 1, "1").is_err());
        assert!(set_pin_number(&mut d, 1, "").is_err());
        assert!(set_pin_number(&mut d, 1, "A1").is_ok());
    }

    #[test]
    fn an_arc_runs_from_its_start_to_its_end_counter_clockwise() {
        let g = arc_through([0.0, 0.0], [10.0, 0.0], [0.0, 10.0]).unwrap();
        match g {
            SymGraphic::Arc { r, start_deg, end_deg, .. } => {
                assert!((r - 10.0).abs() < 1e-4);
                assert!(start_deg.abs() < 1e-3 && (end_deg - 90.0).abs() < 1e-3);
            }
            _ => panic!("an arc"),
        }
        assert!(arc_through([0.0, 0.0], [0.0, 0.0], [10.0, 0.0]).is_none());
    }

    #[test]
    fn bounds_cover_pins_with_their_lines() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        d.pins[0].dir = 2;
        d.pins[0].show_number = false;
        let (mn, mx) = bounds(&d, &est()).unwrap();
        assert_eq!((mn, mx), ([-10.0, 0.0], [0.0, 0.0]));
        assert!(bounds(&blank(), &est()).is_none());
    }

    #[test]
    fn an_arc_box_is_its_sweep_not_the_whole_circle() {
        let mut d = blank();
        // A quarter arc from 0 to 90 degrees around the origin, radius 10: its box is 0..10 by 0..10.
        let it = add_arc(&mut d, [0.0, 0.0], [10.0, 0.0], [0.0, 10.0]).unwrap();
        let (mn, mx) = item_bounds(&d, it, &est()).unwrap();
        assert!(
            mn[0].abs() < 1e-3 && mn[1].abs() < 1e-3 && (mx[0] - 10.0).abs() < 1e-3 && (mx[1] - 10.0).abs() < 1e-3,
            "{mn:?} {mx:?}"
        );
    }

    #[test]
    fn a_rectangle_corner_drag_moves_two_edges_and_keeps_it_normal() {
        let mut d = blank();
        add_rect(&mut d, [0.0, 0.0], [10.0, 10.0]);
        // Corner 2 (top right) to (20, 4): the right edge moves to 20, the top to 4.
        assert!(move_handle(&mut d, 0, Handle::Corner(2), [20.0, 4.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Rect { min, max, .. } if *min == [0.0, 0.0] && *max == [20.0, 4.0]));
        // Dragged past the opposite edges: the rectangle turns the right way round (from the base each time).
        let mut d2 = blank();
        add_rect(&mut d2, [0.0, 0.0], [10.0, 10.0]);
        assert!(move_handle(&mut d2, 0, Handle::Corner(2), [-5.0, -5.0]));
        assert!(matches!(&d2.graphics[0], SymGraphic::Rect { min, max, .. } if *min == [-5.0, -5.0] && *max == [0.0, 0.0]));
    }

    #[test]
    fn a_rectangle_side_moves_one_edge_only() {
        let mut d = blank();
        add_rect(&mut d, [0.0, 0.0], [10.0, 10.0]);
        // The right side (1) moves to x 14; the other edges stay.
        assert!(move_handle(&mut d, 0, Handle::Side(1), [14.0, 99.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Rect { min, max, .. } if *min == [0.0, 0.0] && *max == [14.0, 10.0]));
        // The bottom side (0) moves to y -3.
        assert!(move_handle(&mut d, 0, Handle::Side(0), [0.0, -3.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Rect { min, .. } if min[1] == -3.0));
    }

    #[test]
    fn a_circle_takes_its_radius_from_the_radius_handle_and_its_centre_from_the_centre() {
        let mut d = blank();
        add_circle(&mut d, [0.0, 0.0], 5.0);
        let hs = handles(&d, 0);
        assert!(hs.iter().any(|(h, p)| *h == Handle::Radius && *p == [5.0, 0.0]));
        assert!(move_handle(&mut d, 0, Handle::Radius, [0.0, 12.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Circle { r, .. } if (r - 12.0).abs() < 1e-4));
        assert!(move_handle(&mut d, 0, Handle::Centre, [3.0, 4.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Circle { c, .. } if *c == [3.0, 4.0]));
        assert!(!move_handle(&mut d, 0, Handle::Radius, [3.0, 4.0]), "a zero radius is refused");
    }

    #[test]
    fn an_arc_end_moves_its_angle_and_keeps_the_sweep_counter_clockwise() {
        let mut d = blank();
        add_arc(&mut d, [0.0, 0.0], [10.0, 0.0], [0.0, 10.0]).unwrap();
        // The end handle to 180 degrees (the point (-10, 0)): the sweep grows from 0..90 to 0..180.
        assert!(move_handle(&mut d, 0, Handle::End, [-10.0, 0.0]));
        match &d.graphics[0] {
            SymGraphic::Arc { start_deg, end_deg, r, .. } => {
                assert!(
                    start_deg.abs() < 1e-3 && (end_deg - 180.0).abs() < 1e-2 && (r - 10.0).abs() < 1e-3,
                    "{start_deg} {end_deg}"
                );
            }
            _ => panic!("an arc"),
        }
        // The start handle to -90 degrees (the point (0,-10)): the end (180) stays, so the sweep grows to 270.
        assert!(move_handle(&mut d, 0, Handle::Start, [0.0, -10.0]));
        match &d.graphics[0] {
            SymGraphic::Arc { start_deg, end_deg, .. } => {
                assert!((start_deg + 90.0).abs() < 1e-2 && (end_deg - 180.0).abs() < 1e-2, "{start_deg} {end_deg}");
            }
            _ => panic!("an arc"),
        }
    }

    #[test]
    fn a_line_end_is_a_vertex_handle() {
        let mut d = blank();
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        assert!(move_handle(&mut d, 0, Handle::Vertex(1), [10.0, 7.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Line { b, .. } if *b == [10.0, 7.0]));
        assert!(!move_handle(&mut d, 0, Handle::Corner(0), [1.0, 1.0]), "a line has no corners");
    }

    #[test]
    fn a_polyline_vertex_is_moved_and_removed_down_to_its_minimum() {
        let mut d = blank();
        add_polyline(&mut d, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        assert!(move_handle(&mut d, 0, Handle::Vertex(2), [12.0, 12.0]));
        assert!(remove_vertex(&mut d, 0, 1));
        assert!(!remove_vertex(&mut d, 0, 0), "a polyline keeps two points");
        assert!(matches!(&d.graphics[0], SymGraphic::Polyline { pts, .. } if pts.len() == 2));
    }

    #[test]
    fn a_polygon_keeps_three_vertices() {
        let mut d = blank();
        add_polygon(&mut d, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        assert!(remove_vertex(&mut d, 0, 3));
        assert!(!remove_vertex(&mut d, 0, 0), "a polygon keeps three vertices");
    }

    #[test]
    fn the_handle_under_the_pointer_belongs_to_a_selected_graphic_only() {
        let mut d = blank();
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        add_line(&mut d, [0.0, 20.0], [10.0, 20.0]);
        assert_eq!(handle_at(&d, &[Item::Graphic(0)], [10.0, 0.0], 1.0), Some((0, Handle::Vertex(1))));
        assert_eq!(handle_at(&d, &[Item::Graphic(0)], [10.0, 20.0], 1.0), None);
        assert_eq!(handle_at(&d, &[Item::Graphic(1)], [10.0, 20.0], 1.0), Some((1, Handle::Vertex(1))));
    }

    #[test]
    fn a_pin_has_no_handles_and_a_text_has_none_either() {
        let mut d = blank();
        add_text(&mut d, [0.0, 0.0], "T", 0);
        assert!(handles(&d, 0).is_empty());
    }

    /// A pin numbered `number` at `pos`, in part `part`.
    fn part_pin(number: &str, pos: [f32; 2], part: u8) -> PinDef {
        PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir: 2,
            show_number: true,
            show_name: false,
            part,
        }
    }

    /// A quad gate: part 1 (A) has pin 1 and a line, part 2 (B) pin 2 and a line, and pin 14 (the supply) is common.
    fn quad() -> SymbolDef {
        let mut d = blank();
        d.parts = 2;
        d.pins.push(part_pin("1", [-20.0, 0.0], 1));
        d.pins.push(part_pin("2", [-20.0, 10.0], 2));
        d.pins.push(part_pin("14", [0.0, -20.0], 0));
        d.graphics.push(SymGraphic::Line {
            a: [0.0, 0.0],
            b: [10.0, 0.0],
            stroke: SymStroke::Line,
            style: SymStyle {
                part: 1,
                ..SymStyle::default()
            },
        });
        d.graphics.push(SymGraphic::Line {
            a: [0.0, 10.0],
            b: [10.0, 10.0],
            stroke: SymStroke::Line,
            style: SymStyle {
                part: 2,
                ..SymStyle::default()
            },
        });
        d
    }

    #[test]
    fn add_part_appends_an_empty_part() {
        let mut d = quad();
        assert_eq!(add_part(&mut d), Ok(3));
        assert_eq!(d.parts_count(), 3);
        assert_eq!(part_items(&d, 3), 0);
    }

    #[test]
    fn dragging_a_part_on_the_all_canvas_moves_only_its_offset() {
        let mut d = quad();
        d.parts = 2;
        let before = d.part_offsets_resolved();
        shift_part(&mut d, 2, [30.0, -10.0]);
        let after = d.part_offsets_resolved();
        assert_eq!(after[1], [before[1][0] + 30.0, before[1][1] - 10.0], "part B moves by the drag");
        assert_eq!(after[0], before[0], "part A stays");
        shift_part(&mut d, 0, [5.0, 5.0]);
        assert_eq!(d.part_offsets_resolved(), after, "the common objects have no offset to move");
    }

    #[test]
    fn deleting_a_part_drops_its_offset_and_keeps_the_later_ones() {
        let mut d = quad();
        add_part(&mut d).unwrap();
        shift_part(&mut d, 3, [0.0, 40.0]);
        let before = d.part_offsets_resolved();
        delete_part(&mut d, 2).unwrap();
        let after = d.part_offsets_resolved();
        assert_eq!(after, vec![before[0], before[2]], "part C is now part B, with its offset");
    }

    #[test]
    fn a_symbol_with_one_part_becomes_part_a_when_a_part_is_added() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        assert_eq!(d.parts_count(), 1);
        adopt_as_part_a(&mut d);
        assert_eq!(part_items(&d, 1), 2, "the objects of the one part are part A");
        assert_eq!(add_part(&mut d), Ok(2));
        assert_eq!(part_items(&d, 0), 0);
        assert_eq!(part_items(&d, 2), 0, "the new part is empty");
    }

    #[test]
    fn duplicate_part_copies_its_own_objects_with_free_pin_numbers() {
        let mut d = quad();
        assert_eq!(duplicate_part(&mut d, 1), Ok(3));
        assert_eq!(d.parts_count(), 3);
        let copy: Vec<&PinDef> = d.pins.iter().filter(|p| p.part == 3).collect();
        assert_eq!(copy.len(), 1);
        assert_eq!(copy[0].number, "3", "the smallest free number, not the copied pin's 1");
        assert_eq!(copy[0].pos, [-20.0, 0.0]);
        assert_eq!(d.graphics.iter().filter(|g| g.part() == 3).count(), 1);
        assert_eq!(part_items(&d, 1), 2, "the part copied keeps its objects");
        assert_eq!(part_items(&d, 0), 1, "the common pin is not copied");
        assert!(duplicate_part(&mut d, 0).is_err(), "the common objects are not a part");
    }

    #[test]
    fn delete_part_removes_its_objects_and_moves_the_later_parts_down() {
        let mut d = quad();
        duplicate_part(&mut d, 1).unwrap();
        delete_part(&mut d, 2).unwrap();
        assert_eq!(d.parts_count(), 2);
        assert!(d.pins.iter().all(|p| p.number != "2"), "part B's pin is gone");
        let moved = d.pins.iter().find(|p| p.number == "3").unwrap();
        assert_eq!(moved.part, 2, "part C is now part B");
        assert_eq!(d.graphics.iter().filter(|g| g.part() == 2).count(), 1);
        assert_eq!(d.graphics.len(), 2, "the removed part's line is gone");
    }

    #[test]
    fn the_last_part_cannot_be_deleted_and_one_part_left_is_the_whole_symbol() {
        let mut one = blank();
        add_pin(&mut one, [0.0, 0.0]);
        assert!(delete_part(&mut one, 1).is_err());
        assert!(delete_part(&mut quad(), 0).is_err(), "part 0 is not a part");
        let mut d = quad();
        delete_part(&mut d, 2).unwrap();
        assert_eq!(d.parts_count(), 1);
        assert!(
            d.pins.iter().all(|p| p.part == 0) && d.graphics.iter().all(|g| g.part() == 0),
            "one part left: common to all"
        );
    }

    #[test]
    fn a_new_object_takes_the_part_shown_and_can_be_moved_to_another() {
        let mut d = quad();
        let it = add_pin_dir(&mut d, [40.0, 0.0], 0);
        set_item_part(&mut d, it, 2);
        assert_eq!(item_part(&d, it), 2);
        assert!(editable(&d, it, 2) && !editable(&d, it, 1));
        set_item_part(&mut d, it, 0);
        assert!(
            editable(&d, it, 0) && greyed(&d, it, 1),
            "moved to all parts: it is grey on the parts' canvases"
        );
    }

    #[test]
    fn a_part_canvas_edits_its_objects_and_greys_the_common_ones() {
        let d = quad();
        let (one, two, common) = (Item::Pin(0), Item::Pin(1), Item::Pin(2));
        assert!(editable(&d, one, 1) && !shown(&d, two, 1), "part B is not shown on part A");
        assert!(
            greyed(&d, common, 1) && !editable(&d, common, 1),
            "the supply is grey and not editable on part A"
        );
        assert!(
            editable(&d, common, 0) && !shown(&d, one, 0),
            "All parts shows and edits only the common objects"
        );
        assert!(!greyed(&d, common, 0));
        // the pointer over pin 2 takes nothing on part A; over part B it takes that pin
        let m = est();
        let at = [-20.0, 10.0];
        assert_eq!(hit_where(&d, at, 1.0, &m, |it| editable(&d, it, 1)), None);
        assert_eq!(hit_where(&d, at, 1.0, &m, |it| editable(&d, it, 2)), Some(two));
        // the drawn copy of part A keeps the common objects and its own
        let on_a = keep_items(&d, |it| shown(&d, it, 1));
        assert_eq!(on_a.pins.len(), 2);
        assert_eq!(on_a.graphics.len(), 1);
    }

    #[test]
    fn a_symbol_with_one_part_is_edited_whole() {
        let mut d = blank();
        add_pin(&mut d, [0.0, 0.0]);
        assert!(editable(&d, Item::Pin(0), 0) && editable(&d, Item::Pin(0), 1));
        assert!(!greyed(&d, Item::Pin(0), 1));
    }

    #[test]
    fn the_part_of_a_text_is_set_and_read_like_the_others() {
        let mut d = quad();
        let t = add_text(&mut d, [0.0, 0.0], "T", 0);
        set_item_part(&mut d, t, 2);
        assert_eq!(item_part(&d, t), 2);
        assert!(editable(&d, t, 2) && !editable(&d, t, 1));
    }

    #[test]
    fn the_part_of_a_pin_and_a_shape_is_kept_when_it_is_moved_and_turned() {
        let mut d = quad();
        let before = d.clone();
        move_items(&mut d, &[Item::Pin(1), Item::Graphic(1)], [5.0, 5.0]);
        rotate_items(&mut d, &[Item::Pin(1), Item::Graphic(1)], [0.0, 0.0]);
        assert_eq!(d.pins[1].part, 2);
        assert_eq!(d.graphics[1].part(), 2);
        assert_ne!(d.pins[1].pos, before.pins[1].pos);
    }

    /// A polyline of four points (three segments) and a line joined to its end, and one far away.
    fn chain_def() -> SymbolDef {
        let mut d = blank();
        add_polyline(&mut d, vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [200.0, 100.0]]);
        add_line(&mut d, [200.0, 100.0], [300.0, 100.0]);
        add_line(&mut d, [500.0, 500.0], [600.0, 500.0]);
        add_line(&mut d, [300.0, 100.0], [300.0, 200.0]);
        d
    }

    #[test]
    fn a_segment_is_hit_on_its_own_part_of_a_polyline() {
        let d = chain_def();
        let m = &est();
        assert_eq!(hit(&d, [100.0, 50.0], 1.0, m), Some(Item::Seg(0, 1)));
        assert_eq!(hit(&d, [50.0, 0.0], 1.0, m), Some(Item::Seg(0, 0)));
        assert_eq!(hit(&d, [250.0, 100.0], 1.0, m), Some(Item::Graphic(1)), "a line is one segment");
    }

    #[test]
    fn a_segment_has_two_handles_at_its_ends_and_is_outlined_along_itself() {
        let d = chain_def();
        let hs = item_handles(&d, Item::Seg(0, 1));
        assert_eq!(hs, vec![(0, Handle::Vertex(1), [100.0, 0.0]), (0, Handle::Vertex(2), [100.0, 100.0])]);
        assert_eq!(outline_path(&d, Item::Seg(0, 1)), Some((vec![[100.0, 0.0], [100.0, 100.0]], false)));
        assert_eq!(
            handle_at(&d, &[Item::Seg(0, 1)], [0.0, 0.0], 1.0),
            None,
            "the far end of the polyline has no handle"
        );
        assert_eq!(handle_at(&d, &[Item::Seg(0, 1)], [100.0, 100.0], 1.0), Some((0, Handle::Vertex(2))));
    }

    #[test]
    fn moving_a_segment_moves_its_two_vertices_and_stretches_the_neighbours() {
        let mut d = chain_def();
        move_items(&mut d, &[Item::Seg(0, 1)], [20.0, 0.0]);
        assert!(matches!(&d.graphics[0], SymGraphic::Polyline { pts, .. } if *pts == vec![[0.0, 0.0], [120.0, 0.0], [120.0, 100.0], [200.0, 100.0]]));
        // Two segments of one polyline move each of their vertices once.
        move_items(&mut d, &[Item::Seg(0, 0), Item::Seg(0, 1)], [0.0, 10.0]);
        assert!(matches!(&d.graphics[0], SymGraphic::Polyline { pts, .. } if pts[0] == [0.0, 10.0] && pts[1] == [120.0, 10.0] && pts[2] == [120.0, 110.0]));
        assert!(matches!(&d.graphics[0], SymGraphic::Polyline { pts, .. } if pts[3] == [200.0, 100.0]));
    }

    #[test]
    fn deleting_a_middle_segment_splits_the_polyline_and_an_end_one_shortens_it() {
        let mut d = chain_def();
        delete_items(&mut d, &[Item::Seg(0, 1)]);
        // The two pieces are lines (two points each): the first in place, the second added at the end.
        assert!(matches!(&d.graphics[0], SymGraphic::Line { a, b, .. } if *a == [0.0, 0.0] && *b == [100.0, 0.0]));
        assert!(matches!(d.graphics.last(), Some(SymGraphic::Line { a, b, .. }) if *a == [100.0, 100.0] && *b == [200.0, 100.0]));
        let mut d = chain_def();
        delete_items(&mut d, &[Item::Seg(0, 0)]);
        assert!(matches!(&d.graphics[0], SymGraphic::Polyline { pts, .. } if *pts == vec![[100.0, 0.0], [100.0, 100.0], [200.0, 100.0]]));
        // A polyline of one segment that loses it is gone.
        let mut d = blank();
        add_polyline(&mut d, vec![[0.0, 0.0], [10.0, 0.0]]);
        delete_items(&mut d, &[Item::Seg(0, 0)]);
        assert!(d.graphics.is_empty());
    }

    #[test]
    fn a_segment_is_copied_as_a_line() {
        let d = chain_def();
        let clip = copy_items(&d, &[Item::Seg(0, 2)], &est());
        assert!(matches!(&clip.graphics[..], [SymGraphic::Line { a, b, .. }] if *a == [100.0, 100.0] && *b == [200.0, 100.0]));
    }

    #[test]
    fn a_chain_is_the_polyline_and_every_line_joined_to_it_end_to_end() {
        let d = chain_def();
        // Line 1 joins the polyline's end; line 3 joins line 1's end; line 2 is far away.
        assert_eq!(chain_of(&d, 0), vec![0, 1, 3]);
        assert_eq!(chain_of(&d, 3), vec![0, 1, 3], "the same chain from any of its lines");
        assert_eq!(chain_of(&d, 2), vec![2]);
        // A polygon is a shape of its own.
        let mut p = blank();
        add_polygon(&mut p, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
        assert_eq!(chain_of(&p, 0), vec![0]);
    }

    #[test]
    fn the_shared_value_of_several_objects_is_the_value_they_all_have_or_none() {
        assert_eq!(crate::ui_kit::mixed::common([Some(0.2), Some(0.2)]), Some(Some(0.2)));
        assert_eq!(crate::ui_kit::mixed::common([Some(0.2), None]), None, "mixed");
    }

    #[test]
    fn a_width_and_a_colour_are_set_on_every_styled_graphic_and_only_once_changed() {
        let mut d = blank();
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        add_rect(&mut d, [0.0, 0.0], [10.0, 10.0]);
        add_text(&mut d, [0.0, 0.0], "T", 0);
        let gis = [0, 1, 2];
        assert!(set_width(&mut d, &gis, Some(0.2)), "two styled graphics changed");
        assert!(matches!(&d.graphics[0], SymGraphic::Line { style, .. } if style.width == Some(0.2)));
        assert!(matches!(&d.graphics[1], SymGraphic::Rect { style, .. } if style.width == Some(0.2)));
        assert!(!set_width(&mut d, &gis, Some(0.2)), "the same value is no change");
        assert!(set_line_colour(&mut d, &gis, Some([1, 2, 3, 255])));
        assert!(matches!(&d.graphics[0], SymGraphic::Line { style, .. } if style.line_color == Some([1, 2, 3, 255])));
    }

    #[test]
    fn a_fill_is_set_on_the_fillable_shapes_only() {
        let mut d = blank();
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        add_circle(&mut d, [0.0, 0.0], 5.0);
        assert!(set_fill_mode(&mut d, &[0, 1], FillMode::None));
        assert_eq!(fill_mode_of(&d.graphics[1]), FillMode::None);
        assert!(matches!(&d.graphics[0], SymGraphic::Line { .. }), "a line has no fill");
        assert!(set_fill_colour(&mut d, &[0, 1], Some([9, 9, 9, 255])));
        assert!(matches!(&d.graphics[1], SymGraphic::Circle { style, .. } if style.fill_color == Some([9, 9, 9, 255])));
    }

    #[test]
    fn the_kind_fields_apply_to_their_own_objects() {
        let mut d = blank();
        add_circle(&mut d, [0.0, 0.0], 5.0);
        add_circle(&mut d, [0.0, 0.0], 7.0);
        assert!(set_radius(&mut d, &[0, 1], 10.0));
        assert!(matches!(&d.graphics[1], SymGraphic::Circle { r, .. } if *r == 10.0));
        assert!(!set_stroke(&mut d, &[0], SymStroke::Thick14), "a circle has no stroke");
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        assert!(set_stroke(&mut d, &[2], SymStroke::Thick16));
        assert!(matches!(&d.graphics[2], SymGraphic::Line { stroke, .. } if *stroke == SymStroke::Thick16));
        add_text(&mut d, [0.0, 0.0], "A", 0);
        assert!(set_text_size(&mut d, &[3], 8.0));
        assert!(edit_looks(&mut d, &[3], |s| s.bold = true));
        assert!(matches!(&d.graphics[3], SymGraphic::Text { size, style: Some(s), align, .. } if *size == 8.0 && s.bold && *align == TextAlign::LeftCenter));
    }

    #[test]
    fn the_box_of_several_objects_is_the_union_of_theirs() {
        let mut d = blank();
        add_line(&mut d, [0.0, 0.0], [10.0, 0.0]);
        add_line(&mut d, [-5.0, 20.0], [4.0, 30.0]);
        assert_eq!(items_box(&d, &[Item::Graphic(0), Item::Graphic(1)], &est()), Some(([-5.0, 0.0], [10.0, 30.0])));
        assert_eq!(items_box(&d, &[], &est()), None);
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use crate::model::{PinDef, PinType, SymbolDef};

    fn sym() -> SymbolDef {
        empty_def()
    }

    fn pin(number: &str, pos: [f32; 2]) -> PinDef {
        PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir: 0,
            show_number: true,
            show_name: false,
            part: 0,
        }
    }

    #[test]
    fn a_pasted_pin_keeps_its_number_when_no_pin_has_it() {
        let mut src = sym();
        src.pins.push(pin("7", [0.0, 0.0]));
        let clip = copy_items(&src, &[Item::Pin(0)], &Estimate);
        let mut dst = sym();
        dst.pins.push(pin("1", [0.0, 0.0]));
        let items = paste(&mut dst, &clip, [30.0, 0.0]);
        assert_eq!(items, vec![Item::Pin(1)]);
        assert_eq!(dst.pins[1].number, "7", "a free number is kept");
        assert_eq!(dst.pins[1].pos, [30.0, 0.0]);
    }

    #[test]
    fn a_pasted_pin_whose_number_is_taken_gets_the_next_free_one() {
        let mut d = sym();
        d.pins.push(pin("1", [0.0, 0.0]));
        d.pins.push(pin("2", [0.0, 10.0]));
        let clip = copy_items(&d, &[Item::Pin(0)], &Estimate);
        paste(&mut d, &clip, [30.0, 0.0]);
        assert_eq!(d.pins[2].number, "3", "the copy of pin 1 takes the smallest free number");
        let mut uniq: Vec<&str> = d.pins.iter().map(|p| p.number.as_str()).collect();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), d.pins.len(), "pin numbers stay unique");
    }
}

#[cfg(test)]
mod turn_direction_tests {
    use super::*;

    #[test]
    fn a_space_turn_is_counter_clockwise_on_the_screen() {
        // y points down: +x (right) goes to -y (up), up to left, left to down, down to right.
        assert_eq!(turn([1.0, 0.0], [0.0, 0.0]), [0.0, -1.0]);
        assert_eq!(turn([0.0, -1.0], [0.0, 0.0]), [-1.0, 0.0]);
        assert_eq!(turn([-1.0, 0.0], [0.0, 0.0]), [0.0, 1.0]);
        assert_eq!(turn([0.0, 1.0], [0.0, 0.0]), [1.0, 0.0]);
        // A pin pointing right (0) points up (3) after one press, and up points left (2).
        assert_eq!(turn_pin_dir(0), 3);
        assert_eq!(turn_pin_dir(3), 2);
    }
}
