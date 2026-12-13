//! Project library operations: the project's own component library document —
//! create it, "Make Project Library" (collect what the project's schematics and boards use), copy
//! components between it and the general library, remove entries, remove unused ones, and the
//! undo/redo history of its editor. Pure functions on the model; the view and the MCP tools call them.

use super::lookup;
use crate::library::{LibComponent, Library};
use crate::library_ops::{components_of_project, footprints_of_project, merge_into_library, symbols_of_project};
use crate::model::{DocKind, Document, FootprintDef, Project, ProjectLibrary, SymbolDef, Workspace};
use std::collections::{BTreeSet, HashSet};
use std::sync::{Mutex, OnceLock};

/// The three kinds of entry a project library holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibKind {
    Component,
    Symbol,
    Footprint,
}

impl LibKind {
    /// Parses "component" / "symbol" / "footprint" (also the plural forms).
    pub fn parse(s: &str) -> Option<LibKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "component" | "components" => Some(LibKind::Component),
            "symbol" | "symbols" => Some(LibKind::Symbol),
            "footprint" | "footprints" => Some(LibKind::Footprint),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LibKind::Component => "component",
            LibKind::Symbol => "symbol",
            LibKind::Footprint => "footprint",
        }
    }
}

/// Undo and redo history of one project library document (snapshots of its content).
#[derive(Clone, Debug, Default)]
pub struct LibHistory {
    pub undo: Vec<ProjectLibrary>,
    pub redo: Vec<ProjectLibrary>,
}

/// How many entries "Make Project Library" added, and how many it found already there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MakeCounts {
    pub components: usize,
    pub symbols: usize,
    pub footprints: usize,
    pub part_types: usize,
    pub kept: usize,
}

/// Id of project `pi`'s library document, creating an empty one ("ProjectLibN.PrjLib") when it has none.
pub fn ensure_doc(ws: &mut Workspace, pi: usize) -> u64 {
    if let Some(id) = lookup::project_library_doc(&ws.projects[pi]) {
        return id;
    }
    let id = ws.next_id;
    ws.next_id += 1;
    let project = &ws.projects[pi];
    let name = (1..)
        .map(|n| format!("ProjectLib{n}.PrjLib"))
        .find(|n| !project.docs.iter().any(|d| d.name == *n))
        .unwrap_or_default();
    ws.projects[pi].docs.push(Document {
        id,
        name,
        kind: DocKind::Library(Box::default()),
    });
    id
}

/// The project library of `project` as it would be after "Make Project Library": every symbol, footprint and
/// component the schematics and boards use, plus the symbols and footprints those components need, taken from
/// `lib` (general library, with the built-ins) when the project does not hold them.
pub fn collect(project: &Project, lib: &Library) -> ProjectLibrary {
    let symbols = symbols_of_project(project);
    let footprints = footprints_of_project(project);
    let components = components_of_project(project);
    let mut out = ProjectLibrary {
        components: vec![],
        symbols,
        footprints,
        part_types: vec![],
    };
    let types = crate::part_types::lib_types(lib);
    for c in &components {
        if let Some(t) = types
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&c.component_type))
            .filter(|_| !c.component_type.is_empty())
        {
            if !out.part_types.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) {
                out.part_types.push(t.clone());
            }
        }
        if let Some(s) = c.symbol.as_deref() {
            if !out.symbols.iter().any(|d| d.name == s) {
                if let Some(d) = lib.symbol(s) {
                    out.symbols.push(d);
                }
            }
        }
        for f in &c.footprints {
            if !out.footprints.iter().any(|d| d.name == *f) {
                if let Some(d) = lib.footprint(f) {
                    out.footprints.push(d);
                }
            }
        }
    }
    out.components = components;
    out
}

/// The model files of the footprints of project `pi`'s library are copied into `project_dir/Libs/3D Models` and
/// their references rewritten (`library_models::localize_project`), as one undo step. `lib_dir`: the general
/// library the footprints came from, for `${LIB}` references.
pub fn localize_models(
    ws: &mut Workspace,
    pi: usize,
    hist: &mut LibHistory,
    project_dir: &std::path::Path,
    lib_dir: Option<&std::path::Path>,
) -> Result<crate::library_models::Report, String> {
    let mut report = crate::library_models::Report::default();
    edit(ws, pi, hist, |plib| {
        report = crate::library_models::localize_project(&mut plib.footprints, project_dir, lib_dir)?;
        Ok(())
    })?;
    Ok(report)
}

