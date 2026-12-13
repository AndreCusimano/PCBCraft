//! Properties of vias: one via, or several at once: Location, Net Information,
//! Definition (type, span, template), Via Stack (mode, pad sizes, hole, tolerance), Connection and Fabrication.
//! Values that differ between the selected vias show "—"; an edit sets that field on all of them, as one undo step.
//! The via stack thumbnail and the Full Stack table are in `props_via_stack`.

use super::origin;
use super::PcbSel;
use crate::model::*;
use crate::units::{Nm, Pt};

/// Via type of the Definition section, from the span and its drill pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViaType {
    /// Outer layer to outer layer.
    Through,
    /// One outer layer and one inner layer.
    Blind,
    /// Inner layers only.
    Buried,
    /// A laser drill pair.
    Microvia,
}

impl ViaType {
    /// Every type, in the order of the combo.
    pub const ALL: [ViaType; 4] = [ViaType::Through, ViaType::Blind, ViaType::Buried, ViaType::Microvia];

    /// Name shown in Properties and the stack-up.
    pub fn name(self) -> &'static str {
        match self {
            ViaType::Through => "Through",
            ViaType::Blind => "Blind",
            ViaType::Buried => "Buried",
            ViaType::Microvia => "Microvia",
        }
    }
}

/// One field of the Via panel, applied to every selected via.
#[derive(Clone, Debug, PartialEq)]
pub enum ViaSet {
    Locked(bool),
    Net(NetId),
    /// Copper span as layers, in stack order (first = the upper layer).
    Span(Layer, Layer),
    /// Diameter of the via (Simple mode, and the size of layers a stack does not list).
    Dia(Nm),
    Hole(Nm),
    /// Plus (0) or minus (1) tolerance of the hole.
    HoleTol(usize, Nm),
    /// Pad mode: 0 Simple, 1 Top-Middle-Bottom, 2 Full Stack.
    Mode(usize),
    /// Top (0), middle (1) or bottom (2) diameter of Top-Middle-Bottom.
    Tmb(usize, Nm),
    /// Diameter of one copper layer of a Full Stack.
    FullDia(Layer, Nm),
    Fill(ViaFill),
    /// Tenting of side 0 (top) or 1 (bottom).
    Tent(usize, bool),
    RemoveUnused(bool),
    Connect(PadConnect),
    /// Back-drill on or off; a new one starts from the top, keeping the layer above the bottom.
    BackdrillOn(bool),
    BackdrillFromTop(bool),
    BackdrillKeep(Layer),
    BackdrillDia(Nm),
    /// Takes every field of a template and names it.
    Apply(ViaTemplate),
    /// Not from a template any more.
    Custom,
}

/// Indexes of the selected vias, when every selected object is an existing via.
pub fn via_indices(pcb: &Pcb, sels: &[PcbSel]) -> Option<Vec<usize>> {
    let v: Vec<usize> = sels
        .iter()
        .map(|s| match s {
            PcbSel::Via(i) if *i < pcb.vias.len() => Some(*i),
            _ => None,
        })
        .collect::<Option<Vec<usize>>>()?;
    (!v.is_empty()).then_some(v)
}

/// Index of a layer among the copper layers.
pub fn cu_pos(cu: &[Layer], l: Layer) -> Option<usize> {
    cu.iter().position(|x| *x == l)
}

/// The span of a pair of layers in stack order: the upper layer first. Layers that are not copper keep their order.
pub fn canonical_span(cu: &[Layer], a: Layer, b: Layer) -> (Layer, Layer) {
    match (cu_pos(cu, a), cu_pos(cu, b)) {
        (Some(i), Some(j)) if j < i => (b, a),
        _ => (a, b),
    }
}

/// Span of a via in stack order (see `canonical_span`).
pub fn span_of(v: &Via, cu: &[Layer]) -> (Layer, Layer) {
    canonical_span(cu, v.from, v.to)
}

/// Copper index range (upper, lower) of a via's span; (0, 0) when its layers are not copper.
pub fn span_indexes(v: &Via, cu: &[Layer]) -> (usize, usize) {
    let (a, b) = span_of(v, cu);
    (cu_pos(cu, a).unwrap_or(0), cu_pos(cu, b).unwrap_or(0))
}

