//! Look and anchor of the board texts (format 17): the Properties rows of a text's style, the footprint
//! designator as a text of its own (selected, dragged and styled apart from the part), and the helpers the
//! 2D view, the 3D view and the outputs share.
//!
//! A text without a style is drawn as before: a string centred on its point, a designator centred on the
//! top edge of its part. A style gives the 3 x 3 anchor, colour, height (designators), font and style.

use super::geom::{fp_bbox_with, fx, vec_mm};
use super::PcbSel;
use crate::model::*;
use crate::sheet_geom::text_style::{text_lines, LINE_PITCH};
use crate::sheet_geom::{p2, rot_deg_v};
use crate::units::{pt_from_mm_f32, pt_mm, Pt};
use ecolor::Color32;
use emath::{pos2, Pos2, Rect};

/// Anchor of a board string without a style: centred on its point.
pub const TEXT_ANCHOR: (TbAlign, TbVAlign) = (TbAlign::Center, TbVAlign::Middle);
/// Anchor of a designator without a style: centred, its bottom edge on the point above the part.
pub const DESIGNATOR_ANCHOR: (TbAlign, TbVAlign) = (TbAlign::Center, TbVAlign::Bottom);
/// Height (mm) of a designator without a style.
pub const DESIGNATOR_HEIGHT_MM: f32 = 1.2;
/// Gap (mm) between the top edge of the part and the default point of its designator.
pub const DESIGNATOR_GAP_MM: f32 = 0.3;
/// Slant of italic text: the horizontal shift per unit of height above the middle.
pub const ITALIC_SKEW: f32 = 0.2;
/// Font name of the monospace face in `TextStyle::font`.
pub const MONO: &str = "Mono";

/// Colour of a text: the style's colour, or the layer's colour.
pub fn colour_of(style: Option<&TextStyle>, layer: Color32) -> Color32 {
    style
        .and_then(|s| s.color)
        .map_or(layer, |c| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]))
}

/// Glyph slant of a text: `ITALIC_SKEW` for italic, 0 otherwise.
pub fn skew_of(style: Option<&TextStyle>) -> f32 {
    if style.is_some_and(|s| s.italic) {
        ITALIC_SKEW
    } else {
        0.0
    }
}

/// Box (mm, y down) of a text `h` high whose anchor point is `at`. The width is the editor's estimate: the
/// widest line; a text of several lines is one line per 1.2 heights.
pub fn text_rect_mm(at: Pos2, text: &str, h: f32, anchor: (TbAlign, TbVAlign)) -> Rect {
    let lines = text_lines(text);
    let w = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * h as f64 * 0.62;
    let (lo, hi) = anchored_box([at.x as f64, at.y as f64], w, lines.len() as f64 * h as f64 * LINE_PITCH as f64, anchor);
    Rect::from_min_max(pos2(lo[0] as f32, lo[1] as f32), pos2(hi[0] as f32, hi[1] as f32))
}

/// Box of a board string, in mm: the bounding box of its turned corners.
pub fn string_rect(t: &PcbText) -> Rect {
    Rect::from_points(&string_corners(t))
}

/// The four corners of a board string's box (mm, in order around the box), turned with the string about its anchor.
pub fn string_corners(t: &PcbText) -> [Pos2; 4] {
    let at = p2(pt_mm(t.pos));
    turned_corners(
        text_rect_mm(at, &t.text, t.height.mm(), resolve_anchor(t.style.as_ref(), TEXT_ANCHOR)),
        at,
        t.rot_deg,
    )
}

/// The corners of the upright box `r` (top-left, top-right, bottom-right, bottom-left) turned `deg` about `at`.
pub fn turned_corners(r: Rect, at: Pos2, deg: f32) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].map(|q| if deg.rem_euclid(360.0) == 0.0 { q } else { at + rot_deg_v(q - at, deg) })
}

// ---------------------------------------------------------------- designators

