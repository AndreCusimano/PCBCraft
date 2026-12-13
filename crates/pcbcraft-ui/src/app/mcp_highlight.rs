//! Net highlight, cross probe and Cross Select Mode.
//!
//! The app-side helpers live here (the UI calls them too): `set_net_highlight` / `clear_net_highlight`,
//! `select_counterpart` (schematic part <-> board footprint, linked by uid then designator),
//! `cross_probe_doc` (Tools > Cross Probe), `cross_select_sync` (Cross Select Mode, run every frame)
//! and `resolve_sheet_pick` (Ctrl+click on the schematic). MCP tools: `highlight_net`,
//! `clear_highlight`, `cross_probe`.

use super::*;
use crate::pcb::{selection as pcb_selection, PcbSel};
use crate::sheet::{highlight as shl, selection as sheet_selection, Sel};
use crate::units::pt_mm;
use eframe::egui::pos2;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// A component of a document for Cross Select: (link key, designator).
pub(super) type CrossItem = (u64, String);

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "highlight_net",
            "description": "Highlights a net. On a board: its copper is drawn at full strength and everything else dimmed. On a schematic: its wires, net labels and pins are drawn highlighted. Opens the document.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document name (e.g. DemoBoard.PcbDoc); defaults to the open document"},
                    "net": {"type": "string", "description": "Net name, case-sensitive (e.g. GND)"}
                },
                "required": ["net"]
            }
        }),
        json!({
            "name": "clear_highlight",
            "description": "Clears the net highlight of the named document, or of every open document when none is named.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document name; omit to clear all"}
                },
                "required": []
            }
        }),
        json!({
            "name": "cross_probe",
            "description": "Cross probe. With designator: selects that part (schematic) or footprint (board) and opens and selects its counterpart in the other document of the project (linked by component link, else by designator). With net: highlights that net in the document and the same-named net in the other document. Returns what was selected.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document name; defaults to the open document"},
                    "designator": {"type": "string", "description": "Designator of a part or footprint (e.g. R1)"},
                    "net": {"type": "string", "description": "Net name to highlight on both sides"}
                },
                "required": []
            }
        }),
    ]
}

