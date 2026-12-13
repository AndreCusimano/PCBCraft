//! The libraries of this computer. The library folder (`prefs.library_dir`) holds one folder per
//! library, `<root>/<Name>/`, with `Components.json`, `Symbols.json`, `Footprints.json` and `Library.json`
//! (see `library.rs`). A library is self-contained: its components use only its own symbols and footprints,
//! so exporting one library carries the whole catalogue. The project's own library (`DocKind::Library`) is
//! not here; it lives in the project document.
//!
//! `Libraries` lists the folders, makes, renames, removes, exports and imports them, and names the active
//! library (the one the editors and the Components panel use; `WorkbenchApp::lib`). A library that isn't
//! persisted (screenshot and test runs) lists the one default library and writes nothing.

use crate::library::{self, LibComponent, LibContents, Library, FOOTPRINTS_FILE, LIB_FILE, META_FILE, SYMBOLS_FILE, TEMPLATES_FILE};
use crate::model::{builtin_footprint, builtin_symbol, FootprintDef, SymbolDef};
use crate::util::zip;
use std::path::{Path, PathBuf};

/// The library every new folder starts with, and the one an old single-file library is moved into.
pub const DEFAULT_LIBRARY: &str = "PCBCraft";
/// The files a library folder holds.
pub const LIB_FILES: [&str; 5] = [LIB_FILE, SYMBOLS_FILE, FOOTPRINTS_FILE, META_FILE, TEMPLATES_FILE];

/// The libraries listed under one library folder.
pub struct Libraries {
    /// The library folder (`prefs.library_dir`).
    pub root: PathBuf,
    /// False for screenshot and test runs: nothing is written to disk.
    pub persist: bool,
    /// The library names (folder names), sorted.
    pub names: Vec<String>,
    /// The library the editors and placement use.
    pub active: String,
    /// What the last `open` did besides opening: a moved old file, or a problem with it.
    pub notice: Option<String>,
}

/// Why a library name can't be used, or `Ok` with the trimmed name.
pub fn valid_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("The library needs a name".into());
    }
    if n.len() > 100 || n.starts_with('.') || n.chars().any(|c| "/\\:*?\"<>|".contains(c) || c.is_control()) {
        return Err(format!(
            "'{n}' can't be a library name (no / \\ : * ? \" < > | , no leading dot, at most 100 characters)"
        ));
    }
    Ok(n.to_string())
}

/// The library names under `root`: its sub-folders that hold a library file, sorted.
pub fn scan(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(root) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir() && LIB_FILES.iter().any(|f| e.path().join(f).is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => vec![],
    };
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
}

/// Moves an old single-file library (`<root>/Components.json`, formats 0 to 2, which held symbols and
/// footprints too) into the folder "PCBCraft", and renames the old file to `Components.json.pre-libraries.bak`
/// (never deleted; a second move gets `.bak.1`, ...). Nothing happens when there is no old file, or when the
/// folder already holds a library. Returns the note to show, if anything moved.
pub fn migrate_legacy(root: &Path) -> Result<Option<String>, String> {
    let legacy = root.join(LIB_FILE);
    if !legacy.is_file() {
        return Ok(None);
    }
    let dir = root.join(DEFAULT_LIBRARY);
    if LIB_FILES.iter().any(|f| dir.join(f).exists()) {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&legacy).map_err(|e| format!("Couldn't read {}: {e}", legacy.display()))?;
    let (contents, _) = library::parse_library(&text).map_err(|e| format!("Couldn't read {}: {e}", legacy.display()))?;
    let mut lib = Library {
        dir: dir.clone(),
        items: contents.components,
        symbols: contents.symbols,
        footprints: contents.footprints,
        persist: true,
        mem_types: None,
        last_error: None,
    };
    lib.save()?;
    let bak = (0..)
        .map(|n| {
            root.join(if n == 0 {
                format!("{LIB_FILE}.pre-libraries.bak")
            } else {
                format!("{LIB_FILE}.pre-libraries.bak.{n}")
            })
        })
        .find(|p| !p.exists())
        .unwrap_or_default();
    std::fs::rename(&legacy, &bak).map_err(|e| format!("The library was copied to {DEFAULT_LIBRARY}, but the old file couldn't be renamed: {e}"))?;
    Ok(Some(format!(
        "The old component library was moved to the library {DEFAULT_LIBRARY}; the old file is kept as {}",
        bak.display()
    )))
}

