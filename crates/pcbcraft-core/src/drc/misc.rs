//! DRC checks: ComponentClearance, SilkToSolderMaskClearance, ShortCircuit, UnRoutedNet, RoutingLayers,
//! keep-outs and rooms, MatchedLengths, and the legacy checks of pcb::rules (duplicate designators,
//! components and tracks off the board).
//!
//! Kind names: a check runs when `opts.only` is empty or names its kind. A check whose rule kind has
//! rules in the set runs only if one of them is enabled (disabled rules are skipped); with no rule of
//! that kind in the set the defaults apply. Keep-outs and rooms use the kind name "KeepOut", the legacy
//! checks "Legacy" (they have no rule kind of their own).
//!
//! Severities: ShortCircuit, ComponentClearance, RoutingLayers, keep-outs and legacy checks are errors.
//! UnRoutedNet's open connections are Info; a note keeps the
//! batch of output checks from failing on a board that is still being routed, and the DRC tab can hide them);
//! dead copper of a pour (`pours`) stays a warning. SilkToSolderMaskClearance and
//! MatchedLengths are warnings: the silk and length numbers are approximations (see below).
//!
//! Approximations: footprint silk arcs and circles are polylines (about 5 degrees per step, the
//! circle uses 36 steps; the chord error is under 0.4% of the radius); lengths count only track
//! segments (no arcs, no vias).

use super::{DrcOptions, Severity, Violation};
use crate::board::connectivity::{self, RatLine};
use crate::board::geom2d::{self, Polygon, Shape};
use crate::board::spatial::{self, BoardIndex, Entry, Obj};
use crate::model::segments_cross;
use crate::model::*;
use crate::units::{Nm, Pt};
use std::f64::consts::{FRAC_PI_2, PI};

/// Kind name of the keep-out and room checks (no rule kind).
const KEEP_OUT: &str = "KeepOut";
/// Kind name of the legacy checks (no rule kind).
const LEGACY: &str = "Legacy";

/// A point in board millimetres.
type V = [f64; 2];

pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    if !pcb.has_board() {
        out.push(Violation {
            rule: "BoardShape".into(),
            severity: Severity::Warning,
            message: "Board has no shape: draw the outline on Board Shape (Mechanical 1) and use Define Board Shape from Selected Objects".into(),
            items: vec![],
            at: [Nm::ZERO; 2],
            layer: None,
        });
    }
    if wanted(opts, "ShortCircuit") && active(pcb, "ShortCircuit") {
        short_circuits(pcb, &mut out);
    }
    if wanted(opts, "UnRoutedNet") && active(pcb, "UnRoutedNet") {
        unrouted_nets(pcb, &mut out);
    }
    if wanted(opts, "ComponentClearance") && active(pcb, "ComponentClearance") {
        component_clearance(pcb, &mut out);
    }
    if wanted(opts, "SilkToSolderMaskClearance") && active(pcb, "SilkToSolderMaskClearance") {
        silk_to_mask(pcb, &mut out);
    }
    if wanted(opts, "RoutingLayers") && active(pcb, "RoutingLayers") {
        routing_layers(pcb, &mut out);
    }
    if wanted(opts, KEEP_OUT) {
        keep_outs(pcb, &mut out);
        rooms(pcb, &mut out);
    }
    if wanted(opts, "MatchedLengths") && active(pcb, "MatchedLengths") {
        matched_lengths(pcb, &mut out);
    }
    if wanted(opts, LEGACY) {
        legacy(pcb, &mut out);
    }
    out
}

// ---------------------------------------------------------------- rule selection

fn wanted(opts: &DrcOptions, kind: &str) -> bool {
    opts.only.is_empty() || opts.only.iter().any(|k| k == kind)
}

/// The kind runs when the set has no rule of it (defaults apply) or at least one of its rules is enabled.
fn active(pcb: &Pcb, kind: &str) -> bool {
    let mut any = false;
    for r in pcb.rules.rules.iter().filter(|r| r.kind.kind_name() == kind) {
        if r.enabled {
            return true;
        }
        any = true;
    }
    !any
}

/// For kinds that carry no value (UnRoutedNet): the object must be matched by an enabled rule of the
/// kind, or the set has no rule of the kind at all.
fn applies(pcb: &Pcb, kind: &str, props: &ObjectProps) -> bool {
    let any = pcb.rules.rules.iter().any(|r| r.kind.kind_name() == kind);
    !any || pcb.rules.rule_for(kind, props).is_some()
}