/// What a cross probe selected: the document, the index of the part or footprint in it, its
/// designator and whether it is a "part" (schematic) or a "footprint" (board).
pub(super) struct Probe {
    pub doc: u64,
    pub index: usize,
    pub designator: String,
    pub kind: &'static str,
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_highlight(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "highlight_net" => Some(self.mcp_highlight_net(a)),
            "clear_highlight" => Some(self.mcp_clear_highlight(a)),
            "cross_probe" => Some(self.mcp_cross_probe(a)),
            _ => None,
        }
    }

    fn mcp_highlight_net(&mut self, a: &Value) -> Result<Value, String> {
        let net = str_arg(a, "net").ok_or("Give the net name in \"net\"")?;
        let id = self.mcp_find_doc(a, None)?;
        self.open_doc(id);
        self.set_net_highlight(id, net)?;
        Ok(json!({"document": self.doc_name(id), "net": net}))
    }

    fn mcp_clear_highlight(&mut self, a: &Value) -> Result<Value, String> {
        let id = if a.get("document").is_some() {
            Some(self.mcp_find_doc(a, None)?)
        } else {
            None
        };
        self.clear_net_highlight(id);
        Ok(json!({"cleared": id.map_or("all".to_string(), |i| self.doc_name(i))}))
    }

    fn mcp_cross_probe(&mut self, a: &Value) -> Result<Value, String> {
        let des = str_arg(a, "designator");
        let net = str_arg(a, "net");
        if des.is_none() && net.is_none() {
            return Err("Give a designator, a net, or both".into());
        }
        let id = self.mcp_find_doc(a, None)?;
        self.open_doc(id);
        let mut out = json!({"document": self.doc_name(id)});
        if let Some(d) = des {
            let kind = self.select_by_designator(id, d)?;
            out["selected"] = json!({"document": self.doc_name(id), "designator": d, "kind": kind});
            out["counterpart"] = match self.select_counterpart(id, true) {
                Ok(p) => json!({"document": self.doc_name(p.doc), "designator": p.designator, "kind": p.kind, "index": p.index}),
                Err(e) => json!({"note": e}),
            };
        }
        if let Some(n) = net {
            self.set_net_highlight(id, n)?;
            out["net"] = json!(n);
            if let Some(other) = self.other_doc(id) {
                match self.set_net_highlight(other, n) {
                    Ok(()) => out["net_on"] = json!(self.doc_name(other)),
                    Err(e) => out["net_on"] = json!({"note": e}),
                }
            }
        }
        Ok(out)
    }

    fn doc_name(&self, id: u64) -> String {
        find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default()
    }

    /// Name of the net highlighted in document `id`, if any.
    fn highlight_name(&self, id: u64) -> Option<String> {
        match find_doc(&self.ws, id).map(|d| &d.kind)? {
            DocKind::Sheet(_) => self.states.get(&id)?.sheet.highlight_net.clone(),
            DocKind::Pcb(p) => {
                let n = self.states.get(&id)?.pcb.highlight_net?;
                p.net(n).map(|x| x.name.clone())
            }
            _ => None,
        }
    }

    /// Highlights net `name` on document `id`. A board highlights its copper of the net; a
    /// schematic highlights its wires and pins (pins from the project netlist).
    pub(super) fn set_net_highlight(&mut self, id: u64, name: &str) -> Result<(), String> {
        let is_pcb = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(_)) => true,
            Some(DocKind::Sheet(_)) => false,
            Some(_) => return Err("Only schematics and boards have nets to highlight".into()),
            None => return Err("No such document".into()),
        };
        if is_pcb {
            let net = match find_doc(&self.ws, id).map(|d| &d.kind) {
                Some(DocKind::Pcb(p)) => p.net_by_name(name),
                _ => None,
            };
            let net = net.ok_or_else(|| format!("The board has no net called {name}"))?;
            self.state(id).pcb.highlight_net = Some(net);
            return Ok(());
        }
        let pi = project_of(&self.ws, id).ok_or("The schematic is not in a project")?;
        let nl = crate::netlist::extract(&self.ws.projects[pi], &self.lib);
        let labelled = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => s.labels.iter().any(|l| l.text == name),
            _ => false,
        };
        if nl.net(name).is_none() && !labelled {
            return Err(format!("No net called {name} in the project"));
        }
        let pins: Vec<[f32; 2]> = nl
            .net(name)
            .map(|n| n.pins.iter().filter(|p| p.doc == id).map(|p| p.pos).collect())
            .unwrap_or_default();
        let st = self.state(id);
        st.sheet.highlight_net = Some(name.to_string());
        st.sheet.highlight_pins = pins;
        Ok(())
    }

    /// Clears the net highlight of document `id`, or of every document.
    pub(super) fn clear_net_highlight(&mut self, id: Option<u64>) {
        for (k, s) in self.states.iter_mut() {
            if id.is_none_or(|i| i == *k) {
                s.pcb.highlight_net = None;
                s.sheet.highlight_net = None;
                s.sheet.highlight_pins.clear();
                s.sheet.pick = None;
            }
        }
    }

    /// The part (schematic) or footprint (board) selected in document `id`: its link key (the part
    /// uid, or the footprint's `sch_uid`), its designator and "part" / "footprint".
    fn selected_part(&self, id: u64) -> Option<(u64, String, &'static str)> {
        let st = self.states.get(&id)?;
        match find_doc(&self.ws, id).map(|d| &d.kind)? {
            DocKind::Sheet(s) => match st.sheet.sel {
                Sel::Part(i) => s.parts.get(i).map(|p| (p.uid, p.designator.clone(), "part")),
                _ => None,
            },
            // A selected pad probes its component.
            DocKind::Pcb(p) => match st.pcb.sel {
                PcbSel::Fp(i) | PcbSel::Pad(i, _) => p.footprints.get(i).map(|f| (f.sch_uid, f.designator.clone(), "footprint")),
                _ => None,
            },
            _ => None,
        }
    }

    /// Selects part/footprint `idx` of document `id`; with `center` the view moves to it.
    fn select_at(&mut self, id: u64, idx: usize, center: bool) {
        let spot = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p.footprints.get(idx).map(|f| (true, p2v(pt_mm(f.pos)), p.flip_axis().mm())),
            Some(DocKind::Sheet(s)) => s.parts.get(idx).map(|q| (false, p2v(q.pos), 0.0)),
            _ => None,
        };
        let Some((board, pos, axis)) = spot else { return };
        let st = self.state(id);
        if board {
            st.pcb.sel = PcbSel::Fp(idx);
            if center {
                let w = if st.pcb.flip { pos2(axis - pos.x, pos.y) } else { pos };
                st.pcb.offset = (st.pcb.last_rect.center() - st.pcb.last_rect.min) - w.to_vec2() * st.pcb.zoom;
            }
        } else {
            st.sheet.sel = Sel::Part(idx);
            if center {
                st.sheet.center_on(pos);
            }
        }
    }

    /// Selects the part or footprint `des` of document `id` (and centres on it). Returns its kind.
    fn select_by_designator(&mut self, id: u64, des: &str) -> Result<&'static str, String> {
        let (idx, kind) = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => (s.parts.iter().position(|p| p.designator == des), "part"),
            Some(DocKind::Pcb(p)) => (p.footprints.iter().position(|f| f.designator == des), "footprint"),
            _ => return Err("Only schematics and boards have components".into()),
        };
        let idx = idx.ok_or_else(|| format!("No component {des} in this document"))?;
        self.select_at(id, idx, true);
        Ok(kind)
    }

    /// The other kind of document in the project of `id` (a board for a schematic, else a schematic).
    fn other_doc(&self, id: u64) -> Option<u64> {
        let pi = project_of(&self.ws, id)?;
        let from_sheet = matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Sheet(_)));
        self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| {
                if from_sheet {
                    matches!(d.kind, DocKind::Pcb(_))
                } else {
                    matches!(d.kind, DocKind::Sheet(_))
                }
            })
            .map(|d| d.id)
    }

    /// Selects the counterpart of the part or footprint selected in `id`, in the other kind of
    /// document of its project. The counterpart is found by link key, else by designator. With
    /// `open` the other document is opened and centred on; without it, only an open one is selected.
    pub(super) fn select_counterpart(&mut self, id: u64, open: bool) -> Result<Probe, String> {
        let (key, des, kind) = self.selected_part(id).ok_or("Select a component first")?;
        let from_sheet = kind == "part";
        let pi = project_of(&self.ws, id).ok_or("The document is not in a project")?;
        let found = self.ws.projects[pi].docs.iter().find_map(|d| {
            let items: Vec<(u64, String)> = match &d.kind {
                DocKind::Pcb(p) if from_sheet => p.footprints.iter().map(|f| (f.sch_uid, f.designator.clone())).collect(),
                DocKind::Sheet(s) if !from_sheet => s.parts.iter().map(|q| (q.uid, q.designator.clone())).collect(),
                _ => return None,
            };
            let refs: Vec<(u64, &str)> = items.iter().map(|(u, s)| (*u, s.as_str())).collect();
            shl::counterpart_index(key, &des, &refs).map(|i| (d.id, i, items[i].1.clone()))
        });
        let (tid, idx, tdes) = found.ok_or_else(|| format!("{des} is not on the other document yet"))?;
        if !open && !self.tabs.contains(&tid) {
            return Err(format!("The counterpart of {des} is on a document that is not open"));
        }
        if open {
            self.open_doc(tid);
        }
        self.select_at(tid, idx, open);
        Ok(Probe {
            doc: tid,
            index: idx,
            designator: tdes,
            kind: if from_sheet { "footprint" } else { "part" },
        })
    }

    /// Tools > Cross Probe for document `id`: selects the counterpart of the selected part and opens
    /// it. With no part selected, a highlighted net crosses to the same-named net of the other document.
    pub(super) fn cross_probe_doc(&mut self, id: u64) -> Result<String, String> {
        if self.selected_part(id).is_none() {
            let name = self.highlight_name(id).ok_or("Select a component first")?;
            let other = self.other_doc(id).ok_or("There is no document of the other kind in this project")?;
            self.open_doc(other);
            self.set_net_highlight(other, &name)?;
            return Ok(format!("Cross probe: net {name}"));
        }
        let probe = self.select_counterpart(id, true)?;
        if let Some(name) = self.highlight_name(id) {
            let _ = self.set_net_highlight(probe.doc, &name);
        }
        Ok(format!("Cross probe: {}", probe.designator))
    }

    /// The components selected in document `id`, in selection order: (link key, designator). The key
    /// is the part uid on a schematic and the footprint's `sch_uid` on a board (0 = not linked).
    pub(super) fn cross_items(&self, id: u64) -> Vec<CrossItem> {
        let Some(st) = self.states.get(&id) else { return vec![] };
        match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => sheet_selection::current(&st.sheet)
                .into_iter()
                .filter_map(|x| match x {
                    Sel::Part(i) => s.parts.get(i).map(|p| (p.uid, p.designator.clone())),
                    _ => None,
                })
                .collect(),
            Some(DocKind::Pcb(p)) => pcb_selection::pads_as_components(&pcb_selection::selected(&st.pcb))
                .into_iter()
                .filter_map(|x| match x {
                    PcbSel::Fp(i) => p.footprints.get(i).map(|f| (f.sch_uid, f.designator.clone())),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        }
    }

    /// Indices of the parts (schematic) or footprints (board) of document `id` that the given
    /// components correspond to: by link key, else by designator.
    pub(super) fn cross_match(&self, id: u64, items: &[CrossItem]) -> Vec<usize> {
        let slots: Vec<CrossItem> = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => s.parts.iter().map(|p| (p.uid, p.designator.clone())).collect(),
            Some(DocKind::Pcb(p)) => p.footprints.iter().map(|f| (f.sch_uid, f.designator.clone())).collect(),
            _ => return vec![],
        };
        let refs: Vec<(u64, &str)> = slots.iter().map(|(u, d)| (*u, d.as_str())).collect();
        let mut out = vec![];
        for (u, d) in items {
            if let Some(i) = shl::counterpart_index(*u, d, &refs) {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        }
        out
    }

    /// Replaces the component selection of document `id` with the parts or footprints `matched`.
    /// Selected wires, tracks and other objects are kept. Creates the document's state when needed.
    fn cross_write(&mut self, id: u64, matched: &[usize]) {
        let is_sheet = matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Sheet(_)));
        let st = self.state(id);
        if is_sheet {
            let mut v: Vec<Sel> = sheet_selection::current(&st.sheet).into_iter().filter(|s| !matches!(s, Sel::Part(_))).collect();
            v.extend(matched.iter().map(|&i| Sel::Part(i)));
            let primary = v.last().copied().unwrap_or(Sel::None);
            sheet_selection::store(&mut st.sheet, v, primary);
        } else {
            let mut v: Vec<PcbSel> = pcb_selection::selected(&st.pcb).into_iter().filter(|s| !matches!(s, PcbSel::Fp(_))).collect();
            v.extend(matched.iter().map(|&i| PcbSel::Fp(i)));
            pcb_selection::select_list(&mut st.pcb, v);
        }
    }

    /// Carries the component selection of document `src` to every other document of its project:
    /// a schematic's parts go to the board's footprints and back. Documents of the same kind get no
    /// counterparts, so their component selection is cleared. Only the components move; the view
    /// and the active document stay as they are. Returns whether any document was changed.
    fn cross_push(&mut self, src: u64) -> bool {
        let Some(pi) = project_of(&self.ws, src) else { return false };
        let src_sheet = matches!(find_doc(&self.ws, src).map(|d| &d.kind), Some(DocKind::Sheet(_)));
        let items = self.cross_items(src);
        let others: Vec<(u64, bool)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter(|d| d.id != src)
            .filter_map(|d| match d.kind {
                DocKind::Sheet(_) => Some((d.id, true)),
                DocKind::Pcb(_) => Some((d.id, false)),
                _ => None,
            })
            .collect();
        let mut moved = false;
        for (tid, t_sheet) in others {
            let matched = if t_sheet == src_sheet { vec![] } else { self.cross_match(tid, &items) };
            if matched.is_empty() && self.cross_items(tid).is_empty() {
                continue;
            }
            self.cross_write(tid, &matched);
            let now: BTreeSet<CrossItem> = self.cross_items(tid).into_iter().collect();
            self.cross_last.insert(tid, now);
            moved = true;
        }
        moved
    }

    /// Cross Select Mode: when the component selection of a schematic or board changes, the same
    /// components are selected in every other document of the project. Run once per frame; returns
    /// whether a document changed. The last seen selection of each document is kept, so the changes
    /// made here are not sent back.
    pub(super) fn cross_select_sync(&mut self) -> bool {
        let mut ids: Vec<u64> = self
            .states
            .keys()
            .copied()
            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Sheet(_) | DocKind::Pcb(_))))
            .collect();
        ids.sort_unstable();
        let mut changed = vec![];
        for id in ids {
            let now: BTreeSet<CrossItem> = self.cross_items(id).into_iter().collect();
            let before = self.cross_last.get(&id).cloned().unwrap_or_default();
            if before == now {
                continue;
            }
            self.cross_last.insert(id, now);
            changed.push(id);
        }
        if changed.is_empty() {
            return false;
        }
        let src = match self.active {
            Some(a) if changed.contains(&a) => a,
            _ => changed[0],
        };
        self.cross_push(src)
    }

    /// Resolves a Ctrl+click on the schematic (`SheetState::pick`) to a net and highlights it.
    pub(super) fn resolve_sheet_pick(&mut self) {
        let Some(id) = self.active else { return };
        let Some(p) = self.states.get_mut(&id).and_then(|s| s.sheet.pick.take()) else {
            return;
        };
        let Some(pi) = project_of(&self.ws, id) else { return };
        let nl = crate::netlist::extract(&self.ws.projects[pi], &self.lib);
        let pins: Vec<(String, [f32; 2])> = nl
            .nets
            .iter()
            .flat_map(|n| n.pins.iter().filter(|q| q.doc == id).map(move |q| (n.name.clone(), q.pos)))
            .collect();
        let name = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => shl::net_name_at(s, [p.x, p.y], &pins),
            _ => None,
        };
        self.status = match name {
            Some(n) => match self.set_net_highlight(id, &n) {
                Ok(()) => format!("Highlighted net {n}"),
                Err(e) => e,
            },
            None => "No net under the click".into(),
        };
    }
}

