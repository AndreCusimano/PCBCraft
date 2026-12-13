//! The Open window (File > Open, and the start without a project): a left column with the app name and the
//! actions (New Project, Open Project...), and on the right either the Recent Projects table with its search
//! field or the New Project page (`new_project.rs`). Also the empty start and the recent list helpers.
//! A single-project group is listed by its project file (`tidy_recent`).

use super::dialogs::DlgWin;
use super::new_project::NewProjectForm;
use super::*;
use crate::ui_kit::table::{ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use eframe::egui::Painter;

/// Longest recent list kept.
const RECENT_MAX: usize = 20;

/// What the Open window shows and holds between frames: the Recent Projects search text and selection, and
/// the New Project page while it is open (`None` = Recent Projects).
#[derive(Default)]
pub(super) struct StartState {
    pub search: String,
    /// The selected recent project (its path).
    pub selected: Option<String>,
    pub new: Option<Box<NewProjectForm>>,
}

/// Puts `path` first in a recent list, without a second copy, and keeps at most `RECENT_MAX` entries.
pub(super) fn note_recent(list: &mut Vec<String>, path: &str) {
    list.retain(|p| p != path);
    list.insert(0, path.to_string());
    list.truncate(RECENT_MAX);
}

/// Takes `path` out of a recent list. Returns whether it was there.
pub(super) fn forget_recent(list: &mut Vec<String>, path: &str) -> bool {
    let before = list.len();
    list.retain(|p| p != path);
    list.len() != before
}

/// Whether `path` lies in the system temp folder (tests and screenshot runs write there; their files are
/// never recorded in the recent lists). Both the given and the resolved folder are compared.
pub(super) fn in_temp_dir(path: &Path) -> bool {
    let tmp = std::env::temp_dir();
    let resolved_tmp = std::fs::canonicalize(&tmp).unwrap_or_else(|_| tmp.clone());
    if path.starts_with(&tmp) || path.starts_with(&resolved_tmp) {
        return true;
    }
    // A file that does not exist yet: its folder decides.
    path.parent()
        .and_then(|d| std::fs::canonicalize(d).ok())
        .is_some_and(|d| d.starts_with(&resolved_tmp))
}

/// Recent entries that name a single-project group are replaced by the project's `.PrjPcb` file, and an
/// entry listed twice is kept once (the first one). Returns whether the list changed.
pub(super) fn tidy_recent(list: &mut Vec<String>) -> bool {
    let before = list.clone();
    let mut tidied: Vec<String> = Vec::with_capacity(list.len());
    for p in list.iter() {
        let entry = crate::project::files::single_project_file(Path::new(p))
            .map(|f| f.display().to_string())
            .unwrap_or_else(|| p.clone());
        if !tidied.contains(&entry) {
            tidied.push(entry);
        }
    }
    *list = tidied;
    *list != before
}

/// Whether a recent project matches the search `query` (already lower case): its file name or its path
/// contains it, ignoring case. An empty query matches everything.
pub(super) fn recent_matches(path: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    // The name without its extension, and the folder: "prj" does not match every .PrjPcb.
    let p = Path::new(path);
    let name = p.file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let folder = p.parent().map(|d| d.to_string_lossy().to_lowercase()).unwrap_or_default();
    let q = query.to_lowercase();
    name.contains(&q) || folder.contains(&q)
}

/// Keeps the last `keep` characters of `s`, with "…" in front when something was cut.
pub(super) fn left_ellipsis(s: &str, keep: usize) -> String {
    let n = s.chars().count();
    if n <= keep {
        return s.to_string();
    }
    let tail: String = s.chars().skip(n - keep).collect();
    format!("…{tail}")
}

/// The file types the Open a project picker offers.
const PROJECT_EXTS: [&str; 4] = ["PrjPcb", "DsnWrk", "dws", "kicad_pro"];

/// A project file named on the command line (`pcbcraft path/to/x.PrjPcb`), when it is one we open.
pub(super) fn file_arg() -> Option<PathBuf> {
    std::env::args().skip(1).map(PathBuf::from).find(|p| {
        let ext = p.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        PROJECT_EXTS.iter().any(|x| x.eq_ignore_ascii_case(&ext)) && p.is_file()
    })
}

/// A workspace with no project: what the app shows when nothing is opened.
pub(super) fn empty_workspace() -> Workspace {
    Workspace {
        name: "Project Group 1.DsnWrk".into(),
        projects: vec![],
        next_id: 1,
        format: WORKSPACE_FORMAT,
    }
}

/// Paints the "new project" glyph: a page with a folded corner and a green plus.
fn paint_new_icon(p: &Painter, r: Rect) {
    let s = r.width() / 48.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let page = Stroke::new(2.0_f32, pal::TEXT);
    let pts = vec![at(10.0, 4.0), at(30.0, 4.0), at(40.0, 14.0), at(40.0, 44.0), at(10.0, 44.0), at(10.0, 4.0)];
    p.add(egui::Shape::line(pts, page));
    p.line_segment([at(30.0, 4.0), at(30.0, 14.0)], page);
    p.line_segment([at(30.0, 14.0), at(40.0, 14.0)], page);
    let green = Color32::from_rgb(0x2f, 0x8f, 0x5a);
    let c = at(34.0, 34.0);
    p.circle_filled(c, 8.0 * s, green);
    p.line_segment([c + vec2(-4.0, 0.0) * s, c + vec2(4.0, 0.0) * s], Stroke::new(2.0_f32, Color32::WHITE));
    p.line_segment([c + vec2(0.0, -4.0) * s, c + vec2(0.0, 4.0) * s], Stroke::new(2.0_f32, Color32::WHITE));
}

/// The path shortened from the left so that it fits `max_w` pixels.
fn fit_path(ui: &egui::Ui, path: &str, max_w: f32) -> String {
    let font = FontId::proportional(12.5);
    let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), pal::WEAK).size().x;
    if width(path) <= max_w {
        return path.to_string();
    }
    let mut keep = path.chars().count();
    while keep > 1 {
        keep -= 1;
        let s = left_ellipsis(path, keep);
        if width(&s) <= max_w {
            return s;
        }
    }
    "…".into()
}

