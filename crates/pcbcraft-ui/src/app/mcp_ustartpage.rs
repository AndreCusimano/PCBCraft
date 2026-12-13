//! MCP tools for ustartpage: the recent projects list of the Open window.
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "recent_projects",
            "description": "The Recent Projects list of the Open window, newest first: each entry has the name, the path and whether the file exists on this computer.",
            "inputSchema": {"type": "object", "properties": {}, "required": []}
        }),
        json!({
            "name": "remove_recent_project",
            "description": "Take a project out of the Recent Projects list (the file itself is not deleted). Returns removed=false when the path is not in the list.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Path of the project or project group as listed by recent_projects"}
            }, "required": ["path"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ustartpage(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "recent_projects" => {
                let projects: Vec<Value> = self
                    .prefs
                    .recent_projects
                    .iter()
                    .map(|p| {
                        let name = std::path::Path::new(p)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.clone());
                        json!({"name": name, "path": p, "exists": std::path::Path::new(p).exists()})
                    })
                    .collect();
                Ok(json!({"projects": projects}))
            }
            "remove_recent_project" => match a.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                Some(path) => {
                    let removed = self.forget_recent_project(path);
                    Ok(json!({"removed": removed, "path": path}))
                }
                None => Err("'path' is required".into()),
            },
            _ => return None,
        })
    }
}
