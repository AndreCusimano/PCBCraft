//! MCP tools for assembly: create an assembly document, add, change and remove its
//! items, and read it back with its combined 3D bounds. Edits go through the undo history.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::project::assembly_ops as asm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let vec3 = |what: &str| json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": what});
    vec![
        json!({
            "name": "create_assembly",
            "description": "Create an assembly document in a project (E11): the 3D view (board view 1) of the project's board together with other boards, 3D models and other projects, each placed by an offset and rotation. Starts with the project's first board unless 'board' is given.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "name": {"type": "string", "description": "Document name (default: '<project>.AsmDoc')"},
                "board": {"description": "Board document id or name for the first item", "type": ["integer", "string"]}
            }}
        }),
        json!({
            "name": "add_assembly_item",
            "description": "Add an item to an assembly: a board of the workspace ('board'), a 3D model file ('model': .stl, .obj, .wrl; .step/.stp are read as B-rep (interop::step)), or the first board of another project file ('project', shown in 3D only). Offsets are in mm from the board origin, rotations in degrees about x, y, z (applied x, then y, then z).",
            "inputSchema": {"type": "object", "properties": {
                "assembly": {"description": "Assembly document id or name (default: the open assembly, else the first one)", "type": ["integer", "string"]},
                "board": {"description": "Board document id or name", "type": ["integer", "string"]},
                "model": {"type": "string", "description": "3D model file path"},
                "project": {"type": "string", "description": "Project file path (saved workspace JSON)"},
                "name": {"type": "string", "description": "Item name (default: the file or board name)"},
                "offset_mm": vec3("Offset x, y, z in mm"),
                "rot_deg": vec3("Rotation about x, y, z in degrees"),
                "visible": {"type": "boolean"}
            }}
        }),
        json!({
            "name": "set_assembly_item",
            "description": "Change an item of an assembly: its name, offset, rotation or visibility. Only the given fields change.",
            "inputSchema": {"type": "object", "properties": {
                "assembly": {"description": "Assembly document id or name", "type": ["integer", "string"]},
                "item": {"type": "integer", "description": "Item index (see get_assembly)"},
                "name": {"type": "string"},
                "offset_mm": vec3("Offset x, y, z in mm"),
                "rot_deg": vec3("Rotation about x, y, z in degrees"),
                "visible": {"type": "boolean"}
            }, "required": ["item"]}
        }),
        json!({
            "name": "remove_assembly_item",
            "description": "Remove an item from an assembly (the boards and files themselves are not touched).",
            "inputSchema": {"type": "object", "properties": {
                "assembly": {"description": "Assembly document id or name", "type": ["integer", "string"]},
                "item": {"type": "integer", "description": "Item index (see get_assembly)"}
            }, "required": ["item"]}
        }),
        json!({
            "name": "get_assembly",
            "description": "Read an assembly document: its items (index, name, source, offset, rotation, visibility), the combined 3D bounds in mm and the notes of the last build (missing files, STEP placeholders).",
            "inputSchema": {"type": "object", "properties": {
                "assembly": {"description": "Assembly document id or name (default: the open assembly, else the first one)", "type": ["integer", "string"]}
            }}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_assembly(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "create_assembly" => Some(self.mcp_asm_create(a)),
            "add_assembly_item" => Some(self.mcp_asm_add(a)),
            "set_assembly_item" => Some(self.mcp_asm_set(a)),
            "remove_assembly_item" => Some(self.mcp_asm_remove(a)),
            "get_assembly" => Some(self.mcp_asm_get(a)),
            _ => None,
        }
    }

    /// The assembly a tool means: by id or name, else the open one, else the first in the workspace.
    fn mcp_asm_find(&self, a: &Value) -> Result<u64, String> {
        let is_asm = |id: u64| asm::assembly(&self.ws, id).is_some();
        if let Some(v) = a.get("assembly").filter(|v| !v.is_null()) {
            if let Some(n) = v.as_u64() {
                return if is_asm(n) { Ok(n) } else { Err(format!("No assembly with id {n}")) };
            }
            let q = v.as_str().ok_or("'assembly' is an id or a name")?;
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            return all
                .filter(|d| matches!(d.kind, DocKind::Assembly(_)))
                .find(|d| d.name.eq_ignore_ascii_case(q) || stem(&d.name).eq_ignore_ascii_case(q))
                .map(|d| d.id)
                .ok_or_else(|| format!("No assembly called '{q}'"));
        }
        if let Some(id) = self.active.filter(|id| is_asm(*id)) {
            return Ok(id);
        }
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Assembly(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no assembly in the workspace; create one with create_assembly".into())
    }

    /// A board given by id or name.
    fn mcp_asm_board(&self, v: &Value) -> Result<u64, String> {
        if let Some(n) = v.as_u64() {
            return if asm::boards(&self.ws).iter().any(|(id, _)| *id == n) {
                Ok(n)
            } else {
                Err(format!("Document {n} is not a board"))
            };
        }
        let q = v.as_str().ok_or("'board' is a board id or name")?;
        self.mcp_find_doc(&json!({"document": q}), Some(2))
    }

    /// Runs `f` on a copy of the assembly and stores the copy as one undo step when `f` succeeds.
    fn mcp_asm_edit(&mut self, id: u64, f: impl FnOnce(&mut Assembly, &Workspace) -> Result<Value, String>) -> Result<Value, String> {
        let before = asm::assembly(&self.ws, id).cloned().ok_or("Not an assembly")?;
        let mut draft = before.clone();
        let out = f(&mut draft, &self.ws)?;
        if let Some(Document {
            kind: DocKind::Assembly(a), ..
        }) = self.ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()).find(|d| d.id == id)
        {
            **a = draft;
        }
        let ds = self.state(id);
        ds.modified = true;
        ds.pcb.asm.push_step(before);
        Ok(out)
    }

    fn mcp_asm_create(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let board = match a.get("board").filter(|v| !v.is_null()) {
            Some(v) => Some(self.mcp_asm_board(v)?),
            None => None,
        };
        let id = asm::create_assembly(&mut self.ws, pi, name, board)?;
        self.state(id).modified = true;
        let doc = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        Ok(json!({"id": id, "name": doc, "items": asm::assembly(&self.ws, id).map_or(0, |a| a.items.len())}))
    }

    fn mcp_asm_add(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_asm_find(a)?;
        let source = if let Some(v) = a.get("board") {
            AssemblySource::Board { doc: self.mcp_asm_board(v)? }
        } else if let Some(p) = a.get("model").and_then(Value::as_str) {
            AssemblySource::Model { path: p.to_string() }
        } else if let Some(p) = a.get("project").and_then(Value::as_str) {
            AssemblySource::Project { path: p.to_string() }
        } else {
            return Err("Give one of 'board', 'model' or 'project'".into());
        };
        let name = a.get("name").and_then(Value::as_str).map(str::to_string);
        let (off, rot) = (arg_vec3(a, "offset_mm")?, arg_vec3(a, "rot_deg")?);
        let visible = a.get("visible").and_then(Value::as_bool).unwrap_or(true);
        self.mcp_asm_edit(id, |asm_doc, ws| {
            let name = name.unwrap_or_else(|| asm::default_name(ws, &source));
            let mut item = asm::new_item(name, source);
            if let Some(o) = off {
                item.offset = o.map(Nm::from_mm);
            }
            if let Some(r) = rot {
                item.rot_deg = r.map(|v| v as f32);
            }
            item.visible = visible;
            let index = asm::add_item(asm_doc, item);
            Ok(json!({"assembly": id, "item": index}))
        })
    }

    fn mcp_asm_set(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_asm_find(a)?;
        let i = a.get("item").and_then(Value::as_u64).ok_or("'item' is the item index")? as usize;
        let edit = asm::ItemEdit {
            name: a.get("name").and_then(Value::as_str).map(str::to_string),
            offset: arg_vec3(a, "offset_mm")?.map(|o| o.map(Nm::from_mm)),
            rot_deg: arg_vec3(a, "rot_deg")?.map(|r| r.map(|v| v as f32)),
            visible: a.get("visible").and_then(Value::as_bool),
        };
        self.mcp_asm_edit(id, |asm_doc, _| {
            asm::set_item(asm_doc, i, edit)?;
            Ok(json!({"assembly": id, "item": i}))
        })
    }

    fn mcp_asm_remove(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_asm_find(a)?;
        let i = a.get("item").and_then(Value::as_u64).ok_or("'item' is the item index")? as usize;
        self.mcp_asm_edit(id, |asm_doc, _| {
            let gone = asm::remove_item(asm_doc, i)?;
            Ok(json!({"assembly": id, "removed": gone.name}))
        })
    }

    fn mcp_asm_get(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_asm_find(a)?;
        self.asm_refresh_wait(id);
        let doc = asm::assembly(&self.ws, id).cloned().ok_or("Not an assembly")?;
        let name = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let items: Vec<Value> = doc
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let (kind, target) = match &it.source {
                    AssemblySource::Board { doc } => ("board", json!(doc)),
                    AssemblySource::Model { path } => ("model", json!(path)),
                    AssemblySource::Project { path } => ("project", json!(path)),
                };
                json!({
                    "index": i,
                    "name": it.name,
                    "source": kind,
                    "target": target,
                    "offset_mm": it.offset.map(|o| o.mm64()),
                    "rot_deg": it.rot_deg,
                    "visible": it.visible,
                })
            })
            .collect();
        let st = self.states.get(&id);
        let bounds = st.and_then(|s| s.pcb.asm.bounds()).map(|(lo, hi)| json!({"min": lo, "max": hi}));
        let notes: Vec<String> = st.map(|s| s.pcb.asm.notes.clone()).unwrap_or_default();
        Ok(json!({"id": id, "name": name, "items": items, "bounds_mm": bounds, "notes": notes}))
    }
}

