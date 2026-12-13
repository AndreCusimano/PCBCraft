//! MCP tools for drawing: create a drawing from the default template, add views and
//! annotations, export PDF or SVG. Edits go through `mcp_drawing_edit`, so they land in the undo
//! history of the drawing like the editor's edits.
#![allow(clippy::match_single_binding)]

use super::*;
use crate::model::{DrawAnnotation, DrawView, DrawViewKind, Drawing, Project, Workspace};
use crate::output::drawing as dr;
use crate::project::library_store::{self as store, StoreKind};
use crate::units::{Nm, Pt};
use serde_json::{json, Value};
use std::path::PathBuf;

fn str_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty())
}

fn num_arg(a: &Value, k: &str) -> Option<f64> {
    a.get(k).and_then(|v| v.as_f64())
}

/// A point given as `[x, y]` in millimetres under `k`.
fn pt_arg(a: &Value, k: &str) -> Result<Option<Pt>, String> {
    let Some(v) = a.get(k) else { return Ok(None) };
    let arr = v.as_array().filter(|x| x.len() == 2).ok_or_else(|| format!("'{k}' must be [x, y] in mm"))?;
    let (x, y) = (
        arr[0].as_f64().ok_or_else(|| format!("'{k}' must be numbers"))?,
        arr[1].as_f64().ok_or_else(|| format!("'{k}' must be numbers"))?,
    );
    Ok(Some([Nm::from_mm(x), Nm::from_mm(y)]))
}

fn req_mm(a: &Value, k: &str) -> Result<f64, String> {
    num_arg(a, k).ok_or_else(|| format!("'{k}' (mm) is required"))
}

