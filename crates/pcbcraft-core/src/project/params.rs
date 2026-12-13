//! Parameters in text. A text on a sheet or a board may name a parameter as `[Name]`;
//! drawing and output replace it with the value (`expand`). The saved text keeps `[Name]`, so changing
//! the parameter updates every text that uses it.
//!
//! The names a text can use, first match wins (compared without case): the specials (`DocumentName` = the
//! document name, `Title` = the project's Title when it is set, else the document name, `SheetNumber`,
//! `SheetTotal` (sheets only), `CurrentDate`, `Date`, `CurrentTime`, `ProjectName`, `Version`, `Variant`),
//! then the sheet's own parameters (`Sheet::params`, "*" = unset), then the project's parameters (the
//! standard ones and the custom ones of the Parameters pane / Project Options > Parameters), then the
//! template's default parameters. A name whose value is empty everywhere
//! is known and expands to nothing; a name found nowhere stays as written, so the user can see it.
//! `[[` writes a literal `[`.

use crate::model::{DocKind, Project};
use crate::sheet_geom::title_block::{self, TbValues};
use std::collections::BTreeMap;

/// The values a text can name, in priority order (see the module doc).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamScope {
    entries: Vec<(String, String)>,
}

impl ParamScope {
    /// Adds a name with its value. Earlier names win over later ones.
    pub fn push(&mut self, name: &str, value: &str) {
        self.entries.push((name.to_string(), value.to_string()));
    }

    /// The value of `name` (no case): the first non-empty one; `Some("")` when the name is known but
    /// empty everywhere; None when no name matches.
    pub fn get(&self, name: &str) -> Option<&str> {
        let mut known = false;
        for (k, v) in &self.entries {
            if k.eq_ignore_ascii_case(name) {
                if !v.is_empty() {
                    return Some(v.as_str());
                }
                known = true;
            }
        }
        known.then_some("")
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The scope of the title block and of the texts of a sheet: specials, the sheet's parameters ("*" is
/// unset), the project's parameters, then the template's defaults. `sheet_number` 0 = not a sheet.
pub fn scope_of(v: &TbValues, sheet: &BTreeMap<String, String>, tpl: &[(String, String)]) -> ParamScope {
    let mut s = ParamScope::default();
    // The project's Title (a standard parameter) names the project; an empty one falls back to the document name.
    let project_title = v.project_params.get("Title").filter(|t| !t.is_empty()).unwrap_or(&v.title);
    s.push("DocumentName", &v.title);
    s.push("Title", project_title);
    if v.sheet_number > 0 {
        s.push("SheetNumber", &v.sheet_number.to_string());
        s.push("SheetTotal", &v.sheet_total.to_string());
    }
    s.push("CurrentDate", &v.date);
    s.push("CurrentTime", &v.time);
    s.push("Date", &v.date);
    s.push("ProjectName", &v.project_name);
    s.push("Version", &v.version);
    s.push("Variant", &v.variant);
    for (k, val) in sheet {
        s.push(k, if val == "*" { "" } else { val });
    }
    for (k, val) in &v.project_params {
        s.push(k, val);
    }
    for (k, val) in tpl {
        s.push(k, val);
    }
    s
}

/// The scope of document `doc` of `project` (a sheet or a board). Empty when there is no such document.
pub fn scope_for_doc(project: &Project, doc: u64) -> ParamScope {
    let Some(d) = project.docs.iter().find(|d| d.id == doc) else {
        return ParamScope::default();
    };
    match &d.kind {
        DocKind::Sheet(_) => {
            let (number, total) = sheet_numbers(project, doc);
            let values = title_block::values_of(project, &d.name, number, total);
            let sheet = match &d.kind {
                DocKind::Sheet(s) => s.params.clone(),
                _ => BTreeMap::new(),
            };
            // The template's defaults apply to every sheet of a project that has one (as the block does).
            let tpl = title_block::source_in(project, doc, &d.name).map(|t| t.tpl.params).unwrap_or_default();
            scope_of(&values, &sheet, &tpl)
        }
        _ => {
            let values = title_block::values_of(project, &d.name, 0, 0);
            scope_of(&values, &BTreeMap::new(), &[])
        }
    }
}

/// The sheet of document `doc` as it is plotted: its variant types and its parameter scope.
pub fn plot_sheet<'a>(project: &Project, doc: &crate::model::Document, sheet: &'a crate::model::Sheet) -> std::borrow::Cow<'a, crate::model::Sheet> {
    let mut s = project.sheet_in_variant(sheet).into_owned();
    s.param_scope = scope_for_doc(project, doc.id);
    s.doc_font = crate::sheet_geom::title_block::page_template(project, doc.id).font;
    std::borrow::Cow::Owned(s)
}

