//! MCP tools for kicadsym: read a KiCad `.kicad_sym` library and import some of its
//! symbols into the local component library. Parsing lives in `interop/kicad/sym.rs`.

use super::*;
use crate::interop::kicad::sym;
use crate::library_ops;
use serde_json::{json, Value};
use std::collections::BTreeMap;

type R = Result<Value, String>;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let path = json!({"type": "string", "description": "Path to a .kicad_sym file, e.g. /Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols/Device.kicad_sym"});
    vec![
        json!({
            "name": "kicad_read_symbols",
            "description": "Read a KiCad symbol library (.kicad_sym) without changing anything: each symbol's name, description, unit count, pin and graphic counts, power style and Footprint property, plus the warnings (unsupported objects, approximations) grouped by kind.",
            "inputSchema": {"type": "object", "properties": {"path": path}, "required": ["path"]}
        }),
        json!({
            "name": "kicad_import_symbols",
            "description": "Import symbols from a KiCad symbol library (.kicad_sym) into the local component library and save it. Give the symbol names to import (all when omitted). Existing library symbols with the same name are skipped unless replace is true. Footprints and datasheets are not stored: a symbol only holds its drawing and pins.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": path,
                    "names": {"type": "array", "items": {"type": "string"}, "description": "Symbol names to import; all symbols when omitted or empty"},
                    "replace": {"type": "boolean", "description": "Replace library symbols with the same name (default false)"}
                },
                "required": ["path"]
            }
        }),
    ]
}

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Reads the file and its symbols; warnings of the whole file come back with them.
fn read_file(path: &str) -> Result<crate::interop::Imported<Vec<sym::SymEntry>>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    sym::read_lib_entries(&text).map_err(|e| format!("{path}: {e}"))
}

/// Warnings counted by their kind (the word before the first colon).
fn kinds(warnings: &[String]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for w in warnings {
        *m.entry(w.split(':').next().unwrap_or("?").to_string()).or_default() += 1;
    }
    m
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadsym(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "kicad_read_symbols" => self.kicadsym_read(a),
            "kicad_import_symbols" => self.kicadsym_import(a),
            _ => return None,
        })
    }

    fn kicadsym_read(&mut self, a: &Value) -> R {
        let path = arg_str(a, "path").ok_or("path is required")?;
        let imp = read_file(path)?;
        let symbols: Vec<Value> = imp
            .value
            .iter()
            .map(|e| {
                let d = &e.def;
                json!({
                    "name": d.name,
                    "description": d.description,
                    "prefix": d.prefix,
                    "default_value": d.default_value,
                    "parts": d.parts,
                    "pins": d.pins.len(),
                    "graphics": d.graphics.len(),
                    "power": d.power.map(|p| format!("{p:?}")),
                    "footprint": e.footprint(),
                })
            })
            .collect();
        Ok(json!({
            "file": path,
            "symbol_count": symbols.len(),
            "symbols": symbols,
            "warning_kinds": kinds(&imp.warnings),
            "warnings": imp.warnings,
        }))
    }

    fn kicadsym_import(&mut self, a: &Value) -> R {
        let path = arg_str(a, "path").ok_or("path is required")?;
        let replace = a.get("replace").and_then(Value::as_bool).unwrap_or(false);
        let wanted: Vec<String> = a
            .get("names")
            .and_then(Value::as_array)
            .map(|v| v.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let imp = read_file(path)?;
        let missing: Vec<&String> = wanted.iter().filter(|n| !imp.value.iter().any(|e| &e.def.name == *n)).collect();
        if !missing.is_empty() {
            // Nothing is imported when a name is wrong: the caller fixes the list and retries.
            return Err(format!(
                "no symbol called {} in {path}",
                missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        let symbols: Vec<_> = imp
            .value
            .iter()
            .filter(|e| wanted.is_empty() || wanted.contains(&e.def.name))
            .map(|e| e.def.clone())
            .collect();
        let imported: Vec<String> = symbols.iter().map(|s| s.name.clone()).collect();
        let (added, replaced, skipped) = library_ops::merge_into_library(&mut self.lib, symbols, vec![], vec![], replace);
        self.lib.save()?;
        Ok(json!({
            "file": path,
            "imported": imported,
            "added": added,
            "replaced": replaced,
            "skipped": skipped,
            "warning_kinds": kinds(&imp.warnings),
            "warnings": imp.warnings,
            "library": self.lib.file().display().to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;

    const FIXTURE: &str = r#"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "Res" (pin_numbers (hide yes)) (pin_names (offset 0))
    (property "Reference" "R?" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (property "Value" "Res" (at 0 0 0) (effects (font (size 1.27 1.27))))
    (symbol "Res_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "Res_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27))))))
  )
  (symbol "Cap" (property "Reference" "C" (at 0 0 0) (effects (font (size 1.27 1.27)))) (symbol "Cap_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))))"#;

    fn lib_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("pcbcraft-kicadsym-{tag}-{}", std::process::id()))
    }

    #[test]
    fn read_lists_symbols_and_counts() {
        let dir = lib_dir("read");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fixture.kicad_sym");
        std::fs::write(&file, FIXTURE).unwrap();
        let mut app = WorkbenchApp::new_headless();
        let v = app.mcp_call("kicad_read_symbols", &json!({"path": file.display().to_string()})).unwrap();
        assert_eq!(v["symbol_count"], 2);
        assert_eq!(v["symbols"][0]["name"], "Res");
        assert_eq!(v["symbols"][0]["pins"], 2);
        assert_eq!(v["symbols"][0]["prefix"], "R");
        assert!(app
            .mcp_call("kicad_read_symbols", &json!({"path": dir.join("missing.kicad_sym").display().to_string()}))
            .is_err());
    }

    #[test]
    fn import_adds_saves_and_respects_replace() {
        let dir = lib_dir("import");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fixture.kicad_sym");
        std::fs::write(&file, FIXTURE).unwrap();
        let path = file.display().to_string();
        let mut app = WorkbenchApp::new_headless();
        app.lib = Library::open(dir.join("library"), true);

        // A wrong name imports nothing.
        assert!(app.mcp_call("kicad_import_symbols", &json!({"path": path, "names": ["Res", "Nope"]})).is_err());
        assert!(app.lib.symbols.is_empty());

        let v = app.mcp_call("kicad_import_symbols", &json!({"path": path, "names": ["Res"]})).unwrap();
        assert_eq!(v["added"], 1);
        assert!(app.lib.symbol("Res").is_some_and(|d| d.pins.len() == 2 && d.prefix == "R"));
        assert!(app.lib.symbol("Cap").is_none());

        let saved = std::fs::read_to_string(app.lib.dir.join(crate::library::SYMBOLS_FILE)).unwrap();
        assert!(saved.contains("\"Res\"") && !saved.contains("\"Cap\""));

        // Same name again: skipped, then replaced on request.
        let v = app.mcp_call("kicad_import_symbols", &json!({"path": path, "names": ["Res"]})).unwrap();
        assert_eq!((v["added"].as_u64(), v["skipped"].as_u64()), (Some(0), Some(1)));
        let v = app.mcp_call("kicad_import_symbols", &json!({"path": path, "replace": true})).unwrap();
        assert_eq!((v["replaced"].as_u64(), v["added"].as_u64()), (Some(1), Some(1)));
        assert_eq!(app.lib.symbols.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
