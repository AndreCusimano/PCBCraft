//! Tab selection of connected copper and graphic lines (PCB 2D).
//!
//! With a track (or copper arc) selected, each Tab press grows the selection by one stage:
//! 1. the copper chained end-to-end to it on the same layer (stops at vias and pads);
//! 2. also the vias it touches and, through them, the copper on other layers (stops at pads);
//! 3. also the footprints whose pads touch that copper.
//!
//! With pads selected, Tab selects their components (a pad belongs to its footprint).
//!
//! With a graphic line (or non-copper arc) selected, Tab selects the lines and arcs chained
//! end-to-end on the same layer; further presses add nothing.
//!
//! Connection rules: copper touches are the overlaps `board::connectivity::contacts` reports;
//! two tracks, arcs or a track and a via join only when they carry the same net. Line and arc
//! ends join when they lie within `JOIN_NM` of each other on the same layer.

use super::selection;
use super::{PcbSel, PcbState, PcbTool};
use crate::board::connectivity::contacts;
use crate::model::{BoardArc, BoardItem, Layer, Pcb};
use crate::units::{Nm, Pt};
use std::collections::{HashMap, HashSet, VecDeque};

/// Tab presses that grow the selection; later presses add nothing.
pub const MAX_STAGE: u8 = 3;

/// Two line or arc ends join when both coordinates differ by at most this (0.01 mm).
const JOIN_NM: i64 = 10_000;

/// True when `s` is a track or a copper arc: the seeds of stages 1 to 3.
fn is_copper_seed(pcb: &Pcb, s: PcbSel) -> bool {
    match s {
        PcbSel::Track(i) => i < pcb.tracks.len(),
        PcbSel::TrackSeg(..) => selection::exists(pcb, s),
        PcbSel::Arc(i) => pcb.arcs.get(i).is_some_and(|a| a.layer.is_copper()),
        _ => false,
    }
}

/// True when `s` is a graphic line or a non-copper arc: the seeds of the line chain.
fn is_line_seed(pcb: &Pcb, s: PcbSel) -> bool {
    match s {
        PcbSel::Line(i) => i < pcb.lines.len(),
        PcbSel::Arc(i) => pcb.arcs.get(i).is_some_and(|a| !a.layer.is_copper()),
        _ => false,
    }
}

/// The point of arc `a` at `deg` (the arc's own angle convention, as the board draws it).
fn arc_point(a: &BoardArc, deg: f32) -> Pt {
    let (c, r) = ([a.center[0].mm64(), a.center[1].mm64()], a.radius.mm64());
    let t = (deg as f64).to_radians();
    [Nm::from_mm(c[0] + r * t.cos()), Nm::from_mm(c[1] + r * t.sin())]
}

/// Layer and both ends of a line or a non-copper arc.
fn line_ends(pcb: &Pcb, s: PcbSel) -> Option<(Layer, [Pt; 2])> {
    match s {
        PcbSel::Line(i) => pcb.lines.get(i).map(|l| (l.layer, [l.a, l.b])),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|a| (a.layer, [arc_point(a, a.start_deg), arc_point(a, a.end_deg)])),
        _ => None,
    }
}

fn near(p: Pt, q: Pt) -> bool {
    (p[0].0 - q[0].0).abs() <= JOIN_NM && (p[1].0 - q[1].0).abs() <= JOIN_NM
}

/// The line and arc chain of the seeds: every line or non-copper arc reachable through shared
/// ends on the same layer. Seeds come first.
fn line_chain(pcb: &Pcb, seeds: &[PcbSel]) -> Vec<PcbSel> {
    let mut all: Vec<PcbSel> = (0..pcb.lines.len()).map(PcbSel::Line).collect();
    all.extend((0..pcb.arcs.len()).filter(|&i| !pcb.arcs[i].layer.is_copper()).map(PcbSel::Arc));
    let ends: HashMap<PcbSel, (Layer, [Pt; 2])> = all.iter().filter_map(|s| line_ends(pcb, *s).map(|e| (*s, e))).collect();
    let mut seen: HashSet<PcbSel> = seeds.iter().copied().filter(|s| ends.contains_key(s)).collect();
    let mut order: Vec<PcbSel> = seeds.iter().copied().filter(|s| seen.contains(s)).collect();
    let mut queue: VecDeque<PcbSel> = order.iter().copied().collect();
    while let Some(cur) = queue.pop_front() {
        let (layer, [a, b]) = ends[&cur];
        for s in &all {
            if seen.contains(s) {
                continue;
            }
            let (l2, [c, d]) = ends[s];
            if l2 == layer && [a, b].iter().any(|p| [c, d].iter().any(|q| near(*p, *q))) {
                seen.insert(*s);
                order.push(*s);
                queue.push_back(*s);
            }
        }
    }
    order
}

