//! The work behind `netlist::extract`. Every connection point (pin, label, port, off-sheet, junction,
//! bus entry end, sheet entry) and every wire of every sheet becomes an element of one union-find:
//! geometry joins them first (a point on a wire, wire corners on other wires, coincident points).
//! Then names join across sheets (power ports and off-sheet connectors by name, flat ports by name,
//! hierarchical ports with the parent's sheet entries) and net labels join across the project (inside a repeated sheet, within its instance).
//! Each resulting class with pins or names is a net.
//! Repeated sheets: every sheet symbol is one instance of its child (see `hier` for the tree and the
//! naming rule). Points, wires and labels belong to an instance; they join only within it.

use super::hier::{self, SheetRef};
use super::{Netlist, NlComponent, NlDirective, NlNet, PinRef, SchLocation};
use crate::library::Library;
use crate::model::{Part, PowerStyle, Project};
use crate::sheet_geom::{pins_world, port_ends};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Two points closer than this (sheet units, 10 mil) are the same point.
const TOL: f32 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PKind {
    /// Pin of a component (not a power or port symbol).
    Pin,
    /// Ground or Power symbol: a global net name.
    Power,
    /// Port, or the "Sheet Port" symbol.
    Port,
    Label,
    OffSheet,
    /// Entry of a sheet symbol on the parent sheet.
    Entry,
    Junction,
    /// The `b` end of a bus entry: connects like a wire end.
    BusEnd,
}

impl PKind {
    /// Name priority: power port > port/sheet entry > net label > off-sheet connector. 0 = no name.
    fn rank(self) -> u8 {
        match self {
            PKind::Power => 4,
            PKind::Port | PKind::Entry => 3,
            PKind::Label => 2,
            PKind::OffSheet => 1,
            _ => 0,
        }
    }
}

/// A connection point of some instance (`sheet` is the instance index in `hier::Tree`).
struct Point {
    sheet: usize,
    pos: [f32; 2],
    kind: PKind,
    /// Name of a named point (empty = no name).
    text: String,
    /// Index into `Graph::pins` for a component pin.
    pin: Option<usize>,
}

/// A wire of some instance; its points are consecutive pairs.
struct WireG {
    sheet: usize,
    pts: Vec<[f32; 2]>,
    /// The wire's persistent number (`Wire::net_no`; 0 = none).
    no: u32,
}

/// A sheet entry on a parent instance: the child instance it belongs to, the entry name and its point.
struct EntryG {
    child: Option<usize>,
    name: String,
    point: usize,
}

#[derive(Default)]
struct Graph {
    pins: Vec<PinRef>,
    points: Vec<Point>,
    wires: Vec<WireG>,
    entries: Vec<EntryG>,
    warnings: Vec<(String, Option<SchLocation>)>,
    /// The two connection points of each port (indices into `points`): one port, two ends.
    port_pairs: Vec<(usize, usize)>,
}

/// Union-find over the points (indices `0..points`) and the wires (after them).
struct Uf {
    parent: Vec<usize>,
    size: Vec<usize>,
}

impl Uf {
    fn new(n: usize) -> Self {
        Uf {
            parent: (0..n).collect(),
            size: vec![1; n],
        }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (big, small) = if self.size[a] >= self.size[b] { (a, b) } else { (b, a) };
            self.parent[small] = big;
            self.size[big] += self.size[small];
        }
    }

    fn class_size(&mut self, x: usize) -> usize {
        let r = self.find(x);
        self.size[r]
    }
}

