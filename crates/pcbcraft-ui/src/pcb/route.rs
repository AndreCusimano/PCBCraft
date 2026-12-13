//! Routing support: hit-testing, snapping hotspots, route corners and unrouting.

use super::edit::push_undo;
use super::geom::{fp_bbox, fx, text_rect, vec_mm};
use super::props_board;
use super::{PcbSel, PcbState};
use crate::board::spatial::{BoardIndex, Obj};
use crate::model::*;
use crate::sheet::{p2, seg_dist};
use crate::units::pt_mm;
use eframe::egui::Pos2;

/// Which copper Route > Un-Route removes around the selected object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unroute {
    /// The net of the selected track or via.
    Net,
    /// The copper of the selected footprint's pads.
    Component,
    /// The track chain under the selected track.
    Connection,
}

pub fn unroute_all(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if pcb.tracks.is_empty() && pcb.vias.is_empty() {
        return false;
    }
    push_undo(pcb, st);
    crate::board::edit_tracks::unroute_all(pcb);
    st.sel = PcbSel::None;
    true
}

/// Un-Route Net / Component / Connection for the selection. Returns true when something was removed.
pub fn unroute_selection(pcb: &mut Pcb, st: &mut PcbState, what: Unroute) -> bool {
    use crate::board::edit_tracks as et;
    let before = pcb.clone();
    // A segment stands for its track here: un-route works on the net or the connection of the track.
    let sel = match st.sel {
        PcbSel::TrackSeg(t, _) => PcbSel::Track(t),
        s => s,
    };
    let removed = match (what, sel) {
        (Unroute::Net, PcbSel::Track(i)) => pcb.tracks.get(i).map(|t| t.net).map(|n| et::unroute_net(pcb, n)),
        (Unroute::Net, PcbSel::Via(i)) => pcb.vias.get(i).map(|v| v.net).map(|n| et::unroute_net(pcb, n)),
        (Unroute::Component, PcbSel::Fp(i)) => pcb.footprints.get(i).map(|f| f.designator.clone()).map(|d| et::unroute_component(pcb, &d)),
        (Unroute::Connection, PcbSel::Track(i)) => pcb
            .tracks
            .get(i)
            .and_then(|t| t.points.first().copied())
            .map(|at| et::unroute_connection(pcb, at)),
        _ => None,
    };
    if removed.unwrap_or(0) == 0 {
        *pcb = before;
        return false;
    }
    push_undo(&before, st);
    st.sel = PcbSel::None;
    true
}

pub(super) fn hotspot(pcb: &Pcb, w: Pos2) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    let mut consider = |p: Pos2, r: f32| {
        let d = p.distance(w);
        if d <= r && best.is_none_or(|b| d < b.0) {
            best = Some((d, p));
        }
    };
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            consider(fx(f, vec_mm(pad.pos)), vec_mm(pad.size).max_elem() * 0.6);
        }
    }
    for v in &pcb.vias {
        consider(p2(pt_mm(v.pos)), v.dia.mm());
    }
    best.map(|b| b.1)
}

/// True when `w` is in a non-plated hole of footprint `f`. A hole may lie outside the courtyard, so
/// the holes select their footprint on their own.
fn npth_at(pcb: &Pcb, f: &Footprint, w: Pos2, tol: f32) -> bool {
    pcb.def_of(f)
        .is_some_and(|d| d.npth.iter().any(|(c, dia)| fx(f, vec_mm(*c)).distance(w) <= dia.mm() / 2.0 + tol))
}

/// The object under `w` (board mm, within `tol`), found through the hit-test index `idx`
/// (`board::spatial::hit_entries` of the same board). Only the objects whose boxes may hold `w` are
/// tested, in the order `hit_scan` walks them, so the answer is the same.
#[cfg(test)]
pub(crate) fn hit_with(pcb: &Pcb, idx: &BoardIndex, w: Pos2, tol: f32, view3d: bool, flip: bool) -> PcbSel {
    hit_filtered(pcb, idx, w, tol, view3d, flip, &[true; 13])
}