/// The layer of a copper object (vias span every layer, so they have none).
fn copper_layer(pcb: &Pcb, s: PcbSel) -> Option<Layer> {
    match s {
        PcbSel::Track(i) => pcb.tracks.get(i).map(|t| t.layer),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|a| a.layer),
        _ => None,
    }
}

/// The net of a track, arc or via.
fn copper_net(pcb: &Pcb, s: PcbSel) -> Option<crate::model::NetId> {
    match s {
        PcbSel::Track(i) => pcb.tracks.get(i).map(|t| t.net),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|a| a.net),
        PcbSel::Via(i) => pcb.vias.get(i).map(|v| v.net),
        _ => None,
    }
}

/// Copper touches of the board: (copper edges, pad touches). A copper edge joins two tracks,
/// arcs or vias of one net; a pad touch pairs a footprint with the copper that reaches its pad.
struct CopperGraph {
    /// (a, b, touches a via) for every pair of copper objects that may join.
    edges: Vec<(PcbSel, PcbSel, bool)>,
    /// (footprint index, copper object touching one of its pads).
    pads: Vec<(usize, PcbSel)>,
}

fn copper_graph(pcb: &Pcb) -> CopperGraph {
    let (items, touch) = contacts(pcb);
    let copper = |it: &BoardItem| match *it {
        BoardItem::TrackSeg { track, .. } => Some(PcbSel::Track(track)),
        BoardItem::Via(v) => Some(PcbSel::Via(v)),
        BoardItem::Arc(a) => Some(PcbSel::Arc(a)),
        _ => None,
    };
    let mut g = CopperGraph { edges: vec![], pads: vec![] };
    for (a, b) in touch {
        let (ia, ib) = (&items[a], &items[b]);
        match (ia, ib) {
            (BoardItem::Pad { fp, .. }, other) | (other, BoardItem::Pad { fp, .. }) => {
                if let Some(c) = copper(other) {
                    g.pads.push((*fp, c));
                }
            }
            _ => {
                let (Some(x), Some(y)) = (copper(ia), copper(ib)) else {
                    continue;
                };
                if x == y || copper_net(pcb, x) != copper_net(pcb, y) {
                    continue;
                }
                let via = matches!(x, PcbSel::Via(_)) || matches!(y, PcbSel::Via(_));
                // Tracks and arcs join on their own layer only (a via reaches every layer).
                if !via && copper_layer(pcb, x) != copper_layer(pcb, y) {
                    continue;
                }
                g.edges.push((x, y, via));
            }
        }
    }
    g
}

/// Copper reached from the seeds at `stage` (1 or 2), with the footprints at stage 3. Seeds come first.
fn copper_closure(pcb: &Pcb, seeds: &[PcbSel], stage: u8) -> Vec<PcbSel> {
    let g = copper_graph(pcb);
    let mut adj: HashMap<PcbSel, Vec<PcbSel>> = HashMap::new();
    for &(x, y, via) in &g.edges {
        // Stage 1 stops at vias: only track-to-track and arc joins on one layer.
        if stage == 1 && via {
            continue;
        }
        adj.entry(x).or_default().push(y);
        adj.entry(y).or_default().push(x);
    }
    let mut seen: HashSet<PcbSel> = HashSet::new();
    let mut order: Vec<PcbSel> = vec![];
    for &s in seeds {
        if seen.insert(s) {
            order.push(s);
        }
    }
    let mut queue: VecDeque<PcbSel> = order.iter().copied().collect();
    while let Some(cur) = queue.pop_front() {
        for &n in adj.get(&cur).map(Vec::as_slice).unwrap_or(&[]) {
            if seen.insert(n) {
                order.push(n);
                queue.push_back(n);
            }
        }
    }
    if stage >= 3 {
        let mut fps: Vec<usize> = g.pads.iter().filter(|(_, c)| seen.contains(c)).map(|(fp, _)| *fp).collect();
        fps.sort_unstable();
        fps.dedup();
        order.extend(fps.into_iter().map(PcbSel::Fp));
    }
    order
}

