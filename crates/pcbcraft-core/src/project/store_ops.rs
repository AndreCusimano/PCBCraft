//! Documents and the general library: create a project document from a library
//! item, save a document into the library, update it from its item, and list the documents that
//! differ from their item. The origin of a document is kept in `Project::origins`.

use std::path::Path;

use serde_json::Value;

use crate::model::{Assembly, DocKind, Document, Drawing, LibraryOrigin, OutputJob, Project, RuleSet, Stackup, Workspace};
use crate::project::library_store::{self as store, StoreItem, StoreKind};

/// Library kind a document is stored as; None for documents that have no general library.
pub fn kind_of_doc(kind: &DocKind) -> Option<StoreKind> {
    Some(match kind {
        DocKind::Stackup(_) => StoreKind::Stackups,
        DocKind::Rules(_) => StoreKind::Rules,
        DocKind::OutJob(_) => StoreKind::Outputs,
        DocKind::Drawing(_) => StoreKind::Drawings,
        DocKind::Assembly(_) => StoreKind::Assemblies,
        DocKind::SheetTemplate(_) => StoreKind::Templates,
        _ => return None,
    })
}

/// The data of a document as stored in a library item (the inner document, as JSON).
pub fn doc_data(kind: &DocKind) -> Option<Value> {
    let v = match kind {
        DocKind::Stackup(s) => serde_json::to_value(&**s),
        DocKind::Rules(r) => serde_json::to_value(&**r),
        DocKind::OutJob(j) => serde_json::to_value(&**j),
        DocKind::Drawing(d) => serde_json::to_value(&**d),
        DocKind::Assembly(a) => serde_json::to_value(&**a),
        DocKind::SheetTemplate(t) => serde_json::to_value(&**t),
        _ => return None,
    };
    v.ok()
}

/// The standard through-all via of a stack: first copper layer to last, always the first via type (a
/// stored Top-Bottom pair is moved there, else one is added). The stack-up editor keeps it so on every
/// draw; a stack loaded from a library item gets it here too, so the item and its document compare equal.
pub fn ensure_standard_via(stack: &mut Stackup) {
    let cu = stack.copper_layers();
    let (Some(first), Some(last)) = (cu.first().copied(), cu.last().copied()) else {
        return;
    };
    let std = crate::model::DrillPair {
        from: first,
        to: last,
        laser: false,
        backdrill: false,
    };
    if stack.drill_pairs.first() == Some(&std) {
        return;
    }
    match stack.drill_pairs.iter().position(|p| p.from == first && p.to == last && !p.laser) {
        Some(i) => {
            let p = stack.drill_pairs.remove(i);
            stack.drill_pairs.insert(0, p);
        }
        None => stack.drill_pairs.insert(0, std),
    }
}

/// A document kind of library kind `kind` built from item data.
pub fn doc_from_data(kind: StoreKind, data: &Value) -> Result<DocKind, String> {
    let err = |e: serde_json::Error| format!("data is not a {}: {e}", kind.key());
    Ok(match kind {
        StoreKind::Stackups => {
            let mut stack = serde_json::from_value::<Stackup>(data.clone()).map_err(err)?;
            ensure_standard_via(&mut stack);
            DocKind::Stackup(Box::new(stack))
        }
        StoreKind::Rules => DocKind::Rules(Box::new(serde_json::from_value::<RuleSet>(data.clone()).map_err(err)?)),
        StoreKind::Outputs => DocKind::OutJob(Box::new(serde_json::from_value::<OutputJob>(data.clone()).map_err(err)?)),
        StoreKind::Drawings => DocKind::Drawing(Box::new(serde_json::from_value::<Drawing>(data.clone()).map_err(err)?)),
        StoreKind::Assemblies => DocKind::Assembly(Box::new(serde_json::from_value::<Assembly>(data.clone()).map_err(err)?)),
        StoreKind::Templates => DocKind::SheetTemplate(Box::new(serde_json::from_value::<crate::model::SheetTemplate>(data.clone()).map_err(err)?)),
        // A snippet is pasted into a design, not opened as a document.
        StoreKind::Snippets => return Err("a snippet is placed into a schematic or board, not opened as a document".into()),
        // Parts of a stack, loaded into a stack-up document from its Impedance and Via Types bands.
        StoreKind::ImpedanceProfiles | StoreKind::ViaTypes => return Err(format!("a {} item is loaded into a stack-up, not opened as a document", kind.key())),
        // A variant configuration is loaded into a Variants document, not opened as a document.
        StoreKind::Variants => return Err("a variants item is loaded into a Variants document, not opened as a document".into()),
        // A part type is applied to a library component, not opened as a document.
        StoreKind::PartTypes => return Err("a part type is applied to a component, not opened as a document".into()),
    })
}