/// The look of the designator of a placed footprint: its own style when it has one; otherwise the style of the
/// definition's designator text (a text that is `.Designator` alone, see `FootprintDef::designator_text`), with
/// that text's height when the style sets no size. None when neither has a style.
pub fn designator_style_fp(fp: &Footprint, def: &FootprintDef) -> Option<TextStyle> {
    let dt = def.designator_text();
    let mut style = match (fp.designator_style.clone(), dt) {
        (Some(s), _) => Some(s),
        (None, Some(t)) => Some(t.style.clone().unwrap_or(TextStyle {
            align: TbAlign::Center,
            valign: TbVAlign::Middle,
            ..TextStyle::default()
        })),
        (None, None) => None,
    };
    if let (Some(s), Some(t)) = (style.as_mut(), dt) {
        s.size.get_or_insert(t.height.mm());
    }
    style
}

/// Height (mm) of the designator of `fp`, as `designator_style_fp` gives it.
pub fn designator_height(fp: &Footprint, def: &FootprintDef) -> f32 {
    designator_style_fp(fp, def).and_then(|s| s.size).unwrap_or(DESIGNATOR_HEIGHT_MM)
}

/// The anchor point of designator `i` in board millimetres: its offset from the footprint's origin
/// (turned with the part), or the default point above the part.
pub fn designator_anchor(pcb: &Pcb, i: usize) -> Option<Pos2> {
    let f = pcb.footprints.get(i)?;
    let def = pcb.def_of(f)?;
    Some(designator_anchor_fp(f, def))
}

/// `designator_anchor` of a footprint and its definition (for the drawing, which has both at hand). Without an
/// offset of its own, the designator sits on the designator text of the definition, or above the part.
pub fn designator_anchor_fp(f: &Footprint, def: &FootprintDef) -> Pos2 {
    match (f.designator_offset, def.designator_text()) {
        (Some(o), _) => fx(f, vec_mm(o)),
        (None, Some(t)) => fx(f, vec_mm(t.pos)),
        (None, None) => {
            let bb = fp_bbox_with(f, def);
            pos2(bb.center().x, bb.min.y - DESIGNATOR_GAP_MM)
        }
    }
}

/// One footprint designator as every view and output places it: the 2D view draws it with the font, the 3D
/// view and the Gerber silk extrude or plot its strokes (`designator_strokes_mm`). All of them read it here,
/// so the anchor, height, anchor point, turn and side cannot drift apart.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignatorPlate {
    pub text: String,
    /// The anchor point, board millimetres (y down).
    pub at: Pos2,
    /// Height of the text in millimetres.
    pub height: f32,
    /// The 3 x 3 anchor the text hangs from `at` by (resolved against the style).
    pub anchor: (TbAlign, TbVAlign),
    /// The turn of the text in degrees, board sense (clockwise on screen). It is the designator's own turn: the
    /// footprint's turn does not turn its text.
    pub rot_deg: f32,
    /// The style (font, colour, slant, weight), when the designator has one or takes one from its definition.
    pub style: Option<TextStyle>,
    /// A bottom part. Its strokes are mirrored, as they read on the bottom silk.
    pub bottom: bool,
}

/// The plate of footprint `fp`'s designator; None when the designator is empty or its definition hides it from
/// the overlay (`Footprint::designator_shown` off; a definition that hides it: the 3D-style view then writes it on
/// the body).
pub fn designator_plate(fp: &Footprint, def: &FootprintDef) -> Option<DesignatorPlate> {
    if fp.designator.is_empty() || !fp.designator_shown(def) {
        return None;
    }
    let style = designator_style_fp(fp, def);
    let anchor = resolve_anchor(style.as_ref(), DESIGNATOR_ANCHOR);
    Some(DesignatorPlate {
        text: fp.designator.clone(),
        at: designator_anchor_fp(fp, def),
        height: designator_height(fp, def),
        anchor,
        rot_deg: fp.designator_rot,
        style,
        bottom: fp.bottom,
    })
}

