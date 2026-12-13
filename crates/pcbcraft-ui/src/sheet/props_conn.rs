//! Properties of the connection objects of a schematic: ports,
//! off-sheet connectors, junctions, No ERC markers, buses and bus entries. Net Information comes from the netlist
//! (`Sheet::object_net`); the sheets a port connects to are listed in its Connected To table. `multi_ui` gives the
//! same-kind selections of these objects their forms with mixed values.

use super::geom::{p2, seg_dist};
use super::props_wire::{
    apply_colour, buses_multi, colour_multi, connected_table, labels_multi, locked_multi, locked_row, net_rows, num, own_colour, point_row, rot_row,
    vertices_table, width_row, wires_multi,
};
use super::{Sel, SheetState};
use crate::canvas::text_style_ui::{HeightSrc, HeightUnit, TextEditor};
use crate::model::*;
use crate::netlist::erc::ERROR_CHECKS;
use crate::ui_kit::mixed::{common, MixedChoice, MixedF32, MixedText};
use crate::ui_kit::{self, pal, section_mem};
use eframe::egui::{self, Color32, Pos2, Ui};

/// Height of one row of the No ERC check list (checkbox and label), in points.
const CHECK_ROW_H: f32 = 20.0;

/// The Size combo of a junction. Returns true when it changed.
fn size_combo(ui: &mut Ui, size: &mut JunctionSize) -> bool {
    let mut changed = false;
    ui_kit::combo(ui, "junction_size", size.name(), ui_kit::ComboW::Medium, |ui| {
        for s in JunctionSize::ALL {
            changed |= ui.selectable_value(&mut *size, s, s.name()).changed();
        }
    });
    changed
}

/// Size factor and own colour of the junction dot at `p` (1.0 and None when no junction is there).
pub fn junction_look(sheet: &Sheet, p: Pos2) -> (f32, Option<Color32>) {
    sheet
        .junctions
        .iter()
        .find(|j| p2(j.pos).distance(p) < 0.5)
        .map_or((1.0, None), |j| (j.size.factor(), j.color.map(|[r, g, b]| Color32::from_rgb(r, g, b))))
}

/// Properties of port `i`, in the spec order: Location (X/Y, Rotation, Locked), Properties (Name, Electrical Type,
/// Width, the Font block), Net Information. Returns true when the sheet changed.
pub fn port_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("Port"));
    ui.separator();
    let Some(x) = sheet.ports.get_mut(i) else { return false };
    if section_mem(ui, "Port › Location", "Location") {
        if let Some(p) = point_row(ui, "port_xy", "Location", x.pos, go, mm, um) {
            x.pos = p;
            changed = true;
        }
        changed |= rot_row(ui, "port_rot", &mut x.rot);
        changed |= locked_row(ui, &mut x.locked);
    }
    if section_mem(ui, "Port › Properties", "Properties") {
        ui_kit::prop_row(ui, "Name", |ui| changed |= ui.text_edit_singleline(&mut x.name).changed());
        ui_kit::prop_row(ui, "Electrical Type", |ui| changed |= super::obj_props::io_combo(ui, &mut x.io, "port_io"));
        ui_kit::prop_row(ui, "Width", |ui| changed |= num(ui, &mut x.width, 0.0, mm, um));
        // The font block only: the position and rotation are the rows of Location.
        changed |= TextEditor::new(("sch_port", i), &mut x.style, (TbAlign::Left, TbVAlign::Middle), HeightUnit::Sheet)
            .height(HeightSrc::Style(8.0))
            .show(ui);
    }
    if section_mem(ui, "Port › Net Information", "Net Information") {
        net_rows(ui, sheet.object_net.as_ref());
        connected_table(ui, sheet.object_net.as_ref());
    }
    changed
}

/// Properties of off-sheet connector `i`, in the spec order: Location (X/Y, Rotation, Locked), Properties (Net Name,
/// the Font block), Net Information. Returns true when the sheet changed.
pub fn off_sheet_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("Off Sheet Connector"));
    ui.separator();
    let Some(x) = sheet.off_sheets.get_mut(i) else { return false };
    if section_mem(ui, "Off Sheet › Location", "Location") {
        if let Some(p) = point_row(ui, "off_xy", "Location", x.pos, go, mm, um) {
            x.pos = p;
            changed = true;
        }
        changed |= rot_row(ui, "off_rot", &mut x.rot);
        changed |= locked_row(ui, &mut x.locked);
    }
    if section_mem(ui, "Off Sheet › Properties", "Properties") {
        ui_kit::prop_row(ui, "Net Name", |ui| changed |= ui.text_edit_singleline(&mut x.name).changed());
        changed |= TextEditor::new(("sch_offsheet", i), &mut x.style, (TbAlign::Left, TbVAlign::Middle), HeightUnit::Sheet)
            .height(HeightSrc::Style(7.0))
            .show(ui);
    }
    if section_mem(ui, "Off Sheet › Net Information", "Net Information") {
        net_rows(ui, sheet.object_net.as_ref());
        connected_table(ui, sheet.object_net.as_ref());
    }
    changed
}

