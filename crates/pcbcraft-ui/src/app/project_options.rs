//! Project Options window (Project > Project Options): "Options for PCB Project <name>" with ten
//! tabs. This file draws the window and the tabs General, Error Reporting, Connection Matrix and
//! Class Generation; the other six are drawn by `po_tabs_b.rs`. The window edits a copy of the
//! project (`PoState::draft`); OK applies the options of the copy to the project, Cancel drops it.
use super::*;
use crate::model::ClassScope;
use crate::netlist::erc::{ErcLevel, ErcSettings, CONN_TYPES, ERROR_CHECKS, N_CONN};
use crate::ui_kit::{self, pal};
use std::collections::HashSet;

/// The tabs in order.
pub const TABS: [&str; 10] = [
    "General",
    "Error Reporting",
    "Connection Matrix",
    "Class Generation",
    "Comparator",
    "ECO Generation",
    "Options",
    "Multi-Channel",
    "Parameters",
    "Device Sheets",
];

/// Tabs whose settings nothing in the project reads yet (saved, but no effect): their tab carries the
/// warning sign and the page starts with a note. The Options tab marks its own unread fields instead.
pub const TABS_TODO: [bool; 10] = [true, false, false, true, true, true, false, true, false, true];

/// Colours of the report levels (the legend of the Connection Matrix tab).
pub fn level_color(l: ErcLevel) -> Color32 {
    match l {
        ErcLevel::Fatal => Color32::from_rgb(0xf2, 0x55, 0x3f),
        ErcLevel::Error => Color32::from_rgb(0xff, 0xad, 0x3c),
        ErcLevel::Warning => Color32::from_rgb(0xff, 0xf0, 0x80),
        ErcLevel::NoReport => Color32::from_rgb(0x8e, 0xde, 0xad),
    }
}

/// Level as shown in the lists (No Report / Warning / Error / Fatal Error).
pub fn level_label(l: ErcLevel) -> &'static str {
    match l {
        ErcLevel::NoReport => "No Report",
        ErcLevel::Warning => "Warning",
        ErcLevel::Error => "Error",
        ErcLevel::Fatal => "Fatal Error",
    }
}

const LEVELS: [ErcLevel; 4] = [ErcLevel::NoReport, ErcLevel::Warning, ErcLevel::Error, ErcLevel::Fatal];

/// State of the open window.
pub struct PoState {
    /// Copy of the project being edited.
    pub draft: Project,
    pub tab: usize,
    /// Collapsed groups of the Error Reporting list.
    pub closed: HashSet<&'static str>,
}

impl PoState {
    pub fn new(project: &Project, tab: usize) -> PoState {
        PoState {
            draft: project.clone(),
            tab: tab.min(TABS.len() - 1),
            closed: HashSet::new(),
        }
    }
}

/// The ERC settings with the table that has the standard values stored as "none", so projects that
/// were not customised do not get a table written into their file.
pub fn normalize_erc(erc: Option<ErcSettings>) -> Option<ErcSettings> {
    erc.map(|mut s| {
        s.fit_matrix();
        s
    })
    .filter(|s| *s != ErcSettings::standard())
}

/// OK: the options and the ERC settings of the draft go into the project. True when anything changed.
pub fn apply_options(live: &mut Project, draft: &Project) -> bool {
    let erc = normalize_erc(draft.erc_matrix.clone());
    let changed = live.options != draft.options || live.erc_matrix != erc;
    live.options = draft.options.clone();
    live.erc_matrix = erc;
    changed
}

/// "Set To Installation Defaults": puts the tab back to its standard values.
pub fn reset_tab(p: &mut Project, tab: usize) {
    let mut s = p.erc_settings();
    match tab {
        0 => p.options.general = Default::default(),
        1 => {
            s.reset_check_levels();
            p.erc_matrix = Some(s);
        }
        2 => {
            s.reset_matrix();
            p.erc_matrix = Some(s);
        }
        3 => p.options.class_gen = Default::default(),
        4 => p.options.comparator = Default::default(),
        5 => p.options.eco = Default::default(),
        6 => p.options.options = Default::default(),
        7 => p.options.multi_channel = Default::default(),
        8 => p.options.parameters = Default::default(),
        9 => p.options.device_sheets = Default::default(),
        _ => {}
    }
}

