//! Properties of several board objects of the same kind (footprints, pads, pours, strings, arcs, fills and
//! regions, lines and graphics, rooms): the kind's fields in multi-edit mode. A field shows the value every
//! selected object shares, or "—" (`ui_kit::mixed`); an edit applies to all of them in the frame it is made, so
//! the Properties take one undo step for it (see `panels::properties_ui`). The location is absolute: X and Y of
//! each object's reference point (`ref_point`), so typing one moves every object to it. Tracks and vias have their
//! own multi forms (`props_track::form`, `props_via::form`).
//!
//! A selection of mixed kinds shows how many objects of each kind it holds; a click on a kind narrows the
//! selection to it.
//!
//! The pure parts (`*_shared`, `apply_*`) are tested; the forms only read them and pass the edits on.

use super::props_track::{layer_combo, net_combo, net_options};
use super::selection::{is_locked, locked_count, locked_skipped_notice, translate_all};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::mixed::{common, xy_row, MixedBool, MixedCheck, MixedChoice, MixedF32, MIXED};
use crate::ui_kit::section_mem;
use crate::units::{Nm, Pt};
use eframe::egui::{self, Ui};

/// The same-kind groups that have a multi form here.
#[derive(Clone, Debug, PartialEq)]
pub enum Group {
    Fps(Vec<usize>),
    Pads(Vec<(usize, usize)>),
    Pours(Vec<usize>),
    Texts(Vec<usize>),
    Arcs(Vec<usize>),
    /// Fills and regions together: (fills, regions).
    Areas(Vec<usize>, Vec<usize>),
    /// Lines and graphic shapes together: (lines, graphics).
    Lines(Vec<usize>, Vec<usize>),
    Rooms(Vec<usize>),
}

/// The group of `sels` when they are two or more objects of one kind with a multi form.
pub fn group_of(pcb: &Pcb, sels: &[PcbSel]) -> Option<Group> {
    if sels.len() < 2 {
        return None;
    }
    let all = |f: &dyn Fn(PcbSel) -> Option<usize>| -> Option<Vec<usize>> { sels.iter().map(|s| f(*s)).collect() };
    if let Some(v) = all(&|s| {
        if let PcbSel::Fp(i) = s {
            (i < pcb.footprints.len()).then_some(i)
        } else {
            None
        }
    }) {
        return Some(Group::Fps(v));
    }
    if let Some(v) = sels
        .iter()
        .map(|s| if let PcbSel::Pad(i, k) = s { Some((*i, *k)) } else { None })
        .collect::<Option<Vec<_>>>()
    {
        return Some(Group::Pads(v));
    }
    if let Some(v) = all(&|s| if let PcbSel::Pour(i) = s { (i < pcb.pours.len()).then_some(i) } else { None }) {
        return Some(Group::Pours(v));
    }
    if let Some(v) = all(&|s| if let PcbSel::Text(i) = s { (i < pcb.texts.len()).then_some(i) } else { None }) {
        return Some(Group::Texts(v));
    }
    if let Some(v) = all(&|s| if let PcbSel::Arc(i) = s { (i < pcb.arcs.len()).then_some(i) } else { None }) {
        return Some(Group::Arcs(v));
    }
    if let Some(v) = all(&|s| if let PcbSel::Room(i) = s { (i < pcb.rooms.len()).then_some(i) } else { None }) {
        return Some(Group::Rooms(v));
    }
    if sels
        .iter()
        .all(|s| matches!(s, PcbSel::Fill(i) if *i < pcb.fills.len()) || matches!(s, PcbSel::Region(i) if *i < pcb.regions.len()))
    {
        let f = sels.iter().filter_map(|s| if let PcbSel::Fill(i) = s { Some(*i) } else { None }).collect();
        let r = sels.iter().filter_map(|s| if let PcbSel::Region(i) = s { Some(*i) } else { None }).collect();
        return Some(Group::Areas(f, r));
    }
    if sels
        .iter()
        .all(|s| matches!(s, PcbSel::Line(i) if *i < pcb.lines.len()) || matches!(s, PcbSel::Graphic(i) if *i < pcb.graphics.len()))
    {
        let l = sels.iter().filter_map(|s| if let PcbSel::Line(i) = s { Some(*i) } else { None }).collect();
        let g = sels.iter().filter_map(|s| if let PcbSel::Graphic(i) = s { Some(*i) } else { None }).collect();
        return Some(Group::Lines(l, g));
    }
    None
}

// ---------------------------------------------------------------- footprints

/// What the app feeds the footprint form before it is drawn: the footprints the selected components' library
/// component offers (empty unless every selected footprint comes from the same one) and each footprint's BOM
/// type (None when it is not linked to a schematic part).
#[derive(Clone, Debug, Default)]
pub struct FpFeed {
    pub choices: Vec<String>,
    pub types: Vec<(u64, Option<PartType>)>,
}

/// A change of several footprints the app makes (it reaches the library and the schematic): one undo step on
/// each document it touches.
#[derive(Clone, Debug, PartialEq)]
pub enum FpRequest {
    Footprint(Vec<u64>, String),
    Type(Vec<u64>, PartType),
}

/// The fields several footprints share (None = mixed).
#[derive(Clone, Debug, PartialEq)]
pub struct FpShared {
    pub bottom: Option<bool>,
    pub rot: Option<f32>,
    pub locked: Option<bool>,
    pub footprint: Option<String>,
    pub component: Option<String>,
    pub show_designator: Option<bool>,
    pub show_comment: Option<bool>,
    pub designator: Option<String>,
    pub comment: Option<String>,
    pub designator_height: Option<f32>,
}

pub fn fp_shared(pcb: &Pcb, idx: &[usize]) -> FpShared {
    let fps: Vec<&Footprint> = idx.iter().filter_map(|i| pcb.footprints.get(*i)).collect();
    FpShared {
        bottom: common(fps.iter().map(|f| f.bottom)),
        rot: common(fps.iter().map(|f| f.rot_deg)),
        locked: common(fps.iter().map(|f| f.locked)),
        footprint: common(fps.iter().map(|f| f.footprint.clone())),
        component: common(fps.iter().map(|f| f.component.clone())),
        show_designator: common(fps.iter().filter_map(|f| pcb.def_of(f).map(|d| f.designator_shown(d)))),
        show_comment: common(fps.iter().map(|f| !f.hide_comment)),
        designator: common(fps.iter().map(|f| f.designator.clone())),
        comment: common(fps.iter().map(|f| f.comment.clone())),
        designator_height: common(fps.iter().filter_map(|f| pcb.def_of(f).map(|d| super::text_style::designator_height(f, d)))),
    }
}

/// One edit of several footprints.
#[derive(Clone, Debug, PartialEq)]
pub enum FpSet {
    Bottom(bool),
    Rot(f32),
    Locked(bool),
    ShowDesignator(bool),
    ShowComment(bool),
    DesignatorHeight(f32),
}

