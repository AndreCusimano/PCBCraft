//! Pin swap and gate swap.
//!
//! A pin swap exchanges the nets of two electrically equivalent pins of one part (the library
//! component lists the groups in `pin_swap`, by symbol pin number). A gate swap exchanges the pins
//! of two identical units of a multi-part symbol (`gate_swap`), pairing the pins of the two units in
//! their definition order. Both are planned on a copy of the board: a swap is kept when it shortens
//! the total ratsnest (`place2::wirelength_mm`).
//!
//! The change list (`SwapChange`) is applied to both sides, like an ECO list:
//! - `PadSwap`: the nets of two pads of a board footprint are exchanged;
//! - `PinSwap`: the two pin numbers are exchanged in the symbol of each part concerned. Every such
//!   part gets its own copy of its symbol, named `Symbol#uid`, so other instances are untouched.
//!   The wires, labels and tips stay where they are: the pin now numbered `b` sits where `a` was, so
//!   it carries the net that `a` had, and the pad swap above gives the board the same nets. A gate
//!   swap is the same exchange across two parts, applied to both copies.
//!
//! Limits: flat sheets only (hierarchy instances are skipped); both parts of a gate swap must be on
//! one sheet; the symbol copies are visible in the Properties of the part (their name carries `#uid`).

use crate::board::place2::wirelength_mm;
use crate::library::Library;
use crate::model::{DocKind, Footprint, Part, Pcb, Project, Sheet};
use crate::netlist::{self, hier, Netlist};
use crate::project::lookup;
use serde::{Deserialize, Serialize};

/// Passes of the greedy search over the candidates.
const MAX_PASSES: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SwapChange {
    /// Board: the nets of two pads of a footprint are exchanged.
    PadSwap { designator: String, pad_a: String, pad_b: String },
    /// Schematic: the objects at the tips of pin `pin_a` of part `part_a` and pin `pin_b` of part
    /// `part_b` (the same part for a pin swap, two units for a gate swap) are exchanged.
    PinSwap {
        designator: String,
        part_a: u64,
        pin_a: String,
        part_b: u64,
        pin_b: String,
    },
}

impl SwapChange {
    /// One-line description for the change list.
    pub fn describe(&self) -> String {
        match self {
            SwapChange::PadSwap { designator, pad_a, pad_b } => format!("Swap pads {pad_a} and {pad_b} of {designator}"),
            SwapChange::PinSwap {
                designator,
                pin_a,
                pin_b,
                part_a,
                part_b,
            } if part_a == part_b => {
                format!("Swap pins {pin_a} and {pin_b} of {designator} in the schematic")
            }
            SwapChange::PinSwap { designator, pin_a, pin_b, .. } => format!("Swap pin {pin_a} of {designator} with pin {pin_b} of its other gate"),
        }
    }
}

/// A plan: the changes in order and the total ratsnest length (mm) before and after.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwapPlan {
    pub changes: Vec<SwapChange>,
    pub before_mm: f64,
    pub after_mm: f64,
}

/// What `apply` did: one message per change, and the schematic document it changed (for undo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    pub messages: Vec<String>,
    pub sheet_doc: Option<u64>,
    pub board_doc: u64,
}

/// A candidate swap of two pads of one board footprint, with the changes it stands for (the pad
/// swap, and the schematic swap of the pins behind the pads).
#[derive(Clone, Debug)]
struct Cand {
    fi: usize,
    pad_a: String,
    pad_b: String,
    changes: Vec<SwapChange>,
}

/// Exchanges the nets of two pads of footprint `fi`. Returns false when the index is out of range.
fn swap_pads(pcb: &mut Pcb, fi: usize, pad_a: &str, pad_b: &str) -> bool {
    if fi >= pcb.footprints.len() {
        return false;
    }
    let f: Footprint = pcb.footprints[fi].clone();
    let (na, nb) = (pcb.pad_net(&f, pad_a), pcb.pad_net(&f, pad_b));
    pcb.set_pad_net(fi, pad_a, nb);
    pcb.set_pad_net(fi, pad_b, na);
    true
}