/// Document name without its extension ("DemoBoard.PcbDoc" -> "DemoBoard").
fn stem_of(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let document = json!({"type": "string", "description": "Drawing document name or id; defaults to the open drawing"});
    let sheet = json!({"type": "integer", "description": "Sheet index, from 0 (default 0)"});
    let kinds = "assembly_top, assembly_bottom, fabrication, drill_table, layer_stack, bom, bom_balloons, detail, isometric, section, notes";
    vec![
        t(
            "create_drawing",
            "Create a drawing document in a project: by default the template 'default' (A3 landscape with the top assembly, the fabrication view, the drill table, the layer stack and notes, scaled to fit). template 'empty' gives one blank A3 sheet.",
            json!({
                "project": {"type": "string", "description": "Project name; defaults to the open project"},
                "board": {"type": "string", "description": "Board document name or id the views show; default the project's first board"},
                "template": {"type": "string", "enum": ["default", "empty"], "description": "Starting content (default 'default')"},
                "name": {"type": "string", "description": "Document name; default Drawing1.DrawDoc, Drawing2.DrawDoc, ..."}
            }),
            &[],
        ),
        t(
            "add_drawing_view",
            &format!("Add a view to a sheet of a drawing. kind: {kinds}. x and y are the centre on the sheet in mm. scale = sheet mm per board mm (board views; default fits the board). section needs a and b (board points in mm)."),
            json!({
                "document": document.clone(),
                "sheet": sheet.clone(),
                "kind": {"type": "string", "description": format!("One of: {kinds}")},
                "board": {"type": "string", "description": "Board document name or id; default the project's first board"},
                "x": {"type": "number", "description": "Centre x on the sheet (mm); default the sheet centre"},
                "y": {"type": "number", "description": "Centre y on the sheet (mm); default the sheet centre"},
                "scale": {"type": "number", "description": "Sheet mm per board mm"},
                "title": {"type": "string", "description": "View title (default: the name of the kind)"},
                "variant": {"type": "string", "description": "bom: variant name (empty = none)"},
                "text": {"type": "string", "description": "notes: the text"},
                "a": {"type": "array", "items": {"type": "number"}, "description": "section: first board point [x, y] mm"},
                "b": {"type": "array", "items": {"type": "number"}, "description": "section: second board point [x, y] mm"},
                "view": {"type": "integer", "description": "bom_balloons, detail: index of the assembly or fabrication view on the sheet"},
                "center": {"type": "array", "items": {"type": "number"}, "description": "detail: board point [x, y] mm at the middle of the detail"},
                "radius": {"type": "number", "description": "detail: radius of the circle on the sheet (mm)"}
            }),
            &["kind"],
        ),
        t(
            "add_drawing_annotation",
            "Add an annotation to a sheet: text (x, y, text, height), line (x, y, x2, y2, width), dimension (view = index of a board view on the sheet, x, y, x2, y2 = board points in mm, offset = mm from the measured line on the sheet; the text is the board length), callout (view, x, y = board point, text).",
            json!({
                "document": document.clone(),
                "sheet": sheet.clone(),
                "kind": {"type": "string", "enum": ["text", "line", "dimension", "callout"]},
                "view": {"type": "integer", "description": "dimension, callout: index of the view on the sheet"},
                "x": {"type": "number"}, "y": {"type": "number"},
                "x2": {"type": "number"}, "y2": {"type": "number"},
                "text": {"type": "string"},
                "height": {"type": "number", "description": "text height in mm (default 3)"},
                "width": {"type": "number", "description": "line width in mm (default 0.3)"},
                "offset": {"type": "number", "description": "dimension: distance of the dimension line on the sheet (mm, default 8)"}
            }),
            &["kind"],
        ),
        t(
            "move_drawing_annotation",
            "Move an annotation of a sheet by dx, dy (sheet mm). A text or line moves with its points; a dimension slides its line along the normal of the measured segment (dx, dy projected); a callout's board point moves by the same sheet distance.",
            json!({
                "document": document.clone(),
                "sheet": sheet.clone(),
                "index": {"type": "integer", "description": "Annotation index on the sheet"},
                "dx": {"type": "number", "description": "Move along x (sheet mm, default 0)"},
                "dy": {"type": "number", "description": "Move along y (sheet mm, default 0)"}
            }),
            &["index"],
        ),
        t(
            "delete_drawing_annotation",
            "Delete an annotation of a sheet (one undo step). Index as in move_drawing_annotation.",
            json!({"document": document.clone(), "sheet": sheet.clone(), "index": {"type": "integer", "description": "Annotation index on the sheet"}}),
            &["index"],
        ),
        t(
            "apply_drawing_template",
            "Replace the sheets of a drawing with a template: 'Assembly A3', 'Fabrication A3', 'Assembly+Fab A2' or a drawing item of the general library (kind drawings). The board views point at the chosen board and are fitted to it.",
            json!({
                "document": document.clone(),
                "template": {"type": "string", "description": "Template name"},
                "board": {"type": "string", "description": "Board document name or id; default the project's first board"}
            }),
            &["template"],
        ),
        t(
            "add_bom_balloons",
            "Add numbered balloons to a sheet: a view with one balloon per BOM row, a leader to each part and the balloons on a ring around the board. The numbers are the BOM rows (same order as a bill of materials view of the same variant). 'view' is the assembly or fabrication view (index on the sheet; default the first one).",
            json!({
                "document": document.clone(),
                "sheet": sheet.clone(),
                "view": {"type": "integer", "description": "Index of the assembly or fabrication view on the sheet"},
                "variant": {"type": "string", "description": "Variant name (empty = none)"},
                "title": {"type": "string", "description": "View title (default Balloons)"}
            }),
            &[],
        ),
        t(
            "export_drawing",
            "Write a drawing to a file: format 'pdf' (all sheets, one page each; default) or 'svg' (one sheet, given by 'sheet').",
            json!({
                "document": document,
                "path": {"type": "string", "description": "File to write, e.g. /Users/me/Desktop/board-drawing.pdf"},
                "format": {"type": "string", "enum": ["pdf", "svg"]},
                "sheet": sheet
            }),
            &["path"],
        ),
    ]
}

