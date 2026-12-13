//! The schematic Line tool (a polyline that can close into a polygon) and the selection of drawn lines (segment,
//! vertex handles, move, whole polyline), driven through `sheet_ui` with real egui pointer and key events.
use super::*;
use crate::model::{SchDrawing, Sheet};
use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};

const ZOOM: f32 = 2.0;

/// The screen point of sheet point (x, y): the view has no offset.
fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * ZOOM, y * ZOOM)
}

struct Rig {
    ctx: egui::Context,
    /// Seconds of the next frame: each frame is a second later, so two clicks are a double-click only when asked.
    t: f64,
    sheet: Sheet,
    st: SheetState,
}

impl Rig {
    fn new(sheet: Sheet) -> Rig {
        let mut st = SheetState::new();
        st.zoom = ZOOM;
        st.offset = vec2(0.0, 0.0);
        st.fit = Fit::None;
        let mut r = Rig {
            ctx: egui::Context::default(),
            t: 0.0,
            sheet,
            st,
        };
        r.frame(vec![]);
        r
    }

    fn frame_mods(&mut self, events: Vec<Event>, modifiers: Modifiers, dt: f64) -> egui::CursorIcon {
        self.t += dt;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            events,
            modifiers,
            time: Some(self.t),
            ..Default::default()
        };
        let (sheet, st) = (&mut self.sheet, &mut self.st);
        let out = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                sheet_ui(ui, sheet, st, "test");
            });
        });
        out.platform_output.cursor_icon
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::CursorIcon {
        self.frame_mods(events, Modifiers::NONE, 1.0)
    }

    fn button(p: Pos2, pressed: bool, button: PointerButton) -> Event {
        Event::PointerButton {
            pos: p,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// A primary click at sheet point (x, y), `dt` seconds after the last frame.
    fn click_after(&mut self, x: f32, y: f32, dt: f64) {
        let p = scr(x, y);
        self.frame_mods(vec![Event::PointerMoved(p)], Modifiers::NONE, dt);
        self.frame_mods(vec![Self::button(p, true, PointerButton::Primary)], Modifiers::NONE, 0.01);
        self.frame_mods(vec![Self::button(p, false, PointerButton::Primary)], Modifiers::NONE, 0.01);
    }

    fn click(&mut self, x: f32, y: f32) {
        self.click_after(x, y, 1.0);
    }

    /// A double-click at sheet point (x, y): two clicks a few hundredths of a second apart.
    fn double_click(&mut self, x: f32, y: f32) {
        self.click_after(x, y, 1.0);
        self.click_after(x, y, 0.02);
    }

    fn right_click(&mut self, x: f32, y: f32) {
        let p = scr(x, y);
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame_mods(vec![Self::button(p, true, PointerButton::Secondary)], Modifiers::NONE, 0.01);
        self.frame_mods(vec![Self::button(p, false, PointerButton::Secondary)], Modifiers::NONE, 0.01);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let ev = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        self.frame_mods(vec![ev], modifiers, 1.0);
    }

    /// A primary drag from sheet point `from` to `to` in four steps.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        let (a, b) = (scr(from.x, from.y), scr(to.x, to.y));
        self.frame(vec![Event::PointerMoved(a)]);
        self.frame_mods(vec![Self::button(a, true, PointerButton::Primary)], Modifiers::NONE, 0.01);
        for i in 1..=4 {
            self.frame_mods(vec![Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))], Modifiers::NONE, 0.05);
        }
        self.frame_mods(vec![Self::button(b, false, PointerButton::Primary)], Modifiers::NONE, 0.05);
    }

    fn line_tool() -> Rig {
        let mut r = Rig::new(Sheet::default());
        r.st.set_tool(Tool::Obj(ObjTool::Line));
        r
    }
}

fn points(d: &SchDrawing) -> Vec<[f32; 2]> {
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } => points.clone(),
        other => panic!("not a line: {other:?}"),
    }
}

#[test]
fn two_clicks_and_esc_make_a_plain_line_and_a_second_esc_ends_the_tool() {
    let mut r = Rig::line_tool();
    r.click(100.0, 100.0);
    r.click(150.0, 100.0);
    assert!(r.sheet.drawings.is_empty(), "nothing is placed while the line runs");
    r.key(Key::Escape, Modifiers::NONE);
    assert_eq!(r.sheet.drawings.len(), 1);
    assert!(matches!(r.sheet.drawings[0], SchDrawing::Line { .. }));
    assert_eq!(points(&r.sheet.drawings[0]), [[100.0, 100.0], [150.0, 100.0]]);
    assert_eq!(r.st.tool, Tool::Obj(ObjTool::Line), "the tool stays for the next line");
    r.key(Key::Escape, Modifiers::NONE);
    assert_eq!(r.st.tool, Tool::Select, "Esc with nothing placed ends the tool");
}

