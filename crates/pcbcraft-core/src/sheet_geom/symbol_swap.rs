//! Swapping the symbol of a placed part for another symbol (the KiCad import, the library update), with its pins
//! joined again. `swap_symbol` is transactional: the part moves by a candidate shift, the moved pins are rerouted
//! (`reroute`), and the swap is kept only when no pin lands on another net and the connectivity of the sheet is the
//! same as before. The designator and the comment keep their places on the sheet.

use crate::library::Library;
use crate::model::{DocKind, Document, Project, Sheet, SymbolDef};
use crate::netlist::Netlist;
use crate::sheet_geom::part_text::{self, PartTextKind};
use crate::sheet_geom::reroute::{best_offset, reroute_pin, NetCtx, PinOutcome};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Two points are the same point (positions from different float paths differ by rounding only).
const SAME_PT: f32 = 0.01;

pub(crate) fn same_pt(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < SAME_PT && (a[1] - b[1]).abs() < SAME_PT
}

/// The pins of a placed part in sheet coordinates, as (pin number, tip), in definition order.
pub(crate) fn pin_table(sheet: &Sheet, p: &crate::model::Part) -> Vec<(String, [f32; 2])> {
    let Some(def) = sheet.symbol_of(p) else { return vec![] };
    let numbers: Vec<String> = def.view(p.alt, p.part).pins.iter().map(|pd| pd.number.clone()).collect();
    numbers
        .into_iter()
        .zip(crate::sheet_geom::pins_world(sheet, p).into_iter().map(|q| [q.x, q.y]))
        .collect()
}

/// The pins of part `i` as (pad, tip): a pin's pad is the one its pin map gives it (its number when the map has none).
pub(crate) fn pads(sheet: &Sheet, i: usize, pin_map: &[(String, String)]) -> Vec<(String, [f32; 2])> {
    let p = sheet.parts[i].clone();
    pin_table(sheet, &p)
        .into_iter()
        .map(|(num, at)| {
            let pad = pin_map
                .iter()
                .find(|(pin, _)| *pin == num)
                .map(|(_, pad)| pad.clone())
                .unwrap_or_else(|| num.clone());
            (pad, at)
        })
        .collect()
}

/// The netlist of one sheet of the project, alone: `shell` is the project without its documents.
pub(crate) fn sheet_netlist(sheet: &Sheet, doc: u64, shell: &Project, used: &Library) -> Netlist {
    let mut project = shell.clone();
    project.docs.push(Document {
        id: doc,
        name: String::new(),
        kind: DocKind::Sheet(Box::new(sheet.clone())),
    });
    crate::netlist::extract(&project, used)
}

/// The nets of a netlist as (name, nodes), a node being (designator, pad). The pad is the pin mapped through the
/// component's pin map when the netlist has one.
pub(crate) fn node_groups(nl: &Netlist) -> Vec<(String, BTreeSet<(String, String)>)> {
    let maps: HashMap<&str, &Vec<(String, String)>> = nl.components.iter().map(|c| (c.designator.as_str(), &c.pin_map)).collect();
    nl.nets
        .iter()
        .filter(|n| !n.pins.is_empty())
        .map(|n| {
            let set = n
                .pins
                .iter()
                .map(|p| {
                    let pad = maps
                        .get(p.designator.as_str())
                        .and_then(|m| m.iter().find(|(pin, _)| *pin == p.pin).map(|(_, pad)| pad.clone()))
                        .unwrap_or_else(|| p.pin.clone());
                    (p.designator.clone(), pad)
                })
                .collect();
            (n.name.clone(), set)
        })
        .collect()
}