/// The kind of a view from its tool name, with the arguments that belong to it.
fn kind_arg(a: &Value) -> Result<DrawViewKind, String> {
    let kind = str_arg(a, "kind").ok_or("'kind' is required")?;
    Ok(match kind.to_ascii_lowercase().replace('-', "_").as_str() {
        "assembly_top" | "assembly" => DrawViewKind::Assembly { bottom: false },
        "assembly_bottom" => DrawViewKind::Assembly { bottom: true },
        "fabrication" => DrawViewKind::Fabrication,
        "drill_table" | "drill" => DrawViewKind::DrillTable,
        "layer_stack" | "stackup" => DrawViewKind::LayerStack,
        "bom" | "bom_table" => DrawViewKind::BomTable { variant: str_arg(a, "variant").unwrap_or("").to_string() },
        "isometric" => DrawViewKind::Isometric,
        "section" => DrawViewKind::Section {
            a: pt_arg(a, "a")?.ok_or("section needs 'a' (board point [x, y] mm)")?,
            b: pt_arg(a, "b")?.ok_or("section needs 'b' (board point [x, y] mm)")?,
        },
        "notes" => DrawViewKind::Notes { text: str_arg(a, "text").unwrap_or("").to_string() },
        "bom_balloons" | "balloons" => DrawViewKind::BomBalloons { view: view_arg(a)?, variant: str_arg(a, "variant").unwrap_or("").to_string() },
        "detail" => DrawViewKind::Detail {
            view: view_arg(a)?,
            center: pt_arg(a, "center")?.ok_or("detail needs 'center' (board point [x, y] mm)")?,
            radius: Nm::from_mm(num_arg(a, "radius").ok_or("detail needs 'radius' (sheet mm)")?),
            scale: num_arg(a, "scale").filter(|s| *s > 0.0).ok_or("detail needs 'scale' (sheet mm per board mm)")? as f32,
        },
        other => return Err(format!("Unknown view kind '{other}' (assembly_top, assembly_bottom, fabrication, drill_table, layer_stack, bom, bom_balloons, detail, isometric, section, notes)")),
    })
}

/// The index of a view on the sheet, from `view`.
fn view_arg(a: &Value) -> Result<usize, String> {
    a.get("view")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .ok_or_else(|| "'view' (index of an assembly or fabrication view on the sheet) is required".to_string())
}

fn sheet_arg(a: &Value) -> usize {
    a.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0) as usize
}

fn is_assembly_like(k: &DrawViewKind) -> bool {
    matches!(k, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication)
}

