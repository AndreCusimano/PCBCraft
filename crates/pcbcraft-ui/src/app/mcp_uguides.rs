//! MCP tools for uguides: snap targets and board guides. Values in mm are shown as the
//! Properties panel shows them: from the grid origin, x to the right and y up for horizontal guides.
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
use crate::model::{DocKind, Guide, Pcb, SnapTargets};
use crate::pcb::guides::{at_from_shown, circle_centre_shown, circle_from_shown, grid_origin_nm, shown_mm};
use crate::units::Nm;
use serde_json::{json, Value};

fn flag(a: &Value, k: &str) -> Result<Option<bool>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("'{k}' must be true or false")),
    }
}

fn mm_arg(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| format!("'{k}' must be a number in mm")),
    }
}

/// A colour as "#rrggbb" or "#rrggbbaa".
fn color_arg(a: &Value, k: &str) -> Result<Option<[u8; 4]>, String> {
    let Some(s) = a.get(k).and_then(Value::as_str) else {
        return match a.get(k) {
            None | Some(Value::Null) => Ok(None),
            _ => Err(format!("'{k}' must be a colour like \"#ffcc00\"")),
        };
    };
    let hex = s.trim().trim_start_matches('#');
    let bad = || format!("'{k}' must be a colour like \"#ffcc00\" (or \"#ffcc00ff\" with alpha)");
    if hex.len() != 6 && hex.len() != 8 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad());
    let alpha = if hex.len() == 8 { byte(6)? } else { 0xff };
    Ok(Some([byte(0)?, byte(2)?, byte(4)?, alpha]))
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
}

fn snap_json(t: SnapTargets) -> Value {
    json!({"pads": t.pads, "grid": t.grid, "guides": t.guides})
}

/// A guide as the tools show it: a line ("shape": "line", orientation and at_mm) or a circle ("shape": "circle",
/// the centre cx_mm, cy_mm and the radius r_mm; orientation and at_mm are null).
fn guide_json(pcb: &Pcb, i: usize, g: &Guide) -> Value {
    let origin = grid_origin_nm(pcb);
    let mut v = json!({
        "index": i,
        "shape": if g.circle.is_some() { "circle" } else { "line" },
        "orientation": if g.circle.is_some() { Value::Null } else if g.horizontal { json!("h") } else { json!("v") },
        "at_mm": if g.circle.is_some() { Value::Null } else { json!(shown_mm(origin, g) as f64) },
        "color": hex(g.color),
        "visible": g.visible,
    });
    if let Some(c) = g.circle {
        let [cx, cy] = circle_centre_shown(origin, c);
        v["cx_mm"] = json!(cx as f64);
        v["cy_mm"] = json!(cy as f64);
        v["r_mm"] = json!(Nm(c[2].0).mm() as f64);
    }
    v
}

