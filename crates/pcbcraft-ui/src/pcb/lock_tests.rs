//! The Lock of every board object kind (arcs, regions, lines, keep-outs, dimensions, rooms, strings, pours, pour
//! cutouts, notes and graphic shapes, next to tracks, vias, holes, fills and components): the saved flag, the edits
//! a locked object resists (the shared `selection` paths), the canvas drag driven with egui pointer events, and the
//! Lock row of the Properties panels.
use super::selection::{self, delete_objects, is_locked, lock_flag, lock_flag_mut, locked_labels, mirror_all, rotate_all, translate_all};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::ui_kit::{prop_labels, test_drive, toggle_rects};
use crate::units::{Nm, Pt};
use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Pos2, Ui};

fn pt(x: f32, y: f32) -> Pt {
    [Nm::from_mm_f32(x), Nm::from_mm_f32(y)]
}

fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Pt> {
    vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)]
}

/// A board with one object of every kind that gained a lock, apart from each other, and a track. The canvas tests
/// draw it at 10 px per mm in an 800 x 600 window (the objects they drag are inside it).
fn board() -> Pcb {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(100.0),
        board_h: Nm::from_mm(60.0),
        ..Pcb::default()
    };
    pcb.grid = Nm::from_mm(1.0);
    pcb.arcs.push(BoardArc {
        locked: false,
        layer: Layer::Top,
        net: NetId::NONE,
        center: pt(10.0, 10.0),
        radius: Nm::from_mm(3.0),
        start_deg: 0.0,
        end_deg: 180.0,
        width: Nm::from_mm(0.3),
    });
    pcb.regions.push(Region {
        locked: false,
        layer: Layer::Top,
        net: NetId::NONE,
        outline: square(20.0, 5.0, 26.0, 11.0),
        cutouts: vec![],
        generated: None,
    });
    pcb.lines.push(BoardLine {
        locked: false,
        layer: Layer::Mechanical(1),
        a: pt(30.0, 5.0),
        b: pt(38.0, 5.0),
        width: Nm::from_mm(0.2),
    });
    pcb.tracks.push(Track {
        locked: false,
        layer: Layer::Top,
        width: Nm::from_mm(0.3),
        points: vec![pt(42.0, 5.0), pt(50.0, 5.0)],
        net: NetId::NONE,
    });
    pcb.keepouts.push(KeepOut {
        locked: false,
        layer: None,
        outline: square(55.0, 5.0, 60.0, 10.0),
        rules: KeepOutRules::default(),
    });
    pcb.dimensions.push(Dimension {
        locked: false,
        layer: Layer::Mechanical(1),
        a: pt(5.0, 30.0),
        b: pt(15.0, 30.0),
        offset: Nm::from_mm(2.0),
        text_height: Nm::from_mm(1.0),
        line_width: Nm::from_mm(0.1),
        text: None,
        units: DimUnits::Mm,
        precision: 2,
    });
    pcb.rooms.push(Room {
        locked: false,
        name: "RoomA".into(),
        bottom: false,
        outline: square(20.0, 25.0, 30.0, 35.0),
        components: vec![],
        sheet: String::new(),
    });
    pcb.texts.push(PcbText {
        locked: false,
        layer: Layer::TopOverlay,
        pos: pt(40.0, 30.0),
        text: "TXT".into(),
        height: Nm::from_mm(1.5),
        style: None,
        rot_deg: 0.0,
    });
    pcb.pours.push(Pour {
        locked: false,
        name: "P1".into(),
        layer: Layer::Bottom,
        net: NetId::NONE,
        outline: square(60.0, 25.0, 70.0, 35.0),
        priority: 0,
        remove_islands: false,
        min_area_mm2: 0.0,
        remove_dead: false,
        filled: vec![],
        fill_mode: PourFill::Solid,
        pad_connect: PadConnect::Rule,
    });
    pcb.pour_cutouts.push(PourCutout {
        locked: false,
        layer: Layer::Bottom,
        points: square(62.0, 27.0, 64.0, 29.0),
    });
    pcb.notes.push(BoardNote {
        locked: false,
        min: pt(75.0, 5.0),
        max: pt(85.0, 10.0),
        text: "note".into(),
        style: None,
    });
    pcb.graphics.push(BoardGraphic {
        locked: false,
        layer: Layer::Mechanical(1),
        width: Nm::from_mm(0.2),
        shape: BoardShapeKind::Circle {
            c: pt(80.0, 30.0),
            r: Nm::from_mm(2.0),
            filled: false,
        },
    });
    pcb
}

