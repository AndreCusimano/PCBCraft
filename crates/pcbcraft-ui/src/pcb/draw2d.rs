//! Flat 2D board drawing: pads, tracks, overlays, texts and the layer view.

use super::geom::{fp_bbox_with, fx, pad_size, pcb_bbox, vec_mm};
use super::text_style::{align2, colour_of, designator_plate, font_of, skew_of, string_rect, TEXT_ANCHOR};
use super::{PView, PcbState};
use crate::board::conn_planes;
use crate::board::geom2d::Shape as Area;
use crate::board::padgeom;
use crate::lod;
use crate::model::*;
pub(super) use crate::pcb_geom::geom::side_layer;
use crate::sheet::{p2, quarter_turns};
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use std::hash::{Hash, Hasher};

pub(super) const PAD_HOLE: Color32 = Color32::from_rgb(0x00, 0x8a, 0x8a);
pub(super) const VIA_HOLE: Color32 = Color32::from_rgb(0x8a, 0x6e, 0x10);

/// Board millimetres added around the visible area: objects this close to it are still drawn.
const VIEW_MARGIN_MM: f32 = 2.0;

/// The board area the canvas shows, in board millimetres, with a margin. Objects whose box misses
/// it are not drawn: a deep zoom then costs what is on screen, not the whole board.
pub(super) fn view_box(pv: &PView, clip: Rect) -> Rect {
    Rect::from_two_pos(pv.w(clip.min), pv.w(clip.max)).expand(VIEW_MARGIN_MM)
}

/// Box of a point list in board millimetres, grown by `grow` (empty for no points).
pub(super) fn pts_box(pts: impl IntoIterator<Item = Pos2>, grow: f32) -> Rect {
    let mut b = Rect::NOTHING;
    for q in pts {
        b.extend_with(q);
    }
    b.expand(grow)
}

/// Box of a track in board millimetres, its width included.
pub(super) fn track_box(t: &Track) -> Rect {
    pts_box(t.points.iter().map(|q| p2(pt_mm(*q))), t.width.mm() / 2.0)
}

/// Box of a via in board millimetres.
fn via_box(v: &Via) -> Rect {
    let c = p2(pt_mm(v.pos));
    let r = v.dia.mm() / 2.0;
    Rect::from_center_size(c, vec2(2.0 * r, 2.0 * r))
}

/// Box of a footprint in board millimetres: its courtyard and its pads.
pub(super) fn fp_box(f: &Footprint, def: &FootprintDef) -> Rect {
    def.pads.iter().fold(fp_bbox_with(f, def), |b, pad| {
        let s = vec_mm(pad.size);
        let c = fx(f, vec_mm(pad.pos));
        let h = s.x.max(s.y) / 2.0;
        b.union(Rect::from_center_size(c, vec2(2.0 * h, 2.0 * h)))
    })
}

const O_PAD: usize = super::obj_kind::BoardKind::Pads.idx();
const O_VIA: usize = super::obj_kind::BoardKind::Vias.idx();
const O_TRACK: usize = super::obj_kind::BoardKind::Tracks.idx();
const O_TEXT: usize = super::obj_kind::BoardKind::Texts.idx();
pub(super) const O_BODY: usize = super::obj_kind::BoardKind::Bodies.idx();
const O_COMP: usize = super::obj_kind::BoardKind::Components.idx();
const O_POUR: usize = super::obj_kind::BoardKind::Polygons.idx();
const O_OTHER: usize = super::obj_kind::BoardKind::Other.idx();

// ---------------------------------------------------------------- drawing

pub(super) fn rot_rect_poly(pv: &PView, fp: &Footprint, a: Vec2, b: Vec2) -> Vec<Pos2> {
    [vec2(a.x, a.y), vec2(b.x, a.y), vec2(b.x, b.y), vec2(a.x, b.y)]
        .iter()
        .map(|q| pv.s(fx(fp, *q)))
        .collect()
}

pub(super) fn draw_pad(p: &Painter, pv: &PView, fp: &Footprint, pad: &PadDef, fill: Color32, hole_col: Color32) {
    let centre = vec_mm(pad.pos);
    let c = pv.s(fx(fp, centre));
    if pad.shape == PadShape::Round {
        // A circle of the first size, as the copper (geom2d) and `pad_outline_mm` draw it: not swapped by the footprint turn.
        p.circle_filled(c, vec_mm(pad.size).x * pv.z() / 2.0, fill);
    } else if pad.shape == PadShape::Rect && pad.corner_radius <= Nm::ZERO && pad.rot_deg == 0.0 && quarter_turns(fp.rot_deg).is_some() {
        // A sharp, axis-aligned rectangle: one screen rectangle. A corner radius takes the outline below.
        let size = pad_size(fp, pad) * pv.z();
        p.rect_filled(Rect::from_center_size(c, size), 0.0, fill);
    } else {
        // Rotated pads, slots and rounded rectangles: the outline polygon (`pad_outline_mm`, the same
        // fillet as the footprint canvas and the copper), turned with the footprint.
        let poly = pad_outline_mm(pad).into_iter().map(|q| pv.s(fx(fp, q))).collect();
        p.add(Shape::convex_polygon(poly, fill, Stroke::NONE));
    }
    if pad.hole > Nm::ZERO {
        if pad.slot > pad.hole {
            // A slot: the stadium of its hole outline, turned with the pad and the footprint.
            let poly = super::fp_preview::hole_outline(pad).into_iter().map(|q| pv.s(fx(fp, q))).collect();
            p.add(Shape::convex_polygon(poly, hole_col, Stroke::NONE));
        } else {
            p.circle_filled(c, pad.hole.mm() / 2.0 * pv.z(), hole_col);
        }
    }
}

/// Copper of every pad with a custom outline or a pad stack, on board layer `layer` (its shape on
/// that layer, from `board::padgeom`).
pub(super) fn draw_shaped_pads(p: &Painter, pv: &PView, pcb: &Pcb, layer: Layer, fill: Color32) {
    let view = view_box(pv, p.clip_rect());
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        if !fp_box(f, def).intersects(view) {
            continue;
        }
        for (pi, _) in def.pads.iter().enumerate().filter(|(_, pad)| padgeom::is_shaped(pad)) {
            for poly in padgeom::pad_shape_on(pcb, fi, pi, layer) {
                fill_polygon(p, pv, &poly.outer, fill);
            }
        }
    }
}

/// The drilled hole of pad `pi` of footprint `fi` (round, or a slot), in `col`.
pub(super) fn draw_pad_hole(p: &Painter, pv: &PView, pcb: &Pcb, fi: usize, pi: usize, col: Color32) {
    for poly in padgeom::pad_hole_shape(pcb, fi, pi) {
        fill_polygon(p, pv, &poly.outer, col);
    }
}

/// Fills a board polygon (board nm points) on screen. Concave outlines are split into triangles,
/// since egui only fills convex paths.
fn fill_polygon(p: &Painter, pv: &PView, ring: &[Pt], fill: Color32) {
    let pts: Vec<Pos2> = ring.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
    for [a, b, c] in triangulate(&pts) {
        p.add(Shape::convex_polygon(vec![pts[a], pts[b], pts[c]], fill, Stroke::NONE));
    }
}

