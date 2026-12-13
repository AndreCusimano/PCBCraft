//! File > Import and File > Export KiCad entries: the path dialogs and the runs
//! behind them. Importing a KiCad project adds it to the workspace and opens its root sheet; exports
//! write a folder; library imports merge into the general component library.

use super::*;
use crate::interop::kicad::{export, fp, project as kproject, sym};
use crate::project::template::{check_project_name, project_names};
use std::path::Path;

/// What a KiCad path dialog does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum KicadOp {
    ImportProject,
    ImportSymLib,
    ImportFpLib,
    ExportProject,
    ExportLib,
}

impl KicadOp {
    pub(super) fn title(self) -> &'static str {
        match self {
            KicadOp::ImportProject => "Import KiCad Project",
            KicadOp::ImportSymLib => "Import KiCad Symbol Library",
            KicadOp::ImportFpLib => "Import KiCad Footprint Library",
            KicadOp::ExportProject => "Export KiCad Project",
            KicadOp::ExportLib => "Export KiCad Library",
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            KicadOp::ImportProject => "KiCad project file (.kicad_pro) or its folder:",
            KicadOp::ImportSymLib => "Symbol library file (.kicad_sym):",
            KicadOp::ImportFpLib => "Footprint library folder (.pretty) or one footprint file (.kicad_mod):",
            KicadOp::ExportProject => "Folder to write the KiCad project into:",
            KicadOp::ExportLib => "Folder to write the KiCad library into:",
        }
    }

    pub(super) fn button(self) -> &'static str {
        match self {
            KicadOp::ImportProject | KicadOp::ImportSymLib | KicadOp::ImportFpLib => "Import",
            KicadOp::ExportProject | KicadOp::ExportLib => "Export",
        }
    }

    /// Opens the system picker for this op's path and returns the chosen path, or None when cancelled.
    /// The picker starts in `browse_start(current)`. An import of a project folder that holds exactly
    /// one `.kicad_pro` returns that file instead of the folder.
    pub(super) fn browse(self, current: &str) -> Option<String> {
        let title = match self {
            KicadOp::ImportProject => "Choose the KiCad project folder",
            KicadOp::ImportSymLib => "Choose the KiCad symbol library",
            KicadOp::ImportFpLib => "Choose the .pretty footprint folder",
            KicadOp::ExportProject | KicadOp::ExportLib => "Choose the export folder",
        };
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = browse_start(current) {
            dialog = dialog.set_directory(dir);
        }
        match self {
            KicadOp::ImportSymLib => dialog
                .add_filter("KiCad symbol library", &["kicad_sym"])
                .pick_file()
                .map(|p| p.display().to_string()),
            KicadOp::ImportProject => {
                let folder = dialog.pick_folder()?;
                let chosen = sole_project_file(&folder).unwrap_or(folder);
                Some(chosen.display().to_string())
            }
            KicadOp::ImportFpLib | KicadOp::ExportProject | KicadOp::ExportLib => dialog.pick_folder().map(|p| p.display().to_string()),
        }
    }
}

/// The folder a path dialog's browser starts in: `current` itself when it is an existing directory,
/// otherwise its nearest existing ancestor. None when the text is empty (nothing to start from).
pub(super) fn browse_start(current: &str) -> Option<PathBuf> {
    let text = current.trim();
    if text.is_empty() {
        return None;
    }
    let path = PathBuf::from(text);
    if path.is_dir() {
        return Some(path);
    }
    let mut cur: &Path = &path;
    loop {
        let parent: &Path = match cur.parent() {
            Some(p) if p.as_os_str().is_empty() => Path::new("."),
            Some(p) => p,
            None => return None,
        };
        if parent.is_dir() {
            return Some(parent.to_path_buf());
        }
        cur = parent;
    }
}

/// The single `.kicad_pro` file directly inside `dir`, if there is exactly one.
fn sole_project_file(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut found = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("kicad_pro")));
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    Some(first)
}

/// The `.kicad_mod` files a footprint import reads: a `.pretty` folder (all of its files) or one file.
/// Each is (name, text); the name is the file stem.
fn read_footprint_files(path: &Path) -> Result<Vec<(String, String)>, String> {
    let mut paths = if path.is_dir() {
        let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
        let mut v: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("kicad_mod")))
            .collect();
        v.sort();
        v
    } else {
        vec![path.to_path_buf()]
    };
    if paths.is_empty() {
        return Err("no .kicad_mod files there".into());
    }
    let mut out = vec![];
    for p in paths.drain(..) {
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        out.push((name, text));
    }
    Ok(out)
}

