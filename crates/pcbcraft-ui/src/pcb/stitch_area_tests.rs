//! A stitching area in the board editor, driven through `pcb_ui` (and the Properties panel) with real egui events:
//! a click on a member via selects the area, a double click or Tab the via, a drag moves the area with its vias (a
//! locked one stays), Delete removes it, a Properties edit makes the vias again in one undo step, and Edit Area draws
//! a new outline.
use super::*;
use crate::board::stitching;
use crate::model::StitchArea;
use crate::units::Nm;
use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};

/// Pixels per board millimetre (the view origin is the top left of the canvas).
const Z: f32 = 20.0;

fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * Z, y * Z)
}

fn button(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn frame(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, events: Vec<Event>) {
    *t += 0.02;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        time: Some(*t),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            pcb_ui(ui, pcb, st);
        });
    });
}

fn click(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, at: Pos2) {
    frame(ctx, pcb, st, t, vec![Event::PointerMoved(at)]);
    frame(ctx, pcb, st, t, vec![button(at, true)]);
    frame(ctx, pcb, st, t, vec![button(at, false)]);
}

/// A click long after the last one (no double click, no pick cycle step).
fn fresh_click(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, at: Pos2) {
    *t += 2.0;
    click(ctx, pcb, st, t, at);
}

fn drag(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, from: Pos2, to: Pos2) {
    *t += 2.0;
    frame(ctx, pcb, st, t, vec![Event::PointerMoved(from)]);
    frame(ctx, pcb, st, t, vec![button(from, true)]);
    for i in 1..=6 {
        frame(ctx, pcb, st, t, vec![Event::PointerMoved(from + (to - from) * (i as f32 / 6.0))]);
    }
    frame(ctx, pcb, st, t, vec![button(to, false)]);
}

fn key(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, k: Key) {
    frame(
        ctx,
        pcb,
        st,
        t,
        vec![Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
}

/// A 40 x 30 mm board with GND and a stitching area (10..20 mm square, 2 mm grid, no stagger, no offset).
fn board() -> (Pcb, PcbState) {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(40.0),
        board_h: Nm::from_mm(30.0),
        ..Pcb::default()
    };
    pcb.snap_to = crate::model::SnapTargets {
        pads: false,
        grid: false,
        guides: false,
    };
    let gnd = pcb.add_net("GND", "Default");
    let mm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
    let area = StitchArea {
        outline: vec![mm(10.0, 10.0), mm(20.0, 10.0), mm(20.0, 20.0), mm(10.0, 20.0)],
        net: gnd,
        grid: Nm::from_mm(2.0),
        stagger: false,
        dia: Nm::from_mm(0.6),
        hole: Nm::from_mm(0.3),
        ..Default::default()
    };
    stitching::add_area(&mut pcb, area).expect("the area");
    let mut st = PcbState::new();
    st.zoom = Z;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None;
    (pcb, st)
}

/// The via of the area at (14, 14) mm.
fn via_at(pcb: &Pcb, x: f64, y: f64) -> usize {
    pcb.vias
        .iter()
        .position(|v| v.pos == [Nm::from_mm(x), Nm::from_mm(y)])
        .expect("a via of the grid there")
}

fn member_positions(pcb: &Pcb) -> Vec<[Nm; 2]> {
    pcb.vias.iter().filter(|v| v.stitch_area.is_some()).map(|v| v.pos).collect()
}

#[test]
fn a_click_on_a_member_via_selects_the_whole_area() {
    let (mut pcb, mut st) = board();
    assert_eq!(pcb.vias.len(), 16, "a 4 x 4 grid at 12..18 mm");
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    assert_eq!(selection::selected(&st), vec![PcbSel::StitchArea(0)]);
    // The area's box takes its outline and every via.
    let bb = selection::object_bbox(&pcb, st.sel).unwrap();
    assert!((bb.min.x - 10.0).abs() < 1e-3 && (bb.max.y - 20.0).abs() < 1e-3, "{bb:?}");
    // A click on the outline selects it too; a click in empty space clears.
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(35.0, 5.0));
    assert_eq!(st.sel, PcbSel::None);
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(15.0, 10.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
}

#[test]
fn a_second_click_or_tab_reaches_the_single_via_which_then_drags_alone() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let v = via_at(&pcb, 14.0, 14.0);
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0), "the first click selects the area");
    // A single click on a via of the selected area selects that via (its own Properties).
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0));
    assert_eq!(st.sel, PcbSel::Via(v), "the second click selects the via");
    assert_eq!(selection::selected(&st), vec![PcbSel::Via(v)]);
    assert_eq!(st.stitch_edit, None, "single clicks open no dialog");
    // Another via of the same area, clicked while a member via is selected, is selected in its place.
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(18.0, 12.0));
    assert_eq!(st.sel, PcbSel::Via(via_at(&pcb, 18.0, 12.0)));
    // Empty space clears; the next click on a via selects the area again.
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(35.0, 5.0));
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    // A press on a via of the selected area still drags the whole area.
    let before = member_positions(&pcb);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0), scr(15.0, 14.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    assert_eq!(
        member_positions(&pcb),
        before.iter().map(|p| [p[0] + Nm::from_mm(1.0), p[1]]).collect::<Vec<_>>()
    );
    let (mut pcb, mut st) = board();
    // Tab from the area does the same.
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(16.0, 16.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    assert!(select_connected::applies(&st));
    assert!(select_connected::press(&pcb, &mut st));
    assert_eq!(st.sel, PcbSel::Via(via_at(&pcb, 16.0, 16.0)), "Tab picks the via at the click");
    // The selected via drags alone; the other vias stay.
    let w = via_at(&pcb, 16.0, 16.0);
    let others = member_positions(&pcb);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(16.0, 16.0), scr(17.0, 16.0));
    assert_eq!(pcb.vias[w].pos, [Nm::from_mm(17.0), Nm::from_mm(16.0)]);
    assert_eq!(member_positions(&pcb).iter().zip(&others).filter(|(a, b)| a != b).count(), 1);
}

