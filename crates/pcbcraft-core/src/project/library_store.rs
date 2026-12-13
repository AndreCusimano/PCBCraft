//! General library store of reusable project documents: stack-ups, rule sets,
//! output jobs, drawing templates and assembly templates, kept as JSON files in the library folder
//! next to `Components.json`. Built-in items come from code and are never written to the files.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::file_cache::FileCache;
use crate::model::{Assembly, Drawing, DrawingSheet, OutputItem, OutputJob, OutputKind, RuleKind, RuleSet, Stackup};
use crate::units::Nm;

/// Format written to the store files: `{format, items: [{name, description, data}]}`.
pub const STORE_FORMAT: u32 = 1;

/// Kinds of reusable documents in the general library and their file names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreKind {
    Stackups,
    Rules,
    Outputs,
    Drawings,
    Assemblies,
    /// Reusable design blocks.
    Snippets,
    /// Sheet templates.
    Templates,
    /// The impedance profiles of a stack (`Vec<ImpedanceProfile>`, one item per saved set).
    ImpedanceProfiles,
    /// The via types (drill pairs) of a stack (`Vec<DrillPair>`).
    ViaTypes,
    /// Variant configurations of a project (`Vec<Variant>`: the names, and per component its Type and
    /// parameter overrides in each variant), saved from and loaded into the Variants document.
    Variants,
    /// Component templates (`crate::part_types::PartType`): the parameter table of each kind of component.
    /// One per library folder (`Templates.json`); the library's components name them by `component_type`.
    PartTypes,
}

impl StoreKind {
    pub const ALL: [StoreKind; 11] = [
        StoreKind::Stackups,
        StoreKind::Rules,
        StoreKind::Outputs,
        StoreKind::Drawings,
        StoreKind::Assemblies,
        StoreKind::Snippets,
        StoreKind::Templates,
        StoreKind::ImpedanceProfiles,
        StoreKind::ViaTypes,
        StoreKind::Variants,
        StoreKind::PartTypes,
    ];

    /// File in the library folder holding this kind's items (`{format, items: [{name, description, data}]}`).
    pub fn file_name(self) -> &'static str {
        match self {
            StoreKind::Stackups => "Stackups.json",
            StoreKind::Rules => "RuleSets.json",
            StoreKind::Outputs => "OutputJobs.json",
            StoreKind::Drawings => "DrawingTemplates.json",
            StoreKind::Assemblies => "Assemblies.json",
            StoreKind::Snippets => "Snippets.json",
            StoreKind::Templates => "SheetTemplates.json",
            StoreKind::ImpedanceProfiles => "ImpedanceProfiles.json",
            StoreKind::ViaTypes => "ViaTypes.json",
            StoreKind::Variants => "VariantSets.json",
            StoreKind::PartTypes => crate::library::TEMPLATES_FILE,
        }
    }

    /// Name of the kind's folder in the library folder (items kept one per file): the file name without ".json".
    pub fn folder_name(self) -> &'static str {
        let file = self.file_name();
        file.strip_suffix(".json").unwrap_or(file)
    }

    /// Name used in `LibraryOrigin::library` and MCP arguments.
    pub fn key(self) -> &'static str {
        match self {
            StoreKind::Stackups => "stackups",
            StoreKind::Rules => "rules",
            StoreKind::Outputs => "outputs",
            StoreKind::Drawings => "drawings",
            StoreKind::Assemblies => "assemblies",
            StoreKind::Snippets => "snippets",
            StoreKind::Templates => "templates",
            StoreKind::ImpedanceProfiles => "impedance",
            StoreKind::ViaTypes => "viatypes",
            StoreKind::Variants => "variants",
            StoreKind::PartTypes => "parttypes",
        }
    }

    /// The kind with this key (`key()`), ignoring case.
    pub fn from_key(key: &str) -> Option<StoreKind> {
        StoreKind::ALL.into_iter().find(|k| k.key().eq_ignore_ascii_case(key.trim()))
    }
}

/// One stored item: its name, a description and the document data as JSON (a `Stackup`, `RuleSet`,
/// `OutputJob`, `Drawing` or `Assembly`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoreItem {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub data: serde_json::Value,
    /// Folder of the item relative to the kind's folder ("/"-separated, e.g. "FR4/4L/1.6mm"); empty = the flat file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

