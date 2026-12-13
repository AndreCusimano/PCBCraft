//! MCP tools for stackupdoc, and the app side of the stack-up documents: the per-frame
//! sync between linked boards and their documents, undo steps for the boards that take a new stack, and
//! undo/redo that keeps the document in step. The core is `project::stackup_doc`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::stackup_ops::PresetKind;
use crate::project::stackup_doc;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "create_stackup_doc",
            "description": "Creates a project stack-up document. from \"board\" (default) copies the stack of a PCB and links that board to it (one undo step). from \"preset\" builds a stack like apply_stackup_preset and links no board; link boards with link_board_stackup.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "from": {"type": "string", "enum": ["board", "preset"], "description": "Where the stack comes from. Default \"board\""},
                    "document": {"type": "string", "description": "The PCB to copy (from board): name or id. Default: the active PCB"},
                    "project": {"type": "string", "description": "Project name or 0-based index. Default: the board's project, else the active one"},
                    "layers": {"type": "integer", "description": "Copper layer count (from preset; even)"},
                    "thickness": {"type": "number", "description": "Total thickness in mm (from preset). Default 1.6"},
                    "hdi": {"type": "string", "description": "\"standard\" (default), \"1+N+1\" or \"2+N+2\" (from preset)"}
                }
            }
        }),
        json!({
            "name": "link_board_stackup",
            "description": "Links a PCB to a project stack-up document (its stack is copied into the board; one undo step), or unlinks it. Unlinking keeps the board's own copy of the stack.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "The PCB: name or id. Default: the active PCB"},
                    "stackup": {"description": "The stack-up document (name or id) of the same project; \"none\" or null unlinks", "anyOf": [{"type": "string"}, {"type": "integer"}, {"type": "null"}]}
                }
            }
        }),
        json!({
            "name": "get_stackup_doc",
            "description": "Reads a stack-up document (by 'stackup': name or id) or the stack a PCB uses (by 'document', default the active PCB): layers, drill pairs, impedance profile count, and the boards linked to it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "stackup": {"type": "string", "description": "Stack-up document name or id"},
                    "document": {"type": "string", "description": "PCB name or id, when no stackup is given"}
                }
            }
        }),
        json!({
            "name": "solve_impedance_dimension",
            "description": "Inverse impedance calculation (the fx button of the Layer Stack Manager): sets the width or the gap of one layer of an impedance profile of a stack-up document so that the layer gives the profile's target impedance, the other values kept. The gap exists for differential profiles. When no value within the limits reaches the target (width 0.001-10 mm, gap 0.02-10 mm) it returns an error and changes nothing. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "The stack-up document: name or id. Default: the active one"},
                    "profile": {"description": "Impedance profile: name or 1-based number. Default: the first", "anyOf": [{"type": "string"}, {"type": "integer"}]},
                    "layer": {"type": "string", "description": "Copper layer of the profile, e.g. \"Top Layer\", \"Top\", \"Mid-Layer 1\""},
                    "solve": {"type": "string", "enum": ["width", "gap", "coplanar gap"], "description": "Which dimension to solve"}
                },
                "required": ["layer", "solve"]
            }
        }),
        json!({
            "name": "save_stackup_part_to_library",
            "description": "Saves a part of a stack-up document to the general library: the whole stack (part \"stackup\"), the impedance profiles (\"impedance\") or the via types (\"vias\"), as a named item for later projects. An existing user item of the same name is replaced.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "The stack-up document: name or id. Default: the active one"},
                    "part": {"type": "string", "enum": ["stackup", "impedance", "vias"]},
                    "name": {"type": "string", "description": "Item name in the library"},
                    "description": {"type": "string"}
                },
                "required": ["part", "name"]
            }
        }),
        json!({
            "name": "load_stackup_part_from_library",
            "description": "Loads a library item into a stack-up document, replacing that part: the whole stack (\"stackup\"), the impedance profiles (\"impedance\") or the via types (\"vias\"). Layers the stack lacks are linked by position, with a warning in the result. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "The stack-up document: name or id. Default: the active one"},
                    "part": {"type": "string", "enum": ["stackup", "impedance", "vias"]},
                    "name": {"type": "string", "description": "Item name in the library"}
                },
                "required": ["part", "name"]
            }
        }),
    ]
}

