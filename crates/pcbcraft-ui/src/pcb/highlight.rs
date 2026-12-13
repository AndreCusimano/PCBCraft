//! Net highlight on the board.
//!
//! The highlighted net is `PcbState::highlight_net`. Drawing: `draw2d` draws the board as usual,
//! then `draw_over` lays a translucent black sheet over it (everything else ends at `DIM_LEVEL`
//! of its strength) and draws the copper of the net again at full strength on top.
//! Clicks: Ctrl+click (Cmd+click on macOS) on copper highlights its net; a plain click on empty
//! board clears the highlight; Esc clears it too (`clear`). The Nets list zooms to the net with
//! `net_bbox` through `PcbState::focus_rect`.

use super::draw2d::{draw_pad, draw_track, pad_outline_mm, PAD_HOLE, VIA_HOLE};
use super::geom::{fx, pads_world};
use super::{PView, PcbSel, PcbState};
use crate::model::*;
use crate::sheet::{fit_rect, p2, seg_dist};
use crate::units::{pt_mm, Nm};
use eframe::egui::{Color32, Painter, Pos2, Rect};

/// Strength of objects that are not on the highlighted net (1 = full colour).
pub const DIM_LEVEL: f32 = 0.3;

/// True when an object on net `obj_net` is drawn dimmed while the nets `hl` are highlighted. An
/// object with no net is dimmed too; with no highlight nothing is dimmed.
pub fn dimmed(hl: &[NetId], obj_net: NetId) -> bool {
    !hl.is_empty() && !hl.contains(&obj_net)
}

/// The nets drawn highlighted: the primary net (`highlight_net`) and, when that is one of them, every
/// net picked in the Nets table. Empty when nothing is highlighted.
pub fn highlighted(st: &PcbState) -> Vec<NetId> {
    let Some(h) = st.highlight_net else { return vec![] };
    if st.nets.picked.contains(&h) {
        st.nets.picked.clone()
    } else {
        vec![h]
    }
}

fn track_hit(t: &Track, w: Pos2, tol: f32) -> bool {
    let r = t.width.mm() / 2.0 + tol;
    match t.points.as_slice() {
        [only] => w.distance(p2(pt_mm(*only))) <= r,
        pts => pts.windows(2).any(|s| seg_dist(w, p2(pt_mm(s[0])), p2(pt_mm(s[1]))) <= r),
    }
}

/// Net of the copper under board point `w` (tracks, then vias, then pads), within `tol` mm.
/// `None` when no copper with a net is there.
pub fn net_at(pcb: &Pcb, st: &PcbState, w: Pos2, tol: f32) -> Option<NetId> {
    // Kinds whose chip is off in the selection filter give no net (they are not picked).
    let f = &super::obj_kind::pick_mask(&st.sel_filter, &st.obj_vis);
    let tracks = pcb
        .tracks
        .iter()
        .rev()
        .filter(|t| f[3] && st.is_visible(t.layer) && track_hit(t, w, tol))
        .map(|t| t.net);
    let vias = pcb
        .vias
        .iter()
        .filter(|v| f[6] && w.distance(p2(pt_mm(v.pos))) <= v.dia.mm() / 2.0 + tol)
        .map(|v| v.net);
    let pads = pcb.footprints.iter().filter(|_| f[5]).filter_map(|f| pad_hit_net(pcb, f, w, tol));
    tracks.chain(vias).chain(pads).find(|n| !n.is_none())
}

/// Net a via placed at board point `w` joins: the net of the copper it lands on (a track, a via, a pad,
/// then a polygon pour), on any layer and whatever is shown. `NONE` when that copper has no net.
pub fn copper_net_at(pcb: &Pcb, w: Pos2) -> NetId {
    let tracks = pcb.tracks.iter().rev().filter(|t| track_hit(t, w, 0.0)).map(|t| t.net);
    let vias = pcb.vias.iter().filter(|v| w.distance(p2(pt_mm(v.pos))) <= v.dia.mm() / 2.0).map(|v| v.net);
    let pads = pcb.footprints.iter().filter_map(|f| pad_hit_net(pcb, f, w, 0.0));
    // A pour: the highest priority first (the lowest number), as the pour fill orders them.
    let mut pours: Vec<&Pour> = pcb.pours.iter().filter(|q| !q.net.is_none()).collect();
    pours.sort_by_key(|q| q.priority);
    let pours = pours.into_iter().filter(|q| {
        let poly: Vec<Pos2> = q.outline.iter().map(|c| p2(pt_mm(*c))).collect();
        super::poly::point_in_polygon(&poly, w)
    });
    tracks
        .chain(vias)
        .chain(pads)
        .find(|n| !n.is_none())
        .or_else(|| pours.map(|q| q.net).next())
        .unwrap_or(NetId::NONE)
}