/// One selection of every kind of `board` that gained a lock.
const NEW_KINDS: [PcbSel; 11] = [
    PcbSel::Arc(0),
    PcbSel::Region(0),
    PcbSel::Line(0),
    PcbSel::KeepOut(0),
    PcbSel::Dimension(0),
    PcbSel::Room(0),
    PcbSel::Text(0),
    PcbSel::Pour(0),
    PcbSel::PourCutout(0),
    PcbSel::Note(0),
    PcbSel::Graphic(0),
];

fn lock_all(pcb: &mut Pcb, on: bool) {
    for s in NEW_KINDS {
        *lock_flag_mut(pcb, s).expect("every kind has a lock") = on;
    }
}

/// The board without its computed pour copper (a refill may change it while nothing moves).
fn shape_of(pcb: &Pcb) -> serde_json::Value {
    let mut p = pcb.clone();
    p.pours.iter_mut().for_each(|q| q.filled.clear());
    serde_json::to_value(&p).unwrap()
}

#[test]
fn every_board_kind_has_a_lock_flag_and_a_pad_or_designator_follows_its_component() {
    let mut pcb = board();
    for s in NEW_KINDS {
        assert_eq!(lock_flag(&pcb, s), Some(false), "{s:?}");
        assert!(!is_locked(&pcb, s));
    }
    lock_all(&mut pcb, true);
    for s in NEW_KINDS {
        assert_eq!(lock_flag(&pcb, s), Some(true), "{s:?}");
        assert!(is_locked(&pcb, s), "{s:?}");
    }
    assert_eq!(lock_flag(&pcb, PcbSel::Arc(5)), None, "a missing object has no lock");
    assert_eq!(lock_flag(&pcb, PcbSel::FpDesignator(0)), None);
    assert_eq!(lock_flag(&pcb, PcbSel::Pad(0, 0)), None);
    assert_eq!(
        locked_labels(&pcb, &NEW_KINDS),
        [
            "Arc",
            "Region",
            "Line",
            "Keep-Out",
            "Dimension",
            "Room RoomA",
            "String",
            "Polygon",
            "Cutout",
            "Note",
            "Shape"
        ]
    );
}

#[test]
fn a_locked_object_of_every_kind_resists_moves_turns_mirrors_and_deletes_like_a_locked_track() {
    let mut pcb = board();
    lock_all(&mut pcb, true);
    pcb.tracks[0].locked = true;
    let before = shape_of(&pcb);
    let mut all: Vec<PcbSel> = NEW_KINDS.to_vec();
    all.push(PcbSel::Track(0));
    for s in &all {
        translate_all(&mut pcb, &[*s], pt(2.0, 3.0));
        assert_eq!(shape_of(&pcb), before, "{s:?} moved");
        rotate_all(&mut pcb, &[*s], pt(0.0, 0.0), 90.0);
        assert_eq!(shape_of(&pcb), before, "{s:?} turned");
        mirror_all(&mut pcb, &[*s], pt(0.0, 0.0), MirrorAxis::X);
        assert_eq!(shape_of(&pcb), before, "{s:?} mirrored");
    }
    assert_eq!(delete_objects(&mut pcb, &all), 0, "nothing locked is deleted");
    assert_eq!(shape_of(&pcb), before, "every locked object is where it was");
    // Unlocked, the same edits go through.
    lock_all(&mut pcb, false);
    pcb.tracks[0].locked = false;
    for s in &all {
        let was = shape_of(&pcb);
        translate_all(&mut pcb, &[*s], pt(2.0, 3.0));
        assert_ne!(shape_of(&pcb), was, "{s:?} did not move once unlocked");
    }
}

#[test]
fn a_locked_outline_shows_no_vertex_handles() {
    let mut pcb = board();
    let at = pos2(20.0, 5.0);
    assert_eq!(super::poly_edit::handle_at(&pcb, PcbSel::Region(0), at, 0.5), Some(0));
    pcb.regions[0].locked = true;
    assert_eq!(
        super::poly_edit::handle_at(&pcb, PcbSel::Region(0), at, 0.5),
        None,
        "a locked region keeps its corners"
    );
    pcb.rooms[0].locked = true;
    assert_eq!(
        super::room_move::handle_at(&pcb, PcbSel::Room(0), pos2(20.0, 25.0), 0.5),
        None,
        "a locked room is not resized"
    );
}

