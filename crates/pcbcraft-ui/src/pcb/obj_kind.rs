//! The kinds of board objects, shared by the Selection Filter chips of the Board Properties and the
//! View Configuration > Object Visibility rows. Both read `BoardKind::of`, which is the filter's own
//! mapping (`props_board::filter_slot`), so the two lists can never diverge.
//!
//! A kind that is hidden is not drawn in the 2D view and cannot be picked (click, band, Select All,
//! Find Similar); the design rule check, the netlist and the outputs ignore visibility.

use super::{PcbSel, PcbState};

/// Number of object kinds (the chips of the selection filter and the visibility rows).
pub const KINDS: usize = 13;

/// One kind of board object, in the order of `props_board::FILTERS` (the index is the slot in the
/// filter and visibility arrays).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoardKind {
    Components,
    Bodies,
    Keepouts,
    Tracks,
    Arcs,
    Pads,
    Vias,
    Regions,
    Polygons,
    Fills,
    Texts,
    Rooms,
    Other,
}

impl BoardKind {
    /// Every kind, in slot order.
    pub const ALL: [BoardKind; KINDS] = [
        BoardKind::Components,
        BoardKind::Bodies,
        BoardKind::Keepouts,
        BoardKind::Tracks,
        BoardKind::Arcs,
        BoardKind::Pads,
        BoardKind::Vias,
        BoardKind::Regions,
        BoardKind::Polygons,
        BoardKind::Fills,
        BoardKind::Texts,
        BoardKind::Rooms,
        BoardKind::Other,
    ];

    /// The slot of the kind in the filter and visibility arrays.
    pub const fn idx(self) -> usize {
        self as usize
    }

    /// The name shown on the chip and in the visibility row.
    pub fn name(self) -> &'static str {
        super::props_board::FILTERS[self.idx()]
    }

    /// The kind of a selectable object: the selection filter's mapping, used for visibility too.
    pub fn of(sel: PcbSel) -> BoardKind {
        Self::ALL[super::props_board::filter_slot(sel)]
    }
}

/// The kinds the Select tool may pick: on in the selection filter and visible.
pub fn pick_mask(filter: &[bool; KINDS], vis: &[bool; KINDS]) -> [bool; KINDS] {
    std::array::from_fn(|i| filter[i] && vis[i])
}

impl PcbState {
    /// Whether the objects of kind `k` are drawn (View Configuration > Object Visibility).
    pub fn kind_shown(&self, k: BoardKind) -> bool {
        self.obj_vis[k.idx()]
    }

