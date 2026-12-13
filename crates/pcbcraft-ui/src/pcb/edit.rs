//! Board editing: undo and redo, delete, duplicate, rotate, zoom and the measure report.

use super::geom::{fp_bbox, selection_bbox};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::sheet::{fit_rect, next_designator, p2};
use crate::units::{pt_mm, Nm};
use eframe::egui::{pos2, Pos2};

// ---------------------------------------------------------------- editing helpers

pub fn push_undo(pcb: &Pcb, st: &mut PcbState) {
    push_undo_snapshot(pcb.clone(), st);
}

/// Records `snap` (the board before a change) as one undo step, as `push_undo` does for the current board.
pub fn push_undo_snapshot(snap: Pcb, st: &mut PcbState) {
    st.undo.push(snap);
    if st.undo.len() > 200 {
        st.undo.remove(0);
    }
    st.redo.clear();
}

pub fn undo(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    match st.undo.pop() {
        Some(prev) => {
            st.redo.push(std::mem::replace(pcb, prev));
            st.sel = PcbSel::None;
            true
        }
        None => false,
    }
}

pub fn redo(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    match st.redo.pop() {
        Some(next) => {
            st.undo.push(std::mem::replace(pcb, next));
            st.sel = PcbSel::None;
            true
        }
        None => false,
    }
}

pub fn delete_selected(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    // While a line is drawn, Backspace (or Delete) takes back its last corner and deletes nothing.
    if st.tool == super::PcbTool::Line && st.route.pop().is_some() {
        return false;
    }
    // A vertex picked on a polygon handle is removed alone (see `poly_edit::delete_vertex`).
    if let Some(changed) = super::poly_edit::delete_vertex(pcb, st) {
        return changed;
    }
    // A pad is not deleted: it belongs to its footprint definition (the status line says how to remove the part).
    if super::selection::selected(st).len() <= 1 && matches!(st.sel, PcbSel::Pad(..)) {
        st.notice = Some(super::selection::PAD_DELETE_NOTICE.into());
        return false;
    }
    // A locked object is not deleted (the Properties flag still is changed).
    if super::selection::is_locked(pcb, st.sel) {
        st.notice = super::selection::locked_skipped_notice(1);
        return false;
    }
    // A track segment goes through the list path too: it cuts the track (see `selection::delete_objects`).
    if super::selection::selected(st).len() > 1 || matches!(st.sel, PcbSel::TrackSeg(..)) {
        return super::selection::delete_selection(pcb, st);
    }
    let ok = match st.sel {
        PcbSel::Fp(i) => i < pcb.footprints.len(),
        PcbSel::Track(i) => i < pcb.tracks.len(),
        PcbSel::TrackSeg(..) => false,
        PcbSel::Via(i) => i < pcb.vias.len(),
        PcbSel::Text(i) => i < pcb.texts.len(),
        PcbSel::Arc(i) => i < pcb.arcs.len(),
        PcbSel::Fill(i) => i < pcb.fills.len(),
        PcbSel::Region(i) => i < pcb.regions.len(),
        PcbSel::Line(i) => i < pcb.lines.len(),
        PcbSel::KeepOut(i) => i < pcb.keepouts.len(),
        PcbSel::Dimension(i) => i < pcb.dimensions.len(),
        PcbSel::Room(i) => i < pcb.rooms.len(),
        PcbSel::Pour(i) => i < pcb.pours.len(),
        PcbSel::Hole(i) => i < pcb.holes.len(),
        PcbSel::PourCutout(i) => i < pcb.pour_cutouts.len(),
        PcbSel::Note(i) => i < pcb.notes.len(),
        PcbSel::Graphic(i) => i < pcb.graphics.len(),
        PcbSel::StitchArea(i) => i < pcb.stitch_areas.len() && !pcb.stitch_areas[i].locked,
        PcbSel::FpDesignator(_) | PcbSel::Pad(..) | PcbSel::None => false,
    };
    if !ok {
        return false;
    }
    push_undo(pcb, st);
    match st.sel {
        PcbSel::Pad(..) => {}
        PcbSel::Fp(i) => {
            pcb.footprints.remove(i);
        }
        PcbSel::Track(i) => {
            pcb.tracks.remove(i);
        }
        PcbSel::TrackSeg(..) => {}
        PcbSel::Via(i) => {
            pcb.vias.remove(i);
        }
        PcbSel::Text(i) => {
            pcb.texts.remove(i);
        }
        PcbSel::Arc(i) => {
            pcb.arcs.remove(i);
        }
        PcbSel::Fill(i) => {
            pcb.fills.remove(i);
        }
        PcbSel::Region(i) => {
            pcb.regions.remove(i);
        }
        PcbSel::Line(i) => {
            pcb.lines.remove(i);
        }
        PcbSel::KeepOut(i) => {
            pcb.keepouts.remove(i);
        }
        PcbSel::Dimension(i) => {
            pcb.dimensions.remove(i);
        }
        PcbSel::Room(i) => {
            pcb.rooms.remove(i);
        }
        PcbSel::Pour(i) => {
            pcb.pours.remove(i);
            crate::board::pour::fill_all(pcb);
        }
        PcbSel::Hole(i) => {
            pcb.holes.remove(i);
        }
        PcbSel::PourCutout(i) => {
            pcb.pour_cutouts.remove(i);
            crate::board::pour::fill_all(pcb);
        }
        PcbSel::Note(i) => {
            pcb.notes.remove(i);
        }
        PcbSel::Graphic(i) => {
            pcb.graphics.remove(i);
        }
        PcbSel::StitchArea(i) => {
            crate::board::stitching::remove_area(pcb, i);
        }
        PcbSel::FpDesignator(_) | PcbSel::None => {}
    }
    st.sel = PcbSel::None;
    true
}

