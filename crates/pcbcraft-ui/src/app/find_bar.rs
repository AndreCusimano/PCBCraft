//! Edit > Find Text / Replace Text (Ctrl+F, Ctrl+H, F3, Shift+F3): a bar that stays open beside the editor,
//! non-modal, so the drawing keeps working while it is open. The search and the replacement are in
//! `edit_ops::find_text`; this file moves the selection and the view, and makes one undo step per command.

use super::dialogs::DlgWin;
use super::*;
use crate::edit_ops::find_text::{self as ft, Field, Hit, Query};
use crate::pcb::PcbSel;
use crate::sheet::{part_text::PartTextKind, Sel};
use eframe::egui::{self, pos2, Key};

/// The state of the bar (one per app; it follows the active document).
#[derive(Clone, Debug, Default)]
pub struct FindBar {
    pub q: Query,
    pub with: String,
    /// The Replace row is shown (Ctrl+H).
    pub replace: bool,
    /// The hit the view is on (set by Find Next / Previous and by Replace).
    pub cur: Option<Hit>,
    /// `(number of hits, number of the current one)` after the last search.
    pub count: Option<(usize, usize)>,
    /// A message: "No matches", a replacement count or a refusal.
    pub msg: String,
    /// The Find field takes the keyboard on the next frame.
    focus: bool,
}

/// A command of the bar, run after the window is drawn.
#[derive(Clone, Copy)]
enum FindCmd {
    Next(bool),
    Replace,
    ReplaceAll,
}

/// The selection that shows a hit on a schematic.
fn sheet_sel(hit: Hit) -> Sel {
    let i = hit.index;
    match hit.field {
        Field::Designator => Sel::PartText(i, PartTextKind::Designator),
        Field::Comment => Sel::PartText(i, PartTextKind::Comment),
        Field::Param(_) => Sel::Part(i),
        Field::NetLabel => Sel::Label(i),
        Field::FreeText | Field::DimText => Sel::Text(i),
        Field::Note => Sel::Note(i),
    }
}

/// The selection that shows a hit on the board. A net shows its first track, else its first via, else the
/// footprint of its first pad.
fn pcb_sel(p: &crate::model::Pcb, hit: Hit) -> PcbSel {
    let i = hit.index;
    match hit.field {
        Field::Designator => PcbSel::FpDesignator(i),
        Field::Comment | Field::Param(_) => PcbSel::Fp(i),
        Field::FreeText => PcbSel::Text(i),
        Field::DimText => PcbSel::Dimension(i),
        Field::Note => PcbSel::Note(i),
        Field::NetLabel => {
            let Some(net) = p.nets.get(i).map(|n| n.id) else { return PcbSel::None };
            if let Some(t) = p.tracks.iter().position(|t| t.net == net) {
                return PcbSel::Track(t);
            }
            if let Some(v) = p.vias.iter().position(|v| v.net == net) {
                return PcbSel::Via(v);
            }
            p.footprints
                .iter()
                .position(|f| f.pad_nets.iter().any(|(_, n)| *n == net))
                .map_or(PcbSel::None, PcbSel::Fp)
        }
    }
}

impl WorkbenchApp {
    /// Edit > Find Text (`replace` false) and Replace Text (true): opens the bar on a schematic or a board.
    pub(super) fn find_open(&mut self, replace: bool) {
        if !matches!(self.kind_tag(), 1 | 2) {
            return;
        }
        let bar = self.find_bar.get_or_insert_with(FindBar::default);
        bar.replace = replace;
        bar.focus = true;
    }

