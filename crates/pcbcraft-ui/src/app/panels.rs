//! Window chrome and panels: title bar, the project tree, messages, components, BOM view and document tabs.

use super::drc_tab::MsgTab;
use super::menus::variant_menu;
use super::*;
use crate::model::Sheet;
use crate::project::{lookup, projlib_ops};
use crate::ui_kit::table;
use std::path::{Path, PathBuf};

/// The folders of a project's documents in the Projects tree.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DocGroup {
    /// Schematics (in hierarchy order), boards, assemblies and scripts.
    Source,
    /// The Project Library node (its views are the project's copies, see `project_library_node`) and the Bill of
    /// Materials documents.
    Libs,
    /// Title block (sheet template), stack-up, rules and output jobs (the output jobs come last).
    Templates,
    /// The "Options" row (opens the Project Options window of the project), then the Variants document.
    Settings,
}

impl DocGroup {
    pub(super) fn holds(self, kind: &DocKind) -> bool {
        match self {
            DocGroup::Source => matches!(kind, DocKind::Sheet(_) | DocKind::Pcb(_) | DocKind::Assembly(_) | DocKind::Script(_)),
            // The project library document is the node's storage: the node is drawn from it, not as a row.
            DocGroup::Libs => matches!(kind, DocKind::Bom),
            DocGroup::Templates => matches!(kind, DocKind::SheetTemplate(_) | DocKind::Stackup(_) | DocKind::Rules(_) | DocKind::OutJob(_)),
            DocGroup::Settings => matches!(kind, DocKind::Variants),
        }
    }
}

/// The folders of the project tree, in order. Drawings belong to no folder: they are edited from
/// the output job that prints them (its Draftsman Drawing row).
pub(super) const GROUPS: [DocGroup; 4] = [DocGroup::Source, DocGroup::Libs, DocGroup::Templates, DocGroup::Settings];

/// Folder key in `expanded` ("p{pi}/{key}").
pub(super) fn group_key(g: DocGroup) -> &'static str {
    match g {
        DocGroup::Source => "src",
        DocGroup::Libs => "lib",
        DocGroup::Templates => "set",
        DocGroup::Settings => "opt",
    }
}

/// The action of the "Options" row of a project: the Project Options window of project `pi`.
pub(super) fn options_action(pi: usize) -> Action {
    Action::ProjectOptions(Some(pi))
}

/// Every key of `expanded` that opens something in the Projects tree: the project, its folders, the
/// Generated folder and its groups. (The sheet keys "c{id}" mean "folded" and are not listed.)
/// "Expand all" uses this list; the tree draws exactly these rows.
pub(super) fn tree_keys(ws: &Workspace) -> Vec<String> {
    let mut keys = vec![];
    for pi in (0..ws.projects.len()).filter(|&pi| !is_library_items(&ws.projects[pi])) {
        keys.push(format!("p{pi}"));
        for g in GROUPS {
            keys.push(format!("p{pi}/{}", group_key(g)));
        }
        keys.push(project_lib_key(pi));
        keys.push(format!("p{pi}/gen"));
        for cat in SECTION_FOLDERS {
            keys.push(format!("p{pi}/gen/{cat}"));
        }
    }
    keys
}

/// The tree key of a project's Project Library node.
pub(super) fn project_lib_key(pi: usize) -> String {
    format!("p{pi}/lib/plib")
}

/// The Bill of Materials rows of a project's Libs folder: (number of Bom documents, whether a
/// placeholder row "BOM.BomDoc" is shown). The placeholder only appears when there is no document.
pub(super) fn libs_bom_nodes(project: &Project) -> (usize, bool) {
    let n = project.docs.iter().filter(|d| matches!(d.kind, DocKind::Bom)).count();
    (n, n == 0)
}

/// The folder title shown in the tree. The titles are the subfolder names of a project on disk
/// (`project::files::doc_subfolder`).
pub(super) fn group_title(g: DocGroup) -> &'static str {
    use crate::project::files::{LIBS_FOLDER, SETTINGS_FOLDER, SOURCE_FOLDER, TEMPLATES_FOLDER};
    match g {
        DocGroup::Source => SOURCE_FOLDER,
        DocGroup::Libs => LIBS_FOLDER,
        DocGroup::Templates => TEMPLATES_FOLDER,
        DocGroup::Settings => SETTINGS_FOLDER,
    }
}

/// The rows of a folder: (index into `project.docs`, depth). Sheets come first, in hierarchy order
/// (`sheet_order`), then the other documents of the folder in document order (depth 0).
pub(super) fn group_rows(project: &Project, group: DocGroup) -> Vec<(usize, usize)> {
    let mut rows = vec![];
    if group == DocGroup::Source {
        rows.extend(sheet_order(project));
    }
    for (i, d) in project.docs.iter().enumerate() {
        if group.holds(&d.kind) && !matches!(d.kind, DocKind::Sheet(_)) {
            rows.push((i, 0));
        }
    }
    if group == DocGroup::Templates {
        // Output jobs are listed after the settings documents.
        rows.sort_by_key(|&(i, _)| matches!(project.docs[i].kind, DocKind::OutJob(_)));
    }
    rows
}

/// Moves the document `id` just before (or after, when `after`) the document `target` in `docs`.
/// False when either is missing or they are the same document.
pub(super) fn move_doc(docs: &mut Vec<Document>, id: u64, target: u64, after: bool) -> bool {
    if id == target {
        return false;
    }
    let Some(from) = docs.iter().position(|d| d.id == id) else { return false };
    if !docs.iter().any(|d| d.id == target) {
        return false;
    }
    let doc = docs.remove(from);
    let at = docs.iter().position(|d| d.id == target).unwrap_or(docs.len());
    docs.insert(if after { at + 1 } else { at }, doc);
    true
}

/// Source documents that can trade places by dragging: root sheets with root sheets, other documents
/// with other documents (child sheets follow their parent's sheet symbols).
fn same_drag_class(a: &Document, b: &Document) -> bool {
    matches!(a.kind, DocKind::Sheet(_)) == matches!(b.kind, DocKind::Sheet(_))
}

/// The sheets of a project in hierarchy order: (index into `project.docs`, depth). Root sheets (no
/// sheet symbol names them as its child) come first in document order, each followed by its children
/// one level deeper. A sheet placed under two parents is listed under both. A child that is one of its
/// own ancestors is not expanded again, and sheets that only a cycle would hide are added at depth 0.
pub(super) fn sheet_order(project: &Project) -> Vec<(usize, usize)> {
    let sheets: Vec<(usize, &Sheet)> = project
        .docs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match &d.kind {
            DocKind::Sheet(s) => Some((i, &**s)),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    let mut referenced = vec![];
    for (i, s) in &sheets {
        for ss in &s.sheet_symbols {
            if let Some(c) = sheet_named(project, &sheets, &ss.child).filter(|&c| c != *i) {
                referenced.push(c);
            }
        }
    }
    for (i, _) in &sheets {
        if !referenced.contains(i) {
            walk_sheet(project, &sheets, *i, 0, &mut vec![], &mut out);
        }
    }
    for (i, _) in &sheets {
        if !out.iter().any(|(o, _)| o == i) {
            walk_sheet(project, &sheets, *i, 0, &mut vec![], &mut out);
        }
    }
    out
}

/// Index (into `project.docs`) of the sheet called `name` (case-insensitive; the first one).
fn sheet_named(project: &Project, sheets: &[(usize, &Sheet)], name: &str) -> Option<usize> {
    sheets.iter().map(|(i, _)| *i).find(|&i| project.docs[i].name.eq_ignore_ascii_case(name))
}

fn walk_sheet(project: &Project, sheets: &[(usize, &Sheet)], at: usize, depth: usize, path: &mut Vec<usize>, out: &mut Vec<(usize, usize)>) {
    out.push((at, depth));
    path.push(at);
    if let Some((_, s)) = sheets.iter().find(|(i, _)| *i == at) {
        for ss in &s.sheet_symbols {
            if let Some(child) = sheet_named(project, sheets, &ss.child) {
                if !path.contains(&child) {
                    walk_sheet(project, sheets, child, depth + 1, path, out);
                }
            }
        }
    }
    path.pop();
}

/// The kind of a document as a word (MCP `project_tree`).
pub(super) fn kind_name(kind: &DocKind) -> &'static str {
    match kind {
        DocKind::Sheet(_) => "Sheet",
        DocKind::Pcb(_) => "Pcb",
        DocKind::Bom => "Bom",
        DocKind::Script(_) => "Script",
        DocKind::Stackup(_) => "Stackup",
        DocKind::Rules(_) => "Rules",
        DocKind::Library(_) => "Library",
        DocKind::Variants => "Variants",
        DocKind::OutJob(_) => "OutJob",
        DocKind::Drawing(_) => "Drawing",
        DocKind::Assembly(_) => "Assembly",
        DocKind::SheetTemplate(_) => "Title Block",
        DocKind::LibDoc(_) => "Library view",
    }
}

/// The section folders of a project's output folder (the outputs of an output job go into them).
/// Message counts per class: (errors, warnings, infos).
pub(super) fn class_counts(classes: &[MsgClass]) -> (usize, usize, usize) {
    let n = |c: MsgClass| classes.iter().filter(|&&k| k == c).count();
    (n(MsgClass::Error), n(MsgClass::Warning), n(MsgClass::Info))
}

