//! Live sync between the schematic and the board of a project.
//!
//! Once per frame `live_sync_tick` compares a cheap change key of every document with the one seen at the
//! previous tick. A changed sheet is carried to the board with an ECO (`netlist::eco`), a board with a new or
//! deleted footprint is carried to the first sheet. Each application is one undo step on the changed document.
//! After applying, the keys of the touched documents are stored again, so the sync never answers its own
//! changes (no loops).

use super::*;
use crate::model::ProjectOptions;
use crate::netlist::eco;
use crate::netlist::{self};
use std::hash::{Hash, Hasher};

/// State of the live sync (kept in `WorkbenchApp.live`).
#[derive(Default)]
pub(super) struct LiveSync {
    /// Change key of each document at the last tick (a document seen for the first time only gets a key).
    keys: HashMap<u64, u64>,
    /// Footprints of each board at the last tick: footprint uid -> linked part uid.
    known: HashMap<u64, HashMap<u64, u64>>,
    /// Project options of each board's project at the last tick (keyed by the board). Class Generation
    /// ("Create Room") lives here, not in the sheets, so a change of it is a sync trigger of its own.
    options: HashMap<u64, ProjectOptions>,
    /// Last changes made by the sync (newest last).
    pub(super) log: Vec<String>,
    /// Number of sync steps applied since start.
    pub(super) steps: usize,
}

