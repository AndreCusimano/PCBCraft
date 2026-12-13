//! MCP tools for stepin (G1-G3: STEP reading). Add tool schemas to `tools()` and handle them in `call_stepin`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::step::p21;
use crate::project::assembly_ops::base_dir;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let mut v: Vec<Value> = vec![
        // ---- G1 (STEP reader, p21): begin ----
        json!({
            "name": "step_info",
            "description": "Read a STEP (ISO 10303-21) file and report what it holds: its schemas, the number of instances, the most frequent entity names (first 20), the length unit in mm, the number of colours, and the parse time. A relative path is taken from the project folder.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Path of the .step or .stp file"}},
                "required": ["path"]
            }
        }),
        // ---- G1: end ----
    ];
    v.extend(g2_tools());
    v
}

// ---- G1 (STEP reader, p21): begin ----
/// `step_info`: reads the file and summarises its header and data section.
fn step_info(a: &Value, base: &Path) -> Result<Value, String> {
    let raw = a.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let raw = raw.ok_or("'path' is required")?;
    let path = if Path::new(raw).is_absolute() { PathBuf::from(raw) } else { base.join(raw) };
    let t0 = Instant::now();
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let file = p21::parse(&p21::decode_text(&bytes))?;

    let mut hist: HashMap<String, usize> = HashMap::new();
    for e in file.entities.values() {
        let key = e.parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("+");
        *hist.entry(key).or_default() += 1;
    }
    let mut top: Vec<(String, usize)> = hist.into_iter().collect();
    top.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
    top.truncate(20);

    let scale = p21::unit_scale_to_mm(&file);
    let colours = p21::colours(&file).len();
    Ok(json!({
        "path": path.display().to_string(),
        "bytes": bytes.len(),
        "schemas": file.schemas,
        "entities": file.entities.len(),
        "top_entities": top.iter().map(|(n, c)| json!({"name": n, "count": c})).collect::<Vec<_>>(),
        "length_unit_to_mm": scale,
        "colours": colours,
        "time_ms": t0.elapsed().as_secs_f64() * 1000.0,
    }))
}
// ---- G1: end ----

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_stepin(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            // ---- G1 (STEP reader, p21): begin ----
            "step_info" => {
                let base = base_dir(self.ws_path.as_deref());
                Some(step_info(a, &base))
            }
            // ---- G1: end ----
            _ => g2_call(tool, a),
        }
    }
}

// ---------------------------------------------------------------- G2: tessellation report (step_mesh_report)

fn g2_tools() -> Vec<Value> {
    vec![json!({
        "name": "step_mesh_report",
        "description": "Read a STEP file (B-rep solids and shells, assembly placements, colours) and tessellate it: meshes (one per colour), triangles, bounds in mm, colours and the warnings (faces skipped by surface type, missing length unit).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path to the .step / .stp file"},
                "tol_mm": {"type": "number", "description": "Chordal tolerance in mm (default 0.01)"}
            },
            "required": ["path"]
        }
    })]
}

fn g2_call(tool: &str, a: &Value) -> Option<Result<Value, String>> {
    match tool {
        "step_mesh_report" => Some(step_mesh_report(a)),
        _ => None,
    }
}

/// Tessellates a STEP file and summarises it: mesh count, triangles, bounds (mm), colours, warnings.
fn step_mesh_report(a: &Value) -> Result<Value, String> {
    let path = a.get("path").and_then(Value::as_str).ok_or("'path' is required")?;
    let tol = a.get("tol_mm").and_then(Value::as_f64).unwrap_or(0.01);
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let imp = crate::interop::step::load(&text, tol)?;
    let meshes = &imp.value;
    let triangles: usize = meshes.iter().map(|m| m.triangle_count()).sum();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for m in meshes.iter().filter(|m| m.triangle_count() > 0) {
        let (l, h) = m.bounds();
        for k in 0..3 {
            lo[k] = lo[k].min(l[k]);
            hi[k] = hi[k].max(h[k]);
        }
    }
    let bounds = if triangles == 0 { Value::Null } else { json!({"min": lo, "max": hi}) };
    Ok(json!({
        "path": path,
        "tolerance_mm": tol,
        "meshes": meshes.len(),
        "triangles": triangles,
        "bounds_mm": bounds,
        "colors": meshes.iter().map(|m| m.color).collect::<Vec<_>>(),
        "warnings": imp.warnings,
    }))
}

#[cfg(test)]
mod g2_tests {
    use super::*;

    #[test]
    fn step_mesh_report_needs_a_path_and_a_readable_file() {
        assert!(g2_call("step_mesh_report", &json!({})).unwrap().is_err());
        let missing = std::env::temp_dir().join("pcbcraft_stepin_g2_no_such_file.step");
        let e = g2_call("step_mesh_report", &json!({"path": missing.display().to_string()}))
            .unwrap()
            .unwrap_err();
        assert!(e.contains("cannot read"), "{e}");
        assert!(g2_call("not_a_step_tool", &json!({})).is_none());
    }
}
