//! Output files and reports: board information (the pick-and-place CSV is in `output::bom`).

use crate::model::*;
use crate::sheet::p2;
use crate::units::pt_mm;

/// Lines for Reports > Board Information.
pub fn board_info(pcb: &Pcb) -> Vec<String> {
    let top = pcb.footprints.iter().filter(|f| !f.bottom).count();
    let pads: usize = pcb.footprints.iter().map(|f| pcb.def_of(f).map_or(0, |d| d.pads.len())).sum();
    let len: f32 = pcb
        .tracks
        .iter()
        .flat_map(|t| t.points.windows(2).map(|s| p2(pt_mm(s[0])).distance(p2(pt_mm(s[1])))))
        .sum();
    let (bw, bh) = if pcb.has_board() { pcb.board_size() } else { (pcb.board_w, pcb.board_h) };
    vec![
        format!("Board size: {:.2} x {:.2} mm, area {:.1} sq mm", bw.mm(), bh.mm(), pcb.board_area()),
        format!("Components: {} ({} top, {} bottom)", pcb.footprints.len(), top, pcb.footprints.len() - top),
        format!("Pads: {pads}, vias: {}", pcb.vias.len()),
        format!("Tracks: {} segments, total length {:.1} mm", pcb.tracks.len(), len),
        format!("Smallest allowed track width: {:.2} mm", pcb.min_width.mm()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::bom::pnp_csv;
    use crate::units::Nm;

    #[test]
    fn pnp_header_names_the_columns() {
        let csv = pnp_csv(&demo_pcb(), None);
        assert_eq!(
            csv.lines().next(),
            Some("Designator,Comment,Footprint,Layer,Center-X(mm),Center-Y(mm),Rotation")
        );
    }

    #[test]
    fn pnp_rows_for_u1_and_r1_are_exact() {
        // Y is measured up from the bottom edge: 64 - 24 = 40 and 64 - 30 = 34.
        let csv = pnp_csv(&demo_pcb(), None);
        let lines: Vec<&str> = csv.lines().collect();
        assert!(lines.contains(&"\"U1\",\"TIMER\",\"DIP-8\",TopLayer,40.000,40.000,0"));
        assert!(lines.contains(&"\"R1\",\"10k\",\"RES-0603\",TopLayer,24.000,34.000,0"));
    }

    #[test]
    fn pnp_has_one_line_per_footprint_plus_header() {
        let pcb = demo_pcb();
        assert_eq!(pnp_csv(&pcb, None).lines().count(), pcb.footprints.len() + 1);
    }

    #[test]
    fn pnp_bottom_side_and_quarter_turn_rotation() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R9".into(),
            comment: "1k".into(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            rot_deg: 270.0,
            bottom: true,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        // Default board is 60 mm high, so y = 10 mm becomes 50 mm.
        assert_eq!(
            pnp_csv(&pcb, None).lines().nth(1),
            Some("\"R9\",\"1k\",\"RES-0603\",BottomLayer,10.000,50.000,270")
        );
    }

    #[test]
    fn pnp_rotation_column_shows_any_angle() {
        let mut pcb = demo_pcb();
        for f in pcb.footprints.iter_mut().filter(|f| f.designator == "R1") {
            f.rot_deg = 45.0;
        }
        let csv = pnp_csv(&pcb, None);
        assert!(csv.lines().any(|l| l.starts_with("\"R1\"") && l.ends_with(",45")), "{csv}");
        assert!(csv.lines().any(|l| l.starts_with("\"U1\"") && l.ends_with(",0")), "{csv}");
    }

    #[test]
    fn board_info_size_line_on_demo_board() {
        assert_eq!(board_info(&demo_pcb())[0], "Board size: 80.00 x 64.00 mm, area 5120.0 sq mm");
    }

    #[test]
    fn board_info_counts_on_demo_board() {
        let info = board_info(&demo_pcb());
        assert_eq!(info[1], "Components: 13 (13 top, 0 bottom)");
        assert_eq!(info[2], "Pads: 32, vias: 1");
        assert_eq!(info[4], "Smallest allowed track width: 0.20 mm");
    }
}
