//! Testpoints: pads or vias marked as test points (`Pcb.testpoints`), automatic
//! assignment (one accessible point per net on the chosen side), validation and the report CSV.
//!
//! A testpoint refers to a via by an empty designator and the via's index as text in `pad`; a pad
//! refers to its component designator and pad number.
//!
//! A board test point placed from the schematic (`model::test_point`, a footprint "TP-...") is a testpoint by what it
//! is: `marks` lists it on its pad "1", probed from its footprint's side, without an entry in `Pcb.testpoints`, so a
//! renamed, flipped or removed test point is never out of step.

use crate::model::{Footprint, NetId, PadDef, Pcb, TestPoint};
use crate::units::{Nm, Pt};
use std::collections::{BTreeMap, HashSet};

/// Typical probe pitch: two testpoints closer than this (centre to centre) are reported.
pub const MIN_SPACING_MM: f64 = 1.27;

/// The copper a testpoint probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Via(usize),
    Pad { fp: usize, pad: usize },
}

/// Every testpoint of the board: the marks of `Pcb.testpoints`, then the board test points (footprints of
/// `model::test_point`) that have no mark on their pad, probed from their own side.
pub fn marks(pcb: &Pcb) -> Vec<TestPoint> {
    let mut out = pcb.testpoints.clone();
    for f in pcb.footprints.iter().filter(|f| crate::model::test_point::is_footprint(&f.footprint)) {
        if !out.iter().any(|t| t.designator == f.designator && t.pad == "1") {
            out.push(TestPoint {
                designator: f.designator.clone(),
                pad: "1".into(),
                bottom: f.bottom,
            });
        }
    }
    out
}

/// Whether the testpoint on `designator`'s pad `pad` is a board test point's own (see `marks`): it is not a mark that
/// can be taken off.
pub fn is_own(pcb: &Pcb, designator: &str, pad: &str) -> bool {
    pad == "1"
        && pcb
            .footprints
            .iter()
            .any(|f| f.designator == designator && crate::model::test_point::is_footprint(&f.footprint))
}

/// Finds the via or pad a testpoint refers to. Errors name the missing object.
pub fn resolve(pcb: &Pcb, tp: &TestPoint) -> Result<Target, String> {
    if tp.designator.trim().is_empty() {
        let i: usize = tp.pad.trim().parse().map_err(|_| format!("'{}' is not a via index", tp.pad))?;
        return if i < pcb.vias.len() { Ok(Target::Via(i)) } else { Err(format!("No via {i}")) };
    }
    let fp = pcb
        .footprints
        .iter()
        .position(|f| f.designator == tp.designator)
        .ok_or_else(|| format!("No component {}", tp.designator))?;
    let def = pcb
        .def_of(&pcb.footprints[fp])
        .ok_or_else(|| format!("{} has no footprint definition", tp.designator))?;
    let pad = def
        .pads
        .iter()
        .position(|p| p.number == tp.pad)
        .ok_or_else(|| format!("No pad {} on {}", tp.pad, tp.designator))?;
    Ok(Target::Pad { fp, pad })
}

/// Short name of a testpoint for messages: "U1 pad 5" or "Via #3".
pub fn label(tp: &TestPoint) -> String {
    if tp.designator.trim().is_empty() {
        format!("Via #{}", tp.pad)
    } else {
        format!("{} pad {}", tp.designator, tp.pad)
    }
}

fn pad_def(pcb: &Pcb, fp: usize, pad: usize) -> Option<&PadDef> {
    pcb.def_of(pcb.footprints.get(fp)?)?.pads.get(pad)
}

/// Net of a target (`NetId::NONE` when it has none).
pub fn target_net(pcb: &Pcb, t: Target) -> NetId {
    match t {
        Target::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        Target::Pad { fp, pad } => match (pcb.footprints.get(fp), pad_def(pcb, fp, pad)) {
            (Some(f), Some(p)) => pcb.pad_net(f, &p.number),
            _ => NetId::NONE,
        },
    }
}

