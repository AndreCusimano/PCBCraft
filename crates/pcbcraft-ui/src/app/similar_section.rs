//! The "Find Similar" section of a single object's Properties (schematic and board). A drop-down, "Select similar",
//! lists ready-made criteria with live counts ("Same net (14)"); picking one selects every object of the current
//! document that matches, so the multi-selection Properties can edit them together. Shift+F opens the drop-down.
//!
//! The criteria are plain functions (`sheet_criteria`, `footprint_criteria`, `item_criteria`), so their counts and
//! selections are tested without a window. The counts reuse the cores of `edit_ops::similar` (`similar_board`,
//! `similar_footprints`).
//!
//! Each Properties panel that shows the section calls `sheet_part_section` / `board_*_section`, which store the
//! picked selection in the egui temp memory; the panel's owner applies it with `take_sheet_pick` / `take_board_pick`.

use super::edit_ui::sel_of_item;
use crate::edit_ops::similar::{self as sim, SimilarCriteria};
use crate::model::{BoardItem, Part, Pcb, Sheet};
use crate::pcb::PcbSel;
use crate::sheet::Sel;
use crate::ui_kit;
use eframe::egui::{self, Id, Ui};

/// Temp-memory key: set (true) by Shift+F to open the drop-down of the section drawn next.
pub const FOCUS_REQ: &str = "find_similar_focus";
/// Temp-memory keys of the picks: the schematic selection and the board selection a criterion chose.
pub const SHEET_PICK: &str = "find_similar_sheet_pick";
pub const BOARD_PICK: &str = "find_similar_board_pick";
/// Id salt of the drop-down and memo key of the section's open state.
const COMBO: &str = "find_similar_combo";
const OPEN: &str = "find_similar_open";

/// One ready-made criterion: its label (without the count) and the objects of the document it selects.
#[derive(Clone, Debug, PartialEq)]
pub struct Criterion<T> {
    pub label: String,
    pub hits: Vec<T>,
}

fn crit<T>(label: impl Into<String>, hits: Vec<T>) -> Criterion<T> {
    Criterion { label: label.into(), hits }
}

// ---------------------------------------------------------------- schematic

/// The criteria of a schematic object: for a component (not a power port), same component, symbol, value and
/// footprint; for a net label, same name. The reference is never in its own list. Other kinds have none.
pub fn sheet_criteria(sheet: &Sheet, sel: Sel, fp_of: &dyn Fn(&Part) -> Vec<String>) -> Vec<Criterion<Sel>> {
    match sel {
        Sel::Part(i) => part_criteria(sheet, i, fp_of),
        Sel::Label(i) => {
            let Some(r) = sheet.labels.get(i) else { return vec![] };
            let hits = sheet
                .labels
                .iter()
                .enumerate()
                .filter(|(j, l)| *j != i && l.text == r.text)
                .map(|(j, _)| Sel::Label(j))
                .collect();
            vec![crit("Same name", hits)]
        }
        _ => vec![],
    }
}

fn part_criteria(sheet: &Sheet, i: usize, fp_of: &dyn Fn(&Part) -> Vec<String>) -> Vec<Criterion<Sel>> {
    let Some(r) = sheet.parts.get(i) else { return vec![] };
    if sheet.is_power(r) {
        return vec![];
    }
    let rfp = fp_of(r).into_iter().next();
    let others: Vec<(usize, &Part)> = sheet.parts.iter().enumerate().filter(|(j, p)| *j != i && !sheet.is_power(p)).collect();
    let pick = |f: &dyn Fn(&Part) -> bool| -> Vec<Sel> { others.iter().filter(|(_, p)| f(p)).map(|(j, _)| Sel::Part(*j)).collect() };
    vec![
        crit("Same component", pick(&|p| !r.component.is_empty() && p.component == r.component)),
        crit("Same symbol", pick(&|p| p.symbol == r.symbol)),
        crit(format!("Same value {}", r.value), pick(&|p| p.value == r.value)),
        crit("Same footprint", pick(&|p| rfp.is_some() && fp_of(p).into_iter().next() == rfp)),
    ]
}

