//! MCP tools for the footprint wizard: `footprint_presets` lists the presets and `generate_footprint`
//! builds a footprint from package dimensions (optionally saving it to the local library).

use super::*;
use crate::wizard::{self, Package};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "footprint_presets",
            "List the footprint wizard presets (chips 0402-1206, SOIC/TSSOP, QFP, QFN, DIP, pin headers at 2.54 mm, BGA, SOT-23) with their package dimensions in mm.",
            json!({}),
            &[],
        ),
        t(
            "generate_footprint",
            "Generate a footprint from package dimensions (mm): pads, silkscreen, courtyard and a box 3D body. Give `preset` (a name from footprint_presets) or `package`. \
             `package` has `type` (chip, soic, qfp, qfn, dip, header, bga, sot23) and that kind's fields, e.g. \
             {\"type\": \"soic\", \"pins\": 8, \"pitch\": 1.27, \"span\": 6.0, \"body_w\": 3.9, \"body_l\": 4.9, \"height\": 1.75}. \
             With add_to_library=true the footprint is saved in the local library, replacing one of the same name, so it can be placed by name.",
            json!({
                "name": {"type": "string", "description": "Footprint name, e.g. MY-SOIC-8 (defaults to the preset name)"},
                "preset": {"type": "string", "description": "Preset name from footprint_presets, e.g. SOIC-8"},
                "package": {"type": "object", "description": "Package dimensions in mm with a 'type' field: chip {body_l, body_w, height, term}; soic {pins, pitch, span, body_w, body_l, height}; qfp {pins, pitch, span, body, height}; qfn {pins, pitch, body, pad_l, pad_w, epad (0 = none), dual (true = two sides, DFN/SON), height}; dip {pins, pitch, row, drill, pad}; header {rows, cols, pitch, drill, pad}; bga {rows, cols, pitch, ball, body, height}; sot23 {pins: 3|5|6}"},
                "add_to_library": {"type": "boolean", "description": "Also save the footprint in the local component library (default false)"}
            }),
            &[],
        ),
    ]
}

/// Builds a package from the tool's JSON: `{"type": "soic", ...fields}` or the serde form `{"Soic": {...}}`.
fn package_from_json(v: &Value) -> Result<Package, String> {
    let obj = v.as_object().ok_or("'package' must be an object")?;
    let Some(kind) = obj.get("type").and_then(Value::as_str) else {
        return serde_json::from_value(v.clone()).map_err(|e| format!("package: {e}"));
    };
    let tag = match kind.to_ascii_lowercase().as_str() {
        "chip" => "Chip",
        "soic" => "Soic",
        "qfp" => "Qfp",
        "qfn" => "Qfn",
        "dip" => "Dip",
        "header" => "Header",
        "bga" => "Bga",
        "sot23" => "Sot23",
        other => return Err(format!("unknown package type '{other}' (chip, soic, qfp, qfn, dip, header, bga, sot23)")),
    };
    let mut fields = obj.clone();
    fields.remove("type");
    let mut tagged = serde_json::Map::new();
    tagged.insert(tag.to_string(), Value::Object(fields));
    serde_json::from_value(Value::Object(tagged)).map_err(|e| format!("package {kind}: {e}"))
}

fn presets_json() -> Value {
    let list: Vec<Value> = wizard::presets()
        .into_iter()
        .map(|(name, pkg)| json!({"name": name, "package": serde_json::to_value(&pkg).unwrap_or(Value::Null)}))
        .collect();
    json!({"count": list.len(), "presets": list})
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_wizard(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "footprint_presets" => Some(Ok(presets_json())),
            "generate_footprint" => Some(self.generate_footprint_tool(a)),
            _ => None,
        }
    }

    fn generate_footprint_tool(&mut self, a: &Value) -> Result<Value, String> {
        let text = |k: &str| a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        let (default_name, pkg) = match (text("preset"), a.get("package")) {
            (Some(p), None) => {
                let (n, pkg) = wizard::presets()
                    .into_iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(p))
                    .ok_or_else(|| format!("No footprint preset called '{p}' (see footprint_presets)"))?;
                (n.to_string(), pkg)
            }
            (None, Some(v)) => (String::new(), package_from_json(v)?),
            (Some(_), Some(_)) => return Err("Give either 'preset' or 'package', not both".into()),
            (None, None) => return Err("Give 'preset' or 'package'".into()),
        };
        let name = text("name").map(str::to_string).unwrap_or(default_name);
        let def = wizard::generate(&name, &pkg)?;
        let pads = def.pads.len();
        let mut added = false;
        if a.get("add_to_library").and_then(Value::as_bool).unwrap_or(false) {
            if crate::model::builtin_footprint(&def.name).is_some() {
                return Err(format!("'{}' is the name of a built-in footprint; give the footprint another name", def.name));
            }
            self.lib.footprints.retain(|d| d.name != def.name);
            self.lib.footprints.push(def.clone());
            self.lib.save()?;
            added = true;
        }
        Ok(json!({
            "footprint": def,
            "pads": pads,
            "added": added,
            "library": self.lib.file().display().to_string(),
        }))
    }
}
