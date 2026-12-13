//! Names on the copper of the 2D board view, shown when zoomed in: the net name along each track segment, and
//! the schematic pin name of each pad (else its number) inside the pad. The text is light and translucent, is
//! drawn over the copper of its layer, and only where it fits: a segment must hold it, a pad must hold it on both
//! sides, and nothing is drawn under a few pixels or while the view moves. Pin names come from the linked
//! schematic parts, fed by the app into `PinCache` (cached per board edit).

use super::draw2d::{fp_box, track_box, view_box};
use super::geom::{fx, vec_mm};
use super::obj_kind::BoardKind;
use super::props_component::{linked_pins, pin_of_pad, LinkedPin};
use super::PView;
use crate::library::Library;
use crate::lod;
use crate::model::*;
use crate::units::{pt_mm, Nm, Pt};
use eframe::egui::{vec2, Color32, FontId, Painter, Pos2, Rect, Vec2};
use std::collections::HashMap;

/// A pin map of a component as the Properties read it: (footprint name, pin -> pad pairs).
type PinMapOf = (String, Vec<(String, String)>);

/// Colour of the names: white at about 35 % alpha, so the copper stays readable under them.
pub const NAME_COLOUR: Color32 = Color32::from_rgba_premultiplied(89, 89, 89, 89);
/// Shortest name on a track segment, in px (its text height is half the track width).
pub const MIN_TRACK_PX: f32 = 6.0;
/// Smallest pad name, in px: smaller text is not drawn.
pub const MIN_PAD_PX: f32 = 5.0;
/// Clear space (px) kept at both ends of a track name inside its segment.
pub const TRACK_MARGIN_PX: f32 = 2.0;
/// Share of the pad's inner box the name may use (the rest is the margin).
pub const PAD_FILL: f32 = 0.85;
/// Size (px) the text is measured at; widths and heights scale linearly with the font size.
const MEASURE_PX: f32 = 10.0;

/// The pins linked to the pads of each footprint (index = footprint index), with the key they were read for.
#[derive(Clone, Debug, Default)]
pub struct PinCache {
    key: Option<(u64, Option<usize>, usize)>,
    /// Linked pins of footprint `i` (empty when none).
    pub pins: Vec<Vec<LinkedPin>>,
}

