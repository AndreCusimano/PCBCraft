//! MCP tools for drill output. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_drill",
        "description": "Write the Excellon drill files of a PCB into a folder: <name>-PTH.drl (vias and plated pads) and <name>-NPTH.drl (footprint non-plated holes); a file is written only when it has holes. Returns the file names and the drill table (diameter, count, plated).",
        "inputSchema": {"type": "object", "properties": {
            "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
            "folder": {"type": "string", "description": "Absolute folder to write the files into (created when missing)"}
        }, "required": ["folder"]}
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_drill(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_drill" => Some(self.drill_export(a)),
            _ => None,
        }
    }

    /// The PCB named by `document`, else the open one.
    fn drill_doc(&self, a: &Value) -> Result<u64, String> {
        let is_pcb = |id: u64| find_doc(&self.ws, id).is_some_and(|d| matches!(d.kind, DocKind::Pcb(_)));
        if let Some(q) = a.get("document").and_then(|v| v.as_str()) {
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.clone().find(|d| stem(&d.name).eq_ignore_ascii_case(q) && matches!(d.kind, DocKind::Pcb(_))))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            if !matches!(d.kind, DocKind::Pcb(_)) {
                return Err(format!("{} is not a PCB", d.name));
            }
            return Ok(d.id);
        }
        self.active.filter(|id| is_pcb(*id)).ok_or_else(|| "No PCB is open; pass document".to_string())
    }

    fn drill_export(&mut self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or("folder is required")?;
        let id = self.drill_doc(a)?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(p) = &d.kind else { return Err("Not a PCB".into()) };
        let prefix = stem(&d.name).to_string();
        let files = crate::output::excellon::write(p, &prefix)?;
        let dir = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for f in &files {
            std::fs::write(dir.join(&f.name), &f.bytes).map_err(|e| e.to_string())?;
        }
        let table: Vec<Value> = crate::output::excellon::drill_table(p)
            .into_iter()
            .map(|(dia, count, plated)| json!({"diameter": dia, "count": count, "plated": plated}))
            .collect();
        Ok(json!({
            "document": d.name,
            "folder": dir.display().to_string(),
            "files": files.iter().map(|f| json!({"name": f.name, "bytes": f.bytes.len()})).collect::<Vec<_>>(),
            "drill_table": table,
        }))
    }
}
