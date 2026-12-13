//! Which object a pick at a point gives: the hit-test of every sheet object under the cursor (the click cycle).

use super::geom::{label_rect, p2, seg_dist, world_bbox, F_LABEL, F_PARAM, F_TEXT, F_WIRE};
use super::part_text::{self, PartTextKind};
use crate::model::*;
use crate::sheet_geom::Sel;
use emath::Pos2;

/// The object under `w` (the first of `hits`); `Sel::None` on empty sheet.
#[cfg(test)]
pub(crate) fn hit(sheet: &Sheet, w: Pos2, tol: f32, filter: &[bool; 12]) -> Sel {
    hits(sheet, w, tol, filter).first().copied().unwrap_or(Sel::None)
}

/// Every object under `w` that the filter shows, in pick order: the first is what a click picks, and
/// each further click at the same spot picks the next one (see `selection::pick_in_cycle`).
/// Designators and comments are their own objects; they answer to the Texts and the Parameters chips.
pub(crate) fn hits(sheet: &Sheet, w: Pos2, tol: f32, filter: &[bool; 12]) -> Vec<Sel> {
    let mut out = vec![];
    if filter[F_LABEL] {
        out.extend(
            (0..sheet.labels.len())
                .rev()
                .filter(|&i| label_rect(&sheet.labels[i]).expand(tol * 0.5).contains(w))
                .map(Sel::Label),
        );
    }
    if filter[F_PARAM] || filter[F_TEXT] {
        for i in (0..sheet.parts.len()).rev() {
            for kind in [PartTextKind::Comment, PartTextKind::Designator] {
                if part_text::text_rect(sheet, i, kind).is_some_and(|r| r.expand(tol * 0.5).contains(w)) {
                    out.push(Sel::PartText(i, kind));
                }
            }
        }
    }
    for (i, p) in sheet.parts.iter().enumerate().rev() {
        let allowed = filter[super::obj_kind::SheetKind::of_part(sheet, p).idx()];
        if allowed && world_bbox(sheet, p).expand(tol * 0.5).contains(w) {
            out.push(Sel::Part(i));
        }
    }
    out.extend(super::obj_ops::hits_front(sheet, w, tol, filter));
    if filter[F_WIRE] {
        for (i, wire) in sheet.wires.iter().enumerate().rev() {
            if wire.points.windows(2).any(|s| seg_dist(w, p2(s[0]), p2(s[1])) <= tol) {
                out.push(Sel::Wire(i));
            }
        }
    }
    out.extend(super::obj_ops::hits_back(sheet, w, tol, filter));
    out
}
