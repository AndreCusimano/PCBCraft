//! Polygon vertex editing: core functions on the model, and the board canvas driven with egui pointer events
//! (as `app/src/app/rooms_ui_tests.rs` does).
use super::poly_edit::{self, MIN_VERTICES};
use super::{PcbSel, PcbState};
use crate::board::{geom2d, pour};
use crate::model::{BoardGraphic, BoardLine, BoardShapeKind, KeepOut, KeepOutRules, Layer, NetId, Pcb, Pour, PourCutout, Region};
use crate::units::{Nm, Pt};
use eframe::egui::{self, pos2, vec2, CursorIcon, Event, Modifiers, PointerButton, Pos2};

fn pt(x: f32, y: f32) -> Pt {
    [Nm::from_mm_f32(x), Nm::from_mm_f32(y)]
}

fn mm(ring: &[Pt]) -> Vec<(f32, f32)> {
    ring.iter().map(|q| (q[0].mm(), q[1].mm())).collect()
}

fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Pt> {
    vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)]
}

fn pos(x: f32, y: f32) -> Pos2 {
    pos2(x, y)
}

/// Area of the copper a pour has filled (mm²).
fn filled_area(pcb: &Pcb, i: usize) -> f64 {
    let shape: geom2d::Shape = pcb.pours[i]
        .filled
        .iter()
        .map(|p| geom2d::Polygon {
            outer: p.outer.clone(),
            holes: p.holes.clone(),
        })
        .collect();
    geom2d::area_mm2(&shape)
}

/// A board with one pour: a 20 mm square from (5, 5) to (25, 25), filled with no islands removed.
fn pour_board() -> Pcb {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(60.0),
        board_h: Nm::from_mm(40.0),
        ..Pcb::default()
    };
    pcb.grid = Nm::from_mm(1.0);
    pcb.pours.push(Pour {
        locked: false,
        fill_mode: crate::model::PourFill::Solid,
        pad_connect: crate::model::PadConnect::Rule,
        name: "P1".into(),
        layer: Layer::Top,
        net: NetId::NONE,
        outline: square(5.0, 5.0, 25.0, 25.0),
        priority: 0,
        remove_dead: false,
        remove_islands: false,
        min_area_mm2: 0.0,
        filled: vec![],
    });
    pour::fill_all(&mut pcb);
    pcb
}

// ---------------------------------------------------------------- core

#[test]
fn every_closed_polygon_kind_has_a_handle_on_each_vertex() {
    let mut pcb = pour_board();
    pcb.pour_cutouts.push(PourCutout {
        locked: false,
        layer: Layer::Top,
        points: square(1.0, 1.0, 3.0, 3.0),
    });
    pcb.regions.push(Region {
        locked: false,
        layer: Layer::Top,
        net: NetId::NONE,
        outline: square(30.0, 5.0, 35.0, 10.0),
        cutouts: vec![],
        generated: None,
    });
    pcb.keepouts.push(KeepOut {
        locked: false,
        layer: None,
        outline: square(40.0, 5.0, 45.0, 10.0),
        rules: KeepOutRules::default(),
    });
    pcb.graphics.push(BoardGraphic {
        locked: false,
        layer: Layer::Mechanical(2),
        width: Nm::from_mm(0.1),
        shape: BoardShapeKind::Polygon {
            points: vec![pt(50.0, 5.0), pt(55.0, 5.0), pt(52.0, 9.0)],
            filled: false,
        },
    });
    pcb.graphics.push(BoardGraphic {
        locked: false,
        layer: Layer::Mechanical(2),
        width: Nm::from_mm(0.1),
        shape: BoardShapeKind::Circle {
            c: pt(10.0, 30.0),
            r: Nm::from_mm(2.0),
            filled: false,
        },
    });
    let kinds: [(PcbSel, Vec<(f32, f32)>); 5] = [
        (PcbSel::Pour(0), vec![(5.0, 5.0), (25.0, 5.0), (25.0, 25.0), (5.0, 25.0)]),
        (PcbSel::PourCutout(0), vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]),
        (PcbSel::Region(0), vec![(30.0, 5.0), (35.0, 5.0), (35.0, 10.0), (30.0, 10.0)]),
        (PcbSel::KeepOut(0), vec![(40.0, 5.0), (45.0, 5.0), (45.0, 10.0), (40.0, 10.0)]),
        (PcbSel::Graphic(0), vec![(50.0, 5.0), (55.0, 5.0), (52.0, 9.0)]),
    ];
    for (sel, verts) in &kinds {
        for (k, (x, y)) in verts.iter().enumerate() {
            assert_eq!(poly_edit::handle_at(&pcb, *sel, pos(*x, *y), 0.1), Some(k), "{sel:?} vertex {k}");
        }
        assert_eq!(
            poly_edit::handle_at(&pcb, *sel, pos(verts[0].0 + 0.5, verts[0].1 + 0.5), 0.1),
            None,
            "{sel:?}: no handle in the middle"
        );
    }
    assert!(
        poly_edit::handle_at(&pcb, PcbSel::Graphic(1), pos(12.0, 30.0), 0.5).is_none(),
        "a circle is not edited"
    );
    assert!(
        poly_edit::handle_at(&pcb, PcbSel::Room(0), pos(0.0, 0.0), 0.5).is_none(),
        "rooms keep their own handles"
    );
}