/// A stack as JSON: rows from the top, with the total thickness and the counts of drill pairs and profiles.
fn stack_json(stack: &Stackup) -> Value {
    let rows: Vec<Value> = stack
        .layers
        .iter()
        .enumerate()
        .map(|(i, r)| {
            json!({
                "row": i,
                "name": r.name,
                "kind": r.kind.label(),
                "thickness_mm": r.thickness.mm64(),
                "material": r.material,
                "dk": r.dk,
                "layer": r.layer.map(|l| l.name()),
                "plane": r.plane,
            })
        })
        .collect();
    json!({
        "layers": rows,
        "total_thickness_mm": stack.total_thickness().mm64(),
        "copper_layers": stack.copper_layers().iter().map(|l| l.name()).collect::<Vec<String>>(),
        "drill_pairs": stack.drill_pairs.len(),
        "impedance_profiles": stack.impedance.len(),
    })
}

/// Whether two layer names mean the same layer: "Top", "top layer" and "Top Layer" do; "Mid1" is "Mid-Layer 1".
fn same_layer_name(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.to_ascii_lowercase()
            .replace("layer", "")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    norm(a) == norm(b)
}

fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

impl WorkbenchApp {
    /// Brings the linked boards and stack-up documents of project `pi` in step (`stackup_doc::poll`). With
    /// `record`, each board that takes a new stack gets an undo step (its state before). Returns whether
    /// any board changed. Undo and redo call it with `record` false: the undo step itself is the change.
    pub(super) fn stackup_sync(&mut self, pi: usize, record: bool) -> bool {
        let states = &self.states;
        let gen_of = |id: u64| states.get(&id).map_or(0, |s| s.pcb.edit_gen);
        let synced = stackup_doc::poll(&mut self.ws.projects[pi], &self.stack_watch, &gen_of, record);
        let changed = !synced.is_empty();
        for s in synced {
            let st = self.state(s.board);
            if let Some(pre) = &s.before {
                crate::pcb::push_undo(pre, &mut st.pcb);
            }
            st.pcb.edit_gen += 1;
            st.modified = true;
        }
        let states = &self.states;
        self.stack_watch
            .remember(&self.ws.projects[pi], &|id| states.get(&id).map_or(0, |s| s.pcb.edit_gen));
        changed
    }

    /// Per-frame sync of every project that has a stack-up document. Returns whether a board changed.
    pub(super) fn sync_stackup_docs(&mut self) -> bool {
        let mut any = false;
        for pi in 0..self.ws.projects.len() {
            // the hidden Library Items project has no boards: its stack-up is the library item itself
            if is_library_items(&self.ws.projects[pi]) {
                continue;
            }
            if self.ws.projects[pi].docs.iter().any(|d| matches!(d.kind, DocKind::Stackup(_))) {
                any |= self.stackup_sync(pi, true);
            }
        }
        any
    }

    /// Undo or redo on the active board, then the stack-up sync (so an undone stack change reaches the
    /// document and the other linked boards, and an undone edit of another kind leaves the stack alone).
    pub(super) fn pcb_history(&mut self, step: impl FnOnce(&mut Pcb, &mut crate::pcb::PcbState) -> bool) {
        let Some(id) = self.active else { return };
        // A Place Selected Components run ends first: its footprint goes back to where it was.
        self.with_pcb(|p, st| {
            let stopped = crate::pcb::reposition::stop(p, st);
            step(p, st) || stopped
        });
        if let Some(pi) = project_of(&self.ws, id) {
            self.stackup_sync(pi, false);
        }
    }

