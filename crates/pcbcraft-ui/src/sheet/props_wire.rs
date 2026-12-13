//! Properties of a schematic wire, a net label and a bus. A wire
//! shows one segment (a click on it: Start, End, Length) or the whole wire (a double click: Length and the Vertices
//! table). Both have Width, Own colour, Locked and Net Information. The net, its classes, the label count and the
//! connections come from the netlist: `object_net` builds them and the app stores them in `Sheet::object_net`.
//! Several wires, labels or buses of one kind are edited together (`wires_multi`, `labels_multi`, `buses_multi`).

use super::wire_edit::move_wire_point;
use super::{fmt_units, shown_of, shown_speed, shown_suffix, sub_of_shown, Sel, SheetState};
use crate::canvas::text_style_ui::{HeightSrc, HeightUnit, TextEditor};
use crate::model::*;
use crate::netlist::{Netlist, ObjectNet};
use crate::pcb::props_classes::{show_form, ClassRow};
use crate::ui_kit::mixed::{common, xy_row, MixedCheck, MixedChoice, MixedF32, MixedText};
use crate::ui_kit::table::{cell_ui, queue_column_set, seeded_column_set, text_table, ColumnDef, Table, TextOpts};
use crate::ui_kit::{self, pal, section_mem};
use eframe::egui::{self, vec2, Pos2, Rect, Ui};

/// A coordinate field shown from the grid origin `off`. Returns true when it changed.
pub(super) fn num(ui: &mut Ui, v: &mut f32, off: f32, mm: bool, um: f32) -> bool {
    let mut s = shown_of(*v - off, mm, um);
    let r = ui.add(egui::DragValue::new(&mut s).speed(shown_speed(mm, um)).suffix(shown_suffix(mm)));
    if r.changed() {
        *v = sub_of_shown(s, mm, um) + off;
    }
    r.changed()
}

/// A coordinate in the shown unit, from the grid origin `off`.
fn shown(v: f32, off: f32, mm: bool, um: f32) -> f32 {
    shown_of(v - off, mm, um)
}

/// An absolute X/Y row of a point. Returns the point with the axis that was typed changed, or None.
pub(super) fn point_row(ui: &mut Ui, id: &str, label: &str, p: [f32; 2], go: Pos2, mm: bool, um: f32) -> Option<[f32; 2]> {
    let decimals = if mm { 3 } else { 1 };
    let (x, y) = xy_row(
        ui,
        id,
        label,
        Some(shown(p[0], go.x, mm, um)),
        Some(shown(p[1], go.y, mm, um)),
        shown_suffix(mm),
        decimals,
    );
    if x.is_none() && y.is_none() {
        return None;
    }
    Some([
        x.map_or(p[0], |v| sub_of_shown(v, mm, um) + go.x),
        y.map_or(p[1], |v| sub_of_shown(v, mm, um) + go.y),
    ])
}

pub(super) use super::obj_props::locked_row;

/// The Rotation combo of a quarter-turn object (labels, ports, off-sheet connectors). Returns true when it changed.
pub(super) fn rot_row(ui: &mut Ui, id: &str, rot: &mut u8) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Rotation", |ui| {
        ui_kit::combo(ui, id, crate::units::angle_label((*rot % 4) as f64 * 90.0), ui_kit::ComboW::Medium, |ui| {
            for q in 0..4u8 {
                changed |= ui.selectable_value(&mut *rot, q, crate::units::angle_label(q as f64 * 90.0)).changed();
            }
        });
    });
    changed
}

/// The Width combo of a wire or bus (its stroke is the standard one times the factor). Returns true when it changed.
pub(super) fn width_row(ui: &mut Ui, width: &mut LineWidth) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, "Width", |ui| {
        ui_kit::combo(ui, "wire_width", width.name(), ui_kit::ComboW::Medium, |ui| {
            for w in LineWidth::ALL {
                changed |= ui.selectable_value(&mut *width, w, w.name()).changed();
            }
        });
    });
    changed
}