    /// The hits of the query in the active document.
    fn find_hits(&self, q: &Query) -> Vec<Hit> {
        let Some(id) = self.active else { return vec![] };
        match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => ft::sheet_hits(s, q),
            Some(DocKind::Pcb(p)) => ft::pcb_hits(p, q),
            _ => vec![],
        }
    }

    /// Selects and centres (zooms to) a hit of the active document.
    fn find_select(&mut self, hit: Hit) {
        if self.kind_tag() == 1 {
            let sel = sheet_sel(hit);
            let pos = pos2(hit.pos[0], hit.pos[1]);
            self.with_sheet(|s, st| {
                st.sel = sel;
                st.multi.clear();
                if !sheet::zoom_selected(s, st) {
                    st.center_on(pos);
                }
                false
            });
        } else {
            self.with_pcb(|p, st| {
                let sel = pcb_sel(p, hit);
                st.sel = sel;
                st.multi.clear();
                let fitted = !matches!(sel, PcbSel::None) && pcb::zoom_selected(p, st);
                if !fitted {
                    pcb::center_on(st, p, pos2(hit.pos[0], hit.pos[1]));
                }
                false
            });
        }
    }

    /// Find Next (`forward`) and Find Previous: the next hit after the current one, wrapping around.
    pub(super) fn find_step(&mut self, forward: bool) {
        if self.find_bar.is_none() {
            self.find_open(false);
        }
        let Some((q, cur)) = self.find_bar.as_ref().map(|b| (b.q.clone(), b.cur)) else {
            return;
        };
        let hits = self.find_hits(&q);
        let Some(i) = ft::step(&hits, cur, forward) else {
            if let Some(b) = self.find_bar.as_mut() {
                b.cur = None;
                b.count = None;
                b.msg = if q.text.is_empty() {
                    "Type the text to find".into()
                } else {
                    "No matches".into()
                };
            }
            return;
        };
        let hit = hits[i];
        self.find_select(hit);
        if let Some(b) = self.find_bar.as_mut() {
            b.cur = Some(hit);
            b.count = Some((hits.len(), i + 1));
            b.msg.clear();
        }
    }

    /// The designators of the other sheets of the project (a designator replaced here must not be one of them).
    fn find_reserved(&self) -> Vec<String> {
        let Some(id) = self.active else { return vec![] };
        crate::project::lookup::project_of_doc(&self.ws, id)
            .map(|p| crate::sheet::other_designators(p, id))
            .unwrap_or_default()
    }

    /// Replace (the current hit, then on to the next) or Replace All. One undo step for the whole command.
    pub(super) fn find_replace(&mut self, all: bool) {
        let Some((q, with, cur)) = self.find_bar.as_ref().map(|b| (b.q.clone(), b.with.clone(), b.cur)) else {
            return;
        };
        let hits = self.find_hits(&q);
        if hits.is_empty() {
            if let Some(b) = self.find_bar.as_mut() {
                b.msg = "No matches".into();
            }
            return;
        }
        // The hit to replace: the current one, else the first.
        let at = cur
            .and_then(|c| hits.iter().position(|h| h.field == c.field && h.index == c.index))
            .unwrap_or(0);
        let only = if all { None } else { Some(hits[at]) };
        let reserved = self.find_reserved();
        let mut res: Result<usize, String> = Ok(0);
        if self.kind_tag() == 1 {
            self.with_sheet(|s, st| match ft::sheet_replace(s, &q, &with, only.as_ref(), &reserved) {
                Ok((ns, n)) if n > 0 => {
                    sheet::push_undo(s, st);
                    *s = ns;
                    res = Ok(n);
                    true
                }
                Ok(_) => false,
                Err(e) => {
                    res = Err(e);
                    false
                }
            });
        } else {
            self.with_pcb(|p, st| match ft::pcb_replace(p, &q, &with, only.as_ref()) {
                Ok((np, n)) if n > 0 => {
                    pcb::push_undo(p, st);
                    *p = np;
                    res = Ok(n);
                    true
                }
                Ok(_) => false,
                Err(e) => {
                    res = Err(e);
                    false
                }
            });
        }
        match res {
            Err(e) => {
                if let Some(b) = self.find_bar.as_mut() {
                    b.msg = e;
                }
            }
            Ok(0) => {
                if let Some(b) = self.find_bar.as_mut() {
                    b.msg = "No matches".into();
                }
            }
            Ok(n) if all => {
                if let Some(b) = self.find_bar.as_mut() {
                    b.cur = None;
                    b.count = None;
                    b.msg = format!("Replaced {n} {}", if n == 1 { "text" } else { "texts" });
                }
            }
            Ok(_) => {
                // The replaced hit no longer matches, so the next one takes its place: step from the one before it.
                let prev = if at > 0 { Some(hits[at - 1]) } else { None };
                if let Some(b) = self.find_bar.as_mut() {
                    b.cur = prev;
                    b.msg = "Replaced 1 text".into();
                }
                let keep = self.find_bar.as_ref().map(|b| b.msg.clone()).unwrap_or_default();
                self.find_step(true);
                if let Some(b) = self.find_bar.as_mut() {
                    b.msg = keep;
                }
            }
        }
    }

    /// Draws the bar when a schematic or a board is active (it is kept while another document is open). A tool
    /// window: it does not block the canvas, and it opens across the top of the main window.
    pub(super) fn find_bar_ui(&mut self, ctx: &egui::Context) {
        if !matches!(self.kind_tag(), 1 | 2) {
            return;
        }
        let Some(mut bar) = self.find_bar.take() else { return };
        let on_sheet = self.kind_tag() == 1;
        let shot = self.shot_path.is_some();
        let mut cmd: Option<FindCmd> = None;
        let mut close = false;
        let title = if bar.replace { "Replace Text" } else { "Find Text" };
        let labels: Vec<&str> = if bar.replace {
            vec!["Find Previous", "Find Next", "Replace", "Replace All", "Close"]
        } else {
            vec!["Find Previous", "Find Next", "Close"]
        };
        DlgWin::new(title, shot)
            .size([400.0, 330.0])
            .min_size([360.0, 300.0])
            .top_centre(64.0)
            .show(ctx, |ui| {
                egui::Grid::new("find_bar_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Find");
                    let r = ui.add(egui::TextEdit::singleline(&mut bar.q.text).desired_width(260.0));
                    if bar.focus {
                        r.request_focus();
                        bar.focus = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        let back = ui.input(|i| i.modifiers.shift);
                        cmd = Some(FindCmd::Next(!back));
                    }
                    ui.end_row();
                    if bar.replace {
                        ui.label("Replace with");
                        ui.add(egui::TextEdit::singleline(&mut bar.with).desired_width(260.0));
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut bar.q.match_case, "Match case");
                    ui.checkbox(&mut bar.q.whole_word, "Whole word");
                });
                ui.add_space(4.0);
                ui.weak("Scope");
                let sc = &mut bar.q.scope;
                egui::Grid::new("find_bar_scope").num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
                    ui.checkbox(&mut sc.designators, "Designators");
                    ui.checkbox(&mut sc.comments, "Comments / values");
                    ui.end_row();
                    ui.checkbox(&mut sc.net_labels, if on_sheet { "Net labels" } else { "Net names" });
                    ui.checkbox(&mut sc.free_texts, "Free texts");
                    ui.end_row();
                    ui.checkbox(&mut sc.notes, "Notes");
                    if on_sheet {
                        ui.checkbox(&mut sc.params, "Parameters");
                    }
                    ui.end_row();
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let status = match bar.count {
                        Some((n, k)) => format!("{k} of {n}"),
                        None => String::new(),
                    };
                    ui.label(status);
                    if !bar.msg.is_empty() {
                        ui.weak(bar.msg.as_str());
                    }
                });
                ui.add_space(6.0);
                // Footer, right-aligned: the same buttons as the other dialogs.
                match ui_kit::dialog_labels(ui, &labels) {
                    Some(0) => cmd = Some(FindCmd::Next(false)),
                    Some(1) => cmd = Some(FindCmd::Next(true)),
                    Some(2) if bar.replace => cmd = Some(FindCmd::Replace),
                    Some(3) if bar.replace => cmd = Some(FindCmd::ReplaceAll),
                    Some(i) if i + 1 == labels.len() => close = true,
                    _ => {}
                }
            });
        // The window's close button (X) closes the bar too.
        if DlgWin::take_cancel(ctx) {
            close = true;
        }
        self.find_bar = Some(bar);
        if close {
            self.find_bar = None;
        }
        match cmd {
            Some(FindCmd::Next(f)) => self.find_step(f),
            Some(FindCmd::Replace) => self.find_replace(false),
            Some(FindCmd::ReplaceAll) => self.find_replace(true),
            None => {}
        }
    }
}
