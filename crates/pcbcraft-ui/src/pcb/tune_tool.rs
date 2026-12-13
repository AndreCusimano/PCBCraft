//! Interactive length tuning (`PcbTool::Tune`) and interactive differential pair length tuning
//! (`PcbTool::DiffTune`) of the board editor.
//!
//! The first click on a track of a net picks the net and its target length (the length group's
//! target, else the longest net of its group, else the current length plus 10%; the Properties
//! panel edits the target, the amplitude, the spacing and the style). Moving the cursor along a
//! track of the net previews the bumps on the segment under the cursor; a click on a track of the
//! net commits them as one undo step. The label near the cursor shows the length, the target and the
//! remaining delta (green within `TUNE_ACCEPT_MM`).
//!
//! Accordion bumps are `board::length::meander` on the segment under the cursor. Trombone and
//! Sawtooth use `board::length::tune_to` on the whole net (its bumps go where they fit, the clearance
//! is checked there).
//!
//! Differential pairs have two modes (`TuneCtx::coupled`, the "Mode" option):
//! - Coupled (default): the coupled run of both legs under the cursor gets one accordion on its centre
//!   line, offset to both tracks (`board::length::meander_pair`), so the pair keeps its spacing. The
//!   pair's average length reaches the target; the skew is kept (use Skew for it).
//! - Skew: the shorter leg is extended to the pair's target with bumps on the segment nearest the
//!   cursor (skew compensation on one net); the coupling of the pair is broken where those bumps are.

use super::edit::push_undo;
use super::route_tool::pick_item;
use super::{PcbSel, PcbState};
use crate::board::length::{meander, meander_pair, net_length, tune_to, TuneSpec, TuneStyle, TuneTarget, TUNE_ACCEPT_MM, TUNE_EPS_MM};
use crate::model::*;
use crate::route::diffpair2::{pair_geom, pair_skew_mm};
use crate::sheet::{p2, seg_dist};
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2};

/// How far (mm) the cursor may be from a track for its segment to be the one bumped.
const PICK_MM: f32 = 2.0;
/// Relative tolerance of the partner's spacing to the pair's centre-to-centre spacing (10 %).
const PARTNER_TOL: f64 = 0.1;
/// Message when the cursor is not on a coupled run of the pair.
const NO_COUPLED: &str = "No coupled segment of the pair here";

/// The tuning in progress (`PcbState::tune`): the net (or the pair) and the bump settings.
#[derive(Clone, Debug)]
pub struct TuneCtx {
    /// The net being tuned (for a pair: its P net, see `pair`).
    pub net: NetId,
    /// Index of the pair in `Pcb::diff_pairs` for the differential tuning; None for a single net.
    pub pair: Option<usize>,
    /// The target length in mm; None means the default of the net (or pair) when it was picked.
    pub target: Option<f64>,
    /// Largest bump height in mm.
    pub amplitude: f32,
    /// Flat top length of a bump in mm (the bump width).
    pub spacing: f32,
    pub style: TuneStyle,
    /// Differential pairs: true for the coupled bumps of both legs (default), false for the skew
    /// tuning of the shorter leg. Ignored for a single net.
    pub coupled: bool,
    /// Why the last click did nothing (shown on the canvas until the next click).
    pub note: Option<String>,
}

impl Default for TuneCtx {
    fn default() -> Self {
        TuneCtx {
            net: NetId::NONE,
            pair: None,
            target: None,
            amplitude: 1.0,
            spacing: 0.4,
            style: TuneStyle::Accordion,
            coupled: true,
            note: None,
        }
    }
}

/// Length of a polyline in mm.
fn poly_len(pts: &[Pt]) -> f64 {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (pt_mm(w[0]), pt_mm(w[1]));
            (((b[0] - a[0]) as f64).powi(2) + ((b[1] - a[1]) as f64).powi(2)).sqrt()
        })
        .sum()
}

/// The default target of a single net: its length group's target (or the longest net of the group,
/// when that is longer than the net), else the current length plus 10%.
pub fn default_target(pcb: &Pcb, net: NetId) -> f64 {
    let cur = net_length(pcb, net);
    if let Some(g) = pcb.length_groups.iter().find(|g| g.nets.contains(&net)) {
        if g.target_mm > 0.0 {
            return g.target_mm;
        }
        let longest = g.nets.iter().map(|&n| net_length(pcb, n)).fold(0.0, f64::max);
        if longest > cur + TUNE_EPS_MM {
            return longest;
        }
    }
    cur * 1.1
}

