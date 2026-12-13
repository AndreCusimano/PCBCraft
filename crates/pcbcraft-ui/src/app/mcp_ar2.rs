//! MCP tools for ar2: `autoroute`, the negotiated-congestion autorouter.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::route::autoroute2::{self as ar2, LayerDir, Options};
use serde_json::{json, Value};
use std::time::Duration;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "autoroute",
        "description": "Autoroute the open connections of a PCB with negotiated congestion (rip-up and reroute over several passes), shortest and critical nets first. Plane nets are skipped. Existing copper is kept (protect_existing). Clearances are checked exactly, the walk-around finds what the passes cannot, and a final clearance check removes any route that still violates a rule. Returns the completion, the routed and unrouted connections, the via count and the total length. Can be undone.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB name or id; defaults to the open PCB"},
                "passes": {"type": "integer", "minimum": 1, "maximum": 40, "description": "Negotiation iterations (default 8)"},
                "time_s": {"type": "number", "minimum": 0.1, "description": "Time limit in seconds (default 60)"},
                "protect_existing": {"type": "boolean", "description": "Keep the copper already on the board (default true). False removes the copper of the selected nets first and routes them again."},
                "nets": {"type": "array", "items": {"type": "string"}, "description": "Net names to route; empty or missing = all nets"},
                "layer_dirs": {"type": "array", "items": {"type": "string", "enum": ["any", "h", "v"]}, "description": "Preferred direction per signal layer from the top (default any)"},
                "alternate_dirs": {"type": "boolean", "description": "Alternate H and V over the signal layers from the top (overrides layer_dirs)"},
                "via_cost_mm": {"type": "number", "minimum": 0, "description": "Cost of a layer change, in mm of track (default 2)"}
            }
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ar2(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "autoroute" | "autoroute2" => self.autoroute_tool(a),
            _ => return None,
        })
    }

    fn autoroute_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let names: Vec<String> = a
            .get("nets")
            .and_then(Value::as_array)
            .map(|v| v.iter().filter_map(|n| n.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let mut opts = Options::default();
        if let Some(p) = a.get("passes").and_then(Value::as_u64) {
            opts.passes = p.clamp(1, 40) as u32;
        }
        if let Some(t) = a.get("time_s").and_then(Value::as_f64) {
            opts.time_limit = Some(Duration::from_secs_f64(t.max(0.1)));
        }
        if let Some(b) = a.get("protect_existing").and_then(Value::as_bool) {
            opts.protect_existing = b;
        }
        if let Some(b) = a.get("alternate_dirs").and_then(Value::as_bool) {
            opts.alternate_dirs = b;
        }
        if let Some(v) = a.get("via_cost_mm").and_then(Value::as_f64) {
            opts.via_cost_mm = v.max(0.0);
        }
        if let Some(list) = a.get("layer_dirs").and_then(Value::as_array) {
            opts.layer_dirs = list
                .iter()
                .map(|v| match v.as_str().unwrap_or("any") {
                    "h" => LayerDir::Horizontal,
                    "v" => LayerDir::Vertical,
                    _ => LayerDir::Any,
                })
                .collect();
        }
        self.mcp_edit_pcb(id, |p| {
            for n in names.iter().filter(|n| !n.trim().is_empty()) {
                opts.nets.push(p.net_by_name(n.trim()).ok_or_else(|| format!("No net called '{n}'"))?);
            }
            let r = ar2::autoroute2(p, &opts, &mut |_| {});
            Ok(json!({
                "total": r.total,
                "routed": r.routed,
                "completion_pct": (r.completion_pct * 10.0).round() / 10.0,
                "unrouted": r.unrouted,
                "skipped_plane": r.skipped_plane,
                "tracks_added": r.tracks_added,
                "vias_added": r.vias_added,
                "length_mm": (r.length_mm * 1000.0).round() / 1000.0,
                "iterations": r.iterations,
                "walkaround": r.walkaround,
                "dropped": r.dropped,
                "timed_out": r.timed_out,
            }))
        })
    }
}