/// The Errors / Warnings / Infos chips of the Messages and DRC tabs, with the counts `(errors, warnings, infos)`: a
/// click toggles that class in `f`.
pub(super) fn class_chips(ui: &mut egui::Ui, f: &mut MsgFilter, (n_err, n_warn, n_info): (usize, usize, usize)) {
    ui.horizontal_wrapped(|ui| {
        if crate::ui_kit::chip(ui, &format!("Errors ({n_err})"), f.errors).clicked() {
            f.errors = !f.errors;
        }
        if crate::ui_kit::chip(ui, &format!("Warnings ({n_warn})"), f.warnings).clicked() {
            f.warnings = !f.warnings;
        }
        if crate::ui_kit::chip(ui, &format!("Infos ({n_info})"), f.infos).clicked() {
            f.infos = !f.infos;
        }
    });
}

/// The indices of the messages the Messages panel lists: those whose class the filter allows, in order.
fn message_rows(classes: &[MsgClass], filter: MsgFilter) -> Vec<usize> {
    classes.iter().enumerate().filter(|(_, c)| filter.allows(**c)).map(|(i, _)| i).collect()
}

/// The sort key of column `col` of the Messages table for message `m` (`no` = its place in the list): the
/// class by severity (errors first), the texts in natural order.
fn message_key(m: &Message, no: usize, col: &str) -> table::SortVal {
    use table::SortVal;
    match col {
        "class" => SortVal::Num(match m.class {
            MsgClass::Error => 0.0,
            MsgClass::Warning => 1.0,
            MsgClass::Info => 2.0,
        }),
        "document" => SortVal::Text(m.doc.clone()),
        "source" => SortVal::Text(m.source.clone()),
        "message" => SortVal::Text(m.text.clone()),
        _ => SortVal::Num(no as f64),
    }
}

/// Orders the message rows `rows` (indices into `msgs`) by the Messages table's sort (column id, descending).
fn sort_message_rows(rows: &mut [usize], msgs: &[Message], sort: Option<&(String, bool)>) {
    if let Some((col, desc)) = sort {
        table::sort_rows(rows, *desc, |r| message_key(&msgs[r], r, col));
    }
}

pub(super) const SECTION_FOLDERS: [&str; 5] = ["Fabrication", "Assembly", "Documentation", "3D", "Netlist"];

/// The Generated group of an output file, by its extension and name.
pub(super) fn gen_category(path: &Path) -> &'static str {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "gbr" | "ger" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gm1" | "gko" => "Gerber",
        "drl" | "xln" | "exc" | "drd" => "Drill",
        "pdf" => "PDF",
        "svg" => "SVG",
        "step" | "stp" => "STEP",
        "stl" | "obj" | "wrl" | "wrz" => "3D model",
        _ if name.contains("bom") => "BOM",
        _ if name.contains("pnp") || name.contains("pick") || name.contains("centroid") => "PnP",
        _ => "Other",
    }
}

/// Files of the output folder, sorted by name (hidden files left out).
pub(super) fn generated_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Files of `folder` and of its subfolders, sorted (hidden files and folders left out).
pub(super) fn generated_files_deep(folder: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// The section folder (first folder below `folder`) a generated file is in, if any.
pub(super) fn section_of(folder: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(folder).ok()?;
    let mut parts = rel.components();
    let first = parts.next()?;
    parts.next()?;
    Some(first.as_os_str().to_string_lossy().into_owned())
}

/// How long the Generated listing is reused before the folder is read again.
const GEN_CACHE_SECS: u64 = 3;

#[derive(Clone, Default)]
struct GenListing {
    at: Option<std::time::Instant>,
    folder: PathBuf,
    files: Vec<PathBuf>,
}

/// The files of `folder` (all subfolders) for the Generated folder; read at most every few seconds.
/// Each project has its own cache entry.
fn generated_listing(ctx: &egui::Context, folder: &Path) -> Vec<PathBuf> {
    ctx.data_mut(|d| {
        let c = d.get_temp_mut_or_default::<GenListing>(egui::Id::new(("generated_listing", folder)));
        if c.at.is_none_or(|t| t.elapsed().as_secs() >= GEN_CACHE_SECS) || c.folder != folder {
            c.files = generated_files_deep(folder);
            c.folder = folder.to_path_buf();
            c.at = Some(std::time::Instant::now());
        }
        c.files.clone()
    })
}

/// Opens a file with the system's program for it (`open`, `explorer` or `xdg-open`).
pub(super) fn open_with_system(path: &Path) -> std::io::Result<()> {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(path).spawn().map(|_| ())
}

/// A grey note under a folder ("(empty)"), indented to the document rows.
fn empty_row(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(60.0);
        ui.weak(text);
    });
    ui.add_space(2.0);
}

/// A change the Projects tree asks for; applied once the tree is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum TreeOp {
    /// Make variant `.1` the current one of project `.0`.
    SetVariant(usize, usize),
    SetVersion(usize, ProjectVersion),
    /// Start editing a variant name: None = a new variant, Some(i) = rename variant i.
    Edit(usize, Option<usize>),
    CancelEdit,
    AddVariant(usize, String),
    RenameVariant(usize, usize, String),
    Remove(usize, usize),
}

/// The variant name being typed in the tree (egui temporary state).
#[derive(Clone, Debug, Default)]
pub(super) struct VariantEdit {
    pub pi: usize,
    pub rename: Option<usize>,
    pub text: String,
    pub error: String,
    pub focus: bool,
}

fn variant_edit(ctx: &egui::Context) -> Option<VariantEdit> {
    ctx.data(|d| d.get_temp::<VariantEdit>(egui::Id::new("variant_edit")))
}

fn set_variant_edit(ctx: &egui::Context, e: Option<VariantEdit>) {
    ctx.data_mut(|d| match e {
        Some(e) => d.insert_temp(egui::Id::new("variant_edit"), e),
        None => d.remove::<VariantEdit>(egui::Id::new("variant_edit")),
    });
}

impl WorkbenchApp {
    /// "Expand all": every folder open and no sheet folded.
    pub(super) fn expand_all_tree(&mut self) {
        self.expanded.clear();
        self.expanded.extend(tree_keys(&self.ws));
    }

    /// "Collapse all": everything closed.
    pub(super) fn collapse_all_tree(&mut self) {
        self.expanded.clear();
    }

