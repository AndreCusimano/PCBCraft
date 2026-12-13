//! The Classes table of the board Properties: every class, pair, length
//! group and xSignal an object belongs to, as Kind | Name | Source. Tracks, arcs, vias, pads, pours and components
//! show it in their Net Information (or Classes) section.

use crate::model::{NetId, Pcb};
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};
use eframe::egui::{self, Ui};

/// What the table lists the classes of.
#[derive(Clone, Copy, Debug)]
pub enum ClassOf<'a> {
    /// A copper object of this net (track, arc, fill, region, pour).
    Net(NetId),
    /// The via with this index (its net's classes and its own via classes). Not used by a panel yet.
    Via(usize),
    /// Pad `pad` of the footprint with this index (its net's classes, its pad classes, its component's classes).
    Pad(usize, &'a str),
    /// The footprint with this index (its component classes).
    Component(usize),
}

/// One row of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassRow {
    /// "Net Class", "Differential Pair", "Length Group", "xSignal", "Via Class", "Pad Class", "Component Class".
    pub kind: &'static str,
    pub name: String,
    /// Where the membership comes from ("net", "via", "pad", "component").
    pub source: &'static str,
}

fn row(kind: &'static str, name: impl Into<String>, source: &'static str) -> ClassRow {
    ClassRow {
        kind,
        name: name.into(),
        source,
    }
}

fn net_rows(pcb: &Pcb, net: NetId, out: &mut Vec<ClassRow>) {
    let Some(n) = pcb.net(net) else { return };
    for c in n.all_classes() {
        out.push(row("Net Class", c, "net"));
    }
    for d in &pcb.diff_pairs {
        if d.positive == net {
            out.push(row("Differential Pair", format!("{} (P)", d.name), "net"));
        } else if d.negative == net {
            out.push(row("Differential Pair", format!("{} (N)", d.name), "net"));
        }
    }
    for g in pcb.length_groups.iter().filter(|g| g.nets.contains(&net)) {
        out.push(row("Length Group", g.name.clone(), "net"));
    }
}

fn component_rows(pcb: &Pcb, fp: usize, out: &mut Vec<ClassRow>) {
    let Some(f) = pcb.footprints.get(fp) else { return };
    for c in pcb.component_classes.iter().filter(|c| c.members.contains(&f.designator)) {
        out.push(row("Component Class", c.name.clone(), "component"));
    }
    for x in pcb.xsignals.iter().filter(|x| x.from.0 == f.designator || x.to.0 == f.designator) {
        out.push(row("xSignal", x.name.clone(), "component"));
    }
}

/// The rows for `of`, in the order: net classes, pairs, length groups, own classes, component classes, xSignals.
pub fn rows(pcb: &Pcb, of: ClassOf) -> Vec<ClassRow> {
    let mut out = vec![];
    match of {
        ClassOf::Net(n) => net_rows(pcb, n, &mut out),
        ClassOf::Via(i) => {
            if let Some(v) = pcb.vias.get(i) {
                net_rows(pcb, v.net, &mut out);
                out.extend(v.classes.iter().map(|c| row("Via Class", c.clone(), "via")));
            }
        }
        ClassOf::Pad(fp, pad) => {
            if let Some(f) = pcb.footprints.get(fp) {
                if let Some((_, n)) = f.pad_nets.iter().find(|(p, _)| p == pad) {
                    net_rows(pcb, *n, &mut out);
                }
                if let Some((_, cs)) = f.pad_classes.iter().find(|(p, _)| p == pad) {
                    out.extend(cs.iter().map(|c| row("Pad Class", c.clone(), "pad")));
                }
                component_rows(pcb, fp, &mut out);
            }
        }
        ClassOf::Component(fp) => component_rows(pcb, fp, &mut out),
    }
    out
}

/// The Classes table (at least 3 rows, sortable, resizable columns). Returns the row double-clicked, if any.
pub fn show(ui: &mut Ui, rows: &[ClassRow]) -> Option<usize> {
    let defs = [
        ColumnDef::new("kind", "Kind", true, 110.0),
        ColumnDef::new("name", "Name", true, 120.0),
        ColumnDef::new("source", "Source", true, 70.0),
    ];
    table(ui, rows, &defs)
}

/// The Classes table in the form grid's width (`ui_kit::in_form`): the columns share it in fixed proportions.
pub fn show_form(ui: &mut Ui, rows: &[ClassRow]) -> Option<usize> {
    let width = crate::ui_kit::form_width();
    let defs = [
        ColumnDef::new("kind", "Kind", true, width * 0.36),
        ColumnDef::new("name", "Name", true, width * 0.40),
        ColumnDef::new("source", "Source", true, width * 0.24),
    ];
    crate::ui_kit::in_form(ui, |ui| table(ui, rows, &defs))
}

fn table(ui: &mut Ui, rows: &[ClassRow], defs: &[ColumnDef]) -> Option<usize> {
    let cells: Vec<Vec<String>> = rows.iter().map(|r| vec![r.kind.to_string(), r.name.clone(), r.source.to_string()]).collect();
    let mut sel = None;
    let mut opened = None;
    text_table(ui, "pcb_props_classes", defs, &cells, &mut sel, TextOpts::plain(), &mut |i, resp| {
        if resp.double_clicked() {
            opened = Some(i);
        }
    });
    opened
}

/// The "+ Add to class" button: a popup with the net classes `classes`. Returns the class picked this frame.
pub fn add_to_class(ui: &mut Ui, id: &str, classes: &[String]) -> Option<String> {
    let key = egui::Id::new(("add_to_class", id));
    let resp = crate::ui_kit::bordered_button(ui, "+ Add to class", crate::ui_kit::FORM_VALUE_W);
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(key));
    }
    let mut picked = None;
    egui::popup_below_widget(ui, key, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_min_width(160.0);
        if classes.is_empty() {
            ui.weak("No net classes");
        }
        for c in classes {
            if ui.button(c.as_str()).clicked() {
                picked = Some(c.clone());
                ui.memory_mut(|m| m.close_popup());
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiffPair, Net};

    #[test]
    fn a_net_lists_every_class_and_pair() {
        let mut pcb = Pcb::default();
        pcb.nets.push(Net {
            id: NetId(1),
            name: "HV_IN".into(),
            class: "Power".into(),
            color: None,
            classes: vec!["HighVoltage".into()],
        });
        pcb.diff_pairs.push(DiffPair {
            name: "USB".into(),
            positive: NetId(1),
            negative: NetId(2),
        });
        let r = rows(&pcb, ClassOf::Net(NetId(1)));
        let names: Vec<&str> = r.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Power", "HighVoltage", "USB (P)"]);
        assert_eq!(r[2].kind, "Differential Pair");
    }
}
