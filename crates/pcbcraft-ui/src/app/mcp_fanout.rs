//! MCP tools for fanout. Add tool schemas to `tools()` and handle them in `call_fanout`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

use crate::model::Pcb;
use crate::route::fanout::{self, Direction, FanoutOptions, FanoutReport, SpanKind};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn flag(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}

/// Options shared by both tools. Missing keys take their defaults (out, no via-in-pad, all nets,
/// through vias).
fn options(a: &Value) -> Result<FanoutOptions, String> {
    let direction = match a.get("direction").and_then(Value::as_str).unwrap_or("out") {
        "out" => Direction::Out,
        "in" => Direction::In,
        "alternating" => Direction::Alternating,
        other => return Err(format!("'direction' is out, in or alternating, not '{other}'")),
    };
    let span = match a.get("span").and_then(Value::as_str).unwrap_or("through") {
        "through" => SpanKind::Through,
        "microvia" => SpanKind::Microvia,
        other => return Err(format!("'span' is through or microvia, not '{other}'")),
    };
    let on = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    Ok(FanoutOptions {
        direction,
        via_in_pad: on("via_in_pad"),
        power_only: on("power_only"),
        span,
    })
}

fn designator(a: &Value) -> Result<String, String> {
    a.get("designator")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "'designator' (the component, e.g. U1) is required".into())
}

fn find_fp(pcb: &Pcb, des: &str) -> Result<usize, String> {
    pcb.footprints
        .iter()
        .position(|f| f.designator == des)
        .ok_or_else(|| format!("No component called '{des}' on this board"))
}

fn report_json(rep: &FanoutReport, pcb: &Pcb) -> Value {
    let net = |id| pcb.net(id).map(|n| n.name.clone()).unwrap_or_default();
    json!({
        "fanned": rep.fanned.iter().map(|f| json!({
            "pad": f.pad,
            "net": net(f.net),
            "method": format!("{:?}", f.method),
            "via": f.via.map(|p| [p[0].mm64(), p[1].mm64()]),
        })).collect::<Vec<_>>(),
        "skipped": rep.skipped.iter().map(|s| json!({"pad": s.pad, "net": net(s.net), "reason": s.reason})).collect::<Vec<_>>(),
        "vias_added": rep.vias_added,
        "tracks_added": rep.tracks_added,
    })
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let document = "PCB file name or id; defaults to the open PCB";
    let designator = "Component designator, e.g. U1";
    let direction = json!({"type": "string", "enum": ["out", "in", "alternating"], "description": "Vias out from the component centre (default), in towards it, or alternating (staggered, for QFN-style rows)"});
    let span = json!({"type": "string", "enum": ["through", "microvia"], "description": "Through vias (default) or a microvia to the next copper layer when the stackup has a laser pair"});
    vec![
        json!({
            "name": "fanout_component",
            "description": "Fan out the SMD pads of a component: a dogbone (stub and via) per netted pad, a via in the pad, or a via alone on a plane net. Pads that get nothing are listed with the reason. Undoable.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "designator": prop(designator),
                "direction": direction,
                "via_in_pad": flag("A via at the centre of each pad (filled and capped) instead of a dogbone"),
                "power_only": flag("Only power and plane nets (GND, VCC-style names, or a net on a plane layer)"),
                "span": span
            }, "required": ["designator"]}
        }),
        json!({
            "name": "bga_escape",
            "description": "Escape a ball grid: outer balls leave on the surface layer with no via (straight out, or sideways into a channel and out), other balls dogbone into the via channels between balls. With via_in_pad every netted ball gets a via at its centre. Pads that get nothing are listed with the reason. Undoable.",
            "inputSchema": {"type": "object", "properties": {
                "document": prop(document),
                "designator": prop(designator),
                "direction": direction,
                "via_in_pad": flag("A via at the centre of every netted ball (filled and capped), for fine pitch"),
                "power_only": flag("Only power and plane nets"),
                "span": span
            }, "required": ["designator"]}
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_fanout(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "fanout_component" => self.mcp_fanout_component(a),
            "bga_escape" => self.mcp_bga_escape(a),
            _ => return None,
        })
    }

    fn mcp_fanout_component(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let des = designator(a)?;
        let opts = options(a)?;
        self.mcp_edit_pcb(id, |pcb| {
            let i = find_fp(pcb, &des)?;
            let rep = fanout::fanout_component(pcb, i, &opts)?;
            Ok(report_json(&rep, pcb))
        })
    }

    fn mcp_bga_escape(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let des = designator(a)?;
        let opts = options(a)?;
        self.mcp_edit_pcb(id, |pcb| {
            let i = find_fp(pcb, &des)?;
            let rep = fanout::bga_escape(pcb, i, &opts)?;
            Ok(report_json(&rep, pcb))
        })
    }
}
