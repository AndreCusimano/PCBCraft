//! Copy Room Format (board right-click menu): the dialog that picks the target rooms, which are the other
//! rooms of the same schematic sheet, and the kinds of objects to copy (Objects to copy, remembered for the
//! session), and the run of `pcb::room_move::copy_room_format` as one undo step.
use super::*;
use crate::pcb::room_move;
use crate::project::channels::CopyRoomOptions;

impl WorkbenchApp {
    /// Whether the active board's selected room is a sheet room with other rooms of its sheet.
    pub(super) fn can_copy_room_format(&self) -> bool {
        let Some(id) = self.active else { return false };
        let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc(&self.ws, id) else {
            return false;
        };
        match self.states.get(&id).map(|st| st.pcb.sel) {
            Some(PcbSel::Room(i)) => b
                .rooms
                .get(i)
                .is_some_and(|r| !r.sheet.is_empty() && b.rooms.iter().any(|o| o.sheet == r.sheet && o.name != r.name)),
            _ => false,
        }
    }

    /// Opens the dialog for the room `name` (or the selected room of the active board). Targets are the other
    /// rooms of the same sheet; a board with none says so in the status line.
    pub(super) fn open_copy_room_format(&mut self, name: Option<String>) {
        let Some(id) = self.active else { return };
        let (source, rows) = match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => {
                let sel_name = match self.states.get(&id).map(|st| st.pcb.sel) {
                    Some(PcbSel::Room(i)) => b.rooms.get(i).map(|r| r.name.clone()),
                    _ => None,
                };
                let Some(source) = name.or(sel_name) else {
                    self.status = "Select a room of a sheet first".into();
                    return;
                };
                let Some(src) = b.rooms.iter().find(|r| r.name == source && !r.sheet.is_empty()) else {
                    self.status = format!("{source} is not a room of a sheet");
                    return;
                };
                let rows: Vec<(String, bool)> = b
                    .rooms
                    .iter()
                    .filter(|r| r.sheet == src.sheet && r.name != source)
                    .map(|r| (r.name.clone(), true))
                    .collect();
                (source, rows)
            }
            _ => return,
        };
        if rows.is_empty() {
            self.status = "No other room comes from the same sheet".into();
            return;
        }
        self.dialog = Some(Dialog::CopyRoomFormat {
            source,
            rows,
            opts: self.copy_room_opts,
        });
    }

    /// The Copy Room Format window: the source room, the ticked target rooms, the objects to copy, OK and Cancel.
    pub(super) fn copy_room_format_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::CopyRoomFormat { source, rows, opts } = dialog else { return true };
        let shot = self.shot_path.is_some();
        let mut keep = true;
        dialogs::DlgWin::new("Copy Room Format", shot).size([420.0, 560.0]).min_size([360.0, 460.0]).show(ctx, |ui| {
            ui.label(format!("Copy the format of {source} to:"));
            ui.add_space(4.0);
            for (name, on) in rows.iter_mut() {
                ui.checkbox(on, name.as_str());
            }
            ui.add_space(8.0);
            ui.strong("Objects to copy");
            ui.horizontal(|ui| {
                if ui.link("Select all").clicked() {
                    for (_, on) in opts.kinds() {
                        *on = true;
                    }
                }
                if ui.link("Select none").clicked() {
                    for (_, on) in opts.kinds() {
                        *on = false;
                    }
                }
            });
            for (label, on) in opts.kinds() {
                ui.checkbox(on, label);
            }
            ui.add_space(6.0);
            ui.weak("Objects inside the source room are copied to each target room, moved by the offset of its parts. Copper on the room's nets follows the target's nets. Skipped items are listed in Messages. One undo step.");
            ui_kit::dialog_confirm(ui, |ui| {
                let ready = rows.iter().any(|(_, on)| *on) && opts.any();
                if ui.add_enabled(ready, egui::Button::new("OK")).clicked() {
                    let targets: Vec<String> = rows.iter().filter(|(_, on)| *on).map(|(n, _)| n.clone()).collect();
                    acts.push(Action::CopyRoomFormatRun { source: source.clone(), targets, opts: *opts });
                    keep = false;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        // The ticks are remembered for the session: the next dialog starts from them.
        self.copy_room_opts = *opts;
        if dialogs::DlgWin::take_cancel(ctx) {
            keep = false;
        }
        keep
    }

    /// Runs the copy on the active board: one undo step; the report of each target and every skipped item
    /// go to the Messages panel.
    pub(super) fn run_copy_room_format(&mut self, source: String, targets: Vec<String>, opts: CopyRoomOptions) {
        let Some(id) = self.active else { return };
        let Some(doc_name) = find_doc(&self.ws, id).map(|d| d.name.clone()) else {
            return;
        };
        self.state(id);
        let before = match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => (**b).clone(),
            _ => return,
        };
        let result = match find_doc_mut(&mut self.ws, id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => room_move::copy_room_format(b, &source, &targets, &opts),
            _ => return,
        };
        match result {
            Err(e) => self.add_message(MsgClass::Warning, &doc_name, "Copy Room Format", e, Some(id)),
            Ok(reports) => {
                let st = self.states.get_mut(&id).unwrap();
                st.pcb.undo.push(before);
                st.pcb.redo.clear();
                st.modified = true;
                st.pcb.edit_gen += 1;
                for r in reports {
                    let text = format!("Copied the format of {source} to {}: {}", r.target, r.summary());
                    self.add_message(MsgClass::Info, &doc_name, "Copy Room Format", text, Some(id));
                    for s in r.skipped {
                        self.add_message(
                            MsgClass::Warning,
                            &doc_name,
                            "Copy Room Format",
                            format!("Skipped in {}: {s}", r.target),
                            Some(id),
                        );
                    }
                }
            }
        }
    }
}