/// The colour row: a tick for an own colour (off = the sheet's wire colour) and the colour. Returns true when it changed.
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

/// The Net Information rows: the net (or "none"), the Classes table and how many labels name it.
pub(super) fn net_rows(ui: &mut Ui, info: Option<&ObjectNet>) {
    net_rows_with(ui, info, true);
}

/// The Net Information rows, with or without the Classes table (a wire shows its classes and pair in sections of their
/// own, `props_net_dir::wire_sections`).
fn net_rows_with(ui: &mut Ui, info: Option<&ObjectNet>, classes: bool) {
    let net = info.map_or("", |i| i.net.as_str());
    ui_kit::prop_row(ui, "Net", |ui| {
        if net.is_empty() {
            ui.colored_label(pal::WEAK, "none");
        } else {
            ui.label(net);
        }
    });
    if classes {
        let rows: Vec<ClassRow> = info.map_or(vec![], |i| {
            i.classes
                .iter()
                .map(|(k, n)| ClassRow {
                    kind: k,
                    name: n.clone(),
                    source: "schematic directive",
                })
                .collect()
        });
        show_form(ui, &rows);
    }
    let labels = info.map_or(0, |i| i.labels);
    ui_kit::prop_row(ui, "Labels", |ui| ui.label(labels.to_string()));
}

/// The sheets that connect to the net (other sheets' ports and sheet entries of the same name), as a table.
/// A double click opens that sheet with the object selected: the request goes to `request_open`.
pub fn connected_table(ui: &mut Ui, info: Option<&ObjectNet>) {
    let rows: Vec<Vec<String>> = info.map_or(vec![], |i| {
        i.connected.iter().map(|(_, doc, kind, _)| vec![doc.clone(), kind.to_string()]).collect()
    });
    if rows.is_empty() {
        return;
    }
    let width = ui_kit::form_width();
    let defs = [
        ColumnDef::new("sheet", "Sheet", true, width * 0.6),
        ColumnDef::new("object", "Object", true, width * 0.4),
    ];
    let mut opened: Option<usize> = None;
    ui_kit::in_form(ui, |ui| {
        let mut sel = None;
        text_table(ui, "sch_props_connected", &defs, &rows, &mut sel, TextOpts::plain(), &mut |i, resp| {
            if resp.double_clicked() {
                opened = Some(i);
            }
        });
    });
    if let (Some(k), Some(info)) = (opened, info) {
        if let Some((doc, _, _, sel)) = info.connected.get(k) {
            request_open(ui.ctx(), *doc, *sel);
        }
    }
}

/// Asks the app to open document `doc` with `sel` selected (the Connected To double click). The app takes the
/// request after the sheet is drawn (`take_open_request`, see `app/dock.rs`).
pub fn request_open(ctx: &egui::Context, doc: u64, sel: Sel) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("sch_open_request"), (doc, sel)));
}

/// The request made by `request_open` this frame, if any.
pub fn take_open_request(ctx: &egui::Context) -> Option<(u64, Sel)> {
    let id = egui::Id::new("sch_open_request");
    ctx.data_mut(|d| {
        let v = d.get_temp::<(u64, Sel)>(id);
        d.remove::<(u64, Sel)>(id);
        v
    })
}

