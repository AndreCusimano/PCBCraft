//! Paste arrays: linear and circular copies of footprints / vias / tracks / schematic parts,
//! with designator increment.
//!
//! `count` copies are added and the source stays where it is. Copy `k` (1..=count) of a linear
//! array is offset by `k * (dx, dy)`; copy `k` of a circular array is turned by `k * step_deg`
//! around `center`. Footprint copies are new components: their pad nets are cleared and they are
//! not linked to a schematic part (`sch_uid` 0). Schematic parts keep their symbol, value and
//! parameters. Designators continue from the highest existing number of the same prefix, stepping
//! by `increment`. Power objects keep their designator (it is the net name).
//!
//! Units: footprints, vias and tracks take `ArrayKind` in millimetres; `part_array` takes the same
//! numbers in schematic sheet units (1 unit = 0.254 mm).
//!
//! For circular arrays a copy is rotated (footprint `rot_deg`, schematic `rot`, and a track's
//! shape) only when `rotate_items` is set; otherwise it is only moved around the circle. Vias are
//! round, so they are never rotated.

use std::collections::HashMap;

use crate::model::{Footprint, Part, Pcb, Sheet, Track, Via};
use crate::sheet_geom::quarter_turns;
use crate::units::{Nm, Pt};

#[derive(Clone, Debug, PartialEq)]
pub enum ArrayKind {
    Linear {
        count: u32,
        dx_mm: f64,
        dy_mm: f64,
    },
    Circular {
        count: u32,
        center: [f64; 2],
        step_deg: f64,
        rotate_items: bool,
    },
}

fn validate(kind: &ArrayKind) -> Result<(), String> {
    let (count, finite) = match kind {
        ArrayKind::Linear { count, dx_mm, dy_mm } => (*count, dx_mm.is_finite() && dy_mm.is_finite()),
        ArrayKind::Circular { count, center, step_deg, .. } => (*count, center.iter().all(|v| v.is_finite()) && step_deg.is_finite()),
    };
    if count == 0 {
        return Err("An array needs at least 1 copy".into());
    }
    if !finite {
        return Err("Array values must be finite numbers".into());
    }
    Ok(())
}

fn count_of(kind: &ArrayKind) -> u32 {
    match kind {
        ArrayKind::Linear { count, .. } | ArrayKind::Circular { count, .. } => *count,
    }
}

fn rotates(kind: &ArrayKind) -> bool {
    matches!(kind, ArrayKind::Circular { rotate_items: true, .. })
}

/// Position of point `p` in copy `k` (1-based), in the units of `kind`.
fn moved(kind: &ArrayKind, p: [f64; 2], k: u32) -> [f64; 2] {
    match kind {
        ArrayKind::Linear { dx_mm, dy_mm, .. } => [p[0] + k as f64 * dx_mm, p[1] + k as f64 * dy_mm],
        ArrayKind::Circular { center, step_deg, .. } => {
            let (s, c) = (k as f64 * step_deg).to_radians().sin_cos();
            let (x, y) = (p[0] - center[0], p[1] - center[1]);
            [center[0] + x * c - y * s, center[1] + x * s + y * c]
        }
    }
}

/// Turn of copy `k` in degrees (0 unless the copies rotate).
fn turn_deg(kind: &ArrayKind, k: u32) -> f64 {
    match kind {
        ArrayKind::Circular {
            step_deg, rotate_items: true, ..
        } => k as f64 * step_deg,
        _ => 0.0,
    }
}

/// Points of a track or via in copy `k`. A rotating copy turns its points about the centre; any
/// other copy is translated by the move of its first point.
fn move_shape(kind: &ArrayKind, pts: &[Pt], k: u32) -> Vec<Pt> {
    let mm: Vec<[f64; 2]> = pts.iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect();
    let moved_pts: Vec<[f64; 2]> = if rotates(kind) || mm.is_empty() {
        mm.iter().map(|&p| moved(kind, p, k)).collect()
    } else {
        let a = mm[0];
        let b = moved(kind, a, k);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        mm.iter().map(|p| [p[0] + dx, p[1] + dy]).collect()
    };
    moved_pts.iter().map(|q| [Nm::from_mm(q[0]), Nm::from_mm(q[1])]).collect()
}

