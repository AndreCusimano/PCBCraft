//! Annotation: designators by position across all sheets of a project, with order options,
//! keeping or resetting existing numbers, and the list of changes for back-annotation to the board.
//!
//! Units: a part is numbered on its own, except the parts of one multi-part component (same symbol
//! and designator, `part > 0`, on the same sheet), which share one designator. Power symbols and
//! parts without a symbol definition are never numbered.
//!
//! Positions are world coordinates (y grows downward, so "top" is the smaller y). They are binned in
//! rows and columns of 10 units (100 mil) so that parts a little off a line still count as on it.

use crate::library::Library;
use crate::model::{DocKind, Pcb, Project};
use crate::netlist;
use crate::netlist::eco::{self, EcoChange};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AnnotateOrder {
    /// Columns left to right; inside a column top to bottom.
    #[default]
    DownThenAcross,
    /// Columns left to right; inside a column bottom to top.
    UpThenAcross,
    /// Rows top to bottom; inside a row left to right.
    AcrossThenDown,
    /// Rows bottom to top; inside a row left to right.
    AcrossThenUp,
}

impl AnnotateOrder {
    /// The name used by the MCP tool ("down_then_across", ...).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "down_then_across" => Some(Self::DownThenAcross),
            "up_then_across" => Some(Self::UpThenAcross),
            "across_then_down" => Some(Self::AcrossThenDown),
            "across_then_up" => Some(Self::AcrossThenUp),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::DownThenAcross => "down_then_across",
            Self::UpThenAcross => "up_then_across",
            Self::AcrossThenDown => "across_then_down",
            Self::AcrossThenUp => "across_then_up",
        }
    }
}

/// One numbered thing: a single part, or the parts of one multi-part component.
struct Unit {
    /// Part uids of the unit (never 0: parts without a uid cannot be addressed).
    uids: Vec<u64>,
    prefix: String,
    designator: String,
    pos: [f32; 2],
}

/// Units of every sheet, sheets in document order, and within a sheet sorted by `order`.
fn units(project: &Project, order: AnnotateOrder) -> Vec<Unit> {
    // The uids of every part of each multi-part group (`sheet::multipart`), over all sheets: a group is one unit
    // wherever its parts are, and it is numbered where its first part is.
    let mut group_uids: HashMap<u64, Vec<u64>> = HashMap::new();
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for p in sheet.parts.iter().filter(|p| p.group != 0 && p.uid != 0) {
            group_uids.entry(p.group).or_default().push(p.uid);
        }
    }
    let mut out = vec![];
    let mut emitted: HashSet<u64> = HashSet::new();
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        let mut here: Vec<Unit> = vec![];
        let mut multi: HashMap<(String, String), usize> = HashMap::new();
        for p in &sheet.parts {
            if p.uid == 0 {
                continue;
            }
            let Some(def) = sheet.symbol_of(p) else { continue };
            if def.power.is_some() {
                continue;
            }
            if p.group != 0 {
                if emitted.insert(p.group) {
                    let uids = group_uids.get(&p.group).cloned().unwrap_or_else(|| vec![p.uid]);
                    here.push(Unit {
                        uids,
                        prefix: def.prefix.clone(),
                        designator: p.designator.clone(),
                        pos: p.pos,
                    });
                }
                continue;
            }
            if p.part > 0 && !p.designator.is_empty() {
                let key = (p.symbol.clone(), p.designator.clone());
                if let Some(&i) = multi.get(&key) {
                    here[i].uids.push(p.uid);
                    continue;
                }
                multi.insert(key, here.len());
            }
            here.push(Unit {
                uids: vec![p.uid],
                prefix: def.prefix.clone(),
                designator: p.designator.clone(),
                pos: p.pos,
            });
        }
        here.sort_by(|a, b| {
            let (ka, kb) = (sort_key(order, a), sort_key(order, b));
            ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal)
        });
        out.extend(here);
    }
    out
}

/// The sort key of a unit: bins first (in the order's direction), then exact position.
fn sort_key(order: AnnotateOrder, u: &Unit) -> (i64, i64, f32, f32, u64) {
    let (x, y) = (u.pos[0], u.pos[1]);
    let col = (x / 10.0).floor() as i64;
    let row = (y / 10.0).floor() as i64;
    let uid = u.uids.first().copied().unwrap_or(0);
    match order {
        AnnotateOrder::DownThenAcross => (col, row, y, x, uid),
        AnnotateOrder::UpThenAcross => (col, -row, -y, x, uid),
        AnnotateOrder::AcrossThenDown => (row, col, x, y, uid),
        AnnotateOrder::AcrossThenUp => (-row, col, -y, x, uid),
    }
}

