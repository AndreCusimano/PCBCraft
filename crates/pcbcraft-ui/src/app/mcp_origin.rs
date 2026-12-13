//! MCP tools for origin and jump: `set_origin`, `reset_origin`, `jump`.
//!
//! Coordinates in these tools are absolute board millimetres (x right, y down from the board's
//! top-left corner), as in `get_pcb`; the user origin only changes what the editor displays (y up
//! from the display origin, the bottom-left corner until the origin is set). The
//! origin changes go through `mcp_edit_pcb` (one undo step). Jumps move the view (2D) and change no
//! board data. `pcb_origin_menu_state` gives the Edit menu its enabled states.

use super::*;
use crate::pcb::origin;
use crate::pcb::PcbSel;
use serde_json::{json, Value};

fn o_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A required finite number (mm).
fn o_num(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("'{k}' (a number, mm) is required"))
}

/// An optional finite number (mm); absent or null is `None`.
fn o_opt_num(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => o_num(a, k).map(Some),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "set_origin",
            "description": "Sets the user origin of a board (Edit > Origin > Set) to a point in absolute board millimetres (x right, y down from the top-left corner). The editor shows coordinates relative to it with y up, and the status bar, Properties and PnP file follow it. Board data is not moved. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB name (e.g. DemoBoard.PcbDoc); defaults to the open board"},
                    "x": {"type": "number", "description": "Origin x in board mm"},
                    "y": {"type": "number", "description": "Origin y in board mm"}
                },
                "required": ["x", "y"]
            }
        }),
        json!({
            "name": "reset_origin",
            "description": "Puts the user origin of a board back at its bottom-left corner, the default display origin (Edit > Origin > Reset). One undo step, and nothing when the origin is not set.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB name; defaults to the open board"}
                },
                "required": []
            }
        }),
        json!({
            "name": "jump",
            "description": "Moves the view of a board (Edit > Jump) and shows the 2D board. Give a component (centres on it; with pad, centres on that pad; the component is selected), else a net (highlights it and zooms to its copper), else x and y in absolute board mm (centres there). Changes no board data.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB name; defaults to the open board"},
                    "x": {"type": "number", "description": "Board x in mm, with y, when no component or net is given"},
                    "y": {"type": "number", "description": "Board y in mm"},
                    "component": {"type": "string", "description": "Designator (e.g. R1)"},
                    "net": {"type": "string", "description": "Net name, case-sensitive (e.g. GND)"},
                    "pad": {"type": "string", "description": "Pad number of the component (e.g. 1); needs component"}
                },
                "required": []
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_origin(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "set_origin" => Some(self.mcp_set_origin(a)),
            "reset_origin" => Some(self.mcp_reset_origin(a)),
            "jump" => Some(self.mcp_jump(a)),
            _ => None,
        }
    }

    /// Edit menu states of the open board: (origin is set, a component is selected, the selection has a net).
    pub(super) fn pcb_origin_menu_state(&self) -> (bool, bool, bool) {
        let Some(id) = self.active else { return (false, false, false) };
        let (Some(DocKind::Pcb(p)), Some(st)) = (find_doc(&self.ws, id).map(|d| &d.kind), self.states.get(&id)) else {
            return (false, false, false);
        };
        let fp = matches!(st.pcb.sel, PcbSel::Fp(_));
        (p.origin_set, fp, origin::selection_net(p, &st.pcb).is_some())
    }

    fn mcp_set_origin(&mut self, a: &Value) -> Result<Value, String> {
        let (x, y) = (o_num(a, "x")?, o_num(a, "y")?);
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let target = [Nm::from_mm(x), Nm::from_mm(y)];
        let changed = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => !p.origin_set || p.origin != target,
            _ => return Err("Not a PCB".into()),
        };
        if changed {
            self.mcp_edit_pcb(id, |p| {
                origin::set_origin(p, target);
                Ok::<Value, String>(Value::Null)
            })?;
        }
        Ok(
            json!({"document": name, "origin": [x, y], "changed": changed, "note": "x and y are absolute board mm; the editor shows coordinates relative to this origin"}),
        )
    }

    fn mcp_reset_origin(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let changed = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p.origin_set,
            _ => return Err("Not a PCB".into()),
        };
        if changed {
            self.mcp_edit_pcb(id, |p| {
                origin::reset_origin(p);
                Ok::<Value, String>(Value::Null)
            })?;
        }
        let disp = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => origin::display_origin(p),
            _ => [Nm::ZERO; 2],
        };
        Ok(json!({"document": name, "display_origin": [disp[0].mm64(), disp[1].mm64()], "origin_set": false, "changed": changed}))
    }

    fn mcp_jump(&mut self, a: &Value) -> Result<Value, String> {
        let comp = o_str(a, "component");
        let net = o_str(a, "net");
        let pad = o_str(a, "pad");
        let xy = (o_opt_num(a, "x")?, o_opt_num(a, "y")?);
        if pad.is_some() && comp.is_none() {
            return Err("'pad' needs 'component' (the designator the pad belongs to)".into());
        }
        if comp.is_none() && net.is_none() && (xy.0.is_none() || xy.1.is_none()) {
            return Err("Give a component, a net, or x and y (absolute board mm)".into());
        }
        let id = self.mcp_find_doc(a, Some(2))?;
        self.open_doc(id);
        let mut out: Result<Value, String> = Err("Not a PCB".into());
        self.with_pcb(|p, st| {
            out = jump_on(p, st, comp, net, pad, xy);
            false
        });
        out
    }
}

/// Runs a jump on board `p` and its view state; component first, then net, then location.
fn jump_on(p: &Pcb, st: &mut PcbState, comp: Option<&str>, net: Option<&str>, pad: Option<&str>, xy: (Option<f64>, Option<f64>)) -> Result<Value, String> {
    if let Some(des) = comp {
        return match pad {
            Some(pn) => {
                let at = origin::jump_pad(st, p, des, pn)?;
                Ok(json!({"jumped": "pad", "component": des, "pad": pn, "x": at.x as f64, "y": at.y as f64}))
            }
            None => {
                let i = origin::jump_component(st, p, des)?;
                let f = &p.footprints[i];
                Ok(json!({"jumped": "component", "component": f.designator, "x": f.pos[0].mm64(), "y": f.pos[1].mm64()}))
            }
        };
    }
    if let Some(n) = net {
        origin::jump_net(st, p, n)?;
        return Ok(json!({"jumped": "net", "net": n}));
    }
    let (Some(x), Some(y)) = xy else {
        return Err("Give x and y (absolute board mm)".into());
    };
    origin::jump_location(st, p, x as f32, y as f32);
    Ok(json!({"jumped": "location", "x": x, "y": y}))
}