/// Index of the project that holds document `doc`.
pub fn project_index_of(ws: &Workspace, doc: u64) -> Option<usize> {
    ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == doc))
}

fn find_doc(ws: &Workspace, doc: u64) -> Result<(usize, &Document), String> {
    let pi = project_index_of(ws, doc).ok_or_else(|| format!("No document with id {doc}"))?;
    let d = ws.projects[pi].docs.iter().find(|d| d.id == doc).expect("project_index_of found it");
    Ok((pi, d))
}

/// The library item a document came from, if any.
pub fn origin_of(project: &Project, doc: u64) -> Option<&LibraryOrigin> {
    project.origins.iter().find(|(id, _)| *id == doc).map(|(_, o)| o)
}

fn set_origin(project: &mut Project, doc: u64, origin: LibraryOrigin) {
    match project.origins.iter_mut().find(|(id, _)| *id == doc) {
        Some(entry) => entry.1 = origin,
        None => project.origins.push((doc, origin)),
    }
}

/// `base`, or `base 2`, `base 3`, ... so that no document of the project has the name.
fn unique_doc_name(project: &Project, base: &str) -> String {
    if !project.docs.iter().any(|d| d.name == base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !project.docs.iter().any(|d| &d.name == n))
        .expect("some number is free")
}

/// Adds a document of library kind `kind` taken from item `item` to project `pi` of the workspace,
/// named after the item, and records its origin. Returns the new document id.
pub fn create_from_item(ws: &mut Workspace, pi: usize, dir: &Path, kind: StoreKind, item: &str) -> Result<u64, String> {
    if pi >= ws.projects.len() {
        return Err(format!("No project number {pi}"));
    }
    let found = store::items(dir, kind)
        .into_iter()
        .find(|i| i.name == item)
        .ok_or_else(|| format!("No {} item called '{item}'", kind.key()))?;
    let doc_kind = doc_from_data(kind, &found.data)?;
    let id = ws.next_id;
    ws.next_id += 1;
    let project = &mut ws.projects[pi];
    let name = unique_doc_name(project, &found.name);
    project.docs.push(Document { id, name, kind: doc_kind });
    set_origin(
        project,
        id,
        LibraryOrigin {
            library: kind.key().into(),
            item: found.name.clone(),
        },
    );
    Ok(id)
}

/// Saves document `doc` into the general library as item `name` (new, or replacing a user item of
/// that name) and records the item as its origin. Built-in names are refused by the store.
pub fn save_doc_to_library(ws: &mut Workspace, doc: u64, dir: &Path, name: &str, description: &str) -> Result<(), String> {
    save_doc_to_library_in(ws, doc, dir, name, description, "")
}

/// As `save_doc_to_library`, with the item kept in the sub-folder `folder` of the kind's folder ("" = flat).
pub fn save_doc_to_library_in(ws: &mut Workspace, doc: u64, dir: &Path, name: &str, description: &str, folder: &str) -> Result<(), String> {
    let (pi, d) = find_doc(ws, doc)?;
    let kind = kind_of_doc(&d.kind).ok_or_else(|| "Only stack-up, rule, output job, drawing and assembly documents go to a library".to_string())?;
    let data = doc_data(&d.kind).ok_or_else(|| "The document has no data to store".to_string())?;
    let name = name.trim().to_string();
    store::save_item(
        dir,
        kind,
        StoreItem {
            name: name.clone(),
            description: description.into(),
            folder: folder.into(),
            data,
        },
    )?;
    set_origin(
        &mut ws.projects[pi],
        doc,
        LibraryOrigin {
            library: kind.key().into(),
            item: name,
        },
    );
    Ok(())
}

/// Name of the hidden project that holds the library items opened for editing (General > Edit...,
/// Preferences > Project Defaults > Edit...). It is not listed in the Projects tree, the menus or the
/// recent lists, and it is not saved with the workspace.
pub const LIB_ITEMS_PROJECT: &str = "Library Items.PrjPcb";

