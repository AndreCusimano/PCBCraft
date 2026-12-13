//! MCP tools for xsignal: xSignals between two components, their lengths, and tuning
//! of a net, an xSignal or a differential pair to a target length.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::board::length::{self, TuneSpec, TuneStyle, TuneTarget};
use crate::board::xsignals;
use crate::units::Nm;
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

fn req_mm(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number, mm) is required"))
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
            "name": "create_xsignals",
            "description": "Create xSignals between two components: one per pin pair joined by a copper net or a chain of two-pin series parts (R, C, L, FB) between them. Existing pairs are skipped. Undoable.",
            "inputSchema": schema(json!({
                "document": doc.clone(),
                "from": {"type": "string", "description": "Designator of the first component, e.g. U1"},
                "to": {"type": "string", "description": "Designator of the second component, e.g. U2"},
            }), &["from", "to"]),
        }),
        json!({
            "name": "xsignal_lengths",
            "description": "xSignals of a PCB: from and to pins, length in mm along the copper (track segments, arcs, via barrels; the series parts count as zero), vias and series parts crossed.",
            "inputSchema": schema(json!({"document": doc.clone()}), &[]),
        }),
        json!({
            "name": "tune_length",
            "description": "Tune a net, an xSignal or a differential pair to a target length in mm with bumps (accordion, trombone or sawtooth) on track segments that have room, checked against the other copper. Pairs get coupled bumps first, then the shorter leg gets its skew bumps. Final lengths within 0.05 mm, no new Clearance errors; nothing changes on failure. Undoable.",
            "inputSchema": schema(json!({
                "document": doc,
                "target": {"type": "string", "enum": ["net", "xsignal", "pair"], "description": "What to tune"},
                "name": {"type": "string", "description": "Net name, xSignal name or differential pair name"},
                "target_mm": {"type": "number", "description": "Target length in mm"},
                "style": {"type": "string", "enum": ["accordion", "trombone", "sawtooth"], "description": "Bump style (default accordion)"},
                "amplitude": {"type": "number", "description": "Largest bump height in mm (default 1.0)"},
                "spacing": {"type": "number", "description": "Bump width in mm: flat top, lobe width or tooth base (default 0.4)"},
                "min_radius": {"type": "number", "description": "Corner radius of the bumps in mm, 0 = sharp (default 0)"},
            }), &["target", "name", "target_mm"]),
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_xsignal(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(tool, "create_xsignals" | "xsignal_lengths" | "tune_length" | "tune_length2") {
            return None;
        }
        Some(self.xsignal_call(tool, a))
    }

    fn xsignal_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "create_xsignals" => {
                let from = req_str(a, "from")?;
                let to = req_str(a, "to")?;
                self.mcp_edit_pcb(id, |pcb| {
                    let names = xsignals::create_xsignals(pcb, from, to)?;
                    Ok(json!({"created": names.len(), "names": names, "total": pcb.xsignals.len()}))
                })
            }
            "xsignal_lengths" => {
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
                let rows: Vec<Value> = pcb
                    .xsignals
                    .iter()
                    .map(|xs| {
                        let head = json!({
                            "name": xs.name,
                            "from": format!("{}.{}", xs.from.0, xs.from.1),
                            "to": format!("{}.{}", xs.to.0, xs.to.1),
                            "group": xs.group,
                        });
                        match xsignals::xsignal_path(pcb, xs) {
                            Ok(p) => {
                                let mut v = head;
                                v["length_mm"] = json!(r3(p.length_mm));
                                v["vias"] = json!(p.vias);
                                v["parts"] = json!(p.parts);
                                v
                            }
                            Err(e) => {
                                let mut v = head;
                                v["error"] = json!(e);
                                v
                            }
                        }
                    })
                    .collect();
                Ok(json!({"document": d.name, "count": rows.len(), "xsignals": rows}))
            }
            "tune_length" | "tune_length2" => {
                let kind = req_str(a, "target")?;
                let name = req_str(a, "name")?;
                let target_mm = req_mm(a, "target_mm")?;
                let style = match a.get("style") {
                    None | Some(Value::Null) => TuneStyle::Accordion,
                    Some(v) => v.as_str().and_then(TuneStyle::parse).ok_or("'style' must be accordion, trombone or sawtooth")?,
                };
                let amplitude = opt_mm(a, "amplitude", 1.0)?;
                let spacing = opt_mm(a, "spacing", 0.4)?;
                let min_radius = opt_mm(a, "min_radius", 0.0)?;
                if !(amplitude.is_finite() && amplitude > 0.0) {
                    return Err("'amplitude' must be positive".into());
                }
                if !(spacing.is_finite() && spacing > 0.0) {
                    return Err("'spacing' must be positive".into());
                }
                if !(min_radius.is_finite() && min_radius >= 0.0) {
                    return Err("'min_radius' must not be negative".into());
                }
                let spec = TuneSpec {
                    style,
                    amplitude: Nm::from_mm(amplitude),
                    spacing: Nm::from_mm(spacing),
                    min_radius: Nm::from_mm(min_radius),
                };
                self.mcp_edit_pcb(id, |pcb| {
                    let target = match kind {
                        "net" => TuneTarget::Net(pcb.net_by_name(name).ok_or_else(|| format!("No net called '{name}'"))?),
                        "xsignal" => TuneTarget::XSignal(
                            pcb.xsignals
                                .iter()
                                .position(|x| x.name == name)
                                .ok_or_else(|| format!("No xSignal called '{name}'"))?,
                        ),
                        "pair" => TuneTarget::Pair(
                            pcb.diff_pairs
                                .iter()
                                .position(|d| d.name == name)
                                .ok_or_else(|| format!("No differential pair called '{name}'"))?,
                        ),
                        other => return Err(format!("'target' must be net, xsignal or pair, not '{other}'")),
                    };
                    let out = length::tune_to(pcb, target, target_mm, &spec)?;
                    let lengths: Vec<Value> = out.lengths.iter().map(|(n, l)| json!({"name": n, "length_mm": r3(*l)})).collect();
                    Ok(json!({
                        "target": kind,
                        "name": name,
                        "target_mm": target_mm,
                        "style": format!("{:?}", style).to_lowercase(),
                        "amplitude_mm": amplitude,
                        "spacing_mm": spacing,
                        "min_radius_mm": min_radius,
                        "bumps_placed": out.placed,
                        "lengths": lengths,
                    }))
                })
            }
            _ => Err(format!("unknown xSignal tool '{tool}'")),
        }
    }
}
