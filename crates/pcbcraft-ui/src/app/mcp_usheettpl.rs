//! MCP tools for usheettpl: the sheet template document (paper, zones, title block) and
//! its use by the project's schematic sheets. Schemas are in `tools()`, handlers in `call_usheettpl`.
//! Edits keep the undo history shared with the template editor (`view_template::record`).
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
use crate::model::{DocKind, Document, SheetTemplate, PAPER_SIZES};
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

const TEMPLATE_HELP: &str = "Template name or id; default: the project's sheet template";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "create_sheet_template",
            "description": "Create a sheet template document in a project: paper, zones and title block (default A4 with a 400 x 120 block). Without a name the next free name is used.",
            "inputSchema": {"type": "object", "properties": {
                "project": prop("Project name or stem; defaults to the open project"),
                "name": prop("Document name, e.g. \"Company A4.SchTpl\"")
            }, "required": []}
        }),
        json!({
            "name": "get_sheet_template",
            "description": "Return a sheet template: paper, zones, block size, texts, lines and default parameters, and whether it is its project's template.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(TEMPLATE_HELP),
                "project": prop("Project to look in when no document is given")
            }, "required": []}
        }),
        json!({
            "name": "set_sheet_template",
            "description": "Replace the content of a sheet template with the given template (same fields as get_sheet_template returns). Undoable in the template editor.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(TEMPLATE_HELP),
                "project": prop("Project to look in when no document is given"),
                "template": {"type": "object", "description": "The template: paper (\"A4\", \"A3\", ...), frame (\"None\", \"Simple\", \"Double\", \"Zones\"; absent = from show_zones), margin (inner border, sheet units, or null), zones_h, zones_v, sheet_corner (\"TopLeft\", \"TopRight\", \"BottomLeft\", \"BottomRight\": the corner of the sheet the block sits in; \"anchor\" is read as well), origin (same four values: the block corner the coordinates count from; absent = sheet_corner), size [width, height], lines [{a:[x,y], b:[x,y], width}], texts [{x, y, text, size, bold, align: \"Left\"|\"Center\"|\"Right\"}], arcs [{center, r, start, end, width}] (degrees), circles [{center, r, filled, width}], curves [{pts:[p0,p1,p2,p3], width}], rects [{a, b, width}], images [{x, y, w, h, keep_aspect, px:[w,h], name, data}] (data = base64 of a PNG or JPEG), params [[name, default], ...], unit_mm (size of one schematic unit U in mm; 2.54 = 100 mil, the default; the block itself keeps its size on paper), grid_origin (where the schematic grid starts: \"TopLeft\" (default), \"TopCenter\", \"TopRight\", \"CenterLeft\", \"Center\", \"CenterRight\", \"BottomLeft\", \"BottomCenter\", \"BottomRight\"). A JSON string of it also works."}
            }, "required": ["template"]}
        }),
        json!({
            "name": "apply_sheet_template",
            "description": "Make a sheet template the project's and apply it to every schematic sheet of the project: paper, zones and missing default parameters. Each sheet gets one undo step.",
            "inputSchema": {"type": "object", "properties": {
                "project": prop("Project name or stem; defaults to the open project"),
                "document": prop("Template to apply; default: the project's template")
            }, "required": []}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_usheettpl(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "create_sheet_template" => self.mcp_create_sheet_template(a),
            "get_sheet_template" => self.mcp_get_sheet_template(a),
            "set_sheet_template" => self.mcp_set_sheet_template(a),
            "apply_sheet_template" => self.mcp_apply_sheet_template(a),
            _ => return None,
        })
    }

    /// The template document a call means: by `document` (name or id), else the project's template.
    /// Returns (project index, document id).
    fn mcp_template(&self, a: &Value) -> Result<(usize, u64), String> {
        if let Some(q) = a.get("document").and_then(Value::as_str) {
            for (pi, p) in self.ws.projects.iter().enumerate() {
                if let Some(d) = p.docs.iter().find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q) {
                    return if matches!(d.kind, DocKind::SheetTemplate(_)) {
                        Ok((pi, d.id))
                    } else {
                        Err(format!("{} is not a sheet template", d.name))
                    };
                }
            }
            return Err(format!("No document called '{q}'. Call get_workspace to see the names."));
        }
        let pi = self.mcp_find_project(a)?;
        let p = &self.ws.projects[pi];
        let id = p
            .sheet_template
            .filter(|t| p.docs.iter().any(|d| d.id == *t))
            .or_else(|| p.docs.iter().find(|d| matches!(d.kind, DocKind::SheetTemplate(_))).map(|d| d.id))
            .ok_or_else(|| format!("{} has no sheet template; create one with create_sheet_template", p.name))?;
        Ok((pi, id))
    }

    fn mcp_create_sheet_template(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let name = match a.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            Some(n) => {
                if self.ws.projects[pi].docs.iter().any(|d| d.name == n) {
                    return Err(format!("A document called '{n}' already exists"));
                }
                n.to_string()
            }
            None => self.unique_name("TitleBlock", "TitleBlockDoc"),
        };
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        self.ws.projects[pi].docs.push(Document {
            id,
            name: name.clone(),
            kind: DocKind::SheetTemplate(Box::default()),
        });
        self.state(id).modified = true;
        Ok(json!({"document": name, "id": id, "project": self.ws.projects[pi].name}))
    }

    fn mcp_get_sheet_template(&mut self, a: &Value) -> Result<Value, String> {
        let (pi, id) = self.mcp_template(a)?;
        let project = &self.ws.projects[pi];
        let Some(Document {
            name,
            kind: DocKind::SheetTemplate(t),
            ..
        }) = project.docs.iter().find(|d| d.id == id)
        else {
            return Err("Not a sheet template".into());
        };
        Ok(json!({
            "document": name,
            "id": id,
            "project": project.name,
            "project_template": project.sheet_template == Some(id),
            "template": serde_json::to_value(&**t).map_err(|e| e.to_string())?,
        }))
    }

    fn mcp_set_sheet_template(&mut self, a: &Value) -> Result<Value, String> {
        let (pi, id) = self.mcp_template(a)?;
        let raw = a.get("template").ok_or("Give the template as 'template' (a JSON object)")?;
        let tpl: SheetTemplate = match raw {
            Value::String(s) => serde_json::from_str(s).map_err(|e| format!("template is not JSON: {e}"))?,
            v => serde_json::from_value(v.clone()).map_err(|e| format!("template: {e}"))?,
        };
        if !PAPER_SIZES.iter().any(|p| p.0 == tpl.paper) {
            return Err(format!("Unknown paper '{}'", tpl.paper));
        }
        if tpl.zones_h == 0 || tpl.zones_v == 0 {
            return Err("zones_h and zones_v must be at least 1".into());
        }
        let doc = self.ws.projects[pi].docs.iter_mut().find(|d| d.id == id).ok_or("document not found")?;
        let before = match &doc.kind {
            DocKind::SheetTemplate(t) => (**t).clone(),
            _ => return Err("Not a sheet template".into()),
        };
        let name = doc.name.clone();
        doc.kind = DocKind::SheetTemplate(Box::new(tpl.clone()));
        super::view_template::record(id, before);
        self.state(id).modified = true;
        Ok(json!({"document": name, "paper": tpl.paper, "texts": tpl.texts.len(), "lines": tpl.lines.len(), "params": tpl.params.len()}))
    }

    fn mcp_apply_sheet_template(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let tid = match a.get("document") {
            Some(_) => self.mcp_template(a)?.1,
            None => self.ws.projects[pi]
                .sheet_template
                .ok_or("The project has no sheet template; give 'document' or set one with apply_sheet_template")?,
        };
        let n = self.apply_sheet_template(pi, tid)?;
        Ok(json!({"project": self.ws.projects[pi].name, "template": tid, "sheets": n}))
    }
}