    /// The document rows of one folder. Sheets with children have an arrow; "c{id}" in `expanded`
    /// means the sheet is folded. A click on the row opens the document (a double-click too); a click
    /// on the arrow only folds or unfolds it (the key goes to `arrows`).
    fn tree_docs(&self, ui: &mut egui::Ui, pi: usize, group: DocGroup, sel: Option<&str>, acts: &mut Vec<Action>, arrows: &mut Vec<String>) {
        let proj = &self.ws.projects[pi];
        let rows = group_rows(proj, group);
        let mut hidden_below: Option<usize> = None;
        // Drag to reorder (Source Documents, top-level rows): the dragged document id lives in temp data.
        let drag_id = egui::Id::new(("tree_doc_drag", proj.name.as_str()));
        let dragging: Option<u64> = ui.ctx().data(|dt| dt.get_temp(drag_id));
        let mut targets: Vec<(u64, Rect)> = vec![];
        let mut dropped = false;
        for (k, &(i, depth)) in rows.iter().enumerate() {
            if let Some(h) = hidden_below {
                if depth > h {
                    continue;
                }
                hidden_below = None;
            }
            let d = &proj.docs[i];
            let key = format!("d{}", d.id);
            let has_kids = rows.get(k + 1).is_some_and(|next| next.1 > depth);
            let ck = format!("c{}", d.id);
            let folded = has_kids && self.expanded.contains(&ck);
            if folded {
                hidden_below = Some(depth);
            }
            let modified = self.states.get(&d.id).is_some_and(|s| s.modified);
            let mut label = format!("{}{}", doc_label(proj, d), if modified { " *" } else { "" });
            if group == DocGroup::Templates && proj.sheet_template == Some(d.id) {
                label.push_str(" (current)");
            }
            let level = 2 + depth;
            let (r, _) = ui_kit::tree_row(
                ui,
                level,
                has_kids.then_some(!folded),
                Some(doc_icon(&d.kind)),
                &label,
                false,
                sel == Some(key.as_str()),
            );
            if group == DocGroup::Source && depth == 0 {
                let r = ui.interact(r.rect, r.id, Sense::click_and_drag());
                if r.drag_started() {
                    ui.ctx().data_mut(|dt| dt.insert_temp(drag_id, d.id));
                }
                if r.drag_stopped() {
                    dropped = true;
                }
                if dragging
                    .and_then(|g| proj.docs.iter().find(|x| x.id == g))
                    .is_some_and(|g| same_drag_class(g, d))
                {
                    targets.push((d.id, r.rect));
                }
            }
            if has_kids && r.clicked() {
                let arrow = Rect::from_center_size(pos2(r.rect.min.x + 4.0 + level as f32 * 14.0 + 5.0, r.rect.center().y), vec2(14.0, 20.0));
                if r.interact_pointer_pos().is_some_and(|p| arrow.contains(p)) {
                    arrows.push(ck);
                    continue;
                }
            }
            let open_marker = self.prefs.show_open_markers && self.tabs.contains(&d.id);
            if open_marker {
                let c = r.rect.right_center() - vec2(14.0, 0.0);
                let pr = Rect::from_center_size(c, vec2(9.0, 11.0));
                ui.painter()
                    .rect_stroke(pr, 0.0, Stroke::new(1.0_f32, Color32::from_rgb(0xd0, 0xd0, 0xd0)), StrokeKind::Inside);
            }
            // a document with notes: a small note on the right of its row (left of the open marker)
            if let Some(text) = super::notes_pane::marker_text(super::notes_pane::note_count(d)) {
                let c = r.rect.right_center() - vec2(if open_marker { 30.0 } else { 14.0 }, 0.0);
                super::notes_pane::paint_note_mark(ui.painter(), c);
                ui.interact(Rect::from_center_size(c, vec2(11.0, 13.0)), ui.id().with(("note_marker", d.id)), Sense::hover())
                    .on_hover_text(text);
            }
            if r.clicked() {
                acts.push(Action::OpenDoc(d.id));
            }
            r.context_menu(|ui| {
                ui.set_min_width(220.0);
                if ui_kit::menu_row(ui, Some(Icon::Open), None, "Open", "", true) {
                    acts.push(Action::OpenDoc(d.id));
                }
                if ui_kit::menu_row(ui, None, None, "Close", "", self.tabs.contains(&d.id)) {
                    acts.push(Action::CloseTab(d.id));
                }
                ui.separator();
                if ui_kit::menu_row(ui, None, None, "Rename...", "", true) {
                    acts.push(Action::Rename(RenameTarget::Doc(d.id)));
                }
                if let Some(p) = super::menus::explore_row(ui, self.doc_disk_file(pi, d.id), "Save the project first") {
                    acts.push(Action::Reveal(p));
                }
                if ui_kit::menu_row(ui, None, None, "Remove from Project...", "", true) {
                    acts.push(Action::RemoveDoc(d.id));
                }
            });
        }
        let Some(g) = dragging else { return };
        let pointer = ui.ctx().pointer_latest_pos();
        // the row under the pointer, and whether the drop goes below its middle
        let spot = pointer.and_then(|p| {
            targets
                .iter()
                .find(|(_, r)| p.y >= r.top() && p.y < r.bottom())
                .or_else(|| {
                    if targets.first().is_some_and(|(_, r)| p.y < r.top()) {
                        targets.first()
                    } else {
                        None
                    }
                })
                .or_else(|| {
                    if targets.last().is_some_and(|(_, r)| p.y >= r.bottom()) {
                        targets.last()
                    } else {
                        None
                    }
                })
                .map(|(id, r)| (*id, *r, p.y > r.center().y))
        });
        if let Some((_, r, after)) = spot {
            let y = if after { r.bottom() } else { r.top() };
            ui.painter().hline(r.x_range(), y, Stroke::new(2.0_f32, pal::ACCENT));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if dropped {
            ui.ctx().data_mut(|dt| dt.remove::<u64>(drag_id));
            if let Some((target, _, after)) = spot.filter(|(t, _, _)| *t != g) {
                acts.push(Action::MoveDoc(g, target, after));
            }
        }
    }

    pub(super) fn title_bar(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let rect = ui.max_rect();
        let drag = ui.interact(rect, egui::Id::new("title_drag"), Sense::click_and_drag());
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        if drag.double_clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let title = match self.active.and_then(|id| project_of(&self.ws, id)) {
            Some(pi) => format!("{} - {APP_NAME}", self.ws.projects[pi].name),
            None => APP_NAME.to_string(),
        };
        ui.painter()
            .text(rect.center(), Align2::CENTER_CENTER, &title, FontId::proportional(14.0), pal::TEXT);

        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(6.0 + super::window_controls::left_reserve());
            let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            match &self.logo_icon {
                Some(t) => {
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter()
                        .image(t.id(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), uv, Color32::WHITE);
                }
                None => ui_kit::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(16.0, 16.0)), Icon::Logo),
            }
            ui.add_space(6.0);
            for (icon, tip, a) in [
                (Icon::Save, "Save (Ctrl+S)", Action::Save),
                (Icon::SaveAll, "Save All", Action::Save),
                (Icon::Open, "Open... (Ctrl+O)", Action::OpenDialog),
                (Icon::Copy, "Save Copy As...", Action::SaveCopyDialog),
                (Icon::Undo, "Undo (Ctrl+Z)", Action::Undo),
                (Icon::Redo, "Redo (Ctrl+Y)", Action::Redo),
            ] {
                if ui_kit::icon_button(ui, icon, tip).clicked() {
                    acts.push(a);
                }
            }
        });
        match super::window_controls::draw(ui, rect, super::window_controls::Caps::FULL, maximized, "main") {
            Some(super::window_controls::WinCmd::Close) => acts.push(Action::CloseWindow),
            Some(c) => super::window_controls::run_cmd(ui.ctx(), c),
            None => {}
        }
    }

    // ------------------------------------------------------------ left dock

    pub(super) fn projects_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.tree(ui, acts);
        });
    }

    pub(super) fn tree(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        // Nothing open: an invitation to open or start a project.
        if !self.ws.projects.iter().any(|p| !is_library_items(p)) {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("No project open").color(pal::WEAK));
                ui.add_space(8.0);
                if ui_kit::fit_button(ui, "Open…", &["Open…"]).clicked() {
                    acts.push(Action::OpenDialog);
                }
            });
            return;
        }
        let sel = self.tree_sel.clone();
        let ctx = ui.ctx().clone();
        let mut new_sel: Option<String> = None;
        let mut toggles: Vec<String> = vec![];
        let mut arrows: Vec<String> = vec![];
        let mut ops: Vec<TreeOp> = vec![];
        let mut to_open: Vec<PathBuf> = vec![];

        // Only the projects are listed (no computer / project group rows).
        let active_pi = self.active.and_then(|id| project_of(&self.ws, id));
        for (pi, proj) in self.ws.projects.iter().enumerate().filter(|(_, p)| !is_library_items(p)) {
            let key = format!("p{pi}");
            let open = self.expanded.contains(&key);
            let (r, t) = ui_kit::tree_row(
                ui,
                0,
                Some(open),
                Some(Icon::Project),
                &proj.name,
                true,
                sel.as_deref() == Some(key.as_str()) || (sel.is_none() && active_pi == Some(pi)),
            );
            if self.prefs.show_checks && self.compiled_ok.contains(&proj.name) {
                let c = r.rect.right_center() - vec2(14.0, 0.0);
                ui_kit::paint_icon(ui.painter(), Rect::from_center_size(c, vec2(14.0, 14.0)), Icon::Check);
            }
            if t {
                toggles.push(key.clone());
            }
            if r.clicked() {
                new_sel = Some(key.clone());
            }
            r.context_menu(|ui| self.project_context_menu(ui, pi, acts));
            if !open {
                continue;
            }

            // The top of the project: the current variant and the version.
            self.variant_section(ui, pi, proj, &mut ops);

            // Folders: Source Documents, Libs, Templates, Settings; then the generated files.
            for group in GROUPS {
                let k = format!("p{pi}/{}", group_key(group));
                let o = self.expanded.contains(&k);
                let (r, t) = ui_kit::tree_row(
                    ui,
                    1,
                    Some(o),
                    Some(Icon::Folder),
                    group_title(group),
                    false,
                    sel.as_deref() == Some(k.as_str()),
                );
                // the folder of the project on disk (its groups are views of the same folder)
                r.context_menu(|ui| {
                    if let Some(p) = super::menus::explore_row(ui, self.project_disk_dir(pi), "Save the project first") {
                        acts.push(Action::Reveal(p));
                    }
                });
                if t || r.clicked() {
                    toggles.push(k.clone());
                }
                if !o {
                    continue;
                }
                if group == DocGroup::Settings {
                    // The project options first: one row that opens the Project Options window of this project.
                    let ok = format!("p{pi}/opt/options");
                    let (r, _) = ui_kit::tree_row(ui, 2, None, Some(Icon::FolderGear), "Options", false, sel.as_deref() == Some(ok.as_str()));
                    if r.clicked() {
                        new_sel = Some(ok);
                        acts.push(options_action(pi));
                    }
                    r.context_menu(|ui| {
                        ui.set_min_width(220.0);
                        if ui_kit::menu_row(ui, Some(Icon::Open), None, "Open", "", true) {
                            acts.push(options_action(pi));
                        }
                    });
                    // then the project's Variants document
                    self.tree_docs(ui, pi, group, sel.as_deref(), acts, &mut arrows);
                    continue;
                }
                if group == DocGroup::Libs {
                    self.project_library_node(ui, pi, proj, sel.as_deref(), acts, &mut arrows, &mut new_sel);
                }
                let empty = group_rows(proj, group).is_empty();
                self.tree_docs(ui, pi, group, sel.as_deref(), acts, &mut arrows);
                if empty && group != DocGroup::Libs {
                    empty_row(ui, "(empty)");
                }
                if group == DocGroup::Libs && libs_bom_nodes(proj).1 {
                    // No BOM document yet: this row makes "BOM.BomDoc" at the first double-click.
                    let ck = format!("p{pi}/lib/0");
                    let (r, _) = ui_kit::tree_row(ui, 2, None, Some(Icon::Bom), "BOM.BomDoc", false, sel.as_deref() == Some(ck.as_str()));
                    if r.clicked() {
                        new_sel = Some(ck);
                    }
                    if r.double_clicked() {
                        acts.push(Action::AddTo(pi, NewKind::Bom));
                    }
                }
            }

            let gk = format!("p{pi}/gen");
            let go = self.expanded.contains(&gk);
            let (r, t) = ui_kit::tree_row(ui, 1, Some(go), Some(Icon::Folder), "Generated", false, sel.as_deref() == Some(gk.as_str()));
            if t || r.clicked() {
                toggles.push(gk.clone());
            }
            if go {
                // This project's output folder only: one folder per section, then its files.
                let folder = self.outjob_folder(pi);
                let files = generated_listing(&ctx, &folder);
                if files.is_empty() {
                    empty_row(ui, "(nothing generated yet)");
                }
                for cat in SECTION_FOLDERS {
                    let of: Vec<&PathBuf> = files.iter().filter(|p| section_of(&folder, p).as_deref() == Some(cat)).collect();
                    if of.is_empty() && cat == "Netlist" {
                        continue;
                    }
                    let ck = format!("{gk}/{cat}");
                    let co = self.expanded.contains(&ck);
                    let (r, t) = ui_kit::tree_row(ui, 2, Some(co), Some(Icon::Folder), cat, false, sel.as_deref() == Some(ck.as_str()));
                    if t || r.clicked() {
                        toggles.push(ck.clone());
                    }
                    if !co {
                        continue;
                    }
                    if of.is_empty() {
                        empty_row(ui, "(empty)");
                    }
                    for p in of {
                        let fk = format!("f:{}", p.display());
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let (r, _) = ui_kit::tree_row(ui, 3, None, None, &name, false, sel.as_deref() == Some(fk.as_str()));
                        if r.clicked() {
                            new_sel = Some(fk);
                        }
                        if r.double_clicked() {
                            to_open.push(p.clone());
                        }
                    }
                }
            }
        }
        for t in toggles {
            if !self.expanded.remove(&t) {
                self.expanded.insert(t.clone());
            }
            self.tree_sel = Some(t);
        }
        for a in arrows {
            if !self.expanded.remove(&a) {
                self.expanded.insert(a);
            }
        }
        if let Some(s) = new_sel {
            self.tree_sel = Some(s);
        }
        for op in ops {
            self.apply_tree_op(&ctx, op);
        }
        for p in to_open {
            if let Err(e) = open_with_system(&p) {
                self.status = format!("Could not open {}: {e}", p.display());
            }
        }
    }

    /// The Project Library node of project `pi` in its Libs folder: the same node as a general library, with its
    /// views (Components, Symbols, Footprints, Templates) and their counts. A view opens its document; the node's
    /// menu has Update from General Library and Copy All Used (Make Project Library); a double-click opens the
    /// project's library document (its own list editor).
    #[allow(clippy::too_many_arguments)]
    fn project_library_node(
        &self,
        ui: &mut egui::Ui,
        pi: usize,
        proj: &Project,
        sel: Option<&str>,
        acts: &mut Vec<Action>,
        arrows: &mut Vec<String>,
        new_sel: &mut Option<String>,
    ) {
        let key = project_lib_key(pi);
        let open = self.expanded.contains(&key);
        let (r, t) = ui_kit::tree_row(
            ui,
            2,
            Some(open),
            Some(Icon::ProjectLibrary),
            "Project Library",
            true,
            sel == Some(key.as_str()),
        );
        if t {
            arrows.push(key.clone());
        } else if r.clicked() {
            *new_sel = Some(key.clone());
            arrows.push(key.clone());
        }
        if r.double_clicked() {
            acts.push(Action::OpenProjectLibDoc(pi));
        }
        r.context_menu(|ui| {
            ui.set_min_width(220.0);
            if ui.button("Update from General Library...").clicked() {
                acts.push(Action::ProjectLibUpdate(pi));
                ui.close_menu();
            }
            if ui.button("Copy All Used").clicked() {
                acts.push(Action::ProjectLibCopyAll(pi));
                ui.close_menu();
            }
        });
        if !open {
            return;
        }
        let (components, symbols, footprints, templates) = projlib_ops::counts(lookup::project_library(proj));
        for (view, n) in LibView::ALL.into_iter().zip([components, symbols, footprints, templates]) {
            let vkey = format!("{key}/{}", view.key());
            let text = format!("{} ({n})", view.label());
            let (r, _) = ui_kit::tree_row(ui, 3, None, Some(view_general::view_icon(view)), &text, false, sel == Some(vkey.as_str()));
            if r.clicked() {
                *new_sel = Some(vkey);
                acts.push(Action::OpenProjectLib(pi, view));
            }
        }
    }

    /// The variant and version rows at the top of a project: a drop-down of the current variant with
    /// "+" (add) and a context menu (rename, remove), the variant name editor, and the Major.Minor version.
    fn variant_section(&self, ui: &mut egui::Ui, pi: usize, proj: &Project, ops: &mut Vec<TreeOp>) {
        let ctx = ui.ctx().clone();
        let mut cur = proj.current_variant;
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label("Variant");
            let shown = proj.variants.get(cur).cloned().unwrap_or_default();
            let resp = crate::ui_kit::combo(ui, ("tree_variant", pi), shown, crate::ui_kit::ComboW::Medium, |ui| {
                for (vi, v) in proj.variants.iter().enumerate() {
                    ui.selectable_value(&mut cur, vi, v.as_str());
                }
            });
            if cur != proj.current_variant {
                ops.push(TreeOp::SetVariant(pi, cur));
            }
            let name = proj.variants.get(proj.current_variant).cloned().unwrap_or_default();
            resp.response.context_menu(|ui| variant_menu(ui, pi, proj.current_variant, &name, ops));
            if crate::ui_kit::small_bordered_button(ui, "+").on_hover_text("Add a variant").clicked() {
                ops.push(TreeOp::Edit(pi, None));
            }
        });

        // The name being typed (a new variant, or a rename).
        if let Some(mut e) = variant_edit(&ctx).filter(|e| e.pi == pi) {
            let (mut ok, mut cancel) = (false, false);
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                let r = ui.add(egui::TextEdit::singleline(&mut e.text).hint_text("Variant name").desired_width(150.0));
                if e.focus {
                    r.request_focus();
                    e.focus = false;
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                ok = crate::ui_kit::small_bordered_button(ui, "OK").clicked() || enter;
                cancel = crate::ui_kit::small_bordered_button(ui, "Cancel").clicked() || esc;
            });
            if !e.error.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.colored_label(Color32::from_rgb(0xe8, 0x5a, 0x50), e.error.as_str());
                });
            }
            let text = e.text.clone();
            let rename = e.rename;
            set_variant_edit(&ctx, Some(e));
            if cancel {
                ops.push(TreeOp::CancelEdit);
            } else if ok {
                ops.push(match rename {
                    Some(vi) => TreeOp::RenameVariant(pi, vi, text),
                    None => TreeOp::AddVariant(pi, text),
                });
            }
        }

        let mut v = proj.version;
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label("Version");
            ui.label("Major");
            ui.add(egui::DragValue::new(&mut v.major).range(0..=9999).speed(1.0));
            ui.label("Minor");
            ui.add(egui::DragValue::new(&mut v.minor).range(0..=9999).speed(1.0));
        });
        if v != proj.version {
            ops.push(TreeOp::SetVersion(pi, v));
        }
    }

    /// Applies one tree change; a failed variant name keeps the editor open with the message.
    fn apply_tree_op(&mut self, ctx: &egui::Context, op: TreeOp) {
        match op {
            TreeOp::SetVariant(pi, vi) => {
                let changed = self.ws.projects.get_mut(pi).is_some_and(|p| {
                    let ok = vi < p.variants.len() && p.current_variant != vi;
                    if ok {
                        p.current_variant = vi;
                    }
                    ok
                });
                if changed {
                    self.mark_project_modified(pi);
                }
            }
            TreeOp::SetVersion(pi, v) => self.set_project_version(pi, v),
            TreeOp::Edit(pi, vi) => {
                let text = vi.and_then(|vi| self.ws.projects.get(pi)?.variants.get(vi).cloned()).unwrap_or_default();
                set_variant_edit(
                    ctx,
                    Some(VariantEdit {
                        pi,
                        rename: vi,
                        text,
                        error: String::new(),
                        focus: true,
                    }),
                );
            }
            TreeOp::CancelEdit => set_variant_edit(ctx, None),
            TreeOp::AddVariant(pi, name) => {
                let r = match self.ws.projects.get_mut(pi) {
                    Some(p) => p.add_variant(&name),
                    None => Err("No such project".to_string()),
                };
                self.finish_variant_edit(ctx, pi, r);
            }
            TreeOp::RenameVariant(pi, vi, name) => {
                let r = match self.ws.projects.get_mut(pi) {
                    Some(p) => match p.variants.get(vi).cloned() {
                        Some(old) => p.rename_variant(&old, &name),
                        None => Err("No such variant".to_string()),
                    },
                    None => Err("No such project".to_string()),
                };
                self.finish_variant_edit(ctx, pi, r);
            }
            TreeOp::Remove(pi, vi) => {
                let name = self.ws.projects.get(pi).and_then(|p| p.variants.get(vi).cloned());
                let r = match (self.ws.projects.get_mut(pi), name) {
                    (Some(p), Some(name)) => p.remove_variant(&name),
                    _ => Err("No such variant".to_string()),
                };
                match r {
                    Ok(()) => self.mark_project_modified(pi),
                    Err(e) => self.status = e,
                }
            }
        }
    }

    fn finish_variant_edit(&mut self, ctx: &egui::Context, pi: usize, r: Result<(), String>) {
        match r {
            Ok(()) => {
                set_variant_edit(ctx, None);
                self.mark_project_modified(pi);
            }
            Err(msg) => {
                if let Some(mut e) = variant_edit(ctx) {
                    e.error = msg;
                    set_variant_edit(ctx, Some(e));
                }
            }
        }
    }

    /// Sets a project's Major.Minor version (MCP `set_project_version` and the tree).
    pub(super) fn set_project_version(&mut self, pi: usize, v: ProjectVersion) {
        let changed = self.ws.projects.get_mut(pi).is_some_and(|p| {
            let changed = p.version != v;
            p.version = v;
            changed
        });
        if changed {
            self.mark_project_modified(pi);
        }
    }

    /// Marks a project as changed: its first document shows the "*" of unsaved work.
    pub(super) fn mark_project_modified(&mut self, pi: usize) {
        if let Some(id) = self.ws.projects.get(pi).and_then(|p| p.docs.first()).map(|d| d.id) {
            self.state(id).modified = true;
        }
    }
    // ------------------------------------------------------------ right dock

    /// The labels of the Messages panel's tabs, in `MsgTab::ALL` order, each with its count: the notes of the
    /// project shown in the Notes tab, the messages, the DRC rows.
    pub(super) fn msg_tab_labels(&self) -> [String; 3] {
        let notes = self
            .params_project_index()
            .map_or(0, |pi| super::notes_pane::project_notes(&self.ws.projects[pi]).len());
        [
            format!("Notes ({notes})"),
            format!("Messages ({})", self.messages.len()),
            format!("DRC ({})", self.drc_count()),
        ]
    }

    pub(super) fn messages_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        // Three tabs (`MsgTab`): the notes of the project (`notes_pane.rs`), the general messages, and the
        // design rule violations (`drc_tab.rs`).
        let labels = self.msg_tab_labels();
        let mut tab = self.drc_tab.tab.index();
        crate::ui_kit::segmented(ui, &[labels[0].as_str(), labels[1].as_str(), labels[2].as_str()], &mut tab);
        self.drc_tab.tab = MsgTab::from_index(tab);
        ui.add_space(4.0);
        match self.drc_tab.tab {
            MsgTab::Notes => return self.notes_panel(ui, acts),
            MsgTab::Drc => return self.drc_panel(ui, acts),
            MsgTab::Messages => {}
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} messages", self.messages.len())).color(pal::WEAK));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::ui_kit::small_bordered_button(ui, "Clear").clicked() {
                    acts.push(Action::ClearMessages);
                }
            });
        });
        // Class chips: a click toggles the class in the list below (all on by default).
        let classes: Vec<MsgClass> = self.messages.iter().map(|m| m.class).collect();
        let (n_err, n_warn, n_info) = class_counts(&classes);
        class_chips(ui, &mut self.msg_filter, (n_err, n_warn, n_info));
        let filter = self.msg_filter;
        ui.separator();
        // The table takes the rest of the panel's height and scrolls inside itself (like the Components panel).
        let height = (ui.available_height() - 4.0).max(table::ROW_H * 4.0);
        {
            // The Message column is the last one: it takes the rest of the width (the table scrolls sideways
            // when the others do not fit).
            let defs = [
                // Shown by default: what a narrow dock can hold with the Message readable; No. and Document
                // are one right-click away (column chooser).
                table::ColumnDef::new("class", "Class", true, 70.0),
                table::ColumnDef::new("no", "No.", false, 48.0),
                table::ColumnDef::new("document", "Document", false, 120.0),
                table::ColumnDef::new("source", "Source", true, 90.0),
                table::ColumnDef::new("message", "Message", true, 200.0),
            ];
            let msgs = &self.messages;
            // The rows shown: the messages of the classes that are on (indices into `msgs`), in the sort's order.
            let mut rows = message_rows(&classes, filter);
            let sort = table::sort_get(ui.ctx(), "messages");
            sort_message_rows(&mut rows, msgs, sort.as_ref());
            let mut sel = None;
            let before = table::table_state(&mut self.prefs.table_columns, "messages").clone();
            let mut cs = std::mem::take(table::table_state(&mut self.prefs.table_columns, "messages"));
            let ids = cs.visible_ids(&defs);
            let mut clicked: Option<usize> = None;
            let fit = |row: usize, col: &str| match col {
                "document" => msgs[rows[row]].doc.clone(),
                "source" => msgs[rows[row]].source.clone(),
                "message" => msgs[rows[row]].text.clone(),
                _ => String::new(),
            };
            let table = table::Table::new("messages", &[])
                .height(height)
                .not_selectable()
                .columns(&mut cs, &defs)
                .fit_text(&fit);
            let table = match table::sort_pos(&sort, &ids) {
                Some(p) => table.sortable(p, &mut clicked),
                None => table.header_clicks(&mut clicked),
            };
            table.show(
                ui,
                rows.len(),
                &mut sel,
                &mut |ui, row, col, rect, _| {
                    let idx = rows[row];
                    let m = &msgs[idx];
                    let (tag, c) = match m.class {
                        MsgClass::Error => ("Error", Color32::from_rgb(0xe8, 0x5a, 0x50)),
                        MsgClass::Warning => ("Warning", Color32::from_rgb(0xe8, 0xb8, 0x38)),
                        MsgClass::Info => ("Info", Color32::from_rgb(0x5a, 0xa2, 0xe8)),
                    };
                    match ids[col].as_str() {
                        "class" => {
                            let mut cu = table::cell_ui(ui, rect);
                            let (dot, _) = cu.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                            cu.painter().circle_filled(dot.center(), 4.0, c);
                            cu.label(RichText::new(tag).color(c));
                        }
                        "document" => table::cell_text(ui, rect, &m.doc, ui_kit::pal::TEXT),
                        "source" => table::cell_text(ui, rect, &m.source, ui_kit::pal::TEXT),
                        "message" => table::cell_text(ui, rect, &m.text, ui_kit::pal::TEXT),
                        _ => table::cell_text(ui, rect, &(idx + 1).to_string(), ui_kit::pal::TEXT),
                    }
                },
                // A row shows its time when hovered; a double click opens the document it came from.
                &mut |row, resp| {
                    let m = &msgs[rows[row]];
                    resp.clone().on_hover_text(&m.time);
                    if resp.double_clicked() {
                        if let Some(id) = m.doc_id {
                            acts.push(Action::OpenDoc(id));
                        }
                    }
                },
            );
            table::sort_clicked(ui.ctx(), "messages", &ids, clicked);
            table::columns_release(ui, egui::Id::new("messages_cols_dirty"), cs != before);
            self.prefs.table_columns.insert("messages".to_string(), cs);
        }
    }

    /// Saves the part selected in the open schematic or PCB as a new library component.
    pub(super) fn lib_from_selection(&mut self) {
        let Some(id) = self.active else { return };
        let Some(st) = self.states.get(&id) else { return };
        let comp = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => match st.sheet.sel {
                Sel::Part(i) => s.parts.get(i).filter(|p| !s.is_power(p)).map(|p| LibComponent {
                    links: Vec::new(),
                    name: format!("{}_{}", s.prefix_of(p), p.value.replace(' ', "_")).to_ascii_uppercase(),
                    description: if p.description.is_empty() {
                        format!("{} {}", p.symbol, p.value)
                    } else {
                        p.description.clone()
                    },
                    symbol: Some(p.symbol.clone()),
                    footprints: vec![library::builtin_default_footprint(&p.symbol).unwrap_or("RES-0603").to_string()],
                    pin_map: vec![],
                    value: p.value.clone(),
                    params: vec![("Component Type".into(), p.symbol.clone())],
                    net_tie: false,
                    pin_swap: vec![],
                    gate_swap: false,
                    component_type: String::new(),
                    pin_maps: vec![],
                    alt_symbols: vec![],
                    symbol_alt: 0,
                    buy_links: vec![],
                }),
                _ => None,
            },
            Some(DocKind::Pcb(pcb)) => match st.pcb.sel {
                PcbSel::Fp(i) => pcb.footprints.get(i).map(|f| LibComponent {
                    links: Vec::new(),
                    name: format!("{}_{}", pcb.def_of(f).map_or("", |d| d.prefix.as_str()), f.comment.replace(' ', "_")).to_ascii_uppercase(),
                    description: format!("{} ({})", f.comment, f.footprint),
                    symbol: None,
                    footprints: vec![f.footprint.clone()],
                    pin_map: vec![],
                    value: f.comment.clone(),
                    params: vec![],
                    net_tie: false,
                    pin_swap: vec![],
                    gate_swap: false,
                    component_type: String::new(),
                    pin_maps: vec![],
                    alt_symbols: vec![],
                    symbol_alt: 0,
                    buy_links: vec![],
                }),
                _ => None,
            },
            _ => None,
        };
        match comp {
            Some(mut c) => {
                c.name = self.lib.unique_name(&c.name);
                self.show_pane(Pane::Components);
                self.open_local_editor(None, c);
            }
            None => self.status = "Select a component first".into(),
        }
    }

    /// Text of one cell of the BOM table: the field of its column id for the line `l`.
    fn bom_cell(l: &crate::output::bom::BomLine, col: &str) -> String {
        match col {
            "comment" => l.value.clone(),
            "description" => l.description.clone(),
            "designator" => {
                if l.fitted {
                    l.designators.join(", ")
                } else {
                    format!("{} (not fitted)", l.designators.join(", "))
                }
            }
            "footprint" => l.footprint.clone(),
            "quantity" => l.quantity.to_string(),
            _ => {
                if l.dnp {
                    "DNP".to_string()
                } else {
                    String::new()
                }
            }
        }
    }

    pub(super) fn bom_view(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let project = &self.ws.projects[pi];
        let rows = bom_rows(project, &self.lib);
        egui::Frame::default()
            .fill(Color32::from_rgb(0x2a, 0x2a, 0x2a))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Bill of Materials for {}", project.name)).font(ui_kit::bold(16.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui_kit::fit_button(ui, "Export...", &["Export..."])
                            .on_hover_text("Write the list as a CSV file next to the workspace")
                            .clicked()
                        {
                            acts.push(Action::BomExport);
                        }
                        let variant = project.variants.get(project.current_variant).cloned().unwrap_or_default();
                        ui.label(RichText::new(format!("Variant: {variant}")).color(pal::WEAK));
                    });
                });
                ui.add_space(8.0);
                // The columns: Comment, Designator, Footprint and Quantity at first; Description and Note can be shown.
                let defs = [
                    table::ColumnDef::new("comment", "Comment", true, 120.0),
                    table::ColumnDef::new("description", "Description", false, 170.0),
                    table::ColumnDef::new("designator", "Designator", true, 170.0),
                    table::ColumnDef::new("footprint", "Footprint", true, 140.0),
                    table::ColumnDef::new("quantity", "Quantity", true, 80.0),
                    table::ColumnDef::new("note", "Note", false, 70.0),
                ];
                let before = table::table_state(&mut self.prefs.table_columns, "bom_table").clone();
                let mut cs = std::mem::take(table::table_state(&mut self.prefs.table_columns, "bom_table"));
                let ids = cs.visible_ids(&defs);
                // The lines in the sort's order (positions into `rows`); the total row stays last.
                let sort = table::sort_get(ui.ctx(), "bom_table");
                let mut order: Vec<usize> = (0..rows.len()).collect();
                if let Some((col, desc)) = &sort {
                    table::sort_rows(&mut order, *desc, |r| match col.as_str() {
                        "quantity" => table::SortVal::Num(rows[r].quantity as f64),
                        c => table::SortVal::Text(Self::bom_cell(&rows[r], c)),
                    });
                }
                let mut clicked: Option<usize> = None;
                let sel_id = egui::Id::new(("bom_sel", id));
                let mut selected: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_id));
                let total: usize = rows.iter().filter(|l| l.fitted).map(|l| l.quantity).sum();
                let n_rows = rows.len();
                let h = (ui.available_height() - 8.0).max(120.0);
                let fit = |row: usize, col: &str| Self::bom_cell(&rows[row], col);
                let table = table::Table::new("bom_table", &[]).height(h).columns(&mut cs, &defs).fit_text(&fit);
                let table = match table::sort_pos(&sort, &ids) {
                    Some(p) => table.sortable(p, &mut clicked),
                    None => table.header_clicks(&mut clicked),
                };
                table.show(
                    ui,
                    n_rows + 1,
                    &mut selected,
                    &mut |ui, n, k, rect, on| {
                        let color = if on { Color32::WHITE } else { pal::TEXT };
                        let text = if n == n_rows {
                            match ids[k].as_str() {
                                // the label sits under the first text column, the total under the quantity
                                "quantity" => total.to_string(),
                                _ if k == 0 => "Total".to_string(),
                                _ => String::new(),
                            }
                        } else {
                            Self::bom_cell(&rows[order[n]], &ids[k])
                        };
                        table::cell_text(ui, rect, &text, color);
                    },
                    &mut |_, _| {},
                );
                table::sort_clicked(ui.ctx(), "bom_table", &ids, clicked);
                table::columns_release(ui, egui::Id::new("bom_cols_dirty"), cs != before);
                self.prefs.table_columns.insert("bom_table".to_string(), cs);
                if selected == Some(n_rows) {
                    selected = None;
                }
                if rows.is_empty() {
                    ui.add_space(10.0);
                    ui.weak("The project's schematics have no components yet.");
                }
                ui.ctx().data_mut(|d| match selected {
                    Some(n) => d.insert_temp(sel_id, n),
                    None => {
                        d.remove::<usize>(sel_id);
                    }
                });
            });
    }

    pub(super) fn doc_tabs(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let tabs: Vec<(u64, String, Icon, bool)> = self
            .tabs
            .iter()
            .filter_map(|id| {
                let pi = project_of(&self.ws, *id)?;
                let d = find_doc(&self.ws, *id)?;
                let modified = self.states.get(id).is_some_and(|s| s.modified);
                Some((*id, doc_label(&self.ws.projects[pi], d), doc_icon(&d.kind), modified))
            })
            .collect();
        let split = self.split;
        let two_or_more = tabs.len() > 1;
        let tab_menu = |ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>| {
            ui.set_min_width(240.0);
            if ui_kit::menu_row(ui, None, None, "Split Right", "", two_or_more) {
                acts.push(Action::SplitWith(id, true));
            }
            if ui_kit::menu_row(ui, None, None, "Split Down", "", two_or_more) {
                acts.push(Action::SplitWith(id, false));
            }
            if split.is_some() && ui_kit::menu_row(ui, None, None, "Unsplit", "", true) {
                acts.push(Action::Unsplit);
            }
            if ui_kit::menu_row(ui, Some(Icon::Screen), None, "Open in New Window", "", true) {
                acts.push(Action::NewWindow(id));
            }
            ui.separator();
            if ui_kit::menu_row(ui, None, None, "Close", "Ctrl+F4", true) {
                acts.push(Action::CloseTab(id));
            }
            if ui_kit::menu_row(ui, None, None, "Close Others", "", true) {
                acts.push(Action::CloseOthers(id));
            }
            if ui_kit::menu_row(ui, Some(Icon::CloseAll), None, "Close All", "", true) {
                acts.push(Action::CloseAll);
            }
        };
        // The tabs are laid out by hand so that a tab dragged along the bar pushes the others aside.
        let texts: Vec<String> = tabs
            .iter()
            .map(|(_, label, _, modified)| format!("{label}{}", if *modified { " *" } else { "" }))
            .collect();
        let widths: Vec<f32> = texts
            .iter()
            .map(|t| ui.painter().layout_no_wrap(t.clone(), FontId::proportional(13.0), Color32::WHITE).size().x + TAB_PAD)
            .collect();
        let ids: Vec<u64> = tabs.iter().map(|t| t.0).collect();
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), ui_kit::BAR_H), Sense::hover());
        let ctx = ui.ctx().clone();
        let key = egui::Id::new("doc_tab_drag");
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let drag = ctx
            .data(|d| d.get_temp::<TabDrag>(key))
            .filter(|d| d.vid == ctx.viewport_id() && ids.contains(&d.id));
        // The dragged tab and the slot it would drop into (before the tab at that index of `ids`).
        let moving = match (drag, pointer) {
            (Some(d), Some(p)) => Some((d.id, tab_slot(p.x - bar.left(), &widths))),
            _ => None,
        };
        let mut order = ids.clone();
        let mut pos_dragged = None;
        if let Some((d, slot)) = moving {
            move_tab_before(&mut order, d, ids.get(slot).copied());
            pos_dragged = order.iter().position(|t| *t == d);
        }
        let ow: Vec<f32> = order.iter().map(|id| widths[ids.iter().position(|t| t == id).unwrap_or(0)]).collect();
        let lefts = tab_lefts(&ow);
        // Tabs in drawing order: the others first, the dragged one (following the pointer) on top.
        let mut draw: Vec<(usize, Rect)> = vec![];
        let mut on_top = None;
        for (pos, id) in order.iter().enumerate() {
            let i = ids.iter().position(|t| t == id).unwrap_or(0);
            let mut r = Rect::from_min_size(bar.left_top() + vec2(lefts[pos], 0.0), vec2(ow[pos], ui_kit::BAR_H));
            if Some(pos) == pos_dragged {
                if let (Some(d), Some(p)) = (drag, pointer) {
                    let x = (p.x - d.grab).clamp(bar.left(), (bar.right() - r.width()).max(bar.left()));
                    r = Rect::from_min_size(pos2(x, bar.top()), r.size());
                }
                on_top = Some((i, r));
            } else {
                draw.push((i, r));
            }
        }
        // The indicator: where the dragged tab lands.
        if let Some(p) = pos_dragged {
            let mark = Rect::from_min_size(pos2(bar.left() + lefts[p] - 1.0, bar.top()), vec2(2.0, ui_kit::BAR_H));
            ui.painter().rect_filled(mark, 0.0, pal::ACCENT);
        }
        draw.extend(on_top);
        for (i, r) in draw {
            let (id, icon) = (tabs[i].0, tabs[i].2);
            let text = texts[i].clone();
            let selected = self.active == Some(id);
            let in_split = split.is_some_and(|s| s.docs.contains(&id));
            let resp = ui.interact(r, ui.id().with(("tab", id)), Sense::click_and_drag());
            let fill = if selected || in_split {
                pal::TAB
            } else if resp.hovered() {
                pal::HOVER
            } else {
                pal::BG
            };
            ui.painter().rect_filled(r, 0.0, fill);
            if selected {
                ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(2.0_f32, pal::ACCENT));
            }
            ui_kit::paint_icon(ui.painter(), Rect::from_min_size(r.left_center() + vec2(6.0, -8.0), vec2(16.0, 16.0)), icon);
            ui.painter().text(
                r.left_center() + vec2(28.0, 0.0),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(13.0),
                if selected { Color32::WHITE } else { pal::WEAK },
            );
            // Close "X" on the right: shown on the active tab and on any tab the pointer is over (as in a browser).
            let xr = Rect::from_center_size(r.right_center() - vec2(12.0, 0.0), vec2(16.0, 16.0));
            let xresp = ui.interact(xr, ui.id().with(("tab_close", id)), Sense::click()).on_hover_text("Close");
            let over_tab = pointer.is_some_and(|p| r.contains(p));
            if selected || over_tab || xresp.hovered() {
                let ink = if selected { Color32::WHITE } else { pal::WEAK };
                if xresp.hovered() {
                    ui.painter().rect_filled(xr, 2.0, Color32::from_white_alpha(30));
                }
                let c = xr.center();
                let cross = Stroke::new(1.5_f32, ink);
                ui.painter().line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], cross);
                ui.painter().line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], cross);
            }
            // The X sits on top of the tab: a click on it closes the tab, any other click opens it.
            if xresp.clicked() {
                acts.push(Action::CloseTab(id));
            } else if resp.clicked() {
                acts.push(Action::OpenDoc(id));
            }
            if resp.middle_clicked() || xresp.middle_clicked() {
                acts.push(Action::CloseTab(id));
            }
            // The actions menu opens on right-click on the tab only (not on a left click).
            resp.context_menu(|ui| tab_menu(ui, id, acts));
            xresp.context_menu(|ui| tab_menu(ui, id, acts));
            if resp.drag_started() {
                if let Some(p) = pointer {
                    // The viewport id is read before `data_mut`: asking the context for it while its data
                    // is locked for writing deadlocks (the app froze on the first tab drag).
                    let vid = ctx.viewport_id();
                    ctx.data_mut(|d| d.insert_temp(key, TabDrag { vid, id, grab: p.x - r.left() }));
                }
            }
        }
        // Release: out of the window detaches the document, over the bar moves it, anywhere else cancels.
        if let Some(d) = drag {
            if ui.input(|i| i.pointer.primary_released()) {
                ctx.data_mut(|data| data.remove::<TabDrag>(key));
                if leaves_window(pointer, ctx.screen_rect()) {
                    // the new window's top-left corner lands a little left of and above the pointer
                    let at = pointer.and_then(|p| ctx.input(|i| i.viewport().outer_rect).map(|o| o.min + p.to_vec2() - vec2(80.0, 12.0)));
                    acts.push(Action::DetachTab(d.id, at));
                } else if pointer.is_some_and(|p| bar.expand2(vec2(0.0, TAB_DROP_MARGIN)).contains(p)) {
                    let slot = tab_slot(pointer.map_or(0.0, |p| p.x - bar.left()), &widths);
                    acts.push(Action::MoveTab(d.id, ids.get(slot).copied()));
                }
            }
        }
    }
}