/// Builds the netlist of `project` (every schematic in it).
pub(super) fn build(project: &Project, lib: &Library) -> Netlist {
    let sheets: Vec<SheetRef> = hier::sheets_of(project);
    // Flat design: no sheet symbol anywhere, so ports join by name across sheets.
    let hierarchical = sheets.iter().any(|(_, _, s)| !s.sheet_symbols.is_empty());
    let tree = hier::build(&sheets);

    let mut g = Graph {
        warnings: tree.warnings.clone(),
        ..Graph::default()
    };
    let groups = Groups::of(&sheets, &tree);
    collect(&sheets, &tree, &groups, &mut g);
    // Instances of a sheet placed more than once (channels): their labels stay inside the instance.
    let repeated: Vec<bool> = tree.nodes.iter().map(|n| tree.nodes.iter().filter(|m| m.doc == n.doc).count() > 1).collect();
    let mut uf = connect(&g, hierarchical, &repeated);
    // Point index of each sheet entry -> the child instance it feeds (None when the child is missing).
    let entry_child: HashMap<usize, Option<usize>> = g.entries.iter().map(|e| (e.point, e.child)).collect();

    let np = g.points.len();
    let sizes: Vec<usize> = (0..np).map(|x| uf.class_size(x)).collect();
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for x in 0..np + g.wires.len() {
        let r = uf.find(x);
        members.entry(r).or_default().push(x);
    }
    let loc = |q: usize| SchLocation {
        doc: sheets[tree.nodes[g.points[q].sheet].doc].0,
        pos: g.points[q].pos,
    };
    // A label, port or off-sheet connector that joins nothing at all.
    let floating = |q: usize| matches!(g.points[q].kind, PKind::Label | PKind::Port | PKind::OffSheet) && sizes[q] == 1;

    let mut nl = Netlist {
        warnings: std::mem::take(&mut g.warnings),
        ..Netlist::default()
    };
    // The name of each net by its union-find root (directives find their net through the wire under them).
    let mut root_name: HashMap<usize, String> = HashMap::new();
    // Local net names (labels) that name a net: (name, document id, document name, place).
    let mut label_nets: Vec<(&str, u64, &str, SchLocation)> = vec![];
    // Unnamed nets without a numbered wire: (root, first pin, instance suffix, index in `nl.nets`).
    let mut fallback: Vec<(usize, PinRef, String, usize)> = vec![];
    // Every name a person typed (labels, ports, power symbols). An automatic "Net<n>" never takes one of these
    // names: a net whose wire number is taken by a typed "Net<n>" is named after the counter instead.
    let typed: HashSet<&str> = g
        .points
        .iter()
        .filter(|p| p.kind.rank() > 0 && !p.text.is_empty())
        .map(|p| p.text.as_str())
        .collect();
    for (root, ids) in &members {
        // The smallest wire number of the net, and the instance of the sheet it is on (a net's wires and
        // points all belong to one instance unless it is named).
        let numbered = ids.iter().filter(|&&x| x >= np).map(|&x| g.wires[x - np].no).filter(|&n| n > 0).min();
        let si = if ids[0] < np { g.points[ids[0]].sheet } else { g.wires[ids[0] - np].sheet };
        let inst_suffix = tree.nodes[si].suffix.clone();
        let pts: Vec<usize> = ids.iter().copied().filter(|&x| x < np).collect();
        // A pin that touches nothing is reported as unconnected, not as a net.
        let pin_ids: Vec<usize> = pts.iter().copied().filter(|&q| g.points[q].kind == PKind::Pin && sizes[q] > 1).collect();
        let named: Vec<usize> = pts
            .iter()
            .copied()
            .filter(|&q| g.points[q].kind.rank() > 0 && !g.points[q].text.is_empty() && !floating(q))
            .collect();
        let has_power = pts.iter().any(|&q| g.points[q].kind == PKind::Power);
        if pin_ids.is_empty() && named.is_empty() && !has_power {
            continue; // wires alone, junctions alone, unconnected bus ends
        }

        let mut pins: Vec<PinRef> = pin_ids.iter().filter_map(|&q| g.points[q].pin).map(|i| g.pins[i].clone()).collect();
        pins.sort_by(pin_order);

        let best = named.iter().map(|&q| g.points[q].kind.rank()).max();
        // Per name text: where it sits, its kind and the instance it belongs to (None = global).
        // A sheet entry's name wins over a label's, so the kind is Entry then.
        let mut names: BTreeMap<&str, (SchLocation, PKind, Option<usize>)> = BTreeMap::new();
        // The sheet entries of this net by name: (child instance, parent sheet) of each entry.
        let mut entry_feeds: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for &q in &named {
            let p = &g.points[q];
            if Some(p.kind.rank()) != best {
                continue;
            }
            if p.kind == PKind::Entry {
                if let Some(Some(child)) = entry_child.get(&q) {
                    entry_feeds.entry(p.text.as_str()).or_default().push((*child, p.sheet));
                }
            }
            let cand = (loc(q), p.kind, name_scope(p.kind, p.sheet, hierarchical));
            names
                .entry(p.text.as_str())
                .and_modify(|slot| {
                    if p.kind == PKind::Entry && slot.1 != PKind::Entry {
                        *slot = cand.clone();
                    }
                })
                .or_insert(cand);
        }
        // A net named by sheet entries belongs to the child instance they feed (see `entry_scope`).
        for (text, feeds) in &entry_feeds {
            if let Some(slot) = names.get_mut(text) {
                slot.2 = entry_scope(&tree, feeds);
            }
        }
        let (name, is_named) = match names.iter().next() {
            Some((first, (_, kind, scope))) => {
                if names.len() > 1 {
                    let list: Vec<&str> = names.keys().copied().collect();
                    let at = names.values().nth(1).map(|v| v.0.clone());
                    nl.warnings.push((format!("Net has names {}", join_and(&list)), at));
                }
                if *kind == PKind::Label {
                    if let Some(s) = *scope {
                        let di = tree.nodes[s].doc;
                        label_nets.push((*first, sheets[di].0, sheets[di].1, names[*first].0.clone()));
                    }
                }
                let suffix = scope.map(|s| tree.nodes[s].suffix.as_str()).unwrap_or("");
                (format!("{first}{suffix}"), true)
            }
            // Unnamed: "Net<n>" from the smallest wire number of the net (see `netlist::net_numbers`). A net
            // with pins and no numbered wire (pins touching each other directly) is named after the counter
            // below. The instance suffix keeps the copies of a repeated sheet apart.
            None => match (numbered, pins.first()) {
                (Some(n), _) if !typed.contains(format!("Net{n}").as_str()) => (format!("Net{n}{inst_suffix}"), false),
                (Some(n), None) => (format!("Net{n}{inst_suffix}"), false),
                (_, Some(_)) => {
                    fallback.push((*root, pins[0].clone(), inst_suffix.clone(), nl.nets.len()));
                    (String::new(), false)
                }
                (None, None) => continue, // a power symbol without a value and without pins
            },
        };
        root_name.insert(*root, name.clone());
        nl.nets.push(NlNet {
            name,
            named: is_named,
            pins,
            has_power_port: has_power,
        });
    }
    // Fallback names: above every number handed out, in the order of their first pin.
    fallback.sort_by(|a, b| pin_order(&a.1, &b.1));
    let mut counter = project.next_net_no as usize + 1;
    for (root, _, suffix, at) in fallback.iter() {
        // Skip the numbers a typed name already uses ("Net5" typed on a label keeps Net5 for the label).
        while typed.contains(format!("Net{counter}").as_str()) {
            counter += 1;
        }
        let name = format!("Net{counter}{suffix}");
        counter += 1;
        root_name.insert(*root, name.clone());
        nl.nets[*at].name = name;
    }
    nl.nets.sort_by(|a, b| natural_cmp(&a.name, &b.name));

    // The same local name on two sheets that are not connected: probably a mistake.
    let mut by_name: BTreeMap<&str, Vec<(u64, &str, SchLocation)>> = BTreeMap::new();
    for (text, doc, doc_name, at) in label_nets {
        by_name.entry(text).or_default().push((doc, doc_name, at));
    }
    for (text, list) in &by_name {
        let mut docs: Vec<(u64, &str)> = vec![];
        for &(id, n, _) in list {
            if !docs.iter().any(|(d, _)| *d == id) {
                docs.push((id, n));
            }
        }
        if docs.len() > 1 {
            let on: Vec<&str> = docs.iter().map(|(_, n)| *n).collect();
            let at = list.iter().find(|e| e.0 != list[0].0).map(|e| e.2.clone());
            nl.warnings.push((
                format!("{}{text} on sheets {} is not connected between them", hier::SAME_NAME_WARNING, join_and(&on)),
                at,
            ));
        }
    }

    let mut unconnected: Vec<PinRef> = (0..np)
        .filter(|&q| g.points[q].kind == PKind::Pin && sizes[q] == 1)
        .filter_map(|q| g.points[q].pin)
        .map(|i| g.pins[i].clone())
        .collect();
    unconnected.sort_by(pin_order);
    nl.idle_units = idle_units(&sheets, &tree, &groups, &unconnected);
    nl.unconnected = unconnected;
    nl.floating = (0..np).filter(|&q| floating(q)).map(|q| (g.points[q].text.clone(), loc(q))).collect();
    nl.components = components(
        &sheets,
        &tree,
        &groups,
        lib,
        crate::project::lookup::project_library(project),
        project.current_variant_def(),
    );
    // A test point's comment is the name of the net on its pin (`model::test_point`), whatever the part says.
    let test_points: HashSet<u64> = tree
        .nodes
        .iter()
        .enumerate()
        .flat_map(|(ni, node)| {
            let sheet = sheets[node.doc].2;
            let (tree, groups) = (&tree, &groups);
            sheet
                .parts
                .iter()
                .filter(|p| p.symbol == crate::model::test_point::TEST_POINT)
                .map(move |p| groups.uid(tree, ni, p))
        })
        .collect();
    let nets = &nl.nets;
    for c in nl.components.iter_mut().filter(|c| test_points.contains(&c.part_uid)) {
        c.value = nets
            .iter()
            .find(|n| n.pins.iter().any(|p| p.part_uid == c.part_uid))
            .map(|n| n.name.clone())
            .unwrap_or_default();
    }
    directives(&sheets, &tree, &g, &mut uf, np, &root_name, project, &mut nl);
    nl.rooms = super::rooms_gen::sheet_rooms(project);
    // One note per component whose pins are unmapped on its footprint: they get no pad, so no connection.
    for c in &nl.components {
        let unmapped: Vec<&str> = c
            .pin_maps
            .iter()
            .filter(|(f, _)| *f == c.footprint)
            .flat_map(|(_, m)| m.iter())
            .filter(|(_, pad)| pad.is_empty())
            .map(|(pin, _)| pin.as_str())
            .collect();
        if !unmapped.is_empty() {
            nl.warnings.push((
                format!(
                    "{} pin(s) {} unmapped on {}: no connection on the board",
                    c.designator,
                    unmapped.join(", "),
                    c.footprint
                ),
                None,
            ));
        }
    }
    nl
}

