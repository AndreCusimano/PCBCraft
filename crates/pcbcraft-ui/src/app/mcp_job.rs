//! MCP tools for output job. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::model::OutputJob;
use crate::output::job;
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    vec![
        json!({
            "name": "get_output_job",
            "description": "The output job of a project: the list of outputs (Gerber, NC drill, pick and place, BOM, schematic PDF, netlist, STEP) with folder, variant and enabled flag. An empty job is reported with the default job instead.",
            "inputSchema": {"type": "object", "properties": {"project": project.clone()}}
        }),
        json!({
            "name": "set_output_job",
            "description": "Replace the output job of a project. Each item: name, enabled, folder, variant (\"\" = none) and kind. kind is one of the strings \"Gerber\", \"Drill\", \"PickAndPlace\", \"Bom\", \"SchematicPdf\", \"Step\", or an object such as {\"Netlist\": {\"format\": \"pcbcraft\"}} (format pcbcraft, csv or spice), {\"BoardPdf\": {\"layers\": [\"Top Layer\"]}} (empty layers = default set) or {\"Svg\": {\"what\": \"DemoBoard.SchDoc\"}} (a document name or a layer name; empty = the board).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "job": {"type": "object", "description": "The job: {\"name\": \"...\", \"items\": [{\"name\", \"enabled\", \"kind\", \"folder\", \"variant\"}]}"}
                },
                "required": ["job"]
            }
        }),
        json!({
            "name": "run_outputs",
            "description": "Run the output job of a project (the default job when it is empty) and write every file under a folder, in the item folders (Gerber/, Assembly/, BOM/, ...). Returns the files written and one message per item. Disabled items are skipped; items that need a board are skipped when there is no PCB.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project,
                    "folder": {"type": "string", "description": "Output folder, e.g. /Users/me/Desktop/out (created if missing)"}
                },
                "required": ["folder"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_job(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "get_output_job" => self.mcp_get_output_job(a),
            "set_output_job" => self.mcp_set_output_job(a),
            "run_outputs" => self.mcp_run_outputs(a),
            _ => return None,
        })
    }

    fn mcp_get_output_job(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let project = &self.ws.projects[pi];
        let is_default = project.output_job.items.is_empty();
        let job = if is_default { job::default_job() } else { project.output_job.clone() };
        let job = serde_json::to_value(&job).map_err(|e| e.to_string())?;
        Ok(json!({"project": project.name, "default": is_default, "job": job}))
    }

    fn mcp_set_output_job(&mut self, a: &Value) -> Result<Value, String> {
        let raw = a.get("job").ok_or("'job' is required")?;
        let job: OutputJob = serde_json::from_value(raw.clone()).map_err(|e| format!("Bad output job: {e}"))?;
        let pi = self.mcp_find_project(a)?;
        let project = &mut self.ws.projects[pi];
        let items: Vec<&str> = job.items.iter().map(|i| i.name.as_str()).collect();
        let out = json!({"project": project.name, "items": items.len(), "names": items.clone()});
        project.output_job = job;
        Ok(out)
    }

    fn mcp_run_outputs(&mut self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(Value::as_str)
            .filter(|f| !f.trim().is_empty())
            .ok_or("'folder' is required")?;
        let pi = self.mcp_find_project(a)?;
        let project = &self.ws.projects[pi];
        let job = if project.output_job.items.is_empty() {
            job::default_job()
        } else {
            project.output_job.clone()
        };
        let (files, mut messages, prints) = job::run_with_prints(project, &job, &self.lib);
        let written = job::write_files(&files, Path::new(folder))?;
        messages.extend(job::send_prints(&prints));
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        Ok(json!({
            "project": project.name,
            "folder": folder,
            "written": written,
            "files": names,
            "messages": messages,
        }))
    }
}
