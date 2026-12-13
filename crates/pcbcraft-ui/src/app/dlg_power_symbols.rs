//! Schematic toolbar > Power > Customize...: the power port symbols and the schematic directives. The window lists the
//! Power group's symbols (built-in, edited built-ins and user symbols) on the "Power Ports" tab, and the three directives
//! (Parameter Set, Generic No ERC, Differential Pair; built-in or edited) on the "Directives" tab. The selected symbol is
//! drawn on the symbol canvas (`sym_canvas`), with its properties and its own undo. The rules (names, the draft lists,
//! the sheets) are in `power_ports.rs`. OK saves `PowerPorts.json` (`Action::PowerSymbolsSave`); Cancel discards the draft.

use super::dialogs::DlgWin;
use super::sym_canvas::{self, CanvasOpts};
use super::toolbar::cmd_icons;
use super::view_lib_docs::WARN_COL;
use super::*;
use crate::model::{PowerStyle, SymbolDef};
use crate::power_ports::{self, Kind, RenameEnd};
use crate::sheet::draw::SchColors;
use crate::sheet::{sym_icon, Tool};
use crate::ui_kit::table::{self, ColumnDef};
use crate::ui_kit::{self, pal, Icon};

/// Width of the symbol list (left column) and of the fields and properties (right column), in points.
const LIST_W: f32 = 300.0;
const SIDE_W: f32 = 290.0;
/// The window's size: the default, and the least (the fixed columns, the canvas's least width and the margins, so
/// nothing is cut at it).
const SIZE: [f32; 2] = [1000.0, 640.0];
const MIN_W: f32 = 960.0;
const MIN_H: f32 = 480.0;
/// The height of the footer (the button row, the message beside the buttons); fixed, so the columns above never move.
const FOOT_H: f32 = 40.0;
/// The space the separators and the item spacing take between the three columns, and the canvas least width.
const COLUMN_GAPS: f32 = 64.0;
const CANVAS_MIN_W: f32 = 260.0;

/// The Name field's id (Rename focuses it).
fn name_id() -> egui::Id {
    egui::Id::new("power_symbols_name")
}

/// The id of the in-place name field of a list row (double click to rename).
fn rename_id() -> egui::Id {
    egui::Id::new("power_symbols_rename")
}

/// The styles of a power symbol, with their labels in the Power style drop-down.
const STYLES: [(PowerStyle, &str); 3] = [(PowerStyle::Ground, "Ground"), (PowerStyle::Power, "Power"), (PowerStyle::Port, "Port")];

/// The two tabs of the window: the power port symbols, and the schematic directives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Power,
    Directives,
}

/// The tabs' labels, in the order of `Tab`.
const TABS: [&str; 2] = ["Power Ports", "Directives"];

/// Whether the tab offers New and Duplicate: only the power ports are made by hand (the directives are the three built-in
/// ones, edited in place).
pub(super) fn adds_allowed(tab: Tab) -> bool {
    tab == Tab::Power
}

/// The dialog's state while it is open.
#[derive(Clone, Debug)]
pub(super) struct PowerDlg {
    /// The tab shown: the power ports or the directives.
    pub tab: Tab,
    /// The user power symbols as edited so far (overrides of built-ins and new ones). OK saves them.
    pub draft: Vec<SymbolDef>,
    /// The built-in power ports the user hid from the list and the toolbar. OK saves them.
    pub hidden: Vec<String>,
    /// The directives as edited so far (an edited directive replaces its built-in drawing). OK saves them.
    pub dirs: Vec<SymbolDef>,
    /// The name of the selected symbol's entry in `draft` (its built-in name when it has none), kept in step with `work`.
    pub origin: String,
    /// The selected symbol, as it is being drawn.
    pub work: SymbolDef,
    pub undo: Vec<SymbolDef>,
    pub redo: Vec<SymbolDef>,
    /// The Name field's text until it is committed (Enter or losing focus).
    pub name_buf: String,
    /// The working copy as the last frame left it: a frame that changes it makes an undo step (see `track`).
    pub snap: SymbolDef,
    /// Whether the last frame changed the working copy and the change is still being made (a drag, typing), so the
    /// next change joins the same undo step.
    pub pending: bool,
    /// The last refusal (a name in use, a blank name), shown under the fields.
    pub msg: String,
    /// The row being renamed in place (its name in the list, and the text typed so far).
    pub rename: Option<(String, String)>,
}

impl PowerDlg {
    /// The dialog for the user symbols `user` and the hidden built-ins `hidden`, with the first power port of the
    /// group selected.
    pub(super) fn open(user: &[SymbolDef], hidden: &[String], dirs: &[SymbolDef]) -> PowerDlg {
        let mut d = PowerDlg {
            tab: Tab::Power,
            draft: user.to_vec(),
            hidden: hidden.to_vec(),
            dirs: dirs.to_vec(),
            origin: String::new(),
            name_buf: String::new(),
            work: power_ports::new_symbol(&[]),
            undo: vec![],
            redo: vec![],
            snap: power_ports::new_symbol(&[]),
            pending: false,
            msg: String::new(),
            rename: None,
        };
        d.select_first();
        d
    }

    /// The symbols of the tab shown: the Power group's (the hidden built-ins left out), or the three directives.
    fn list(&self) -> Vec<SymbolDef> {
        match self.tab {
            Tab::Power => power_ports::shown(&self.draft, &self.hidden),
            Tab::Directives => power_ports::directive_list(&self.dirs),
        }
    }

    /// Selects the first symbol of the tab shown.
    fn select_first(&mut self) {
        let first = self.list().first().map(|d| d.name.clone()).unwrap_or_default();
        self.select(&first);
    }

    /// Shows another tab: its first symbol is selected. The undo steps of the old symbol go with it.
    fn switch_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.select_first();
        }
    }

    /// Selects the symbol called `name` in the list. The undo steps are the symbol's own, so they are dropped.
    fn select(&mut self, name: &str) {
        if let Some(d) = self.list().into_iter().find(|d| d.name == name) {
            self.origin = d.name.clone();
            self.name_buf = d.name.clone();
            self.work = d;
            power_ports::normalize(&mut self.work, false);
            self.undo.clear();
            self.redo.clear();
            self.snap = self.work.clone();
            self.pending = false;
            self.rename = None;
        }
    }

    /// Makes the changes of the frame that just ran undo steps. A frame that changed the working copy pushes the copy
    /// as it was before the frame, unless the frame before changed it too (a drag, or typing, is one step). A frame
    /// without a change ends the step once the pointer and the keyboard are let go (`settled`).
    fn track(&mut self, settled: bool) {
        if self.work != self.snap {
            if !self.pending {
                self.undo.push(self.snap.clone());
                self.redo.clear();
            }
            self.pending = true;
        } else if settled {
            self.pending = false;
        }
        self.snap = self.work.clone();
    }

    /// Ctrl+Z (`redo` false) or Ctrl+Y: moves the working copy one step back or forward.
    fn undo_step(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(prev) = from.pop() {
            to.push(std::mem::replace(&mut self.work, prev));
            self.name_buf = self.work.name.clone();
            self.snap = self.work.clone();
            self.pending = false;
        }
    }

    /// Writes the working copy into the draft of its tab (see `power_ports::sync`).
    fn sync(&mut self) {
        self.origin = match self.tab {
            Tab::Power => power_ports::sync(&mut self.draft, &self.origin, &self.work),
            Tab::Directives => power_ports::sync_directive(&mut self.dirs, &self.origin, &self.work),
        };
    }
}

