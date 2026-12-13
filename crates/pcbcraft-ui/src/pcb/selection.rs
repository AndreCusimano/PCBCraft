//! Multi-selection in the board editor.
//!
//! `PcbState::sel` stays the primary object, as before. `PcbState::multi` lists every selected
//! object, the primary one included. `selected` is the one place that reads the selection: when
//! `sel` is not in `multi` (code that set `sel` directly), the selection is just `sel`.
//!
//! Rubber band: a drag on empty space with the Select tool. Dragged left to right it selects the
//! objects lying entirely inside the rectangle; dragged right to left it selects the objects that
//! touch it (the usual EDA convention). An object touches the rectangle when its bounding box
//! overlaps it. Shift adds the band to the selection; a plain click on an object selects only it,

//! Shift+click toggles it.
//!
//! Group move, rotate, delete, copy and paste act on the whole selection, one undo step each.

pub(crate) use crate::pcb_geom::lock::{is_locked, lock_flag, locked_count, locked_notice};

use super::draw2d::{draw_track, pad_outline_mm};
use super::edit::push_undo;
use super::geom::{fp_bbox, fx, text_rect};
use super::{PView, PcbSel, PcbState};
use crate::model::*;
use crate::sheet::{next_designator, p2};
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

/// Drag state of the Select tool on empty space and of a group move.
#[derive(Clone, Debug, Default)]
pub struct MultiDrag {
    /// Rubber band in progress: its start corner in board millimetres.
    pub band: Option<Pos2>,
    /// Group move in progress: the snapped press point and the offset applied so far (nm).
    pub group: Option<(Pos2, Pt)>,
}

// ---------------------------------------------------------------- kinds and validity

/// Kind order used to sort objects (footprints first, pours last).
fn rank(s: PcbSel) -> (u8, usize) {
    match s {
        PcbSel::None => (0, 0),
        PcbSel::Fp(i) | PcbSel::FpDesignator(i) | PcbSel::Pad(i, _) => (1, i),
        PcbSel::Track(i) | PcbSel::TrackSeg(i, _) => (2, i),
        PcbSel::Via(i) => (3, i),
        PcbSel::Text(i) => (4, i),
        PcbSel::Arc(i) => (5, i),
        PcbSel::Fill(i) => (6, i),
        PcbSel::Region(i) => (7, i),
        PcbSel::Line(i) => (8, i),
        PcbSel::KeepOut(i) => (9, i),
        PcbSel::Dimension(i) => (10, i),
        PcbSel::Room(i) => (11, i),
        PcbSel::Pour(i) => (12, i),
        PcbSel::Hole(i) => (13, i),
        PcbSel::PourCutout(i) => (14, i),
        PcbSel::Note(i) => (15, i),
        PcbSel::Graphic(i) => (16, i),
        // Areas go last when deleting (they remove their vias by id, so no via index left to delete shifts).
        PcbSel::StitchArea(i) => (0, i),
    }
}

/// Kind name of an object, as the MCP tools report it.
pub fn kind_name(s: PcbSel) -> &'static str {
    match s {
        PcbSel::None => "none",
        PcbSel::Fp(_) => "footprint",
        PcbSel::Pad(..) => "pad",
        PcbSel::FpDesignator(_) => "designator",
        PcbSel::Track(_) | PcbSel::TrackSeg(..) => "track",
        PcbSel::Via(_) => "via",
        PcbSel::Text(_) => "text",
        PcbSel::Arc(_) => "arc",
        PcbSel::Fill(_) => "fill",
        PcbSel::Region(_) => "region",
        PcbSel::Line(_) => "line",
        PcbSel::KeepOut(_) => "keepout",
        PcbSel::Dimension(_) => "dimension",
        PcbSel::Room(_) => "room",
        PcbSel::Pour(_) => "pour",
        PcbSel::Hole(_) => "hole",
        PcbSel::PourCutout(_) => "pour_cutout",
        PcbSel::Note(_) => "note",
        PcbSel::Graphic(_) => "graphic",
        PcbSel::StitchArea(_) => "stitch_area",
    }
}

/// True when `s` names an object that exists on `pcb`.
pub fn exists(pcb: &Pcb, s: PcbSel) -> bool {
    match s {
        PcbSel::None => false,
        PcbSel::Fp(i) | PcbSel::FpDesignator(i) => i < pcb.footprints.len(),
        PcbSel::Pad(i, k) => pcb.footprints.get(i).and_then(|f| pcb.def_of(f)).is_some_and(|d| k < d.pads.len()),
        PcbSel::Track(i) => i < pcb.tracks.len(),
        PcbSel::TrackSeg(t, k) => pcb.tracks.get(t).is_some_and(|tr| k + 1 < tr.points.len()),
        PcbSel::Via(i) => i < pcb.vias.len(),
        PcbSel::Text(i) => i < pcb.texts.len(),
        PcbSel::Arc(i) => i < pcb.arcs.len(),
        PcbSel::Fill(i) => i < pcb.fills.len(),
        PcbSel::Region(i) => i < pcb.regions.len(),
        PcbSel::Line(i) => i < pcb.lines.len(),
        PcbSel::KeepOut(i) => i < pcb.keepouts.len(),
        PcbSel::Dimension(i) => i < pcb.dimensions.len(),
        PcbSel::Room(i) => i < pcb.rooms.len(),
        PcbSel::Pour(i) => i < pcb.pours.len(),
        PcbSel::Hole(i) => i < pcb.holes.len(),
        PcbSel::PourCutout(i) => i < pcb.pour_cutouts.len(),
        PcbSel::Note(i) => i < pcb.notes.len(),
        PcbSel::Graphic(i) => i < pcb.graphics.len(),
        PcbSel::StitchArea(i) => i < pcb.stitch_areas.len(),
    }
}

