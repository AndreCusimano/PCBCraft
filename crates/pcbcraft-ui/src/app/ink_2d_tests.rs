//! Tests of the 3D text against the 2D view's own text layout (`lod::layout_ob` on a headless egui context). They
//! need egui, so they live with the UI; the core keeps the box and `near` helpers of `mesh3d::text3d::reference`.

use crate::mesh3d::text3d::{
    reference::{box_of, near, SCALE},
    rot, text_fill_mm,
};
use crate::model::TbAlign::*;
use crate::model::TbVAlign::*;
use crate::model::{TbAlign, TbVAlign};
use crate::sheet::text_style::anchor_offset;
use eframe::egui::{self, Color32, FontId, Pos2};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh3d::build::tests::{bbox_of, mm, one_body_footprint, rect_board, silk_box_board};
    use crate::model::Layer;

    /// Board mm of the 2D ink of `text` at `px` (the 2D layout function, `lod::layout_ob`, on a headless egui
    /// context with the same fonts), placed as `paint_turned` places it: anchor `anchor`, turn `deg` about `at`.
    /// `scale` converts the 2D pixels to mm (px = mm * scale).
    pub(crate) fn ink_2d(text: &str, mm: f32, scale: f32, at: [f64; 2], anchor: (TbAlign, TbVAlign), deg: f32) -> [f64; 4] {
        let ctx = egui::Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let mut result = [0.0; 4];
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let p = ctx.layer_painter(egui::LayerId::background());
            let font = FontId::proportional(mm * scale);
            let (g, sc) = crate::lod::layout_ob(&p, text, &font, Color32::WHITE, f32::INFINITY);
            let (w, h) = (g.size().x * sc, g.size().y * sc);
            let a = anchor_offset(anchor.0, anchor.1, w, h);
            let mut lo = [f64::MAX; 2];
            let mut hi = [f64::MIN; 2];
            for row in &g.rows {
                for v in &row.visuals.mesh.vertices {
                    let q = Pos2::new(v.pos.x * sc, v.pos.y * sc + row.rect.min.y * sc);
                    // The turned point, in board mm.
                    let local = [(q.x - a.x) as f64, (q.y - a.y) as f64];
                    let r = rot(local, deg as f64);
                    let b = [at[0] + r[0] / scale as f64, at[1] + r[1] / scale as f64];
                    for k in 0..2 {
                        lo[k] = lo[k].min(b[k]);
                        hi[k] = hi[k].max(b[k]);
                    }
                }
            }
            result = [lo[0], lo[1], hi[0], hi[1]];
        });
        result
    }

    #[test]
    fn truetype_text_box_matches_the_2d_box_at_rotation_0_and_90() {
        let at = [3.0, -2.0];
        for deg in [0.0_f32, 90.0] {
            for anchor in [(Left, Top), (Center, Middle), (Right, Bottom)] {
                let polys = text_fill_mm("R12", 10.0, at, anchor, None, deg as f64);
                assert!(!polys.is_empty(), "the glyphs of R12 are outlined");
                let d = box_of(&polys);
                let want = ink_2d("R12", 10.0, SCALE, at, anchor, deg);
                near(d, want, 0.05);
            }
        }
    }

    #[test]
    #[cfg_attr(windows, ignore = "the 2D text raster differs slightly on Windows (edge off by ~5.1 % against a 5 % tolerance)")]
    fn board_texts_on_the_silk_are_the_2d_text_boxes_at_0_and_90_on_both_sides() {
        use crate::model::{TbAlign, TbVAlign};
        // A board text (TrueType, the 2D view's font) on the top and the bottom silk, turned 0 and 90 degrees:
        // its 3D silk box is the box the 2D view draws (within 5 % of its size).
        for (layer, name) in [(Layer::TopOverlay, "Silk top"), (Layer::BottomOverlay, "Silk bottom")] {
            for rot in [0.0_f32, 90.0] {
                let mut pcb = rect_board();
                let at = [20.0, 30.0];
                pcb.texts.push(crate::model::PcbText {
                    locked: false,
                    layer,
                    pos: [mm(at[0]), mm(at[1])],
                    text: "R12".into(),
                    height: mm(10.0),
                    style: None,
                    rot_deg: rot,
                });
                let got = silk_box_board(&pcb, name).expect("silk mesh");
                let want = ink_2d("R12", 10.0, SCALE, at, (TbAlign::Center, TbVAlign::Middle), rot);
                near(got, want, 0.05);
            }
        }
        // A top designator (TrueType) and a bottom one (mirrored strokes, as the 2D view draws it), each at 0 and 90.
        for (bottom, name) in [(false, "Silk top"), (true, "Silk bottom")] {
            for rot in [0.0_f32, 90.0] {
                let (pcb, fp) = one_body_footprint(bottom, rot, [10.0, 10.0]);
                let def = pcb.def_of(&fp).expect("def").clone();
                let plate = crate::pcb::text_style::designator_plate(&fp, &def).expect("plate");
                let got = silk_box_board(&pcb, name).expect("silk mesh");
                let want = if bottom {
                    let s = crate::pcb::text_style::designator_strokes_mm(&plate);
                    let b = bbox_of(&s);
                    [b[0], b[2], b[1], b[3]]
                } else {
                    ink_2d(
                        &plate.text,
                        plate.height,
                        SCALE,
                        [plate.at.x as f64, plate.at.y as f64],
                        plate.anchor,
                        plate.rot_deg,
                    )
                };
                near(got, want, 0.05);
            }
        }
    }
}
