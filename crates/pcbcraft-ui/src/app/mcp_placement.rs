//! MCP tools for component placement: arrange in a rectangle or room, swap and snap to grid.
//! (Automatic placement is `auto_place`, in `mcp_place2.rs`.) Each change goes through `mcp_edit_pcb`, so it is in the undo history.

use super::*;
use crate::board::placement;
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need_mm(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number, mm) is required"))
}

/// Gap between courtyards in mm; default 0.25.
fn gap_arg(a: &Value) -> Result<f64, String> {
    let g = a.get("gap").and_then(Value::as_f64).unwrap_or(0.25);
    if g < 0.0 {
        return Err("'gap' must be 0 or more".into());
    }
    Ok(g)
}

/// Two corners from x1, y1, x2, y2 (any order), in board nanometres.
fn corners(a: &Value) -> Result<(Pt, Pt), String> {
    let (x1, y1, x2, y2) = (need_mm(a, "x1")?, need_mm(a, "y1")?, need_mm(a, "x2")?, need_mm(a, "y2")?);
    let min = [Nm::from_mm(x1.min(x2)), Nm::from_mm(y1.min(y2))];
    let max = [Nm::from_mm(x1.max(x2)), Nm::from_mm(y1.max(y2))];
    Ok((min, max))
}

fn designators_arg(a: &Value) -> Result<Vec<String>, String> {
    let list = a
        .get("designators")
        .and_then(Value::as_array)
        .ok_or("'designators' (a list of designators) is required")?;
    let out: Vec<String> = list
        .iter()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if out.is_empty() {
        return Err("'designators' is empty".into());
    }
    Ok(out)
}

/// Canonical designator of the footprint with this name (case ignored), if any.
fn canonical(pcb: &Pcb, d: &str) -> Option<String> {
    pcb.footprints
        .iter()
        .find(|f| f.designator.eq_ignore_ascii_case(d))
        .map(|f| f.designator.clone())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let num = |d: &str| json!({"type": "number", "description": d});
    let gap = num("Gap between courtyards in mm (default 0.25)");
    vec![
        t(
            "arrange_components",
            "Pack the given components in rows inside a rectangle (x1,y1)-(x2,y2), largest courtyard first, with a gap between courtyards. Rotation and side are kept. Locked and unknown designators are skipped; components that do not fit stay where they were and are listed in not_placed.",
            json!({
                "document": doc,
                "designators": {"type": "array", "items": {"type": "string"}, "description": "Designators to arrange"},
                "x1": num("Corner 1 x, mm"), "y1": num("Corner 1 y, mm"),
                "x2": num("Corner 2 x, mm"), "y2": num("Corner 2 y, mm"),
                "gap": gap.clone(),
            }),
            &["designators", "x1", "y1", "x2", "y2"],
        ),
        t(
            "arrange_in_room",
            "Arrange the components of a room inside the bounding box of its outline. Components that do not fit stay where they were and are listed in not_placed.",
            json!({
                "document": doc,
                "room": {"description": "Room name or index (0 = first room)", "anyOf": [{"type": "string"}, {"type": "integer"}]},
                "gap": gap.clone(),
            }),
            &["room"],
        ),
        t(
            "swap_components",
            "Exchange the positions, rotations and sides of two components. Fails if either is locked.",
            json!({"document": doc, "a": {"type": "string", "description": "First designator"}, "b": {"type": "string", "description": "Second designator"}}),
            &["a", "b"],
        ),
        t(
            "snap_components_to_grid",
            "Move components to the nearest point of the PCB grid, by their origin. Locked components stay. Without designators, all components are snapped.",
            json!({"document": doc, "designators": {"type": "array", "items": {"type": "string"}, "description": "Designators to snap (default: all)"}}),
            &[],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_placement(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "arrange_components" => Some(self.tool_arrange_components(a)),
            "arrange_in_room" => Some(self.tool_arrange_in_room(a)),
            "swap_components" => Some(self.tool_swap_components(a)),
            "snap_components_to_grid" => Some(self.tool_snap_components(a)),
            _ => None,
        }
    }

    fn tool_arrange_components(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let asked = designators_arg(a)?;
        let (min, max) = corners(a)?;
        let gap = gap_arg(a)?;
        self.mcp_edit_pcb(id, |p| {
            let mut unknown = Vec::new();
            let mut locked = Vec::new();
            let mut movable: Vec<String> = Vec::new();
            for d in &asked {
                match canonical(p, d) {
                    None => unknown.push(d.clone()),
                    Some(c) => {
                        let is_locked = p.footprints.iter().any(|f| f.designator == c && f.locked);
                        if is_locked {
                            if !locked.contains(&c) {
                                locked.push(c);
                            }
                        } else if !movable.contains(&c) {
                            movable.push(c);
                        }
                    }
                }
            }
            let not_placed = placement::arrange_in_rect(p, &movable, min, max, gap);
            Ok(json!({
                "placed": movable.len() - not_placed.len(),
                "not_placed": not_placed,
                "locked_skipped": locked,
                "unknown": unknown,
            }))
        })
    }

    fn tool_arrange_in_room(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let gap = gap_arg(a)?;
        let room_arg = a.get("room").ok_or("'room' (a name or index) is required")?.clone();
        self.mcp_edit_pcb(id, |p| {
            let room = match &room_arg {
                Value::Number(n) => n
                    .as_u64()
                    .map(|v| v as usize)
                    .filter(|&i| i < p.rooms.len())
                    .ok_or_else(|| format!("No room {n}"))?,
                Value::String(s) => p
                    .rooms
                    .iter()
                    .position(|r| r.name.eq_ignore_ascii_case(s.trim()))
                    .ok_or_else(|| format!("No room called '{s}'"))?,
                _ => return Err("'room' must be a name or an index".into()),
            };
            let comps = p.rooms[room].components.clone();
            let members: Vec<&Footprint> = p.footprints.iter().filter(|f| comps.contains(&f.uid)).collect();
            let locked: Vec<String> = members.iter().filter(|f| f.locked).map(|f| f.designator.clone()).collect();
            let movable = members.iter().filter(|f| !f.locked).count();
            let name = p.rooms[room].name.clone();
            let not_placed = placement::arrange_in_room(p, room, gap);
            Ok(json!({
                "room": name,
                "placed": movable - not_placed.len(),
                "not_placed": not_placed,
                "locked_skipped": locked,
            }))
        })
    }

    fn tool_swap_components(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let x = arg_str(a, "a").ok_or("'a' is required")?.to_string();
        let y = arg_str(a, "b").ok_or("'b' is required")?.to_string();
        self.mcp_edit_pcb(id, |p| {
            placement::swap(p, &x, &y)?;
            Ok(json!({"swapped": [x, y]}))
        })
    }

    fn tool_snap_components(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let given = a.get("designators").is_some();
        let list = if given { designators_arg(a)? } else { Vec::new() };
        self.mcp_edit_pcb(id, |p| {
            let targets = if given {
                list
            } else {
                p.footprints.iter().map(|f| f.designator.clone()).collect()
            };
            let moved = placement::snap_to_grid(p, &targets);
            Ok(json!({"moved": moved, "grid_mm": p.grid.mm()}))
        })
    }
}
