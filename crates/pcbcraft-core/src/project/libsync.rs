//! The project library follows the design, and placed components follow their library.
//!
//! * `sync_project`: the project library holds exactly the components the project's schematics and
//!   boards use, each with its symbol and footprints (and their 3D model references). A copy the user already
//!   has keeps its local edits. Components nobody uses any more are removed. The caller runs it after edits.
//! * `status`: compares three versions of a component: the system library (L), the project copy (P)
//!   and the definitions the placed objects hold (D). Definitions are compared by a content hash; the hover
//!   text lists what differs.
//! * `update` copies L into P and into the placed objects, with their counterparts (schematic part <->
//!   board footprint, linked by `sch_uid`). Designators, positions, rotation and nets are kept.

use super::lookup;
use super::store_ops::is_library_items;
use crate::library::{LibComponent, Library};
use crate::library_ops::components_of_project;
use crate::model::{DocKind, Document, Footprint, FootprintDef, Part, Project, ProjectLibrary, SymbolDef, Workspace};
use crate::sheet_geom::symbol_swap::swap_symbol;

use serde::Serialize;
use std::collections::{BTreeSet, HashSet};

/// A placed object of the design: a schematic part or a board footprint, with the id of its document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    Part { doc: u64, uid: u64 },
    Footprint { doc: u64, uid: u64 },
}

/// The library status of a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    UpToDate,
    LibraryNewer,
    LocalEdits,
    NotInLibrary,
}

impl SyncState {
    pub fn label(self) -> &'static str {
        match self {
            SyncState::UpToDate => "Up to date",
            SyncState::LibraryNewer => "Library newer",
            SyncState::LocalEdits => "Local edits",
            SyncState::NotInLibrary => "Not in library",
        }
    }
}

/// The status of one component of a project, with what differs and where it is placed.
#[derive(Clone, Debug, PartialEq)]
pub struct CompStatus {
    pub name: String,
    pub state: SyncState,
    /// What differs, for the hover text ("pads changed", "parameter Value changed", ...).
    pub changes: Vec<String>,
    pub placed: Vec<Placed>,
    /// Designators of the placed parts and footprints (sorted, no repeats).
    pub designators: Vec<String>,
}

/// What a placed part's or footprint's Properties row shows: its component's status, what differs (the hover
/// text) and the object an Update applies to.
#[derive(Clone, Debug, PartialEq)]
pub struct LibRow {
    /// The component's name, or the names joined when the selection holds several components.
    pub name: String,
    /// The worst state of the selection's components (LocalEdits, then LibraryNewer, UpToDate, NotInLibrary).
    pub state: SyncState,
    pub hover: String,
    /// Every placed instance the Update touches (of all the selection's components, in the whole project).
    pub placed: Vec<Placed>,
    /// How many distinct components the selection holds.
    pub components: usize,
}

fn rank(s: SyncState) -> u8 {
    match s {
        SyncState::NotInLibrary => 0,
        SyncState::UpToDate => 1,
        SyncState::LibraryNewer => 2,
        SyncState::LocalEdits => 3,
    }
}

/// The Library row for the selected objects: one component (its status) or several (the worst status, and an
/// Update of every distinct component). None when no object has a component.
pub fn row_for(ws: &Workspace, lib: &Library, pi: usize, selected: &[Placed]) -> Option<LibRow> {
    let project = ws.projects.get(pi)?;
    let mut names: Vec<String> = vec![];
    for p in selected {
        if let Some(n) = component_of(project, *p) {
            push_unique(&mut names, n);
        }
    }
    if names.is_empty() {
        return None;
    }
    let statuses: Vec<CompStatus> = names.iter().filter_map(|n| status(ws, lib, pi, n)).collect();
    let state = statuses.iter().map(|s| s.state).max_by_key(|s| rank(*s)).unwrap_or(SyncState::NotInLibrary);
    let multi = statuses.len() > 1;
    let mut hover: Vec<String> = vec![];
    for s in statuses.iter().filter(|s| s.state == state && !s.changes.is_empty()) {
        for c in &s.changes {
            hover.push(if multi { format!("{}: {c}", s.name) } else { c.clone() });
        }
    }
    let mut placed: Vec<Placed> = vec![];
    for s in &statuses {
        for p in &s.placed {
            if !placed.contains(p) {
                placed.push(*p);
            }
        }
    }
    Some(LibRow {
        name: names.join(", "),
        state,
        hover: dedup(hover).join(", "),
        placed,
        components: names.len(),
    })
}

/// A line of the Update From Libraries dialog: an out-of-sync component and whether it is ticked.
#[derive(Clone, Debug, PartialEq)]
pub struct LibListRow {
    pub status: CompStatus,
    pub on: bool,
}

/// What `update` changed: the counts, and each touched document's state before the change (for undo).
#[derive(Debug, Default)]
pub struct UpdateReport {
    pub parts: usize,
    pub footprints: usize,
    pub components: usize,
    pub before: Vec<(u64, DocKind)>,
    /// The parts that kept their symbol (no swap was possible): (document id, "DESIGNATOR: reason").
    pub kept_symbol: Vec<(u64, String)>,
}

/// The name a schematic part is listed under (see `components_of_project`).
pub fn part_component(part: &Part) -> String {
    if part.component.trim().is_empty() {
        format!("{}_{}", part.symbol, part.value)
    } else {
        part.component.clone()
    }
}

/// A schematic part as the footprint links see it.
struct PartRef {
    uid: u64,
    designator: String,
    comp: String,
}

fn part_refs(project: &Project) -> Vec<PartRef> {
    let mut out = vec![];
    for doc in &project.docs {
        if let DocKind::Sheet(s) = &doc.kind {
            for p in s.parts.iter().filter(|p| !s.is_power(p)) {
                out.push(PartRef {
                    uid: p.uid,
                    designator: p.designator.clone(),
                    comp: part_component(p),
                });
            }
        }
    }
    out
}

