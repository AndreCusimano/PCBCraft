//! Which texts of a placed component are drawn on the sheet (and in the plots): the designator unless
//! `hide_designator`, the comment unless `hide_comment`, then the value of each parameter listed in
//! `shown_params`, one per line under the comment (value only, in the comment's size).

use super::geom::{p2, rot_v, world_bbox};
use super::text_style::{sheet_box, size_or};
use crate::model::{Part, PartType, PowerStyle, Sheet, SymGraphic, SymbolDef, TbAlign, TbVAlign, TextAlign, TextStyle};
use emath::{vec2, Pos2, Rect, Vec2};

/// The designator text to draw, if it is visible (a part of a multi-part component: "U1_B", see `multipart`).
pub fn designator_text(part: &Part) -> Option<String> {
    (!part.hide_designator).then(|| super::multipart::designator_label(part))
}

/// The lines drawn in a column under the body: the comment (if visible), then the shown parameters.
pub fn comment_lines(part: &Part) -> Vec<&str> {
    let mut out = Vec::new();
    if !part.hide_comment {
        out.push(part.value.as_str());
    }
    for name in &part.shown_params {
        if let Some((_, v)) = part.params.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            out.push(v.as_str());
        }
    }
    out
}

/// Whether parameter `name` is drawn.
pub fn param_shown(part: &Part, name: &str) -> bool {
    param_shown_in(&part.shown_params, name)
}

/// Whether `name` is one of the `shown` names (case ignored).
pub fn param_shown_in(shown: &[String], name: &str) -> bool {
    shown.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Turns the drawing of parameter `name` on or off.
pub fn set_param_shown(part: &mut Part, name: &str, on: bool) {
    part.shown_params.retain(|n| !n.eq_ignore_ascii_case(name));
    if on {
        part.shown_params.push(name.to_string());
    }
}

/// The two strokes of the red cross drawn over a component whose Type (in the active variant, see Sheet::bom_type_of)
/// ) is Do Not Place or Not in BOM, from the corners of its body box (sheet units);
/// empty for a Standard component.
pub fn cross_segments(ty: PartType, min: [f32; 2], max: [f32; 2]) -> Vec<([f32; 2], [f32; 2])> {
    if !ty.crossed() {
        return vec![];
    }
    vec![(min, max), ([min[0], max[1]], [max[0], min[1]])]
}

/// Colour of the cross (sheet and plots).
pub const CROSS_RGB: [u8; 3] = [0xe0, 0x20, 0x20];

/// Distance between the lines of the comment column, in sheet units (8-unit text).
pub const LINE_STEP: f32 = 9.5;

/// The two texts of a part that can be selected, moved and styled on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartTextKind {
    Designator,
    Comment,
}

/// Where a part text is anchored by default: a point (sheet units) and the alignment that places the text on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: [f32; 2],
    pub align: (TbAlign, TbVAlign),
}

/// The default spots of the designator and of the comment column of a part at `pos` and `rot`, with `pins`
/// pins and body `min..max` (sheet units). These are the places the sheet has always drawn them.
pub fn default_spots(pins: usize, pos: [f32; 2], rot: u8, min: [f32; 2], max: [f32; 2]) -> (Spot, Spot) {
    if pins > 2 {
        (
            Spot {
                at: [min[0] + 10.0, min[1] - 1.0],
                align: (TbAlign::Left, TbVAlign::Bottom),
            },
            Spot {
                at: [min[0] + 10.0, max[1] + 1.0],
                align: (TbAlign::Left, TbVAlign::Top),
            },
        )
    } else if rot.is_multiple_of(2) {
        (
            Spot {
                at: [pos[0], min[1] - 1.0],
                align: (TbAlign::Center, TbVAlign::Bottom),
            },
            Spot {
                at: [pos[0], max[1] + 1.0],
                align: (TbAlign::Center, TbVAlign::Top),
            },
        )
    } else {
        (
            Spot {
                at: [max[0] + 2.0, pos[1] - 1.0],
                align: (TbAlign::Left, TbVAlign::Bottom),
            },
            Spot {
                at: [max[0] + 2.0, pos[1] + 1.0],
                align: (TbAlign::Left, TbVAlign::Top),
            },
        )
    }
}

/// The default spots of the designator and the comment of `part` (`pins` pins, world box `min`-`max`): a test point's
/// (`test_point_spots`), else the usual ones (`default_spots`). The sheet, its text handles and the plots use this.
pub fn spots_of(part: &Part, pins: usize, min: [f32; 2], max: [f32; 2]) -> (Spot, Spot) {
    if part.symbol == crate::model::test_point::TEST_POINT {
        test_point_spots(min, max)
    } else {
        default_spots(pins, part.pos, part.rot, min, max)
    }
}

