//! MCP tools for the Project Options window: `get_project_options`,
//! `set_project_options_general`, `set_erc_level`, `set_connection_matrix_cell`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::netlist::erc::{self, ErcLevel, ErcSettings, CONN_TYPES, ERROR_CHECKS};
use serde_json::{json, Value};

const TOOLS: [&str; 4] = [
    "get_project_options",
    "set_project_options_general",
    "set_erc_level",
    "set_connection_matrix_cell",
];

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    let level = json!({"type": "string", "description": "NoReport, Warning, Error or Fatal"});
    vec![
        json!({
            "name": "get_project_options",
            "description": "Read the Project Options of a project: every tab as JSON (general, class generation, comparator, ECO generation, options, multi-channel, parameters, device sheets), the Error Reporting list (id, group, label, level, performed) and the 17 x 17 Connection Matrix (types and level names).",
            "inputSchema": {"type": "object", "properties": {"project": project}, "required": []}
        }),
        json!({
            "name": "set_project_options_general",
            "description": "Set the General tab of the Project Options (the project description).",
            "inputSchema": {"type": "object", "properties": {"project": project, "description": {"type": "string"}}, "required": ["description"]}
        }),
        json!({
            "name": "set_erc_level",
            "description": "Set the Report Mode of one Error Reporting check (by id or by its label, see get_project_options): NoReport, Warning, Error or Fatal.",
            "inputSchema": {"type": "object", "properties": {"project": project, "check": {"type": "string", "description": "Check id or label"}, "level": level}, "required": ["check", "level"]}
        }),
        json!({
            "name": "set_connection_matrix_cell",
            "description": "Set a cell of the Connection Matrix. row and col are connection types (Input Pin, IO Pin, Output Pin, Open Collector Pin, Passive Pin, HiZ Pin, Open Emitter Pin, Power Pin, Input Port, Output Port, Bidirectional Port, Unspecified Port, Input Sheet Entry, Output Sheet Entry, Bidirectional Sheet Entry, Unspecified Sheet Entry, Unconnected) or their index 0-16. The table is symmetric.",
            "inputSchema": {"type": "object", "properties": {"project": project, "row": {"type": ["string", "integer"]}, "col": {"type": ["string", "integer"]}, "level": level}, "required": ["row", "col", "level"]}
        }),
    ]
}

fn conn_arg(a: &Value, key: &str) -> Result<erc::ConnType, String> {
    match a.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|i| CONN_TYPES.get(i as usize).copied())
            .ok_or_else(|| format!("'{key}' must be 0-16")),
        Some(Value::String(s)) => erc::parse_conn_type(s).ok_or_else(|| format!("Unknown connection type '{s}' for '{key}'")),
        _ => Err(format!("'{key}' is required")),
    }
}

fn level_arg(a: &Value) -> Result<ErcLevel, String> {
    let s = a.get("level").and_then(Value::as_str).ok_or("'level' is required")?;
    erc::parse_level(s).ok_or_else(|| format!("Unknown level '{s}'; use NoReport, Warning, Error or Fatal"))
}

/// Check id from an id or a label (case-insensitive).
fn check_id(name: &str) -> Option<&'static str> {
    let n = name.trim();
    ERROR_CHECKS
        .iter()
        .find(|c| c.id.eq_ignore_ascii_case(n) || c.label.eq_ignore_ascii_case(n))
        .map(|c| c.id)
}

/// All tabs of a project as JSON.
pub(super) fn options_json(p: &Project) -> Value {
    let s = p.erc_settings();
    let checks: Vec<Value> = ERROR_CHECKS
        .iter()
        .map(|c| json!({"id": c.id, "group": c.group, "label": c.label, "level": erc::level_name(s.level_of(c.id)), "performed": c.run}))
        .collect();
    let cells: Vec<Vec<&str>> = CONN_TYPES
        .iter()
        .map(|a| CONN_TYPES.iter().map(|b| erc::level_name(s.cell(*a, *b))).collect())
        .collect();
    json!({
        "project": p.name,
        "tabs": serde_json::to_value(&p.options).unwrap_or(Value::Null),
        "error_reporting": {"checks": checks, "report_suppressed": s.report_suppressed},
        "connection_matrix": {"types": CONN_TYPES.iter().map(|t| t.name()).collect::<Vec<_>>(), "cells": cells, "customized": p.erc_matrix.is_some()},
    })
}