/// Whether `project` is the hidden Library Items project.
pub fn is_library_items(project: &Project) -> bool {
    project.name == LIB_ITEMS_PROJECT
}

/// The tab name of a library document: "Library: <item>".
pub fn library_doc_name(item: &str) -> String {
    format!("Library: {item}")
}

/// Opens library item `item` of `kind` for editing: a document of the hidden Library Items project,
/// made when missing, named "Library: <item>". An item already open there is reused. Returns its id.
/// Variants are not opened here: their editor works on the components of a project.
pub fn open_library_item(ws: &mut Workspace, dir: &Path, kind: StoreKind, item: &str) -> Result<u64, String> {
    if kind == StoreKind::Variants {
        return Err("Variants are edited in the Variants document of a project".into());
    }
    let pi = match ws.projects.iter().position(is_library_items) {
        Some(pi) => pi,
        None => {
            ws.projects.push(Project::new(LIB_ITEMS_PROJECT.into()));
            ws.projects.len() - 1
        }
    };
    let project = &ws.projects[pi];
    let existing = project
        .docs
        .iter()
        .find(|d| origin_of(project, d.id).is_some_and(|o| o.library == kind.key() && o.item == item))
        .map(|d| d.id);
    let id = match existing {
        Some(id) => id,
        None => create_from_item(ws, pi, dir, kind, item)?,
    };
    if let Some(d) = ws.projects[pi].docs.iter_mut().find(|d| d.id == id) {
        d.name = library_doc_name(item);
    }
    Ok(id)
}

/// What the Library bar shows for a document opened from the library.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryEdit {
    pub kind: StoreKind,
    /// The library item the document saves to.
    pub item: String,
    /// Built into the program: it can't be saved over (Save As makes a copy).
    pub embedded: bool,
    /// The document differs from the item in the library (or the item is gone).
    pub changed: bool,
}

/// The library state of document `doc`, when it is a document of the hidden Library Items project.
pub fn library_edit_of(ws: &Workspace, dir: &Path, doc: u64) -> Option<LibraryEdit> {
    let pi = project_index_of(ws, doc)?;
    let project = &ws.projects[pi];
    if !is_library_items(project) {
        return None;
    }
    let origin = origin_of(project, doc)?;
    let kind = StoreKind::from_key(&origin.library)?;
    let data = doc_data(&project.docs.iter().find(|d| d.id == doc)?.kind)?;
    let changed = match store::items(dir, kind).into_iter().find(|i| i.name == origin.item) {
        // compared as the document would store it, so an old file layout is not a change
        Some(item) => doc_from_data(kind, &item.data)
            .ok()
            .and_then(|k| doc_data(&k))
            .is_none_or(|stored| stored != data),
        None => true,
    };
    Some(LibraryEdit {
        kind,
        item: origin.item.clone(),
        embedded: store::is_builtin(kind, &origin.item),
        changed,
    })
}

/// Saves library document `doc` into the library: as its item (`as_name` None), or as the item
/// `as_name` (Save As). A name that another item of the kind has is refused, and so is a built-in
/// item. The document takes the name "Library: <item>". Returns the item's name.
pub fn save_library_edit(ws: &mut Workspace, dir: &Path, doc: u64, as_name: Option<&str>) -> Result<String, String> {
    let edit = library_edit_of(ws, dir, doc).ok_or("This document is not a library item")?;
    let name = match as_name.map(str::trim) {
        Some(n) if n != edit.item => {
            if store::items(dir, edit.kind).iter().any(|i| i.name == n) {
                return Err(format!("'{n}' is already a {} item", edit.kind.key()));
            }
            n.to_string()
        }
        _ => edit.item.clone(),
    };
    let description = store::items(dir, edit.kind)
        .into_iter()
        .find(|i| i.name == edit.item)
        .map(|i| i.description)
        .unwrap_or_default();
    save_doc_to_library(ws, doc, dir, &name, &description)?;
    if let Some(d) = project_index_of(ws, doc).and_then(|pi| ws.projects[pi].docs.iter_mut().find(|d| d.id == doc)) {
        d.name = library_doc_name(&name);
    }
    Ok(name)
}