/// The designator and the net name of a test point: beside its body on the right, the designator above the
/// middle and the net name under it, so a wire coming to the pin from below or from the side stays clear.
pub fn test_point_spots(min: [f32; 2], max: [f32; 2]) -> (Spot, Spot) {
    let mid = (min[1] + max[1]) / 2.0;
    (
        Spot {
            at: [max[0] + 4.0, mid - 1.0],
            align: (TbAlign::Left, TbVAlign::Bottom),
        },
        Spot {
            at: [max[0] + 4.0, mid + 1.0],
            align: (TbAlign::Left, TbVAlign::Top),
        },
    )
}

/// One place where a power port draws its net name: the point (sheet units, turned with the symbol), the anchor
/// the sheet always drew it with there, and the size the symbol gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NameSpot {
    pub at: [f32; 2],
    pub legacy: (TbAlign, TbVAlign),
    pub size: f32,
    /// Quarter turns of the text (the text's own turn).
    pub rot: u8,
    /// The name is kept upright at its point (`SymGraphic::Text::upright`): `at` is its fixed point, and the name is
    /// drawn centred on it (`UPRIGHT_ANCHOR`), whatever look the part gives it.
    pub upright: bool,
}

/// The anchor of a text kept upright at its point: centred on the fixed point.
pub const UPRIGHT_ANCHOR: (TbAlign, TbVAlign) = (TbAlign::Center, TbVAlign::Middle);

/// The fixed point of a symbol text kept upright at its point, in the symbol's own frame: the centre of the text's box
/// as the symbol canvas draws it at rotation 0 (anchored at `pos` by `align` / `style`, turned by its own `rot`).
/// `shown` is the text as drawn ({value} replaced); its box is the sheet's estimate (`text_style::text_size`), so a
/// text anchored at its centre (as the Properties option leaves it) has exactly `pos` as its fixed point.
pub fn upright_point(pos: [f32; 2], shown: &str, size: f32, align: crate::model::TextAlign, style: Option<&TextStyle>, rot: u8) -> [f32; 2] {
    let (h, v) = crate::model::text_anchor(align, style);
    if (h, v) == UPRIGHT_ANCHOR || shown.is_empty() {
        return pos;
    }
    let s = super::text_style::text_size(shown, size);
    let off = super::text_style::turn(vec2(s.x / 2.0, s.y / 2.0) - super::text_style::anchor_offset(h, v, s.x, s.y), rot);
    [pos[0] + off.x, pos[1] + off.y]
}

/// The fixed point of an upright text on the sheet: `local` (from `upright_point`) mirrored by `flip`, then turned by
/// `rot` about the symbol's origin, which sits at `pos`. The same transform as the symbol's shapes.
pub fn upright_on_sheet(local: [f32; 2], pos: [f32; 2], rot: u8, flip: [f32; 2]) -> [f32; 2] {
    let w = p2(pos) + rot_v(vec2(local[0] * flip[0], local[1] * flip[1]), rot);
    [w.x, w.y]
}

/// The text height of a power port's net name: the same for every style (the height of the bar's name), unless the
/// part has its own look with a size (`draw::draw_power_port`).
pub const POWER_NAME_SIZE: f32 = 8.0;

/// The place of the net name of a ground or power symbol: always horizontal, on the side its body points to, just past
/// the far end of the body (1 unit clear of it, half the gap of the first version). The body side is worked out at
/// rotation 0 from the symbol's box (a ground symbol hangs below its point, a bar or arrow stands above it) and then
/// turned with the symbol. The anchor is the name's box side that faces the symbol: top centre below, bottom centre
/// above, left middle on the right, right middle on the left. One spot; `None` for other symbols.
pub fn power_name_place(def: &SymbolDef, pos: [f32; 2], rot: u8) -> Option<NameSpot> {
    if !matches!(def.power, Some(PowerStyle::Ground | PowerStyle::Power)) {
        return None;
    }
    let [[x0, y0], [x1, y1]] = def.bbox;
    // The body's side and how far it reaches from the point, at rotation 0.
    let (side, reach) = if y0 >= 0.0 {
        ((0.0, 1.0), y1)
    } else if y1 <= 0.0 {
        ((0.0, -1.0), -y0)
    } else if x0 >= 0.0 {
        ((1.0, 0.0), x1)
    } else {
        ((-1.0, 0.0), -x0)
    };
    let d = rot_v(vec2(side.0, side.1), rot);
    let far = reach + POWER_NAME_GAP;
    let (at, legacy) = match (d.x.round() as i32, d.y.round() as i32) {
        (0, 1) => (vec2(0.0, far), (TbAlign::Center, TbVAlign::Top)),
        (0, -1) => (vec2(0.0, -far), (TbAlign::Center, TbVAlign::Bottom)),
        (1, _) => (vec2(far, 0.0), (TbAlign::Left, TbVAlign::Middle)),
        _ => (vec2(-far, 0.0), (TbAlign::Right, TbVAlign::Middle)),
    };
    let p = p2(pos) + at;
    Some(NameSpot {
        at: [p.x, p.y],
        legacy,
        size: POWER_NAME_SIZE,
        rot: 0,
        upright: false,
    })
}

