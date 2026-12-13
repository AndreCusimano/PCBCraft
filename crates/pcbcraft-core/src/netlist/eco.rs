//! Engineering change orders between a netlist (schematic side) and a board.
//!
//! Matching: a netlist component is the board footprint whose `sch_uid` is its `part_uid`; when no
//! footprint is linked yet, an unlinked footprint (`sch_uid == 0`) with the same designator is used
//! (and linked by `apply`). Board footprints linked to a part that is no longer in the netlist are
//! removed; unlinked footprints that match nothing (mounting holes, logos) are left alone.
//!
//! Designators in the changes are the netlist's (the new ones). `apply` runs the changes in order,
//! and the order from `diff` makes that safe: removals, then designator changes, then additions,
//! then nets, then pads. Each change finds its footprint through the netlist's `part_uid`.

use super::{Netlist, NlComponent};
use crate::library::Library;
use crate::model::{DiffPair, EcoGenOptions, EcoModType, Footprint, FootprintDef, NetClass, NetId, Pcb, Room};
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EcoChange {
    AddComponent {
        part_uid: u64,
        designator: String,
        footprint: String,
        comment: String,
        component: String,
    },
    RemoveComponent {
        designator: String,
    },
    /// Footprint linked to the part but with another definition.
    ChangeFootprint {
        designator: String,
        from: String,
        to: String,
    },
    /// Linked by uid but the designator differs (annotation changed on the schematic).
    ChangeDesignator {
        from: String,
        to: String,
    },
    ChangeComment {
        designator: String,
        from: String,
        to: String,
    },
    AddNet {
        name: String,
    },
    RemoveNet {
        name: String,
    },
    /// A board net whose pads are (mostly) those of a netlist net of another name: renamed in place, so its
    /// tracks, vias and pours keep their net (e.g. NetR1_2 becoming Net1).
    RenameNet {
        from: String,
        to: String,
    },
    /// Pad gets this net (pad was on `from`, None = no net).
    ConnectPad {
        designator: String,
        pad: String,
        net: String,
        from: Option<String>,
    },
    /// Pad leaves its net.
    DisconnectPad {
        designator: String,
        pad: String,
        net: String,
    },
    /// A net class used by a Parameter Set is copied to the board with the values of the project's class
    /// (replaces the board's class of that name).
    SetNetClass {
        class: NetClass,
    },
    /// Net gets the class of a Parameter Set (`from`: its class on the board, "" when it has none yet).
    AssignNetClass {
        net: String,
        class: String,
        from: String,
    },
    /// Differential pair from the Differential Pair marks: added, or its nets changed (board pairs that the
    /// schematic does not name are left alone).
    SetDiffPair {
        name: String,
        positive: String,
        negative: String,
    },
    /// A room of a schematic sheet (Class Generation, Generate Rooms) that the board does not have yet: a
    /// rectangle around its parts (placed by apply, 1 mm margin), with the parts as members.
    AddRoom {
        name: String,
        sheet: String,
        parts: Vec<u64>,
    },
    /// The members of a sheet room changed (a part was added to or left the instance); its shape stays.
    UpdateRoom {
        name: String,
        sheet: String,
        parts: Vec<u64>,
    },
    /// A room of a sheet that the schematic no longer asks for (sheet unchecked, or fewer instances).
    RemoveRoom {
        name: String,
        sheet: String,
    },
}

impl EcoChange {
    /// One-line description for the change list ("Add component R1 (RES-0603)" ...).
    pub fn describe(&self) -> String {
        match self {
            EcoChange::AddComponent { designator, footprint, .. } => format!("Add component {designator} ({footprint})"),
            EcoChange::RemoveComponent { designator } => format!("Remove component {designator}"),
            EcoChange::ChangeFootprint { designator, from, to } => format!("Change footprint of {designator}: {from} -> {to}"),
            EcoChange::ChangeDesignator { from, to } => format!("Rename {from} to {to}"),
            EcoChange::ChangeComment { designator, from, to } => format!("Change value of {designator}: '{from}' -> '{to}'"),
            EcoChange::AddNet { name } => format!("Add net {name}"),
            EcoChange::RemoveNet { name } => format!("Remove net {name}"),
            EcoChange::RenameNet { from, to } => format!("Rename net {from} to {to}"),
            EcoChange::ConnectPad { designator, pad, net, from } => match from {
                Some(f) => format!("Connect {designator} pad {pad} to {net} (was {f})"),
                None => format!("Connect {designator} pad {pad} to {net}"),
            },
            EcoChange::DisconnectPad { designator, pad, net } => format!("Disconnect {designator} pad {pad} from {net}"),
            EcoChange::SetNetClass { class } => format!(
                "Set net class {}: track {:.3} mm, clearance {:.3} mm, via {:.3} mm / hole {:.3} mm",
                class.name,
                class.track_width.mm(),
                class.clearance.mm(),
                class.via_dia.mm(),
                class.via_hole.mm()
            ),
            EcoChange::AssignNetClass { net, class, from } => {
                if from.is_empty() {
                    format!("Net {net} to class {class}")
                } else {
                    format!("Net {net} to class {class} (was {from})")
                }
            }
            EcoChange::SetDiffPair { name, positive, negative } => format!("Differential pair {name}: {positive} / {negative}"),
            EcoChange::AddRoom { name, sheet, .. } => format!("Add Room {name} (sheet {sheet})"),
            EcoChange::UpdateRoom { name, .. } => format!("Update Room {name} members"),
            EcoChange::RemoveRoom { name, sheet } => format!("Remove Room {name} (sheet {sheet})"),
        }
    }
}

/// The pads the netlist puts on nets for component `c` on its footprint: (pad number, net name); the first
/// net wins a pad. An unmapped pin (see `NlComponent::pad_of`) has no pad, so it gets no net.
fn expected_pads(netlist: &Netlist, c: &NlComponent) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for net in &netlist.nets {
        for pin in net.pins.iter().filter(|p| p.part_uid == c.part_uid) {
            let Some(pad) = c.pad_of(&pin.pin, &c.footprint) else { continue };
            if !out.iter().any(|(p, _)| p == pad) {
                out.push((pad.to_string(), net.name.clone()));
            }
        }
    }
    out
}

