//! Design rule check.

use super::geom::{fp_bbox, pcb_bbox};
use crate::model::*;

/// Design rule check. Level 0 = error, 1 = warning, 2 = info.
pub fn drc(pcb: &Pcb) -> Vec<(u8, String)> {
    let mut out = vec![];
    let board = pcb_bbox(pcb);
    let mut seen: Vec<&str> = vec![];
    for f in &pcb.footprints {
        if seen.contains(&f.designator.as_str()) {
            out.push((0, format!("Duplicate designator {}", f.designator)));
        }
        seen.push(&f.designator);
        if !super::outline::footprint_on_board(pcb, fp_bbox(pcb, f)) {
            out.push((0, format!("Component {} is outside the board outline", f.designator)));
        }
    }
    for (i, a) in pcb.footprints.iter().enumerate() {
        for b in pcb.footprints.iter().skip(i + 1) {
            if a.bottom == b.bottom && fp_bbox(pcb, a).shrink(0.05).intersects(fp_bbox(pcb, b).shrink(0.05)) {
                out.push((1, format!("Component clearance: {} overlaps {}", a.designator, b.designator)));
            }
        }
    }
    for t in &pcb.tracks {
        if t.width < pcb.min_width {
            out.push((
                1,
                format!(
                    "Width constraint: track on {} is {:.2}mm (min {:.2}mm)",
                    t.layer.name(),
                    t.width.mm(),
                    pcb.min_width.mm()
                ),
            ));
        }
        if !super::outline::track_on_board(pcb, &board, &t.points) {
            out.push((0, format!("Track on {} leaves the board outline", t.layer.name())));
        }
    }
    out.extend(super::obj_copper::drc(pcb, board));
    out.extend(super::obj_graphics::violations(pcb));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    fn fp(name: &str, des: &str, x: f64, y: f64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: name.into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg: 0.0,
            bottom: false,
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

    fn track(width: Nm, pts: &[(f64, f64)]) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width,
            points: pts.iter().map(|&(x, y)| [Nm::from_mm(x), Nm::from_mm(y)]).collect(),
            net: NetId::NONE,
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

    #[test]
    fn demo_board_reports_nothing_today() {
        // Recorded result: the demo board is clean (no errors or warnings).
        assert!(drc(&demo_pcb()).is_empty());
    }

    #[test]
    fn empty_board_has_no_problems() {
        assert!(drc(&Pcb::default()).is_empty());
    }

    #[test]
    fn duplicate_designator_is_an_error() {
        let pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0), fp("RES-0603", "R1", 50.0, 20.0)], vec![]);
        assert_eq!(drc(&pcb), vec![(0, "Duplicate designator R1".to_string())]);
    }

    #[test]
    fn footprint_outside_board_is_an_error() {
        let pcb = board(vec![fp("RES-0603", "R1", -10.0, 10.0)], vec![]);
        assert_eq!(drc(&pcb), vec![(0, "Component R1 is outside the board outline".to_string())]);
    }

    #[test]
    fn track_thinner_than_min_width_is_a_warning() {
        let pcb = board(vec![], vec![track(Nm::from_mm(0.1), &[(10.0, 10.0), (20.0, 10.0)])]);
        assert_eq!(drc(&pcb), vec![(1, "Width constraint: track on Top Layer is 0.10mm (min 0.20mm)".to_string())]);
    }

    #[test]
    fn track_exactly_min_width_is_allowed() {
        let pcb = board(vec![], vec![track(Pcb::default().min_width, &[(10.0, 10.0), (20.0, 10.0)])]);
        assert!(drc(&pcb).is_empty());
    }

    #[test]
    fn track_one_nanometre_below_min_width_is_a_warning() {
        let min = Pcb::default().min_width;
        let pcb = board(vec![], vec![track(Nm(min.0 - 1), &[(10.0, 10.0), (20.0, 10.0)])]);
        assert_eq!(drc(&pcb).len(), 1);
        assert_eq!(drc(&pcb)[0].0, 1);
    }

    #[test]
    fn track_point_outside_board_is_an_error() {
        let pcb = board(vec![], vec![track(Nm::from_mm(0.3), &[(10.0, 10.0), (85.0, 10.0)])]);
        assert_eq!(drc(&pcb), vec![(0, "Track on Top Layer leaves the board outline".to_string())]);
    }

    #[test]
    fn track_leaving_board_is_reported_once_per_track() {
        let pcb = board(vec![], vec![track(Nm::from_mm(0.3), &[(85.0, 10.0), (90.0, 10.0), (95.0, 10.0)])]);
        assert_eq!(drc(&pcb).len(), 1);
    }

    #[test]
    fn overlapping_footprints_on_the_same_side_are_a_warning() {
        let pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0), fp("RES-0603", "R2", 20.0, 20.0)], vec![]);
        assert_eq!(drc(&pcb), vec![(1, "Component clearance: R1 overlaps R2".to_string())]);
    }

    #[test]
    fn footprints_on_opposite_sides_do_not_clash() {
        let mut bottom = fp("RES-0603", "R2", 20.0, 20.0);
        bottom.bottom = true;
        let pcb = board(vec![fp("RES-0603", "R1", 20.0, 20.0), bottom], vec![]);
        assert!(drc(&pcb).is_empty());
    }
}
