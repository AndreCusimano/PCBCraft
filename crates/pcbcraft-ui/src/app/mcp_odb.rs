//! MCP tools for odb: ODB++ export of one board as a .tgz archive.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::output::odbpp;
use serde_json::{json, Value};

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_odb",
        "description": "Export one PCB as an ODB++ product model (.tgz archive of the job directory tree). `path` is the .tgz file to write, or an existing folder to write <board>.tgz into.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB document name (e.g. DemoBoard.PcbDoc) or id; defaults to the open PCB"},
                "path": {"type": "string", "description": "Output .tgz file path, or a folder"}
            },
            "required": ["path"]
        }
    })]
}

fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name)
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_odb(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_odb" => Some(self.mcp_export_odb(a)),
            _ => None,
        }
    }

    fn mcp_export_odb(&mut self, a: &Value) -> Result<Value, String> {
        let path = text_arg(a, "path").ok_or("path is required")?;
        let id = self.mcp_odb_pcb(a)?;
        let doc = find_doc(&self.ws, id).ok_or("No such document")?;
        let DocKind::Pcb(board) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let job = stem_of(&doc.name).to_string();
        let file = odbpp::write(board, &job)?.into_iter().next().ok_or("the ODB++ writer gave no file")?;
        let p = std::path::Path::new(path);
        let target = if p.is_dir() { p.join(&file.name) } else { p.to_path_buf() };
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, &file.bytes).map_err(|e| format!("Could not write {}: {e}", target.display()))?;
        Ok(json!({"path": target.display().to_string(), "bytes": file.bytes.len(), "job": job}))
    }

    /// The PCB named by `document`, else the open one, else the first PCB in the workspace.
    fn mcp_odb_pcb(&self, a: &Value) -> Result<u64, String> {
        let is_pcb = |id: u64| find_doc(&self.ws, id).is_some_and(|d| matches!(d.kind, DocKind::Pcb(_)));
        if let Some(q) = text_arg(a, "document") {
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| {
                    all.clone()
                        .find(|d| stem_of(&d.name).eq_ignore_ascii_case(q) && matches!(d.kind, DocKind::Pcb(_)))
                })
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if matches!(d.kind, DocKind::Pcb(_)) {
                Ok(d.id)
            } else {
                Err(format!("{} is not a PCB", d.name))
            };
        }
        if let Some(id) = self.active.filter(|id| is_pcb(*id)) {
            return Ok(id);
        }
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no PCB in the workspace yet; create one with create_document".into())
    }
}
