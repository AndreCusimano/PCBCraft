//! MCP tools for PCB multi-selection. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::model::{DocKind, Pcb};
use crate::pcb::selection;
use crate::pcb::{PcbSel, PcbState};
use crate::units::Nm;
use eframe::egui::pos2;
use serde_json::{json, Value};

/// Object kinds addressed by an index in an item: {"track": 3} and so on.
/// Constructor of an object from its index.
type KindCtor = fn(usize) -> PcbSel;

const KINDS: [(&str, KindCtor); 16] = [
    ("track", PcbSel::Track),
    ("via", PcbSel::Via),
    ("text", PcbSel::Text),
    ("arc", PcbSel::Arc),
    ("fill", PcbSel::Fill),
    ("region", PcbSel::Region),
    ("line", PcbSel::Line),
    ("keepout", PcbSel::KeepOut),
    ("dimension", PcbSel::Dimension),
    ("room", PcbSel::Room),
    ("pour", PcbSel::Pour),
    ("hole", PcbSel::Hole),
    ("pour_cutout", PcbSel::PourCutout),
    ("note", PcbSel::Note),
    ("graphic", PcbSel::Graphic),
    ("stitch_area", PcbSel::StitchArea),
];

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let item = json!({
        "type": "object",
        "description": "One object: {\"footprint\": \"R1\"} (by designator), {\"pad\": [\"R1\", \"1\"]} (the footprint of that pad), or one index key: track, via, text, arc, fill, region, line, keepout, dimension, room, pour, hole or pour_cutout (index in the board's list), e.g. {\"track\": 3}."
    });
    let flag = |d: &str| json!({"type": "boolean", "description": d});
    let mm = |d: &str| json!({"type": "number", "description": d});
    vec![
        json!({
            "name": "select_objects",
            "description": "Selects the given board objects. Replaces the selection, or adds to it with add: true. The last object becomes the primary one. Opens the board.",
            "inputSchema": {
                "type": "object",
                "properties": {"document": doc.clone(), "items": {"type": "array", "items": item}, "add": flag("Add to the current selection instead of replacing it")},
                "required": ["items"]
            }
        }),
        json!({
            "name": "select_in_rect",
            "description": "Selects the objects in a rectangle (board millimetres). Corners left to right select the objects lying entirely inside; with touching: true, the objects whose bounding box touches the rectangle (what a right-to-left drag does). add: true keeps the current selection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc.clone(), "x1": mm("First corner, x (mm)"), "y1": mm("First corner, y (mm)"),
                    "x2": mm("Opposite corner, x (mm)"), "y2": mm("Opposite corner, y (mm)"),
                    "touching": flag("Select the objects that touch the rectangle instead of the ones inside it"),
                    "add": flag("Add to the current selection instead of replacing it")
                },
                "required": ["x1", "y1", "x2", "y2"]
            }
        }),
        json!({
            "name": "get_selection",
            "description": "The selected board objects (kind, index, designator, bounding box in mm), the primary one and the count.",
            "inputSchema": {"type": "object", "properties": {"document": doc.clone()}, "required": []}
        }),
        json!({
            "name": "move_selection",
            "description": "Moves every selected board object by dx, dy (mm) as one undo step. Components of a selected room move with it.",
            "inputSchema": {
                "type": "object",
                "properties": {"document": doc.clone(), "dx": mm("Move along x (mm)"), "dy": mm("Move along y (mm)")},
                "required": ["dx", "dy"]
            }
        }),
        json!({
            "name": "delete_selection",
            "description": "Deletes every selected board object as one undo step, and clears the selection.",
            "inputSchema": {"type": "object", "properties": {"document": doc}, "required": []}
        }),
    ]
}

/// The object an item names on `pcb`.
fn resolve_item(pcb: &Pcb, item: &Value) -> Result<PcbSel, String> {
    if let Some(d) = item.get("footprint").and_then(Value::as_str) {
        return pcb
            .footprints
            .iter()
            .position(|f| f.designator == d)
            .map(PcbSel::Fp)
            .ok_or_else(|| format!("No footprint {d} on this board"));
    }
    if let Some(p) = item.get("pad").and_then(Value::as_array) {
        let des = p.first().and_then(Value::as_str).unwrap_or("");
        return pcb
            .footprints
            .iter()
            .position(|f| f.designator == des)
            .map(PcbSel::Fp)
            .ok_or_else(|| format!("No footprint {des} on this board"));
    }
    for (key, ctor) in KINDS {
        if let Some(n) = item.get(key).and_then(Value::as_u64) {
            let s = ctor(n as usize);
            return if selection::exists(pcb, s) {
                Ok(s)
            } else {
                Err(format!("No {key} {n} on this board"))
            };
        }
    }
    Err(format!("Unknown item {item}: use footprint, pad, or one of track, via, text, arc, fill, region, line, keepout, dimension, room, pour, hole, pour_cutout, note, graphic"))
}

/// Index of an object in its kind's list (0 for none).
fn index_of(s: PcbSel) -> usize {
    match s {
        PcbSel::None => 0,
        PcbSel::Fp(i)
        | PcbSel::Pad(i, _)
        | PcbSel::Track(i)
        | PcbSel::TrackSeg(i, _)
        | PcbSel::Via(i)
        | PcbSel::Text(i)
        | PcbSel::Arc(i)
        | PcbSel::Fill(i)
        | PcbSel::Region(i)
        | PcbSel::Line(i)
        | PcbSel::KeepOut(i)
        | PcbSel::Dimension(i)
        | PcbSel::Room(i)
        | PcbSel::Pour(i)
        | PcbSel::Hole(i)
        | PcbSel::PourCutout(i)
        | PcbSel::Note(i)
        | PcbSel::Graphic(i)
        | PcbSel::StitchArea(i)
        | PcbSel::FpDesignator(i) => i,
    }
}

