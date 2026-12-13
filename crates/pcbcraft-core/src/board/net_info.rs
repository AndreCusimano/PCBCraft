//! Figures of nets and tracks for the Nets panel and the track Properties: connection status, the
//! track width a net uses, copper thickness, the IPC-2221 current limit and copper resistance.
//!
//! Pure functions over the board. `net_rows` builds one row per net; the panel keeps it cached per
//! `Pcb` edit (see `pcb/nets_panel.rs`), because the connectivity analysis is not cheap.
use crate::board::connectivity::{analyze, ratsnest, RatLine};
use crate::board::length::{net_length_parts, NetLength};
use crate::model::{BoardItem, Layer, NetId, Pcb, StackKind, Track};
use crate::units::Nm;
use std::collections::{HashMap, HashSet};

/// Resistivity of copper at room temperature, ohm metre.
pub const RHO_CU_OHM_M: f64 = 1.72e-8;
/// Copper thickness used when the stack-up does not name the layer: 1 oz outer, 0.5 oz inner, mm.
pub const OUTER_COPPER_MM: f32 = 0.035;
pub const INNER_COPPER_MM: f32 = 0.0175;
/// One mil in mm.
const MIL_MM: f64 = 0.0254;

/// Outer copper layers (Top and Bottom); the others are inner for the IPC-2221 constant.
pub fn is_outer(layer: Layer) -> bool {
    matches!(layer, Layer::Top | Layer::Bottom)
}

/// Thickness of the copper of `layer` in mm: the stack-up row of that layer, else the default for
/// its side (35 um outer, 17.5 um inner).
pub fn copper_thickness_mm(pcb: &Pcb, layer: Layer) -> f32 {
    pcb.stackup
        .layers
        .iter()
        .find(|r| r.kind == StackKind::Copper && r.layer == Some(layer))
        .map(|r| r.thickness.mm())
        .filter(|t| *t > 0.0)
        .unwrap_or(if is_outer(layer) { OUTER_COPPER_MM } else { INNER_COPPER_MM })
}

/// IPC-2221 current limit of a conductor: I = k * dT^0.44 * A^0.725, with the cross-section A in
/// mil squared and dT in degrees C. k is 0.048 on an external layer and 0.024 on an internal one.
/// Returns 0 for a conductor with no cross-section or no temperature rise.
pub fn ipc2221_current(width_mm: f32, thickness_mm: f32, external: bool, dt_c: f32) -> f32 {
    if !(width_mm > 0.0 && thickness_mm > 0.0 && dt_c > 0.0) {
        return 0.0;
    }
    let area_mil2 = (width_mm as f64 / MIL_MM) * (thickness_mm as f64 / MIL_MM);
    let k = if external { 0.048 } else { 0.024 };
    (k * (dt_c as f64).powf(0.44) * area_mil2.powf(0.725)) as f32
}

/// Resistance of a conductor in milliohm: rho * L / (w * t), with all lengths in mm here.
pub fn resistance_mohm(length_mm: f64, width_mm: f32, thickness_mm: f32) -> f64 {
    if width_mm <= 0.0 || thickness_mm <= 0.0 {
        return 0.0;
    }
    // rho * (L / 1000) / ((w / 1000) * (t / 1000)) ohm, times 1000 for milliohm.
    RHO_CU_OHM_M * length_mm * 1.0e6 / (width_mm as f64 * thickness_mm as f64)
}

/// Length of one track (its polyline) in mm.
pub fn track_length_mm(t: &Track) -> f64 {
    t.points
        .windows(2)
        .map(|w| {
            let d = [w[1][0].mm64() - w[0][0].mm64(), w[1][1].mm64() - w[0][1].mm64()];
            (d[0] * d[0] + d[1] * d[1]).sqrt()
        })
        .sum()
}

/// Resistance of one track in milliohm, from its whole length, width and layer copper.
pub fn track_resistance_mohm(pcb: &Pcb, t: &Track) -> f64 {
    resistance_mohm(track_length_mm(t), t.width.mm(), copper_thickness_mm(pcb, t.layer))
}