/// Greedy descent over the candidates: a swap is kept when it shortens the total ratsnest, and the
/// passes repeat until nothing improves. `trial` is changed to the final state.
fn descend(trial: &mut Pcb, cands: &[Cand], start: f64) -> (Vec<SwapChange>, f64) {
    let mut cur = start;
    let mut kept = Vec::new();
    for _ in 0..MAX_PASSES {
        let mut improved = false;
        for c in cands {
            swap_pads(trial, c.fi, &c.pad_a, &c.pad_b);
            let len = wirelength_mm(trial);
            if len < cur - 1e-6 {
                cur = len;
                kept.extend(c.changes.iter().cloned());
                improved = true;
            } else {
                swap_pads(trial, c.fi, &c.pad_a, &c.pad_b);
            }
        }
        if !improved {
            break;
        }
    }
    (kept, cur)
}

/// The schematic part with this uid (flat sheets only) and the id of its document.
fn find_part(project: &Project, uid: u64) -> Option<(u64, &Sheet, &Part)> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Sheet(s) => s.parts.iter().find(|p| p.uid == uid).map(|p| (d.id, &**s, p)),
        _ => None,
    })
}

fn board_index(project: &Project, board_doc: u64) -> Result<&Pcb, String> {
    match project.docs.iter().find(|d| d.id == board_doc).map(|d| &d.kind) {
        Some(DocKind::Pcb(p)) => Ok(p),
        _ => Err(format!("Document {board_doc} is not a PCB")),
    }
}

/// Pin swap candidates for every footprint linked to a part whose library component has `pin_swap`
/// groups. `designators` limits the footprints (None = all). Pins that the symbol lacks are skipped.
pub fn plan_pin_swaps(project: &Project, board_doc: u64, lib: &Library, designators: Option<&[String]>) -> Result<SwapPlan, String> {
    let board = board_index(project, board_doc)?;
    let nl: Netlist = netlist::extract(project, lib);
    let plib = lookup::project_library(project);
    let mut cands: Vec<Cand> = Vec::new();
    for (fi, f) in board.footprints.iter().enumerate() {
        if let Some(list) = designators {
            if !list.iter().any(|d| d.eq_ignore_ascii_case(&f.designator)) {
                continue;
            }
        }
        if f.sch_uid == 0 || hier::is_instance_uid(f.sch_uid) {
            continue;
        }
        let Some(c) = nl.components.iter().find(|c| c.part_uid == f.sch_uid) else {
            continue;
        };
        let Some(libc) = lookup::component_in(plib, Some(lib), &c.component) else {
            continue;
        };
        let Some((_, sheet, part)) = find_part(project, f.sch_uid) else {
            continue;
        };
        let Some(def) = sheet.symbol_of(part) else {
            continue;
        };
        for group in &libc.pin_swap {
            for (i, pa) in group.iter().enumerate() {
                for pb in &group[i + 1..] {
                    let has = |p: &str| def.pins.iter().any(|q| q.number == p);
                    if pa == pb || !has(pa) || !has(pb) {
                        continue;
                    }
                    // The pads of the pins on the footprint actually placed; an unmapped pin has none to swap.
                    let (Some(qa), Some(qb)) = (c.pad_of(pa, &f.footprint), c.pad_of(pb, &f.footprint)) else {
                        continue;
                    };
                    if qa == qb {
                        continue;
                    }
                    let (qa, qb) = (qa.to_string(), qb.to_string());
                    let designator = f.designator.clone();
                    cands.push(Cand {
                        fi,
                        pad_a: qa.clone(),
                        pad_b: qb.clone(),
                        changes: vec![
                            SwapChange::PadSwap {
                                designator: designator.clone(),
                                pad_a: qa,
                                pad_b: qb,
                            },
                            SwapChange::PinSwap {
                                designator,
                                part_a: f.sch_uid,
                                pin_a: pa.clone(),
                                part_b: f.sch_uid,
                                pin_b: pb.clone(),
                            },
                        ],
                    });
                }
            }
        }
    }
    let before = wirelength_mm(board);
    let mut trial = board.clone();
    let (kept, after) = descend(&mut trial, &cands, before);
    Ok(SwapPlan {
        changes: kept,
        before_mm: before,
        after_mm: after,
    })
}

