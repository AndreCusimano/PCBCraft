//! Rooms in the board UI: a room made by the Project Options tick is there after the next sync (edit counter
//! and repaint); on the board canvas a room is picked by its interior after every other object, dragged with
//! its members, and resized by its handles. The canvas tests drive `pcb_ui` with real egui pointer events.
use super::*;
use crate::model::{DocKind, Footprint, Layer, NetId, Pcb, Room, Track, Via};
use crate::pcb::{PcbSel, PcbState};
use crate::units::{Nm, Pt};
use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Pos2};

/// The headless app with the component sheet demo, its rooms taken away and "Create Room" ticked off, after
/// one live sync pass (which only links the footprints and sees the starting state).
fn app_without_rooms() -> WorkbenchApp {
    let mut ws = start_page::empty_workspace();
    demo_component_sheets(&mut ws);
    let pi = ws.projects.iter().position(|p| p.name == "CSheetDemo.PrjPcb").expect("demo project");
    ws.projects[pi].options.class_gen.sheet_mut("Temperature Sensor.SchDoc").rooms = false;
    for d in ws.projects[pi].docs.iter_mut() {
        if let DocKind::Pcb(b) = &mut d.kind {
            b.rooms.clear();
        }
    }
    let mut app = WorkbenchApp::new_headless();
    app.ws = ws;
    app.prefs.live_sync = true;
    app
}

fn board_doc_id(app: &WorkbenchApp) -> u64 {
    app.ws
        .projects
        .iter()
        .flat_map(|p| p.docs.iter())
        .find(|d| d.name == "CSheetDemo.PcbDoc")
        .expect("board")
        .id
}

fn board(app: &WorkbenchApp) -> &Pcb {
    match app
        .ws
        .projects
        .iter()
        .flat_map(|p| p.docs.iter())
        .find(|d| d.name == "CSheetDemo.PcbDoc")
        .map(|d| &d.kind)
    {
        Some(DocKind::Pcb(b)) => b,
        _ => panic!("no board"),
    }
}

/// Ticks "Create Room" for the sheet the way the Project Options dialog does (OK: apply the draft).
fn tick_create_room(app: &mut WorkbenchApp) {
    let pi = app.ws.projects.iter().position(|p| p.name == "CSheetDemo.PrjPcb").expect("demo project");
    let mut draft = app.ws.projects[pi].clone();
    draft.options.class_gen.sheet_mut("Temperature Sensor.SchDoc").rooms = true;
    super::project_options::apply_options(&mut app.ws.projects[pi], &draft);
}

#[test]
fn ticking_create_room_makes_the_rooms_on_the_next_sync() {
    let mut app = app_without_rooms();
    let ctx = egui::Context::default();
    app.live_sync_tick(&ctx); // seeds the change keys
    assert!(board(&app).rooms.is_empty());
    let id = board_doc_id(&app);
    let gen_before = app.states.get(&id).map_or(0, |s| s.pcb.edit_gen);

    tick_create_room(&mut app);
    app.live_sync_tick(&ctx);

    let names: Vec<&str> = board(&app).rooms.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Temperature Sensor_A", "Temperature Sensor_B"]);
    let gen_after = app.states.get(&id).map_or(0, |s| s.pcb.edit_gen);
    assert!(gen_after > gen_before, "the rooms bump the board edit counter ({gen_before} -> {gen_after})");
    assert!(ctx.has_requested_repaint(), "the canvas is drawn again with the new rooms");
}

// ---------------------------------------------------------------- canvas input

