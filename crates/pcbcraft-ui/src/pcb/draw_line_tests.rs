//! The board Line tool (a polyline that closes into a polygon) and the filled closed shapes on copper (fill and solid
//! region), driven through `pcb_ui` with real egui pointer and key events.
use super::{PcbSel, PcbState, PcbTool};
use crate::model::{BoardShapeKind, Layer, Pcb};
use crate::units::{Nm, Pt};
use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};

/// 10 px per mm, the board origin at the canvas origin.
fn scr(x: f32, y: f32) -> Pos2 {
    pos2(x * 10.0, y * 10.0)
}

fn mm(p: Pt) -> (f32, f32) {
    (p[0].mm(), p[1].mm())
}

struct Rig {
    ctx: egui::Context,
    t: f64,
    pcb: Pcb,
    st: PcbState,
}

impl Rig {
    fn new() -> Rig {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(60.0),
            board_h: Nm::from_mm(40.0),
            ..Pcb::default()
        };
        pcb.grid = Nm::from_mm(1.0);
        let mut st = PcbState::new();
        st.zoom = 10.0;
        st.offset = vec2(0.0, 0.0);
        st.fit = crate::sheet::Fit::None;
        let mut r = Rig {
            ctx: egui::Context::default(),
            t: 0.0,
            pcb,
            st,
        };
        r.frame(vec![], Modifiers::NONE, 1.0);
        r
    }

    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers, dt: f64) {
        self.t += dt;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            events,
            modifiers,
            time: Some(self.t),
            ..Default::default()
        };
        let (pcb, st) = (&mut self.pcb, &mut self.st);
        let _ = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                crate::pcb::pcb_ui(ui, pcb, st);
            });
        });
    }

    fn click_after(&mut self, x: f32, y: f32, dt: f64, button: PointerButton) {
        let p = scr(x, y);
        self.frame(vec![Event::PointerMoved(p)], Modifiers::NONE, dt);
        for pressed in [true, false] {
            self.frame(
                vec![Event::PointerButton {
                    pos: p,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
                Modifiers::NONE,
                0.01,
            );
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        self.click_after(x, y, 1.0, PointerButton::Primary);
    }

    fn double_click(&mut self, x: f32, y: f32) {
        self.click_after(x, y, 1.0, PointerButton::Primary);
        self.click_after(x, y, 0.02, PointerButton::Primary);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            modifiers,
            1.0,
        );
    }

    fn line_tool(layer: Layer) -> Rig {
        let mut r = Rig::new();
        r.st.layer = layer;
        r.st.set_tool(PcbTool::Line);
        r
    }
}

#[test]
fn two_clicks_and_esc_make_one_line_and_esc_again_ends_the_tool() {
    let mut r = Rig::line_tool(Layer::TopOverlay);
    r.click(10.0, 10.0);
    r.click(20.0, 10.0);
    assert!(r.pcb.lines.is_empty(), "nothing is placed while the line runs");
    let undo = r.st.undo.len();
    r.key(Key::Escape, Modifiers::NONE);
    assert_eq!(r.pcb.lines.len(), 1);
    assert_eq!((mm(r.pcb.lines[0].a), mm(r.pcb.lines[0].b)), ((10.0, 10.0), (20.0, 10.0)));
    assert_eq!(r.pcb.lines[0].layer, Layer::TopOverlay);
    assert_eq!(r.st.undo.len(), undo + 1);
    assert_eq!(r.st.tool, PcbTool::Line);
    r.key(Key::Escape, Modifiers::NONE);
    assert_eq!(r.st.tool, PcbTool::Select);
}

#[test]
fn a_double_click_ends_a_chained_line_in_one_undo_step() {
    let mut r = Rig::line_tool(Layer::TopOverlay);
    let undo = r.st.undo.len();
    r.click(10.0, 10.0);
    r.click(20.0, 10.0);
    r.double_click(20.0, 20.0);
    let ends: Vec<_> = r.pcb.lines.iter().map(|l| (mm(l.a), mm(l.b))).collect();
    assert_eq!(
        ends,
        [((10.0, 10.0), (20.0, 10.0)), ((20.0, 10.0), (20.0, 20.0))],
        "two segments chained end to end"
    );
    assert_eq!(r.st.undo.len(), undo + 1, "one undo step for the whole line");
    assert!(r.st.route.is_empty());
}

#[test]
fn a_click_on_the_first_corner_closes_a_polygon_on_the_current_layer() {
    let mut r = Rig::line_tool(Layer::Mechanical(2));
    for (x, y) in [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 10.0)] {
        r.click(x, y);
    }
    assert!(r.pcb.lines.is_empty());
    assert_eq!(r.pcb.graphics.len(), 1);
    let g = &r.pcb.graphics[0];
    assert_eq!(g.layer, Layer::Mechanical(2));
    let BoardShapeKind::Polygon { points, filled } = &g.shape else {
        panic!("{:?}", g.shape)
    };
    assert_eq!(points.iter().map(|q| mm(*q)).collect::<Vec<_>>(), [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)]);
    assert!(!filled);
    assert_eq!(r.st.sel, PcbSel::Graphic(0));
}

