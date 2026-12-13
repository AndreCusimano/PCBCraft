//! Component lookup chain: project library → general libraries → built-ins.
//!
//! The `*_in` functions take the project library directly (`None` = the project has none), so a caller
//! that is mutating a board of the project can clone the library first and keep the borrow simple.
//! The project-based functions are thin wrappers.

use crate::library::{LibComponent, Library};
use crate::model::{DocKind, Document, FootprintDef, Project, ProjectLibrary, SymbolDef, Workspace};

/// The project's own library document, if it has one.
pub fn project_library(project: &Project) -> Option<&ProjectLibrary> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Library(l) => Some(&**l),
        _ => None,
    })
}

/// Id of the project's library document, if it has one.
pub fn project_library_doc(project: &Project) -> Option<u64> {
    project.docs.iter().find(|d| matches!(d.kind, DocKind::Library(_))).map(|d| d.id)
}

/// The project that holds document `doc_id`.
pub fn project_of_doc(ws: &Workspace, doc_id: u64) -> Option<&Project> {
    ws.projects.iter().find(|p| p.docs.iter().any(|d: &Document| d.id == doc_id))
}

/// Project library of the project holding document `doc_id` (`None` when there is none).
pub fn plib_of_doc(ws: &Workspace, doc_id: u64) -> Option<&ProjectLibrary> {
    project_of_doc(ws, doc_id).and_then(project_library)
}

/// A component by name: the project library first, then the general library (`lib`, which already
/// falls back to the built-ins). Every placement, ECO and update path uses this.
pub fn component(project: Option<&Project>, lib: &Library, name: &str) -> Option<LibComponent> {
    component_in(project.and_then(project_library), Some(lib), name)
}

/// A symbol definition by name, same order.
pub fn symbol(project: Option<&Project>, lib: &Library, name: &str) -> Option<SymbolDef> {
    symbol_in(project.and_then(project_library), Some(lib), name)
}

/// A footprint definition by name, same order.
pub fn footprint(project: Option<&Project>, lib: &Library, name: &str) -> Option<FootprintDef> {
    footprint_in(project.and_then(project_library), Some(lib), name)
}

/// As `component`, from the project library `plib` and the general library `lib` (both optional).
pub fn component_in(plib: Option<&ProjectLibrary>, lib: Option<&Library>, name: &str) -> Option<LibComponent> {
    plib.and_then(|l| l.components.iter().find(|c| c.name.eq_ignore_ascii_case(name.trim())).cloned())
        .or_else(|| lib.and_then(|l| l.component(name).cloned()))
}

/// As `symbol`, from `plib` then `lib`.
pub fn symbol_in(plib: Option<&ProjectLibrary>, lib: Option<&Library>, name: &str) -> Option<SymbolDef> {
    plib.and_then(|l| l.symbols.iter().find(|s| s.name == name).cloned())
        .or_else(|| lib.and_then(|l| l.symbol(name)))
}

/// As `footprint`, from `plib` then `lib`.
pub fn footprint_in(plib: Option<&ProjectLibrary>, lib: Option<&Library>, name: &str) -> Option<FootprintDef> {
    plib.and_then(|l| l.footprints.iter().find(|f| f.name == name).cloned()).or_else(|| {
        // A general library's copy goes into a board or a project library, which has no library folder of its
        // own: its `${LIB}` model references are made absolute here (`library_models::anchor_lib_refs`).
        lib.and_then(|l| l.footprint(name)).map(|mut d| {
            if let Some(l) = lib {
                crate::library_models::anchor_lib_refs(&mut d, &l.dir);
            }
            d
        })
    })
}

/// Every component the lookup chain offers, project ones first; a general component whose name the
/// project library already has is left out (the project's version wins).
pub fn components_in(plib: Option<&ProjectLibrary>, lib: Option<&Library>) -> Vec<LibComponent> {
    let mut out: Vec<LibComponent> = plib.map(|l| l.components.clone()).unwrap_or_default();
    if let Some(lib) = lib {
        for c in &lib.items {
            if !out.iter().any(|o| o.name.eq_ignore_ascii_case(&c.name)) {
                out.push(c.clone());
            }
        }
    }
    out
}

