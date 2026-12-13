//! MCP tools for the track widths of impedance profiles: `impedance_width` reads the width and gap a
//! net takes on a layer from the profile that applies to it; `set_profile_applies_to` sets the net classes
//! and differential pairs a profile applies to. Schemas in `tools()`, handling in `call_impwidth`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::impwidth;
use crate::model::{DocKind, Layer, Pcb};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "impedance_width",
            "description": "Track width and pair gap (mm) that a net takes on a copper layer from the impedance profile of the stack-up that applies to it (the profile's applies_to names the net's class or a differential pair of the net). The width is the layer's configured width, or the width that meets the profile target when that is 0. Returns the profile name too; width_mm is null when no profile applies on that layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB document file name or id; defaults to the open PCB"},
                    "net": {"type": "string", "description": "Name of the net"},
                    "layer": {"type": "string", "description": "Copper layer, e.g. Top Layer (default)"}
                },
                "required": ["net"]
            }
        }),
        json!({
            "name": "set_profile_applies_to",
            "description": "Sets the net classes and differential pair names an impedance profile applies to (replaces the list). Routing then takes the profile's width (and pair gap) on each layer for those nets, and the ImpedanceWidth DRC rule checks their tracks. Returns the nets now affected and any names that are neither a net class nor a pair.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB document file name or id; defaults to the open PCB"},
                    "profile": {"type": "string", "description": "Name of the impedance profile"},
                    "names": {"type": "array", "items": {"type": "string"}, "description": "Net class and differential pair names (empty list = no net)"}
                },
                "required": ["profile", "names"]
            }
        }),
    ]
}

fn text(a: &Value, k: &str) -> Option<String> {
    a.get(k).and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_impwidth(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "impedance_width" => Some(self.impedance_width(a)),
            "set_profile_applies_to" => Some(self.set_profile_applies_to(a)),
            _ => None,
        }
    }

    fn impedance_width(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let net_name = text(a, "net").ok_or("'net' (a net name) is required")?;
        let layer_name = text(a, "layer").unwrap_or_else(|| "Top Layer".into());
        let layer = match Layer::from_name(&layer_name) {
            Some(l) if l.is_copper() => l,
            _ => return Err(format!("'layer' must be a copper layer (e.g. 'Top Layer'), not '{layer_name}'")),
        };
        let pcb: &Pcb = match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => p,
            _ => return Err("Not a PCB".into()),
        };
        let net = pcb.net_by_name(&net_name).ok_or_else(|| format!("No net called {net_name}"))?;
        let profile = impwidth::profile_on(pcb, net, layer).map(|(p, _)| p.name.clone());
        let width = impwidth::width_for(pcb, net, layer);
        Ok(json!({
            "net": net_name,
            "layer": layer.name(),
            "width_mm": width.map(|(w, _)| w.mm64()),
            "gap_mm": width.and_then(|(_, g)| g).map(|g| g.mm64()),
            "profile": profile,
        }))
    }

    fn set_profile_applies_to(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let profile = text(a, "profile").ok_or("'profile' (a profile name) is required")?;
        let raw = a
            .get("names")
            .and_then(Value::as_array)
            .ok_or("'names' (an array of net class and pair names) is required")?;
        let mut names: Vec<String> = vec![];
        for n in raw.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
            }
        }
        self.mcp_edit_pcb(id, move |p| {
            let idx = p
                .stackup
                .impedance
                .iter()
                .position(|pr| pr.name.eq_ignore_ascii_case(&profile))
                .ok_or_else(|| format!("no profile called '{profile}'"))?;
            let classes: Vec<String> = p.net_classes.iter().map(|c| c.name.clone()).collect();
            let pairs: Vec<String> = p.diff_pairs.iter().map(|d| d.name.clone()).collect();
            let unknown: Vec<String> = names.iter().filter(|n| !classes.contains(n) && !pairs.contains(n)).cloned().collect();
            p.stackup.impedance[idx].applies_to = names.clone();
            let tags = impwidth::net_tags(p);
            let nets: Vec<String> = impwidth::affected_nets(&tags, &names)
                .into_iter()
                .filter_map(|n| p.net(n).map(|net| net.name.clone()))
                .collect();
            Ok(json!({"profile": profile, "applies_to": names, "nets": nets, "unknown": unknown}))
        })
    }
}
