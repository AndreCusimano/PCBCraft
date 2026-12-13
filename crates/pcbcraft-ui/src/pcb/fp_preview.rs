//! Footprint preview for the library documents, the Components panel and the component editor: the footprint drawn
//! exactly as the Footprints canvas draws it (`fp_paint::paint_footprint_view`), fitted into a box. The thumbnail is
//! a scaled canvas: the same colours, the same pad shapes and holes, the same stroke widths relative to the footprint.

use super::draw2d::{pad_outline_mm, PAD_HOLE};
use super::fp_paint::{paint_footprint_view, view_bounds, FpView, Part};
use super::geom::vec_mm;
use crate::model::{FootprintDef, PadDef};
use crate::sheet::preview::{fit_box, PREVIEW_MARGIN};
use eframe::egui::{Align2, Color32, FontId, Painter, Rect, Vec2};

/// Drilled-hole colour of the board canvas, for the footprint canvas.
pub const PAD_HOLE_COLOR: Color32 = PAD_HOLE;

/// Outline of a pad in footprint millimetres (position and rotation included), as the board draws it.
pub fn pad_outline(pad: &PadDef) -> Vec<Vec2> {
    pad_outline_mm(pad)
}

/// Outline of the drilled hole of a pad in footprint millimetres: a circle of `hole`, or for a slot (`slot` longer
/// than `hole`) the two half circles joined by straight sides, along the pad's x axis turned by its hole turn.
pub fn hole_outline(pad: &PadDef) -> Vec<Vec2> {
    let r = pad.hole.mm() / 2.0;
    let centre = vec_mm(pad.pos);
    let half = ((pad.slot.mm() - pad.hole.mm()) / 2.0).max(0.0);
    let (sin, cos) = (pad.rot_deg + pad.hole_rot_deg).to_radians().sin_cos();
    let turn = |q: Vec2| centre + Vec2::new(q.x * cos - q.y * sin, q.x * sin + q.y * cos);
    const STEPS: usize = 12;
    let mut out = Vec::with_capacity(2 * (STEPS + 1));
    for (cx, a0) in [(half, -90.0f32), (-half, 90.0)] {
        for k in 0..=STEPS {
            let a = (a0 + 180.0 * k as f32 / STEPS as f32).to_radians();
            out.push(turn(Vec2::new(cx + r * a.cos(), r * a.sin())));
        }
    }
    out
}

/// Paints footprint `def` in `r` as the Footprints canvas shows it: the canvas' ground, every layer in its colour, the
/// pads, holes, graphics, courtyard and texts, fitted into `r` with the preview margin.
pub fn paint_footprint(p: &Painter, r: Rect, def: &FootprintDef) {
    p.rect_filled(r, 0.0, Color32::BLACK);
    // The bounds are in nanometres; the view works in millimetres.
    let Some((mn, mx)) = view_bounds(def) else {
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            "Empty footprint",
            FontId::proportional(12.0),
            Color32::from_gray(0x9a),
        );
        return;
    };
    let to_mm = |v: [f64; 2]| [v[0] as f32, v[1] as f32];
    let v = fit_box(to_mm(mn), to_mm(mx), r, PREVIEW_MARGIN);
    let view = FpView {
        origin: v.origin,
        zoom: v.zoom,
    };
    paint_footprint_view(p, view, def, &[], &|_: Part| false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn usbc_shield_slot_outline_is_the_stadium_of_the_slot() {
        // ConnUSB-C_16p shield pad: a 0.6 mm hole in a 1.7 mm slot, pad turned 90 degrees, so the slot runs along y.
        let def: FootprintDef = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../pcbcraft-core/tests/fixtures/usbc_16p_footprint.json"
        )))
        .unwrap();
        let pad = def.pads.iter().find(|p| p.number == "SH" && p.pos[0].mm() < 0.0).unwrap();
        let pts = hole_outline(pad);
        let (lo, hi) = pts
            .iter()
            .fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
        assert!((lo.x + 4.62).abs() < 1e-3 && (hi.x + 4.02).abs() < 1e-3, "x {lo:?} {hi:?}");
        assert!((lo.y + 0.85).abs() < 1e-3 && (hi.y - 0.85).abs() < 1e-3, "y {lo:?} {hi:?}");
        // The same slot without a turn lies along x.
        let mut flat = pad.clone();
        flat.rot_deg = 0.0;
        let (lo, hi) = hole_outline(&flat)
            .iter()
            .fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
        assert!((lo.x + 5.17).abs() < 1e-3 && (hi.x + 3.47).abs() < 1e-3, "flat x {lo:?} {hi:?}");
        assert!((lo.y + 0.3).abs() < 1e-3 && (hi.y - 0.3).abs() < 1e-3, "flat y {lo:?} {hi:?}");
    }

    #[test]
    fn thumbnail_view_maps_like_the_fitted_box() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(200.0, 100.0));
        let v = fit_box([-1.0, -1.0], [1.0, 1.0], r, PREVIEW_MARGIN);
        let view = FpView {
            origin: v.origin,
            zoom: v.zoom,
        };
        // the box centre lands on the rectangle's centre
        assert!((view.screen([0.0, 0.0]) - r.center()).length() < 1e-3);
    }
}