/// The Vertices table of a wire or bus: # / X / Y, X and Y editable in the cells. An order table (the rows keep the
/// path's order); the column arrangement is kept with the other tables. Returns the points that changed (index, new
/// point); the caller applies them.
pub(super) fn vertices_table(ui: &mut Ui, pts: &mut [[f32; 2]], go: Pos2, mm: bool, um: f32) -> Vec<(usize, [f32; 2])> {
    let before: Vec<[f32; 2]> = pts.to_vec();
    let w = ui_kit::form_width();
    let defs = [
        ColumnDef::new("n", "#", true, w * 0.2),
        ColumnDef::new("x", "X", true, w * 0.4),
        ColumnDef::new("y", "Y", true, w * 0.4),
    ];
    let ctx = ui.ctx().clone();
    let saved = seeded_column_set(&ctx, "sch_props_vertices");
    let mut cs = saved.clone();
    let ids = cs.visible_ids(&defs);
    let mut sel = None;
    let n = pts.len();
    let suffix = shown_suffix(mm);
    ui_kit::in_form(ui, |ui| {
        Table::new("sch_props_vertices", &[]).columns(&mut cs, &defs).max_body(200.0).show(
            ui,
            n,
            &mut sel,
            &mut |ui, row, col, rect: Rect, _| {
                let mut c = cell_ui(ui, rect);
                let id = ids.get(col).map_or("", String::as_str);
                if id == "n" {
                    c.label((row + 1).to_string());
                    return;
                }
                let axis = if id == "x" { 0 } else { 1 };
                let origin = if axis == 0 { go.x } else { go.y };
                let mut v = shown(pts[row][axis], origin, mm, um);
                let r = c.add(
                    egui::DragValue::new(&mut v)
                        .speed(shown_speed(mm, um))
                        .suffix(suffix)
                        .max_decimals(if mm { 3 } else { 1 }),
                );
                if r.changed() {
                    pts[row][axis] = sub_of_shown(v, mm, um) + origin;
                }
            },
            &mut |_, _| {},
        );
    });
    if cs != saved {
        queue_column_set(&ctx, "sch_props_vertices", cs);
    }
    (0..n).filter(|&k| before[k] != pts[k]).map(|k| (k, pts[k])).collect()
}

/// Properties of wire `i`: one segment or the whole wire (`single_segment`). Returns true when the sheet changed.
pub fn wire_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let seg = super::selection::single_segment(sheet, st).map(|(_, k)| k);
    let mut pts = sheet.wires[i].points.clone();
    let mut changed = false;
    let mut moves: Vec<(usize, [f32; 2])> = vec![];
    ui.label(ui_kit::bold_text(if seg.is_some() { "Wire Segment" } else { "Wire" }));
    ui.separator();
    if section_mem(ui, "Wire › Location", "Location") {
        match seg {
            Some(k) => {
                let (a, b) = (pts[k], pts[k + 1]);
                if let Some(to) = point_row(ui, "wire_start", "Start", a, go, mm, um) {
                    moves.push((k, to));
                }
                if let Some(to) = point_row(ui, "wire_end", "End", b, go, mm, um) {
                    moves.push((k + 1, to));
                }
                let len = vec2(b[0] - a[0], b[1] - a[1]).length();
                ui_kit::prop_row(ui, "Length", |ui| ui.label(fmt_units(len, mm, um)));
            }
            None => {
                let len: f32 = pts.windows(2).map(|s| vec2(s[1][0] - s[0][0], s[1][1] - s[0][1]).length()).sum();
                ui_kit::prop_row(ui, "Length", |ui| ui.label(fmt_units(len, mm, um)));
            }
        }
        changed |= locked_row(ui, &mut sheet.wires[i].locked);
    }
    if section_mem(ui, "Wire › Properties", "Properties") {
        let w = &mut sheet.wires[i];
        changed |= width_row(ui, &mut w.width);
        changed |= own_colour(ui, &mut w.color);
    }
    if section_mem(ui, "Wire › Net Information", "Net Information") {
        net_rows_with(ui, sheet.object_net.as_ref(), false);
        connected_table(ui, sheet.object_net.as_ref());
    }
    super::props_net_dir::wire_sections(ui, sheet.object_net.as_ref(), &sheet.net_classes);
    if seg.is_none() && section_mem(ui, "Wire › Vertices", "Vertices") {
        moves = vertices_table(ui, &mut pts, go, mm, um);
    }
    for (k, to) in moves {
        changed |= move_wire_point(sheet, i, k, to);
    }
    changed
}