/// Arms the placement of the power port `def` (named `name`) on `sheet`: the sheet takes the symbol (its copy is
/// replaced when it differs, so a placed port has the drawing of the editor), the tool places it, and the net is the
/// symbol's default net.
pub(super) fn arm_placement(sheet: &mut crate::model::Sheet, st: &mut crate::sheet::SheetState, name: &'static str, def: &SymbolDef) {
    if sheet.symbols.get(name) != Some(def) {
        sheet.symbols.insert(name.to_string(), def.clone());
    }
    st.set_tool(Tool::Place(name));
    st.place_value = Some(def.default_value.clone());
    // Show name off: the port is placed without its net name (the part's hide flag).
    st.place_hide_net_name = def.show_name_off;
}

/// The label of a power style in the drop-down.
fn style_label(s: Option<PowerStyle>) -> &'static str {
    STYLES.iter().find(|(p, _)| Some(*p) == s).map_or("None", |(_, l)| l)
}

/// The canvas key of the selected symbol (its own view and selection on the canvas).
fn canvas_key(origin: &str) -> String {
    format!("power_symbol:{origin}")
}

impl WorkbenchApp {
    /// Schematic toolbar > Power > Customize...: opens the power port symbols, as saved in the library folder.
    pub(super) fn open_power_symbols_dialog(&mut self) {
        self.sync_power_ports();
        self.dialog = Some(Dialog::PowerSymbols(Box::new(PowerDlg::open(
            &self.power_user,
            &self.power_hidden,
            &self.power_dirs,
        ))));
    }

    /// Opens the window on its Directives tab (the Directives group's Customize...).
    pub(super) fn open_directives_dialog(&mut self) {
        self.open_power_symbols_dialog();
        if let Some(Dialog::PowerSymbols(d)) = self.dialog.as_mut() {
            d.switch_tab(Tab::Directives);
        }
    }

    /// Places the power port `name`: the symbol the sheet copies (the user symbol of that name, else the built-in one), with
    /// its default net. The sheet keeps the drawing it places, so a placed port keeps its look.
    pub(super) fn place_power(&mut self, name: &'static str) {
        self.sync_power_ports();
        let Some(def) = power_ports::resolve(name, &self.power_user) else {
            self.status = format!("{name} is not a power port");
            return;
        };
        self.with_sheet(|sheet, st| {
            arm_placement(sheet, st, name, &def);
            false
        });
    }

    /// Reloads the user power symbols when the library folder changed (or they were never read).
    pub(super) fn sync_power_ports(&mut self) {
        let dir = self.lib.dir.clone();
        if self.power_dir.as_deref() == Some(dir.as_path()) {
            return;
        }
        let (stored, msgs) = power_ports::load(&dir);
        power_ports::set_directives(&stored.directives);
        self.power_user = stored.symbols;
        self.power_hidden = stored.hidden;
        self.power_dirs = stored.directives;
        self.power_dir = Some(dir);
        if let Some(m) = msgs.first() {
            self.status = m.clone();
        }
    }

    /// OK of the dialog: saves the user power symbols and the hidden built-ins, and gives the open sheets' copies the
    /// new drawings.
    pub(super) fn save_power_symbols(&mut self, draft: Vec<SymbolDef>, hidden: Vec<String>, dirs: Vec<SymbolDef>) {
        let dir = self.lib.dir.clone();
        let mut draft = draft;
        draft.iter_mut().for_each(|d| power_ports::normalize(d, true));
        let mut dirs = dirs;
        dirs.iter_mut().for_each(power_ports::bring_pin_to_origin);
        let stored = power_ports::Stored {
            symbols: draft,
            hidden,
            directives: dirs,
        };
        if let Err(e) = power_ports::save(&dir, &stored) {
            self.status = e;
            return;
        }
        power_ports::set_directives(&stored.directives);
        let before = power_ports::power_symbols(&self.power_user);
        let after = power_ports::power_symbols(&stored.symbols);
        let names = power_ports::changed_names(&before, &after);
        for id in power_ports::refresh_sheets(&mut self.ws, &after, &names) {
            if let Some(st) = self.states.get_mut(&id) {
                st.modified = true;
            }
        }
        self.power_user = stored.symbols;
        self.power_hidden = stored.hidden;
        self.power_dirs = stored.directives;
        self.power_dir = Some(dir);
        self.status = "Power port symbols saved".into();
    }

    pub(super) fn power_symbols_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::PowerSymbols(d) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let mut keep = true;
        undo_keys(ctx, d);
        // Escape cancels an in-place rename; it closes the window only when no rename is open.
        let esc = d.rename.is_none();
        DlgWin::new("Power Ports & Directives", shot)
            .size(SIZE)
            .min_size([MIN_W, MIN_H])
            .embedded_size(SIZE)
            .esc(esc)
            .show(ctx, |ui| {
                keep = dialog_body(ui, d, acts);
            });
        keep
    }
}

/// Ctrl/Cmd+Z and Ctrl/Cmd+Y step the working copy back and forward. The window keeps them: the schematic's undo does
/// not run while it is open. Runs before the window's content, so a step is not taken for a change of the frame.
fn undo_keys(ctx: &egui::Context, d: &mut PowerDlg) {
    let (undo, redo) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z),
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y),
        )
    });
    if undo {
        d.undo_step(false);
    } else if redo {
        d.undo_step(true);
    }
}

/// The window's content: the footer (the message and OK/Cancel) at a fixed height at the bottom, then the three
/// columns in what is left. Returns false when OK or Cancel was pressed. The footer's rect is kept in the context
/// (`FOOTER_RECT_KEY`), so a test can check that it does not move from frame to frame.
pub(super) fn dialog_body(ui: &mut egui::Ui, d: &mut PowerDlg, acts: &mut Vec<Action>) -> bool {
    let mut keep = true;
    // One row: the message on the left, OK and Cancel on the right. Not `dialog_labels_enabled`: in a dialog that
    // pads the row down to the bottom of what is left, which here is the whole panel.
    let foot = egui::TopBottomPanel::bottom("power_symbols_foot")
        .resizable(false)
        .exact_height(FOOT_H)
        .show_inside(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let w = ui_kit::fit_btn_width(ui, &["OK", "Cancel"]);
                if ui_kit::bordered_button_enabled(ui, true, "Cancel", w).clicked() {
                    keep = false;
                }
                if ui_kit::bordered_button_enabled(ui, true, "OK", w).clicked() {
                    acts.push(Action::PowerSymbolsSave(d.draft.clone(), d.hidden.clone(), d.dirs.clone()));
                    keep = false;
                }
                if !d.msg.is_empty() {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.colored_label(WARN_COL, d.msg.clone());
                    });
                }
            });
        });
    ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new(FOOTER_RECT_KEY), foot.response.rect));
    egui::CentralPanel::default().show_inside(ui, |ui| {
        let h = ui.available_height();
        // Fixed-width list and properties; the canvas takes the rest of the width.
        let canvas_w = (ui.available_width() - LIST_W - SIDE_W - COLUMN_GAPS).max(CANVAS_MIN_W);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(LIST_W);
                list_column(ui, d);
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(canvas_w);
                let key = canvas_key(&d.origin);
                if let Some(e) = sym_canvas::show_with(ui, &key, &mut d.work, CanvasOpts::SINGLE) {
                    d.msg = e;
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(SIDE_W);
                side_column(ui, d, h);
            });
        });
        d.sync();
        let settled = !ui.ctx().is_using_pointer() && !ui.ctx().wants_keyboard_input();
        d.track(settled);
    });
    keep
}