// ---------------------------------------------------------------- board

/// The criteria of a board footprint: same component, same footprint, same value, same side.
pub fn footprint_criteria(pcb: &Pcb, fi: usize) -> Vec<Criterion<PcbSel>> {
    let Some(f) = pcb.footprints.get(fi) else { return vec![] };
    // Footprints of the given designators, as selections (the reference is not among them).
    let by_des = |ds: Vec<String>| -> Vec<PcbSel> {
        pcb.footprints
            .iter()
            .enumerate()
            .filter(|(j, x)| *j != fi && ds.contains(&x.designator))
            .map(|(j, _)| PcbSel::Fp(j))
            .collect()
    };
    let des = f.designator.clone();
    let same_comp: Vec<PcbSel> = pcb
        .footprints
        .iter()
        .enumerate()
        .filter(|(j, x)| *j != fi && !f.component.is_empty() && x.component == f.component)
        .map(|(j, _)| PcbSel::Fp(j))
        .collect();
    vec![
        crit("Same component", same_comp),
        crit("Same footprint", by_des(sim::similar_footprints(pcb, &des, true, false, false))),
        crit("Same value", by_des(sim::similar_footprints(pcb, &des, false, true, false))),
        crit("Same side", by_des(sim::similar_footprints(pcb, &des, false, false, true))),
    ]
}

/// The criteria of a board track segment, via or pad (`item`); `reference` is the selection it stands for, which
/// is left out of the hits (a pad's footprint, for one). Track: same net, width, layer. Via: same net, size.
/// Pad: same footprint pad, same net.
pub fn item_criteria(pcb: &Pcb, item: BoardItem, reference: PcbSel) -> Vec<Criterion<PcbSel>> {
    let by_items = |label: &str, c: SimilarCriteria| -> Criterion<PcbSel> {
        let mut hits: Vec<PcbSel> = vec![];
        for o in sim::similar_board(pcb, item, &c) {
            if let Some(s) = sel_of_item(o).filter(|s| *s != reference) {
                if !hits.contains(&s) {
                    hits.push(s);
                }
            }
        }
        crit(label, hits)
    };
    let kind = SimilarCriteria {
        same_kind: true,
        ..Default::default()
    };
    match item {
        BoardItem::TrackSeg { .. } => vec![
            by_items(
                "Same net",
                SimilarCriteria {
                    same_net: true,
                    ..kind.clone()
                },
            ),
            by_items(
                "Same width",
                SimilarCriteria {
                    same_width: true,
                    ..kind.clone()
                },
            ),
            by_items("Same layer", SimilarCriteria { same_layer: true, ..kind }),
        ],
        BoardItem::Via(i) => {
            let size: Vec<PcbSel> = match pcb.vias.get(i) {
                Some(v) => pcb
                    .vias
                    .iter()
                    .enumerate()
                    .filter(|(j, o)| *j != i && o.dia == v.dia && o.hole == v.hole)
                    .map(|(j, _)| PcbSel::Via(j))
                    .collect(),
                None => vec![],
            };
            vec![by_items("Same net", SimilarCriteria { same_net: true, ..kind }), crit("Same size", size)]
        }
        BoardItem::Pad { .. } => vec![
            by_items(
                "Same footprint pad",
                SimilarCriteria {
                    same_footprint: true,
                    ..kind.clone()
                },
            ),
            by_items("Same net", SimilarCriteria { same_net: true, ..kind }),
        ],
        _ => vec![],
    }
}

// ---------------------------------------------------------------- drawing

