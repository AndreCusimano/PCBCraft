//! MCP tools for testpoints. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::testpoint;
use serde_json::{json, Value};
use std::path::Path;

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// A pad number or a via index given as text or as a JSON number.
fn pad_arg(a: &Value) -> Option<String> {
    match a.get("pad")? {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    let pad_desc = "Pad number of the component, or the via index when designator is empty";
    vec![
        json!({
            "name": "auto_testpoints",
            "description": "Give every net without a testpoint one accessible testpoint. Vias are preferred, then pads outside other components' courtyards, then the largest pad. Nets with a single pad are skipped.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "bottom": {"type": "boolean", "description": "Probe from the bottom side (default false = top). Surface pads only on that side; vias and through-hole pads are always candidates."},
                "min_size": {"type": "number", "description": "Smallest via diameter or pad side in mm (default 0)"}
            }, "required": []}
        }),
        json!({
            "name": "add_testpoint",
            "description": "Add a testpoint on a pad of a component, or on a via (empty designator, pad = via index). Refused when the object is missing, a surface pad is probed from the wrong side, the copper already has a testpoint, or it is closer than 1.27 mm to another one.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "designator": prop("Component designator, e.g. U1; empty for a via"),
                "pad": {"type": ["string", "number"], "description": pad_desc},
                "bottom": {"type": "boolean", "description": "Probe from the bottom side (default false)"}
            }, "required": ["designator", "pad"]}
        }),
        json!({
            "name": "remove_testpoint",
            "description": "Remove the testpoint on a pad of a component, or on a via (empty designator).",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "designator": prop("Component designator; empty for a via"),
                "pad": {"type": ["string", "number"], "description": pad_desc}
            }, "required": ["designator", "pad"]}
        }),
        json!({
            "name": "testpoint_report",
            "description": "Testpoint report: one row per testpoint (net, designator or Via, pad, X, Y in mm with Y up from the bottom edge, side, size) and the problems found by validation. Writes the CSV to path when given, otherwise returns it.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "path": prop("CSV file to write (its folders are created); omit to return the CSV text")
            }, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_testpoint(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "auto_testpoints" => self.mcp_auto_testpoints(a),
            "add_testpoint" => self.mcp_add_testpoint(a),
            "remove_testpoint" => self.mcp_remove_testpoint(a),
            "testpoint_report" => self.mcp_testpoint_report(a),
            _ => return None,
        })
    }

    fn mcp_auto_testpoints(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let bottom = a.get("bottom").and_then(Value::as_bool).unwrap_or(false);
        let min = a.get("min_size").and_then(Value::as_f64).unwrap_or(0.0);
        if min < 0.0 {
            return Err("'min_size' must not be negative (mm)".into());
        }
        self.mcp_edit_pcb(id, |pcb| {
            let added = testpoint::auto_assign(pcb, bottom, min);
            let labels: Vec<String> = added.iter().map(testpoint::label).collect();
            Ok(json!({"added": added.len(), "testpoints": labels, "bottom": bottom, "min_size": min}))
        })
    }

    fn mcp_add_testpoint(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let designator = a
            .get("designator")
            .and_then(Value::as_str)
            .ok_or("'designator' is required (empty for a via)")?;
        let pad = pad_arg(a).ok_or("'pad' is required (pad number, or via index)")?;
        let bottom = a.get("bottom").and_then(Value::as_bool).unwrap_or(false);
        self.mcp_edit_pcb(id, |pcb| {
            testpoint::add(pcb, designator, &pad, bottom)?;
            let label = pcb.testpoints.last().map(testpoint::label).unwrap_or_default();
            Ok(json!({"added": label, "bottom": bottom}))
        })
    }

    fn mcp_remove_testpoint(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let designator = a
            .get("designator")
            .and_then(Value::as_str)
            .ok_or("'designator' is required (empty for a via)")?;
        let pad = pad_arg(a).ok_or("'pad' is required (pad number, or via index)")?;
        self.mcp_edit_pcb(id, |pcb| {
            let gone = testpoint::remove(pcb, designator, &pad)?;
            Ok(json!({"removed": testpoint::label(&gone)}))
        })
    }

    fn mcp_testpoint_report(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let d = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .ok_or("No such document")?;
        let DocKind::Pcb(pcb) = &d.kind else {
            return Err("The document is not a PCB".into());
        };
        let csv = testpoint::report_csv(pcb);
        let problems = testpoint::validate(pcb);
        let rows = csv.lines().count().saturating_sub(1);
        let uncovered = crate::output::testpoints::report(pcb).uncovered;
        let mut out = json!({"testpoints": testpoint::marks(pcb).len(), "rows": rows, "problems": problems, "uncovered_nets": uncovered});
        match a.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => {
                let path = Path::new(path);
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(path, &csv).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
                out["path"] = json!(path.display().to_string());
            }
            None => out["csv"] = json!(csv),
        }
        Ok(out)
    }
}