/// Built-in items of a kind, in the order they are listed. They are not stored in the file.
pub fn builtin_items(kind: StoreKind) -> Vec<StoreItem> {
    let item = |name: &str, description: &str, data: Result<Value, serde_json::Error>| StoreItem {
        folder: String::new(),
        name: name.into(),
        description: description.into(),
        data: data.unwrap_or(Value::Null),
    };
    match kind {
        StoreKind::Stackups => {
            let mut out: Vec<StoreItem> = [2usize, 4, 6, 8, 10, 12]
                .into_iter()
                .filter_map(|n| {
                    let stack = crate::board::stackup_ops::preset(n, 1.6, crate::board::stackup_ops::PresetKind::Standard).ok()?;
                    Some(item(
                        &format!("{n} layers 1.6 mm"),
                        &format!("Standard board, {n} copper layers, 1.6 mm"),
                        serde_json::to_value(stack),
                    ))
                })
                .collect();
            for (pk, label) in [
                (crate::board::stackup_ops::PresetKind::Hdi1N1, "HDI 1+6+1"),
                (crate::board::stackup_ops::PresetKind::Hdi2N2, "HDI 2+4+2"),
            ] {
                if let Ok(stack) = crate::board::stackup_ops::preset(8, 1.6, pk) {
                    out.push(item(
                        &format!("{label} 1.6 mm"),
                        &format!("{label} board, 8 copper layers, 1.6 mm"),
                        serde_json::to_value(stack),
                    ));
                }
            }
            out
        }
        StoreKind::Rules => {
            let fine = {
                let mut r = RuleSet::default_set();
                r.name = "Fine pitch 0.1/0.1".into();
                set_kind(&mut r, "Clearance", RuleKind::Clearance { min: Nm::from_mm(0.1) });
                set_kind(
                    &mut r,
                    "Width",
                    RuleKind::Width {
                        min: Nm::from_mm(0.1),
                        preferred: Nm::from_mm(0.1),
                        max: Nm::from_mm(2.0),
                    },
                );
                r
            };
            let hdi = {
                let mut r = RuleSet::default_set();
                r.name = "HDI".into();
                set_kind(&mut r, "Clearance", RuleKind::Clearance { min: Nm::from_mm(0.075) });
                set_kind(
                    &mut r,
                    "Width",
                    RuleKind::Width {
                        min: Nm::from_mm(0.075),
                        preferred: Nm::from_mm(0.1),
                        max: Nm::from_mm(1.0),
                    },
                );
                set_kind(&mut r, "MinimumAnnularRing", RuleKind::AnnularRing { min: Nm::from_mm(0.05) });
                set_kind(
                    &mut r,
                    "Microvia",
                    RuleKind::Microvia {
                        max_aspect: 0.75,
                        laser_min_hole: Nm::from_mm(0.075),
                        laser_max_hole: Nm::from_mm(0.15),
                        stacked_allowed: true,
                    },
                );
                r
            };
            vec![
                item(
                    "Default",
                    "Starter rules for a standard 2-layer board",
                    serde_json::to_value(RuleSet::default()),
                ),
                item("Fine pitch 0.1/0.1", "Track width and clearance 0.1 mm", serde_json::to_value(fine)),
                item("HDI", "Laser microvias, 0.075 mm track and clearance", serde_json::to_value(hdi)),
            ]
        }
        StoreKind::Outputs => {
            let out_item = |name: &str, kind: OutputKind, folder: &str| OutputItem {
                name: name.into(),
                enabled: true,
                kind,
                folder: folder.into(),
                variant: String::new(),
                settings: Default::default(),
            };
            let gerber = out_item("Gerber", OutputKind::Gerber, "Gerber");
            let drill = out_item("Drill", OutputKind::Drill, "Gerber");
            let pnp = out_item("Pick and Place", OutputKind::PickAndPlace, "Assembly");
            let bom = out_item("Bill of Materials", OutputKind::Bom, "Assembly");
            let asm_pdf = out_item("Assembly PDF", OutputKind::BoardPdf { layers: vec![] }, "Assembly");
            let fab = OutputJob {
                name: "Fabrication".into(),
                items: vec![gerber.clone(), drill.clone()],
                zip_sections: vec![],
            };
            let assembly = OutputJob {
                name: "Assembly".into(),
                items: vec![pnp.clone(), bom.clone(), asm_pdf.clone()],
                zip_sections: vec![],
            };
            let full = OutputJob {
                name: "Full".into(),
                zip_sections: vec![],
                items: vec![
                    gerber,
                    drill,
                    pnp,
                    bom,
                    asm_pdf,
                    out_item("Schematic PDF", OutputKind::SchematicPdf, "Documents"),
                    out_item("Netlist", OutputKind::Netlist { format: "pcbcraft".into() }, "Netlist"),
                    out_item("STEP", OutputKind::Step, "3D"),
                ],
            };
            vec![
                item("Fabrication", "Gerber and drill files", serde_json::to_value(fab)),
                item("Assembly", "Pick and place, BOM and assembly PDF", serde_json::to_value(assembly)),
                item("Full", "Every output of the project", serde_json::to_value(full)),
            ]
        }
        StoreKind::Drawings => {
            let sheet = Drawing {
                sheets: vec![(DrawingSheet::default(), vec![], vec![])],
                origin: None,
            };
            let mut out = vec![item("Empty", "One A3 sheet with no views", serde_json::to_value(sheet))];
            let descriptions = [
                "Top and bottom assembly, BOM with balloons, A3",
                "Fabrication view, drill table, layer stack and notes, A3",
                "Assembly, fabrication, BOM, drill table and balloons, A2",
            ];
            for (name, description) in crate::output::drawing::TEMPLATE_NAMES.iter().zip(descriptions) {
                if let Some(d) = crate::output::drawing::template_drawing(name) {
                    out.push(item(name, description, serde_json::to_value(d)));
                }
            }
            out
        }
        StoreKind::Assemblies => vec![item("Empty", "Assembly with no items", serde_json::to_value(Assembly::default()))],
        // No built-in snippets: they are made from designs. The templates are not built in either:
        // a library gets the built-in ones as its own editable items when its folder is first opened
        // (`part_types::migrate`).
        StoreKind::Snippets | StoreKind::ImpedanceProfiles | StoreKind::ViaTypes | StoreKind::Variants | StoreKind::PartTypes => vec![],
        StoreKind::Templates => vec![item(
            "Standard A4",
            "A4 sheet with the standard title block",
            serde_json::to_value(crate::model::SheetTemplate::default()),
        )],
    }
}

/// Replaces the rule of kind `name` (keeping its priority and scope) with `kind`.
fn set_kind(set: &mut RuleSet, name: &str, kind: RuleKind) {
    if let Some(rule) = set.rules.iter_mut().find(|r| r.name == name) {
        rule.kind = kind;
    }
}

/// Whether `name` is a built-in item of `kind`.
pub fn is_builtin(kind: StoreKind, name: &str) -> bool {
    builtin_items(kind).iter().any(|i| i.name == name)
}

