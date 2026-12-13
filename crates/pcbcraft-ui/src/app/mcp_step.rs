//! MCP tools for STEP export: `export_step` writes the assembly of a PCB as an ISO 10303-21
//! file of faceted bodies (see `output::step`). If a STEP reader is on this machine (FreeCAD's
//! `freecadcmd`), the file is also loaded with it and the result reported.

use super::*;
use serde_json::{json, Value};
use std::process::Command;

pub(super) fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The export tool moved to `mcp_stepout.rs`; this area has no tools of its own now.
pub(super) fn tools() -> Vec<Value> {
    vec![]
}

/// The STEP reader found on the PATH, if any.
pub(super) fn step_reader() -> Option<&'static str> {
    ["freecadcmd", "FreeCADCmd"]
        .into_iter()
        .find(|bin| Command::new("which").arg(bin).output().map(|o| o.status.success()).unwrap_or(false))
}

/// Loads the file with FreeCAD's Part module and reports the face count and validity. The path
/// goes through an environment variable so quotes in it cannot break the script.
pub(super) fn load_with_reader(bin: &str, path: &str) -> Value {
    let script = "import os, Part; s = Part.read(os.environ['PCBCRAFT_STEP']); \
                  print('PCBCRAFT_STEP_OK', len(s.Faces), s.isValid())";
    let out = Command::new(bin).arg("-c").arg(script).env("PCBCRAFT_STEP", path).output();
    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            match stdout.lines().find(|l| l.contains("PCBCRAFT_STEP_OK")) {
                Some(line) => {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    json!({"reader": bin, "loaded": true, "faces": parts.get(1), "valid": parts.get(2) == Some(&"True")})
                }
                None => json!({
                    "reader": bin,
                    "loaded": false,
                    "error": String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("no output").to_string()
                }),
            }
        }
        Err(e) => json!({"reader": bin, "loaded": false, "error": e.to_string()}),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours (none now).
    pub(super) fn call_step(&mut self, _tool: &str, _a: &Value) -> Option<Result<Value, String>> {
        None
    }
}
