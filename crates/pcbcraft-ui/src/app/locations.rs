//! Where files are kept (Preferences > System > Default Locations).
//!
//! The projects folder (`prefs.workspace_dir`, "Projects folder" in Preferences) is where new projects are
//! created, Open starts, and a project with no folder of its own writes its files. A project's outputs (BOM,
//! pick-and-place, Gerbers, reports, exports) go to its "Generated" folder (`outputs_folder`).
//!
//! The system libraries folder (`prefs.library_dir`, "System libraries folder" in Preferences) holds the system data: one folder per component library, and in
//! each the templates, stack-ups, rule sets, output jobs and the other stores (`library_store::StoreKind`).
//!
//! The helpers are pure, so the rules are tested without the app.

use std::path::{Path, PathBuf};

/// The folder inside a project's folder that holds its generated outputs (BOM, pick-and-place, Gerbers,
/// reports, exports). It is the "Generated" folder of the project tree.
pub(crate) const PROJECT_OUTPUTS: &str = "Generated";

/// The outputs folder of earlier versions. A project folder that has it and no "Generated" keeps using it
/// (its files are never moved).
pub(crate) const LEGACY_OUTPUTS: &str = "Project Outputs";

/// The outputs folder of the project folder `dir`: "Generated", or "Project Outputs" when only that exists.
pub(crate) fn outputs_folder(dir: &Path) -> PathBuf {
    let legacy = dir.join(LEGACY_OUTPUTS);
    if !dir.join(PROJECT_OUTPUTS).exists() && legacy.is_dir() {
        legacy
    } else {
        dir.join(PROJECT_OUTPUTS)
    }
}

/// The folder a project's files go in: the folder it was created in, else the Document Path (a project
/// with no folder of its own, e.g. one made with an empty folder, or a project not saved yet).
pub(crate) fn project_folder(project_folder: &str, document_dir: &Path) -> PathBuf {
    match project_folder.trim() {
        "" => document_dir.to_path_buf(),
        f => PathBuf::from(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder under the system temp dir (never the person's Documents or settings).
    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pcbcraft-locations-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_project_without_a_folder_writes_into_the_document_path() {
        let docs = Path::new("/work/Documents");
        assert_eq!(project_folder("", docs), docs.to_path_buf(), "no folder: the Document Path");
        assert_eq!(project_folder("   ", docs), docs.to_path_buf(), "a blank folder counts as none");
        assert_eq!(
            project_folder(" /boards/amp ", docs),
            PathBuf::from("/boards/amp"),
            "the project's own folder wins"
        );
    }

    #[test]
    fn outputs_go_to_the_generated_folder_of_the_project() {
        let docs = Path::new("/work/Documents");
        assert_eq!(outputs_folder(&project_folder("/boards/amp", docs)), PathBuf::from("/boards/amp/Generated"));
        assert_eq!(
            outputs_folder(&project_folder("", docs)),
            PathBuf::from("/work/Documents/Generated"),
            "unsaved: Document Path"
        );
    }

    #[test]
    fn an_older_project_outputs_folder_is_kept_where_it_is() {
        let dir = scratch("outputs");
        assert_eq!(outputs_folder(&dir), dir.join("Generated"), "nothing there: the new name");
        std::fs::create_dir_all(dir.join("Project Outputs")).unwrap();
        assert_eq!(outputs_folder(&dir), dir.join("Project Outputs"), "only the old folder: it stays in use");
        std::fs::create_dir_all(dir.join("Generated")).unwrap();
        assert_eq!(outputs_folder(&dir), dir.join("Generated"), "once Generated exists it wins");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_stores_resolve_under_the_library_path() {
        use crate::project::library_store::StoreKind;
        let base = scratch("stores");
        let root = base.join("Libraries");
        let libs = crate::library_set::Libraries::open(root.clone(), true);
        let dir = libs.dir_of(&libs.active);
        assert!(dir.starts_with(&root), "the active library folder is inside the Library Path");
        for kind in [StoreKind::Templates, StoreKind::Stackups, StoreKind::Rules, StoreKind::Outputs] {
            assert!(
                crate::project::library_store::path(&dir, kind).starts_with(&root),
                "{kind:?} is kept under the Library Path"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
