//! DRC checks: Width, RoutingVias, HoleSize, MinimumAnnularRing, HoleToHoleClearance, BoardOutlineClearance.
//!
//! Every check asks the rule set for the rule that applies to each object (`rule_for` /
//! `rule_for_pair`). Disabled rules and rules whose scope does not match the object are skipped:
//! no applicable rule means no check, not the default value.

use super::{DrcOptions, Severity, Violation};
use crate::board::geom2d::{all_items, area_mm2, board_shape, difference, item_shape, Shape};
use crate::board::impwidth;
use crate::model::{BoardItem, Footprint, Layer, NetId, ObjectProps, Pcb, RuleKind, Via};
use crate::units::{Nm, Pt};

type V = [f64; 2];

pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    if wanted(opts, "Width") {
        check_width(pcb, &mut out);
    }
    if wanted(opts, "RoutingVias") {
        check_via_size(pcb, &mut out);
    }
    if wanted(opts, "ImpedanceWidth") {
        check_impedance_width(pcb, &mut out);
    }
    if wanted(opts, "HoleSize") || wanted(opts, "MinimumAnnularRing") || wanted(opts, "HoleToHoleClearance") {
        let holes = collect_holes(pcb);
        if wanted(opts, "HoleSize") {
            check_hole_size(pcb, &holes, &mut out);
        }
        if wanted(opts, "MinimumAnnularRing") {
            check_annular_ring(pcb, &holes, &mut out);
        }
        if wanted(opts, "HoleToHoleClearance") {
            check_hole_to_hole(pcb, &holes, &mut out);
        }
    }
    if wanted(opts, "BoardOutlineClearance") {
        check_board_edge(pcb, &mut out);
    }
    if opts.max > 0 {
        out.truncate(opts.max);
    }
    out
}

// ---------------------------------------------------------------- helpers

/// Whether a rule kind is run: every kind when `only` is empty, else only the listed ones.
fn wanted(opts: &DrcOptions, kind: &str) -> bool {
    opts.only.is_empty() || opts.only.iter().any(|k| k == kind)
}

/// Whether an enabled rule of `kind` applies to the object.
fn applies(pcb: &Pcb, kind: &str, props: &ObjectProps) -> bool {
    pcb.rules.rule_for(kind, props).is_some()
}

fn violation(rule: &str, message: String, items: Vec<BoardItem>, at: V, layer: Option<Layer>) -> Violation {
    Violation {
        rule: rule.into(),
        severity: Severity::Error,
        message,
        items,
        at: pt_of(at),
        layer,
    }
}

/// Value outside the inclusive range [lo, hi].
fn outside(v: Nm, lo: Nm, hi: Nm) -> bool {
    v < lo || v > hi
}

/// "<value> < min <lo>" or "<value> > max <hi>", both in mm with 3 decimals.
fn range_text(v: Nm, lo: Nm, hi: Nm) -> String {
    if v < lo {
        format!("{:.3}mm < min {:.3}mm", v.mm64(), lo.mm64())
    } else {
        format!("{:.3}mm > max {:.3}mm", v.mm64(), hi.mm64())
    }
}

fn mm_f(v: f64) -> f64 {
    v / 1e6
}

fn pt_of(p: V) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

fn mid(a: Pt, b: Pt) -> V {
    [(a[0].0 + b[0].0) as f64 / 2.0, (a[1].0 + b[1].0) as f64 / 2.0]
}

fn net_text(props: &ObjectProps) -> String {
    match &props.net {
        Some(n) => format!("net {n}"),
        None => "no net".into(),
    }
}

/// Turns a footprint-frame point into board nanometres (mirror, turn, move; as `geom2d::place`).
fn fp_point(f: &Footprint, p: Pt) -> V {
    let mut x = p[0].0 as f64;
    let y = p[1].0 as f64;
    if f.bottom {
        x = -x;
    }
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    [x * c - y * s + f.pos[0].0 as f64, x * s + y * c + f.pos[1].0 as f64]
}