fn str_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod cross_select_tests {
    use super::*;

    // The demo project: schematic (id 1) and board (id 2), linked by designator (no link keys).
    const SCH: u64 = 1;
    const PCB: u64 = 2;

    fn sheet_index(app: &WorkbenchApp, des: &str) -> usize {
        match find_doc(&app.ws, SCH).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => s.parts.iter().position(|p| p.designator == des).expect("demo part"),
            _ => panic!("demo schematic"),
        }
    }

    /// Selects the schematic parts `des` (the last one is the primary object), as a click or band would.
    fn select_parts(app: &mut WorkbenchApp, des: &[&str]) {
        let v: Vec<Sel> = des.iter().map(|d| Sel::Part(sheet_index(app, d))).collect();
        let primary = v.last().copied().unwrap_or(Sel::None);
        sheet_selection::store(&mut app.state(SCH).sheet, v, primary);
    }

    fn select_footprints(app: &mut WorkbenchApp, des: &[&str]) {
        let idx: Vec<PcbSel> = match find_doc(&app.ws, PCB).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => des
                .iter()
                .map(|d| PcbSel::Fp(p.footprints.iter().position(|f| f.designator == *d).expect("demo footprint")))
                .collect(),
            _ => panic!("demo board"),
        };
        pcb_selection::select_list(&mut app.state(PCB).pcb, idx);
    }

    /// Designators of the footprints selected on the board, sorted.
    fn board_selection(app: &WorkbenchApp) -> Vec<String> {
        let Some(st) = app.states.get(&PCB) else { return vec![] };
        let Some(DocKind::Pcb(p)) = find_doc(&app.ws, PCB).map(|d| &d.kind) else {
            return vec![];
        };
        let mut v: Vec<String> = pcb_selection::selected(&st.pcb)
            .into_iter()
            .filter_map(|s| match s {
                PcbSel::Fp(i) => p.footprints.get(i).map(|f| f.designator.clone()),
                _ => None,
            })
            .collect();
        v.sort();
        v
    }

    /// Designators of the parts selected on the schematic, sorted.
    fn schematic_selection(app: &WorkbenchApp) -> Vec<String> {
        let Some(st) = app.states.get(&SCH) else { return vec![] };
        let Some(DocKind::Sheet(s)) = find_doc(&app.ws, SCH).map(|d| &d.kind) else {
            return vec![];
        };
        let mut v: Vec<String> = sheet_selection::current(&st.sheet)
            .into_iter()
            .filter_map(|x| match x {
                Sel::Part(i) => s.parts.get(i).map(|p| p.designator.clone()),
                _ => None,
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn cross_select_is_always_on() {
        // A preferences file that says it is off (saved by an older build) is still read, and the setting is ignored.
        let old: Prefs = serde_json::from_str(r#"{"cross_select": false}"#).unwrap();
        assert!(!old.cross_select);
        let mut app = WorkbenchApp::new_headless_demo();
        app.prefs = old;
        select_parts(&mut app, &["R2"]);
        assert!(app.cross_select_sync());
        assert_eq!(board_selection(&app), ["R2"]);
    }

    #[test]
    fn two_selected_parts_select_their_footprints() {
        let mut app = WorkbenchApp::new_headless_demo();
        select_parts(&mut app, &["R1", "C1"]);
        assert!(app.cross_select_sync());
        assert_eq!(board_selection(&app), ["C1", "R1"]);
        // Only the components move: no document is opened and the active one does not change.
        assert!(app.active.is_none());
        assert!(app.tabs.is_empty());
    }

    #[test]
    fn two_selected_footprints_select_their_parts() {
        let mut app = WorkbenchApp::new_headless_demo();
        select_footprints(&mut app, &["R1", "C1"]);
        assert!(app.cross_select_sync());
        assert_eq!(schematic_selection(&app), ["C1", "R1"]);
    }

    #[test]
    fn deselecting_clears_the_other_side() {
        let mut app = WorkbenchApp::new_headless_demo();
        select_parts(&mut app, &["R1", "C1"]);
        app.cross_select_sync();
        assert_eq!(board_selection(&app), ["C1", "R1"]);
        // Clicking empty space on the schematic: nothing selected there, so nothing on the board.
        select_parts(&mut app, &[]);
        assert!(app.cross_select_sync());
        assert!(board_selection(&app).is_empty());
    }

    #[test]
    fn selection_does_not_bounce_back() {
        let mut app = WorkbenchApp::new_headless_demo();
        select_parts(&mut app, &["U1"]);
        assert!(app.cross_select_sync());
        // The next frames see the same selection on both sides: nothing changes again.
        assert!(!app.cross_select_sync());
        assert!(!app.cross_select_sync());
        assert_eq!(board_selection(&app), ["U1"]);
        assert_eq!(schematic_selection(&app), ["U1"]);
    }

    #[test]
    fn switching_documents_finds_the_counterparts_selected() {
        let mut app = WorkbenchApp::new_headless_demo();
        select_parts(&mut app, &["D1"]);
        app.cross_select_sync();
        app.open_doc(PCB);
        assert_eq!(board_selection(&app), ["D1"]);
    }
}
