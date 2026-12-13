//! MCP tools of the rules editor. `get_rules`, `add_rule`, `remove_rule`, `enable_rule` and
//! `query_rule` already exist in `mcp_rules.rs`; this file adds what the editor has beyond them: the
//! table with categories and attribute summaries (`list_rules`), a new rule of a type with its default
//! values (`new_rule`), field edits (`set_rule`), copy (`duplicate_rule`), priority (`set_rule_priority`)
//! and the query check (`test_rule_query`). Edits go through `rules_edit_target` (one undo step each).

use super::mcp_rules::{kind_from_json, kind_values, rule_json, scope_from_json};
use super::view_rules_tree::*;
use super::*;
use crate::model::{query_check, Rule, RuleSet, Scope};
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Rules document or PCB (file name or id); defaults to the open one"});
    let name = json!({"type": "string", "description": "Rule name"});
    let scope = json!({"type": ["string", "object"], "description": "Scope: \"all\", a scope object such as {\"net_class\": \"HS\"} or {\"query\": \"InNetClass('HS') And Not OnLayer('Bottom Layer')\"}, or text such as net:GND, net_class:HS, layer:Top Layer, query:..."});
    let t = |n: &str, d: &str, props: Value, req: &[&str]| json!({"name": n, "description": d, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "list_rules",
            "The rule table of the rules editor: one row per rule with priority, enabled, name, type, category, scope and a one-line summary of the values, sorted by a column. Optional filters: category (Electrical, Routing, SMT, Mask, Plane, Testpoint, Manufacturing, High Speed, Placement, Signal Integrity) or kind.",
            json!({
                "document": doc,
                "category": {"type": "string", "description": "Only rules of this category"},
                "kind": {"type": "string", "description": "Only rules of this kind, e.g. Clearance (see get_rules)"},
                "sort": {"type": "string", "description": "Name, Priority (default), Enabled, Type, Category, Scope or Attributes"},
                "descending": {"type": "boolean"}
            }),
            &[],
        ),
        t(
            "new_rule",
            "Add a rule of a type with that type's default values (as New Rule in the editor), last in the priority list of its type. Then change the values with set_rule.",
            json!({"document": doc, "kind": {"type": "string", "description": "Rule kind, e.g. Clearance, Width, MatchedLengths"}, "name": {"type": "string", "description": "Name (default: the kind name, made unique)"}, "scope": scope.clone(), "scope2": scope.clone(), "comment": {"type": "string"}}),
            &["kind"],
        ),
        t(
            "set_rule",
            "Change fields of a rule. fields may hold: name (rename), comment, enabled, scope, scope2, priority, and values (only the numbers to change, in mm; same names as get_rules). Nothing changes when a field is invalid.",
            json!({"document": doc, "name": name.clone(), "fields": {"type": "object"}}),
            &["name", "fields"],
        ),
        t("duplicate_rule", "Copy a rule under a new name (default: the name with a number), last in the priority list of its type.", json!({"document": doc, "name": name.clone(), "new_name": {"type": "string"}}), &["name"]),
        t(
            "set_rule_priority",
            "Move a rule in the priority list of its type: give priority (1 = applies first) or direction (up / down). The rules of the type are numbered 1.. afterwards.",
            json!({"document": doc, "name": name, "priority": {"type": "integer", "minimum": 1}, "direction": {"type": "string", "enum": ["up", "down"]}}),
            &["name"],
        ),
        t(
            "test_rule_query",
            "Check a custom query (the Test Queries button): whether it reads and which functions it uses. Functions: InNet, InNetClass, OnLayer, InComponent, InComponentClass, HasFootprint with ('name') (wildcards * and ?), combined with And, Or, Not and parentheses.",
            json!({"query": {"type": "string"}}),
            &["query"],
        ),
    ]
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A scope from JSON (an object or `"all"`) or from text (`net:GND`, `query:...`).
fn scope_arg(v: &Value) -> Result<Scope, String> {
    match v.as_str() {
        Some(t) if t.trim().to_ascii_lowercase().starts_with("query:") => {
            let q = t.trim()[6..].trim().to_string();
            query_check(&q)?;
            Ok(Scope::Query(q))
        }
        Some(t) => super::view_rules::parse_scope(t),
        None => scope_from_json(v),
    }
}