/// Adds the entries of `src` that `dst` does not have yet (by name); `dst`'s own entries are kept.
pub fn merge_missing(dst: &mut ProjectLibrary, src: ProjectLibrary) -> MakeCounts {
    let mut n = MakeCounts::default();
    for c in src.components {
        if dst.components.iter().any(|x| x.name.eq_ignore_ascii_case(&c.name)) {
            n.kept += 1;
        } else {
            dst.components.push(c);
            n.components += 1;
        }
    }
    for s in src.symbols {
        if dst.symbols.iter().any(|x| x.name == s.name) {
            n.kept += 1;
        } else {
            dst.symbols.push(s);
            n.symbols += 1;
        }
    }
    for f in src.footprints {
        if dst.footprints.iter().any(|x| x.name == f.name) {
            n.kept += 1;
        } else {
            dst.footprints.push(f);
            n.footprints += 1;
        }
    }
    for t in src.part_types {
        if dst.part_types.iter().any(|x| x.name.eq_ignore_ascii_case(&t.name)) {
            n.kept += 1;
        } else {
            dst.part_types.push(t);
            n.part_types += 1;
        }
    }
    n
}

/// Runs `f` on a copy of project `pi`'s library document (creating the document first). The change is one
/// undo step in `hist`, and only when the content really changed. `f` failing leaves everything as it was.
pub fn edit<R>(ws: &mut Workspace, pi: usize, hist: &mut LibHistory, f: impl FnOnce(&mut ProjectLibrary) -> Result<R, String>) -> Result<R, String> {
    let id = ensure_doc(ws, pi);
    let doc = ws.projects[pi].docs.iter_mut().find(|d| d.id == id).ok_or("No project library")?;
    let DocKind::Library(lib) = &mut doc.kind else {
        return Err("Not a project library".into());
    };
    let before = (**lib).clone();
    let mut work = before.clone();
    let r = f(&mut work)?;
    if work != before {
        **lib = work;
        hist.undo.push(before);
        hist.redo.clear();
    }
    Ok(r)
}

/// Make Project Library: creates the library document if needed and adds what the project uses (existing
/// entries are kept). Returns the document id and the counts.
pub fn make(ws: &mut Workspace, pi: usize, lib: &Library, hist: &mut LibHistory) -> Result<(u64, MakeCounts), String> {
    let found = collect(&ws.projects[pi], lib);
    let id = ensure_doc(ws, pi);
    let counts = edit(ws, pi, hist, |dst| Ok(merge_missing(dst, found)))?;
    Ok((id, counts))
}

/// Copies a general-library entry into the project library (with the symbol and footprints a component
/// needs). Refuses when the project library already has an entry of that name.
pub fn copy_to_project(ws: &mut Workspace, pi: usize, lib: &Library, hist: &mut LibHistory, kind: LibKind, name: &str) -> Result<(), String> {
    let (comp, sym, fp, ty) = match kind {
        LibKind::Component => {
            let c = lib
                .component(name)
                .cloned()
                .ok_or_else(|| format!("No component called {name} in the general library"))?;
            let sym = c.symbol.as_deref().and_then(|s| lib.symbol(s));
            let fps: Vec<FootprintDef> = c.footprints.iter().filter_map(|f| lib.footprint(f)).collect();
            let ty = type_of(lib, &c);
            (Some(c), sym, fps, ty)
        }
        LibKind::Symbol => (None, Some(lib.symbol(name).ok_or_else(|| format!("No symbol called {name}"))?), vec![], None),
        LibKind::Footprint => (
            None,
            None,
            vec![lib.footprint(name).ok_or_else(|| format!("No footprint called {name}"))?],
            None,
        ),
    };
    edit(ws, pi, hist, |dst| {
        let taken = match kind {
            LibKind::Component => dst.components.iter().any(|c| c.name.eq_ignore_ascii_case(name)),
            LibKind::Symbol => dst.symbols.iter().any(|s| s.name == name),
            LibKind::Footprint => dst.footprints.iter().any(|f| f.name == name),
        };
        if taken {
            return Err(format!("The project library already has {} {name}", kind.label()));
        }
        merge_missing(
            dst,
            ProjectLibrary {
                components: comp.into_iter().collect(),
                symbols: sym.into_iter().collect(),
                footprints: fp,
                part_types: ty.into_iter().collect(),
            },
        );
        Ok(())
    })
}

/// The general library's template of component `c` (its `component_type`), when it has one.
fn type_of(lib: &Library, c: &LibComponent) -> Option<crate::part_types::PartType> {
    if c.component_type.is_empty() {
        return None;
    }
    crate::part_types::find(&crate::part_types::lib_types(lib), &c.component_type).cloned()
}

/// Placing a component from a general library copies it into the project library, with the symbol and the
/// footprints it uses, so the project carries everything it needs. Returns false (and copies nothing) when the
/// project library already has a component of that name.
pub fn adopt_component(ws: &mut Workspace, pi: usize, lib: &Library, hist: &mut LibHistory, name: &str) -> Result<bool, String> {
    let taken = lookup::project_library(&ws.projects[pi]).is_some_and(|p| p.components.iter().any(|c| c.name.eq_ignore_ascii_case(name)));
    if taken {
        return Ok(false);
    }
    copy_to_project(ws, pi, lib, hist, LibKind::Component, name)?;
    Ok(true)
}

