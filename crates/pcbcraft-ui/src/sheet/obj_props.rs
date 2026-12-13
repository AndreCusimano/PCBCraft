//! Properties panel content for the schematic objects other than parts, wires and net labels.

use super::obj_sheet::{side_name, SIDES};
use super::props_hier;
use super::sheet_links;
use super::{text_style, Sel, SheetState};
use crate::model::*;
use crate::ui_kit;
use eframe::egui::{self, Pos2, Ui};

pub(super) fn io_name(io: PortIo) -> &'static str {
    match io {
        PortIo::Unspecified => "Unspecified",
        PortIo::Input => "Input",
        PortIo::Output => "Output",
        PortIo::Bidirectional => "Bidirectional",
    }
}

const IOS: [PortIo; 4] = [PortIo::Unspecified, PortIo::Input, PortIo::Output, PortIo::Bidirectional];

/// A length field in the document units (mm or mil). Returns true when it changed.
pub(super) fn num(ui: &mut Ui, v: &mut f32, mm: bool, um: f32) -> bool {
    num_off(ui, v, mm, um, 0.0)
}

/// A coordinate field: shown from the grid origin `off`. Returns true when it changed.
pub(super) fn num_off(ui: &mut Ui, v: &mut f32, mm: bool, um: f32, off: f32) -> bool {
    let mut shown = super::shown_of(*v - off, mm, um);
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(super::shown_speed(mm, um))
            .suffix(super::shown_suffix(mm)),
    );
    if r.changed() {
        *v = super::sub_of_shown(shown, mm, um) + off;
    }
    r.changed()
}

fn point(ui: &mut Ui, p: &mut [f32; 2], mm: bool, um: f32, go: Pos2) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "(X/Y)", |ui| {
        changed |= num_off(ui, &mut p[0], mm, um, go.x);
        changed |= num_off(ui, &mut p[1], mm, um, go.y);
    });
    changed
}

/// The colour row of a drawing: a checkbox for its own colour (off = the sheet's drawing colour) and the colour.
pub(super) fn own_colour(ui: &mut Ui, color: &mut Option<[u8; 3]>) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Colour", |ui| {
        let mut own = color.is_some();
        if ui.checkbox(&mut own, "Own colour").changed() {
            *color = own.then_some([0, 0, 0]);
            changed = true;
        }
        if let Some(c) = color.as_mut() {
            changed |= ui_kit::colour_pick_rgb(ui, c);
        }
    });
    changed
}

/// The Location row of a point: X and Y in the shown units, from the grid origin `go`. Returns true when it changed.
pub(super) fn loc_row(ui: &mut Ui, p: &mut [f32; 2], mm: bool, um: f32, go: Pos2) -> bool {
    let (x, y) = (super::shown_of(p[0] - go.x, mm, um), super::shown_of(p[1] - go.y, mm, um));
    let (nx, ny) = crate::ui_kit::mixed::xy_row(ui, "sch_loc", "Location", Some(x), Some(y), super::shown_suffix(mm), 2);
    let mut changed = false;
    if let Some(v) = nx {
        p[0] = super::sub_of_shown(v, mm, um) + go.x;
        changed = true;
    }
    if let Some(v) = ny {
        p[1] = super::sub_of_shown(v, mm, um) + go.y;
        changed = true;
    }
    changed
}

/// The lock row of one object: the shared padlock (`ui_kit::lock_row`). True when it changed.
pub(super) fn locked_row(ui: &mut Ui, locked: &mut bool) -> bool {
    ui_kit::lock_row(ui, locked)
}

/// A colour row that is either off (None: the sheet's look) or the own colour, starting at `start` when switched on.
/// Returns true when it changed.
pub(super) fn opt_colour(ui: &mut Ui, label: &str, color: &mut Option<[u8; 3]>, start: [u8; 3]) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, label, |ui| {
        let mut own = color.is_some();
        if ui.checkbox(&mut own, "Own colour").changed() {
            *color = own.then_some(start);
            changed = true;
        }
        if let Some(c) = color.as_mut() {
            changed |= ui_kit::colour_pick_rgb(ui, c);
        }
    });
    changed
}

