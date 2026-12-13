//! MCP tools for library editing: symbols, footprints and components of the local library.
//! The operations live in `lib_edit.rs`. An edit works on a copy of the item (copied from the
//! built-ins when the library has no copy yet) and is written back only when it succeeds; then the
//! library is saved.

use super::*;
use crate::lib_edit as le;
#[cfg(test)]
use crate::model::PadShape;
use crate::model::{FootprintDef, PadDef, PadLayers, PinDef, PinType, SymbolDef};
use crate::units::{pt_mm, Nm, Pt};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn req_str<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    opt_str(a, k).ok_or_else(|| format!("'{k}' is required"))
}

fn opt_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A pad or pin number: a JSON string or a whole number.
fn number_arg(a: &Value, k: &str) -> Result<String, String> {
    match a.get(k) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(format!("'{k}' is required (a pin or pad number)")),
    }
}

/// Two numbers, `[x, y]`.
fn pair_arg(a: &Value, k: &str) -> Result<[f64; 2], String> {
    let v = a.get(k).and_then(Value::as_array).ok_or_else(|| format!("'{k}' must be [x, y]"))?;
    match (v.first().and_then(Value::as_f64), v.get(1).and_then(Value::as_f64), v.len()) {
        (Some(x), Some(y), 2) => Ok([x, y]),
        _ => Err(format!("'{k}' must be [x, y] with two numbers")),
    }
}

/// A point in millimetres (footprints) as board coordinates.
fn mm_pt_arg(a: &Value, k: &str) -> Result<Pt, String> {
    let [x, y] = pair_arg(a, k)?;
    Ok([Nm::from_mm(x), Nm::from_mm(y)])
}

fn mm_arg(a: &Value, k: &str) -> Result<Option<Nm>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(|x| Some(Nm::from_mm(x))).ok_or_else(|| format!("'{k}' must be a number (mm)")),
    }
}

/// Pin direction 0..3 (0 = +x, 1 = +y, 2 = -x, 3 = -y).
fn dir_arg(a: &Value, k: &str, default: u8) -> Result<u8, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|d| *d <= 3)
            .map(|d| d as u8)
            .ok_or_else(|| format!("'{k}' must be 0..3 (0 = +x, 1 = +y, 2 = -x, 3 = -y)")),
    }
}

fn type_arg(a: &Value, k: &str) -> Result<Option<PinType>, String> {
    match opt_str(a, k) {
        None => Ok(None),
        Some(s) => le::pin_type_from_str(s).map(Some).ok_or_else(|| format!("Unknown pin type '{s}'")),
    }
}

/// A pin from `add_pin` arguments: `number`, `pos` [x, y] in sheet units, `dir`, `len`, `pin_name`, `type`.
fn pin_from_args(a: &Value) -> Result<PinDef, String> {
    let name = a.get("pin_name").and_then(Value::as_str).unwrap_or("").to_string();
    let [x, y] = pair_arg(a, "pos")?;
    let len = a.get("len").and_then(Value::as_f64).unwrap_or(10.0) as f32;
    Ok(PinDef {
        number: number_arg(a, "number")?,
        show_name: !name.is_empty(),
        name,
        ptype: type_arg(a, "type")?.unwrap_or(PinType::Passive),
        pos: [x as f32, y as f32],
        len,
        dir: dir_arg(a, "dir", 2)?,
        show_number: true,
        part: 0,
    })
}

/// A pad from `add_pad` arguments (mm): `number`, `pos`, `size` [w, h], `shape`, `ratio_pct`, `hole`,
/// `layers`, `rot_deg`. The number is given by the caller (`pad_array` ignores it).
fn pad_from_args(a: &Value, number: String) -> Result<PadDef, String> {
    let pos = if a.get("pos").is_some() { mm_pt_arg(a, "pos")? } else { [Nm::ZERO; 2] };
    let size = mm_pt_arg(a, "size").map_err(|_| "'size' is required: [width, height] in mm".to_string())?;
    let hole = mm_arg(a, "hole")?.unwrap_or(Nm::ZERO);
    let ratio = a.get("ratio_pct").and_then(Value::as_u64).unwrap_or(25).min(100) as u8;
    let shape_name = opt_str(a, "shape").unwrap_or("rect");
    let shape = le::pad_shape_from_str(shape_name).ok_or_else(|| format!("Unknown pad shape '{shape_name}' (rect, round, slot, custom, roundrect)"))?;
    let corner_radius = le::corner_radius_for(shape_name, ratio, size);
    let layers = match opt_str(a, "layers") {
        Some(s) => le::pad_layers_from_str(s).ok_or_else(|| format!("Unknown pad layers '{s}' (top, bottom, through)"))?,
        None if hole.0 > 0 => PadLayers::Through,
        None => PadLayers::Top,
    };
    Ok(PadDef {
        number,
        pos,
        size,
        shape,
        corner_radius,
        hole,
        layers,
        rot_deg: a.get("rot_deg").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        paste: hole.0 == 0,
        mask_expansion: Nm::ZERO,
        ..Default::default()
    })
}