/// The points (track, point index) of the track segments among `sels`, each point once. A track
/// selected whole takes all its points, so its segments add nothing here.
fn seg_points(pcb: &Pcb, sels: &[PcbSel]) -> Vec<(usize, usize)> {
    let whole: Vec<usize> = sels.iter().filter_map(|s| if let PcbSel::Track(t) = s { Some(*t) } else { None }).collect();
    let mut out: Vec<(usize, usize)> = vec![];
    for s in sels {
        if let PcbSel::TrackSeg(t, k) = *s {
            if exists(pcb, *s) && !whole.contains(&t) {
                out.push((t, k));
                out.push((t, k + 1));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Every object the band and Ctrl+A take: `all_objects`, with the designator of each footprint that shows one
/// (a designator is an object of its own, under the Texts chip; it follows its footprint when that moves).
pub fn selectable_objects(pcb: &Pcb) -> Vec<PcbSel> {
    let mut v = all_objects(pcb);
    v.extend(
        (0..pcb.footprints.len())
            .filter(|&i| super::text_style::designator_rect(pcb, i).is_some())
            .map(PcbSel::FpDesignator),
    );
    // The vias of a stitching area are taken as the area (it is listed itself).
    v.retain(|s| !matches!(s, PcbSel::Via(i) if pcb.vias[*i].stitch_area.is_some_and(|id| pcb.stitch_area_index(id).is_some())));
    v
}

/// Every object of the board, in kind order.
pub fn all_objects(pcb: &Pcb) -> Vec<PcbSel> {
    let mut v = vec![];
    v.extend((0..pcb.footprints.len()).map(PcbSel::Fp));
    v.extend((0..pcb.tracks.len()).map(PcbSel::Track));
    v.extend((0..pcb.vias.len()).map(PcbSel::Via));
    v.extend((0..pcb.texts.len()).map(PcbSel::Text));
    v.extend((0..pcb.arcs.len()).map(PcbSel::Arc));
    v.extend((0..pcb.fills.len()).map(PcbSel::Fill));
    v.extend((0..pcb.regions.len()).map(PcbSel::Region));
    v.extend((0..pcb.lines.len()).map(PcbSel::Line));
    v.extend((0..pcb.keepouts.len()).map(PcbSel::KeepOut));
    v.extend((0..pcb.dimensions.len()).map(PcbSel::Dimension));
    v.extend((0..pcb.rooms.len()).map(PcbSel::Room));
    v.extend((0..pcb.pours.len()).map(PcbSel::Pour));
    v.extend((0..pcb.holes.len()).map(PcbSel::Hole));
    v.extend((0..pcb.pour_cutouts.len()).map(PcbSel::PourCutout));
    v.extend((0..pcb.notes.len()).map(PcbSel::Note));
    v.extend((0..pcb.graphics.len()).map(PcbSel::Graphic));
    v.extend((0..pcb.stitch_areas.len()).map(PcbSel::StitchArea));
    v
}

// ---------------------------------------------------------------- geometry

/// Bounding box of one object in board millimetres; `None` when it does not exist.
pub fn object_bbox(pcb: &Pcb, s: PcbSel) -> Option<Rect> {
    if !exists(pcb, s) {
        return None;
    }
    match s {
        PcbSel::Fp(i) => Some(fp_bbox(pcb, &pcb.footprints[i])),
        PcbSel::Pad(i, k) => {
            let f = &pcb.footprints[i];
            let pts: Vec<Pos2> = pad_outline_mm(&pcb.def_of(f)?.pads[k]).into_iter().map(|q| fx(f, q)).collect();
            Some(Rect::from_points(&pts))
        }
        PcbSel::Track(i) => {
            let pts: Vec<Pos2> = pcb.tracks[i].points.iter().map(|q| p2(pt_mm(*q))).collect();
            (!pts.is_empty()).then(|| Rect::from_points(&pts))
        }
        PcbSel::TrackSeg(t, k) => {
            let pts = &pcb.tracks[t].points;
            Some(Rect::from_two_pos(p2(pt_mm(pts[k])), p2(pt_mm(pts[k + 1]))))
        }
        PcbSel::Via(i) => {
            let v = &pcb.vias[i];
            let d = v.dia.mm();
            Some(Rect::from_center_size(p2(pt_mm(v.pos)), vec2(d, d)))
        }
        PcbSel::Text(i) => Some(text_rect(&pcb.texts[i])),
        PcbSel::FpDesignator(i) => super::text_style::designator_rect(pcb, i),
        PcbSel::Pour(_) => super::obj_pour::bbox(pcb, s),
        PcbSel::PourCutout(_) => super::obj_pour::cutout_bbox(pcb, s),
        PcbSel::Hole(i) => super::obj_hole::bbox(pcb, i),
        PcbSel::Arc(_) | PcbSel::Fill(_) | PcbSel::Region(_) => super::obj_copper::bbox(pcb, s),
        PcbSel::StitchArea(i) => super::stitch_area::bbox(pcb, i),
        _ => super::obj_graphics::bbox(pcb, s),
    }
}

/// Bounding box of several objects in board millimetres (`None` when none of them exists).
pub fn selection_bbox(pcb: &Pcb, sels: &[PcbSel]) -> Option<Rect> {
    sels.iter().filter_map(|s| object_bbox(pcb, *s)).reduce(|a, b| a.union(b))
}

/// The four edges of a rectangle, as segments.
fn rect_edges(r: Rect) -> [(Pos2, Pos2); 4] {
    let (lt, rt, rb, lb) = (r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom());
    [(lt, rt), (rt, rb), (rb, lb), (lb, lt)]
}

/// True when segments `a`-`b` and `c`-`d` cross or touch.
fn segments_cross(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    let side = |p: Pos2, q: Pos2, s: Pos2| (q.x - p.x) * (s.y - p.y) - (q.y - p.y) * (s.x - p.x);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    (d1 * d2 <= 0.0) && (d3 * d4 <= 0.0)
}

/// Objects inside (or, with `touching`, touching) the rectangle spanned by two board-millimetre
/// corners. Inside: the bounding box lies entirely in the rectangle. Touching: the bounding box
/// overlaps it. Objects come in kind order.
pub fn objects_in_rect(pcb: &Pcb, min: Pos2, max: Pos2, touching: bool) -> Vec<PcbSel> {
    let r = Rect::from_two_pos(min, max);
    selectable_objects(pcb)
        .into_iter()
        .filter(|s| {
            let Some(b) = object_bbox(pcb, *s) else { return false };
            if touching {
                if let PcbSel::Track(i) = *s {
                    // A diagonal track's box can lie over the band while the track itself does not: test its segments.
                    return pcb.tracks[i].points.windows(2).any(|w| {
                        let (a, b) = (p2(pt_mm(w[0])), p2(pt_mm(w[1])));
                        r.contains(a) || r.contains(b) || rect_edges(r).iter().any(|&(p, q)| segments_cross(a, b, p, q))
                    });
                }
                b.min.x <= r.max.x && b.max.x >= r.min.x && b.min.y <= r.max.y && b.max.y >= r.min.y
            } else {
                b.min.x >= r.min.x && b.max.x <= r.max.x && b.min.y >= r.min.y && b.max.y <= r.max.y
            }
        })
        .collect()
}

// ---------------------------------------------------------------- the selection state

/// Every selected object: `multi` when it holds the primary object, else just the primary.
pub fn selected(st: &PcbState) -> Vec<PcbSel> {
    if st.sel == PcbSel::None {
        return vec![];
    }
    if st.multi.contains(&st.sel) {
        st.multi.clone()
    } else {
        vec![st.sel]
    }
}

/// Keeps `multi` in step with `sel` and the board: drops objects that no longer exist, and the
/// whole list when the primary object is not in it any more. Called every frame.
pub fn sync(pcb: &Pcb, st: &mut PcbState) {
    st.multi.retain(|s| exists(pcb, *s));
    if !st.multi.contains(&st.sel) {
        st.multi.clear();
    }
}

/// Deselects everything.
pub fn clear(st: &mut PcbState) {
    st.sel = PcbSel::None;
    st.multi.clear();
}

fn set_list(st: &mut PcbState, list: Vec<PcbSel>) {
    st.sel = list.last().copied().unwrap_or(PcbSel::None);
    st.multi = list;
    st.tab_stage = 0;
}

/// The selection a Tab press grew to `stage` (see `select_connected`): as `set_list`, but the
/// stage is kept so the next Tab grows further.
pub fn set_tab_list(st: &mut PcbState, list: Vec<PcbSel>, stage: u8) {
    set_list(st, list);
    st.tab_stage = stage;
}

/// A click: `hit` is the object under the pointer (`PcbSel::None` on empty board). A plain click
/// selects only it; Shift+click adds it, or removes it when it is already selected.
pub fn click(st: &mut PcbState, hit: PcbSel, shift: bool) {
    if !shift {
        set_list(st, if hit == PcbSel::None { vec![] } else { vec![hit] });
        return;
    }
    if hit == PcbSel::None {
        return;
    }
    let mut list = selected(st);
    match list.iter().position(|s| *s == hit) {
        Some(p) => {
            list.remove(p);
        }
        None => list.push(hit),
    }
    set_list(st, list);
}

/// The object a pick at `w` gives among `hits` (pick order, `route::hits_at`): the click cycle of
/// `util::pick` over the board's candidates. A click that advances the cycle sets the status line to
/// "k of n: kind" when there is a choice. `tol` is the reach of a click, in board mm.
pub fn pick_in_cycle(st: &mut PcbState, w: Pos2, tol: f32, hits: &[PcbSel], advance: bool) -> PcbSel {
    let Some((picked, k)) = crate::util::pick::pick(&mut st.pick_cycle, w, tol, hits, advance) else {
        return PcbSel::None;
    };
    if advance {
        if let Some(n) = crate::util::pick::status(k, hits.len(), kind_name(picked)) {
            st.notice = Some(n);
        }
    }
    picked
}

/// The component a pad belongs to; every other object is itself. A pad is selected on its own (its
/// outline is highlighted, Properties shows the Pad form), but it stays part of its footprint: a move or
/// a turn of a selected pad moves or turns the whole component, and a double click or Tab on it
/// selects the component.
pub fn component_of(h: PcbSel) -> PcbSel {
    match h {
        PcbSel::Pad(i, _) => PcbSel::Fp(i),
        s => s,
    }
}

/// `sels` with every pad replaced by its component, each component once, in order.
pub fn pads_as_components(sels: &[PcbSel]) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = Vec::with_capacity(sels.len());
    for s in sels.iter().map(|s| component_of(*s)) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The status line for a Delete that met selected pads: a pad belongs to its footprint definition, so
/// it is not deleted from the board (the component is, once it is selected).
pub const PAD_DELETE_NOTICE: &str = "A pad belongs to its component: Tab selects the component, Delete then removes it";

/// Result of a rubber band: replaces the selection, or adds to it with Shift.
pub fn select_band(st: &mut PcbState, found: Vec<PcbSel>, add: bool) {
    if !add {
        set_list(st, found);
        return;
    }
    let mut list = selected(st);
    for s in found {
        if !list.contains(&s) {
            list.push(s);
        }
    }
    set_list(st, list);
}

/// Edit > Select All (Ctrl+A on the board).
pub fn select_all(pcb: &Pcb, st: &mut PcbState) {
    set_list(
        st,
        super::props_board::keep_on(&super::obj_kind::pick_mask(&st.sel_filter, &st.obj_vis), selectable_objects(pcb)),
    );
}

/// Selects exactly `list` (used by the MCP tools).
pub fn select_list(st: &mut PcbState, list: Vec<PcbSel>) {
    set_list(st, list);
}

/// True when `s` is selected.
pub fn is_selected(st: &PcbState, s: PcbSel) -> bool {
    selected(st).contains(&s)
}

// ---------------------------------------------------------------- moving, turning, deleting

fn shift(p: &mut Pt, d: Pt) {
    p[0] += d[0];
    p[1] += d[1];
}

/// Moves one object by `d` (board nanometres); a room's components are handled by `translate_all`.
fn shift_obj(pcb: &mut Pcb, s: PcbSel, d: Pt) {
    match s {
        PcbSel::Fp(i) | PcbSel::Pad(i, _) => shift(&mut pcb.footprints[i].pos, d),
        PcbSel::Track(i) => {
            for q in pcb.tracks[i].points.iter_mut() {
                shift(q, d);
            }
        }
        PcbSel::TrackSeg(t, k) => {
            shift(&mut pcb.tracks[t].points[k], d);
            shift(&mut pcb.tracks[t].points[k + 1], d);
        }
        PcbSel::Via(i) => shift(&mut pcb.vias[i].pos, d),
        PcbSel::Text(i) => shift(&mut pcb.texts[i].pos, d),
        PcbSel::FpDesignator(i) => super::text_style::shift_designator(pcb, i, d),
        PcbSel::Arc(i) => shift(&mut pcb.arcs[i].center, d),
        PcbSel::Fill(i) => {
            shift(&mut pcb.fills[i].min, d);
            shift(&mut pcb.fills[i].max, d);
        }
        PcbSel::Region(i) => {
            let r = &mut pcb.regions[i];
            for q in r.outline.iter_mut().chain(r.cutouts.iter_mut().flatten()) {
                shift(q, d);
            }
        }
        PcbSel::Line(i) => {
            shift(&mut pcb.lines[i].a, d);
            shift(&mut pcb.lines[i].b, d);
        }
        PcbSel::KeepOut(i) => {
            for q in pcb.keepouts[i].outline.iter_mut() {
                shift(q, d);
            }
        }
        PcbSel::Dimension(i) => {
            shift(&mut pcb.dimensions[i].a, d);
            shift(&mut pcb.dimensions[i].b, d);
        }
        PcbSel::Room(i) => {
            for q in pcb.rooms[i].outline.iter_mut() {
                shift(q, d);
            }
        }
        PcbSel::Pour(i) => {
            for q in pcb.pours[i].outline.iter_mut() {
                shift(q, d);
            }
        }
        PcbSel::Hole(i) => shift(&mut pcb.holes[i].pos, d),
        PcbSel::PourCutout(i) => {
            for q in pcb.pour_cutouts[i].points.iter_mut() {
                shift(q, d);
            }
        }
        PcbSel::Note(_) | PcbSel::Graphic(_) => super::obj_shapes::shift(pcb, s, d),
        PcbSel::StitchArea(i) => super::stitch_area::shift(pcb, i, d),
        PcbSel::None => {}
    }
}

/// The lock flag of the object `s` itself, for every board kind (a footprint, a track or one of its segments, a via,
/// a hole, a fill, an arc, a region, a line, a keep-out, a dimension, a room, a string, a pour, a pour cutout, a
/// note, a graphic shape). None for a pad or a designator (they follow their component, see `is_locked`) and for a
/// missing object.
pub fn lock_flag_mut(pcb: &mut Pcb, s: PcbSel) -> Option<&mut bool> {
    match s {
        PcbSel::Fp(i) => pcb.footprints.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Track(i) | PcbSel::TrackSeg(i, _) => pcb.tracks.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Via(i) => pcb.vias.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Hole(i) => pcb.holes.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Fill(i) => pcb.fills.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Arc(i) => pcb.arcs.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Region(i) => pcb.regions.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Line(i) => pcb.lines.get_mut(i).map(|x| &mut x.locked),
        PcbSel::KeepOut(i) => pcb.keepouts.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Dimension(i) => pcb.dimensions.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Room(i) => pcb.rooms.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Text(i) => pcb.texts.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Pour(i) => pcb.pours.get_mut(i).map(|x| &mut x.locked),
        PcbSel::PourCutout(i) => pcb.pour_cutouts.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Note(i) => pcb.notes.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Graphic(i) => pcb.graphics.get_mut(i).map(|x| &mut x.locked),
        PcbSel::StitchArea(i) => pcb.stitch_areas.get_mut(i).map(|x| &mut x.locked),
        PcbSel::Pad(..) | PcbSel::FpDesignator(_) | PcbSel::None => None,
    }
}

/// The status line for objects a canvas edit left alone because they are locked: "2 objects are locked and did
/// not change"; None when none is locked.
pub fn locked_skipped_notice(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 locked object did not change".to_string()),
        n => Some(format!("{n} locked objects did not change")),
    }
}

/// The labels of the locked objects among `sels` for the status line: a designator for a component, the kind
/// ("Track", "Via", "Arc", ...) otherwise.
pub fn locked_labels(pcb: &Pcb, sels: &[PcbSel]) -> Vec<String> {
    sels.iter()
        .filter(|s| is_locked(pcb, **s))
        .map(|s| match *s {
            PcbSel::Fp(i) | PcbSel::FpDesignator(i) | PcbSel::Pad(i, _) => pcb.footprints[i].designator.clone(),
            PcbSel::Track(_) | PcbSel::TrackSeg(..) => "Track".to_string(),
            PcbSel::Via(_) => "Via".to_string(),
            PcbSel::Hole(_) => "Hole".to_string(),
            PcbSel::Fill(_) => "Fill".to_string(),
            PcbSel::Arc(_) => "Arc".to_string(),
            PcbSel::Region(_) => "Region".to_string(),
            PcbSel::Line(_) => "Line".to_string(),
            PcbSel::KeepOut(_) => "Keep-Out".to_string(),
            PcbSel::Dimension(_) => "Dimension".to_string(),
            PcbSel::Room(i) => format!("Room {}", pcb.rooms[i].name),
            PcbSel::Text(_) => "String".to_string(),
            PcbSel::Pour(_) => "Polygon".to_string(),
            PcbSel::PourCutout(_) => "Cutout".to_string(),
            PcbSel::Note(_) => "Note".to_string(),
            PcbSel::Graphic(_) => "Shape".to_string(),
            PcbSel::StitchArea(_) => "Stitching Area".to_string(),
            PcbSel::None => String::new(),
        })
        .collect()
}

/// The designators of the locked components among `sels` (a component or its designator). A locked
/// component is not moved, turned or flipped by the editor; it can still be selected and edited.
pub fn locked_designators(pcb: &Pcb, sels: &[PcbSel]) -> Vec<String> {
    sels.iter()
        .filter_map(|s| match *s {
            PcbSel::Fp(i) | PcbSel::FpDesignator(i) => pcb.footprints.get(i).filter(|f| f.locked).map(|f| f.designator.clone()),
            _ => None,
        })
        .collect()
}

/// Moves every object of `sels` by `d`. A room takes its components along, each footprint moving
/// once even when it is selected too. Missing objects are skipped. Pours are filled again.
/// The caller records the undo step. Returns false when nothing moved.
pub fn translate_all(pcb: &mut Pcb, sels: &[PcbSel], d: Pt) -> bool {
    if d == [Nm::ZERO; 2] {
        return false;
    }
    // Locked objects stay where they are (see `is_locked`).
    let mut valid: Vec<PcbSel> = sels.iter().copied().filter(|s| exists(pcb, *s) && !is_locked(pcb, *s)).collect();
    super::stitch_area::drop_members(pcb, &mut valid);
    let segs = seg_points(pcb, &valid);
    let mut moved_fp = vec![false; pcb.footprints.len()];
    let mut pours = false;
    let mut designators = vec![];
    for s in valid {
        match s {
            // A locked component stays where it is (see `locked_designators`).
            // A pad moves its whole component (pads stay where their footprint puts them).
            PcbSel::Fp(i) | PcbSel::Pad(i, _) => moved_fp[i] = !pcb.footprints[i].locked,
            PcbSel::FpDesignator(i) => designators.push(i),
            PcbSel::TrackSeg(..) => {}
            PcbSel::Room(i) => {
                let members = pcb.rooms[i].components.clone();
                for (k, f) in pcb.footprints.iter().enumerate() {
                    if f.uid != 0 && members.contains(&f.uid) && !f.locked {
                        moved_fp[k] = true;
                    }
                }
                shift_obj(pcb, s, d);
            }
            PcbSel::Pour(_) | PcbSel::PourCutout(_) => {
                pours = true;
                shift_obj(pcb, s, d);
            }
            _ => shift_obj(pcb, s, d),
        }
    }
    // Segments move by their points, each point once (two segments of one track share a point).
    for (t, k) in segs {
        shift(&mut pcb.tracks[t].points[k], d);
    }
    for (f, m) in pcb.footprints.iter_mut().zip(moved_fp.iter().copied()) {
        if m {
            shift(&mut f.pos, d);
        }
    }
    // A designator moves with its part (it is an offset from it), so it moves alone only when its part stays.
    for i in designators {
        if !moved_fp.get(i).copied().unwrap_or(false) && !pcb.footprints.get(i).is_some_and(|f| f.locked) {
            super::text_style::shift_designator(pcb, i, d);
        }
    }
    if pours {
        crate::board::pour::fill_all(pcb);
    }
    true
}

/// Turns a point a quarter turn about `c`: `deg` is +90 or -90 (the sense of `super::space_turn_deg`), with
/// +90 clockwise on the screen (y down).
fn turn_pt(p: Pt, c: Pt, deg: f32) -> Pt {
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    if deg < 0.0 {
        [c[0] + dy, c[1] - dx]
    } else {
        [c[0] - dy, c[1] + dx]
    }
}

fn mid(a: Pt, b: Pt) -> Pt {
    [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
}

/// Turns every object of `sels` a quarter turn about `c` by `deg` (+90 or -90, see `turn_pt`). Positions
/// turn about `c`, so the distances between the objects stay the same; footprints, arcs, fills and pours
/// turn too. Rooms take their components along. The caller records the undo step.
pub fn rotate_all(pcb: &mut Pcb, sels: &[PcbSel], c: Pt, deg: f32) -> bool {
    // Locked objects stay where they are (see `is_locked`).
    let mut valid: Vec<PcbSel> = sels.iter().copied().filter(|s| exists(pcb, *s) && !is_locked(pcb, *s)).collect();
    super::stitch_area::drop_members(pcb, &mut valid);
    if valid.is_empty() {
        return false;
    }
    let segs = seg_points(pcb, &valid);
    let mut areas = vec![];
    let mut turned_fp = vec![false; pcb.footprints.len()];
    let mut pours = false;
    let mut designators = vec![];
    for s in valid {
        match s {
            // A locked component stays where it is (see `locked_designators`).
            // A pad turns its whole component.
            PcbSel::Fp(i) | PcbSel::Pad(i, _) => turned_fp[i] = !pcb.footprints[i].locked,
            PcbSel::FpDesignator(i) => designators.push(i),
            PcbSel::TrackSeg(..) => {}
            PcbSel::Room(i) => {
                let members = pcb.rooms[i].components.clone();
                for (k, f) in pcb.footprints.iter().enumerate() {
                    if f.uid != 0 && members.contains(&f.uid) && !f.locked {
                        turned_fp[k] = true;
                    }
                }
                for q in pcb.rooms[i].outline.iter_mut() {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Track(i) => {
                for q in pcb.tracks[i].points.iter_mut() {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Via(i) => pcb.vias[i].pos = turn_pt(pcb.vias[i].pos, c, deg),
            PcbSel::Text(i) => {
                let t = &mut pcb.texts[i];
                t.pos = turn_pt(t.pos, c, deg);
                t.rot_deg = (t.rot_deg + deg).rem_euclid(360.0);
            }
            PcbSel::Arc(i) => {
                let a = &mut pcb.arcs[i];
                a.center = turn_pt(a.center, c, deg);
                a.start_deg = (a.start_deg + deg).rem_euclid(360.0);
                a.end_deg = (a.end_deg + deg).rem_euclid(360.0);
            }
            PcbSel::Fill(i) => {
                // The box keeps its size; its centre turns and the box turns with it.
                let f = &mut pcb.fills[i];
                let cen = mid(f.min, f.max);
                let n = turn_pt(cen, c, deg);
                let d = [n[0] - cen[0], n[1] - cen[1]];
                shift(&mut f.min, d);
                shift(&mut f.max, d);
                f.rot_deg = (f.rot_deg + deg).rem_euclid(360.0);
            }
            PcbSel::Region(i) => {
                let r = &mut pcb.regions[i];
                for q in r.outline.iter_mut().chain(r.cutouts.iter_mut().flatten()) {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Line(i) => {
                let l = &mut pcb.lines[i];
                l.a = turn_pt(l.a, c, deg);
                l.b = turn_pt(l.b, c, deg);
            }
            PcbSel::KeepOut(i) => {
                for q in pcb.keepouts[i].outline.iter_mut() {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Dimension(i) => {
                let d = &mut pcb.dimensions[i];
                d.a = turn_pt(d.a, c, deg);
                d.b = turn_pt(d.b, c, deg);
            }
            PcbSel::Pour(i) => {
                pours = true;
                for q in pcb.pours[i].outline.iter_mut() {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Hole(i) => {
                // A slot turns with its hole: its own angle takes the turn too.
                let h = &mut pcb.holes[i];
                h.pos = turn_pt(h.pos, c, deg);
                if let crate::model::HoleShape::Slot { rot_deg, .. } = &mut h.shape {
                    *rot_deg = (*rot_deg + deg).rem_euclid(360.0);
                }
            }
            PcbSel::PourCutout(i) => {
                pours = true;
                for q in pcb.pour_cutouts[i].points.iter_mut() {
                    *q = turn_pt(*q, c, deg);
                }
            }
            PcbSel::Note(_) | PcbSel::Graphic(_) => super::obj_shapes::turn(pcb, s, c, deg),
            // Turned after the rest: making its vias again moves the indices of the vias.
            PcbSel::StitchArea(i) => areas.push(i),
            PcbSel::None => {}
        }
    }
    for (t, k) in segs {
        let q = &mut pcb.tracks[t].points[k];
        *q = turn_pt(*q, c, deg);
    }
    for i in areas {
        super::stitch_area::reshape(pcb, i, |q| turn_pt(q, c, deg));
    }
    for (f, t) in pcb.footprints.iter_mut().zip(turned_fp.iter().copied()) {
        if t {
            f.pos = turn_pt(f.pos, c, deg);
            f.rot_deg = (f.rot_deg + deg).rem_euclid(360.0);
        }
    }
    // A designator turns about `c` with its own point; one whose part turns turns with the part.
    for i in designators {
        if !turned_fp.get(i).copied().unwrap_or(false) && !pcb.footprints.get(i).is_some_and(|f| f.locked) {
            if let Some(a) = super::text_style::designator_anchor(pcb, i) {
                let n = turn_pt(pt_from_mm_f32([a.x, a.y]), c, deg);
                super::text_style::drag_designator(pcb, i, n);
            }
        }
    }
    if pours {
        crate::board::pour::fill_all(pcb);
    }
    true
}

/// A board point mirrored across the line through `c`: x = c.x for `X`, y = c.y for `Y`.
fn mirror_nm(p: Pt, c: Pt, axis: MirrorAxis) -> Pt {
    match axis {
        MirrorAxis::X => [Nm(2 * c[0].0 - p[0].0), p[1]],
        MirrorAxis::Y => [p[0], Nm(2 * c[1].0 - p[1].0)],
    }
}

/// An angle (degrees) mirrored about the axis: `X` reflects it about the vertical, `Y` about the horizontal.
fn mirror_deg(a: f32, axis: MirrorAxis) -> f32 {
    match axis {
        MirrorAxis::X => (180.0 - a).rem_euclid(360.0),
        MirrorAxis::Y => (-a).rem_euclid(360.0),
    }
}

/// Mirrors a graphic shape about `c` (the arc sweep keeps its length; a box is re-normalised).
fn mirror_shape(k: &mut BoardShapeKind, c: Pt, axis: MirrorAxis) {
    let m = |p: &mut Pt| *p = mirror_nm(*p, c, axis);
    match k {
        BoardShapeKind::Circle { c: centre, .. } | BoardShapeKind::Ellipse { c: centre, .. } => m(centre),
        BoardShapeKind::EllArc {
            c: centre, start_deg, end_deg, ..
        } => {
            m(centre);
            let (a, b) = (*start_deg, *end_deg);
            *start_deg = mirror_deg(b, axis);
            *end_deg = mirror_deg(a, axis);
        }
        BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => {
            let (a, b) = (mirror_nm(*min, c, axis), mirror_nm(*max, c, axis));
            *min = [Nm(a[0].0.min(b[0].0)), Nm(a[1].0.min(b[1].0))];
            *max = [Nm(a[0].0.max(b[0].0)), Nm(a[1].0.max(b[1].0))];
        }
        BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => points.iter_mut().for_each(m),
    }
}

/// Mirrors every object of `sels` about `c` across the axis (X: left-right, Y: top-bottom). Positions reflect about
/// `c`; arcs swap their ends; rotations take the opposite sense, while texts keep theirs so they stay readable.
/// A footprint moves to its mirrored place and its rotation becomes the mirrored angle (`mirror_deg`), so it faces
/// the mirrored way; the footprint itself is not flipped (no side change, its pads are not reflected). A room's
/// components move with it. A designator of a moved part, or one selected alone, takes the mirror image of its anchor.
/// Locked parts stay put. Broken connections are left for DRC. The caller records the undo step.
pub fn mirror_all(pcb: &mut Pcb, sels: &[PcbSel], c: Pt, axis: MirrorAxis) -> bool {
    let mut valid: Vec<PcbSel> = sels.iter().copied().filter(|s| exists(pcb, *s) && !is_locked(pcb, *s)).collect();
    super::stitch_area::drop_members(pcb, &mut valid);
    if valid.is_empty() {
        return false;
    }
    let segs = seg_points(pcb, &valid);
    let mut areas = vec![];
    let mut mirrored_fp = vec![false; pcb.footprints.len()];
    let mut designators = vec![];
    let mut pours = false;
    for s in valid.iter().copied() {
        match s {
            PcbSel::Fp(i) => mirrored_fp[i] = !pcb.footprints[i].locked,
            PcbSel::FpDesignator(i) => designators.push(i),
            PcbSel::Room(i) => {
                let members = pcb.rooms[i].components.clone();
                for (k, f) in pcb.footprints.iter().enumerate() {
                    if f.uid != 0 && members.contains(&f.uid) && !f.locked {
                        mirrored_fp[k] = true;
                    }
                }
            }
            _ => {}
        }
    }
    // The designator anchors are read before the parts move: each takes the mirror image of its own point.
    let anchors: Vec<(usize, Pt)> = designators
        .iter()
        .copied()
        .chain((0..pcb.footprints.len()).filter(|&k| mirrored_fp[k]))
        .filter_map(|k| super::text_style::designator_anchor(pcb, k).map(|a| (k, [Nm::from_mm_f32(a.x), Nm::from_mm_f32(a.y)])))
        .collect();
    for s in valid {
        match s {
            PcbSel::Room(i) => {
                for q in pcb.rooms[i].outline.iter_mut() {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Track(i) => {
                for q in pcb.tracks[i].points.iter_mut() {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Via(i) => pcb.vias[i].pos = mirror_nm(pcb.vias[i].pos, c, axis),
            PcbSel::Text(i) => pcb.texts[i].pos = mirror_nm(pcb.texts[i].pos, c, axis),
            PcbSel::Arc(i) => {
                let a = &mut pcb.arcs[i];
                a.center = mirror_nm(a.center, c, axis);
                let (s0, e0) = (a.start_deg, a.end_deg);
                a.start_deg = mirror_deg(e0, axis);
                a.end_deg = mirror_deg(s0, axis);
            }
            PcbSel::Fill(i) => {
                // The box keeps its size; its centre reflects and the box takes the opposite turn.
                let f = &mut pcb.fills[i];
                let cen = mid(f.min, f.max);
                let n = mirror_nm(cen, c, axis);
                let d = [n[0].0 - cen[0].0, n[1].0 - cen[1].0];
                shift(&mut f.min, [Nm(d[0]), Nm(d[1])]);
                shift(&mut f.max, [Nm(d[0]), Nm(d[1])]);
                f.rot_deg = (360.0 - f.rot_deg).rem_euclid(360.0);
            }
            PcbSel::Region(i) => {
                let r = &mut pcb.regions[i];
                for q in r.outline.iter_mut().chain(r.cutouts.iter_mut().flatten()) {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Line(i) => {
                let l = &mut pcb.lines[i];
                l.a = mirror_nm(l.a, c, axis);
                l.b = mirror_nm(l.b, c, axis);
            }
            PcbSel::KeepOut(i) => {
                for q in pcb.keepouts[i].outline.iter_mut() {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Dimension(i) => {
                let d = &mut pcb.dimensions[i];
                d.a = mirror_nm(d.a, c, axis);
                d.b = mirror_nm(d.b, c, axis);
            }
            PcbSel::Pour(i) => {
                pours = true;
                for q in pcb.pours[i].outline.iter_mut() {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Hole(i) => {
                let h = &mut pcb.holes[i];
                h.pos = mirror_nm(h.pos, c, axis);
                if let crate::model::HoleShape::Slot { rot_deg, .. } = &mut h.shape {
                    *rot_deg = mirror_deg(*rot_deg, axis);
                }
            }
            PcbSel::PourCutout(i) => {
                pours = true;
                for q in pcb.pour_cutouts[i].points.iter_mut() {
                    *q = mirror_nm(*q, c, axis);
                }
            }
            PcbSel::Note(i) => {
                let n = &mut pcb.notes[i];
                let (a, b) = (mirror_nm(n.min, c, axis), mirror_nm(n.max, c, axis));
                n.min = [Nm(a[0].0.min(b[0].0)), Nm(a[1].0.min(b[1].0))];
                n.max = [Nm(a[0].0.max(b[0].0)), Nm(a[1].0.max(b[1].0))];
            }
            PcbSel::Graphic(i) => mirror_shape(&mut pcb.graphics[i].shape, c, axis),
            // Mirrored after the rest: making its vias again moves the indices of the vias.
            PcbSel::StitchArea(i) => areas.push(i),
            // Footprints and designators stay put; a pad stays with its footprint.
            PcbSel::Fp(_) | PcbSel::FpDesignator(_) | PcbSel::Pad(..) | PcbSel::TrackSeg(..) | PcbSel::None => {}
        }
    }
    for (t, k) in segs {
        let q = &mut pcb.tracks[t].points[k];
        *q = mirror_nm(*q, c, axis);
    }
    for i in areas {
        super::stitch_area::reshape(pcb, i, |q| mirror_nm(q, c, axis));
    }
    for (f, m) in pcb.footprints.iter_mut().zip(mirrored_fp.iter().copied()) {
        if m {
            f.pos = mirror_nm(f.pos, c, axis);
            f.rot_deg = mirror_deg(f.rot_deg, axis);
        }
    }
    for (i, a) in anchors {
        super::text_style::drag_designator(pcb, i, mirror_nm(a, c, axis));
    }
    if pours {
        crate::board::pour::fill_all(pcb);
    }
    true
}

/// Removes track segment `k` of track `t`. The track is split where the segment was: the part
/// before stays in track `t`, the part after becomes a new track at the end of the list (so no
/// existing index moves). A part of one point or less is dropped; a track with nothing left is
/// emptied, and `delete_objects` drops it at the end.
fn cut_segment(pcb: &mut Pcb, t: usize, k: usize) {
    let base = pcb.tracks[t].clone();
    let (left, right) = (base.points[..=k].to_vec(), base.points[k + 1..].to_vec());
    match (left.len() >= 2, right.len() >= 2) {
        (true, true) => {
            pcb.tracks[t].points = left;
            pcb.tracks.push(Track { points: right, ..base });
        }
        (true, false) => pcb.tracks[t].points = left,
        (false, true) => pcb.tracks[t].points = right,
        (false, false) => pcb.tracks[t].points.clear(),
    }
}

/// Removes every object of `sels`, each kind from its highest index down, so the indices left
/// stay valid. Track segments are cut first (see `cut_segment`), highest segment first within a
/// track. Returns how many were removed. The caller records the undo step.
pub fn delete_objects(pcb: &mut Pcb, sels: &[PcbSel]) -> usize {
    // Locked objects are not deleted (see `is_locked`).
    // Pads are not deleted: they belong to the footprint definition (see `PAD_DELETE_NOTICE`).
    let mut list: Vec<PcbSel> = sels
        .iter()
        .copied()
        .filter(|s| exists(pcb, *s) && !matches!(s, PcbSel::FpDesignator(_) | PcbSel::Pad(..)) && !is_locked(pcb, *s))
        .collect();
    super::stitch_area::drop_members(pcb, &mut list);
    list.sort_by_key(|s| std::cmp::Reverse(rank(*s)));
    list.dedup();
    let whole: Vec<usize> = list.iter().filter_map(|s| if let PcbSel::Track(t) = s { Some(*t) } else { None }).collect();
    let mut cuts: Vec<(usize, usize)> = list
        .iter()
        .filter_map(|s| match *s {
            PcbSel::TrackSeg(t, k) if !whole.contains(&t) => Some((t, k)),
            _ => None,
        })
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let n = list.iter().filter(|s| !matches!(s, PcbSel::TrackSeg(..))).count() + cuts.len();
    for (t, k) in cuts.iter().rev() {
        cut_segment(pcb, *t, *k);
    }
    list.retain(|s| !matches!(s, PcbSel::TrackSeg(..)));
    let mut pours = false;
    for s in list {
        match s {
            PcbSel::Pad(..) => {}
            PcbSel::Fp(i) => {
                pcb.footprints.remove(i);
            }
            PcbSel::Track(i) => {
                pcb.tracks.remove(i);
            }
            PcbSel::TrackSeg(..) => {}
            PcbSel::Via(i) => {
                pcb.vias.remove(i);
            }
            PcbSel::Text(i) => {
                pcb.texts.remove(i);
            }
            PcbSel::FpDesignator(_) => {}
            PcbSel::Arc(i) => {
                pcb.arcs.remove(i);
            }
            PcbSel::Fill(i) => {
                pcb.fills.remove(i);
            }
            PcbSel::Region(i) => {
                pcb.regions.remove(i);
            }
            PcbSel::Line(i) => {
                pcb.lines.remove(i);
            }
            PcbSel::KeepOut(i) => {
                pcb.keepouts.remove(i);
            }
            PcbSel::Dimension(i) => {
                pcb.dimensions.remove(i);
            }
            PcbSel::Room(i) => {
                pcb.rooms.remove(i);
            }
            PcbSel::Pour(i) => {
                pcb.pours.remove(i);
                pours = true;
            }
            PcbSel::Hole(i) => {
                pcb.holes.remove(i);
            }
            PcbSel::PourCutout(i) => {
                pcb.pour_cutouts.remove(i);
                pours = true;
            }
            PcbSel::Note(i) => {
                pcb.notes.remove(i);
            }
            PcbSel::Graphic(i) => {
                pcb.graphics.remove(i);
            }
            PcbSel::StitchArea(i) => {
                crate::board::stitching::remove_area(pcb, i);
            }
            PcbSel::None => {}
        }
    }
    // Tracks emptied by a cut go last, when no index is left to shift.
    pcb.tracks.retain(|t| !t.points.is_empty());
    if pours {
        crate::board::pour::fill_all(pcb);
    }
    n
}

/// The point a selection turns about: the centre of its bounding box, snapped to the board grid (the grid
/// through the grid origin), so grid points stay on the grid after a quarter turn. None when nothing is selected.
pub fn turn_centre(pcb: &Pcb, sels: &[PcbSel]) -> Option<Pt> {
    let bb = selection_bbox(pcb, sels)?;
    let c = pt_from_mm_f32([bb.center().x, bb.center().y]);
    let o = super::guides::grid_origin_nm(pcb);
    let g = pcb.grid.0.max(1);
    let snap = |v: i64, origin: i64| origin + ((v - origin) as f64 / g as f64).round() as i64 * g;
    Some([Nm(snap(c[0].0, o[0].0)), Nm(snap(c[1].0, o[1].0))])
}

/// Rotate of a selection (Space): a quarter turn counter-clockwise on the screen about the grid-snapped centre
/// of its bounding box.
pub fn rotate_selection(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    // A selected pad turns its component, about the component's centre.
    let sels = pads_as_components(&selected(st));
    st.notice = locked_skipped_notice(locked_count(pcb, &sels)).or(st.notice.take());
    let Some(c) = turn_centre(pcb, &sels) else { return false };
    let before = pcb.clone();
    if rotate_all(pcb, &sels, c, super::space_turn_deg(st.flip)) {
        push_undo(&before, st);
        true
    } else {
        false
    }
}

/// Delete of a selection of several objects, one undo step.
pub fn delete_selection(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let sels = selected(st);
    st.notice = locked_skipped_notice(locked_count(pcb, &sels)).or(st.notice.take());
    if sels.iter().any(|s| matches!(s, PcbSel::Pad(..))) {
        st.notice = Some(PAD_DELETE_NOTICE.into());
    }
    let before = pcb.clone();
    if delete_objects(pcb, &sels) == 0 {
        return false;
    }
    push_undo(&before, st);
    clear(st);
    true
}

// ---------------------------------------------------------------- copy and paste

/// An object on the clipboard. A footprint carries a copy of its definition, so it can be pasted
/// into another board.
#[derive(Clone)]
pub enum ClipItem {
    Fp(Footprint, Option<Box<FootprintDef>>),
    Track(Track),
    Via(Via),
    Text(PcbText),
    Arc(BoardArc),
    Fill(Fill),
    Region(Region),
    Line(BoardLine),
    KeepOut(KeepOut),
    Dimension(Dimension),
    Room(Room),
    Pour(Pour),
    Hole(BoardHole),
    PourCutout(PourCutout),
    Note(BoardNote),
    Graphic(BoardGraphic),
    /// A stitching area with its vias (pasted as a new area with a new id).
    StitchArea(Box<crate::model::StitchArea>, Vec<Via>),
}

/// Copies the objects of `sels` (kind order).
pub fn copy_objects(pcb: &Pcb, sels: &[PcbSel]) -> Vec<ClipItem> {
    let mut list: Vec<PcbSel> = sels.iter().copied().filter(|s| exists(pcb, *s)).collect();
    super::stitch_area::drop_members(pcb, &mut list);
    list.sort_by_key(|s| rank(*s));
    list.dedup();
    list.into_iter()
        .filter_map(|s| {
            Some(match s {
                PcbSel::Pad(..) => return None,
                PcbSel::Fp(i) => {
                    let f = pcb.footprints[i].clone();
                    let def = pcb.def_of(&f).cloned().map(Box::new);
                    ClipItem::Fp(f, def)
                }
                PcbSel::Track(i) => ClipItem::Track(pcb.tracks[i].clone()),
                PcbSel::TrackSeg(t, k) => {
                    let base = &pcb.tracks[t];
                    ClipItem::Track(Track {
                        points: base.points[k..=k + 1].to_vec(),
                        ..base.clone()
                    })
                }
                PcbSel::Via(i) => ClipItem::Via(pcb.vias[i].clone()),
                PcbSel::Text(i) => ClipItem::Text(pcb.texts[i].clone()),
                PcbSel::FpDesignator(_) => return None,
                PcbSel::Arc(i) => ClipItem::Arc(pcb.arcs[i].clone()),
                PcbSel::Fill(i) => ClipItem::Fill(pcb.fills[i].clone()),
                PcbSel::Region(i) => ClipItem::Region(pcb.regions[i].clone()),
                PcbSel::Line(i) => ClipItem::Line(pcb.lines[i].clone()),
                PcbSel::KeepOut(i) => ClipItem::KeepOut(pcb.keepouts[i].clone()),
                PcbSel::Dimension(i) => ClipItem::Dimension(pcb.dimensions[i].clone()),
                PcbSel::Room(i) => ClipItem::Room(pcb.rooms[i].clone()),
                PcbSel::Pour(i) => ClipItem::Pour(pcb.pours[i].clone()),
                PcbSel::Hole(i) => ClipItem::Hole(pcb.holes[i].clone()),
                PcbSel::PourCutout(i) => ClipItem::PourCutout(pcb.pour_cutouts[i].clone()),
                PcbSel::Note(i) => ClipItem::Note(pcb.notes[i].clone()),
                PcbSel::Graphic(i) => ClipItem::Graphic(pcb.graphics[i].clone()),
                PcbSel::StitchArea(i) => {
                    let a = pcb.stitch_areas[i].clone();
                    let vias = pcb.vias.iter().filter(|v| v.stitch_area == Some(a.id)).cloned().collect();
                    ClipItem::StitchArea(Box::new(a), vias)
                }
                PcbSel::None => return None,
            })
        })
        .collect()
}

/// A scratch board holding only the clipboard items, to measure them with the board's geometry.
pub(crate) fn scratch_board(items: &[ClipItem]) -> Pcb {
    let mut t = Pcb::default();
    for it in items {
        match it {
            ClipItem::Note(x) => t.notes.push(x.clone()),
            ClipItem::Graphic(x) => t.graphics.push(x.clone()),
            ClipItem::Fp(f, def) => {
                if let Some(d) = def {
                    t.fp_defs.entry(f.footprint.clone()).or_insert_with(|| (**d).clone());
                }
                t.footprints.push(f.clone());
            }
            ClipItem::Track(x) => t.tracks.push(x.clone()),
            ClipItem::Via(x) => t.vias.push(x.clone()),
            ClipItem::Text(x) => t.texts.push(x.clone()),
            ClipItem::Arc(x) => t.arcs.push(x.clone()),
            ClipItem::Fill(x) => t.fills.push(x.clone()),
            ClipItem::Region(x) => t.regions.push(x.clone()),
            ClipItem::Line(x) => t.lines.push(x.clone()),
            ClipItem::KeepOut(x) => t.keepouts.push(x.clone()),
            ClipItem::Dimension(x) => t.dimensions.push(x.clone()),
            ClipItem::Room(x) => t.rooms.push(x.clone()),
            ClipItem::Pour(x) => t.pours.push(x.clone()),
            ClipItem::Hole(x) => t.holes.push(x.clone()),
            ClipItem::PourCutout(x) => t.pour_cutouts.push(x.clone()),
            ClipItem::StitchArea(a, vias) => {
                t.stitch_areas.push((**a).clone());
                t.vias.extend(vias.iter().cloned());
            }
        }
    }
    t
}

/// Pastes clipboard objects as one undo step. Their centre goes to `at` (board millimetres), by
/// default 3 mm from where they were copied. Pasted footprints are new objects (uid 0) with new
/// designators; a pasted room forgets its components. The pasted objects become the selection.
pub fn paste_objects(pcb: &mut Pcb, st: &mut PcbState, items: &[ClipItem], at: Option<Pos2>) -> bool {
    if items.is_empty() {
        return false;
    }
    let scratch = scratch_board(items);
    let Some(bb) = selection_bbox(&scratch, &all_objects(&scratch)) else {
        return false;
    };
    let from = bb.center();
    let to = at.unwrap_or(from + vec2(3.0, 3.0));
    let (a, b) = (pt_from_mm_f32([to.x, to.y]), pt_from_mm_f32([from.x, from.y]));
    let d = [a[0] - b[0], a[1] - b[1]];
    push_undo(pcb, st);
    let added = place_items(pcb, items, d);
    set_list(st, added);
    true
}

/// Adds clipboard items to the board as new objects, moved by `d` (nm): footprints get new
/// designators, a pasted room forgets its components, pours are filled again. No undo step and no
/// selection change (the caller does both). Returns the new objects (H10: snippets use it too).
pub(crate) fn place_items(pcb: &mut Pcb, items: &[ClipItem], d: Pt) -> Vec<PcbSel> {
    let mut added: Vec<PcbSel> = vec![];
    let mut pours = false;
    for it in items {
        match it {
            ClipItem::Fp(f, def) => {
                let mut f = f.clone();
                f.uid = 0;
                if let Some(d) = def {
                    pcb.fp_defs.entry(f.footprint.clone()).or_insert_with(|| (**d).clone());
                }
                pcb.ensure_def(&f.footprint);
                let prefix = pcb.def_of(&f).map_or(String::new(), |d| d.prefix.clone());
                f.designator = next_designator(pcb.footprints.iter().map(|x| x.designator.as_str()), &prefix);
                pcb.footprints.push(f);
                added.push(PcbSel::Fp(pcb.footprints.len() - 1));
            }
            ClipItem::Track(x) => {
                pcb.tracks.push(x.clone());
                added.push(PcbSel::Track(pcb.tracks.len() - 1));
            }
            ClipItem::Via(x) => {
                pcb.vias.push(x.clone());
                added.push(PcbSel::Via(pcb.vias.len() - 1));
            }
            ClipItem::Text(x) => {
                pcb.texts.push(x.clone());
                added.push(PcbSel::Text(pcb.texts.len() - 1));
            }
            ClipItem::Arc(x) => {
                pcb.arcs.push(x.clone());
                added.push(PcbSel::Arc(pcb.arcs.len() - 1));
            }
            ClipItem::Fill(x) => {
                pcb.fills.push(x.clone());
                added.push(PcbSel::Fill(pcb.fills.len() - 1));
            }
            ClipItem::Region(x) => {
                pcb.regions.push(x.clone());
                added.push(PcbSel::Region(pcb.regions.len() - 1));
            }
            ClipItem::Line(x) => {
                pcb.lines.push(x.clone());
                added.push(PcbSel::Line(pcb.lines.len() - 1));
            }
            ClipItem::KeepOut(x) => {
                pcb.keepouts.push(x.clone());
                added.push(PcbSel::KeepOut(pcb.keepouts.len() - 1));
            }
            ClipItem::Dimension(x) => {
                pcb.dimensions.push(x.clone());
                added.push(PcbSel::Dimension(pcb.dimensions.len() - 1));
            }
            ClipItem::Room(x) => {
                let mut r = x.clone();
                r.components.clear();
                pcb.rooms.push(r);
                added.push(PcbSel::Room(pcb.rooms.len() - 1));
            }
            ClipItem::Pour(x) => {
                pcb.pours.push(x.clone());
                added.push(PcbSel::Pour(pcb.pours.len() - 1));
                pours = true;
            }
            ClipItem::Hole(x) => {
                pcb.holes.push(x.clone());
                added.push(PcbSel::Hole(pcb.holes.len() - 1));
            }
            ClipItem::PourCutout(x) => {
                pcb.pour_cutouts.push(x.clone());
                added.push(PcbSel::PourCutout(pcb.pour_cutouts.len() - 1));
                pours = true;
            }
            ClipItem::Note(x) => {
                pcb.notes.push(x.clone());
                added.push(PcbSel::Note(pcb.notes.len() - 1));
            }
            ClipItem::Graphic(x) => {
                pcb.graphics.push(x.clone());
                added.push(PcbSel::Graphic(pcb.graphics.len() - 1));
            }
            ClipItem::StitchArea(a, vias) => {
                // A new area with its own id; its vias come with it.
                let id = pcb.next_stitch_id();
                pcb.stitch_areas.push(crate::model::StitchArea { id, ..(**a).clone() });
                pcb.vias.extend(vias.iter().cloned().map(|v| Via { stitch_area: Some(id), ..v }));
                added.push(PcbSel::StitchArea(pcb.stitch_areas.len() - 1));
            }
        }
    }
    // The copies move to the paste point even when they are locked: the flag is cleared for the move, then kept.
    let locks: Vec<bool> = added
        .iter()
        .map(|s| lock_flag_mut(pcb, *s).is_some_and(|f| std::mem::replace(f, false)))
        .collect();
    translate_all(pcb, &added, d);
    for (s, on) in added.iter().zip(locks) {
        if let Some(f) = lock_flag_mut(pcb, *s) {
            *f = on;
        }
    }
    if pours {
        crate::board::pour::fill_all(pcb);
    }
    added
}

// ---------------------------------------------------------------- drawing

/// Colour a selected track, line, arc or shape is drawn in: very light, almost white, so it stands out from
/// every layer colour.
pub const SEL_LIGHT: Color32 = Color32::from_rgb(0xf0, 0xf3, 0xf8);

/// Highlight of one selected object (the per-kind code the primary object always had).
pub(super) fn draw_highlight(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, hl: Color32, view3d: bool) {
    match sel {
        PcbSel::Fp(i) if i < pcb.footprints.len() => {
            let bb = fp_bbox(pcb, &pcb.footprints[i]).expand(0.3);
            let r = Rect::from_two_pos(pv.s(bb.min), pv.s(bb.max));
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            p.extend(Shape::dashed_line(&pts, Stroke::new(1.5_f32, hl), 5.0, 3.0));
        }
        // A selected pad: its own outline (turned by the pad and the footprint), not the component box.
        PcbSel::Pad(i, k) if exists(pcb, sel) => {
            let f = &pcb.footprints[i];
            if let Some(pad) = pcb.def_of(f).and_then(|d| d.pads.get(k)) {
                let pts: Vec<Pos2> = pad_outline_mm(pad).into_iter().map(|q| pv.s(fx(f, q))).collect();
                p.add(Shape::closed_line(pts, Stroke::new(2.0_f32, hl)));
            }
        }
        PcbSel::Track(i) if i < pcb.tracks.len() => {
            let t = &pcb.tracks[i];
            draw_track(p, pv, t, SEL_LIGHT);
            for q in &t.points {
                p.rect_filled(Rect::from_center_size(pv.s(p2(pt_mm(*q))), vec2(6.0, 6.0)), 0.0, hl);
            }
        }
        PcbSel::TrackSeg(t, k) if exists(pcb, sel) => {
            let tr = &pcb.tracks[t];
            let one = Track {
                points: tr.points[k..=k + 1].to_vec(),
                ..tr.clone()
            };
            draw_track(p, pv, &one, SEL_LIGHT);
            for q in &one.points {
                p.rect_filled(Rect::from_center_size(pv.s(p2(pt_mm(*q))), vec2(6.0, 6.0)), 0.0, hl);
            }
        }
        PcbSel::Via(i) if i < pcb.vias.len() => {
            p.circle_stroke(pv.s(p2(pt_mm(pcb.vias[i].pos))), pcb.vias[i].dia.mm() * pv.z(), Stroke::new(1.5_f32, hl));
        }
        PcbSel::Text(i) if i < pcb.texts.len() => {
            let t = &pcb.texts[i];
            text_selection(p, pv, super::text_style::string_corners(t), p2(pt_mm(t.pos)), hl, !t.locked);
        }
        PcbSel::FpDesignator(i) => {
            if let (Some(c), Some(at)) = (super::text_style::designator_corners(pcb, i), super::text_style::designator_anchor(pcb, i)) {
                text_selection(p, pv, c, at, hl, true);
            }
        }
        PcbSel::Arc(_) | PcbSel::Fill(_) | PcbSel::Region(_) => super::obj_copper::draw_selection(p, pv, pcb, sel, hl),
        PcbSel::StitchArea(i) => super::stitch_area::draw_selection(p, pv, pcb, i, hl),
        PcbSel::Pour(_) => super::obj_pour::draw_selection(p, pv, pcb, sel, hl),
        PcbSel::PourCutout(_) => super::obj_pour::draw_cutout_selection(p, pv, pcb, sel, hl),
        PcbSel::Hole(_) => super::obj_hole::draw_selection(p, pv, pcb, sel, hl),
        // A selected line or graphic shape is drawn again in the light selection colour, at its own width.
        PcbSel::Line(i) if i < pcb.lines.len() && !view3d => {
            let l = &pcb.lines[i];
            let (a, b) = (pv.s(p2(pt_mm(l.a))), pv.s(p2(pt_mm(l.b))));
            let w = (l.width.mm() * pv.z()).max(1.5);
            crate::ui_kit::thick_polyline(p, &[a, b], w, SEL_LIGHT);
            for q in [a, b] {
                p.rect_filled(Rect::from_center_size(q, vec2(6.0, 6.0)), 0.0, hl);
            }
        }
        PcbSel::Graphic(i) if i < pcb.graphics.len() && !view3d => {
            let g = &pcb.graphics[i];
            let (pts, closed) = g.shape.outline_mm();
            let mut screen: Vec<Pos2> = pts.iter().map(|q| pv.s(Pos2::new(q[0] as f32, q[1] as f32))).collect();
            if closed {
                if let Some(&first) = screen.first() {
                    screen.push(first);
                }
            }
            crate::ui_kit::thick_polyline(p, &screen, (g.width.mm() * pv.z()).max(1.5), SEL_LIGHT);
        }
        _ => super::obj_graphics::draw_selection(p, pv, pcb, sel, view3d),
    }
}

/// The selection of a board text or designator: the dashed box around its turned box `corners` (board mm), its
/// anchor, and (with `handle`, when it is not locked) the corner handle that sizes it (`text_handle`).
fn text_selection(p: &Painter, pv: &PView, corners: [Pos2; 4], anchor: Pos2, col: Color32, handle: bool) {
    let corners = corners.map(|q| pv.s(q));
    ui_kit::paint_text_selection(p, corners, pv.s(anchor), col);
    if handle {
        crate::canvas::text_handle::paint(p, corners, pv.s(anchor), col);
    }
}

/// The rubber band while it is dragged: solid blue for a window (inside), dashed green for a
/// crossing (touching). `end` is the pointer in board millimetres.
pub(super) fn draw_band(p: &Painter, pv: &PView, st: &PcbState, end: Option<Pos2>) {
    let (Some(start), Some(end)) = (st.multi_drag.band, end) else { return };
    let r = Rect::from_two_pos(pv.s(start), pv.s(end));
    let crossing = end.x < start.x;
    let col = if crossing {
        Color32::from_rgb(0x60, 0xd0, 0x60)
    } else {
        Color32::from_rgb(0x60, 0xa0, 0xff)
    };
    p.rect_filled(r, 0.0, col.gamma_multiply(0.12));
    if crossing {
        let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        p.extend(Shape::dashed_line(&pts, Stroke::new(1.0_f32, col), 5.0, 3.0));
    } else {
        p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, col), StrokeKind::Outside);
    }
}

// The Properties of several objects are in `props_multi` (same kind: multi form; mixed: counts per kind).

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(a: (f64, f64), b: (f64, f64)) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(a.0, a.1), mm(b.0, b.1)],
            net: NetId::NONE,
        }
    }

    fn via(x: f64, y: f64) -> Via {
        Via {
            pos: mm(x, y),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        }
    }

    /// A board with two tracks, a via and a resistor at (10, 10), with the built-in definitions.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.tracks.push(track((1.0, 1.0), (3.0, 1.0)));
        pcb.tracks.push(track((5.0, 5.0), (9.0, 5.0)));
        pcb.vias.push(via(20.0, 20.0));
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(10.0, 10.0),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    fn p(x: f32, y: f32) -> Pos2 {
        eframe::egui::pos2(x, y)
    }

    #[test]
    fn rect_inside_and_touching_modes_differ() {
        let pcb = board();
        // Track 0 spans x 1..3 at y 1: a window from x 2.5 only crosses it, one from x 0.5 holds it.
        assert_eq!(objects_in_rect(&pcb, p(2.5, 0.5), p(6.0, 1.5), false), vec![]);
        assert_eq!(objects_in_rect(&pcb, p(2.5, 0.5), p(6.0, 1.5), true), vec![PcbSel::Track(0)]);
        assert_eq!(objects_in_rect(&pcb, p(0.5, 0.5), p(4.0, 1.5), false), vec![PcbSel::Track(0)]);
        // Track 1 (x 5..9) is inside the window 4..10 x 4..6 but not the window 0..8.
        assert_eq!(objects_in_rect(&pcb, p(4.0, 4.0), p(10.0, 6.0), false), vec![PcbSel::Track(1)]);
        assert_eq!(objects_in_rect(&pcb, p(0.0, 4.0), p(8.0, 6.0), false), vec![]);
        assert_eq!(objects_in_rect(&pcb, p(0.0, 4.0), p(8.0, 6.0), true), vec![PcbSel::Track(1)]);
    }

    #[test]
    fn whole_board_window_takes_every_object_and_corner_order_does_not_matter() {
        let pcb = board();
        let all = objects_in_rect(&pcb, p(0.0, 0.0), p(30.0, 30.0), false);
        assert_eq!(all.len(), 5, "the four objects and the designator of the footprint");
        assert!(all.contains(&PcbSel::FpDesignator(0)));
        assert_eq!(objects_in_rect(&pcb, p(30.0, 30.0), p(0.0, 0.0), false), all);
    }

    #[test]
    fn click_and_shift_click_keep_the_primary_object() {
        let pcb = board();
        let mut st = PcbState::new();
        click(&mut st, PcbSel::Track(0), false);
        click(&mut st, PcbSel::Via(0), true);
        assert_eq!(selected(&st), vec![PcbSel::Track(0), PcbSel::Via(0)]);
        assert_eq!(st.sel, PcbSel::Via(0));
        click(&mut st, PcbSel::Via(0), true);
        assert_eq!(selected(&st), vec![PcbSel::Track(0)]);
        click(&mut st, PcbSel::None, false);
        assert!(selected(&st).is_empty());
        select_all(&pcb, &mut st);
        assert_eq!(selected(&st).len(), 5);
        clear(&mut st);
        assert!(selected(&st).is_empty());
    }

    #[test]
    fn group_move_moves_every_object_by_the_same_delta_in_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        let before = pcb.clone();
        select_list(&mut st, vec![PcbSel::Track(0), PcbSel::Via(0), PcbSel::Fp(0)]);
        let sels_of = |st: &PcbState| selected(st);
        let d = mm(1.0, 2.0);
        // What the group drag does: one undo snapshot, then every object moves by d.
        push_undo(&before, &mut st);
        assert!(translate_all(&mut pcb, &sels_of(&st), d));
        assert_eq!(st.undo.len(), 1, "one undo step for the whole move");
        for k in 0..2 {
            assert_eq!(
                pcb.tracks[0].points[k],
                [before.tracks[0].points[k][0] + d[0], before.tracks[0].points[k][1] + d[1]]
            );
        }
        assert_eq!(pcb.vias[0].pos, [before.vias[0].pos[0] + d[0], before.vias[0].pos[1] + d[1]]);
        assert_eq!(pcb.footprints[0].pos, [before.footprints[0].pos[0] + d[0], before.footprints[0].pos[1] + d[1]]);
        // The unselected track stays where it was.
        assert_eq!(pcb.tracks[1].points, before.tracks[1].points);
        // Undo restores the board in one step.
        let prev = st.undo.pop().unwrap();
        assert_eq!(prev.vias[0].pos, before.vias[0].pos);
        assert_eq!(prev.tracks[0].points, before.tracks[0].points);
    }

    #[test]
    fn group_delete_with_mixed_kinds_removes_the_right_objects() {
        let mut pcb = board();
        pcb.tracks.push(track((0.0, 30.0), (4.0, 30.0)));
        pcb.tracks.push(track((0.0, 40.0), (4.0, 40.0)));
        pcb.vias.push(via(25.0, 25.0));
        let sels = vec![PcbSel::Track(0), PcbSel::Track(2), PcbSel::Via(0), PcbSel::Fp(0)];
        assert_eq!(delete_objects(&mut pcb, &sels), 4);
        // Remaining tracks were originally 1 and 3; the via left is the one at (25, 25).
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[0].points[0], mm(5.0, 5.0));
        assert_eq!(pcb.tracks[1].points[0], mm(0.0, 40.0));
        assert_eq!(pcb.vias.len(), 1);
        assert_eq!(pcb.vias[0].pos, mm(25.0, 25.0));
        assert!(pcb.footprints.is_empty());
        // Through the state-level helper: one undo step, and the selection is cleared.
        let mut pcb2 = board();
        let mut st = PcbState::new();
        select_list(&mut st, vec![PcbSel::Track(1), PcbSel::Via(0)]);
        assert!(delete_selection(&mut pcb2, &mut st));
        assert_eq!(st.undo.len(), 1);
        assert_eq!(pcb2.tracks.len(), 1);
        assert!(pcb2.vias.is_empty());
        assert!(selected(&st).is_empty());
    }

    fn fp_at(des: &str, x: f64, y: f64, locked: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: mm(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn locked_fp_board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp_at("R1", 10.0, 10.0, true));
        pcb.footprints.push(fp_at("R2", 20.0, 10.0, false));
        pcb.vias.push(via(30.0, 30.0));
        pcb
    }

    /// A board with one locked object of each lockable kind next to a free one of the same kind.
    fn lock_board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.vias.push(Via { locked: true, ..via(5.0, 5.0) });
        pcb.vias.push(via(15.0, 5.0));
        pcb.tracks.push(Track {
            locked: true,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 20.0), mm(10.0, 20.0)],
            net: NetId::NONE,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 30.0), mm(10.0, 30.0)],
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
    fn is_locked_reads_the_flag_of_each_lockable_kind() {
        let mut pcb = lock_board();
        assert!(is_locked(&pcb, PcbSel::Via(0)));
        assert!(!is_locked(&pcb, PcbSel::Via(1)));
        assert!(is_locked(&pcb, PcbSel::Track(0)));
        assert!(is_locked(&pcb, PcbSel::TrackSeg(0, 0)));
        assert!(!is_locked(&pcb, PcbSel::TrackSeg(1, 0)));
        assert!(is_locked(&pcb, PcbSel::Fill(0)));
        assert!(!is_locked(&pcb, PcbSel::Fill(1)));
        assert!(!is_locked(&pcb, PcbSel::Text(0)), "kinds without a lock are never locked");
        pcb.holes.push(BoardHole {
            pos: mm(60.0, 60.0),
            diameter: Nm::from_mm(3.0),
            shape: Default::default(),
            fab: Default::default(),
            net: NetId::NONE,
            locked: true,
        });
        assert!(is_locked(&pcb, PcbSel::Hole(0)));
        pcb.footprints.push(fp_at("R1", 10.0, 10.0, true));
        assert!(is_locked(&pcb, PcbSel::Fp(0)));
        assert!(is_locked(&pcb, PcbSel::Pad(0, 1)));
        assert!(!is_locked(&pcb, PcbSel::Fp(9)), "a missing object is not locked");
        assert_eq!(locked_count(&pcb, &[PcbSel::Via(0), PcbSel::Via(1), PcbSel::Fill(0)]), 2);
        assert_eq!(
            locked_labels(&pcb, &[PcbSel::Via(0), PcbSel::Fp(0), PcbSel::Fill(0)]),
            vec!["Via", "R1", "Fill"]
        );
        assert_eq!(locked_skipped_notice(0), None);
        assert_eq!(locked_skipped_notice(1).as_deref(), Some("1 locked object did not change"));
        assert_eq!(locked_skipped_notice(3).as_deref(), Some("3 locked objects did not change"));
    }

    #[test]
    fn a_group_move_leaves_the_locked_vias_tracks_and_fills_where_they_are() {
        let mut pcb = lock_board();
        let sels = [
            PcbSel::Via(0),
            PcbSel::Via(1),
            PcbSel::Track(0),
            PcbSel::Track(1),
            PcbSel::Fill(0),
            PcbSel::Fill(1),
        ];
        assert!(translate_all(&mut pcb, &sels, mm(1.0, 1.0)));
        assert_eq!(pcb.vias[0].pos, mm(5.0, 5.0), "a locked via does not move");
        assert_eq!(pcb.vias[1].pos, mm(16.0, 6.0), "a free via moves");
        assert_eq!(pcb.tracks[0].points, vec![mm(0.0, 20.0), mm(10.0, 20.0)], "a locked track does not move");
        assert_eq!(pcb.tracks[1].points, vec![mm(1.0, 31.0), mm(11.0, 31.0)]);
        assert_eq!(pcb.fills[0].min, mm(40.0, 40.0), "a locked fill does not move");
        assert_eq!(pcb.fills[1].min, mm(51.0, 41.0));
        assert_eq!(locked_count(&pcb, &sels), 3);
    }

    #[test]
    fn a_locked_object_is_not_deleted_by_a_selection() {
        let mut pcb = lock_board();
        let sels = [PcbSel::Via(0), PcbSel::Via(1), PcbSel::Fill(0), PcbSel::Fill(1)];
        assert_eq!(delete_objects(&mut pcb, &sels), 2);
        assert_eq!(pcb.vias.len(), 1);
        assert!(pcb.vias[0].locked);
        assert_eq!(pcb.fills.len(), 1);
        assert!(pcb.fills[0].locked);
    }

    #[test]
    fn a_locked_component_stays_put_in_a_group_move_and_turn() {
        let mut pcb = locked_fp_board();
        let d = mm(1.0, 2.0);
        let sels = vec![PcbSel::Fp(0), PcbSel::Fp(1), PcbSel::Via(0), PcbSel::FpDesignator(0)];
        assert!(translate_all(&mut pcb, &sels, d));
        assert_eq!(pcb.footprints[0].pos, mm(10.0, 10.0), "the locked R1 does not move");
        assert_eq!(pcb.footprints[1].pos, mm(21.0, 12.0), "the unlocked R2 moves");
        assert_eq!(pcb.vias[0].pos, mm(31.0, 32.0), "the via moves");
        let c = mm(25.0, 20.0);
        assert!(rotate_all(&mut pcb, &sels, c, 90.0));
        assert_eq!(pcb.footprints[0].rot_deg, 0.0, "the locked R1 does not turn");
        assert_eq!(pcb.footprints[0].pos, mm(10.0, 10.0));
        assert_eq!(pcb.footprints[1].rot_deg, 90.0, "the unlocked R2 turns");
    }

    #[test]
    fn a_locked_component_is_refused_with_a_status_line_and_the_names_are_listed() {
        let mut pcb = locked_fp_board();
        assert_eq!(locked_designators(&pcb, &[PcbSel::Fp(0), PcbSel::Fp(1)]), vec!["R1".to_string()]);
        assert_eq!(locked_designators(&pcb, &[PcbSel::FpDesignator(0)]), vec!["R1".to_string()]);
        assert!(locked_designators(&pcb, &[PcbSel::Fp(1), PcbSel::Via(0)]).is_empty());
        assert_eq!(locked_notice(&["R1".to_string()]).as_deref(), Some("R1 is locked"));
        assert_eq!(locked_notice(&["R1".to_string(), "C4".to_string()]).as_deref(), Some("R1, C4 are locked"));
        assert_eq!(locked_notice(&[]), None);
        // A single locked component: Space (rotate) does nothing and the status line says why.
        let mut st = PcbState::new();
        select_list(&mut st, vec![PcbSel::Fp(0)]);
        assert!(!crate::pcb::edit::rotate_selected(&mut pcb, &mut st));
        assert_eq!(pcb.footprints[0].rot_deg, 0.0);
        assert_eq!(st.notice.as_deref(), Some("R1 is locked"));
        // The position of a locked component is still shown and can be set in Properties (not moved by the editor).
        assert!(st.undo.is_empty());
    }

    #[test]
    fn group_rotate_keeps_relative_positions() {
        let mut pcb = Pcb::default();
        pcb.vias.push(via(10.0, 10.0));
        pcb.vias.push(via(14.0, 10.0));
        let sels = vec![PcbSel::Via(0), PcbSel::Via(1)];
        // Centre of the bounding box of the two vias: (12, 10).
        let c = mm(12.0, 10.0);
        assert!(rotate_all(&mut pcb, &sels, c, 90.0));
        // (10,10) is (-2,0) from the centre: a quarter turn gives (0,-2); (14,10) gives (0,2).
        assert_eq!(pcb.vias[0].pos, mm(12.0, 8.0));
        assert_eq!(pcb.vias[1].pos, mm(12.0, 12.0));
        let dist = |a: Pt, b: Pt| {
            let (dx, dy) = ((a[0] - b[0]).mm(), (a[1] - b[1]).mm());
            (dx * dx + dy * dy).sqrt()
        };
        assert!((dist(pcb.vias[0].pos, pcb.vias[1].pos) - 4.0).abs() < 1e-6);
        // Four quarter turns come back to the start.
        for _ in 0..3 {
            rotate_all(&mut pcb, &sels, c, 90.0);
        }
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0));
        assert_eq!(pcb.vias[1].pos, mm(14.0, 10.0));
    }

    #[test]
    fn paste_of_two_footprints_gives_new_designators() {
        let mut pcb = board();
        let mut second = pcb.footprints[0].clone();
        second.designator = "R2".into();
        second.pos = mm(12.0, 10.0);
        pcb.footprints.push(second);
        let mut st = PcbState::new();
        let items = copy_objects(&pcb, &[PcbSel::Fp(0), PcbSel::Fp(1)]);
        assert_eq!(items.len(), 2);
        let before: Vec<String> = pcb.footprints.iter().map(|f| f.designator.clone()).collect();
        assert!(paste_objects(&mut pcb, &mut st, &items, Some(p(30.0, 30.0))));
        assert_eq!(pcb.footprints.len(), 4);
        let new = &pcb.footprints[2..];
        assert!(new.iter().all(|f| f.uid == 0));
        for f in new {
            assert!(!before.contains(&f.designator), "{} is a new designator", f.designator);
        }
        assert_ne!(new[0].designator, new[1].designator);
        assert_eq!(st.multi.len(), 2);
        assert_eq!(st.undo.len(), 1);
        // The pair keeps its spacing (2 mm) and lands around the cursor.
        assert_eq!((new[1].pos[0] - new[0].pos[0]).mm(), 2.0);
        assert!((new[0].pos[0].mm() - 29.0).abs() < 1.5);
    }

    fn seg_track(points: &[(f64, f64)], net: u32) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: points.iter().map(|&(x, y)| mm(x, y)).collect(),
            net: NetId(net),
        }
    }

    #[test]
    fn deleting_a_middle_segment_splits_the_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (10.0, 5.0)], 3));
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::TrackSeg(0, 1)]), 1);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[0].points, vec![mm(0.0, 0.0), mm(5.0, 0.0)]);
        assert_eq!(pcb.tracks[1].points, vec![mm(5.0, 5.0), mm(10.0, 5.0)]);
        assert!(pcb
            .tracks
            .iter()
            .all(|t| t.net == NetId(3) && t.layer == Layer::Top && t.width == Nm::from_mm(0.2)));
    }

    #[test]
    fn deleting_an_end_segment_shortens_the_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], 0));
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::TrackSeg(0, 0)]), 1);
        assert_eq!(pcb.tracks.len(), 1, "no piece of one segment is left over");
        assert_eq!(pcb.tracks[0].points, vec![mm(5.0, 0.0), mm(5.0, 5.0)]);
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::TrackSeg(0, 0)]), 1);
        assert!(pcb.tracks.is_empty(), "the last segment takes the track with it");
    }

    #[test]
    fn two_segments_of_one_track_cut_from_the_top_down() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0)], 0));
        pcb.tracks.push(seg_track(&[(0.0, 9.0), (1.0, 9.0)], 0));
        // Segments 0 and 2 go: what is left is segment 1 and segment 3.
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::TrackSeg(0, 0), PcbSel::TrackSeg(0, 2)]), 2);
        let mut kept: Vec<Vec<Pt>> = pcb.tracks.iter().map(|t| t.points.clone()).collect();
        kept.sort_by_key(|p| p[0][0].0);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[0], vec![mm(0.0, 9.0), mm(1.0, 9.0)]);
        assert_eq!(kept[1], vec![mm(1.0, 0.0), mm(2.0, 0.0)]);
        assert_eq!(kept[2], vec![mm(3.0, 0.0), mm(4.0, 0.0)]);
    }

    #[test]
    fn whole_track_and_its_segment_delete_the_track_once() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], 0));
        pcb.tracks.push(seg_track(&[(9.0, 9.0), (9.0, 12.0)], 0));
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::Track(0), PcbSel::TrackSeg(0, 1)]), 1);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].points, vec![mm(9.0, 9.0), mm(9.0, 12.0)]);
    }

    #[test]
    fn moving_a_segment_moves_its_two_points_and_neighbours_follow_at_the_shared_point() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (10.0, 5.0)], 0));
        let d = mm(1.0, 2.0);
        assert!(translate_all(&mut pcb, &[PcbSel::TrackSeg(0, 1)], d));
        assert_eq!(pcb.tracks[0].points[0], mm(0.0, 0.0));
        assert_eq!(pcb.tracks[0].points[1], mm(6.0, 2.0));
        assert_eq!(pcb.tracks[0].points[2], mm(6.0, 7.0));
        assert_eq!(pcb.tracks[0].points[3], mm(10.0, 5.0));
    }

    #[test]
    fn two_segments_sharing_a_point_move_that_point_once() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], 0));
        let d = mm(1.0, 0.0);
        translate_all(&mut pcb, &[PcbSel::TrackSeg(0, 0), PcbSel::TrackSeg(0, 1)], d);
        assert_eq!(
            pcb.tracks[0].points,
            vec![mm(1.0, 0.0), mm(6.0, 0.0), mm(6.0, 5.0)],
            "each point moves once, the shared one included"
        );
    }

    #[test]
    fn copy_of_a_segment_is_a_two_point_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(seg_track(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], 4));
        let items = copy_objects(&pcb, &[PcbSel::TrackSeg(0, 1)]);
        match items.as_slice() {
            [ClipItem::Track(t)] => {
                assert_eq!(t.points, vec![mm(5.0, 0.0), mm(5.0, 5.0)]);
                assert_eq!(t.net, NetId(4));
            }
            _ => panic!("one track expected"),
        }
    }
}

