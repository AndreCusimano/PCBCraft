//! MCP tools for place2: annealing placement (`auto_place`, the old `auto_place` tool is gone), pin swap optimisation
//! (`optimize_pin_swaps`) and gate swap (`swap_gates`). Board changes go through `mcp_edit_pcb`, so
//! they are in the undo history; swaps also change the schematic and push an undo step there.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::place2::{self, PlaceOpts};
use crate::board::swap;
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "auto_place",
            "Automatic placement by simulated annealing. Starts from the connectivity clusters, then minimises the total ratsnest length (HPWL) plus courtyard overlaps (inflated by the component clearance) and parts off the board. Locked and unselected components are fixed obstacles. Components assigned to a room stay inside it. Deterministic for a seed and an iteration count. Returns the wirelength before and after, and what is left (overlaps, parts outside, frozen room members). One undo step.",
            json!({
                "document": doc,
                "designators": {"type": "array", "items": {"type": "string"}, "description": "Components allowed to move (default: all unlocked)"},
                "seed": {"type": "integer", "minimum": 0, "description": "Random seed (default 1)"},
                "iterations": {"type": "integer", "minimum": 1, "description": "Annealing moves (default 60000)"},
                "time_limit_ms": {"type": "integer", "minimum": 1, "description": "Stop after this many milliseconds (optional; makes the result depend on the machine speed)"},
                "rotate": {"type": "boolean", "description": "Allow turns to 0/90/180/270 degrees (default true)"},
                "both_sides": {"type": "boolean", "description": "Allow moving parts to the other side (default false)"},
                "gap": {"type": "number", "minimum": 0, "description": "Courtyard gap in mm (default: the board's component clearance rule)"},
            }),
            &[],
        ),
        t(
            "optimize_pin_swaps",
            "Exchange the nets of equivalent pins (the pin_swap groups of the library components, for example the two ends of a resistor network) where that shortens the ratsnest. Each kept swap is applied to the board pads and to the schematic (pin numbers exchanged in a copy of the part's symbol named Symbol#uid), so Update PCB stays clean. One undo step for the board and one for the schematic. Returns the changes and the wirelength before and after.",
            json!({
                "document": doc,
                "designators": {"type": "array", "items": {"type": "string"}, "description": "Components to optimise (default: all with a pin_swap group)"},
            }),
            &[],
        ),
        t(
            "swap_gates",
            "Gate swap: exchange the pins of two identical units of a multi-part symbol (pins paired in definition order, same electrical type) where that shortens the ratsnest. The library component must allow it (gate_swap). The units are given as designator:unit, for example U1:1 and U1:2. Board pads and schematic are changed as in optimize_pin_swaps. Returns the changes and the wirelength before and after.",
            json!({
                "document": doc,
                "a": {"type": "string", "description": "First gate, designator:unit (e.g. U1:1)"},
                "b": {"type": "string", "description": "Second gate, designator:unit (e.g. U1:2)"},
            }),
            &["a", "b"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_place2(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "auto_place" | "auto_place2" => Some(self.tool_auto_place2(a)),
            "optimize_pin_swaps" => Some(self.tool_optimize_pin_swaps(a)),
            "swap_gates" => Some(self.tool_swap_gates(a)),
            _ => None,
        }
    }

    fn tool_auto_place2(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let mut opts = PlaceOpts::default();
        if let Some(v) = a.get("seed").and_then(Value::as_u64) {
            opts.seed = v;
        }
        if let Some(v) = a.get("iterations").and_then(Value::as_u64) {
            if v == 0 {
                return Err("'iterations' must be 1 or more".into());
            }
            opts.iterations = v;
        }
        opts.time_limit_ms = a.get("time_limit_ms").and_then(Value::as_u64);
        if let Some(v) = a.get("rotate").and_then(Value::as_bool) {
            opts.rotate = v;
        }
        if let Some(v) = a.get("both_sides").and_then(Value::as_bool) {
            opts.both_sides = v;
        }
        if let Some(g) = a.get("gap").and_then(Value::as_f64) {
            if g < 0.0 {
                return Err("'gap' must be 0 or more".into());
            }
            opts.gap_mm = Some(g);
        }
        if let Some(list) = a.get("designators").and_then(Value::as_array) {
            let v: Vec<String> = list
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            opts.designators = Some(v);
        }
        self.mcp_edit_pcb(id, |p| {
            let r = place2::auto_place2(p, &opts);
            Ok(json!({
                "movable": r.movable,
                "moved": r.moved,
                "rotated": r.rotated,
                "flipped": r.flipped,
                "wirelength_mm": {"before": r.before_mm, "after": r.after_mm},
                "overlaps_left": r.overlaps,
                "outside_left": r.outside,
                "frozen_room_members": r.frozen,
                "clearance_mm": r.clearance_mm,
                "iterations": r.iterations,
                "stopped_by_time": r.stopped_by_time,
            }))
        })
    }

    /// Applies a swap plan to the project of PCB `id`: the schematic and the board, with one undo
    /// step each. Returns the plan's JSON.
    fn swap_apply(&mut self, id: u64, plan: swap::SwapPlan) -> Result<Value, String> {
        let pi = project_of(&self.ws, id).ok_or("The PCB is not in a project")?;
        let pcb_before = match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => (**b).clone(),
            _ => return Err("Not a PCB".into()),
        };
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let descriptions: Vec<String> = plan.changes.iter().map(|c| c.describe()).collect();
        if plan.changes.is_empty() {
            return Ok(json!({
                "document": name,
                "changes": [],
                "wirelength_mm": {"before": plan.before_mm, "after": plan.after_mm},
            }));
        }
        // Schematic snapshots (one per sheet) taken before the change, for the undo step.
        let sheets_before: Vec<(u64, Sheet)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some((d.id, (**s).clone())),
                _ => None,
            })
            .collect();
        let applied = swap::apply(&mut self.ws.projects[pi], id, &plan.changes)?;
        self.open_doc(id);
        self.state(id);
        let st = self.states.get_mut(&id).ok_or("no state for the board")?;
        st.pcb.undo.push(pcb_before);
        st.pcb.redo.clear();
        st.modified = true;
        st.pcb.edit_gen += 1;
        if let Some(sid) = applied.sheet_doc {
            if let Some((_, before)) = sheets_before.into_iter().find(|(d, _)| *d == sid) {
                self.state(sid);
                let sst = self.states.get_mut(&sid).ok_or("no state for the schematic")?;
                sst.sheet.undo.push(before);
                sst.sheet.redo.clear();
                sst.modified = true;
            }
        }
        for m in &applied.messages {
            self.add_message(MsgClass::Info, &name, "Swap pins", m.clone(), Some(id));
        }
        Ok(json!({
            "document": name,
            "changes": descriptions,
            "schematic_changed": applied.sheet_doc.is_some(),
            "wirelength_mm": {"before": plan.before_mm, "after": plan.after_mm},
        }))
    }

    fn tool_optimize_pin_swaps(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let pi = project_of(&self.ws, id).ok_or("The PCB is not in a project")?;
        let list: Option<Vec<String>> = a
            .get("designators")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect());
        let plan = swap::plan_pin_swaps(&self.ws.projects[pi], id, &self.lib, list.as_deref())?;
        self.swap_apply(id, plan)
    }

    fn tool_swap_gates(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let pi = project_of(&self.ws, id).ok_or("The PCB is not in a project")?;
        let x = arg_str(a, "a").ok_or("'a' (designator:unit) is required")?.to_string();
        let y = arg_str(a, "b").ok_or("'b' (designator:unit) is required")?.to_string();
        let plan = swap::plan_gate_swap(&self.ws.projects[pi], id, &self.lib, &x, &y)?;
        self.swap_apply(id, plan)
    }
}