pub fn duplicate_selected(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let sels = super::selection::selected(st);
    if sels.len() > 1 {
        // A copy of the group, 5 mm right and down.
        let items = super::selection::copy_objects(pcb, &sels);
        let Some(bb) = super::selection::selection_bbox(pcb, &sels) else {
            return false;
        };
        return super::selection::paste_objects(pcb, st, &items, Some(bb.center() + eframe::egui::vec2(5.0, 5.0)));
    }
    if let PcbSel::Fp(i) = st.sel {
        if i < pcb.footprints.len() {
            push_undo(pcb, st);
            let mut f = pcb.footprints[i].clone();
            f.uid = 0; // a copy is a new object (Workspace::assign_uids gives it an id)
            f.pos = [f.pos[0] + Nm::from_mm(5.0), f.pos[1] + Nm::from_mm(5.0)];
            let prefix = pcb.def_of(&f).map_or("", |d| d.prefix.as_str());
            f.designator = next_designator(pcb.footprints.iter().map(|f| f.designator.as_str()), prefix);
            pcb.footprints.push(f);
            st.sel = PcbSel::Fp(pcb.footprints.len() - 1);
            return true;
        }
    }
    false
}

pub fn rotate_selected(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let sels = super::selection::selected(st);
    if let Some(n) = super::selection::locked_notice(&super::selection::locked_designators(pcb, &sels)) {
        st.notice = Some(n);
    }
    if sels.len() > 1 {
        return super::selection::rotate_selection(pcb, st);
    }
    // A selected pad turns its component in place.
    if let PcbSel::Fp(i) | PcbSel::Pad(i, _) = st.sel {
        if i < pcb.footprints.len() && !pcb.footprints[i].locked {
            push_undo(pcb, st);
            let f = &mut pcb.footprints[i];
            f.rot_deg = (f.rot_deg + super::space_turn_deg(st.flip)).rem_euclid(360.0);
            return true;
        }
    }
    // A selected string turns a quarter turn counter-clockwise on the screen about its anchor.
    if let PcbSel::Text(i) = st.sel {
        if i < pcb.texts.len() {
            push_undo(pcb, st);
            let t = &mut pcb.texts[i];
            t.rot_deg = (t.rot_deg + super::space_turn_deg(st.flip)).rem_euclid(360.0);
            return true;
        }
    }
    // A selected designator (also while it is dragged) turns a quarter turn counter-clockwise on the screen.
    if let PcbSel::FpDesignator(i) = st.sel {
        if i < pcb.footprints.len() && !pcb.footprints[i].locked {
            push_undo(pcb, st);
            let f = &mut pcb.footprints[i];
            f.designator_rot = (f.designator_rot + super::space_turn_deg(st.flip)).rem_euclid(360.0);
            return true;
        }
    }
    // Any other object (track, via, arc, fill, region, hole, graphic, note, ...) turns about the centre of its bounds,
    // as a group of one.
    // The status line keeps the name of a locked object that was refused above.
    let notice = st.notice.clone();
    let turned = super::selection::rotate_selection(pcb, st);
    if notice.is_some() {
        st.notice = notice;
    }
    turned
}

