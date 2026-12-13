//! View > Grids: one submenu for every editor (schematic, board, symbol and footprint editors) with the same
//! entries in the same order: Cycle Snap Grid (G), Cycle Snap Grid Backwards (Shift+G), the step presets
//! of the document's unit (radio), Show Grid, Snap to Grid and Grid Manager (board only).
//!
//! Schematic and board state is changed through the actions directly. The symbol and footprint editors keep
//! their canvas state in egui memory, so the menu talks to them through two slots in the egui context: the
//! canvas publishes its grid state (`LibGridView`) every frame, and the menu posts a `GridCmd` that the canvas
//! takes on its next frame.

use super::actions::Action;
use super::*;
use crate::ui_kit;
use crate::units::Nm;
use eframe::egui::{self, Context, Id};

/// Step presets of the board and of the footprint editor, in mm (shown in mm or mils).
pub const BOARD_GRID_PRESETS: [f32; 7] = [0.05, 0.1, 0.25, 0.5, 1.0, 1.27, 2.54];

/// A grid command from the View > Grids submenu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridCmd {
    /// Next (true) or previous (false) preset.
    Cycle(bool),
    SetStep(f32),
    ToggleShow,
    ToggleSnap,
}

/// The grid state of a library canvas (symbol or footprint editor), published each frame for the menu.
#[derive(Clone, Debug, Default)]
pub struct LibGridView {
    pub presets: Vec<f32>,
    /// The preset labels, in the canvas's unit.
    pub labels: Vec<String>,
    pub step: f32,
    pub show: bool,
    pub snap: bool,
}

/// What the submenu shows for the active document.
#[derive(Clone, Debug, Default)]
pub struct GridMenu {
    pub presets: Vec<f32>,
    pub labels: Vec<String>,
    pub step: f32,
    pub show: bool,
    pub snap: bool,
    /// Grid Manager exists (board only).
    pub board: bool,
}

const CMD_ID: &str = "lib_grid_cmd";
const VIEW_ID: &str = "lib_grid_view";

/// Posts a command for the library canvas that draws next.
pub fn post_cmd(ctx: &Context, cmd: GridCmd) {
    ctx.data_mut(|d| d.insert_temp(Id::new(CMD_ID), cmd));
    ctx.request_repaint();
}

/// Takes the pending command, if any (the canvas calls this every frame).
pub fn take_cmd(ctx: &Context) -> Option<GridCmd> {
    ctx.data_mut(|d| {
        let c = d.get_temp::<GridCmd>(Id::new(CMD_ID));
        d.remove::<GridCmd>(Id::new(CMD_ID));
        c
    })
}

/// Publishes the grid state of a library canvas.
pub fn publish_view(ctx: &Context, v: LibGridView) {
    ctx.data_mut(|d| d.insert_temp(Id::new(VIEW_ID), v));
}

/// The grid state last published by a library canvas.
pub fn lib_view(ctx: &Context) -> Option<LibGridView> {
    ctx.data(|d| d.get_temp::<LibGridView>(Id::new(VIEW_ID)))
}

/// The next (`forward`) or previous preset of `list` after `cur`; wraps around. `list` must be sorted ascending.
pub fn cycle(list: &[f32], cur: f32, forward: bool) -> f32 {
    if list.is_empty() {
        return cur;
    }
    if forward {
        list.iter().copied().find(|g| *g > cur * 1.001).unwrap_or(list[0])
    } else {
        list.iter().rev().copied().find(|g| *g < cur * 0.999).unwrap_or(list[list.len() - 1])
    }
}

/// Whether two steps are the same preset (the radio of the submenu).
pub fn same_step(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-4 * a.abs().max(1.0)
}

/// The View > Grids submenu. `g` is the active document's grid state (None when the document has no grid).
pub fn grids_menu(ui: &mut egui::Ui, acts: &mut Vec<Action>, g: Option<&GridMenu>) {
    let g = g.cloned().unwrap_or_default();
    let has_grid = !g.presets.is_empty();
    ui_kit::sub_menu(ui, "Grids", |ui| {
        let on = has_grid;
        if ui_kit::menu_row(ui, None, None, "Cycle Snap Grid", "G", on) {
            acts.push(Action::GridCmd(GridCmd::Cycle(true)));
        }
        if ui_kit::menu_row(ui, None, None, "Cycle Snap Grid Backwards", "Shift+G", on) {
            acts.push(Action::GridCmd(GridCmd::Cycle(false)));
        }
        ui.separator();
        for (i, step) in g.presets.iter().enumerate() {
            let label = g.labels.get(i).cloned().unwrap_or_default();
            let checked = same_step(*step, g.step);
            if ui_kit::menu_row(ui, None, Some(checked), &format!("Snap Grid {label}"), "", on) {
                acts.push(Action::GridCmd(GridCmd::SetStep(*step)));
            }
        }
        ui.separator();
        if ui_kit::menu_row(ui, None, Some(g.show), "Show Grid", "", on) {
            acts.push(Action::GridCmd(GridCmd::ToggleShow));
        }
        if ui_kit::menu_row(ui, None, Some(g.snap), "Snap to Grid", "", on) {
            acts.push(Action::GridCmd(GridCmd::ToggleSnap));
        }
        ui.separator();
        // The Grid Manager is a board section: it is greyed on the other documents.
        if ui_kit::menu_row(ui, None, None, "Grid Manager...", "", g.board) {
            acts.push(Action::GridManager);
        }
    });
}

