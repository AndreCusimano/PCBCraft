//! MCP tools for kicadproj. Add tool schemas to `tools()` and handle them in `call_kicadproj`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "kicad_import_project",
        "description": "Import a KiCad project (.kicad_pro, or its folder) as a new PCBCraft project: one schematic document per .kicad_sch file (sheet symbols share a document), the board (.kicad_pcb) with its stack-up and rules documents, net classes and assignments, design rules, ERC severities, custom rules (.kicad_dru), and a default output job. Schematic symbols are linked to footprints. Returns the documents and the warnings for what could not be converted.",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string", "description": "Path of the .kicad_pro file, or of the folder that holds it"}
        }, "required": ["path"]}
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadproj(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_import_project" => Some(self.mcp_kicad_import_project(a)),
            _ => None,
        }
    }

    fn mcp_kicad_import_project(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'path' is required")?;
        let mut next = self.ws.next_id;
        let imported = crate::interop::kicad::project::import(std::path::Path::new(path), &mut next)?;
        if self.ws.projects.iter().any(|p| p.name.eq_ignore_ascii_case(&imported.value.name)) {
            return Err(format!("A project called {} already exists", imported.value.name));
        }
        self.ws.next_id = next;
        self.ws.projects.push(imported.value);
        let pi = self.ws.projects.len() - 1;
        let docs: Vec<(u64, String)> = self.ws.projects[pi].docs.iter().map(|d| (d.id, d.name.clone())).collect();
        for (id, _) in &docs {
            self.state(*id).modified = true;
        }
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        self.expanded.insert(format!("p{pi}"));
        self.tree_sel = Some(format!("p{pi}"));
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "documents": docs.into_iter().map(|(_, n)| n).collect::<Vec<_>>(),
            "warnings": imported.warnings,
        }))
    }
}