/// The selection after `stage` Tab presses from the selection `sels`. Stage 0 returns `sels`.
/// Everything in `sels` stays selected; the result lists it first, then what the stage adds.
pub fn grow(pcb: &Pcb, sels: &[PcbSel], stage: u8) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = sels.to_vec();
    if stage == 0 {
        return out;
    }
    let stage = stage.min(MAX_STAGE);
    // A segment seeds its whole track: the other segments of the polyline belong to the run.
    let mut copper: Vec<PcbSel> = vec![];
    for s in sels.iter().copied().filter(|s| is_copper_seed(pcb, *s)) {
        let whole = s.track_of().map_or(s, PcbSel::Track);
        if !copper.contains(&whole) {
            copper.push(whole);
        }
    }
    let lines: Vec<PcbSel> = sels.iter().copied().filter(|s| is_line_seed(pcb, *s)).collect();
    let mut found = vec![];
    if !copper.is_empty() {
        found.extend(copper_closure(pcb, &copper, stage));
    }
    if !lines.is_empty() {
        found.extend(line_chain(pcb, &lines));
    }
    for s in found {
        if selection::exists(pcb, s) && !out.contains(&s) {
            out.push(s);
        }
    }
    // A track that joined the run is selected whole, so its lone segment seed gives way to it.
    let whole: Vec<PcbSel> = out.iter().copied().filter(|s| matches!(s, PcbSel::Track(_))).collect();
    out.retain(|s| !matches!(s, PcbSel::TrackSeg(t, _) if whole.contains(&PcbSel::Track(*t))));
    out
}

/// True when a Tab press should grow the selection: the Select tool, the 2D view, and a track,
/// copper arc or line selected.
pub fn applies(st: &PcbState) -> bool {
    st.tool == PcbTool::Select
        && !st.view3d
        && selection::selected(st).iter().any(|s| {
            matches!(
                s,
                PcbSel::Track(_) | PcbSel::TrackSeg(..) | PcbSel::Arc(_) | PcbSel::Line(_) | PcbSel::Pad(..) | PcbSel::StitchArea(_)
            )
        })
}

