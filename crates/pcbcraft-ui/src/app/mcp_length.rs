//! MCP tools for lengths, differential pairs, matched lengths. The tune tool is `tune_length`
//! in `mcp_xsignal.rs` (the newer one, which also tunes pairs and xSignals). Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::length;
use serde_json::{json, Value};

/// Rounds to 1 micrometre, for the MCP output in mm.
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn req_str<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("'{k}' (text) is required"))
}

/// An optional length in mm, `default` when absent.
fn opt_mm(a: &Value, k: &str, default: f64) -> Result<f64, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().ok_or_else(|| format!("'{k}' must be a number (mm)")),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let schema = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required});
    vec![
        json!({
            "name": "net_length",
            "description": "Routed copper length of a net in mm: track segments, copper arcs and the barrel of each via (full stackup between the outermost copper layers the net touches there). Pad-to-pad distances are not included.",
            "inputSchema": schema(json!({"document": doc.clone(), "net": {"type": "string", "description": "Net name"}}), &["net"]),
        }),
        json!({
            "name": "add_diff_pair",
            "description": "Declare a differential pair from two existing nets. Undoable.",
            "inputSchema": schema(json!({
                "document": doc.clone(),
                "name": {"type": "string", "description": "Pair name"},
                "positive": {"type": "string", "description": "Positive net name"},
                "negative": {"type": "string", "description": "Negative net name"},
            }), &["name", "positive", "negative"]),
        }),
        json!({
            "name": "diff_pair_report",
            "description": "Differential pairs of a PCB: P and N lengths in mm, the uncoupled length (P track length with no N track on the same layer at width+gap, +/-0.1 mm) and whether it is within the DiffPairsRouting max uncoupled rule.",
            "inputSchema": schema(json!({"document": doc.clone()}), &[]),
        }),
        json!({
            "name": "add_length_group",
            "description": "Declare a matched-length group of nets. target in mm; omit or 0 = the longest net of the group. Undoable.",
            "inputSchema": schema(json!({
                "document": doc.clone(),
                "name": {"type": "string", "description": "Group name"},
                "nets": {"type": "array", "items": {"type": "string"}, "description": "Net names"},
                "target": {"type": "number", "description": "Target length in mm (0 or absent = the longest net)"},
            }), &["name", "nets"]),
        }),
        json!({
            "name": "matched_length_report",
            "description": "Matched-length groups of a PCB: per net its length, the group target and whether it is within the MatchedLengths tolerance.",
            "inputSchema": schema(json!({"document": doc.clone()}), &[]),
        }),
        json!({
            "name": "equalize_net_lengths",
            "description": "Equalize Net Lengths: in every matched-length group, lengthen the nets shorter than the target (the group's target, or its longest net) with bumps. Nets within the MatchedLengths tolerance are left alone. Returns the nets tuned and the ones that failed. One undo step.",
            "inputSchema": schema(json!({"document": doc}), &[]),
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_length(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(
            tool,
            "net_length" | "add_diff_pair" | "diff_pair_report" | "add_length_group" | "matched_length_report" | "equalize_net_lengths"
        ) {
            return None;
        }
        Some(self.length_call(tool, a))
    }

    fn length_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "net_length" => {
                let net = req_str(a, "net")?;
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
                let nid = pcb.net_by_name(net).ok_or_else(|| format!("No net called '{net}'"))?;
                Ok(json!({"document": d.name, "net": net, "length_mm": r3(length::net_length(pcb, nid))}))
            }
            "diff_pair_report" => {
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
                let max_of = |pos: &str| {
                    let props = crate::model::rules::ObjectProps {
                        net: Some(pos.to_string()),
                        ..Default::default()
                    };
                    pcb.rules.diff_pair(&props).2.mm64()
                };
                let pairs: Vec<Value> = length::diff_pair_report(pcb)
                    .into_iter()
                    .map(|(name, p_len, n_len, uncoupled)| {
                        let positive = pcb
                            .diff_pairs
                            .iter()
                            .find(|x| x.name == name)
                            .and_then(|x| pcb.net(x.positive))
                            .map_or(String::new(), |n| n.name.clone());
                        let max = max_of(&positive);
                        json!({
                            "name": name,
                            "positive_mm": r3(p_len),
                            "negative_mm": r3(n_len),
                            "uncoupled_mm": r3(uncoupled),
                            "max_uncoupled_mm": r3(max),
                            "within_rule": uncoupled <= max + 1e-9,
                        })
                    })
                    .collect();
                Ok(json!({"document": d.name, "count": pairs.len(), "pairs": pairs}))
            }
            "matched_length_report" => {
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
                let rows: Vec<Value> = length::matched_length_report(pcb)
                    .into_iter()
                    .map(|(group, net, len, target, ok)| {
                        json!({"group": group, "net": net, "length_mm": r3(len), "target_mm": r3(target), "within_tolerance": ok})
                    })
                    .collect();
                Ok(json!({"document": d.name, "count": rows.len(), "nets": rows}))
            }
            "add_diff_pair" => {
                let name = req_str(a, "name")?;
                let p = req_str(a, "positive")?;
                let n = req_str(a, "negative")?;
                self.mcp_edit_pcb(id, |pcb| {
                    length::add_diff_pair(pcb, name, p, n)?;
                    Ok(json!({"added": "differential pair", "name": name, "positive": p, "negative": n}))
                })
            }
            "add_length_group" => {
                let name = req_str(a, "name")?;
                let list = a.get("nets").and_then(Value::as_array).ok_or("'nets' (a list of net names) is required")?;
                let nets: Vec<&str> = list
                    .iter()
                    .map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or("'nets' must be a list of net names"))
                    .collect::<Result<_, _>>()?;
                let target = opt_mm(a, "target", 0.0)?;
                self.mcp_edit_pcb(id, |pcb| {
                    length::add_length_group(pcb, name, &nets, target)?;
                    Ok(json!({"added": "length group", "name": name, "nets": nets, "target_mm": target}))
                })
            }
            "equalize_net_lengths" => self.mcp_edit_pcb(id, |pcb| {
                let o = super::dlg_teardrops::equalize_lengths(pcb)?;
                Ok(json!({"groups": o.groups, "tuned": o.tuned, "failed": o.failed}))
            }),
            _ => Err(format!("unknown length tool '{tool}'")),
        }
    }
}