/// A board with one room (5..25 mm square) holding U1 at (20, 20) and a track and a via of its local net
/// inside it. The view is 10 px per mm with the board origin at the top left of the canvas.
fn canvas_board() -> (Pcb, PcbState) {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(60.0),
        board_h: Nm::from_mm(40.0),
        ..Pcb::default()
    };
    pcb.grid = Nm::from_mm(1.0);
    let local = NetId(3);
    pcb.footprints.push(Footprint {
        pad_connect: vec![],
        pad_classes: vec![],
        uid: 7,
        footprint: "X".into(),
        designator: "U1".into(),
        comment: String::new(),
        pos: pt(20.0, 20.0),
        rot_deg: 0.0,
        bottom: false,
        component: String::new(),
        locked: false,
        pad_nets: vec![("1".into(), local)],
        sch_uid: 0,
        designator_style: None,
        designator_offset: None,
        designator_rot: 0.0,
        show_designator: None,
        hide_comment: false,
    });
    pcb.tracks.push(Track {
        locked: false,
        layer: Layer::Top,
        width: Nm::from_mm(0.25),
        points: vec![pt(10.0, 10.0), pt(12.0, 10.0)],
        net: local,
    });
    pcb.vias.push(Via {
        pos: pt(9.0, 17.0),
        net: local,
        ..Via::default()
    });
    pcb.rooms.push(Room {
        locked: false,
        name: "R1".into(),
        bottom: false,
        outline: rect(5.0, 5.0, 25.0, 25.0),
        components: vec![7],
        sheet: String::new(),
    });
    let mut st = PcbState::new();
    st.zoom = 10.0;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None; // the first frame would otherwise fit the board to the canvas
    (pcb, st)
}

fn pt(x: f32, y: f32) -> Pt {
    [Nm::from_mm_f32(x), Nm::from_mm_f32(y)]
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Pt> {
    vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)]
}

/// Screen point of a board point in mm (the canvas of `canvas_board`).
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

/// One egui frame of the board canvas with `events`. Returns the cursor icon the frame asked for.
fn frame(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, events: Vec<Event>) -> egui::CursorIcon {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    let out = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            crate::pcb::pcb_ui(ui, pcb, st);
        });
    });
    out.platform_output.cursor_icon
}

/// A primary click at `p`: move, press, release, one frame each.
fn click(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, p: Pos2) {
    frame(ctx, pcb, st, vec![Event::PointerMoved(p)]);
    frame(ctx, pcb, st, vec![press(p, true)]);
    frame(ctx, pcb, st, vec![press(p, false)]);
}

/// A primary press at `from`, the pointer moved through `to` (in steps), then released there.
fn drag(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, from: Pos2, to: Pos2) {
    frame(ctx, pcb, st, vec![Event::PointerMoved(from)]);
    frame(ctx, pcb, st, vec![press(from, true)]);
    for i in 1..=4 {
        let t = from + (to - from) * (i as f32 / 4.0);
        frame(ctx, pcb, st, vec![Event::PointerMoved(t)]);
    }
    frame(ctx, pcb, st, vec![press(to, false)]);
}

fn room_outline_mm(pcb: &Pcb) -> Vec<(f32, f32)> {
    pcb.rooms[0].outline.iter().map(|q| (q[0].mm(), q[1].mm())).collect()
}

#[test]
fn a_click_inside_an_empty_room_selects_the_room() {
    let (mut pcb, mut st) = canvas_board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(8.0, 8.0));
    assert_eq!(st.sel, PcbSel::Room(0));
}

#[test]
fn objects_keep_their_priority_over_the_room_interior() {
    let (mut pcb, mut st) = canvas_board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    // The via at (9, 17) and the track from (10, 10) to (12, 10) lie inside the room.
    click(&ctx, &mut pcb, &mut st, scr(9.0, 17.0));
    assert_eq!(st.sel, PcbSel::Via(0), "the via, not the room");
    click(&ctx, &mut pcb, &mut st, scr(11.0, 10.0));
    assert!(
        matches!(st.sel, PcbSel::TrackSeg(0, 0) | PcbSel::Track(0)),
        "the track, not the room: {:?}",
        st.sel
    );
    click(&ctx, &mut pcb, &mut st, scr(8.0, 8.0));
    assert_eq!(st.sel, PcbSel::Room(0), "empty interior picks the room");
}