/// Properties of junction `i`: location, lock, kind (read only), size and own colour. Returns true when the sheet changed.
pub fn junction_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("Junction"));
    ui.separator();
    let Some(j) = sheet.junctions.get_mut(i) else { return false };
    if section_mem(ui, "Junction › Location", "Location") {
        if let Some(to) = point_row(ui, "junction_xy", "Location", j.pos, go, mm, um) {
            j.pos = to;
            changed = true;
        }
        changed |= locked_row(ui, &mut j.locked);
    }
    if section_mem(ui, "Junction › Properties", "Properties") {
        let kind = if j.auto { "Automatic" } else { "Manual" };
        ui_kit::prop_row(ui, "Kind", |ui| ui.colored_label(pal::WEAK, kind));
        ui_kit::prop_row(ui, "Size", |ui| changed |= size_combo(ui, &mut j.size));
        changed |= own_colour(ui, &mut j.color);
    }
    changed
}

/// The check list of a No ERC marker: the checks of `ERROR_CHECKS` grouped (a sub-title per group), a tick each,
/// in a scroll area about eight rows high. Labels are cut to the width with the full text on hover.
fn check_list(ui: &mut Ui, i: usize, suppress: &mut Vec<String>) -> bool {
    let mut changed = false;
    ui_kit::in_form(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("noerc_checks", i))
            .max_height(8.0 * CHECK_ROW_H + 24.0)
            .min_scrolled_height(8.0 * CHECK_ROW_H)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut group = "";
                for c in ERROR_CHECKS {
                    if c.group != group {
                        group = c.group;
                        ui_kit::sub_title(ui, group);
                    }
                    ui.horizontal(|ui| {
                        let mut on = suppress.iter().any(|s| s == c.id);
                        if ui.checkbox(&mut on, "").changed() {
                            if on {
                                suppress.push(c.id.to_string());
                            } else {
                                suppress.retain(|s| s != c.id);
                            }
                            changed = true;
                        }
                        ui.add(egui::Label::new(c.label).truncate()).on_hover_text(c.label);
                    });
                }
            });
    });
    changed
}

/// Properties of No ERC marker `i`: location, lock, the suppressed checks (all, or the ticked ones of
/// `ERROR_CHECKS`) and own colour. Returns true when the sheet changed.
pub fn no_erc_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("No ERC"));
    ui.separator();
    let Some(n) = sheet.no_ercs.get_mut(i) else { return false };
    if section_mem(ui, "No ERC › Location", "Location") {
        if let Some(to) = point_row(ui, "noerc_xy", "Location", n.pos, go, mm, um) {
            n.pos = to;
            changed = true;
        }
        changed |= locked_row(ui, &mut n.locked);
    }
    if section_mem(ui, "No ERC › Properties", "Properties") {
        // "Specific" with no check ticked yet is kept in the UI memory: an empty list alone means all violations.
        let key = egui::Id::new(("noerc_specific", i));
        let mut specific = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(!n.suppress.is_empty());
        ui_kit::prop_row(ui, "Suppress", |ui| {
            ui_kit::combo(
                ui,
                "noerc_suppress",
                if specific { "Specific" } else { "All violations" },
                ui_kit::ComboW::Medium,
                |ui| {
                    if ui.selectable_label(!specific, "All violations").clicked() {
                        specific = false;
                        if !n.suppress.is_empty() {
                            n.suppress.clear();
                            changed = true;
                        }
                    }
                    if ui.selectable_label(specific, "Specific").clicked() {
                        specific = true;
                    }
                },
            );
        });
        ui.data_mut(|d| d.insert_temp(key, specific));
        changed |= own_colour(ui, &mut n.color);
        if specific {
            changed |= check_list(ui, i, &mut n.suppress);
        }
    }
    changed
}