/// The multi-part components of the netlist. The parts of one group (`Part::group`) on one instance of a sheet, or
/// on sibling sheets under the same parent instance, are one component: its netlist uid is the uid of its leader
/// (the lowest part number, then the lowest uid), so the component keeps one uid. Copies of a repeated sheet have
/// different tags, so they stay separate components.
struct Groups {
    /// GroupKey -> (instance, part uid) of the leader.
    leader: HashMap<GroupKey, (usize, u64)>,
}

/// A multi-part component on the instances: (group, parent instance, instance tag).
type GroupKey = (u64, Option<usize>, u64);

impl Groups {
    fn of(sheets: &[SheetRef], tree: &hier::Tree) -> Self {
        // (instance, part uid, part number) of the best candidate so far
        let mut best: HashMap<GroupKey, (usize, u64, u8)> = HashMap::new();
        for (ni, node) in tree.nodes.iter().enumerate() {
            let (_, _, sheet) = sheets[node.doc];
            for part in sheet.parts.iter().filter(|p| p.group != 0) {
                let cand = (ni, part.uid, part.part);
                best.entry(Self::key(tree, ni, part))
                    .and_modify(|b| {
                        if (cand.2, cand.1) < (b.2, b.1) {
                            *b = cand;
                        }
                    })
                    .or_insert(cand);
            }
        }
        Groups {
            leader: best.into_iter().map(|(k, (ni, uid, _))| (k, (ni, uid))).collect(),
        }
    }