/// Reads the pin names of every footprint of board `pcb` from the schematic parts of project `pi`, as the
/// Properties do for the selected footprint (`props_component::part_feed`): the part linked by `sch_uid`, else by
/// designator. Recomputed only when the board edit (`gen`), the project or the number of parts changes.
pub fn refresh_pins(cache: &mut PinCache, ws: &Workspace, pi: Option<usize>, lib: &Library, pcb: &Pcb, gen: u64) {
    let sheets: Vec<&Sheet> = pi
        .and_then(|pi| ws.projects.get(pi))
        .map(|project| {
            project
                .docs
                .iter()
                .filter_map(|d| match &d.kind {
                    DocKind::Sheet(s) => Some(&**s),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let parts: usize = sheets.iter().map(|s| s.parts.len()).sum();
    let key = (gen, pi, parts);
    if cache.key == Some(key) {
        return;
    }
    cache.key = Some(key);
    cache.pins = vec![Vec::new(); pcb.footprints.len()];
    let Some(project) = pi.and_then(|pi| ws.projects.get(pi)) else { return };
    let mut by_uid: HashMap<u64, (&Sheet, &Part)> = HashMap::new();
    let mut by_des: HashMap<&str, (&Sheet, &Part)> = HashMap::new();
    for s in &sheets {
        for p in &s.parts {
            by_uid.entry(p.uid).or_insert((s, p));
            by_des.entry(p.designator.as_str()).or_insert((s, p));
        }
    }
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let hit = (f.sch_uid != 0)
            .then(|| by_uid.get(&f.sch_uid).copied())
            .flatten()
            .or_else(|| by_des.get(f.designator.as_str()).copied());
        let Some((sheet, part)) = hit else { continue };
        let Some(sym) = sheet.symbols.get(&part.symbol) else { continue };
        let lib_c = crate::project::lookup::component(Some(project), lib, &part.component);
        let none: (&[PinMapOf], &[(String, String)]) = (&[], &[]);
        let (pin_maps, default_map) = lib_c.as_ref().map_or(none, |c| (&c.pin_maps[..], &c.pin_map[..]));
        cache.pins[fi] = linked_pins(sym, pin_maps, default_map, &f.footprint);
    }
}

/// The text to show in a pad: its linked pin's name, else its number ("" when neither).
pub fn pad_text(pins: &[LinkedPin], pad: &PadDef) -> String {
    let (name, _) = pin_of_pad(pins, &pad.number);
    if name != "—" {
        name.to_string()
    } else {
        pad.number.clone()
    }
}

/// The angle (degrees, clockwise on the screen) a name is turned to, so that it reads left to right: always in
/// (-90, 90].
pub fn readable_deg(deg: f32) -> f32 {
    let mut d = deg.rem_euclid(360.0);
    if d > 180.0 {
        d -= 360.0;
    }
    if d > 90.0 {
        d -= 180.0;
    } else if d <= -90.0 {
        d += 180.0;
    }
    d
}

/// Text height (px) of a track name on a segment `seg_px` long, or None when it does not fit. The height is half
/// the track width (`width_mm`, at `z` px per mm); `text_w_per_px` is the text width per px of its height.
pub fn track_name_px(width_mm: f32, z: f32, seg_px: f32, text_w_per_px: f32) -> Option<f32> {
    let h = width_mm / 2.0 * z;
    if h < MIN_TRACK_PX || text_w_per_px <= 0.0 {
        return None;
    }
    (text_w_per_px * h + 2.0 * TRACK_MARGIN_PX <= seg_px).then_some(h)
}

/// Font size (px) of a pad name inside a box `long_px` by `short_px` (the box's long side along the name), or
/// None when it is under `MIN_PAD_PX`. `w_per_px` and `h_per_px` are the text's width and height per px of font size.
pub fn pad_name_px(long_px: f32, short_px: f32, w_per_px: f32, h_per_px: f32) -> Option<f32> {
    if w_per_px <= 0.0 || h_per_px <= 0.0 {
        return None;
    }
    let by_w = long_px * PAD_FILL / w_per_px;
    let by_h = short_px * PAD_FILL / h_per_px;
    let px = by_w.min(by_h);
    (px >= MIN_PAD_PX).then_some(px)
}

/// The inner box of a pad as (long side, short side) in mm, with the long side along the pad's own long axis.
/// A round pad gives the square that fits in its circle.
fn pad_box_mm(pad: &PadDef) -> (f32, f32, f32) {
    let w = pad.size[0].mm();
    let h = pad.size[1].mm();
    let (long, short, turn) = if w >= h { (w, h, pad.rot_deg) } else { (h, w, pad.rot_deg + 90.0) };
    if pad.shape == PadShape::Round {
        let side = long * std::f32::consts::FRAC_1_SQRT_2;
        return (side, side, pad.rot_deg);
    }
    (long, short, turn)
}

/// Draws the names that belong to layer `l`: the net names of the tracks on it, and the pad names of the pads on
/// it (the through pads on the multi-layer, the others on their side). Only what is in view, and nothing while
/// the view moves.
pub(super) fn draw_layer(p: &Painter, pv: &PView, pcb: &Pcb, st: &super::PcbState, l: Layer) {
    if lod::moving() || !matches!(l, Layer::Top | Layer::Bottom | Layer::Mid(_) | Layer::MultiLayer) {
        return;
    }
    let view = view_box(pv, p.clip_rect());
    if st.obj_vis[BoardKind::Tracks.idx()] && matches!(l, Layer::Top | Layer::Bottom | Layer::Mid(_)) {
        for t in pcb.tracks.iter().filter(|t| t.layer == l && t.net != NetId::NONE) {
            draw_track_name(p, pv, pcb, t, view);
        }
    }
    if st.obj_vis[BoardKind::Pads.idx()] {
        for (fi, f) in pcb.footprints.iter().enumerate() {
            let Some(def) = pcb.def_of(f) else { continue };
            if !fp_box(f, def).intersects(view) {
                continue;
            }
            let pins = st.copper_pins.pins.get(fi).map_or(&[][..], |v| &v[..]);
            for pad in &def.pads {
                let on = if pad.hole > Nm::ZERO {
                    l == Layer::MultiLayer
                } else {
                    (f.bottom && l == Layer::Bottom) || (!f.bottom && l == Layer::Top)
                };
                if on {
                    draw_pad_name(p, pv, f, pad, pins);
                }
            }
        }
    }
}

/// The name of track `t` on each of its segments that holds it.
fn draw_track_name(p: &Painter, pv: &PView, pcb: &Pcb, t: &Track, view: Rect) {
    if !track_box(t).intersects(view) {
        return;
    }
    let Some(net) = pcb.nets.iter().find(|n| n.id == t.net) else { return };
    let width = t.width.mm();
    for seg in t.points.windows(2) {
        let a = pv.s(pos_mm(seg[0]));
        let b = pv.s(pos_mm(seg[1]));
        let len = (b - a).length();
        let Some(ratio) = text_ratio(p, &net.name) else { continue };
        let Some(h) = track_name_px(width, pv.z(), len, ratio.0) else { continue };
        let deg = readable_deg((b.y - a.y).atan2(b.x - a.x).to_degrees());
        paint_centred(p, (a + (b - a) * 0.5).to_vec2(), deg, &net.name, h);
    }
}

/// The pad name, fitted inside the pad's inner box along its long axis.
fn draw_pad_name(p: &Painter, pv: &PView, f: &Footprint, pad: &PadDef, pins: &[LinkedPin]) {
    let text = pad_text(pins, pad);
    if text.is_empty() {
        return;
    }
    let (long, short, turn) = pad_box_mm(pad);
    let pc = vec_mm(pad.pos);
    let centre = fx(f, pc);
    // The long axis of the pad, in footprint millimetres, mapped to the screen (it follows the part's turn and side).
    let axis = {
        let (s, c) = turn.to_radians().sin_cos();
        vec2(c, s)
    };
    let c0 = pv.s(centre);
    let c1 = pv.s(fx(f, pc + axis * 0.5));
    let dir = c1 - c0;
    let Some(ratio) = text_ratio(p, &text) else { return };
    let scale = pv.z();
    let Some(px) = pad_name_px(long * scale, short * scale, ratio.0, ratio.1) else {
        return;
    };
    let deg = readable_deg(dir.y.atan2(dir.x).to_degrees());
    paint_centred(p, c0.to_vec2(), deg, &text, px);
}

/// Width and height of a text per px of font size, measured once at `MEASURE_PX`. None when it is empty.
fn text_ratio(p: &Painter, text: &str) -> Option<(f32, f32)> {
    if text.is_empty() {
        return None;
    }
    let (g, scale) = lod::layout_ob(p, text, &FontId::proportional(MEASURE_PX), NAME_COLOUR, f32::INFINITY);
    let size = g.size() * scale;
    Some((size.x / MEASURE_PX, size.y / MEASURE_PX))
}

/// Paints `text` of font size `px`, centred on `centre` and turned `deg` clockwise on the screen.
fn paint_centred(p: &Painter, centre: Vec2, deg: f32, text: &str, px: f32) {
    let (g, scale) = lod::layout_ob(p, text, &FontId::proportional(px), NAME_COLOUR, f32::INFINITY);
    let size = g.size() * scale;
    let (sn, cs) = deg.to_radians().sin_cos();
    let half = size * 0.5;
    // The box turns about its centre: the top-left corner sits at the centre less the turned half size.
    let top_left = centre - vec2(half.x * cs - half.y * sn, half.x * sn + half.y * cs);
    lod::paint_turned(p, Pos2::new(top_left.x, top_left.y), &g, scale, deg.to_radians());
}

/// A board point in millimetres as a screen-space position input (the view maps it).
fn pos_mm(pt: Pt) -> Pos2 {
    let [x, y] = pt_mm(pt);
    Pos2::new(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_name_is_half_the_track_width_and_only_when_it_fits_the_segment() {
        // 0.4 mm track at 40 px/mm: 0.2 mm text = 8 px high. A name 4 px per px of height is 32 px wide.
        assert_eq!(track_name_px(0.4, 40.0, 100.0, 4.0), Some(8.0), "height = width / 2, fits in 100 px");
        assert_eq!(track_name_px(0.4, 40.0, 30.0, 4.0), None, "too long for the segment (32 px + margins)");
        assert_eq!(track_name_px(0.4, 40.0, 36.0, 4.0), Some(8.0), "fits with the margins: 32 + 2 * 2 <= 36");
        // Under 6 px on screen it is not drawn.
        assert_eq!(track_name_px(0.2, 40.0, 1000.0, 4.0), None, "0.1 mm = 4 px high");
        assert_eq!(track_name_px(0.3, 40.0, 1000.0, 4.0), Some(6.0), "at 6 px on screen it is drawn");
    }

    #[test]
    fn a_track_name_is_readable_whichever_way_the_segment_runs() {
        assert_eq!(readable_deg(0.0), 0.0);
        assert_eq!(readable_deg(90.0), 90.0, "straight down the screen stays as it is");
        assert_eq!(readable_deg(180.0), 0.0, "a segment running left is read from its other end");
        assert_eq!(readable_deg(-100.0), 80.0);
        assert_eq!(readable_deg(-90.0), 90.0);
        assert_eq!(readable_deg(270.0), 90.0);
        for d in (-720..=720).map(|k| k as f32 * 0.5) {
            let r = readable_deg(d);
            assert!(r > -90.0 && r <= 90.0, "{d} -> {r}");
        }
    }

    #[test]
    fn a_pad_name_fits_both_sides_of_the_pad_and_is_skipped_under_five_px() {
        // A 200 px long, 100 px short pad; a text 6 px wide and 1 px high per px of font size.
        let px = pad_name_px(200.0, 100.0, 6.0, 1.2).expect("fits");
        assert!(px * 6.0 <= 200.0 * PAD_FILL + 1e-3, "the width fits the long side");
        assert!(px * 1.2 <= 100.0 * PAD_FILL + 1e-3, "the height fits the short side");
        assert!((px - (200.0 * PAD_FILL / 6.0)).abs() < 1e-3, "the long side limits it here");
        // A long pad only 6 px short: the height limit (6 * 0.85 / 1.2 ~ 4.25 px) is under 5 px, so no name.
        assert_eq!(pad_name_px(400.0, 6.0, 6.0, 1.2), None);
        // The short side limits a long, narrow pad.
        let short_limited = pad_name_px(400.0, 20.0, 6.0, 1.2).expect("fits");
        assert!((short_limited - (20.0 * PAD_FILL / 1.2)).abs() < 1e-3);
    }

    #[test]
    fn a_pad_name_is_the_linked_pin_name_else_the_pad_number() {
        let pad = PadDef {
            number: "7".into(),
            ..PadDef::default()
        };
        let pins = vec![LinkedPin {
            pad: "7".into(),
            name: "VCC".into(),
            etype: "Power".into(),
        }];
        assert_eq!(pad_text(&pins, &pad), "VCC");
        assert_eq!(pad_text(&[], &pad), "7", "no linked pin: the number");
        let unnamed = vec![LinkedPin {
            pad: "7".into(),
            name: String::new(),
            etype: String::new(),
        }];
        assert_eq!(pad_text(&unnamed, &pad), "7", "an unnamed pin: the number");
    }

    #[test]
    fn a_round_pad_uses_the_square_inside_its_circle() {
        let pad = PadDef {
            shape: PadShape::Round,
            size: [Nm::from_mm(2.0), Nm::from_mm(2.0)],
            ..PadDef::default()
        };
        let (long, short, _) = pad_box_mm(&pad);
        assert!((long - 2.0 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert_eq!(long, short);
    }
}
