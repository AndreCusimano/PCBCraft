//! The Differential Pair Routing tool of the board editor (`PcbTool::DiffRoute`).
//!
//! A click on a pad or track end of a net that belongs to a `DiffPair` starts the route: the
//! partner net's nearest pad or track end is the other start. The route is a centre line: the P and
//! N tracks are the centre line offset by ±(width + gap) / 2 (`route::diffpair::offset`), so they
//! keep the pair's gap on every run, with mitred 45° and 90° corners. The first leg leaves the pads
//! square to the pad pair (a stub of 2·(width + gap)), as the library's own pair router does.
//!
//! Each click commits the piece from the last point to the cursor as one undo step; the last
//! piece's ends are moved to the mitre when the next click fixes the corner. A click on a pad or a
//! track end of the pair's nets finishes the route: the last points are joined to the target pads
//! with `route::diffpair::route_pair`. Right-click and Esc end the route (the committed pieces stay).
//! Space flips the corner, as in the single-net route. The layer stays where the route started:
//! a layer change with `*`, `+` or `-` is not done here (see the report of the tool).

use super::edit::push_undo;
use super::geom::{fx, vec_mm};
use super::route_tool::{item_net, pick_item, Hit};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::route::diffpair::{add, clear_of_others, dist, dot, left, mid, offset, pair_line, pf, route_pair, scale, spacing_ok, sub, tp, unit, P};
use crate::route::diffpair2::pair_geom;
use crate::route::modes::corner_point;
use crate::route::CornerStyle;
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Nm};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Stroke};

/// Points closer than this (nm) are one point.
const SAME_NM: f64 = 1_000.0;
/// Slack (nm) on the pair's gap at commit: the shapes of round track ends are polygons, which put a
/// straight run that is exactly `gap` apart about 1 µm short of it. 5 µm is within any fabrication tolerance.
const SPACING_SLACK_NM: f64 = 5_000.0;

/// A committed leg of the route: the centre line's last point and direction, the P and N track ends
/// there, and the indices of the P and N tracks that end there.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    pub cen: P,
    pub dir: P,
    pub p: P,
    pub n: P,
    pub tracks: (usize, usize),
}

/// The differential pair route in progress (`PcbState::diff`). Empty when no route runs.
#[derive(Clone, Debug, Default)]
pub struct DiffCtx {
    /// Index of the pair in `Pcb::diff_pairs`; None when no route runs.
    pub pair: Option<usize>,
    pub p: NetId,
    pub n: NetId,
    pub layer: Option<Layer>,
    /// Track width and the gap of the pair on `layer`, in nm.
    pub width: f64,
    pub gap: f64,
    /// Side of P relative to the travel direction (+1 left, -1 right), fixed by the first leg.
    pub k: f64,
    /// The start pads of P and N, in nm.
    pub start: Option<(P, P)>,
    /// The last committed leg; None while only the start is set.
    pub leg: Option<Leg>,
    /// `Pcb::tracks` length when the route started: tracks from this index on are the route's own.
    pub first_track: usize,
    /// Why the last click did nothing (shown on the canvas until the next click).
    pub note: Option<String>,
    /// The Space toggle of the corner; kept across routes like the single-net route's.
    pub flip: bool,
}

/// Nanometres of a point in mm.
fn nm(p: Pos2) -> P {
    pf(pt_from_mm_f32([p.x, p.y]))
}

/// Millimetres of a point in nm.
fn mm(q: P) -> Pos2 {
    p2(pt_mm(tp(q)))
}

fn name_of(pcb: &Pcb, net: NetId) -> String {
    pcb.net(net).map_or_else(|| "(none)".into(), |n| n.name.clone())
}

/// The pair a net belongs to (its index in `Pcb::diff_pairs`).
pub fn pair_of(pcb: &Pcb, net: NetId) -> Option<usize> {
    if net.is_none() {
        return None;
    }
    pcb.diff_pairs.iter().position(|d| d.positive == net || d.negative == net)
}

