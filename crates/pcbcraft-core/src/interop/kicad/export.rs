//! PCBCraft project → KiCad project folder: `<name>.kicad_pro` (board rules, net
//! classes, sheet list, text variables), one `.kicad_sch` per sheet (children linked as the sheet
//! symbols), the board `<name>.kicad_pcb`, the project libraries `<name>.kicad_sym` / `<name>.pretty`
//! and `sym-lib-table` / `fp-lib-table` pointing to them with `${KIPRJMOD}`.
//! Text formats follow the public KiCad file-format documentation; no KiCad code is used.

use crate::interop::kicad::{write_lib, write_pcb, write_sch};
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::rules::{Rule, RuleKind, RuleSet, Scope};
use crate::model::{DocKind, Document, FootprintDef, Net, NetClass, Pcb, Project, Sheet, SymbolDef};
use crate::project::sync::{effective_rules, effective_stackup};
use crate::units::Nm;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Name the general component library is exported under (`PCBCraft.kicad_sym`, `PCBCraft.pretty`).
pub const LIBRARY_NAME: &str = "PCBCraft";

/// Writes `project` as a KiCad project folder `dir` (created when missing). Returns the files written
/// and the warnings for what has no KiCad equivalent or was skipped.
pub fn export_project(project: &Project, dir: &Path) -> Result<Imported<Vec<PathBuf>>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let mut out = Imported::new(vec![]);
    let stem = file_stem_of(&project.name);
    let sheets: Vec<(&Document, &Sheet)> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some((d, &**s)),
            _ => None,
        })
        .collect();
    let boards: Vec<(&Document, &Pcb)> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Pcb(p) => Some((d, &**p)),
            _ => None,
        })
        .collect();

    // Schematics: the root is the sheet no other sheet refers to; every sheet is one file.
    let referenced: HashSet<&str> = sheets.iter().flat_map(|(_, s)| s.sheet_symbols.iter().map(|ss| ss.child.as_str())).collect();
    let root = sheets
        .iter()
        .position(|(d, _)| !referenced.contains(d.name.as_str()))
        .or((!sheets.is_empty()).then_some(0));
    let mut used = HashSet::new();
    let mut sheet_files: Vec<(String, String)> = vec![];
    for (i, (d, _)) in sheets.iter().enumerate() {
        let base = if Some(i) == root { stem.clone() } else { file_stem_of(&d.name) };
        sheet_files.push((d.name.clone(), unique_name(&base, "kicad_sch", &mut used)));
    }
    for (i, (d, s)) in sheets.iter().enumerate() {
        let mut children = vec![];
        for ss in &s.sheet_symbols {
            match sheet_files.iter().find(|(n, _)| *n == ss.child) {
                Some((_, file)) => children.push(file.clone()),
                None => out.warnings.push(format!(
                    "Sheet symbol {} on {} refers to {}, which is not in the project; not linked",
                    ss.designator, d.name, ss.child
                )),
            }
        }
        let title = if s.title.is_empty() { file_stem_of(&d.name) } else { s.title.clone() };
        write_file(&dir.join(&sheet_files[i].1), &write_sch::write(s, &title, &children), &mut out.value)?;
    }

    // The board: KiCad keeps one board per project file. Its stack-up and rules come from the linked
    // documents (`effective_*`), which are merged into the file here.
    let first_board = boards.first().copied();
    for (d, _) in boards.iter().skip(1) {
        out.warnings.push(format!("Board {} is not exported: a KiCad project holds one board", d.name));
    }
    if let Some((_, p)) = first_board {
        let mut board = p.clone();
        board.stackup = effective_stackup(project, p).clone();
        board.rules = effective_rules(project, p).clone();
        write_file(&dir.join(format!("{stem}.kicad_pcb")), &write_pcb::write(&board), &mut out.value)?;
    }
    for d in &project.docs {
        match &d.kind {
            DocKind::Stackup(_) => match boards.iter().find(|(_, p)| p.stackup_doc == Some(d.id)) {
                Some((bd, _)) => out.warnings.push(format!(
                    "Stack-up {} is merged into board {} (KiCad keeps the stack-up in the board file)",
                    d.name, bd.name
                )),
                None => out.warnings.push(format!("Stack-up {} is not used by a board; not exported", d.name)),
            },
            DocKind::Rules(_) => match first_board {
                Some((bd, p)) if p.rules_doc == Some(d.id) => out
                    .warnings
                    .push(format!("Design rules {} are merged into the project settings of board {}", d.name, bd.name)),
                _ => out
                    .warnings
                    .push(format!("Design rules {} are not used by the exported board; not exported", d.name)),
            },
            DocKind::Bom => out
                .warnings
                .push(format!("{} (bill of materials) has no KiCad equivalent; not exported", d.name)),
            DocKind::Script(_) => out.warnings.push(format!("{} (script) has no KiCad equivalent; not exported", d.name)),
            DocKind::Variants => out.warnings.push(format!("{} (variants) has no KiCad equivalent; not exported", d.name)),
            DocKind::OutJob(_) => out
                .warnings
                .push(format!("{} (output job) is skipped; KiCad has no PCBCraft output jobs", d.name)),
            DocKind::Drawing(_) => out
                .warnings
                .push(format!("{} (drawing) is skipped; drawings are not exported to KiCad", d.name)),
            DocKind::Assembly(_) => out.warnings.push(format!("{} (assembly) is skipped; KiCad has no assembly document", d.name)),
            DocKind::SheetTemplate(_) => out
                .warnings
                .push(format!("{} (sheet template) is skipped; the sheets carry their own title block", d.name)),
            DocKind::Sheet(_) | DocKind::Pcb(_) | DocKind::Library(_) | DocKind::LibDoc(_) => {}
        }
    }
    if !project.variant_defs.is_empty() {
        out.warnings.push("Variants are not exported: the files carry the base design".into());
    }

    // Libraries: the symbols of the sheets and the footprints of the board, plus the project library.
    let mut symbols: Vec<SymbolDef> = vec![];
    let mut footprints: Vec<FootprintDef> = vec![];
    for (_, s) in &sheets {
        for def in s.symbols.values() {
            push_unique(&mut symbols, def, |d| d.name.as_str());
        }
    }
    for (_, p) in &boards {
        for def in p.fp_defs.values() {
            push_unique(&mut footprints, def, |d| d.name.as_str());
        }
    }
    for d in &project.docs {
        if let DocKind::Library(lib) = &d.kind {
            for def in &lib.symbols {
                push_unique(&mut symbols, def, |x| x.name.as_str());
            }
            for def in &lib.footprints {
                push_unique(&mut footprints, def, |x| x.name.as_str());
            }
        }
    }
    write_library(&stem, &symbols, &footprints, dir, &mut out.value)?;

    // Project settings: the board's rules and net classes (or the project's rules when there is no board).
    let rules = match first_board {
        Some((_, p)) => effective_rules(project, p).clone(),
        None => project
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Rules(r) => Some((**r).clone()),
                _ => None,
            })
            .unwrap_or_default(),
    };
    let (classes, nets) = match first_board {
        Some((_, p)) => (p.net_classes.clone(), p.nets.clone()),
        None => (vec![NetClass::default_class()], vec![]),
    };
    let sheet_list: Vec<(u64, String)> = sheets.iter().map(|(d, _)| (d.id, file_stem_of(&d.name))).collect();
    let mut text_vars: BTreeMap<String, String> = BTreeMap::new();
    for (_, s) in &sheets {
        for (k, v) in &s.params {
            text_vars.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let pro = project_settings(&format!("{stem}.kicad_pro"), &rules, &classes, &nets, &sheet_list, &text_vars);
    let pro_text = serde_json::to_string_pretty(&pro).map_err(|e| e.to_string())?;
    write_file(&dir.join(format!("{stem}.kicad_pro")), &format!("{pro_text}\n"), &mut out.value)?;

    // Library tables, so KiCad finds the project libraries in this folder.
    write_file(
        &dir.join("sym-lib-table"),
        &lib_table("sym_lib_table", &stem, &format!("${{KIPRJMOD}}/{stem}.kicad_sym")),
        &mut out.value,
    )?;
    write_file(
        &dir.join("fp-lib-table"),
        &lib_table("fp_lib_table", &stem, &format!("${{KIPRJMOD}}/{stem}.pretty")),
        &mut out.value,
    )?;

    Ok(out)
}

/// Writes a library: `<name>.kicad_sym` with the symbols and `<name>.pretty/` with one `.kicad_mod` per
/// footprint. Returns the files written. Used for projects and for the general library (menu).
pub fn export_library(name: &str, symbols: &[SymbolDef], footprints: &[FootprintDef], dir: &Path) -> Result<Imported<Vec<PathBuf>>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let mut files = vec![];
    write_library(&file_stem_of(name), symbols, footprints, dir, &mut files)?;
    Ok(Imported::new(files))
}

