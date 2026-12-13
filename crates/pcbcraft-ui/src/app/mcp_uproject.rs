//! MCP tools of the project tree: the project version, and the tree as JSON (the same
//! folders and rows the Projects panel draws). Also the variant rename the tree uses.

use super::panels::{gen_category, generated_files, group_rows, group_title, kind_name, DocGroup};
use super::*;
use crate::model::ProjectVersion;
use serde_json::{json, Value};
use std::path::Path;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "set_project_version",
            "description": "Sets the Major and Minor version of a project (shown in the Projects tree as Major.Minor). Marks the project as changed.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"},
                "major": {"type": "integer", "minimum": 0, "maximum": 9999},
                "minor": {"type": "integer", "minimum": 0, "maximum": 9999}
            }, "required": ["major", "minor"]}
        }),
        json!({
            "name": "project_tree",
            "description": "The Projects tree of a project as JSON: version, current variant and variants, the folders with their documents (depth = indent level, sheets in hierarchy order) and the files of the output folder.",
            "inputSchema": {"type": "object", "properties": {
                "project": {"type": "string", "description": "Project name (default: the open document's project)"}
            }, "required": []}
        }),
    ]
}

/// The Projects tree of a project as JSON (the folders and rows of `WorkbenchApp::tree`).
pub(super) fn tree_json(project: &Project, out_folder: &Path) -> Value {
    let rows = |g: DocGroup| -> Vec<Value> {
        group_rows(project, g)
            .into_iter()
            .map(|(i, depth)| {
                let d = &project.docs[i];
                json!({"id": d.id, "name": d.name, "kind": kind_name(&d.kind), "depth": depth})
            })
            .collect()
    };
    let files: Vec<Value> = generated_files(out_folder)
        .iter()
        .map(|p| json!({"name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), "category": gen_category(p)}))
        .collect();
    let folder = |g: DocGroup| json!({"name": group_title(g), "documents": rows(g)});
    json!({
        "project": project.name,
        "version": project.version.to_string(),
        "variant": {"current": project.variants.get(project.current_variant), "variants": project.variants},
        "folders": [
            folder(DocGroup::Source),
            folder(DocGroup::Libs),
            folder(DocGroup::Templates),
            {"name": group_title(DocGroup::Settings), "documents": std::iter::once(json!({"name": "Options", "depth": 0})).chain(rows(DocGroup::Settings)).collect::<Vec<Value>>()},
            {"name": "Generated", "files": files},
        ]
    })
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_uproject(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "set_project_version" => self.set_project_version_tool(a),
            "project_tree" => self.project_tree_tool(a),
            _ => return None,
        };
        Some(r)
    }

    fn set_project_version_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let part = |k: &str| -> Result<u32, String> {
            let n = a.get(k).and_then(Value::as_u64).ok_or_else(|| format!("'{k}' must be a whole number"))?;
            u32::try_from(n)
                .ok()
                .filter(|n| *n <= 9999)
                .ok_or_else(|| format!("'{k}' must be from 0 to 9999"))
        };
        let v = ProjectVersion {
            major: part("major")?,
            minor: part("minor")?,
        };
        self.set_project_version(pi, v);
        Ok(json!({"project": self.ws.projects[pi].name, "version": v.to_string()}))
    }

    fn project_tree_tool(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        Ok(tree_json(&self.ws.projects[pi], &self.outjob_folder(pi)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKind, Document, Sheet, SheetSymbol};

    fn project() -> Project {
        let mut p = Project::new("Demo.PrjPcb".into());
        p.add_variant("Base").unwrap();
        p.add_variant("Lite").unwrap();
        p
    }

    #[test]
    fn variant_names_are_unique_ignoring_case() {
        let mut p = project();
        assert!(p.add_variant("base").is_err(), "a second 'Base' must be refused");
        assert!(p.add_variant("  ").is_err(), "an empty name must be refused");
        assert!(p.rename_variant("Base", "lite").is_err(), "renaming onto another variant must be refused");
        assert!(p.rename_variant("Base", "Base").is_ok(), "keeping the same name is fine");
        assert_eq!(p.variants, ["[No Variations]", "Base", "Lite"]);
    }

    #[test]
    fn rename_keeps_the_definition_and_the_no_variation_entry() {
        let mut p = project();
        p.variant_defs[1].set_fitted("R1", false);
        p.rename_variant("Lite", "Light").unwrap();
        assert_eq!(p.variants[2], "Light");
        assert_eq!(p.variant_defs[1].name, "Light");
        assert!(!p.variant_defs[1].is_fitted("R1"), "the definition moves with its name");
        assert!(p.rename_variant("[No Variations]", "None").is_err());
    }

    fn sheet(child: Option<&str>) -> Sheet {
        let mut s = Sheet::default();
        if let Some(c) = child {
            s.sheet_symbols.push(SheetSymbol {
                locked: false,
                pos: [0.0; 2],
                size: [10.0; 2],
                designator: "S1".into(),
                child: c.into(),
                entries: vec![],
                colours: Default::default(),
                link: Default::default(),
            });
        }
        s
    }

    #[test]
    fn tree_json_lists_the_folders_and_the_version() {
        let mut p = project();
        p.version = ProjectVersion { major: 2, minor: 3 };
        p.current_variant = 1;
        p.docs.push(Document {
            id: 1,
            name: "Top.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet(Some("Power.SchDoc")))),
        });
        p.docs.push(Document {
            id: 2,
            name: "Power.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet(None))),
        });
        p.docs.push(Document {
            id: 3,
            name: "Board.PcbDoc".into(),
            kind: DocKind::Bom,
        });
        p.docs.push(Document {
            id: 4,
            name: "Variants".into(),
            kind: DocKind::Variants,
        });
        p.docs.push(Document {
            id: 5,
            name: "TitleBlock".into(),
            kind: DocKind::SheetTemplate(Box::default()),
        });
        let v = tree_json(&p, Path::new("/nonexistent/outputs"));
        assert_eq!(v["version"], "2.3");
        assert_eq!(v["variant"]["current"], "Base");
        let folders = v["folders"].as_array().unwrap();
        assert_eq!(folders.len(), 5, "Source, Libs, Templates, Settings and Generated: no Output folder");
        let src = folders[0]["documents"].as_array().unwrap();
        assert_eq!(
            src.iter().map(|d| d["name"].as_str().unwrap()).collect::<Vec<_>>(),
            ["Top.SchDoc", "Power.SchDoc"]
        );
        assert_eq!(src[1]["depth"], 1, "the child sheet sits one level under its parent");
        let libs = folders[1]["documents"].as_array().unwrap();
        assert_eq!(libs[0]["kind"], "Bom");
        assert_eq!(folders[2]["documents"][0]["kind"], "Title Block", "the title block row is labelled Title Block");
        assert_eq!(folders[2]["name"], "Templates");
        assert_eq!(folders[3]["name"], "Settings");
        assert_eq!(folders[3]["documents"][0]["name"], "Options", "the Options row comes first");
        assert_eq!(folders[3]["documents"][1]["name"], "Variants", "then the Variants document");
        assert_eq!(folders[3]["documents"][1]["kind"], "Variants");
        assert!(
            folders[2]["documents"].as_array().unwrap().iter().all(|d| d["kind"] != "Variants"),
            "not a template"
        );
        assert_eq!(folders[4]["name"], "Generated");
        assert_eq!(folders[4]["files"].as_array().unwrap().len(), 0);
    }
}
