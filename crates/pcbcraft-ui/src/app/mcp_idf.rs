//! MCP tools for the IDF 3.0 exchange: `export_idf` writes the board (`.emn`) and library (`.emp`) files,
//! `idf_read` summarises a board file, `idf_apply` moves the outline and the footprints of a PCB to the file's
//! outline and placements (matched by reference designator). See `output::idf` and `interop::idf`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::idf::{self as read, What};
use crate::output::idf::{self as write, IdfUnits};
use serde_json::{json, Value};
use std::path::Path;

fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = json!({"type": "string", "description": "PCB document name or id; defaults to the open PCB."});
    let path = json!({"type": "string", "description": "IDF board file, e.g. /Users/me/Desktop/DemoBoard.emn. The library file (.emp) with the same name next to it is read too, when it exists."});
    vec![
        json!({
            "name": "export_idf",
            "description": "Write the PCB as IDF 3.0 files: <board>.emn (board outline with thickness, arcs as included angles, drilled holes, placements with side and rotation, route and place keep-outs) and <board>.emp (electrical outline and height per package, always MM). The board file is in MM or THOU.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": document.clone(),
                    "folder": {"type": "string", "description": "Folder to write into, e.g. /Users/me/Desktop/idf (created if missing)."},
                    "units": {"type": "string", "enum": ["MM", "THOU"], "description": "Units of the board file (default MM)."}
                },
                "required": ["folder"]
            }
        }),
        json!({
            "name": "idf_read",
            "description": "Summarise an IDF 3.0 board file (.emn) and its library file (.emp) when present: units, outline corners and thickness, holes by kind, placements (with package height from the library), keep-outs and reader warnings. Read only; no document changes.",
            "inputSchema": {"type": "object", "properties": {"path": path.clone()}, "required": ["path"]}
        }),
        json!({
            "name": "idf_apply",
            "description": "Apply an IDF 3.0 board file to a PCB: what \"outline\" replaces the board shape with the file's outline (arcs turned into chords within 0.5 um); \"placements\" moves and turns each footprint to the file position matched by reference designator (side is reported, not changed; locked footprints are not moved); \"both\" (default) does both. One undo step. dry_run true only reports the differences.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": document,
                    "path": path,
                    "what": {"type": "string", "enum": ["outline", "placements", "both"]},
                    "dry_run": {"type": "boolean", "description": "true = report only (default false)"}
                },
                "required": ["path"]
            }
        }),
    ]
}

/// The text of the library file (`.emp`) next to the board file, if there is one.
fn sibling_library(path: &str) -> Option<String> {
    let emp = Path::new(path).with_extension("emp");
    std::fs::read_to_string(emp).ok()
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_idf(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_idf" => Some(self.idf_export(a)),
            "idf_read" => Some(idf_read(a)),
            "idf_apply" => Some(self.idf_apply(a)),
            _ => None,
        }
    }

    fn idf_export(&mut self, a: &Value) -> Result<Value, String> {
        let folder = arg_text(a, "folder").ok_or("'folder' is required (where to write the files)")?;
        let units = match arg_text(a, "units").unwrap_or("MM").to_ascii_uppercase().as_str() {
            "MM" => IdfUnits::Mm,
            "THOU" => IdfUnits::Thou,
            other => return Err(format!("units must be MM or THOU, not '{other}'")),
        };
        let id = self.mcp_find_doc(a, Some(2))?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(pcb) = &d.kind else {
            return Err("Not a PCB".into());
        };
        let stem = d.name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&d.name);
        let files = write::write(pcb, stem, units)?;
        std::fs::create_dir_all(folder).map_err(|e| format!("Could not create {folder}: {e}"))?;
        let mut out = vec![];
        for f in &files {
            let path = Path::new(folder).join(&f.name);
            std::fs::write(&path, &f.bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
            out.push(json!({"file": path.display().to_string(), "bytes": f.bytes.len()}));
        }
        Ok(json!({
            "document": d.name,
            "units": units.keyword(),
            "files": out,
            "holes": write::drilled_holes(pcb).len(),
            "placements": pcb.footprints.len(),
        }))
    }

    fn idf_apply(&mut self, a: &Value) -> Result<Value, String> {
        let path = arg_text(a, "path").ok_or("'path' is required (the IDF board file)")?;
        let what = What::parse(arg_text(a, "what").unwrap_or("both"))?;
        let dry = a.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
        let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read {path}: {e}"))?;
        let imported = read::read_board(&text)?;
        let board = imported.value;
        let id = self.mcp_find_doc(a, Some(2))?;
        let plan = {
            let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
            let DocKind::Pcb(pcb) = &d.kind else {
                return Err("Not a PCB".into());
            };
            read::plan(pcb, &board, what)?
        };
        let moved = if dry {
            0
        } else {
            let v = self.mcp_edit_pcb(id, |pcb| read::apply(pcb, &plan).map(|n| json!(n)))?;
            v.as_u64().unwrap_or(0) as usize
        };
        let mut warnings = imported.warnings;
        warnings.extend(plan.report.iter().filter(|r| r.contains("not changed")).cloned());
        Ok(json!({
            "path": path,
            "what": format!("{what:?}").to_lowercase(),
            "dry_run": dry,
            "applied": !dry,
            "outline_changed": plan.outline.is_some() && !dry,
            "footprints_moved": moved,
            "report": plan.report,
            "warnings": warnings,
        }))
    }
}

