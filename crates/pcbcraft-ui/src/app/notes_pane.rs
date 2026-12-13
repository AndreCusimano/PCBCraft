//! Notes of the open project: the Notes tab of the Messages panel (a list of every note of the project's schematics, a click
//! opens the sheet, centres the view on the note and selects it), and the note marker that the Projects
//! tree shows on a document that has notes.

use super::*;
use crate::model::{DocKind, Document, Project, SchNote};
use crate::pcb::PcbSel;
use crate::sheet::{selection, Sel};
use crate::ui_kit::{self, pal};
use eframe::egui::Pos2;

/// Sticky-note colours of the marker and the list (the schematic draws notes the same way).
const NOTE_EDGE: Color32 = Color32::from_rgb(0xc9, 0x93, 0x1a);
const NOTE_FILL: Color32 = Color32::from_rgb(0xff, 0xff, 0xc0);

/// One note of the project: the document it is on, its place in that sheet and its first line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct NoteRow {
    pub doc: u64,
    pub sheet: String,
    pub index: usize,
    pub first_line: String,
}

/// The first line of a note, trimmed.
pub(super) fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

/// The centre of a note's box, in sheet units (where the view goes).
pub(super) fn note_centre(n: &SchNote) -> Pos2 {
    pos2((n.min[0] + n.max[0]) / 2.0, (n.min[1] + n.max[1]) / 2.0)
}

/// Number of notes a document has (schematics and boards; other documents have none).
pub(super) fn note_count(doc: &Document) -> usize {
    match &doc.kind {
        DocKind::Sheet(s) => s.notes.len(),
        DocKind::Pcb(p) => p.notes.len(),
        _ => 0,
    }
}

/// The tooltip of a tree marker: None without notes, else "1 note" or "N notes".
pub(super) fn marker_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 note".to_string()),
        n => Some(format!("{n} notes")),
    }
}

