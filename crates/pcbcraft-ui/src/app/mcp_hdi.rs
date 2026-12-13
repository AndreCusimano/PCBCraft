//! MCP tools for HDI vias: the stackup's drill pairs (blind, buried and micro spans), placing a
//! via on a span with fill, tenting and back-drill, and changing the span of a via. Edits go through
//! the board's undo history (`mcp_edit_pcb`).
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::hdi;
use crate::model::{BackDrill, DrillPair, Layer, NetId, Pcb, ViaFill};
use crate::units::Nm;
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// Layer name ("Top Layer", "Mid-Layer 1", "Bottom Layer") from a JSON string.
fn layer_arg(v: &Value, k: &str) -> Result<Layer, String> {
    let s = v.get(k).and_then(Value::as_str).ok_or_else(|| format!("'{k}' (a layer name) is required"))?;
    Layer::from_name(s.trim()).ok_or_else(|| format!("Unknown layer '{s}'"))
}

fn opt_layer(v: &Value, k: &str) -> Result<Option<Layer>, String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => layer_arg(v, k).map(Some),
    }
}

fn opt_mm(v: &Value, k: &str) -> Result<Option<Nm>, String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_f64()
            .filter(|m| *m > 0.0)
            .map(|m| Some(Nm::from_mm(m)))
            .ok_or_else(|| format!("'{k}' must be a positive number (mm)")),
    }
}

fn layer_names(layers: &[Layer]) -> Vec<String> {
    layers.iter().map(|l| l.name()).collect()
}

fn pair_json(d: &DrillPair) -> Value {
    json!({"from": d.from.name(), "to": d.to.name(), "laser": d.laser, "backdrill": d.backdrill})
}

/// Reads one drill pair object: {from, to, laser?, backdrill?}.
fn pair_from_json(v: &Value) -> Result<DrillPair, String> {
    let from = layer_arg(v, "from")?;
    let to = layer_arg(v, "to")?;
    if from == to {
        return Err(format!("A drill pair needs two different layers ({} twice)", from.name()));
    }
    let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    Ok(DrillPair {
        from,
        to,
        laser: flag("laser"),
        backdrill: flag("backdrill"),
    })
}

/// Checks that a pair's layers are copper layers of the stackup and that no pair repeats.
fn check_pairs(pcb: &Pcb, pairs: &[DrillPair]) -> Result<(), String> {
    for d in pairs {
        for l in [d.from, d.to] {
            if pcb.stackup.copper_index(l).is_none() {
                return Err(format!(
                    "{} is not a copper layer of this stackup (copper: {})",
                    l.name(),
                    layer_names(&pcb.stackup.copper_layers()).join(", ")
                ));
            }
        }
    }
    for (i, d) in pairs.iter().enumerate() {
        let dup = pairs[..i]
            .iter()
            .any(|o| (o.from == d.from && o.to == d.to) || (o.from == d.to && o.to == d.from));
        if dup {
            return Err(format!("Drill pair {}-{} is listed twice", d.from.name(), d.to.name()));
        }
    }
    Ok(())
}

fn fill_arg(v: &Value) -> Result<ViaFill, String> {
    Ok(match v.get("fill").and_then(Value::as_str).unwrap_or("none") {
        "none" => ViaFill::None,
        "plugged" => ViaFill::Plugged,
        "filled" => ViaFill::Filled,
        "filled_capped" => ViaFill::FilledCapped,
        other => return Err(format!("Unknown fill '{other}' (none, plugged, filled, filled_capped)")),
    })
}

/// `tented`: a boolean for both sides, or [top, bottom].
fn tented_arg(v: &Value) -> Result<[bool; 2], String> {
    match v.get("tented") {
        None | Some(Value::Null) => Ok([false; 2]),
        Some(Value::Bool(b)) => Ok([*b; 2]),
        Some(Value::Array(a)) if a.len() == 2 => Ok([a[0].as_bool().unwrap_or(false), a[1].as_bool().unwrap_or(false)]),
        Some(_) => Err("'tented' is true/false or [top, bottom]".into()),
    }
}

