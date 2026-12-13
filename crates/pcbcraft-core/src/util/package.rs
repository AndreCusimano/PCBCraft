//! Project packager and "Add Existing".
//!
//! A package is a ZIP (see `util::zip`) holding one project:
//! - `<project>/<project>.pcbcraft.json`: a workspace file (same format as the save file) with only
//!   that project in it;
//! - `<project>/Library/Components.json`: the library subset the project uses (components, symbols and
//!   footprints), in the library file format;
//! - `<project>/Outputs/...`: the output files given by the caller.

use crate::library::{parse_library, LibComponent, LibContents, Library, LIB_FORMAT};
use crate::library_ops::{components_of_project, footprints_of_project, symbols_of_project};
use crate::model::output_job::OutFile;
use crate::model::{workspace_from_json, DocKind, Document, FootprintDef, Project, SymbolDef, Workspace, WORKSPACE_FORMAT};
use crate::util::zip;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};

/// Library file layout written into the package (the same as `Components.json` of the library).
#[derive(Serialize)]
struct LibOut<'a> {
    format: u32,
    components: &'a [LibComponent],
    symbols: &'a [SymbolDef],
    footprints: &'a [FootprintDef],
}

/// Packs project `project_index` of `ws` with its library subset and the given output files.
/// An index out of range gives an archive with no entries.
pub fn package_project(ws: &Workspace, project_index: usize, lib: &Library, outputs: Option<Vec<OutFile>>) -> Vec<u8> {
    let Some(project) = ws.projects.get(project_index) else {
        return zip::write(&[]);
    };
    let root = folder_name(&project.name);
    let mut entries: Vec<(String, Vec<u8>)> = vec![];

    let single = Workspace {
        name: ws.name.clone(),
        projects: vec![project.clone()],
        next_id: ws.next_id,
        format: WORKSPACE_FORMAT,
    };
    let json = serde_json::to_string_pretty(&single).expect("a workspace always serializes");
    entries.push((format!("{root}/{root}.pcbcraft.json"), json.into_bytes()));

    let subset = library_subset(project, lib);
    let lib_out = LibOut {
        format: LIB_FORMAT,
        components: &subset.components,
        symbols: &subset.symbols,
        footprints: &subset.footprints,
    };
    let lib_json = serde_json::to_string_pretty(&lib_out).expect("a library always serializes");
    entries.push((format!("{root}/Library/Components.json"), lib_json.into_bytes()));

    for f in outputs.unwrap_or_default() {
        if let Some(rel) = safe_relative(&f.name) {
            entries.push((format!("{root}/Outputs/{rel}"), f.bytes));
        }
    }
    zip::write(&entries)
}

/// Reads a package made by `package_project`: the project and its library subset.
pub fn unpack_project(bytes: &[u8]) -> Result<(Project, LibContents), String> {
    let entries = zip::read(bytes)?;
    let (_, json) = entries
        .iter()
        .find(|(n, _)| n.ends_with(".pcbcraft.json"))
        .ok_or("the package holds no PCBCraft project file")?;
    let text = std::str::from_utf8(json).map_err(|_| "the project file is not UTF-8".to_string())?;
    let ws = workspace_from_json(text)?;
    let project = ws.projects.into_iter().next().ok_or("the package holds no project")?;
    let lib = match entries.iter().find(|(n, _)| n.ends_with("Library/Components.json")) {
        Some((_, data)) => {
            let text = std::str::from_utf8(data).map_err(|_| "the library file is not UTF-8".to_string())?;
            parse_library(text)?.0
        }
        None => LibContents::default(),
    };
    Ok((project, lib))
}

