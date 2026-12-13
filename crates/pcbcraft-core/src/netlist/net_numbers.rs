//! Persistent schematic net numbers (Net1, Net2, ...).
//!
//! Every schematic wire carries a number (`Wire::net_no`); a net that has no user name is named after the
//! smallest number of its wires (see `extract_build`). The numbers belong to the wires, not to the pins, so
//! editing the wires of a net keeps its name and the board's nets and ECO links keep matching.
//!
//! `assign_net_numbers` gives numbers to the wires that have none:
//! - a wire connected to numbered wires (same sheet, touching by geometry) takes the smallest of their
//!   numbers, so a new wire joins the net it is drawn on;
//! - otherwise it takes the next value of `Project::next_net_no`.
//!
//! Numbers are then made unique project-wide: when two separate groups of wires end up with the same
//! smallest number (a split, a paste, a copied sheet), the group that holds the first such wire in document
//! order keeps it and every other group gets a fresh number. The function is idempotent: numbered wires
//! keep their numbers unless a duplicate has to be resolved.

use super::extract_build::on_wire;
use crate::model::{DocKind, Project, Wire};
use std::collections::{BTreeMap, HashSet};

/// True when two wires touch: a vertex of one lies on the other (ends, corners, T joins).
fn touch(a: &Wire, b: &Wire) -> bool {
    a.points.iter().any(|&v| on_wire(v, &b.points)) || b.points.iter().any(|&v| on_wire(v, &a.points))
}

/// The bounding box of a wire, grown by a little so that touching wires overlap.
fn bounds(w: &Wire) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in &w.points {
        b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
    }
    [b[0] - 0.02, b[1] - 0.02, b[2] + 0.02, b[3] + 0.02]
}

fn boxes_meet(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// The groups of touching wires of one sheet. Each group lists wire indices in ascending order; the groups
/// are ordered by their first wire. Wires without points are left out.
fn groups(wires: &[Wire]) -> Vec<Vec<usize>> {
    let n = wires.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let boxes: Vec<[f32; 4]> = wires.iter().map(bounds).collect();
    for a in 0..n {
        if wires[a].points.is_empty() {
            continue;
        }
        for b in a + 1..n {
            if wires[b].points.is_empty() || !boxes_meet(boxes[a], boxes[b]) || !touch(&wires[a], &wires[b]) {
                continue;
            }
            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
            if ra != rb {
                parent[rb.max(ra)] = ra.min(rb);
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, w) in wires.iter().enumerate() {
        if !w.points.is_empty() {
            let r = find(&mut parent, i);
            by_root.entry(r).or_default().push(i);
        }
    }
    let mut out: Vec<Vec<usize>> = by_root.into_values().collect();
    out.sort_by_key(|g| g[0]);
    out
}

/// Numbers the wires of every sheet of `project` (see the module docs). Changes nothing when every wire is
/// numbered and no two groups share a number.
pub fn assign_net_numbers(project: &mut Project) {
    let mut next = project.next_net_no;
    let mut fresh = || {
        next += 1;
        next
    };
    let mut sheets: Vec<&mut Vec<Wire>> = project
        .docs
        .iter_mut()
        .filter_map(|d| match &mut d.kind {
            DocKind::Sheet(s) => Some(&mut s.wires),
            _ => None,
        })
        .collect();
    // 1. Unnumbered wires join the smallest number of the numbered wires they touch, or take a fresh one.
    for wires in sheets.iter_mut() {
        let wires: &mut Vec<Wire> = wires;
        for g in groups(wires) {
            let existing = g.iter().map(|&i| wires[i].net_no).filter(|&n| n > 0).min();
            let n = match existing {
                Some(n) => n,
                None => fresh(),
            };
            for &i in &g {
                if wires[i].net_no == 0 {
                    wires[i].net_no = n;
                }
            }
        }
    }
    // 2. Each number names one group in the whole project: the first group in document order keeps it,
    // the others get a fresh number.
    let mut taken: HashSet<u32> = HashSet::new();
    for wires in sheets.iter_mut() {
        let wires: &mut Vec<Wire> = wires;
        for g in groups(wires) {
            let min = g.iter().map(|&i| wires[i].net_no).min().unwrap_or(0);
            if min == 0 || taken.insert(min) {
                continue;
            }
            let n = fresh();
            for &i in &g {
                wires[i].net_no = n;
            }
        }
    }
    drop(fresh);
    project.next_net_no = next;
}

/// `assign_net_numbers` for every project of the workspace (the app calls it where it assigns part uids).
pub fn assign_all(ws: &mut crate::model::Workspace) {
    for project in &mut ws.projects {
        assign_net_numbers(project);
    }
}