/// The clear space between the far end of a power port's body and its net name, in sheet units.
pub const POWER_NAME_GAP: f32 = 1.0;

#[cfg(test)]
mod power_name_tests {
    use super::*;
    use crate::model::SymbolDef;

    fn symbol(name: &str) -> SymbolDef {
        crate::model::builtin_symbol(name).expect("a builtin power symbol")
    }

    /// The side and anchor of the name of `name` at quarter turn `rot`.
    fn place(name: &str, rot: u8) -> NameSpot {
        power_name_place(&symbol(name), [100.0, 100.0], rot).expect("a ground or power name")
    }

    #[test]
    fn a_ground_name_follows_its_body_through_the_four_rotations() {
        // A ground port as the first versions kept it in sheets: no name text, the box of its bars only.
        let mut def = symbol("Ground Port");
        def.graphics.retain(|g| !matches!(g, SymGraphic::Text { .. }));
        def.bbox = [[-10.0, 0.0], [10.0, 17.0]];
        let place = |rot: u8| power_name_place(&def, [100.0, 100.0], rot).expect("a ground name");
        // The ground symbol hangs below its point at rotation 0: the name is below, top centre.
        let s0 = place(0);
        assert_eq!((s0.at, s0.legacy), ([100.0, 118.0], (TbAlign::Center, TbVAlign::Top)));
        // Turned a half turn the body points up: the name is above, bottom centre.
        let s2 = place(2);
        assert_eq!((s2.at, s2.legacy), ([100.0, 82.0], (TbAlign::Center, TbVAlign::Bottom)));
        // A quarter turn puts the body on the left of the point (see the turn convention of `rot_v`): the name is
        // on the left, right middle; three quarters puts it on the right, left middle.
        let s1 = place(1);
        assert_eq!((s1.at, s1.legacy), ([82.0, 100.0], (TbAlign::Right, TbVAlign::Middle)));
        let s3 = place(3);
        assert_eq!((s3.at, s3.legacy), ([118.0, 100.0], (TbAlign::Left, TbVAlign::Middle)));
        // The built-in's own name text (19 under the point) is where `power_name_spots` puts it, turned the same way.
        let b = symbol("Ground Port");
        assert_eq!(power_name_spots(&b, [100.0, 100.0], 0)[0].at, [100.0, 119.0]);
        assert_eq!(power_name_spots(&b, [100.0, 100.0], 2)[0].legacy, (TbAlign::Center, TbVAlign::Bottom));
    }

    #[test]
    fn a_bar_stands_above_its_point_so_its_name_is_above_at_rotation_zero() {
        let s0 = place("Power Port", 0);
        assert_eq!((s0.at, s0.legacy), ([100.0, 79.0], (TbAlign::Center, TbVAlign::Bottom)));
        assert_eq!(s0.rot, 0, "always horizontal");
        assert_eq!(s0.size, POWER_NAME_SIZE, "one height for every style");
        assert_eq!(place("Power Port", 2).legacy, (TbAlign::Center, TbVAlign::Top));
        // A bar turned a quarter points right: its name is on the right, left middle.
        assert_eq!(place("Power Port", 1).legacy, (TbAlign::Left, TbVAlign::Middle));
        assert_eq!(place("Power Port", 3).legacy, (TbAlign::Right, TbVAlign::Middle));
    }

    #[test]
    fn other_symbols_have_no_such_place() {
        let resistor = crate::model::builtin_symbol("Resistor").expect("a builtin resistor");
        assert!(power_name_place(&resistor, [0.0, 0.0], 0).is_none());
    }
}