/// Add Existing: copies every document of a PCBCraft save file (`json`) into project `project_index`.
/// Documents get new ids from `ws.next_id`; a name already used in the workspace gets " (2)", " (3)",
/// ... before its extension. Part and footprint ids are renumbered too (footprint links and room
/// memberships follow). Returns the names of the documents added.
pub fn import_documents(ws: &mut Workspace, project_index: usize, json: &str) -> Result<Vec<String>, String> {
    if project_index >= ws.projects.len() {
        return Err(format!("no project number {project_index}"));
    }
    let mut src = workspace_from_json(json)?;
    let mut docs: Vec<Document> = src.projects.iter_mut().flat_map(|p| std::mem::take(&mut p.docs)).collect();

    ws.assign_uids(); // next_id now lies past every id in use
    let mut next = ws.next_id;
    let mut take = || {
        let id = next;
        next += 1;
        id
    };

    // Part uids first: footprints link to them.
    let mut part_map: HashMap<u64, u64> = HashMap::new();
    for doc in &mut docs {
        if let DocKind::Sheet(s) = &mut doc.kind {
            for part in s.parts.iter_mut().filter(|p| p.uid != 0) {
                let new = take();
                part_map.insert(part.uid, new);
                part.uid = new;
            }
        }
    }
    let mut fp_map: HashMap<u64, u64> = HashMap::new();
    for doc in &mut docs {
        if let DocKind::Pcb(p) = &mut doc.kind {
            for fp in p.footprints.iter_mut().filter(|f| f.uid != 0) {
                let new = take();
                fp_map.insert(fp.uid, new);
                fp.uid = new;
            }
            for fp in &mut p.footprints {
                fp.sch_uid = part_map.get(&fp.sch_uid).copied().unwrap_or(0);
            }
            for room in &mut p.rooms {
                room.components = room.components.iter().filter_map(|c| fp_map.get(c).copied()).collect();
            }
        }
    }

    // Names: unique across the whole workspace.
    let mut taken: HashSet<String> = ws.projects.iter().flat_map(|p| p.docs.iter()).map(|d| d.name.clone()).collect();
    let mut added = vec![];
    let mut new_docs = vec![];
    for mut doc in docs {
        let name = free_name(&mut taken, &doc.name);
        doc.name = name.clone();
        doc.id = take();
        added.push(name);
        new_docs.push(doc);
    }
    ws.next_id = next;
    ws.projects[project_index].docs.extend(new_docs);
    ws.assign_uids();
    Ok(added)
}

/// The library entries a project uses: its components, and the symbols and footprints they need
/// (from the project's documents first, then from the library file).
fn library_subset(project: &Project, lib: &Library) -> LibContents {
    let components = components_of_project(project);
    let mut symbols = symbols_of_project(project);
    let mut footprints = footprints_of_project(project);
    for c in &components {
        if let Some(sym) = &c.symbol {
            if !symbols.iter().any(|d| &d.name == sym) {
                symbols.extend(lib.symbols.iter().filter(|d| &d.name == sym).cloned());
            }
        }
        for fp in &c.footprints {
            if !footprints.iter().any(|d| &d.name == fp) {
                footprints.extend(lib.footprints.iter().filter(|d| &d.name == fp).cloned());
            }
        }
    }
    LibContents {
        components,
        symbols,
        footprints,
    }
}

/// The top folder of a project in the package: the name with path separators and control characters
/// replaced.
fn folder_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c })
        .collect();
    let clean = clean.trim();
    if clean.is_empty() || clean == "." || clean == ".." {
        "Project".into()
    } else {
        clean.to_string()
    }
}

/// `name` if it is a relative path that stays inside its folder, else None.
fn safe_relative(name: &str) -> Option<String> {
    let path = Path::new(name);
    let ok = !name.is_empty() && !name.contains('\\') && path.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then(|| name.to_string())
}

