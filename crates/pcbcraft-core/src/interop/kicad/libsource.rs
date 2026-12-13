//! KiCad libraries as a browsable source.
//!
//! `KicadLibs` finds the person's global library tables (the newest KiCad settings folder that has
//! one), or falls back to scanning the stock folders of an installed KiCad. It lists libraries, lists
//! the items of one library cheaply (no full parse: symbol names come from a depth-counting scan,
//! footprint names are file names), loads one item on demand through the readers with LRU
//! caches, and searches the names of all libraries. Nothing from KiCad is copied into the repo: the
//! libraries are read at run time from the installation the person has.

use super::libtable::{self, LibEntry};
use super::{fp, sym};
use crate::interop::sexpr;
use crate::library::{LibComponent, Library};
use crate::model::{FootprintDef, SymbolDef};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Which library kind the browser shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibKind {
    Symbols,
    Footprints,
}

/// A library item found by a search: the library's position in its list, its nickname and the item name.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadHit {
    pub lib: usize,
    pub library: String,
    pub item: String,
}

/// A top-level `(symbol "name" ...)` entry: its name and its byte range in the file text.
#[derive(Clone, Debug, PartialEq)]
pub struct SymSpan {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// Variables a library path may use: the person's own KiCad variables (`environment.vars` of
/// kicad_common.json), process variables, `KIPRJMOD` and the default `KICAD<n>_<X>_DIR` folders of
/// the installed KiCad.
pub struct KicadEnv {
    vars: BTreeMap<String, String>,
    shared: Option<PathBuf>,
    project: Option<PathBuf>,
}

impl KicadEnv {
    pub fn new(shared: Option<PathBuf>, project: Option<PathBuf>, vars: BTreeMap<String, String>) -> Self {
        KicadEnv { vars, shared, project }
    }

    pub fn lookup(&self, name: &str) -> Option<String> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        if let Ok(v) = std::env::var(name) {
            if !v.is_empty() {
                return Some(v);
            }
        }
        if name == "KIPRJMOD" {
            return self.project.as_ref().map(|p| p.display().to_string());
        }
        let sub = default_subdir(name)?;
        self.shared.as_ref().map(|s| s.join(sub).display().to_string())
    }
}

/// Folder of the installed KiCad that a `KICAD<n>_<X>_DIR` variable stands for (n = 6..10).
fn default_subdir(name: &str) -> Option<&'static str> {
    let rest = name.strip_prefix("KICAD")?;
    let (ver, what) = rest.split_once('_')?;
    if !matches!(ver, "6" | "7" | "8" | "9" | "10") {
        return None;
    }
    match what {
        "SYMBOL_DIR" => Some("symbols"),
        "FOOTPRINT_DIR" => Some("footprints"),
        "3DMODEL_DIR" => Some("3dmodels"),
        "TEMPLATE_DIR" => Some("template"),
        _ => None,
    }
}

/// A small least-recently-used cache: `get` moves the entry to the front, `put` drops the oldest one
/// when full.
pub struct Lru<K, V> {
    cap: usize,
    items: Vec<(K, V)>, // least recent first
}