/// Whether the tab already has its standard values (the reset button is greyed then).
pub fn tab_is_default(p: &Project, tab: usize) -> bool {
    let mut q = p.clone();
    reset_tab(&mut q, tab);
    // Compare through the normalised settings: "no table" and "standard table" are the same.
    normalize_erc(q.erc_matrix.clone()) == normalize_erc(p.erc_matrix.clone()) && q.options == p.options
}

fn group_frame(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    egui::Frame::new()
        .stroke(Stroke::new(1.0_f32, pal::PANEL_LINE))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(ui_kit::bold_text(title));
            ui.add_space(4.0);
            body(ui);
        });
}

fn draw_general(ui: &mut egui::Ui, p: &mut Project) {
    let g = &mut p.options.general;
    group_frame(ui, "General", |ui| {
        ui.horizontal_top(|ui| {
            ui.label("Description:");
            let w = (ui.available_width() * 0.66).max(200.0);
            ui.add(egui::TextEdit::multiline(&mut g.description).desired_rows(14).desired_width(w));
        });
    });
}

pub(super) fn draw_error_reporting(ui: &mut egui::Ui, s: &mut ErcSettings, closed: &mut HashSet<&'static str>, height: f32) -> bool {
    let mut changed = false;
    let w = ui.available_width();
    let col_x = (w * 0.74).max(300.0);
    // Header row.
    let (hr, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    ui.painter().rect_filled(hr, 0.0, Color32::from_rgb(0x4e, 0x4e, 0x4e));
    ui.painter().text(
        hr.left_center() + vec2(4.0, 0.0),
        Align2::LEFT_CENTER,
        "Violation Type Description",
        FontId::proportional(13.0),
        pal::TEXT,
    );
    ui.painter().text(
        hr.left_center() + vec2(col_x + 4.0, 0.0),
        Align2::LEFT_CENTER,
        "Report Mode",
        FontId::proportional(13.0),
        pal::TEXT,
    );
    let list_h = (height - 20.0 - 30.0).max(80.0);
    egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut groups: Vec<&'static str> = vec![];
        for c in ERROR_CHECKS {
            if !groups.contains(&c.group) {
                groups.push(c.group);
            }
        }
        for g in groups {
            let open = !closed.contains(g);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_rgb(0x30, 0x30, 0x30));
            let tri = if open { "▾" } else { "▸" };
            ui.painter().text(
                r.left_center() + vec2(6.0, 0.0),
                Align2::LEFT_CENTER,
                tri,
                FontId::proportional(12.0),
                pal::TEXT,
            );
            ui.painter()
                .text(r.left_center() + vec2(20.0, 0.0), Align2::LEFT_CENTER, g, FontId::proportional(13.0), pal::TEXT);
            if resp.clicked() {
                if open {
                    closed.insert(g);
                } else {
                    closed.remove(g);
                }
            }
            if !open {
                continue;
            }
            for c in ERROR_CHECKS.iter().filter(|c| c.group == g) {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
                ui.painter().text(
                    r.left_center() + vec2(28.0, 0.0),
                    Align2::LEFT_CENTER,
                    c.label,
                    FontId::proportional(13.0),
                    pal::TEXT,
                );
                if !c.run {
                    resp.on_hover_text("Stored in the project; the ERC does not perform this check yet");
                }
                let cur = s.level_of(c.id);
                let icon = Rect::from_min_size(r.min + vec2(col_x + 6.0, 3.0), vec2(12.0, 12.0));
                ui_kit::paint_swatch(ui.painter(), icon, level_color(cur), false);
                let cell = Rect::from_min_size(r.min + vec2(col_x + 24.0, 0.0), vec2(120.0, 18.0));
                let mut pick = None;
                ui.put(cell, |ui: &mut egui::Ui| {
                    crate::ui_kit::combo(ui, ("po_level", c.id), level_label(cur), crate::ui_kit::ComboW::Medium, |ui| {
                        for l in LEVELS {
                            if ui.selectable_label(l == cur, level_label(l)).clicked() {
                                pick = Some(l);
                            }
                        }
                    })
                    .response
                });
                if let Some(l) = pick {
                    changed |= s.set_check_level(c.id, l);
                }
            }
        }
    });
    ui.add_space(4.0);
    changed |= ui
        .checkbox(&mut s.report_suppressed, "Report Suppressed Violations in Messages Panel")
        .changed();
    changed
}