/// The board nets to rename: (board name, netlist name) pairs where the board net's name is not in the
/// netlist, the netlist net's name is not on the board, and their pads (footprint index, pad number) overlap
/// by at least half of their union. Best overlaps are paired first; each net is used once.
fn net_renames(netlist: &Netlist, pcb: &Pcb, matched: &[Option<usize>], doomed: &[String]) -> Vec<(String, String)> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut want: BTreeMap<String, BTreeSet<(usize, String)>> = BTreeMap::new();
    for (ci, c) in netlist.components.iter().enumerate() {
        let Some(i) = matched.get(ci).copied().flatten() else { continue };
        for (pad, net) in expected_pads(netlist, c) {
            if pcb.net_by_name(&net).is_none() || doomed.contains(&net) {
                want.entry(net).or_default().insert((i, pad));
            }
        }
    }
    let mut have: BTreeMap<String, BTreeSet<(usize, String)>> = BTreeMap::new();
    for (i, f) in pcb.footprints.iter().enumerate() {
        for (pad, id) in &f.pad_nets {
            let Some(name) = net_name(pcb, *id) else { continue };
            if netlist.net(&name).is_none() {
                have.entry(name).or_default().insert((i, pad.clone()));
            }
        }
    }
    let mut pairs: Vec<(f64, String, String)> = vec![];
    for (b, bp) in &have {
        for (n, np) in &want {
            let common = bp.intersection(np).count();
            let union = bp.union(np).count();
            if common > 0 && 2 * common >= union {
                pairs.push((common as f64 / union as f64, b.clone(), n.clone()));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    let mut out: Vec<(String, String)> = vec![];
    for (_, b, n) in pairs {
        if !out.iter().any(|(x, y)| *x == b || *y == n) {
            out.push((b, n));
        }
    }
    out
}

fn net_name(pcb: &Pcb, id: NetId) -> Option<String> {
    pcb.net(id).map(|n| n.name.clone())
}

/// The ECO Generation type a change belongs to.
pub fn mod_type(change: &EcoChange) -> EcoModType {
    match change {
        EcoChange::AddComponent { .. } => EcoModType::AddComponents,
        EcoChange::RemoveComponent { .. } => EcoModType::RemoveComponents,
        EcoChange::ChangeFootprint { .. } => EcoModType::ChangeComponentFootprints,
        EcoChange::ChangeDesignator { .. } => EcoModType::ChangeComponentDesignators,
        EcoChange::ChangeComment { .. } => EcoModType::ChangeComponentComments,
        EcoChange::AddNet { .. } => EcoModType::AddNets,
        EcoChange::RemoveNet { .. } => EcoModType::RemoveNets,
        EcoChange::RenameNet { .. } => EcoModType::AddNets,
        EcoChange::ConnectPad { .. } | EcoChange::DisconnectPad { .. } => EcoModType::ChangePinNets,
        EcoChange::SetNetClass { .. } | EcoChange::AssignNetClass { .. } | EcoChange::SetDiffPair { .. } => EcoModType::AddNets,
        EcoChange::AddRoom { .. } | EcoChange::UpdateRoom { .. } => EcoModType::AddRooms,
        EcoChange::RemoveRoom { .. } => EcoModType::RemoveRooms,
    }
}

/// Changes that make `pcb` match `netlist` (Design > Update PCB). Matching is by `Footprint.sch_uid`
/// == `NlComponent.part_uid`, falling back to designator for unlinked footprints.
/// An empty netlist gives no changes (an extraction that found nothing must not clear the board).
pub fn diff(netlist: &Netlist, pcb: &Pcb) -> Vec<EcoChange> {
    diff_with(netlist, pcb, &EcoGenOptions::default())
}

/// As `diff`, keeping only the changes whose type generates change orders in `opts` (ECO Generation
/// tab). A type set to "Ignore Differences" is left out of the list; the rest are unchanged.
pub fn diff_with(netlist: &Netlist, pcb: &Pcb, opts: &EcoGenOptions) -> Vec<EcoChange> {
    let mut out = diff_all(netlist, pcb);
    out.retain(|c| opts.generates(mod_type(c)));
    out
}

fn diff_all(netlist: &Netlist, pcb: &Pcb) -> Vec<EcoChange> {
    if netlist.components.is_empty() && netlist.nets.is_empty() {
        return vec![];
    }
    let mut out = vec![];

    // Which board footprint each netlist component is.
    let mut claimed = vec![false; pcb.footprints.len()];
    let mut matched: Vec<Option<usize>> = vec![None; netlist.components.len()];
    for (ci, c) in netlist.components.iter().enumerate() {
        if c.part_uid == 0 {
            continue;
        }
        if let Some(i) = pcb.footprints.iter().position(|f| f.sch_uid == c.part_uid) {
            matched[ci] = Some(i);
            claimed[i] = true;
        }
    }
    for (ci, c) in netlist.components.iter().enumerate() {
        if c.part_uid == 0 || matched[ci].is_some() {
            continue;
        }
        if let Some(i) = pcb
            .footprints
            .iter()
            .enumerate()
            .position(|(i, f)| !claimed[i] && f.sch_uid == 0 && f.designator == c.designator)
        {
            matched[ci] = Some(i);
            claimed[i] = true;
        }
    }

    // Components: removals first (they are found by their board designator), then renames, additions,
    // footprint and value changes.
    for f in &pcb.footprints {
        if f.sch_uid != 0 && !netlist.components.iter().any(|c| c.part_uid == f.sch_uid) {
            out.push(EcoChange::RemoveComponent {
                designator: f.designator.clone(),
            });
        }
    }
    for (ci, c) in netlist.components.iter().enumerate() {
        if let Some(i) = matched[ci] {
            let f = &pcb.footprints[i];
            if f.designator != c.designator {
                out.push(EcoChange::ChangeDesignator {
                    from: f.designator.clone(),
                    to: c.designator.clone(),
                });
            }
        }
    }
    for (ci, c) in netlist.components.iter().enumerate() {
        if matched[ci].is_none() && c.part_uid != 0 && !c.footprint.is_empty() {
            out.push(EcoChange::AddComponent {
                part_uid: c.part_uid,
                designator: c.designator.clone(),
                footprint: c.footprint.clone(),
                comment: c.value.clone(),
                component: c.component.clone(),
            });
        }
    }
    for (ci, c) in netlist.components.iter().enumerate() {
        let Some(i) = matched[ci] else { continue };
        let f = &pcb.footprints[i];
        if !c.footprint.is_empty() && f.footprint != c.footprint {
            out.push(EcoChange::ChangeFootprint {
                designator: c.designator.clone(),
                from: f.footprint.clone(),
                to: c.footprint.clone(),
            });
        }
        if f.comment != c.value {
            out.push(EcoChange::ChangeComment {
                designator: c.designator.clone(),
                from: f.comment.clone(),
                to: c.value.clone(),
            });
        }
    }

    // Nets: a board net the netlist does not name, holding mostly the pads of a netlist net the board does not
    // name, is that net renamed (its copper keeps the net). The others are added or removed.
    // Board nets the netlist names whose pads all sit on footprints this list removes ("doomed"): they go first, so
    // a renamed net can take their name and the copper of the renamed net keeps it.
    let removed = |f: &Footprint| f.sch_uid != 0 && !netlist.components.iter().any(|c| c.part_uid == f.sch_uid);
    let mut doomed: Vec<String> = vec![];
    for n in &pcb.nets {
        if netlist.net(&n.name).is_none() {
            continue;
        }
        let on_pads: Vec<bool> = pcb
            .footprints
            .iter()
            .flat_map(|f| f.pad_nets.iter().filter(move |&(_, id)| *id == n.id).map(move |_| removed(f)))
            .collect();
        if !on_pads.is_empty() && on_pads.iter().all(|x| *x) {
            doomed.push(n.name.clone());
        }
    }
    for name in &doomed {
        out.push(EcoChange::RemoveNet { name: name.clone() });
    }
    let renames = net_renames(netlist, pcb, &matched, &doomed);
    for (from, to) in &renames {
        out.push(EcoChange::RenameNet {
            from: from.clone(),
            to: to.clone(),
        });
    }
    for n in &netlist.nets {
        let gone = pcb.net_by_name(&n.name).is_none() || doomed.contains(&n.name);
        if gone && !renames.iter().any(|(_, to)| to == &n.name) {
            out.push(EcoChange::AddNet { name: n.name.clone() });
        }
    }
    for n in &pcb.nets {
        if netlist.net(&n.name).is_none() && !renames.iter().any(|(from, _)| from == &n.name) {
            out.push(EcoChange::RemoveNet { name: n.name.clone() });
        }
    }
    // A pad's board net, as it is named once the renames are applied.
    let renamed = |name: String| renames.iter().find(|(from, _)| *from == name).map_or(name.clone(), |(_, to)| to.clone());

    // Pads of the components that have a footprint (matched now, or added by this change list).
    for (ci, c) in netlist.components.iter().enumerate() {
        if c.part_uid == 0 || c.footprint.is_empty() {
            continue;
        }
        let expected = expected_pads(netlist, c);
        let fp = matched[ci].map(|i| &pcb.footprints[i]);
        for (pad, net) in &expected {
            let cur = fp.and_then(|f| net_name(pcb, pcb.pad_net(f, pad))).map(renamed);
            if cur.as_deref() != Some(net.as_str()) {
                out.push(EcoChange::ConnectPad {
                    designator: c.designator.clone(),
                    pad: pad.clone(),
                    net: net.clone(),
                    from: cur,
                });
            }
        }
        if let Some(f) = fp {
            for (pad, id) in &f.pad_nets {
                if expected.iter().any(|(p, _)| p == pad) {
                    continue;
                }
                if let Some(net) = net_name(pcb, *id) {
                    out.push(EcoChange::DisconnectPad {
                        designator: c.designator.clone(),
                        pad: pad.clone(),
                        net,
                    });
                }
            }
        }
    }

    // Net classes of the Parameter Sets: the class values (not "Default", which is the board's own) and the class
    // of each net. Net classes are applied after the nets, so the nets exist when they are set.
    // Project Options > Generate Net Classes off: the Parameter Sets name no classes for the board (no changes).
    let gen_classes = !netlist.user_net_classes_off;
    let mut used: Vec<&str> = vec![];
    for (_, class) in netlist.net_class_of.iter().filter(|_| gen_classes) {
        if class != NetClass::DEFAULT && !used.contains(&class.as_str()) {
            used.push(class.as_str());
        }
    }
    for name in used {
        let Some(def) = netlist.net_classes.iter().find(|c| c.name == name) else {
            continue;
        };
        if pcb.net_classes.iter().find(|c| c.name == name) != Some(def) {
            out.push(EcoChange::SetNetClass { class: def.clone() });
        }
    }
    for (net, class) in netlist.net_class_of.iter().filter(|_| gen_classes) {
        let cur = pcb.net_by_name(net).and_then(|id| pcb.net(id)).map(|n| n.class.as_str());
        if cur != Some(class.as_str()) {
            out.push(EcoChange::AssignNetClass {
                net: net.clone(),
                class: class.clone(),
                from: cur.unwrap_or("").to_string(),
            });
        }
    }

    // Differential pairs of the marks.
    for dp in &netlist.diff_pairs {
        let same = pcb.diff_pairs.iter().find(|d| d.name == dp.name).is_some_and(|d| {
            pcb.net(d.positive).map(|n| n.name.as_str()) == Some(dp.positive.as_str())
                && pcb.net(d.negative).map(|n| n.name.as_str()) == Some(dp.negative.as_str())
        });
        if !same {
            out.push(EcoChange::SetDiffPair {
                name: dp.name.clone(),
                positive: dp.positive.clone(),
                negative: dp.negative.clone(),
            });
        }
    }

    // Rooms of the sheets (Class Generation). The rooms of the board that carry a sheet are matched by name and
    // sheet; a room whose name the netlist no longer asks for is removed.
    for r in &netlist.rooms {
        match pcb.rooms.iter().find(|b| !b.sheet.is_empty() && b.name == r.name && b.sheet == r.sheet) {
            None => out.push(EcoChange::AddRoom {
                name: r.name.clone(),
                sheet: r.sheet.clone(),
                parts: r.parts.clone(),
            }),
            Some(b) => {
                let mut want = room_members(pcb, &r.parts);
                let mut have = b.components.clone();
                want.sort_unstable();
                have.sort_unstable();
                if want != have {
                    out.push(EcoChange::UpdateRoom {
                        name: r.name.clone(),
                        sheet: r.sheet.clone(),
                        parts: r.parts.clone(),
                    });
                }
            }
        }
    }
    for b in pcb.rooms.iter().filter(|b| !b.sheet.is_empty()) {
        if !netlist.rooms.iter().any(|r| r.name == b.name && r.sheet == b.sheet) {
            out.push(EcoChange::RemoveRoom {
                name: b.name.clone(),
                sheet: b.sheet.clone(),
            });
        }
    }
    out
}

/// The board footprint uids of the parts (netlist uids, `Footprint.sch_uid`) that are on the board now.
fn room_members(pcb: &Pcb, parts: &[u64]) -> Vec<u64> {
    pcb.footprints
        .iter()
        .filter(|f| f.sch_uid != 0 && parts.contains(&f.sch_uid))
        .map(|f| f.uid)
        .collect()
}

/// Sets the members of every sheet room from the netlist, once the new footprints have their uids (the
/// members are footprint uids, and `apply` adds footprints with uid 0; the app gives the uids with
/// `Workspace::assign_uids` after an apply and then calls this).
pub fn sync_room_members(pcb: &mut Pcb, netlist: &Netlist) {
    let members: Vec<(usize, Vec<u64>)> = pcb
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.sheet.is_empty())
        .filter_map(|(i, b)| {
            netlist
                .rooms
                .iter()
                .find(|r| r.name == b.name && r.sheet == b.sheet)
                .map(|r| (i, room_members(pcb, &r.parts)))
        })
        .collect();
    for (i, uids) in members {
        pcb.rooms[i].components = uids;
    }
}

/// Margin between the parts of a sheet room and its edge (mm).
/// (2 mm: room of a designator above its part, so the designator sits inside the room.)
const ROOM_MARGIN_MM: f64 = 2.0;

/// Links each unlinked footprint to the netlist component with its designator (when that part has no
/// footprint yet). Same rule as `diff`, so a diff after `apply` finds nothing to link.
pub fn link_by_designator(pcb: &mut Pcb, netlist: &Netlist) {
    for i in 0..pcb.footprints.len() {
        if pcb.footprints[i].sch_uid != 0 {
            continue;
        }
        let des = pcb.footprints[i].designator.clone();
        let Some(c) = netlist.components.iter().find(|c| c.designator == des && c.part_uid != 0) else {
            continue;
        };
        if !pcb.footprints.iter().any(|f| f.sch_uid == c.part_uid) {
            pcb.footprints[i].sch_uid = c.part_uid;
        }
    }
}

/// Index of the footprint of the netlist component called `designator` (by its linked uid), else the
/// first footprint with that designator.
fn fp_index(pcb: &Pcb, netlist: &Netlist, designator: &str) -> Option<usize> {
    if let Some(c) = netlist.component(designator) {
        if c.part_uid != 0 {
            if let Some(i) = pcb.footprints.iter().position(|f| f.sch_uid == c.part_uid) {
                return Some(i);
            }
        }
    }
    pcb.footprints.iter().position(|f| f.designator == designator)
}

/// Gap kept between footprints in the parking rows, and between the board and the first row (mm).
const PARK_GAP_MM: f64 = 1.0;
/// Distance from the lowest board point to the first parking row (mm).
const PARK_BELOW_MM: f64 = 8.0;
/// Parking rows are at least this wide (mm), or as wide as the board when it is wider.
const PARK_MIN_ROW_MM: f64 = 100.0;
/// Tolerance when comparing box edges in mm.
const PARK_EPS_MM: f64 = 0.01;

/// Box of a placed footprint in board millimetres, `[x0, y0, x1, y1]`: the courtyard, or the bounds of
/// its pads and graphics when there is no courtyard. Mirroring and turning as `pcb::geom::fx`.
fn fp_box_mm(def: &FootprintDef, bottom: bool, rot_deg: f32, origin: [f64; 2]) -> Option<[f64; 4]> {
    let [a, b] = def.courtyard;
    let (mn, mx) = if b[0] > a[0] && b[1] > a[1] {
        ([a[0].0 as f64, a[1].0 as f64], [b[0].0 as f64, b[1].0 as f64])
    } else {
        crate::lib_edit::footprint_bounds(def)?
    };
    let (s, c) = (rot_deg as f64).to_radians().sin_cos();
    let mut out = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (x, y) in [(mn[0], mn[1]), (mx[0], mn[1]), (mn[0], mx[1]), (mx[0], mx[1])] {
        let x = if bottom { -x } else { x } / 1e6;
        let y = y / 1e6;
        let (wx, wy) = (origin[0] + x * c - y * s, origin[1] + x * s + y * c);
        out = [out[0].min(wx), out[1].min(wy), out[2].max(wx), out[3].max(wy)];
    }
    Some(out)
}

/// Box of a footprint already on the board, in board millimetres.
fn placed_box_mm(pcb: &Pcb, fp: &Footprint) -> Option<[f64; 4]> {
    let def = pcb.def_of(fp)?;
    fp_box_mm(def, fp.bottom, fp.rot_deg, [fp.pos[0].0 as f64 / 1e6, fp.pos[1].0 as f64 / 1e6])
}

fn boxes_overlap(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] + PARK_GAP_MM && b[0] < a[2] + PARK_GAP_MM && a[1] < b[3] + PARK_GAP_MM && b[1] < a[3] + PARK_GAP_MM
}