impl<K: PartialEq + Clone, V: Clone> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru {
            cap: cap.max(1),
            items: vec![],
        }
    }

    pub fn get(&mut self, k: &K) -> Option<V> {
        let i = self.items.iter().position(|(q, _)| q == k)?;
        let e = self.items.remove(i);
        let v = e.1.clone();
        self.items.push(e);
        Some(v)
    }

    pub fn put(&mut self, k: K, v: V) {
        if let Some(i) = self.items.iter().position(|(q, _)| *q == k) {
            self.items.remove(i);
        }
        if self.items.len() >= self.cap {
            self.items.remove(0);
        }
        self.items.push((k, v));
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The catalogue of the KiCad libraries of this computer (or of a KiCad folder given by the person).
pub struct KicadLibs {
    /// The KiCad folder (with `symbols`, `footprints`, ...) when one is installed or set.
    pub shared: Option<PathBuf>,
    /// KiCad's settings folder whose tables were read, when found.
    pub config_dir: Option<PathBuf>,
    pub env: KicadEnv,
    pub symbol_libs: Vec<LibEntry>,
    pub footprint_libs: Vec<LibEntry>,
    /// Libraries left out and files that could not be read, for the panel and the MCP answer.
    pub warnings: Vec<String>,
    /// Item names of each library, read on first use (this is the search index).
    names: HashMap<(LibKind, usize), Arc<Vec<String>>>,
    /// Parsed symbol libraries (whole files), most recent last.
    sym_cache: Lru<PathBuf, Arc<Vec<SymbolDef>>>,
    /// Parsed footprints by file, most recent last.
    fp_cache: Lru<PathBuf, FootprintDef>,
}

impl KicadLibs {
    /// Reads the global tables of the newest KiCad settings folder that has one; `shared_override`
    /// replaces the installed KiCad folder (Preferences > Data Management > File-based Libraries).
    /// `project_dir` is `${KIPRJMOD}`. Never fails: problems are listed in `warnings`.
    pub fn open(shared_override: Option<&Path>, project_dir: Option<&Path>) -> KicadLibs {
        let mut warnings = vec![];
        let shared = match shared_override {
            Some(p) if p.is_dir() => Some(p.to_path_buf()),
            Some(p) => {
                warnings.push(format!("KiCad folder {} not found; using the installed KiCad", p.display()));
                crate::interop::kicad::shared_dir()
            }
            None => crate::interop::kicad::shared_dir(),
        };
        let config_dir = config_root().and_then(|r| newest_config_with_tables(&r));
        Self::from_parts(shared, config_dir, project_dir, warnings)
    }

    /// The catalogue from explicit folders: `shared` is the KiCad folder (fallback scan and `${KICAD*_DIR}`),
    /// `config_dir` the KiCad settings folder holding the tables (none = scan `shared` only).
    pub fn from_parts(shared: Option<PathBuf>, config_dir: Option<PathBuf>, project_dir: Option<&Path>, mut warnings: Vec<String>) -> KicadLibs {
        let vars = config_dir.as_ref().map(|c| common_vars(&c.join("kicad_common.json"))).unwrap_or_default();
        let env = KicadEnv::new(shared.clone(), project_dir.map(Path::to_path_buf), vars);
        let mut symbol_libs = vec![];
        let mut footprint_libs = vec![];
        if let Some(c) = &config_dir {
            symbol_libs = load_table(&c.join("sym-lib-table"), &env, &mut warnings, 0);
            footprint_libs = load_table(&c.join("fp-lib-table"), &env, &mut warnings, 0);
        }
        if let Some(s) = &shared {
            if symbol_libs.is_empty() {
                symbol_libs = scan_symbol_folder(&s.join("symbols"));
            }
            if footprint_libs.is_empty() {
                footprint_libs = scan_footprint_folder(&s.join("footprints"));
            }
        } else if symbol_libs.is_empty() && footprint_libs.is_empty() {
            warnings.push("No KiCad library tables and no installed KiCad found".into());
        }
        KicadLibs {
            shared,
            config_dir,
            env,
            symbol_libs,
            footprint_libs,
            warnings,
            names: HashMap::new(),
            sym_cache: Lru::new(3),
            fp_cache: Lru::new(64),
        }
    }

    /// The libraries of one kind, in table order.
    pub fn libraries(&self, kind: LibKind) -> &[LibEntry] {
        match kind {
            LibKind::Symbols => &self.symbol_libs,
            LibKind::Footprints => &self.footprint_libs,
        }
    }

    /// Item names of library `lib` (symbol names in file order, footprint names sorted), read once.
    pub fn items(&mut self, kind: LibKind, lib: usize) -> Result<Arc<Vec<String>>, String> {
        if let Some(v) = self.names.get(&(kind, lib)) {
            return Ok(v.clone());
        }
        let path = self.libraries(kind).get(lib).ok_or("No such library")?.path.clone();
        let names = match kind {
            LibKind::Symbols => {
                let text = read_text(&path)?;
                scan_symbols(&text).into_iter().map(|s| s.name).collect()
            }
            LibKind::Footprints => footprint_names(&path)?,
        };
        let names = Arc::new(names);
        self.names.insert((kind, lib), names.clone());
        Ok(names)
    }

    /// Items whose name contains `query` (case-insensitive), across every library of `kind`, at most
    /// `limit`. The first search reads the name lists of all libraries (kept in memory afterwards).
    pub fn search(&mut self, kind: LibKind, query: &str, limit: usize) -> Vec<KicadHit> {
        let q = query.trim().to_ascii_lowercase();
        let mut out = vec![];
        if q.is_empty() {
            return out;
        }
        for lib in 0..self.libraries(kind).len() {
            let items = match self.items(kind, lib) {
                Ok(v) => v,
                Err(e) => {
                    self.warnings.push(e);
                    continue;
                }
            };
            let library = self.libraries(kind)[lib].name.clone();
            for item in items.iter() {
                if item.to_ascii_lowercase().contains(&q) {
                    out.push(KicadHit {
                        lib,
                        library: library.clone(),
                        item: item.clone(),
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    /// The symbol `item` of symbol library `lib`, and the value of its `Footprint` property (`Lib:Name`).
    pub fn symbol(&mut self, lib: usize, item: &str) -> Result<(SymbolDef, Option<String>), String> {
        let entry = self.symbol_libs.get(lib).ok_or("No such library")?;
        let (path, libname) = (entry.path.clone(), entry.name.clone());
        let text = read_text(&path)?;
        let defs = match self.sym_cache.get(&path) {
            Some(d) => d,
            None => {
                let imp = sym::read_lib(&text).map_err(|e| format!("{libname}: {e}"))?;
                self.warnings.extend(imp.warnings.iter().map(|w| format!("{libname}: {w}")));
                let d = Arc::new(imp.value);
                self.sym_cache.put(path.clone(), d.clone());
                d
            }
        };
        let def = defs
            .iter()
            .find(|d| d.name == item)
            .cloned()
            .ok_or_else(|| format!("{item} is not in {libname}"))?;
        let fp_ref = footprint_property(&text, item);
        Ok((def, fp_ref))
    }

    /// The footprint `item` of footprint library `lib` (a `.pretty` folder).
    pub fn footprint(&mut self, lib: usize, item: &str) -> Result<FootprintDef, String> {
        let dir = self.footprint_libs.get(lib).ok_or("No such library")?.path.clone();
        self.load_footprint(&dir, item)
    }

    /// The footprint named by a `Lib:Name` reference: the library of that nickname in the tables, else
    /// the `<KiCad>/footprints/<Lib>.pretty` folder.
    pub fn footprint_ref(&mut self, reference: &str) -> Result<FootprintDef, String> {
        let (lib_name, item) = reference
            .split_once(':')
            .ok_or_else(|| format!("'{reference}' is not a Lib:Name footprint reference"))?;
        let dir = match self.footprint_libs.iter().find(|l| l.name == lib_name) {
            Some(l) => l.path.clone(),
            None => {
                let shared = self
                    .shared
                    .clone()
                    .ok_or_else(|| format!("Library {lib_name} is not in the tables and no KiCad is installed"))?;
                shared.join("footprints").join(format!("{lib_name}.pretty"))
            }
        };
        self.load_footprint(&dir, item)
    }

    fn load_footprint(&mut self, dir: &Path, item: &str) -> Result<FootprintDef, String> {
        let path = dir.join(format!("{item}.kicad_mod"));
        if let Some(d) = self.fp_cache.get(&path) {
            return Ok(d);
        }
        let text = read_text(&path)?;
        let imp = fp::read(&text, item).map_err(|e| format!("{}: {e}", path.display()))?;
        self.warnings.extend(imp.warnings.iter().map(|w| format!("{item}: {w}")));
        self.fp_cache.put(path, imp.value.clone());
        Ok(imp.value)
    }
}

/// Top-level `(symbol "name" ...)` entries of a `.kicad_sym` text, found by counting parentheses
/// (strings and `#` comments are skipped). Units such as `R_1_1` sit one level deeper and are not
/// listed. The tree is never built, so this is cheap on big libraries.
pub fn scan_symbols(text: &str) -> Vec<SymSpan> {
    let b = text.as_bytes();
    let mut out = vec![];
    let mut depth = 0usize;
    let mut open: Option<(String, usize)> = None;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i = skip_string(b, i);
                continue;
            }
            b'#' if i == 0 || b[i - 1] == b'\n' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'(' => {
                depth += 1;
                if depth == 2 {
                    if let Some(name) = symbol_head(b, i + 1) {
                        open = Some((name, i));
                    }
                }
            }
            b')' => {
                if depth == 2 {
                    if let Some((name, start)) = open.take() {
                        out.push(SymSpan { name, start, end: i + 1 });
                    }
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// `symbol "name"` right after an opening parenthesis at `i`; the name, unescaped.
fn symbol_head(b: &[u8], mut i: usize) -> Option<String> {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if !b[i..].starts_with(b"symbol") {
        return None;
    }
    i += 6;
    if !matches!(b.get(i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        return None;
    }
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let mut name = vec![];
    i += 1;
    while i < b.len() && b[i] != b'"' {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
        }
        name.push(b[i]);
        i += 1;
    }
    Some(String::from_utf8_lossy(&name).into_owned())
}

/// Index just past the string that starts at `i` (a `"`).
fn skip_string(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    b.len()
}

/// The value of the `Footprint` property of the symbol `item` in a `.kicad_sym` text (`Lib:Name`),
/// when it is set. Only that symbol's block is parsed.
pub fn footprint_property(text: &str, item: &str) -> Option<String> {
    let span = scan_symbols(text).into_iter().find(|s| s.name == item)?;
    let block = sexpr::parse(&text[span.start..span.end]).ok()?;
    let value = block.children("property").find(|p| p.arg(0) == Some("Footprint")).and_then(|p| p.arg(1))?;
    (!value.trim().is_empty()).then(|| value.to_string())
}

fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// File stems of the `.kicad_mod` files of a `.pretty` folder, sorted.
fn footprint_names(dir: &Path) -> Result<Vec<String>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("kicad_mod") {
                p.file_stem().and_then(|s| s.to_str()).map(str::to_string)
            } else {
                None
            }
        })
        .collect();
    names.sort();
    Ok(names)
}

/// Loads one table file. Nested `Table` entries are read too (up to 4 levels). Disabled entries are
/// already gone; KiCad kinds other than "KiCad" are reported and skipped; missing files are reported.
fn load_table(file: &Path, env: &KicadEnv, warnings: &mut Vec<String>, depth: u8) -> Vec<LibEntry> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(_) => return vec![],
    };
    let entries = match libtable::read_table(&text, &|v: &str| env.lookup(v)) {
        Ok(e) => e,
        Err(e) => {
            warnings.push(format!("{}: {e}", file.display()));
            return vec![];
        }
    };
    let mut out = vec![];
    for e in entries {
        if e.kind.eq_ignore_ascii_case("Table") {
            if depth < 4 && e.path.is_file() {
                out.extend(load_table(&e.path, env, warnings, depth + 1));
            } else {
                warnings.push(format!("table {} not found", e.path.display()));
            }
        } else if !e.kind.eq_ignore_ascii_case("KiCad") {
            warnings.push(format!("library {} has type {} (not read)", e.name, e.kind));
        } else if e.path.exists() {
            out.push(e);
        } else {
            warnings.push(format!("library {} not found at {}", e.name, e.path.display()));
        }
    }
    out
}

/// `symbols/*.kicad_sym` of a KiCad folder, sorted by file name (used without tables).
fn scan_symbol_folder(dir: &Path) -> Vec<LibEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("kicad_sym"))
        .collect();
    paths.sort();
    paths.into_iter().map(|p| lib_entry(&p, "kicad_sym")).collect()
}

/// `footprints/*.pretty` folders of a KiCad folder, sorted by name (used without tables).
fn scan_footprint_folder(dir: &Path) -> Vec<LibEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.extension().and_then(|x| x.to_str()) == Some("pretty"))
        .collect();
    paths.sort();
    paths.into_iter().map(|p| lib_entry(&p, "pretty")).collect()
}