/// The default target of a pair: its length group's target, else the longer leg (the shorter one
/// is extended to match it).
pub fn default_pair_target(pcb: &Pcb, pi: usize) -> f64 {
    let dp = &pcb.diff_pairs[pi];
    if let Some(g) = pcb
        .length_groups
        .iter()
        .find(|g| g.nets.contains(&dp.positive) || g.nets.contains(&dp.negative))
    {
        if g.target_mm > 0.0 {
            return g.target_mm;
        }
    }
    net_length(pcb, dp.positive).max(net_length(pcb, dp.negative))
}

/// The default target of a pair in Coupled mode: its length group's target, else the longer leg plus
/// 10 % (the coupled bumps add the same length to both legs).
pub fn default_coupled_target(pcb: &Pcb, pi: usize) -> f64 {
    let dp = &pcb.diff_pairs[pi];
    match pcb
        .length_groups
        .iter()
        .find(|g| g.nets.contains(&dp.positive) || g.nets.contains(&dp.negative))
    {
        Some(g) if g.target_mm > 0.0 => g.target_mm,
        _ => net_length(pcb, dp.positive).max(net_length(pcb, dp.negative)) * 1.1,
    }
}

/// The default pair target of the mode: Coupled (`coupled`) or Skew.
pub fn pair_default_target(pcb: &Pcb, pi: usize, coupled: bool) -> f64 {
    if coupled {
        default_coupled_target(pcb, pi)
    } else {
        default_pair_target(pcb, pi)
    }
}

/// The leg a differential tuning lengthens: the shorter net of the pair (P on a tie).
pub fn shorter_leg(pcb: &Pcb, pi: usize) -> NetId {
    let dp = &pcb.diff_pairs[pi];
    if net_length(pcb, dp.negative) < net_length(pcb, dp.positive) {
        dp.negative
    } else {
        dp.positive
    }
}

/// The segment of `net` nearest to `at` within `PICK_MM`: (distance mm, track, segment).
fn nearest_seg_d(pcb: &Pcb, net: NetId, at: Pos2) -> Option<(f32, usize, usize)> {
    let mut best: Option<(f32, usize, usize)> = None;
    for (ti, t) in pcb.tracks.iter().enumerate().filter(|(_, t)| t.net == net) {
        for si in 0..t.points.len().saturating_sub(1) {
            let (a, b) = (p2(pt_mm(t.points[si])), p2(pt_mm(t.points[si + 1])));
            let d = seg_dist(at, a, b);
            if d <= PICK_MM && best.is_none_or(|(bd, _, _)| d < bd) {
                best = Some((d, ti, si));
            }
        }
    }
    best
}

/// The segment of `net` nearest to `at` within `PICK_MM`: (track, segment).
fn nearest_seg(pcb: &Pcb, net: NetId, at: Pos2) -> Option<(usize, usize)> {
    nearest_seg_d(pcb, net, at).map(|(_, t, s)| (t, s))
}

/// The track of `net` on `layer` that has a segment parallel to `a`-`b` (the own segment, mm) at
/// `c2c` (within `PARTNER_TOL`), in the same direction and overlapping it, nearest to `at`.
/// `meander_pair` picks the segments itself; this only finds the partner's track.
fn partner_track(pcb: &Pcb, net: NetId, layer: Layer, a: [f32; 2], b: [f32; 2], c2c: f64, at: Pos2) -> Option<usize> {
    let (ax, ay) = (a[0] as f64, a[1] as f64);
    let (dx, dy) = (b[0] as f64 - ax, b[1] as f64 - ay);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let across = |q: [f32; 2]| ((q[0] as f64 - ax) * -uy + (q[1] as f64 - ay) * ux).abs();
    let along = |q: [f32; 2]| (q[0] as f64 - ax) * ux + (q[1] as f64 - ay) * uy;
    let near_c2c = |d: f64| (d - c2c).abs() <= PARTNER_TOL * c2c;
    let mut best: Option<(f32, usize)> = None;
    for (ti, t) in pcb.tracks.iter().enumerate().filter(|(_, t)| t.net == net && t.layer == layer) {
        for w in t.points.windows(2) {
            let (q0, q1) = (pt_mm(w[0]), pt_mm(w[1]));
            if along(q1) <= along(q0) || !(near_c2c(across(q0)) && near_c2c(across(q1))) {
                continue;
            }
            let overlap = along(q1).min(len) - along(q0).max(0.0);
            if overlap <= 0.0 {
                continue;
            }
            let d = seg_dist(at, p2(q0), p2(q1));
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, ti));
            }
        }
    }
    best.map(|(_, ti)| ti)
}