/// `hit_with` with the selection filter applied: a kind whose chip is off is skipped, so the
/// pick falls through to the next object below that is on. A pad is picked through its footprint
/// when the Pads chip is on, even with Components off.
#[cfg(test)]
pub(crate) fn hit_filtered(pcb: &Pcb, idx: &BoardIndex, w: Pos2, tol: f32, view3d: bool, flip: bool, filter: &[bool; 13]) -> PcbSel {
    hits_at(pcb, idx, w, tol, view3d, flip, filter).first().copied().unwrap_or(PcbSel::None)
}

/// Every object under `w` that the filter shows, in pick order: the first is what a click picks
/// (`hit_filtered`), and each further click at the same spot picks the next one (`PickCycle`).
/// Holes, vias, texts, designators, footprints, tracks, then the copper, pours and graphics.
/// Each object comes once; a footprint counts once whether the pointer is on its body or a pad.
pub(crate) fn hits_at(pcb: &Pcb, idx: &BoardIndex, w: Pos2, tol: f32, view3d: bool, flip: bool, filter: &[bool; 13]) -> Vec<PcbSel> {
    let on = |s: PcbSel| props_board::filter_allows(filter, s);
    let mut out: Vec<PcbSel> = vec![];
    // Holes are few and not in the index: they are tested first, as they lie over every layer.
    if !view3d {
        out.extend(super::obj_hole::hits(pcb, w, tol).into_iter().map(PcbSel::Hole).filter(|s| on(*s)));
    }
    // Reach of the query: the tolerance, plus the 0.1 mm the boxes are always wider than the objects.
    let near = idx.near([w.x as f64 * 1e6, w.y as f64 * 1e6], (tol as f64 + 0.1) * 1e6);
    let (mut vias, mut texts, mut fps, mut segs) = (vec![], vec![], vec![], vec![]);
    for e in near {
        match e.obj {
            Obj::Item(BoardItem::Via(i)) => vias.push(i),
            Obj::Item(BoardItem::Text(i)) => texts.push(i),
            Obj::Footprint(i) => fps.push(i),
            Obj::Item(BoardItem::TrackSeg { track, seg }) => segs.push((track, seg)),
            _ => {}
        }
    }
    // Last object first, as the scan walks them.
    for list in [&mut vias, &mut texts, &mut fps] {
        list.sort_unstable_by(|a, b| b.cmp(a));
        list.dedup();
    }
    segs.sort_unstable_by(|a, b| b.cmp(a));
    segs.dedup();
    for &i in &vias {
        let v = &pcb.vias[i];
        if p2(pt_mm(v.pos)).distance(w) <= v.dia.mm() / 2.0 + tol && on(PcbSel::Via(i)) {
            out.push(PcbSel::Via(i));
        }
    }
    for &i in &texts {
        if text_rect(&pcb.texts[i]).expand(tol).contains(w) && on(PcbSel::Text(i)) {
            out.push(PcbSel::Text(i));
        }
    }
    out.extend(
        super::text_style::designator_hits(pcb, w, tol, view3d, flip)
            .into_iter()
            .map(PcbSel::FpDesignator)
            .filter(|s| on(*s)),
    );
    // The pads come before the component boxes: a pad is the object picked over its own footprint.
    if filter[5] {
        for (i, f) in pcb.footprints.iter().enumerate().rev() {
            if view3d && f.bottom != flip {
                continue;
            }
            out.extend(pad_hits(pcb, f, w, tol).into_iter().map(|k| PcbSel::Pad(i, k)).filter(|s| on(*s)));
        }
    }
    for &i in &fps {
        let f = &pcb.footprints[i];
        if view3d && f.bottom != flip {
            continue;
        }
        let under = fp_bbox(pcb, f).expand(tol).contains(w) || npth_at(pcb, f, w, tol);
        if under && on(PcbSel::Fp(i)) {
            out.push(PcbSel::Fp(i));
        }
    }
    if filter[3] {
        out.extend(track_picks(pcb, segs.iter().copied(), w, tol).into_iter().filter(|s| on(*s)));
    }
    out.extend(hit_copper_and_graphics(pcb, w, tol, view3d, filter));
    dedup(out)
}