pub(super) fn draw_matrix(ui: &mut egui::Ui, s: &mut ErcSettings) -> bool {
    let mut changed = false;
    let pitch = 18.0;
    let cell = 14.0;
    let head_h = 142.0;
    let font = FontId::proportional(12.0);
    let (area, _) = ui.allocate_exact_size(vec2(pitch * N_CONN as f32 + 190.0, head_h + pitch * N_CONN as f32 + 10.0), Sense::hover());
    let x0 = area.left() + 14.0;
    let y0 = area.top() + head_h;
    let p = ui.painter().clone();
    // Column headers, rotated to read from bottom to top.
    for (c, t) in CONN_TYPES.iter().enumerate() {
        let galley = p.layout_no_wrap(t.name().to_string(), font.clone(), pal::TEXT);
        let h = galley.size().y;
        let pos = pos2(x0 + pitch * c as f32 + cell / 2.0 - h / 2.0, y0 - 6.0);
        p.add(egui::epaint::TextShape::new(pos, galley, pal::TEXT).with_angle(-std::f32::consts::FRAC_PI_2));
    }
    for (r, rt) in CONN_TYPES.iter().enumerate() {
        let y = y0 + pitch * r as f32;
        for (c, ct) in CONN_TYPES.iter().enumerate().skip(r) {
            let rect = Rect::from_min_size(pos2(x0 + pitch * c as f32, y), vec2(cell, cell));
            let lv = s.cell(*rt, *ct);
            let resp = ui.interact(rect, ui.id().with(("mx", r, c)), Sense::click());
            ui_kit::paint_swatch(&p, rect, level_color(lv), false);
            if resp.hovered() {
                p.rect_stroke(rect.expand(1.0), 1.0, Stroke::new(1.5_f32, Color32::WHITE), StrokeKind::Outside);
            }
            let resp = resp.on_hover_text(format!("{} / {}: {}", rt.name(), ct.name(), level_label(lv)));
            if resp.clicked() {
                s.cycle_cell(*rt, *ct);
                changed = true;
            }
        }
        p.text(
            pos2(x0 + pitch * N_CONN as f32 + 4.0, y + cell / 2.0),
            Align2::LEFT_CENTER,
            rt.name(),
            font.clone(),
            pal::TEXT,
        );
    }
    // Legend, bottom-left under the staircase.
    let ly = y0 + pitch * 11.5;
    for (i, l) in [ErcLevel::Fatal, ErcLevel::Error, ErcLevel::Warning, ErcLevel::NoReport]
        .into_iter()
        .enumerate()
    {
        let r = Rect::from_min_size(pos2(x0, ly + 20.0 * i as f32), vec2(cell, cell));
        ui_kit::paint_swatch(&p, r, level_color(l), false);
        p.text(r.right_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, level_label(l), font.clone(), pal::TEXT);
    }
    changed
}