/// Replaces the content of document `doc` with its library item (the name and id stay). Errors when
/// the document has no origin or the item is gone.
pub fn update_from_library(ws: &mut Workspace, doc: u64, dir: &Path) -> Result<(), String> {
    let (pi, d) = find_doc(ws, doc)?;
    let origin = origin_of(&ws.projects[pi], doc)
        .cloned()
        .ok_or_else(|| format!("'{}' did not come from a library", d.name))?;
    let kind = StoreKind::from_key(&origin.library).ok_or_else(|| format!("Unknown library '{}'", origin.library))?;
    if kind_of_doc(&d.kind) != Some(kind) {
        return Err(format!("'{}' is not a {} document", d.name, kind.key()));
    }
    let item = store::items(dir, kind)
        .into_iter()
        .find(|i| i.name == origin.item)
        .ok_or_else(|| format!("The {} item '{}' is no longer in the library", kind.key(), origin.item))?;
    let new_kind = doc_from_data(kind, &item.data)?;
    let d = ws.projects[pi].docs.iter_mut().find(|d| d.id == doc).expect("the document was found above");
    d.kind = new_kind;
    Ok(())
}

/// A document whose content no longer matches its library item.
#[derive(Clone, Debug, PartialEq)]
pub struct DocDiff {
    pub doc: u64,
    pub origin: LibraryOrigin,
    /// True when the item is gone from the library.
    pub missing: bool,
}

