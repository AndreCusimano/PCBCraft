//! The DRC tab of the Messages panel: the results of Tools > Design Rule Check and of the Live DRC of every
//! open board, one row per violation (kind, rule, description, layer, location). A double click on a row
//! opens the board, zooms onto the violation, selects its objects and highlights its marker. Delete or
//! Backspace removes the picked rows (Shift/Ctrl multi-selection) and their markers; Clear All removes them
//! all (Tools > Reset Error Markers does the same). A removed violation stays away until the next Design
//! Rule Check, or until a Live DRC run finds it changed.
//!
//! Errors / Warnings / Infos chips (as in the Messages tab, `panels::class_chips`) pick the kinds listed; the
//! summary, the picks, Delete and Clear All work on the listed rows only (Reset Error Markers still clears
//! every row). The kinds: a violation's severity (`drc::Severity`; Info = the open connections of UnRoutedNet,
//! a note on a board still being routed), a legacy board check is an error (level 0) or a warning. The filter
//! is kept while the app runs.

use super::*;
use crate::drc::{Severity, Violation};
use crate::pcb::drc_view::{self, DrcEntry};
use crate::ui_kit::table;
use eframe::egui::Pos2;

/// The tabs of the Messages panel, in the order they are shown: Notes | Messages | DRC.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum MsgTab {
    /// The notes of the project (`notes_pane.rs`).
    Notes,
    /// The general messages (the tab shown by default).
    #[default]
    Messages,
    /// The design rule violations (this file).
    Drc,
}

impl MsgTab {
    pub(super) const ALL: [MsgTab; 3] = [MsgTab::Notes, MsgTab::Messages, MsgTab::Drc];

    /// Position of the tab in the panel's tab bar.
    pub(super) fn index(self) -> usize {
        MsgTab::ALL.iter().position(|t| *t == self).unwrap_or(1)
    }

    /// The tab at position `i` of the tab bar (Messages when out of range).
    pub(super) fn from_index(i: usize) -> MsgTab {
        MsgTab::ALL.get(i).copied().unwrap_or_default()
    }
}

/// State of the Messages panel's tabs and of the DRC table (kept while the app runs).
#[derive(Default)]
pub(super) struct DrcTab {
    /// The tab shown.
    pub tab: MsgTab,
    /// The picked rows of the DRC table (positions in `drc_rows`).
    pub picks: Vec<usize>,
    /// The DRC table was clicked last: Delete and Backspace remove its picked rows.
    pub has_keys: bool,
    /// Where the DRC tab was drawn last (screen), for `press_outside`.
    rect: Option<Rect>,
    /// Signature of the rows the picks belong to; a change of the rows (a new check) drops the picks.
    sig: u64,
    /// The kinds listed (the chips above the table; all on by default).
    pub filter: MsgFilter,
}

impl DrcTab {
    /// A press outside the DRC tab gives the keyboard back to the editors.
    pub fn press_outside(&mut self, at: Option<Pos2>) {
        if let Some(p) = at {
            if !self.rect.is_some_and(|r| r.contains(p)) {
                self.has_keys = false;
            }
        }
    }

    /// Takes Delete / Backspace out of the input when the DRC table has the keyboard. True when one was pressed.
    pub fn take_delete_key(&mut self, ctx: &egui::Context) -> bool {
        if self.tab != MsgTab::Drc || !self.has_keys {
            return false;
        }
        ctx.input_mut(|i| {
            let del = i.consume_key(egui::Modifiers::NONE, egui::Key::Delete);
            let back = i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace);
            del || back
        })
    }
}

/// The kind of a row of the DRC tab (None when the row is gone).
fn row_class(st: &crate::pcb::PcbState, e: DrcEntry) -> Option<MsgClass> {
    Some(match e {
        DrcEntry::Legacy(i) => {
            if st.drc_legacy.get(i)?.0 == 0 {
                MsgClass::Error
            } else {
                MsgClass::Warning
            }
        }
        DrcEntry::Violation(i) => match st.violations.get(i)?.severity {
            Severity::Error => MsgClass::Error,
            Severity::Warning => MsgClass::Warning,
            Severity::Info => MsgClass::Info,
        },
    })
}

/// The tag and colour of a row kind (the same as the Messages tab).
fn class_tag(c: MsgClass) -> (&'static str, Color32) {
    match c {
        MsgClass::Error => ("Error", Color32::from_rgb(0xe8, 0x5a, 0x50)),
        MsgClass::Warning => ("Warning", Color32::from_rgb(0xe8, 0xb8, 0x38)),
        MsgClass::Info => ("Info", Color32::from_rgb(0x5a, 0xa2, 0xe8)),
    }
}