/// Short name of a layer in the span labels: "Top", "Bottom", "L2" for Mid(1), and so on.
pub fn short_layer(l: Layer) -> String {
    match l {
        Layer::Top => "Top".into(),
        Layer::Bottom => "Bottom".into(),
        Layer::Mid(n) => format!("L{}", n as usize + 1),
        other => other.name(),
    }
}

/// Label of a span: "Top – L2", with "(laser)" for a laser drill pair.
pub fn span_text(a: Layer, b: Layer, laser: bool) -> String {
    format!("{} \u{2013} {}{}", short_layer(a), short_layer(b), if laser { " (laser)" } else { "" })
}

/// Type of a span: Microvia for a laser pair, Through when both ends are outer copper layers, Blind when one is,
/// Buried when neither is.
pub fn span_type(cu: &[Layer], from: Layer, to: Layer, laser: bool) -> ViaType {
    if laser {
        return ViaType::Microvia;
    }
    let last = cu.len().saturating_sub(1);
    let outer = |l: Layer| cu_pos(cu, l).is_some_and(|i| i == 0 || i == last);
    match (outer(from), outer(to)) {
        (true, true) => ViaType::Through,
        (false, false) => ViaType::Buried,
        _ => ViaType::Blind,
    }
}

/// The drill pair a via's span is (either order), if the stack has one.
pub fn pair_of_via(stack: &Stackup, v: &Via) -> Option<DrillPair> {
    crate::board::hdi::pair_of(stack, v)
}

/// The type of a via: from its span and the drill pair it uses.
pub fn via_type(stack: &Stackup, v: &Via) -> ViaType {
    let laser = pair_of_via(stack, v).is_some_and(|d| d.laser);
    span_type(&stack.copper_layers(), v.from, v.to, laser)
}

/// The via types the stack's drill pairs offer, in the order of `ViaType::ALL`.
pub fn types_in(stack: &Stackup) -> Vec<ViaType> {
    let cu = stack.copper_layers();
    let have: Vec<ViaType> = stack.drill_pairs_or_default().iter().map(|d| span_type(&cu, d.from, d.to, d.laser)).collect();
    ViaType::ALL.into_iter().filter(|t| have.contains(t)).collect()
}

/// The drill pairs of one type, in stack order (upper layer first).
pub fn pairs_of_type(stack: &Stackup, t: ViaType) -> Vec<DrillPair> {
    let cu = stack.copper_layers();
    stack
        .drill_pairs_or_default()
        .into_iter()
        .filter(|d| span_type(&cu, d.from, d.to, d.laser) == t)
        .collect()
}

/// Pad mode index of a via's stack: 0 Simple, 1 Top-Middle-Bottom, 2 Full Stack.
pub fn mode_index(s: &ViaStack) -> usize {
    match s {
        ViaStack::Simple => 0,
        ViaStack::TopMidBottom { .. } => 1,
        ViaStack::Full(_) => 2,
    }
}

/// Pad diameter of a via on copper layer `layer`: `ViaStack::dia_on` with the span in stack order.
pub fn pad_dia(stack: &Stackup, v: &Via, layer: Layer) -> Nm {
    let (a, b) = span_of(v, &stack.copper_layers());
    v.stack.dia_on(layer, v.dia, a, b)
}

/// Top, middle and bottom diameters of a via (the Top-Middle-Bottom values, computed for other modes too).
pub fn tmb_of(v: &Via, cu: &[Layer]) -> [Nm; 3] {
    let (lo, hi) = span_indexes(v, cu);
    let (a, b) = span_of(v, cu);
    let top = v.stack.dia_on(cu.get(lo).copied().unwrap_or(a), v.dia, a, b);
    let bottom = v.stack.dia_on(cu.get(hi).copied().unwrap_or(b), v.dia, a, b);
    let mid = if hi > lo + 1 { v.stack.dia_on(cu[lo + 1], v.dia, a, b) } else { v.dia };
    [top, mid, bottom]
}

/// The copper layers a via spans, in stack order.
pub fn span_layers(v: &Via, cu: &[Layer]) -> Vec<Layer> {
    let (lo, hi) = span_indexes(v, cu);
    cu.get(lo..=hi).map(|s| s.to_vec()).unwrap_or_default()
}

