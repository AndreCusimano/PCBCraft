//! MCP tools for the libraries of this computer: list the libraries of the library folder, create
//! one, export one to a zip file and import a zip file as a library. The operations live in `library_set.rs`.
//! Every library tool in `LIBRARY_ARG_TOOLS` also takes an optional `library` (a library name): the call then
//! works on that library instead of the active one (see `call_ext` in `mcp_ext.rs`).

use super::*;
use serde_json::{json, Value};
use std::path::Path;

type R = Result<Value, String>;

/// The tools that take an optional `library` argument (a library name; default: the active library).
pub(super) const LIBRARY_ARG_TOOLS: &[&str] = &[
    "general_list",
    "general_delete",
    "general_rename",
    "create_ic_symbol",
    "edit_symbol",
    "edit_footprint",
    "validate_library_item",
    "create_component",
    "library_items",
    "remove_library_item",
    "list_part_types",
    "save_part_type",
    "delete_part_type",
    "apply_part_type",
];

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Adds the optional `library` property to the schemas of `LIBRARY_ARG_TOOLS`.
pub(super) fn add_library_arg(tools: &mut [Value]) {
    for t in tools.iter_mut() {
        let name = t["name"].as_str().unwrap_or_default().to_string();
        if !LIBRARY_ARG_TOOLS.contains(&name.as_str()) {
            continue;
        }
        if let Some(props) = t["inputSchema"]["properties"].as_object_mut() {
            props.entry("library").or_insert_with(|| {
                json!({"type": "string", "description": "Library name (a library of the library folder, see list_libraries); defaults to the active library"})
            });
        }
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "list_libraries",
            "List the component libraries of the library folder: each library's name, whether it is the active one, its counts of components, symbols and footprints, and its folder. The project's own library is not listed here.",
            json!({}),
            &[],
        ),
        tool(
            "create_library",
            "Create an empty component library in the library folder. The name must be new and must not contain / \\ : * ? \" < > |.",
            json!({"name": {"type": "string", "description": "Name of the new library"}}),
            &["name"],
        ),
        tool(
            "export_library",
            "Write a library to a zip file (its component, symbol and footprint files), so it can be sent to someone else and imported there.",
            json!({
                "name": {"type": "string", "description": "Library name"},
                "path": {"type": "string", "description": "Path of the zip file to write (folders are created)"}
            }),
            &["name", "path"],
        ),
        tool(
            "import_library",
            "Import a library zip file (written by export_library) as a new library of the library folder. A name already in use is refused unless 'as_name' gives another one.",
            json!({
                "path": {"type": "string", "description": "Path of the zip file to read"},
                "as_name": {"type": "string", "description": "Name for the imported library (default: the name in the zip file)"}
            }),
            &["path"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_libraries(&mut self, tool: &str, a: &Value) -> Option<R> {
        Some(match tool {
            "list_libraries" => Ok(self.mcp_list_libraries()),
            "create_library" => self.mcp_create_library(a),
            "export_library" => self.mcp_export_library(a),
            "import_library" => self.mcp_import_library(a),
            _ => return None,
        })
    }

    fn mcp_list_libraries(&self) -> Value {
        let list: Vec<Value> = self
            .libs
            .names
            .iter()
            .map(|n| {
                let lib = if *n == self.lib.name() { None } else { Some(self.libs.open_lib(n)) };
                let lib = lib.as_ref().unwrap_or(&self.lib);
                json!({
                    "name": n,
                    "active": *n == self.libs.active,
                    "components": lib.items.len(),
                    "symbols": lib.symbols.len(),
                    "footprints": lib.footprints.len(),
                    "folder": self.libs.dir_of(n).display().to_string(),
                    "error": lib.last_error,
                })
            })
            .collect();
        json!({"folder": self.libs.root.display().to_string(), "active": self.libs.active, "libraries": list})
    }

    fn mcp_create_library(&mut self, a: &Value) -> R {
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let made = self.libs.create(name)?;
        Ok(json!({"created": made, "folder": self.libs.dir_of(&made).display().to_string()}))
    }

    fn mcp_export_library(&mut self, a: &Value) -> R {
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let path = text_arg(a, "path").ok_or("'path' is required")?;
        let files = self.libs.export(name, Path::new(path))?;
        Ok(json!({"exported": name, "file": path, "files": files}))
    }

    fn mcp_import_library(&mut self, a: &Value) -> R {
        let path = text_arg(a, "path").ok_or("'path' is required")?;
        let made = self.libs.import(Path::new(path), text_arg(a, "as_name"))?;
        Ok(json!({"imported": made, "folder": self.libs.dir_of(&made).display().to_string()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_unique_and_schemas_name_their_arguments() {
        let t = tools();
        let names: Vec<&str> = t.iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["list_libraries", "create_library", "export_library", "import_library"]);
        assert_eq!(t[2]["inputSchema"]["required"], json!(["name", "path"]));
        assert_eq!(t[3]["inputSchema"]["required"], json!(["path"]));
    }

    #[test]
    fn library_argument_is_added_to_the_library_tools_only() {
        let mut t = vec![
            json!({"name": "general_list", "inputSchema": {"type": "object", "properties": {"kind": {"type": "string"}}}}),
            json!({"name": "list_libraries", "inputSchema": {"type": "object", "properties": {}}}),
        ];
        add_library_arg(&mut t);
        assert!(t[0]["inputSchema"]["properties"]["library"].is_object());
        assert!(t[1]["inputSchema"]["properties"].get("library").is_none());
    }

    /// A library tool with a `library` argument runs on that library, and the active library is put back.
    #[test]
    fn library_argument_runs_the_tool_on_that_library() {
        let mut app = WorkbenchApp::new_headless();
        let active = app.lib.name();
        app.mcp_call("create_library", &json!({"name": "Second"})).unwrap();
        assert!(app.mcp_call("create_library", &json!({"name": "Second"})).is_err(), "names are unique");
        let on_second = app.mcp_call("general_list", &json!({"kind": "components", "library": "Second"})).unwrap();
        assert!(on_second["items"].is_array());
        assert_eq!(app.lib.name(), active, "the active library is back in place");
        assert!(app.mcp_call("general_list", &json!({"kind": "components", "library": "Nope"})).is_err());
        let listed = app.mcp_call("list_libraries", &json!({})).unwrap();
        assert_eq!(listed["libraries"].as_array().unwrap().len(), 2);
        assert_eq!(listed["active"], json!(active));
    }
}
