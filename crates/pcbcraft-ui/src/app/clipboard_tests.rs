//! Copy and Cut put text on the system clipboard as well: on macOS the window system turns Cmd+V into a paste
//! event only when the system clipboard holds text, so without it the paste key would never reach the board or
//! the schematic (`edit_ui::mark_system_clipboard`).
use super::*;
use crate::model::DocKind;
use crate::pcb::PcbSel;
use eframe::egui;

fn copied_text(ctx: &egui::Context) -> Option<String> {
    ctx.output(|o| {
        o.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
    })
}

/// The headless app on the component-sheet demo, with the document named `name` open.
fn app_on(name: &str) -> (WorkbenchApp, u64) {
    let mut ws = start_page::empty_workspace();
    demo_component_sheets(&mut ws);
    let mut app = WorkbenchApp::new_headless();
    app.ws = ws;
    let id = app.ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.name == name).expect("doc").id;
    app.open_doc(id);
    (app, id)
}

/// Runs `action` inside one egui pass and gives back the text written to the system clipboard.
fn run_and_read(app: &mut WorkbenchApp, action: Action) -> Option<String> {
    let ctx = egui::Context::default();
    let mut action = Some(action);
    let mut text = None;
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        if let Some(a) = action.take() {
            app.run(a, ctx);
        }
        text = copied_text(ctx);
    });
    text
}

#[test]
fn copying_a_board_component_puts_text_on_the_system_clipboard_and_paste_places_a_copy() {
    let (mut app, id) = app_on("CSheetDemo.PcbDoc");
    app.states.get_mut(&id).unwrap().pcb.sel = PcbSel::Fp(0);
    let text = run_and_read(&mut app, Action::Copy).expect("system clipboard text");
    assert!(!text.is_empty());
    let n = match &find_doc(&app.ws, id).unwrap().kind {
        DocKind::Pcb(b) => b.footprints.len(),
        _ => unreachable!(),
    };
    run_and_read(&mut app, Action::Paste);
    let m = match &find_doc(&app.ws, id).unwrap().kind {
        DocKind::Pcb(b) => b.footprints.len(),
        _ => unreachable!(),
    };
    assert_eq!(m, n + 1, "the paste event places a copy");
}

#[test]
fn copying_with_nothing_selected_leaves_the_system_clipboard_alone() {
    let (mut app, id) = app_on("CSheetDemo.PcbDoc");
    app.states.get_mut(&id).unwrap().pcb.sel = PcbSel::None;
    assert_eq!(run_and_read(&mut app, Action::Copy), None);
}

#[test]
fn cutting_a_schematic_part_puts_text_on_the_system_clipboard() {
    let (mut app, id) = app_on("Temperature Sensor.SchDoc");
    app.states.get_mut(&id).unwrap().sheet.sel = crate::sheet::Sel::Part(0);
    let text = run_and_read(&mut app, Action::Cut).expect("system clipboard text");
    assert!(!text.is_empty());
}