#[test]
fn the_smallest_of_nested_rooms_is_picked() {
    let (mut pcb, mut st) = canvas_board();
    pcb.rooms.push(Room {
        locked: false,
        name: "R2".into(),
        bottom: false,
        outline: rect(12.0, 12.0, 15.0, 15.0),
        components: vec![],
        sheet: String::new(),
    });
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(13.5, 13.5));
    assert_eq!(st.sel, PcbSel::Room(1));
    click(&ctx, &mut pcb, &mut st, scr(7.0, 7.0));
    assert_eq!(st.sel, PcbSel::Room(0));
}

#[test]
fn a_drag_from_the_room_interior_moves_the_room_with_its_members_in_one_undo_step() {
    let (mut pcb, mut st) = canvas_board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    let undo_before = st.undo.len();
    // Press at (8, 8) (inside, away from every object), release at (10, 11): the room moves by (2, 3) mm.
    drag(&ctx, &mut pcb, &mut st, scr(8.0, 8.0), scr(10.0, 11.0));
    assert_eq!(st.sel, PcbSel::Room(0));
    assert_eq!(room_outline_mm(&pcb), [(7.0, 8.0), (27.0, 8.0), (27.0, 28.0), (7.0, 28.0)]);
    let u = pcb.footprints[0].pos;
    assert_eq!((u[0].mm(), u[1].mm()), (22.0, 23.0), "the member moves with the room");
    let t: Vec<(f32, f32)> = pcb.tracks[0].points.iter().map(|q| (q[0].mm(), q[1].mm())).collect();
    assert_eq!(t, [(12.0, 13.0), (14.0, 13.0)], "the local track moves with the room");
    let v = pcb.vias[0].pos;
    assert_eq!((v[0].mm(), v[1].mm()), (11.0, 20.0), "the local via moves too");
    assert_eq!(st.undo.len(), undo_before + 1, "one undo step for the whole drag");
}

#[test]
fn a_room_with_a_locked_member_does_not_move() {
    let (mut pcb, mut st) = canvas_board();
    pcb.footprints[0].locked = true;
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    drag(&ctx, &mut pcb, &mut st, scr(8.0, 8.0), scr(10.0, 11.0));
    assert_eq!(room_outline_mm(&pcb)[0], (5.0, 5.0));
    assert_eq!(pcb.footprints[0].pos[0].mm(), 20.0);
    assert!(st.notice.as_deref().is_some_and(|n| n.contains("U1")), "{:?}", st.notice);
}

#[test]
fn a_handle_resizes_the_outline_only_and_snaps_to_the_grid() {
    let (mut pcb, mut st) = canvas_board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(8.0, 8.0));
    let undo_before = st.undo.len();
    // The right edge middle is the handle at (25, 15); it goes to 28.4 mm, which snaps to 28 mm (1 mm grid).
    drag(&ctx, &mut pcb, &mut st, scr(25.0, 15.0), scr(28.4, 15.0));
    let xs: Vec<f32> = room_outline_mm(&pcb).iter().map(|p| p.0).collect();
    assert_eq!(xs, [5.0, 28.0, 28.0, 5.0]);
    assert_eq!(room_outline_mm(&pcb)[0].1, 5.0, "top edge stays");
    assert_eq!(pcb.footprints[0].pos[0].mm(), 20.0, "members stay");
    assert_eq!(st.undo.len(), undo_before + 1, "one undo step for the resize");
}

#[test]
fn hovering_a_room_handle_shows_its_resize_cursor() {
    let (mut pcb, mut st) = canvas_board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(8.0, 8.0));
    let cursor = frame(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(25.0, 15.0))]);
    assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
    let cursor = frame(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(5.0, 5.0))]);
    assert_eq!(cursor, egui::CursorIcon::ResizeNwSe);
}
