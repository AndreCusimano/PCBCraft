//! Edits of the footprint canvas (the Footprints document), as plain functions on a `FootprintDef`: placing pads,
//! holes, lines, arcs and rectangles; hit testing and rectangle selection; moving (already snapped by the caller),
//! turning, deleting, copying and pasting; and the undo history. Every edit keeps the definition valid for
//! `lib_edit` (unique pad numbers, positive pad sizes). The canvas (`fp_canvas.rs`) draws and reads the pointer.

use crate::lib_edit;
use crate::model::{FootprintDef, FpGraphic, FpText, Layer, PadDef, PadLayers, PadShape};
pub use crate::pcb::fp_paint::{pad_hidden, text_box, view_bounds as bounds};
use crate::pcb::fp_preview::pad_outline;
use crate::units::{Nm, Pt};

/// Layer of the top courtyard outline (the placement clearance on the top side); the courtyard box of the
/// definition follows the rectangles drawn on a courtyard layer.
pub const COURTYARD: Layer = Layer::CourtyardTop;
/// Layer of the assembly outline.
pub const ASSEMBLY: Layer = Layer::Mechanical(13);
/// Layer of the silkscreen lines and arcs drawn on the canvas.
pub const SILK: Layer = Layer::TopOverlay;
/// Stroke widths of the outlines drawn with the tools.
pub const SILK_WIDTH: Nm = Nm(200_000);
pub const COURTYARD_WIDTH: Nm = Nm(50_000);
pub const ASSEMBLY_WIDTH: Nm = Nm(100_000);
/// Diameter of a non-plated hole placed with the Hole tool.
pub const HOLE_DIAMETER: Nm = Nm(3_200_000);

/// One object of the footprint: a pad, a non-plated hole, a graphic or a text, by its index in the definition, or a
/// 3D model (its index in `FootprintDef::models`), picked by its projection on the 2D canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Pad(usize),
    Npth(usize),
    Graphic(usize),
    Text(usize),
    Model(usize),
}

/// Millimetres of a length in nanometres.
pub fn mm(v: Nm) -> f64 {
    v.0 as f64 / 1e6
}

/// A point in millimetres.
pub fn pt_mm(p: Pt) -> [f64; 2] {
    [mm(p[0]), mm(p[1])]
}

/// The point (x, y) millimetres as a `Pt`.
#[cfg(test)]
pub fn pt_at(x: f64, y: f64) -> Pt {
    [Nm::from_mm(x), Nm::from_mm(y)]
}

pub fn add(a: Pt, b: Pt) -> Pt {
    [Nm(a[0].0 + b[0].0), Nm(a[1].0 + b[1].0)]
}

pub fn sub(a: Pt, b: Pt) -> Pt {
    [Nm(a[0].0 - b[0].0), Nm(a[1].0 - b[1].0)]
}

/// The nearest multiple of `grid` (`grid` zero: no snapping).
pub fn snap(v: Nm, grid: Nm) -> Nm {
    if grid.0 <= 0 {
        return v;
    }
    Nm((v.0 as f64 / grid.0 as f64).round() as i64 * grid.0)
}

pub fn snap_pt(p: Pt, grid: Nm) -> Pt {
    [snap(p[0], grid), snap(p[1], grid)]
}

/// Whether `it` still names an object of `def` (after an undo or a delete).
pub fn valid(def: &FootprintDef, it: Item) -> bool {
    match it {
        Item::Pad(i) => i < def.pads.len(),
        Item::Npth(i) => i < def.npth.len(),
        Item::Graphic(i) => i < def.graphics.len(),
        Item::Text(i) => i < def.texts.len(),
        Item::Model(i) => i < def.models.len(),
    }
}

/// The smallest pad number (1, 2, ...) that no pad of `def` has.
pub fn next_pad_number(def: &FootprintDef) -> String {
    (1u32..)
        .map(|n| n.to_string())
        .find(|s| !def.pads.iter().any(|p| p.number == *s))
        .unwrap_or_default()
}

/// A surface-mount pad on copper `side` (Top or Bottom).
pub fn smd_pad(number: &str, at: Pt, size: [Nm; 2], side: PadLayers) -> PadDef {
    PadDef {
        number: number.into(),
        pos: at,
        size,
        shape: PadShape::Rect,
        layers: side,
        paste: true,
        ..Default::default()
    }
}

/// A drilled pad on every copper layer, round, with a hole of `hole`.
pub fn tht_pad(number: &str, at: Pt, size: [Nm; 2], hole: Nm) -> PadDef {
    PadDef {
        number: number.into(),
        pos: at,
        size,
        shape: PadShape::Round,
        hole,
        layers: PadLayers::Through,
        paste: false,
        ..Default::default()
    }
}

pub fn is_tht(p: &PadDef) -> bool {
    p.layers == PadLayers::Through
}

/// Turns a pad into a through-hole pad (with a hole of 60 % of its short side when it has none) or back into a
/// surface-mount pad on the top copper (the hole and the slot go).
pub fn set_tht(p: &mut PadDef, tht: bool) {
    if tht && !is_tht(p) {
        p.layers = PadLayers::Through;
        p.paste = false;
        if p.hole.0 <= 0 {
            p.hole = Nm(p.size[0].0.min(p.size[1].0) * 6 / 10);
        }
    } else if !tht && is_tht(p) {
        p.layers = PadLayers::Top;
        p.paste = true;
        p.hole = Nm::ZERO;
        p.slot = Nm::ZERO;
    }
}

/// A point of the footprint frame in the frame of a pad at `at` turned by `turn` degrees: the inverse of the turn the
/// pad applies to its custom outline (see `draw2d::pad_outline_mm`).
pub fn to_pad_frame(at: Pt, turn: f32, q: Pt) -> Pt {
    let (dx, dy) = ((q[0].0 - at[0].0) as f64, (q[1].0 - at[1].0) as f64);
    let (sin, cos) = (turn as f64).to_radians().sin_cos();
    [Nm((dx * cos + dy * sin).round() as i64), Nm((dy * cos - dx * sin).round() as i64)]
}

/// A plated hole: a through-hole pad without a number, its copper the size of the hole (no ring beyond the drill).
pub fn plated_hole(at: Pt, diameter: Nm) -> PadDef {
    PadDef {
        number: String::new(),
        pos: at,
        size: [diameter; 2],
        shape: PadShape::Round,
        hole: diameter,
        layers: PadLayers::Through,
        paste: false,
        ..Default::default()
    }
}

/// Distance between two points, millimetres.
pub fn mm_dist(a: Pt, b: Pt) -> f64 {
    let (dx, dy) = ((a[0].0 - b[0].0) as f64, (a[1].0 - b[1].0) as f64);
    (dx * dx + dy * dy).sqrt() / 1e6
}

/// Adds a pad; returns its item.
pub fn place_pad(def: &mut FootprintDef, pad: PadDef) -> Result<Item, String> {
    lib_edit::add_pad(def, pad)?;
    Ok(Item::Pad(def.pads.len() - 1))
}

pub fn place_npth(def: &mut FootprintDef, at: Pt, diameter: Nm) -> Item {
    def.npth.push((at, diameter));
    Item::Npth(def.npth.len() - 1)
}

/// Renames pad `i`. Refuses an empty number or one another pad has.
pub fn rename_pad(def: &mut FootprintDef, i: usize, name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("A pad needs a number".into());
    }
    if def.pads.iter().enumerate().any(|(k, p)| k != i && p.number == n) {
        return Err(format!("Pad {n} already exists"));
    }
    def.pads[i].number = n.to_string();
    Ok(())
}

