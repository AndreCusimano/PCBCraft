//! Saving, opening and exporting: save/open, CSV and BOM/pick-and-place exports, screenshots.

use super::*;

pub(super) fn save_png(path: &Path, img: &egui::ColorImage) -> Result<(), String> {
    let [w, h] = img.size;
    let mut buf = Vec::with_capacity(w * h * 4);
    for p in &img.pixels {
        buf.extend_from_slice(&p.to_srgba_unmultiplied());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    image::save_buffer(path, &buf, w as u32, h as u32, image::ColorType::Rgba8).map_err(|e| e.to_string())
}

/// Bill of materials lines of a project with its current variant applied.
pub(super) fn bom_rows(project: &Project, lib: &Library) -> Vec<crate::output::bom::BomLine> {
    crate::output::bom::bom_with_lib(project, project.current_variant_def(), Some(lib))
}

impl WorkbenchApp {
    pub(super) fn default_path(&self) -> PathBuf {
        PathBuf::from(&self.prefs.workspace_dir).join("Project Group 1.DsnWrk")
    }

    /// Where Save As suggests: a single project goes to its own `<Name>/<Name>.PrjPcb`, a group to the
    /// group file (`default_path`).
    pub(super) fn default_save_path(&self) -> PathBuf {
        let saved = crate::project::files::saved_projects(&self.ws);
        if let [pi] = saved[..] {
            let stem = crate::project::files::safe_name(project_stem(&self.ws.projects[pi].name), "Project");
            return PathBuf::from(&self.prefs.workspace_dir).join(&stem).join(format!("{stem}.PrjPcb"));
        }
        self.default_path()
    }

    /// Puts a saved or opened file first in the recent list. A scratch file in the system temp folder (a
    /// test or a screenshot run) is never recorded.
    pub(super) fn remember_group(&mut self, path: &Path) {
        if super::start_page::in_temp_dir(path) {
            return;
        }
        let s = path.display().to_string();
        self.prefs.recent_groups.retain(|p| *p != s);
        self.prefs.recent_groups.insert(0, s.clone());
        self.prefs.recent_groups.truncate(8);
        super::start_page::note_recent(&mut self.prefs.recent_projects, &s);
        super::start_page::tidy_recent(&mut self.prefs.recent_projects);
        if self.shot_path.is_none() {
            self.prefs.save();
        }
    }

    pub(super) fn export_csv(&mut self, file_suffix: &str, csv: String, source: &str) {
        let pi = self.active_project();
        let pname = self.ws.projects[pi].name.clone();
        // The project's outputs folder (Generated in its folder; the Document Path when it has none)
        let base = self.outjob_folder(pi);
        let path = base.join(format!("{}-{file_suffix}.csv", stem(&pname)));
        let result = std::fs::create_dir_all(&base).and_then(|_| std::fs::write(&path, csv));
        match result {
            Ok(()) => {
                self.status = format!("Exported {}", path.display());
                self.add_message(MsgClass::Info, &pname, source, format!("Exported {}", path.display()), None);
            }
            Err(e) => self.add_message(MsgClass::Error, &pname, source, format!("Could not export: {e}"), None),
        }
        self.show_messages();
    }

    /// File > Export Project (zip)...: the active project's folder (project file, documents, Generated
    /// outputs; no backups) as one zip archive. The archive holds the files as they are on disk, so the
    /// project must be saved first.
    pub(super) fn export_project_zip(&mut self) {
        let pi = self.active_project();
        let project = &self.ws.projects[pi];
        let name = project.name.clone();
        let source = "Export";
        let Some(dir) = self.project_dir_on_disk(pi) else {
            self.add_message(
                MsgClass::Error,
                &name,
                source,
                "Save the project first: the archive is made from its folder.".into(),
                None,
            );
            self.show_messages();
            return;
        };
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Project".into());
        let Some(file) = rfd::FileDialog::new()
            .set_title("Export project")
            .set_directory(dir.parent().unwrap_or(&dir))
            .set_file_name(format!("{stem}.zip"))
            .add_filter("Zip archive", &["zip"])
            .save_file()
        else {
            return;
        };
        let result = crate::project::files::project_export_entries(&dir).and_then(|entries| {
            let count = entries.len();
            std::fs::write(&file, crate::util::zip::write(&entries))
                .map(|_| count)
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(count) => {
                self.status = format!("Exported {count} files to {}", file.display());
                self.add_message(MsgClass::Info, &name, source, format!("Exported {count} files to {}", file.display()), None);
            }
            Err(e) => self.add_message(MsgClass::Error, &name, source, format!("Could not export the project: {e}"), None),
        }
        self.show_messages();
    }

    pub(super) fn bom_export(&mut self) {
        let pi = self.active_project();
        let csv = crate::output::bom::bom_csv(&bom_rows(&self.ws.projects[pi], &self.lib));
        self.export_csv("BOM", csv, "BOM");
    }

    pub(super) fn open_bom(&mut self) {
        let pi = self.active_project();
        match self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Bom)).map(|d| d.id) {
            Some(id) => self.open_doc(id),
            None => {
                self.add_doc(pi, NewKind::Bom);
            }
        }
    }

    /// Saves in the project-files layout (`project::files`): the group file, one folder per project and
    /// the modified documents. A save to another file writes every document. The old single file is never
    /// overwritten: its first save writes the layout next to it.
    pub(super) fn save_layout_at(&mut self, path: PathBuf, copy: bool) -> Result<(PathBuf, crate::project::files::SaveReport), String> {
        self.ws.format = WORKSPACE_FORMAT;
        let target = crate::project::files::layout_path(&path, crate::project::files::saved_projects(&self.ws).len());
        let force = copy || self.ws_path.as_deref() != Some(target.as_path());
        let states = &self.states;
        let modified = |id: u64| states.get(&id).is_some_and(|s| s.modified);
        let report = crate::project::files::save_layout(&target, &self.ws, &modified, force)?;
        Ok((target, report))
    }

    /// What a successful save changes in the app: the documents are clean and the file is the open one.
    pub(super) fn after_save(&mut self, target: PathBuf, copy: bool) {
        let shown = target.display().to_string();
        if copy {
            self.status = format!("Saved a copy as {shown}");
            return;
        }
        for st in self.states.values_mut() {
            st.modified = false;
        }
        self.status = format!("Saved {shown}");
        // The saved files hold the work now: the History copies of this workspace are deleted.
        if let Some(stem) = target.file_stem().and_then(|s| s.to_str()).map(str::to_string) {
            let dir = self.backup_folder_for(Some(&target));
            super::backup::delete_history(&dir, &stem);
        }
        self.saved_state = super::backup::saved_state(&self.ws);
        self.remember_group(&target);
        self.ws_path = Some(target);
    }

    pub(super) fn save_to(&mut self, path: PathBuf, copy: bool) {
        match self.save_layout_at(path.clone(), copy) {
            Ok((target, _report)) => self.after_save(target, copy),
            Err(e) => {
                let ws_name = self.ws.name.clone();
                let shown = path.display().to_string();
                self.add_message(MsgClass::Error, &ws_name, "Files", format!("Could not save {shown}: {e}"), None);
                self.show_messages();
            }
        }
    }

    /// Opens a project group, a single project, or an old single-file workspace (`project::files::load_any`).
    /// A group that holds one project is opened as that project's `.PrjPcb` (the file is then the one the
    /// recent list and the next save use). Missing documents are skipped and listed in the Messages panel.
    /// Returns whether the workspace was opened.
    pub(super) fn open_from(&mut self, path: PathBuf) -> bool {
        // A KiCad project is imported next to the open documents, not in place of them.
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("kicad_pro")) {
            self.kicad_import_project(&path);
            return false;
        }
        let shown = path.display().to_string();
        match crate::project::files::load_any(&path) {
            Ok(loaded) => {
                let opened = crate::project::files::single_project_file(&path).unwrap_or_else(|| path.clone());
                self.ws = loaded.ws;
                self.states.clear();
                self.tabs.clear();
                self.recent_docs.clear();
                self.active = None;
                self.expanded = (0..self.ws.projects.len()).flat_map(|i| [format!("p{i}"), format!("p{i}/src")]).collect();
                self.status = format!("Opened {}", opened.display());
                if !loaded.messages.is_empty() {
                    let ws_name = self.ws.name.clone();
                    for m in loaded.messages {
                        self.add_message(MsgClass::Warning, &ws_name, "Files", m, None);
                    }
                    self.show_messages();
                }
                if opened != path {
                    // The group entry of the recent list is replaced by the project file.
                    let s = path.display().to_string();
                    self.prefs.recent_projects.retain(|p| *p != s);
                    self.prefs.recent_groups.retain(|p| *p != s);
                }
                self.saved_state = super::backup::saved_state(&self.ws);
                self.remember_group(&opened);
                self.ws_path = Some(opened);
                true
            }
            Err(e) => {
                let ws_name = self.ws.name.clone();
                self.add_message(MsgClass::Error, &ws_name, "Files", format!("Could not open {shown}: {e}"), None);
                self.show_messages();
                false
            }
        }
    }

    /// Clean exit: when nothing is unsaved (no modified document, and the workspace is the one last saved or
    /// opened), the History copies of the open workspace and the app's `.bak` copies next to its files are
    /// deleted. Anything else (unsaved changes, a crash, a screenshot run) keeps every copy.
    pub(super) fn clean_exit(&self) {
        if self.shot_path.is_some() {
            return;
        }
        let Some(path) = self.ws_path.clone() else { return };
        let unsaved = self.states.values().any(|s| s.modified) || self.saved_state.is_none() || self.saved_state != super::backup::saved_state(&self.ws);
        if unsaved {
            return;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else {
            return;
        };
        let dir = self.backup_folder_for(Some(&path));
        super::backup::clean_exit_cleanup(&self.ws, &path, &dir, &stem);
    }

    pub(super) fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot_path.clone() else { return };
        self.frame += 1;
        ctx.request_repaint();
        let resend = self.shot_sent_at.is_some_and(|f| self.frame - f > 90);
        // Models still being read on worker threads are waited for (at most 20 s) so the picture shows them.
        let waiting = self.frame >= 120
            && (crate::mesh3d::model_paths::models_pending() || self.states.values().any(|s| !s.pcb.asm.loading.is_empty()))
            && self.shot_wait.get_or_insert_with(std::time::Instant::now).elapsed() < std::time::Duration::from_secs(20);
        if (self.frame >= 120 && self.shot_sent_at.is_none() && !waiting) || resend {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Screenshot(egui::UserData::default()));
            self.shot_sent_at = Some(self.frame);
        }
        let img = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, viewport_id, .. } if *viewport_id == egui::ViewportId::ROOT => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = img {
            if let Err(e) = save_png(&path, &img) {
                eprintln!("could not save screenshot: {e}");
            }
            self.quitting = true;
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::backup::{backup_file_name, list_backups};
    use super::*;
    use std::fs;

    /// A fresh folder under the system temp dir for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-files-app-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stamp(n: u32) -> String {
        format!("20261111-1010{n:02}000")
    }

    /// Saves the demo workspace as a group of two projects into a fresh folder, with a History folder of
    /// copies (of its stem and of another one) and a `.bak` copy. Returns (folder, group file).
    fn saved_group(name: &str) -> (PathBuf, PathBuf) {
        let dir = scratch(name);
        let group = dir.join("Group.DsnWrk");
        crate::project::files::save_layout(&group, &demo_workspace(), &|_| true, true).unwrap();
        let history = dir.join("History");
        fs::create_dir_all(&history).unwrap();
        for n in 1..=2 {
            fs::write(history.join(backup_file_name("Group", &stamp(n))), b"{}").unwrap();
        }
        fs::write(history.join(backup_file_name("Other", &stamp(1))), b"{}").unwrap();
        fs::write(dir.join("DemoBoard").join("DemoBoard.PrjPcb.bak"), b"old").unwrap();
        (dir, group)
    }

    /// Rewrites a group file so that it names only its first project (an older single-project group).
    fn make_single_group(group: &Path) {
        let mut v: serde_json::Value = serde_json::from_str(&fs::read_to_string(group).unwrap()).unwrap();
        let first = v["projects"][0].clone();
        v["projects"] = serde_json::json!([first]);
        fs::write(group, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }

    fn history_names(dir: &Path) -> Vec<String> {
        list_backups(&dir.join("History"), "Group")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn saving_deletes_the_history_copies_of_the_workspace() {
        let dir = scratch("save-history");
        let mut app = WorkbenchApp::new_headless_demo();
        let first = app.ws.projects.remove(0);
        app.ws.projects = vec![first];
        let history = dir.join("Amp").join("History");
        fs::create_dir_all(&history).unwrap();
        for n in 1..=3 {
            fs::write(history.join(backup_file_name("Amp", &stamp(n))), b"{}").unwrap();
        }
        fs::write(history.join(backup_file_name("Other", &stamp(1))), b"{}").unwrap();

        app.save_to(dir.join("Amp.DsnWrk"), false);
        assert!(dir.join("Amp").join("Amp.PrjPcb").is_file(), "one project saves as its project file");
        assert!(!dir.join("Amp.DsnWrk").exists(), "no group file for one project");
        assert!(
            list_backups(&history, "Amp").is_empty(),
            "the autosave copies of the saved workspace are deleted"
        );
        assert!(history.join(backup_file_name("Other", &stamp(1))).exists(), "other workspaces' copies stay");
        assert_eq!(app.ws_path, Some(dir.join("Amp").join("Amp.PrjPcb")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clean_exit_removes_the_copies_of_the_open_workspace() {
        let (dir, group) = saved_group("clean-exit-app");
        let mut app = WorkbenchApp::new_headless_demo();
        assert!(app.open_from(group.clone()));
        app.clean_exit();
        assert!(history_names(&dir).is_empty(), "{:?}", history_names(&dir));
        assert!(
            dir.join("History").join(backup_file_name("Other", &stamp(1))).exists(),
            "another workspace's copy stays"
        );
        assert!(!dir.join("DemoBoard").join("DemoBoard.PrjPcb.bak").exists());
        assert!(group.is_file(), "the saved files stay");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_exit_with_unsaved_changes_keeps_every_copy() {
        // A modified document.
        let (dir, group) = saved_group("exit-modified");
        let mut app = WorkbenchApp::new_headless_demo();
        assert!(app.open_from(group.clone()));
        let id = app.ws.projects[0].docs[0].id;
        app.state(id).modified = true;
        app.clean_exit();
        assert_eq!(history_names(&dir).len(), 2, "{:?}", history_names(&dir));
        assert!(dir.join("DemoBoard").join("DemoBoard.PrjPcb.bak").exists());
        let _ = fs::remove_dir_all(&dir);

        // A change that no document flag shows (a project name).
        let (dir, group) = saved_group("exit-unflagged");
        let mut app = WorkbenchApp::new_headless_demo();
        assert!(app.open_from(group.clone()));
        app.ws.projects[1].name = "Renamed.PrjPcb".into();
        app.clean_exit();
        assert_eq!(history_names(&dir).len(), 2);
        assert!(dir.join("DemoBoard").join("DemoBoard.PrjPcb.bak").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_saved_state_nothing_is_deleted() {
        let (dir, group) = saved_group("never-opened");
        let mut app = WorkbenchApp::new_headless_demo();
        // Nothing was opened or saved in this run: the app has no saved state, so nothing is deleted.
        app.ws_path = Some(group.clone());
        app.clean_exit();
        assert_eq!(history_names(&dir).len(), 2);
        assert!(app.saved_state.is_none());
        // Even with a matching saved state, a screenshot run deletes nothing.
        app.saved_state = super::super::backup::saved_state(&app.ws);
        app.shot_path = Some(dir.join("shot.png"));
        app.clean_exit();
        assert_eq!(history_names(&dir).len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_single_project_group_opens_as_its_project_file_and_resaves_as_one() {
        let (dir, group) = saved_group("old-single-open");
        make_single_group(&group);
        let group_bytes = fs::read(&group).unwrap();
        let mut app = WorkbenchApp::new_headless_demo();
        assert!(app.open_from(group.clone()));
        let prj = dir.join("Sensor_V2").join("Sensor_V2.PrjPcb");
        assert_eq!(app.ws_path, Some(prj.clone()), "opened through the project file");
        assert_eq!(app.ws.projects.len(), 1);

        app.save_to(prj.clone(), false);
        assert_eq!(app.ws_path, Some(prj.clone()));
        assert_eq!(fs::read(&group).unwrap(), group_bytes, "the group file is not written again");
        assert!(!dir.join("Group.DsnWrk.bak").exists(), "no group file is written");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_suggests_one_project_in_its_own_folder() {
        let dir = scratch("save-suggest");
        let mut app = WorkbenchApp::new_headless_demo();
        app.prefs.workspace_dir = dir.display().to_string();
        let first = app.ws.projects.remove(0);
        app.ws.projects = vec![first];
        let stem = app.ws.projects[0].name.trim_end_matches(".PrjPcb").to_string();
        assert_eq!(app.default_save_path(), dir.join(&stem).join(format!("{stem}.PrjPcb")));
        app.ws.projects.push(Project::new("Second.PrjPcb".into()));
        assert_eq!(app.default_save_path(), dir.join("Project Group 1.DsnWrk"));
    }
}
