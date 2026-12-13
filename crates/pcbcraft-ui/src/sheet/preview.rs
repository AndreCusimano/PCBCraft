//! Symbol preview for the library documents, the Components panel and the component editor: the symbol drawn
//! as a placed part looks on the schematic sheet (`draw::draw_symbol` with the sheet's own colours), fitted into
//! a box with its proportions kept.

use super::draw::{draw_symbol, Ink, SchColors};
use super::View;
use crate::model::{PowerStyle, Sheet, SymbolDef};
use eframe::egui::{pos2, Painter, Rect};

/// Screen pixels kept free around a symbol inside its preview box.
pub const PREVIEW_MARGIN: f32 = 10.0;

/// The view (zoom and origin) that fits the box `mn`..`mx` (symbol units) centred in `r`, with `margin` px free on
/// every side. The zoom is the same on both axes, so the symbol keeps its proportions.
pub fn fit_box(mn: [f32; 2], mx: [f32; 2], r: Rect, margin: f32) -> View {
    let w = (mx[0] - mn[0]).max(1e-3);
    let h = (mx[1] - mn[1]).max(1e-3);
    let inner = r.shrink(margin);
    let zoom = (inner.width() / w).min(inner.height() / h).max(1e-3);
    let c = pos2((mn[0] + mx[0]) / 2.0, (mn[1] + mx[1]) / 2.0);
    View {
        origin: r.center() - c.to_vec2() * zoom,
        zoom,
    }
}

/// Paints symbol `def` in `r` the way a part of it is drawn on the sheet: on the paper colour, the body in the
/// body colours, the pins with their numbers and names. A power symbol uses the power colours, as `draw_part`.
pub fn paint_symbol(p: &Painter, r: Rect, def: &SymbolDef) {
    paint_symbol_part(p, r, def, 0, 0);
}

/// `paint_symbol` for one part of alternative `alt` of a multi-part symbol: only that part's pins and graphics are
/// drawn. The box is the whole alternative's, so the parts line up with each other.
pub fn paint_symbol_part(p: &Painter, r: Rect, def: &SymbolDef, alt: u8, part: u8) {
    let owned = def.view(alt, part);
    let def: &SymbolDef = &owned;
    let c = SchColors::new(&Sheet::default());
    p.rect_filled(r, 0.0, c.paper);
    let rail = matches!(def.power, Some(PowerStyle::Ground | PowerStyle::Power));
    let ink = if rail {
        Ink {
            line: c.power,
            fill: c.body_fill,
            pin: c.power,
            text: c.power,
        }
    } else {
        Ink {
            line: c.body_line,
            fill: c.body_fill,
            pin: c.pin,
            text: c.val,
        }
    };
    let v = fit_box(def.bbox[0], def.bbox[1], r, PREVIEW_MARGIN);
    draw_symbol(p, &v, def, pos2(0.0, 0.0), 0, &ink, &def.default_value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    #[test]
    fn the_box_lands_inside_the_preview_and_is_centred() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 200.0));
        let (mn, mx) = ([-40.0, -10.0], [60.0, 30.0]);
        let v = fit_box(mn, mx, r, PREVIEW_MARGIN);
        for corner in [pos2(mn[0], mn[1]), pos2(mx[0], mx[1]), pos2(mn[0], mx[1]), pos2(mx[0], mn[1])] {
            assert!(r.contains(v.to_screen(corner)), "{corner:?} outside");
        }
        // The centre of the box is the centre of the preview.
        assert!(v.to_screen(pos2(10.0, 10.0)).distance(r.center()) < 1e-3);
        // The tighter of the two fits wins: the width (280 px for 100 units) against the height (180 px for 40).
        assert!((v.zoom - 280.0 / 100.0).abs() < 1e-3);
    }

    #[test]
    fn a_degenerate_box_does_not_break_the_view() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(4.0, 4.0));
        let v = fit_box([0.0, 0.0], [0.0, 0.0], r, PREVIEW_MARGIN);
        assert!(v.zoom.is_finite() && v.zoom > 0.0);
    }
}
