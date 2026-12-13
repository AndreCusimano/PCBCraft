//! MCP tools for kicad3d: how footprint 3D model paths resolve, and which model or
//! body each footprint of a board is drawn with. Tool schemas are in `tools()`, handled in `call_kicad3d`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::mesh3d::build;
use crate::mesh3d::model_paths::{expand_vars, resolve, ModelContext};
use crate::project::assembly_ops::base_dir;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "resolve_model_path",
            "description": "Find the 3D model file a footprint model path names. Expands ${KICAD6..10_3DMODEL_DIR}, ${KISYS3DMOD}, ${KIPRJMOD} and the model variables of Preferences; relative paths are taken from the project folder, then the library folder; A .step/.stp reference is read as B-rep geometry (faces tessellated to meshes, colours and units applied); a .wrl reference falls back to its .step twin when that one is readable. Reports the file, or why it was not found.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Model path as written in a footprint, e.g. ${KICAD8_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl"}},
                "required": ["path"]
            }
        }),
        json!({
            "name": "collect_library_models",
            "description": "Collect 3D Models into Library: for each footprint of a library whose model file lies outside the library folder and exists, copy the file into <library>/3D Models/ (the same bytes are reused; other bytes under the same name get -2, -3, ...), rewrite the reference to ${LIB}/3D Models/<file>, and build the file's .pcbmesh sidecar in the background. Missing files are listed and their paths kept. Saves the library. A second run changes nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {"library": {"type": "string", "description": "Library name (default: the active library)"}}
            }
        }),
        json!({
            "name": "model_report",
            "description": "For each footprint of a PCB: the 3D model files drawn for it (resolved paths), whether it falls back to its procedural bodies, and the notes on model references that were not used (not found, STEP only, unreadable).",
            "inputSchema": {
                "type": "object",
                "properties": {"document": {"type": "string", "description": "PCB document name (default: the active or first PCB)"}}
            }
        }),
    ]
}

impl WorkbenchApp {
    /// How model paths resolve in this session: the project folder (the saved workspace file's folder,
    /// or the current folder), the library folder and the model variables of Preferences.
    pub(super) fn model_ctx(&self) -> ModelContext {
        self.model_ctx_of(self.active)
    }

    /// The model context of board `doc` in every 3D view (its view 3 and the assemblies that hold it): its
    /// project's folder, and the parts not mounted in that project's active variant left out. Both views
    /// use the same one, so they share the board's meshes (`mesh3d::board_cache`).
    pub(super) fn board_model_ctx(&self, doc: u64) -> ModelContext {
        let mut c = self.model_ctx_of(Some(doc));
        c.hidden = crate::project::lookup::project_of_doc(&self.ws, doc).map_or_else(Vec::new, |p| p.unmounted_3d_designators());
        c
    }

    /// `model_ctx` for the project of document `doc` (else the workspace file's folder).
    fn model_ctx_of(&self, doc: Option<u64>) -> ModelContext {
        // `${KIPRJMOD}` the project's folder (its Libs folder holds the project library's models), else
        // the folder of the workspace file.
        let project = doc.and_then(|id| self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id)));
        let project_dir = project
            .and_then(|pi| self.project_dir_on_disk(pi))
            .unwrap_or_else(|| base_dir(self.ws_path.as_deref()));
        ModelContext {
            project_dir: Some(project_dir),
            library_dir: self.active_library_folder(),
            vars: self.prefs.model_vars.clone(),
            hidden: vec![],
            nonblocking: false,
        }
    }

    /// The folder `${LIB}` means in this session: the open library's folder, else the library folder of the
    /// preferences. Also the fallback of the 3D model paths (`model_paths::set_active_library_dir`), set each frame.
    pub(super) fn active_library_folder(&self) -> Option<PathBuf> {
        if self.libs.persist {
            return Some(self.lib.dir.clone());
        }
        let lib = self.prefs.library_dir.trim();
        (!lib.is_empty()).then(|| PathBuf::from(lib))
    }

    /// The PCB a model tool works on: the named document, else the active PCB, else the first PCB.
    fn kicad3d_pcb(&self, a: &Value) -> Result<&Document, String> {
        let docs = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
        if let Some(q) = a.get("document").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            let d = docs().find(|d| d.name == q).ok_or(format!("No document named '{q}'"))?;
            return if is_pcb(d) { Ok(d) } else { Err(format!("{} is not a PCB", d.name)) };
        }
        self.active
            .and_then(|id| docs().find(|d| d.id == id))
            .filter(|d| is_pcb(d))
            .or_else(|| docs().find(|d| is_pcb(d)))
            .ok_or_else(|| "There is no PCB in the workspace yet".to_string())
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicad3d(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "resolve_model_path" => (|| {
                let path = a.get("path").and_then(Value::as_str).ok_or("'path' is required")?;
                let ctx = self.model_ctx();
                let expanded = expand_vars(path, &ctx);
                let mut out = json!({
                    "path": path,
                    "expanded": expanded.as_ref().ok(),
                });
                match resolve(path, &ctx) {
                    Ok(r) => {
                        out["resolved"] = json!(true);
                        out["file"] = json!(r.file.display().to_string());
                        out["note"] = json!(r.note);
                    }
                    Err(e) => {
                        out["resolved"] = json!(false);
                        out["reason"] = json!(expanded.err().unwrap_or(e));
                    }
                }
                Ok(out)
            })(),
            "model_report" => (|| {
                let d = self.kicad3d_pcb(a)?;
                let DocKind::Pcb(pcb) = &d.kind else {
                    unreachable!("kicad3d_pcb returns PCBs only")
                };
                let ctx = self.model_ctx();
                let mut rows = Vec::new();
                let mut with_model = 0usize;
                for fp in &pcb.footprints {
                    let Some(def) = pcb.def_of(fp) else { continue };
                    let (_, out) = build::footprint_models(def, &ctx);
                    if !out.body_fallback {
                        with_model += 1;
                    }
                    rows.push(json!({
                        "designator": fp.designator,
                        "footprint": def.name,
                        "models_declared": def.models.len(),
                        "model_used": out.used.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                        "body_fallback": out.body_fallback,
                        "bodies": def.bodies.len(),
                        "notes": out.notes,
                    }));
                }
                Ok(json!({
                    "document": d.name,
                    "project_dir": ctx.project_dir.as_ref().map(|p| p.display().to_string()),
                    "footprints": rows.len(),
                    "with_model": with_model,
                    "body_fallback": rows.len() - with_model,
                    "footprint_list": rows,
                }))
            })(),
            "collect_library_models" => (|| {
                let name = a.get("library").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                let (label, dir) = match name {
                    Some(n) if self.libs.names.iter().any(|x| x == n) => (n.to_string(), self.libs.dir_of(n)),
                    Some(n) => return Err(format!("No library named '{n}'")),
                    None => (self.lib.name(), self.lib.dir.clone()),
                };
                let r = self.collect_library_models(&dir)?;
                Ok(json!({
                    "library": label,
                    "copied": r.copied,
                    "already_there": r.reused,
                    "references_rewritten": r.rewritten,
                    "missing": r.missing,
                    "sidecars": "built in the background; progress in the General panel",
                }))
            })(),
            _ => return None,
        };
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique_and_have_schemas() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["resolve_model_path", "collect_library_models", "model_report"]);
        for t in tools() {
            assert_eq!(t["inputSchema"]["type"], "object");
        }
    }
}