/// The same object twice in a candidate list is listed once, at its first place.
fn dedup(v: Vec<PcbSel>) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = Vec::with_capacity(v.len());
    for s in v {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The pads of footprint `f` whose outline as drawn (`draw2d::pad_outline_mm`, turned by the pad and the
/// footprint, rounded corners included) holds `w` or passes within `tol` of it, last first.
fn pad_hits(pcb: &Pcb, f: &Footprint, w: Pos2, tol: f32) -> Vec<usize> {
    let Some(def) = pcb.def_of(f) else { return vec![] };
    def.pads
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, pad)| {
            let poly: Vec<Pos2> = super::draw2d::pad_outline_mm(pad).into_iter().map(|q| fx(f, q)).collect();
            let n = poly.len();
            super::poly::point_in_polygon(&poly, w) || (0..n).any(|i| seg_dist(w, poly[i], poly[(i + 1) % n]) <= tol)
        })
        .map(|(k, _)| k)
        .collect()
}

/// The arcs, fills, regions, pours and graphics under `w` (the objects `hits_at` leaves to their own modules),
/// in pick order. An object whose kind is off in `filter` is left out, so the ones below it stay.
fn hit_copper_and_graphics(pcb: &Pcb, w: Pos2, tol: f32, view3d: bool, filter: &[bool; 13]) -> Vec<PcbSel> {
    let on = |s: PcbSel| props_board::filter_allows(filter, s);
    // Lines and dimensions first: a pour covers the whole board, and a line on it must still be picked.
    let mut out: Vec<PcbSel> = if view3d { vec![] } else { super::obj_graphics::thin_hits(pcb, w, tol) };
    out.extend(super::obj_copper::hits(pcb, w, tol));
    // A cutout is picked before the pour it sits in.
    out.extend(super::obj_pour::cutout_hits(pcb, w));
    out.extend(super::obj_pour::hits(pcb, w));
    out.extend(super::obj_graphics::hits(pcb, w, tol, view3d));
    out.into_iter().filter(|s| on(*s)).collect()
}

/// The object under `w`, by walking every object (the reference for `hit_with`).
#[cfg(test)]
pub(crate) fn hit_scan(pcb: &Pcb, w: Pos2, tol: f32, view3d: bool, flip: bool) -> PcbSel {
    if !view3d {
        if let Some(i) = super::obj_hole::hits(pcb, w, tol).first() {
            return PcbSel::Hole(*i);
        }
    }
    for (i, v) in pcb.vias.iter().enumerate().rev() {
        if p2(pt_mm(v.pos)).distance(w) <= v.dia.mm() / 2.0 + tol {
            return PcbSel::Via(i);
        }
    }
    for (i, t) in pcb.texts.iter().enumerate().rev() {
        if text_rect(t).expand(tol).contains(w) {
            return PcbSel::Text(i);
        }
    }
    if let Some(i) = super::text_style::designator_hits(pcb, w, tol, view3d, flip).first() {
        return PcbSel::FpDesignator(*i);
    }
    for (i, f) in pcb.footprints.iter().enumerate().rev() {
        if view3d && f.bottom != flip {
            continue;
        }
        if let Some(&k) = pad_hits(pcb, f, w, tol).first() {
            return PcbSel::Pad(i, k);
        }
    }
    for (i, f) in pcb.footprints.iter().enumerate().rev() {
        if view3d && f.bottom != flip {
            continue;
        }
        if fp_bbox(pcb, f).expand(tol).contains(w) || npth_at(pcb, f, w, tol) {
            return PcbSel::Fp(i);
        }
    }
    let all = (0..pcb.tracks.len())
        .rev()
        .flat_map(|t| (0..pcb.tracks[t].points.len().saturating_sub(1)).rev().map(move |k| (t, k)));
    if let Some(s) = track_picks(pcb, all, w, tol).first().copied() {
        return s;
    }
    hit_copper_and_graphics(pcb, w, tol, view3d, &[true; 13])
        .first()
        .copied()
        .unwrap_or(PcbSel::None)
}