/// One object as JSON: kind, index, designator (footprints) and bounding box in millimetres.
fn describe(pcb: &Pcb, s: PcbSel) -> Value {
    let mut v = json!({"kind": selection::kind_name(s), "index": index_of(s)});
    if let PcbSel::Fp(i) = s {
        if let Some(f) = pcb.footprints.get(i) {
            v["designator"] = json!(f.designator);
        }
    }
    if let Some(b) = selection::object_bbox(pcb, s) {
        v["bbox"] = json!([b.min.x, b.min.y, b.max.x, b.max.y]);
    }
    v
}

/// The selection of a board as the tools answer it.
fn sel_json(name: &str, pcb: &Pcb, st: &PcbState) -> Value {
    let sels = selection::selected(st);
    json!({
        "document": name,
        "count": sels.len(),
        "primary": (st.sel != PcbSel::None).then(|| describe(pcb, st.sel)),
        "items": sels.iter().map(|s| describe(pcb, *s)).collect::<Vec<_>>(),
    })
}

fn arg_mm(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (mm) is required"))
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_pcbsel(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "select_objects" => self.mcp_select_objects(a),
            "select_in_rect" => self.mcp_select_in_rect(a),
            "get_selection" => self.mcp_get_selection(a),
            "move_selection" => self.mcp_move_selection(a),
            "delete_selection" => self.mcp_delete_selection(a),
            _ => return None,
        };
        Some(r)
    }

    fn board_of(&self, id: u64) -> Option<&Pcb> {
        match find_doc(&self.ws, id).map(|d| &d.kind)? {
            DocKind::Pcb(p) => Some(p),
            _ => None,
        }
    }

    fn board_name(&self, id: u64) -> String {
        find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default()
    }

    /// The objects selected on board `id` (none when the board has no state yet).
    fn sel_of(&self, id: u64) -> Vec<PcbSel> {
        self.states.get(&id).map(|s| selection::selected(&s.pcb)).unwrap_or_default()
    }

    fn mcp_select_objects(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let add = a.get("add").and_then(Value::as_bool).unwrap_or(false);
        let items = a.get("items").and_then(Value::as_array).ok_or("'items' (a list of objects) is required")?;
        let pcb = self.board_of(id).ok_or("The document is not a PCB")?;
        let list = items.iter().map(|it| resolve_item(pcb, it)).collect::<Result<Vec<PcbSel>, String>>()?;
        let name = self.board_name(id);
        self.open_doc(id);
        let mut out = Err("The document is not a PCB".to_string());
        self.with_pcb(|p, st| {
            let mut sel = if add { selection::selected(st) } else { vec![] };
            for s in &list {
                if !sel.contains(s) {
                    sel.push(*s);
                }
            }
            selection::select_list(st, sel);
            out = Ok(sel_json(&name, p, st));
            false
        });
        out
    }

    fn mcp_select_in_rect(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let (x1, y1, x2, y2) = (arg_mm(a, "x1")?, arg_mm(a, "y1")?, arg_mm(a, "x2")?, arg_mm(a, "y2")?);
        let touching = a.get("touching").and_then(Value::as_bool).unwrap_or(false);
        let add = a.get("add").and_then(Value::as_bool).unwrap_or(false);
        let (min, max) = (pos2(x1 as f32, y1 as f32), pos2(x2 as f32, y2 as f32));
        let name = self.board_name(id);
        self.open_doc(id);
        let mut out = Err("The document is not a PCB".to_string());
        self.with_pcb(|p, st| {
            let found = selection::objects_in_rect(p, min, max, touching);
            selection::select_band(st, found, add);
            out = Ok(sel_json(&name, p, st));
            false
        });
        out
    }

    fn mcp_get_selection(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let name = self.board_name(id);
        let pcb = self.board_of(id).ok_or("The document is not a PCB")?;
        Ok(match self.states.get(&id) {
            Some(s) => sel_json(&name, pcb, &s.pcb),
            None => json!({"document": name, "count": 0, "primary": null, "items": []}),
        })
    }

    fn mcp_move_selection(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let (dx, dy) = (arg_mm(a, "dx")?, arg_mm(a, "dy")?);
        let sels = self.sel_of(id);
        if sels.is_empty() {
            return Err("Nothing is selected on the board".into());
        }
        let name = self.board_name(id);
        let d = [Nm::from_mm(dx), Nm::from_mm(dy)];
        self.mcp_edit_pcb(id, |p| {
            if selection::translate_all(p, &sels, d) {
                Ok(json!(true))
            } else {
                Err("Nothing moved (dx and dy are zero?)".to_string())
            }
        })?;
        Ok(json!({"document": name, "moved": sels.len(), "dx": dx, "dy": dy}))
    }

    fn mcp_delete_selection(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let sels = self.sel_of(id);
        if sels.is_empty() {
            return Err("Nothing is selected on the board".into());
        }
        let name = self.board_name(id);
        let deleted = self.mcp_edit_pcb(id, |p| Ok(json!(selection::delete_objects(p, &sels))))?;
        selection::clear(&mut self.state(id).pcb);
        Ok(json!({"document": name, "deleted": deleted}))
    }
}
