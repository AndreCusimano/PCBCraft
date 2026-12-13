//! MCP tools for panel: panel documents made from board documents, their
//! features, and the flattened board they produce.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::panel::{auto_panel, flatten};
use crate::model::panel::{Breakaway, MouseBites, FEATURE_PREFIX};
use crate::units::Nm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    let document = json!({"type": "string", "description": "Panel document name (e.g. DemoBoard_Panel.PcbDoc) or id; defaults to the open panel"});
    vec![
        json!({
            "name": "create_panel",
            "description": "Panelization: make a panel PCB document that holds cols x rows copies of a board document, with rails, breakaways between the copies (tabs with optional mouse bites, or V-score), three fiducials and two tooling holes. Returns the new document. The panel is written as one flattened board by the outputs and by flatten_panel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "board": {"type": "string", "description": "Board document to copy (e.g. DemoBoard.PcbDoc)"},
                    "cols": {"type": "integer", "minimum": 1, "description": "Copies along x"},
                    "rows": {"type": "integer", "minimum": 1, "description": "Copies along y"},
                    "gap": {"type": "number", "description": "Space between copies in mm (default 2)"},
                    "rails": {"type": "number", "description": "Rail width on every side in mm (default 5)"},
                    "breakaway": {"type": "string", "enum": ["tab", "vscore"], "description": "Breakaway in every gap (default tab)"},
                    "tab_width": {"type": "number", "description": "Tab width in mm (default 2); tab only"},
                    "tab_count": {"type": "integer", "minimum": 0, "description": "Tabs per gap segment (default 2); tab only"},
                    "mouse_bites": {"type": "boolean", "description": "Perforate the tab break lines (default true); tab only"},
                    "name": {"type": "string", "description": "Name of the new document (default <board>_Panel.PcbDoc)"}
                },
                "required": ["board", "cols", "rows"]
            }
        }),
        json!({
            "name": "panel_info",
            "description": "Describe a panel document: its board arrays, rails, breakaways, fiducials, tooling holes and panel size.",
            "inputSchema": {
                "type": "object",
                "properties": {"project": project.clone(), "document": document.clone()}
            }
        }),
        json!({
            "name": "flatten_panel",
            "description": "Flatten a panel document into the single board the outputs write (every copy, breakaways, features, routing contours) and return a summary: part, track and via counts, outline area, holes, fiducials and contour lines.",
            "inputSchema": {
                "type": "object",
                "properties": {"project": project, "document": document}
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_panel(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "create_panel" => self.mcp_create_panel(a),
            "panel_info" => self.mcp_panel_info(a),
            "flatten_panel" => self.mcp_flatten_panel(a),
            _ => return None,
        })
    }

    /// The panel document named by `document` (or the open PCB) as a clone, with its id.
    fn mcp_panel_pcb(&self, a: &Value) -> Result<(u64, Pcb), String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let pcb = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| match &d.kind {
                DocKind::Pcb(b) if d.id == id => Some((**b).clone()),
                _ => None,
            })
            .ok_or("Not a PCB document")?;
        Ok((id, pcb))
    }

    fn mcp_create_panel(&mut self, a: &Value) -> Result<Value, String> {
        let board_name = arg_str(a, "board").ok_or("'board' is required")?;
        let mm = |key: &str, default: f64| -> Result<Nm, String> {
            match a.get(key) {
                None | Some(Value::Null) => Ok(Nm::from_mm(default)),
                Some(v) => v
                    .as_f64()
                    .filter(|x| *x >= 0.0)
                    .map(Nm::from_mm)
                    .ok_or(format!("'{key}' must be a number of mm, 0 or more")),
            }
        };
        let count = |key: &str| -> Result<u32, String> { a.get(key).and_then(Value::as_u64).map(|n| n as u32).ok_or(format!("'{key}' is required")) };
        let (cols, rows) = (count("cols")?, count("rows")?);
        if cols == 0 || rows == 0 {
            return Err("'cols' and 'rows' must be 1 or more".into());
        }
        let gap = mm("gap", 2.0)?;
        let rails = mm("rails", 5.0)?;
        let kind = match arg_str(a, "breakaway").unwrap_or("tab") {
            "tab" => {
                let mouse_bites = a.get("mouse_bites").and_then(Value::as_bool).unwrap_or(true).then(|| MouseBites {
                    hole: Nm::from_mm(0.5),
                    pitch: Nm::from_mm(0.8),
                });
                let tab_count = a.get("tab_count").and_then(Value::as_u64).unwrap_or(2) as u32;
                Breakaway::Tab {
                    width: mm("tab_width", 2.0)?,
                    count: tab_count,
                    mouse_bites,
                }
            }
            "vscore" => Breakaway::VScore { web: Nm::from_mm(0.3) },
            other => return Err(format!("breakaway must be \"tab\" or \"vscore\", not \"{other}\"")),
        };
        let pi = self.mcp_find_project(a)?;
        let (source, board) = self.ws.projects[pi]
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(b) if d.name.eq_ignore_ascii_case(board_name) || stem(&d.name).eq_ignore_ascii_case(board_name) => Some((d.id, (**b).clone())),
                _ => None,
            })
            .ok_or_else(|| format!("No PCB document called '{board_name}' in {}", self.ws.projects[pi].name))?;
        let panel = auto_panel(source, &board, cols, rows, gap, rails, kind);
        let name = arg_str(a, "name")
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}_Panel.PcbDoc", stem(board_name)));
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        let (w, h) = (panel.board_size().0.mm(), panel.board_size().1.mm());
        self.ws.projects[pi].docs.push(Document {
            id,
            name: name.clone(),
            kind: DocKind::Pcb(Box::new(panel)),
        });
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "document": name,
            "id": id,
            "source": source,
            "copies": cols * rows,
            "panel_mm": [w, h],
        }))
    }

    fn mcp_panel_info(&mut self, a: &Value) -> Result<Value, String> {
        let (id, pcb) = self.mcp_panel_pcb(a)?;
        let arrays: Vec<Value> = pcb
            .board_arrays
            .iter()
            .map(|r| {
                json!({
                    "source": r.source,
                    "origin_mm": [r.origin[0].mm(), r.origin[1].mm()],
                    "cols": r.cols,
                    "rows": r.rows,
                    "pitch_mm": [r.pitch[0].mm(), r.pitch[1].mm()],
                    "rot_deg": r.rot_deg,
                    "mirror": r.mirror,
                })
            })
            .collect();
        let gaps: Vec<Value> = pcb
            .panel
            .gaps
            .iter()
            .map(|g| {
                json!({
                    "array": g.array,
                    "direction": if g.vertical { "between columns" } else { "between rows" },
                    "index": g.index,
                    "breakaway": match &g.kind {
                        Breakaway::Tab { width, count, mouse_bites } => json!({
                            "type": "tab", "width_mm": width.mm(), "count": count,
                            "mouse_bites": mouse_bites.map(|m| json!({"hole_mm": m.hole.mm(), "pitch_mm": m.pitch.mm()})),
                        }),
                        Breakaway::VScore { web } => json!({"type": "vscore", "web_mm": web.mm()}),
                    },
                })
            })
            .collect();
        let r = pcb.panel.rails;
        Ok(json!({
            "document": pcb_name(self, id),
            "id": id,
            "panel_mm": [pcb.board_size().0.mm(), pcb.board_size().1.mm()],
            "arrays": arrays,
            "rails_mm": {"top": r.top.mm(), "bottom": r.bottom.mm(), "left": r.left.mm(), "right": r.right.mm()},
            "gaps": gaps,
            "fiducials": pcb.panel.fiducials.len(),
            "tooling_holes": pcb.panel.tooling_holes.len(),
        }))
    }

    fn mcp_flatten_panel(&mut self, a: &Value) -> Result<Value, String> {
        let (id, pcb) = self.mcp_panel_pcb(a)?;
        if pcb.board_arrays.is_empty() {
            return Err("This PCB has no board arrays; create one with create_panel".into());
        }
        let flat = flatten(&pcb, &self.ws)?;
        let count = |p: &str| flat.footprints.iter().filter(|f| f.designator.starts_with(p)).count();
        let parts = flat.footprints.iter().filter(|f| !f.footprint.starts_with(FEATURE_PREFIX)).count();
        let route = flat.lines.iter().filter(|l| l.layer == crate::board::panel::ROUTE_LAYER).count();
        let score = flat.lines.iter().filter(|l| l.layer == crate::board::panel::SCORE_LAYER).count();
        Ok(json!({
            "document": pcb_name(self, id),
            "id": id,
            "parts": parts,
            "tracks": flat.tracks.len(),
            "vias": flat.vias.len(),
            "outline_mm2": flat.board_area(),
            "mouse_bites": count("MB"),
            "fiducials": count("FID"),
            "tooling_holes": count("TH"),
            "routing_lines": route,
            "vscore_lines": score,
        }))
    }
}

/// A string argument, empty counts as missing.
fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// Name of the document with `id` in the workspace.
fn pcb_name(app: &WorkbenchApp, id: u64) -> String {
    app.ws
        .projects
        .iter()
        .flat_map(|p| p.docs.iter())
        .find(|d| d.id == id)
        .map(|d| d.name.clone())
        .unwrap_or_default()
}
