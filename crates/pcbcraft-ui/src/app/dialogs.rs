//! Dialog windows: rename, open/save, find & replace, placing parts, variants,
//! project options, rules, help pages and Preferences.

use super::*;
use crate::ui_kit::table;

pub(super) enum PrefsResult {
    None,
    Ok,
    Apply,
    Cancel,
    /// "New" / "Classic" clicked: the window to switch to (`true` = Classic).
    Switch(bool),
}

/// Preferences > System > Shortcut Keys: every command by menu, with its key on the right.
pub(super) fn keys_page(ui: &mut egui::Ui, p: &mut Prefs, k: &mut KeysUi) {
    let current = |p: &Prefs, id: &str| -> String {
        match p.keys.get(id) {
            Some(v) => v.clone(),
            None => keys::find(id).map(|c| c.default.to_string()).unwrap_or_default(),
        }
    };
    // A key pressed while a command waits for one.
    if let Some(id) = k.capture {
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key, pressed: true, modifiers, ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if let Some((key, mods)) = pressed {
            k.capture = None;
            if key != Key::Escape {
                let text = keys::format(mods, key);
                let me = keys::find(id).unwrap();
                let mut moved = vec![];
                for c in keys::COMMANDS {
                    if c.id != id && c.scope.overlaps(me.scope) && current(p, c.id).eq_ignore_ascii_case(&text) {
                        p.keys.insert(c.id.to_string(), String::new());
                        moved.push(c.label);
                    }
                }
                if text == me.default {
                    p.keys.remove(id);
                } else {
                    p.keys.insert(id.to_string(), text.clone());
                }
                k.note = if moved.is_empty() {
                    format!("{} = {text}", me.label)
                } else {
                    format!("{} = {text} (removed from {})", me.label, moved.join(", "))
                };
            }
            ui.ctx().request_repaint();
        }
    }
    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(260.0, 24.0), |ui| ui_kit::search_field(ui, &mut k.find, "Search commands or keys"));
        if ui.button("Reset All to Defaults").clicked() {
            p.keys.clear();
            k.note = "All shortcut keys are back to the defaults".into();
        }
    });
    ui.weak("Click a key on the right, then press the new combination or single key (Esc cancels). Ctrl is the Command key on macOS.");
    if !k.note.is_empty() {
        ui.colored_label(Color32::from_rgb(0x8c, 0xc8, 0x8c), &k.note);
    }
    ui.add_space(4.0);
    let q = k.find.trim().to_ascii_lowercase();
    egui::ScrollArea::vertical().id_salt("keys_scroll").auto_shrink([false, false]).show(ui, |ui| {
        for section in keys::SECTIONS.iter().filter(|s| !s.is_empty()) {
            let cmds: Vec<&keys::Cmd> = keys::COMMANDS
                .iter()
                .filter(|c| c.section == *section)
                .filter(|c| q.is_empty() || c.label.to_ascii_lowercase().contains(&q) || current(p, c.id).to_ascii_lowercase().contains(&q))
                .collect();
            if cmds.is_empty() {
                continue;
            }
            pref_section(ui, section);
            for c in cmds {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
                child.add_space(12.0);
                child.label(c.label);
                let note = c.scope.note();
                if !note.is_empty() {
                    child.weak(format!("({note})"));
                }
                child.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(6.0);
                    let key = current(p, c.id);
                    let is_default = !p.keys.contains_key(c.id);
                    if ui
                        .add_enabled(!is_default, egui::Button::new("↺").small())
                        .on_hover_text(format!("Back to the default ({})", if c.default.is_empty() { "none" } else { c.default }))
                        .clicked()
                    {
                        p.keys.remove(c.id);
                    }
                    if ui
                        .add_enabled(!key.is_empty(), egui::Button::new("×").small())
                        .on_hover_text("No key")
                        .clicked()
                    {
                        p.keys.insert(c.id.to_string(), String::new());
                    }
                    let waiting = k.capture == Some(c.id);
                    let text = if waiting {
                        "Press a key…".to_string()
                    } else if key.is_empty() {
                        "None".to_string()
                    } else {
                        key.clone()
                    };
                    let col = if waiting {
                        Color32::WHITE
                    } else if key.is_empty() {
                        pal::WEAK
                    } else {
                        pal::TEXT
                    };
                    let fill = if waiting { pal::ACCENT } else { pal::FIELD };
                    let b = egui::Button::new(RichText::new(text).color(col)).fill(fill).min_size(vec2(170.0, 22.0));
                    if ui.add(b).on_hover_text("Click, then press the new key").clicked() {
                        k.capture = if waiting { None } else { Some(c.id) };
                    }
                });
            }
            ui.add_space(6.0);
        }
    });
}

impl WorkbenchApp {
    /// The Preferences contents: tree on the left, page on the right, buttons at the bottom.
    pub(super) fn prefs_ui(
        &mut self,
        ui: &mut egui::Ui,
        page: &mut String,
        find: &mut String,
        draft: &mut Prefs,
        open: &mut HashSet<String>,
        keys_ui: &mut KeysUi,
    ) -> PrefsResult {
        let mut r = PrefsResult::None;
        if let Some(classic) = prefs_ui2::switch_row(ui, true) {
            return PrefsResult::Switch(classic);
        }
        let total = ui.available_size();
        let body_h = (total.y - 40.0).max(300.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(260.0, body_h), |ui| {
                ui.vertical(|ui| {
                    ui_kit::search_field(ui, find, "");
                    ui.add_space(4.0);
                    egui::Frame::default()
                        .fill(pal::FIELD)
                        .stroke(Stroke::new(1.0_f32, pal::BORDER))
                        .show(ui, |ui| {
                            ui.set_min_size(vec2(256.0, body_h - 36.0));
                            ui.set_max_size(vec2(256.0, body_h - 36.0));
                            egui::ScrollArea::vertical().id_salt("pref_tree").auto_shrink([false, false]).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let q = find.trim().to_ascii_lowercase();
                                for (group, pages) in PREF_TREE {
                                    let matches: Vec<&&str> = pages
                                        .iter()
                                        .filter(|p| q.is_empty() || p.to_ascii_lowercase().contains(&q) || group.to_ascii_lowercase().contains(&q))
                                        .collect();
                                    if matches.is_empty() {
                                        continue;
                                    }
                                    let is_open = !q.is_empty() || open.contains(*group);
                                    let (rr, t) = ui_kit::tree_row(ui, 0, Some(is_open), None, group, false, false);
                                    if (t || rr.clicked()) && !open.remove(*group) {
                                        open.insert(group.to_string());
                                    }
                                    if is_open {
                                        for pg in matches {
                                            let key = format!("{group}/{pg}");
                                            let (rr, _) = ui_kit::tree_row(ui, 2, None, None, pg, false, *page == key);
                                            // A page this version doesn't have yet: the warning sign at the right edge.
                                            if !PREF_DONE.contains(&key.as_str()) {
                                                ui_kit::count_todo_row();
                                                ui_kit::paint_warning_at(ui.painter(), pos2(rr.rect.right() - 12.0, rr.rect.center().y));
                                            }
                                            if rr.clicked() {
                                                *page = key;
                                                keys_ui.capture = None;
                                            }
                                        }
                                    }
                                }
                            });
                        });
                });
            });
            ui.add_space(8.0);
            let pw = ui.available_width();
            ui.allocate_ui(vec2(pw, body_h), |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgb(0x33, 0x33, 0x33))
                    .stroke(Stroke::new(1.0_f32, pal::BORDER))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_size(vec2(pw - 22.0, body_h - 22.0));
                        ui.set_max_size(vec2(pw - 22.0, body_h - 22.0));
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                let (rr, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                                ui_kit::paint_icon(ui.painter(), rr, Icon::Gear);
                                ui.label(RichText::new(page.replace('/', " – ")).size(17.0));
                            });
                            ui.add_space(8.0);
                            if page == "System/Shortcut Keys" {
                                keys_page(ui, draft, keys_ui);
                            } else {
                                egui::ScrollArea::vertical().id_salt("pref_page").auto_shrink([false, false]).show(ui, |ui| {
                                    if page == "System/Project Defaults" {
                                        self.project_defaults_page(ui, draft);
                                    } else if !pref_page(ui, page, draft) {
                                        ui.add_space(20.0);
                                        ui.horizontal(|ui| {
                                            ui_kit::todo_mark(ui);
                                            ui.weak("Not implemented yet: this page's settings don't exist in this version.");
                                        });
                                    }
                                });
                            }
                        });
                    });
            });
        });
        ui.add_space(6.0);
        match ui_kit::settings_footer(ui, true, "Set To Defaults") {
            Some(ui_kit::Footer::Reset) => {
                let groups = draft.recent_groups.clone();
                let projects = draft.recent_projects.clone();
                *draft = Prefs::default();
                draft.recent_groups = groups;
                draft.recent_projects = projects;
            }
            Some(ui_kit::Footer::Apply) => r = PrefsResult::Apply,
            Some(ui_kit::Footer::Cancel) => r = PrefsResult::Cancel,
            Some(ui_kit::Footer::Ok) => r = PrefsResult::Ok,
            None => {}
        }
        r
    }

    pub(super) fn apply_prefs(&mut self, draft: &Prefs, ctx: &egui::Context) {
        let (was_on, old_port) = (self.prefs.mcp_enabled, self.prefs.mcp_port);
        let old_library = self.prefs.library_dir.trim().to_string();
        let (dock_right, dock_layout, dock_open) = (self.prefs.dock_right.clone(), self.prefs.dock_layout.clone(), self.prefs.dock_open.clone());
        let (dock_weights, dock_last_open) = (self.prefs.dock_weights.clone(), self.prefs.dock_last_open.clone());
        self.prefs = draft.clone();
        // panel layout, open panels and their sizes are changed by moving and opening panels, not here
        self.prefs.dock_right = dock_right;
        self.prefs.dock_layout = dock_layout;
        self.prefs.dock_open = dock_open;
        self.prefs.dock_weights = dock_weights;
        self.prefs.dock_last_open = dock_last_open;
        let now_on = self.prefs.mcp_enabled;
        if was_on != now_on || (now_on && old_port != self.prefs.mcp_port) {
            self.mcp_stop();
            if now_on {
                self.mcp_start(ctx);
            }
        }
        self.units_mm = self.prefs.units_mm;
        let new_library = self.prefs.library_dir.trim().to_string();
        if new_library != old_library && !new_library.is_empty() {
            self.use_library_root(PathBuf::from(new_library));
        }
        self.sheet_inch = self.prefs.sheet_inch;
        if self.shot_path.is_none() {
            self.prefs.save();
        }
        self.status = "Preferences saved".into();
    }

    /// Opens the libraries of folder `root` (the Library Path changed): the default library of the preferences
    /// becomes the active one, as at start.
    pub(super) fn use_library_root(&mut self, root: PathBuf) {
        let mut libs = crate::library_set::Libraries::open(root, self.libs.persist);
        libs.pick(&self.prefs.default_library);
        self.lib = libs.open_lib(&libs.active);
        if let Some(n) = libs.notice.clone() {
            self.status = n;
        }
        self.libs = libs;
    }
}