/// The strokes of a designator plate in board millimetres (y down): the stroke font set on the anchor, turned by
/// the plate's turn about the anchor, and mirrored about it for a bottom part. The 3D view lifts these points to
/// its plane; the Gerber silk writes them as they are.
pub fn designator_strokes_mm(d: &DesignatorPlate) -> Vec<Vec<[f64; 2]>> {
    use crate::output::gerber::{anchor_fraction, style_skew};
    use crate::output::stroke_font;
    // The font works in the output frame (y up): the board's y is flipped first, about the anchor.
    let (ax, ay) = (d.at.x as f64, -(d.at.y as f64));
    // A board turn of +a is a turn of -a in the y-up frame.
    let (sin, cos) = (-(d.rot_deg as f64)).to_radians().sin_cos();
    let mirror = if d.bottom { -1.0 } else { 1.0 };
    stroke_font::text_block_strokes(&d.text, d.height as f64, [ax, ay], anchor_fraction(d.anchor), style_skew(d.style.as_ref()), 0.0)
        .into_iter()
        .map(|line| {
            line.into_iter()
                .map(|p| {
                    let dx = mirror * (p[0] - ax);
                    let dy = p[1] - ay;
                    [ax + dx * cos - dy * sin, -(ay + dx * sin + dy * cos)]
                })
                .collect()
        })
        .collect()
}

/// Box of designator `i` in board millimetres; None when it has no text or no definition.
pub fn designator_rect(pcb: &Pcb, i: usize) -> Option<Rect> {
    let f = pcb.footprints.get(i)?;
    if f.designator.is_empty() {
        return None;
    }
    let def = pcb.def_of(f)?;
    let at = designator_anchor_fp(f, def);
    let style = designator_style_fp(f, def);
    let r = text_rect_mm(at, &f.designator, designator_height(f, def), resolve_anchor(style.as_ref(), DESIGNATOR_ANCHOR));
    // A turned designator: the box of its turned corners (about the anchor).
    Some(Rect::from_points(&turned_corners(r, at, f.designator_rot)))
}

/// The four turned corners of designator `i`'s box (mm), for its selection box and its size handle.
pub fn designator_corners(pcb: &Pcb, i: usize) -> Option<[Pos2; 4]> {
    let f = pcb.footprints.get(i)?;
    if f.designator.is_empty() {
        return None;
    }
    let def = pcb.def_of(f)?;
    let at = designator_anchor_fp(f, def);
    let style = designator_style_fp(f, def);
    let r = text_rect_mm(at, &f.designator, designator_height(f, def), resolve_anchor(style.as_ref(), DESIGNATOR_ANCHOR));
    Some(turned_corners(r, at, f.designator_rot))
}

/// Puts the anchor of designator `i` at `world` (board mm), as an offset from its footprint. Returns
/// true when the offset changed.
pub fn set_designator_anchor(pcb: &mut Pcb, i: usize, world: Pos2) -> bool {
    let Some(f) = pcb.footprints.get(i) else { return false };
    let rel = world.to_vec2() - vec_mm(f.pos);
    let mut local = rot_deg_v(rel, -f.rot_deg);
    if f.bottom {
        local.x = -local.x;
    }
    let new = Some(pt_from_mm_f32([local.x, local.y]));
    let f = &mut pcb.footprints[i];
    if f.designator_offset == new {
        return false;
    }
    f.designator_offset = new;
    true
}

/// Drag of the Select tool: `npt` is where the designator's anchor should go (board nanometres).
pub fn drag_designator(pcb: &mut Pcb, i: usize, npt: Pt) -> bool {
    let p = pt_mm(npt);
    set_designator_anchor(pcb, i, pos2(p[0], p[1]))
}

