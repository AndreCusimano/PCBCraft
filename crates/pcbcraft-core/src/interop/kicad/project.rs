//! KiCad projects (`.kicad_pro` + `.kicad_sch` tree + `.kicad_pcb`) ↔ PCBCraft projects.
//!
//! Import order: the schematic tree is walked from `<name>.kicad_sch` (child sheets resolved relative to
//! the parent's folder, one document per file even when several sheet symbols use it), the board is read
//! from `<name>.kicad_pcb`, and the project file adds net classes, class assignments, design rules, ERC
//! severities; a `<name>.kicad_dru` adds custom rules. `assemble` builds the project from the pieces, so
//! it can be tested with hand-built sheets and boards.
//!
//! Clean-room: the `.kicad_pro` keys are taken from the public KiCad file-format notes; `.kicad_dru` is
//! read as the public s-expression rule syntax (`rule`, `condition`, `constraint`).
#![allow(unused_variables)]

use crate::interop::kicad::sch::SubSheet;
use crate::interop::kicad::{pcb, sch, uuid_hash};
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::{DocKind, Document, Layer, NetClass, Pcb, Project, Rule, RuleKind, RuleSet, Scope, Sheet};
use crate::netlist::erc::{ErcLevel, ErcSettings};
use crate::units::Nm;
use serde_json::Value;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::Path;

/// One schematic file of the project, as a document (`key` = path relative to the project folder, with `/`).
#[derive(Clone, Debug)]
pub struct SheetDoc {
    pub key: String,
    pub sheet: Sheet,
    /// (file text as written in the sheet symbol, resolved key of that child file).
    pub children: Vec<(String, String)>,
}

/// Everything `assemble` needs. `board_paths` holds (designator, KiCad symbol uuid) of each board footprint
/// (the last element of its `(path ...)`).
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub name: String,
    pub sheets: Vec<SheetDoc>,
    pub board: Option<Pcb>,
    pub board_paths: Vec<(String, String)>,
    pub pro: Option<Value>,
    pub dru: Option<String>,
    pub warnings: Vec<String>,
}

/// Imports the KiCad project at `pro` (the `.kicad_pro` file or its folder) as a PCBCraft project with
/// its schematic sheets, its board and project documents; schematic symbols are linked to footprints.
/// `next_id` gives document ids and is advanced.
/// The `.kicad_pro` file `pro` names: the file itself, or the first `.kicad_pro` of the folder.
pub fn pro_file(pro: &Path) -> Result<std::path::PathBuf, String> {
    if pro.is_dir() {
        let mut found: Vec<_> = std::fs::read_dir(pro)
            .map_err(|e| format!("{}: {e}", pro.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|x| x == "kicad_pro").unwrap_or(false))
            .collect();
        found.sort();
        found.into_iter().next().ok_or_else(|| format!("No .kicad_pro file in {}", pro.display()))
    } else {
        Ok(pro.to_path_buf())
    }
}

pub fn import(pro: &Path, next_id: &mut u64) -> Result<Imported<Project>, String> {
    let pro_file = pro_file(pro)?;
    let dir = pro_file.parent().map(Path::to_path_buf).unwrap_or_else(|| Path::new(".").to_path_buf());
    let name = pro_file.file_stem().and_then(|s| s.to_str()).ok_or("Bad project file name")?.to_string();
    let text = std::fs::read_to_string(&pro_file).map_err(|e| format!("{}: {e}", pro_file.display()))?;
    let json: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", pro_file.display()))?;
    let mut warnings = vec![];

    let mut load = |key: &str| -> Result<Imported<(Sheet, Vec<SubSheet>)>, String> {
        let text = std::fs::read_to_string(dir.join(key)).map_err(|e| format!("{e}"))?;
        sch::read(&text, key)
    };
    let sheets = walk_sheets(&format!("{name}.kicad_sch"), &mut load, &mut warnings);

    let board_key = format!("{name}.kicad_pcb");
    let (board, board_paths) = match std::fs::read_to_string(dir.join(&board_key)) {
        Ok(text) => {
            let read = pcb::read(&text);
            match read {
                Ok(r) => {
                    warnings.extend(r.warnings);
                    (Some(r.value), board_paths(&text))
                }
                Err(e) => {
                    warnings.push(format!("Board {board_key}: {e}"));
                    (None, vec![])
                }
            }
        }
        Err(_) => {
            warnings.push(format!("No board file {board_key}; the project has no PCB"));
            (None, vec![])
        }
    };
    let dru = std::fs::read_to_string(dir.join(format!("{name}.kicad_dru"))).ok();

    let root_text = std::fs::read_to_string(dir.join(format!("{name}.kicad_sch"))).ok();
    let inputs = Inputs {
        name: name.clone(),
        sheets,
        board,
        board_paths,
        pro: Some(json.clone()),
        dru,
        warnings,
    };
    let mut imp = assemble(inputs, next_id);
    let vars = project_params(&mut imp.value, &json, root_text.as_deref());
    map_project_texts(&mut imp.value, &vars, &mut imp.warnings);
    Ok(imp)
}

/// Project parameters from the KiCad project: its `text_variables` and the root sheet's title block (title, company,
/// revision, date as `SheetDate`, comments as `Comment1`..`Comment9`). Returns the names of the parameters made.
fn project_params(project: &mut Project, pro: &Value, root_text: Option<&str>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let params = &mut project.options.parameters;
    if let Some(obj) = pro.get("text_variables").and_then(Value::as_object) {
        for (k, v) in obj {
            let value = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            if params.set(k, &value).is_ok() {
                names.insert(k.clone());
            }
        }
    }
    let tb = root_text.and_then(|t| sexpr::parse(t).ok());
    if let Some(tb) = tb.as_ref().and_then(|r| r.child("title_block")) {
        let field = |k: &str| tb.value(k).unwrap_or("").to_string();
        for (standard, key) in [("Title", "title"), ("CompanyName", "company"), ("Revision", "rev")] {
            let v = field(key);
            if !v.is_empty() {
                let _ = params.set_standard(standard, &v);
            }
        }
        let date = field("date");
        if !date.is_empty() && params.set("SheetDate", &date).is_ok() {
            names.insert("SheetDate".into());
        }
        for c in tb.children("comment") {
            if let (Some(n), Some(t)) = (c.arg(0), c.arg(1)) {
                let name = format!("Comment{n}");
                if !t.is_empty() && params.set(&name, t).is_ok() {
                    names.insert(name);
                }
            }
        }
    }
    names
}

/// The PCBCraft parameter a KiCad text variable stands for, when it has one: the title block fields, the sheet
/// number, the sheet name and the project's own text variables (`project_vars`). Other variables have none.
fn param_for_variable(name: &str, project_vars: &BTreeSet<String>) -> Option<String> {
    let fixed = match name {
        "TITLE" => "Title",
        "REVISION" => "Revision",
        "COMPANY" => "CompanyName",
        "DATE" => "SheetDate",
        "SHEETNAME" => "DocumentName",
        "PROJECTNAME" => "ProjectName",
        "#" => "SheetNumber",
        "##" => "SheetTotal",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.to_string());
    }
    if let Some(n) = name.strip_prefix("COMMENT") {
        if matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") {
            return Some(format!("Comment{n}"));
        }
    }
    project_vars.contains(name).then(|| name.to_string())
}