fn rotation(ui: &mut Ui, rot: &mut u8) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Rotation", |ui| {
        crate::ui_kit::combo(
            ui,
            "obj_rot",
            crate::units::angle_label(*rot as f64 * 90.0),
            crate::ui_kit::ComboW::Medium,
            |ui| {
                for r in 0..4u8 {
                    changed |= ui.selectable_value(rot, r, crate::units::angle_label(r as f64 * 90.0)).changed();
                }
            },
        );
    });
    changed
}

/// The net a directive is attached to, for its Properties.
fn net_text(info: Option<&crate::netlist::DirectiveInfo>) -> String {
    match info {
        Some(i) if !i.net.is_empty() => i.net.clone(),
        Some(_) => "none: put the stem point on a wire".into(),
        None => "(not known)".into(),
    }
}

/// The pair rows of a Differential Pair mark: its net, pair name, role and partner, or the warning when no
/// partner net has a mark.
fn diff_rows(ui: &mut Ui, info: Option<&crate::netlist::DirectiveInfo>) {
    ui_kit::prop_row(ui, "Net", |ui| ui.label(net_text(info)));
    let Some(info) = info else { return };
    match &info.pair {
        Some((name, partner, positive)) => {
            ui_kit::prop_row(ui, "Pair", |ui| ui.label(name.as_str()));
            ui_kit::prop_row(ui, "Role", |ui| ui.label(if *positive { "P (positive)" } else { "N (negative)" }));
            ui_kit::prop_row(ui, "Partner", |ui| ui.label(partner.as_str()));
        }
        None if !info.net.is_empty() => {
            // One row: the text is cut to the value's width, and the whole text shows on hover. It names the wires
            // expected, as the wire's Differential Pair section does.
            let pair = crate::netlist::pairs::partner_names(&info.net).map(|(stem, positive, expected)| crate::netlist::net_props::NetPair {
                stem,
                positive,
                expected,
                ..Default::default()
            });
            let text = super::props_net_dir::missing_text(&pair.unwrap_or_default());
            ui_kit::prop_row(ui, "Warning", |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&text).color(super::props_net_dir::MISSING_RED)).truncate())
                    .on_hover_text(&text);
            });
        }
        None => {}
    }
}

/// A length row in mm or mil, for the values of a net class. Returns true when it changed.
fn class_len(ui: &mut Ui, label: &str, v: &mut crate::units::Nm, mm: bool) -> bool {
    let mut x = if mm { v.mm64() } else { v.mm64() / 0.0254 };
    let mut changed = false;
    ui_kit::prop_row(ui, label, |ui| {
        let r = ui.add(
            egui::DragValue::new(&mut x)
                .speed(if mm { 0.01 } else { 0.1 })
                .max_decimals(if mm { 3 } else { 2 })
                .suffix(if mm { " mm" } else { " mil" })
                .range(0.0..=1000.0),
        );
        changed = r.changed();
    });
    if changed {
        *v = crate::units::Nm::from_mm(if mm { x } else { x * 0.0254 });
    }
    changed
}

/// Adds a net class with the default values under `name` when the project has none of that name.
fn ensure_class(sheet: &mut Sheet, name: &str) {
    if name.is_empty() || sheet.net_classes.iter().any(|c| c.name == name) {
        return;
    }
    let mut c = NetClass::default_class();
    c.name = name.to_string();
    sheet.net_classes.push(c);
    sheet.net_classes_edited = true;
}

/// Memory keys of the "New class…" popup: whether it is open, and the name typed in it.
fn new_class_open_id() -> egui::Id {
    egui::Id::new("sch_param_new_class_open")
}

fn new_class_name_id() -> egui::Id {
    egui::Id::new("sch_param_new_class_name")
}