#[test]
fn a_double_click_on_a_member_via_asks_for_the_area_dialog() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let at = scr(14.0, 14.0);
    t += 2.0;
    click(&ctx, &mut pcb, &mut st, &mut t, at);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, true)]);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, false)]);
    assert_eq!(st.stitch_edit, Some(pcb.stitch_areas[0].id), "the dialog of the area is asked for");
    assert_eq!(st.sel, PcbSel::StitchArea(0), "the area stays selected");
    // Also when the via itself was selected before.
    st.stitch_edit = None;
    let v = via_at(&pcb, 16.0, 16.0);
    st.sel = PcbSel::Via(v);
    st.multi.clear();
    t += 2.0;
    let at = scr(16.0, 16.0);
    click(&ctx, &mut pcb, &mut st, &mut t, at);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, true)]);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, false)]);
    assert_eq!(st.stitch_edit, Some(pcb.stitch_areas[0].id));
    // A double click elsewhere asks for nothing.
    st.stitch_edit = None;
    t += 2.0;
    let at = scr(35.0, 5.0);
    click(&ctx, &mut pcb, &mut st, &mut t, at);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, true)]);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, false)]);
    assert_eq!(st.stitch_edit, None);
}

#[test]
fn the_anchor_row_in_properties_moves_the_pattern() {
    let (mut pcb, mut st) = board();
    let i = 0;
    // Centre anchor: the 10..20 square's centre (15, 15) is a node, so the vias are on odd millimetres.
    assert!(stitch_area::apply(&mut pcb, &mut st, i, |a| a.anchor = Some(crate::model::Anchor::Centre)));
    let id = pcb.stitch_areas[0].id;
    assert!(pcb.stitch_vias(id).iter().any(|&k| pcb.vias[k].pos == [Nm::from_mm(15.0), Nm::from_mm(15.0)]));
    assert_eq!(pcb.stitch_vias(id).len(), 25, "11..19 mm by 2 mm: 5 x 5");
    // The Properties row shows the anchor grid, enabled.
    st.sel = PcbSel::StitchArea(0);
    let ctx = crate::ui_kit::test_drive::ctx();
    props(&ctx, &mut pcb, &mut st, vec![]);
    assert!(crate::ui_kit::prop_labels(&ctx).iter().any(|l| l == "Anchor"));
}

#[test]
fn hatch_lines_stay_inside_the_shape_and_skip_its_holes() {
    use crate::board::geom2d::Polygon;
    let mm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
    // A 10 mm square with a 4 mm square hole in the middle, hatched 1 mm apart.
    let shape = vec![Polygon {
        outer: vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 10.0), mm(0.0, 10.0)],
        holes: vec![vec![mm(3.0, 3.0), mm(3.0, 7.0), mm(7.0, 7.0), mm(7.0, 3.0)]],
    }];
    let lines = stitch_area::hatch_lines(&shape, 1e6);
    assert!(lines.len() >= 19, "{}", lines.len());
    for (a, b) in &lines {
        // 45 degrees: x + y is the same at both ends.
        assert!(((a[0] + a[1]) - (b[0] + b[1])).abs() < 1.0);
        for t in [0.1, 0.5, 0.9] {
            let m = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            assert!((-1.0..=10e6 + 1.0).contains(&m[0]) && (-1.0..=10e6 + 1.0).contains(&m[1]), "{m:?} outside");
            assert!(
                !(m[0] > 3e6 + 1.0 && m[0] < 7e6 - 1.0 && m[1] > 3e6 + 1.0 && m[1] < 7e6 - 1.0),
                "{m:?} in the hole"
            );
        }
    }
    // The line through the middle (x + y = 10 mm) is cut in two by the hole.
    assert_eq!(lines.iter().filter(|(a, _)| (a[0] + a[1] - 10e6).abs() < 1.0).count(), 2);
    assert!(stitch_area::hatch_lines(&vec![], 1e6).is_empty());
}

