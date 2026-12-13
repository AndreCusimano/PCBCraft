//! The size handle of a selected schematic text and the turn of a net label, driven through `sheet_ui` with real
//! egui pointer events (as `app/rooms_ui_tests.rs` drives the board).
use super::*;
use crate::model::{NetLabel, SchText, Sheet, TbAlign, TbVAlign, TextStyle};
use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Pos2};

const ZOOM: f32 = 2.0;

fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * ZOOM, y * ZOOM)
}

fn press(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn frame(ctx: &egui::Context, sheet: &mut Sheet, st: &mut SheetState, events: Vec<Event>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            sheet_ui(ui, sheet, st, "test");
        });
    });
}

fn drag(ctx: &egui::Context, sheet: &mut Sheet, st: &mut SheetState, from: Pos2, to: Pos2) {
    frame(ctx, sheet, st, vec![Event::PointerMoved(from)]);
    frame(ctx, sheet, st, vec![press(from, true)]);
    for i in 1..=4 {
        let t = from + (to - from) * (i as f32 / 4.0);
        frame(ctx, sheet, st, vec![Event::PointerMoved(t)]);
    }
    frame(ctx, sheet, st, vec![press(to, false)]);
}

fn state() -> SheetState {
    let mut st = SheetState::new();
    st.zoom = ZOOM;
    st.offset = vec2(0.0, 0.0);
    st.fit = Fit::None;
    st
}

#[test]
fn the_corner_handle_scales_a_text_with_its_anchor_fixed_in_one_undo_step() {
    // "ABCD" at size 10, anchored at its top-left corner on (100, 100): its box reaches to (122, 110).
    let style = TextStyle {
        align: TbAlign::Left,
        valign: TbVAlign::Top,
        ..TextStyle::default()
    };
    let mut sheet = Sheet {
        texts: vec![SchText {
            locked: false,
            pos: [100.0, 100.0],
            text: "ABCD".into(),
            size: 10.0,
            rot: 0,
            style: Some(style),
        }],
        ..Sheet::default()
    };
    let mut st = state();
    st.sel = Sel::Text(0);
    let ctx = egui::Context::default();
    frame(&ctx, &mut sheet, &mut st, vec![]);
    let (corners, anchor) = selection::text_outline(&sheet, Sel::Text(0)).expect("a text outline");
    let handle = crate::canvas::text_handle::handle_point(corners, anchor);
    assert!(handle.distance(pos2(122.0, 110.0)) < 1e-3, "{handle:?}");
    let undo = st.undo.len();
    // Twice as far from the anchor (plus a little, which snaps away): twice the height.
    let to = anchor + (handle - anchor) * 2.03;
    drag(&ctx, &mut sheet, &mut st, scr(handle.x, handle.y), scr(to.x, to.y));
    assert_eq!(sheet.texts[0].size, 20.0, "the height doubles, on whole sheet units");
    assert_eq!(sheet.texts[0].pos, [100.0, 100.0], "the anchor stays");
    assert_eq!(st.undo.len(), undo + 1, "one undo step for the drag");
    assert_eq!(st.sel, Sel::Text(0), "the text stays selected");
}

#[test]
fn a_net_label_has_no_size_handle_and_its_hotspot_is_the_connection_point() {
    let mut sheet = Sheet {
        labels: vec![NetLabel {
            locked: false,
            rot: 0,
            pos: [100.0, 100.0],
            text: "VCC".into(),
            style: Some(TextStyle::default()),
        }],
        ..Sheet::default()
    };
    let mut st = state();
    st.sel = Sel::Label(0);
    let ctx = egui::Context::default();
    frame(&ctx, &mut sheet, &mut st, vec![]);
    let (corners, anchor) = selection::text_outline(&sheet, Sel::Label(0)).expect("a label outline");
    assert_eq!(anchor, pos2(100.0, 100.0), "the hotspot is the connection point, on the grid");
    let handle = crate::canvas::text_handle::handle_point(corners, anchor);
    assert!(!super::text_handle_at(&sheet, &st, handle, 6.0), "a label's box corner is not a size handle");
    assert_eq!(sheet.labels[0].style.as_ref().and_then(|s| s.size), None, "the style is untouched");
    assert_eq!(sheet.labels[0].pos, [100.0, 100.0], "the connection point stays");
}

#[test]
fn a_turned_net_label_reads_upwards_beside_its_point_which_stays_on_the_wire() {
    let mut l = NetLabel {
        locked: false,
        rot: 0,
        pos: [100.0, 100.0],
        text: "DATA".into(),
        style: None,
    };
    let flat = geom::label_rect(&l);
    l.rot = 1;
    let up = geom::label_rect(&l);
    // Upright the box is wide; turned a quarter it is tall, on the left of the point and above it.
    assert!(flat.width() > flat.height() && up.height() > up.width(), "{flat:?} {up:?}");
    assert!(up.max.x <= 100.0 && up.max.y <= 100.0, "left of and above the point: {up:?}");
    // Space turns a selected label about its point.
    let mut sheet = Sheet {
        labels: vec![l.clone()],
        ..Sheet::default()
    };
    let mut st = state();
    st.sel = Sel::Label(0);
    assert!(edit::rotate_selected(&mut sheet, &mut st));
    assert_eq!(sheet.labels[0].pos, [100.0, 100.0], "the connection point does not move");
    assert_ne!(sheet.labels[0].rot, 1);
    // The selection box is the turned box, around the turned text.
    sheet.labels[0].rot = 1;
    let (corners, _) = selection::text_outline(&sheet, Sel::Label(0)).expect("outline");
    let bb = Rect::from_points(&corners);
    assert!(
        (bb.width() - up.width()).abs() < 1e-3 && (bb.height() - up.height()).abs() < 1e-3,
        "{bb:?} {up:?}"
    );
    // Every turn keeps the box one unit off the point, on a side of it.
    for rot in 0..4 {
        let mut x = l.clone();
        x.rot = rot;
        assert!(
            !geom::label_rect(&x).contains(pos2(100.0, 100.0)) || rot == 0,
            "rot {rot}: the text does not cover its point"
        );
    }
}
