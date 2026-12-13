//! MCP tool for the KiCad worksheet import (`.kicad_wks`): converts a page layout with its title block into a
//! sheet template of the general library (General > Templates > Title Block). Add tool schemas to `tools()`
//! and handle them in `call_wks`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::kicad::wks;
use crate::project::library_store::{self as store, StoreKind};
use serde_json::{json, Value};

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "import_kicad_worksheet",
        "description": "Import a KiCad worksheet (.kicad_wks, read only) as a sheet template (title block) in the general library: its lines, rectangles, texts (KiCad variables become parameters such as [Title], [Revision], [CompanyName], [SheetNumber]), embedded pictures and zone frame. The name is kept apart from existing items (' (2)'). Returns the saved name, the counts and the warnings for what was left out.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "The .kicad_wks file"},
                "name": {"type": "string", "description": "Template name in the library; default: the file name with underscores as spaces"},
                "paper": {"type": "string", "description": "Paper the template is made for (A4, A3, ...): sets the zone counts; default A4"}
            },
            "required": ["path"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_wks(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "import_kicad_worksheet" => self.mcp_import_kicad_worksheet(a),
            _ => return None,
        })
    }

    fn mcp_import_kicad_worksheet(&mut self, a: &Value) -> Result<Value, String> {
        let path_text = text_arg(a, "path").ok_or("'path' is required: the .kicad_wks file")?;
        let path = std::path::Path::new(path_text);
        let paper = text_arg(a, "paper").unwrap_or("A4");
        let imported = wks::import_file(path, paper)?;
        let name = text_arg(a, "name").map(str::to_string).unwrap_or_else(|| wks::default_name(path));
        let description = format!(
            "Imported from the KiCad worksheet {}",
            path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
        );
        let saved = wks::add_to_library(&self.lib.dir, &name, &imported.template, &description)?;
        Ok(json!({
            "name": saved,
            "file": store::path(&self.lib.dir, StoreKind::Templates).display().to_string(),
            "summary": imported.summary(),
            "warnings": imported.warnings,
        }))
    }
}
