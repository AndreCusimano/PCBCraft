//! Autosave and backups: a timed copy of the workspace while a document is modified (History
//! folder, pruned to the newest N), a `.bak` of the previous file on every save, a message on start when
//! a backup is newer than the opened file, and the restore path used by `restore_backup`.
//! Every write is atomic (temp file, then rename).
//! Backups are always whole-workspace JSON copies (`.dws`), also when the project is saved as project
//! files: `open_from` reads them like the old single file, and `restore_backup` marks every
//! document modified so the next save writes them.

use super::*;
use std::io;
use std::time::{Duration, Instant};

/// Extension of backup copies (the same as the project group file).
pub(super) const BACKUP_EXT: &str = "dws";
/// Length of a stamp written by `stamp_now` ("%Y%m%d-%H%M%S%3f").
const STAMP_LEN: usize = 18;

fn stamp_now() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S%3f").to_string()
}

/// "<stem>-<stamp>.dws": the stamps sort by time, so names sort by time too.
pub(super) fn backup_file_name(stem: &str, stamp: &str) -> String {
    format!("{stem}-{stamp}.{BACKUP_EXT}")
}

/// The stamp of `name` when it is a backup copy of `stem` (None for any other file).
fn stamp_of<'a>(name: &'a str, stem: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(stem)?.strip_prefix('-')?.strip_suffix(&format!(".{BACKUP_EXT}"))?;
    (rest.len() == STAMP_LEN && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-')).then_some(rest)
}

/// Backup copies of `stem` in `dir`, oldest first.
pub(super) fn list_backups(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| stamp_of(n, stem).is_some()))
        .collect();
    v.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    v
}

/// Deletes the oldest backup copies of `stem` so that the `keep` newest remain (at least one).
/// Returns how many files were deleted. Other files in `dir` are never touched.
pub(super) fn prune_backups(dir: &Path, stem: &str, keep: usize) -> io::Result<usize> {
    let all = list_backups(dir, stem);
    let extra = all.len().saturating_sub(keep.max(1));
    for p in &all[..extra] {
        std::fs::remove_file(p)?;
    }
    Ok(extra)
}

/// After a save the History copies of the workspace are no longer needed: they are deleted (only the copies
/// named `stem`). Returns how many were deleted.
pub(super) fn delete_history(dir: &Path, stem: &str) -> usize {
    list_backups(dir, stem).iter().filter(|p| std::fs::remove_file(p).is_ok()).count()
}

/// Clean exit (nothing unsaved): deletes the History copies of `stem` in `history`, and the app's `.bak`
/// copies next to the files saved at `path` (`project::files::app_backup_files`). The History folder is
/// removed when it is then empty. Other files are never touched. Returns the deleted files.
pub(super) fn clean_exit_cleanup(ws: &Workspace, path: &Path, history: &Path, stem: &str) -> Vec<PathBuf> {
    let mut removed = vec![];
    for p in list_backups(history, stem).into_iter().chain(crate::project::files::app_backup_files(ws, path)) {
        if std::fs::remove_file(&p).is_ok() {
            removed.push(p);
        }
    }
    let _ = std::fs::remove_dir(history);
    removed
}

/// The workspace as the saved files hold it (the hidden Library Items project left out), as a JSON value
/// (its maps compare regardless of their order). A clean exit compares it with the state at the last save or
/// open: a difference is an unsaved change.
pub(super) fn saved_state(ws: &Workspace) -> Option<serde_json::Value> {
    let mut saved = ws.clone();
    saved.projects.retain(|p| !crate::project::store_ops::is_library_items(p));
    saved.format = WORKSPACE_FORMAT;
    serde_json::to_value(&saved).ok()
}

/// Writes `bytes` to `path` through a temp file next to it, then renames it over `path`. On failure the
/// temp file is removed, so no partial file is left behind.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let result = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Before a save replaces `path`, its current content is kept as "<name>.bak" (one copy, replaced each time).
#[cfg(test)]
pub(super) fn rotate_bak(path: &Path) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let bytes = std::fs::read(path)?;
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let mut bak_name = name.to_os_string();
    bak_name.push(".bak");
    write_atomic(&path.with_file_name(bak_name), &bytes)
}