/// The track segments under `w` among `segs` ((track, segment) pairs, last first), one per track: the
/// nearest segment of each track within the half width plus `tol`. Nearest first; on a tie the first of
/// those in that order. A two-point track is a segment too: the whole track is taken with Tab.
fn track_picks(pcb: &Pcb, segs: impl Iterator<Item = (usize, usize)>, w: Pos2, tol: f32) -> Vec<PcbSel> {
    // (distance, track, segment): the nearest segment of each track.
    let mut best: Vec<(f32, usize, usize)> = vec![];
    for (i, k) in segs {
        let t = &pcb.tracks[i];
        let Some(&[a, b]) = t.points.get(k..k + 2).and_then(|s| <&[_; 2]>::try_from(s).ok()) else {
            continue;
        };
        let d = seg_dist(w, p2(pt_mm(a)), p2(pt_mm(b)));
        if d > t.width.mm() / 2.0 + tol {
            continue;
        }
        match best.iter_mut().find(|b| b.1 == i) {
            Some(b) if d < b.0 => *b = (d, i, k),
            Some(_) => {}
            None => best.push((d, i, k)),
        }
    }
    // Stable: a tie keeps the order of `segs`.
    best.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Always the segment: a whole track is taken with Tab (see `select_connected`).
    best.into_iter().map(|(_, i, k)| PcbSel::TrackSeg(i, k)).collect()
}