/// The labels that name a bus: the net labels on its line (e.g. "D[0..7]"), each name once.
pub fn bus_members(sheet: &Sheet, points: &[[f32; 2]]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for l in sheet
        .labels
        .iter()
        .filter(|l| points.windows(2).any(|s| seg_dist(p2(l.pos), p2(s[0]), p2(s[1])) < 0.5))
    {
        if !l.text.is_empty() && !out.contains(&l.text) {
            out.push(l.text.clone());
        }
    }
    out
}

/// Properties of bus `i`: width, own colour, locked, its members (read only) and its vertices. Returns true when the sheet changed.
pub fn bus_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    let Some(mut points) = sheet.buses.get(i).map(|b| b.points.clone()) else {
        return false;
    };
    let members = bus_members(sheet, &points);
    ui.label(ui_kit::bold_text("Bus"));
    ui.separator();
    let Some(b) = sheet.buses.get_mut(i) else { return false };
    if section_mem(ui, "Bus › Properties", "Properties") {
        changed |= width_row(ui, &mut b.width);
        changed |= own_colour(ui, &mut b.color);
        changed |= locked_row(ui, &mut b.locked);
    }
    if section_mem(ui, "Bus › Net Information", "Net Information") {
        let text = if members.is_empty() { "—".to_string() } else { members.join(", ") };
        ui_kit::prop_row(ui, "Members", |ui| {
            if members.is_empty() {
                ui.colored_label(pal::WEAK, text);
            } else {
                ui.label(text);
            }
        });
    }
    if section_mem(ui, "Bus › Vertices", "Vertices") {
        for (k, p) in vertices_table(ui, &mut points, go, mm, um) {
            b.points[k] = p;
            changed = true;
        }
    }
    changed
}

/// Properties of bus entry `i`: its two ends, locked and the net of the wire on its end (read only).
pub fn bus_entry_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("Bus Entry"));
    ui.separator();
    let net = sheet.object_net.as_ref().map(|n| n.net.clone()).unwrap_or_default();
    let Some(e) = sheet.bus_entries.get_mut(i) else { return false };
    if section_mem(ui, "Bus Entry › Location", "Location") {
        if let Some(to) = point_row(ui, "bus_entry_a", "Start", e.a, go, mm, um) {
            e.a = to;
            changed = true;
        }
        if let Some(to) = point_row(ui, "bus_entry_b", "End", e.b, go, mm, um) {
            e.b = to;
            changed = true;
        }
        changed |= locked_row(ui, &mut e.locked);
    }
    if section_mem(ui, "Bus Entry › Net Information", "Net Information") {
        ui_kit::prop_row(ui, "Net", |ui| {
            if net.is_empty() {
                ui.colored_label(pal::WEAK, "none");
            } else {
                ui.label(net);
            }
        });
    }
    changed
}

/// What the multi forms need for their Location rows and lengths: the grid origin, the display unit (mm or not) and
/// the sheet unit in mm.
#[derive(Clone, Copy, Debug)]
pub struct MultiLoc {
    pub go: Pos2,
    pub mm: bool,
    pub um: f32,
}

impl MultiLoc {
    /// The absolute Location (X / Y) of the objects (`props_multi::location_rows`): the shared value or "—"; a typed
    /// X or Y moves every object to it. True when the sheet changed.
    pub fn rows(self, ui: &mut Ui, sheet: &mut Sheet, set: &[Sel]) -> bool {
        super::props_multi::location_rows(ui, sheet, set, self.go, self.mm, self.um)
    }
}

/// Several junctions: Size, Own colour and Locked, with "—" where they differ. Returns true when the sheet changed.
fn junctions_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::Junction(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.junctions.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Junctions › Location", "Location") {
        changed |= loc.rows(ui, sheet, set);
    }
    if section_mem(ui, "Junctions › Properties", "Properties") {
        let opts: Vec<(JunctionSize, String)> = JunctionSize::ALL.iter().map(|s| (*s, s.name().to_string())).collect();
        let sizes: Vec<JunctionSize> = idx.iter().map(|i| sheet.junctions[*i].size).collect();
        let mut picked = None;
        ui_kit::prop_row(ui, "Size", |ui| picked = MixedChoice::new("multi_junction_size", common(sizes), &opts).show(ui));
        if let Some(s) = picked {
            for i in &idx {
                sheet.junctions[*i].size = s;
            }
            changed = true;
        }
        let cols: Vec<Option<[u8; 3]>> = idx.iter().map(|i| sheet.junctions[*i].color).collect();
        let (tick, colour) = colour_multi(ui, &cols);
        let mut refs: Vec<&mut Option<[u8; 3]>> = sheet
            .junctions
            .iter_mut()
            .enumerate()
            .filter(|(k, _)| idx.contains(k))
            .map(|(_, j)| &mut j.color)
            .collect();
        changed |= apply_colour(&mut refs, tick, colour);
    }
    let locked: Vec<bool> = idx.iter().map(|i| sheet.junctions[*i].locked).collect();
    if let Some(on) = locked_multi(ui, locked) {
        for i in &idx {
            sheet.junctions[*i].locked = on;
        }
        changed = true;
    }
    changed
}