/// The side a target can be probed from: `Some(true)` bottom, `Some(false)` top. `None` when both
/// sides reach it (vias and through-hole pads).
pub fn target_side(pcb: &Pcb, t: Target) -> Option<bool> {
    match t {
        Target::Via(_) => None,
        Target::Pad { fp, pad } => {
            let p = pad_def(pcb, fp, pad)?;
            if p.hole > Nm::ZERO {
                None
            } else {
                Some(pcb.footprints[fp].bottom)
            }
        }
    }
}

/// Size of a target: the via diameter, or the larger side of the pad.
fn target_size(pcb: &Pcb, t: Target) -> Nm {
    match t {
        Target::Via(i) => pcb.vias.get(i).map_or(Nm::ZERO, |v| v.dia),
        Target::Pad { fp, pad } => pad_def(pcb, fp, pad).map_or(Nm::ZERO, |p| p.size[0].max(p.size[1])),
    }
}

/// A point of a footprint definition (before turn and mirror) in board millimetres.
fn to_board(f: &Footprint, p: Pt) -> [f64; 2] {
    let (mut x, y) = (p[0].mm64(), p[1].mm64());
    if f.bottom {
        x = -x;
    }
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    [f.pos[0].mm64() + x * c - y * s, f.pos[1].mm64() + x * s + y * c]
}

/// A board point (mm) in the footprint's own frame, before turn and mirror.
fn to_local(f: &Footprint, p: [f64; 2]) -> [f64; 2] {
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    let (dx, dy) = (p[0] - f.pos[0].mm64(), p[1] - f.pos[1].mm64());
    let x = dx * c + dy * s;
    let y = -dx * s + dy * c;
    [if f.bottom { -x } else { x }, y]
}

