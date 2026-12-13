//! MCP tools for rulesdoc: create a rules document (from a board's rules or the
//! starter set), link a board to one (or unlink it), and read a rules document. The rules tools in
//! `mcp_rules.rs` also take a rules document as their target. Edits go through `rules_edit_target`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::{DocKind, Document, RuleSet};
use crate::project::rules_doc;
use serde_json::{json, Value};

type R = Result<Value, String>;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "create_rules_doc",
            "Create a project rules document (a rule set that boards can link to). With 'board', the new document copies that board's rules; without it, the document holds the starter rules. The board is not linked; use link_board_rules for that. Returns the document id and name.",
            json!({
                "board": {"type": "string", "description": "PCB document name or id to copy the rules from (optional)"},
                "project": {"type": "string", "description": "Project name (optional; default: the project of 'board', else the open document's project)"}
            }),
            &[],
        ),
        t(
            "link_board_rules",
            "Link a PCB to a project rules document, or unlink it with rules_doc null. Linking copies the document's rules into the board; after that, edits of the rules go to the document and reach every board linked to it. One undo step on the board.",
            json!({
                "board": {"type": "string", "description": "PCB document name or id; defaults to the open PCB"},
                "rules_doc": {"type": ["string", "null"], "description": "Rules document name or id, or null to unlink"}
            }),
            &["rules_doc"],
        ),
        t(
            "get_rules_doc",
            "Read a rules document: its rule set (values in mm, as in get_rules), the problems found by validation, and the boards linked to it. Without 'document', uses the open rules document or the rules document of the open PCB.",
            json!({"document": {"type": "string", "description": "Rules document name or id (optional)"}}),
            &[],
        ),
    ]
}

fn text_arg<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

impl WorkbenchApp {
    /// Resolves a document argument (name, file stem or id) to a document id of the wanted kind.
    fn rulesdoc_by_name(&self, q: &str, want: fn(&DocKind) -> bool, what: &str) -> Result<u64, String> {
        let all: Vec<&Document> = self.ws.projects.iter().flat_map(|p| p.docs.iter()).collect();
        let d = all
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
            .or_else(|| all.iter().find(|d| stem(&d.name).eq_ignore_ascii_case(q)))
            .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
        if want(&d.kind) {
            Ok(d.id)
        } else {
            Err(format!("{} is not {what}", d.name))
        }
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_rulesdoc(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let known = matches!(tool, "create_rules_doc" | "link_board_rules" | "get_rules_doc");
        if !known {
            return None;
        }
        Some(self.rulesdoc_call(tool, a))
    }

    fn rulesdoc_call(&mut self, tool: &str, a: &Value) -> R {
        match tool {
            "create_rules_doc" => {
                let board = match text_arg(a, "board") {
                    Some(q) => Some(self.rulesdoc_by_name(q, |k| matches!(k, DocKind::Pcb(_)), "a PCB")?),
                    None => None,
                };
                let pi = match (board, text_arg(a, "project")) {
                    (_, Some(name)) => self
                        .ws
                        .projects
                        .iter()
                        .position(|p| p.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| format!("No project called '{name}'"))?,
                    (Some(b), None) => rules_doc::project_of(&self.ws, b).ok_or("No such project")?,
                    (None, None) => self.active_project(),
                };
                let id = match board {
                    Some(b) => rules_doc::create_from_board(&mut self.ws, pi, b)?,
                    None => rules_doc::create_default(&mut self.ws, pi)?,
                };
                self.state(id).modified = true;
                self.open_doc(id);
                let d = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                let count = rules_doc::rules_of(&self.ws.projects[pi], id).map_or(0, |r| r.rules.len());
                Ok(json!({"id": id, "name": d, "project": self.ws.projects[pi].name, "rules": count}))
            }
            "link_board_rules" => {
                let board = match text_arg(a, "board") {
                    Some(q) => self.rulesdoc_by_name(q, |k| matches!(k, DocKind::Pcb(_)), "a PCB")?,
                    None => match self
                        .active
                        .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Pcb(_))))
                    {
                        Some(id) => id,
                        None => return Err("'board' is required when no PCB is open".into()),
                    },
                };
                let target = match a.get("rules_doc") {
                    None => return Err("'rules_doc' is required (a rules document name or id, or null to unlink)".into()),
                    Some(Value::Null) => None,
                    Some(v) => {
                        let q = v.as_str().ok_or("'rules_doc' must be a name, an id or null")?.trim();
                        Some(self.rulesdoc_by_name(q, |k| matches!(k, DocKind::Rules(_)), "a rules document")?)
                    }
                };
                let pi = rules_doc::project_of(&self.ws, board).ok_or("No such project")?;
                let before = rules_doc::board_of(&self.ws.projects[pi], board).ok_or("Not a PCB")?.clone();
                rules_doc::link(&mut self.ws, pi, board, target)?;
                let after = rules_doc::board_of(&self.ws.projects[pi], board).ok_or("Not a PCB")?;
                if after.rules_doc != before.rules_doc || after.rules != before.rules {
                    self.open_doc(board);
                    let st = self.state(board);
                    st.pcb.undo.push(before);
                    st.pcb.redo.clear();
                    st.modified = true;
                    st.pcb.edit_gen += 1;
                }
                let name = find_doc(&self.ws, board).map(|d| d.name.clone()).unwrap_or_default();
                let doc = target.and_then(|t| find_doc(&self.ws, t)).map(|d| d.name.clone());
                Ok(json!({"board": name, "rules_doc": doc, "linked": target.is_some()}))
            }
            "get_rules_doc" => {
                let id = match text_arg(a, "document") {
                    Some(q) => self.rulesdoc_by_name(q, |k| matches!(k, DocKind::Rules(_)), "a rules document")?,
                    None => {
                        let open_rules = self
                            .active
                            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Rules(_))));
                        let linked_of_board = self.active.and_then(|id| find_doc(&self.ws, id)).and_then(|d| match &d.kind {
                            DocKind::Pcb(b) => b.rules_doc,
                            _ => None,
                        });
                        open_rules.or(linked_of_board).ok_or("Name the rules document with 'document'")?
                    }
                };
                let pi = rules_doc::project_of(&self.ws, id).ok_or("No such project")?;
                let p = &self.ws.projects[pi];
                let rs: &RuleSet = rules_doc::rules_of(p, id).ok_or("Not a rules document")?;
                let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                let boards: Vec<String> = p
                    .docs
                    .iter()
                    .filter(|d| matches!(&d.kind, DocKind::Pcb(b) if b.rules_doc == Some(id)))
                    .map(|d| d.name.clone())
                    .collect();
                Ok(json!({
                    "document": name,
                    "id": id,
                    "rule_set": rs.name,
                    "rules": rs.rules.iter().map(super::mcp_rules::rule_json).collect::<Vec<_>>(),
                    "problems": rs.validate(),
                    "linked_boards": boards,
                }))
            }
            _ => Err("Unknown tool".into()),
        }
    }
}