fn hash_of<T: Hash>(t: T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

impl WorkbenchApp {
    fn live_key(&self, id: u64) -> u64 {
        let st = self.states.get(&id);
        match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => {
                let (u, r) = st.map_or((0, 0), |x| (x.sheet.undo.len(), x.sheet.redo.len()));
                let names: usize = s.parts.iter().map(|p| p.designator.len() + p.value.len() + p.symbol.len()).sum();
                let wire_pts: usize = s.wires.iter().map(|w| w.points.len()).sum();
                hash_of((
                    u,
                    r,
                    s.parts.len(),
                    s.wires.len(),
                    s.labels.len(),
                    s.junctions.len(),
                    s.ports.len(),
                    names,
                    wire_pts,
                ))
            }
            Some(DocKind::Pcb(p)) => {
                let (g, u, r) = st.map_or((0, 0, 0), |x| (x.pcb.edit_gen, x.pcb.undo.len(), x.pcb.redo.len()));
                let names: usize = p.footprints.iter().map(|f| f.designator.len() + f.footprint.len() + f.comment.len()).sum();
                hash_of((g, u, r, p.footprints.len(), names))
            }
            _ => 0,
        }
    }

    fn live_known(&self, pcb_id: u64) -> HashMap<u64, u64> {
        match find_doc(&self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => p.footprints.iter().filter(|f| f.uid != 0).map(|f| (f.uid, f.sch_uid)).collect(),
            _ => HashMap::new(),
        }
    }

    fn live_note(&mut self, text: String) {
        self.live.steps += 1;
        self.live.log.push(text);
        if self.live.log.len() > 20 {
            self.live.log.remove(0);
        }
    }

    /// One sync pass, called every frame. Does nothing while a drag or a mouse button is held.
    pub(super) fn live_sync_tick(&mut self, ctx: &egui::Context) {
        // Always on: the schematic and the board are kept in sync. `Prefs::live_sync` is ignored.
        if ctx.input(|i| i.pointer.any_down()) || self.states.values().any(|s| s.sheet.drag.is_some()) {
            return;
        }
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        let synced: Vec<usize> = (0..self.ws.projects.len()).filter(|&pi| !is_library_items(&self.ws.projects[pi])).collect();
        let steps = self.live.steps;
        for pi in synced {
            self.live_sync_project(pi);
        }
        // The sync runs after this frame's drawing: a change it made is seen only once another frame is drawn.
        if self.live.steps != steps {
            ctx.request_repaint();
        }
    }

    fn live_sync_project(&mut self, pi: usize) {
        let docs = &self.ws.projects[pi].docs;
        let sheets: Vec<u64> = docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.id).collect();
        let Some(pcb_id) = docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id) else {
            return;
        };
        if sheets.is_empty() {
            return;
        }
        let mut sheets_changed = false;
        for &s in &sheets {
            let k = self.live_key(s);
            if matches!(self.live.keys.insert(s, k), Some(old) if old != k) {
                sheets_changed = true;
            }
        }
        let pk = self.live_key(pcb_id);
        let pcb_changed = matches!(self.live.keys.insert(pcb_id, pk), Some(old) if old != pk);
        let now_opts = self.ws.projects[pi].options.clone();
        let opts_changed = matches!(self.live.options.insert(pcb_id, now_opts.clone()), Some(old) if old != now_opts);
        if !self.live.known.contains_key(&pcb_id) {
            // Footprints that match a part by designator are linked first, so their removal is seen later.
            let netlist = netlist::extract(&self.ws.projects[pi], &self.lib);
            if let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
                eco::link_by_designator(b, &netlist);
            }
            let k = self.live_known(pcb_id);
            self.live.known.insert(pcb_id, k);
            return;
        }
        if !sheets_changed && !pcb_changed && !opts_changed {
            return;
        }
        if pcb_changed {
            self.live_board_to_sheet(pcb_id, sheets[0], &sheets);
        }
        self.live_sheet_to_board(pi, pcb_id);
        // Store the keys again: what the sync changed must not start the opposite sync.
        for &s in sheets.iter().chain(std::iter::once(&pcb_id)) {
            let k = self.live_key(s);
            self.live.keys.insert(s, k);
        }
        let k = self.live_known(pcb_id);
        self.live.known.insert(pcb_id, k);
    }

    /// Schematic -> board: the ECO changes of the project, as one undo step of the board.
    fn live_sheet_to_board(&mut self, pi: usize, pcb_id: u64) {
        let netlist = netlist::extract(&self.ws.projects[pi], &self.lib);
        let plib = crate::project::lookup::project_library(&self.ws.projects[pi]).cloned();
        if let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
            eco::link_by_designator(b, &netlist);
        }
        let (changes, before) = match find_doc(&self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => (eco::diff(&netlist, b), (**b).clone()),
            _ => return,
        };
        if changes.is_empty() {
            return;
        }
        if let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
            eco::apply_in(b, &changes, &netlist, &self.lib, plib.as_ref());
        }
        self.state(pcb_id);
        let st = self.states.get_mut(&pcb_id).unwrap();
        st.pcb.undo.push(before);
        st.pcb.redo.clear();
        st.modified = true;
        st.pcb.edit_gen += 1;
        self.uids_dirty = true;
        self.ws.assign_uids();
        if let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
            eco::sync_room_members(b, &netlist);
        }
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        let text = format!("Schematic -> board: {}", changes.iter().map(|c| c.describe()).collect::<Vec<_>>().join("; "));
        self.live_note(text);
    }

    /// Board -> schematic: footprints added without a part get one, deleted footprints take their part away.
    fn live_board_to_sheet(&mut self, pcb_id: u64, first_sheet: u64, sheets: &[u64]) {
        let known = self.live.known.get(&pcb_id).cloned().unwrap_or_default();
        let (fps, defs) = match find_doc(&self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => (b.footprints.clone(), b.fp_defs.clone()),
            _ => return,
        };
        let has_part = |app: &WorkbenchApp, uid: u64| {
            uid != 0
                && sheets
                    .iter()
                    .any(|&s| matches!(find_doc(&app.ws, s), Some(Document { kind: DocKind::Sheet(sh), .. }) if sh.parts.iter().any(|p| p.uid == uid)))
        };
        let present: HashSet<u64> = fps.iter().map(|f| f.uid).collect();
        // Deleted footprints -> their parts.
        let removed: Vec<u64> = known.iter().filter(|(u, s)| !present.contains(u) && **s != 0).map(|(_, s)| *s).collect();
        for part_uid in removed {
            for &sid in sheets {
                if !has_part(self, part_uid) {
                    break;
                }
                let des = self.live_edit_sheet(sid, |s| {
                    let i = s.parts.iter().position(|p| p.uid == part_uid)?;
                    Some(s.parts.remove(i).designator)
                });
                if let Some(d) = des {
                    self.live_note(format!("Board -> schematic: removed part {d}"));
                }
            }
        }
        // New footprints -> parts.
        let mut links: Vec<(u64, u64)> = vec![];
        for f in &fps {
            if f.uid == 0 || known.contains_key(&f.uid) || has_part(self, f.sch_uid) {
                continue;
            }
            let dup = !f.designator.is_empty()
                && sheets.iter().any(|&s| matches!(find_doc(&self.ws, s), Some(Document { kind: DocKind::Sheet(sh), .. }) if sh.parts.iter().any(|p| p.designator == f.designator)));
            if dup {
                continue; // the ECO links it by designator
            }
            let mut pads: Vec<String> = defs
                .get(&f.footprint)
                .cloned()
                .or_else(|| self.lib.footprint(&f.footprint))
                .map(|d| d.pads.iter().map(|p| p.number.clone()).filter(|n| !n.is_empty()).collect())
                .unwrap_or_default();
            pads.dedup();
            let comp = self
                .lib
                .items
                .iter()
                .find(|c| c.symbol.is_some() && c.footprints.contains(&f.footprint))
                .cloned();
            let uid = self.new_uid();
            let (fpname, comment, des) = (f.footprint.clone(), f.comment.clone(), f.designator.clone());
            let lib_sym = comp.as_ref().and_then(|c| c.symbol.as_ref()).and_then(|n| self.lib.symbol(n));
            let comp_name = comp.as_ref().map(|c| c.name.clone()).unwrap_or_default();
            let (cvalue, cparams) = comp.as_ref().map(|c| (c.value.clone(), c.params.clone())).unwrap_or_default();
            let comp_alt = comp.as_ref().map_or(0, |c| c.symbol_alt);
            // Designators of the other schematics of the project: a new one is numbered after them too.
            let others = crate::project::lookup::project_of_doc(&self.ws, first_sheet)
                .map(|p| sheet::other_designators(p, first_sheet))
                .unwrap_or_default();
            let added = self.live_edit_sheet(first_sheet, |s| {
                let def = lib_sym.unwrap_or_else(|| generic_symbol(&pads, &des));
                let prefix = if def.prefix.is_empty() { "U".to_string() } else { def.prefix.clone() };
                let name = def.name.clone();
                s.symbols.entry(name.clone()).or_insert(def);
                let designator = if des.is_empty() {
                    sheet::next_designator(s.parts.iter().map(|p| p.designator.as_str()).chain(others.iter().map(String::as_str)), &prefix)
                } else {
                    des.clone()
                };
                let (hw, hh) = s
                    .symbols
                    .get(&name)
                    .map_or((40.0, 40.0), |d| ((d.bbox[1][0] - d.bbox[0][0]) / 2.0, (d.bbox[1][1] - d.bbox[0][1]) / 2.0));
                let pos = match content_extent(s) {
                    Some((min_y, max_x)) => [((max_x + 60.0 + hw) / 10.0).round() * 10.0, ((min_y + hh) / 10.0).round() * 10.0],
                    None => [200.0, 200.0],
                };
                let value = if !comment.is_empty() {
                    comment.clone()
                } else if !cvalue.is_empty() {
                    cvalue.clone()
                } else {
                    s.symbols.get(&name).map(|d| d.default_value.clone()).unwrap_or_default()
                };
                // The component's default alternative (0 when the symbol has no such alternative).
                let alt = s.symbols.get(&name).map_or(0, |d| if comp_alt < d.alt_count() { comp_alt } else { 0 });
                s.parts.push(Part {
                    uid,
                    symbol: name,
                    pos,
                    rot: 0,
                    designator: designator.clone(),
                    value,
                    description: String::new(),
                    component: comp_name.clone(),
                    mirror_x: false,
                    mirror_y: false,
                    part: 0,
                    alt,
                    params: cparams.clone(),
                    ..Default::default()
                });
                Some(designator)
            });
            if let Some(d) = added {
                links.push((f.uid, uid));
                self.live_note(format!("Board -> schematic: added part {d} ({fpname})"));
            }
        }
        if !links.is_empty() {
            if let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
                for (fu, pu) in links {
                    if let Some(f) = b.footprints.iter_mut().find(|f| f.uid == fu) {
                        f.sch_uid = pu;
                    }
                }
            }
        }
    }

    /// Runs `f` on a sheet as one undo step (nothing is stored when `f` returns None).
    fn live_edit_sheet<R>(&mut self, id: u64, f: impl FnOnce(&mut Sheet) -> Option<R>) -> Option<R> {
        self.state(id);
        let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc_mut(&mut self.ws, id) else {
            return None;
        };
        let before = (**s).clone();
        let out = f(s);
        if out.is_some() {
            let st = self.states.get_mut(&id).unwrap();
            st.sheet.undo.push(before);
            st.sheet.redo.clear();
            st.modified = true;
        } else {
            **s = before;
        }
        out
    }
}