/// A dialog in a window of its own (a second OS window that can be moved anywhere on the
/// screen), centred over the window it was opened from. Screenshot runs and systems that can't
/// open more windows show it inside the main window instead. Closing it (title bar button,
/// Escape) asks `dialog_ui` to drop the dialog like Cancel does.
pub(crate) struct DlgWin {
    key: String,
    title: String,
    size: [f32; 2],
    min: [f32; 2],
    embedded_size: Option<[f32; 2]>,
    esc: bool,
    shot: bool,
    /// Placed this far below the top of the main window, centred across it (tool windows), not centred.
    top: Option<f32>,
    /// Fixed size: the window cannot be resized (command dialogs, see `ui_kit::two_columns`).
    fixed: bool,
}

impl DlgWin {
    pub(crate) fn new(title: &str, shot: bool) -> Self {
        Self {
            key: title.to_string(),
            title: title.to_string(),
            size: [420.0, 220.0],
            min: [0.0, 0.0],
            embedded_size: None,
            esc: true,
            shot,
            top: None,
            fixed: false,
        }
    }
    /// A command dialog of exactly `size`, not resizable (its own window and the embedded copy alike). The layout style
    /// all command dialogs should use: `ui_kit::two_columns`, `ui_kit::group_box`, `ui_kit::dialog_buttons`.
    pub(crate) fn fixed(mut self, size: [f32; 2]) -> Self {
        self.size = size;
        self.min = size;
        self.embedded_size = Some(size);
        self.fixed = true;
        self
    }
    /// Opens below the top of the main window, centred across it (a tool window that stays out of the way of the
    /// canvas), instead of in the middle.
    pub(crate) fn top_centre(mut self, dy: f32) -> Self {
        self.top = Some(dy);
        self
    }
    pub(crate) fn size(mut self, size: [f32; 2]) -> Self {
        self.size = size;
        self
    }
    pub(crate) fn min_size(mut self, min: [f32; 2]) -> Self {
        self.min = min;
        self
    }
    /// The embedded copy (screenshots, no second window) gets exactly this size.
    pub(crate) fn embedded_size(mut self, size: [f32; 2]) -> Self {
        self.embedded_size = Some(size);
        self
    }
    /// Whether Escape closes the dialog (off while it waits for a key press).
    pub(crate) fn esc(mut self, on: bool) -> Self {
        self.esc = on;
        self
    }