/// Space (px) added to a tab's label width: icon, margins and the close "X" button.
const TAB_PAD: f32 = 56.0;
/// Gap (px) between two tabs of a bar.
const TAB_GAP: f32 = 1.0;
/// How far (px) below the bar a tab may be released and still count as dropped on it.
const TAB_DROP_MARGIN: f32 = 8.0;

/// A tab being dragged along a bar: which window it is in, which document, and how far from its left edge
/// the pointer grabbed it. Kept in the context's temporary data while the mouse button is down.
#[derive(Clone, Copy)]
struct TabDrag {
    vid: egui::ViewportId,
    id: u64,
    grab: f32,
}

/// Left edge of each tab when the tabs are `widths` wide, one after the other with `TAB_GAP` between them.
pub(super) fn tab_lefts(widths: &[f32]) -> Vec<f32> {
    let mut x = 0.0;
    widths
        .iter()
        .map(|w| {
            let left = x;
            x += w + TAB_GAP;
            left
        })
        .collect()
}

/// Insertion slot (0..=n) for a pointer at `x` from the bar's left edge: the first tab whose middle lies
/// to the right of the pointer, so the tab goes before it; past the middle of the last tab, the end.
pub(super) fn tab_slot(x: f32, widths: &[f32]) -> usize {
    tab_lefts(widths)
        .iter()
        .zip(widths)
        .position(|(left, w)| x < left + w / 2.0)
        .unwrap_or(widths.len())
}