impl WorkbenchApp {
    /// Opens the path dialog of a KiCad import or export, with a sensible default path.
    pub(super) fn kicad_dialog(&mut self, op: KicadOp) {
        // Imports start in the Document Path; a project's export goes to its outputs folder; a library export
        // (no project) goes to the Document Path.
        let base = PathBuf::from(&self.prefs.workspace_dir);
        let path = match op {
            KicadOp::ExportProject => {
                let pi = self.active_project();
                self.outjob_folder(pi)
                    .join("KiCad")
                    .join(super::actions::project_stem(&self.ws.projects[pi].name))
            }
            KicadOp::ExportLib => base.join("KiCad").join(export::LIBRARY_NAME),
            _ => base,
        };
        self.dialog = Some(Dialog::KicadPath {
            op,
            path: path.display().to_string(),
        });
    }

    /// Runs the import or export of a dialog with the path typed into it.
    pub(super) fn kicad_run(&mut self, op: KicadOp, path: PathBuf) {
        match op {
            KicadOp::ImportProject => self.kicad_open_import_wizard(&path),
            KicadOp::ImportSymLib => self.kicad_import_sym(&path),
            KicadOp::ImportFpLib => self.kicad_import_fp(&path),
            KicadOp::ExportProject => self.kicad_export_project(&path),
            KicadOp::ExportLib => self.kicad_export_lib(&path),
        }
    }

    /// Imports a `.kicad_pro` project at once, without the review. The project gets the importer's name and the
    /// workspace folder.
    pub(super) fn kicad_import_project(&mut self, path: &Path) {
        self.kicad_import_project_to(path, None);
    }

    /// Imports a `.kicad_pro` project at once under the destination `dest` (name, folder) when given, as the
    /// wizard's "Import without review" does. Returns true when the project was added.
    pub(super) fn kicad_import_project_to(&mut self, path: &Path, dest: Option<(&str, &str)>) -> bool {
        let shown = path.display().to_string();
        let mut imp = match kproject::import(path, &mut self.ws.next_id) {
            Ok(imp) => imp,
            Err(e) => {
                self.kicad_error(format!("Could not import {shown}: {e}"));
                return false;
            }
        };
        if let Some((name, folder)) = dest {
            match check_project_name(&project_names(&self.ws), name) {
                Ok(full) => {
                    imp.value.name = full;
                    imp.value.folder = folder.trim().to_string();
                }
                Err(e) => {
                    self.kicad_error(format!("Could not import {shown}: {e}"));
                    return false;
                }
            }
        }
        self.add_imported_project(imp.value, &imp.warnings, &shown);
        true
    }

