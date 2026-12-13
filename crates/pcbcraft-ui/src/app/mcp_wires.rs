//! MCP tools for wire editing: break a wire at a point, join wires at plain joints, delete one
//! wire segment. Edits go through `mcp_edit_sheet`, so each is one undo step.

use super::*;
use crate::sheet::wire_edit::{break_wire, delete_segment, join_wires};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn need_f(a: &Value, k: &str) -> Result<f32, String> {
    a.get(k)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .ok_or_else(|| format!("'{k}' (a number) is required"))
}

fn need_index(a: &Value, k: &str) -> Result<usize, String> {
    a.get(k)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .ok_or_else(|| format!("'{k}' (a non-negative integer) is required"))
}

fn doc_prop() -> Value {
    json!({"type": "string", "description": "Schematic document name or id; defaults to the open schematic"})
}

fn num(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

fn index(desc: &str) -> Value {
    json!({"type": "integer", "minimum": 0, "description": desc})
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "break_wire",
            "Break the wire under (x, y) into two wires that share that point. The point is snapped to the grid when that lands on a wire; a wire end is not a break point.",
            json!({"document": doc_prop(), "x": num("Sheet units"), "y": num("Sheet units")}),
            &["x", "y"],
        ),
        t(
            "join_wires",
            "Join wires that meet at a plain joint (no pin, junction or third wire there) into one wire, and remove collinear corners and zero-length pieces.",
            json!({"document": doc_prop()}),
            &[],
        ),
        t(
            "wire_net",
            "The electrical net of a wire (the selection a double-click makes): the wires joined to it and the net labels of that net on this sheet. Read only.",
            json!({"document": doc_prop(), "wire": index("Wire index in the schematic's wire list")}),
            &["wire"],
        ),
        t(
            "delete_wire_segment",
            "Delete one segment of a wire. The wire is split into the pieces left on either side (pieces of one point are dropped).",
            json!({"document": doc_prop(), "wire": index("Wire index in the schematic's wire list"), "segment": index("Segment index: 0 is the first segment (points 0 to 1)")}),
            &["wire", "segment"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_wires(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "break_wire" | "join_wires" | "delete_wire_segment" | "wire_net" => self.wires_tool(tool, a),
            _ => return None,
        })
    }

    fn wires_tool(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(1))?;
        match tool {
            "break_wire" => {
                let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
                self.mcp_edit_sheet(id, |s| {
                    if break_wire(s, [x, y]) {
                        Ok(json!({"broken": true, "wires": s.wires.len()}))
                    } else {
                        Err(format!("No wire segment at ({x}, {y}) to break"))
                    }
                })
            }
            "join_wires" => self.mcp_edit_sheet(id, |s| {
                let merged = join_wires(s);
                Ok(json!({"merged": merged, "wires": s.wires.len()}))
            }),
            "delete_wire_segment" => {
                let (w, seg) = (need_index(a, "wire")?, need_index(a, "segment")?);
                self.mcp_edit_sheet(id, |s| {
                    if delete_segment(s, w, seg) {
                        Ok(json!({"deleted": true, "wires": s.wires.len()}))
                    } else {
                        Err(format!("Wire {w} has no segment {seg}"))
                    }
                })
            }
            "wire_net" => {
                let w = need_index(a, "wire")?;
                self.open_doc(id);
                let mut out: R = Err("Not a schematic".to_string());
                self.with_sheet(|s, _st| {
                    out = if w < s.wires.len() {
                        let (wires, labels) = crate::sheet::selection::net_members(s, w);
                        let names = |v: &[usize]| v.iter().map(|i| json!(i)).collect::<Vec<_>>();
                        Ok(json!({"wires": names(&wires), "labels": names(&labels)}))
                    } else {
                        Err(format!("Wire {w} does not exist"))
                    };
                    false
                });
                out
            }
            _ => Err(format!("Unknown tool '{tool}'")),
        }
    }
}
