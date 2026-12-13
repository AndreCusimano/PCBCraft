//! 3D-style board drawing.

use super::draw2d::{draw_overlay, draw_pad, draw_text, draw_track, rot_rect_poly, O_BODY};
use super::geom::{fx, pcb_bbox, vec_mm};
use super::{PView, PcbSel, PcbState};
use crate::model::*;
use crate::sheet::p2;
use crate::units::{pt_mm, Nm};
use crate::view3d::{gl, SharedScene, ORBIT_DEG_PER_PX};
use eframe::egui::{vec2, Align2, Color32, FontId, Painter, PointerButton, Rect, Response, Shape, Stroke, StrokeKind};

/// Fits the GL 3D camera to the board (the whole assembly) and marks it as fitted.
pub(super) fn fit_camera(st: &mut PcbState, scene: &SharedScene) {
    if let Ok(s) = scene.lock() {
        if let Some((lo, hi)) = s.board.bounds() {
            st.cam3d.fit_bounds(lo, hi);
        }
    }
    st.cam_inited = true;
}

/// Mouse in the GL 3D view: a left drag orbits, a click selects the component whose body is under
/// the pointer. Pan (right / middle drag) and zoom (wheel) are handled by the editor.
pub(super) fn gl_input(st: &mut PcbState, pcb: &Pcb, resp: &Response, scene: &SharedScene) {
    if resp.dragged_by(PointerButton::Primary) {
        let d = resp.drag_delta();
        // Dragging right turns the board to the right (the eye moves the other way).
        st.cam3d.orbit(-d.x * ORBIT_DEG_PER_PX, d.y * ORBIT_DEG_PER_PX);
    }
    if resp.clicked() {
        let r = st.last_rect;
        let hit = resp.interact_pointer_pos().and_then(|p| {
            let x = (p.x - r.min.x) / r.width();
            let y = (p.y - r.min.y) / r.height();
            scene.lock().ok()?.pick_at(&st.cam3d, r.width() / r.height(), x, y)
        });
        st.sel = match hit.and_then(|d| pcb.footprints.iter().position(|f| f.designator == d)) {
            Some(i) => PcbSel::Fp(i),
            None => PcbSel::None,
        };
    }
}

/// Paints the GL 3D view into `rect`; the selected component is drawn highlighted.
pub(super) fn gl_paint(p: &Painter, rect: Rect, pcb: &Pcb, st: &PcbState, scene: &SharedScene) {
    let hl = match st.sel {
        PcbSel::Fp(i) => pcb.footprints.get(i).map(|f| f.designator.clone()),
        _ => None,
    };
    if let Ok(mut s) = scene.lock() {
        s.highlight = hl;
    }
    p.add(gl::shape(scene, rect, st.cam3d.clone()));
}

pub(super) fn draw_3d(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, rect: Rect) {
    let bg = Color32::from_rgb(0xf6, 0xf6, 0xf6);
    p.rect_filled(rect, 0.0, bg);
    if let Some(poly) = &pcb.outline {
        super::outline::draw_board_face(p, pv, poly);
    } else {
        let board = pcb_bbox(pcb);
        let r = Rect::from_two_pos(pv.s(board.min), pv.s(board.max));
        let cr = pcb.corner.mm() * pv.z();
        p.rect_filled(r.translate(vec2(4.0, 5.0)), cr, Color32::from_black_alpha(45));
        p.rect_filled(r, cr, Color32::from_rgb(0x1c, 0x5a, 0x2a));
        p.rect_stroke(r, cr, Stroke::new(1.0_f32, Color32::from_rgb(0x12, 0x40, 0x1c)), StrokeKind::Inside);
    }
    let side = if st.flip { Layer::Bottom } else { Layer::Top };
    let on_side = |f: &Footprint| f.bottom == st.flip;
    let gold = Color32::from_rgb(0xd8, 0xb0, 0x4a);
    let silk = Color32::from_rgb(0xf4, 0xf4, 0xec);
    let hole = Color32::from_rgb(0x26, 0x26, 0x26);
    // Pours first: their holes must not cover the tracks drawn after them.
    super::obj_pour::draw_3d(p, pv, pcb, side);
    for t in pcb.tracks.iter().filter(|t| t.layer == side) {
        draw_track(p, pv, t, Color32::from_rgb(0x2c, 0x78, 0x38));
    }
    super::obj_copper::draw_3d(p, pv, pcb, side);
    for v in &pcb.vias {
        let c = pv.s(p2(pt_mm(v.pos)));
        p.circle_filled(c, v.dia.mm() / 2.0 * pv.z(), Color32::from_rgb(0x2c, 0x78, 0x38));
        p.circle_filled(c, v.hole.mm() / 2.0 * pv.z(), hole);
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            if pad.hole > Nm::ZERO || on_side(f) {
                draw_pad(p, pv, f, pad, gold, hole);
            }
        }
        for (c, d) in &def.npth {
            p.circle_filled(pv.s(fx(f, vec_mm(*c))), d.mm() / 2.0 * pv.z(), bg);
        }
    }
    let overlay = if st.flip { Layer::BottomOverlay } else { Layer::TopOverlay };
    for f in pcb.footprints.iter().filter(|f| on_side(f)) {
        let Some(def) = pcb.def_of(f) else { continue };
        draw_overlay(p, pv, f, def, silk, f.designator_shown(def));
    }
    for t in pcb.texts.iter().filter(|t| t.layer == overlay) {
        draw_text(p, pv, t, silk, &pcb.param_scope);
    }
    for bt in super::fp_texts::on_layer(pcb, overlay) {
        super::fp_texts::draw(p, pv, &bt, silk);
    }
    // component bodies
    let body_alpha = 1.0 - st.obj_alpha[O_BODY].clamp(0.0, 0.95);
    for f in pcb
        .footprints
        .iter()
        .filter(|f| on_side(f) && st.obj_vis[O_BODY] && crate::mesh3d::build::body_shown(f.bottom, st.body_vis))
    {
        let Some(def) = pcb.def_of(f) else { continue };
        for b in &def.bodies {
            let c = vec_mm(b.offset);
            let h = vec_mm(b.size) / 2.0;
            let col = Color32::from_rgba_unmultiplied(b.color[0], b.color[1], b.color[2], b.alpha).gamma_multiply(body_alpha);
            match &b.kind {
                BodyKind::Box => {
                    p.add(Shape::convex_polygon(rot_rect_poly(pv, f, c - h, c + h), col, Stroke::NONE));
                }
                BodyKind::Cylinder | BodyKind::Sphere => {
                    p.circle_filled(pv.s(fx(f, c)), h.x * pv.z(), col);
                }
                BodyKind::Extruded(outline) => {
                    let poly = outline.iter().map(|q| pv.s(fx(f, c + vec_mm(*q)))).collect();
                    p.add(Shape::convex_polygon(poly, col, Stroke::NONE));
                }
            }
        }
        // Parts whose definition hides the designator in the overlay show it on the body instead (not one the
        // Properties eye hid).
        let px = 1.6 * pv.z();
        if !f.designator_shown(def) && f.show_designator.is_none() && px >= 5.0 {
            p.text(
                pv.s(fx(f, vec2(0.0, 4.0))),
                Align2::CENTER_CENTER,
                &f.designator,
                FontId::proportional(px),
                silk,
            );
        }
    }
}
