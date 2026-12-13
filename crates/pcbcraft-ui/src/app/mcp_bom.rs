//! MCP tools for BOM, pick-and-place, variants. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::model::{DocKind, PartType, Variant, NO_VARIATION};
use crate::output::bom;
use serde_json::{json, Value};

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project";
    let variant = "Variant name; default is the project's current variant. \"[No Variations]\" for none";
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "get_bom",
            "Bill of materials of a project for a variant: one line per value, footprint and component, with designators sorted naturally. Not-fitted parts are on their own lines with fitted = false.",
            json!({"project": prop(project), "variant": prop(variant)}),
            &[],
        ),
        tool(
            "export_bom",
            "Write the bill of materials of a project for a variant to a CSV file.",
            json!({"project": prop(project), "variant": prop(variant), "path": prop("File path to write, e.g. /Users/me/Desktop/bom.csv")}),
            &["path"],
        ),
        tool(
            "export_pnp",
            "Write the pick-and-place CSV of a PCB for a variant (not-fitted parts are left out).",
            json!({"document": prop("PCB file name or id; defaults to the open PCB"), "variant": prop(variant), "path": prop("File path to write")}),
            &["path"],
        ),
        tool("add_variant", "Add an assembly variant to a project.", json!({"project": prop(project), "name": prop("Variant name")}), &["name"]),
        tool(
            "set_variant_item",
            "Set in a variant whether a designator is fitted, and its parameter overrides (e.g. Value = 4k7).",
            json!({
                "project": prop(project),
                "variant": prop("Variant name"),
                "designator": prop("Component designator, e.g. R1"),
                "fitted": {"type": "boolean", "description": "false = not fitted (DNP)"},
                "params": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Overrides, e.g. {\"Value\": \"4k7\"}; an empty string clears one"}
            }),
            &["variant", "designator"],
        ),
        tool("list_variants", "List the assembly variants of a project, which one is current, and their overrides.", json!({"project": prop(project)}), &[]),
        tool(
            "set_variant_part_type",
            "Set the Type (standard, do_not_place, not_in_bom) of a component in a variant. For \"[No Variations]\" it sets the base Type of the part on the schematic; for a variant it stores an override (the base Type again when it equals the base).",
            json!({
                "project": prop(project),
                "variant": prop(variant),
                "designator": prop("Component designator, e.g. R1"),
                "type": {"type": "string", "enum": ["standard", "do_not_place", "not_in_bom"], "description": "The Type"}
            }),
            &["variant", "designator", "type"],
        ),
        tool(
            "set_current_variant",
            "Make a variant the project's current one (the Variant list at the top of the project tree). Schematic, board 3D and BOM/Pick&Place then show it.",
            json!({"project": prop(project), "variant": prop("Variant name; \"[No Variations]\" for none")}),
            &["variant"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_bom(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "get_bom" => self.mcp_get_bom(a),
            "export_bom" => self.mcp_export_bom(a),
            "export_pnp" => self.mcp_export_pnp(a),
            "add_variant" => self.mcp_add_variant(a),
            "set_variant_item" => self.mcp_set_variant_item(a),
            "set_variant_part_type" => self.mcp_set_variant_part_type(a),
            "set_current_variant" => self.mcp_set_current_variant(a),
            "list_variants" => self.mcp_list_variants(a),
            _ => return None,
        })
    }

    /// The project named by `a["project"]`, else the one of the open document, else the last one.
    fn mcp_bom_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = text_arg(a, "project") {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || stem(&p.name).eq_ignore_ascii_case(q))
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

    /// The variant named by `a["variant"]` (the current one when absent): its name and definition.
    /// The definition is None for "[No Variations]".
    fn mcp_bom_variant<'a>(&self, project: &'a Project, a: &Value) -> Result<(String, Option<&'a Variant>), String> {
        let Some(q) = text_arg(a, "variant") else {
            return Ok(match project.current_variant_def() {
                Some(v) => (project.variants[project.current_variant].clone(), Some(v)),
                None => (NO_VARIATION.to_string(), None),
            });
        };
        if q.eq_ignore_ascii_case(NO_VARIATION) {
            return Ok((NO_VARIATION.to_string(), None));
        }
        let name = project
            .variants
            .iter()
            .find(|v| v.eq_ignore_ascii_case(q))
            .ok_or_else(|| format!("No variant called '{q}' in {}", project.name))?;
        Ok((name.clone(), project.variant(name)))
    }

    fn mcp_get_bom(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_bom_project(a)?;
        let project = &self.ws.projects[pi];
        let (variant, def) = self.mcp_bom_variant(project, a)?;
        let lines: Vec<Value> = bom::bom_with_lib(project, def, Some(&self.lib))
            .into_iter()
            .map(|l| {
                json!({
                    "designators": l.designators,
                    "quantity": l.quantity,
                    "value": l.value,
                    "footprint": l.footprint,
                    "component": l.component,
                    "description": l.description,
                    "fitted": l.fitted,
                })
            })
            .collect();
        Ok(json!({"project": project.name, "variant": variant, "lines": lines}))
    }

    fn mcp_export_bom(&mut self, a: &Value) -> Result<Value, String> {
        let path = text_arg(a, "path").ok_or("path is required")?;
        let pi = self.mcp_bom_project(a)?;
        let project = &self.ws.projects[pi];
        let (variant, def) = self.mcp_bom_variant(project, a)?;
        let lines = bom::bom_with_lib(project, def, Some(&self.lib));
        write_text(path, &bom::bom_csv(&lines))?;
        Ok(json!({"path": path, "project": project.name, "variant": variant, "lines": lines.len()}))
    }

    fn mcp_export_pnp(&mut self, a: &Value) -> Result<Value, String> {
        let path = text_arg(a, "path").ok_or("path is required")?;
        let id = self.mcp_bom_pcb(a)?;
        let pi = project_of(&self.ws, id).ok_or("The PCB is not in a project")?;
        let project = &self.ws.projects[pi];
        let (variant, def) = self.mcp_bom_variant(project, a)?;
        let Some(DocKind::Pcb(board)) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return Err("That document is not a PCB".into());
        };
        let csv = bom::pnp_csv_skip(board, def, &bom::dnp_designators(project, def));
        write_text(path, &csv)?;
        Ok(json!({"path": path, "variant": variant, "components": csv.lines().count().saturating_sub(1)}))
    }

    /// The PCB named by `a["document"]`, else the open one, else the first PCB in the workspace.
    fn mcp_bom_pcb(&self, a: &Value) -> Result<u64, String> {
        let is_pcb = |id: u64| find_doc(&self.ws, id).is_some_and(|d| matches!(d.kind, DocKind::Pcb(_)));
        if let Some(q) = text_arg(a, "document") {
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.clone().find(|d| stem(&d.name).eq_ignore_ascii_case(q) && matches!(d.kind, DocKind::Pcb(_))))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if matches!(d.kind, DocKind::Pcb(_)) {
                Ok(d.id)
            } else {
                Err(format!("{} is not a PCB", d.name))
            };
        }
        if let Some(id) = self.active.filter(|id| is_pcb(*id)) {
            return Ok(id);
        }
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no PCB in the workspace yet; create one with create_document".into())
    }

    fn mcp_add_variant(&mut self, a: &Value) -> Result<Value, String> {
        let name = text_arg(a, "name").ok_or("name is required")?;
        let pi = self.mcp_bom_project(a)?;
        let project = &mut self.ws.projects[pi];
        project.add_variant(name)?;
        Ok(json!({"project": project.name, "variants": project.variants}))
    }

    fn mcp_set_variant_item(&mut self, a: &Value) -> Result<Value, String> {
        let variant = text_arg(a, "variant").ok_or("variant is required")?;
        let designator = text_arg(a, "designator").ok_or("designator is required")?;
        let pi = self.mcp_bom_project(a)?;
        let project = &mut self.ws.projects[pi];
        if let Some(fitted) = a.get("fitted").and_then(Value::as_bool) {
            project.set_fitted(variant, designator, fitted)?;
        }
        if let Some(params) = a.get("params").and_then(Value::as_object) {
            for (k, v) in params {
                let value = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                project.set_variant_param(variant, designator, k, &value)?;
            }
        }
        let def = project.variant(variant).ok_or_else(|| format!("No variant called '{variant}'"))?;
        Ok(json!({
            "project": project.name,
            "variant": variant,
            "designator": designator,
            "fitted": def.is_fitted(designator),
            "type": def.part_type(designator, super::view_variants::base_type(project, designator)).label(),
            "params": def.items.iter().find(|i| i.designator == designator).map(|i| i.params.clone()).unwrap_or_default(),
        }))
    }

    fn mcp_set_variant_part_type(&mut self, a: &Value) -> Result<Value, String> {
        let variant = text_arg(a, "variant").ok_or("variant is required")?;
        let designator = text_arg(a, "designator").ok_or("designator is required")?;
        let ty = text_arg(a, "type")
            .and_then(PartType::parse)
            .ok_or("type must be standard, do_not_place or not_in_bom")?;
        let pi = self.mcp_bom_project(a)?;
        let project = &mut self.ws.projects[pi];
        if variant.eq_ignore_ascii_case(NO_VARIATION) {
            // The base Type: the part's own Type on its schematic.
            let mut found = false;
            for d in &mut project.docs {
                if let DocKind::Sheet(s) = &mut d.kind {
                    for p in s.parts.iter_mut().filter(|p| p.designator == designator) {
                        p.bom_type = ty;
                        found = true;
                    }
                }
            }
            if !found {
                return Err(format!("No component called '{designator}' in {}", project.name));
            }
        } else {
            let base = super::view_variants::base_type(project, designator);
            let name = project
                .variants
                .iter()
                .find(|v| v.eq_ignore_ascii_case(variant))
                .cloned()
                .ok_or_else(|| format!("No variant called '{variant}'"))?;
            project.set_variant_kind(&name, designator, (ty != base).then_some(ty))?;
        }
        Ok(json!({"project": project.name, "variant": variant, "designator": designator, "type": ty.label()}))
    }

    fn mcp_set_current_variant(&mut self, a: &Value) -> Result<Value, String> {
        let variant = text_arg(a, "variant").ok_or("variant is required")?;
        let pi = self.mcp_bom_project(a)?;
        let project = &mut self.ws.projects[pi];
        let i = project
            .variants
            .iter()
            .position(|v| v.eq_ignore_ascii_case(variant))
            .ok_or_else(|| format!("No variant called '{variant}' in {}", project.name))?;
        project.current_variant = i;
        Ok(json!({"project": project.name, "current": project.variants[i]}))
    }

    fn mcp_list_variants(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_bom_project(a)?;
        let project = &self.ws.projects[pi];
        let variants: Vec<Value> = project
            .variants
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let items = project.variant(name).map(|v| v.items.clone()).unwrap_or_default();
                json!({"name": name, "current": i == project.current_variant, "items": items})
            })
            .collect();
        Ok(json!({"project": project.name, "current": project.variants.get(project.current_variant), "variants": variants}))
    }
}

/// Writes `text` to `path`, creating the folder when needed.
fn write_text(path: &str, text: &str) -> Result<(), String> {
    let path = Path::new(path);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn tool_schemas_name_the_bom_and_variant_tools() {
        let names: Vec<String> = super::tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(
            names,
            [
                "get_bom",
                "export_bom",
                "export_pnp",
                "add_variant",
                "set_variant_item",
                "list_variants",
                "set_variant_part_type",
                "set_current_variant"
            ]
        );
        assert!(super::tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}
