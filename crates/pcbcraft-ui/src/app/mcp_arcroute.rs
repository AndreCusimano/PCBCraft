//! MCP tools for arcroute: `round_corners` (make arcs) and `straighten_corners`
//! (make 45°, the reverse). Tool schemas are in `tools()`; handling is in `call_arcroute`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::NetId;
use crate::route::arcs;
use crate::units::Nm;
use serde_json::{json, Value};

fn arg_net_name(a: &Value) -> Option<&str> {
    a.get("net").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "round_corners",
            "description": "Make arcs (H7): replaces the corners of tracks by arcs tangent to the straight pieces, keeping the connections and the design-rule clearance. The radius starts at the RoutingCorners rule's maximum and shrinks (down to its minimum) until the arc fits; a corner where no radius fits stays sharp. Tracks of one net ('net') or of all nets are rounded. 'radius_mm' overrides the maximum radius; 'any_angle' first string-pulls each track to fewer any-angle pieces. Each changed track becomes its straight pieces plus BoardArc objects of the same net, layer and width. Undo reverts it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "net": {"type": "string", "description": "Net whose tracks are rounded (default: all nets)"},
                    "radius_mm": {"type": "number", "description": "Largest arc radius in mm (default: the RoutingCorners rule)"},
                    "any_angle": {"type": "boolean", "description": "String-pull the tracks to any-angle pieces before rounding (default false)"}
                }
            }
        }),
        json!({
            "name": "straighten_corners",
            "description": "Make 45° (H7, the reverse of round_corners): turns the arcs back into sharp corners where two tracks of the same net, layer and width meet them tangentially, joining the pieces into one track. Arcs of one net ('net') or of all nets are turned back. Returns the number of arcs turned back. Undo reverts it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "net": {"type": "string", "description": "Net whose arcs are straightened (default: all nets)"}
                }
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_arcroute(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "round_corners" => Some(self.round_corners_tool(a)),
            "straighten_corners" => Some(self.straighten_corners_tool(a)),
            _ => None,
        }
    }

    fn round_corners_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = arg_net_name(a).map(str::to_string);
        let radius = match a.get("radius_mm").and_then(Value::as_f64) {
            Some(r) if r > 0.0 => Some(Nm::from_mm(r)),
            Some(_) => return Err("'radius_mm' must be positive".into()),
            None => None,
        };
        let any_angle = a.get("any_angle").and_then(Value::as_bool).unwrap_or(false);
        self.mcp_edit_pcb(id, |p| {
            let net = match &net_name {
                Some(n) => Some(p.net_by_name(n).ok_or_else(|| format!("No net called {n}"))?),
                None => None,
            };
            let tracks: Vec<usize> = (0..p.tracks.len())
                .filter(|&i| p.tracks[i].net != NetId::NONE && net.is_none_or(|n| p.tracks[i].net == n))
                .collect();
            let r = arcs::round_tracks(p, &tracks, radius, any_angle);
            Ok(json!({
                "net": net_name.clone().unwrap_or_else(|| "all".into()),
                "tracks_considered": tracks.len(),
                "tracks_changed": r.tracks,
                "corners_rounded": r.corners,
            }))
        })
    }

    fn straighten_corners_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = arg_net_name(a).map(str::to_string);
        self.mcp_edit_pcb(id, |p| {
            let nets = match &net_name {
                Some(n) => Some(vec![p.net_by_name(n).ok_or_else(|| format!("No net called {n}"))?]),
                None => None,
            };
            let count = arcs::straighten_arcs(p, nets.as_deref());
            Ok(json!({"net": net_name.clone().unwrap_or_else(|| "all".into()), "arcs_straightened": count}))
        })
    }
}