/// Distance in mm from point `p` to the segment `a`-`b` (all in mm).
pub fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    (qx * qx + qy * qy).sqrt()
}

/// The copper layers of a via's span where copper of its own net touches the via: a track or an arc of the net
/// on that layer reaches the via's pad, or a fill of the net covers its centre. Pours and pads are not counted yet.
pub fn connected_layers(pcb: &Pcb, v: &Via) -> Vec<Layer> {
    let cu = pcb.stackup.copper_layers();
    if v.net.is_none() {
        return vec![];
    }
    let p = [v.pos[0].mm64(), v.pos[1].mm64()];
    let reach = v.dia.mm64() / 2.0;
    span_layers(v, &cu)
        .into_iter()
        .filter(|&l| {
            let tracks = pcb.tracks.iter().filter(|t| t.layer == l && t.net == v.net).any(|t| {
                let half = t.width.mm64() / 2.0 + reach;
                t.points
                    .windows(2)
                    .any(|w| seg_dist(p, [w[0][0].mm64(), w[0][1].mm64()], [w[1][0].mm64(), w[1][1].mm64()]) <= half)
            });
            let arcs = pcb.arcs.iter().filter(|a| a.layer == l && a.net == v.net).any(|a| {
                let (cx, cy) = (a.center[0].mm64(), a.center[1].mm64());
                let (dx, dy) = (p[0] - cx, p[1] - cy);
                let half = a.width.mm64() / 2.0 + reach;
                let ang = dy.atan2(dx).to_degrees() as f32;
                let sweep = (a.end_deg - a.start_deg).rem_euclid(360.0);
                let rel = (ang - a.start_deg).rem_euclid(360.0);
                ((dx * dx + dy * dy).sqrt() - a.radius.mm64()).abs() <= half && rel <= sweep
            });
            let fills = pcb.fills.iter().filter(|f| f.layer == l && f.net == v.net).any(|f| {
                p[0] >= f.min[0].mm64() - reach && p[0] <= f.max[0].mm64() + reach && p[1] >= f.min[1].mm64() - reach && p[1] <= f.max[1].mm64() + reach
            });
            tracks || arcs || fills
        })
        .collect()
}

/// The via's template (by name) when every template field matches it: span, diameter, hole, stack, fill, tenting
/// and remove-unused-pads. Net, position, tolerance, classes and back-drill are not part of a template.
pub fn matches_template(v: &Via, t: &ViaTemplate) -> bool {
    let span_ok = (v.from == t.from && v.to == t.to) || (v.from == t.to && v.to == t.from);
    span_ok
        && v.dia == t.dia
        && v.hole == t.hole
        && v.stack == t.stack
        && v.fill == t.fill
        && v.tented == t.tented
        && v.remove_unused_pads == t.remove_unused_pads
}

/// A new via at `pos` taking the sizes and settings of the template `t` (Through: Top to Bottom, 0.6 mm pad,
/// 0.3 mm hole). It names the template.
pub fn via_from_template(pos: Pt, t: &ViaTemplate) -> Via {
    Via {
        pos,
        dia: t.dia,
        hole: t.hole,
        net: NetId::NONE,
        from: t.from,
        to: t.to,
        fill: t.fill,
        tented: t.tented,
        template: Some(t.name.clone()),
        stack: t.stack.clone(),
        remove_unused_pads: t.remove_unused_pads,
        ..Via::default()
    }
}

/// A new via placed by the Via tool: the template named "Through" (or the first template of the stack-up), with its
/// sizes, span and settings.
pub fn place_default(pcb: &Pcb, pos: Pt) -> Via {
    let list = pcb.stackup.via_template_list();
    let t = list
        .iter()
        .find(|t| t.name == "Through")
        .or(list.first())
        .cloned()
        .unwrap_or_else(ViaTemplate::through);
    via_from_template(pos, &t)
}

/// Whether a field of the template changed (the via then becomes Custom).
pub fn template_field_changed(a: &Via, b: &Via) -> bool {
    a.from != b.from
        || a.to != b.to
        || a.dia != b.dia
        || a.hole != b.hole
        || a.stack != b.stack
        || a.fill != b.fill
        || a.tented != b.tented
        || a.remove_unused_pads != b.remove_unused_pads
}

