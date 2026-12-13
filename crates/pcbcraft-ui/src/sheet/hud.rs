//! Schematic canvas info box, bottom-right: cursor X / Y and the snap grid (click the grid to cycle it).

use super::{fmt_units, Sheet, SheetState};
use crate::canvas::hud;
use eframe::egui::{Rect, Ui};

/// Grid choices in sheet units (10 per U): 0.1, 0.25, 0.5, 1 and 2 U.
pub const GRIDS: [f32; 5] = [1.0, 2.5, 5.0, 10.0, 20.0];

/// Draws the box over `canvas`; returns true when the grid was changed.
pub fn ui(ui: &mut Ui, canvas: Rect, sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let mm = st.units_mm;
    let um = st.unit_mm();
    let conv = |u: f32| super::shown_of(u, mm, um);
    // Coordinates count from the grid origin; the grid box shows lengths.
    let o = st.grid_origin(sheet);
    let (x, y) = match st.cursor {
        Some(c) => (Some(conv(c.x - o.x)), Some(conv(c.y - o.y))),
        None => (None, None),
    };
    let (fx, fy) = match st.cursor {
        Some(c) => (fmt_units(c.x - o.x, mm, um), fmt_units(c.y - o.y, mm, um)),
        None => ("-".into(), "-".into()),
    };
    let base = ui.id().with("sheet_hud");
    let click = hud::coords_box(ui, base, canvas, x, y, mm, conv(sheet.grid), &fx, &fy, &fmt_units(sheet.grid, mm, um), "in");
    if click.unit {
        st.units_mm = !st.units_mm; // editor_ui hands the change back to the app
    }
    if click.grid {
        sheet.grid = hud::next_grid(&GRIDS, sheet.grid);
        return true;
    }
    false
}