/// The context key of the footer's rect (see `dialog_body`).
pub(super) const FOOTER_RECT_KEY: &str = "power_symbols_footer_rect";

/// The left column: the two tabs, then New and Duplicate (power ports only), Restore defaults, then the table of the
/// symbols of the tab (Name, Kind, and the X of each row: delete, reset or hide). A double click renames a power port in
/// place. The table fills the column down to the bottom.
fn list_column(ui: &mut egui::Ui, d: &mut PowerDlg) {
    ui.set_width(LIST_W);
    let mut idx = match d.tab {
        Tab::Power => 0,
        Tab::Directives => 1,
    };
    if ui_kit::segmented(ui, &TABS, &mut idx) {
        d.switch_tab(if idx == 0 { Tab::Power } else { Tab::Directives });
    }
    ui.add_space(4.0);
    let tab = d.tab;
    let list = d.list();
    ui.horizontal(|ui| {
        if ui_kit::fit_button_enabled(ui, adds_allowed(tab), "New", &NEW_BUTTONS).clicked() {
            let n = power_ports::new_symbol(&list);
            d.draft.push(n.clone());
            d.select(&n.name);
        }
        if ui_kit::fit_button_enabled(ui, adds_allowed(tab), "Duplicate", &NEW_BUTTONS).clicked() {
            let dup = power_ports::duplicate(&list, &d.work);
            d.draft.push(dup.clone());
            d.select(&dup.name);
        }
        // Restore defaults: the hidden built-ins listed again (power ports), or every directive built in again.
        let restorable = match tab {
            Tab::Power => !d.hidden.is_empty(),
            Tab::Directives => !d.dirs.is_empty(),
        };
        if ui_kit::small_bordered_button_enabled(ui, restorable, "Restore defaults").clicked() {
            match tab {
                Tab::Power => power_ports::restore_defaults(&mut d.hidden),
                Tab::Directives => {
                    d.dirs.clear();
                    let name = d.origin.clone();
                    d.select(&name);
                }
            }
        }
    });
    ui.add_space(6.0);

    // The rows: name, kind, and the X (its tip says what it does).
    let kinds: Vec<Kind> = list
        .iter()
        .map(|s| match tab {
            Tab::Power => power_ports::kind_of(&s.name, &d.draft),
            Tab::Directives => power_ports::directive_kind(&s.name, &d.dirs),
        })
        .collect();
    let names: Vec<String> = list.iter().map(|s| s.name.clone()).collect();
    let mut sel: Option<usize> = names.iter().position(|n| *n == d.origin);
    let defs = [
        ColumnDef::new("name", "Name", true, 170.0),
        ColumnDef::new("kind", "Kind", true, 90.0),
        ColumnDef::new("x", "", true, 28.0),
    ];

    let mut rename = d.rename.take();
    let mut delete: Option<usize> = None;
    let mut start_rename: Option<usize> = None;
    let mut commit: Option<(String, String)> = None;
    let mut cancel = false;
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let th = ui.available_height().max(60.0);
    let weak = ui.visuals().weak_text_color();
    let table_id = match tab {
        Tab::Power => "power_symbols",
        Tab::Directives => "power_directives",
    };
    let changed = {
        let mut cell = |ui: &mut egui::Ui, n: usize, cid: &str, rect: egui::Rect, on: bool| {
            let name = &names[n];
            match cid {
                "name" => {
                    if rename.as_ref().is_some_and(|(r, _)| r == name) {
                        let Some((_, buf)) = rename.as_mut() else { return };
                        let edit = ui.put(rect.shrink2(egui::vec2(2.0, 1.0)), egui::TextEdit::singleline(buf).id(rename_id()));
                        match power_ports::rename_end(enter, escape, edit.lost_focus()) {
                            RenameEnd::Commit => commit = Some((name.clone(), buf.clone())),
                            RenameEnd::Cancel => cancel = true,
                            RenameEnd::Keep => {}
                        }
                    } else {
                        // The symbol's own icon (16 px) before its name, in its icon colour (white on the selected row).
                        let icon = egui::Rect::from_min_size(rect.min + egui::vec2(4.0, (rect.height() - 16.0) / 2.0), egui::vec2(16.0, 16.0));
                        let shown = if list[n].name == d.work.name { &d.work } else { &list[n] };
                        if on {
                            sym_icon::paint_symbol_icon_in(ui.painter(), icon, shown, egui::Color32::WHITE);
                        } else {
                            sym_icon::paint_symbol_icon(ui.painter(), icon, shown, cmd_icons::RED);
                        }
                        let text = egui::Rect::from_min_max(egui::pos2(rect.min.x + 24.0, rect.min.y), rect.max);
                        table::clipped_cell(ui, text, name, if on { egui::Color32::WHITE } else { pal::TEXT });
                    }
                }
                "kind" => {
                    let k = match kinds[n] {
                        Kind::Builtin => "built-in",
                        Kind::Edited => "edited",
                        Kind::User => "user",
                    };
                    table::clipped_cell(ui, rect, k, if on { egui::Color32::WHITE } else { weak });
                }
                _ => {
                    // A built-in directive has nothing to reset: its X is left out.
                    let tip = match (tab, kinds[n]) {
                        (Tab::Directives, Kind::Edited) => "Reset to built-in",
                        (Tab::Directives, _) => return,
                        (Tab::Power, Kind::Builtin) => "Hide",
                        (Tab::Power, Kind::Edited) => "Reset to built-in",
                        (Tab::Power, Kind::User) => "Delete",
                    };
                    // ICON: a dedicated delete glyph; the close cross stands in for it.
                    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
                    let resp = ui.interact(r, egui::Id::new((table_id, n)), egui::Sense::click()).on_hover_text(tip);
                    ui_kit::paint_icon(ui.painter(), r, Icon::Close);
                    if resp.clicked() {
                        delete = Some(n);
                    }
                }
            }
        };
        let mut on_row = |n: usize, resp: &egui::Response| {
            if resp.double_clicked() && tab == Tab::Power {
                start_rename = Some(n);
            }
        };
        table::cell_table(ui, table_id, &defs, names.len(), &mut sel, table::TextOpts::filling(th), &mut cell, &mut on_row)
    };
    d.rename = rename;

    if cancel {
        d.rename = None;
    }
    if let Some((from, typed)) = commit {
        d.rename = None;
        match power_ports::rename_commit(&list, &from, &typed) {
            Ok(Some(new)) if from == d.origin => {
                d.work.name = new;
                d.sync();
                d.name_buf = d.work.name.clone();
                d.msg.clear();
            }
            Ok(_) => {}
            Err(e) => d.msg = e,
        }
    }
    if let Some(n) = start_rename {
        d.select(&names[n]);
        d.rename = Some((names[n].clone(), names[n].clone()));
        ui.memory_mut(|m| m.request_focus(rename_id()));
    } else if changed {
        if let Some(n) = sel {
            if names[n] != d.origin {
                d.select(&names[n]);
            }
        }
    }
    if let Some(n) = delete {
        let name = names[n].clone();
        match tab {
            Tab::Power => power_ports::delete_row(&mut d.draft, &mut d.hidden, &name),
            Tab::Directives => d.dirs.retain(|x| x.name != name),
        }
        d.rename = None;
        d.msg.clear();
        // The row stays selected when it is still listed (a reset built-in); else the first symbol is.
        let shown: Vec<String> = d.list().into_iter().map(|s| s.name).collect();
        let next = if shown.contains(&name) {
            name
        } else {
            shown.first().cloned().unwrap_or_default()
        };
        d.select(&next);
        d.sync();
    }
}