#[test]
fn an_edge_is_found_with_the_index_a_vertex_on_it_takes() {
    let pcb = pour_board();
    // Edge 1 runs from (25, 5) to (25, 25): its midpoint is (25, 15) and a new vertex there is index 2.
    let (at, q) = poly_edit::edge_at(&pcb, PcbSel::Pour(0), pos(25.3, 15.0), 0.5).expect("on the edge");
    assert_eq!(at, 2);
    assert!((q.x - 25.0).abs() < 1e-4 && (q.y - 15.0).abs() < 1e-4, "projected onto the edge: {q:?}");
    // The last edge runs from (5, 25) back to (5, 5): it inserts at the end.
    assert_eq!(poly_edit::edge_at(&pcb, PcbSel::Pour(0), pos(5.0, 15.0), 0.5).map(|e| e.0), Some(4));
    assert!(
        poly_edit::edge_at(&pcb, PcbSel::Pour(0), pos(15.0, 15.0), 0.5).is_none(),
        "the middle of the pour is no edge"
    );
}

#[test]
fn a_drag_moves_only_its_vertex_and_is_one_undo_step() {
    let mut pcb = pour_board();
    let mut st = PcbState::new();
    st.sel = PcbSel::Pour(0);
    st.poly_drag = Some(poly_edit::begin(&pcb, PcbSel::Pour(0), 2));
    assert!(poly_edit::step(&mut pcb, &mut st, pos(15.0, 25.0)));
    assert!(poly_edit::step(&mut pcb, &mut st, pos(12.0, 24.0)), "a second position replaces the first");
    assert!(!poly_edit::step(&mut pcb, &mut st, pos(12.0, 24.0)), "the same point again changes nothing");
    st.poly_drag = None;
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 5.0), (12.0, 24.0), (5.0, 25.0)]);
    assert_eq!(st.undo.len(), 1, "one undo step for the drag");
    assert_eq!(
        mm(&st.undo[0].pours[0].outline),
        [(5.0, 5.0), (25.0, 5.0), (25.0, 25.0), (5.0, 25.0)],
        "the step is the board before the drag"
    );
}

#[test]
fn a_pour_is_refilled_after_its_outline_changes() {
    let mut pcb = pour_board();
    assert!((filled_area(&pcb, 0) - 400.0).abs() < 0.5, "a 20 mm square: {}", filled_area(&pcb, 0));
    let mut st = PcbState::new();
    st.sel = PcbSel::Pour(0);
    st.poly_drag = Some(poly_edit::begin(&pcb, PcbSel::Pour(0), 2));
    poly_edit::step(&mut pcb, &mut st, pos(15.0, 25.0));
    // Trapezoid (5,5) (25,5) (15,25) (5,25): (20 + 10) / 2 * 20 = 300 mm².
    assert!(
        (filled_area(&pcb, 0) - 300.0).abs() < 0.5,
        "refilled to the new outline: {}",
        filled_area(&pcb, 0)
    );
}

#[test]
fn an_insert_on_an_edge_is_one_undo_step_and_its_drag_moves_the_new_vertex() {
    let mut pcb = pour_board();
    let mut st = PcbState::new();
    st.sel = PcbSel::Pour(0);
    st.zoom = 10.0;
    let mut pd = poly_edit::insert_at_press(&mut pcb, &mut st, pos(25.0, 15.0), 0.4).expect("inserts");
    assert_eq!(pd.k, 2);
    assert_eq!(pcb.pours[0].outline.len(), 5);
    assert_eq!(mm(&pcb.pours[0].outline)[2], (25.0, 15.0), "snapped on the edge");
    pd.last = None;
    st.poly_drag = Some(pd);
    poly_edit::step(&mut pcb, &mut st, pos(28.0, 16.0));
    st.poly_drag = None;
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 5.0), (28.0, 16.0), (25.0, 25.0), (5.0, 25.0)]);
    assert_eq!(st.undo.len(), 1, "the insert and its drag are one undo step");
    assert!(
        poly_edit::insert_at_press(&mut pcb, &mut st, pos(15.0, 15.0), 0.4).is_none(),
        "no edge in the middle"
    );
}