#[cfg(test)]
mod turn_direction_tests {
    use super::*;
    use crate::units::Nm;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn a_space_turn_is_counter_clockwise_on_the_unflipped_screen() {
        // A via 2 mm left of the centre goes below it on the screen (y down): 9 o'clock to 6 o'clock.
        let mut pcb = Pcb::default();
        pcb.vias.push(crate::model::Via {
            pos: mm(10.0, 10.0),
            ..Default::default()
        });
        let deg = crate::pcb::space_turn_deg(false);
        assert!(deg < 0.0, "the stored angle runs clockwise, so the unflipped Space step is negative");
        assert!(rotate_all(&mut pcb, &[PcbSel::Via(0)], mm(12.0, 10.0), deg));
        assert_eq!(pcb.vias[0].pos, mm(12.0, 12.0));
    }

    #[test]
    fn the_flipped_view_turns_the_stored_angle_the_other_way() {
        assert!(crate::pcb::space_turn_deg(true) > 0.0);
        assert_eq!(crate::pcb::space_turn_deg(true), -crate::pcb::space_turn_deg(false));
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;
    use crate::units::Nm;

    fn mm(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(a: (f64, f64), b: (f64, f64)) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(a.0, a.1), mm(b.0, b.1)],
            net: NetId::NONE,
        }
    }

    /// Resistor R1 at (2, 1) on a track along y = 1, a track at y = 10 and a via at (6, 6).
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(2.0, 1.0),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.tracks.push(track((0.0, 1.0), (4.0, 1.0)));
        pcb.tracks.push(track((0.0, 10.0), (4.0, 10.0)));
        pcb.vias.push(Via {
            pos: mm(6.0, 6.0),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        });
        pcb
    }

    #[test]
    fn band_select_skips_the_tracks_and_vias_that_are_off() {
        let pcb = board();
        let all = objects_in_rect(&pcb, eframe::egui::pos2(-1.0, -1.0), eframe::egui::pos2(8.0, 12.0), false);
        assert!(all.contains(&PcbSel::Track(0)) && all.contains(&PcbSel::Track(1)) && all.contains(&PcbSel::Via(0)));
        let mut f = [true; 13];
        f[3] = false;
        f[6] = false;
        let band = crate::pcb::props_board::keep_on(&f, all);
        assert!(band.contains(&PcbSel::Fp(0)));
        assert!(!band.iter().any(|s| matches!(s, PcbSel::Track(_) | PcbSel::TrackSeg(..))), "{band:?}");
        assert!(!band.contains(&PcbSel::Via(0)));
    }

    #[test]
    fn ctrl_a_skips_the_kinds_that_are_off_and_keeps_the_rest() {
        let pcb = board();
        let mut st = PcbState::new();
        st.sel_filter[3] = false;
        select_all(&pcb, &mut st);
        let sel = selected(&st);
        assert!(sel.contains(&PcbSel::Fp(0)) && sel.contains(&PcbSel::Via(0)), "{sel:?}");
        assert!(!sel.iter().any(|s| matches!(s, PcbSel::Track(_))), "{sel:?}");
        st.sel_filter = [true; 13];
        select_all(&pcb, &mut st);
        assert!(selected(&st).contains(&PcbSel::Track(1)));
    }
}

