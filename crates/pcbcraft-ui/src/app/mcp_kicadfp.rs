//! MCP tools for kicadfp: read a KiCad `.kicad_mod` footprint, and import footprints
//! into the general component library. Reading is in `interop/kicad/fp.rs`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::interop::kicad::fp;
use crate::interop::Imported;
use crate::model::FootprintDef;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "kicad_read_footprint",
            "Read a KiCad footprint file (.kicad_mod) and report what it converts to: name, description, pad and graphic counts, courtyard, 3D model paths, net ties and the conversion warnings. Nothing is saved.",
            json!({"path": {"type": "string", "description": "Path of a .kicad_mod file"}}),
            &["path"],
        ),
        t(
            "kicad_import_footprints",
            "Import KiCad footprints into the general component library (saved in Components.json). Give a .kicad_mod file or a .pretty folder. names limits the import to the footprints with those names (or file names). A footprint with the same name as one in the library replaces it. Returns what was imported, the warnings per footprint and any errors.",
            json!({
                "path": {"type": "string", "description": "A .kicad_mod file, or a .pretty folder of them"},
                "names": {"type": "array", "items": {"type": "string"}, "description": "Footprint names (or file names without extension) to import; all when omitted"}
            }),
            &["path"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadfp(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_read_footprint" => Some(read_tool(a)),
            "kicad_import_footprints" => Some(self.import_tool(a)),
            _ => None,
        }
    }

    fn import_tool(&mut self, a: &Value) -> Result<Value, String> {
        let path = arg_str(a, "path").ok_or("'path' is required")?;
        let names: Option<Vec<String>> = a
            .get("names")
            .and_then(Value::as_array)
            .map(|v| v.iter().filter_map(|n| n.as_str().map(str::to_string)).collect());
        let files = footprint_files(Path::new(path))?;

        let mut found: Vec<FootprintDef> = vec![];
        let mut matched: Vec<String> = vec![];
        let mut warnings = serde_json::Map::new();
        let mut errors = vec![];
        for f in &files {
            let stem = file_stem(f);
            let text = match std::fs::read_to_string(f) {
                Ok(t) => t,
                Err(e) => {
                    errors.push(format!("{}: {e}", f.display()));
                    continue;
                }
            };
            let imp: Imported<FootprintDef> = match fp::read(&text, &stem) {
                Ok(imp) => imp,
                Err(e) => {
                    errors.push(format!("{}: {e}", f.display()));
                    continue;
                }
            };
            let wanted = |n: &str| n == imp.value.name || n == stem;
            if let Some(ns) = &names {
                if !ns.iter().any(|n| wanted(n)) {
                    continue;
                }
                matched.extend(ns.iter().filter(|n| wanted(n)).cloned());
            }
            if !imp.warnings.is_empty() {
                warnings.insert(imp.value.name.clone(), json!(imp.warnings));
            }
            found.push(imp.value);
        }

        let mut imported = vec![];
        for d in found {
            let name = d.name.clone();
            match self.lib.footprints.iter().position(|x| x.name == name) {
                Some(i) => self.lib.footprints[i] = d,
                None => self.lib.footprints.push(d),
            }
            imported.push(name);
        }
        if !imported.is_empty() {
            self.lib.save()?;
        }
        let not_found: Vec<String> = names.unwrap_or_default().into_iter().filter(|n| !matched.contains(n)).collect();
        Ok(json!({
            "imported": imported,
            "not_found": not_found,
            "warnings": warnings,
            "errors": errors,
            "library": self.lib.file().display().to_string(),
        }))
    }
}

fn read_tool(a: &Value) -> Result<Value, String> {
    let path = arg_str(a, "path").ok_or("'path' is required")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {path}: {e}"))?;
    let imp = fp::read(&text, &file_stem(Path::new(path)))?;
    let d = &imp.value;
    let mm = |p: [crate::units::Nm; 2]| [p[0].mm64(), p[1].mm64()];
    Ok(json!({
        "name": d.name,
        "description": d.description,
        "prefix": d.prefix,
        "pads": d.pads.iter().map(|p| p.number.clone()).collect::<Vec<_>>(),
        "npth": d.npth.len(),
        "graphics": d.graphics.len(),
        "courtyard_mm": [mm(d.courtyard[0]), mm(d.courtyard[1])],
        "net_ties": d.net_ties,
        "models": d.models.iter().map(|m| m.path.clone()).collect::<Vec<_>>(),
        "warnings": imp.warnings,
    }))
}

/// The `.kicad_mod` files named by `p`: the file itself, or every one in a folder (sorted).
fn footprint_files(p: &Path) -> Result<Vec<PathBuf>, String> {
    if p.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)
            .map_err(|e| format!("Couldn't read {}: {e}", p.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| f.extension().is_some_and(|x| x == "kicad_mod"))
            .collect();
        v.sort();
        if v.is_empty() {
            return Err(format!("no .kicad_mod files in {}", p.display()));
        }
        Ok(v)
    } else if p.is_file() {
        Ok(vec![p.to_path_buf()])
    } else {
        Err(format!("{} not found", p.display()))
    }
}

fn file_stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
}
