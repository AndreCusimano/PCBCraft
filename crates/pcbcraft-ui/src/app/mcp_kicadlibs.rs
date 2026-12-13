//! MCP tools for kicadlibs: the KiCad libraries as a source for placement.
//! Add tool schemas to `tools()` and handle them in `call_kicadlibs`.
#![allow(clippy::match_single_binding)]

use super::kicad_panel::{kind_name, library_index};
use super::*;
use crate::interop::kicad::libsource::{self, LibKind};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn s(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn n(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

/// `kind` argument: "symbols" or "footprints"; `default` when absent.
fn kind_arg(a: &Value, default: LibKind) -> Result<LibKind, String> {
    match a.get("kind").and_then(Value::as_str).map(str::trim) {
        None | Some("") => Ok(default),
        Some("symbols") => Ok(LibKind::Symbols),
        Some("footprints") => Ok(LibKind::Footprints),
        Some(other) => Err(format!("kind must be symbols or footprints, not '{other}'")),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let kind =
        json!({"type": "string", "enum": ["symbols", "footprints"], "description": "symbols (schematic symbols; on a PCB their Footprint) or footprints"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "kicad_libraries",
            "List the KiCad libraries this computer uses (from the person's KiCad library tables, or the installed KiCad folders when there are none): name, path, description, and notes about libraries left out.",
            json!({"kind": kind.clone()}),
            &[],
        ),
        t("kicad_library_items", "List the items (symbol or footprint names) of one KiCad library.", json!({"library": s("Library nickname, e.g. Device"), "kind": kind.clone()}), &["library"]),
        t(
            "kicad_search",
            "Search the item names of all KiCad libraries (case-insensitive part of the name), e.g. R_0603. The first search reads every library's item names.",
            json!({"text": s("Text to find in the item names"), "kind": kind.clone(), "limit": n("Most results, default 100, at most 500")}),
            &["text"],
        ),
        t(
            "kicad_place",
            "Place a KiCad symbol or footprint on a document. The item is imported into the PCBCraft library (Lib:Item names) and placed like a library component: on a schematic a symbol (default kind symbols); on a PCB its footprint (for a symbol, the footprint named by its Footprint property; default kind footprints). x and y are in the document's units (sheet units on a schematic, mm on a PCB).",
            json!({"document": s("Document file name or id; defaults to the open document of the right type"), "library": s("Library nickname, e.g. Device"), "item": s("Symbol or footprint name"),
                   "kind": kind, "x": n("Sheet units or mm"), "y": n("Sheet units or mm"), "rotation": n("Degrees (or quarter_turns 0-3)"), "quarter_turns": n("0-3, alternative to rotation"),
                   "bottom": {"type": "boolean"}, "designator": s("Optional designator"), "value": s("Comment/value"), "description": s("Free text")}),
            &["library", "item", "x", "y"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_kicadlibs(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "kicad_libraries" | "kicad_library_items" | "kicad_search" | "kicad_place" => Some(self.kicad_tool(tool, a)),
            _ => None,
        }
    }

    fn kicad_tool(&mut self, tool: &str, a: &Value) -> R {
        match tool {
            "kicad_libraries" => {
                let kind = kind_arg(a, LibKind::Symbols)?;
                let project = self.ws_path.as_deref().and_then(std::path::Path::parent);
                let cat = super::kicad_panel::kicad_catalogue(&mut self.kicad, &self.prefs.kicad_dir, project);
                let libs: Vec<Value> = cat
                    .libraries(kind)
                    .iter()
                    .map(|l| json!({"name": l.name, "path": l.path.display().to_string(), "description": l.descr}))
                    .collect();
                Ok(
                    json!({"kind": kind_name(kind), "count": libs.len(), "libraries": libs, "notes": cat.warnings, "kicad_folder": cat.shared.as_ref().map(|p| p.display().to_string())}),
                )
            }
            "kicad_library_items" => {
                let kind = kind_arg(a, LibKind::Symbols)?;
                let name = a.get("library").and_then(Value::as_str).ok_or("'library' (a library nickname) is required")?;
                let project = self.ws_path.as_deref().and_then(std::path::Path::parent);
                let cat = super::kicad_panel::kicad_catalogue(&mut self.kicad, &self.prefs.kicad_dir, project);
                let idx = library_index(cat.libraries(kind), name).ok_or_else(|| format!("No {} library called '{name}'", kind_name(kind)))?;
                let items = cat.items(kind, idx)?;
                let library = cat.libraries(kind)[idx].name.clone();
                Ok(json!({"library": library, "kind": kind_name(kind), "count": items.len(), "items": *items}))
            }
            "kicad_search" => {
                let kind = kind_arg(a, LibKind::Symbols)?;
                let text = a
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .ok_or("'text' is required")?;
                let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(100).clamp(1, 500) as usize;
                let project = self.ws_path.as_deref().and_then(std::path::Path::parent);
                let cat = super::kicad_panel::kicad_catalogue(&mut self.kicad, &self.prefs.kicad_dir, project);
                let hits = cat.search(kind, text, limit);
                let list: Vec<Value> = hits.iter().map(|h| json!({"library": h.library, "item": h.item})).collect();
                Ok(json!({"kind": kind_name(kind), "count": list.len(), "hits": list, "limit": limit}))
            }
            "kicad_place" => self.kicad_place_tool(a),
            other => Err(format!("Unknown tool {other}")),
        }
    }

    /// Imports the item into the PCBCraft library, then places it through place_part / place_footprint, so
    /// the result and the undo step are the same as for a library component. The component stays in the
    /// library when the placement itself fails.
    fn kicad_place_tool(&mut self, a: &Value) -> R {
        let id = self.mcp_find_doc(a, None)?;
        let on_pcb = matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Pcb(_)));
        let kind = kind_arg(a, if on_pcb { LibKind::Footprints } else { LibKind::Symbols })?;
        let lib_name = a.get("library").and_then(Value::as_str).ok_or("'library' (a library nickname) is required")?;
        let item = a
            .get("item")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or("'item' is required")?;
        let report = {
            let project = self.ws_path.as_deref().and_then(std::path::Path::parent).map(std::path::Path::to_path_buf);
            let panel = &mut self.kicad;
            let cat = super::kicad_panel::kicad_catalogue(panel, &self.prefs.kicad_dir, project.as_deref());
            let idx = library_index(cat.libraries(kind), lib_name).ok_or_else(|| format!("No {} library called '{lib_name}'", kind_name(kind)))?;
            match kind {
                LibKind::Symbols => libsource::import_symbol(cat, &mut self.lib, idx, item)?,
                LibKind::Footprints => libsource::import_footprint(cat, &mut self.lib, idx, item)?,
            }
        };
        let mut args = a.clone();
        args["library_component"] = json!(report.component);
        let mut out = if on_pcb {
            self.mcp_call("place_footprint", &args)?
        } else {
            self.mcp_call("place_part", &args)?
        };
        if let Value::Object(o) = &mut out {
            o.insert("imported_component".into(), json!(report.component));
            o.insert("import_notes".into(), json!(report.warnings));
        }
        Ok(out)
    }
}
