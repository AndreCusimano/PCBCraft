//! The footprint drawing shared by the Footprints canvas and the footprint previews (the thumbnails): pads, holes,
//! graphics and texts painted the way the board's 2D canvas paints them, through one view from footprint millimetres
//! to screen points. The canvas adds its grid, origin, 3D outlines and tools; a preview fits the footprint into its box.
//! The colours are the board's layer colours (`default_color`), so both look the same at any scale.

use super::default_color;
use super::fp_preview::{hole_outline, pad_outline, PAD_HOLE_COLOR};
use super::fp_texts::paint_turned;
use super::text_style::{align2, colour_of, font_of, skew_of};
use crate::model::{expand_placeholders, primitive_graphics, resolve_anchor, FootprintDef, FpGraphic, FpText, Layer, PadDef, PadLayers, TbAlign, TbVAlign};
use crate::units::{Nm, Pt};
use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Shape, Stroke};

/// Colour of the drilled holes of non-plated holes (the canvas' colour for them).
pub const NPTH_HOLE: Color32 = Color32::from_rgb(0x00, 0x5a, 0x5a);

/// A part of a footprint that the painting can mark as selected, by its index in the definition's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Pad(usize),
    Npth(usize),
    Graphic(usize),
    Text(usize),
}

/// The view of a footprint: where footprint (0, 0) is on the screen and the scale in points per millimetre.
#[derive(Clone, Copy)]
pub struct FpView {
    pub origin: Pos2,
    pub zoom: f32,
}

impl FpView {
    pub fn screen(self, mm: [f64; 2]) -> Pos2 {
        self.origin + vec2(mm[0] as f32 * self.zoom, mm[1] as f32 * self.zoom)
    }

    pub fn screen_pt(self, p: Pt) -> Pos2 {
        self.screen(pt_mm(p))
    }

    pub fn mm(self, p: Pos2) -> [f64; 2] {
        let v = (p - self.origin) / self.zoom;
        [v.x as f64, v.y as f64]
    }

    pub fn pt(self, p: Pos2) -> Pt {
        let m = self.mm(p);
        [Nm::from_mm(m[0]), Nm::from_mm(m[1])]
    }
}

/// Millimetres of a length in nanometres.
fn mm(v: Nm) -> f64 {
    v.mm64()
}

/// A point in millimetres.
fn pt_mm(p: Pt) -> [f64; 2] {
    [mm(p[0]), mm(p[1])]
}

/// Whether the layer of a pad is hidden in the layer bar. A pad is on the top or bottom copper; a through-hole pad is
/// on all of them and stays shown.
pub fn pad_hidden(p: &PadDef, hidden: &[Layer]) -> bool {
    match p.layers {
        PadLayers::Top => hidden.contains(&Layer::Top),
        PadLayers::Bottom => hidden.contains(&Layer::Bottom),
        PadLayers::Through => false,
    }
}

/// Estimated width of a character, in text heights (the same estimate as the board's text boxes).
const CHAR_W: f64 = 0.62;

/// The box of a footprint text in millimetres (y down, as the canvas draws it): its anchor point and the box
/// hanging from it by the anchor, with the estimated width of the text.
pub fn text_box(t: &FpText) -> ([f64; 2], [f64; 2]) {
    let h = mm(t.height);
    let w = t.text.chars().count() as f64 * h * CHAR_W;
    let hh = h * 1.2;
    let at = pt_mm(t.pos);
    let (ha, va) = t.style.as_ref().map_or((TbAlign::Center, TbVAlign::Middle), |s| (s.align, s.valign));
    let x0 = at[0]
        - match ha {
            TbAlign::Left => 0.0,
            TbAlign::Center => w / 2.0,
            TbAlign::Right => w,
        };
    let y0 = at[1]
        - match va {
            TbVAlign::Top => 0.0,
            TbVAlign::Middle => hh / 2.0,
            TbVAlign::Bottom => hh,
        };
    ([x0, y0], [x0 + w, y0 + hh])
}