/// Triangles of a simple polygon by ear clipping, as index triples. Works for either winding.
fn triangulate(pts: &[Pos2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return vec![];
    }
    let area: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum();
    let mut idx: Vec<usize> = if area >= 0.0 { (0..n).collect() } else { (0..n).rev().collect() };
    let cross = |o: Pos2, a: Pos2, b: Pos2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut out = Vec::with_capacity(n);
    while idx.len() > 3 {
        let m = idx.len();
        let ear = (0..m).find(|&k| {
            let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            cross(a, b, c) > 0.0
                && !idx.iter().any(|&j| {
                    j != ia && j != ib && j != ic && {
                        let q = pts[j];
                        cross(a, b, q) >= 0.0 && cross(b, c, q) >= 0.0 && cross(c, a, q) >= 0.0
                    }
                })
        });
        let Some(k) = ear else { break };
        out.push([idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]]);
        idx.remove(k);
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Outline of a pad in footprint millimetres (its position included), turned by the pad's own
/// rotation. Rect pads are corners, rounded by their corner radius (`geom2d::fillet_polygon`, the same
/// arcs as the copper and the Gerber writer); Slot pads are stadiums (round ends on the long axis);
/// Round pads are a circle of the first size. A custom outline is rounded the same way.
/// The points run counter-clockwise.
pub(super) fn pad_outline_mm(pad: &PadDef) -> Vec<Vec2> {
    let (sin, cos) = pad.rot_deg.to_radians().sin_cos();
    let centre = vec_mm(pad.pos);
    let turn = |q: Vec2| centre + vec2(q.x * cos - q.y * sin, q.x * sin + q.y * cos);
    let filleted = |pts: &[[f64; 2]]| -> Vec<Vec2> {
        let r = pad.corner_radius.mm64();
        crate::board::geom2d::fillet_polygon(pts, r)
            .into_iter()
            .map(|q| turn(vec2(q[0] as f32, q[1] as f32)))
            .collect()
    };
    if !pad.custom.is_empty() {
        // A custom outline is drawn as it is given, turned with the pad.
        let pts: Vec<[f64; 2]> = pad.custom.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect();
        return filleted(&pts);
    }
    let s = vec_mm(pad.size);
    let short = s.x.min(s.y);
    match pad.shape {
        PadShape::Round => circle_outline(s.x / 2.0).into_iter().map(turn).collect(),
        PadShape::Slot => rounded_outline(s.x, s.y, short / 2.0).into_iter().map(turn).collect(),
        PadShape::Rect | PadShape::Custom => {
            let (hw, hh) = (s.x as f64 / 2.0, s.y as f64 / 2.0);
            filleted(&[[hw, -hh], [hw, hh], [-hw, hh], [-hw, -hh]])
        }
    }
}

fn rounded_outline(w: f32, h: f32, r: f32) -> Vec<Vec2> {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let (hw, hh) = (w / 2.0 - r, h / 2.0 - r);
    if r <= 1e-6 {
        return vec![vec2(hw, -hh), vec2(hw, hh), vec2(-hw, hh), vec2(-hw, -hh)];
    }
    const STEPS: usize = 8;
    let mut out = Vec::with_capacity(4 * (STEPS + 1));
    for (cx, cy, a0) in [(hw, -hh, -90.0f32), (hw, hh, 0.0), (-hw, hh, 90.0), (-hw, -hh, 180.0)] {
        for k in 0..=STEPS {
            let a = (a0 + 90.0 * k as f32 / STEPS as f32).to_radians();
            out.push(vec2(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    out
}

/// A circle of radius `r` centred on the origin, counter-clockwise.
fn circle_outline(r: f32) -> Vec<Vec2> {
    const STEPS: usize = 32;
    (0..STEPS)
        .map(|k| {
            let a = std::f32::consts::TAU * k as f32 / STEPS as f32;
            vec2(r * a.cos(), r * a.sin())
        })
        .collect()
}

/// Points of an arc (degrees, counter-clockwise from +x in footprint coordinates), for drawing.
fn arc_points(c: Vec2, r: f32, start_deg: f32, end_deg: f32) -> Vec<Vec2> {
    const STEPS: usize = 48;
    (0..=STEPS)
        .map(|k| {
            let a = (start_deg + (end_deg - start_deg) * k as f32 / STEPS as f32).to_radians();
            c + vec2(r * a.cos(), r * a.sin())
        })
        .collect()
}

pub(super) fn draw_track(p: &Painter, pv: &PView, t: &Track, col: Color32) {
    let w = (t.width.mm() * pv.z()).max(1.0);
    let pts: Vec<Pos2> = t.points.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
    crate::ui_kit::thick_polyline(p, &pts, w, col);
}

fn graphic_layer(g: &FpGraphic) -> Layer {
    match g {
        FpGraphic::Rect { layer, .. } => *layer,
        FpGraphic::Line { layer, .. } | FpGraphic::Circle { layer, .. } | FpGraphic::Arc { layer, .. } => *layer,
    }
}

/// Silkscreen and outline graphics of a footprint, in the order the definition lists them.
pub(super) fn draw_overlay(p: &Painter, pv: &PView, fp: &Footprint, def: &FootprintDef, col: Color32, text: bool) {
    draw_graphics_where(p, pv, fp, def, col, &|_| true);
    if text {
        draw_designator(p, pv, fp, def, col);
    }
}

/// The graphics of a footprint whose board side layer passes `want`, in the order the definition lists them.
fn draw_graphics_where(p: &Painter, pv: &PView, fp: &Footprint, def: &FootprintDef, col: Color32, want: &dyn Fn(Layer) -> bool) {
    let s = Stroke::new((0.2 * pv.z()).max(1.0), col);
    for g in &crate::model::primitive_graphics(&def.graphics) {
        if !want(side_layer(fp, graphic_layer(g))) {
            continue;
        }
        match g {
            FpGraphic::Rect { .. } => {}
            FpGraphic::Line { a, b, .. } => {
                let ends = [pv.s(fx(fp, vec_mm(*a))), pv.s(fx(fp, vec_mm(*b)))];
                crate::ui_kit::thick_polyline(p, &ends, s.width, col);
            }
            FpGraphic::Circle { c, r, .. } => {
                // The radius is the centre line of the stroke (egui strokes lie outside the radius).
                crate::pcb::fp_paint::circle_ring(p, pv.s(fx(fp, vec_mm(*c))), r.mm() * pv.z(), s.width, col);
            }
            FpGraphic::Arc { c, r, start_deg, end_deg, .. } => {
                let pts = arc_points(vec_mm(*c), r.mm(), *start_deg, *end_deg)
                    .into_iter()
                    .map(|q| pv.s(fx(fp, q)))
                    .collect::<Vec<_>>();
                crate::ui_kit::thick_polyline(p, &pts, s.width, col);
            }
        }
    }
}

/// The copper graphics of the footprints on `layer` (lines, arcs and circles a footprint carries on copper), drawn
/// in the copper pass of that layer.
fn draw_copper_graphics(p: &Painter, pv: &PView, pcb: &Pcb, layer: Layer, col: Color32, view: Rect) {
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        if !fp_box(f, def).intersects(view) || !def.graphics.iter().any(|g| side_layer(f, graphic_layer(g)) == layer) {
            continue;
        }
        draw_graphics_where(p, pv, f, def, col, &|l| l == layer);
    }
}

/// The designator of a footprint, drawn over its overlay when it is large enough. Its anchor, size and turn come
/// from the shared plate (`text_style::designator_plate`), as the 3D view and the outputs take them.
fn draw_designator(p: &Painter, pv: &PView, fp: &Footprint, def: &FootprintDef, col: Color32) {
    let Some(d) = designator_plate(fp, def) else { return };
    let px = d.height * pv.z();
    if px >= 5.0 {
        let style = d.style.as_ref();
        if d.bottom {
            // A bottom part's designator reads mirrored, as on its silk: the shared strokes (the same as the 3D view
            // and the Gerber silk) are drawn, as the font cannot be mirrored.
            let width = (d.height as f64 * crate::output::gerber::text_pen(style) * pv.z() as f64).max(1.0) as f32;
            for line in crate::pcb::text_style::designator_strokes_mm(&d) {
                let pts: Vec<Pos2> = line.iter().map(|q| pv.s(pos2(q[0] as f32, q[1] as f32))).collect();
                p.add(Shape::line(pts, Stroke::new(width, colour_of(style, col))));
            }
        } else {
            let at = pv.s(d.at);
            super::fp_texts::paint_turned(
                p,
                at,
                align2(d.anchor),
                &d.text,
                font_of(style, px),
                colour_of(style, col),
                d.rot_deg,
                skew_of(style),
            );
        }
    }
}

pub(super) fn draw_text(p: &Painter, pv: &PView, t: &PcbText, col: Color32, scope: &crate::project::params::ParamScope) {
    let px = t.height.mm() * pv.z();
    if px >= 4.0 {
        let text = crate::project::params::expand(&t.text, scope);
        let at = pv.s(p2(pt_mm(t.pos)));
        super::text_style::paint_block(p, at, px, &text, t.style.as_ref(), col, TEXT_ANCHOR, t.rot_deg);
    }
}

/// Box of a text in board millimetres, for the culling of the view: its anchored box, widened by a line.
fn text_box(t: &PcbText) -> Rect {
    string_rect(t).expand(t.height.mm())
}

pub(super) fn draw_2d(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, rect: Rect) {
    p.rect_filled(rect, 0.0, Color32::BLACK);
    let board = pcb_bbox(pcb);
    if st.show_grid {
        super::guides::draw_grid(p, pv, pcb, rect);
    }
    // The origin marker sits on the grid and under every object (View Configuration > Additional Options).
    if st.show_origin {
        super::origin::draw(p, pv, pcb);
    }
    let col = |l: Layer| st.color(l);
    let view = view_box(pv, p.clip_rect());
    // Single Layer Mode shows the current layer plus pads and the outline.
    let vis = |l: Layer| st.is_visible(l) && (!st.single_layer || l == st.layer || l == Layer::MultiLayer || l == Layer::Mechanical(1));
    // Mid-Layers sit between Bottom and Top, drawn from the bottom up.
    let mids: Vec<Layer> = pcb.stackup.copper_layers().into_iter().filter(|l| matches!(l, Layer::Mid(_))).collect();
    let order: Vec<Layer> = if st.layer == Layer::Bottom || st.flip {
        let mut o = vec![Layer::Top, Layer::TopOverlay];
        o.extend(mids.iter());
        o.extend([Layer::Bottom, Layer::MultiLayer, Layer::BottomOverlay, Layer::Mechanical(1)]);
        o
    } else {
        let mut o = vec![Layer::Bottom, Layer::BottomOverlay];
        o.extend(mids.iter().rev());
        o.extend([Layer::Top, Layer::MultiLayer, Layer::TopOverlay, Layer::Mechanical(1)]);
        o
    };
    for l in order {
        if !vis(l) {
            continue;
        }
        super::obj_pour::draw_layer(p, pv, pcb, st, l);
        super::obj_pour::draw_cutouts(p, pv, pcb, st, l);
        draw_plane_layer(p, pv, pcb, st, l);
        super::obj_copper::draw_layer(p, pv, pcb, st, l);
        match l {
            Layer::Mid(_) => {
                if st.obj_vis[O_COMP] {
                    draw_copper_graphics(p, pv, pcb, l, col(l), view);
                }
                if let Some(c) = st.obj_col(O_TRACK, col(l)) {
                    for t in pcb.tracks.iter().filter(|t| t.layer == l && track_box(t).intersects(view)) {
                        draw_track(p, pv, t, c);
                    }
                }
                if let Some(c) = st.obj_col(O_PAD, col(l)) {
                    draw_shaped_pads(p, pv, pcb, l, c);
                }
            }
            Layer::Top | Layer::Bottom => {
                if st.obj_vis[O_COMP] {
                    draw_copper_graphics(p, pv, pcb, l, col(l), view);
                }
                if let Some(c) = st.obj_col(O_TRACK, col(l)) {
                    for t in pcb.tracks.iter().filter(|t| t.layer == l && track_box(t).intersects(view)) {
                        draw_track(p, pv, t, c);
                    }
                }
                if let Some(c) = st.obj_col(O_PAD, col(l)) {
                    for f in pcb
                        .footprints
                        .iter()
                        .filter(|f| (f.bottom && l == Layer::Bottom) || (!f.bottom && l == Layer::Top))
                    {
                        let Some(def) = pcb.def_of(f) else { continue };
                        if !fp_box(f, def).intersects(view) {
                            continue;
                        }
                        for pad in def.pads.iter().filter(|p| p.hole == Nm::ZERO && !padgeom::is_shaped(p)) {
                            draw_pad(p, pv, f, pad, c, c);
                        }
                    }
                    draw_shaped_pads(p, pv, pcb, l, c);
                }
            }
            Layer::MultiLayer => {
                if let Some(c) = st.obj_col(O_PAD, col(l)) {
                    for (fi, f) in pcb.footprints.iter().enumerate() {
                        let Some(def) = pcb.def_of(f) else { continue };
                        if !fp_box(f, def).intersects(view) {
                            continue;
                        }
                        for (pi, pad) in def.pads.iter().enumerate().filter(|(_, p)| p.hole > Nm::ZERO) {
                            // Shaped pads keep their copper on the copper layers; only the hole is drawn here.
                            if padgeom::is_shaped(pad) {
                                draw_pad_hole(p, pv, pcb, fi, pi, PAD_HOLE);
                            } else {
                                draw_pad(p, pv, f, pad, c, PAD_HOLE);
                                if pad.slot > pad.hole {
                                    draw_pad_hole(p, pv, pcb, fi, pi, PAD_HOLE);
                                }
                            }
                        }
                        for (hc, hd) in &def.npth {
                            p.circle_filled(pv.s(fx(f, vec_mm(*hc))), hd.mm() / 2.0 * pv.z(), Color32::from_rgb(0x00, 0x5a, 0x5a));
                        }
                    }
                }
                if let Some(c) = st.obj_col(O_VIA, col(l)) {
                    // Single Layer Mode shows only the vias that reach the current layer.
                    for v in pcb
                        .vias
                        .iter()
                        .filter(|v| (!st.single_layer || crate::board::hdi::via_on(pcb, v, st.layer)) && via_box(v).intersects(view))
                    {
                        draw_via(p, pv, pcb, st, v, c);
                    }
                }
                // Pad numbers are text: left out while the view moves.
                if st.pad_numbers && pv.z() >= 6.0 && !lod::moving() {
                    for f in &pcb.footprints {
                        let Some(def) = pcb.def_of(f) else { continue };
                        if !fp_box(f, def).intersects(view) {
                            continue;
                        }
                        for pad in &def.pads {
                            let c = pv.s(fx(f, vec_mm(pad.pos)));
                            lod::text(
                                p,
                                c,
                                Align2::CENTER_CENTER,
                                pad.number.as_str(),
                                FontId::proportional((0.9 * pv.z()).min(14.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                }
            }
            Layer::TopOverlay | Layer::BottomOverlay => {
                let bottom = l == Layer::BottomOverlay;
                for f in pcb.footprints.iter().filter(|f| f.bottom == bottom) {
                    let Some(def) = pcb.def_of(f) else { continue };
                    if !fp_box(f, def).intersects(view) {
                        continue;
                    }
                    if st.obj_vis[O_COMP] {
                        draw_graphics_where(p, pv, f, def, col(l), &|g| !g.is_copper());
                    }
                    if st.obj_vis[O_TEXT] {
                        draw_designator(p, pv, f, def, col(l));
                    }
                }
                if let Some(c) = st.obj_col(O_TEXT, col(l)) {
                    for t in pcb.texts.iter().filter(|t| t.layer == l && text_box(t).intersects(view)) {
                        draw_text(p, pv, t, c, &pcb.param_scope);
                    }
                }
            }
            Layer::Mechanical(1) => match &pcb.outline {
                // A board with no shape yet draws nothing: the black background only.
                _ if !pcb.has_board() => {}
                Some(poly) => super::outline::draw_board_outline(p, pv, poly, col(l)),
                None => {
                    let r = Rect::from_two_pos(pv.s(board.min), pv.s(board.max));
                    p.rect_stroke(r, pcb.corner.mm() * pv.z(), Stroke::new(1.5_f32, col(l)), StrokeKind::Middle);
                }
            },
            // The other mechanical and fabrication layers hold no objects yet.
            _ => {}
        }
        // Net and pin names on the copper of this layer, when zoomed in (drawn over the copper just painted).
        if pv.z() >= 6.0 {
            super::copper_names::draw_layer(p, pv, pcb, st, l);
        }
        // The texts of the footprints on this layer, with their placeholders filled in.
        if let Some(c) = st.obj_col(O_TEXT, col(l)) {
            for bt in super::fp_texts::on_layer(pcb, l) {
                super::fp_texts::draw(p, pv, &bt, c);
            }
        }
    }
    // Multi-Layer cutouts are drawn once, over the copper layers (only when one of them is visible).
    if pcb.stackup.copper_layers().into_iter().any(vis) {
        super::obj_pour::draw_multi_cutouts(p, pv, pcb, st);
    }
    // Mechanical holes go over every layer, as drills do.
    if st.obj_vis[O_OTHER] {
        super::obj_hole::draw(p, pv, pcb, st.color(Layer::Top));
    }
    // Panel copies: read-only, greyed outlines and tracks of the array's boards.
    let grey = Color32::from_rgb(0x80, 0x80, 0x88);
    for poly in &st.panel_copies.0 {
        let mut pts: Vec<Pos2> = poly.iter().map(|q| pv.s(pos2(pt_mm(*q)[0], pt_mm(*q)[1]))).collect();
        if let Some(first) = pts.first().copied() {
            pts.push(first);
            p.add(Shape::line(pts, Stroke::new(1.0_f32, grey)));
        }
    }
    for poly in &st.panel_copies.1 {
        let pts: Vec<Pos2> = poly.iter().map(|q| pv.s(pos2(pt_mm(*q)[0], pt_mm(*q)[1]))).collect();
        p.add(Shape::line(pts, Stroke::new(0.8_f32, grey)));
    }
    draw_testpoints(p, pv, pcb);
    if st.show_ratsnest {
        draw_ratsnest(p, pv, pcb, st.rats.cached());
    }
    super::obj_graphics::draw_2d(p, pv, pcb, st);
    super::obj_shapes::draw_2d(p, pv, pcb, st);
    super::body_proj::draw_board(p, pv, pcb, st);
    super::guides::draw_guides(p, pv, pcb, rect);
    super::highlight::draw_over(p, pv, pcb, st);
    super::drc_view::draw_markers(p, pv, pcb, st);
}

/// Testpoints: a ring with a cross over each probed pad or via. Nothing is drawn without testpoints.
fn draw_testpoints(p: &Painter, pv: &PView, pcb: &Pcb) {
    let marks = crate::board::testpoint::marks(pcb);
    if marks.is_empty() {
        return;
    }
    let col = Color32::from_rgb(0xff, 0x3d, 0xd6);
    for tp in &marks {
        let Ok(t) = crate::board::testpoint::resolve(pcb, tp) else { continue };
        let Some(c) = crate::board::testpoint::target_pos(pcb, t) else { continue };
        let cc = pv.s(p2([c[0] as f32, c[1] as f32]));
        let r = (0.6_f32 * pv.z()).max(4.0);
        p.circle_stroke(cc, r, Stroke::new(1.5_f32, col));
        p.line_segment([cc - vec2(r, 0.0), cc + vec2(r, 0.0)], Stroke::new(1.0_f32, col));
        p.line_segment([cc - vec2(0.0, r), cc + vec2(0.0, r)], Stroke::new(1.0_f32, col));
    }
}

/// The Route tool while routing: the planned copper and vias, and the targets of the route's net
/// (pads and vias as rings, tracks as a light band).
pub(super) fn draw_route(p: &Painter, pv: &PView, st: &PcbState, pre: &super::route_tool::Preview) {
    let ctx = &st.route_ctx;
    let hl = Color32::from_rgb(0xff, 0xd8, 0x40);
    for t in &ctx.targets {
        if t.shape.len() == 1 {
            p.circle_stroke(pv.s(t.shape[0]), (t.radius * pv.z()).max(2.0) + 2.0, Stroke::new(2.0_f32, hl));
        } else {
            let pts: Vec<Pos2> = t.shape.iter().map(|q| pv.s(*q)).collect();
            crate::ui_kit::thick_polyline(p, &pts, (t.radius * 2.0 * pv.z()).max(2.0), hl.gamma_multiply(0.35));
        }
    }
    for (layer, pts) in &pre.pieces {
        if pts.len() < 2 {
            continue;
        }
        let t = Track {
            locked: false,
            layer: *layer,
            width: ctx.width,
            points: pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect(),
            net: ctx.net,
        };
        draw_track(p, pv, &t, st.color(*layer).gamma_multiply(0.7));
    }
    let via_col = Color32::from_rgb(0xc0, 0xc0, 0xc0).gamma_multiply(0.7);
    for v in &pre.vias {
        let c = pv.s(v.at);
        p.circle_filled(c, ctx.via_dia.mm() / 2.0 * pv.z(), via_col);
        p.circle_filled(c, ctx.via_hole.mm() / 2.0 * pv.z(), VIA_HOLE);
    }
    // Look-ahead: the uncommitted part dashed, the next segment as a ghost to the nearest
    // target, the via that `2` or a layer key would place at the cursor, and the mode in the corner.
    let look = Color32::from_rgb(0xe0, 0xf0, 0xff);
    let pending: Vec<Pos2> = pre.pending.iter().map(|q| pv.s(*q)).collect();
    if pending.len() >= 2 {
        p.extend(Shape::dashed_line(&pending, Stroke::new(1.5_f32, look), 4.0, 3.0));
    }
    if let Some([a, b]) = pre.ghost {
        p.extend(Shape::dashed_line(
            &[pv.s(a), pv.s(b)],
            Stroke::new(1.0_f32, look.gamma_multiply(0.5)),
            2.0,
            4.0,
        ));
    }
    if let Some(v) = pre.via_ghost {
        p.circle_stroke(pv.s(v), ctx.via_dia.mm() / 2.0 * pv.z(), Stroke::new(1.0_f32, look.gamma_multiply(0.7)));
    }
    let clip = p.clip_rect();
    p.text(
        clip.min + vec2(10.0, 10.0),
        Align2::LEFT_TOP,
        super::route_tool::label(st),
        FontId::proportional(12.0),
        look,
    );
}

/// Plane copper of the negative plane layers, as triangles in board millimetres with the holes
/// (clearances, split and thermal gaps) left out. Rebuilt only when the board's edit counter changes.
#[derive(Clone, Debug, Default)]
pub struct PlaneCache {
    key: Option<u64>,
    tris: Vec<(Layer, [[f64; 2]; 3])>,
    /// Per plane shape of `conn_planes::areas`: its fingerprint and triangles (layer-independent).
    plane_parts: Vec<(u64, Vec<[[f64; 2]; 3]>)>,
    /// Fingerprint of each pour / region in `pours` / `regions` (same index).
    pour_fps: Vec<u64>,
    region_fps: Vec<u64>,
    /// Triangles of each copper pour (index into `Pcb::pours`), in board millimetres: the islands
    /// and their holes (U4: triangulated once per edit, not per frame).
    pub pours: Vec<FillTris>,
    /// Triangles of each copper region (index into `Pcb::regions`): outline and cut-outs.
    pub regions: Vec<FillTris>,
    /// Objects (pours, regions, plane shapes) triangulated so far; only counted in tests.
    #[cfg(test)]
    pub triangulated: usize,
}

/// A hash of the geometry of one object: the rings of its fill, in integer nanometres. Equal
/// fingerprints mean equal triangles, so a cached result can be reused.
fn pour_fingerprint(q: &Pour) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    q.filled.len().hash(&mut h);
    for p in &q.filled {
        p.outer.hash(&mut h);
        p.holes.hash(&mut h);
    }
    h.finish()
}

fn region_fingerprint(r: &Region) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    r.outline.hash(&mut h);
    r.cutouts.hash(&mut h);
    h.finish()
}

fn shape_fingerprint(shape: &Area) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    shape.len().hash(&mut h);
    for p in shape {
        p.outer.hash(&mut h);
        p.holes.hash(&mut h);
    }
    h.finish()
}

/// The previous run's cached values grouped by fingerprint, so an object takes one of an equal fingerprint.
fn group_by_fp<T>(pairs: impl IntoIterator<Item = (u64, T)>) -> std::collections::HashMap<u64, Vec<T>> {
    let mut m: std::collections::HashMap<u64, Vec<T>> = std::collections::HashMap::new();
    for (fp, t) in pairs {
        m.entry(fp).or_default().push(t);
    }
    m
}

fn take_cached<T>(m: &mut std::collections::HashMap<u64, Vec<T>>, fp: u64) -> Option<T> {
    m.get_mut(&fp).and_then(Vec::pop)
}

fn pour_tris(q: &Pour) -> FillTris {
    let mut t = FillTris::default();
    for poly in &q.filled {
        t.solid.extend(poly_tris(&poly.outer));
        for h in &poly.holes {
            t.cut.extend(poly_tris(h));
        }
    }
    t
}

fn region_tris(r: &Region) -> FillTris {
    FillTris {
        solid: poly_tris(&r.outline),
        cut: r.cutouts.iter().flat_map(|c| poly_tris(c)).collect(),
    }
}

/// Triangles of one filled object: the solid parts and the parts cut out of them.
#[derive(Clone, Debug, Default)]
pub struct FillTris {
    pub solid: Vec<[Pos2; 3]>,
    pub cut: Vec<[Pos2; 3]>,
}

/// Triangles of a polygon in board millimetres, as `[Pos2; 3]`. Earcut (z-order hashed ear
/// clipping) in f64: an imported KiCad fill is one ring of 20 000+ points with zero-width slits to
/// its holes, which took 30+ s with plain ear clipping.
fn poly_tris(poly: &[Pt]) -> Vec<[Pos2; 3]> {
    if poly.len() < 3 {
        return vec![];
    }
    let data: Vec<[f64; 2]> = poly.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect();
    let mut idx: Vec<u32> = vec![];
    earcut::Earcut::new().earcut(data.iter().copied(), &[] as &[u32], &mut idx);
    let at = |i: u32| {
        let [x, y] = data[i as usize];
        Pos2::new(x as f32, y as f32)
    };
    idx.as_chunks::<3>().0.iter().map(|t| [at(t[0]), at(t[1]), at(t[2])]).collect()
}

impl PlaneCache {
    /// Recomputes the triangles for `pcb` at edit counter `gen` (a no-op when `gen` is unchanged).
    /// Objects whose geometry did not change since the last update keep their triangles (matched by
    /// fingerprint, so pours and regions may be reordered or deleted); only the others are triangulated.
    pub fn update(&mut self, pcb: &Pcb, gen: u64) {
        if self.key == Some(gen) {
            return;
        }
        let mut old_planes = group_by_fp(std::mem::take(&mut self.plane_parts));
        let mut tris = vec![];
        let mut plane_parts = vec![];
        for (l, _, shape) in conn_planes::areas(pcb) {
            let fp = shape_fingerprint(&shape);
            let t = match take_cached(&mut old_planes, fp) {
                Some(t) => t,
                None => {
                    self.note_triangulated();
                    plane_triangles(&shape)
                }
            };
            tris.extend(t.iter().map(|x| (l, *x)));
            plane_parts.push((fp, t));
        }
        self.tris = tris;
        self.plane_parts = plane_parts;

        let mut old_pours = group_by_fp(self.pour_fps.drain(..).zip(self.pours.drain(..)));
        let mut pours = Vec::with_capacity(pcb.pours.len());
        let mut pour_fps = Vec::with_capacity(pcb.pours.len());
        for q in &pcb.pours {
            let fp = pour_fingerprint(q);
            let t = match take_cached(&mut old_pours, fp) {
                Some(t) => t,
                None => {
                    self.note_triangulated();
                    pour_tris(q)
                }
            };
            pours.push(t);
            pour_fps.push(fp);
        }
        self.pours = pours;
        self.pour_fps = pour_fps;

        let mut old_regions = group_by_fp(self.region_fps.drain(..).zip(self.regions.drain(..)));
        let mut regions = Vec::with_capacity(pcb.regions.len());
        let mut region_fps = Vec::with_capacity(pcb.regions.len());
        for r in &pcb.regions {
            let fp = region_fingerprint(r);
            let t = match take_cached(&mut old_regions, fp) {
                Some(t) => t,
                None => {
                    self.note_triangulated();
                    region_tris(r)
                }
            };
            regions.push(t);
            region_fps.push(fp);
        }
        self.regions = regions;
        self.region_fps = region_fps;
        self.key = Some(gen);
    }

    #[cfg(test)]
    fn note_triangulated(&mut self) {
        self.triangulated += 1;
    }

    #[cfg(not(test))]
    fn note_triangulated(&mut self) {}
}

/// The copper of a plane shape as triangles (board mm); the holes of each polygon are not covered.
pub fn plane_triangles(shape: &Area) -> Vec<[[f64; 2]; 3]> {
    let ring = |r: &[Pt]| -> Vec<[f64; 2]> { r.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect() };
    let mut out = vec![];
    for poly in shape {
        let holes: Vec<Vec<[f64; 2]>> = poly.holes.iter().filter(|h| h.len() >= 3).map(|h| ring(h)).collect();
        out.extend(crate::mesh3d::build::triangulate_with_holes(&ring(&poly.outer), &holes));
    }
    out
}

/// A negative plane layer: its plane copper in the layer colour (the clearances are holes in it, as
/// the shape has them), and the outlines of its splits dashed.
fn draw_plane_layer(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, l: Layer) {
    if !pcb.stackup.plane_layers().contains(&l) {
        return;
    }
    let Some(col) = st.obj_col(O_POUR, st.color(l)) else { return };
    let mut mesh = Mesh::default();
    for (_, t) in st.planes.tris.iter().filter(|(tl, _)| *tl == l) {
        let base = mesh.vertices.len() as u32;
        for q in t {
            mesh.colored_vertex(pv.s(p2([q[0] as f32, q[1] as f32])), col);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    if !mesh.is_empty() {
        p.add(Shape::mesh(mesh));
    }
    for s in pcb.plane_splits.iter().filter(|s| s.layer == l && s.outline.len() >= 2) {
        let mut pts: Vec<Pos2> = s.outline.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
        pts.push(pts[0]);
        p.extend(Shape::dashed_line(&pts, Stroke::new(1.0_f32, col), 6.0, 4.0));
    }
}

/// A via on the board. A through via is one disc in `c`. A blind, buried or micro via shows its span:
/// the outer ring in the colour of its first layer, the core in its second layer's colour; a laser
/// microvia also has a thin white ring.
fn draw_via(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, v: &Via, c: Color32) {
    let cc = pv.s(p2(pt_mm(v.pos)));
    let (through_a, through_b) = crate::board::hdi::through_span(&pcb.stackup);
    let through = (v.from == through_a && v.to == through_b) || (v.from == through_b && v.to == through_a);
    // The active copper layer shows its own pad size from the stack-up; the other layers show the via's size.
    let dia = if st.layer.is_copper() && crate::board::hdi::via_on(pcb, v, st.layer) {
        super::props_via::pad_dia(&pcb.stackup, v, st.layer)
    } else {
        v.dia
    };
    let r = dia.mm() / 2.0 * pv.z();
    if through {
        p.circle_filled(cc, r, c);
    } else {
        p.circle_filled(cc, r, st.color(v.from));
        p.circle_filled(cc, r * 0.6, st.color(v.to));
        if crate::board::hdi::is_microvia(&pcb.stackup, v) {
            p.circle_stroke(cc, r, Stroke::new(1.0_f32, Color32::WHITE));
        }
    }
    p.circle_filled(cc, v.hole.mm() / 2.0 * pv.z(), VIA_HOLE);
}

/// Rat lines (missing connections): 1 px, in the colour of the net, light grey without one.
fn draw_ratsnest(p: &Painter, pv: &PView, pcb: &Pcb, lines: &[crate::board::connectivity::RatLine]) {
    for l in lines {
        let col = pcb
            .net(l.net)
            .and_then(|n| n.color)
            .map_or(Color32::from_gray(0xb0), |c| Color32::from_rgb(c[0], c[1], c[2]));
        p.line_segment([pv.s(p2(pt_mm(l.a))), pv.s(p2(pt_mm(l.b)))], Stroke::new(1.0_f32, col));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PadLayers, PadShape};

    #[test]
    fn a_slot_hole_is_triangulated_over_its_whole_area() {
        // Ear clipping must cover a stadium completely, or the slot paints only part of its hole. The USB-C shield
        // slot (1.7 x 0.6 mm) and a few other lengths and turns.
        for (len, rot) in [(1.7_f64, 0.0_f64), (1.7, 90.0), (1.4, 45.0), (3.0, 30.0), (6.0, 0.0)] {
            let (c, s) = rot.to_radians().sin_cos();
            let half = (len - 0.6) / 2.0;
            let ring = crate::board::geom2d::capsule([-c * half * 1e6, -s * half * 1e6], [c * half * 1e6, s * half * 1e6], 0.3e6);
            let pts: Vec<Pos2> = ring.iter().map(|q| pos2((q[0] / 1e6) as f32, (q[1] / 1e6) as f32)).collect();
            let shoelace = |a: Pos2, b: Pos2, c: Pos2| ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() as f64 / 2.0;
            let poly_area: f64 = (0..pts.len())
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    (a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64) / 2.0
                })
                .sum::<f64>()
                .abs();
            let tri: f64 = triangulate(&pts).iter().map(|t| shoelace(pts[t[0]], pts[t[1]], pts[t[2]])).sum();
            let expect = (len - 0.6) * 0.6 + std::f64::consts::PI * 0.09;
            assert!((poly_area - expect).abs() < 2e-2, "capsule area {poly_area} for slot {len} at {rot}");
            assert!((tri - poly_area).abs() < 1e-3, "triangles cover {tri} of {poly_area} for slot {len} at {rot}");
        }
    }

    fn pad(w: f32, h: f32, shape: PadShape, rot_deg: f32, at: [f32; 2]) -> PadDef {
        PadDef {
            number: "1".into(),
            pos: [Nm::from_mm(at[0] as f64), Nm::from_mm(at[1] as f64)],
            size: [Nm::from_mm(w as f64), Nm::from_mm(h as f64)],
            shape,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg,
            paste: true,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// Area by the shoelace formula (the outline is a simple polygon).
    fn area(poly: &[Vec2]) -> f32 {
        let n = poly.len();
        (0..n)
            .map(|i| {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                a.x * b.y - b.x * a.y
            })
            .sum::<f32>()
            / 2.0
    }

    fn bounds(poly: &[Vec2]) -> (Vec2, Vec2) {
        poly.iter()
            .fold((vec2(f32::MAX, f32::MAX), vec2(f32::MIN, f32::MIN)), |(lo, hi), q| (lo.min(*q), hi.max(*q)))
    }

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    /// A board with one footprint "T" holding `pad` at (10, 10), turned by `fp_rot`.
    fn board_with_pad(pad: PadDef, fp_rot: f32) -> Pcb {
        let mut pcb = Pcb::default();
        let def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            prefix: "T".into(),
            pads: vec![pad],
            courtyard: [[Nm::from_mm(-5.0), Nm::from_mm(-5.0)], [Nm::from_mm(5.0), Nm::from_mm(5.0)]],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "T".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: fp_rot,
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
        pcb
    }

    #[test]
    fn rotated_pad_outline_is_the_copper_shape() {
        // The drawn outline (pad_outline_mm turned by the footprint, as draw_pad does) must have the
        // area and the bounding box of the copper shape geom2d builds (item_shape). RoundRect is left
        // out: geom2d takes half the short side as its corner radius, the drawing and Gerber the whole.
        for (shape, w, h) in [(PadShape::Rect, 2.0_f32, 1.0), (PadShape::Slot, 2.0, 1.0), (PadShape::Slot, 1.0, 2.0)] {
            for (pad_rot, fp_rot) in [(0.0_f32, 0.0_f32), (30.0_f32, 0.0_f32), (45.0, 90.0), (90.0, 0.0), (0.0, 90.0)] {
                let mut pd = pad(w, h, shape, 0.0, [0.0, 0.0]);
                pd.rot_deg = pad_rot;
                let f = Footprint {
                    pad_connect: vec![],
                    pad_classes: vec![],
                    uid: 1,
                    footprint: "T".into(),
                    designator: "R1".into(),
                    comment: String::new(),
                    pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
                    rot_deg: fp_rot,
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
                };
                let drawn: Vec<Vec2> = pad_outline_mm(&pd).into_iter().map(|q| fx(&f, q).to_vec2()).collect();
                let pcb = board_with_pad(pd.clone(), fp_rot);
                let copper = crate::board::geom2d::item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
                assert_eq!(copper.len(), 1, "one copper polygon for {shape:?} {pad_rot} {fp_rot}");
                let outer: Vec<Vec2> = copper[0].outer.iter().map(|p| vec2(p[0].mm(), p[1].mm())).collect();
                let (lo, hi) = bounds(&drawn);
                let (clo, chi) = bounds(&outer);
                // geom2d's copper of a turned Oval reaches about 0.05 mm further than the true stadium
                // (reported separately); there only the drawn outline is checked, against the exact extent.
                let turned_oval = shape == PadShape::Slot && pad_rot % 90.0 != 0.0;
                if turned_oval {
                    // Exact stadium extent along y: half the straight part times |sin| of the total turn, plus the round end.
                    let (long, short) = (w.max(h), w.min(h));
                    let total = pad_rot + fp_rot + if w >= h { 0.0 } else { 90.0 };
                    let ext_y = (long - short) / 2.0 * total.to_radians().sin().abs() + short / 2.0;
                    assert!(
                        close(hi.y - 10.0, ext_y, 5e-3) && close(10.0 - lo.y, ext_y, 5e-3),
                        "turned oval y {lo:?} {hi:?} want {ext_y} ({pad_rot} {fp_rot})"
                    );
                    continue;
                }
                assert!(
                    close(lo.x, clo.x, 1e-3) && close(lo.y, clo.y, 1e-3),
                    "min {lo:?} vs {clo:?} ({shape:?} {pad_rot} {fp_rot})"
                );
                assert!(
                    close(hi.x, chi.x, 1e-3) && close(hi.y, chi.y, 1e-3),
                    "max {hi:?} vs {chi:?} ({shape:?} {pad_rot} {fp_rot})"
                );
                let (a, b) = (area(&drawn).abs(), area(&outer).abs());
                assert!(close(a, b, 0.01 * b), "area {a} vs {b} ({shape:?} {pad_rot} {fp_rot})");
            }
        }
    }

    #[test]
    fn plane_triangles_leave_the_holes_out() {
        // A 10 x 10 mm plane with a 2 x 2 mm hole: 96 mm2 of copper, however it is triangulated.
        let pt = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let shape = vec![crate::board::geom2d::Polygon {
            outer: vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0)],
            holes: vec![vec![pt(4.0, 4.0), pt(6.0, 4.0), pt(6.0, 6.0), pt(4.0, 6.0)]],
        }];
        let tris = plane_triangles(&shape);
        assert!(!tris.is_empty());
        let area: f64 = tris
            .iter()
            .map(|t| 0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1])).abs())
            .sum();
        assert!((area - 96.0).abs() < 1e-6, "area {area}");
    }

    /// `PlaneCache` triangles of every pour, as plain coordinates, to compare two updates.
    /// (solid, cut) triangle corners of each pour.
    type Corners = Vec<[f32; 2]>;

    fn pour_coords(cache: &PlaneCache) -> Vec<(Corners, Corners)> {
        let flat = |t: &[[Pos2; 3]]| t.iter().flatten().map(|p| [p.x, p.y]).collect::<Vec<_>>();
        cache.pours.iter().map(|f| (flat(&f.solid), flat(&f.cut))).collect()
    }

    #[test]
    fn plane_cache_keeps_the_triangles_of_unchanged_pours() {
        let pt = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)];
        let pour = |name: &str, x: f64| Pour {
            locked: false,
            fill_mode: PourFill::Solid,
            pad_connect: PadConnect::Rule,
            name: name.into(),
            layer: Layer::Top,
            net: NetId(1),
            outline: rect(-1.0, -1.0, 40.0, 10.0),
            priority: 0,
            remove_islands: false,
            min_area_mm2: 0.0,
            remove_dead: false,
            filled: vec![PourPoly {
                outer: rect(x, 0.0, x + 5.0, 5.0),
                holes: vec![rect(x + 1.0, 1.0, x + 2.0, 2.0)],
            }],
        };
        let mut pcb = Pcb {
            pours: vec![pour("A", 0.0), pour("B", 10.0), pour("C", 20.0)],
            ..Pcb::default()
        };
        let mut cache = PlaneCache::default();
        cache.update(&pcb, 1);
        assert_eq!(cache.triangulated, 3);
        let first = pour_coords(&cache);

        // A new edit counter with the same pours: nothing is triangulated again, the triangles are the same.
        cache.update(&pcb, 2);
        assert_eq!(cache.triangulated, 3);
        assert_eq!(pour_coords(&cache), first);

        // Reordering the pours keeps their triangles too (matched by geometry, not by index).
        pcb.pours.swap(0, 2);
        cache.update(&pcb, 3);
        assert_eq!(cache.triangulated, 3);
        assert_eq!(pour_coords(&cache)[0], first[2]);

        // Changing one pour re-triangulates that pour only.
        pcb.pours[1].filled[0].outer = rect(10.0, 0.0, 17.0, 6.0);
        cache.update(&pcb, 4);
        assert_eq!(cache.triangulated, 4);
        let after = pour_coords(&cache);
        assert_eq!(after[0], first[2]);
        assert_eq!(after[2], first[0]);
        assert_ne!(after[1], first[1]);
    }

    #[test]
    fn rect_pad_is_its_four_corners() {
        let poly = pad_outline_mm(&pad(1.0, 0.5, PadShape::Rect, 0.0, [0.0, 0.0]));
        assert_eq!(poly.len(), 4);
        assert!(close(area(&poly), 0.5, 1e-5));
    }

    #[test]
    fn rect_pad_turns_with_its_rotation() {
        // 1 x 0.5 turned by 90 degrees: 0.5 wide and 1 tall.
        let (lo, hi) = bounds(&pad_outline_mm(&pad(1.0, 0.5, PadShape::Rect, 90.0, [0.0, 0.0])));
        assert!(close(lo.x, -0.25, 1e-5) && close(hi.x, 0.25, 1e-5));
        assert!(close(lo.y, -0.5, 1e-5) && close(hi.y, 0.5, 1e-5));
        // A 30 degree turn keeps the area.
        let poly = pad_outline_mm(&pad(1.0, 0.5, PadShape::Rect, 30.0, [0.0, 0.0]));
        assert!(close(area(&poly), 0.5, 1e-5));
    }

    #[test]
    fn pad_position_is_part_of_the_outline() {
        let poly = pad_outline_mm(&pad(1.0, 1.0, PadShape::Rect, 45.0, [2.0, -3.0]));
        let c = poly.iter().fold(Vec2::ZERO, |a, q| a + *q) / poly.len() as f32;
        assert!(close(c.x, 2.0, 1e-4) && close(c.y, -3.0, 1e-4));
    }

    #[test]
    fn oval_pad_is_a_stadium_with_round_ends_on_the_long_axis() {
        // 2 x 1: straight sides of length 1 and two half circles of radius 0.5.
        let poly = pad_outline_mm(&pad(2.0, 1.0, PadShape::Slot, 0.0, [0.0, 0.0]));
        let (lo, hi) = bounds(&poly);
        assert!(close(lo.x, -1.0, 1e-4) && close(hi.x, 1.0, 1e-4));
        assert!(close(lo.y, -0.5, 1e-4) && close(hi.y, 0.5, 1e-4));
        let stadium = 1.0 + std::f32::consts::PI * 0.25;
        assert!(close(area(&poly), stadium, 0.01 * stadium), "area {}", area(&poly));
        // The ends are round: no point sits in the corner of the bounding box.
        assert!(!poly.iter().any(|q| q.x > 0.9 && q.y.abs() > 0.45));
    }

    #[test]
    fn oval_pad_taller_than_wide_runs_along_y() {
        let (lo, hi) = bounds(&pad_outline_mm(&pad(1.0, 2.0, PadShape::Slot, 0.0, [0.0, 0.0])));
        assert!(close(lo.y, -1.0, 1e-4) && close(hi.y, 1.0, 1e-4));
        assert!(close(lo.x, -0.5, 1e-4) && close(hi.x, 0.5, 1e-4));
    }

    #[test]
    fn rounded_rect_corners_have_the_radius() {
        // 2 x 2 with a 0.5 mm corner radius: each corner loses r^2 (1 - pi/4).
        let mut pd = pad(2.0, 2.0, PadShape::Rect, 0.0, [0.0, 0.0]);
        pd.corner_radius = Nm::from_mm(0.5);
        let poly = pad_outline_mm(&pd);
        let (lo, hi) = bounds(&poly);
        assert!(close(lo.x, -1.0, 1e-4) && close(hi.y, 1.0, 1e-4));
        assert!(!poly.iter().any(|q| q.x > 0.99 && q.y > 0.99));
        let want = 4.0 - 4.0 * (1.0 - std::f32::consts::PI / 4.0) * 0.25;
        assert!(close(area(&poly), want, 0.01 * want), "area {}", area(&poly));
    }

    #[test]
    fn rounded_rect_at_half_the_square_is_a_circle() {
        let mut pd = pad(1.0, 1.0, PadShape::Rect, 0.0, [0.0, 0.0]);
        pd.corner_radius = Nm::from_mm(1.0);
        let poly = pad_outline_mm(&pd);
        assert!(poly.iter().all(|q| close(q.length(), 0.5, 1e-4)));
    }

    #[test]
    fn a_rect_without_a_radius_is_the_rectangle() {
        let poly = pad_outline_mm(&pad(1.0, 0.5, PadShape::Rect, 0.0, [0.0, 0.0]));
        assert_eq!(poly.len(), 4);
        assert!(close(area(&poly), 0.5, 1e-5));
    }

    /// Screen points draw_pad paints for `pad` on footprint `f` (zoom 100 px/mm), and whether it painted a plain rectangle.
    fn painted_pad(f: &Footprint, pad: &PadDef, flip: bool) -> (Vec<Pos2>, bool) {
        let ctx = eframe::egui::Context::default();
        let out = ctx.run(eframe::egui::RawInput::default(), |ctx| {
            let p = ctx.layer_painter(eframe::egui::LayerId::background());
            let pv = PView {
                v: crate::sheet::View {
                    origin: pos2(0.0, 0.0),
                    zoom: 100.0,
                },
                flip,
                bw: 40.0,
            };
            draw_pad(&p, &pv, f, pad, Color32::RED, Color32::BLACK);
        });
        let mut pts = vec![];
        let mut rect = false;
        for cs in out.shapes {
            match cs.shape {
                Shape::Path(path) => pts.extend(path.points),
                Shape::Rect(r) => {
                    rect = true;
                    pts.extend([r.rect.left_top(), r.rect.right_top(), r.rect.right_bottom(), r.rect.left_bottom()]);
                }
                _ => {}
            }
        }
        (pts, rect)
    }

    #[test]
    fn a_rounded_rect_pad_is_painted_round_on_the_board_at_every_turn_and_side() {
        // The QFN pad 39 of the user's RP2350A: 0.8 x 0.2 mm, corner radius 0.05 mm, at (3.4, -0.4).
        for pad_rot in [0.0_f32, 90.0, 30.0, 180.0] {
            for fp_rot in [0.0_f32, 90.0, 180.0, 270.0, 45.0] {
                for bottom in [false, true] {
                    for flip in [false, true] {
                        let mut pd = pad(0.8, 0.2, PadShape::Rect, pad_rot, [3.4, -0.4]);
                        pd.corner_radius = Nm::from_mm(0.05);
                        let mut pcb = board_with_pad(pd.clone(), fp_rot);
                        pcb.footprints[0].bottom = bottom;
                        let f = &pcb.footprints[0];
                        let (pts, rect) = painted_pad(f, &pd, flip);
                        let case = format!("pad {pad_rot} fp {fp_rot} bottom {bottom} flip {flip}");
                        assert!(!rect, "a rounded pad is not a plain rectangle ({case})");
                        assert!(pts.len() > 8, "a rounded outline has arc points ({case})");
                        // The sharp corners of the pad, on screen: no painted point sits on any of them.
                        let pv = PView {
                            v: crate::sheet::View {
                                origin: pos2(0.0, 0.0),
                                zoom: 100.0,
                            },
                            flip,
                            bw: 40.0,
                        };
                        let (sin, cos) = pad_rot.to_radians().sin_cos();
                        for (sx, sy) in [(1.0_f32, 1.0_f32), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                            let q = vec2(sx * 0.4, sy * 0.1);
                            let local = vec2(3.4, -0.4) + vec2(q.x * cos - q.y * sin, q.x * sin + q.y * cos);
                            let corner = pv.s(fx(f, local));
                            let nearest = pts.iter().map(|p| p.distance(corner)).fold(f32::MAX, f32::min);
                            // The arc stays (sqrt 2 - 1) r = 0.0207 mm = 2.07 px off the corner.
                            assert!(nearest > 1.5, "a point at the square corner {corner:?}: {nearest} px ({case})");
                        }
                    }
                }
            }
        }
        // A sharp rectangle keeps its corners.
        let pd = pad(0.8, 0.2, PadShape::Rect, 0.0, [3.4, -0.4]);
        let pcb = board_with_pad(pd.clone(), 0.0);
        let (pts, _) = painted_pad(&pcb.footprints[0], &pd, false);
        let pv = PView {
            v: crate::sheet::View {
                origin: pos2(0.0, 0.0),
                zoom: 100.0,
            },
            flip: false,
            bw: 40.0,
        };
        let corner = pv.s(fx(&pcb.footprints[0], vec2(3.8, -0.3)));
        assert!(pts.iter().any(|p| p.distance(corner) < 0.01), "sharp corner kept");
    }
}

#[cfg(test)]
mod real_probe {}