/// The entries of a project library as (components, symbols, footprints, templates).
pub fn counts(plib: Option<&ProjectLibrary>) -> (usize, usize, usize, usize) {
    plib.map_or((0, 0, 0, 0), |p| (p.components.len(), p.symbols.len(), p.footprints.len(), p.part_types.len()))
}

/// The contents of a project library as a library that is never written to a folder (`Library::in_memory`): the
/// document editors draw and change it, and `store_library` copies the result back.
pub fn library_of(plib: Option<&ProjectLibrary>) -> Library {
    let p = plib.cloned().unwrap_or_default();
    Library::in_memory(p.components, p.symbols, p.footprints, p.part_types)
}

/// Whether the project library holds exactly the contents of `lib` (the editors compare before they draw: a
/// different project library was changed elsewhere and is read again).
pub fn same_as(lib: &Library, plib: Option<&ProjectLibrary>) -> bool {
    let empty = ProjectLibrary::default();
    let p = plib.unwrap_or(&empty);
    lib.items == p.components
        && lib.symbols == p.symbols
        && lib.footprints == p.footprints
        && lib.mem_types.as_deref().unwrap_or(&[]) == p.part_types.as_slice()
}

/// Writes the contents of `lib` (an in-memory project library, see `library_of`) into project `pi`'s library
/// document, creating it when needed. Returns the document's id, so the caller can mark it modified. Nothing is
/// written when the contents are the same.
pub fn store_library(ws: &mut Workspace, pi: usize, lib: &Library) -> u64 {
    let id = ensure_doc(ws, pi);
    if let Some(Document {
        kind: DocKind::Library(plib), ..
    }) = ws.projects[pi].docs.iter_mut().find(|d| d.id == id)
    {
        let next = ProjectLibrary {
            components: lib.items.clone(),
            symbols: lib.symbols.clone(),
            footprints: lib.footprints.clone(),
            part_types: lib.mem_types.clone().unwrap_or_default(),
        };
        if **plib != next {
            **plib = next;
        }
    }
    id
}

/// Update from General Library: every copy in project `pi`'s library whose name the general library has is
/// replaced by the general version (the component with its symbol, footprints and template, and the symbols,
/// footprints and templates of the same names). Entries the general library lacks are kept. Returns the number of
/// entries replaced; one undo step.
pub fn update_from_general(ws: &mut Workspace, pi: usize, lib: &Library, hist: &mut LibHistory) -> Result<usize, String> {
    let general = general_entries(lib);
    edit(ws, pi, hist, |dst| {
        let mut n = 0;
        for c in dst.components.iter_mut() {
            if let Some(g) = general.components.iter().find(|g| g.name.eq_ignore_ascii_case(&c.name)) {
                if *c != *g {
                    *c = g.clone();
                }
                n += 1;
            }
        }
        for s in dst.symbols.iter_mut() {
            if let Some(g) = general.symbols.iter().find(|g| g.name == s.name) {
                *s = g.clone();
                n += 1;
            }
        }
        for f in dst.footprints.iter_mut() {
            if let Some(g) = general.footprints.iter().find(|g| g.name == f.name) {
                *f = g.clone();
                n += 1;
            }
        }
        for t in dst.part_types.iter_mut() {
            if let Some(g) = general.part_types.iter().find(|g| g.name.eq_ignore_ascii_case(&t.name)) {
                *t = g.clone();
                n += 1;
            }
        }
        Ok(n)
    })
}

/// How many entries of project `pi`'s library `update_from_general` would replace (for its confirmation).
pub fn update_count(plib: Option<&ProjectLibrary>, lib: &Library) -> usize {
    let general = general_entries(lib);
    let Some(p) = plib else { return 0 };
    p.components
        .iter()
        .filter(|c| general.components.iter().any(|g| g.name.eq_ignore_ascii_case(&c.name)))
        .count()
        + p.symbols.iter().filter(|s| general.symbols.iter().any(|g| g.name == s.name)).count()
        + p.footprints.iter().filter(|f| general.footprints.iter().any(|g| g.name == f.name)).count()
        + p.part_types
            .iter()
            .filter(|t| general.part_types.iter().any(|g| g.name.eq_ignore_ascii_case(&t.name)))
            .count()
}

/// The general library's entries as one project library (its symbols and footprints: the saved ones only).
fn general_entries(lib: &Library) -> ProjectLibrary {
    ProjectLibrary {
        components: lib.items.clone(),
        symbols: lib.symbols.clone(),
        footprints: lib.footprints.clone(),
        part_types: crate::part_types::lib_types(lib),
    }
}