/// The section: a header and the drop-down "Select similar", each criterion as "label (count)". Returns the hits of
/// the criterion picked this frame. Shift+F (`FOCUS_REQ`) opens the drop-down.
pub fn show<T: Clone>(ui: &mut Ui, criteria: &[Criterion<T>]) -> Option<Vec<T>> {
    let open_id = Id::new(OPEN);
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(true);
    ui_kit::section(ui, "Find Similar", &mut open);
    ui.data_mut(|d| d.insert_temp(open_id, open));
    if !open {
        return None;
    }
    let focus = ui.data_mut(|d| d.remove_temp::<bool>(Id::new(FOCUS_REQ))).unwrap_or(false);
    if focus {
        let popup = ui.make_persistent_id(COMBO).with("popup");
        ui.memory_mut(|m| m.open_popup(popup));
    }
    let mut picked: Option<Vec<T>> = None;
    ui_kit::combo(ui, COMBO, "Select similar", ui_kit::ComboW::Medium, |ui| {
        for c in criteria {
            let n = c.hits.len();
            let text = format!("{} ({n})", c.label);
            if ui.add_enabled(n > 0, egui::SelectableLabel::new(false, text)).clicked() {
                picked = Some(c.hits.clone());
            }
        }
        if criteria.is_empty() {
            ui.weak("No criteria for this object");
        }
    });
    picked
}

/// The schematic part `i` (or label) Properties' section: its picks go to `SHEET_PICK`.
pub fn sheet_section(ui: &mut Ui, sheet: &Sheet, sel: Sel) {
    let crits = sheet_criteria(sheet, sel, &|p| crate::sheet::props_part::footprints_of(p));
    if let Some(hits) = show(ui, &crits) {
        ui.ctx().data_mut(|d| d.insert_temp(Id::new(SHEET_PICK), hits));
    }
}

/// A board object's section (one object selected): a footprint, or a track segment, via or pad (`item`). The picks
/// go to `BOARD_PICK`. `reference` is the selection the item stands for.
pub fn board_section(ui: &mut Ui, pcb: &Pcb, fp: Option<usize>, item: Option<BoardItem>, reference: PcbSel) {
    let crits = match (fp, item) {
        (Some(fi), _) => footprint_criteria(pcb, fi),
        (None, Some(it)) => item_criteria(pcb, it, reference),
        _ => return,
    };
    if let Some(hits) = show(ui, &crits) {
        ui.ctx().data_mut(|d| d.insert_temp(Id::new(BOARD_PICK), hits));
    }
}

/// The schematic selection a section picked this frame, if any (the caller sets it as the selection).
pub fn take_sheet_pick(ctx: &egui::Context) -> Option<Vec<Sel>> {
    ctx.data_mut(|d| d.remove_temp::<Vec<Sel>>(Id::new(SHEET_PICK)))
}

