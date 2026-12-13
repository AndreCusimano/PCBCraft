//! MCP tools for schematic multi-selection: select objects, select by rectangle, read the
//! selection, move and delete it. Moves and deletes are one undo step each.

use super::*;
use crate::sheet::selection;
use serde_json::{json, Value};

type R = Result<Value, String>;

const KINDS: [&str; 18] = [
    "part",
    "part_designator",
    "part_comment",
    "wire",
    "label",
    "junction",
    "no_erc",
    "param_set",
    "diff_pair_mark",
    "port",
    "off_sheet",
    "bus",
    "bus_entry",
    "sheet_symbol",
    "sheet_entry",
    "text",
    "note",
    "drawing",
];

fn need_f(a: &Value, k: &str) -> Result<f32, String> {
    a.get(k)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .ok_or_else(|| format!("'{k}' (a number) is required"))
}

fn kind_name(s: Sel) -> &'static str {
    match s {
        Sel::Part(_) => "part",
        Sel::Wire(_) => "wire",
        Sel::Label(_) => "label",
        Sel::Junction(_) => "junction",
        Sel::NoErc(_) => "no_erc",
        Sel::ParamSet(_) => "param_set",
        Sel::DiffPairMark(_) => "diff_pair_mark",
        Sel::Port(_) => "port",
        Sel::OffSheet(_) => "off_sheet",
        Sel::Bus(_) => "bus",
        Sel::BusEntry(_) => "bus_entry",
        Sel::SheetSymbol(_) => "sheet_symbol",
        Sel::SheetEntry(..) => "sheet_entry",
        Sel::Text(_) => "text",
        Sel::Note(_) => "note",
        Sel::Drawing(_) => "drawing",
        Sel::PartText(_, crate::sheet::part_text::PartTextKind::Designator) => "part_designator",
        Sel::PartText(_, crate::sheet::part_text::PartTextKind::Comment) => "part_comment",
        Sel::None => "none",
    }
}

/// (index, sheet symbol index for a sheet entry).
fn index_of(s: Sel) -> (usize, Option<usize>) {
    match s {
        Sel::SheetEntry(sy, e) => (e, Some(sy)),
        Sel::Part(i)
        | Sel::Wire(i)
        | Sel::Label(i)
        | Sel::Junction(i)
        | Sel::NoErc(i)
        | Sel::ParamSet(i)
        | Sel::DiffPairMark(i)
        | Sel::Port(i)
        | Sel::OffSheet(i) => (i, None),
        Sel::Bus(i) | Sel::BusEntry(i) | Sel::SheetSymbol(i) | Sel::Text(i) | Sel::Note(i) | Sel::Drawing(i) => (i, None),
        Sel::PartText(i, _) => (i, None),
        Sel::None => (0, None),
    }
}

/// One object as MCP reports it: kind, index, and bounds in sheet units.
fn sel_json(sheet: &Sheet, s: Sel) -> Value {
    let (i, sym) = index_of(s);
    let mut o = json!({"kind": kind_name(s), "index": i});
    if let Some(sy) = sym {
        o["symbol"] = json!(sy);
    }
    if let Some(b) = selection::selection_bbox(sheet, &[s]) {
        o["bbox"] = json!([b.min.x, b.min.y, b.max.x, b.max.y]);
    }
    o
}

/// The selection: count, primary object and every member.
fn state_json(sheet: &Sheet, st: &SheetState) -> Value {
    let set = selection::current(st);
    let items: Vec<Value> = set.iter().map(|s| sel_json(sheet, *s)).collect();
    let primary = if st.sel != Sel::None { sel_json(sheet, st.sel) } else { Value::Null };
    json!({"count": set.len(), "primary": primary, "items": items})
}

fn parse_sel(v: &Value) -> Result<Sel, String> {
    let kind = v.get("kind").and_then(Value::as_str).ok_or("each item needs a 'kind'")?;
    let index = v.get("index").and_then(Value::as_u64).ok_or("each item needs an 'index'")? as usize;
    Ok(match kind {
        "part" => Sel::Part(index),
        "wire" => Sel::Wire(index),
        "label" => Sel::Label(index),
        "junction" => Sel::Junction(index),
        "no_erc" => Sel::NoErc(index),
        "param_set" => Sel::ParamSet(index),
        "diff_pair_mark" => Sel::DiffPairMark(index),
        "port" => Sel::Port(index),
        "off_sheet" => Sel::OffSheet(index),
        "bus" => Sel::Bus(index),
        "bus_entry" => Sel::BusEntry(index),
        "sheet_symbol" => Sel::SheetSymbol(index),
        "sheet_entry" => {
            let sy = v
                .get("symbol")
                .and_then(Value::as_u64)
                .ok_or("a sheet_entry needs 'symbol' (its sheet symbol index)")? as usize;
            Sel::SheetEntry(sy, index)
        }
        "text" => Sel::Text(index),
        "note" => Sel::Note(index),
        "drawing" => Sel::Drawing(index),
        "part_designator" => Sel::PartText(index, crate::sheet::part_text::PartTextKind::Designator),
        "part_comment" => Sel::PartText(index, crate::sheet::part_text::PartTextKind::Comment),
        other => return Err(format!("Unknown kind '{other}' ({})", KINDS.join(", "))),
    })
}