#[test]
fn backspace_takes_back_the_last_corner_and_shift_space_sets_90_degrees() {
    let mut r = Rig::line_tool(Layer::TopOverlay);
    r.frame(vec![Event::PointerMoved(scr(5.0, 5.0))], Modifiers::NONE, 1.0);
    r.key(Key::Space, Modifiers::SHIFT);
    assert_eq!(r.st.line_corners, crate::route::CornerStyle::Orthogonal90);
    r.click(10.0, 10.0);
    r.click(20.0, 15.0);
    assert_eq!(r.st.route, [pos2(10.0, 10.0), pos2(20.0, 10.0), pos2(20.0, 15.0)], "the 90 degree corner");
    assert!(!super::delete_selected(&mut r.pcb, &mut r.st));
    assert_eq!(r.st.route.len(), 2, "the last corner is taken back");
}

// ---------------------------------------------------------------- filled shapes on copper

fn pt(x: f32, y: f32) -> Pt {
    [Nm::from_mm_f32(x), Nm::from_mm_f32(y)]
}

fn graphic(layer: Layer, shape: BoardShapeKind) -> crate::model::BoardGraphic {
    crate::model::BoardGraphic {
        locked: false,
        layer,
        width: Nm::from_mm(0.2),
        shape,
    }
}

#[test]
fn a_closed_line_filled_on_copper_becomes_a_solid_region_in_the_same_step() {
    let mut r = Rig::line_tool(Layer::Top);
    for (x, y) in [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 10.0)] {
        r.click(x, y);
    }
    assert_eq!(r.st.sel, PcbSel::Graphic(0), "closed on copper: an unfilled polygon first");
    // Properties > Filled (what `panels` runs after the edit).
    let BoardShapeKind::Polygon { filled, .. } = &mut r.pcb.graphics[0].shape else {
        panic!()
    };
    *filled = true;
    assert!(super::obj_shapes::copper_of_filled_selection(&mut r.pcb, &mut r.st));
    assert!(r.pcb.graphics.is_empty());
    assert_eq!(r.pcb.regions.len(), 1);
    let reg = &r.pcb.regions[0];
    assert_eq!(reg.layer, Layer::Top);
    assert_eq!(reg.net, crate::model::NetId::NONE, "on no net until Properties sets one");
    assert_eq!(
        reg.outline.iter().map(|q| mm(*q)).collect::<Vec<_>>(),
        [(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)]
    );
    assert_eq!(r.st.sel, PcbSel::Region(0), "the region is selected");
}

