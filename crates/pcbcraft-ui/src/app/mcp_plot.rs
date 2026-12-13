//! MCP tools for PDF and SVG output. Add tool schemas to `tools()` and handle them in `call`.
//! The files are written to the path the caller gives.

use super::*;
use crate::output::{pdf, plot, svg};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let layers = json!({"type": "array", "items": {"type": "string"},
        "description": "Layer names, drawn in this order (later on top), e.g. [\"Top Layer\", \"Top Overlay\", \"Mechanical 1\"]. Default: bottom, mid-layers, top, multi-layer, overlays, mechanical 1, keep-out."});
    let path = json!({"type": "string", "description": "File to write, e.g. /Users/me/Desktop/board.pdf"});
    let document = json!({"type": "string", "description": "Document name or id; defaults to the open document of the right type"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "export_schematic_pdf",
            "Write a PDF of the schematic sheets of a project, one page per sheet (the paper, frame and title block included).",
            json!({"project": {"type": "string", "description": "Project name; defaults to the open project"}, "path": path.clone()}),
            &["path"],
        ),
        t(
            "export_board_pdf",
            "Write a PDF of a PCB: the chosen layers on one page, the board plus a 5 mm margin. mirror = true prints the bottom side as seen from below.",
            json!({"document": document.clone(), "path": path.clone(), "layers": layers.clone(), "mirror": {"type": "boolean", "description": "Flip x for a bottom view"}}),
            &["path"],
        ),
        t(
            "export_svg",
            "Write an SVG of one schematic sheet or one PCB (sizes in mm).",
            json!({"document": document, "path": path, "layers": layers}),
            &["path"],
        ),
    ]
}

/// Name of a file or document without its extension ("DemoBoard.SchDoc" -> "DemoBoard").
fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

fn str_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty())
}

fn path_arg(a: &Value) -> Result<PathBuf, String> {
    str_arg(a, "path")
        .map(PathBuf::from)
        .ok_or_else(|| "'path' is required: the file to write".to_string())
}

/// The layers named in `layers`, or the default set of the board.
fn layers_arg(a: &Value, pcb: &Pcb) -> Result<Vec<Layer>, String> {
    match a.get("layers").and_then(|v| v.as_array()) {
        None => Ok(plot::default_layers(pcb)),
        Some(list) => list
            .iter()
            .map(|v| {
                let name = v.as_str().ok_or("'layers' must be a list of layer names")?;
                Layer::from_name(name).ok_or_else(|| format!("No layer called '{name}'"))
            })
            .collect(),
    }
}