/// Checks that `data` parses as the document type of `kind`.
pub fn check_data(kind: StoreKind, data: &Value) -> Result<(), String> {
    let r = match kind {
        StoreKind::Stackups => serde_json::from_value::<Stackup>(data.clone()).map(|_| ()),
        StoreKind::Rules => serde_json::from_value::<RuleSet>(data.clone()).map(|_| ()),
        StoreKind::Outputs => serde_json::from_value::<OutputJob>(data.clone()).map(|_| ()),
        StoreKind::Drawings => serde_json::from_value::<Drawing>(data.clone()).map(|_| ()),
        StoreKind::Snippets => serde_json::from_value::<crate::model::Snippet>(data.clone()).map(|_| ()),
        StoreKind::Templates => serde_json::from_value::<crate::model::SheetTemplate>(data.clone()).map(|_| ()),
        StoreKind::Assemblies => serde_json::from_value::<Assembly>(data.clone()).map(|_| ()),
        StoreKind::ImpedanceProfiles => serde_json::from_value::<Vec<crate::model::ImpedanceProfile>>(data.clone()).map(|_| ()),
        StoreKind::ViaTypes => serde_json::from_value::<Vec<crate::model::DrillPair>>(data.clone()).map(|_| ()),
        StoreKind::Variants => serde_json::from_value::<Vec<crate::model::Variant>>(data.clone()).map(|_| ()),
        StoreKind::PartTypes => serde_json::from_value::<crate::part_types::PartType>(data.clone()).map(|_| ()),
    };
    r.map_err(|e| format!("data is not a {}: {e}", kind.key()))
}

/// Reads the user items of the file (raw entries, kept as they are so a save never drops an entry
/// it can't read). A missing file is no items. Errors: unreadable file, bad JSON, other format.
fn read_raw(dir: &Path, kind: StoreKind) -> Result<Vec<Value>, String> {
    let file = path(dir, kind);
    crate::file_cache::note_read();
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let format = v.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format != STORE_FORMAT as u64 {
        return Err(format!("{}: format {format} is not {STORE_FORMAT}; the file is not read", file.display()));
    }
    Ok(v.get("items").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// Writes the raw entries to the file: a temporary file first, then a rename.
fn write_raw(dir: &Path, kind: StoreKind, entries: &[Value]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = path(dir, kind);
    let text = serde_json::to_string_pretty(&json!({ "format": STORE_FORMAT, "items": entries })).map_err(|e| e.to_string())?;
    let tmp: PathBuf = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))
}

/// One file or sub-folder under a kind's folder.
struct FolderEntry {
    path: PathBuf,
    is_dir: bool,
}

/// The `*.json` files and sub-folders under `root`, depth first, each level sorted by name (case-insensitive).
/// Hidden entries and symlinks are skipped; a missing folder has none.
fn walk_folder(root: &Path) -> Vec<FolderEntry> {
    let mut out = vec![];
    walk_level(root, &mut out);
    out
}

fn walk_level(dir: &Path, out: &mut Vec<FolderEntry>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut level: Vec<(String, PathBuf, bool)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().ok()?;
            let wanted = !name.starts_with('.') && (ft.is_dir() || (ft.is_file() && name.ends_with(".json")));
            wanted.then(|| (name.to_lowercase(), e.path(), ft.is_dir()))
        })
        .collect();
    level.sort();
    for (_, path, is_dir) in level {
        if is_dir {
            out.push(FolderEntry { path: path.clone(), is_dir });
            walk_level(&path, out);
        } else {
            out.push(FolderEntry { path, is_dir });
        }
    }
}

/// Folder of `file` relative to the kind's folder `root`, "/"-separated (empty at the top level).
fn folder_of(root: &Path, file: &Path) -> String {
    let Some(parent) = file.parent() else { return String::new() };
    match parent.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => String::new(),
    }
}

/// Reads one item file of a kind's folder, `{format, name, description, data}`. A missing name is the
/// file stem; the folder is the file's folder relative to `root`.
fn read_folder_item(root: &Path, file: &Path) -> Result<StoreItem, String> {
    crate::file_cache::note_read();
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let format = v.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format != STORE_FORMAT as u64 {
        return Err(format!("{}: format {format} is not {STORE_FORMAT}; the file is not read", file.display()));
    }
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .unwrap_or(stem);
    let description = v.get("description").and_then(Value::as_str).unwrap_or_default().to_string();
    let data = v.get("data").cloned().ok_or_else(|| format!("{}: no data", file.display()))?;
    Ok(StoreItem {
        name,
        description,
        data,
        folder: folder_of(root, file),
    })
}

/// Every `*.json` file of `kind`'s folder with its item, or the reason it can't be read, in load order.
fn folder_files(dir: &Path, kind: StoreKind) -> Vec<(PathBuf, Result<StoreItem, String>)> {
    let root = folder_path(dir, kind);
    walk_folder(&root)
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| {
            let read = read_folder_item(&root, &e.path);
            (e.path, read)
        })
        .collect()
}

/// The files the item cache of `kind` depends on: the flat file, the kind's folder and all of its
/// sub-folders and `*.json` files (a change to any of them is seen).
fn cache_files(dir: &Path, kind: StoreKind) -> Vec<PathBuf> {
    let root = folder_path(dir, kind);
    let mut out = vec![path(dir, kind), root.clone()];
    out.extend(walk_folder(&root).into_iter().map(|e| e.path));
    out
}

/// Adds `item` to `out` unless its data is bad or its name is taken; `messages` says why it was skipped.
fn accept(kind: StoreKind, out: &mut Vec<StoreItem>, messages: &mut Vec<String>, item: StoreItem) {
    let label = if item.folder.is_empty() {
        item.name.clone()
    } else {
        format!("{}/{}", item.folder, item.name)
    };
    if let Err(e) = check_data(kind, &item.data) {
        messages.push(format!("'{label}': skipped, {e}"));
    } else if is_builtin(kind, &item.name) {
        messages.push(format!("'{label}': skipped, a built-in item has this name"));
    } else if out.iter().any(|o| o.name == item.name) {
        messages.push(format!("'{label}': skipped, duplicate name"));
    } else {
        out.push(item);
    }
}

/// Loads the items of `kind`: the built-in ones first, then the valid user items of the file, then the
/// valid item files of the kind's folder (sub-folders included, in path order). The second list has one
/// message for each entry or file that was skipped (bad data, a name that a built-in item already has,
/// a duplicate name, or a file that can't be read).
pub fn load(dir: &Path, kind: StoreKind) -> (Vec<StoreItem>, Vec<String>) {
    let mut out = builtin_items(kind);
    let mut messages = vec![];
    match read_raw(dir, kind) {
        Ok(entries) => {
            for (i, entry) in entries.into_iter().enumerate() {
                match serde_json::from_value::<StoreItem>(entry) {
                    Ok(mut item) => {
                        item.folder.clear();
                        accept(kind, &mut out, &mut messages, item);
                    }
                    Err(e) => messages.push(format!("{} entry {}: skipped, {e}", kind.file_name(), i + 1)),
                }
            }
        }
        Err(msg) => messages.push(msg),
    }
    for (_, read) in folder_files(dir, kind) {
        match read {
            Ok(item) => accept(kind, &mut out, &mut messages, item),
            Err(msg) => messages.push(msg),
        }
    }
    (out, messages)
}