/// Net of the pad of footprint `f` under `w`, if a pad is there (`NONE` when that pad has no net).
fn pad_hit_net(pcb: &Pcb, f: &Footprint, w: Pos2, tol: f32) -> Option<NetId> {
    let def = pcb.def_of(f)?;
    def.pads
        .iter()
        .find_map(|pad| pad_contains(f, pad, w, tol).then(|| pcb_pad_net(f, &pad.number)))
}

/// True when board point `w` lies on pad `pad` of footprint `f`: inside its outline, turned by the
/// pad and the footprint, within `tol` mm.
fn pad_contains(f: &Footprint, pad: &PadDef, w: Pos2, tol: f32) -> bool {
    let poly: Vec<Pos2> = pad_outline_mm(pad).into_iter().map(|q| fx(f, q)).collect();
    let n = poly.len();
    let mut dists = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let e = b - a;
        let len = e.length();
        if len > 1e-9 {
            // Signed distance from w to the edge's line (positive on the left of a counter-clockwise edge).
            dists.push((e.x * (w.y - a.y) - e.y * (w.x - a.x)) / len);
        }
    }
    // The outlines are convex: inside when on one side of every edge. Either side counts, as a
    // bottom footprint mirrors the outline and reverses its winding.
    dists.iter().all(|d| *d >= -tol) || dists.iter().all(|d| *d <= tol)
}

/// Net of pad `number` of footprint `f`. Kept apart so the iterator above owns no board borrow.
fn pcb_pad_net(f: &Footprint, number: &str) -> NetId {
    f.pad_nets.iter().find(|(p, _)| p == number).map_or(NetId::NONE, |(_, n)| *n)
}

/// Bounding box of net `net` in board millimetres (tracks, vias and pads of the net), with a
/// margin of 1 mm. `None` when the net has no copper.
pub fn net_bbox(pcb: &Pcb, net: NetId) -> Option<Rect> {
    let mut pts: Vec<Pos2> = vec![];
    for t in pcb.tracks.iter().filter(|t| t.net == net) {
        pts.extend(t.points.iter().map(|q| p2(pt_mm(*q))));
    }
    for v in pcb.vias.iter().filter(|v| v.net == net) {
        let c = p2(pt_mm(v.pos));
        let r = v.dia.mm() / 2.0;
        pts.push(c - eframe::egui::vec2(r, r));
        pts.push(c + eframe::egui::vec2(r, r));
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pad, c) in def.pads.iter().zip(pads_world(pcb, f)) {
            if pcb_pad_net(f, &pad.number) == net {
                pts.push(c);
            }
        }
    }
    if pts.is_empty() {
        return None;
    }
    Some(Rect::from_points(&pts).expand(1.0))
}

/// Clears the highlight (Esc, or a plain click on empty board), the nets picked in the Nets table included.
pub(super) fn clear(st: &mut PcbState) {
    st.highlight_net = None;
    st.nets.picked.clear();
}

/// Click on the board. Ctrl/Cmd+click on copper highlights its net; a plain click on nothing
/// (`st.sel` is `None` after the hit test) clears the highlight.
pub(super) fn click(pcb: &Pcb, st: &mut PcbState, w: Pos2, tol: f32, command: bool) {
    if command {
        if let Some(n) = net_at(pcb, st, w, tol) {
            st.highlight_net = Some(n);
        }
    } else if st.sel == PcbSel::None {
        clear(st);
    }
}

/// Moves the view to a pending `focus_rect` (set by the Nets list). Called before the frame is drawn.
pub(super) fn apply_focus(pcb: &Pcb, st: &mut PcbState) {
    let Some(mut bb) = st.focus_rect.take() else { return };
    if st.flip {
        bb = super::geom::flip_rect(pcb, bb);
    }
    let rect = st.last_rect;
    fit_rect(&mut st.offset, &mut st.zoom, rect, bb, 4.0);
}