/// Splits a designator into its prefix and its number ("R13" -> ("R", Some(13)), "TP" -> ("TP", None)).
fn split_designator(d: &str) -> (&str, Option<u32>) {
    let prefix = d.trim_end_matches(|c: char| c.is_ascii_digit());
    (prefix, d[prefix.len()..].parse().ok())
}

/// Hands out the designators of the new copies: per prefix, the highest existing number plus
/// `step`, then plus `step` again for each further copy.
struct Numbering {
    last: HashMap<String, u32>,
    step: u32,
}

impl Numbering {
    fn new<'a>(existing: impl Iterator<Item = &'a str>, step: u32) -> Self {
        let mut last: HashMap<String, u32> = HashMap::new();
        for d in existing {
            if let (prefix, Some(n)) = split_designator(d) {
                let e = last.entry(prefix.to_string()).or_insert(0);
                *e = (*e).max(n);
            }
        }
        Numbering { last, step }
    }

    /// The next designator for a copy of an object called `source`.
    fn take(&mut self, source: &str) -> String {
        let (prefix, _) = split_designator(source);
        let n = self.last.entry(prefix.to_string()).or_insert(0);
        *n += self.step;
        format!("{prefix}{n}")
    }
}

fn check_increment(increment: u32) -> Result<(), String> {
    if increment == 0 {
        return Err("The designator increment must be at least 1".into());
    }
    Ok(())
}

/// Copies the footprints `designators` as an array; new designators get the next free numbers
/// (`increment` step). Returns the new designators, copy by copy (all listed footprints for copy 1,
/// then for copy 2, ...).
pub fn footprint_array(pcb: &mut Pcb, designators: &[String], kind: &ArrayKind, increment: u32) -> Result<Vec<String>, String> {
    validate(kind)?;
    check_increment(increment)?;
    if designators.is_empty() {
        return Err("No components given for the array".into());
    }
    let sources: Vec<Footprint> = designators
        .iter()
        .map(|d| {
            pcb.footprints
                .iter()
                .find(|f| f.designator.eq_ignore_ascii_case(d))
                .cloned()
                .ok_or_else(|| format!("No component {d}"))
        })
        .collect::<Result<_, _>>()?;
    let mut numbering = Numbering::new(pcb.footprints.iter().map(|f| f.designator.as_str()), increment);
    let mut added = Vec::new();
    for k in 1..=count_of(kind) {
        for src in &sources {
            let p = moved(kind, [src.pos[0].mm64(), src.pos[1].mm64()], k);
            let mut f = src.clone();
            f.uid = 0;
            f.sch_uid = 0;
            f.pad_nets.clear();
            f.pos = [Nm::from_mm(p[0]), Nm::from_mm(p[1])];
            f.rot_deg = (src.rot_deg as f64 + turn_deg(kind, k)).rem_euclid(360.0) as f32;
            f.designator = numbering.take(&src.designator);
            added.push(f.designator.clone());
            pcb.footprints.push(f);
        }
    }
    Ok(added)
}

/// Copies the via `via_index` as an array (the copies keep its net). Returns the number added.
pub fn via_array(pcb: &mut Pcb, via_index: usize, kind: &ArrayKind) -> Result<usize, String> {
    validate(kind)?;
    let src: Via = pcb.vias.get(via_index).cloned().ok_or_else(|| format!("No via {via_index}"))?;
    for k in 1..=count_of(kind) {
        let pos = move_shape(kind, &[src.pos], k)[0];
        pcb.vias.push(Via { pos, ..src.clone() });
    }
    Ok(count_of(kind) as usize)
}

/// Copies the track `track_index` as an array (the copies keep its net and layer). Returns the
/// number added.
pub fn track_array(pcb: &mut Pcb, track_index: usize, kind: &ArrayKind) -> Result<usize, String> {
    validate(kind)?;
    let src: Track = pcb.tracks.get(track_index).cloned().ok_or_else(|| format!("No track {track_index}"))?;
    for k in 1..=count_of(kind) {
        let points = move_shape(kind, &src.points, k);
        pcb.tracks.push(Track { points, ..src.clone() });
    }
    Ok(count_of(kind) as usize)
}

