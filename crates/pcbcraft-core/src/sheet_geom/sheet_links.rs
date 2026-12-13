//! Sheet symbols as links to other schematic documents of the project: which documents a sheet symbol
//! may point to (no cycles), the entries it takes from the ports of the child document, and how an
//! entry slides along the edge of its block. Pure functions over plain data; the app feeds them the
//! project's sheets (`project_sheets` in `app/dock.rs`).

use crate::model::{DocKind, Document, EntrySide, PortIo, SheetEntry, SheetSymbol};
use emath::Pos2;
use std::collections::HashSet;

/// A schematic document of the project, as the sheet links see it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetDoc {
    /// Document id (the link of a component sheet is by id).
    pub id: u64,
    /// Document name, e.g. "Power.SchDoc".
    pub name: String,
    /// Ports of the document: name and direction.
    pub ports: Vec<(String, PortIo)>,
    /// Documents its sheet symbols point to.
    pub children: Vec<String>,
}

/// Spacing of the entries on an edge, in sheet units (one grid step of the default grid).
pub const ENTRY_PITCH: f32 = 10.0;

/// Whether `to` can be reached from `from` by following sheet symbols (`from` itself counts).
pub fn reaches(docs: &[SheetDoc], from: &str, to: &str) -> bool {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut todo = vec![from];
    while let Some(name) = todo.pop() {
        if name == to {
            return true;
        }
        if !seen.insert(name) {
            continue;
        }
        if let Some(d) = docs.iter().find(|d| d.name == name) {
            todo.extend(d.children.iter().map(String::as_str));
        }
    }
    false
}

/// The documents a sheet symbol on `current` may point to: every other document of the project from
/// which `current` cannot be reached again (a link to such a document would close a cycle). In the
/// order of `docs`.
pub fn eligible_children(docs: &[SheetDoc], current: &str) -> Vec<String> {
    docs.iter()
        .filter(|d| d.name != current)
        .filter(|d| !reaches(docs, &d.name, current))
        .map(|d| d.name.clone())
        .collect()
}

/// The side an entry of a port of direction `io` starts on: inputs left, outputs right, the rest left.
pub fn default_side(io: PortIo) -> EntrySide {
    match io {
        PortIo::Output => EntrySide::Right,
        _ => EntrySide::Left,
    }
}

/// Brings the entries of `sym` in line with the ports of its child. Entries whose name is a port keep
/// their side and offset (a moved entry stays where it was) and take the port's direction; entries
/// with no port are removed; a port with no entry gets one on its default side, at the first free
/// step from the top of that edge. The block grows when an edge is full. Returns true when anything changed.
pub fn sync_entries(sym: &mut SheetSymbol, ports: &[(String, PortIo)]) -> bool {
    let before = sym.clone();
    let wanted: Vec<&str> = ports.iter().map(|(n, _)| n.as_str()).collect();
    sym.entries.retain(|e| wanted.contains(&e.name.as_str()));
    for e in sym.entries.iter_mut() {
        if let Some((_, io)) = ports.iter().find(|(n, _)| *n == e.name) {
            e.io = *io;
        }
    }
    for (name, io) in ports {
        if sym.entries.iter().any(|e| e.name == *name) {
            continue;
        }
        let side = default_side(*io);
        let offset = first_free_offset(sym, side);
        sym.entries.push(SheetEntry {
            name: name.clone(),
            side,
            offset,
            io: *io,
            len: None,
        });
    }
    grow_to_fit(sym);
    *sym != before
}

/// The first offset on `side` that no entry uses, in steps of `ENTRY_PITCH` from the top-left corner.
pub fn first_free_offset(sym: &SheetSymbol, side: EntrySide) -> f32 {
    let mut k = 1;
    loop {
        let off = ENTRY_PITCH * k as f32;
        if !sym.entries.iter().any(|e| e.side == side && (e.offset - off).abs() < 0.5) {
            return off;
        }
        k += 1;
    }
}

