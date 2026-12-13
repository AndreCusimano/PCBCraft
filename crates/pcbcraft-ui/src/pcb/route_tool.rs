//! The Route tool of the board editor, aware of nets and rules.
//!
//! A click on a pad, via or track end starts a route on that object's net, on the current layer or
//! on the layer of an SMD pad or of the track. Its width is the preferred Width rule of the net and
//! its vias use the smallest RoutingVias size. While routing, the objects of the net that the route
//! does not reach yet (`targets`) are highlighted; a click on one of them, on a layer the route can
//! reach, ends the route there. `*`, `+` and `-` change the copper layer; while routing that places a
//! via at the current point and continues on the new layer. The way from the last point to the cursor
//! is the path `route::find_path` gives, or a 45° corner when it gives none (obstacles ignored).
//! `finish` commits the tracks and vias of the route as one undo step.
//!
//! The routing mode (`RouterMode`, Shift+R: Ignore, Walkaround, Push, Hug), the
//! route options (`RouteOptions`: remove loops, corner style, width and via size), a layer change
//! with `*` / `+` / `-`, a via that keeps the layer with `2`, Backspace takes back the last committed
//! step, and a route finishes on any pad or via of its own net. The planning of each mode is
//! `route::route_with_mode`; Push shoves through the shove of `route::shove` until H1 is wired.
//! Loops are removed on finish only when `RouteOptions::remove_loops` is on.

use super::edit::push_undo;
use super::geom::{fx, vec_mm};
use super::route::hotspot;
use super::{PcbSel, PcbState};
use crate::board::connectivity::analyze;
use crate::model::*;
use crate::route::modes::{corner_point, route_with_mode};
use crate::route::shove::shove_insert;
use crate::route::{CornerStyle, RouteRequest, RouteResult, RouterMode};
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Nm};
use eframe::egui::Pos2;

/// Distance between two points of a route that counts as the same point, in mm.
const SAME: f32 = 1e-3;
/// Grid nodes the preview's path search may expand per window (the full search allows 200 000).
const PREVIEW_SEARCH_LIMIT: usize = 8_000;
/// Grid nodes a click's path search may expand per window.
const CLICK_SEARCH_LIMIT: usize = 50_000;

/// Lowers the path search limit until dropped.
struct SearchLimitGuard(usize);

impl SearchLimitGuard {
    fn new(limit: usize) -> Self {
        SearchLimitGuard(crate::route::walk::set_search_limit(limit))
    }
}

impl Drop for SearchLimitGuard {
    fn drop(&mut self) {
        crate::route::walk::set_search_limit(self.0);
    }
}

/// What a route's width comes from (Properties panel while routing; MCP `set_router_options`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WidthSource {
    /// The preferred width of the net's Width rule (the default).
    #[default]
    Rule,
    /// The editor's preferred track width (Route Width of the General Settings).
    Preferred,
    /// `RouteOptions::custom_width`.
    Custom,
}

impl WidthSource {
    pub fn name(self) -> &'static str {
        match self {
            WidthSource::Rule => "rule",
            WidthSource::Preferred => "preferred",
            WidthSource::Custom => "custom",
        }
    }

    pub fn from_name(s: &str) -> Option<WidthSource> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rule" => Some(WidthSource::Rule),
            "preferred" => Some(WidthSource::Preferred),
            "custom" => Some(WidthSource::Custom),
            _ => None,
        }
    }
}

/// The options of the Route tool. They apply to the routes started after a change.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteOptions {
    /// Remove the loops a route makes with its own points when the route is finished.
    pub remove_loops: bool,
    pub corners: CornerStyle,
    pub width: WidthSource,
    /// The width of `WidthSource::Custom`, in mm.
    pub custom_width: f32,
    /// Via size from the smallest RoutingVias size of the rules (true), or `custom_via` (false).
    pub via_from_rule: bool,
    /// Custom via diameter and hole, in mm.
    pub custom_via: [f32; 2],
}

impl Default for RouteOptions {
    fn default() -> Self {
        RouteOptions {
            remove_loops: false,
            corners: CornerStyle::Diagonal45,
            width: WidthSource::Rule,
            custom_width: 0.25,
            via_from_rule: true,
            custom_via: [0.6, 0.3],
        }
    }
}

/// Shift+R with the Route tool: the next routing mode (the route in progress keeps its points).
pub fn cycle_mode(st: &mut PcbState) {
    set_mode(st, st.route_ctx.mode.next());
}

/// Sets the routing mode (also from the MCP tools).
pub fn set_mode(st: &mut PcbState, mode: RouterMode) {
    st.route_ctx.mode = mode;
    st.route_ctx.note = None;
}

/// An object a route can start from or end on: a pad, a via, or one track (`item` is a segment of it).
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub item: BoardItem,
    pub net: NetId,
    /// Copper layer of the object; None for through pads and vias (they are on every copper layer).
    pub layer: Option<Layer>,
    /// Where a route connects: the centre of a pad or via, or the track end or the nearest point of the track.
    pub at: Pos2,
}

/// An object of the route's net that the route does not reach yet, highlighted while routing.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// The pad, via or track (a track is named by its first segment).
    pub item: BoardItem,
    pub layer: Option<Layer>,
    /// In board millimetres: the centre of a pad or via, or the polyline of a track.
    pub shape: Vec<Pos2>,
    /// Half the size of a pad or via, or half the width of a track, in mm.
    pub radius: f32,
}

/// The parts of a route in progress that are not `PcbState::route` (its current layer's points) or
/// `PcbState::layer`. Empty when no route is running.
#[derive(Clone, Debug, Default)]
pub struct RouteCtx {
    pub net: NetId,
    pub width: Nm,
    pub via_dia: Nm,
    pub via_hole: Nm,
    pub targets: Vec<Target>,
    /// Finished pieces of the route before the current layer, each with its layer and points.
    pub done: Vec<(Layer, Vec<Pos2>)>,
    /// Vias placed so far, one where the route changed layer.
    pub vias: Vec<RouteVia>,
    /// The routing mode; kept across routes (only a tool change resets it).
    pub mode: RouterMode,
    /// The Space toggle of the straight corner (90 or 45): false runs the first leg along x (or the 45 part
    /// first), true the other way round. Kept across routes like the mode.
    pub corner_flip: bool,
    /// Why the last Push click was walked around instead of shoved (cleared by the next successful push).
    pub note: Option<String>,
    /// The committed steps of the route, the last one last; Backspace takes the last one back.
    pub history: Vec<RouteStep>,
}

/// One committed step of a route in progress (a click, a layer change or a via): the route's state
/// before it, so that Backspace can take it back.
#[derive(Clone, Debug)]
pub struct RouteStep {
    layer: Layer,
    pts: Vec<Pos2>,
    done: Vec<(Layer, Vec<Pos2>)>,
    vias: Vec<RouteVia>,
    /// The board and the undo length before the step, kept for the modes that commit copper at once.
    board: Option<Box<Pcb>>,
    undo_len: usize,
}

/// Steps kept for Backspace.
const HISTORY: usize = 500;

/// A via of the route in progress: where it is, and the two copper layers the route changed between
/// (its span is chosen when the route is committed, see `hdi::span_for`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteVia {
    pub at: Pos2,
    pub from: Layer,
    pub to: Layer,
}

/// What the route looks like with the cursor: its pieces (layer and points) and its vias.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub pieces: Vec<(Layer, Vec<Pos2>)>,
    pub vias: Vec<RouteVia>,
    /// The uncommitted part of the route: the points from the last click to the cursor (current layer).
    pub pending: Vec<Pos2>,
    /// The next segment as a ghost: from the cursor to the nearest target of the route.
    pub ghost: Option<[Pos2; 2]>,
    /// Where a via goes with `2` or a layer key: the snapped cursor, while routing.
    pub via_ghost: Option<Pos2>,
}

/// The board via of a route via: its span from the stackup (a laser pair when one covers both layers,
/// else the through span), with the route's sizes unless a laser pair sets them.
fn route_via_obj(pcb: &Pcb, v: &RouteVia, dia: Nm, hole: Nm, net: NetId) -> Via {
    let span = crate::board::hdi::choose_span(&pcb.stackup, v.from, v.to);
    let (dia, hole) = crate::board::hdi::size_for_span(pcb, span.as_ref(), dia, hole);
    let (from, to) = crate::board::hdi::span_for(&pcb.stackup, v.from, v.to);
    let mut via = Via {
        pos: pt_from_mm_f32([v.at.x, v.at.y]),
        dia,
        hole,
        net,
        from,
        to,
        ..Default::default()
    };
    // A via whose sizes and span match a template of the stack-up names it; sizes from the rule or the net class leave it Custom.
    via.template = pcb
        .stackup
        .via_template_list()
        .into_iter()
        .find(|t| super::props_via::matches_template(&via, t))
        .map(|t| t.name);
    via
}

/// Whether two route vias are the same via (same spot, same two layers in either order).
fn same_route_via(a: &RouteVia, b: &RouteVia) -> bool {
    a.at.distance(b.at) <= SAME && ((a.from == b.from && a.to == b.to) || (a.from == b.to && a.to == b.from))
}

