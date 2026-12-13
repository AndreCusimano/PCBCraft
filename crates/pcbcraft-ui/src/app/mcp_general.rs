//! MCP tools for the General libraries: list, delete and rename the items of a category of
//! the library of this computer. Add tool schemas to `tools()` and handle them in `call_general`.
#![allow(clippy::match_single_binding)]

use super::view_general::{self, GenCat};
use super::*;
use crate::project::library_store::{self as store};
use serde_json::{json, Value};

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The category named by `a["kind"]`: templates, stackups, rules, outputs or components (variants are
/// per project, not in General).
fn kind_arg(a: &Value) -> Result<GenCat, String> {
    let q = text_arg(a, "kind").ok_or_else(|| "'kind' is required: templates, stackups, rules, outputs or components".to_string())?;
    GenCat::from_key(q).ok_or_else(|| format!("No General category '{q}': use templates, stackups, rules, outputs or components"))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let kind = "General category: templates (title blocks), stackups, rules, outputs or components";
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "general_list",
            "List the items of a General library category (the library of this computer, shared by every project): name, description and whether the item is built in. Components are the library components.",
            json!({"kind": {"type": "string", "description": kind}}),
            &["kind"],
        ),
        tool(
            "general_delete",
            "Delete an item of a General library category. Built-in items of the program can't be deleted; components can.",
            json!({"kind": {"type": "string", "description": kind}, "name": {"type": "string", "description": "Item name"}}),
            &["kind", "name"],
        ),
        tool(
            "general_rename",
            "Rename a user item of a General library category. The new name must not be used by another item.",
            json!({
                "kind": {"type": "string", "description": kind},
                "name": {"type": "string", "description": "Current item name"},
                "new_name": {"type": "string", "description": "New item name"}
            }),
            &["kind", "name", "new_name"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_general(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "general_list" => self.mcp_general_list(a),
            "general_delete" => self.mcp_general_delete(a),
            "general_rename" => self.mcp_general_rename(a),
            _ => return None,
        })
    }

    fn mcp_general_list(&mut self, a: &Value) -> Result<Value, String> {
        let cat = kind_arg(a)?;
        let list: Vec<Value> = view_general::rows(&self.lib.dir, &self.lib.items, cat)
            .into_iter()
            .map(|r| json!({"name": r.name, "description": r.description, "builtin": r.embedded}))
            .collect();
        let file = match cat.store() {
            Some(kind) => store::path(&self.lib.dir, kind),
            None => self.lib.file(),
        };
        Ok(json!({"kind": cat.key(), "file": file.display().to_string(), "items": list}))
    }

    fn mcp_general_delete(&mut self, a: &Value) -> Result<Value, String> {
        let cat = kind_arg(a)?;
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        match cat.store() {
            Some(kind) => store::remove_item(&self.lib.dir, kind, name)?,
            None => {
                let i = self.lib.find(name).ok_or_else(|| format!("No component called '{name}'"))?;
                self.lib.remove(i)?;
            }
        }
        Ok(json!({"deleted": name, "kind": cat.key()}))
    }

    fn mcp_general_rename(&mut self, a: &Value) -> Result<Value, String> {
        let cat = kind_arg(a)?;
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let new_name = text_arg(a, "new_name").ok_or("'new_name' is required")?;
        match cat.store() {
            Some(kind) => store::rename_item(&self.lib.dir, kind, name, new_name)?,
            None => {
                let i = self.lib.find(name).ok_or_else(|| format!("No component called '{name}'"))?;
                view_general::rename_component(&mut self.lib, i, new_name)?;
            }
        }
        Ok(json!({"renamed": name, "to": new_name, "kind": cat.key()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique_and_schemas_name_their_arguments() {
        let t = tools();
        let names: Vec<&str> = t.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["general_list", "general_delete", "general_rename"]);
        assert_eq!(t[2]["inputSchema"]["required"], json!(["kind", "name", "new_name"]));
    }

    /// General has no variants category (the variants are a project's own document): the tool refuses
    /// it, and the title block category is "templates".
    #[test]
    fn general_has_no_variants_category() {
        assert!(kind_arg(&json!({"kind": "variants"})).is_err());
        assert!(matches!(kind_arg(&json!({"kind": "templates"})), Ok(GenCat::Templates)));
        assert!(kind_arg(&json!({"kind": "Components"})).is_ok());
    }
}