/// The corners (footprint millimetres, y down, in order around the box) and the anchor point of a footprint text as
/// it is drawn: the `text_box` turned `rot_deg` about the anchor, as `paint_turned` turns it. For an upright text the
/// corners are the `text_box` corners.
pub fn text_corners(t: &FpText) -> ([[f64; 2]; 4], [f64; 2]) {
    let (mn, mx) = text_box(t);
    let at = pt_mm(t.pos);
    let (sn, cs) = (t.rot_deg as f64).to_radians().sin_cos();
    let corners = [[mn[0], mn[1]], [mx[0], mn[1]], [mx[0], mx[1]], [mn[0], mx[1]]].map(|c| {
        let (dx, dy) = (c[0] - at[0], c[1] - at[1]);
        [at[0] + dx * cs - dy * sn, at[1] + dx * sn + dy * cs]
    });
    (corners, at)
}

/// Box of the footprint in millimetres: its pads (outlines), holes, graphics and texts. None when it is empty.
pub fn view_bounds(def: &FootprintDef) -> Option<([f64; 2], [f64; 2])> {
    let mut pts: Vec<[f64; 2]> = vec![];
    for p in &def.pads {
        pts.extend(pad_outline(p).iter().map(|v| [v.x as f64, v.y as f64]));
    }
    for (c, d) in &def.npth {
        let (cm, r) = (pt_mm(*c), mm(*d) / 2.0);
        pts.extend([[cm[0] - r, cm[1] - r], [cm[0] + r, cm[1] + r]]);
    }
    for g in &primitive_graphics(&def.graphics) {
        match g {
            FpGraphic::Rect { .. } => {}
            FpGraphic::Line { a, b, .. } => pts.extend([pt_mm(*a), pt_mm(*b)]),
            FpGraphic::Circle { c, r, .. } | FpGraphic::Arc { c, r, .. } => {
                let (cm, rr) = (pt_mm(*c), mm(*r));
                pts.extend([[cm[0] - rr, cm[1] - rr], [cm[0] + rr, cm[1] + rr]]);
            }
        }
    }
    for t in &def.texts {
        let (lo, hi) = text_box(t);
        pts.extend([lo, hi]);
    }
    let first = *pts.first()?;
    let (mut mn, mut mx) = (first, first);
    for p in pts {
        mn = [mn[0].min(p[0]), mn[1].min(p[1])];
        mx = [mx[0].max(p[0]), mx[1].max(p[1])];
    }
    Some((mn, mx))
}

/// The colour of a pad: the bottom copper colour for a pad on the bottom side, else the top copper colour.
fn pad_colour(pad: &PadDef) -> Color32 {
    if pad.layers == PadLayers::Bottom {
        default_color(Layer::Bottom)
    } else {
        default_color(Layer::Top)
    }
}

/// Draws a pad: its copper outline, the hole, the number, and a white edge when selected (a ghost is drawn faded).
pub fn paint_pad(p: &Painter, v: FpView, pad: &PadDef, sel: bool, ghost: bool) {
    let mut col = pad_colour(pad);
    if ghost {
        col = col.gamma_multiply(0.45);
    }
    let outline: Vec<Pos2> = pad_outline(pad).into_iter().map(|q| v.screen([q.x as f64, q.y as f64])).collect();
    if outline.len() >= 3 {
        let edge = if sel {
            Stroke::new(1.5_f32, super::selection::SEL_LIGHT)
        } else {
            Stroke::NONE
        };
        p.add(Shape::convex_polygon(outline, col, edge));
    }
    if pad.hole.0 > 0 {
        let hole_col = if ghost { PAD_HOLE_COLOR.gamma_multiply(0.45) } else { PAD_HOLE_COLOR };
        let hole: Vec<Pos2> = hole_outline(pad).into_iter().map(|q| v.screen([q.x as f64, q.y as f64])).collect();
        p.add(Shape::convex_polygon(hole, hole_col, Stroke::NONE));
    }
    if !ghost && !pad.number.is_empty() && v.zoom * mm(Nm(pad.size[0].0.min(pad.size[1].0))) as f32 > 9.0 {
        p.text(
            v.screen_pt(pad.pos),
            Align2::CENTER_CENTER,
            &pad.number,
            FontId::proportional(10.0),
            Color32::BLACK,
        );
    }
}