/// Two items are the same object when they are the same, or the same track (its segments are one object).
fn same_object(a: BoardItem, b: BoardItem) -> bool {
    match (a, b) {
        (BoardItem::TrackSeg { track: x, .. }, BoardItem::TrackSeg { track: y, .. }) => x == y,
        _ => a == b,
    }
}

/// The net of a pad, track or via (`NetId::NONE` for anything else).
pub fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => pcb
            .footprints
            .get(fp)
            .and_then(|f| pcb.def_of(f).and_then(|d| d.pads.get(pad)).map(|p| pcb.pad_net(f, &p.number)))
            .unwrap_or(NetId::NONE),
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        _ => NetId::NONE,
    }
}

/// Closest point of segment a-b to w: (distance, point).
fn closest(w: Pos2, a: Pos2, b: Pos2) -> (f32, Pos2) {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 > 0.0 { ((w - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = a + ab * t;
    (w.distance(q), q)
}

/// The object under `w` (within `tol` mm): a pad first, then a via, then a track. With `track_ends`
/// a track counts only at its two ends (where a route can start); otherwise anywhere along it.
pub fn pick_item(pcb: &Pcb, w: Pos2, tol: f32, track_ends: bool) -> Option<Hit> {
    let mut best: Option<(f32, Hit)> = None;
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            let c = fx(f, vec_mm(pad.pos));
            let d = c.distance(w);
            if d <= vec_mm(pad.size).max_elem() / 2.0 + tol && best.as_ref().is_none_or(|b| d < b.0) {
                let item = BoardItem::Pad { fp: fi, pad: pi };
                best = Some((
                    d,
                    Hit {
                        item,
                        net: item_net(pcb, item),
                        layer: pcb.item_props(item).layer,
                        at: c,
                    },
                ));
            }
        }
    }
    if let Some((_, h)) = best {
        return Some(h);
    }
    for (i, v) in pcb.vias.iter().enumerate() {
        let c = p2(pt_mm(v.pos));
        let d = c.distance(w);
        if d <= v.dia.mm() / 2.0 + tol && best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((
                d,
                Hit {
                    item: BoardItem::Via(i),
                    net: v.net,
                    layer: None,
                    at: c,
                },
            ));
        }
    }
    if let Some((_, h)) = best {
        return Some(h);
    }
    for (ti, t) in pcb.tracks.iter().enumerate() {
        let pts: Vec<Pos2> = t.points.iter().map(|q| p2(pt_mm(*q))).collect();
        if pts.len() < 2 {
            continue;
        }
        let last = pts.len() - 2;
        let cands: Vec<(usize, f32, Pos2)> = if track_ends {
            vec![(0, w.distance(pts[0]), pts[0]), (last, w.distance(pts[last + 1]), pts[last + 1])]
        } else {
            (0..=last)
                .map(|s| {
                    let (d, q) = closest(w, pts[s], pts[s + 1]);
                    (s, d, q)
                })
                .collect()
        };
        let r = t.width.mm() / 2.0 + tol;
        for (seg, d, at) in cands {
            if d <= r && best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((
                    d,
                    Hit {
                        item: BoardItem::TrackSeg { track: ti, seg },
                        net: t.net,
                        layer: Some(t.layer),
                        at,
                    },
                ));
            }
        }
    }
    best.map(|b| b.1)
}

/// The outline of a pad, via or track as a route target (None for other items).
fn target_of(pcb: &Pcb, item: BoardItem) -> Option<Target> {
    match item {
        BoardItem::Pad { fp, pad } => {
            let f = pcb.footprints.get(fp)?;
            let p = pcb.def_of(f)?.pads.get(pad)?;
            Some(Target {
                item,
                layer: pcb.item_props(item).layer,
                shape: vec![fx(f, vec_mm(p.pos))],
                radius: vec_mm(p.size).max_elem() / 2.0,
            })
        }
        BoardItem::Via(i) => {
            let v = pcb.vias.get(i)?;
            Some(Target {
                item,
                layer: None,
                shape: vec![p2(pt_mm(v.pos))],
                radius: v.dia.mm() / 2.0,
            })
        }
        BoardItem::TrackSeg { track, .. } => {
            let t = pcb.tracks.get(track)?;
            Some(Target {
                item: BoardItem::TrackSeg { track, seg: 0 },
                layer: Some(t.layer),
                shape: t.points.iter().map(|q| p2(pt_mm(*q))).collect(),
                radius: t.width.mm() / 2.0,
            })
        }
        _ => None,
    }
}

/// The objects of `net` that a route from `start` does not reach yet: the pads, vias and tracks of
/// the net in every connectivity cluster except the one of `start` (`board::connectivity::analyze`).
/// Empty for a route without a net.
pub fn targets(pcb: &Pcb, net: NetId, start: Option<BoardItem>) -> Vec<Target> {
    if net.is_none() {
        return vec![];
    }
    let conn = analyze(pcb);
    let own = start.and_then(|s| conn.clusters.iter().position(|c| c.items.iter().any(|&i| same_object(i, s))));
    let mut out: Vec<Target> = vec![];
    for (ci, c) in conn.clusters.iter().enumerate() {
        if Some(ci) == own || !c.nets.contains(&net) {
            continue;
        }
        for &item in &c.items {
            if item_net(pcb, item) != net {
                continue;
            }
            if let Some(t) = target_of(pcb, item) {
                if out.iter().all(|o| !same_object(o.item, t.item)) {
                    out.push(t);
                }
            }
        }
    }
    out
}

/// The target under `w` that a click ends the route on: the object must be a target of the route and
/// its copper layer must be `layer` (through pads and vias reach every layer).
pub fn end_hit(pcb: &Pcb, ctx: &RouteCtx, layer: Layer, w: Pos2, tol: f32) -> Option<Hit> {
    if ctx.net.is_none() {
        return None;
    }
    pick_item(pcb, w, tol, false).filter(|h| ctx.targets.iter().any(|t| same_object(t.item, h.item)) && h.layer.is_none_or(|l| l == layer))
}

/// The object a click ends the route on: a target of the route (see `end_hit`), or any pad or via of
/// the route's own net, which auto-completes the route there.
pub fn end_target(pcb: &Pcb, ctx: &RouteCtx, layer: Layer, w: Pos2, tol: f32) -> Option<Hit> {
    if let Some(h) = end_hit(pcb, ctx, layer, w, tol) {
        return Some(h);
    }
    if ctx.net.is_none() {
        return None;
    }
    pick_item(pcb, w, tol, false).filter(|h| matches!(h.item, BoardItem::Pad { .. } | BoardItem::Via(_)) && item_net(pcb, h.item) == ctx.net)
}

/// Track width and via size of a route that starts at `start` on `net`: the preferred Width rule of
/// the start object and the smallest RoutingVias size. A route without a net keeps `width_without_net`
/// (the width of the Properties panel) and the default via size.
pub fn route_sizes(pcb: &Pcb, start: Option<BoardItem>, net: NetId, width_without_net: f32) -> (Nm, Nm, Nm) {
    let props = start.map(|i| pcb.item_props(i)).unwrap_or_default();
    let (min_dia, _, min_hole, _) = pcb.rules.via_size(&props);
    let width = if net.is_none() {
        Nm::from_mm_f32(width_without_net)
    } else {
        pcb.rules.width(&props).1
    };
    (width, min_dia, min_hole)
}

/// Width and via size of a route started now: `route_sizes` with the Route options applied (the width
/// source, and the via size from the rule or the custom one).
pub fn route_sizes_with(pcb: &Pcb, start: Option<BoardItem>, net: NetId, st: &PcbState) -> (Nm, Nm, Nm) {
    let (rule_width, rule_dia, rule_hole) = route_sizes(pcb, start, net, st.width);
    let o = &st.route_opts;
    let width = match o.width {
        WidthSource::Rule => rule_width,
        WidthSource::Preferred => Nm::from_mm_f32(st.width),
        WidthSource::Custom => Nm::from_mm_f32(o.custom_width),
    };
    let (dia, hole) = if o.via_from_rule {
        (rule_dia, rule_hole)
    } else {
        (Nm::from_mm_f32(o.custom_via[0]), Nm::from_mm_f32(o.custom_via[1]))
    };
    (width, dia, hole)
}

/// The next copper layer after `cur` in `layers` (`step` +1 or -1, wrapping round). A layer that is
/// not in the list starts the cycle at its first (forward) or last (backward) layer.
pub fn next_copper(layers: &[Layer], cur: Layer, step: i32) -> Option<Layer> {
    let n = layers.len() as i32;
    if n == 0 {
        return None;
    }
    let i = match layers.iter().position(|&l| l == cur) {
        Some(i) => i as i32 + step.signum(),
        None if step < 0 => n - 1,
        None => 0,
    };
    Some(layers[i.rem_euclid(n) as usize])
}

/// The copper layers of the board, top to bottom.
fn copper_layers(pcb: &Pcb) -> Vec<Layer> {
    pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect()
}

