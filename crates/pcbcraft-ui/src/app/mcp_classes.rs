//! MCP tools for component and net classes: add, remove and rename classes, set the members
//! of a component class, put nets in net classes, list every class with its members and problems,
//! and build a room around a component class. Edits go through the board's undo history.

use super::*;
use crate::model::board_ext::ClassKind;
use crate::model::{DocKind, Document, Layer, Pcb};
use serde_json::{json, Value};

type R = Result<Value, String>;

/// Names of the tools of this area (kept in step with `tools()`).
const TOOL_NAMES: [&str; 22] = [
    "get_classes",
    "list_object_classes",
    "add_object_class",
    "rename_object_class",
    "remove_object_class",
    "add_via_to_class",
    "remove_via_from_class",
    "add_pad_to_class",
    "remove_pad_from_class",
    "add_layer_to_class",
    "remove_layer_from_class",
    "add_net_to_extra_class",
    "remove_net_from_extra_class",
    "add_component_class",
    "remove_component_class",
    "rename_component_class",
    "set_class_members",
    "remove_from_class",
    "add_net_to_class",
    "rename_net_class",
    "remove_net_class",
    "room_from_class",
];

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let names = json!({"type": "array", "items": {"type": "string"}});
    let obj_kind = json!({"type": "string", "enum": ["via", "pad", "layer"], "description": "Kind of object class"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "get_classes",
            "List the component classes (with their member designators) and the net classes (with their track width, clearance and nets) of a PCB, plus problems: rules scoped to a missing class, nets in a missing class, members not on the board.",
            json!({"document": doc}),
            &[],
        ),
        t(
            "list_object_classes",
            "List the object classes of a PCB (via, pad and layer classes) with their members: vias by index, pads as designator.pad, layers by name.",
            json!({"document": doc}),
            &[],
        ),
        t(
            "add_object_class",
            "Add an empty via, pad or layer class. Net and component classes have their own tools. A taken name gets an error.",
            json!({"document": doc, "kind": obj_kind.clone(), "name": {"type": "string"}}),
            &["kind", "name"],
        ),
        t(
            "rename_object_class",
            "Rename a via, pad or layer class; its members and the rule scopes that name it follow the new name.",
            json!({"document": doc, "kind": obj_kind.clone(), "name": {"type": "string"}, "new_name": {"type": "string"}}),
            &["kind", "name", "new_name"],
        ),
        t(
            "remove_object_class",
            "Delete a via, pad or layer class. Its members lose the class; rules scoped to it are kept but reported as problems by get_classes.",
            json!({"document": doc, "kind": obj_kind.clone(), "name": {"type": "string"}}),
            &["kind", "name"],
        ),
        t(
            "add_via_to_class",
            "Add a via (index, as in list_object_classes or get_board) to a via class.",
            json!({"document": doc, "via": {"type": "integer", "minimum": 0}, "class": {"type": "string"}}),
            &["via", "class"],
        ),
        t(
            "remove_via_from_class",
            "Take a via (index) out of a via class.",
            json!({"document": doc, "via": {"type": "integer", "minimum": 0}, "class": {"type": "string"}}),
            &["via", "class"],
        ),
        t(
            "add_pad_to_class",
            "Add a pad of a component (designator and pad number) to a pad class.",
            json!({"document": doc, "component": {"type": "string", "description": "Designator, e.g. U1"}, "pad": {"type": "string", "description": "Pad number, e.g. 1"}, "class": {"type": "string"}}),
            &["component", "pad", "class"],
        ),
        t(
            "remove_pad_from_class",
            "Take a pad of a component (designator and pad number) out of a pad class.",
            json!({"document": doc, "component": {"type": "string"}, "pad": {"type": "string"}, "class": {"type": "string"}}),
            &["component", "pad", "class"],
        ),
        t(
            "add_layer_to_class",
            "Put a layer (name, e.g. \"Top Layer\") into a layer class.",
            json!({"document": doc, "layer": {"type": "string"}, "class": {"type": "string"}}),
            &["layer", "class"],
        ),
        t(
            "remove_layer_from_class",
            "Take a layer (name) out of a layer class.",
            json!({"document": doc, "layer": {"type": "string"}, "class": {"type": "string"}}),
            &["layer", "class"],
        ),
        t(
            "add_net_to_extra_class",
            "Add a net (by name) to an extra net class (a second class, besides its primary one). The primary class is not changed.",
            json!({"document": doc, "net": {"type": "string"}, "class": {"type": "string"}}),
            &["net", "class"],
        ),
        t(
            "remove_net_from_extra_class",
            "Take a net (by name) out of an extra net class. Its primary class stays.",
            json!({"document": doc, "net": {"type": "string"}, "class": {"type": "string"}}),
            &["net", "class"],
        ),
        t(
            "add_component_class",
            "Add a component class (a named group of components by designator, usable in rule scopes {\"component_class\": name} and rooms). Optional members are added at once; they must be on the board.",
            json!({"document": doc, "name": {"type": "string"}, "members": names.clone()}),
            &["name"],
        ),
        t(
            "remove_component_class",
            "Remove a component class. Rules scoped to it are kept but reported as problems by get_classes.",
            json!({"document": doc, "name": {"type": "string"}}),
            &["name"],
        ),
        t(
            "rename_component_class",
            "Rename a component class; the rule scopes that name it follow the new name.",
            json!({"document": doc, "name": {"type": "string"}, "new_name": {"type": "string"}}),
            &["name", "new_name"],
        ),
        t(
            "set_class_members",
            "Replace the members (designators) of a component class. Every designator must be on the board.",
            json!({"document": doc, "class": {"type": "string"}, "members": names}),
            &["class", "members"],
        ),
        t(
            "remove_from_class",
            "Remove designators from a component class (designators that are not members are ignored).",
            json!({"document": doc, "class": {"type": "string"}, "members": names}),
            &["class", "members"],
        ),
        t(
            "add_net_to_class",
            "Put a net (by name) in a net class. Its track width, clearance and via sizes then come from that class.",
            json!({"document": doc, "net": {"type": "string"}, "class": {"type": "string"}}),
            &["net", "class"],
        ),
        t(
            "rename_net_class",
            "Rename a net class; its nets and the rule scopes that name it follow. The Default class cannot be renamed.",
            json!({"document": doc, "name": {"type": "string"}, "new_name": {"type": "string"}}),
            &["name", "new_name"],
        ),
        t(
            "remove_net_class",
            "Remove a net class; its nets fall back to Default. Default cannot be removed.",
            json!({"document": doc, "name": {"type": "string"}}),
            &["name"],
        ),
        t(
            "room_from_class",
            "Create a room around the placed members of a component class: the bounding box of their courtyards grown by margin (mm, default 0.5), holding their footprints. Named after the class.",
            json!({"document": doc, "class": {"type": "string"}, "margin": {"type": "number", "description": "Margin in mm (default 0.5)"}}),
            &["class"],
        ),
    ]
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn req_text(a: &Value, k: &str) -> Result<String, String> {
    text_arg(a, k).map(str::to_string).ok_or_else(|| format!("'{k}' (text) is required"))
}

