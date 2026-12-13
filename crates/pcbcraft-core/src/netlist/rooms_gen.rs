//! Rooms from the schematic (Project Options > Class Generation, "Generate Rooms" per sheet): one room
//! per instance of a checked sheet. The room is named after the sheet (its file name without the
//! extension) plus the instance suffix from the hierarchy (`_A`, `_B` ... for a repeated sheet; none
//! when the sheet is placed once), and holds the parts of that instance. Update PCB turns these into
//! board rooms (`netlist::eco`); the shape of a room is made on the board, not here.

use super::hier;
use super::NlRoom;
use crate::model::Project;

/// The sheet name a room is named after: the document name without its extension ("Power.SchDoc" -> "Power").
pub fn sheet_base(doc_name: &str) -> &str {
    match doc_name.rfind('.') {
        Some(i) if i > 0 && doc_name.len() - i <= 8 => &doc_name[..i],
        _ => doc_name,
    }
}

/// The rooms the project's options ask for: one per instance of each sheet whose Class Generation row has
/// "Generate Rooms" on, in hierarchy order. An instance without parts gets no room.
pub fn sheet_rooms(project: &Project) -> Vec<NlRoom> {
    let opts = &project.options.class_gen;
    let mut out: Vec<NlRoom> = vec![];
    for inst in hier::instances(project) {
        if !opts.sheet(&inst.document).rooms {
            continue;
        }
        let parts: Vec<u64> = inst.parts.iter().map(|p| p.uid).collect();
        if parts.is_empty() {
            continue;
        }
        let name = format!("{}{}", sheet_base(&inst.document), inst.suffix);
        out.push(NlRoom {
            name,
            sheet: inst.document.clone(),
            parts,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_name_drops_the_extension_only() {
        assert_eq!(sheet_base("Power.SchDoc"), "Power");
        assert_eq!(sheet_base("Power Supply"), "Power Supply");
        assert_eq!(sheet_base("a.verylongextension"), "a.verylongextension");
        assert_eq!(sheet_base(".hidden"), ".hidden");
    }
}