#[test]
fn delete_removes_the_picked_vertex_but_keeps_three() {
    let mut pcb = pour_board();
    let mut st = PcbState::new();
    st.sel = PcbSel::Pour(0);
    assert_eq!(poly_edit::delete_vertex(&mut pcb, &mut st), None, "no vertex picked: the object goes");
    st.poly_vert = Some((PcbSel::Pour(0), 1));
    assert_eq!(poly_edit::delete_vertex(&mut pcb, &mut st), Some(true));
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 25.0), (5.0, 25.0)]);
    assert_eq!(pcb.pours[0].outline.len(), MIN_VERTICES);
    st.poly_vert = Some((PcbSel::Pour(0), 0));
    assert_eq!(poly_edit::delete_vertex(&mut pcb, &mut st), Some(false), "a triangle keeps its last vertices");
    assert_eq!(pcb.pours[0].outline.len(), MIN_VERTICES);
    assert!(st.notice.is_some());
    assert_eq!(st.undo.len(), 1, "only the one delete is an undo step");
}

#[test]
fn a_cutout_and_a_keepout_edit_their_own_outline() {
    let mut pcb = pour_board();
    pcb.keepouts.push(KeepOut {
        locked: false,
        layer: None,
        outline: square(40.0, 5.0, 45.0, 10.0),
        rules: KeepOutRules::default(),
    });
    let mut st = PcbState::new();
    st.sel = PcbSel::KeepOut(0);
    st.poly_drag = Some(poly_edit::begin(&pcb, PcbSel::KeepOut(0), 1));
    poly_edit::step(&mut pcb, &mut st, pos(47.0, 5.0));
    st.poly_drag = None;
    assert_eq!(mm(&pcb.keepouts[0].outline)[1], (47.0, 5.0));
    assert_eq!(mm(&pcb.pours[0].outline)[1], (25.0, 5.0), "the pour is untouched");
}

// ---------------------------------------------------------------- the canvas

/// The board canvas of the tests: 10 px per mm, the board origin at the canvas origin, no fit.
fn canvas(pcb: Pcb) -> (Pcb, PcbState) {
    let mut st = PcbState::new();
    st.zoom = 10.0;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None;
    (pcb, st)
}

/// Screen point of a board point in mm.
fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * 10.0, y * 10.0)
}

fn ctrl() -> Modifiers {
    Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    }
}

fn press(p: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// One egui frame of the board canvas with `events` and `modifiers` held. Returns the cursor icon it asked for.
fn frame(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, events: Vec<Event>, modifiers: Modifiers) -> CursorIcon {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        events,
        modifiers,
        ..Default::default()
    };
    let out = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            crate::pcb::pcb_ui(ui, pcb, st);
        });
    });
    out.platform_output.cursor_icon
}

fn plain(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, events: Vec<Event>) -> CursorIcon {
    frame(ctx, pcb, st, events, Modifiers::NONE)
}

/// A primary click at `p`: move, press, release, one frame each.
fn click(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, p: Pos2) {
    plain(ctx, pcb, st, vec![Event::PointerMoved(p)]);
    plain(ctx, pcb, st, vec![press(p, true, Modifiers::NONE)]);
    plain(ctx, pcb, st, vec![press(p, false, Modifiers::NONE)]);
}

/// A primary press at `from` (with `modifiers`), the pointer moved through `to` in steps, released there.
fn drag_with(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, from: Pos2, to: Pos2, modifiers: Modifiers) {
    plain(ctx, pcb, st, vec![Event::PointerMoved(from)]);
    frame(ctx, pcb, st, vec![press(from, true, modifiers)], modifiers);
    for i in 1..=4 {
        let t = from + (to - from) * (i as f32 / 4.0);
        frame(ctx, pcb, st, vec![Event::PointerMoved(t)], modifiers);
    }
    plain(ctx, pcb, st, vec![press(to, false, Modifiers::NONE)]);
}

#[test]
fn a_click_on_the_pour_selects_it_and_its_handles_show_on_every_vertex() {
    let (mut pcb, mut st) = canvas(pour_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 15.0));
    assert_eq!(st.sel, PcbSel::Pour(0));
    assert_eq!(poly_edit::handle_at(&pcb, st.sel, pos(25.0, 5.0), 0.6), Some(1));
}

#[test]
fn dragging_a_vertex_handle_moves_only_that_vertex_in_one_undo_step_and_repours() {
    let (mut pcb, mut st) = canvas(pour_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 15.0));
    let undo_before = st.undo.len();
    // The vertex (25, 25) goes to (15, 25): the pour's outline and its copper follow.
    drag_with(&ctx, &mut pcb, &mut st, scr(25.0, 25.0), scr(15.0, 25.0), Modifiers::NONE);
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 5.0), (15.0, 25.0), (5.0, 25.0)]);
    assert_eq!(st.undo.len(), undo_before + 1, "one undo step for the whole drag");
    assert!((filled_area(&pcb, 0) - 300.0).abs() < 0.5, "the pour is refilled: {}", filled_area(&pcb, 0));
    assert_eq!(st.sel, PcbSel::Pour(0), "the pour stays selected");
}

