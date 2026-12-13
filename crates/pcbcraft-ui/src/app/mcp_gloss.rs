//! MCP tools for gloss and retrace. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::gloss;
use crate::model::NetId;
use crate::pcb::{push_undo, PcbSel};
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// The nets named in `a["nets"]` (empty = all nets when absent).
fn named_nets(pcb: &Pcb, a: &Value) -> Result<Vec<NetId>, String> {
    let names = match a.get("nets") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(v) => v.as_array().ok_or("'nets' must be a list of net names")?,
    };
    names
        .iter()
        .map(|n| {
            let name = n
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("'nets' must be a list of net names")?;
            pcb.net_by_name(name)
                .ok_or_else(|| format!("No net called '{name}'. Call get_netlist or get_workspace to see the names."))
        })
        .collect()
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    let nets = json!({"type": "array", "items": {"type": "string"}, "description": "Net names to act on; omit for every track"});
    vec![
        json!({
            "name": "gloss",
            "description": "Gloss the tracks: merge straight pieces, replace one-bend staircases by 45° connections, and chamfer 90° corners. Only changes that keep clearance from other-net copper and the board edge are made; track ends, layers and vertices joined to same-net copper stay.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "nets": nets.clone()
            }, "required": []}
        }),
        json!({
            "name": "retrace",
            "description": "Set the width of tracks to the preferred width of their Width rule, where that keeps clearance from other-net copper and the board edge. Other tracks keep their width.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "nets": nets
            }, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_gloss(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "gloss" => self.mcp_gloss(a, false),
            "retrace" => self.mcp_gloss(a, true),
            _ => return None,
        })
    }

    fn mcp_gloss(&mut self, a: &Value, retrace: bool) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let nets = named_nets(pcb, a)?;
            let changed = if retrace { gloss::retrace(pcb, &nets) } else { gloss::gloss(pcb, &nets) };
            Ok(json!({"changed": changed, "nets": nets.len()}))
        })
    }

    /// Menu and shortcut action: glosses (or retraces) the selected track's net, or every track when
    /// no track is selected. Undoable.
    pub(super) fn gloss_selected(&mut self, retrace: bool) {
        let mut changed = None;
        self.with_pcb(|p, st| {
            let nets: Vec<NetId> = match st.sel {
                PcbSel::Track(i) => p.tracks.get(i).map(|t| vec![t.net]).unwrap_or_default(),
                _ => vec![],
            };
            let before = p.clone();
            let n = if retrace { gloss::retrace(p, &nets) } else { gloss::gloss(p, &nets) };
            if n > 0 {
                push_undo(&before, st);
            }
            changed = Some(n);
            n > 0
        });
        let what = if retrace { "Retrace" } else { "Gloss" };
        self.status = match changed {
            Some(0) | None => format!("{what}: nothing to change"),
            Some(n) => format!("{what}: {n} track(s) changed"),
        };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_schemas_name_gloss_and_retrace() {
        let names: Vec<String> = super::tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names, ["gloss", "retrace"]);
        assert!(super::tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}