/// The Coupled-mode tuning of the pair `ctx.pair` under the cursor: the nearest segment of either leg
/// and the parallel segment of the other leg at the pair spacing make the coupled run. The average
/// length of the two legs reaches the target; both tracks change.
fn preview_coupled(pcb: &Pcb, ctx: &TuneCtx, cursor: Pos2) -> Result<Preview, String> {
    let pi = ctx.pair.ok_or("pick a pair first")?;
    let dp = pcb.diff_pairs.get(pi).ok_or("pick a pair first")?;
    let (p, n) = (dp.positive, dp.negative);
    let target = ctx.target.unwrap_or_else(|| default_coupled_target(pcb, pi));
    let (lp, ln) = (net_length(pcb, p), net_length(pcb, n));
    let avg = (lp + ln) / 2.0;
    let mut out = Preview {
        before: avg,
        after: avg,
        target,
        legs: Some([(lp, lp), (ln, ln)]),
        ..Default::default()
    };
    let extra = target - avg;
    if extra.abs() <= TUNE_EPS_MM {
        return Ok(out);
    }
    if extra < 0.0 {
        return Err(format!("the pair averages {avg:.3} mm, already longer than the target {target:.3} mm"));
    }
    let own = match (nearest_seg_d(pcb, p, cursor), nearest_seg_d(pcb, n, cursor)) {
        (Some(a), Some(b)) if a.0 <= b.0 => (p, a),
        (Some(a), None) => (p, a),
        (_, Some(b)) => (n, b),
        (None, None) => return Err(NO_COUPLED.into()),
    };
    let (own_net, (_, ti, si)) = own;
    let partner_net = if own_net == p { n } else { p };
    let layer = pcb.tracks[ti].layer;
    let geom = pair_geom(pcb, dp, layer);
    let c2c = geom.width + geom.gap;
    let seg = &pcb.tracks[ti].points[si..si + 2];
    let tj = partner_track(pcb, partner_net, layer, pt_mm(seg[0]), pt_mm(seg[1]), c2c.mm64(), cursor).ok_or(NO_COUPLED)?;
    let (tp, tn) = if own_net == p { (ti, tj) } else { (tj, ti) };
    let amp = Nm::from_mm(ctx.amplitude as f64);
    let spacing = Nm::from_mm(ctx.spacing as f64);
    let at = pt_from_mm_f32([cursor.x, cursor.y]);
    let (new_p, new_n) = meander_pair(&pcb.tracks[tp].points, &pcb.tracks[tn].points, extra, amp, spacing, c2c, Some(at))
        .ok_or("the bumps do not fit on this coupled run: try a longer parallel run, a smaller amplitude or spacing")?;
    let dl_p = poly_len(&new_p) - poly_len(&pcb.tracks[tp].points);
    let dl_n = poly_len(&new_n) - poly_len(&pcb.tracks[tn].points);
    out.after = avg + (dl_p + dl_n) / 2.0;
    out.legs = Some([(lp, lp + dl_p), (ln, ln + dl_n)]);
    out.changed = vec![(tp, new_p), (tn, new_n)];
    Ok(out)
}

/// What a tuning would change: the tracks replaced (index and new points), the tracks added, and the
/// length of the leg before and after, with its target.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub changed: Vec<(usize, Vec<Pt>)>,
    pub added: Vec<Track>,
    /// Coupled mode: the length (before, after) of the P and of the N leg, mm.
    pub legs: Option<[(f64, f64); 2]>,
    /// The length (mm) of the leg (or the average of the two legs in Coupled mode) before and after.
    pub before: f64,
    pub after: f64,
    pub target: f64,
}

impl Preview {
    /// Length still to add (mm); negative when the leg is longer than the target.
    pub fn remaining(&self) -> f64 {
        self.target - self.after
    }
}