/// Every note of the project, in the order of its documents and each document's notes (a sheet's notes, or
/// a board's).
pub(super) fn project_notes(proj: &Project) -> Vec<NoteRow> {
    proj.docs
        .iter()
        .flat_map(|d| {
            let texts: Vec<&str> = match &d.kind {
                DocKind::Sheet(s) => s.notes.iter().map(|n| n.text.as_str()).collect(),
                DocKind::Pcb(p) => p.notes.iter().map(|n| n.text.as_str()).collect(),
                _ => vec![],
            };
            texts
                .into_iter()
                .enumerate()
                .map(|(i, t)| NoteRow {
                    doc: d.id,
                    sheet: d.name.clone(),
                    index: i,
                    first_line: first_line(t),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A small sticky note (about 9 x 11 px) centred at `c`: the mark of a note in the tree and the list.
pub(super) fn paint_note_mark(p: &egui::Painter, c: Pos2) {
    let r = Rect::from_center_size(c, vec2(9.0, 11.0));
    p.rect_filled(r, 0.0, NOTE_FILL);
    p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, NOTE_EDGE), StrokeKind::Inside);
    for dy in [-2.5_f32, 0.5, 3.0] {
        p.line_segment([pos2(r.min.x + 2.0, c.y + dy), pos2(r.max.x - 2.0, c.y + dy)], Stroke::new(0.8_f32, NOTE_EDGE));
    }
}

impl WorkbenchApp {
    /// The Notes tab of the Messages panel: the notes of the project of the active document (or the selected project).
    pub(super) fn notes_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let Some(pi) = self.params_project_index() else {
            ui.weak("No project open");
            return;
        };
        let rows = project_notes(&self.ws.projects[pi]);
        if rows.is_empty() {
            ui.weak("No notes in this project.");
            return;
        }
        let sel_of = |doc: u64, index: usize| {
            self.states.get(&doc).is_some_and(|s| match find_doc(&self.ws, doc).map(|d| &d.kind) {
                Some(DocKind::Pcb(_)) => s.pcb.sel == PcbSel::Note(index),
                _ => s.sheet.sel == Sel::Note(index),
            })
        };
        egui::ScrollArea::vertical()
            .id_salt("notes_pane_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for row in &rows {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                    let p = ui.painter();
                    let selected = self.active == Some(row.doc) && sel_of(row.doc, row.index);
                    if selected {
                        p.rect_filled(r, 0.0, pal::SEL);
                        p.rect_stroke(r.shrink(0.5), 0.0, Stroke::new(1.0_f32, pal::ACCENT), StrokeKind::Inside);
                    } else if resp.hovered() {
                        p.rect_filled(r, 0.0, pal::HOVER);
                    }
                    paint_note_mark(p, pos2(r.min.x + 13.0, r.min.y + 12.0));
                    p.text(pos2(r.min.x + 28.0, r.min.y + 6.0), Align2::LEFT_TOP, &row.sheet, ui_kit::bold(12.0), pal::TEXT);
                    let (line, col) = if row.first_line.is_empty() {
                        ("(empty note)".to_string(), pal::WEAK)
                    } else {
                        (row.first_line.clone(), pal::TEXT)
                    };
                    p.text(pos2(r.min.x + 28.0, r.min.y + 22.0), Align2::LEFT_TOP, line, FontId::proportional(12.0), col);
                    if resp.clicked() {
                        acts.push(Action::ShowNote(row.doc, row.index));
                    }
                }
            });
    }

    /// Opens the sheet or board of note `index` on document `doc`, centres its view on the note and selects it.
    pub(super) fn show_note(&mut self, doc: u64, index: usize) {
        let sheet_centre = match find_doc(&self.ws, doc).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => s.notes.get(index).map(note_centre),
            _ => None,
        };
        if let Some(c) = sheet_centre {
            self.open_doc(doc);
            let st = self.state(doc);
            selection::store(&mut st.sheet, vec![Sel::Note(index)], Sel::Note(index));
            st.sheet.center_on(c);
            return;
        }
        // A board note: the board's view goes to it. The workspace and the document states are separate
        // fields, so both can be borrowed at once.
        self.open_doc(doc);
        let Some(DocKind::Pcb(p)) = find_doc(&self.ws, doc).map(|d| &d.kind) else {
            return;
        };
        let Some(n) = p.notes.get(index) else { return };
        let Some(st) = self.states.get_mut(&doc) else { return };
        st.pcb.sel = PcbSel::Note(index);
        crate::pcb::center_on(&mut st.pcb, p, crate::pcb::obj_shapes::note_centre(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sheet;

    fn note(text: &str) -> SchNote {
        SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [0.0, 0.0],
            max: [10.0, 4.0],
            text: text.into(),
            style: None,
        }
    }

    fn sheet_doc(id: u64, name: &str, notes: Vec<SchNote>) -> Document {
        Document {
            id,
            name: name.into(),
            kind: DocKind::Sheet(Box::new(Sheet { notes, ..Sheet::default() })),
        }
    }

    fn project() -> Project {
        let mut p = Project::new("P.PrjPcb".into());
        p.docs
            .push(sheet_doc(1, "Power.SchDoc", vec![note("Check the regulator\nsecond line"), note("")]));
        p.docs.push(sheet_doc(2, "Empty.SchDoc", vec![]));
        p.docs.push(sheet_doc(3, "Mcu.SchDoc", vec![note("  Pin map to review  ")]));
        p
    }

    #[test]
    fn notes_are_collected_over_the_project_in_document_order() {
        let rows = project_notes(&project());
        let got: Vec<(u64, &str, usize, &str)> = rows.iter().map(|r| (r.doc, r.sheet.as_str(), r.index, r.first_line.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (1, "Power.SchDoc", 0, "Check the regulator"),
                (1, "Power.SchDoc", 1, ""),
                (3, "Mcu.SchDoc", 0, "Pin map to review")
            ]
        );
    }

    #[test]
    fn a_project_without_notes_lists_none() {
        let p = Project::new("Q.PrjPcb".into());
        assert!(project_notes(&p).is_empty());
    }

    #[test]
    fn tree_marker_counts_the_notes_of_a_document() {
        let p = project();
        let counts: Vec<usize> = p.docs.iter().map(note_count).collect();
        assert_eq!(counts, vec![2, 0, 1]);
        // a board or any other document has none
        let bom = Document {
            id: 9,
            name: "BOM.BomDoc".into(),
            kind: DocKind::Bom,
        };
        assert_eq!(note_count(&bom), 0);
    }

    #[test]
    fn marker_text_says_how_many_notes() {
        assert_eq!(marker_text(0), None);
        assert_eq!(marker_text(1).as_deref(), Some("1 note"));
        assert_eq!(marker_text(3).as_deref(), Some("3 notes"));
    }

    #[test]
    fn first_line_is_the_text_before_the_first_break() {
        assert_eq!(first_line("  a note \nmore"), "a note");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn a_note_centres_on_its_box() {
        let n = SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [10.0, 20.0],
            max: [30.0, 60.0],
            text: String::new(),
            style: None,
        };
        assert_eq!(note_centre(&n), pos2(20.0, 40.0));
    }

    #[test]
    fn the_notes_of_a_board_are_listed_and_counted_with_the_sheets() {
        use crate::model::{BoardNote, Pcb};
        use crate::units::Nm;
        let mut p = project();
        let board = Pcb {
            notes: vec![BoardNote {
                locked: false,
                min: [Nm::ZERO; 2],
                max: [Nm::from_mm(5.0); 2],
                text: "Route the clock first\nthen the rest".into(),
                style: None,
            }],
            ..Pcb::default()
        };
        p.docs.push(Document {
            id: 4,
            name: "Board.PcbDoc".into(),
            kind: DocKind::Pcb(Box::new(board)),
        });
        let rows = project_notes(&p);
        assert_eq!(
            rows.last().map(|r| (r.doc, r.sheet.as_str(), r.index, r.first_line.as_str())),
            Some((4, "Board.PcbDoc", 0, "Route the clock first"))
        );
        assert_eq!(note_count(p.docs.last().expect("the board")), 1);
    }
}

/// The Notes tab of the Messages panel, driven with egui events.
#[cfg(test)]
mod tab_tests {
    use super::super::drc_tab::MsgTab;
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton};

    const SCREEN: [f32; 2] = [700.0, 400.0];

    thread_local! {
        static NOW: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    }

    /// The demo workspace with two notes on its first schematic, which is open.
    fn app_with_notes() -> (WorkbenchApp, u64) {
        let mut app = WorkbenchApp::new_headless();
        app.ws = crate::model::demo_workspace();
        let id = app
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Sheet(_)))
            .unwrap()
            .id;
        if let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc_mut(&mut app.ws, id) {
            for (i, t) in ["Check the regulator\nsecond line", "Pin map to review"].iter().enumerate() {
                let y = 100.0 * i as f32;
                s.notes.push(SchNote {
                    locked: false,
                    collapsed: false,
                    fill: None,
                    border: None,
                    min: [0.0, y],
                    max: [40.0, y + 20.0],
                    text: t.to_string(),
                    style: None,
                });
            }
        }
        app.open_doc(id);
        (app, id)
    }

    /// Draws the Messages panel for one frame with `events`, runs the actions it pushed, and returns the texts
    /// drawn with their centres.
    fn frame(app: &mut WorkbenchApp, ctx: &egui::Context, events: Vec<Event>) -> Vec<(String, Pos2)> {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(SCREEN[0], SCREEN[1]));
        let time = NOW.with(|t| {
            t.set(t.get() + 0.1);
            t.get()
        });
        let mut acts: Vec<Action> = vec![];
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.messages_panel(ui, &mut acts));
            },
        );
        for a in acts {
            app.run(a, ctx);
        }
        let mut texts = vec![];
        for s in out.shapes {
            if let egui::Shape::Text(t) = s.shape {
                texts.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0));
            }
        }
        texts
    }

    fn click(app: &mut WorkbenchApp, ctx: &egui::Context, at: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, ctx, vec![Event::PointerMoved(at)]);
        frame(app, ctx, vec![button(true)]);
        frame(app, ctx, vec![button(false)]);
    }

    fn pos_of(texts: &[(String, Pos2)], text: &str) -> Pos2 {
        texts
            .iter()
            .find(|(t, _)| t.contains(text))
            .map(|(_, p)| *p)
            .unwrap_or_else(|| panic!("nothing shows {text:?}: {texts:?}"))
    }

    #[test]
    fn the_tabs_are_notes_messages_drc_with_their_counts() {
        assert_eq!(MsgTab::ALL, [MsgTab::Notes, MsgTab::Messages, MsgTab::Drc]);
        assert_eq!(MsgTab::ALL.map(MsgTab::index), [0, 1, 2]);
        assert_eq!(MsgTab::from_index(0), MsgTab::Notes);
        assert_eq!(MsgTab::from_index(9), MsgTab::Messages, "out of range: the default tab");
        assert_eq!(MsgTab::default(), MsgTab::Messages, "Messages opens by default");
        let (mut app, _) = app_with_notes();
        app.messages.clear();
        app.add_message(MsgClass::Info, "Doc", "Test", "one".to_string(), None);
        let labels = app.msg_tab_labels();
        assert_eq!(
            labels,
            ["Notes (2)".to_string(), "Messages (1)".to_string(), format!("DRC ({})", app.drc_count())]
        );
        // drawn left to right in that order
        let ctx = egui::Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let texts = frame(&mut app, &ctx, vec![]);
        let xs: Vec<f32> = labels.iter().map(|l| pos_of(&texts, l).x).collect();
        assert!(xs[0] < xs[1] && xs[1] < xs[2], "{xs:?}");
        // without a project there are no notes to count
        let mut empty = WorkbenchApp::new_headless();
        empty.ws.projects.clear();
        empty.active = None;
        assert_eq!(empty.msg_tab_labels()[0], "Notes (0)");
    }

    #[test]
    fn a_click_on_the_notes_tab_lists_the_notes_and_a_row_opens_its_note() {
        let (mut app, id) = app_with_notes();
        let ctx = egui::Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let texts = frame(&mut app, &ctx, vec![]);
        assert_eq!(app.drc_tab.tab, MsgTab::Messages);
        assert!(!texts.iter().any(|(t, _)| t == "Pin map to review"), "the Messages tab does not list notes");
        click(&mut app, &ctx, pos_of(&texts, "Notes (2)"));
        assert_eq!(app.drc_tab.tab, MsgTab::Notes);
        let texts = frame(&mut app, &ctx, vec![]);
        let row = pos_of(&texts, "Pin map to review");
        assert!(texts.iter().any(|(t, _)| t == "Check the regulator"));
        click(&mut app, &ctx, row);
        assert_eq!(app.states.get(&id).unwrap().sheet.sel, Sel::Note(1), "the row selects its note");
        assert_eq!(app.drc_tab.tab, MsgTab::Notes, "the panel stays on the Notes tab");
    }

    #[test]
    fn opening_the_notes_now_opens_messages_on_its_notes_tab() {
        let (mut app, _) = app_with_notes();
        app.docks.iter_mut().for_each(|d| d.open.clear());
        app.show_msg_tab(MsgTab::Notes);
        assert!(app.pane_open(Pane::Messages));
        assert_eq!(app.drc_tab.tab, MsgTab::Notes);
        assert!(Pane::ALL.iter().all(|p| p.name() != "Notes"), "there is no Notes panel");
        // the other openers keep their tabs
        app.show_messages();
        assert_eq!(app.drc_tab.tab, MsgTab::Messages);
        app.show_drc();
        assert_eq!(app.drc_tab.tab, MsgTab::Drc);
    }
}
