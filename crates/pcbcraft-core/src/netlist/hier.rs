//! Schematic hierarchy: the instances of the sheet symbols of a project, the names and uids of
//! repeated instances, and the instance view used by `get_hierarchy`.
//!
//! Instance tree: every root document (one no sheet symbol refers to) is an instance of its sheet.
//! Each sheet symbol on an instance is one more instance of its child document, so a child placed
//! twice gives two instances, each with its own parts, nets and ports. A child that refers back to
//! one of its ancestors is not expanded (warning). A missing child is a warning, as before.
//!
//! Naming rule (fixed here; users see it in the netlist):
//! - A document with one instance keeps its designators, net names and part uids. Single-instance
//!   projects give exactly the same netlist as before.
//! - A document with several instances (placed by two or more component sheets): each component sheet
//!   that places it gets a letter, `_A`, `_B`, `_C`, ... (`AA`, `AB` after `Z`). The letters follow the
//!   creation order of the component sheets (`SheetLink::order`, then the position in the project), so
//!   deleting one shifts the letters after it down. Part designators get the letter (`R1` -> `R1_B`),
//!   and so do the local net names (labels) of the instance (`SIG` -> `SIG_B`). A repeated sheet inside
//!   a repeated sheet adds its letter after the outer one (`_A_B`). A net named by a sheet entry takes
//!   the suffix of the sheet that holds the entry.
//! - Global names never get a suffix: power ports, off-sheet connectors and, in a flat design, ports
//!   join across the instances by name as before.
//! - Part uids: the workspace uid stays in the low 40 bits. An instance copy also carries a 22-bit tag
//!   (a hash of the component sheet path, not of the letter) in bits 40..62, so `uid >> 40 != 0` marks
//!   an instance copy and `uid & LOW` is the workspace uid. The tag does not change when a sibling
//!   component sheet is deleted, so a shifted instance (R1_C -> R1_B) keeps its uid and the ECO renames
//!   its footprints instead of replacing them. ECO matches footprints by that uid, so every instance gets its
//!   own footprint. Copies are not written back to the schematic (one sheet part cannot carry two
//!   designators).
//! - Same net name on different sheets: a local net name used on two documents with no connection
//!   between them gets a warning (`SAME_NAME_WARNING`, ERC level `net_with_multiple_names`).

use super::SchLocation;
use crate::model::{DocKind, Project, Sheet, SheetSymbol};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Start of the warning for a local net name on two unconnected sheets (see the module comment).
pub const SAME_NAME_WARNING: &str = "Same net name ";

/// Bits of a part uid that hold the workspace uid; the instance tag sits above them.
const UID_BITS: u32 = 40;
const UID_LOW: u64 = (1 << UID_BITS) - 1;
/// Largest instance tag (22 bits; 0 means "no tag").
const TAG_MAX: u64 = (1 << 22) - 1;

/// (document id, document name, sheet) of every schematic of a project, in document order.
pub(super) type SheetRef<'a> = (u64, &'a str, &'a Sheet);

pub(super) fn sheets_of(project: &Project) -> Vec<SheetRef<'_>> {
    project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some((d.id, d.name.as_str(), &**s)),
            _ => None,
        })
        .collect()
}

/// Index of the document a sheet symbol links: by id when the link has one (a renamed document keeps
/// its link), else by name (case-insensitive; the first one when several match).
fn find_child(sheets: &[SheetRef], ss: &SheetSymbol) -> Option<usize> {
    if ss.link.doc != 0 {
        if let Some(i) = sheets.iter().position(|(id, _, _)| *id == ss.link.doc) {
            return Some(i);
        }
    }
    sheets.iter().position(|(_, n, _)| n.eq_ignore_ascii_case(&ss.child))
}

/// The letter of the `k`-th instance: A..Z, then AA, AB, ... (bijective base 26).
pub fn instance_letter(mut k: usize) -> String {
    let mut out = String::new();
    loop {
        out.insert(0, char::from(b'A' + (k % 26) as u8));
        if k < 26 {
            break;
        }
        k = k / 26 - 1;
    }
    out
}

/// One instance of a sheet.
pub(super) struct Node {
    /// Index into the sheet list.
    pub doc: usize,
    /// Parent instance (None for a root).
    pub parent: Option<usize>,
    /// Index of the sheet symbol on the parent sheet (0 for a root).
    pub symbol: usize,
    /// (sheet symbol index, child instance) for every sheet symbol that is expanded.
    pub children: Vec<(usize, usize)>,
    /// Sheet symbol designators from the root down to this instance.
    pub path: Vec<String>,
    /// Instances of this document in the whole tree.
    pub copies: usize,
    /// "" when the document has one instance, else the suffix of this instance (letters of the component
    /// sheets on its path).
    pub suffix: String,
    /// Uid tag of this instance (a hash of its path; 0 when the document has one instance).
    pub tag: u64,
}

pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub warnings: Vec<(String, Option<SchLocation>)>,
}

struct Builder<'a, 'b> {
    sheets: &'b [SheetRef<'a>],
    nodes: Vec<Node>,
    warnings: Vec<(String, Option<SchLocation>)>,
    visited: Vec<bool>,
}

impl Builder<'_, '_> {
    fn warn(&mut self, msg: String, at: Option<SchLocation>) {
        let w = (msg, at);
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// Adds the instance of document `doc` (under `parent`, through its sheet symbol `symbol`), then
    /// the instances of its sheet symbols. `ancestors` holds the documents on the path (cycle guard).
    fn visit(&mut self, doc: usize, parent: Option<usize>, symbol: usize, path: Vec<String>, ancestors: &mut Vec<usize>) -> usize {
        let id = self.nodes.len();
        self.visited[doc] = true;
        self.nodes.push(Node {
            doc,
            parent,
            symbol,
            children: vec![],
            path: path.clone(),
            copies: 1,
            suffix: String::new(),
            tag: 0,
        });
        let sheets = self.sheets;
        let (doc_id, doc_name, sheet) = sheets[doc];
        for (k, ss) in sheet.sheet_symbols.iter().enumerate() {
            let at = Some(SchLocation { doc: doc_id, pos: ss.pos });
            // A component sheet whose document is missing is drawn disabled and reported by the link sync.
            if ss.link.missing && find_child(sheets, ss).is_none() {
                continue;
            }
            let Some(c) = find_child(sheets, ss) else {
                let msg = format!(
                    "Sheet symbol {} on {} refers to sheet {}, which is not in the project",
                    ss.designator, doc_name, ss.child
                );
                self.warn(msg, at);
                continue;
            };
            if ancestors.contains(&c) {
                let msg = format!(
                    "Sheet symbol {} on {} refers to sheet {}, which is above it in the hierarchy; it is not expanded",
                    ss.designator, doc_name, ss.child
                );
                self.warn(msg, at);
                continue;
            }
            let seg = if ss.designator.is_empty() {
                format!("S{}", k + 1)
            } else {
                ss.designator.clone()
            };
            let mut child_path = path.clone();
            child_path.push(seg);
            ancestors.push(c);
            let child = self.visit(c, Some(id), k, child_path, ancestors);
            ancestors.pop();
            self.nodes[id].children.push((k, child));
        }
        id
    }
}

/// Builds the instance tree of `sheets`. Every document is in the tree at least once.
pub(super) fn build(sheets: &[SheetRef]) -> Tree {
    let mut referenced = vec![false; sheets.len()];
    for (_, _, s) in sheets {
        for ss in &s.sheet_symbols {
            if let Some(c) = find_child(sheets, ss) {
                referenced[c] = true;
            }
        }
    }
    let mut b = Builder {
        sheets,
        nodes: vec![],
        warnings: vec![],
        visited: vec![false; sheets.len()],
    };
    for (d, _) in referenced.iter().enumerate().filter(|(_, r)| !**r) {
        b.visit(d, None, 0, vec![], &mut vec![d]);
    }
    // Documents reachable only through a cycle of sheet symbols: each is taken as a root once.
    for d in 0..sheets.len() {
        if !b.visited[d] {
            b.visit(d, None, 0, vec![], &mut vec![d]);
        }
    }

    let mut nodes = b.nodes;
    let mut copies = vec![0usize; sheets.len()];
    for n in &nodes {
        copies[n.doc] += 1;
    }
    // The component sheets that place each document, in creation order: (order, parent document, symbol).
    // Their rank is the letter of an instance placed through them.
    let mut placers: Vec<Vec<(u32, usize, usize)>> = vec![vec![]; sheets.len()];
    for n in &nodes {
        if let Some(p) = n.parent {
            let pd = nodes[p].doc;
            let key = (sheets[pd].2.sheet_symbols[n.symbol].link.order, pd, n.symbol);
            if !placers[n.doc].contains(&key) {
                placers[n.doc].push(key);
            }
        }
    }
    for v in placers.iter_mut() {
        v.sort();
    }
    // Nodes come parents first: an instance keeps its parent's suffix and adds its own letter when its
    // document is repeated.
    for id in 0..nodes.len() {
        let (doc, parent, symbol) = (nodes[id].doc, nodes[id].parent, nodes[id].symbol);
        let mut suffix = match parent {
            Some(p) => nodes[p].suffix.clone(),
            None => String::new(),
        };
        if copies[doc] > 1 {
            if let Some(p) = parent {
                let pd = nodes[p].doc;
                let key = (sheets[pd].2.sheet_symbols[symbol].link.order, pd, symbol);
                let rank = placers[doc].iter().position(|k| *k == key).unwrap_or(0);
                suffix.push('_');
                suffix.push_str(&instance_letter(rank));
            }
        }
        nodes[id].copies = copies[doc];
        nodes[id].suffix = suffix;
    }
    let mut used_tag: HashSet<u64> = HashSet::new();
    for n in nodes.iter_mut().filter(|n| n.copies > 1) {
        // The tag hashes the path of component sheet designators (stable per component sheet, not per letter).
        let key = if n.path.is_empty() { "root".to_string() } else { n.path.join("/") };
        let mut t = fnv(&key) % TAG_MAX + 1;
        while !used_tag.insert(t) {
            t = t % TAG_MAX + 1;
        }
        n.tag = t;
    }
    Tree { nodes, warnings: b.warnings }
}

/// FNV-1a, 64 bit: a stable hash for the instance tags (the std hasher is not guaranteed stable).
fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The uid of part `uid` on instance `n`: the same uid for a single instance.
pub(super) fn uid_of(n: &Node, uid: u64) -> u64 {
    if n.tag == 0 {
        uid
    } else {
        (uid & UID_LOW) | (n.tag << UID_BITS)
    }
}

/// The designator of a part `base` on instance `n` (unchanged for a single instance or an empty one).
pub(super) fn designator_of(n: &Node, base: &str) -> String {
    if n.suffix.is_empty() || base.is_empty() {
        base.to_string()
    } else {
        format!("{base}{}", n.suffix)
    }
}

/// True when `uid` belongs to an instance copy of a part (see the module comment).
pub fn is_instance_uid(uid: u64) -> bool {
    uid >> UID_BITS != 0
}

/// The workspace uid behind a part uid of the netlist (the uid itself for a single instance).
pub fn source_uid(uid: u64) -> u64 {
    uid & UID_LOW
}

/// One part of an instance, as the hierarchy view shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstancePart {
    /// Uid used by the netlist and the board (`sch_uid`) for this instance.
    pub uid: u64,
    /// Workspace uid of the schematic part.
    pub source_uid: u64,
    /// Designator on this instance (suffixed when the sheet is repeated).
    pub designator: String,
    /// Designator stored on the schematic part.
    pub base_designator: String,
    pub symbol: String,
    pub value: String,
}