/// `text` with each `${NAME}` replaced by `=Param` where a PCBCraft parameter stands for it. The others stay as
/// written and are added to `unknown`.
pub fn map_text_vars(text: &str, project_vars: &BTreeSet<String>, unknown: &mut BTreeSet<String>) -> String {
    if !text.contains("${") {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let Some(j) = after.find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let name = &after[..j];
        match param_for_variable(name, project_vars) {
            Some(p) => out.push_str(&format!("={p}")),
            None => {
                unknown.insert(name.to_string());
                out.push_str(&format!("${{{name}}}"));
            }
        }
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    out
}

/// Maps the variables of the schematic texts, the board texts, dimension texts and footprint texts.
fn map_project_texts(project: &mut Project, vars: &BTreeSet<String>, warnings: &mut Vec<String>) {
    let mut unknown = BTreeSet::new();
    for doc in project.docs.iter_mut() {
        match &mut doc.kind {
            DocKind::Sheet(s) => {
                for t in s.texts.iter_mut() {
                    t.text = map_text_vars(&t.text, vars, &mut unknown);
                }
            }
            DocKind::Pcb(p) => {
                for t in p.texts.iter_mut() {
                    t.text = map_text_vars(&t.text, vars, &mut unknown);
                }
                for d in p.dimensions.iter_mut() {
                    if let Some(t) = d.text.as_mut() {
                        *t = map_text_vars(t, vars, &mut unknown);
                    }
                }
                for def in p.fp_defs.values_mut() {
                    for t in def.texts.iter_mut() {
                        t.text = map_text_vars(&t.text, vars, &mut unknown);
                    }
                }
            }
            _ => {}
        }
    }
    if !unknown.is_empty() {
        let list: Vec<String> = unknown.iter().map(|n| format!("${{{n}}}")).collect();
        warnings.push(format!("Text variables without a PCBCraft equivalent are kept as written: {}", list.join(", ")));
    }
}

/// Writes `project` as a KiCad project into folder `dir` (creates it); returns the files written.
pub fn export(project: &Project, dir: &Path) -> Result<Imported<Vec<std::path::PathBuf>>, String> {
    crate::interop::kicad::export::export_project(project, dir)
}

// ---------------------------------------------------------------- files

/// Path of `file` (as written in a sheet symbol) relative to the folder of `parent`, with `/` separators.
pub fn resolve(parent: &str, file: &str) -> String {
    let mut parts: Vec<&str> = parent.split('/').collect();
    parts.pop();
    let file = file.replace('\\', "/");
    for seg in file.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Reads one schematic file by key (see `walk_sheets`).
pub type SheetLoader<'a> = dyn FnMut(&str) -> Result<Imported<(Sheet, Vec<SubSheet>)>, String> + 'a;

/// Loads the schematic tree from `root`, breadth first. `load` reads one file by key and returns its sheet
/// and child sheets (`sch::read`). A file used by several sheet symbols is loaded once; a child that
/// refers back to one of its ancestors is not followed (warning). Missing files give a warning and no document.
pub fn walk_sheets(root: &str, load: &mut SheetLoader<'_>, warnings: &mut Vec<String>) -> Vec<SheetDoc> {
    let mut out: Vec<SheetDoc> = vec![];
    let mut queue: VecDeque<(String, Vec<String>)> = VecDeque::new();
    queue.push_back((root.to_string(), vec![]));
    let mut seen: HashSet<String> = HashSet::new();
    while let Some((key, ancestors)) = queue.pop_front() {
        if !seen.insert(key.clone()) {
            continue;
        }
        let read = match load(&key) {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("Schematic {key}: {e}"));
                continue;
            }
        };
        warnings.extend(read.warnings);
        let (sheet, subs) = read.value;
        let mut chain = ancestors;
        chain.push(key.clone());
        let mut children = vec![];
        for sub in subs {
            let child = resolve(&key, &sub.file);
            if chain.contains(&child) {
                warnings.push(format!("Schematic {key}: sheet {} refers back to {child}; not expanded", sub.name));
                continue;
            }
            children.push((sub.file.clone(), child.clone()));
            queue.push_back((child, chain.clone()));
        }
        out.push(SheetDoc { key, sheet, children });
    }
    out
}

/// (designator, last element of the footprint's `(path ...)`) for every footprint of a `.kicad_pcb` text.
pub fn board_paths(text: &str) -> Vec<(String, String)> {
    let Ok(root) = sexpr::parse(text) else { return vec![] };
    let mut out = vec![];
    for fp in root.children("footprint") {
        let reference = fp
            .children("property")
            .find(|p| p.arg(0) == Some("Reference"))
            .and_then(|p| p.arg(1))
            .or_else(|| fp.children("fp_text").find(|t| t.arg(0) == Some("reference")).and_then(|t| t.arg(1)));
        let path = fp.value("path").and_then(|p| p.rsplit('/').find(|s| !s.is_empty()));
        if let (Some(r), Some(p)) = (reference, path) {
            out.push((r.to_string(), p.to_string()));
        }
    }
    out
}

// ---------------------------------------------------------------- assembly

