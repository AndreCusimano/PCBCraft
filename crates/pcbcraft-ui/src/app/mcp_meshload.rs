//! MCP tools for 3D model loading. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "load_model_info",
        "description": "Read a 3D model file (STL, OBJ with its .mtl, or VRML 2.0/97 .wrl; gzip .wrl.gz is not supported) and report its meshes: count, triangles, bounds (in the file's units) and colours.",
        "inputSchema": {
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Path to the model file"}},
            "required": ["path"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_meshload(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "load_model_info" => Some(model_info(a)),
            _ => None,
        }
    }
}

/// Summary of a model file: mesh count, triangles, overall bounds and per-mesh colours.
fn model_info(a: &Value) -> Result<Value, String> {
    let path = a.get("path").and_then(Value::as_str).ok_or("'path' is required")?;
    let meshes = crate::mesh3d::load::load_file(std::path::Path::new(path))?;
    let triangles: usize = meshes.iter().map(|m| m.triangle_count()).sum();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for m in meshes.iter().filter(|m| !m.positions.is_empty()) {
        let (l, h) = m.bounds();
        for k in 0..3 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(h[k]);
        }
    }
    let bounds = if triangles == 0 { Value::Null } else { json!({"min": lo, "max": hi}) };
    let meshes_json: Vec<Value> = meshes.iter().map(|m| json!({"triangles": m.triangle_count(), "color": m.color})).collect();
    Ok(json!({
        "path": path,
        "meshes": meshes.len(),
        "triangles": triangles,
        "bounds": bounds,
        "colors": meshes.iter().map(|m| m.color).collect::<Vec<_>>(),
        "mesh_list": meshes_json,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_model_info_reports_binary_stl_cube() {
        let dir = std::env::temp_dir().join(format!("pcbcraft_meshload_mcp_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cube.stl");
        // Unit cube as 12 triangles (two per face), all with zero normals (computed on load).
        let tris: [[[f32; 3]; 3]; 12] = [
            [[0., 0., 0.], [1., 1., 0.], [1., 0., 0.]],
            [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.]],
            [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.]],
            [[0., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
            [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.]],
            [[0., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
            [[0., 1., 0.], [1., 1., 1.], [1., 1., 0.]],
            [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.]],
            [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.]],
            [[0., 0., 0.], [0., 1., 1.], [0., 1., 0.]],
            [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.]],
            [[1., 0., 0.], [1., 1., 1.], [1., 0., 1.]],
        ];
        let mut bytes = vec![0u8; 80];
        bytes.extend_from_slice(&12u32.to_le_bytes());
        for t in tris {
            for _ in 0..3 {
                bytes.extend_from_slice(&0f32.to_le_bytes());
            }
            for v in t {
                for c in v {
                    bytes.extend_from_slice(&c.to_le_bytes());
                }
            }
            bytes.extend_from_slice(&[0, 0]);
        }
        std::fs::write(&file, &bytes).unwrap();
        let info = model_info(&json!({"path": file.display().to_string()}));
        std::fs::remove_dir_all(&dir).ok();
        let info = info.unwrap();
        assert_eq!(info["meshes"], json!(1));
        assert_eq!(info["triangles"], json!(12));
        assert_eq!(info["bounds"]["min"], json!([0.0, 0.0, 0.0]));
        assert_eq!(info["bounds"]["max"], json!([1.0, 1.0, 1.0]));
        assert_eq!(info["colors"], json!([[180, 180, 180, 255]]));
    }

    #[test]
    fn load_model_info_requires_path() {
        assert!(model_info(&json!({})).is_err());
        assert!(model_info(&json!({"path": "/nonexistent/x.stl"})).is_err());
    }
}