#[test]
fn three_clicks_and_a_click_on_the_start_close_an_unfilled_polygon() {
    let mut r = Rig::line_tool();
    for (x, y) in [(100.0, 100.0), (160.0, 100.0), (160.0, 140.0), (100.0, 100.0)] {
        r.click(x, y);
    }
    assert_eq!(r.sheet.drawings.len(), 1);
    let SchDrawing::Polygon { points, filled, .. } = &r.sheet.drawings[0] else {
        panic!("{:?}", r.sheet.drawings[0])
    };
    assert_eq!(points, &[[100.0, 100.0], [160.0, 100.0], [160.0, 140.0]], "the first corner is not repeated");
    assert!(!filled);
    assert!(r.st.wire.is_empty(), "the tool is ready for the next line");
    assert_eq!(r.st.sel, Sel::Drawing(0));
}

#[test]
fn a_double_click_ends_the_line_at_the_clicked_point() {
    let mut r = Rig::line_tool();
    r.click(100.0, 100.0);
    r.click(150.0, 100.0);
    r.double_click(150.0, 140.0);
    assert_eq!(r.sheet.drawings.len(), 1);
    assert_eq!(points(&r.sheet.drawings[0]), [[100.0, 100.0], [150.0, 100.0], [150.0, 140.0]]);
    assert!(matches!(r.sheet.drawings[0], SchDrawing::Line { .. }));
}

#[test]
fn a_right_click_ends_the_line_and_a_single_point_is_dropped() {
    let mut r = Rig::line_tool();
    r.click(100.0, 100.0);
    r.key(Key::Escape, Modifiers::NONE);
    assert!(r.sheet.drawings.is_empty(), "one point makes no line");
    r.click(100.0, 100.0);
    r.click(120.0, 80.0);
    r.right_click(200.0, 200.0);
    assert_eq!(points(&r.sheet.drawings[0]), [[100.0, 100.0], [120.0, 80.0]]);
}

#[test]
fn backspace_takes_the_last_corner_back_and_deletes_nothing() {
    let mut sheet = Sheet::default();
    sheet.drawings.push(SchDrawing::Line {
        points: vec![[0.0, 0.0], [10.0, 0.0]],
        width: 1.0,
        color: None,
        ext: Default::default(),
    });
    let mut r = Rig::new(sheet);
    r.st.set_tool(Tool::Obj(ObjTool::Line));
    r.st.sel = Sel::Drawing(0);
    r.click(100.0, 100.0);
    r.click(150.0, 100.0);
    r.click(150.0, 150.0);
    assert!(!edit::delete_selected(&mut r.sheet, &mut r.st));
    assert_eq!(r.st.wire, [pos2(100.0, 100.0), pos2(150.0, 100.0)]);
    assert_eq!(r.sheet.drawings.len(), 1, "the selected line is not deleted while drawing");
    r.key(Key::Escape, Modifiers::NONE);
    assert_eq!(points(&r.sheet.drawings[1]), [[100.0, 100.0], [150.0, 100.0]]);
}

#[test]
fn shift_space_sets_the_90_degree_mode_and_space_flips_its_corner() {
    let mut r = Rig::line_tool();
    r.frame(vec![Event::PointerMoved(scr(50.0, 50.0))]);
    r.key(Key::Space, Modifiers::SHIFT);
    assert_eq!(r.st.line_corners, crate::route::CornerStyle::Orthogonal90);
    r.click(100.0, 100.0);
    r.click(150.0, 130.0);
    assert_eq!(r.st.wire, [pos2(100.0, 100.0), pos2(150.0, 100.0), pos2(150.0, 130.0)], "x first, then y");
    r.key(Key::Space, Modifiers::NONE);
    r.click(180.0, 160.0);
    assert_eq!(r.st.wire[3..], [pos2(150.0, 160.0), pos2(180.0, 160.0)], "flipped: y first");
}

// ---------------------------------------------------------------- selecting drawn lines

fn line(pts: &[[f32; 2]]) -> SchDrawing {
    SchDrawing::Line {
        points: pts.to_vec(),
        width: 1.0,
        color: None,
        ext: Default::default(),
    }
}

/// A three-point line from (100, 100) right to (160, 100), then down to (160, 140).
fn bent_line() -> Rig {
    let mut sheet = Sheet::default();
    sheet.drawings.push(line(&[[100.0, 100.0], [160.0, 100.0], [160.0, 140.0]]));
    Rig::new(sheet)
}

#[test]
fn a_click_selects_the_segment_under_the_cursor() {
    let mut r = bent_line();
    r.click(130.0, 100.0);
    assert_eq!((r.st.sel, r.st.wire_seg), (Sel::Drawing(0), Some(0)));
    r.click(160.0, 120.0);
    assert_eq!((r.st.sel, r.st.wire_seg), (Sel::Drawing(0), Some(1)));
    assert_eq!(selection::drawing_segment(&r.sheet, &r.st), Some((0, 1)));
    // A click far from the line (inside its bounding box) selects nothing: the line is picked along its path only.
    r.click(120.0, 130.0);
    assert_eq!(r.st.sel, Sel::None);
}

