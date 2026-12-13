//! Bounding boxes of the sheet objects: the fit-to-page box and the object boxes of the picks.

use super::*;
use crate::sheet_geom::geom::*;
use emath::{vec2, Rect};

pub fn content_bbox(sheet: &Sheet) -> Option<Rect> {
    let mut r = Rect::NOTHING;
    for p in &sheet.parts {
        r = r.union(world_bbox(sheet, p));
    }
    for w in &sheet.wires {
        for q in &w.points {
            r.extend_with(p2(*q));
        }
    }
    for l in &sheet.labels {
        r = r.union(label_rect(l));
    }
    for b in super::obj_bounds::object_rects(sheet) {
        r = r.union(b);
    }
    if r.is_positive() {
        Some(r)
    } else {
        None
    }
}
/// Bounds of a selected object. None when the selection is empty or its index is out of range.
pub(crate) fn bbox(sheet: &Sheet, sel: Sel) -> Option<Rect> {
    Some(match sel {
        Sel::None => return None,
        Sel::Part(i) => world_bbox(sheet, sheet.parts.get(i)?),
        Sel::Label(i) => label_rect(sheet.labels.get(i)?),
        Sel::Wire(i) => Rect::from_points(&sheet.wires.get(i)?.points.iter().map(|q| p2(*q)).collect::<Vec<_>>()),
        Sel::Junction(i) => Rect::from_center_size(p2(sheet.junctions.get(i)?.pos), vec2(2.0, 2.0)),
        Sel::NoErc(i) => Rect::from_center_size(p2(sheet.no_ercs.get(i)?.pos), vec2(6.0, 6.0)),
        Sel::ParamSet(i) => obj_directive::param_set_bbox(sheet.param_sets.get(i)?),
        Sel::DiffPairMark(i) => obj_directive::diff_mark_bbox(sheet.diff_marks.get(i)?),
        Sel::Port(i) => {
            let p = sheet.ports.get(i)?;
            obj_point::port_bbox_at(p, super::port_io::connected_far(sheet, p))
        }
        Sel::OffSheet(i) => obj_point::off_sheet_bbox(sheet.off_sheets.get(i)?),
        Sel::Text(i) => obj_point::text_rect(sheet.texts.get(i)?),
        Sel::PartText(i, k) => part_text::text_rect(sheet, i, k)?,
        Sel::Bus(i) => obj_bus::bus_bbox(sheet.buses.get(i)?),
        Sel::BusEntry(i) => obj_bus::entry_bbox(sheet.bus_entries.get(i)?),
        Sel::SheetSymbol(i) => obj_sheet::sym_rect(sheet.sheet_symbols.get(i)?),
        Sel::SheetEntry(s, e) => {
            let sy = sheet.sheet_symbols.get(s)?;
            obj_sheet::entry_bbox(sy, sy.entries.get(e)?, sheet.grid)
        }
        Sel::Note(i) => obj_graphic::note_rect(sheet.notes.get(i)?),
        Sel::Drawing(i) => obj_graphic::drawing_bbox(sheet.drawings.get(i)?),
    })
}

/// Bounds of every object on the sheet, for fitting the view to the content.
pub(crate) fn object_rects(sheet: &Sheet) -> Vec<Rect> {
    let mut out: Vec<Rect> = vec![];
    out.extend((0..sheet.junctions.len()).filter_map(|i| bbox(sheet, Sel::Junction(i))));
    out.extend((0..sheet.no_ercs.len()).filter_map(|i| bbox(sheet, Sel::NoErc(i))));
    out.extend((0..sheet.param_sets.len()).filter_map(|i| bbox(sheet, Sel::ParamSet(i))));
    out.extend((0..sheet.diff_marks.len()).filter_map(|i| bbox(sheet, Sel::DiffPairMark(i))));
    out.extend((0..sheet.ports.len()).filter_map(|i| bbox(sheet, Sel::Port(i))));
    out.extend((0..sheet.off_sheets.len()).filter_map(|i| bbox(sheet, Sel::OffSheet(i))));
    out.extend((0..sheet.texts.len()).filter_map(|i| bbox(sheet, Sel::Text(i))));
    out.extend((0..sheet.buses.len()).filter_map(|i| bbox(sheet, Sel::Bus(i))));
    out.extend((0..sheet.bus_entries.len()).filter_map(|i| bbox(sheet, Sel::BusEntry(i))));
    out.extend((0..sheet.sheet_symbols.len()).filter_map(|i| bbox(sheet, Sel::SheetSymbol(i))));
    out.extend((0..sheet.notes.len()).filter_map(|i| bbox(sheet, Sel::Note(i))));
    out.extend((0..sheet.drawings.len()).filter_map(|i| bbox(sheet, Sel::Drawing(i))));
    out
}