/// One Tab press on the board: grows the selection by the next stage, up to `MAX_STAGE`.
/// Returns true when the selection changed.
pub fn press(pcb: &Pcb, st: &mut PcbState) -> bool {
    if !applies(st) {
        return false;
    }
    // Selected pads: Tab selects their components instead (the other objects stay selected).
    // A selected stitching area: Tab selects its via at the last click alone.
    if super::stitch_area::tab_to_via(pcb, st) {
        return true;
    }
    let before = selection::selected(st);
    if before.iter().any(|s| matches!(s, PcbSel::Pad(..))) {
        selection::select_list(st, selection::pads_as_components(&before));
        return true;
    }
    if st.tab_stage >= MAX_STAGE {
        return false;
    }
    let stage = st.tab_stage + 1;
    let list = super::props_board::keep_on(&super::obj_kind::pick_mask(&st.sel_filter, &st.obj_vis), grow(pcb, &before, stage));
    let changed = list.len() != before.len() || list.iter().any(|s| !before.contains(s));
    selection::set_tab_list(st, list, stage);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoardLine, Footprint, FootprintDef, NetId, PadDef, PadLayers, PadShape, Track, Via};
    use crate::pcb::selection;
    use crate::units::Pt;

    fn mm(x: f64) -> Nm {
        Nm::from_mm(x)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    fn track(pcb: &mut Pcb, layer: Layer, pts: &[(f64, f64)], net: u32) -> PcbSel {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.2),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net: NetId(net),
        });
        PcbSel::Track(pcb.tracks.len() - 1)
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, net: u32) -> PcbSel {
        pcb.vias.push(Via {
            pos: pt(x, y),
            dia: mm(0.6),
            hole: mm(0.3),
            net: NetId(net),
            ..Default::default()
        });
        PcbSel::Via(pcb.vias.len() - 1)
    }

    fn line(pcb: &mut Pcb, layer: Layer, a: (f64, f64), b: (f64, f64)) -> PcbSel {
        pcb.lines.push(BoardLine {
            locked: false,
            layer,
            a: pt(a.0, a.1),
            b: pt(b.0, b.1),
            width: mm(0.1),
        });
        PcbSel::Line(pcb.lines.len() - 1)
    }

    /// Footprint "P" with one 1 mm square top pad "1" at the origin, placed at `x`, `y`; its pad is net `net`.
    fn place_pad(pcb: &mut Pcb, x: f64, y: f64, net: u32) -> PcbSel {
        let pad = PadDef {
            number: "1".into(),
            pos: pt(0.0, 0.0),
            size: [mm(1.0), mm(1.0)],
            shape: PadShape::Rect,
            layers: PadLayers::Top,
            ..Default::default()
        };
        let def = FootprintDef {
            name: "P".into(),
            pads: vec![pad],
            ..Default::default()
        };
        pcb.fp_defs.insert("P".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "P".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: pt(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), NetId(net))],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        PcbSel::Fp(pcb.footprints.len() - 1)
    }

    fn has(list: &[PcbSel], s: PcbSel) -> bool {
        list.contains(&s)
    }

    #[test]
    fn stage_one_follows_the_run_on_one_layer() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        let b = track(&mut pcb, Layer::Top, &[(5.0, 0.0), (10.0, 0.0)], 1);
        let far = track(&mut pcb, Layer::Top, &[(20.0, 0.0), (25.0, 0.0)], 1);
        let out = grow(&pcb, &[a], 1);
        assert!(has(&out, a) && has(&out, b));
        assert!(!has(&out, far));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn other_nets_and_other_layers_do_not_join_stage_one() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        let other_net = track(&mut pcb, Layer::Top, &[(5.0, 0.0), (10.0, 0.0)], 2);
        let other_layer = track(&mut pcb, Layer::Bottom, &[(5.0, 0.0), (5.0, 5.0)], 1);
        let out = grow(&pcb, &[a], 2);
        assert!(!has(&out, other_net));
        assert!(!has(&out, other_layer));
    }

    #[test]
    fn via_is_stage_two_and_reaches_the_other_layer() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        let v = via(&mut pcb, 5.0, 0.0, 1);
        let d = track(&mut pcb, Layer::Bottom, &[(5.0, 0.0), (10.0, 0.0)], 1);
        let s1 = grow(&pcb, &[a], 1);
        assert!(!has(&s1, v) && !has(&s1, d));
        let s2 = grow(&pcb, &[a], 2);
        assert!(has(&s2, v) && has(&s2, d));
        assert!(!has(&s2, PcbSel::Fp(0)));
    }

    #[test]
    fn pad_stops_stages_one_and_two_and_gives_the_footprint_at_three() {
        let mut pcb = Pcb::default();
        // Track A ends on the pad's left edge; track B starts on its right edge: the pad is in between.
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (4.5, 0.0)], 1);
        let b = track(&mut pcb, Layer::Top, &[(5.5, 0.0), (10.0, 0.0)], 1);
        let fp = place_pad(&mut pcb, 5.0, 0.0, 1);
        let s1 = grow(&pcb, &[a], 1);
        let s2 = grow(&pcb, &[a], 2);
        assert!(!has(&s1, b) && !has(&s2, b));
        assert!(!has(&s1, fp) && !has(&s2, fp));
        let s3 = grow(&pcb, &[a], 3);
        assert!(has(&s3, fp));
        assert!(!has(&s3, b));
    }

    #[test]
    fn stage_zero_and_further_presses_keep_the_selection() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        assert_eq!(grow(&pcb, &[a], 0), vec![a]);
        let s3 = grow(&pcb, &[a], 3);
        assert_eq!(grow(&pcb, &s3, 3), s3);
    }

    #[test]
    fn lines_chain_end_to_end_on_one_layer_and_stages_add_nothing_more() {
        let mut pcb = Pcb::default();
        let l1 = line(&mut pcb, Layer::TopOverlay, (0.0, 0.0), (5.0, 0.0));
        let l2 = line(&mut pcb, Layer::TopOverlay, (5.0, 0.0), (5.0, 5.0));
        let l3 = line(&mut pcb, Layer::TopOverlay, (20.0, 20.0), (25.0, 25.0));
        let other = line(&mut pcb, Layer::Mechanical(1), (5.0, 5.0), (9.0, 5.0));
        let t = track(&mut pcb, Layer::Top, &[(5.0, 5.0), (9.0, 5.0)], 1);
        let s1 = grow(&pcb, &[l1], 1);
        assert!(has(&s1, l1) && has(&s1, l2));
        assert!(!has(&s1, l3) && !has(&s1, other) && !has(&s1, t));
        assert_eq!(grow(&pcb, &[l1], 3), s1);
    }

    #[test]
    fn tab_presses_step_through_the_stages_and_a_click_resets_them() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        let b = track(&mut pcb, Layer::Top, &[(5.0, 0.0), (10.0, 0.0)], 1);
        let v = via(&mut pcb, 10.0, 0.0, 1);
        let d = track(&mut pcb, Layer::Bottom, &[(10.0, 0.0), (15.0, 0.0)], 1);
        let mut st = PcbState::new();
        selection::click(&mut st, a, false);
        assert!(press(&pcb, &mut st));
        assert_eq!(st.tab_stage, 1);
        assert!(has(&selection::selected(&st), b));
        assert!(!has(&selection::selected(&st), v));
        assert!(press(&pcb, &mut st));
        assert!(has(&selection::selected(&st), v));
        assert!(has(&selection::selected(&st), d));
        // Past the third stage a press changes nothing.
        press(&pcb, &mut st);
        let full = selection::selected(&st);
        assert_eq!(st.tab_stage, MAX_STAGE);
        assert!(!press(&pcb, &mut st));
        assert_eq!(selection::selected(&st), full);
        // A new click starts again from the first stage.
        selection::click(&mut st, a, false);
        assert_eq!(st.tab_stage, 0);
        // Only a track or a line counts: with a via selected, Tab is left alone.
        selection::click(&mut st, v, false);
        assert!(!applies(&st));
        assert!(!press(&pcb, &mut st));
    }

    #[test]
    fn copper_seed_ignores_graphic_lines_on_other_layers() {
        let mut pcb = Pcb::default();
        let a = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)], 1);
        let l = line(&mut pcb, Layer::TopOverlay, (5.0, 0.0), (9.0, 0.0));
        assert!(!has(&grow(&pcb, &[a], 3), l));
    }

    #[test]
    fn a_segment_seed_grows_over_its_polyline_and_the_connected_tracks() {
        let mut pcb = Pcb::default();
        let _ = track(&mut pcb, Layer::Top, &[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], 1);
        let b = track(&mut pcb, Layer::Top, &[(5.0, 5.0), (10.0, 5.0)], 1);
        let far = track(&mut pcb, Layer::Top, &[(40.0, 0.0), (45.0, 0.0)], 1);
        let out = grow(&pcb, &[PcbSel::TrackSeg(0, 1)], 1);
        assert!(has(&out, PcbSel::Track(0)), "the whole polyline joins the run");
        assert!(!has(&out, PcbSel::TrackSeg(0, 1)), "the segment seed gives way to its track");
        assert!(has(&out, b));
        assert!(!has(&out, far));
        assert_eq!(out.len(), 2);
        // Tab presses step the same way from a segment as from a track.
        let mut st = PcbState::new();
        selection::select_list(&mut st, vec![PcbSel::TrackSeg(0, 1)]);
        assert!(applies(&st));
        assert!(press(&pcb, &mut st));
        assert!(has(&selection::selected(&st), b));
    }
}