fn is_board_kind(k: &DrawViewKind) -> bool {
    matches!(
        k,
        DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication | DrawViewKind::Isometric | DrawViewKind::Section { .. }
    )
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_drawing(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "create_drawing" => Some(self.mcp_create_drawing(a)),
            "add_drawing_view" => Some(self.mcp_add_drawing_view(a)),
            "add_drawing_annotation" => Some(self.mcp_add_drawing_annotation(a)),
            "export_drawing" => Some(self.mcp_export_drawing(a)),
            "move_drawing_annotation" => Some(self.mcp_move_drawing_annotation(a)),
            "delete_drawing_annotation" => Some(self.mcp_delete_drawing_annotation(a)),
            "apply_drawing_template" => Some(self.mcp_apply_drawing_template(a)),
            "add_bom_balloons" => Some(self.mcp_add_bom_balloons(a)),
            _ => None,
        }
    }

    /// The drawing named by `document`, else the open document when it is a drawing, else the first.
    fn mcp_drawing_id(&self, a: &Value) -> Result<u64, String> {
        let all = || self.ws.projects.iter().flat_map(|p| p.docs.iter());
        let is_drawing = |d: &Document| matches!(d.kind, DocKind::Drawing(_));
        if let Some(q) = str_arg(a, "document") {
            let d = all()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all().find(|d| stem_of(&d.name).eq_ignore_ascii_case(q) && is_drawing(d)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if is_drawing(d) {
                Ok(d.id)
            } else {
                Err(format!("{} is not a drawing", d.name))
            };
        }
        if let Some(d) = self.active.and_then(|id| find_doc(&self.ws, id)).filter(|d| is_drawing(d)) {
            return Ok(d.id);
        }
        all()
            .find(|d| is_drawing(d))
            .map(|d| d.id)
            .ok_or_else(|| "There is no drawing in the workspace yet; create one with create_drawing".to_string())
    }

    /// Board document id from `board` (a name or id of a PCB); 0 (the project's first board) when absent.
    fn mcp_board_id(&self, pi: usize, a: &Value) -> Result<u64, String> {
        let Some(q) = str_arg(a, "board") else { return Ok(0) };
        let d = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q || stem_of(&d.name).eq_ignore_ascii_case(q))
            .ok_or_else(|| format!("No document called '{q}' in the project"))?;
        if matches!(d.kind, DocKind::Pcb(_)) {
            Ok(d.id)
        } else {
            Err(format!("{} is not a PCB", d.name))
        }
    }

    /// Applies `f` to a copy of the drawing; on success the copy replaces it and the change is one
    /// undo step. On error nothing changes.
    fn mcp_drawing_edit<R>(&mut self, id: u64, f: impl FnOnce(&mut Drawing) -> Result<R, String>) -> Result<R, String> {
        let before: Drawing = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Drawing(d)) => (**d).clone(),
            _ => return Err("Not a drawing".into()),
        };
        let mut next = before.clone();
        let out = f(&mut next)?;
        if let Some(Document { kind: DocKind::Drawing(d), .. }) = find_doc_mut(&mut self.ws, id) {
            **d = next;
        }
        self.drawing_record(id, before);
        self.state(id).modified = true;
        Ok(out)
    }

    fn mcp_create_drawing(&mut self, a: &Value) -> Result<Value, String> {
        let pi = self.mcp_find_project(a)?;
        let board = self.mcp_board_id(pi, a)?;
        let template = str_arg(a, "template").unwrap_or("default");
        let drawing = match template {
            "default" => dr::default_drawing(&self.ws.projects[pi], board),
            "empty" => dr::empty_drawing(),
            other => return Err(format!("Unknown template '{other}' (default, empty)")),
        };
        let name = match str_arg(a, "name") {
            Some(n) => n.to_string(),
            None => self.unique_name("Drawing", "DrawDoc"),
        };
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        self.ws.projects[pi].docs.push(Document {
            id,
            name: name.clone(),
            kind: DocKind::Drawing(Box::new(drawing)),
        });
        self.state(id).modified = true;
        self.open_doc(id);
        let d = self.ws.projects[pi].docs.last().map(|d| match &d.kind {
            DocKind::Drawing(d) => (d.sheets.len(), d.sheets.iter().map(|s| s.1.len()).sum::<usize>()),
            _ => (0, 0),
        });
        let (sheets, views) = d.unwrap_or((0, 0));
        Ok(json!({"created": name, "id": id, "project": self.ws.projects[pi].name, "template": template, "sheets": sheets, "views": views}))
    }

    fn mcp_add_drawing_view(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let pi = self.drawing_project_index_pub(id).ok_or("The drawing is not in the workspace")?;
        let kind = kind_arg(a)?;
        let board = if is_board_kind(&kind) { self.mcp_board_id(pi, a)? } else { 0 };
        // Scale: the one given, else a fit of the board, else 1.
        let fit = self.ws.projects[pi]
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(p) if board == 0 || d.id == board => Some(dr::fit_scale(p, 150.0, 75.0) as f32),
                _ => None,
            })
            .unwrap_or(1.0);
        let scale = num_arg(a, "scale")
            .map(|s| s as f32)
            .filter(|s| *s > 0.0)
            .unwrap_or(if is_board_kind(&kind) { fit } else { 1.0 });
        let sheet = a.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let title = str_arg(a, "title").unwrap_or("").to_string();
        let (x, y) = (num_arg(a, "x"), num_arg(a, "y"));
        self.mcp_drawing_edit(id, |d| {
            let (sheet_w, sheet_h) = {
                let s = d
                    .sheets
                    .get(sheet)
                    .ok_or_else(|| format!("No sheet {sheet} (the drawing has {})", d.sheets.len()))?;
                (s.0.width.mm64(), s.0.height.mm64())
            };
            let at = [Nm::from_mm(x.unwrap_or(sheet_w / 2.0)), Nm::from_mm(y.unwrap_or(sheet_h / 2.0))];
            let s = &mut d.sheets[sheet];
            if let Some(src) = kind.source_view() {
                if !s.1.get(src).is_some_and(|v| is_assembly_like(&v.kind)) {
                    return Err(format!("View {src} is not an assembly or fabrication view of sheet {sheet}"));
                }
            }
            s.1.push(DrawView { kind, board, at, scale, title });
            let index = s.1.len() - 1;
            Ok(json!({"index": index, "sheet": sheet, "title": dr::view_title(&s.1[index]), "scale": scale}))
        })
    }

    fn mcp_add_drawing_annotation(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let sheet = a.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let kind = str_arg(a, "kind")
            .ok_or("'kind' is required: text, line, dimension or callout")?
            .to_ascii_lowercase();
        let view = a.get("view").and_then(|v| v.as_u64()).map(|v| v as usize);
        let p1 = || -> Result<Pt, String> { Ok([Nm::from_mm(req_mm(a, "x")?), Nm::from_mm(req_mm(a, "y")?)]) };
        let p2 = || -> Result<Pt, String> { Ok([Nm::from_mm(req_mm(a, "x2")?), Nm::from_mm(req_mm(a, "y2")?)]) };
        let ann = match kind.as_str() {
            "text" => DrawAnnotation::Text {
                at: p1()?,
                text: str_arg(a, "text").ok_or("'text' is required")?.to_string(),
                height: Nm::from_mm(num_arg(a, "height").unwrap_or(3.0)),
            },
            "line" => DrawAnnotation::Line {
                a: p1()?,
                b: p2()?,
                width: Nm::from_mm(num_arg(a, "width").unwrap_or(0.3)),
            },
            "dimension" => DrawAnnotation::Dimension {
                view: view.ok_or("'view' (index of a board view on the sheet) is required")?,
                a: p1()?,
                b: p2()?,
                offset: Nm::from_mm(num_arg(a, "offset").unwrap_or(8.0)),
            },
            "callout" => DrawAnnotation::Callout {
                view: view.ok_or("'view' (index of a board view on the sheet) is required")?,
                at: p1()?,
                text: str_arg(a, "text").unwrap_or("").to_string(),
            },
            other => return Err(format!("Unknown annotation kind '{other}' (text, line, dimension, callout)")),
        };
        let count = self.mcp_drawing_edit(id, |d| {
            let count = d.sheets.len();
            let s = d.sheets.get_mut(sheet).ok_or_else(|| format!("No sheet {sheet} (the drawing has {count})"))?;
            if let DrawAnnotation::Dimension { view, .. } | DrawAnnotation::Callout { view, .. } = &ann {
                let n = s.1.len();
                if *view >= n {
                    return Err(format!("No view {view} on sheet {sheet} (it has {n})"));
                }
                if !is_board_kind(&s.1[*view].kind) {
                    return Err(format!("View {view} is not a board view (assembly, fabrication, isometric or section)"));
                }
            }
            s.2.push(ann);
            Ok(s.2.len() - 1)
        })?;
        Ok(json!({"kind": kind, "sheet": sheet, "index": count}))
    }

    /// As `mcp_drawing_edit`, with the workspace and the drawing's project for the closure (views that
    /// depend on other documents: balloons, templates).
    fn mcp_drawing_edit_in<R>(&mut self, id: u64, f: impl FnOnce(&Workspace, &Project, &mut Drawing) -> Result<R, String>) -> Result<R, String> {
        let pi = self.drawing_project_index_pub(id).ok_or("The drawing is not in the workspace")?;
        let before: Drawing = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Drawing(d)) => (**d).clone(),
            _ => return Err("Not a drawing".into()),
        };
        let mut next = before.clone();
        let out = f(&self.ws, &self.ws.projects[pi], &mut next)?;
        if let Some(Document { kind: DocKind::Drawing(d), .. }) = find_doc_mut(&mut self.ws, id) {
            **d = next;
        }
        self.drawing_record(id, before);
        self.state(id).modified = true;
        Ok(out)
    }

    fn mcp_move_drawing_annotation(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let sheet = sheet_arg(a);
        let index = a.get("index").and_then(|v| v.as_u64()).ok_or("'index' (annotation index) is required")? as usize;
        let d = [num_arg(a, "dx").unwrap_or(0.0), num_arg(a, "dy").unwrap_or(0.0)];
        self.mcp_drawing_edit_in(id, |ws, project, doc| {
            let s = doc.sheets.get_mut(sheet).ok_or_else(|| format!("No sheet {sheet}"))?;
            let n = s.2.len();
            let (views, anns) = (&s.1, &mut s.2);
            let ann = anns
                .get_mut(index)
                .ok_or_else(|| format!("No annotation {index} on sheet {sheet} (it has {n})"))?;
            dr::move_annotation(ws, project, views, ann, d);
            Ok(json!({"moved": index, "sheet": sheet, "dx": d[0], "dy": d[1]}))
        })
    }

    fn mcp_delete_drawing_annotation(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let sheet = sheet_arg(a);
        let index = a.get("index").and_then(|v| v.as_u64()).ok_or("'index' (annotation index) is required")? as usize;
        self.mcp_drawing_edit(id, |doc| {
            let s = doc.sheets.get_mut(sheet).ok_or_else(|| format!("No sheet {sheet}"))?;
            if index >= s.2.len() {
                return Err(format!("No annotation {index} on sheet {sheet} (it has {})", s.2.len()));
            }
            s.2.remove(index);
            Ok(json!({"deleted": index, "sheet": sheet, "annotations_left": s.2.len()}))
        })
    }

    fn mcp_apply_drawing_template(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let pi = self.drawing_project_index_pub(id).ok_or("The drawing is not in the workspace")?;
        let name = str_arg(a, "template").ok_or("'template' is required")?.to_string();
        let board = self.mcp_board_id(pi, a)?;
        let items = store::items(&self.lib.dir, StoreKind::Drawings);
        let item = items
            .into_iter()
            .find(|i| i.name == name)
            .ok_or_else(|| format!("No drawing template '{name}' (see library_items with kind drawings)"))?;
        let template: Drawing = serde_json::from_value(item.data).map_err(|e| format!("Template '{name}' is not a drawing: {e}"))?;
        self.mcp_drawing_edit_in(id, |_ws, project, doc| {
            dr::apply_template(project, doc, &template, board);
            Ok(json!({"template": name, "sheets": doc.sheets.len(), "views": doc.sheets.iter().map(|s| s.1.len()).sum::<usize>()}))
        })
    }

    fn mcp_add_bom_balloons(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_drawing_id(a)?;
        let sheet = sheet_arg(a);
        let view_given = a.get("view").and_then(|v| v.as_u64()).map(|v| v as usize);
        let variant = str_arg(a, "variant").unwrap_or("").to_string();
        let title = str_arg(a, "title").unwrap_or("").to_string();
        self.mcp_drawing_edit_in(id, |ws, project, doc| {
            let s = doc.sheets.get_mut(sheet).ok_or_else(|| format!("No sheet {sheet}"))?;
            let source = match view_given {
                Some(v) => {
                    if !s.1.get(v).is_some_and(|x| is_assembly_like(&x.kind)) {
                        return Err(format!("View {v} is not an assembly or fabrication view of sheet {sheet}"));
                    }
                    v
                }
                None => {
                    s.1.iter()
                        .position(|x| is_assembly_like(&x.kind))
                        .ok_or("The sheet has no assembly or fabrication view")?
                }
            };
            let at = s.1[source].at;
            let kind = DrawViewKind::BomBalloons {
                view: source,
                variant: variant.clone(),
            };
            s.1.push(DrawView {
                kind,
                board: 0,
                at,
                scale: 1.0,
                title,
            });
            let index = s.1.len() - 1;
            let numbers: Vec<usize> = dr::bom_balloons(ws, project, &s.1, source, &variant).iter().map(|b| b.no).collect();
            Ok(json!({"index": index, "sheet": sheet, "source": source, "balloons": numbers.len(), "numbers": numbers}))
        })
    }

    fn mcp_export_drawing(&mut self, a: &Value) -> Result<Value, String> {
        let path = PathBuf::from(str_arg(a, "path").ok_or("'path' is required: the file to write")?);
        let id = self.mcp_drawing_id(a)?;
        let pi = self.drawing_project_index_pub(id).ok_or("The drawing is not in the workspace")?;
        let doc = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Drawing(d) = &doc.kind else { return Err("Not a drawing".into()) };
        let project = &self.ws.projects[pi];
        let format = str_arg(a, "format").unwrap_or("pdf").to_ascii_lowercase();
        let bytes: Vec<u8> = match format.as_str() {
            "pdf" => dr::print_pdf(&self.ws, project, d),
            "svg" => {
                let sheet = a.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                if sheet >= d.sheets.len() {
                    return Err(format!("No sheet {sheet} (the drawing has {})", d.sheets.len()));
                }
                dr::print_svg(&self.ws, project, d, sheet).into_bytes()
            }
            other => return Err(format!("Unknown format '{other}' (pdf, svg)")),
        };
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        std::fs::write(&path, &bytes).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        Ok(json!({"path": path.display().to_string(), "format": format, "bytes": bytes.len(), "sheets": d.sheets.len()}))
    }

    /// Index of the project holding document `id`.
    fn drawing_project_index_pub(&self, id: u64) -> Option<usize> {
        self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_with_drawing() -> (WorkbenchApp, Value) {
        let mut app = WorkbenchApp::new_headless_demo();
        let v = app.mcp_call("create_drawing", &json!({"project": "DemoBoard.PrjPcb"})).unwrap();
        (app, v)
    }

    #[test]
    fn the_tools_are_declared() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(
            names,
            [
                "create_drawing",
                "add_drawing_view",
                "add_drawing_annotation",
                "move_drawing_annotation",
                "delete_drawing_annotation",
                "apply_drawing_template",
                "add_bom_balloons",
                "export_drawing"
            ]
        );
    }

    #[test]
    fn annotation_moves_and_deletes_are_undo_steps() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        app.mcp_call(
            "add_drawing_annotation",
            &json!({"document": id.to_string(), "kind": "text", "x": 10, "y": 10, "text": "Rev A"}),
        )
        .unwrap();
        let undo_before = app.state(id).drawing.undo.len();
        app.mcp_call("move_drawing_annotation", &json!({"document": id.to_string(), "index": 0, "dx": 5, "dy": 2}))
            .unwrap();
        let DocKind::Drawing(d) = &find_doc(&app.ws, id).unwrap().kind else {
            panic!("drawing")
        };
        let DrawAnnotation::Text { at, .. } = &d.sheets[0].2[0] else { panic!("text") };
        assert_eq!((at[0].mm64(), at[1].mm64()), (15.0, 12.0));
        assert_eq!(app.state(id).drawing.undo.len(), undo_before + 1);
        app.mcp_call("delete_drawing_annotation", &json!({"document": id.to_string(), "index": 0}))
            .unwrap();
        let DocKind::Drawing(d) = &find_doc(&app.ws, id).unwrap().kind else {
            panic!("drawing")
        };
        assert!(d.sheets[0].2.is_empty());
        assert!(app
            .mcp_call("move_drawing_annotation", &json!({"document": id.to_string(), "index": 0, "dx": 1}))
            .is_err());
    }

    #[test]
    fn template_applies_to_the_chosen_board() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        let board = app.ws.projects[1]
            .docs
            .iter()
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| d.id)
            .unwrap();
        let r = app
            .mcp_call(
                "apply_drawing_template",
                &json!({"document": id.to_string(), "template": "Assembly+Fab A2", "board": board.to_string()}),
            )
            .unwrap();
        assert_eq!(r["views"], 6);
        let DocKind::Drawing(d) = &find_doc(&app.ws, id).unwrap().kind else {
            panic!("drawing")
        };
        assert_eq!(d.sheets[0].0.paper, "A2");
        assert!(d.sheets[0]
            .1
            .iter()
            .filter(|v| matches!(v.kind, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication))
            .all(|v| v.board == board && v.scale > 0.0));
        assert!(app
            .mcp_call("apply_drawing_template", &json!({"document": id.to_string(), "template": "Nope"}))
            .is_err());
    }

    #[test]
    fn bom_balloons_are_added_on_the_assembly_view() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        let r = app.mcp_call("add_bom_balloons", &json!({"document": id.to_string()})).unwrap();
        assert_eq!(r["source"], 0);
        assert!(r["balloons"].as_u64().unwrap() > 0, "the demo board has placed parts");
        let mut numbers: Vec<u64> = r["numbers"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect();
        let n = numbers.len();
        numbers.sort();
        numbers.dedup();
        assert_eq!(numbers.len(), n, "each BOM row gets one balloon");
        assert!(app.mcp_call("add_bom_balloons", &json!({"document": id.to_string(), "view": 2})).is_err());
    }

    #[test]
    fn create_drawing_makes_the_default_views() {
        let (app, v) = app_with_drawing();
        assert_eq!(v["views"], 5);
        assert_eq!(v["sheets"], 1);
        let id = v["id"].as_u64().unwrap();
        let doc = find_doc(&app.ws, id).unwrap();
        assert!(matches!(doc.kind, DocKind::Drawing(_)));
    }

    #[test]
    fn add_view_and_annotation_then_undo_step_is_recorded() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        let undo_before = app.state(id).drawing.undo.len();
        app.mcp_call(
            "add_drawing_view",
            &json!({"document": id.to_string(), "kind": "assembly_bottom", "x": 100, "y": 100}),
        )
        .unwrap();
        app.mcp_call(
            "add_drawing_annotation",
            &json!({"document": id.to_string(), "kind": "text", "x": 10, "y": 10, "text": "Rev A"}),
        )
        .unwrap();
        assert_eq!(app.state(id).drawing.undo.len(), undo_before + 2);
        let DocKind::Drawing(d) = &find_doc(&app.ws, id).unwrap().kind else {
            panic!("drawing")
        };
        assert!(matches!(d.sheets[0].1.last().unwrap().kind, DrawViewKind::Assembly { bottom: true }));
        assert_eq!(d.sheets[0].2.len(), 1);
    }

    #[test]
    fn a_dimension_needs_a_board_view_and_a_bad_view_changes_nothing() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        let err = app.mcp_call(
            "add_drawing_annotation",
            &json!({"document": id.to_string(), "kind": "dimension", "view": 3, "x": 0, "y": 0, "x2": 10, "y2": 0}),
        );
        assert!(err.is_err(), "view 3 is the layer stack table");
        let DocKind::Drawing(d) = &find_doc(&app.ws, id).unwrap().kind else {
            panic!("drawing")
        };
        assert!(d.sheets[0].2.is_empty());
    }

    #[test]
    fn export_writes_a_pdf_and_an_svg() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        let dir = std::env::temp_dir().join(format!("pcbcraft-drawing-test-{}", std::process::id()));
        let pdf_path = dir.join("d.pdf");
        app.mcp_call("export_drawing", &json!({"document": id.to_string(), "path": pdf_path.display().to_string()}))
            .unwrap();
        let bytes = std::fs::read(&pdf_path).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        let svg_path = dir.join("d.svg");
        app.mcp_call(
            "export_drawing",
            &json!({"document": id.to_string(), "path": svg_path.display().to_string(), "format": "svg"}),
        )
        .unwrap();
        assert!(std::fs::read_to_string(&svg_path).unwrap().contains("<svg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_kind_is_refused() {
        let (mut app, v) = app_with_drawing();
        let id = v["id"].as_u64().unwrap();
        assert!(app.mcp_call("add_drawing_view", &json!({"document": id.to_string(), "kind": "pie"})).is_err());
    }
}
