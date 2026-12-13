//! MCP tools for the Object Class Explorer: read the members of any class of any kind, and set
//! the members of a net or component class. The classes themselves (add, rename, remove) are in
//! `mcp_classes.rs`. Edits go through the board's undo history, like the other class tools.
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
use crate::model::classes::{ClassDraft, ObjectClassKind};
use crate::model::{DocKind, Document, Pcb};
use serde_json::{json, Value};

type R = Result<Value, String>;

/// Names of the tools of this area (kept in step with `tools()`).
const TOOL_NAMES: [&str; 2] = ["object_class_members", "set_object_class_members"];

/// The kinds, as the tools take them.
fn kind_keys() -> Vec<&'static str> {
    ObjectClassKind::ALL.iter().map(|k| k.key()).collect()
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let kind = json!({"type": "string", "enum": kind_keys(), "description": "Kind of class: net and component are stored; the others are not supported yet"});
    let names = json!({"type": "array", "items": {"type": "string"}});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "object_class_members",
            "List the members of a class of the Object Class Explorer: net names for net classes, designators for component classes. Built-in classes (in angle brackets, e.g. <All Nets>) list the members the board computes and cannot be edited.",
            json!({"document": doc, "kind": kind, "class": {"type": "string"}}),
            &["kind", "class"],
        ),
        t(
            "set_object_class_members",
            "Replace the members of a net or component class of the Object Class Explorer. A net listed joins the class; a net taken out of a class falls back to Default, and nets cannot leave Default on their own. Nets must exist; designators must be on the board.",
            json!({"document": doc, "kind": kind, "class": {"type": "string"}, "members": names}),
            &["kind", "class", "members"],
        ),
    ]
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn req_text(a: &Value, k: &str) -> Result<String, String> {
    text_arg(a, k).map(str::to_string).ok_or_else(|| format!("'{k}' (text) is required"))
}

/// The kind named by `kind`; an unknown name lists the valid ones.
fn kind_arg(a: &Value) -> Result<ObjectClassKind, String> {
    let k = req_text(a, "kind")?;
    ObjectClassKind::from_key(&k).ok_or_else(|| format!("Unknown kind '{k}'; use one of: {}", kind_keys().join(", ")))
}

/// A list of text (net names or designators); a missing list is an error here.
fn list_arg(a: &Value, k: &str) -> Result<Vec<String>, String> {
    let v = a.get(k).ok_or_else(|| format!("'{k}' (a list of text) is required"))?;
    v.as_array()
        .ok_or_else(|| format!("'{k}' (a list of text) is required"))?
        .iter()
        .map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("'{k}' must hold text only")))
        .collect()
}

impl WorkbenchApp {
    /// The PCB with this document id (read only).
    fn vclasses_pcb(&self, id: u64) -> Result<&Pcb, String> {
        match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => Ok(p),
            _ => Err("Not a PCB".into()),
        }
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_vclasses(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !TOOL_NAMES.contains(&tool) {
            return None;
        }
        Some(self.vclasses_call(tool, a))
    }

    fn vclasses_call(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "object_class_members" => {
                let kind = kind_arg(a)?;
                let class = req_text(a, "class")?;
                if !kind.supported() {
                    return Err(format!("{} are not supported yet", kind.label()));
                }
                let p = self.vclasses_pcb(id)?;
                let members = p
                    .object_class_members(kind, &class)
                    .ok_or_else(|| format!("No class called {class}, or its members are not known to the board"))?;
                Ok(json!({
                    "kind": kind.key(),
                    "class": class,
                    "editable": !ClassDraft::is_built_in(kind, &class),
                    "members": members,
                }))
            }
            "set_object_class_members" => {
                let kind = kind_arg(a)?;
                let class = req_text(a, "class")?;
                let members = list_arg(a, "members")?;
                if !kind.supported() {
                    return Err(format!("{} are not supported yet", kind.label()));
                }
                self.mcp_edit_pcb(id, move |p| {
                    let mut draft = ClassDraft::from_pcb(p);
                    draft.set_members(kind, &class, &members)?;
                    p.apply_class_draft(&draft)?;
                    let count = p.object_class_members(kind, &class).map_or(0, |m| m.len());
                    Ok(json!({"kind": kind.key(), "class": class, "members": count}))
                })
            }
            _ => Err(format!("Unknown object class tool '{tool}'")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_are_named_and_unique() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, TOOL_NAMES.map(str::to_string).to_vec());
        for n in TOOL_NAMES {
            let count = crate::app::ext_tools().iter().filter(|t| t["name"] == n).count();
            assert_eq!(count, 1, "tool {n} must be listed once across all areas");
        }
    }

    #[test]
    fn every_schema_has_an_object_input() {
        for t in tools() {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
    }

    #[test]
    fn kind_and_list_arguments_are_checked() {
        assert_eq!(kind_arg(&json!({"kind": "net"})).unwrap(), ObjectClassKind::Net);
        assert!(kind_arg(&json!({"kind": "wat"})).unwrap_err().contains("net, component"));
        assert!(kind_arg(&json!({})).is_err());
        assert_eq!(list_arg(&json!({"m": ["R1", "R2"]}), "m").unwrap(), vec!["R1".to_string(), "R2".to_string()]);
        assert!(list_arg(&json!({}), "m").is_err());
        assert!(list_arg(&json!({"m": [1]}), "m").is_err());
    }
}
