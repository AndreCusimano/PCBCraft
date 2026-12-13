//! MCP tools for shield: via fences, guard traces, stitching of an area or pour,
//! and removal of what those made. Tool schemas are in `tools()`; the work is in `board::shield`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::shield::{self, Area, Pattern, ShieldOpts, ShieldReport, Source};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn num(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

fn flag(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}

/// A positive length in mm from an optional JSON number.
fn opt_mm(a: &Value, k: &str) -> Result<Option<Nm>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.0)
            .map(|x| Some(Nm::from_mm(x)))
            .ok_or_else(|| format!("'{k}' must be a positive number (mm)")),
    }
}

/// A length in mm that may be zero (an edge offset).
fn opt_mm_zero(a: &Value, k: &str) -> Result<Option<Nm>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0)
            .map(|x| Some(Nm::from_mm(x)))
            .ok_or_else(|| format!("'{k}' must be zero or a positive number (mm)")),
    }
}

/// `[x, y]` in mm from a JSON pair.
fn mm_pair(v: &Value, what: &str) -> Result<Pt, String> {
    let arr = v.as_array().ok_or(format!("{what} must be [x, y] in mm"))?;
    let x = arr.first().and_then(Value::as_f64).ok_or(format!("{what} must be [x, y] in mm"))?;
    let y = arr.get(1).and_then(Value::as_f64).ok_or(format!("{what} must be [x, y] in mm"))?;
    if !x.is_finite() || !y.is_finite() {
        return Err(format!("{what} must be finite"));
    }
    Ok([Nm::from_mm(x), Nm::from_mm(y)])
}

/// Optional `points`: an area outline as [x, y] points in mm.
fn opt_points(a: &Value) -> Result<Option<Vec<Pt>>, String> {
    let Some(v) = a.get("points") else {
        return Ok(None);
    };
    let arr = v.as_array().ok_or("'points' must be a list of [x, y] in mm")?;
    let pts = arr.iter().map(|p| mm_pair(p, "'points' items")).collect::<Result<Vec<Pt>, String>>()?;
    if pts.len() < 3 {
        return Err("An area needs at least three points".into());
    }
    Ok(Some(pts))
}

/// Optional list of track indices.
fn opt_tracks(a: &Value) -> Result<Option<Vec<usize>>, String> {
    let Some(v) = a.get("tracks") else {
        return Ok(None);
    };
    let arr = v.as_array().ok_or("'tracks' must be a list of track indices")?;
    arr.iter()
        .map(|x| {
            x.as_u64()
                .map(|n| n as usize)
                .ok_or_else(|| "'tracks' must be a list of track indices".to_string())
        })
        .collect::<Result<Vec<usize>, String>>()
        .map(Some)
}

fn net_arg(a: &Value, key: &str) -> Result<Option<String>, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(Some)
            .ok_or_else(|| format!("'{key}' must be a net name")),
    }
}