#[test]
fn dragging_a_vertex_handle_moves_only_that_vertex_in_one_undo_step() {
    let mut r = bent_line();
    r.click(130.0, 100.0);
    // Over the corner handle the cursor is a resize one, over the segment the move cursor.
    let on_handle = r.frame(vec![Event::PointerMoved(scr(160.0, 100.0))]);
    assert_ne!(on_handle, egui::CursorIcon::Default);
    assert_ne!(on_handle, egui::CursorIcon::Move);
    assert_eq!(r.frame(vec![Event::PointerMoved(scr(130.0, 100.0))]), egui::CursorIcon::Move);
    let undo = r.st.undo.len();
    r.drag(pos2(160.0, 100.0), pos2(170.0, 90.0));
    assert_eq!(
        points(&r.sheet.drawings[0]),
        [[100.0, 100.0], [170.0, 90.0], [160.0, 140.0]],
        "no elbows: a drawn line goes anywhere"
    );
    assert_eq!(r.st.undo.len(), undo + 1);
    assert!(edit::undo(&mut r.sheet, &mut r.st));
    assert_eq!(points(&r.sheet.drawings[0])[1], [160.0, 100.0]);
}

#[test]
fn dragging_the_segment_body_moves_the_whole_line() {
    let mut r = bent_line();
    r.click(130.0, 100.0);
    r.drag(pos2(130.0, 100.0), pos2(130.0, 120.0));
    assert_eq!(points(&r.sheet.drawings[0]), [[100.0, 120.0], [160.0, 120.0], [160.0, 160.0]]);
}

#[test]
fn a_double_click_or_tab_takes_the_whole_polyline_and_its_chain() {
    let mut r = bent_line();
    r.sheet.drawings.push(line(&[[160.0, 140.0], [200.0, 140.0]]));
    r.sheet.drawings.push(line(&[[300.0, 300.0], [320.0, 300.0]]));
    r.double_click(130.0, 100.0);
    assert_eq!(r.st.wire_seg, None);
    assert_eq!(r.st.sel, Sel::Drawing(0));
    let mut got = selection::current(&r.st);
    got.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(got, [Sel::Drawing(0), Sel::Drawing(1)], "the line and the one chained to its end");
    // The multi-selection Properties take the chain as one kind.
    assert_eq!(props_multi::kind_counts(&r.sheet, &selection::current(&r.st)), [("Drawing Objects", 2)]);
    // Tab from a picked segment: the whole line first.
    r.click(130.0, 100.0);
    assert_eq!(r.st.wire_seg, Some(0));
    assert!(select_connected::press(&r.sheet, &mut r.st));
    assert_eq!(r.st.wire_seg, None);
    assert!(selection::current(&r.st).contains(&Sel::Drawing(1)));
}

#[test]
fn delete_on_a_segment_splits_the_line_and_opens_a_polygon() {
    let mut sheet = Sheet::default();
    sheet.drawings.push(line(&[[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [100.0, 50.0]]));
    let mut r = Rig::new(sheet);
    r.click(50.0, 25.0);
    assert_eq!(r.st.wire_seg, Some(1));
    assert!(edit::delete_selected(&mut r.sheet, &mut r.st));
    let pieces: Vec<_> = r.sheet.drawings.iter().map(points).collect();
    assert_eq!(pieces, [vec![[0.0, 0.0], [50.0, 0.0]], vec![[50.0, 50.0], [100.0, 50.0]]]);

    let mut sheet = Sheet::default();
    sheet.drawings.push(SchDrawing::Polygon {
        points: vec![[0.0, 0.0], [60.0, 0.0], [60.0, 40.0]],
        filled: false,
        width: 1.0,
        color: None,
        ext: Default::default(),
    });
    let mut r = Rig::new(sheet);
    // The closing segment, from the last corner back to the first.
    r.click(30.0, 20.0);
    assert_eq!((r.st.sel, r.st.wire_seg), (Sel::Drawing(0), Some(2)));
    assert!(edit::delete_selected(&mut r.sheet, &mut r.st));
    assert_eq!(r.sheet.drawings.len(), 1);
    assert!(matches!(r.sheet.drawings[0], SchDrawing::Line { .. }), "the polygon opens into a line");
    assert_eq!(points(&r.sheet.drawings[0]), [[0.0, 0.0], [60.0, 0.0], [60.0, 40.0]]);
}

#[test]
fn a_polygon_shows_handles_on_its_vertices_and_drags_one() {
    let mut sheet = Sheet::default();
    sheet.drawings.push(SchDrawing::Polygon {
        points: vec![[100.0, 100.0], [160.0, 100.0], [160.0, 140.0]],
        filled: true,
        width: 1.0,
        color: None,
        ext: Default::default(),
    });
    let mut r = Rig::new(sheet);
    r.click(150.0, 110.0);
    assert_eq!(
        (r.st.sel, r.st.wire_seg),
        (Sel::Drawing(0), None),
        "a click inside a filled polygon takes it whole"
    );
    r.drag(pos2(160.0, 140.0), pos2(180.0, 150.0));
    assert_eq!(points(&r.sheet.drawings[0])[2], [180.0, 150.0]);
    assert!(matches!(r.sheet.drawings[0], SchDrawing::Polygon { filled: true, .. }));
}