/// The route being walked: the current layer's points, the finished pieces and the vias.
#[derive(Clone, Debug)]
struct Walk {
    layer: Layer,
    pts: Vec<Pos2>,
    done: Vec<(Layer, Vec<Pos2>)>,
    vias: Vec<RouteVia>,
}

impl Walk {
    fn of(st: &PcbState) -> Walk {
        Walk {
            layer: st.layer,
            pts: st.route.clone(),
            done: st.route_ctx.done.clone(),
            vias: st.route_ctx.vias.clone(),
        }
    }

    fn store(self, st: &mut PcbState) {
        st.layer = self.layer;
        st.route = self.pts;
        st.route_ctx.done = self.done;
        st.route_ctx.vias = self.vias;
    }

    /// Moves the route to `layer` at its last point: the piece so far is kept and a via goes there.
    fn change(&mut self, layer: Layer) {
        let Some(&at) = self.pts.last() else {
            self.layer = layer;
            return;
        };
        let piece = std::mem::take(&mut self.pts);
        self.done.push((self.layer, piece));
        self.vias.push(RouteVia {
            at,
            from: self.layer,
            to: layer,
        });
        self.pts.push(at);
        self.layer = layer;
    }

    /// Adds steps (a point and its layer). A step on another layer than the current one is a layer change.
    fn apply(&mut self, steps: &[(Layer, Pos2)]) {
        for &(layer, q) in steps {
            if layer != self.layer {
                self.change(layer);
            }
            if self.pts.last().is_none_or(|l| l.distance(q) > SAME) {
                self.pts.push(q);
            }
        }
    }
}

/// The steps from the route's last point to `to`, by the routing mode: the walkaround path for
/// Walkaround and Hug (`route_with_mode`), a straight line in the corner style for Ignore and Push.
fn plan(pcb: &Pcb, st: &PcbState, to: Pos2, end_layers: &[Layer]) -> Vec<(Layer, Pos2)> {
    let Some(&last) = st.route.last() else { return vec![] };
    match st.route_ctx.mode {
        RouterMode::Walkaround | RouterMode::Hug => plan_walk(pcb, st, to, end_layers, st.route_ctx.mode),
        RouterMode::Ignore | RouterMode::Push => straight_steps(last, st.layer, to, st.route_opts.corners, st.route_ctx.corner_flip),
    }
}

/// The request for the way from `from` (on the current layer) to `to`, with the sizes and options of the route.
fn request(st: &PcbState, from: Pos2, to: Pos2, end_layers: &[Layer]) -> RouteRequest {
    let c = &st.route_ctx;
    RouteRequest {
        net: c.net,
        start: pt_from_mm_f32([from.x, from.y]),
        start_layer: st.layer,
        end: pt_from_mm_f32([to.x, to.y]),
        end_layers: end_layers.to_vec(),
        width: c.width,
        clearance: None,
        allow_vias: true,
        via_dia: c.via_dia,
        via_hole: c.via_hole,
        corners: st.route_opts.corners,
    }
}

/// The points of a planned way as steps: each point on the layer of its track (a layer change is
/// two tracks that meet at a point).
fn steps_of(res: &RouteResult) -> Vec<(Layer, Pos2)> {
    res.tracks.iter().flat_map(|t| t.points.iter().map(move |q| (t.layer, p2(pt_mm(*q))))).collect()
}

/// A straight way from `from` to `to` on `layer` in the corner style: the corner, then `to`. `flipped` is
/// the Space toggle, which picks the other way round the corner.
fn straight_steps(from: Pos2, layer: Layer, to: Pos2, style: CornerStyle, flipped: bool) -> Vec<(Layer, Pos2)> {
    let mut steps = vec![];
    if let Some(c) = corner_point([from.x as f64, from.y as f64], [to.x as f64, to.y as f64], style, flipped) {
        steps.push((layer, Pos2::new(c[0] as f32, c[1] as f32)));
    }
    steps.push((layer, to));
    steps
}

/// The steps from the route's last point to `to` with `mode`'s walkaround: the path `route_with_mode`
/// gives when it finds one, otherwise a straight way in the corner style, on the current layer.
fn plan_walk(pcb: &Pcb, st: &PcbState, to: Pos2, end_layers: &[Layer], mode: RouterMode) -> Vec<(Layer, Pos2)> {
    let Some(&last) = st.route.last() else { return vec![] };
    // The straight way in the corner style, round the corner the Space toggle picked, wins when nothing is in
    // its way: the walkaround only takes over to go round an obstacle. So Space always flips the last corner.
    let preferred = straight_steps(last, st.layer, to, st.route_opts.corners, st.route_ctx.corner_flip);
    if end_layers.contains(&st.layer) && way_is_clear(pcb, st, last, &preferred, mode) {
        return preferred;
    }
    // An end inside another net's copper cannot be reached: no search (it ran to its limit, seconds per frame).
    if crate::route::walk::end_blocked(pcb, &request(st, last, to, end_layers)) {
        return preferred;
    }
    if let Ok(found) = route_with_mode(pcb, &request(st, last, to, end_layers), mode) {
        let mut steps = steps_of(&found);
        if let Some(&(layer, end)) = steps.last() {
            if end.distance(to) > SAME {
                steps.push((layer, to));
            }
            return steps;
        }
    }
    straight_steps(last, st.layer, to, st.route_opts.corners, st.route_ctx.corner_flip)
}

/// Whether every leg of `steps` (from `from`, all on the current layer) keeps clear of other nets' copper.
fn way_is_clear(pcb: &Pcb, st: &PcbState, from: Pos2, steps: &[(Layer, Pos2)], _mode: RouterMode) -> bool {
    if steps.iter().any(|&(l, _)| l != st.layer) {
        return false;
    }
    let Some(&(_, to)) = steps.last() else { return true };
    let mut pts = vec![pt_from_mm_f32([from.x, from.y])];
    pts.extend(steps.iter().map(|&(_, q)| pt_from_mm_f32([q.x, q.y])));
    crate::route::walk::legs_clear(pcb, &request(st, from, to, &[st.layer]), &pts)
}

/// The point of the targets nearest to `w` (the shape points of a pad, via or track).
fn nearest_target_point(targets: &[Target], w: Pos2) -> Option<Pos2> {
    targets
        .iter()
        .flat_map(|t| t.shape.iter().copied())
        .min_by(|a, b| a.distance(w).total_cmp(&b.distance(w)))
}

/// Layers a route may end on at `h`: its own layer, or every copper layer for a through pad or via.
fn end_layers(pcb: &Pcb, h: &Hit) -> Vec<Layer> {
    match h.layer {
        Some(l) => vec![l],
        None => copper_layers(pcb),
    }
}

/// Whether the route holds points that are not committed yet (walkaround pieces, vias).
fn has_pending(st: &PcbState) -> bool {
    !st.route_ctx.done.is_empty() || !st.route_ctx.vias.is_empty() || st.route.len() > 1
}

/// Commits the route's pending pieces as they are (no shove) and continues from their last point.
fn flush(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    let walk = Walk::of(st);
    let _ = commit_walk(pcb, st, walk, false, changed);
}

/// Adds the way from the route's last point to `to` (then a layer change there when `change` is set)
/// in the Push or Ignore mode, committing it at once. Ignore commits the straight way as drawn. Push
/// shoves the copper of other nets aside: its way is the one `route_with_mode` gives for Push, else a
/// straight line; when the shove fails the way is walked around instead and the reason is kept in `note`.
fn advance(pcb: &mut Pcb, st: &mut PcbState, to: Pos2, end_layers: &[Layer], change: Option<Layer>, changed: &mut bool) {
    if has_pending(st) {
        flush(pcb, st, changed);
    }
    let Some(&last) = st.route.last() else { return };
    let corners = st.route_opts.corners;
    let flip = st.route_ctx.corner_flip;
    if st.route_ctx.mode != RouterMode::Push {
        let _ = commit_steps(pcb, st, &straight_steps(last, st.layer, to, corners, flip), change, false, changed);
        return;
    }
    let way = match route_with_mode(pcb, &request(st, last, to, end_layers), RouterMode::Push) {
        Ok(res) => steps_of(&res),
        Err(_) => straight_steps(last, st.layer, to, corners, flip),
    };
    match commit_steps(pcb, st, &way, change, true, changed) {
        Ok(()) => st.route_ctx.note = None,
        Err(reason) => {
            st.route_ctx.note = Some(reason);
            let walk = plan_walk(pcb, st, to, end_layers, RouterMode::Walkaround);
            let _ = commit_steps(pcb, st, &walk, change, false, changed);
        }
    }
}

/// Commits `steps` (and a layer change at their end) from the route's last point.
fn commit_steps(pcb: &mut Pcb, st: &mut PcbState, steps: &[(Layer, Pos2)], change: Option<Layer>, shove: bool, changed: &mut bool) -> Result<(), String> {
    let Some(&last) = st.route.last() else { return Ok(()) };
    let mut walk = Walk {
        layer: st.layer,
        pts: vec![last],
        done: vec![],
        vias: vec![],
    };
    walk.apply(steps);
    if let Some(l) = change {
        walk.change(l);
    }
    commit_walk(pcb, st, walk, shove, changed)
}