fn row_json(rs: &RuleSet, r: &Rule) -> Value {
    let row = row_of(r);
    let mut v = rule_json(r);
    v["type"] = json!(row.kind);
    v["category"] = json!(row.category);
    v["scope_text"] = json!(row.scope);
    v["attributes"] = json!(row.attrs);
    v["comment"] = json!(rs.comment(&r.name));
    v["id"] = json!(rs.rule_id(&r.name));
    v
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_vrules(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(
            tool,
            "list_rules" | "new_rule" | "set_rule" | "duplicate_rule" | "set_rule_priority" | "test_rule_query"
        ) {
            return None;
        }
        Some(self.vrules_call(tool, a))
    }

    fn vrules_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        if tool == "test_rule_query" {
            let q = text(a, "query").ok_or("'query' is required")?;
            return Ok(match query_check(&q) {
                Ok(m) => json!({"valid": true, "message": m}),
                Err(e) => json!({"valid": false, "message": e}),
            });
        }
        let id = self.rules_target(a)?;
        match tool {
            "list_rules" => {
                let rs = self.rules_read(id)?;
                let mut rows = rows(rs, &Node::Root, "");
                if let Some(c) = text(a, "category") {
                    let ci = CATEGORIES
                        .iter()
                        .position(|(n, _)| n.eq_ignore_ascii_case(&c))
                        .ok_or_else(|| format!("Unknown category '{c}': {}", CATEGORIES.iter().map(|c| c.0).collect::<Vec<_>>().join(", ")))?;
                    rows.retain(|r| r.category == CATEGORIES[ci].0);
                }
                if let Some(k) = text(a, "kind") {
                    let kn = crate::model::DEFAULT_KIND_NAMES
                        .iter()
                        .chain(["ClassClearance", "ReturnPath", "AcuteAngle"].iter())
                        .find(|n| n.eq_ignore_ascii_case(&k))
                        .ok_or_else(|| format!("Unknown rule kind '{k}'"))?;
                    rows.retain(|r| r.kind == kind_title(kn));
                }
                let col = match text(a, "sort").map(|s| s.to_lowercase()).as_deref() {
                    None | Some("priority") => SortCol::Priority,
                    Some("name") => SortCol::Name,
                    Some("enabled") => SortCol::Enabled,
                    Some("type") => SortCol::Type,
                    Some("category") => SortCol::Category,
                    Some("scope") => SortCol::Scope,
                    Some("attributes") => SortCol::Attributes,
                    Some(o) => return Err(format!("Unknown sort column '{o}'")),
                };
                sort_rows(&mut rows, col, !a.get("descending").and_then(Value::as_bool).unwrap_or(false));
                let list: Vec<Value> = rows.iter().filter_map(|r| rs.get(&r.name)).map(|r| row_json(rs, r)).collect();
                let doc = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                Ok(json!({"document": doc, "rule_set": rs.name, "count": list.len(), "rules": list}))
            }
            "new_rule" => {
                let kind = text(a, "kind").ok_or("'kind' is required")?;
                let scope = a.get("scope").map(scope_arg).transpose()?;
                let scope2 = a.get("scope2").map(scope_arg).transpose()?;
                let name = text(a, "name");
                let comment = text(a, "comment");
                let r = self.rules_edit_target(id, |rs| {
                    let made = add_rule_of_kind(rs, &kind)?;
                    let made = match &name {
                        Some(n) => {
                            rs.rename(&made, n)?;
                            n.clone()
                        }
                        None => made,
                    };
                    let rule = rs.rules.iter_mut().find(|r| r.name == made).ok_or("No such rule")?;
                    if let Some(s) = scope {
                        rule.scope = s;
                    }
                    if let Some(s) = scope2 {
                        rule.scope2 = s;
                    }
                    if let Some(c) = comment {
                        rs.note_mut(&made).comment = c;
                    }
                    Ok(made)
                });
                // A failed rename leaves the set unchanged (the edit works on a copy).
                let made = r?;
                let rs = self.rules_read(id)?;
                Ok(json!({"added": row_json(rs, rs.get(&made).ok_or("No such rule")?)}))
            }
            "set_rule" => {
                let name = text(a, "name").ok_or("'name' is required")?;
                let f = a.get("fields").filter(|f| f.is_object()).ok_or("'fields' (an object) is required")?.clone();
                let new = self.rules_edit_target(id, |rs| {
                    let mut cur = name.clone();
                    let rule = rs.get(&cur).ok_or_else(|| format!("No rule called '{name}'"))?.clone();
                    let mut upd = rule.clone();
                    if let Some(e) = f.get("enabled") {
                        upd.enabled = e.as_bool().ok_or("'enabled' is true or false")?;
                    }
                    if let Some(s) = f.get("scope") {
                        upd.scope = scope_arg(s)?;
                    }
                    if let Some(s) = f.get("scope2") {
                        upd.scope2 = scope_arg(s)?;
                    }
                    if let Some(v) = f.get("values") {
                        let mut merged = kind_values(&rule.kind);
                        for (k, x) in v.as_object().ok_or("'values' is an object")? {
                            merged[k] = x.clone();
                        }
                        upd.kind = kind_from_json(rule.kind.kind_name(), Some(&merged))?;
                    }
                    let comment = f
                        .get("comment")
                        .map(|c| c.as_str().map(str::to_string).ok_or("'comment' is text"))
                        .transpose()?;
                    let new_name = f.get("name").map(|c| c.as_str().map(str::to_string).ok_or("'name' is text")).transpose()?;
                    let prio = f
                        .get("priority")
                        .map(|p| {
                            p.as_u64()
                                .and_then(|p| u32::try_from(p).ok())
                                .filter(|p| *p >= 1)
                                .ok_or("'priority' is a whole number from 1")
                        })
                        .transpose()?;
                    *rs.rules.iter_mut().find(|r| r.name == cur).ok_or("No such rule")? = upd;
                    if let Some(n) = new_name {
                        rs.rename(&cur, &n)?;
                        cur = n.trim().to_string();
                    }
                    if let Some(c) = comment {
                        rs.note_mut(&cur).comment = c;
                    }
                    if let Some(p) = prio {
                        set_priority(rs, &cur, p)?;
                    }
                    Ok(cur)
                })?;
                let rs = self.rules_read(id)?;
                Ok(json!({"rule": row_json(rs, rs.get(&new).ok_or("No such rule")?)}))
            }
            "duplicate_rule" => {
                let name = text(a, "name").ok_or("'name' is required")?;
                let new_name = text(a, "new_name");
                let made = self.rules_edit_target(id, |rs| {
                    let m = duplicate_rule(rs, &name)?;
                    match &new_name {
                        Some(n) => {
                            rs.rename(&m, n)?;
                            Ok(n.clone())
                        }
                        None => Ok(m),
                    }
                })?;
                let rs = self.rules_read(id)?;
                Ok(json!({"added": row_json(rs, rs.get(&made).ok_or("No such rule")?)}))
            }
            "set_rule_priority" => {
                let name = text(a, "name").ok_or("'name' is required")?;
                let prio = a.get("priority").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok());
                let dir = text(a, "direction");
                if prio.is_none() && dir.is_none() {
                    return Err("Give 'priority' or 'direction' (up or down)".into());
                }
                self.rules_edit_target(id, |rs| match (prio, dir.as_deref()) {
                    (Some(p), _) if p >= 1 => set_priority(rs, &name, p),
                    (Some(_), _) => Err("'priority' starts at 1".into()),
                    (None, Some("up")) => move_priority(rs, &name, true),
                    (None, Some("down")) => move_priority(rs, &name, false),
                    _ => Err("'direction' is up or down".into()),
                })?;
                let rs = self.rules_read(id)?;
                let kind = rs.get(&name).map(|r| r.kind.kind_name()).unwrap_or_default();
                let order: Vec<Value> = kind_order(rs, kind)
                    .into_iter()
                    .map(|i| json!({"name": rs.rules[i].name, "priority": rs.rules[i].priority}))
                    .collect();
                Ok(json!({"kind": kind, "order": order}))
            }
            _ => Err("Unknown tool".into()),
        }
    }
}