/// Applies one symbol operation to `def`. Returns what it did.
fn symbol_op(def: &mut SymbolDef, op: &str, a: &Value) -> R {
    match op {
        "add_pin" => {
            let pin = pin_from_args(a)?;
            let number = pin.number.clone();
            le::add_pin(def, pin)?;
            Ok(json!({"added_pin": number}))
        }
        "remove_pin" => {
            let n = number_arg(a, "number")?;
            le::remove_pin(def, &n)?;
            Ok(json!({"removed_pin": n}))
        }
        "move_pin" => {
            let n = number_arg(a, "number")?;
            let cur = def.pins.iter().find(|p| p.number == n).ok_or_else(|| format!("No pin {n}"))?;
            let (cur_pos, cur_dir) = (cur.pos, cur.dir);
            let pos = if a.get("pos").is_some() {
                let [x, y] = pair_arg(a, "pos")?;
                [x as f32, y as f32]
            } else {
                cur_pos
            };
            let dir = dir_arg(a, "dir", cur_dir)?;
            le::move_pin(def, &n, pos, dir)?;
            Ok(json!({"moved_pin": n, "pos": pos, "dir": dir}))
        }
        "set_pin" => {
            let n = number_arg(a, "number")?;
            let name = a.get("pin_name").and_then(Value::as_str);
            le::set_pin(def, &n, name, type_arg(a, "type")?)?;
            Ok(json!({"set_pin": n}))
        }
        "renumber" => {
            let by_position = match opt_str(a, "by") {
                None | Some("order") => false,
                Some("position") => true,
                Some(other) => return Err(format!("'by' must be \"order\" or \"position\", not '{other}'")),
            };
            le::renumber_pins(def, by_position);
            Ok(json!({"renumbered_by": if by_position { "position" } else { "order" }}))
        }
        "fit_bbox" => {
            le::fit_bbox(def);
            Ok(json!({"bbox_mm_units": def.bbox}))
        }
        _ => Err(format!("Unknown symbol op '{op}' (add_pin, remove_pin, move_pin, set_pin, renumber, fit_bbox)")),
    }
}

