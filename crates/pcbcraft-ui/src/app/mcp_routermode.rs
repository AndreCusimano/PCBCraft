//! MCP tools for routermode: the routing mode of the Route tool and its options.
//! `set_router_mode` picks the mode (the same as Shift+R), `get_router_options` reads the options and
//! `set_router_options` changes them; the options apply to the routes started after the change.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::pcb::route_tool::{self, RouteOptions, WidthSource};
use crate::route::{CornerStyle, RouterMode};
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn arg_bool(a: &Value, k: &str) -> Result<Option<bool>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("'{k}' must be true or false")),
    }
}

/// A positive length in mm (the range the Properties panel allows is wider; this only rejects nonsense).
fn arg_mm(a: &Value, k: &str) -> Result<Option<f32>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x > 0.0 && x <= 50.0 => Ok(Some(x as f32)),
            _ => Err(format!("'{k}' must be a length in mm, above 0 and up to 50")),
        },
    }
}

fn options_json(mode: RouterMode, o: &RouteOptions) -> Value {
    json!({
        "mode": mode.name(),
        "remove_loops": o.remove_loops,
        "corners": o.corners.name(),
        "width_source": o.width.name(),
        "custom_width_mm": o.custom_width,
        "via_from_rule": o.via_from_rule,
        "custom_via_dia_mm": o.custom_via[0],
        "custom_via_hole_mm": o.custom_via[1],
    })
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let modes = json!(["ignore", "walkaround", "push", "hug"]);
    let corners = json!(["45", "90", "any", "arc45", "arcany"]);
    vec![
        json!({
            "name": "set_router_mode",
            "description": "Sets the routing mode of the interactive Route tool, the same as Shift+R: 'ignore' (straight lines that ignore obstacles; DRC flags them), 'walkaround' (default; the path walks around obstacles), 'push' (push-and-shove) or 'hug' (the walkaround pulled tight against obstacles). The mode is kept until the Route tool is left.",
            "inputSchema": {"type": "object", "properties": {"document": doc.clone(), "mode": {"type": "string", "enum": modes.clone()}}, "required": ["mode"]}
        }),
        json!({
            "name": "get_router_options",
            "description": "Reads the options of the Route tool: the routing mode, remove loops, corner style (45, 90, any, arc45, arcany), the width source (rule, preferred or custom) and the custom width, and the via size (from the rule, or the custom diameter and hole).",
            "inputSchema": {"type": "object", "properties": {"document": doc.clone()}}
        }),
        json!({
            "name": "set_router_options",
            "description": "Changes the options of the Route tool; the arguments not given keep their value. They apply to the routes started after the change (the mode also changes the route in progress). Width source 'rule' is the preferred width of the net's Width rule, 'preferred' the editor's Route Width, 'custom' the width_mm given. Via size from the rule is the smallest RoutingVias size; otherwise the via diameter and hole given.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc,
                    "mode": {"type": "string", "enum": modes},
                    "remove_loops": {"type": "boolean"},
                    "corners": {"type": "string", "enum": corners},
                    "width_source": {"type": "string", "enum": ["rule", "preferred", "custom"]},
                    "width_mm": {"type": "number", "description": "Custom width in mm (used with width_source 'custom')"},
                    "via_from_rule": {"type": "boolean"},
                    "via_dia_mm": {"type": "number", "description": "Custom via diameter in mm (used when via_from_rule is false)"},
                    "via_hole_mm": {"type": "number", "description": "Custom via hole in mm (used when via_from_rule is false)"}
                }
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_routermode(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_router_mode" => Some(self.set_router_mode(a)),
            "get_router_options" => Some(self.get_router_options(a)),
            "set_router_options" => Some(self.set_router_options(a)),
            _ => None,
        }
    }

    fn set_router_mode(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = arg_str(a, "mode").ok_or("'mode' is required: ignore, walkaround, push or hug")?;
        let mode = RouterMode::from_name(name).ok_or_else(|| format!("Unknown mode '{name}': use ignore, walkaround, push or hug"))?;
        let st = self.state(id);
        route_tool::set_mode(&mut st.pcb, mode);
        Ok(json!({"mode": mode.name()}))
    }

    fn get_router_options(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let st = self.state(id);
        Ok(options_json(st.pcb.route_ctx.mode, &st.pcb.route_opts))
    }

    fn set_router_options(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        // Every argument is checked before anything changes.
        let mode = match arg_str(a, "mode") {
            Some(n) => Some(RouterMode::from_name(n).ok_or_else(|| format!("Unknown mode '{n}': use ignore, walkaround, push or hug"))?),
            None => None,
        };
        let corners = match arg_str(a, "corners") {
            Some(n) => Some(CornerStyle::from_name(n).ok_or_else(|| format!("Unknown corners '{n}': use 45, 90, any, arc45 or arcany"))?),
            None => None,
        };
        let width = match arg_str(a, "width_source") {
            Some(n) => Some(WidthSource::from_name(n).ok_or_else(|| format!("Unknown width_source '{n}': use rule, preferred or custom"))?),
            None => None,
        };
        let remove_loops = arg_bool(a, "remove_loops")?;
        let via_from_rule = arg_bool(a, "via_from_rule")?;
        let custom_width = arg_mm(a, "width_mm")?;
        let via_dia = arg_mm(a, "via_dia_mm")?;
        let via_hole = arg_mm(a, "via_hole_mm")?;

        let st = self.state(id);
        if let Some(m) = mode {
            route_tool::set_mode(&mut st.pcb, m);
        }
        let o = &mut st.pcb.route_opts;
        if let Some(v) = remove_loops {
            o.remove_loops = v;
        }
        if let Some(c) = corners {
            o.corners = c;
        }
        if let Some(w) = width {
            o.width = w;
        }
        if let Some(w) = custom_width {
            o.custom_width = w;
        }
        if let Some(v) = via_from_rule {
            o.via_from_rule = v;
        }
        if let Some(d) = via_dia {
            o.custom_via[0] = d;
        }
        if let Some(h) = via_hole {
            o.custom_via[1] = h;
        }
        Ok(options_json(st.pcb.route_ctx.mode, &st.pcb.route_opts))
    }
}
