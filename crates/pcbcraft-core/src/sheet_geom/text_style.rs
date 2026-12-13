//! Look of the texts of a schematic (format 17 `TextStyle`): the 3 x 3 anchor, colour, size, font, bold and
//! italic. A text with no style is drawn exactly as before: `legacy_align` gives the alignment that
//! reproduces its old place. Boxes are estimates (the character width the sheet already uses); drawing
//! lays the text out for real.

use super::Sel;
use crate::model::{resolve_anchor, Sheet, TbAlign, TbVAlign, TextStyle};
use ecolor::Color32;
use emath::{pos2, vec2, Pos2, Rect, Vec2};
use std::f32::consts::FRAC_PI_2;

/// Where a net label's text starts when it has no style: one unit right and one unit up of its connection
/// point (the place the sheet has always drawn it). The label's anchor is measured from this point, so the
/// default anchor (left, bottom) draws exactly as before.
pub fn label_point(pos: [f32; 2]) -> Pos2 {
    pos2(pos[0] + 1.0, pos[1] - 1.0)
}

/// How net label `l` is set: the anchor point of its text, the style it is drawn with (its own, or left-bottom with
/// no size when it has none) and the quarter turn of the text. The connection point `pos` never moves: the text
/// sits one unit off it, beside the wire. Turned a quarter (`rot` 1) the text reads upwards on the left of the
/// point; at 2 it stays upright and hangs to the left of the point (its anchor mirrored left for right); at 3 it
/// reads downwards on the right. Upright (0) it is `label_point`, as always.
pub fn label_frame(l: &crate::model::NetLabel) -> (Pos2, TextStyle, u8) {
    let mut s = l.style.clone().unwrap_or_default();
    let rot = l.rot % 4;
    let off = match rot {
        1 | 2 => vec2(-1.0, -1.0),
        3 => vec2(1.0, 1.0),
        _ => vec2(1.0, -1.0),
    };
    if rot == 2 {
        s.align = match s.align {
            TbAlign::Left => TbAlign::Right,
            TbAlign::Right => TbAlign::Left,
            TbAlign::Center => TbAlign::Center,
        };
    }
    (pos2(l.pos[0], l.pos[1]) + off, s, rot)
}

/// Whether a net label is drawn as before format 17: no style and upright.
pub fn label_is_plain(l: &crate::model::NetLabel) -> bool {
    l.style.is_none() && l.rot.is_multiple_of(4)
}

/// The move of a port's or off-sheet connector's body, given in its own frame (`w` x `h`), that puts the square
/// of its anchor on the connection point. The body was always drawn with its left-middle square on the point
/// (it reaches to the right of it), so no style means no move. Turns with the body, like a turned text.
pub fn body_shift(style: Option<&TextStyle>, w: f32, h: f32) -> Vec2 {
    let (a, v) = resolve_anchor(style, (TbAlign::Left, TbVAlign::Middle));
    vec2(0.0, h / 2.0) - anchor_offset(a, v, w, h)
}

/// Width of a character as a fraction of the text size (the estimate the sheet's boxes use).
pub const CHAR_W: f32 = 0.55;
/// Lean of italic text: horizontal shift per unit of height (about 11 degrees).
pub const ITALIC_SKEW: f32 = 0.2;

/// Distance between the baselines of the lines of a multi-line text, in its size (1.2 em).
pub const LINE_PITCH: f32 = 1.2;

/// The lines of a text: its parts between line breaks ("\n"; a "\r" before one is dropped). A text with no
/// break is one line, and an empty text has one empty line.
pub fn text_lines(text: &str) -> Vec<&str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

/// Where the lines of a block sit: the block's width (its widest line) and the x of each line inside it for
/// the line alignment `align` (Left at the block's left edge, Centre and Right against its middle and right).
pub fn line_offsets(widths: &[f32], align: TbAlign) -> (f32, Vec<f32>) {
    let w = widths.iter().copied().fold(0.0_f32, f32::max);
    let offs = widths
        .iter()
        .map(|lw| match align {
            TbAlign::Left => 0.0,
            TbAlign::Center => (w - lw) / 2.0,
            TbAlign::Right => w - lw,
        })
        .collect();
    (w, offs)
}

/// Height of a block of `lines` lines of `size`: the first line's height and a pitch for each further line.
pub fn block_height(lines: usize, size: f32) -> f32 {
    if lines == 0 {
        0.0
    } else {
        (lines - 1) as f32 * LINE_PITCH * size + size
    }
}