/// `<name>.kicad_sym` and `<name>.pretty/*.kicad_mod` in `dir`.
fn write_library(name: &str, symbols: &[SymbolDef], footprints: &[FootprintDef], dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    write_file(&dir.join(format!("{name}.kicad_sym")), &write_lib::write_sym_lib(symbols), files)?;
    let pretty = dir.join(format!("{name}.pretty"));
    std::fs::create_dir_all(&pretty).map_err(|e| format!("could not create {}: {e}", pretty.display()))?;
    let mut used = HashSet::new();
    for fp in footprints {
        let file = unique_name(&sanitize(&fp.name), "kicad_mod", &mut used);
        write_file(&pretty.join(file), &write_lib::write_fp(fp), files)?;
    }
    Ok(())
}

fn write_file(path: &Path, text: &str, files: &mut Vec<PathBuf>) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    files.push(path.to_path_buf());
    Ok(())
}

/// Adds `def` unless a definition with the same name is already in `list` (the first one wins).
fn push_unique<T: Clone>(list: &mut Vec<T>, def: &T, name_of: impl Fn(&T) -> &str) {
    let name = name_of(def).to_string();
    if !list.iter().any(|d| name_of(d) == name) {
        list.push(def.clone());
    }
}

/// The `sym-lib-table` / `fp-lib-table` text: one KiCad library named like the project.
fn lib_table(head: &str, name: &str, uri: &str) -> String {
    let entry = Sx::list(
        "lib",
        vec![
            Sx::list("name", vec![Sx::str(name)]),
            Sx::list("type", vec![Sx::str("KiCad")]),
            Sx::list("uri", vec![Sx::str(uri)]),
            Sx::list("options", vec![Sx::str("")]),
            Sx::list("descr", vec![Sx::str("")]),
        ],
    );
    sexpr::write(&Sx::list(head, vec![Sx::list("version", vec![Sx::atom("7")]), entry]))
}

