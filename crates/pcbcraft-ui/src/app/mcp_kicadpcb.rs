//! MCP tools for kicadpcb. Add tool schemas to `tools()` and handle them in `call_kicadpcb`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "kicad_read_board",
        "description": "Read a KiCad .kicad_pcb file and report what it holds (layers, nets, footprints, tracks, vias, zones, outline, graphics) and every warning about what was not imported. Does not change the open workspace.",
        "inputSchema": {
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Path of the .kicad_pcb file"}},
            "required": ["path"]
        }
    })]
}

/// Reads a board file and summarises it.
fn read_board(a: &Value) -> Result<Value, String> {
    let path = a["path"].as_str().ok_or("path is required")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let imp = crate::interop::kicad::pcb::read(&text)?;
    let p = &imp.value;
    let copper: Vec<String> = p.stackup.copper_layers().iter().map(|l| l.name()).collect();
    Ok(json!({
        "path": path,
        "copper_layers": copper,
        "stackup_rows": p.stackup.layers.len(),
        "drill_pairs": p.stackup.drill_pairs.len(),
        "nets": p.nets.len(),
        "footprints": p.footprints.len(),
        "footprint_defs": p.fp_defs.len(),
        "tracks": p.tracks.len(),
        "arcs": p.arcs.len(),
        "vias": p.vias.len(),
        "pours": p.pours.len(),
        "keepouts": p.keepouts.len(),
        "lines": p.lines.len(),
        "regions": p.regions.len(),
        "texts": p.texts.len(),
        "dimensions": p.dimensions.len(),
        "outline": p.outline.as_ref().map(|o| o.len()),
        "board_mm": [p.board_size().0.mm64(), p.board_size().1.mm64()],
        "warnings": imp.warnings,
    }))
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadpcb(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_read_board" => Some(read_board(a)),
            _ => None,
        }
    }
}