/// The number of a designator that is exactly `prefix` + a positive number ("R12" for "R"), if it is.
fn number_of(designator: &str, prefix: &str) -> Option<u32> {
    let digits = designator.strip_prefix(prefix)?;
    let n: u32 = digits.parse().ok()?;
    (n > 0 && format!("{prefix}{n}") == designator).then_some(n)
}

/// Returns (part uid, old designator, new designator) for every part whose designator changes.
/// Numbers run 1.. per prefix and continue across sheets (document order). With `keep_existing`,
/// a unit whose designator is a valid number of its prefix and is unique in the project keeps it,
/// and new numbers skip the numbers in use. Duplicates and "R?" always get new numbers.
pub fn plan(project: &Project, order: AnnotateOrder, keep_existing: bool) -> Vec<(u64, String, String)> {
    let units = units(project, order);
    let mut keep = vec![false; units.len()];
    let mut used: HashSet<(String, u32)> = HashSet::new();
    if keep_existing {
        let mut count: HashMap<(String, u32), usize> = HashMap::new();
        let keys: Vec<Option<(String, u32)>> = units
            .iter()
            .map(|u| number_of(&u.designator, &u.prefix).map(|n| (u.prefix.clone(), n)))
            .collect();
        for k in keys.iter().flatten() {
            *count.entry(k.clone()).or_default() += 1;
        }
        for (i, k) in keys.into_iter().enumerate() {
            if let Some(k) = k.filter(|k| count[k] == 1) {
                used.insert(k);
                keep[i] = true;
            }
        }
    }
    let mut next: HashMap<String, u32> = HashMap::new();
    let mut out = vec![];
    for (i, u) in units.iter().enumerate() {
        if keep[i] {
            continue;
        }
        let n = next.entry(u.prefix.clone()).or_insert(1);
        while used.contains(&(u.prefix.clone(), *n)) {
            *n += 1;
        }
        let new = format!("{}{}", u.prefix, n);
        used.insert((u.prefix.clone(), *n));
        *n += 1;
        if new != u.designator {
            for &uid in &u.uids {
                out.push((uid, u.designator.clone(), new.clone()));
            }
        }
    }
    out
}

/// Applies a plan to the project's sheets. Power symbols are never changed. Returns the number of
/// parts whose designator changed. Undo is the caller's business (see `WorkbenchApp`).
pub fn apply(project: &mut Project, plan: &[(u64, String, String)]) -> usize {
    let new_of: HashMap<u64, &str> = plan.iter().filter(|(u, _, _)| *u != 0).map(|(u, _, n)| (*u, n.as_str())).collect();
    let mut changed = 0;
    for doc in project.docs.iter_mut() {
        let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
        let power: Vec<bool> = sheet.parts.iter().map(|p| sheet.is_power(p)).collect();
        for (p, is_power) in sheet.parts.iter_mut().zip(power) {
            let Some(new) = new_of.get(&p.uid) else { continue };
            if !is_power && p.designator != *new {
                p.designator = new.to_string();
                changed += 1;
            }
        }
    }
    changed
}

/// Gives each duplicated designator's later occurrences the prefix + "?", then numbers every part
/// that has no valid unique designator (plan with keep_existing). Returns (part uid, designator
/// before, designator after) for every part whose designator changed.
pub fn reset_duplicates(project: &mut Project) -> Vec<(u64, String, String)> {
    let before = designators(project);
    let mut seen: HashSet<String> = HashSet::new();
    let mut renames: Vec<(u64, String, String)> = vec![];
    for u in units(project, AnnotateOrder::DownThenAcross) {
        if !seen.insert(u.designator.clone()) {
            for uid in u.uids {
                renames.push((uid, u.designator.clone(), format!("{}?", u.prefix)));
            }
        }
    }
    apply(project, &renames);
    let fix = plan(project, AnnotateOrder::DownThenAcross, true);
    apply(project, &fix);
    let after: HashMap<u64, String> = designators(project).into_iter().collect();
    before
        .into_iter()
        .filter_map(|(uid, old)| {
            let new = after.get(&uid)?;
            (*new != old).then(|| (uid, old, new.clone()))
        })
        .collect()
}