    fn key(tree: &hier::Tree, ni: usize, part: &Part) -> GroupKey {
        (part.group, tree.nodes[ni].parent, tree.nodes[ni].tag)
    }

    /// The uid the netlist gives `part` on instance `ni`: its own, or its group's leader's.
    fn uid(&self, tree: &hier::Tree, ni: usize, part: &Part) -> u64 {
        match self.leader.get(&Self::key(tree, ni, part)) {
            Some(&(lni, luid)) if part.group != 0 => hier::uid_of(&tree.nodes[lni], luid),
            _ => hier::uid_of(&tree.nodes[ni], part.uid),
        }
    }

    /// True when `part` on instance `ni` is the part whose component the netlist lists (every part of a single
    /// part component is).
    fn is_leader(&self, ni: usize, part: &Part, tree: &hier::Tree) -> bool {
        part.group == 0
            || self
                .leader
                .get(&Self::key(tree, ni, part))
                .is_some_and(|&(lni, luid)| lni == ni && luid == part.uid)
    }
}

/// Turns every instance's parts, wires and objects into points, wires, entries and pins.
fn collect(sheets: &[SheetRef], tree: &hier::Tree, groups: &Groups, g: &mut Graph) {
    for (si, node) in tree.nodes.iter().enumerate() {
        let (doc, _, sheet) = sheets[node.doc];
        for part in &sheet.parts {
            let Some(def) = sheet.symbol_of(part) else {
                continue;
            };
            let at: Vec<[f32; 2]> = pins_world(sheet, part).into_iter().map(|p| [p.x, p.y]).collect();
            if let Some(style) = def.power {
                let kind = if style == PowerStyle::Port { PKind::Port } else { PKind::Power };
                for p in at {
                    g.points.push(point(si, p, kind, &part.value));
                }
            } else {
                let unit = def.view(part.alt, part.part);
                for (pd, pos) in unit.pins.iter().zip(at) {
                    g.pins.push(PinRef {
                        part_uid: groups.uid(tree, si, part),
                        unit: if part.group != 0 { part.part } else { 0 },
                        designator: hier::designator_of(node, &part.designator),
                        pin: pd.number.clone(),
                        pin_name: pd.name.clone(),
                        // A pin's electrical type can be changed on the part (Properties > Pins); the symbol keeps its own.
                        ptype: crate::sheet_geom::props_part_pins::pin_io(
                            pd.ptype,
                            crate::sheet_geom::props_part_pins::override_of(&part.pin_overrides, &pd.number),
                        ),
                        doc,
                        pos,
                    });
                    g.points.push(Point {
                        sheet: si,
                        pos,
                        kind: PKind::Pin,
                        text: String::new(),
                        pin: Some(g.pins.len() - 1),
                    });
                }
            }
        }
        for w in &sheet.wires {
            if !w.points.is_empty() {
                g.wires.push(WireG {
                    sheet: si,
                    pts: w.points.clone(),
                    no: w.net_no,
                });
            }
        }
        for l in &sheet.labels {
            g.points.push(point(si, l.pos, PKind::Label, &l.text));
        }
        for p in &sheet.ports {
            let first = g.points.len();
            for q in port_ends(p) {
                g.points.push(point(si, q, PKind::Port, &p.name));
            }
            g.port_pairs.push((first, first + 1));
        }
        for o in &sheet.off_sheets {
            g.points.push(point(si, o.pos, PKind::OffSheet, &o.name));
        }
        for j in &sheet.junctions {
            g.points.push(point(si, j.pos, PKind::Junction, ""));
        }
        for b in &sheet.bus_entries {
            g.points.push(point(si, b.b, PKind::BusEnd, ""));
        }
        for (k, ss) in sheet.sheet_symbols.iter().enumerate() {
            let child = node.children.iter().find(|(s, _)| *s == k).map(|&(_, c)| c);
            for e in &ss.entries {
                g.entries.push(EntryG {
                    child,
                    name: e.name.clone(),
                    point: g.points.len(),
                });
                g.points.push(point(si, e.point(ss), PKind::Entry, &e.name));
            }
        }
    }
}