/// A list of text (designators or names); a missing list is empty.
fn list_arg(a: &Value, k: &str) -> Result<Vec<String>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(v) => v
            .as_array()
            .ok_or_else(|| format!("'{k}' (a list of text) is required"))?
            .iter()
            .map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("'{k}' must hold text only")))
            .collect(),
    }
}

/// The object class kind named by `kind` ("via", "pad" or "layer").
fn obj_kind_arg(a: &Value) -> Result<ClassKind, String> {
    match req_text(a, "kind")?.to_lowercase().as_str() {
        "via" => Ok(ClassKind::Via),
        "pad" => Ok(ClassKind::Pad),
        "layer" => Ok(ClassKind::Layer),
        other => Err(format!("Unknown kind '{other}'; use via, pad or layer")),
    }
}

/// A layer by name ("Top Layer", "Mid-Layer 1", ...).
fn layer_arg(a: &Value, k: &str) -> Result<Layer, String> {
    let s = req_text(a, k)?;
    Layer::from_name(&s).ok_or_else(|| format!("Unknown layer '{s}'"))
}

/// A via index (the number used by list_object_classes and get_board).
fn index_arg(a: &Value, k: &str) -> Result<usize, String> {
    a.get(k)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| format!("'{k}' (a via index) is required"))
}