/// The places a power port of `def` at `pos` and `rot` draws its net name. The name is the symbol's own `{value}`
/// text (moved and sized in the Power Port Symbols editor): its point turns with the symbol, the name stays
/// horizontal, and once turned it is anchored on the side that faces the symbol (as `power_name_place`). A ground or
/// power symbol with no `{value}` text (the first versions of the built-ins, kept in older sheets) gets the automatic
/// place of `power_name_place`.
pub fn power_name_spots(def: &SymbolDef, pos: [f32; 2], rot: u8) -> Vec<NameSpot> {
    let mut out = vec![];
    for g in &def.graphics {
        let SymGraphic::Text {
            pos: tp,
            text,
            size,
            align,
            style,
            rot: trot,
            upright,
            ..
        } = g
        else {
            continue;
        };
        if !text.contains("{value}") {
            continue;
        }
        if *upright {
            // Kept upright at its point: the centre of its box (with the symbol's default net) turns with the port.
            let local = upright_point(*tp, &text.replace("{value}", &def.default_value), *size, *align, style.as_ref(), *trot);
            let at = upright_on_sheet(local, pos, rot, [1.0, 1.0]);
            out.push(NameSpot {
                at,
                legacy: UPRIGHT_ANCHOR,
                size: *size,
                rot: 0,
                upright: true,
            });
            continue;
        }
        let off = rot_v(vec2(tp[0], tp[1]), rot);
        let at = p2(pos) + off;
        let rail = matches!(def.power, Some(PowerStyle::Ground | PowerStyle::Power));
        let legacy = if rot.is_multiple_of(4) || !rail {
            crate::model::text_anchor(*align, style.as_ref())
        } else {
            facing_anchor(off).unwrap_or_else(|| crate::model::text_anchor(*align, style.as_ref()))
        };
        out.push(NameSpot {
            at: [at.x, at.y],
            legacy,
            size: *size,
            rot: if rail { 0 } else { *trot },
            upright: false,
        });
    }
    if out.is_empty() {
        out.extend(power_name_place(def, pos, rot));
    }
    out
}

/// The anchor of a name whose point lies `off` from the port's point: the side of the name's box that faces the
/// port (top centre below it, bottom centre above, left middle on the right, right middle on the left). None at the
/// port's point itself.
pub fn facing_anchor(off: Vec2) -> Option<(TbAlign, TbVAlign)> {
    if off.length() < 1e-3 {
        return None;
    }
    Some(if off.y.abs() >= off.x.abs() {
        if off.y > 0.0 {
            (TbAlign::Center, TbVAlign::Top)
        } else {
            (TbAlign::Center, TbVAlign::Bottom)
        }
    } else if off.x > 0.0 {
        (TbAlign::Left, TbVAlign::Middle)
    } else {
        (TbAlign::Right, TbVAlign::Middle)
    })
}

/// The `{value}` text a ground or power symbol shows its net name with, where `power_name_place` puts the name at
/// rotation 0: the editor adds it to a symbol that has none, so the name can be moved and sized like any text.
pub fn default_name_text(def: &SymbolDef) -> Option<SymGraphic> {
    let spot = power_name_place(def, [0.0, 0.0], 0)?;
    let style = TextStyle {
        align: spot.legacy.0,
        valign: spot.legacy.1,
        ..TextStyle::default()
    };
    Some(SymGraphic::Text {
        pos: spot.at,
        text: "{value}".into(),
        size: spot.size,
        align: TextAlign::CenterCenter,
        style: Some(style),
        part: 0,
        rot: 0,
        upright: false,
    })
}

/// The default spot of a part text of part `i`. None for a missing part, or a power symbol (no designator
/// or comment is drawn for those).
pub fn default_spot(sheet: &Sheet, i: usize, kind: PartTextKind) -> Option<Spot> {
    let part = sheet.parts.get(i)?;
    let full = sheet.symbol_of(part)?;
    if full.power.is_some() {
        return None;
    }
    // The pins of this part's unit only, as the sheet draws it (`draw::draw_part_pass`).
    let pins = full.view(part.alt, part.part).pins.len();
    let bb = world_bbox(sheet, part);
    let (min, max) = ([bb.min.x, bb.min.y], [bb.max.x, bb.max.y]);
    let (des, com) = spots_of(part, pins, min, max);
    Some(match kind {
        PartTextKind::Designator => des,
        PartTextKind::Comment => com,
    })
}