/// Runs one of the tools on `p`; the bool says whether the project changed.
pub(super) fn options_tool(p: &mut Project, tool: &str, a: &Value) -> Result<(Value, bool), String> {
    match tool {
        "get_project_options" => Ok((options_json(p), false)),
        "set_project_options_general" => {
            let d = a.get("description").and_then(Value::as_str).ok_or("'description' is required")?;
            p.options.general.description = d.to_string();
            Ok((json!({"project": p.name, "description": d}), true))
        }
        "set_erc_level" => {
            let name = a.get("check").and_then(Value::as_str).ok_or("'check' is required")?;
            let id = check_id(name).ok_or_else(|| format!("Unknown check '{name}'; see get_project_options"))?;
            let level = level_arg(a)?;
            let mut s: ErcSettings = p.erc_settings();
            let was = s.level_of(id);
            s.set_check_level(id, level);
            p.erc_matrix = project_options::normalize_erc(Some(s));
            Ok((
                json!({"project": p.name, "check": id, "was": erc::level_name(was), "level": erc::level_name(level)}),
                true,
            ))
        }
        "set_connection_matrix_cell" => {
            let (r, c) = (conn_arg(a, "row")?, conn_arg(a, "col")?);
            let level = level_arg(a)?;
            let mut s = p.erc_settings();
            let was = s.cell(r, c);
            s.set_conn_cell(r, c, level);
            p.erc_matrix = project_options::normalize_erc(Some(s));
            Ok((
                json!({"project": p.name, "row": r.name(), "col": c.name(), "was": erc::level_name(was), "level": erc::level_name(level)}),
                true,
            ))
        }
        _ => Err(format!("Unknown tool {tool}")),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_vpoa(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !TOOLS.contains(&tool) {
            return None;
        }
        Some((|| {
            let pi = match a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                Some(q) => self
                    .ws
                    .projects
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(q))
                    .ok_or_else(|| format!("No project called '{q}'"))?,
                None => match self.active.and_then(|id| project_of(&self.ws, id)) {
                    Some(pi) => pi,
                    None if self.ws.projects.is_empty() => return Err("The workspace has no projects".into()),
                    None => self.ws.projects.len() - 1,
                },
            };
            let (out, changed) = options_tool(&mut self.ws.projects[pi], tool, a)?;
            if changed {
                self.mark_project_modified(pi);
            }
            Ok(out)
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_edit_and_read_back() {
        let mut p = Project::new("T.PrjPcb".into());
        let (g, _) = options_tool(&mut p, "get_project_options", &json!({})).unwrap();
        assert_eq!(g["connection_matrix"]["cells"].as_array().unwrap().len(), 17);
        assert_eq!(g["connection_matrix"]["customized"], false);
        assert!(g["tabs"]["comparator"].is_object());
        let (_, ch) = options_tool(&mut p, "set_project_options_general", &json!({"description": "Hi"})).unwrap();
        assert!(ch);
        options_tool(&mut p, "set_erc_level", &json!({"check": "Circular Document Dependency", "level": "warning"})).unwrap();
        assert_eq!(p.erc_settings().level_of("circular_dependency"), ErcLevel::Warning);
        options_tool(&mut p, "set_connection_matrix_cell", &json!({"row": "Input Port", "col": 2, "level": "Fatal"})).unwrap();
        assert_eq!(p.erc_settings().cell(erc::ConnType::OutputPin, erc::ConnType::InputPort), ErcLevel::Fatal);
        let (g, _) = options_tool(&mut p, "get_project_options", &json!({})).unwrap();
        assert_eq!(g["tabs"]["general"]["description"], "Hi");
        assert!(options_tool(&mut p, "set_erc_level", &json!({"check": "nope", "level": "Error"})).is_err());
        assert!(options_tool(&mut p, "set_connection_matrix_cell", &json!({"row": 99, "col": 0, "level": "Error"})).is_err());
    }
}