/// Moves tab `dragged` in the list to just before `before` (`None`: to the end). A tab dropped before
/// itself, or before a tab that is not in the list, stays where it is or goes to the end.
pub(super) fn move_tab_before(ids: &mut Vec<u64>, dragged: u64, before: Option<u64>) {
    if before == Some(dragged) {
        return;
    }
    let Some(from) = ids.iter().position(|t| *t == dragged) else { return };
    ids.remove(from);
    let to = before.and_then(|b| ids.iter().position(|t| *t == b)).unwrap_or(ids.len());
    ids.insert(to, dragged);
}

/// Whether a pointer released at `pos` (in window points) is outside the window `win` (its rect from 0,0).
/// No position at all counts as outside: the pointer had left the window.
pub(super) fn leaves_window(pos: Option<egui::Pos2>, win: Rect) -> bool {
    match pos {
        Some(p) => !win.contains(p),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Sheet, SheetSymbol};

    #[test]
    fn message_filter_hides_the_classes_that_are_off() {
        use MsgClass::*;
        let classes = [Error, Info, Warning, Error, Info];
        let all = MsgFilter::default();
        assert_eq!(message_rows(&classes, all), vec![0, 1, 2, 3, 4]);
        assert_eq!(class_counts(&classes), (2, 1, 2));
        let no_info = MsgFilter { infos: false, ..all };
        assert_eq!(message_rows(&classes, no_info), vec![0, 2, 3]);
        let errors_only = MsgFilter {
            errors: true,
            warnings: false,
            infos: false,
        };
        assert_eq!(message_rows(&classes, errors_only), vec![0, 3]);
        let none = MsgFilter {
            errors: false,
            warnings: false,
            infos: false,
        };
        assert!(message_rows(&classes, none).is_empty());
        assert!(message_rows(&[], all).is_empty());
    }

    #[test]
    fn tabs_sit_one_gap_apart() {
        assert_eq!(tab_lefts(&[50.0, 50.0, 50.0]), vec![0.0, 51.0, 102.0]);
        assert!(tab_lefts(&[]).is_empty());
    }

    #[test]
    fn insertion_slot_is_the_tab_whose_middle_is_right_of_the_pointer() {
        let w = [50.0, 50.0, 50.0]; // middles at 25, 76, 127
        assert_eq!(tab_slot(0.0, &w), 0);
        assert_eq!(tab_slot(24.0, &w), 0);
        assert_eq!(tab_slot(26.0, &w), 1);
        assert_eq!(tab_slot(80.0, &w), 2);
        assert_eq!(tab_slot(130.0, &w), 3);
        assert_eq!(tab_slot(900.0, &w), 3);
        assert_eq!(tab_slot(10.0, &[]), 0);
    }

    #[test]
    fn a_dragged_tab_moves_before_the_given_tab_or_to_the_end() {
        let mut ids = vec![1, 2, 3];
        move_tab_before(&mut ids, 1, Some(3));
        assert_eq!(ids, vec![2, 1, 3]);
        move_tab_before(&mut ids, 3, Some(1));
        assert_eq!(ids, vec![2, 3, 1]);
        move_tab_before(&mut ids, 3, None);
        assert_eq!(ids, vec![2, 1, 3]);
        move_tab_before(&mut ids, 2, Some(2));
        assert_eq!(ids, vec![2, 1, 3], "dropped before itself: no change");
        move_tab_before(&mut ids, 2, Some(9));
        assert_eq!(ids, vec![1, 3, 2], "unknown target: to the end");
        move_tab_before(&mut ids, 7, Some(1));
        assert_eq!(ids, vec![1, 3, 2], "unknown tab: no change");
    }

    #[test]
    fn a_tab_released_outside_the_window_detaches_and_inside_does_not() {
        let win = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 780.0));
        assert!(!leaves_window(Some(egui::pos2(600.0, 20.0)), win));
        assert!(!leaves_window(Some(egui::pos2(0.0, 0.0)), win));
        assert!(leaves_window(Some(egui::pos2(1201.0, 20.0)), win));
        assert!(leaves_window(Some(egui::pos2(600.0, -5.0)), win));
        assert!(leaves_window(None, win));
    }

    #[test]
    fn expand_all_opens_every_tree_key_and_collapse_all_closes_them() {
        let mut app = WorkbenchApp::new_headless();
        app.ws = crate::model::demo_workspace();
        app.expand_all_tree();
        let keys = tree_keys(&app.ws);
        assert!(keys.iter().any(|k| k.ends_with("/lib")) && keys.iter().any(|k| k.contains("/gen/Fabrication")));
        assert!(keys.iter().all(|k| app.expanded.contains(k)), "{keys:?}");
        assert!(!app.expanded.iter().any(|k| k.starts_with('c')), "no sheet is folded");
        app.collapse_all_tree();
        assert!(app.expanded.is_empty());
    }

    #[test]
    fn a_project_shows_one_bom_node_in_libs() {
        let ws = crate::model::demo_workspace();
        for p in &ws.projects {
            let (n, placeholder) = libs_bom_nodes(p);
            assert_eq!(n + usize::from(placeholder), n.max(1), "{}", p.name);
        }
        let mut p = ws.projects[0].clone();
        p.docs.retain(|d| !matches!(d.kind, DocKind::Bom));
        assert_eq!(libs_bom_nodes(&p), (0, true));
        p.docs.push(Document {
            id: 900,
            name: "BOM.BomDoc".into(),
            kind: DocKind::Bom,
        });
        assert_eq!(libs_bom_nodes(&p), (1, false));
        assert!(ws.projects.iter().any(|p| p.docs.iter().any(|d| d.name == "BOM.BomDoc")));
    }

    #[test]
    fn a_dragged_sheet_moves_before_or_after_the_target_and_renumbers() {
        let mut p = crate::model::demo_workspace().projects[0].clone();
        p.docs = vec![sheet_doc(1, "Power", &[]), sheet_doc(2, "Diodes", &[]), sheet_doc(3, "MCU", &[])];
        assert!(move_doc(&mut p.docs, 3, 2, false), "MCU above Diodes");
        let names: Vec<&str> = p.docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Power", "MCU", "Diodes"]);
        assert_eq!(crate::app::doc_label(&p, &p.docs[1]), "[2] MCU");
        assert!(move_doc(&mut p.docs, 1, 2, true), "Power below Diodes");
        let names: Vec<&str> = p.docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["MCU", "Diodes", "Power"]);
        assert!(!move_doc(&mut p.docs, 1, 1, false), "onto itself: nothing");
        assert!(!move_doc(&mut p.docs, 1, 99, false), "unknown target: nothing");
    }

    fn sheet_doc(id: u64, name: &str, children: &[&str]) -> Document {
        let mut s = Sheet::default();
        s.sheet_symbols = children
            .iter()
            .enumerate()
            .map(|(k, c)| SheetSymbol {
                locked: false,
                pos: [0.0; 2],
                size: [10.0; 2],
                designator: format!("S{}", k + 1),
                child: c.to_string(),
                entries: vec![],
                colours: Default::default(),
                link: Default::default(),
            })
            .collect();
        Document {
            id,
            name: name.into(),
            kind: DocKind::Sheet(Box::new(s)),
        }
    }

    fn project(docs: Vec<Document>) -> Project {
        let mut p = Project::new("Demo.PrjPcb".into());
        p.docs = docs;
        p
    }

    #[test]
    fn children_sit_under_their_parent_and_roots_come_first() {
        // Top (root) -> power (child, name in another case); Misc is a root on its own.
        let p = project(vec![
            sheet_doc(1, "Top.SchDoc", &["power.schdoc"]),
            sheet_doc(2, "Misc.SchDoc", &[]),
            sheet_doc(3, "Power.SchDoc", &[]),
        ]);
        assert_eq!(sheet_order(&p), vec![(0, 0), (2, 1), (1, 0)]);
    }

    #[test]
    fn a_cycle_is_listed_once_and_does_not_loop() {
        let p = project(vec![sheet_doc(1, "A.SchDoc", &["B.SchDoc"]), sheet_doc(2, "B.SchDoc", &["A.SchDoc"])]);
        let mut seen: Vec<usize> = sheet_order(&p).iter().map(|r| r.0).collect();
        seen.sort();
        assert_eq!(seen, vec![0, 1]);
    }

    #[test]
    fn a_missing_child_is_skipped() {
        let p = project(vec![sheet_doc(1, "Top.SchDoc", &["Gone.SchDoc"])]);
        assert_eq!(sheet_order(&p), vec![(0, 0)]);
    }

    #[test]
    fn each_document_is_in_exactly_one_folder() {
        let docs = vec![
            sheet_doc(1, "Top.SchDoc", &[]),
            Document {
                id: 2,
                name: "x.PrjScr".into(),
                kind: DocKind::Script(String::new()),
            },
            Document {
                id: 3,
                name: "Bill".into(),
                kind: DocKind::Bom,
            },
            Document {
                id: 4,
                name: "Variants".into(),
                kind: DocKind::Variants,
            },
            Document {
                id: 5,
                name: "Job".into(),
                kind: DocKind::OutJob(Box::default()),
            },
            Document {
                id: 6,
                name: "Sheet.DrawDoc".into(),
                kind: DocKind::Drawing(Box::default()),
            },
            Document {
                id: 7,
                name: "TitleBlock".into(),
                kind: DocKind::SheetTemplate(Box::default()),
            },
        ];
        let p = project(docs);
        let folder = |g: DocGroup| group_rows(&p, g).iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!(folder(DocGroup::Source), vec![0, 1]);
        assert_eq!(folder(DocGroup::Libs), vec![2]);
        assert_eq!(folder(DocGroup::Templates), vec![6, 4], "the title block comes first, the output job last");
        assert_eq!(
            folder(DocGroup::Settings),
            vec![3],
            "the Settings folder holds the Variants document (after the Options row)"
        );
        let mut all: Vec<usize> = GROUPS.into_iter().flat_map(folder).collect();
        all.sort();
        assert_eq!(all, vec![0, 1, 2, 3, 4, 6], "a drawing is in no folder: it is edited from its output job");
        assert!(!folder(DocGroup::Templates).contains(&3), "the Variants document is not a template");
    }

    #[test]
    fn the_tree_has_no_output_folder_and_the_folders_are_named_in_order() {
        let ws = crate::model::demo_workspace();
        let keys = tree_keys(&ws);
        assert!(!keys.iter().any(|k| k.ends_with("/out") || k.contains("/out/")), "{keys:?}");
        assert!(keys.iter().any(|k| k.ends_with("/set")), "Templates keeps its key");
        let names: Vec<&str> = GROUPS.into_iter().map(group_title).collect();
        assert_eq!(names, ["Source Documents", "Libs", "Templates", "Settings"]);
    }

    #[test]
    fn the_options_row_opens_the_options_of_its_own_project() {
        let mut ws = crate::model::demo_workspace();
        let second = ws.projects[0].clone();
        ws.projects.push(second);
        for pi in 0..ws.projects.len() {
            assert!(matches!(options_action(pi), Action::ProjectOptions(Some(p)) if p == pi));
        }
        let mut app = WorkbenchApp::new_headless();
        app.ws = ws;
        let ctx = egui::Context::default();
        app.run(options_action(1), &ctx);
        // the window the preference says: the new one by default, the old one when Classic is chosen
        assert!(
            matches!(
                &app.dialog,
                Some(Dialog::ProjectOptions { pi: 1, .. }) | Some(Dialog::ProjectOptions2 { pi: 1, .. })
            ),
            "the window opens for project 1"
        );
    }

    #[test]
    fn tree_keys_cover_the_settings_folder_of_every_project() {
        let ws = crate::model::demo_workspace();
        let keys = tree_keys(&ws);
        for pi in 0..ws.projects.len() {
            assert!(keys.contains(&format!("p{pi}/opt")), "{keys:?}");
        }
    }

    #[test]
    fn generated_files_are_grouped_by_type() {
        assert_eq!(gen_category(Path::new("top.GTL")), "Gerber");
        assert_eq!(gen_category(Path::new("board-PTH.drl")), "Drill");
        assert_eq!(gen_category(Path::new("BOM-rev2.csv")), "BOM");
        assert_eq!(gen_category(Path::new("pick_and_place.csv")), "PnP");
        assert_eq!(gen_category(Path::new("drawing.PDF")), "PDF");
        assert_eq!(gen_category(Path::new("notes.txt")), "Other");
    }

    #[test]
    fn the_generated_listing_is_per_project_and_per_section() {
        let base = std::env::temp_dir().join(format!("pcbcraft-gen-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, b) = (base.join("A"), base.join("B"));
        for (dir, file) in [(&a, "Fabrication/A-Top.gbr"), (&a, "Assembly/BOM/A-BOM.csv"), (&b, "Documentation/B.pdf")] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"x").unwrap();
        }
        let files_a = generated_files_deep(&a);
        assert_eq!(files_a.len(), 2, "{files_a:?}");
        assert!(files_a.iter().all(|f| !f.starts_with(&b)), "project B's files are not listed under A");
        let sections: Vec<Option<String>> = files_a.iter().map(|f| section_of(&a, f)).collect();
        assert!(sections.contains(&Some("Fabrication".to_string())) && sections.contains(&Some("Assembly".to_string())));
        assert_eq!(section_of(&a, &a.join("loose.txt")), None, "a file straight in the folder has no section");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn each_project_writes_to_its_own_output_folder() {
        let mut app = WorkbenchApp::new_headless();
        app.ws = crate::model::demo_workspace();
        app.ws.projects[0].folder = "/tmp/pcbcraft-proj-a".into();
        app.ws.projects[1].folder = "/tmp/pcbcraft-proj-b".into();
        assert_eq!(app.outjob_folder(0), PathBuf::from("/tmp/pcbcraft-proj-a/Generated"));
        assert_eq!(app.outjob_folder(1), PathBuf::from("/tmp/pcbcraft-proj-b/Generated"));
        app.ws.projects[1].options.options.output_path = "/tmp/pcbcraft-elsewhere".into();
        assert_eq!(app.outjob_folder(1), PathBuf::from("/tmp/pcbcraft-elsewhere"), "the Options output path wins");
    }
}