/// The labels that share one width in the list's button row.
const NEW_BUTTONS: [&str; 2] = ["New", "Duplicate"];

/// The right column: the symbol's fields (Name; on the Power Ports tab also the Power style and the Default net) and the
/// properties of the canvas selection.
fn side_column(ui: &mut egui::Ui, d: &mut PowerDlg, h: f32) {
    ui.set_width(SIDE_W);
    ui.label(ui_kit::bold_text("Symbol"));
    let kind = match d.tab {
        Tab::Power => match power_ports::kind_of(&d.origin, &d.draft) {
            Kind::Builtin => "Built-in power port",
            Kind::Edited => "Built-in power port, edited",
            Kind::User => "User power symbol",
        },
        Tab::Directives => match power_ports::directive_kind(&d.origin, &d.dirs) {
            Kind::Edited => "Built-in directive, edited",
            _ => "Built-in directive",
        },
    };
    ui.weak(kind);
    ui.add_space(4.0);
    icon_preview(ui, &d.work);
    icon_rows(ui, &mut d.work);
    ui.add_space(4.0);

    if d.tab == Tab::Directives {
        // A directive keeps its name: its kind is its name.
        ui_kit::prop_row(ui, "Name", |ui| {
            ui.label(d.work.name.clone());
        });
    } else {
        power_name_field(ui, d);
        power_style_and_net(ui, d);
    }

    ui.add_space(8.0);
    egui::ScrollArea::vertical()
        .id_salt("power_symbols_props")
        .max_height(h - 150.0)
        .show(ui, |ui| {
            let key = canvas_key(&d.origin);
            if let Some(e) = sym_canvas::props(ui, &key, &mut d.work) {
                d.msg = e;
            }
        });
}

/// The Name field of a power port: committed on Enter or on leaving it, checked against the other symbols.
fn power_name_field(ui: &mut egui::Ui, d: &mut PowerDlg) {
    let mut lost = false;
    ui_kit::prop_row(ui, "Name", |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut d.name_buf).id(name_id()).desired_width(120.0));
        lost = r.lost_focus();
    });
    if lost {
        let new = d.name_buf.trim().to_string();
        if new != d.work.name {
            match power_ports::name_free(&d.list(), &new, &d.work.name) {
                Ok(()) => {
                    d.work.name = new;
                    d.msg.clear();
                }
                Err(e) => d.msg = e,
            }
        }
        d.name_buf = d.work.name.clone();
    }
}

/// The Power style drop-down and the Default net of a power port (one undo step each).
fn power_style_and_net(ui: &mut egui::Ui, d: &mut PowerDlg) {
    let mut picked = None;
    ui_kit::prop_row(ui, "Power style", |ui| {
        ui_kit::combo(ui, "power_symbol_style", style_label(d.work.power), ui_kit::ComboW::Medium, |ui| {
            for (s, label) in STYLES {
                if ui.selectable_label(d.work.power == Some(s), label).clicked() {
                    picked = Some(s);
                }
            }
        });
    });
    if let Some(s) = picked {
        d.work.power = Some(s);
    }

    // The net name is typed straight into the working copy (its typing is one undo step, see `track`).
    ui_kit::prop_row(ui, "Default net", |ui| {
        ui.add(egui::TextEdit::singleline(&mut d.work.default_value).desired_width(120.0));
    });

    look_rows(ui, d);
}

/// The tool-bar icon of the symbol as it is being drawn: a 48 px and a 16 px box side by side, on the paper colour.
fn icon_preview(ui: &mut egui::Ui, def: &SymbolDef) {
    let paper = SchColors::new(&crate::model::Sheet::default()).paper;
    ui_kit::prop_row(ui, "Tool-bar icon", |ui| {
        for side in [48.0_f32, 16.0] {
            let (r, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, paper);
            ui.painter()
                .rect_stroke(r, 2.0, egui::Stroke::new(1.0_f32, pal::BORDER), egui::StrokeKind::Inside);
            sym_icon::paint_symbol_icon(ui.painter(), r, def, cmd_icons::RED);
            if side == 48.0 {
                ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new(ICON_PREVIEW_RECT_KEY), r));
            }
        }
    });
}

/// The look of the symbol's tool-bar icon (power ports and directives): its texts shown or not, and its colour. The
/// preview above, the table and the tool bar follow the working copy.
fn icon_rows(ui: &mut egui::Ui, def: &mut SymbolDef) {
    ui_kit::prop_row(ui, "Icon texts", |ui| {
        let r = ui.checkbox(&mut def.icon.texts, "Icon shows texts");
        ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new(ICON_TEXTS_RECT_KEY), r.rect));
    });
    ui_kit::prop_row(ui, "Icon colour", |ui| sym_canvas::colour_row(ui, &mut def.icon.color, cmd_icons::RED));
}

/// The context keys of the rects of the "Icon shows texts" box and of the 48 px icon preview (for the tests).
pub(super) const ICON_TEXTS_RECT_KEY: &str = "power_symbols_icon_texts_rect";
pub(super) const ICON_PREVIEW_RECT_KEY: &str = "power_symbols_icon_preview_rect";

/// The look of the placed port: the line width and colour, the show-name flag and the name colour. Each change is one
/// undo step (see `dialog_body`'s working copy).
fn look_rows(ui: &mut egui::Ui, d: &mut PowerDlg) {
    let default_red = SchColors::new(&crate::model::Sheet::default()).power;
    let mut width = power_ports::line_width(&d.work);
    ui_kit::prop_row(ui, "Line width", |ui| sym_canvas::width_row(ui, &mut width));
    if width != power_ports::line_width(&d.work) {
        power_ports::set_line_width(&mut d.work, width);
    }
    ui_kit::prop_row(ui, "Line colour", |ui| sym_canvas::colour_row(ui, &mut d.work.line_color, default_red));
    let mut shown = !d.work.show_name_off;
    ui_kit::prop_row(ui, "Show name", |ui| ui.checkbox(&mut shown, "On the sheet"));
    d.work.show_name_off = !shown;
    let mut name_colour = power_ports::name_colour(&d.work);
    ui_kit::prop_row(ui, "Name colour", |ui| sym_canvas::colour_row(ui, &mut name_colour, default_red));
    if name_colour != power_ports::name_colour(&d.work) {
        power_ports::set_name_colour(&mut d.work, name_colour);
    }
}