/// Draws a text of the footprint at its anchor, turned, with the placeholders as the canvas shows them; a selected
/// one in white.
pub fn paint_text(p: &Painter, v: FpView, t: &FpText, sel: bool) {
    let px = mm(t.height) as f32 * v.zoom;
    if px < 1.0 {
        return;
    }
    let col = if sel { super::selection::SEL_LIGHT } else { default_color(t.layer) };
    let style = t.style.as_ref();
    let text = expand_placeholders(&t.text, "R?", "");
    paint_turned(
        p,
        v.screen_pt(t.pos),
        align2(resolve_anchor(style, (TbAlign::Center, TbVAlign::Middle))),
        &text,
        font_of(style, px),
        colour_of(style, col),
        t.rot_deg,
        skew_of(style),
    );
}

/// A circle drawn with its radius on the centre line of a stroke `width` (points): the ring runs from `r - w/2` to
/// `r + w/2`. Egui's circle stroke lies OUTSIDE its radius (from `radius` to `radius + width`), so the stroke is
/// drawn at `r - w/2`. When `r <= w/2` the ring has no hole left and a filled disc of `r + w/2` is drawn.
pub fn circle_ring(p: &Painter, centre: Pos2, r: f32, width: f32, col: Color32) {
    match ring_geometry(r, width) {
        (rad, true) => {
            p.circle_filled(centre, rad, col);
        }
        (rad, false) => {
            p.circle_stroke(centre, rad, Stroke::new(width, col));
        }
    }
}

/// What `circle_ring` draws for radius `r` and stroke `width` (same units): the radius to paint at, and whether it is
/// a filled disc (`true`) or a stroke of `width` at that radius (`false`).
pub fn ring_geometry(r: f32, width: f32) -> (f32, bool) {
    let half = width / 2.0;
    if r <= half {
        (r + half, true)
    } else {
        (r - half, false)
    }
}

/// Draws a line, circle, arc or rectangle in its layer colour; a selected one in white. Lines and arcs have round
/// ends and joins (`ui_kit::thick_polyline` / `thick_arc`), and the sides of a rectangle meet in rounded corners.
pub fn paint_graphic(p: &Painter, v: FpView, g: &FpGraphic, sel: bool) {
    let (layer, width) = match g {
        FpGraphic::Line { layer, width, .. }
        | FpGraphic::Circle { layer, width, .. }
        | FpGraphic::Arc { layer, width, .. }
        | FpGraphic::Rect { layer, width, .. } => (*layer, *width),
    };
    let col = if sel { super::selection::SEL_LIGHT } else { default_color(layer) };
    let w_px = (mm(width) as f32 * v.zoom).max(1.0);
    match g {
        FpGraphic::Rect { .. } => {
            for side in g.primitives() {
                paint_graphic(p, v, &side, sel);
            }
        }
        FpGraphic::Line { a, b, .. } => {
            let ends = [v.screen_pt(*a), v.screen_pt(*b)];
            crate::ui_kit::thick_polyline(p, &ends, w_px, col);
        }
        FpGraphic::Circle { c: cc, r, .. } => {
            circle_ring(p, v.screen_pt(*cc), mm(*r) as f32 * v.zoom, w_px, col);
        }
        FpGraphic::Arc {
            c: cc, r, start_deg, end_deg, ..
        } => {
            // `v.screen` is a plain scale and offset (no mirroring), so the angles keep their sense on screen.
            let rr = mm(*r) as f32 * v.zoom;
            crate::ui_kit::thick_arc(p, v.screen(pt_mm(*cc)), rr, start_deg.to_radians(), end_deg.to_radians(), w_px, col);
        }
    }
}