/// The track width a net uses: the width of most of its tracks (a tie goes to the wider one). A net
/// without tracks has the width of its class.
pub fn net_width(pcb: &Pcb, net: NetId) -> Nm {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for t in pcb.tracks.iter().filter(|t| t.net == net) {
        *counts.entry(t.width.0).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)))
        .map_or_else(|| pcb.net_class_of(net).track_width, |(w, _)| Nm(w))
}

/// The current limit of a net in A at temperature rise `dt_c`: the weakest of its tracks (each
/// track's own width and layer). A net without tracks is taken as one class-width track on the top
/// layer, as a planning value.
pub fn net_current_a(pcb: &Pcb, net: NetId, dt_c: f32) -> f32 {
    let weakest = pcb
        .tracks
        .iter()
        .filter(|t| t.net == net)
        .map(|t| ipc2221_current(t.width.mm(), copper_thickness_mm(pcb, t.layer), is_outer(t.layer), dt_c))
        .fold(None, |m: Option<f32>, c| Some(m.map_or(c, |m| m.min(c))));
    weakest.unwrap_or_else(|| ipc2221_current(pcb.net_class_of(net).track_width.mm(), OUTER_COPPER_MM, true, dt_c))
}

/// Connection state of a net. `NoConnections` = fewer than two pads (shown as "-").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetStatus {
    Routed,
    /// `done` of `total` connections (pads - 1) are in copper; the rest are still ratsnest lines.
    Partial {
        done: usize,
        total: usize,
    },
    Unrouted,
    NoConnections,
}

/// Status from the pad count, whether some copper cluster joins two pads of the net, and the number
/// of ratsnest lines still open for it.
pub fn net_status(pads: usize, joined: bool, open_lines: usize) -> NetStatus {
    if pads < 2 {
        return NetStatus::NoConnections;
    }
    if open_lines == 0 {
        return NetStatus::Routed;
    }
    if !joined {
        return NetStatus::Unrouted;
    }
    let total = pads - 1;
    NetStatus::Partial {
        done: total.saturating_sub(open_lines),
        total,
    }
}

/// Net of a pad item (0 for anything else).
fn pad_net_of(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(NetId::NONE, |p| pcb.pad_net(f, &p.number)),
            None => NetId::NONE,
        },
        _ => NetId::NONE,
    }
}

/// One row of the Nets panel.
#[derive(Clone, Debug, PartialEq)]
pub struct NetRow {
    pub net: NetId,
    pub name: String,
    pub class: String,
    /// The differential pair of the net and whether the net is its positive side.
    pub pair: Option<(String, bool)>,
    pub status: NetStatus,
    pub length: NetLength,
    pub width: Nm,
    pub current_a: f32,
}

/// The rows of every net of the board, in the order of `pcb.nets`. Runs the connectivity analysis
/// once for the whole board.
pub fn net_rows(pcb: &Pcb) -> Vec<NetRow> {
    let conn = analyze(pcb);
    let lines: Vec<RatLine> = ratsnest(pcb, &conn);
    let mut open: HashMap<NetId, usize> = HashMap::new();
    for l in &lines {
        *open.entry(l.net).or_default() += 1;
    }
    let mut pads: HashMap<NetId, usize> = HashMap::new();
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for p in &def.pads {
            let n = pcb.pad_net(f, &p.number);
            if !n.is_none() {
                *pads.entry(n).or_default() += 1;
            }
        }
    }
    // Nets with two or more pads inside one copper cluster: their pads are joined by copper.
    let mut joined: HashSet<NetId> = HashSet::new();
    for c in &conn.clusters {
        let mut here: HashMap<NetId, usize> = HashMap::new();
        for &item in &c.items {
            let n = pad_net_of(pcb, item);
            if !n.is_none() {
                *here.entry(n).or_default() += 1;
            }
        }
        joined.extend(here.into_iter().filter(|(_, k)| *k >= 2).map(|(n, _)| n));
    }
    let dt = pcb.track_temp_rise;
    pcb.nets
        .iter()
        .map(|n| {
            let pair = pcb.diff_pairs.iter().find_map(|d| {
                if d.positive == n.id {
                    Some((d.name.clone(), true))
                } else if d.negative == n.id {
                    Some((d.name.clone(), false))
                } else {
                    None
                }
            });
            let pad_count = pads.get(&n.id).copied().unwrap_or(0);
            NetRow {
                net: n.id,
                name: n.name.clone(),
                class: n.class.clone(),
                pair,
                status: net_status(pad_count, joined.contains(&n.id), open.get(&n.id).copied().unwrap_or(0)),
                length: net_length_parts(pcb, n.id),
                width: net_width(pcb, n.id),
                current_a: net_current_a(pcb, n.id, dt),
            }
        })
        .collect()
}