/// Estimated size of `text` at `size` (sheet units), before any turn: the widest line by the block's height.
pub fn text_size(text: &str, size: f32) -> Vec2 {
    let lines = text_lines(text);
    let w = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * size * CHAR_W;
    vec2(w, block_height(lines.len(), size))
}

/// Offset from the top-left corner of a `w` x `h` box to the point the anchor names.
pub fn anchor_offset(align: TbAlign, valign: TbVAlign, w: f32, h: f32) -> Vec2 {
    vec2(
        match align {
            TbAlign::Left => 0.0,
            TbAlign::Center => w / 2.0,
            TbAlign::Right => w,
        },
        match valign {
            TbVAlign::Top => 0.0,
            TbVAlign::Middle => h / 2.0,
            TbVAlign::Bottom => h,
        },
    )
}

/// A vector of the text's own frame, turned into the page. Quarter turn 1 reads upwards, 3 downwards;
/// 0 and 2 stay upright, as texts always have.
pub fn turn(v: Vec2, rot: u8) -> Vec2 {
    match rot % 4 {
        1 => vec2(v.y, -v.x),
        3 => vec2(-v.y, v.x),
        _ => v,
    }
}

/// Angle of the galley for `rot` (the toolkit's sense, matches `turn`).
pub fn angle(rot: u8) -> f32 {
    match rot % 4 {
        1 => -FRAC_PI_2,
        3 => FRAC_PI_2,
        _ => 0.0,
    }
}

/// The alignment of a text with no style for its quarter turn (its old place on its point): bottom left
/// when upright, top left when it reads up, bottom right when it reads down.
pub fn legacy_for_text(rot: u8) -> (TbAlign, TbVAlign) {
    match rot % 4 {
        1 => (TbAlign::Left, TbVAlign::Top),
        3 => (TbAlign::Right, TbVAlign::Bottom),
        _ => (TbAlign::Left, TbVAlign::Bottom),
    }
}

/// The box of a text anchored at `p` (sheet units): the point `p` is the anchor's square of the box, the box
/// hangs around it, and `rot` turns it about `p`. Returns the bounding rectangle of the turned box.
pub fn sheet_box(p: Pos2, text: &str, size: f32, style: &TextStyle, rot: u8) -> Rect {
    Rect::from_points(&sheet_corners(p, text, size, style, rot))
}

/// The four corners of the box of `sheet_box`, in order around the box (top-left, top-right, bottom-right,
/// bottom-left before the turn), turned `rot` quarter turns about the anchor point `p`. For a turned text the
/// corners are the turned box; `sheet_box` is their bounding rectangle.
pub fn sheet_corners(p: Pos2, text: &str, size: f32, style: &TextStyle, rot: u8) -> [Pos2; 4] {
    let s = text_size(text, size);
    let a = anchor_offset(style.align, style.valign, s.x, s.y);
    [vec2(0.0, 0.0), vec2(s.x, 0.0), vec2(s.x, s.y), vec2(0.0, s.y)].map(|c| p + turn(c - a, rot))
}

/// `style` with the sheet's default font where it names none: a text whose font is "" (default) takes `doc`, the
/// page's font ("" = the default font, "Mono" = monospace). A text with its own font keeps it.
pub fn in_font<'a>(style: &'a TextStyle, doc: &str) -> std::borrow::Cow<'a, TextStyle> {
    if style.font.is_empty() && !doc.is_empty() {
        std::borrow::Cow::Owned(TextStyle {
            font: doc.to_string(),
            ..style.clone()
        })
    } else {
        std::borrow::Cow::Borrowed(style)
    }
}