/// Paints footprint `def` in the view `v` the way the board canvas paints it: pads, then non-plated holes, graphics
/// and texts, each in the order of its list, leaving out the objects on the `hidden` layers. The parts that
/// `selected` names are drawn in white. Nothing else (grid, origin, 3D outlines, tools) is drawn here.
pub fn paint_footprint_view(p: &Painter, v: FpView, def: &FootprintDef, hidden: &[Layer], selected: &dyn Fn(Part) -> bool) {
    for (i, pad) in def.pads.iter().enumerate() {
        if !pad_hidden(pad, hidden) {
            paint_pad(p, v, pad, selected(Part::Pad(i)), false);
        }
    }
    for (i, (at, d)) in def.npth.iter().enumerate() {
        let r = mm(*d) as f32 / 2.0 * v.zoom;
        let sel = selected(Part::Npth(i));
        p.circle_filled(v.screen_pt(*at), r, NPTH_HOLE);
        if sel {
            p.circle_stroke(v.screen_pt(*at), r, Stroke::new(1.5_f32, super::selection::SEL_LIGHT));
        }
    }
    for (i, g) in def.graphics.iter().enumerate() {
        if !hidden.contains(&g.layer()) {
            paint_graphic(p, v, g, selected(Part::Graphic(i)));
        }
    }
    for (i, t) in def.texts.iter().enumerate() {
        if !hidden.contains(&t.layer) {
            paint_text(p, v, t, selected(Part::Text(i)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn view_maps_millimetres_to_screen_and_back() {
        let v = FpView {
            origin: pos2(100.0, 50.0),
            zoom: 10.0,
        };
        let s = v.screen([2.0, -3.0]);
        assert_eq!(s, pos2(120.0, 20.0));
        let m = v.mm(s);
        assert!((m[0] - 2.0).abs() < 1e-9 && (m[1] + 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_circle_radius_is_the_centre_line_of_its_stroke() {
        // Width 1 mm, radius 2 mm: the drawn ring is 1.5 .. 2.5 mm, so the stroke sits at 1.5 mm.
        assert_eq!(ring_geometry(2.0, 1.0), (1.5, false));
        // Width 1 mm, radius 0.5 mm: a solid dot of radius 1 mm (no hole).
        assert_eq!(ring_geometry(0.5, 1.0), (1.0, true));
        // Exactly half the width: still a dot, radius = the width.
        assert_eq!(ring_geometry(0.5, 1.0).0, 1.0);
    }

    #[test]
    fn a_turned_footprint_text_selection_turns_its_box_about_the_anchor() {
        let t = FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(5.0), Nm::from_mm(2.0)],
            text: "AB".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 90.0,
            style: None,
        };
        let (corners, at) = text_corners(&t);
        assert_eq!(at, [5.0, 2.0]);
        // Upright, the corners are the text box; a quarter turn (y down) maps (dx, dy) to (-dy, dx) about the anchor.
        let upright = FpText { rot_deg: 0.0, ..t.clone() };
        let (up, _) = text_corners(&upright);
        let (mn, mx) = text_box(&upright);
        assert_eq!(up[0], mn);
        assert_eq!(up[2], mx);
        for (c, u) in corners.iter().zip(up) {
            let (dx, dy) = (u[0] - at[0], u[1] - at[1]);
            assert!((c[0] - (at[0] - dy)).abs() < 1e-9 && (c[1] - (at[1] + dx)).abs() < 1e-9, "{c:?} from {u:?}");
        }
    }

    #[test]
    fn bounds_include_texts_and_courtyard_rectangles() {
        let mut def = FootprintDef::default();
        def.graphics.push(FpGraphic::Rect {
            layer: Layer::CourtyardTop,
            a: [Nm::from_mm(-1.0), Nm::from_mm(-1.0)],
            b: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            width: Nm::from_mm(0.1),
            r: Nm::ZERO,
        });
        let (mn, mx) = view_bounds(&def).expect("the courtyard gives bounds");
        assert!((mn[0] + 1.0).abs() < 1e-6 && (mx[1] - 1.0).abs() < 1e-6);
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::from_mm(5.0), Nm::ZERO],
            text: "R".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        let (_, mx) = view_bounds(&def).expect("bounds with a text");
        assert!(mx[0] > 5.0, "the text box reaches past its anchor: {mx:?}");
    }
}
