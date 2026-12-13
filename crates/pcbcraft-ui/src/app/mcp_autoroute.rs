//! MCP tools for the DSN/SES exchange: `export_dsn`, `import_ses`.

use super::*;
use crate::netlist::export::write_text;
use crate::route::dsn;
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "export_dsn",
            "description": "Write a PCB as a Specctra-style design file (DSN, units um at 0.1 um resolution, y up) for an external autorouter: boundary, layers, rules, placement, padstacks, nets with pins, net classes and the existing copper as wiring.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB name or id; defaults to the open PCB"},
                    "path": {"type": "string", "description": "File to write (its folders are created)"}
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "import_ses",
            "description": "Read a Specctra-style session file (SES) of routed wires and vias into a PCB. The nets listed in the session lose their tracks and vias, which are replaced by the session's. Nothing changes when the file has an error. Can be undone.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB name or id; defaults to the open PCB"},
                    "path": {"type": "string", "description": "Session file to read"}
                },
                "required": ["path"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_autoroute(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "export_dsn" => self.export_dsn_tool(a),
            "import_ses" => self.import_ses_tool(a),
            _ => return None,
        })
    }

    fn export_dsn_tool(&self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("export_dsn needs a path")?;
        let id = self.mcp_find_doc(a, Some(2))?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(p) = &d.kind else { return Err("Not a PCB".into()) };
        let text = dsn::export_dsn(p, stem(&d.name));
        write_text(Path::new(path), &text)?;
        Ok(json!({"path": path, "document": d.name, "nets": p.nets.len(), "components": p.footprints.len(), "bytes": text.len()}))
    }

    fn import_ses_tool(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("import_ses needs a path")?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {path}: {e}"))?;
        let id = self.mcp_find_doc(a, Some(2))?;
        self.mcp_edit_pcb(id, |p| {
            let (tracks, vias) = dsn::import_ses(p, &text)?;
            Ok(json!({"path": path, "tracks": tracks, "vias": vias}))
        })
    }
}
