//! MCP tools for the schematic hierarchy: `get_hierarchy` lists the sheet instances of a project.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::netlist::hier;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "get_hierarchy",
        "description": "Sheet hierarchy of a project as a list of instances in tree order (the root sheets first, each followed by its children). \
    Each instance gives its document, the sheet symbol that places it (designator on the parent), its path from the root, the suffix added to its names \
    (empty when the document is placed once) and how many instances the document has. Each instance lists its non-power parts with the designator and uid \
    they have in the netlist, the stored designator and the workspace uid. Parts of a repeated sheet get the suffix (R1 -> R1_S2).",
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
    pub(super) fn call_hier(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "get_hierarchy" => Some(self.mcp_get_hierarchy(a)),
            _ => None,
        }
    }

    fn mcp_get_hierarchy(&self, a: &Value) -> Result<Value, String> {
        let pi = self.hier_project(a)?;
        let project = &self.ws.projects[pi];
        let instances = hier::instances(project);
        let repeated = instances.iter().filter(|i| i.copies > 1).count();
        Ok(json!({
            "project": project.name,
            "instance_count": instances.len(),
            "repeated_instances": repeated,
            "instances": instances,
        }))
    }

    /// The project named by `project`, else the open one, else the last project (as the other tools pick).
    fn hier_project(&self, a: &Value) -> Result<usize, String> {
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
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }
}
