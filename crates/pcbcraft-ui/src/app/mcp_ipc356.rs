//! MCP tools for ipc356. Add tool schemas to `tools()` and handle them in `call_ipc356`.
//!
//! The testpoint report (rows and uncovered nets) is the existing `testpoint_report` tool in
//! `mcp_testpoint.rs`, which uses `output::testpoints`; it is not repeated here (tool names are unique).
#![allow(clippy::match_single_binding)]

use super::*;
use crate::output::ipc356;
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_ipc356",
        "description": "IPC-D-356A bare-board test netlist of a PCB: access records (317 holes and vias, 327 surface pads) for every netted pad and via, the board outline (389) and the end record (999). Long net names are aliased (P NNAME). Writes the file to path when given, otherwise returns the text.",
        "inputSchema": {"type": "object", "properties": {
            "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
            "path": {"type": "string", "description": "File to write (its folders are created); omit to return the text"}
        }, "required": []}
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ipc356(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "export_ipc356" => self.mcp_export_ipc356(a),
            _ => return None,
        })
    }

    fn mcp_export_ipc356(&mut self, a: &Value) -> Result<Value, String> {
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
        let prefix = d.name.rsplit_once('.').map_or(d.name.as_str(), |(a, _)| a).to_string();
        let text = ipc356::text(pcb, &prefix);
        let records = text.lines().filter(|l| l.starts_with("317") || l.starts_with("327")).count();
        let mut out = json!({"records": records, "lines": text.lines().count()});
        match a.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => {
                let path = Path::new(path);
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(path, &text).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
                out["path"] = json!(path.display().to_string());
            }
            None => out["text"] = json!(text),
        }
        Ok(out)
    }
}