/// The colour of `style`, or `default` when the style has none.
pub fn colour(style: &TextStyle, default: Color32) -> Color32 {
    style.color.map_or(default, |[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// The size in sheet units of a text whose style may set one.
pub fn size_or(style: Option<&TextStyle>, default: f32) -> f32 {
    style.and_then(|s| s.size).unwrap_or(default)
}

/// The alignment a text shows with no style of its own (see `legacy_for_text`). Ports and off-sheet connectors
/// hang to the right of their point: left middle. A power port's name is the one its symbol draws.
pub fn legacy_align(sheet: &Sheet, sel: Sel) -> (TbAlign, TbVAlign) {
    match sel {
        Sel::Text(i) => sheet.texts.get(i).map_or((TbAlign::Left, TbVAlign::Bottom), |t| legacy_for_text(t.rot)),
        Sel::Note(_) => (TbAlign::Left, TbVAlign::Top),
        Sel::Label(_) => (TbAlign::Left, TbVAlign::Bottom),
        Sel::Port(_) | Sel::OffSheet(_) => (TbAlign::Left, TbVAlign::Middle),
        Sel::PartText(i, k) => super::part_text::default_spot(sheet, i, k).map_or((TbAlign::Left, TbVAlign::Bottom), |s| s.align),
        Sel::Part(i) => sheet
            .parts
            .get(i)
            .and_then(|p| power_name(sheet, p).first().map(|s| s.legacy))
            .unwrap_or((TbAlign::Center, TbVAlign::Bottom)),
        _ => (TbAlign::Left, TbVAlign::Bottom),
    }
}

/// The height (sheet units) of a text-like selection that has a size handle: a free text, a net label, a part's
/// designator or comment. None for the other objects.
pub fn text_height(sheet: &Sheet, sel: Sel) -> Option<f32> {
    match sel {
        Sel::Text(i) => sheet.texts.get(i).map(|t| t.size),
        Sel::Label(i) => sheet.labels.get(i).map(|l| size_or(l.style.as_ref(), 8.0)),
        Sel::PartText(i, k) => sheet.parts.get(i).map(|p| match k {
            super::part_text::PartTextKind::Designator => size_or(p.designator_style.as_ref(), 8.0),
            super::part_text::PartTextKind::Comment => size_or(p.comment_style.as_ref(), 8.0),
        }),
        _ => None,
    }
}

/// Sets the height (sheet units) of a text-like selection (see `text_height`). A label or part text without a style
/// gets one with the anchor it shows. True when it changed.
pub fn set_text_height(sheet: &mut Sheet, sel: Sel, h: f32) -> bool {
    if let Sel::Text(i) = sel {
        let Some(t) = sheet.texts.get_mut(i) else { return false };
        return std::mem::replace(&mut t.size, h) != h;
    }
    if !matches!(sel, Sel::Label(_) | Sel::PartText(..)) {
        return false;
    }
    let legacy = legacy_align(sheet, sel);
    let Some(slot) = slot(sheet, sel) else { return false };
    let s = slot.get_or_insert_with(|| TextStyle {
        align: legacy.0,
        valign: legacy.1,
        ..TextStyle::default()
    });
    s.size.replace(h) != Some(h)
}

/// The places a power port's net name is drawn (empty for other parts), as `part_text::power_name_spots`.
pub fn power_name(sheet: &Sheet, p: &crate::model::Part) -> Vec<super::part_text::NameSpot> {
    if !sheet.is_power(p) {
        return vec![];
    }
    sheet
        .symbol_of(p)
        .map_or_else(Vec::new, |def| super::part_text::power_name_spots(def, p.pos, p.rot))
}

/// The style slot of a selected text: the object's `style` (None = as before). Parts' designator and comment
/// have their own slots. None for other selections.
pub fn slot(sheet: &mut Sheet, sel: Sel) -> Option<&mut Option<TextStyle>> {
    match sel {
        Sel::Text(i) => sheet.texts.get_mut(i).map(|x| &mut x.style),
        Sel::Note(i) => sheet.notes.get_mut(i).map(|x| &mut x.style),
        Sel::Label(i) => sheet.labels.get_mut(i).map(|x| &mut x.style),
        Sel::Port(i) => sheet.ports.get_mut(i).map(|x| &mut x.style),
        Sel::OffSheet(i) => sheet.off_sheets.get_mut(i).map(|x| &mut x.style),
        Sel::PartText(i, k) => sheet.parts.get_mut(i).map(|p| match k {
            super::part_text::PartTextKind::Designator => &mut p.designator_style,
            super::part_text::PartTextKind::Comment => &mut p.comment_style,
        }),
        Sel::Part(i) => {
            let power = sheet.parts.get(i).is_some_and(|p| sheet.is_power(p));
            if power {
                sheet.parts.get_mut(i).map(|p| &mut p.name_style)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whether `sel` can take an anchor. Every text with a point (free texts, notes, net labels, ports, off-sheet
/// connectors, part texts) does: the point stays and the box turns around it. A power port's name is set on
/// its own (see `slot`).
pub fn has_anchor(sel: Sel) -> bool {
    matches!(
        sel,
        Sel::Text(_) | Sel::Note(_) | Sel::Label(_) | Sel::Port(_) | Sel::OffSheet(_) | Sel::PartText(..)
    )
}