#[cfg(test)]
mod pick_cycle_tests {
    use super::*;
    use crate::board::spatial::{hit_entries, BoardIndex};
    use crate::pcb::props_board::{keep_on, FILTERS};
    use crate::pcb::route::hits_at;
    use crate::units::Nm;
    use eframe::egui::pos2;

    fn mm(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn footprint_at(x: f64, y: f64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    /// A resistor at (2, 1) with a track along y = 1 through it, and a pour over the board (-10..30 square).
    /// Under (2, 1), top first: the footprint, the track, the pour.
    fn stacked() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(footprint_at(2.0, 1.0));
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(-4.0, 1.0), mm(8.0, 1.0)],
            net: NetId::NONE,
        });
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![mm(-10.0, -10.0), mm(30.0, -10.0), mm(30.0, 30.0), mm(-10.0, 30.0)],
            priority: 0,
            remove_islands: true,
            remove_dead: false,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb
    }

    fn candidates(pcb: &Pcb, filter: &[bool; 13], x: f32, y: f32) -> Vec<PcbSel> {
        let idx = BoardIndex::new(hit_entries(pcb));
        hits_at(pcb, &idx, pos2(x, y), 0.05, false, false, filter)
    }

    #[test]
    fn a_stack_lists_the_footprint_the_track_and_the_pour_top_first() {
        let pcb = stacked();
        assert_eq!(
            candidates(&pcb, &[true; 13], 2.0, 1.0),
            vec![PcbSel::Fp(0), PcbSel::TrackSeg(0, 0), PcbSel::Pour(0)]
        );
        // Away from the footprint and the track, only the pour is under the pointer.
        assert_eq!(candidates(&pcb, &[true; 13], 15.0, 25.0), vec![PcbSel::Pour(0)]);
    }

    #[test]
    fn clicks_at_one_spot_cycle_down_the_stack_and_wrap_to_the_top() {
        let pcb = stacked();
        let f = [true; 13];
        let mut st = PcbState::new();
        let p = pos2(2.0, 1.0);
        let mut picks = vec![];
        for _ in 0..4 {
            let c = candidates(&pcb, &f, 2.0, 1.0);
            picks.push(pick_in_cycle(&mut st, p, 0.05, &c, true));
        }
        assert_eq!(picks, vec![PcbSel::Fp(0), PcbSel::TrackSeg(0, 0), PcbSel::Pour(0), PcbSel::Fp(0)]);
        assert_eq!(
            st.notice.as_deref(),
            Some("1 of 3: footprint"),
            "the status line names the choice of the last click"
        );
    }

    #[test]
    fn a_press_gives_the_object_the_last_click_picked_and_does_not_advance() {
        let pcb = stacked();
        let f = [true; 13];
        let mut st = PcbState::new();
        let p = pos2(2.0, 1.0);
        let c = candidates(&pcb, &f, 2.0, 1.0);
        pick_in_cycle(&mut st, p, 0.05, &c, true);
        pick_in_cycle(&mut st, p, 0.05, &c, true);
        assert_eq!(pick_in_cycle(&mut st, p, 0.05, &c, false), PcbSel::TrackSeg(0, 0));
        assert_eq!(
            pick_in_cycle(&mut st, p, 0.05, &c, false),
            PcbSel::TrackSeg(0, 0),
            "a press never moves the cycle"
        );
        assert_eq!(pick_in_cycle(&mut st, p, 0.05, &c, true), PcbSel::Pour(0));
    }

    #[test]
    fn the_selection_filter_skips_the_kinds_that_are_off() {
        let pcb = stacked();
        let mut f = [true; 13];
        f[3] = false; // Tracks off: the track is passed over.
        let mut st = PcbState::new();
        let p = pos2(2.0, 1.0);
        let c = candidates(&pcb, &f, 2.0, 1.0);
        assert_eq!(c, vec![PcbSel::Fp(0), PcbSel::Pour(0)]);
        let picks: Vec<PcbSel> = (0..3).map(|_| pick_in_cycle(&mut st, p, 0.05, &c, true)).collect();
        assert_eq!(picks, vec![PcbSel::Fp(0), PcbSel::Pour(0), PcbSel::Fp(0)]);
        // Components off as well: the footprint is passed over too.
        f[0] = false;
        assert_eq!(candidates(&pcb, &f, 2.0, 1.0), vec![PcbSel::Pour(0)]);
    }

    #[test]
    fn moving_the_cursor_restarts_the_cycle() {
        let pcb = stacked();
        let f = [true; 13];
        let mut st = PcbState::new();
        let p = pos2(2.0, 1.0);
        let c = candidates(&pcb, &f, 2.0, 1.0);
        pick_in_cycle(&mut st, p, 0.05, &c, true);
        pick_in_cycle(&mut st, p, 0.05, &c, true);
        // A click elsewhere (on the pour alone) starts a new cycle; the next click back on the stack starts at the top.
        let far = candidates(&pcb, &f, 15.0, 25.0);
        assert_eq!(pick_in_cycle(&mut st, pos2(15.0, 25.0), 0.05, &far, true), PcbSel::Pour(0));
        assert_eq!(pick_in_cycle(&mut st, p, 0.05, &c, true), PcbSel::Fp(0));
        // A click a hair away (within the reach of a few pixels) is the same spot and cycles on.
        assert_eq!(pick_in_cycle(&mut st, pos2(2.01, 1.0), 0.05, &c, true), PcbSel::TrackSeg(0, 0));
    }

    /// Texts, a note, a designator, a track, a via and a pour, all apart from each other.
    fn band_board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(footprint_at(10.0, 10.0));
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: mm(30.0, 5.0),
            text: "TP1".into(),
            height: Nm::from_mm(1.0),
            style: None,
        });
        pcb.notes.push(BoardNote {
            locked: false,
            min: mm(40.0, 30.0),
            max: mm(50.0, 36.0),
            text: "note".into(),
            style: None,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(60.0, 60.0), mm(66.0, 60.0)],
            net: NetId::NONE,
        });
        pcb.vias.push(Via {
            pos: mm(70.0, 70.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId::NONE,
            from: Layer::Top,
            to: Layer::Bottom,
            ..Default::default()
        });
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![mm(80.0, 80.0), mm(90.0, 80.0), mm(90.0, 90.0), mm(80.0, 90.0)],
            priority: 0,
            remove_islands: true,
            remove_dead: false,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb
    }

    /// Only the chip named `kind` is on in the selection filter.
    fn only(kind: &str) -> [bool; 13] {
        let i = FILTERS.iter().position(|f| *f == kind).expect("a filter chip");
        let mut f = [false; 13];
        f[i] = true;
        f
    }

    fn band(pcb: &Pcb, f: &[bool; 13], a: (f32, f32), b: (f32, f32)) -> Vec<PcbSel> {
        keep_on(f, objects_in_rect(pcb, pos2(a.0, a.1), pos2(b.0, b.1), false))
    }

    #[test]
    fn with_only_texts_on_a_band_takes_the_texts_designators_and_notes() {
        let pcb = band_board();
        let f = only("Texts");
        // A window over the whole board: the text, the note and the designator; no track, via or pour.
        let got = band(&pcb, &f, (-100.0, -100.0), (200.0, 200.0));
        assert!(got.contains(&PcbSel::Text(0)), "{got:?}");
        assert!(got.contains(&PcbSel::Note(0)), "{got:?}");
        assert!(got.contains(&PcbSel::FpDesignator(0)), "the designator is a text: {got:?}");
        assert_eq!(got.len(), 3, "{got:?}");
    }

    #[test]
    fn with_only_texts_on_ctrl_a_takes_every_text() {
        let pcb = band_board();
        let mut st = PcbState::new();
        st.sel_filter = only("Texts");
        select_all(&pcb, &mut st);
        assert_eq!(selected(&st), vec![PcbSel::Text(0), PcbSel::Note(0), PcbSel::FpDesignator(0)]);
    }

    #[test]
    fn with_only_polygons_on_a_band_and_ctrl_a_take_the_pours() {
        let pcb = band_board();
        let f = only("Polygons");
        assert_eq!(band(&pcb, &f, (75.0, 75.0), (95.0, 95.0)), vec![PcbSel::Pour(0)]);
        let mut st = PcbState::new();
        st.sel_filter = f;
        select_all(&pcb, &mut st);
        assert_eq!(selected(&st), vec![PcbSel::Pour(0)]);
    }

    #[test]
    fn with_only_tracks_or_vias_on_ctrl_a_and_a_band_take_those_kinds() {
        let pcb = band_board();
        let mut st = PcbState::new();
        st.sel_filter = only("Tracks");
        select_all(&pcb, &mut st);
        assert_eq!(selected(&st), vec![PcbSel::Track(0)]);
        assert_eq!(band(&pcb, &only("Tracks"), (55.0, 55.0), (75.0, 75.0)), vec![PcbSel::Track(0)]);
        st.sel_filter = only("Vias");
        select_all(&pcb, &mut st);
        assert_eq!(selected(&st), vec![PcbSel::Via(0)]);
        assert_eq!(band(&pcb, &only("Vias"), (55.0, 55.0), (75.0, 75.0)), vec![PcbSel::Via(0)]);
    }
}

