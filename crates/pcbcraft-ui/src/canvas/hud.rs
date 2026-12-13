//! Shared painting for the info boxes floating at the bottom-left of the editor canvases: a dark rounded
//! box holding square tiles. Selected tiles are vivid, unselected ones dimmed, disabled ones greyed.

use crate::ui_kit::pal;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Id, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Tile height (and width of square tiles).
pub const T: f32 = 26.0; // ~2/3 of the first version (38); the document toolbar uses the same size
pub const GAP: f32 = 3.0;
pub const PAD: f32 = 4.0;
/// Margin between a box and the canvas edge, and between boxes.
pub const MARGIN: f32 = 8.0;
/// Height of a one-row box (a tile and its padding): the info boxes and the floating tool bar.
pub const BOX_H: f32 = T + 2.0 * PAD;
/// Room the floating tool bar of the schematic and the board takes at the top of their canvas
/// (`toolbar::bar_rect`: `MARGIN` below the edge, `BOX_H` high), plus the same margin under it.
pub const TOP_ROOM: f32 = MARGIN + BOX_H + MARGIN;
/// Room a single row of info boxes takes at the bottom of a canvas (the coordinates box), with its margins.
pub const BOTTOM_ROOM: f32 = MARGIN + BOX_H + MARGIN;
/// Draws a box and swallows pointer input over it, so nothing under it gets clicks or drags. Tiles
/// must be interacted after this call (later widgets sit on top).
pub fn frame(ui: &mut Ui, id: Id, r: Rect) {
    ui.painter().rect_filled(r, 3.0, Color32::from_rgb(0x2e, 0x2e, 0x2e));
    ui.painter()
        .rect_stroke(r, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(0x55, 0x55, 0x55)), StrokeKind::Inside);
    ui.interact(r, id, Sense::click_and_drag());
}

/// Width of the coordinates box (four square tiles).
pub fn coords_width() -> f32 {
    4.0 * T + 3.0 * GAP + 2.0 * PAD
}

