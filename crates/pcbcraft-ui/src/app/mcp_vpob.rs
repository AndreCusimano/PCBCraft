//! MCP tools for vpob: the project parameters, the ECO Generation modes and the output
//! folder of a project (Project Options tabs Parameters, ECO Generation and Options). `list_parameters`
//! shows the Parameters pane's three groups of one document.
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
#[cfg(test)]
use crate::model::popts_b::ProjectParameters;
use crate::model::popts_b::{EcoModType, STANDARD_PARAMS};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let eco_types: Vec<&str> = EcoModType::ALL.iter().map(|t| t.label()).collect();
    vec![
        json!({
            "name": "set_project_parameter",
            "description": "Sets a project parameter or changes its value. A standard name (ApprovedBy, Author, CompanyName, DrawnBy, Engineer, Organization, Revision, Title) sets the Project section of the Parameters pane; any other name is a custom parameter (Project Options > Parameters), with letters, digits and _ only. An automatic name (DocumentName, CurrentDate, CurrentTime, Date, SheetNumber, SheetTotal, ProjectName, Version, Variant) cannot be used. A text `[name]` shows the value after the sheet's own parameters.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "name": {"type": "string", "description": "Parameter name, e.g. tcaas"},
                "value": {"type": "string", "description": "Parameter value, e.g. trt"}
            }, "required": ["name", "value"]}
        }),
        json!({
            "name": "list_parameters",
            "description": "Lists the parameters of a schematic or board in the three groups of the Parameters pane: automatic (computed for the document, read only), project (standard, one value per project) and custom (the project's own, as Project Options > Parameters). Each row has the name, its value and the text that writes it, `[Name]`.",
            "inputSchema": {"type": "object", "properties": {
                "document": {"type": "string", "description": "Schematic or board name (default: the open document)"}
            }}
        }),
        json!({
            "name": "remove_project_parameter",
            "description": "Removes a project parameter (Project Options > Parameters).",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "name": {"type": "string", "description": "Parameter name"}
            }, "required": ["name"]}
        }),
        json!({
            "name": "set_eco_generation",
            "description": "Sets the ECO Generation mode of one modification type: enabled true = Generate Change Orders, false = Ignore Differences. Changes of an ignored type are left out of the ECO list (Update PCB).",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "change": {"type": "string", "enum": eco_types, "description": "Modification type, as the ECO Generation tab names it"},
                "enabled": {"type": "boolean", "description": "true = generate change orders, false = ignore"}
            }, "required": ["change", "enabled"]}
        }),
        json!({
            "name": "set_project_output_folder",
            "description": "Sets the output folder of a project (Project Options > Options > Output Path). An empty path restores the default folder.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "path": {"type": "string", "description": "Folder path, or empty for the default"}
            }, "required": ["path"]}
        }),
    ]
}

/// A required string argument (empty or missing is an error).
fn req_str<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k).and_then(Value::as_str).ok_or_else(|| format!("'{k}' must be a string"))
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_vpob(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "set_project_parameter" => self.set_project_parameter_tool(a),
            "list_parameters" => self.list_parameters_tool(a),
            "remove_project_parameter" => self.remove_project_parameter_tool(a),
            "set_eco_generation" => self.set_eco_generation_tool(a),
            "set_project_output_folder" => self.set_project_output_folder_tool(a),
            _ => return None,
        };
        Some(r)
    }

    fn set_project_parameter_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let name = req_str(a, "name")?.trim().to_string();
        let value = req_str(a, "value")?.to_string();
        let params = &mut self.ws.projects[pi].options.parameters;
        if STANDARD_PARAMS.contains(&name.as_str()) {
            params.set_standard(&name, &value)?;
        } else {
            params.set(&name, &value)?;
        }
        self.mark_project_modified(pi);
        let params = &self.ws.projects[pi].options.parameters;
        let stored = if STANDARD_PARAMS.contains(&name.as_str()) {
            params.standard_value(&name)
        } else {
            params.value(&name).unwrap_or_default()
        };
        Ok(json!({"project": self.ws.projects[pi].name, "name": name, "value": stored}))
    }

    fn list_parameters_tool(&self, a: &Value) -> Result<Value, String> {
        let doc = self.mcp_find_doc(a, None)?;
        let pi = crate::project::store_ops::project_index_of(&self.ws, doc).ok_or("The document is not in a project")?;
        let project = &self.ws.projects[pi];
        let g = crate::project::params::groups_of(project, doc);
        let rows = |v: &[(String, String)]| -> Vec<Value> { v.iter().map(|(n, val)| json!({"name": n, "value": val, "in_text": format!("[{n}]")})).collect() };
        let doc_name = project.docs.iter().find(|d| d.id == doc).map(|d| d.name.clone()).unwrap_or_default();
        Ok(json!({
            "project": project.name,
            "document": doc_name,
            "automatic": rows(&g.automatic),
            "project_standard": rows(&g.standard),
            "custom": rows(&g.custom),
        }))
    }

    fn remove_project_parameter_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let name = req_str(a, "name")?.trim().to_string();
        if !self.ws.projects[pi].options.parameters.remove(&name) {
            return Err(format!("No project parameter called '{name}'"));
        }
        self.mark_project_modified(pi);
        Ok(json!({"project": self.ws.projects[pi].name, "removed": name}))
    }

    fn set_eco_generation_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let label = req_str(a, "change")?;
        let t = EcoModType::from_label(label).ok_or_else(|| format!("No ECO modification type called '{label}'"))?;
        let on = a.get("enabled").and_then(Value::as_bool).ok_or("'enabled' must be true or false")?;
        let eco = &mut self.ws.projects[pi].options.eco;
        let before = eco.generates(t);
        eco.set_generates(t, on);
        if before != on {
            self.mark_project_modified(pi);
        }
        Ok(json!({"project": self.ws.projects[pi].name, "change": t.label(), "mode": if on { "Generate Change Orders" } else { "Ignore Differences" }}))
    }

    fn set_project_output_folder_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let path = req_str(a, "path")?.trim().to_string();
        let o = &mut self.ws.projects[pi].options.options;
        if o.output_path != path {
            o.output_path = path.clone();
            self.mark_project_modified(pi);
        }
        let shown = self.outjob_folder(pi);
        Ok(json!({"project": self.ws.projects[pi].name, "output_path": path, "output_folder": shown.display().to_string()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_schema_with_an_object_input() {
        let t = tools();
        assert_eq!(t.len(), 5);
        for tool in &t {
            assert_eq!(tool["inputSchema"]["type"], "object", "{}", tool["name"]);
        }
        let eco = t.iter().find(|x| x["name"] == "set_eco_generation").unwrap();
        assert_eq!(
            eco["inputSchema"]["properties"]["change"]["enum"].as_array().unwrap().len(),
            EcoModType::ALL.len()
        );
    }

    #[test]
    fn parameter_names_refuse_specials() {
        assert!(ProjectParameters::check_name("Date").is_err());
        assert!(ProjectParameters::check_name("tcaas").is_ok());
    }
}