    /// Adds an imported project to the workspace, opens its root sheet and reports it (the plain import and the
    /// wizard's Import both end here). `shown_path` is the file the project came from, for the report.
    pub(super) fn add_imported_project(&mut self, project: Project, warnings: &[String], shown_path: &str) {
        let name = project.name.clone();
        let root = project.docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.id);
        let ids: Vec<u64> = project.docs.iter().map(|d| d.id).collect();
        let count = ids.len();
        self.ws.projects.push(project);
        self.ws.assign_uids();
        crate::netlist::net_numbers::assign_all(&mut self.ws);
        let pi = self.ws.projects.len() - 1;
        for id in ids {
            self.state(id).modified = true;
        }
        self.expanded.insert(format!("p{pi}"));
        self.expanded.insert(format!("p{pi}/src"));
        if let Some(id) = root {
            self.open_doc(id);
        }
        self.kicad_report(format!("Imported KiCad project {name} from {shown_path} ({count} documents)"), warnings);
    }

    /// Imports a `.kicad_sym` library into the general component library (same names are replaced).
    pub(super) fn kicad_import_sym(&mut self, path: &Path) {
        let shown = path.display().to_string();
        let read = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| sym::read_lib(&t));
        match read {
            Ok(imp) => {
                let n = imp.value.len();
                for def in imp.value {
                    match self.lib.symbols.iter().position(|s| s.name == def.name) {
                        Some(i) => self.lib.symbols[i] = def,
                        None => self.lib.symbols.push(def),
                    }
                }
                if let Err(e) = self.lib.save() {
                    self.kicad_error(format!("Imported symbols could not be saved: {e}"));
                }
                self.kicad_report(format!("Imported {n} symbols from {shown} into the library"), &imp.warnings);
            }
            Err(e) => self.kicad_error(format!("Could not import {shown}: {e}")),
        }
    }

    /// Imports a `.pretty` folder (or one `.kicad_mod`) into the general component library.
    pub(super) fn kicad_import_fp(&mut self, path: &Path) {
        let shown = path.display().to_string();
        let files = match read_footprint_files(path) {
            Ok(f) => f,
            Err(e) => return self.kicad_error(format!("Could not import {shown}: {e}")),
        };
        let mut warnings = vec![];
        let mut n = 0;
        for (name, text) in files {
            match fp::read(&text, &name) {
                Ok(imp) => {
                    warnings.extend(imp.warnings);
                    let def = imp.value;
                    n += 1;
                    match self.lib.footprints.iter().position(|f| f.name == def.name) {
                        Some(i) => self.lib.footprints[i] = def,
                        None => self.lib.footprints.push(def),
                    }
                }
                Err(e) => warnings.push(format!("{name}: {e}")),
            }
        }
        if let Err(e) = self.lib.save() {
            self.kicad_error(format!("Imported footprints could not be saved: {e}"));
        }
        self.kicad_report(format!("Imported {n} footprints from {shown} into the library"), &warnings);
    }

    /// Exports the active project as a KiCad project folder.
    pub(super) fn kicad_export_project(&mut self, dir: &Path) {
        let pi = self.active_project();
        let shown = dir.display().to_string();
        match kproject::export(&self.ws.projects[pi], dir) {
            Ok(out) => self.kicad_report(format!("Exported KiCad project to {shown} ({} files)", out.value.len()), &out.warnings),
            Err(e) => self.kicad_error(format!("Could not export to {shown}: {e}")),
        }
    }

    /// Exports the general component library's saved symbols and footprints as a KiCad library.
    pub(super) fn kicad_export_lib(&mut self, dir: &Path) {
        let shown = dir.display().to_string();
        match export::export_library(export::LIBRARY_NAME, &self.lib.symbols, &self.lib.footprints, dir) {
            Ok(out) => self.kicad_report(
                format!(
                    "Exported {} symbols and {} footprints to {shown} (built-in parts are not included)",
                    self.lib.symbols.len(),
                    self.lib.footprints.len()
                ),
                &out.warnings,
            ),
            Err(e) => self.kicad_error(format!("Could not export to {shown}: {e}")),
        }
    }

    /// The result of a KiCad run: an info line, then one warning line per skipped item.
    pub(super) fn kicad_report(&mut self, text: String, warnings: &[String]) {
        let doc = self.ws.name.clone();
        self.add_message(MsgClass::Info, &doc, "KiCad", text.clone(), None);
        for w in warnings {
            self.add_message(MsgClass::Warning, &doc, "KiCad", w.clone(), None);
        }
        self.status = text;
        self.show_messages();
    }

    pub(super) fn kicad_error(&mut self, text: String) {
        let doc = self.ws.name.clone();
        self.add_message(MsgClass::Error, &doc, "KiCad", text.clone(), None);
        self.status = text;
        self.show_messages();
    }
}

#[cfg(test)]
mod browse_tests {
    use super::browse_start;

    #[test]
    fn browse_start_picks_the_nearest_existing_folder() {
        let root = std::env::temp_dir().join(format!("pcbcraft-browse-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("proj");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("board.kicad_sym");
        std::fs::write(&file, "").unwrap();

        // An existing folder starts in itself.
        assert_eq!(browse_start(&sub.display().to_string()), Some(sub.clone()));
        // An existing file starts in its folder.
        assert_eq!(browse_start(&file.display().to_string()), Some(sub.clone()));
        // A missing path starts in its nearest existing ancestor.
        let missing = sub.join("x").join("y.kicad_pro");
        assert_eq!(browse_start(&missing.display().to_string()), Some(sub.clone()));
        // Empty text has nothing to start from.
        assert_eq!(browse_start("   "), None);
        // Surrounding spaces are trimmed.
        assert_eq!(browse_start(&format!("  {}  ", sub.display())), Some(sub.clone()));

        let _ = std::fs::remove_dir_all(&root);
    }
}
