//! MCP tools for project packager, add existing. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::output::job;
use crate::util::package;
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    vec![
        json!({
            "name": "package_project",
            "description": "Write a project to one ZIP file: <project>/<project>.pcbcraft.json (the project alone, save-file format), <project>/Library/Components.json (the library components, symbols and footprints the project uses) and, with include_outputs, <project>/Outputs/ (the files of the project's output job, the default job when it is empty). Read it back with add_existing_documents or the packager.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "path": {"type": "string", "description": "File to write, e.g. /Users/me/Desktop/DemoBoard.zip (folders are created)"},
                    "include_outputs": {"type": "boolean", "description": "Also run the output job into Outputs/ (default false)"}
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "add_existing_documents",
            "description": "Add Existing: copy the documents of a PCBCraft save file (.json, e.g. a saved workspace or the project file inside a package) into a project. New ids are given; a name already in use gets \" (2)\", \" (3)\" ... before its extension. Returns the names added.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project,
                    "path": {"type": "string", "description": "PCBCraft save file to read, e.g. /Users/me/Desktop/Other.json"}
                },
                "required": ["path"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_package(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "package_project" => self.mcp_package_project(a),
            "add_existing_documents" => self.mcp_add_existing_documents(a),
            _ => return None,
        })
    }

    fn mcp_package_project(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.trim().is_empty())
            .ok_or("'path' is required")?;
        let include_outputs = a.get("include_outputs").and_then(Value::as_bool).unwrap_or(false);
        let pi = self.mcp_find_project(a)?;
        let project = &self.ws.projects[pi];
        let (outputs, messages) = if include_outputs {
            let job = if project.output_job.items.is_empty() {
                job::default_job()
            } else {
                project.output_job.clone()
            };
            let (files, messages) = job::run(project, &job, &self.lib);
            (Some(files), messages)
        } else {
            (None, vec![])
        };
        let n_outputs = outputs.as_ref().map_or(0, Vec::len);
        let bytes = package::package_project(&self.ws, pi, &self.lib, outputs);
        if let Some(dir) = Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
        }
        std::fs::write(path, &bytes).map_err(|e| format!("Couldn't write {path}: {e}"))?;
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "path": path,
            "bytes": bytes.len(),
            "output_files": n_outputs,
            "messages": messages,
        }))
    }

    fn mcp_add_existing_documents(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.trim().is_empty())
            .ok_or("'path' is required")?;
        let pi = self.mcp_find_project(a)?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {path}: {e}"))?;
        let added = package::import_documents(&mut self.ws, pi, &text)?;
        Ok(json!({"project": self.ws.projects[pi].name, "added": added}))
    }
}