/// The KiCad nets whose pins are not on the same nets after the swaps (split, or joined with another net), as
/// "net NAME (designators)".
pub(crate) fn connectivity_changes(before: &Netlist, after: &Netlist) -> Vec<String> {
    let b = node_groups(before);
    let a = node_groups(after);
    let a_of: HashMap<&(String, String), usize> = a.iter().enumerate().flat_map(|(j, (_, set))| set.iter().map(move |n| (n, j))).collect();
    let b_of: HashMap<&(String, String), usize> = b.iter().enumerate().flat_map(|(i, (_, set))| set.iter().map(move |n| (n, i))).collect();
    let mut changed: BTreeSet<usize> = BTreeSet::new();
    for (i, (_, set)) in b.iter().enumerate() {
        let groups: BTreeSet<Option<usize>> = set.iter().map(|n| a_of.get(n).copied()).collect();
        let whole = groups.len() == 1 && groups.iter().flatten().next().is_some_and(|&j| a[j].1 == *set);
        if !whole {
            changed.insert(i);
        }
    }
    for (_, set) in a.iter() {
        let groups: BTreeSet<Option<usize>> = set.iter().map(|n| b_of.get(n).copied()).collect();
        if groups.len() > 1 {
            changed.extend(groups.into_iter().flatten());
        }
    }
    changed
        .into_iter()
        .map(|i| {
            let (name, set) = &b[i];
            let des: BTreeSet<&str> = set.iter().map(|(d, _)| d.as_str()).collect();
            format!("net {name} ({})", des.into_iter().collect::<Vec<_>>().join(", "))
        })
        .collect()
}

/// What `swap_symbol` did with one part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwapResult {
    /// The part has the new symbol (the sheet is changed); false when the sheet is left as it was.
    pub swapped: bool,
    /// Some moved pin is joined by a wire.
    pub rerouted: bool,
    /// Some moved pin is joined by net labels.
    pub labelled: bool,
    /// Why the swap was not made: the first connectivity change, or the pin that cannot be joined.
    pub reason: Option<String>,
}

/// The sheet with part `i` given the symbol `new_def` and the mirror, moved by `shift` (the symbol is added to the
/// sheet's definitions under its own name).
fn place(snap: &Sheet, i: usize, new_def: &SymbolDef, mirror: (bool, bool), shift: [f32; 2]) -> Sheet {
    let mut s = snap.clone();
    s.symbols.insert(new_def.name.clone(), new_def.clone());
    let part = &mut s.parts[i];
    part.symbol = new_def.name.clone();
    // The library symbol is not mirrored: the mirror goes on the part before its new pins are read.
    part.mirror_x |= mirror.0;
    part.mirror_y |= mirror.1;
    part.pos = [part.pos[0] + shift[0], part.pos[1] + shift[1]];
    s
}