/// `name`, or "stem (n).ext" for the first n >= 2 not taken yet; records the result as taken.
fn free_name(taken: &mut HashSet<String>, name: &str) -> String {
    if taken.insert(name.to_string()) {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() => (a.to_string(), format!(".{b}")),
        _ => (name.to_string(), String::new()),
    };
    let mut n = 2;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if taken.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;
    use std::path::PathBuf;

    fn empty_lib() -> Library {
        Library::open(PathBuf::new(), false)
    }

    fn all_uids(ws: &Workspace) -> Vec<u64> {
        let mut out = vec![];
        for p in &ws.projects {
            for d in &p.docs {
                match &d.kind {
                    DocKind::Sheet(s) => out.extend(s.parts.iter().map(|x| x.uid)),
                    DocKind::Pcb(b) => out.extend(b.footprints.iter().map(|x| x.uid)),
                    _ => {}
                }
            }
        }
        out
    }

    #[test]
    fn package_and_unpack_demo_project() {
        let ws = demo_workspace();
        let lib = empty_lib();
        let outs = vec![
            OutFile {
                name: "Gerber/DemoBoard-F_Cu.gbr".into(),
                bytes: b"G04 test*".to_vec(),
            },
            OutFile {
                name: "../escape.txt".into(),
                bytes: vec![1],
            },
        ];
        let bytes = package_project(&ws, 1, &lib, Some(outs));
        let names: Vec<String> = zip::read(&bytes).unwrap().into_iter().map(|(n, _)| n).collect();
        assert!(names.contains(&"DemoBoard.PrjPcb/DemoBoard.PrjPcb.pcbcraft.json".to_string()), "{names:?}");
        assert!(names.contains(&"DemoBoard.PrjPcb/Library/Components.json".to_string()), "{names:?}");
        assert!(names.contains(&"DemoBoard.PrjPcb/Outputs/Gerber/DemoBoard-F_Cu.gbr".to_string()), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("escape")), "{names:?}");

        let (project, lib_contents) = unpack_project(&bytes).unwrap();
        assert_eq!(project.name, "DemoBoard.PrjPcb");
        assert_eq!(project.docs.len(), 4);
        assert_eq!(project.variants, ws.projects[1].variants);
        let expected = components_of_project(&ws.projects[1]);
        assert_eq!(lib_contents.components, expected);
    }

    #[test]
    fn unpack_rejects_a_non_package() {
        assert!(unpack_project(&zip::write(&[("x.txt".into(), vec![])])).is_err());
    }

    #[test]
    fn import_renames_on_clash_and_gives_new_ids() {
        let mut ws = demo_workspace();
        let before: HashSet<u64> = ws.projects.iter().flat_map(|p| p.docs.iter()).map(|d| d.id).collect();
        let mut saved = demo_workspace();
        saved.projects.remove(0); // only DemoBoard, as a package of that project would hold
                                  // link the first footprint to the first part so the renumbering of links is exercised
        let part_uid = match &saved.projects[0].docs[0].kind {
            DocKind::Sheet(s) => s.parts[0].uid,
            _ => panic!("no sheet"),
        };
        if let DocKind::Pcb(p) = &mut saved.projects[0].docs[1].kind {
            p.footprints[0].sch_uid = part_uid;
        }
        let json = serde_json::to_string(&saved).unwrap();
        let names = import_documents(&mut ws, 0, &json).unwrap();
        assert_eq!(names, vec!["DemoBoard (2).SchDoc", "DemoBoard (2).PcbDoc", "BOM (2).BomDoc", "Script1 (2).pas"]);
        let new_ids: Vec<u64> = ws.projects[0].docs.iter().skip(2).map(|d| d.id).collect();
        assert_eq!(new_ids.len(), 4);
        assert!(new_ids.iter().all(|id| !before.contains(id)), "{new_ids:?}");
        assert_eq!(
            ws.projects[0].docs.iter().map(|d| d.id).collect::<HashSet<_>>().len(),
            ws.projects[0].docs.len()
        );
        // every object id is unique across the workspace, and footprints still point at their parts
        let uids: Vec<u64> = all_uids(&ws).into_iter().filter(|u| *u != 0).collect();
        let unique: HashSet<u64> = uids.iter().copied().collect();
        assert_eq!(unique.len(), uids.len(), "duplicate uids");
        let imported_pcb = ws.projects[0].docs.iter().find(|d| d.name == "DemoBoard (2).PcbDoc").unwrap();
        let DocKind::Pcb(pcb) = &imported_pcb.kind else { panic!("not a board") };
        let part_uids: HashSet<u64> = ws.projects[0]
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) if d.name == "DemoBoard (2).SchDoc" => Some(s.parts.iter().map(|p| p.uid).collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect();
        let linked: Vec<u64> = pcb.footprints.iter().map(|f| f.sch_uid).filter(|u| *u != 0).collect();
        assert!(!linked.is_empty());
        assert!(linked.iter().all(|u| part_uids.contains(u)));
    }

    #[test]
    fn import_into_bad_project_index_fails() {
        let mut ws = demo_workspace();
        let json = serde_json::to_string(&demo_workspace()).unwrap();
        assert!(import_documents(&mut ws, 9, &json).is_err());
        assert!(import_documents(&mut ws, 0, "{ not json").is_err());
    }

    #[test]
    fn free_name_adds_a_counter_before_the_extension() {
        let mut taken: HashSet<String> = ["a.SchDoc".to_string(), "a (2).SchDoc".to_string(), "noext".to_string()].into_iter().collect();
        assert_eq!(free_name(&mut taken, "a.SchDoc"), "a (3).SchDoc");
        assert_eq!(free_name(&mut taken, "noext"), "noext (2)");
        assert_eq!(free_name(&mut taken, "b.pas"), "b.pas");
    }
}