/// The board selection a section picked this frame, if any.
pub fn take_board_pick(ctx: &egui::Context) -> Option<Vec<PcbSel>> {
    ctx.data_mut(|d| d.remove_temp::<Vec<PcbSel>>(Id::new(BOARD_PICK)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, FootprintDef, Layer, NetId, NetLabel, PadDef, PadLayers, Pcb, Track, Via, ViaFill};
    use crate::units::Nm;

    /// The count of the criterion labelled `label` (panics when there is none).
    fn hits_of<T: Clone + std::fmt::Debug>(crits: &[Criterion<T>], label: &str) -> Vec<T> {
        crits
            .iter()
            .find(|c| c.label == label)
            .unwrap_or_else(|| panic!("no criterion {label}: {crits:?}"))
            .hits
            .clone()
    }

    fn sheet_part(sym: &str, des: &str, value: &str, comp: &str) -> Part {
        Part {
            symbol: sym.into(),
            designator: des.into(),
            value: value.into(),
            component: comp.into(),
            ..Default::default()
        }
    }

    /// The footprint of a component in these tests: "FP_<component>" (a component without one has none).
    fn fp_of(p: &Part) -> Vec<String> {
        if p.component.is_empty() {
            vec![]
        } else {
            vec![format!("FP_{}", p.component)]
        }
    }

    #[test]
    fn schematic_part_counts_and_selections() {
        let mut sheet = Sheet::default();
        sheet.use_symbol("Resistor");
        sheet.use_symbol("Capacitor");
        sheet.parts = vec![
            sheet_part("Resistor", "R1", "10k", "RES_10K"),
            sheet_part("Resistor", "R2", "10k", "RES_10K"),
            sheet_part("Resistor", "R3", "1k", "RES_1K"),
            sheet_part("Capacitor", "C1", "10k", ""),
        ];
        let c = sheet_criteria(&sheet, Sel::Part(0), &fp_of);
        assert_eq!(hits_of(&c, "Same component"), vec![Sel::Part(1)]);
        assert_eq!(hits_of(&c, "Same symbol"), vec![Sel::Part(1), Sel::Part(2)]);
        assert_eq!(hits_of(&c, "Same value 10k"), vec![Sel::Part(1), Sel::Part(3)], "the label names the value");
        assert_eq!(hits_of(&c, "Same footprint"), vec![Sel::Part(1)]);
        // The reference is never in its own list; a part with no component matches no "Same component".
        assert!(c.iter().all(|x| !x.hits.contains(&Sel::Part(0))));
        let cap = sheet_criteria(&sheet, Sel::Part(3), &fp_of);
        assert!(hits_of(&cap, "Same component").is_empty(), "no component, no match");
        assert_eq!(hits_of(&cap, "Same value 10k"), vec![Sel::Part(0), Sel::Part(1)]);
    }

    #[test]
    fn power_ports_and_other_objects_have_no_part_criteria() {
        let mut sheet = Sheet::default();
        sheet.use_symbol("Ground Port");
        sheet.parts.push(sheet_part("Ground Port", "#PWR1", "GND", ""));
        assert!(sheet_criteria(&sheet, Sel::Part(0), &fp_of).is_empty());
        assert!(sheet_criteria(&sheet, Sel::None, &fp_of).is_empty());
    }

    #[test]
    fn net_label_same_name() {
        let mut sheet = Sheet::default();
        let label = |text: &str, y: f32| NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, y],
            text: text.into(),
            style: None,
        };
        sheet.labels = vec![label("VCC", 0.0), label("VCC", 5.0), label("GND", 9.0)];
        let c = sheet_criteria(&sheet, Sel::Label(0), &fp_of);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].label, "Same name");
        assert_eq!(c[0].hits, vec![Sel::Label(1)]);
        assert!(sheet_criteria(&sheet, Sel::Label(2), &fp_of)[0].hits.is_empty(), "GND has no other label");
    }

    /// A footprint of definition "R0603" with the given value, component and pad nets.
    fn board_fp(des: &str, comment: &str, component: &str, nets: &[(&str, u32)], bottom: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "R0603".into(),
            designator: des.into(),
            comment: comment.into(),
            pos: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            rot_deg: 0.0,
            bottom,
            component: component.into(),
            locked: false,
            pad_nets: nets.iter().map(|(p, n)| (p.to_string(), NetId(*n))).collect(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn board_track(layer: Layer, width: f64, y: f64, net: u32) -> Track {
        Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: vec![[Nm::from_mm(0.0), Nm::from_mm(y)], [Nm::from_mm(10.0), Nm::from_mm(y)]],
            net: NetId(net),
        }
    }

    fn board_via(dia: f64, hole: f64, net: u32) -> Via {
        Via {
            stitch_area: None,
            locked: false,
            template: None,
            stack: crate::model::ViaStack::Simple,
            hole_tol: [crate::units::Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: crate::model::PadConnect::Rule,
            classes: vec![],
            pos: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            dia: Nm::from_mm(dia),
            hole: Nm::from_mm(hole),
            net: NetId(net),
            from: Layer::Top,
            to: Layer::Bottom,
            fill: ViaFill::default(),
            tented: [false; 2],
            backdrill: None,
        }
    }

    /// Footprints R1 and R2 (both 10k, RES_10K, nets 1 and 2 on pad 1 / pad 2 of R2 = net 3), R3 (1k, bottom side);
    /// tracks t0 (Top, 0.2 mm, net 1), t1 (Top, 0.2 mm, net 2), t2 (Bottom, 0.3 mm, net 1); vias v0 and v1 (0.6/0.3
    /// mm, nets 1 and 2) and v2 (0.8/0.4 mm, net 1). All footprints have pads "1" and "2".
    fn board() -> Pcb {
        let mut p = Pcb::default();
        let pad = |n: &str| PadDef {
            number: n.into(),
            pos: [Nm(0), Nm(0)],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            layers: PadLayers::Top,
            ..Default::default()
        };
        p.fp_defs.insert(
            "R0603".into(),
            FootprintDef {
                name: "R0603".into(),
                pads: vec![pad("1"), pad("2")],
                ..Default::default()
            },
        );
        p.footprints = vec![
            board_fp("R1", "10k", "RES_10K", &[("1", 1), ("2", 2)], false),
            board_fp("R2", "10k", "RES_10K", &[("1", 1), ("2", 3)], false),
            board_fp("R3", "1k", "RES_1K", &[], true),
        ];
        p.tracks = vec![
            board_track(Layer::Top, 0.2, 0.0, 1),
            board_track(Layer::Top, 0.2, 4.0, 2),
            board_track(Layer::Bottom, 0.3, 8.0, 1),
        ];
        p.vias = vec![board_via(0.6, 0.3, 1), board_via(0.6, 0.3, 2), board_via(0.8, 0.4, 1)];
        p
    }

    #[test]
    fn board_footprint_counts_and_selections() {
        let pcb = board();
        let c = footprint_criteria(&pcb, 0);
        assert_eq!(hits_of(&c, "Same component"), vec![PcbSel::Fp(1)]);
        assert_eq!(hits_of(&c, "Same footprint"), vec![PcbSel::Fp(1), PcbSel::Fp(2)], "all three share R0603");
        assert_eq!(hits_of(&c, "Same value"), vec![PcbSel::Fp(1)], "the comment is the value");
        assert_eq!(hits_of(&c, "Same side"), vec![PcbSel::Fp(1)], "R3 is on the bottom side");
    }

    #[test]
    fn track_counts_and_selections() {
        let pcb = board();
        let t0 = BoardItem::TrackSeg { track: 0, seg: 0 };
        let c = item_criteria(&pcb, t0, PcbSel::Track(0));
        assert_eq!(hits_of(&c, "Same net"), vec![PcbSel::TrackSeg(2, 0)], "net 1, the reference left out");
        assert_eq!(hits_of(&c, "Same width"), vec![PcbSel::TrackSeg(1, 0)], "0.2 mm; t2 is 0.3 mm");
        assert_eq!(hits_of(&c, "Same layer"), vec![PcbSel::TrackSeg(1, 0)], "Top layer");
    }

    #[test]
    fn via_counts_and_selections() {
        let pcb = board();
        let c = item_criteria(&pcb, BoardItem::Via(0), PcbSel::Via(0));
        assert_eq!(hits_of(&c, "Same net"), vec![PcbSel::Via(2)]);
        assert_eq!(hits_of(&c, "Same size"), vec![PcbSel::Via(1)], "0.6/0.3 mm; v2 is 0.8/0.4 mm");
    }

    #[test]
    fn pad_counts_and_selections() {
        let pcb = board();
        let pad = BoardItem::Pad { fp: 0, pad: 0 };
        let c = item_criteria(&pcb, pad, PcbSel::Fp(0));
        // Pads of the same footprint definition are R2's and R3's (R1's other pad is the reference's footprint).
        assert_eq!(hits_of(&c, "Same footprint pad"), vec![PcbSel::Fp(1), PcbSel::Fp(2)]);
        // Pad 1 of R1 is on net 1, as is pad 1 of R2 (R3 has no nets).
        assert_eq!(hits_of(&c, "Same net"), vec![PcbSel::Fp(1)]);
    }

    #[test]
    fn a_picked_criterion_selects_its_hits_and_an_empty_one_selects_nothing() {
        let pcb = board();
        let c = footprint_criteria(&pcb, 0);
        let same_side = c.iter().find(|x| x.label == "Same side").expect("Same side");
        assert_eq!(same_side.hits.len(), 1, "the drop-down shows (1) and picking it selects R3 only");
        // An item criterion with no hits is an empty selection, and the reference is never in it.
        let none = item_criteria(&pcb, BoardItem::TrackSeg { track: 2, seg: 0 }, PcbSel::TrackSeg(2, 0));
        assert!(hits_of(&none, "Same width").is_empty());
        assert!(none.iter().all(|x| !x.hits.contains(&PcbSel::TrackSeg(2, 0))));
    }
}