#[test]
fn a_filled_rectangle_on_copper_is_a_fill_and_a_round_one_a_region() {
    let mut pcb = Pcb::default();
    let rect = |r: f32| BoardShapeKind::Rect {
        min: pt(0.0, 0.0),
        max: pt(10.0, 5.0),
        filled: true,
        r: Nm::from_mm_f32(r),
    };
    pcb.graphics.push(graphic(Layer::Mechanical(1), rect(0.0)));
    pcb.graphics.push(graphic(Layer::Top, rect(0.0)));
    pcb.graphics.push(graphic(Layer::Bottom, rect(1.0)));
    pcb.graphics.push(graphic(
        Layer::Top,
        BoardShapeKind::Circle {
            c: pt(30.0, 30.0),
            r: Nm::from_mm(2.0),
            filled: false,
        },
    ));
    let mut st = PcbState::new();
    st.sel = PcbSel::Graphic(1);
    st.multi = (0..4).map(PcbSel::Graphic).collect();
    assert!(super::obj_shapes::copper_of_filled_selection(&mut pcb, &mut st));
    assert_eq!(pcb.graphics.len(), 2, "the mechanical rectangle and the unfilled circle stay graphics");
    assert_eq!(pcb.fills.len(), 1);
    assert_eq!(
        (pcb.fills[0].layer, mm(pcb.fills[0].min), mm(pcb.fills[0].max)),
        (Layer::Top, (0.0, 0.0), (10.0, 5.0))
    );
    assert_eq!(pcb.regions.len(), 1, "the rounded one is a region of its outline");
    assert_eq!(pcb.regions[0].layer, Layer::Bottom);
    assert!(pcb.regions[0].outline.len() > 4, "its corners are rounded");
    assert_eq!(st.sel, PcbSel::Fill(0));
    assert_eq!(
        st.multi,
        [PcbSel::Graphic(0), PcbSel::Fill(0), PcbSel::Region(0), PcbSel::Graphic(1)],
        "the selection follows"
    );
    assert!(!super::obj_shapes::copper_of_filled_selection(&mut pcb, &mut st), "nothing more to convert");
}

#[test]
fn a_board_rectangle_radius_round_trips() {
    let mut shape = BoardShapeKind::Rect {
        min: pt(0.0, 0.0),
        max: pt(10.0, 6.0),
        filled: false,
        r: Nm::ZERO,
    };
    assert_eq!(shape.outline_mm().0.len(), 4);
    if let BoardShapeKind::Rect { r, .. } = &mut shape {
        *r = Nm::from_mm(2.0);
    }
    assert!(shape.outline_mm().0.len() > 4, "round corners");
    if let BoardShapeKind::Rect { r, .. } = &mut shape {
        *r = Nm::ZERO;
    }
    assert_eq!(
        shape,
        BoardShapeKind::Rect {
            min: pt(0.0, 0.0),
            max: pt(10.0, 6.0),
            filled: false,
            r: Nm::ZERO
        }
    );
    assert_eq!(shape.outline_mm().0.len(), 4);
}

#[test]
fn a_double_click_on_a_board_line_selects_its_chain() {
    let mut r = Rig::line_tool(Layer::TopOverlay);
    r.click(10.0, 10.0);
    r.click(20.0, 10.0);
    r.double_click(20.0, 20.0);
    r.pcb.lines.push(crate::model::BoardLine {
        locked: false,
        layer: Layer::TopOverlay,
        a: pt(40.0, 30.0),
        b: pt(50.0, 30.0),
        width: Nm::from_mm(0.2),
    });
    r.st.set_tool(PcbTool::Select);
    r.click(15.0, 10.0);
    assert_eq!(super::selection::selected(&r.st), [PcbSel::Line(0)]);
    r.double_click(15.0, 10.0);
    let mut got = super::selection::selected(&r.st);
    got.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(got, [PcbSel::Line(0), PcbSel::Line(1)], "the chained segment, not the far line");
}