/// The names of the general library's components that the project's schematics and boards use and the project
/// library does not have yet: what Update PCB copies into the project before it places them.
pub fn missing_general(project: &Project, lib: &Library) -> Vec<String> {
    let plib = lookup::project_library(project);
    let mut out: Vec<String> = vec![];
    for c in components_of_project(project) {
        let have = plib.is_some_and(|p| p.components.iter().any(|x| x.name.eq_ignore_ascii_case(&c.name)));
        if !have && lib.component(&c.name).is_some() && !out.iter().any(|n| n.eq_ignore_ascii_case(&c.name)) {
            out.push(c.name.clone());
        }
    }
    out
}

/// Save to general library: copies a project-library entry (and the symbol / footprints a component
/// needs, from the project library or the general one) into `lib`, replacing an entry of the same name,
/// then saves the library file.
pub fn copy_to_general(ws: &Workspace, pi: usize, lib: &mut Library, kind: LibKind, name: &str) -> Result<(), String> {
    let plib = lookup::project_library(&ws.projects[pi]).ok_or("The project has no library document")?;
    let plib_some = Some(plib);
    let (comps, syms, fps) = match kind {
        LibKind::Component => {
            let c = plib
                .components
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
                .cloned()
                .ok_or_else(|| format!("No component called {name} in the project library"))?;
            let sym = c.symbol.as_deref().and_then(|s| lookup::symbol_in(plib_some, Some(lib), s));
            let fps: Vec<FootprintDef> = c.footprints.iter().filter_map(|f| lookup::footprint_in(plib_some, Some(lib), f)).collect();
            (vec![c], sym.into_iter().collect::<Vec<SymbolDef>>(), fps)
        }
        LibKind::Symbol => {
            let s = plib
                .symbols
                .iter()
                .find(|s| s.name == name)
                .cloned()
                .ok_or_else(|| format!("No symbol called {name} in the project library"))?;
            (vec![], vec![s], vec![])
        }
        LibKind::Footprint => {
            let f = plib
                .footprints
                .iter()
                .find(|f| f.name == name)
                .cloned()
                .ok_or_else(|| format!("No footprint called {name} in the project library"))?;
            (vec![], vec![], vec![f])
        }
    };
    merge_into_library(lib, syms, fps, comps, true);
    lib.save()
}

/// Removes one entry from the project library. A component only goes; a symbol or footprint still used by a
/// schematic or board keeps working there (those documents hold their own copies).
pub fn remove(ws: &mut Workspace, pi: usize, hist: &mut LibHistory, kind: LibKind, name: &str) -> Result<(), String> {
    edit(ws, pi, hist, |dst| {
        let before = dst.components.len() + dst.symbols.len() + dst.footprints.len();
        match kind {
            LibKind::Component => dst.components.retain(|c| !c.name.eq_ignore_ascii_case(name)),
            LibKind::Symbol => dst.symbols.retain(|s| s.name != name),
            LibKind::Footprint => dst.footprints.retain(|f| f.name != name),
        }
        if dst.components.len() + dst.symbols.len() + dst.footprints.len() == before {
            return Err(format!("The project library has no {} called {name}", kind.label()));
        }
        Ok(())
    })
}

/// Names used by the project's schematics and boards: (components, symbols, footprints). A component is
/// used when a part or board footprint names it; symbols and footprints when a part, a footprint or a
/// definition on a sheet or board names them, or a used component needs them.
fn used_names(project: &Project, plib: &ProjectLibrary) -> (HashSet<String>, HashSet<String>, HashSet<String>) {
    let (mut comps, mut syms, mut fps) = (HashSet::new(), HashSet::new(), HashSet::new());
    for doc in &project.docs {
        match &doc.kind {
            DocKind::Sheet(s) => {
                for p in &s.parts {
                    // A part without a component name is listed under "<symbol>_<value>" (see components_of_project).
                    let name = if p.component.trim().is_empty() {
                        format!("{}_{}", p.symbol, p.value)
                    } else {
                        p.component.clone()
                    };
                    comps.insert(name.to_ascii_lowercase());
                    syms.insert(p.symbol.clone());
                }
                syms.extend(s.symbols.keys().cloned());
            }
            DocKind::Pcb(b) => {
                for f in &b.footprints {
                    if !f.component.is_empty() {
                        comps.insert(f.component.to_ascii_lowercase());
                    }
                    fps.insert(f.footprint.clone());
                }
                fps.extend(b.fp_defs.keys().cloned());
            }
            _ => {}
        }
    }
    for c in plib.components.iter().filter(|c| comps.contains(&c.name.to_ascii_lowercase())) {
        syms.extend(c.symbol.iter().cloned());
        fps.extend(c.footprints.iter().cloned());
    }
    (comps, syms, fps)
}

