//! Properties helpers of the hierarchy objects (Sheet Symbol, Sheet Entry): the table of a symbol's entries and
//! the check of its entries against the ports of the child document.

use super::obj_props::io_name;
use super::obj_sheet::side_name;
use super::sheet_links::SheetDoc;
use crate::model::*;
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};
use eframe::egui::{Id, Ui};

/// Column definitions of the sheet entries table: Name / Side / Type / Offset.
pub fn entry_defs() -> Vec<ColumnDef> {
    vec![
        ColumnDef::new("name", "Name", true, 84.0),
        ColumnDef::new("side", "Side", true, 56.0),
        ColumnDef::new("type", "Type", true, 96.0),
        ColumnDef::new("offset", "Offset", true, 64.0),
    ]
}

/// The rows of the sheet entries table, one per entry: name, side, electrical type and offset text.
pub fn entry_rows(entries: &[SheetEntry], mm: bool, um: f32) -> Vec<Vec<String>> {
    entries
        .iter()
        .map(|e| {
            vec![
                e.name.clone(),
                side_name(e.side).to_string(),
                io_name(e.io).to_string(),
                super::fmt_units(e.offset, mm, um),
            ]
        })
        .collect()
}

/// The names of the entries that have no port of the same name in the child (in entry order). Pure: the
/// caller gives the entry names and the child's port names.
pub fn entries_without_port(entries: &[String], ports: &[String]) -> Vec<String> {
    entries.iter().filter(|n| !ports.contains(n)).cloned().collect()
}

/// The port names of the child document `child` (by document name). Empty when the child is unknown.
pub fn child_ports(docs: &[SheetDoc], child: &str) -> Vec<String> {
    docs.iter()
        .find(|d| d.name == child)
        .map(|d| d.ports.iter().map(|(n, _)| n.clone()).collect())
        .unwrap_or_default()
}

/// Memory key of the selected row of the entries table of the sheet symbol `i`.
pub fn entry_sel_id(i: usize) -> Id {
    Id::new(("sheet_entries_sel", i))
}

/// The entries table of the sheet symbol `i`. Returns the row a double click hit (its entry index), if any; the
/// selected row is kept in memory under `entry_sel_id`.
pub fn entry_table(ui: &mut Ui, i: usize, entries: &[SheetEntry], mm: bool, um: f32) -> (Option<usize>, Option<usize>) {
    let rows = entry_rows(entries, mm, um);
    let defs = entry_defs();
    let mut sel: Option<usize> = ui.data(|d| d.get_temp::<Option<usize>>(entry_sel_id(i))).flatten();
    if sel.is_some_and(|k| k >= entries.len()) {
        sel = None;
    }
    let mut dbl: Option<usize> = None;
    crate::ui_kit::in_form(ui, |ui| {
        text_table(ui, "sheet_entries", &defs, &rows, &mut sel, TextOpts::plain(), &mut |n, resp| {
            if resp.double_clicked() {
                dbl = Some(n);
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(entry_sel_id(i), sel));
    (sel, dbl)
}

/// The top-left corner and the size of a note box with corners `min` and `max` (the size is never negative).
pub fn note_location_size(min: [f32; 2], max: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    (min, [(max[0] - min[0]).max(0.0), (max[1] - min[1]).max(0.0)])
}

/// Moves a note box to the top-left corner `at`, keeping its size. Returns the new corners.
pub fn note_moved(min: [f32; 2], max: [f32; 2], at: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let (_, size) = note_location_size(min, max);
    (at, [at[0] + size[0], at[1] + size[1]])
}

/// Resizes a note box from its top-left corner `min` to `size`. Returns the new corners.
pub fn note_resized(min: [f32; 2], size: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    (min, [min[0] + size[0].max(0.0), min[1] + size[1].max(0.0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_without_a_port_are_reported() {
        let entries: Vec<String> = ["VCC", "GND", "SDA"].iter().map(|s| s.to_string()).collect();
        let ports: Vec<String> = ["GND", "VCC"].iter().map(|s| s.to_string()).collect();
        assert_eq!(entries_without_port(&entries, &ports), vec!["SDA".to_string()]);
        assert_eq!(entries_without_port(&entries, &[]).len(), 3, "an unknown child has no ports");
        assert!(entries_without_port(&[], &ports).is_empty());
    }

    #[test]
    fn child_ports_are_found_by_document_name() {
        let docs = vec![SheetDoc {
            id: 1,
            name: "Power.SchDoc".into(),
            ports: vec![("VCC".into(), PortIo::Input)],
            children: vec![],
        }];
        assert_eq!(child_ports(&docs, "Power.SchDoc"), vec!["VCC".to_string()]);
        assert!(child_ports(&docs, "Other.SchDoc").is_empty());
    }

    #[test]
    fn a_note_moves_by_its_top_left_and_keeps_its_size() {
        let (min, max) = ([10.0, 20.0], [30.0, 50.0]);
        assert_eq!(note_location_size(min, max), ([10.0, 20.0], [20.0, 30.0]));
        assert_eq!(note_moved(min, max, [0.0, 0.0]), ([0.0, 0.0], [20.0, 30.0]));
        assert_eq!(
            note_resized([10.0, 20.0], [5.0, -4.0]),
            ([10.0, 20.0], [15.0, 20.0]),
            "a negative size is clamped"
        );
    }
}