/// Packs the library files of `lib` for an export: (entry name, bytes), entries under "<name>/".
fn zip_entries(lib: &Library) -> Result<Vec<(String, Vec<u8>)>, String> {
    let name = lib.name();
    let files = lib.files()?;
    let mut out: Vec<(String, Vec<u8>)> = files.into_iter().map(|(f, text)| (format!("{name}/{f}"), text.into_bytes())).collect();
    // The templates are a store file of their own (`part_types`), written as they are.
    if let Ok(bytes) = std::fs::read(lib.dir.join(TEMPLATES_FILE)) {
        out.push((format!("{name}/{TEMPLATES_FILE}"), bytes));
    }
    Ok(out)
}

impl Libraries {
    /// Opens the library folder `root`: moves an old single-file library in (`migrate_legacy`), creates
    /// "PCBCraft" when the folder holds no library, and picks "PCBCraft" (or the first library) as active.
    /// A problem with the old file is kept in `notice`; the libraries still open.
    pub fn open(root: PathBuf, persist: bool) -> Libraries {
        if !persist {
            return Libraries {
                root,
                persist,
                names: vec![DEFAULT_LIBRARY.into()],
                active: DEFAULT_LIBRARY.into(),
                notice: None,
            };
        }
        let notice = match migrate_legacy(&root) {
            Ok(n) => n,
            Err(e) => Some(e),
        };
        let mut libs = Libraries {
            root,
            persist,
            names: vec![],
            active: String::new(),
            notice,
        };
        libs.names = scan(&libs.root);
        if libs.names.is_empty() {
            let mut fresh = Library {
                dir: libs.root.join(DEFAULT_LIBRARY),
                items: vec![],
                symbols: vec![],
                footprints: vec![],
                persist: true,
                mem_types: None,
                last_error: None,
            };
            if let Err(e) = fresh.save() {
                libs.notice = Some(format!("Couldn't create the library {DEFAULT_LIBRARY}: {e}"));
            }
            libs.names = scan(&libs.root);
        }
        libs.active = libs
            .names
            .iter()
            .find(|n| *n == DEFAULT_LIBRARY)
            .or(libs.names.first())
            .cloned()
            .unwrap_or_else(|| DEFAULT_LIBRARY.into());
        libs
    }

    /// The set around one library already open (the app builds it from `WorkbenchApp::lib`): the folder's
    /// libraries when the library is persisted, else just this one.
    pub fn around(lib: &Library) -> Libraries {
        let root = lib.dir.parent().map(Path::to_path_buf).unwrap_or_default();
        let active = lib.name();
        let mut names = if lib.persist { scan(&root) } else { vec![] };
        if !names.contains(&active) {
            names.push(active.clone());
            names.sort_by_key(|n| n.to_ascii_lowercase());
        }
        Libraries {
            root,
            persist: lib.persist,
            names,
            active,
            notice: None,
        }
    }

    /// Makes `preferred` the active library when the folder has it; else "PCBCraft" when it has it, else the
    /// first library. (The default library saved in the preferences.) The active library gets the templates
    /// of the general folder (its old `PartTypes.json`) when it has no templates file yet.
    pub fn pick(&mut self, preferred: &str) {
        let has = |want: &str| self.names.iter().find(|n| n.as_str() == want).cloned();
        self.active = has(preferred)
            .or_else(|| has(DEFAULT_LIBRARY))
            .or_else(|| self.names.first().cloned())
            .unwrap_or_default();
        if self.persist && !self.active.is_empty() {
            if let Err(e) = crate::part_types::migrate(&self.dir_of(&self.active), Some(&self.root)) {
                eprintln!("templates: {e}");
            }
        }
    }