/// The part a board footprint belongs to: the one it is linked to (`sch_uid`), else the one with the same
/// designator (the fallback `library_ops::linked_footprint` uses too).
fn counterpart<'a>(f: &Footprint, parts: &'a [PartRef]) -> Option<&'a PartRef> {
    if f.sch_uid != 0 {
        return parts.iter().find(|p| p.uid == f.sch_uid);
    }
    if f.designator.is_empty() {
        return None;
    }
    parts.iter().find(|p| p.designator == f.designator)
}

/// The component a board footprint is placed from: its own name, else its counterpart part's.
fn fp_component(f: &Footprint, parts: &[PartRef]) -> Option<String> {
    if !f.component.is_empty() {
        return Some(f.component.clone());
    }
    counterpart(f, parts).map(|p| p.comp.clone())
}

/// Stable content hash (FNV-1a over the JSON text) of a definition. Uids and positions are not part of the
/// definitions, so they never count as a change.
pub fn fingerprint<T: Serialize>(v: &T) -> u64 {
    let text = serde_json::to_string(v).unwrap_or_default();
    text.bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The part of a 3D model reference that names the file inside its models folder: a library writes
/// `${LIB}/3D Models/x.step`, the project library and the board `${KIPRJMOD}/Libs/3D Models/x.step` for the same
/// file (`library_models`), so comparing whole references would always see a change.
fn model_ref(path: &str) -> &str {
    let lib = format!("{}/", crate::library_models::LIB_PREFIX);
    let prj = format!("{}/", crate::library_models::PROJECT_LIBS_PREFIX);
    path.strip_prefix(lib.as_str()).or_else(|| path.strip_prefix(prj.as_str())).unwrap_or(path)
}

/// A footprint with its model references reduced to `model_ref`, for comparisons.
fn norm_models(f: &FootprintDef) -> FootprintDef {
    let mut g = f.clone();
    for m in &mut g.models {
        m.path = model_ref(&m.path).to_string();
    }
    g
}

/// `fingerprint` of a footprint, where its models folder does not count (`model_ref`).
fn fp_print(f: &FootprintDef) -> u64 {
    fingerprint(&norm_models(f))
}

/// Every component the project uses: the schematic parts (power objects excepted) and the board footprints
/// that name a component, one entry per name.
pub fn used_components(project: &Project) -> Vec<LibComponent> {
    let mut out = components_of_project(project);
    for doc in &project.docs {
        let DocKind::Pcb(b) = &doc.kind else { continue };
        for f in &b.footprints {
            if f.component.is_empty() {
                continue;
            }
            match out.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&f.component)) {
                Some(c) => {
                    if !c.footprints.contains(&f.footprint) {
                        c.footprints.push(f.footprint.clone());
                    }
                }
                None => out.push(LibComponent {
                    links: Vec::new(),
                    name: f.component.clone(),
                    description: String::new(),
                    symbol: None,
                    footprints: vec![f.footprint.clone()],
                    pin_map: vec![],
                    value: String::new(),
                    params: vec![],
                    net_tie: false,
                    pin_swap: vec![],
                    gate_swap: false,
                    component_type: String::new(),
                    pin_maps: vec![],
                    alt_symbols: vec![],
                    symbol_alt: 0,
                    buy_links: vec![],
                }),
            }
        }
    }
    out
}

fn sheet_symbol(project: &Project, name: &str) -> Option<SymbolDef> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Sheet(s) => s.symbols.get(name).cloned(),
        _ => None,
    })
}

fn board_footprint(project: &Project, name: &str) -> Option<FootprintDef> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Pcb(b) => b.fp_defs.get(name).cloned(),
        _ => None,
    })
}

/// Task 1: makes project `pi`'s library hold exactly what the project uses. Creates the library document when
/// something has to go in it. Returns the document's id when its content changed (the caller marks it modified).
/// A component new to the project is copied from `lib` when `lib` has it (the documents only give its name, symbol
/// and footprint); symbols and footprints the documents lack are taken from `lib` too, so the project library
/// shows them (thumbnails) before they are placed.
pub fn sync_project(ws: &mut Workspace, pi: usize, lib: &Library) -> Option<u64> {
    let project = ws.projects.get(pi)?;
    if is_library_items(project) {
        return None;
    }
    let used = used_components(project);
    let current = lookup::project_library(project).cloned();
    if used.is_empty() && current.is_none() {
        return None;
    }
    let mut next = current.clone().unwrap_or_default();
    // Components: the copies the project keeps (with local edits), plus the ones it newly uses.
    next.components.retain(|c| used.iter().any(|u| u.name.eq_ignore_ascii_case(&c.name)));
    for u in &used {
        let from_lib = lib.component(&u.name).cloned().map(|mut c| {
            for f in &u.footprints {
                if !c.footprints.contains(f) {
                    c.footprints.push(f.clone());
                }
            }
            c
        });
        match next.components.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&u.name)) {
            // A copy identical to the one the documents give was never edited: an older build made it before the
            // library entry was read, so it lacks the pin map, type and footprints. The library's entry replaces it.
            Some(c) if comp_key(c) == comp_key(u) && c.footprints.iter().all(|f| u.footprints.contains(f)) => {
                if let Some(l) = from_lib {
                    *c = l;
                }
            }
            Some(c) => {
                // The footprints placed for it belong to the project copy too.
                for f in &u.footprints {
                    if !c.footprints.contains(f) {
                        c.footprints.push(f.clone());
                    }
                }
            }
            None => next.components.push(from_lib.unwrap_or_else(|| u.clone())),
        }
    }
    // Symbols and footprints: only the ones a kept component names, taken from the documents when missing.
    let syms: Vec<String> = next.components.iter().filter_map(|c| c.symbol.clone()).collect();
    let fps: Vec<String> = next.components.iter().flat_map(|c| c.footprints.iter().cloned()).collect();
    next.symbols.retain(|s| syms.contains(&s.name));
    next.footprints.retain(|f| fps.contains(&f.name));
    for s in &syms {
        if !next.symbols.iter().any(|d| d.name == *s) {
            if let Some(d) = sheet_symbol(project, s).or_else(|| lib.symbol(s)) {
                next.symbols.push(d);
            }
        }
    }
    for f in &fps {
        if !next.footprints.iter().any(|d| d.name == *f) {
            if let Some(d) = board_footprint(project, f).or_else(|| lib.footprint(f)) {
                next.footprints.push(d);
            }
        }
    }
    if current.is_none() && next == ProjectLibrary::default() {
        return None;
    }
    if current.as_ref() == Some(&next) {
        return None;
    }
    let id = super::projlib_ops::ensure_doc(ws, pi);
    if let Some(Document {
        kind: DocKind::Library(plib), ..
    }) = ws.projects[pi].docs.iter_mut().find(|d| d.id == id)
    {
        **plib = next;
    }
    Some(id)
}

