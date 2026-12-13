//! MCP tools for the project's ERC matrix: the pin-type table (No Report / Warning / Error /
//! Fatal per pair of pin types) and the level of each other check. `get_erc_matrix`,
//! `set_erc_matrix_cell`, `set_erc_check_level` and `reset_erc_matrix`.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::netlist::erc::{self, ErcLevel, ErcSettings};
use serde_json::{json, Value};

const TOOLS: [&str; 4] = ["get_erc_matrix", "set_erc_matrix_cell", "set_erc_check_level", "reset_erc_matrix"];

const LEVELS: &str = "NoReport, Warning, Error or Fatal";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project name (e.g. DemoBoard.PrjPcb); defaults to the open project"});
    let pin_type = json!({"type": "string", "description": "Pin type: Input, Output, Bidirectional, Passive, Power, OpenCollector, OpenEmitter or HiZ"});
    vec![
        json!({
            "name": "get_erc_matrix",
            "description": "Read the ERC settings of a project: the pin-type table (rows and columns in the order of pin_types; each cell is the level reported when two pins of those types share a net) and the level of each other check. customized is false while the project uses the built-in standard table.",
            "inputSchema": {"type": "object", "properties": {"project": project}, "required": []}
        }),
        json!({
            "name": "set_erc_matrix_cell",
            "description": format!("Set what ERC reports when a pin of type a and a pin of type b meet on one net: {LEVELS}. The table is symmetric, so the cell (b, a) changes too. The first change copies the standard table into the project. Returns the cell's previous and new level."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project,
                    "a": pin_type,
                    "b": pin_type,
                    "level": {"type": "string", "description": LEVELS}
                },
                "required": ["a", "b", "level"]
            }
        }),
        json!({
            "name": "set_erc_check_level",
            "description": format!("Set the level of one ERC check other than the pin-type table: {LEVELS}. unconnected_pin (pins on no net), single_pin_net, undriven_input (inputs on a net with no driver), unpowered_power_pin, floating_label (labels and ports connected to nothing), duplicate_designator, net_with_multiple_names. Returns the previous and new level."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": project,
                    "check": {"type": "string", "enum": ["unconnected_pin", "single_pin_net", "undriven_input", "unpowered_power_pin", "floating_label", "duplicate_designator", "net_with_multiple_names"]},
                    "level": {"type": "string", "description": LEVELS}
                },
                "required": ["check", "level"]
            }
        }),
        json!({
            "name": "reset_erc_matrix",
            "description": "Put the ERC settings back to the built-in standard table and levels (the project stores no table again). With a and b, only that pin-type cell goes back to its standard level.",
            "inputSchema": {
                "type": "object",
                "properties": {"project": project, "a": pin_type, "b": pin_type},
                "required": []
            }
        }),
    ]
}

fn str_arg<'a>(a: &'a Value, key: &str) -> Result<&'a str, String> {
    a.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("'{key}' is required"))
}

fn pin_type_arg(a: &Value, key: &str) -> Result<crate::model::PinType, String> {
    let s = str_arg(a, key)?;
    erc::parse_pin_type(s)
        .ok_or_else(|| format!("Unknown pin type '{s}' for '{key}'; use Input, Output, Bidirectional, Passive, Power, OpenCollector, OpenEmitter or HiZ"))
}

fn level_arg(a: &Value) -> Result<ErcLevel, String> {
    let s = str_arg(a, "level")?;
    erc::parse_level(s).ok_or_else(|| format!("Unknown level '{s}'; use {LEVELS}"))
}

/// The whole ERC settings of a project as JSON (pin-type table and check levels).
fn settings_json(project: &Project) -> Value {
    let s = project.erc_settings();
    let types = erc::pin_types();
    let names: Vec<&str> = types.iter().map(|t| erc::type_name(*t)).collect();
    let matrix: Vec<Vec<&str>> = types.iter().map(|&a| types.iter().map(|&b| erc::level_name(s.pair(a, b))).collect()).collect();
    let checks: serde_json::Map<String, Value> = s.checks().iter().map(|(n, l)| (n.to_string(), json!(erc::level_name(*l)))).collect();
    json!({
        "project": project.name,
        "customized": project.erc_matrix.is_some(),
        "pin_types": names,
        "matrix": matrix,
        "checks": checks,
    })
}

