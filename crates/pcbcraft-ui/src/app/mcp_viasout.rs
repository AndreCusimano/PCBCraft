//! MCP tools for HDI drill files and drill documentation. Add tool schemas to `tools()` and handle them in `call_viasout`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::output::{drill_doc, excellon};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "export_drill_pairs",
            "description": "Write the drill files of a PCB into a folder, one per drill pair of the stack: <name>-PTH.drl (through holes), <name>-<from>-<to>.drl for each blind, buried or micro span (e.g. <name>-Top-Mid1.drl), <name>-NPTH.drl for non-plated holes, and <name>-backdrill-top.drl / -bottom.drl for back-drills (the tool is the back-drill diameter). Routed slots are G85. Also writes <name>-DrillTable.csv and the drill drawing <name>-DrillDrawing.gbr. Returns the files and the drill table rows (file, tool, diameter, plated, span, holes, slots).",
            "inputSchema": {"type": "object", "properties": {
                "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                "folder": {"type": "string", "description": "Absolute folder to write the files into (created when missing)"}
            }, "required": ["folder"]}
        }),
        json!({
            "name": "drill_table",
            "description": "The drill table of a PCB as rows, without writing files: one row per tool of each drill file (file, tool number, diameter in mm, plated, span such as Top-Bottom or Top to Mid2 for a back-drill, holes, slots, drawing symbol), and the same table as text.",
            "inputSchema": {"type": "object", "properties": {
                "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"}
            }}
        }),
    ]
}

/// Table rows as JSON objects.
fn rows_json(rows: &[drill_doc::Row]) -> Vec<Value> {
    rows.iter()
        .map(|r| json!({"file": r.file, "tool": r.tool, "diameter": r.dia_mm, "plated": r.plated, "span": r.span, "holes": r.holes, "slots": r.slots, "symbol": r.symbol}))
        .collect()
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_viasout(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_drill_pairs" => Some(self.export_drill_pairs(a)),
            "drill_table" => Some(self.drill_table_rows(a)),
            _ => None,
        }
    }

    /// The id of the PCB named by `document`, else of the open one.
    fn viasout_pcb(&self, a: &Value) -> Result<u64, String> {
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

    fn export_drill_pairs(&self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or("folder is required")?;
        let id = self.viasout_pcb(a)?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(p) = &d.kind else {
            return Err("Not a PCB".into());
        };
        let prefix = stem(&d.name).to_string();
        let mut files = excellon::write(p, &prefix)?;
        files.extend(drill_doc::files(p, &prefix));
        let dir = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for f in &files {
            std::fs::write(dir.join(&f.name), &f.bytes).map_err(|e| e.to_string())?;
        }
        let rows = drill_doc::rows(p, &prefix);
        Ok(json!({
            "document": d.name,
            "folder": dir.display().to_string(),
            "files": files.iter().map(|f| json!({"name": f.name, "bytes": f.bytes.len()})).collect::<Vec<_>>(),
            "drill_table": rows_json(&rows),
        }))
    }

    fn drill_table_rows(&self, a: &Value) -> Result<Value, String> {
        let id = self.viasout_pcb(a)?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(p) = &d.kind else {
            return Err("Not a PCB".into());
        };
        let prefix = stem(&d.name).to_string();
        let rows = drill_doc::rows(p, &prefix);
        let holes: usize = rows.iter().map(|r| r.holes).sum();
        Ok(json!({
            "document": d.name,
            "rows": rows_json(&rows),
            "holes": holes,
            "text": drill_doc::table_text(&rows),
        }))
    }
}