/// A drilled hole: the object it belongs to (NPTH have none), its size, and the copper ring
/// diameter around it when it has copper (vias, plated pads).
struct Hole {
    centre: V,
    hole: Nm,
    outer: Option<Nm>,
    items: Vec<BoardItem>,
    label: String,
    props: ObjectProps,
}

impl Hole {
    fn radius(&self) -> f64 {
        self.hole.0 as f64 / 2.0
    }
}

/// The smallest pad of a via over the copper layers of its span (its own diameter when the span has none):
/// the copper ring that limits the annular ring and the size checks (`props_via::pad_dia`).
fn via_min_pad(pcb: &Pcb, v: &Via) -> Nm {
    let cu = pcb.stackup.copper_layers();
    crate::pcb_geom::props_via::span_layers(v, &cu)
        .into_iter()
        .map(|l| crate::pcb_geom::props_via::pad_dia(&pcb.stackup, v, l))
        .min()
        .unwrap_or(v.dia)
}

fn collect_holes(pcb: &Pcb) -> Vec<Hole> {
    let mut out = vec![];
    for (i, v) in pcb.vias.iter().enumerate() {
        if v.hole.0 <= 0 {
            continue;
        }
        out.push(Hole {
            centre: [v.pos[0].0 as f64, v.pos[1].0 as f64],
            hole: v.hole,
            outer: Some(via_min_pad(pcb, v)),
            items: vec![BoardItem::Via(i)],
            label: format!("via at {:.3},{:.3}mm", mm_f(v.pos[0].0 as f64), mm_f(v.pos[1].0 as f64)),
            props: pcb.item_props(BoardItem::Via(i)),
        });
    }
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            if pad.hole.0 <= 0 {
                continue;
            }
            let item = BoardItem::Pad { fp: fi, pad: pi };
            out.push(Hole {
                centre: fp_point(f, pad.pos),
                hole: pad.hole,
                outer: Some(Nm(pad.size[0].0.min(pad.size[1].0))),
                items: vec![item],
                label: format!("pad {}-{}", f.designator, pad.number),
                props: pcb.item_props(item),
            });
        }
        for (c, d) in &def.npth {
            out.push(Hole {
                centre: fp_point(f, *c),
                hole: *d,
                outer: None,
                items: vec![],
                label: format!("NPTH in {}", f.designator),
                props: ObjectProps::default(),
            });
        }
    }
    // Mechanical holes take part in the hole-size and hole-to-hole rules (not in the copper clearance).
    for h in &pcb.holes {
        out.push(Hole {
            centre: [h.pos[0].0 as f64, h.pos[1].0 as f64],
            hole: h.diameter,
            outer: None,
            items: vec![],
            label: format!("hole at {:.3},{:.3}mm", mm_f(h.pos[0].0 as f64), mm_f(h.pos[1].0 as f64)),
            props: ObjectProps::default(),
        });
    }
    out
}

// ---------------------------------------------------------------- Width, RoutingVias

