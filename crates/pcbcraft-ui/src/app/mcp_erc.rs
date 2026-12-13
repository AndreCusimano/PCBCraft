//! MCP tools for electrical rules check (run_erc). Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::netlist::erc::{self, ErcLevel};
use crate::netlist::{self as nl};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "run_erc",
        "description": "Run the electrical rules check (ERC) on a project with the standard settings: pin-type conflicts, unconnected pins, single-pin nets, undriven inputs, unpowered power pins, floating labels, duplicate designators and nets with several names. Returns the violations with their level (Warning or Error), message and the document and position (sheet units) they sit at; x and y are null when a violation has no place. No-ERC markers suppress reports at their position.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "project": {"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"}
            },
            "required": []
        }
    })]
}

fn level_name(l: ErcLevel) -> &'static str {
    match l {
        ErcLevel::NoReport => "NoReport",
        ErcLevel::Warning => "Warning",
        ErcLevel::Error => "Error",
        ErcLevel::Fatal => "Fatal",
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_erc(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "run_erc" => Some(self.mcp_run_erc(a)),
            _ => None,
        }
    }

    /// Project named by `project`, else the project of the open document, else the last one.
    fn mcp_erc_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }

    fn mcp_run_erc(&self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_erc_project(a)?;
        let project = &self.ws.projects[pi];
        let netlist = nl::extract(project, &self.lib);
        let violations = erc::check(project, &netlist, &project.erc_settings());
        let rows: Vec<Value> = violations
            .iter()
            .map(|v| {
                let document = v.at.as_ref().and_then(|l| find_doc(&self.ws, l.doc)).map(|d| d.name.clone());
                json!({
                    "level": level_name(v.level),
                    "message": v.message,
                    "document": document,
                    "x": v.at.as_ref().map(|l| l.pos[0]),
                    "y": v.at.as_ref().map(|l| l.pos[1]),
                })
            })
            .collect();
        Ok(json!({"project": project.name, "count": rows.len(), "violations": rows}))
    }
}
