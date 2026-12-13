//! MCP tools for reuse: snippets (save a block of a schematic and/or board to the
//! general library, paste it back) and channel format copy between repeated sheet channels. Add tool
//! schemas to `tools()` and handle them in `call_reuse`.
#![allow(clippy::match_single_binding)]

use super::snippets::{self, SHEET_UNIT_MM};
use super::*;
use crate::model::{DocKind, Snippet};
use crate::project::channels;
use crate::units::pt_from_mm_f32;
use serde_json::{json, Value};

fn prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}

fn arg_text<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The strings of a list argument (`["R1", "R2"]`), empty when absent.
fn arg_list(a: &Value, k: &str) -> Result<Vec<String>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(v) => {
            let arr = v.as_array().ok_or_else(|| format!("'{k}' must be a list of strings"))?;
            arr.iter()
                .map(|x| {
                    x.as_str()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| format!("'{k}' must be a list of strings"))
                })
                .collect()
        }
    }
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = "Document name or id (a schematic or a board); defaults to the open document";
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "save_snippet",
            "Save the parts with these designators, and the wires, labels, copper and keep-outs lying among them, as a snippet in the general library. Give the schematic and/or the board it comes from (in 'documents', or 'document'); the designators select on both. Coordinates are kept relative to the snippet's top-left corner.",
            json!({
                "documents": {"type": "array", "items": {"type": "string"}, "description": "Schematic and/or board names or ids"},
                "document": prop(doc),
                "designators": {"type": "array", "items": {"type": "string"}, "description": "Designators of the parts / footprints to take"},
                "name": prop("Snippet name in the library"),
                "description": prop("One-line description")
            }),
            &["designators", "name"],
        ),
        tool(
            "paste_snippet",
            "Paste a library snippet into a schematic (its schematic part) or a board (its board part), with its top-left corner at x, y (mm). Parts get new designators (the prefix kept, the next free number); board nets are matched by name, new nets are made otherwise.",
            json!({
                "document": prop(doc),
                "name": prop("Snippet name in the library"),
                "x": {"type": "number", "description": "Corner x in mm"},
                "y": {"type": "number", "description": "Corner y in mm"}
            }),
            &["name", "x", "y"],
        ),
        tool(
            "copy_channel_format",
            "Copy the placement and routing of one channel of a repeated sheet (suffix like _S1) to other channels (_S2, ...) of a board, after Update PCB. Components match by base designator and keep the offsets and rotations from an anchor; tracks and vias are copied with their nets mapped to the target channel, and copper that would touch other copper is skipped and reported.",
            json!({
                "document": prop("Board name or id; defaults to the open document"),
                "source": prop("Source channel suffix, e.g. _S1"),
                "targets": {"type": "array", "items": {"type": "string"}, "description": "Target channel suffixes, e.g. [\"_S2\", \"_S3\"]"},
                "anchor": prop("Base designator of the anchor component (default: the first component of the source channel)")
            }),
            &["source", "targets"],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_reuse(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "save_snippet" => self.mcp_save_snippet(a),
            "paste_snippet" => self.mcp_paste_snippet(a),
            "copy_channel_format" => self.mcp_copy_channel_format(a),
            _ => return None,
        })
    }

    /// The document named by a name or id (text or number), else the open one.
    fn reuse_doc_id(&self, v: &Value) -> Result<u64, String> {
        if let Some(id) = v.as_u64() {
            return find_doc(&self.ws, id).map(|d| d.id).ok_or_else(|| format!("No document with id {id}"));
        }
        let q = v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "a document must be a name or an id".to_string())?;
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
            .map(|d| d.id)
            .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))
    }

    /// The documents of `a` ("documents" list and/or "document"); the open document when neither is given.
    fn reuse_doc_ids(&self, a: &Value) -> Result<Vec<u64>, String> {
        let mut ids = vec![];
        if let Some(list) = a.get("documents").and_then(Value::as_array) {
            for v in list {
                ids.push(self.reuse_doc_id(v)?);
            }
        }
        if let Some(v) = a.get("document").filter(|v| !v.is_null()) {
            ids.push(self.reuse_doc_id(v)?);
        }
        if ids.is_empty() {
            match self.active.filter(|id| find_doc(&self.ws, *id).is_some()) {
                Some(id) => ids.push(id),
                None => return Err("'document' is required when no document is open".into()),
            }
        }
        Ok(ids)
    }

    fn mcp_save_snippet(&mut self, a: &Value) -> Result<Value, String> {
        let name = arg_text(a, "name").ok_or("'name' is required")?.to_string();
        let description = arg_text(a, "description").unwrap_or("").to_string();
        let designators = arg_list(a, "designators")?;
        if designators.is_empty() {
            return Err("'designators' is required: the designators of the parts to take".into());
        }
        let ids = self.reuse_doc_ids(a)?;
        let mut snip = Snippet {
            description: description.clone(),
            ..Snippet::default()
        };
        let (mut sheet_n, mut board_n) = (0usize, 0usize);
        let mut sheets = 0;
        let mut boards = 0;
        for id in ids {
            match find_doc(&self.ws, id).map(|d| &d.kind) {
                Some(DocKind::Sheet(s)) => {
                    sheets += 1;
                    let sels = snippets::sheet_selection_by_designators(s, &designators);
                    if sels.is_empty() {
                        continue;
                    }
                    let part = snippets::sheet_snippet(s, &sels, &description)?;
                    sheet_n = sels.len();
                    snip.sheet = part.sheet;
                }
                Some(DocKind::Pcb(b)) => {
                    boards += 1;
                    let sels = snippets::board_selection_by_designators(b, &designators);
                    if sels.is_empty() {
                        continue;
                    }
                    let part = snippets::board_snippet(b, &sels, &description)?;
                    board_n = sels.len();
                    snip.pcb = part.pcb;
                    snip.origin = part.origin;
                }
                _ => return Err("A snippet comes from a schematic or a board".into()),
            }
        }
        if sheets > 1 || boards > 1 {
            return Err("Give at most one schematic and one board".into());
        }
        if snip.sheet.is_none() && snip.pcb.is_none() {
            return Err(format!("No part or footprint has these designators: {}", designators.join(", ")));
        }
        let dir = self.lib.dir.clone();
        snippets::save(&dir, &name, &description, &snip)?;
        Ok(json!({
            "name": name,
            "file": crate::project::library_store::path(&dir, crate::project::library_store::StoreKind::Snippets).display().to_string(),
            "schematic": snip.sheet.is_some(),
            "board": snip.pcb.is_some(),
            "schematic_objects": sheet_n,
            "board_objects": board_n,
        }))
    }

    fn mcp_paste_snippet(&mut self, a: &Value) -> Result<Value, String> {
        let name = arg_text(a, "name").ok_or("'name' is required")?.to_string();
        let x = a.get("x").and_then(Value::as_f64).ok_or("'x' (mm) is required")? as f32;
        let y = a.get("y").and_then(Value::as_f64).ok_or("'y' (mm) is required")? as f32;
        let dir = self.lib.dir.clone();
        let snip = snippets::load(&dir, &name)?;
        let ids = self.reuse_doc_ids(a)?;
        let id = *ids.first().ok_or("'document' is required")?;
        match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(_)) => {
                let clip = snip.sheet.as_ref().ok_or_else(|| format!("Snippet '{name}' has no schematic part"))?;
                let at = [x / SHEET_UNIT_MM, y / SHEET_UNIT_MM];
                let others = crate::project::lookup::project_of_doc(&self.ws, id)
                    .map(|p| sheet::other_designators(p, id))
                    .unwrap_or_default();
                self.mcp_edit_sheet(id, |s| {
                    let added = snippets::paste_into_sheet(s, clip, at, &others);
                    Ok(json!({"document": id, "snippet": name, "added": added.len()}))
                })
            }
            Some(DocKind::Pcb(_)) => {
                let board = snip.pcb.as_ref().ok_or_else(|| format!("Snippet '{name}' has no board part"))?;
                let at = pt_from_mm_f32([x, y]);
                self.mcp_edit_pcb(id, |p| {
                    let added = snippets::paste_into_board(p, board, at);
                    Ok(json!({"document": id, "snippet": name, "added": added.len()}))
                })
            }
            _ => Err("A snippet is pasted into a schematic or a board".into()),
        }
    }

    fn mcp_copy_channel_format(&mut self, a: &Value) -> Result<Value, String> {
        let source = arg_text(a, "source").ok_or("'source' is required, e.g. _S1")?.to_string();
        let targets = arg_list(a, "targets")?;
        if targets.is_empty() {
            return Err("'targets' is required, e.g. [\"_S2\"]".into());
        }
        let anchor = arg_text(a, "anchor").map(str::to_string);
        let id = self.reuse_doc_ids(a)?[0];
        if !matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Pcb(_))) {
            return Err("copy_channel_format works on a board".into());
        }
        self.mcp_edit_pcb(id, |p| {
            let reports = channels::copy_channel_format(p, &source, &targets, anchor.as_deref())?;
            let rows: Vec<Value> = reports
                .iter()
                .map(|r| json!({"target": r.target, "footprints": r.footprints, "designators": r.designators, "tracks": r.tracks, "arcs": r.arcs, "vias": r.vias, "fills": r.fills, "pours": r.pours, "holes": r.holes, "texts": r.texts, "graphics": r.graphics, "keepouts": r.keepouts, "rooms": r.rooms, "skipped": r.skipped}))
                .collect();
            Ok(json!({"document": id, "source": channels::suffix_of(&source), "channels": rows}))
        })
    }
}