/// Origin positions for new footprints in parking rows below the board. `boxes` are the footprints'
/// boxes relative to their origin (`[x0, y0, x1, y1]` mm, as `fp_box_mm` gives at the origin); the
/// result is one origin per box, in the same order.
///
/// Rows start `PARK_BELOW_MM` under the lowest board point and run left to right from the board's left
/// edge, with footprints top-aligned in a row. Footprints already parked (any footprint reaching the
/// parking band) are obstacles: a new one starts after the last parked one of the row. A row that would
/// pass the row width wraps to a new row, `PARK_GAP_MM` below the tallest footprint of the row.
pub fn parking_positions(pcb: &Pcb, boxes: &[[f64; 4]]) -> Vec<Pt> {
    let poly = pcb.board_polygon();
    let mm = |v: Nm| v.0 as f64 / 1e6;
    let min_x = poly.iter().map(|p| mm(p[0])).fold(f64::MAX, f64::min);
    let max_x = poly.iter().map(|p| mm(p[0])).fold(f64::MIN, f64::max);
    let max_y = poly.iter().map(|p| mm(p[1])).fold(f64::MIN, f64::max);
    let (min_x, max_x, max_y) = if poly.is_empty() { (0.0, 0.0, 0.0) } else { (min_x, max_x, max_y) };
    let base = max_y + PARK_BELOW_MM;
    let limit = min_x + (max_x - min_x).max(PARK_MIN_ROW_MM);

    // Obstacles: footprints that reach the parking band.
    let mut obs: Vec<[f64; 4]> = pcb
        .footprints
        .iter()
        .filter_map(|f| placed_box_mm(pcb, f))
        .filter(|b| b[3] > base - PARK_EPS_MM)
        .collect();
    // The last row: the lowest row top among the parked footprints.
    let mut row_top = obs.iter().map(|b| b[1]).filter(|&y| y >= base - PARK_EPS_MM).fold(base, f64::max);
    let mut row_bottom = row_top;
    let mut cursor = min_x;
    for b in &obs {
        if (b[1] - row_top).abs() < PARK_EPS_MM {
            cursor = cursor.max(b[2] + PARK_GAP_MM);
            row_bottom = row_bottom.max(b[3]);
        }
    }

    let mut out = Vec::with_capacity(boxes.len());
    for rel in boxes {
        let (w, h) = (rel[2] - rel[0], rel[3] - rel[1]);
        let (mut x, mut y) = (cursor, row_top);
        loop {
            if x > min_x + PARK_EPS_MM && x + w > limit {
                // The row is full: wrap below it.
                x = min_x;
                y = row_bottom + PARK_GAP_MM;
            }
            let r = [x, y, x + w, y + h];
            let hits: Vec<[f64; 4]> = obs.iter().copied().filter(|o| boxes_overlap(&r, o)).collect();
            if hits.is_empty() {
                break;
            }
            // Move past the parked footprints in the way; a wrap goes below them.
            for o in &hits {
                x = x.max(o[2] + PARK_GAP_MM);
                row_bottom = row_bottom.max(o[3]);
            }
        }
        if y > row_top + PARK_EPS_MM {
            row_top = y;
            row_bottom = y + h;
        } else {
            row_bottom = row_bottom.max(y + h);
        }
        cursor = x + w + PARK_GAP_MM;
        obs.push([x, y, x + w, y + h]);
        out.push([Nm::from_mm(x - rel[0]), Nm::from_mm(y - rel[1])]);
    }
    out
}