#[test]
fn a_pasted_locked_copy_lands_at_the_paste_point_and_stays_locked() {
    let mut pcb = board();
    lock_all(&mut pcb, true);
    let items = selection::copy_objects(&pcb, &[PcbSel::Arc(0), PcbSel::Line(0)]);
    let added = selection::place_items(&mut pcb, &items, pt(0.0, 20.0));
    assert_eq!(added, [PcbSel::Arc(1), PcbSel::Line(1)]);
    assert_eq!(pcb.arcs[1].center, pt(10.0, 30.0), "the copy moved");
    assert_eq!(pcb.lines[1].a, pt(30.0, 25.0));
    assert!(pcb.arcs[1].locked && pcb.lines[1].locked, "and kept its lock");
}

#[test]
fn the_lock_is_saved_only_when_set_and_older_files_read_unlocked() {
    let mut pcb = board();
    let plain = serde_json::to_string(&pcb).unwrap();
    assert!(!plain.contains("\"locked\""), "an unlocked object writes no flag");
    lock_all(&mut pcb, true);
    let v = serde_json::to_value(&pcb).unwrap();
    for key in [
        "arcs",
        "regions",
        "lines",
        "keepouts",
        "dimensions",
        "rooms",
        "texts",
        "pours",
        "pour_cutouts",
        "notes",
        "graphics",
    ] {
        assert_eq!(v[key][0]["locked"], serde_json::Value::Bool(true), "{key}");
    }
    let back: Pcb = serde_json::from_value(v).unwrap();
    for s in NEW_KINDS {
        assert_eq!(lock_flag(&back, s), Some(true), "{s:?} round trip");
    }
    let old: Pcb = serde_json::from_str(&plain).unwrap();
    assert!(NEW_KINDS.iter().all(|s| lock_flag(&old, *s) == Some(false)));
    // The saves of the older builds load with every object unlocked.
    for json in [
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../pcbcraft-core/tests/fixtures/workspace_v0.json")),
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../pcbcraft-core/tests/fixtures/workspace_v1.json")),
    ] {
        let ws = workspace_from_json(json).expect("old save loads");
        let mut boards = 0;
        for d in ws.projects.iter().flat_map(|p| p.docs.iter()) {
            if let DocKind::Pcb(b) = &d.kind {
                boards += 1;
                let flags = b
                    .arcs
                    .iter()
                    .map(|x| x.locked)
                    .chain(b.texts.iter().map(|x| x.locked))
                    .chain(b.lines.iter().map(|x| x.locked))
                    .chain(b.regions.iter().map(|x| x.locked));
                assert!(flags.into_iter().all(|l| !l));
            }
        }
        assert!(boards > 0);
    }
}

// ---------------------------------------------------------------- canvas (egui pointer events)

fn canvas_state() -> PcbState {
    let mut st = PcbState::new();
    st.zoom = 10.0;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None;
    st
}

/// Screen point of a board point in mm.
fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * 10.0, y * 10.0)
}

fn press(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn frame(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, events: Vec<Event>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            super::pcb_ui(ui, pcb, st);
        });
    });
}