/// Builds the project from the read pieces. Document ids come from `next_id` (advanced).
pub fn assemble(inp: Inputs, next_id: &mut u64) -> Imported<Project> {
    let Inputs {
        name,
        sheets,
        board,
        board_paths,
        pro,
        dru,
        mut warnings,
    } = inp;
    let stem = name;
    let mut alloc = || {
        let id = *next_id;
        *next_id += 1;
        id
    };
    let mut used: HashSet<String> = HashSet::new();

    // One schematic document per file.
    let sch_names: Vec<(String, String, u64)> = sheets
        .iter()
        .map(|s| {
            let base = stem_of(&s.key);
            (s.key.clone(), doc_name(&base, "SchDoc", &mut used), alloc())
        })
        .collect();
    let part_uids: HashSet<u64> = sheets.iter().flat_map(|s| s.sheet.parts.iter().map(|p| p.uid)).collect();
    let mut docs: Vec<Document> = vec![];
    for s in sheets {
        let mut sheet = s.sheet;
        for ss in sheet.sheet_symbols.iter_mut() {
            let target = s.children.iter().find(|(raw, _)| *raw == ss.child).map(|(_, key)| key.clone());
            if let Some(key) = target {
                if let Some((_, doc, _)) = sch_names.iter().find(|(k, _, _)| *k == key) {
                    ss.child = doc.clone();
                }
            }
        }
        let (_, doc, id) = sch_names.iter().find(|(k, _, _)| *k == s.key).cloned().expect("named above");
        docs.push(Document {
            id,
            name: doc,
            kind: DocKind::Sheet(Box::new(sheet)),
        });
    }

    let mut project_erc: Option<ErcSettings> = None;
    let mut board_docs: Vec<Document> = vec![];
    if let Some(mut pcb) = board {
        pcb.ensure_net_classes();
        let board_id = alloc();
        let stack_id = alloc();
        let rules_id = alloc();
        let mut rules = pcb.rules.clone();
        if let Some(pro) = &pro {
            let classes = read_classes(pro);
            apply_net_settings(&mut pcb, &classes);
            apply_design_rules(&mut rules, pro);
            class_rules(&mut rules, &classes, &mut warnings);
            apply_net_assignments(&mut pcb, pro, &mut warnings);
            project_erc = erc_from(pro, &mut warnings);
        }
        if let Some(text) = &dru {
            apply_dru(&mut rules, text, &mut warnings);
        }
        for m in rules.validate() {
            warnings.push(format!("Rules: {m}"));
        }
        link_footprints(&mut pcb, &board_paths, &part_uids, &mut warnings);
        pcb.stackup_doc = Some(stack_id);
        pcb.rules_doc = Some(rules_id);
        pcb.rules = rules.clone();
        board_docs.push(Document {
            id: board_id,
            name: format!("{stem}.PcbDoc"),
            kind: DocKind::Pcb(Box::new(pcb.clone())),
        });
        board_docs.push(Document {
            id: stack_id,
            name: format!("{stem}.StackupDoc"),
            kind: DocKind::Stackup(Box::new(pcb.stackup.clone())),
        });
        board_docs.push(Document {
            id: rules_id,
            name: format!("{stem}.RulesDoc"),
            kind: DocKind::Rules(Box::new(rules)),
        });
    }
    docs.extend(board_docs);
    let job_id = alloc();
    docs.push(Document {
        id: job_id,
        name: format!("{stem}.OutJob"),
        kind: DocKind::OutJob(Box::new(crate::output::job::default_job())),
    });

    let mut project = Project::new(format!("{stem}.PrjPcb"));
    project.docs = docs;
    project.erc_matrix = project_erc;
    Imported { value: project, warnings }
}

fn stem_of(key: &str) -> String {
    let base = key.rsplit('/').next().unwrap_or(key);
    base.strip_suffix(".kicad_sch").unwrap_or(base).to_string()
}

/// `stem.ext`, or `stem 2.ext`, `stem 3.ext`... when that name is taken.
fn doc_name(stem: &str, ext: &str, used: &mut HashSet<String>) -> String {
    let mut n = 1;
    loop {
        let cand = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") };
        if used.insert(cand.clone()) {
            return cand;
        }
        n += 1;
    }
}

/// Footprints get `sch_uid` = hash of the symbol uuid of their `(path ...)`; the first footprint with that
/// designator and no link yet takes it.
fn link_footprints(pcb: &mut Pcb, paths: &[(String, String)], part_uids: &HashSet<u64>, warnings: &mut Vec<String>) {
    for (des, uuid) in paths {
        let uid = uuid_hash(uuid);
        let idx = pcb
            .footprints
            .iter()
            .position(|f| f.designator == *des && f.sch_uid == 0)
            .or_else(|| pcb.footprints.iter().position(|f| f.designator == *des));
        match idx {
            Some(i) => pcb.footprints[i].sch_uid = uid,
            None => warnings.push(format!("Board footprint {des} from the KiCad file has no footprint on the imported board")),
        }
        if !part_uids.contains(&uid) {
            warnings.push(format!("Footprint {des} is linked to a symbol that is not in the imported schematics"));
        }
    }
    let unlinked: Vec<&str> = pcb.footprints.iter().filter(|f| f.sch_uid == 0).map(|f| f.designator.as_str()).collect();
    if !unlinked.is_empty() {
        warnings.push(format!("{} footprint(s) have no schematic symbol: {}", unlinked.len(), unlinked.join(", ")));
    }
}

// ---------------------------------------------------------------- project file

/// One net class of the project file (values in mm; missing values stay None).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KClass {
    pub name: String,
    pub clearance: Option<f64>,
    pub track: Option<f64>,
    pub via_dia: Option<f64>,
    pub via_drill: Option<f64>,
    pub dp_width: Option<f64>,
    pub dp_gap: Option<f64>,
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key)?.as_f64()
}