/// Ends the route in progress and commits it (see `route_tool::finish`).
pub(super) fn finish_route(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    super::route_tool::finish(pcb, st, changed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    #[test]
    fn non_plated_hole_outside_the_courtyard_selects_its_footprint() {
        let mut pcb = Pcb::default();
        // Courtyard 2 x 2 mm around the origin; a 3.2 mm mounting hole at (3, 0), outside it.
        let def = FootprintDef {
            layers: Default::default(),
            name: "MH".into(),
            prefix: "MH".into(),
            courtyard: [[Nm::from_mm(-1.0), Nm::from_mm(-1.0)], [Nm::from_mm(1.0), Nm::from_mm(1.0)]],
            npth: vec![([Nm::from_mm(3.0), Nm::ZERO], Nm::from_mm(3.2))],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("MH".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "MH".into(),
            designator: "H1".into(),
            comment: String::new(),
            pos: [Nm::ZERO, Nm::ZERO],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        let idx = BoardIndex::new(crate::board::spatial::hit_entries(&pcb));
        assert_eq!(hit_with(&pcb, &idx, Pos2::new(3.0, 0.5), 0.05, false, false), PcbSel::Fp(0), "inside the hole");
        assert_eq!(hit_with(&pcb, &idx, Pos2::new(3.0, 2.0), 0.05, false, false), PcbSel::None, "outside the hole");
        assert_eq!(
            hit_with(&pcb, &idx, Pos2::new(0.0, 0.0), 0.05, false, false),
            PcbSel::Fp(0),
            "the courtyard still selects it"
        );
    }

    fn mm_pt(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn hit_at(pcb: &Pcb, x: f32, y: f32) -> PcbSel {
        let idx = crate::board::spatial::BoardIndex::new(crate::board::spatial::hit_entries(pcb));
        hit_with(pcb, &idx, eframe::egui::pos2(x, y), 0.05, false, false)
    }

    #[test]
    fn a_click_on_a_track_picks_the_segment_under_the_pointer() {
        let mut pcb = Pcb::default();
        // Three segments: along x, up, then along x again.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm_pt(0.0, 0.0), mm_pt(10.0, 0.0), mm_pt(10.0, 10.0), mm_pt(20.0, 10.0)],
            net: NetId::NONE,
        });
        assert_eq!(hit_at(&pcb, 5.0, 0.0), PcbSel::TrackSeg(0, 0));
        assert_eq!(hit_at(&pcb, 10.0, 5.0), PcbSel::TrackSeg(0, 1));
        assert_eq!(hit_at(&pcb, 15.0, 10.0), PcbSel::TrackSeg(0, 2));
        assert_eq!(hit_at(&pcb, 50.0, 50.0), PcbSel::None);
        // A track of one segment is picked as that segment too; the whole track comes with Tab.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm_pt(0.0, 30.0), mm_pt(10.0, 30.0)],
            net: NetId::NONE,
        });
        assert_eq!(hit_at(&pcb, 5.0, 30.0), PcbSel::TrackSeg(1, 0));
    }

    #[test]
    fn a_line_lying_in_a_pour_is_the_object_picked() {
        let mut pcb = Pcb::default();
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![mm_pt(0.0, 0.0), mm_pt(50.0, 0.0), mm_pt(50.0, 50.0), mm_pt(0.0, 50.0)],
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::TopOverlay,
            a: mm_pt(5.0, 5.0),
            b: mm_pt(25.0, 5.0),
            width: Nm::from_mm(0.15),
        });
        assert_eq!(hit_at(&pcb, 15.0, 5.0), PcbSel::Line(0), "the line on the pour is picked, not the pour");
        assert_eq!(hit_at(&pcb, 15.0, 30.0), PcbSel::Pour(0), "the pour away from the line is picked");
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;
    use crate::units::Nm;

    fn mm(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A resistor at (2, 1) with a track running through it along y = 1, and a second track far away.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(2.0, 1.0),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(-4.0, 1.0), mm(8.0, 1.0)],
            net: NetId::NONE,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(20.0, 20.0), mm(24.0, 20.0)],
            net: NetId::NONE,
        });
        pcb
    }

    fn pick(pcb: &Pcb, filter: &[bool; 13], x: f32, y: f32) -> PcbSel {
        let idx = crate::board::spatial::BoardIndex::new(crate::board::spatial::hit_entries(pcb));
        hit_filtered(pcb, &idx, eframe::egui::pos2(x, y), 0.05, false, false, filter)
    }

    #[test]
    fn with_tracks_off_a_click_on_a_track_falls_through_to_the_footprint_below() {
        let pcb = board();
        let mut f = [true; 13];
        // Over the resistor and its track: the footprint is picked first, whatever the track filter.
        assert_eq!(pick(&pcb, &f, 2.0, 1.0), PcbSel::Fp(0));
        // On the track alone (outside the courtyard): the track is picked while Tracks is on.
        assert_eq!(pick(&pcb, &f, -2.5, 1.0), PcbSel::TrackSeg(0, 0));
        f[3] = false;
        assert_eq!(pick(&pcb, &f, -2.5, 1.0), PcbSel::None, "Tracks off: nothing under the pointer");
        assert_eq!(pick(&pcb, &f, 2.0, 1.0), PcbSel::Fp(0), "the footprint below still picks");
    }

    #[test]
    fn with_components_off_a_click_on_the_footprint_falls_through_to_the_track() {
        let pcb = board();
        let mut f = [true; 13];
        f[0] = false;
        // The track runs through the resistor: with Components off the track under the pointer is picked.
        assert_eq!(pick(&pcb, &f, 2.0, 1.0), PcbSel::TrackSeg(0, 0));
        f[3] = false;
        assert_eq!(pick(&pcb, &f, 2.0, 1.0), PcbSel::None);
    }

    #[test]
    fn the_unfiltered_pick_is_the_same_as_all_chips_on() {
        let pcb = board();
        let idx = crate::board::spatial::BoardIndex::new(crate::board::spatial::hit_entries(&pcb));
        for (x, y) in [(2.0, 1.0), (0.5, 1.0), (21.0, 20.0), (9.0, 9.0)] {
            let w = eframe::egui::pos2(x, y);
            assert_eq!(hit_with(&pcb, &idx, w, 0.05, false, false), pick(&pcb, &[true; 13], x, y));
        }
    }
}