/// The guide at `index` (a position in `Pcb::guides`).
fn index_arg(a: &Value, pcb: &Pcb) -> Result<usize, String> {
    let i = a
        .get("index")
        .and_then(Value::as_u64)
        .ok_or("'index' (a guide index, from list_guides) is required")? as usize;
    if i >= pcb.guides.len() {
        return Err(format!("No guide {i}: the board has {} guides", pcb.guides.len()));
    }
    Ok(i)
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "set_snap_targets",
            "description": "Sets what the track ends (routing cursor) snap to, any combination: pads (pad centres, track ends and via centres), grid (crossings of the grid, counted from the grid origin), guides (crossings of two visible guides, or a point on one guide). Priority: pads, then guide crossings, then grid. All off = free cursor. Omitted flags keep their value. Returns the targets.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "pads": {"type": "boolean", "description": "Snap to pads, track ends and vias"},
                    "grid": {"type": "boolean", "description": "Snap to grid crossings"},
                    "guides": {"type": "boolean", "description": "Snap to guide crossings and points on guides"}
                }
            }
        }),
        json!({
            "name": "add_guide",
            "description": "Adds a guide to the board (2D view only). A line: horizontal (orientation 'h', a line at y = at_mm, y up from the grid origin) or vertical ('v', x = at_mm, from the grid origin). Or a circle: give cx_mm, cy_mm (centre, from the grid origin, y up) and r_mm (radius) instead of orientation and at_mm. Default colour light yellow (#fff29a). Returns the new guide with its index. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "orientation": {"type": "string", "enum": ["h", "v"], "description": "'h' horizontal, 'v' vertical (lines)"},
                    "at_mm": {"type": "number", "description": "Position in mm from the grid origin (y up for 'h') (lines)"},
                    "cx_mm": {"type": "number", "description": "Circle centre x in mm from the grid origin (circles)"},
                    "cy_mm": {"type": "number", "description": "Circle centre y in mm from the grid origin, y up (circles)"},
                    "r_mm": {"type": "number", "description": "Circle radius in mm, above 0 (circles)"},
                    "color": {"type": "string", "description": "Colour as \"#rrggbb\" (or \"#rrggbbaa\"); default \"#fff29a\""}
                },
                "required": []
            }
        }),
        json!({
            "name": "list_guides",
            "description": "Lists the snap targets and the guides of the board: index, orientation ('h' or 'v'), at_mm (from the grid origin, y up for 'h'), colour and visibility.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"}
                }
            }
        }),
        json!({
            "name": "remove_guide",
            "description": "Deletes a guide by its index (from list_guides). One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "index": {"type": "integer", "minimum": 0, "description": "Index of the guide (list_guides)"}
                },
                "required": ["index"]
            }
        }),
        json!({
            "name": "set_guide",
            "description": "Changes a guide by its index: visible (eye), color, at_mm (same meaning as add_guide). Omitted fields keep their value. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "index": {"type": "integer", "minimum": 0, "description": "Index of the guide (list_guides)"},
                    "visible": {"type": "boolean"},
                    "color": {"type": "string", "description": "Colour as \"#rrggbb\" (or \"#rrggbbaa\")"},
                    "at_mm": {"type": "number", "description": "New position in mm from the grid origin (y up for horizontal)"}
                },
                "required": ["index"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_uguides(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "set_snap_targets" => self.uguides_set_snap(a),
            "add_guide" => self.uguides_add(a),
            "list_guides" => self.uguides_list(a),
            "remove_guide" => self.uguides_remove(a),
            "set_guide" => self.uguides_set(a),
            _ => return None,
        })
    }

    fn uguides_set_snap(&mut self, a: &Value) -> Result<Value, String> {
        let (pads, grid, guides) = (flag(a, "pads")?, flag(a, "grid")?, flag(a, "guides")?);
        if pads.is_none() && grid.is_none() && guides.is_none() {
            return Err("give at least one of 'pads', 'grid', 'guides'".into());
        }
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let t = &mut pcb.snap_to;
            t.pads = pads.unwrap_or(t.pads);
            t.grid = grid.unwrap_or(t.grid);
            t.guides = guides.unwrap_or(t.guides);
            Ok(json!({"snap_to": snap_json(pcb.snap_to)}))
        })
    }

    fn uguides_add(&mut self, a: &Value) -> Result<Value, String> {
        // A circle when any circle argument is given; else a line as before.
        let circle = if ["cx_mm", "cy_mm", "r_mm"].iter().any(|k| a.get(*k).is_some_and(|v| !v.is_null())) {
            let cx = mm_arg(a, "cx_mm")?.ok_or("'cx_mm' is required for a circle")?;
            let cy = mm_arg(a, "cy_mm")?.ok_or("'cy_mm' is required for a circle")?;
            let r = mm_arg(a, "r_mm")?.ok_or("'r_mm' is required for a circle")?;
            if r <= 0.0 {
                return Err("'r_mm' must be above 0".into());
            }
            Some((cx as f32, cy as f32, r as f32))
        } else {
            None
        };
        let line = if circle.is_none() {
            let horizontal = match a.get("orientation").and_then(Value::as_str) {
                Some("h") | Some("horizontal") => true,
                Some("v") | Some("vertical") => false,
                _ => return Err("'orientation' must be \"h\" or \"v\" (or give cx_mm, cy_mm, r_mm for a circle)".into()),
            };
            let at = mm_arg(a, "at_mm")?.ok_or("'at_mm' is required")?;
            Some((horizontal, at))
        } else {
            None
        };
        let color = color_arg(a, "color")?;
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let origin = grid_origin_nm(pcb);
            let mut g = match (circle, line) {
                (Some((cx, cy, r)), _) => {
                    let c = circle_from_shown(origin, [Nm(0), Nm(0), Nm(0)], cx, cy);
                    Guide::circle([c[0], c[1]], Nm::from_mm_f32(r))
                }
                (None, Some((horizontal, at))) => Guide::new(horizontal, at_from_shown(origin, horizontal, at as f32)),
                (None, None) => unreachable!("a guide is a line or a circle"),
            };
            if let Some(c) = color {
                g.color = c;
            }
            pcb.guides.push(g);
            let i = pcb.guides.len() - 1;
            Ok(json!({"guide": guide_json(pcb, i, &pcb.guides[i])}))
        })
    }

    fn uguides_list(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let Some(DocKind::Pcb(board)) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return Err("That document is not a PCB".into());
        };
        let list: Vec<Value> = board.guides.iter().enumerate().map(|(i, g)| guide_json(board, i, g)).collect();
        Ok(json!({"snap_to": snap_json(board.snap_to), "guides": list}))
    }

    fn uguides_remove(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let i = index_arg(a, pcb)?;
            let g = pcb.guides.remove(i);
            Ok(json!({"removed": guide_json(pcb, i, &g)}))
        })
    }

    fn uguides_set(&mut self, a: &Value) -> Result<Value, String> {
        let visible = flag(a, "visible")?;
        let color = color_arg(a, "color")?;
        let at = mm_arg(a, "at_mm")?;
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let i = index_arg(a, pcb)?;
            let origin = grid_origin_nm(pcb);
            let g = &mut pcb.guides[i];
            if let Some(v) = visible {
                g.visible = v;
            }
            if let Some(c) = color {
                g.color = c;
            }
            if let Some(m) = at {
                if g.circle.is_some() {
                    return Err("'at_mm' applies to lines; a circle has cx_mm, cy_mm and r_mm".into());
                }
                g.at = at_from_shown(origin, g.horizontal, m as f32);
            }
            Ok(json!({"guide": guide_json(pcb, i, &pcb.guides[i])}))
        })
    }
}