pub fn read_classes(pro: &Value) -> Vec<KClass> {
    pro.pointer("/net_settings/classes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some(KClass {
                        name: c.get("name")?.as_str()?.to_string(),
                        clearance: num(c, "clearance"),
                        track: num(c, "track_width"),
                        via_dia: num(c, "via_diameter"),
                        via_drill: num(c, "via_drill"),
                        dp_width: num(c, "diff_pair_width"),
                        dp_gap: num(c, "diff_pair_gap"),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Net classes of the file replace or add to the board's classes (values kept where the file has none).
pub fn apply_net_settings(pcb: &mut Pcb, classes: &[KClass]) {
    for k in classes {
        let base = pcb.net_classes.iter().find(|c| c.name == k.name).cloned().unwrap_or_else(|| NetClass {
            name: k.name.clone(),
            ..NetClass::default_class()
        });
        let nc = NetClass {
            name: k.name.clone(),
            track_width: k.track.map(Nm::from_mm).unwrap_or(base.track_width),
            clearance: k.clearance.map(Nm::from_mm).unwrap_or(base.clearance),
            via_dia: k.via_dia.map(Nm::from_mm).unwrap_or(base.via_dia),
            via_hole: k.via_drill.map(Nm::from_mm).unwrap_or(base.via_hole),
        };
        match pcb.net_classes.iter().position(|c| c.name == k.name) {
            Some(i) => pcb.net_classes[i] = nc,
            None => pcb.net_classes.push(nc),
        }
    }
    pcb.ensure_net_classes();
}

/// Net class per net: an explicit assignment first, else the first matching pattern (`*`, `?`).
pub fn apply_net_assignments(pcb: &mut Pcb, pro: &Value, warnings: &mut Vec<String>) {
    let ns = pro.get("net_settings");
    let patterns: Vec<(String, String)> = ns
        .and_then(|n| n.get("netclass_patterns"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((p.get("netclass")?.as_str()?.to_string(), p.get("pattern")?.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let explicit: Vec<(String, String)> = ns
        .and_then(|n| n.get("netclass_assignments"))
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(net, v)| {
                    let class = match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Array(a) => a.first().and_then(Value::as_str).map(str::to_string),
                        _ => None,
                    }?;
                    Some((net.clone(), class))
                })
                .collect()
        })
        .unwrap_or_default();
    let known: Vec<String> = pcb.net_classes.iter().map(|c| c.name.clone()).collect();
    let mut missing: Vec<String> = vec![];
    for net in pcb.nets.iter_mut() {
        let class = explicit
            .iter()
            .find(|(n, _)| *n == net.name)
            .map(|(_, c)| c.clone())
            .or_else(|| patterns.iter().find(|(_, p)| glob(p, &net.name)).map(|(c, _)| c.clone()));
        if let Some(c) = class {
            if known.contains(&c) {
                net.class = c;
            } else if !missing.contains(&c) {
                missing.push(c);
            }
        }
    }
    for c in missing {
        warnings.push(format!(
            "Net class {c} is assigned to nets but not defined in the project; those nets stay in Default"
        ));
    }
}

/// Simple glob: `*` any run, `?` one character.
pub fn glob(pat: &str, s: &str) -> bool {
    fn go(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], s) || (!s.is_empty() && go(p, &s[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &s[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    go(&p, &t)
}

/// The rule of `kind` that applies to every object (scope All), or the default of that kind.
fn base_kind(set: &RuleSet, kind: &str) -> RuleKind {
    set.rules
        .iter()
        .find(|r| r.scope == Scope::All && r.kind.kind_name() == kind)
        .map(|r| r.kind.clone())
        .or_else(|| crate::model::default_kind(kind))
        .expect("known rule kind")
}

fn global_priority(set: &RuleSet, kind: &str) -> u32 {
    set.rules
        .iter()
        .find(|r| r.scope == Scope::All && r.kind.kind_name() == kind)
        .map(|r| r.priority)
        .unwrap_or(1)
}

/// A rule name not used in `set` yet (`name`, then `name (2)`...).
fn unique_name(set: &RuleSet, name: &str) -> String {
    let mut cand = name.to_string();
    let mut n = 2;
    while set.get(&cand).is_some() {
        cand = format!("{name} ({n})");
        n += 1;
    }
    cand
}

fn push_rule(set: &mut RuleSet, name: &str, kind: RuleKind, scope: Scope, scope2: Scope) {
    let kind_name = kind.kind_name();
    let priority = global_priority(set, kind_name);
    let name = unique_name(set, name);
    set.rules.push(Rule {
        name,
        enabled: true,
        priority,
        scope,
        scope2,
        kind,
    });
}

/// Design rules of the project file (`board.design_settings.rules`) set the values of the rules that apply
/// to everything.
pub fn apply_design_rules(set: &mut RuleSet, pro: &Value) {
    // A project without a rules block has no values, but the KiCad meanings below still hold.
    let no_rules = Value::Null;
    let rules = pro.pointer("/board/design_settings/rules").unwrap_or(&no_rules);
    // KiCad writes the annular ring as `min_via_annular_width`; the older `min_annular_width` is still read.
    let table: [(&[&str], &str); 7] = [
        (&["min_clearance"], "Clearance"),
        (&["min_track_width"], "Width"),
        (&["min_via_diameter"], "RoutingVias"),
        (&["min_through_hole_diameter"], "HoleSize"),
        (&["min_hole_to_hole"], "HoleToHoleClearance"),
        (&["min_copper_edge_clearance"], "BoardOutlineClearance"),
        (&["min_via_annular_width", "min_annular_width"], "MinimumAnnularRing"),
    ];
    for (keys, kind) in table {
        let Some(v) = keys.iter().find_map(|k| num(rules, k)).map(Nm::from_mm) else {
            continue;
        };
        let Some(rule) = set.rules.iter_mut().find(|r| r.scope == Scope::All && r.kind.kind_name() == kind) else {
            continue;
        };
        match &mut rule.kind {
            RuleKind::Clearance { min }
            | RuleKind::HoleToHole { min }
            | RuleKind::BoardOutlineClearance { min }
            | RuleKind::AnnularRing { min }
            | RuleKind::SilkToPad { min }
            | RuleKind::HoleSize { min, .. } => *min = v,
            RuleKind::Width { min, preferred, .. } => {
                *min = v;
                if *preferred < v {
                    *preferred = v;
                }
            }
            RuleKind::ViaSize { min_dia, .. } => *min_dia = v,
            _ => {}
        }
    }
    // KiCad's meanings differ from PCBCraft's defaults; these hold whether or not the file has values:
    // - courtyards: KiCad reports only overlapping courtyards, so touching is allowed (gap 0);
    // - solder mask slivers: KiCad checks them only with solder_mask_min_width, absent = 0 = no check;
    // - silk over mask openings: KiCad has no clearance for it (silk_over_copper is an overlap check),
    //   so the gap is 0. min_silk_clearance is silk-to-silk, and PCBCraft has no such rule.
    let mask_min = num(rules, "solder_mask_min_width").unwrap_or(0.0);
    set_base_min(set, "ComponentClearance", Nm::ZERO);
    set_base_min(set, "SolderMaskSliver", Nm::from_mm(mask_min));
    set_base_min(set, "SilkToSolderMaskClearance", Nm::ZERO);
    // The minimum through-hole diameter also bounds the via hole: the base via rule's min hole must not sit
    // above the KiCad minimum, or its hole would not be smaller than its minimum diameter.
    if let Some(hole) = num(rules, "min_through_hole_diameter").map(Nm::from_mm) {
        if let Some(rule) = set.rules.iter_mut().find(|r| r.scope == Scope::All && r.kind.kind_name() == "RoutingVias") {
            if let RuleKind::ViaSize { min_hole, .. } = &mut rule.kind {
                *min_hole = (*min_hole).min(hole);
            }
        }
    }
}

/// Sets the minimum of the base (scope All) rule of a kind that has one.
fn set_base_min(set: &mut RuleSet, kind: &str, min: Nm) {
    let Some(rule) = set.rules.iter_mut().find(|r| r.scope == Scope::All && r.kind.kind_name() == kind) else {
        return;
    };
    match &mut rule.kind {
        RuleKind::ComponentClearance { min: m } | RuleKind::SolderMaskSliver { min: m } | RuleKind::SilkToPad { min: m } => *m = min,
        _ => {}
    }
}

/// Class-scoped rules from the net classes: clearance, track width, via size and differential pair.
pub fn class_rules(set: &mut RuleSet, classes: &[KClass], warnings: &mut Vec<String>) {
    for k in classes {
        let scope = Scope::NetClass(k.name.clone());
        if let Some(c) = k.clearance {
            push_rule(
                set,
                &format!("Clearance {}", k.name),
                RuleKind::Clearance { min: Nm::from_mm(c) },
                scope.clone(),
                Scope::All,
            );
        }
        if let Some(t) = k.track {
            let (min, max) = match base_kind(set, "Width") {
                RuleKind::Width { min, max, .. } => (min, max),
                _ => (Nm::from_mm(0.2), Nm::from_mm(2.0)),
            };
            let track = Nm::from_mm(t);
            let kind = RuleKind::Width {
                min: min.min(track),
                preferred: track,
                max: max.max(track),
            };
            push_rule(set, &format!("Width {}", k.name), kind, scope.clone(), Scope::All);
        }
        if let (Some(d), Some(drill)) = (k.via_dia, k.via_drill) {
            if drill >= d {
                warnings.push(format!(
                    "Net class {}: via drill {drill} mm is not smaller than the via {d} mm; no via rule made",
                    k.name
                ));
            } else {
                // The class via size is KiCad's default for new vias, not a constraint: widen the base
                // via rule so that the default size is allowed.
                let (min_dia, max_dia, min_hole, max_hole) = match base_kind(set, "RoutingVias") {
                    RuleKind::ViaSize {
                        min_dia,
                        max_dia,
                        min_hole,
                        max_hole,
                    } => (min_dia, max_dia, min_hole, max_hole),
                    _ => (Nm::from_mm(0.5), Nm::from_mm(1.0), Nm::from_mm(0.25), Nm::from_mm(0.6)),
                };
                let kind = RuleKind::ViaSize {
                    min_dia: min_dia.min(Nm::from_mm(d)),
                    max_dia: max_dia.max(Nm::from_mm(d)),
                    min_hole: min_hole.min(Nm::from_mm(drill)),
                    max_hole: max_hole.max(Nm::from_mm(drill)),
                };
                push_rule(set, &format!("Vias {}", k.name), kind, scope.clone(), Scope::All);
            }
        }
        if let (Some(w), Some(g)) = (k.dp_width, k.dp_gap) {
            let max_uncoupled = match base_kind(set, "DiffPairsRouting") {
                RuleKind::DiffPair { max_uncoupled, .. } => max_uncoupled,
                _ => Nm::from_mm(5.0),
            };
            let kind = RuleKind::DiffPair {
                width: Nm::from_mm(w),
                gap: Nm::from_mm(g),
                max_uncoupled,
            };
            push_rule(set, &format!("Diff pair {}", k.name), kind, scope, Scope::All);
        }
    }
}

/// ERC severities of the project file → the project's ERC settings. Only the checks PCBCraft has are set;
/// the others are listed in one warning. None when the file has no usable severities.
pub fn erc_from(pro: &Value, warnings: &mut Vec<String>) -> Option<ErcSettings> {
    let sev = pro.pointer("/schematic/erc/rule_severities")?.as_object()?;
    let mut settings = ErcSettings::standard();
    let mut any = false;
    let mut unmapped: Vec<String> = vec![];
    for (rule, value) in sev {
        let level = match value.as_str() {
            Some("error") => ErcLevel::Error,
            Some("warning") | Some("info") => ErcLevel::Warning,
            Some("ignore") => ErcLevel::NoReport,
            _ => {
                warnings.push(format!("ERC rule {rule}: unknown severity {value}"));
                continue;
            }
        };
        let check = match rule.as_str() {
            "pin_not_connected" => "unconnected_pin",
            "pin_not_driven" => "undriven_input",
            "power_pin_not_driven" => "unpowered_power_pin",
            "label_dangling" => "floating_label",
            "duplicate_reference" => "duplicate_designator",
            "multiple_net_names" => "net_with_multiple_names",
            _ => {
                if level != ErcLevel::NoReport {
                    unmapped.push(rule.clone());
                }
                continue;
            }
        };
        settings.set_check_level(check, level);
        any = true;
    }
    if !unmapped.is_empty() {
        unmapped.sort();
        warnings.push(format!("ERC rules with no PCBCraft check, not imported: {}", unmapped.join(", ")));
    }
    any.then_some(settings)
}

// ---------------------------------------------------------------- custom rules (.kicad_dru)

/// Length in mm from `0.2mm`, `8mil`, `0.1in`, `100um` or a bare number (mm).
pub fn parse_len(s: &str) -> Option<f64> {
    let s = s.trim();
    for (suffix, f) in [("mm", 1.0), ("mil", 0.0254), ("um", 0.001), ("in", 25.4)] {
        if let Some(n) = s.strip_suffix(suffix) {
            return n.trim().parse::<f64>().ok().map(|v| v * f);
        }
    }
    s.parse().ok()
}

/// A KiCad copper layer name (`F.Cu`, `B.Cu`, `In2.Cu`) or a PCBCraft layer name, as a layer.
pub fn kicad_layer(name: &str) -> Option<Layer> {
    match name {
        "F.Cu" => Some(Layer::Top),
        "B.Cu" => Some(Layer::Bottom),
        _ => {
            if let Some(n) = name.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu")).and_then(|n| n.parse::<u8>().ok()) {
                return Some(Layer::Mid(n));
            }
            Layer::from_name(name)
        }
    }
}

/// Scopes of a rule's condition: `A.` terms make the first scope, `B.` terms the second. Supported terms:
/// `A.NetClass == 'x'`, `A.Net.Name == 'x'`, `A.Layer == 'F.Cu'`, joined with `&&`.
pub fn parse_condition(expr: Option<&str>) -> Result<(Scope, Scope), String> {
    let Some(expr) = expr else { return Ok((Scope::All, Scope::All)) };
    if expr.contains("||") {
        return Err("'||' is not supported".into());
    }
    let (mut a, mut b): (Vec<Scope>, Vec<Scope>) = (vec![], vec![]);
    for term in expr.split("&&") {
        let term = term.trim();
        let (lhs, rhs) = term.split_once("==").ok_or_else(|| format!("'{term}' is not a '==' test"))?;
        let lhs = lhs.trim();
        let (side, prop) = lhs.split_once('.').ok_or_else(|| format!("'{lhs}' has no A./B. side"))?;
        let value = rhs.trim().trim_matches(|c| c == '\'' || c == '"').to_string();
        let scope = match prop.trim() {
            "NetClass" => Scope::NetClass(value),
            "Net.Name" | "NetName" => Scope::Net(value),
            "Layer" => Scope::Layer(kicad_layer(&value).ok_or_else(|| format!("unknown layer {value}"))?),
            other => return Err(format!("property {other} is not supported")),
        };
        match side.trim() {
            "A" => a.push(scope),
            "B" => b.push(scope),
            other => return Err(format!("unknown side {other}")),
        }
    }
    let join = |mut v: Vec<Scope>| match v.len() {
        0 => Scope::All,
        1 => v.remove(0),
        _ => Scope::And(v),
    };
    Ok((join(a), join(b)))
}

/// The kind a constraint describes, with values missing from the rule taken from the base rule.
fn constraint_kind(ctype: &str, vals: &[(String, f64)], set: &RuleSet) -> Result<(&'static str, RuleKind), String> {
    let get = |k: &str| vals.iter().find(|(n, _)| n == k).map(|(_, v)| Nm::from_mm(*v));
    let min = get("min");
    let opt = get("opt");
    let max = get("max");
    let base = |kind: &str| base_kind(set, kind);
    Ok(match ctype {
        "clearance" => (
            "Clearance",
            RuleKind::Clearance {
                min: min.or(opt).unwrap_or(match base("Clearance") {
                    RuleKind::Clearance { min } => min,
                    _ => Nm::from_mm(0.2),
                }),
            },
        ),
        "track_width" => {
            let RuleKind::Width {
                min: bmin,
                preferred,
                max: bmax,
            } = base("Width")
            else {
                unreachable!("Width")
            };
            let mn = min.unwrap_or(bmin);
            (
                "Width",
                RuleKind::Width {
                    min: mn,
                    preferred: opt.unwrap_or(preferred).max(mn),
                    max: max.unwrap_or(bmax),
                },
            )
        }
        "via_diameter" => {
            let RuleKind::ViaSize {
                min_dia,
                max_dia,
                min_hole,
                max_hole,
            } = base("RoutingVias")
            else {
                unreachable!("ViaSize")
            };
            (
                "RoutingVias",
                RuleKind::ViaSize {
                    min_dia: min.unwrap_or(min_dia),
                    max_dia: max.or(opt).unwrap_or(max_dia),
                    min_hole,
                    max_hole,
                },
            )
        }
        "hole_size" => {
            let RuleKind::HoleSize { min: bmin, max: bmax } = base("HoleSize") else {
                unreachable!("HoleSize")
            };
            (
                "HoleSize",
                RuleKind::HoleSize {
                    min: min.unwrap_or(bmin),
                    max: max.unwrap_or(bmax),
                },
            )
        }
        "hole_to_hole" => (
            "HoleToHoleClearance",
            RuleKind::HoleToHole {
                min: min.or(opt).unwrap_or(Nm::from_mm(0.25)),
            },
        ),
        "edge_clearance" => (
            "BoardOutlineClearance",
            RuleKind::BoardOutlineClearance {
                min: min.or(opt).unwrap_or(Nm::from_mm(0.3)),
            },
        ),
        "annular_width" => (
            "MinimumAnnularRing",
            RuleKind::AnnularRing {
                min: min.or(opt).unwrap_or(Nm::from_mm(0.1)),
            },
        ),
        "silk_clearance" => (
            "SilkToSolderMaskClearance",
            RuleKind::SilkToPad {
                min: min.or(opt).unwrap_or(Nm::from_mm(0.1)),
            },
        ),
        "diff_pair_gap" => {
            let RuleKind::DiffPair { width, max_uncoupled, gap } = base("DiffPairsRouting") else {
                unreachable!("DiffPair")
            };
            (
                "DiffPairsRouting",
                RuleKind::DiffPair {
                    width,
                    gap: min.or(opt).unwrap_or(gap),
                    max_uncoupled,
                },
            )
        }
        other => return Err(format!("constraint {other} is not supported")),
    })
}

/// Custom rules (`.kicad_dru`). A rule without a condition changes the values of the rule that applies to
/// everything; a conditional rule is added with the priority of that rule, so its scope makes it win.
pub fn apply_dru(set: &mut RuleSet, text: &str, warnings: &mut Vec<String>) {
    let forms = match sexpr::parse_all(text) {
        Ok(f) => f,
        Err(e) => {
            warnings.push(format!("Custom rules (.kicad_dru) not read: {e}"));
            return;
        }
    };
    for form in forms.iter().filter(|f| f.head() == Some("rule")) {
        let name = form.arg(0).unwrap_or("rule").to_string();
        if form.child("layer").is_some() {
            warnings.push(format!("Rule {name}: layer condition not imported; the rule applies on all layers"));
        }
        let (scope, scope2) = match parse_condition(form.value("condition")) {
            Ok(s) => s,
            Err(e) => {
                warnings.push(format!("Rule {name}: condition not imported ({e}); rule skipped"));
                continue;
            }
        };
        let constraints: Vec<&Sx> = form.children("constraint").collect();
        if constraints.is_empty() {
            warnings.push(format!("Rule {name} has no constraint; skipped"));
            continue;
        }
        for c in constraints {
            let ctype = c.arg(0).unwrap_or("");
            let vals: Vec<(String, f64)> = c
                .args()
                .iter()
                .skip(1)
                .filter_map(|x| {
                    let head = x.head()?.to_string();
                    Some((head, parse_len(x.arg(0)?)?))
                })
                .collect();
            match constraint_kind(ctype, &vals, set) {
                Err(e) => warnings.push(format!("Rule {name}: {e}; skipped")),
                Ok((kind_name, kind)) => {
                    if scope == Scope::All && scope2 == Scope::All {
                        match set.rules.iter_mut().find(|r| r.scope == Scope::All && r.kind.kind_name() == kind_name) {
                            Some(r) => r.kind = kind,
                            None => push_rule(set, &name, kind, Scope::All, Scope::All),
                        }
                    } else {
                        push_rule(set, &name, kind, scope.clone(), scope2.clone());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, Net, Part, SheetSymbol};
    use crate::units::Pt;

    const PRO: &str = include_str!("../../../tests/fixtures/kicad/demo.kicad_pro");
    const DRU: &str = include_str!("../../../tests/fixtures/kicad/demo.kicad_dru");

    fn pro() -> Value {
        serde_json::from_str(PRO).unwrap()
    }

    fn part(uid: u64, des: &str) -> Part {
        Part {
            uid,
            symbol: "R".into(),
            pos: [0.0, 0.0],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 1,
            params: vec![],
            ..Default::default()
        }
    }

    fn fp(des: &str, sch_uid: u64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "R0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: Pt::default(),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn sheet_with(parts: Vec<Part>, symbols: Vec<SheetSymbol>) -> Sheet {
        Sheet {
            parts,
            sheet_symbols: symbols,
            ..Sheet::default()
        }
    }

    #[test]
    fn uuid_hash_is_stable_and_never_zero() {
        let a = uuid_hash("0f3c-1111");
        assert_eq!(a, uuid_hash(" 0f3c-1111 "));
        assert_ne!(a, uuid_hash("0f3c-2222"));
        assert_ne!(uuid_hash(""), 0);
    }

    #[test]
    fn resolve_follows_folders() {
        assert_eq!(resolve("root.kicad_sch", "power.kicad_sch"), "power.kicad_sch");
        assert_eq!(resolve("sub/a.kicad_sch", "b.kicad_sch"), "sub/b.kicad_sch");
        assert_eq!(resolve("sub/a.kicad_sch", "../c.kicad_sch"), "c.kicad_sch");
        assert_eq!(resolve("sub/a.kicad_sch", "./x/d.kicad_sch"), "sub/x/d.kicad_sch");
    }

    #[test]
    fn glob_matches_kicad_patterns() {
        assert!(glob("VCC*", "VCC_3V3"));
        assert!(glob("GND", "GND"));
        assert!(!glob("GND", "GND2"));
        assert!(glob("D?+", "D1+"));
        assert!(!glob("D?+", "D12+"));
    }

    #[test]
    fn walk_loads_a_shared_child_once_and_stops_cycles() {
        // root -> a (twice, one document), a -> root (cycle), root -> missing
        let mut loads = vec![];
        let mut load = |key: &str| -> Result<Imported<(Sheet, Vec<SubSheet>)>, String> {
            loads.push(key.to_string());
            let subs = match key {
                "root.kicad_sch" => vec![
                    SubSheet {
                        file: "a.kicad_sch".into(),
                        name: "A".into(),
                    },
                    SubSheet {
                        file: "a.kicad_sch".into(),
                        name: "A2".into(),
                    },
                    SubSheet {
                        file: "gone.kicad_sch".into(),
                        name: "G".into(),
                    },
                ],
                "a.kicad_sch" => vec![SubSheet {
                    file: "root.kicad_sch".into(),
                    name: "R".into(),
                }],
                _ => return Err("not found".into()),
            };
            Ok(Imported::new((Sheet::default(), subs)))
        };
        let mut warnings = vec![];
        let sheets = walk_sheets("root.kicad_sch", &mut load, &mut warnings);
        let keys: Vec<&str> = sheets.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, vec!["root.kicad_sch", "a.kicad_sch"]);
        assert_eq!(loads.iter().filter(|k| *k == "a.kicad_sch").count(), 1);
        assert!(warnings.iter().any(|w| w.contains("refers back")));
        assert!(warnings.iter().any(|w| w.contains("gone.kicad_sch")));
    }

    #[test]
    fn assemble_builds_documents_links_and_rules() {
        let pro = pro();
        let dru = DRU.to_string();
        // Root: two symbols on the same child file, one part on the root with a KiCad uuid.
        let root = SheetDoc {
            key: "demo.kicad_sch".into(),
            sheet: sheet_with(
                vec![part(uuid_hash("sym-r1"), "R1")],
                vec![
                    SheetSymbol {
                        locked: false,
                        pos: [0.0, 0.0],
                        size: [10.0, 10.0],
                        designator: "U1".into(),
                        child: "psu.kicad_sch".into(),
                        entries: vec![],
                        colours: Default::default(),
                        link: Default::default(),
                    },
                    SheetSymbol {
                        locked: false,
                        pos: [20.0, 0.0],
                        size: [10.0, 10.0],
                        designator: "U2".into(),
                        child: "psu.kicad_sch".into(),
                        entries: vec![],
                        colours: Default::default(),
                        link: Default::default(),
                    },
                ],
            ),
            children: vec![("psu.kicad_sch".into(), "psu.kicad_sch".into())],
        };
        let psu = SheetDoc {
            key: "psu.kicad_sch".into(),
            sheet: sheet_with(vec![part(uuid_hash("sym-c1"), "C1")], vec![]),
            children: vec![],
        };
        let mut board = Pcb {
            footprints: vec![fp("R1", 0), fp("C1", 0), fp("R9", 0)],
            ..Pcb::default()
        };
        board.nets = vec![
            Net {
                classes: vec![],
                id: crate::model::NetId(1),
                name: "VCC_3V3".into(),
                class: "Default".into(),
                color: None,
            },
            Net {
                classes: vec![],
                id: crate::model::NetId(2),
                name: "USB_D+".into(),
                class: "Default".into(),
                color: None,
            },
            Net {
                classes: vec![],
                id: crate::model::NetId(3),
                name: "SIG".into(),
                class: "Default".into(),
                color: None,
            },
        ];
        let inputs = Inputs {
            name: "demo".into(),
            sheets: vec![root, psu],
            board: Some(board),
            board_paths: vec![("R1".into(), "sym-r1".into()), ("C1".into(), "sym-c1".into())],
            pro: Some(pro),
            dru: Some(dru),
            warnings: vec![],
        };
        let mut next = 100;
        let out = assemble(inputs, &mut next);
        let p = out.value;
        assert_eq!(p.name, "demo.PrjPcb");

        // Documents: two sheets (one per file), board, stackup, rules, out job.
        let names: Vec<&str> = p.docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["demo.SchDoc", "psu.SchDoc", "demo.PcbDoc", "demo.StackupDoc", "demo.RulesDoc", "demo.OutJob"]
        );
        let sch_id = p.docs[0].id;
        let psu_name = p.docs[1].name.clone();
        let DocKind::Sheet(root_sheet) = &p.docs[0].kind else { panic!() };
        assert!(
            root_sheet.sheet_symbols.iter().all(|s| s.child == psu_name),
            "both symbols use the one document"
        );
        assert_eq!(sch_id, 100);

        // Board linked to its stackup and rules documents; footprints carry the hashed uuid.
        let DocKind::Pcb(b) = &p.docs[2].kind else { panic!() };
        assert_eq!(b.stackup_doc, Some(p.docs[3].id));
        assert_eq!(b.rules_doc, Some(p.docs[4].id));
        assert_eq!(b.footprints[0].sch_uid, uuid_hash("sym-r1"));
        assert_eq!(b.footprints[1].sch_uid, uuid_hash("sym-c1"));
        assert_eq!(b.footprints[2].sch_uid, 0);

        // Net classes and assignments.
        let class_of = |n: &str| b.nets.iter().find(|x| x.name == n).unwrap().class.clone();
        assert_eq!(class_of("VCC_3V3"), "Power");
        assert_eq!(class_of("USB_D+"), "HighSpeed");
        assert_eq!(class_of("SIG"), "Default");
        let power = b.net_classes.iter().find(|c| c.name == "Power").unwrap();
        assert_eq!(power.clearance, Nm::from_mm(0.3));
        assert_eq!(power.track_width, Nm::from_mm(0.5));
        assert_eq!(power.via_hole, Nm::from_mm(0.5));

        // Design rules from the project file and class rules.
        let rules = &b.rules;
        assert_eq!(rules.clearance(&Default::default(), &Default::default()), Nm::from_mm(0.15));
        let power_props = crate::model::ObjectProps {
            net_classes: vec!["Power".into()],
            ..Default::default()
        };
        assert_eq!(rules.clearance(&power_props, &Default::default()), Nm::from_mm(0.3));
        // The custom conditional rule (Power to Power) wins over the class rule.
        assert_eq!(rules.clearance(&power_props, &power_props), Nm::from_mm(0.35));
        // Unconditional edge clearance from the .kicad_dru.
        assert_eq!(rules.board_outline_clearance(&Default::default()), Nm::from_mm(0.5));
        let hs = crate::model::ObjectProps {
            net_classes: vec!["HighSpeed".into()],
            ..Default::default()
        };
        let (min, pref, _) = rules.width(&hs);
        assert_eq!((min, pref), (Nm::from_mm(0.15), Nm::from_mm(0.2)));

        // ERC severities mapped, the rest listed.
        let erc = p.erc_matrix.as_ref().unwrap();
        assert_eq!(erc.unconnected_pin, ErcLevel::Error);
        assert_eq!(erc.floating_label, ErcLevel::NoReport);
        assert_eq!(erc.duplicate_designator, ErcLevel::Error);
        assert!(out.warnings.iter().any(|w| w.contains("pin_to_pin")));
        // Text variables are imported as project parameters now (no "not imported" warning).
        assert!(!out.warnings.iter().any(|w| w.contains("text variables") || w.contains("Text variables")));
        assert!(
            out.warnings.iter().any(|w| w.contains("edge_clearance") || w.contains("length")),
            "{:?}",
            out.warnings
        );
        assert!(out.warnings.iter().any(|w| w.contains("Pad rule")), "{:?}", out.warnings);
        assert!(out.warnings.iter().any(|w| w.contains("R9")));
        // Two schematic ids, board, stack-up, rules, out job.
        assert_eq!(next, 106);
    }

    #[test]
    fn project_file_fields_read_as_expected() {
        let classes = read_classes(&pro());
        assert_eq!(classes.len(), 3);
        assert_eq!(classes[1].name, "Power");
        assert_eq!(classes[1].dp_gap, Some(0.25));
        let mut set = RuleSet::default_set();
        apply_design_rules(&mut set, &pro());
        assert_eq!(
            set.get("Clearance").map(|r| r.kind.clone()),
            Some(RuleKind::Clearance { min: Nm::from_mm(0.15) })
        );
        assert_eq!(
            set.get("HoleSize").map(|r| r.kind.clone()),
            Some(RuleKind::HoleSize {
                min: Nm::from_mm(0.3),
                max: Nm::from_mm(6.3)
            })
        );
    }

    #[test]
    fn kicad_via_and_annular_rules_allow_the_board_vias() {
        // Values of a real KiCad 8 project: design rules plus the Default net class via size.
        let pro: Value = serde_json::from_str(
            r#"{
              "board": { "design_settings": { "rules": {
                "min_clearance": 0.1, "min_track_width": 0.1,
                "min_via_diameter": 0.25, "min_through_hole_diameter": 0.15,
                "min_via_annular_width": 0.05
              } } },
              "net_settings": { "classes": [
                { "name": "Default", "clearance": 0.1, "track_width": 0.2, "via_diameter": 0.55, "via_drill": 0.3 }
              ] }
            }"#,
        )
        .unwrap();
        let mut set = RuleSet::default_set();
        let classes = read_classes(&pro);
        let mut warnings = vec![];
        // Same order as `assemble`: design rules first, then the class rules.
        apply_design_rules(&mut set, &pro);
        class_rules(&mut set, &classes, &mut warnings);

        let base_via = base_kind(&set, "RoutingVias");
        let RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } = base_via
        else {
            panic!("ViaSize")
        };
        assert_eq!(min_dia, Nm::from_mm(0.25));
        assert!(min_hole < min_dia, "via hole {min_hole:?} must be below its minimum diameter");
        assert_eq!(min_hole, Nm::from_mm(0.15));
        assert_eq!(base_kind(&set, "MinimumAnnularRing"), RuleKind::AnnularRing { min: Nm::from_mm(0.05) });

        // The class via size is the default for new vias: the class rule allows a 0.45 / 0.3 via.
        let class_via = set
            .rules
            .iter()
            .find(|r| r.scope == Scope::NetClass("Default".into()) && r.kind.kind_name() == "RoutingVias")
            .expect("class via rule");
        let RuleKind::ViaSize {
            min_dia,
            max_dia: cmax_dia,
            min_hole,
            max_hole: cmax_hole,
        } = class_via.kind.clone()
        else {
            panic!("ViaSize")
        };
        assert!(min_dia <= Nm::from_mm(0.45) && Nm::from_mm(0.45) <= cmax_dia);
        assert!(min_hole <= Nm::from_mm(0.3) && Nm::from_mm(0.3) <= cmax_hole);
        assert!(max_dia >= cmax_dia && max_hole >= cmax_hole);
        assert!(set.validate().is_empty(), "{:?}", set.validate());
        assert!(!warnings.iter().any(|w| w.contains("no via rule")), "{warnings:?}");
    }

    #[test]
    fn kicad_courtyard_mask_and_silk_rules_have_kicad_meaning() {
        // Rules of a real KiCad project: a silk clearance (silk-to-silk in KiCad) and no mask sliver value.
        let pro: Value = serde_json::from_str(
            r#"{ "board": { "design_settings": { "rules": {
                "min_clearance": 0.1, "min_silk_clearance": 0.15
              } } } }"#,
        )
        .unwrap();
        let mut set = RuleSet::default_set();
        apply_design_rules(&mut set, &pro);
        // (a) courtyards: only overlap is checked, so the base gap is 0.
        assert_eq!(base_kind(&set, "ComponentClearance"), RuleKind::ComponentClearance { min: Nm::ZERO });
        // (b) no solder_mask_min_width: the sliver minimum is 0, which turns the check off.
        assert_eq!(base_kind(&set, "SolderMaskSliver"), RuleKind::SolderMaskSliver { min: Nm::ZERO });
        // (c) silk over mask openings has no clearance in KiCad; min_silk_clearance is silk-to-silk, which
        // PCBCraft does not have, so it maps to nothing.
        assert_eq!(base_kind(&set, "SilkToSolderMaskClearance"), RuleKind::SilkToPad { min: Nm::ZERO });
        assert!(set.validate().is_empty(), "{:?}", set.validate());
    }

    #[test]
    fn kicad_solder_mask_min_width_sets_the_sliver_rule() {
        let pro: Value = serde_json::from_str(r#"{ "board": { "design_settings": { "rules": { "solder_mask_min_width": 0.1 } } } }"#).unwrap();
        let mut set = RuleSet::default_set();
        apply_design_rules(&mut set, &pro);
        assert_eq!(base_kind(&set, "SolderMaskSliver"), RuleKind::SolderMaskSliver { min: Nm::from_mm(0.1) });
    }

    #[test]
    fn kicad_project_without_rules_block_still_gets_kicad_meanings() {
        let pro: Value = serde_json::from_str(r#"{ "meta": { "version": 1 } }"#).unwrap();
        let mut set = RuleSet::default_set();
        apply_design_rules(&mut set, &pro);
        assert_eq!(base_kind(&set, "ComponentClearance"), RuleKind::ComponentClearance { min: Nm::ZERO });
        assert_eq!(base_kind(&set, "SolderMaskSliver"), RuleKind::SolderMaskSliver { min: Nm::ZERO });
    }

    #[test]
    fn dru_conditions_and_lengths() {
        assert_eq!(parse_len("0.2mm"), Some(0.2));
        assert_eq!(parse_len("8mil"), Some(0.2032));
        assert_eq!(parse_len("0.5"), Some(0.5));
        let (a, b) = parse_condition(Some("A.NetClass == 'Power' && B.Layer == 'F.Cu'")).unwrap();
        assert_eq!(a, Scope::NetClass("Power".into()));
        assert_eq!(b, Scope::Layer(Layer::Top));
        assert!(parse_condition(Some("A.NetClass == 'x' || A.NetClass == 'y'")).is_err());
        assert!(parse_condition(Some("A.Pad == 'x'")).is_err());
        assert_eq!(parse_condition(None).unwrap(), (Scope::All, Scope::All));
    }

    #[test]
    fn board_paths_read_reference_and_path() {
        let text = r#"(kicad_pcb (version 20240108)
          (footprint "R_0603" (layer "F.Cu")
            (property "Reference" "R1" (at 0 0))
            (path "/root-uuid/sym-r1"))
          (footprint "C_0603" (layer "F.Cu")
            (fp_text reference "C1" (at 0 0))
            (path "/root-uuid/sub-uuid/sym-c1")))"#;
        assert_eq!(
            board_paths(text),
            vec![("R1".to_string(), "sym-r1".to_string()), ("C1".to_string(), "sym-c1".to_string())]
        );
    }
}