/// The tuning the cursor gives: the bumps on the segment under it (accordion), or the whole-net
/// `tune_to` (trombone, sawtooth). `pair` tunes the shorter leg of the pair (`ctx.pair`).
pub fn preview(pcb: &Pcb, ctx: &TuneCtx, cursor: Pos2, pair: bool) -> Result<Preview, String> {
    if pair && ctx.coupled {
        return preview_coupled(pcb, ctx, cursor);
    }
    let leg = if pair {
        let pi = ctx.pair.ok_or("pick a pair first")?;
        shorter_leg(pcb, pi)
    } else {
        ctx.net
    };
    if leg.is_none() {
        return Err("click a track of a net first".into());
    }
    let name = pcb.net(leg).map_or(String::new(), |n| n.name.clone());
    let target = ctx.target.unwrap_or_else(|| match ctx.pair {
        Some(pi) if pair => default_pair_target(pcb, pi),
        _ => default_target(pcb, leg),
    });
    let cur = net_length(pcb, leg);
    let mut out = Preview {
        before: cur,
        after: cur,
        target,
        ..Default::default()
    };
    let extra = target - cur;
    if extra.abs() <= TUNE_EPS_MM {
        return Ok(out);
    }
    if extra < 0.0 {
        return Err(format!("{name} is {cur:.3} mm, already longer than the target {target:.3} mm"));
    }
    let amp = Nm::from_mm(ctx.amplitude as f64);
    let spacing = Nm::from_mm(ctx.spacing as f64);
    match ctx.style {
        TuneStyle::Accordion => {
            let (ti, si) = nearest_seg(pcb, leg, cursor).ok_or("move the cursor along a track of the net")?;
            let pts = &pcb.tracks[ti].points;
            let bumped = meander(&pts[si..si + 2], extra, amp, spacing);
            if bumped.len() <= 2 {
                return Err("the bumps do not fit on this segment: try a longer segment, a smaller amplitude or spacing".into());
            }
            let mut new = pts[..si].to_vec();
            new.extend(bumped);
            new.extend_from_slice(&pts[si + 2..]);
            out.after = cur + poly_len(&new) - poly_len(pts);
            out.changed.push((ti, new));
        }
        TuneStyle::Trombone | TuneStyle::Sawtooth => {
            let spec = TuneSpec {
                style: ctx.style,
                amplitude: amp,
                spacing,
                min_radius: Nm::ZERO,
            };
            let mut q = pcb.clone();
            tune_to(&mut q, TuneTarget::Net(leg), target, &spec)?;
            for (i, t) in q.tracks.iter().enumerate() {
                match pcb.tracks.get(i) {
                    Some(old) if old.points != t.points => out.changed.push((i, t.points.clone())),
                    None => out.added.push(t.clone()),
                    _ => {}
                }
            }
            out.after = net_length(&q, leg);
        }
    }
    Ok(out)
}

/// Commits the bumps the cursor gives (see `preview`) as one undo step.
pub fn commit(pcb: &mut Pcb, st: &mut PcbState, cursor: Pos2, pair: bool, changed: &mut bool) -> Result<(), String> {
    let pv = preview(pcb, &st.tune, cursor, pair)?;
    if pv.changed.is_empty() && pv.added.is_empty() {
        return Err("already at the target length".into());
    }
    push_undo(pcb, st);
    let first_changed = pv.changed.first().map(|c| c.0);
    for (i, pts) in pv.changed {
        pcb.tracks[i].points = pts;
    }
    let n_before = pcb.tracks.len();
    pcb.tracks.extend(pv.added);
    st.sel = match first_changed {
        Some(t) => PcbSel::Track(t),
        None if pcb.tracks.len() > n_before => PcbSel::Track(pcb.tracks.len() - 1),
        None => st.sel,
    };
    *changed = true;
    Ok(())
}

/// Clears the pick (Esc or right-click while the tuning tool runs): the next click picks again.
pub fn clear(st: &mut PcbState) {
    st.tune = TuneCtx {
        amplitude: st.tune.amplitude,
        spacing: st.tune.spacing,
        style: st.tune.style,
        coupled: st.tune.coupled,
        ..TuneCtx::default()
    };
}

/// Test fixture: a pair DP/DN of two parallel straight tracks at the pair spacing (DN is 4 mm shorter), the
/// DiffTune tool picks the pair in Coupled mode and the cursor is on the DN track over the coupled run. `commit`
/// also clicks there, so the coupled bumps are in the board. Returns that cursor point.
#[cfg(test)]
fn demo_setup(pcb: &mut Pcb, st: &mut PcbState, commit: bool) -> Pos2 {
    let p = pcb.add_net("DP", NetClass::DEFAULT);
    let n = pcb.add_net("DN", NetClass::DEFAULT);
    pcb.diff_pairs.push(DiffPair {
        name: "USB".into(),
        positive: p,
        negative: n,
    });
    let dp = pcb.diff_pairs[0].clone();
    let geom = pair_geom(pcb, &dp, Layer::Top);
    let (w, c2c) = (geom.width, geom.width + geom.gap);
    let pts = |v: &[(f64, f64)]| -> Vec<Pt> { v.iter().map(|&(x, y)| [Nm::from_mm(x), Nm::from_mm(y)]).collect() };
    let y_p = 60.0;
    let y_n = y_p + c2c.mm64();
    pcb.tracks.push(Track {
        locked: false,
        layer: Layer::Top,
        width: w,
        points: pts(&[(12.0, y_p), (52.0, y_p)]),
        net: p,
    });
    pcb.tracks.push(Track {
        locked: false,
        layer: Layer::Top,
        width: w,
        points: pts(&[(12.0, y_n), (48.0, y_n)]),
        net: n,
    });
    st.tool = super::PcbTool::DiffTune;
    st.tune = TuneCtx {
        amplitude: 1.0,
        spacing: 0.6,
        ..TuneCtx::default()
    };
    let at = Pos2::new(20.0, y_n as f32);
    let mut changed = false;
    click(pcb, st, at, 0.1, true, &mut changed);
    if commit {
        click(pcb, st, at, 0.1, true, &mut changed);
    }
    at
}