/// Writes the tracks and vias of `walk` (pieces of at least two points, one via per layer change) as
/// one undo step, shoved when `shove`. The route continues from the walk's last point on its layer.
fn commit_walk(pcb: &mut Pcb, st: &mut PcbState, walk: Walk, shove: bool, changed: &mut bool) -> Result<(), String> {
    let end = walk.pts.last().copied().unwrap_or(Pos2::ZERO);
    let (width, net, via_dia, via_hole) = (st.route_ctx.width, st.route_ctx.net, st.route_ctx.via_dia, st.route_ctx.via_hole);
    let pieces: Vec<(Layer, Vec<Pos2>)> = walk
        .done
        .iter()
        .cloned()
        .chain(std::iter::once((walk.layer, walk.pts.clone())))
        .filter(|(_, p)| p.len() >= 2)
        .collect();
    let tracks: Vec<Track> = pieces
        .iter()
        .map(|(layer, pts)| Track {
            locked: false,
            layer: *layer,
            width,
            points: pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect(),
            net,
        })
        .collect();
    let mut vias: Vec<RouteVia> = vec![];
    for v in &walk.vias {
        if vias.iter().all(|q| !same_route_via(q, v)) {
            vias.push(*v);
        }
    }
    let via_objs: Vec<Via> = vias.iter().map(|v| route_via_obj(pcb, v, via_dia, via_hole, net)).collect();
    if !tracks.is_empty() || !via_objs.is_empty() {
        let n_tracks = pcb.tracks.len();
        push_undo(pcb, st);
        if shove {
            if let Err(reason) = shove_insert(pcb, &tracks, &via_objs) {
                st.undo.pop();
                return Err(reason);
            }
        } else {
            pcb.tracks.extend(tracks);
            pcb.vias.extend(via_objs);
        }
        // Shoving may move or join older tracks, so the counts alone do not prove a new track or via is last.
        st.sel = match (pcb.tracks.len() > n_tracks, pcb.vias.len()) {
            (true, _) => PcbSel::Track(pcb.tracks.len() - 1),
            (false, n) if n > 0 => PcbSel::Via(n - 1),
            _ => PcbSel::None,
        };
        *changed = true;
    }
    st.layer = walk.layer;
    st.route = vec![end];
    st.route_ctx.done.clear();
    st.route_ctx.vias.clear();
    Ok(())
}

/// A click with the Route tool. `p` is the snapped point, `w` the raw cursor point (both in mm).
pub(super) fn click(pcb: &mut Pcb, st: &mut PcbState, p: Pos2, w: Pos2, tol: f32, changed: &mut bool) {
    let Some(&last) = st.route.last() else {
        start(pcb, st, p, w, tol);
        return;
    };
    if last.distance(p) < SAME {
        finish(pcb, st, changed);
        return;
    }
    // A route never ends on a pad, via or track of another net: the click is refused with a note.
    if let Some(net) = foreign_net_at(pcb, st, w, tol) {
        let name = pcb.net(net).map(|n| n.name.clone()).unwrap_or_default();
        st.route_ctx.note = Some(format!("Cannot connect to {name}: it is another net"));
        return;
    }
    push_history(pcb, st);
    if matches!(st.route_ctx.mode, RouterMode::Ignore | RouterMode::Push) {
        let hit = end_target(pcb, &st.route_ctx, st.layer, w, tol);
        let (to, layers) = match &hit {
            Some(h) => (h.at, end_layers(pcb, h)),
            None => (p, vec![st.layer]),
        };
        advance(pcb, st, to, &layers, None, changed);
        if hit.is_some() {
            finish(pcb, st, changed);
        }
        return;
    }
    // A click searches further than the preview, but still within a bound (a full search could take seconds).
    let _limit = SearchLimitGuard::new(CLICK_SEARCH_LIMIT);
    match end_target(pcb, &st.route_ctx, st.layer, w, tol) {
        Some(h) => {
            let steps = plan(pcb, st, h.at, &end_layers(pcb, &h));
            let mut walk = Walk::of(st);
            walk.apply(&steps);
            walk.store(st);
            finish(pcb, st, changed);
        }
        None => {
            let steps = plan(pcb, st, p, &[st.layer]);
            let mut walk = Walk::of(st);
            walk.apply(&steps);
            walk.store(st);
            // A route without a net ends on any pad or via, as before the net-aware tool.
            if st.route_ctx.net.is_none() && hotspot(pcb, p).is_some() {
                finish(pcb, st, changed);
            }
        }
    }
}

/// The net of a pad, via or track of another net than the route's under `w` (None when there is none, or the
/// route has no net, or the item has no net).
fn foreign_net_at(pcb: &Pcb, st: &PcbState, w: Pos2, tol: f32) -> Option<NetId> {
    let net = st.route_ctx.net;
    if net.is_none() {
        return None;
    }
    let h = pick_item(pcb, w, tol, false)?;
    let other = item_net(pcb, h.item);
    (!other.is_none() && other != net).then_some(other)
}

/// Records the route's state before a step, for Backspace. The modes that commit copper at once keep
/// the board too, so that Backspace can take their copper back.
fn push_history(pcb: &Pcb, st: &mut PcbState) {
    let commits = matches!(st.route_ctx.mode, RouterMode::Ignore | RouterMode::Push);
    let step = RouteStep {
        layer: st.layer,
        pts: st.route.clone(),
        done: st.route_ctx.done.clone(),
        vias: st.route_ctx.vias.clone(),
        board: commits.then(|| Box::new(pcb.clone())),
        undo_len: st.undo.len(),
    };
    st.route_ctx.history.push(step);
    if st.route_ctx.history.len() > HISTORY {
        st.route_ctx.history.remove(0);
    }
}

/// Backspace with the Route tool: takes back the last committed step (a click, a layer change or a
/// via) and the copper it committed. Returns false when there is no step to take back.
pub(super) fn backspace(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) -> bool {
    let Some(step) = st.route_ctx.history.pop() else { return false };
    st.layer = step.layer;
    st.route = step.pts;
    st.route_ctx.done = step.done;
    st.route_ctx.vias = step.vias;
    if let Some(board) = step.board {
        *pcb = *board;
        st.undo.truncate(step.undo_len);
        st.redo.clear();
        st.sel = PcbSel::None;
        *changed = true;
    }
    true
}

/// Starts a route at the object under the cursor (its net and rules), or a route without a net.
fn start(pcb: &Pcb, st: &mut PcbState, p: Pos2, w: Pos2, tol: f32) {
    let hit = pick_item(pcb, w, tol, true);
    let net = hit.as_ref().map_or(NetId::NONE, |h| h.net);
    let item = hit.as_ref().map(|h| h.item);
    let at = hit.as_ref().map_or(p, |h| h.at);
    if let Some(l) = hit.as_ref().and_then(|h| h.layer) {
        st.layer = l;
    }
    if !st.layer.is_signal() {
        st.layer = Layer::Top;
    }
    let (width, via_dia, via_hole) = route_sizes_with(pcb, item, net, st);
    st.route_ctx = RouteCtx {
        net,
        width,
        via_dia,
        via_hole,
        targets: targets(pcb, net, item),
        done: vec![],
        vias: vec![],
        mode: st.route_ctx.mode,
        corner_flip: st.route_ctx.corner_flip,
        note: None,
        history: vec![],
    };
    st.route = vec![at];
}

/// A layer key (`*`, `+` with step 1; `-` with step -1) with the Route tool. While routing it first
/// adds the way to `cursor`, then places a via there and continues on the new layer.
pub(super) fn switch_layer(pcb: &mut Pcb, st: &mut PcbState, cursor: Option<Pos2>, step: i32, changed: &mut bool) {
    let Some(next) = next_copper(&copper_layers(pcb), st.layer, step) else {
        return;
    };
    if st.route.is_empty() {
        st.layer = next;
        return;
    }
    push_history(pcb, st);
    if matches!(st.route_ctx.mode, RouterMode::Ignore | RouterMode::Push) {
        let to = cursor.or(st.route.last().copied()).unwrap_or_default();
        advance(pcb, st, to, &[st.layer], Some(next), changed);
        return;
    }
    let mut walk = Walk::of(st);
    if let Some(c) = cursor {
        walk.apply(&plan(pcb, st, c, &[st.layer]));
    }
    walk.change(next);
    walk.store(st);
}

/// `2` with the Route tool: a via at the cursor, and the route goes on from it on the
/// same layer. The via takes the span of its layer (`route_via_obj`, a through via on a standard stack).
pub(super) fn via_here(pcb: &mut Pcb, st: &mut PcbState, cursor: Option<Pos2>, changed: &mut bool) {
    if st.route.is_empty() {
        return;
    }
    push_history(pcb, st);
    let layer = st.layer;
    if matches!(st.route_ctx.mode, RouterMode::Ignore | RouterMode::Push) {
        let to = cursor.or(st.route.last().copied()).unwrap_or_default();
        advance(pcb, st, to, &[layer], Some(layer), changed);
        return;
    }
    let mut walk = Walk::of(st);
    if let Some(c) = cursor {
        walk.apply(&plan(pcb, st, c, &[layer]));
    }
    walk.change(layer);
    walk.store(st);
}