/// Report in the shape the tools return: vias and guard points in mm, to pass to `remove_shielding`.
fn report_json(pcb: &crate::model::Pcb, rep: &ShieldReport) -> Value {
    let pt = |p: &Pt| json!([p[0].mm64(), p[1].mm64()]);
    json!({
        "shield": pcb.net(rep.shield).map(|n| n.name.clone()),
        "vias": rep.vias.iter().map(pt).collect::<Vec<_>>(),
        "tracks": rep.tracks.iter().map(|t| t.iter().map(pt).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "rejected": rep.rejected,
    })
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    let shield_doc = "Shield net name, e.g. GND";
    let tracks_doc = "Optional track indices to follow instead of every track of the net";
    let fence_common = json!({
        "document": prop(document),
        "shield": prop(shield_doc),
        "pitch": num("Spacing of the vias along the tracks in mm (default 2.0)"),
        "diameter": num("Via diameter in mm (default: the shield net's class via size)"),
        "hole": num("Drill diameter in mm (default: the shield net's class via hole)"),
    });
    let with = |extra: Value| {
        let mut m = fence_common.as_object().cloned().unwrap_or_default();
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            m.insert(k, v);
        }
        Value::Object(m)
    };
    vec![
        json!({
            "name": "add_via_fence",
            "description": "Fence the tracks of a net with vias of a shield net (usually GND): vias on both sides of each track, offset by half the track width plus the clearance plus the via radius, mitred at corners. A via is skipped where it would break the clearance rule, leave the board or enter a keep-out. Returns the vias made, to pass to remove_shielding.",
            "inputSchema": {"type": "object", "properties": with(json!({
                "net": prop("Net whose tracks are fenced; omit when 'tracks' is given"),
                "tracks": {"type": "array", "items": {"type": "integer"}, "description": tracks_doc},
                "require_plane": flag("Only where the shield net has copper (a pour or a plane) under the via on every copper layer (default false)")
            })), "required": ["shield"]}
        }),
        json!({
            "name": "add_guard_traces",
            "description": "Guard traces: tracks of a shield net on both sides of the tracks of a net, at a gap, cut where they would meet other copper, and stitched with vias every pitch. Returns the tracks and vias made, to pass to remove_shielding.",
            "inputSchema": {"type": "object", "properties": with(json!({
                "net": prop("Net whose tracks are guarded; omit when 'tracks' is given"),
                "tracks": {"type": "array", "items": {"type": "integer"}, "description": tracks_doc},
                "gap": num("Copper gap between a guard and the guarded track in mm (default: the clearance rule)"),
                "width": num("Guard track width in mm (default: the shield net's preferred width)")
            })), "required": ["shield"]}
        }),
        json!({
            "name": "stitch_area",
            "description": "Stitch an area with vias of one net, following its shape: the whole board, a polygon, or a pour's copper (with the edge offset kept from its outline). Pattern grid or staggered. Returns the vias made, to pass to remove_shielding.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "net": prop("Net of the vias, e.g. GND"),
                "pitch": num("Grid pitch in mm"),
                "diameter": num("Via diameter in mm (default: the net's class via size)"),
                "hole": num("Drill diameter in mm (default: the net's class via hole)"),
                "pattern": {"type": "string", "enum": ["grid", "staggered"], "description": "Via pattern (default grid)"},
                "edge": num("Distance kept from the area's outline in mm (default 0)"),
                "pour": prop("Name of a pour to stitch; its net must be 'net'"),
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Area outline as [x, y] points in mm (instead of a pour); default the whole board"}
            }, "required": ["net", "pitch"]}
        }),
        json!({
            "name": "remove_shielding",
            "description": "Remove the shielding a previous add_via_fence, add_guard_traces or stitch_area call made, from the vias and guard tracks it returned. Only objects of the shield net at those positions are removed.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "shield": prop(shield_doc),
                "vias": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Via centres in mm, as returned"},
                "tracks": {"type": "array", "items": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}}, "description": "Guard track point lists in mm, as returned"}
            }, "required": ["shield"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_shield(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "add_via_fence" => self.mcp_add_via_fence(a),
            "add_guard_traces" => self.mcp_add_guard_traces(a),
            "stitch_area" => self.mcp_stitch_area(a),
            "remove_shielding" => self.mcp_remove_shielding(a),
            _ => return None,
        })
    }

    /// Shield options from the arguments; the via size defaults to the shield net's class.
    fn shield_opts(pcb: &crate::model::Pcb, a: &Value, shield_name: &str) -> Result<ShieldOpts, String> {
        let shield = pcb
            .net_by_name(shield_name)
            .ok_or_else(|| format!("No net called '{shield_name}'. Call get_netlist or get_workspace to see the names."))?;
        let class = pcb.net_class_of(shield);
        let (class_dia, class_hole) = (class.via_dia, class.via_hole);
        let dia = opt_mm(a, "diameter")?.unwrap_or(class_dia);
        let hole = opt_mm(a, "hole")?.unwrap_or(class_hole);
        let pitch = opt_mm(a, "pitch")?.unwrap_or(Nm::from_mm(2.0));
        if hole >= dia {
            return Err("The hole must be smaller than the via diameter".into());
        }
        Ok(ShieldOpts {
            shield,
            pitch,
            via_dia: dia,
            via_hole: hole,
            require_plane: a.get("require_plane").and_then(Value::as_bool).unwrap_or(false),
            gap: opt_mm_zero(a, "gap")?,
            width: opt_mm(a, "width")?,
            min_clear: None,
        })
    }

    /// Source of a fence or guard: the tracks of `net`, or the listed track indices.
    fn shield_source(pcb: &crate::model::Pcb, a: &Value) -> Result<Source, String> {
        if let Some(idx) = opt_tracks(a)? {
            return Ok(Source::Tracks(idx));
        }
        let name = net_arg(a, "net")?.ok_or("'net' (a net name) or 'tracks' is required")?;
        let net = pcb
            .net_by_name(&name)
            .ok_or_else(|| format!("No net called '{name}'. Call get_netlist or get_workspace to see the names."))?;
        Ok(Source::Net(net))
    }

    fn mcp_add_via_fence(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let shield_name = net_arg(a, "shield")?.ok_or("'shield' (a net name) is required")?;
        self.mcp_edit_pcb(id, |pcb| {
            let opts = Self::shield_opts(pcb, a, &shield_name)?;
            let src = Self::shield_source(pcb, a)?;
            let rep = shield::via_fence(pcb, &src, &opts)?;
            Ok(json!({"shield": shield_name, "made": report_json(pcb, &rep)}))
        })
    }

    fn mcp_add_guard_traces(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let shield_name = net_arg(a, "shield")?.ok_or("'shield' (a net name) is required")?;
        self.mcp_edit_pcb(id, |pcb| {
            let opts = Self::shield_opts(pcb, a, &shield_name)?;
            let src = Self::shield_source(pcb, a)?;
            let rep = shield::guard_traces(pcb, &src, &opts)?;
            Ok(json!({"shield": shield_name, "made": report_json(pcb, &rep)}))
        })
    }

    fn mcp_stitch_area(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = net_arg(a, "net")?.ok_or("'net' (a net name) is required")?;
        let pattern = match a.get("pattern").and_then(Value::as_str).unwrap_or("grid") {
            "grid" => Pattern::Grid,
            "staggered" => Pattern::Staggered,
            _ => return Err("'pattern' must be 'grid' or 'staggered'".into()),
        };
        let edge = opt_mm_zero(a, "edge")?.unwrap_or(Nm::ZERO);
        let points = opt_points(a)?;
        let pour_name = net_arg(a, "pour")?;
        self.mcp_edit_pcb(id, |pcb| {
            let opts = Self::shield_opts(pcb, a, &net_name)?;
            let area = match (pour_name.as_deref(), points) {
                (Some(_), Some(_)) => return Err("Give either 'pour' or 'points', not both".into()),
                (Some(p), None) => {
                    let i = pcb.pours.iter().position(|x| x.name == p).ok_or_else(|| format!("No pour called '{p}'"))?;
                    Area::Pour(i)
                }
                (None, Some(pts)) => Area::Outline(pts),
                (None, None) => Area::Board,
            };
            let rep = shield::stitch_area(pcb, &opts, &area, pattern, edge)?;
            Ok(json!({"net": net_name, "made": report_json(pcb, &rep)}))
        })
    }

    fn mcp_remove_shielding(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let shield_name = net_arg(a, "shield")?.ok_or("'shield' (a net name) is required")?;
        let vias = match a.get("vias") {
            None | Some(Value::Null) => vec![],
            Some(v) => v
                .as_array()
                .ok_or("'vias' must be a list of [x, y] in mm")?
                .iter()
                .map(|p| mm_pair(p, "'vias' items"))
                .collect::<Result<Vec<Pt>, String>>()?,
        };
        let tracks = match a.get("tracks") {
            None | Some(Value::Null) => vec![],
            Some(v) => v
                .as_array()
                .ok_or("'tracks' must be a list of point lists in mm")?
                .iter()
                .map(|t| {
                    t.as_array()
                        .ok_or("'tracks' must be a list of point lists in mm".to_string())?
                        .iter()
                        .map(|p| mm_pair(p, "'tracks' points"))
                        .collect::<Result<Vec<Pt>, String>>()
                })
                .collect::<Result<Vec<Vec<Pt>>, String>>()?,
        };
        self.mcp_edit_pcb(id, |pcb| {
            let shield = pcb.net_by_name(&shield_name).ok_or_else(|| format!("No net called '{shield_name}'"))?;
            let rep = ShieldReport {
                shield,
                vias,
                tracks,
                rejected: 0,
            };
            let (v, t) = shield::remove_shielding(pcb, &rep);
            Ok(json!({"shield": shield_name, "removed_vias": v, "removed_tracks": t}))
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_schemas_name_the_shielding_tools() {
        let names: Vec<String> = super::tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(names, ["add_via_fence", "add_guard_traces", "stitch_area", "remove_shielding"]);
        assert!(super::tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}
