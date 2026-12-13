//! MCP tools for projlib: the project library document. Tool logic lives in
//! `project/projlib_ops.rs`; every change goes into the undo history of the library document.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::project::lookup;
use crate::project::projlib_ops::{self, LibKind};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn kind_arg(a: &Value) -> Result<LibKind, String> {
    let k = arg_str(a, "kind").ok_or("'kind' is required: component, symbol or footprint")?;
    LibKind::parse(k).ok_or_else(|| format!("Unknown kind '{k}': use component, symbol or footprint"))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    let kind = json!({"type": "string", "enum": ["component", "symbol", "footprint"], "description": "Kind of entry"});
    let name = json!({"type": "string", "description": "Name of the entry"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "make_project_library",
            "Make Project Library: creates the project's own component library document if it has none, then adds every symbol, footprint and component the project's schematics and boards use (with the symbols and footprints the components need, taken from the general library when the project lacks them). Entries already there are kept.",
            json!({"project": project}),
            &[],
        ),
        t(
            "get_project_library",
            "The project library: its components, symbols and footprints (names and descriptions). With kind and name, the full entry.",
            json!({"project": project, "kind": kind, "name": name}),
            &[],
        ),
        t(
            "copy_to_project_library",
            "Copies an entry of the general library into the project library (a component also brings its symbol and footprints). Refused when the project library already has one of that name.",
            json!({"project": project, "kind": kind, "name": name}),
            &["kind", "name"],
        ),
        t(
            "copy_to_general_library",
            "Save to general library: copies an entry of the project library (a component also brings its symbol and footprints) into the general library file, replacing an entry of the same name.",
            json!({"project": project, "kind": kind, "name": name}),
            &["kind", "name"],
        ),
        t(
            "remove_from_project_library",
            "Removes one entry from the project library. Schematics and boards keep their own copies of the definitions they use.",
            json!({"project": project, "kind": kind, "name": name}),
            &["kind", "name"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_projlib(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "make_project_library" => self.projlib_make(a),
            "get_project_library" => self.projlib_get(a),
            "copy_to_project_library" => self.projlib_copy_to_project(a),
            "copy_to_general_library" => self.projlib_copy_to_general(a),
            "remove_from_project_library" => self.projlib_remove(a),
            _ => return None,
        })
    }

    /// Id of the project library document of project `pi`, or an error saying to make one first.
    fn projlib_doc_id(&self, pi: usize) -> Result<u64, String> {
        lookup::project_library_doc(&self.ws.projects[pi])
            .ok_or_else(|| format!("{} has no project library; call make_project_library first", self.ws.projects[pi].name))
    }

    fn projlib_make(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let id = projlib_ops::ensure_doc(&mut self.ws, pi);
        let hist = self.projlib_hist.entry(id).or_default();
        let (_, c) = projlib_ops::make(&mut self.ws, pi, &self.lib, hist)?;
        self.localize_projlib_models(pi);
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "library_document": id,
            "added": {"components": c.components, "symbols": c.symbols, "footprints": c.footprints},
            "kept": c.kept,
        }))
    }

    fn projlib_get(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let id = self.projlib_doc_id(pi)?;
        let Some(plib) = lookup::project_library(&self.ws.projects[pi]) else {
            return Err("No project library".into());
        };
        if let (Some(_), Some(name)) = (arg_str(a, "kind"), arg_str(a, "name")) {
            let kind = kind_arg(a)?;
            let entry = match kind {
                LibKind::Component => plib.components.iter().find(|c| c.name.eq_ignore_ascii_case(name)).map(serde_json::to_value),
                LibKind::Symbol => plib.symbols.iter().find(|s| s.name == name).map(serde_json::to_value),
                LibKind::Footprint => plib.footprints.iter().find(|f| f.name == name).map(serde_json::to_value),
            };
            let entry = entry
                .ok_or_else(|| format!("The project library has no {} called {name}", kind.label()))?
                .map_err(|e| e.to_string())?;
            return Ok(json!({"project": self.ws.projects[pi].name, "kind": kind.label(), "entry": entry}));
        }
        let comps: Vec<Value> = plib
            .components
            .iter()
            .map(|c| json!({"name": c.name, "description": c.description, "symbol": c.symbol, "footprints": c.footprints}))
            .collect();
        let syms: Vec<Value> = plib
            .symbols
            .iter()
            .map(|s| json!({"name": s.name, "description": s.description, "pins": s.pins.len()}))
            .collect();
        let fps: Vec<Value> = plib
            .footprints
            .iter()
            .map(|f| json!({"name": f.name, "description": f.description, "pads": f.pads.len()}))
            .collect();
        Ok(json!({
            "project": self.ws.projects[pi].name,
            "library_document": id,
            "components": comps,
            "symbols": syms,
            "footprints": fps,
        }))
    }

    fn projlib_copy_to_project(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let kind = kind_arg(a)?;
        let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
        let id = projlib_ops::ensure_doc(&mut self.ws, pi);
        let hist = self.projlib_hist.entry(id).or_default();
        projlib_ops::copy_to_project(&mut self.ws, pi, &self.lib, hist, kind, &name)?;
        self.localize_projlib_models(pi);
        Ok(json!({"copied": name, "kind": kind.label(), "from": "general library", "to": "project library"}))
    }

    fn projlib_copy_to_general(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let kind = kind_arg(a)?;
        let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
        self.projlib_doc_id(pi)?;
        projlib_ops::copy_to_general(&self.ws, pi, &mut self.lib, kind, &name)?;
        Ok(json!({"copied": name, "kind": kind.label(), "from": "project library", "to": "general library", "library": self.lib.file().display().to_string()}))
    }

    fn projlib_remove(&mut self, a: &Value) -> R {
        let pi = self.mcp_find_project(a)?;
        let kind = kind_arg(a)?;
        let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
        let id = self.projlib_doc_id(pi)?;
        let hist = self.projlib_hist.entry(id).or_default();
        projlib_ops::remove(&mut self.ws, pi, hist, kind, &name)?;
        Ok(json!({"removed": name, "kind": kind.label()}))
    }
}