    fn cancel_id() -> egui::Id {
        egui::Id::new("dialog_cancel")
    }
    /// The app sets this each frame: a screenshot run draws dialogs inside the main window (see `show`). Read by
    /// the dialogs that are drawn from places without the app (`shot_mode`).
    pub(crate) fn set_shot_mode(ctx: &egui::Context, on: bool) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("dlg_shot_mode"), on));
    }
    pub(crate) fn shot_mode(ctx: &egui::Context) -> bool {
        ctx.data(|d| d.get_temp(egui::Id::new("dlg_shot_mode")).unwrap_or(false))
    }
    fn pos_id() -> egui::Id {
        egui::Id::new("dialog_pos")
    }

    /// Takes the "closed without a button" flag set by `show`.
    pub(crate) fn take_cancel(ctx: &egui::Context) -> bool {
        ctx.data_mut(|d| d.remove_temp::<bool>(Self::cancel_id())).is_some()
    }
    /// Forgets where the dialog was put, so the next one is centred again.
    pub(crate) fn forget_pos(ctx: &egui::Context) {
        ctx.data_mut(|d| d.remove_temp::<(String, egui::Pos2)>(Self::pos_id()));
    }

    /// Brings a newly opened dialog window in front and gives it the keyboard focus. The main
    /// window may still be coming up during the first frames, so the request is repeated (up to
    /// `FOCUS_FRAMES` frames) until the dialog reports that it has the focus.
    fn bring_to_front(ctx: &egui::Context, key: &str) {
        const FOCUS_FRAMES: u32 = 90;
        let id = egui::Id::new(("dialog_focus", key));
        let now = ctx.cumulative_pass_nr();
        let (mut n, last) = ctx.data(|d| d.get_temp::<(u32, u64)>(id)).unwrap_or((0, 0));
        if last + 5 < now {
            n = 0; // the dialog was closed and opened again
        }
        if ctx.input(|i| i.viewport().focused) == Some(true) {
            n = FOCUS_FRAMES;
        } else if n < FOCUS_FRAMES {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            n += 1;
        }
        ctx.data_mut(|d| d.insert_temp(id, (n, now)));
    }

    /// Escape, before the content runs. Escape first belongs to the content: a field being typed in drops its focus, a
    /// canvas ends its command (and takes the key). While "Close this window?" is up it has the keys (Escape = No,
    /// Enter = Yes). Returns (the question is up, Yes was given).
    fn esc_before(&self, ctx: &egui::Context) -> (bool, bool) {
        let confirm_id = egui::Id::new(("dialog_confirm_close", &self.key));
        let confirming = ctx.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false);
        if !confirming {
            return (false, false);
        }
        let (no, yes) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
                i.consume_key(egui::Modifiers::NONE, Key::Enter),
            )
        });
        if yes || no {
            ctx.data_mut(|d| d.remove_temp::<bool>(confirm_id));
        }
        (true, yes)
    }

    /// Escape, after the content ran: an Escape nothing took (and no field had the keyboard in the last frame: egui
    /// drops the focus on Escape before the content runs) asks "Close this window?"; the question's buttons. True
    /// when the window is to close.
    fn esc_after(&self, ctx: &egui::Context, confirming: bool, cancelled: bool) -> bool {
        let confirm_id = egui::Id::new(("dialog_confirm_close", &self.key));
        let typing_id = egui::Id::new(("dialog_typing", &self.key));
        let typing = ctx.data(|d| d.get_temp::<bool>(typing_id)).unwrap_or(false);
        if !confirming && self.esc && !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            ctx.data_mut(|d| d.insert_temp(confirm_id, true));
        }
        let focus_now = ctx.memory(|m| m.focused().is_some());
        ctx.data_mut(|d| d.insert_temp(typing_id, focus_now));
        if cancelled || !ctx.data(|d| d.get_temp::<bool>(confirm_id)).unwrap_or(false) {
            return false;
        }
        match confirm_close(ctx, &self.key) {
            Some(yes) => {
                ctx.data_mut(|d| d.remove_temp::<bool>(confirm_id));
                yes
            }
            None => false,
        }
    }

    fn embedded(&self, ctx: &egui::Context, body: impl FnOnce(&mut egui::Ui)) {
        let (confirming, yes) = self.esc_before(ctx);
        let body = |ui: &mut egui::Ui| {
            ui.add_enabled_ui(!confirming, |ui| body(ui));
        };
        // Same look as the real dialog window: the dark title row (with the close-only control) and the body
        // frame, not egui's own blue title bar.
        let radius = ui_kit::viewport_radius(ctx);
        let mut closed = false;
        let mut w = egui::Window::new(self.title.clone())
            .id(egui::Id::new(("dlg_embedded", &self.key)))
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(
                egui::Frame::default()
                    .fill(pal::BG)
                    .stroke(Stroke::new(1.0_f32, pal::BORDER))
                    .corner_radius(egui::CornerRadius::same(radius))
                    .shadow(ctx.style().visuals.window_shadow)
                    .inner_margin(egui::Margin::same(0)),
            );
        w = match self.embedded_size {
            Some(sz) => w.fixed_size(sz),
            None => w.default_size(self.size).min_size(self.min),
        };
        w.show(ctx, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, ui_kit::window_corners(radius, [true, true, false, false]), pal::TITLE);
            ui.painter()
                .text(rect.center(), Align2::CENTER_CENTER, &self.title, FontId::proportional(13.5), pal::TEXT);
            if super::window_controls::draw(ui, rect, super::window_controls::Caps::CLOSE_ONLY, false, "dlg_emb") == Some(super::window_controls::WinCmd::Close)
                && !self.shot
            {
                closed = true;
            }
            egui::Frame::default().inner_margin(egui::Margin::same(10)).show(ui, |ui| body(ui));
        });
        let close = yes || self.esc_after(ctx, confirming, closed);
        if closed || close {
            ctx.data_mut(|d| d.insert_temp(Self::cancel_id(), true));
        }
    }

    pub(crate) fn show(self, ctx: &egui::Context, body: impl FnOnce(&mut egui::Ui)) {
        if self.shot {
            return self.embedded(ctx, body);
        }
        let size = vec2(self.size[0], self.size[1]);
        let stored = ctx.data(|d| d.get_temp::<(String, egui::Pos2)>(Self::pos_id()));
        let pos = match stored {
            Some((k, p)) if k == self.key => p,
            _ => {
                let p = match ctx.input(|i| i.viewport().outer_rect) {
                    Some(r) => match self.top {
                        Some(dy) => pos2(r.center().x - size.x / 2.0, r.top() + dy),
                        None => r.center() - size / 2.0,
                    },
                    None => pos2(200.0, 150.0),
                };
                let p = pos2(p.x.max(0.0), p.y.max(0.0));
                ctx.data_mut(|d| d.insert_temp(Self::pos_id(), (self.key.clone(), p)));
                p
            }
        };
        let builder = egui::ViewportBuilder::default()
            .with_title(self.title.clone())
            .with_inner_size(size)
            .with_min_inner_size(vec2(self.min[0], self.min[1]))
            .with_resizable(!self.fixed)
            .with_position(pos)
            .with_decorations(false)
            .with_transparent(true);
        let id = egui::ViewportId::from_hash_of(("dialog", &self.key));
        let mut cancelled = false;
        let mut body = Some(body);
        ctx.show_viewport_immediate(id, builder, |ctx, class| {
            let Some(body) = body.take() else { return };
            Self::bring_to_front(ctx, &self.key);
            if class == egui::ViewportClass::Embedded {
                self.embedded(ctx, body);
                return;
            }
            let radius = ui_kit::viewport_radius(ctx);
            egui::TopBottomPanel::top("dlg_title")
                .exact_height(30.0)
                .frame(
                    egui::Frame::default()
                        .fill(pal::TITLE)
                        .corner_radius(ui_kit::window_corners(radius, [true, true, false, false])),
                )
                .show_separator_line(false)
                .show(ctx, |ui| {
                    let rect = ui.max_rect();
                    let drag = ui.interact(rect, egui::Id::new("dlg_drag"), Sense::click_and_drag());
                    if drag.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    ui.painter()
                        .text(rect.center(), Align2::CENTER_CENTER, &self.title, FontId::proportional(13.5), pal::TEXT);
                    if super::window_controls::draw(ui, rect, super::window_controls::Caps::CLOSE_ONLY, false, "dlg")
                        == Some(super::window_controls::WinCmd::Close)
                    {
                        cancelled = true;
                    }
                });
            let frame = egui::Frame::default()
                .fill(pal::BG)
                .stroke(Stroke::new(1.0_f32, pal::BORDER))
                .corner_radius(ui_kit::window_corners(radius, [false, false, true, true]))
                .inner_margin(egui::Margin::same(10));
            let (confirming, mut cancelled_now) = self.esc_before(ctx);
            cancelled |= cancelled_now;
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                ctx.data_mut(|d| d.insert_temp(ui_kit::dialog_pin_id(), true));
                ui.add_enabled_ui(!confirming, |ui| body(ui));
                ctx.data_mut(|d| d.remove_temp::<bool>(ui_kit::dialog_pin_id()));
            });
            if !self.fixed {
                WorkbenchApp::resize_handles(ctx);
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                cancelled = true;
            }
            cancelled_now = self.esc_after(ctx, confirming, cancelled);
            cancelled |= cancelled_now;
        });
        if cancelled {
            ctx.data_mut(|d| d.insert_temp(Self::cancel_id(), true));
        }
    }
}

/// The question an Escape asks before a dialog closes: "Close this window?" with Yes and No (Enter and Escape are read
/// by `DlgWin::show`). Some(true) for Yes, Some(false) for No, None while it waits.
fn confirm_close(ctx: &egui::Context, key: &str) -> Option<bool> {
    let mut out = None;
    egui::Modal::new(egui::Id::new(("dialog_confirm_close_modal", key))).show(ctx, |ui| {
        ui.set_width(300.0);
        ui.label(ui_kit::bold_text("Close this window?"));
        ui.add_space(4.0);
        ui.label("The changes made in it are not kept.");
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let w = ui_kit::fit_btn_width(ui, &["Yes", "No"]);
            if ui_kit::bordered_button_enabled(ui, true, "No", w).clicked() {
                out = Some(false);
            }
            if ui_kit::bordered_button_enabled(ui, true, "Yes", w).clicked() {
                out = Some(true);
            }
        });
    });
    out
}

