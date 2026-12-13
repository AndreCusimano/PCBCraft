//! The Library bar: the bar above a library item opened for editing (General > Edit..., Preferences >
//! Project Defaults > Edit...). It names the item and its type, and has Save (back into the library),
//! Save As... (a new item) and Close. Closing a changed item asks Save / Discard / Cancel, and so does
//! the close button of its tab (`library_close_waits`).

use super::view_general::GenCat;
use super::*;
use crate::project::library_store::StoreKind;
use crate::project::store_ops;
use crate::ui_kit;

/// What the bar keeps between frames: the Save As name being typed, the close question, a message.
#[derive(Clone, Default)]
struct BarState {
    save_as: Option<String>,
    ask_close: bool,
    msg: Option<String>,
}

fn bar_key(doc: u64) -> egui::Id {
    egui::Id::new(("library_bar", doc))
}

fn bar_state(ctx: &egui::Context, doc: u64) -> BarState {
    ctx.data_mut(|d| d.get_temp::<BarState>(bar_key(doc)).unwrap_or_default())
}

fn put_bar_state(ctx: &egui::Context, doc: u64, st: BarState) {
    ctx.data_mut(|d| d.insert_temp(bar_key(doc), st));
}

/// The kind's name as the General panel shows it ("Stack-up", "Output Job", ...).
fn type_label(kind: StoreKind) -> &'static str {
    GenCat::ALL.iter().find(|c| c.store() == Some(kind)).map_or(kind.key(), |c| c.label())
}

/// A click on the bar.
enum Cmd {
    Save,
    StartSaveAs,
    SaveAs(String),
    CancelSaveAs,
    Close,
    SaveAndClose,
    Discard,
    CancelClose,
}

impl WorkbenchApp {
    /// Whether the active document is a library item (Save then writes the library, not the project).
    pub(super) fn active_is_library_item(&self) -> bool {
        self.active.is_some_and(|id| store_ops::library_edit_of(&self.ws, &self.lib.dir, id).is_some())
    }

    /// Ctrl+S on a library item: writes it back into the library.
    pub(super) fn save_active_library_item(&mut self) {
        let Some(id) = self.active else { return };
        let dir = self.lib.dir.clone();
        self.status = match store_ops::save_library_edit(&mut self.ws, &dir, id, None) {
            Ok(n) => format!("Saved '{n}' to the library"),
            Err(e) => e,
        };
    }

    /// Closing a library document whose content differs from its item waits for the bar's question:
    /// the document is shown and asks. Returns true when the close waits.
    pub(super) fn library_close_waits(&mut self, ctx: &egui::Context, doc: u64) -> bool {
        let dir = self.lib.dir.clone();
        if !store_ops::library_edit_of(&self.ws, &dir, doc).is_some_and(|e| e.changed) {
            return false;
        }
        let mut st = bar_state(ctx, doc);
        st.ask_close = true;
        put_bar_state(ctx, doc, st);
        self.open_doc(doc);
        true
    }

    /// The Library bar above library document `doc`, drawn by the editor. Returns true when the bar
    /// closed the document (the editor is then not drawn).
    pub(super) fn library_edit_bar(&mut self, ui: &mut egui::Ui, doc: u64) -> bool {
        let dir = self.lib.dir.clone();
        let Some(edit) = store_ops::library_edit_of(&self.ws, &dir, doc) else {
            return false;
        };
        let ctx = ui.ctx().clone();
        let mut st = bar_state(&ctx, doc);
        let mut cmd: Option<Cmd> = None;
        egui::Frame::default()
            .fill(pal::PANEL_TITLE)
            .inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(ui_kit::title_text(format!("Editing library item {} ({})", edit.item, type_label(edit.kind))));
                    if edit.changed {
                        ui.weak("changed, not saved");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui_kit::bordered_button(ui, "Close", 60.0).on_hover_text("Close the item").clicked() {
                            cmd = Some(Cmd::Close);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let save = ui_kit::bordered_button_enabled(ui, !edit.embedded, "Save", 70.0).on_hover_text("Write the changes into the library item");
                    let save = save.on_disabled_hover_text("Built in: duplicate it to edit");
                    if save.clicked() {
                        cmd = Some(Cmd::Save);
                    }
                    if ui_kit::bordered_button(ui, "Save As...", 90.0)
                        .on_hover_text("Save a copy as a new library item")
                        .clicked()
                    {
                        cmd = Some(Cmd::StartSaveAs);
                    }
                    if edit.embedded {
                        ui.weak("Built in: duplicate it to edit");
                    }
                });
                if let Some(text) = st.save_as.as_mut() {
                    ui.horizontal(|ui| {
                        ui.label("New name");
                        ui.add(egui::TextEdit::singleline(text).desired_width(220.0));
                        if ui_kit::bordered_button(ui, "OK", 50.0).clicked() {
                            cmd = Some(Cmd::SaveAs(text.clone()));
                        }
                        if ui_kit::bordered_button(ui, "Cancel", 60.0).clicked() {
                            cmd = Some(Cmd::CancelSaveAs);
                        }
                    });
                }
                if st.ask_close {
                    ui.horizontal(|ui| {
                        ui.label(format!("'{}' has changes that are not in the library.", edit.item));
                        if ui_kit::bordered_button_enabled(ui, !edit.embedded, "Save", 60.0).clicked() {
                            cmd = Some(Cmd::SaveAndClose);
                        }
                        if ui_kit::bordered_button(ui, "Discard", 70.0).clicked() {
                            cmd = Some(Cmd::Discard);
                        }
                        if ui_kit::bordered_button(ui, "Cancel", 60.0).clicked() {
                            cmd = Some(Cmd::CancelClose);
                        }
                    });
                }
                if let Some(m) = &st.msg {
                    ui.weak(m.as_str());
                }
            });

        let mut closed = false;
        match cmd {
            Some(Cmd::Save) => match store_ops::save_library_edit(&mut self.ws, &dir, doc, None) {
                Ok(n) => {
                    st.ask_close = false;
                    st.msg = Some(format!("Saved '{n}' to the library"));
                }
                Err(e) => st.msg = Some(e),
            },
            Some(Cmd::StartSaveAs) => st.save_as = Some(format!("{} copy", edit.item)),
            Some(Cmd::SaveAs(name)) => match store_ops::save_library_edit(&mut self.ws, &dir, doc, Some(&name)) {
                Ok(n) => {
                    st.save_as = None;
                    st.ask_close = false;
                    st.msg = Some(format!("Saved as '{n}' in the library"));
                }
                Err(e) => st.msg = Some(e),
            },
            Some(Cmd::CancelSaveAs) => st.save_as = None,
            Some(Cmd::Close) => {
                if edit.changed {
                    st.ask_close = true;
                } else {
                    closed = true;
                }
            }
            Some(Cmd::SaveAndClose) => match store_ops::save_library_edit(&mut self.ws, &dir, doc, None) {
                Ok(_) => closed = true,
                Err(e) => {
                    st.ask_close = false;
                    st.msg = Some(e);
                }
            },
            Some(Cmd::Discard) => closed = true,
            Some(Cmd::CancelClose) => st.ask_close = false,
            None => {}
        }

        if closed {
            ctx.data_mut(|d| d.remove::<BarState>(bar_key(doc)));
            self.close_tab(doc);
            return true;
        }
        put_bar_state(&ctx, doc, st);
        false
    }
}