fn net_props(pcb: &Pcb, id: NetId) -> ObjectProps {
    match pcb.net(id) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

fn net_name(pcb: &Pcb, id: NetId) -> String {
    pcb.net(id).map(|n| n.name.clone()).unwrap_or_else(|| "(no net)".into())
}

// ---------------------------------------------------------------- geometry helpers

fn mm(p: Pt) -> V {
    [p[0].mm64(), p[1].mm64()]
}

fn to_pt(v: V) -> Pt {
    [Nm::from_mm(v[0]), Nm::from_mm(v[1])]
}

fn dist(a: V, b: V) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A footprint-local point (mm) in board millimetres: mirrored for a bottom part, turned, then moved.
fn to_board(f: &Footprint, p: V) -> V {
    let x = if f.bottom { -p[0] } else { p[0] };
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    let [px, py] = mm(f.pos);
    [px + x * c - p[1] * s, py + x * s + p[1] * c]
}

fn ring_shape(ring: Vec<V>) -> Shape {
    vec![Polygon {
        outer: ring.into_iter().map(to_pt).collect(),
        holes: vec![],
    }]
}

fn circle_shape(c: V, r: f64) -> Shape {
    let ring = (0..24).map(|i| {
        let t = 2.0 * PI * i as f64 / 24.0;
        [c[0] + r * t.cos(), c[1] + r * t.sin()]
    });
    ring_shape(ring.collect())
}

/// A stroke of width `2r` from `a` to `b` with round ends (a convex polygon).
fn capsule(a: V, b: V, r: f64) -> Shape {
    if dist(a, b) < 1e-9 {
        return circle_shape(a, r);
    }
    let ang = (b[1] - a[1]).atan2(b[0] - a[0]);
    const N: usize = 8;
    let mut ring = Vec::with_capacity(2 * N + 2);
    for i in 0..=N {
        let t = ang - FRAC_PI_2 + PI * i as f64 / N as f64;
        ring.push([b[0] + r * t.cos(), b[1] + r * t.sin()]);
    }
    for i in 0..=N {
        let t = ang + FRAC_PI_2 + PI * i as f64 / N as f64;
        ring.push([a[0] + r * t.cos(), a[1] + r * t.sin()]);
    }
    ring_shape(ring)
}

/// A polyline stroked with `width`, one capsule per step (all in one shape).
fn stroke(pts: &[V], width: Nm) -> Shape {
    let r = (width.mm64() / 2.0).max(0.001);
    pts.windows(2).flat_map(|s| capsule(s[0], s[1], r)).collect()
}

/// Board-millimetre points of a footprint graphic on the overlay layers, or `None` for other layers.
fn graphic_shape(f: &Footprint, g: &FpGraphic) -> Option<Shape> {
    let overlay = |l: &Layer| matches!(l, Layer::TopOverlay | Layer::BottomOverlay);
    let local = |p: V| to_board(f, p);
    match g {
        FpGraphic::Line { layer, a, b, width } if overlay(layer) => Some(stroke(&[local(mm(*a)), local(mm(*b))], *width)),
        FpGraphic::Circle { layer, c, r, width } if overlay(layer) => {
            let (c, r) = (mm(*c), r.mm64());
            let pts: Vec<V> = (0..=36)
                .map(|i| {
                    let t = 2.0 * PI * i as f64 / 36.0;
                    local([c[0] + r * t.cos(), c[1] + r * t.sin()])
                })
                .collect();
            Some(stroke(&pts, *width))
        }
        FpGraphic::Arc {
            layer,
            c,
            r,
            start_deg,
            end_deg,
            width,
        } if overlay(layer) => {
            let (c, r) = (mm(*c), r.mm64());
            let start = (*start_deg as f64).to_radians();
            let sweep = ((*end_deg - *start_deg) as f64).rem_euclid(360.0).to_radians();
            let steps = ((sweep.to_degrees() / 5.0).ceil() as usize).max(1);
            let pts: Vec<V> = (0..=steps)
                .map(|i| {
                    let t = start + sweep * i as f64 / steps as f64;
                    local([c[0] + r * t.cos(), c[1] + r * t.sin()])
                })
                .collect();
            Some(stroke(&pts, *width))
        }
        _ => None,
    }
}

/// Courtyard of a placed footprint in board millimetres (its four corners), or the position when
/// the definition is missing.
fn courtyard_corners(pcb: &Pcb, f: &Footprint) -> Vec<V> {
    match pcb.def_of(f) {
        Some(def) => {
            let [a, b] = def.courtyard_box().map(mm);
            [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
                .into_iter()
                .map(|p| to_board(f, p))
                .collect()
        }
        None => vec![mm(f.pos)],
    }
}

fn courtyard_shape(corners: &[V]) -> Shape {
    if corners.len() == 1 {
        return circle_shape(corners[0], 0.001);
    }
    ring_shape(corners.to_vec())
}

/// Ray-casting point-in-polygon test.
fn inside(poly: &[V], p: V) -> bool {
    let n = poly.len();
    let mut inside = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn midpoint(r: &RatLine) -> Pt {
    [Nm((r.a[0].0 + r.b[0].0) / 2), Nm((r.a[1].0 + r.b[1].0) / 2)]
}

// ---------------------------------------------------------------- electrical checks

/// ShortCircuit: copper of two nets touching, unless the pair's rule allows it.
fn short_circuits(pcb: &Pcb, out: &mut Vec<Violation>) {
    let conn = connectivity::analyze(pcb);
    for s in connectivity::shorts(pcb, &conn) {
        if s.nets.0 == s.nets.1 {
            continue;
        }
        let (pa, pb) = (pcb.item_props(s.a), pcb.item_props(s.b));
        if pcb.rules.short_circuit_allowed(&pa, &pb) {
            continue;
        }
        out.push(Violation {
            rule: "ShortCircuit".into(),
            severity: Severity::Error,
            message: format!("Short circuit between {} and {}", net_name(pcb, s.nets.0), net_name(pcb, s.nets.1)),
            items: vec![s.a, s.b],
            at: s.at,
            layer: pa.layer,
        });
    }
}

/// UnRoutedNet: a net whose pads and tracks do not form one cluster. Reported at the midpoint of the
/// first missing connection (ratsnest line) of the net.
fn unrouted_nets(pcb: &Pcb, out: &mut Vec<Violation>) {
    let conn = connectivity::analyze(pcb);
    let rats = connectivity::ratsnest(pcb, &conn);
    for (net, n) in connectivity::unrouted(pcb, &conn) {
        if !applies(pcb, "UnRoutedNet", &net_props(pcb, net)) {
            continue;
        }
        let at = rats.iter().find(|r| r.net == net).map(midpoint).unwrap_or([Nm::ZERO; 2]);
        out.push(Violation {
            rule: "UnRoutedNet".into(),
            severity: Severity::Info,
            message: format!("Net {} has {} unrouted connections", net_name(pcb, net), n),
            items: vec![],
            at,
            layer: None,
        });
    }
}

/// RoutingLayers: a track or arc on a layer its net may not use.
fn routing_layers(pcb: &Pcb, out: &mut Vec<Violation>) {
    let mut check_one = |net: NetId, layer: Layer, item: BoardItem, at: Pt| {
        let props = net_props(pcb, net);
        let allowed = pcb.rules.routing_layers(&props);
        if allowed.contains(&layer) {
            return;
        }
        let names: Vec<String> = allowed.iter().map(|l| l.name()).collect();
        out.push(Violation {
            rule: "RoutingLayers".into(),
            severity: Severity::Error,
            message: format!(
                "{} on {} is not a routing layer of net {} (allowed: {})",
                kind_word(&item),
                layer.name(),
                net_name(pcb, net),
                names.join(", ")
            ),
            items: vec![item],
            at,
            layer: Some(layer),
        });
    };
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if let Some(&p) = t.points.first() {
            check_one(t.net, t.layer, BoardItem::TrackSeg { track: ti, seg: 0 }, p);
        }
    }
    for (ai, a) in pcb.arcs.iter().enumerate() {
        check_one(a.net, a.layer, BoardItem::Arc(ai), a.center);
    }
}

fn kind_word(item: &BoardItem) -> &'static str {
    match item {
        BoardItem::Arc(_) => "Arc",
        _ => "Track",
    }
}

/// MatchedLengths: each net of a length group within tolerance of the group's target (or of the
/// longest net when the target is 0). Lengths are the sums of the track segments of each net.
/// Members of a group are nets (routed length, as the length report counts it) and xSignals (their
/// copper path, see `board::xsignals`). A member outside its tolerance is a warning.
fn matched_lengths(pcb: &Pcb, out: &mut Vec<Violation>) {
    for row in crate::board::xsignals::group_report(pcb) {
        if row.within || row.error.is_some() {
            continue;
        }
        out.push(Violation {
            rule: "MatchedLengths".into(),
            severity: Severity::Warning,
            message: format!(
                "{} {} is {:.2}mm long, {:+.2}mm from the {:.2}mm target of {} (tolerance {:.2}mm)",
                row.kind, row.member, row.length_mm, row.delta_mm, row.target_mm, row.group, row.tolerance_mm
            ),
            items: vec![],
            at: row.at,
            layer: None,
        });
    }
}

// ---------------------------------------------------------------- clearances

struct Part {
    bottom: bool,
    shape: Shape,
    props: ObjectProps,
    des: String,
    /// The courtyard is an estimate (KiCad import): the pair is not checked, as in KiCad's DRC.
    estimated: bool,
}

/// ComponentClearance: courtyards of two components on the same side closer than the rule.
fn component_clearance(pcb: &Pcb, out: &mut Vec<Violation>) {
    let parts: Vec<Part> = pcb
        .footprints
        .iter()
        .enumerate()
        .filter(|(_, f)| pcb.def_of(f).is_some())
        .map(|(_, f)| {
            let side = if f.bottom { Layer::Bottom } else { Layer::Top };
            Part {
                bottom: f.bottom,
                shape: courtyard_shape(&courtyard_corners(pcb, f)),
                props: ObjectProps {
                    component: Some(f.designator.clone()),
                    footprint: Some(f.footprint.clone()),
                    layer: Some(side),
                    ..Default::default()
                },
                des: f.designator.clone(),
                estimated: pcb.def_of(f).is_some_and(|d| d.courtyard_estimated),
            }
        })
        .collect();
    // Broad phase: the courtyard boxes, grown by the largest component clearance a rule gives. Only
    // the parts whose boxes come that close are compared (the same pairs as the all-pairs loop).
    let grow = max_component_clearance(pcb).0 as f64 + spatial::SLACK_NM;
    let index = BoardIndex::new(
        parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let (min, max) = spatial::shape_box(&p.shape)?;
                Some(Entry {
                    obj: Obj::Key(i),
                    layer: None,
                    min,
                    max,
                })
            })
            .collect(),
    );
    for (i, a) in parts.iter().enumerate() {
        let Some((amin, amax)) = spatial::shape_box(&a.shape) else { continue };
        let mut near = keys(&index.in_rect([amin[0] - grow, amin[1] - grow], [amax[0] + grow, amax[1] + grow]));
        near.retain(|&j| j > i);
        near.sort_unstable();
        for j in near {
            let b = &parts[j];
            if a.bottom != b.bottom || a.estimated || b.estimated {
                continue;
            }
            let min = pcb.rules.component_clearance(&a.props, &b.props);
            let (gap, _, at) = geom2d::distance(&a.shape, &b.shape);
            if min <= Nm::ZERO {
                // The rule allows the courtyards to touch, but not to overlap (KiCad's courtyards_overlap).
                if gap == Nm::ZERO && courtyards_overlap(&a.shape, &b.shape) {
                    out.push(Violation {
                        rule: "ComponentClearance".into(),
                        severity: Severity::Error,
                        message: format!("Courtyards of {} and {} overlap", a.des, b.des),
                        items: vec![],
                        at,
                        layer: a.props.layer,
                    });
                }
                continue;
            }
            if gap < min {
                out.push(Violation {
                    rule: "ComponentClearance".into(),
                    severity: Severity::Error,
                    message: format!("Courtyard gap {:.3}mm < {:.3}mm between {} and {}", gap.mm(), min.mm(), a.des, b.des),
                    items: vec![],
                    at,
                    layer: a.props.layer,
                });
            }
        }
    }
}