#[test]
fn a_selected_area_draws_its_keepaway_hatching() {
    let (mut pcb, mut st) = board();
    // A track of another net through the area makes a zone.
    let sig = pcb.add_net("SIG", "Default");
    let mm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
    pcb.tracks.push(crate::model::Track {
        locked: false,
        layer: crate::model::Layer::Top,
        width: Nm::from_mm(0.3),
        points: vec![mm(5.0, 15.0), mm(25.0, 15.0)],
        net: sig,
    });
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![]);
    assert!(st.stitch_hatch.is_none(), "nothing selected, nothing worked out");
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(12.0, 12.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    let (_, a, band, zones) = st.stitch_hatch.clone().expect("the zones of the selected area");
    assert_eq!(a, pcb.stitch_areas[0]);
    assert!(band.is_empty(), "no boundary clearance and the board edge is far: no band");
    assert!(!zones.is_empty(), "the track's clearance");
    let lines = stitch_area::hatch_lines(&zones, 0.2e6);
    assert!(lines.len() > 10, "{} hatch lines over the zone", lines.len());
}

#[test]
fn a_drag_moves_the_area_with_its_vias_and_a_locked_area_stays() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let before = member_positions(&pcb);
    let undo = st.undo.len();
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0), scr(17.0, 15.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    assert_eq!(st.undo.len(), undo + 1, "one undo step");
    let d = [Nm::from_mm(3.0), Nm::from_mm(1.0)];
    assert_eq!(member_positions(&pcb), before.iter().map(|p| [p[0] + d[0], p[1] + d[1]]).collect::<Vec<_>>());
    assert_eq!(pcb.stitch_areas[0].outline[0], [Nm::from_mm(13.0), Nm::from_mm(11.0)]);
    // Locked: a drag moves nothing.
    pcb.stitch_areas[0].locked = true;
    let now = member_positions(&pcb);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(17.0, 15.0), scr(25.0, 20.0));
    assert_eq!(member_positions(&pcb), now);
    // Delete refuses a locked area, then removes the unlocked one with its vias.
    assert!(!edit::delete_selected(&mut pcb, &mut st));
    pcb.stitch_areas[0].locked = false;
    st.sel = PcbSel::StitchArea(0);
    assert!(edit::delete_selected(&mut pcb, &mut st));
    assert!(pcb.stitch_areas.is_empty() && pcb.vias.is_empty());
}

#[test]
fn delete_of_a_band_selection_removes_the_area_and_its_vias_once() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(5.0, 5.0), scr(25.0, 25.0));
    assert_eq!(selection::selected(&st), vec![PcbSel::StitchArea(0)], "the band takes the area, not its vias");
    assert!(selection::delete_selection(&mut pcb, &mut st));
    assert!(pcb.vias.is_empty() && pcb.stitch_areas.is_empty());
    // Copy and paste of an area brings a new area with its own vias.
    let (mut pcb, mut st) = board();
    let items = selection::copy_objects(&pcb, &[PcbSel::StitchArea(0), PcbSel::Via(0)]);
    assert_eq!(items.len(), 1, "the member via goes with its area");
    assert!(selection::paste_objects(&mut pcb, &mut st, &items, None));
    assert_eq!(pcb.stitch_areas.len(), 2);
    assert_ne!(pcb.stitch_areas[0].id, pcb.stitch_areas[1].id);
    assert_eq!(pcb.stitch_vias(pcb.stitch_areas[1].id).len(), 16);
}

/// Runs the Properties panel once over the board.
fn props(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, events: Vec<Event>) {
    let mut mm = true;
    let mut cols = std::collections::HashMap::new();
    crate::ui_kit::test_drive::run(ctx, events, &mut |ui| {
        panels::properties_ui(ui, pcb, st, &mut mm, &mut cols);
    });
}