/// Tracks of a net with an impedance profile must have the profile's width on their layer, within the
/// tolerance of the ImpedanceWidth rule. The expected width is found once per net and layer.
fn check_impedance_width(pcb: &Pcb, out: &mut Vec<Violation>) {
    let mut expected: std::collections::HashMap<(NetId, Layer), Option<Nm>> = Default::default();
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if t.net.is_none() {
            continue;
        }
        for seg in 0..t.points.len().saturating_sub(1) {
            let item = BoardItem::TrackSeg { track: ti, seg };
            let props = pcb.item_props(item);
            let Some(rule) = pcb.rules.rule_for("ImpedanceWidth", &props) else { continue };
            let RuleKind::ImpedanceWidth { tolerance_pct } = rule.kind else { continue };
            let want = *expected
                .entry((t.net, t.layer))
                .or_insert_with(|| impwidth::width_for(pcb, t.net, t.layer).map(|(w, _)| w));
            let Some(want) = want else { continue };
            let tol = want.0 as f64 * tolerance_pct as f64 / 100.0;
            if ((t.width.0 - want.0).abs() as f64) > tol {
                let at = mid(t.points[seg], t.points[seg + 1]);
                out.push(violation(
                    "ImpedanceWidth",
                    format!(
                        "Impedance width {:.3}mm, expects {:.3}mm +/-{:.1}%: track on {} ({})",
                        t.width.mm64(),
                        want.mm64(),
                        tolerance_pct,
                        t.layer.name(),
                        net_text(&props)
                    ),
                    vec![item],
                    at,
                    Some(t.layer),
                ));
            }
        }
    }
}

fn check_width(pcb: &Pcb, out: &mut Vec<Violation>) {
    for (ti, t) in pcb.tracks.iter().enumerate() {
        for seg in 0..t.points.len().saturating_sub(1) {
            let item = BoardItem::TrackSeg { track: ti, seg };
            let props = pcb.item_props(item);
            if !applies(pcb, "Width", &props) {
                continue;
            }
            let (min, _, max) = pcb.rules.width(&props);
            if outside(t.width, min, max) {
                let at = mid(t.points[seg], t.points[seg + 1]);
                out.push(violation(
                    "Width",
                    format!("Width {}: track on {} ({})", range_text(t.width, min, max), t.layer.name(), net_text(&props)),
                    vec![item],
                    at,
                    Some(t.layer),
                ));
            }
        }
    }
    for (ai, a) in pcb.arcs.iter().enumerate() {
        if !a.layer.is_copper() {
            continue;
        }
        let item = BoardItem::Arc(ai);
        let props = pcb.item_props(item);
        if !applies(pcb, "Width", &props) {
            continue;
        }
        let (min, _, max) = pcb.rules.width(&props);
        if outside(a.width, min, max) {
            // Point at the middle of the sweep (counter-clockwise from start to end; equal = full turn).
            let sweep = (a.end_deg - a.start_deg).rem_euclid(360.0);
            let sweep = if sweep == 0.0 { 360.0 } else { sweep };
            let ang = (a.start_deg as f64 + sweep as f64 / 2.0).to_radians();
            let r = a.radius.0 as f64;
            let at = [a.center[0].0 as f64 + r * ang.cos(), a.center[1].0 as f64 + r * ang.sin()];
            out.push(violation(
                "Width",
                format!("Width {}: arc on {} ({})", range_text(a.width, min, max), a.layer.name(), net_text(&props)),
                vec![item],
                at,
                Some(a.layer),
            ));
        }
    }
}

fn check_via_size(pcb: &Pcb, out: &mut Vec<Violation>) {
    for (i, v) in pcb.vias.iter().enumerate() {
        let item = BoardItem::Via(i);
        let props = pcb.item_props(item);
        // Laser microvias have their own size limits (the Microvia rule).
        if !applies(pcb, "RoutingVias", &props) || crate::board::hdi::is_microvia(&pcb.stackup, v) {
            continue;
        }
        let (min_dia, max_dia, min_hole, max_hole) = pcb.rules.via_size(&props);
        let at = [v.pos[0].0 as f64, v.pos[1].0 as f64];
        // The pad of every copper layer of the span is checked; the first one out of range is reported.
        let cu = pcb.stackup.copper_layers();
        let pads: Vec<Nm> = crate::pcb_geom::props_via::span_layers(v, &cu)
            .into_iter()
            .map(|l| crate::pcb_geom::props_via::pad_dia(&pcb.stackup, v, l))
            .collect();
        let dia = pads.iter().copied().find(|d| outside(*d, min_dia, max_dia)).unwrap_or(v.dia);
        if outside(dia, min_dia, max_dia) {
            out.push(violation(
                "RoutingVias",
                format!("Via diameter {} ({})", range_text(dia, min_dia, max_dia), net_text(&props)),
                vec![item],
                at,
                None,
            ));
        }
        if outside(v.hole, min_hole, max_hole) {
            out.push(violation(
                "RoutingVias",
                format!("Via hole {} ({})", range_text(v.hole, min_hole, max_hole), net_text(&props)),
                vec![item],
                at,
                None,
            ));
        }
    }
}

