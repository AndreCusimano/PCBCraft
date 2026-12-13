//! MCP tools for docfiles: saving and opening the project-files layout, and listing its files.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::project::files as pf;
use serde_json::{json, Value};

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        tool(
            "save_project_files",
            "Save the open workspace as project files in a folder: a project group file (<name>.DsnWrk) and, for each project, a folder with its .PrjPcb file and one file per document. Only modified documents are rewritten, unless the folder differs from the open file (then all are). Returns the files written, the number kept and the files removed.",
            json!({"folder": {"type": "string", "description": "Folder to save into (created if missing); defaults to the folder of the open file"}}),
            &[],
        ),
        tool(
            "open_project_files",
            "Open a project group (.DsnWrk), a single project (.PrjPcb) or an old single-file workspace. Documents that are missing or unreadable are skipped and reported.",
            json!({"path": {"type": "string", "description": "File to open"}}),
            &["path"],
        ),
        tool(
            "project_files",
            "List the files of the open workspace in the project-files layout: the group file and, per project, its project file and document files, with whether each exists and whether the document is modified.",
            json!({}),
            &[],
        ),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_docfiles(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "save_project_files" => Some(self.mcp_save_project_files(a)),
            "open_project_files" => Some(self.mcp_open_project_files(a)),
            "project_files" => Some(Ok(self.mcp_project_files())),
            _ => None,
        }
    }

    fn mcp_save_project_files(&mut self, a: &Value) -> Result<Value, String> {
        let folder = match text_arg(a, "folder") {
            Some(f) => PathBuf::from(f),
            None => self
                .ws_path
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from(&self.prefs.workspace_dir)),
        };
        let safe = pf::safe_name(&self.ws.name, "Project Group 1");
        let stem = Path::new(&safe).file_stem().and_then(|s| s.to_str()).unwrap_or("Project Group 1").to_string();
        let group = folder.join(format!("{stem}.{}", pf::GROUP_EXT));
        let (target, report) = self.save_layout_at(group, false)?;
        self.after_save(target.clone(), false);
        let names = |v: &[PathBuf]| v.iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
        Ok(json!({
            "group": target.display().to_string(),
            "written": names(&report.written),
            "kept": report.kept,
            "removed": names(&report.removed),
        }))
    }

    fn mcp_open_project_files(&mut self, a: &Value) -> Result<Value, String> {
        let path = PathBuf::from(text_arg(a, "path").ok_or("'path' is required")?);
        let n = self.messages.len();
        if !self.open_from(path.clone()) {
            return Err(self
                .messages
                .last()
                .map(|m| m.text.clone())
                .unwrap_or_else(|| format!("Could not open {}", path.display())));
        }
        // A single-project group opens as its project file: that is the file reported.
        let opened = self.ws_path.clone().unwrap_or(path);
        let messages: Vec<String> = self.messages[n..].iter().map(|m| m.text.clone()).collect();
        let documents: usize = self.ws.projects.iter().map(|p| p.docs.len()).sum();
        Ok(json!({
            "opened": opened.display().to_string(),
            "projects": self.ws.projects.len(),
            "documents": documents,
            "messages": messages,
        }))
    }

    fn mcp_project_files(&self) -> Value {
        let base = self.ws_path.clone().unwrap_or_else(|| self.default_path());
        let layout = pf::plan_layout(&self.ws, &base);
        let mut files = vec![];
        if let Some(group) = &layout.group {
            files.push(json!({"path": group.display().to_string(), "kind": "group", "exists": group.is_file()}));
        }
        for pp in &layout.projects {
            let project = &self.ws.projects[pp.index];
            files.push(json!({"path": pp.file.display().to_string(), "kind": "project", "project": project.name, "exists": pp.file.is_file()}));
            for d in &pp.docs {
                let doc = &project.docs[d.index];
                let modified = self.states.get(&d.id).is_some_and(|s| s.modified);
                files.push(json!({
                    "path": d.path.display().to_string(),
                    "kind": "document",
                    "project": project.name,
                    "document": doc.name,
                    "id": d.id,
                    "exists": d.path.is_file(),
                    "modified": modified,
                }));
            }
        }
        json!({"group": layout.group.as_ref().map(|g| g.display().to_string()), "files": files})
    }
}