/// The left column's actions.
#[derive(Clone, Copy, PartialEq, Debug)]
enum StartPick {
    New,
    Open,
}

/// The left column: the app name with its logo, then the action rows. The row of the New Project page is
/// drawn selected. Returns the row clicked this frame.
fn left_column(ui: &mut egui::Ui, new_page: bool) -> Option<StartPick> {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
        ui_kit::paint_icon(ui.painter(), r, Icon::Logo);
        ui.add_space(2.0);
        ui.label(ui_kit::bold_text("PCBCraft").size(16.0).color(pal::TEXT));
    });
    ui.label(egui::RichText::new("Printed circuit board design").size(11.0).color(pal::WEAK));
    ui.add_space(14.0);
    let rows = [
        (StartPick::New, "New Project", "Choose templates and a stack-up"),
        (StartPick::Open, "Open Project…", "Find one on this computer"),
    ];
    let mut pick = None;
    for (which, title, hint) in rows {
        let selected = which == StartPick::New && new_page;
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, 3.0, pal::SEL);
            p.rect_stroke(rect.shrink(0.5), 3.0, Stroke::new(1.0_f32, pal::ACCENT), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(rect, 3.0, pal::HOVER);
        }
        let icon = Rect::from_min_size(rect.min + vec2(8.0, 12.0), vec2(20.0, 20.0));
        match which {
            StartPick::New => paint_new_icon(p, icon),
            StartPick::Open => ui_kit::paint_icon(p, icon, Icon::Folder),
        }
        p.text(rect.min + vec2(38.0, 12.0), Align2::LEFT_TOP, title, ui_kit::bold(13.5), pal::TEXT);
        p.text(rect.min + vec2(38.0, 28.0), Align2::LEFT_TOP, hint, FontId::proportional(11.0), pal::WEAK);
        if resp.clicked() {
            pick = Some(which);
        }
        ui.add_space(3.0);
    }
    pick
}

/// What a click on the Recent Projects table asks for.
enum RecentPick {
    Open(PathBuf),
    Remove(String),
    Missing(String),
}

/// The modification time of a file as "2026-11-17 14:32", or "—" when the file is not there.
fn modified_text(path: &str) -> String {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".into())
}

