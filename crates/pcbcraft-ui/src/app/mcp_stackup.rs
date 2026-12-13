//! MCP tools for stackup: the material library, the stack-up presets, applying a
//! preset to a board (keeping its copper), checks, and single-row edits. Schemas are in `tools()`;
//! the handlers are in `call_stackup`. Edits go through `mcp_edit_pcb`, so they are undoable.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::stackup_ops::{self, ApplyReport, PresetKind, RowEdit};
use crate::model::materials::{MaterialClass, MaterialLibrary};
use crate::model::{DrillPair, StackLayer, Stackup};
use crate::units::Nm;
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn num(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

fn int(desc: &str) -> Value {
    json!({"type": "integer", "description": desc})
}

fn flag(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}

const HDI_HELP: &str = "Board kind: \"standard\" (through holes only, default), \"1+N+1\" (one laser build-up layer per side, microvia Top-L2 and L(n-1)-Bottom) or \"2+N+2\" (two build-up layers per side)";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    vec![
        json!({
            "name": "stackup_materials",
            "description": "List the generic stack-up materials (cores, prepregs, copper foils, solder mask, coverlay) with Dk and Df at 1 GHz and typical thicknesses. An optional user library file (JSON, {\"materials\": [...]}) adds or replaces entries.",
            "inputSchema": {"type": "object", "properties": {
                "path": prop("Path of a user material library file to merge into the built-in list"),
                "class": prop("Only this class: Core, Prepreg, Copper, Solder Mask or Coverlay")
            }, "required": []}
        }),
        json!({
            "name": "stackup_presets",
            "description": "Without copper_layers: the preset catalogue (board kinds, layer counts, plane layouts). With copper_layers: the stack that apply_stackup_preset would build, with its checks; the board is not changed.",
            "inputSchema": {"type": "object", "properties": {
                "copper_layers": int("Copper layer count, even: 2 to 32 (HDI kinds need more, see the catalogue)"),
                "thickness": num("Target board thickness in mm (default 1.6)"),
                "hdi": prop(HDI_HELP),
                "planes": flag("Make the ground and power layers plane rows (4, 6 and 8 layer boards)")
            }, "required": []}
        }),
        json!({
            "name": "apply_stackup_preset",
            "description": "Replace the stack-up of a PCB with a preset of the given copper layer count and thickness, keeping the copper already on the board. A copper layer the preset drops is refused unless force is set; with force its objects are deleted and counted. Drill pairs of the preset replace the board's ones. Undoable.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "layers": int("Copper layer count, even"),
                "thickness": num("Target board thickness in mm (default 1.6)"),
                "hdi": prop(HDI_HELP),
                "planes": flag("Make the ground and power layers plane rows (4, 6 and 8 layer boards)"),
                "force": flag("Delete the objects on copper layers the preset drops (default false)")
            }, "required": ["layers"]}
        }),
        json!({
            "name": "stackup_check",
            "description": "Check the stack-up of a PCB: odd copper count, missing dielectric between copper, asymmetric stack (warp risk), thin dielectric, total thickness against an optional target, drill pairs on missing layers, and laser pairs spanning more than one dielectric.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "thickness": num("Target board thickness in mm; the total must be within 10 % of it")
            }, "required": []}
        }),
        json!({
            "name": "set_stack_row",
            "description": "Edit one row of the PCB stack-up: thickness, material, Dk, Df and dielectric type. A material named in the library fills Dk and Df unless they are given. Undoable.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "row": int("Row index from the top, 0-based (as stackup_check and apply_stackup_preset list them)"),
                "name": prop("Row name instead of the index, e.g. \"Dielectric 2\" or \"Mid-Layer 1\""),
                "thickness": num("New thickness in mm"),
                "material": prop("Material name, e.g. \"Prepreg 2116\""),
                "dk": num("Relative permittivity (dielectric rows)"),
                "df": num("Loss tangent (dielectric rows)"),
                "dielectric_type": prop("Core, Prepreg or Surface Material (dielectric rows)")
            }, "required": []}
        }),
    ]
}

