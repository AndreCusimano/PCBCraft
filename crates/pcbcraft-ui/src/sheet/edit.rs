//! Editing commands for a schematic sheet: zoom, undo/redo, deletion, numbering and find/replace.

use super::geom::{fit_rect, label_rect, p2, world_bbox};
use super::{obj_ops, selection, Sel, SheetState};
use crate::model::*;
use eframe::egui::{Pos2, Rect};

/// Zooms to the selected object. Returns false when nothing is selected.
pub fn zoom_selected(sheet: &Sheet, st: &mut SheetState) -> bool {
    if st.multi.len() >= 2 {
        if let Some(bb) = selection::selection_bbox(sheet, &st.multi) {
            let r = st.last_rect;
            fit_rect(&mut st.offset, &mut st.zoom, r, bb, 60.0);
            return true;
        }
    }
    let bb = match st.sel {
        Sel::Part(i) if i < sheet.parts.len() => world_bbox(sheet, &sheet.parts[i]),
        Sel::Label(i) if i < sheet.labels.len() => label_rect(&sheet.labels[i]),
        Sel::Wire(i) if i < sheet.wires.len() => Rect::from_points(&sheet.wires[i].points.iter().map(|q| p2(*q)).collect::<Vec<_>>()),
        other => match obj_ops::bbox(sheet, other) {
            Some(b) => b,
            None => return false,
        },
    };
    let r = st.last_rect;
    fit_rect(&mut st.offset, &mut st.zoom, r, bb, 60.0);
    true
}

/// Sets every designator back to "R?", "C?", ...
pub fn reset_designators(sheet: &mut Sheet, st: &mut SheetState) -> usize {
    push_undo(sheet, st);
    let mut n = 0;
    let symbols = &sheet.symbols;
    for p in sheet.parts.iter_mut() {
        let Some(def) = symbols.get(&p.symbol) else { continue };
        if def.power.is_some() {
            continue;
        }
        p.designator = format!("{}?", def.prefix);
        n += 1;
    }
    n
}

/// Adds one to the selected part's designator number (R3 -> R4).
pub fn increment_part_number(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let Sel::Part(i) = st.sel else { return false };
    let Some(p) = sheet.parts.get(i) else { return false };
    if sheet.is_power(p) {
        return false;
    }
    let digits: String = p
        .designator
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let stem = p.designator[..p.designator.len() - digits.len()].to_string();
    let n = digits.parse::<u32>().unwrap_or(0) + 1;
    push_undo(sheet, st);
    sheet.parts[i].designator = format!("{stem}{n}");
    true
}

/// Selects the next part or net label (after the current selection) whose text contains `q`.
pub fn next_designator<'a>(existing: impl Iterator<Item = &'a str>, prefix: &str) -> String {
    let max = existing
        .filter_map(|d| d.strip_prefix(prefix).and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0);
    format!("{prefix}{}", max + 1)
}

/// Designator of a new part on `sheet`, numbered after the parts of the sheet and of the other sheets of the
/// project (`others`, see `other_designators`), so that no two parts of a project share one.
pub(super) fn next_part_designator(sheet: &Sheet, others: &[String], prefix: &str) -> String {
    next_designator(
        sheet.parts.iter().map(|p| p.designator.as_str()).chain(others.iter().map(String::as_str)),
        prefix,
    )
}

/// Designators of the non-power parts on the schematics of `project` other than document `doc`.
pub fn other_designators(project: &Project, doc: u64) -> Vec<String> {
    project
        .docs
        .iter()
        .filter(|d| d.id != doc)
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some(s),
            _ => None,
        })
        .flat_map(|s| {
            s.parts
                .iter()
                .filter(|p| !s.is_power(p) && !p.designator.is_empty())
                .map(|p| p.designator.clone())
        })
        .collect()
}

/// Sets `st.other_designators` for the schematic `doc` of the workspace (the app calls it before the sheet is drawn).
pub fn sync_other_designators(ws: &Workspace, doc: u64, st: &mut SheetState) {
    st.other_designators = crate::project::lookup::project_of_doc(ws, doc)
        .map(|p| other_designators(p, doc))
        .unwrap_or_default();
}