/// A square tile with a tiny label on top and a compact value below. Clickable when `clickable`.
pub fn value_tile(ui: &mut Ui, id: Id, r: Rect, label: &str, value: &str, tip: &str, clickable: bool) -> Response {
    let resp = ui.interact(r, id, if clickable { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let bg = if clickable && resp.hovered() {
        Color32::from_rgb(0x48, 0x48, 0x48)
    } else {
        Color32::from_rgb(0x36, 0x36, 0x36)
    };
    p.rect_filled(r, 3.0, bg);
    p.text(r.center_top() + vec2(0.0, 2.0), Align2::CENTER_TOP, label, FontId::proportional(7.0), pal::WEAK);
    p.text(
        r.center_bottom() + vec2(0.0, -3.0),
        Align2::CENTER_BOTTOM,
        value,
        FontId::proportional(8.5),
        Color32::from_rgb(0xea, 0xea, 0xea),
    );
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// Short number that fits a square tile (at most about five characters).
pub fn compact(v: f32) -> String {
    let a = v.abs();
    let s = if a >= 1000.0 {
        format!("{v:.0}")
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// The coordinates box at the bottom-right of `canvas`: X, Y, unit and grid squares. Values are
/// already in display units; returns true when the grid tile was clicked.
#[allow(clippy::too_many_arguments)]
pub fn coords_box(
    ui: &mut Ui,
    base: Id,
    canvas: Rect,
    x: Option<f32>,
    y: Option<f32>,
    mm: bool,
    grid: f32,
    x_full: &str,
    y_full: &str,
    grid_full: &str,
    other: &str,
) -> CoordsClick {
    let unit = if mm { "mm" } else { other };
    let tip = format!("Display units (click to switch mm / {other})");
    draw_coords(ui, base, canvas, x, y, unit, Some(&tip), grid, x_full, y_full, grid_full)
}

/// `coords_box` for a canvas with one unit (the symbol canvas, in U): the unit tile only shows it. Returns true
/// when the grid tile was clicked.
#[allow(clippy::too_many_arguments)]
pub fn coords_box_fixed(
    ui: &mut Ui,
    base: Id,
    canvas: Rect,
    x: Option<f32>,
    y: Option<f32>,
    unit: &str,
    grid: f32,
    x_full: &str,
    y_full: &str,
    grid_full: &str,
) -> bool {
    draw_coords(ui, base, canvas, x, y, unit, None, grid, x_full, y_full, grid_full).grid
}

/// The box itself. `unit_tip` is the tooltip of a clickable unit tile; `None` makes the unit tile a plain display.
#[allow(clippy::too_many_arguments)]
fn draw_coords(
    ui: &mut Ui,
    base: Id,
    canvas: Rect,
    x: Option<f32>,
    y: Option<f32>,
    unit: &str,
    unit_tip: Option<&str>,
    grid: f32,
    x_full: &str,
    y_full: &str,
    grid_full: &str,
) -> CoordsClick {
    let h = BOX_H;
    let bx = Rect::from_min_size(pos2(canvas.max.x - MARGIN - coords_width(), canvas.max.y - MARGIN - h), vec2(coords_width(), h));
    frame(ui, base, bx);
    let tile = |i: usize| Rect::from_min_size(bx.min + vec2(PAD + i as f32 * (T + GAP), PAD), vec2(T, T));
    let c = |v: Option<f32>| v.map(compact).unwrap_or_else(|| "-".into());
    value_tile(ui, base.with(0), tile(0), "X", &c(x), &format!("Cursor X {x_full}"), false);
    value_tile(ui, base.with(1), tile(1), "Y", &c(y), &format!("Cursor Y {y_full}"), false);
    let unit_clicked = match unit_tip {
        Some(tip) => value_tile(ui, base.with(2), tile(2), "unit", unit, tip, true).clicked(),
        None => {
            value_tile(ui, base.with(2), tile(2), "unit", unit, "", false);
            false
        }
    };
    let grid_clicked = value_tile(
        ui,
        base.with(3),
        tile(3),
        "grid",
        &compact(grid),
        &format!("Snap grid {grid_full} (click to change)"),
        true,
    )
    .clicked();
    CoordsClick {
        unit: unit_clicked,
        grid: grid_clicked,
    }
}

/// Which tile of the coordinates box was clicked this frame.
pub struct CoordsClick {
    pub unit: bool,
    pub grid: bool,
}

/// Keeps the world point at the canvas centre fixed when the canvas size changes. `offset` is
/// relative to the canvas top-left, so only the size difference matters.
pub fn recentre(offset: &mut Vec2, old: Rect, new: Rect) {
    if old.width() < 1.0 || old.height() < 1.0 || old.size() == new.size() {
        return;
    }
    *offset += (new.size() - old.size()) * 0.5;
}

/// Tile background: `fill` is the base colour. Selected = full colour with a bright border,
/// unselected = dimmed, disabled = grey. Returns the colour to draw text in.
pub fn tile_bg(p: &Painter, r: Rect, fill: Color32, selected: bool, enabled: bool, hovered: bool) -> Color32 {
    let (bg, border) = if !enabled {
        (Color32::from_rgb(0x2c, 0x2c, 0x2c), Color32::from_rgb(0x3a, 0x3a, 0x3a))
    } else if selected {
        (fill, Color32::WHITE)
    } else if hovered {
        (fill.gamma_multiply(0.65), Color32::from_rgb(0x90, 0x90, 0x90))
    } else {
        (fill.gamma_multiply(0.45), Color32::from_rgb(0x44, 0x44, 0x44))
    };
    p.rect_filled(r, 3.0, bg);
    p.rect_stroke(r, 3.0, Stroke::new(if selected && enabled { 1.5_f32 } else { 1.0 }, border), StrokeKind::Inside);
    if !enabled {
        Color32::from_rgb(0x5a, 0x5a, 0x5a)
    } else {
        let lum = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
        if lum > 150.0 {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    }
}

/// Next value of `list` greater than `cur` (wraps to the first).
pub fn next_grid(list: &[f32], cur: f32) -> f32 {
    list.iter().copied().find(|g| *g > cur * 1.001).unwrap_or(list[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recentre_keeps_world_centre() {
        let old = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let new = Rect::from_min_size(pos2(300.0, 0.0), vec2(500.0, 600.0));
        let (mut off, zoom, w) = (vec2(100.0, 50.0), 2.0, vec2(150.0, 125.0));
        let c_world = (old.center() - old.min - off) / zoom;
        recentre(&mut off, old, new);
        let c2 = (new.center() - new.min - off) / zoom;
        assert!((c_world - c2).length() < 1e-4);
        let _ = w;
    }

    #[test]
    fn compact_fits() {
        assert_eq!(compact(-4.05), "-4.05");
        assert_eq!(compact(12.30), "12.3");
        assert_eq!(compact(0.25), "0.25");
        assert_eq!(compact(1234.5), "1234");
    }

    #[test]
    fn grid_cycles_and_wraps() {
        let l = [0.1, 0.25, 1.0];
        assert_eq!(next_grid(&l, 0.1), 0.25);
        assert_eq!(next_grid(&l, 0.3), 1.0);
        assert_eq!(next_grid(&l, 1.0), 0.1);
    }
}