/// Removes the project library entries that no schematic or board uses. Returns how many were removed.
pub fn remove_unused(ws: &mut Workspace, pi: usize, hist: &mut LibHistory) -> Result<usize, String> {
    let Some(plib) = lookup::project_library(&ws.projects[pi]).cloned() else {
        return Ok(0);
    };
    let (comps, syms, fps) = used_names(&ws.projects[pi], &plib);
    edit(ws, pi, hist, |dst| {
        let before = dst.components.len() + dst.symbols.len() + dst.footprints.len();
        dst.components.retain(|c| comps.contains(&c.name.to_ascii_lowercase()));
        dst.symbols.retain(|s| syms.contains(&s.name));
        dst.footprints.retain(|f| fps.contains(&f.name));
        Ok(before - (dst.components.len() + dst.symbols.len() + dst.footprints.len()))
    })
}

/// Undoes the last change of the project library document `doc` (its content is `cur`). Returns false when
/// there is nothing to undo.
pub fn undo(cur: &mut ProjectLibrary, hist: &mut LibHistory) -> bool {
    match hist.undo.pop() {
        Some(prev) => {
            hist.redo.push(std::mem::replace(cur, prev));
            true
        }
        None => false,
    }
}

/// Redoes the last undone change (see `undo`).
pub fn redo(cur: &mut ProjectLibrary, hist: &mut LibHistory) -> bool {
    match hist.redo.pop() {
        Some(next) => {
            hist.undo.push(std::mem::replace(cur, next));
            true
        }
        None => false,
    }
}

