//! Converts a folder of user KiCad libraries (`Symbols/*.kicad_sym`, `Footprints/**/*.kicad_mod`,
//! `3D Models/`) into PCBCraft component libraries (`pcbcraft --kicad-to-library`). Each output is a library
//! folder in the new format (`Components.json`, `Symbols.json`, `Footprints.json`, `Library.json`, see
//! `library.rs`): by default one library named `MyLibs` holding everything, or one per symbol file.
//!
//! Uses the existing readers (`sym::read_lib_entries`, `fp::read`); this module only links the pieces:
//! each symbol becomes a `LibComponent` whose parameters are all its KiCad properties (a property with a
//! PCBCraft name, such as "P/N", takes that name), its part type comes from its fields, its symbol library or
//! its name, and the type's parameter template is applied (`part_types`). Its Footprint property is looked up
//! in the footprint files, the pin map pairs pin numbers with pad numbers, and the 3D models named by the
//! footprints are resolved by path. The 3D folder is never scanned or imported: only the files the footprints
//! name are looked up; when a direct lookup fails, a name list of the 3D folder (names only, nothing opened)
//! is built once as a fallback.

use crate::interop::kicad::{fp, sym};
use crate::library::{LibComponent, LibContents, Library, LIB_FILE};
use crate::mesh3d::model_paths::{self, ModelContext};
use crate::model::{FootprintDef, SymbolDef};
use crate::part_types::{self, PartType};
use crate::util::overbar::kicad_to_overbar;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The library folder name used when none is given.
pub const DEFAULT_LIBRARY_NAME: &str = "MyLibs";

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The `MyLibs` folder (with `Symbols/`, `Footprints/`, `3D Models/`).
    pub src: PathBuf,
    /// `NAME=path` variables for model paths. `KICAD_MY_LIBS` defaults to `src`.
    pub vars: BTreeMap<String, String>,
    /// Convert only the first N symbols (and the footprints they use).
    pub sample: Option<usize>,
    /// Name of the library folder (empty: `DEFAULT_LIBRARY_NAME`).
    pub library_name: String,
    /// One library per symbol file (named after the file) instead of one for all of them.
    pub one_per_file: bool,
}

/// Result of a conversion: the library, each component's source properties (for the check), the library
/// folder name of each component (parallel to `contents.components`) and the report.
pub struct Converted {
    pub contents: LibContents,
    pub src_props: Vec<(String, BTreeMap<String, String>)>,
    pub groups: Vec<String>,
    pub one_per_file: bool,
    pub report: Value,
}

/// A name usable as a folder name: characters a file system or a library name refuses become '-'.
pub fn folder_name(s: &str) -> String {
    let clean: String = s
        .trim()
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        DEFAULT_LIBRARY_NAME.to_string()
    } else {
        clean
    }
}

/// A footprint file found on disk.
struct FpFile {
    folder: String,
    stem: String,
    path: PathBuf,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    v.sort();
    for p in v {
        if p.is_dir() {
            walk(&p, ext, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(p);
        }
    }
}

/// "Diode_Zener:TVS:ESD" -> "Diode Zener / TVS / ESD".
pub fn readable_category(lib: &str) -> String {
    lib.split(':')
        .map(|p| p.replace('_', " ").trim().to_string())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// Lazy file-name index of the 3D folder (names only, nothing is opened).
struct ModelIndex {
    dir: PathBuf,
    names: Option<HashMap<String, PathBuf>>,
}

impl ModelIndex {
    fn find(&mut self, file_name: &str) -> Option<PathBuf> {
        let dir = self.dir.clone();
        let names = self.names.get_or_insert_with(|| {
            let mut m = HashMap::new();
            let mut stack = vec![dir];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.filter_map(|e| e.ok()) {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
                        m.entry(n.to_lowercase()).or_insert(p);
                    }
                }
            }
            m
        });
        let lower = file_name.to_lowercase();
        if let Some(p) = names.get(&lower) {
            return Some(p.clone());
        }
        let stem = lower.rsplit_once('.').map_or(lower.as_str(), |s| s.0);
        ["step", "stp", "wrl"].iter().find_map(|e| names.get(&format!("{stem}.{e}")).cloned())
    }
}