/// Copies the parts `designators` of a schematic as an array (same rules as `footprint_array`).
/// Positions and `kind` numbers are in sheet units. A circular array with `rotate_items` turns the
/// copies in quarter turns, so its step must be a multiple of 90 degrees.
pub fn part_array(sheet: &mut Sheet, designators: &[String], kind: &ArrayKind, increment: u32) -> Result<Vec<String>, String> {
    validate(kind)?;
    check_increment(increment)?;
    if designators.is_empty() {
        return Err("No parts given for the array".into());
    }
    let sources: Vec<Part> = designators
        .iter()
        .map(|d| {
            sheet
                .parts
                .iter()
                .find(|p| p.designator.eq_ignore_ascii_case(d))
                .cloned()
                .ok_or_else(|| format!("No part {d}"))
        })
        .collect::<Result<_, _>>()?;
    let mut numbering = Numbering::new(sheet.parts.iter().map(|p| p.designator.as_str()), increment);
    let mut added = Vec::new();
    for k in 1..=count_of(kind) {
        let turns = if rotates(kind) {
            let deg = turn_deg(kind, k) as f32;
            quarter_turns(deg).ok_or("A rotating schematic array needs a step that is a multiple of 90 degrees")?
        } else {
            0
        };
        for src in &sources {
            let p = moved(kind, [src.pos[0] as f64, src.pos[1] as f64], k);
            let mut part = src.clone();
            part.uid = 0;
            part.pos = [p[0] as f32, p[1] as f32];
            part.rot = (src.rot % 4 + turns) % 4;
            if !sheet.is_power(src) {
                part.designator = numbering.take(&src.designator);
            }
            added.push(part.designator.clone());
            sheet.use_symbol(&part.symbol);
            sheet.parts.push(part);
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, NetId};

    fn fp(des: &str, x: f64, y: f64, rot: f32) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 7,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: "10k".into(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg: rot,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), NetId(2)), ("2".into(), NetId(3))],
            sch_uid: 9,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn board() -> Pcb {
        Pcb {
            footprints: vec![
                fp("R1", 20.0, 10.0, 0.0),
                fp("R13", 5.0, 5.0, 0.0),
                fp("RA1", 1.0, 1.0, 0.0),
                fp("C2", 1.0, 2.0, 0.0),
            ],
            ..Pcb::default()
        }
    }

    fn near(a: Nm, mm: f64) -> bool {
        (a.0 - Nm::from_mm(mm).0).abs() <= 1
    }

    fn des(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn linear_array_continues_the_highest_number() {
        let mut pcb = board();
        let kind = ArrayKind::Linear {
            count: 3,
            dx_mm: 2.0,
            dy_mm: 0.5,
        };
        let added = footprint_array(&mut pcb, &des(&["R1"]), &kind, 1).unwrap();
        assert_eq!(added, des(&["R14", "R15", "R16"]));
        assert_eq!(pcb.footprints.len(), 4 + 3);
        for (i, f) in pcb.footprints[4..].iter().enumerate() {
            let k = (i + 1) as f64;
            assert!(near(f.pos[0], 20.0 + 2.0 * k), "x of copy {k}");
            assert!(near(f.pos[1], 10.0 + 0.5 * k), "y of copy {k}");
            assert_eq!(f.uid, 0);
            assert_eq!(f.sch_uid, 0);
            assert!(f.pad_nets.is_empty(), "copies are new components: no pad nets");
            assert_eq!(f.comment, "10k");
        }
        assert_eq!(pcb.footprints[0].pad_nets.len(), 2, "the source keeps its nets");
        assert_eq!(pcb.footprints[0].sch_uid, 9, "the source keeps its link");
    }

    #[test]
    fn increment_steps_the_numbers() {
        let mut pcb = board();
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 1.0,
            dy_mm: 0.0,
        };
        let added = footprint_array(&mut pcb, &des(&["R1"]), &kind, 2).unwrap();
        assert_eq!(added, des(&["R15", "R17"]));
    }

    #[test]
    fn several_sources_are_copied_copy_by_copy() {
        let mut pcb = board();
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 0.0,
            dy_mm: 3.0,
        };
        let added = footprint_array(&mut pcb, &des(&["R1", "C2"]), &kind, 1).unwrap();
        assert_eq!(added, des(&["R14", "C3", "R15", "C4"]));
    }

    #[test]
    fn circular_array_positions_and_rotations() {
        let mut pcb = board();
        let kind = ArrayKind::Circular {
            count: 3,
            center: [10.0, 10.0],
            step_deg: 90.0,
            rotate_items: true,
        };
        footprint_array(&mut pcb, &des(&["R1"]), &kind, 1).unwrap();
        // R1 is at (20, 10): radius 10 to the right of the centre.
        let expect = [(10.0, 20.0, 90.0), (0.0, 10.0, 180.0), (10.0, 0.0, 270.0)];
        for (f, (x, y, rot)) in pcb.footprints[4..].iter().zip(expect) {
            assert!(near(f.pos[0], x), "x {x}: {:?}", f.pos);
            assert!(near(f.pos[1], y), "y {y}: {:?}", f.pos);
            assert!((f.rot_deg as f64 - rot).abs() < 1e-4, "rot {rot}: {}", f.rot_deg);
        }
    }

    #[test]
    fn circular_array_without_rotation_keeps_the_angle() {
        let mut pcb = board();
        let kind = ArrayKind::Circular {
            count: 1,
            center: [10.0, 10.0],
            step_deg: 45.0,
            rotate_items: false,
        };
        footprint_array(&mut pcb, &des(&["R1"]), &kind, 1).unwrap();
        let f = &pcb.footprints[4];
        let r = 10.0 / 2f64.sqrt();
        assert!(near(f.pos[0], 10.0 + r), "{:?}", f.pos);
        assert!(near(f.pos[1], 10.0 + r), "{:?}", f.pos);
        assert_eq!(f.rot_deg, 0.0);
    }

    #[test]
    fn errors_are_reported_and_leave_the_board_alone() {
        let mut pcb = board();
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 1.0,
            dy_mm: 0.0,
        };
        assert!(footprint_array(&mut pcb, &des(&["U9"]), &kind, 1).is_err());
        assert!(footprint_array(&mut pcb, &des(&["R1"]), &kind, 0).is_err());
        let zero = ArrayKind::Linear {
            count: 0,
            dx_mm: 1.0,
            dy_mm: 0.0,
        };
        assert!(footprint_array(&mut pcb, &des(&["R1"]), &zero, 1).is_err());
        assert_eq!(pcb.footprints.len(), 4);
    }

    #[test]
    fn via_array_keeps_the_net() {
        let mut pcb = Pcb::default();
        pcb.vias.push(Via {
            pos: [Nm::from_mm(4.0), Nm::from_mm(1.0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(5),
            ..Default::default()
        });
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 5.0,
            dy_mm: 0.0,
        };
        assert_eq!(via_array(&mut pcb, 0, &kind), Ok(2));
        assert_eq!(pcb.vias.len(), 3);
        assert!(pcb.vias.iter().all(|v| v.net == NetId(5)));
        assert!(near(pcb.vias[1].pos[0], 9.0));
        assert!(near(pcb.vias[2].pos[0], 14.0));
        assert!(near(pcb.vias[2].pos[1], 1.0));
        assert!(near(pcb.vias[2].dia, 0.6));
        assert!(via_array(&mut pcb, 99, &kind).is_err());
    }

    #[test]
    fn track_array_keeps_net_and_layer_and_moves_the_shape() {
        let mut pcb = Pcb::default();
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Bottom,
            width: Nm::from_mm(0.25),
            points: vec![p(0.0, 0.0), p(2.0, 0.0)],
            net: NetId(4),
        });
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 0.0,
            dy_mm: 1.0,
        };
        assert_eq!(track_array(&mut pcb, 0, &kind), Ok(2));
        assert_eq!(pcb.tracks.len(), 3);
        let t = &pcb.tracks[2];
        assert_eq!(t.layer, Layer::Bottom);
        assert_eq!(t.net, NetId(4));
        assert!(near(t.points[0][1], 2.0));
        assert!(near(t.points[1][0], 2.0));
        assert!(near(t.points[1][1], 2.0));
    }

    #[test]
    fn circular_track_array_turns_the_shape_when_asked() {
        let mut pcb = Pcb::default();
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![p(11.0, 10.0), p(12.0, 10.0)],
            net: NetId::NONE,
        });
        let turn = ArrayKind::Circular {
            count: 1,
            center: [10.0, 10.0],
            step_deg: 90.0,
            rotate_items: true,
        };
        track_array(&mut pcb, 0, &turn).unwrap();
        let t = &pcb.tracks[1];
        assert!(near(t.points[0][0], 10.0) && near(t.points[0][1], 11.0));
        assert!(near(t.points[1][0], 10.0) && near(t.points[1][1], 12.0));
        let slide = ArrayKind::Circular {
            count: 1,
            center: [10.0, 10.0],
            step_deg: 90.0,
            rotate_items: false,
        };
        track_array(&mut pcb, 0, &slide).unwrap();
        let t = &pcb.tracks[2];
        // Translated by the move of the first point: (11,10) -> (10,11).
        assert!(near(t.points[0][0], 10.0) && near(t.points[0][1], 11.0));
        assert!(near(t.points[1][0], 11.0) && near(t.points[1][1], 11.0));
    }

    fn sheet_with(parts: &[(&str, f32, f32, u8)]) -> Sheet {
        let mut s = Sheet::default();
        s.use_symbol("Resistor");
        for &(d, x, y, rot) in parts {
            s.parts.push(Part {
                uid: 1,
                symbol: "Resistor".into(),
                pos: [x, y],
                rot,
                designator: d.into(),
                value: "10k".into(),
                description: String::new(),
                component: "RES".into(),
                mirror_x: false,
                mirror_y: false,
                part: 0,
                params: vec![("Tol".into(), "1%".into())],
                ..Default::default()
            });
        }
        s
    }

    #[test]
    fn sheet_linear_array_numbers_and_positions() {
        let mut s = sheet_with(&[("R1", 10.0, 10.0, 0), ("R3", 30.0, 10.0, 0)]);
        let kind = ArrayKind::Linear {
            count: 2,
            dx_mm: 4.0,
            dy_mm: 0.0,
        };
        let added = part_array(&mut s, &des(&["R1"]), &kind, 1).unwrap();
        assert_eq!(added, des(&["R4", "R5"]));
        assert_eq!(s.parts.len(), 4);
        assert_eq!(s.parts[2].pos, [14.0, 10.0]);
        assert_eq!(s.parts[3].pos, [18.0, 10.0]);
        assert_eq!(s.parts[2].uid, 0);
        assert_eq!(s.parts[2].value, "10k");
        assert_eq!(s.parts[2].params, vec![("Tol".to_string(), "1%".to_string())]);
        assert!(s.symbols.contains_key("Resistor"));
    }

    #[test]
    fn sheet_circular_array_turns_quarter_turns() {
        let mut s = sheet_with(&[("R1", 20.0, 10.0, 1)]);
        let kind = ArrayKind::Circular {
            count: 3,
            center: [10.0, 10.0],
            step_deg: 90.0,
            rotate_items: true,
        };
        part_array(&mut s, &des(&["R1"]), &kind, 1).unwrap();
        let expect = [([10.0, 20.0], 2u8), ([0.0, 10.0], 3), ([10.0, 0.0], 0)];
        for (p, (pos, rot)) in s.parts[1..].iter().zip(expect) {
            assert!((p.pos[0] - pos[0]).abs() < 1e-4 && (p.pos[1] - pos[1]).abs() < 1e-4, "{:?}", p.pos);
            assert_eq!(p.rot, rot);
        }
        let mut s2 = sheet_with(&[("R1", 20.0, 10.0, 0)]);
        let odd = ArrayKind::Circular {
            count: 1,
            center: [10.0, 10.0],
            step_deg: 45.0,
            rotate_items: true,
        };
        assert!(part_array(&mut s2, &des(&["R1"]), &odd, 1).is_err());
        assert_eq!(s2.parts.len(), 1);
    }

    #[test]
    fn sheet_power_objects_keep_their_designator() {
        let mut s = sheet_with(&[("GND", 10.0, 10.0, 0)]);
        s.parts[0].symbol = "Ground Port".into();
        s.use_symbol("Ground Port");
        let kind = ArrayKind::Linear {
            count: 1,
            dx_mm: 2.0,
            dy_mm: 0.0,
        };
        assert_eq!(part_array(&mut s, &des(&["GND"]), &kind, 1).unwrap(), des(&["GND"]));
    }
}
