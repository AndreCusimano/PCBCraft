//! Placing a test point (`model::test_point`) on a sheet, driven through `sheet_ui` with real egui pointer events: it
//! is a part, "TP?" until annotated, its pin joins a wire like any pin, and its texts sit beside its body.
use super::geom::world_bbox;
use super::*;
use crate::model::test_point::TEST_POINT;
use crate::model::Sheet;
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

fn click(ctx: &egui::Context, sheet: &mut Sheet, st: &mut SheetState, p: Pos2) {
    frame(ctx, sheet, st, vec![Event::PointerMoved(p)]);
    frame(ctx, sheet, st, vec![press(p, true)]);
    frame(ctx, sheet, st, vec![press(p, false)]);
    frame(ctx, sheet, st, vec![]);
}

fn state() -> SheetState {
    let mut st = SheetState::new();
    st.zoom = ZOOM;
    st.offset = vec2(0.0, 0.0);
    st.fit = Fit::None;
    st
}

#[test]
fn a_placed_test_point_is_a_numbered_tp_part() {
    let mut sheet = Sheet::default();
    let mut st = state();
    st.set_tool(Tool::Place(TEST_POINT));
    let ctx = egui::Context::default();
    frame(&ctx, &mut sheet, &mut st, vec![]);
    click(&ctx, &mut sheet, &mut st, scr(140.0, 100.0));
    assert_eq!(sheet.parts.len(), 1, "one click places one test point");
    let p = &sheet.parts[0];
    assert_eq!(p.symbol, TEST_POINT);
    assert_eq!(p.pos, [140.0, 100.0]);
    assert_eq!(p.designator, "TP1", "numbered when placed, like every part");
    assert_eq!(p.value, "", "no net yet: no name");
    assert!(!sheet.is_power(p), "a part, not a power port");
    assert_eq!(sheet.prefix_of(p), "TP");
    assert_eq!(st.sel, Sel::Part(0));
    assert!(!p.hide_designator, "the designator is shown");
    assert!(p.hide_comment, "the net name (its comment) is hidden by default");
    assert_eq!(part_text::designator_text(p).as_deref(), Some("TP1"));
    // Once on a net the name is there, but not drawn.
    let named = Part {
        value: "SIG".into(),
        ..p.clone()
    };
    assert!(part_text::comment_lines(&named).is_empty());
    // The next one takes the next number.
    click(&ctx, &mut sheet, &mut st, scr(200.0, 100.0));
    assert_eq!(sheet.parts[1].designator, "TP2");
    // Its pin is the connection point at its origin: a wire ending there is on it.
    let pins = pins_world(&sheet, &sheet.parts[0]);
    assert_eq!(pins, vec![pos2(140.0, 100.0)]);
}

#[test]
fn the_designator_and_net_name_of_a_test_point_sit_beside_its_body() {
    let mut sheet = Sheet {
        parts: vec![Part {
            symbol: TEST_POINT.into(),
            pos: [140.0, 100.0],
            designator: "TP?".into(),
            value: "SIG".into(),
            ..Default::default()
        }],
        ..Sheet::default()
    };
    sheet.ensure_defs();
    let bb = world_bbox(&sheet, &sheet.parts[0]);
    let des = part_text::default_spot(&sheet, 0, part_text::PartTextKind::Designator).unwrap();
    let com = part_text::default_spot(&sheet, 0, part_text::PartTextKind::Comment).unwrap();
    assert!(des.at[0] > bb.max.x && com.at[0] > bb.max.x, "both on the right of the body");
    assert!(des.at[1] < com.at[1], "the designator above the net name");
    assert!(com.at[1] < 100.0, "the net name stays above the pin's tip, clear of a wire from below");
}

#[test]
fn a_placed_resistor_still_shows_its_comment() {
    let mut sheet = Sheet::default();
    let mut st = state();
    st.set_tool(Tool::Place("Resistor"));
    let ctx = egui::Context::default();
    frame(&ctx, &mut sheet, &mut st, vec![]);
    click(&ctx, &mut sheet, &mut st, scr(140.0, 100.0));
    assert_eq!(sheet.parts.len(), 1);
    assert!(!sheet.parts[0].hide_comment && !sheet.parts[0].hide_designator);
}

#[test]
fn a_test_point_saved_before_keeps_its_shown_net_name() {
    // Parts written before the default have no `hide_comment` key: they keep showing the net name.
    let p = Part {
        symbol: TEST_POINT.into(),
        designator: "TP1".into(),
        value: "SIG".into(),
        ..Default::default()
    };
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("hide_comment"), "{json}");
    assert!(!serde_json::from_str::<Part>(&json).unwrap().hide_comment);
}
