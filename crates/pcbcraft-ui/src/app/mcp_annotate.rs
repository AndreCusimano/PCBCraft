//! MCP tools for annotation: `annotate` and `reset_duplicates`. Also the project-wide
//! annotation run that Tools > Annotate uses, with undo on every sheet and the board it touches.

use super::*;
use crate::model::{Pcb, Project, Sheet};
use crate::sheet::annotate::{self, AnnotateOrder};

/// A part or footprint designator snapshot: (uid, designator) per object.
type Designators = Vec<(u64, String)>;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    vec![
        json!({
            "name": "annotate",
            "description": "Number the parts of a project's schematics across all sheets (Tools > Annotate). order: down_then_across (default: columns left to right, top to bottom in each), up_then_across, across_then_down, across_then_up. keep_existing keeps valid, unique designators (R5 stays R5) and numbers the rest into the free gaps. update_board also renames the linked board footprints to the new designators (otherwise Update PCB proposes it). Power symbols are not touched. Undoable. Returns the changes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "order": {"type": "string", "enum": ["down_then_across", "up_then_across", "across_then_down", "across_then_up"], "description": "Numbering order (default down_then_across)"},
                    "keep_existing": {"type": "boolean", "description": "Keep valid unique designators (default false: renumber everything)"},
                    "update_board": {"type": "boolean", "description": "Also rename the linked board footprints (default false)"}
                },
                "required": []
            }
        }),
        json!({
            "name": "reset_duplicates",
            "description": "Fix duplicated designators in a project: every later occurrence of a duplicated designator becomes prefix? and is numbered again; the first occurrence and other valid unique designators are kept. Power symbols are not touched. Undoable. Returns the changes (uid, before, after).",
            "inputSchema": {"type": "object", "properties": {"project": project}, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_annotate(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "annotate" => self.annotate_tool(a),
            "reset_duplicates" => self.reset_duplicates_tool(a),
            _ => return None,
        };
        Some(r)
    }

    fn annotate_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let order = match a.get("order").and_then(|v| v.as_str()) {
            None => AnnotateOrder::DownThenAcross,
            Some(s) => AnnotateOrder::parse(s).ok_or_else(|| format!("Unknown order '{s}'"))?,
        };
        let keep = a.get("keep_existing").and_then(Value::as_bool).unwrap_or(false);
        let board = a.get("update_board").and_then(Value::as_bool).unwrap_or(false);
        let (changes, board_changes) = self.annotate_project(pi, order, keep, board);
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "order": order.name(),
            "keep_existing": keep,
            "count": changes.len(),
            "changes": self.change_list(pi, &changes),
            "board_footprints_renamed": board_changes,
        }))
    }

    fn reset_duplicates_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let changes = self.reset_duplicates_project(pi);
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "count": changes.len(),
            "changes": self.change_list(pi, &changes),
        }))
    }

    /// The changes as JSON objects, each with the document the part is on.
    fn change_list(&self, pi: usize, changes: &[(u64, String, String)]) -> Vec<Value> {
        changes
            .iter()
            .map(|(uid, old, new)| {
                let document = self.ws.projects[pi]
                    .docs
                    .iter()
                    .find(|d| matches!(&d.kind, DocKind::Sheet(s) if s.parts.iter().any(|p| p.uid == *uid)))
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                json!({"part_uid": uid, "document": document, "from": old, "to": new})
            })
            .collect()
    }

    /// Annotates project `pi` (Tools > Annotate and `annotate`). Returns the changes and the number
    /// of board footprints renamed (0 unless `update_board`).
    pub(super) fn annotate_project(&mut self, pi: usize, order: AnnotateOrder, keep_existing: bool, update_board: bool) -> (Vec<(u64, String, String)>, usize) {
        self.with_project_undo(pi, |p, lib| annotate::run(p, order, keep_existing, update_board, lib))
    }

    /// Fixes duplicated designators in project `pi` with undo (see `annotate::reset_duplicates`).
    pub(super) fn reset_duplicates_project(&mut self, pi: usize) -> Vec<(u64, String, String)> {
        self.with_project_undo(pi, |p, _| annotate::reset_duplicates(p))
    }

    /// Runs `f` on project `pi` (with the libraries). Every sheet whose designators changed gets an
    /// undo step, and so does the board when its footprint designators changed; the modified flags
    /// of those documents are set and the messages panel gets a line.
    fn with_project_undo<R>(&mut self, pi: usize, f: impl FnOnce(&mut Project, &crate::library::Library) -> R) -> R {
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        let sheets_before: Vec<(u64, Designators, Sheet)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some((d.id, s.parts.iter().map(|p| (p.uid, p.designator.clone())).collect(), (**s).clone())),
                _ => None,
            })
            .collect();
        let board_before: Option<(u64, Designators, Pcb)> = self.ws.projects[pi].docs.iter().find_map(|d| match &d.kind {
            DocKind::Pcb(b) => Some((d.id, b.footprints.iter().map(|f| (f.sch_uid, f.designator.clone())).collect(), (**b).clone())),
            _ => None,
        });
        let r = f(&mut self.ws.projects[pi], &self.lib);

        let name = self.ws.projects[pi].name.clone();
        let mut touched = 0;
        for (id, before_des, before) in sheets_before {
            let after: Vec<(u64, String)> = match self.ws.projects[pi].docs.iter().find(|d| d.id == id).map(|d| &d.kind) {
                Some(DocKind::Sheet(s)) => s.parts.iter().map(|p| (p.uid, p.designator.clone())).collect(),
                _ => continue,
            };
            if after != before_des {
                let st = self.state(id);
                st.sheet.undo.push(before);
                st.sheet.redo.clear();
                st.modified = true;
                touched += 1;
            }
        }
        if let Some((id, before_des, before)) = board_before {
            let after: Vec<(u64, String)> = match self.ws.projects[pi].docs.iter().find(|d| d.id == id).map(|d| &d.kind) {
                Some(DocKind::Pcb(b)) => b.footprints.iter().map(|f| (f.sch_uid, f.designator.clone())).collect(),
                _ => Vec::new(),
            };
            if after != before_des {
                let st = self.state(id);
                st.pcb.undo.push(before);
                st.pcb.redo.clear();
                st.modified = true;
                touched += 1;
            }
        }
        if touched > 0 {
            self.status = format!("Annotated {name}");
        }
        r
    }
}