/// Centre of a target in board millimetres.
pub fn target_pos(pcb: &Pcb, t: Target) -> Option<[f64; 2]> {
    match t {
        Target::Via(i) => pcb.vias.get(i).map(|v| [v.pos[0].mm64(), v.pos[1].mm64()]),
        Target::Pad { fp, pad } => Some(to_board(pcb.footprints.get(fp)?, pad_def(pcb, fp, pad)?.pos)),
    }
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Whether board point `p` lies inside the courtyard of a footprint other than `skip` that sits on
/// the given side: a probe from that side would meet the component body. This is the approximation
/// of "under a component" used by `auto_assign`.
fn covered(pcb: &Pcb, p: [f64; 2], bottom: bool, skip: usize) -> bool {
    pcb.footprints.iter().enumerate().any(|(i, g)| {
        if i == skip || g.bottom != bottom {
            return false;
        }
        let Some(def) = pcb.def_of(g) else { return false };
        let l = to_local(g, p);
        let [a, b] = def.courtyard;
        let (x0, x1) = (a[0].mm64().min(b[0].mm64()), a[0].mm64().max(b[0].mm64()));
        let (y0, y1) = (a[1].mm64().min(b[1].mm64()), a[1].mm64().max(b[1].mm64()));
        l[0] >= x0 && l[0] <= x1 && l[1] >= y0 && l[1] <= y1
    })
}

/// An accessible copper object of a net, as `auto_assign` ranks them.
struct Cand {
    target: Target,
    via: bool,
    covered: bool,
    size: Nm,
    pos: [f64; 2],
}

/// Picks one testpoint per net that has none, probed from `bottom` (or top when false).
///
/// Candidates: vias of the net and through-hole pads (both sides reach them), and surface pads on the
/// probed side; each must be at least `min_size_mm` wide and at least `MIN_SPACING_MM` from the
/// testpoints already placed. Ranking: vias first, then pads not under another component's courtyard
/// on the probed side, then the largest. Nets with a single pad are skipped (nothing to test against).
/// Adds the new testpoints to `pcb.testpoints` and returns them.
pub fn auto_assign(pcb: &mut Pcb, bottom: bool, min_size_mm: f64) -> Vec<TestPoint> {
    let min = Nm::from_mm(min_size_mm.max(0.0));
    let mut probed: HashSet<NetId> = HashSet::new();
    let mut placed: Vec<[f64; 2]> = vec![];
    for tp in &marks(pcb) {
        if let Ok(t) = resolve(pcb, tp) {
            probed.insert(target_net(pcb, t));
            placed.extend(target_pos(pcb, t));
        }
    }
    // Pads of each net, whatever their size or side: a net with one pad is not tested.
    let mut pad_count: BTreeMap<NetId, usize> = BTreeMap::new();
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for p in &def.pads {
            let n = pcb.pad_net(f, &p.number);
            if !n.is_none() {
                *pad_count.entry(n).or_default() += 1;
            }
        }
    }
    let mut groups: BTreeMap<NetId, Vec<Cand>> = BTreeMap::new();
    for (i, v) in pcb.vias.iter().enumerate() {
        if v.net.is_none() || v.dia < min {
            continue;
        }
        groups.entry(v.net).or_default().push(Cand {
            target: Target::Via(i),
            via: true,
            covered: false,
            size: v.dia,
            pos: [v.pos[0].mm64(), v.pos[1].mm64()],
        });
    }
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, p) in def.pads.iter().enumerate() {
            let net = pcb.pad_net(f, &p.number);
            let size = p.size[0].max(p.size[1]);
            let through = p.hole > Nm::ZERO;
            if net.is_none() || size < min || (!through && f.bottom != bottom) {
                continue;
            }
            let pos = to_board(f, p.pos);
            groups.entry(net).or_default().push(Cand {
                target: Target::Pad { fp: fi, pad: pi },
                via: false,
                covered: covered(pcb, pos, bottom, fi),
                size,
                pos,
            });
        }
    }
    let mut added = vec![];
    for (net, cands) in groups {
        if probed.contains(&net) || pad_count.get(&net).copied() == Some(1) {
            continue;
        }
        let best = cands
            .iter()
            .filter(|c| placed.iter().all(|q| dist(*q, c.pos) >= MIN_SPACING_MM))
            .min_by_key(|c| (!c.via, c.covered, std::cmp::Reverse(c.size)));
        let Some(c) = best else { continue };
        let tp = match c.target {
            Target::Via(i) => TestPoint {
                designator: String::new(),
                pad: i.to_string(),
                bottom,
            },
            Target::Pad { fp, pad } => {
                let f = &pcb.footprints[fp];
                let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map(|p| p.number.clone()).unwrap_or_default();
                TestPoint {
                    designator: f.designator.clone(),
                    pad: number,
                    bottom,
                }
            }
        };
        placed.push(c.pos);
        added.push(tp);
    }
    pcb.testpoints.extend(added.iter().cloned());
    added
}

/// Errors when a testpoint at `p` would be closer than `MIN_SPACING_MM` to an existing one.
fn check_spacing(pcb: &Pcb, p: [f64; 2], name: &str) -> Result<(), String> {
    for o in &marks(pcb) {
        let Ok(t) = resolve(pcb, o) else { continue };
        let Some(q) = target_pos(pcb, t) else { continue };
        let d = dist(p, q);
        if d < MIN_SPACING_MM {
            return Err(format!("{name} is {d:.2} mm from {}, closer than {MIN_SPACING_MM:.2} mm", label(o)));
        }
    }
    Ok(())
}

