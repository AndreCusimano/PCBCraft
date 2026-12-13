//! MCP tools for path finding (route_connection). Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::model::Layer;
use crate::route::{find_path, request_for};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A point given as [x, y] in mm.
fn arg_point(a: &Value, k: &str) -> Result<Pt, String> {
    let p = a.get(k).and_then(Value::as_array).ok_or_else(|| format!("'{k}' must be [x, y] in mm"))?;
    match (p.first().and_then(Value::as_f64), p.get(1).and_then(Value::as_f64)) {
        (Some(x), Some(y)) if p.len() == 2 => Ok([Nm::from_mm(x), Nm::from_mm(y)]),
        _ => Err(format!("'{k}' must be [x, y] in mm")),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "[x, y] in mm"});
    vec![json!({
        "name": "route_connection",
        "description": "Find a path for one connection of a net on a PCB: it walks around copper of other nets, keep-outs and the board edge (never pushes them), keeps the design-rule clearance, uses 45° corners and vias where needed, and adds the tracks and vias to the board (undo removes them). 'from' is on the start layer ('layer', default Top Layer); the end may be reached on any copper layer. Returns the tracks, vias and length, or an error when no path exists.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                "net": {"type": "string", "description": "Name of the net to connect"},
                "from": point,
                "to": point,
                "layer": {"type": "string", "description": "Copper layer of the start point, e.g. Top Layer (default)"}
            },
            "required": ["net", "from", "to"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_route(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if tool != "route_connection" {
            return None;
        }
        Some(self.route_connection(a))
    }

    fn route_connection(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = arg_text(a, "net").ok_or("'net' (a net name) is required")?.to_string();
        let from = arg_point(a, "from")?;
        let to = arg_point(a, "to")?;
        let layer_name = arg_text(a, "layer").unwrap_or("Top Layer");
        let layer = match Layer::from_name(layer_name) {
            Some(l) if l.is_copper() => l,
            _ => return Err(format!("'layer' must be a copper layer (e.g. 'Top Layer'), not '{layer_name}'")),
        };
        self.mcp_edit_pcb(id, |p| {
            if !p.stackup.copper_layers().contains(&layer) {
                return Err(format!("This board has no {} (its copper layers are {})", layer.name(), p.stackup.copper_layers().iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")));
            }
            let net = p.net_by_name(&net_name).ok_or_else(|| format!("No net called {net_name}"))?;
            let ends = p.stackup.copper_layers();
            let req = request_for(p, net, from, layer, to, ends);
            let at = |q: Pt| format!("({}, {})", q[0].mm64(), q[1].mm64());
            let res = find_path(p, &req).ok_or_else(|| {
                format!("No path for {net_name} from {} to {}: the other copper, keep-outs and the board edge leave no route within the search limits", at(from), at(to))
            })?;
            let tracks: Vec<Value> = res
                .tracks
                .iter()
                .map(|t| json!({"layer": t.layer.name(), "width": t.width.mm(), "points": t.points.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect::<Vec<_>>()}))
                .collect();
            let vias: Vec<Value> = res.vias.iter().map(|v| json!({"x": v.pos[0].mm64(), "y": v.pos[1].mm64(), "diameter": v.dia.mm(), "hole": v.hole.mm()})).collect();
            let arcs: Vec<Value> = res.arcs.iter().map(|a| json!({"layer": a.layer.name(), "center": [a.center[0].mm64(), a.center[1].mm64()], "radius": a.radius.mm(), "start_deg": a.start_deg, "end_deg": a.end_deg, "width": a.width.mm()})).collect();
            let out = json!({"net": net_name, "length_mm": res.length_mm, "tracks": tracks, "arcs": arcs, "vias": vias});
            p.tracks.extend(res.tracks);
            p.arcs.extend(res.arcs);
            p.vias.extend(res.vias);
            Ok(out)
        })
    }
}