#[cfg(test)]
mod message_sort_tests {
    use super::*;

    fn msg(class: MsgClass, doc: &str, source: &str, text: &str) -> Message {
        Message {
            class,
            doc: doc.into(),
            source: source.into(),
            text: text.into(),
            time: String::new(),
            doc_id: None,
        }
    }

    /// The Messages table sorts by class (errors first), by source and by text in natural order ("Track 2" before
    /// "Track 10"); ties keep the list order.
    #[test]
    fn messages_sort_by_class_source_and_text() {
        let msgs = vec![
            msg(MsgClass::Info, "B.PcbDoc", "DRC", "Track 10"),
            msg(MsgClass::Error, "A.PcbDoc", "ERC", "Track 2"),
            msg(MsgClass::Warning, "A.PcbDoc", "DRC", "Track 10"),
        ];
        let mut rows = vec![0, 1, 2];
        sort_message_rows(&mut rows, &msgs, Some(&("class".to_string(), false)));
        assert_eq!(rows, vec![1, 2, 0], "error, warning, info");
        sort_message_rows(&mut rows, &msgs, Some(&("source".to_string(), false)));
        assert_eq!(rows, vec![2, 0, 1], "DRC rows first (in their order), then ERC");
        sort_message_rows(&mut rows, &msgs, Some(&("message".to_string(), false)));
        assert_eq!(rows, vec![1, 2, 0], "Track 2 before Track 10");
        sort_message_rows(&mut rows, &msgs, Some(&("message".to_string(), true)));
        assert_eq!(rows, vec![2, 0, 1], "descending: Track 10 (in list order), then Track 2");
        sort_message_rows(&mut rows, &msgs, Some(&("no".to_string(), true)));
        assert_eq!(rows, vec![2, 1, 0], "No. descending is the list order reversed");
        sort_message_rows(&mut rows, &msgs, None);
        assert_eq!(rows, vec![2, 1, 0], "no sort leaves the rows as they are");
    }
}