/// The Select tool's drag of a selected object: true when `sel` is a designator and it moved.
pub fn drag_sel(pcb: &mut Pcb, sel: PcbSel, npt: Pt) -> bool {
    match sel {
        PcbSel::FpDesignator(i) => drag_designator(pcb, i, npt),
        _ => false,
    }
}

/// Moves designator `i` by `d` (board nanometres), its anchor with it.
pub fn shift_designator(pcb: &mut Pcb, i: usize, d: Pt) {
    if let Some(a) = designator_anchor(pcb, i) {
        set_designator_anchor(pcb, i, a + vec_mm(d));
    }
}

/// The designator under `w` (board mm, within `tol`), last footprint first. Designators of the other
/// side are left out in the 3D view, as their parts are.
pub fn designator_hits(pcb: &Pcb, w: Pos2, tol: f32, view3d: bool, flip: bool) -> Vec<usize> {
    (0..pcb.footprints.len())
        .rev()
        .filter(|&i| {
            let f = &pcb.footprints[i];
            if view3d && f.bottom != flip {
                return false;
            }
            designator_rect(pcb, i).is_some_and(|r| r.expand(tol).contains(w))
        })
        .collect()
}

// ---------------------------------------------------------------- size handle

/// The box corners (mm), anchor point (mm) and height (mm) of a selected string or designator, for its size handle.
pub fn text_frame(pcb: &Pcb, s: PcbSel) -> Option<([Pos2; 4], Pos2, f32)> {
    match s {
        PcbSel::Text(i) => pcb.texts.get(i).map(|t| (string_corners(t), p2(pt_mm(t.pos)), t.height.mm())),
        PcbSel::FpDesignator(i) => {
            let f = pcb.footprints.get(i)?;
            let def = pcb.def_of(f)?;
            Some((designator_corners(pcb, i)?, designator_anchor(pcb, i)?, designator_height(f, def)))
        }
        _ => None,
    }
}

/// Sets the height (mm) of a string or designator. True when it changed.
pub fn set_text_height(pcb: &mut Pcb, s: PcbSel, h: f32) -> bool {
    match s {
        PcbSel::Text(i) => {
            let Some(t) = pcb.texts.get_mut(i) else { return false };
            let n = crate::units::Nm::from_mm_f32(h);
            std::mem::replace(&mut t.height, n) != n
        }
        PcbSel::FpDesignator(i) => {
            let Some(f) = pcb.footprints.get_mut(i) else { return false };
            let s = f.designator_style.get_or_insert_with(|| TextStyle {
                align: DESIGNATOR_ANCHOR.0,
                valign: DESIGNATOR_ANCHOR.1,
                ..TextStyle::default()
            });
            s.size.replace(h) != Some(h)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- style of a selected text

/// The style slot of a text or designator (None for other objects).
pub fn style_slot(pcb: &mut Pcb, s: PcbSel) -> Option<&mut Option<TextStyle>> {
    match s {
        PcbSel::Text(i) => pcb.texts.get_mut(i).map(|t| &mut t.style),
        PcbSel::FpDesignator(i) => pcb.footprints.get_mut(i).map(|f| &mut f.designator_style),
        _ => None,
    }
}

/// The style of a text or designator (None for other objects, Some(None) for one without a style).
pub fn style_of(pcb: &Pcb, s: PcbSel) -> Option<Option<TextStyle>> {
    match s {
        PcbSel::Text(i) => pcb.texts.get(i).map(|t| t.style.clone()),
        PcbSel::FpDesignator(i) => pcb.footprints.get(i).map(|f| f.designator_style.clone()),
        _ => None,
    }
}

/// The anchor a text or designator has without a style.
pub fn default_anchor(s: PcbSel) -> (TbAlign, TbVAlign) {
    match s {
        PcbSel::FpDesignator(_) => DESIGNATOR_ANCHOR,
        _ => TEXT_ANCHOR,
    }
}
