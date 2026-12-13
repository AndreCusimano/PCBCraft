//! MCP tools for netlist export: `export_netlist`.

use super::*;
use crate::netlist::export::{self as nx, FORMATS};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_netlist",
        "description": "Build the netlist of a project (schematic connectivity) and return it as text. Formats: pcbcraft (JSON that import_pcbcraft reads back), csv (Net,Designator,Pin,PinName,PinType rows), spice (SPICE-style deck, one line per component). Writes the text to `path` when given.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "project": {"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"},
                "format": {"type": "string", "enum": FORMATS, "description": "pcbcraft, csv or spice"},
                "path": {"type": "string", "description": "File to write the text to (its folders are created); optional"}
            },
            "required": ["format"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_netexport(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if tool != "export_netlist" {
            return None;
        }
        Some(self.export_netlist_tool(a))
    }

    fn export_netlist_tool(&self, a: &Value) -> Result<Value, String> {
        let format = a
            .get("format")
            .and_then(Value::as_str)
            .ok_or("export_netlist needs a format (pcbcraft, csv or spice)")?;
        // Same project lookup as the other tools: by name, else the open project, else the last one.
        let pi = match a.get("project").and_then(Value::as_str) {
            Some(q) => self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || stem(&p.name).eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"))?,
            None => match self.active.and_then(|id| project_of(&self.ws, id)) {
                Some(pi) => pi,
                None => self
                    .ws
                    .projects
                    .len()
                    .checked_sub(1)
                    .ok_or("The workspace has no projects; create one with create_project")?,
            },
        };
        let project = &self.ws.projects[pi];
        let netlist = crate::netlist::extract(project, &self.lib);
        let text = nx::export_for_project(&netlist, format, stem(&project.name))?;
        let mut out = json!({
            "project": project.name,
            "format": format,
            "nets": netlist.nets.len(),
            "components": netlist.components.len(),
            "warnings": netlist.warnings.len(),
            "text": text,
        });
        if let Some(p) = a.get("path").and_then(Value::as_str) {
            let path = PathBuf::from(p);
            nx::write_text(&path, &text)?;
            out["path"] = json!(path.display().to_string());
        }
        Ok(out)
    }
}
