//! The editor side of `pcb_geom/fp_texts.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::text_style::{align2, colour_of, font_of, skew_of, TEXT_ANCHOR};
use super::PView;
use crate::lod;
use crate::model::resolve_anchor;
pub(crate) use crate::pcb_geom::fp_texts::*;
use crate::sheet::p2;
use eframe::egui::{self, Align, Align2, Color32, FontId, Painter, Pos2, Rect};

/// Paints `text` with its anchor point at `at` (screen), turned by `deg` in the sense the pads turn, with the glyphs
/// leaning by `skew`. An upright text is painted as the document texts are (`lod::text_skewed_ob`).
#[allow(clippy::too_many_arguments)]
pub fn paint_turned(p: &Painter, at: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, deg: f32, skew: f32) -> Rect {
    if deg.rem_euclid(360.0) == 0.0 {
        return lod::text_skewed_ob(p, at, anchor, text, font, color, skew);
    }
    let (g, scale) = lod::layout_ob(p, text, &font, color, f32::INFINITY);
    let size = g.size() * scale;
    // The anchor is a fraction of the box; the box turns about its top-left corner, so that corner is moved to keep
    // the anchor point at `at`.
    let frac = |a: Align| match a {
        Align::Min => 0.0,
        Align::Center => 0.5,
        Align::Max => 1.0,
    };
    let (sn, cs) = deg.to_radians().sin_cos();
    let local = egui::vec2(frac(anchor.0[0]) * size.x, frac(anchor.0[1]) * size.y);
    let top_left = at - egui::vec2(local.x * cs - local.y * sn, local.x * sn + local.y * cs);
    lod::paint_skewed(p, top_left, &g, scale, deg.to_radians(), skew);
    Rect::from_min_size(top_left, size)
}

/// Draws one footprint text of the board in `pv` (2D and 3D views), in `col` unless its style sets a colour.
pub(super) fn draw(p: &Painter, pv: &PView, t: &BoardText, col: Color32) {
    let px = t.height as f32 * pv.z();
    if px < 4.0 {
        return;
    }
    let style = t.style.as_ref();
    let at = pv.s(p2([t.at[0] as f32, t.at[1] as f32]));
    paint_turned(
        p,
        at,
        align2(resolve_anchor(style, TEXT_ANCHOR)),
        &t.text,
        font_of(style, px),
        colour_of(style, col),
        t.rot_deg,
        skew_of(style),
    );
}