/// The Recent Projects page: a header with the search field, then the table of the projects matching it.
fn recent_page(ui: &mut egui::Ui, st: &mut StartState, list: &[String]) -> Option<RecentPick> {
    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Recent Projects").color(pal::TEXT));
        let w = 240.0;
        ui.add_space((ui.available_width() - w).max(0.0));
        ui.allocate_ui(vec2(w, 26.0), |ui| {
            ui_kit::search_field(ui, &mut st.search, "Filter by name or folder");
        });
    });
    ui.add_space(8.0);
    let query = st.search.trim().to_lowercase();
    let shown: Vec<String> = list.iter().filter(|p| recent_matches(p, &query)).cloned().collect();
    if shown.is_empty() {
        let h = ui.available_height();
        ui.vertical_centered(|ui| {
            ui.add_space((h / 2.0 - 36.0).max(0.0));
            if list.is_empty() {
                ui.label(egui::RichText::new("No recent projects yet").size(14.0).color(pal::WEAK));
                ui.label(egui::RichText::new("Create a new project, or open one from this computer.").color(pal::WEAK));
            } else {
                ui.label(
                    egui::RichText::new(format!("No project matches \"{}\"", st.search.trim()))
                        .size(14.0)
                        .color(pal::WEAK),
                );
            }
        });
        return None;
    }
    // The rows in the sort's order (a header click sorts by Name, Folder or Modified).
    let defs = [
        ColumnDef::new("name", "Name", true, 210.0),
        ColumnDef::new("folder", "Folder", true, 300.0),
        ColumnDef::new("modified", "Modified", true, 128.0),
        ColumnDef::new("remove", "", true, 26.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "start_recent", &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), "start_recent", &ids, shown.len(), &["name", "folder", "modified"], |i, k| {
        SortVal::Text(match k {
            "name" => Path::new(&shown[i]).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            "folder" => Path::new(&shown[i]).parent().map(|f| f.display().to_string()).unwrap_or_default(),
            _ => modified_text(&shown[i]),
        })
    });
    let shown: Vec<String> = view.order.iter().map(|&i| shown[i].clone()).collect();
    let mut sel = st.selected.as_ref().and_then(|s| shown.iter().position(|p| p == s));
    let mut pick: Option<RecentPick> = None;
    let h = ui.available_height();
    let mut cell = |ui: &mut egui::Ui, n: usize, col: usize, r: Rect, _selected: bool| {
        let path = shown[n].as_str();
        let exists = Path::new(path).exists();
        let p = ui.painter_at(r);
        let cy = r.center().y;
        match ids[col].as_str() {
            "name" => {
                // The name without its extension ("ProjectTest" for ProjectTest.PrjPcb).
                let name = Path::new(path)
                    .file_stem()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string());
                let icon = Rect::from_min_size(pos2(r.left() + 6.0, cy - 8.0), vec2(16.0, 16.0));
                ui_kit::paint_icon(&p, icon, Icon::Project);
                if !exists {
                    // A missing file keeps its icon, greyed out.
                    p.rect_filled(icon.expand(2.0), 0.0, Color32::from_rgba_unmultiplied(0x2e, 0x2e, 0x2e, 170));
                }
                let color = if exists { pal::TEXT } else { pal::WEAK };
                p.text(pos2(r.left() + 28.0, cy), Align2::LEFT_CENTER, name, FontId::proportional(13.0), color);
            }
            "folder" => {
                let folder = Path::new(path).parent().map(|f| f.display().to_string()).unwrap_or_default();
                let shown_folder = fit_path(ui, &folder, r.width() - 14.0);
                p.text(
                    pos2(r.left() + 6.0, cy),
                    Align2::LEFT_CENTER,
                    shown_folder,
                    FontId::proportional(12.5),
                    pal::WEAK,
                );
            }
            "modified" => {
                p.text(
                    pos2(r.left() + 6.0, cy),
                    Align2::LEFT_CENTER,
                    modified_text(path),
                    FontId::proportional(12.5),
                    pal::WEAK,
                );
            }
            _ => {
                // The X shows on a hovered row, and is highlighted under the pointer.
                let pointer = ui.ctx().pointer_hover_pos();
                let row_hot = pointer.is_some_and(|pos| ui.clip_rect().contains(pos) && (r.top()..r.bottom()).contains(&pos.y));
                if row_hot {
                    let on_x = pointer.is_some_and(|pos| r.contains(pos));
                    if on_x {
                        p.rect_filled(r.shrink(3.0), 2.0, Color32::from_white_alpha(30));
                    }
                    ui_kit::paint_icon(&p, Rect::from_center_size(r.center(), vec2(10.0, 10.0)), Icon::Close);
                }
            }
        }
    };
    let mut on_row = |n: usize, resp: &egui::Response| {
        let path = &shown[n];
        let exists = Path::new(path).exists();
        let x_rect = Rect::from_min_max(pos2(resp.rect.right() - 26.0, resp.rect.top()), resp.rect.right_bottom());
        let hint = if exists {
            path.clone()
        } else {
            format!("{path}\nThe file is not there any more. Remove it from the list with X.")
        };
        resp.clone().on_hover_text(hint);
        if resp.clicked() {
            let on_x = resp.interact_pointer_pos().is_some_and(|pos| x_rect.contains(pos));
            pick = Some(if on_x {
                RecentPick::Remove(path.clone())
            } else if exists {
                RecentPick::Open(PathBuf::from(path))
            } else {
                RecentPick::Missing(path.clone())
            });
        }
    };
    let mut clicked: Option<usize> = None;
    let table = view.apply(Table::new("start_recent", &[]).height(h).columns(&mut saved.set, &defs), &mut clicked);
    let changed = table.show(ui, shown.len(), &mut sel, &mut cell, &mut on_row);
    view.finish(ui.ctx(), "start_recent", clicked);
    saved.end(ui);
    if changed {
        st.selected = sel.and_then(|i| shown.get(i).cloned());
    }
    pick
}

