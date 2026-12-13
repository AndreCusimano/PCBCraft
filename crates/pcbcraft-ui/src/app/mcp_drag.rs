//! MCP tools for drag: `drag_segment` and `drag_via` move copper under a router mode
//! (pushing other nets' copper in Push mode). One tool call is one undo step.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::drag_shove::{self, DragReport};
use crate::model::Pcb;
use crate::route::RouterMode;
use crate::units::Nm;
use serde_json::{json, Value};

fn arg_index(a: &Value, k: &str) -> Result<usize, String> {
    a.get(k)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| format!("'{k}' (index) is required"))
}

fn arg_mm(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (mm) is required"))
}

/// The router mode argument; omitted means "ignore" (a free move, as the older drag_segment did).
fn arg_mode(a: &Value) -> Result<RouterMode, String> {
    match a.get("mode").and_then(Value::as_str).map(str::trim).unwrap_or("ignore") {
        "ignore" | "ignore_obstacles" => Ok(RouterMode::Ignore),
        "walkaround" => Ok(RouterMode::Walkaround),
        "push" => Ok(RouterMode::Push),
        "hug" => Ok(RouterMode::Hug),
        other => Err(format!("Unknown mode '{other}': use ignore, walkaround, push or hug")),
    }
}

fn report_json(doc: Option<String>, rep: &DragReport) -> Value {
    json!({
        "document": doc,
        "applied": rep.applied,
        "requested": rep.requested,
        "stopped": rep.stopped,
        "reason": rep.reason,
        "tracks": rep.tracks,
        "vias": rep.vias,
    })
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let mode = json!({
        "type": "string",
        "enum": ["ignore", "walkaround", "push", "hug"],
        "description": "ignore: free move (DRC reports the result); walkaround: stops at the last position with no new clearance violation; push: other nets' tracks and vias in the way are shoved aside, the drag stops where the shove fails; hug: as walkaround. Default ignore."
    });
    let props = |extra: Vec<(&str, Value)>| {
        let mut m = serde_json::Map::new();
        m.insert("document".into(), doc.clone());
        m.insert("mode".into(), mode.clone());
        for (k, v) in extra {
            m.insert(k.into(), v);
        }
        Value::Object(m)
    };
    vec![
        json!({
            "name": "drag_segment",
            "description": "Drags segment `segment` of track `track` (indices as get_connectivity / list objects give them) by (dx, dy) mm, perpendicular or along it. The neighbouring segments slide and keep their directions (a 45-degree joint is inserted when one would fold back). The mode decides what happens at other copper: see 'mode'. When the full move is blocked, the drag stops at the last legal position and reports 'applied' < 'requested' with the reason. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": props(vec![
                    ("track", json!({"type": "integer", "description": "Track index"})),
                    ("segment", json!({"type": "integer", "description": "Segment index (from point segment to segment + 1)"})),
                    ("dx", json!({"type": "number", "description": "Move along X, mm"})),
                    ("dy", json!({"type": "number", "description": "Move along Y, mm"})),
                ]),
                "required": ["track", "segment", "dx", "dy"]
            }
        }),
        json!({
            "name": "drag_via",
            "description": "Drags via `via` (index) by (dx, dy) mm. The tracks of its net that end on the via follow, re-angled with a 45-degree corner. The mode decides what happens at other copper (push shoves other nets' tracks and vias aside; the drag stops where that fails). When the full move is blocked, the drag stops at the last legal position and reports 'applied' < 'requested' with the reason. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": props(vec![
                    ("via", json!({"type": "integer", "description": "Via index"})),
                    ("dx", json!({"type": "number", "description": "Move along X, mm"})),
                    ("dy", json!({"type": "number", "description": "Move along Y, mm"})),
                ]),
                "required": ["via", "dx", "dy"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_drag(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "drag_segment" => Some(self.drag_segment_tool(a)),
            "drag_via" => Some(self.drag_via_tool(a)),
            _ => None,
        }
    }

    fn drag_segment_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone());
        let (track, seg) = (arg_index(a, "track")?, arg_index(a, "segment")?);
        let delta = [Nm::from_mm(arg_mm(a, "dx")?), Nm::from_mm(arg_mm(a, "dy")?)];
        let mode = arg_mode(a)?;
        self.mcp_edit_pcb(id, |p: &mut Pcb| {
            drag_shove::drag_segment_shove(p, track, seg, delta, mode).map(|r| report_json(name, &r))
        })
    }

    fn drag_via_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone());
        let via = arg_index(a, "via")?;
        let delta = [Nm::from_mm(arg_mm(a, "dx")?), Nm::from_mm(arg_mm(a, "dy")?)];
        let mode = arg_mode(a)?;
        self.mcp_edit_pcb(id, |p: &mut Pcb| drag_shove::drag_via_shove(p, via, delta, mode).map(|r| report_json(name, &r)))
    }
}
