//! MCP tools for ipc2581. Add tool schemas to `tools()` and handle them in `call_ipc2581`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_ipc2581",
        "description": "Write the IPC-2581 XML of a PCB (content, BOM, stack-up, padstacks, components, nets, layer features, drills with spans) to the given file path. The BOM follows the document's project (no variant).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                "path": {"type": "string", "description": "Absolute path of the .xml file to write (parent folders are created)"}
            },
            "required": ["path"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ipc2581(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_ipc2581" => Some(self.ipc2581_export(a)),
            _ => None,
        }
    }

    fn ipc2581_export(&mut self, a: &Value) -> Result<Value, String> {
        let path = a.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("'path' is required")?;
        let target = std::path::Path::new(path);
        if !target.is_absolute() {
            return Err("'path' must be an absolute path".into());
        }
        let docs = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
        let doc = match a.get("document").and_then(Value::as_str) {
            Some(q) => docs()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| docs().find(|d| stem_of(&d.name).eq_ignore_ascii_case(q) && is_pcb(d)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?,
            None => self
                .active
                .and_then(|id| find_doc(&self.ws, id))
                .filter(|d| is_pcb(d))
                .or_else(|| docs().find(|d| is_pcb(d)))
                .ok_or("There is no PCB in the workspace yet")?,
        };
        let DocKind::Pcb(pcb) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let project = crate::project::lookup::project_of_doc(&self.ws, doc.id).ok_or_else(|| format!("{} is not in a project", doc.name))?;
        let stamp = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
        let lines = crate::output::bom::bom_with_lib(project, None, Some(&self.lib));
        let text = crate::output::ipc2581::document(&crate::output::ipc2581::Input {
            name: stem_of(&doc.name),
            pcb,
            bom: &lines,
            stamp: &stamp,
        });
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        std::fs::write(target, text.as_bytes()).map_err(|e| format!("Cannot write {path}: {e}"))?;
        Ok(json!({"document": doc.name, "path": path, "bytes": text.len(), "components": pcb.footprints.len()}))
    }
}

/// Name without its extension ("DemoBoard.PcbDoc" -> "DemoBoard").
fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}
