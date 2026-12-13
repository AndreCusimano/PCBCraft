//! MCP tools for collide: the 3D clearance check of a PCB (component bodies
//! closer than a gap, or overlapping) and the collisions of an assembly (component bodies of its
//! boards against the other items). Both are read only.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::drc::clearance3d;
use crate::project::assembly_ops as asm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "check_3d_clearance",
            "description": "Check the 3D bodies of the components of a PCB (G12): two components on the same side whose bodies are closer than 'min' mm, or overlap, are reported with their designators and the position of the gap. The bodies are the footprint model files when they load, else the procedural bodies. Reads only; the rule set is not changed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "min": {"type": "number", "minimum": 0, "description": "Smallest allowed gap between bodies, mm (0 = report overlaps only)"}
                },
                "required": ["min"]
            }
        }),
        json!({
            "name": "assembly_collisions",
            "description": "Check an assembly document (G12): the component bodies of its boards against its other items (enclosure, 3D models, other boards). Lists each pair closer than 'min' mm, or overlapping (distance 0), with the item names and the distance. Reads only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "assembly": {"description": "Assembly document id or name (default: the open assembly, else the first one)", "type": ["integer", "string"]},
                    "min": {"type": "number", "minimum": 0, "description": "Smallest allowed distance, mm (default 0 = overlaps only)"}
                },
                "required": []
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_collide(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "check_3d_clearance" => Some(self.mcp_check_3d_clearance(a)),
            "assembly_collisions" => Some(self.mcp_assembly_collisions(a)),
            _ => None,
        }
    }

    fn mcp_check_3d_clearance(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let min = a.get("min").and_then(Value::as_f64).ok_or("'min' (the gap in mm) is required")?;
        if !(min >= 0.0 && min.is_finite()) {
            return Err("'min' must be a number of mm, 0 or more".into());
        }
        let name = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_default();
        let pcb = match self.ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.id == id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => return Err("Not a PCB".into()),
        };
        let ctx = self.model_ctx();
        let found = clearance3d::check_components(pcb, Nm::from_mm(min), &ctx);
        let list: Vec<Value> = found
            .iter()
            .map(|v| {
                json!({
                    "message": v.message,
                    "x_mm": v.at[0].mm64(),
                    "y_mm": v.at[1].mm64(),
                    "layer": v.layer.map(|l| l.name()),
                })
            })
            .collect();
        Ok(json!({"document": name, "min_mm": min, "count": list.len(), "violations": list}))
    }

    fn mcp_assembly_collisions(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_collide_asm_find(a)?;
        let min = a.get("min").and_then(Value::as_f64).unwrap_or(0.0);
        if !(min >= 0.0 && min.is_finite()) {
            return Err("'min' must be a number of mm, 0 or more".into());
        }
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
        let st = self.states.get(&id).ok_or("The assembly has no scene")?;
        let found = clearance3d::assembly_collisions(&doc, &st.pcb.asm, min);
        let list: Vec<Value> = found.iter().map(|(x, y, d)| json!({"a": x, "b": y, "distance_mm": d})).collect();
        Ok(json!({"assembly": name, "min_mm": min, "count": list.len(), "collisions": list, "notes": st.pcb.asm.notes}))
    }

    /// The assembly named by 'assembly' (id or name), else the open one, else the first.
    fn mcp_collide_asm_find(&self, a: &Value) -> Result<u64, String> {
        let is_asm = |id: u64| asm::assembly(&self.ws, id).is_some();
        let all = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        if let Some(v) = a.get("assembly").filter(|v| !v.is_null()) {
            if let Some(n) = v.as_u64() {
                return if is_asm(n) { Ok(n) } else { Err(format!("No assembly with id {n}")) };
            }
            let q = v.as_str().ok_or("'assembly' is an id or a name")?;
            return all()
                .filter(|d| matches!(d.kind, DocKind::Assembly(_)))
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.name.split('.').next().is_some_and(|s| s.eq_ignore_ascii_case(q)))
                .map(|d| d.id)
                .ok_or_else(|| format!("No assembly called '{q}'"));
        }
        if let Some(id) = self.active.filter(|id| is_asm(*id)) {
            return Ok(id);
        }
        all()
            .find(|d| matches!(d.kind, DocKind::Assembly(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no assembly in the workspace; create one with create_assembly".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_names_are_the_two_collide_tools() {
        let names: Vec<String> = tools().iter().filter_map(|t| t["name"].as_str().map(String::from)).collect();
        assert_eq!(names, ["check_3d_clearance", "assembly_collisions"]);
    }
}