/// Adds a testpoint on pad `pad` of component `designator` (or on via `pad`, its index, with an
/// empty designator), probed from `bottom`. Rejects missing objects, a surface pad probed from the
/// wrong side, a second testpoint on the same copper and one closer than `MIN_SPACING_MM`.
pub fn add(pcb: &mut Pcb, designator: &str, pad: &str, bottom: bool) -> Result<(), String> {
    let tp = TestPoint {
        designator: designator.trim().to_string(),
        pad: pad.trim().to_string(),
        bottom,
    };
    let name = label(&tp);
    let t = resolve(pcb, &tp)?;
    if let Some(side) = target_side(pcb, t) {
        if side != bottom {
            let only = if side { "bottom" } else { "top" };
            return Err(format!("{name} is a surface pad on the {only} side and can only be probed from there"));
        }
    }
    if marks(pcb).iter().any(|o| resolve(pcb, o).ok() == Some(t)) {
        return Err(format!("{name} already has a testpoint"));
    }
    if let Some(p) = target_pos(pcb, t) {
        check_spacing(pcb, p, &name)?;
    }
    pcb.testpoints.push(tp);
    Ok(())
}

/// Removes the testpoint on pad `pad` of `designator` (or via `pad`), and returns it. A testpoint
/// whose object is gone can still be removed by its designator and pad text.
pub fn remove(pcb: &mut Pcb, designator: &str, pad: &str) -> Result<TestPoint, String> {
    let want = TestPoint {
        designator: designator.trim().to_string(),
        pad: pad.trim().to_string(),
        bottom: false,
    };
    let target = resolve(pcb, &want).ok();
    let i = pcb
        .testpoints
        .iter()
        .position(|o| (target.is_some() && resolve(pcb, o).ok() == target) || (o.designator == want.designator && o.pad == want.pad))
        .ok_or_else(|| format!("No testpoint at {}", label(&want)))?;
    Ok(pcb.testpoints.remove(i))
}

/// Problems with the testpoints: objects that no longer exist, a surface pad probed from the wrong
/// side, two testpoints on the same copper, and pairs closer than `MIN_SPACING_MM` (centre to centre).
pub fn validate(pcb: &Pcb) -> Vec<String> {
    let mut out = vec![];
    let mut seen: Vec<Target> = vec![];
    let mut placed: Vec<(String, [f64; 2])> = vec![];
    for tp in &marks(pcb) {
        let name = label(tp);
        let t = match resolve(pcb, tp) {
            Ok(t) => t,
            Err(e) => {
                out.push(format!("{name}: {e}"));
                continue;
            }
        };
        if let Some(side) = target_side(pcb, t) {
            if side != tp.bottom {
                let only = if side { "bottom" } else { "top" };
                out.push(format!("{name}: a surface pad on the {only} side cannot be probed from the other side"));
            }
        }
        if seen.contains(&t) {
            out.push(format!("{name}: the same copper already has a testpoint"));
        }
        seen.push(t);
        if let Some(p) = target_pos(pcb, t) {
            for (other, q) in &placed {
                let d = dist(p, *q);
                if d < MIN_SPACING_MM {
                    out.push(format!("{name} and {other} are {d:.2} mm apart, less than {MIN_SPACING_MM:.2} mm"));
                }
            }
            placed.push((name, p));
        }
    }
    out
}