impl WorkbenchApp {
    /// The PCB with this document id (read only).
    fn classes_pcb(&self, id: u64) -> Result<&Pcb, String> {
        match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => Ok(p),
            _ => Err("Not a PCB".into()),
        }
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_classes(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !TOOL_NAMES.contains(&tool) {
            return None;
        }
        Some(self.classes_call(tool, a))
    }

    fn classes_call(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "get_classes" => {
                let p = self.classes_pcb(id)?;
                let doc = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                let component_classes: Vec<Value> = p.component_classes.iter().map(|c| json!({"name": c.name, "members": c.members})).collect();
                let net_classes: Vec<Value> = p
                    .net_classes
                    .iter()
                    .map(|c| {
                        let nets: Vec<String> = p
                            .net_class_members(&c.name)
                            .into_iter()
                            .filter_map(|id| p.net(id))
                            .map(|n| n.name.clone())
                            .collect();
                        json!({
                            "name": c.name,
                            "track_width": c.track_width.mm64(),
                            "clearance": c.clearance.mm64(),
                            "nets": nets,
                        })
                    })
                    .collect();
                Ok(json!({
                    "document": doc,
                    "component_classes": component_classes,
                    "net_classes": net_classes,
                    "problems": p.class_problems(),
                }))
            }
            "list_object_classes" => {
                let p = self.classes_pcb(id)?;
                let classes: Vec<Value> = p
                    .object_classes
                    .iter()
                    .map(|c| {
                        let members: Vec<String> = match c.kind {
                            ClassKind::Via => p
                                .vias
                                .iter()
                                .enumerate()
                                .filter(|(_, v)| v.classes.contains(&c.name))
                                .map(|(i, _)| i.to_string())
                                .collect(),
                            ClassKind::Pad => p
                                .footprints
                                .iter()
                                .flat_map(|f| {
                                    f.pad_classes
                                        .iter()
                                        .filter(|(_, cs)| cs.contains(&c.name))
                                        .map(move |(pad, _)| format!("{}.{pad}", f.designator))
                                })
                                .collect(),
                            _ => c.layers.iter().map(|l| l.name()).collect(),
                        };
                        json!({"kind": c.kind.name().to_lowercase(), "name": c.name, "members": members})
                    })
                    .collect();
                Ok(json!({"object_classes": classes}))
            }
            "add_object_class" => {
                let kind = obj_kind_arg(a)?;
                let name = req_text(a, "name")?;
                self.mcp_edit_pcb(id, move |p| {
                    let name = p.add_object_class(kind, &name)?;
                    Ok(json!({"class": name, "kind": kind.name().to_lowercase()}))
                })
            }
            "rename_object_class" => {
                let kind = obj_kind_arg(a)?;
                let name = req_text(a, "name")?;
                let new_name = req_text(a, "new_name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.rename_object_class(kind, &name, &new_name)?;
                    Ok(json!({"renamed": name, "to": new_name}))
                })
            }
            "remove_object_class" => {
                let kind = obj_kind_arg(a)?;
                let name = req_text(a, "name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.remove_object_class(kind, &name)?;
                    Ok(json!({"removed": name}))
                })
            }
            "add_via_to_class" => {
                let via = index_arg(a, "via")?;
                let class = req_text(a, "class")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.add_via_to_class(via, &class)?;
                    Ok(json!({"via": via, "class": class}))
                })
            }
            "remove_via_from_class" => {
                let via = index_arg(a, "via")?;
                let class = req_text(a, "class")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.remove_via_from_class(via, &class)?;
                    Ok(json!({"via": via, "removed_from": class}))
                })
            }
            "add_pad_to_class" | "remove_pad_from_class" => {
                let component = req_text(a, "component")?;
                let pad = req_text(a, "pad")?;
                let class = req_text(a, "class")?;
                let add = tool == "add_pad_to_class";
                self.mcp_edit_pcb(id, move |p| {
                    let fp = p
                        .footprints
                        .iter()
                        .position(|f| f.designator == component)
                        .ok_or_else(|| format!("No component {component} on the board"))?;
                    if add {
                        p.add_pad_to_class(fp, &pad, &class)?;
                    } else {
                        p.remove_pad_from_class(fp, &pad, &class)?;
                    }
                    Ok(json!({"pad": format!("{component}.{pad}"), "class": class, "member": add}))
                })
            }
            "add_layer_to_class" | "remove_layer_from_class" => {
                let layer = layer_arg(a, "layer")?;
                let class = req_text(a, "class")?;
                let add = tool == "add_layer_to_class";
                self.mcp_edit_pcb(id, move |p| {
                    if add {
                        p.add_layer_to_class(layer, &class)?;
                    } else {
                        p.remove_layer_from_class(layer, &class)?;
                    }
                    Ok(json!({"layer": layer.name(), "class": class, "member": add}))
                })
            }
            "add_net_to_extra_class" | "remove_net_from_extra_class" => {
                let net = req_text(a, "net")?;
                let class = req_text(a, "class")?;
                let add = tool == "add_net_to_extra_class";
                self.mcp_edit_pcb(id, move |p| {
                    let nid = p.net_by_name(&net).ok_or_else(|| format!("No net called {net}"))?;
                    if add {
                        p.add_net_to_extra_class(nid, &class)?;
                    } else {
                        p.remove_net_from_extra_class(nid, &class)?;
                    }
                    Ok(json!({"net": net, "class": class, "member": add}))
                })
            }
            "add_component_class" => {
                let name = req_text(a, "name")?;
                let members = list_arg(a, "members")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.add_component_class(&name)?;
                    let added = if members.is_empty() { 0 } else { p.add_to_class(&name, &members)? };
                    Ok(json!({"class": name, "members_added": added}))
                })
            }
            "remove_component_class" => {
                let name = req_text(a, "name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.remove_component_class(&name)?;
                    Ok(json!({"removed": name}))
                })
            }
            "rename_component_class" => {
                let name = req_text(a, "name")?;
                let new_name = req_text(a, "new_name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.rename_component_class(&name, &new_name)?;
                    Ok(json!({"renamed": name, "to": new_name}))
                })
            }
            "set_class_members" => {
                let class = req_text(a, "class")?;
                if a.get("members").is_none() {
                    return Err("'members' (a list of designators) is required".into());
                }
                let members = list_arg(a, "members")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.set_class_members(&class, &members)?;
                    let count = p.component_class(&class).map_or(0, |c| c.members.len());
                    Ok(json!({"class": class, "members": count}))
                })
            }
            "remove_from_class" => {
                let class = req_text(a, "class")?;
                if a.get("members").is_none() {
                    return Err("'members' (a list of designators) is required".into());
                }
                let members = list_arg(a, "members")?;
                self.mcp_edit_pcb(id, move |p| {
                    let removed = p.remove_from_class(&class, &members)?;
                    Ok(json!({"class": class, "removed": removed}))
                })
            }
            "add_net_to_class" => {
                let net = req_text(a, "net")?;
                let class = req_text(a, "class")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.add_net_to_class(&net, &class)?;
                    Ok(json!({"net": net, "class": class}))
                })
            }
            "rename_net_class" => {
                let name = req_text(a, "name")?;
                let new_name = req_text(a, "new_name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.rename_net_class(&name, &new_name)?;
                    Ok(json!({"renamed": name, "to": new_name}))
                })
            }
            "remove_net_class" => {
                let name = req_text(a, "name")?;
                self.mcp_edit_pcb(id, move |p| {
                    p.remove_net_class(&name)?;
                    Ok(json!({"removed": name}))
                })
            }
            "room_from_class" => {
                let class = req_text(a, "class")?;
                let margin = match a.get("margin") {
                    None | Some(Value::Null) => 0.5,
                    Some(v) => v.as_f64().ok_or("'margin' must be a number of mm")?,
                };
                self.mcp_edit_pcb(id, move |p| {
                    let index = p.room_from_class(&class, margin)?;
                    let room = &p.rooms[index];
                    Ok(json!({"room": room.name, "index": index, "components": room.components.len()}))
                })
            }
            _ => Err(format!("Unknown classes tool '{tool}'")),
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
    fn list_arg_reads_text_lists() {
        let v = json!({"members": ["R1", "R2"], "bad": [1]});
        assert_eq!(list_arg(&v, "members").unwrap(), vec!["R1".to_string(), "R2".to_string()]);
        assert!(list_arg(&v, "missing").unwrap().is_empty());
        assert!(list_arg(&v, "bad").is_err());
    }
}