    /// The selection filter with the hidden kinds switched off: what the pick functions take.
    pub fn pick_filter(&self) -> [bool; KINDS] {
        pick_mask(&self.sel_filter, &self.obj_vis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::pcb::{ref_pick, selection};
    use crate::units::{Nm, Pt};
    use eframe::egui::{pos2, vec2, Context, LayerId, RawInput, Rect};

    #[test]
    fn every_filter_chip_has_a_visibility_row_of_the_same_name() {
        assert_eq!(super::super::props_board::FILTERS.len(), KINDS);
        let rows = super::super::panels::visibility_rows();
        assert_eq!(rows.len(), KINDS);
        for (k, name) in BoardKind::ALL.iter().zip(super::super::props_board::FILTERS) {
            assert_eq!(k.name(), name);
            assert!(rows.contains(k), "{name} has a visibility row");
        }
    }

    #[test]
    fn the_kind_of_an_object_is_its_filter_slot() {
        for s in [
            PcbSel::Fp(0),
            PcbSel::Track(1),
            PcbSel::TrackSeg(1, 0),
            PcbSel::Via(0),
            PcbSel::Text(0),
            PcbSel::Arc(0),
            PcbSel::Fill(0),
            PcbSel::Region(0),
            PcbSel::Pour(0),
            PcbSel::Room(0),
            PcbSel::KeepOut(0),
            PcbSel::Line(0),
        ] {
            assert_eq!(BoardKind::of(s).idx(), super::super::props_board::filter_slot(s));
        }
        assert_eq!(BoardKind::of(PcbSel::Track(3)), BoardKind::Tracks);
        assert_eq!(BoardKind::of(PcbSel::Pour(0)), BoardKind::Polygons);
    }

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn tracks_only() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.footprints.clear();
        pcb.tracks = (0..3)
            .map(|k| Track {
                locked: false,
                layer: Layer::Top,
                width: Nm::from_mm(0.3),
                points: vec![mm(10.0, 10.0 + k as f64 * 5.0), mm(40.0, 10.0 + k as f64 * 5.0)],
                net: NetId(0),
            })
            .collect();
        pcb
    }

    /// The number of shapes `draw_2d` paints for the board.
    fn painted(pcb: &Pcb, st: &PcbState) -> usize {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            ..RawInput::default()
        };
        let mut n = 0;
        let _ = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            let pv = super::super::PView {
                v: crate::sheet::View {
                    origin: pos2(0.0, 0.0),
                    zoom: 8.0,
                },
                flip: false,
                bw: 0.0,
            };
            super::super::draw2d::draw_2d(&painter, &pv, pcb, st, painter.clip_rect());
            n = ctx.graphics(|g| g.get(LayerId::background()).map_or(0, |l| l.all_entries().count()));
        });
        n
    }

    #[test]
    fn hiding_tracks_removes_them_from_the_drawing_and_from_hits() {
        let pcb = tracks_only();
        let mut st = PcbState::new();
        st.show_grid = false;
        st.show_origin = false;
        st.show_ratsnest = false;
        let shown = painted(&pcb, &st);
        let on = |st: &PcbState| {
            let mut idx = crate::board::spatial::HitIndex::default();
            super::super::route::hit_filtered(&pcb, idx.get(&pcb, 1), pos2(25.0, 10.0), 0.5, false, false, &st.pick_filter())
        };
        assert_eq!(on(&st), PcbSel::TrackSeg(0, 0));
        st.obj_vis[BoardKind::Tracks.idx()] = false;
        let hidden = painted(&pcb, &st);
        let mut bare = pcb.clone();
        bare.tracks.clear();
        let without = painted(&bare, &st);
        assert!(shown > without, "the tracks are painted when shown ({shown} > {without})");
        assert_eq!(hidden, without, "hidden tracks paint nothing: the board draws as if it had none");
        assert_eq!(on(&st), PcbSel::None, "a hidden track is not hit");
        // Band selection and Select All leave hidden kinds out too.
        let all = super::super::props_board::keep_on(&st.pick_filter(), super::super::selection::all_objects(&pcb));
        assert!(all.iter().all(|s| BoardKind::of(*s) != BoardKind::Tracks));
        // The selection filter itself is unchanged: the chip stays on.
        assert!(st.sel_filter[BoardKind::Tracks.idx()]);
    }

    // ---- Space rotates each kind: a selected object of every kind turns a quarter turn
    // counter-clockwise about the reference point. The turn is Space itself (`ref_pick::space`) and the pick
    // of the origin (snapping off), so each test runs the path the keys run. Stored angles run clockwise on
    // the unflipped board, so a point (x, y) about the origin goes to (y, -x) and an angle takes -90 degrees.

    /// Selects `sel`, presses Space and picks the origin: the object is turned about (0, 0).
    fn space_about_origin(pcb: &mut Pcb, sel: PcbSel) {
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: false,
            guides: false,
        };
        let mut st = PcbState::new();
        selection::select_list(&mut st, vec![sel]);
        assert!(!ref_pick::space(pcb, &mut st), "Space starts the pick; the board waits for it");
        assert!(st.ref_pick.is_some(), "Space with a selection starts the Rotate pick");
        assert!(ref_pick::click(pcb, &mut st, pos2(0.0, 0.0), 1.0), "the pick turns the object");
        assert!(st.ref_pick.is_none());
        assert_eq!(st.undo.len(), 1, "one undo step");
    }

    fn at(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn space_rotates_a_component_about_the_reference_point() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: at(10.0, 0.0),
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
        });
        space_about_origin(&mut pcb, PcbSel::Fp(0));
        assert_eq!(pcb.footprints[0].pos, at(0.0, -10.0));
        assert_eq!(pcb.footprints[0].rot_deg, 270.0);
    }

    #[test]
    fn space_rotates_a_body_with_its_component() {
        // A 3D body belongs to its footprint's definition: there is no selection of its own, so the body turns
        // with the component that carries it (the footprint's position and angle are the body's).
        let mut pcb = Pcb::default();
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: at(0.0, 10.0),
            rot_deg: 90.0,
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
        });
        assert_eq!(BoardKind::of(PcbSel::Fp(0)), BoardKind::Components);
        space_about_origin(&mut pcb, PcbSel::Fp(0));
        assert_eq!(pcb.footprints[0].pos, at(10.0, 0.0));
        assert_eq!(pcb.footprints[0].rot_deg, 0.0);
    }

    #[test]
    fn space_rotates_a_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![at(10.0, 0.0), at(20.0, 0.0)],
            net: NetId::NONE,
        });
        space_about_origin(&mut pcb, PcbSel::Track(0));
        assert_eq!(pcb.tracks[0].points, vec![at(0.0, -10.0), at(0.0, -20.0)]);
    }

    #[test]
    fn space_rotates_an_arc_and_its_sweep() {
        let mut pcb = Pcb::default();
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            center: at(10.0, 0.0),
            radius: Nm::from_mm(1.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.2),
        });
        space_about_origin(&mut pcb, PcbSel::Arc(0));
        assert_eq!(pcb.arcs[0].center, at(0.0, -10.0));
        assert_eq!((pcb.arcs[0].start_deg, pcb.arcs[0].end_deg), (270.0, 0.0));
    }

    #[test]
    fn space_rotates_a_pad_through_its_footprint() {
        // A selected pad stands for its component (`selection::component_of`), so Space turns the component.
        let mut pcb = Pcb::default();
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: at(10.0, 0.0),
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
        });
        pcb.ensure_def("RES-0603");
        assert_eq!(BoardKind::of(PcbSel::Pad(0, 0)), BoardKind::Pads);
        assert_eq!(selection::component_of(PcbSel::Pad(0, 0)), PcbSel::Fp(0));
        space_about_origin(&mut pcb, PcbSel::Pad(0, 0));
        assert_eq!(pcb.footprints[0].pos, at(0.0, -10.0));
    }

    #[test]
    fn space_rotates_a_via() {
        let mut pcb = Pcb::default();
        pcb.vias.push(Via {
            pos: at(10.0, 0.0),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        });
        space_about_origin(&mut pcb, PcbSel::Via(0));
        assert_eq!(pcb.vias[0].pos, at(0.0, -10.0));
    }

    #[test]
    fn space_rotates_a_region() {
        let mut pcb = Pcb::default();
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![at(10.0, 0.0), at(20.0, 0.0), at(20.0, 5.0)],
            cutouts: vec![],
            generated: None,
        });
        space_about_origin(&mut pcb, PcbSel::Region(0));
        assert_eq!(pcb.regions[0].outline, vec![at(0.0, -10.0), at(0.0, -20.0), at(5.0, -20.0)]);
    }

    #[test]
    fn space_rotates_a_pour() {
        let mut pcb = Pcb::default();
        pcb.pours.push(Pour {
            locked: false,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![at(10.0, 0.0), at(20.0, 0.0), at(20.0, 5.0)],
            priority: 0,
            remove_islands: true,
            min_area_mm2: 0.0,
            remove_dead: true,
            filled: vec![],
            fill_mode: Default::default(),
            pad_connect: Default::default(),
        });
        space_about_origin(&mut pcb, PcbSel::Pour(0));
        assert_eq!(pcb.pours[0].outline[0], at(0.0, -10.0));
        assert_eq!(pcb.pours[0].outline[1], at(0.0, -20.0));
    }

    #[test]
    fn space_rotates_a_fill_about_its_centre() {
        let mut pcb = Pcb::default();
        pcb.fills.push(Fill {
            layer: Layer::Top,
            net: NetId::NONE,
            min: at(9.0, -1.0),
            max: at(11.0, 1.0),
            rot_deg: 0.0,
            locked: false,
        });
        space_about_origin(&mut pcb, PcbSel::Fill(0));
        // The box keeps its size and its centre (10, 0) turns to (0, -10); the box turns with it.
        assert_eq!(pcb.fills[0].min, at(-1.0, -11.0));
        assert_eq!(pcb.fills[0].max, at(1.0, -9.0));
        assert_eq!(pcb.fills[0].rot_deg, 270.0);
    }

    #[test]
    fn space_rotates_a_keepout() {
        let mut pcb = Pcb::default();
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: vec![at(10.0, 0.0), at(20.0, 0.0), at(20.0, 5.0)],
            rules: KeepOutRules::default(),
        });
        space_about_origin(&mut pcb, PcbSel::KeepOut(0));
        assert_eq!(pcb.keepouts[0].outline[0], at(0.0, -10.0));
    }

    #[test]
    fn space_rotates_a_text_and_its_angle() {
        let mut pcb = Pcb::default();
        pcb.texts.push(PcbText {
            locked: false,
            layer: Layer::TopOverlay,
            pos: at(10.0, 0.0),
            text: "R1".into(),
            height: Nm::from_mm(1.5),
            style: None,
            rot_deg: 0.0,
        });
        space_about_origin(&mut pcb, PcbSel::Text(0));
        assert_eq!(pcb.texts[0].pos, at(0.0, -10.0));
        assert_eq!(pcb.texts[0].rot_deg, 270.0);
    }

    #[test]
    fn space_rotates_a_note() {
        let mut pcb = Pcb::default();
        pcb.notes.push(BoardNote {
            locked: false,
            min: at(10.0, 0.0),
            max: at(14.0, 2.0),
            text: "Note".into(),
            style: None,
        });
        space_about_origin(&mut pcb, PcbSel::Note(0));
        let n = &pcb.notes[0];
        // The note keeps its size and stays upright (its text reads the same way); its centre (12, 1) turns to (1, -12).
        assert_eq!((n.min, n.max), (at(-1.0, -13.0), at(3.0, -11.0)));
    }

    #[test]
    fn space_rotates_a_room_and_its_outline() {
        let mut pcb = Pcb::default();
        pcb.rooms.push(Room {
            locked: false,
            name: "R".into(),
            bottom: false,
            outline: vec![at(10.0, 0.0), at(20.0, 0.0), at(20.0, 5.0)],
            components: vec![],
            sheet: String::new(),
        });
        space_about_origin(&mut pcb, PcbSel::Room(0));
        assert_eq!(pcb.rooms[0].outline[0], at(0.0, -10.0));
    }

    #[test]
    fn space_rotates_the_other_kinds_line_dimension_hole_and_graphic() {
        let mut pcb = Pcb::default();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: at(10.0, 0.0),
            b: at(20.0, 0.0),
            width: Nm::from_mm(0.1),
        });
        pcb.dimensions.push(Dimension {
            locked: false,
            layer: Layer::TopOverlay,
            a: at(10.0, 0.0),
            b: at(20.0, 0.0),
            offset: Nm::from_mm(1.0),
            text_height: Nm::from_mm(1.0),
            line_width: Nm::from_mm(0.1),
            text: None,
            units: Default::default(),
            precision: 2,
        });
        pcb.holes.push(BoardHole {
            pos: at(10.0, 0.0),
            diameter: Nm::from_mm(3.2),
            shape: HoleShape::Slot {
                length: Nm::from_mm(8.0),
                rot_deg: 0.0,
            },
            fab: Default::default(),
            net: NetId::NONE,
            locked: false,
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::Mechanical(1),
            width: Nm::from_mm(0.1),
            shape: BoardShapeKind::Circle {
                c: at(10.0, 0.0),
                r: Nm::from_mm(1.0),
                filled: false,
            },
        });
        for sel in [PcbSel::Line(0), PcbSel::Dimension(0), PcbSel::Hole(0), PcbSel::Graphic(0)] {
            assert_eq!(BoardKind::of(sel), BoardKind::Other);
        }
        space_about_origin(&mut pcb, PcbSel::Line(0));
        assert_eq!((pcb.lines[0].a, pcb.lines[0].b), (at(0.0, -10.0), at(0.0, -20.0)));
        space_about_origin(&mut pcb, PcbSel::Dimension(0));
        assert_eq!((pcb.dimensions[0].a, pcb.dimensions[0].b), (at(0.0, -10.0), at(0.0, -20.0)));
        space_about_origin(&mut pcb, PcbSel::Hole(0));
        assert_eq!(pcb.holes[0].pos, at(0.0, -10.0));
        assert!(
            matches!(pcb.holes[0].shape, HoleShape::Slot { rot_deg, .. } if rot_deg == 270.0),
            "a slot turns with its hole"
        );
        space_about_origin(&mut pcb, PcbSel::Graphic(0));
        assert!(matches!(pcb.graphics[0].shape, BoardShapeKind::Circle { c, .. } if c == at(0.0, -10.0)));
    }
}