/// Writes `bytes` to `path`, creating the folder when it is missing.
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_plot(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "export_schematic_pdf" => Some(self.plot_schematic_pdf(a)),
            "export_board_pdf" => Some(self.plot_board_pdf(a)),
            "export_svg" => Some(self.plot_svg(a)),
            _ => None,
        }
    }

    /// The document named by `document`, else the open document when it fits, else the first
    /// document that fits (in the open project first). `want`: Some(true) a PCB, Some(false) a
    /// schematic, None either.
    fn plot_doc_id(&self, a: &Value, want: Option<bool>) -> Result<u64, String> {
        let fits = |k: &DocKind| match want {
            Some(true) => matches!(k, DocKind::Pcb(_)),
            Some(false) => matches!(k, DocKind::Sheet(_)),
            None => matches!(k, DocKind::Sheet(_) | DocKind::Pcb(_)),
        };
        let what = match want {
            Some(true) => "PCB",
            Some(false) => "schematic",
            None => "schematic or PCB",
        };
        let all = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        if let Some(q) = str_arg(a, "document") {
            let d = all()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all().find(|d| stem_of(&d.name).eq_ignore_ascii_case(q)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if fits(&d.kind) {
                Ok(d.id)
            } else {
                Err(format!("{} is not a {what}", d.name))
            };
        }
        if let Some(d) = self.active.and_then(|id| all().find(|d| d.id == id)).filter(|d| fits(&d.kind)) {
            return Ok(d.id);
        }
        let in_open_project = self.active.and_then(|id| self.ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == id)));
        in_open_project
            .and_then(|p| p.docs.iter().find(|d| fits(&d.kind)))
            .or_else(|| all().find(|d| fits(&d.kind)))
            .map(|d| d.id)
            .ok_or_else(|| format!("There is no {what} in the workspace yet; create one with create_document"))
    }

    fn plot_schematic_pdf(&mut self, a: &Value) -> Result<Value, String> {
        let path = path_arg(a)?;
        let project = match str_arg(a, "project") {
            Some(q) => self
                .ws
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(q) || stem_of(&p.name).eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"))?,
            None => self
                .active
                .and_then(|id| self.ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == id)))
                .or(self.ws.projects.last())
                .ok_or("The workspace has no projects; create one with create_project")?,
        };
        let pages: Vec<plot::Page> = project
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some(plot::plot_sheet_tb(
                    &crate::project::params::plot_sheet(project, d, s),
                    stem_of(&d.name),
                    crate::sheet::title_block::source_in(project, d.id, &d.name).as_ref(),
                )),
                _ => None,
            })
            .collect();
        if pages.is_empty() {
            return Err(format!("{} has no schematic sheets", project.name));
        }
        let bytes = pdf::write(&pages, &project.name);
        write_file(&path, &bytes)?;
        Ok(json!({"path": path.display().to_string(), "pages": pages.len(), "bytes": bytes.len()}))
    }

    fn plot_board_pdf(&mut self, a: &Value) -> Result<Value, String> {
        let path = path_arg(a)?;
        let id = self.plot_doc_id(a, Some(true))?;
        let doc = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .ok_or("document not found")?;
        let DocKind::Pcb(pcb) = &doc.kind else {
            return Err(format!("{} is not a PCB", doc.name));
        };
        let layers = layers_arg(a, pcb)?;
        let mirror = a.get("mirror").and_then(|v| v.as_bool()).unwrap_or(false);
        let page = plot::plot_board(pcb, &layers, mirror);
        let bytes = pdf::write(&[page], stem_of(&doc.name));
        write_file(&path, &bytes)?;
        Ok(json!({"path": path.display().to_string(), "layers": layers.iter().map(|l| l.name()).collect::<Vec<_>>(), "mirror": mirror, "bytes": bytes.len()}))
    }

    fn plot_svg(&mut self, a: &Value) -> Result<Value, String> {
        let path = path_arg(a)?;
        let id = self.plot_doc_id(a, None)?;
        let doc = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == id)
            .ok_or("document not found")?;
        let page = match &doc.kind {
            DocKind::Sheet(s) => plot::plot_sheet(s, stem_of(&doc.name)),
            DocKind::Pcb(pcb) => {
                let layers = layers_arg(a, pcb)?;
                plot::plot_board(pcb, &layers, false)
            }
            _ => return Err(format!("{} is not a schematic or a PCB", doc.name)),
        };
        let text = svg::write(&page);
        write_file(&path, text.as_bytes())?;
        Ok(json!({"path": path.display().to_string(), "width_mm": page.size[0], "height_mm": page.size[1], "bytes": text.len()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb;

    #[test]
    fn three_export_tools_are_declared_with_a_path() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["export_schematic_pdf", "export_board_pdf", "export_svg"]);
        for t in tools() {
            assert!(t["inputSchema"]["required"].as_array().unwrap().iter().any(|r| r == "path"));
        }
    }

    #[test]
    fn layer_names_are_read_and_unknown_ones_refused() {
        let pcb = demo_pcb();
        let ok = layers_arg(&json!({"layers": ["Top Layer", "Mechanical1"]}), &pcb).unwrap();
        assert_eq!(ok, vec![Layer::Top, Layer::Mechanical(1)]);
        assert!(layers_arg(&json!({"layers": ["Nope"]}), &pcb).unwrap_err().contains("Nope"));
        assert_eq!(layers_arg(&json!({}), &pcb).unwrap(), crate::output::plot::default_layers(&pcb));
    }
}