/// Starts a pick: the net (or pair) of the track under the cursor, with its default target.
fn pick(pcb: &Pcb, st: &mut PcbState, net: NetId, pair: Option<usize>) {
    let target = match pair {
        Some(pi) => pair_default_target(pcb, pi, st.tune.coupled),
        None => default_target(pcb, net),
    };
    st.tune = TuneCtx {
        net,
        pair,
        target: Some(target),
        amplitude: st.tune.amplitude,
        spacing: st.tune.spacing,
        style: st.tune.style,
        coupled: st.tune.coupled,
        ..TuneCtx::default()
    };
}

/// A click with the Tune (`pair` false) or DiffTune (`pair` true) tool. The first click on a track
/// picks the net (pair); a click on a track of the picked net commits the bumps under the cursor.
pub(super) fn click(pcb: &mut Pcb, st: &mut PcbState, w: Pos2, tol: f32, pair: bool, changed: &mut bool) {
    st.tune.note = None;
    let Some(h) = pick_item(pcb, w, tol, false) else {
        st.tune.note = Some("click a track of a net".into());
        return;
    };
    let BoardItem::TrackSeg { .. } = h.item else {
        st.tune.note = Some("click a track of a net".into());
        return;
    };
    let net = h.net;
    if net.is_none() {
        st.tune.note = Some("this track has no net".into());
        return;
    }
    if !pair {
        if st.tune.net == net && st.tune.pair.is_none() {
            if let Err(e) = commit(pcb, st, w, false, changed) {
                st.tune.note = Some(e);
            }
        } else {
            pick(pcb, st, net, None);
        }
        return;
    }
    let Some(pi) = super::diff_tool::pair_of(pcb, net) else {
        st.tune.note = Some(format!(
            "Net {} is not part of a differential pair",
            pcb.net(net).map_or(String::new(), |n| n.name.clone())
        ));
        return;
    };
    if st.tune.pair == Some(pi) {
        if let Err(e) = commit(pcb, st, w, true, changed) {
            st.tune.note = Some(e);
        }
    } else {
        pick(pcb, st, pcb.diff_pairs[pi].positive, Some(pi));
    }
}

/// The label drawn near the cursor: the length, the target and the remaining delta (green within
/// tolerance); a note or the reason the preview is empty otherwise.
pub fn label(pcb: &Pcb, ctx: &TuneCtx, pair: bool, cursor: Option<Pos2>) -> (String, Color32) {
    let grey = Color32::from_rgb(0xe0, 0xf0, 0xff);
    let green = Color32::from_rgb(0x60, 0xe0, 0x60);
    let amber = Color32::from_rgb(0xff, 0xc0, 0x40);
    if let Some(n) = &ctx.note {
        return (n.clone(), amber);
    }
    if ctx.net.is_none() {
        return (
            if pair {
                "Click a track of a differential pair net".into()
            } else {
                "Click a track of a net".into()
            },
            grey,
        );
    }
    let name = pcb.net(ctx.net).map_or(String::new(), |n| n.name.clone());
    let coupled = pair && ctx.coupled && ctx.pair.is_some();
    let head = match (pair, ctx.pair) {
        (true, Some(pi)) if coupled => format!("Pair {} (coupled)", pcb.diff_pairs[pi].name),
        (true, Some(pi)) => format!(
            "Pair {} (tuning {})",
            pcb.diff_pairs[pi].name,
            pcb.net(shorter_leg(pcb, pi)).map_or(String::new(), |n| n.name.clone())
        ),
        _ => format!("Net {name}"),
    };
    match cursor.map(|c| preview(pcb, ctx, c, pair)) {
        Some(Ok(pv)) if coupled => {
            let [(p0, p1), (n0, n1)] = pv.legs.unwrap_or([(pv.before, pv.before), (pv.before, pv.before)]);
            let rem = pv.remaining();
            let col = if rem.abs() <= TUNE_ACCEPT_MM { green } else { grey };
            let skew = (p1 - n1).abs();
            (
                format!(
                    "{head}: P {p0:.3} -> {p1:.3} mm, N {n0:.3} -> {n1:.3} mm, target {:.3} mm, skew {skew:.3} mm",
                    pv.target
                ),
                col,
            )
        }
        Some(Ok(pv)) => {
            let rem = pv.remaining();
            let col = if rem.abs() <= TUNE_ACCEPT_MM { green } else { grey };
            (
                format!("{head}: length {:.3} mm, target {:.3} mm, remaining {:+.3} mm", pv.before, pv.target, rem),
                col,
            )
        }
        Some(Err(e)) if coupled => (format!("{head}: {e}"), amber),
        Some(Err(e)) => {
            let cur = if pair {
                ctx.pair.map_or(0.0, |pi| net_length(pcb, shorter_leg(pcb, pi)))
            } else {
                net_length(pcb, ctx.net)
            };
            (format!("{head}: {e} (length {cur:.3} mm)"), amber)
        }
        None => (head, grey),
    }
}

