//! MCP tools for the output job documents: create one (from the legacy job or empty), read it, edit
//! its items (one undo step per call) and run it. The legacy job (`Project::output_job`) is read by the
//! older `get_output_job` / `run_outputs` tools in `mcp_job.rs`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::{OutputItem, OutputJob};
use crate::output::job;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the active project"});
    let document = json!({"type": "string", "description": "Output job document name (e.g. DemoBoard.OutJob) or id. Defaults to the project's first output job document; without one, the legacy job"});
    vec![
        json!({
            "name": "create_outjob_doc",
            "description": "Create an output job document in a project and open it. from: \"legacy\" (default) copies the project's legacy output job (the default job when that is empty) into \"<project>.OutJob\"; \"empty\" makes an empty job. The legacy job itself is not changed or migrated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "from": {"type": "string", "enum": ["legacy", "empty"], "description": "Where the items come from (default legacy)"},
                    "name": {"type": "string", "description": "Document name (default <project>.OutJob for legacy, Outputs.OutJob for empty); made unique"}
                }
            }
        }),
        json!({
            "name": "get_outjob",
            "description": "The items of an output job document as JSON: name, enabled, kind, folder and variant of each. Without a document, the legacy job of the project is returned (\"legacy\": true).",
            "inputSchema": {"type": "object", "properties": {"project": project.clone(), "document": document.clone()}}
        }),
        json!({
            "name": "set_outjob_item",
            "description": "Edit the items of an output job document; one call is one undo step. op \"add\": item (full object) and optional index (default: at the end). op \"update\": index and item (only the fields to change). op \"remove\": index. Indices start at 0. Item: {name, enabled, kind, folder, variant}; variant \"\" = no variation. kind: \"Gerber\", \"Drill\", \"PickAndPlace\", \"Bom\", \"SchematicPdf\", \"Step\", or {\"Netlist\": {\"format\": \"pcbcraft|csv|spice\"}}, {\"BoardPdf\": {\"layers\": [\"Top Layer\"]}}, {\"Svg\": {\"what\": \"DemoBoard.SchDoc\"}}, {\"Drawing\": {\"doc\": <document id>}}.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project.clone(),
                    "document": document.clone(),
                    "op": {"type": "string", "enum": ["add", "update", "remove"]},
                    "index": {"type": "integer", "minimum": 0},
                    "item": {"type": "object"}
                },
                "required": ["op"]
            }
        }),
        json!({
            "name": "run_outjob",
            "description": "Run an output job document and write its files under a folder (default: the project's output folder), in the item folders. Disabled items are skipped. Without a document, the legacy job runs. Returns the files written and one message per item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project,
                    "document": document,
                    "folder": {"type": "string", "description": "Output folder, e.g. /Users/me/Desktop/out (created if missing)"}
                }
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_outjob(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "create_outjob_doc" => self.mcp_create_outjob_doc(a),
            "get_outjob" => self.mcp_get_outjob(a),
            "set_outjob_item" => self.mcp_set_outjob_item(a),
            "run_outjob" => self.mcp_run_outjob(a),
            _ => return None,
        })
    }

    /// The project index and the output job document the arguments name (None = no document: the legacy job).
    fn mcp_outjob_target(&self, a: &Value) -> Result<(usize, Option<u64>), String> {
        let pi = self.mcp_find_project(a)?;
        let project = &self.ws.projects[pi];
        let Some(q) = a.get("document").and_then(Value::as_str) else {
            let first = project.docs.iter().find(|d| matches!(d.kind, DocKind::OutJob(_))).map(|d| d.id);
            return Ok((pi, first));
        };
        let d = project
            .docs
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q || d.name.strip_suffix(".OutJob").is_some_and(|s| s.eq_ignore_ascii_case(q)))
            .ok_or_else(|| format!("No document called '{q}' in {}", project.name))?;
        if !matches!(d.kind, DocKind::OutJob(_)) {
            return Err(format!("{} is not an output job document", d.name));
        }
        Ok((pi, Some(d.id)))
    }

    fn mcp_create_outjob_doc(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let project = &self.ws.projects[pi];
        let from = a.get("from").and_then(Value::as_str).unwrap_or("legacy");
        let (job, base) = match from {
            "legacy" => (job::legacy_job(project), job::legacy_doc_name(project)),
            "empty" => (
                OutputJob {
                    name: "Outputs".into(),
                    items: vec![],
                    zip_sections: vec![],
                },
                "Outputs.OutJob".to_string(),
            ),
            other => return Err(format!("Unknown source '{other}' (legacy or empty; library items come later)")),
        };
        let name = a
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.trim().is_empty())
            .map(str::to_string)
            .unwrap_or(base);
        let items = job.items.len();
        let pname = project.name.clone();
        let id = self.add_outjob_doc(pi, &name, job);
        let created = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(json!({"created": created, "id": id, "project": pname, "items": items}))
    }

    fn mcp_get_outjob(&mut self, a: &Value) -> Result<Value, String> {
        let (pi, doc) = self.mcp_outjob_target(a)?;
        let project = &self.ws.projects[pi];
        let job = job::job_to_run(project, doc)?;
        let doc_name = doc.and_then(|id| project.docs.iter().find(|d| d.id == id)).map(|d| d.name.clone());
        Ok(json!({
            "project": project.name,
            "document": doc_name,
            "id": doc,
            "legacy": doc.is_none(),
            "default": doc.is_none() && project.output_job.items.is_empty(),
            "job": serde_json::to_value(&job).map_err(|e| e.to_string())?,
        }))
    }

    fn mcp_set_outjob_item(&mut self, a: &Value) -> Result<Value, String> {
        let (pi, doc) = self.mcp_outjob_target(a)?;
        let id = doc.ok_or("The project has no output job document; create one with create_outjob_doc")?;
        let op = a.get("op").and_then(Value::as_str).ok_or("'op' is required (add, update or remove)")?;
        let index = a.get("index").and_then(Value::as_u64).map(|i| i as usize);
        let item_arg = a.get("item");
        let count = self.outjob_edit(id, |job| {
            let n = job.items.len();
            match op {
                "add" => {
                    let item: OutputItem =
                        serde_json::from_value(item_arg.cloned().ok_or("'item' is required for add")?).map_err(|e| format!("Bad item: {e}"))?;
                    let at = index.unwrap_or(n);
                    if at > n {
                        return Err(format!("index {at} is past the end ({n} items)"));
                    }
                    job.items.insert(at, item);
                }
                "update" => {
                    let i = index.filter(|&i| i < n).ok_or_else(|| format!("'index' must be below {n}"))?;
                    let patch = item_arg
                        .and_then(Value::as_object)
                        .ok_or("'item' (an object with the fields to change) is required for update")?;
                    let mut merged = serde_json::to_value(&job.items[i]).map_err(|e| e.to_string())?;
                    if let Some(m) = merged.as_object_mut() {
                        for (k, v) in patch {
                            m.insert(k.clone(), v.clone());
                        }
                    }
                    job.items[i] = serde_json::from_value(merged).map_err(|e| format!("Bad item: {e}"))?;
                }
                "remove" => {
                    let i = index.filter(|&i| i < n).ok_or_else(|| format!("'index' must be below {n}"))?;
                    job.items.remove(i);
                }
                other => return Err(format!("Unknown op '{other}' (add, update or remove)")),
            }
            Ok(job.items.len())
        })?;
        let name = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(json!({"document": name, "op": op, "items": count}))
    }

    fn mcp_run_outjob(&mut self, a: &Value) -> Result<Value, String> {
        let (pi, doc) = self.mcp_outjob_target(a)?;
        let project = &self.ws.projects[pi];
        let job = job::job_to_run(project, doc)?;
        let pname = project.name.clone();
        let folder = a
            .get("folder")
            .and_then(Value::as_str)
            .filter(|f| !f.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.outjob_folder(pi));
        let r = self.run_outjob_in(pi, &job, folder);
        if let Some(id) = doc {
            self.outjob_report(id, pi, r.clone());
        }
        let rep = r?;
        Ok(json!({
            "project": pname,
            "folder": rep.folder.display().to_string(),
            "written": rep.written,
            "files": rep.files,
            "messages": rep.messages,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(app: &mut WorkbenchApp, tool: &str, args: Value) -> Result<Value, String> {
        app.call_outjob(tool, &args).expect("an outjob tool")
    }

    fn items_of(v: &Value) -> usize {
        v["job"]["items"].as_array().map(|a| a.len()).unwrap_or(0)
    }

    fn pi_of(app: &WorkbenchApp, name: &str) -> usize {
        app.ws.projects.iter().position(|p| p.name == name).expect("demo project")
    }

    #[test]
    fn create_get_edit_undo_and_run_an_outjob_document() {
        let mut app = WorkbenchApp::new_headless_demo();
        let project = "DemoBoard.PrjPcb";
        let before = call(&mut app, "get_outjob", json!({"project": project})).unwrap();
        assert_eq!(before["legacy"], json!(true));
        assert_eq!(items_of(&before), 7, "the legacy job is the default job when it is empty");

        let made = call(&mut app, "create_outjob_doc", json!({"project": project})).unwrap();
        assert_eq!(made["created"], json!("DemoBoard.OutJob"));
        let again = call(&mut app, "create_outjob_doc", json!({"project": project, "from": "empty"})).unwrap();
        assert_eq!(again["created"], json!("Outputs.OutJob"));

        let got = call(&mut app, "get_outjob", json!({"project": project, "document": "DemoBoard.OutJob"})).unwrap();
        assert_eq!(got["legacy"], json!(false));
        assert_eq!(items_of(&got), 7);

        // Add a drawing item to the empty document, update an item, remove the first one.
        let added = call(
            &mut app,
            "set_outjob_item",
            json!({"project": project, "document": "Outputs.OutJob", "op": "add",
                   "item": {"name": "Sheet", "enabled": true, "kind": {"Drawing": {"doc": 9}}, "folder": "Docs", "variant": ""}}),
        );
        assert!(added.is_ok(), "{added:?}");
        let got = call(&mut app, "get_outjob", json!({"project": project, "document": "Outputs.OutJob"})).unwrap();
        assert_eq!(items_of(&got), 1);
        call(
            &mut app,
            "set_outjob_item",
            json!({"project": project, "document": "DemoBoard.OutJob", "op": "update", "index": 3, "item": {"enabled": false}}),
        )
        .unwrap();
        let got = call(&mut app, "get_outjob", json!({"project": project, "document": "DemoBoard.OutJob"})).unwrap();
        assert_eq!(got["job"]["items"][3]["enabled"], json!(false));
        call(
            &mut app,
            "set_outjob_item",
            json!({"project": project, "document": "DemoBoard.OutJob", "op": "remove", "index": 0}),
        )
        .unwrap();
        let got = call(&mut app, "get_outjob", json!({"project": project, "document": "DemoBoard.OutJob"})).unwrap();
        assert_eq!(items_of(&got), 6);
        assert!(call(
            &mut app,
            "set_outjob_item",
            json!({"project": project, "document": "DemoBoard.OutJob", "op": "remove", "index": 40})
        )
        .is_err());

        // Each call was one undo step: the update and the remove of DemoBoard.OutJob undo one at a time.
        let id = app.ws.projects[pi_of(&app, project)]
            .docs
            .iter()
            .find(|d| d.name == "DemoBoard.OutJob")
            .unwrap()
            .id;
        assert!(app.outjob_undo(id, false));
        assert_eq!(app.outjob_of(id).unwrap().items.len(), 7);
        assert!(app.outjob_undo(id, false));
        assert!(!app.outjob_undo(id, false), "no more steps");
        assert_eq!(app.outjob_of(id).unwrap().items.len(), 7);
        assert!(app.outjob_undo(id, true));
        assert!(app.outjob_undo(id, true));
        assert_eq!(app.outjob_of(id).unwrap().items.len(), 6);

        // Run into a temp folder: the document's enabled items are written; the legacy job runs too.
        let dir = std::env::temp_dir().join(format!("pcbcraft-e6-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let run = call(
            &mut app,
            "run_outjob",
            json!({"project": project, "document": "DemoBoard.OutJob", "folder": dir.display().to_string()}),
        )
        .unwrap();
        assert!(run["written"].as_u64().unwrap() > 3, "{run}");
        assert!(dir.join("Fabrication").join("Gerber").is_dir(), "outputs go into their section folder");
        let legacy = call(&mut app, "run_outjob", json!({"project": project, "folder": dir.display().to_string()})).unwrap();
        assert!(legacy["written"].as_u64().unwrap() > 3, "{legacy}");
        let _ = std::fs::remove_dir_all(&dir);

        assert!(call(&mut app, "create_outjob_doc", json!({"project": project, "from": "library"})).is_err());
        assert!(app.call_outjob("no_such_tool", &json!({})).is_none());
    }
}