/// Properties of net label `i`, in the spec order: Location (X/Y, Rotation, Locked), Properties (Net Name, then the
/// Font block), Net Information. Returns true when the sheet changed.
pub fn label_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let mut changed = false;
    ui.label(ui_kit::bold_text("Net Label"));
    ui.separator();
    let Some(l) = sheet.labels.get_mut(i) else { return false };
    if section_mem(ui, "Label › Location", "Location") {
        if let Some(p) = point_row(ui, "label_xy", "Location", l.pos, go, mm, um) {
            l.pos = p;
            changed = true;
        }
        changed |= rot_row(ui, "label_rot", &mut l.rot);
        changed |= locked_row(ui, &mut l.locked);
    }
    if section_mem(ui, "Label › Properties", "Properties") {
        ui_kit::prop_row(ui, "Net Name", |ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut l.text).desired_width(160.0)).changed()
        });
        // The font block only: the text, position and rotation are the rows above.
        changed |= TextEditor::new(("sch_label", i), &mut l.style, (TbAlign::Left, TbVAlign::Bottom), HeightUnit::Sheet)
            .height(HeightSrc::Style(8.0))
            .show(ui);
    }
    if section_mem(ui, "Label › Net Information", "Net Information") {
        net_rows(ui, sheet.object_net.as_ref());
        connected_table(ui, sheet.object_net.as_ref());
    }
    changed
}

/// The net a selected wire, label, port, off-sheet connector or bus entry is on, with its classes, label count and
/// the other sheets it connects to. `nl` is the netlist of the project `project`; `doc` is the sheet shown. None
/// when the selection is not one of those objects or the sheet is not in the project.
pub fn object_net(project: &Project, nl: &Netlist, doc: u64, st: &SheetState) -> Option<ObjectNet> {
    let sheet = match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
        Some(DocKind::Sheet(s)) => s,
        _ => return None,
    };
    let pins: Vec<(String, [f32; 2])> = nl
        .nets
        .iter()
        .flat_map(|n| n.pins.iter().filter(|q| q.doc == doc).map(move |q| (n.name.clone(), q.pos)))
        .collect();
    let net = match st.sel {
        Sel::Label(i) => sheet.labels.get(i)?.text.clone(),
        Sel::Port(i) => sheet.ports.get(i)?.name.clone(),
        Sel::OffSheet(i) => sheet.off_sheets.get(i)?.name.clone(),
        Sel::BusEntry(i) => {
            let p = sheet.bus_entries.get(i)?.b;
            super::highlight::net_name_at(sheet, p, &pins).unwrap_or_default()
        }
        Sel::Wire(i) => {
            let w = sheet.wires.get(i)?;
            let k = st.wire_seg.unwrap_or(0).min(w.points.len().saturating_sub(1));
            let p = *w.points.get(k)?;
            super::highlight::net_name_at(sheet, p, &pins).unwrap_or_else(|| if w.net_no > 0 { format!("Net{}", w.net_no) } else { String::new() })
        }
        _ => return None,
    };
    let mut info = ObjectNet {
        net: net.clone(),
        ..Default::default()
    };
    if net.is_empty() {
        return Some(info);
    }
    let sheets = || {
        project.docs.iter().filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some((d, s)),
            _ => None,
        })
    };
    info.labels = sheets().flat_map(|(_, s)| s.labels.iter()).filter(|l| l.text == net).count();
    for d in nl.directives.iter().filter(|d| !d.diff && d.net == net) {
        let class = sheets()
            .find(|(x, _)| x.id == d.doc)
            .and_then(|(_, s)| s.param_sets.iter().find(|p| p.pos == d.pos))
            .map(|p| p.class.clone());
        if let Some(c) = class.filter(|c| !c.is_empty()) {
            info.classes.push(("Net Class", c));
        }
    }
    for p in nl.diff_pairs.iter().filter(|p| p.positive == net || p.negative == net) {
        info.classes.push(("Differential Pair", p.name.clone()));
    }
    info.class_sources = crate::netlist::net_props::class_sources(project, nl, &net);
    info.pair = crate::netlist::net_props::net_pair(nl, &net);
    for (d, s) in sheets().filter(|(d, _)| d.id != doc) {
        for (k, _) in s.ports.iter().enumerate().filter(|(_, p)| p.name == net) {
            info.connected.push((d.id, d.name.clone(), "Port", Sel::Port(k)));
        }
        for (si, sym) in s.sheet_symbols.iter().enumerate() {
            for (ei, _) in sym.entries.iter().enumerate().filter(|(_, e)| e.name == net) {
                info.connected.push((d.id, d.name.clone(), "Sheet Entry", Sel::SheetEntry(si, ei)));
            }
        }
    }
    Some(info)
}