pub fn zoom_by(st: &mut PcbState, factor: f32, about: Option<Pos2>) {
    let rect = st.last_rect;
    let about = about.unwrap_or(rect.center());
    let world = (about - rect.min - st.offset) / st.zoom;
    st.zoom = (st.zoom * factor).clamp(0.5, 200.0);
    st.offset = about - rect.min - world * st.zoom;
}

/// Centres the view on a world point (board millimetres).
pub fn center_on(st: &mut PcbState, pcb: &Pcb, w: Pos2) {
    let w = if st.flip { pos2(pcb.flip_axis().mm() - w.x, w.y) } else { w };
    st.offset = (st.last_rect.center() - st.last_rect.min) - w.to_vec2() * st.zoom;
}

pub fn zoom_selected(pcb: &Pcb, st: &mut PcbState) -> bool {
    let Some(mut bb) = selection_bbox(pcb, st) else { return false };
    if st.flip {
        bb = super::geom::flip_rect(pcb, bb);
    }
    let r = st.last_rect;
    fit_rect(&mut st.offset, &mut st.zoom, r, bb, 4.0);
    true
}

/// Report line for Reports > Measure Selected Objects.
pub fn measure_selected(pcb: &Pcb, st: &PcbState) -> Option<String> {
    if let Some(s) = super::obj_copper::measure(pcb, st.sel) {
        return Some(s);
    }
    match st.sel {
        PcbSel::Track(i) if i < pcb.tracks.len() => {
            let t = &pcb.tracks[i];
            let len: f32 = t.points.windows(2).map(|s| p2(pt_mm(s[0])).distance(p2(pt_mm(s[1])))).sum();
            Some(format!(
                "Track on {}: length {}, width {}",
                t.layer.name(),
                crate::units::len_label(len as f64, true),
                crate::units::len_label(t.width.mm64(), true)
            ))
        }
        PcbSel::Fp(i) if i < pcb.footprints.len() => {
            let b = fp_bbox(pcb, &pcb.footprints[i]);
            Some(format!(
                "{}: {} x {}",
                pcb.footprints[i].designator,
                crate::units::len_label(b.width() as f64, true),
                crate::units::len_label(b.height() as f64, true)
            ))
        }
        PcbSel::Via(i) if i < pcb.vias.len() => Some(format!(
            "Via: diameter {}, hole {}",
            crate::units::len_label(pcb.vias[i].dia.mm64(), true),
            crate::units::len_label(pcb.vias[i].hole.mm64(), true)
        )),
        PcbSel::Text(i) if i < pcb.texts.len() => Some(format!(
            "String \"{}\": height {}",
            pcb.texts[i].text,
            crate::units::len_label(pcb.texts[i].height.mm64(), true)
        )),
        _ => super::obj_graphics::measure(pcb, st.sel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, DocKind};

    #[test]
    fn duplicate_of_a_footprint_gets_a_new_uid() {
        let mut ws = demo_workspace();
        let DocKind::Pcb(pcb) = &mut ws.projects[1].docs[1].kind else {
            panic!("second document is a board")
        };
        let mut st = PcbState::new();
        st.sel = PcbSel::Fp(0);
        let original = pcb.footprints[0].uid;
        assert_ne!(original, 0);
        assert!(duplicate_selected(pcb, &mut st));
        assert_eq!(pcb.footprints.last().unwrap().uid, 0, "the copy waits for a new id");
        ws.assign_uids();
        let DocKind::Pcb(pcb) = &ws.projects[1].docs[1].kind else { unreachable!() };
        let copy = pcb.footprints.last().unwrap().uid;
        assert_ne!(copy, 0);
        assert_ne!(copy, original);
        assert_eq!(pcb.footprints[0].uid, original);
    }
}