/// Designator of every non-power part with a uid, in the project.
fn designators(project: &Project) -> Vec<(u64, String)> {
    let mut out = vec![];
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for p in sheet.parts.iter().filter(|p| p.uid != 0 && !sheet.is_power(p)) {
            out.push((p.uid, p.designator.clone()));
        }
    }
    out
}

/// Annotates a project: plan and apply, then (with `update_board`) back-annotates the linked board
/// footprints. Returns the part changes and the number of footprints renamed. Used by Tools > Annotate
/// and the `annotate` tool; undo is the caller's business.
pub fn run(project: &mut Project, order: AnnotateOrder, keep_existing: bool, update_board: bool, lib: &Library) -> (Vec<(u64, String, String)>, usize) {
    let changes = plan(project, order, keep_existing);
    apply(project, &changes);
    let board = if update_board { annotate_board(project, lib) } else { 0 };
    (changes, board)
}

/// Back-annotation to the board: after `apply`, the project's board footprints linked by `sch_uid`
/// get the new designators (the ChangeDesignator changes of `netlist::eco::diff`, applied directly).
/// Unlinked footprints are left alone. Returns the number of footprints renamed.
pub fn annotate_board(project: &mut Project, lib: &Library) -> usize {
    let netlist = netlist::extract(project, lib);
    let plib = crate::project::lookup::project_library(project).cloned();
    let Some(board) = project.docs.iter_mut().find_map(|d| match &mut d.kind {
        DocKind::Pcb(b) => Some(b),
        _ => None,
    }) else {
        return 0;
    };
    let board: &mut Pcb = board;
    let changes: Vec<EcoChange> = eco::diff(&netlist, board)
        .into_iter()
        .filter(|c| match c {
            EcoChange::ChangeDesignator { from, .. } => board.footprints.iter().any(|f| f.designator == *from && f.sch_uid != 0),
            _ => false,
        })
        .collect();
    if changes.is_empty() {
        return 0;
    }
    eco::apply_in(board, &changes, &netlist, lib, plib.as_ref())
        .iter()
        .filter(|m| m.starts_with("Renamed"))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::model::{Document, Footprint, Part, Sheet};
    use crate::units::Nm;
    use std::path::PathBuf;

    fn part(uid: u64, symbol: &str, pos: [f32; 2], designator: &str, part: u8) -> Part {
        Part {
            uid,
            symbol: symbol.into(),
            pos,
            rot: 0,
            designator: designator.into(),
            value: String::new(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part,
            params: vec![],
            ..Default::default()
        }
    }

    /// A sheet with the given symbols (built-in definitions) and parts.
    fn sheet(parts: Vec<Part>) -> Sheet {
        let mut s = Sheet::default();
        for p in &parts {
            s.use_symbol(&p.symbol.clone());
        }
        s.parts = parts;
        s
    }

    fn project(sheets: Vec<(u64, Sheet)>) -> Project {
        let mut p = Project::new("Test.PrjPcb".into());
        for (id, s) in sheets {
            p.docs.push(Document {
                id,
                name: format!("S{id}.SchDoc"),
                kind: DocKind::Sheet(Box::new(s)),
            });
        }
        p
    }

    fn des(p: &Project, uid: u64) -> String {
        p.docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some(s),
                _ => None,
            })
            .flat_map(|s| s.parts.iter())
            .find(|x| x.uid == uid)
            .map(|x| x.designator.clone())
            .unwrap()
    }

    fn numbered(order: AnnotateOrder) -> Vec<String> {
        // Four resistors in a 2x2 grid: a (0,0), b (0,50), c (50,0), d (50,50), uids 1..4.
        let s = sheet(vec![
            part(1, "Resistor", [0.0, 0.0], "R?", 0),
            part(2, "Resistor", [0.0, 50.0], "R?", 0),
            part(3, "Resistor", [50.0, 0.0], "R?", 0),
            part(4, "Resistor", [50.0, 50.0], "R?", 0),
        ]);
        let mut q = project(vec![(1, s)]);
        let changes = plan(&q, order, false);
        apply(&mut q, &changes);
        (1..=4).map(|u| des(&q, u)).collect()
    }

    #[test]
    fn two_sheets_are_numbered_continuously() {
        let a = sheet(vec![part(1, "Resistor", [50.0, 0.0], "", 0), part(2, "Resistor", [0.0, 0.0], "", 0)]);
        let b = sheet(vec![part(3, "Capacitor", [0.0, 0.0], "", 0), part(4, "Resistor", [0.0, 0.0], "", 0)]);
        let mut q = project(vec![(1, a), (2, b)]);
        let changes = plan(&q, AnnotateOrder::DownThenAcross, false);
        assert_eq!(apply(&mut q, &changes), 4);
        assert_eq!(des(&q, 2), "R1", "sheet A starts at the left");
        assert_eq!(des(&q, 1), "R2");
        assert_eq!(des(&q, 3), "C1", "capacitors have their own counter");
        assert_eq!(des(&q, 4), "R3", "resistor numbers continue on sheet B");
    }

    #[test]
    fn each_order_walks_the_grid_its_own_way() {
        // a=(0,0) b=(0,50) c=(50,0) d=(50,50) -> uids 1, 2, 3, 4
        assert_eq!(numbered(AnnotateOrder::DownThenAcross), ["R1", "R2", "R3", "R4"]);
        assert_eq!(numbered(AnnotateOrder::UpThenAcross), ["R2", "R1", "R4", "R3"]);
        assert_eq!(numbered(AnnotateOrder::AcrossThenDown), ["R1", "R3", "R2", "R4"]);
        assert_eq!(numbered(AnnotateOrder::AcrossThenUp), ["R3", "R1", "R4", "R2"]);
    }

    #[test]
    fn keep_existing_keeps_valid_numbers_and_fills_gaps() {
        let s = sheet(vec![
            part(1, "Resistor", [0.0, 0.0], "R5", 0),  // valid, unique: kept
            part(2, "Resistor", [10.0, 0.0], "R?", 0), // new
            part(3, "Resistor", [20.0, 0.0], "R2", 0), // valid, unique: kept
            part(4, "Resistor", [30.0, 0.0], "R7", 0), // duplicate of uid 6: both renumbered
            part(6, "Resistor", [40.0, 0.0], "R7", 0),
            part(5, "Capacitor", [0.0, 0.0], "R2", 0), // wrong prefix: renumbered
        ]);
        let mut q = project(vec![(1, s)]);
        let changes = plan(&q, AnnotateOrder::DownThenAcross, true);
        apply(&mut q, &changes);
        assert_eq!(des(&q, 1), "R5");
        assert_eq!(des(&q, 3), "R2");
        // Numbers in use are 2 and 5, so the renumbered resistors take 1, 3 and 4 in column order.
        assert_eq!(des(&q, 2), "R1");
        assert_eq!(des(&q, 4), "R3");
        assert_eq!(des(&q, 6), "R4");
        assert_eq!(des(&q, 5), "C1");
        // Second run changes nothing.
        assert!(plan(&q, AnnotateOrder::DownThenAcross, true).is_empty());
    }

    #[test]
    fn duplicates_are_fixed_by_reset_duplicates() {
        let a = sheet(vec![part(1, "Resistor", [0.0, 0.0], "R1", 0)]);
        let b = sheet(vec![part(2, "Resistor", [0.0, 0.0], "R1", 0), part(3, "Resistor", [50.0, 0.0], "R2", 0)]);
        let mut q = project(vec![(1, a), (2, b)]);
        let changes = reset_duplicates(&mut q);
        assert_eq!(des(&q, 1), "R1", "the first occurrence keeps its designator");
        assert_eq!(des(&q, 3), "R2", "unique numbers are kept");
        assert_eq!(des(&q, 2), "R3", "the duplicate gets the first free number");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, 2);
        assert_eq!(changes[0].1, "R1");
    }

    #[test]
    fn power_symbols_are_untouched() {
        let s = sheet(vec![
            part(1, "Ground Port", [0.0, 0.0], "#PWR01", 0),
            part(2, "Power Port", [0.0, 50.0], "XYZ", 0),
            part(3, "Resistor", [0.0, 0.0], "", 0),
        ]);
        let mut q = project(vec![(1, s)]);
        let changes = plan(&q, AnnotateOrder::DownThenAcross, false);
        assert!(changes.iter().all(|(u, _, _)| *u == 3), "only the resistor is numbered: {changes:?}");
        // apply refuses a plan that names a power port.
        let forced = vec![(1, "#PWR01".to_string(), "R9".to_string()), (3, String::new(), "R1".to_string())];
        assert_eq!(apply(&mut q, &forced), 1);
        assert_eq!(des(&q, 1), "#PWR01");
        assert_eq!(des(&q, 2), "XYZ");
        assert_eq!(des(&q, 3), "R1");
        assert!(reset_duplicates(&mut q).is_empty());
    }

    #[test]
    fn multi_part_components_share_one_designator() {
        // Uids 10 and 11 are parts 1 and 2 of one chip; uid 12 is another chip, later on the sheet.
        let s = sheet(vec![
            part(10, "Integrated Circuit", [0.0, 0.0], "U?", 1),
            part(11, "Integrated Circuit", [0.0, 80.0], "U?", 2),
            part(12, "Integrated Circuit", [0.0, 160.0], "U?", 0),
        ]);
        let mut q = project(vec![(1, s)]);
        let changes = plan(&q, AnnotateOrder::DownThenAcross, false);
        apply(&mut q, &changes);
        assert_eq!(des(&q, 10), "U1");
        assert_eq!(des(&q, 11), "U1", "parts of one component keep one designator");
        assert_eq!(des(&q, 12), "U2");
    }

    #[test]
    fn run_back_annotates_only_when_asked() {
        use crate::model::Pcb;
        let build = || {
            let s = sheet(vec![part(1, "Resistor", [50.0, 0.0], "R9", 0), part(2, "Resistor", [0.0, 0.0], "R8", 0)]);
            let mut q = project(vec![(1, s)]);
            let fp = |des: &str, sch_uid: u64| Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: "RES-0603".into(),
                designator: des.into(),
                comment: "10k".into(),
                pos: [Nm::ZERO; 2],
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
            };
            let mut board = Pcb::default();
            board.footprints = vec![fp("R9", 1), fp("R8", 2)];
            q.docs.push(Document {
                id: 9,
                name: "Test.PcbDoc".into(),
                kind: DocKind::Pcb(Box::new(board)),
            });
            q
        };
        let lib = Library::open(PathBuf::from("/nonexistent-pcbcraft-annotate-test"), false);
        let board_des = |q: &Project| -> Vec<(u64, String)> {
            let DocKind::Pcb(b) = &q.docs[1].kind else {
                panic!("second document is the board")
            };
            b.footprints.iter().map(|f| (f.sch_uid, f.designator.clone())).collect()
        };

        let mut off = build();
        let (changes, renamed) = run(&mut off, AnnotateOrder::DownThenAcross, false, false, &lib);
        assert_eq!((changes.len(), renamed), (2, 0));
        assert_eq!(
            board_des(&off),
            vec![(1, "R9".to_string()), (2, "R8".to_string())],
            "board untouched without back-annotation"
        );

        let mut on = build();
        let (_, renamed) = run(&mut on, AnnotateOrder::DownThenAcross, false, true, &lib);
        assert_eq!(renamed, 2);
        assert_eq!(
            board_des(&on),
            vec![(1, "R2".to_string()), (2, "R1".to_string())],
            "linked footprints follow the schematic"
        );
    }

    #[test]
    fn annotate_board_follows_the_schematic() {
        use crate::model::Pcb;
        let s = sheet(vec![part(1, "Resistor", [50.0, 0.0], "R9", 0), part(2, "Resistor", [0.0, 0.0], "R8", 0)]);
        let mut q = project(vec![(1, s)]);
        // Board: footprints linked to parts 1 and 2 with their old designators, and an unlinked one.
        let fp = |des: &str, sch_uid: u64| Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: "10k".into(),
            pos: [Nm::ZERO; 2],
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
        };
        let mut board = Pcb::default();
        board.footprints = vec![fp("R9", 1), fp("R8", 2), fp("MH1", 0)];
        q.docs.push(Document {
            id: 9,
            name: "Test.PcbDoc".into(),
            kind: DocKind::Pcb(Box::new(board)),
        });
        // Schematic numbers: R9 at (50,0) becomes R2 and R8 at (0,0) becomes R1.
        let changes = plan(&q, AnnotateOrder::DownThenAcross, false);
        apply(&mut q, &changes);
        assert_eq!(des(&q, 1), "R2");
        assert_eq!(des(&q, 2), "R1");
        let lib = Library::open(PathBuf::from("/nonexistent-pcbcraft-annotate-test"), false);
        assert_eq!(annotate_board(&mut q, &lib), 2);
        let DocKind::Pcb(b) = &q.docs[1].kind else {
            panic!("second document is the board")
        };
        let by_uid: HashMap<u64, &str> = b.footprints.iter().map(|f| (f.sch_uid, f.designator.as_str())).collect();
        assert_eq!(by_uid[&1], "R2");
        assert_eq!(by_uid[&2], "R1");
        assert_eq!(by_uid[&0], "MH1", "unlinked footprints are left alone");
        assert_eq!(annotate_board(&mut q, &lib), 0, "a second run has nothing to do");
    }
}