/// Draws the tuning: the nets' tracks lightly, the bumps the cursor gives, and the label.
pub(super) fn draw_preview(p: &Painter, pv: &super::PView, pcb: &Pcb, st: &PcbState, cursor: Option<Pos2>, pair: bool) {
    let ctx = &st.tune;
    let hl = Color32::from_rgb(0xff, 0xd8, 0x40);
    let nets: Vec<NetId> = match (pair, ctx.pair) {
        (true, Some(pi)) => vec![pcb.diff_pairs[pi].positive, pcb.diff_pairs[pi].negative],
        _ => vec![ctx.net],
    };
    if !ctx.net.is_none() {
        for t in pcb.tracks.iter().filter(|t| nets.contains(&t.net)) {
            let pts: Vec<Pos2> = t.points.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
            if pts.len() >= 2 {
                crate::ui_kit::thick_polyline(p, &pts, (t.width.mm() * pv.z()).max(1.5), hl.gamma_multiply(0.35));
            }
        }
    }
    if let (Some(c), false) = (cursor, ctx.net.is_none()) {
        if let Ok(pr) = preview(pcb, ctx, c, pair) {
            let col = Color32::from_rgb(0xff, 0xa0, 0x30);
            for (i, pts) in pr
                .changed
                .iter()
                .map(|(i, p)| (*i, p.clone()))
                .chain(pr.added.iter().enumerate().map(|(k, t)| (usize::MAX - k, t.points.clone())))
            {
                let width = pcb.tracks.get(i).map_or(0.25, |t| t.width.mm());
                let screen: Vec<Pos2> = pts.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
                if screen.len() >= 2 {
                    crate::ui_kit::thick_polyline(p, &screen, (width * pv.z()).max(1.5), col);
                }
            }
        }
    }
    let (text, col) = label(pcb, ctx, pair, cursor);
    let clip = p.clip_rect();
    p.text(
        clip.min + eframe::egui::vec2(10.0, 10.0),
        Align2::LEFT_TOP,
        text.clone(),
        FontId::proportional(12.0),
        col,
    );
    if let Some(c) = cursor {
        p.text(
            pv.s(c) + eframe::egui::vec2(14.0, -14.0),
            Align2::LEFT_BOTTOM,
            text,
            FontId::proportional(12.0),
            col,
        );
    }
}