fn class_from(s: &str) -> Option<MaterialClass> {
    let key: String = s.chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    [
        MaterialClass::Core,
        MaterialClass::Prepreg,
        MaterialClass::Copper,
        MaterialClass::SolderMask,
        MaterialClass::Coverlay,
    ]
    .into_iter()
    .find(|c| c.label().chars().filter(|x| x.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase() == key)
}

fn material_json(m: &crate::model::materials::Material) -> Value {
    json!({
        "name": m.name,
        "class": m.class.label(),
        "dk": m.dk,
        "df": m.df,
        "thickness_mm": m.thickness.mm64(),
        "thickness_options_mm": m.thickness_options.iter().map(|t| t.mm64()).collect::<Vec<f64>>(),
        "resin_pct": m.resin_pct,
        "note": m.note,
    })
}

fn row_json(index: usize, r: &StackLayer) -> Value {
    json!({
        "index": index,
        "name": r.name,
        "kind": r.kind.label(),
        "layer": r.layer.map(|l| l.name()),
        "thickness_mm": r.thickness.mm64(),
        "material": r.material,
        "dk": r.dk,
        "df": r.df,
        "dielectric_type": r.dielectric_type,
        "plane": r.plane,
        "plane_net": r.plane_net.0,
    })
}

fn stack_json(stack: &Stackup) -> Value {
    json!({
        "total_thickness_mm": stack.total_thickness().mm64(),
        "copper_layers": stack.copper_layers().iter().map(|l| l.name()).collect::<Vec<String>>(),
        "rows": stack.layers.iter().enumerate().map(|(i, r)| row_json(i, r)).collect::<Vec<Value>>(),
        "drill_pairs": stack.drill_pairs.iter().map(drill_json).collect::<Vec<Value>>(),
    })
}

fn drill_json(p: &DrillPair) -> Value {
    json!({"from": p.from.name(), "to": p.to.name(), "laser": p.laser, "backdrill": p.backdrill})
}

fn report_json(report: &ApplyReport) -> Value {
    json!({
        "removed_copper": report.removed_copper.iter().map(|l| l.name()).collect::<Vec<String>>(),
        "added_copper": report.added_copper.iter().map(|l| l.name()).collect::<Vec<String>>(),
        "removed_objects": report.removed_objects,
        "warnings": report.warnings,
    })
}

/// A thickness in mm from a JSON number, with a default when absent.
fn thickness_arg(a: &Value, default: f64) -> Result<f64, String> {
    match a.get("thickness") {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| "'thickness' must be a number (mm)".to_string()),
    }
}

fn hdi_arg(a: &Value) -> Result<PresetKind, String> {
    match a.get("hdi") {
        None | Some(Value::Null) => Ok(PresetKind::Standard),
        Some(v) => v
            .as_str()
            .and_then(PresetKind::parse)
            .ok_or_else(|| "'hdi' must be \"standard\", \"1+N+1\" or \"2+N+2\"".to_string()),
    }
}