/// One instance of a sheet in the hierarchy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    /// Index in the list (the root instances come first, in document order).
    pub index: usize,
    /// Index of the parent instance (None for a root document).
    pub parent: Option<usize>,
    /// Number of sheet symbols above this instance (0 for a root).
    pub depth: usize,
    /// Document id and name of the sheet.
    pub doc: u64,
    pub document: String,
    /// Designator of the sheet symbol that places this instance ("" for a root).
    pub symbol: String,
    /// Sheet symbol designators from the root down, joined with "/" ("" for a root).
    pub path: String,
    /// Suffix added to names on this instance ("" when the document has one instance).
    pub suffix: String,
    /// How many instances the document has in the whole hierarchy.
    pub copies: usize,
    pub parts: Vec<InstancePart>,
}

/// The instance tree of `project`, with the parts of each instance (non-power parts only).
pub fn instances(project: &Project) -> Vec<Instance> {
    let sheets = sheets_of(project);
    let tree = build(&sheets);
    tree.nodes
        .iter()
        .enumerate()
        .map(|(index, n)| {
            let (doc, document, sheet) = sheets[n.doc];
            let symbol = match n.parent {
                Some(p) => sheets[tree.nodes[p].doc].2.sheet_symbols[n.symbol].designator.clone(),
                None => String::new(),
            };
            let parts = sheet
                .parts
                .iter()
                .filter(|p| !sheet.is_power(p))
                .map(|p| InstancePart {
                    uid: uid_of(n, p.uid),
                    source_uid: p.uid,
                    designator: designator_of(n, &p.designator),
                    base_designator: p.designator.clone(),
                    symbol: p.symbol.clone(),
                    value: p.value.clone(),
                })
                .collect();
            Instance {
                index,
                parent: n.parent,
                depth: n.path.len(),
                doc,
                document: document.to_string(),
                symbol,
                path: n.path.join("/"),
                suffix: n.suffix.clone(),
                copies: n.copies,
                parts,
            }
        })
        .collect()
}