/// Converts the libraries.
pub fn convert(opts: &Options) -> Result<Converted, String> {
    let sym_dir = opts.src.join("Symbols");
    let fp_dir = opts.src.join("Footprints");
    if !sym_dir.is_dir() && !fp_dir.is_dir() {
        return Err(format!("{}: no Symbols/ or Footprints/ folder", opts.src.display()));
    }
    let mut warnings: Vec<String> = vec![];
    let mut ctx = ModelContext {
        project_dir: None,
        library_dir: Some(opts.src.clone()),
        vars: opts.vars.clone(),
        hidden: vec![],
        nonblocking: false,
    };
    ctx.vars.entry("KICAD_MY_LIBS".into()).or_insert_with(|| opts.src.display().to_string());
    let mut models = ModelIndex {
        dir: opts.src.join("3D Models"),
        names: None,
    };

    // Footprint files.
    let mut files = vec![];
    walk(&fp_dir, "kicad_mod", &mut files);
    let fpfiles: Vec<FpFile> = files
        .into_iter()
        .map(|path| {
            let folder = if path.parent() == Some(fp_dir.as_path()) {
                String::new()
            } else {
                path.parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .trim_end_matches(".pretty")
                    .to_string()
            };
            let stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("").to_string();
            FpFile { folder, stem, path }
        })
        .collect();
    let mut stem_count: HashMap<&str, usize> = HashMap::new();
    for f in &fpfiles {
        *stem_count.entry(f.stem.as_str()).or_default() += 1;
    }
    let lib_name_of = |i: usize| -> String {
        let f = &fpfiles[i];
        if stem_count[f.stem.as_str()] > 1 && !f.folder.is_empty() {
            format!("{}:{}", f.folder, f.stem)
        } else {
            f.stem.clone()
        }
    };
    // "Lib:Name" -> file: the library name is matched to the folder name loosely ("myConnector - USB"
    // ends with "Connector USB" once spaces and punctuation are dropped); else the file name alone.
    let find_fp = |reference: &str| -> Option<(usize, bool)> {
        let (lib, name) = reference.split_once(':').unwrap_or(("", reference));
        let ln = norm(lib);
        let mut best: Option<(usize, usize)> = None;
        for (i, f) in fpfiles.iter().enumerate() {
            let fnorm = norm(&f.folder);
            if f.stem == name && !fnorm.is_empty() && ln.ends_with(&fnorm) && best.is_none_or(|b| fnorm.len() > b.1) {
                best = Some((i, fnorm.len()));
            }
        }
        if let Some((i, _)) = best {
            return Some((i, true));
        }
        let hits: Vec<usize> = fpfiles.iter().enumerate().filter(|(_, f)| f.stem == name).map(|(i, _)| i).collect();
        hits.first().map(|&i| (i, hits.len() == 1))
    };

    // Symbols.
    let mut sfiles = vec![];
    walk(&sym_dir, "kicad_sym", &mut sfiles);
    let mut entries: Vec<(String, sym::SymEntry)> = vec![];
    let mut sym_files_n = 0;
    for p in &sfiles {
        let lib = p.file_stem().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let text = match std::fs::read_to_string(p) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        match sym::read_lib_entries(&text) {
            Ok(r) => {
                sym_files_n += 1;
                warnings.extend(r.warnings.into_iter().map(|w| format!("{lib}: {w}")));
                entries.extend(r.value.into_iter().map(|e| (lib.clone(), e)));
            }
            Err(e) => warnings.push(format!("{lib}: {e}")),
        }
    }
    if let Some(n) = opts.sample {
        entries.truncate(n);
    }

    // Footprint definitions, read on demand (cache by file index).
    let mut fp_defs: BTreeMap<usize, FootprintDef> = BTreeMap::new();
    let load_fp = |fp_defs: &mut BTreeMap<usize, FootprintDef>, i: usize, warnings: &mut Vec<String>| -> bool {
        if fp_defs.contains_key(&i) {
            return true;
        }
        let f = &fpfiles[i];
        let text = match std::fs::read_to_string(&f.path) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("{}: {e}", f.path.display()));
                return false;
            }
        };
        match fp::read(&text, &f.stem) {
            Ok(r) => {
                warnings.extend(r.warnings.into_iter().map(|w| format!("{}:{}: {w}", f.folder, f.stem)));
                fp_defs.insert(i, r.value);
                true
            }
            Err(e) => {
                warnings.push(format!("{}:{}: {e}", f.folder, f.stem));
                false
            }
        }
    };

    let base = folder_name(if opts.library_name.trim().is_empty() {
        DEFAULT_LIBRARY_NAME
    } else {
        &opts.library_name
    });
    let mut used_names: HashSet<String> = HashSet::new();
    let mut groups: Vec<String> = vec![];
    let mut components: Vec<LibComponent> = vec![];
    let mut types_n: BTreeMap<String, usize> = BTreeMap::new();
    let mut type_sources: BTreeMap<String, usize> = BTreeMap::new();
    let mut untyped: Vec<String> = vec![];
    let mut renamed = 0usize;
    let mut symbols: Vec<SymbolDef> = vec![];
    let mut props_of: Vec<(String, BTreeMap<String, String>)> = vec![];
    let mut used_fp: HashSet<usize> = HashSet::new();
    let (mut no_fp, mut fp_missing, mut power_skipped, mut multi_unit, mut pin_no_pad) = (vec![], vec![], vec![], vec![], vec![]);
    let mut fp_ambiguous = vec![];

    for (lib, e) in &entries {
        let label = format!("{lib}:{}", e.def.name);
        if e.def.power.is_some() {
            power_skipped.push(label);
            continue;
        }
        // Component, symbol and (when two libraries reuse a name) the clash is solved by prefixing the library.
        let name = if used_names.contains(&e.def.name) {
            label.clone()
        } else {
            e.def.name.clone()
        };
        used_names.insert(name.clone());
        let mut def = e.def.clone();
        def.name = name.clone();
        if def.parts > 1 {
            multi_unit.push(format!("{label} ({} units)", def.parts));
        }
        let reference = e.footprint().trim().to_string();
        let mut fps = vec![];
        let mut pin_map = vec![];
        if reference.is_empty() {
            no_fp.push(label.clone());
        } else {
            match find_fp(&reference) {
                Some((i, unique)) if load_fp(&mut fp_defs, i, &mut warnings) => {
                    if !unique {
                        fp_ambiguous.push(format!("{label}: {reference} -> {}", fpfiles[i].path.display()));
                    }
                    used_fp.insert(i);
                    fps.push(lib_name_of(i));
                    let pads: HashSet<&str> = fp_defs[&i].pads.iter().map(|p| p.number.as_str()).collect();
                    let mut seen = HashSet::new();
                    for p in &def.pins {
                        if !seen.insert(p.number.clone()) {
                            continue;
                        }
                        if pads.contains(p.number.as_str()) {
                            pin_map.push((p.number.clone(), p.number.clone()));
                        } else {
                            pin_no_pad.push(format!("{label}: pin {} has no pad in {reference}", p.number));
                        }
                    }
                }
                Some(_) => fp_missing.push(format!("{label}: {reference} (unreadable)")),
                None => fp_missing.push(format!("{label}: {reference}")),
            }
        }
        // Parameters: category and library first, then every KiCad property. A property with a PCBCraft name
        // takes it, unless that name is already used by another property or parameter.
        let cat_key = if e.properties.contains_key("Category") {
            "Library Category"
        } else {
            "Category"
        };
        let mut params: Vec<(String, String)> = vec![(cat_key.into(), readable_category(lib)), ("KiCad Library".into(), lib.clone())];
        let fields: Vec<(String, String)> = e.properties.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (k, v) in &fields {
            let canon = part_types::kicad_alias(k).filter(|c| !fields.iter().any(|(f, _)| f == c) && !params.iter().any(|(p, _)| p == c));
            renamed += usize::from(canon.is_some());
            params.push((canon.unwrap_or(k).to_string(), kicad_to_overbar(v)));
        }
        props_of.push((name.clone(), e.properties.clone()));
        let value = kicad_to_overbar(e.properties.get("Value").map_or("", String::as_str));
        let mut comp = LibComponent {
            links: Vec::new(),
            name: name.clone(),
            description: e.properties.get("Description").cloned().unwrap_or_default(),
            symbol: Some(name),
            footprints: fps,
            pin_map,
            value: value.clone(),
            params,
            net_tie: false,
            pin_swap: vec![],
            gate_swap: false,
            component_type: String::new(),
            pin_maps: vec![],
            alt_symbols: vec![],
            symbol_alt: 0,
            buy_links: vec![],
        };
        match part_types::guess_type(&fields, lib, &e.def.name) {
            Some((t, source)) => {
                if let Some(template) = part_types::builtin().into_iter().find(|b| b.name == t) {
                    part_types::apply_part_type(&mut comp, &template);
                    fill_value(&mut comp, &template, &value);
                }
                *types_n.entry(t.to_string()).or_default() += 1;
                *type_sources.entry(source.to_string()).or_default() += 1;
            }
            None => untyped.push(label.clone()),
        }
        groups.push(if opts.one_per_file { folder_name(lib) } else { base.clone() });
        components.push(comp);
        symbols.push(def);
    }

    // Footprints no symbol uses also go in (not with --sample).
    if opts.sample.is_none() {
        for i in 0..fpfiles.len() {
            load_fp(&mut fp_defs, i, &mut warnings);
        }
    }
    let mut footprints: Vec<FootprintDef> = vec![];
    let mut model_found: HashMap<String, Option<PathBuf>> = HashMap::new();
    let (mut model_refs, mut model_by_name, mut unused_fp) = (0usize, 0usize, 0usize);
    for (i, mut def) in std::mem::take(&mut fp_defs) {
        def.name = lib_name_of(i);
        if !used_fp.contains(&i) {
            unused_fp += 1;
        }
        for m in def.models.iter_mut() {
            model_refs += 1;
            let key = m.path.clone();
            let hit = model_found.entry(key.clone()).or_insert_with(|| {
                if let Ok(r) = model_paths::resolve(&key, &ctx) {
                    return Some(r.file);
                }
                let r = models.find(key.rsplit(['/', '\\']).next().unwrap_or(&key));
                if r.is_some() {
                    model_by_name += 1;
                }
                r
            });
            if let Some(p) = hit {
                m.path = p.display().to_string();
            }
        }
        footprints.push(def);
    }
    let mut missing_models: Vec<String> = model_found.iter().filter(|(_, v)| v.is_none()).map(|(k, _)| k.clone()).collect();
    missing_models.sort();
    let no_model: Vec<String> = footprints.iter().filter(|f| f.models.is_empty()).map(|f| f.name.clone()).collect();

    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for w in &warnings {
        let body = w.split_once(": ").map_or(w.as_str(), |s| s.1);
        *kinds.entry(body.split(':').next().unwrap_or("").trim().to_string()).or_default() += 1;
    }
    let contents = LibContents {
        components,
        symbols,
        footprints,
    };
    let linked = contents.components.iter().filter(|c| !c.footprints.is_empty()).count();
    let report = json!({
        "source": opts.src.display().to_string(),
        "library_name": base,
        "one_per_file": opts.one_per_file,
        "types": types_n,
        "type_sources": type_sources,
        "components_without_type": untyped,
        "fields_renamed": renamed,
        "symbol_files": sym_files_n,
        "footprint_files": fpfiles.len(),
        "components": contents.components.len(),
        "symbols": contents.symbols.len(),
        "footprints": contents.footprints.len(),
        "footprints_unused_by_symbols": unused_fp,
        "components_with_footprint": linked,
        "components_without_footprint": no_fp,
        "footprints_not_found": fp_missing,
        "footprint_ambiguous_matches": fp_ambiguous,
        "pins_without_pad": pin_no_pad,
        "multi_unit_symbols": multi_unit,
        "power_symbols_skipped": power_skipped,
        "models": {
            "references": model_refs,
            "distinct_referenced": model_found.len(),
            "found": model_found.len() - missing_models.len(),
            "found_by_file_name_fallback": model_by_name,
            "missing": missing_models,
            "footprints_without_model": no_model,
        },
        "warning_kinds": kinds,
        "warnings": warnings,
    });
    Ok(Converted {
        contents,
        src_props: props_of,
        groups,
        one_per_file: opts.one_per_file,
        report,
    })
}