/// The route as it would be with the cursor: `raw` is the raw cursor point, `snapped` the snapped one.
/// Over a target the route goes to the target's connection point, as a click would end it.
pub(super) fn preview(pcb: &Pcb, st: &PcbState, raw: Option<Pos2>, snapped: Option<Pos2>, tol: f32) -> Preview {
    if st.route.is_empty() {
        return Preview::default();
    }
    // The preview runs every frame: its search gives up early (the click searches in full).
    let steps = crate::route::walk::with_search_limit(PREVIEW_SEARCH_LIMIT, || {
        match (raw.and_then(|r| end_target(pcb, &st.route_ctx, st.layer, r, tol)), snapped) {
            (Some(h), _) => plan(pcb, st, h.at, &end_layers(pcb, &h)),
            (None, Some(p)) => plan(pcb, st, p, &[st.layer]),
            (None, None) => vec![],
        }
    });
    let mut walk = Walk::of(st);
    walk.apply(&steps);
    // Without a layer change the uncommitted part starts at the last click; after one it starts at the via.
    let from = if walk.done.len() == st.route_ctx.done.len() { st.route.len() - 1 } else { 0 };
    let pending = walk.pts.get(from..).map(<[Pos2]>::to_vec).unwrap_or_default();
    let ghost = snapped.and_then(|c| nearest_target_point(&st.route_ctx.targets, c).map(|t| [c, t]));
    let mut pieces = walk.done;
    pieces.push((walk.layer, walk.pts));
    Preview {
        pieces,
        vias: walk.vias,
        pending,
        ghost,
        via_ghost: snapped,
    }
}

/// Commits the route: one track per piece of at least two points and one via per layer change, all on
/// the route's net, as one undo step. The route is cleared.
pub(super) fn finish(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    let ctx = std::mem::take(&mut st.route_ctx);
    st.route_ctx.mode = ctx.mode;
    st.route_ctx.corner_flip = ctx.corner_flip;
    let current = std::mem::take(&mut st.route);
    let mut all = ctx.done;
    all.push((st.layer, current));
    let pieces: Vec<(Layer, Vec<Pos2>)> = all
        .into_iter()
        .map(|(l, p)| (l, if st.route_opts.remove_loops { remove_loops(&p) } else { p }))
        .filter(|(_, p)| p.len() >= 2)
        .collect();
    let mut vias: Vec<RouteVia> = vec![];
    for v in ctx.vias {
        if vias.iter().all(|q| !same_route_via(q, &v)) {
            vias.push(v);
        }
    }
    if pieces.is_empty() && vias.is_empty() {
        return;
    }
    push_undo(pcb, st);
    let n_tracks = pcb.tracks.len();
    for (layer, pts) in pieces {
        // Each piece takes the width of its layer's impedance profile, else the route width.
        let width = crate::board::impwidth::width_on(pcb, ctx.net, layer, ctx.width);
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width,
            points: pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect(),
            net: ctx.net,
        });
    }
    // Collinear pieces that now meet end to end (a route clicked straight through a point, or a piece that
    // continues an existing track) become one track; only the joints of the new pieces are looked at.
    let at: Vec<crate::units::Pt> = pcb.tracks[n_tracks..].iter().flat_map(|t| t.points.iter().copied()).collect();
    let last = pcb.tracks.len().saturating_sub(1);
    // New pieces were added (before the merge, which may fold them into older tracks and leave the count as it was).
    let added = pcb.tracks.len() > n_tracks;
    for v in &vias {
        pcb.vias.push(route_via_obj(pcb, v, ctx.via_dia, ctx.via_hole, ctx.net));
    }
    // After the vias are on the board: a via at a joint keeps the two pieces apart.
    let merged = crate::board::track_merge::merge_collinear_tracks(pcb, Some(&at));
    st.sel = match (added, pcb.vias.len()) {
        (true, _) => PcbSel::Track(merged.track(last).unwrap_or(last).min(pcb.tracks.len().saturating_sub(1))),
        (false, n) if n > 0 => PcbSel::Via(n - 1),
        _ => PcbSel::None,
    };
    *changed = true;
}

/// The Route options in the Properties panel, shown while the Route tool is active. They
/// apply to the routes started after a change; the mode also changes the route in progress.
pub fn options_ui(ui: &mut eframe::egui::Ui, st: &mut PcbState) {
    use crate::ui_kit;
    use eframe::egui::DragValue;
    ui.label(ui_kit::bold_text("Routing"));
    let cur = st.route_ctx.mode;
    let mut picked = None;
    ui_kit::prop_row(ui, "Mode", |ui| {
        crate::ui_kit::combo(ui, "route_mode", cur.name(), crate::ui_kit::ComboW::Medium, |ui| {
            for x in RouterMode::ALL {
                if ui.selectable_label(cur == x, x.name()).clicked() {
                    picked = Some(x);
                }
            }
        });
    });
    if let Some(m) = picked {
        set_mode(st, m);
    }
    ui_kit::prop_row(ui, "Remove Loops", |ui| ui.checkbox(&mut st.route_opts.remove_loops, ""));
    ui_kit::prop_row(ui, "Corners", |ui| {
        let name = |c: CornerStyle| match c {
            CornerStyle::Diagonal45 => "45°",
            CornerStyle::Orthogonal90 => "90°",
            CornerStyle::Any => "Any",
            CornerStyle::Arc45 => "Arc 45°",
            CornerStyle::ArcAny => "Arc Any",
        };
        crate::ui_kit::combo(ui, "route_corners", name(st.route_opts.corners), crate::ui_kit::ComboW::Medium, |ui| {
            for c in [
                CornerStyle::Diagonal45,
                CornerStyle::Orthogonal90,
                CornerStyle::Any,
                CornerStyle::Arc45,
                CornerStyle::ArcAny,
            ] {
                ui.selectable_value(&mut st.route_opts.corners, c, name(c));
            }
        });
    });
    ui_kit::prop_row(ui, "Width", |ui| {
        crate::ui_kit::combo(ui, "route_width", st.route_opts.width.name(), crate::ui_kit::ComboW::Medium, |ui| {
            for w in [WidthSource::Rule, WidthSource::Preferred, WidthSource::Custom] {
                ui.selectable_value(&mut st.route_opts.width, w, w.name());
            }
        });
        if st.route_opts.width == WidthSource::Custom {
            ui.add(DragValue::new(&mut st.route_opts.custom_width).speed(0.01).range(0.05..=5.0).suffix(" mm"));
        }
    });
    ui_kit::prop_row(ui, "Via Size", |ui| {
        let label = if st.route_opts.via_from_rule { "rule" } else { "custom" };
        crate::ui_kit::combo(ui, "route_via", label, crate::ui_kit::ComboW::Medium, |ui| {
            ui.selectable_value(&mut st.route_opts.via_from_rule, true, "rule");
            ui.selectable_value(&mut st.route_opts.via_from_rule, false, "custom");
        });
        if !st.route_opts.via_from_rule {
            ui.add(
                DragValue::new(&mut st.route_opts.custom_via[0])
                    .speed(0.01)
                    .range(0.1..=5.0)
                    .prefix("Ø ")
                    .suffix(" mm"),
            );
            ui.add(
                DragValue::new(&mut st.route_opts.custom_via[1])
                    .speed(0.01)
                    .range(0.05..=5.0)
                    .prefix("hole ")
                    .suffix(" mm"),
            );
        }
    });
    ui.weak("Options apply to the next route started.");
}

/// The label drawn on the canvas while a route runs: the mode, the layer, the corners and the keys.
pub fn label(st: &PcbState) -> String {
    let c = &st.route_ctx;
    let o = &st.route_opts;
    format!(
        "Route: {} | {} | corners {} | loops {} | Shift+R mode, * + - layer, 2 via, Backspace undo, Esc end",
        c.mode.name(),
        st.layer.name(),
        o.corners.name(),
        if o.remove_loops { "removed" } else { "kept" },
    )
}