/// Adds a line on `layer`.
pub fn add_line(def: &mut FootprintDef, layer: Layer, a: Pt, b: Pt, width: Nm) -> Item {
    def.graphics.push(FpGraphic::Line { layer, a, b, width });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds the lines of a chain through `pts` on `layer` (closed back to the first point when `closed`), one line per
/// segment; returns them. Nothing for fewer than two points.
pub fn add_line_chain(def: &mut FootprintDef, layer: Layer, pts: &[Pt], closed: bool, width: Nm) -> Vec<Item> {
    if pts.len() < 2 {
        return vec![];
    }
    let mut out: Vec<Item> = pts.windows(2).map(|w| add_line(def, layer, w[0], w[1], width)).collect();
    if closed && pts.len() >= 3 {
        out.push(add_line(def, layer, pts[pts.len() - 1], pts[0], width));
    }
    out
}

/// The arc with centre `c` that starts at `start` and turns counter-clockwise to the direction of `end`.
pub fn arc_through(layer: Layer, c: Pt, start: Pt, end: Pt, width: Nm) -> FpGraphic {
    let (cm, sm, em) = (pt_mm(c), pt_mm(start), pt_mm(end));
    let r = dist(cm, sm);
    let s = (sm[1] - cm[1]).atan2(sm[0] - cm[0]).to_degrees();
    let e = (em[1] - cm[1]).atan2(em[0] - cm[0]).to_degrees();
    let sweep = (e - s).rem_euclid(360.0);
    FpGraphic::Arc {
        layer,
        c,
        r: Nm::from_mm(r),
        start_deg: s as f32,
        end_deg: (s + sweep) as f32,
        width,
    }
}

/// Adds a rectangle with opposite corners `a` and `b` on `layer` (one object, stroked with `width`). A rectangle on a
/// courtyard layer also sets the courtyard box of the definition.
pub fn add_rectangle(def: &mut FootprintDef, layer: Layer, a: Pt, b: Pt, width: Nm) -> Item {
    let (mn, mx) = (min_pt(a, b), max_pt(a, b));
    if layer == COURTYARD || layer == Layer::CourtyardBottom {
        def.courtyard = [mn, mx];
    }
    def.graphics.push(FpGraphic::Rect {
        layer,
        a: mn,
        b: mx,
        width,
        r: Nm::ZERO,
    });
    Item::Graphic(def.graphics.len() - 1)
}

/// Adds a circle with centre `c` and radius `r` on `layer`, stroked with `width`.
pub fn add_circle(def: &mut FootprintDef, layer: Layer, c: Pt, r: Nm, width: Nm) -> Item {
    def.graphics.push(FpGraphic::Circle { layer, c, r, width });
    Item::Graphic(def.graphics.len() - 1)
}

fn min_pt(a: Pt, b: Pt) -> Pt {
    [Nm(a[0].0.min(b[0].0)), Nm(a[1].0.min(b[1].0))]
}

fn max_pt(a: Pt, b: Pt) -> Pt {
    [Nm(a[0].0.max(b[0].0)), Nm(a[1].0.max(b[1].0))]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Distance from `q` to the segment `a`-`b` (millimetres).
fn seg_dist(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    dist(q, [a[0] + t * dx, a[1] + t * dy])
}

/// Even-odd test: whether `q` is inside the polygon `poly`.
fn inside(poly: &[[f64; 2]], q: [f64; 2]) -> bool {
    let mut c = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

fn pad_hit(p: &PadDef, q: [f64; 2], tol: f64) -> bool {
    let poly: Vec<[f64; 2]> = pad_outline(p).iter().map(|v| [v.x as f64, v.y as f64]).collect();
    if poly.len() < 3 {
        return false;
    }
    inside(&poly, q) || (0..poly.len()).any(|k| seg_dist(q, poly[k], poly[(k + 1) % poly.len()]) <= tol)
}

/// Distance from `q` to a graphic's centre line (millimetres): a line's segment, a circle's ring, an arc's sweep.
fn graphic_centre_dist(g: &FpGraphic, q: [f64; 2]) -> f64 {
    match g {
        FpGraphic::Rect { .. } => g.primitives().iter().map(|s| graphic_centre_dist(s, q)).fold(f64::INFINITY, f64::min),
        FpGraphic::Line { a, b, .. } => seg_dist(q, pt_mm(*a), pt_mm(*b)),
        FpGraphic::Circle { c, r, .. } => (dist(q, pt_mm(*c)) - mm(*r)).abs(),
        FpGraphic::Arc { c, r, start_deg, end_deg, .. } => {
            let (cm, rr) = (pt_mm(*c), mm(*r));
            let ang = (q[1] - cm[1]).atan2(q[0] - cm[0]).to_degrees() as f32;
            let sweep = end_deg - start_deg;
            if (ang - start_deg).rem_euclid(360.0) <= sweep {
                (dist(q, cm) - rr).abs()
            } else {
                let at = |deg: f32| {
                    let t = (deg as f64).to_radians();
                    [cm[0] + rr * t.cos(), cm[1] + rr * t.sin()]
                };
                dist(q, at(*start_deg)).min(dist(q, at(*end_deg)))
            }
        }
    }
}

/// Distance from `q` to the drawn edge of a graphic's stroke (millimetres): the centre line distance less half the
/// stroke width, so a thick line or ring is hit across its whole width, and a dot (radius within half the width of
/// zero) is hit anywhere inside it. Negative inside the stroke.
pub fn graphic_gap(g: &FpGraphic, q: [f64; 2]) -> f64 {
    match g {
        FpGraphic::Rect { .. } => g.primitives().iter().map(|s| graphic_gap(s, q)).fold(f64::INFINITY, f64::min),
        // A circle is the band from r - w/2 to r + w/2 (no hole below zero): outside it or inside its hole.
        FpGraphic::Circle { c, r, width, .. } => {
            let (d, rr, half) = (dist(q, pt_mm(*c)), mm(*r), mm(*width) / 2.0);
            let outside = d - (rr + half);
            // Only a ring with a hole has an inner edge; a dot (r <= w/2) is filled to its centre.
            if rr > half {
                outside.max((rr - half) - d)
            } else {
                outside
            }
        }
        FpGraphic::Line { width, .. } | FpGraphic::Arc { width, .. } => graphic_centre_dist(g, q) - mm(*width) / 2.0,
    }
}

/// The layer of a graphic.
pub fn graphic_layer(g: &FpGraphic) -> Layer {
    g.layer()
}

/// The topmost object under `q` (millimetres) within `tol` millimetres: pads first, then holes, then graphics. Objects
/// on a layer in `hidden` are not picked.
pub fn hit(def: &FootprintDef, q: [f64; 2], tol: f64, hidden: &[Layer]) -> Option<Item> {
    if let Some(i) = def.pads.iter().rposition(|p| !pad_hidden(p, hidden) && pad_hit(p, q, tol)) {
        return Some(Item::Pad(i));
    }
    if let Some(i) = def.npth.iter().rposition(|(c, d)| dist(q, pt_mm(*c)) <= mm(*d) / 2.0 + tol) {
        return Some(Item::Npth(i));
    }
    if let Some(i) = def
        .graphics
        .iter()
        .rposition(|g| !hidden.contains(&graphic_layer(g)) && graphic_gap(g, q) <= tol)
    {
        return Some(Item::Graphic(i));
    }
    def.texts
        .iter()
        .rposition(|t| !hidden.contains(&t.layer) && text_hit(t, q, tol))
        .map(Item::Text)
}

/// The object under the point `q` (millimetres): the objects of `hit`, then the 3D models whose projection
/// (`bodies`, one outline per model, footprint mm) holds it. The bodies are hit last.
pub fn pick(def: &FootprintDef, q: [f64; 2], tol: f64, hidden: &[Layer], bodies: &[Vec<[f64; 2]>]) -> Option<Item> {
    hit(def, q, tol, hidden).or_else(|| {
        bodies
            .iter()
            .rposition(|poly| crate::pcb::body_proj::inside_convex(poly, q, tol))
            .map(Item::Model)
    })
}

/// Whether `q` is in the box of a text, widened by `tol`.
fn text_hit(t: &FpText, q: [f64; 2], tol: f64) -> bool {
    let (lo, hi) = text_box(t);
    q[0] >= lo[0] - tol && q[0] <= hi[0] + tol && q[1] >= lo[1] - tol && q[1] <= hi[1] + tol
}

/// Sets the layer of the graphics among `items` (pads and holes have none). Returns how many changed.
pub fn set_layer(def: &mut FootprintDef, items: &[Item], layer: Layer) -> usize {
    let mut n = 0;
    for it in items {
        let Item::Graphic(i) = *it else { continue };
        let Some(g) = def.graphics.get_mut(i) else { continue };
        let slot = match g {
            FpGraphic::Line { layer, .. } | FpGraphic::Circle { layer, .. } | FpGraphic::Arc { layer, .. } | FpGraphic::Rect { layer, .. } => layer,
        };
        if *slot != layer {
            *slot = layer;
            n += 1;
        }
    }
    for it in items {
        let Item::Text(i) = *it else { continue };
        let Some(t) = def.texts.get_mut(i) else { continue };
        if t.layer != layer {
            t.layer = layer;
            n += 1;
        }
    }
    n
}

/// The objects inside the rectangle `mn`..`mx` (millimetres) whose layer is not in `hidden`: pads and holes by their
/// centre, lines when both ends are inside, arcs and circles by their centre.
pub fn in_rect(def: &FootprintDef, mn: [f64; 2], mx: [f64; 2], hidden: &[Layer]) -> Vec<Item> {
    let inr = |p: [f64; 2]| p[0] >= mn[0] && p[0] <= mx[0] && p[1] >= mn[1] && p[1] <= mx[1];
    let mut out = vec![];
    out.extend(
        def.pads
            .iter()
            .enumerate()
            .filter(|(_, p)| !pad_hidden(p, hidden) && inr(pt_mm(p.pos)))
            .map(|(i, _)| Item::Pad(i)),
    );
    out.extend(def.npth.iter().enumerate().filter(|(_, (c, _))| inr(pt_mm(*c))).map(|(i, _)| Item::Npth(i)));
    for (i, g) in def.graphics.iter().enumerate() {
        if hidden.contains(&graphic_layer(g)) {
            continue;
        }
        let inside = match g {
            FpGraphic::Line { a, b, .. } | FpGraphic::Rect { a, b, .. } => inr(pt_mm(*a)) && inr(pt_mm(*b)),
            FpGraphic::Circle { c, .. } | FpGraphic::Arc { c, .. } => inr(pt_mm(*c)),
        };
        if inside {
            out.push(Item::Graphic(i));
        }
    }
    out.extend(
        def.texts
            .iter()
            .enumerate()
            .filter(|(_, t)| !hidden.contains(&t.layer) && inr(pt_mm(t.pos)))
            .map(|(i, _)| Item::Text(i)),
    );
    out
}

/// The points that place an object: a pad or hole centre, the ends of a line, the centre of an arc or circle.
fn anchors(def: &FootprintDef, it: Item) -> Vec<Pt> {
    match it {
        Item::Pad(i) => vec![def.pads[i].pos],
        Item::Npth(i) => vec![def.npth[i].0],
        Item::Graphic(i) => match &def.graphics[i] {
            FpGraphic::Line { a, b, .. } | FpGraphic::Rect { a, b, .. } => vec![*a, *b],
            FpGraphic::Circle { c, .. } | FpGraphic::Arc { c, .. } => vec![*c],
        },
        Item::Text(i) => vec![def.texts[i].pos],
        // The model's origin on the footprint: its offset is in the 3D frame, where y is mirrored.
        Item::Model(i) => vec![[def.models[i].offset[0], Nm(-def.models[i].offset[1].0)]],
    }
}

/// The middle of the anchors of `items` (the turning centre and the paste reference).
pub fn centre(def: &FootprintDef, items: &[Item]) -> Option<Pt> {
    let pts: Vec<Pt> = items.iter().flat_map(|it| anchors(def, *it)).collect();
    let first = *pts.first()?;
    let (mut mn, mut mx) = (first, first);
    for p in &pts {
        mn = min_pt(mn, *p);
        mx = max_pt(mx, *p);
    }
    Some([Nm((mn[0].0 + mx[0].0) / 2), Nm((mn[1].0 + mx[1].0) / 2)])
}

fn move_graphic(g: &mut FpGraphic, d: Pt) {
    match g {
        FpGraphic::Line { a, b, .. } | FpGraphic::Rect { a, b, .. } => {
            *a = add(*a, d);
            *b = add(*b, d);
        }
        FpGraphic::Circle { c, .. } | FpGraphic::Arc { c, .. } => *c = add(*c, d),
    }
}

/// Moves the objects by `d`.
pub fn move_items(def: &mut FootprintDef, items: &[Item], d: Pt) {
    for it in items {
        match *it {
            Item::Pad(i) => def.pads[i].pos = add(def.pads[i].pos, d),
            Item::Npth(i) => def.npth[i].0 = add(def.npth[i].0, d),
            Item::Graphic(i) => move_graphic(&mut def.graphics[i], d),
            Item::Text(i) => def.texts[i].pos = add(def.texts[i].pos, d),
            Item::Model(i) => {
                // The offset is in the 3D frame, where y is mirrored: a move of +y on the footprint is -y of the offset.
                let m = &mut def.models[i];
                m.offset[0] = Nm(m.offset[0].0 + d[0].0);
                m.offset[1] = Nm(m.offset[1].0 - d[1].0);
            }
        }
    }
}

/// Turns a point a quarter turn counter-clockwise on the screen (y down, so +x goes to -y) about `c`.
fn turn(p: Pt, c: Pt) -> Pt {
    let (dx, dy) = (p[0].0 - c[0].0, p[1].0 - c[1].0);
    [Nm(c[0].0 + dy), Nm(c[1].0 - dx)]
}

/// Turns the objects a quarter turn about `c`. Pads turn with their own rotation too.
pub fn rotate_items(def: &mut FootprintDef, items: &[Item], c: Pt) {
    for it in items {
        match *it {
            Item::Pad(i) => {
                let p = &mut def.pads[i];
                p.pos = turn(p.pos, c);
                p.rot_deg = (p.rot_deg - 90.0).rem_euclid(360.0);
            }
            Item::Npth(i) => def.npth[i].0 = turn(def.npth[i].0, c),
            Item::Graphic(i) => match &mut def.graphics[i] {
                FpGraphic::Line { a, b, .. } | FpGraphic::Rect { a, b, .. } => {
                    *a = turn(*a, c);
                    *b = turn(*b, c);
                }
                FpGraphic::Circle { c: cc, .. } => *cc = turn(*cc, c),
                FpGraphic::Arc { c: cc, start_deg, end_deg, .. } => {
                    *cc = turn(*cc, c);
                    *start_deg = (*start_deg - 90.0).rem_euclid(360.0);
                    *end_deg = (*end_deg - 90.0).rem_euclid(360.0);
                }
            },
            Item::Text(i) => {
                let t = &mut def.texts[i];
                t.pos = turn(t.pos, c);
                t.rot_deg = (t.rot_deg - 90.0).rem_euclid(360.0);
            }
            Item::Model(i) => {
                // The model turns about Z: its offset turns with the same counter-clockwise quarter (the 3D Z
                // axis points at the viewer, so +90 about Z is counter-clockwise on this top view too).
                let m = &mut def.models[i];
                let p = turn([m.offset[0], m.offset[1]], c);
                m.offset = [p[0], p[1], m.offset[2]];
                m.rot_deg[2] = (m.rot_deg[2] + 90.0).rem_euclid(360.0);
            }
        }
    }
}

/// Removes the objects.
pub fn delete_items(def: &mut FootprintDef, items: &[Item]) {
    let mut pads: Vec<usize> = items.iter().filter_map(|it| if let Item::Pad(i) = it { Some(*i) } else { None }).collect();
    let mut npth: Vec<usize> = items.iter().filter_map(|it| if let Item::Npth(i) = it { Some(*i) } else { None }).collect();
    let mut gr: Vec<usize> = items.iter().filter_map(|it| if let Item::Graphic(i) = it { Some(*i) } else { None }).collect();
    let mut tx: Vec<usize> = items.iter().filter_map(|it| if let Item::Text(i) = it { Some(*i) } else { None }).collect();
    pads.sort_unstable_by(|a, b| b.cmp(a));
    npth.sort_unstable_by(|a, b| b.cmp(a));
    gr.sort_unstable_by(|a, b| b.cmp(a));
    tx.sort_unstable_by(|a, b| b.cmp(a));
    for i in tx {
        if i < def.texts.len() {
            def.texts.remove(i);
        }
    }
    for i in pads {
        if i < def.pads.len() {
            def.pads.remove(i);
        }
    }
    for i in npth {
        if i < def.npth.len() {
            def.npth.remove(i);
        }
    }
    for i in gr {
        if i < def.graphics.len() {
            def.graphics.remove(i);
        }
    }
}

/// Copied objects; `at` is their middle, the point a paste is placed from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub pads: Vec<PadDef>,
    pub npth: Vec<(Pt, Nm)>,
    pub graphics: Vec<FpGraphic>,
    pub texts: Vec<FpText>,
    pub at: Pt,
}

pub fn copy_items(def: &FootprintDef, items: &[Item]) -> Clip {
    let mut c = Clip {
        at: centre(def, items).unwrap_or([Nm::ZERO; 2]),
        ..Clip::default()
    };
    for it in items {
        match *it {
            Item::Pad(i) => c.pads.push(def.pads[i].clone()),
            Item::Npth(i) => c.npth.push(def.npth[i]),
            Item::Graphic(i) => c.graphics.push(def.graphics[i].clone()),
            Item::Text(i) => c.texts.push(def.texts[i].clone()),
            // A 3D model is not copied (it belongs to the footprint's model list).
            Item::Model(_) => {}
        }
    }
    c
}

/// Pastes `clip` moved by `d`. Pads get the next free numbers. Returns the new objects.
pub fn paste(def: &mut FootprintDef, clip: &Clip, d: Pt) -> Vec<Item> {
    let mut out = vec![];
    for p in &clip.pads {
        let mut q = p.clone();
        q.pos = add(q.pos, d);
        q.number = next_pad_number(def);
        def.pads.push(q);
        out.push(Item::Pad(def.pads.len() - 1));
    }
    for (c, r) in &clip.npth {
        out.push(place_npth(def, add(*c, d), *r));
    }
    for g in &clip.graphics {
        let mut q = g.clone();
        move_graphic(&mut q, d);
        def.graphics.push(q);
        out.push(Item::Graphic(def.graphics.len() - 1));
    }
    for t in &clip.texts {
        let mut q = t.clone();
        q.pos = add(q.pos, d);
        def.texts.push(q);
        out.push(Item::Text(def.texts.len() - 1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Steps;

    fn mm_pt(x: f64, y: f64) -> Pt {
        pt_at(x, y)
    }

    fn empty() -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        }
    }

    fn sq(n: &str, x: f64) -> PadDef {
        smd_pad(n, mm_pt(x, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top)
    }

    #[test]
    fn numbering_takes_the_smallest_free_number() {
        let mut d = empty();
        assert_eq!(next_pad_number(&d), "1");
        for n in ["1", "2", "4"] {
            d.pads.push(sq(n, 0.0));
        }
        assert_eq!(next_pad_number(&d), "3");
        d.pads.push(sq("3", 0.0));
        assert_eq!(next_pad_number(&d), "5");
    }

    #[test]
    fn place_smd_and_through_hole_pads() {
        let mut d = empty();
        let n = next_pad_number(&d);
        let it = place_pad(&mut d, smd_pad(&n, mm_pt(-0.8, 0.0), [Nm::from_mm(0.9), Nm::from_mm(0.95)], PadLayers::Top)).unwrap();
        assert_eq!(it, Item::Pad(0));
        assert!(!is_tht(&d.pads[0]));
        assert_eq!(d.pads[0].hole, Nm::ZERO);

        let n = next_pad_number(&d);
        let it = place_pad(&mut d, tht_pad(&n, mm_pt(2.54, 0.0), [Nm::from_mm(1.7); 2], Nm::from_mm(1.0))).unwrap();
        assert_eq!(it, Item::Pad(1));
        assert!(is_tht(&d.pads[1]));
        assert_eq!(d.pads[1].number, "2");
        assert!(d.pads[1].hole.0 > 0);
    }

    #[test]
    fn duplicate_or_empty_pad_numbers_are_refused() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        assert!(place_pad(&mut d, sq("1", 1.0)).is_err());
        assert!(rename_pad(&mut d, 0, "  ").is_err());
        place_pad(&mut d, sq("2", 1.0)).unwrap();
        assert!(rename_pad(&mut d, 1, "1").is_err());
        rename_pad(&mut d, 1, "7").unwrap();
        assert_eq!(d.pads[1].number, "7");
    }

    #[test]
    fn set_tht_switches_both_ways() {
        let mut p = smd_pad("1", mm_pt(0.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Bottom);
        set_tht(&mut p, true);
        assert!(is_tht(&p) && p.hole.0 > 0 && !p.paste);
        set_tht(&mut p, false);
        assert_eq!((p.layers, p.hole, p.paste), (PadLayers::Top, Nm::ZERO, true));
    }

    #[test]
    fn snapping_rounds_to_the_grid() {
        let g = Nm::from_mm(0.1);
        assert_eq!(snap(Nm::from_mm(0.13), g), Nm::from_mm(0.1));
        assert_eq!(snap(Nm::from_mm(-0.13), g), Nm::from_mm(-0.1));
        assert_eq!(snap(Nm::from_mm(0.17), g), Nm::from_mm(0.2));
        assert_eq!(snap(Nm::from_mm(0.13), Nm::ZERO), Nm::from_mm(0.13));
    }

    #[test]
    fn hit_finds_pads_holes_and_lines() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        place_npth(&mut d, mm_pt(5.0, 0.0), Nm::from_mm(2.0));
        add_line(&mut d, SILK, mm_pt(-5.0, 5.0), mm_pt(5.0, 5.0), SILK_WIDTH);
        assert_eq!(hit(&d, [0.4, 0.4], 0.05, &[]), Some(Item::Pad(0)));
        assert_eq!(hit(&d, [0.6, 0.0], 0.05, &[]), None);
        assert_eq!(hit(&d, [5.5, 0.0], 0.05, &[]), Some(Item::Npth(0)));
        assert_eq!(hit(&d, [0.0, 5.02], 0.05, &[]), Some(Item::Graphic(0)));
    }

    #[test]
    fn rectangle_selection_takes_what_is_inside() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        place_pad(&mut d, sq("2", 10.0)).unwrap();
        add_line(&mut d, SILK, mm_pt(-1.0, 1.0), mm_pt(1.0, 1.0), SILK_WIDTH);
        add_line(&mut d, SILK, mm_pt(-1.0, 1.0), mm_pt(9.0, 1.0), SILK_WIDTH);
        assert_eq!(in_rect(&d, [-2.0, -2.0], [2.0, 2.0], &[]), vec![Item::Pad(0), Item::Graphic(0)]);
    }

    #[test]
    fn move_with_snapping_moves_pads_and_lines() {
        let g = Nm::from_mm(0.1);
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        add_line(&mut d, SILK, mm_pt(0.0, 2.0), mm_pt(1.0, 2.0), SILK_WIDTH);
        // The drag starts at 0.02 and the pointer is at 1.04: both snap, so the move is exactly 1.0 mm.
        let d_mv = sub(snap_pt(mm_pt(1.04, 0.0), g), snap_pt(mm_pt(0.02, 0.0), g));
        move_items(&mut d, &[Item::Pad(0), Item::Graphic(0)], d_mv);
        assert_eq!(d.pads[0].pos, mm_pt(1.0, 0.0));
        match d.graphics[0] {
            FpGraphic::Line { a, b, .. } => {
                assert_eq!(a, mm_pt(1.0, 2.0));
                assert_eq!(b, mm_pt(2.0, 2.0));
            }
            _ => panic!("line expected"),
        }
    }

    #[test]
    fn rotate_turns_position_and_pad_rotation() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 1.0)).unwrap();
        // One Space: the pad at (1, 0) goes to (0, -1), up on the screen, and turns by -90 degrees.
        rotate_items(&mut d, &[Item::Pad(0)], mm_pt(0.0, 0.0));
        assert_eq!(d.pads[0].pos, mm_pt(0.0, -1.0));
        assert_eq!(d.pads[0].rot_deg, 270.0);
        for _ in 0..3 {
            rotate_items(&mut d, &[Item::Pad(0)], mm_pt(0.0, 0.0));
        }
        assert_eq!(d.pads[0].pos, mm_pt(1.0, 0.0));
        assert_eq!(d.pads[0].rot_deg, 0.0);
    }

    #[test]
    fn delete_then_undo_restores_the_definition() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        place_pad(&mut d, sq("2", 2.0)).unwrap();
        add_line(&mut d, SILK, mm_pt(0.0, 2.0), mm_pt(1.0, 2.0), SILK_WIDTH);
        let mut hist = Steps::default();
        let before = d.clone();
        hist.record(before.clone());
        delete_items(&mut d, &[Item::Pad(0), Item::Graphic(0)]);
        assert_eq!(d.pads.len(), 1);
        assert!(d.graphics.is_empty());
        let after_delete = d.clone();
        assert!(hist.step_undo(&mut d));
        assert_eq!(d, before);
        assert!(hist.step_redo(&mut d));
        assert_eq!(d, after_delete);
        assert!(!hist.step_redo(&mut d));
    }

    #[test]
    fn copy_and_paste_renumber_the_pads() {
        let mut d = empty();
        place_pad(&mut d, sq("1", 0.0)).unwrap();
        let clip = copy_items(&d, &[Item::Pad(0)]);
        assert_eq!(clip.at, mm_pt(0.0, 0.0));
        assert_eq!(paste(&mut d, &clip, mm_pt(3.0, 0.0)), vec![Item::Pad(1)]);
        assert_eq!(d.pads[1].number, "2");
        assert_eq!(d.pads[1].pos, mm_pt(3.0, 0.0));
    }

    #[test]
    fn rectangles_set_the_courtyard_box_on_the_courtyard_layer() {
        let mut d = empty();
        let item = add_rectangle(&mut d, COURTYARD, mm_pt(1.0, 1.0), mm_pt(-1.0, -2.0), COURTYARD_WIDTH);
        assert_eq!(item, Item::Graphic(0));
        assert_eq!(d.courtyard, [mm_pt(-1.0, -2.0), mm_pt(1.0, 1.0)]);
        assert!(matches!(&d.graphics[0], FpGraphic::Rect { layer, .. } if *layer == COURTYARD));
        // A rectangle on another layer leaves the courtyard box alone.
        add_rectangle(&mut d, SILK, mm_pt(-5.0, -5.0), mm_pt(5.0, 5.0), SILK_WIDTH);
        assert_eq!(d.courtyard, [mm_pt(-1.0, -2.0), mm_pt(1.0, 1.0)]);
    }

    #[test]
    fn three_point_arc_runs_counter_clockwise_from_start() {
        match arc_through(SILK, mm_pt(0.0, 0.0), mm_pt(1.0, 0.0), mm_pt(0.0, 1.0), SILK_WIDTH) {
            FpGraphic::Arc { r, start_deg, end_deg, .. } => {
                assert!((r.mm64() - 1.0).abs() < 1e-6);
                assert!(start_deg.abs() < 1e-3);
                assert!((end_deg - 90.0).abs() < 1e-3);
            }
            _ => panic!("arc expected"),
        }
    }

    #[test]
    fn edits_survive_a_save_round_trip() {
        let mut d = empty();
        place_pad(&mut d, smd_pad("1", mm_pt(0.0, 0.0), [Nm::from_mm(0.9), Nm::from_mm(0.95)], PadLayers::Top)).unwrap();
        place_pad(&mut d, tht_pad("2", mm_pt(2.54, 0.0), [Nm::from_mm(1.7); 2], Nm::from_mm(1.0))).unwrap();
        place_npth(&mut d, mm_pt(0.0, 3.0), HOLE_DIAMETER);
        add_rectangle(&mut d, ASSEMBLY, mm_pt(-1.0, -1.0), mm_pt(3.0, 1.0), ASSEMBLY_WIDTH);
        let json = serde_json::to_string(&d).unwrap();
        let back: FootprintDef = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
        assert!(bounds(&back).is_some_and(|b| b.0[0] < -1.0));
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;
    use crate::history::Steps;
    use crate::model::Layer;

    /// A footprint with a pad on the top copper, a line on the top overlay and a line on the cutout layer.
    fn sample() -> FootprintDef {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        place_pad(&mut d, smd_pad("1", pt_at(-2.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top)).unwrap();
        add_line(&mut d, Layer::TopOverlay, pt_at(0.0, 0.0), pt_at(1.0, 0.0), SILK_WIDTH);
        add_line(&mut d, Layer::BoardCutout, pt_at(0.0, 3.0), pt_at(1.0, 3.0), SILK_WIDTH);
        d
    }

    #[test]
    fn set_layer_moves_only_the_graphics_given() {
        let mut d = sample();
        let items = [Item::Graphic(0), Item::Pad(0)];
        assert_eq!(set_layer(&mut d, &items, Layer::Top), 1, "the pad has no layer to change");
        assert_eq!(graphic_layer(&d.graphics[0]), Layer::Top);
        assert_eq!(graphic_layer(&d.graphics[1]), Layer::BoardCutout);
        assert_eq!(set_layer(&mut d, &items, Layer::Top), 0, "setting the same layer again changes nothing");
    }

    #[test]
    fn hidden_layers_are_not_picked_or_selected() {
        let d = sample();
        // The line on the top overlay runs along y = 0 from x = 0 to 1.
        assert_eq!(hit(&d, [0.5, 0.0], 0.05, &[]), Some(Item::Graphic(0)));
        assert_eq!(hit(&d, [0.5, 0.0], 0.05, &[Layer::TopOverlay]), None);
        assert_eq!(in_rect(&d, [-2.5, -0.5], [1.5, 0.5], &[]).len(), 2, "the pad and the line");
        assert_eq!(in_rect(&d, [-2.5, -0.5], [1.5, 0.5], &[Layer::TopOverlay]), vec![Item::Pad(0)]);
        // The top pad goes with the top copper; a through-hole pad is on every copper layer and stays.
        assert!(pad_hidden(&d.pads[0], &[Layer::Top]));
        assert!(!pad_hidden(&d.pads[0], &[Layer::Bottom]));
        let mut tht = d.pads[0].clone();
        tht.layers = PadLayers::Through;
        assert!(!pad_hidden(&tht, &[Layer::Top, Layer::Bottom]));
    }

    #[test]
    fn undo_puts_the_layers_back() {
        let mut d = sample();
        let mut hist = Steps::default();
        let before = d.clone();
        hist.record(before);
        set_layer(&mut d, &[Item::Graphic(1)], Layer::TopOverlay);
        assert_eq!(graphic_layer(&d.graphics[1]), Layer::TopOverlay);
        assert!(hist.step_undo(&mut d));
        assert_eq!(graphic_layer(&d.graphics[1]), Layer::BoardCutout);
    }

    #[test]
    fn layers_round_trip_and_old_files_still_read() {
        let d = sample();
        let json = serde_json::to_string(&d).unwrap();
        let back: FootprintDef = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
        // A graphic written before the cutout layer existed (layer names unchanged) reads as before.
        let old = r#"{"Line":{"layer":"TopOverlay","a":[0,0],"b":[1000000,0],"width":200000}}"#;
        let g: FpGraphic = serde_json::from_str(old).unwrap();
        assert_eq!(graphic_layer(&g), Layer::TopOverlay);
        let cut: FpGraphic = serde_json::from_str(r#"{"Line":{"layer":"BoardCutout","a":[0,0],"b":[1000000,0],"width":200000}}"#).unwrap();
        assert_eq!(graphic_layer(&cut), Layer::BoardCutout);
    }

    #[test]
    fn a_text_is_picked_moved_turned_copied_and_deleted() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        d.texts.push(FpText {
            layer: SILK,
            pos: pt_at(1.0, 1.0),
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        // Centred on its point: two characters of 0.62 height wide and 1.2 high, so (1, 1) is inside.
        assert_eq!(hit(&d, [1.0, 1.0], 0.1, &[]), Some(Item::Text(0)));
        assert_eq!(hit(&d, [1.0, 1.0], 0.1, &[SILK]), None, "a text on a hidden layer is not picked");
        assert_eq!(in_rect(&d, [0.0, 0.0], [2.0, 2.0], &[]), vec![Item::Text(0)]);
        move_items(&mut d, &[Item::Text(0)], pt_at(1.0, 0.0));
        assert_eq!(pt_mm(d.texts[0].pos), [2.0, 1.0]);
        rotate_items(&mut d, &[Item::Text(0)], pt_at(0.0, 0.0));
        assert_eq!(d.texts[0].rot_deg, 270.0, "a counter-clockwise turn takes 90 degrees off, as for pads");
        assert_eq!(pt_mm(d.texts[0].pos), [1.0, -2.0]);
        let clip = copy_items(&d, &[Item::Text(0)]);
        let items = paste(&mut d, &clip, pt_at(0.0, 1.0));
        assert_eq!(items, vec![Item::Text(1)]);
        assert_eq!(d.texts.len(), 2);
        delete_items(&mut d, &[Item::Text(0)]);
        assert_eq!(d.texts.len(), 1);
        assert!(valid(&d, Item::Text(0)) && !valid(&d, Item::Text(1)));
    }

    #[test]
    fn set_layer_moves_texts_too() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        d.texts.push(FpText {
            layer: SILK,
            pos: pt_at(0.0, 0.0),
            text: "X".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        assert_eq!(set_layer(&mut d, &[Item::Text(0)], ASSEMBLY), 1);
        assert_eq!(d.texts[0].layer, ASSEMBLY);
    }

    #[test]
    fn the_text_bounds_count_in_the_footprint_box() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        d.texts.push(FpText {
            layer: SILK,
            pos: pt_at(5.0, 0.0),
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        let (mn, mx) = bounds(&d).unwrap();
        assert!(mx[0] > 5.0 && mn[0] < 5.0);
    }
}

#[cfg(test)]
mod pad_shape_tests {
    use super::*;
    use crate::model::PadMask;

    fn mm_pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn a_point_goes_into_the_pad_frame_and_back() {
        let at = mm_pt(10.0, 5.0);
        let q = mm_pt(12.0, 5.0);
        // Turned 90 degrees, the point 2 mm to the right of the centre lies 2 mm above it in the pad's frame.
        let local = to_pad_frame(at, 90.0, q);
        let (lx, ly) = (local[0].mm64(), local[1].mm64());
        assert!(lx.abs() < 1e-6 && (ly + 2.0).abs() < 1e-6, "{local:?}");
        // The pad turns its outline by the same angle: that gives back the world point.
        let (s, c) = 90f64.to_radians().sin_cos();
        let back = [lx * c - ly * s + 10.0, lx * s + ly * c + 5.0];
        assert!((back[0] - 12.0).abs() < 1e-6 && (back[1] - 5.0).abs() < 1e-6, "{back:?}");
    }

    #[test]
    fn a_plated_hole_is_a_numberless_through_pad_with_no_ring() {
        let p = plated_hole(mm_pt(1.0, 2.0), Nm::from_mm(0.8));
        assert!(p.number.is_empty());
        assert_eq!(p.layers, PadLayers::Through);
        assert_eq!((p.hole, p.size), (Nm::from_mm(0.8), [Nm::from_mm(0.8); 2]));
        assert!(!p.paste && p.mask == PadMask::Exposed);
    }

    #[test]
    fn a_hole_outline_is_a_slot_when_the_slot_is_longer_than_the_hole() {
        let round = PadDef {
            pos: mm_pt(0.0, 0.0),
            hole: Nm::from_mm(1.0),
            size: [Nm::from_mm(2.0); 2],
            ..Default::default()
        };
        let slot = PadDef {
            slot: Nm::from_mm(3.0),
            ..round.clone()
        };
        let (ra, sa) = (extent(&round), extent(&slot));
        assert!((ra[0] - 1.0).abs() < 0.02 && (ra[1] - 1.0).abs() < 0.02, "round {ra:?}");
        assert!((sa[0] - 3.0).abs() < 0.02 && (sa[1] - 1.0).abs() < 0.02, "slot {sa:?}");
        let turned = PadDef { hole_rot_deg: 90.0, ..slot };
        let ta = extent(&turned);
        assert!((ta[0] - 1.0).abs() < 0.02 && (ta[1] - 3.0).abs() < 0.02, "turned slot {ta:?}");
    }

    /// Width and height of the hole outline of a pad, millimetres.
    fn extent(p: &PadDef) -> [f32; 2] {
        let pts = crate::pcb::fp_preview::hole_outline(p);
        let x = pts.iter().map(|v| v.x).fold(f32::MIN, f32::max) - pts.iter().map(|v| v.x).fold(f32::MAX, f32::min);
        let y = pts.iter().map(|v| v.y).fold(f32::MIN, f32::max) - pts.iter().map(|v| v.y).fold(f32::MAX, f32::min);
        [x, y]
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;
    use crate::model::{FootprintDef, FpGraphic, Layer};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn a_rectangle_is_placed_on_its_layer_with_its_corners_in_order() {
        let mut f = FootprintDef::default();
        let it = add_rectangle(&mut f, Layer::TopOverlay, pt(2.0, 1.0), pt(-1.0, -1.0), SILK_WIDTH);
        assert_eq!(it, Item::Graphic(0));
        match &f.graphics[0] {
            FpGraphic::Rect { layer, a, b, width, .. } => {
                assert_eq!(*layer, Layer::TopOverlay);
                assert_eq!(*a, pt(-1.0, -1.0));
                assert_eq!(*b, pt(2.0, 1.0));
                assert_eq!(*width, SILK_WIDTH);
            }
            other => panic!("expected a rectangle, got {other:?}"),
        }
    }

    #[test]
    fn a_rectangle_is_hit_on_its_sides_not_its_middle_and_moves_and_turns() {
        let mut f = FootprintDef::default();
        add_rectangle(&mut f, Layer::TopOverlay, pt(-1.0, -1.0), pt(1.0, 1.0), SILK_WIDTH);
        assert_eq!(hit(&f, [0.0, -1.0], 0.05, &[]), Some(Item::Graphic(0)));
        assert_eq!(hit(&f, [0.0, 0.0], 0.05, &[]), None);
        // moved by (1, 0): x in 0..2, y in -1..1
        move_items(&mut f, &[Item::Graphic(0)], pt(1.0, 0.0));
        assert_eq!(hit(&f, [1.0, -1.0], 0.05, &[]), Some(Item::Graphic(0)));
        assert_eq!(hit(&f, [-0.5, 0.0], 0.05, &[]), None);
        // a counter-clockwise quarter turn about the origin (+x goes to -y): x in -1..1, y in -2..0
        rotate_items(&mut f, &[Item::Graphic(0)], pt(0.0, 0.0));
        assert_eq!(hit(&f, [0.0, -2.0], 0.05, &[]), Some(Item::Graphic(0)));
        assert_eq!(hit(&f, [0.0, 2.0], 0.05, &[]), None);
        assert_eq!(hit(&f, [2.0, 0.0], 0.05, &[]), None);
    }

    #[test]
    fn a_rectangle_inside_a_box_selection_is_taken_by_its_corners() {
        let mut f = FootprintDef::default();
        add_rectangle(&mut f, Layer::TopOverlay, pt(0.0, 0.0), pt(1.0, 1.0), SILK_WIDTH);
        add_rectangle(&mut f, Layer::TopOverlay, pt(5.0, 5.0), pt(9.0, 9.0), SILK_WIDTH);
        assert_eq!(in_rect(&f, [-0.5, -0.5], [1.5, 1.5], &[]), vec![Item::Graphic(0)]);
    }

    #[test]
    fn a_circle_is_placed_by_centre_and_radius_and_hit_on_its_ring() {
        let mut f = FootprintDef::default();
        let it = add_circle(&mut f, Layer::TopOverlay, pt(0.0, 0.0), Nm::from_mm(1.0), SILK_WIDTH);
        assert_eq!(hit(&f, [1.0, 0.0], 0.05, &[]), Some(it));
        assert_eq!(hit(&f, [0.0, 0.0], 0.05, &[]), None);
        assert_eq!(hit(&f, [1.0, 0.0], 0.05, &[Layer::TopOverlay]), None);
    }
}

#[cfg(test)]
mod hit_tests {
    use super::*;

    fn circle(r: f64, w: f64) -> FpGraphic {
        FpGraphic::Circle {
            layer: Layer::TopOverlay,
            c: pt_at(0.0, 0.0),
            r: Nm::from_mm(r),
            width: Nm::from_mm(w),
        }
    }

    fn line(w: f64) -> FpGraphic {
        FpGraphic::Line {
            layer: Layer::TopOverlay,
            a: pt_at(0.0, 0.0),
            b: pt_at(4.0, 0.0),
            width: Nm::from_mm(w),
        }
    }

    fn one(g: FpGraphic) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            graphics: vec![g],
            ..FootprintDef::default()
        }
    }

    fn picked(g: FpGraphic, q: [f64; 2], tol: f64) -> bool {
        hit(&one(g), q, tol, &[]).is_some()
    }

    #[test]
    fn a_thin_circle_is_hit_on_its_centre_line_only() {
        let g = circle(2.0, 0.1);
        assert!(picked(g.clone(), [2.0, 0.0], 0.05));
        assert!(picked(g.clone(), [0.0, -2.03], 0.05));
        assert!(!picked(g.clone(), [0.0, 0.0], 0.05), "the centre is not on the ring");
        assert!(!picked(g, [2.5, 0.0], 0.05));
    }

    #[test]
    fn a_thick_circle_is_hit_across_its_drawn_width() {
        // Drawn between r - w/2 = 1.5 and r + w/2 = 2.5.
        let g = circle(2.0, 1.0);
        assert!(picked(g.clone(), [1.6, 0.0], 0.01), "inner edge of the drawn ring");
        assert!(picked(g.clone(), [2.4, 0.0], 0.01), "outer edge of the drawn ring");
        assert!(!picked(g, [1.0, 0.0], 0.01), "inside the hole, away from the ring");
    }

    #[test]
    fn a_thick_circle_with_a_tiny_radius_is_a_dot_hit_anywhere_inside() {
        // Width 1, radius 0.5: a filled disc of radius 1 (no hole).
        let g = circle(0.5, 1.0);
        assert!(picked(g.clone(), [0.0, 0.0], 0.0), "the centre of the dot");
        assert!(picked(g.clone(), [0.9, 0.0], 0.0), "inside the disc of radius 1");
        assert!(!picked(g.clone(), [1.2, 0.0], 0.0), "outside the disc");
        assert!(graphic_gap(&g, [0.0, 0.0]) < 0.0);
    }

    #[test]
    fn a_thick_line_is_hit_across_its_width_and_its_ends_are_rounded() {
        let g = line(0.5);
        assert!(picked(g.clone(), [2.0, 0.2], 0.01), "within half the width of the centre line");
        assert!(!picked(g.clone(), [2.0, 0.4], 0.01));
        assert!(picked(g.clone(), [4.2, 0.0], 0.01), "a little past the end, in the round cap");
        assert!(!picked(g, [4.5, 0.0], 0.01));
    }

    #[test]
    fn a_tolerance_widens_the_hit() {
        let g = line(0.0);
        assert!(!picked(g.clone(), [2.0, 0.1], 0.05));
        assert!(picked(g, [2.0, 0.1], 0.2));
    }

    #[test]
    fn a_rectangle_is_hit_on_its_edges_not_its_inside() {
        let g = FpGraphic::Rect {
            layer: Layer::TopOverlay,
            a: pt_at(-2.0, -1.0),
            b: pt_at(2.0, 1.0),
            width: Nm::from_mm(0.1),
            r: Nm::ZERO,
        };
        assert!(picked(g.clone(), [2.0, 0.0], 0.05), "right edge");
        assert!(picked(g.clone(), [0.0, -1.0], 0.05), "bottom edge");
        assert!(!picked(g, [0.0, 0.0], 0.05), "middle of the rectangle");
    }

    #[test]
    fn an_arc_is_hit_on_its_sweep_and_at_its_ends_only() {
        let g = FpGraphic::Arc {
            layer: Layer::TopOverlay,
            c: pt_at(0.0, 0.0),
            r: Nm::from_mm(2.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.2),
        };
        assert!(picked(g.clone(), [0.0, 2.0], 0.05), "middle of the sweep");
        assert!(picked(g.clone(), [2.0, 0.0], 0.05), "start end");
        assert!(!picked(g, [-2.0, 0.0], 0.05), "off the sweep");
    }

    #[test]
    fn a_text_is_hit_in_its_box() {
        let t = FpText {
            layer: Layer::TopOverlay,
            pos: pt_at(0.0, 0.0),
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            texts: vec![t],
            ..FootprintDef::default()
        };
        assert_eq!(hit(&def, [0.0, 0.0], 0.0, &[]), Some(Item::Text(0)));
        assert_eq!(hit(&def, [5.0, 5.0], 0.0, &[]), None);
    }

    #[test]
    fn a_pad_is_hit_by_its_shape() {
        let p = smd_pad("1", pt_at(0.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top);
        let def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            pads: vec![p],
            ..FootprintDef::default()
        };
        assert_eq!(hit(&def, [0.0, 0.0], 0.0, &[]), Some(Item::Pad(0)));
        assert_eq!(hit(&def, [0.45, 0.45], 0.0, &[]), Some(Item::Pad(0)));
        assert_eq!(hit(&def, [0.7, 0.0], 0.0, &[]), None);
        assert_eq!(hit(&def, [0.7, 0.0], 0.3, &[]), Some(Item::Pad(0)), "the tolerance reaches the edge");
    }

    #[test]
    fn hidden_layers_are_not_hit() {
        let def = one(circle(2.0, 0.1));
        assert!(hit(&def, [2.0, 0.0], 0.05, &[Layer::TopOverlay]).is_none());
    }
}

#[cfg(test)]
mod model_item_tests {
    use super::*;
    use crate::mesh3d::build::model_body;
    use crate::mesh3d::Mesh;
    use crate::model::ModelRef;
    use crate::pcb::body_proj::mesh_outline;

    /// A footprint with one model: a triangle file, its origin at `at` (footprint mm) turned `rot` degrees.
    fn one_model(at: [f64; 2], rot: f32) -> FootprintDef {
        let mut d = FootprintDef::default();
        // The offset is in the 3D frame: its y is the footprint's y mirrored.
        d.models.push(ModelRef {
            path: "x".into(),
            offset: [Nm::from_mm(at[0]), Nm::from_mm(-at[1]), Nm::ZERO],
            rot_deg: [0.0, 0.0, rot],
            scale: 1.0,
        });
        d
    }

    /// The projection of the model of `d` on the footprint (footprint mm), as the 2D canvas gets it.
    fn outline_of(d: &FootprintDef) -> Vec<[f64; 2]> {
        let tri = Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let placed: Vec<Mesh> = d.models.iter().map(|mr| model_body(&tri, mr)).collect();
        mesh_outline(placed.iter())
    }

    /// Whether the two outlines hold the same points (the hull of a turned outline starts at another vertex).
    fn same_points(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
        a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| (p[0] - q[0]).abs() < 1e-5 && (p[1] - q[1]).abs() < 1e-5))
    }

    #[test]
    fn a_model_moves_by_the_footprint_delta_and_its_outline_moves_with_it() {
        let mut d = one_model([1.0, 2.0], 30.0);
        let before = outline_of(&d);
        move_items(&mut d, &[Item::Model(0)], pt_at(0.5, -0.25));
        let after = outline_of(&d);
        assert_eq!(before.len(), after.len());
        let moved: Vec<[f64; 2]> = before.iter().map(|a| [a[0] + 0.5, a[1] - 0.25]).collect();
        assert!(same_points(&moved, &after), "{before:?} moved -> {after:?}");
        // stored in the 3D frame: y is mirrored, so the offset y is -(2.0 - 0.25)
        assert_eq!(d.models[0].offset[1], Nm::from_mm(-1.75));
    }

    #[test]
    fn a_model_turns_a_quarter_about_the_centre_with_its_outline() {
        let mut d = one_model([1.0, 0.0], 0.0);
        let before = outline_of(&d);
        rotate_items(&mut d, &[Item::Model(0)], pt_at(0.0, 0.0));
        let after = outline_of(&d);
        // the footprint turns counter-clockwise on the screen: (x, y) goes to (-y, x), about the centre
        let turned: Vec<[f64; 2]> = before.iter().map(|a| [-a[1], a[0]]).collect();
        assert!(same_points(&turned, &after), "{before:?} turned -> {after:?}");
        assert_eq!(d.models[0].rot_deg[2], 90.0);
    }

    #[test]
    fn a_model_is_hit_inside_its_projection_and_the_objects_come_first() {
        let d = one_model([1.0, 0.0], 0.0);
        // the triangle (1,0), (2,0), (1,-1) in footprint mm
        let bodies = vec![outline_of(&d)];
        assert_eq!(pick(&d, [1.2, -0.2], 0.0, &[], &bodies), Some(Item::Model(0)));
        assert_eq!(pick(&d, [3.0, 3.0], 0.0, &[], &bodies), None);
        // a line over the projection is hit before the body
        let mut e = d.clone();
        add_line(&mut e, SILK, pt_at(1.1, -0.1), pt_at(1.3, -0.1), SILK_WIDTH);
        assert_eq!(pick(&e, [1.2, -0.1], 0.0, &[], &bodies), Some(Item::Graphic(0)));
        // hidden bodies are not picked (an empty list is what the canvas passes when the 3D Body row is off)
        assert_eq!(pick(&d, [1.2, -0.2], 0.0, &[], &[]), None);
    }

    #[test]
    fn a_model_is_not_copied_and_not_deleted_from_the_canvas() {
        let mut d = one_model([1.0, 0.0], 0.0);
        assert!(copy_items(&d, &[Item::Model(0)]).pads.is_empty());
        delete_items(&mut d, &[Item::Model(0)]);
        assert_eq!(d.models.len(), 1);
        assert!(valid(&d, Item::Model(0)) && !valid(&d, Item::Model(1)));
    }
}

#[cfg(test)]
mod model_undo_tests {
    use super::*;
    use crate::history::Steps;
    use crate::model::ModelRef;
    use crate::units::Nm;

    #[test]
    fn a_3d_model_move_is_one_undo_step_and_redo_puts_it_back() {
        let mut f = FootprintDef::default();
        f.models.push(ModelRef {
            path: "body.wrl".into(),
            offset: [Nm(0); 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        let mut h = Steps::default();
        h.observe(true, true, || f.clone());
        f.models[0].offset[0] = Nm(1_000_000);
        f.models[0].offset[1] = Nm(2_000_000);
        h.observe(false, true, || f.clone());
        assert!(h.step_undo(&mut f));
        assert_eq!(f.models[0].offset, [Nm(0); 3]);
        assert!(h.step_redo(&mut f));
        assert_eq!(f.models[0].offset[..2], [Nm(1_000_000), Nm(2_000_000)]);
    }
}

#[cfg(test)]
mod turn_direction_tests {
    use super::*;

    #[test]
    fn a_space_turn_is_counter_clockwise_on_the_screen() {
        let o = [Nm(0), Nm(0)];
        // Footprint y points down on the canvas: +x (right) goes to -y (up).
        assert_eq!(turn([Nm(1_000_000), Nm(0)], o), [Nm(0), Nm(-1_000_000)]);
        assert_eq!(turn([Nm(0), Nm(1_000_000)], o), [Nm(1_000_000), Nm(0)]);
    }
}
