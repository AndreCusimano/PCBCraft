//! MCP tools for the component templates of a library: list them, save one
//! (new, changed or renamed; its components follow), delete one, and attach one to a library component. The
//! logic is in `part_types.rs`; the templates are those of the library of the `library` argument (or the active
//! library, see `LIBRARY_ARG_TOOLS`).

use super::*;
use crate::part_types::{self, ParamDef, PartType};
use crate::project::library_store as store;
use serde_json::{json, Value};

type R = Result<Value, String>;

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The parameters of a `save_part_type` call: each `{name, unit, default, required, was}`; `was` is the name the
/// parameter had in the template before (a rename).
fn params_arg(a: &Value) -> Result<Vec<(ParamDef, Option<String>)>, String> {
    let list = a.get("params").and_then(Value::as_array).ok_or("'params' must be a list")?;
    list.iter()
        .map(|p| {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("each parameter needs a 'name'")?;
            let opt = |k: &str| p.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            let def = ParamDef {
                name: name.to_string(),
                unit: opt("unit"),
                default: opt("default"),
                required: p.get("required").and_then(Value::as_bool).unwrap_or(false),
            };
            Ok((def, opt("was")))
        })
        .collect()
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "list_part_types",
            "List the component templates of a library (its Templates.json): each template's name, designator prefix, the number of components that use it, and its parameters with unit, default and whether it is required. The common parameters that every part gets are listed once in 'common'.",
            json!({}),
            &[],
        ),
        tool(
            "save_part_type",
            "Create or change a component template of a library. 'from' names the template being changed (renaming it to 'name'); without it a new template is made. The components that use the template follow the change: a parameter given a 'was' (its old name) is renamed on them with its values, a new parameter appears empty (or with its default), a parameter left out stays on the components as a custom one. 'params', when given, is the whole parameter list; when editing without it, the parameters stay as they are.",
            json!({
                "name": {"type": "string", "description": "Template name, e.g. Resistor"},
                "from": {"type": "string", "description": "The template's current name when it is renamed or changed"},
                "prefix": {"type": "string", "description": "Designator prefix, e.g. R"},
                "description": {"type": "string", "description": "What the template is for"},
                "params": {
                    "type": "array",
                    "description": "The parameter list, in order",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string"},
                            "unit": {"type": "string"},
                            "default": {"type": "string"},
                            "required": {"type": "boolean"},
                            "was": {"type": "string", "description": "The parameter's name before this change (a rename)"}
                        },
                        "required": ["name"]
                    }
                }
            }),
            &["name"],
        ),
        tool(
            "delete_part_type",
            "Delete a component template of a library. Its components keep their parameters and lose their type.",
            json!({"name": {"type": "string", "description": "Template name"}}),
            &["name"],
        ),
        tool(
            "apply_part_type",
            "Attach a template to a library component: sets its component type and adds the template's parameters and the common ones the component lacks (existing values and custom parameters are kept). The result lists the required parameters still missing.",
            json!({
                "component": {"type": "string", "description": "Name of the library component"},
                "type": {"type": "string", "description": "Template name (see list_part_types), e.g. Resistor"}
            }),
            &["component", "type"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_parttypes(&mut self, tool: &str, a: &Value) -> Option<R> {
        Some(match tool {
            "list_part_types" => Ok(self.mcp_list_part_types()),
            "save_part_type" => self.mcp_save_part_type(a),
            "delete_part_type" => self.mcp_delete_part_type(a),
            "apply_part_type" => self.mcp_apply_part_type(a),
            _ => return None,
        })
    }

    /// The templates of the library being called (`self.lib`, which `call_in_library` swaps to the named one).
    fn mcp_list_part_types(&self) -> Value {
        let types = part_types::load(&self.lib.dir);
        let list: Vec<Value> = types
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "prefix": t.prefix,
                    "used_by": part_types::users(&self.lib, &t.name),
                    "params": t.params.iter().map(|d| json!({"name": d.name, "unit": d.unit, "default": d.default, "required": d.required})).collect::<Vec<_>>(),
                })
            })
            .collect();
        let common: Vec<&str> = part_types::COMMON_PARAMS.to_vec();
        json!({"library": self.lib.name(), "types": list, "common": common})
    }

    fn mcp_save_part_type(&mut self, a: &Value) -> R {
        let name = text_arg(a, "name").ok_or("'name' is required")?.to_string();
        let from = text_arg(a, "from").map(str::to_string);
        let types = part_types::load(&self.lib.dir);
        let existing = part_types::find(&types, from.as_deref().unwrap_or(&name)).cloned();
        if from.is_some() && existing.is_none() {
            return Err(format!("No template called '{}' in this library", from.unwrap_or_default()));
        }
        let (old_params, old_prefix, old_desc) = match &existing {
            Some(t) => {
                let desc = store::items(&self.lib.dir, store::StoreKind::PartTypes)
                    .into_iter()
                    .find(|i| i.name == t.name)
                    .map(|i| i.description)
                    .unwrap_or_default();
                (t.params.clone(), t.prefix.clone(), desc)
            }
            None => (vec![], String::new(), String::new()),
        };
        let prefix = text_arg(a, "prefix").map(str::to_string).unwrap_or(old_prefix);
        let description = a.get("description").and_then(Value::as_str).map(|s| s.trim().to_string()).unwrap_or(old_desc);
        let (params, renames) = if a.get("params").is_some() {
            let given = params_arg(a)?;
            let renames: Vec<(String, String)> = given
                .iter()
                .filter_map(|(d, was)| was.as_ref().filter(|w| !w.eq_ignore_ascii_case(&d.name)).map(|w| (w.clone(), d.name.clone())))
                .collect();
            (given.into_iter().map(|(d, _)| d).collect(), renames)
        } else {
            (old_params, vec![])
        };
        let t = PartType {
            name: name.clone(),
            prefix,
            params,
            description: String::new(),
        };
        let changed = part_types::change_template(&mut self.lib, from.as_deref(), &t, &description, &renames)?;
        Ok(json!({"template": name, "params": t.params.len(), "components_changed": changed}))
    }

    fn mcp_delete_part_type(&mut self, a: &Value) -> R {
        let name = text_arg(a, "name").ok_or("'name' is required")?;
        let n = part_types::delete_template(&mut self.lib, name)?;
        Ok(json!({"deleted": name, "components_untyped": n}))
    }

    fn mcp_apply_part_type(&mut self, a: &Value) -> R {
        let component = text_arg(a, "component").ok_or("'component' is required")?;
        let type_name = text_arg(a, "type").ok_or("'type' is required")?;
        let types: Vec<PartType> = part_types::load(&self.lib.dir);
        let t = part_types::find(&types, type_name)
            .ok_or_else(|| format!("No template called '{type_name}' in this library. Call list_part_types to see the names."))?
            .clone();
        let i = self.lib.find(component).ok_or_else(|| format!("No library component called '{component}'"))?;
        let mut c = self.lib.items[i].clone();
        part_types::apply_part_type(&mut c, &t);
        let missing = part_types::missing_required(&c, &t);
        let name = c.name.clone();
        let component_type = c.component_type.clone();
        let params = c.params.len();
        self.lib.upsert(c, Some(i))?;
        Ok(json!({"component": name, "component_type": component_type, "params": params, "missing_required": missing}))
    }
}