fn lib_entry(path: &Path, ext: &str) -> LibEntry {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let name = name.strip_suffix(&format!(".{ext}")).unwrap_or(name).to_string();
    LibEntry {
        name,
        kind: "KiCad".into(),
        uri: path.display().to_string(),
        path: path.to_path_buf(),
        descr: String::new(),
    }
}

/// KiCad's settings root: `~/Library/Preferences/kicad` (macOS), `%APPDATA%\kicad` (Windows),
/// `$XDG_CONFIG_HOME/kicad` or `~/.config/kicad` (Linux).
pub fn config_root() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Preferences/kicad"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("kicad"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|c| c.join("kicad"))
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// The newest `<major.minor>` folder under `root` that holds a symbol or footprint table.
fn newest_config_with_tables(root: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<((u32, u32), PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|p| {
            let v = p.file_name()?.to_str()?.to_string();
            let (maj, min) = v.split_once('.')?;
            Some(((maj.parse().ok()?, min.parse().ok()?), p))
        })
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.0));
    dirs.into_iter()
        .map(|(_, p)| p)
        .find(|p| p.join("sym-lib-table").is_file() || p.join("fp-lib-table").is_file())
}

/// `environment.vars` of KiCad's kicad_common.json (the person's own path variables).
fn common_vars(file: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(file) else { return out };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return out;
    };
    if let Some(vars) = v.get("environment").and_then(|e| e.get("vars")).and_then(|x| x.as_object()) {
        for (k, val) in vars {
            if let Some(s) = val.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
}

/// Imports a KiCad symbol into the PCBCraft library. Its definition is stored as `Lib:Item` (KiCad's own
/// reference style, so equal item names in two libraries don't clash); its `Footprint` property
/// (`Lib:Name`) is imported too, when it names a footprint that can be read. Importing the same item
/// again finds the component already there. Returns the component's name for placement.
pub fn import_symbol(cat: &mut KicadLibs, library: &mut Library, lib: usize, item: &str) -> Result<ImportReport, String> {
    let lib_name = cat.symbol_libs.get(lib).ok_or("No such library")?.name.clone();
    let (def, fp_ref) = cat.symbol(lib, item)?;
    let mut warnings = vec![];
    let fp_name = match fp_ref {
        None => None,
        Some(r) => match import_footprint_ref(cat, library, &r) {
            Ok(n) => Some(n),
            Err(e) => {
                warnings.push(format!("footprint {r} not imported: {e}"));
                None
            }
        },
    };
    let sym_name = format!("{lib_name}:{item}");
    if !library.symbols.iter().any(|d| d.name == sym_name) {
        library.symbols.push(SymbolDef {
            name: sym_name.clone(),
            ..def.clone()
        });
    }
    let existing = library
        .items
        .iter()
        .find(|c| c.symbol.as_deref() == Some(sym_name.as_str()) && c.footprints.first().map(String::as_str) == fp_name.as_deref())
        .map(|c| c.name.clone());
    if let Some(component) = existing {
        return Ok(ImportReport { component, warnings });
    }
    let comp = LibComponent {
        links: Vec::new(),
        name: library.unique_name(item),
        description: if def.description.is_empty() {
            format!("KiCad {lib_name}:{item}")
        } else {
            def.description.clone()
        },
        symbol: Some(sym_name),
        footprints: fp_name.into_iter().collect(),
        pin_map: vec![],
        value: if def.default_value.is_empty() {
            item.to_string()
        } else {
            def.default_value.clone()
        },
        params: vec![("Source".into(), format!("KiCad library {lib_name}"))],
        net_tie: false,
        pin_swap: vec![],
        gate_swap: false,
        component_type: String::new(),
        pin_maps: vec![],
        alt_symbols: vec![],
        symbol_alt: 0,
        buy_links: vec![],
    };
    let component = comp.name.clone();
    library.upsert(comp, None)?;
    Ok(ImportReport { component, warnings })
}

/// Imports a KiCad footprint (a board-only component, named `Lib:Item`). See `import_symbol`.
pub fn import_footprint(cat: &mut KicadLibs, library: &mut Library, lib: usize, item: &str) -> Result<ImportReport, String> {
    let lib_name = cat.footprint_libs.get(lib).ok_or("No such library")?.name.clone();
    let key = format!("{lib_name}:{item}");
    let component = import_footprint_ref(cat, library, &key)?;
    let existing = library
        .items
        .iter()
        .find(|c| c.symbol.is_none() && c.footprints.first() == Some(&key))
        .map(|c| c.name.clone());
    if let Some(component) = existing {
        return Ok(ImportReport { component, warnings: vec![] });
    }
    let comp = LibComponent {
        links: Vec::new(),
        name: library.unique_name(item),
        description: format!("KiCad {lib_name}:{item}"),
        symbol: None,
        footprints: vec![component],
        pin_map: vec![],
        value: item.to_string(),
        params: vec![("Source".into(), format!("KiCad library {lib_name}"))],
        net_tie: false,
        pin_swap: vec![],
        gate_swap: false,
        component_type: String::new(),
        pin_maps: vec![],
        alt_symbols: vec![],
        symbol_alt: 0,
        buy_links: vec![],
    };
    let name = comp.name.clone();
    library.upsert(comp, None)?;
    Ok(ImportReport {
        component: name,
        warnings: vec![],
    })
}

/// Adds the footprint `reference` (`Lib:Name`) to the library's footprint definitions, once; returns its key.
fn import_footprint_ref(cat: &mut KicadLibs, library: &mut Library, reference: &str) -> Result<String, String> {
    if library.footprints.iter().any(|d| d.name == reference) {
        return Ok(reference.to_string());
    }
    let mut def = cat.footprint_ref(reference)?;
    def.name = reference.to_string();
    library.footprints.push(def);
    Ok(reference.to_string())
}

/// What an import did: the PCBCraft component to place, and what was left out.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportReport {
    pub component: String,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYM_LIB: &str = r#"(kicad_symbol_lib (version 20231120) (generator "test")
  (symbol "R" (pin_numbers hide) (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 0 0 0))
    (symbol "R_0_1" (rectangle (start -1 -2) (end 1 2)))
    (symbol "R_1_1" (pin passive line (at 0 3 270) (length 1) (name "~" (effects (font (size 1 1)))) (number "1" (effects (font (size 1 1)))))))
  (symbol "Note (x) \"q\"" (property "Footprint" "" (at 0 0 0)))
  (symbol "C" (property "Footprint" "Capacitor_SMD:C_0603_1608Metric" (at 0 0 0)))
)"#;

    #[test]
    fn scan_lists_top_level_symbols_only() {
        let spans = scan_symbols(SYM_LIB);
        let names: Vec<&str> = spans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["R", "Note (x) \"q\"", "C"]);
        let r = &spans[0];
        assert!(SYM_LIB[r.start..r.end].starts_with("(symbol \"R\""));
        assert!(SYM_LIB[r.start..r.end].ends_with("))"));
    }

    #[test]
    fn scan_skips_strings_and_comments() {
        let text = "(kicad_symbol_lib\n# (symbol \"hidden\")\n(symbol \"A\" (property \"x\" \"(symbol \\\"B\\\")\"))\n)";
        assert_eq!(scan_symbols(text).iter().map(|s| s.name.clone()).collect::<Vec<_>>(), ["A"]);
    }

    #[test]
    fn footprint_property_of_one_symbol() {
        assert_eq!(footprint_property(SYM_LIB, "R").as_deref(), Some("Resistor_SMD:R_0603_1608Metric"));
        assert_eq!(footprint_property(SYM_LIB, "C").as_deref(), Some("Capacitor_SMD:C_0603_1608Metric"));
        assert_eq!(footprint_property(SYM_LIB, "Note (x) \"q\""), None);
        assert_eq!(footprint_property(SYM_LIB, "missing"), None);
    }

    #[test]
    fn env_defaults_and_user_variables() {
        let mut vars = BTreeMap::new();
        vars.insert("KICAD_MY_LIBS".to_string(), "/my/libs".to_string());
        let env = KicadEnv::new(Some(PathBuf::from("/opt/kicad")), Some(PathBuf::from("/work/board")), vars);
        let sub = |s: &str| PathBuf::from("/opt/kicad").join(s).display().to_string();
        assert_eq!(env.lookup("KICAD8_SYMBOL_DIR"), Some(sub("symbols")));
        assert_eq!(env.lookup("KICAD9_FOOTPRINT_DIR"), Some(sub("footprints")));
        assert_eq!(env.lookup("KICAD10_3DMODEL_DIR"), Some(sub("3dmodels")));
        assert_eq!(env.lookup("KICAD6_TEMPLATE_DIR"), Some(sub("template")));
        assert_eq!(env.lookup("KICAD_MY_LIBS").as_deref(), Some("/my/libs"));
        assert_eq!(env.lookup("KIPRJMOD"), Some("/work/board".to_string()));
        assert_eq!(env.lookup("KICAD5_SYMBOL_DIR"), None);
        let none = KicadEnv::new(None, None, BTreeMap::new());
        assert_eq!(none.lookup("KICAD8_SYMBOL_DIR"), None);
        assert_eq!(none.lookup("KIPRJMOD"), None);
    }

    #[test]
    fn table_paths_resolve_through_the_environment() {
        let env = KicadEnv::new(Some(PathBuf::from("/opt/kicad")), None, BTreeMap::new());
        let text = r#"(sym_lib_table (version 7) (lib (name "Device")(type "KiCad")(uri "${KICAD8_SYMBOL_DIR}/Device.kicad_sym")(options "")(descr "")))"#;
        let libs = libtable::read_table(text, &|v: &str| env.lookup(v)).unwrap();
        assert_eq!(libs[0].path, PathBuf::from("/opt/kicad").join("symbols").join("Device.kicad_sym"));
    }

    #[test]
    fn lru_keeps_the_most_recent() {
        let mut c: Lru<u32, u32> = Lru::new(2);
        c.put(1, 10);
        c.put(2, 20);
        assert_eq!(c.get(&1), Some(10)); // 2 is now the oldest
        c.put(3, 30);
        assert_eq!(c.get(&2), None);
        assert_eq!(c.get(&1), Some(10));
        assert_eq!(c.get(&3), Some(30));
        assert_eq!(c.len(), 2);
    }

    fn temp_root(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pcbcraft_kicad_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn fallback_scan_and_item_lists() {
        let root = temp_root("scan");
        std::fs::create_dir_all(root.join("symbols")).unwrap();
        std::fs::create_dir_all(root.join("footprints/Resistor_SMD.pretty")).unwrap();
        std::fs::write(root.join("symbols/Device.kicad_sym"), SYM_LIB).unwrap();
        std::fs::write(root.join("symbols/notes.txt"), "x").unwrap();
        std::fs::write(root.join("footprints/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod"), "(footprint \"x\")").unwrap();
        std::fs::write(root.join("footprints/Resistor_SMD.pretty/R_0805_2012Metric.kicad_mod"), "(footprint \"y\")").unwrap();
        let mut cat = KicadLibs::from_parts(Some(root.clone()), None, None, vec![]);
        // no KiCad tables for a temp folder: the fallback scan is used when the user's tables are absent
        assert_eq!(cat.symbol_libs.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Device"]);
        assert_eq!(cat.footprint_libs.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Resistor_SMD"]);
        let fp = cat.footprint_libs.iter().position(|l| l.name == "Resistor_SMD").unwrap();
        assert_eq!(*cat.items(LibKind::Footprints, fp).unwrap(), ["R_0603_1608Metric", "R_0805_2012Metric"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_is_case_insensitive_and_capped() {
        let root = temp_root("search");
        std::fs::create_dir_all(root.join("symbols")).unwrap();
        std::fs::write(root.join("symbols/Device.kicad_sym"), SYM_LIB).unwrap();
        let mut cat = KicadLibs::from_parts(Some(root.clone()), None, None, vec![]);
        let hits = cat.search(LibKind::Symbols, "C", 10);
        assert_eq!(hits.iter().map(|h| h.item.as_str()).collect::<Vec<_>>(), ["C"]);
        assert_eq!(cat.search(LibKind::Symbols, "c", 1).len(), 1);
        assert!(cat.search(LibKind::Symbols, "  ", 10).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
