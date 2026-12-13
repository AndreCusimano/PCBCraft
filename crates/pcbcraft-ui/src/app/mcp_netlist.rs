//! MCP tools for schematic netlist (get_netlist). Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "get_netlist",
        "description": "Schematic connectivity of a project: its nets (name, whether the name is given or automatic, pins, power flag), \
    components with value, footprint and library component, unconnected pins, floating labels and ports, and warnings.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "project": {"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"}
            },
            "required": []
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_netlist(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "get_netlist" => Some(self.mcp_get_netlist(a)),
            _ => None,
        }
    }

    fn mcp_get_netlist(&self, a: &Value) -> Result<Value, String> {
        let pi = self.netlist_project(a)?;
        let nl = crate::netlist::extract(&self.ws.projects[pi], &self.lib);
        serde_json::to_value(&nl).map_err(|e| e.to_string())
    }

    /// The project named by `project`, else the open one, else the last project (as the other tools pick).
    fn netlist_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || stem(&p.name).eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        self.ws
            .projects
            .len()
            .checked_sub(1)
            .ok_or_else(|| "The workspace has no projects; create one with create_project".to_string())
    }
}