/// Preferences tree: (group, pages), as in the original minus its online-only pages
/// (Account Management, Installation, Product Improvement, Network Activity, Design
/// Repositories, Servers, Publishing Destinations, Parts Providers, Dictionaries).
/// "MCP Server" is new. Pages without settings yet show a short note.
pub(super) const PREF_TREE: &[(&str, &[&str])] = &[
    (
        "System",
        &[
            "General",
            "View",
            "Transparency",
            "Navigation",
            "Design Insight",
            "Projects Panel",
            "Default Locations",
            "File Types",
            "New Document Defaults",
            "Project Defaults",
            "Printer Settings",
            "Mouse Wheel Configuration",
            "Shortcut Keys",
            "MCP Server",
        ],
    ),
    (
        "Data Management",
        &[
            "Version Control",
            "Backup",
            "File Locking",
            "Local History",
            "Templates",
            "File-based Libraries",
            "Device Sheets",
            "SVN Libraries",
            "Component Types",
            "Component Rule Checks",
        ],
    ),
    (
        "Schematic",
        &[
            "General",
            "Graphical Editing",
            "Compiler",
            "AutoFocus",
            "Library AutoZoom",
            "Grids",
            "Break Wire",
            "Defaults",
        ],
    ),
    (
        "PCB Editor",
        &[
            "General",
            "Display",
            "Board Insight Display",
            "Board Insight Modes",
            "Board Insight Color Overrides",
            "DRC Violations Display",
            "Interactive Routing",
            "Gloss And Retrace",
            "Defaults",
            "Reports",
            "Layer Colors",
            "Models",
        ],
    ),
    ("Text Editors", &["General", "Display", "Colors"]),
    ("Scripting System", &["Global Projects", "Form Designer"]),
    (
        "CAM Editor",
        &[
            "General",
            "View / Language",
            "DRC",
            "Import / Export",
            "Miscellaneous",
            "Drawing Modes",
            "Film Box",
            "Draw Dimension",
        ],
    ),
    ("Simulation", &["General", "Mixed Sim"]),
    ("Draftsman", &["Defaults"]),
    ("Multi-board Schematic", &["Defaults"]),
    ("Multi-board Assembly", &["General", "View Configuration"]),
    ("Harness Design", &["General", "Defaults"]),
];
/// The Preferences pages that have settings in this version (the others are marked "Not implemented yet"
/// in the tree). Keep in step with `pref_page` and the two pages drawn by `prefs_ui`.
pub(super) const PREF_DONE: &[&str] = &[
    "System/General",
    "System/View",
    "System/Projects Panel",
    "System/Default Locations",
    "System/MCP Server",
    "System/Project Defaults",
    "System/Shortcut Keys",
    "Data Management/File-based Libraries",
    "Data Management/Templates",
    "Data Management/Backup",
    "Schematic/General",
    "PCB Editor/General",
    "Text Editors/Display",
];

/// A folder path typed into a field, with a Browse… button that picks a folder with the system dialog.
fn folder_field(ui: &mut egui::Ui, value: &mut String) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(value).desired_width(330.0));
        if ui.button("Browse…").clicked() {
            let mut dialog = rfd::FileDialog::new().set_title("Choose a folder");
            if Path::new(value.trim()).is_dir() {
                dialog = dialog.set_directory(value.trim());
            }
            if let Some(folder) = dialog.pick_folder() {
                *value = folder.display().to_string();
            }
        }
    });
}

pub(super) fn pref_section(ui: &mut egui::Ui, title: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(0x3a, 0x3a, 0x3a));
    ui.painter()
        .text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, title, ui_kit::bold(13.0), Color32::WHITE);
    ui.add_space(4.0);
}

/// Draws one Preferences page. Returns false when the page has no settings in this version.
fn pref_page(ui: &mut egui::Ui, page: &str, p: &mut Prefs) -> bool {
    let indent = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.vertical(|ui| add(ui));
        });
    };
    match page {
        "System/General" => {
            pref_section(ui, "Startup");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.reopen_last, "Reopen Last Project Group");
                ui.checkbox(&mut p.projects_on_start, "Show the Projects panel on start");
            });
        }
        "System/View" => {
            pref_section(ui, "Units");
            indent(ui, &mut |ui| {
                ui.label("Boards");
                ui.radio_value(&mut p.units_mm, true, "Millimetres (mm)");
                ui.radio_value(&mut p.units_mm, false, "Mils");
                ui.add_space(4.0);
                ui.label("Schematics");
                ui.radio_value(&mut p.sheet_inch, false, "Millimetres (mm)");
                ui.radio_value(&mut p.sheet_inch, true, "Inches (in)");
            });
            ui.add_space(6.0);
            pref_section(ui, "Desktop");
            indent(ui, &mut |ui| {
                ui_kit::todo_checkbox(ui, &mut p.show_hints, "Show tool hints in the status bar");
            });
        }
        "System/Projects Panel" => {
            pref_section(ui, "General");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.show_open_markers, "Show a marker next to open documents");
                ui.checkbox(&mut p.show_checks, "Show a check mark on validated projects");
            });
        }
        "System/Default Locations" => {
            pref_section(ui, "System");
            indent(ui, &mut |ui| {
                ui.label("System libraries folder: component libraries, sheet templates, stack-ups, rules, output jobs and part types.");
                folder_field(ui, &mut p.library_dir);
                ui.weak("Each library is a folder in this one. Applied when you click OK or Apply.");
            });
            ui.add_space(6.0);
            pref_section(ui, "Projects");
            indent(ui, &mut |ui| {
                ui.label("Projects folder: new projects are created here (each in its own folder) and Open starts here.");
                folder_field(ui, &mut p.workspace_dir);
            });
        }
        "System/MCP Server" => {
            pref_section(ui, "AI Assistant Connection");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.mcp_enabled, "Let AI assistants work with this app (MCP)");
                ui.horizontal(|ui| {
                    ui.label("Local port");
                    ui.add(egui::DragValue::new(&mut p.mcp_port).range(1024..=65535));
                });
                ui.weak("Only programs on this computer can connect. Tools > MCP Server... shows the settings to paste into your assistant.");
            });
        }
        "Data Management/File-based Libraries" => {
            pref_section(ui, "KiCad");
            indent(ui, &mut |ui| {
                ui.label("KiCad folder (the one with symbols, footprints and 3dmodels). Leave empty to use the installed KiCad:");
                ui.add(egui::TextEdit::singleline(&mut p.kicad_dir).desired_width(380.0));
                ui.weak("The library tables (sym-lib-table, fp-lib-table) are read from the KiCad settings folder of this computer.");
            });
        }
        "Data Management/Templates" => {
            pref_section(ui, "Templates");
            indent(ui, &mut |ui| {
                ui.label("Title Block, Stack-up, Rules and Output Job templates are kept in the Templates folder of the General panel (Components pane). Open one to edit it; File > New makes a new document from a template.");
            });
        }
        "Data Management/Backup" => {
            pref_section(ui, "Autosave");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.autosave, "Autosave a backup copy of modified documents");
                ui.horizontal(|ui| {
                    ui.label("Every");
                    ui.add(egui::DragValue::new(&mut p.autosave_minutes).range(1..=120).suffix(" min"));
                });
            });
            ui.add_space(6.0);
            pref_section(ui, "Copies");
            indent(ui, &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label("Backup copies kept");
                    ui.add(egui::DragValue::new(&mut p.backup_copies).range(1..=50));
                });
                ui.weak("The oldest copies of the project group are deleted after each backup.");
            });
            ui.add_space(6.0);
            pref_section(ui, "Backup Folder");
            indent(ui, &mut |ui| {
                ui.label("Leave empty for a History folder next to the project group file (the settings folder before it is saved):");
                ui.add(egui::TextEdit::singleline(&mut p.backup_dir).desired_width(380.0));
            });
        }
        "Schematic/General" => {
            pref_section(ui, "Annotation");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.back_annotate, "Tools > Annotate also updates the linked PCB footprint designators");
            });
            ui.add_space(6.0);
            pref_section(ui, "New Sheets");
            indent(ui, &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label("Sheet size");
                    crate::ui_kit::combo(ui, "pref_paper", p.default_paper.clone(), crate::ui_kit::ComboW::Medium, |ui| {
                        for (n, _, _) in PAPER_SIZES {
                            ui.selectable_value(&mut p.default_paper, n.to_string(), n);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Snap grid");
                    crate::ui_kit::combo(
                        ui,
                        "pref_grid",
                        sheet::fmt_units(p.default_grid, !p.sheet_inch, crate::model::DEFAULT_UNIT_MM),
                        crate::ui_kit::ComboW::Medium,
                        |ui| {
                            for g in sheet::GRIDS {
                                ui.selectable_value(&mut p.default_grid, g, sheet::fmt_units(g, !p.sheet_inch, crate::model::DEFAULT_UNIT_MM));
                            }
                        },
                    );
                });
                ui.checkbox(&mut p.default_hotspot, "Snap to electrical object hotspots");
            });
        }
        "PCB Editor/General" => {
            pref_section(ui, "New Boards");
            indent(ui, &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label("Board size");
                    ui.add(egui::DragValue::new(&mut p.board_w).range(5.0..=1000.0).suffix(" mm"));
                    ui.label("x");
                    ui.add(egui::DragValue::new(&mut p.board_h).range(5.0..=1000.0).suffix(" mm"));
                });
                ui.horizontal(|ui| {
                    ui.label("Routing width");
                    ui.add(egui::DragValue::new(&mut p.route_width).speed(0.01).range(0.05..=5.0).suffix(" mm"));
                });
                ui.checkbox(&mut p.pcb_3d, "Open boards in the 3D view");
            });
        }
        "Text Editors/Display" => {
            pref_section(ui, "Font");
            indent(ui, &mut |ui| {
                ui.add(egui::Slider::new(&mut p.script_font, 9.0..=24.0).text("Script editor font size"));
            });
            ui.add_space(6.0);
            pref_section(ui, "Visual");
            indent(ui, &mut |ui| {
                ui.checkbox(&mut p.line_numbers, "Show line numbers");
            });
        }
        _ => return false,
    }
    true
}