/// Several No ERC markers: Own colour and Locked. (Their check lists are edited one marker at a time.)
fn no_ercs_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::NoErc(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.no_ercs.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "No ERCs › Location", "Location") {
        changed |= loc.rows(ui, sheet, set);
    }
    if section_mem(ui, "No ERCs › Properties", "Properties") {
        let cols: Vec<Option<[u8; 3]>> = idx.iter().map(|i| sheet.no_ercs[*i].color).collect();
        let (tick, colour) = colour_multi(ui, &cols);
        let mut refs: Vec<&mut Option<[u8; 3]>> = sheet
            .no_ercs
            .iter_mut()
            .enumerate()
            .filter(|(k, _)| idx.contains(k))
            .map(|(_, n)| &mut n.color)
            .collect();
        changed |= apply_colour(&mut refs, tick, colour);
    }
    let locked: Vec<bool> = idx.iter().map(|i| sheet.no_ercs[*i].locked).collect();
    if let Some(on) = locked_multi(ui, locked) {
        for i in &idx {
            sheet.no_ercs[*i].locked = on;
        }
        changed = true;
    }
    changed
}

/// Several ports: Electrical Type, Width, Rotation and Locked, with "—" where they differ. Returns true when changed.
fn ports_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::Port(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.ports.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Ports › Properties", "Properties") {
        // "—" where the ports differ; a pick applies to all of them.
        let ios: Vec<PortIo> = idx.iter().map(|i| sheet.ports[*i].io).collect();
        let opts = [
            (PortIo::Unspecified, "Unspecified".to_string()),
            (PortIo::Input, "Input".into()),
            (PortIo::Output, "Output".into()),
            (PortIo::Bidirectional, "Bidirectional".into()),
        ];
        let mut picked = None;
        ui_kit::prop_row(ui, "Electrical Type", |ui| {
            picked = MixedChoice::new("multi_port_io", common(ios), &opts).show(ui)
        });
        if let Some(v) = picked {
            for i in &idx {
                sheet.ports[*i].io = v;
            }
            changed = true;
        }
        // Width, in the shown unit, as the single port's.
        let widths = common(idx.iter().map(|i| sheet.ports[*i].width));
        let (mm, um) = (loc.mm, loc.um);
        let mut typed = None;
        ui_kit::prop_row(ui, "Width", |ui| {
            typed = MixedF32::new("multi_port_width", widths.map(|w| super::shown_of(w, mm, um)))
                .suffix(super::shown_suffix(mm))
                .decimals(2)
                .range(0.0, 1e5)
                .show(ui);
        });
        if let Some(v) = typed {
            for i in &idx {
                sheet.ports[*i].width = super::sub_of_shown(v, mm, um).max(0.0);
            }
            changed = true;
        }
    }
    if section_mem(ui, "Ports › Location", "Location") {
        changed |= loc.rows(ui, sheet, set);
        let opts: Vec<(u8, String)> = (0..4u8).map(|q| (q, crate::units::angle_label(q as f64 * 90.0))).collect();
        let rots: Vec<u8> = idx.iter().map(|i| sheet.ports[*i].rot % 4).collect();
        let mut picked = None;
        ui_kit::prop_row(ui, "Rotation", |ui| picked = MixedChoice::new("multi_port_rot", common(rots), &opts).show(ui));
        if let Some(r) = picked {
            for i in &idx {
                sheet.ports[*i].rot = r;
            }
            changed = true;
        }
        let locked: Vec<bool> = idx.iter().map(|i| sheet.ports[*i].locked).collect();
        if let Some(on) = locked_multi(ui, locked) {
            for i in &idx {
                sheet.ports[*i].locked = on;
            }
            changed = true;
        }
    }
    changed
}