fn draw_class_gen(ui: &mut egui::Ui, p: &mut Project) {
    let sheets: Vec<String> = p.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.name.clone()).collect();
    let folder = p.folder.clone();
    // How many instances of each sheet the hierarchy has (a repeated sheet makes one room per instance).
    let all_instances = crate::netlist::hier::instances(p);
    let instances: Vec<usize> = sheets.iter().map(|n| all_instances.iter().filter(|i| i.document == *n).count()).collect();
    let c = &mut p.options.class_gen;
    group_frame(ui, "Automatically Generated Classes", |ui| {
        egui::Grid::new("po_cg_auto").num_columns(2).spacing(vec2(40.0, 6.0)).show(ui, |ui| {
            ui.checkbox(&mut c.bus_net_classes, "Generate Net Classes for Buses");
            ui.checkbox(&mut c.bus_section_net_classes, "Generate Separate Net Classes for Bus Sections");
            ui.end_row();
            ui.checkbox(&mut c.component_net_classes, "Generate Net Classes for Components");
            ui.checkbox(&mut c.harness_net_classes, "Generate Net Classes for Named Signal Harnesses");
            ui.end_row();
        });
        ui.add_space(6.0);
        {
            use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            let defs = [
                ColumnDef::new("sheet", "Sheet Name", true, 130.0),
                ColumnDef::new("instances", "Instances", true, 70.0),
                ColumnDef::new("path", "Full Path", true, 150.0),
                ColumnDef::new("classes", "Component Classes", true, 150.0),
                ColumnDef::new("rooms", "Create Room", true, 110.0),
                ColumnDef::new("scope", "Scope", true, 130.0),
                ColumnDef::new("structure", "Generate Structure", true, 150.0),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), "po_cg_sheets_table", &defs);
            let ids = saved.set.visible_ids(&defs);
            let view = ListOrder::new(
                ui.ctx(),
                "po_cg_sheets_table",
                &ids,
                sheets.len(),
                &["sheet", "instances", "path", "classes", "rooms", "scope", "structure"],
                |i, col| {
                    let name = &sheets[i];
                    let s = c.sheet(name);
                    match col {
                        "sheet" => SortVal::Text(name.clone()),
                        "instances" => SortVal::Num(instances[i] as f64),
                        "path" => SortVal::Text(if folder.is_empty() {
                            name.clone()
                        } else {
                            format!("{}/{}", folder.trim_end_matches('/'), name)
                        }),
                        "classes" => SortVal::Num(if s.component_class { 1.0 } else { 0.0 }),
                        "rooms" => SortVal::Num(if s.rooms { 1.0 } else { 0.0 }),
                        "scope" => SortVal::Text(s.scope.label().to_string()),
                        _ => SortVal::Num(if s.structure { 1.0 } else { 0.0 }),
                    }
                },
            );
            let mut none = None;
            let mut clicked: Option<usize> = None;
            let table = view.apply(
                Table::new("po_cg_sheets_table", &[])
                    .columns(&mut saved.set, &defs)
                    .not_selectable()
                    .height(170.0),
                &mut clicked,
            );
            table.show(
                ui,
                sheets.len(),
                &mut none,
                &mut |ui, pos, col, rect, _| {
                    let i = view.data(pos);
                    let name = &sheets[i];
                    let mut row = c.sheet(name);
                    let before = row.clone();
                    match ids[col].as_str() {
                        "sheet" => cell_text(ui, rect, name, pal::TEXT),
                        "instances" => cell_text(ui, rect, &instances[i].to_string(), pal::WEAK),
                        "path" => {
                            let path = if folder.is_empty() {
                                name.clone()
                            } else {
                                format!("{}/{}", folder.trim_end_matches('/'), name)
                            };
                            cell_text(ui, rect, &path, pal::WEAK);
                        }
                        "classes" => {
                            cell_ui(ui, rect).checkbox(&mut row.component_class, "");
                        }
                        "rooms" => {
                            cell_ui(ui, rect).checkbox(&mut row.rooms, "");
                        }
                        "scope" => {
                            let mut cu = cell_ui(ui, rect);
                            cell_combo(&mut cu, ("po_cg_scope", i), row.scope.label(), |ui| {
                                for sc in ClassScope::ALL {
                                    ui.selectable_value(&mut row.scope, sc, sc.label());
                                }
                            });
                        }
                        _ => {
                            cell_ui(ui, rect).checkbox(&mut row.structure, "");
                        }
                    }
                    if row != before {
                        *c.sheet_mut(name) = row;
                    }
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), "po_cg_sheets_table", clicked);
            saved.end(ui);
        }
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(c.summary(&sheets)).color(pal::WEAK)));
        ui.add(egui::Label::new(
            RichText::new("Create Room: Update PCB makes one room per instance of the sheet (a repeated sheet gets one room per copy, named after the sheet and its suffix). The room holds the parts of that instance; unchecking the sheet removes its rooms.")
                .color(pal::WEAK),
        ));
        ui.add(egui::Label::new(
            RichText::new("A sheet-level component class holds all the components of the sheet. A sheet-level net class does the same, except that with the scope Local Nets Only it holds only the nets that live on that sheet.")
                .color(pal::WEAK),
        ));
    });
    group_frame(ui, "User-Defined Classes", |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(&mut c.user_component_classes, "Generate Component Classes");
            ui.add_space(20.0);
            ui.add_enabled(
                c.user_component_classes,
                egui::Checkbox::new(&mut c.user_rooms, "Generate Rooms for Component Classes"),
            );
            ui.add_space(20.0);
            ui.checkbox(&mut c.user_net_classes, "Generate Net Classes");
        });
        ui.add(egui::Label::new(RichText::new(c.user_summary()).color(pal::WEAK)));
    });
    ui.add_space(4.0);
    ui.weak("Rooms are generated by Update PCB; the class choices are saved with the project and not generated yet.");
}