/// Document name without its extension.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// Three numbers from a tool argument; None when the argument is absent.
fn arg_vec3(a: &Value, key: &str) -> Result<Option<[f64; 3]>, String> {
    let Some(v) = a.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let arr = v.as_array().filter(|x| x.len() == 3).ok_or_else(|| format!("'{key}' takes three numbers"))?;
    let mut out = [0.0; 3];
    for (o, x) in out.iter_mut().zip(arr) {
        *o = x.as_f64().ok_or_else(|| format!("'{key}' takes three numbers"))?;
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_numbers_or_nothing() {
        assert_eq!(arg_vec3(&json!({}), "offset_mm").unwrap(), None);
        assert_eq!(arg_vec3(&json!({"offset_mm": [1, 2.5, -3]}), "offset_mm").unwrap(), Some([1.0, 2.5, -3.0]));
        assert!(arg_vec3(&json!({"offset_mm": [1, 2]}), "offset_mm").is_err());
        assert!(arg_vec3(&json!({"offset_mm": ["a", 2, 3]}), "offset_mm").is_err());
    }

    #[test]
    fn the_tool_names_are_the_five_assembly_tools() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(
            names,
            [
                "create_assembly",
                "add_assembly_item",
                "set_assembly_item",
                "remove_assembly_item",
                "get_assembly"
            ]
        );
    }
}