    /// Runs `f` on the workspace as one undoable change to project `pi`: every board of the project whose
    /// stack-up or link changed gets one undo step (its state before `f`). Used by the MCP tools that link.
    pub(super) fn stackup_change<R>(&mut self, pi: usize, f: impl FnOnce(&mut Workspace, usize) -> Result<R, String>) -> Result<R, String> {
        let before: Vec<(u64, Pcb)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Pcb(p) => Some((d.id, (**p).clone())),
                _ => None,
            })
            .collect();
        let out = f(&mut self.ws, pi)?;
        for (id, old) in before {
            let now = self.ws.projects[pi].docs.iter().find(|d| d.id == id).and_then(|d| match &d.kind {
                DocKind::Pcb(p) => Some((p.stackup.clone(), p.stackup_doc)),
                _ => None,
            });
            if now.is_some_and(|(stack, link)| stack != old.stackup || link != old.stackup_doc) {
                let st = self.state(id);
                crate::pcb::push_undo(&old, &mut st.pcb);
                st.pcb.edit_gen += 1;
                st.modified = true;
            }
        }
        let states = &self.states;
        self.stack_watch
            .remember(&self.ws.projects[pi], &|id| states.get(&id).map_or(0, |s| s.pcb.edit_gen));
        Ok(out)
    }

    /// The project an MCP call means: its 'project' (name or index), else the project of `board`, else the
    /// active document's project, else the first one.
    fn stackup_project(&self, a: &Value, board: Option<u64>) -> Result<usize, String> {
        if let Some(q) = a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .ws
                .projects
                .iter()
                .enumerate()
                .find(|(i, p)| p.name.eq_ignore_ascii_case(q) || stem_of(&p.name).eq_ignore_ascii_case(q) || q.parse::<usize>().ok() == Some(*i))
                .map(|(i, _)| i)
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = board.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no project".into());
        }
        Ok(0)
    }

    /// The stack-up document of project `pi` called `key` (its id, its name or its name without extension).
    fn stackup_in(&self, pi: usize, key: &str) -> Result<u64, String> {
        let key = key.trim();
        let num = key.parse::<u64>().ok();
        self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| {
                matches!(d.kind, DocKind::Stackup(_)) && (Some(d.id) == num || d.name.eq_ignore_ascii_case(key) || stem_of(&d.name).eq_ignore_ascii_case(key))
            })
            .map(|d| d.id)
            .ok_or_else(|| format!("No stack-up document called '{key}' in this project"))
    }

    /// JSON of stack-up document `id` of project `pi`, with the boards linked to it.
    fn stackup_doc_json(&self, pi: usize, id: u64) -> Value {
        let proj = &self.ws.projects[pi];
        let name = proj.docs.iter().find(|d| d.id == id).map(|d| d.name.clone()).unwrap_or_default();
        let stack = crate::project::sync::stackup_doc(proj, id).map(stack_json).unwrap_or(Value::Null);
        let boards: Vec<String> = proj
            .docs
            .iter()
            .filter(|d| matches!(&d.kind, DocKind::Pcb(p) if p.stackup_doc == Some(id)))
            .map(|d| d.name.clone())
            .collect();
        json!({"id": id, "name": name, "project": proj.name, "linked_boards": boards, "stackup": stack})
    }

    fn mcp_create_stackup_doc(&mut self, a: &Value) -> Result<Value, String> {
        match a.get("from").and_then(Value::as_str).unwrap_or("board") {
            "board" => {
                let board = self.mcp_find_doc(a, Some(2))?;
                let pi = self.stackup_project(a, Some(board))?;
                let id = self.stackup_change(pi, |ws, pi| stackup_doc::create_from_board(ws, pi, board))?;
                Ok(self.stackup_doc_json(pi, id))
            }
            "preset" => {
                let pi = self.stackup_project(a, None)?;
                let layers = a
                    .get("layers")
                    .or_else(|| a.get("copper_layers"))
                    .and_then(Value::as_u64)
                    .ok_or("'layers' (the copper layer count) is required")? as usize;
                let thickness = match a.get("thickness") {
                    None | Some(Value::Null) => 1.6,
                    Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or("'thickness' must be a number (mm)")?,
                };
                let hdi = match a.get("hdi").and_then(Value::as_str) {
                    None => PresetKind::Standard,
                    Some(s) => PresetKind::parse(s).ok_or("'hdi' must be \"standard\", \"1+N+1\" or \"2+N+2\"")?,
                };
                let id = stackup_doc::create_from_preset(&mut self.ws, pi, layers, thickness, hdi)?;
                Ok(self.stackup_doc_json(pi, id))
            }
            other => Err(format!("'from' must be \"board\" or \"preset\", not '{other}'")),
        }
    }

    fn mcp_link_board_stackup(&mut self, a: &Value) -> Result<Value, String> {
        let board = self.mcp_find_doc(a, Some(2))?;
        let pi = self.stackup_project(a, Some(board))?;
        let link = match a.get("stackup") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.trim().is_empty() || s.trim().eq_ignore_ascii_case("none") => None,
            Some(Value::String(s)) => Some(self.stackup_in(pi, s)?),
            Some(Value::Number(n)) => Some(self.stackup_in(pi, &n.to_string())?),
            Some(_) => return Err("'stackup' must be a stack-up document (name or id), or \"none\"".into()),
        };
        self.stackup_change(pi, |ws, pi| stackup_doc::link(ws, pi, board, link))?;
        let name = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.id == board)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(json!({"board": name, "board_id": board, "stackup_doc": link}))
    }

    fn mcp_get_stackup_doc(&mut self, a: &Value) -> Result<Value, String> {
        if let Some(key) = a.get("stackup").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            for pi in 0..self.ws.projects.len() {
                if let Ok(id) = self.stackup_in(pi, key) {
                    return Ok(self.stackup_doc_json(pi, id));
                }
            }
            return Err(format!("No stack-up document called '{key}'"));
        }
        let board = self.mcp_find_doc(a, Some(2))?;
        let pi = self.stackup_project(a, Some(board))?;
        let proj = &self.ws.projects[pi];
        let Some(Document {
            name, kind: DocKind::Pcb(pcb), ..
        }) = proj.docs.iter().find(|d| d.id == board)
        else {
            return Err("The document is not a PCB".into());
        };
        let effective = crate::project::sync::effective_stackup(proj, pcb);
        Ok(json!({
            "board": name,
            "board_id": board,
            "stackup_doc": pcb.stackup_doc,
            "stackup": stack_json(effective),
        }))
    }

    /// The stack-up document an MCP call means ('document', else the active one).
    fn stackup_target(&self, a: &Value) -> Result<u64, String> {
        let id = self.mcp_find_doc(a, None)?;
        match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Stackup(_)) => Ok(id),
            _ => Err("The document is not a stack-up document".into()),
        }
    }

    /// Runs `f` on the stack of document `id`; when it succeeds and changes the stack, the old stack goes to
    /// the view's undo history (one step).
    fn stackup_edit<R>(&mut self, id: u64, f: impl FnOnce(&mut Stackup) -> Result<R, String>) -> Result<R, String> {
        let Some(DocKind::Stackup(stack)) = find_doc_mut(&mut self.ws, id).map(|d| &mut d.kind) else {
            return Err("The document is not a stack-up document".into());
        };
        let before = (**stack).clone();
        let out = f(stack)?;
        if **stack != before {
            let ds = self.state(id);
            ds.stack_pre.push(before);
            ds.modified = true;
        }
        Ok(out)
    }

    fn mcp_solve_impedance_dimension(&mut self, a: &Value) -> Result<Value, String> {
        use super::view_stackup_parts::{apply_solve, Dim};
        let id = self.stackup_target(a)?;
        let dim = a
            .get("solve")
            .and_then(Value::as_str)
            .and_then(Dim::from_key)
            .ok_or("'solve' must be \"width\" or \"gap\"")?;
        let layer_q = a.get("layer").and_then(Value::as_str).ok_or("'layer' is required")?;
        let profile_q = match a.get("profile") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => Some(v.to_string()),
        };
        self.stackup_edit(id, |stack| {
            let pi = match profile_q.as_deref().map(str::trim) {
                None | Some("") => 0,
                Some(q) => stack
                    .impedance
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(q))
                    .or_else(|| q.parse::<usize>().ok().filter(|n| (1..=stack.impedance.len()).contains(n)).map(|n| n - 1))
                    .ok_or_else(|| format!("No impedance profile '{q}'"))?,
            };
            let p = stack.impedance.get(pi).ok_or("The stack has no impedance profile")?;
            let j = p.layers.iter().position(|g| same_layer_name(&g.layer.name(), layer_q)).ok_or_else(|| format!("Profile '{}' has no layer '{layer_q}'", p.name))?;
            let v = apply_solve(stack, pi, j, dim)?;
            let g = &stack.impedance[pi].layers[j];
            let z = super::view_stackup_imp::z_of(stack, stack.impedance[pi].kind, g).map(|(z, _)| z);
            Ok(json!({"profile": stack.impedance[pi].name, "layer": g.layer.name(), "solved": a["solve"], "value_mm": v.mm64(), "width_mm": g.width.mm64(), "gap_mm": g.gap.mm64(), "impedance_ohm": z, "target_ohm": stack.impedance[pi].target_ohm}))
        })
    }

    fn mcp_save_stackup_part(&mut self, a: &Value) -> Result<Value, String> {
        use super::view_stackup_parts::{save_part, Part};
        let id = self.stackup_target(a)?;
        let part = a
            .get("part")
            .and_then(Value::as_str)
            .and_then(Part::from_key)
            .ok_or("'part' must be \"stackup\", \"impedance\" or \"vias\"")?;
        let name = a.get("name").and_then(Value::as_str).ok_or("'name' is required")?.to_string();
        let description = a.get("description").and_then(Value::as_str).unwrap_or("").to_string();
        let Some(DocKind::Stackup(stack)) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return Err("The document is not a stack-up document".into());
        };
        save_part(&self.lib.dir, stack, part, &name, &description)?;
        Ok(json!({"saved": name.trim(), "part": a["part"], "library": part.kind().key()}))
    }

    fn mcp_load_stackup_part(&mut self, a: &Value) -> Result<Value, String> {
        use super::view_stackup_parts::{load_part, Part};
        let id = self.stackup_target(a)?;
        let part = a
            .get("part")
            .and_then(Value::as_str)
            .and_then(Part::from_key)
            .ok_or("'part' must be \"stackup\", \"impedance\" or \"vias\"")?;
        let name = a.get("name").and_then(Value::as_str).ok_or("'name' is required")?.to_string();
        let dir = self.lib.dir.clone();
        let note = self.stackup_edit(id, |stack| load_part(&dir, stack, part, &name))?;
        Ok(json!({"loaded": name, "part": a["part"], "warning": (!note.is_empty()).then_some(note)}))
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_stackupdoc(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "create_stackup_doc" => self.mcp_create_stackup_doc(a),
            "link_board_stackup" => self.mcp_link_board_stackup(a),
            "get_stackup_doc" => self.mcp_get_stackup_doc(a),
            "solve_impedance_dimension" => self.mcp_solve_impedance_dimension(a),
            "save_stackup_part_to_library" => self.mcp_save_stackup_part(a),
            "load_stackup_part_from_library" => self.mcp_load_stackup_part(a),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_name_the_stackup_doc_tools() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(
            names,
            [
                "create_stackup_doc",
                "link_board_stackup",
                "get_stackup_doc",
                "solve_impedance_dimension",
                "save_stackup_part_to_library",
                "load_stackup_part_from_library"
            ]
        );
        assert!(tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }

    /// A headless app with a stack-up document that has the demo profiles; returns the app and its id.
    fn app_with_stackup() -> (WorkbenchApp, u64) {
        let mut app = WorkbenchApp::new_headless_demo();
        let mut stack = Stackup::with_copper_layers(4);
        stack.impedance = super::super::view_stackup_imp::demo_profiles(&stack);
        let id = app.ws.next_id;
        app.ws.next_id += 1;
        app.ws.projects[0].docs.push(Document {
            id,
            name: "T.Stackup".into(),
            kind: DocKind::Stackup(Box::new(stack)),
        });
        (app, id)
    }

    fn set_width_02(app: &mut WorkbenchApp, id: u64) {
        if let Some(DocKind::Stackup(s)) = find_doc_mut(&mut app.ws, id).map(|d| &mut d.kind) {
            s.impedance[1].layers[1].width = Nm::from_mm(0.2);
        }
    }

    #[test]
    fn solve_tool_sets_the_gap_for_the_target_and_records_one_undo_step() {
        let (mut app, id) = app_with_stackup();
        set_width_02(&mut app, id);
        let r = app
            .call_stackupdoc(
                "solve_impedance_dimension",
                &json!({"document": "T.Stackup", "profile": "90R USB", "layer": "mid1", "solve": "gap"}),
            )
            .unwrap()
            .unwrap();
        let z = r["impedance_ohm"].as_f64().unwrap();
        assert!((z - 90.0).abs() < 0.5, "{r}");
        assert_eq!(app.states[&id].stack_pre.len(), 1, "one undo step");
        // an unreachable target is an error and records nothing
        if let Some(DocKind::Stackup(s)) = find_doc_mut(&mut app.ws, id).map(|d| &mut d.kind) {
            s.impedance[1].target_ohm = 400.0;
        }
        let e = app
            .call_stackupdoc(
                "solve_impedance_dimension",
                &json!({"document": "T.Stackup", "profile": 2, "layer": "Mid-Layer 1", "solve": "gap"}),
            )
            .unwrap()
            .unwrap_err();
        assert!(e.contains("unchanged"), "{e}");
        assert_eq!(app.states[&id].stack_pre.len(), 1);
        assert!(app
            .call_stackupdoc("solve_impedance_dimension", &json!({"document": "T.Stackup", "layer": "Top", "solve": "depth"}))
            .unwrap()
            .is_err());
    }

    #[test]
    fn library_tools_save_and_load_the_parts() {
        let (mut app, id) = app_with_stackup();
        let name = format!("mcp-test-{}", std::process::id());
        for part in ["stackup", "impedance", "vias"] {
            let r = app
                .call_stackupdoc(
                    "save_stackup_part_to_library",
                    &json!({"document": "T.Stackup", "part": part, "name": format!("{name}-{part}")}),
                )
                .unwrap();
            assert!(r.is_ok(), "{part}: {r:?}");
        }
        if let Some(DocKind::Stackup(s)) = find_doc_mut(&mut app.ws, id).map(|d| &mut d.kind) {
            s.impedance.clear();
        }
        let r = app
            .call_stackupdoc(
                "load_stackup_part_from_library",
                &json!({"document": "T.Stackup", "part": "impedance", "name": format!("{name}-impedance")}),
            )
            .unwrap()
            .unwrap();
        assert_eq!(r["warning"], Value::Null);
        let Some(DocKind::Stackup(s)) = find_doc(&app.ws, id).map(|d| &d.kind) else {
            panic!("stack-up")
        };
        assert_eq!(s.impedance.len(), 2);
        assert_eq!(app.states[&id].stack_pre.len(), 1, "the load is one undo step");
        assert!(app
            .call_stackupdoc(
                "load_stackup_part_from_library",
                &json!({"document": "T.Stackup", "part": "impedance", "name": "no such item"})
            )
            .unwrap()
            .is_err());
        assert!(app
            .call_stackupdoc("save_stackup_part_to_library", &json!({"document": "T.Stackup", "part": "lids", "name": "x"}))
            .unwrap()
            .is_err());
    }
}
