//! MCP tools for the 3D view camera and picking: set the camera, fit it to the board, and pick
//! the component under a point of the 3D view. The camera is per PCB document and is not part of the
//! undo history.

use super::*;
use serde_json::{json, Value};

fn num_prop(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

fn cam_json(name: &str, cam: &crate::view3d::Camera) -> Value {
    json!({
        "document": name,
        "yaw": cam.yaw,
        "pitch": cam.pitch,
        "distance": cam.distance,
        "perspective": cam.perspective,
        "target": cam.target,
        "units": "mm",
    })
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = "PCB document name or id; defaults to the open PCB.";
    vec![
        json!({
            "name": "set_camera",
            "description": "Set the camera of the 3D view of a PCB: yaw (degrees around z), pitch (degrees above the board, clamped to -89..89), distance (mm from the target) and perspective (true) or orthographic. Omitted values keep their current setting.",
            "inputSchema": {"type": "object", "properties": {
                "document": {"type": "string", "description": doc},
                "yaw": num_prop("Degrees around the z axis."),
                "pitch": num_prop("Degrees above the board plane, -89..89."),
                "distance": num_prop("Distance from the target in mm."),
                "perspective": {"type": "boolean", "description": "Perspective (true) or orthographic (false)."}
            }, "required": []}
        }),
        json!({
            "name": "fit_camera",
            "description": "Fit the camera of the 3D view of a PCB to the whole board assembly (keeps yaw and pitch).",
            "inputSchema": {"type": "object", "properties": {"document": {"type": "string", "description": doc}}, "required": []}
        }),
        json!({
            "name": "pick_3d",
            "description": "Pick in the 3D view of a PCB at a viewport point. x and y are 0..1 from the top-left of the 3D view. Returns the component (designator) whose body is hit, selected as in the editor, and the name of the hit part (a body, or Board, copper or silk); designator is null when no component is hit.",
            "inputSchema": {"type": "object", "properties": {
                "document": {"type": "string", "description": doc},
                "x": num_prop("Horizontal position, 0 = left edge, 1 = right edge."),
                "y": num_prop("Vertical position, 0 = top edge, 1 = bottom edge.")
            }, "required": ["x", "y"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_view3d(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "set_camera" => (|| -> Result<Value, String> {
                let id = self.mcp_find_doc(a, Some(2))?;
                let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                let st = &mut self.state(id).pcb;
                let num = |k: &str| a.get(k).and_then(Value::as_f64).map(|v| v as f32);
                let (yaw, pitch, dist) = (num("yaw"), num("pitch"), num("distance"));
                let cam = &mut st.cam3d;
                cam.set(yaw.unwrap_or(cam.yaw), pitch.unwrap_or(cam.pitch), dist.unwrap_or(cam.distance));
                if let Some(p) = a.get("perspective").and_then(Value::as_bool) {
                    cam.perspective = p;
                }
                // A camera set here is kept: the editor does not fit it again.
                st.cam_inited = true;
                Ok(cam_json(&name, cam))
            })(),
            "fit_camera" => (|| -> Result<Value, String> {
                let id = self.mcp_find_doc(a, Some(2))?;
                self.state(id);
                let doc = find_doc(&self.ws, id).ok_or("No such document.")?;
                let DocKind::Pcb(pcb) = &doc.kind else {
                    return Err(format!("{} is not a PCB", doc.name));
                };
                let mctx = self.model_ctx();
                let st = self.states.get_mut(&id).ok_or("No document state.")?;
                let bounds = {
                    let mut s = st.pcb.scene3d.lock().map_err(|_| "The 3D scene is busy.")?;
                    s.sync(pcb, st.pcb.edit_gen, &mctx, st.pcb.body_vis);
                    s.board.bounds()
                };
                let (lo, hi) = bounds.ok_or("The board has no 3D meshes to fit.")?;
                st.pcb.cam3d.fit_bounds(lo, hi);
                st.pcb.cam_inited = true;
                Ok(cam_json(&doc.name, &st.pcb.cam3d))
            })(),
            "pick_3d" => (|| -> Result<Value, String> {
                let id = self.mcp_find_doc(a, Some(2))?;
                let coord = |k: &str| -> Result<f32, String> {
                    let v = a.get(k).and_then(Value::as_f64).ok_or(format!("'{k}' is required (0..1 in the 3D view)"))?;
                    if (0.0..=1.0).contains(&v) {
                        Ok(v as f32)
                    } else {
                        Err(format!("'{k}' must be between 0 and 1"))
                    }
                };
                let (x, y) = (coord("x")?, coord("y")?);
                self.state(id);
                let doc = find_doc(&self.ws, id).ok_or("No such document.")?;
                let DocKind::Pcb(pcb) = &doc.kind else {
                    return Err(format!("{} is not a PCB", doc.name));
                };
                let mctx = self.model_ctx();
                let st = self.states.get_mut(&id).ok_or("No document state.")?;
                let r = st.pcb.last_rect;
                let aspect = if r.height() > 0.0 { r.width() / r.height() } else { 1.0 };
                let hit = {
                    let mut s = st.pcb.scene3d.lock().map_err(|_| "The 3D scene is busy.")?;
                    s.sync(pcb, st.pcb.edit_gen, &mctx, st.pcb.body_vis);
                    s.pick_at(&st.pcb.cam3d, aspect, x, y)
                };
                let component = hit.clone().filter(|d| pcb.footprints.iter().any(|f| &f.designator == d));
                Ok(json!({"document": doc.name, "designator": component, "hit": hit}))
            })(),
            _ => return None,
        };
        Some(r)
    }
}
