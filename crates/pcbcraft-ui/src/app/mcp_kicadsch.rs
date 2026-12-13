//! MCP tools for kicadsch. Add tool schemas to `tools()` and handle them in `call_kicadsch`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "kicad_read_schematic",
        "description": "Read a KiCad .kicad_sch file (read only, nothing is imported into the workspace) and summarise it: symbols with designator, value, position and rotation, wire, junction, label, port, bus and no-connect counts, sheet symbols with their child files, and the warnings for what could not be converted.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the .kicad_sch file"}
            },
            "required": ["path"]
        }
    })]
}

/// The summary of a schematic read by `interop::kicad::sch::read`.
fn summary(sheet: &crate::model::Sheet, subs: &[crate::interop::kicad::sch::SubSheet], warnings: &[String]) -> Value {
    json!({
        "title": sheet.title,
        "paper": sheet.paper,
        "symbols": sheet.parts.iter().map(|p| json!({
            "designator": p.designator,
            "symbol": p.symbol,
            "value": p.value,
            "pos": p.pos,
            "rot": p.rot,
            "part": p.part,
            "power": sheet.is_power(p),
        })).collect::<Vec<_>>(),
        "wires": sheet.wires.len(),
        "junctions": sheet.junctions.len(),
        "no_connects": sheet.no_ercs.len(),
        "labels": sheet.labels.iter().map(|l| json!({"text": l.text, "pos": l.pos})).collect::<Vec<_>>(),
        "ports": sheet.ports.iter().map(|p| json!({"name": p.name, "pos": p.pos})).collect::<Vec<_>>(),
        "buses": sheet.buses.len(),
        "bus_entries": sheet.bus_entries.len(),
        "sheet_symbols": sheet.sheet_symbols.iter().map(|s| json!({
            "designator": s.designator,
            "child": s.child,
            "entries": s.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "sub_sheets": subs.iter().map(|s| json!({"file": s.file, "name": s.name})).collect::<Vec<_>>(),
        "texts": sheet.texts.len(),
        "notes": sheet.notes.len(),
        "drawings": sheet.drawings.len(),
        "warnings": warnings,
    })
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadsch(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_read_schematic" => Some((|| {
                let path = a.get("path").and_then(Value::as_str).ok_or("path is required")?;
                let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
                let imp = crate::interop::kicad::sch::read(&text, name)?;
                let (sheet, subs) = &imp.value;
                Ok(summary(sheet, subs, &imp.warnings))
            })()),
            _ => None,
        }
    }
}
