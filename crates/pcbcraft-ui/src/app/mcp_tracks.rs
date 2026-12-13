//! MCP tools for track editing (un-route, slice, clean); drag_segment is in mcp_drag.rs. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::edit_tracks;
use crate::model::NetId;
use crate::units::Nm;
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn arg_mm(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (mm) is required"))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let num = |d: &str| json!({"type": "number", "description": d});
    let schema = |mut props: serde_json::Map<String, Value>, required: &[&str]| {
        props.insert("document".into(), doc.clone());
        json!({"type": "object", "properties": props, "required": required})
    };
    let obj = |pairs: Vec<(&str, Value)>| pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<serde_json::Map<_, _>>();
    vec![
        json!({
            "name": "unroute",
            "description": "Removes copper from a PCB (Route > Un-Route). scope 'all': every track and via. 'net': the tracks and vias of one net (net name). 'component': the copper connected to the pads of one component (designator), followed through vias and junctions up to other pads. 'connection': the track chain under the point (x, y in mm), between the pads or vias at its ends. Undoable.",
            "inputSchema": schema(
                obj(vec![
                    ("scope", json!({"type": "string", "enum": ["all", "net", "component", "connection"]})),
                    ("net", json!({"type": "string", "description": "Net name (scope 'net')"})),
                    ("designator", json!({"type": "string", "description": "Component designator (scope 'component')"})),
                    ("x", num("X in mm (scope 'connection')")),
                    ("y", num("Y in mm (scope 'connection')")),
                ]),
                &["scope"],
            ),
        }),
        json!({
            "name": "slice_tracks",
            "description": "Slice Tracks: cuts every track crossed by the line (x1, y1)-(x2, y2) in mm. The track length within half its width on each side of the crossing is removed, leaving a gap equal to the width. Undoable.",
            "inputSchema": schema(obj(vec![("x1", num("Line start X, mm")), ("y1", num("Line start Y, mm")), ("x2", num("Line end X, mm")), ("y2", num("Line end Y, mm"))]), &["x1", "y1", "x2", "y2"]),
        }),
        json!({
            "name": "remove_loops",
            "description": "Removes the redundant tracks of one net: those whose removal keeps the net's connections (loops and detours), longest first. Undoable.",
            "inputSchema": schema(obj(vec![("net", json!({"type": "string", "description": "Net name"}))]), &["net"]),
        }),
        json!({
            "name": "clean_tracks",
            "description": "Cleans every track: removes points in the middle of straight runs and repeated points, and joins tracks that share an end on the same layer, width and net. Undoable.",
            "inputSchema": schema(obj(vec![]), &[]),
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_tracks(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(tool, "unroute" | "slice_tracks" | "remove_loops" | "clean_tracks") {
            return None;
        }
        Some(self.tracks_call(tool, a))
    }

    fn tracks_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone());
        let net_of = |p: &Pcb, a: &Value| -> Result<NetId, String> {
            let n = arg_str(a, "net").ok_or("'net' is required")?;
            p.net_by_name(n).ok_or_else(|| format!("No net called '{n}'"))
        };
        match tool {
            "unroute" => {
                let scope = arg_str(a, "scope").ok_or("'scope' is required (all, net, component, connection)")?;
                let removed = match scope {
                    "all" => self.mcp_edit_pcb(id, |p| Ok(json!(edit_tracks::unroute_all(p))))?,
                    "net" => self.mcp_edit_pcb(id, |p| {
                        let net = net_of(p, a)?;
                        Ok(json!(edit_tracks::unroute_net(p, net)))
                    })?,
                    "component" => {
                        let des = arg_str(a, "designator").ok_or("'designator' is required")?.to_string();
                        self.mcp_edit_pcb(id, |p| Ok(json!(edit_tracks::unroute_component(p, &des))))?
                    }
                    "connection" => {
                        let at = [Nm::from_mm(arg_mm(a, "x")?), Nm::from_mm(arg_mm(a, "y")?)];
                        self.mcp_edit_pcb(id, |p| Ok(json!(edit_tracks::unroute_connection(p, at))))?
                    }
                    other => return Err(format!("Unknown scope '{other}' (all, net, component, connection)")),
                };
                Ok(json!({"document": name, "scope": scope, "removed": removed}))
            }
            "slice_tracks" => {
                let a1 = [Nm::from_mm(arg_mm(a, "x1")?), Nm::from_mm(arg_mm(a, "y1")?)];
                let a2 = [Nm::from_mm(arg_mm(a, "x2")?), Nm::from_mm(arg_mm(a, "y2")?)];
                let cut = self.mcp_edit_pcb(id, |p| Ok(json!(edit_tracks::slice_tracks(p, a1, a2))))?;
                Ok(json!({"document": name, "tracks_cut": cut}))
            }
            "remove_loops" => {
                let removed = self.mcp_edit_pcb(id, |p| {
                    let net = net_of(p, a)?;
                    Ok(json!(edit_tracks::remove_loops(p, net)))
                })?;
                Ok(json!({"document": name, "tracks_removed": removed}))
            }
            "clean_tracks" => {
                let changes = self.mcp_edit_pcb(id, |p| Ok(json!(edit_tracks::clean_tracks(p))))?;
                Ok(json!({"document": name, "changes": changes}))
            }
            _ => Err(format!("Unknown tool {tool}")),
        }
    }
}
