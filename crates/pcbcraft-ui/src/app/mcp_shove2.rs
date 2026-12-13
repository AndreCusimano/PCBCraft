//! MCP tools for shove2: `shove_track` routes a line between two points in one of
//! the router modes (walkaround, push-and-shove, ignore obstacles), with the complete shove engine.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::{Layer, Pcb};
use crate::route::{request_for, shove2, RouterMode};
use crate::units::Nm;
use serde_json::{json, Value};

fn point_arg(a: &Value, k: &str) -> Result<(f64, f64, Option<Layer>), String> {
    let v = a.get(k).ok_or_else(|| format!("'{k}' is required: {{x, y, layer}} or [x, y] in mm"))?;
    if let Some(arr) = v.as_array() {
        let (x, y) = (arr.first().and_then(Value::as_f64), arr.get(1).and_then(Value::as_f64));
        return match (x, y) {
            (Some(x), Some(y)) => Ok((x, y, None)),
            _ => Err(format!("'{k}' must be [x, y] in mm")),
        };
    }
    let x = v.get("x").and_then(Value::as_f64).ok_or_else(|| format!("'{k}.x' must be a number (mm)"))?;
    let y = v.get("y").and_then(Value::as_f64).ok_or_else(|| format!("'{k}.y' must be a number (mm)"))?;
    let layer = match v.get("layer").and_then(Value::as_str) {
        Some(name) => Some(
            Layer::from_name(name)
                .filter(|l| l.is_copper())
                .ok_or_else(|| format!("'{k}.layer' must be a copper layer, not '{name}'"))?,
        ),
        None => None,
    };
    Ok((x, y, layer))
}

fn mode_arg(a: &Value) -> Result<RouterMode, String> {
    match a.get("mode").and_then(Value::as_str).unwrap_or("push") {
        "walkaround" | "walk" => Ok(RouterMode::Walkaround),
        "push" | "shove" | "push_and_shove" => Ok(RouterMode::Push),
        "ignore" | "ignore_obstacles" => Ok(RouterMode::Ignore),
        "hug" => Ok(RouterMode::Hug),
        other => Err(format!("Unknown mode '{other}': use walkaround, push, ignore_obstacles or hug")),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let point = json!({
        "type": "object",
        "description": "Point in mm: {x, y, layer} (layer a copper layer, e.g. 'Top Layer'). A bare [x, y] is also accepted, with the layer given by from_layer/to_layer.",
        "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "layer": {"type": "string"}},
        "required": ["x", "y"]
    });
    vec![json!({
        "name": "shove_track",
        "description": "Routes a line from one point to another on a net. Modes: 'push' (default; the straight or 45-degree line is inserted with push-and-shove: other nets' tracks and vias in the way are pushed aside, crossed tracks are shoved sideways with 45-degree joints, arcs are offset or turned into segments, pads, fills and the board edge never move, and a pushed track that would hit them is walked around; all or nothing), 'walkaround' (the path walks around obstacles), 'ignore_obstacles' (the line is added without a clearance check) or 'hug' (currently the same search as walkaround). A via is added at the end when the end is not on the start layer. Undoable. Returns the added and moved objects.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": doc,
                "net": {"type": "string", "description": "Name of the net"},
                "from": point.clone(),
                "to": point,
                "from_layer": {"type": "string", "description": "Start layer for a point given as [x, y] (default Top Layer)"},
                "to_layer": {"type": "string", "description": "End layer for a point given as [x, y] (default: the start layer)"},
                "width": {"type": "number", "description": "Track width in mm; default the preferred Width rule of the net"},
                "mode": {"type": "string", "enum": ["push", "walkaround", "ignore_obstacles", "hug"], "description": "Default push"}
            },
            "required": ["net", "from", "to"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_shove2(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "shove_track" | "shove_route" => Some(self.shove_route(a)),
            _ => None,
        }
    }

    fn shove_route(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = a.get("net").and_then(Value::as_str).ok_or("'net' (a net name) is required")?.to_string();
        let mode = mode_arg(a)?;
        let (fx, fy, fl) = point_arg(a, "from")?;
        let (tx, ty, tl) = point_arg(a, "to")?;
        let parse_layer = |key: &str| -> Result<Option<Layer>, String> {
            match a.get(key).and_then(Value::as_str) {
                Some(name) => Layer::from_name(name)
                    .filter(|l| l.is_copper())
                    .map(Some)
                    .ok_or_else(|| format!("'{key}' must be a copper layer, not '{name}'")),
                None => Ok(None),
            }
        };
        let from_layer = fl.or(parse_layer("from_layer")?).unwrap_or(Layer::Top);
        let to_layer = tl.or(parse_layer("to_layer")?).unwrap_or(from_layer);
        let width_arg = a.get("width").and_then(Value::as_f64);
        self.mcp_edit_pcb(id, |p: &mut Pcb| {
            if !p.stackup.copper_layers().contains(&from_layer) {
                return Err(format!("This board has no {}", from_layer.name()));
            }
            if !p.stackup.copper_layers().contains(&to_layer) {
                return Err(format!("This board has no {}", to_layer.name()));
            }
            let net = p.net_by_name(&net_name).ok_or_else(|| format!("No net called {net_name}"))?;
            let start = [Nm::from_mm(fx), Nm::from_mm(fy)];
            let end = [Nm::from_mm(tx), Nm::from_mm(ty)];
            let mut req = request_for(p, net, start, from_layer, end, vec![to_layer]);
            if let Some(w) = width_arg {
                req.width = Nm::from_mm(w);
            }
            let r = shove2::shove_route(p, &req, mode).map_err(|e| format!("Cannot route {net_name} in {mode:?} mode: {e}"))?;
            let at = |q: &crate::units::Pt| json!([q[0].mm64(), q[1].mm64()]);
            let added_tracks: Vec<Value> = r
                .added_tracks
                .iter()
                .map(|&i| json!({"track": i, "layer": p.tracks[i].layer.name(), "points": p.tracks[i].points.iter().map(at).collect::<Vec<_>>()}))
                .collect();
            let added_vias: Vec<Value> = r.added_vias.iter().map(|&i| json!({"via": i, "at": at(&p.vias[i].pos)})).collect();
            let moved_tracks: Vec<Value> = r
                .moved_tracks
                .iter()
                .map(|&i| json!({"track": i, "layer": p.tracks[i].layer.name(), "points": p.tracks[i].points.iter().map(at).collect::<Vec<_>>()}))
                .collect();
            let moved_vias: Vec<Value> = r.moved_vias.iter().map(|&i| json!({"via": i, "at": at(&p.vias[i].pos)})).collect();
            let moved_arcs: Vec<Value> = r.moved_arcs.iter().map(|&i| json!({"arc": i, "radius": p.arcs[i].radius.mm64()})).collect();
            Ok(json!({
                "net": net_name,
                "mode": format!("{mode:?}").to_lowercase(),
                "added_tracks": added_tracks,
                "added_vias": added_vias,
                "moved_tracks": moved_tracks,
                "moved_vias": moved_vias,
                "moved_arcs": moved_arcs,
                "converted_arcs": r.converted_arcs,
            }))
        })
    }
}
