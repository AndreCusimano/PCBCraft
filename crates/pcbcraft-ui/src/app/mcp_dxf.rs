//! MCP tools for dxf: DXF export of a board, reading a DXF file, and importing its
//! outline or graphics onto a board. Add tool schemas to `tools()` and handle them in `call_dxf`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::dxf::{self, DxfShape, Placement};
use crate::model::Layer;
use crate::units::Nm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc_prop = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let placement = json!({
        "offset": {"type": "array", "items": {"type": "number"}, "description": "Board position of the file's origin, [x, y] in mm (default [0, 0])"},
        "scale": {"type": "number", "description": "Extra scale on top of the file's units (default 1)"},
        "flip_y": {"type": "boolean", "description": "Mirror y as the DXF writer does (board y = height - file y). Default true"}
    });
    vec![
        json!({
            "name": "export_dxf",
            "description": "Write the board as an ASCII DXF (AutoCAD 2000 format, mm). The outline is always written; 'layers' picks the other layers (empty = copper and holes). Returns the file name and size.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc_prop.clone(),
                    "path": {"type": "string", "description": "File to write, e.g. /Users/me/out/board.dxf"},
                    "layers": {"type": "array", "items": {"type": "string"}, "description": "Board layers to write, e.g. [\"Top Layer\", \"Keep-Out Layer\", \"Drill\"]; empty = copper and holes"}
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "dxf_read",
            "description": "Read a DXF file: its units, layer table, entity counts, the closed loops per layer (after chaining open pieces within the tolerance) and warnings. Nothing is changed on the board.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "DXF file to read"},
                    "tolerance": {"type": "number", "description": "Chaining tolerance in mm for open pieces (default 0.01)"}
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "import_dxf_outline",
            "description": "Set the board outline from the largest closed loop of a DXF layer. Arcs are flattened to within 1 um. Returns the number of corners.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc_prop.clone(),
                    "path": {"type": "string", "description": "DXF file to read"},
                    "dxf_layer": {"type": "string", "description": "DXF layer holding the outline"},
                    "tolerance": {"type": "number", "description": "Chaining tolerance in mm (default 0.01)"},
                    "offset": placement["offset"].clone(),
                    "scale": placement["scale"].clone(),
                    "flip_y": placement["flip_y"].clone()
                },
                "required": ["path", "dxf_layer"]
            }
        }),
        json!({
            "name": "import_dxf_graphics",
            "description": "Import the shapes of a DXF layer onto a board layer: segments become lines and bulged segments arcs; texts become text. Target 'Keep-Out Layer' makes one keep-out per closed loop. Returns the counts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc_prop,
                    "path": {"type": "string", "description": "DXF file to read"},
                    "dxf_layer": {"type": "string", "description": "DXF layer to import"},
                    "layer": {"type": "string", "description": "Board layer to put it on, e.g. \"Mechanical 1\" or \"Keep-Out Layer\""},
                    "width_mm": {"type": "number", "description": "Line width in mm for lines and arcs (default 0.1)"},
                    "offset": placement["offset"],
                    "scale": placement["scale"],
                    "flip_y": placement["flip_y"]
                },
                "required": ["path", "dxf_layer", "layer"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_dxf(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_dxf" => Some(self.export_dxf(a)),
            "dxf_read" => Some(dxf_read(a)),
            "import_dxf_outline" => Some(self.import_dxf_outline(a)),
            "import_dxf_graphics" => Some(self.import_dxf_graphics(a)),
            _ => None,
        }
    }

    /// The PCB a tool means: by name or id, else the active one, else the first PCB.
    fn dxf_pcb_doc(&self, a: &Value) -> Result<u64, String> {
        let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
        let docs = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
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
        if !is_pcb(doc) {
            return Err(format!("{} is not a PCB", doc.name));
        }
        Ok(doc.id)
    }

    fn export_dxf(&mut self, a: &Value) -> Result<Value, String> {
        let path = a.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("'path' is required")?;
        let id = self.dxf_pcb_doc(a)?;
        let mut layers = Vec::new();
        if let Some(list) = a.get("layers").and_then(Value::as_array) {
            for v in list {
                layers.push(v.as_str().ok_or("'layers' must be a list of layer names")?.to_string());
            }
        }
        let text = {
            let doc = find_doc(&self.ws, id).ok_or("document vanished")?;
            let DocKind::Pcb(pcb) = &doc.kind else {
                return Err(format!("{} is not a PCB", doc.name));
            };
            crate::output::dxf::write(pcb, &layers)?
        };
        if let Some(dir) = std::path::Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        std::fs::write(path, text.as_bytes()).map_err(|e| format!("Cannot write {path}: {e}"))?;
        Ok(json!({"path": path, "bytes": text.len(), "layers": layers}))
    }

    fn import_dxf_outline(&mut self, a: &Value) -> Result<Value, String> {
        let shapes = read_shapes(a)?;
        let layer = required_str(a, "dxf_layer")?;
        let tol = a.get("tolerance").and_then(Value::as_f64).unwrap_or(0.01);
        let pl = placement(a)?;
        let id = self.dxf_pcb_doc(a)?;
        self.mcp_edit_pcb(id, |p| {
            dxf::import_outline(p, &shapes, &layer, tol, pl).map(|corners| json!({"corners": corners, "dxf_layer": layer}))
        })
    }

    fn import_dxf_graphics(&mut self, a: &Value) -> Result<Value, String> {
        let shapes = read_shapes(a)?;
        let dxf_layer = required_str(a, "dxf_layer")?;
        let name = required_str(a, "layer")?;
        let target = Layer::from_name(&name).ok_or_else(|| format!("Unknown layer '{name}'"))?;
        let width = Nm::from_mm(a.get("width_mm").and_then(Value::as_f64).unwrap_or(0.1));
        let pl = placement(a)?;
        let id = self.dxf_pcb_doc(a)?;
        self.mcp_edit_pcb(id, |p| {
            let rep = dxf::import_graphics(p, &shapes, &dxf_layer, target, width, pl);
            Ok(json!({
                "dxf_layer": dxf_layer,
                "layer": target.name(),
                "lines": rep.lines,
                "arcs": rep.arcs,
                "keepouts": rep.keepouts,
                "texts": rep.texts,
                "skipped": rep.skipped
            }))
        })
    }
}

fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

fn required_str(a: &Value, key: &str) -> Result<String, String> {
    a.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("'{key}' is required"))
}

/// Reads the DXF file named by `path` and returns its shapes (warnings are dropped).
fn read_shapes(a: &Value) -> Result<Vec<DxfShape>, String> {
    let path = required_str(a, "path")?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("Cannot read {path}: {e}"))?;
    Ok(dxf::parse(&text)?.shapes)
}

/// The placement arguments: offset [x, y] in mm, scale, flip_y (default true).
fn placement(a: &Value) -> Result<Placement, String> {
    let mut pl = Placement::default();
    if let Some(o) = a.get("offset") {
        let arr = o.as_array().filter(|v| v.len() == 2).ok_or("'offset' must be [x, y] in mm")?;
        pl.offset = [
            arr[0].as_f64().ok_or("'offset' must be numbers")?,
            arr[1].as_f64().ok_or("'offset' must be numbers")?,
        ];
    }
    if let Some(s) = a.get("scale").and_then(Value::as_f64) {
        if s <= 0.0 {
            return Err("'scale' must be positive".into());
        }
        pl.scale = s;
    }
    if let Some(f) = a.get("flip_y").and_then(Value::as_bool) {
        pl.flip_y = f;
    }
    Ok(pl)
}

/// Reads a DXF file: units, layers, entity counts, closed loops per layer and warnings.
fn dxf_read(a: &Value) -> Result<Value, String> {
    let path = required_str(a, "path")?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("Cannot read {path}: {e}"))?;
    let file = dxf::parse(&text)?;
    let tol = a.get("tolerance").and_then(Value::as_f64).unwrap_or(0.01);
    let mut layer_names: Vec<String> = file.shapes.iter().map(|s| s.layer().to_string()).collect();
    layer_names.sort();
    layer_names.dedup();
    let loops: Vec<Value> = layer_names
        .iter()
        .map(|l| {
            let found = dxf::loops(&file.shapes, l, tol);
            let areas: Vec<f64> = found.iter().map(|lp| dxf::area(lp)).collect();
            json!({"layer": l, "closed_loops": found.len(), "areas_mm2": areas})
        })
        .collect();
    let layers: Vec<Value> = file.layers.iter().map(|(n, c)| json!({"name": n, "colour": c})).collect();
    Ok(json!({
        "unit_mm": file.unit_mm,
        "layers": layers,
        "entities": file.counts,
        "shapes": file.shapes.len(),
        "loops": loops,
        "warnings": file.warnings
    }))
}