/// The instance a net named by sheet entries belongs to. `feeds` holds (child instance, parent sheet)
/// of each entry of the net. Entries that feed one instance (or a chain of instances, the shallowest
/// one) name that instance's net, so two instances of a repeated child get two nets, `IN_S1` and
/// `IN_S2`. Entries of two instances at the same depth that the parent wiring joins are one parent
/// net: its scope is the parent sheet's.
fn entry_scope(tree: &hier::Tree, feeds: &[(usize, usize)]) -> Option<usize> {
    let depth = |mut n: usize| {
        let mut d = 0;
        while let Some(p) = tree.nodes[n].parent {
            n = p;
            d += 1;
        }
        d
    };
    let min = feeds.iter().map(|&(c, _)| depth(c)).min()?;
    let shallow: Vec<usize> = feeds.iter().filter(|&&(c, _)| depth(c) == min).map(|&(c, _)| c).collect();
    if shallow.iter().all(|&c| c == shallow[0]) {
        Some(shallow[0])
    } else {
        Some(feeds[0].1)
    }
}

/// The instance a name belongs to: None for a global name (power, off-sheet, flat port).
fn name_scope(kind: PKind, sheet: usize, hierarchical: bool) -> Option<usize> {
    match kind {
        PKind::Power | PKind::OffSheet => None,
        PKind::Port if !hierarchical => None,
        _ => Some(sheet),
    }
}

