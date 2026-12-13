//! MCP tools for camview: read Gerber and drill files back, compare a board with its
//! own CAM output, and render a folder of CAM files to a PNG. Read-only: nothing changes in the document.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::gerber_read::{self, DrillFile, GerberAttrs};
use crate::output::cam_compare;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "gerber_read",
            "description": "Read a Gerber (RS-274X with X2 attributes) or Excellon drill file back: bounding box in mm, polygon count, area, objects and the attribute summary; for a drill file the hole and route counts and the tools. Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File to read"},
                    "kind": {"type": "string", "enum": ["gerber", "excellon"], "description": "Optional: taken from the content when left out"}
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "cam_compare",
            "description": "Write a board's Gerber and drill files with the CAM writers, read them back and compare them with the model: per layer the area that differs (with the largest differing spots) and every drill hole matched to a file hole. Returns a pass or fail verdict. Read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"}
                }
            }
        }),
        json!({
            "name": "cam_render",
            "description": "Draw the Gerber and drill files of a folder to a PNG for a visual check: layers in colour (copper, mask, paste, silk), holes cut out, the outline left out. Returns the PNG path and the files drawn.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder": {"type": "string", "description": "Folder with the CAM files (not recursive)"},
                    "path": {"type": "string", "description": "PNG file to write; defaults to <folder>/cam_render.png"},
                    "width": {"type": "integer", "description": "Width in pixels, 64 to 8192; default 1200"}
                },
                "required": ["folder"]
            }
        }),
    ]
}

/// Bounding box of drill holes and routes, in mm: [min x, min y, max x, max y].
fn drill_bbox(f: &DrillFile) -> Option<[f64; 4]> {
    let pts = f
        .holes
        .iter()
        .flat_map(|h| std::iter::once((h.x, h.y)).chain(h.end))
        .chain(f.routes.iter().flat_map(|r| r.pts.iter().copied()));
    let (mut lo, mut hi) = ((i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
    let mut any = false;
    for (x, y) in pts {
        any = true;
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    any.then(|| [lo.0 as f64 / 1e6, lo.1 as f64 / 1e6, hi.0 as f64 / 1e6, hi.1 as f64 / 1e6])
}

fn attrs_json(a: &GerberAttrs) -> Value {
    json!({
        "function": a.function,
        "polarity": a.polarity,
        "file": a.file.iter().map(|(n, f)| json!({"name": n, "fields": f})).collect::<Vec<_>>(),
        "objects_by_function": a.objects_by_function,
        "nets": a.nets.iter().collect::<Vec<_>>(),
        "components": a.components.iter().collect::<Vec<_>>(),
        "pins": a.pins,
        "apertures": a.apertures,
        "macros": a.macros,
    })
}

fn gerber_read_tool(a: &Value) -> Result<Value, String> {
    let path = a
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .ok_or("'path' is required")?;
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    let lower = path.to_ascii_lowercase();
    let guessed = if text.trim_start().starts_with("M48") || lower.ends_with(".drl") || lower.ends_with(".xln") {
        "excellon"
    } else {
        "gerber"
    };
    match a.get("kind").and_then(Value::as_str).unwrap_or(guessed) {
        "excellon" => {
            let r = gerber_read::read_excellon(&text);
            let f = r.value;
            let tools: serde_json::Map<String, Value> = f.tools.iter().map(|(t, d)| (format!("T{t}"), json!(*d as f64 / 1e6))).collect();
            Ok(json!({
                "kind": "excellon",
                "holes": f.holes.len(),
                "routes": f.routes.len(),
                "tools_mm": tools,
                "plated": f.plated,
                "function": f.function,
                "inch": f.inch,
                "bbox_mm": drill_bbox(&f),
                "warnings": r.warnings,
            }))
        }
        "gerber" => {
            let r = gerber_read::read_gerber(&text);
            let f = r.value;
            let bbox = f.bbox().map(|(lo, hi)| [lo[0] / 1e6, lo[1] / 1e6, hi[0] / 1e6, hi[1] / 1e6]);
            Ok(json!({
                "kind": "gerber",
                "polygons": f.shape.len(),
                "area_mm2": f.area_mm2(),
                "objects": f.objects,
                "bbox_mm": bbox,
                "attributes": attrs_json(&f.attrs),
                "warnings": r.warnings,
            }))
        }
        other => Err(format!("unknown kind '{other}': use gerber or excellon")),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_camview(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "gerber_read" => Some(gerber_read_tool(a)),
            "cam_compare" => Some(self.cam_compare_tool(a)),
            "cam_render" => Some(cam_render_tool(a)),
            _ => None,
        }
    }

    fn cam_compare_tool(&self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(pcb) = &d.kind else {
            return Err(format!("{} is not a PCB", d.name));
        };
        let r = cam_compare::compare_board(pcb);
        let layers: Vec<Value> = r
            .layers
            .iter()
            .map(|l| {
                json!({
                    "layer": l.layer,
                    "file": l.file,
                    "reference_mm2": l.reference_mm2,
                    "read_mm2": l.read_mm2,
                    "xor_mm2": l.xor_mm2,
                    "ok": l.ok,
                    "error": l.error,
                    "spots": l.spots.iter().map(|s| json!({
                        "min_mm": s.min_mm,
                        "max_mm": s.max_mm,
                        "area_mm2": s.area_mm2,
                        "only_in_file": s.only_in_file,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let dr = &r.drills;
        Ok(json!({
            "document": d.name,
            "verdict": if r.ok { "pass" } else { "fail" },
            "layers": layers,
            "drills": {
                "board_holes": dr.board_holes,
                "file_holes": dr.read_holes,
                "matched": dr.matched,
                "ok": dr.ok,
                "missing": dr.missing,
                "extra": dr.extra,
            },
            "notes": r.notes,
            "frame": "Gerber file frame: origin bottom-left, y up, mm",
        }))
    }
}

fn cam_render_tool(a: &Value) -> Result<Value, String> {
    let folder = a
        .get("folder")
        .and_then(Value::as_str)
        .filter(|f| !f.trim().is_empty())
        .ok_or("'folder' is required")?;
    let width = a.get("width").and_then(Value::as_u64).unwrap_or(1200) as u32;
    let out: PathBuf = a
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(folder).join("cam_render.png"));
    let drawn = cam_compare::render_folder(Path::new(folder), &out, width)?;
    Ok(json!({"png": out.display().to_string(), "files": drawn}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gerber_read_reports_the_area_of_a_flash() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-camview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("flash.gbr");
        std::fs::write(
            &p,
            "%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,Copper,L1,Top*%\n%ADD10C,2*%\nD10*\nX0Y0D03*\nM02*\n",
        )
        .unwrap();
        let v = gerber_read_tool(&json!({"path": p.display().to_string()})).unwrap();
        assert_eq!(v["kind"], "gerber");
        assert_eq!(v["polygons"], 1);
        let area = v["area_mm2"].as_f64().unwrap();
        assert!((area - std::f64::consts::PI).abs() < 0.01, "area {area}");
        assert_eq!(v["attributes"]["function"], "Copper,L1,Top");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