/// The padlock of several objects (`ui_kit::lock_row_mixed`): the shared value, or a half-tone padlock and "—" when
/// they differ. Returns the value picked, if any (a mixed padlock locks all).
pub(super) fn locked_multi(ui: &mut Ui, values: Vec<bool>) -> Option<bool> {
    ui_kit::lock_row_mixed(ui, common(values))
}

/// The Width combo of several wires or buses: the shared width, or "—". Returns the width picked, if any.
pub(super) fn width_multi(ui: &mut Ui, id: &str, widths: Vec<LineWidth>) -> Option<LineWidth> {
    let opts: Vec<(LineWidth, String)> = LineWidth::ALL.iter().map(|w| (*w, w.name().to_string())).collect();
    let mut picked = None;
    ui_kit::prop_row(ui, "Width", |ui| picked = MixedChoice::new(id, common(widths), &opts).show(ui));
    picked
}

/// The Own colour of several objects: the shared own/none state (a tick, "—" when they differ) and, when all have
/// the same own colour, its swatch. Returns (tick picked, colour picked).
pub(super) fn colour_multi(ui: &mut Ui, values: &[Option<[u8; 3]>]) -> (Option<bool>, Option<[u8; 3]>) {
    let own = common(values.iter().map(|c| c.is_some()));
    let shared = common(values.iter().copied()).flatten();
    let (mut tick, mut colour) = (None, None);
    ui_kit::prop_row(ui, "Colour", |ui| {
        tick = MixedCheck::new("multi_own_colour", own).show(ui);
        if own == Some(true) {
            match shared {
                Some(mut c) => {
                    if ui_kit::colour_pick_rgb(ui, &mut c) {
                        colour = Some(c);
                    }
                }
                None => {
                    ui.colored_label(pal::WEAK, "\u{2014}");
                }
            }
        }
    });
    (tick, colour)
}

/// Applies the picked own-colour tick and swatch to each `colour` of `targets`. Returns true when one changed.
pub(super) fn apply_colour(targets: &mut [&mut Option<[u8; 3]>], tick: Option<bool>, colour: Option<[u8; 3]>) -> bool {
    let mut changed = false;
    for c in targets.iter_mut() {
        if let Some(on) = tick {
            let v = if on { c.or(Some([0, 0, 0])) } else { None };
            if **c != v {
                **c = v;
                changed = true;
            }
        }
        if let Some(v) = colour {
            if c.is_some() && **c != Some(v) {
                **c = Some(v);
                changed = true;
            }
        }
    }
    changed
}