/// The items of one kind in the library folder `dir` (built-in defaults included first). Cached: the
/// files are read again only when one of them changes (see `file_cache`).
pub fn items(dir: &Path, kind: StoreKind) -> Vec<StoreItem> {
    static CACHE: FileCache<Vec<StoreItem>> = FileCache::new();
    CACHE.get_or(&path(dir, kind), &cache_files(dir, kind), || load(dir, kind).0)
}

/// A file name for an item: characters that are not allowed in file names become "_", and so does a
/// leading dot (hidden files are not read).
fn safe_file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    match s.strip_prefix('.') {
        Some(rest) => format!("_{rest}"),
        None => s,
    }
}

/// A sub-folder path as stored: "/" or "\" separated, empty, "." and ".." parts dropped, each part file-name safe.
fn clean_folder(folder: &str) -> String {
    folder
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .map(safe_file_stem)
        .collect::<Vec<_>>()
        .join("/")
}

/// Writes one item file `{format, name, description, data}` atomically, creating its folders.
fn write_folder_item(file: &Path, name: &str, description: &str, data: &Value) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let text =
        serde_json::to_string_pretty(&json!({ "format": STORE_FORMAT, "name": name, "description": description, "data": data })).map_err(|e| e.to_string())?;
    let tmp = PathBuf::from(format!("{}.tmp", file.display()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// The file of the folder item called `name`, if there is one.
fn folder_item_file(dir: &Path, kind: StoreKind, name: &str) -> Option<PathBuf> {
    folder_files(dir, kind)
        .into_iter()
        .find_map(|(file, read)| (read.ok()?.name == name).then_some(file))
}

/// Adds or replaces the item `item.name` of `kind` in `dir` (atomic write). Built-in names are
/// refused; the data must parse as the document type of `kind`. A folder item keeps its file. A new
/// item with a folder goes to `<folder>/<name>.json`; otherwise it goes to the flat file.
pub fn save_item(dir: &Path, kind: StoreKind, item: StoreItem) -> Result<(), String> {
    let name = item.name.trim().to_string();
    if name.is_empty() {
        return Err("An item needs a name".into());
    }
    if is_builtin(kind, &name) {
        return Err(format!("'{name}' is a built-in {} item and can't be replaced", kind.key()));
    }
    check_data(kind, &item.data)?;
    if let Some(file) = folder_item_file(dir, kind, &name) {
        return write_folder_item(&file, &name, &item.description, &item.data);
    }
    let folder = clean_folder(&item.folder);
    let mut entries = read_raw(dir, kind)?;
    let in_flat = entries.iter().any(|e| e.get("name").and_then(Value::as_str) == Some(name.as_str()));
    if folder.is_empty() || in_flat {
        let entry = serde_json::to_value(StoreItem {
            name: name.clone(),
            folder: String::new(),
            ..item
        })
        .map_err(|e| e.to_string())?;
        match entries.iter().position(|e| e.get("name").and_then(Value::as_str) == Some(name.as_str())) {
            Some(pos) => entries[pos] = entry,
            None => entries.push(entry),
        }
        return write_raw(dir, kind, &entries);
    }
    let mut file = folder_path(dir, kind);
    for part in folder.split('/') {
        file.push(part);
    }
    file.push(format!("{}.json", safe_file_stem(&name)));
    if file.exists() {
        return Err(format!("{} exists and is not a readable item", file.display()));
    }
    write_folder_item(&file, &name, &item.description, &item.data)
}

/// Replaces every user item of `kind` in `dir` with `items` (each one checked as `save_item` checks it).
/// Used when a whole file is written at once (the library migration and the derivation of templates).
/// Only the flat file is written.
pub fn replace_items(dir: &Path, kind: StoreKind, items: &[StoreItem]) -> Result<(), String> {
    let mut entries = vec![];
    for item in items {
        let name = item.name.trim();
        if name.is_empty() {
            return Err("An item needs a name".into());
        }
        if is_builtin(kind, name) {
            return Err(format!("'{name}' is a built-in {} item and can't be replaced", kind.key()));
        }
        check_data(kind, &item.data)?;
        entries.push(
            serde_json::to_value(StoreItem {
                name: name.to_string(),
                folder: String::new(),
                ..item.clone()
            })
            .map_err(|e| e.to_string())?,
        );
    }
    write_raw(dir, kind, &entries)
}

/// Removes an item (its flat entry or its file); built-in items can't be removed.
pub fn remove_item(dir: &Path, kind: StoreKind, name: &str) -> Result<(), String> {
    if is_builtin(kind, name) {
        return Err(format!("'{name}' is a built-in {} item and can't be removed", kind.key()));
    }
    let mut entries = read_raw(dir, kind)?;
    let before = entries.len();
    entries.retain(|e| e.get("name").and_then(Value::as_str) != Some(name));
    if entries.len() != before {
        return write_raw(dir, kind, &entries);
    }
    match folder_item_file(dir, kind, name) {
        Some(file) => std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display())),
        None => Err(format!("No {} item called '{name}'", kind.key())),
    }
}