/// The symbol name for `s` (case-insensitive): a project symbol first, then `Library::symbol_from_name`.
pub fn symbol_name_in(plib: Option<&ProjectLibrary>, lib: &Library, s: &str) -> Option<String> {
    let l = s.trim().to_ascii_lowercase();
    plib.and_then(|p| p.symbols.iter().find(|d| d.name.to_ascii_lowercase() == l))
        .map(|d| d.name.clone())
        .or_else(|| lib.symbol_from_name(s))
}

/// The footprint name for `s` (case-insensitive): a project footprint first, then `Library::footprint_from_name`.
pub fn footprint_name_in(plib: Option<&ProjectLibrary>, lib: &Library, s: &str) -> Option<String> {
    let l = s.trim().to_ascii_lowercase();
    plib.and_then(|p| p.footprints.iter().find(|d| d.name.to_ascii_lowercase() == l))
        .map(|d| d.name.clone())
        .or_else(|| lib.footprint_from_name(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::builtin_components;
    use crate::model::{builtin_footprint, builtin_symbol, demo_workspace};
    use std::path::PathBuf;

    fn general() -> Library {
        Library {
            dir: PathBuf::new(),
            items: builtin_components(),
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    /// A project whose library shadows "RES_10K_0603" (value "PJ"), the "Resistor" symbol and adds "PJ-FP".
    fn project_with_shadow() -> Project {
        let mut p = Project::new("P.PrjPcb".into());
        let mut plib = ProjectLibrary::default();
        let mut c = builtin_components().into_iter().find(|c| c.name == "RES_10K_0603").unwrap();
        c.value = "PJ".into();
        plib.components.push(c);
        let mut sym = builtin_symbol("Resistor").unwrap();
        sym.description = "project resistor".into();
        plib.symbols.push(sym);
        let mut fp = builtin_footprint("RES-0603").unwrap();
        fp.name = "PJ-FP".into();
        plib.footprints.push(fp);
        p.docs.push(Document {
            id: 7,
            name: "Lib.PrjLib".into(),
            kind: DocKind::Library(Box::new(plib)),
        });
        p
    }

    #[test]
    fn lookup_prefers_the_project_library() {
        let lib = general();
        let p = project_with_shadow();
        assert_eq!(component(Some(&p), &lib, "RES_10K_0603").unwrap().value, "PJ");
        assert_eq!(
            component(None, &lib, "RES_10K_0603").unwrap().value,
            "10k",
            "no project: general library as before"
        );
        assert_eq!(symbol(Some(&p), &lib, "Resistor").unwrap().description, "project resistor");
        assert_eq!(
            symbol(None, &lib, "Resistor").unwrap().description,
            builtin_symbol("Resistor").unwrap().description
        );
        assert_eq!(footprint(Some(&p), &lib, "PJ-FP").unwrap().name, "PJ-FP");
        assert!(footprint(Some(&p), &lib, "NOPE").is_none());
        // Names the project lacks fall through to the general library and the built-ins.
        assert_eq!(footprint(Some(&p), &lib, "DIP-8").unwrap().name, "DIP-8");
        assert_eq!(component(Some(&p), &lib, "LED_RED_0805").unwrap().value, "LED RED");
        // Name resolution: project first, case-insensitive; general names still work.
        assert_eq!(footprint_name_in(project_library(&p), &lib, "pj-fp").as_deref(), Some("PJ-FP"));
        assert_eq!(footprint_name_in(project_library(&p), &lib, "res0603").as_deref(), Some("RES-0603"));
        // components_in lists the project's version once, first.
        let all = components_in(project_library(&p), Some(&lib));
        assert_eq!(all.iter().filter(|c| c.name == "RES_10K_0603").count(), 1);
        assert_eq!(all.iter().find(|c| c.name == "RES_10K_0603").unwrap().value, "PJ");
        assert_eq!(all[0].name, "RES_10K_0603");
    }

    #[test]
    fn plib_of_doc_finds_the_project_of_a_document() {
        let mut ws = demo_workspace();
        ws.projects.push(project_with_shadow());
        assert!(plib_of_doc(&ws, 7).is_some());
        let sheet_id = ws.projects[0].docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).unwrap().id;
        assert!(plib_of_doc(&ws, sheet_id).is_none());
    }
}