/// Several off-sheet connectors: Net Name (renames all), Rotation and Locked. Returns true when changed.
fn off_sheets_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::OffSheet(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.off_sheets.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Off Sheets › Properties", "Properties") {
        let names: Vec<String> = idx.iter().map(|i| sheet.off_sheets[*i].name.clone()).collect();
        let shared = common(names);
        let mut typed = None;
        ui_kit::prop_row(ui, "Net Name", |ui| typed = MixedText::new("multi_off_name", shared.as_deref()).show(ui));
        if let Some(t) = typed {
            for i in &idx {
                sheet.off_sheets[*i].name = t.clone();
            }
            changed = true;
        }
    }
    if section_mem(ui, "Off Sheets › Location", "Location") {
        changed |= loc.rows(ui, sheet, set);
        let opts: Vec<(u8, String)> = (0..4u8).map(|q| (q, crate::units::angle_label(q as f64 * 90.0))).collect();
        let rots: Vec<u8> = idx.iter().map(|i| sheet.off_sheets[*i].rot % 4).collect();
        let mut picked = None;
        ui_kit::prop_row(ui, "Rotation", |ui| picked = MixedChoice::new("multi_off_rot", common(rots), &opts).show(ui));
        if let Some(r) = picked {
            for i in &idx {
                sheet.off_sheets[*i].rot = r;
            }
            changed = true;
        }
        let locked: Vec<bool> = idx.iter().map(|i| sheet.off_sheets[*i].locked).collect();
        if let Some(on) = locked_multi(ui, locked) {
            for i in &idx {
                sheet.off_sheets[*i].locked = on;
            }
            changed = true;
        }
    }
    changed
}

/// The multi-selection forms of one kind (wires, net labels, buses, junctions, No ERCs, ports, off-sheet connectors).
/// None when the selection is of another kind or mixed; the caller then shows its own summary. True in the result
/// when the sheet changed.
pub fn multi_ui(ui: &mut Ui, sheet: &mut Sheet, st: &SheetState, mm: bool) -> Option<bool> {
    let set = super::selection::current(st);
    if set.len() < 2 {
        return None;
    }
    let kind = |s: &Sel| match s {
        Sel::Wire(_) => 0,
        Sel::Label(_) => 1,
        Sel::Bus(_) => 2,
        Sel::Junction(_) => 3,
        Sel::NoErc(_) => 4,
        Sel::Port(_) => 5,
        Sel::OffSheet(_) => 6,
        _ => 99,
    };
    let first = kind(&set[0]);
    if first == 99 || set.iter().any(|s| kind(s) != first) {
        return None;
    }
    ui.label(ui_kit::bold_text(format!("{} objects selected", set.len())));
    ui.separator();
    ui.weak(format!(
        "A \"{}\" field holds different values; a change applies to all selected objects.",
        crate::ui_kit::mixed::MIXED
    ));
    ui.add_space(4.0);
    let loc = MultiLoc {
        go: st.grid_origin(sheet),
        mm,
        um: st.unit_mm(),
    };
    Some(match first {
        0 => wires_multi(ui, sheet, &set, loc),
        1 => labels_multi(ui, sheet, &set, loc),
        2 => buses_multi(ui, sheet, &set, loc),
        3 => junctions_multi(ui, sheet, &set, loc),
        4 => no_ercs_multi(ui, sheet, &set, loc),
        5 => ports_multi(ui, sheet, &set, loc),
        _ => off_sheets_multi(ui, sheet, &set, loc),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_junction_look_follows_its_size_and_colour() {
        let mut s = Sheet::default();
        s.junctions.push(Junction::at([10.0, 10.0]));
        assert_eq!(junction_look(&s, Pos2::new(10.0, 10.0)), (1.0, None), "the default is the old dot");
        s.junctions[0].size = JunctionSize::Large;
        s.junctions[0].color = Some([255, 0, 0]);
        assert_eq!(junction_look(&s, Pos2::new(10.0, 10.0)), (1.5, Some(Color32::from_rgb(255, 0, 0))));
        assert_eq!(junction_look(&s, Pos2::new(50.0, 50.0)).0, 1.0);
    }

    #[test]
    fn bus_members_are_the_labels_on_the_bus_line() {
        let mut s = Sheet::default();
        let label = |text: &str, pos: [f32; 2]| NetLabel {
            pos,
            text: text.into(),
            style: None,
            rot: 0,
            locked: false,
        };
        s.labels.push(label("D[0..7]", [5.0, 0.0]));
        s.labels.push(label("CLK", [5.0, 20.0]));
        s.labels.push(label("D[0..7]", [9.0, 0.0]));
        assert_eq!(bus_members(&s, &[[0.0, 0.0], [20.0, 0.0]]), vec!["D[0..7]".to_string()]);
        assert!(bus_members(&s, &[[0.0, 40.0], [20.0, 40.0]]).is_empty());
    }
}