/// The places a route of `net` can end on, in nm: the pad centres, the ends of the tracks before
/// `before` (the route's own tracks are not ends to finish on) and the vias.
pub fn net_ends(pcb: &Pcb, net: NetId, before: usize) -> Vec<P> {
    let mut out = vec![];
    if net.is_none() {
        return out;
    }
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            if item_net(pcb, BoardItem::Pad { fp: fi, pad: pi }) == net {
                out.push(nm(fx(f, vec_mm(pad.pos))));
            }
        }
    }
    for t in pcb.tracks.iter().take(before).filter(|t| t.net == net && t.points.len() >= 2) {
        out.push(pf(t.points[0]));
        out.push(pf(*t.points.last().unwrap_or(&t.points[0])));
    }
    for v in pcb.vias.iter().filter(|v| v.net == net) {
        out.push(pf(v.pos));
    }
    out
}

/// The end of `net` nearest to `at` (nm), see `net_ends`.
fn nearest_end(pcb: &Pcb, net: NetId, before: usize, at: P) -> Option<P> {
    net_ends(pcb, net, before).into_iter().min_by(|a, b| dist(*a, at).total_cmp(&dist(*b, at)))
}

/// The corner between `from` and `to` in the style of the route, pushed onto `c` before `to`.
fn push_corner(c: &mut Vec<P>, from: P, to: P, style: CornerStyle, flipped: bool) {
    let corner = match style {
        CornerStyle::Any | CornerStyle::ArcAny => None,
        CornerStyle::Orthogonal90 => corner_point([from[0], from[1]], [to[0], to[1]], CornerStyle::Orthogonal90, flipped),
        _ => corner_point([from[0], from[1]], [to[0], to[1]], CornerStyle::Diagonal45, flipped),
    };
    if let Some(q) = corner {
        c.push(q);
    }
    c.push(to);
}

/// One piece of the route to a cursor point: the P and N tracks, the new leg, the side of P (set by
/// the first piece) and the mitred ends of the previous leg's tracks (`fix`, P then N).
#[derive(Clone, Debug)]
pub struct Piece {
    pub p: Track,
    pub n: Track,
    pub leg: Leg,
    pub k: f64,
    pub fix: Option<(P, P)>,
}