/// The `.kicad_pro` document (JSON).
fn project_settings(file: &str, rules: &RuleSet, classes: &[NetClass], nets: &[Net], sheets: &[(u64, String)], vars: &BTreeMap<String, String>) -> Value {
    let class_list: Vec<Value> = classes
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "clearance": c.clearance.mm64(),
                "track_width": c.track_width.mm64(),
                "via_diameter": c.via_dia.mm64(),
                "via_drill": c.via_hole.mm64(),
                "wire_width": 6,
                "bus_width": 12,
                "line_style": 0,
                "pcb_color": "rgba(0, 0, 0, 0.000)",
                "schematic_color": "rgba(0, 0, 0, 0.000)",
            })
        })
        .collect();
    let mut widths: Vec<f64> = classes.iter().map(|c| c.track_width.mm64()).collect();
    widths.sort_by(f64::total_cmp);
    widths.dedup();
    let vias: Vec<Value> = classes
        .iter()
        .map(|c| json!({"diameter": c.via_dia.mm64(), "drill": c.via_hole.mm64()}))
        .collect();
    // Nets of a class other than Default are assigned by their exact name (a pattern without wildcards).
    let patterns: Vec<Value> = nets
        .iter()
        .filter(|n| n.class != NetClass::DEFAULT && !n.name.is_empty())
        .map(|n| json!({"netclass": n.class, "pattern": glob_escape(&n.name)}))
        .collect();
    let sheet_rows: Vec<Value> = sheets.iter().map(|(id, name)| json!([uuid_of(*id), name])).collect();
    json!({
        "meta": {"filename": file, "version": 1},
        "board": {
            "design_settings": {
                "rules": rules_json(rules),
                "track_widths": widths,
                "via_dimensions": vias,
                "diff_pair_dimensions": [],
            },
            "layer_pairs": [],
        },
        "net_settings": {
            "classes": class_list,
            "meta": {"version": 4},
            "net_colors": null,
            "netclass_assignments": null,
            "netclass_patterns": patterns,
        },
        "schematic": {"meta": {"version": 1}, "page_layout_descr_file": ""},
        "sheets": sheet_rows,
        "text_variables": vars,
        "libraries": {"pinned_footprint_libs": [], "pinned_symbol_libs": []},
    })
}