/// Gate swap between two units of one multi-part symbol. `a` and `b` are "designator:unit" (for
/// example "U1:1" and "U1:2"). Every pin pair of the two units (definition order, same electrical
/// type) is a candidate; the kept ones shorten the ratsnest. The library component must allow it
/// (`gate_swap`).
pub fn plan_gate_swap(project: &Project, board_doc: u64, lib: &Library, a: &str, b: &str) -> Result<SwapPlan, String> {
    let board = board_index(project, board_doc)?;
    let (da, ua) = parse_gate(a)?;
    let (db, ub) = parse_gate(b)?;
    if !da.eq_ignore_ascii_case(&db) {
        return Err(format!("{a} and {b} are not gates of the same part"));
    }
    if ua == ub {
        return Err("The two gates are the same".into());
    }
    let fi = board
        .footprints
        .iter()
        .position(|f| f.designator.eq_ignore_ascii_case(&da))
        .ok_or_else(|| format!("No component {da} on the board"))?;
    let nl = netlist::extract(project, lib);
    let plib = lookup::project_library(project);
    // The schematic parts of the two units.
    let units: Vec<&Part> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Sheet(s) => Some(
                s.parts
                    .iter()
                    .filter(|p| p.designator.eq_ignore_ascii_case(&da) && (p.part == ua || p.part == ub))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    let pa = units.iter().find(|p| p.part == ua).ok_or_else(|| format!("No gate {ua} on {da}"))?;
    let pb = units.iter().find(|p| p.part == ub).ok_or_else(|| format!("No gate {ub} on {da}"))?;
    if pa.symbol != pb.symbol {
        return Err(format!("{a} and {b} are not identical gates"));
    }
    lookup::component_in(plib, Some(lib), &pa.component)
        .filter(|c| c.gate_swap)
        .ok_or_else(|| format!("{da} does not allow gate swap (its library component needs gate_swap)"))?;
    let (doc_a, sheet, _) = find_part(project, pa.uid).ok_or("gate part missing")?;
    let (doc_b, _, _) = find_part(project, pb.uid).ok_or("gate part missing")?;
    if doc_a != doc_b {
        return Err("The two gates are on different sheets".into());
    }
    let def = sheet.symbol_of(pa).ok_or("symbol missing")?;
    // Both gates sit on the footprint placed for the part (its pin maps decide the pads).
    let placed = board.footprints[fi].footprint.as_str();
    let comp_of = |uid: u64| nl.components.iter().find(|c| c.part_uid == uid);
    let (comp_a, comp_b) = (comp_of(pa.uid), comp_of(pb.uid));
    let pins_a: Vec<&crate::model::PinDef> = def.pins.iter().filter(|p| p.part == ua).collect();
    let pins_b: Vec<&crate::model::PinDef> = def.pins.iter().filter(|p| p.part == ub).collect();
    let mut cands = Vec::new();
    for (x, y) in pins_a.iter().zip(pins_b.iter()) {
        if x.ptype != y.ptype {
            continue;
        }
        let pad_a = comp_a.map_or(Some(x.number.as_str()), |c| c.pad_of(&x.number, placed));
        let pad_b = comp_b.map_or(Some(y.number.as_str()), |c| c.pad_of(&y.number, placed));
        let (Some(qa), Some(qb)) = (pad_a, pad_b) else {
            continue;
        };
        if qa == qb {
            continue;
        }
        let (qa, qb) = (qa.to_string(), qb.to_string());
        cands.push(Cand {
            fi,
            pad_a: qa.clone(),
            pad_b: qb.clone(),
            changes: vec![
                SwapChange::PadSwap {
                    designator: da.clone(),
                    pad_a: qa,
                    pad_b: qb,
                },
                SwapChange::PinSwap {
                    designator: da.clone(),
                    part_a: pa.uid,
                    pin_a: x.number.clone(),
                    part_b: pb.uid,
                    pin_b: y.number.clone(),
                },
            ],
        });
    }
    let before = wirelength_mm(board);
    let mut trial = board.clone();
    let (kept, after) = descend(&mut trial, &cands, before);
    Ok(SwapPlan {
        changes: kept,
        before_mm: before,
        after_mm: after,
    })
}

fn parse_gate(s: &str) -> Result<(String, u8), String> {
    let (d, u) = s.rsplit_once(':').ok_or_else(|| format!("'{s}' should be designator:unit, for example U1:2"))?;
    let unit: u8 = u.trim().parse().map_err(|_| format!("'{s}': the unit must be a number"))?;
    if unit == 0 {
        return Err(format!("'{s}': units start at 1"));
    }
    Ok((d.trim().to_string(), unit))
}

/// Exchanges the numbers of pins `x` and `y` in the symbol of part `uid`. The part gets its own copy
/// of the symbol first (named `Symbol#uid`), so the other parts that use the symbol keep theirs.
fn relabel_pins(sheet: &mut Sheet, uid: u64, x: &str, y: &str) -> Result<(), String> {
    let idx = sheet
        .parts
        .iter()
        .position(|p| p.uid == uid)
        .ok_or_else(|| format!("No schematic part {uid}"))?;
    let base = sheet.parts[idx].symbol.split('#').next().unwrap_or_default().to_string();
    let own = format!("{base}#{uid}");
    if sheet.parts[idx].symbol != own {
        let def = sheet.symbols.get(&sheet.parts[idx].symbol).cloned().ok_or("symbol missing")?;
        sheet.symbols.insert(own.clone(), def);
        sheet.parts[idx].symbol = own.clone();
    }
    let def = sheet.symbols.get_mut(&own).ok_or("symbol missing")?;
    let ix = def.pins.iter().position(|p| p.number == x).ok_or_else(|| format!("No pin {x}"))?;
    let iy = def.pins.iter().position(|p| p.number == y).ok_or_else(|| format!("No pin {y}"))?;
    def.pins[ix].number = y.to_string();
    def.pins[iy].number = x.to_string();
    Ok(())
}

/// Applies a change list to the project: schematic pin swaps to the sheet, pad swaps to the board.
/// Changes run in order. Stops at the first change that cannot be applied, with its error.
pub fn apply(project: &mut Project, board_doc: u64, changes: &[SwapChange]) -> Result<Applied, String> {
    let mut out = Applied {
        board_doc,
        ..Applied::default()
    };
    for ch in changes {
        match ch {
            SwapChange::PinSwap {
                designator,
                part_a,
                pin_a,
                part_b,
                pin_b,
            } => {
                let (doc_a, _, _) = find_part(project, *part_a).ok_or_else(|| format!("No schematic part {part_a} for {designator}"))?;
                let (doc_b, _, _) = find_part(project, *part_b).ok_or_else(|| format!("No schematic part {part_b} for {designator}"))?;
                if doc_a != doc_b {
                    return Err(format!("{designator}: the pins are on different sheets"));
                }
                let doc = project.docs.iter_mut().find(|d| d.id == doc_a).ok_or("sheet missing")?;
                let DocKind::Sheet(sheet) = &mut doc.kind else {
                    return Err("not a sheet".into());
                };
                relabel_pins(sheet, *part_a, pin_a, pin_b)?;
                if part_b != part_a {
                    relabel_pins(sheet, *part_b, pin_a, pin_b)?;
                }
                out.sheet_doc = Some(doc_a);
                out.messages.push(format!("Schematic: {}", ch.describe()));
            }
            SwapChange::PadSwap { designator, pad_a, pad_b } => {
                let doc = project.docs.iter_mut().find(|d| d.id == board_doc).ok_or("board missing")?;
                let DocKind::Pcb(pcb) = &mut doc.kind else {
                    return Err("not a PCB".into());
                };
                let fi = pcb
                    .footprints
                    .iter()
                    .position(|f| f.designator == *designator)
                    .ok_or_else(|| format!("No footprint {designator}"))?;
                swap_pads(pcb, fi, pad_a, pad_b);
                out.messages.push(format!("Board: {}", ch.describe()));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::LibComponent;
    use crate::model::{Document, NetClass, NetLabel, Part, PinDef, PinType, Project, Sheet, SymbolDef, Wire};
    use crate::units::Nm;
    use std::path::PathBuf;

    fn lib() -> Library {
        Library::open(PathBuf::from("/nonexistent-pcbcraft-swap-tests"), false)
    }

    fn part(uid: u64, symbol: &str, des: &str, x: f32, y: f32, component: &str) -> Part {
        Part {
            uid,
            symbol: symbol.into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            description: String::new(),
            component: component.into(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    fn fp(des: &str, def: &str, x: f64, y: f64, sch_uid: u64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def.into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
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

    /// Schematic: resistor R1 (pins 1 and 2 are equivalent in a resistor network) with pin 1 wired to
    /// label RIGHT and pin 2 to label LEFT. Board: pad 1 (left) on RIGHT, pad 2 (right) on LEFT,
    /// connectors JL (left) on LEFT and JR (right) on RIGHT. Swapping the two pins shortens the ratsnest.
    fn resistor_network_project() -> (Project, Library) {
        let mut lib = lib();
        lib.items.push(LibComponent {
            name: "RN2".into(),
            symbol: Some("Resistor".into()),
            footprints: vec!["RES-0603".into()],
            pin_swap: vec![vec!["1".into(), "2".into()]],
            ..LibComponent::blank()
        });
        let mut s = Sheet {
            parts: vec![part(1, "Resistor", "R1", 100.0, 100.0, "RN2")],
            ..Sheet::default()
        };
        // Resistor pin 1 is at -20 (x = 80), pin 2 at +20 (x = 120).
        s.wires = vec![
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[80.0, 100.0], [60.0, 100.0]],
            },
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[120.0, 100.0], [140.0, 100.0]],
            },
        ];
        s.labels = vec![
            NetLabel {
                locked: false,
                rot: 0,
                pos: [60.0, 100.0],
                text: "RIGHT".into(),
                style: None,
            },
            NetLabel {
                locked: false,
                rot: 0,
                pos: [140.0, 100.0],
                text: "LEFT".into(),
                style: None,
            },
        ];
        s.ensure_defs();
        let mut pcb = Pcb {
            footprints: vec![
                fp("R1", "RES-0603", 10.0, 10.0, 1),
                fp("JL", "RES-0603", 2.0, 10.0, 0),
                fp("JR", "RES-0603", 20.0, 10.0, 0),
            ],
            ..Pcb::default()
        };
        pcb.ensure_defs();
        let right = pcb.add_net("RIGHT", NetClass::DEFAULT);
        let left = pcb.add_net("LEFT", NetClass::DEFAULT);
        pcb.footprints[0].pad_nets = vec![("1".into(), right), ("2".into(), left)];
        pcb.footprints[1].pad_nets = vec![("1".into(), left)];
        pcb.footprints[2].pad_nets = vec![("1".into(), right)];
        let project = Project {
            docs: vec![
                Document {
                    id: 1,
                    name: "A.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(s)),
                },
                Document {
                    id: 2,
                    name: "A.PcbDoc".into(),
                    kind: DocKind::Pcb(Box::new(pcb)),
                },
            ],
            ..Project::new("Test.PrjPcb".into())
        };
        (project, lib)
    }

    fn net_name_of(nl: &Netlist, des: &str, pin: &str) -> String {
        nl.nets
            .iter()
            .find(|n| n.pins.iter().any(|p| p.designator == des && p.pin == pin))
            .map(|n| n.name.clone())
            .unwrap_or_default()
    }

    fn pcb_of(p: &Project) -> &Pcb {
        match &p.docs[1].kind {
            DocKind::Pcb(b) => b,
            _ => unreachable!(),
        }
    }

    #[test]
    fn pin_swap_shortens_the_ratsnest_and_the_schematic_agrees() {
        let (mut project, lib) = resistor_network_project();
        let before_nl = netlist::extract(&project, &lib);
        assert_eq!(net_name_of(&before_nl, "R1", "1"), "RIGHT");
        let plan = plan_pin_swaps(&project, 2, &lib, None).unwrap();
        assert_eq!(plan.changes.len(), 2, "pad swap and schematic swap: {:?}", plan.changes);
        assert!(plan.after_mm < plan.before_mm, "before {} after {}", plan.before_mm, plan.after_mm);
        assert!((wirelength_mm(pcb_of(&project)) - plan.before_mm).abs() < 1e-9);

        let applied = apply(&mut project, 2, &plan.changes).unwrap();
        assert_eq!(applied.sheet_doc, Some(1));
        assert_eq!(applied.messages.len(), 2);
        assert!((wirelength_mm(pcb_of(&project)) - plan.after_mm).abs() < 1e-9);

        // The schematic netlist: pin 1 now on LEFT, pin 2 on RIGHT.
        let nl = netlist::extract(&project, &lib);
        assert_eq!(net_name_of(&nl, "R1", "1"), "LEFT");
        assert_eq!(net_name_of(&nl, "R1", "2"), "RIGHT");
        // Board and schematic agree: Update PCB has nothing to change for R1's pads.
        let changes = netlist::eco::diff(&nl, pcb_of(&project));
        let stale: Vec<_> = changes.iter().filter(|c| matches!(c, netlist::eco::EcoChange::ConnectPad { designator, .. } | netlist::eco::EcoChange::DisconnectPad { designator, .. } if designator == "R1")).collect();
        assert!(stale.is_empty(), "R1 pads still differ: {stale:?}");
    }

    /// Sets the pin maps of the RN2 component of the fixture.
    fn set_rn2_maps(lib: &mut Library, maps: Vec<(String, Vec<(String, String)>)>) {
        lib.items.iter_mut().find(|c| c.name == "RN2").expect("RN2").pin_maps = maps;
    }

    fn pad_swap_pads(plan: &SwapPlan) -> Option<(String, String)> {
        plan.changes.iter().find_map(|c| match c {
            SwapChange::PadSwap { pad_a, pad_b, .. } => Some((pad_a.clone(), pad_b.clone())),
            _ => None,
        })
    }

    #[test]
    fn pin_swap_uses_the_map_of_the_placed_footprint() {
        let (project, mut lib) = resistor_network_project();
        // RES-0603 (the placed footprint) maps pin 1 to pad 2 and pin 2 to pad 1.
        set_rn2_maps(&mut lib, vec![("RES-0603".into(), vec![("1".into(), "2".into()), ("2".into(), "1".into())])]);
        let plan = plan_pin_swaps(&project, 2, &lib, None).unwrap();
        assert_eq!(pad_swap_pads(&plan), Some(("2".into(), "1".into())));
        // A map for another footprint is not used: the pads are the pins' numbers.
        set_rn2_maps(&mut lib, vec![("HDR-1x4".into(), vec![("1".into(), "2".into()), ("2".into(), "1".into())])]);
        let plan = plan_pin_swaps(&project, 2, &lib, None).unwrap();
        assert_eq!(pad_swap_pads(&plan), Some(("1".into(), "2".into())));
    }

    #[test]
    fn pin_swap_skips_an_unmapped_pin() {
        let (project, mut lib) = resistor_network_project();
        // Pin 2 has no pad on RES-0603: nothing to swap with pin 1.
        set_rn2_maps(&mut lib, vec![("RES-0603".into(), vec![("2".into(), String::new())])]);
        let plan = plan_pin_swaps(&project, 2, &lib, None).unwrap();
        assert!(plan.changes.is_empty(), "{:?}", plan.changes);
    }

    #[test]
    fn pin_swap_without_a_group_plans_nothing() {
        let (project, _) = resistor_network_project();
        let plain = lib();
        let plan = plan_pin_swaps(&project, 2, &plain, None).unwrap();
        assert!(plan.changes.is_empty());
        assert_eq!(plan.before_mm, plan.after_mm);
    }

    #[test]
    fn gate_swap_needs_the_flag_and_two_units() {
        let (project, lib) = resistor_network_project();
        // R1 is a single part: no gate :1 and :2.
        assert!(plan_gate_swap(&project, 2, &lib, "R1:1", "R1:2").is_err());
        assert!(plan_gate_swap(&project, 2, &lib, "R1", "R1:2").is_err());
    }

    #[test]
    fn gate_swap_on_a_two_unit_symbol_keeps_schematic_and_board_consistent() {
        // Two units of one symbol: unit 1 pins 1 (in) and 2 (out); unit 2 pins 3 (in) and 4 (out).
        let pin = |n: &str, part: u8, x: f32, y: f32| PinDef {
            number: n.into(),
            name: n.into(),
            ptype: PinType::Passive,
            pos: [x, y],
            len: 10.0,
            dir: 0,
            show_number: true,
            show_name: true,
            part,
        };
        let def = SymbolDef {
            name: "DUAL".into(),
            description: String::new(),
            prefix: "U".into(),
            default_value: String::new(),
            power: None,
            parts: 2,
            bbox: [[-20.0, -10.0], [20.0, 10.0]],
            part_offsets: vec![],
            alt0_name: String::new(),
            alternates: vec![],
            pins: vec![
                pin("1", 1, -20.0, 0.0),
                pin("2", 1, 20.0, 0.0),
                pin("3", 2, -20.0, 40.0),
                pin("4", 2, 20.0, 40.0),
            ],
            graphics: vec![],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        };
        let mut lib = lib();
        lib.items.push(LibComponent {
            name: "DUAL-G".into(),
            symbol: Some("DUAL".into()),
            footprints: vec!["HDR-1x4".into()],
            gate_swap: true,
            component_type: String::new(),
            pin_maps: vec![],
            ..LibComponent::blank()
        });
        let mut s = Sheet {
            parts: vec![part(1, "DUAL", "U1", 100.0, 100.0, "DUAL-G"), part(2, "DUAL", "U1", 100.0, 200.0, "DUAL-G")],
            ..Sheet::default()
        };
        s.parts[0].part = 1;
        s.parts[1].part = 2;
        s.symbols.insert("DUAL".into(), def);
        // Each gate's input (pin 1 of unit 1 at (80, 100); pin 3 of unit 2 at (80, 240)) on its own label.
        s.wires = vec![
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[80.0, 100.0], [60.0, 100.0]],
            },
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[80.0, 240.0], [60.0, 240.0]],
            },
        ];
        s.labels = vec![
            NetLabel {
                locked: false,
                rot: 0,
                pos: [60.0, 100.0],
                text: "IN_A".into(),
                style: None,
            },
            NetLabel {
                locked: false,
                rot: 0,
                pos: [60.0, 240.0],
                text: "IN_B".into(),
                style: None,
            },
        ];
        // Board: U1 (HDR-1x4) with IN_A on pad 1 and IN_B on pad 3. Connectors JA and JB sit on the
        // spots of pads 3 and 1, so the swap (pad 1 <-> pad 3) shortens both nets.
        let mut pcb = Pcb {
            footprints: vec![fp("U1", "HDR-1x4", 10.0, 10.0, 1)],
            ..Pcb::default()
        };
        pcb.ensure_defs();
        let pad_mm = |def: &str, n: &str| -> [f64; 2] {
            let d = crate::model::builtin_footprints().into_iter().find(|d| d.name == def).expect("definition");
            let p = d.pads.iter().find(|p| p.number == n).expect("pad");
            [p.pos[0].mm64(), p.pos[1].mm64()]
        };
        let (p1, p3) = (pad_mm("HDR-1x4", "1"), pad_mm("HDR-1x4", "3"));
        let res1 = pad_mm("RES-0603", "1");
        let u1 = (10.0, 10.0);
        let at = |spot: [f64; 2]| (spot[0] + u1.0 + 0.0, spot[1] + u1.1);
        let (x3, y3) = at(p3);
        let (x1, y1) = at(p1);
        pcb.footprints.push(fp("JA", "RES-0603", x3 - res1[0], y3 - res1[1], 0));
        pcb.footprints.push(fp("JB", "RES-0603", x1 - res1[0], y1 - res1[1], 0));
        pcb.ensure_defs();
        let a = pcb.add_net("IN_A", NetClass::DEFAULT);
        let b = pcb.add_net("IN_B", NetClass::DEFAULT);
        pcb.footprints[0].pad_nets = vec![("1".into(), a), ("3".into(), b)];
        pcb.footprints[1].pad_nets = vec![("1".into(), a)];
        pcb.footprints[2].pad_nets = vec![("1".into(), b)];
        let mut project = Project {
            docs: vec![
                Document {
                    id: 1,
                    name: "A.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(s)),
                },
                Document {
                    id: 2,
                    name: "A.PcbDoc".into(),
                    kind: DocKind::Pcb(Box::new(pcb)),
                },
            ],
            ..Project::new("Test.PrjPcb".into())
        };
        let plan = plan_gate_swap(&project, 2, &lib, "U1:1", "U1:2").unwrap();
        assert!(!plan.changes.is_empty(), "the swap should shorten the ratsnest");
        assert!(plan.after_mm < plan.before_mm, "before {} after {}", plan.before_mm, plan.after_mm);
        let _ = apply(&mut project, 2, &plan.changes).unwrap();
        // The schematic now puts IN_B on pin 1 of U1 and IN_A on pin 3; the board's U1 pads agree.
        let nl = netlist::extract(&project, &lib);
        assert_eq!(net_name_of(&nl, "U1", "1"), "IN_B");
        assert_eq!(net_name_of(&nl, "U1", "3"), "IN_A");
        assert!((wirelength_mm(pcb_of(&project)) - plan.after_mm).abs() < 1e-9);
        let u1_pads: Vec<(String, String)> = pcb_of(&project).footprints[0]
            .pad_nets
            .iter()
            .map(|(p, n)| (p.clone(), pcb_of(&project).net(*n).map(|x| x.name.clone()).unwrap_or_default()))
            .collect();
        assert!(u1_pads.contains(&("1".to_string(), "IN_B".to_string())), "{u1_pads:?}");
        assert!(u1_pads.contains(&("3".to_string(), "IN_A".to_string())), "{u1_pads:?}");
    }

    #[test]
    fn bad_gate_names_are_refused() {
        assert!(parse_gate("U1").is_err());
        assert!(parse_gate("U1:0").is_err());
        assert_eq!(parse_gate("U7:3").unwrap(), ("U7".to_string(), 3));
    }
}