/// Schematic grid presets (sheet units, shown in the schematic's unit).
pub const SHEET_GRID_PRESETS: [f32; 4] = [5.0, 10.0, 20.0, 50.0];

impl WorkbenchApp {
    /// The grid state of the active document for the View > Grids submenu.
    pub(super) fn grid_menu(&self, ctx: &Context) -> Option<GridMenu> {
        let id = self.active?;
        let (mm, sheet_mm) = (self.units_mm, !self.sheet_inch);
        match self.active_kind()? {
            DocKind::Sheet(s) => Some(GridMenu {
                presets: SHEET_GRID_PRESETS.to_vec(),
                labels: SHEET_GRID_PRESETS
                    .iter()
                    .map(|g| sheet::fmt_units(*g, sheet_mm, crate::model::DEFAULT_UNIT_MM))
                    .collect(),
                step: s.grid,
                show: s.show_grid,
                snap: s.snap,
                board: false,
            }),
            DocKind::Pcb(p) => {
                let show = self.states.get(&id).is_none_or(|st| st.pcb.show_grid);
                Some(GridMenu {
                    presets: BOARD_GRID_PRESETS.to_vec(),
                    labels: BOARD_GRID_PRESETS.iter().map(|g| pcb::fmt_mm(*g, mm)).collect(),
                    step: p.grid.mm(),
                    show,
                    snap: p.snap_to.grid,
                    board: true,
                })
            }
            DocKind::LibDoc(_) => lib_view(ctx).map(|v| GridMenu {
                presets: v.presets,
                labels: v.labels,
                step: v.step,
                show: v.show,
                snap: v.snap,
                board: false,
            }),
            _ => None,
        }
    }

    /// Runs a View > Grids command on the active document.
    pub(super) fn grid_cmd(&mut self, ctx: &Context, c: GridCmd) {
        match self.active_kind() {
            Some(DocKind::Sheet(_)) => self.with_sheet(|s, _| {
                match c {
                    GridCmd::Cycle(fwd) => s.grid = cycle(&SHEET_GRID_PRESETS, s.grid, fwd),
                    GridCmd::SetStep(g) => s.grid = g,
                    GridCmd::ToggleShow => s.show_grid = !s.show_grid,
                    GridCmd::ToggleSnap => s.snap = !s.snap,
                }
                true
            }),
            Some(DocKind::Pcb(_)) => {
                // The shown/hidden flag is view state of the board; the snap flag is part of the board.
                if c == GridCmd::ToggleShow {
                    self.with_pcb(|_, st| {
                        st.show_grid = !st.show_grid;
                        false
                    });
                } else {
                    self.with_pcb(|p, _| {
                        match c {
                            GridCmd::Cycle(fwd) => p.grid = Nm::from_mm_f32(cycle(&BOARD_GRID_PRESETS, p.grid.mm(), fwd)),
                            GridCmd::SetStep(g) => p.grid = Nm::from_mm_f32(g),
                            GridCmd::ToggleSnap => p.snap_to.grid = !p.snap_to.grid,
                            GridCmd::ToggleShow => {}
                        }
                        true
                    });
                }
            }
            Some(DocKind::LibDoc(_)) => post_cmd(ctx, c),
            _ => {}
        }
    }

    /// Grid Manager...: shows the board's Properties with the Grid Manager section open.
    pub(super) fn show_grid_manager(&mut self, ctx: &Context) {
        if !matches!(self.active_kind(), Some(DocKind::Pcb(_))) {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(Id::new("pb_sec_grid"), true));
        self.show_pane(RightTab::Properties);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_goes_both_ways_and_wraps() {
        let l = [0.05, 0.1, 0.25, 0.5];
        assert_eq!(cycle(&l, 0.1, true), 0.25);
        assert_eq!(cycle(&l, 0.1, false), 0.05);
        assert_eq!(cycle(&l, 0.5, true), 0.05, "wraps to the first");
        assert_eq!(cycle(&l, 0.05, false), 0.5, "wraps to the last");
        // A step between presets goes to the neighbours.
        assert_eq!(cycle(&l, 0.2, true), 0.25);
        assert_eq!(cycle(&l, 0.2, false), 0.1);
        assert_eq!(cycle(&[], 1.0, true), 1.0);
    }

    #[test]
    fn radio_compares_presets_not_bits() {
        assert!(same_step(0.1, 0.1 + 1e-7));
        assert!(!same_step(0.1, 0.25));
    }
}
