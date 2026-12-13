//! Selecting a pad of a component on the board, driven through `pcb_ui` with real egui pointer events: a click on
//! a pad selects that pad (Pad Properties), a click on the body selects the component, a double click or Tab on a
//! pad selects its component, a drag from a pad moves the whole component in one undo step.
use super::*;
use crate::model::{Footprint, PadShape};
use crate::units::Nm;
use eframe::egui::{self, pos2, vec2, CursorIcon, Event, Modifiers, PointerButton, Pos2};

/// Pixels per board millimetre in these tests (the view origin is the top left of the canvas).
const Z: f32 = 20.0;

fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * Z, y * Z)
}

fn button(p: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// One frame of the board canvas at time `t` (seconds); returns the cursor the frame asked for.
fn frame(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, events: Vec<Event>, modifiers: Modifiers) -> CursorIcon {
    *t += 0.02;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        time: Some(*t),
        modifiers,
        events,
        ..Default::default()
    };
    let out = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            pcb_ui(ui, pcb, st);
        });
    });
    out.platform_output.cursor_icon
}

fn click_with(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, at: Pos2, m: Modifiers) {
    frame(ctx, pcb, st, t, vec![Event::PointerMoved(at)], m);
    frame(ctx, pcb, st, t, vec![button(at, true, m)], m);
    frame(ctx, pcb, st, t, vec![button(at, false, m)], m);
}

fn click(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, at: Pos2) {
    click_with(ctx, pcb, st, t, at, Modifiers::NONE);
}

fn drag(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, t: &mut f64, from: Pos2, to: Pos2) {
    let m = Modifiers::NONE;
    frame(ctx, pcb, st, t, vec![Event::PointerMoved(from)], m);
    frame(ctx, pcb, st, t, vec![button(from, true, m)], m);
    for i in 1..=6 {
        let p = from + (to - from) * (i as f32 / 6.0);
        frame(ctx, pcb, st, t, vec![Event::PointerMoved(p)], m);
    }
    frame(ctx, pcb, st, t, vec![button(to, false, m)], m);
}

/// A 30 x 20 mm board with one component U1 at (10, 10): two 1 x 1 mm pads at x = -2 and +2 mm of its
/// origin and a body box 6 x 3 mm, no designator. Snapping is off so a drag moves by the pointer exactly.
fn board() -> (Pcb, PcbState) {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(30.0),
        board_h: Nm::from_mm(20.0),
        ..Pcb::default()
    };
    pcb.snap_to = crate::model::SnapTargets {
        pads: false,
        grid: false,
        guides: false,
    };
    pcb.ensure_def("RES-0603");
    let def = pcb.fp_defs.get_mut("RES-0603").expect("a built-in footprint");
    def.pads.truncate(2);
    for (k, x) in [(0usize, -2.0), (1, 2.0)] {
        let p = &mut def.pads[k];
        p.pos = [Nm::from_mm(x), Nm::ZERO];
        p.size = [Nm::from_mm(1.0); 2];
        p.shape = PadShape::Rect;
        p.corner_radius = Nm::from_mm(0.2);
    }
    def.courtyard = [[Nm::from_mm(-3.0), Nm::from_mm(-1.5)], [Nm::from_mm(3.0), Nm::from_mm(1.5)]];
    def.show_designator = false;
    def.texts.clear();
    pcb.footprints.push(Footprint {
        pad_connect: vec![],
        pad_classes: vec![],
        uid: 1,
        footprint: "RES-0603".into(),
        designator: "U1".into(),
        comment: String::new(),
        pos: [Nm::from_mm(10.0); 2],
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
    let mut st = PcbState::new();
    st.zoom = Z;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None;
    (pcb, st)
}

#[test]
fn a_click_on_a_pad_selects_that_pad_and_shows_its_properties() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(12.0, 10.0));
    assert_eq!(st.sel, PcbSel::Pad(0, 1), "the right-hand pad");
    assert_eq!(selection::selected(&st), vec![PcbSel::Pad(0, 1)]);
    assert_eq!(props_pad::selected(&st, &pcb), Some((0, 1)), "Properties shows the Pad form of that pad");
    // The Properties panel draws the Pad form for it.
    crate::ui_kit::setup_fonts(&ctx);
    let mut mm = true;
    let mut cols = std::collections::HashMap::new();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            properties_ui(ui, &mut pcb, &mut st, &mut mm, &mut cols);
        });
    });
    // The pad's outline is the highlight: its box, not the component box.
    let bb = selection::object_bbox(&pcb, st.sel).expect("a pad box");
    assert!((bb.width() - 1.0).abs() < 1e-3 && (bb.center().x - 12.0).abs() < 1e-3, "{bb:?}");
}

#[test]
fn a_click_on_the_body_between_the_pads_selects_the_component() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(10.0, 10.0));
    assert_eq!(st.sel, PcbSel::Fp(0));
    assert_eq!(props_pad::selected(&st, &pcb), None);
}