/// Summary of a board file and its library file.
fn idf_read(a: &Value) -> Result<Value, String> {
    let path = arg_text(a, "path").ok_or("'path' is required (the IDF board file)")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read {path}: {e}"))?;
    let imported = read::read_board(&text)?;
    let b = imported.value;
    let mut warnings = imported.warnings;

    // Package heights from the library file next to it, when there is one.
    let mut heights: Vec<(String, read::Package)> = vec![];
    if let Some(lib_text) = sibling_library(path) {
        let lib = read::read_library(&lib_text)?;
        warnings.extend(lib.warnings);
        heights = lib.value.into_iter().map(|p| (p.name.clone(), p)).collect();
    }
    let height_of = |pkg: &str| heights.iter().find(|(n, _)| n == pkg).map(|(_, p)| p.height.mm64());

    let mut by_kind = std::collections::BTreeMap::<String, usize>::new();
    for h in &b.holes {
        *by_kind.entry(h.kind.clone()).or_default() += 1;
    }
    let placements: Vec<Value> = b
        .placements
        .iter()
        .map(|p| {
            json!({
                "refdes": p.refdes,
                "package": p.package,
                "x_mm": p.pos[0].mm64(),
                "y_mm": p.pos[1].mm64(),
                "rot_deg": p.rot_deg,
                "side": if p.bottom { "BOTTOM" } else { "TOP" },
                "height_mm": height_of(&p.package),
            })
        })
        .collect();
    let outline_corners = b.outline.first().map(|l| l.points.len()).unwrap_or(0);
    Ok(json!({
        "path": path,
        "name": b.name,
        "units": b.units.keyword(),
        "outline": {
            "loops": b.outline.len(),
            "corners": outline_corners,
            "arcs": b.outline.first().map(|l| l.points.iter().filter(|p| p.angle != 0.0).count()).unwrap_or(0),
            "thickness_mm": b.thickness.map(|t| t.mm64()),
        },
        "holes": {"total": b.holes.len(), "by_kind": by_kind},
        "placements": placements,
        "keepouts": {"route": b.route_keepouts.len(), "place": b.place_keepouts.len()},
        "library_packages": heights.len(),
        "warnings": warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idf_tools_have_the_three_schemas() {
        let t = tools();
        let names: Vec<&str> = t.iter().filter_map(|v| v["name"].as_str()).collect();
        assert_eq!(names, ["export_idf", "idf_read", "idf_apply"]);
        assert_eq!(t[0]["inputSchema"]["required"], json!(["folder"]));
        assert_eq!(t[2]["inputSchema"]["required"], json!(["path"]));
    }
}
