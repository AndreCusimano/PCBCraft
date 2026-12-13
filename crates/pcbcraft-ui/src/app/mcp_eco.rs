//! MCP tools for schematic ↔ board changes (eco_diff, eco_apply, update_schematics). Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::netlist::eco::{self, EcoChange};
use crate::netlist::{self, Netlist};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    vec![
        json!({
            "name": "eco_diff",
            "description": "List the changes that bring the project's PCB in line with its schematic (Update PCB as a list): components added, removed, renamed or changed, nets, and pad connections. Each change has an index to pass to eco_apply.",
            "inputSchema": {"type": "object", "properties": {"project": project}, "required": []}
        }),
        json!({
            "name": "eco_apply",
            "description": "Apply the Update PCB changes of a project to its PCB, all of them or the listed indices from eco_diff. Undoable. Returns one message per change.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "indices": {"type": "array", "items": {"type": "integer", "minimum": 0}, "description": "Indices from eco_diff; omit for all changes"}
                },
                "required": []
            }
        }),
        json!({
            "name": "update_schematics",
            "description": "Carry designator and value edits made on the PCB's linked footprints back to the schematic parts (Update Schematics). Undoable. Returns the parts changed.",
            "inputSchema": {"type": "object", "properties": {"project": project}, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_eco(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "eco_diff" => self.eco_tool_diff(a),
            "eco_apply" => self.eco_tool_apply(a),
            "update_schematics" => self.eco_tool_update_schematics(a),
            _ => return None,
        };
        Some(r)
    }

    /// The project a tool works on: its `project` argument, else the open project, else the last one.
    fn eco_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = a.get("project").and_then(|v| v.as_str()) {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || stem(&p.name).eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }

    /// The id of the project's board, if it has one.
    fn eco_board_id(&self, pi: usize) -> Option<u64> {
        self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id)
    }

    /// Runs Update PCB for project `pi`: the changes against its netlist, the chosen ones (`only`
    /// indices of the diff; None = all) applied to the board with an undo step, and one message per
    /// change posted to the Messages panel. Creates the board when there is none.
    /// Returns (board id, number of changes applied, messages).
    pub(super) fn eco_run(&mut self, pi: usize, only: Option<&[usize]>) -> Result<(u64, usize, Vec<String>), String> {
        // A general component the project uses is copied into its library first (component, symbol, footprints and
        // template), so the project places its own copy from now on.
        let missing = crate::project::projlib_ops::missing_general(&self.ws.projects[pi], &self.lib);
        if !missing.is_empty() {
            let doc = crate::project::projlib_ops::ensure_doc(&mut self.ws, pi);
            let hist = self.projlib_hist.entry(doc).or_default();
            for name in &missing {
                if let Err(e) = crate::project::projlib_ops::adopt_component(&mut self.ws, pi, &self.lib, hist, name) {
                    self.status = e;
                }
            }
            self.state(doc).modified = true;
            self.localize_projlib_models(pi);
        }
        let netlist = netlist::extract(&self.ws.projects[pi], &self.lib);
        // The project library (cloned: the board is borrowed mutably below) comes first in footprint lookups.
        let plib = crate::project::lookup::project_library(&self.ws.projects[pi]).cloned();
        let board_id = self.eco_board_id(pi);
        let changes = match board_id.and_then(|id| find_doc(&self.ws, id)) {
            Some(Document { kind: DocKind::Pcb(board), .. }) => eco::diff(&netlist, board),
            _ => eco::diff(&netlist, &Pcb::default()),
        };
        let chosen: Vec<EcoChange> = match only {
            None => changes,
            Some(ix) => {
                let mut v = vec![];
                for &i in ix {
                    match changes.get(i) {
                        Some(c) => v.push(c.clone()),
                        None => return Err(format!("No change with index {i}; the diff has {} change(s)", changes.len())),
                    }
                }
                v
            }
        };
        let pcb_id = match board_id {
            Some(id) => id,
            None => self.add_doc(pi, NewKind::Pcb),
        };
        self.state(pcb_id);
        let doc_name = find_doc(&self.ws, pcb_id).map(|d| d.name.clone()).unwrap_or_default();
        let before = match find_doc(&self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(board), .. }) => Some((**board).clone()),
            _ => None,
        };
        let msgs = match find_doc_mut(&mut self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(board), .. }) => eco::apply_in(board, &chosen, &netlist, &self.lib, plib.as_ref()),
            _ => vec![],
        };
        // New footprints get their uids now, then the sheet rooms take their members.
        if !chosen.is_empty() {
            self.ws.assign_uids();
            if let Some(Document { kind: DocKind::Pcb(board), .. }) = find_doc_mut(&mut self.ws, pcb_id) {
                eco::sync_room_members(board, &netlist);
            }
        }
        if !chosen.is_empty() {
            if let Some(before) = before {
                let adds = chosen.iter().any(|c| matches!(c, EcoChange::AddComponent { .. }));
                let st = self.states.get_mut(&pcb_id).unwrap();
                st.pcb.undo.push(before);
                st.pcb.redo.clear();
                st.modified = true;
                st.pcb.edit_gen += 1;
                if adds {
                    st.pcb.fit = Fit::Content;
                }
            }
        }
        for m in &msgs {
            let class = if m.starts_with("Cannot") { MsgClass::Warning } else { MsgClass::Info };
            self.add_message(class, &doc_name, "Update PCB", m.clone(), Some(pcb_id));
        }
        let text = if chosen.is_empty() {
            "Update finished: nothing to change".to_string()
        } else {
            format!("Update finished: {} change(s) applied", chosen.len())
        };
        self.add_message(MsgClass::Info, &doc_name, "Update PCB", text, Some(pcb_id));
        Ok((pcb_id, chosen.len(), msgs))
    }

    fn eco_tool_diff(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.eco_project(a)?;
        let netlist: Netlist = netlist::extract(&self.ws.projects[pi], &self.lib);
        let changes = match self.eco_board_id(pi).and_then(|id| find_doc(&self.ws, id)) {
            Some(Document { kind: DocKind::Pcb(board), .. }) => eco::diff(&netlist, board),
            _ => eco::diff(&netlist, &Pcb::default()),
        };
        let rows: Vec<Value> = changes
            .iter()
            .enumerate()
            .map(|(i, c)| json!({"index": i, "description": c.describe(), "change": c}))
            .collect();
        Ok(json!({"project": self.ws.projects[pi].name, "count": rows.len(), "changes": rows}))
    }

    fn eco_tool_apply(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.eco_project(a)?;
        let only: Option<Vec<usize>> = match a.get("indices") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let arr = v.as_array().ok_or_else(|| "indices must be a list of numbers".to_string())?;
                let mut out = vec![];
                for x in arr {
                    out.push(x.as_u64().ok_or_else(|| "indices must be whole numbers".to_string())? as usize);
                }
                Some(out)
            }
        };
        let (board_id, applied, messages) = self.eco_run(pi, only.as_deref())?;
        Ok(json!({"project": self.ws.projects[pi].name, "board": board_id, "applied": applied, "messages": messages}))
    }

    fn eco_tool_update_schematics(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.eco_project(a)?;
        let rows = self.eco_update_schematics(pi)?;
        Ok(json!({"project": self.ws.projects[pi].name, "count": rows.len(), "changed": rows}))
    }

    /// Update Schematics for project `pi` (Design menu and the MCP tool): the board's designator and comment changes
    /// go to the schematic parts they are linked to, one undo step per sheet, one message per change. Returns the
    /// rows of what changed: {document, part_uid, field, from, to}.
    pub(super) fn eco_update_schematics(&mut self, pi: usize) -> Result<Vec<Value>, String> {
        let netlist = netlist::extract(&self.ws.projects[pi], &self.lib);
        let back = match self.eco_board_id(pi).and_then(|id| find_doc(&self.ws, id)) {
            Some(Document { kind: DocKind::Pcb(board), .. }) => eco::back_annotate(&netlist, board),
            _ => return Err(format!("{} has no PCB to take changes from", self.ws.projects[pi].name)),
        };
        let sheet_ids: Vec<u64> = self.ws.projects[pi]
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
            .map(|d| d.id)
            .collect();
        let mut rows: Vec<Value> = vec![];
        for id in sheet_ids {
            let mut snapshot: Option<Sheet> = None;
            let mut texts: Vec<String> = vec![];
            let mut doc_name = String::new();
            if let Some(Document {
                name, kind: DocKind::Sheet(s), ..
            }) = find_doc_mut(&mut self.ws, id)
            {
                doc_name = name.clone();
                let orig: Sheet = (**s).clone();
                for (uid, field, new) in &back {
                    let Some(p) = s.parts.iter_mut().find(|p| p.uid == *uid) else { continue };
                    let (from, slot): (String, &mut String) = match field.as_str() {
                        "designator" => (p.designator.clone(), &mut p.designator),
                        "value" => (p.value.clone(), &mut p.value),
                        _ => continue,
                    };
                    if from == *new {
                        continue;
                    }
                    *slot = new.clone();
                    texts.push(format!("Part {uid} {field}: {from} -> {new}"));
                    rows.push(json!({"document": name, "part_uid": uid, "field": field, "from": from, "to": new}));
                }
                if !texts.is_empty() {
                    snapshot = Some(orig);
                }
            }
            if let Some(before) = snapshot {
                self.state(id);
                let st = self.states.get_mut(&id).unwrap();
                st.sheet.undo.push(before);
                st.sheet.redo.clear();
                st.modified = true;
            }
            for t in texts {
                self.add_message(MsgClass::Info, &doc_name, "Update Schematics", t, Some(id));
            }
        }
        Ok(rows)
    }
}