/// (min y, max x) of what is on the sheet: parts with their symbol box, wires and net labels.
fn content_extent(s: &Sheet) -> Option<(f32, f32)> {
    let mut pts: Vec<[f32; 2]> = vec![];
    for p in &s.parts {
        let r = s.symbols.get(&p.symbol).map_or(40.0, |d| {
            d.bbox[0][0].abs().max(d.bbox[1][0].abs()).max(d.bbox[0][1].abs()).max(d.bbox[1][1].abs())
        });
        pts.push([p.pos[0] - r, p.pos[1] - r]);
        pts.push([p.pos[0] + r, p.pos[1] + r]);
    }
    pts.extend(s.wires.iter().flat_map(|w| w.points.iter().copied()));
    pts.extend(s.labels.iter().map(|l| l.pos));
    if pts.is_empty() {
        return None;
    }
    let min_y = pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = pts.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
    Some((min_y, max_x))
}

/// A generic symbol with one pin per pad number (half on each side).
fn generic_symbol(pads: &[String], des: &str) -> SymbolDef {
    let n = pads.len().max(1);
    let left = n.div_ceil(2);
    let right = n - left;
    let rows = left.max(right).max(1);
    let hh = 10.0 * rows as f32 + 10.0;
    let mut pins = vec![];
    for (i, num) in pads.iter().enumerate() {
        let (side, row) = if i < left { (0, i) } else { (1, i - left) };
        let y = -hh + 20.0 + 20.0 * row as f32;
        let (x, dir) = if side == 0 { (-40.0, 0) } else { (40.0, 2) };
        pins.push(PinDef {
            number: num.clone(),
            name: String::new(),
            ptype: PinType::Passive,
            pos: [x, y],
            len: 10.0,
            dir,
            show_number: true,
            show_name: false,
            part: 0,
        });
    }
    let prefix: String = des.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    SymbolDef {
        name: format!("Generic {}-pin", pads.len()),
        description: "Generic symbol made from a footprint".into(),
        prefix: if prefix.is_empty() { "U".into() } else { prefix },
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[-40.0, -hh], [40.0, hh]],
        pins,
        graphics: vec![SymGraphic::Polygon {
            pts: vec![[-30.0, -hh], [30.0, -hh], [30.0, hh], [-30.0, hh]],
            filled: true,
            style: Default::default(),
        }],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

impl WorkbenchApp {
    /// Once per frame: every open board whose edits moved its counter since the last run gets its
    /// board shape reconciled (`pcb::reconcile_shape`). This catches the edits that no single path
    /// reconciles (ECO, live sync, paste). A board whose outline changed asks for a repaint.
    pub(super) fn reconcile_board_shapes(&mut self, ctx: &egui::Context) {
        let ids: Vec<u64> = self.states.keys().copied().collect();
        for id in ids {
            let Some(st) = self.states.get_mut(&id) else { continue };
            // Cheap gate: only a board whose edit counter moved since its last reconcile is looked at.
            if st.pcb.shape_gen == Some(st.pcb.edit_gen) {
                continue;
            }
            let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut self.ws, id) else {
                continue;
            };
            let before = st.pcb.edit_gen;
            pcb::reconcile_shape(p, &mut st.pcb);
            if st.pcb.edit_gen != before {
                ctx.request_repaint();
            }
        }
    }
}