/// Makes the vertical edges tall and the horizontal ones wide enough for their entries.
pub fn grow_to_fit(sym: &mut SheetSymbol) {
    for side in [EntrySide::Left, EntrySide::Right, EntrySide::Top, EntrySide::Bottom] {
        let n = sym.entries.iter().filter(|e| e.side == side).count() as f32;
        let need = ENTRY_PITCH * (n + 1.0);
        let len = if matches!(side, EntrySide::Left | EntrySide::Right) {
            &mut sym.size[1]
        } else {
            &mut sym.size[0]
        };
        if *len < need {
            *len = need;
        }
    }
}

/// Where an entry dragged to `target` sits on the block: the nearest edge, and the offset along it
/// snapped to `grid` and kept within the edge. `pos` is the block's top-left corner.
pub fn slide_target(sym: &SheetSymbol, target: Pos2, grid: f32) -> (EntrySide, f32) {
    let [x, y] = sym.pos;
    let [w, h] = sym.size;
    let (dl, dr, dt, db) = (
        (target.x - x).abs(),
        (target.x - (x + w)).abs(),
        (target.y - y).abs(),
        (target.y - (y + h)).abs(),
    );
    let best = dl.min(dr).min(dt).min(db);
    let side = if best == dl {
        EntrySide::Left
    } else if best == dr {
        EntrySide::Right
    } else if best == dt {
        EntrySide::Top
    } else {
        EntrySide::Bottom
    };
    let (along, len) = match side {
        EntrySide::Left | EntrySide::Right => (target.y - y, h),
        EntrySide::Top | EntrySide::Bottom => (target.x - x, w),
    };
    let g = grid.max(1.0);
    let off = ((along / g).round() * g).clamp(0.0, len);
    (side, off)
}

/// Where entry `ei` of `sym` lands when dragged to `target`: the point is projected on the nearest edge (the
/// edges are tried nearest first), the offset is snapped to `grid` and kept within the edge, and it goes to the free
/// step nearest to it on that edge: a step at least one grid step from every other entry of the edge. None when no
/// edge has a free step.
pub fn place_entry(sym: &SheetSymbol, ei: usize, target: Pos2, grid: f32) -> Option<(EntrySide, f32)> {
    let g = grid.max(1.0);
    let [x, y] = sym.pos;
    let [w, h] = sym.size;
    let mut edges = [
        (EntrySide::Left, (target.x - x).abs()),
        (EntrySide::Right, (target.x - (x + w)).abs()),
        (EntrySide::Top, (target.y - y).abs()),
        (EntrySide::Bottom, (target.y - (y + h)).abs()),
    ];
    edges.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (side, _) in edges {
        let (along, len) = match side {
            EntrySide::Left | EntrySide::Right => (target.y - y, h),
            EntrySide::Top | EntrySide::Bottom => (target.x - x, w),
        };
        let want = ((along / g).round() * g).clamp(0.0, len);
        let others: Vec<f32> = sym
            .entries
            .iter()
            .enumerate()
            .filter(|(k, e)| *k != ei && e.side == side)
            .map(|(_, e)| e.offset)
            .collect();
        let free = |off: f32| others.iter().all(|o| (o - off).abs() >= g - 0.5);
        let steps = (len / g).floor() as i32;
        let best = (0..=steps)
            .map(|k| k as f32 * g)
            .filter(|&c| free(c))
            .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()));
        if let Some(off) = best {
            return Some((side, off));
        }
    }
    None
}

/// Moves entry `e` of `sym` to where `target` lands on the block (see `slide_target`).
pub fn slide_entry(sym: &mut SheetSymbol, e: usize, target: Pos2, grid: f32) {
    let (side, offset) = slide_target(sym, target, grid);
    if let Some(en) = sym.entries.get_mut(e) {
        en.side = side;
        en.offset = offset;
    }
}

/// The schematic documents of a project, as the sheet links see them.
pub fn project_sheets(docs: &[Document]) -> Vec<SheetDoc> {
    docs.iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some(SheetDoc {
                id: d.id,
                name: d.name.clone(),
                ports: s.ports.iter().map(|p| (p.name.clone(), p.io)).collect(),
                children: s.sheet_symbols.iter().map(|x| x.child.clone()).collect(),
            }),
            _ => None,
        })
        .collect()
}