/// Builds the piece from the route's last point to `v` (nm). The centre line runs from the last leg
/// (or, for the first piece, from the middle of the start pads through a square stub) through the
/// corner in the route's style. Errors when the cursor is on the last point, the route turns back on
/// itself or the start pads are not apart.
pub fn build(ctx: &DiffCtx, style: CornerStyle, v: P) -> Result<Piece, String> {
    let (ps, ns) = ctx.start.ok_or("the route has no start")?;
    let d = (ctx.width + ctx.gap) / 2.0;
    let stub = 2.0 * (ctx.width + ctx.gap);
    let mut k = ctx.k;
    let mut cpoly: Vec<P>;
    match &ctx.leg {
        Some(leg) => {
            cpoly = vec![leg.cen];
            push_corner(&mut cpoly, leg.cen, v, style, ctx.flip);
        }
        None => {
            let cs = mid(ps, ns);
            let t0 = left(unit(sub(ps, ns)).ok_or("the start pads are on one point")?);
            let t = if dot(sub(v, cs), t0) >= 0.0 { t0 } else { scale(t0, -1.0) };
            k = if dot(sub(ps, cs), left(t)) >= 0.0 { 1.0 } else { -1.0 };
            let se = add(cs, scale(t, stub));
            cpoly = vec![cs, se];
            push_corner(&mut cpoly, se, v, style, ctx.flip);
        }
    }
    if dist(cpoly[cpoly.len() - 2], v) < SAME_NM {
        return Err("the cursor is on the last point of the route".into());
    }
    let m = cpoly.len();
    let pp = offset(&cpoly, k * d).ok_or("the route turns back on itself: move the cursor forward")?;
    let nn = offset(&cpoly, -k * d).ok_or("the route turns back on itself: move the cursor forward")?;
    let u0 = unit(sub(cpoly[1], cpoly[0])).ok_or("the route has no direction")?;
    let n0 = left(u0);
    let (mut sp, mut sn, mut fix) = (ps, ns, None);
    let (mut p_mid, mut n_mid) = (&pp[..m - 1], &nn[..m - 1]);
    if let Some(leg) = &ctx.leg {
        if dot(leg.dir, u0) < 0.0 {
            return Err("the corner turns more than 90 degrees: move the cursor forward".into());
        }
        // The mitre of the joint: both offset lines keep their distance at the corner.
        let n1 = left(leg.dir);
        let off = scale(scale(add(n1, n0), 1.0 / (1.0 + dot(n1, n0))), k * d);
        let (mp, mn) = (add(leg.cen, off), sub(leg.cen, off));
        fix = Some((mp, mn));
        sp = mp;
        sn = mn;
        p_mid = &pp[1..m - 1];
        n_mid = &nn[1..m - 1];
    }
    let w = Nm(ctx.width.round() as i64);
    let layer = ctx.layer.unwrap_or(Layer::Top);
    let p_pts = pair_line(sp, p_mid, pp[m - 1]);
    let n_pts = pair_line(sn, n_mid, nn[m - 1]);
    let leg_dir = unit(sub(cpoly[m - 1], cpoly[m - 2])).ok_or("the route has no direction")?;
    Ok(Piece {
        p: Track {
            locked: false,
            layer,
            width: w,
            points: p_pts,
            net: ctx.p,
        },
        n: Track {
            locked: false,
            layer,
            width: w,
            points: n_pts,
            net: ctx.n,
        },
        leg: Leg {
            cen: v,
            dir: leg_dir,
            p: pp[m - 1],
            n: nn[m - 1],
            tracks: (0, 0),
        },
        k,
        fix,
    })
}

/// The route in progress with the cursor: the P and N points of the pending piece (mm), or None when
/// the piece cannot be built from here.
pub struct Preview {
    pub p: Vec<Pos2>,
    pub n: Vec<Pos2>,
}

pub fn preview(_pcb: &Pcb, st: &PcbState, cursor: Option<Pos2>) -> Option<Preview> {
    let ctx = &st.diff;
    ctx.pair?;
    let c = cursor?;
    let piece = build(ctx, st.route_opts.corners, nm(c)).ok()?;
    Some(Preview {
        p: piece.p.points.iter().map(|q| mm(pf(*q))).collect(),
        n: piece.n.points.iter().map(|q| mm(pf(*q))).collect(),
    })
}

/// A click with the DiffRoute tool. `p` is the snapped point, `w` the raw cursor point (both mm).
pub(super) fn click(pcb: &mut Pcb, st: &mut PcbState, p: Pos2, w: Pos2, tol: f32, changed: &mut bool) {
    st.diff.note = None;
    if st.diff.pair.is_none() {
        start(pcb, st, w, tol);
        return;
    }
    let ctx = st.diff.clone();
    if let Some(h) = pick_item(pcb, w, tol, true) {
        let is_pair_net = h.net == ctx.p || h.net == ctx.n;
        if !h.net.is_none() && !is_pair_net && matches!(h.item, BoardItem::Pad { .. } | BoardItem::Via(_) | BoardItem::TrackSeg { .. }) {
            st.diff.note = Some(format!("Net {} is not part of this differential pair", name_of(pcb, h.net)));
            return;
        }
        if is_pair_net && is_target(&ctx, &h) {
            if let Err(e) = finish(pcb, st, &h, changed) {
                st.diff.note = Some(e);
            }
            return;
        }
    }
    match build(&ctx, st.route_opts.corners, nm(p)) {
        Ok(piece) => {
            if let Err(e) = commit(pcb, st, piece, changed) {
                st.diff.note = Some(e);
            }
        }
        Err(e) => st.diff.note = Some(e),
    }
}