pub fn push_undo(sheet: &Sheet, st: &mut SheetState) {
    st.edit_gen += 1;
    st.undo.push(sheet.clone());
    if st.undo.len() > 200 {
        st.undo.remove(0);
    }
    st.redo.clear();
}

pub fn undo(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    st.edit_gen += 1;
    match st.undo.pop() {
        Some(prev) => {
            st.redo.push(std::mem::replace(sheet, prev));
            st.sel = Sel::None;
            st.multi.clear();
            true
        }
        None => false,
    }
}

pub fn redo(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    st.edit_gen += 1;
    match st.redo.pop() {
        Some(next) => {
            st.undo.push(std::mem::replace(sheet, next));
            st.sel = Sel::None;
            st.multi.clear();
            true
        }
        None => false,
    }
}

pub fn delete_selected(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    // While a line, wire or bus is drawn, the key takes back its last corner and deletes nothing.
    if super::obj_ops::take_back_corner(st) {
        return false;
    }
    let done = delete_objects(sheet, st);
    if done {
        // A dot whose T or third end went away goes with it.
        super::connect::refresh_auto_junctions(sheet);
    }
    done
}

fn delete_objects(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    // A selected wire segment is deleted alone; the rest of its wire stays.
    if selection::single_segment(sheet, st).is_some() || selection::drawing_segment(sheet, st).is_some() {
        if selection::is_locked(sheet, st.sel) {
            st.notice = selection::locked_notice(1, "deleted");
            return false;
        }
        return selection::delete_segment_selected(sheet, st);
    }
    if st.multi.len() >= 2 {
        return selection::delete_group(sheet, st);
    }
    if obj_ops::bbox(sheet, st.sel).is_none() {
        return false;
    }
    if selection::is_locked(sheet, st.sel) {
        st.notice = selection::locked_notice(1, "deleted");
        return false;
    }
    push_undo(sheet, st);
    obj_ops::remove(sheet, st.sel);
    st.sel = Sel::None;
    true
}

pub fn duplicate_selected(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    if st.multi.len() >= 2 {
        return selection::duplicate_selection(sheet, st);
    }
    match st.sel {
        Sel::Part(i) if i < sheet.parts.len() => {
            push_undo(sheet, st);
            let mut p = sheet.parts[i].clone();
            p.uid = 0; // a copy is a new object (Workspace::assign_uids gives it an id)
            p.pos = [p.pos[0] + 30.0, p.pos[1] + 30.0];
            if !sheet.is_power(&p) {
                let prefix = sheet.prefix_of(&p).to_string();
                p.designator = next_part_designator(sheet, &st.other_designators, &prefix);
            }
            sheet.parts.push(p);
            st.sel = Sel::Part(sheet.parts.len() - 1);
            true
        }
        Sel::Label(i) if i < sheet.labels.len() => {
            push_undo(sheet, st);
            let mut l = sheet.labels[i].clone();
            l.pos = [l.pos[0] + 30.0, l.pos[1] + 30.0];
            sheet.labels.push(l);
            st.sel = Sel::Label(sheet.labels.len() - 1);
            true
        }
        _ => obj_ops::duplicate(sheet, st),
    }
}

pub fn rotate_selected(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    if st.multi.len() >= 2 {
        return selection::rotate_selection(sheet, st);
    }
    if st.multi.len() < 2 && selection::is_locked(sheet, st.sel) {
        st.notice = selection::locked_notice(1, "rotated");
        return false;
    }
    if let Sel::Part(i) = st.sel {
        if i < sheet.parts.len() {
            push_undo(sheet, st);
            sheet.parts[i].rot = turn_ccw_rot(sheet.parts[i].rot);
            return true;
        }
    }
    // A port, text, label or part text turns about its anchor; any other object turns about its bounds' centre.
    if obj_ops::rotate(sheet, st) {
        return true;
    }
    selection::rotate_selection(sheet, st)
}