/// The documents of project `pi` with an origin whose content differs from the library item (or
/// whose item is missing). Documents that match are not listed.
pub fn docs_differing(ws: &Workspace, pi: usize, dir: &Path) -> Vec<DocDiff> {
    let Some(project) = ws.projects.get(pi) else {
        return vec![];
    };
    let mut out = vec![];
    for d in &project.docs {
        let (Some(origin), Some(kind)) = (origin_of(project, d.id), kind_of_doc(&d.kind)) else {
            continue;
        };
        let Some(data) = doc_data(&d.kind) else {
            continue;
        };
        let item = StoreKind::from_key(&origin.library)
            .filter(|k| *k == kind)
            .and_then(|k| store::items(dir, k).into_iter().find(|i| i.name == origin.item));
        match item {
            None => out.push(DocDiff {
                doc: d.id,
                origin: origin.clone(),
                missing: true,
            }),
            Some(item) if item.data != data => out.push(DocDiff {
                doc: d.id,
                origin: origin.clone(),
                missing: false,
            }),
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKind, Stackup};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-storeops-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn workspace() -> Workspace {
        Workspace {
            name: "W".into(),
            projects: vec![Project::new("P.PrjPcb".into())],
            next_id: 100,
            format: crate::model::WORKSPACE_FORMAT,
        }
    }

    /// Adds a document of the given kind to project 0 and returns its id.
    fn add(ws: &mut Workspace, name: &str, kind: DocKind) -> u64 {
        let id = ws.next_id;
        ws.next_id += 1;
        ws.projects[0].docs.push(Document { id, name: name.into(), kind });
        id
    }

    #[test]
    fn kinds_map_both_ways() {
        assert_eq!(kind_of_doc(&DocKind::Bom), None);
        assert_eq!(kind_of_doc(&DocKind::Stackup(Box::new(Stackup::default()))), Some(StoreKind::Stackups));
        assert_eq!(kind_of_doc(&DocKind::Assembly(Box::new(Assembly::default()))), Some(StoreKind::Assemblies));
        // Snippets are pasted into designs, not opened as documents.
        for k in StoreKind::ALL.into_iter().filter(|k| {
            !matches!(
                k,
                StoreKind::Snippets | StoreKind::ImpedanceProfiles | StoreKind::ViaTypes | StoreKind::Variants | StoreKind::PartTypes
            )
        }) {
            let built = doc_from_data(k, &store::builtin_items(k)[0].data).unwrap();
            assert_eq!(kind_of_doc(&built), Some(k));
            assert!(doc_data(&built).is_some());
        }
        assert!(doc_from_data(StoreKind::Rules, &serde_json::json!({"x": 1})).is_err());
    }

    #[test]
    fn create_from_item_adds_a_document_with_origin() {
        let dir = temp_dir("create");
        let mut ws = workspace();
        let id = create_from_item(&mut ws, 0, &dir, StoreKind::Rules, "HDI").unwrap();
        assert_eq!(id, 100);
        assert_eq!(ws.next_id, 101);
        let p = &ws.projects[0];
        assert_eq!(p.docs[0].name, "HDI");
        assert!(matches!(p.docs[0].kind, DocKind::Rules(_)));
        assert_eq!(
            origin_of(p, id),
            Some(&LibraryOrigin {
                library: "rules".into(),
                item: "HDI".into()
            })
        );
        // A second one gets a unique name.
        create_from_item(&mut ws, 0, &dir, StoreKind::Rules, "HDI").unwrap();
        assert_eq!(ws.projects[0].docs[1].name, "HDI 2");
    }

    #[test]
    fn create_from_item_errors() {
        let dir = temp_dir("create-err");
        let mut ws = workspace();
        assert!(create_from_item(&mut ws, 0, &dir, StoreKind::Rules, "Nope").is_err());
        assert!(create_from_item(&mut ws, 3, &dir, StoreKind::Rules, "HDI").is_err());
        assert!(ws.projects[0].docs.is_empty());
        assert_eq!(ws.next_id, 100, "no id was used");
    }

    #[test]
    fn save_then_create_round_trip_and_origin() {
        let dir = temp_dir("save");
        let mut ws = workspace();
        let id = add(&mut ws, "Mine", DocKind::Stackup(Box::new(Stackup::with_copper_layers(4))));
        save_doc_to_library(&mut ws, id, &dir, " My 4 layer ", "from the board").unwrap();
        assert_eq!(
            origin_of(&ws.projects[0], id),
            Some(&LibraryOrigin {
                library: "stackups".into(),
                item: "My 4 layer".into()
            })
        );
        let stored = store::items(&dir, StoreKind::Stackups).into_iter().find(|i| i.name == "My 4 layer").unwrap();
        assert_eq!(stored.description, "from the board");
        let copy = create_from_item(&mut ws, 0, &dir, StoreKind::Stackups, "My 4 layer").unwrap();
        match &ws.projects[0].docs.iter().find(|d| d.id == copy).unwrap().kind {
            DocKind::Stackup(s) => assert_eq!(s.layers.len(), Stackup::with_copper_layers(4).layers.len()),
            _ => panic!("expected a stack-up"),
        }
    }

    #[test]
    fn save_refuses_builtin_names_and_unlibraried_kinds() {
        let dir = temp_dir("save-err");
        let mut ws = workspace();
        let rules = add(&mut ws, "R", DocKind::Rules(Box::new(RuleSet::default())));
        assert!(save_doc_to_library(&mut ws, rules, &dir, "Default", "").is_err());
        assert!(origin_of(&ws.projects[0], rules).is_none(), "no origin on failure");
        let bom = add(&mut ws, "B", DocKind::Bom);
        assert!(save_doc_to_library(&mut ws, bom, &dir, "x", "").is_err());
        assert!(save_doc_to_library(&mut ws, 9999, &dir, "x", "").is_err());
    }

    #[test]
    fn update_from_library_replaces_content_and_keeps_name() {
        let dir = temp_dir("update");
        let mut ws = workspace();
        let id = create_from_item(&mut ws, 0, &dir, StoreKind::Outputs, "Fabrication").unwrap();
        // Change the document, then update it from its item.
        if let DocKind::OutJob(j) = &mut ws.projects[0].docs.iter_mut().find(|d| d.id == id).unwrap().kind {
            j.items.clear();
        }
        update_from_library(&mut ws, id, &dir).unwrap();
        let d = ws.projects[0].docs.iter().find(|d| d.id == id).unwrap();
        assert_eq!(d.name, "Fabrication");
        match &d.kind {
            DocKind::OutJob(j) => assert_eq!(j.items.len(), 2),
            _ => panic!("expected an output job"),
        }
    }

    #[test]
    fn update_from_library_errors() {
        let dir = temp_dir("update-err");
        let mut ws = workspace();
        let plain = add(&mut ws, "Plain", DocKind::Assembly(Box::new(Assembly::default())));
        assert!(update_from_library(&mut ws, plain, &dir).is_err(), "no origin");
        assert!(update_from_library(&mut ws, 9999, &dir).is_err(), "no document");
        // Origin whose item was removed from the library.
        let id = create_from_item(&mut ws, 0, &dir, StoreKind::Assemblies, "Empty").unwrap();
        store::save_item(
            &dir,
            StoreKind::Assemblies,
            StoreItem {
                name: "Tmp".into(),
                description: String::new(),
                folder: String::new(),
                data: serde_json::to_value(Assembly::default()).unwrap(),
            },
        )
        .unwrap();
        set_origin(
            &mut ws.projects[0],
            id,
            LibraryOrigin {
                library: "assemblies".into(),
                item: "Tmp".into(),
            },
        );
        assert!(update_from_library(&mut ws, id, &dir).is_ok(), "item present");
        store::remove_item(&dir, StoreKind::Assemblies, "Tmp").unwrap();
        assert!(update_from_library(&mut ws, id, &dir).is_err(), "item gone");
        // Origin naming a library that does not exist.
        set_origin(
            &mut ws.projects[0],
            id,
            LibraryOrigin {
                library: "nowhere".into(),
                item: "Empty".into(),
            },
        );
        assert!(update_from_library(&mut ws, id, &dir).is_err());
    }

    #[test]
    fn docs_differing_lists_changed_and_missing() {
        let dir = temp_dir("diff");
        let mut ws = workspace();
        let same = create_from_item(&mut ws, 0, &dir, StoreKind::Rules, "Default").unwrap();
        let changed = create_from_item(&mut ws, 0, &dir, StoreKind::Rules, "HDI").unwrap();
        let gone = create_from_item(&mut ws, 0, &dir, StoreKind::Assemblies, "Empty").unwrap();
        let bom = add(&mut ws, "B", DocKind::Bom);
        if let DocKind::Rules(r) = &mut ws.projects[0].docs.iter_mut().find(|d| d.id == changed).unwrap().kind {
            r.name = "Edited".into();
        }
        // An item that no longer exists: point the origin at a removed name.
        set_origin(
            &mut ws.projects[0],
            gone,
            LibraryOrigin {
                library: "assemblies".into(),
                item: "Removed".into(),
            },
        );
        let diffs = docs_differing(&ws, 0, &dir);
        assert_eq!(diffs.len(), 2, "{diffs:?}");
        assert!(diffs.contains(&DocDiff {
            doc: changed,
            origin: LibraryOrigin {
                library: "rules".into(),
                item: "HDI".into()
            },
            missing: false
        }));
        assert!(diffs.iter().any(|d| d.doc == gone && d.missing));
        assert!(!diffs.iter().any(|d| d.doc == same || d.doc == bom));
        assert!(docs_differing(&ws, 7, &dir).is_empty());
    }

    #[test]
    fn saving_over_a_user_item_updates_the_library() {
        let dir = temp_dir("overwrite");
        let mut ws = workspace();
        let id = add(&mut ws, "R", DocKind::Rules(Box::new(RuleSet::default())));
        save_doc_to_library(&mut ws, id, &dir, "Mine", "one").unwrap();
        if let DocKind::Rules(r) = &mut ws.projects[0].docs.iter_mut().find(|d| d.id == id).unwrap().kind {
            r.name = "Changed".into();
        }
        assert_eq!(docs_differing(&ws, 0, &dir).len(), 1);
        save_doc_to_library(&mut ws, id, &dir, "Mine", "two").unwrap();
        assert!(docs_differing(&ws, 0, &dir).is_empty());
        assert_eq!(store::items(&dir, StoreKind::Rules).iter().filter(|i| i.name == "Mine").count(), 1);
    }

    /// Opens a user item for editing, changes it in the document, and Save puts it back in the library.
    #[test]
    fn library_item_opened_changed_and_saved_back() {
        let dir = temp_dir("bar-save");
        let mut ws = workspace();
        let data = store::builtin_items(StoreKind::Rules).remove(2).data;
        store::save_item(
            &dir,
            StoreKind::Rules,
            StoreItem {
                name: "Mine".into(),
                description: "d".into(),
                folder: String::new(),
                data,
            },
        )
        .unwrap();
        let id = open_library_item(&mut ws, &dir, StoreKind::Rules, "Mine").unwrap();
        // the hidden project holds the document; the visible one does not
        assert_eq!(ws.projects.len(), 2);
        assert!(is_library_items(&ws.projects[1]) && !is_library_items(&ws.projects[0]));
        assert_eq!(ws.projects[1].docs[0].name, "Library: Mine");
        assert_eq!(open_library_item(&mut ws, &dir, StoreKind::Rules, "Mine").unwrap(), id, "reused");
        assert_eq!(
            library_edit_of(&ws, &dir, id),
            Some(LibraryEdit {
                kind: StoreKind::Rules,
                item: "Mine".into(),
                embedded: false,
                changed: false
            })
        );
        if let DocKind::Rules(r) = &mut ws.projects[1].docs[0].kind {
            r.name = "Edited".into();
        }
        assert!(library_edit_of(&ws, &dir, id).unwrap().changed);
        assert_eq!(save_library_edit(&mut ws, &dir, id, None).unwrap(), "Mine");
        let stored = store::items(&dir, StoreKind::Rules).into_iter().find(|i| i.name == "Mine").unwrap();
        assert_eq!(stored.description, "d", "the description stays");
        assert_eq!(serde_json::from_value::<RuleSet>(stored.data).unwrap().name, "Edited");
        assert!(!library_edit_of(&ws, &dir, id).unwrap().changed);
        // a document of the visible project is not a library item
        let plain = add(&mut ws, "Plain", DocKind::Rules(Box::new(RuleSet::default())));
        assert!(library_edit_of(&ws, &dir, plain).is_none());
        assert!(save_library_edit(&mut ws, &dir, plain, None).is_err());
    }

    /// Save As makes a new item and leaves the one it came from; a name in use is refused.
    #[test]
    fn save_as_makes_a_new_item() {
        let dir = temp_dir("bar-saveas");
        let mut ws = workspace();
        let data = store::builtin_items(StoreKind::Rules).remove(2).data;
        store::save_item(
            &dir,
            StoreKind::Rules,
            StoreItem {
                name: "Mine".into(),
                description: String::new(),
                folder: String::new(),
                data,
            },
        )
        .unwrap();
        let id = open_library_item(&mut ws, &dir, StoreKind::Rules, "Mine").unwrap();
        assert_eq!(save_library_edit(&mut ws, &dir, id, Some(" Mine 2 ")).unwrap(), "Mine 2");
        assert_eq!(ws.projects[1].docs[0].name, "Library: Mine 2");
        assert_eq!(library_edit_of(&ws, &dir, id).unwrap().item, "Mine 2");
        let names: Vec<String> = store::items(&dir, StoreKind::Rules).into_iter().map(|i| i.name).collect();
        assert!(names.contains(&"Mine".to_string()) && names.contains(&"Mine 2".to_string()));
        assert!(save_library_edit(&mut ws, &dir, id, Some("HDI")).is_err(), "a built-in name");
        assert!(save_library_edit(&mut ws, &dir, id, Some("Mine")).is_err(), "a name in use");
    }

    /// Built-in items can't be saved over: Save fails and nothing is written; Save As makes a copy.
    #[test]
    fn built_in_items_are_not_saved_over() {
        let dir = temp_dir("bar-embedded");
        let mut ws = workspace();
        let id = open_library_item(&mut ws, &dir, StoreKind::Rules, "Default").unwrap();
        if let DocKind::Rules(r) = &mut ws.projects[1].docs[0].kind {
            r.name = "Changed".into();
        }
        let edit = library_edit_of(&ws, &dir, id).unwrap();
        assert!(edit.embedded && edit.changed);
        assert!(save_library_edit(&mut ws, &dir, id, None).is_err());
        assert!(save_library_edit(&mut ws, &dir, id, Some("Default")).is_err());
        assert!(!store::path(&dir, StoreKind::Rules).exists(), "nothing written");
        assert_eq!(save_library_edit(&mut ws, &dir, id, Some("Default copy")).unwrap(), "Default copy");
        assert!(store::items(&dir, StoreKind::Rules).iter().any(|i| i.name == "Default copy"));
        assert!(store::is_builtin(StoreKind::Rules, "Default"));
    }

    /// A stack-up item opened and not touched is not a change (the bar must not say "changed").
    #[test]
    fn opening_a_stackup_item_is_not_a_change() {
        let dir = temp_dir("bar-stackup-open");
        let mut ws = workspace();
        let id = open_library_item(&mut ws, &dir, StoreKind::Stackups, "2 layers 1.6 mm").unwrap();
        let edit = library_edit_of(&ws, &dir, id).unwrap();
        assert!(!edit.changed, "{edit:?}");
    }

    /// Variants have no document of their own here, so no hidden project is made for them.
    #[test]
    fn variants_are_not_opened_as_library_documents() {
        let dir = temp_dir("bar-variants");
        let mut ws = workspace();
        assert!(open_library_item(&mut ws, &dir, StoreKind::Variants, "Prod").is_err());
        assert_eq!(ws.projects.len(), 1);
    }
}