    /// The folder of library `name`.
    pub fn dir_of(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Opens library `name` for editing (persisted when this set is).
    pub fn open_lib(&self, name: &str) -> Library {
        Library::open(self.dir_of(name), self.persist)
    }

    /// Re-reads the folder list (after a create, rename, remove or import done elsewhere).
    pub fn refresh(&mut self) {
        if self.persist {
            self.names = scan(&self.root);
        }
        if !self.names.contains(&self.active) {
            self.active = self.names.first().cloned().unwrap_or_default();
        }
    }

    fn taken(&self, name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(name)) || (self.persist && self.dir_of(name).exists())
    }

    /// Makes an empty library called `name`.
    pub fn create(&mut self, name: &str) -> Result<String, String> {
        let name = valid_name(name)?;
        if self.taken(&name) {
            return Err(format!("A library called {name} already exists"));
        }
        if self.persist {
            let mut lib = Library {
                dir: self.dir_of(&name),
                items: vec![],
                symbols: vec![],
                footprints: vec![],
                persist: true,
                mem_types: None,
                last_error: None,
            };
            lib.save()?;
        } else {
            self.names.push(name.clone());
            self.names.sort_by_key(|n| n.to_ascii_lowercase());
        }
        self.refresh();
        Ok(name)
    }

    /// Renames library `old` to `new` (its folder too). The active library follows the rename.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<String, String> {
        let new = valid_name(new)?;
        if !self.names.iter().any(|n| n == old) {
            return Err(format!("No library called {old}"));
        }
        if new != old && self.taken(&new) {
            return Err(format!("A library called {new} already exists"));
        }
        if self.persist && new != old {
            std::fs::rename(self.dir_of(old), self.dir_of(&new)).map_err(|e| e.to_string())?;
        }
        if self.active == old {
            self.active = new.clone();
        }
        self.refresh();
        if !self.persist {
            self.names.retain(|n| n != old);
            self.names.push(new.clone());
            self.names.sort_by_key(|n| n.to_ascii_lowercase());
        }
        Ok(new)
    }

    /// Deletes library `name`: its library files go (and its folder, when that is then empty). The last
    /// library can't be deleted.
    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        if !self.names.iter().any(|n| n == name) {
            return Err(format!("No library called {name}"));
        }
        if self.names.len() == 1 {
            return Err("The last library can't be deleted".into());
        }
        if self.persist {
            for f in LIB_FILES {
                let p = self.dir_of(name).join(f);
                if p.exists() {
                    std::fs::remove_file(&p).map_err(|e| e.to_string())?;
                }
            }
            let _ = std::fs::remove_dir(self.dir_of(name));
        }
        self.names.retain(|n| n != name);
        if self.active == name {
            self.active = self.names.first().cloned().unwrap_or_default();
        }
        Ok(())
    }

    /// Writes library `name` as a zip file at `path` (entries "<name>/<file>"). Returns the number of files.
    pub fn export(&self, name: &str, path: &Path) -> Result<usize, String> {
        if !self.names.iter().any(|n| n == name) {
            return Err(format!("No library called {name}"));
        }
        let lib = self.open_lib(name);
        let entries = zip_entries(&lib)?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, zip::write(&entries)).map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
        Ok(entries.len())
    }

    /// Reads a library zip written by `export` and adds it as a library: its name is the folder name in the
    /// zip, or `as_name`. Nothing is written unless every file reads. A name already in use is an error.
    /// Old-format files are upgraded on the way in. Returns the new library's name.
    pub fn import(&mut self, zip_file: &Path, as_name: Option<&str>) -> Result<String, String> {
        let bytes = std::fs::read(zip_file).map_err(|e| format!("Couldn't read {}: {e}", zip_file.display()))?;
        let entries = zip::read(&bytes).map_err(|e| format!("{} is not a zip file: {e}", zip_file.display()))?;
        let mut source: Option<String> = None;
        let mut contents = LibContents::default();
        let mut found = 0;
        let mut templates: Option<String> = None;
        for (path, data) in &entries {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() != 2 || !LIB_FILES.contains(&parts[1]) {
                return Err(format!("{} is not a library: unexpected entry '{path}'", zip_file.display()));
            }
            match &source {
                None => source = Some(parts[0].to_string()),
                Some(s) if s != parts[0] => return Err(format!("{} holds more than one library", zip_file.display())),
                _ => {}
            }
            if parts[1] == META_FILE {
                continue;
            }
            let text = String::from_utf8(data.clone()).map_err(|_| format!("'{path}' is not text"))?;
            if parts[1] == TEMPLATES_FILE {
                let format = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|v| v.get("format").and_then(serde_json::Value::as_u64));
                if format != Some(crate::project::library_store::STORE_FORMAT as u64) {
                    return Err(format!("'{path}' can't be read: not a templates file"));
                }
                templates = Some(text);
                continue;
            }
            let (c, _) = library::parse_library(&text).map_err(|e| format!("'{path}' can't be read: {e}"))?;
            contents.components.extend(c.components);
            contents.symbols.extend(c.symbols);
            contents.footprints.extend(c.footprints);
            found += 1;
        }
        let source = source.ok_or_else(|| format!("{} is empty", zip_file.display()))?;
        if found == 0 {
            return Err(format!("{} holds no library files", zip_file.display()));
        }
        let name = valid_name(as_name.unwrap_or(&source))?;
        if self.taken(&name) {
            return Err(format!("A library called {name} already exists; import it under another name"));
        }
        if self.persist {
            let dir = self.dir_of(&name);
            let mut lib = Library {
                dir: dir.clone(),
                items: contents.components,
                symbols: contents.symbols,
                footprints: contents.footprints,
                persist: true,
                mem_types: None,
                last_error: None,
            };
            lib.save()?;
            if let Some(text) = templates {
                crate::library::write_atomic(&dir.join(TEMPLATES_FILE), &text)?;
            }
        } else {
            self.names.push(name.clone());
        }
        self.refresh();
        Ok(name)
    }

    /// The symbol a document names by `name`, searched across the set for old documents: the active library
    /// first, then the other libraries of the folder, then the built-ins. (A library component itself uses
    /// only its own library: `Library::symbol`.)
    pub fn find_symbol(&self, active: &Library, name: &str) -> Option<SymbolDef> {
        if let Some(d) = active.symbols.iter().find(|d| d.name == name) {
            return Some(d.clone());
        }
        for lib in self.others(active) {
            if let Some(d) = lib.symbols.iter().find(|d| d.name == name) {
                return Some(d.clone());
            }
        }
        builtin_symbol(name)
    }

    /// The footprint a document names by `name`, searched as `find_symbol` does.
    pub fn find_footprint(&self, active: &Library, name: &str) -> Option<FootprintDef> {
        if let Some(d) = active.footprints.iter().find(|d| d.name == name) {
            return Some(d.clone());
        }
        for lib in self.others(active) {
            if let Some(d) = lib.footprints.iter().find(|d| d.name == name) {
                return Some(d.clone());
            }
        }
        builtin_footprint(name)
    }

    /// A component by name across the set: the active library first, then the others.
    pub fn find_component(&self, active: &Library, name: &str) -> Option<LibComponent> {
        if let Some(c) = active.component(name) {
            return Some(c.clone());
        }
        self.others(active).into_iter().find_map(|lib| lib.component(name).cloned())
    }

    /// The other libraries of the folder, read without writing them (none when this set isn't persisted).
    fn others(&self, active: &Library) -> Vec<Library> {
        if !self.persist {
            return vec![];
        }
        let own = active.name();
        self.names
            .iter()
            .filter(|n| **n != own)
            .map(|n| Library::load_readonly(self.dir_of(n)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{builtin_components, LibComponent, LIB_FORMAT};
    use crate::model::{builtin_footprint, builtin_symbol};

    /// A fresh folder under the system temp dir, unique per test (removed by the test that makes it).
    fn temp_root(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pcbcraft-libset-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn comp(name: &str, symbol: Option<&str>, footprint: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            symbol: symbol.map(str::to_string),
            footprints: vec![footprint.into()],
            ..LibComponent::blank()
        }
    }

    /// The format-2 single file the old builds wrote (symbols and footprints inside it).
    fn legacy_file(sym_name: &str) -> String {
        let mut sym = builtin_symbol("Resistor").unwrap();
        sym.name = sym_name.into();
        let fp = builtin_footprint("RES-0603").unwrap();
        serde_json::json!({
            "format": 2,
            "components": [{"name": "OLD_R", "symbol": sym_name, "footprints": ["RES-0603"], "pin_map": [["1", "2"]], "value": "10k"}],
            "symbols": [sym],
            "footprints": [fp],
        })
        .to_string()
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(valid_name("  Team Lib ").unwrap(), "Team Lib");
        assert!(valid_name("   ").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name("..").is_err());
        assert!(valid_name(".hidden").is_err());
    }

    #[test]
    fn old_single_file_moves_into_pcbcraft_and_is_kept() {
        let root = temp_root("migrate");
        let old = legacy_file("OLD_SYM");
        std::fs::write(root.join(LIB_FILE), &old).unwrap();

        let libs = Libraries::open(root.clone(), true);
        assert!(libs.notice.as_deref().unwrap_or("").contains("moved"), "{:?}", libs.notice);
        assert_eq!(libs.names, vec![DEFAULT_LIBRARY.to_string()]);
        assert_eq!(libs.active, DEFAULT_LIBRARY);
        assert!(!root.join(LIB_FILE).exists(), "old file renamed away");
        let bak = std::fs::read_to_string(root.join(format!("{LIB_FILE}.pre-libraries.bak"))).unwrap();
        assert_eq!(bak, old, "the old file is kept unchanged");

        let lib = libs.open_lib(DEFAULT_LIBRARY);
        assert_eq!(lib.items.len(), 1);
        assert_eq!(lib.items[0].name, "OLD_R");
        assert_eq!(lib.items[0].pin_map, vec![("1".to_string(), "2".to_string())]);
        assert_eq!(lib.symbols.len(), 1);
        assert_eq!(lib.symbols[0].name, "OLD_SYM");
        assert_eq!(lib.footprints.len(), 1);
        for f in LIB_FILES {
            assert!(lib.dir.join(f).is_file(), "{f} written");
        }
        // A second open does not move anything again.
        let again = Libraries::open(root.clone(), true);
        assert!(again.notice.is_none());
        assert_eq!(again.names, vec![DEFAULT_LIBRARY.to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_folder_gets_an_empty_pcbcraft_library() {
        let root = temp_root("empty");
        let libs = Libraries::open(root.clone(), true);
        assert_eq!(libs.names, vec![DEFAULT_LIBRARY.to_string()]);
        let lib = libs.open_lib(DEFAULT_LIBRARY);
        assert!(lib.items.is_empty() && lib.symbols.is_empty() && lib.footprints.is_empty());
        assert!(lib.last_error.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn three_files_round_trip_and_are_format_3() {
        let root = temp_root("files");
        let mut libs = Libraries::open(root.clone(), true);
        libs.create("Team").unwrap();
        let mut lib = libs.open_lib("Team");
        let mut c = comp("R1", Some("Resistor"), "RES-0603");
        c.component_type = "Resistor".into();
        c.set_pin_map_for("RES-0603", vec![("1".into(), "2".into())]);
        lib.upsert(c.clone(), None).unwrap();
        let back = Library::read_files(&lib.dir).unwrap();
        assert_eq!(back.components, vec![c]);
        let comps: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(lib.dir.join(LIB_FILE)).unwrap()).unwrap();
        assert_eq!(comps["format"], LIB_FORMAT);
        assert!(comps.get("symbols").is_none(), "each file holds its own array only");
        let syms: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(lib.dir.join(SYMBOLS_FILE)).unwrap()).unwrap();
        assert_eq!(syms["format"], LIB_FORMAT);
        assert!(lib.dir.join(FOOTPRINTS_FILE).is_file());
        assert!(lib.dir.join(META_FILE).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_rename_remove_and_the_last_library_stays() {
        let root = temp_root("crud");
        let mut libs = Libraries::open(root.clone(), true);
        libs.create("Team").unwrap();
        assert!(libs.create("team").is_err(), "names don't differ by case");
        assert_eq!(libs.names, vec!["PCBCraft".to_string(), "Team".to_string()]);
        libs.active = "Team".into();
        libs.rename("Team", "Crew").unwrap();
        assert_eq!(libs.active, "Crew", "the active library follows the rename");
        assert!(root.join("Crew").join(LIB_FILE).is_file());
        assert!(!root.join("Team").exists());
        libs.remove("Crew").unwrap();
        assert!(!root.join("Crew").exists());
        assert_eq!(libs.active, "PCBCraft");
        assert!(libs.remove("PCBCraft").is_err(), "the last library can't go");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn library_components_see_only_their_own_library() {
        let root = temp_root("autonomy");
        let mut libs = Libraries::open(root.clone(), true);
        libs.create("Other").unwrap();
        // The custom symbol lives in "Other" only.
        let mut other = libs.open_lib("Other");
        let mut sym = builtin_symbol("Resistor").unwrap();
        sym.name = "OTHER_SYM".into();
        other.symbols.push(sym.clone());
        other.save().unwrap();
        let mut home = libs.open_lib(DEFAULT_LIBRARY);
        home.upsert(comp("R_HOME", Some("OTHER_SYM"), "RES-0603"), None).unwrap();
        // The component's own library doesn't have the symbol: the component can't use it.
        let c = home.component("R_HOME").unwrap().clone();
        assert!(home.symbol(c.symbol.as_deref().unwrap()).is_none());
        // A document naming the symbol by name still finds it across the set.
        let active = libs.open_lib(DEFAULT_LIBRARY);
        assert_eq!(libs.find_symbol(&active, "OTHER_SYM").unwrap().name, "OTHER_SYM");
        assert!(libs.find_symbol(&active, "NOPE").is_none());
        assert!(libs.find_component(&active, "R_HOME").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pin_map_per_footprint_with_old_map_as_default() {
        let mut c = comp("U1", Some("Integrated Circuit"), "DIP-8");
        c.pin_map = vec![("1".into(), "1".into())];
        assert_eq!(c.pin_map_for("SOIC-8"), &[("1".to_string(), "1".to_string())], "no entry: the old map");
        c.set_pin_map_for("SOIC-8", vec![("1".into(), "5".into())]);
        assert_eq!(c.pin_map_for("SOIC-8"), &[("1".to_string(), "5".to_string())]);
        assert_eq!(c.pin_map_for("DIP-8"), &[("1".to_string(), "1".to_string())]);
        c.set_pin_map_for("SOIC-8", vec![]);
        assert_eq!(c.pin_map_for("SOIC-8"), &[("1".to_string(), "1".to_string())], "an empty map removes the entry");
        // A format-2 file (no pin_maps, no component_type) reads with the defaults.
        let s = r#"{"format":2,"components":[{"name":"C1","symbol":"Capacitor","footprints":["CAP-0603"],"pin_map":[["1","2"]]}]}"#;
        let (lib, _) = library::parse_library(s).unwrap();
        assert!(lib.components[0].pin_maps.is_empty());
        assert_eq!(lib.components[0].component_type, "");
        assert_eq!(lib.components[0].pin_map_for("CAP-0603"), &[("1".to_string(), "2".to_string())]);
    }

    #[test]
    fn pad_of_resolves_per_footprint_then_default_then_same_number() {
        let mut c = comp("U1", Some("Integrated Circuit"), "DIP-8");
        c.pin_map = vec![("1".into(), "5".into()), ("2".into(), String::new())];
        // No own map for SOIC-8: the default map; "2" is empty there, which means the same number.
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "1", "SOIC-8"), Some("5"));
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "2", "SOIC-8"), Some("2"));
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "3", "SOIC-8"), Some("3"));
        // An own map for DIP-8: "1" is unmapped there, "2" has no entry (same number).
        c.set_pin_map_for("DIP-8", vec![("1".into(), String::new()), ("3".into(), "7".into())]);
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "1", "DIP-8"), None);
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "2", "DIP-8"), Some("2"));
        assert_eq!(library::pad_in(&c.pin_maps, &c.pin_map, "3", "DIP-8"), Some("7"));
        assert_eq!(
            library::pad_in(&c.pin_maps, &c.pin_map, "1", "SOIC-8"),
            Some("5"),
            "the other footprints keep the default"
        );
    }

    #[test]
    fn export_then_import_round_trips_and_refuses_bad_files() {
        let root = temp_root("zip");
        let mut libs = Libraries::open(root.clone(), true);
        let mut lib = libs.open_lib(DEFAULT_LIBRARY);
        for c in builtin_components().into_iter().take(3) {
            lib.upsert(c, None).unwrap();
        }
        let zipped = root.join("out").join("PCBCraft.zip");
        // four library files and the templates file (opening the folder gave the library its templates)
        assert_eq!(libs.export(DEFAULT_LIBRARY, &zipped).unwrap(), 5);

        let imported = libs.import(&zipped, Some("Copy")).unwrap();
        assert_eq!(imported, "Copy");
        assert_eq!(libs.open_lib("Copy").items.len(), 3, "the copy has the same components");
        assert!(libs.import(&zipped, Some("Copy")).is_err(), "a used name is refused");
        assert_eq!(libs.import(&zipped, None).unwrap_err().contains("already exists"), true);

        std::fs::write(root.join("junk.zip"), zip::write(&[("x.txt".to_string(), b"hi".to_vec())])).unwrap();
        assert!(libs.import(&root.join("junk.zip"), Some("Junk")).unwrap_err().contains("unexpected entry"));
        std::fs::write(root.join("bad.zip"), zip::write(&[("Bad/Components.json".to_string(), b"not json".to_vec())])).unwrap();
        assert!(libs.import(&root.join("bad.zip"), Some("Bad")).is_err());
        assert!(!root.join("Bad").exists(), "nothing written for a bad file");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The saved default library is picked when the folder has it; otherwise PCBCraft, else the first one.
    #[test]
    fn the_default_library_is_picked_or_falls_back() {
        let mut libs = Libraries {
            root: PathBuf::new(),
            persist: false,
            names: vec!["PCBCraft".into(), "Team".into()],
            active: String::new(),
            notice: None,
        };
        libs.pick("Team");
        assert_eq!(libs.active, "Team");
        libs.pick("Gone");
        assert_eq!(libs.active, "PCBCraft", "an unknown default falls back to PCBCraft");
        libs.names = vec!["Team".into(), "Crew".into()];
        libs.pick("");
        assert_eq!(libs.active, "Team", "without PCBCraft, the first library");
        libs.pick("Crew");
        assert_eq!(libs.active, "Crew");
    }

    #[test]
    fn not_persisted_set_lists_only_the_default() {
        let mut libs = Libraries::open(std::env::temp_dir().join("pcbcraft-libset-none"), false);
        assert_eq!(libs.names, vec![DEFAULT_LIBRARY.to_string()]);
        libs.create("Mem").unwrap();
        assert_eq!(libs.names.len(), 2);
        assert!(!std::env::temp_dir().join("pcbcraft-libset-none").exists(), "nothing written");
    }
}
