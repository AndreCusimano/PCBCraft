//! The editor side of `pcb_geom/geom.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::{PcbSel, PcbState};
use crate::model::*;
pub(crate) use crate::pcb_geom::geom::*;
use crate::sheet::p2;
use crate::units::pt_mm;
use eframe::egui::{vec2, Rect};

/// Bounding box of the current selection, in board millimetres.
pub fn selection_bbox(pcb: &Pcb, st: &PcbState) -> Option<Rect> {
    if let Some(b) = super::obj_copper::bbox(pcb, st.sel) {
        return Some(b);
    }
    match st.sel {
        PcbSel::Fp(i) if i < pcb.footprints.len() => Some(fp_bbox(pcb, &pcb.footprints[i])),
        PcbSel::Track(i) if i < pcb.tracks.len() => Some(Rect::from_points(&pcb.tracks[i].points.iter().map(|q| p2(pt_mm(*q))).collect::<Vec<_>>())),
        PcbSel::TrackSeg(..) => super::selection::object_bbox(pcb, st.sel),
        PcbSel::Via(i) if i < pcb.vias.len() => Some(Rect::from_center_size(
            p2(pt_mm(pcb.vias[i].pos)),
            vec2(pcb.vias[i].dia.mm(), pcb.vias[i].dia.mm()),
        )),
        PcbSel::Text(i) if i < pcb.texts.len() => Some(text_rect(&pcb.texts[i])),
        PcbSel::FpDesignator(i) => super::text_style::designator_rect(pcb, i),
        PcbSel::Pour(_) => super::obj_pour::bbox(pcb, st.sel),
        PcbSel::PourCutout(_) => super::obj_pour::cutout_bbox(pcb, st.sel),
        PcbSel::Hole(i) => super::obj_hole::bbox(pcb, i),
        _ => super::obj_graphics::bbox(pcb, st.sel),
    }
}