fn point(sheet: usize, pos: [f32; 2], kind: PKind, text: &str) -> Point {
    Point {
        sheet,
        pos,
        kind,
        text: text.to_string(),
        pin: None,
    }
}

/// Geometry and name joins; the result is the union-find over points and wires.
fn connect(g: &Graph, hierarchical: bool, repeated: &[bool]) -> Uf {
    let np = g.points.len();
    let mut uf = Uf::new(np + g.wires.len());

    // Points on a wire (ends and interiors) join that wire.
    for (pi, p) in g.points.iter().enumerate() {
        for (wi, w) in g.wires.iter().enumerate() {
            if w.sheet == p.sheet && on_wire(p.pos, &w.pts) {
                uf.union(pi, np + wi);
            }
        }
    }
    // A corner of one wire on another wire joins them (T or end-to-end). Two wires that only cross
    // at their interiors stay apart, unless a junction sits there (the junction is a point above).
    for (wa, a) in g.wires.iter().enumerate() {
        for (wb, b) in g.wires.iter().enumerate() {
            if wa != wb && a.sheet == b.sheet && a.pts.iter().any(|&v| on_wire(v, &b.pts)) {
                uf.union(np + wa, np + wb);
            }
        }
    }
    // Coincident points of one sheet (pin on pin, label on pin, junction on pin, ...).
    let mut order: Vec<usize> = (0..np).collect();
    order.sort_by(|&a, &b| {
        let (pa, pb) = (&g.points[a], &g.points[b]);
        pa.sheet.cmp(&pb.sheet).then(pa.pos[0].total_cmp(&pb.pos[0]))
    });
    for (k, &a) in order.iter().enumerate() {
        for &b in &order[k + 1..] {
            let (pa, pb) = (&g.points[a], &g.points[b]);
            if pa.sheet != pb.sheet || pb.pos[0] - pa.pos[0] > TOL {
                break;
            }
            if same_pos(pa.pos, pb.pos) {
                uf.union(a, b);
            }
        }
    }
    // The two ends of a port are one element, whatever its name.
    for &(a, b) in &g.port_pairs {
        uf.union(a, b);
    }
    // Names that join across the project: power ports, off-sheet connectors, net labels (global, the user's rule:
    // nets with the same name are one net; inside a repeated sheet a label stays in its instance) and, in a flat
    // design, ports.
    let mut first: HashMap<(u8, usize, &str), usize> = HashMap::new();
    for (pi, p) in g.points.iter().enumerate() {
        if p.text.is_empty() {
            continue;
        }
        let key = match p.kind {
            PKind::Label if repeated.get(p.sheet).copied().unwrap_or(false) => (1, p.sheet, p.text.as_str()),
            PKind::Power | PKind::OffSheet | PKind::Label => (0, 0, p.text.as_str()),
            PKind::Port if !hierarchical => (0, 0, p.text.as_str()),
            _ => continue,
        };
        match first.get(&key) {
            Some(&q) => uf.union(pi, q),
            None => {
                first.insert(key, pi);
            }
        }
    }
    // Hierarchy: a port of a child instance joins the entry of the sheet symbol that placed that
    // instance, with the same name. Each instance of a repeated child has its own entries.
    if hierarchical {
        for (pi, p) in g.points.iter().enumerate() {
            if p.kind != PKind::Port || p.text.is_empty() {
                continue;
            }
            for e in &g.entries {
                if e.child == Some(p.sheet) && e.name == p.text {
                    uf.union(pi, e.point);
                }
            }
        }
    }
    uf
}