/// True when `hl` dims at least one copper object of the board (the cover is skipped otherwise).
fn any_dimmed(pcb: &Pcb, hl: &[NetId]) -> bool {
    pcb.tracks.iter().any(|t| dimmed(hl, t.net))
        || pcb.vias.iter().any(|v| dimmed(hl, v.net))
        || pcb
            .footprints
            .iter()
            .any(|f| pcb.def_of(f).is_some_and(|d| d.pads.iter().any(|pad| dimmed(hl, pcb_pad_net(f, &pad.number)))))
}

/// Draws the dimming and the copper of the highlighted nets. Called last in `draw_2d`.
pub(super) fn draw_over(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    let hl = highlighted(st);
    if hl.is_empty() {
        return;
    }
    if any_dimmed(pcb, &hl) {
        let alpha = ((1.0 - DIM_LEVEL) * 255.0).round() as u8;
        p.rect_filled(p.clip_rect(), 0.0, Color32::from_black_alpha(alpha));
    }
    for &net in &hl {
        draw_net(p, pv, pcb, st, net);
    }
}

/// The copper of net `net`, drawn at full strength over the dimming.
fn draw_net(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, net: NetId) {
    // The net's own colour (Net.color) is used for its tracks when it has one.
    let net_col = pcb.net(net).and_then(|n| n.color).map(|c| Color32::from_rgb(c[0], c[1], c[2]));
    for t in pcb.tracks.iter().filter(|t| t.net == net && st.is_visible(t.layer)) {
        draw_track(p, pv, t, net_col.unwrap_or_else(|| st.color(t.layer)));
    }
    if st.is_visible(Layer::MultiLayer) {
        let c = st.color(Layer::MultiLayer);
        for v in pcb.vias.iter().filter(|v| v.net == net) {
            let cc = pv.s(p2(pt_mm(v.pos)));
            p.circle_filled(cc, v.dia.mm() / 2.0 * pv.z(), c);
            p.circle_filled(cc, v.hole.mm() / 2.0 * pv.z(), VIA_HOLE);
        }
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        let layer = if f.bottom { Layer::Bottom } else { Layer::Top };
        if !st.is_visible(layer) {
            continue;
        }
        let c = st.color(layer);
        for pad in def.pads.iter().filter(|pad| pcb_pad_net(f, &pad.number) == net) {
            let hole = if pad.hole > Nm::ZERO { PAD_HOLE } else { c };
            draw_pad(p, pv, f, pad, c, hole);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb_with_nets;
    use eframe::egui::pos2;

    #[test]
    fn only_other_nets_are_dimmed() {
        let gnd = NetId(1);
        let vcc = NetId(2);
        assert!(!dimmed(&[], gnd), "no highlight: nothing is dimmed");
        assert!(!dimmed(&[gnd], gnd), "the highlighted net keeps its colour");
        assert!(dimmed(&[gnd], vcc), "another net is dimmed");
        assert!(dimmed(&[gnd], NetId::NONE), "copper with no net is dimmed");
        assert!(!dimmed(&[gnd, vcc], vcc), "every picked net keeps its colour");
    }

    #[test]
    fn dim_level_is_about_thirty_percent() {
        let alpha = ((1.0 - DIM_LEVEL) * 255.0).round() as u8;
        assert!((alpha as f32 / 255.0 - 0.7).abs() < 0.01, "the cover is 70% black, so objects keep 30%");
    }

    #[test]
    fn net_bbox_covers_the_copper_of_one_net() {
        let mut pcb = demo_pcb_with_nets();
        let gnd = pcb.nets.iter().find(|n| n.name == "GND").map(|n| n.id).expect("the demo board has GND");
        let bb = net_bbox(&pcb, gnd).expect("GND has copper");
        for t in pcb.tracks.iter().filter(|t| t.net == gnd) {
            for q in &t.points {
                assert!(bb.contains(p2(pt_mm(*q))), "a GND track point lies outside the box");
            }
        }
        assert!(net_bbox(&pcb, NetId(999)).is_none(), "an unknown net has no box");
        pcb.tracks.iter_mut().for_each(|t| t.net = NetId::NONE);
        pcb.vias.iter_mut().for_each(|v| v.net = NetId::NONE);
        assert!(net_bbox(&pcb, gnd).is_some(), "C1 pad 2 is still on GND, so the net keeps a box");
    }

    #[test]
    fn a_placed_via_takes_the_net_of_the_copper_under_it() {
        let mut pcb = demo_pcb_with_nets();
        let t = pcb
            .tracks
            .iter()
            .find(|t| !t.net.is_none() && t.points.len() >= 2)
            .expect("a track with a net")
            .clone();
        let mid = p2(pt_mm(t.points[0])).lerp(p2(pt_mm(t.points[1])), 0.5);
        assert_eq!(copper_net_at(&pcb, mid), t.net, "on a track: its net");
        // Inside a pour, away from any other copper: the pour's net.
        let far = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: PourFill::Solid,
            pad_connect: PadConnect::Rule,
            name: "P".into(),
            layer: Layer::Top,
            net: NetId(7),
            outline: vec![far(500.0, 500.0), far(510.0, 500.0), far(510.0, 510.0), far(500.0, 510.0)],
            priority: 0,
            remove_islands: true,
            min_area_mm2: 0.0,
            remove_dead: false,
            filled: vec![],
        });
        assert_eq!(copper_net_at(&pcb, pos2(505.0, 505.0)), NetId(7));
        assert_eq!(copper_net_at(&pcb, pos2(520.0, 505.0)), NetId::NONE, "on nothing: no net");
    }

    #[test]
    fn pad_hit_follows_the_pad_rotation() {
        // A 2 x 0.2 mm pad turned by 90 degrees runs along y: (0, 0.9) is on it, (0.9, 0) is not.
        let mut pd = PadDef {
            size: [Nm::from_mm(2.0), Nm::from_mm(0.2)],
            rot_deg: 90.0,
            ..Default::default()
        };
        pd.number = "1".into();
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert(
            "T".into(),
            FootprintDef {
                layers: Default::default(),
                name: "T".into(),
                prefix: "T".into(),
                pads: vec![pd],
                ..Default::default()
            },
        );
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "T".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: [Nm::ZERO, Nm::ZERO],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), NetId(7))],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        let f = pcb.footprints[0].clone();
        let def = pcb.fp_defs["T"].clone();
        assert!(pad_contains(&f, &def.pads[0], pos2(0.0, 0.9), 0.01));
        assert!(!pad_contains(&f, &def.pads[0], pos2(0.9, 0.0), 0.01));
        assert_eq!(net_at(&pcb, &PcbState::new(), pos2(0.0, 0.9), 0.01), Some(NetId(7)));
        assert_eq!(net_at(&pcb, &PcbState::new(), pos2(0.9, 0.0), 0.01), None);
    }

    #[test]
    fn copper_under_the_pointer_gives_its_net() {
        let mut pcb = demo_pcb_with_nets();
        let st = PcbState::new();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let t = pcb.tracks.iter().find(|t| t.points.len() >= 2).cloned().expect("a track");
        let a = p2(pt_mm(t.points[0]));
        pcb.tracks.iter_mut().find(|x| x.points == t.points).unwrap().net = gnd;
        assert_eq!(net_at(&pcb, &st, a, 0.05), Some(gnd), "the first point of the track is copper of GND");
        assert_eq!(net_at(&pcb, &st, pos2(-500.0, -500.0), 0.05), None, "empty board has no net");
    }

    #[test]
    fn ctrl_and_command_both_mark_a_net_click() {
        assert!(crate::ui_kit::net_modifier(true, false), "Command (macOS) counts");
        assert!(crate::ui_kit::net_modifier(false, true), "Control counts too");
        assert!(!crate::ui_kit::net_modifier(false, false));
        // A primary click counts with or without the modifier; a secondary one only with it.
        assert!(crate::ui_kit::is_click(true, false, false));
        assert!(crate::ui_kit::is_click(false, true, true), "macOS reports Ctrl+click as a secondary click");
        assert!(!crate::ui_kit::is_click(false, true, false), "a plain right click is not a net click");
        assert!(!crate::ui_kit::is_click(false, false, true));
    }

    #[test]
    fn a_ctrl_click_on_a_track_gives_its_net() {
        let mut pcb = demo_pcb_with_nets();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let t = pcb.tracks.iter().find(|t| t.points.len() >= 2).cloned().expect("a track");
        let a = p2(pt_mm(t.points[0]));
        pcb.tracks.iter_mut().find(|x| x.points == t.points).unwrap().net = gnd;
        let mut st = PcbState::new();
        click(&pcb, &mut st, a, 0.05, true);
        assert_eq!(st.highlight_net, Some(gnd));
        // A plain click on empty board clears it; a Ctrl+click on empty board keeps it.
        click(&pcb, &mut st, pos2(-500.0, -500.0), 0.05, true);
        assert_eq!(st.highlight_net, Some(gnd));
        click(&pcb, &mut st, pos2(-500.0, -500.0), 0.05, false);
        assert_eq!(st.highlight_net, None);
    }
}