/// The look and the anchor point of a part text: its own style (or the spot's alignment when it has none) and
/// the spot moved by the text's offset.
pub fn placed_at(part: &Part, spot: Spot, kind: PartTextKind) -> (TextStyle, [f32; 2]) {
    let (own, off) = match kind {
        PartTextKind::Designator => (&part.designator_style, part.designator_offset),
        PartTextKind::Comment => (&part.comment_style, part.comment_offset),
    };
    let style = own.clone().unwrap_or(TextStyle {
        align: spot.align.0,
        valign: spot.align.1,
        ..TextStyle::default()
    });
    let o = off.unwrap_or([0.0, 0.0]);
    (style, [spot.at[0] + o[0], spot.at[1] + o[1]])
}

/// The style and anchor point of a part text of part `i` (None where no such text is drawn).
pub fn placed(sheet: &Sheet, i: usize, kind: PartTextKind) -> Option<(TextStyle, [f32; 2])> {
    let spot = default_spot(sheet, i, kind)?;
    Some(placed_at(sheet.parts.get(i)?, spot, kind))
}

/// The text a part text shows first: the designator, or the first line of the comment column.
pub fn first_text(part: &Part, kind: PartTextKind) -> Option<String> {
    match kind {
        PartTextKind::Designator => designator_text(part),
        PartTextKind::Comment => comment_lines(part).first().map(|s| s.to_string()),
    }
}

/// The quarter turns of a part text (its own, not the part's).
pub fn rot_of(part: &Part, kind: PartTextKind) -> u8 {
    match kind {
        PartTextKind::Designator => part.designator_rot,
        PartTextKind::Comment => part.comment_rot,
    }
}

/// The box (sheet units) of a part text, as it is drawn; None when it is not drawn.
pub fn text_rect(sheet: &Sheet, i: usize, kind: PartTextKind) -> Option<Rect> {
    let part = sheet.parts.get(i)?;
    let text = first_text(part, kind)?;
    let (style, at) = placed(sheet, i, kind)?;
    let size = size_or(Some(&style), 8.0);
    Some(sheet_box(p2(at), &text, size, &style, rot_of(part, kind)))
}

/// Turns a part text `turns` quarter turns about its anchor (the anchor stays; the part does not move).
pub fn turn_text(sheet: &mut Sheet, i: usize, kind: PartTextKind, turns: u8) {
    let Some(part) = sheet.parts.get_mut(i) else { return };
    let rot = match kind {
        PartTextKind::Designator => &mut part.designator_rot,
        PartTextKind::Comment => &mut part.comment_rot,
    };
    *rot = (*rot + turns) % 4;
}

/// The anchor point of a part text (sheet units), the point that follows the pointer when it is dragged.
pub fn anchor(sheet: &Sheet, i: usize, kind: PartTextKind) -> Option<Pos2> {
    placed(sheet, i, kind).map(|(_, at)| p2(at))
}

/// The corners (sheet units, in order around the box) and the anchor of a part text as it is drawn; None when it is
/// not drawn. The corners are the turned box, `text_rect` its bounding rectangle.
pub fn outline(sheet: &Sheet, i: usize, kind: PartTextKind) -> Option<([Pos2; 4], Pos2)> {
    let part = sheet.parts.get(i)?;
    let text = first_text(part, kind)?;
    let (style, at) = placed(sheet, i, kind)?;
    let size = size_or(Some(&style), 8.0);
    let at = p2(at);
    Some((super::text_style::sheet_corners(at, &text, size, &style, rot_of(part, kind)), at))
}

/// Moves the part text by `by`: the offset from its default spot changes, the part does not move.
pub fn nudge(sheet: &mut Sheet, i: usize, kind: PartTextKind, by: Vec2) {
    let Some(part) = sheet.parts.get_mut(i) else { return };
    let off = match kind {
        PartTextKind::Designator => &mut part.designator_offset,
        PartTextKind::Comment => &mut part.comment_offset,
    };
    let cur = off.unwrap_or([0.0, 0.0]);
    *off = Some([cur[0] + by.x, cur[1] + by.y]);
}

/// Puts the anchor point of a part text at `target`: its offset becomes the difference from the default spot.
pub fn move_anchor_to(sheet: &mut Sheet, i: usize, kind: PartTextKind, target: Pos2) {
    let Some(spot) = default_spot(sheet, i, kind) else { return };
    let Some(part) = sheet.parts.get_mut(i) else { return };
    let off = Some([target.x - spot.at[0], target.y - spot.at[1]]);
    match kind {
        PartTextKind::Designator => part.designator_offset = off,
        PartTextKind::Comment => part.comment_offset = off,
    }
}
