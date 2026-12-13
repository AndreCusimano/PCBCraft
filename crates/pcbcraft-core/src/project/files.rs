//! The project as a set of files.
//!
//! Two zones on this computer: the system folder (`prefs.library_dir`: component libraries, sheet templates,
//! stack-ups, rules, output jobs, part types) and the projects folder (`prefs.workspace_dir`). A project
//! lives in its own folder inside the projects folder, and everything it uses sits in that folder, so the
//! folder can be copied or zipped as a whole.
//!
//! Layout of a project group:
//! - `<name>.DsnWrk` (JSON): `{layout, format, name, projects: [{file}]}`; `file` is the project
//!   file, relative to the group file (`<Folder>/<Project>.PrjPcb`). Written only for two or more projects.
//! - `<Folder>/` per project, holding:
//!   - `<Project>.PrjPcb` (JSON: the project's fields without documents, plus `format`, `next_id` and
//!     `documents: [{id, name, file}]`, where `file` is relative to the project folder);
//!   - one subfolder per kind of document (`doc_subfolder`, the folders of the Projects tree):
//!     `Source Documents/`, `Libs/`, `Templates/`, `Settings/`. A document file is JSON
//!     `{format, kind, id, data}`, where `data` is the serialized `DocKind`;
//!   - `Generated/` (the outputs of the project's output jobs, see `locations::outputs_folder`).
//!
//! A single project is saved and opened only as its `.PrjPcb` file (no group file); its folder is the folder
//! of that file. Saving one project under another name (`Name.DsnWrk`) writes `Name/Name.PrjPcb`. The next id
//! of the workspace is kept in each project file (`next_id`); an older file without it gets one past the
//! largest id in use.
//!
//! Older saves kept the documents flat, next to the project file. Their `file` entries are read as written.
//! The first save that writes such a project moves each document into its subfolder: the new file is
//! written first, the project file is updated, and only then is the old flat file renamed to `<name>.bak`
//! (never deleted). Files the layout does not know are never touched.
//!
//! Saving writes the project file always, and a document file only when it is modified (`DocState`),
//! missing, moved, or when the whole layout is written to a new place (`force_all`). Every write goes
//! through a temp file and a rename. The old single-file workspace (`.dws`, also the backups) is read by
//! `model::workspace_from_json`; `load_any` picks the reader from the file name.

use crate::model::{DocKind, Document, Project, Workspace, WORKSPACE_FORMAT};
use crate::project::store_ops::is_library_items;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Extension of the project group file.
pub const GROUP_EXT: &str = "DsnWrk";
/// Extension of the project file.
pub const PROJECT_EXT: &str = "PrjPcb";
/// Value of the `layout` key that marks a group file (old workspace files have no such key).
pub const LAYOUT_MARK: &str = "project-files";
/// Subfolder of a project's folder for the source documents (sheets, boards, assemblies, scripts, drawings).
pub const SOURCE_FOLDER: &str = "Source Documents";
/// Subfolder for the project library and the Bill of Materials documents.
pub const LIBS_FOLDER: &str = "Libs";
/// Subfolder for the sheet templates, stack-ups, rule sets and output jobs.
pub const TEMPLATES_FOLDER: &str = "Templates";
/// Subfolder for the settings documents (variants).
pub const SETTINGS_FOLDER: &str = "Settings";

/// The subfolder of a project's folder that holds a document of `kind`. Same grouping as the folders of the
/// Projects tree (`DocGroup`, which uses these names as titles); drawings have no tree folder and are kept
/// with the source documents.
pub fn doc_subfolder(kind: &DocKind) -> &'static str {
    match kind {
        DocKind::Sheet(_) | DocKind::Pcb(_) | DocKind::Assembly(_) | DocKind::Script(_) | DocKind::Drawing(_) => SOURCE_FOLDER,
        DocKind::Library(_) | DocKind::Bom | DocKind::LibDoc(_) => LIBS_FOLDER,
        DocKind::SheetTemplate(_) | DocKind::Stackup(_) | DocKind::Rules(_) | DocKind::OutJob(_) => TEMPLATES_FOLDER,
        DocKind::Variants => SETTINGS_FOLDER,
    }
}

/// Result of a load: the workspace and the messages to show (missing or unreadable files that were skipped).
#[derive(Debug)]
pub struct Loaded {
    pub ws: Workspace,
    pub messages: Vec<String>,
}

/// What a save wrote and what it left alone.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SaveReport {
    pub written: Vec<PathBuf>,
    pub kept: usize,
    pub removed: Vec<PathBuf>,
}

/// One document's file in the plan of a layout.
#[derive(Debug, Clone)]
pub struct PlannedDoc {
    /// Index into `Project::docs`.
    pub index: usize,
    pub id: u64,
    /// Name of the file, relative to the project folder.
    pub file: String,
    /// Full path of the file.
    pub path: PathBuf,
}

/// One project's files in the plan of a layout.
#[derive(Debug, Clone)]
pub struct PlannedProject {
    /// Index into `Workspace::projects`.
    pub index: usize,
    /// Folder of the project (the layout folder itself for a single project).
    pub dir: PathBuf,
    /// Full path of the project file.
    pub file: PathBuf,
    /// The project file as the group file names it (`Folder/Project.PrjPcb`), or the file name alone.
    pub rel_file: String,
    pub docs: Vec<PlannedDoc>,
}

/// Where a workspace is saved: the group file (None for a single project) and the files of each project.
#[derive(Debug, Clone)]
pub struct Layout {
    pub dir: PathBuf,
    pub group: Option<PathBuf>,
    pub projects: Vec<PlannedProject>,
}

pub fn is_group_path(path: &Path) -> bool {
    has_ext(path, GROUP_EXT)
}

pub fn is_project_path(path: &Path) -> bool {
    has_ext(path, PROJECT_EXT)
}

/// True for the two new layout files (group and single project); any other file is the old single-file format.
pub fn is_layout_path(path: &Path) -> bool {
    is_group_path(path) || is_project_path(path)
}

fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// The file a save of `path` writes: a single project keeps its `.PrjPcb` path, anything else is a group
/// file with the same name and the `.DsnWrk` extension (so an old `.dws` file is never overwritten).
pub fn layout_path(path: &Path, projects: usize) -> PathBuf {
    if projects == 1 {
        if is_project_path(path) {
            return path.to_path_buf();
        }
        // One project alone: its own .PrjPcb, in a folder named after the chosen name.
        let stem = safe_name(&path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), "Project");
        let folder = path.parent().unwrap_or(Path::new("")).join(&stem);
        return folder.join(format!("{stem}.{PROJECT_EXT}"));
    }
    path.with_extension(GROUP_EXT)
}

/// The project file a group file names when it holds exactly one project that is on disk. None for a
/// project file, an old single-file workspace, a group of two or more projects, or a group whose project
/// file is missing. A single-project group is opened and saved through that project file.
pub fn single_project_file(path: &Path) -> Option<PathBuf> {
    if !is_group_path(path) {
        return None;
    }
    let v = read_json(path).ok()?;
    if v.get("layout").and_then(Value::as_str) != Some(LAYOUT_MARK) {
        return None;
    }
    let entries = v.get("projects").and_then(Value::as_array)?;
    let [entry] = entries.as_slice() else { return None };
    let rel = entry.get("file").and_then(Value::as_str)?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let file = rel.split('/').fold(dir, |p, part| p.join(part));
    file.is_file().then_some(file)
}

/// Reads a file of any format: the new layout by its extension, otherwise the old single-file workspace.
pub fn load_any(path: &Path) -> Result<Loaded, String> {
    if is_layout_path(path) {
        return load_layout(path);
    }
    let s = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let ws = crate::model::workspace_from_json(&s)?;
    Ok(Loaded { ws, messages: vec![] })
}

/// Makes a file name out of a document or project name: characters that are not allowed in names are
/// replaced with '_'; an empty result becomes `fallback`.
pub fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let t = cleaned.trim().trim_matches('.').trim();
    if t.is_empty() {
        fallback.to_string()
    } else {
        t.to_string()
    }
}