// ---------------------------------------------------------------- HoleSize, MinimumAnnularRing

fn check_hole_size(pcb: &Pcb, holes: &[Hole], out: &mut Vec<Violation>) {
    for h in holes {
        if !applies(pcb, "HoleSize", &h.props)
            || matches!(h.items.as_slice(), [BoardItem::Via(i)] if pcb.vias.get(*i).is_some_and(|v| crate::board::hdi::is_microvia(&pcb.stackup, v)))
        {
            continue;
        }
        let (min, max) = pcb.rules.hole_size(&h.props);
        if outside(h.hole, min, max) {
            out.push(violation(
                "HoleSize",
                format!("Hole {} ({})", range_text(h.hole, min, max), h.label),
                h.items.clone(),
                h.centre,
                None,
            ));
        }
    }
}

fn check_annular_ring(pcb: &Pcb, holes: &[Hole], out: &mut Vec<Violation>) {
    for h in holes {
        let Some(outer) = h.outer else { continue };
        if !applies(pcb, "MinimumAnnularRing", &h.props) {
            continue;
        }
        let min = pcb.rules.annular_ring(&h.props);
        // (outer - hole) / 2 < min, kept in integers to avoid rounding.
        if outer.0 - h.hole.0 < 2 * min.0 {
            let ring = mm_f((outer.0 - h.hole.0) as f64) / 2.0;
            out.push(violation(
                "MinimumAnnularRing",
                format!("Annular ring {ring:.3}mm < min {:.3}mm: {}", min.mm64(), h.label),
                h.items.clone(),
                h.centre,
                None,
            ));
        }
    }
}

// ---------------------------------------------------------------- HoleToHoleClearance

fn check_hole_to_hole(pcb: &Pcb, holes: &[Hole], out: &mut Vec<Violation>) {
    // Largest gap of any enabled hole-to-hole rule: the reach of the sweep below.
    let gap_max = pcb
        .rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match r.kind {
            RuleKind::HoleToHole { min } => Some(min.0 as f64),
            _ => None,
        })
        .fold(None, |acc: Option<f64>, g| Some(acc.map_or(g, |a| a.max(g))));
    let Some(gap_max) = gap_max else { return };
    let r_max = holes.iter().map(Hole::radius).fold(0.0, f64::max);

    // Sweep along x: a hole further right than the reach cannot be within the gap of this one.
    let mut order: Vec<usize> = (0..holes.len()).collect();
    order.sort_by(|&a, &b| holes[a].centre[0].total_cmp(&holes[b].centre[0]));
    for (oi, &i) in order.iter().enumerate() {
        let hi = &holes[i];
        for &j in &order[oi + 1..] {
            let hj = &holes[j];
            let reach = hi.radius() + r_max + gap_max;
            if hj.centre[0] - hi.centre[0] > reach {
                break;
            }
            if pcb.rules.rule_for_pair("HoleToHoleClearance", &hi.props, &hj.props).is_none() {
                continue;
            }
            let min = pcb.rules.hole_to_hole(&hi.props, &hj.props).0 as f64;
            let dx = hj.centre[0] - hi.centre[0];
            let dy = hj.centre[1] - hi.centre[1];
            let gap = (dx * dx + dy * dy).sqrt() - hi.radius() - hj.radius();
            if gap < min {
                let mut items = hi.items.clone();
                items.extend(hj.items.iter().copied());
                let at = [(hi.centre[0] + hj.centre[0]) / 2.0, (hi.centre[1] + hj.centre[1]) / 2.0];
                out.push(violation(
                    "HoleToHoleClearance",
                    format!("Hole-to-hole {:.3}mm < min {:.3}mm: {} and {}", mm_f(gap), mm_f(min), hi.label, hj.label),
                    items,
                    at,
                    None,
                ));
            }
        }
    }
}