/// The value of a part fills the first parameter of a resistor, capacitor or inductor (its Resistance,
/// Capacitance or Inductance) when that one is empty.
fn fill_value(comp: &mut LibComponent, template: &PartType, value: &str) {
    let is_value_part = matches!(template.name.as_str(), part_types::RESISTOR | part_types::CAPACITOR | part_types::INDUCTOR);
    let Some(first) = template.params.first() else { return };
    if !is_value_part || value.trim().is_empty() {
        return;
    }
    if let Some((_, v)) = comp.params.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&first.name)) {
        if v.trim().is_empty() {
            *v = value.to_string();
        }
    }
}

/// Writes one library folder per group (`out/<name>/`, the files of `library.rs`), reads each back and checks
/// that every KiCad property of every converted symbol is among its component's parameters, under its own name
/// or its PCBCraft name. The results go into `report["libraries"]` and `report["reload_check"]`.
pub fn write(out: &Path, c: &mut Converted) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut by_group: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, g) in c.groups.iter().enumerate() {
        by_group.entry(g.clone()).or_default().push(i);
    }
    let mut files = vec![];
    let mut libraries = vec![];
    let mut back_by_name: HashMap<String, LibComponent> = HashMap::new();
    let (mut n_symbols, mut n_footprints) = (0usize, 0usize);
    for (group, idx) in &by_group {
        let names: HashSet<&str> = idx.iter().map(|&i| c.contents.components[i].name.as_str()).collect();
        let fp_names: HashSet<&str> = idx
            .iter()
            .flat_map(|&i| c.contents.components[i].footprints.iter().map(String::as_str))
            .collect();
        let dir = out.join(group);
        let mut lib = Library {
            dir: dir.clone(),
            items: idx.iter().map(|&i| c.contents.components[i].clone()).collect(),
            symbols: c.contents.symbols.iter().filter(|s| names.contains(s.name.as_str())).cloned().collect(),
            footprints: c
                .contents
                .footprints
                .iter()
                .filter(|f| !c.one_per_file || fp_names.contains(f.name.as_str()))
                .cloned()
                .collect(),
            persist: true,
            last_error: None,
            mem_types: None,
        };
        lib.save()?;
        let back = Library::read_files(&dir)?;
        libraries.push(json!({"name": group, "folder": dir.display().to_string(), "components": back.components.len(), "symbols": back.symbols.len(), "footprints": back.footprints.len()}));
        n_symbols += back.symbols.len();
        n_footprints += back.footprints.len();
        for comp in back.components {
            back_by_name.insert(comp.name.clone(), comp);
        }
        files.push(dir.join(LIB_FILE));
    }
    let (mut checked, mut lost) = (0usize, vec![]);
    for (name, props) in &c.src_props {
        let Some(comp) = back_by_name.get(name.as_str()) else {
            lost.push(format!("{name}: component missing after reload"));
            continue;
        };
        for (k, v) in props {
            checked += 1;
            let alias = part_types::kicad_alias(k);
            if !comp.params.iter().any(|(pk, pv)| (pk == k || Some(pk.as_str()) == alias) && pv == v) {
                lost.push(format!("{name}: {k}"));
            }
        }
    }
    c.report["libraries"] = json!(libraries);
    c.report["reload_check"] = json!({
        "components_read_back": back_by_name.len(),
        "symbols_read_back": n_symbols,
        "footprints_read_back": n_footprints,
        "properties_checked": checked,
        "properties_lost": lost,
    });
    Ok(files)
}