fn copper_arg(a: &Value) -> Result<usize, String> {
    a.get("layers")
        .or_else(|| a.get("copper_layers"))
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| "'layers' (the copper layer count) is required".to_string())
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_stackup(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "stackup_materials" => self.mcp_stackup_materials(a),
            "stackup_presets" => self.mcp_stackup_presets(a),
            "apply_stackup_preset" => self.mcp_apply_stackup_preset(a),
            "stackup_check" => self.mcp_stackup_check(a),
            "set_stack_row" => self.mcp_set_stack_row(a),
            _ => return None,
        })
    }

    fn mcp_stackup_materials(&mut self, a: &Value) -> Result<Value, String> {
        let mut lib = MaterialLibrary::builtin();
        let mut user = None;
        if let Some(path) = a.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read '{path}': {e}"))?;
            let extra = MaterialLibrary::from_json(&text)?;
            user = Some(extra.materials.len());
            lib = lib.merged(extra);
        }
        let class = match a.get("class").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            None => None,
            Some(c) => Some(class_from(c).ok_or_else(|| format!("Unknown class '{c}'"))?),
        };
        let list: Vec<Value> = lib.materials.iter().filter(|m| class.is_none_or(|c| m.class == c)).map(material_json).collect();
        Ok(json!({"count": list.len(), "materials": list, "user_entries": user}))
    }

    fn mcp_stackup_presets(&mut self, a: &Value) -> Result<Value, String> {
        let thickness = thickness_arg(a, 1.6)?;
        let kind = hdi_arg(a)?;
        let planes = a.get("planes").and_then(Value::as_bool).unwrap_or(false);
        if a.get("layers").or_else(|| a.get("copper_layers")).is_none() {
            let layouts: serde_json::Map<String, Value> = [4usize, 6, 8]
                .iter()
                .filter_map(|n| stackup_ops::plane_pattern(*n).map(|p| (n.to_string(), json!(p))))
                .collect();
            return Ok(json!({
                "kinds": [
                    {"kind": "standard", "min_copper": PresetKind::Standard.min_copper()},
                    {"kind": "1+N+1", "min_copper": PresetKind::Hdi1N1.min_copper()},
                    {"kind": "2+N+2", "min_copper": PresetKind::Hdi2N2.min_copper()}
                ],
                "copper_layers": {"min": 2, "max": stackup_ops::MAX_COPPER_LAYERS, "step": 2},
                "default_thickness_mm": 1.6,
                "plane_layouts": layouts,
                "plane_layout_key": "S = signal, G = ground plane, P = power plane",
                "check_tolerance_pct": stackup_ops::TOLERANCE_PCT,
            }));
        }
        let n = copper_arg(a)?;
        let stack = stackup_ops::preset_with(n, thickness, kind, planes)?;
        let mut out = stack_json(&stack);
        if let Value::Object(map) = &mut out {
            map.insert("kind".into(), json!(kind.label()));
            map.insert("warnings".into(), json!(stackup_ops::check_target(&stack, Some(Nm::from_mm(thickness)))));
        }
        Ok(out)
    }

    fn mcp_apply_stackup_preset(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let n = copper_arg(a)?;
        let thickness = thickness_arg(a, 1.6)?;
        let kind = hdi_arg(a)?;
        let planes = a.get("planes").and_then(Value::as_bool).unwrap_or(false);
        let force = a.get("force").and_then(Value::as_bool).unwrap_or(false);
        let stack = stackup_ops::preset_with(n, thickness, kind, planes)?;
        self.mcp_edit_pcb(id, |pcb| {
            let report = stackup_ops::apply_stackup(pcb, stack, force)?;
            let mut out = report_json(&report);
            if let Value::Object(map) = &mut out {
                map.insert("kind".into(), json!(kind.label()));
                map.insert("copper_layers".into(), json!(n));
                map.insert("total_thickness_mm".into(), json!(pcb.stackup.total_thickness().mm64()));
            }
            Ok(out)
        })
    }

    fn mcp_stackup_check(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let target = match a.get("thickness") {
            None | Some(Value::Null) => None,
            Some(_) => Some(Nm::from_mm(thickness_arg(a, 1.6)?)),
        };
        let Some(Document {
            kind: DocKind::Pcb(pcb), name, ..
        }) = find_doc(&self.ws, id)
        else {
            return Err("The document is not a PCB".into());
        };
        let warnings = stackup_ops::check_target(&pcb.stackup, target);
        Ok(json!({
            "document": name,
            "ok": warnings.is_empty(),
            "warnings": warnings,
            "stackup": stack_json(&pcb.stackup),
        }))
    }

    fn mcp_set_stack_row(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let by_index = a.get("row").and_then(Value::as_u64).map(|n| n as usize);
        let by_name = a
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if by_index.is_none() && by_name.is_none() {
            return Err("Give the row as 'row' (index) or 'name'".into());
        }
        let edit = RowEdit {
            thickness_mm: match a.get("thickness") {
                None | Some(Value::Null) => None,
                Some(_) => Some(thickness_arg(a, 0.0)?),
            },
            material: a.get("material").and_then(Value::as_str).map(str::to_string),
            dk: a.get("dk").and_then(Value::as_f64).map(|v| v as f32),
            df: a.get("df").and_then(Value::as_f64).map(|v| v as f32),
            dielectric_type: a.get("dielectric_type").and_then(Value::as_str).map(str::to_string),
        };
        let lib = MaterialLibrary::builtin();
        self.mcp_edit_pcb(id, |pcb| {
            let row = match (by_index, &by_name) {
                (Some(i), _) => i,
                (None, Some(name)) => stackup_ops::find_row(&pcb.stackup, name).ok_or_else(|| format!("No stack row called '{name}'"))?,
                (None, None) => unreachable!("checked above"),
            };
            stackup_ops::edit_row(&mut pcb.stackup, row, &edit, &lib)?;
            Ok(row_json(row, &pcb.stackup.layers[row]))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_name_the_stackup_tools() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(
            names,
            ["stackup_materials", "stackup_presets", "apply_stackup_preset", "stackup_check", "set_stack_row"]
        );
        assert!(tools().iter().all(|t| t["inputSchema"]["type"] == "object"));
        let apply = tools().into_iter().find(|t| t["name"] == "apply_stackup_preset").unwrap();
        assert_eq!(apply["inputSchema"]["required"], json!(["layers"]));
    }

    #[test]
    fn arguments_are_read_with_their_defaults_and_errors() {
        assert_eq!(class_from("solder mask"), Some(MaterialClass::SolderMask));
        assert_eq!(class_from("CORE"), Some(MaterialClass::Core));
        assert_eq!(class_from("laminate"), None);
        assert_eq!(hdi_arg(&json!({})).unwrap(), PresetKind::Standard);
        assert_eq!(hdi_arg(&json!({"hdi": "2+N+2"})).unwrap(), PresetKind::Hdi2N2);
        assert!(hdi_arg(&json!({"hdi": "3+N+3"})).is_err());
        assert_eq!(copper_arg(&json!({"layers": 6})).unwrap(), 6);
        assert_eq!(copper_arg(&json!({"copper_layers": 4})).unwrap(), 4);
        assert!(copper_arg(&json!({})).is_err());
        assert_eq!(thickness_arg(&json!({}), 1.6).unwrap(), 1.6);
        assert_eq!(thickness_arg(&json!({"thickness": 0.8}), 1.6).unwrap(), 0.8);
        assert!(thickness_arg(&json!({"thickness": "thick"}), 1.6).is_err());
    }

    #[test]
    fn preset_preview_and_catalogue_need_no_document() {
        let n = copper_arg(&json!({"layers": 4})).unwrap();
        let stack = stackup_ops::preset_with(n, 1.6, PresetKind::Standard, true).unwrap();
        let v = stack_json(&stack);
        assert_eq!(v["copper_layers"].as_array().unwrap().len(), 4);
        assert_eq!(v["rows"][0]["name"], "Top Overlay");
        assert!(v["total_thickness_mm"].as_f64().unwrap() > 1.59);
    }
}