/// Whether a hit ends the route: a pad or via of the pair, or a track end of a track that is not the
/// route's own.
fn is_target(ctx: &DiffCtx, h: &Hit) -> bool {
    match h.item {
        BoardItem::Pad { .. } | BoardItem::Via(_) => true,
        BoardItem::TrackSeg { track, .. } => track < ctx.first_track,
        _ => false,
    }
}

/// Starts a route at a pad or track end of a pair net.
fn start(pcb: &Pcb, st: &mut PcbState, w: Pos2, tol: f32) {
    let Some(h) = pick_item(pcb, w, tol, true) else {
        st.diff.note = Some("Click a pad or track end of a net that is part of a differential pair".into());
        return;
    };
    let Some(pi) = pair_of(pcb, h.net) else {
        let who = if h.net.is_none() {
            "This object has no net".to_string()
        } else {
            format!("Net {} is not part of a differential pair", name_of(pcb, h.net))
        };
        st.diff.note = Some(who);
        return;
    };
    let dp = pcb.diff_pairs[pi].clone();
    let other = if h.net == dp.positive { dp.negative } else { dp.positive };
    let at = nm(h.at);
    let Some(other_end) = nearest_end(pcb, other, pcb.tracks.len(), at) else {
        st.diff.note = Some(format!("Net {} has no pad or track end to start from", name_of(pcb, other)));
        return;
    };
    let (ps, ns) = if h.net == dp.positive { (at, other_end) } else { (other_end, at) };
    let layer = match h.layer {
        Some(l) if l.is_copper() => l,
        _ => Layer::Top,
    };
    let geom = pair_geom(pcb, &dp, layer);
    let flip = st.diff.flip;
    st.diff = DiffCtx {
        pair: Some(pi),
        p: dp.positive,
        n: dp.negative,
        layer: Some(layer),
        width: geom.width.0 as f64,
        gap: geom.gap.0 as f64,
        k: 1.0,
        start: Some((ps, ns)),
        leg: None,
        first_track: pcb.tracks.len(),
        note: None,
        flip,
    };
    st.layer = layer;
}

/// Writes a piece as two tracks (one undo step), after the clearance and the pair's spacing checks.
fn commit(pcb: &mut Pcb, st: &mut PcbState, piece: Piece, changed: &mut bool) -> Result<(), String> {
    let layer = st.diff.layer.unwrap_or(Layer::Top);
    let (p, n) = (st.diff.p, st.diff.n);
    let new = [piece.p.clone(), piece.n.clone()];
    if !clear_of_others(pcb, &new, p, n, layer) {
        return Err("the pair would come closer than the clearance to another net here: move the cursor".into());
    }
    if !spacing_ok(&new, st.diff.gap - SPACING_SLACK_NM, layer) {
        return Err("the pair's own gap is not kept at this corner: move the cursor".into());
    }
    push_undo(pcb, st);
    let old = st.diff.leg;
    if let (Some(leg), Some((mp, mn))) = (old, piece.fix) {
        if let Some(t) = pcb.tracks.get_mut(leg.tracks.0) {
            if let Some(q) = t.points.last_mut() {
                *q = tp(mp);
            }
        }
        if let Some(t) = pcb.tracks.get_mut(leg.tracks.1) {
            if let Some(q) = t.points.last_mut() {
                *q = tp(mn);
            }
        }
    }
    let i = pcb.tracks.len();
    pcb.tracks.push(piece.p);
    pcb.tracks.push(piece.n);
    st.diff.leg = Some(Leg {
        tracks: (i, i + 1),
        ..piece.leg
    });
    if old.is_none() {
        st.diff.k = piece.k;
    }
    st.sel = PcbSel::Track(i + 1);
    *changed = true;
    Ok(())
}