/// The board's design rules that KiCad's design settings hold: the first enabled rule of each kind that
/// applies to the whole board, highest priority first. Kinds without a rule are left to KiCad's defaults.
fn rules_json(rs: &RuleSet) -> Value {
    let mut rules: Vec<&Rule> = rs.rules.iter().filter(|r| r.enabled && matches!(r.scope, Scope::All)).collect();
    rules.sort_by_key(|r| r.priority);
    let pick = |f: &dyn Fn(&RuleKind) -> Option<Nm>| rules.iter().find_map(|r| f(&r.kind)).map(|n| n.mm64());
    let mut m = serde_json::Map::new();
    let mut put = |key: &str, v: Option<f64>| {
        if let Some(v) = v {
            m.insert(key.to_string(), json!(v));
        }
    };
    put(
        "min_clearance",
        pick(&|k: &RuleKind| if let RuleKind::Clearance { min } = k { Some(*min) } else { None }),
    );
    put(
        "min_track_width",
        pick(&|k: &RuleKind| if let RuleKind::Width { min, .. } = k { Some(*min) } else { None }),
    );
    put(
        "min_via_diameter",
        pick(&|k: &RuleKind| if let RuleKind::ViaSize { min_dia, .. } = k { Some(*min_dia) } else { None }),
    );
    put(
        "min_through_hole_diameter",
        pick(&|k: &RuleKind| match k {
            RuleKind::ViaSize { min_hole, .. } => Some(*min_hole),
            RuleKind::HoleSize { min, .. } => Some(*min),
            _ => None,
        }),
    );
    put(
        "min_annular_width",
        pick(&|k: &RuleKind| if let RuleKind::AnnularRing { min } = k { Some(*min) } else { None }),
    );
    put(
        "min_hole_to_hole",
        pick(&|k: &RuleKind| if let RuleKind::HoleToHole { min } = k { Some(*min) } else { None }),
    );
    put(
        "min_copper_edge_clearance",
        pick(&|k: &RuleKind| if let RuleKind::BoardOutlineClearance { min } = k { Some(*min) } else { None }),
    );
    Value::Object(m)
}

/// Escapes the glob characters of a net name, so a pattern matches that name only.
fn glob_escape(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '*' | '?' | '[' | ']') {
            s.push('[');
            s.push(c);
            s.push(']');
        } else {
            s.push(c);
        }
    }
    s
}

/// A stable sheet id for the project file, from the document id.
fn uuid_of(id: u64) -> String {
    format!("00000000-0000-4000-8000-{id:012x}")
}

/// The file stem of a document or project name ("DemoBoard.PrjPcb" → "DemoBoard"), made file-safe.
fn file_stem_of(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    sanitize(if stem.is_empty() { name } else { &stem })
}

/// Replaces the characters a file name may not hold (path separators, Windows-reserved ones).
fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() {
        "untitled".into()
    } else {
        s
    }
}