/// Several wires (all of one kind): Length (read), Width, Own colour and Lock, with "—" where they differ. A change applies to
/// every wire in one step. Returns true when the sheet changed.
pub fn wires_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: super::props_conn::MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::Wire(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.wires.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Wires › Location", "Location") {
        // The length of each wire, as the single wire shows it: the shared one, or "—".
        let len = |w: &Wire| -> f32 { w.points.windows(2).map(|s| vec2(s[1][0] - s[0][0], s[1][1] - s[0][1]).length()).sum() };
        let shared = common(idx.iter().map(|i| (len(&sheet.wires[*i]) * 1000.0).round() as i64));
        let text = shared.map_or(crate::ui_kit::mixed::MIXED.to_string(), |l| fmt_units(l as f32 / 1000.0, loc.mm, loc.um));
        ui_kit::prop_row(ui, "Length", |ui| ui.label(text));
    }
    if section_mem(ui, "Wires › Properties", "Properties") {
        let widths: Vec<LineWidth> = idx.iter().map(|i| sheet.wires[*i].width).collect();
        if let Some(w) = width_multi(ui, "multi_wire_width", widths) {
            for i in &idx {
                sheet.wires[*i].width = w;
            }
            changed = true;
        }
        let cols: Vec<Option<[u8; 3]>> = idx.iter().map(|i| sheet.wires[*i].color).collect();
        let (tick, colour) = colour_multi(ui, &cols);
        let mut refs: Vec<&mut Option<[u8; 3]>> = sheet
            .wires
            .iter_mut()
            .enumerate()
            .filter(|(k, _)| idx.contains(k))
            .map(|(_, w)| &mut w.color)
            .collect();
        changed |= apply_colour(&mut refs, tick, colour);
    }
    let locked: Vec<bool> = idx.iter().map(|i| sheet.wires[*i].locked).collect();
    if let Some(on) = locked_multi(ui, locked) {
        for i in &idx {
            sheet.wires[*i].locked = on;
        }
        changed = true;
    }
    changed
}

/// Several buses: Width, Own colour and Locked, as for wires. Returns true when the sheet changed.
pub fn buses_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], _loc: super::props_conn::MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::Bus(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.buses.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Buses › Properties", "Properties") {
        let widths: Vec<LineWidth> = idx.iter().map(|i| sheet.buses[*i].width).collect();
        if let Some(w) = width_multi(ui, "multi_bus_width", widths) {
            for i in &idx {
                sheet.buses[*i].width = w;
            }
            changed = true;
        }
        let cols: Vec<Option<[u8; 3]>> = idx.iter().map(|i| sheet.buses[*i].color).collect();
        let (tick, colour) = colour_multi(ui, &cols);
        let mut refs: Vec<&mut Option<[u8; 3]>> = sheet
            .buses
            .iter_mut()
            .enumerate()
            .filter(|(k, _)| idx.contains(k))
            .map(|(_, b)| &mut b.color)
            .collect();
        changed |= apply_colour(&mut refs, tick, colour);
    }
    let locked: Vec<bool> = idx.iter().map(|i| sheet.buses[*i].locked).collect();
    if let Some(on) = locked_multi(ui, locked) {
        for i in &idx {
            sheet.buses[*i].locked = on;
        }
        changed = true;
    }
    changed
}

