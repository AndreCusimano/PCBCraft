//! Menu commands that reuse existing cores: Edit > Jump > Location and Pad (a small dialog that takes "10,20" or
//! "R1-2"), Design > Update Schematics (the board's designator and comment changes go back to the schematic) and
//! Make Schematic Library / Make PCB Library (the project's symbols or footprints go into its project library, with
//! a Messages summary).

use super::*;
use crate::library_ops;
use crate::pcb::origin;
use crate::project::projlib_ops;
use eframe::egui;

/// Where a jump goes: board millimetres, or a pad (designator and pad number).
#[derive(Clone, Debug, PartialEq)]
pub enum JumpTarget {
    Location(f32, f32),
    Pad(String, String),
}

/// Reads a jump target: "X,Y" in millimetres ("10,20", "10, -3.5"), or "designator-pad" ("R1-2").
pub fn parse_jump(text: &str) -> Result<JumpTarget, String> {
    let t = text.trim();
    if let Some((x, y)) = t.split_once(',') {
        return Ok(JumpTarget::Location(number(x)?, number(y)?));
    }
    match t.rsplit_once('-') {
        Some((d, p)) if !d.trim().is_empty() && !p.trim().is_empty() => Ok(JumpTarget::Pad(d.trim().to_string(), p.trim().to_string())),
        _ => Err("Type X,Y in millimetres (10,20) or a pad (R1-2)".into()),
    }
}

fn number(s: &str) -> Result<f32, String> {
    s.trim().parse::<f32>().map_err(|_| format!("'{}' is not a number", s.trim()))
}

impl WorkbenchApp {
    /// Edit > Jump > Location / Pad: opens the jump dialog.
    pub(super) fn open_jump_dialog(&mut self) {
        self.dialog = Some(Dialog::JumpTo {
            text: String::new(),
            error: None,
        });
    }

    /// The jump dialog. Returns whether it stays open.
    pub(super) fn jump_dialog_ui(&mut self, ctx: &egui::Context, text: &mut String, error: &mut Option<String>) -> bool {
        let shot = super::dialogs::DlgWin::shot_mode(ctx);
        let mut keep = true;
        let mut go = false;
        super::dialogs::DlgWin::new("Jump", shot)
            .size([380.0, 170.0])
            .min_size([320.0, 150.0])
            .show(ctx, |ui| {
                ui.label("Location X,Y in millimetres, or a pad such as R1-2");
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(340.0));
                r.request_focus();
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                if let Some(e) = error.as_deref() {
                    ui.label(e);
                }
                ui.add_space(4.0);
                match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                    Some(0) => go = true,
                    Some(_) => keep = false,
                    None => {}
                }
            });
        if super::dialogs::DlgWin::take_cancel(ctx) {
            keep = false;
        }
        if go && keep {
            match parse_jump(text).and_then(|t| self.jump_to(t)) {
                Ok(()) => keep = false,
                Err(e) => *error = Some(e),
            }
        }
        keep
    }

    /// Centres the board view on the target (selecting the pad's component for a pad).
    fn jump_to(&mut self, target: JumpTarget) -> Result<(), String> {
        let mut res: Result<(), String> = Err("Open a PCB to jump on".into());
        self.with_pcb(|p, st| {
            res = match &target {
                JumpTarget::Location(x, y) => {
                    origin::jump_location(st, p, *x, *y);
                    Ok(())
                }
                JumpTarget::Pad(d, n) => origin::jump_pad(st, p, d, n).map(|_| ()),
            };
            false
        });
        res
    }

    /// Design > Update Schematics for the active project: the board's changes go to the linked schematic parts.
    pub(super) fn update_schematics_menu(&mut self) {
        let pi = self.active_project();
        let pname = self.ws.projects[pi].name.clone();
        match self.eco_update_schematics(pi) {
            Ok(rows) => {
                let text = if rows.is_empty() {
                    "Update finished: nothing to change".to_string()
                } else {
                    format!("Update finished: {} change(s)", rows.len())
                };
                self.add_message(MsgClass::Info, &pname, "Update Schematics", text, None);
                self.show_messages();
            }
            Err(e) => self.status = e,
        }
    }

    /// Make Schematic Library (`schematic`) or Make PCB Library: the symbols or footprints the active project uses
    /// are added to its project library (entries it already has are kept).
    pub(super) fn make_library_menu(&mut self, schematic: bool) {
        let pi = self.active_project();
        let project = &self.ws.projects[pi];
        let pname = project.name.clone();
        let (title, found) = if schematic {
            (
                "Make Schematic Library",
                ProjectLibrary {
                    symbols: library_ops::symbols_of_project(project),
                    ..Default::default()
                },
            )
        } else {
            (
                "Make PCB Library",
                ProjectLibrary {
                    footprints: library_ops::footprints_of_project(project),
                    ..Default::default()
                },
            )
        };
        let id = projlib_ops::ensure_doc(&mut self.ws, pi);
        self.state(id);
        let hist = self.projlib_hist.entry(id).or_default();
        match projlib_ops::edit(&mut self.ws, pi, hist, |dst| Ok(projlib_ops::merge_missing(dst, found))) {
            Ok(c) => {
                self.state(id).modified = true;
                let what = if schematic { "symbol(s)" } else { "footprint(s)" };
                let added = if schematic { c.symbols } else { c.footprints };
                let text = format!("{title}: {added} {what} added to the project library, {} entries kept", c.kept);
                self.add_message(MsgClass::Info, &pname, title, text, Some(id));
                self.show_messages();
            }
            Err(e) => self.status = e,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pad_is_designator_dash_number() {
        assert_eq!(parse_jump("R1-2"), Ok(JumpTarget::Pad("R1".into(), "2".into())));
        assert_eq!(parse_jump("  U3-A1 "), Ok(JumpTarget::Pad("U3".into(), "A1".into())));
    }

    #[test]
    fn a_location_is_x_comma_y_in_millimetres() {
        assert_eq!(parse_jump("10,20"), Ok(JumpTarget::Location(10.0, 20.0)));
        assert_eq!(parse_jump("10, -3.5"), Ok(JumpTarget::Location(10.0, -3.5)));
    }

    #[test]
    fn bad_jump_text_is_refused() {
        assert!(parse_jump("R1").is_err(), "no dash and no comma");
        assert!(parse_jump("-2").is_err(), "no designator");
        assert!(parse_jump("abc,2").is_err(), "x is not a number");
        assert!(parse_jump("10,").is_err(), "y is missing");
    }
}