/// Whether a set changes a template field (span, sizes, stack, fill, tenting, remove unused pads).
pub fn is_template_field(set: &ViaSet) -> bool {
    matches!(
        set,
        ViaSet::Span(..)
            | ViaSet::Dia(_)
            | ViaSet::Hole(_)
            | ViaSet::Mode(_)
            | ViaSet::Tmb(..)
            | ViaSet::FullDia(..)
            | ViaSet::Fill(_)
            | ViaSet::Tent(..)
            | ViaSet::RemoveUnused(_)
    )
}

/// Whether two vias differ in any field the form shows.
pub fn differs(a: &Via, b: &Via) -> bool {
    template_field_changed(a, b)
        || a.net != b.net
        || a.locked != b.locked
        || a.template != b.template
        || a.hole_tol != b.hole_tol
        || a.connect != b.connect
        || a.backdrill != b.backdrill
}

/// Applies one field to the vias `idx`. `cu` is the stack's copper layers. Returns true when a value changed;
/// indexes that do not exist are skipped. A change of a template field makes the via Custom.
pub fn set_vias(vias: &mut [Via], idx: &[usize], cu: &[Layer], set: ViaSet) -> bool {
    let mut changed = false;
    for &i in idx {
        let Some(v) = vias.get_mut(i) else { continue };
        let before = v.clone();
        match &set {
            ViaSet::Locked(on) => v.locked = *on,
            ViaSet::Net(n) => v.net = *n,
            ViaSet::Span(a, b) => {
                v.from = *a;
                v.to = *b;
            }
            ViaSet::Dia(d) => v.dia = *d,
            ViaSet::Hole(h) => v.hole = *h,
            ViaSet::HoleTol(k, d) => {
                if let Some(t) = v.hole_tol.get_mut(*k) {
                    *t = *d;
                }
            }
            ViaSet::Mode(k) => {
                let (a, b) = span_of(v, cu);
                let t = tmb_of(v, cu);
                let layers = span_layers(v, cu);
                v.stack = match *k {
                    0 => ViaStack::Simple,
                    1 => ViaStack::TopMidBottom {
                        top: t[0],
                        mid: t[1],
                        bottom: t[2],
                    },
                    _ => ViaStack::Full(layers.iter().map(|&l| (l, v.stack.dia_on(l, v.dia, a, b))).collect()),
                };
            }
            ViaSet::Tmb(k, d) => {
                let mut t = tmb_of(v, cu);
                if let Some(x) = t.get_mut(*k) {
                    *x = *d;
                }
                v.stack = ViaStack::TopMidBottom {
                    top: t[0],
                    mid: t[1],
                    bottom: t[2],
                };
            }
            ViaSet::FullDia(l, d) => {
                let (a, b) = span_of(v, cu);
                let mut list: Vec<(Layer, Nm)> = match &v.stack {
                    ViaStack::Full(list) => list.clone(),
                    _ => span_layers(v, cu).iter().map(|&x| (x, v.stack.dia_on(x, v.dia, a, b))).collect(),
                };
                match list.iter_mut().find(|(x, _)| x == l) {
                    Some(e) => e.1 = *d,
                    None => list.push((*l, *d)),
                }
                v.stack = ViaStack::Full(list);
            }
            ViaSet::Fill(f) => v.fill = *f,
            ViaSet::Tent(side, on) => {
                if *side < 2 {
                    v.tented[*side] = *on;
                }
            }
            ViaSet::RemoveUnused(on) => v.remove_unused_pads = *on,
            ViaSet::Connect(p) => v.connect = *p,
            ViaSet::BackdrillOn(on) => {
                let keep = default_keep(cu);
                v.backdrill = if *on {
                    v.backdrill.or(Some(BackDrill {
                        from_top: true,
                        keep_layer: keep,
                        dia: v.hole,
                    }))
                } else {
                    None
                };
            }
            ViaSet::BackdrillFromTop(top) => {
                if let Some(bd) = v.backdrill.as_mut() {
                    bd.from_top = *top;
                }
            }
            ViaSet::BackdrillKeep(l) => {
                if let Some(bd) = v.backdrill.as_mut() {
                    bd.keep_layer = *l;
                }
            }
            ViaSet::BackdrillDia(d) => {
                if let Some(bd) = v.backdrill.as_mut() {
                    bd.dia = *d;
                }
            }
            ViaSet::Apply(t) => {
                v.from = t.from;
                v.to = t.to;
                v.dia = t.dia;
                v.hole = t.hole;
                v.stack = t.stack.clone();
                v.fill = t.fill;
                v.tented = t.tented;
                v.remove_unused_pads = t.remove_unused_pads;
                v.template = Some(t.name.clone());
            }
            ViaSet::Custom => v.template = None,
        }
        // A template field changed by hand: the via is Custom now (a template applied in this same set keeps its name).
        if is_template_field(&set) && template_field_changed(&before, v) {
            v.template = None;
        }
        if differs(&before, v) {
            changed = true;
        }
    }
    changed
}