/// One row of the DRC tab as text: (kind, rule, description, layer, location, objects).
struct RowText {
    class: MsgClass,
    rule: String,
    text: String,
    layer: String,
    location: String,
    objects: String,
    doc: String,
}

fn row_text(pcb: &Pcb, st: &crate::pcb::PcbState, doc: &str, e: DrcEntry) -> Option<RowText> {
    Some(match e {
        DrcEntry::Legacy(i) => {
            let (lvl, text) = st.drc_legacy.get(i)?;
            RowText {
                class: if *lvl == 0 { MsgClass::Error } else { MsgClass::Warning },
                rule: "Board Check".into(),
                text: text.clone(),
                layer: String::new(),
                location: String::new(),
                objects: String::new(),
                doc: doc.to_string(),
            }
        }
        DrcEntry::Violation(i) => {
            let v: &Violation = st.violations.get(i)?;
            RowText {
                class: row_class(st, e)?,
                rule: v.rule.clone(),
                text: v.message.clone(),
                layer: v.layer.map(|l| l.name()).unwrap_or_default(),
                location: drc_view::location_text(v),
                objects: drc_view::items_text(pcb, v),
                doc: doc.to_string(),
            }
        }
    })
}

/// The sign of a row: a red disc with a white cross (error), a yellow triangle with "!" (warning) or a blue
/// disc with an "i" (info).
fn paint_severity(p: &egui::Painter, c: Pos2, class: MsgClass) {
    if class == MsgClass::Info {
        p.circle_filled(c, 6.0, class_tag(class).1);
        let s = Stroke::new(1.5_f32, Color32::WHITE);
        p.circle_filled(c + vec2(0.0, -3.0), 0.9, Color32::WHITE);
        p.line_segment([c + vec2(0.0, -1.0), c + vec2(0.0, 3.5)], s);
    } else if class == MsgClass::Error {
        p.circle_filled(c, 6.0, Color32::from_rgb(0xe8, 0x5a, 0x50));
        let s = Stroke::new(1.5_f32, Color32::WHITE);
        let r = 2.6;
        p.line_segment([c + vec2(-r, -r), c + vec2(r, r)], s);
        p.line_segment([c + vec2(-r, r), c + vec2(r, -r)], s);
    } else {
        let pts = vec![c + vec2(0.0, -6.5), c + vec2(6.5, 5.5), c + vec2(-6.5, 5.5)];
        p.add(egui::Shape::convex_polygon(pts, Color32::from_rgb(0xe8, 0xb8, 0x38), Stroke::NONE));
        let s = Stroke::new(1.5_f32, Color32::from_rgb(0x30, 0x26, 0x00));
        p.line_segment([c + vec2(0.0, -2.5), c + vec2(0.0, 1.5)], s);
        p.circle_filled(c + vec2(0.0, 3.6), 0.9, Color32::from_rgb(0x30, 0x26, 0x00));
    }
}

/// Test fixture: a copy of the board's first track, 0.15 mm beside it on another net, so the design rule check
/// finds a clearance violation.
#[cfg(test)]
pub(super) fn add_demo_violation(pcb: &mut Pcb) {
    let Some(mut t) = pcb.tracks.first().cloned() else { return };
    let other = pcb.nets.iter().map(|n| n.id).find(|&n| n != t.net && n != crate::model::NetId::NONE);
    t.net = other.unwrap_or(crate::model::NetId(1));
    for q in t.points.iter_mut() {
        q[1] += crate::units::Nm::from_mm(0.15);
    }
    pcb.tracks.push(t);
}

impl WorkbenchApp {
    /// The rows the DRC tab lists: those of `drc_all_rows` whose kind the filter chips allow.
    pub(super) fn drc_rows(&self) -> Vec<(u64, DrcEntry)> {
        let f = self.drc_tab.filter;
        self.drc_all_rows()
            .into_iter()
            .filter(|&(id, e)| self.states.get(&id).and_then(|s| row_class(&s.pcb, e)).is_some_and(|c| f.allows(c)))
            .collect()
    }

    /// The kinds of every row (the counts on the chips).
    fn drc_classes(&self) -> Vec<MsgClass> {
        self.drc_all_rows()
            .into_iter()
            .filter_map(|(id, e)| row_class(&self.states.get(&id)?.pcb, e))
            .collect()
    }