/// A note of the link sync for Messages: (is a warning, text).
pub type LinkNote = (bool, String);

/// The documents a component sheet can link, read before the sync changes anything.
pub struct Target {
    id: u64,
    name: String,
    ports: Vec<(String, PortIo)>,
}

/// The document a component sheet links: by id when it has one (a renamed document keeps its link), else by
/// name. A missing id falls back to the name, so a document deleted and made again with the same name re-links.
pub fn resolve(targets: &[Target], child: &str, doc: u64) -> Option<usize> {
    if doc != 0 {
        if let Some(i) = targets.iter().position(|t| t.id == doc) {
            return Some(i);
        }
    }
    targets.iter().position(|t| t.name.eq_ignore_ascii_case(child))
}

/// Brings every component sheet of a project in line with the document it links (`docs` is the project's
/// documents): the link is kept by document id (a file saved by name is linked on this pass), the displayed name
/// follows the document's name, a missing document leaves the block drawn disabled (`link.missing`), and the
/// entries follow the ports of the document. A port renamed in place keeps its entry; an entry whose port is gone
/// goes, and a wire that ended on it is reported. Returns the notes for Messages (changes only, not every pass).
pub fn sync_project(docs: &mut [Document]) -> Vec<LinkNote> {
    let targets: Vec<Target> = docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some(Target {
                id: d.id,
                name: d.name.clone(),
                ports: s.ports.iter().map(|p| (p.name.clone(), p.io)).collect(),
            }),
            _ => None,
        })
        .collect();
    let mut notes = vec![];
    for doc in docs.iter_mut() {
        let doc_name = doc.name.clone();
        let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
        let ends: Vec<[f32; 2]> = sheet
            .wires
            .iter()
            .flat_map(|w| [w.points.first().copied(), w.points.last().copied()])
            .flatten()
            .collect();
        for sym in sheet.sheet_symbols.iter_mut() {
            if sym.child.is_empty() && sym.link.doc == 0 {
                continue; // drawn, the Component Sheet window has not answered yet
            }
            let Some(t) = resolve(&targets, &sym.child, sym.link.doc) else {
                if !sym.link.missing {
                    sym.link.missing = true;
                    notes.push((
                        true,
                        format!(
                            "{doc_name}: sheet symbol {} links {}, which is not in the project; it is drawn disabled and left out of the netlist",
                            sym.designator, sym.child
                        ),
                    ));
                }
                continue;
            };
            let target = &targets[t];
            if sym.link.missing {
                sym.link.missing = false;
                notes.push((false, format!("{doc_name}: sheet symbol {} links {} again", sym.designator, target.name)));
            }
            sym.link.doc = target.id;
            if sym.child != target.name {
                sym.child = target.name.clone();
            }
            // Renamed ports keep their entry: the port at the same index as before, when the old name is gone.
            let names: Vec<&str> = target.ports.iter().map(|(n, _)| n.as_str()).collect();
            for (i, old) in sym.link.ports.clone().iter().enumerate() {
                let Some(new) = names.get(i) else { break };
                if old != new && !names.contains(&old.as_str()) && !sym.link.ports.contains(&new.to_string()) {
                    for e in sym.entries.iter_mut().filter(|e| e.name == *old) {
                        e.name = new.to_string();
                    }
                }
            }
            // Entries whose port is gone: a wire ending on the entry loses its connection.
            for e in sym.entries.iter().filter(|e| !names.contains(&e.name.as_str())) {
                let at = e.point(sym);
                let hit = ends.iter().any(|p| (p[0] - at[0]).abs() < 0.5 && (p[1] - at[1]).abs() < 0.5);
                if hit {
                    notes.push((
                        true,
                        format!(
                            "{doc_name}: port {} of {} was removed; a wire on sheet symbol {} lost its entry",
                            e.name, target.name, sym.designator
                        ),
                    ));
                }
            }
            sync_entries(sym, &target.ports);
            sym.link.ports = target.ports.iter().map(|(n, _)| n.clone()).collect();
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SheetColours;
    use emath::pos2;

    fn doc(name: &str, children: &[&str]) -> SheetDoc {
        SheetDoc {
            id: 0,
            name: name.into(),
            ports: vec![],
            children: children.iter().map(|c| c.to_string()).collect(),
        }
    }

    fn sym(child: &str) -> SheetSymbol {
        SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: child.into(),
            entries: vec![],
            colours: SheetColours::default(),
            link: Default::default(),
        }
    }

    #[test]
    fn cycle_detection_excludes_the_current_document_and_its_ancestors() {
        // Top -> Mid -> Leaf; Other is unrelated; Leaf -> Top would close a loop.
        let docs = vec![
            doc("Top.SchDoc", &["Mid.SchDoc"]),
            doc("Mid.SchDoc", &["Leaf.SchDoc"]),
            doc("Leaf.SchDoc", &[]),
            doc("Other.SchDoc", &[]),
        ];
        // From Top: Top itself is out; Mid and Leaf and Other are fine.
        assert_eq!(eligible_children(&docs, "Top.SchDoc"), ["Mid.SchDoc", "Leaf.SchDoc", "Other.SchDoc"]);
        // From Leaf: Top and Mid already reach Leaf, so neither may be picked; Other can.
        assert_eq!(eligible_children(&docs, "Leaf.SchDoc"), ["Other.SchDoc"]);
        // From Mid: Top reaches Mid, Leaf is below Mid (picking it is fine), Other is fine.
        assert_eq!(eligible_children(&docs, "Mid.SchDoc"), ["Leaf.SchDoc", "Other.SchDoc"]);
    }

    #[test]
    fn cycle_detection_follows_indirect_links() {
        let docs = vec![
            doc("A.SchDoc", &[]),
            doc("B.SchDoc", &["C.SchDoc"]),
            doc("C.SchDoc", &["D.SchDoc"]),
            doc("D.SchDoc", &[]),
        ];
        // A is picked from D only if D cannot reach A; D reaches nothing, so A is fine from D.
        assert!(reaches(&docs, "B.SchDoc", "D.SchDoc"));
        assert!(!reaches(&docs, "D.SchDoc", "B.SchDoc"));
        // From D, B reaches D through C: not allowed.
        assert!(!eligible_children(&docs, "D.SchDoc").contains(&"B.SchDoc".to_string()));
        assert!(eligible_children(&docs, "D.SchDoc").contains(&"A.SchDoc".to_string()));
    }

    #[test]
    fn sync_takes_one_entry_per_port_on_its_default_side() {
        let mut s = sym("Child.SchDoc");
        let ports = vec![
            ("VIN".to_string(), PortIo::Input),
            ("VOUT".into(), PortIo::Output),
            ("EN".into(), PortIo::Bidirectional),
        ];
        assert!(sync_entries(&mut s, &ports));
        assert_eq!(s.entries.len(), 3);
        let vin = &s.entries[0];
        assert_eq!((vin.name.as_str(), vin.side, vin.io), ("VIN", EntrySide::Left, PortIo::Input));
        let vout = &s.entries[1];
        assert_eq!((vout.side, vout.io), (EntrySide::Right, PortIo::Output));
        assert_eq!(s.entries[2].side, EntrySide::Left);
        // Entries on one edge do not share an offset.
        assert_ne!(s.entries[0].offset, s.entries[2].offset);
        // Syncing again changes nothing.
        assert!(!sync_entries(&mut s, &ports));
    }

    #[test]
    fn sync_keeps_moved_entries_removes_orphans_and_adds_new_ports() {
        let mut s = sym("Child.SchDoc");
        s.entries = vec![
            SheetEntry {
                name: "VIN".into(),
                side: EntrySide::Top,
                offset: 20.0,
                io: PortIo::Unspecified,
                len: None,
            },
            SheetEntry {
                name: "GONE".into(),
                side: EntrySide::Left,
                offset: 10.0,
                io: PortIo::Input,
                len: None,
            },
        ];
        let ports = vec![("VIN".to_string(), PortIo::Input), ("NEW".into(), PortIo::Output)];
        assert!(sync_entries(&mut s, &ports));
        assert_eq!(s.entries.len(), 2);
        // VIN kept its side and offset and took the port's direction.
        let vin = s.entries.iter().find(|e| e.name == "VIN").unwrap();
        assert_eq!((vin.side, vin.offset, vin.io), (EntrySide::Top, 20.0, PortIo::Input));
        assert!(s.entries.iter().all(|e| e.name != "GONE"));
        let new = s.entries.iter().find(|e| e.name == "NEW").unwrap();
        assert_eq!(new.side, EntrySide::Right);
    }

    #[test]
    fn entries_on_one_edge_grow_the_block() {
        let mut s = sym("Child.SchDoc");
        s.size = [60.0, 20.0];
        let ports: Vec<(String, PortIo)> = (0..4).map(|k| (format!("P{k}"), PortIo::Input)).collect();
        sync_entries(&mut s, &ports);
        assert!(s.size[1] >= ENTRY_PITCH * 5.0, "left edge holds four entries: {}", s.size[1]);
        assert!(s.entries.iter().all(|e| e.offset <= s.size[1]));
    }

    #[test]
    fn a_dragged_entry_snaps_to_the_nearest_edge_and_grid_step() {
        let s = sym("Child.SchDoc"); // block 100..160 x 100..140
                                     // Near the left edge, 23 units down: snaps to 20 on the left.
        assert_eq!(slide_target(&s, pos2(101.0, 123.0), 10.0), (EntrySide::Left, 20.0));
        // Near the right edge: right side, 14 down snaps to 10.
        assert_eq!(slide_target(&s, pos2(158.0, 114.0), 10.0), (EntrySide::Right, 10.0));
        // Near the bottom: along x, 37 from the left snaps to 40.
        assert_eq!(slide_target(&s, pos2(137.0, 139.0), 10.0), (EntrySide::Bottom, 40.0));
        // Past the corner the offset is clamped to the edge.
        assert_eq!(slide_target(&s, pos2(90.0, 99.0), 10.0), (EntrySide::Top, 0.0));
    }

    fn two_entries(top: f32) -> SheetSymbol {
        // Block 100..160 x 100..140; entry 0 (the one dragged) on the left at 10, entry 1 on the top at `top`.
        let mut s = sym("Child.SchDoc");
        s.entries = vec![
            SheetEntry {
                name: "A".into(),
                side: EntrySide::Left,
                offset: 10.0,
                io: PortIo::Input,
                len: None,
            },
            SheetEntry {
                name: "B".into(),
                side: EntrySide::Top,
                offset: top,
                io: PortIo::Input,
                len: None,
            },
        ];
        s
    }

    #[test]
    fn a_dragged_entry_projects_onto_the_nearest_side_whatever_the_point() {
        let s = two_entries(30.0);
        // Above the top edge, 52 from the left: the top side at 50.
        assert_eq!(place_entry(&s, 0, pos2(152.0, 97.0), 10.0), Some((EntrySide::Top, 50.0)));
        // Past the right edge, 23 down: right side at 20.
        assert_eq!(place_entry(&s, 0, pos2(170.0, 123.0), 10.0), Some((EntrySide::Right, 20.0)));
        // Far outside below the block: the bottom side, the offset clamped to its end.
        assert_eq!(place_entry(&s, 0, pos2(400.0, 300.0), 10.0), Some((EntrySide::Bottom, 60.0)));
    }

    #[test]
    fn a_dragged_entry_never_lands_on_another_entry() {
        let s = two_entries(30.0);
        // Dropped on the top entry's step (30): the nearest free steps are 20 and 40 (both one grid step away).
        let (side, off) = place_entry(&s, 0, pos2(130.0, 99.0), 10.0).unwrap();
        assert_eq!(side, EntrySide::Top);
        assert!(off == 20.0 || off == 40.0, "{off}");
        // Ignoring the dragged entry itself: dropped on its own step it stays there.
        let (side, off) = place_entry(&s, 0, pos2(100.0, 110.0), 10.0).unwrap();
        assert_eq!((side, off), (EntrySide::Left, 10.0));
    }

    #[test]
    fn a_dragged_entry_moves_to_the_next_edge_when_its_own_is_full() {
        // The top edge (width 60, steps 0..=60) is taken at every step by other entries except 0: no room there.
        let mut s = sym("Child.SchDoc");
        s.entries = vec![SheetEntry {
            name: "A".into(),
            side: EntrySide::Left,
            offset: 10.0,
            io: PortIo::Input,
            len: None,
        }];
        for k in 0..=6 {
            s.entries.push(SheetEntry {
                name: format!("T{k}"),
                side: EntrySide::Top,
                offset: 10.0 * k as f32,
                io: PortIo::Input,
                len: None,
            });
        }
        // Nearest to the top, but the top is full: the left edge (free) takes it, at the corner the point projects to.
        assert_eq!(place_entry(&s, 0, pos2(130.0, 99.0), 10.0), Some((EntrySide::Left, 0.0)));
        // With every edge full there is no place: None.
        // The block is 60 x 40: the vertical edges have steps 0..=40, the horizontal ones 0..=60. Entry 0 is the one
        // dragged; every step of every edge is taken by another entry.
        let mut full = sym("Child.SchDoc");
        full.entries.push(SheetEntry {
            name: "DRAG".into(),
            side: EntrySide::Left,
            offset: 0.0,
            io: PortIo::Input,
            len: None,
        });
        for (side, steps) in [(EntrySide::Left, 4), (EntrySide::Right, 4), (EntrySide::Top, 6), (EntrySide::Bottom, 6)] {
            for k in 0..=steps {
                full.entries.push(SheetEntry {
                    name: format!("{side:?}{k}"),
                    side,
                    offset: 10.0 * k as f32,
                    io: PortIo::Input,
                    len: None,
                });
            }
        }
        assert_eq!(place_entry(&full, 0, pos2(130.0, 99.0), 10.0), None);
    }

    #[test]
    fn slide_entry_moves_only_along_the_edges() {
        let mut s = sym("Child.SchDoc");
        s.entries = vec![SheetEntry {
            name: "A".into(),
            side: EntrySide::Left,
            offset: 10.0,
            io: PortIo::Input,
            len: None,
        }];
        slide_entry(&mut s, 0, pos2(120.0, 140.0), 10.0);
        assert_eq!((s.entries[0].side, s.entries[0].offset), (EntrySide::Bottom, 20.0));
        // Any point lands on an edge, with an offset inside that edge.
        for k in 0..40 {
            let p = pos2(80.0 + k as f32 * 2.0, 90.0 + (k % 7) as f32 * 8.0);
            let (side, off) = slide_target(&s, p, 10.0);
            let len = if matches!(side, EntrySide::Left | EntrySide::Right) {
                s.size[1]
            } else {
                s.size[0]
            };
            assert!((0.0..=len).contains(&off), "{side:?} {off}");
        }
    }

    #[test]
    fn a_symbol_saved_without_colours_reads_the_defaults() {
        let json = r#"{"pos":[1.0,2.0],"size":[60.0,40.0],"designator":"U1","child":"A.SchDoc"}"#;
        let s: SheetSymbol = serde_json::from_str(json).unwrap();
        assert_eq!(s.colours, SheetColours::default());
        assert!(s.entries.is_empty());
        assert_eq!(SheetColours::default().fill, [0xb8, 0xf0, 0xb8]);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::model::{Port, Sheet, SheetColours, SheetLink};

    fn child_doc(id: u64, name: &str, ports: &[(&str, PortIo)]) -> Document {
        let mut s = Sheet::default();
        s.ports = ports
            .iter()
            .enumerate()
            .map(|(k, (n, io))| Port {
                locked: false,
                pos: [0.0, 10.0 * k as f32],
                name: (*n).into(),
                io: *io,
                rot: 0,
                width: 40.0,
                style: None,
            })
            .collect();
        Document {
            id,
            name: name.into(),
            kind: DocKind::Sheet(Box::new(s)),
        }
    }

    /// Top.SchDoc (id 1) with one component sheet linking `child` (by `linked` id), and the child (id 2).
    fn project(child: &str, linked: u64, ports: &[(&str, PortIo)]) -> Vec<Document> {
        let mut top = Sheet::default();
        top.sheet_symbols.push(SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "S1".into(),
            child: child.into(),
            entries: vec![],
            colours: SheetColours::default(),
            link: SheetLink {
                doc: linked,
                order: 1,
                ..Default::default()
            },
        });
        vec![
            Document {
                id: 1,
                name: "Top.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(top)),
            },
            child_doc(2, child, ports),
        ]
    }

    fn top(docs: &[Document]) -> &SheetSymbol {
        match &docs[0].kind {
            DocKind::Sheet(s) => &s.sheet_symbols[0],
            _ => unreachable!(),
        }
    }

    fn top_mut(docs: &mut [Document]) -> &mut SheetSymbol {
        match &mut docs[0].kind {
            DocKind::Sheet(s) => &mut s.sheet_symbols[0],
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_renamed_document_keeps_its_link_and_the_block_takes_the_new_name() {
        let mut docs = project("Old.SchDoc", 2, &[("IN", PortIo::Input)]);
        sync_project(&mut docs);
        assert_eq!(top(&docs).child, "Old.SchDoc");
        docs[1].name = "New.SchDoc".into();
        let notes = sync_project(&mut docs);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(top(&docs).child, "New.SchDoc");
        assert_eq!(top(&docs).link.doc, 2);
        assert!(top(&docs).entries.iter().any(|e| e.name == "IN"));
    }

    #[test]
    fn a_file_saved_by_name_is_linked_by_id_on_load() {
        let mut docs = project("Child.SchDoc", 0, &[("IN", PortIo::Input)]);
        sync_project(&mut docs);
        assert_eq!(top(&docs).link.doc, 2);
    }

    #[test]
    fn a_renamed_port_keeps_its_entry_position() {
        let mut docs = project("Child.SchDoc", 2, &[("IN", PortIo::Input)]);
        sync_project(&mut docs);
        top_mut(&mut docs).entries[0].offset = 30.0;
        top_mut(&mut docs).entries[0].side = EntrySide::Right;
        if let DocKind::Sheet(s) = &mut docs[1].kind {
            s.ports[0].name = "INPUT".into();
        }
        sync_project(&mut docs);
        let e = &top(&docs).entries;
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].name.as_str(), e[0].side, e[0].offset), ("INPUT", EntrySide::Right, 30.0));
    }

    #[test]
    fn a_deleted_document_disables_the_block_once_and_a_returning_one_reactivates_it() {
        let mut docs = project("Child.SchDoc", 2, &[("IN", PortIo::Input)]);
        sync_project(&mut docs);
        docs.remove(1);
        let notes = sync_project(&mut docs);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].0, "a warning");
        assert!(top(&docs).link.missing);
        assert!(sync_project(&mut docs).is_empty(), "no repeat while it stays missing");
        docs.push(child_doc(2, "Child.SchDoc", &[("IN", PortIo::Input)]));
        let notes = sync_project(&mut docs);
        assert_eq!(notes.len(), 1);
        assert!(!top(&docs).link.missing);
    }

    #[test]
    fn a_wire_on_a_removed_port_warns_and_the_entry_goes() {
        let mut docs = project("Child.SchDoc", 2, &[("IN", PortIo::Input)]);
        sync_project(&mut docs);
        let at = top(&docs).entries[0].point(top(&docs));
        if let DocKind::Sheet(s) = &mut docs[0].kind {
            s.wires.push(crate::model::Wire {
                color: None,
                locked: false,
                width: Default::default(),
                points: vec![[at[0] - 10.0, at[1]], at],
                net_no: 0,
            });
        }
        if let DocKind::Sheet(s) = &mut docs[1].kind {
            s.ports.clear();
        }
        let notes = sync_project(&mut docs);
        assert!(notes.iter().any(|(w, t)| *w && t.contains("lost its entry")), "{notes:?}");
        assert!(top(&docs).entries.is_empty());
    }

    #[test]
    fn an_unlinked_block_waiting_for_its_window_is_left_alone() {
        let mut docs = project("", 0, &[("IN", PortIo::Input)]);
        let notes = sync_project(&mut docs);
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!top(&docs).link.missing);
    }
}