/// `backdrill`: {from_top, keep_layer, dia} or null/absent.
fn backdrill_arg(v: &Value) -> Result<Option<BackDrill>, String> {
    let Some(b) = v.get("backdrill").filter(|b| !b.is_null()) else {
        return Ok(None);
    };
    let from_top = b
        .get("from_top")
        .and_then(Value::as_bool)
        .ok_or("backdrill.from_top (true or false) is required")?;
    let keep_layer = layer_arg(b, "keep_layer")?;
    let dia = opt_mm(b, "dia")?.ok_or("backdrill.dia (mm) is required")?;
    Ok(Some(BackDrill { from_top, keep_layer, dia }))
}

/// The span (from, to) of a via argument pair; missing ends default to the through span.
fn span_args(pcb: &Pcb, v: &Value) -> Result<(Layer, Layer), String> {
    let (ta, tb) = hdi::through_span(&pcb.stackup);
    let from = opt_layer(v, "from")?.unwrap_or(ta);
    let to = opt_layer(v, "to")?.unwrap_or(tb);
    if from == to {
        return Err(format!("A via span needs two different layers ({} twice)", from.name()));
    }
    if pcb.stackup.copper_index(from).is_none() || pcb.stackup.copper_index(to).is_none() {
        return Err("A via span must run between copper layers of the stackup".into());
    }
    if !hdi::is_defined_span(&pcb.stackup, from, to) {
        return Err(format!(
            "{}-{} is not a drill pair of this stackup; define it with set_drill_pairs first (pairs: {})",
            from.name(),
            to.name(),
            pcb.stackup
                .drill_pairs_or_default()
                .iter()
                .map(|d| format!("{}-{}", d.from.name(), d.to.name()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok((from, to))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = prop("PCB file name or id; defaults to the open PCB");
    let layer = |d: &str| prop(d);
    vec![
        json!({
            "name": "get_drill_pairs",
            "description": "List the drill pairs (layer spans a via may take) of a PCB's stackup. With none defined the board has one pair, Top-Bottom (through holes). Also the copper layers, so spans can be chosen.",
            "inputSchema": {"type": "object", "properties": {"document": document}, "required": []}
        }),
        json!({
            "name": "set_drill_pairs",
            "description": "Replace the drill pairs of a PCB's stackup. Each pair is a span of copper layers: Top-Bottom for through holes, Top-Mid-Layer 1 for a blind or laser microvia, Mid-Layer 1-Mid-Layer 2 for a buried via. laser marks a microvia (laser) drill; backdrill allows back-drilling from its outer side. An empty list restores the default (through holes only).",
            "inputSchema": {"type": "object", "properties": {
                "document": document,
                "pairs": {"type": "array", "items": {"type": "object", "properties": {
                    "from": layer("Copper layer name, e.g. Top Layer"),
                    "to": layer("Copper layer name, e.g. Mid-Layer 1"),
                    "laser": {"type": "boolean", "description": "Laser microvia drill (default false)"},
                    "backdrill": {"type": "boolean", "description": "Back-drilling allowed (default false)"}
                }, "required": ["from", "to"]}}
            }, "required": ["pairs"]}
        }),
        json!({
            "name": "place_hole",
            "description": "Place a mechanical non-plated hole (Place > Hole) through the PCB: no copper, no net. It goes to the NPTH drill file, is cut in the 3D view and keeps pours clear of it. Returns its index in the holes list.",
            "inputSchema": {"type": "object", "properties": {
                "document": document,
                "x": {"type": "number", "description": "mm"},
                "y": {"type": "number", "description": "mm"},
                "diameter": {"type": "number", "description": "Drill diameter (mm, default 3.2)"}
            }, "required": ["x", "y"]}
        }),
        json!({
            "name": "place_via",
            "description": "Place a via on a PCB with a span (from, to: copper layers, default the through span), fill, tenting and optional back-drill. The span must be a drill pair of the stackup. A laser pair gets a microvia size (from the Microvia rule) unless diameter and hole are given.",
            "inputSchema": {"type": "object", "properties": {
                "document": document,
                "x": {"type": "number", "description": "mm"},
                "y": {"type": "number", "description": "mm"},
                "from": layer("First copper layer of the span (default Top Layer)"),
                "to": layer("Last copper layer of the span (default Bottom Layer)"),
                "diameter": {"type": "number", "description": "mm"},
                "hole": {"type": "number", "description": "mm"},
                "net": prop("Net name; none when omitted"),
                "fill": {"type": "string", "enum": ["none", "plugged", "filled", "filled_capped"]},
                "tented": {"type": ["boolean", "array"], "items": {"type": "boolean"}, "description": "true/false for both sides, or [top, bottom]"},
                "backdrill": {"type": "object", "description": "{from_top, keep_layer, dia (mm)}"}
            }, "required": ["x", "y"]}
        }),
        json!({
            "name": "set_via_span",
            "description": "Change the span of a via: the via at this index, or the selected via when no index is given. The new span must be a drill pair of the stackup.",
            "inputSchema": {"type": "object", "properties": {
                "document": document,
                "index": {"type": "integer", "description": "Via index (see get_board or the vias list); the selected via when omitted"},
                "from": layer("First copper layer of the span"),
                "to": layer("Last copper layer of the span")
            }, "required": ["from", "to"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_hdi(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "get_drill_pairs" => self.mcp_get_drill_pairs(a),
            "set_drill_pairs" => self.mcp_set_drill_pairs(a),
            "place_via" => self.mcp_place_via(a),
            "place_hole" => self.mcp_place_hole(a),
            "set_via_span" => self.mcp_set_via_span(a),
            _ => return None,
        })
    }

    fn mcp_place_hole(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let x = a.get("x").and_then(Value::as_f64).map(Nm::from_mm).ok_or("'x' (mm) is required")?;
        let y = a.get("y").and_then(Value::as_f64).map(Nm::from_mm).ok_or("'y' (mm) is required")?;
        let diameter = opt_mm(a, "diameter")?.unwrap_or(Nm::from_mm(3.2));
        self.mcp_edit_pcb(id, |p| {
            p.holes.push(crate::model::BoardHole {
                shape: crate::model::HoleShape::Round,
                fab: crate::model::HoleFab::default(),
                net: crate::model::NetId::NONE,
                locked: false,
                pos: [x, y],
                diameter,
            });
            Ok(json!({"index": p.holes.len() - 1, "x": x.mm(), "y": y.mm(), "diameter": diameter.mm()}))
        })
    }

    fn mcp_get_drill_pairs(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let mut out = Err("Not a PCB".to_string());
        self.open_doc(id);
        self.with_pcb(|p, _| {
            let stack = &p.stackup;
            out = Ok(json!({
                "drill_pairs": stack.drill_pairs.iter().map(pair_json).collect::<Vec<_>>(),
                "in_effect": stack.drill_pairs_or_default().iter().map(pair_json).collect::<Vec<_>>(),
                "defaulted": stack.drill_pairs.is_empty(),
                "copper_layers": layer_names(&stack.copper_layers()),
            }));
            false
        });
        out
    }

    fn mcp_set_drill_pairs(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let list = a
            .get("pairs")
            .and_then(Value::as_array)
            .ok_or("'pairs' (a list of {from, to, laser?, backdrill?}) is required")?;
        let pairs = list.iter().map(pair_from_json).collect::<Result<Vec<_>, _>>()?;
        self.mcp_edit_pcb(id, |p| {
            check_pairs(p, &pairs)?;
            p.stackup.drill_pairs = pairs.clone();
            Ok(json!({"drill_pairs": pairs.iter().map(pair_json).collect::<Vec<_>>()}))
        })
    }

    fn mcp_place_via(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let x = a.get("x").and_then(Value::as_f64).map(Nm::from_mm).ok_or("'x' (mm) is required")?;
        let y = a.get("y").and_then(Value::as_f64).map(Nm::from_mm).ok_or("'y' (mm) is required")?;
        let diameter = opt_mm(a, "diameter")?;
        let hole = opt_mm(a, "hole")?;
        let fill = fill_arg(a)?;
        let tented = tented_arg(a)?;
        let backdrill = backdrill_arg(a)?;
        let net_name = a
            .get("net")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self.mcp_edit_pcb(id, |p| {
            let (from, to) = span_args(p, a)?;
            let net = match &net_name {
                Some(n) => p.net_by_name(n).ok_or_else(|| format!("No net called {n}"))?,
                None => NetId::NONE,
            };
            let pair = hdi::pair_of(
                &p.stackup,
                &crate::model::Via {
                    from,
                    to,
                    ..Default::default()
                },
            );
            let (dia, hole) = match (diameter, hole) {
                (Some(d), Some(h)) => (d, h),
                _ => {
                    let (ld, lh) = hdi::size_for_span(p, pair.as_ref(), Nm::from_mm(0.6), Nm::from_mm(0.3));
                    (diameter.unwrap_or(ld), hole.unwrap_or(lh))
                }
            };
            if hole >= dia {
                return Err("The hole must be smaller than the via diameter".into());
            }
            let via = crate::model::Via {
                stitch_area: None,
                locked: false,
                template: None,
                stack: crate::model::ViaStack::Simple,
                hole_tol: [crate::units::Nm::ZERO; 2],
                remove_unused_pads: false,
                connect: crate::model::PadConnect::Rule,
                classes: vec![],
                pos: [x, y],
                dia,
                hole,
                net,
                from,
                to,
                fill,
                tented,
                backdrill,
            };
            let micro = hdi::is_microvia(&p.stackup, &via);
            p.vias.push(via);
            Ok(json!({
                "index": p.vias.len() - 1,
                "span": [from.name(), to.name()],
                "microvia": micro,
                "diameter": dia.mm(),
                "hole": hole.mm(),
                "net": net_name,
            }))
        })
    }

    fn mcp_set_via_span(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        // The via to change: the index given, or the selected via.
        let mut selected = None;
        self.open_doc(id);
        self.with_pcb(|_, st| {
            selected = match st.sel {
                crate::pcb::PcbSel::Via(i) => Some(i),
                _ => None,
            };
            false
        });
        let index = match a.get("index").and_then(Value::as_u64) {
            Some(i) => i as usize,
            None => selected.ok_or("Select a via or give 'index'")?,
        };
        self.mcp_edit_pcb(id, |p| {
            if index >= p.vias.len() {
                return Err(format!("No via {index}"));
            }
            let (from, to) = span_args(p, a)?;
            let v = &mut p.vias[index];
            v.from = from;
            v.to = to;
            let micro = hdi::is_microvia(&p.stackup, &p.vias[index]);
            Ok(json!({"index": index, "span": [from.name(), to.name()], "microvia": micro}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Stackup;

    fn four_layers() -> Pcb {
        let mut p = Pcb::default();
        p.stackup = Stackup::with_copper_layers(4);
        p
    }

    #[test]
    fn a_via_span_must_be_a_defined_pair_and_defaults_to_through() {
        let mut p = four_layers();
        assert_eq!(span_args(&p, &json!({})).unwrap(), (Layer::Top, Layer::Bottom));
        assert!(
            span_args(&p, &json!({"from": "Top Layer", "to": "Mid-Layer 1"})).is_err(),
            "no blind pair defined"
        );
        p.stackup.drill_pairs = vec![DrillPair {
            from: Layer::Top,
            to: Layer::Mid(1),
            laser: true,
            backdrill: false,
        }];
        assert_eq!(
            span_args(&p, &json!({"from": "Top Layer", "to": "Mid-Layer 1"})).unwrap(),
            (Layer::Top, Layer::Mid(1))
        );
        assert!(span_args(&p, &json!({"from": "Top Layer", "to": "Top Layer"})).is_err());
    }

    #[test]
    fn drill_pairs_must_be_copper_and_not_repeated() {
        let p = four_layers();
        let ok = vec![DrillPair {
            from: Layer::Top,
            to: Layer::Mid(1),
            laser: true,
            backdrill: false,
        }];
        assert!(check_pairs(&p, &ok).is_ok());
        let dup = vec![
            ok[0],
            DrillPair {
                from: Layer::Mid(1),
                to: Layer::Top,
                laser: false,
                backdrill: false,
            },
        ];
        assert!(check_pairs(&p, &dup).is_err());
        let mask = vec![DrillPair {
            from: Layer::TopSolder,
            to: Layer::Bottom,
            laser: false,
            backdrill: false,
        }];
        assert!(check_pairs(&p, &mask).is_err());
        assert!(pair_from_json(&json!({"from": "Top Layer", "to": "Top Layer"})).is_err());
    }
}
