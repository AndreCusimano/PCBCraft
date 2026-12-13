//! MCP tools for gerberx: the Gerber job file and the X2 attributes of a layer.
//! Add tool schemas to `tools()` and handle them in `call_gerberx`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::output::gerber::{self, GerberOptions};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "gerber_job",
            "description": "Describe the Gerber job of a PCB as the .gbrjob JSON (header, general specs, design rules per layer group, material stack-up, and the Gerber files with their FileFunction and FilePolarity). Nothing is written unless 'folder' is given; then the Gerber files and the job file are written there.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "layers": {"type": "array", "items": {"type": "string"}, "description": "Layers to include; empty = every layer in use"},
                    "folder": {"type": "string", "description": "Optional folder to write the Gerber files and the .gbrjob into"}
                }
            }
        }),
        json!({
            "name": "gerber_attributes",
            "description": "Check one Gerber layer: its X2 file attributes (FileFunction, FilePolarity, Part, ProjectId, SameCoordinates, ...) and its apertures with their AperFunction and definition (macros are listed by name; their primitives are in the file).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "layer": {"type": "string", "description": "Layer name, e.g. \"Top Layer\", \"Top Solder\", or \"Profile\" for the board outline"}
                },
                "required": ["layer"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_gerberx(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "gerber_job" => Some(self.gerber_job(a)),
            "gerber_attributes" => Some(self.gerber_attributes(a)),
            _ => None,
        }
    }

    fn gerber_job(&self, a: &Value) -> Result<Value, String> {
        let doc = self.gerber_pcb_doc(a)?;
        let DocKind::Pcb(pcb) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let pcb = &crate::project::params::scoped_board(&self.ws, doc, pcb);
        let prefix = stem(&doc.name).to_string();
        let layers = Self::gerber_layers(a)?;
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
        let mut listed = Vec::new();
        if let Some(folder) = a.get("folder").and_then(Value::as_str).filter(|f| !f.is_empty()) {
            std::fs::create_dir_all(folder).map_err(|e| format!("Cannot create {folder}: {e}"))?;
            for f in &files {
                std::fs::write(std::path::Path::new(folder).join(&f.name), &f.bytes).map_err(|e| format!("Cannot write {}: {e}", f.name))?;
            }
            listed.push(json!({"folder": folder}));
        }
        let job_json: Value = serde_json::from_slice(&files.last().map(|f| f.bytes.clone()).unwrap_or_default()).map_err(|e| e.to_string())?;
        let names: Vec<Value> = files.iter().map(|f| json!({"name": f.name, "bytes": f.bytes.len()})).collect();
        Ok(json!({"document": doc.name, "job": job_json, "files": names, "written": listed}))
    }

    fn gerber_attributes(&self, a: &Value) -> Result<Value, String> {
        let doc = self.gerber_pcb_doc(a)?;
        let DocKind::Pcb(pcb) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let pcb = &crate::project::params::scoped_board(&self.ws, doc, pcb);
        let prefix = stem(&doc.name).to_string();
        let name = a.get("layer").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or("'layer' is required")?;
        let (layers, want) = if name.eq_ignore_ascii_case("profile") {
            (vec![], gerber::file_name(&prefix, None))
        } else {
            let layer = Layer::from_name(name).ok_or_else(|| format!("Unknown layer '{name}'"))?;
            (vec![layer], gerber::file_name(&prefix, Some(layer)))
        };
        let files = gerber::write(
            pcb,
            &GerberOptions {
                prefix,
                layers,
                ..Default::default()
            },
        )?;
        let file = files
            .iter()
            .find(|f| f.name == want)
            .ok_or_else(|| format!("{name} is not in use on {}", doc.name))?;
        Ok(json!({"document": doc.name, "layer": name, "gerber": gerber::attributes_of(file)}))
    }
}