/// Applies `set` to the footprints `idx`. A locked footprint keeps its side and rotation. The designator and
/// comment visibility are each footprint's own (the definition is not changed). True when something changed.
pub fn apply_fps(pcb: &mut Pcb, idx: &[usize], set: &FpSet) -> bool {
    let mut changed = false;
    for &i in idx {
        let Some(f) = pcb.footprints.get_mut(i) else { continue };
        match set {
            FpSet::Bottom(b) if !f.locked && f.bottom != *b => {
                f.bottom = *b;
                changed = true;
            }
            FpSet::Rot(r) if !f.locked => {
                let r = super::props_component::normalise_rot(*r);
                changed |= f.rot_deg != r;
                f.rot_deg = r;
            }
            FpSet::ShowDesignator(on) if f.show_designator != Some(*on) => {
                f.show_designator = Some(*on);
                changed = true;
            }
            FpSet::ShowComment(on) if f.hide_comment == *on => {
                f.hide_comment = !*on;
                changed = true;
            }
            FpSet::Locked(l) if f.locked != *l => {
                f.locked = *l;
                changed = true;
            }
            FpSet::DesignatorHeight(h) => {
                let h = h.clamp(0.3, 20.0);
                let anchor = super::text_style::DESIGNATOR_ANCHOR;
                let mut s = f.designator_style.clone().unwrap_or_else(|| TextStyle {
                    align: anchor.0,
                    valign: anchor.1,
                    ..TextStyle::default()
                });
                if s.size != Some(h) {
                    s.size = Some(h);
                    f.designator_style = Some(s);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

fn fps_form(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, idx: &[usize], sels: &[PcbSel], mm: bool) -> bool {
    let mut sets = vec![];
    let mut moved = false;
    // Location (X/Y), Rotation, then Lock, as the single component's panel shows them.
    if section_mem(ui, "Component › Location", "Location") {
        moved = location_rows(ui, pcb, sels, mm);
        let sh = fp_shared(pcb, idx);
        if let Some(r) = MixedF32::new("mfp_rot", sh.rot).suffix("°").decimals(2).show_row(ui, "Rotation") {
            sets.push(FpSet::Rot(r));
        }
        if let Some(l) = ui_kit::lock_row_mixed(ui, sh.locked) {
            sets.push(FpSet::Locked(l));
        }
    }
    let sh = fp_shared(pcb, idx);
    if section_mem(ui, "Component › Properties", "Properties") {
        ui_kit::prop_row(ui, "Layer", |ui| {
            let cur = sh.bottom.map(|b| if b { Layer::Bottom } else { Layer::Top });
            if let Some(l) = layer_combo(ui, "mfp_layer", cur, &[Layer::Top, Layer::Bottom], st) {
                sets.push(FpSet::Bottom(l == Layer::Bottom));
            }
        });
        // The BOM type lives on the linked schematic parts: the app sets it there.
        let types: Vec<Option<PartType>> = st.fp_multi.types.iter().map(|(_, t)| *t).collect();
        ui_kit::prop_row(ui, "Type", |ui| {
            if types.iter().all(|t| t.is_none()) {
                ui.add_enabled(false, egui::Label::new("-"))
                    .on_hover_text("Not linked to schematic parts, so they have no BOM type");
                return;
            }
            let opts: Vec<(PartType, String)> = PartType::ALL.iter().map(|t| (*t, t.label().to_string())).collect();
            if let Some(t) = MixedChoice::new("mfp_type", common(types.iter().copied()).flatten(), &opts).show(ui) {
                let uids = st.fp_multi.types.iter().filter(|(_, t)| t.is_some()).map(|(u, _)| *u).collect();
                st.fp_multi_req = Some(FpRequest::Type(uids, t));
            }
        });
        // The designators and comments (read here, "—" when they differ), each with the eye that shows / hides it.
        let w = ui_kit::FORM_VALUE_W - ui_kit::TOGGLE_SIZE - 12.0;
        ui_kit::prop_row(ui, "Designator", |ui| {
            crate::sheet::props_part::read_field(ui, sh.designator.as_deref().unwrap_or(MIXED), w);
            if let Some(on) = ui_kit::eye_toggle_mixed(ui, sh.show_designator) {
                sets.push(FpSet::ShowDesignator(on));
            }
        });
        ui_kit::prop_row(ui, "Comment", |ui| {
            crate::sheet::props_part::read_field(ui, sh.comment.as_deref().unwrap_or(MIXED), w);
            if let Some(on) = ui_kit::eye_toggle_mixed(ui, sh.show_comment) {
                sets.push(FpSet::ShowComment(on));
            }
        });
        let unit = if mm { " mm" } else { " mil" };
        let to_shown = |v: f32| if mm { v } else { v / 0.0254 };
        if let Some(h) = MixedF32::new("mfp_des_h", sh.designator_height.map(to_shown))
            .suffix(unit)
            .show_row(ui, "Designator Height")
        {
            sets.push(FpSet::DesignatorHeight(if mm { h } else { h * 0.0254 }));
        }
    }
    if section_mem(ui, "Component › Footprint", "Footprint") {
        ui_kit::prop_row(ui, "Footprint Name", |ui| {
            let choices = st.fp_multi.choices.clone();
            if choices.len() > 1 && sh.component.as_deref().is_some_and(|c| !c.is_empty()) {
                let opts: Vec<(usize, String)> = choices.iter().cloned().enumerate().collect();
                let cur = sh.footprint.as_ref().and_then(|f| choices.iter().position(|c| c == f));
                if let Some(k) = MixedChoice::new("mfp_fp", cur, &opts).show(ui) {
                    let uids = idx.iter().filter_map(|i| pcb.footprints.get(*i)).map(|f| f.uid).collect();
                    st.fp_multi_req = Some(FpRequest::Footprint(uids, choices[k].clone()));
                }
            } else {
                let w = ui.available_width();
                crate::sheet::props_part::read_field(ui, sh.footprint.as_deref().unwrap_or(MIXED), w);
            }
        });
        ui_kit::prop_row(ui, "Library", |ui| {
            ui.label(sh.component.as_deref().map_or(MIXED, |c| if c.is_empty() { "-" } else { c }))
        });
    }
    let mut changed = moved;
    for s in &sets {
        changed |= apply_fps(pcb, idx, s);
    }
    changed
}

// ---------------------------------------------------------------- pads

/// The fields several pads share (None = mixed). Sizes and the hole in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct PadShared {
    pub shape: Option<PadShape>,
    pub w: Option<Nm>,
    pub h: Option<Nm>,
    pub hole: Option<Nm>,
}

fn pad_of(pcb: &Pcb, (fi, k): (usize, usize)) -> Option<&PadDef> {
    pcb.def_of(pcb.footprints.get(fi)?)?.pads.get(k)
}

pub fn pad_shared(pcb: &Pcb, pads: &[(usize, usize)]) -> PadShared {
    let ps: Vec<&PadDef> = pads.iter().filter_map(|p| pad_of(pcb, *p)).collect();
    PadShared {
        shape: common(ps.iter().map(|p| p.shape)),
        w: common(ps.iter().map(|p| p.size[0])),
        h: common(ps.iter().map(|p| p.size[1])),
        hole: common(ps.iter().map(|p| p.hole)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadSet {
    Shape(PadShape),
    W(Nm),
    H(Nm),
    Hole(Nm),
}

/// Applies `set` to the pads (component, pad) of `pads`. Pads are part of the footprint definition, so every
/// component of that definition follows (as the one-pad form says).
pub fn apply_pads(pcb: &mut Pcb, pads: &[(usize, usize)], set: PadSet) -> bool {
    let mut changed = false;
    for &(fi, k) in pads {
        let Some(name) = pcb.footprints.get(fi).map(|f| f.footprint.clone()) else {
            continue;
        };
        let Some(p) = pcb.fp_defs.get_mut(&name).and_then(|d| d.pads.get_mut(k)) else {
            continue;
        };
        let before = (p.shape, p.size, p.hole);
        match set {
            PadSet::Shape(s) => p.shape = s,
            PadSet::W(v) => p.size[0] = v,
            PadSet::H(v) => p.size[1] = v,
            PadSet::Hole(v) => p.hole = v,
        }
        changed |= before != (p.shape, p.size, p.hole);
    }
    changed
}

fn pads_form(ui: &mut Ui, pcb: &mut Pcb, pads: &[(usize, usize)], mm: bool) -> bool {
    let sh = pad_shared(pcb, pads);
    let mut sets = vec![];
    ui.weak("Pads belong to their footprint definition: every component using it follows. The net is set one pad at a time.");
    let opts = [
        (PadShape::Round, "Round".to_string()),
        (PadShape::Rect, "Rectangle".to_string()),
        (PadShape::Slot, "Slot".to_string()),
    ];
    ui_kit::prop_row(ui, "Shape", |ui| {
        if let Some(s) = MixedChoice::new("mpad_shape", sh.shape, &opts).show(ui) {
            sets.push(PadSet::Shape(s));
        }
    });
    if let Some(v) = len_row(ui, "mpad_w", "X Size", sh.w, mm) {
        sets.push(PadSet::W(v));
    }
    if let Some(v) = len_row(ui, "mpad_h", "Y Size", sh.h, mm) {
        sets.push(PadSet::H(v));
    }
    if let Some(v) = len_row(ui, "mpad_hole", "Hole Size", sh.hole, mm) {
        sets.push(PadSet::Hole(v));
    }
    sets.into_iter().fold(false, |c, s| apply_pads(pcb, pads, s) | c)
}

// ---------------------------------------------------------------- pours

#[derive(Clone, Debug, PartialEq)]
pub struct PourShared {
    pub net: Option<NetId>,
    pub layer: Option<Layer>,
    pub priority: Option<u32>,
    pub remove_islands: Option<bool>,
    pub remove_dead: Option<bool>,
    pub min_area: Option<f64>,
}

pub fn pour_shared(pcb: &Pcb, idx: &[usize]) -> PourShared {
    let ps: Vec<&Pour> = idx.iter().filter_map(|i| pcb.pours.get(*i)).collect();
    PourShared {
        net: common(ps.iter().map(|p| p.net)),
        layer: common(ps.iter().map(|p| p.layer)),
        priority: common(ps.iter().map(|p| p.priority)),
        remove_islands: common(ps.iter().map(|p| p.remove_islands)),
        remove_dead: common(ps.iter().map(|p| p.remove_dead)),
        min_area: common(ps.iter().map(|p| p.min_area_mm2)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PourSet {
    Net(NetId),
    Layer(Layer),
    Priority(u32),
    RemoveIslands(bool),
    RemoveDead(bool),
    MinArea(f64),
}

/// Applies `set` to the pours `idx` (the caller refills them).
pub fn apply_pours(pcb: &mut Pcb, idx: &[usize], set: PourSet) -> bool {
    let mut changed = false;
    for &i in idx {
        let Some(p) = pcb.pours.get_mut(i) else { continue };
        let c = match set {
            PourSet::Net(n) => std::mem::replace(&mut p.net, n) != n,
            PourSet::Layer(l) => std::mem::replace(&mut p.layer, l) != l,
            PourSet::Priority(v) => std::mem::replace(&mut p.priority, v) != v,
            PourSet::RemoveIslands(v) => std::mem::replace(&mut p.remove_islands, v) != v,
            PourSet::RemoveDead(v) => std::mem::replace(&mut p.remove_dead, v) != v,
            PourSet::MinArea(v) => std::mem::replace(&mut p.min_area_mm2, v) != v,
        };
        changed |= c;
    }
    changed
}

fn pours_form(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, idx: &[usize]) -> bool {
    let sh = pour_shared(pcb, idx);
    let opts = net_options(pcb);
    let copper: Vec<Layer> = pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect();
    let mut sets = vec![];
    ui_kit::prop_row(ui, "Net", |ui| {
        if let Some(n) = net_combo(ui, "mpour_net", sh.net, &opts) {
            sets.push(PourSet::Net(n));
        }
    });
    ui_kit::prop_row(ui, "Layer", |ui| {
        if let Some(l) = layer_combo(ui, "mpour_layer", sh.layer, &copper, st) {
            sets.push(PourSet::Layer(l));
        }
    });
    if let Some(v) = MixedF32::new("mpour_prio", sh.priority.map(|p| p as f32))
        .decimals(0)
        .range(0.0, 999.0)
        .show_row(ui, "Pour Order")
    {
        sets.push(PourSet::Priority(v as u32));
    }
    ui_kit::prop_row(ui, "Remove Islands", |ui| {
        if let Some(v) = MixedCheck::new("mpour_isl", sh.remove_islands).show(ui) {
            sets.push(PourSet::RemoveIslands(v));
        }
    });
    if let Some(v) = MixedF32::new("mpour_area", sh.min_area.map(|a| a as f32))
        .suffix(" sq.mm")
        .range(0.0, 1e6)
        .show_row(ui, "Islands Less Than")
    {
        sets.push(PourSet::MinArea(v as f64));
    }
    ui_kit::prop_row(ui, "Remove Dead Copper", |ui| {
        if let Some(v) = MixedCheck::new("mpour_dead", sh.remove_dead).show(ui) {
            sets.push(PourSet::RemoveDead(v));
        }
    });
    let changed = sets.into_iter().fold(false, |c, s| apply_pours(pcb, idx, s) | c);
    if changed {
        crate::board::pour::fill_all(pcb);
    }
    changed
}

// ---------------------------------------------------------------- strings, arcs, areas, lines, rooms

/// A shared edit of the simple kinds: layer, width, net, text height, room side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SimpleSet {
    Layer(Layer),
    Width(Nm),
    Net(NetId),
    Height(Nm),
    Bottom(bool),
    /// Turn of strings and designators, degrees.
    Rot(f32),
}

/// Applies `set` to every object of `sels` that has the field. True when something changed.
pub fn apply_simple(pcb: &mut Pcb, sels: &[PcbSel], set: SimpleSet) -> bool {
    fn put<T: PartialEq + Copy>(slot: &mut T, v: T) -> bool {
        std::mem::replace(slot, v) != v
    }
    let mut changed = false;
    for s in sels {
        // A locked object keeps its layer and net (the shared edits of several objects leave it out).
        if is_locked(pcb, *s) {
            continue;
        }
        changed |= match (*s, set) {
            (PcbSel::Track(i) | PcbSel::TrackSeg(i, _), SimpleSet::Width(w)) => pcb.tracks.get_mut(i).is_some_and(|t| put(&mut t.width, w)),
            (PcbSel::Text(i), SimpleSet::Layer(l)) => pcb.texts.get_mut(i).is_some_and(|t| put(&mut t.layer, l)),
            (PcbSel::Text(i), SimpleSet::Height(h)) => pcb.texts.get_mut(i).is_some_and(|t| put(&mut t.height, h)),
            (PcbSel::Text(i), SimpleSet::Rot(r)) => pcb.texts.get_mut(i).is_some_and(|t| put(&mut t.rot_deg, r)),
            (PcbSel::Arc(i), SimpleSet::Layer(l)) => pcb.arcs.get_mut(i).is_some_and(|a| put(&mut a.layer, l)),
            (PcbSel::Arc(i), SimpleSet::Width(w)) => pcb.arcs.get_mut(i).is_some_and(|a| put(&mut a.width, w)),
            (PcbSel::Arc(i), SimpleSet::Net(n)) => pcb.arcs.get_mut(i).is_some_and(|a| put(&mut a.net, n)),
            (PcbSel::Fill(i), SimpleSet::Layer(l)) => pcb.fills.get_mut(i).is_some_and(|a| put(&mut a.layer, l)),
            (PcbSel::Fill(i), SimpleSet::Net(n)) => pcb.fills.get_mut(i).is_some_and(|a| put(&mut a.net, n)),
            (PcbSel::Region(i), SimpleSet::Layer(l)) => pcb.regions.get_mut(i).is_some_and(|a| put(&mut a.layer, l)),
            (PcbSel::Region(i), SimpleSet::Net(n)) => pcb.regions.get_mut(i).is_some_and(|a| put(&mut a.net, n)),
            (PcbSel::Line(i), SimpleSet::Layer(l)) => pcb.lines.get_mut(i).is_some_and(|a| put(&mut a.layer, l)),
            (PcbSel::Line(i), SimpleSet::Width(w)) => pcb.lines.get_mut(i).is_some_and(|a| put(&mut a.width, w)),
            (PcbSel::Graphic(i), SimpleSet::Layer(l)) => pcb.graphics.get_mut(i).is_some_and(|a| put(&mut a.layer, l)),
            (PcbSel::Graphic(i), SimpleSet::Width(w)) => pcb.graphics.get_mut(i).is_some_and(|a| put(&mut a.width, w)),
            (PcbSel::Room(i), SimpleSet::Bottom(b)) => pcb.rooms.get_mut(i).is_some_and(|r| put(&mut r.bottom, b)),
            _ => false,
        };
    }
    changed
}

/// The shared value of one field over `sels` (None = mixed or no object has it).
pub fn simple_shared<T: PartialEq>(pcb: &Pcb, sels: &[PcbSel], get: impl Fn(&Pcb, PcbSel) -> Option<T>) -> Option<T> {
    common(sels.iter().filter_map(|s| get(pcb, *s)))
}

fn layer_of(pcb: &Pcb, s: PcbSel) -> Option<Layer> {
    match s {
        PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => pcb.tracks.get(t).map(|t| t.layer),
        PcbSel::Pour(i) => pcb.pours.get(i).map(|p| p.layer),
        PcbSel::Dimension(i) => pcb.dimensions.get(i).map(|d| d.layer),
        PcbSel::Fp(i) => pcb.footprints.get(i).map(|f| if f.bottom { Layer::Bottom } else { Layer::Top }),
        PcbSel::Text(i) => pcb.texts.get(i).map(|t| t.layer),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|t| t.layer),
        PcbSel::Fill(i) => pcb.fills.get(i).map(|t| t.layer),
        PcbSel::Region(i) => pcb.regions.get(i).map(|t| t.layer),
        PcbSel::Line(i) => pcb.lines.get(i).map(|t| t.layer),
        PcbSel::Graphic(i) => pcb.graphics.get(i).map(|t| t.layer),
        _ => None,
    }
}

/// The width of an object drawn with a pen: a track, arc, line or graphic shape; None for the rest.
fn width_of(pcb: &Pcb, s: PcbSel) -> Option<Nm> {
    match s {
        PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => pcb.tracks.get(t).map(|t| t.width),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|t| t.width),
        PcbSel::Line(i) => pcb.lines.get(i).map(|t| t.width),
        PcbSel::Graphic(i) => pcb.graphics.get(i).map(|t| t.width),
        _ => None,
    }
}

fn net_of(pcb: &Pcb, s: PcbSel) -> Option<NetId> {
    match s {
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|t| t.net),
        PcbSel::Fill(i) => pcb.fills.get(i).map(|t| t.net),
        PcbSel::Region(i) => pcb.regions.get(i).map(|t| t.net),
        _ => None,
    }
}

/// Whether a mixed selection shows the Width row: some objects are drawn with a pen (`width_of`) and every other
/// one is a via (routing picks up vias with the tracks; the width is set on the tracks and the vias keep their size).
pub fn shows_width(pcb: &Pcb, sels: &[PcbSel]) -> bool {
    sels.iter().any(|s| width_of(pcb, *s).is_some()) && sels.iter().all(|s| width_of(pcb, *s).is_some() || matches!(s, PcbSel::Via(_)))
}

/// A length row (mm or mil) over a shared value; Some(new) when one was typed.
fn len_row(ui: &mut Ui, id: &str, label: &str, cur: Option<Nm>, mm: bool) -> Option<Nm> {
    let unit = if mm { " mm" } else { " mil" };
    let shown = cur.map(|v| if mm { v.mm() } else { v.mm() / 0.0254 });
    let v = MixedF32::new(id, shown).suffix(unit).range(0.0, 1e5).show_row(ui, label)?;
    Some(Nm::from_mm_f32(if mm { v } else { v * 0.0254 }))
}

fn simple_form(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, sels: &[PcbSel], group: &Group, mm: bool) -> bool {
    let mut sets = vec![];
    let all_layers = super::obj_shapes::board_layers(pcb);
    let (layers, width, net, height, side) = match group {
        Group::Texts(_) => (
            pcb.bar_layers().into_iter().filter(|l| !l.is_copper()).collect::<Vec<_>>(),
            false,
            false,
            true,
            false,
        ),
        Group::Arcs(_) => (all_layers, true, true, false, false),
        Group::Areas(..) => (pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect(), false, true, false, false),
        Group::Lines(..) => (all_layers, true, false, false, false),
        Group::Rooms(_) => (vec![], false, false, false, true),
        _ => return false,
    };
    if !layers.is_empty() {
        let cur = simple_shared(pcb, sels, layer_of);
        ui_kit::prop_row(ui, "Layer", |ui| {
            if let Some(l) = layer_combo(ui, "msimple_layer", cur, &layers, st) {
                sets.push(SimpleSet::Layer(l));
            }
        });
    }
    if net {
        let opts = net_options(pcb);
        let cur = simple_shared(pcb, sels, net_of);
        ui_kit::prop_row(ui, "Net", |ui| {
            if let Some(n) = net_combo(ui, "msimple_net", cur, &opts) {
                sets.push(SimpleSet::Net(n));
            }
        });
    }
    if width {
        if let Some(w) = len_row(ui, "msimple_w", "Width", simple_shared(pcb, sels, width_of), mm) {
            sets.push(SimpleSet::Width(w));
        }
    }
    if height {
        let cur = simple_shared(pcb, sels, |p, s| if let PcbSel::Text(i) = s { p.texts.get(i).map(|t| t.height) } else { None });
        if let Some(h) = len_row(ui, "msimple_h", "Text Height", cur, mm) {
            sets.push(SimpleSet::Height(h));
        }
        let rot = simple_shared(pcb, sels, |p, s| if let PcbSel::Text(i) = s { p.texts.get(i).map(|t| t.rot_deg) } else { None });
        if let Some(r) = MixedF32::new("msimple_rot", rot).suffix("°").decimals(1).show_row(ui, "Rotation") {
            sets.push(SimpleSet::Rot(r.rem_euclid(360.0)));
        }
    }
    if side {
        let cur = simple_shared(pcb, sels, |p, s| if let PcbSel::Room(i) = s { p.rooms.get(i).map(|r| r.bottom) } else { None });
        ui_kit::prop_row(ui, "Side", |ui| {
            if let Some(b) = MixedBool::new("msimple_side", cur).names("Bottom", "Top").show(ui) {
                sets.push(SimpleSet::Bottom(b));
            }
        });
    }
    let mut changed = sets.into_iter().fold(false, |c, s| apply_simple(pcb, sels, s) | c);
    // Strings share one look: the style rows apply to all of them.
    if matches!(group, Group::Texts(_)) {
        changed |= super::text_style::multi_ui(ui, pcb, sels, mm);
    }
    changed
}

// ---------------------------------------------------------------- location

/// The point an object's own Properties shows as its location (a line-like object: its first vertex). None for
/// objects without one (pads, designators, and graphics without a point).
fn ref_point(pcb: &Pcb, s: PcbSel) -> Option<Pt> {
    Some(match s {
        PcbSel::Fp(i) => pcb.footprints.get(i)?.pos,
        PcbSel::Track(i) => *pcb.tracks.get(i)?.points.first()?,
        PcbSel::TrackSeg(t, k) => *pcb.tracks.get(t)?.points.get(k)?,
        PcbSel::Via(i) => pcb.vias.get(i)?.pos,
        PcbSel::Text(i) => pcb.texts.get(i)?.pos,
        PcbSel::Arc(i) => pcb.arcs.get(i)?.center,
        PcbSel::Fill(i) => pcb.fills.get(i)?.min,
        PcbSel::Region(i) => *pcb.regions.get(i)?.outline.first()?,
        PcbSel::Line(i) => pcb.lines.get(i)?.a,
        PcbSel::KeepOut(i) => *pcb.keepouts.get(i)?.outline.first()?,
        PcbSel::Dimension(i) => pcb.dimensions.get(i)?.a,
        PcbSel::Room(i) => *pcb.rooms.get(i)?.outline.first()?,
        PcbSel::Pour(i) => *pcb.pours.get(i)?.outline.first()?,
        PcbSel::Hole(i) => pcb.holes.get(i)?.pos,
        PcbSel::PourCutout(i) => *pcb.pour_cutouts.get(i)?.points.first()?,
        PcbSel::Note(i) => pcb.notes.get(i)?.min,
        PcbSel::Graphic(i) => match &pcb.graphics.get(i)?.shape {
            BoardShapeKind::Circle { c, .. } | BoardShapeKind::Ellipse { c, .. } | BoardShapeKind::EllArc { c, .. } => *c,
            BoardShapeKind::Rect { min, .. } | BoardShapeKind::RoundRect { min, .. } | BoardShapeKind::Image { min, .. } => *min,
            BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => *points.first()?,
        },
        PcbSel::StitchArea(i) => *pcb.stitch_areas.get(i)?.outline.first()?,
        PcbSel::None | PcbSel::Pad(..) | PcbSel::FpDesignator(_) => return None,
    })
}

/// The move that puts a reference point at the wanted X and/or Y (a missing one keeps its axis).
fn axis_moves(p: Pt, x: Option<Nm>, y: Option<Nm>) -> Pt {
    [x.map_or(Nm::ZERO, |t| t - p[0]), y.map_or(Nm::ZERO, |t| t - p[1])]
}

/// X / Y of the objects' reference points, absolute, from the display origin with Y up (as the single forms show
/// them): the shared value, or "—" where the objects differ. Typing one moves every object to it, keeping the
/// other axis (locked components stay where they are).
fn location_rows(ui: &mut Ui, pcb: &mut Pcb, sels: &[PcbSel], mm: bool) -> bool {
    let refs: Vec<(PcbSel, Pt)> = sels.iter().filter_map(|s| ref_point(pcb, *s).map(|p| (*s, p))).collect();
    if refs.is_empty() {
        return false;
    }
    let o = super::origin::display_origin(pcb);
    let per = if mm { 1.0 } else { 1.0 / 0.0254 };
    let xs: Vec<f32> = refs.iter().map(|(_, p)| (p[0] - o[0]).mm() * per).collect();
    let ys: Vec<f32> = refs.iter().map(|(_, p)| (o[1] - p[1]).mm() * per).collect();
    let suffix = if mm { " mm" } else { " mil" };
    let decimals = if mm { 3 } else { 2 };
    let (x, y) = xy_row(ui, "mloc", "Location", common(xs), common(ys), suffix, decimals);
    // A typed value is in the shown unit; the board stores nanometres, Y down.
    let to_nm = |v: f32| Nm::from_mm_f32(if mm { v } else { v * 0.0254 });
    let mut changed = false;
    for (s, p) in &refs {
        let by = match (x, y) {
            (Some(v), _) => axis_moves(*p, Some(o[0] + to_nm(v)), None),
            (None, Some(v)) => axis_moves(*p, None, Some(o[1] - to_nm(v))),
            (None, None) => continue,
        };
        changed |= translate_all(pcb, &[*s], by);
    }
    changed
}

// ---------------------------------------------------------------- forms

fn title(g: &Group) -> &'static str {
    match g {
        Group::Fps(_) => "Components",
        Group::Pads(_) => "Pads",
        Group::Pours(_) => "Polygons",
        Group::Texts(_) => "Strings",
        Group::Arcs(_) => "Arcs",
        Group::Areas(..) => "Fills and Regions",
        Group::Lines(..) => "Lines and Graphics",
        Group::Rooms(_) => "Rooms",
    }
}

/// The multi form of `group` (from `group_of`). True when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, sels: &[PcbSel], group: &Group, mm: bool) -> bool {
    ui.label(ui_kit::bold_text(format!("{} {} selected", sels.len(), title(group))));
    ui.separator();
    ui.weak(format!("A \"{MIXED}\" field holds different values; a change applies to all selected objects."));
    ui.add_space(4.0);
    if let Group::Fps(_) = group {
        if st.lib_row.as_ref().is_some_and(|row| crate::app::libsync_ui::row_ui(ui, row)) {
            st.lib_update = true;
        }
    }
    let mut changed = match group {
        Group::Fps(idx) => return fps_form(ui, pcb, st, idx, sels, mm),
        Group::Pads(p) => return pads_form(ui, pcb, p, mm),
        Group::Pours(idx) => pours_form(ui, pcb, st, idx),
        _ => simple_form(ui, pcb, st, sels, group, mm),
    };
    ui.add_space(4.0);
    changed |= location_rows(ui, pcb, sels, mm);
    // The padlock right after the location (as the single panels show it), when every object has one (several
    // fills): a mixed one locks all.
    if !matches!(group, Group::Pours(_)) && sels.iter().all(|s| lock_of(pcb, *s).is_some()) {
        if let Some(on) = ui_kit::lock_row_mixed(ui, common(sels.iter().filter_map(|s| lock_of(pcb, *s)))) {
            changed |= set_lock(pcb, sels, on);
        }
    }
    changed
}

/// The kind name a mixed selection is counted by; also the kind a click narrows to.
pub fn count_label(s: PcbSel) -> &'static str {
    match s {
        PcbSel::None => "",
        PcbSel::Fp(_) => "Components",
        PcbSel::Pad(..) => "Pads",
        PcbSel::Track(_) | PcbSel::TrackSeg(..) => "Tracks",
        PcbSel::Via(_) => "Vias",
        PcbSel::Text(_) => "Strings",
        PcbSel::FpDesignator(_) => "Designators",
        PcbSel::Arc(_) => "Arcs",
        PcbSel::Fill(_) | PcbSel::Region(_) => "Fills and Regions",
        PcbSel::Line(_) | PcbSel::Graphic(_) => "Lines and Graphics",
        PcbSel::KeepOut(_) => "Keepouts",
        PcbSel::Dimension(_) => "Dimensions",
        PcbSel::Room(_) => "Rooms",
        PcbSel::Pour(_) => "Polygons",
        PcbSel::Hole(_) => "Holes",
        PcbSel::PourCutout(_) => "Polygon Cutouts",
        PcbSel::Note(_) => "Notes",
        PcbSel::StitchArea(_) => "Stitching Areas",
    }
}

/// How many objects of each kind `sels` holds, in the order the kinds first appear.
pub fn kind_counts(sels: &[PcbSel]) -> Vec<(&'static str, usize)> {
    let mut counts: Vec<(&'static str, usize)> = vec![];
    for s in sels {
        let label = count_label(*s);
        match counts.iter_mut().find(|(l, _)| *l == label) {
            Some(c) => c.1 += 1,
            None => counts.push((label, 1)),
        }
    }
    counts
}

/// Narrows the selection to the objects counted under `label`.
pub fn narrow_to(st: &mut PcbState, sels: &[PcbSel], label: &str) {
    let keep: Vec<PcbSel> = sels.iter().copied().filter(|s| count_label(*s) == label).collect();
    st.sel = keep.first().copied().unwrap_or(PcbSel::None);
    st.multi = if keep.len() > 1 { keep } else { vec![] };
}

/// Whether `l` can hold `s`: copper tracks and pours on copper layers, footprints on the top or bottom side, every
/// other kind on any board layer.
pub fn layer_takes(s: PcbSel, l: Layer) -> bool {
    match s {
        PcbSel::Track(_) | PcbSel::TrackSeg(..) | PcbSel::Pour(_) => l.is_copper(),
        PcbSel::Fp(_) => matches!(l, Layer::Top | Layer::Bottom),
        _ => true,
    }
}

/// The net of a copper object (a track, via, pour, or an arc, fill or region on a copper layer); None for the rest.
fn copper_net_of(pcb: &Pcb, s: PcbSel) -> Option<NetId> {
    match s {
        PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => pcb.tracks.get(t).map(|t| t.net),
        PcbSel::Via(i) => pcb.vias.get(i).map(|v| v.net),
        PcbSel::Pour(i) => pcb.pours.get(i).map(|p| p.net),
        PcbSel::Arc(i) => pcb.arcs.get(i).filter(|a| a.layer.is_copper()).map(|a| a.net),
        PcbSel::Fill(i) => pcb.fills.get(i).filter(|f| f.layer.is_copper()).map(|f| f.net),
        PcbSel::Region(i) => pcb.regions.get(i).filter(|r| r.layer.is_copper()).map(|r| r.net),
        _ => None,
    }
}

/// Sets the net of the copper objects of `sels` (the others are left). Returns (changed, the objects left).
fn set_net(pcb: &mut Pcb, sels: &[PcbSel], net: NetId) -> (bool, Vec<PcbSel>) {
    let mut changed = false;
    let mut left = vec![];
    for s in sels {
        if copper_net_of(pcb, *s).is_none() || is_locked(pcb, *s) {
            left.push(*s);
            continue;
        }
        changed |= match *s {
            PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => pcb.tracks.get_mut(t).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            PcbSel::Via(i) => pcb.vias.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            PcbSel::Pour(i) => pcb.pours.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            PcbSel::Arc(i) => pcb.arcs.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            PcbSel::Fill(i) => pcb.fills.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            PcbSel::Region(i) => pcb.regions.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.net, net) != net),
            _ => false,
        };
    }
    (changed, left)
}

/// Sets the layer of the objects of `sels` that can take it and are not locked (footprints keep their side when
/// locked). Returns (changed, the objects left: locked, or on a layer they cannot take).
fn set_layer(pcb: &mut Pcb, sels: &[PcbSel], l: Layer) -> (bool, Vec<PcbSel>) {
    let mut changed = false;
    let mut left = vec![];
    for s in sels {
        if is_locked(pcb, *s) || !layer_takes(*s, l) {
            left.push(*s);
            continue;
        }
        changed |= match *s {
            PcbSel::Track(t) | PcbSel::TrackSeg(t, _) => pcb.tracks.get_mut(t).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Pour(i) => pcb.pours.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Fp(i) => pcb
                .footprints
                .get_mut(i)
                .is_some_and(|f| std::mem::replace(&mut f.bottom, l == Layer::Bottom) != (l == Layer::Bottom)),
            PcbSel::Text(i) => pcb.texts.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Arc(i) => pcb.arcs.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Fill(i) => pcb.fills.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Region(i) => pcb.regions.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Line(i) => pcb.lines.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Graphic(i) => pcb.graphics.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            PcbSel::Dimension(i) => pcb.dimensions.get_mut(i).is_some_and(|x| std::mem::replace(&mut x.layer, l) != l),
            _ => false,
        };
    }
    if changed && sels.iter().any(|s| matches!(s, PcbSel::Pour(_))) {
        crate::board::pour::fill_all(pcb);
    }
    (changed, left)
}

/// The lock of a lockable object (every board kind, see `selection::lock_flag`); None for a pad or a designator.
pub fn lock_of(pcb: &Pcb, s: PcbSel) -> Option<bool> {
    super::selection::lock_flag(pcb, s)
}

/// Sets the lock flag of the lockable objects of `sels` (the flag itself may change on a locked object).
fn set_lock(pcb: &mut Pcb, sels: &[PcbSel], on: bool) -> bool {
    let mut changed = false;
    for s in sels {
        changed |= super::selection::lock_flag_mut(pcb, *s).is_some_and(|f| std::mem::replace(f, on) != on);
    }
    changed
}

/// The notice for objects a shared edit left alone: locked ones, and ones that cannot take the value.
fn left_notice(pcb: &Pcb, left: &[PcbSel], what: &str) -> Option<String> {
    if left.is_empty() {
        return None;
    }
    let locked = left.iter().filter(|s| is_locked(pcb, **s)).count();
    let other = left.len() - locked;
    let mut parts = vec![];
    if locked > 0 {
        parts.push(format!("{locked} locked"));
    }
    if other > 0 {
        parts.push(format!("{other} that cannot take the {what}"));
    }
    Some(format!("Left as they were: {}", parts.join(", ")))
}

/// Properties of a selection of several kinds: the count per kind, each a link that narrows the selection to
/// it, then the properties all of them share: X/Y (absolute), Layer when all are single-layer objects, Net when
/// all are copper, Width of the objects drawn with a pen (`shows_width`), Lock when all have a lock. Each edit is one undo step (the caller's); the objects it cannot
/// change are left and a notice says which (Messages). Strings with designators keep their shared style rows.
pub fn summary_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, sels: &[PcbSel], mm: bool) -> bool {
    ui.label(ui_kit::bold_text(format!("{} objects selected", sels.len())));
    ui.separator();
    ui.weak("Click a kind to select only its objects.");
    ui.add_space(2.0);
    let mut pick = None;
    for (label, n) in kind_counts(sels) {
        ui_kit::prop_row(ui, label, |ui| {
            if ui.link(n.to_string()).on_hover_text(format!("Select only the {label}")).clicked() {
                pick = Some(label);
            }
        });
    }
    if let Some(label) = pick {
        narrow_to(st, sels, label);
        return false;
    }
    // Strings and designators share one look: the style rows apply to all of them.
    if sels.iter().all(|s| matches!(s, PcbSel::Text(_) | PcbSel::FpDesignator(_))) {
        return text_designator_form(ui, pcb, sels, mm);
    }
    let mut changed = false;
    ui.add_space(4.0);
    // X / Y: the reference points, absolute, as the multi forms show them.
    if sels.iter().any(|s| ref_point(pcb, *s).is_some()) {
        let before_locked = locked_count(pcb, sels);
        changed |= location_rows(ui, pcb, sels, mm);
        if before_locked > 0 {
            st.notice = locked_skipped_notice(before_locked).or(st.notice.take());
        }
    }
    // Lock, right after the location (as the single panels show it): when every object has a lock.
    if sels.iter().all(|s| lock_of(pcb, *s).is_some()) {
        let cur = common(sels.iter().filter_map(|s| lock_of(pcb, *s)));
        if let Some(on) = ui_kit::lock_row_mixed(ui, cur) {
            changed |= set_lock(pcb, sels, on);
        }
    }
    // Layer: when every object is on one layer; the choices are the layers all of them can take.
    if sels.iter().all(|s| layer_of(pcb, *s).is_some()) {
        let cur = common(sels.iter().filter_map(|s| layer_of(pcb, *s)));
        let opts: Vec<Layer> = super::obj_shapes::board_layers(pcb)
            .into_iter()
            .filter(|l| sels.iter().all(|s| layer_takes(*s, *l)))
            .collect();
        if !opts.is_empty() {
            ui_kit::prop_row(ui, "Layer", |ui| {
                if let Some(l) = layer_combo(ui, "msum_layer", cur, &opts, st) {
                    let (c, left) = set_layer(pcb, sels, l);
                    changed |= c;
                    st.notice = left_notice(pcb, &left, "layer").or(st.notice.take());
                }
            });
        }
    }
    // Net: when every object is copper.
    if sels.iter().all(|s| copper_net_of(pcb, *s).is_some()) {
        let opts = net_options(pcb);
        let cur = common(sels.iter().filter_map(|s| copper_net_of(pcb, *s)));
        ui_kit::prop_row(ui, "Net", |ui| {
            if let Some(n) = net_combo(ui, "msum_net", cur, &opts) {
                let (c, left) = set_net(pcb, sels, n);
                changed |= c;
                st.notice = left_notice(pcb, &left, "net").or(st.notice.take());
            }
        });
    }
    // Width: of the objects drawn with a pen (tracks, arcs, lines, graphic shapes), see `shows_width`; locked ones
    // and vias keep theirs.
    if shows_width(pcb, sels) {
        let cur = common(sels.iter().filter_map(|s| width_of(pcb, *s)));
        if let Some(w) = len_row(ui, "msum_w", "Width", cur, mm).filter(|w| *w > Nm::ZERO) {
            changed |= apply_simple(pcb, sels, SimpleSet::Width(w));
            let left: Vec<PcbSel> = sels.iter().copied().filter(|s| is_locked(pcb, *s) || width_of(pcb, *s).is_none()).collect();
            st.notice = left_notice(pcb, &left, "width").or(st.notice.take());
        }
    }
    changed
}

/// Several strings and/or designators: the designator height as a mixed field (when all are designators; "—"
/// where they differ, one edit sets all), then the style rows they share. Each keeps its own height.
fn text_designator_form(ui: &mut Ui, pcb: &mut Pcb, sels: &[PcbSel], mm: bool) -> bool {
    let idx: Vec<usize> = sels
        .iter()
        .filter_map(|s| if let PcbSel::FpDesignator(i) = s { Some(*i) } else { None })
        .collect();
    let mut changed = false;
    if idx.len() == sels.len() {
        let sh = fp_shared(pcb, &idx);
        let unit = if mm { " mm" } else { " mil" };
        let to_shown = |v: f32| if mm { v } else { v / 0.0254 };
        if let Some(h) = MixedF32::new("mdesig_h", sh.designator_height.map(to_shown))
            .suffix(unit)
            .show_row(ui, "Text Height")
        {
            let set = FpSet::DesignatorHeight(if mm { h } else { h * 0.0254 });
            changed |= apply_fps(pcb, &idx, &set);
        }
    }
    changed | super::text_style::multi_ui(ui, pcb, sels, mm)
}

/// A row "label | field" for a mixed number (the shared Properties row look).
trait ShowRow {
    fn show_row(self, ui: &mut Ui, label: &str) -> Option<f32>;
}

impl ShowRow for MixedF32<'_> {
    fn show_row(self, ui: &mut Ui, label: &str) -> Option<f32> {
        let mut out = None;
        ui_kit::prop_row(ui, label, |ui| out = self.show(ui));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_kit::mixed::shown;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn board() -> Pcb {
        let mut pcb = demo_pcb_with_nets();
        pcb.footprints.truncate(3);
        assert_eq!(pcb.footprints.len(), 3, "the demo board has three footprints to select");
        pcb.footprints[1].rot_deg = 90.0;
        pcb.arcs = (0..3)
            .map(|k| BoardArc {
                locked: false,
                layer: Layer::Top,
                net: NetId::NONE,
                center: mm(10.0 * k as f64, 5.0),
                radius: Nm::from_mm(2.0),
                start_deg: 0.0,
                end_deg: 90.0,
                width: Nm::from_mm(0.2 + 0.1 * k as f64),
            })
            .collect();
        pcb.rooms = (0..2)
            .map(|k| Room {
                locked: false,
                name: format!("R{k}"),
                bottom: k == 1,
                outline: vec![mm(0.0, 0.0), mm(5.0, 0.0), mm(5.0, 5.0)],
                components: vec![],
                sheet: String::new(),
            })
            .collect();
        pcb.pours = (0..2)
            .map(|k| Pour {
                locked: false,
                fill_mode: crate::model::PourFill::Solid,
                pad_connect: crate::model::PadConnect::Rule,
                name: format!("P{k}"),
                layer: Layer::Top,
                net: NetId::NONE,
                outline: vec![mm(0.0, 0.0), mm(5.0, 0.0), mm(5.0, 5.0)],
                priority: k,
                remove_islands: true,
                min_area_mm2: 0.0,
                remove_dead: false,
                filled: vec![],
            })
            .collect();
        pcb
    }

    #[test]
    fn a_mixed_padlock_locks_every_footprint_and_a_mixed_eye_shows_every_designator() {
        use crate::ui_kit::{test_drive, toggle_rects};
        let ctx = test_drive::ctx();
        let mut pcb = board();
        pcb.footprints[1].locked = true;
        pcb.footprints[2].show_designator = Some(false);
        let sels = [PcbSel::Fp(0), PcbSel::Fp(1), PcbSel::Fp(2)];
        let group = group_of(&pcb, &sels).unwrap();
        let mut st = PcbState::new();
        let mut f = |ui: &mut Ui| {
            form(ui, &mut pcb, &mut st, &sels, &group, true);
        };
        test_drive::run(&ctx, vec![], &mut f);
        let lock = toggle_rects(&ctx, "lock")[0];
        let eyes = toggle_rects(&ctx, "eye");
        test_drive::click(&ctx, lock.center(), &mut f);
        test_drive::click(&ctx, eyes[0].center(), &mut f);
        drop(f);
        assert!(pcb.footprints.iter().all(|f| f.locked), "all locked");
        assert!(pcb.footprints.iter().all(|f| f.show_designator == Some(true)), "all designators shown");
    }

    #[test]
    fn the_comment_eye_of_several_footprints_hides_each_and_leaves_the_definitions() {
        let mut pcb = board();
        let before = pcb.fp_defs.clone();
        assert!(apply_fps(&mut pcb, &[0, 1], &FpSet::ShowComment(false)));
        assert!(apply_fps(&mut pcb, &[0], &FpSet::ShowDesignator(false)));
        assert!(pcb.footprints[0].hide_comment && pcb.footprints[1].hide_comment && !pcb.footprints[2].hide_comment);
        assert_eq!(pcb.footprints[0].show_designator, Some(false));
        assert_eq!(pcb.footprints[1].show_designator, None);
        assert_eq!(pcb.fp_defs, before, "the definitions are not changed");
        assert!(!apply_fps(&mut pcb, &[0], &FpSet::ShowComment(false)), "no change the second time");
    }

    /// The edit as the Properties make it: the board before the change is one undo step.
    fn edit_with_undo(pcb: &mut Pcb, st: &mut PcbState, f: impl FnOnce(&mut Pcb) -> bool) {
        let before = pcb.clone();
        if f(pcb) {
            super::super::edit::push_undo_snapshot(before, st);
        }
    }

    #[test]
    fn footprints_show_star_where_they_differ_and_edits_apply_to_all_in_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let idx = [0, 1, 2];
        assert_eq!(group_of(&pcb, &[PcbSel::Fp(0), PcbSel::Fp(1), PcbSel::Fp(2)]), Some(Group::Fps(idx.to_vec())));
        let sh = fp_shared(&pcb, &idx);
        assert_eq!(shown(sh.rot, |r| r.to_string()), MIXED, "the rotations differ");
        assert_eq!(sh.locked, Some(false));
        let before: Vec<f32> = pcb.footprints.iter().map(|f| f.rot_deg).collect();
        edit_with_undo(&mut pcb, &mut st, |p| {
            apply_fps(p, &idx, &FpSet::Rot(45.0)) | apply_fps(p, &idx, &FpSet::Bottom(true))
        });
        assert!(pcb.footprints.iter().all(|f| f.rot_deg == 45.0 && f.bottom));
        assert_eq!(fp_shared(&pcb, &idx).rot, Some(45.0));
        assert_eq!(st.undo.len(), 1, "one undo step");
        super::super::edit::undo(&mut pcb, &mut st);
        assert_eq!(pcb.footprints.iter().map(|f| f.rot_deg).collect::<Vec<_>>(), before);
        assert!(pcb.footprints.iter().all(|f| !f.bottom));
    }

    #[test]
    fn several_designators_show_a_mixed_height_and_take_one_height_in_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let idx = [0, 1];
        let sels = [PcbSel::FpDesignator(0), PcbSel::FpDesignator(1)];
        // Two designators of different heights: the field shows "—".
        pcb.footprints[0].designator_style = Some(TextStyle {
            size: Some(1.0),
            ..TextStyle::default()
        });
        pcb.footprints[1].designator_style = Some(TextStyle {
            size: Some(2.0),
            ..TextStyle::default()
        });
        assert_eq!(fp_shared(&pcb, &idx).designator_height, None, "heights differ: mixed");
        assert_eq!(group_of(&pcb, &sels), None, "designators have no multi group of their own: the text form");
        let before: Vec<Option<f32>> = pcb.footprints.iter().map(|f| f.designator_style.as_ref().and_then(|s| s.size)).collect();
        edit_with_undo(&mut pcb, &mut st, |p| apply_fps(p, &idx, &FpSet::DesignatorHeight(1.5)));
        assert_eq!(fp_shared(&pcb, &idx).designator_height, Some(1.5));
        assert_eq!(st.undo.len(), 1, "one undo step");
        assert!(pcb.footprints[2].designator_style.is_none(), "a designator outside the selection is kept");
        super::super::edit::undo(&mut pcb, &mut st);
        assert_eq!(
            pcb.footprints
                .iter()
                .map(|f| f.designator_style.as_ref().and_then(|s| s.size))
                .collect::<Vec<_>>(),
            before
        );
    }

    #[test]
    fn a_locked_footprint_keeps_its_rotation_in_a_multi_edit() {
        let mut pcb = board();
        pcb.footprints[2].locked = true;
        let r = pcb.footprints[2].rot_deg;
        apply_fps(&mut pcb, &[0, 1, 2], &FpSet::Rot(180.0));
        assert_eq!(pcb.footprints[2].rot_deg, r);
        assert_eq!(pcb.footprints[0].rot_deg, 180.0);
        assert_eq!(fp_shared(&pcb, &[0, 1, 2]).locked, None, "mixed lock");
    }

    #[test]
    fn arcs_show_star_width_and_take_one_width_in_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let sels = [PcbSel::Arc(0), PcbSel::Arc(1), PcbSel::Arc(2)];
        assert_eq!(group_of(&pcb, &sels), Some(Group::Arcs(vec![0, 1, 2])));
        assert_eq!(simple_shared(&pcb, &sels, width_of), None, "widths differ: \"*\"");
        assert_eq!(simple_shared(&pcb, &sels, layer_of), Some(Layer::Top));
        edit_with_undo(&mut pcb, &mut st, |p| apply_simple(p, &sels, SimpleSet::Width(Nm::from_mm(0.5))));
        assert!(pcb.arcs.iter().all(|a| a.width == Nm::from_mm(0.5)));
        super::super::edit::undo(&mut pcb, &mut st);
        assert_eq!(pcb.arcs[2].width, Nm::from_mm(0.4));
        assert_eq!(pcb.arcs[0].width, Nm::from_mm(0.2));
    }

    #[test]
    fn rooms_show_mixed_side_and_take_one_side() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let sels = [PcbSel::Room(0), PcbSel::Room(1)];
        let side = |p: &Pcb| simple_shared(p, &sels, |p, s| if let PcbSel::Room(i) = s { p.rooms.get(i).map(|r| r.bottom) } else { None });
        assert_eq!(side(&pcb), None);
        edit_with_undo(&mut pcb, &mut st, |p| apply_simple(p, &sels, SimpleSet::Bottom(true)));
        assert_eq!(side(&pcb), Some(true));
        super::super::edit::undo(&mut pcb, &mut st);
        assert_eq!(side(&pcb), None);
    }

    #[test]
    fn pours_show_mixed_priority_and_take_one_net() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let idx = [0, 1];
        assert_eq!(pour_shared(&pcb, &idx).priority, None);
        let net = pcb.nets[0].id;
        edit_with_undo(&mut pcb, &mut st, |p| apply_pours(p, &idx, PourSet::Net(net)));
        assert_eq!(pour_shared(&pcb, &idx).net, Some(net));
        super::super::edit::undo(&mut pcb, &mut st);
        assert_eq!(pour_shared(&pcb, &idx).net, Some(NetId::NONE));
    }

    #[test]
    fn pads_show_mixed_sizes_and_change_their_definitions() {
        let mut pcb = board();
        let def = pcb.def_of(&pcb.footprints[0]).unwrap().clone();
        assert!(def.pads.len() >= 2);
        let pads = [(0, 0), (0, 1)];
        let name = pcb.footprints[0].footprint.clone();
        pcb.fp_defs.get_mut(&name).unwrap().pads[1].size[0] = Nm::from_mm(3.0);
        assert_eq!(pad_shared(&pcb, &pads).w, None);
        assert!(apply_pads(&mut pcb, &pads, PadSet::W(Nm::from_mm(1.0))));
        assert_eq!(pad_shared(&pcb, &pads).w, Some(Nm::from_mm(1.0)));
    }

    #[test]
    fn a_mixed_selection_counts_its_kinds_and_narrows_to_one() {
        let sels = [PcbSel::Fp(0), PcbSel::Track(0), PcbSel::Fp(1), PcbSel::Via(0)];
        assert_eq!(kind_counts(&sels), vec![("Components", 2), ("Tracks", 1), ("Vias", 1)]);
        assert_eq!(group_of(&board(), &sels), None);
        let mut st = PcbState::new();
        narrow_to(&mut st, &sels, "Components");
        assert_eq!(st.multi, vec![PcbSel::Fp(0), PcbSel::Fp(1)]);
        assert_eq!(st.sel, PcbSel::Fp(0));
        narrow_to(&mut st, &sels, "Vias");
        assert!(st.multi.is_empty());
        assert_eq!(st.sel, PcbSel::Via(0));
    }

    /// A board with a via, a free track, a locked and a free fill, and a string on top.
    fn mixed_board() -> Pcb {
        let mut pcb = board();
        pcb.vias.push(Via {
            net: NetId::NONE,
            ..Via::default()
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 0.0), mm(4.0, 0.0)],
            net: NetId::NONE,
        });
        pcb.fills.push(Fill {
            layer: Layer::Top,
            net: NetId::NONE,
            min: mm(40.0, 40.0),
            max: mm(42.0, 42.0),
            rot_deg: 0.0,
            locked: true,
        });
        pcb.fills.push(Fill {
            layer: Layer::Top,
            net: NetId::NONE,
            min: mm(50.0, 40.0),
            max: mm(52.0, 42.0),
            rot_deg: 0.0,
            locked: false,
        });
        pcb
    }

    #[test]
    fn a_mixed_selection_offers_only_the_rows_all_its_kinds_share() {
        let pcb = mixed_board();
        let via_track_fill = [PcbSel::Via(0), PcbSel::Track(0), PcbSel::Fill(1)];
        assert!(
            via_track_fill.iter().any(|s| layer_of(&pcb, *s).is_none()),
            "a via has no single layer: no Layer row"
        );
        assert!(via_track_fill.iter().all(|s| copper_net_of(&pcb, *s).is_some()), "all copper: Net row");
        assert!(via_track_fill.iter().all(|s| lock_of(&pcb, *s).is_some()), "all lockable: Locked row");
        let text_line = [PcbSel::Text(0), PcbSel::Line(0)];
        assert!(text_line.iter().any(|s| copper_net_of(&pcb, *s).is_none()), "text and lines: no Net row");
        assert!(text_line.iter().any(|s| lock_of(&pcb, *s).is_none()), "a missing line has no lock");
        assert_eq!(lock_of(&pcb, PcbSel::Text(0)), Some(false), "a string has a lock of its own");
        assert_eq!(lock_of(&pcb, PcbSel::FpDesignator(0)), None, "a designator follows its component: no Lock row");
    }

    #[test]
    fn a_shared_net_skips_the_locked_fill_and_reports_it() {
        let mut pcb = mixed_board();
        let net = pcb.nets[0].id;
        let sels = [PcbSel::Via(0), PcbSel::Track(0), PcbSel::Fill(0), PcbSel::Fill(1)];
        let (changed, left) = set_net(&mut pcb, &sels, net);
        assert!(changed);
        assert_eq!(left, vec![PcbSel::Fill(0)], "the locked fill keeps its net");
        assert_eq!(pcb.vias[0].net, net);
        assert_eq!(pcb.tracks[0].net, net);
        assert_eq!(pcb.fills[1].net, net);
        assert_eq!(pcb.fills[0].net, NetId::NONE);
        assert_eq!(left_notice(&pcb, &left, "net").as_deref(), Some("Left as they were: 1 locked"));
    }

    #[test]
    fn a_shared_layer_is_taken_by_the_objects_that_can_hold_it_only() {
        let mut pcb = mixed_board();
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: mm(1.0, 1.0),
            text: "T".into(),
            height: Nm::from_mm(1.5),
            style: None,
        });
        // A copper track cannot go to the silkscreen, so the layer choices hold copper only for it.
        let sels = [PcbSel::Track(0), PcbSel::Text(0)];
        let opts: Vec<Layer> = super::super::obj_shapes::board_layers(&pcb)
            .into_iter()
            .filter(|l| sels.iter().all(|s| layer_takes(*s, *l)))
            .collect();
        assert!(opts.iter().all(|l| l.is_copper()));
        assert!(opts.contains(&Layer::Bottom));
        let (changed, left) = set_layer(&mut pcb, &sels, Layer::Bottom);
        assert!(changed);
        assert!(left.is_empty());
        assert_eq!(pcb.tracks[0].layer, Layer::Bottom);
        assert_eq!(pcb.texts[0].layer, Layer::Bottom);
        // A locked fill is left on its layer; a free fill takes a non-copper layer.
        let (_, left) = set_layer(&mut pcb, &[PcbSel::Fill(0), PcbSel::Fill(1)], Layer::TopOverlay);
        assert_eq!(left, vec![PcbSel::Fill(0)]);
        assert_eq!(pcb.fills[1].layer, Layer::TopOverlay);
        assert_eq!(pcb.fills[0].layer, Layer::Top);
        // A track refuses a silkscreen layer and is reported.
        let (changed, left) = set_layer(&mut pcb, &[PcbSel::Track(0)], Layer::TopOverlay);
        assert!(!changed);
        assert_eq!(
            left_notice(&pcb, &left, "layer").as_deref(),
            Some("Left as they were: 1 that cannot take the layer")
        );
    }

    #[test]
    fn a_shared_lock_sets_the_flag_of_every_lockable_object_even_when_locked() {
        let mut pcb = mixed_board();
        let sels = [PcbSel::Via(0), PcbSel::Track(0), PcbSel::Fill(0), PcbSel::Fill(1)];
        assert_eq!(common(sels.iter().filter_map(|s| lock_of(&pcb, *s))), None, "mixed lock shows the dash");
        assert!(set_lock(&mut pcb, &sels, true));
        assert!(sels.iter().all(|s| lock_of(&pcb, *s) == Some(true)));
        assert!(set_lock(&mut pcb, &sels, false));
        assert!(
            sels.iter().all(|s| lock_of(&pcb, *s) == Some(false)),
            "a locked object can be unlocked from Properties"
        );
    }

    #[test]
    fn a_location_typed_in_x_moves_every_object_to_it_and_keeps_y() {
        let pts = [[Nm::from_mm(10.0), Nm::from_mm(5.0)], [Nm::from_mm(20.0), Nm::from_mm(5.0)]];
        // The X values differ (shown "—"), the Y values are shared.
        assert_eq!(common(pts.iter().map(|p| p[0])), None);
        assert_eq!(common(pts.iter().map(|p| p[1])), Some(Nm::from_mm(5.0)));
        // X typed as 15 mm: each object moves by its own distance and keeps its Y.
        let moved: Vec<Pt> = pts
            .iter()
            .map(|p| {
                let d = axis_moves(*p, Some(Nm::from_mm(15.0)), None);
                [p[0] + d[0], p[1] + d[1]]
            })
            .collect();
        assert_eq!(moved, vec![[Nm::from_mm(15.0), Nm::from_mm(5.0)], [Nm::from_mm(15.0), Nm::from_mm(5.0)]]);
    }

    mod rows {
        use super::*;
        use crate::ui_kit::{prop_labels, test_drive, toggle_rects};

        /// Draws the Properties of `sels` the way `panels::properties_ui` picks the form: a same-kind group, else the
        /// summary.
        fn draw(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, sels: &[PcbSel]) {
            match group_of(pcb, sels) {
                Some(g) => {
                    form(ui, pcb, st, sels, &g, true);
                }
                None => {
                    summary_ui(ui, pcb, st, sels, true);
                }
            }
        }

        /// The mixed board with two tracks only (0.2 mm on top, 0.4 mm on the bottom) and an arc of 0.25 mm on top.
        fn routed() -> Pcb {
            let mut pcb = mixed_board();
            pcb.tracks = vec![
                Track {
                    locked: false,
                    layer: Layer::Top,
                    width: Nm::from_mm(0.2),
                    points: vec![mm(0.0, 0.0), mm(4.0, 0.0)],
                    net: NetId::NONE,
                },
                Track {
                    locked: false,
                    layer: Layer::Bottom,
                    width: Nm::from_mm(0.4),
                    points: vec![mm(0.0, 2.0), mm(4.0, 2.0)],
                    net: NetId::NONE,
                },
            ];
            pcb.arcs[0].width = Nm::from_mm(0.25);
            pcb
        }

        #[test]
        fn tracks_and_arcs_show_width_as_a_dash_and_take_one_width() {
            let ctx = test_drive::ctx();
            let mut pcb = routed();
            let mut st = PcbState::new();
            let sels = [PcbSel::Track(0), PcbSel::Track(1), PcbSel::Arc(0)];
            let mut f = |ui: &mut Ui| draw(ui, &mut pcb, &mut st, &sels);
            test_drive::run(&ctx, vec![], &mut f);
            assert!(
                prop_labels(&ctx).iter().any(|l| l == "Width"),
                "Width for tracks and an arc: {:?}",
                prop_labels(&ctx)
            );
            assert_eq!(test_drive::mixed_text(&ctx, "msum_w").as_deref(), Some(MIXED), "three widths: a dash");
            let cell = test_drive::row(&ctx, "Width").unwrap();
            test_drive::type_into(&ctx, egui::pos2(cell.left() + 20.0, cell.center().y), "0.5", &mut f);
            drop(f);
            assert!(pcb.tracks.iter().all(|t| t.width == Nm::from_mm(0.5)), "both tracks");
            assert_eq!(pcb.arcs[0].width, Nm::from_mm(0.5), "and the arc");
            assert_eq!(pcb.arcs[1].width, Nm::from_mm(0.3), "an arc left out of the selection keeps its width");
        }

        #[test]
        fn tracks_and_arcs_of_one_width_show_it() {
            let ctx = test_drive::ctx();
            let mut pcb = routed();
            pcb.tracks[1].width = Nm::from_mm(0.2);
            pcb.arcs[0].width = Nm::from_mm(0.2);
            let mut st = PcbState::new();
            let sels = [PcbSel::Track(0), PcbSel::Arc(0), PcbSel::Track(1)];
            test_drive::run(&ctx, vec![], &mut |ui: &mut Ui| draw(ui, &mut pcb, &mut st, &sels));
            assert_eq!(test_drive::mixed_text(&ctx, "msum_w").as_deref(), Some("0.2 mm"));
        }

        #[test]
        fn tracks_with_a_via_show_width_and_lock_and_the_via_keeps_its_size() {
            let ctx = test_drive::ctx();
            let mut pcb = routed();
            let via = pcb.vias[0].clone();
            let mut st = PcbState::new();
            let sels = [PcbSel::Track(0), PcbSel::Via(0), PcbSel::Track(1)];
            let mut f = |ui: &mut Ui| draw(ui, &mut pcb, &mut st, &sels);
            test_drive::run(&ctx, vec![], &mut f);
            let labels = prop_labels(&ctx);
            assert!(
                labels.iter().any(|l| l == "Width") && labels.iter().any(|l| l == "Lock") && labels.iter().any(|l| l == "Net"),
                "{labels:?}"
            );
            let cell = test_drive::row(&ctx, "Width").unwrap();
            test_drive::type_into(&ctx, egui::pos2(cell.left() + 20.0, cell.center().y), "0.3", &mut f);
            let lock = toggle_rects(&ctx, "lock")[0];
            test_drive::click(&ctx, lock.center(), &mut f);
            drop(f);
            assert!(pcb.tracks.iter().all(|t| t.width == Nm::from_mm(0.3)));
            assert_eq!((pcb.vias[0].dia, pcb.vias[0].hole), (via.dia, via.hole), "the via keeps its size");
            assert!(pcb.tracks.iter().all(|t| t.locked) && pcb.vias[0].locked, "the padlock locks tracks and via");
            assert!(
                !shows_width(&pcb, &[PcbSel::Track(0), PcbSel::Fp(0)]),
                "a component is not drawn with a pen: no Width"
            );
        }

        #[test]
        fn several_fills_show_the_lock_row_and_a_mixed_one_locks_them_all() {
            let ctx = test_drive::ctx();
            let mut pcb = mixed_board();
            let mut st = PcbState::new();
            let sels = [PcbSel::Fill(0), PcbSel::Fill(1)];
            let mut f = |ui: &mut Ui| draw(ui, &mut pcb, &mut st, &sels);
            test_drive::run(&ctx, vec![], &mut f);
            assert!(prop_labels(&ctx).iter().any(|l| l == "Lock"), "{:?}", prop_labels(&ctx));
            let lock = toggle_rects(&ctx, "lock")[0];
            test_drive::click(&ctx, lock.center(), &mut f);
            drop(f);
            assert!(pcb.fills.iter().all(|f| f.locked));
        }

        #[test]
        fn a_track_and_a_fill_share_the_lock_row() {
            let ctx = test_drive::ctx();
            let mut pcb = mixed_board();
            let mut st = PcbState::new();
            let sels = [PcbSel::Track(0), PcbSel::Fill(1)];
            test_drive::run(&ctx, vec![], &mut |ui: &mut Ui| draw(ui, &mut pcb, &mut st, &sels));
            let labels = prop_labels(&ctx);
            assert!(labels.iter().any(|l| l == "Lock") && labels.iter().any(|l| l == "Layer"), "{labels:?}");
            assert!(!labels.iter().any(|l| l == "Width"), "a fill has no width");
        }
    }
}