/// Applies the changes to the board (new footprints are placed in a row below the board, their
/// definitions taken from `lib` or the built-ins). Returns one message per change applied or refused.
pub fn apply(pcb: &mut Pcb, changes: &[EcoChange], netlist: &Netlist, lib: &Library) -> Vec<String> {
    apply_in(pcb, changes, netlist, lib, None)
}

/// As `apply`, with the project library `plib` first in the footprint lookup (project library →
/// general library → built-ins). The project library is a separate value so a board of the project can be
/// borrowed mutably while the caller holds it.
pub fn apply_in(pcb: &mut Pcb, changes: &[EcoChange], netlist: &Netlist, lib: &Library, plib: Option<&crate::model::ProjectLibrary>) -> Vec<String> {
    link_by_designator(pcb, netlist);
    let mut msgs = vec![];
    for ch in changes {
        match ch {
            EcoChange::RemoveComponent { designator } => match pcb.footprints.iter().position(|f| f.designator == *designator && f.sch_uid != 0) {
                Some(i) => {
                    pcb.footprints.remove(i);
                    msgs.push(format!("Removed {designator}"));
                }
                None => msgs.push(format!("Cannot remove {designator}: no linked footprint with that designator")),
            },
            EcoChange::ChangeDesignator { from, to } => {
                let by_uid = match netlist.component(to) {
                    Some(c) if c.part_uid != 0 => pcb.footprints.iter().position(|f| f.sch_uid == c.part_uid),
                    _ => None,
                };
                match by_uid.or_else(|| pcb.footprints.iter().position(|f| f.designator == *from)) {
                    Some(i) => {
                        pcb.footprints[i].designator = to.clone();
                        msgs.push(format!("Renamed {from} to {to}"));
                    }
                    None => msgs.push(format!("Cannot rename {from} to {to}: no such footprint")),
                }
            }
            EcoChange::AddComponent {
                part_uid,
                designator,
                footprint,
                comment,
                component,
            } => {
                if pcb.footprints.iter().any(|f| f.designator == *designator) {
                    msgs.push(format!("Cannot add {designator}: the designator is already used on the board"));
                    continue;
                }
                let def = match pcb
                    .fp_defs
                    .get(footprint)
                    .cloned()
                    .or_else(|| crate::project::lookup::footprint_in(plib, Some(lib), footprint))
                {
                    Some(d) => d,
                    None => {
                        msgs.push(format!("Cannot add {designator}: footprint {footprint} unknown"));
                        continue;
                    }
                };
                let rel = fp_box_mm(&def, false, 0.0, [0.0, 0.0]).unwrap_or([0.0; 4]);
                pcb.fp_defs.entry(footprint.clone()).or_insert(def);
                // Parked after the footprints already on the board and in this call (they are pushed below).
                let pos = parking_positions(pcb, &[rel])[0];
                pcb.footprints.push(Footprint {
                    pad_connect: vec![],
                    pad_classes: vec![],
                    uid: 0,
                    footprint: footprint.clone(),
                    designator: designator.clone(),
                    comment: comment.clone(),
                    pos,
                    rot_deg: 0.0,
                    bottom: false,
                    component: component.clone(),
                    locked: false,
                    pad_nets: vec![],
                    sch_uid: *part_uid,
                    designator_style: None,
                    designator_offset: None,
                    designator_rot: 0.0,
                    show_designator: None,
                    hide_comment: false,
                });
                msgs.push(format!("Added {designator}"));
            }
            EcoChange::ChangeFootprint { designator, to, .. } => {
                let Some(i) = fp_index(pcb, netlist, designator) else {
                    msgs.push(format!("Cannot change {designator}: no such footprint"));
                    continue;
                };
                let def = match pcb
                    .fp_defs
                    .get(to)
                    .cloned()
                    .or_else(|| crate::project::lookup::footprint_in(plib, Some(lib), to))
                {
                    Some(d) => d,
                    None => {
                        msgs.push(format!("Cannot change {designator} to footprint {to}: footprint unknown"));
                        continue;
                    }
                };
                pcb.fp_defs.entry(to.clone()).or_insert(def);
                pcb.footprints[i].footprint = to.clone();
                msgs.push(format!("Changed {designator} footprint to {to}"));
            }
            EcoChange::ChangeComment { designator, to, .. } => match fp_index(pcb, netlist, designator) {
                Some(i) => {
                    pcb.footprints[i].comment = to.clone();
                    msgs.push(format!("Changed {designator} value to {to}"));
                }
                None => msgs.push(format!("Cannot change the value of {designator}: no such footprint")),
            },
            EcoChange::AddNet { name } => {
                pcb.add_net(name, NetClass::DEFAULT);
                msgs.push(format!("Added net {name}"));
            }
            EcoChange::RenameNet { from, to } => match pcb.net_by_name(from) {
                Some(id) => match pcb.rename_net(id, to) {
                    Ok(()) => msgs.push(format!("Renamed net {from} to {to}")),
                    Err(e) => msgs.push(format!("Cannot rename net {from}: {e}")),
                },
                None => msgs.push(format!("Cannot rename net {from}: no such net")),
            },
            EcoChange::RemoveNet { name } => {
                if let Some(id) = pcb.net_by_name(name) {
                    pcb.remove_net(id);
                }
                msgs.push(format!("Removed net {name}"));
            }
            EcoChange::ConnectPad { designator, pad, net, .. } => match fp_index(pcb, netlist, designator) {
                Some(i) => {
                    let id = pcb.add_net(net, NetClass::DEFAULT);
                    pcb.set_pad_net(i, pad, id);
                    msgs.push(format!("Connected {designator} pad {pad} to {net}"));
                }
                None => msgs.push(format!("Cannot connect {designator} pad {pad}: no such footprint")),
            },
            EcoChange::DisconnectPad { designator, pad, net } => match fp_index(pcb, netlist, designator) {
                Some(i) => {
                    pcb.set_pad_net(i, pad, NetId::NONE);
                    msgs.push(format!("Disconnected {designator} pad {pad} from {net}"));
                }
                None => msgs.push(format!("Cannot disconnect {designator} pad {pad}: no such footprint")),
            },
            EcoChange::SetNetClass { class } => {
                match pcb.net_classes.iter().position(|c| c.name == class.name) {
                    Some(i) => pcb.net_classes[i] = class.clone(),
                    None => pcb.net_classes.push(class.clone()),
                }
                msgs.push(format!("Set net class {}", class.name));
            }
            EcoChange::AssignNetClass { net, class, .. } => {
                let id = pcb.add_net(net, NetClass::DEFAULT);
                if let Some(n) = pcb.nets.iter_mut().find(|n| n.id == id) {
                    n.class = class.clone();
                }
                msgs.push(format!("Net {net} to class {class}"));
            }
            EcoChange::AddRoom { name, sheet, parts } => {
                if pcb.rooms.iter().any(|r| r.name == *name) {
                    msgs.push(format!("Cannot add room {name}: a room with that name exists"));
                    continue;
                }
                let members: Vec<&Footprint> = pcb.footprints.iter().filter(|f| f.sch_uid != 0 && parts.contains(&f.sch_uid)).collect();
                let boxes: Vec<[f64; 4]> = members.iter().filter_map(|f| placed_box_mm(pcb, f)).collect();
                if boxes.is_empty() {
                    msgs.push(format!("Cannot add room {name}: no placed parts"));
                    continue;
                }
                let x0 = boxes.iter().map(|b| b[0]).fold(f64::MAX, f64::min) - ROOM_MARGIN_MM;
                let y0 = boxes.iter().map(|b| b[1]).fold(f64::MAX, f64::min) - ROOM_MARGIN_MM;
                let x1 = boxes.iter().map(|b| b[2]).fold(f64::MIN, f64::max) + ROOM_MARGIN_MM;
                let y1 = boxes.iter().map(|b| b[3]).fold(f64::MIN, f64::max) + ROOM_MARGIN_MM;
                let nm = |v: f64| Nm((v * 1e6).round() as i64);
                let outline = vec![[nm(x0), nm(y0)], [nm(x1), nm(y0)], [nm(x1), nm(y1)], [nm(x0), nm(y1)]];
                let bottom = members.iter().all(|f| f.bottom);
                let components: Vec<u64> = members.iter().map(|f| f.uid).collect();
                pcb.rooms.push(Room {
                    locked: false,
                    name: name.clone(),
                    bottom,
                    outline,
                    components,
                    sheet: sheet.clone(),
                });
                msgs.push(format!("Added room {name} with {} part(s)", boxes.len()));
            }
            EcoChange::UpdateRoom { name, sheet, parts } => {
                let components = room_members(pcb, parts);
                match pcb.rooms.iter_mut().find(|r| r.name == *name && r.sheet == *sheet) {
                    Some(r) => {
                        r.components = components;
                        msgs.push(format!("Updated members of room {name}"));
                    }
                    None => msgs.push(format!("Cannot update room {name}: no such room")),
                }
            }
            EcoChange::RemoveRoom { name, sheet } => {
                let before = pcb.rooms.len();
                pcb.rooms.retain(|r| !(r.name == *name && r.sheet == *sheet));
                if pcb.rooms.len() < before {
                    msgs.push(format!("Removed room {name}"));
                } else {
                    msgs.push(format!("Cannot remove room {name}: no such room"));
                }
            }
            EcoChange::SetDiffPair { name, positive, negative } => {
                let p = pcb.add_net(positive, NetClass::DEFAULT);
                let n = pcb.add_net(negative, NetClass::DEFAULT);
                let pair = DiffPair {
                    name: name.clone(),
                    positive: p,
                    negative: n,
                };
                match pcb.diff_pairs.iter().position(|d| d.name == *name) {
                    Some(i) => pcb.diff_pairs[i] = pair,
                    None => pcb.diff_pairs.push(pair),
                }
                msgs.push(format!("Differential pair {name}: {positive} / {negative}"));
            }
        }
    }
    msgs
}

