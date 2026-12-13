//! The tool-bar icon of a symbol drawn by the user (power ports, directives): the symbol's own shapes and pins, scaled
//! to fit a square. Used by the schematic tool bar, the table of the Power Ports window and its icon preview, so the
//! icon is always the drawing. The symbol's icon look (`SymbolDef::icon`) adds its texts and sets its colour.

use crate::model::{SymGraphic, SymbolDef, TextStyle};
use ecolor::Color32;
use emath::pos2;

/// The box (sheet units) of what the icon shows: the shapes (texts left out) and the pin lines.
pub fn icon_bounds(def: &SymbolDef) -> Option<([f32; 2], [f32; 2])> {
    let mut pts: Vec<[f32; 2]> = vec![];
    for g in &def.graphics {
        if !matches!(g, SymGraphic::Text { .. }) {
            pts.extend(crate::model::graphic_points(g));
        }
    }
    for p in &def.pins {
        let d = match p.dir % 4 {
            0 => [1.0, 0.0],
            1 => [0.0, 1.0],
            2 => [-1.0, 0.0],
            _ => [0.0, -1.0],
        };
        pts.push(p.pos);
        pts.push([p.pos[0] + d[0] * p.len, p.pos[1] + d[1] * p.len]);
    }
    let first = *pts.first()?;
    Some(pts.iter().fold((first, first), |(mn, mx), q| {
        ([mn[0].min(q[0]), mn[1].min(q[1])], [mx[0].max(q[0]), mx[1].max(q[1])])
    }))
}

/// The corners (sheet units) of the box of each text of `def` as the icon draws it (`{value}` is the default net name),
/// at rotation 0: a text kept upright at its point is centred on that point.
pub fn text_corners(def: &SymbolDef) -> Vec<[f32; 2]> {
    use super::part_text::{upright_point, UPRIGHT_ANCHOR};
    let mut out = vec![];
    for g in &def.graphics {
        let SymGraphic::Text {
            pos,
            text,
            size,
            align,
            style,
            rot,
            upright,
            ..
        } = g
        else {
            continue;
        };
        let shown = text.replace("{value}", &def.default_value);
        if shown.is_empty() {
            continue;
        }
        let (at, (h, v), turn) = if *upright {
            (upright_point(*pos, &shown, *size, *align, style.as_ref(), *rot), UPRIGHT_ANCHOR, 0)
        } else {
            (*pos, crate::model::text_anchor(*align, style.as_ref()), *rot)
        };
        let look = TextStyle {
            align: h,
            valign: v,
            ..TextStyle::default()
        };
        out.extend(super::text_style::sheet_corners(pos2(at[0], at[1]), &shown, *size, &look, turn).map(|c| [c.x, c.y]));
    }
    out
}

/// The box (sheet units) the icon fits in its square: `icon_bounds`, and the texts when the icon shows them.
pub fn icon_box(def: &SymbolDef) -> Option<([f32; 2], [f32; 2])> {
    let texts = if def.icon.texts { text_corners(def) } else { vec![] };
    let shapes = icon_bounds(def);
    let mut pts: Vec<[f32; 2]> = texts;
    if let Some((mn, mx)) = shapes {
        pts.extend([mn, mx]);
    }
    let first = *pts.first()?;
    Some(pts.iter().fold((first, first), |(mn, mx), q| {
        ([mn[0].min(q[0]), mn[1].min(q[1])], [mx[0].max(q[0]), mx[1].max(q[1])])
    }))
}

/// The colour of `def`'s icon: its own icon colour, else `default` (the tool-bar red).
pub fn icon_colour(def: &SymbolDef, default: Color32) -> Color32 {
    def.icon.color.map_or(default, |[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a))
}