#[test]
fn a_double_click_on_a_pad_selects_its_component() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let at = scr(8.0, 10.0);
    click(&ctx, &mut pcb, &mut st, &mut t, at);
    assert_eq!(st.sel, PcbSel::Pad(0, 0));
    // The second click of a double click, right after the first.
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, true, Modifiers::NONE)], Modifiers::NONE);
    frame(&ctx, &mut pcb, &mut st, &mut t, vec![button(at, false, Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(selection::selected(&st), vec![PcbSel::Fp(0)], "the double click selects the component");
}

#[test]
fn tab_on_a_selected_pad_selects_its_component() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(8.0, 10.0));
    assert!(select_connected::applies(&st), "Tab is taken while a pad is selected");
    assert!(select_connected::press(&pcb, &mut st));
    assert_eq!(selection::selected(&st), vec![PcbSel::Fp(0)]);
}

#[test]
fn shift_click_adds_a_second_pad_and_both_show_in_the_pads_form() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(8.0, 10.0));
    click_with(&ctx, &mut pcb, &mut st, &mut t, scr(12.0, 10.0), Modifiers::SHIFT);
    assert_eq!(selection::selected(&st), vec![PcbSel::Pad(0, 0), PcbSel::Pad(0, 1)]);
    let sels = selection::selected(&st);
    assert!(matches!(props_multi::group_of(&pcb, &sels), Some(props_multi::Group::Pads(_))));
}

#[test]
fn a_drag_from_a_pad_moves_the_whole_component_in_one_undo_step() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    let undo = st.undo.len();
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(12.0, 10.0), scr(15.0, 12.0));
    assert_eq!(
        pcb.footprints[0].pos,
        [Nm::from_mm(13.0), Nm::from_mm(12.0)],
        "the component follows the pointer"
    );
    assert_eq!(st.undo.len(), undo + 1, "one undo step");
    assert_eq!(st.sel, PcbSel::Pad(0, 1), "the dragged pad stays selected");
    // The pads keep their place in the footprint.
    let at = pads_world(&pcb, &pcb.footprints[0]);
    assert!((at[1].x - 15.0).abs() < 1e-4 && (at[1].y - 12.0).abs() < 1e-4, "{at:?}");
}

#[test]
fn a_press_on_a_pad_of_the_selected_component_drags_the_component() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(10.0, 10.0));
    assert_eq!(st.sel, PcbSel::Fp(0));
    // The move cursor shows over its pad, as a press there drags the component.
    let cur = frame(&ctx, &mut pcb, &mut st, &mut t, vec![Event::PointerMoved(scr(8.0, 10.0))], Modifiers::NONE);
    assert_eq!(cur, CursorIcon::Move);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(8.0, 10.0), scr(9.0, 10.0));
    assert_eq!(pcb.footprints[0].pos, [Nm::from_mm(11.0), Nm::from_mm(10.0)]);
    assert_eq!(st.sel, PcbSel::Fp(0), "the component stays the selection");
}

#[test]
fn delete_on_a_pad_keeps_the_component() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(8.0, 10.0));
    assert!(!delete_selected(&mut pcb, &mut st));
    assert_eq!(pcb.footprints.len(), 1);
    assert_eq!(st.notice.as_deref(), Some(selection::PAD_DELETE_NOTICE));
}

#[test]
fn with_the_pads_filter_off_a_click_on_a_pad_selects_the_component() {
    let (mut pcb, mut st) = board();
    st.sel_filter[5] = false;
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    click(&ctx, &mut pcb, &mut st, &mut t, scr(8.0, 10.0));
    assert_eq!(st.sel, PcbSel::Fp(0));
}

#[test]
fn a_rubber_band_still_selects_the_component_not_its_pads() {
    let (mut pcb, mut st) = board();
    let (ctx, mut t) = (egui::Context::default(), 0.0);
    drag(&ctx, &mut pcb, &mut st, &mut t, scr(4.0, 6.0), scr(16.0, 14.0));
    let sel = selection::selected(&st);
    assert!(sel.contains(&PcbSel::Fp(0)), "{sel:?}");
    assert!(!sel.iter().any(|s| matches!(s, PcbSel::Pad(..))), "{sel:?}");
}

#[test]
fn a_click_hits_a_pad_by_its_turned_outline() {
    // The right-hand pad 2 x 0.5 mm turned 90 degrees by its own rotation runs along y; the footprint turned 45
    // degrees as well in the second case. A point on the turned pad picks it, a point beside it does not.
    for fp_rot in [0.0_f32, 45.0] {
        let (mut pcb, mut st) = board();
        let def = pcb.fp_defs.get_mut("RES-0603").unwrap();
        def.pads[1].size = [Nm::from_mm(2.0), Nm::from_mm(0.5)];
        def.pads[1].rot_deg = 90.0;
        pcb.footprints[0].rot_deg = fp_rot;
        let on = super::geom::fx(&pcb.footprints[0], vec2(2.0, 0.8));
        let beside = super::geom::fx(&pcb.footprints[0], vec2(2.8, 0.0));
        let (ctx, mut t) = (egui::Context::default(), 0.0);
        click(&ctx, &mut pcb, &mut st, &mut t, scr(on.x, on.y));
        assert_eq!(st.sel, PcbSel::Pad(0, 1), "on the turned pad (footprint {fp_rot})");
        let mut t2 = t + 1.0;
        click(&ctx, &mut pcb, &mut st, &mut t2, scr(beside.x, beside.y));
        assert_ne!(st.sel, PcbSel::Pad(0, 1), "beside the turned pad (footprint {fp_rot})");
    }
}
