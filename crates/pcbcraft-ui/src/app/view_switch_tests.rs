//! The board view switcher driven through whole app frames with real key events: 1 activates the tab of
//! the assembly that holds the board, 3 and 2 there go back to that board in 3D and 2D, and a second
//! round builds no meshes again (each tab keeps its own scene; the board meshes are shared).
use super::*;
use crate::pcb::view_switch::{self, BoardView};
use eframe::egui::{self, Event, Key, Modifiers};

fn frame(app: &mut WorkbenchApp, ctx: &egui::Context, events: Vec<Event>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| app.draw_window(ctx));
}

fn press(app: &mut WorkbenchApp, ctx: &egui::Context, key: Key) {
    let ev = |pressed| Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![ev(true), ev(false)]);
    // The action of the key runs at the end of its frame; one more frame draws the tab it chose.
    frame(app, ctx, vec![]);
}

/// The demo workspace with its assembly (DemoBoard and Sensor_V2), DemoBoard open in 2D.
fn app_with_assembly() -> (WorkbenchApp, u64, u64) {
    let mut app = WorkbenchApp::new_headless();
    app.ws = crate::model::demo_workspace();
    let asm = crate::project::assembly_ops::demo_assembly(&mut app.ws).expect("demo assembly");
    let board = app
        .ws
        .projects
        .iter()
        .flat_map(|p| p.docs.iter())
        .find(|d| d.name == "DemoBoard.PcbDoc")
        .unwrap()
        .id;
    app.open_doc(board);
    app.state(board).pcb.view3d = false;
    (app, board, asm)
}

/// Where the user is: the active tab and, for a board, its view.
fn where_(app: &WorkbenchApp, board: u64, asm: u64) -> BoardView {
    match app.active {
        Some(a) if a == asm => BoardView::Assembly,
        Some(b) if b == board => view_switch::current(&app.states[&board].pcb),
        other => panic!("unexpected active document {other:?}"),
    }
}

#[test]
fn keys_one_three_two_one_switch_between_the_board_and_its_assembly() {
    let (mut app, board, asm) = app_with_assembly();
    let ctx = egui::Context::default();
    crate::ui_kit::setup_fonts(&ctx);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(where_(&app, board, asm), BoardView::TwoD);
    press(&mut app, &ctx, Key::Num1);
    assert_eq!(where_(&app, board, asm), BoardView::Assembly, "1 activates the assembly's tab");
    assert!(app.tabs.contains(&asm) && app.tabs.contains(&board), "one tab each, no copy");
    assert_eq!(app.states[&asm].pcb.asm_from, Some(board));
    press(&mut app, &ctx, Key::Num3);
    assert_eq!(where_(&app, board, asm), BoardView::ThreeD, "3 in the assembly goes back to the board in 3D");
    press(&mut app, &ctx, Key::Num2);
    assert_eq!(where_(&app, board, asm), BoardView::TwoD);
    press(&mut app, &ctx, Key::Num1);
    assert_eq!(where_(&app, board, asm), BoardView::Assembly);
    press(&mut app, &ctx, Key::Num2);
    assert_eq!(where_(&app, board, asm), BoardView::TwoD, "2 in the assembly goes back to the board in 2D");
    press(&mut app, &ctx, Key::Num3);
    assert_eq!(where_(&app, board, asm), BoardView::ThreeD);

    // A second round: no board meshes built again, and the assembly's scene is not rebuilt.
    let builds = crate::mesh3d::board_cache::builds();
    let asm_parts = app.states[&asm].pcb.asm.parts.len();
    assert!(asm_parts > 0, "the assembly scene was built");
    for k in [Key::Num1, Key::Num3, Key::Num1, Key::Num2, Key::Num1, Key::Num3] {
        press(&mut app, &ctx, k);
    }
    assert_eq!(where_(&app, board, asm), BoardView::ThreeD);
    assert_eq!(crate::mesh3d::board_cache::builds(), builds, "switching builds nothing");
}

#[test]
fn an_assembly_opened_directly_goes_back_to_its_first_board() {
    let (mut app, board, asm) = app_with_assembly();
    let ctx = egui::Context::default();
    crate::ui_kit::setup_fonts(&ctx);
    app.open_doc(asm);
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Num3);
    assert_eq!(app.active, Some(board), "the first board item of the assembly");
    assert!(app.states[&board].pcb.view3d);
}

#[test]
fn the_menu_and_shortcut_commands_use_the_switcher() {
    let (mut app, board, asm) = app_with_assembly();
    let ctx = egui::Context::default();
    crate::ui_kit::setup_fonts(&ctx);
    frame(&mut app, &ctx, vec![]);
    app.run(Action::SwitchView(None, BoardView::Assembly), &ctx);
    assert_eq!(app.active, Some(asm));
    app.run(Action::View3d(true), &ctx);
    assert_eq!(
        where_(&app, board, asm),
        BoardView::ThreeD,
        "3D Layout Mode from the assembly goes back to the board"
    );
}
