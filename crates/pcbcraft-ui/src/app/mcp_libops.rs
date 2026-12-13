//! MCP tools for library operations: Make Library, Update From Libraries, Footprint Manager
//! and change footprint. Tool logic lives in `library_ops.rs`.

use super::*;
use crate::library_ops;
use serde_json::{json, Value};

type R = Result<Value, String>;

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    let document = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "make_library",
            "Make a library from a project: its schematic symbols, PCB footprints and components (placed parts, with their linked footprints) are added to the local component library and saved. Existing entries with the same name are skipped unless replace is true.",
            json!({"project": project, "replace": {"type": "boolean", "description": "Replace library entries with the same name (default false)"}}),
            &[],
        ),
        t(
            "update_from_library",
            "Update From Libraries: replace the symbol and footprint definitions embedded in the project's schematics and boards with the library's versions, where they differ. Each changed document can be undone.",
            json!({"project": project}),
            &[],
        ),
        t(
            "footprint_report",
            "Footprint Manager report for a PCB: each placed footprint with its designator, footprint definition name, library component, and whether that definition exists in the library or built-ins.",
            json!({"document": document}),
            &[],
        ),
        t(
            "change_footprint",
            "Change the footprint of one placed component on a PCB. The definition comes from the library or the built-ins. Position, rotation and side stay; net assignments stay for pads whose number exists in the new footprint.",
            json!({
                "document": document,
                "designator": {"type": "string", "description": "Designator of the placed footprint, e.g. R1"},
                "footprint": {"type": "string", "description": "Footprint name from the library or built-ins, e.g. CAP-0603"}
            }),
            &["designator", "footprint"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_libops(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "make_library" => self.libops_make_library(a),
            "update_from_library" => self.libops_update_from_library(a),
            "footprint_report" => self.libops_footprint_report(a),
            "change_footprint" => self.libops_change_footprint(a),
            _ => return None,
        })
    }

    fn libops_make_library(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let replace = a.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let project = &self.ws.projects[pi];
        let symbols = library_ops::symbols_of_project(project);
        let footprints = library_ops::footprints_of_project(project);
        let comps = library_ops::components_of_project(project);
        let found = (symbols.len(), footprints.len(), comps.len());
        let (added, replaced, skipped) = library_ops::merge_into_library(&mut self.lib, symbols, footprints, comps, replace);
        self.lib.save()?;
        Ok(json!({
            "project": project.name,
            "found": {"symbols": found.0, "footprints": found.1, "components": found.2},
            "added": added,
            "replaced": replaced,
            "skipped": skipped,
            "library": self.lib.file().display().to_string(),
        }))
    }

    fn libops_update_from_library(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        // Compute every change first (the library is borrowed while the documents are not), then apply
        // each one through the usual edit path so it goes into the undo history.
        let project = &self.ws.projects[pi];
        let plib = crate::project::lookup::project_library(project);
        let mut sheets = vec![];
        let mut boards = vec![];
        for doc in &project.docs {
            match &doc.kind {
                DocKind::Sheet(s) => {
                    let mut new = (**s).clone();
                    let names = library_ops::update_sheet_from_library_in(&mut new, &self.lib, plib);
                    if !names.is_empty() {
                        sheets.push((doc.id, doc.name.clone(), new, names));
                    }
                }
                DocKind::Pcb(p) => {
                    let mut new = (**p).clone();
                    let names = library_ops::update_pcb_from_library_in(&mut new, &self.lib, plib);
                    if !names.is_empty() {
                        boards.push((doc.id, doc.name.clone(), new, names));
                    }
                }
                _ => {}
            }
        }
        let mut updated = vec![];
        for (id, name, new, names) in sheets {
            self.mcp_edit_sheet(id, |s| {
                *s = new;
                Ok(Value::Null)
            })?;
            updated.push(json!({"document": name, "definitions": names}));
        }
        for (id, name, new, names) in boards {
            self.mcp_edit_pcb(id, |p| {
                *p = new;
                Ok(Value::Null)
            })?;
            updated.push(json!({"document": name, "definitions": names}));
        }
        Ok(json!({"project": self.ws.projects[pi].name, "documents_changed": updated.len(), "updated": updated}))
    }

    fn libops_footprint_report(&mut self, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        let Some(Document {
            name, kind: DocKind::Pcb(p), ..
        }) = find_doc(&self.ws, id)
        else {
            return Err("Not a PCB".into());
        };
        let rows: Vec<Value> = library_ops::footprint_report(p, &self.lib)
            .into_iter()
            .map(|(designator, footprint, component, known)| {
                json!({"designator": designator, "footprint": footprint, "component": component, "in_library": known})
            })
            .collect();
        Ok(json!({"document": name, "count": rows.len(), "footprints": rows}))
    }

    fn libops_change_footprint(&mut self, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        let designator = arg_str(a, "designator").ok_or("'designator' is required")?.to_string();
        let wanted = arg_str(a, "footprint").ok_or("'footprint' is required")?;
        let name = self.lib.footprint_from_name(wanted).ok_or_else(|| format!("Unknown footprint '{wanted}'"))?;
        let mut def = self.lib.footprint(&name).ok_or_else(|| format!("No footprint definition for {name}"))?;
        crate::library_models::anchor_lib_refs(&mut def, &self.lib.dir);
        self.mcp_edit_pcb(id, |p| {
            library_ops::change_footprint(p, &designator, def)?;
            Ok(json!({"designator": designator, "footprint": name}))
        })
    }
}