/// A primary press at `from`, the pointer moved to `to` in steps, then released there.
fn drag(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, from: Pos2, to: Pos2) {
    frame(ctx, pcb, st, vec![Event::PointerMoved(from)]);
    frame(ctx, pcb, st, vec![press(from, true)]);
    for i in 1..=4 {
        frame(ctx, pcb, st, vec![Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
    }
    frame(ctx, pcb, st, vec![press(to, false)]);
}

/// Drags each of the arc, the region, the line and the track by (0, 4) mm on the canvas: locked, nothing moves and
/// the status line names it; free, it moves.
#[test]
fn a_locked_arc_region_or_line_resists_a_drag_like_a_locked_track() {
    // (selection, where to grab it, its label in the status line)
    let cases = [
        (PcbSel::Arc(0), (13.0, 10.0), "Arc"),
        (PcbSel::Region(0), (23.0, 8.0), "Region"),
        (PcbSel::Line(0), (34.0, 5.0), "Line"),
        (PcbSel::Track(0), (46.0, 5.0), "Track"),
    ];
    for (sel, (x, y), label) in cases {
        for locked in [true, false] {
            let mut pcb = board();
            match sel {
                PcbSel::Track(_) => pcb.tracks[0].locked = locked,
                s => *lock_flag_mut(&mut pcb, s).unwrap() = locked,
            }
            let before = shape_of(&pcb);
            let mut st = canvas_state();
            let ctx = egui::Context::default();
            frame(&ctx, &mut pcb, &mut st, vec![]);
            drag(&ctx, &mut pcb, &mut st, scr(x, y), scr(x, y + 4.0));
            assert_eq!(st.sel.track_of().map(PcbSel::Track).unwrap_or(st.sel), sel, "{label} is picked");
            if locked {
                assert_eq!(shape_of(&pcb), before, "a locked {label} stays");
                assert_eq!(st.notice.as_deref(), Some(format!("{label} is locked").as_str()));
            } else {
                assert_ne!(shape_of(&pcb), before, "a free {label} moves");
            }
        }
    }
}

// ---------------------------------------------------------------- Properties (egui)

/// The Properties panel of the selection (`panels::properties_ui`, the board's own entry).
fn single(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState) {
    let mut mm = true;
    let mut cols = std::collections::HashMap::new();
    super::panels::properties_ui(ui, pcb, st, &mut mm, &mut cols);
}

#[test]
fn the_single_panels_of_arc_region_line_and_the_others_show_lock_and_its_padlock_locks() {
    for sel in NEW_KINDS {
        let ctx = test_drive::ctx();
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = sel;
        let mut f = |ui: &mut Ui| single(ui, &mut pcb, &mut st);
        test_drive::run(&ctx, vec![], &mut f);
        let labels = prop_labels(&ctx);
        assert!(labels.iter().any(|l| l == "Lock"), "{sel:?}: {labels:?}");
        let lock = toggle_rects(&ctx, "lock")[0];
        test_drive::click(&ctx, lock.center(), &mut f);
        drop(f);
        assert_eq!(lock_flag(&pcb, sel), Some(true), "{sel:?} locked by its padlock");
    }
}

#[test]
fn the_lock_row_of_an_arc_and_a_line_comes_after_their_location() {
    for (sel, loc) in [
        (PcbSel::Arc(0), "Center (X/Y)"),
        (PcbSel::Line(0), "End (X/Y)"),
        (PcbSel::Dimension(0), "End (X/Y)"),
        (PcbSel::Note(0), "End (X/Y)"),
        (PcbSel::Text(0), "(X/Y)"),
    ] {
        let ctx = test_drive::ctx();
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = sel;
        test_drive::run(&ctx, vec![], &mut |ui: &mut Ui| single(ui, &mut pcb, &mut st));
        let labels = prop_labels(&ctx);
        let at = |l: &str| labels.iter().position(|x| x == l);
        assert_eq!(at("Lock"), at(loc).map(|k| k + 1), "{sel:?}: {labels:?}");
    }
}

#[test]
fn a_locked_arc_greys_its_fields_so_a_typed_radius_is_ignored() {
    let ctx = test_drive::ctx();
    let mut pcb = board();
    pcb.arcs[0].locked = true;
    let mut st = PcbState::new();
    st.sel = PcbSel::Arc(0);
    let mut f = |ui: &mut Ui| single(ui, &mut pcb, &mut st);
    test_drive::run(&ctx, vec![], &mut f);
    let cell = test_drive::row(&ctx, "Radius").expect("radius row");
    test_drive::type_into(&ctx, egui::pos2(cell.left() + 20.0, cell.center().y), "9", &mut f);
    drop(f);
    assert_eq!(pcb.arcs[0].radius, Nm::from_mm(3.0), "a locked arc keeps its radius");
}

/// Draws the Properties of several objects the way `panels::properties_ui` picks the form.
fn multi(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, sels: &[PcbSel]) {
    match super::props_multi::group_of(pcb, sels) {
        Some(g) => {
            super::props_multi::form(ui, pcb, st, sels, &g, true);
        }
        None => {
            super::props_multi::summary_ui(ui, pcb, st, sels, true);
        }
    }
}

#[test]
fn tracks_an_arc_and_a_via_show_one_lock_row_and_a_click_locks_them_all() {
    let ctx = test_drive::ctx();
    let mut pcb = board();
    pcb.tracks.push(Track {
        locked: true,
        layer: Layer::Top,
        width: Nm::from_mm(0.3),
        points: vec![pt(42.0, 15.0), pt(50.0, 15.0)],
        net: NetId::NONE,
    });
    pcb.vias.push(Via {
        pos: pt(52.0, 15.0),
        ..Via::default()
    });
    let mut st = PcbState::new();
    let sels = [PcbSel::Track(0), PcbSel::Track(1), PcbSel::Arc(0), PcbSel::Via(0)];
    let mut f = |ui: &mut Ui| multi(ui, &mut pcb, &mut st, &sels);
    test_drive::run(&ctx, vec![], &mut f);
    let labels = prop_labels(&ctx);
    assert_eq!(labels.iter().filter(|l| *l == "Lock").count(), 1, "{labels:?}");
    let lock = toggle_rects(&ctx, "lock")[0];
    test_drive::click(&ctx, lock.center(), &mut f);
    drop(f);
    assert!(
        pcb.tracks.iter().all(|t| t.locked) && pcb.arcs[0].locked && pcb.vias[0].locked,
        "the mixed padlock locks all four"
    );
}

#[test]
fn several_arcs_regions_lines_or_mixed_new_kinds_show_the_lock_row() {
    let mut pcb = board();
    pcb.arcs.push(BoardArc {
        locked: true,
        ..pcb.arcs[0].clone()
    });
    pcb.lines.push(pcb.lines[0].clone());
    pcb.regions.push(pcb.regions[0].clone());
    for sels in [
        vec![PcbSel::Arc(0), PcbSel::Arc(1)],
        vec![PcbSel::Line(0), PcbSel::Line(1), PcbSel::Graphic(0)],
        vec![PcbSel::Region(0), PcbSel::Region(1)],
        vec![PcbSel::KeepOut(0), PcbSel::Dimension(0), PcbSel::Text(0), PcbSel::Note(0), PcbSel::Room(0)],
    ] {
        let ctx = test_drive::ctx();
        let mut st = PcbState::new();
        let mut f = |ui: &mut Ui| multi(ui, &mut pcb, &mut st, &sels);
        test_drive::run(&ctx, vec![], &mut f);
        let labels = prop_labels(&ctx);
        assert!(labels.iter().any(|l| l == "Lock"), "{sels:?}: {labels:?}");
        let lock = toggle_rects(&ctx, "lock")[0];
        test_drive::click(&ctx, lock.center(), &mut f);
        drop(f);
        assert!(sels.iter().all(|s| lock_flag(&pcb, *s) == Some(true)), "{sels:?} all locked");
    }
}

/// The labels `labels` shows right after the Location rows: the row after the last of `location` ("Location",
/// or "Start (X/Y)" / "End (X/Y)" for tracks).
fn row_after(labels: &[String], location: &str) -> Option<String> {
    let at = labels.iter().rposition(|l| l == location)?;
    labels.get(at + 1).cloned()
}

#[test]
fn lock_follows_location_in_a_mixed_board_selection_and_in_several_fills() {
    let ctx = test_drive::ctx();
    let mut pcb = board();
    for k in 0..3 {
        let x = 10.0 + 10.0 * k as f32;
        pcb.fills.push(Fill {
            layer: Layer::Top,
            net: NetId::NONE,
            min: pt(x, 45.0),
            max: pt(x + 5.0, 50.0),
            rot_deg: 0.0,
            locked: k == 1,
        });
    }
    let mut st = PcbState::new();
    let cases: [(&str, Vec<PcbSel>); 3] = [
        ("mixed", vec![PcbSel::Track(0), PcbSel::Arc(0), PcbSel::Fill(0), PcbSel::Line(0)]),
        ("fills", vec![PcbSel::Fill(0), PcbSel::Fill(1), PcbSel::Fill(2)]),
        ("arcs and regions", vec![PcbSel::Arc(0), PcbSel::Region(0)]),
    ];
    for (what, sels) in cases {
        let mut f = |ui: &mut Ui| multi(ui, &mut pcb, &mut st, &sels);
        test_drive::run(&ctx, vec![], &mut f);
        let labels = prop_labels(&ctx);
        assert_eq!(row_after(&labels, "Location").as_deref(), Some("Lock"), "{what}: {labels:?}");
        assert_eq!(labels.iter().filter(|l| *l == "Lock").count(), 1, "{what}: {labels:?}");
    }
}

#[test]
fn lock_follows_start_and_end_in_several_tracks() {
    let ctx = test_drive::ctx();
    let mut pcb = board();
    pcb.tracks.push(Track {
        locked: true,
        layer: Layer::Top,
        width: Nm::from_mm(0.3),
        points: vec![pt(42.0, 15.0), pt(50.0, 15.0)],
        net: NetId::NONE,
    });
    let st = PcbState::new();
    let mut f = |ui: &mut Ui| {
        super::props_track::form(ui, &mut pcb, &st, &[0, 1], true);
    };
    test_drive::run(&ctx, vec![], &mut f);
    let labels = prop_labels(&ctx);
    assert_eq!(row_after(&labels, "End (X/Y)").as_deref(), Some("Lock"), "{labels:?}");
    assert!(labels.iter().position(|l| l == "Start (X/Y)") < labels.iter().position(|l| l == "End (X/Y)"));
}