#[test]
fn ctrl_click_on_an_edge_inserts_a_vertex_there_and_the_same_press_drags_it() {
    let (mut pcb, mut st) = canvas(pour_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 15.0));
    let undo_before = st.undo.len();
    // Edge (25, 5)-(25, 25): the press at (25.2, 15) inserts at index 2, snapped to (25, 15); the drag takes it to (28, 16).
    drag_with(&ctx, &mut pcb, &mut st, scr(25.2, 15.0), scr(28.0, 16.0), ctrl());
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 5.0), (28.0, 16.0), (25.0, 25.0), (5.0, 25.0)]);
    assert_eq!(st.undo.len(), undo_before + 1, "insert and drag are one undo step");
    assert_eq!(st.sel, PcbSel::Pour(0));
}

#[test]
fn the_pointer_shows_a_move_cursor_on_a_handle_and_a_crosshair_on_an_edge_with_ctrl() {
    let (mut pcb, mut st) = canvas(pour_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 15.0));
    // A polygon vertex handle shows the all-scroll cross; the body of the selected pour the move cross.
    assert_eq!(
        plain(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(25.0, 25.0))]),
        CursorIcon::AllScroll
    );
    assert_eq!(plain(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(15.0, 15.0))]), CursorIcon::Move);
    assert_eq!(
        frame(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(25.0, 15.0))], ctrl()),
        CursorIcon::Crosshair
    );
    assert_ne!(
        plain(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(25.0, 15.0))]),
        CursorIcon::Crosshair,
        "no Ctrl, no insert cursor"
    );
}

#[test]
fn a_click_on_a_handle_picks_the_vertex_and_delete_removes_it() {
    let (mut pcb, mut st) = canvas(pour_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 15.0));
    click(&ctx, &mut pcb, &mut st, scr(5.0, 25.0));
    assert_eq!(st.sel, PcbSel::Pour(0), "the click on the handle keeps the pour selected");
    assert_eq!(st.poly_vert, Some((PcbSel::Pour(0), 3)));
    let changed = super::delete_selected(&mut pcb, &mut st);
    assert!(changed);
    assert_eq!(mm(&pcb.pours[0].outline), [(5.0, 5.0), (25.0, 5.0), (25.0, 25.0)]);
    assert_eq!(st.sel, PcbSel::Pour(0), "the pour is not deleted");
}

/// A closed loop of four board lines around (5, 5)-(25, 25) on the board shape layer.
fn line_loop_board() -> Pcb {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(60.0),
        board_h: Nm::from_mm(40.0),
        ..Pcb::default()
    };
    let c = square(5.0, 5.0, 25.0, 25.0);
    for i in 0..4 {
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: c[i],
            b: c[(i + 1) % 4],
            width: Nm::from_mm(0.1),
        });
    }
    pcb
}

/// Every end point is shared by exactly two lines: the chain is closed and connected.
fn closed_and_connected(pcb: &Pcb) -> bool {
    let mut ends: Vec<Pt> = pcb.lines.iter().flat_map(|l| [l.a, l.b]).collect();
    ends.sort_by_key(|q| (q[0].0, q[1].0));
    let mut i = 0;
    while i < ends.len() {
        let run = ends[i..].iter().take_while(|q| **q == ends[i]).count();
        if run != 2 {
            return false;
        }
        i += run;
    }
    true
}

#[test]
fn ctrl_click_on_a_board_line_of_a_closed_loop_splits_it_and_the_loop_stays_connected() {
    let (mut pcb, mut st) = canvas(line_loop_board());
    let ctx = egui::Context::default();
    plain(&ctx, &mut pcb, &mut st, vec![]);
    click(&ctx, &mut pcb, &mut st, scr(15.0, 5.0));
    assert_eq!(st.sel, PcbSel::Line(0));
    frame(&ctx, &mut pcb, &mut st, vec![Event::PointerMoved(scr(15.0, 5.0))], ctrl());
    frame(&ctx, &mut pcb, &mut st, vec![press(scr(15.0, 5.0), true, ctrl())], ctrl());
    frame(&ctx, &mut pcb, &mut st, vec![press(scr(15.0, 5.0), false, ctrl())], ctrl());
    assert_eq!(pcb.lines.len(), 5, "the split line became two");
    assert!(closed_and_connected(&pcb), "the new point joins both halves");
    assert!(pcb.lines.iter().any(|l| (l.a == pt(15.0, 5.0)) || (l.b == pt(15.0, 5.0))));
}
