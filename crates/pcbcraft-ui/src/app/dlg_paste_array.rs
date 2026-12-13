//! Edit > Paste Array...: copies the selected components as a grid (rows and columns with a step
//! in X and Y) or as a circular array. OK runs the core of the `paste_array` tool (`mcp_call`), so the copies, the
//! designators and the undo are the tool's own. The core's linear kind is one line of copies, so a grid is two
//! calls: the rows first (copies of the selection stepped in Y), then the columns of every copy (stepped in X).
//! The grid therefore takes two undo steps.

use super::*;
use crate::pcb::PcbSel;
use crate::sheet::Sel;
use serde_json::{json, Value};

/// The Paste Array dialog: the selected components and the array's settings (mm and degrees).
pub struct PasteArray {
    /// Designators of the selected components (footprints of a board, parts of a sheet).
    pub designators: Vec<String>,
    /// Circular (true) or grid (false).
    pub circular: bool,
    pub rows: u32,
    pub cols: u32,
    pub step_x: f64,
    pub step_y: f64,
    /// Circular: copies added.
    pub count: u32,
    /// Circular: angle between copies.
    pub angle_deg: f64,
    /// Circular: centre X and Y.
    pub centre: [f64; 2],
    /// Circular: turn each copy by its angle too.
    pub rotate: bool,
    /// Designator step of the new copies.
    pub increment: u32,
    /// The error of the last try; the dialog stays open.
    pub error: Option<String>,
}

impl PasteArray {
    /// The dialog's starting values for the given selection.
    pub fn new(designators: Vec<String>) -> Self {
        Self {
            designators,
            circular: false,
            rows: 2,
            cols: 2,
            step_x: 10.0,
            step_y: 10.0,
            count: 4,
            angle_deg: 90.0,
            centre: [0.0, 0.0],
            rotate: false,
            increment: 1,
            error: None,
        }
    }

    /// Checks the values the core would refuse, before anything is pasted.
    pub fn check(&self) -> Result<(), String> {
        if self.designators.is_empty() {
            return Err("Select the components to copy first".into());
        }
        if self.circular {
            if self.count == 0 {
                return Err("Count must be at least 1".into());
            }
        } else if self.rows == 0 || self.cols == 0 {
            return Err("Rows and columns must be at least 1".into());
        }
        if self.increment == 0 {
            return Err("Increment must be at least 1".into());
        }
        Ok(())
    }
}

/// The `kind` argument of `paste_array` for a linear line of `count` copies stepped by (dx, dy) mm.
pub fn linear_kind(count: u32, dx: f64, dy: f64) -> Value {
    json!({"linear": {"count": count, "dx": dx, "dy": dy}})
}

/// The `kind` argument of `paste_array` for a circular array.
pub fn circular_kind(o: &PasteArray) -> Value {
    json!({"circular": {"count": o.count, "cx": o.centre[0], "cy": o.centre[1], "step_deg": o.angle_deg, "rotate": o.rotate}})
}

