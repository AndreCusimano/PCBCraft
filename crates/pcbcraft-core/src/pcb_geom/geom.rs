//! Footprint and board geometry: pads, bounding boxes and selection extents, read from the
//! footprint definitions (`Pcb::fp_defs`).

use crate::model::*;
use crate::sheet_geom::{p2, quarter_turns, rot_deg_v};
use crate::units::{pt_mm, Pt};
use emath::{pos2, vec2, Pos2, Rect, Vec2};

// ---------------------------------------------------------------- footprints

/// A point of a definition (footprint millimetres, before rotation).
pub fn vec_mm(p: Pt) -> Vec2 {
    vec2(p[0].mm(), p[1].mm())
}

pub fn fx(fp: &Footprint, v: Vec2) -> Pos2 {
    let v = if fp.bottom { vec2(-v.x, v.y) } else { v };
    p2(pt_mm(fp.pos)) + rot_deg_v(v, fp.rot_deg)
}

/// Courtyard of a definition, in footprint millimetres (before rotation).
pub fn courtyard(def: &FootprintDef) -> Rect {
    let [a, b] = def.courtyard;
    Rect::from_min_max(pos2(a[0].mm(), a[1].mm()), pos2(b[0].mm(), b[1].mm()))
}

/// Pad centres of a placed component, in board millimetres.
pub fn pads_world(pcb: &Pcb, fp: &Footprint) -> Vec<Pos2> {
    pcb.def_of(fp)
        .map(|d| d.pads.iter().map(|p| fx(fp, vec_mm(p.pos))).collect())
        .unwrap_or_default()
}

/// Bounding box of a placed footprint with its courtyard, turned and mirrored like the part.
pub fn fp_bbox_with(fp: &Footprint, def: &FootprintDef) -> Rect {
    let b = courtyard(def);
    Rect::from_points(&[b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].map(|q| fx(fp, q.to_vec2())))
}

pub fn fp_bbox(pcb: &Pcb, fp: &Footprint) -> Rect {
    match pcb.def_of(fp) {
        Some(def) => fp_bbox_with(fp, def),
        None => Rect::from_min_size(p2(pt_mm(fp.pos)), Vec2::ZERO),
    }
}

/// Pad size as drawn on an axis-aligned pad: width and height swap on a quarter turn. Other
/// angles are drawn as a rotated rectangle instead (`draw2d::draw_pad`).
pub fn pad_size(fp: &Footprint, pad: &PadDef) -> Vec2 {
    let s = vec_mm(pad.size);
    if quarter_turns(fp.rot_deg).is_some_and(|q| q % 2 == 1) {
        vec2(s.y, s.x)
    } else {
        s
    }
}

/// Box of a board string: its anchored box (centred on its point without a style).
pub fn text_rect(t: &PcbText) -> Rect {
    super::text_style::string_rect(t)
}

/// A board box (mm) as the flipped (bottom side) view sees it: mirrored around `Pcb::flip_axis`, the
/// line through the board's middle, so the board's own box stays where it is.
pub fn flip_rect(pcb: &Pcb, bb: Rect) -> Rect {
    let axis = pcb.flip_axis().mm();
    Rect::from_min_max(pos2(axis - bb.max.x, bb.min.y), pos2(axis - bb.min.x, bb.max.y))
}