/// The component a placed object is listed under; None for a power object or a footprint with no component.
pub fn component_of(project: &Project, p: Placed) -> Option<String> {
    match p {
        Placed::Part { doc, uid } => match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => s.parts.iter().find(|x| x.uid == uid).filter(|x| !s.is_power(x)).map(part_component),
            _ => None,
        },
        Placed::Footprint { doc, uid } => match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
            Some(DocKind::Pcb(b)) => {
                let parts = part_refs(project);
                b.footprints.iter().find(|f| f.uid == uid).and_then(|f| fp_component(f, &parts))
            }
            _ => None,
        },
    }
}

/// The placed objects of component `name` in `project`.
pub fn placed_of(project: &Project, name: &str) -> Vec<Placed> {
    let mut out = vec![];
    for d in &project.docs {
        match &d.kind {
            DocKind::Sheet(s) => {
                for p in &s.parts {
                    if !s.is_power(p) && part_component(p).eq_ignore_ascii_case(name) {
                        out.push(Placed::Part { doc: d.id, uid: p.uid });
                    }
                }
            }
            DocKind::Pcb(b) => {
                let parts = part_refs(project);
                for f in &b.footprints {
                    if fp_component(f, &parts).is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                        out.push(Placed::Footprint { doc: d.id, uid: f.uid });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Component comparison key: the fields that define what a component places (not its value, description or
/// footprint list, which differ per placed part).
fn comp_key(c: &LibComponent) -> u64 {
    fingerprint(&(&c.symbol, &c.params, &c.pin_map, &c.pin_swap, c.gate_swap, c.net_tie, &c.component_type))
}

fn sym_body(s: &SymbolDef) -> SymbolDef {
    let mut b = s.clone();
    b.pins.clear();
    b.graphics.clear();
    b
}

fn fp_body(f: &FootprintDef) -> FootprintDef {
    let mut b = f.clone();
    b.pads.clear();
    b.graphics.clear();
    b.bodies.clear();
    b.models.clear();
    b
}

/// What differs between two symbol definitions (`a` is the one being compared, `b` the library's).
pub fn diff_symbol(a: &SymbolDef, b: &SymbolDef) -> Vec<String> {
    let mut v = vec![];
    if a.pins != b.pins {
        v.push("symbol pins changed".to_string());
    }
    if a.graphics != b.graphics {
        v.push("symbol graphics changed".to_string());
    }
    if sym_body(a) != sym_body(b) {
        v.push("symbol settings changed".to_string());
    }
    v
}

/// What differs between two footprint definitions.
pub fn diff_footprint(a: &FootprintDef, b: &FootprintDef) -> Vec<String> {
    let mut v = vec![];
    if a.pads != b.pads {
        v.push("footprint pads changed".to_string());
    }
    if a.graphics != b.graphics || a.texts != b.texts {
        v.push("footprint graphics changed".to_string());
    }
    if a.bodies != b.bodies || norm_models(a).models != norm_models(b).models {
        v.push("3D model changed".to_string());
    }
    if fp_body(a) != fp_body(b) {
        v.push("footprint settings changed".to_string());
    }
    v
}

/// What differs between two component entries (`a` the project copy, `b` the library's).
pub fn diff_component(a: &LibComponent, b: &LibComponent) -> Vec<String> {
    let mut v = vec![];
    if a.symbol != b.symbol {
        v.push("symbol changed".to_string());
    }
    for (k, val) in &b.params {
        match a.params.iter().find(|(ak, _)| ak == k) {
            Some((_, av)) if av != val => v.push(format!("parameter {k} changed")),
            None => v.push(format!("parameter {k} added")),
            _ => {}
        }
    }
    for (k, _) in &a.params {
        if !b.params.iter().any(|(bk, _)| bk == k) {
            v.push(format!("parameter {k} removed"));
        }
    }
    if a.pin_map != b.pin_map {
        v.push("pin map changed".to_string());
    }
    if a.pin_swap != b.pin_swap || a.gate_swap != b.gate_swap {
        v.push("pin swap changed".to_string());
    }
    if a.net_tie != b.net_tie {
        v.push("net-tie changed".to_string());
    }
    if a.component_type != b.component_type {
        v.push("component type changed".to_string());
    }
    v
}

/// Task 2: the library status of component `name` of project `pi`, or None when the project does not use it.
pub fn status(ws: &Workspace, lib: &Library, pi: usize, name: &str) -> Option<CompStatus> {
    let project = ws.projects.get(pi)?;
    let placed = placed_of(project, name);
    let plib = lookup::project_library(project);
    let pc = plib.and_then(|p| p.components.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
    if placed.is_empty() && pc.is_none() {
        return None;
    }
    let mut designators: BTreeSet<String> = BTreeSet::new();
    let mut placed_footprints: Vec<(u64, String)> = vec![];
    for doc in &project.docs {
        match &doc.kind {
            DocKind::Sheet(s) => {
                for p in &s.parts {
                    if !s.is_power(p) && part_component(p).eq_ignore_ascii_case(name) && !p.designator.is_empty() {
                        designators.insert(p.designator.clone());
                    }
                }
            }
            DocKind::Pcb(b) => {
                let parts = part_refs(project);
                for f in &b.footprints {
                    if fp_component(f, &parts).is_some_and(|c| c.eq_ignore_ascii_case(name)) {
                        if !f.designator.is_empty() {
                            designators.insert(f.designator.clone());
                        }
                        placed_footprints.push((doc.id, f.footprint.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = CompStatus {
        name: name.to_string(),
        state: SyncState::UpToDate,
        changes: vec![],
        placed,
        designators: designators.into_iter().collect(),
    };
    let Some(lc) = lib.component(name) else {
        out.state = SyncState::NotInLibrary;
        return Some(out);
    };
    let Some(pc) = pc else {
        out.state = SyncState::LibraryNewer;
        out.changes.push("not in the project library".into());
        return Some(out);
    };

    let (mut proj_differs, mut placed_differs, mut placed_matches_proj) = (false, false, true);
    let (mut changes_proj, mut changes_placed): (Vec<String>, Vec<String>) = (vec![], vec![]);
    if comp_key(pc) != comp_key(lc) {
        proj_differs = true;
        changes_proj.extend(diff_component(pc, lc));
    }

    // The symbol: the library's, the project copy's and the sheets' definitions.
    if let Some(sym) = lc.symbol.as_deref() {
        if let Some(ls) = lib.symbol(sym) {
            let ps = plib.and_then(|p| p.symbols.iter().find(|s| s.name == sym));
            match ps {
                Some(ps) if fingerprint(ps) != fingerprint(&ls) => {
                    proj_differs = true;
                    changes_proj.extend(diff_symbol(ps, &ls));
                }
                Some(_) => {}
                None => {
                    proj_differs = true;
                    changes_proj.push(format!("symbol {sym} not in the project library"));
                }
            }
            for doc in &project.docs {
                let DocKind::Sheet(s) = &doc.kind else { continue };
                for p in &s.parts {
                    if s.is_power(p) || !part_component(p).eq_ignore_ascii_case(name) {
                        continue;
                    }
                    let Some(d) = s.symbols.get(&p.symbol) else {
                        placed_differs = true;
                        changes_placed.push(format!("symbol {} missing on the sheet", p.symbol));
                        continue;
                    };
                    if fingerprint(d) != fingerprint(&ls) {
                        placed_differs = true;
                        changes_placed.extend(diff_symbol(d, &ls));
                    }
                    if ps.is_some_and(|ps| fingerprint(ps) != fingerprint(d)) {
                        placed_matches_proj = false;
                    }
                }
            }
        }
    }

    // The footprints: the ones the project copy lists and the ones placed on the board.
    let mut names: BTreeSet<String> = pc.footprints.iter().cloned().collect();
    names.extend(placed_footprints.iter().map(|(_, f)| f.clone()));
    for n in &names {
        let Some(lf) = lib.footprint(n) else { continue };
        let pf = plib.and_then(|p| p.footprints.iter().find(|f| f.name == *n));
        match pf {
            Some(pf) if fp_print(pf) != fp_print(&lf) => {
                proj_differs = true;
                changes_proj.extend(diff_footprint(pf, &lf));
            }
            Some(_) => {}
            None => {
                proj_differs = true;
                changes_proj.push(format!("footprint {n} not in the project library"));
            }
        }
        for (doc_id, _) in placed_footprints.iter().filter(|(_, f)| f == n) {
            let board = project.docs.iter().find_map(|d| match &d.kind {
                DocKind::Pcb(b) if d.id == *doc_id => b.fp_defs.get(n),
                _ => None,
            });
            let Some(d) = board else {
                placed_differs = true;
                changes_placed.push(format!("footprint {n} missing on the board"));
                continue;
            };
            if fp_print(d) != fp_print(&lf) {
                placed_differs = true;
                changes_placed.extend(diff_footprint(d, &lf));
            }
            if pf.is_some_and(|pf| fp_print(pf) != fp_print(d)) {
                placed_matches_proj = false;
            }
        }
    }

    out.state = match (proj_differs, placed_differs) {
        (false, false) => SyncState::UpToDate,
        (false, true) => {
            out.changes = dedup(changes_placed);
            SyncState::LibraryNewer
        }
        (true, false) => {
            out.changes = dedup(changes_proj);
            SyncState::LocalEdits
        }
        (true, true) if placed_matches_proj => {
            out.changes = dedup(changes_proj);
            SyncState::LibraryNewer
        }
        (true, true) => {
            out.changes = dedup(changes_proj);
            SyncState::LocalEdits
        }
    };
    Some(out)
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|s| seen.insert(s.clone())).collect()
}

/// The status of every component the project uses, except the ones the library does not have.
pub fn all_statuses(ws: &Workspace, lib: &Library, pi: usize) -> Vec<CompStatus> {
    let Some(project) = ws.projects.get(pi) else { return vec![] };
    let mut names: Vec<String> = used_components(project).into_iter().map(|c| c.name).collect();
    if let Some(p) = lookup::project_library(project) {
        for c in &p.components {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&c.name)) {
                names.push(c.name.clone());
            }
        }
    }
    names.iter().filter_map(|n| status(ws, lib, pi, n)).collect()
}

/// Task 2: copies the library's version of every component the `placed` objects use into the project library,
/// and into the placed objects and their counterparts. Parts get the library's symbol and parameters (merged by
/// name); footprints get the library's definition, keeping the pad nets that still have a pad. The caller pushes
/// `before` onto each document's undo history.
pub fn update(ws: &mut Workspace, pi: usize, lib: &Library, placed: &[Placed]) -> Result<UpdateReport, String> {
    let project = ws.projects.get(pi).ok_or("No such project")?;
    let mut part_uids: HashSet<u64> = HashSet::new();
    let mut fp_uids: HashSet<u64> = HashSet::new();
    for p in placed {
        match p {
            Placed::Part { uid, .. } => {
                part_uids.insert(*uid);
            }
            Placed::Footprint { uid, .. } => {
                fp_uids.insert(*uid);
            }
        }
    }
    // Counterparts: a part with its board footprint(s), in both directions.
    let parts = part_refs(project);
    let links: Vec<(u64, u64)> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Pcb(b) => Some(
                b.footprints
                    .iter()
                    .filter_map(|f| counterpart(f, &parts).map(|p| (p.uid, f.uid)))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    for (sch, fp) in links {
        if part_uids.contains(&sch) || fp_uids.contains(&fp) {
            part_uids.insert(sch);
            fp_uids.insert(fp);
        }
    }
    // The components the touched objects use.
    let mut comps: Vec<String> = vec![];
    for doc in &project.docs {
        match &doc.kind {
            DocKind::Sheet(s) => {
                for p in s.parts.iter().filter(|p| part_uids.contains(&p.uid)) {
                    push_unique(&mut comps, part_component(p));
                }
            }
            DocKind::Pcb(b) => {
                for f in b.footprints.iter().filter(|f| fp_uids.contains(&f.uid)) {
                    if let Some(c) = fp_component(f, &parts) {
                        push_unique(&mut comps, c);
                    }
                }
            }
            _ => {}
        }
    }
    // A component is one library item: every placed instance of its components is updated, not only the ones named.
    for doc in &project.docs {
        match &doc.kind {
            DocKind::Sheet(s) => {
                for p in s.parts.iter().filter(|p| !s.is_power(p)) {
                    if comps.iter().any(|c| c.eq_ignore_ascii_case(&part_component(p))) {
                        part_uids.insert(p.uid);
                    }
                }
            }
            DocKind::Pcb(b) => {
                for f in &b.footprints {
                    if fp_component(f, &parts).is_some_and(|c| comps.iter().any(|x| x.eq_ignore_ascii_case(&c))) {
                        fp_uids.insert(f.uid);
                    }
                }
            }
            _ => {}
        }
    }
    if comps.is_empty() {
        return Err("Nothing to update: the selected objects use no library component".into());
    }

    // Project copies first: the library's component, symbol and footprints replace the copies.
    let mut copy = ProjectLibrary::default();
    let mut report = UpdateReport::default();
    for name in &comps {
        let Some(lc) = lib.component(name).cloned() else { continue };
        if let Some(s) = lc.symbol.as_deref().and_then(|s| lib.symbol(s)) {
            copy.symbols.push(s);
        }
        let mut fnames: Vec<String> = lc.footprints.clone();
        for doc in &project.docs {
            if let DocKind::Pcb(b) = &doc.kind {
                for f in b
                    .footprints
                    .iter()
                    .filter(|f| fp_component(f, &parts).is_some_and(|c| c.eq_ignore_ascii_case(name)))
                {
                    push_unique(&mut fnames, f.footprint.clone());
                }
            }
        }
        for n in &fnames {
            if let Some(f) = lib.footprint(n) {
                copy.footprints.push(f);
            }
        }
        copy.components.push(lc);
        report.components += 1;
    }
    let id = super::projlib_ops::ensure_doc(ws, pi);
    if let Some(Document {
        kind: DocKind::Library(plib), ..
    }) = ws.projects[pi].docs.iter_mut().find(|d| d.id == id)
    {
        for c in copy.components {
            match plib.components.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&c.name)) {
                Some(x) => *x = c,
                None => plib.components.push(c),
            }
        }
        for s in copy.symbols {
            match plib.symbols.iter_mut().find(|x| x.name == s.name) {
                Some(x) => *x = s,
                None => plib.symbols.push(s),
            }
        }
        for f in copy.footprints {
            match plib.footprints.iter_mut().find(|x| x.name == f.name) {
                Some(x) => *x = f,
                None => plib.footprints.push(f),
            }
        }
    }

    // The placed objects. Each touched document is saved (for undo) before it changes. The shell is the project
    // without its documents: the netlist of one sheet is read from it (`swap_symbol`).
    let shell = Project {
        docs: vec![],
        ..ws.projects[pi].clone()
    };
    let mut taken: HashSet<String> = HashSet::new();
    for doc in ws.projects[pi].docs.iter_mut() {
        let id = doc.id;
        match &mut doc.kind {
            DocKind::Sheet(s) => {
                if !s.parts.iter().any(|p| part_uids.contains(&p.uid)) {
                    continue;
                }
                report.before.push((id, DocKind::Sheet(s.clone())));
                let idxs: Vec<usize> = (0..s.parts.len()).filter(|&i| part_uids.contains(&s.parts[i].uid)).collect();
                for i in idxs {
                    let name = part_component(&s.parts[i]);
                    // A library symbol with another name than the part's: the part takes it with its pins joined again
                    // (`swap_symbol`). When no swap works, the part keeps its symbol and the list says so.
                    let mut swapped = false;
                    if let Some(lc) = lib.component(&name) {
                        if let Some(sym) = lc.symbol.as_deref() {
                            if s.parts[i].symbol != sym {
                                if let Some(def) = lib.symbol(sym) {
                                    let r = swap_symbol(s, i, id, &def, &lc.pin_map, (false, false), &shell, lib, &mut taken);
                                    swapped = r.swapped;
                                    if !r.swapped {
                                        let text = format!("{}: {}", s.parts[i].designator, r.reason.unwrap_or_default());
                                        report.kept_symbol.push((id, text));
                                    }
                                }
                            }
                        }
                    }
                    if !swapped {
                        if let Some(sd) = lib.symbol(&s.parts[i].symbol) {
                            let key = s.parts[i].symbol.clone();
                            s.symbols.insert(key, sd);
                        }
                    }
                    if let Some(lc) = lib.component(&name) {
                        let p = &mut s.parts[i];
                        for (k, v) in &lc.params {
                            match p.params.iter_mut().find(|(pk, _)| pk == k) {
                                Some(e) => e.1 = v.clone(),
                                None => p.params.push((k.clone(), v.clone())),
                            }
                        }
                    }
                    report.parts += 1;
                }
            }
            DocKind::Pcb(b) => {
                if !b.footprints.iter().any(|f| fp_uids.contains(&f.uid)) {
                    continue;
                }
                report.before.push((id, DocKind::Pcb(b.clone())));
                let defs = &mut b.fp_defs;
                for f in b.footprints.iter_mut().filter(|f| fp_uids.contains(&f.uid)) {
                    if let Some(def) = lib.footprint(&f.footprint) {
                        f.pad_nets.retain(|(pad, _)| def.pads.iter().any(|p| p.number == *pad));
                        defs.insert(f.footprint.clone(), def);
                    }
                    report.footprints += 1;
                }
            }
            _ => {}
        }
    }
    Ok(report)
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !v.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
        v.push(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_ops::{footprints_of_project, symbols_of_project};
    use crate::model::{demo_workspace, PadDef, Sheet};
    use crate::project::projlib_ops::{self, LibHistory};

    fn demo_index(ws: &Workspace) -> usize {
        ws.projects.iter().position(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    /// The system library of the test: the demo project's own definitions (so the copies start equal to it).
    fn lib_of(ws: &Workspace, pi: usize) -> Library {
        let p = &ws.projects[pi];
        Library::in_memory(components_of_project(p), symbols_of_project(p), footprints_of_project(p), vec![])
    }

    /// A system library with nothing in it: the copies come from the documents only.
    fn no_lib() -> Library {
        Library::in_memory(vec![], vec![], vec![], vec![])
    }

    #[test]
    fn an_unedited_copy_made_from_the_sheet_is_replaced_by_the_library_entry() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        // The library knows more than the sheet: a component type.
        let mut lib = lib_of(&ws, pi);
        let name = plib(&ws, pi).components[0].name.clone();
        let mut entry = lib.component(&name).unwrap().clone();
        entry.component_type = "IC".into();
        lib = Library::in_memory(vec![entry], vec![], vec![], vec![]);
        assert!(sync_project(&mut ws, pi, &lib).is_some(), "the stub copy is replaced");
        assert_eq!(plib(&ws, pi).components.iter().find(|c| c.name == name).unwrap().component_type, "IC");
        // A copy edited in the project stays as it is.
        let mut edited = lib.component(&name).unwrap().clone();
        edited.component_type = "Other".into();
        let lib2 = Library::in_memory(vec![edited], vec![], vec![], vec![]);
        assert_eq!(sync_project(&mut ws, pi, &lib2), None);
        assert_eq!(plib(&ws, pi).components.iter().find(|c| c.name == name).unwrap().component_type, "IC");
    }

    #[test]
    fn the_models_folder_of_a_reference_is_not_a_change() {
        let mut a = FootprintDef::default();
        a.models.push(crate::model::ModelRef {
            path: "${LIB}/3D Models/C_0603.stp".into(),
            offset: [crate::units::Nm::ZERO; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        let mut b = a.clone();
        b.models[0].path = "${KIPRJMOD}/Libs/3D Models/C_0603.stp".into();
        assert_eq!(fp_print(&a), fp_print(&b));
        assert!(diff_footprint(&a, &b).is_empty());
        b.models[0].path = "${KIPRJMOD}/Libs/3D Models/C_0805.stp".into();
        assert_ne!(fp_print(&a), fp_print(&b));
    }

    fn plib(ws: &Workspace, pi: usize) -> ProjectLibrary {
        lookup::project_library(&ws.projects[pi]).cloned().unwrap_or_default()
    }

    fn sheet_mut(ws: &mut Workspace, pi: usize) -> &mut Sheet {
        ws.projects[pi]
            .docs
            .iter_mut()
            .find_map(|d| match &mut d.kind {
                DocKind::Sheet(s) => Some(&mut **s),
                _ => None,
            })
            .unwrap()
    }

    fn board_mut(ws: &mut Workspace, pi: usize) -> &mut crate::model::Pcb {
        ws.projects[pi]
            .docs
            .iter_mut()
            .find_map(|d| match &mut d.kind {
                DocKind::Pcb(b) => Some(&mut **b),
                _ => None,
            })
            .unwrap()
    }

    fn fresh() -> (Workspace, usize) {
        let mut ws = demo_workspace();
        ws.assign_uids();
        let pi = demo_index(&ws);
        (ws, pi)
    }

    #[test]
    fn placing_creates_the_project_library_and_its_entries() {
        let (mut ws, pi) = fresh();
        // A project of the demo board without its library, then the sync creates it.
        ws.projects[pi].docs.retain(|d| !matches!(d.kind, DocKind::Library(_)));
        assert!(lookup::project_library(&ws.projects[pi]).is_none());
        let id = sync_project(&mut ws, pi, &no_lib()).expect("the library is created");
        let p = plib(&ws, pi);
        assert_eq!(p.components.len(), 6, "{:?}", p.components.iter().map(|c| &c.name).collect::<Vec<_>>());
        // Four symbols and four footprints back the six components (the power ports are not components).
        assert_eq!(p.symbols.len(), 4);
        assert_eq!(p.footprints.len(), 4);
        assert!(ws.projects[pi].docs.iter().any(|d| d.id == id && matches!(d.kind, DocKind::Library(_))));
        // Nothing changes on the next run.
        assert_eq!(sync_project(&mut ws, pi, &no_lib()), None);
    }

    #[test]
    fn removing_the_last_use_removes_the_entry() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        assert!(plib(&ws, pi).components.iter().any(|c| c.name == "Diode_LED"));
        let s = sheet_mut(&mut ws, pi);
        s.parts.retain(|p| p.symbol != "Diode");
        let before = s.parts.len();
        assert!(before > 0);
        assert!(sync_project(&mut ws, pi, &no_lib()).is_some());
        let p = plib(&ws, pi);
        assert!(
            !p.components.iter().any(|c| c.name == "Diode_LED"),
            "{:?}",
            p.components.iter().map(|c| &c.name).collect::<Vec<_>>()
        );
        assert!(!p.footprints.iter().any(|f| f.name == "LED-0805"), "its footprint goes with it");
    }

    #[test]
    fn local_edit_is_kept_while_the_component_is_used() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let lib = Library::in_memory(vec![], vec![], vec![], vec![]);
        let mut hist = LibHistory::default();
        // The user edits the project copy of the footprint RES-0603 and of the component Resistor_10k.
        projlib_ops::edit(&mut ws, pi, &mut hist, |p| {
            p.footprints.iter_mut().find(|f| f.name == "RES-0603").unwrap().description = "my edit".into();
            p.components
                .iter_mut()
                .find(|c| c.name == "Resistor_10k")
                .unwrap()
                .params
                .push(("Note".into(), "kept".into()));
            Ok(())
        })
        .unwrap();
        let _ = lib;
        // Another part changes; the sync runs again.
        sync_project(&mut ws, pi, &no_lib());
        let p = plib(&ws, pi);
        assert_eq!(p.footprints.iter().find(|f| f.name == "RES-0603").unwrap().description, "my edit");
        assert!(p
            .components
            .iter()
            .find(|c| c.name == "Resistor_10k")
            .unwrap()
            .params
            .iter()
            .any(|(k, _)| k == "Note"));
    }

    #[test]
    fn two_sheets_using_one_component_give_one_entry() {
        let (mut ws, pi) = fresh();
        let copy = ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).unwrap().clone();
        let id = ws.next_id;
        ws.next_id += 1;
        ws.projects[pi].docs.push(Document { id, ..copy });
        ws.assign_uids();
        sync_project(&mut ws, pi, &no_lib());
        let p = plib(&ws, pi);
        assert_eq!(p.components.len(), 6);
        let n = p.components.iter().filter(|c| c.name == "Resistor_10k").count();
        assert_eq!(n, 1);
    }

    #[test]
    fn status_up_to_date_when_all_copies_agree() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let lib = lib_of(&ws, pi);
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::UpToDate, "{:?}", st.changes);
        assert!(!st.placed.is_empty());
        assert!(st.designators.contains(&"R1".to_string()) || !st.designators.is_empty());
        assert_eq!(status(&ws, &lib, pi, "No such part"), None);
    }

    #[test]
    fn status_library_newer_then_update_keeps_designator_and_position() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let mut lib = lib_of(&ws, pi);
        // The system library's RES-0603 gets a new pad.
        {
            let f = lib.footprints.iter_mut().find(|f| f.name == "RES-0603").unwrap();
            let mut extra: PadDef = f.pads[0].clone();
            extra.number = "9".into();
            f.pads.push(extra);
        }
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::LibraryNewer, "{:?}", st.changes);
        assert!(st.changes.iter().any(|c| c.contains("pads")), "{:?}", st.changes);

        // The placed footprint R1 (a RES-0603) before the update.
        let (r1_pos, r1_des, r1_uid) = {
            let b = board_mut(&mut ws, pi);
            let f = b.footprints.iter().find(|f| f.designator == "R1").unwrap();
            (f.pos, f.designator.clone(), f.uid)
        };
        let placed: Vec<Placed> = st.placed.clone();
        let rep = update(&mut ws, pi, &lib, &placed).unwrap();
        assert!(rep.footprints > 0 && rep.parts > 0);
        assert!(!rep.before.is_empty());
        let b = board_mut(&mut ws, pi);
        let f = b.footprints.iter().find(|f| f.uid == r1_uid).unwrap();
        assert_eq!(f.pos, r1_pos);
        assert_eq!(f.designator, r1_des);
        assert_eq!(b.fp_defs["RES-0603"].pads.len(), lib.footprint("RES-0603").unwrap().pads.len());
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::UpToDate, "{:?}", st.changes);
        assert_eq!(
            plib(&ws, pi).footprints.iter().find(|f| f.name == "RES-0603").unwrap().pads.len(),
            lib.footprint("RES-0603").unwrap().pads.len()
        );
    }

    #[test]
    fn update_reaches_the_schematic_symbol_through_the_link() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let mut lib = lib_of(&ws, pi);
        lib.symbols.iter_mut().find(|s| s.name == "Resistor").unwrap().description = "new text".into();
        // Only the board footprint of R2 is the starting object: its counterpart part is updated too.
        let uid = {
            let b = board_mut(&mut ws, pi);
            b.footprints.iter().find(|f| f.designator == "R2").unwrap().uid
        };
        let st_before = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st_before.state, SyncState::LibraryNewer);
        update(&mut ws, pi, &lib, &[Placed::Footprint { doc: 0, uid }]).unwrap();
        let s = sheet_mut(&mut ws, pi);
        assert_eq!(s.symbols["Resistor"].description, "new text");
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::UpToDate, "{:?}", st.changes);
    }

    #[test]
    fn local_edit_is_detected_and_listed() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let lib = lib_of(&ws, pi);
        let mut hist = LibHistory::default();
        projlib_ops::edit(&mut ws, pi, &mut hist, |p| {
            p.footprints.iter_mut().find(|f| f.name == "RES-0603").unwrap().pads.clear();
            Ok(())
        })
        .unwrap();
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::LocalEdits, "{:?}", st.changes);
        assert!(st.changes.iter().any(|c| c.contains("pads")));
    }

    #[test]
    fn parameter_change_is_named_in_the_hover_text() {
        let a = LibComponent {
            params: vec![("Value".into(), "10k".into())],
            ..lib_comp("X")
        };
        let b = LibComponent {
            params: vec![("Value".into(), "22k".into()), ("Tol".into(), "1%".into())],
            ..lib_comp("X")
        };
        assert_eq!(diff_component(&a, &b), vec!["parameter Value changed", "parameter Tol added"]);
        assert_ne!(comp_key(&a), comp_key(&b));
    }

    fn lib_comp(name: &str) -> LibComponent {
        LibComponent {
            links: Vec::new(),
            name: name.into(),
            description: String::new(),
            symbol: None,
            footprints: vec![],
            pin_map: vec![],
            value: String::new(),
            params: vec![],
            net_tie: false,
            pin_swap: vec![],
            gate_swap: false,
            component_type: String::new(),
            pin_maps: vec![],
            alt_symbols: vec![],
            symbol_alt: 0,
            buy_links: vec![],
        }
    }

    /// The schematic part with designator `des` of project `pi`.
    fn part_of(ws: &Workspace, pi: usize, des: &str) -> Placed {
        for d in &ws.projects[pi].docs {
            if let DocKind::Sheet(s) = &d.kind {
                if let Some(p) = s.parts.iter().find(|p| p.designator == des) {
                    return Placed::Part { doc: d.id, uid: p.uid };
                }
            }
        }
        panic!("no part {des}");
    }

    fn widen_res_footprint(lib: &mut Library) {
        let f = lib.footprints.iter_mut().find(|f| f.name == "RES-0603").unwrap();
        let mut extra: PadDef = f.pads[0].clone();
        extra.number = "9".into();
        f.pads.push(extra);
    }

    #[test]
    fn one_instance_updates_every_instance_of_the_component() {
        let (mut ws, pi) = fresh();
        {
            // R2 is a second instance of Resistor_10k, with a parameter of its own.
            let s = sheet_mut(&mut ws, pi);
            let r2 = s.parts.iter_mut().find(|p| p.designator == "R2").unwrap();
            r2.component = "Resistor_10k".into();
            r2.params.push(("Note".into(), "mine".into()));
        }
        sync_project(&mut ws, pi, &no_lib());
        let mut lib = lib_of(&ws, pi);
        widen_res_footprint(&mut lib);
        lib.items
            .iter_mut()
            .find(|c| c.name == "Resistor_10k")
            .unwrap()
            .params
            .push(("Tol".into(), "1%".into()));
        let st = status(&ws, &lib, pi, "Resistor_10k").unwrap();
        assert_eq!(st.state, SyncState::LibraryNewer, "{:?}", st.changes);
        let r2_before = board_mut(&mut ws, pi).footprints.iter().find(|f| f.designator == "R2").unwrap().clone();

        // The row of R1 alone (one instance) covers the whole component.
        let row = row_for(&ws, &lib, pi, &[part_of(&ws, pi, "R1")]).unwrap();
        assert_eq!((row.components, row.state), (1, SyncState::LibraryNewer));
        assert_eq!(row.placed.len(), 4, "two parts and two footprints: {:?}", row.placed);
        let r1 = part_of(&ws, pi, "R1");
        let rep = update(&mut ws, pi, &lib, &[r1]).unwrap();
        assert_eq!((rep.parts, rep.footprints), (2, 2));

        let lib_pads = lib.footprint("RES-0603").unwrap().pads.len();
        let b = board_mut(&mut ws, pi);
        for des in ["R1", "R2"] {
            let f = b.footprints.iter().find(|f| f.designator == des).unwrap();
            assert_eq!(f.footprint, "RES-0603");
            assert_eq!(b.fp_defs["RES-0603"].pads.len(), lib_pads);
        }
        let r2_after = b.footprints.iter().find(|f| f.designator == "R2").unwrap();
        assert_eq!(
            (r2_after.pos, r2_after.rot_deg, r2_after.uid),
            (r2_before.pos, r2_before.rot_deg, r2_before.uid)
        );
        let s = sheet_mut(&mut ws, pi);
        let r2 = s.parts.iter().find(|p| p.designator == "R2").unwrap();
        assert!(r2.params.contains(&("Tol".into(), "1%".into())), "library parameter added: {:?}", r2.params);
        assert!(r2.params.contains(&("Note".into(), "mine".into())), "user-only parameter kept: {:?}", r2.params);
        assert_eq!(status(&ws, &lib, pi, "Resistor_10k").unwrap().state, SyncState::UpToDate);
    }

    #[test]
    fn multi_selection_updates_each_component_and_shows_the_worst_state() {
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let mut lib = lib_of(&ws, pi);
        widen_res_footprint(&mut lib);
        {
            let f = lib.footprints.iter_mut().find(|f| f.name == "CAP-0603").unwrap();
            let mut extra: PadDef = f.pads[0].clone();
            extra.number = "9".into();
            f.pads.push(extra);
        }
        let sel = [part_of(&ws, pi, "R1"), part_of(&ws, pi, "C1")];
        let row = row_for(&ws, &lib, pi, &sel).unwrap();
        assert_eq!(row.components, 2);
        assert_eq!(row.state, SyncState::LibraryNewer);
        assert!(row.name.contains("Resistor_10k") && row.name.contains("Capacitor_100n"), "{}", row.name);
        // An up-to-date component next to a newer one: the row shows the worst state.
        let mixed = row_for(&ws, &lib, pi, &[part_of(&ws, pi, "R1"), part_of(&ws, pi, "U1")]).unwrap();
        assert_eq!((mixed.components, mixed.state), (2, SyncState::LibraryNewer));

        update(&mut ws, pi, &lib, &row.placed).unwrap();
        for n in ["Resistor_10k", "Capacitor_100n"] {
            assert_eq!(status(&ws, &lib, pi, n).unwrap().state, SyncState::UpToDate, "{n}");
        }
    }

    #[test]
    fn update_swaps_to_the_library_symbol_name_when_the_pins_are_the_same() {
        // The part uses a symbol with another name than its component's symbol (the same pins): the update gives the
        // part the component's symbol, and the status is up to date afterwards.
        let (mut ws, pi) = fresh();
        sync_project(&mut ws, pi, &no_lib());
        let mut lib = lib_of(&ws, pi);
        let lc_name = "Resistor_10k";
        let sym_name = lib.component(lc_name).unwrap().symbol.clone().unwrap();
        // The part keeps an older copy of the symbol under another name; the library's symbol has changed since.
        let mut alt = lib.symbol(&sym_name).unwrap();
        alt.name = "myResistor:R_10k".into();
        lib.symbols.iter_mut().find(|s| s.name == sym_name).unwrap().description = "Ceramic capacitor, revised".into();
        let idx = {
            let s = sheet_mut(&mut ws, pi);
            let idx = s.parts.iter().position(|p| part_component(p) == lc_name).unwrap();
            // The component is named explicitly: without one, a part's component is its symbol and value.
            s.parts[idx].component = lc_name.into();
            s.parts[idx].symbol = alt.name.clone();
            s.symbols.insert(alt.name.clone(), alt.clone());
            idx
        };
        let st = status(&ws, &lib, pi, lc_name).unwrap();
        assert_ne!(st.state, SyncState::UpToDate, "{:?}", st.changes);
        let rep = update(&mut ws, pi, &lib, &st.placed).unwrap();
        assert!(rep.kept_symbol.is_empty(), "{:?}", rep.kept_symbol);
        assert_eq!(sheet_mut(&mut ws, pi).parts[idx].symbol, sym_name);
        let st = status(&ws, &lib, pi, lc_name).unwrap();
        assert_eq!(st.state, SyncState::UpToDate, "{:?}", st.changes);
    }

    #[test]
    fn fingerprint_sees_every_field() {
        let f = crate::model::builtin_footprint("RES-0603").unwrap();
        assert_eq!(fingerprint(&f), fingerprint(&f.clone()));
        let mut g = f.clone();
        g.description = "x".into();
        assert_ne!(fingerprint(&f), fingerprint(&g));
    }
}