/// The components of the project: every part that is not a power or port symbol.
fn components(
    sheets: &[SheetRef],
    tree: &hier::Tree,
    groups: &Groups,
    lib: &Library,
    plib: Option<&crate::model::ProjectLibrary>,
    variant: Option<&crate::model::Variant>,
) -> Vec<NlComponent> {
    let mut out = Vec::new();
    for (ni, node) in tree.nodes.iter().enumerate() {
        let (_, _, sheet) = sheets[node.doc];
        // The parts of a multi-part component are one component: only its leader part is listed (with all pins).
        for part in sheet.parts.iter().filter(|p| !sheet.is_power(p) && groups.is_leader(ni, p, tree)) {
            // The Alternate Part of the active variant replaces the component (and its footprint and pin map).
            let alt = variant.and_then(|v| v.alternate(&part.designator)).map(str::to_string);
            let comp_name = alt.clone().unwrap_or_else(|| part.component.clone());
            // Project library first, then the general library.
            let comp = (!comp_name.is_empty())
                .then(|| crate::project::lookup::component_in(plib, Some(lib), &comp_name))
                .flatten();
            // The footprint the board has for this part (Part::footprint), else the library component's default. An
            // alternate's first footprint comes before the board's own footprint.
            let footprint = alt
                .is_some()
                .then(|| comp.as_ref().and_then(|c| c.footprints.first().cloned()))
                .flatten()
                .or_else(|| (!part.footprint.is_empty()).then(|| part.footprint.clone()))
                .or_else(|| comp.as_ref().and_then(|c| c.footprints.first().cloned()))
                .or_else(|| {
                    plib.and_then(|p| {
                        p.components
                            .iter()
                            .find(|c| c.symbol.as_deref() == Some(part.symbol.as_str()) && !c.footprints.is_empty())
                    })
                    .map(|c| c.footprints[0].clone())
                })
                .or_else(|| lib.default_footprint_for_symbol(&part.symbol))
                .unwrap_or_default();
            out.push(NlComponent {
                part_uid: groups.uid(tree, ni, part),
                designator: hier::designator_of(node, &part.designator),
                value: part.value.clone(),
                footprint,
                component: comp_name,
                params: part.params.clone(),
                pin_map: comp.as_ref().map(|c| c.pin_map.clone()).unwrap_or_default(),
                pin_maps: comp.as_ref().map(|c| c.pin_maps.clone()).unwrap_or_default(),
                net_tie: comp.as_ref().is_some_and(|c| c.net_tie),
            });
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.designator, &b.designator));
    out
}

/// The parts of multi-part components with no pin on a net with anything else: (component uid, part number, label
/// such as "U1_B"). `unconnected` is the list of unconnected pins; a part is idle when every one of its pins is in it.
fn idle_units(sheets: &[SheetRef], tree: &hier::Tree, groups: &Groups, unconnected: &[PinRef]) -> Vec<(u64, u8, String)> {
    // (component uid, part number) -> (pins the part has, its label)
    let mut total: BTreeMap<(u64, u8), (usize, String)> = BTreeMap::new();
    for (ni, node) in tree.nodes.iter().enumerate() {
        let (_, _, sheet) = sheets[node.doc];
        for part in sheet.parts.iter().filter(|p| p.group != 0 && !sheet.is_power(p)) {
            let Some(def) = sheet.symbol_of(part) else { continue };
            let pins = def.view(part.alt, part.part).pins.len();
            let label = format!("{}_{}", hier::designator_of(node, &part.designator), crate::model::part_letter(part.part));
            total.entry((groups.uid(tree, ni, part), part.part)).or_insert((0, label)).0 += pins;
        }
    }
    let mut lost: HashMap<(u64, u8), usize> = HashMap::new();
    for p in unconnected.iter().filter(|p| p.unit != 0) {
        *lost.entry((p.part_uid, p.unit)).or_default() += 1;
    }
    total
        .into_iter()
        .filter(|((uid, unit), (pins, _))| *pins > 0 && lost.get(&(*uid, *unit)) == Some(pins))
        .map(|((uid, unit), (_, label))| (uid, unit, label))
        .collect()
}

fn same_pos(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() <= TOL && (a[1] - b[1]).abs() <= TOL
}

/// True when `p` is within `TOL` of the segment `a`-`b` (its ends included).
fn on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (p[0] - (a[0] + d[0] * t), p[1] - (a[1] + d[1] * t));
    dx * dx + dy * dy <= TOL * TOL
}

/// True when `p` lies on the wire `pts` (on one of its segments; a one-point wire is that point).
pub(super) fn on_wire(p: [f32; 2], pts: &[[f32; 2]]) -> bool {
    match pts {
        [only] => same_pos(p, *only),
        _ => pts.windows(2).any(|s| on_segment(p, s[0], s[1])),
    }
}

/// The net of the wire of instance `si` under `at` (the first such wire); None when no wire passes under the
/// point or its net has no name.
fn net_under(uf: &mut Uf, g: &Graph, np: usize, si: usize, at: [f32; 2], root_name: &HashMap<usize, String>) -> Option<String> {
    let wi = g.wires.iter().position(|w| w.sheet == si && on_wire(at, &w.pts))?;
    let root = uf.find(np + wi);
    root_name.get(&root).cloned()
}