/// Finishes the route on a target of the pair: the other net goes to its end nearest to the target,
/// and the last points are joined by `route_pair`. The route then ends (its flip toggle is kept).
fn finish(pcb: &mut Pcb, st: &mut PcbState, h: &Hit, changed: &mut bool) -> Result<(), String> {
    let ctx = st.diff.clone();
    let other = if h.net == ctx.p { ctx.n } else { ctx.p };
    let at = nm(h.at);
    let (p_from, n_from) = match ctx.leg {
        Some(l) => (l.p, l.n),
        None => ctx.start.ok_or("the route has no start")?,
    };
    let other_end = nearest_end(pcb, other, ctx.first_track, at).ok_or(format!("Net {} has no pad to finish on", name_of(pcb, other)))?;
    let (p_to, n_to) = if h.net == ctx.p { (at, other_end) } else { (other_end, at) };
    if dist(p_from, p_to) < SAME_NM && dist(n_from, n_to) < SAME_NM {
        return Err("that is the point the route starts from".into());
    }
    let (rp, rn) = route_pair(pcb, ctx.p, ctx.n, tp(p_from), tp(n_from), tp(p_to), tp(n_to))
        .ok_or("No clear differential pair route between these pads on one copper layer")?;
    push_undo(pcb, st);
    let n_tracks = pcb.tracks.len();
    pcb.tracks.extend(rp.tracks);
    pcb.tracks.extend(rn.tracks);
    if pcb.tracks.len() > n_tracks {
        st.sel = PcbSel::Track(pcb.tracks.len() - 1);
    }
    st.diff = DiffCtx {
        flip: ctx.flip,
        ..Default::default()
    };
    *changed = true;
    Ok(())
}

/// Ends the route in progress (right-click, Esc). The committed pieces stay on the board.
pub fn end(st: &mut PcbState) {
    let flip = st.diff.flip;
    st.diff = DiffCtx { flip, ..Default::default() };
}

/// Space with the DiffRoute tool while routing: flips the corner of the next piece.
pub fn toggle_flip(st: &mut PcbState) {
    st.diff.flip = !st.diff.flip;
}

/// The label drawn on the canvas: the pair and its geometry while routing, else how to start.
pub fn label(pcb: &Pcb, st: &PcbState) -> String {
    let c = &st.diff;
    let note = c.note.as_ref().map_or(String::new(), |n| format!("  [{n}]"));
    match c.pair.and_then(|i| pcb.diff_pairs.get(i)) {
        None => "Differential pair routing: click a pad or track end of a pair net. Right-click or Esc ends.".into(),
        Some(dp) => format!(
            "Diff pair {}: P {}, N {} | {} | width {:.3} gap {:.3} mm | corners {} | Space flips the corner | click a pad of the pair to finish, right-click or Esc ends{note}",
            dp.name,
            name_of(pcb, c.p),
            name_of(pcb, c.n),
            st.layer.name(),
            c.width / 1e6,
            c.gap / 1e6,
            st.route_opts.corners.name(),
        ),
    }
}