impl WorkbenchApp {
    pub(super) fn dialog_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let mut keep = true;
        DlgWin::take_cancel(ctx);
        let shot = self.shot_path.is_some();
        let window = |title: &str, size: [f32; 2]| DlgWin::new(title, shot).size(size).min_size([size[0] * 0.6, size[1] * 0.6]);
        match dialog {
            Dialog::ClassExplorer(ex) => keep = self.class_explorer_ui(ctx, ex),
            Dialog::NetClass(w) => keep = self.net_class_ui(ctx, w),
            Dialog::JumpTo { text, error } => keep = self.jump_dialog_ui(ctx, text, error),
            Dialog::LibConfirm { .. } | Dialog::LibUpdate { .. } => keep = self.lib_dialog_ui(ctx, dialog, acts),
            Dialog::ReplaceComponent { .. } => keep = self.replace_dialog_ui(ctx, dialog),
            Dialog::Teardrops(_) => keep = self.teardrops_dialog(ctx, dialog, acts),
            Dialog::PowerSymbols(_) => keep = self.power_symbols_dialog(ctx, dialog, acts),
            Dialog::RuleWizard(_) => keep = self.rule_wizard_ui(ctx, dialog),
            Dialog::Stitching(_) => keep = self.stitch_dialog(ctx, dialog, acts),
            Dialog::Shielding(_) => keep = self.shield_dialog(ctx, dialog, acts),
            Dialog::ViaGroups { .. } => keep = self.via_groups_dialog(ctx, dialog, acts),
            Dialog::DxfImport(_) => keep = self.dxf_import_ui(ctx, dialog),
            Dialog::PasteArray(_) => keep = self.paste_array_ui(ctx, dialog),
            Dialog::Report { rep, sel } => keep = self.report_dialog(ctx, rep, sel),
            Dialog::AutoRoute(_) | Dialog::RouteBus(_) | Dialog::ConfirmUnrouteAll => keep = self.board_command_dialog(ctx, dialog, acts),
            Dialog::Rename { target, text } => {
                let target = *target;
                window("Rename", [340.0, 130.0]).show(ctx, |ui| {
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(260.0));
                    r.request_focus();
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    {
                        let clicked = ui_kit::dialog_labels(ui, &["OK", "Cancel"]);
                        if clicked == Some(0) || enter {
                            let name = text.trim().to_string();
                            if !name.is_empty() {
                                let before = super::undo::tree_snap(&self.ws);
                                match target {
                                    RenameTarget::Project(pi) => {
                                        if let Some(p) = self.ws.projects.get_mut(pi) {
                                            p.name = name;
                                        }
                                    }
                                    RenameTarget::Doc(id) => {
                                        if let Some(d) = find_doc_mut(&mut self.ws, id) {
                                            d.name = name;
                                        }
                                        // Component sheets follow the new name (by document id) at the next sync.
                                        self.uids_dirty = true;
                                    }
                                }
                                self.tree_record(before);
                            }
                            keep = false;
                        }
                        if clicked == Some(1) {
                            keep = false;
                        }
                    }
                });
            }
            Dialog::StartPage(st) => {
                keep = self.start_page_ui(ctx, st);
            }
            Dialog::Save { path, copy } => {
                let copy = *copy;
                let mut chosen = None;
                let title = if copy { "Save Copy As" } else { "Save Project Group As" };
                window(title, [540.0, 150.0]).show(ctx, |ui| {
                    ui.label("Project group file:");
                    ui.add(egui::TextEdit::singleline(path).desired_width(460.0));
                    match ui_kit::dialog_labels(ui, &["Save", "Cancel"]) {
                        Some(0) => chosen = Some(PathBuf::from(path.trim())),
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if let Some(p) = chosen {
                    self.save_to(p, copy);
                    keep = false;
                }
            }
            Dialog::UpdateProjectLib { pi, count } => {
                let (pi, count) = (*pi, *count);
                let mut go = false;
                window("Update from General Library", [460.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!(
                        "Replace the {count} copies in the Project Library that the general library '{}' also has, with the general library's versions?",
                        self.lib.name()
                    ));
                    ui.weak("Changes made to these copies in this project are lost. The general library is not changed.");
                    match ui_kit::dialog_labels(ui, &["Update", "Cancel"]) {
                        Some(0) => go = true,
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if go {
                    keep = false;
                    let doc = crate::project::projlib_ops::ensure_doc(&mut self.ws, pi);
                    let hist = self.projlib_hist.entry(doc).or_default();
                    match crate::project::projlib_ops::update_from_general(&mut self.ws, pi, &self.lib, hist) {
                        Ok(n) => {
                            self.state(doc).modified = true;
                            self.status = format!("Project library: updated {n} copies from {}", self.lib.name());
                            self.localize_projlib_models(pi);
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
            Dialog::KicadImport(_) => keep = self.kicad_import_ui(ctx, dialog),
            Dialog::KicadPath { op, path } => {
                let op = *op;
                let mut chosen = None;
                window(op.title(), [560.0, 150.0]).show(ctx, |ui| {
                    ui.label(op.hint());
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(path).desired_width(420.0));
                        if ui.button("Browse…").clicked() {
                            if let Some(p) = op.browse(path.as_str()) {
                                *path = p;
                            }
                        }
                    });
                    match ui_kit::dialog_labels(ui, &[op.button(), "Cancel"]) {
                        Some(0) => chosen = Some(PathBuf::from(path.trim())),
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if let Some(p) = chosen {
                    keep = false;
                    self.kicad_run(op, p);
                }
            }
            Dialog::SliceTracks { pts } => {
                let mut go = false;
                window("Slice Tracks", [360.0, 200.0]).show(ctx, |ui| {
                    ui.weak("Cuts every track the line crosses. Coordinates are board millimetres.");
                    // Two rows, Start and End; pts holds x0, y0 (start) then x1, y1 (end).
                    let defs = [
                        table::ColumnDef::new("point", "Point", true, 80.0),
                        table::ColumnDef::new("x", "X (mm)", true, 120.0),
                        table::ColumnDef::new("y", "Y (mm)", true, 120.0),
                    ];
                    let mut saved = table::SavedColumns::load(ui.ctx(), "slice_pts", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let mut no_sel = None;
                    table::Table::new("slice_pts", &[]).not_selectable().columns(&mut saved.set, &defs).show(
                        ui,
                        2,
                        &mut no_sel,
                        &mut |ui, row, col, rect, _| match ids[col].as_str() {
                            "point" => table::cell_text(ui, rect, if row == 0 { "Start" } else { "End" }, ui_kit::pal::TEXT),
                            "x" => {
                                let mut cu = table::cell_ui(ui, rect);
                                cu.add(egui::TextEdit::singleline(&mut pts[row * 2]).desired_width(80.0));
                            }
                            _ => {
                                let mut cu = table::cell_ui(ui, rect);
                                cu.add(egui::TextEdit::singleline(&mut pts[row * 2 + 1]).desired_width(80.0));
                            }
                        },
                        &mut |_, _| {},
                    );
                    saved.end(ui);
                    ui_kit::dialog_buttons(ui, |ui| {
                        if ui.button("Slice").clicked() {
                            go = true;
                        }
                        ui_kit::dialog_right(ui, |ui| {
                            if ui.button("Close").clicked() {
                                keep = false;
                            }
                        });
                    });
                });
                if go {
                    let parsed: Option<[f32; 4]> = (|| {
                        Some([
                            pts[0].trim().parse().ok()?,
                            pts[1].trim().parse().ok()?,
                            pts[2].trim().parse().ok()?,
                            pts[3].trim().parse().ok()?,
                        ])
                    })();
                    match parsed {
                        Some(v) => {
                            self.status = match self.slice_tracks_at(v) {
                                Ok(0) => "No track crosses that line".into(),
                                Ok(n) => format!("Sliced {n} tracks"),
                                Err(e) => e,
                            };
                            keep = false;
                        }
                        None => self.status = "Enter the four coordinates as numbers (mm)".into(),
                    }
                }
            }
            Dialog::PickSheetChild { choices, pick, sym, filter } => {
                window("Component Sheet", [360.0, 320.0]).show(ctx, |ui| {
                    ui.label("Choose the schematic sheet this component sheet links.");
                    ui.label("Its name and entries follow that sheet's name and ports.");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Search");
                        ui.add(egui::TextEdit::singleline(filter).desired_width(240.0).hint_text("Sheet name"));
                    });
                    let needle = filter.trim().to_lowercase();
                    let shown: Vec<usize> = (0..choices.len())
                        .filter(|&k| needle.is_empty() || choices[k].to_lowercase().contains(&needle))
                        .collect();
                    if !shown.contains(&*pick) {
                        *pick = shown.first().copied().unwrap_or(0);
                    }
                    egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                        for &k in &shown {
                            if ui.selectable_label(*pick == k, choices[k].as_str()).clicked() {
                                *pick = k;
                            }
                        }
                        if shown.is_empty() {
                            ui.label("No sheet matches.");
                        }
                    });
                    match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                        Some(0) => {
                            if let Some(name) = shown.contains(&*pick).then(|| choices[*pick].clone()) {
                                acts.push(Action::LinkComponentSheet(*sym, name));
                                keep = false;
                            }
                        }
                        Some(1) => {
                            acts.push(Action::CancelComponentSheet);
                            keep = false;
                        }
                        _ => {}
                    }
                });
            }
            Dialog::PlacePart | Dialog::PlaceComponent => {
                let pcb_side = matches!(dialog, Dialog::PlaceComponent);
                // The project library first, then the general library.
                let items = self.placeable_components();
                window(if pcb_side { "Place Component" } else { "Place Part" }, [580.0, 440.0]).show(ctx, |ui| {
                    ui.label("Choose what to place, then click on the document.");
                    ui.add_space(4.0);
                    // name, description, footprint, library item (index), or the power object's tool name
                    type PlaceRow = (String, String, String, Option<usize>, Option<&'static str>);
                    let mut rows: Vec<PlaceRow> = vec![];
                    for (i, lc) in items.iter().enumerate() {
                        if !pcb_side && lc.symbol.is_none() {
                            continue;
                        }
                        rows.push((
                            lc.name.clone(),
                            lc.description.clone(),
                            lc.footprints.first().cloned().unwrap_or_else(|| "-".into()),
                            Some(i),
                            None,
                        ));
                    }
                    if !pcb_side {
                        for name in ["Ground Port", "Power Port", "Sheet Port"] {
                            rows.push((name.into(), "Power object".into(), "-".into(), None, Some(name)));
                        }
                    }
                    // The rows in the sort's order (a header click); `view.data` maps the shown rows to `rows`.
                    let defs = [
                        table::ColumnDef::new("name", "Name", true, 130.0),
                        table::ColumnDef::new("description", "Description", true, 240.0),
                        table::ColumnDef::new("footprint", "Footprint", true, 120.0),
                    ];
                    let mut saved = table::SavedColumns::load(ui.ctx(), "place_lib", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let view = table::ListOrder::new(ui.ctx(), "place_lib", &ids, rows.len(), &["name", "description", "footprint"], |i, c| {
                        table::SortVal::Text(match c {
                            "name" => rows[i].0.clone(),
                            "description" => rows[i].1.clone(),
                            _ => rows[i].2.clone(),
                        })
                    });
                    let mut sel = None;
                    let mut clicked: Option<usize> = None;
                    let table = view.apply(
                        table::Table::new("place_lib", &[]).not_selectable().columns(&mut saved.set, &defs),
                        &mut clicked,
                    );
                    table.show(
                        ui,
                        rows.len(),
                        &mut sel,
                        &mut |ui, row, col, rect, _| {
                            let (name, desc, fp, lib, tool) = &rows[view.data(row)];
                            match ids[col].as_str() {
                                "name" => {
                                    let mut cu = table::cell_ui(ui, rect);
                                    if cu.button(name.as_str()).clicked() {
                                        match (lib, tool) {
                                            (Some(i), _) => acts.push(Action::PlaceLib(*i)),
                                            (_, Some(t)) => acts.push(Action::SetTool(Tool::Place(t))),
                                            _ => {}
                                        }
                                        keep = false;
                                    }
                                }
                                "description" => table::cell_text(ui, rect, desc, ui_kit::pal::TEXT),
                                _ => table::cell_text(ui, rect, fp, ui_kit::pal::TEXT),
                            }
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), "place_lib", clicked);
                    saved.end(ui);
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::Variants { pi, new_name } => {
                let pi = *pi;
                let Some(p) = self.ws.projects.get_mut(pi) else { return false };
                window(&format!("Variant Management - {}", p.name), [480.0, 300.0]).show(ctx, |ui| {
                    ui.label("Double-click a variant in the Projects panel, or pick one here, to make it current.");
                    ui.add_space(4.0);
                    let mut remove = None;
                    for (vi, v) in p.variants.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut p.current_variant, vi, v.as_str());
                            if vi > 0 && crate::ui_kit::small_bordered_button(ui, "Remove").clicked() {
                                remove = Some(vi);
                            }
                        });
                    }
                    if let Some(vi) = remove {
                        // Index 0 ([No Variations]) has no Remove button, so this cannot fail; the
                        // call also drops the variant's definition (`variant_defs`).
                        let name = p.variants[vi].clone();
                        let _ = p.remove_variant(&name);
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(new_name).hint_text("New variant name").desired_width(200.0));
                        if ui.button("Add Variant").clicked() && !new_name.trim().is_empty() {
                            p.variants.push(new_name.trim().to_string());
                            new_name.clear();
                        }
                    });
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Close").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::ProjectOptions { .. } => keep = self.project_options_dialog(ctx, dialog),
            Dialog::ProjectOptions2 { .. } => keep = self.project_options2_dialog(ctx, dialog),
            Dialog::CopyRoomFormat { .. } => keep = self.copy_room_format_dialog(ctx, dialog, acts),
            Dialog::ProjectDocs { pi } => {
                let pi = *pi;
                let Some(p) = self.ws.projects.get(pi) else { return false };
                window(&format!("Project Documents - {}", p.name), [400.0, 300.0]).show(ctx, |ui| {
                    ui.set_min_width(320.0);
                    for d in &p.docs {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            ui_kit::paint_icon(ui.painter(), r, doc_icon(&d.kind));
                            if ui.selectable_label(self.active == Some(d.id), doc_label(p, d)).clicked() {
                                acts.push(Action::OpenDoc(d.id));
                                keep = false;
                            }
                        });
                    }
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Close").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::LayerStack { draft, sel, note } => {
                let Some(id) = self.active else { return false };
                self.state(id);
                let st = self.states.get_mut(&id).unwrap();
                let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut self.ws, id) else {
                    return false;
                };
                window("Layer Stack Manager", [510.0, 370.0]).show(ctx, |ui| {
                    let n = draft.layers.len();
                    // The layers in their stack order: no sort, the columns can be chosen.
                    let defs = [
                        table::ColumnDef::new("name", "Name", true, 120.0),
                        table::ColumnDef::new("type", "Type", true, 110.0),
                        table::ColumnDef::new("material", "Material", true, 150.0),
                        table::ColumnDef::new("thickness", "Thickness", true, 110.0),
                        table::ColumnDef::new("dk", "Dk", true, 60.0),
                    ];
                    let mut saved = table::SavedColumns::load(ui.ctx(), "layer_stack", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    table::Table::new("layer_stack", &[]).columns(&mut saved.set, &defs).show(
                        ui,
                        n,
                        sel,
                        &mut |ui, row, col, rect, _| match ids[col].as_str() {
                            "name" => table::cell_text(ui, rect, draft.layers[row].name.as_str(), ui_kit::pal::TEXT),
                            "type" => table::cell_text(ui, rect, draft.layers[row].kind.label(), ui_kit::pal::TEXT),
                            "material" => {
                                let mut cu = table::cell_ui(ui, rect);
                                cu.add(egui::TextEdit::singleline(&mut draft.layers[row].material).desired_width(rect.width() - 12.0));
                            }
                            "thickness" => {
                                let mut cu = table::cell_ui(ui, rect);
                                let mut mm = draft.layers[row].thickness.mm();
                                if cu
                                    .add(egui::DragValue::new(&mut mm).speed(0.005).range(0.0..=5.0).suffix(" mm").fixed_decimals(3))
                                    .changed()
                                {
                                    draft.layers[row].thickness = Nm::from_mm_f32(mm);
                                }
                            }
                            _ => {
                                let mut cu = table::cell_ui(ui, rect);
                                if draft.layers[row].kind == StackKind::Dielectric {
                                    cu.add(egui::DragValue::new(&mut draft.layers[row].dk).speed(0.05).range(1.0..=20.0).fixed_decimals(2));
                                } else {
                                    cu.label("-");
                                }
                            }
                        },
                        &mut |_, _| {},
                    );
                    saved.end(ui);
                    ui.add_space(6.0);
                    ui.label(format!("Total thickness: {:.3} mm", draft.total_thickness().mm()));
                    if !note.is_empty() {
                        ui.colored_label(Color32::from_rgb(0xff, 0x9a, 0x7a), note.as_str());
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let has_sel = sel.is_some();
                        if ui
                            .add_enabled(has_sel, egui::Button::new("Add Layer"))
                            .on_hover_text("Adds a mid copper layer below the selected row")
                            .clicked()
                        {
                            if let Some(i) = *sel {
                                note.clear();
                                if !draft.add_mid_layer(i) {
                                    *note = "No copper layer can go below that row.".into();
                                }
                            }
                        }
                        if ui
                            .add_enabled(has_sel, egui::Button::new("Delete Layer"))
                            .on_hover_text("Top and Bottom copper cannot be removed")
                            .clicked()
                        {
                            if let Some(i) = *sel {
                                note.clear();
                                if draft.remove(i) {
                                    *sel = None;
                                } else {
                                    *note = "This layer cannot be removed.".into();
                                }
                            }
                        }
                    });
                    {
                        let clicked = ui_kit::dialog_labels(ui, &["OK", "Cancel"]);
                        if clicked == Some(0) {
                            pcb::push_undo(p, &mut st.pcb);
                            p.stackup = draft.clone();
                            if st.pcb.layer.is_copper() && !p.stackup.copper_layers().contains(&st.pcb.layer) {
                                st.pcb.layer = Layer::Top;
                            }
                            st.modified = true;
                            st.pcb.edit_gen += 1;
                            keep = false;
                        }
                        if clicked == Some(1) {
                            keep = false;
                        }
                    }
                });
            }
            Dialog::Help(n) => {
                let n = *n;
                let title = match n {
                    0 => format!("New in {APP_NAME}"),
                    1 => format!("Exploring {APP_NAME}"),
                    _ => "Shortcut Keys".to_string(),
                };
                window(&title, if n == 2 { [580.0, 580.0] } else { [620.0, 380.0] }).show(ctx, |ui| {
                    ui.set_max_width(520.0);
                    match n {
                        0 => {
                            for l in [
                                "Every menu is back as in the original; what isn't built yet is greyed out, online-only entries are gone.",
                                "Panels can move between the left and right side and fold to the window edge.",
                                "Document tabs: split the view or open a document in a new window (as many as you like).",
                                "Preferences opens in its own window; System > Shortcut Keys lets you set every key.",
                                "Local component library and an AI assistant connection (MCP).",
                                "Properties of a part: Designator, Comment, Description, Type, Location and Parameters.",
                                "Edit menu: cut, copy, paste, find and replace, increment part number.",
                                "Measure Distance (Ctrl+M) on schematics and boards.",
                                "Cross probe between a schematic part and its board footprint.",
                                "Pick-and-place and bill of materials export under File > Export.",
                            ] {
                                ui.label(format!("•  {l}"));
                            }
                        }
                        1 => {
                            for l in [
                                "1. Click a document in the Projects panel to open it.",
                                "2. On a schematic, pick a tool in the floating bar and click on the sheet. Space rotates, Esc stops.",
                                "3. Design > Update PCB Document sends the parts to the board.",
                                "4. On the board, Route > Interactive Routing (Ctrl+W) draws tracks on the current layer.",
                                "5. Tools > Design Rule Check lists problems in Messages; Shift+Ctrl+F3 steps through them.",
                                "6. Reports > Bill of Materials lists every part; File > Export saves CSV files.",
                                "Right-drag pans, the mouse wheel zooms, Home fits everything.",
                            ] {
                                ui.label(l);
                            }
                        }
                        _ => {
                            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                                let mut rows: Vec<(String, String)> = vec![];
                                for c in keys::COMMANDS {
                                    let k = self.key_of(c.id);
                                    if k.is_empty() {
                                        continue;
                                    }
                                    let note = c.scope.note();
                                    rows.push((
                                        k,
                                        if note.is_empty() {
                                            format!("{} > {}", c.section, c.label)
                                        } else {
                                            format!("{} > {}  ({note})", c.section, c.label)
                                        },
                                    ));
                                }
                                for (k, a) in [
                                    ("Ctrl+X / C / V", "Cut / Copy / Paste"),
                                    ("Space", "Rotate while placing"),
                                    ("Esc", "Stop the current tool"),
                                    ("Home", "Fit all objects"),
                                ] {
                                    rows.push((k.into(), a.into()));
                                }
                                let cells: Vec<Vec<String>> = rows.iter().map(|(k, a)| vec![k.clone(), a.clone()]).collect();
                                let defs = [
                                    table::ColumnDef::new("key", "Key", true, 170.0),
                                    table::ColumnDef::new("command", "Command", true, 380.0),
                                ];
                                let mut sel = None;
                                table::text_table(ui, "keys", &defs, &cells, &mut sel, table::TextOpts::plain(), &mut |_, _| {});
                            });
                        }
                    }
                    ui_kit::dialog_buttons(ui, |ui| {
                        if n >= 2 && ui.button("Change Shortcut Keys...").clicked() {
                            acts.push(Action::PreferencesAt("System/Shortcut Keys"));
                            keep = false;
                        }
                        ui_kit::dialog_right(ui, |ui| {
                            if ui.button("Close").clicked() {
                                keep = false;
                            }
                        });
                    });
                });
            }
            Dialog::Preferences { page, find, draft, open, keys } => {
                let mut r = PrefsResult::None;
                let esc = keys.capture.is_none();
                DlgWin::new("Preferences", shot)
                    .size([1000.0, 700.0])
                    .min_size([760.0, 500.0])
                    .embedded_size([960.0, 620.0])
                    .esc(esc)
                    .show(ctx, |ui| {
                        r = self.prefs_ui(ui, page, find, draft, open, keys);
                    });
                // Edit... / New... on the Project Defaults page ask for a library item to open as a document.
                if let Some((kind, name)) = new_project::take_lib_edit(ctx) {
                    acts.push(Action::EditLibraryItem(kind, name));
                }
                match r {
                    PrefsResult::Switch(classic) => {
                        // Same draft, other window: the choice is kept in the preferences too.
                        draft.classic_preferences = classic;
                        self.prefs.classic_preferences = classic;
                        if self.shot_path.is_none() {
                            self.prefs.save();
                        }
                        *dialog = prefs_ui2::make_prefs_dialog(classic, page, (**draft).clone(), &[]);
                    }
                    PrefsResult::Ok | PrefsResult::Apply => self.apply_prefs(draft, ctx),
                    _ => {}
                }
                if matches!(r, PrefsResult::Ok | PrefsResult::Cancel) {
                    keep = false;
                }
            }
            Dialog::PreferencesNew { page, find, draft, keys } => {
                let mut r = PrefsResult::None;
                let esc = keys.capture.is_none();
                DlgWin::new("Preferences", shot)
                    .size([1000.0, 700.0])
                    .min_size([760.0, 500.0])
                    .embedded_size([960.0, 620.0])
                    .esc(esc)
                    .show(ctx, |ui| {
                        r = self.prefs_ui2(ui, page, find, draft, keys);
                    });
                if let Some((kind, name)) = new_project::take_lib_edit(ctx) {
                    acts.push(Action::EditLibraryItem(kind, name));
                }
                match r {
                    PrefsResult::Switch(classic) => {
                        draft.classic_preferences = classic;
                        self.prefs.classic_preferences = classic;
                        if self.shot_path.is_none() {
                            self.prefs.save();
                        }
                        *dialog = prefs_ui2::make_prefs_dialog(classic, page, (**draft).clone(), &[]);
                    }
                    PrefsResult::Ok | PrefsResult::Apply => self.apply_prefs(draft, ctx),
                    _ => {}
                }
                if matches!(r, PrefsResult::Ok | PrefsResult::Cancel) {
                    keep = false;
                }
            }
            Dialog::CloseAsk { win } => {
                let w = *win;
                let others = self.windows.len();
                let mut close_ok = false;
                window("Close", [420.0, 120.0]).show(ctx, |ui| {
                    ui.set_min_width(380.0);
                    ui.label(format!("{} windows are open. What do you want to close?", others + 1));
                    ui.add_space(8.0);
                    // right to left: shown as "Close This Window  Close <app>  Cancel"
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            close_ok = true;
                        }
                        if ui.button(format!("Close {APP_NAME}")).on_hover_text("Closes every window").clicked() {
                            acts.push(Action::Exit);
                            close_ok = true;
                        }
                        if ui.button("Close This Window").clicked() {
                            acts.push(Action::CloseWindowOnly(w));
                            close_ok = true;
                        }
                    });
                });
                if close_ok {
                    keep = false;
                }
            }
            Dialog::CompEdit(st) => keep = self.comp_edit_dialog(ctx, st),
            Dialog::LibDelete { at } => {
                let name = self.lib.items.get(*at).map(|c| c.name.clone()).unwrap_or_default();
                let mut yes = false;
                window("Delete Component", [440.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!("Delete {name} from the local library?"));
                    ui.weak("Parts already placed on your documents stay as they are.");
                    match ui_kit::dialog_labels(ui, &["Delete", "Cancel"]) {
                        Some(0) => yes = true,
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if yes {
                    match self.lib.remove(*at) {
                        Ok(c) => self.status = format!("Deleted {} from the local library", c.name),
                        Err(e) => self.status = e,
                    }
                    keep = false;
                }
            }
            Dialog::Mcp => {
                let (running, recent) = self.mcp_status();
                let port = self.mcp.as_ref().map(|m| m.port).unwrap_or(self.prefs.mcp_port);
                let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "pcbcraft".into());
                let config = format!(
                    "{{\n  \"mcpServers\": {{\n    \"pcbcraft\": {{\n      \"command\": \"{}\",\n      \"args\": [\"--mcp\"]\n    }}\n  }}\n}}",
                    exe.replace('\\', "\\\\")
                );
                let url = format!("http://127.0.0.1:{port}/mcp");
                window("AI Assistant Connection (MCP)", [600.0, 640.0]).show(ctx, |ui| {
                    ui.set_min_width(560.0);
                    ui.label("An AI assistant (for example Claude) can read and edit your projects, schematics, boards and local components through MCP. The connection stays on this computer: nothing is sent online by this app.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, if running { Color32::from_rgb(0x3c, 0xc0, 0x5a) } else { Color32::GRAY });
                        ui.label(ui_kit::bold_text(if running { "On" } else { "Off" }));
                        if running {
                            ui.label(format!("listening on {url}  ·  {recent} request(s) in the last minute"));
                        }
                    });
                    if let Some(e) = &self.mcp_error {
                        ui.colored_label(Color32::from_rgb(0xf0, 0x70, 0x60), e);
                    }
                    ui.horizontal(|ui| {
                        if running {
                            if ui.button("Turn Off").clicked() {
                                acts.push(Action::McpSet(false));
                            }
                        } else if ui.button("Turn On").clicked() {
                            acts.push(Action::McpSet(true));
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(ui_kit::bold_text("Connect an assistant"));
                    ui.label("Assistants that start programs (Claude Desktop, Claude Code, ...): add this to their MCP settings.");
                    ui.add(egui::TextEdit::multiline(&mut config.clone()).code_editor().desired_rows(8).desired_width(540.0));
                    ui.horizontal(|ui| {
                        if ui.button("Copy settings").clicked() {
                            ui.ctx().copy_text(config.clone());
                        }
                        ui.weak("The assistant then opens this app by itself if it isn't running.");
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Assistants that connect by address (HTTP):");
                        ui.monospace(&url);
                        if crate::ui_kit::small_bordered_button(ui, "Copy").clicked() {
                            ui.ctx().copy_text(url.clone());
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(ui_kit::bold_text("What the assistant can do"));
                    egui::ScrollArea::vertical().id_salt("mcp_tools").max_height(120.0).show(ui, |ui| {
                        for (name, desc) in mcp::tool_summaries() {
                            ui.horizontal_wrapped(|ui| {
                                ui.monospace(name);
                                ui.weak(desc);
                            });
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(ui_kit::bold_text("Recent requests"));
                    egui::Frame::default().fill(pal::FIELD).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt("mcp_log").max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
                            ui.set_min_width(530.0);
                            if self.mcp_log.is_empty() {
                                ui.weak("No requests yet.");
                            }
                            for (time, text, ok) in &self.mcp_log {
                                let col = if *ok { pal::TEXT } else { Color32::from_rgb(0xf0, 0x70, 0x60) };
                                ui.label(RichText::new(format!("{time}  {text}")).color(col).monospace().size(11.0));
                            }
                        });
                    });
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Close").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::About => {
                let logo = self.logo_wide.as_ref().map(|t| (t.id(), t.size_vec2()));
                window("About", [470.0, 290.0]).embedded_size([450.0, 250.0]).show(ctx, |ui| {
                    match logo {
                        Some((id, size)) => {
                            let w = 360.0;
                            ui.add(egui::Image::new((id, vec2(w, w * size.y / size.x))));
                        }
                        None => {
                            ui.heading(APP_NAME);
                        }
                    }
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.label("A cross-platform electronics design workspace built with Rust and egui.");
                    ui.label("Projects, schematics, PCB layout in 2D and 3D, bill of materials,");
                    ui.label("scripts, a local component library and an AI assistant connection (MCP).");
                    ui.label("Works fully offline: projects and components are saved on this computer.");
                    ui_kit::dialog_confirm(ui, |ui| {
                        if ui.button("Close").clicked() {
                            keep = false;
                        }
                    });
                });
            }
        }
        if DlgWin::take_cancel(ctx) {
            keep = false;
        }
        if !keep {
            DlgWin::forget_pos(ctx);
        }
        keep
    }
}

#[cfg(test)]
mod pref_tree_tests {
    use super::*;

    #[test]
    fn every_page_marked_as_done_is_in_the_tree() {
        for key in PREF_DONE {
            let (group, page) = key.split_once('/').expect("group/page");
            let pages = PREF_TREE.iter().find(|(g, _)| *g == group).map(|(_, p)| *p).unwrap_or(&[]);
            assert!(pages.contains(&page), "{key} is not a page of the tree");
        }
    }

    #[test]
    fn most_pages_of_the_tree_are_still_not_implemented() {
        let all: usize = PREF_TREE.iter().map(|(_, p)| p.len()).sum();
        assert!(PREF_DONE.len() < all, "{} of {all} pages are marked as done", PREF_DONE.len());
    }
}

#[cfg(test)]
mod esc_tests {
    use super::*;

    fn key(k: Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    /// One frame of a dialog with an empty body; true when it asked to close.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>) -> bool {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                DlgWin::new("Esc test", true).show(ctx, |ui| {
                    ui.label("body");
                });
            },
        );
        DlgWin::take_cancel(ctx)
    }

    #[test]
    fn escape_asks_before_closing_escape_again_is_no_enter_is_yes() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        frame(&ctx, vec![]);
        assert!(!frame(&ctx, vec![key(Key::Escape)]), "Escape only asks");
        assert!(!frame(&ctx, vec![]), "the question waits");
        assert!(!frame(&ctx, vec![key(Key::Escape)]), "Escape again is No");
        assert!(!frame(&ctx, vec![]), "still open after No");
        assert!(!frame(&ctx, vec![key(Key::Escape)]));
        assert!(frame(&ctx, vec![key(Key::Enter)]), "Enter is Yes: the window closes");
    }
}
