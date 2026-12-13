//! MCP tools for the STEP export: `export_step` writes the assembly of a PCB with options
//! (components, exclusions by designator, the source models, the variant). The default (no options)
//! is the whole assembly, with the current variant's fitted parts. Writing and the reader check are
//! in `output::step` and `mcp_step`.
#![allow(clippy::match_single_binding)]

use super::mcp_step::{arg_text, load_with_reader, step_reader};
use super::*;
use crate::mesh3d::model_paths::ModelContext;
use crate::model::variant::{Variant, NO_VARIATION};
use crate::output::step::{self, StepOptions};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "export_step",
        "description": "Write a PCB's 3D assembly as a STEP file (ISO 10303-21, AP214): the board, and each footprint definition once as its own shape, with the placed parts as instances named by designator in the assembly tree. Footprints whose model is a STEP file in millimetres embed that model's B-rep; the others are faceted bodies. Options: components (false = board only), exclude (designators to leave out), models (false = meshes only), variant (a variant name; default the project's current variant; 'none' = every part). Reports counts, skipped parts, and whether a STEP reader on this machine loaded the file.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "PCB document name or id; defaults to the open PCB."},
                "path": {"type": "string", "description": "File to write, e.g. /Users/me/Desktop/board.step."},
                "components": {"type": "boolean", "description": "Include the placed parts (default true)."},
                "exclude": {"type": "array", "items": {"type": "string"}, "description": "Designators to leave out, e.g. [\"U1\", \"J2\"]."},
                "models": {"type": "boolean", "description": "Embed the STEP models of footprints where they load (default true)."},
                "variant": {"type": "string", "description": "Variant whose fitted parts are written. Default: the project's current variant. 'none' writes every part."}
            },
            "required": ["path"]
        }
    })]
}

fn strings(a: &Value, k: &str) -> Vec<String> {
    a.get(k)
        .and_then(Value::as_array)
        .map(|v| v.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect())
        .unwrap_or_default()
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_stepout(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if tool != "export_step" {
            return None;
        }
        Some((|| {
            let path = arg_text(a, "path").ok_or("'path' is required (the file to write)")?;
            let id = self.mcp_find_doc(a, Some(2))?;
            let pi = project_of(&self.ws, id).ok_or("the PCB is not in a project")?;
            let proj = &self.ws.projects[pi];
            let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
            let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
            let variant: Option<Variant> = match arg_text(a, "variant") {
                None => proj.current_variant_def().cloned(),
                Some(v) if v.eq_ignore_ascii_case("none") || v == NO_VARIATION => None,
                Some(v) => Some(proj.variant(v).cloned().ok_or_else(|| format!("No variant called '{v}'"))?),
            };
            let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(true);
            // Parts Do Not Place or Not in BOM in the variant get no 3D bodies in the file.
            let ctx = ModelContext {
                hidden: proj.unmounted_3d_for(variant.as_ref()),
                ..self.model_ctx()
            };
            let opts = StepOptions {
                components: flag("components"),
                exclude: strings(a, "exclude"),
                models: flag("models"),
                holes: true,
                ctx,
            };
            let (text, report) = step::write_with(pcb, &d.name, &opts);
            std::fs::write(path, text.as_bytes()).map_err(|e| format!("Could not write {path}: {e}"))?;
            let reader = match step_reader() {
                Some(bin) => load_with_reader(bin, path),
                None => json!("no STEP reader found on this machine; the file was not loaded by a second reader"),
            };
            Ok(json!({
                "document": d.name,
                "written": path,
                "bytes": text.len(),
                "entities": step::entity_count(&text),
                "units": "mm",
                "variant": variant.map(|v| v.name).unwrap_or_else(|| "all parts".into()),
                "board_bodies": report.board_bodies,
                "definitions": report.definitions,
                "embedded_definitions": report.embedded_definitions,
                "embedded_models": report.embedded_models,
                "instances": report.instances,
                "skipped": report.skipped.iter().map(|(r, why)| json!({"designator": r, "reason": why})).collect::<Vec<_>>(),
                "notes": report.notes,
                "reader": reader,
            }))
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_step_schema_requires_a_path_and_has_the_options() {
        let t = tools();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0]["name"], "export_step");
        assert_eq!(t[0]["inputSchema"]["required"], json!(["path"]));
        for k in ["components", "exclude", "models", "variant", "document"] {
            assert!(t[0]["inputSchema"]["properties"].get(k).is_some(), "{k}");
        }
    }
}
