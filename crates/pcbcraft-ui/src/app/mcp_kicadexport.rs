//! MCP tools for kicadexport. Add tool schemas to `tools()` and handle them in `call_kicadexport`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::kicad::project as kproject;
use serde_json::{json, Value};
// ---- F9 imports: kicad_export_library ----
use crate::interop::kicad::write_lib::export_library;
use crate::model::{builtin_footprint, builtin_footprints, builtin_symbol, builtin_symbols, FootprintDef, SymbolDef};
// ---- end imports ----

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        // ---- F9 (write_lib): kicad_export_library ----
        json!({
            "name": "kicad_export_library",
            "description": "Write KiCad libraries: <name>.kicad_sym (symbols) and <name>.pretty/<footprint>.kicad_mod (footprints) into a folder, plus sym-lib-table.snippet and fp-lib-table.snippet to paste into KiCad's library tables. which = \"all\" (the local library and the built-ins) or \"used-in-project\" (only the symbols and footprints the active project's sheets and boards use). Returns the files and warnings for anything KiCad cannot take (3D bodies, pad stacks, unmapped layers).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "folder": {"type": "string", "description": "Folder to write into (created if missing)"},
                    "which": {"type": "string", "enum": ["all", "used-in-project"], "description": "Which definitions to export; default all"},
                    "name": {"type": "string", "description": "Library name (file names and table nickname); defaults to PCBCraft, or the project name for used-in-project"}
                },
                "required": ["folder"]
            }
        }),
        // ---- end F9 ----
        json!({
            "name": "kicad_export_project",
            "description": "Export a project as a KiCad project folder: <name>.kicad_pro (board rules, net classes, sheets), one .kicad_sch per sheet (child sheets linked by the sheet symbols), the board <name>.kicad_pcb, the project libraries <name>.kicad_sym and <name>.pretty/, and sym-lib-table / fp-lib-table pointing to them. Stack-up and rules documents are merged into the board and project settings; bill of materials, script, variant, output job, drawing and assembly documents are skipped. Returns the files written and the warnings.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"},
                "folder": {"type": "string", "description": "Folder to write into (created when missing)"}
            }, "required": ["folder"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadexport(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_export_project" => Some(self.mcp_kicad_export_project(a)),
            // ---- F9 ----
            "kicad_export_library" => Some(self.kicad_export_library(a)),
            // ---- end F9 ----
            _ => None,
        }
    }

    fn mcp_kicad_export_project(&mut self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'folder' is required")?;
        let pi = self.mcp_find_project(a)?;
        let out = kproject::export(&self.ws.projects[pi], std::path::Path::new(folder))?;
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "folder": folder,
            "files": out.value.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "warnings": out.warnings,
        }))
    }
}

// ---- F9 (write_lib): kicad_export_library ----
impl WorkbenchApp {
    /// Exports the chosen symbols and footprints as KiCad libraries (see `write_lib::export_library`).
    fn kicad_export_library(&self, a: &Value) -> Result<Value, String> {
        let folder = a
            .get("folder")
            .and_then(Value::as_str)
            .filter(|f| !f.trim().is_empty())
            .ok_or("'folder' is required")?;
        let which = a.get("which").and_then(Value::as_str).unwrap_or("all");
        let (symbols, footprints, default_name) = match which {
            "all" => {
                let mut syms: Vec<SymbolDef> = self.lib.symbols.clone();
                for s in builtin_symbols() {
                    if !syms.iter().any(|x| x.name == s.name) {
                        syms.push(s);
                    }
                }
                let mut fps: Vec<FootprintDef> = self.lib.footprints.clone();
                for f in builtin_footprints() {
                    if !fps.iter().any(|x| x.name == f.name) {
                        fps.push(f);
                    }
                }
                (syms, fps, "PCBCraft".to_string())
            }
            "used-in-project" => {
                let pi = self.active.and_then(|id| project_of(&self.ws, id)).unwrap_or(0);
                let project = self.ws.projects.get(pi).ok_or("There is no project in the workspace yet")?;
                let mut syms: Vec<SymbolDef> = vec![];
                let mut fps: Vec<FootprintDef> = vec![];
                for doc in &project.docs {
                    match &doc.kind {
                        DocKind::Sheet(sheet) => {
                            for part in &sheet.parts {
                                if syms.iter().any(|s| s.name == part.symbol) {
                                    continue;
                                }
                                let def = sheet
                                    .symbols
                                    .get(&part.symbol)
                                    .cloned()
                                    .or_else(|| self.lib.symbol(&part.symbol))
                                    .or_else(|| builtin_symbol(&part.symbol));
                                syms.extend(def);
                            }
                        }
                        DocKind::Pcb(pcb) => {
                            for f in &pcb.footprints {
                                if fps.iter().any(|d| d.name == f.footprint) {
                                    continue;
                                }
                                let def = pcb
                                    .fp_defs
                                    .get(&f.footprint)
                                    .cloned()
                                    .or_else(|| self.lib.footprint(&f.footprint))
                                    .or_else(|| builtin_footprint(&f.footprint));
                                fps.extend(def);
                            }
                        }
                        _ => {}
                    }
                }
                (syms, fps, project.name.trim_end_matches(".PrjPcb").to_string())
            }
            other => return Err(format!("'which' must be \"all\" or \"used-in-project\", not \"{other}\"")),
        };
        let name = a
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(&default_name)
            .to_string();
        let dir = std::path::absolute(folder).map_err(|e| format!("Cannot resolve {folder}: {e}"))?;
        let done = export_library(&dir, &name, &symbols, &footprints)?;
        let out = done.value;
        Ok(json!({
            "folder": dir.display().to_string(),
            "which": which,
            "library": name,
            "symbols": symbols.len(),
            "footprints": footprints.len(),
            "symbol_library": out.symbol_lib.display().to_string(),
            "footprint_folder": out.footprint_dir.display().to_string(),
            "footprint_files": out.footprint_files.len(),
            "sym_lib_table_snippet": out.sym_table_snippet,
            "fp_lib_table_snippet": out.fp_table_snippet,
            "warnings": done.warnings,
        }))
    }
}
// ---- end F9 ----