/// Default keep layer of a new back-drill: the copper layer above the bottom one.
pub fn default_keep(cu: &[Layer]) -> Layer {
    cu.len().checked_sub(2).and_then(|i| cu.get(i)).copied().unwrap_or(Layer::Bottom)
}

/// Sets or clears the test point of via `via` (designator empty, pad = the via index as text) on the top or the
/// bottom side. Returns true when the list changed.
pub fn set_test_point(tps: &mut Vec<TestPoint>, via: usize, bottom: bool, on: bool) -> bool {
    let key = via.to_string();
    let pos = tps.iter().position(|t| t.designator.is_empty() && t.pad == key && t.bottom == bottom);
    match (on, pos) {
        (true, None) => {
            tps.push(TestPoint {
                designator: String::new(),
                pad: key,
                bottom,
            });
            true
        }
        (false, Some(i)) => {
            tps.remove(i);
            true
        }
        _ => false,
    }
}

/// Whether via `via` has a test point on that side.
pub fn has_test_point(tps: &[TestPoint], via: usize, bottom: bool) -> bool {
    let key = via.to_string();
    tps.iter().any(|t| t.designator.is_empty() && t.pad == key && t.bottom == bottom)
}

pub const FILLS: [(ViaFill, &str); 4] = [
    (ViaFill::None, "None"),
    (ViaFill::Plugged, "Plugged"),
    (ViaFill::Filled, "Filled"),
    (ViaFill::FilledCapped, "Filled and capped"),
];

/// Mode names of the Via Stack section.
pub const MODES: [(usize, &str); 3] = [(0, "Simple"), (1, "Top-Middle-Bottom"), (2, "Full Stack")];

/// Millimetres of a nanometre value, or mil when `mm` is false (the form's unit).
pub fn shown_len(v: f64, mm: bool) -> f64 {
    if mm {
        v
    } else {
        v / 0.0254
    }
}

/// Absolute position of a point in nanometres, in the display origin's frame (y up).
pub fn user_nm(pcb: &Pcb, p: Pt) -> (i64, i64) {
    let (x, y) = origin::to_user(pcb, p);
    ((x * 1e6).round() as i64, (y * 1e6).round() as i64)
}

/// Propagation delay of a via barrel in ps: the length of the stack between its span times the delay per mm of its
/// net (`board::net_info::net_delay`). A net without routed copper uses the delay of a 0.2 mm track on its span's top layer.
pub fn barrel_delay_ps(pcb: &Pcb, v: &Via) -> Option<f64> {
    let len = crate::board::hdi::span_thickness(&pcb.stackup, v.from, v.to).mm64();
    if len <= 0.0 {
        return None;
    }
    let per = crate::board::net_info::net_delay(pcb, v.net).ps_per_mm().or_else(|| {
        let cu = pcb.stackup.copper_layers();
        let top = *cu.first()?;
        Some(crate::board::net_info::ps_per_mm(pcb, top, Nm::from_mm(0.2)).0)
    })?;
    Some(len * per)
}

/// Whether two vias differ in the geometry the thumbnail shows (span, sizes, stack, fill, tenting, back-drill).
pub fn differs_geometry(a: &Via, b: &Via) -> bool {
    template_field_changed(a, b) || a.fill != b.fill || a.tented != b.tented || a.backdrill != b.backdrill || a.hole != b.hole
}

pub fn set_vias_all(vias: &mut [Via], idx: &[usize], cu: &[Layer], sets: &[ViaSet]) -> bool {
    let mut changed = false;
    for s in sets {
        changed |= set_vias(vias, idx, cu, s.clone());
    }
    changed
}