// ---------------------------------------------------------------- BoardOutlineClearance

/// Edges (as point pairs) of every ring of a shape.
fn shape_edges(s: &Shape) -> Vec<(V, V)> {
    let mut out = vec![];
    for poly in s {
        for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
            let pts: Vec<V> = ring.iter().map(|p| [p[0].0 as f64, p[1].0 as f64]).collect();
            for k in 0..pts.len() {
                out.push((pts[k], pts[(k + 1) % pts.len()]));
            }
        }
    }
    out
}

/// Distance from `p` to the segment `a`-`b`.
fn point_segment(p: V, a: V, b: V) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
    };
    let q = [a[0] + t * ab[0], a[1] + t * ab[1]];
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// Gap from a copper shape to the board edge (the boundary of `board`), and the point of the shape
/// nearest to it. Zero when the shape reaches outside the board.
fn edge_gap(s: &Shape, board: &Shape, edges: &[(V, V)]) -> (f64, V) {
    let first = s.first().and_then(|p| p.outer.first()).map_or([0.0, 0.0], |p| [p[0].0 as f64, p[1].0 as f64]);
    // Anything left over after cutting the board out lies outside it (a sliver of 1 um2 is rounding).
    if area_mm2(&difference(s, board)) > 1e-6 {
        return (0.0, first);
    }
    let own = shape_edges(s);
    let mut best = (f64::MAX, first);
    // The nearest pair of two disjoint boundaries is a vertex of one to an edge of the other.
    for (a, _) in &own {
        for &(e0, e1) in edges {
            let d = point_segment(*a, e0, e1);
            if d < best.0 {
                best = (d, *a);
            }
        }
    }
    for (a, _) in edges {
        for &(e0, e1) in &own {
            let d = point_segment(*a, e0, e1);
            if d < best.0 {
                best = (d, *a);
            }
        }
    }
    best
}

fn check_board_edge(pcb: &Pcb, out: &mut Vec<Violation>) {
    let board = board_shape(pcb);
    if board.is_empty() {
        return;
    }
    let edges = shape_edges(&board);
    let copper = match pcb.stackup.copper_layers() {
        l if l.is_empty() => vec![Layer::Top, Layer::Bottom],
        l => l,
    };
    for item in all_items(pcb) {
        let copper_item = matches!(
            item,
            BoardItem::Pad { .. } | BoardItem::TrackSeg { .. } | BoardItem::Via(_) | BoardItem::Arc(_) | BoardItem::Fill(_) | BoardItem::Region(_)
        );
        if !copper_item {
            continue;
        }
        let props = pcb.item_props(item);
        if !applies(pcb, "BoardOutlineClearance", &props) {
            continue;
        }
        let min = pcb.rules.board_outline_clearance(&props);
        // The copper side with the smallest gap decides (through pads have a shape on each layer).
        let mut best: Option<(f64, V, Layer)> = None;
        for &layer in &copper {
            let s = item_shape(pcb, item, layer);
            if s.is_empty() {
                continue;
            }
            let (d, at) = edge_gap(&s, &board, &edges);
            if best.is_none_or(|(bd, _, _)| d < bd) {
                best = Some((d, at, layer));
            }
        }
        if let Some((d, at, layer)) = best {
            if d < min.0 as f64 {
                out.push(violation(
                    "BoardOutlineClearance",
                    format!(
                        "Copper {:.3}mm from the board edge < min {:.3}mm: {} on {} ({})",
                        mm_f(d),
                        min.mm64(),
                        describe(pcb, item),
                        layer.name(),
                        net_text(&props)
                    ),
                    vec![item],
                    at,
                    Some(layer),
                ));
            }
        }
    }
}