/// Several net labels: Location (Rotation, Locked), Properties (Net Name renames all, Text Height, and the look of
/// the first label written to all). Returns true when the sheet changed.
pub fn labels_multi(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], loc: super::props_conn::MultiLoc) -> bool {
    let idx: Vec<usize> = set
        .iter()
        .filter_map(|s| if let Sel::Label(i) = s { Some(*i) } else { None })
        .filter(|i| *i < sheet.labels.len())
        .collect();
    let mut changed = false;
    if section_mem(ui, "Labels › Location", "Location") {
        changed |= loc.rows(ui, sheet, set);
        let opts: Vec<(u8, String)> = (0..4u8).map(|q| (q, crate::units::angle_label(q as f64 * 90.0))).collect();
        let rots: Vec<u8> = idx.iter().map(|i| sheet.labels[*i].rot % 4).collect();
        let mut picked = None;
        ui_kit::prop_row(ui, "Rotation", |ui| picked = MixedChoice::new("multi_label_rot", common(rots), &opts).show(ui));
        if let Some(r) = picked {
            for i in &idx {
                sheet.labels[*i].rot = r;
            }
            changed = true;
        }
        let locked: Vec<bool> = idx.iter().map(|i| sheet.labels[*i].locked).collect();
        if let Some(on) = locked_multi(ui, locked) {
            for i in &idx {
                sheet.labels[*i].locked = on;
            }
            changed = true;
        }
    }
    if section_mem(ui, "Labels › Properties", "Properties") {
        let names: Vec<String> = idx.iter().map(|i| sheet.labels[*i].text.clone()).collect();
        let shared = common(names);
        let mut renamed = None;
        ui_kit::prop_row(ui, "Net Name", |ui| renamed = MixedText::new("multi_label_name", shared.as_deref()).show(ui));
        if let Some(t) = renamed {
            for i in &idx {
                sheet.labels[*i].text = t.clone();
            }
            changed = true;
        }
        let sizes: Vec<f32> = idx
            .iter()
            .map(|i| sheet.labels[*i].style.as_ref().and_then(|s| s.size).unwrap_or(8.0))
            .collect();
        let mut size = None;
        ui_kit::prop_row(ui, "Text Height", |ui| {
            size = MixedF32::new(
                "multi_label_height",
                common(sizes.iter().map(|s| (*s * 100.0).round() as i64)).map(|s| s as f32 / 100.0),
            )
            .decimals(2)
            .show(ui)
        });
        if let Some(v) = size {
            for i in &idx {
                sheet.labels[*i].style.get_or_insert_with(Default::default).size = Some(v);
            }
            changed = true;
        }
        // The look (Font, Style, Colour, Anchor) of the labels: "—" where they differ, a change writes its field to all.
        changed |= super::props_multi::look_rows(ui, sheet, set);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(points: &[[f32; 2]]) -> Wire {
        Wire {
            points: points.to_vec(),
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        }
    }

    #[test]
    fn moving_a_wire_end_moves_the_attached_wire_and_dot_and_keeps_legs_straight() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [0.0, 10.0], [20.0, 10.0]]));
        s.wires.push(wire(&[[20.0, 10.0], [40.0, 10.0]]));
        s.junctions.push(Junction::at([20.0, 10.0]));
        assert!(move_wire_point(&mut s, 0, 2, [30.0, 20.0]));
        assert_eq!(s.wires[0].points.last(), Some(&[30.0, 20.0]));
        assert_eq!(s.wires[1].points[0], [30.0, 20.0], "the attached wire follows");
        assert_eq!(s.junctions[0].pos, [30.0, 20.0], "the dot follows");
        for w in &s.wires {
            for p in w.points.windows(2) {
                assert!(p[0][0] == p[1][0] || p[0][1] == p[1][1], "every leg is axis-aligned: {p:?}");
            }
        }
    }

    #[test]
    fn moving_to_the_same_point_changes_nothing() {
        let mut s = Sheet::default();
        s.wires.push(wire(&[[0.0, 0.0], [10.0, 0.0]]));
        assert!(!move_wire_point(&mut s, 0, 1, [10.0, 0.0]));
    }

    #[test]
    fn apply_colour_sets_the_tick_and_the_swatch_on_every_target() {
        let (mut a, mut b): (Option<[u8; 3]>, Option<[u8; 3]>) = (None, Some([1, 2, 3]));
        let changed = apply_colour(&mut [&mut a, &mut b], Some(true), Some([9, 9, 9]));
        assert!(changed);
        assert_eq!(a, Some([9, 9, 9]), "a tick on makes an own colour, then the swatch sets it");
        assert_eq!(b, Some([9, 9, 9]), "an own colour the object had is replaced by the swatch");
        assert!(!apply_colour(&mut [&mut a, &mut b], None, None));
    }
}