impl WorkbenchApp {
    /// The Project Options window. Edits `st.draft`; OK applies it, Cancel and the close button drop it.
    pub(super) fn project_options_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::ProjectOptions { pi, st } = dialog else { return true };
        let pi = *pi;
        if pi >= self.ws.projects.len() {
            return false;
        }
        let title = format!("Options for PCB Project {}", st.draft.name);
        let shot = self.shot_path.is_some();
        let mut keep = true;
        let mut apply = false;
        let mut switch = None;
        dialogs::DlgWin::new(&title, shot)
            .size([1030.0, 620.0])
            .min_size([760.0, 460.0])
            .embedded_size([1030.0, 620.0])
            .show(ctx, |ui| {
                switch = super::project_options2::window_choice(ui, false);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (i, t) in TABS.iter().enumerate() {
                        if ui.selectable_label(st.tab == i, *t).clicked() {
                            st.tab = i;
                        }
                        if TABS_TODO[i] {
                            ui_kit::todo_mark(ui);
                        }
                    }
                });
                ui.separator();
                let h = (ui.available_height() - 50.0).max(200.0);
                ui.allocate_ui(vec2(ui.available_width(), h), |ui| {
                    ui.set_min_height(h);
                    if TABS_TODO[st.tab] {
                        ui.horizontal(|ui| {
                            ui_kit::todo_mark(ui);
                            ui.weak("Not implemented yet: the settings on this tab are saved, but nothing in the project reads them.");
                        });
                        ui.add_space(4.0);
                    }
                    match st.tab {
                        0 => draw_general(ui, &mut st.draft),
                        1 => {
                            let mut s = st.draft.erc_settings();
                            if draw_error_reporting(ui, &mut s, &mut st.closed, h) {
                                st.draft.erc_matrix = Some(s);
                            }
                        }
                        2 => {
                            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                                let mut s = st.draft.erc_settings();
                                if draw_matrix(ui, &mut s) {
                                    st.draft.erc_matrix = Some(s);
                                }
                            });
                        }
                        3 => {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| draw_class_gen(ui, &mut st.draft));
                        }
                        t => {
                            // The tabs edit the project at index `pi`: the draft stands in for it while they draw.
                            std::mem::swap(&mut self.ws.projects[pi], &mut st.draft);
                            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| match t {
                                4 => self.po_comparator(ui, pi),
                                5 => self.po_eco(ui, pi),
                                6 => self.po_options(ui, pi),
                                7 => self.po_multi_channel(ui, pi),
                                8 => self.po_parameters(ui, pi),
                                _ => self.po_device_sheets(ui, pi),
                            });
                            std::mem::swap(&mut self.ws.projects[pi], &mut st.draft);
                        }
                    }
                });
                let can_reset = !tab_is_default(&st.draft, st.tab);
                match ui_kit::settings_footer(ui, can_reset, "Set To Defaults") {
                    Some(ui_kit::Footer::Reset) => reset_tab(&mut st.draft, st.tab),
                    // Apply writes the draft to the project and keeps the dialog open; OK also closes it.
                    Some(ui_kit::Footer::Apply) => apply = true,
                    Some(ui_kit::Footer::Ok) => {
                        apply = true;
                        keep = false;
                    }
                    Some(ui_kit::Footer::Cancel) => keep = false,
                    None => {}
                }
            });
        if dialogs::DlgWin::take_cancel(ctx) {
            keep = false;
        }
        // `window_choice` gives Some(true) for Classic and Some(false) for New.
        if let Some(to_classic) = switch {
            self.set_po_classic_pref(to_classic);
            if !to_classic {
                // The new window on the same draft: its Classes page and the rest start from the draft.
                let mut st2 = super::project_options2::Po2State::new(&st.draft, 0, 0);
                st2.closed = st.closed.clone();
                self.dialog = Some(Dialog::ProjectOptions2 { pi, st: Box::new(st2) });
                return false;
            }
        }
        if apply && apply_options(&mut self.ws.projects[pi], &st.draft) {
            self.mark_project_modified(pi);
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::erc::{self, ConnType};

    fn project() -> Project {
        Project::new("T.PrjPcb".into())
    }

    #[test]
    fn matrix_is_17_by_17_with_the_standard_values() {
        let s = project().erc_settings();
        assert_eq!(s.matrix.len(), 17);
        assert!(s.matrix.iter().all(|r| r.len() == 17));
        assert_eq!(CONN_TYPES.len(), 17);
        assert_eq!(s.cell(ConnType::InputPin, ConnType::UnspecifiedPort), ErcLevel::Warning);
        assert_eq!(s.cell(ConnType::OutputSheetEntry, ConnType::OutputSheetEntry), ErcLevel::Error);
        assert_eq!(s.cell(ConnType::UnspecifiedSheetEntry, ConnType::Unconnected), ErcLevel::Warning);
    }

    #[test]
    fn ok_applies_and_cancel_discards() {
        let mut live = project();
        let mut st = PoState::new(&live, 0);
        st.draft.options.general.description = "Amplifier".into();
        let mut s = st.draft.erc_settings();
        s.cycle_cell(ConnType::InputPin, ConnType::InputPin);
        st.draft.erc_matrix = Some(s);
        // Cancel: the draft is dropped, the project did not change.
        assert_eq!(live.options.general.description, "");
        assert!(live.erc_matrix.is_none());
        // OK.
        assert!(apply_options(&mut live, &st.draft));
        assert_eq!(live.options.general.description, "Amplifier");
        assert_eq!(live.erc_settings().cell(ConnType::InputPin, ConnType::InputPin), ErcLevel::Warning);
        // Applying the same draft again changes nothing.
        assert!(!apply_options(&mut live, &st.draft));
    }

    #[test]
    fn an_untouched_table_is_not_stored() {
        let mut live = project();
        let mut draft = live.clone();
        draft.erc_matrix = Some(ErcSettings::standard());
        assert!(!apply_options(&mut live, &draft));
        assert!(live.erc_matrix.is_none());
    }

    #[test]
    fn reset_tab_puts_each_tab_back() {
        let mut p = project();
        p.options.general.description = "x".into();
        p.options.class_gen.bus_net_classes = false;
        let mut s = p.erc_settings();
        s.cycle_cell(ConnType::IoPin, ConnType::IoPin);
        s.set_check_level("circular_dependency", ErcLevel::Warning);
        p.erc_matrix = Some(s);
        assert!(!tab_is_default(&p, 0) && !tab_is_default(&p, 1) && !tab_is_default(&p, 2) && !tab_is_default(&p, 3));
        reset_tab(&mut p, 2);
        assert!(tab_is_default(&p, 2));
        assert!(!tab_is_default(&p, 1), "the matrix reset leaves the check levels alone");
        reset_tab(&mut p, 1);
        reset_tab(&mut p, 0);
        reset_tab(&mut p, 3);
        assert!((0..TABS.len()).all(|t| tab_is_default(&p, t)));
        assert!(normalize_erc(p.erc_matrix.clone()).is_none());
    }

    #[test]
    fn level_names_and_colours_are_distinct() {
        let cols: Vec<Color32> = LEVELS.iter().map(|l| level_color(*l)).collect();
        for i in 0..cols.len() {
            for j in i + 1..cols.len() {
                assert_ne!(cols[i], cols[j]);
            }
        }
        assert_eq!(level_label(ErcLevel::Fatal), "Fatal Error");
        let _ = erc::level_name(ErcLevel::Fatal);
    }
}
