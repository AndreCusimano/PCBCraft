//! MCP tools for the routing mode: `set_route_mode` picks the mode of the Route tool. The push-and-shove
//! track tool is `shove_track`, in `mcp_shove2.rs`.

use super::*;
use crate::pcb::route_tool;
use crate::route::RouterMode;
use serde_json::{json, Value};

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    vec![json!({
        "name": "set_route_mode",
        "description": "Sets the routing mode of the interactive Route tool (the same as Shift+R while routing): 'walkaround' (default; the path walks around obstacles), 'hug' (the walkaround pulled tight against obstacles), 'push' (a straight 45-degree line, each click committed with push-and-shove) or 'ignore' (a straight line committed without a clearance check). The mode is kept until the tool changes.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "document": doc,
                "mode": {"type": "string", "enum": ["ignore", "walkaround", "push", "hug"]}
            },
            "required": ["mode"]
        }
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_shove(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_route_mode" => Some(self.set_route_mode(a)),
            _ => None,
        }
    }

    fn set_route_mode(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = arg_str(a, "mode").ok_or("'mode' is required: ignore, walkaround, push or hug")?;
        let mode = RouterMode::from_name(name).ok_or_else(|| format!("Unknown mode '{name}': use ignore, walkaround, push or hug"))?;
        let st = self.state(id);
        route_tool::set_mode(&mut st.pcb, mode);
        Ok(json!({"mode": mode.name()}))
    }
}