impl WorkbenchApp {
    /// The folder of the backup copies: the preference, else "History" next to the project group file,
    /// else "History" in the config folder (the project group has never been saved).
    pub(super) fn backup_folder(&self) -> PathBuf {
        self.backup_folder_for(self.ws_path.as_deref())
    }

    /// `backup_folder` for the workspace saved at `path`.
    pub(super) fn backup_folder_for(&self, path: Option<&Path>) -> PathBuf {
        let custom = self.prefs.backup_dir.trim();
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
        match path.and_then(|p| p.parent()) {
            Some(dir) => dir.join("History"),
            None => config_dir().join("History"),
        }
    }

    /// The name the backup copies of this workspace start with: the project group file's name.
    pub(super) fn backup_stem(&self) -> String {
        self.ws_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "Unsaved".into())
    }

    /// Writes a backup copy of the whole workspace now, then prunes the old copies. Returns the new file.
    pub(super) fn write_backup(&mut self) -> Result<PathBuf, String> {
        let dir = self.backup_folder();
        let stem = self.backup_stem();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        self.ws.format = WORKSPACE_FORMAT;
        // the hidden Library Items project is not part of a backup (it is never saved)
        let mut saved = self.ws.clone();
        saved.projects.retain(|p| !crate::project::store_ops::is_library_items(p));
        let json = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        let path = dir.join(backup_file_name(&stem, &stamp_now()));
        write_atomic(&path, json.as_bytes()).map_err(|e| e.to_string())?;
        if let Err(e) = prune_backups(&dir, &stem, self.prefs.backup_copies as usize) {
            eprintln!("could not prune backups in {}: {e}", dir.display());
        }
        Ok(path)
    }

    /// Called every frame. A cheap time check; when the interval has passed and a document is modified,
    /// writes a backup. eframe only draws frames on input, so the next check is requested from the
    /// event loop as well. Never runs in --screenshot mode.
    pub(super) fn autosave_tick(&mut self, ctx: &egui::Context) {
        if self.shot_path.is_some() || !self.prefs.autosave {
            return;
        }
        let interval = Duration::from_secs(60 * self.prefs.autosave_minutes.max(1) as u64);
        let elapsed = self.autosave_at.elapsed();
        if elapsed < interval {
            ctx.request_repaint_after(interval - elapsed);
            return;
        }
        self.autosave_at = Instant::now();
        if self.states.values().any(|s| s.modified) {
            if let Err(e) = self.write_backup() {
                let ws_name = self.ws.name.clone();
                self.add_message(MsgClass::Error, &ws_name, "Backup", format!("Autosave failed: {e}"), None);
                self.show_messages();
            }
        }
        ctx.request_repaint_after(interval);
    }

    /// On start: when a backup of the opened project group is newer than that file, Messages says so.
    /// Restoring is done with the `restore_backup` tool.
    pub(super) fn offer_newer_backup(&mut self) {
        let Some(file) = self.ws_path.clone() else {
            return;
        };
        let Some(opened) = std::fs::metadata(&file).and_then(|m| m.modified()).ok() else {
            return;
        };
        let dir = self.backup_folder();
        let stem = self.backup_stem();
        let newest = list_backups(&dir, &stem).pop();
        let newer = newest.filter(|b| std::fs::metadata(b).and_then(|m| m.modified()).is_ok_and(|t| t > opened));
        if let Some(b) = newer {
            let ws_name = self.ws.name.clone();
            let text = format!(
                "A backup newer than {} exists: {}. Load it with the restore_backup tool (MCP) if the last changes are missing.",
                file.display(),
                b.display()
            );
            self.add_message(MsgClass::Warning, &ws_name, "Backup", text, None);
            self.show_messages();
        }
    }

    /// Loads backup copy `path` (one of `list_backups`) through the open path. The project group keeps its
    /// own file, so Save writes back to it; the backup leaves the recent list, and every document is marked
    /// modified because it differs from the file. Needs `confirm` when a document has unsaved changes.
    pub(super) fn restore_backup(&mut self, path: PathBuf, confirm: bool) -> Result<(), String> {
        let dir = self.backup_folder();
        let stem = self.backup_stem();
        let canon = |p: &Path| std::fs::canonicalize(p).ok();
        let wanted = canon(&path).ok_or_else(|| format!("No such file: {}", path.display()))?;
        if !list_backups(&dir, &stem).iter().filter_map(|b| canon(b)).any(|b| b == wanted) {
            return Err(format!("{} is not a backup copy of this project group in {}", path.display(), dir.display()));
        }
        if self.states.values().any(|s| s.modified) && !confirm {
            return Err("Documents have unsaved changes that would be replaced: pass confirm true to restore anyway".into());
        }
        let original = self.ws_path.clone();
        if !self.open_from(path.clone()) {
            return Err(format!("Could not read {} (see Messages)", path.display()));
        }
        self.ws_path = original;
        let shown = path.display().to_string();
        self.prefs.recent_groups.retain(|p| *p != shown);
        if self.shot_path.is_none() {
            self.prefs.save();
        }
        let ids: Vec<u64> = self.ws.projects.iter().flat_map(|p| p.docs.iter().map(|d| d.id)).collect();
        for id in ids {
            self.state(id).modified = true;
        }
        self.status = format!("Restored {shown}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system temp dir for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-backup-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stamp(n: u32) -> String {
        format!("20261111-1010{n:02}000")
    }

    #[test]
    fn prune_keeps_the_newest_n_copies() {
        let dir = scratch("prune");
        for n in 0..8 {
            write_atomic(&dir.join(backup_file_name("Group", &stamp(n))), b"{}").unwrap();
        }
        // Another project group's copies and unrelated files are not counted or deleted.
        write_atomic(&dir.join(backup_file_name("Other", &stamp(0))), b"{}").unwrap();
        write_atomic(&dir.join("notes.txt"), b"x").unwrap();
        assert_eq!(prune_backups(&dir, "Group", 5).unwrap(), 3);
        let left: Vec<String> = list_backups(&dir, "Group")
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let want: Vec<String> = (3..8).map(|n| backup_file_name("Group", &stamp(n))).collect();
        assert_eq!(left, want, "the five newest remain");
        assert!(dir.join(backup_file_name("Other", &stamp(0))).exists());
        assert!(dir.join("notes.txt").exists());
        assert_eq!(prune_backups(&dir, "Group", 5).unwrap(), 0, "a second prune has nothing to do");
        assert_eq!(prune_backups(&dir, "Group", 0).unwrap(), 4, "zero is treated as one copy");
        assert_eq!(list_backups(&dir, "Group").len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_that_only_look_like_backups_are_ignored() {
        assert!(stamp_of("Group-20261111-101000000.dws", "Group").is_some());
        assert!(stamp_of("Group-B-20261111-101000000.dws", "Group").is_none(), "another stem with a dash");
        assert!(stamp_of("Group-20261111-101000000.dws.tmp", "Group").is_none(), "temp files");
        assert!(stamp_of("Group-20261111-101000000.dws.bak", "Group").is_none(), "rotated .bak copies");
        assert!(stamp_of("Group-short.dws", "Group").is_none());
    }

    #[test]
    fn atomic_write_leaves_only_the_target() {
        let dir = scratch("atomic");
        let target = dir.join("Group.dws");
        write_atomic(&target, b"first").unwrap();
        write_atomic(&target, b"second").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second");
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["Group.dws".to_string()], "no temp file is left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_atomic_write_removes_its_temp_file() {
        let dir = scratch("atomic-fail");
        // The target's folder does not exist, so the temp file cannot be created.
        assert!(write_atomic(&dir.join("missing").join("Group.dws"), b"x").is_err());
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.is_empty(), "nothing is left in the folder: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotate_bak_keeps_the_previous_content() {
        let dir = scratch("bak");
        let target = dir.join("Group.dws");
        assert!(rotate_bak(&target).is_ok(), "no previous file, nothing to keep");
        assert!(!dir.join("Group.dws.bak").exists());
        write_atomic(&target, b"old").unwrap();
        rotate_bak(&target).unwrap();
        write_atomic(&target, b"new").unwrap();
        assert_eq!(std::fs::read(dir.join("Group.dws.bak")).unwrap(), b"old");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A saved group with two projects, and a History folder next to it with copies of its stem and of
    /// another group. Returns (folder, group file, History folder).
    fn saved_group_with_history(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = scratch(name);
        let group = dir.join("Group.DsnWrk");
        crate::project::files::save_layout(&group, &crate::model::demo_workspace(), &|_| true, true).unwrap();
        let history = dir.join("History");
        std::fs::create_dir_all(&history).unwrap();
        for n in 1..=2 {
            write_atomic(&history.join(backup_file_name("Group", &stamp(n))), b"{}").unwrap();
        }
        write_atomic(&history.join(backup_file_name("Other", &stamp(1))), b"{}").unwrap();
        (dir, group, history)
    }

    #[test]
    fn delete_history_removes_only_the_copies_of_its_workspace() {
        let (dir, _group, history) = saved_group_with_history("delete-history");
        assert_eq!(delete_history(&history, "Group"), 2);
        assert!(list_backups(&history, "Group").is_empty());
        assert!(history.join(backup_file_name("Other", &stamp(1))).exists(), "another workspace's copy stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_exit_removes_bak_and_history_but_not_unrelated_files() {
        let (dir, group, history) = saved_group_with_history("clean-exit");
        let ws = crate::model::demo_workspace();
        let demo = dir.join("DemoBoard");
        let bak = [
            demo.join("DemoBoard.PrjPcb.bak"),
            demo.join("Libs").join("BOM.BomDoc.bak"),
            dir.join("Group.DsnWrk.bak"),
        ];
        let unrelated = [
            demo.join("notes.txt"),
            demo.join("Libs").join("readme.bak"),
            demo.join("Generated").join("BOM.csv"),
        ];
        for f in bak.iter().chain(unrelated.iter()) {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"x").unwrap();
        }
        let removed = clean_exit_cleanup(&ws, &group, &history, "Group");
        assert_eq!(removed.len(), 5, "two history copies and three .bak copies: {removed:?}");
        for f in &bak {
            assert!(!f.exists(), "{} is deleted", f.display());
        }
        for f in &unrelated {
            assert!(f.exists(), "{} is not ours and stays", f.display());
        }
        assert!(history.join(backup_file_name("Other", &stamp(1))).exists(), "the other workspace's copy stays");
        assert!(group.is_file() && demo.join("DemoBoard.PrjPcb").is_file(), "the saved files stay");
        assert!(demo.join("Source Documents").join("DemoBoard.PcbDoc").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_exit_removes_an_emptied_history_folder() {
        let dir = scratch("clean-history-empty");
        let group = dir.join("Group.DsnWrk");
        let ws = crate::model::demo_workspace();
        let history = dir.join("History");
        std::fs::create_dir_all(&history).unwrap();
        write_atomic(&history.join(backup_file_name("Group", &stamp(1))), b"{}").unwrap();
        clean_exit_cleanup(&ws, &group, &history, "Group");
        assert!(!history.exists(), "an empty History folder is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_state_ignores_the_hidden_library_project_and_sees_changes() {
        let mut ws = crate::model::demo_workspace();
        let before = saved_state(&ws);
        ws.projects
            .push(crate::model::Project::new(crate::project::store_ops::LIB_ITEMS_PROJECT.into()));
        assert_eq!(saved_state(&ws), before, "the hidden project is not part of the saved state");
        ws.projects[0].name = "Renamed.PrjPcb".into();
        assert_ne!(saved_state(&ws), before, "a change of the workspace is an unsaved change");
    }
}