/// Draws the route in progress: the pad ends of both nets (rings), the pending pair and the label.
pub(super) fn draw_preview(p: &Painter, pv: &super::PView, pcb: &Pcb, st: &PcbState, cursor: Option<Pos2>) {
    if st.diff.pair.is_none() {
        let clip = p.clip_rect();
        p.text(
            clip.min + eframe::egui::vec2(10.0, 10.0),
            Align2::LEFT_TOP,
            label(pcb, st),
            FontId::proportional(12.0),
            Color32::from_rgb(0xe0, 0xf0, 0xff),
        );
        return;
    }
    let ring = Color32::from_rgb(0xff, 0xd8, 0x40);
    for net in [st.diff.p, st.diff.n] {
        for e in net_ends(pcb, net, st.diff.first_track) {
            p.circle_stroke(pv.s(mm(e)), 0.25 * pv.z() + 2.0, Stroke::new(2.0_f32, ring));
        }
    }
    if let Some(pre) = preview(pcb, st, cursor) {
        let w = st.diff.width / 1e6;
        let col = st.color(st.diff.layer.unwrap_or(Layer::Top)).gamma_multiply(0.7);
        for pts in [&pre.p, &pre.n] {
            if pts.len() >= 2 {
                let screen: Vec<Pos2> = pts.iter().map(|q| pv.s(*q)).collect();
                crate::ui_kit::thick_polyline(p, &screen, (w as f32 * pv.z()).max(1.5), col);
            }
        }
    }
    let clip = p.clip_rect();
    p.text(
        clip.min + eframe::egui::vec2(10.0, 10.0),
        Align2::LEFT_TOP,
        label(pcb, st),
        FontId::proportional(12.0),
        Color32::from_rgb(0xe0, 0xf0, 0xff),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiffPair, NetClass};
    use crate::units::Pt;

    /// A board with the pair nets DP (P) and DN (N) and two tracks of each, as the start (y = 0..10)
    /// and the target (y = 30..40) of a route. The pair's centre line runs along x = 10; P at x = 9.8,
    /// N at x = 10.2, so the pair's gap is the rule's (0.2 mm each side of a 0.2 mm track).
    fn board() -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        pcb.board_w = Nm::from_mm(60.0);
        pcb.board_h = Nm::from_mm(50.0);
        let p = pcb.add_net("DP", NetClass::DEFAULT);
        let n = pcb.add_net("DN", NetClass::DEFAULT);
        pcb.diff_pairs.push(DiffPair {
            name: "USB".into(),
            positive: p,
            negative: n,
        });
        for (net, x, y0, y1) in [(p, 9.8, 0.0, 10.0), (n, 10.2, 0.0, 10.0), (p, 9.8, 30.0, 40.0), (n, 10.2, 30.0, 40.0)] {
            pcb.tracks.push(Track {
                locked: false,
                layer: Layer::Top,
                width: Nm::from_mm(0.2),
                points: vec![pt(x, y0), pt(x, y1)],
                net,
            });
        }
        (pcb, p, n)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// The smallest copper distance (mm) between the tracks of two nets on the top layer.
    fn min_gap(pcb: &Pcb, a: NetId, b: NetId) -> f64 {
        let mut best = f64::INFINITY;
        for (i, ta) in pcb.tracks.iter().enumerate().filter(|(_, t)| t.net == a) {
            for (j, tb) in pcb.tracks.iter().enumerate().filter(|(_, t)| t.net == b) {
                for sa in 0..ta.points.len() - 1 {
                    for sb in 0..tb.points.len() - 1 {
                        let x = crate::board::geom2d::item_shape(pcb, BoardItem::TrackSeg { track: i, seg: sa }, Layer::Top);
                        let y = crate::board::geom2d::item_shape(pcb, BoardItem::TrackSeg { track: j, seg: sb }, Layer::Top);
                        best = best.min(crate::board::geom2d::distance(&x, &y).0.mm64());
                    }
                }
            }
        }
        best
    }

    #[test]
    fn a_diff_route_between_two_track_ends_of_a_pair_gives_two_tracks_at_the_pair_gap() {
        let (mut pcb, p, n) = board();
        let mut st = PcbState::new();
        let mut changed = false;
        let tracks0 = pcb.tracks.len();

        // Start on the P end at (9.8, 10): the N start is the nearest N end, (10.2, 10).
        click(&mut pcb, &mut st, Pos2::new(9.8, 10.0), Pos2::new(9.8, 10.0), 0.05, &mut changed);
        assert_eq!(st.diff.pair, Some(0), "{:?}", st.diff.note);
        assert_eq!((st.diff.p, st.diff.n), (p, n));
        assert_eq!(pcb.tracks.len(), tracks0, "starting adds no copper");

        // A click in empty space commits one piece (two tracks) as one undo step.
        let undo_before = st.undo.len();
        click(&mut pcb, &mut st, Pos2::new(10.0, 20.0), Pos2::new(10.0, 20.0), 0.05, &mut changed);
        assert_eq!(pcb.tracks.len(), tracks0 + 2, "{:?}", st.diff.note);
        assert_eq!(st.undo.len(), undo_before + 1);
        let (tp_, tn_) = (&pcb.tracks[tracks0], &pcb.tracks[tracks0 + 1]);
        assert_eq!((tp_.net, tn_.net), (p, n));
        let (width, gap) = (st.diff.width / 1e6, st.diff.gap / 1e6);
        assert!(
            (width - 0.2).abs() < 1e-6 && (gap - 0.2).abs() < 1e-6,
            "DiffPairsRouting rule: width {width}, gap {gap}"
        );

        // The two tracks run at the pair's centre spacing, width + gap apart, along the piece.
        let (a, b) = (pf(tp_.points[tp_.points.len() - 1]), pf(tn_.points[tn_.points.len() - 1]));
        assert!((dist(a, b) / 1e6 - (width + gap)).abs() < 1e-3, "centre spacing {}", dist(a, b) / 1e6);
        assert!((min_gap(&pcb, p, n) - gap).abs() < 0.01, "copper gap {}", min_gap(&pcb, p, n));

        // Finish on the target pair at y = 30: the route joins the leg ends to the pad ends with route_pair.
        click(&mut pcb, &mut st, Pos2::new(9.8, 30.0), Pos2::new(9.8, 30.0), 0.05, &mut changed);
        assert_eq!(st.diff.pair, None, "the route ends on the target: {:?}", st.diff.note);
        assert!(pcb.tracks.len() >= tracks0 + 4, "the finish adds the pair's tracks");
        let check = crate::route::diffpair2::check_pair(&pcb, &pcb.diff_pairs[0]);
        assert!(check.gap_violations.is_empty(), "{:?}", check.gap_violations);
        assert!(changed);
    }

    #[test]
    fn a_corner_keeps_the_pair_gap_and_is_one_undo_step_per_click() {
        let (mut pcb, p, n) = board();
        let mut st = PcbState::new();
        let mut changed = false;
        click(&mut pcb, &mut st, Pos2::new(9.8, 10.0), Pos2::new(9.8, 10.0), 0.05, &mut changed);
        click(&mut pcb, &mut st, Pos2::new(10.0, 20.0), Pos2::new(10.0, 20.0), 0.05, &mut changed);
        let undo = st.undo.len();
        // A 90 degree turn east, as the corner of the next piece.
        click(&mut pcb, &mut st, Pos2::new(14.0, 20.0), Pos2::new(14.0, 20.0), 0.05, &mut changed);
        assert_eq!(st.undo.len(), undo + 1);
        assert_eq!(st.diff.pair, Some(0), "the route goes on after a click: {:?}", st.diff.note);
        // The joint is mitred: the P and N copper keeps the gap through the corner.
        let gap = min_gap(&pcb, p, n);
        assert!(gap > 0.2 - 0.01, "gap {gap}");
        // A click on the last point of the route does nothing but say so.
        click(&mut pcb, &mut st, Pos2::new(14.0, 20.0), Pos2::new(14.0, 20.0), 0.05, &mut changed);
        assert!(st.diff.note.is_some());
        assert_eq!(st.undo.len(), undo + 1);
    }

    #[test]
    fn a_click_on_a_net_outside_a_pair_is_refused_with_a_message() {
        let (mut pcb, _, _) = board();
        let x = pcb.add_net("SIG", NetClass::DEFAULT);
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![pt(30.0, 0.0), pt(30.0, 10.0)],
            net: x,
        });
        let mut st = PcbState::new();
        let mut changed = false;
        let tracks = pcb.tracks.len();
        click(&mut pcb, &mut st, Pos2::new(30.0, 10.0), Pos2::new(30.0, 10.0), 0.05, &mut changed);
        assert_eq!(st.diff.pair, None);
        assert_eq!(st.diff.note.as_deref(), Some("Net SIG is not part of a differential pair"));
        assert_eq!(pcb.tracks.len(), tracks);
        assert!(!changed);
    }
}
