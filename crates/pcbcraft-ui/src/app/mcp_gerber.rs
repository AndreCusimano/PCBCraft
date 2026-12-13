//! MCP tools for Gerber output. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::model::Layer;
use crate::output::gerber::{self, GerberOptions};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_gerber",
        "description": "Write Gerber X2 files (one per copper, mask, paste and overlay layer in use, plus the board outline) into a folder. Returns the file names and sizes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                "folder": {"type": "string", "description": "Folder to write the files into (created if missing)"},
                "prefix": {"type": "string", "description": "File name prefix; defaults to the PCB's name"},
                "layers": {"type": "array", "items": {"type": "string"}, "description": "Layers to write, e.g. [\"Top Layer\", \"Bottom Layer\"]; empty = every layer in use"}
            },
            "required": ["folder"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_gerber(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_gerber" => Some(self.export_gerber(a)),
            _ => None,
        }
    }

    /// The PCB a Gerber tool works on: `document` (name, id or stem), else the open PCB, else the
    /// first PCB of the workspace.
    pub(super) fn gerber_pcb_doc<'a>(&'a self, a: &Value) -> Result<&'a Document, String> {
        let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
        let docs = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        match a.get("document").and_then(Value::as_str) {
            Some(q) => docs()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| docs().find(|d| stem(&d.name).eq_ignore_ascii_case(q) && is_pcb(d)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names.")),
            None => self
                .active
                .and_then(|id| find_doc(&self.ws, id))
                .filter(|d| is_pcb(d))
                .or_else(|| docs().find(|d| is_pcb(d)))
                .ok_or_else(|| "There is no PCB in the workspace yet".to_string()),
        }
    }

    /// The `layers` argument as layers; empty when absent.
    pub(super) fn gerber_layers(a: &Value) -> Result<Vec<Layer>, String> {
        let mut layers = Vec::new();
        if let Some(list) = a.get("layers").and_then(Value::as_array) {
            for v in list {
                let name = v.as_str().ok_or("'layers' must be a list of layer names")?;
                layers.push(Layer::from_name(name).ok_or_else(|| format!("Unknown layer '{name}'"))?);
            }
        }
        Ok(layers)
    }

    fn export_gerber(&self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(Value::as_str)
            .filter(|f| !f.is_empty())
            .ok_or("'folder' is required")?;
        let doc = self.gerber_pcb_doc(a)?;
        let DocKind::Pcb(pcb) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let pcb = &crate::project::params::scoped_board(&self.ws, doc, pcb);
        let layers = Self::gerber_layers(a)?;
        let prefix = a
            .get("prefix")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .unwrap_or(stem(&doc.name))
            .to_string();
        let mut files = gerber::write(
            pcb,
            &GerberOptions {
                prefix: prefix.clone(),
                layers,
                ..Default::default()
            },
        )?;
        let job = gerber::job_file(pcb, &prefix, &files);
        files.push(job);
        std::fs::create_dir_all(folder).map_err(|e| format!("Cannot create {folder}: {e}"))?;
        let dir = std::path::Path::new(folder);
        let mut listed = Vec::new();
        for f in &files {
            std::fs::write(dir.join(&f.name), &f.bytes).map_err(|e| format!("Cannot write {}: {e}", f.name))?;
            listed.push(json!({"name": f.name, "bytes": f.bytes.len()}));
        }
        Ok(json!({"document": doc.name, "folder": folder, "files": listed}))
    }
}
