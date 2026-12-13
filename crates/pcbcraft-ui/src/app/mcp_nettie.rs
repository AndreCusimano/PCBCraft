//! MCP tools for nettie: the net-tie groups of a footprint definition, a two-pad
//! net-tie footprint builder, and the list of a board's net-tie footprints with the nets they join.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::conn_ties;
use crate::units::Nm;
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The 'groups' argument: a list of lists of pad numbers.
fn groups_arg(a: &Value) -> Result<Vec<Vec<String>>, String> {
    let arr = a
        .get("groups")
        .and_then(Value::as_array)
        .ok_or("'groups' is required: a list of pad-number lists, e.g. [[\"1\", \"2\"]] (an empty list clears them)")?;
    arr.iter()
        .map(|g| {
            let items = g.as_array().ok_or("each net-tie group is a list of pad numbers")?;
            Ok(items.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect())
        })
        .collect()
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "set_net_tie",
            "description": "Set the net-tie groups of a footprint definition on the PCB: groups of pad numbers that may carry different nets (e.g. AGND and DGND joined by a copper bridge drawn in the footprint). Each group needs two different pads that exist in the definition, and a pad belongs to one group only; an empty list clears them. Optionally flags a library component as a net-tie ('component' with 'net_tie', default true), so its schematic pins raise no ERC conflict. The change goes through undo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "footprint": {"type": "string", "description": "Footprint definition name on the board (e.g. NT-2)"},
                    "groups": {"type": "array", "items": {"type": "array", "items": {"type": "string"}}, "description": "Net-tie groups, e.g. [[\"1\", \"2\"]]"},
                    "component": {"type": "string", "description": "Optional library component name to flag as a net-tie"},
                    "net_tie": {"type": "boolean", "description": "Value of the flag for 'component' (default true)"}
                },
                "required": []
            }
        }),
        json!({
            "name": "make_net_tie_footprint",
            "description": "Make a two-pad net-tie footprint on the PCB: SMD pads '1' and '2' at -/+ pitch/2 on the X axis, joined by a copper bridge of the given width on Top, with net_ties [[\"1\", \"2\"]]. Replaces a definition of the same name. The change goes through undo.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "name": {"type": "string", "description": "Name of the footprint definition"},
                    "pitch_mm": {"type": "number", "description": "Centre distance of the two pads (default 2.0)"},
                    "pad_width_mm": {"type": "number", "description": "Pad width along X (default 0.6)"},
                    "pad_height_mm": {"type": "number", "description": "Pad height along Y (default 0.8)"},
                    "bridge_width_mm": {"type": "number", "description": "Width of the copper bridge (default 0.3)"}
                },
                "required": ["name"]
            }
        }),
        json!({
            "name": "get_net_ties",
            "description": "List the net-tie footprints of a PCB: for each, its designator, footprint, the copper layers of its bridge, and per group the pads, the nets they carry and whether they join two different nets (a group that does not is a NetTie warning in the design rule check).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"}
                },
                "required": []
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_nettie(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_net_tie" => Some(self.mcp_set_net_tie(a)),
            "make_net_tie_footprint" => Some(self.mcp_make_net_tie_footprint(a)),
            "get_net_ties" => Some(self.mcp_get_net_ties(a)),
            _ => None,
        }
    }

    fn mcp_set_net_tie(&mut self, a: &Value) -> Result<Value, String> {
        let component = arg_str(a, "component").map(str::to_string);
        let footprint = arg_str(a, "footprint").map(str::to_string);
        if footprint.is_none() && component.is_none() {
            return Err("Give 'footprint' (a footprint definition name) and/or 'component' (a library component name)".into());
        }
        let mut out = json!({});
        if let Some(name) = footprint {
            let groups = groups_arg(a)?;
            let id = self.mcp_find_doc(a, Some(2))?;
            out = self.mcp_edit_pcb(id, |p| {
                let def = p
                    .fp_defs
                    .get_mut(&name)
                    .ok_or_else(|| format!("No footprint definition called '{name}' on this board"))?;
                conn_ties::validate_groups(def, &groups)?;
                def.net_ties = groups.clone();
                Ok(json!({"footprint": name, "groups": groups}))
            })?;
        }
        if let Some(name) = component {
            let flag = a.get("net_tie").and_then(Value::as_bool).unwrap_or(true);
            let i = self.lib.find(&name).ok_or_else(|| format!("No library component called '{name}'"))?;
            self.lib.items[i].net_tie = flag;
            self.lib.save()?;
            out["component"] = json!({"name": name, "net_tie": flag, "library": self.lib.file().display().to_string()});
        }
        Ok(out)
    }

    fn mcp_make_net_tie_footprint(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
        let mm = |k: &str, default: f64| -> Result<Nm, String> {
            let v = a.get(k).and_then(Value::as_f64).unwrap_or(default);
            if v > 0.0 {
                Ok(Nm::from_mm(v))
            } else {
                Err(format!("'{k}' must be above zero"))
            }
        };
        let (pitch, pw, ph, bw) = (
            mm("pitch_mm", 2.0)?,
            mm("pad_width_mm", 0.6)?,
            mm("pad_height_mm", 0.8)?,
            mm("bridge_width_mm", 0.3)?,
        );
        if pitch.0 <= pw.0 {
            return Err("'pitch_mm' must be larger than 'pad_width_mm' so the pads do not overlap".into());
        }
        let def = conn_ties::two_pad_net_tie(&name, pitch, [pw, ph], bw);
        self.mcp_edit_pcb(id, |p| {
            let replaced = p.fp_defs.insert(name.clone(), def.clone()).is_some();
            Ok(json!({"footprint": name, "pads": ["1", "2"], "groups": def.net_ties, "replaced": replaced}))
        })
    }

    fn mcp_get_net_ties(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let (doc, board) = match find_doc(&self.ws, id) {
            Some(d) => match &d.kind {
                DocKind::Pcb(p) => (d.name.clone(), p),
                _ => return Err("The document is not a PCB".into()),
            },
            None => return Err("The document is not a PCB".into()),
        };
        let net_name = |n: crate::model::NetId| board.net(n).map_or(format!("net {}", n.0), |x| x.name.clone());
        let mut list = vec![];
        for (fi, f) in board.footprints.iter().enumerate() {
            let groups = conn_ties::groups_of(board, fi);
            if groups.is_empty() {
                continue;
            }
            let bridge_layers: Vec<String> = conn_ties::bridges(board, fi).iter().map(|(l, _)| l.name()).collect();
            let groups_json: Vec<Value> = groups
                .iter()
                .map(|g| {
                    json!({
                        "pads": g.pads,
                        "nets": g.nets.iter().map(|&n| net_name(n)).collect::<Vec<String>>(),
                        "joins_two_nets": g.joins_two_nets(),
                    })
                })
                .collect();
            list.push(json!({
                "designator": f.designator,
                "footprint": f.footprint,
                "bridge_layers": bridge_layers,
                "groups": groups_json,
            }));
        }
        Ok(json!({"document": doc, "count": list.len(), "net_ties": list}))
    }
}