#[test]
fn properties_show_the_area_and_an_edit_regenerates_in_one_undo_step() {
    let (mut pcb, mut st) = board();
    st.sel = PcbSel::StitchArea(0);
    let ctx = crate::ui_kit::test_drive::ctx();
    props(&ctx, &mut pcb, &mut st, vec![]);
    let labels = crate::ui_kit::prop_labels(&ctx);
    for l in stitch_area::PROP_ROWS {
        assert!(labels.iter().any(|x| x == l), "row {l} missing: {labels:?}");
    }
    // Grid 2 mm -> 5 mm: the vias are made again, one undo step.
    let cell = crate::ui_kit::test_drive::row(&ctx, "Grid").expect("the Grid row");
    let undo = st.undo.len();
    let mut mm = true;
    let mut cols = std::collections::HashMap::new();
    let mut f = |ui: &mut egui::Ui| {
        panels::properties_ui(ui, &mut pcb, &mut st, &mut mm, &mut cols);
    };
    // Click into the field, select its text (Cmd+A), type the new grid and press Enter.
    let td = &crate::ui_kit::test_drive::run;
    crate::ui_kit::test_drive::click(&ctx, pos2(cell.left() + 20.0, cell.center().y), &mut f);
    let k = |key: Key, modifiers: Modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    td(&ctx, vec![k(Key::A, Modifiers::COMMAND)], &mut f);
    td(&ctx, vec![Event::Text("5mm".into())], &mut f);
    td(&ctx, vec![k(Key::Enter, Modifiers::NONE)], &mut f);
    td(&ctx, vec![], &mut f);
    drop(f);
    assert_eq!(pcb.stitch_areas[0].grid, Nm::from_mm(5.0), "the typed grid");
    assert_eq!(
        pcb.vias.len(),
        1,
        "a 5 mm grid in the 10..20 mm square: only the node at (15, 15) keeps its disc inside"
    );
    assert_eq!(st.undo.len(), undo + 1, "one undo step for the edit and the new vias");
    // Undo brings the 2 mm grid and its 16 vias back.
    let back = st.undo.pop().unwrap();
    assert_eq!(back.vias.len(), 16);
    assert_eq!(back.stitch_areas[0].grid, Nm::from_mm(2.0));
}

#[test]
fn edit_area_draws_a_new_outline_and_makes_the_vias_again() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let id = pcb.stitch_areas[0].id;
    stitch_area::begin_draw(&mut st, stitch_area::DrawTarget::Area(id));
    let undo = st.undo.len();
    for (x, y) in [(22.0, 4.0), (34.0, 4.0), (34.0, 12.0), (22.0, 12.0)] {
        fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(x, y));
    }
    assert_eq!(st.stitch_draw.as_ref().map(|d| d.pts.len()), Some(4));
    assert!(
        pcb.stitch_areas[0].outline[0] == [Nm::from_mm(10.0), Nm::from_mm(10.0)],
        "nothing changes before it ends"
    );
    // A click on the first corner closes the outline.
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(22.0, 4.0));
    assert!(st.stitch_draw.is_none());
    assert_eq!(pcb.stitch_areas[0].outline.len(), 4);
    assert_eq!(pcb.stitch_areas[0].outline[0], [Nm::from_mm(22.0), Nm::from_mm(4.0)]);
    assert_eq!(st.undo.len(), undo + 1);
    assert!(!pcb.vias.is_empty());
    assert!(
        pcb.vias.iter().all(|v| v.pos[0] > Nm::from_mm(22.0) && v.pos[1] < Nm::from_mm(12.0)),
        "the vias moved into the new area"
    );
    assert_eq!(st.sel, PcbSel::StitchArea(0));
}

#[test]
fn edit_area_for_the_dialog_ends_with_esc_and_hands_the_outline_over() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    stitch_area::begin_draw(&mut st, stitch_area::DrawTarget::Dialog);
    for (x, y) in [(22.0, 4.0), (34.0, 4.0), (30.0, 12.0)] {
        fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(x, y));
    }
    key(&ctx, &mut pcb, &mut st, &mut t, Key::Escape);
    assert!(st.stitch_draw.is_none(), "Esc ends the drawing");
    let ring = st.stitch_drawn.take().expect("handed to the app").expect("three corners make an outline");
    assert_eq!(ring.len(), 3);
    assert_eq!(st.tool, PcbTool::Select, "Esc ended the drawing, not the tool");
    // Fewer than three corners: the drawing is dropped (None).
    stitch_area::begin_draw(&mut st, stitch_area::DrawTarget::Dialog);
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(22.0, 4.0));
    key(&ctx, &mut pcb, &mut st, &mut t, Key::Escape);
    assert_eq!(st.stitch_drawn.take(), Some(None));
}

#[test]
fn a_corner_drag_of_the_selected_area_regenerates_its_vias() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    fresh_click(&ctx, &mut pcb, &mut st, &mut t, scr(14.0, 14.0));
    assert_eq!(st.sel, PcbSel::StitchArea(0));
    // The corner (20, 20) out to (26, 20): the area widens, more vias fit.
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(20.0, 20.0), scr(26.0, 20.0));
    assert_eq!(pcb.stitch_areas[0].outline[2], [Nm::from_mm(26.0), Nm::from_mm(20.0)]);
    assert!(pcb.vias.len() > 16, "{} vias", pcb.vias.len());
    assert!(pcb.vias.iter().all(|v| v.stitch_area == Some(pcb.stitch_areas[0].id)));
}