/// Resolves the directives of every sheet instance: Parameter Sets to (net, class) and Differential Pair marks
/// to pairs by net name. Each directive is also listed with its net (`Netlist::directives`). Unattached
/// directives and unpaired marks become netlist warnings.
#[allow(clippy::too_many_arguments)]
fn directives(
    sheets: &[SheetRef],
    tree: &hier::Tree,
    g: &Graph,
    uf: &mut Uf,
    np: usize,
    root_name: &HashMap<usize, String>,
    project: &Project,
    nl: &mut Netlist,
) {
    nl.net_classes = project.net_class_list();
    nl.user_net_classes_off = !project.options.class_gen.user_net_classes;
    // (net name, where the mark is) for every Differential Pair mark, in sheet order.
    let mut marks: Vec<(String, SchLocation)> = vec![];
    for (si, node) in tree.nodes.iter().enumerate() {
        let (doc, _, sheet) = sheets[node.doc];
        for p in &sheet.param_sets {
            let at = SchLocation { doc, pos: p.pos };
            let net = net_under(uf, g, np, si, p.pos, root_name);
            match &net {
                Some(net) if p.class.is_empty() => nl.warnings.push((format!("Parameter Set on {net} has no class"), Some(at))),
                Some(net) => nl.net_class_of.push((net.clone(), p.class.clone())),
                None => nl
                    .warnings
                    .push(("Parameter Set is not on a named net: put its stem on a wire".into(), Some(at))),
            }
            nl.directives.push(NlDirective {
                doc,
                pos: p.pos,
                diff: false,
                net: net.unwrap_or_default(),
            });
        }
        for m in &sheet.diff_marks {
            let at = SchLocation { doc, pos: m.pos };
            let net = net_under(uf, g, np, si, m.pos, root_name);
            match &net {
                Some(net) => marks.push((net.clone(), at)),
                None => nl
                    .warnings
                    .push(("Differential Pair mark is not on a named net: put its stem on a wire".into(), Some(at))),
            }
            nl.directives.push(NlDirective {
                doc,
                pos: m.pos,
                diff: true,
                net: net.unwrap_or_default(),
            });
        }
    }
    let mut mark_nets: Vec<String> = vec![];
    for (net, at) in &marks {
        if mark_nets.contains(net) {
            nl.warnings.push((format!("More than one Differential Pair mark on {net}"), Some(at.clone())));
        } else {
            mark_nets.push(net.clone());
        }
    }
    let (pairs, unpaired) = super::pairs::pair_nets(&mark_nets);
    for (name, positive, negative) in pairs {
        nl.diff_pairs.push(super::NlDiffPair { name, positive, negative });
    }
    for (net, at) in &marks {
        if unpaired.contains(net) {
            nl.warnings.push((
                format!("Differential Pair mark on {net} has no partner net (a mark on a net with a matching name)"),
                Some(at.clone()),
            ));
        }
    }
}

/// Designator then pin, both in natural order (R2 before R10).
fn pin_order(a: &PinRef, b: &PinRef) -> Ordering {
    natural_cmp(&a.designator, &b.designator).then_with(|| natural_cmp(&a.pin, &b.pin))
}

/// "A", "A and B", "A, B and C".
fn join_and(list: &[&str]) -> String {
    match list.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Compares strings with runs of digits as numbers ("R2" < "R10"; "A" < "B").
pub(super) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    loop {
        match (i < x.len(), j < y.len()) {
            (false, false) => return Ordering::Equal,
            (false, true) => return Ordering::Less,
            (true, false) => return Ordering::Greater,
            (true, true) => {}
        }
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < x.len() && x[i].is_ascii_digit() {
                i += 1;
            }
            while j < y.len() && y[j].is_ascii_digit() {
                j += 1;
            }
            let (dx, dy) = (trim_zeros(&x[si..i]), trim_zeros(&y[sj..j]));
            let o = dx.len().cmp(&dy.len()).then_with(|| dx.cmp(dy));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            if x[i] != y[j] {
                return x[i].cmp(&y[j]);
            }
            i += 1;
            j += 1;
        }
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let k = d.iter().position(|&c| c != b'0').unwrap_or(d.len());
    &d[k..]
}