/// `base`, or `base 2`, `base 3`... when the name is taken (case-insensitively); the name is then in `used`.
fn unique(base: String, used: &mut HashSet<String>) -> String {
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

/// "Sensor_V2.PrjPcb" -> "Sensor_V2" (the folder name of a project).
fn project_stem(name: &str) -> &str {
    let suffix = format!(".{PROJECT_EXT}");
    let at = name.len().wrapping_sub(suffix.len());
    if name.len() > suffix.len() && name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(&suffix) {
        &name[..at]
    } else {
        name
    }
}

/// The project file name of a project: its name, with `.PrjPcb` added when the name has none.
fn project_file_name(name: &str) -> String {
    let safe = safe_name(name, "Project");
    if has_ext(Path::new(&safe), PROJECT_EXT) {
        safe
    } else {
        format!("{safe}.{PROJECT_EXT}")
    }
}

/// Document files of one project: each in its kind's subfolder (`doc_subfolder`), named after the document.
/// The paths (with the subfolder) are unique within the project, case-insensitively.
fn plan_docs(project: &Project, dir: &Path) -> Vec<PlannedDoc> {
    let mut used = HashSet::new();
    project
        .docs
        .iter()
        .enumerate()
        .map(|(index, d)| {
            let file = unique(format!("{}/{}", doc_subfolder(&d.kind), safe_name(&d.name, "Document")), &mut used);
            PlannedDoc {
                index,
                id: d.id,
                path: dir.join(&file),
                file,
            }
        })
        .collect()
}

/// Indices of the projects a save writes: every project but the hidden Library Items project.
pub fn saved_projects(ws: &Workspace) -> Vec<usize> {
    (0..ws.projects.len()).filter(|&i| !is_library_items(&ws.projects[i])).collect()
}

/// The files a save of `ws` to `path` uses (`path` is taken as `layout_path` would).
pub fn plan_layout(ws: &Workspace, path: &Path) -> Layout {
    let saved = saved_projects(ws);
    let target = layout_path(path, saved.len());
    let dir = target.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    if is_project_path(&target) {
        let index = saved.first().copied().unwrap_or(0);
        let file = target.file_name().and_then(|n| n.to_str()).unwrap_or("Project.PrjPcb").to_string();
        let docs = plan_docs(&ws.projects[index], &dir);
        let planned = PlannedProject {
            index,
            dir: dir.clone(),
            file: target.clone(),
            rel_file: file,
            docs,
        };
        return Layout {
            dir,
            group: None,
            projects: vec![planned],
        };
    }
    let mut folders = HashSet::new();
    let projects = saved
        .into_iter()
        .map(|index| {
            let project = &ws.projects[index];
            let folder = unique(safe_name(project_stem(&project.name), "Project"), &mut folders);
            let file = project_file_name(&project.name);
            let pdir = dir.join(&folder);
            let docs = plan_docs(project, &pdir);
            PlannedProject {
                index,
                file: pdir.join(&file),
                rel_file: format!("{folder}/{file}"),
                dir: pdir,
                docs,
            }
        })
        .collect();
    Layout {
        dir,
        group: Some(target),
        projects,
    }
}

/// Writes `bytes` to `path` through a temp file next to it, then renames it over `path`.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().ok_or_else(|| format!("no file name in {}", path.display()))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let result = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Before a file is replaced, its current content is kept as "<name>.bak" (one copy).
fn keep_bak(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Ok(());
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let mut bak = path.file_name().unwrap_or_default().to_os_string();
    bak.push(".bak");
    write_atomic(&path.with_file_name(bak), &bytes)
}

/// Moves an old flat document file aside as "<name>.bak" (then "<name>.1.bak", ... when that exists, so no
/// earlier backup is overwritten). Returns the new path.
fn retire_legacy(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut n = 0;
    loop {
        let bak = if n == 0 { format!("{name}.bak") } else { format!("{name}.{n}.bak") };
        let target = path.with_file_name(bak);
        if !target.exists() {
            fs::rename(path, &target).map_err(|e| format!("could not move {} aside: {e}", path.display()))?;
            return Ok(target);
        }
        n += 1;
    }
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    keep_bak(path)?;
    write_atomic(path, text.as_bytes())
}

/// The document file: `{format, kind, id, data}`; `kind` is the variant name of the `DocKind`.
fn doc_value(d: &Document) -> Result<Value, String> {
    let data = serde_json::to_value(&d.kind).map_err(|e| e.to_string())?;
    let kind = match &data {
        Value::String(s) => s.clone(),
        Value::Object(o) => o.keys().next().cloned().unwrap_or_default(),
        _ => String::new(),
    };
    Ok(json!({"format": WORKSPACE_FORMAT, "kind": kind, "id": d.id, "data": data}))
}

/// The project file: the project's fields (all but `docs`), plus format, next id and the document list.
fn project_value(project: &Project, docs: &[PlannedDoc], next_id: u64) -> Result<Value, String> {
    let mut v = serde_json::to_value(project).map_err(|e| e.to_string())?;
    let obj = v.as_object_mut().ok_or("project is not an object")?;
    obj.remove("docs");
    obj.insert("format".into(), WORKSPACE_FORMAT.into());
    obj.insert("next_id".into(), next_id.into());
    let list: Vec<Value> = docs
        .iter()
        .map(|d| json!({"id": project.docs[d.index].id, "name": project.docs[d.index].name, "file": d.file}))
        .collect();
    obj.insert("documents".into(), Value::Array(list));
    Ok(v)
}

/// Document id -> file name, as the project file on disk names them (empty when there is none).
fn read_mapping(project_file: &Path) -> HashMap<u64, String> {
    let Ok(v) = read_json(project_file) else { return HashMap::new() };
    v.get("documents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| Some((d.get("id")?.as_u64()?, d.get("file")?.as_str()?.to_string())))
        .collect()
}

/// Saves the workspace to `path` (see the module notes). `modified(id)` tells which documents changed;
/// `force_all` writes every document (a new place, or a copy). Returns what was written.
pub fn save_layout(path: &Path, ws: &Workspace, modified: &dyn Fn(u64) -> bool, force_all: bool) -> Result<SaveReport, String> {
    if saved_projects(ws).is_empty() {
        return Err("There is no project to save".into());
    }
    if is_project_path(path) && saved_projects(ws).len() != 1 {
        return Err("A project file holds one project; save the project group instead".into());
    }
    let layout = plan_layout(ws, path);
    fs::create_dir_all(&layout.dir).map_err(|e| format!("could not create {}: {e}", layout.dir.display()))?;
    let mut report = SaveReport::default();
    for pp in &layout.projects {
        let project = &ws.projects[pp.index];
        fs::create_dir_all(&pp.dir).map_err(|e| format!("could not create {}: {e}", pp.dir.display()))?;
        let old = read_mapping(&pp.file);
        for d in &pp.docs {
            let same = old.get(&d.id).is_some_and(|f| *f == d.file) && d.path.is_file();
            if force_all || !same || modified(d.id) {
                if let Some(parent) = d.path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
                }
                write_json(&d.path, &doc_value(&project.docs[d.index])?)?;
                report.written.push(d.path.clone());
            } else {
                report.kept += 1;
            }
        }
        write_json(&pp.file, &project_value(project, &pp.docs, ws.next_id)?)?;
        report.written.push(pp.file.clone());
        // Documents that were renamed or removed: their old files are ours, so they go. A flat file of an
        // older save (no subfolder) is only moved aside as "<name>.bak", never deleted.
        let current: HashSet<&str> = pp.docs.iter().map(|d| d.file.as_str()).collect();
        for f in old.values() {
            if current.contains(f.as_str()) {
                continue;
            }
            let p = pp.dir.join(f);
            if !p.is_file() {
                continue;
            }
            if f.contains('/') {
                if fs::remove_file(&p).is_ok() {
                    report.removed.push(p);
                }
            } else {
                report.removed.push(retire_legacy(&p)?);
            }
        }
    }
    if let Some(group) = &layout.group {
        let entries: Vec<Value> = layout.projects.iter().map(|p| json!({"file": p.rel_file})).collect();
        let v = json!({
            "layout": LAYOUT_MARK,
            "format": WORKSPACE_FORMAT,
            "name": ws.name,
            "projects": entries,
        });
        write_json(group, &v)?;
        report.written.push(group.clone());
    }
    Ok(report)
}

/// The files of a project folder for a zip archive: `(entry name, bytes)`, with the entry names starting
/// with the folder's name (`Folder/Source Documents/Main.SchDoc`). Subfolders are included; backup files
/// (`.bak`), temp files (`.tmp`) and hidden files are left out. The folder itself is not changed.
pub fn project_export_entries(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let root = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Project".into());
    let mut files = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let rd = fs::read_dir(&folder).map_err(|e| format!("could not read {}: {e}", folder.display()))?;
        for entry in rd.flatten() {
            let p = entry.path();
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file()
                && !p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("bak") || e.eq_ignore_ascii_case("tmp"))
            {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut entries = vec![];
    for p in files {
        let rel = p.strip_prefix(dir).map_err(|e| e.to_string())?;
        let name = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let bytes = fs::read(&p).map_err(|e| format!("could not read {}: {e}", p.display()))?;
        entries.push((format!("{root}/{name}"), bytes));
    }
    Ok(entries)
}

/// The `.bak` copies the app wrote next to the files of the workspace saved at `path`: `<name>.bak` and
/// `<name>.N.bak`, where `<name>` is a file the layout writes (the group file, a project file, or a document
/// file the project file names). Only the group folder, each project folder and its document subfolders are
/// looked into, not recursively. Any other file is never listed. Empty when `path` is not a layout file.
pub fn app_backup_files(ws: &Workspace, path: &Path) -> Vec<PathBuf> {
    if !is_layout_path(path) {
        return vec![];
    }
    let layout = plan_layout(ws, path);
    let mut out = vec![];
    if let Some(group) = &layout.group {
        let name = group.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = group.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        out.extend(bak_copies_in(&dir, &HashSet::from([name])));
    }
    for pp in &layout.projects {
        let mut known: HashSet<String> = HashSet::new();
        known.insert(pp.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        // The documents of the workspace and the ones the project file on disk names (a removed one still has its copies).
        let on_disk = read_mapping(&pp.file);
        let doc_names = pp.docs.iter().map(|d| d.file.clone()).chain(on_disk.into_values());
        known.extend(doc_names.map(|f| f.rsplit('/').next().unwrap_or(&f).to_string()));
        let folders = [
            pp.dir.clone(),
            pp.dir.join(SOURCE_FOLDER),
            pp.dir.join(LIBS_FOLDER),
            pp.dir.join(TEMPLATES_FOLDER),
            pp.dir.join(SETTINGS_FOLDER),
        ];
        for folder in folders {
            out.extend(bak_copies_in(&folder, &known));
        }
    }
    out
}

/// The files of `folder` named `<known>.bak` or `<known>.N.bak` (N a number).
fn bak_copies_in(folder: &Path, known: &HashSet<String>) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(folder) else { return vec![] };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return false };
            let Some(base) = name.strip_suffix(".bak") else { return false };
            if known.contains(base) {
                return true;
            }
            match base.rsplit_once('.') {
                Some((stem, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => known.contains(stem),
                _ => false,
            }
        })
        .collect()
}

fn read_json(path: &Path) -> Result<Value, String> {
    let s = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

/// Checks the `format` of a file written by this or an older version of the layout.
fn check_format(v: &Value, what: &str) -> Result<(), String> {
    let format = v.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format > WORKSPACE_FORMAT as u64 {
        return Err(format!(
            "{what} was saved by a newer PCBCraft (format {format}); this version reads format {WORKSPACE_FORMAT}."
        ));
    }
    Ok(())
}

/// Reads a document file; the error text is shown as a message.
fn load_doc(path: &Path, id: u64) -> Result<DocKind, String> {
    let v = read_json(path)?;
    check_format(&v, "This document")?;
    let file_id = v.get("id").and_then(Value::as_u64);
    if file_id != Some(id) {
        return Err(format!("it holds document {file_id:?}, not {id}"));
    }
    let mut data = v.get("data").cloned().ok_or("no data")?;
    if v.get("format").and_then(Value::as_u64).unwrap_or(0) <= 5 {
        if let Some(pcb) = data.get_mut("Pcb") {
            crate::model::migrate_pcb_v5_v6(pcb);
        }
    }
    // Format 19 changed the pad shapes (see `model::migrate_v18_v19`).
    if v.get("format").and_then(Value::as_u64).unwrap_or(0) <= 18 {
        crate::model::footprint::migrate_pad_shapes(&mut data);
    }
    // Format 31 moves a board's courtyard drawn on Mechanical 15 to Top Courtyard (see `model::migrate_v30_v31`).
    if v.get("format").and_then(Value::as_u64).unwrap_or(0) <= 30 {
        if let Some(pcb) = data.get_mut("Pcb") {
            crate::model::migrate_pcb_v30_v31(pcb);
        }
    }
    // Format 32 moves the footprint fab graphics to the assembly layers and panel routes (see `model::migrate_v31_v32`).
    if v.get("format").and_then(Value::as_u64).unwrap_or(0) <= 31 {
        if let Some(pcb) = data.get_mut("Pcb") {
            crate::model::migrate_pcb_v31_v32(pcb);
        }
    }
    // Format 33 moves a board's rooms from their copper layer to their side (see `model::migrate_v32_v33`).
    if v.get("format").and_then(Value::as_u64).unwrap_or(0) <= 32 {
        if let Some(pcb) = data.get_mut("Pcb") {
            crate::model::migrate_pcb_v32_v33(pcb);
        }
    }
    serde_json::from_value(data).map_err(|e| e.to_string())
}

/// Reads one project file and its documents. Missing or unreadable documents are skipped and reported.
/// Returns the project, its next id and the messages.
fn load_project_file(path: &Path, name_for_messages: &str) -> Result<(Project, u64, Vec<String>), String> {
    let mut v = read_json(path).map_err(|e| format!("Project {name_for_messages} could not be read: {e}"))?;
    check_format(&v, "This project")?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let obj = v.as_object_mut().ok_or("project file is not an object")?;
    let listed = obj.remove("documents").unwrap_or(Value::Array(vec![]));
    let next_id = obj.get("next_id").and_then(Value::as_u64).unwrap_or(0);
    obj.remove("next_id");
    obj.remove("format");
    obj.insert("docs".into(), Value::Array(vec![]));
    let mut project: Project = serde_json::from_value(v).map_err(|e| format!("Project {name_for_messages}: {e}"))?;
    let mut messages = vec![];
    let mut docs = vec![];
    for d in listed.as_array().into_iter().flatten() {
        let id = d.get("id").and_then(Value::as_u64).unwrap_or(0);
        let name = d.get("name").and_then(Value::as_str).unwrap_or("?").to_string();
        let Some(file) = d.get("file").and_then(Value::as_str) else {
            messages.push(format!("Document {name} of project {name_for_messages} has no file name and was skipped."));
            continue;
        };
        let dpath = dir.join(file);
        if !dpath.is_file() {
            messages.push(format!(
                "Document {name} of project {name_for_messages} is missing ({}) and was skipped.",
                dpath.display()
            ));
            continue;
        }
        match load_doc(&dpath, id) {
            Ok(kind) => docs.push(Document { id, name, kind }),
            Err(e) => messages.push(format!(
                "Document {name} of project {name_for_messages} could not be read ({}): {e}. It was skipped.",
                dpath.display()
            )),
        }
    }
    project.docs = docs;
    Ok((project, next_id, messages))
}

/// Loads a `.DsnWrk` group or a `.PrjPcb` project file.
pub fn load_layout(path: &Path) -> Result<Loaded, String> {
    if is_project_path(path) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("Project").to_string();
        let (project, next_id, messages) = load_project_file(path, &name)?;
        let mut ws = Workspace {
            name: project.name.clone(),
            projects: vec![project],
            next_id,
            format: WORKSPACE_FORMAT,
        };
        finish(&mut ws);
        return Ok(Loaded { ws, messages });
    }
    let v = read_json(path)?;
    if v.get("layout").and_then(Value::as_str) != Some(LAYOUT_MARK) {
        return Err("not a project group file".into());
    }
    check_format(&v, "This project group")?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = v.get("name").and_then(Value::as_str).unwrap_or("Project Group").to_string();
    // Groups saved before the next id moved into the project files keep it here; it is the fallback.
    let mut ws = Workspace {
        name,
        projects: vec![],
        next_id: v.get("next_id").and_then(Value::as_u64).unwrap_or(0),
        format: WORKSPACE_FORMAT,
    };
    let mut messages = vec![];
    for entry in v.get("projects").and_then(Value::as_array).into_iter().flatten() {
        let Some(rel) = entry.get("file").and_then(Value::as_str) else {
            messages.push("A project entry of the group has no file and was skipped.".into());
            continue;
        };
        let ppath = rel.split('/').fold(dir.clone(), |p, part| p.join(part));
        if !ppath.is_file() {
            messages.push(format!("Project file {} is missing and was skipped.", ppath.display()));
            continue;
        }
        let label = ppath.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        match load_project_file(&ppath, &label) {
            Ok((project, next_id, msgs)) => {
                ws.next_id = ws.next_id.max(next_id);
                ws.projects.push(project);
                messages.extend(msgs);
            }
            Err(e) => messages.push(format!("{e}. The project was skipped.")),
        }
    }
    finish(&mut ws);
    Ok(Loaded { ws, messages })
}

/// The next id that is free: one past the largest document id and part or footprint uid in use.
pub fn next_free_id(ws: &Workspace) -> u64 {
    let mut max = 0;
    for project in &ws.projects {
        for doc in &project.docs {
            max = max.max(doc.id);
            match &doc.kind {
                DocKind::Sheet(s) => max = s.parts.iter().map(|p| p.uid).fold(max, u64::max),
                DocKind::Pcb(p) => max = p.footprints.iter().map(|f| f.uid).fold(max, u64::max),
                _ => {}
            }
        }
    }
    max + 1
}

/// The same finishing steps as `workspace_from_json`: definitions filled in, uids assigned, and the next id
/// moved past every id in use (a file without a next id gets one this way).
fn finish(ws: &mut Workspace) {
    ws.next_id = ws.next_id.max(next_free_id(ws));
    for project in &mut ws.projects {
        for doc in &mut project.docs {
            match &mut doc.kind {
                DocKind::Sheet(s) => s.ensure_defs(),
                DocKind::Pcb(pcb) => pcb.ensure_defs(),
                _ => {}
            }
        }
    }
    ws.assign_uids();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;

    /// A fresh folder under the system temp dir for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-files-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text<T: serde::Serialize>(v: &T) -> String {
        serde_json::to_string_pretty(v).unwrap()
    }

    fn demo() -> Workspace {
        let mut ws = demo_workspace();
        ws.format = WORKSPACE_FORMAT;
        ws
    }

    fn all_modified(_: u64) -> bool {
        true
    }

    fn none_modified(_: u64) -> bool {
        false
    }

    fn written_names(r: &SaveReport) -> Vec<String> {
        let mut v: Vec<String> = r.written.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn demo_round_trips_through_the_layout() {
        let dir = scratch("roundtrip");
        let group = dir.join("Project Group 1.DsnWrk");
        let ws = demo();
        save_layout(&group, &ws, &all_modified, true).unwrap();
        assert!(dir.join("DemoBoard").join("DemoBoard.PrjPcb").is_file());
        assert!(dir.join("DemoBoard").join("Source Documents").join("DemoBoard.PcbDoc").is_file());
        assert!(dir.join("Sensor_V2").join("Source Documents").join("Sensor_V2.SchDoc").is_file());
        assert!(dir.join("DemoBoard").join("Libs").join("BOM.BomDoc").is_file());
        assert!(!dir.join("DemoBoard").join("DemoBoard.PcbDoc").exists(), "no flat document files");
        let loaded = load_any(&group).unwrap();
        assert!(loaded.messages.is_empty(), "{:?}", loaded.messages);
        assert_eq!(text(&loaded.ws), text(&ws));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_modified_documents_are_rewritten() {
        let dir = scratch("modified");
        let group = dir.join("Group.DsnWrk");
        let mut ws = demo();
        save_layout(&group, &ws, &all_modified, true).unwrap();

        // Nothing modified: only the project file and the group file are written.
        let r = save_layout(&group, &ws, &none_modified, false).unwrap();
        assert_eq!(r.kept, 6, "{r:?}");
        assert_eq!(written_names(&r), vec!["DemoBoard.PrjPcb", "Group.DsnWrk", "Sensor_V2.PrjPcb"]);

        // One document modified: it is rewritten with the project and group file.
        let id = 2; // DemoBoard.PcbDoc
        if let DocKind::Pcb(pcb) = &mut ws.projects[1].docs[1].kind {
            pcb.outline = None;
        }
        let r = save_layout(&group, &ws, &|i| i == id, false).unwrap();
        assert_eq!(r.kept, 5, "{r:?}");
        assert_eq!(
            written_names(&r),
            vec!["DemoBoard.PcbDoc", "DemoBoard.PrjPcb", "Group.DsnWrk", "Sensor_V2.PrjPcb"]
        );
        let loaded = load_any(&group).unwrap();
        assert_eq!(text(&loaded.ws), text(&ws));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_document_moves_its_file() {
        let dir = scratch("rename");
        let group = dir.join("Group.DsnWrk");
        let mut ws = demo();
        save_layout(&group, &ws, &all_modified, true).unwrap();
        ws.projects[1].docs[0].name = "Renamed.SchDoc".into();
        let r = save_layout(&group, &ws, &none_modified, false).unwrap();
        let src = dir.join("DemoBoard").join("Source Documents");
        assert!(src.join("Renamed.SchDoc").is_file());
        assert!(!src.join("DemoBoard.SchDoc").exists());
        assert_eq!(r.removed.len(), 1, "{r:?}");
        assert_eq!(text(&load_any(&group).unwrap().ws), text(&ws));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_removed_document_loses_its_file() {
        let dir = scratch("remove");
        let group = dir.join("Group.DsnWrk");
        let mut ws = demo();
        save_layout(&group, &ws, &all_modified, true).unwrap();
        ws.projects[1].docs.retain(|d| d.name != "Script1.pas");
        let r = save_layout(&group, &ws, &none_modified, false).unwrap();
        assert!(!dir.join("DemoBoard").join("Source Documents").join("Script1.pas").exists());
        assert_eq!(r.removed.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_document_is_reported_and_skipped() {
        let dir = scratch("missing");
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &demo(), &all_modified, true).unwrap();
        fs::remove_file(dir.join("DemoBoard").join("Libs").join("BOM.BomDoc")).unwrap();
        let loaded = load_any(&group).unwrap();
        assert_eq!(loaded.messages.len(), 1, "{:?}", loaded.messages);
        assert!(loaded.messages[0].contains("BOM.BomDoc") && loaded.messages[0].contains("missing"));
        let demo_project = loaded.ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        assert_eq!(demo_project.docs.len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_project_file_is_reported_and_skipped() {
        let dir = scratch("missing-project");
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &demo(), &all_modified, true).unwrap();
        fs::remove_file(dir.join("Sensor_V2").join("Sensor_V2.PrjPcb")).unwrap();
        let loaded = load_any(&group).unwrap();
        assert_eq!(loaded.ws.projects.len(), 1);
        assert_eq!(loaded.messages.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_single_file_still_opens() {
        let dir = scratch("old");
        let old = dir.join("Old.dws");
        fs::write(&old, serde_json::to_string_pretty(&demo()).unwrap()).unwrap();
        let loaded = load_any(&old).unwrap();
        assert!(loaded.messages.is_empty());
        assert_eq!(text(&loaded.ws), text(&demo()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_fixtures_still_open() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for name in ["workspace_v0.json", "workspace_v1.json"] {
            let loaded = load_any(&base.join(name)).unwrap();
            assert!(!loaded.ws.projects.is_empty(), "{name}");
        }
    }

    #[test]
    fn first_save_of_an_old_file_writes_next_to_it_and_keeps_the_old_file() {
        let dir = scratch("upgrade");
        let old = dir.join("Old.dws");
        let old_bytes = serde_json::to_string_pretty(&demo()).unwrap();
        fs::write(&old, &old_bytes).unwrap();
        let loaded = load_any(&old).unwrap();
        let target = layout_path(&old, loaded.ws.projects.len());
        assert_eq!(target, dir.join("Old.DsnWrk"));
        let r = save_layout(&target, &loaded.ws, &none_modified, true).unwrap();
        assert!(r.written.len() >= 6);
        assert_eq!(fs::read_to_string(&old).unwrap(), old_bytes);
        assert_eq!(text(&load_any(&target).unwrap().ws), text(&demo()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_project_file_round_trips() {
        let dir = scratch("single");
        let mut ws = demo();
        let project = ws.projects.remove(1);
        ws.projects = vec![project];
        let path = dir.join("DemoBoard.PrjPcb");
        save_layout(&path, &ws, &all_modified, true).unwrap();
        assert!(dir.join("Source Documents").join("DemoBoard.PcbDoc").is_file());
        let loaded = load_any(&path).unwrap();
        assert!(loaded.messages.is_empty());
        assert_eq!(text(&loaded.ws.projects[0]), text(&ws.projects[0]));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Writes `ws` the way the saves before the subfolders did: every document flat in its project folder,
    /// the `file` entries naming the flat files.
    fn write_flat(group: &Path, ws: &Workspace) {
        let layout = plan_layout(ws, group);
        for pp in &layout.projects {
            let project = &ws.projects[pp.index];
            fs::create_dir_all(&pp.dir).unwrap();
            let mut flat = vec![];
            for d in &pp.docs {
                let name = d.file.rsplit('/').next().unwrap().to_string();
                let path = pp.dir.join(&name);
                fs::write(&path, text(&doc_value(&project.docs[d.index]).unwrap())).unwrap();
                flat.push(PlannedDoc { file: name, path, ..d.clone() });
            }
            fs::write(&pp.file, text(&project_value(project, &flat, ws.next_id).unwrap())).unwrap();
        }
        if let Some(g) = &layout.group {
            let entries: Vec<Value> = layout.projects.iter().map(|p| json!({"file": p.rel_file})).collect();
            let v = json!({"layout": LAYOUT_MARK, "format": WORKSPACE_FORMAT, "name": ws.name, "next_id": ws.next_id, "projects": entries});
            fs::write(g, text(&v)).unwrap();
        }
    }

    #[test]
    fn an_old_flat_project_loads_and_is_moved_into_subfolders_on_save() {
        let dir = scratch("flat-migrate");
        let group = dir.join("Group.DsnWrk");
        let ws = demo();
        write_flat(&group, &ws);
        assert!(dir.join("DemoBoard").join("DemoBoard.PcbDoc").is_file());

        let loaded = load_any(&group).unwrap();
        assert!(loaded.messages.is_empty(), "{:?}", loaded.messages);
        assert_eq!(text(&loaded.ws), text(&ws), "the flat layout reads as before");

        // A file the layout does not know is in the folder: it must stay.
        fs::write(dir.join("DemoBoard").join("notes.txt"), b"keep me").unwrap();
        let r = save_layout(&group, &loaded.ws, &none_modified, false).unwrap();
        let project_dir = dir.join("DemoBoard");
        assert!(project_dir.join("Source Documents").join("DemoBoard.PcbDoc").is_file());
        assert!(project_dir.join("Libs").join("BOM.BomDoc").is_file());
        assert!(!project_dir.join("DemoBoard.PcbDoc").exists(), "the flat file is moved aside");
        assert!(project_dir.join("DemoBoard.PcbDoc.bak").is_file(), "the old flat file is kept as .bak");
        assert_eq!(fs::read(project_dir.join("notes.txt")).unwrap(), b"keep me");
        assert!(r.removed.iter().all(|p| p.extension().is_some_and(|e| e == "bak")), "{:?}", r.removed);

        // The project file now names the subfolders, and the workspace reads back equal.
        let pf = read_json(&project_dir.join("DemoBoard.PrjPcb")).unwrap();
        let files: Vec<&str> = pf["documents"].as_array().unwrap().iter().map(|d| d["file"].as_str().unwrap()).collect();
        assert!(files.iter().all(|f| f.contains('/')), "{files:?}");
        assert_eq!(text(&load_any(&group).unwrap().ws), text(&ws));

        // A second save finds nothing to migrate.
        let again = save_layout(&group, &ws, &none_modified, false).unwrap();
        assert_eq!(again.kept, 6, "{again:?}");
        assert!(again.removed.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_old_flat_single_project_moves_its_documents_too() {
        let dir = scratch("flat-single");
        let mut ws = demo();
        let project = ws.projects.remove(1);
        ws.projects = vec![project];
        let path = dir.join("DemoBoard.PrjPcb");
        write_flat(&path, &ws);
        let loaded = load_any(&path).unwrap();
        assert_eq!(text(&loaded.ws.projects[0]), text(&ws.projects[0]));
        save_layout(&path, &loaded.ws, &none_modified, false).unwrap();
        assert!(dir.join("Source Documents").join("DemoBoard.PcbDoc").is_file());
        assert!(dir.join("DemoBoard.PcbDoc.bak").is_file());
        assert_eq!(text(&load_any(&path).unwrap().ws.projects[0]), text(&ws.projects[0]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_flat_copy_gets_a_numbered_backup() {
        let dir = scratch("flat-bak");
        fs::write(dir.join("Old.SchDoc.bak"), b"older").unwrap();
        fs::write(dir.join("Old.SchDoc"), b"flat").unwrap();
        let p = retire_legacy(&dir.join("Old.SchDoc")).unwrap();
        assert_eq!(p, dir.join("Old.SchDoc.1.bak"));
        assert_eq!(fs::read(dir.join("Old.SchDoc.bak")).unwrap(), b"older", "the earlier backup is not overwritten");
        assert_eq!(fs::read(&p).unwrap(), b"flat");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_export_holds_the_subfolders_and_no_backups() {
        let dir = scratch("export");
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &demo(), &all_modified, true).unwrap();
        let project_dir = dir.join("DemoBoard");
        fs::write(project_dir.join("DemoBoard.PrjPcb.bak"), b"old").unwrap();
        fs::write(project_dir.join(".DS_Store"), b"junk").unwrap();
        fs::create_dir_all(project_dir.join("Generated")).unwrap();
        fs::write(project_dir.join("Generated").join("DemoBoard-BOM.csv"), b"a,b").unwrap();

        let entries = project_export_entries(&project_dir).unwrap();
        let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"DemoBoard/DemoBoard.PrjPcb"), "{names:?}");
        assert!(names.contains(&"DemoBoard/Source Documents/DemoBoard.PcbDoc"), "{names:?}");
        assert!(names.contains(&"DemoBoard/Libs/BOM.BomDoc"), "{names:?}");
        assert!(names.contains(&"DemoBoard/Generated/DemoBoard-BOM.csv"), "{names:?}");
        assert!(names.iter().all(|n| !n.ends_with(".bak") && !n.contains(".DS_Store")), "{names:?}");

        // The archive reads back with the same names and bytes.
        let bytes = crate::util::zip::write(&entries);
        assert_eq!(crate::util::zip::read(&bytes).unwrap(), entries);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_format_is_refused() {
        let dir = scratch("newer");
        let group = dir.join("Group.DsnWrk");
        fs::write(&group, r#"{"layout":"project-files","format":99,"name":"x","projects":[]}"#).unwrap();
        assert!(load_any(&group).unwrap_err().contains("newer"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The demo workspace plus the hidden Library Items project with one document in it.
    fn with_hidden_project() -> (Workspace, usize) {
        let mut ws = demo_workspace();
        ws.format = WORKSPACE_FORMAT;
        let visible = saved_projects(&ws).len();
        let id = ws.next_id;
        ws.next_id += 1;
        let mut hidden = Project::new(crate::project::store_ops::LIB_ITEMS_PROJECT.into());
        hidden.docs.push(Document {
            id,
            name: "Library: HDI".into(),
            kind: DocKind::Rules(Box::new(crate::model::RuleSet::default())),
        });
        ws.projects.push(hidden);
        (ws, visible)
    }

    #[test]
    fn the_hidden_library_items_project_is_not_saved() {
        let (ws, visible) = with_hidden_project();
        assert_eq!(saved_projects(&ws).len(), visible);
        let dir = scratch("hidden-lib");
        let path = dir.join("Work.DsnWrk");
        let report = save_layout(&path, &ws, &all_modified, true).unwrap();
        assert!(
            report.written.iter().all(|p| !p.to_string_lossy().contains("Library Items")),
            "{:?}",
            report.written
        );
        assert!(!dir.join("Library Items").exists());
        // the group file names the visible projects only, and loads back without the hidden one
        let loaded = load_layout(&path).unwrap();
        assert_eq!(loaded.ws.projects.len(), visible);
        assert!(loaded.ws.projects.iter().all(|p| !crate::project::store_ops::is_library_items(p)));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The demo workspace with its first project only (Sensor_V2).
    fn one_project() -> Workspace {
        let mut ws = demo();
        let first = ws.projects.remove(0);
        ws.projects = vec![first];
        ws
    }

    #[test]
    fn a_single_project_saves_without_a_group_file() {
        let dir = scratch("single-no-group");
        let asked = dir.join("Amp.DsnWrk");
        let target = layout_path(&asked, 1);
        assert_eq!(target, dir.join("Amp").join("Amp.PrjPcb"));
        assert_eq!(
            layout_path(&dir.join("Two.DsnWrk"), 2),
            dir.join("Two.DsnWrk"),
            "two projects keep the group file"
        );
        let r = save_layout(&target, &one_project(), &all_modified, true).unwrap();
        assert!(r.written.iter().all(|p| p.extension().is_some_and(|e| e != "DsnWrk")), "{:?}", r.written);
        assert!(!asked.exists() && !dir.join("Amp.DsnWrk").exists());
        assert!(dir.join("Amp").join("Amp.PrjPcb").is_file());
        assert!(dir.join("Amp").join("Source Documents").join("Sensor_V2.SchDoc").is_file());
        let loaded = load_any(&target).unwrap();
        assert_eq!(text(&loaded.ws.projects[0]), text(&one_project().projects[0]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_id_round_trips_in_the_project_file() {
        let dir = scratch("next-id");
        let path = dir.join("Sensor.PrjPcb");
        let mut ws = one_project();
        ws.next_id = 77;
        save_layout(&path, &ws, &all_modified, true).unwrap();
        assert_eq!(read_json(&path).unwrap()["next_id"], 77);
        assert_eq!(load_any(&path).unwrap().ws.next_id, 77);

        // A project file without a next id gets one past the largest id in use.
        let mut v = read_json(&path).unwrap();
        v.as_object_mut().unwrap().remove("next_id");
        fs::write(&path, text(&v)).unwrap();
        let loaded = load_any(&path).unwrap();
        assert_eq!(loaded.ws.next_id, next_free_id(&ws), "one past the largest document id or uid");
        assert!(loaded.ws.next_id > 0);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Rewrites a two-project group file so that it names only its first project, with a group next id
    /// (the layout before the next id moved into the project files).
    fn make_old_single_group(group: &Path, next_id: u64) {
        let mut v = read_json(group).unwrap();
        let first = v["projects"][0].clone();
        v["projects"] = json!([first]);
        v["next_id"] = next_id.into();
        fs::write(group, text(&v)).unwrap();
    }

    #[test]
    fn an_old_group_with_one_project_opens_and_resaves_as_its_project_file() {
        let dir = scratch("old-one");
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &demo(), &all_modified, true).unwrap();
        make_old_single_group(&group, 500);
        let prj = single_project_file(&group).expect("the group names one project on disk");
        assert_eq!(prj, dir.join("Sensor_V2").join("Sensor_V2.PrjPcb"));

        let loaded = load_any(&group).unwrap();
        assert_eq!(loaded.ws.projects.len(), 1);
        assert!(loaded.ws.next_id >= 500, "the group's next id is kept as the fallback");
        let group_bytes = fs::read(&group).unwrap();

        let target = layout_path(&prj, loaded.ws.projects.len());
        assert_eq!(target, prj, "the project file is the save target");
        let r = save_layout(&target, &loaded.ws, &none_modified, false).unwrap();
        assert_eq!(written_names(&r), vec!["Sensor_V2.PrjPcb"], "only the project file is written");
        assert_eq!(fs::read(&group).unwrap(), group_bytes, "the group file is left alone");
        assert_eq!(read_json(&prj).unwrap()["next_id"], loaded.ws.next_id);
        assert_eq!(text(&load_any(&prj).unwrap().ws.projects[0]), text(&demo().projects[0]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_group_of_two_projects_is_not_a_single_project_file() {
        let dir = scratch("two-group");
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &demo(), &all_modified, true).unwrap();
        assert!(single_project_file(&group).is_none());
        assert!(
            single_project_file(&dir.join("Sensor_V2").join("Sensor_V2.PrjPcb")).is_none(),
            "a project file is not a group"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_backup_files_lists_only_the_copies_the_app_wrote() {
        let dir = scratch("bak-list");
        let group = dir.join("Group.DsnWrk");
        let ws = demo();
        save_layout(&group, &ws, &all_modified, true).unwrap();
        let demo_dir = dir.join("DemoBoard");
        let src = demo_dir.join("Source Documents");
        fs::create_dir_all(demo_dir.join("Generated")).unwrap();
        let mine = [
            dir.join("Group.DsnWrk.bak"),
            demo_dir.join("DemoBoard.PrjPcb.bak"),
            src.join("DemoBoard.PcbDoc.bak"),
            src.join("DemoBoard.PcbDoc.2.bak"),
            demo_dir.join("Libs").join("BOM.BomDoc.bak"),
            dir.join("Sensor_V2").join("Source Documents").join("Sensor_V2.SchDoc.bak"),
        ];
        let others = [
            demo_dir.join("notes.bak"),
            src.join("my notes.bak"),
            src.join("Script1.pas"),
            demo_dir.join("Generated").join("DemoBoard.PcbDoc.bak"),
            demo_dir.join("Generated").join("DemoBoard-BOM.csv"),
        ];
        for f in mine.iter().chain(others.iter()) {
            fs::write(f, b"x").unwrap();
        }
        let mut found = app_backup_files(&ws, &group);
        found.sort();
        let mut want = mine.to_vec();
        want.sort();
        assert_eq!(found, want);
        assert!(app_backup_files(&ws, &dir.join("Old.dws")).is_empty(), "an old single file has no layout");
        let _ = fs::remove_dir_all(&dir);
    }
}