/// Dielectric constant of FR-4, used when the stack-up gives no dielectric data.
pub const FR4_DK: f64 = 4.3;
/// Dielectric height of a microstrip when the stack-up gives none (mm): the usual inner core.
const DEFAULT_HEIGHT_MM: f64 = 0.2;

/// Propagation delay of a net's routed copper (track segments and copper arcs; via barrels are not counted).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetDelay {
    /// Total delay in picoseconds.
    pub ps: f64,
    /// Routed length the delay is taken over, mm.
    pub length_mm: f64,
    /// True when some copper used the FR-4 default (no dielectric data in the stack-up).
    pub fr4_default: bool,
}

impl NetDelay {
    /// Delay per millimetre (ps/mm), None for a net with no routed copper.
    pub fn ps_per_mm(&self) -> Option<f64> {
        (self.length_mm > 0.0).then(|| self.ps / self.length_mm)
    }
}

/// Delay of one millimetre of a conductor `width` wide on `layer`, and whether the FR-4 default was used.
///
/// The stack-up's impedance calculator gives the effective permittivity (`impedance::calc` with no gap: outer layers
/// are microstrips with their solder mask, inner layers striplines between the adjacent planes). Without that data
/// the FR-4 constant (4.3) is used: an outer layer as a microstrip over a 0.2 mm dielectric, an inner one as a
/// stripline. The delay is `sqrt(eps_eff) / c`.
pub fn ps_per_mm(pcb: &Pcb, layer: Layer, width: Nm) -> (f64, bool) {
    use crate::board::impedance::{self, PS_PER_MM_VACUUM};
    use crate::model::{ImpedanceKind, ImpedanceLayer};
    let (above, below) = impedance::default_refs(&pcb.stackup, layer);
    let geom = ImpedanceLayer {
        layer,
        enabled: true,
        width,
        gap: Nm::ZERO,
        coplanar_gap: Nm::ZERO,
        ref_above: above,
        ref_below: below,
    };
    if let Some(r) = impedance::calc(&pcb.stackup, ImpedanceKind::Single, &geom) {
        return (r.delay_ps_per_mm, false);
    }
    let er = FR4_DK;
    let eps = if above.is_some() && below.is_some() {
        er
    } else {
        let w = width.mm64().max(1e-6);
        (er + 1.0) / 2.0 + (er - 1.0) / 2.0 / (1.0 + 12.0 * DEFAULT_HEIGHT_MM / w).sqrt()
    };
    (eps.sqrt() * PS_PER_MM_VACUUM, true)
}