/// Changes to carry back to the schematic (Design > Update Schematics): designator and comment
/// changes made on the board, for linked footprints. Returned as (part_uid, field, new value).
pub fn back_annotate(netlist: &Netlist, pcb: &Pcb) -> Vec<(u64, String, String)> {
    let mut out = vec![];
    for f in pcb.footprints.iter().filter(|f| f.sch_uid != 0) {
        // An instance copy of a repeated sheet's part has no single schematic part to change.
        if super::hier::is_instance_uid(f.sch_uid) {
            continue;
        }
        let Some(c) = netlist.components.iter().find(|c| c.part_uid == f.sch_uid) else {
            continue;
        };
        if f.designator != c.designator {
            out.push((f.sch_uid, "designator".to_string(), f.designator.clone()));
        }
        // A test point's comment is its net's name: it is not carried back (the next Update PCB sets it again).
        if f.comment != c.value && !crate::model::test_point::is_footprint(&f.footprint) {
            out.push((f.sch_uid, "value".to_string(), f.comment.clone()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PinType;
    use crate::netlist::{NlNet, PinRef};
    use crate::units::Nm;
    use std::path::PathBuf;

    fn lib() -> Library {
        Library::open(PathBuf::from("/nonexistent-pcbcraft-eco-test"), false)
    }

    fn comp(uid: u64, des: &str, value: &str, fp: &str) -> NlComponent {
        NlComponent {
            part_uid: uid,
            designator: des.into(),
            value: value.into(),
            footprint: fp.into(),
            component: String::new(),
            params: vec![],
            pin_map: vec![],
            pin_maps: vec![],
            net_tie: false,
        }
    }

    fn pin(uid: u64, des: &str, pin: &str) -> PinRef {
        PinRef {
            part_uid: uid,
            unit: 0,
            designator: des.into(),
            pin: pin.into(),
            pin_name: String::new(),
            ptype: PinType::Passive,
            doc: 1,
            pos: [0.0, 0.0],
        }
    }

    fn net(name: &str, pins: Vec<PinRef>) -> NlNet {
        NlNet {
            name: name.into(),
            named: true,
            pins,
            has_power_port: false,
        }
    }

    fn nl(components: Vec<NlComponent>, nets: Vec<NlNet>) -> Netlist {
        Netlist {
            nets,
            components,
            ..Netlist::default()
        }
    }

    fn fp(des: &str, def: &str, comment: &str, sch_uid: u64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def.into(),
            designator: des.into(),
            comment: comment.into(),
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
        }
    }

    /// Applies the whole diff, then checks that a second diff finds nothing.
    fn sync(pcb: &mut Pcb, netlist: &Netlist) -> Vec<String> {
        let changes = diff(netlist, pcb);
        let msgs = apply(pcb, &changes, netlist, &lib());
        assert_eq!(msgs.len(), changes.len(), "one message per change");
        let again = diff(netlist, pcb);
        assert!(again.is_empty(), "idempotent, but found {again:?}");
        msgs
    }

    fn two_resistors() -> Netlist {
        nl(
            vec![comp(1, "R1", "10k", "RES-0603"), comp(2, "R2", "4k7", "RES-0603")],
            vec![net("GND", vec![pin(1, "R1", "1"), pin(2, "R2", "2")]), net("VCC", vec![pin(1, "R1", "2")])],
        )
    }

    #[test]
    fn net_tie_component_maps_like_any_footprint_and_keeps_its_nets_apart() {
        let mut pcb = Pcb::default();
        let def = crate::board::conn_ties::two_pad_net_tie(
            "NT2",
            crate::units::Nm::from_mm(3.0),
            [crate::units::Nm::from_mm(1.0); 2],
            crate::units::Nm::from_mm(0.25),
        );
        pcb.fp_defs.insert("NT2".into(), def);
        let mut tie = comp(1, "T1", "0R", "NT2");
        tie.net_tie = true;
        let n = nl(vec![tie], vec![net("AGND", vec![pin(1, "T1", "1")]), net("DGND", vec![pin(1, "T1", "2")])]);
        sync(&mut pcb, &n);
        let f = pcb.footprints.iter().find(|f| f.designator == "T1").expect("the tie is placed");
        assert_eq!(f.footprint, "NT2");
        let (a, b) = (pcb.pad_net(f, "1"), pcb.pad_net(f, "2"));
        assert!(!a.is_none() && !b.is_none() && a != b, "pads on two nets: {a:?} {b:?}");
    }

    #[test]
    fn empty_board_gets_components_nets_and_pads() {
        let n = two_resistors();
        let mut pcb = Pcb::default();
        let changes = diff(&n, &pcb);
        assert!(matches!(changes[0], EcoChange::AddComponent { part_uid: 1, .. }));
        assert!(matches!(changes[1], EcoChange::AddComponent { part_uid: 2, .. }));
        assert!(changes.contains(&EcoChange::AddNet { name: "GND".into() }));
        assert!(changes.contains(&EcoChange::AddNet { name: "VCC".into() }));
        let msgs = sync(&mut pcb, &n);
        assert_eq!(msgs[0], "Added R1");
        assert_eq!(pcb.footprints.len(), 2);
        let r1 = pcb.footprints.iter().find(|f| f.designator == "R1").unwrap();
        assert_eq!((r1.sch_uid, r1.comment.as_str(), r1.footprint.as_str()), (1, "10k", "RES-0603"));
        assert_eq!(pcb.pad_net(r1, "1"), pcb.net_by_name("GND").unwrap());
        assert!(pcb.fp_defs.contains_key("RES-0603"));
    }

    #[test]
    fn new_footprints_go_in_a_row_below_the_board() {
        let mut pcb = Pcb::default();
        sync(&mut pcb, &two_resistors());
        let top = pcb.board_h.mm() as f64 + 8.0;
        let boxes: Vec<[f64; 4]> = pcb.footprints.iter().map(|f| placed_box_mm(&pcb, f).unwrap()).collect();
        assert!(boxes.iter().all(|b| (b[1] - top).abs() < 1e-3), "tops on the row line: {boxes:?}");
        assert!(boxes[1][0] > boxes[0][2], "the second one is to the right of the first: {boxes:?}");
    }

    /// A definition whose courtyard is a `w` x `h` mm box (origin at its top-left corner).
    fn boxed_def(name: &str, w: f64, h: f64) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            courtyard: [[Nm::ZERO; 2], [Nm::from_mm(w), Nm::from_mm(h)]],
            ..FootprintDef::default()
        }
    }

    /// Adds one footprint of `def` through its own change, as the live sync does.
    fn add_one(pcb: &mut Pcb, uid: u64, des: &str, def: FootprintDef) {
        let name = def.name.clone();
        pcb.fp_defs.insert(name.clone(), def);
        let change = EcoChange::AddComponent {
            part_uid: uid,
            designator: des.into(),
            footprint: name,
            comment: "x".into(),
            component: String::new(),
        };
        let netlist = nl(vec![], vec![]);
        let msgs = apply(pcb, std::slice::from_ref(&change), &netlist, &lib());
        assert_eq!(msgs, vec![format!("Added {des}")]);
    }

    fn boxes_of(pcb: &Pcb) -> Vec<(String, [f64; 4])> {
        pcb.footprints.iter().map(|f| (f.designator.clone(), placed_box_mm(pcb, f).unwrap())).collect()
    }

    fn assert_no_overlap(pcb: &Pcb) {
        let b = boxes_of(pcb);
        for (i, (da, a)) in b.iter().enumerate() {
            for (db, c) in &b[i + 1..] {
                let apart = a[2] + 0.5 <= c[0] || c[2] + 0.5 <= a[0] || a[3] + 0.5 <= c[1] || c[3] + 0.5 <= a[1];
                assert!(apart, "{da} {a:?} and {db} {c:?} overlap or are closer than the gap");
            }
        }
    }

    #[test]
    fn components_added_in_separate_calls_line_up() {
        let mut pcb = Pcb::default();
        for (i, des) in ["R1", "R2", "R3"].iter().enumerate() {
            add_one(&mut pcb, i as u64 + 1, des, boxed_def("BOX-5", 5.0, 3.0));
        }
        assert_no_overlap(&pcb);
        let b = boxes_of(&pcb);
        assert!(b.iter().all(|(_, r)| (r[1] - 68.0).abs() < 1e-3), "one row: {b:?}");
        assert!(b[0].1[0] < b[1].1[0] && b[1].1[0] < b[2].1[0], "left to right: {b:?}");
    }

    #[test]
    fn different_widths_do_not_overlap() {
        let mut pcb = Pcb::default();
        let sizes = [(12.0, 4.0), (3.0, 9.0), (20.0, 2.0), (7.0, 7.0)];
        let defs: Vec<FootprintDef> = sizes.iter().enumerate().map(|(i, (w, h))| boxed_def(&format!("D{i}"), *w, *h)).collect();
        for (i, d) in defs.into_iter().enumerate() {
            add_one(&mut pcb, i as u64 + 1, &format!("U{i}"), d);
        }
        assert_no_overlap(&pcb);
    }

    #[test]
    fn full_row_wraps_to_a_new_row_below() {
        // Board 80 mm wide: the row is 100 mm (the minimum). Four 30 mm parts: three fit, the fourth wraps.
        let mut pcb = Pcb::default();
        for i in 0..4u64 {
            add_one(&mut pcb, i + 1, &format!("C{i}"), boxed_def("W30", 30.0, 10.0));
        }
        assert_no_overlap(&pcb);
        let b = boxes_of(&pcb);
        assert!(b[..3].iter().all(|(_, r)| (r[1] - 68.0).abs() < 1e-3), "first row: {b:?}");
        assert!((b[3].1[1] - 79.0).abs() < 1e-3, "second row is one gap under the first: {b:?}");
        assert!((b[3].1[0] - 0.0).abs() < 1e-3, "second row starts at the board's left edge: {b:?}");
    }

    #[test]
    fn parked_footprints_are_respected() {
        // A 40 mm part already parked at the row start: the new one starts after it.
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("PARKED".into(), boxed_def("PARKED", 40.0, 6.0));
        pcb.footprints.push(Footprint {
            pos: [Nm::from_mm(0.0), Nm::from_mm(68.0)],
            ..fp("P1", "PARKED", "", 0)
        });
        let pos = parking_positions(&pcb, &[[0.0, 0.0, 10.0, 4.0]])[0];
        assert!(pos[0].mm() as f64 >= 41.0 - 1e-3, "after the parked part: {pos:?}");
        assert!((pos[1].mm() as f64 - 68.0).abs() < 1e-3, "same row: {pos:?}");
        // A part too wide for what is left wraps below the parked one.
        let pos = parking_positions(&pcb, &[[0.0, 0.0, 70.0, 4.0]])[0];
        assert!((pos[1].mm() as f64 - 75.0).abs() < 1e-3, "below the parked row: {pos:?}");
    }

    #[test]
    fn polygon_board_uses_its_own_bottom_and_width() {
        let mut pcb = Pcb::default();
        let tri = vec![[Nm::ZERO, Nm::ZERO], [Nm::from_mm(120.0), Nm::ZERO], [Nm::from_mm(60.0), Nm::from_mm(50.0)]];
        pcb.set_outline(tri).unwrap();
        let pos = parking_positions(&pcb, &[[0.0, 0.0, 10.0, 4.0]])[0];
        assert!((pos[1].mm() as f64 - 58.0).abs() < 1e-3, "8 mm under the lowest point: {pos:?}");
    }

    #[test]
    fn unknown_footprint_is_refused() {
        let n = nl(vec![comp(1, "U9", "x", "NO-SUCH-FP")], vec![]);
        let mut pcb = Pcb::default();
        let changes = diff(&n, &pcb);
        let msgs = apply(&mut pcb, &changes, &n, &lib());
        assert_eq!(msgs[0], "Cannot add U9: footprint NO-SUCH-FP unknown");
        assert!(pcb.footprints.is_empty());
    }

    #[test]
    fn removed_part_removes_its_linked_footprint_only() {
        let mut pcb = Pcb::default();
        sync(&mut pcb, &two_resistors());
        let n = nl(vec![comp(1, "R1", "10k", "RES-0603")], vec![net("GND", vec![pin(1, "R1", "1")])]);
        let changes = diff(&n, &pcb);
        assert!(changes.contains(&EcoChange::RemoveComponent { designator: "R2".into() }));
        sync(&mut pcb, &n);
        assert_eq!(pcb.footprints.len(), 1);
        assert_eq!(pcb.footprints[0].designator, "R1");
        assert!(pcb.net_by_name("VCC").is_none(), "a net nothing in the netlist uses is removed");
    }

    #[test]
    fn unlinked_mounting_hole_is_kept() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("MH1", "HOLE-3.2", "", 0));
        sync(&mut pcb, &two_resistors());
        let mh = pcb.footprints.iter().find(|f| f.designator == "MH1").unwrap();
        assert_eq!((mh.sch_uid, mh.footprint.as_str()), (0, "HOLE-3.2"));
        assert_eq!(pcb.footprints.len(), 3);
    }

    #[test]
    fn designator_match_links_an_unlinked_footprint() {
        let n = nl(vec![comp(5, "R1", "10k", "RES-0603")], vec![]);
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "10k", 0));
        assert!(diff(&n, &pcb).is_empty(), "matched by designator, nothing to change");
        sync(&mut pcb, &n);
        assert_eq!(pcb.footprints.len(), 1);
        assert_eq!(pcb.footprints[0].sch_uid, 5);
    }

    #[test]
    fn designator_change_is_found_by_uid() {
        let n = nl(vec![comp(5, "R7", "10k", "RES-0603")], vec![]);
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "10k", 5));
        let changes = diff(&n, &pcb);
        assert_eq!(
            changes,
            vec![EcoChange::ChangeDesignator {
                from: "R1".into(),
                to: "R7".into()
            }]
        );
        sync(&mut pcb, &n);
        assert_eq!(pcb.footprints[0].designator, "R7");
        assert_eq!(pcb.footprints[0].sch_uid, 5);
    }

    #[test]
    fn swapped_designators_do_not_collide() {
        let n = nl(vec![comp(1, "R2", "a", "RES-0603"), comp(2, "R1", "b", "RES-0603")], vec![]);
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "a", 1));
        pcb.footprints.push(fp("R2", "RES-0603", "b", 2));
        sync(&mut pcb, &n);
        assert_eq!(pcb.footprints.iter().find(|f| f.sch_uid == 1).unwrap().designator, "R2");
        assert_eq!(pcb.footprints.iter().find(|f| f.sch_uid == 2).unwrap().designator, "R1");
    }

    #[test]
    fn footprint_and_comment_changes() {
        let n = nl(vec![comp(5, "R1", "4k7", "CAP-0603")], vec![]);
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "10k", 5));
        let changes = diff(&n, &pcb);
        assert!(changes.contains(&EcoChange::ChangeFootprint {
            designator: "R1".into(),
            from: "RES-0603".into(),
            to: "CAP-0603".into()
        }));
        assert!(changes.contains(&EcoChange::ChangeComment {
            designator: "R1".into(),
            from: "10k".into(),
            to: "4k7".into()
        }));
        sync(&mut pcb, &n);
        assert_eq!(pcb.footprints[0].footprint, "CAP-0603");
        assert_eq!(pcb.footprints[0].comment, "4k7");
        assert!(pcb.fp_defs.contains_key("CAP-0603"));
    }

    #[test]
    fn a_net_renamed_on_the_schematic_is_renamed_on_the_board_and_keeps_its_copper() {
        // The board's net NetR1_1 holds R1.1 and R2.1; the schematic now calls the same net Net1.
        let n = nl(
            vec![comp(1, "R1", "1k", "RES-0603"), comp(2, "R2", "1k", "RES-0603")],
            vec![net("Net1", vec![pin(1, "R1", "1"), pin(2, "R2", "1")])],
        );
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "1k", 1));
        pcb.footprints.push(fp("R2", "RES-0603", "1k", 2));
        let old = pcb.add_net("NetR1_1", NetClass::DEFAULT);
        pcb.set_pad_net(0, "1", old);
        pcb.set_pad_net(1, "1", old);
        pcb.tracks.push(crate::model::Track {
            locked: false,
            layer: crate::model::Layer::Top,
            width: crate::units::Nm::from_mm(0.25),
            points: vec![[crate::units::Nm::ZERO; 2], [crate::units::Nm::from_mm(5.0), crate::units::Nm::ZERO]],
            net: old,
        });
        let changes = diff(&n, &pcb);
        assert!(
            changes.contains(&EcoChange::RenameNet {
                from: "NetR1_1".into(),
                to: "Net1".into()
            }),
            "{changes:?}"
        );
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, EcoChange::AddNet { .. } | EcoChange::RemoveNet { .. } | EcoChange::ConnectPad { .. })),
            "{changes:?}"
        );
        sync(&mut pcb, &n);
        assert_eq!(pcb.net_by_name("Net1"), Some(old), "same net, new name");
        assert_eq!(pcb.tracks[0].net, old, "the track keeps its net");
        assert!(diff(&n, &pcb).is_empty(), "nothing left to do");
    }

    #[test]
    fn nets_added_and_removed() {
        let mut pcb = Pcb::default();
        pcb.add_net("OLD", NetClass::DEFAULT);
        let n = nl(vec![], vec![net("NEW", vec![pin(1, "R1", "1")])]);
        let changes = diff(&n, &pcb);
        assert!(changes.contains(&EcoChange::AddNet { name: "NEW".into() }));
        assert!(changes.contains(&EcoChange::RemoveNet { name: "OLD".into() }));
        sync(&mut pcb, &n);
        assert!(pcb.net_by_name("OLD").is_none());
        assert!(pcb.net_by_name("NEW").is_some());
    }

    #[test]
    fn pads_connected_and_disconnected() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "10k", 1));
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        let old = pcb.add_net("OLD", NetClass::DEFAULT);
        pcb.set_pad_net(0, "1", vcc); // netlist says GND
        pcb.set_pad_net(0, "2", old); // netlist does not connect pad 2
        let n = nl(
            vec![comp(1, "R1", "10k", "RES-0603")],
            vec![net("GND", vec![pin(1, "R1", "1")]), net("VCC", vec![pin(1, "R1", "3")])],
        );
        let changes = diff(&n, &pcb);
        assert!(changes.contains(&EcoChange::ConnectPad {
            designator: "R1".into(),
            pad: "1".into(),
            net: "GND".into(),
            from: Some("VCC".into())
        }));
        assert!(changes.contains(&EcoChange::ConnectPad {
            designator: "R1".into(),
            pad: "3".into(),
            net: "VCC".into(),
            from: None
        }));
        assert!(changes.contains(&EcoChange::DisconnectPad {
            designator: "R1".into(),
            pad: "2".into(),
            net: "OLD".into()
        }));
        sync(&mut pcb, &n);
        let f = &pcb.footprints[0];
        assert_eq!(pcb.pad_net(f, "1"), pcb.net_by_name("GND").unwrap());
        assert_eq!(pcb.pad_net(f, "2"), NetId::NONE);
        assert_eq!(pcb.pad_net(f, "3"), pcb.net_by_name("VCC").unwrap());
    }

    #[test]
    fn pin_map_chooses_the_pad() {
        let mut c = comp(1, "U1", "", "DIP-8");
        c.pin_map = vec![("A".into(), "7".into()), ("B".into(), String::new())];
        let n = nl(vec![c], vec![net("CLK", vec![pin(1, "U1", "A")]), net("RST", vec![pin(1, "U1", "B")])]);
        let mut pcb = Pcb::default();
        sync(&mut pcb, &n);
        let f = &pcb.footprints[0];
        assert_eq!(pcb.pad_net(f, "7"), pcb.net_by_name("CLK").unwrap());
        assert_eq!(pcb.pad_net(f, "B"), pcb.net_by_name("RST").unwrap(), "an empty pin map entry = same number");
    }

    #[test]
    fn per_footprint_map_is_used_by_eco() {
        // The default map sends A to pad 7; the placed footprint DIP-8 has its own map sending A to pad 3.
        let mut c = comp(1, "U1", "", "DIP-8");
        c.pin_map = vec![("A".into(), "7".into())];
        c.pin_maps = vec![("DIP-8".into(), vec![("A".into(), "3".into())])];
        let n = nl(vec![c], vec![net("CLK", vec![pin(1, "U1", "A")])]);
        let mut pcb = Pcb::default();
        sync(&mut pcb, &n);
        let f = &pcb.footprints[0];
        assert_eq!(pcb.pad_net(f, "3"), pcb.net_by_name("CLK").unwrap());
        assert_eq!(pcb.pad_net(f, "7"), NetId::NONE, "the default map does not apply to this footprint");
    }

    #[test]
    fn unmapped_pin_is_not_connected() {
        let mut c = comp(1, "U1", "", "DIP-8");
        c.pin_maps = vec![("DIP-8".into(), vec![("A".into(), String::new()), ("B".into(), "2".into())])];
        let n = nl(vec![c], vec![net("CLK", vec![pin(1, "U1", "A")]), net("RST", vec![pin(1, "U1", "B")])]);
        let mut pcb = Pcb::default();
        sync(&mut pcb, &n);
        let f = &pcb.footprints[0];
        assert_eq!(pcb.pad_net(f, "2"), pcb.net_by_name("RST").unwrap());
        assert!(pcb.pad_net(f, "A").is_none(), "no pad named A, nothing connected");
        assert_eq!(f.pad_nets.iter().filter(|(_, id)| !id.is_none()).count(), 1, "only pad 2 carries a net");
        assert!(
            !diff(&n, &pcb).iter().any(|c| matches!(c, EcoChange::ConnectPad { net, .. } if net == "CLK")),
            "the unmapped pin's net is not connected"
        );
    }

    #[test]
    fn fallback_to_component_map_and_same_number() {
        // DIP-8 has no own map here: the component map ("1" -> 5) applies; pin "2" has no entry: same number.
        // The other footprint's own map (HDR-1x4) is not used.
        let mut c = comp(1, "U1", "", "DIP-8");
        c.pin_map = vec![("1".into(), "5".into())];
        c.pin_maps = vec![("HDR-1x4".into(), vec![("1".into(), "1".into())])];
        let n = nl(vec![c], vec![net("CLK", vec![pin(1, "U1", "1")]), net("RST", vec![pin(1, "U1", "2")])]);
        let mut pcb = Pcb::default();
        sync(&mut pcb, &n);
        let f = &pcb.footprints[0];
        assert_eq!(pcb.pad_net(f, "5"), pcb.net_by_name("CLK").unwrap());
        assert_eq!(pcb.pad_net(f, "2"), pcb.net_by_name("RST").unwrap());
    }

    #[test]
    fn a_type_set_to_ignore_is_left_out_of_the_changes() {
        // Two resistors on the netlist, an empty board: additions, pad connections and nets.
        let n = two_resistors();
        let pcb = Pcb::default();
        let all = diff(&n, &pcb);
        assert!(all.iter().any(|c| mod_type(c) == EcoModType::AddComponents));
        let mut opts = EcoGenOptions::default();
        opts.set_generates(EcoModType::AddComponents, false);
        let kept = diff_with(&n, &pcb, &opts);
        assert!(kept.iter().all(|c| mod_type(c) != EcoModType::AddComponents));
        assert_eq!(kept.len(), all.iter().filter(|c| mod_type(c) != EcoModType::AddComponents).count());
        // Turning the type back on restores the full list.
        opts.set_generates(EcoModType::AddComponents, true);
        assert_eq!(diff_with(&n, &pcb, &opts), all);
    }

    #[test]
    fn rework_keeps_mounting_holes_and_is_idempotent() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("MH1", "HOLE-3.2", "", 0));
        pcb.footprints.push(fp("R9", "RES-0603", "1k", 9));
        sync(&mut pcb, &two_resistors());
        let n2 = nl(
            vec![comp(2, "R3", "100R", "CAP-0603"), comp(1, "R1", "10k", "RES-0603")],
            vec![net("GND", vec![pin(2, "R3", "1"), pin(1, "R1", "1")])],
        );
        sync(&mut pcb, &n2);
        assert!(pcb.footprints.iter().any(|f| f.designator == "MH1"));
        assert!(!pcb.footprints.iter().any(|f| f.designator == "R9"));
        assert!(pcb.net_by_name("VCC").is_none());
    }

    #[test]
    fn empty_netlist_changes_nothing() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0603", "", 4));
        assert!(diff(&Netlist::default(), &pcb).is_empty());
    }

    #[test]
    fn diff_is_deterministic() {
        let pcb = Pcb::default();
        assert_eq!(diff(&two_resistors(), &pcb), diff(&two_resistors(), &pcb));
    }

    #[test]
    fn back_annotate_reports_board_edits() {
        let n = nl(vec![comp(5, "R1", "10k", "RES-0603"), comp(6, "R2", "1k", "RES-0603")], vec![]);
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp("R7", "RES-0603", "10k", 5));
        pcb.footprints.push(fp("R2", "RES-0603", "2k2", 6));
        pcb.footprints.push(fp("MH1", "HOLE-3.2", "x", 0));
        assert_eq!(
            back_annotate(&n, &pcb),
            vec![(5, "designator".to_string(), "R7".to_string()), (6, "value".to_string(), "2k2".to_string())]
        );
    }

    #[test]
    fn describe_is_one_line() {
        let c = EcoChange::AddComponent {
            part_uid: 1,
            designator: "R1".into(),
            footprint: "RES-0603".into(),
            comment: "10k".into(),
            component: String::new(),
        };
        assert_eq!(c.describe(), "Add component R1 (RES-0603)");
    }

    #[test]
    fn add_component_takes_its_footprint_from_the_project_library() {
        // "PJ-FP" exists only in the project library: neither the general library nor the board has it.
        let mut plib = crate::model::ProjectLibrary::default();
        let mut fp_def = crate::model::builtin_footprint("RES-0603").unwrap();
        fp_def.name = "PJ-FP".into();
        plib.footprints.push(fp_def);
        let netlist = nl(vec![comp(1, "U9", "x", "PJ-FP")], vec![]);
        let mut pcb = Pcb::default();
        let changes = diff(&netlist, &pcb);
        let msgs = apply_in(&mut pcb, &changes, &netlist, &lib(), Some(&plib));
        assert_eq!(msgs, vec!["Added U9".to_string()]);
        assert!(pcb.fp_defs.contains_key("PJ-FP"));
        assert_eq!(pcb.footprints.iter().find(|f| f.designator == "U9").unwrap().footprint, "PJ-FP");
        // Without the project library the same change is refused, as before.
        let mut bare = Pcb::default();
        let msgs = apply(&mut bare, &changes, &netlist, &lib());
        assert!(msgs[0].contains("unknown"), "{msgs:?}");
    }
}
