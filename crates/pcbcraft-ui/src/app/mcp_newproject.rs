//! MCP tools for newproject. Add tool schemas to `tools()` and handle them in `call_newproject`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::stackup_ops::PresetKind;
use crate::project::template::{complete_project, create_project, library_stackup, library_template, template_stackup, ProjectTemplate};
use crate::units::Nm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "create_full_project",
            "description": "Create a project with every standard document: a schematic, a sheet template document (title block, from the general library), a PCB linked to a stack-up document and a rules document, an empty library, the variants, a default output job (Gerber, drill, pick and place, BOM, prints, STEP), an empty drawing and an assembly holding the board. The template and the stack-up are library items (Preferences > Project Defaults); without 'stackup', 'layers'/'thickness'/'hdi' build a preset, and with none of them the default stack-up is used.",
            "inputSchema": {"type": "object", "properties": {
                "name": {"type": "string", "description": "Project name, e.g. Amplifier.PrjPcb (the documents take its stem)"},
                "template": {"type": "string", "description": "Sheet template item of the general library (default: the Preferences default, Standard A4)"},
                "stackup": {"type": "string", "description": "Stack-up item of the general library (e.g. '4 layers 1.6 mm'); replaces layers/thickness/hdi"},
                "folder": {"type": "string", "description": "Folder of the project (default: the workspace folder)"},
                "layers": {"type": "integer", "description": "Copper layers (even; 2 to 32), when no stackup is given"},
                "thickness": {"type": "number", "description": "Board thickness in mm (0.2 to 6), when no stackup is given"},
                "hdi": {"type": "string", "enum": ["standard", "1+N+1", "2+N+2"], "description": "Through-hole or laser HDI build-up, when no stackup is given"},
                "board_w": {"type": "number", "description": "Board width in mm"},
                "board_h": {"type": "number", "description": "Board height in mm"}
            }, "required": ["name"]}
        }),
        json!({
            "name": "complete_project",
            "description": "Add the standard documents a project lacks (stack-up and rules documents made from its first board and linked to its boards, library, variants, output job, drawing, assembly). A legacy output job is converted into the output job document. Adds nothing to a complete project.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"}
            }, "required": []}
        }),
    ]
}

fn number(a: &Value, key: &str, default: f64) -> Result<f64, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().ok_or_else(|| format!("'{key}' must be a number")),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_newproject(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "create_full_project" => Some(self.mcp_create_full_project(a)),
            "complete_project" => Some(self.mcp_complete_project(a)),
            _ => None,
        }
    }

    fn mcp_create_full_project(&mut self, a: &Value) -> Result<Value, String> {
        let name = a
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'name' is required")?;
        let hdi = match a.get("hdi").and_then(Value::as_str) {
            None => PresetKind::Standard,
            Some(s) => PresetKind::parse(s).ok_or_else(|| format!("Unknown hdi '{s}' (standard, 1+N+1, 2+N+2)"))?,
        };
        let layers = match a.get("layers") {
            None | Some(Value::Null) => 2,
            Some(v) => v.as_u64().ok_or("'layers' must be a whole number")? as usize,
        };
        // Library items: the sheet template (default from the preferences) and, unless the preset
        // arguments are given, the stack-up (named, or the preference default).
        let lib = self.lib.dir.clone();
        let template = match a.get("template").and_then(Value::as_str) {
            Some(t) => t.to_string(),
            None => self.prefs.default_template.clone(),
        };
        let sheet_template = library_template(&lib, &template)?;
        let by_preset = ["layers", "thickness", "hdi"].iter().any(|k| a.get(*k).is_some_and(|v| !v.is_null()));
        let stackup = match a.get("stackup").and_then(Value::as_str) {
            Some(s) => Some(library_stackup(&lib, s)?),
            None if by_preset => None,
            None => Some(library_stackup(&lib, &self.prefs.default_stackup.clone())?),
        };
        let opts = ProjectTemplate {
            copper_layers: layers,
            thickness_mm: number(a, "thickness", 1.6)?,
            hdi,
            board_w: Nm::from_mm(number(a, "board_w", 80.0)?),
            board_h: Nm::from_mm(number(a, "board_h", 60.0)?),
            rules: None,
            stackup,
            sheet_template: Some(sheet_template),
            ..Default::default()
        };
        let folder = a.get("folder").and_then(Value::as_str).unwrap_or("");
        let copper = template_stackup(&opts)?.copper_layers().len();
        let stackup_name = opts.stackup.as_ref().map(|(n, _)| n.clone()).unwrap_or_else(|| "preset".into());
        let pi = create_project(&mut self.ws, name, folder, &opts)?;
        let docs: Vec<(u64, String)> = self.ws.projects[pi].docs.iter().map(|d| (d.id, d.name.clone())).collect();
        for (id, _) in &docs {
            self.state(*id).modified = true;
        }
        self.expanded.insert(format!("p{pi}"));
        self.tree_sel = Some(format!("p{pi}"));
        Ok(json!({
            "created": self.ws.projects[pi].name,
            "folder": self.ws.projects[pi].folder,
            "template": template,
            "stackup": stackup_name,
            "copper_layers": copper,
            "thickness_mm": opts.thickness_mm,
            "documents": docs.into_iter().map(|(_, n)| n).collect::<Vec<_>>(),
        }))
    }

    fn mcp_complete_project(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let added = complete_project(&mut self.ws, pi);
        if !added.is_empty() {
            let ids: Vec<u64> = self.ws.projects[pi].docs.iter().map(|d| d.id).collect();
            for id in ids {
                self.state(id).modified = true;
            }
        }
        Ok(json!({"project": self.ws.projects[pi].name, "added": added}))
    }
}