/// The command-line job: convert, write `Components.json`, write the report when asked.
pub fn run(opts: &Options, out: &Path, report_path: Option<&Path>) -> Result<Value, String> {
    let mut c = convert(opts)?;
    write(out, &mut c)?;
    if let Some(p) = report_path {
        std::fs::write(p, serde_json::to_string_pretty(&c.report).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    Ok(c.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYM: &str = r##"(kicad_symbol_lib (version 20231120) (generator "t")
  (symbol "R" (property "Reference" "R" (at 0 0 0)) (property "Value" "10k" (at 0 0 0))
    (property "Footprint" "myResistor:R_0402" (at 0 0 0)) (property "Datasheet" "http://x" (at 0 0 0))
    (property "Description" "Resistor" (at 0 0 0)) (property "Tolerance" "1%" (at 0 0 0)) (property "MPN" "RC0402" (at 0 0 0))
    (symbol "R_0_1" (rectangle (start -1 -2) (end 1 2)))
    (symbol "R_1_1" (pin passive line (at 0 3 270) (length 1) (name "~" (effects (font (size 1 1)))) (number "1" (effects (font (size 1 1)))))
      (pin passive line (at 0 -3 90) (length 1) (name "~" (effects (font (size 1 1)))) (number "2" (effects (font (size 1 1)))))))
  (symbol "R2" (extends "R") (property "Value" "22k" (at 0 0 0)) (property "Footprint" "" (at 0 0 0)))
  (symbol "VCC" (power) (property "Reference" "#PWR" (at 0 0 0)) (property "Value" "VCC" (at 0 0 0))
    (symbol "VCC_1_1" (pin power_in line (at 0 0 90) (length 0) (name "VCC" (effects (font (size 1 1)))) (number "1" (effects (font (size 1 1)))))))
)"##;
    const MOD: &str = r#"(footprint "R_0402" (layer "F.Cu")
  (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Paste" "F.Mask"))
  (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Paste" "F.Mask"))
  (model "${KICAD_MY_LIBS}/3D Models/R_0402.stp" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))
  (model "${NOPE}/gone.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))"#;
    const MOD2: &str = r#"(footprint "Spare" (layer "F.Cu")
  (pad "1" smd rect (at 0 0) (size 0.5 0.5) (layers "F.Cu"))
  (model "elsewhere/Found.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))"#;

    #[test]
    #[cfg_attr(windows, ignore = "the fixture names a symbol library with ':', which Windows file names cannot hold")]
    fn converts_small_library_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("pcbc_k2l_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["Symbols", "Footprints/Resistor", "Footprints/Other", "3D Models/sub"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("Symbols/Diode_Zener:TVS.kicad_sym"), SYM).unwrap();
        std::fs::write(dir.join("Footprints/Resistor/R_0402.kicad_mod"), MOD).unwrap();
        std::fs::write(dir.join("Footprints/Other/Spare.kicad_mod"), MOD2).unwrap();
        std::fs::write(dir.join("3D Models/R_0402.stp"), "x").unwrap();
        std::fs::write(dir.join("3D Models/sub/Found.step"), "x").unwrap();
        let mut c = convert(&Options {
            src: dir.clone(),
            ..Default::default()
        })
        .unwrap();
        let r = &c.report;
        assert_eq!(r["components"], 2, "R and R2; the power symbol is skipped: {r}");
        assert_eq!(r["power_symbols_skipped"].as_array().unwrap().len(), 1);
        assert_eq!(r["footprints"], 2);
        assert_eq!(r["footprints_unused_by_symbols"], 1);
        assert_eq!(r["components_without_footprint"].as_array().unwrap().len(), 1);
        assert_eq!(r["models"]["distinct_referenced"], 3);
        assert_eq!(r["models"]["found"], 2);
        assert_eq!(r["models"]["found_by_file_name_fallback"], 1);
        assert_eq!(r["models"]["missing"].as_array().unwrap().len(), 1);
        let rc = &c.contents.components[0];
        assert_eq!(rc.footprints, ["R_0402"]);
        assert_eq!(rc.pin_map, [("1".to_string(), "1".to_string()), ("2".to_string(), "2".to_string())]);
        assert!(rc.params.contains(&("Tolerance".into(), "1%".into())));
        assert!(rc.params.contains(&("Category".into(), "Diode Zener / TVS".into())));
        let files = write(&dir.join("out"), &mut c).unwrap();
        assert_eq!(files, vec![dir.join("out/MyLibs/Components.json")]);
        assert_eq!(c.report["reload_check"]["properties_lost"].as_array().unwrap().len(), 0);
        assert_eq!(c.report["reload_check"]["components_read_back"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample_tree(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbc_k2l_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["Symbols", "Footprints/Resistor", "3D Models"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("Symbols/Diode_Zener:TVS.kicad_sym"), SYM).unwrap();
        std::fs::write(dir.join("Footprints/Resistor/R_0402.kicad_mod"), MOD).unwrap();
        dir
    }

    /// The converter writes the new folder format (four files) and reads it back with the same contents.
    #[test]
    #[cfg_attr(windows, ignore = "the fixture names a symbol library with ':', which Windows file names cannot hold")]
    fn writes_the_new_library_format_and_reads_it_back() {
        let src = sample_tree("format");
        let mut c = convert(&Options {
            src: src.clone(),
            ..Default::default()
        })
        .unwrap();
        let out = src.join("out");
        let files = write(&out, &mut c).unwrap();
        assert_eq!(files.len(), 1);
        for f in ["Components.json", "Symbols.json", "Footprints.json", "Library.json"] {
            assert!(out.join("MyLibs").join(f).exists(), "{f}");
        }
        let back = Library::read_files(&out.join("MyLibs")).unwrap();
        assert_eq!(back.components.len(), 2);
        assert_eq!(back.symbols.len(), 2);
        let r = back.components.iter().find(|x| x.name == "R").unwrap();
        // the "Diode_Zener:TVS" symbol library makes it a Zener/TVS; its P/N is the manufacturer part number
        assert_eq!(r.component_type, "Zener/TVS");
        assert!(r.params.contains(&("Manufacturer Part Number".into(), "RC0402".into())));
        assert!(!r.params.iter().any(|(k, _)| k == "P/N"));
        assert!(r.params.iter().any(|(k, _)| k == "Breakdown Voltage"), "the type's parameters are added");
        assert!(c.report["fields_renamed"].as_u64().unwrap() >= 1);
        assert_eq!(c.report["type_sources"]["library"], 2);
        assert_eq!(c.report["reload_check"]["properties_lost"].as_array().unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&src);
    }

    /// One library per symbol file, each in its own folder; the file name is cleaned for a folder name.
    #[test]
    #[cfg_attr(windows, ignore = "the fixture names a symbol library with ':', which Windows file names cannot hold")]
    fn one_per_file_writes_a_folder_per_symbol_library() {
        let src = sample_tree("perfile");
        let mut c = convert(&Options {
            src: src.clone(),
            library_name: "Ignored".into(),
            one_per_file: true,
            ..Default::default()
        })
        .unwrap();
        let out = src.join("out");
        write(&out, &mut c).unwrap();
        assert!(out.join("Diode_Zener-TVS/Components.json").exists(), "folder names avoid ':'");
        assert!(!out.join("Ignored").exists());
        let _ = std::fs::remove_dir_all(&src);
    }

    #[test]
    fn folder_names_are_cleaned() {
        assert_eq!(folder_name("My:Libs/2"), "My-Libs-2");
        assert_eq!(folder_name("  "), DEFAULT_LIBRARY_NAME);
        assert_eq!(folder_name("..x.."), "x");
    }
}