/// Gives part `i` of the sheet of document `doc` the symbol `new_def` (with the pin map `pin_map` of its component)
/// and joins its moved pins again (`reroute`). The part is shifted by the first candidate shift that works: the mean
/// pin shift (`best_offset`), then, for each pin, the shift that puts its new tip exactly on its old tip. A candidate
/// works when no moved pin cannot be joined and the connectivity of the sheet does not change. The designator and
/// the comment keep their anchor points. When no candidate works, the sheet is left as it was.
///
/// The caller gives the part its new component first, so the pads read as they will.
#[allow(clippy::too_many_arguments)]
pub fn swap_symbol(
    sheet: &mut Sheet,
    i: usize,
    doc: u64,
    new_def: &SymbolDef,
    pin_map: &[(String, String)],
    mirror: (bool, bool),
    shell: &Project,
    used: &Library,
    taken: &mut HashSet<String>,
) -> SwapResult {
    let snap = sheet.clone();
    let base_nl = sheet_netlist(&snap, doc, shell, used);
    let old = pads(&snap, i, &[]);
    // The anchor points of the texts before the swap (only the texts that are drawn).
    let anchors: Vec<(PartTextKind, [f32; 2])> = [PartTextKind::Designator, PartTextKind::Comment]
        .into_iter()
        .filter_map(|kind| part_text::placed(&snap, i, kind).map(|(_, at)| (kind, at)))
        .collect();
    // The candidate shifts, without duplicates: the mean shift first, then one shift per pin matched by pad.
    let new0 = pads(&place(&snap, i, new_def, mirror, [0.0, 0.0]), i, pin_map);
    let mut shifts: Vec<[f32; 2]> = vec![best_offset(&old, &new0)];
    for (pad, old_tip) in &old {
        if let Some((_, new_tip)) = new0.iter().find(|(p, _)| p == pad) {
            shifts.push([old_tip[0] - new_tip[0], old_tip[1] - new_tip[1]]);
        }
    }
    let mut uniq: Vec<[f32; 2]> = vec![];
    for s in shifts {
        if !uniq.iter().any(|q| same_pt(*q, s)) {
            uniq.push(s);
        }
    }
    let mut first_reason: Option<String> = None;
    for shift in uniq {
        let mut cand = place(&snap, i, new_def, mirror, shift);
        let new = pads(&cand, i, pin_map);
        let mut ctx = NetCtx::build(&snap, &base_nl, i, taken.clone());
        ctx.add_pins(&new);
        let mut out = SwapResult::default();
        let mut failed: Option<String> = None;
        for (pad, old_tip) in &old {
            let Some((_, new_tip)) = new.iter().find(|(p, _)| p == pad) else { continue };
            if same_pt(*old_tip, *new_tip) {
                continue;
            }
            match reroute_pin(&mut cand, i, pad, *old_tip, *new_tip, &mut ctx) {
                PinOutcome::Wired => out.rerouted = true,
                PinOutcome::Labelled => out.labelled = true,
                PinOutcome::Failed => {
                    if failed.is_none() {
                        failed = Some(pad.clone());
                    }
                }
            }
        }
        let after = sheet_netlist(&cand, doc, shell, used);
        let changes = connectivity_changes(&base_nl, &after);
        let reason = match (&failed, changes.first()) {
            (Some(pad), _) => Some(format!("pin {pad} cannot be joined")),
            (None, Some(change)) => Some(change.clone()),
            (None, None) => None,
        };
        match reason {
            None => {
                // The texts keep their anchor points: their offsets are the anchors' differences from the new spots.
                for (kind, at) in &anchors {
                    if let Some(spot) = part_text::default_spot(&cand, i, *kind) {
                        let off = Some([at[0] - spot.at[0], at[1] - spot.at[1]]);
                        match kind {
                            PartTextKind::Designator => cand.parts[i].designator_offset = off,
                            PartTextKind::Comment => cand.parts[i].comment_offset = off,
                        }
                    }
                }
                *sheet = cand;
                *taken = ctx.taken;
                out.swapped = true;
                return out;
            }
            Some(r) => {
                if first_reason.is_none() {
                    first_reason = Some(r);
                }
            }
        }
    }
    SwapResult {
        reason: first_reason,
        ..SwapResult::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Part, Wire};
    use crate::sheet_geom::part_text::PartTextKind;
    use std::path::PathBuf;

    fn wire(a: [f32; 2], b: [f32; 2]) -> Wire {
        Wire {
            points: vec![a, b],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        }
    }

    fn empty_library() -> Library {
        Library {
            dir: PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            mem_types: None,
            persist: false,
            last_error: None,
        }
    }

    /// The real case: a vertical 2-pin capacitor at (100, 100) (rotated), its symbol pins at ±40 and the new symbol's
    /// at ±30. Each old tip has a wire of its own net going away from the part. With `blocked`, wires of another net
    /// cross the pin line at the points where every candidate shift would put a new tip; otherwise only the point
    /// 10 units from pin 1's old tip, where the unshifted new tip falls, is crossed.
    /// Returns the sheet, the new symbol, the shell project and the library.
    fn real_case(blocked: bool) -> (Sheet, SymbolDef, Project, Library) {
        let mut sheet = Sheet {
            parts: vec![Part {
                symbol: "Resistor".into(),
                pos: [100.0, 100.0],
                rot: 3,
                designator: "C1".into(),
                value: "100n".into(),
                ..Default::default()
            }],
            ..Sheet::default()
        };
        sheet.ensure_defs();
        let old = sheet.symbols.get_mut("Resistor").unwrap();
        for pd in old.pins.iter_mut() {
            pd.pos = [pd.pos[0] * 2.0, pd.pos[1] * 2.0];
        }
        let mut new_def = sheet.symbols["Resistor"].clone();
        new_def.name = "C_100nF_0402_50V".into();
        for pd in new_def.pins.iter_mut() {
            pd.pos = [pd.pos[0] * 0.75, pd.pos[1] * 0.75];
        }
        let c = [100.0, 100.0];
        let tips = pin_table(&sheet, &sheet.parts[0]);
        let (t1, t2) = (tips[0].1, tips[1].1);
        for t in [t1, t2] {
            sheet.wires.push(wire(t, [t[0] + (t[0] - c[0]) * 0.5, t[1] + (t[1] - c[1]) * 0.5]));
        }
        // Points of the pin line: P1 is 10 units from pin 1's old tip towards the centre (the unshifted new tip of pin 1).
        // Q and R are where the new tips of pin 2 and pin 1 fall under the other candidate shifts.
        let p1 = [t1[0] + (c[0] - t1[0]) * 0.25, t1[1] + (c[1] - t1[1]) * 0.25];
        let mut points = vec![p1];
        if blocked {
            points.push([c[0] + (t2[0] - c[0]) * 0.5, c[1] + (t2[1] - c[1]) * 0.5]);
            points.push([c[0] + (t1[0] - c[0]) * 0.5, c[1] + (t1[1] - c[1]) * 0.5]);
        }
        // The pin line is vertical or horizontal (the part is rotated by quarter turns): the blockers cross it.
        let across = if (t1[0] - c[0]).abs() < 1e-3 { [1.0, 0.0] } else { [0.0, 1.0] };
        for p in points {
            let (a, b) = (
                [p[0] - 10.0 * across[0], p[1] - 10.0 * across[1]],
                [p[0] + 10.0 * across[0], p[1] + 10.0 * across[1]],
            );
            sheet.wires.push(wire(a, b));
        }
        let shell = Project::new("Test.PrjPcb".into());
        (sheet, new_def, shell, empty_library())
    }

    #[test]
    fn anchored_shift_joins_the_pins_and_keeps_the_connectivity() {
        let (mut sheet, new_def, shell, used) = real_case(false);
        let before = sheet.clone();
        let t1 = pin_table(&before, &before.parts[0])[0].1;
        let c = [100.0, 100.0];
        let nl_before = sheet_netlist(&before, 1, &shell, &used);
        let r = swap_symbol(&mut sheet, 0, 1, &new_def, &[], (false, false), &shell, &used, &mut HashSet::new());
        assert!(r.swapped, "{r:?}");
        assert_eq!(r.reason, None);
        assert_eq!(sheet.parts[0].symbol, "C_100nF_0402_50V");
        let nl_after = sheet_netlist(&sheet, 1, &shell, &used);
        assert!(connectivity_changes(&nl_before, &nl_after).is_empty());

        // The part moved 10 units towards pin 1.
        let moved = [sheet.parts[0].pos[0] - c[0], sheet.parts[0].pos[1] - c[1]];
        let towards1 = [(t1[0] - c[0]) * 0.25, (t1[1] - c[1]) * 0.25];
        assert!(same_pt(moved, towards1), "moved {moved:?}, expected {towards1:?}");
        // Pin 1's new tip is its old tip.
        let tip1_after = pin_table(&sheet, &sheet.parts[0])[0].1;
        assert!(same_pt(tip1_after, t1), "{tip1_after:?} {t1:?}");
        // The designator keeps its anchor point.
        let at_before = crate::sheet_geom::part_text::placed(&before, 0, PartTextKind::Designator).unwrap().1;
        let at_after = crate::sheet_geom::part_text::placed(&sheet, 0, PartTextKind::Designator).unwrap().1;
        assert!(same_pt(at_before, at_after), "{at_before:?} {at_after:?}");
    }

    #[test]
    fn blocked_candidates_leave_the_sheet_as_it_was() {
        // Wires of another net on every candidate's pin tip: the mean shift, the pin 1 shift and the pin 2 shift.
        let (mut sheet, new_def, shell, used) = real_case(true);
        let before = sheet.clone();
        let res = swap_symbol(&mut sheet, 0, 1, &new_def, &[], (false, false), &shell, &used, &mut HashSet::new());
        assert!(!res.swapped, "{res:?}");
        assert!(res.reason.is_some());
        assert_eq!(serde_json::to_string(&sheet).unwrap(), serde_json::to_string(&before).unwrap());
    }
}
