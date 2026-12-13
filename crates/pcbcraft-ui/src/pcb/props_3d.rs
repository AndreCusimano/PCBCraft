//! Properties while the board's 3D view is on: what the 3D view shows (the bodies of each side and their
//! colours, the board thickness of the stack-up) and how to move the camera. They replace the 2D Board
//! Options, which do not apply to the 3D picture. None of these settings change the board.

use super::PcbState;
use crate::model::Pcb;
use crate::ui_kit::{self, prop_row};
use eframe::egui::{color_picker::Alpha, Ui};

/// The 3D view section. Returns false: the board is not changed here.
pub fn view3d_ui(ui: &mut Ui, pcb: &Pcb, st: &mut PcbState) -> bool {
    ui.label(ui_kit::bold_text("3D View"));
    ui.separator();
    prop_row(ui, "Board Thickness", |ui| {
        ui.label(crate::units::len_label(pcb.stackup.total_thickness().mm64(), true))
    });
    prop_row(ui, "Top Bodies", |ui| {
        ui.checkbox(&mut st.body_vis[0], "").on_hover_text("Components placed on the top side")
    });
    prop_row(ui, "Bottom Bodies", |ui| {
        ui.checkbox(&mut st.body_vis[1], "").on_hover_text("Components placed on the bottom side")
    });
    prop_row(ui, "Top Body Colour", |ui| {
        ui_kit::colour_pick(ui, &mut st.body_colors[0], Alpha::Opaque);
    });
    prop_row(ui, "Bottom Body Colour", |ui| {
        ui_kit::colour_pick(ui, &mut st.body_colors[1], Alpha::Opaque);
    });
    ui.add_space(6.0);
    ui.weak("Drag to orbit, scroll to zoom. The view cube sets the standard views.");
    false
}