fn csv_field(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Testpoint report CSV. Columns: Net, Designator ("Via" for vias), Pad (empty for vias), X and Y
/// (mm; Y is measured up from the bottom edge, as in the pick-and-place file), Side (Top/Bottom),
/// Size (via diameter or the larger pad side, mm). Testpoints whose object is missing have no row
/// (see `validate`).
pub fn report_csv(pcb: &Pcb) -> String {
    let mut s = String::from("Net,Designator,Pad,X(mm),Y(mm),Side,Size(mm)\n");
    for tp in &marks(pcb) {
        let Ok(t) = resolve(pcb, tp) else { continue };
        let Some(p) = target_pos(pcb, t) else { continue };
        let net = pcb.net(target_net(pcb, t)).map_or("", |n| n.name.as_str());
        let (des, pad) = match t {
            Target::Via(_) => ("Via", String::new()),
            Target::Pad { .. } => (tp.designator.as_str(), tp.pad.clone()),
        };
        s.push_str(&format!(
            "{},{},{},{:.3},{:.3},{},{:.3}\n",
            csv_field(net),
            csv_field(des),
            csv_field(&pad),
            p[0],
            pcb.board_max().1.mm64() - p[1],
            if tp.bottom { "Bottom" } else { "Top" },
            target_size(pcb, t).mm64()
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, Net, NetClass, PadLayers, PadShape, Via};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// An SMD pad (hole zero) or a through-hole pad (hole > 0), `s` mm square.
    fn pad(number: &str, x: f64, y: f64, s: f64, hole: f64) -> PadDef {
        PadDef {
            number: number.into(),
            pos: [mm(x), mm(y)],
            size: [mm(s), mm(s)],
            shape: PadShape::Rect,
            hole: mm(hole),
            layers: if hole > 0.0 { PadLayers::Through } else { PadLayers::Top },
            rot_deg: 0.0,
            paste: hole == 0.0,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// A definition with a 6 x 6 mm courtyard centred on its origin.
    fn def(name: &str, pads: Vec<PadDef>) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            description: String::new(),
            prefix: "U".into(),
            pads,
            graphics: vec![],
            courtyard: [[mm(-3.0), mm(-3.0)], [mm(3.0), mm(3.0)]],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        }
    }

    fn place(pcb: &mut Pcb, des: &str, def_name: &str, x: f64, y: f64, bottom: bool, nets: &[(&str, NetId)]) {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def_name.into(),
            designator: des.into(),
            comment: String::new(),
            pos: [mm(x), mm(y)],
            rot_deg: 0.0,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: nets.iter().map(|(p, n)| (p.to_string(), *n)).collect(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    fn net(pcb: &mut Pcb, id: u32, name: &str) -> NetId {
        pcb.nets.push(Net {
            classes: vec![],
            id: NetId(id),
            name: name.into(),
            class: NetClass::DEFAULT.into(),
            color: None,
        });
        NetId(id)
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, dia: f64, n: NetId) {
        pcb.vias.push(Via {
            pos: [mm(x), mm(y)],
            dia: mm(dia),
            hole: mm(dia / 2.0),
            net: n,
            ..Default::default()
        });
    }

    fn tp(des: &str, pad: &str, bottom: bool) -> TestPoint {
        TestPoint {
            designator: des.into(),
            pad: pad.into(),
            bottom,
        }
    }

    #[test]
    fn auto_assign_prefers_a_via_over_a_pad() {
        let mut pcb = Pcb::default();
        let gnd = net(&mut pcb, 1, "GND");
        pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "R1", "R", 20.0, 20.0, false, &[("1", gnd)]);
        place(&mut pcb, "R2", "R", 40.0, 20.0, false, &[("1", gnd)]);
        via(&mut pcb, 30.0, 30.0, 0.6, gnd);
        let added = auto_assign(&mut pcb, false, 0.2);
        assert_eq!(added, vec![tp("", "0", false)]);
        assert_eq!(pcb.testpoints, added);
        // Running again adds nothing: the net has a testpoint now.
        assert!(auto_assign(&mut pcb, false, 0.2).is_empty());
    }

    #[test]
    fn auto_assign_skips_single_pad_nets() {
        let mut pcb = Pcb::default();
        let gnd = net(&mut pcb, 1, "GND");
        let nc = net(&mut pcb, 2, "NC");
        pcb.fp_defs
            .insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0), pad("2", 4.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "R1", "R", 20.0, 20.0, false, &[("1", nc), ("2", gnd)]);
        place(&mut pcb, "R2", "R", 40.0, 20.0, false, &[("2", gnd)]);
        let added = auto_assign(&mut pcb, false, 0.2);
        assert_eq!(added.len(), 1, "{added:?}");
        assert_eq!(target_net(&pcb, resolve(&pcb, &added[0]).unwrap()), gnd);
    }

    #[test]
    fn auto_assign_respects_min_size() {
        let build = || {
            let mut pcb = Pcb::default();
            let sig = net(&mut pcb, 1, "SIG");
            pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 0.5, 0.0)]));
            place(&mut pcb, "R1", "R", 20.0, 20.0, false, &[("1", sig)]);
            place(&mut pcb, "R2", "R", 40.0, 20.0, false, &[("1", sig)]);
            via(&mut pcb, 30.0, 30.0, 0.3, sig);
            pcb
        };
        let mut a = build();
        assert!(auto_assign(&mut a, false, 0.6).is_empty());
        let mut b = build();
        let got = auto_assign(&mut b, false, 0.4);
        assert_eq!(got.len(), 1);
        assert!(!got[0].designator.is_empty(), "the 0.3 mm via is below 0.4 mm, so a pad is chosen");
    }

    #[test]
    fn auto_assign_prefers_a_pad_outside_other_courtyards() {
        let mut pcb = Pcb::default();
        let sig = net(&mut pcb, 1, "SIG");
        // U1's pad "2" (local x = 4) lands inside the courtyard of BLK at (26, 20); it is listed first.
        pcb.fp_defs
            .insert("R".into(), def("R", vec![pad("2", 4.0, 0.0, 1.0, 0.0), pad("1", 0.0, 0.0, 1.0, 0.0)]));
        pcb.fp_defs.insert("BLK".into(), def("BLK", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "U1", "R", 20.0, 20.0, false, &[("1", sig), ("2", sig)]);
        place(&mut pcb, "U2", "BLK", 26.0, 20.0, false, &[]);
        place(&mut pcb, "U3", "R", 40.0, 20.0, false, &[("1", sig)]);
        let added = auto_assign(&mut pcb, false, 0.2);
        assert_eq!(added, vec![tp("U1", "1", false)]);
    }

    #[test]
    fn auto_assign_uses_only_surface_pads_of_the_probed_side() {
        let mut pcb = Pcb::default();
        let sig = net(&mut pcb, 1, "SIG");
        pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "B1", "R", 0.0, 0.0, true, &[("1", sig)]);
        place(&mut pcb, "T1", "R", 30.0, 0.0, false, &[("1", sig)]);
        let mut top = pcb.clone();
        assert_eq!(auto_assign(&mut top, false, 0.2), vec![tp("T1", "1", false)]);
        let mut bot = pcb;
        assert_eq!(auto_assign(&mut bot, true, 0.2), vec![tp("B1", "1", true)]);
    }

    #[test]
    fn validate_reports_missing_objects_and_spacing() {
        let mut pcb = Pcb::default();
        let a = net(&mut pcb, 1, "A");
        let b = net(&mut pcb, 2, "B");
        via(&mut pcb, 10.0, 10.0, 0.6, a);
        via(&mut pcb, 11.0, 10.0, 0.6, b);
        pcb.testpoints = vec![tp("", "0", false), tp("", "1", false)];
        let msgs = validate(&pcb);
        assert_eq!(msgs.len(), 1, "{msgs:?}");
        assert!(msgs[0].contains("apart"), "{msgs:?}");
        // Spread apart: no problems.
        pcb.vias[1].pos = [mm(13.0), mm(10.0)];
        assert!(validate(&pcb).is_empty());
        // Missing objects are reported, and never a panic.
        pcb.testpoints = vec![tp("", "9", false), tp("U9", "1", false)];
        let msgs = validate(&pcb);
        assert!(msgs.iter().any(|m| m.contains("No via 9")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("No component U9")), "{msgs:?}");
    }

    #[test]
    fn add_and_remove_validate_their_input() {
        let mut pcb = Pcb::default();
        let a = net(&mut pcb, 1, "A");
        pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "R1", "R", 20.0, 20.0, false, &[("1", a)]);
        place(&mut pcb, "B1", "R", 40.0, 20.0, true, &[("1", a)]);
        via(&mut pcb, 30.0, 30.0, 0.6, a);

        assert!(add(&mut pcb, "R9", "1", false).unwrap_err().contains("No component R9"));
        assert!(add(&mut pcb, "R1", "3", false).unwrap_err().contains("No pad 3"));
        assert!(add(&mut pcb, "B1", "1", false).unwrap_err().contains("bottom side"));
        assert!(add(&mut pcb, "", "5", false).unwrap_err().contains("No via 5"));
        add(&mut pcb, "R1", "1", false).unwrap();
        assert!(add(&mut pcb, "R1", "1", false).unwrap_err().contains("already"));
        // A via 1.0 mm from R1.1 would be closer than the probe pitch.
        via(&mut pcb, 21.0, 20.0, 0.6, a);
        assert!(add(&mut pcb, "", "1", true).unwrap_err().contains("closer than"));
        add(&mut pcb, "", "0", false).unwrap();

        let gone = remove(&mut pcb, "", "0").unwrap();
        assert_eq!(gone, tp("", "0", false));
        assert!(remove(&mut pcb, "", "0").is_err());
        assert_eq!(pcb.testpoints, vec![tp("R1", "1", false)]);
    }

    #[test]
    fn a_board_test_point_is_a_testpoint_on_its_own_side_without_a_mark() {
        let mut pcb = Pcb::default();
        let sig = net(&mut pcb, 1, "SIG");
        let name = crate::model::test_point::DEFAULT_FOOTPRINT;
        pcb.ensure_def(name);
        place(&mut pcb, "TP1", name, 20.0, 20.0, false, &[("1", sig)]);
        assert!(pcb.testpoints.is_empty());
        assert_eq!(marks(&pcb), vec![tp("TP1", "1", false)]);
        assert!(is_own(&pcb, "TP1", "1"));
        assert!(validate(&pcb).is_empty(), "{:?}", validate(&pcb));
        // Renamed and flipped: the testpoint follows.
        pcb.footprints[0].designator = "TP7".into();
        pcb.footprints[0].bottom = true;
        assert_eq!(marks(&pcb), vec![tp("TP7", "1", true)]);
        assert!(
            report_csv(&pcb).contains("\"SIG\",\"TP7\",\"1\",20.000,40.000,Bottom,1.000"),
            "{}",
            report_csv(&pcb)
        );
        // A mark of its own on the pad is not listed twice, and another footprint's pad is not own.
        pcb.testpoints.push(tp("TP7", "1", true));
        assert_eq!(marks(&pcb).len(), 1);
        assert!(add(&mut pcb, "TP7", "1", true).unwrap_err().contains("already"));
        pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "R1", "R", 40.0, 20.0, false, &[("1", sig)]);
        assert!(!is_own(&pcb, "R1", "1"));
        // Removed from the board: no testpoint is left (the stored mark is reported as missing by `validate`).
        pcb.footprints.remove(0);
        pcb.testpoints.clear();
        assert!(marks(&pcb).is_empty());
    }

    #[test]
    fn report_csv_lists_vias_and_pads_with_pnp_style_y() {
        let mut pcb = Pcb::default(); // 80 x 60 mm board
        let gnd = net(&mut pcb, 1, "GND");
        pcb.fp_defs.insert("R".into(), def("R", vec![pad("1", 0.0, 0.0, 1.0, 0.0)]));
        place(&mut pcb, "R1", "R", 20.0, 20.0, false, &[("1", gnd)]);
        via(&mut pcb, 10.0, 10.0, 0.6, gnd);
        pcb.testpoints = vec![tp("", "0", false), tp("R1", "1", false)];
        let csv = report_csv(&pcb);
        assert_eq!(
            csv,
            "Net,Designator,Pad,X(mm),Y(mm),Side,Size(mm)\n\
             \"GND\",\"Via\",\"\",10.000,50.000,Top,0.600\n\
             \"GND\",\"R1\",\"1\",20.000,40.000,Top,1.000\n"
        );
    }
}
