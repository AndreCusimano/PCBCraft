//! MCP tools for the parameters in text: `expand_text` shows what a text reads as
//! in the context of a document (its title block values, sheet and project parameters). Add tool
//! schemas to `tools()` and handle them in `call_params`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::project::params;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "expand_text",
        "description": "Show a text as the schematic sheet or board draws it: each [Name] is replaced by the value of a parameter in the document's context (specials Title, SheetNumber, SheetTotal, Date, ProjectName, Version, Variant; then the sheet's parameters, then the project's parameters from Project Options > Parameters). An unknown [Name] stays as written; [[ is a literal [. The saved text is not changed.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "Schematic or PCB file name or id; defaults to the open document"},
                "text": {"type": "string", "description": "The text to expand, e.g. \"Customer: [Customer], sheet [SheetNumber]\""}
            },
            "required": ["text"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_params(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "expand_text" => Some(self.expand_text(a)),
            _ => None,
        }
    }

    fn expand_text(&self, a: &Value) -> Result<Value, String> {
        let text = a.get("text").and_then(Value::as_str).ok_or("'text' is required")?;
        let id = self.mcp_find_doc(a, None)?;
        let scope = crate::project::lookup::project_of_doc(&self.ws, id)
            .map(|p| params::scope_for_doc(p, id))
            .unwrap_or_default();
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        Ok(json!({"document": name, "text": text, "expanded": params::expand(text, &scope)}))
    }
}