/// Removes the loops of a route's points on one layer: where the route comes back to a point it has
/// passed, the loop between the two visits goes. Crossings without a shared point stay.
pub fn remove_loops(pts: &[Pos2]) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::with_capacity(pts.len());
    for &p in pts {
        match out.iter().position(|q| q.distance(p) <= SAME) {
            Some(k) => out.truncate(k + 1),
            None => out.push(p),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NetClass, Rule, RuleKind, Scope};
    use eframe::egui::{pos2, vec2};

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb
    }

    /// A 0603 resistor at (x, y) mm with pad "1" on `net` (pad "2" has no net).
    fn part(pcb: &mut Pcb, des: &str, x: f32, y: f32, net: NetId) -> usize {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: pt_from_mm_f32([x, y]),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), net)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.footprints.len() - 1
    }

    fn pad_centre(pcb: &Pcb, fi: usize, number: &str) -> Pos2 {
        let f = &pcb.footprints[fi];
        let pad = pcb.def_of(f).unwrap().pads.iter().find(|p| p.number == number).unwrap();
        fx(f, vec_mm(pad.pos))
    }

    fn track(pcb: &mut Pcb, layer: Layer, pts: &[Pos2], net: NetId) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect(),
            net,
        });
    }

    /// Three parts of net N: A and B joined by a track, C not connected. Returns (pcb, net, [a, b, c]).
    fn three_parts() -> (Pcb, NetId, [usize; 3]) {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let b = part(&mut pcb, "R2", 30.0, 10.0, n);
        let c = part(&mut pcb, "R3", 50.0, 10.0, n);
        let (pa, pb) = (pad_centre(&pcb, a, "1"), pad_centre(&pcb, b, "1"));
        track(&mut pcb, Layer::Top, &[pa, pb], n);
        (pcb, n, [a, b, c])
    }

    #[test]
    fn the_preview_into_another_nets_pad_is_quick_and_a_click_there_is_refused() {
        let (mut pcb, _n, [a, _, _]) = three_parts();
        let other = pcb.add_net("O", NetClass::DEFAULT);
        let f = part(&mut pcb, "R9", 20.0, 30.0, other);
        let mut st = PcbState::new();
        st.route_ctx.mode = RouterMode::Walkaround;
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        let target = pad_centre(&pcb, f, "1");
        // It took 21 s per frame before (a full search into a point no track can reach).
        let t0 = std::time::Instant::now();
        let _ = preview(&pcb, &st, Some(target), Some(target), 0.05);
        assert!(t0.elapsed() < std::time::Duration::from_secs(1), "preview took {:?}", t0.elapsed());
        let (tracks, mut changed) = (pcb.tracks.len(), false);
        click(&mut pcb, &mut st, target, target, 0.05, &mut changed);
        assert_eq!(pcb.tracks.len(), tracks, "nothing committed");
        assert_eq!(st.route.len(), 1, "the route did not move");
        assert!(st.route_ctx.note.as_deref().is_some_and(|n| n.contains("O")), "{:?}", st.route_ctx.note);
    }

    #[test]
    fn pick_names_the_net_of_the_pad_track_end_or_via_under_the_point() {
        let (mut pcb, n, [a, _, _]) = three_parts();
        let p1 = pad_centre(&pcb, a, "1");
        let hit = pick_item(&pcb, p1, 0.05, true).unwrap();
        assert_eq!(hit.item, BoardItem::Pad { fp: a, pad: 0 });
        assert_eq!((hit.net, hit.layer), (n, Some(Layer::Top)));
        assert_eq!(pick_item(&pcb, pad_centre(&pcb, a, "2"), 0.05, true).unwrap().net, NetId::NONE);

        // The end of a track starts a route; its middle does not (only when it is not picked as an end).
        let (s, e) = (Pos2::new(30.0, 20.0), Pos2::new(40.0, 20.0));
        track(&mut pcb, Layer::Bottom, &[s, e], n);
        let end = pick_item(&pcb, e, 0.05, true).unwrap();
        assert_eq!(
            (end.item, end.at, end.layer),
            (BoardItem::TrackSeg { track: 1, seg: 0 }, e, Some(Layer::Bottom))
        );
        assert!(pick_item(&pcb, Pos2::new(35.0, 20.0), 0.05, true).is_none());
        assert_eq!(pick_item(&pcb, Pos2::new(35.0, 20.0), 0.05, false).unwrap().at, Pos2::new(35.0, 20.0));

        pcb.vias.push(Via {
            pos: pt_from_mm_f32([60.0, 20.0]),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: n,
            ..Default::default()
        });
        let via = pick_item(&pcb, Pos2::new(60.0, 20.0), 0.05, true).unwrap();
        assert_eq!((via.item, via.net, via.layer), (BoardItem::Via(0), n, None));
        assert!(pick_item(&pcb, Pos2::new(70.0, 40.0), 0.05, false).is_none());
    }

    #[test]
    fn targets_skip_the_objects_the_start_already_reaches() {
        let (mut pcb, n, [a, b, c]) = three_parts();
        // A second, unconnected track of the net.
        track(&mut pcb, Layer::Top, &[Pos2::new(60.0, 30.0), Pos2::new(65.0, 30.0)], n);
        let start = pick_item(&pcb, pad_centre(&pcb, a, "1"), 0.05, true).unwrap().item;
        let t = targets(&pcb, n, Some(start));
        let items: Vec<BoardItem> = t.iter().map(|t| t.item).collect();
        assert_eq!(t.len(), 2, "{items:?}");
        assert!(items.contains(&BoardItem::Pad { fp: c, pad: 0 }));
        assert!(items.contains(&BoardItem::TrackSeg { track: 1, seg: 0 }));
        assert!(!items
            .iter()
            .any(|i| same_object(*i, BoardItem::Pad { fp: a, pad: 0 }) || same_object(*i, BoardItem::Pad { fp: b, pad: 0 })));
        assert!(
            !items.iter().any(|i| same_object(*i, BoardItem::TrackSeg { track: 0, seg: 0 })),
            "the connecting track is not a target"
        );
        assert!(targets(&pcb, NetId::NONE, Some(start)).is_empty());
    }

    #[test]
    fn a_click_on_an_unconnected_pad_of_the_net_ends_the_route_on_its_layer() {
        let (pcb, n, [a, b, c]) = three_parts();
        let start = pick_item(&pcb, pad_centre(&pcb, a, "1"), 0.05, true).unwrap().item;
        let ctx = RouteCtx {
            net: n,
            targets: targets(&pcb, n, Some(start)),
            ..Default::default()
        };
        let c_pad = pad_centre(&pcb, c, "1");
        let hit = end_hit(&pcb, &ctx, Layer::Top, c_pad + vec2(0.1, 0.0), 0.3).expect("C is a target");
        assert_eq!(hit.at, c_pad);
        assert!(
            end_hit(&pcb, &ctx, Layer::Bottom, c_pad, 0.3).is_none(),
            "an SMD pad on top is not reached from the bottom layer"
        );
        assert!(
            end_hit(&pcb, &ctx, Layer::Top, pad_centre(&pcb, b, "1"), 0.3).is_none(),
            "B is already connected"
        );
        assert!(
            end_hit(&pcb, &ctx, Layer::Top, pad_centre(&pcb, c, "2"), 0.3).is_none(),
            "a pad of another net is not a target"
        );
        assert!(end_hit(&pcb, &ctx, Layer::Top, Pos2::new(70.0, 40.0), 0.3).is_none());
    }

    #[test]
    fn layer_keys_cycle_the_copper_layers_in_stack_order() {
        let layers = [Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom];
        let mut l = Layer::Top;
        let mut seen = vec![];
        for _ in 0..4 {
            l = next_copper(&layers, l, 1).unwrap();
            seen.push(l);
        }
        assert_eq!(seen, vec![Layer::Mid(1), Layer::Mid(2), Layer::Bottom, Layer::Top]);
        assert_eq!(next_copper(&layers, Layer::Top, -1), Some(Layer::Bottom));
        assert_eq!(next_copper(&layers, Layer::TopOverlay, 1), Some(Layer::Top));
        assert_eq!(next_copper(&layers, Layer::TopOverlay, -1), Some(Layer::Bottom));
        assert_eq!(next_copper(&[], Layer::Top, 1), None);
        assert_eq!(copper_layers(&Pcb::default()), vec![Layer::Top, Layer::Bottom]);
    }

    #[test]
    fn width_and_via_size_come_from_the_rules_of_the_net() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let m = pcb.add_net("M", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let b = part(&mut pcb, "R2", 30.0, 10.0, m);
        pcb.rules
            .add(Rule {
                name: "N width".into(),
                enabled: true,
                priority: 1,
                scope: Scope::Net("N".into()),
                scope2: Scope::All,
                kind: RuleKind::Width {
                    min: Nm::from_mm(0.2),
                    preferred: Nm::from_mm(0.4),
                    max: Nm::from_mm(1.0),
                },
            })
            .unwrap();
        let start_n = pick_item(&pcb, pad_centre(&pcb, a, "1"), 0.05, true).unwrap().item;
        let start_m = pick_item(&pcb, pad_centre(&pcb, b, "1"), 0.05, true).unwrap().item;
        assert_eq!(route_sizes(&pcb, Some(start_n), n, 0.3).0, Nm::from_mm(0.4));
        assert_eq!(
            route_sizes(&pcb, Some(start_m), m, 0.3).0,
            Nm::from_mm(0.25),
            "M has only the default Width rule"
        );
        assert_eq!(
            route_sizes(&pcb, None, NetId::NONE, 0.3).0,
            Nm::from_mm_f32(0.3),
            "no net: the width of the panel"
        );
        let (_, dia, hole) = route_sizes(&pcb, Some(start_n), n, 0.3);
        assert_eq!((dia, hole), (Nm::from_mm(0.5), Nm::from_mm(0.25)), "smallest RoutingVias size");
    }

    #[test]
    fn a_route_from_pad_to_pad_is_one_undo_step_on_the_net_with_vias_at_layer_changes() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let c = part(&mut pcb, "R3", 50.0, 10.0, n);
        let mut st = PcbState::new();
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        click(&mut pcb, &mut st, start, start, 0.05, &mut changed);
        assert_eq!((st.route.clone(), st.route_ctx.net, st.layer), (vec![start], n, Layer::Top));

        // A 45° corner on the way to (30, 20), then a layer change there.
        let p = Pos2::new(30.0, 20.0);
        let pre = preview(&pcb, &st, Some(p), Some(p), 0.05);
        assert_eq!(pre.pieces.last().unwrap().1.last(), Some(&p));
        assert!(pre.pieces[0].1.contains(&Pos2::new(start.x + 10.0, 20.0)), "the corner of the 45° fallback");
        click(&mut pcb, &mut st, p, p, 0.05, &mut changed);
        switch_layer(&mut pcb, &mut st, Some(p), 1, &mut changed);
        assert_eq!(
            (st.layer, st.route.clone(), st.route_ctx.vias.iter().map(|v| v.at).collect::<Vec<_>>()),
            (Layer::Bottom, vec![p], vec![p])
        );

        // Down to (30, 30) on the bottom layer, then back to the top there: a second via.
        let q = Pos2::new(30.0, 30.0);
        click(&mut pcb, &mut st, q, q, 0.05, &mut changed);
        assert!(!changed && pcb.tracks.is_empty(), "no finish while routing");
        switch_layer(&mut pcb, &mut st, Some(q), -1, &mut changed);
        assert_eq!((st.layer, st.route.clone()), (Layer::Top, vec![q]));
        // The pad of C is on top: from the top layer it ends the route.
        let c_pad = pad_centre(&pcb, c, "1");
        click(&mut pcb, &mut st, c_pad, c_pad, 0.05, &mut changed);

        assert!(st.route.is_empty() && st.route_ctx.targets.is_empty(), "the route is finished");
        assert!(changed);
        assert_eq!(st.undo.len(), 1, "one undo step per route");
        assert_eq!(pcb.tracks.len(), 3);
        assert!(pcb.tracks.iter().all(|t| t.net == n));
        assert_eq!(pcb.vias.len(), 2);
        assert!(pcb.vias.iter().all(|v| v.net == n));
        assert_eq!(pcb.tracks[0].layer, Layer::Top);
        assert_eq!(pcb.tracks[1].layer, Layer::Bottom);
        assert_eq!(pcb.tracks[2].layer, Layer::Top);
        assert_eq!(pcb.tracks[2].points.last().copied(), Some(pt_from_mm_f32([c_pad.x, c_pad.y])));
    }

    #[test]
    fn a_route_without_a_net_keeps_the_free_route_behaviour() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let mut changed = false;
        let p = Pos2::new(5.0, 5.0);
        click(&mut pcb, &mut st, p, p, 0.05, &mut changed);
        assert_eq!((st.route_ctx.net, st.route.clone()), (NetId::NONE, vec![p]));
        assert_eq!(st.route_ctx.width, Nm::from_mm_f32(st.width));
        let q = Pos2::new(15.0, 5.0);
        click(&mut pcb, &mut st, q, q, 0.05, &mut changed);
        assert!(!changed, "a free route waits for a double click");
        click(&mut pcb, &mut st, q, q, 0.05, &mut changed);
        assert!(changed);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].net, NetId::NONE);
    }

    #[test]
    fn push_mode_commits_each_click_with_shoving_and_keeps_the_mode() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let m = pcb.add_net("M", NetClass::DEFAULT);
        // The route starts at a via (a part's second pad would sit on the line) and ends on a pad.
        pcb.vias.push(Via {
            pos: pt_from_mm_f32([10.0, 10.0]),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: n,
            ..Default::default()
        });
        let c = part(&mut pcb, "R3", 30.0, 12.0, n);
        // A track of another net 0.4 mm from the route's line: the push moves it.
        track(&mut pcb, Layer::Top, &[Pos2::new(12.0, 10.4), Pos2::new(40.0, 10.4)], m);
        let mut st = PcbState::new();
        st.route_ctx.mode = RouterMode::Push;
        let mut changed = false;
        let start = Pos2::new(10.0, 10.0);
        click(&mut pcb, &mut st, start, start, 0.05, &mut changed);
        assert!(!changed, "the first click only starts the route");
        // A straight 45° line from the pad: committed at once, the route goes on from the click.
        let p = Pos2::new(20.0, 10.0);
        click(&mut pcb, &mut st, p, p, 0.05, &mut changed);
        assert!(changed && pcb.tracks.len() == 2, "one track of N, the other net's track is kept");
        assert_eq!(pcb.tracks[1].net, n);
        assert_eq!(st.route, vec![p]);
        assert_eq!(st.undo.len(), 1, "one undo step per committed click");
        assert!(st.route_ctx.note.is_none(), "{:?}", st.route_ctx.note);
        assert!(pcb.tracks[0].points[0][1].mm64() > 10.4, "the other net's track moved away from the route");
        // The pad of R3 ends the route; the mode survives the finish.
        let c_pad = pad_centre(&pcb, c, "1");
        click(&mut pcb, &mut st, c_pad, c_pad, 0.05, &mut changed);
        assert!(st.route.is_empty());
        assert_eq!(st.route_ctx.mode, RouterMode::Push);
        assert_eq!(RouterMode::Walkaround.next(), RouterMode::Push);
    }

    /// A route on net `n` from pad `a` (R1 pad 1) on the top layer, with the route state of the tool.
    fn start_route(pcb: &mut Pcb, st: &mut PcbState, p: Pos2) {
        let mut changed = false;
        click(pcb, st, p, p, 0.05, &mut changed);
    }

    #[test]
    fn backspace_takes_back_the_last_committed_step() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let c = part(&mut pcb, "R3", 50.0, 10.0, n);
        let mut st = PcbState::new();
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        let (p, q) = (Pos2::new(20.0, 10.0), Pos2::new(30.0, 20.0));
        click(&mut pcb, &mut st, p, p, 0.05, &mut changed);
        click(&mut pcb, &mut st, q, q, 0.05, &mut changed);
        assert_eq!(st.route.last(), Some(&q));
        assert_eq!(st.route_ctx.history.len(), 2);
        assert!(backspace(&mut pcb, &mut st, &mut changed));
        assert_eq!(st.route.last(), Some(&p), "back to the point of the first click");
        assert!(backspace(&mut pcb, &mut st, &mut changed));
        assert_eq!(st.route, vec![start], "back to the start");
        assert!(!backspace(&mut pcb, &mut st, &mut changed), "nothing left");
        assert!(!changed, "Walkaround commits nothing until the route is finished");

        // Push commits each click: Backspace takes the copper back and restores the board.
        st.route_ctx.mode = RouterMode::Push;
        click(&mut pcb, &mut st, p, p, 0.05, &mut changed);
        assert_eq!(pcb.tracks.len(), 1, "the click committed one track");
        assert!(backspace(&mut pcb, &mut st, &mut changed));
        assert!(pcb.tracks.is_empty(), "the track is taken back");
        assert!(st.undo.is_empty(), "and its undo step with it");
        assert_eq!(st.route, vec![start]);
        let c_pad = pad_centre(&pcb, c, "1");
        click(&mut pcb, &mut st, c_pad, c_pad, 0.05, &mut changed);
        assert!(st.route.is_empty(), "the pad of the net ends the route");
    }

    #[test]
    fn layer_change_on_a_1_n_1_stack_takes_the_span_of_choose_span() {
        // Six copper layers: a through pair, a laser pair Top-Mid1 and a laser pair Mid4-Bottom.
        let mut pcb = board();
        pcb.stackup = Stackup::with_copper_layers(6);
        let pair = |from, to, laser| DrillPair {
            from,
            to,
            laser,
            backdrill: false,
        };
        pcb.stackup.drill_pairs = vec![
            pair(Layer::Top, Layer::Bottom, false),
            pair(Layer::Top, Layer::Mid(1), true),
            pair(Layer::Mid(4), Layer::Bottom, true),
        ];
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let mut st = PcbState::new();
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        // `*` from Top goes to Mid1: a microvia Top-Mid1 (laser). Then `*` again: Mid2, a through via.
        switch_layer(&mut pcb, &mut st, Some(Pos2::new(12.0, 10.0)), 1, &mut changed);
        assert_eq!(st.layer, Layer::Mid(1));
        switch_layer(&mut pcb, &mut st, Some(Pos2::new(14.0, 10.0)), 1, &mut changed);
        assert_eq!(st.layer, Layer::Mid(2));
        // Finish on Mid2 (a through pad is not here: a click ends the route on the open end).
        finish(&mut pcb, &mut st, &mut changed);
        let spans: Vec<(Layer, Layer, bool)> = pcb
            .vias
            .iter()
            .map(|v| (v.from, v.to, crate::board::hdi::is_microvia(&pcb.stackup, v)))
            .collect();
        assert_eq!(spans, vec![(Layer::Top, Layer::Mid(1), true), (Layer::Top, Layer::Bottom, false)], "{spans:?}");
    }

    #[test]
    fn the_2_key_puts_a_through_via_and_keeps_the_layer() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let mut st = PcbState::new();
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        let p = Pos2::new(20.0, 10.0);
        via_here(&mut pcb, &mut st, Some(p), &mut changed);
        assert_eq!(st.layer, Layer::Top, "the layer is kept");
        assert_eq!((st.route.clone(), st.route_ctx.vias.len()), (vec![p], 1));
        assert_eq!(st.route_ctx.vias[0].from, st.route_ctx.vias[0].to);
        let pre = preview(&pcb, &st, Some(p), Some(p), 0.05);
        assert_eq!(pre.via_ghost, Some(p), "the via preview is at the cursor");
        let q = Pos2::new(30.0, 10.0);
        click(&mut pcb, &mut st, q, q, 0.05, &mut changed);
        finish(&mut pcb, &mut st, &mut changed);
        assert_eq!(pcb.vias.len(), 1);
        assert_eq!(pcb.vias[0].from, Layer::Top);
        assert_eq!(pcb.vias[0].to, Layer::Bottom, "a through via");
        assert_eq!(pcb.tracks.iter().filter(|t| t.layer == Layer::Top).count(), 2, "the track is cut at the via");
    }

    #[test]
    fn a_route_back_onto_its_own_point_loses_the_loop_when_asked() {
        let p = |x: f32, y: f32| Pos2::new(x, y);
        let loop_pts = [p(0.0, 0.0), p(5.0, 0.0), p(5.0, 5.0), p(0.0, 5.0), p(0.0, 0.0), p(3.0, 0.0)];
        assert_eq!(remove_loops(&loop_pts), vec![p(0.0, 0.0), p(3.0, 0.0)]);
        let straight = [p(0.0, 0.0), p(5.0, 0.0), p(10.0, 0.0)];
        assert_eq!(remove_loops(&straight), straight.to_vec(), "no loop: kept");

        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let mut st = PcbState::new();
        st.route_opts.remove_loops = true;
        st.route_ctx = RouteCtx {
            net: n,
            width: Nm::from_mm(0.25),
            via_dia: Nm::from_mm(0.5),
            via_hole: Nm::from_mm(0.25),
            ..Default::default()
        };
        st.route = loop_pts.to_vec();
        st.layer = Layer::Top;
        let mut changed = false;
        finish(&mut pcb, &mut st, &mut changed);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].points.len(), 2, "the loop is cut");
    }

    #[test]
    fn options_size_the_route_and_the_corner_style_shapes_the_way() {
        let mut pcb = board();
        let n = pcb.add_net("N", NetClass::DEFAULT);
        let a = part(&mut pcb, "R1", 10.0, 10.0, n);
        let mut st = PcbState::new();
        st.route_opts.width = WidthSource::Custom;
        st.route_opts.custom_width = 0.6;
        st.route_opts.via_from_rule = false;
        st.route_opts.custom_via = [0.8, 0.4];
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        assert_eq!(
            (st.route_ctx.width, st.route_ctx.via_dia, st.route_ctx.via_hole),
            (Nm::from_mm(0.6), Nm::from_mm(0.8), Nm::from_mm(0.4))
        );
        st.route_opts.width = WidthSource::Preferred;
        st.width = 0.35;
        st.route_ctx = RouteCtx::default();
        st.route.clear();
        let start = pad_centre(&pcb, a, "1");
        start_route(&mut pcb, &mut st, start);
        assert_eq!(st.route_ctx.width, Nm::from_mm_f32(0.35), "the preferred width of the editor");

        // Orthogonal corners: the Ignore way has an L, not a 45° corner.
        st.route_ctx.mode = RouterMode::Ignore;
        st.route_opts.corners = CornerStyle::Orthogonal90;
        let far = Pos2::new(start.x + 10.0, start.y + 4.0);
        click(&mut pcb, &mut st, far, far, 0.05, &mut changed);
        assert_eq!(pcb.tracks.last().unwrap().points.len(), 3, "a corner");
        assert_eq!(pcb.tracks.last().unwrap().points[1], pt_from_mm_f32([far.x, start.y]), "the L corner");
    }

    #[test]
    fn space_flips_the_straight_corner_and_the_preview_shows_it_at_once() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.route_ctx.mode = RouterMode::Ignore;
        st.route_opts.corners = CornerStyle::Orthogonal90;
        let start = Pos2::new(10.0, 10.0);
        start_route(&mut pcb, &mut st, start);
        let far = Pos2::new(start.x + 10.0, start.y + 4.0);
        // Not flipped: horizontal first.
        let pv = preview(&pcb, &st, Some(far), Some(far), 0.05);
        assert_eq!(pv.pending[1], Pos2::new(far.x, start.y));
        // Space (the Route tool's toggle): vertical first, in the preview and in the committed track.
        st.route_ctx.corner_flip = true;
        let pv = preview(&pcb, &st, Some(far), Some(far), 0.05);
        assert_eq!(pv.pending[1], Pos2::new(start.x, far.y), "the preview turns at once");
        let mut changed = false;
        click(&mut pcb, &mut st, far, far, 0.05, &mut changed);
        assert_eq!(pcb.tracks.last().unwrap().points[1], pt_from_mm_f32([start.x, far.y]), "the committed L");
    }

    #[test]
    fn space_flips_the_45_degree_corner_in_walkaround_too() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.route_ctx.mode = RouterMode::Walkaround;
        st.route_opts.corners = CornerStyle::Diagonal45;
        let start = Pos2::new(10.0, 10.0);
        start_route(&mut pcb, &mut st, start);
        let far = Pos2::new(start.x + 10.0, start.y + 4.0);
        // Not flipped: the 45 degree part first, then straight.
        let pv = preview(&pcb, &st, Some(far), Some(far), 0.05);
        assert!(pv.pending[1].distance(Pos2::new(start.x + 4.0, far.y)) < 1e-3, "45 first: {:?}", pv.pending);
        // Space: straight first, then the 45 degree part into the end.
        st.route_ctx.corner_flip = true;
        let pv = preview(&pcb, &st, Some(far), Some(far), 0.05);
        assert!(
            pv.pending[1].distance(Pos2::new(far.x - 4.0, start.y)) < 1e-3,
            "straight first: {:?}",
            pv.pending
        );
    }

    #[test]
    fn a_preview_shows_the_uncommitted_part_and_the_ghost_of_the_next_segment() {
        let (pcb, n, [a, _, c]) = three_parts();
        let mut st = PcbState::new();
        let mut changed = false;
        let start = pad_centre(&pcb, a, "1");
        click(&mut pcb.clone(), &mut st, start, start, 0.05, &mut changed);
        assert_eq!(st.route_ctx.net, n);
        let p = Pos2::new(20.0, 20.0);
        let pre = preview(&pcb, &st, Some(p), Some(p), 0.05);
        assert!(!pre.pending.is_empty(), "the segment from the last click to the cursor");
        assert_eq!(pre.pending.first(), Some(&start));
        let ghost = pre.ghost.expect("a target is in view");
        assert_eq!(ghost, [p, pad_centre(&pcb, c, "1")], "the ghost runs to the target nearest the cursor");
        assert_eq!(pre.via_ghost, Some(p));
        assert!(!changed);
    }

    #[test]
    fn a_route_clicked_straight_through_a_point_is_one_track() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.layer = Layer::Top;
        st.route_ctx.net = NetId(1);
        st.route_ctx.width = Nm::from_mm(0.25);
        // Two pieces of one route: (0,0)-(2,0) finished at a click, then (2,0)-(4,0) in progress.
        st.route_ctx.done = vec![(Layer::Top, vec![pos2(0.0, 0.0), pos2(2.0, 0.0)])];
        st.route = vec![pos2(2.0, 0.0), pos2(4.0, 0.0)];
        let mut changed = false;
        finish(&mut pcb, &mut st, &mut changed);
        assert!(changed);
        assert_eq!(pcb.tracks.len(), 1, "the two collinear pieces are one track");
        assert_eq!(pcb.tracks[0].points.len(), 2);
        assert_eq!(st.sel, PcbSel::Track(0), "the selection is the merged track");
    }

    /// The crash the user hit on the demo board: a route that only continues an older track straight on (no via) is
    /// folded into it, so the board ends with no more tracks than before; the selection is that track, no panic.
    #[test]
    fn a_route_that_continues_an_older_track_is_folded_in_without_a_panic() {
        let mut pcb = board();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![pt_from_mm_f32([0.0, 0.0]), pt_from_mm_f32([2.0, 0.0])],
            net: NetId(1),
        });
        let mut st = PcbState::new();
        st.layer = Layer::Top;
        st.route_ctx.net = NetId(1);
        st.route_ctx.width = Nm::from_mm(0.25);
        st.route = vec![pos2(2.0, 0.0), pos2(4.0, 0.0)];
        let mut changed = false;
        finish(&mut pcb, &mut st, &mut changed);
        assert!(changed);
        assert_eq!(pcb.tracks.len(), 1, "the new piece joined the older track");
        assert!(pcb.vias.is_empty());
        assert_eq!(st.sel, PcbSel::Track(0));
    }
}