/// True when two courtyards share area. Shapes that only touch along an edge or corner have no area
/// in common and do not count (a sliver of rounding noise is below the threshold).
fn courtyards_overlap(a: &Shape, b: &Shape) -> bool {
    const MIN_AREA_MM2: f64 = 1e-6;
    geom2d::area_mm2(&geom2d::intersection(a, b)) > MIN_AREA_MM2
}

/// The positions (`Obj::Key`) of the entries, in the order given.
fn keys(entries: &[Entry]) -> Vec<usize> {
    entries
        .iter()
        .filter_map(|e| match e.obj {
            Obj::Key(k) => Some(k),
            _ => None,
        })
        .collect()
}

/// Largest ComponentClearance value of any rule, or the default: an upper bound for any pair.
fn max_component_clearance(pcb: &Pcb) -> Nm {
    let default = match default_kind("ComponentClearance") {
        Some(RuleKind::ComponentClearance { min }) => min,
        _ => Nm::ZERO,
    };
    pcb.rules
        .rules
        .iter()
        .filter_map(|r| match &r.kind {
            RuleKind::ComponentClearance { min } => Some(*min),
            _ => None,
        })
        .fold(default, Nm::max)
}

/// Largest SilkToPad value of any rule, or the default: an upper bound for any silk-to-pad pair.
fn max_silk_to_pad(pcb: &Pcb) -> Nm {
    let default = match default_kind("SilkToSolderMaskClearance") {
        Some(RuleKind::SilkToPad { min }) => min,
        _ => Nm::ZERO,
    };
    pcb.rules
        .rules
        .iter()
        .filter_map(|r| match &r.kind {
            RuleKind::SilkToPad { min } => Some(*min),
            _ => None,
        })
        .fold(default, Nm::max)
}