/// Applies one footprint operation to `def`. Returns what it did.
fn footprint_op(def: &mut FootprintDef, op: &str, a: &Value) -> R {
    match op {
        "add_pad" => {
            let number = number_arg(a, "number")?;
            let pad = pad_from_args(a, number.clone())?;
            le::add_pad(def, pad)?;
            Ok(json!({"added_pad": number}))
        }
        "remove_pad" => {
            let n = number_arg(a, "number")?;
            le::remove_pad(def, &n)?;
            Ok(json!({"removed_pad": n}))
        }
        "move_pad" => {
            let n = number_arg(a, "number")?;
            let pos = mm_pt_arg(a, "pos")?;
            le::move_pad(def, &n, pos)?;
            Ok(json!({"moved_pad": n}))
        }
        "set_pad" => {
            let n = number_arg(a, "number")?;
            let size = if a.get("size").is_some() { Some(mm_pt_arg(a, "size")?) } else { None };
            let ratio = a.get("ratio_pct").and_then(Value::as_u64).unwrap_or(25).min(100) as u8;
            let shape = match opt_str(a, "shape") {
                Some(s) => Some(le::pad_shape_from_str(s).ok_or_else(|| format!("Unknown pad shape '{s}'"))?),
                None => None,
            };
            if let Some(s) = opt_str(a, "shape") {
                if let Some(i) = def.pads.iter().position(|p| p.number == n) {
                    let size = def.pads[i].size;
                    def.pads[i].corner_radius = le::corner_radius_for(s, ratio, size);
                }
            }
            let layers = match opt_str(a, "layers") {
                Some(s) => Some(le::pad_layers_from_str(s).ok_or_else(|| format!("Unknown pad layers '{s}'"))?),
                None => None,
            };
            le::set_pad(def, &n, size, shape, mm_arg(a, "hole")?, layers)?;
            Ok(json!({"set_pad": n}))
        }
        "pad_array" => {
            let start = a.get("start").and_then(Value::as_u64).ok_or("'start' is required (the first pad number)")? as u32;
            let count = a.get("count").and_then(Value::as_u64).ok_or("'count' is required")? as usize;
            let pitch = mm_arg(a, "pitch")?.ok_or("'pitch' is required (mm)")?;
            let dir = dir_arg(a, "dir", 0)?;
            let template = pad_from_args(a, String::new())?;
            le::pad_array(def, start, count, pitch, dir, &template)?;
            let last = start.saturating_add(count as u32 - 1);
            Ok(json!({"added_pads": count, "numbers": format!("{start}..{last}")}))
        }
        "courtyard" => {
            let margin = a.get("margin").and_then(Value::as_f64).unwrap_or(0.25);
            le::recompute_courtyard(def, margin);
            Ok(json!({"courtyard_mm": [pt_mm(def.courtyard[0]), pt_mm(def.courtyard[1])], "margin_mm": margin}))
        }
        _ => Err(format!(
            "Unknown footprint op '{op}' (add_pad, remove_pad, move_pad, set_pad, pad_array, courtyard)"
        )),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let s = |d: &str| json!({"type": "string", "description": d});
    let n = |d: &str| json!({"type": "number", "description": d});
    let pair = |d: &str| json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": d});
    let dir = json!({"type": "integer", "minimum": 0, "maximum": 3, "description": "0 = +x, 1 = +y, 2 = -x, 3 = -y"});
    let pin_type = json!({"type": "string", "description": "input, output, bidirectional (io), passive, power, open_collector, open_emitter, hiz"});
    vec![
        t(
            "create_ic_symbol",
            "Create a symbol in the library: a rectangular IC body with the pins split left (first half, top to bottom) and right (second half, bottom to top), 20 units apart, names drawn inside. Refuses a name that exists. The symbol is validated first.",
            json!({
                "name": s("Symbol name"),
                "pins": {"type": "array", "description": "Pins in order", "items": {"type": "object", "properties": {
                    "number": s("Pin number"), "name": s("Pin name"), "type": pin_type.clone()
                }, "required": ["number"]}},
                "save": {"type": "boolean", "description": "Save the library now (default true)"}
            }),
            &["name", "pins"],
        ),
        t(
            "edit_symbol",
            "Edit a symbol of the library (a built-in one is copied into the library first). Ops: add_pin (number, pos [x, y] in sheet units, dir, len, pin_name, type), remove_pin (number), move_pin (number, pos, dir), set_pin (number, pin_name, type), renumber (by: \"order\" or \"position\", counter-clockwise), fit_bbox. Returns the problems the symbol has now.",
            json!({
                "name": s("Symbol name"),
                "op": {"type": "string", "enum": ["add_pin", "remove_pin", "move_pin", "set_pin", "renumber", "fit_bbox"]},
                "number": s("Pin number (for pin ops)"),
                "pos": pair("Pin tip in sheet units (10 units = 100 mil)"),
                "dir": dir.clone(),
                "len": n("Pin length in sheet units (add_pin, default 10)"),
                "pin_name": s("Pin name"),
                "type": pin_type.clone(),
                "by": s("renumber: \"order\" (default) or \"position\"")
            }),
            &["name", "op"],
        ),
        t(
            "edit_footprint",
            "Edit a footprint of the library (a built-in one is copied into the library first). Sizes and positions are in mm. Ops: add_pad (number, pos, size [w, h], shape rect|round|slot|custom|roundrect, ratio_pct, hole, layers top|bottom|through, rot_deg), remove_pad (number), move_pad (number, pos), set_pad (number, plus any of size, shape, hole, layers), pad_array (start, count, pitch, dir, pos of the first pad, and the pad geometry as for add_pad), courtyard (margin, default 0.25 mm). Returns the problems the footprint has now.",
            json!({
                "name": s("Footprint name"),
                "op": {"type": "string", "enum": ["add_pad", "remove_pad", "move_pad", "set_pad", "pad_array", "courtyard"]},
                "number": s("Pad number (for pad ops)"),
                "pos": pair("Pad centre in mm, relative to the origin"),
                "size": pair("Pad width and height in mm"),
                "shape": s("rect, round, slot, custom or roundrect (a rect with a corner radius)"),
                "ratio_pct": {"type": "integer", "minimum": 0, "maximum": 100, "description": "roundrect: corner radius in percent of the smaller side (default 25); the Rect corner radius is set this way too"},
                "hole": n("Drill diameter in mm (0 or absent for SMD)"),
                "layers": s("top, bottom or through (default: through when there is a hole, else top)"),
                "rot_deg": n("Pad rotation in degrees"),
                "start": {"type": "integer", "description": "pad_array: number of the first pad"},
                "count": {"type": "integer", "minimum": 1, "description": "pad_array: how many pads"},
                "pitch": n("pad_array: distance between pads in mm"),
                "dir": dir,
                "margin": n("courtyard: margin around the pads and graphics in mm (default 0.25)")
            }),
            &["name", "op"],
        ),
        t(
            "validate_library_item",
            "Check a library symbol, footprint or component and list its problems (an empty list means it is valid).",
            json!({
                "kind": {"type": "string", "enum": ["symbol", "footprint", "component"]},
                "name": s("Name of the item")
            }),
            &["kind", "name"],
        ),
        t(
            "create_component",
            "Create a library component from a symbol and footprints. The symbol and footprints must exist in the library or the built-ins. An optional pin map connects symbol pins to pads of the first footprint. The library is saved.",
            json!({
                "name": s("Component name (unique)"),
                "symbol": s("Symbol name, e.g. Resistor or a library symbol; omit for board-only parts"),
                "footprints": {"type": "array", "items": {"type": "string"}, "description": "Footprint names; the first is the default"},
                "params": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Parameters, e.g. {\"Tolerance\": \"1%\"}"},
                "pin_map": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Symbol pin number -> pad number, e.g. {\"1\": \"2\"}"}
            }),
            &["name"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_libedit(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "create_ic_symbol" => self.libedit_create_ic_symbol(a),
            "edit_symbol" => self.libedit_edit_symbol(a),
            "edit_footprint" => self.libedit_edit_footprint(a),
            "validate_library_item" => self.libedit_validate(a),
            "create_component" => self.libedit_create_component(a),
            _ => return None,
        })
    }

    fn libedit_create_ic_symbol(&mut self, a: &Value) -> R {
        let name = req_str(a, "name")?.to_string();
        let items = a.get("pins").and_then(Value::as_array).ok_or("'pins' must be an array")?;
        let mut pins = vec![];
        for p in items {
            let number = number_arg(p, "number")?;
            let pname = opt_str(p, "name").unwrap_or("").to_string();
            let ptype = type_arg(p, "type")?.unwrap_or(PinType::Passive);
            pins.push((number, pname, ptype));
        }
        if self.lib.symbol(&name).is_some() {
            return Err(format!("A symbol called {name} already exists"));
        }
        let def = le::ic_symbol(&name, &pins);
        let problems = le::validate_symbol(&def);
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let save = a.get("save").and_then(Value::as_bool).unwrap_or(true);
        self.lib.symbols.push(def.clone());
        if save {
            if let Err(e) = self.lib.save() {
                self.lib.symbols.pop();
                return Err(e);
            }
        }
        Ok(json!({
            "symbol": name,
            "pins": def.pins.iter().map(|p| json!({"number": p.number, "name": p.name, "pos": p.pos, "dir": p.dir})).collect::<Vec<_>>(),
            "bbox": def.bbox,
            "saved": save && self.lib.persist,
            "library": self.lib.file().display().to_string(),
        }))
    }

    fn libedit_edit_symbol(&mut self, a: &Value) -> R {
        let name = req_str(a, "name")?;
        let op = req_str(a, "op")?;
        let key = self.lib.symbol(name).map(|d| d.name).ok_or_else(|| format!("No symbol called {name}"))?;
        let mut def = self.lib.symbol(&key).ok_or_else(|| format!("No symbol called {name}"))?;
        let done = symbol_op(&mut def, op, a)?;
        let problems = le::validate_symbol(&def);
        *le::library_symbol_mut(&mut self.lib, &key)? = def;
        self.lib.save()?;
        Ok(json!({"symbol": key, "op": op, "done": done, "problems": problems}))
    }

    fn libedit_edit_footprint(&mut self, a: &Value) -> R {
        let name = req_str(a, "name")?;
        let op = req_str(a, "op")?;
        let mut def = self.lib.footprint(name).ok_or_else(|| format!("No footprint called {name}"))?;
        let key = def.name.clone();
        let done = footprint_op(&mut def, op, a)?;
        let problems = le::validate_footprint(&def);
        *le::library_footprint_mut(&mut self.lib, &key)? = def;
        self.lib.save()?;
        Ok(json!({"footprint": key, "op": op, "done": done, "problems": problems}))
    }

    fn libedit_validate(&mut self, a: &Value) -> R {
        let kind = req_str(a, "kind")?;
        let name = req_str(a, "name")?;
        let problems = match kind {
            "symbol" => le::validate_symbol(&self.lib.symbol(name).ok_or_else(|| format!("No symbol called {name}"))?),
            "footprint" => le::validate_footprint(&self.lib.footprint(name).ok_or_else(|| format!("No footprint called {name}"))?),
            "component" => {
                let c = self.lib.component(name).ok_or_else(|| format!("No component called {name}"))?;
                le::validate_component(&self.lib, c)
            }
            _ => return Err("'kind' must be symbol, footprint or component".into()),
        };
        Ok(json!({"kind": kind, "name": name, "ok": problems.is_empty(), "problems": problems}))
    }

    fn libedit_create_component(&mut self, a: &Value) -> R {
        let name = req_str(a, "name")?;
        let symbol = opt_str(a, "symbol").map(|s| self.lib.symbol_from_name(s).unwrap_or_else(|| s.to_string()));
        let footprints: Vec<String> = match a.get("footprints") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| -> Result<String, String> {
                    let s = v.as_str().ok_or("'footprints' must be a list of names")?.trim();
                    Ok(self.lib.footprint_from_name(s).unwrap_or_else(|| s.to_string()))
                })
                .collect::<Result<_, String>>()?,
            Some(_) => return Err("'footprints' must be a list of names".into()),
        };
        let params: Vec<(String, String)> = match a.get("params") {
            None | Some(Value::Null) => vec![],
            Some(Value::Object(o)) => o
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
                .collect(),
            Some(_) => return Err("'params' must be an object".into()),
        };
        let map: Vec<(String, String)> = match a.get("pin_map") {
            None | Some(Value::Null) => vec![],
            Some(Value::Object(o)) => o
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
                .collect(),
            Some(_) => return Err("'pin_map' must be an object: symbol pin -> pad".into()),
        };
        let mut comp = le::build_component(&self.lib, name, symbol.as_deref(), &footprints, &params)?;
        le::set_pin_map(&self.lib, &mut comp, map)?;
        let out = json!({
            "name": comp.name,
            "symbol": comp.symbol,
            "footprints": comp.footprints,
            "value": comp.value,
            "pin_map": comp.pin_map,
            "library": self.lib.file().display().to_string(),
        });
        self.lib.upsert(comp, None)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_footprint, builtin_symbol};

    fn ic8() -> SymbolDef {
        builtin_symbol("Integrated Circuit").unwrap()
    }

    #[test]
    fn symbol_add_move_and_remove_by_json() {
        let mut s = ic8();
        let before = s.pins.len();
        symbol_op(
            &mut s,
            "add_pin",
            &json!({"number": "9", "pos": [-40.0, 40.0], "dir": 0, "pin_name": "CLK", "type": "input"}),
        )
        .unwrap();
        assert_eq!(s.pins.len(), before + 1);
        let p = s.pins.last().unwrap();
        assert_eq!(
            (p.number.as_str(), p.name.as_str(), p.ptype, p.dir, p.len),
            ("9", "CLK", PinType::Input, 0, 10.0)
        );
        assert!(
            symbol_op(&mut s, "add_pin", &json!({"number": "9", "pos": [0.0, 0.0]})).is_err(),
            "duplicate refused"
        );
        assert!(
            symbol_op(&mut s, "add_pin", &json!({"number": "10", "pos": [0.0]})).is_err(),
            "pos needs two numbers"
        );
        symbol_op(&mut s, "move_pin", &json!({"number": "9", "pos": [-40.0, 50.0]})).unwrap();
        let p = s.pins.last().unwrap();
        assert_eq!((p.pos, p.dir), ([-40.0, 50.0], 0), "dir kept when not given");
        symbol_op(&mut s, "remove_pin", &json!({"number": 9})).unwrap();
        assert_eq!(s.pins.len(), before);
        assert!(symbol_op(&mut s, "remove_pin", &json!({"number": "9"})).is_err());
    }

    #[test]
    fn symbol_renumber_and_bad_ops() {
        let mut s = ic8();
        for p in &mut s.pins {
            p.number = "0".into();
        }
        symbol_op(&mut s, "renumber", &json!({"by": "position"})).unwrap();
        assert_eq!(s.pins[0].number, "1");
        assert_eq!(s.pins[4].number, "5");
        symbol_op(&mut s, "set_pin", &json!({"number": "2", "pin_name": "VCC", "type": "power"})).unwrap();
        assert_eq!((s.pins[1].name.as_str(), s.pins[1].ptype), ("VCC", PinType::Power));
        assert!(symbol_op(&mut s, "renumber", &json!({"by": "sideways"})).is_err());
        assert!(symbol_op(&mut s, "explode", &json!({})).is_err());
    }

    #[test]
    fn footprint_pad_array_and_courtyard_by_json() {
        let mut f = builtin_footprint("RES-0603").unwrap();
        let before = f.pads.len();
        footprint_op(
            &mut f,
            "pad_array",
            &json!({"start": 3, "count": 4, "pitch": 0.5, "dir": 1, "pos": [2.0, 0.0], "size": [0.6, 0.3]}),
        )
        .unwrap();
        let nums: Vec<&str> = f.pads[before..].iter().map(|p| p.number.as_str()).collect();
        assert_eq!(nums, ["3", "4", "5", "6"]);
        let ys: Vec<i64> = f.pads[before..].iter().map(|p| p.pos[1].0).collect();
        assert_eq!(ys, [0, 500_000, 1_000_000, 1_500_000]);
        assert!(
            footprint_op(
                &mut f,
                "pad_array",
                &json!({"start": 1, "count": 2, "pitch": 1.0, "pos": [0.0, 0.0], "size": [1.0, 1.0]})
            )
            .is_err(),
            "1 is taken"
        );
        footprint_op(&mut f, "add_pad", &json!({"number": "H", "pos": [0.0, 3.0], "size": [1.6, 1.6], "hole": 0.8})).unwrap();
        let h = f.pads.last().unwrap();
        assert_eq!((h.layers, h.paste, h.hole), (PadLayers::Through, false, Nm::from_mm(0.8)));
        footprint_op(&mut f, "set_pad", &json!({"number": "H", "shape": "round"})).unwrap();
        assert_eq!(f.pads.last().unwrap().shape, PadShape::Round);
        footprint_op(&mut f, "courtyard", &json!({"margin": 0.0})).unwrap();
        // The new pads reach x = 2.0 + 0.3; pad H (y = 3.0, 1.6 mm) reaches y = 3.8. No margin.
        assert_eq!(f.courtyard[1], [Nm::from_mm(2.3), Nm::from_mm(3.8)]);
        footprint_op(&mut f, "remove_pad", &json!({"number": "H"})).unwrap();
        assert!(footprint_op(&mut f, "move_pad", &json!({"number": "H", "pos": [0.0, 0.0]})).is_err());
        assert!(footprint_op(&mut f, "add_pad", &json!({"number": "Z", "pos": [0, 0], "size": [1.0, 1.0], "shape": "star"})).is_err());
    }

    #[test]
    fn pin_pad_arguments_are_parsed() {
        let p = pin_from_args(&json!({"number": 4, "pos": [10.0, -20.0], "dir": 3, "type": "hiz"})).unwrap();
        assert_eq!((p.number.as_str(), p.dir, p.ptype, p.show_name), ("4", 3, PinType::HiZ, false));
        assert!(pin_from_args(&json!({"number": "1", "pos": [0.0, 0.0], "dir": 4})).is_err());
        assert!(pin_from_args(&json!({"number": "1", "pos": [0.0, 0.0], "type": "weird"})).is_err());
        assert!(number_arg(&json!({"number": ""}), "number").is_err());
        let pad = pad_from_args(&json!({"size": [1.0, 0.5], "pos": [1.0, 2.0], "hole": 0.6}), "7".into()).unwrap();
        assert_eq!((pad.number.as_str(), pad.layers, pad.paste), ("7", PadLayers::Through, false));
        assert_eq!(pad.pos, [Nm::from_mm(1.0), Nm::from_mm(2.0)]);
        assert!(pad_from_args(&json!({"pos": [0.0, 0.0]}), "1".into()).is_err(), "size is required");
    }

    #[test]
    fn argument_helpers_refuse_bad_input() {
        assert_eq!(dir_arg(&json!({}), "dir", 2).unwrap(), 2);
        assert!(dir_arg(&json!({"dir": 9}), "dir", 0).is_err());
        assert!(req_str(&json!({"name": "  "}), "name").is_err());
    }
}