/// The name a new class gets from the popup's text: trimmed; empty when nothing usable was typed.
pub fn new_class_name(typed: &str) -> String {
    typed.trim().to_string()
}

/// The "New class…" popup: asks a name, then makes the class (default values, unless it exists) and gives it to
/// the Parameter Set `i`. True when the sheet changed.
fn new_class_popup(ui: &mut Ui, sheet: &mut Sheet, i: usize) -> bool {
    let ctx = ui.ctx().clone();
    if !ctx.data(|d| d.get_temp::<bool>(new_class_open_id()).unwrap_or(false)) {
        return false;
    }
    let mut name = ctx.data(|d| d.get_temp::<String>(new_class_name_id())).unwrap_or_default();
    let mut close = false;
    let mut ok = false;
    egui::Window::new("New class")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(&ctx, |ui| {
            ui.label("Name of the new net class:");
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(200.0));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            let usable = !new_class_name(&name).is_empty();
            ui.horizontal(|ui| {
                if ui_kit::bordered_button_enabled(ui, usable, "OK", 80.0).clicked()
                    || (usable && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    ok = true;
                }
                if ui_kit::bordered_button(ui, "Cancel", 80.0).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        });
    let mut changed = false;
    if ok {
        let class = new_class_name(&name);
        ensure_class(sheet, &class);
        sheet.param_sets[i].class = class;
        changed = true;
        close = true;
    }
    if close {
        ctx.data_mut(|d| {
            d.remove::<bool>(new_class_open_id());
            d.remove::<String>(new_class_name_id());
        });
    } else {
        ctx.data_mut(|d| d.insert_temp(new_class_name_id(), name));
    }
    changed
}

/// The class of a Parameter Set: one combo with "(none)", the project's classes and "New class…" (which asks a
/// name in a popup), then the values of the chosen class (they change for every net of the class). True when the
/// Parameter Set or a class value changed.
fn class_rows(ui: &mut Ui, sheet: &mut Sheet, i: usize, mm: bool) -> bool {
    let mut changed = false;
    let cur = sheet.param_sets[i].class.clone();
    let names: Vec<String> = sheet.net_classes.iter().map(|c| c.name.clone()).collect();
    let mut pick: Option<String> = None;
    let mut new_class = false;
    ui_kit::prop_row(ui, "Class", |ui| {
        let shown = if cur.is_empty() { "(none)".to_string() } else { cur.clone() };
        crate::ui_kit::combo(ui, "param_set_class", shown, crate::ui_kit::ComboW::Medium, |ui| {
            if ui.selectable_label(cur.is_empty(), "(none)").clicked() {
                pick = Some(String::new());
            }
            for n in &names {
                if ui.selectable_label(*n == cur, n.as_str()).clicked() {
                    pick = Some(n.clone());
                }
            }
            ui.separator();
            if ui.selectable_label(false, "New class\u{2026}").clicked() {
                new_class = true;
            }
        });
    });
    if let Some(n) = pick {
        sheet.param_sets[i].class = n;
        changed = true;
    }
    if new_class {
        ui.ctx().data_mut(|d| {
            d.insert_temp(new_class_open_id(), true);
            d.insert_temp(new_class_name_id(), String::new());
        });
    }
    changed |= new_class_popup(ui, sheet, i);
    let class = sheet.param_sets[i].class.clone();
    if let Some(k) = sheet.net_classes.iter().position(|c| c.name == class) {
        let c = &mut sheet.net_classes[k];
        let mut edited = false;
        edited |= class_len(ui, "Track Width", &mut c.track_width, mm);
        edited |= class_len(ui, "Clearance", &mut c.clearance, mm);
        edited |= class_len(ui, "Via Diameter", &mut c.via_dia, mm);
        edited |= class_len(ui, "Via Hole", &mut c.via_hole, mm);
        if edited {
            sheet.net_classes_edited = true;
            changed = true;
        }
    }
    changed
}

pub(super) fn io_combo(ui: &mut Ui, io: &mut PortIo, id: &'static str) -> bool {
    let mut changed = false;
    crate::ui_kit::combo(ui, id, io_name(*io), crate::ui_kit::ComboW::Medium, |ui| {
        for v in IOS {
            changed |= ui.selectable_value(io, v, io_name(v)).changed();
        }
    });
    changed
}

/// Panel for the selected object. Returns true when the sheet changed.
pub(super) fn ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    match st.sel {
        Sel::Junction(i) => changed |= super::props_conn::junction_ui(ui, sheet, st, i, mm),
        Sel::NoErc(i) => changed |= super::props_conn::no_erc_ui(ui, sheet, st, i, mm),
        Sel::ParamSet(i) if i < sheet.param_sets.len() => {
            ui.label(ui_kit::bold_text("Parameter Set"));
            ui.separator();
            if ui_kit::section_mem(ui, "Parameter Set \u{203a} Location", "Location") {
                changed |= loc_row(ui, &mut sheet.param_sets[i].pos, mm, um, go);
                changed |= rotation(ui, &mut sheet.param_sets[i].rot);
                changed |= locked_row(ui, &mut sheet.param_sets[i].locked);
            }
            if ui_kit::section_mem(ui, "Parameter Set \u{203a} Net Information", "Net Information") {
                ui_kit::prop_row(ui, "Net", |ui| ui.label(net_text(sheet.directive_info.as_ref())));
            }
            if ui_kit::section_mem(ui, "Parameter Set \u{203a} Properties", "Properties") {
                changed |= class_rows(ui, sheet, i, mm);
            }
        }
        Sel::DiffPairMark(i) if i < sheet.diff_marks.len() => {
            ui.label(ui_kit::bold_text("Differential Pair"));
            ui.separator();
            if ui_kit::section_mem(ui, "Differential Pair \u{203a} Location", "Location") {
                changed |= loc_row(ui, &mut sheet.diff_marks[i].pos, mm, um, go);
                changed |= rotation(ui, &mut sheet.diff_marks[i].rot);
                changed |= locked_row(ui, &mut sheet.diff_marks[i].locked);
            }
            if ui_kit::section_mem(ui, "Differential Pair \u{203a} Net Information", "Net Information") {
                diff_rows(ui, sheet.directive_info.as_ref());
            }
        }
        Sel::Port(i) => changed |= super::props_conn::port_ui(ui, sheet, st, i, mm),
        Sel::OffSheet(i) => changed |= super::props_conn::off_sheet_ui(ui, sheet, st, i, mm),
        Sel::Text(i) => {
            if let Some(x) = sheet.texts.get_mut(i) {
                ui.label(ui_kit::bold_text("Text"));
                ui.separator();
                if ui_kit::section_mem(ui, "Text \u{203a} Location", "Location") {
                    changed |= loc_row(ui, &mut x.pos, mm, um, go);
                    changed |= rotation(ui, &mut x.rot);
                    changed |= locked_row(ui, &mut x.locked);
                }
                if ui_kit::section_mem(ui, "Text \u{203a} Properties", "Properties") {
                    let legacy = text_style::legacy_for_text(x.rot);
                    changed |=
                        crate::canvas::text_style_ui::TextEditor::new(("sch_text", i), &mut x.style, legacy, crate::canvas::text_style_ui::HeightUnit::Sheet)
                            .text(crate::canvas::text_style_ui::TextSrc::Lines(&mut x.text))
                            .height(crate::canvas::text_style_ui::HeightSrc::Value(&mut x.size))
                            .line_align(true)
                            .show(ui);
                    if let Some(p) = crate::project::params::preview(&x.text, &sheet.param_scope) {
                        ui.weak(format!("Preview: {p}"));
                    }
                }
            }
        }
        Sel::PartText(i, k) => {
            changed |= super::part_text::text_ui(ui, sheet, st, i, k, mm);
        }
        Sel::Bus(i) => changed |= super::props_conn::bus_ui(ui, sheet, st, i, mm),
        Sel::BusEntry(i) => changed |= super::props_conn::bus_entry_ui(ui, sheet, st, i, mm),
        Sel::SheetSymbol(i) => {
            if let Some(s) = sheet.sheet_symbols.get_mut(i) {
                ui.label(ui_kit::bold_text("Sheet Symbol"));
                ui.separator();
                if ui_kit::section_mem(ui, "Sheet Symbol \u{203a} Location", "Location") {
                    changed |= loc_row(ui, &mut s.pos, mm, um, go);
                    ui_kit::prop_row(ui, "Size (W/H)", |ui| {
                        changed |= num(ui, &mut s.size[0], mm, um);
                        changed |= num(ui, &mut s.size[1], mm, um);
                    });
                    changed |= locked_row(ui, &mut s.locked);
                }
                if ui_kit::section_mem(ui, "Sheet Symbol \u{203a} Properties", "Properties") {
                    ui_kit::prop_row(ui, "Designator", |ui| changed |= ui.text_edit_singleline(&mut s.designator).changed());
                    // The documents the link may point to (no cycles); the current one stays listed.
                    let mut choices = sheet_links::eligible_children(&st.project_sheets, &st.doc_name);
                    if !s.child.is_empty() && !choices.contains(&s.child) {
                        choices.insert(0, s.child.clone());
                    }
                    ui_kit::prop_row(ui, "Document", |ui| {
                        crate::ui_kit::combo(ui, ("sym_child", i), s.child.clone(), crate::ui_kit::ComboW::Medium, |ui| {
                            for name in &choices {
                                changed |= ui.selectable_value(&mut s.child, name.clone(), name).changed();
                            }
                        });
                    });
                    ui_kit::prop_row(ui, "Open Sheet", |ui| {
                        if ui_kit::bordered_button_enabled(ui, !s.child.is_empty(), "Open Sheet", 120.0).clicked() {
                            st.open_child = Some(s.child.clone());
                        }
                    });
                }
                if ui_kit::section_mem(ui, "Sheet Symbol \u{203a} Graphical", "Graphical") {
                    ui_kit::prop_row(ui, "Fill", |ui| changed |= ui_kit::colour_pick_rgb(ui, &mut s.colours.fill));
                    ui_kit::prop_row(ui, "Border", |ui| changed |= ui_kit::colour_pick_rgb(ui, &mut s.colours.border));
                    ui_kit::prop_row(ui, "Entries", |ui| changed |= ui_kit::colour_pick_rgb(ui, &mut s.colours.entry));
                }
                if ui_kit::section_mem(ui, "Sheet Symbol \u{203a} Sheet Entries", "Sheet Entries") {
                    // Two buttons, each half the form's width, on their own row.
                    ui_kit::in_form(ui, |ui| {
                        ui.horizontal(|ui| {
                            let half = (ui_kit::form_width() - ui.spacing().item_spacing.x) * 0.5;
                            if ui_kit::bordered_button(ui, "Synchronize", half).clicked() {
                                st.sync_request = Some(i);
                            }
                            if ui_kit::bordered_button(ui, "Add Entry", half).clicked() {
                                let name = format!("NET{}", s.entries.len() + 1);
                                s.entries.push(SheetEntry {
                                    name,
                                    side: EntrySide::Left,
                                    offset: 0.0,
                                    io: PortIo::Unspecified,
                                    len: None,
                                });
                                changed = true;
                            }
                        });
                    });
                    // Double-click on a row selects that entry (its own Properties); Remove Entry takes the selected one.
                    let (sel, dbl) = props_hier::entry_table(ui, i, &s.entries, mm, um);
                    if let Some(k) = dbl {
                        st.sel = Sel::SheetEntry(i, k);
                    }
                    let mut remove = false;
                    ui_kit::in_form(ui, |ui| {
                        ui.horizontal(|ui| {
                            let half = (ui_kit::form_width() - ui.spacing().item_spacing.x) * 0.5;
                            remove = ui_kit::bordered_button_enabled(ui, sel.is_some(), "Remove Entry", half).clicked();
                        });
                    });
                    if let (true, Some(k)) = (remove, sel) {
                        s.entries.remove(k);
                        changed = true;
                    }
                    // Entries with no port of the same name in the child: one weak line, the names on hover.
                    if !s.child.is_empty() {
                        let names: Vec<String> = s.entries.iter().map(|e| e.name.clone()).collect();
                        let ports = props_hier::child_ports(&st.project_sheets, &s.child);
                        let missing = props_hier::entries_without_port(&names, &ports);
                        if !missing.is_empty() {
                            ui_kit::in_form(ui, |ui| {
                                ui.weak(format!("{} entries without a port", missing.len())).on_hover_text(missing.join(", "));
                            });
                        }
                    }
                }
            }
        }
        Sel::SheetEntry(si, ei) => {
            let child = sheet.sheet_symbols.get(si).map(|x| x.child.clone()).unwrap_or_default();
            let ports = props_hier::child_ports(&st.project_sheets, &child);
            if let Some(e) = sheet.sheet_symbols.get_mut(si).and_then(|s| s.entries.get_mut(ei)) {
                ui.label(ui_kit::bold_text("Sheet Entry"));
                ui.separator();
                if ui_kit::section_mem(ui, "Sheet Entry \u{203a} Properties", "Properties") {
                    ui_kit::prop_row(ui, "Name", |ui| changed |= ui.text_edit_singleline(&mut e.name).changed());
                    ui_kit::prop_row(ui, "Side", |ui| {
                        crate::ui_kit::combo(ui, "entry_side_one", side_name(e.side), crate::ui_kit::ComboW::Medium, |ui| {
                            for side in SIDES {
                                changed |= ui.selectable_value(&mut e.side, side, side_name(side)).changed();
                            }
                        });
                    });
                    ui_kit::prop_row(ui, "Offset", |ui| changed |= num(ui, &mut e.offset, mm, um));
                    // Length: "Auto" fits the name (`len` None); unticking it sets the length to the name's current fit.
                    ui_kit::prop_row(ui, "Length", |ui| {
                        let mut auto = e.len.is_none();
                        if ui.checkbox(&mut auto, "Auto").changed() {
                            e.len = if auto { None } else { Some(super::flag::entry_len(None, &e.name)) };
                            changed = true;
                        }
                        if let Some(len) = e.len.as_mut() {
                            let mut v = *len;
                            if num(ui, &mut v, mm, um) {
                                *len = v.max(super::flag::flag_len(&e.name, super::flag::ENTRY_TEXT));
                                changed = true;
                            }
                        }
                    });
                    ui_kit::prop_row(ui, "Electrical Type", |ui| changed |= io_combo(ui, &mut e.io, "entry_one_io"));
                }
                if ui_kit::section_mem(ui, "Sheet Entry \u{203a} Net Information", "Net Information") {
                    ui_kit::prop_row(ui, "Port in child", |ui| {
                        if ports.contains(&e.name) {
                            ui.add(egui::Label::new(egui::RichText::new(e.name.as_str()).color(ui_kit::pal::WEAK)).truncate());
                        } else {
                            ui.colored_label(egui::Color32::from_rgb(0xe0, 0x50, 0x40), "missing");
                        }
                    });
                }
            }
        }
        Sel::Note(i) => {
            if let Some(n) = sheet.notes.get_mut(i) {
                ui.label(ui_kit::bold_text("Note"));
                ui.separator();
                if ui_kit::section_mem(ui, "Note \u{203a} Location", "Location") {
                    // Location is the top-left corner; Size is the box. The data stays min / max.
                    let (mut at, mut size) = props_hier::note_location_size(n.min, n.max);
                    if loc_row(ui, &mut at, mm, um, go) {
                        (n.min, n.max) = props_hier::note_moved(n.min, n.max, at);
                        changed = true;
                    }
                    ui_kit::prop_row(ui, "Size (W/H)", |ui| {
                        let mut resized = false;
                        resized |= num(ui, &mut size[0], mm, um);
                        resized |= num(ui, &mut size[1], mm, um);
                        if resized {
                            n.max = props_hier::note_resized(n.min, size).1;
                            changed = true;
                        }
                    });
                    changed |= locked_row(ui, &mut n.locked);
                }
                if ui_kit::section_mem(ui, "Note \u{203a} Properties", "Properties") {
                    ui_kit::prop_row(ui, "Text", |ui| {
                        changed |= ui
                            .add(egui::TextEdit::multiline(&mut n.text).desired_rows(3).desired_width(ui_kit::FORM_VALUE_W))
                            .changed();
                    });
                    if let Some(p) = crate::project::params::preview(&n.text, &sheet.param_scope) {
                        ui.weak(format!("Preview: {p}"));
                    }
                    // The anchor is where the text block sits in the box.
                    changed |= crate::canvas::text_style_ui::TextEditor::new(
                        ("sch_note", i),
                        &mut n.style,
                        (TbAlign::Left, TbVAlign::Top),
                        crate::canvas::text_style_ui::HeightUnit::Sheet,
                    )
                    .height(crate::canvas::text_style_ui::HeightSrc::Style(8.0))
                    .line_align(true)
                    .show(ui);
                    ui_kit::prop_row(ui, "Collapsed", |ui| changed |= ui.checkbox(&mut n.collapsed, "").changed());
                    changed |= opt_colour(ui, "Fill", &mut n.fill, [0xff, 0xff, 0xff]);
                    changed |= opt_colour(ui, "Border", &mut n.border, [0x00, 0x00, 0x00]);
                }
            }
        }
        Sel::Drawing(i) => {
            if let Some(d) = sheet.drawings.get_mut(i) {
                ui.label(ui_kit::bold_text(super::props_graphic::kind_name(d)));
                ui.separator();
                match d {
                    SchDrawing::Image {
                        min,
                        max,
                        rot,
                        keep_aspect,
                        px,
                        name,
                        data,
                        border,
                        ..
                    } => {
                        ui_kit::prop_row(ui, "X / Y", |ui| changed |= point(ui, min, mm, um, go));
                        let (mut w, mut h) = (max[0] - min[0], max[1] - min[1]);
                        ui_kit::prop_row(ui, "Width", |ui| changed |= num(ui, &mut w, mm, um));
                        ui_kit::prop_row(ui, "Height", |ui| changed |= num(ui, &mut h, mm, um));
                        ui_kit::prop_row(ui, "Keep aspect", |ui| changed |= ui.checkbox(keep_aspect, "").changed());
                        ui_kit::prop_row(ui, "Border", |ui| changed |= ui.checkbox(border, "").changed());
                        if changed {
                            // The size rows resize the box from its position; with aspect kept, the height follows the width.
                            let ratio = if px[0] > 0 && px[1] > 0 {
                                let r = px[1] as f32 / px[0] as f32;
                                if *rot % 2 == 1 {
                                    1.0 / r
                                } else {
                                    r
                                }
                            } else {
                                h / w.max(f32::EPSILON)
                            };
                            if *keep_aspect && w > 0.0 {
                                h = w * ratio;
                            }
                            *max = [min[0] + w.max(0.0), min[1] + h.max(0.0)];
                        }
                        ui_kit::prop_row(ui, "File", |ui| {
                            ui.label(format!("{} ({} x {} px)", name, px[0], px[1]));
                        });
                        ui_kit::prop_row(ui, "", |ui| {
                            if ui.button("Replace\u{2026}").clicked() {
                                if let Some(Ok(pic)) = super::obj_graphic::pick_picture() {
                                    *name = pic.name;
                                    *data = pic.data;
                                    *px = pic.px;
                                    changed = true;
                                }
                            }
                        });
                    }
                    _ => changed |= super::props_graphic::form(ui, d, mm, um, go),
                }
            }
        }
        _ => {}
    }
    changed
}