/// SilkToSolderMaskClearance: silkscreen on one side closer to a pad's mask opening (pad shape plus
/// mask expansion) than the rule. Silk = footprint graphics on the overlay layers of that side, and
/// board lines, arcs and texts on the side's overlay layer. Warning.
fn silk_to_mask(pcb: &Pcb, out: &mut Vec<Violation>) {
    let sides = [(false, Layer::TopOverlay, Layer::TopSolder), (true, Layer::BottomOverlay, Layer::BottomSolder)];
    for (bottom, overlay, solder) in sides {
        // Mask openings of the pads on this side.
        let mut masks: Vec<(BoardItem, Shape, String)> = vec![];
        for (fi, f) in pcb.footprints.iter().enumerate() {
            let Some(def) = pcb.def_of(f) else { continue };
            for (pi, pad) in def.pads.iter().enumerate() {
                let item = BoardItem::Pad { fp: fi, pad: pi };
                let shape = geom2d::item_shape(pcb, item, solder);
                if !shape.is_empty() {
                    masks.push((item, shape, format!("pad {} of {}", pad.number, f.designator)));
                }
            }
        }
        // Silk objects: (shape, board items, label).
        let mut silk: Vec<(Shape, Vec<BoardItem>, String)> = vec![];
        for f in pcb.footprints.iter().filter(|f| f.bottom == bottom) {
            let Some(def) = pcb.def_of(f) else { continue };
            for g in &def.graphics {
                if let Some(shape) = graphic_shape(f, g) {
                    silk.push((shape, vec![], format!("silkscreen of {}", f.designator)));
                }
            }
        }
        for i in 0..pcb.lines.len() {
            let shape = geom2d::item_shape(pcb, BoardItem::Line(i), overlay);
            if !shape.is_empty() {
                silk.push((shape, vec![BoardItem::Line(i)], format!("line {i} on {}", overlay.name())));
            }
        }
        for i in 0..pcb.arcs.len() {
            let shape = geom2d::item_shape(pcb, BoardItem::Arc(i), overlay);
            if !shape.is_empty() {
                silk.push((shape, vec![BoardItem::Arc(i)], format!("arc {i} on {}", overlay.name())));
            }
        }
        for i in 0..pcb.texts.len() {
            let shape = geom2d::item_shape(pcb, BoardItem::Text(i), overlay);
            if !shape.is_empty() {
                silk.push((shape, vec![BoardItem::Text(i)], format!("text '{}'", pcb.texts[i].text)));
            }
        }
        // Broad phase: the mask openings in an index, the rule of each one looked up once. A silk
        // shape is compared only with the openings whose boxes lie within the largest rule of it.
        let mins: Vec<Nm> = masks.iter().map(|(item, _, _)| pcb.rules.silk_to_pad(&pcb.item_props(*item))).collect();
        let grow = max_silk_to_pad(pcb).0 as f64 + spatial::SLACK_NM;
        let index = BoardIndex::new(
            masks
                .iter()
                .enumerate()
                .filter_map(|(k, (_, mask, _))| {
                    let (min, max) = spatial::shape_box(mask)?;
                    Some(Entry {
                        obj: Obj::Key(k),
                        layer: None,
                        min,
                        max,
                    })
                })
                .collect(),
        );
        for (shape, items, label) in &silk {
            let Some((smin, smax)) = spatial::shape_box(shape) else { continue };
            let mut near = keys(&index.in_rect([smin[0] - grow, smin[1] - grow], [smax[0] + grow, smax[1] + grow]));
            near.sort_unstable();
            for k in near {
                let (pad_item, mask, pad_label) = &masks[k];
                let min = mins[k];
                let (gap, _, at) = geom2d::distance(shape, mask);
                if gap < min {
                    let mut all = items.clone();
                    all.push(*pad_item);
                    out.push(Violation {
                        rule: "SilkToSolderMaskClearance".into(),
                        severity: Severity::Warning,
                        message: format!("{label} is {:.3}mm from {pad_label} (min {:.3}mm)", gap.mm(), min.mm()),
                        items: all,
                        at,
                        layer: Some(overlay),
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------- keep-outs and rooms

/// Keep-out violations (errors): tracks, vias, pads and (optionally) components inside a keep-out.
/// Port of `pcb::obj_graphics::violations`. A track counts when one of its points or segment
/// midpoints is inside. Copper pours are not checked (the model has no pour shapes yet).
fn keep_outs(pcb: &Pcb, out: &mut Vec<Violation>) {
    for k in &pcb.keepouts {
        let poly: Vec<V> = k.outline.iter().map(|p| mm(*p)).collect();
        if poly.len() < 3 {
            continue;
        }
        let scope = k.layer;
        let in_scope = |l: Layer| scope.is_none_or(|s| s == l);
        let on_copper = scope.is_none_or(|l| l.is_copper());
        let err = |message: String, items: Vec<BoardItem>, at: Pt, layer: Option<Layer>| Violation {
            rule: KEEP_OUT.into(),
            severity: Severity::Error,
            message,
            items,
            at,
            layer,
        };
        if k.rules.tracks {
            for (ti, t) in pcb.tracks.iter().enumerate().filter(|(_, t)| in_scope(t.layer)) {
                let hit = (0..t.points.len().saturating_sub(1)).find(|&s| {
                    let (a, b) = (mm(t.points[s]), mm(t.points[s + 1]));
                    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    inside(&poly, a) || inside(&poly, b) || inside(&poly, mid)
                });
                if let Some(seg) = hit {
                    out.push(err(
                        format!("Keepout violation: track on {} inside a keep-out", t.layer.name()),
                        vec![BoardItem::TrackSeg { track: ti, seg }],
                        t.points[seg],
                        Some(t.layer),
                    ));
                }
            }
        }
        if k.rules.vias && on_copper {
            for (vi, v) in pcb.vias.iter().enumerate().filter(|(_, v)| inside(&poly, mm(v.pos))) {
                let [x, y] = mm(v.pos);
                out.push(err(
                    format!("Keepout violation: via at {x:.2}, {y:.2}mm inside a keep-out"),
                    vec![BoardItem::Via(vi)],
                    v.pos,
                    None,
                ));
            }
        }
        for (fi, f) in pcb.footprints.iter().enumerate() {
            let side = if f.bottom { Layer::Bottom } else { Layer::Top };
            if k.rules.pads {
                if let Some(def) = pcb.def_of(f) {
                    for (pi, pad) in def.pads.iter().enumerate() {
                        let through = matches!(pad.layers, PadLayers::Through);
                        let applies = if through { on_copper } else { in_scope(side) };
                        let world = to_board(f, mm(pad.pos));
                        if applies && inside(&poly, world) {
                            let layer = if through { None } else { Some(side) };
                            out.push(err(
                                format!("Keepout violation: pad {} of {} inside a keep-out", pad.number, f.designator),
                                vec![BoardItem::Pad { fp: fi, pad: pi }],
                                to_pt(world),
                                layer,
                            ));
                        }
                    }
                }
            }
            if k.rules.components && in_scope(side) && inside(&poly, mm(f.pos)) {
                out.push(err(
                    format!("Keepout violation: component {} inside a keep-out", f.designator),
                    vec![],
                    f.pos,
                    Some(side),
                ));
            }
        }
    }
}

/// Room membership (warnings): a member outside its room, or a non-member inside it.
fn rooms(pcb: &Pcb, out: &mut Vec<Violation>) {
    for r in &pcb.rooms {
        let poly: Vec<V> = r.outline.iter().map(|p| mm(*p)).collect();
        if poly.len() < 3 {
            continue;
        }
        for f in &pcb.footprints {
            let member = f.uid != 0 && r.components.contains(&f.uid);
            let inside_room = inside(&poly, mm(f.pos));
            let message = if member && !inside_room {
                format!("Component {} outside its room", f.designator)
            } else if !member && inside_room {
                format!("Component {} is inside {} but not a member", f.designator, r.name)
            } else {
                continue;
            };
            out.push(Violation {
                rule: KEEP_OUT.into(),
                severity: Severity::Warning,
                message,
                items: vec![],
                at: f.pos,
                layer: Some(Layer::Rooms),
            });
        }
    }
}

// ---------------------------------------------------------------- legacy checks

/// Duplicate designators and components or tracks off the board (errors). Port of the checks of
/// `pcb::rules::drc` that no rule kind covers.
fn legacy(pcb: &Pcb, out: &mut Vec<Violation>) {
    let mut seen: Vec<&str> = vec![];
    for f in &pcb.footprints {
        if seen.contains(&f.designator.as_str()) {
            out.push(legacy_error(format!("Duplicate designator {}", f.designator), vec![], f.pos));
        }
        seen.push(&f.designator);
        if !footprint_on_board(pcb, &courtyard_corners(pcb, f)) {
            out.push(legacy_error(format!("Component {} is outside the board outline", f.designator), vec![], f.pos));
        }
    }
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if !track_on_board(pcb, &t.points) {
            let at = t.points.iter().copied().find(|&p| !point_on_board(pcb, mm(p))).unwrap_or(t.points[0]);
            out.push(legacy_error(
                format!("Track on {} leaves the board outline", t.layer.name()),
                vec![BoardItem::TrackSeg { track: ti, seg: 0 }],
                at,
            ));
        }
    }
}

fn legacy_error(message: String, items: Vec<BoardItem>, at: Pt) -> Violation {
    Violation {
        rule: LEGACY.into(),
        severity: Severity::Error,
        message,
        items,
        at,
        layer: None,
    }
}

/// Board extent (rectangle) or the outline polygon's bounding box, in millimetres.
fn extent_mm(pcb: &Pcb) -> (V, V) {
    match pcb.board_bounds() {
        Some((lo, hi)) => ([lo[0].mm64(), lo[1].mm64()], [hi[0].mm64(), hi[1].mm64()]),
        None => ([0.0, 0.0], [0.0, 0.0]),
    }
}

fn point_on_board(pcb: &Pcb, p: V) -> bool {
    match &pcb.outline {
        Some(_) => pcb.board_contains(to_pt(p)),
        None => {
            let (lo, hi) = extent_mm(pcb);
            p[0] >= lo[0] && p[0] <= hi[0] && p[1] >= lo[1] && p[1] <= hi[1]
        }
    }
}

fn outline_edges(pcb: &Pcb) -> Vec<(Pt, Pt)> {
    match &pcb.outline {
        Some(poly) if poly.len() >= 3 => (0..poly.len()).map(|i| (poly[i], poly[(i + 1) % poly.len()])).collect(),
        _ => vec![],
    }
}

/// The footprint's corners (a polygon) lie on the board: all corners on the board, no outline edge
/// crossing the box and no outline corner inside it. Rectangular boards: the box is inside the extent.
fn footprint_on_board(pcb: &Pcb, corners: &[V]) -> bool {
    if pcb.outline.is_none() {
        return corners.iter().all(|&c| point_on_board(pcb, c));
    }
    if !corners.iter().all(|&c| point_on_board(pcb, c)) {
        return false;
    }
    let ring: Vec<Pt> = corners.iter().map(|&c| to_pt(c)).collect();
    let box_edges: Vec<(Pt, Pt)> = (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])).collect();
    let edges = outline_edges(pcb);
    if edges.iter().any(|&(a, b)| box_edges.iter().any(|&(c, d)| segments_cross(a, b, c, d))) {
        return false;
    }
    !edges.iter().any(|&(a, _)| inside(corners, mm(a)))
}

/// The track through `pts` stays on the board.
fn track_on_board(pcb: &Pcb, pts: &[Pt]) -> bool {
    if !pts.iter().all(|&p| point_on_board(pcb, mm(p))) {
        return false;
    }
    let edges = outline_edges(pcb);
    pts.windows(2).all(|s| !edges.iter().any(|&(a, b)| segments_cross(a, b, s[0], s[1])))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn mm_pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn fp(def: &str, des: &str, x: f64, y: f64, bottom: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def.into(),
            designator: des.into(),
            comment: String::new(),
            pos: mm_pt(x, y),
            rot_deg: 0.0,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn track(layer: Layer, net: NetId, pts: &[(f64, f64)]) -> Track {
        Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|&(x, y)| mm_pt(x, y)).collect(),
            net,
        }
    }

    fn board(footprints: Vec<Footprint>, tracks: Vec<Track>) -> Pcb {
        let mut pcb = Pcb {
            footprints,
            tracks,
            ..Pcb::default()
        };
        pcb.ensure_defs();
        pcb
    }

    fn run(pcb: &Pcb, only: &[&str]) -> Vec<Violation> {
        check(
            pcb,
            &DrcOptions {
                only: only.iter().map(|s| s.to_string()).collect(),
                max: 0,
            },
        )
    }

    fn pad_world(pcb: &Pcb, fi: usize, pad: usize) -> V {
        let f = &pcb.footprints[fi];
        let def = pcb.def_of(f).expect("definition");
        to_board(f, mm(def.pads[pad].pos))
    }

    #[test]
    fn short_circuit_between_two_nets_is_an_error() {
        let mut pcb = board(vec![], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, gnd, &[(10.0, 10.0), (30.0, 10.0)]),
            track(Layer::Top, vcc, &[(20.0, 5.0), (20.0, 15.0)]),
        ];
        let v = run(&pcb, &["ShortCircuit"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Error);
        assert_eq!(v[0].message, "Short circuit between GND and VCC");
        assert_eq!(v[0].layer, Some(Layer::Top));
    }

    #[test]
    fn same_net_crossing_is_not_a_short() {
        let mut pcb = board(vec![], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, gnd, &[(10.0, 10.0), (30.0, 10.0)]),
            track(Layer::Top, gnd, &[(20.0, 5.0), (20.0, 15.0)]),
        ];
        assert!(run(&pcb, &["ShortCircuit"]).is_empty());
    }

    #[test]
    fn short_allowed_by_rule_is_skipped() {
        let mut pcb = board(vec![], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, gnd, &[(10.0, 10.0), (30.0, 10.0)]),
            track(Layer::Top, vcc, &[(20.0, 5.0), (20.0, 15.0)]),
        ];
        for r in pcb.rules.rules.iter_mut() {
            if let RuleKind::ShortCircuit { allowed } = &mut r.kind {
                *allowed = true;
            }
        }
        assert!(run(&pcb, &["ShortCircuit"]).is_empty());
    }

    #[test]
    fn disabled_short_rule_is_skipped() {
        let mut pcb = board(vec![], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, gnd, &[(10.0, 10.0), (30.0, 10.0)]),
            track(Layer::Top, vcc, &[(20.0, 5.0), (20.0, 15.0)]),
        ];
        pcb.rules.set_enabled("ShortCircuit", false).unwrap();
        assert!(run(&pcb, &["ShortCircuit"]).is_empty());
    }

    #[test]
    fn two_pads_of_one_net_without_copper_are_unrouted() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.0, 40.0, false)], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        pcb.set_pad_net(0, "1", gnd);
        pcb.set_pad_net(1, "1", gnd);
        let v = run(&pcb, &["UnRoutedNet"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Info, "open connections are a note");
        assert_eq!(v[0].message, "Net GND has 1 unrouted connections");
    }

    #[test]
    fn copper_between_the_pads_routes_the_net() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.0, 40.0, false)], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        pcb.set_pad_net(0, "1", gnd);
        pcb.set_pad_net(1, "1", gnd);
        let (p, q) = (pad_world(&pcb, 0, 0), pad_world(&pcb, 1, 0));
        pcb.tracks = vec![track(Layer::Top, gnd, &[(p[0], p[1]), (p[0], q[1]), (q[0], q[1])])];
        assert!(run(&pcb, &["UnRoutedNet"]).is_empty());
    }

    #[test]
    fn overlapping_courtyards_on_one_side_are_an_error() {
        let pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.2, 20.0, false)], vec![]);
        let v = run(&pcb, &["ComponentClearance"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Error);
        assert!(v[0].message.contains("R1") && v[0].message.contains("R2"), "{}", v[0].message);
    }

    #[test]
    fn estimated_courtyard_is_not_checked() {
        // Two overlapping 0603 footprints: a violation, unless one courtyard is only an estimate.
        let overlapping = || board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.2, 20.0, false)], vec![]);
        assert_eq!(run(&overlapping(), &["ComponentClearance"]).len(), 1);
        let mut pcb = overlapping();
        pcb.fp_defs.get_mut("RES-0603").expect("definition").courtyard_estimated = true;
        assert!(run(&pcb, &["ComponentClearance"]).is_empty(), "estimated courtyards are skipped");
    }

    #[test]
    fn distant_or_opposite_side_courtyards_are_fine() {
        let far = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 40.0, 20.0, false)], vec![]);
        assert!(run(&far, &["ComponentClearance"]).is_empty());
        let opposite = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.2, 20.0, true)], vec![]);
        assert!(run(&opposite, &["ComponentClearance"]).is_empty());
    }

    #[test]
    fn component_clearance_rule_of_zero_lets_courtyards_touch_but_not_overlap() {
        // Courtyard width of the 0603 box: R2 placed one width to the right just touches R1.
        let probe = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false)], vec![]);
        let [a, b] = probe.def_of(&probe.footprints[0]).expect("definition").courtyard_box();
        let width = (b[0].mm() - a[0].mm()) as f64;
        let with_zero = |x: f64| {
            let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", x, 20.0, false)], vec![]);
            for r in pcb.rules.rules.iter_mut() {
                if let RuleKind::ComponentClearance { min } = &mut r.kind {
                    *min = Nm::ZERO;
                }
            }
            pcb
        };
        assert!(run(&with_zero(20.0 + width), &["ComponentClearance"]).is_empty(), "touching courtyards pass");
        let v = run(&with_zero(20.0 + width - 0.2), &["ComponentClearance"]);
        assert_eq!(v.len(), 1, "overlapping courtyards are an error even with a rule of zero: {v:?}");
        assert!(v[0].message.contains("overlap"), "{}", v[0].message);
    }

    #[test]
    fn silk_line_over_a_pad_is_a_warning() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false)], vec![]);
        let p = pad_world(&pcb, 0, 0);
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::TopOverlay,
            a: [Nm::from_mm(p[0]), Nm::from_mm(p[1] - 1.0)],
            b: [Nm::from_mm(p[0]), Nm::from_mm(p[1] + 1.0)],
            width: Nm::from_mm(0.15),
        });
        let v = run(&pcb, &["SilkToSolderMaskClearance"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Warning);
        assert!(v[0].message.starts_with("line 0 on Top Overlay"), "{}", v[0].message);
    }

    #[test]
    fn far_silk_and_silk_on_the_other_side_are_fine() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false)], vec![]);
        let p = pad_world(&pcb, 0, 0);
        // Far away on the top side.
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::TopOverlay,
            a: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            b: [Nm::from_mm(6.0), Nm::from_mm(5.0)],
            width: Nm::from_mm(0.15),
        });
        // Over the top-only pad, but on the bottom overlay: the pad has no bottom mask opening.
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::BottomOverlay,
            a: [Nm::from_mm(p[0]), Nm::from_mm(p[1] - 1.0)],
            b: [Nm::from_mm(p[0]), Nm::from_mm(p[1] + 1.0)],
            width: Nm::from_mm(0.15),
        });
        assert!(run(&pcb, &["SilkToSolderMaskClearance"]).is_empty());
    }

    #[test]
    fn footprint_silk_over_a_pad_is_a_warning() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false)], vec![]);
        // A silk line through the footprint origin, which lies between the two pads; extend it onto a pad.
        let def = pcb.fp_defs.get_mut("RES-0603").unwrap();
        let pad = def.pads[0].pos;
        def.graphics.push(FpGraphic::Line {
            layer: Layer::TopOverlay,
            a: [pad[0], Nm::from_mm(-1.0)],
            b: [pad[0], Nm::from_mm(1.0)],
            width: Nm::from_mm(0.15),
        });
        let v = run(&pcb, &["SilkToSolderMaskClearance"]);
        assert!(v.iter().any(|x| x.message.starts_with("silkscreen of R1")), "{v:?}");
    }

    #[test]
    fn track_on_a_layer_the_rules_forbid_is_an_error() {
        let mut pcb = board(vec![], vec![]);
        pcb.tracks = vec![track(Layer::Mid(1), NetId::NONE, &[(10.0, 10.0), (30.0, 10.0)])];
        let v = run(&pcb, &["RoutingLayers"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Error);
        assert!(v[0].message.starts_with("Track on Mid-Layer 1 is not a routing layer"), "{}", v[0].message);
    }

    #[test]
    fn top_track_and_allowed_inner_layer_are_fine() {
        let mut pcb = board(vec![], vec![]);
        pcb.tracks = vec![track(Layer::Top, NetId::NONE, &[(10.0, 10.0), (30.0, 10.0)])];
        assert!(run(&pcb, &["RoutingLayers"]).is_empty());
        pcb.tracks = vec![track(Layer::Mid(1), NetId::NONE, &[(10.0, 10.0), (30.0, 10.0)])];
        pcb.rules.allow_layer(Layer::Mid(1));
        assert!(run(&pcb, &["RoutingLayers"]).is_empty());
    }

    #[test]
    fn track_inside_a_keep_out_is_an_error() {
        let mut pcb = board(vec![], vec![track(Layer::Top, NetId::NONE, &[(5.0, 20.0), (35.0, 20.0)])]);
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::Top),
            outline: vec![mm_pt(10.0, 10.0), mm_pt(30.0, 10.0), mm_pt(30.0, 30.0), mm_pt(10.0, 30.0)],
            rules: KeepOutRules::default(),
        });
        let v = run(&pcb, &["KeepOut"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].message, "Keepout violation: track on Top Layer inside a keep-out");
        assert_eq!(v[0].severity, Severity::Error);
    }

    #[test]
    fn keep_out_that_forbids_nothing_or_a_track_outside_is_fine() {
        let mut pcb = board(vec![], vec![track(Layer::Top, NetId::NONE, &[(5.0, 40.0), (35.0, 40.0)])]);
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::Top),
            outline: vec![mm_pt(10.0, 10.0), mm_pt(30.0, 10.0), mm_pt(30.0, 30.0), mm_pt(10.0, 30.0)],
            rules: KeepOutRules::default(),
        });
        assert!(run(&pcb, &["KeepOut"]).is_empty());
        pcb.tracks = vec![track(Layer::Top, NetId::NONE, &[(5.0, 20.0), (35.0, 20.0)])];
        pcb.keepouts[0].rules = KeepOutRules {
            tracks: false,
            vias: false,
            pads: false,
            copper_pours: false,
            components: false,
        };
        assert!(run(&pcb, &["KeepOut"]).is_empty());
    }

    #[test]
    fn component_inside_a_keep_out_counts_only_when_the_rule_says_so() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false)], vec![]);
        let outline = vec![mm_pt(10.0, 10.0), mm_pt(30.0, 10.0), mm_pt(30.0, 30.0), mm_pt(10.0, 30.0)];
        // Pads are forbidden by default and sit inside the box: forbid only components for this test.
        let rules = KeepOutRules {
            tracks: false,
            vias: false,
            pads: false,
            copper_pours: false,
            components: false,
        };
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::Top),
            outline,
            rules,
        });
        assert!(run(&pcb, &["KeepOut"]).is_empty(), "components are not forbidden by default");
        pcb.keepouts[0].rules.components = true;
        let v = run(&pcb, &["KeepOut"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].message, "Keepout violation: component R1 inside a keep-out");
    }

    #[test]
    fn matched_length_outside_tolerance_is_a_warning() {
        let mut pcb = board(vec![], vec![]);
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, a, &[(0.0, 0.0), (10.0, 0.0)]),
            track(Layer::Top, b, &[(0.0, 5.0), (5.0, 5.0)]),
        ];
        assert!(run(&pcb, &["MatchedLengths"]).is_empty(), "no length group, no check");
        pcb.length_groups.push(LengthGroup {
            name: "DDR".into(),
            nets: vec![a, b],
            target_mm: 0.0,
        });
        let v = run(&pcb, &["MatchedLengths"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Warning);
        assert!(
            v[0].message.starts_with("Net B is 5.00mm long, -5.00mm from the 10.00mm target of DDR"),
            "{}",
            v[0].message
        );
    }

    #[test]
    fn matched_length_within_tolerance_is_fine() {
        let mut pcb = board(vec![], vec![]);
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks = vec![
            track(Layer::Top, a, &[(0.0, 0.0), (10.0, 0.0)]),
            track(Layer::Top, b, &[(0.0, 5.0), (9.8, 5.0)]),
        ];
        pcb.length_groups.push(LengthGroup {
            name: "DDR".into(),
            nets: vec![a, b],
            target_mm: 0.0,
        });
        assert!(run(&pcb, &["MatchedLengths"]).is_empty());
    }

    #[test]
    fn duplicate_designator_is_an_error() {
        let pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R1", 50.0, 20.0, false)], vec![]);
        let v = run(&pcb, &["Legacy"]);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].message, "Duplicate designator R1");
        assert_eq!(v[0].severity, Severity::Error);
    }

    #[test]
    fn component_and_track_off_the_board_are_errors() {
        let pcb = board(
            vec![fp("RES-0603", "R1", -10.0, 10.0, false)],
            vec![track(Layer::Top, NetId::NONE, &[(10.0, 10.0), (85.0, 10.0)])],
        );
        let v = run(&pcb, &["Legacy"]);
        let msgs: Vec<&str> = v.iter().map(|x| x.message.as_str()).collect();
        assert_eq!(
            msgs,
            vec!["Component R1 is outside the board outline", "Track on Top Layer leaves the board outline"],
            "{v:?}"
        );
        assert!(v.iter().all(|x| x.severity == Severity::Error));
    }

    #[test]
    fn off_board_check_follows_an_outline_away_from_the_origin() {
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let mut pcb = board(
            vec![fp("RES-0603", "R1", 40.0, 40.0, false), fp("RES-0603", "R2", 40.0, 10.0, false)],
            vec![
                track(Layer::Top, NetId::NONE, &[(20.0, 30.0), (60.0, 30.0)]),
                track(Layer::Top, NetId::NONE, &[(5.0, 30.0), (20.0, 30.0)]),
            ],
        );
        pcb.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        let msgs: Vec<String> = run(&pcb, &["Legacy"]).into_iter().map(|x| x.message).collect();
        // R2 sits in the strip between the origin and the board (y 10 < 20); the second track starts left of x 10.
        assert_eq!(
            msgs,
            vec!["Component R2 is outside the board outline", "Track on Top Layer leaves the board outline"],
            "{msgs:?}"
        );
    }

    #[test]
    fn only_filter_selects_kinds() {
        let mut pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0, false), fp("RES-0603", "R2", 20.0, 40.0, false)], vec![]);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.set_pad_net(0, "1", gnd);
        pcb.set_pad_net(1, "1", gnd);
        pcb.tracks = vec![
            track(Layer::Top, gnd, &[(10.0, 10.0), (30.0, 10.0)]),
            track(Layer::Top, vcc, &[(20.0, 5.0), (20.0, 15.0)]),
        ];
        let all = run(&pcb, &[]);
        assert!(
            all.iter().any(|v| v.rule == "ShortCircuit") && all.iter().any(|v| v.rule == "UnRoutedNet"),
            "{all:?}"
        );
        assert!(run(&pcb, &["UnRoutedNet"]).iter().all(|v| v.rule == "UnRoutedNet"));
        assert!(run(&pcb, &["ShortCircuit"]).iter().all(|v| v.rule == "ShortCircuit"));
        assert!(run(&pcb, &["Clearance"]).is_empty());
    }

    /// Recorded result of the demo board with its three nets (DemoBoard.PcbDoc): the only violations
    /// are the unrouted nets, which the demo has by design (GND 2 missing connections, VCC 2, OUT 1).
    /// No shorts, courtyard, silk, layer, keep-out, length or legacy violation.
    #[test]
    fn demo_board_violations_are_recorded() {
        let pcb = demo_pcb_with_nets();
        let v = run(&pcb, &[]);
        let msgs: Vec<String> = v.iter().map(|x| format!("{:?} {}: {}", x.severity, x.rule, x.message)).collect();
        assert_eq!(
            msgs,
            vec![
                "Info UnRoutedNet: Net GND has 2 unrouted connections",
                "Info UnRoutedNet: Net VCC has 2 unrouted connections",
                "Info UnRoutedNet: Net OUT has 1 unrouted connections",
            ],
            "{msgs:#?}"
        );
    }
}
