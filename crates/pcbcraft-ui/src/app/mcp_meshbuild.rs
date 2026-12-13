//! MCP tools for 3D board/assembly meshes: a listing of the meshes of a PCB and a binary STL
//! export of the whole assembly (board, copper, silkscreen and component bodies, in mm).

use super::*;
use crate::mesh3d::{build, Mesh};
use serde_json::{json, Value};

fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn str_prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = "PCB document name or id; defaults to the open PCB.";
    vec![
        json!({
            "name": "get_assembly_info",
            "description": "Meshes of a PCB's 3D assembly: the board, copper and silkscreen slabs and each component body, with kind, triangle count and bounds (mm; x = board x, y = -board y, z up, board top at z = 0).",
            "inputSchema": {"type": "object", "properties": {"document": str_prop(doc)}, "required": []}
        }),
        json!({
            "name": "export_stl",
            "description": "Write the whole 3D assembly of a PCB as one binary STL file (mm; x = board x, y = -board y, z up, board top at z = 0).",
            "inputSchema": {"type": "object", "properties": {"document": str_prop(doc), "path": str_prop("File to write, e.g. /Users/me/Desktop/board.stl.")}, "required": ["path"]}
        }),
    ]
}

/// Binary STL of several meshes: 80-byte header, triangle count, then per triangle the normal, the
/// three corners (little-endian f32) and a zero attribute word. Each triangle takes the normal of
/// its first corner (the meshes are flat shaded).
pub fn stl_bytes(meshes: &[Mesh]) -> Vec<u8> {
    let count: usize = meshes.iter().map(|m| m.triangle_count()).sum();
    let mut out = Vec::with_capacity(84 + 50 * count);
    let mut header = [0u8; 80];
    let tag = b"PCBCraft assembly (binary STL, mm)";
    header[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(count as u32).to_le_bytes());
    let put = |out: &mut Vec<u8>, v: [f32; 3]| v.iter().for_each(|c| out.extend_from_slice(&c.to_le_bytes()));
    for m in meshes {
        for t in m.indices.chunks(3).filter(|t| t.len() == 3) {
            let (i0, i1, i2) = (t[0] as usize, t[1] as usize, t[2] as usize);
            put(&mut out, m.normals[i0]);
            put(&mut out, m.positions[i0]);
            put(&mut out, m.positions[i1]);
            put(&mut out, m.positions[i2]);
            out.extend_from_slice(&0u16.to_le_bytes());
        }
    }
    out
}

impl WorkbenchApp {
    /// The PCB a mesh tool works on: the named document (name, file stem or id), else the open PCB,
    /// else the first PCB in the workspace.
    fn mesh_pcb_doc(&self, a: &Value) -> Result<&Document, String> {
        let docs = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
        if let Some(q) = arg_text(a, "document") {
            let d = docs()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| docs().find(|d| stem(&d.name).eq_ignore_ascii_case(q)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if is_pcb(d) { Ok(d) } else { Err(format!("{} is not a PCB", d.name)) };
        }
        self.active
            .and_then(|id| docs().find(|d| d.id == id))
            .filter(|d| is_pcb(d))
            .or_else(|| docs().find(|d| is_pcb(d)))
            .ok_or_else(|| "There is no PCB in the workspace yet; create one with create_document".to_string())
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_meshbuild(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "get_assembly_info" => self.mesh_pcb_doc(a).map(|d| {
                let DocKind::Pcb(pcb) = &d.kind else {
                    unreachable!("mesh_pcb_doc returns PCBs only")
                };
                let parts = build::assembly_named(pcb);
                let total: usize = parts.iter().map(|p| p.mesh.triangle_count()).sum();
                let meshes: Vec<Value> = parts
                    .iter()
                    .map(|p| {
                        let (lo, hi) = p.mesh.bounds();
                        json!({
                            "name": p.name,
                            "kind": p.kind,
                            "triangles": p.mesh.triangle_count(),
                            "min": lo.map(|v| (v as f64 * 1e4).round() / 1e4),
                            "max": hi.map(|v| (v as f64 * 1e4).round() / 1e4),
                        })
                    })
                    .collect();
                json!({"document": d.name, "units": "mm", "triangles": total, "meshes": meshes})
            }),
            "export_stl" => (|| {
                let path = arg_text(a, "path").ok_or("'path' is required (the file to write)")?;
                let d = self.mesh_pcb_doc(a)?;
                let DocKind::Pcb(pcb) = &d.kind else {
                    unreachable!("mesh_pcb_doc returns PCBs only")
                };
                let meshes = build::assembly(pcb);
                let bytes = stl_bytes(&meshes);
                std::fs::write(path, &bytes).map_err(|e| format!("Could not write {path}: {e}"))?;
                let triangles: usize = meshes.iter().map(|m| m.triangle_count()).sum();
                Ok(json!({"document": d.name, "written": path, "triangles": triangles, "bytes": bytes.len()}))
            })(),
            _ => return None,
        };
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_stl_has_the_standard_size_and_one_record_per_triangle() {
        let demo = crate::model::demo_pcb();
        let meshes = build::assembly(&demo);
        let count: usize = meshes.iter().map(|m| m.triangle_count()).sum();
        let bytes = stl_bytes(&meshes);
        assert_eq!(bytes.len(), 84 + 50 * count);
        assert_eq!(u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize, count);
    }

    #[test]
    fn stl_record_holds_the_first_corner_and_its_normal() {
        let m = Mesh {
            positions: vec![[1.0, 2.0, 3.0], [4.0, 2.0, 3.0], [1.0, 5.0, 3.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            color: [0, 0, 0, 255],
        };
        let bytes = stl_bytes(&[m]);
        assert_eq!(bytes.len(), 134);
        let f = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
        assert_eq!(f(84 + 8), 1.0); // normal z
        assert_eq!(f(84 + 12), 1.0); // first corner x
        assert_eq!(f(84 + 36), 1.0); // third corner x
        assert_eq!(f(84 + 40), 5.0); // third corner y
    }
}
