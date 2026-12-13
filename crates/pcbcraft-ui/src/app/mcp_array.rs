//! MCP tools for paste arrays. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::edit_ops::array::{footprint_array, part_array, track_array, via_array, ArrayKind};
use serde_json::{json, Value};

type R = Result<Value, String>;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "paste_array",
        "description": "Paste Array: makes copies of components (designators), or of one via or track (indices), as a linear or a circular array. Copies are added; the source stays. Linear: copy k is offset by k*(dx, dy) from the source. Circular: copy k is turned by k*step_deg around (cx, cy); rotate also turns each copy. On a PCB, distances are mm and copies of components lose their pad nets and schematic link (they are new components); designators continue from the highest existing number of the same prefix, stepping by increment. On a schematic, numbers are sheet units (1 unit = 0.254 mm), a rotating circular array needs a multiple of 90 degrees, and power objects keep their designator. Vias and tracks keep net and layer. Undoable.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "Document file name or id; defaults to the open document"},
                "designators": {"type": "array", "items": {"type": "string"}, "description": "Components (footprints or schematic parts) to copy"},
                "via": {"type": "integer", "description": "Index of a via to copy (PCB)"},
                "track": {"type": "integer", "description": "Index of a track to copy (PCB)"},
                "kind": {
                    "type": "object",
                    "description": "Either {\"linear\": {\"count\": n, \"dx\": x, \"dy\": y}} or {\"circular\": {\"count\": n, \"cx\": x, \"cy\": y, \"step_deg\": a, \"rotate\": false}}",
                    "properties": {
                        "linear": {
                            "type": "object",
                            "properties": {
                                "count": {"type": "integer", "minimum": 1, "description": "Number of copies added"},
                                "dx": {"type": "number", "description": "Offset per copy along X"},
                                "dy": {"type": "number", "description": "Offset per copy along Y"}
                            },
                            "required": ["count", "dx", "dy"]
                        },
                        "circular": {
                            "type": "object",
                            "properties": {
                                "count": {"type": "integer", "minimum": 1, "description": "Number of copies added"},
                                "cx": {"type": "number", "description": "Centre X"},
                                "cy": {"type": "number", "description": "Centre Y"},
                                "step_deg": {"type": "number", "description": "Angle between copies, degrees"},
                                "rotate": {"type": "boolean", "description": "Turn each copy by its angle too (default false)"}
                            },
                            "required": ["count", "cx", "cy", "step_deg"]
                        }
                    }
                },
                "increment": {"type": "integer", "minimum": 1, "description": "Designator step for the new copies (default 1)"}
            },
            "required": ["kind"]
        }
    })]
}

fn parse_count(o: &Value) -> Result<u32, String> {
    o.get("count")
        .and_then(Value::as_u64)
        .filter(|&n| n >= 1 && n <= u32::MAX as u64)
        .map(|n| n as u32)
        .ok_or_else(|| "kind.count must be a whole number of at least 1".to_string())
}

fn parse_num(o: &Value, k: &str) -> Result<f64, String> {
    o.get(k).and_then(Value::as_f64).ok_or_else(|| format!("kind.{k} is required"))
}

/// `{"linear": {...}}` or `{"circular": {...}}` from the tool arguments.
fn parse_kind(v: &Value) -> Result<ArrayKind, String> {
    if let Some(l) = v.get("linear") {
        return Ok(ArrayKind::Linear {
            count: parse_count(l)?,
            dx_mm: parse_num(l, "dx")?,
            dy_mm: parse_num(l, "dy")?,
        });
    }
    if let Some(c) = v.get("circular") {
        return Ok(ArrayKind::Circular {
            count: parse_count(c)?,
            center: [parse_num(c, "cx")?, parse_num(c, "cy")?],
            step_deg: parse_num(c, "step_deg")?,
            rotate_items: c.get("rotate").and_then(Value::as_bool).unwrap_or(false),
        });
    }
    Err("'kind' must be {\"linear\": {...}} or {\"circular\": {...}}".into())
}

fn parse_index(a: &Value, k: &str) -> Result<Option<usize>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(|n| Some(n as usize)).ok_or_else(|| format!("'{k}' must be an index")),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_array(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if tool != "paste_array" {
            return None;
        }
        Some(self.paste_array(a))
    }

    fn paste_array(&mut self, a: &Value) -> R {
        let kind = parse_kind(a.get("kind").ok_or("'kind' is required")?)?;
        let increment = match a.get("increment") {
            None | Some(Value::Null) => 1,
            Some(v) => v
                .as_u64()
                .filter(|&n| n >= 1 && n <= u32::MAX as u64)
                .ok_or("'increment' must be a whole number of at least 1")? as u32,
        };
        let designators: Vec<String> = a
            .get("designators")
            .and_then(Value::as_array)
            .map(|v| {
                v.iter()
                    .filter_map(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let via = parse_index(a, "via")?;
        let track = parse_index(a, "track")?;
        let id = self.mcp_find_doc(a, None)?;
        let out = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(_)) => self.mcp_edit_pcb(id, |p| {
                if !designators.is_empty() {
                    let new = footprint_array(p, &designators, &kind, increment)?;
                    Ok(json!({"added": new.len(), "designators": new}))
                } else if let Some(i) = via {
                    Ok(json!({"added": via_array(p, i, &kind)?}))
                } else if let Some(i) = track {
                    Ok(json!({"added": track_array(p, i, &kind)?}))
                } else {
                    Err("Give 'designators', 'via' or 'track' to copy".to_string())
                }
            }),
            Some(DocKind::Sheet(_)) => {
                if via.is_some() || track.is_some() {
                    return Err("Vias and tracks are on a PCB; name a PCB document".into());
                }
                if designators.is_empty() {
                    return Err("Give 'designators' to copy".into());
                }
                self.mcp_edit_sheet(id, |s| {
                    let new = part_array(s, &designators, &kind, increment)?;
                    Ok(json!({"added": new.len(), "designators": new}))
                })
            }
            _ => Err("Name a schematic or PCB document".into()),
        }?;
        // Copies are new objects: give them their ids now (the editor does this on the next frame).
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schema_names_paste_array_with_kind() {
        let t = super::tools();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0]["name"], "paste_array");
        assert_eq!(t[0]["inputSchema"]["type"], "object");
        assert_eq!(t[0]["inputSchema"]["required"], json!(["kind"]));
    }

    #[test]
    fn kind_parses_both_forms_and_rejects_others() {
        let lin = parse_kind(&json!({"linear": {"count": 3, "dx": 2.0, "dy": 0.0}})).unwrap();
        assert_eq!(
            lin,
            ArrayKind::Linear {
                count: 3,
                dx_mm: 2.0,
                dy_mm: 0.0
            }
        );
        let circ = parse_kind(&json!({"circular": {"count": 4, "cx": 1.0, "cy": 2.0, "step_deg": 90.0, "rotate": true}})).unwrap();
        assert_eq!(
            circ,
            ArrayKind::Circular {
                count: 4,
                center: [1.0, 2.0],
                step_deg: 90.0,
                rotate_items: true
            }
        );
        assert!(parse_kind(&json!({"linear": {"count": 0, "dx": 1.0, "dy": 0.0}})).is_err());
        assert!(parse_kind(&json!({"spiral": {}})).is_err());
    }
}