/// The items of `select_sheet_objects`, each checked against the sheet.
fn parse_items(a: &Value, sheet: &Sheet) -> Result<Vec<Sel>, String> {
    let items = a.get("items").and_then(Value::as_array).ok_or("'items' must be a list")?;
    let mut out = vec![];
    for it in items {
        let s = parse_sel(it)?;
        if selection::selection_bbox(sheet, &[s]).is_none() {
            let (i, _) = index_of(s);
            return Err(format!("No {} with index {i} in this schematic", kind_name(s)));
        }
        out.push(s);
    }
    Ok(out)
}

fn rect_args(a: &Value) -> Result<(eframe::egui::Pos2, eframe::egui::Pos2), String> {
    let (x1, y1, x2, y2) = (need_f(a, "x1")?, need_f(a, "y1")?, need_f(a, "x2")?, need_f(a, "y2")?);
    Ok((eframe::egui::pos2(x1, y1), eframe::egui::pos2(x2, y2)))
}

/// Applies one selection tool to the sheet of the document. Returns the result and whether the sheet
/// changed (a move or a delete, one undo step).
fn sel_apply(tool: &str, a: &Value, s: &mut Sheet, st: &mut SheetState) -> (R, bool) {
    match tool {
        "select_sheet_objects" => match parse_items(a, s) {
            Ok(v) => {
                let primary = v.first().copied().unwrap_or(Sel::None);
                selection::store(st, v, primary);
                (Ok(state_json(s, st)), false)
            }
            Err(e) => (Err(e), false),
        },
        "select_sheet_rect" => {
            let (p1, p2) = match rect_args(a) {
                Ok(r) => r,
                Err(e) => return (Err(e), false),
            };
            let touching = a.get("touching").and_then(Value::as_bool).unwrap_or(false);
            let add = a.get("add").and_then(Value::as_bool).unwrap_or(false);
            let found = selection::objects_in_rect(s, p1, p2, touching);
            let primary = found.last().copied().unwrap_or(st.sel);
            let mut v = if add { selection::current(st) } else { vec![] };
            v.extend(found.iter().copied());
            selection::store(st, v, primary);
            (Ok(state_json(s, st)), false)
        }
        "get_sheet_selection" => (Ok(state_json(s, st)), false),
        "move_sheet_selection" => {
            let (dx, dy) = match (need_f(a, "dx"), need_f(a, "dy")) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(e), _) | (_, Err(e)) => return (Err(e), false),
            };
            let n = selection::current(st).len();
            if n == 0 {
                return (Err("Nothing is selected".into()), false);
            }
            if !selection::move_selection(s, st, eframe::egui::Vec2::new(dx, dy)) {
                return (Err("The selection has no bounds to move".into()), false);
            }
            (Ok(json!({"moved": n, "selection": state_json(s, st)})), true)
        }
        "delete_sheet_selection" => {
            let n = selection::current(st).len();
            if selection::delete_group(s, st) {
                (Ok(json!({"deleted": n})), true)
            } else {
                (Err("Nothing is selected".into()), false)
            }
        }
        _ => (Err(format!("Unknown tool {tool}")), false),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let doc = json!({"type": "string", "description": "Schematic document name or id; defaults to the open schematic"});
    let num = |d: &str| json!({"type": "number", "description": d});
    let item = json!({"type": "object", "properties": {
        "kind": {"type": "string", "enum": KINDS},
        "index": {"type": "integer", "description": "Index in the sheet's list (as get_sheet_objects and get_sheet_selection report it)"},
        "symbol": {"type": "integer", "description": "sheet_entry only: index of its sheet symbol"},
    }, "required": ["kind", "index"]});
    vec![
        t(
            "select_sheet_objects",
            "Select schematic objects. Replaces the selection; the first item becomes the primary object.",
            json!({"document": doc.clone(), "items": {"type": "array", "items": item}}),
            &["items"],
        ),
        t(
            "select_sheet_rect",
            "Select the schematic objects in a rectangle (sheet units). Inside mode takes objects wholly inside; touching mode takes objects the rectangle crosses or touches. Filters are not applied.",
            json!({"document": doc.clone(), "x1": num("Corner"), "y1": num("Corner"), "x2": num("Opposite corner"), "y2": num("Opposite corner"),
                   "touching": {"type": "boolean", "description": "Default false (inside)"},
                   "add": {"type": "boolean", "description": "Add to the current selection instead of replacing it"}}),
            &["x1", "y1", "x2", "y2"],
        ),
        t(
            "get_sheet_selection",
            "List the selected schematic objects, primary first, with their bounds in sheet units.",
            json!({"document": doc.clone()}),
            &[],
        ),
        t(
            "move_sheet_selection",
            "Move the selected schematic objects by (dx, dy), sheet units. Wires attached to them follow. One undo step.",
            json!({"document": doc.clone(), "dx": num("Sheet units"), "dy": num("Sheet units")}),
            &["dx", "dy"],
        ),
        t(
            "delete_sheet_selection",
            "Delete the selected schematic objects (any mix of kinds). One undo step.",
            json!({"document": doc}),
            &[],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_schsel(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "select_sheet_objects" | "select_sheet_rect" | "get_sheet_selection" | "move_sheet_selection" | "delete_sheet_selection" => self.schsel(tool, a),
            _ => return None,
        })
    }

    fn schsel(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(1))?;
        self.open_doc(id);
        let mut out: R = Err("Not a schematic".to_string());
        self.with_sheet(|s, st| {
            selection::sync(s, st);
            let (r, changed) = sel_apply(tool, a, s, st);
            out = r;
            changed
        });
        out
    }
}
