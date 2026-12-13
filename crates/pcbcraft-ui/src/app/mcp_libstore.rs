//! MCP tools for libstore: the general library of reusable documents (stack-ups,
//! rule sets, output jobs, drawing and assembly templates). Add tool schemas to `tools()` and handle
//! them in `call_libstore`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::project::library_store::{self as store, StoreKind};
use crate::project::store_ops;
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The kind named by `a["kind"]` ("stackups", "rules", "outputs", "drawings", "assemblies").
fn kind_arg(a: &Value) -> Result<StoreKind, String> {
    let q = text_arg(a, "kind").ok_or_else(|| "'kind' is required: stackups, rules, outputs, drawings or assemblies".to_string())?;
    StoreKind::from_key(q).ok_or_else(|| format!("No library kind '{q}': use stackups, rules, outputs, drawings or assemblies"))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let kind = "Library kind: stackups, rules, outputs, drawings or assemblies";
    let doc = "Document name or id; defaults to the open document";
    let project = "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project";
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "library_items",
            "List the items of a general library kind (built-in items first), with descriptions and any entries of the library file that were skipped.",
            json!({"kind": prop(kind)}),
            &["kind"],
        ),
        tool(
            "save_doc_to_library",
            "Save a stack-up, rule set, output job, drawing or assembly document into the general library as an item (a user item of the same name is replaced; built-in names are refused). The document then remembers the item as its origin.",
            json!({"doc": prop(doc), "name": prop("Item name in the library"), "description": prop("One-line description of the item"), "folder": prop("Sub-folder of the item, e.g. FR4/4L/1.6mm; empty = the flat file")}),
            &["name"],
        ),
        tool(
            "doc_from_library",
            "Add a document to a project from a general library item; it is named after the item and remembers the item as its origin.",
            json!({"project": prop(project), "kind": prop(kind), "name": prop("Item name in the library")}),
            &["kind", "name"],
        ),
        tool(
            "update_doc_from_library",
            "Replace the content of a document with its library item (its name stays). Fails when the document has no origin or the item is gone.",
            json!({"doc": prop(doc)}),
            &[],
        ),
        tool(
            "library_stale_docs",
            "List the documents of a project whose content differs from their library item, or whose item is gone from the library.",
            json!({"project": prop(project)}),
            &[],
        ),
        tool(
            "remove_library_item",
            "Remove a user item from a general library kind. Built-in items can't be removed.",
            json!({"kind": prop(kind), "name": prop("Item name in the library")}),
            &["kind", "name"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_libstore(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "library_items" => self.mcp_library_items(a),
            "save_doc_to_library" => self.mcp_save_doc_to_library(a),
            "doc_from_library" => self.mcp_doc_from_library(a),
            "update_doc_from_library" => self.mcp_update_doc_from_library(a),
            "library_stale_docs" => self.mcp_library_stale_docs(a),
            "remove_library_item" => self.mcp_remove_library_item(a),
            _ => return None,
        })
    }

    /// The document named by `a["doc"]` (a name or an id as text or number), else the open one.
    fn libstore_doc(&self, a: &Value) -> Result<u64, String> {
        let doc = a.get("doc").filter(|v| !v.is_null());
        if let Some(v) = doc {
            let all = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
            if let Some(id) = v.as_u64() {
                return find_doc(&self.ws, id).map(|d| d.id).ok_or_else(|| format!("No document with id {id}"));
            }
            let q = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "'doc' must be a name or an id".to_string())?;
            return all()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .map(|d| d.id)
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."));
        }
        match self.active.filter(|id| find_doc(&self.ws, *id).is_some()) {
            Some(id) => Ok(id),
            None => Err("'doc' is required when no document is open".into()),
        }
    }

    /// The project named by `a["project"]`, else the one of the open document, else the last one.
    fn libstore_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = text_arg(a, "project") {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || p.name.trim_end_matches(".PrjPcb").eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }

    fn mcp_library_items(&mut self, a: &Value) -> Result<Value, String> {
        let kind = kind_arg(a)?;
        let (items, messages) = store::load(&self.lib.dir, kind);
        let list: Vec<Value> = items
            .iter()
            .map(|i| json!({"name": i.name, "description": i.description, "folder": i.folder, "builtin": store::is_builtin(kind, &i.name)}))
            .collect();
        Ok(json!({"kind": kind.key(), "file": store::path(&self.lib.dir, kind).display().to_string(), "items": list, "messages": messages}))
    }

    fn mcp_save_doc_to_library(&mut self, a: &Value) -> Result<Value, String> {
        let doc = self.libstore_doc(a)?;
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let description = a.get("description").and_then(Value::as_str).unwrap_or("");
        let folder = a.get("folder").and_then(Value::as_str).unwrap_or("");
        let dir = self.lib.dir.clone();
        store_ops::save_doc_to_library_in(&mut self.ws, doc, &dir, name, description, folder)?;
        self.state(doc).modified = true;
        let origin = store_ops::project_index_of(&self.ws, doc).and_then(|pi| store_ops::origin_of(&self.ws.projects[pi], doc).cloned());
        Ok(json!({"doc": doc, "library": origin.as_ref().map(|o| o.library.clone()), "item": origin.map(|o| o.item)}))
    }

    fn mcp_doc_from_library(&mut self, a: &Value) -> Result<Value, String> {
        let kind = kind_arg(a)?;
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let pi = self.libstore_project(a)?;
        let dir = self.lib.dir.clone();
        let id = store_ops::create_from_item(&mut self.ws, pi, &dir, kind, name)?;
        self.state(id).modified = true;
        let doc_name = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(json!({"doc": id, "name": doc_name, "project": self.ws.projects[pi].name, "kind": kind.key()}))
    }

    fn mcp_update_doc_from_library(&mut self, a: &Value) -> Result<Value, String> {
        let doc = self.libstore_doc(a)?;
        let dir = self.lib.dir.clone();
        store_ops::update_from_library(&mut self.ws, doc, &dir)?;
        self.state(doc).modified = true;
        Ok(json!({"doc": doc, "updated": true}))
    }

    fn mcp_library_stale_docs(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.libstore_project(a)?;
        let diffs = store_ops::docs_differing(&self.ws, pi, &self.lib.dir);
        let list: Vec<Value> = diffs
            .iter()
            .map(|d| {
                let name = self.ws.projects[pi]
                    .docs
                    .iter()
                    .find(|x| x.id == d.doc)
                    .map(|x| x.name.clone())
                    .unwrap_or_default();
                json!({"doc": d.doc, "name": name, "library": d.origin.library, "item": d.origin.item, "missing": d.missing})
            })
            .collect();
        Ok(json!({"project": self.ws.projects[pi].name, "docs": list}))
    }

    fn mcp_remove_library_item(&mut self, a: &Value) -> Result<Value, String> {
        let kind = kind_arg(a)?;
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        store::remove_item(&self.lib.dir, kind, name)?;
        Ok(json!({"removed": name, "kind": kind.key()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Calls a tool of this area and returns its result (panics when the name is not ours).
    fn call(app: &mut WorkbenchApp, tool: &str, a: Value) -> Result<Value, String> {
        app.call_libstore(tool, &a).expect("a libstore tool")
    }

    #[test]
    fn library_tools_round_trip_in_a_temp_folder() {
        let mut app = WorkbenchApp::new_headless_demo();
        let dir = std::env::temp_dir().join(format!("pcbcraft-mcp-libstore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        app.lib.dir = dir.clone();

        let items = call(&mut app, "library_items", json!({"kind": "rules"})).unwrap();
        assert_eq!(items["items"].as_array().unwrap().len(), 3);
        assert!(call(&mut app, "library_items", json!({"kind": "bogus"})).is_err());

        let made = call(&mut app, "doc_from_library", json!({"project": "DemoBoard", "kind": "rules", "name": "HDI"})).unwrap();
        let doc = made["doc"].as_u64().unwrap();
        assert_eq!(made["name"], "HDI");
        assert!(call(&mut app, "update_doc_from_library", json!({"doc": doc})).is_ok());
        assert_eq!(
            call(&mut app, "library_stale_docs", json!({"project": "DemoBoard"})).unwrap()["docs"]
                .as_array()
                .unwrap()
                .len(),
            0
        );

        let saved = call(&mut app, "save_doc_to_library", json!({"doc": doc, "name": "Mine", "description": "copy"})).unwrap();
        assert_eq!(saved["item"], "Mine");
        assert_eq!(
            call(&mut app, "library_items", json!({"kind": "rules"})).unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        assert!(
            call(&mut app, "save_doc_to_library", json!({"doc": doc, "name": "Default"})).is_err(),
            "built-in name refused"
        );

        call(&mut app, "remove_library_item", json!({"kind": "rules", "name": "Mine"})).unwrap();
        assert!(
            call(&mut app, "remove_library_item", json!({"kind": "rules", "name": "HDI"})).is_err(),
            "built-in refused"
        );
        assert!(app.call_libstore("no_such_tool", &json!({})).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