/// Propagation delay of net `net`: every track segment at the delay of its layer and width, plus every copper arc.
pub fn net_delay(pcb: &Pcb, net: NetId) -> NetDelay {
    let mut out = NetDelay::default();
    // Tracks of one layer and width share their delay: computed once per pair.
    let mut cache: HashMap<(Layer, i64), (f64, bool)> = HashMap::new();
    let mut add = |out: &mut NetDelay, len: f64, layer: Layer, width: Nm| {
        let (per_mm, fb) = *cache.entry((layer, width.0)).or_insert_with(|| ps_per_mm(pcb, layer, width));
        out.length_mm += len;
        out.ps += len * per_mm;
        out.fr4_default |= fb;
    };
    for t in pcb.tracks.iter().filter(|t| t.net == net) {
        add(&mut out, track_length_mm(t), t.layer, t.width);
    }
    for a in pcb.arcs.iter().filter(|a| a.net == net) {
        add(&mut out, crate::board::length::arc_len(a.radius, a.start_deg, a.end_deg), a.layer, a.width);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Stackup;

    #[test]
    fn ipc2221_known_values() {
        // 10 mil wide, 35 um (1.378 mil) copper, external: A = 13.78 mil^2.
        let i10 = ipc2221_current(0.254, 0.035, true, 10.0);
        assert!((i10 - 0.885).abs() < 0.005, "{i10}");
        let i20 = ipc2221_current(0.254, 0.035, true, 20.0);
        assert!((i20 - 1.2015).abs() < 0.005, "{i20}");
        // Internal layers: the constant is half the external one.
        let inner = ipc2221_current(0.254, 0.035, false, 10.0);
        assert!((inner * 2.0 - i10).abs() < 1e-4);
        // Wider track carries more; no temperature rise or no copper carries nothing.
        assert!(ipc2221_current(0.5, 0.035, true, 20.0) > i20);
        assert_eq!(ipc2221_current(0.254, 0.035, true, 0.0), 0.0);
        assert_eq!(ipc2221_current(0.0, 0.035, true, 20.0), 0.0);
    }

    #[test]
    fn copper_resistance_of_a_short_track() {
        // 1 mm long, 0.25 mm wide, 35 um: 1.72e-8 * 1e-3 / (2.5e-4 * 3.5e-5) = 1.966 mOhm.
        let r = resistance_mohm(1.0, 0.25, 0.035);
        assert!((r - 1.966).abs() < 0.001, "{r}");
        assert!((resistance_mohm(10.0, 0.25, 0.035) - 19.66).abs() < 0.01);
    }

    #[test]
    fn status_from_pads_and_open_lines() {
        assert_eq!(net_status(1, false, 0), NetStatus::NoConnections);
        assert_eq!(net_status(0, false, 0), NetStatus::NoConnections);
        assert_eq!(net_status(2, false, 1), NetStatus::Unrouted);
        assert_eq!(net_status(2, true, 1), NetStatus::Partial { done: 0, total: 1 });
        assert_eq!(net_status(3, true, 1), NetStatus::Partial { done: 1, total: 2 });
        assert_eq!(net_status(3, true, 0), NetStatus::Routed);
        assert_eq!(net_status(2, true, 0), NetStatus::Routed);
    }

    #[test]
    fn layer_thickness_falls_back_to_the_side_default() {
        let pcb = Pcb::default();
        assert!((copper_thickness_mm(&pcb, Layer::Top) - 0.035).abs() < 1e-6);
        // A layer the stack-up does not have (a mid layer on a 2-layer board) gets the inner default.
        assert!((copper_thickness_mm(&pcb, Layer::Mid(1)) - 0.0175).abs() < 1e-6);
    }

    #[test]
    fn net_width_is_the_most_common_or_the_class_width() {
        use crate::model::Track;
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        let mk = |w: f64| Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(w),
            points: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(1.0), Nm::ZERO]],
            net: n,
        };
        pcb.tracks.push(mk(0.2));
        pcb.tracks.push(mk(0.3));
        pcb.tracks.push(mk(0.3));
        assert_eq!(net_width(&pcb, n), Nm::from_mm(0.3));
        // Tie: the wider one.
        pcb.tracks.push(mk(0.2));
        assert_eq!(net_width(&pcb, n), Nm::from_mm(0.3));
        // No tracks: the class width (0.25 mm by default).
        let empty = pcb.add_net("E", "Default");
        assert_eq!(net_width(&pcb, empty), Nm::from_mm(0.25));
    }

    #[test]
    fn net_current_is_the_weakest_track() {
        use crate::model::Track;
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.254),
            points: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(1.0), Nm::ZERO]],
            net: n,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.508),
            points: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(1.0), Nm::ZERO]],
            net: n,
        });
        let weak = ipc2221_current(0.254, 0.035, true, 10.0);
        assert!((net_current_a(&pcb, n, 10.0) - weak).abs() < 1e-6);
    }

    /// A board of stack `stack` with one net carrying a straight track of `len_mm` on `layer`.
    fn delay_board(stack: Stackup, layer: Layer, len_mm: f64) -> (Pcb, NetId) {
        let mut pcb = Pcb {
            stackup: stack,
            ..Pcb::default()
        };
        let n = pcb.add_net("SIG", "Default");
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(len_mm), Nm::ZERO]],
            net: n,
        });
        (pcb, n)
    }

    /// The stack-up with every dielectric at `dk`.
    fn stack_with_dk(dk: f32, copper: usize) -> Stackup {
        let mut s = Stackup::with_copper_layers(copper);
        for r in s.layers.iter_mut().filter(|r| r.kind == StackKind::Dielectric) {
            r.dk = dk;
        }
        s
    }

    #[test]
    fn stripline_delay_is_length_over_sqrt_er_c() {
        // Inner layer of a 4-layer board, both planes around it: eps_eff = er = 4.3, so 100 mm is 691.7 ps.
        let (pcb, n) = delay_board(stack_with_dk(4.3, 4), Layer::Mid(1), 100.0);
        let d = net_delay(&pcb, n);
        assert!(!d.fr4_default, "the stack gives the dielectric constant");
        assert!((d.length_mm - 100.0).abs() < 1e-6);
        assert!((d.ps - 691.7).abs() < 0.2, "got {} ps", d.ps);
        assert!((d.ps_per_mm().unwrap() - 6.917).abs() < 0.001);
    }

    #[test]
    fn microstrip_delay_follows_the_effective_permittivity() {
        // Outer layer of a 2-layer board: Hammerstad-Jensen eps_eff (with the solder mask) stays within a few
        // per cent of the simple (er+1)/2 + (er-1)/2 / sqrt(1 + 12 h/w) form.
        let stack = stack_with_dk(4.3, 2);
        let h = stack
            .layers
            .iter()
            .filter(|r| r.kind == StackKind::Dielectric)
            .map(|r| r.thickness.mm64())
            .sum::<f64>();
        let w = 0.2;
        let eps: f64 = (4.3 + 1.0) / 2.0 + (4.3 - 1.0) / 2.0 / (1.0 + 12.0 * h / w).sqrt();
        let want = 100.0 * eps.sqrt() / 0.299_792_458;
        let (pcb, n) = delay_board(stack, Layer::Top, 100.0);
        let d = net_delay(&pcb, n);
        assert!(!d.fr4_default);
        assert!((d.ps - want).abs() / want < 0.05, "got {} ps, simple form {} ps", d.ps, want);
        // A microstrip is faster than the stripline of the same dk.
        assert!(d.ps < 691.7);
    }

    #[test]
    fn no_dielectric_data_uses_the_fr4_default() {
        // Dielectrics with Dk 0 give no usable geometry: the inner stripline falls back to er 4.3 (691.7 ps / 100 mm).
        let (pcb, n) = delay_board(stack_with_dk(0.0, 4), Layer::Mid(1), 100.0);
        let d = net_delay(&pcb, n);
        assert!(d.fr4_default, "the FR-4 default is flagged");
        assert!((d.ps - 691.7).abs() < 0.2, "got {} ps", d.ps);
    }

    #[test]
    fn arcs_add_their_length_and_a_net_without_copper_has_no_rate() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("ARC", "Default");
        assert_eq!(net_delay(&pcb, n).ps_per_mm(), None);
        // A half circle of radius 5 mm: 5 pi mm on the top layer.
        pcb.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Top,
            net: n,
            center: [Nm::ZERO; 2],
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 180.0,
            width: Nm::from_mm(0.2),
        });
        let d = net_delay(&pcb, n);
        assert!((d.length_mm - 5.0 * std::f64::consts::PI).abs() < 1e-6);
        assert!(d.ps > 0.0);
    }
}
