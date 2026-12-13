//! The class window ("Net Class: <name>"), opened from the Classes section of a wire's Properties (or of a board
//! track): what kind of class it is and where it comes from (the Parameter Sets naming it, the board class), its member
//! nets with their wires per sheet, the board's members, the class values and the board rules scoped to the class.
//! Read-only: the class values are edited in the Parameter Set's Properties, the members in Design > Classes.

use super::dialogs::DlgWin;
use super::*;
use crate::netlist::net_props::ClassDetail;
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};

/// The window's state: the class as it was when the window opened.
pub struct NetClassWin {
    pub(super) detail: ClassDetail,
}

/// The window's title.
pub fn title(d: &ClassDetail) -> String {
    format!("Net Class: {}", d.name)
}

/// The Sheets cell of a member: "A.SchDoc (2 wires), B.SchDoc (1 wire)".
pub fn sheets_text(sheets: &[(String, usize)]) -> String {
    sheets
        .iter()
        .map(|(s, n)| format!("{s} ({n} wire{})", if *n == 1 { "" } else { "s" }))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A read-only table in the window's width.
fn table(ui: &mut egui::Ui, id: &str, heads: &[(&str, &str, f32)], rows: &[Vec<String>]) {
    let w = ui.available_width() - 8.0;
    let defs: Vec<ColumnDef> = heads.iter().map(|(k, t, f)| ColumnDef::new(*k, *t, true, w * f)).collect();
    let mut sel = None;
    text_table(ui, id, &defs, rows, &mut sel, TextOpts::plain(), &mut |_, _| {});
}

/// The body: Kind and Origin, then Parameters, Members, Board Members and Rules (each only when it has rows), Close.
/// Returns true when Close was clicked.
pub(super) fn body(ui: &mut egui::Ui, d: &ClassDetail) -> bool {
    ui_kit::prop_row(ui, "Kind", |ui| ui.label(d.kind));
    let origin = if d.origins.is_empty() {
        "none (no Parameter Set or board class names it)".to_string()
    } else {
        d.origins.join(", ")
    };
    ui_kit::prop_row(ui, "Source", |ui| ui.label(origin));
    egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
        if !d.params.is_empty() && ui_kit::section_mem(ui, "Net Class › Parameters", "Parameters") {
            for (k, v) in &d.params {
                ui_kit::prop_row(ui, k, |ui| ui.label(v.as_str()));
            }
        }
        if ui_kit::section_mem(ui, "Net Class › Members", "Members") {
            if d.members.is_empty() {
                ui.colored_label(pal::WEAK, "No net is in this class.");
            } else {
                let rows: Vec<Vec<String>> = d.members.iter().map(|m| vec![m.net.clone(), sheets_text(&m.sheets)]).collect();
                table(ui, "net_class_members", &[("net", "Net", 0.35), ("sheets", "Wires", 0.65)], &rows);
            }
        }
        if !d.board_members.is_empty() && ui_kit::section_mem(ui, "Net Class › Board Members", "Board Members") {
            let rows: Vec<Vec<String>> = d.board_members.iter().map(|n| vec![n.clone()]).collect();
            table(ui, "net_class_board_members", &[("net", "Net", 1.0)], &rows);
        }
        if !d.rules.is_empty() && ui_kit::section_mem(ui, "Net Class › Rules", "Rules") {
            let rows: Vec<Vec<String>> = d.rules.iter().map(|(n, k, s)| vec![n.clone(), k.clone(), s.clone()]).collect();
            table(
                ui,
                "net_class_rules",
                &[("name", "Rule", 0.35), ("kind", "Kind", 0.3), ("scope", "Scope", 0.35)],
                &rows,
            );
        }
    });
    let mut close = false;
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
        close = ui_kit::dialog_labels(ui, &["Close"]) == Some(0);
    });
    close
}

impl WorkbenchApp {
    /// Opens the class window for `class` of the project of document `doc` (a sheet or a board).
    pub(super) fn open_net_class(&mut self, doc: u64, class: &str) {
        let Some(p) = crate::project::lookup::project_of_doc(&self.ws, doc) else {
            return;
        };
        let nl = crate::netlist::extract(p, &self.lib);
        let detail = crate::netlist::net_props::class_detail(p, &nl, class);
        self.dialog = Some(Dialog::NetClass(Box::new(NetClassWin { detail })));
    }

    /// Draws the window; returns whether it stays open.
    pub(super) fn net_class_ui(&mut self, ctx: &egui::Context, w: &mut NetClassWin) -> bool {
        let shot = self.shot_path.is_some();
        let mut close = false;
        DlgWin::new(&title(&w.detail), shot)
            .size([520.0, 460.0])
            .embedded_size([520.0, 460.0])
            .min_size([380.0, 300.0])
            .show(ctx, |ui| {
                close = body(ui, &w.detail);
            });
        !close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheets_cell_counts_the_wires() {
        assert_eq!(sheets_text(&[("A".into(), 2), ("B".into(), 1)]), "A (2 wires), B (1 wire)");
        assert_eq!(
            title(&ClassDetail {
                name: "Power".into(),
                ..Default::default()
            }),
            "Net Class: Power"
        );
    }

    /// The Action opens the window with the class of the project: its kind, its Parameter Sets and its members.
    #[test]
    fn the_action_opens_the_class_window() {
        let mut app = WorkbenchApp::new_headless_demo();
        let (id, _) = demo_directives(&mut app.ws).expect("the demo sheet");
        let ctx = egui::Context::default();
        app.run(Action::OpenNetClass { doc: id, class: "Fast".into() }, &ctx);
        let Some(Dialog::NetClass(w)) = &app.dialog else {
            panic!("the class window is open")
        };
        assert_eq!(title(&w.detail), "Net Class: Fast");
        assert_eq!(w.detail.kind, "Net Class");
        assert_eq!(w.detail.origins, vec!["Parameter Set on DemoBoard.SchDoc".to_string()]);
        assert_eq!(w.detail.members.iter().map(|m| m.net.as_str()).collect::<Vec<_>>(), ["VCC"]);
        assert!(w.detail.params.contains(&("Track Width".to_string(), "0.200 mm".to_string())));
    }
}
