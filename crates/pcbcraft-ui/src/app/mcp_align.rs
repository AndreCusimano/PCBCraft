//! MCP tools for align and distribute. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::edit_ops::align::{self, AlignOp};
use crate::units::Nm;
use serde_json::{json, Value};

const OPS: &str = "left, right, top, bottom, hcenter, vcenter, distribute_h, distribute_v";

fn parse_op(a: &Value) -> Result<(AlignOp, &str), String> {
    let s = a
        .get("op")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("'op' (text) is required: one of {OPS}"))?;
    let op = match s.to_ascii_lowercase().as_str() {
        "left" => AlignOp::Left,
        "right" => AlignOp::Right,
        "top" => AlignOp::Top,
        "bottom" => AlignOp::Bottom,
        "hcenter" => AlignOp::HCenter,
        "vcenter" => AlignOp::VCenter,
        "distribute_h" => AlignOp::DistributeH,
        "distribute_v" => AlignOp::DistributeV,
        _ => return Err(format!("Unknown op '{s}': use one of {OPS}")),
    };
    Ok((op, s))
}

fn designators_arg(a: &Value) -> Result<Vec<String>, String> {
    let list = a
        .get("designators")
        .and_then(Value::as_array)
        .ok_or("'designators' (a list of designators, e.g. [\"R1\", \"R2\"]) is required")?;
    let out: Vec<String> = list
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or("'designators' must be a list of designator text")
        })
        .collect::<Result<_, _>>()?;
    if out.is_empty() {
        return Err("'designators' must not be empty".into());
    }
    Ok(out)
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let designators = json!({"type": "array", "items": {"type": "string"}, "description": "Designators of the objects, e.g. [\"R1\", \"R2\", \"C5\"]."});
    let op = json!({"type": "string", "enum": ["left", "right", "top", "bottom", "hcenter", "vcenter", "distribute_h", "distribute_v"],
        "description": "left/right/top/bottom: align the edges to the outermost one (top = smallest y). hcenter/vcenter: centre on the group's centre. distribute_h/v: keep the two outer objects and make the gaps between all neighbours equal."});
    let doc = |desc: &str| json!({"type": "string", "description": desc});
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "align_footprints",
            "Align or distribute components on a PCB by their courtyard boxes. Needs at least two designators; locked components are used as reference but not moved. Moves the footprint origins. Undoable.",
            json!({"document": doc("PCB file name or id; defaults to the open PCB."), "designators": designators, "op": op}),
            &["designators", "op"],
        ),
        tool(
            "align_parts",
            "Align or distribute schematic parts by their symbol boxes. Needs at least two designators. Undoable.",
            json!({"document": doc("Schematic file name or id; defaults to the open schematic."), "designators": designators, "op": op}),
            &["designators", "op"],
        ),
        tool(
            "align_to_grid",
            "Move components so their origins sit on the nearest multiple of a grid (default: the PCB grid). Locked components are skipped. Undoable.",
            json!({
                "document": doc("PCB file name or id; defaults to the open PCB."),
                "designators": designators,
                "grid": {"type": "number", "description": "Grid in mm; default is the PCB's grid setting."}
            }),
            &["designators"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_align(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "align_footprints" => self.align_call_footprints(a),
            "align_parts" => self.align_call_parts(a),
            "align_to_grid" => self.align_call_to_grid(a),
            _ => return None,
        })
    }

    fn align_call_footprints(&mut self, a: &Value) -> Result<Value, String> {
        let des = designators_arg(a)?;
        let (op, name) = parse_op(a)?;
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let moved = align::align_footprints(pcb, &des, op)?;
            Ok(json!({"aligned": des, "op": name, "moved": moved}))
        })
    }

    fn align_call_parts(&mut self, a: &Value) -> Result<Value, String> {
        let des = designators_arg(a)?;
        let (op, name) = parse_op(a)?;
        let id = self.mcp_find_doc(a, Some(1))?;
        self.mcp_edit_sheet(id, |sheet| {
            let moved = align::align_parts(sheet, &des, op)?;
            Ok(json!({"aligned": des, "op": name, "moved": moved}))
        })
    }

    fn align_call_to_grid(&mut self, a: &Value) -> Result<Value, String> {
        let des = designators_arg(a)?;
        let grid = match a.get("grid") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let mm = v.as_f64().filter(|m| *m > 0.0).ok_or("'grid' must be a positive number (mm)")?;
                Some(Nm::from_mm(mm))
            }
        };
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |pcb| {
            let g = grid.unwrap_or(pcb.grid);
            let moved = align::align_to_grid(pcb, &des, g)?;
            Ok(json!({"snapped": des, "grid_mm": g.mm64(), "moved": moved}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_name_the_align_tools() {
        let t = tools();
        let names: Vec<&str> = t.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names, ["align_footprints", "align_parts", "align_to_grid"]);
        assert!(t.iter().all(|t| t["inputSchema"]["type"] == "object"));
        assert_eq!(t[0]["inputSchema"]["required"], json!(["designators", "op"]));
        assert_eq!(t[2]["inputSchema"]["required"], json!(["designators"]));
    }

    #[test]
    fn op_names_parse_and_unknown_is_an_error() {
        let a = json!({"op": "Distribute_V"});
        assert_eq!(parse_op(&a).unwrap().0, AlignOp::DistributeV);
        assert!(parse_op(&json!({"op": "diagonal"})).is_err());
        assert!(parse_op(&json!({})).is_err());
    }
}