    /// Every row of the DRC tab: the boards in workspace order, each with its legacy results and violations.
    pub(super) fn drc_all_rows(&self) -> Vec<(u64, DrcEntry)> {
        let mut out = vec![];
        for d in self.ws.projects.iter().flat_map(|p| p.docs.iter()) {
            if !matches!(d.kind, DocKind::Pcb(_)) {
                continue;
            }
            if let Some(st) = self.states.get(&d.id) {
                out.extend(drc_view::entries(&st.pcb).into_iter().map(|e| (d.id, e)));
            }
        }
        out
    }

    /// Signature of the rows of the DRC tab (boards, entries and texts): the picks belong to one set of rows.
    pub(super) fn drc_rows_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (id, e) in self.drc_rows() {
            (id, e).hash(&mut h);
            if let (DrcEntry::Violation(i), Some(st)) = (e, self.states.get(&id)) {
                st.pcb.violations.get(i).map(|v| &v.message).hash(&mut h);
            }
        }
        h.finish()
    }

    /// Picks the row of `(id, e)` in the DRC tab (Browse Violations, a double click).
    pub(super) fn drc_pick(&mut self, id: u64, e: DrcEntry) {
        if let Some(pos) = self.drc_rows().iter().position(|r| *r == (id, e)) {
            self.drc_tab.picks = vec![pos];
            self.drc_tab.sig = self.drc_rows_sig();
        }
    }

    /// Number of rows of the DRC tab, listed or not (its count on the tab).
    pub(super) fn drc_count(&self) -> usize {
        self.drc_all_rows().len()
    }

    /// The DRC tab: a count, Clear All, and the table of violations.
    pub(super) fn drc_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let area = ui.max_rect();
        self.drc_tab.rect = Some(area);
        if ui.input(|i| i.pointer.any_pressed()) {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                self.drc_tab.has_keys = area.contains(p);
            }
        }
        let rows = self.drc_rows();
        let texts: Vec<RowText> = rows
            .iter()
            .filter_map(|&(id, e)| {
                let d = find_doc(&self.ws, id)?;
                let DocKind::Pcb(pcb) = &d.kind else { return None };
                row_text(pcb, &self.states.get(&id)?.pcb, &d.name, e)
            })
            .collect();
        // A new set of rows (a check ran, rows went) drops the picks: they would point at other rows.
        let sig = self.drc_rows_sig();
        if sig != self.drc_tab.sig {
            self.drc_tab.sig = sig;
            self.drc_tab.picks.clear();
        }
        // The summary counts the listed rows; the chips count every row.
        let shown: Vec<MsgClass> = texts.iter().map(|t| t.class).collect();
        let (e, w, n) = super::panels::class_counts(&shown);
        let f = self.drc_tab.filter;
        let mut parts = vec![];
        for (on, k, word) in [(f.errors, e, "error(s)"), (f.warnings, w, "warning(s)"), (f.infos, n, "info")] {
            if on {
                parts.push(format!("{k} {word}"));
            }
        }
        let summary = if parts.is_empty() { "Nothing listed".to_string() } else { parts.join(", ") };
        ui.horizontal(|ui| {
            ui.label(RichText::new(summary).color(pal::WEAK));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::ui_kit::small_bordered_button_enabled(ui, !texts.is_empty(), "Clear All")
                    .on_hover_text("Removes the listed rows and their markers")
                    .clicked()
                {
                    acts.push(Action::DrcClearAll);
                }
            });
        });
        let counts = super::panels::class_counts(&self.drc_classes());
        super::panels::class_chips(ui, &mut self.drc_tab.filter, counts);
        ui.separator();
        let height = (ui.available_height() - 4.0).max(table::ROW_H * 4.0);
        let defs = [
            table::ColumnDef::new("kind", "Kind", true, 80.0),
            table::ColumnDef::new("rule", "Rule", true, 110.0),
            table::ColumnDef::new("description", "Description", true, 260.0),
            table::ColumnDef::new("layer", "Layer", true, 90.0),
            table::ColumnDef::new("location", "Location", true, 130.0),
            table::ColumnDef::new("document", "Document", false, 120.0),
        ];
        let before = table::table_state(&mut self.prefs.table_columns, "drc").clone();
        let mut cs = std::mem::take(table::table_state(&mut self.prefs.table_columns, "drc"));
        let ids = cs.visible_ids(&defs);
        let fit = |row: usize, col: &str| {
            let t = &texts[row];
            match col {
                "kind" => class_tag(t.class).0.into(),
                "rule" => t.rule.clone(),
                "description" => t.text.clone(),
                "layer" => t.layer.clone(),
                "location" => t.location.clone(),
                _ => t.doc.clone(),
            }
        };
        let mut picks = std::mem::take(&mut self.drc_tab.picks);
        picks.retain(|&p| p < texts.len());
        let mut sel = None;
        table::Table::new("drc", &[])
            .height(height)
            .columns(&mut cs, &defs)
            .fit_text(&fit)
            .multi_select(&mut picks)
            .show(
                ui,
                texts.len(),
                &mut sel,
                &mut |ui, row, col, rect, _| {
                    let t = &texts[row];
                    match ids[col].as_str() {
                        "kind" => {
                            let (tag, c) = class_tag(t.class);
                            let mut cu = table::cell_ui(ui, rect);
                            let (r, _) = cu.allocate_exact_size(vec2(16.0, 14.0), Sense::hover());
                            paint_severity(cu.painter(), r.center(), t.class);
                            cu.label(RichText::new(tag).color(c));
                        }
                        id => table::cell_text(ui, rect, &fit(row, id), pal::TEXT),
                    }
                },
                &mut |row, resp| {
                    let t = &texts[row];
                    if !t.objects.is_empty() {
                        resp.clone().on_hover_text(format!("{}\n{}", t.objects, t.doc));
                    }
                    if resp.double_clicked() {
                        let (id, e) = rows[row];
                        acts.push(Action::DrcGoTo(id, e));
                    }
                },
            );
        self.drc_tab.picks = picks;
        table::columns_release(ui, egui::Id::new("drc_cols_dirty"), cs != before);
        self.prefs.table_columns.insert("drc".to_string(), cs);
    }

    /// A double click on a DRC row: the board's tab comes to the front, the view zooms onto the violation, its
    /// objects are selected and its marker is highlighted. A legacy result (no position) only opens the board.
    pub(super) fn drc_go_to(&mut self, id: u64, e: DrcEntry) {
        self.drc_pick(id, e);
        self.open_doc(id);
        let DrcEntry::Violation(i) = e else { return };
        let Some(Document { kind: DocKind::Pcb(pcb), .. }) = find_doc(&self.ws, id) else {
            return;
        };
        let Some(st) = self.states.get_mut(&id) else { return };
        if drc_view::focus_violation(pcb, &mut st.pcb, i) {
            self.status = st.pcb.violations[i].message.clone();
        }
    }

    /// Delete in the DRC tab: removes the picked rows and their board markers.
    pub(super) fn drc_remove_picked(&mut self) {
        let rows = self.drc_rows();
        let picked: Vec<(u64, DrcEntry)> = self.drc_tab.picks.iter().filter_map(|&p| rows.get(p).copied()).collect();
        self.drc_tab.picks.clear();
        let mut n = 0;
        let ids: Vec<u64> = picked.iter().map(|r| r.0).collect();
        for id in ids.iter().copied().collect::<std::collections::BTreeSet<u64>>() {
            let these: Vec<DrcEntry> = picked.iter().filter(|r| r.0 == id).map(|r| r.1).collect();
            if let Some(st) = self.states.get_mut(&id) {
                n += drc_view::remove_entries(&mut st.pcb, &these);
            }
        }
        if n > 0 {
            self.status = format!("{n} violation(s) removed");
        }
    }

    /// Clear All of the DRC tab: the listed rows (those the chips allow) and their markers go; the others stay.
    pub(super) fn drc_clear_shown(&mut self) {
        if self.drc_tab.filter == MsgFilter::default() {
            return self.drc_clear_all();
        }
        let rows = self.drc_rows();
        let n = rows.len();
        for id in rows.iter().map(|r| r.0).collect::<std::collections::BTreeSet<u64>>() {
            let these: Vec<DrcEntry> = rows.iter().filter(|r| r.0 == id).map(|r| r.1).collect();
            if let Some(st) = self.states.get_mut(&id) {
                drc_view::remove_entries(&mut st.pcb, &these);
            }
        }
        self.drc_tab.picks.clear();
        self.status = format!("{n} listed violation(s) cleared");
    }

    /// Tools > Reset Error Markers: every row of the DRC tab and every marker go, listed or not.
    pub(super) fn drc_clear_all(&mut self) {
        let ids: Vec<u64> = self
            .drc_all_rows()
            .iter()
            .map(|r| r.0)
            .collect::<std::collections::BTreeSet<u64>>()
            .into_iter()
            .collect();
        for id in ids {
            if let Some(st) = self.states.get_mut(&id) {
                drc_view::clear_entries(&mut st.pcb);
            }
        }
        self.drc_tab.picks.clear();
        self.status = "Error markers cleared".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::Violation;
    use crate::model::{BoardItem, Layer, Pcb, Track};
    use crate::pcb::PcbSel;
    use crate::units::Nm;
    use eframe::egui::{pos2, Event, Key, Modifiers, PointerButton};

    const SCREEN: [f32; 2] = [900.0, 400.0];

    thread_local! {
        static NOW: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    }

    /// A headless app with one board holding two tracks and two violations on them (the board's state has
    /// them as if a check had run); the board is the active document.
    fn app_with_violations() -> (WorkbenchApp, u64) {
        let mut app = WorkbenchApp::new_headless_demo();
        let id = app.add_doc(0, NewKind::Pcb);
        let track = |y: f64| Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::from_mm(10.0), Nm::from_mm(y)], [Nm::from_mm(20.0), Nm::from_mm(y)]],
            net: crate::model::NetId(0),
        };
        match find_doc_mut(&mut app.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => {
                let b: &mut Pcb = p;
                *b = Pcb {
                    board_w: Nm::from_mm(60.0),
                    board_h: Nm::from_mm(40.0),
                    ..Pcb::default()
                };
                b.tracks.push(track(10.0));
                b.tracks.push(track(10.1));
                b.tracks.push(track(30.0));
            }
            _ => panic!("no PCB document"),
        }
        app.open_doc(id);
        let st = &mut app.state(id).pcb;
        st.violations = vec![
            Violation {
                rule: "Clearance".into(),
                severity: Severity::Error,
                message: "Clearance 0.000mm < 0.200mm between Track #0 and Track #1".into(),
                items: vec![BoardItem::TrackSeg { track: 0, seg: 0 }, BoardItem::TrackSeg { track: 1, seg: 0 }],
                at: [Nm::from_mm(15.0), Nm::from_mm(10.05)],
                layer: Some(Layer::Top),
            },
            Violation {
                rule: "Width".into(),
                severity: Severity::Warning,
                message: "Width of Track #2".into(),
                items: vec![BoardItem::TrackSeg { track: 2, seg: 0 }],
                at: [Nm::from_mm(15.0), Nm::from_mm(30.0)],
                layer: Some(Layer::Top),
            },
        ];
        st.last_rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        app.drc_tab.tab = MsgTab::Drc;
        (app, id)
    }

    fn pcb_st(app: &WorkbenchApp, id: u64) -> &crate::pcb::PcbState {
        &app.states.get(&id).unwrap().pcb
    }

    /// Draws the Messages panel for one frame with `events`, then runs the actions it pushed (and those of
    /// the shortcuts, as the window loop does).
    fn frame(app: &mut WorkbenchApp, ctx: &egui::Context, events: Vec<Event>) {
        frame_mods(app, ctx, events, Modifiers::NONE);
    }

    fn frame_mods(app: &mut WorkbenchApp, ctx: &egui::Context, events: Vec<Event>, modifiers: Modifiers) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(SCREEN[0], SCREEN[1]));
        let mut acts: Vec<Action> = vec![];
        // The clock moves 0.1 s a frame, so clicks a few frames apart are not a double click.
        let time = NOW.with(|t| {
            t.set(t.get() + 0.1);
            t.get()
        });
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                modifiers,
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx, &mut acts);
                egui::CentralPanel::default().show(ctx, |ui| app.messages_panel(ui, &mut acts));
            },
        );
        for a in acts {
            app.run(a, ctx);
        }
    }

    fn button(at: Pos2, down: bool, modifiers: Modifiers) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed: down,
            modifiers,
        }
    }

    /// Clicks at `at` (with `modifiers`) over a few frames.
    fn click(app: &mut WorkbenchApp, ctx: &egui::Context, at: Pos2, modifiers: Modifiers) {
        frame_mods(app, ctx, vec![Event::PointerMoved(at)], modifiers);
        for _ in 0..4 {
            frame_mods(app, ctx, vec![], modifiers);
        }
        frame_mods(app, ctx, vec![button(at, true, modifiers)], modifiers);
        frame_mods(app, ctx, vec![button(at, false, modifiers)], modifiers);
    }

    /// Screen position of row `r` of the DRC table (the header row comes first), found from the drawn text.
    fn row_pos(app: &mut WorkbenchApp, ctx: &egui::Context, text: &str) -> Pos2 {
        frame(app, ctx, vec![]);
        let time = NOW.with(|t| t.get());
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SCREEN[0], SCREEN[1]))),
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                let mut acts = vec![];
                egui::CentralPanel::default().show(ctx, |ui| app.messages_panel(ui, &mut acts));
            },
        );
        for s in out.shapes {
            if let egui::Shape::Text(t) = s.shape {
                if t.galley.text().contains(text) {
                    return t.pos + vec2(4.0, t.galley.size().y / 2.0);
                }
            }
        }
        panic!("no row shows {text:?}");
    }

    fn key(k: Key) -> Event {
        Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_design_rule_check_fills_the_drc_tab_not_messages() {
        let mut app = WorkbenchApp::new_headless_demo();
        app.ws = crate::model::demo_workspace();
        let id = app
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.name == "DemoBoard.PcbDoc")
            .unwrap()
            .id;
        if let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut app.ws, id) {
            add_demo_violation(p);
        }
        app.open_doc(id);
        app.drc_tab.tab = MsgTab::Messages;
        let vs = app.run_board_drc(id, &Default::default(), true).unwrap();
        assert!(!vs.is_empty(), "the board has a violation");
        assert_eq!(app.drc_tab.tab, MsgTab::Drc, "the panel switches to the DRC tab");
        assert!(app.drc_count() >= vs.len(), "every violation is a row of the DRC tab");
        assert!(
            !app.messages.iter().any(|m| m.source == "Rules Check" && m.class != MsgClass::Info),
            "no violation goes to the general list"
        );
        // The tab is drawn with its rows.
        let ctx = egui::Context::default();
        let p = row_pos(&mut app, &ctx, &vs[0].rule);
        assert!(p.y > 0.0);
    }

    #[test]
    fn a_double_click_zooms_onto_the_violation_and_selects_its_objects() {
        let (mut app, id) = app_with_violations();
        let ctx = egui::Context::default();
        let at = row_pos(&mut app, &ctx, "Clearance 0.000mm");
        frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![button(at, true, Modifiers::NONE)]);
            frame(&mut app, &ctx, vec![button(at, false, Modifiers::NONE)]);
        }
        let st = pcb_st(&app, id);
        assert_eq!(st.violation_index, Some(0), "the marker is highlighted");
        let sel = crate::pcb::selection::selected(st);
        assert!(
            sel.contains(&PcbSel::TrackSeg(0, 0)) && sel.contains(&PcbSel::TrackSeg(1, 0)),
            "both tracks selected: {sel:?}"
        );
        // The view shows the violation's box: its centre in the middle of the canvas, the box inside it.
        let pcb = match find_doc(&app.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => unreachable!(),
        };
        let bb = drc_view::violation_box(pcb, &st.violations[0]);
        let to_screen = |w: Pos2| st.last_rect.min + st.offset + w.to_vec2() * st.zoom;
        let c = to_screen(bb.center());
        assert!((c - st.last_rect.center()).length() < 1.0, "centred: {c:?}");
        assert!(
            st.last_rect.expand(1.0).contains(to_screen(bb.min)) && st.last_rect.expand(1.0).contains(to_screen(bb.max)),
            "the box fits"
        );
        assert!(st.zoom > 20.0, "zoomed in: {}", st.zoom);
        assert_eq!(app.active, Some(id));
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.drc_tab.picks, vec![0], "the row stays picked");
    }

    #[test]
    fn delete_removes_the_picked_row_and_its_marker() {
        let (mut app, id) = app_with_violations();
        let ctx = egui::Context::default();
        let at = row_pos(&mut app, &ctx, "Width of Track");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert_eq!(app.drc_tab.picks, vec![1]);
        frame(&mut app, &ctx, vec![key(Key::Delete)]);
        let st = pcb_st(&app, id);
        assert_eq!(st.violations.len(), 1, "one marker left");
        assert_eq!(st.violations[0].rule, "Clearance");
        assert_eq!(app.drc_count(), 1, "one row left");
        // A Live DRC run that finds the removed violation again (unchanged) leaves it out.
        let found = vec![st.violations[0].clone(), st.drc_dismissed[0].clone()];
        drc_view::store_violations(&mut app.state(id).pcb, found.clone(), false);
        assert_eq!(pcb_st(&app, id).violations.len(), 1, "the removed one stays away");
        // The next full check brings it back.
        drc_view::store_violations(&mut app.state(id).pcb, found, true);
        assert_eq!(pcb_st(&app, id).violations.len(), 2);
    }

    #[test]
    fn shift_click_picks_several_rows_and_backspace_removes_them() {
        let (mut app, id) = app_with_violations();
        let ctx = egui::Context::default();
        let a = row_pos(&mut app, &ctx, "Clearance 0.000mm");
        let b = row_pos(&mut app, &ctx, "Width of Track");
        click(&mut app, &ctx, a, Modifiers::NONE);
        click(&mut app, &ctx, b, Modifiers::SHIFT);
        assert_eq!(app.drc_tab.picks.len(), 2);
        frame(&mut app, &ctx, vec![key(Key::Backspace)]);
        assert!(pcb_st(&app, id).violations.is_empty());
    }

    #[test]
    fn delete_goes_to_the_board_after_a_click_outside_the_table() {
        let (mut app, _) = app_with_violations();
        let ctx = egui::Context::default();
        let at = row_pos(&mut app, &ctx, "Width of Track");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert!(app.drc_tab.has_keys);
        app.drc_tab.press_outside(Some(pos2(5000.0, 5000.0)));
        assert!(!app.drc_tab.has_keys);
        frame(&mut app, &ctx, vec![key(Key::Delete)]);
        assert_eq!(app.drc_count(), 2, "the rows stay");
    }

    #[test]
    fn clear_all_empties_the_tab_and_the_markers() {
        let (mut app, id) = app_with_violations();
        app.state(id).pcb.drc_legacy = vec![(0, "Board check".into())];
        let ctx = egui::Context::default();
        assert_eq!(app.drc_count(), 3);
        let at = row_pos(&mut app, &ctx, "Clear All");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert_eq!(app.drc_count(), 0);
        assert!(pcb_st(&app, id).violations.is_empty() && pcb_st(&app, id).drc_legacy.is_empty());
    }

    #[test]
    fn reset_error_markers_is_clear_all_and_browse_picks_the_next_row() {
        let (mut app, id) = app_with_violations();
        let ctx = egui::Context::default();
        app.run(Action::BrowseViolations, &ctx);
        assert_eq!(app.drc_tab.picks, vec![0]);
        assert_eq!(pcb_st(&app, id).violation_index, Some(0));
        app.run(Action::BrowseViolations, &ctx);
        assert_eq!(app.drc_tab.picks, vec![1]);
        assert_eq!(crate::pcb::selection::selected(pcb_st(&app, id)), vec![PcbSel::TrackSeg(2, 0)]);
        app.run(Action::ResetErrorMarkers, &ctx);
        assert_eq!(app.drc_count(), 0);
        assert!(pcb_st(&app, id).violations.is_empty());
    }

    #[test]
    fn live_drc_results_show_in_the_tab() {
        let (mut app, id) = app_with_violations();
        assert_eq!(app.drc_count(), 2);
        let v = pcb_st(&app, id).violations[0].clone();
        drc_view::store_violations(&mut app.state(id).pcb, vec![v], false);
        assert_eq!(app.drc_count(), 1, "the tab follows the stored violations");
    }

    /// Adds an Info row (an unrouted net, as UnRoutedNet reports it) to the board of `app_with_violations`.
    fn add_info(app: &mut WorkbenchApp, id: u64) {
        app.state(id).pcb.violations.push(Violation {
            rule: "UnRoutedNet".into(),
            severity: Severity::Info,
            message: "Net GND has 2 unrouted connections".into(),
            items: vec![],
            at: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            layer: None,
        });
    }

    /// Whether a text containing `text` is drawn in the Messages panel.
    fn drawn(app: &mut WorkbenchApp, ctx: &egui::Context, text: &str) -> bool {
        frame(app, ctx, vec![]);
        let time = NOW.with(|t| t.get());
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SCREEN[0], SCREEN[1]))),
                time: Some(time),
                ..Default::default()
            },
            |ctx| {
                let mut acts = vec![];
                egui::CentralPanel::default().show(ctx, |ui| app.messages_panel(ui, &mut acts));
            },
        );
        out.shapes
            .into_iter()
            .any(|s| matches!(s.shape, egui::Shape::Text(t) if t.galley.text().contains(text)))
    }

    #[test]
    fn the_kind_chips_count_every_row_and_list_only_the_checked_kinds() {
        let (mut app, id) = app_with_violations();
        add_info(&mut app, id);
        let ctx = egui::Context::default();
        assert!(drawn(&mut app, &ctx, "Errors (1)") && drawn(&mut app, &ctx, "Warnings (1)") && drawn(&mut app, &ctx, "Infos (1)"));
        assert!(drawn(&mut app, &ctx, "1 error(s), 1 warning(s), 1 info"));
        assert!(drawn(&mut app, &ctx, "Net GND has 2 unrouted"), "the info row is listed");
        // Warnings off: the warning row goes from the table and the summary; the chip keeps its count.
        let at = row_pos(&mut app, &ctx, "Warnings (1)");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert!(!app.drc_tab.filter.warnings);
        assert!(!drawn(&mut app, &ctx, "Width of Track"), "the warning is not listed");
        assert!(drawn(&mut app, &ctx, "Clearance 0.000mm") && drawn(&mut app, &ctx, "Net GND has 2 unrouted"));
        assert!(drawn(&mut app, &ctx, "1 error(s), 1 info") && drawn(&mut app, &ctx, "Warnings (1)"));
        assert_eq!(app.drc_rows().len(), 2);
        assert_eq!(app.drc_count(), 3, "the tab still counts every row");
        // Infos off too, then warnings back on.
        let at = row_pos(&mut app, &ctx, "Infos (1)");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert!(!drawn(&mut app, &ctx, "Net GND has 2 unrouted"));
        let at = row_pos(&mut app, &ctx, "Warnings (1)");
        click(&mut app, &ctx, at, Modifiers::NONE);
        assert!(drawn(&mut app, &ctx, "Width of Track"));
        assert_eq!(app.drc_rows().len(), 2);
        // The filter is kept: drawing again does not reset it.
        frame(&mut app, &ctx, vec![]);
        assert!(app.drc_tab.filter.errors && app.drc_tab.filter.warnings && !app.drc_tab.filter.infos);
    }

    #[test]
    fn clear_all_and_delete_with_a_filter_act_on_the_listed_rows_only() {
        let (mut app, id) = app_with_violations();
        add_info(&mut app, id);
        app.state(id).pcb.drc_legacy = vec![(1, "Width constraint: legacy".into())];
        let ctx = egui::Context::default();
        let at = row_pos(&mut app, &ctx, "Warnings (2)");
        click(&mut app, &ctx, at, Modifiers::NONE);
        // A picked row is a listed one: Delete removes the error, not the hidden warning before it.
        let at = row_pos(&mut app, &ctx, "Clearance 0.000mm");
        click(&mut app, &ctx, at, Modifiers::NONE);
        frame(&mut app, &ctx, vec![key(Key::Delete)]);
        let rules: Vec<String> = pcb_st(&app, id).violations.iter().map(|v| v.rule.clone()).collect();
        assert_eq!(rules, vec!["Width".to_string(), "UnRoutedNet".to_string()]);
        // Clear All: the info row goes, the warnings (a violation and a legacy result) stay.
        let at = row_pos(&mut app, &ctx, "Clear All");
        click(&mut app, &ctx, at, Modifiers::NONE);
        let st = pcb_st(&app, id);
        assert_eq!(st.violations.len(), 1);
        assert_eq!(st.violations[0].rule, "Width");
        assert_eq!(st.drc_legacy.len(), 1, "the hidden legacy warning stays");
        assert_eq!(app.drc_count(), 2);
        // Reset Error Markers still clears everything.
        app.run(Action::ResetErrorMarkers, &ctx);
        assert_eq!(app.drc_count(), 0);
    }

    #[test]
    fn a_row_kind_is_its_severity_and_a_legacy_level_is_an_error_or_a_warning() {
        let (mut app, id) = app_with_violations();
        add_info(&mut app, id);
        app.state(id).pcb.drc_legacy = vec![(0, "a".into()), (1, "b".into())];
        let st = pcb_st(&app, id);
        let kinds: Vec<MsgClass> = drc_view::entries(st).into_iter().filter_map(|e| row_class(st, e)).collect();
        assert!(kinds == vec![MsgClass::Error, MsgClass::Warning, MsgClass::Error, MsgClass::Warning, MsgClass::Info]);
    }
}
