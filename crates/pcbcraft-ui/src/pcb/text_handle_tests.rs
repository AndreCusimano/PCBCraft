//! Board strings: the size handle driven through `pcb_ui` with real egui pointer events, the turn of a string
//! (Space, the selection box) and its Gerber strokes.
use super::*;
use crate::model::{Layer, PcbText, TbAlign, TbVAlign, TextStyle};
use crate::units::Nm;
use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Pos2};

fn scr(p: Pos2) -> Pos2 {
    pos2(p.x * 10.0, p.y * 10.0)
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
            pcb_ui(ui, pcb, st);
        });
    });
}

fn drag(ctx: &egui::Context, pcb: &mut Pcb, st: &mut PcbState, from: Pos2, to: Pos2) {
    frame(ctx, pcb, st, vec![Event::PointerMoved(from)]);
    frame(ctx, pcb, st, vec![press(from, true)]);
    for i in 1..=4 {
        let t = from + (to - from) * (i as f32 / 4.0);
        frame(ctx, pcb, st, vec![Event::PointerMoved(t)]);
    }
    frame(ctx, pcb, st, vec![press(to, false)]);
}

/// A 60 x 40 mm board with one string "AB" 2 mm high anchored by its top-left corner at (20, 20). The view is 10
/// px per mm with the board origin at the top left of the canvas.
fn board() -> (Pcb, PcbState) {
    let mut pcb = Pcb {
        board_w: Nm::from_mm(60.0),
        board_h: Nm::from_mm(40.0),
        ..Pcb::default()
    };
    let style = TextStyle {
        align: TbAlign::Left,
        valign: TbVAlign::Top,
        ..TextStyle::default()
    };
    pcb.texts.push(PcbText {
        locked: false,
        rot_deg: 0.0,
        layer: Layer::TopOverlay,
        pos: [Nm::from_mm(20.0); 2],
        text: "AB".into(),
        height: Nm::from_mm(2.0),
        style: Some(style),
    });
    let mut st = PcbState::new();
    st.zoom = 10.0;
    st.offset = vec2(0.0, 0.0);
    st.fit = crate::sheet::Fit::None;
    st.sel = PcbSel::Text(0);
    (pcb, st)
}

#[test]
fn the_corner_handle_scales_a_string_with_its_anchor_fixed_in_one_undo_step() {
    let (mut pcb, mut st) = board();
    let ctx = egui::Context::default();
    frame(&ctx, &mut pcb, &mut st, vec![]);
    let (corners, anchor, h) = text_style::text_frame(&pcb, PcbSel::Text(0)).expect("a string frame");
    assert_eq!(h, 2.0);
    let handle = crate::canvas::text_handle::handle_point(corners, anchor);
    assert!(
        handle.x > 20.0 && handle.y > 20.0,
        "the handle is bottom right of a top-left anchor: {handle:?}"
    );
    let undo = st.undo.len();
    let to = anchor + (handle - anchor) * 1.51;
    drag(&ctx, &mut pcb, &mut st, scr(handle), scr(to));
    assert!(
        (pcb.texts[0].height.mm() - 3.0).abs() < 1e-4,
        "1.51 x 2 mm snaps to 3.0 mm (0.05 mm steps): {}",
        pcb.texts[0].height.mm()
    );
    assert_eq!(pcb.texts[0].pos, [Nm::from_mm(20.0); 2], "the anchor stays");
    assert_eq!(st.undo.len(), undo + 1, "one undo step for the drag");
    assert_eq!(st.sel, PcbSel::Text(0));
}

#[test]
fn the_designator_handle_sets_its_style_height() {
    let mut pcb = crate::model::demo_pcb();
    pcb.footprints[0].designator = "U1".into();
    let (corners, anchor, h) = text_style::text_frame(&pcb, PcbSel::FpDesignator(0)).expect("a designator frame");
    let d: crate::canvas::text_handle::TextResize<()> = crate::canvas::text_handle::TextResize::begin(corners, anchor, h, 0.05, ()).expect("drag");
    let handle = crate::canvas::text_handle::handle_point(corners, anchor);
    assert!(text_style::set_text_height(
        &mut pcb,
        PcbSel::FpDesignator(0),
        d.height_at(anchor + (handle - anchor) * 2.0)
    ));
    let now = pcb.footprints[0].designator_style.as_ref().and_then(|s| s.size).expect("a size");
    assert!((now - crate::canvas::text_handle::snap_height(2.0 * h, 0.05)).abs() < 1e-5, "{now} vs {h}");
}

#[test]
fn space_turns_a_string_and_its_selection_box_turns_with_it() {
    let (mut pcb, mut st) = board();
    let upright = text_style::string_rect(&pcb.texts[0]);
    assert!(edit::rotate_selected(&mut pcb, &mut st));
    assert_eq!(pcb.texts[0].rot_deg, 270.0, "a quarter turn counter-clockwise on the screen");
    let turned = text_style::string_rect(&pcb.texts[0]);
    assert!(
        (turned.width() - upright.height()).abs() < 1e-3 && (turned.height() - upright.width()).abs() < 1e-3,
        "{upright:?} {turned:?}"
    );
    // The anchor stays the corner of the box: it turns about the anchor.
    let c = text_style::string_corners(&pcb.texts[0]);
    assert!(c[0].distance(pos2(20.0, 20.0)) < 1e-3, "{c:?}");
    // An undo step was pushed.
    assert_eq!(st.undo.len(), 1);
}