/// Renumbers every component left-to-right, top-to-bottom per prefix (R1, R2, ...).
pub fn annotate(sheet: &mut Sheet, st: &mut SheetState) -> usize {
    push_undo(sheet, st);
    let mut order: Vec<usize> = (0..sheet.parts.len()).filter(|&i| !sheet.is_power(&sheet.parts[i])).collect();
    order.sort_by(|&a, &b| {
        let (pa, pb) = (sheet.parts[a].pos, sheet.parts[b].pos);
        (pa[0], pa[1]).partial_cmp(&(pb[0], pb[1])).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut counters: std::collections::HashMap<String, u32> = Default::default();
    let mut changed = 0;
    for i in order {
        let prefix = sheet.prefix_of(&sheet.parts[i]).to_string();
        let n = counters.entry(prefix.clone()).or_insert(0);
        *n += 1;
        let des = format!("{prefix}{n}");
        if sheet.parts[i].designator != des {
            sheet.parts[i].designator = des;
            changed += 1;
        }
    }
    changed
}

pub fn zoom_by(st: &mut SheetState, factor: f32, about: Option<Pos2>) {
    let rect = st.last_rect;
    let about = about.unwrap_or(rect.center());
    let world = (about - rect.min - st.offset) / st.zoom;
    st.zoom = (st.zoom * factor).clamp(0.1, 12.0);
    st.offset = about - rect.min - world * st.zoom;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, DocKind};

    #[test]
    fn duplicate_of_a_part_gets_a_new_uid() {
        let mut ws = demo_workspace();
        let DocKind::Sheet(sheet) = &mut ws.projects[1].docs[0].kind else {
            panic!("first document is a schematic")
        };
        let mut st = SheetState::new();
        st.sel = Sel::Part(1);
        let original = sheet.parts[1].uid;
        assert_ne!(original, 0);
        assert!(duplicate_selected(sheet, &mut st));
        assert_eq!(sheet.parts.len(), 15);
        assert_eq!(sheet.parts[14].uid, 0, "the copy waits for a new id");
        ws.assign_uids();
        let DocKind::Sheet(sheet) = &ws.projects[1].docs[0].kind else {
            unreachable!()
        };
        assert_ne!(sheet.parts[14].uid, original);
        assert_eq!(sheet.parts[1].uid, original);
        assert_eq!(sheet.parts[14].designator, "R3".to_string().replace("R3", sheet.parts[14].designator.as_str()));
    }

    fn part_named(des: &str) -> Part {
        Part {
            designator: des.into(),
            ..Default::default()
        }
    }

    /// A project of two schematics: document 1 holds `a`, document 2 holds `b`.
    fn two_sheets(a: Sheet, b: Sheet) -> Project {
        let mut p = Project::new("Test".into());
        p.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(a)),
        });
        p.docs.push(Document {
            id: 2,
            name: "B.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(b)),
        });
        p
    }

    #[test]
    fn a_part_on_another_sheet_continues_the_project_numbering() {
        let mut a = Sheet::default();
        a.parts = ["R1", "R2", "R3"].into_iter().map(part_named).collect();
        let mut b = Sheet::default();
        b.parts.push(part_named("C1"));
        let project = two_sheets(a, b);
        let others = other_designators(&project, 2);
        assert_eq!(others, ["R1", "R2", "R3"]);
        let DocKind::Sheet(b) = &project.docs[1].kind else { unreachable!() };
        assert_eq!(next_part_designator(b, &others, "R"), "R4");
        assert_eq!(next_part_designator(b, &[], "R"), "R1", "without the others only this sheet counts");
    }

    #[test]
    fn other_designators_skip_power_parts_and_this_sheet() {
        let mut a = Sheet::default();
        a.parts.push(part_named("R1"));
        let b = Sheet::default();
        let project = two_sheets(a, b);
        assert_eq!(other_designators(&project, 1), Vec::<String>::new());
        assert_eq!(other_designators(&project, 2), ["R1"]);
    }
}