/// The designators of the copies the rows pass made, from its result.
fn new_designators(v: &Value) -> Vec<String> {
    v.get("designators")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

impl WorkbenchApp {
    /// Edit > Paste Array...: the dialog for the selected components of the active document.
    pub(super) fn open_paste_array(&mut self) {
        let designators = self.selected_designators();
        if designators.is_empty() {
            self.info("Paste Array", "Select the components to copy first".into());
            return;
        }
        self.dialog = Some(Dialog::PasteArray(Box::new(PasteArray::new(designators))));
    }

    /// The designators of the selected footprints (board) or parts (schematic) of the active document.
    fn selected_designators(&self) -> Vec<String> {
        let Some(id) = self.active else { return vec![] };
        let (Some(d), Some(st)) = (find_doc(&self.ws, id), self.states.get(&id)) else {
            return vec![];
        };
        match &d.kind {
            DocKind::Pcb(p) => crate::pcb::selection::selected(&st.pcb)
                .into_iter()
                .filter_map(|s| match s {
                    PcbSel::Fp(i) => p.footprints.get(i).map(|f| f.designator.clone()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect(),
            DocKind::Sheet(sh) => crate::sheet::selection::current(&st.sheet)
                .into_iter()
                .filter_map(|s| match s {
                    Sel::Part(i) => sh.parts.get(i).map(|p| p.designator.clone()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect(),
            _ => vec![],
        }
    }

    /// Runs the array: the circular kind in one call, the grid in its rows and then its columns.
    fn run_paste_array(&mut self, o: &PasteArray) -> Result<(), String> {
        o.check()?;
        if o.circular {
            self.mcp_call(
                "paste_array",
                &json!({"designators": o.designators, "kind": circular_kind(o), "increment": o.increment}),
            )?;
            return Ok(());
        }
        let mut column = o.designators.clone();
        if o.rows > 1 {
            let v = self.mcp_call(
                "paste_array",
                &json!({"designators": o.designators, "kind": linear_kind(o.rows - 1, 0.0, o.step_y), "increment": o.increment}),
            )?;
            column.extend(new_designators(&v));
        }
        if o.cols > 1 {
            self.mcp_call(
                "paste_array",
                &json!({"designators": column, "kind": linear_kind(o.cols - 1, o.step_x, 0.0), "increment": o.increment}),
            )?;
        }
        Ok(())
    }

    /// The Paste Array window: Linear (rows and columns) or Circular; OK pastes, Cancel closes.
    pub(super) fn paste_array_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::PasteArray(o) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let mut hit = None;
        dialogs::DlgWin::new("Paste Array", shot)
            .size([360.0, 330.0])
            .min_size([320.0, 300.0])
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui_kit::prop_row(ui, "Kind", |ui| {
                    let text = if o.circular { "Circular" } else { "Linear" };
                    ui_kit::combo(ui, "paste_array_kind", text, ui_kit::ComboW::Medium, |ui| {
                        if ui.selectable_label(!o.circular, "Linear").clicked() {
                            o.circular = false;
                        }
                        if ui.selectable_label(o.circular, "Circular").clicked() {
                            o.circular = true;
                        }
                    });
                });
                if o.circular {
                    ui_kit::prop_row(ui, "Count", |ui| ui.add(egui::DragValue::new(&mut o.count).range(1..=500)));
                    ui_kit::prop_row(ui, "Angle step", |ui| ui.add(egui::DragValue::new(&mut o.angle_deg).speed(0.5).suffix(" °")));
                    ui_kit::prop_row(ui, "Centre X", |ui| ui.add(egui::DragValue::new(&mut o.centre[0]).speed(0.1).suffix(" mm")));
                    ui_kit::prop_row(ui, "Centre Y", |ui| ui.add(egui::DragValue::new(&mut o.centre[1]).speed(0.1).suffix(" mm")));
                    ui_kit::prop_row(ui, "Rotate items", |ui| ui.checkbox(&mut o.rotate, ""));
                } else {
                    ui_kit::prop_row(ui, "Rows", |ui| ui.add(egui::DragValue::new(&mut o.rows).range(1..=100)));
                    ui_kit::prop_row(ui, "Columns", |ui| ui.add(egui::DragValue::new(&mut o.cols).range(1..=100)));
                    ui_kit::prop_row(ui, "Step X", |ui| ui.add(egui::DragValue::new(&mut o.step_x).speed(0.1).suffix(" mm")));
                    ui_kit::prop_row(ui, "Step Y", |ui| ui.add(egui::DragValue::new(&mut o.step_y).speed(0.1).suffix(" mm")));
                }
                ui_kit::prop_row(ui, "Increment", |ui| ui.add(egui::DragValue::new(&mut o.increment).range(1..=1000)));
                if let Some(e) = &o.error {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(e).color(ui_kit::pal::WEAK));
                }
                ui.add_space(8.0);
                ui_kit::dialog_buttons(ui, |ui| {
                    ui_kit::dialog_right(ui, |ui| {
                        if ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                            hit = Some(1);
                        }
                        if ui_kit::fit_button(ui, "OK", &["OK", "Cancel"]).clicked() {
                            hit = Some(0);
                        }
                    });
                });
            });
        match hit {
            Some(0) => match self.run_paste_array(o) {
                Ok(()) => {
                    self.info("Paste Array", format!("Pasted the array of {} component(s)", o.designators.len()));
                    false
                }
                Err(e) => {
                    o.error = Some(e);
                    true
                }
            },
            Some(_) => false,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_and_circular_kinds_have_the_tool_shape() {
        assert_eq!(linear_kind(3, 0.0, 10.0), json!({"linear": {"count": 3, "dx": 0.0, "dy": 10.0}}));
        let mut o = PasteArray::new(vec!["R1".into()]);
        o.circular = true;
        o.count = 5;
        o.angle_deg = 45.0;
        o.centre = [1.0, 2.0];
        assert_eq!(
            circular_kind(&o),
            json!({"circular": {"count": 5, "cx": 1.0, "cy": 2.0, "step_deg": 45.0, "rotate": false}})
        );
    }

    #[test]
    fn the_check_refuses_an_empty_selection_and_zero_counts() {
        assert!(PasteArray::new(vec![]).check().is_err());
        let mut o = PasteArray::new(vec!["R1".into()]);
        assert!(o.check().is_ok());
        o.rows = 0;
        assert!(o.check().is_err());
        o.rows = 1;
        o.circular = true;
        o.count = 0;
        assert!(o.check().is_err());
    }
}