/// A copy of board `pcb` (document `doc`) that carries the parameter scope of its project, for output.
pub fn scoped_board(ws: &crate::model::Workspace, doc: &crate::model::Document, pcb: &crate::model::Pcb) -> crate::model::Pcb {
    let mut p = pcb.clone();
    p.param_scope = crate::project::lookup::project_of_doc(ws, doc.id)
        .map(|pr| scope_for_doc(pr, doc.id))
        .unwrap_or_default();
    p
}

/// A copy of board `pcb` (document `doc` of `project`) that carries the parameter scope, for output.
pub fn scoped_board_in(project: &Project, doc: &crate::model::Document, pcb: &crate::model::Pcb) -> crate::model::Pcb {
    let mut p = pcb.clone();
    p.param_scope = scope_for_doc(project, doc.id);
    p
}

/// The position (1-based) of sheet `doc` among the project's sheets and the number of sheets.
pub fn sheet_numbers(project: &Project, doc: u64) -> (usize, usize) {
    let sheets: Vec<u64> = project.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.id).collect();
    let number = sheets.iter().position(|id| *id == doc).map_or(1, |i| i + 1);
    (number, sheets.len().max(1))
}

/// `text` with every `[Name]` replaced by its value in `scope`. An unknown name stays as written, and
/// `[[` gives a literal `[`.
pub fn expand(text: &str, scope: &ParamScope) -> String {
    if !text.contains('[') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            if chars.get(i + 1) == Some(&'[') {
                out.push('[');
                i += 2;
                continue;
            }
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 && chars.get(j) == Some(&']') {
                let name: String = chars[i + 1..j].iter().collect();
                if let Some(v) = scope.get(&name) {
                    out.push_str(v);
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The expanded text for a Properties preview: Some only when `text` names something (has a `[`).
pub fn preview(text: &str, scope: &ParamScope) -> Option<String> {
    text.contains('[').then(|| expand(text, scope))
}

/// The automatic values a schematic sheet has (`[Name]`, computed for the document; see `scope_for_doc`).
pub const AUTOMATIC_SHEET: [&str; 9] = [
    "CurrentDate",
    "CurrentTime",
    "Date",
    "DocumentName",
    "SheetNumber",
    "SheetTotal",
    "ProjectName",
    "Version",
    "Variant",
];
/// The automatic values a board has: as a sheet, but without the sheet numbers.
pub const AUTOMATIC_BOARD: [&str; 7] = ["CurrentDate", "CurrentTime", "Date", "DocumentName", "ProjectName", "Version", "Variant"];

/// The parameters of one document, in the three groups of the Parameters pane (and `list_parameters`).
/// Each row is (name, value); the names are the ones a text writes as `[Name]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamGroups {
    /// Computed for the document (read only): the current date and time, the document and sheet numbers...
    pub automatic: Vec<(String, String)>,
    /// The standard project parameters (`STANDARD_PARAMS`), as the project holds them, "" when empty.
    pub standard: Vec<(String, String)>,
    /// The project's custom parameters, in the order of Project Options > Parameters.
    pub custom: Vec<(String, String)>,
}

/// The three groups of document `doc` of `project`. A value a sheet sets for a standard name (its own
/// `Sheet::params`) overrides the project's value on that sheet only; the group shows the project's value.
pub fn groups_of(project: &Project, doc: u64) -> ParamGroups {
    let scope = scope_for_doc(project, doc);
    let is_sheet = project.docs.iter().find(|d| d.id == doc).is_some_and(|d| matches!(d.kind, DocKind::Sheet(_)));
    let names: &[&str] = if is_sheet { &AUTOMATIC_SHEET } else { &AUTOMATIC_BOARD };
    let params = &project.options.parameters;
    ParamGroups {
        automatic: names.iter().map(|n| (n.to_string(), scope.get(n).unwrap_or("").to_string())).collect(),
        standard: crate::model::popts_b::STANDARD_PARAMS
            .iter()
            .map(|n| (n.to_string(), params.standard_value(n).to_string()))
            .collect(),
        custom: params.params.iter().map(|p| (p.name.clone(), p.value.clone())).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Sheet};

    fn scope(pairs: &[(&str, &str)]) -> ParamScope {
        let mut s = ParamScope::default();
        for (k, v) in pairs {
            s.push(k, v);
        }
        s
    }

    #[test]
    fn a_project_parameter_expands_and_the_name_has_no_case() {
        let s = scope(&[("Customer", "ACME")]);
        assert_eq!(expand("For [Customer]", &s), "For ACME");
        assert_eq!(expand("[customer] and [CUSTOMER]", &s), "ACME and ACME");
    }

    #[test]
    fn an_unknown_name_stays_as_written_and_an_empty_one_is_empty() {
        let s = scope(&[("Empty", "")]);
        assert_eq!(expand("[Nobody]", &s), "[Nobody]");
        assert_eq!(expand("a[Empty]b", &s), "ab");
        assert_eq!(expand("[ not a name ]", &s), "[ not a name ]");
        assert_eq!(expand("[]", &s), "[]");
    }

    #[test]
    fn double_bracket_is_a_literal_bracket() {
        let s = scope(&[("Customer", "ACME")]);
        assert_eq!(expand("[[Customer]", &s), "[Customer]", "the escape keeps the name as text");
        assert_eq!(expand("x [[ y", &s), "x [ y");
    }

    #[test]
    fn the_first_match_wins_and_empty_values_fall_through() {
        let s = scope(&[("Rev", ""), ("Rev", "B"), ("Rev", "C")]);
        assert_eq!(s.get("rev"), Some("B"));
        assert_eq!(expand("[Rev]", &s), "B");
    }

    #[test]
    fn the_project_scope_takes_specials_sheet_and_project_values_in_that_order() {
        let values = TbValues {
            title: "Power".into(),
            sheet_number: 2,
            sheet_total: 5,
            date: "13/11/2026".into(),
            time: "09:30".into(),
            project_name: "Board.PrjPcb".into(),
            version: "1.2".into(),
            variant: "[No Variations]".into(),
            project_params: [("Customer".to_string(), "ACME".to_string()), ("Owner".to_string(), "project".to_string())]
                .into_iter()
                .collect(),
        };
        let sheet: BTreeMap<String, String> = [("Owner".to_string(), "sheet".to_string()), ("Unset".to_string(), "*".to_string())]
            .into_iter()
            .collect();
        let s = scope_of(&values, &sheet, &[("Rev".into(), "A".into())]);
        assert_eq!(expand("[Title] [SheetNumber]/[SheetTotal] [Date]", &s), "Power 2/5 13/11/2026");
        assert_eq!(expand("[ProjectName] [Version]", &s), "Board.PrjPcb 1.2");
        assert_eq!(expand("[CurrentDate] [CurrentTime]", &s), "13/11/2026 09:30");
        assert_eq!(expand("[Customer] [Owner] [Rev]", &s), "ACME sheet A", "the sheet's value beats the project's");
        assert_eq!(expand("[Unset]", &s), "", "'*' is unset, so the name is known but empty");
    }

    #[test]
    fn a_board_has_no_sheet_numbers() {
        let s = scope_of(
            &TbValues {
                title: "Board".into(),
                ..Default::default()
            },
            &BTreeMap::new(),
            &[],
        );
        assert_eq!(expand("[SheetNumber]", &s), "[SheetNumber]");
        assert_eq!(expand("[Title]", &s), "Board");
    }

    #[test]
    fn the_scope_of_a_sheet_document_reads_the_project() {
        let mut project = Project::new("P.PrjPcb".into());
        project.options.parameters.set("Customer", "ACME").unwrap();
        let mut sheet = Sheet {
            title: "a".into(),
            ..Sheet::default()
        };
        sheet.params.insert("DrawnBy".into(), "Ann".into());
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet)),
        });
        project.docs.push(Document {
            id: 2,
            name: "B.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        let s = scope_for_doc(&project, 2);
        assert_eq!(expand("[Customer] [SheetNumber]/[SheetTotal] [Title]", &s), "ACME 2/2 B.SchDoc");
        assert_eq!(expand("[DrawnBy]", &scope_for_doc(&project, 1)), "Ann");
        assert!(scope_for_doc(&project, 99).is_empty());
    }

    #[test]
    fn preview_is_only_for_texts_that_name_something() {
        let s = scope(&[("Customer", "ACME")]);
        assert_eq!(preview("plain", &s), None);
        assert_eq!(preview("[Customer]!", &s), Some("ACME!".to_string()));
    }

    #[test]
    fn the_standard_project_parameter_is_used_and_a_sheet_value_overrides_it() {
        let mut project = Project::new("P.PrjPcb".into());
        project.options.parameters.set_standard("Author", "Ann").unwrap();
        let mut a = Sheet {
            title: "a".into(),
            ..Sheet::default()
        };
        a.params.insert("Author".into(), "Bo".into());
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(a)),
        });
        project.docs.push(Document {
            id: 2,
            name: "B.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        assert_eq!(
            expand("By [Author]", &scope_for_doc(&project, 2)),
            "By Ann",
            "the project's value where the sheet sets none"
        );
        assert_eq!(expand("By [Author]", &scope_for_doc(&project, 1)), "By Bo", "the sheet's own value wins");
        assert!(
            project.options.parameters.set("Author", "x").is_err(),
            "a standard name is not a custom parameter"
        );
    }

    #[test]
    fn the_project_title_names_the_project_and_the_automatic_values_expand() {
        let mut project = Project::new("P.PrjPcb".into());
        project.docs.push(Document {
            id: 2,
            name: "B.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        assert_eq!(
            expand("[Title] [DocumentName]", &scope_for_doc(&project, 2)),
            "B.SchDoc B.SchDoc",
            "no project Title: the document name"
        );
        project.options.parameters.set_standard("Title", "Main board").unwrap();
        let s = scope_for_doc(&project, 2);
        assert_eq!(expand("[Title] [DocumentName]", &s), "Main board B.SchDoc");
        let now = expand("[CurrentDate] [CurrentTime] [Date]", &s);
        assert!(!now.contains('['), "{now}");
        assert_eq!(now.split(' ').count(), 3, "{now}");
    }

    #[test]
    fn the_three_groups_of_a_sheet_and_of_a_board() {
        let mut project = Project::new("P.PrjPcb".into());
        project.options.parameters.set("Customer", "ACME").unwrap();
        project.options.parameters.set_standard("DrawnBy", "Ann").unwrap();
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        project.docs.push(Document {
            id: 2,
            name: "B.PcbDoc".into(),
            kind: DocKind::Pcb(Box::default()),
        });
        let sheet = groups_of(&project, 1);
        let names: Vec<&str> = sheet.automatic.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, AUTOMATIC_SHEET.to_vec());
        assert_eq!(sheet.automatic.iter().find(|x| x.0 == "SheetTotal").unwrap().1, "1");
        let standard: Vec<&str> = sheet.standard.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(standard, crate::model::popts_b::STANDARD_PARAMS.to_vec());
        assert_eq!(sheet.standard.iter().find(|x| x.0 == "DrawnBy").unwrap().1, "Ann");
        assert_eq!(sheet.custom, vec![("Customer".to_string(), "ACME".to_string())]);
        let board = groups_of(&project, 2);
        assert!(
            board.automatic.iter().all(|x| x.0 != "SheetNumber" && x.0 != "SheetTotal"),
            "a board has no sheet numbers"
        );
        assert_eq!(board.custom, sheet.custom);
    }

    #[test]
    fn a_format_15_project_reads_with_empty_standard_parameters() {
        let mut project = Project::new("P.PrjPcb".into());
        project.options.parameters.set("Customer", "ACME").unwrap();
        let ws = crate::model::Workspace {
            name: "W".into(),
            projects: vec![project],
            next_id: 10,
            format: 15,
        };
        let mut v = serde_json::to_value(&ws).unwrap();
        v["projects"][0]["options"]["parameters"].as_object_mut().unwrap().remove("standard");
        let back = crate::model::workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(back.format, crate::model::WORKSPACE_FORMAT);
        assert_eq!(back.projects[0].options.parameters.standard_value("Author"), "");
        assert_eq!(back.projects[0].options.parameters.value("Customer"), Some("ACME"));
    }
}
