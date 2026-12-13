//! MCP tools for find similar, the board query and selection memory.
//!
//! Items are passed as text (`pad R1.1`, `track 3.0`, `via 2`, see `edit_ops::similar`), and selection
//! memory stores that text too, so a stored selection survives edits that move other objects.

use super::*;
use crate::edit_ops::similar::{self as sim, PartCriteria, SimilarCriteria};
use serde_json::{json, Value};

/// Most objects one query or find-similar answer lists; the rest is reported as `truncated`.
const MAX_LIST: usize = 500;

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A boolean argument, `default` when absent.
fn arg_flag(a: &Value, k: &str, default: bool) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(default)
}

fn board_criteria(a: &Value) -> SimilarCriteria {
    let c = a.get("criteria").unwrap_or(&Value::Null);
    SimilarCriteria {
        // Find Similar Objects keeps the kind unless told otherwise.
        same_kind: arg_flag(c, "same_kind", true),
        same_layer: arg_flag(c, "same_layer", false),
        same_net: arg_flag(c, "same_net", false),
        same_width: arg_flag(c, "same_width", false),
        same_footprint: arg_flag(c, "same_footprint", false),
        same_value: arg_flag(c, "same_value", false),
    }
}

/// Whether a text (an item description or a designator) names something in `doc`.
fn names_object(doc: &Document, text: &str) -> Result<bool, String> {
    match &doc.kind {
        DocKind::Pcb(p) => Ok(sim::parse_board_item(p, text).is_some()),
        DocKind::Sheet(s) => Ok(s.parts.iter().any(|p| p.designator == text)),
        _ => Err("Selection memory works on PCB and schematic documents".into()),
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = |d: &str| json!({"type": "string", "description": d});
    let flag = |d: &str| json!({"type": "boolean", "description": d});
    let schema = |props: Value, req: &[&str]| json!({"type": "object", "properties": props, "required": req});
    let item_help = "Object as text: 'pad R1.1' (designator.pad number), 'track 3.0' (track index.segment), 'via 2', 'arc 0', 'fill 0', 'region 0', 'pour 0', 'text 0', 'line 0' or 'keepout 0'";
    vec![
        json!({
            "name": "find_similar",
            "description": "Find Similar Objects on a PCB: the objects that match a reference object on the enabled criteria. The reference itself is not listed. 'same_kind' defaults to true (pad with pad, track segment with track segment); turn it off to compare across kinds. A criterion must hold for the candidate: a via has no width, so same_width never matches a via. same_footprint: pads of footprints with the same footprint definition. same_value: text objects with the same text. With no criterion enabled but same_kind, every object of the reference's kind is listed.",
            "inputSchema": schema(
                json!({
                    "document": doc("PCB file name or id; defaults to the open PCB"),
                    "item": doc(item_help),
                    "criteria": {
                        "type": "object",
                        "description": "Which properties must match",
                        "properties": {
                            "same_kind": flag("Same kind of object (default true)"),
                            "same_layer": flag("Same layer; pads use the side of their footprint"),
                            "same_net": flag("Same net (objects without a net never match)"),
                            "same_width": flag("Same width (track segments, arcs, lines)"),
                            "same_footprint": flag("Pads: same footprint definition"),
                            "same_value": flag("Text objects: same text")
                        }
                    }
                }),
                &["item"],
            ),
        }),
        json!({
            "name": "similar_footprints",
            "description": "Find Similar Objects for footprints: the other footprints that match the footprint with this designator. Flags: same_footprint (same footprint definition), same_value (same comment, which is the footprint's value), same_side (same board side). With no flag set, every other footprint is listed.",
            "inputSchema": schema(
                json!({
                    "document": doc("PCB file name or id; defaults to the open PCB"),
                    "designator": doc("Designator of the reference footprint, e.g. R1"),
                    "same_footprint": flag("Same footprint definition"),
                    "same_value": flag("Same value (comment)"),
                    "same_side": flag("Same board side")
                }),
                &["designator"],
            ),
        }),
        json!({
            "name": "similar_parts",
            "description": "Find Similar Objects for schematic parts across all sheets of the reference's project. Flags: same_symbol (same symbol), same_value (same value text), same_component (same library component; parts not placed from the library never match). Lists (document, designator) pairs; the reference part is not listed.",
            "inputSchema": schema(
                json!({
                    "document": doc("Schematic file name or id; defaults to the open schematic"),
                    "designator": doc("Designator of the reference part, e.g. R1"),
                    "same_symbol": flag("Same symbol"),
                    "same_value": flag("Same value"),
                    "same_component": flag("Same library component")
                }),
                &["designator"],
            ),
        }),
        json!({
            "name": "query_objects",
            "description": "Lists the objects of a PCB that match a query. Grammar (names and keywords are case-insensitive; not binds tightest, then and, then or; parentheses group): IsTrack, IsVia, IsPad, IsArc, IsFill, IsRegion, IsPour, IsText, IsLine, IsKeepOut; OnLayer('Top Layer') (layer name); InNet('GND') (net name); Width < 0.3 (mm; comparisons < <= > >= = != <>). Example: (IsTrack or IsVia) and InNet('GND') and not OnLayer('Bottom Layer'). Returns object descriptions in the same form as find_similar takes; at most 500 are listed.",
            "inputSchema": schema(
                json!({
                    "document": doc("PCB file name or id; defaults to the open PCB"),
                    "expr": doc("The query, e.g. IsTrack and Width < 0.2 and OnLayer('Top Layer')")
                }),
                &["expr"],
            ),
        }),
        json!({
            "name": "selection_memory",
            "description": "Selection memory: eight numbered slots (1 to 8) per document that hold a selection as text. op 'store' saves 'items' in 'slot' (replacing it); every item must name an object of the document (PCB objects as in find_similar, schematic parts by designator). op 'recall' returns the slot's items, each with 'resolves': whether it still names an object. op 'clear' empties 'slot', or every slot when 'slot' is omitted. The slots are kept in the running app only, not in the saved file.",
            "inputSchema": schema(
                json!({
                    "document": doc("PCB or schematic file name or id; defaults to the open document"),
                    "op": {"type": "string", "enum": ["store", "recall", "clear"]},
                    "slot": {"type": "integer", "minimum": 1, "maximum": 8, "description": "Slot number 1 to 8 (optional for clear)"},
                    "items": {"type": "array", "items": {"type": "string"}, "description": "Items to store (op store)"}
                }),
                &["op"],
            ),
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_similar(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(
            tool,
            "find_similar" | "similar_footprints" | "similar_parts" | "query_objects" | "selection_memory"
        ) {
            return None;
        }
        Some(self.similar_call(tool, a))
    }

    /// The PCB with `id` and its name.
    fn similar_pcb(&self, id: u64) -> Result<(&Pcb, String), String> {
        let d = find_doc(&self.ws, id).ok_or("No such document")?;
        match &d.kind {
            DocKind::Pcb(p) => Ok((p, d.name.clone())),
            _ => Err(format!("{} is not a PCB", d.name)),
        }
    }

    fn similar_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        match tool {
            "find_similar" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (pcb, name) = self.similar_pcb(id)?;
                let text = arg_str(a, "item").ok_or("'item' is required, e.g. 'pad R1.1' or 'track 3.0'")?;
                let item = sim::parse_board_item(pcb, text).ok_or_else(|| {
                    format!("No object '{text}' on this PCB. Write it as 'pad R1.1', 'track 3.0', 'via 2', 'arc 0', 'fill 0', 'region 0', 'pour 0', 'text 0', 'line 0' or 'keepout 0'.")
                })?;
                let found = sim::similar_board(pcb, item, &board_criteria(a));
                let matches: Vec<String> = found.into_iter().filter_map(|o| sim::describe_board_item(pcb, o)).collect();
                Ok(json!({"document": name, "item": text, "count": matches.len(), "matches": matches}))
            }
            "similar_footprints" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (pcb, name) = self.similar_pcb(id)?;
                let des = arg_str(a, "designator").ok_or("'designator' is required")?;
                if !pcb.footprints.iter().any(|f| f.designator == des) {
                    return Err(format!("No footprint with designator '{des}' on {name}"));
                }
                let matches = sim::similar_footprints(
                    pcb,
                    des,
                    arg_flag(a, "same_footprint", false),
                    arg_flag(a, "same_value", false),
                    arg_flag(a, "same_side", false),
                );
                Ok(json!({"document": name, "designator": des, "count": matches.len(), "matches": matches}))
            }
            "similar_parts" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let des = arg_str(a, "designator").ok_or("'designator' is required")?;
                let pi = project_of(&self.ws, id).ok_or("The schematic is not in a project")?;
                let project = &self.ws.projects[pi];
                let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                let known = matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Sheet(s)) if s.parts.iter().any(|p| p.designator == des));
                if !known {
                    return Err(format!("No part with designator '{des}' on {name}"));
                }
                let crit = PartCriteria {
                    same_symbol: arg_flag(a, "same_symbol", false),
                    same_value: arg_flag(a, "same_value", false),
                    same_component: arg_flag(a, "same_component", false),
                };
                let matches: Vec<Value> = sim::similar_parts(project, id, des, &crit)
                    .into_iter()
                    .map(|(doc, d)| {
                        let doc_name = project.docs.iter().find(|x| x.id == doc).map(|x| x.name.clone()).unwrap_or_default();
                        json!({"document": doc_name, "designator": d})
                    })
                    .collect();
                Ok(json!({"document": name, "designator": des, "count": matches.len(), "matches": matches}))
            }
            "query_objects" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (pcb, name) = self.similar_pcb(id)?;
                let expr = arg_str(a, "expr").ok_or("'expr' is required, e.g. IsTrack and Width < 0.2")?;
                let found = sim::query_board(pcb, expr)?;
                let total = found.len();
                let objects: Vec<String> = found.into_iter().take(MAX_LIST).filter_map(|o| sim::describe_board_item(pcb, o)).collect();
                Ok(json!({
                    "document": name,
                    "expr": expr,
                    "count": total,
                    "truncated": total > MAX_LIST,
                    "objects": objects,
                }))
            }
            "selection_memory" => self.selection_memory_call(a),
            _ => Err(format!("Unknown tool {tool}")),
        }
    }

    fn selection_memory_call(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, None)?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let op = arg_str(a, "op").ok_or("'op' is required: store, recall or clear")?;
        let slot = a.get("slot").and_then(Value::as_u64).map(|s| s as usize);
        let filled = sim::memory_filled(id);
        match op {
            "store" => {
                let slot = slot.ok_or("'slot' (1 to 8) is required for store")?;
                let items: Vec<String> = a
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or("'items' (a list of object texts) is required for store")?
                    .iter()
                    .map(|v| v.as_str().map(|s| s.trim().to_string()).ok_or("every item must be text"))
                    .collect::<Result<_, _>>()?;
                let doc = find_doc(&self.ws, id).ok_or("No such document")?;
                for t in &items {
                    if !names_object(doc, t)? {
                        return Err(format!("'{t}' is not an object of {name}"));
                    }
                }
                sim::memory_store(id, slot, items.clone())?;
                Ok(json!({"document": name, "op": "store", "slot": slot, "items": items}))
            }
            "recall" => {
                let slot = slot.ok_or("'slot' (1 to 8) is required for recall")?;
                let items = sim::memory_recall(id, slot)?;
                let doc = find_doc(&self.ws, id).ok_or("No such document")?;
                let listed: Vec<Value> = items
                    .iter()
                    .map(|t| -> Result<Value, String> { Ok(json!({"item": t, "resolves": names_object(doc, t)?})) })
                    .collect::<Result<_, String>>()?;
                Ok(json!({"document": name, "op": "recall", "slot": slot, "items": listed, "filled_slots": filled}))
            }
            "clear" => {
                sim::memory_clear(id, slot)?;
                Ok(json!({"document": name, "op": "clear", "slot": slot, "filled_slots": sim::memory_filled(id)}))
            }
            other => Err(format!("Unknown op '{other}' (store, recall, clear)")),
        }
    }
}