/// Load-time fill (the lookup chain at load): definitions a schematic or board uses but does not hold
/// (a part's symbol, a footprint's definition) come from the project library, before `ensure_defs` fills
/// in the built-ins. Entries the documents already hold are left alone.
pub fn fill_missing_defs(project: &mut Project) {
    let Some(plib) = lookup::project_library(project).cloned() else { return };
    for doc in &mut project.docs {
        match &mut doc.kind {
            DocKind::Sheet(s) => {
                let names: Vec<String> = s.parts.iter().map(|p| p.symbol.clone()).collect();
                for n in names {
                    if let Some(d) = plib.symbols.iter().find(|d| d.name == n) {
                        s.symbols.entry(n).or_insert_with(|| d.clone());
                    }
                }
            }
            DocKind::Pcb(b) => {
                let names: Vec<String> = b.footprints.iter().map(|f| f.footprint.clone()).collect();
                for n in names {
                    if let Some(d) = plib.footprints.iter().find(|d| d.name == n) {
                        b.fp_defs.entry(n).or_insert_with(|| d.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// Everything the lookup chain offers for placing: the project library's components, then the general
/// library's (see `lookup::components_in`).
pub fn chain_components(plib: Option<&ProjectLibrary>, lib: &Library) -> Vec<LibComponent> {
    lookup::components_in(plib, Some(lib))
}

/// A `&'static str` for a name given at run time (tool names of `SYMBOL_NAMES`/`FOOTPRINT_NAMES` style, used
/// by the placement tools). Each distinct name is leaked once.
pub fn static_name(s: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let names = NAMES.get_or_init(|| Mutex::new(HashSet::new()));
    let mut set = names.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&n) = set.get(s) {
        return n;
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    set.insert(leaked);
    leaked
}

/// Names of the project library's entries, sorted (for the view and tests).
pub fn entry_names(plib: &ProjectLibrary, kind: LibKind) -> BTreeSet<String> {
    match kind {
        LibKind::Component => plib.components.iter().map(|c| c.name.clone()).collect(),
        LibKind::Symbol => plib.symbols.iter().map(|s| s.name.clone()).collect(),
        LibKind::Footprint => plib.footprints.iter().map(|f| f.name.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;

    fn general() -> Library {
        Library {
            dir: Default::default(),
            items: crate::library::builtin_components(),
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    fn demo_index(ws: &Workspace) -> usize {
        ws.projects.iter().position(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    #[test]
    fn make_project_library_collects_the_demo_defs() {
        let mut ws = demo_workspace();
        let pi = demo_index(&ws);
        let lib = general();
        let mut hist = LibHistory::default();
        let project = ws.projects[pi].clone();
        let expect = collect(&project, &lib);
        assert!(!expect.symbols.is_empty() && !expect.footprints.is_empty() && !expect.components.is_empty());
        let (id, counts) = make(&mut ws, pi, &lib, &mut hist).unwrap();
        assert_eq!(counts.components, expect.components.len());
        assert_eq!(counts.symbols, expect.symbols.len());
        assert_eq!(counts.footprints, expect.footprints.len());
        assert_eq!(counts.kept, 0);
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert_eq!(plib.symbols, expect.symbols, "every symbol the schematics use is in the library");
        assert_eq!(plib.footprints, expect.footprints, "every footprint the boards use is in the library");
        assert_eq!(plib.components, expect.components);
        assert_eq!(lookup::project_library_doc(&ws.projects[pi]), Some(id));
        // Making it again keeps what is there and adds nothing.
        let (_, again) = make(&mut ws, pi, &lib, &mut hist).unwrap();
        assert_eq!((again.components, again.symbols, again.footprints), (0, 0, 0));
        assert_eq!(again.kept, expect.components.len() + expect.symbols.len() + expect.footprints.len());
        // One undo step for the first make (the second changed nothing) returns to an empty library.
        assert_eq!(hist.undo.len(), 1);
        let plib_mut = match &mut ws.projects[pi].docs.iter_mut().find(|d| d.id == id).unwrap().kind {
            DocKind::Library(l) => l,
            _ => unreachable!(),
        };
        assert!(undo(plib_mut, &mut hist));
        assert!(plib_mut.components.is_empty() && plib_mut.symbols.is_empty() && plib_mut.footprints.is_empty());
        assert!(redo(plib_mut, &mut hist));
        assert_eq!(plib_mut.components, expect.components);
    }

    #[test]
    fn copy_and_remove_round_trip() {
        let mut ws = demo_workspace();
        let pi = demo_index(&ws);
        let mut lib = general();
        let mut hist = LibHistory::default();
        copy_to_project(&mut ws, pi, &lib, &mut hist, LibKind::Component, "RES_10K_0603").unwrap();
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert!(plib.components.iter().any(|c| c.name == "RES_10K_0603"));
        assert!(plib.footprints.iter().any(|f| f.name == "RES-0603"), "its footprint comes too");
        assert!(
            copy_to_project(&mut ws, pi, &lib, &mut hist, LibKind::Component, "RES_10K_0603").is_err(),
            "no duplicates"
        );
        // Save to general library: a project-only component goes into the general library file.
        let mut edited = lookup::project_library(&ws.projects[pi]).unwrap().clone();
        edited.components[0].value = "10k edited".into();
        let id = lookup::project_library_doc(&ws.projects[pi]).unwrap();
        if let Some(d) = ws.projects[pi].docs.iter_mut().find(|d| d.id == id) {
            d.kind = DocKind::Library(Box::new(edited));
        }
        copy_to_general(&ws, pi, &mut lib, LibKind::Component, "RES_10K_0603").unwrap();
        assert_eq!(lib.component("RES_10K_0603").unwrap().value, "10k edited");
        // Remove takes it out of the project library and nothing else.
        remove(&mut ws, pi, &mut hist, LibKind::Component, "RES_10K_0603").unwrap();
        assert!(lookup::project_library(&ws.projects[pi]).unwrap().components.is_empty());
        assert!(remove(&mut ws, pi, &mut hist, LibKind::Component, "RES_10K_0603").is_err());
        assert_eq!(lib.component("RES_10K_0603").unwrap().value, "10k edited");
    }

    #[test]
    fn remove_unused_keeps_what_the_project_uses() {
        let mut ws = demo_workspace();
        let pi = demo_index(&ws);
        let lib = general();
        let mut hist = LibHistory::default();
        make(&mut ws, pi, &lib, &mut hist).unwrap();
        // Add an entry nothing uses.
        let mut junk = crate::model::builtin_footprint("DIP-8").unwrap();
        junk.name = "UNUSED-FP".into();
        edit(&mut ws, pi, &mut hist, |d| {
            d.footprints.push(junk);
            Ok(())
        })
        .unwrap();
        let removed = remove_unused(&mut ws, pi, &mut hist).unwrap();
        assert!(removed >= 1);
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert!(!plib.footprints.iter().any(|f| f.name == "UNUSED-FP"));
        let project = &ws.projects[pi];
        let expect = collect(project, &lib);
        assert_eq!(plib.components, expect.components, "used components stay");
        assert_eq!(plib.symbols, expect.symbols, "used symbols stay");
        assert_eq!(plib.footprints, expect.footprints, "used footprints stay");
    }

    #[test]
    fn fill_missing_defs_takes_project_definitions_first() {
        let mut ws = demo_workspace();
        let pi = demo_index(&ws);
        let lib = general();
        let mut hist = LibHistory::default();
        make(&mut ws, pi, &lib, &mut hist).unwrap();
        // A sheet that lost one of its symbol definitions gets it back from the project library.
        let project = &mut ws.projects[pi];
        let plib = lookup::project_library(project).unwrap().clone();
        let sheet = project.docs.iter_mut().find_map(|d| match &mut d.kind {
            DocKind::Sheet(s) if !s.parts.is_empty() => Some(s),
            _ => None,
        });
        let Some(sheet) = sheet else { panic!("demo has a sheet with parts") };
        let name = sheet.parts[0].symbol.clone();
        sheet.symbols.remove(&name);
        fill_missing_defs(project);
        let sheet = project.docs.iter().find_map(|d| match &d.kind {
            DocKind::Sheet(s) if !s.parts.is_empty() => Some(s),
            _ => None,
        });
        assert_eq!(sheet.unwrap().symbols.get(&name), plib.symbols.iter().find(|d| d.name == name));
    }

    #[test]
    fn static_name_is_stable() {
        let a = static_name("PJ-FP-TEST");
        let b = static_name("PJ-FP-TEST");
        assert_eq!(a, b);
        assert!(std::ptr::eq(a, b), "one leak per distinct name");
    }

    /// Placing a general component copies it, with its symbol and footprint, into the project library; a second
    /// placement copies nothing.
    #[test]
    fn placing_a_general_component_copies_it_into_the_project_library() {
        let mut ws = demo_workspace();
        ws.projects.push(crate::model::Project::new("Placed.PrjPcb".into()));
        let pi = ws.projects.len() - 1;
        let lib = general();
        let mut hist = LibHistory::default();
        assert!(adopt_component(&mut ws, pi, &lib, &mut hist, "RES_10K_0603").unwrap());
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert_eq!(plib.components.len(), 1);
        assert_eq!(plib.components[0].name, "RES_10K_0603");
        assert!(plib.symbols.iter().any(|s| s.name == "Resistor"), "its symbol comes too");
        assert!(plib.footprints.iter().any(|f| f.name == "RES-0603"), "and its footprint");
        assert!(
            !adopt_component(&mut ws, pi, &lib, &mut hist, "RES_10K_0603").unwrap(),
            "already there: nothing copied"
        );
        assert_eq!(lookup::project_library(&ws.projects[pi]).unwrap().components.len(), 1);
        assert!(adopt_component(&mut ws, pi, &lib, &mut hist, "NOPE").is_err());
    }
}

#[cfg(test)]
mod copy_tests {
    //! Project copies of general library entries: the Project Library's counts, copies that an edit never carries
    //! into the general library, placing a general component once, and Update from General Library.
    use super::*;
    use crate::model::{demo_workspace, DocKind, Document, Project};
    use crate::part_types::{self, ParamDef, PartType};

    /// The general library: the built-in components (the resistor has the Resistor template) and the built-in templates.
    fn general() -> Library {
        let mut items = crate::library::builtin_components();
        if let Some(r) = items.iter_mut().find(|c| c.name == "RES_10K_0603") {
            r.component_type = part_types::RESISTOR.into();
        }
        Library::in_memory(items, vec![], vec![], part_types::builtin())
    }

    /// A workspace with the demo projects and one empty project ("Amp.PrjPcb") with no library document yet.
    fn ws_with_project() -> (Workspace, usize) {
        let mut ws = demo_workspace();
        ws.projects.push(Project::new("Amp.PrjPcb".into()));
        let pi = ws.projects.len() - 1;
        (ws, pi)
    }

    /// The project's library as an in-memory library (what the editors work on).
    fn project_as_library(ws: &Workspace, pi: usize) -> Library {
        library_of(lookup::project_library(&ws.projects[pi]))
    }

    #[test]
    fn the_project_library_children_count_what_the_project_copied() {
        let (mut ws, pi) = ws_with_project();
        assert_eq!(
            counts(lookup::project_library(&ws.projects[pi])),
            (0, 0, 0, 0),
            "no library document: every child reads zero"
        );
        let lib = general();
        let mut hist = LibHistory::default();
        copy_to_project(&mut ws, pi, &lib, &mut hist, LibKind::Component, "RES_10K_0603").unwrap();
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        let fps = lib.component("RES_10K_0603").unwrap().footprints.len();
        assert_eq!(counts(Some(plib)), (1, 1, fps, 1), "one component, its symbol, its footprints and its template");
        assert_eq!(plib.part_types[0].name, part_types::RESISTOR);
    }

    #[test]
    fn placing_a_general_component_copies_it_once() {
        let (mut ws, pi) = ws_with_project();
        let lib = general();
        let mut hist = LibHistory::default();
        assert!(missing_general(&ws.projects[pi], &lib).is_empty(), "nothing used yet");
        assert!(
            adopt_component(&mut ws, pi, &lib, &mut hist, "RES_10K_0603").unwrap(),
            "the first placement copies"
        );
        let before = counts(lookup::project_library(&ws.projects[pi]));
        assert!(
            !adopt_component(&mut ws, pi, &lib, &mut hist, "RES_10K_0603").unwrap(),
            "the second placement copies nothing"
        );
        assert_eq!(
            counts(lookup::project_library(&ws.projects[pi])),
            before,
            "no duplicate component, symbol, footprint or template"
        );
        assert_eq!(before.0, 1);
        assert_eq!(before.3, 1);
    }

    #[test]
    fn editing_a_copy_leaves_the_general_library_unchanged() {
        let (mut ws, pi) = ws_with_project();
        let lib = general();
        let mut hist = LibHistory::default();
        copy_to_project(&mut ws, pi, &lib, &mut hist, LibKind::Component, "RES_10K_0603").unwrap();

        // The project's editors work on an in-memory copy and write it back to the project.
        let mut work = project_as_library(&ws, pi);
        work.items[0].value = "PJ".into();
        let fp = work.footprints.first_mut().expect("the copied footprint");
        fp.description = "edited in this project".into();
        let doc = store_library(&mut ws, pi, &work);
        assert_eq!(Some(doc), lookup::project_library_doc(&ws.projects[pi]));

        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert_eq!(plib.components[0].value, "PJ", "the project copy changed");
        assert_eq!(lib.component("RES_10K_0603").unwrap().value, "10k", "the general component did not");
        assert!(plib.footprints.iter().any(|f| f.description == "edited in this project"));
        assert!(
            lib.footprints.is_empty() && lib.symbols.is_empty(),
            "the general library holds no copy of the footprint"
        );
        assert!(
            same_as(&project_as_library(&ws, pi), lookup::project_library(&ws.projects[pi])),
            "the editors see what was written"
        );
        assert_eq!(
            lookup::component(Some(&ws.projects[pi]), &lib, "RES_10K_0603").unwrap().value,
            "PJ",
            "the project's parts use the copy first"
        );
    }

    #[test]
    fn update_from_general_replaces_the_copies_of_the_same_names() {
        let (mut ws, pi) = ws_with_project();
        let lib = general();
        let mut hist = LibHistory::default();
        copy_to_project(&mut ws, pi, &lib, &mut hist, LibKind::Component, "RES_10K_0603").unwrap();
        let mut work = project_as_library(&ws, pi);
        work.items[0].value = "PJ".into();
        // An entry the general library lacks stays.
        let mine = LibComponent {
            name: "ONLY_HERE".into(),
            ..work.items[0].clone()
        };
        work.items.push(mine);
        store_library(&mut ws, pi, &work);

        let n = update_count(lookup::project_library(&ws.projects[pi]), &lib);
        assert!(n >= 2, "the component and its template have general versions");
        assert_eq!(update_from_general(&mut ws, pi, &lib, &mut hist).unwrap(), n);
        let plib = lookup::project_library(&ws.projects[pi]).unwrap();
        assert_eq!(
            plib.components.iter().find(|c| c.name == "RES_10K_0603").unwrap().value,
            "10k",
            "back to the general version"
        );
        assert!(
            plib.components.iter().any(|c| c.name == "ONLY_HERE"),
            "a name the general library lacks is kept"
        );
        assert_eq!(update_count(Some(plib), &lib), n, "after the update the copies match the general library");
        assert_eq!(hist.undo.len(), 2, "the copy and the update are undo steps");
    }

    #[test]
    fn part_types_serialize_and_an_older_save_migrates() {
        let pt = PartType {
            name: "Shunt".into(),
            prefix: "RS".into(),
            params: vec![ParamDef {
                name: "Sense Voltage".into(),
                unit: Some("mV".into()),
                default: None,
                required: true,
            }],
            description: "Sense resistor".into(),
        };
        let back: PartType = serde_json::from_value(serde_json::to_value(&pt).unwrap()).unwrap();
        assert_eq!(back, pt);
        let builtin = part_types::builtin();
        let plain = part_types::find(&builtin, part_types::RESISTOR).unwrap();
        assert!(
            !serde_json::to_string(plain).unwrap().contains("description"),
            "an empty description is not written"
        );

        // A project library with a template round-trips through the workspace file.
        let mut ws = demo_workspace();
        let mut project = Project::new("Shunts.PrjPcb".into());
        let mut plib = ProjectLibrary::default();
        plib.part_types.push(pt.clone());
        project.docs.push(Document {
            id: 900,
            name: "ProjectLib1.PrjLib".into(),
            kind: DocKind::Library(Box::new(plib)),
        });
        ws.projects.push(project);
        let text = serde_json::to_string(&ws).unwrap();
        let loaded = crate::model::workspace_from_json(&text).unwrap();
        assert_eq!(loaded.format, crate::model::WORKSPACE_FORMAT);
        let pl = lookup::project_library(loaded.projects.last().unwrap()).unwrap();
        assert_eq!(pl.part_types, vec![pt]);

        // A save from before format 30: no templates in the library document, and the format says 29.
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        v["format"] = 29.into();
        for p in v["projects"].as_array_mut().unwrap() {
            for d in p["docs"].as_array_mut().unwrap() {
                if let Some(lib) = d["kind"].get_mut("Library") {
                    lib.as_object_mut().unwrap().remove("part_types");
                }
            }
        }
        let old = crate::model::workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(old.format, crate::model::WORKSPACE_FORMAT, "migrated to the current format");
        let pl = lookup::project_library(old.projects.last().unwrap()).unwrap();
        assert!(pl.part_types.is_empty(), "an old library has no templates yet");
    }
}