/// Renames a user item. Built-in items can't be renamed; the new name must be free (no built-in,
/// user, folder or unreadable entry has it). A folder item keeps its folder and its file is renamed.
pub fn rename_item(dir: &Path, kind: StoreKind, from: &str, to: &str) -> Result<(), String> {
    let to = to.trim();
    if to.is_empty() {
        return Err("An item needs a name".into());
    }
    if is_builtin(kind, from) {
        return Err(format!("'{from}' is a built-in {} item and can't be renamed", kind.key()));
    }
    let mut entries = read_raw(dir, kind)?;
    let named = |e: &Value, n: &str| e.get("name").and_then(Value::as_str) == Some(n);
    let folder_items: Vec<(PathBuf, StoreItem)> = folder_files(dir, kind).into_iter().filter_map(|(f, r)| r.ok().map(|i| (f, i))).collect();
    if is_builtin(kind, to) || entries.iter().any(|e| named(e, to)) || folder_items.iter().any(|(_, i)| i.name == to) {
        return Err(format!("'{to}' is already a {} item", kind.key()));
    }
    if let Some(pos) = entries.iter().position(|e| named(e, from)) {
        entries[pos]["name"] = json!(to);
        return write_raw(dir, kind, &entries);
    }
    if let Some((file, item)) = folder_items.iter().find(|(_, i)| i.name == from) {
        let target = file.with_file_name(format!("{}.json", safe_file_stem(to)));
        let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        let case_only = lower(&target) == lower(file);
        let existed = target.exists();
        if existed && !case_only {
            return Err(format!("{} already exists", target.display()));
        }
        write_folder_item(&target, to, &item.description, &item.data)?;
        if !existed {
            std::fs::remove_file(file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        return Ok(());
    }
    Err(format!("No {} item called '{from}'", kind.key()))
}

/// Writes the user items of `kind` to `file` as `{format, items}` (the library file format): the flat
/// entries, then the folder items with their `folder`. Returns how many items were written.
pub fn export_items(dir: &Path, kind: StoreKind, file: &Path) -> Result<usize, String> {
    let mut entries = read_raw(dir, kind)?;
    for (_, read) in folder_files(dir, kind) {
        if let Ok(item) = read {
            entries.push(serde_json::to_value(item).map_err(|e| e.to_string())?);
        }
    }
    let text = serde_json::to_string_pretty(&json!({ "format": STORE_FORMAT, "items": entries })).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(entries.len())
}

/// What an import did: the names added, and one line for each entry that was skipped.
#[derive(Debug)]
pub struct ImportReport {
    pub added: Vec<String>,
    pub skipped: Vec<String>,
}

/// Adds the items of a file written by `export_items` to the library of `kind`. Entries that are not
/// valid, or whose name is built in, are skipped; a name already in the library is replaced.
pub fn import_items(dir: &Path, kind: StoreKind, file: &Path) -> Result<ImportReport, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let format = v.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format != STORE_FORMAT as u64 {
        return Err(format!("{}: format {format} is not {STORE_FORMAT}", file.display()));
    }
    let mut report = ImportReport {
        added: vec![],
        skipped: vec![],
    };
    for (i, entry) in v.get("items").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().enumerate() {
        match serde_json::from_value::<StoreItem>(entry) {
            Ok(item) => {
                let name = item.name.clone();
                match save_item(dir, kind, item) {
                    Ok(()) => report.added.push(name),
                    Err(e) => report.skipped.push(format!("'{name}': {e}")),
                }
            }
            Err(e) => report.skipped.push(format!("entry {}: {e}", i + 1)),
        }
    }
    Ok(report)
}

/// Path of `kind`'s file in `dir`.
pub fn path(dir: &Path, kind: StoreKind) -> PathBuf {
    dir.join(kind.file_name())
}

/// Folder of `kind`'s one-file items in `dir`.
pub fn folder_path(dir: &Path, kind: StoreKind) -> PathBuf {
    dir.join(kind.folder_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh empty folder under the system temp dir, unique per test.
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-libstore-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn user_item(name: &str, kind: StoreKind) -> StoreItem {
        let data = builtin_items(kind).remove(0).data;
        StoreItem {
            name: name.into(),
            description: "mine".into(),
            folder: String::new(),
            data,
        }
    }

    #[test]
    fn kinds_have_keys_and_files() {
        for k in StoreKind::ALL {
            assert_eq!(StoreKind::from_key(k.key()), Some(k));
            assert!(k.file_name().ends_with(".json"));
        }
        assert_eq!(StoreKind::from_key("RULES"), Some(StoreKind::Rules));
        assert_eq!(StoreKind::from_key("nope"), None);
    }

    #[test]
    fn builtins_are_listed_and_valid() {
        let names = |k| builtin_items(k).into_iter().map(|i| i.name).collect::<Vec<_>>();
        assert_eq!(names(StoreKind::Stackups).len(), 8);
        assert!(names(StoreKind::Stackups).contains(&"HDI 1+6+1 1.6 mm".to_string()));
        assert_eq!(names(StoreKind::Rules), vec!["Default", "Fine pitch 0.1/0.1", "HDI"]);
        assert_eq!(names(StoreKind::Outputs), vec!["Fabrication", "Assembly", "Full"]);
        assert_eq!(names(StoreKind::Drawings).len(), 4);
        assert_eq!(names(StoreKind::Assemblies).len(), 1);
        for k in StoreKind::ALL {
            for item in builtin_items(k) {
                check_data(k, &item.data).unwrap_or_else(|e| panic!("{} {}: {e}", k.key(), item.name));
            }
        }
    }

    #[test]
    fn stackup_presets_have_the_right_copper_counts() {
        let stacks = builtin_items(StoreKind::Stackups);
        let copper = |name: &str| {
            let s: Stackup = serde_json::from_value(stacks.iter().find(|i| i.name == name).unwrap().data.clone()).unwrap();
            s.layers.iter().filter(|l| l.kind == crate::model::StackKind::Copper).count()
        };
        assert_eq!(copper("4 layers 1.6 mm"), 4);
        assert_eq!(copper("12 layers 1.6 mm"), 12);
        assert_eq!(copper("HDI 2+4+2 1.6 mm"), 8);
    }

    #[test]
    fn rule_presets_differ_from_default() {
        let rules = builtin_items(StoreKind::Rules);
        let parse = |i: &StoreItem| serde_json::from_value::<RuleSet>(i.data.clone()).unwrap();
        let fine = parse(&rules[1]);
        assert_eq!(
            fine.get("Clearance").map(|r| r.kind.clone()),
            Some(RuleKind::Clearance { min: Nm::from_mm(0.1) })
        );
        let hdi = parse(&rules[2]);
        assert!(hdi.get("Microvia").is_some());
        assert!(hdi.validate().is_empty(), "{:?}", hdi.validate());
    }

    #[test]
    fn missing_folder_gives_builtins_only() {
        let dir = temp_dir("missing").join("not-yet");
        let (items, messages) = load(&dir, StoreKind::Rules);
        assert_eq!(items.len(), 3);
        assert!(messages.is_empty());
    }

    #[test]
    fn save_then_list_then_remove() {
        let dir = temp_dir("roundtrip");
        save_item(&dir, StoreKind::Rules, user_item("My rules", StoreKind::Rules)).unwrap();
        let items = items(&dir, StoreKind::Rules);
        assert_eq!(items.len(), 4);
        assert_eq!(items[3].name, "My rules");
        assert_eq!(items[3].description, "mine");
        assert!(path(&dir, StoreKind::Rules).exists());
        assert!(!dir.join("RuleSets.json.tmp").exists(), "temp file is renamed away");
        remove_item(&dir, StoreKind::Rules, "My rules").unwrap();
        assert_eq!(items_count(&dir), 3);
        assert!(remove_item(&dir, StoreKind::Rules, "My rules").is_err());
    }

    fn items_count(dir: &Path) -> usize {
        items(dir, StoreKind::Rules).len()
    }

    #[test]
    fn save_replaces_a_user_item_of_the_same_name() {
        let dir = temp_dir("replace");
        save_item(&dir, StoreKind::Drawings, user_item("T", StoreKind::Drawings)).unwrap();
        let mut second = user_item("T", StoreKind::Drawings);
        second.description = "second".into();
        save_item(&dir, StoreKind::Drawings, second).unwrap();
        let items = items(&dir, StoreKind::Drawings);
        assert_eq!(items.iter().filter(|i| i.name == "T").count(), 1);
        assert_eq!(items.iter().find(|i| i.name == "T").unwrap().description, "second");
    }

    #[test]
    fn builtins_cannot_be_saved_over_or_removed() {
        let dir = temp_dir("builtin");
        let mut item = user_item("Default", StoreKind::Rules);
        item.description = "x".into();
        assert!(save_item(&dir, StoreKind::Rules, item).is_err());
        assert!(remove_item(&dir, StoreKind::Rules, "Default").is_err());
        assert!(!path(&dir, StoreKind::Rules).exists(), "nothing written");
    }

    #[test]
    fn rename_keeps_the_item_and_refuses_taken_or_builtin_names() {
        let dir = temp_dir("rename");
        save_item(&dir, StoreKind::Rules, user_item("Mine", StoreKind::Rules)).unwrap();
        save_item(&dir, StoreKind::Rules, user_item("Other", StoreKind::Rules)).unwrap();
        rename_item(&dir, StoreKind::Rules, "Mine", " Renamed ").unwrap();
        let names: Vec<String> = items(&dir, StoreKind::Rules).into_iter().map(|i| i.name).collect();
        assert!(names.contains(&"Renamed".to_string()) && !names.contains(&"Mine".to_string()));
        assert!(rename_item(&dir, StoreKind::Rules, "Renamed", "Other").is_err(), "taken");
        assert!(rename_item(&dir, StoreKind::Rules, "Renamed", "HDI").is_err(), "built-in name");
        assert!(rename_item(&dir, StoreKind::Rules, "HDI", "Mine2").is_err(), "built-in item");
        assert!(rename_item(&dir, StoreKind::Rules, "Missing", "X").is_err());
        assert!(rename_item(&dir, StoreKind::Rules, "Renamed", "  ").is_err());
    }

    #[test]
    fn export_then_import_into_another_folder() {
        let src = temp_dir("export-src");
        let dst = temp_dir("export-dst");
        save_item(&src, StoreKind::Templates, user_item("Title A", StoreKind::Templates)).unwrap();
        let file = src.join("templates.json");
        assert_eq!(export_items(&src, StoreKind::Templates, &file).unwrap(), 1);
        let report = import_items(&dst, StoreKind::Templates, &file).unwrap();
        assert_eq!(report.added, vec!["Title A".to_string()]);
        assert!(report.skipped.is_empty());
        assert!(items(&dst, StoreKind::Templates).iter().any(|i| i.name == "Title A"));
        // importing again replaces the item of the same name instead of doubling it
        import_items(&dst, StoreKind::Templates, &file).unwrap();
        assert_eq!(items(&dst, StoreKind::Templates).iter().filter(|i| i.name == "Title A").count(), 1);
    }

    #[test]
    fn import_skips_bad_entries_and_built_in_names() {
        let dir = temp_dir("import-bad");
        let file = dir.join("bad.json");
        let good = builtin_items(StoreKind::Rules).remove(0);
        let text = json!({"format": 1, "items": [
            {"name": "Default", "data": good.data.clone()},
            {"name": "Fine", "data": good.data.clone()},
            {"name": "Broken", "data": {"x": 1}}
        ]});
        std::fs::write(&file, text.to_string()).unwrap();
        let target = temp_dir("import-target");
        let report = import_items(&target, StoreKind::Rules, &file).unwrap();
        assert_eq!(report.added, vec!["Fine".to_string()]);
        assert_eq!(report.skipped.len(), 2, "{:?}", report.skipped);
        std::fs::write(&file, json!({"format": 7, "items": []}).to_string()).unwrap();
        assert!(import_items(&target, StoreKind::Rules, &file).is_err());
    }

    #[test]
    fn bad_data_and_empty_names_are_refused() {
        let dir = temp_dir("bad");
        let bad = StoreItem {
            name: "Broken".into(),
            description: String::new(),
            folder: String::new(),
            data: json!({"nope": 1}),
        };
        assert!(save_item(&dir, StoreKind::Outputs, bad).is_err());
        let empty = user_item("   ", StoreKind::Outputs);
        assert!(save_item(&dir, StoreKind::Outputs, empty).is_err());
    }

    #[test]
    fn bad_entries_are_skipped_with_a_message_and_kept_on_save() {
        let dir = temp_dir("skip");
        std::fs::create_dir_all(&dir).unwrap();
        let file = json!({
            "format": 1,
            "items": [
                {"name": "Good", "description": "", "data": builtin_items(StoreKind::Assemblies)[0].data.clone()},
                {"name": "Wrong data", "data": {"items": "nope"}},
                {"name": "Empty", "data": builtin_items(StoreKind::Assemblies)[0].data.clone()},
                {"description": "no name"}
            ]
        });
        std::fs::write(path(&dir, StoreKind::Assemblies), file.to_string()).unwrap();
        let (items, messages) = load(&dir, StoreKind::Assemblies);
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), vec!["Empty", "Good"]);
        assert_eq!(messages.len(), 3, "{messages:?}");
        // Saving another item keeps the unreadable entries in the file.
        save_item(&dir, StoreKind::Assemblies, user_item("New", StoreKind::Assemblies)).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(path(&dir, StoreKind::Assemblies)).unwrap()).unwrap();
        assert_eq!(raw["items"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn unknown_format_is_not_read_and_not_overwritten() {
        let dir = temp_dir("format");
        std::fs::create_dir_all(&dir).unwrap();
        let text = json!({"format": 9, "items": []}).to_string();
        std::fs::write(path(&dir, StoreKind::Stackups), &text).unwrap();
        let (items, messages) = load(&dir, StoreKind::Stackups);
        assert_eq!(items.len(), 8);
        assert_eq!(messages.len(), 1);
        assert!(save_item(&dir, StoreKind::Stackups, user_item("X", StoreKind::Stackups)).is_err());
        assert_eq!(std::fs::read_to_string(path(&dir, StoreKind::Stackups)).unwrap(), text);
    }

    #[test]
    fn broken_json_gives_a_message_not_a_panic() {
        let dir = temp_dir("json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(path(&dir, StoreKind::Outputs), "{ not json").unwrap();
        let (items, messages) = load(&dir, StoreKind::Outputs);
        assert_eq!(items.len(), 3);
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn items_are_cached_until_the_file_changes() {
        let dir = temp_dir("cache");
        save_item(&dir, StoreKind::Rules, user_item("First", StoreKind::Rules)).unwrap();
        let names = |d: &Path| items(d, StoreKind::Rules).into_iter().map(|i| i.name).collect::<Vec<_>>();

        let before = crate::file_cache::reads();
        assert!(names(&dir).contains(&"First".to_string()));
        assert!(crate::file_cache::reads() > before, "the first call reads the file");

        let after_first = crate::file_cache::reads();
        assert!(names(&dir).contains(&"First".to_string()));
        assert_eq!(crate::file_cache::reads(), after_first, "the second call reads nothing");

        // A save changes the file: the next call sees the new item.
        save_item(&dir, StoreKind::Rules, user_item("Second", StoreKind::Rules)).unwrap();
        assert!(names(&dir).contains(&"Second".to_string()));

        // A removed file gives the built-in items only.
        remove_item(&dir, StoreKind::Rules, "First").unwrap();
        remove_item(&dir, StoreKind::Rules, "Second").unwrap();
        std::fs::remove_file(path(&dir, StoreKind::Rules)).unwrap();
        assert_eq!(items(&dir, StoreKind::Rules).len(), builtin_items(StoreKind::Rules).len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes one item file `rel` (relative to the kind's folder) with the given name and the first built-in data.
    fn write_folder_file(dir: &Path, kind: StoreKind, rel: &str, name: Option<&str>) {
        let file = folder_path(dir, kind).join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut body = json!({"format": 1, "description": "d", "data": builtin_items(kind).remove(0).data});
        if let Some(name) = name {
            body["name"] = json!(name);
        }
        std::fs::write(&file, body.to_string()).unwrap();
    }

    fn user_names(items: &[StoreItem], kind: StoreKind) -> Vec<(String, String)> {
        items
            .iter()
            .filter(|i| !is_builtin(kind, &i.name))
            .map(|i| (i.folder.clone(), i.name.clone()))
            .collect()
    }

    #[test]
    fn folder_items_load_with_their_folder_and_file_stem_name() {
        let dir = temp_dir("nested");
        write_folder_file(&dir, StoreKind::Stackups, "FR4/4L/1.6mm/4L 1.6mm 1oz.json", Some("4L 1.6mm 1oz"));
        write_folder_file(&dir, StoreKind::Stackups, "FR4/4L/1.6mm/no-name.json", None);
        write_folder_file(&dir, StoreKind::Stackups, "Flex.json", Some("Flex"));
        let (items, messages) = load(&dir, StoreKind::Stackups);
        assert!(messages.is_empty(), "{messages:?}");
        assert_eq!(
            user_names(&items, StoreKind::Stackups),
            // folders and files in name order, case-insensitive: "Flex.json" sorts before "FR4"
            vec![
                (String::new(), "Flex".to_string()),
                ("FR4/4L/1.6mm".to_string(), "4L 1.6mm 1oz".to_string()),
                ("FR4/4L/1.6mm".to_string(), "no-name".to_string()),
            ]
        );
    }

    #[test]
    fn bad_folder_files_are_skipped_with_a_message() {
        let dir = temp_dir("bad-folder");
        write_folder_file(&dir, StoreKind::Rules, "FR4/ok.json", Some("Ok"));
        let wrong = folder_path(&dir, StoreKind::Rules).join("FR4/wrong.json");
        std::fs::write(&wrong, json!({"format": 9, "name": "Wrong", "data": {}}).to_string()).unwrap();
        let broken = folder_path(&dir, StoreKind::Rules).join("broken.json");
        std::fs::write(&broken, "{ not json").unwrap();
        write_folder_file(&dir, StoreKind::Rules, "Bad data.json", Some("Bad data"));
        let bad = folder_path(&dir, StoreKind::Rules).join("Bad data.json");
        std::fs::write(&bad, json!({"format": 1, "name": "Bad data", "data": {"x": 1}}).to_string()).unwrap();
        let (items, messages) = load(&dir, StoreKind::Rules);
        assert_eq!(user_names(&items, StoreKind::Rules), vec![("FR4".to_string(), "Ok".to_string())]);
        assert_eq!(messages.len(), 3, "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("wrong.json")));
        assert!(messages.iter().any(|m| m.contains("Bad data")));
    }

    #[test]
    fn folder_item_with_a_flat_name_is_skipped_as_duplicate() {
        let dir = temp_dir("dup-folder");
        save_item(&dir, StoreKind::Rules, user_item("Shared", StoreKind::Rules)).unwrap();
        write_folder_file(&dir, StoreKind::Rules, "FR4/Shared.json", Some("Shared"));
        let (items, messages) = load(&dir, StoreKind::Rules);
        assert_eq!(items.iter().filter(|i| i.name == "Shared").count(), 1);
        assert_eq!(items.iter().find(|i| i.name == "Shared").unwrap().folder, "");
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("duplicate name"));
    }

    #[test]
    fn save_into_a_new_folder_writes_one_file() {
        let dir = temp_dir("save-folder");
        let mut item = user_item("Four", StoreKind::Stackups);
        item.folder = "FR4/4L".into();
        save_item(&dir, StoreKind::Stackups, item).unwrap();
        let file = folder_path(&dir, StoreKind::Stackups).join("FR4/4L/Four.json");
        assert!(file.exists());
        assert!(!path(&dir, StoreKind::Stackups).exists(), "the flat file is not touched");
        assert!(!dir.join("Stackups.json.tmp").exists());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(raw["name"], "Four");
        assert_eq!(raw["description"], "mine");
        assert!(raw.get("folder").is_none(), "the folder is the file's place, not a key in it");
        assert_eq!(
            user_names(&items(&dir, StoreKind::Stackups), StoreKind::Stackups),
            vec![("FR4/4L".to_string(), "Four".to_string())]
        );
    }

    #[test]
    fn saving_an_existing_folder_item_rewrites_its_file_in_place() {
        let dir = temp_dir("save-in-place");
        write_folder_file(&dir, StoreKind::Rules, "Old/Keep.json", Some("Keep"));
        let mut item = user_item("Keep", StoreKind::Rules);
        item.description = "new".into();
        item.folder = "Elsewhere".into();
        save_item(&dir, StoreKind::Rules, item).unwrap();
        assert!(!folder_path(&dir, StoreKind::Rules).join("Elsewhere").exists());
        let (items, messages) = load(&dir, StoreKind::Rules);
        assert!(messages.is_empty(), "{messages:?}");
        let keep = items.iter().find(|i| i.name == "Keep").unwrap();
        assert_eq!((keep.folder.as_str(), keep.description.as_str()), ("Old", "new"));
    }

    #[test]
    fn folder_item_can_be_renamed_and_removed() {
        let dir = temp_dir("rename-folder");
        write_folder_file(&dir, StoreKind::Rules, "Sub/One.json", Some("One"));
        rename_item(&dir, StoreKind::Rules, "One", "Uno").unwrap();
        let root = folder_path(&dir, StoreKind::Rules).join("Sub");
        assert!(root.join("Uno.json").exists());
        assert!(!root.join("One.json").exists());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(root.join("Uno.json")).unwrap()).unwrap();
        assert_eq!(raw["name"], "Uno");
        assert!(rename_item(&dir, StoreKind::Rules, "Uno", "HDI").is_err(), "built-in name");
        save_item(&dir, StoreKind::Rules, user_item("Taken", StoreKind::Rules)).unwrap();
        assert!(rename_item(&dir, StoreKind::Rules, "Uno", "Taken").is_err(), "taken by a flat item");
        remove_item(&dir, StoreKind::Rules, "Uno").unwrap();
        assert!(!root.join("Uno.json").exists());
        assert!(!items(&dir, StoreKind::Rules).iter().any(|i| i.name == "Uno"));
        assert!(remove_item(&dir, StoreKind::Rules, "Uno").is_err());
    }

    #[test]
    fn export_and_import_keep_the_folders() {
        let src = temp_dir("folder-export-src");
        let dst = temp_dir("folder-export-dst");
        let mut item = user_item("Item", StoreKind::Rules);
        item.folder = "A/B".into();
        save_item(&src, StoreKind::Rules, item).unwrap();
        save_item(&src, StoreKind::Rules, user_item("Flat", StoreKind::Rules)).unwrap();
        let file = src.join("rules.json");
        assert_eq!(export_items(&src, StoreKind::Rules, &file).unwrap(), 2);
        let report = import_items(&dst, StoreKind::Rules, &file).unwrap();
        assert_eq!(report.added.len(), 2, "{report:?}");
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        assert!(folder_path(&dst, StoreKind::Rules).join("A/B/Item.json").exists());
        let back = items(&dst, StoreKind::Rules);
        // flat items first, then the folder items
        assert_eq!(
            user_names(&back, StoreKind::Rules),
            vec![(String::new(), "Flat".to_string()), ("A/B".to_string(), "Item".to_string())]
        );
    }

    #[test]
    fn items_see_a_folder_file_added_edited_or_removed_after_the_first_call() {
        let dir = temp_dir("cache-folder");
        assert_eq!(items(&dir, StoreKind::Rules).len(), 3);
        write_folder_file(&dir, StoreKind::Rules, "FR4/Added.json", Some("Added"));
        assert!(items(&dir, StoreKind::Rules).iter().any(|i| i.name == "Added"));
        write_folder_file(&dir, StoreKind::Rules, "FR4/Added.json", Some("Edited"));
        assert!(items(&dir, StoreKind::Rules).iter().any(|i| i.name == "Edited"));
        std::fs::remove_file(folder_path(&dir, StoreKind::Rules).join("FR4/Added.json")).unwrap();
        assert_eq!(items(&dir, StoreKind::Rules).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