/// Runs one of the matrix tools on `project`. Mutating tools change the project's `erc_matrix`.
fn matrix_tool(project: &mut Project, tool: &str, a: &Value) -> Result<Value, String> {
    match tool {
        "get_erc_matrix" => Ok(settings_json(project)),
        "set_erc_matrix_cell" => {
            let (x, y) = (pin_type_arg(a, "a")?, pin_type_arg(a, "b")?);
            let level = level_arg(a)?;
            let mut s: ErcSettings = project.erc_settings();
            let before = s.pair(x, y);
            s.set_cell(x, y, level);
            project.erc_matrix = Some(s);
            Ok(json!({
                "project": project.name,
                "a": erc::type_name(x),
                "b": erc::type_name(y),
                "previous": erc::level_name(before),
                "level": erc::level_name(level),
            }))
        }
        "set_erc_check_level" => {
            let check = str_arg(a, "check")?;
            let level = level_arg(a)?;
            let mut s = project.erc_settings();
            let before = s.check_level(check).ok_or_else(|| format!("Unknown check '{check}'"))?;
            s.set_check_level(check, level);
            project.erc_matrix = Some(s);
            Ok(json!({
                "project": project.name,
                "check": check,
                "previous": erc::level_name(before),
                "level": erc::level_name(level),
            }))
        }
        "reset_erc_matrix" => {
            let cell = a.get("a").is_some() || a.get("b").is_some();
            if cell {
                let (x, y) = (pin_type_arg(a, "a")?, pin_type_arg(a, "b")?);
                let mut s = project.erc_settings();
                s.reset_cell(x, y);
                project.erc_matrix = Some(s);
                Ok(
                    json!({"project": project.name, "reset": format!("{} / {}", erc::type_name(x), erc::type_name(y)), "level": erc::level_name(project.erc_settings().pair(x, y))}),
                )
            } else {
                project.reset_erc_matrix();
                Ok(json!({"project": project.name, "reset": "all", "customized": false}))
            }
        }
        _ => Err(format!("Unknown tool {tool}")),
    }
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ercmatrix(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !TOOLS.contains(&tool) {
            return None;
        }
        Some(self.matrix_call(tool, a))
    }

    /// Project named by `project`, else the project of the open document, else the last one.
    fn matrix_project_index(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = a.get("project").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }

    fn matrix_call(&mut self, tool: &str, a: &Value) -> Result<Value, String> {
        let pi = self.matrix_project_index(a)?;
        let out = matrix_tool(&mut self.ws.projects[pi], tool, a)?;
        if tool != "get_erc_matrix" {
            // The table belongs to the project, not to one sheet: every sheet is marked modified.
            let ids: Vec<u64> = self.ws.projects[pi]
                .docs
                .iter()
                .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
                .map(|d| d.id)
                .collect();
            for id in ids {
                self.state(id).modified = true;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Document;
    #[cfg(test)]
    use crate::netlist::{Netlist, NlNet, PinRef, SchLocation};

    fn pin(des: &str, num: &str, ptype: crate::model::PinType, pos: [f32; 2]) -> PinRef {
        PinRef {
            part_uid: 0,
            unit: 0,
            designator: des.into(),
            pin: num.into(),
            pin_name: String::new(),
            ptype,
            doc: 1,
            pos,
        }
    }

    fn project() -> Project {
        let mut p = Project::new("Test.PrjPcb".into());
        p.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        p
    }

    /// An Output driving an Input on one net: silent in the standard table.
    fn net() -> Netlist {
        Netlist {
            nets: vec![NlNet {
                name: "D".into(),
                named: true,
                pins: vec![
                    pin("U1", "1", crate::model::PinType::Output, [0.0, 0.0]),
                    pin("U2", "2", crate::model::PinType::Input, [4.0, 0.0]),
                ],
                has_power_port: false,
            }],
            ..Default::default()
        }
    }

    fn count(p: &Project, nl: &Netlist) -> usize {
        erc::check(p, nl, &p.erc_settings()).len()
    }

    #[test]
    fn tool_schemas_name_the_four_tools() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, TOOLS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn set_cell_changes_the_erc_output_and_reset_undoes_it() {
        let mut p = project();
        let nl = net();
        assert_eq!(count(&p, &nl), 0);
        let r = matrix_tool(&mut p, "set_erc_matrix_cell", &json!({"a": "Input", "b": "Output", "level": "warning"})).unwrap();
        assert_eq!(r["previous"], "NoReport");
        assert_eq!(r["level"], "Warning");
        assert!(p.erc_matrix.is_some());
        assert_eq!(count(&p, &nl), 1);

        // Reading the table shows the symmetric cell in both orders.
        let g = matrix_tool(&mut p, "get_erc_matrix", &json!({})).unwrap();
        assert_eq!(g["customized"], true);
        assert_eq!(g["matrix"][1][2], "Warning");
        assert_eq!(g["matrix"][2][1], "Warning");

        matrix_tool(&mut p, "reset_erc_matrix", &json!({"a": "Input", "b": "Output"})).unwrap();
        assert_eq!(count(&p, &nl), 0);
        matrix_tool(&mut p, "reset_erc_matrix", &json!({})).unwrap();
        assert!(p.erc_matrix.is_none());
    }

    #[test]
    fn set_cell_to_fatal_and_bad_input_is_refused() {
        let mut p = project();
        matrix_tool(&mut p, "set_erc_matrix_cell", &json!({"a": "Output", "b": "Output", "level": "Fatal"})).unwrap();
        assert_eq!(
            p.erc_settings().pair(crate::model::PinType::Output, crate::model::PinType::Output),
            ErcLevel::Fatal
        );
        assert!(matrix_tool(&mut p, "set_erc_matrix_cell", &json!({"a": "Nope", "b": "Output", "level": "Error"})).is_err());
        assert!(matrix_tool(&mut p, "set_erc_matrix_cell", &json!({"a": "Input", "b": "Output", "level": "Loud"})).is_err());
        assert!(matrix_tool(&mut p, "set_erc_matrix_cell", &json!({"a": "Input", "b": "Output"})).is_err());
    }

    #[test]
    fn set_check_level_changes_a_report() {
        let mut p = project();
        let mut nl = Netlist::default();
        nl.floating.push(("SPARE".into(), SchLocation { doc: 1, pos: [0.0, 0.0] }));
        assert_eq!(count(&p, &nl), 1);
        let r = matrix_tool(&mut p, "set_erc_check_level", &json!({"check": "floating_label", "level": "NoReport"})).unwrap();
        assert_eq!(r["previous"], "Warning");
        assert_eq!(count(&p, &nl), 0);
        assert!(matrix_tool(&mut p, "set_erc_check_level", &json!({"check": "bogus", "level": "Error"})).is_err());
    }
}