/// Short name of a board object for messages.
fn describe(pcb: &Pcb, item: BoardItem) -> String {
    match item {
        BoardItem::Pad { fp, pad } => {
            let f = &pcb.footprints[fp];
            let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or("?".to_string(), |p| p.number.clone());
            format!("pad {}-{}", f.designator, number)
        }
        BoardItem::TrackSeg { track, seg } => format!("track {track} segment {seg}"),
        BoardItem::Via(i) => format!("via {i}"),
        BoardItem::Arc(i) => format!("arc {i}"),
        BoardItem::Fill(i) => format!("fill {i}"),
        BoardItem::Region(i) => format!("region {i}"),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, demo_pcb_with_nets, NetClass, NetId, Rule, Scope, Track, Via};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    /// An empty board of the given size (sharp corners), defaults for the rules.
    fn board(w: f64, h: f64) -> Pcb {
        let mut pcb = Pcb {
            board_w: mm(w),
            board_h: mm(h),
            corner: Nm(0),
            ..Pcb::default()
        };
        pcb.ensure_defs();
        pcb
    }

    fn track(layer: Layer, width: f64, pts: &[Pt], net: NetId) -> Track {
        Track {
            locked: false,
            layer,
            width: mm(width),
            points: pts.to_vec(),
            net,
        }
    }

    fn via(x: f64, y: f64, dia: f64, hole: f64) -> Via {
        Via {
            pos: pt(x, y),
            dia: mm(dia),
            hole: mm(hole),
            net: NetId::NONE,
            ..Default::default()
        }
    }

    fn only(kind: &str) -> DrcOptions {
        DrcOptions {
            only: vec![kind.into()],
            max: 0,
        }
    }

    fn all() -> DrcOptions {
        DrcOptions::default()
    }

    fn rules_named(v: &[Violation]) -> Vec<&str> {
        v.iter().map(|x| x.rule.as_str()).collect()
    }

    #[test]
    fn width_fails_below_min_and_passes_at_preferred() {
        let mut pcb = board(40.0, 40.0);
        pcb.tracks.push(track(Layer::Top, 0.1, &[pt(5.0, 5.0), pt(15.0, 5.0)], NetId::NONE));
        let v = check(&pcb, &all());
        assert_eq!(rules_named(&v), vec!["Width"]);
        assert_eq!(v[0].items, vec![BoardItem::TrackSeg { track: 0, seg: 0 }]);
        assert_eq!(v[0].layer, Some(Layer::Top));
        assert!(v[0].message.contains("0.100mm < min 0.200mm"), "{}", v[0].message);

        pcb.tracks[0].width = mm(0.3);
        assert!(check(&pcb, &all()).is_empty());
    }

    #[test]
    fn width_fails_above_max() {
        let mut pcb = board(40.0, 40.0);
        pcb.tracks.push(track(Layer::Top, 2.5, &[pt(5.0, 5.0), pt(15.0, 5.0)], NetId::NONE));
        let v = check(&pcb, &all());
        assert_eq!(rules_named(&v), vec!["Width"]);
        assert!(v[0].message.contains("2.500mm > max 2.000mm"), "{}", v[0].message);
    }

    #[test]
    fn width_applies_only_to_its_net() {
        let mut pcb = board(40.0, 40.0);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        // Only a GND rule (min 0.5): VCC tracks have no applicable rule and are not checked.
        pcb.rules.rules.retain(|r| r.name != "Width");
        pcb.rules.rules.push(Rule {
            name: "Width".into(),
            enabled: true,
            priority: 1,
            scope: Scope::Net("GND".into()),
            scope2: Scope::All,
            kind: RuleKind::Width {
                min: mm(0.5),
                preferred: mm(0.5),
                max: mm(2.0),
            },
        });
        pcb.tracks.push(track(Layer::Top, 0.3, &[pt(5.0, 5.0), pt(15.0, 5.0)], vcc));
        pcb.tracks.push(track(Layer::Top, 0.3, &[pt(5.0, 10.0), pt(15.0, 10.0)], gnd));
        let v = check(&pcb, &only("Width"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].items, vec![BoardItem::TrackSeg { track: 1, seg: 0 }]);
    }

    #[test]
    fn disabled_width_rule_is_skipped() {
        let mut pcb = board(40.0, 40.0);
        pcb.tracks.push(track(Layer::Top, 0.1, &[pt(5.0, 5.0), pt(15.0, 5.0)], NetId::NONE));
        pcb.rules.rules.iter_mut().find(|r| r.name == "Width").unwrap().enabled = false;
        assert!(check(&pcb, &only("Width")).is_empty());
    }

    #[test]
    fn via_size_fails_outside_ranges_and_passes_inside() {
        let mut pcb = board(40.0, 40.0);
        pcb.vias.push(via(10.0, 10.0, 0.8, 0.4));
        assert!(check(&pcb, &only("RoutingVias")).is_empty());

        pcb.vias.push(via(20.0, 10.0, 1.2, 0.4)); // diameter above 1.0
        pcb.vias.push(via(30.0, 10.0, 0.8, 0.2)); // hole below 0.25
        let v = check(&pcb, &only("RoutingVias"));
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!(v[0].items, vec![BoardItem::Via(1)]);
        assert!(v[0].message.contains("1.200mm > max 1.000mm"), "{}", v[0].message);
        assert_eq!(v[1].items, vec![BoardItem::Via(2)]);
        assert!(v[1].message.contains("0.200mm < min 0.250mm"), "{}", v[1].message);
    }

    #[test]
    fn hole_size_fails_outside_range() {
        let mut pcb = board(40.0, 40.0);
        pcb.vias.push(via(10.0, 10.0, 8.0, 7.0)); // hole above 6.3
        let v = check(&pcb, &only("HoleSize"));
        assert_eq!(rules_named(&v), vec!["HoleSize"]);
        assert!(v[0].message.contains("7.000mm > max 6.300mm"), "{}", v[0].message);

        pcb.vias[0] = via(10.0, 10.0, 0.8, 0.4);
        assert!(check(&pcb, &only("HoleSize")).is_empty());
    }

    #[test]
    fn annular_ring_fails_for_thin_via_and_passes_for_demo_pad() {
        let mut pcb = board(40.0, 40.0);
        pcb.vias.push(via(10.0, 10.0, 0.5, 0.45)); // ring 0.025 mm
        let v = check(&pcb, &only("MinimumAnnularRing"));
        assert_eq!(rules_named(&v), vec!["MinimumAnnularRing"]);
        assert!(v[0].message.contains("Annular ring 0.025mm < min 0.100mm"), "{}", v[0].message);

        pcb.vias[0] = via(10.0, 10.0, 0.8, 0.4);
        assert!(check(&pcb, &only("MinimumAnnularRing")).is_empty());
    }

    #[test]
    fn annular_ring_checks_tht_pads() {
        // Demo DIP-8 pads: 1.6 mm pads with 0.8 mm holes (ring 0.4 mm). A 1.5 mm hole leaves 0.05 mm.
        let mut pcb = demo_pcb();
        assert!(check(&pcb, &only("MinimumAnnularRing")).is_empty());
        pcb.fp_defs.get_mut("DIP-8").unwrap().pads[0].hole = mm(1.5);
        // The definition is shared: pin 1 of the one DIP-8 is the only pad that changes.
        let v = check(&pcb, &only("MinimumAnnularRing"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.050mm < min 0.100mm: pad U1-1"), "{}", v[0].message);
        assert!(matches!(v[0].items[..], [BoardItem::Pad { .. }]));
    }

    #[test]
    fn hole_to_hole_fails_close_and_passes_apart() {
        let mut pcb = board(40.0, 40.0);
        pcb.vias.push(via(10.0, 10.0, 0.8, 0.4));
        pcb.vias.push(via(11.0, 10.0, 0.8, 0.4)); // centres 1.0 mm: gap 0.6 mm
        assert!(check(&pcb, &only("HoleToHoleClearance")).is_empty());

        pcb.vias[1] = via(10.5, 10.0, 0.8, 0.4); // centres 0.5 mm: gap 0.1 mm
        let v = check(&pcb, &only("HoleToHoleClearance"));
        assert_eq!(rules_named(&v), vec!["HoleToHoleClearance"]);
        assert_eq!(v[0].items, vec![BoardItem::Via(0), BoardItem::Via(1)]);
        assert!(v[0].message.contains("0.100mm < min 0.250mm"), "{}", v[0].message);
    }

    #[test]
    fn board_edge_fails_close_and_passes_inside() {
        let mut pcb = board(20.0, 20.0);
        // Track centre 0.2 mm from the bottom edge, width 0.3: copper 0.05 mm from the edge.
        pcb.tracks.push(track(Layer::Top, 0.3, &[pt(5.0, 0.2), pt(15.0, 0.2)], NetId::NONE));
        let v = check(&pcb, &only("BoardOutlineClearance"));
        assert_eq!(rules_named(&v), vec!["BoardOutlineClearance"]);
        assert_eq!(v[0].items, vec![BoardItem::TrackSeg { track: 0, seg: 0 }]);
        assert!(v[0].message.contains("0.050mm from the board edge < min 0.300mm"), "{}", v[0].message);

        pcb.tracks[0] = track(Layer::Top, 0.3, &[pt(5.0, 5.0), pt(15.0, 5.0)], NetId::NONE);
        assert!(check(&pcb, &only("BoardOutlineClearance")).is_empty());
    }

    #[test]
    fn board_edge_reports_copper_outside_the_board() {
        let mut pcb = board(20.0, 20.0);
        pcb.vias.push(via(-0.5, 10.0, 0.8, 0.4)); // hangs off the left edge
        let v = check(&pcb, &only("BoardOutlineClearance"));
        assert_eq!(rules_named(&v), vec!["BoardOutlineClearance"]);
        assert!(v[0].message.contains("0.000mm from the board edge"), "{}", v[0].message);
    }

    #[test]
    fn only_filter_runs_just_the_listed_kinds() {
        let mut pcb = board(40.0, 40.0);
        pcb.tracks.push(track(Layer::Top, 0.1, &[pt(5.0, 5.0), pt(15.0, 5.0)], NetId::NONE));
        assert!(check(&pcb, &only("RoutingVias")).is_empty());
        assert_eq!(rules_named(&check(&pcb, &only("Width"))), vec!["Width"]);
    }

    #[test]
    fn demo_boards_have_no_size_violations() {
        // Recorded result: the demo board (with and without nets) is clean for these six checks.
        // Tracks are 0.3 mm (Width 0.2-2.0), vias 0.8/0.4 mm (RoutingVias 0.5-1.0 / 0.25-0.6), DIP-8
        // holes 0.8 mm, header 1.0 mm, key-switch pads 1.5 mm and NPTH 4.0 mm, mount holes 3.2 mm;
        // the closest copper is 1.5 mm from the edge (mount hole pads) and the closest holes are
        // about 1.8 mm apart edge to edge.
        assert!(check(&demo_pcb(), &all()).is_empty(), "{:?}", check(&demo_pcb(), &all()));
        let with_nets = demo_pcb_with_nets();
        assert!(check(&with_nets, &all()).is_empty(), "{:?}", check(&with_nets, &all()));
    }
}
