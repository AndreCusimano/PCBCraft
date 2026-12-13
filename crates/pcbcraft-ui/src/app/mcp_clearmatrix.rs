//! MCP tools for clearmatrix: the class clearance matrix (`set_class_clearance`,
//! `get_class_clearance_matrix`) and the return path check (`return_path_check`).
#![allow(clippy::match_single_binding)]

use super::*;
use crate::drc::{ctx, return_path};
use crate::model::{DocKind, Rule, RuleKind, RuleSet, Scope};
use crate::units::Nm;
use serde_json::{json, Value};

/// Name of the rule that holds the matrix when `set_class_clearance` creates it.
const MATRIX_RULE: &str = "Class clearance matrix";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB or rules document"});
    vec![
        json!({
            "name": "set_class_clearance",
            "description": "Set the minimum clearance between two net classes (H14 clearance matrix). The pair is symmetric; \"*\" matches any class. Creates the matrix rule when the document has none. Replaces the value of an existing pair of the same two classes. Pass mm 0 to remove the pair. One undo step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc.clone(),
                    "a": {"type": "string", "description": "First net class name, or \"*\""},
                    "b": {"type": "string", "description": "Second net class name, or \"*\""},
                    "mm": {"type": "number", "description": "Minimum clearance in mm (0 removes the pair)"}
                },
                "required": ["a", "b", "mm"]
            }
        }),
        json!({
            "name": "get_class_clearance_matrix",
            "description": "List the class clearance matrix of a document (every pair of every enabled ClassClearance rule, values in mm).",
            "inputSchema": {"type": "object", "properties": {"document": doc.clone()}}
        }),
        json!({
            "name": "return_path_check",
            "description": "Return path check (H14): for tracks of the listed net classes, report every run longer than max_gap_mm that lies over no reference copper (the adjacent plane's net, or ground copper). Read-only; the board is not changed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": doc,
                    "classes": {"type": "array", "items": {"type": "string"}, "description": "Net class names to check"},
                    "max_gap_mm": {"type": "number", "description": "Longest tolerated gap in mm (default 0: any gap is reported)"}
                },
                "required": ["classes"]
            }
        }),
    ]
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}

fn mm_value(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number of mm) is required"))
}

/// Every enabled matrix pair of a rule set, in rule order: (a, b, mm).
fn matrix_pairs(rs: &RuleSet) -> Vec<(String, String, f64)> {
    rs.rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match &r.kind {
            RuleKind::ClassClearance { pairs } => Some(pairs.iter().map(|(a, b, v)| (a.clone(), b.clone(), v.mm64())).collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_clearmatrix(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "set_class_clearance" => self.set_class_clearance(a),
            "get_class_clearance_matrix" => self.get_class_clearance_matrix(a),
            "return_path_check" => self.return_path_check(a),
            _ => return None,
        };
        Some(r)
    }

    fn set_class_clearance(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.rules_target(a)?;
        let x = text_arg(a, "a").ok_or("'a' (a net class name or \"*\") is required")?.trim().to_string();
        let y = text_arg(a, "b").ok_or("'b' (a net class name or \"*\") is required")?.trim().to_string();
        if x.is_empty() || y.is_empty() {
            return Err("'a' and 'b' must not be empty".into());
        }
        let mm = mm_value(a, "mm")?;
        if mm < 0.0 {
            return Err("'mm' must not be negative".into());
        }
        let value = Nm::from_mm(mm);
        self.rules_edit_target(id, move |rs| {
            let same = |p: &str, q: &str| (p == x && q == y) || (p == y && q == x);
            // Find the rule holding the matrix (the named one, else any ClassClearance rule).
            let idx = rs
                .rules
                .iter()
                .position(|r| r.name == MATRIX_RULE && matches!(r.kind, RuleKind::ClassClearance { .. }))
                .or_else(|| rs.rules.iter().position(|r| matches!(r.kind, RuleKind::ClassClearance { .. })));
            let idx = match idx {
                Some(i) => i,
                None => {
                    let priority = rs.rules.iter().map(|r| r.priority).max().unwrap_or(0) + 1;
                    let name = if rs.get(MATRIX_RULE).is_none() {
                        MATRIX_RULE.to_string()
                    } else {
                        format!("{MATRIX_RULE} 2")
                    };
                    rs.add(Rule {
                        name,
                        enabled: true,
                        priority,
                        scope: Scope::All,
                        scope2: Scope::All,
                        kind: RuleKind::ClassClearance { pairs: vec![] },
                    })?;
                    rs.rules.len() - 1
                }
            };
            let RuleKind::ClassClearance { pairs } = &mut rs.rules[idx].kind else {
                return Err("The matrix rule is not a class clearance rule".into());
            };
            pairs.retain(|(p, q, _)| !same(p, q));
            if value.0 > 0 {
                pairs.push((x.clone(), y.clone(), value));
            }
            Ok(json!({"a": x, "b": y, "mm": mm}))
        })
    }

    fn get_class_clearance_matrix(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.rules_target(a)?;
        let rs = self.rules_read(id)?;
        let pairs: Vec<Value> = matrix_pairs(rs).into_iter().map(|(a, b, mm)| json!({"a": a, "b": b, "mm": mm})).collect();
        Ok(json!({"pairs": pairs}))
    }

    fn return_path_check(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.rules_target(a)?;
        let pcb = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => return Err("return_path_check needs a PCB document (a rules document has no tracks)".into()),
        };
        let classes: Vec<String> = a
            .get("classes")
            .and_then(Value::as_array)
            .ok_or("'classes' (a list of net class names) is required")?
            .iter()
            .map(|c| c.as_str().map(str::to_string).ok_or("class names are text"))
            .collect::<Result<_, _>>()?;
        let max_gap = match a.get("max_gap_mm") {
            None => Nm::ZERO,
            Some(v) => Nm::from_mm(v.as_f64().ok_or("'max_gap_mm' must be a number of mm")?.max(0.0)),
        };
        let ctx = ctx::build(pcb);
        let found = return_path::return_path(pcb, &ctx, &classes, max_gap, &Scope::All);
        let items: Vec<Value> = found
            .iter()
            .map(|v| {
                json!({
                    "rule": v.rule,
                    "message": v.message,
                    "layer": v.layer.map(|l| l.name()),
                    "at_mm": [v.at[0].mm64(), v.at[1].mm64()],
                })
            })
            .collect();
        Ok(json!({"count": items.len(), "violations": items}))
    }
}
