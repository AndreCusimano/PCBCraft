//! MCP tools for solder mask and paste: the expansion of each pad as it resolves now (with
//! where it comes from), and the pad's own overrides on a footprint definition.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::maskpaste;
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

/// A pad number given as text or as a JSON number.
fn pad_arg(a: &Value) -> Option<String> {
    match a.get("pad")? {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    vec![
        json!({
            "name": "get_mask_paste",
            "description": "Solder mask and paste expansion of every pad of a placed component, as they resolve now: the pad's own value (mask_expansion when not 0, paste_expansion when not null), else the SolderMaskExpansion / PasteMaskExpansion rule for the pad's scope, else the default (mask 0.05 mm, paste 0 mm). Each row says where the value came from (pad, rule <name> or default).",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "designator": prop("Component designator, e.g. U1")
            }, "required": ["designator"]}
        }),
        json!({
            "name": "set_pad_mask_paste",
            "description": "Set a pad's own mask and paste overrides on a footprint definition (all placed components of that footprint). mask_expansion in mm: 0 means no pad value (the rules decide). paste_expansion in mm; null means no pad value (the rules decide). paste: whether the pad gets a paste opening.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "footprint": prop("Footprint definition name, e.g. R_0603"),
                "pad": {"type": ["string", "number"], "description": "Pad number in the definition"},
                "mask_expansion": {"type": "number", "description": "Mask opening growth per side in mm (0 = from the rules; negative shrinks)"},
                "paste": {"type": "boolean", "description": "Whether the pad gets a paste opening (default unchanged)"},
                "paste_expansion": {"type": ["number", "null"], "description": "Paste opening growth per side in mm (negative shrinks); null = from the rules"}
            }, "required": ["footprint", "pad"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_maskpaste(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "get_mask_paste" => self.mcp_get_mask_paste(a),
            "set_pad_mask_paste" => self.mcp_set_pad_mask_paste(a),
            _ => return None,
        })
    }

    fn mcp_get_mask_paste(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let designator = a
            .get("designator")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'designator' is required")?;
        let d = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .ok_or("No such document")?;
        let DocKind::Pcb(pcb) = &d.kind else {
            return Err("The document is not a PCB".into());
        };
        let fp = pcb
            .footprints
            .iter()
            .find(|f| f.designator == designator)
            .ok_or_else(|| format!("No component '{designator}'"))?;
        let def = pcb.def_of(fp).ok_or("The component's footprint has no definition")?;
        let pads: Vec<Value> = def
            .pads
            .iter()
            .map(|pad| {
                let (m, ms) = maskpaste::mask_expansion_src(pcb, fp, pad);
                let (p, ps) = maskpaste::paste_expansion_src(pcb, fp, pad);
                json!({
                    "number": pad.number,
                    "layers": format!("{:?}", pad.layers),
                    "mask_expansion": m.mm64(),
                    "mask_source": ms.label(),
                    "paste_opening": pad.paste && pad.layers != PadLayers::Through,
                    "paste_expansion": p.mm64(),
                    "paste_source": ps.label(),
                })
            })
            .collect();
        Ok(json!({"designator": designator, "footprint": fp.footprint, "pads": pads}))
    }

    fn mcp_set_pad_mask_paste(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = a
            .get("footprint")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'footprint' (the definition name) is required")?
            .to_string();
        let number = pad_arg(a).ok_or("'pad' is required (pad number)")?;
        let mask = match a.get("mask_expansion") {
            None => None,
            Some(v) => Some(v.as_f64().ok_or("'mask_expansion' must be a number (mm)")?),
        };
        let paste = match a.get("paste") {
            None => None,
            Some(v) => Some(v.as_bool().ok_or("'paste' must be true or false")?),
        };
        // Outer None: key absent. Some(None): explicit null (from the rules).
        let paste_exp: Option<Option<f64>> = match a.get("paste_expansion") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(v) => Some(Some(v.as_f64().ok_or("'paste_expansion' must be a number (mm) or null")?)),
        };
        if mask.is_none() && paste.is_none() && paste_exp.is_none() {
            return Err("Give at least one of mask_expansion, paste, paste_expansion".into());
        }
        self.mcp_edit_pcb(id, |pcb| {
            let def = pcb.fp_defs.get_mut(&name).ok_or_else(|| format!("No footprint definition '{name}'"))?;
            let pad = def
                .pads
                .iter_mut()
                .find(|p| p.number == number)
                .ok_or_else(|| format!("No pad '{number}' in {name}"))?;
            if let Some(m) = mask {
                pad.mask_expansion = Nm::from_mm(m);
            }
            if let Some(p) = paste {
                pad.paste = p;
            }
            if let Some(e) = paste_exp {
                pad.paste_expansion = e.map(Nm::from_mm);
            }
            Ok(json!({
                "footprint": name,
                "pad": number,
                "mask_expansion": pad.mask_expansion.mm64(),
                "paste": pad.paste,
                "paste_expansion": pad.paste_expansion.map(|e| e.mm64()),
            }))
        })
    }
}
