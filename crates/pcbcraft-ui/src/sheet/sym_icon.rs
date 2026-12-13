//! The editor side of `sheet_geom/sym_icon.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::draw::{draw_symbol_pass, Ink, Pass};
use super::View;
use crate::model::SymbolDef;
pub(crate) use crate::sheet_geom::sym_icon::*;
use eframe::egui::{pos2, Color32, Painter, Rect};

/// The view that fits `def`'s icon box (`icon_box`) in `rect` (a small margin all round, the same scale on both axes,
/// centred).
pub fn icon_view(def: &SymbolDef, rect: Rect) -> Option<View> {
    let (mn, mx) = icon_box(def)?;
    let inner = rect.shrink(rect.width().min(rect.height()) * 0.1);
    let (w, h) = ((mx[0] - mn[0]).max(1.0), (mx[1] - mn[1]).max(1.0));
    let zoom = (inner.width() / w).min(inner.height() / h);
    let mid = [(mn[0] + mx[0]) / 2.0, (mn[1] + mx[1]) / 2.0];
    Some(View {
        origin: inner.center() - eframe::egui::vec2(mid[0], mid[1]) * zoom,
        zoom,
    })
}

/// Paints the icon of `def` in `rect` in its icon colour (`icon_colour`, `default` when it has none). Nothing for a
/// symbol with nothing to show.
pub fn paint_symbol_icon(p: &Painter, rect: Rect, def: &SymbolDef, default: Color32) {
    paint_symbol_icon_in(p, rect, def, icon_colour(def, default));
}

/// Paints the icon of `def` in `rect` in `color` (its fills too; the shapes and texts keep their own colours): its
/// shapes and pins, and its texts when its icon look shows them (`{value}` as the default net name).
pub fn paint_symbol_icon_in(p: &Painter, rect: Rect, def: &SymbolDef, color: Color32) {
    let Some(v) = icon_view(def, rect) else { return };
    let ink = Ink {
        line: color,
        fill: color.gamma_multiply(0.35),
        pin: color,
        text: color,
    };
    let p = p.with_clip_rect(rect);
    for pass in [Pass::Fill, Pass::Line, Pass::Text] {
        if pass == Pass::Text && !def.icon.texts {
            continue;
        }
        draw_symbol_pass(&p, &v, def, pos2(0.0, 0.0), 0, [1.0, 1.0], &ink, &def.default_value, pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::builtin_symbol;

    #[test]
    fn the_icon_box_leaves_the_texts_out_and_takes_the_pin() {
        let d = builtin_symbol("Ground Port").unwrap();
        let (mn, mx) = icon_bounds(&d).unwrap();
        // The three bars (x -10..10, y 10..17) and the pin from the point (0, 0): the name text below is not in it.
        assert_eq!((mn, mx), ([-10.0, 0.0], [10.0, 17.0]));
    }

    #[test]
    fn the_icon_box_takes_the_texts_only_when_the_icon_shows_them() {
        let mut d = builtin_symbol("Ground Port").unwrap();
        assert_eq!(icon_box(&d), icon_bounds(&d), "off by default: the shapes and the pin only");
        d.icon.texts = true;
        let (mn, mx) = icon_box(&d).unwrap();
        // The net name (GND) hangs below the bars, centred: the box reaches lower, and the shapes' box stays as it was.
        assert!(mx[1] > 17.0 && mn[0] <= -10.0 && mx[0] >= 10.0, "{mn:?} {mx:?}");
        assert_eq!(icon_bounds(&d), Some(([-10.0, 0.0], [10.0, 17.0])));
        // A directive has no texts: its icon is its shapes even with texts on.
        let mut dp = crate::sheet::obj_directive::builtin_def(crate::power_ports::DIFF_PAIR).unwrap();
        dp.icon.texts = true;
        assert_eq!(icon_box(&dp), icon_bounds(&dp));
    }

    #[test]
    fn the_icon_colour_is_the_symbols_own_else_the_default() {
        let mut d = builtin_symbol("Ground Port").unwrap();
        assert_eq!(icon_colour(&d, Color32::RED), Color32::RED);
        d.icon.color = Some([10, 20, 30, 255]);
        assert_eq!(icon_colour(&d, Color32::RED), Color32::from_rgb(10, 20, 30));
    }

    #[test]
    fn the_icon_fits_its_square_and_is_centred() {
        let d = builtin_symbol("Ground Port").unwrap();
        let r = Rect::from_min_size(pos2(0.0, 0.0), eframe::egui::vec2(16.0, 16.0));
        let v = icon_view(&d, r).unwrap();
        let a = v.to_screen(pos2(-10.0, 0.0));
        let b = v.to_screen(pos2(10.0, 17.0));
        assert!(a.x >= 0.0 && b.x <= 16.0 && a.y >= 0.0 && b.y <= 16.0, "{a:?} {b:?}");
        assert!(((a.x + b.x) / 2.0 - 8.0).abs() < 0.01 && ((a.y + b.y) / 2.0 - 8.0).abs() < 0.01);
    }
}