#[cfg(test)]
mod pad_and_band_tests {
    use super::*;
    use crate::board::spatial::{hit_entries, BoardIndex};
    use crate::pcb::route::hits_at;
    use crate::units::Nm;
    use eframe::egui::pos2;

    fn mm(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A resistor at (2, 1), a track along y = 1 through its pads, and a pour over the board.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_def("RES-0603");
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(2.0, 1.0),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(-4.0, 1.0), mm(8.0, 1.0)],
            net: NetId::NONE,
        });
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![mm(-10.0, -10.0), mm(30.0, -10.0), mm(30.0, 30.0), mm(-10.0, 30.0)],
            priority: 0,
            remove_islands: true,
            remove_dead: false,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb
    }

    /// The centre of pad 0 of the resistor, in board millimetres.
    fn pad0_centre(pcb: &Pcb) -> (f32, f32) {
        let pad = &pcb.def_of(&pcb.footprints[0]).expect("def").pads[0];
        (2.0 + pad.pos[0].mm(), 1.0 + pad.pos[1].mm())
    }

    fn candidates(pcb: &Pcb, filter: &[bool; 13], x: f32, y: f32) -> Vec<PcbSel> {
        let idx = BoardIndex::new(hit_entries(pcb));
        hits_at(pcb, &idx, pos2(x, y), 0.05, false, false, filter)
    }

    #[test]
    fn a_pad_is_the_top_candidate_over_its_track_and_footprint() {
        let pcb = board();
        let (x, y) = pad0_centre(&pcb);
        let got = candidates(&pcb, &[true; 13], x, y);
        // The pad is above its footprint, which is above the track (the order the board always picked in).
        assert_eq!(got, vec![PcbSel::Pad(0, 0), PcbSel::Fp(0), PcbSel::TrackSeg(0, 0), PcbSel::Pour(0)]);
    }

    #[test]
    fn the_pad_cycle_goes_pad_track_footprint_pour_and_back_to_the_pad() {
        let pcb = board();
        let (x, y) = pad0_centre(&pcb);
        let f = [true; 13];
        let mut st = PcbState::new();
        let p = pos2(x, y);
        let picks: Vec<PcbSel> = (0..5)
            .map(|_| {
                let c = candidates(&pcb, &f, x, y);
                pick_in_cycle(&mut st, p, 0.05, &c, true)
            })
            .collect();
        assert_eq!(
            picks,
            vec![PcbSel::Pad(0, 0), PcbSel::Fp(0), PcbSel::TrackSeg(0, 0), PcbSel::Pour(0), PcbSel::Pad(0, 0)]
        );
    }

    #[test]
    fn a_pad_stands_for_its_component_in_moves_and_turns() {
        assert_eq!(component_of(PcbSel::Pad(3, 1)), PcbSel::Fp(3));
        assert_eq!(component_of(PcbSel::Track(2)), PcbSel::Track(2));
        assert_eq!(
            pads_as_components(&[PcbSel::Pad(0, 1), PcbSel::Pad(0, 2), PcbSel::Via(1), PcbSel::Fp(0)]),
            vec![PcbSel::Fp(0), PcbSel::Via(1)]
        );
        // Moving two pads of one component moves the component once.
        let mut pcb = board();
        let before = pcb.footprints[0].pos;
        assert!(translate_all(&mut pcb, &[PcbSel::Pad(0, 0), PcbSel::Pad(0, 1)], [Nm::from_mm(1.0), Nm::ZERO]));
        assert_eq!(pcb.footprints[0].pos, [before[0] + Nm::from_mm(1.0), before[1]]);
    }

    #[test]
    fn deleting_a_selected_pad_removes_nothing_and_says_why() {
        let mut pcb = board();
        let n = pcb.footprints.len();
        let mut st = PcbState::new();
        select_list(&mut st, vec![PcbSel::Pad(0, 0), PcbSel::Pad(0, 1)]);
        assert!(!delete_selection(&mut pcb, &mut st));
        assert_eq!(pcb.footprints.len(), n, "the component stays");
        assert_eq!(st.notice.as_deref(), Some(PAD_DELETE_NOTICE));
        assert_eq!(delete_objects(&mut pcb, &[PcbSel::Pad(0, 0)]), 0);
    }

    #[test]
    fn with_the_pads_chip_off_the_pad_is_passed_over_and_the_footprint_stays() {
        let pcb = board();
        let (x, y) = pad0_centre(&pcb);
        let mut f = [true; 13];
        f[5] = false;
        assert_eq!(candidates(&pcb, &f, x, y), vec![PcbSel::Fp(0), PcbSel::TrackSeg(0, 0), PcbSel::Pour(0)]);
    }

    #[test]
    fn a_diagonal_track_is_not_touched_by_a_band_that_only_its_box_reaches() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 0.0), mm(10.0, 10.0)],
            net: NetId::NONE,
        });
        // The window at x 6..10, y 0..4 lies in the track's box but the track (y = x) passes above it.
        assert!(objects_in_rect(&pcb, pos2(6.0, 0.0), pos2(10.0, 4.0), true).is_empty());
        // The window at x 0..5, y 5..10 is crossed by the track at (5, 5).
        assert_eq!(objects_in_rect(&pcb, pos2(0.0, 5.0), pos2(5.0, 10.0), true), vec![PcbSel::Track(0)]);
        // A window inside the track's box that holds a whole segment end is touched too.
        assert_eq!(objects_in_rect(&pcb, pos2(-1.0, -1.0), pos2(0.5, 0.5), true), vec![PcbSel::Track(0)]);
    }

    #[test]
    fn inside_selection_of_a_track_still_needs_the_whole_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 0.0), mm(10.0, 10.0)],
            net: NetId::NONE,
        });
        assert!(objects_in_rect(&pcb, pos2(-1.0, -1.0), pos2(5.0, 5.0), false).is_empty());
        assert_eq!(objects_in_rect(&pcb, pos2(-1.0, -1.0), pos2(11.0, 11.0), false), vec![PcbSel::Track(0)]);
    }
}