impl WorkbenchApp {
    /// The Open window. Returns whether it stays open.
    pub(super) fn start_page_ui(&mut self, ctx: &egui::Context, st: &mut StartState) -> bool {
        let shot = self.shot_path.is_some();
        let list = self.prefs.recent_projects.clone();
        let new_page = st.new.is_some();
        let mut keep = true;
        let mut start: Option<StartPick> = None;
        let mut pick: Option<RecentPick> = None;
        let (mut create, mut back) = (false, false);
        DlgWin::new("Open", shot)
            .size([860.0, 560.0])
            .min_size([760.0, 460.0])
            .embedded_size([860.0, 560.0])
            .show(ctx, |ui| {
                let body_h = (ui.available_height() - 44.0).max(200.0);
                ui.horizontal_top(|ui| {
                    egui::Frame::default().fill(pal::TITLE).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        // The frame inherits the horizontal layout of its parent: the column is stacked top-down.
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(200.0);
                            ui.set_height(body_h - 20.0);
                            start = left_column(ui, new_page);
                        });
                    });
                    ui.add_space(14.0);
                    let w = (ui.available_width() - 14.0).max(300.0);
                    ui.allocate_ui_with_layout(vec2(w, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.add_space(10.0);
                        if new_page {
                            if let Some(form) = st.new.as_deref_mut() {
                                back = self.new_project_page_ui(ui, form);
                            }
                        } else {
                            pick = recent_page(ui, st, &list);
                        }
                    });
                });
                let labels: &[&str] = if new_page { &["Create", "Cancel"] } else { &["Cancel"] };
                match ui_kit::dialog_labels(ui, labels) {
                    Some(0) if new_page => create = true,
                    Some(_) => keep = false,
                    None => {}
                }
            });
        if back {
            st.new = None;
        }
        if create {
            if let Some(form) = st.new.as_deref_mut() {
                match self.create_new_project(form) {
                    Ok(()) => keep = false,
                    Err(e) => form.error = Some(e),
                }
            }
        }
        match pick {
            Some(RecentPick::Open(path)) => {
                self.open_from(path);
                return false;
            }
            Some(RecentPick::Remove(path)) => {
                self.forget_recent_project(&path);
            }
            Some(RecentPick::Missing(path)) => self.status = format!("Not found: {path}"),
            None => {}
        }
        match start {
            Some(StartPick::New) => {
                if st.new.is_none() {
                    st.new = Some(Box::new(NewProjectForm::new(&self.ws, &self.lib.dir, &self.prefs)));
                }
            }
            Some(StartPick::Open) => {
                // A file dialog of the system picks the project; it opens like any other.
                let picked = rfd::FileDialog::new()
                    .set_title("Open a project")
                    .set_directory(&self.prefs.workspace_dir)
                    .add_filter("Projects", &PROJECT_EXTS)
                    .pick_file();
                if let Some(p) = picked {
                    self.open_from(p);
                    return false;
                }
            }
            None => {}
        }
        keep
    }

    /// Opens the Open window: on Recent Projects, or on the New Project page (File > New > Project).
    pub(super) fn open_start_page(&mut self, new_page: bool) {
        let new = new_page.then(|| Box::new(NewProjectForm::new(&self.ws, &self.lib.dir, &self.prefs)));
        self.dialog = Some(Dialog::StartPage(StartState { new, ..Default::default() }));
    }

    /// Takes a project out of the recent lists (the Open window's X and the MCP tool). Saves the prefs
    /// when something was removed.
    pub(super) fn forget_recent_project(&mut self, path: &str) -> bool {
        let a = forget_recent(&mut self.prefs.recent_projects, path);
        let b = forget_recent(&mut self.prefs.recent_groups, path);
        if (a || b) && self.shot_path.is_none() {
            self.prefs.save();
        }
        a || b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_puts_new_first_without_copies_and_keeps_20() {
        let mut list: Vec<String> = vec![];
        note_recent(&mut list, "/a/One.PrjPcb");
        note_recent(&mut list, "/a/Two.PrjPcb");
        note_recent(&mut list, "/a/One.PrjPcb");
        assert_eq!(list, vec!["/a/One.PrjPcb", "/a/Two.PrjPcb"]);
        for i in 0..30 {
            note_recent(&mut list, &format!("/p/{i}.DsnWrk"));
        }
        assert_eq!(list.len(), RECENT_MAX);
        assert_eq!(list[0], "/p/29.DsnWrk");
        assert_eq!(list.iter().filter(|p| p.as_str() == "/p/29.DsnWrk").count(), 1);
    }

    #[test]
    fn forget_removes_only_that_path() {
        let mut list: Vec<String> = vec!["/a/One.PrjPcb".into(), "/a/Two.PrjPcb".into()];
        assert!(forget_recent(&mut list, "/a/One.PrjPcb"));
        assert_eq!(list, vec!["/a/Two.PrjPcb"]);
        assert!(!forget_recent(&mut list, "/a/One.PrjPcb"));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn search_matches_the_name_and_the_path_ignoring_case() {
        let amp = "/Users/me/Boards/Amp/Amplifier.PrjPcb";
        assert!(recent_matches(amp, ""), "an empty search shows all");
        assert!(recent_matches(amp, "amplif"), "by name");
        assert!(recent_matches(amp, "boards"), "by folder");
        assert!(recent_matches(amp, &"AMP".to_lowercase()));
        assert!(!recent_matches(amp, "sensor"));
        assert!(!recent_matches("/a/b.PrjPcb", "prj"), "the extension is not the name");
    }

    #[test]
    fn missing_path_does_not_exist() {
        let missing = std::env::temp_dir().join("pcbcraft-no-such-dir-u9").join("Gone.PrjPcb");
        assert!(!Path::new(&missing).exists());
    }

    #[test]
    fn left_ellipsis_keeps_the_end() {
        assert_eq!(left_ellipsis("/a/b.PrjPcb", 20), "/a/b.PrjPcb");
        assert_eq!(left_ellipsis("/a/bc/Board.PrjPcb", 9), "…rd.PrjPcb");
        assert_eq!(left_ellipsis("héllo", 3), "…llo");
    }

    #[test]
    fn empty_start_has_no_project() {
        assert!(empty_workspace().projects.is_empty());
    }

    #[test]
    fn the_temp_folder_is_recognised() {
        let scratch = std::env::temp_dir().join("pcbcraft-recent-test").join("Board.PrjPcb");
        assert!(in_temp_dir(&scratch), "a file in the temp folder");
        assert!(!in_temp_dir(Path::new("/Users/me/Boards/Amp/Amplifier.PrjPcb")));
    }

    /// Recent entries of a single-project group name its project file; a two-project group stays; a
    /// repeated entry is kept once.
    #[test]
    fn recent_groups_with_one_project_are_listed_by_the_project_file() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-recent-map-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let board = dir.join("Board");
        std::fs::create_dir_all(&board).unwrap();
        std::fs::write(board.join("Board.PrjPcb"), b"{}").unwrap();
        let single = dir.join("ProjectTest.DsnWrk");
        std::fs::write(&single, r#"{"layout":"project-files","projects":[{"file":"Board/Board.PrjPcb"}]}"#).unwrap();
        let two = dir.join("Two.DsnWrk");
        std::fs::write(
            &two,
            r#"{"layout":"project-files","projects":[{"file":"Board/Board.PrjPcb"},{"file":"Gone/Gone.PrjPcb"}]}"#,
        )
        .unwrap();
        let mut list = vec![
            single.display().to_string(),
            board.join("Board.PrjPcb").display().to_string(),
            two.display().to_string(),
        ];
        assert!(tidy_recent(&mut list));
        assert_eq!(
            list,
            vec![board.join("Board.PrjPcb").display().to_string(), two.display().to_string()],
            "the single-project group is replaced by its project file, once"
        );
        assert!(!tidy_recent(&mut list), "a tidy list does not change again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