pub fn pcb_bbox(pcb: &Pcb) -> Rect {
    if !pcb.has_board() {
        // No board shape yet: the footprints' box, or a default sheet when there are none (Fit Document).
        let mut bb: Option<Rect> = None;
        for f in &pcb.footprints {
            let b = fp_bbox(pcb, f);
            bb = Some(bb.map_or(b, |a| a.union(b)));
        }
        return bb.unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, vec2(100.0, 80.0)));
    }
    // A drawn outline need not start at the origin (a board cut from y = 20 mm up): its own bounds, so a fit centres
    // the board and not a box that also holds the empty strip between the origin and the board.
    match pcb.board_bounds() {
        Some((lo, hi)) => Rect::from_min_max(pos2(lo[0].mm(), lo[1].mm()), pos2(hi[0].mm(), hi[1].mm())),
        None => Rect::NOTHING,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    fn fp(name: &str, x: f64, y: f64, rot: u8) -> Footprint {
        fp_deg(name, x, y, rot as f32 * 90.0)
    }

    fn fp_deg(name: &str, x: f64, y: f64, rot_deg: f32) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: name.into(),
            designator: "X1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg,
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

    /// A board holding the built-in definitions, so the footprints below have their geometry.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        for d in builtin_footprints() {
            pcb.fp_defs.insert(d.name.clone(), d);
        }
        pcb
    }

    fn assert_near(p: Pos2, x: f32, y: f32) {
        assert!((p.x - x).abs() < 1e-4 && (p.y - y).abs() < 1e-4, "got ({}, {}), want ({x}, {y})", p.x, p.y);
    }

    #[test]
    fn the_board_box_is_the_outline_bounds_even_away_from_the_origin() {
        let mut pcb = Pcb::default();
        let mm = |x: f64, y: f64| [crate::units::Nm::from_mm(x), crate::units::Nm::from_mm(y)];
        pcb.outline = Some(vec![mm(0.0, 20.0), mm(60.0, 20.0), mm(60.0, 60.0), mm(0.0, 60.0)]);
        let bb = pcb_bbox(&pcb);
        assert_eq!((bb.min, bb.max), (pos2(0.0, 20.0), pos2(60.0, 60.0)));
    }

    #[test]
    fn the_flipped_view_mirrors_a_board_away_from_the_origin_in_place() {
        let mut pcb = Pcb::default();
        let mm = |x: f64, y: f64| [crate::units::Nm::from_mm(x), crate::units::Nm::from_mm(y)];
        pcb.set_outline(vec![mm(10.0, 20.0), mm(70.0, 20.0), mm(70.0, 60.0), mm(10.0, 60.0)]).unwrap();
        let bb = pcb_bbox(&pcb);
        // The board's own box is unchanged, so Fit centres the flipped board on the same place.
        assert_eq!(flip_rect(&pcb, bb), bb);
        // A part near the left edge shows near the right edge.
        let part = Rect::from_min_max(pos2(12.0, 30.0), pos2(14.0, 32.0));
        assert_eq!(flip_rect(&pcb, part), Rect::from_min_max(pos2(66.0, 30.0), pos2(68.0, 32.0)));
        // A rectangle from the origin mirrors around its width, as before.
        let rect = Pcb::default();
        let w = rect.board_w.mm();
        assert_eq!(flip_rect(&rect, part), Rect::from_min_max(pos2(w - 14.0, 30.0), pos2(w - 12.0, 32.0)));
    }

    #[test]
    fn resistor_pads_at_rotation_zero() {
        // RES-0603 pads sit at -0.8 and +0.8 mm on x.
        let pcb = board();
        let f = fp("RES-0603", 10.0, 20.0, 0);
        let pads = pads_world(&pcb, &f);
        assert_eq!(pads.len(), 2);
        assert_near(pads[0], 9.2, 20.0);
        assert_near(pads[1], 10.8, 20.0);
    }

    #[test]
    fn resistor_pads_at_quarter_turn() {
        // A 90 degree turn moves the pads from the x axis to the y axis.
        let pcb = board();
        let pads = pads_world(&pcb, &fp("RES-0603", 10.0, 20.0, 1));
        assert_near(pads[0], 10.0, 19.2);
        assert_near(pads[1], 10.0, 20.8);
    }

    #[test]
    fn resistor_pads_at_half_turn() {
        let pcb = board();
        let pads = pads_world(&pcb, &fp("RES-0603", 10.0, 20.0, 2));
        assert_near(pads[0], 10.8, 20.0);
        assert_near(pads[1], 9.2, 20.0);
    }

    #[test]
    fn bottom_side_mirrors_pads_across_the_footprint() {
        let pcb = board();
        let mut f = fp("RES-0603", 10.0, 20.0, 0);
        f.bottom = true;
        let pads = pads_world(&pcb, &f);
        assert_near(pads[0], 10.8, 20.0);
        assert_near(pads[1], 9.2, 20.0);
    }

    #[test]
    fn bbox_turns_with_the_footprint() {
        // RES-0603 courtyard is 3.2 x 1.9 mm; after a quarter turn it is 1.9 x 3.2 mm.
        let pcb = board();
        let b = fp_bbox(&pcb, &fp("RES-0603", 10.0, 20.0, 1));
        assert_near(b.min, 9.05, 18.4);
        assert_near(b.max, 10.95, 21.6);
    }

    #[test]
    fn bbox_contains_every_pad_for_every_kind_rotation_and_side() {
        let pcb = board();
        for name in FOOTPRINT_NAMES {
            for rot in 0..4 {
                for bottom in [false, true] {
                    let mut f = fp(name, 30.0, 25.0, rot);
                    f.bottom = bottom;
                    let b = fp_bbox(&pcb, &f);
                    for p in pads_world(&pcb, &f) {
                        assert!(b.contains(p), "{name} rot {rot} bottom {bottom}: pad {p:?} outside {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn pads_at_forty_five_degrees() {
        // The pads at -0.8 and +0.8 mm on x turn to (-0.8, 0) rotated by 45: (+-0.565685, +-0.565685).
        let pcb = board();
        let pads = pads_world(&pcb, &fp_deg("RES-0603", 10.0, 20.0, 45.0));
        assert_near(pads[0], 9.434_315, 19.434_315);
        assert_near(pads[1], 10.565_685, 20.565_685);
    }

    #[test]
    fn rot_deg_v_is_exact_on_quarter_turns_and_matches_them_elsewhere() {
        // 90 degrees maps +x to +y, the sense of `rot_v`.
        assert_eq!(rot_deg_v(vec2(1.0, 0.0), 90.0), vec2(0.0, 1.0));
        assert_eq!(rot_deg_v(vec2(1.0, 2.0), 270.0), vec2(2.0, -1.0));
        let v = rot_deg_v(vec2(1.0, 0.0), 45.0);
        assert!(
            (v.x - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && (v.y - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6,
            "{v:?}"
        );
    }

    #[test]
    fn bbox_at_forty_five_degrees_holds_the_rotated_courtyard_and_every_pad() {
        // Courtyard corners (+-1.6, +-0.95) turned by 45 reach (1.6 + 0.95) / sqrt 2 = 1.80312 mm.
        let pcb = board();
        let f = fp_deg("RES-0603", 10.0, 20.0, 45.0);
        let b = fp_bbox(&pcb, &f);
        assert_near(b.min, 8.196_88, 18.196_88);
        assert_near(b.max, 11.803_12, 21.803_12);
        for name in FOOTPRINT_NAMES {
            for deg in [45.0, 135.0] {
                for bottom in [false, true] {
                    let mut f = fp_deg(name, 30.0, 25.0, deg);
                    f.bottom = bottom;
                    let b = fp_bbox(&pcb, &f);
                    for p in pads_world(&pcb, &f) {
                        assert!(b.contains(p), "{name} at {deg} bottom {bottom}: pad {p:?} outside {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn unknown_definition_has_a_point_box_and_no_pads() {
        let pcb = Pcb::default();
        let f = fp("NOPE", 5.0, 5.0, 0);
        assert!(pads_world(&pcb, &f).is_empty());
        assert_eq!(fp_bbox(&pcb, &f).size(), Vec2::ZERO);
    }
}

/// The layer a footprint graphic lies on, seen on the board: a footprint on the bottom side mirrors its top and
/// bottom layers (as the Gerber writer does).
pub fn side_layer(fp: &Footprint, l: Layer) -> Layer {
    if fp.bottom {
        l.flipped()
    } else {
        l
    }
}