#[cfg(test)]
mod turn_mirror_tests {
    use super::*;
    use crate::units::Nm;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn fp_at(x: f64, y: f64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn track(a: (f64, f64), b: (f64, f64)) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(a.0, a.1), mm(b.0, b.1)],
            net: NetId::NONE,
        }
    }

    fn via(x: f64, y: f64) -> Via {
        Via {
            pos: mm(x, y),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        }
    }

    #[test]
    fn space_turns_a_track_counter_clockwise_on_the_screen() {
        // A track from the left of its centre (10, 0) to the right of it: the start goes down the screen, the end up.
        let mut pcb = Pcb::default();
        pcb.tracks.push(track((0.0, 0.0), (20.0, 0.0)));
        let mut st = PcbState::new();
        select_list(&mut st, vec![PcbSel::Track(0)]);
        assert!(crate::pcb::edit::rotate_selected(&mut pcb, &mut st));
        assert_eq!(pcb.tracks[0].points, vec![mm(10.0, 10.0), mm(10.0, -10.0)]);
    }

    #[test]
    fn a_group_turns_about_its_centre_snapped_to_the_board_grid() {
        let mut pcb = Pcb {
            grid: Nm::from_mm(1.0),
            ..Pcb::default()
        };
        pcb.vias.push(via(10.4, 0.0));
        pcb.vias.push(via(20.4, 0.0));
        let sels = [PcbSel::Via(0), PcbSel::Via(1)];
        // The bounds' centre is (15.4, 0); on the 1 mm grid it is (15, 0).
        assert_eq!(turn_centre(&pcb, &sels), Some(mm(15.0, 0.0)));
        assert!(rotate_all(&mut pcb, &sels, mm(15.0, 0.0), -90.0));
        assert_eq!(pcb.vias[0].pos, mm(15.0, 4.6));
        assert_eq!(pcb.vias[1].pos, mm(15.0, -5.4));
    }

    #[test]
    fn a_lone_hole_and_a_lone_arc_turn() {
        let mut pcb = Pcb::default();
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Round,
            fab: crate::model::HoleFab::default(),
            net: NetId::NONE,
            locked: false,
            pos: mm(10.0, 10.0),
            diameter: Nm::from_mm(3.2),
        });
        let mut st = PcbState::new();
        select_list(&mut st, vec![PcbSel::Hole(0)]);
        assert!(crate::pcb::edit::rotate_selected(&mut pcb, &mut st), "a lone hole takes the turn");
        assert_eq!(pcb.holes[0].pos, mm(10.0, 10.0), "a hole turns about its own point");
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            center: mm(0.0, 0.0),
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.2),
        });
        assert!(rotate_all(&mut pcb, &[PcbSel::Arc(0)], mm(0.0, 0.0), -90.0));
        assert_eq!((pcb.arcs[0].start_deg, pcb.arcs[0].end_deg), (270.0, 0.0));
    }

    #[test]
    fn mirror_x_reflects_tracks_and_vias_and_moves_footprints_too() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp_at(10.0, 10.0));
        pcb.tracks.push(track((20.0, 0.0), (20.0, 30.0)));
        pcb.vias.push(via(20.0, 5.0));
        let sels = [PcbSel::Track(0), PcbSel::Via(0), PcbSel::Fp(0)];
        // Mirror about x = 15: the track and the via move to x = 10; the footprint moves to its mirrored place too.
        assert!(mirror_all(&mut pcb, &sels, mm(15.0, 15.0), MirrorAxis::X));
        assert_eq!(pcb.footprints[0].pos, mm(20.0, 10.0));
        assert_eq!(pcb.tracks[0].points, vec![mm(10.0, 0.0), mm(10.0, 30.0)]);
        assert_eq!(pcb.vias[0].pos, mm(10.0, 5.0));
        // Mirror Y about y = 15 flips the track end to end.
        assert!(mirror_all(&mut pcb, &[PcbSel::Track(0), PcbSel::Via(0)], mm(15.0, 15.0), MirrorAxis::Y));
        assert_eq!(pcb.tracks[0].points, vec![mm(10.0, 30.0), mm(10.0, 0.0)]);
        assert_eq!(pcb.vias[0].pos, mm(10.0, 25.0));
    }

    #[test]
    fn a_slot_hole_mirrors_its_angle_with_its_position() {
        let mut pcb = Pcb::default();
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Slot {
                length: Nm::from_mm(8.0),
                rot_deg: 30.0,
            },
            fab: crate::model::HoleFab::default(),
            net: NetId::NONE,
            locked: false,
            pos: mm(10.0, 0.0),
            diameter: Nm::from_mm(3.2),
        });
        assert!(mirror_all(&mut pcb, &[PcbSel::Hole(0)], mm(0.0, 0.0), MirrorAxis::X));
        assert_eq!(pcb.holes[0].pos, mm(-10.0, 0.0));
        assert!(matches!(pcb.holes[0].shape, crate::model::HoleShape::Slot { rot_deg, .. } if rot_deg == 150.0));
    }

    #[test]
    fn a_mirrored_footprint_moves_to_the_mirror_place_and_turns_to_the_mirrored_angle() {
        let mut pcb = Pcb::default();
        let mut f = fp_at(10.0, 10.0);
        f.rot_deg = 90.0;
        pcb.footprints.push(f);
        // X about x = 15: the position reflects; 90 degrees becomes 180 - 90 = 90 (a vertical part stays vertical).
        assert!(mirror_all(&mut pcb, &[PcbSel::Fp(0)], mm(15.0, 0.0), MirrorAxis::X));
        assert_eq!(pcb.footprints[0].pos, mm(20.0, 10.0));
        assert_eq!(pcb.footprints[0].rot_deg, 90.0);
        // A part turned 30 degrees: X gives 150, Y gives 330 (the stored angle runs clockwise, so Y negates it).
        pcb.footprints[0].rot_deg = 30.0;
        assert!(mirror_all(&mut pcb, &[PcbSel::Fp(0)], mm(0.0, 15.0), MirrorAxis::X));
        assert_eq!(pcb.footprints[0].rot_deg, 150.0);
        assert!(mirror_all(&mut pcb, &[PcbSel::Fp(0)], mm(0.0, 15.0), MirrorAxis::Y));
        assert_eq!(pcb.footprints[0].rot_deg, 210.0);
        assert!(!pcb.footprints[0].bottom, "a mirrored part is not flipped to the other side");
        assert_eq!(pcb.footprints[0].pos, mm(-20.0, 20.0));
    }

    #[test]
    fn a_locked_footprint_stays_put_in_a_group_mirror() {
        let mut pcb = Pcb::default();
        let mut f = fp_at(10.0, 10.0);
        f.locked = true;
        pcb.footprints.push(f);
        pcb.vias.push(via(20.0, 5.0));
        assert!(mirror_all(&mut pcb, &[PcbSel::Fp(0), PcbSel::Via(0)], mm(15.0, 0.0), MirrorAxis::X));
        assert_eq!(pcb.footprints[0].pos, mm(10.0, 10.0));
        assert_eq!(pcb.footprints[0].rot_deg, 0.0);
        assert_eq!(pcb.vias[0].pos, mm(10.0, 5.0));
    }

    #[test]
    fn a_mirrored_arc_keeps_its_sweep_and_swaps_its_ends() {
        let mut pcb = Pcb::default();
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId::NONE,
            center: mm(0.0, 0.0),
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.2),
        });
        assert!(mirror_all(&mut pcb, &[PcbSel::Arc(0)], mm(0.0, 0.0), MirrorAxis::X));
        assert_eq!((pcb.arcs[0].start_deg, pcb.arcs[0].end_deg), (90.0, 180.0));
        // A quarter arc from 90 to 180 degrees (second quadrant) mirrored top-bottom is the third quadrant.
        assert!(mirror_all(&mut pcb, &[PcbSel::Arc(0)], mm(0.0, 0.0), MirrorAxis::Y));
        assert_eq!((pcb.arcs[0].start_deg, pcb.arcs[0].end_deg), (180.0, 270.0));
    }
}