/// `base.ext`, or `base_2.ext`, `base_3.ext`... when that name is taken. Names are compared without case
/// (macOS and Windows folders ignore it); `used` keeps the names taken so far.
fn unique_name(base: &str, ext: &str, used: &mut HashSet<String>) -> String {
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{base}.{ext}") } else { format!("{base}_{n}.{ext}") };
        if used.insert(name.to_lowercase()) {
            return name;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-kicadexport-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn demo_project() -> Project {
        demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.name == "DemoBoard.PrjPcb")
            .expect("demo project")
    }

    fn rel_names(dir: &Path, files: &[PathBuf]) -> Vec<String> {
        let mut v: Vec<String> = files
            .iter()
            .map(|p| p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn demo_project_exports_the_expected_file_set() {
        let project = demo_project();
        let dir = temp_dir("set");
        let out = export_project(&project, &dir).expect("export");
        let names = rel_names(&dir, &out.value);
        for want in [
            "DemoBoard.kicad_pro",
            "DemoBoard.kicad_sch",
            "DemoBoard.kicad_pcb",
            "DemoBoard.kicad_sym",
            "sym-lib-table",
            "fp-lib-table",
        ] {
            assert!(names.iter().any(|n| n == want), "missing {want} in {names:?}");
        }
        assert!(dir.join("DemoBoard.pretty").is_dir());
        // One .kicad_mod per footprint definition of the board.
        let board_fps = project
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(p) => Some(p.fp_defs.len()),
                _ => None,
            })
            .unwrap_or(0);
        let mods = names.iter().filter(|n| n.starts_with("DemoBoard.pretty/") && n.ends_with(".kicad_mod")).count();
        assert_eq!(mods, board_fps);
        // Documents with no KiCad equivalent are named in the warnings.
        assert!(out.warnings.iter().any(|w| w.contains("BOM.BomDoc")), "{:?}", out.warnings);
        assert!(out.warnings.iter().any(|w| w.contains("Script1.pas")), "{:?}", out.warnings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_file_is_json_with_the_board_settings() {
        let project = demo_project();
        let dir = temp_dir("json");
        export_project(&project, &dir).expect("export");
        let text = std::fs::read_to_string(dir.join("DemoBoard.kicad_pro")).expect("read .kicad_pro");
        let v: Value = serde_json::from_str(&text).expect("valid JSON");
        assert_eq!(v["meta"]["filename"], "DemoBoard.kicad_pro");
        assert!(v["board"]["design_settings"]["rules"].is_object());
        let classes = v["net_settings"]["classes"].as_array().expect("classes");
        assert!(classes.iter().any(|c| c["name"] == NetClass::DEFAULT));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn library_tables_point_to_the_project_files() {
        let project = demo_project();
        let dir = temp_dir("tables");
        export_project(&project, &dir).expect("export");
        let sym = std::fs::read_to_string(dir.join("sym-lib-table")).unwrap();
        let fp = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
        assert!(sym.contains("sym_lib_table") && sym.contains("\"${KIPRJMOD}/DemoBoard.kicad_sym\""), "{sym}");
        assert!(fp.contains("fp_lib_table") && fp.contains("\"${KIPRJMOD}/DemoBoard.pretty\""), "{fp}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sheets_get_one_file_each_and_the_root_takes_the_project_name() {
        let mut project = demo_project();
        let child = Sheet {
            title: "Child".into(),
            ..Sheet::default()
        };
        let mut top = Sheet {
            title: "Top".into(),
            ..Sheet::default()
        };
        top.sheet_symbols.push(crate::model::SheetSymbol {
            locked: false,
            pos: [0.0, 0.0],
            size: [10.0, 10.0],
            designator: "U1".into(),
            child: "Child.SchDoc".into(),
            entries: vec![],
            colours: Default::default(),
            link: Default::default(),
        });
        project.docs = vec![
            Document {
                id: 1,
                name: "Top.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(top)),
            },
            Document {
                id: 2,
                name: "Child.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(child)),
            },
        ];
        let dir = temp_dir("hier");
        let out = export_project(&project, &dir).expect("export");
        let names = rel_names(&dir, &out.value);
        assert!(names.iter().any(|n| n == "DemoBoard.kicad_sch"), "{names:?}");
        assert!(names.iter().any(|n| n == "Child.kicad_sch"), "{names:?}");
        assert!(!out.warnings.iter().any(|w| w.contains("not in the project")), "{:?}", out.warnings);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_are_file_safe_and_unique_without_case() {
        assert_eq!(sanitize("a/b:c*"), "a_b_c_");
        assert_eq!(sanitize("   "), "untitled");
        let mut used = HashSet::new();
        assert_eq!(unique_name("Power", "kicad_sch", &mut used), "Power.kicad_sch");
        assert_eq!(unique_name("power", "kicad_sch", &mut used), "power_2.kicad_sch");
        assert_eq!(glob_escape("NET*1"), "NET[*]1");
        assert_eq!(file_stem_of("DemoBoard.PrjPcb"), "DemoBoard");
    }

    /// Needs the KiCad import: export, import again, compare the part and net counts.
    /// Run with `cargo test -- --ignored roundtrip`.
    #[test]
    #[ignore]
    fn roundtrip_export_then_import_keeps_parts_and_nets() {
        let project = demo_project();
        let dir = temp_dir("roundtrip");
        export_project(&project, &dir).expect("export");
        let mut next_id = 1_000_000;
        let back = crate::interop::kicad::project::import(&dir.join("DemoBoard.kicad_pro"), &mut next_id)
            .expect("import")
            .value;
        let parts = |p: &Project| -> usize {
            p.docs
                .iter()
                .map(|d| match &d.kind {
                    // A "Sheet Port" part becomes a KiCad global label and comes back as a port object.
                    DocKind::Sheet(s) => s.parts.len() + s.ports.len(),
                    _ => 0,
                })
                .sum()
        };
        let nets = |p: &Project| -> usize {
            p.docs
                .iter()
                .map(|d| match &d.kind {
                    DocKind::Pcb(b) => b.nets.len(),
                    _ => 0,
                })
                .sum()
        };
        assert_eq!(parts(&back), parts(&project));
        assert_eq!(nets(&back), nets(&project));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
