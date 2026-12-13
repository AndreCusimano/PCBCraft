//! MCP tools for bus routing: route_bus routes several connections between two rows of pads as
//! parallel tracks with a constant pitch. Tool schemas in `tools()`, handled in `call_bus`.

use super::*;
use crate::model::Layer;
use crate::model::NetId;
use crate::route::bus::{route_bus, BusMember, BusRequest, Lane};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A length given in mm (a JSON number).
fn arg_mm(a: &Value, k: &str) -> Result<Option<Nm>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x > 0.0 => Ok(Some(Nm::from_mm(x))),
            _ => Err(format!("'{k}' must be a positive length in mm")),
        },
    }
}

/// Pad position and net of `DESIGNATOR.PIN` (e.g. "J1.3").
fn pad_at(pcb: &Pcb, spec: &str) -> Result<(Pt, NetId), String> {
    let (des, pin) = spec.rsplit_once('.').ok_or_else(|| format!("'{spec}' must be DESIGNATOR.PIN, e.g. J1.3"))?;
    let fi = pcb
        .footprints
        .iter()
        .position(|f| f.designator.eq_ignore_ascii_case(des))
        .ok_or_else(|| format!("No footprint with designator '{des}'"))?;
    let f = &pcb.footprints[fi];
    let def = pcb.def_of(f).ok_or_else(|| format!("{des} has no footprint definition"))?;
    let pd = def.pads.iter().find(|p| p.number == pin).ok_or_else(|| format!("{des} has no pad '{pin}'"))?;
    Ok((crate::route::auto::pad_world(f, pd.pos), pcb.pad_net(f, pin)))
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "route_bus",
        "description": "Bus routing (multi-trace, Interactive Multi-Routing style): routes several connections whose start pads lie along one row as parallel tracks on one copper layer, in the order of the row, with a constant pitch. Give either 'connections' (a list of [net, 'DESIGNATOR.PIN', 'DESIGNATOR.PIN']) or 'from'/'from_pins' and 'to'/'to_pins' (two components with pin lists, paired in order; the nets are the pads' nets). The path of the bus is found with a virtual track as wide as the whole bus, so it walks around other copper; each track is an offset of that path with mitred 45° corners; pads reach the bus by 45° fan-outs. A connection whose lane is blocked is routed on its own and reported as a warning; one that cannot be routed at all is reported as failed. Pitch defaults to width + clearance (plus 20 µm); width defaults to the widest preferred width of the nets. Adds the tracks to the board (undo removes them). Returns the members (lane: bus / individual / failed), the pitch, the width and the warnings.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                "connections": {
                    "type": "array",
                    "description": "Connections in bus order along the start row: [net name, 'DESIGNATOR.PIN' start, 'DESIGNATOR.PIN' end]",
                    "items": {"type": "array", "items": {"type": "string"}, "minItems": 3, "maxItems": 3}
                },
                "from": {"type": "string", "description": "Designator of the start component (with from_pins)"},
                "from_pins": {"type": "array", "items": {"type": "string"}, "description": "Start pins, in bus order"},
                "to": {"type": "string", "description": "Designator of the end component (with to_pins)"},
                "to_pins": {"type": "array", "items": {"type": "string"}, "description": "End pins, paired with from_pins"},
                "pitch": {"type": "number", "description": "Centre-to-centre pitch of the tracks in mm (default width + clearance + 0.02 mm)"},
                "width": {"type": "number", "description": "Track width in mm (default: the widest preferred width of the nets)"},
                "layer": {"type": "string", "description": "Copper layer of the bus, e.g. Top Layer (default)"}
            }
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_bus(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "route_bus" => Some(self.route_bus_tool(a)),
            _ => None,
        }
    }

    fn route_bus_tool(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let layer_name = arg_text(a, "layer").unwrap_or("Top Layer");
        let layer = match Layer::from_name(layer_name) {
            Some(l) if l.is_copper() => l,
            _ => return Err(format!("'layer' must be a copper layer (e.g. 'Top Layer'), not '{layer_name}'")),
        };
        let width = arg_mm(a, "width")?;
        let pitch = arg_mm(a, "pitch")?;

        // The connections: either a list of [net, from, to], or two components with pin lists.
        let mut conns: Vec<(Option<String>, String, String)> = Vec::new();
        if let Some(list) = a.get("connections").and_then(Value::as_array) {
            for c in list {
                let v: Vec<&str> = c.as_array().map(|x| x.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                if v.len() != 3 {
                    return Err("each connection must be [net, 'DESIGNATOR.PIN', 'DESIGNATOR.PIN']".into());
                }
                conns.push((Some(v[0].to_string()), v[1].to_string(), v[2].to_string()));
            }
        } else {
            let from = arg_text(a, "from").ok_or("give 'connections', or 'from' with 'from_pins' and 'to' with 'to_pins'")?;
            let to = arg_text(a, "to").ok_or("'to' (a designator) is required with 'from'")?;
            let pins = |k: &str| -> Result<Vec<String>, String> {
                a.get(k)
                    .and_then(Value::as_array)
                    .map(|x| x.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .ok_or_else(|| format!("'{k}' must list the pins (strings)"))
            };
            let (fp, tp) = (pins("from_pins")?, pins("to_pins")?);
            if fp.len() != tp.len() {
                return Err("'from_pins' and 'to_pins' must have the same length".into());
            }
            for (x, y) in fp.iter().zip(tp.iter()) {
                conns.push((None, format!("{from}.{x}"), format!("{to}.{y}")));
            }
        }

        self.mcp_edit_pcb(id, |p| {
            let mut members = Vec::with_capacity(conns.len());
            for (net_name, from, to) in &conns {
                let (fa, fnet) = pad_at(p, from)?;
                let (ta, tnet) = pad_at(p, to)?;
                let net = match net_name {
                    Some(name) => p.net_by_name(name).ok_or_else(|| format!("No net called {name}"))?,
                    None if !fnet.is_none() => fnet,
                    None => tnet,
                };
                if net.is_none() {
                    return Err(format!("{from} has no net: name the net in the connection"));
                }
                members.push(BusMember { net, start: fa, end: ta });
            }
            let req = BusRequest { members, layer, width, pitch };
            let r = route_bus(p, &req)?;
            let lane = |l: Lane| match l {
                Lane::OnBus => "bus",
                Lane::Individual => "individual",
                Lane::Failed => "failed",
            };
            let out_members: Vec<Value> = r
                .members
                .iter()
                .map(|m| {
                    let name = p.net(m.net).map_or_else(String::new, |n| n.name.clone());
                    json!({"net": name, "lane": lane(m.lane), "length_mm": m.length_mm})
                })
                .collect();
            let added = r.tracks.len();
            p.tracks.extend(r.tracks);
            Ok(json!({
                "tracks_added": added,
                "pitch_mm": r.pitch.mm64(),
                "width_mm": r.width.mm64(),
                "members": out_members,
                "warnings": r.warnings,
            }))
        })
    }
}