/// The Properties rows of the tuning, shown while a tuning tool is active: the target (mm), the
/// amplitude, the spacing and the style. The target edits set `TuneCtx::target`.
pub fn options_ui(ui: &mut eframe::egui::Ui, pcb: &Pcb, st: &mut PcbState, pair: bool) {
    use crate::ui_kit;
    use eframe::egui::DragValue;
    ui.label(ui_kit::bold_text(if pair { "Diff Pair Length Tuning" } else { "Length Tuning" }));
    let shown = st.tune.target.unwrap_or_else(|| match (pair, st.tune.pair) {
        (true, Some(pi)) => pair_default_target(pcb, pi, st.tune.coupled),
        _ if !st.tune.net.is_none() => default_target(pcb, st.tune.net),
        _ => 0.0,
    });
    let mut target = shown;
    ui_kit::prop_row(ui, "Target Length", |ui| {
        ui.add(DragValue::new(&mut target).speed(0.05).range(0.1..=100_000.0).suffix(" mm"));
    });
    if (target - shown).abs() > 1e-9 {
        st.tune.target = Some(target);
    }
    ui_kit::prop_row(ui, "Amplitude", |ui| {
        ui.add(DragValue::new(&mut st.tune.amplitude).speed(0.01).range(0.05..=10.0).suffix(" mm"));
    });
    ui_kit::prop_row(ui, "Spacing", |ui| {
        ui.add(DragValue::new(&mut st.tune.spacing).speed(0.01).range(0.05..=10.0).suffix(" mm"));
    });
    ui_kit::prop_row(ui, "Style", |ui| {
        let name = |s: TuneStyle| match s {
            TuneStyle::Accordion => "Accordion",
            TuneStyle::Trombone => "Trombone",
            TuneStyle::Sawtooth => "Sawtooth",
        };
        crate::ui_kit::combo(ui, "tune_style", name(st.tune.style), crate::ui_kit::ComboW::Medium, |ui| {
            for s in [TuneStyle::Accordion, TuneStyle::Trombone, TuneStyle::Sawtooth] {
                ui.selectable_value(&mut st.tune.style, s, name(s));
            }
        });
    });
    if pair {
        let mut coupled = st.tune.coupled;
        ui_kit::prop_row(ui, "Mode", |ui| {
            let name = |c: bool| if c { "Coupled" } else { "Skew" };
            crate::ui_kit::combo(ui, "tune_pair_mode", name(coupled), crate::ui_kit::ComboW::Medium, |ui| {
                for c in [true, false] {
                    ui.selectable_value(&mut coupled, c, name(c));
                }
            });
        });
        if coupled != st.tune.coupled {
            // The target of the other mode is its own default (a picked target is replaced).
            st.tune.coupled = coupled;
            st.tune.target = None;
        }
        if let Some(pi) = st.tune.pair {
            let skew = pcb.diff_pairs.get(pi).map_or(0.0, |dp| pair_skew_mm(pcb, dp));
            if st.tune.coupled {
                ui.weak(format!("Skew {skew:.3} mm is kept: both legs get the same bumps. Use Skew mode to remove it."));
            } else {
                ui.weak(format!("Skew {skew:.3} mm. The shorter leg is lengthened."));
            }
        }
    }
    ui.weak("Click a track to pick the net, then click a track again to add bumps under the cursor.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiffPair, NetClass};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(pcb: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.2),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
    }

    /// The point at the middle of a track's first segment, in mm.
    fn mid_of(pcb: &Pcb, ti: usize) -> Pos2 {
        let (a, b) = (pcb.tracks[ti].points[0], pcb.tracks[ti].points[1]);
        let (a, b) = (pt_mm(a), pt_mm(b));
        Pos2::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0)
    }

    #[test]
    fn tuning_a_net_to_its_target_lengthens_it_to_within_tolerance() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("CLK", NetClass::DEFAULT);
        track(&mut pcb, n, Layer::Top, &[(10.0, 10.0), (30.0, 10.0)]);
        let target = 22.0;
        let mut st = PcbState::new();
        st.tune = TuneCtx {
            net: n,
            target: Some(target),
            ..TuneCtx::default()
        };
        assert!((net_length(&pcb, n) - 20.0).abs() < 1e-6);

        // The preview at the cursor shows the bumps; the commit makes one undo step.
        let at = mid_of(&pcb, 0);
        let pv = preview(&pcb, &st.tune, at, false).expect("the bumps fit on a 20 mm track");
        assert!((pv.after - target).abs() < TUNE_ACCEPT_MM, "preview length {}", pv.after);
        let mut changed = false;
        commit(&mut pcb, &mut st, at, false, &mut changed).unwrap();
        assert!(changed);
        assert_eq!(st.undo.len(), 1);
        let len = net_length(&pcb, n);
        assert!((len - target).abs() < TUNE_ACCEPT_MM, "length {len} target {target}");
        assert!(len > 20.0);
        // Within tolerance now: a further commit has nothing to add.
        assert!(preview(&pcb, &st.tune, at, false).unwrap().remaining().abs() < TUNE_ACCEPT_MM);
    }

    #[test]
    fn the_default_target_is_the_group_target_then_the_longest_net_then_plus_ten_percent() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        track(&mut pcb, a, Layer::Top, &[(0.0, 0.0), (10.0, 0.0)]);
        track(&mut pcb, b, Layer::Top, &[(0.0, 5.0), (14.0, 5.0)]);
        track(&mut pcb, c, Layer::Top, &[(0.0, 9.0), (5.0, 9.0)]);
        assert!((default_target(&pcb, c) - 5.5).abs() < 1e-6, "no group: +10%");
        pcb.length_groups.push(LengthGroup {
            name: "G".into(),
            nets: vec![a, b],
            target_mm: 0.0,
        });
        assert!((default_target(&pcb, a) - 14.0).abs() < 1e-6, "the longest of the group");
        pcb.length_groups[0].target_mm = 16.0;
        assert!((default_target(&pcb, a) - 16.0).abs() < 1e-6, "the group's target");
    }

    #[test]
    fn differential_tuning_reduces_the_skew_by_lengthening_the_shorter_leg() {
        let mut pcb = Pcb::default();
        let p = pcb.add_net("DP", NetClass::DEFAULT);
        let n = pcb.add_net("DN", NetClass::DEFAULT);
        track(&mut pcb, p, Layer::Top, &[(10.0, 10.0), (30.0, 10.0)]);
        track(&mut pcb, n, Layer::Top, &[(10.0, 12.0), (25.0, 12.0)]);
        pcb.diff_pairs.push(DiffPair {
            name: "USB".into(),
            positive: p,
            negative: n,
        });
        assert!((pcb.diff_pairs.len() == 1) && (crate::route::diffpair2::pair_skew_mm(&pcb, &pcb.diff_pairs[0]) - 5.0).abs() < 1e-6);

        let mut st = PcbState::new();
        // Skew mode (the Coupled default is off here).
        st.tune = TuneCtx {
            net: p,
            pair: Some(0),
            target: Some(default_pair_target(&pcb, 0)),
            coupled: false,
            ..TuneCtx::default()
        };
        assert_eq!(shorter_leg(&pcb, 0), n);
        // The track of the shorter leg (N) under the cursor.
        let at = mid_of(&pcb, 1);
        let mut changed = false;
        commit(&mut pcb, &mut st, at, true, &mut changed).unwrap();
        let skew = crate::route::diffpair2::pair_skew_mm(&pcb, &pcb.diff_pairs[0]);
        assert!(skew < TUNE_ACCEPT_MM, "skew {skew} mm");
        assert_eq!(pcb.tracks[0].points, vec![pt(10.0, 10.0), pt(30.0, 10.0)], "the longer leg is not touched");
    }

    #[test]
    fn coupled_tool_commit_on_the_demo_pair_keeps_the_gap_and_undoes_in_one_step() {
        let mut pcb = Pcb::default();
        let mut st = PcbState::new();
        let at = demo_setup(&mut pcb, &mut st, false);
        let before: Vec<Vec<Pt>> = pcb.tracks.iter().map(|t| t.points.clone()).collect();
        let (lp0, ln0) = (net_length(&pcb, pcb.diff_pairs[0].positive), net_length(&pcb, pcb.diff_pairs[0].negative));
        assert!(st.undo.is_empty(), "the demo pick does not change the board");

        let mut changed = false;
        commit(&mut pcb, &mut st, at, true, &mut changed).expect("the coupled bumps fit on the demo run");
        assert!(changed);
        assert_eq!(st.undo.len(), 1, "one undo step for both tracks");
        let dp = pcb.diff_pairs[0].clone();
        let (lp1, ln1) = (net_length(&pcb, dp.positive), net_length(&pcb, dp.negative));
        assert!(lp1 > lp0 + 0.5 && ln1 > ln0 + 0.5, "both legs longer: {lp0}->{lp1}, {ln0}->{ln1}");
        let target = lp0.max(ln0) * 1.1;
        assert!(
            ((lp1 + ln1) / 2.0 - target).abs() < 0.05,
            "average {} reaches the target {target}",
            (lp1 + ln1) / 2.0
        );
        let check = crate::route::diffpair2::check_pair(&pcb, &dp);
        assert!(check.gap_violations.is_empty(), "no gap violation: {:?}", check.gap_violations);
        assert!((check.skew_mm - (lp0 - ln0).abs()).abs() < 0.05, "the skew is kept");

        // One undo restores both tracks.
        pcb = st.undo.pop().expect("undo step");
        let after_undo: Vec<Vec<Pt>> = pcb.tracks.iter().map(|t| t.points.clone()).collect();
        assert_eq!(after_undo, before);
    }

    #[test]
    fn coupled_preview_away_from_the_pair_says_no_coupled_segment() {
        let mut pcb = Pcb::default();
        let mut st = PcbState::new();
        demo_setup(&mut pcb, &mut st, false);
        let far = Pos2::new(90.0, 5.0);
        let err = preview(&pcb, &st.tune, far, true).expect_err("nothing under the cursor");
        assert_eq!(err, NO_COUPLED);
        let (text, _) = label(&pcb, &st.tune, true, Some(far));
        assert!(text.contains("No coupled segment of the pair here"), "{text}");
    }
}
