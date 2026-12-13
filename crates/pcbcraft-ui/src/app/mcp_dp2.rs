//! MCP tools for dp2: differential pairs on several layers (`route_diff_pair`, the only
//! router of pairs by name) and their coupling check.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::Layer;
use crate::route::diffpair2;
use serde_json::{json, Value};

/// Rounds to 1 micrometre, for the MCP output in mm.
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Layers named in `allow_layers` (copper layer names such as "Top", "Mid1", "Bottom"); empty when absent.
fn layers_arg(a: &Value) -> Result<Vec<Layer>, String> {
    let Some(list) = a.get("allow_layers").and_then(Value::as_array) else {
        return Ok(vec![]);
    };
    list.iter()
        .map(|v| {
            let s = v.as_str().ok_or("'allow_layers' must be a list of layer names")?;
            Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))
        })
        .collect()
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "route_diff_pair",
            "description": "Routes both nets of a differential pair on several copper layers. Each connection is routed on one layer where both ends have copper; if none works, it is routed as two halves joined by a pair of vias placed side by side across the direction of travel (pitch = via diameter + Clearance), with the drill span of the stackup for both layers. Width and gap per layer come from the impedance profile that applies to the pair (its applies_to names the pair or the net class), else from the DiffPairsRouting rule. Adds the tracks and vias to the board (undo removes them). Returns per connection the layers, width, gap and their source, plus the counts. Fails with an error when no clear route exists on the allowed layers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "pair": {"type": "string", "description": "Name of the differential pair"},
                    "allow_layers": {"type": "array", "items": {"type": "string"}, "description": "Copper layers the pair may use (e.g. [\"Top\", \"Bottom\"]); default all copper layers"}
                },
                "required": ["pair"]
            }
        }),
        json!({
            "name": "diff_pair_check",
            "description": "Coupling and matching report per differential pair: P and N lengths, skew (|P - N|, the input for length tuning), coupled and uncoupled length (the larger of P and N, compared with the DiffPairsRouting rule's max uncoupled length), and the copper places where P and N come closer than the gap of their layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "Document file name or id; defaults to the open PCB"},
                    "pair": {"type": "string", "description": "Only this pair (default: all pairs)"}
                }
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_dp2(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "route_diff_pair" | "route_diff_pair_ml" => Some(self.route_diff_pair_ml(a)),
            "diff_pair_check" => Some(self.diff_pair_check(a)),
            _ => None,
        }
    }

    fn route_diff_pair_ml(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let pair = a
            .get("pair")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'pair' (a differential pair name) is required")?
            .to_string();
        let allow = layers_arg(a)?;
        self.mcp_edit_pcb(id, |pcb| {
            let rep = diffpair2::route_pair_ml(pcb, &pair, &allow)?;
            let routes: Vec<Value> = rep
                .routes
                .iter()
                .map(|r| {
                    json!({
                        "layers": r.layers.iter().map(|l| l.name()).collect::<Vec<_>>(),
                        "geometry": r.geoms.iter().map(|(l, g)| json!({
                            "layer": l.name(),
                            "width_mm": r3(g.width.mm64()),
                            "gap_mm": r3(g.gap.mm64()),
                            "source": g.source,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({
                "pair": rep.pair,
                "connections_routed": rep.connections,
                "tracks_added": rep.tracks_added,
                "vias_added": rep.vias_added,
                "layer_changes": rep.layer_changes,
                "routes": routes,
            }))
        })
    }

    fn diff_pair_check(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let only = a
            .get("pair")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let pcb = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => return Err("The document is not a PCB".into()),
        };
        let mut pairs = vec![];
        for dp in pcb.diff_pairs.iter().filter(|d| only.as_ref().is_none_or(|o| d.name.eq_ignore_ascii_case(o))) {
            let c = diffpair2::check_pair(pcb, dp);
            pairs.push(json!({
                "pair": c.pair,
                "positive_mm": r3(c.p_mm),
                "negative_mm": r3(c.n_mm),
                "skew_mm": r3(c.skew_mm),
                "coupled_mm": r3(c.coupled_mm),
                "uncoupled_mm": r3(c.uncoupled_mm),
                "max_uncoupled_mm": r3(c.max_uncoupled_mm),
                "uncoupled_ok": c.uncoupled_ok,
                "gap_ok": c.gap_violations.is_empty(),
                "gap_violations": c.gap_violations.iter().map(|v| json!({
                    "layer": v.layer.name(),
                    "required_mm": r3(v.required_mm),
                    "found_mm": r3(v.found_mm),
                })).collect::<Vec<_>>(),
            }));
        }
        if only.is_some() && pairs.is_empty() {
            return Err(format!("No differential pair called '{}'", a.get("pair").and_then(Value::as_str).unwrap_or("")));
        }
        Ok(json!({ "pairs": pairs }))
    }
}
