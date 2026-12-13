//! MCP tools of the KiCad import review (`interop::kicad::import_plan`): `kicad_import_analyze` reads a KiCad project
//! into a plan of choices, `kicad_import_apply` carries out a (possibly edited) plan and adds the project to the
//! workspace, like `kicad_import_project`. Add tool schemas to `tools()` and handle them in `call_kicadimport`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::kicad::import_plan::{self, ImportPlan, LibContext};
use crate::interop::Imported;
use crate::project::template::{check_project_name, project_names};
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "kicad_import_analyze",
            "description": "Read a KiCad project (.kicad_pro or its folder) and return the import plan without changing anything: the components (KiCad symbol + board footprint, with their designators and ranked PCBCraft library candidates, and the choice: UseLibrary, CreateNew or KeepInProject), the power symbols (including ones KiCad does not flag as power, marked detected), the page (paper, title block, sheet template choice) and the stack-up (with candidates). Edit the choices in the returned JSON and pass it to kicad_import_apply.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Path of the .kicad_pro file, or of the folder that holds it"}
            }, "required": ["path"]}
        }),
        json!({
            "name": "kicad_import_apply",
            "description": "Carry out an import plan (the JSON of kicad_import_analyze, possibly with edited choices): new components and power ports are written to the active library's folder (and the library is saved), the schematic sheets and the board are built with the chosen library symbols, footprints, templates and stack-up, and the project is added to the workspace. Returns the project, its documents, what was created or replaced, the parts whose pins moved, and the warnings.",
            "inputSchema": {"type": "object", "properties": {
                "plan": {"type": "object", "description": "The plan JSON as returned by kicad_import_analyze (choices may be edited)"},
                "name": {"type": "string", "description": "Name of the project to make (.PrjPcb is added; default: the plan's name). Must not be empty or the name of another project in the workspace"},
                "folder": {"type": "string", "description": "Folder the project is saved in (default \"\": the workspace folder)"}
            }, "required": ["plan"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadimport(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_import_analyze" => Some(self.mcp_kicad_import_analyze(a)),
            "kicad_import_apply" => Some(self.mcp_kicad_import_apply(a)),
            _ => None,
        }
    }

    /// The libraries of the import: the folder above the active library and the active library's name.
    fn kicad_import_libs(&self, persist: bool) -> LibContext {
        let root = self.lib.dir.parent().map(Path::to_path_buf).unwrap_or_else(|| self.libs.root.clone());
        LibContext {
            root,
            active: self.libs.active.clone(),
            persist,
        }
    }

    fn mcp_kicad_import_analyze(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'path' is required")?;
        let plan = import_plan::analyze(Path::new(path), &self.kicad_import_libs(false))?;
        serde_json::to_value(&plan).map_err(|e| e.to_string())
    }

    fn mcp_kicad_import_apply(&mut self, a: &Value) -> Result<Value, String> {
        let plan: ImportPlan = match a.get("plan").ok_or("'plan' is required (the JSON of kicad_import_analyze)")? {
            Value::String(s) => serde_json::from_str(s).map_err(|e| format!("plan: {e}"))?,
            v => serde_json::from_value(v.clone()).map_err(|e| format!("plan: {e}"))?,
        };
        // The destination: the name (default: the plan's) and folder, checked like the wizard's Destination.
        let existing = project_names(&self.ws);
        let full = check_project_name(&existing, a.get("name").and_then(Value::as_str).unwrap_or(&plan.name))?;
        let folder = a.get("folder").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let mut next = self.ws.next_id;
        let Imported {
            value: (mut project, report),
            warnings,
        } = import_plan::apply(&plan, &self.kicad_import_libs(true), &mut next)?;
        self.ws.next_id = next;
        project.name = full;
        project.folder = folder;
        let name = project.name.clone();
        let docs: Vec<(u64, String)> = project.docs.iter().map(|d| (d.id, d.name.clone())).collect();
        let root = project.docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.id);
        self.ws.projects.push(project);
        let pi = self.ws.projects.len() - 1;
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        for (id, _) in &docs {
            self.state(*id).modified = true;
        }
        self.expanded.insert(format!("p{pi}"));
        self.expanded.insert(format!("p{pi}/src"));
        self.tree_sel = Some(format!("p{pi}"));
        if let Some(id) = root {
            self.open_doc(id);
        }
        // The active library is read again, so the new components and power ports show.
        self.libs.refresh();
        let active = self.libs.active.clone();
        self.lib = self.libs.open_lib(&active);
        Ok(json!({
            "project": name,
            "documents": docs.into_iter().map(|(_, n)| n).collect::<Vec<_>>(),
            "report": serde_json::to_value(&report).map_err(|e| e.to_string())?,
            "warnings": warnings,
        }))
    }
}