#[cfg(test)]
/// A text as the user draws one in a directive (directives have no text of their own): for the tests.
fn user_text() -> SymGraphic {
    SymGraphic::Text {
        pos: [6.0, -11.25],
        text: "Note".into(),
        size: 8.0,
        align: crate::model::TextAlign::LeftCenter,
        style: None,
        part: 0,
        rot: 0,
        upright: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::builtin_symbol;
    use crate::sheet::obj_directive::builtin_def;

    #[test]
    fn selecting_a_builtin_shows_its_drawing_and_kind() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        assert_eq!(d.origin, "Ground Port");
        d.select("Earth Port");
        assert_eq!(d.work, builtin_symbol("Earth Port").unwrap());
        assert_eq!(power_ports::kind_of(&d.origin, &d.draft), Kind::Builtin);
    }

    #[test]
    fn an_edit_is_undone_and_redone_and_kept_in_the_draft() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        let before = d.work.clone();
        d.work.default_value = "+3V3".into();
        d.track(true);
        d.sync();
        assert_eq!(power_ports::kind_of("Ground Port", &d.draft), Kind::Edited);
        d.undo_step(false);
        assert_eq!(d.work, before);
        d.sync();
        assert!(d.draft.is_empty(), "back to the built-in drawing: no override");
        d.undo_step(true);
        assert_eq!(d.work.default_value, "+3V3");
        d.sync();
        assert_eq!(d.draft.len(), 1);
    }

    #[test]
    fn a_new_symbol_with_a_circle_is_listed_and_selected() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        let n = power_ports::new_symbol(&d.list());
        d.draft.push(n.clone());
        d.select(&n.name);
        d.work.graphics.push(SymGraphic::Circle {
            c: [0.0, -5.0],
            r: 3.0,
            filled: false,
            style: SymStyle::default(),
        });
        d.sync();
        assert_eq!(d.origin, "New Power Port");
        assert_eq!(power_ports::kind_of(&d.origin, &d.draft), Kind::User);
        // The line, the net name text, the circle.
        assert_eq!(d.draft[0].graphics.len(), 3);
        assert_eq!(d.list().last().unwrap().name, "New Power Port");
    }

    #[test]
    fn style_labels_follow_the_power_style() {
        assert_eq!(style_label(Some(PowerStyle::Ground)), "Ground");
        assert_eq!(style_label(None), "None");
    }

    #[test]
    fn placing_a_user_symbol_arms_the_sheet_with_its_drawing_and_net() {
        let mut user = power_ports::new_symbol(&[]);
        user.name = "VBUS".into();
        user.default_value = "VBUS".into();
        let mut sheet = crate::model::Sheet::default();
        let mut st = crate::sheet::SheetState::new();
        arm_placement(&mut sheet, &mut st, "VBUS", &user);
        assert_eq!(st.tool, Tool::Place("VBUS"));
        assert_eq!(sheet.symbols["VBUS"], user, "the sheet carries the symbol the part is placed from");
        assert_eq!(st.place_value.as_deref(), Some("VBUS"), "the default net");
        assert!(!st.place_hide_net_name);
        // an edited built-in replaces the sheet's copy of the built-in
        let mut gnd = builtin_symbol("Ground Port").unwrap();
        gnd.default_value = "PGND".into();
        arm_placement(&mut sheet, &mut st, "Ground Port", &gnd);
        assert_eq!(sheet.symbols["Ground Port"], gnd);
        assert_eq!(st.place_value.as_deref(), Some("PGND"));
    }

    #[test]
    fn hidden_builtins_are_not_listed_and_restore_brings_them_back() {
        let hidden = vec!["Ground Port".to_string(), "Earth Port".to_string()];
        let d = PowerDlg::open(&[], &hidden, &[]);
        assert_eq!(d.origin, "Power Port", "the first listed symbol is selected");
        let names: Vec<String> = d.list().into_iter().map(|s| s.name).collect();
        assert!(!names.contains(&"Ground Port".to_string()));
        assert!(!names.contains(&"Earth Port".to_string()));
        assert_eq!(names.len(), power_ports::builtin_names().len() - 2);
        // Restore defaults: the built-ins are all listed again
        let mut d = d;
        power_ports::restore_defaults(&mut d.hidden);
        assert_eq!(d.list().len(), power_ports::builtin_names().len());
    }

    #[test]
    fn a_hidden_builtin_with_a_drawing_stays_listed_and_reset_selects_it() {
        let mut edited = builtin_symbol("Earth Port").unwrap();
        edited.default_value = "EARTH".into();
        // an edited built-in is never hidden (hiding applies to the plain one), so the list has it
        let mut d = PowerDlg::open(std::slice::from_ref(&edited), &[], &[]);
        d.select("Earth Port");
        assert_eq!(d.work.default_value, "EARTH", "the edited drawing is listed");
        // Delete on an edited row resets it: the row stays, back to the built-in drawing
        power_ports::delete_row(&mut d.draft, &mut d.hidden, "Earth Port");
        assert!(d.draft.is_empty());
        assert!(d.list().iter().any(|s| s.name == "Earth Port"), "a reset built-in is still listed");
    }

    #[test]
    fn a_double_click_rename_applies_to_the_selected_symbol_and_is_checked() {
        let mut user = power_ports::new_symbol(&[]);
        user.name = "VBUS".into();
        let mut d = PowerDlg::open(&[user], &[], &[]);
        d.select("VBUS");
        d.rename = Some(("VBUS".into(), "VBUS".into()));
        // the same validation as the rename field: a built-in name is refused, the symbol keeps its name
        assert!(power_ports::rename_commit(&d.list(), "VBUS", "Earth Port").is_err());
        assert_eq!(d.origin, "VBUS");
        // a fine name is taken
        assert_eq!(power_ports::rename_commit(&d.list(), "VBUS", "VCC_IN"), Ok(Some("VCC_IN".into())));
    }

    /// The footer keeps its rect frame after frame: the separator above the OK/Cancel row used to climb a little each
    /// repaint (a panel with no fixed height grew with its content). Runs the dialog's own body for 60 frames.
    #[test]
    fn the_footer_does_not_move_over_many_frames() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        let mut acts: Vec<Action> = vec![];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0], SIZE[1]));
        let mut rects: Vec<egui::Rect> = vec![];
        for _ in 0..60 {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        dialog_body(ui, &mut d, &mut acts);
                    });
                },
            );
            rects.push(ctx.data(|m| m.get_temp::<egui::Rect>(egui::Id::new(FOOTER_RECT_KEY))).expect("the footer rect"));
        }
        let first = rects[0];
        assert_eq!(first.height(), FOOT_H, "the footer has its fixed height");
        assert!(rects.iter().all(|r| *r == first), "the footer moved: {:?} .. {:?}", first, rects.last());
        assert!(acts.is_empty(), "no button was pressed");
    }

    /// Runs the dialog for one frame with `events`.
    fn frame(ctx: &egui::Context, d: &mut PowerDlg, events: Vec<egui::Event>) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0], SIZE[1]));
        let mut acts: Vec<Action> = vec![];
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    dialog_body(ui, d, &mut acts);
                });
            },
        );
    }

    fn press(at: egui::Pos2, down: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: Default::default(),
        }
    }

    /// Drags with the left button from `a` to `b` in a few steps.
    fn drag(ctx: &egui::Context, d: &mut PowerDlg, a: egui::Pos2, b: egui::Pos2) {
        frame(ctx, d, vec![egui::Event::PointerMoved(a)]);
        frame(ctx, d, vec![press(a, true)]);
        for k in 1..=6 {
            let t = k as f32 / 6.0;
            frame(ctx, d, vec![egui::Event::PointerMoved(a + (b - a) * t)]);
        }
        frame(ctx, d, vec![press(b, false)]);
        frame(ctx, d, vec![]);
    }

    #[test]
    fn a_line_of_the_canvas_is_selected_moved_and_stretched_by_its_end_handle() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.select("Ground Port");
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let SymGraphic::Line { a, b, .. } = d.work.graphics[0].clone() else {
            panic!("the first bar is a line")
        };
        // Click on the bar: it is selected.
        let on_bar = crate::app::sym_canvas::test_screen(&ctx, &key, [a[0] + 4.0, a[1]]);
        frame(&ctx, &mut d, vec![egui::Event::PointerMoved(on_bar)]);
        frame(&ctx, &mut d, vec![press(on_bar, true)]);
        frame(&ctx, &mut d, vec![press(on_bar, false)]);
        frame(&ctx, &mut d, vec![]);
        assert_eq!(
            crate::app::sym_canvas::test_sel(&ctx, &key),
            vec![crate::app::sym_canvas_tools::Item::Graphic(0)]
        );
        // Selecting is not an edit: the built-in stays a plain built-in.
        assert_eq!(power_ports::kind_of(&d.origin, &d.draft), Kind::Builtin);
        // Drag its body 1 U down: the whole line moves.
        let to = crate::app::sym_canvas::test_screen(&ctx, &key, [a[0] + 4.0, a[1] + 10.0]);
        drag(&ctx, &mut d, on_bar, to);
        let SymGraphic::Line { a: a2, b: b2, .. } = d.work.graphics[0].clone() else {
            panic!()
        };
        assert_eq!((a2, b2), ([a[0], a[1] + 10.0], [b[0], b[1] + 10.0]), "the line moved");
        // Drag its right end handle 1 U to the right: only that end moves.
        let end = crate::app::sym_canvas::test_screen(&ctx, &key, b2);
        let to = crate::app::sym_canvas::test_screen(&ctx, &key, [b2[0] + 10.0, b2[1]]);
        drag(&ctx, &mut d, end, to);
        let SymGraphic::Line { a: a3, b: b3, .. } = d.work.graphics[0].clone() else {
            panic!()
        };
        assert_eq!((a3, b3), (a2, [b2[0] + 10.0, b2[1]]), "the end was stretched");
    }

    #[test]
    fn a_diagonal_line_is_picked_on_its_path_and_a_polyline_vertex_moves_alone() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        let n = power_ports::new_symbol(&d.list());
        d.draft.push(n.clone());
        d.select(&n.name);
        let st = SymStyle::default();
        d.work.graphics.push(SymGraphic::Line {
            a: [-40.0, -10.0],
            b: [-20.0, -30.0],
            stroke: crate::model::SymStroke::Line,
            style: st.clone(),
        });
        let pl = vec![[10.0, -10.0], [20.0, -20.0], [30.0, -20.0]];
        d.work.graphics.push(SymGraphic::Polyline {
            pts: pl.clone(),
            stroke: crate::model::SymStroke::Line,
            style: st,
        });
        let (li, pi) = (d.work.graphics.len() - 2, d.work.graphics.len() - 1);
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let at = |q: [f32; 2]| crate::app::sym_canvas::test_screen(&ctx, &key, q);
        let click = |ctx: &egui::Context, d: &mut PowerDlg, p: egui::Pos2| {
            frame(ctx, d, vec![egui::Event::PointerMoved(p)]);
            frame(ctx, d, vec![press(p, true)]);
            frame(ctx, d, vec![press(p, false)]);
            frame(ctx, d, vec![]);
        };
        // Inside the diagonal's box but away from the line: nothing is picked.
        click(&ctx, &mut d, at([-38.0, -28.0]));
        assert!(crate::app::sym_canvas::test_sel(&ctx, &key).is_empty());
        // On the line: it is picked.
        click(&ctx, &mut d, at([-30.0, -20.0]));
        assert_eq!(
            crate::app::sym_canvas::test_sel(&ctx, &key),
            vec![crate::app::sym_canvas_tools::Item::Graphic(li)]
        );
        // The polyline: picked on a segment, then its middle vertex dragged 1 U right: only that vertex moves.
        click(&ctx, &mut d, at([25.0, -20.0]));
        drag(&ctx, &mut d, at(pl[1]), at([pl[1][0], pl[1][1] - 10.0]));
        let SymGraphic::Polyline { pts, .. } = d.work.graphics[pi].clone() else {
            panic!()
        };
        assert_eq!(pts, vec![pl[0], [20.0, -30.0], pl[2]]);
        // Its first segment dragged 1 U down from its middle: that segment's two vertices move, the last one stays.
        drag(&ctx, &mut d, at([15.0, -20.0]), at([15.0, -10.0]));
        let SymGraphic::Polyline { pts: moved, .. } = d.work.graphics[pi].clone() else {
            panic!()
        };
        assert_eq!(moved, vec![[pts[0][0], pts[0][1] + 10.0], [pts[1][0], pts[1][1] + 10.0], pts[2]]);
    }

    #[test]
    fn copy_and_paste_events_duplicate_the_selection_and_escape_ends_it() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.select("Ground Port");
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let SymGraphic::Line { a, .. } = d.work.graphics[0].clone() else { panic!() };
        let on_bar = crate::app::sym_canvas::test_screen(&ctx, &key, [a[0] + 4.0, a[1]]);
        frame(&ctx, &mut d, vec![egui::Event::PointerMoved(on_bar)]);
        frame(&ctx, &mut d, vec![press(on_bar, true)]);
        frame(&ctx, &mut d, vec![press(on_bar, false)]);
        let n = d.work.graphics.len();
        // Cmd+C and Cmd+V as macOS sends them: clipboard events, not key presses.
        frame(&ctx, &mut d, vec![egui::Event::Copy]);
        frame(&ctx, &mut d, vec![egui::Event::Paste(String::new())]);
        assert_eq!(d.work.graphics.len(), n + 1, "the line was pasted");
        assert!(!crate::app::sym_canvas::test_sel(&ctx, &key).is_empty());
        // Escape over the canvas ends the selection.
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut d, vec![esc]);
        assert!(crate::app::sym_canvas::test_sel(&ctx, &key).is_empty());
    }

    #[test]
    fn a_port_with_its_name_off_is_armed_with_the_name_hidden() {
        let mut user = power_ports::new_symbol(&[]);
        user.name = "VBUS".into();
        user.show_name_off = true;
        let mut sheet = crate::model::Sheet::default();
        let mut st = crate::sheet::SheetState::new();
        arm_placement(&mut sheet, &mut st, "VBUS", &user);
        assert!(st.place_hide_net_name, "the placed part takes hide_net_name");
        // A plain symbol places with its name shown again.
        user.show_name_off = false;
        arm_placement(&mut sheet, &mut st, "VBUS", &user);
        assert!(!st.place_hide_net_name);
    }

    /// The look rows and the preview draw without a change of their own: opening the dialog on a built-in edits nothing.
    #[test]
    fn the_look_rows_and_the_icon_preview_do_not_edit_a_symbol_on_their_own() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        assert!(d.undo.is_empty(), "no undo step without a click");
        assert_eq!(power_ports::kind_of(&d.origin, &d.draft), Kind::Builtin);
        assert!(d.draft.is_empty());
    }

    /// The show-name option: unticked, the working copy's flag is set and placing it arms the hidden name.
    #[test]
    fn the_look_options_write_the_working_copy() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.select("Ground Port");
        assert!(!d.work.show_name_off);
        d.work.show_name_off = true;
        d.sync();
        assert_eq!(
            power_ports::kind_of("Ground Port", &d.draft),
            Kind::Edited,
            "a look option is an edit of the built-in"
        );
        power_ports::set_line_width(&mut d.work, Some(0.2));
        power_ports::set_name_colour(&mut d.work, Some([9, 9, 9, 255]));
        d.sync();
        let saved = d.draft.iter().find(|s| s.name == "Ground Port").unwrap();
        assert!(saved.show_name_off);
        assert_eq!(power_ports::line_width(saved), Some(0.2));
        assert_eq!(power_ports::name_colour(saved), Some([9, 9, 9, 255]));
    }

    #[test]
    fn the_directives_tab_lists_the_three_and_adds_nothing() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.switch_tab(Tab::Directives);
        let names: Vec<String> = d.list().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Parameter Set", "Generic No ERC", "Differential Pair"]);
        assert_eq!(d.origin, "Parameter Set", "the first directive is selected");
        assert!(!adds_allowed(Tab::Directives), "no New or Duplicate for directives");
        assert!(adds_allowed(Tab::Power));
        d.switch_tab(Tab::Power);
        assert_eq!(d.origin, "Ground Port", "the first power port is selected again");
    }

    #[test]
    fn a_directive_drawing_is_edited_in_the_directives_draft_only() {
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.switch_tab(Tab::Directives);
        d.select(power_ports::NO_ERC);
        d.work.graphics.pop();
        d.track(true);
        d.sync();
        assert_eq!(power_ports::directive_kind(power_ports::NO_ERC, &d.dirs), Kind::Edited);
        assert!(d.draft.is_empty(), "a power port list is untouched");
        d.undo_step(false);
        d.sync();
        assert!(d.dirs.is_empty(), "undone back to the built-in drawing: no override");
    }

    /// On the Directives tab, a line of the selected No ERC marker is picked on its path and dragged; the others stay.
    #[test]
    fn on_the_directives_tab_a_no_erc_line_is_selected_and_dragged() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.switch_tab(Tab::Directives);
        d.select(power_ports::NO_ERC);
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let SymGraphic::Line { a, b, .. } = d.work.graphics[0].clone() else {
            panic!("the first mark is a line")
        };
        // A point on the first line, away from the crossing at the origin.
        let p = [a[0] + (b[0] - a[0]) * 0.25, a[1] + (b[1] - a[1]) * 0.25];
        let on_line = crate::app::sym_canvas::test_screen(&ctx, &key, p);
        frame(&ctx, &mut d, vec![egui::Event::PointerMoved(on_line)]);
        frame(&ctx, &mut d, vec![press(on_line, true)]);
        frame(&ctx, &mut d, vec![press(on_line, false)]);
        frame(&ctx, &mut d, vec![]);
        assert_eq!(
            crate::app::sym_canvas::test_sel(&ctx, &key),
            vec![crate::app::sym_canvas_tools::Item::Graphic(0)]
        );
        // Drag it 10 U down: the line moves, the other one stays.
        let to = crate::app::sym_canvas::test_screen(&ctx, &key, [p[0], p[1] + 10.0]);
        drag(&ctx, &mut d, on_line, to);
        let SymGraphic::Line { a: a2, b: b2, .. } = d.work.graphics[0].clone() else {
            panic!()
        };
        assert_eq!((a2, b2), ([a[0], a[1] + 10.0], [b[0], b[1] + 10.0]), "the line moved");
        assert_eq!(
            d.work.graphics[1],
            builtin_def(power_ports::NO_ERC).unwrap().graphics[1],
            "the other line stays"
        );
        d.sync();
        assert_eq!(power_ports::directive_kind(power_ports::NO_ERC, &d.dirs), Kind::Edited);
        assert!(d.draft.is_empty());
    }

    /// Runs one frame with `events` and returns what it painted.
    fn frame_out(ctx: &egui::Context, d: &mut PowerDlg, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0], SIZE[1]));
        let mut acts: Vec<Action> = vec![];
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    dialog_body(ui, d, &mut acts);
                });
            },
        );
        out.shapes
    }

    fn click(ctx: &egui::Context, d: &mut PowerDlg, p: egui::Pos2) {
        frame(ctx, d, vec![egui::Event::PointerMoved(p)]);
        frame(ctx, d, vec![press(p, true)]);
        frame(ctx, d, vec![press(p, false)]);
        frame(ctx, d, vec![]);
    }

    fn rect_of(ctx: &egui::Context, key: &str) -> egui::Rect {
        ctx.data(|m| m.get_temp::<egui::Rect>(egui::Id::new(key)))
            .unwrap_or_else(|| panic!("{key} was drawn"))
    }

    /// The glyphs painted inside `r` (texts are meshes or text shapes that sample the font atlas).
    fn glyphs_in(shapes: &[egui::epaint::ClippedShape], r: egui::Rect) -> usize {
        shapes
            .iter()
            .filter(|cs| {
                r.contains_rect(cs.shape.visual_bounding_rect())
                    || r.intersects(cs.shape.visual_bounding_rect()) && r.contains(cs.shape.visual_bounding_rect().center())
            })
            .filter(|cs| match &cs.shape {
                egui::Shape::Text(_) => true,
                egui::Shape::Mesh(m) => m.vertices.iter().any(|v| v.uv != egui::epaint::WHITE_UV),
                _ => false,
            })
            .count()
    }

    /// Whether a line or a fill of colour `c` is painted inside `r`.
    fn colour_in(shapes: &[egui::epaint::ClippedShape], r: egui::Rect, c: egui::Color32) -> bool {
        shapes
            .iter()
            .filter(|cs| r.intersects(cs.shape.visual_bounding_rect()))
            .any(|cs| match &cs.shape {
                egui::Shape::LineSegment { stroke, .. } => stroke.color == c,
                egui::Shape::Path(p) => p.fill == c || p.stroke.color == egui::epaint::ColorMode::Solid(c),
                egui::Shape::Circle(k) => k.fill == c || k.stroke.color == c,
                egui::Shape::Mesh(m) => m.vertices.iter().any(|v| v.color == c),
                _ => false,
            })
    }

    /// Icon shows texts: off by default (today's icon, no text); ticking the box makes it an edit of the symbol and the
    /// preview shows the net name at once. The icon colour paints the preview, and an unselected row's thumbnail.
    #[test]
    fn the_icon_texts_box_and_the_icon_colour_change_the_preview_and_the_table() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.select("Ground Port");
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let preview = rect_of(&ctx, ICON_PREVIEW_RECT_KEY);
        let shapes = frame_out(&ctx, &mut d, vec![]);
        assert_eq!(glyphs_in(&shapes, preview), 0, "no text in the icon by default");
        assert!(colour_in(&shapes, preview, cmd_icons::RED), "the icon is red by default");
        // Tick "Icon shows texts".
        click(&ctx, &mut d, rect_of(&ctx, ICON_TEXTS_RECT_KEY).center());
        assert!(d.work.icon.texts, "the box writes the working copy");
        assert_eq!(
            power_ports::kind_of("Ground Port", &d.draft),
            Kind::Edited,
            "an icon option is an edit of the built-in"
        );
        let shapes = frame_out(&ctx, &mut d, vec![]);
        assert!(glyphs_in(&shapes, preview) > 0, "the preview shows the net name");
        // The icon colour (the row's colour button opens a picker; the value it writes is set here).
        let blue = egui::Color32::from_rgb(20, 40, 220);
        d.work.icon.color = Some(blue.to_array());
        let shapes = frame_out(&ctx, &mut d, vec![]);
        assert!(colour_in(&shapes, preview, blue), "the preview takes the icon colour at once");
        // A row that is not selected shows its symbol's icon colour in the table (the selected one is white).
        let mut earth = builtin_symbol("Earth Port").unwrap();
        earth.icon.color = Some([0, 160, 0, 255]);
        d.draft.push(earth);
        let list = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(LIST_W + 10.0, SIZE[1]));
        let shapes = frame_out(&ctx, &mut d, vec![]);
        assert!(
            colour_in(&shapes, list, egui::Color32::from_rgb(0, 160, 0)),
            "the table thumbnail takes the colour"
        );
        assert!(!colour_in(&shapes, list, blue), "the selected row is drawn white");
        d.sync();
        assert_eq!(
            d.draft.iter().find(|s| s.name == "Ground Port").unwrap().icon,
            crate::model::IconLook {
                texts: true,
                color: Some(blue.to_array())
            }
        );
    }

    /// The text Properties: a text picked on the canvas has "Keep upright at its point"; ticking it keeps the text where
    /// it is drawn (its point moves to the centre of its box, anchored there, unturned) and sets the option.
    #[test]
    fn keep_upright_is_set_from_the_text_properties_and_nothing_moves() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.switch_tab(Tab::Directives);
        d.select(power_ports::PARAM_SET);
        // The user draws a text of his own (beside the built-in "i").
        d.work.graphics.push(user_text());
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let ti = d
            .work
            .graphics
            .iter()
            .position(|g| matches!(g, SymGraphic::Text { text, .. } if text == "Note"))
            .expect("the user's text");
        let SymGraphic::Text { pos, .. } = d.work.graphics[ti].clone() else {
            panic!()
        };
        // The text is anchored at its left middle: a point a little to the right of its anchor is on it.
        click(&ctx, &mut d, crate::app::sym_canvas::test_screen(&ctx, &key, [pos[0] + 4.0, pos[1]]));
        assert_eq!(
            crate::app::sym_canvas::test_sel(&ctx, &key),
            vec![crate::app::sym_canvas_tools::Item::Graphic(ti)]
        );
        let r = rect_of(&ctx, crate::app::sym_canvas::UPRIGHT_RECT_KEY);
        click(&ctx, &mut d, r.center());
        let SymGraphic::Text {
            pos: p2,
            style,
            align,
            rot,
            upright,
            ..
        } = d.work.graphics[ti].clone()
        else {
            panic!()
        };
        assert!(upright, "the option is set");
        assert_eq!(
            style.map(|s| (s.align, s.valign)),
            Some(crate::sheet::part_text::UPRIGHT_ANCHOR),
            "anchored at its centre"
        );
        assert_eq!((align, rot), (crate::model::TextAlign::CenterCenter, 0));
        assert!(
            p2[0] > pos[0] + 3.0 && (p2[1] - pos[1]).abs() < 1.0,
            "the point is the box centre, right of the old anchor: {p2:?}"
        );
        assert_eq!(power_ports::directive_kind(power_ports::PARAM_SET, &d.dirs), Kind::Edited);
        // Unticked again: the option goes, the text stays where it is.
        click(&ctx, &mut d, rect_of(&ctx, crate::app::sym_canvas::UPRIGHT_RECT_KEY).center());
        assert!(matches!(&d.work.graphics[ti], SymGraphic::Text { upright: false, pos, .. } if *pos == p2));
    }

    /// Directives draw no names: the Directives tab paints no class name for the Parameter Set (only its "i", one glyph
    /// more than for the No ERC cross, which has no text) and no "DP" tag for the Differential Pair.
    #[test]
    fn the_directives_canvas_shows_no_auto_texts() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.switch_tab(Tab::Directives);
        let canvas = egui::Rect::from_min_max(egui::pos2(LIST_W + 20.0, 0.0), egui::pos2(SIZE[0] - SIDE_W - 20.0, SIZE[1] - FOOT_H));
        let glyphs = |d: &mut PowerDlg, name: &str| {
            d.select(name);
            for _ in 0..3 {
                frame(&ctx, d, vec![]);
            }
            glyphs_in(&frame_out(&ctx, d, vec![]), canvas)
        };
        // The No ERC cross has no text: what the canvas paints for it (its rulers and labels) is the baseline.
        let base = glyphs(&mut d, power_ports::NO_ERC);
        assert_eq!(glyphs(&mut d, power_ports::PARAM_SET), base + 1, "the Parameter Set: its \"i\" only");
        assert_eq!(glyphs(&mut d, power_ports::DIFF_PAIR), base, "the Differential Pair: no text on the canvas");
    }

    /// Runs one frame with `events` and `mods` held, with the window's undo keys read first (as the window does).
    fn frame_keys(ctx: &egui::Context, d: &mut PowerDlg, events: Vec<egui::Event>, mods: egui::Modifiers) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0], SIZE[1]));
        let mut acts: Vec<Action> = vec![];
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                modifiers: mods,
                ..Default::default()
            },
            |ctx| {
                undo_keys(ctx, d);
                egui::CentralPanel::default().show(ctx, |ui| {
                    dialog_body(ui, d, &mut acts);
                });
            },
        );
    }

    /// Ctrl (Cmd) with `key`, as the keyboard sends it.
    fn cmd_key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }
    }

    #[test]
    fn a_drag_and_a_property_edit_are_undo_steps_that_undo_and_redo_restore() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut d = PowerDlg::open(&[], &[], &[]);
        d.select("Ground Port");
        for _ in 0..3 {
            frame(&ctx, &mut d, vec![]);
        }
        let key = canvas_key(&d.origin);
        let SymGraphic::Line { a, .. } = d.work.graphics[0].clone() else {
            panic!("the first bar is a line")
        };
        let original = d.work.clone();
        // Select the bar (a click), then drag it 1 U down: the whole drag is one step.
        let on_bar = crate::app::sym_canvas::test_screen(&ctx, &key, [a[0] + 4.0, a[1]]);
        frame(&ctx, &mut d, vec![egui::Event::PointerMoved(on_bar)]);
        frame(&ctx, &mut d, vec![press(on_bar, true)]);
        frame(&ctx, &mut d, vec![press(on_bar, false)]);
        frame(&ctx, &mut d, vec![]);
        let to = crate::app::sym_canvas::test_screen(&ctx, &key, [a[0] + 4.0, a[1] + 10.0]);
        drag(&ctx, &mut d, on_bar, to);
        let moved = d.work.clone();
        assert_ne!(moved, original, "the bar moved");
        frame_keys(&ctx, &mut d, vec![cmd_key(egui::Key::Z)], egui::Modifiers::COMMAND);
        assert_eq!(d.work, original, "Ctrl+Z restores the line");
        frame_keys(&ctx, &mut d, vec![cmd_key(egui::Key::Y)], egui::Modifiers::COMMAND);
        assert_eq!(d.work, moved, "Ctrl+Y redoes the drag");
        // A property edit after a quiet frame is a step of its own: Ctrl+Z takes only the width back.
        crate::app::sym_canvas_tools::set_width(&mut d.work, &[0], Some(0.3));
        frame(&ctx, &mut d, vec![]);
        frame_keys(&ctx, &mut d, vec![cmd_key(egui::Key::Z)], egui::Modifiers::COMMAND);
        assert_eq!(d.work, moved, "the width edit is undone, the drag stays");
        frame_keys(&ctx, &mut d, vec![cmd_key(egui::Key::Y)], egui::Modifiers::COMMAND);
        assert!(
            matches!(&d.work.graphics[0], SymGraphic::Line { style, .. } if style.width == Some(0.3)),
            "Ctrl+Y redoes the width"
        );
    }
}
