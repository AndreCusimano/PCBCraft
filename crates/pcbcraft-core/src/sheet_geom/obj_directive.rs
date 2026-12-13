//! Schematic directives that attach to a net through the wire under their stem point: the Parameter Set flag
//! (a net class), the Generic No ERC cross and the Differential Pair mark. The stem point sits on a wire; the net is
//! found by connectivity (`netlist::extract`), so moving a directive onto another wire re-attaches it.
//!
//! A directive is drawn from its symbol definition (`power_ports::directive_def`): one pin at the origin (the anchor,
//! the stem point) and the shapes. The built-in definitions (`builtin_def`) draw what these functions drew before the
//! definitions were editable; an edit in PowerPorts.json replaces them. A directive draws no name: a Parameter Set's
//! class and a Differential Pair's pair are data of the wire's net, shown in the wire's Properties (Classes,
//! Differential Pair), not labels on the sheet. A text the user draws in a definition is drawn like any symbol text.
//! Only the attachment dot on the wire is drawn here.

use super::geom::{p2, rot_v};
use super::sym_icon::icon_bounds;
use super::Sel;
use crate::model::*;
use crate::power_ports::{self, DIFF_PAIR, NO_ERC, PARAM_SET};
use emath::{vec2, Pos2, Rect, Vec2};

/// Length of the stem of the drawings from the wire to the mark, in sheet units (the place of their tags).
pub const STEM: f32 = 10.0;
/// Half the width of the differential pair mark.
pub const MARK_HALF: f32 = 5.0;
/// Height of the differential pair's capsule, in sheet units.
pub const CAPSULE_H: f32 = 5.0;
/// Half the size of the No ERC cross, in sheet units.
pub const CROSS: f32 = 3.0;
/// Size of the Parameter Set's head, in sheet units (its centre is 1.25 sizes above the wire).
pub const PIN_SIZE: f32 = 9.0;
/// Distance within which a stem point snaps onto a wire, in sheet units.
pub const SNAP: f32 = 3.0;

/// The colours of the built-in Parameter Set: the fill colour kept with its ring and the dark red of its "i".
pub const RED: [u8; 4] = [0xe0, 0x30, 0x30, 0xff];
pub const INFO_TEXT: [u8; 4] = [150, 16, 16, 0xff];

/// The text size of the texts added to the directives (the class name, the "DP" tag), in sheet units.
pub const TAG_SIZE: f32 = 8.0;
/// The default value given to the Parameter Set so its `{value}` text showed a sample on the canvas.
pub const CLASS_SAMPLE: &str = "Class";
/// The Differential Pair's tag.
pub const DP_TAG: &str = "DP";

/// A directive definition with no drawing yet: one pin at the origin, named `name`.
pub fn blank(name: &str) -> SymbolDef {
    SymbolDef {
        name: name.into(),
        description: String::new(),
        prefix: String::new(),
        default_value: String::new(),
        power: None,
        parts: 1,
        bbox: [[0.0, 0.0], [0.0, 0.0]],
        pins: vec![PinDef {
            number: "1".into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos: [0.0, 0.0],
            len: 0.0,
            dir: 3,
            show_number: false,
            show_name: false,
            part: 0,
        }],
        graphics: vec![],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    }
}

/// The built-in definition of the directive `name` (one of `power_ports::DIRECTIVE_NAMES`), in sheet units with the
/// anchor at the origin. None for any other name.
pub fn builtin_def(name: &str) -> Option<SymbolDef> {
    let (graphics, icon) = match name {
        PARAM_SET => info_pin(),
        NO_ERC => (cross(), IconLook::default()),
        DIFF_PAIR => (pair_mark(), IconLook::default()),
        _ => return None,
    };
    let mut def = blank(name);
    def.graphics = graphics;
    def.icon = icon;
    if let Some((mn, mx)) = icon_bounds(&def) {
        def.bbox = [mn, mx];
    }
    Some(def)
}

/// The text PowerPorts.json format 2 added to an edited directive where the sheet drew it by code before (the Parameter
/// Set's class name `{value}` beside the flag head, the Differential Pair's "DP" tag beside the capsule). Directives
/// draw no names now: `strip_auto_texts` takes exactly this text out of a format-2 definition. None for No ERC.
pub fn auto_text(name: &str) -> Option<SymGraphic> {
    let (pos, text) = match name {
        PARAM_SET => ([PIN_SIZE * 0.5 + 1.5, -PIN_SIZE * 1.25], "{value}"),
        DIFF_PAIR => ([MARK_HALF + 1.5, -STEM - CAPSULE_H * 0.5], DP_TAG),
        _ => return None,
    };
    Some(SymGraphic::Text {
        pos,
        text: text.into(),
        size: TAG_SIZE,
        align: TextAlign::LeftCenter,
        style: None,
        part: 0,
        rot: 0,
        upright: false,
    })
}

/// Takes out of an edited directive definition the text format 2 added (`auto_text`: same text, place, size and look)
/// and, for a Parameter Set, the class sample default it got with it. A text the user drew, moved or restyled stays.
/// Returns true when something was taken out.
pub fn strip_auto_texts(def: &mut SymbolDef) -> bool {
    let Some(auto) = auto_text(&def.name) else { return false };
    let before = def.graphics.len();
    def.graphics.retain(|g| *g != auto);
    let removed = def.graphics.len() != before;
    let has_value = def
        .graphics
        .iter()
        .any(|g| matches!(g, SymGraphic::Text { text, .. } if text.contains("{value}")));
    if def.name == PARAM_SET && def.default_value == CLASS_SAMPLE && !has_value {
        def.default_value.clear();
    }
    removed
}

/// A point of the directive, given in local units (rot 0; the stem point is the origin), turned by `rot`
/// and moved to the stem point `pos`.
pub fn at(pos: [f32; 2], rot: u8, local: Vec2) -> Pos2 {
    p2(pos) + rot_v(local, rot)
}

/// Bounds of a directive in local units: the definition's drawing and its stem point, with a point of room around.
/// Directives draw no names, so nothing else counts (the old flag frame that held the class name and the "DP" tag
/// made the selection much bigger than the drawing).
pub fn local_bounds(def: &SymbolDef) -> (Vec2, Vec2) {
    let (mn, mx) = icon_bounds(def).unwrap_or(([0.0, 0.0], [0.0, 0.0]));
    (
        vec2(mn[0].min(0.0) - 1.0, mn[1].min(0.0) - 1.0),
        vec2(mx[0].max(0.0) + 1.0, mx[1].max(0.0) + 1.0),
    )
}

/// The world bounds of a directive at `pos` turned by `rot`: the box of its local bounds, turned.
pub fn world_bounds(def: &SymbolDef, pos: [f32; 2], rot: u8) -> Rect {
    let (lo, hi) = local_bounds(def);
    let corners = [vec2(lo.x, lo.y), vec2(hi.x, lo.y), vec2(hi.x, hi.y), vec2(lo.x, hi.y)];
    let pts: Vec<Pos2> = corners.iter().map(|c| at(pos, rot, *c)).collect();
    Rect::from_points(&pts)
}

/// Bounds of a Parameter Set on the sheet, drawn with `def`: its drawing only.
pub fn param_set_bounds(p: &ParamSet, def: &SymbolDef) -> Rect {
    world_bounds(def, p.pos, p.rot)
}

/// Bounds of a Parameter Set on the sheet, with the effective definition.
pub fn param_set_bbox(p: &ParamSet) -> Rect {
    param_set_bounds(p, &power_ports::directive_def(PARAM_SET))
}

/// Bounds of a Differential Pair mark on the sheet, drawn with `def`.
pub fn diff_mark_bounds(m: &DiffPairMark, def: &SymbolDef) -> Rect {
    world_bounds(def, m.pos, m.rot)
}

/// Bounds of a Differential Pair mark on the sheet, with the effective definition.
pub fn diff_mark_bbox(m: &DiffPairMark) -> Rect {
    diff_mark_bounds(m, &power_ports::directive_def(DIFF_PAIR))
}

/// Hit test of a directive body (the box of its drawing).
pub fn hit(bounds: Rect, w: Pos2, tol: f32) -> bool {
    bounds.expand(tol * 0.5).contains(w)
}

/// The point of the nearest wire segment to `p` within `reach` (the stem snaps there). None when no wire is
/// that close.
pub fn snap_to_wires(sheet: &Sheet, p: Pos2, reach: f32) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    for w in &sheet.wires {
        for seg in w.points.windows(2) {
            let (a, b) = (p2(seg[0]), p2(seg[1]));
            let d = b - a;
            let len2 = d.length_sq();
            let t = if len2 > 0.0 { ((p - a).dot(d) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let q = a + d * t;
            let dist = q.distance(p);
            if dist <= reach && best.is_none_or(|(b, _)| dist < b) {
                best = Some((dist, q));
            }
        }
        if let [only] = w.points.as_slice() {
            let q = p2(*only);
            let dist = q.distance(p);
            if dist <= reach && best.is_none_or(|(b, _)| dist < b) {
                best = Some((dist, q));
            }
        }
    }
    best.map(|(_, q)| q)
}

/// After a move, a directive whose stem point lands on a wire snaps onto it, so that it attaches to that wire's
/// net. Other objects and directives that are not near a wire stay where they were put.
pub fn settle_on_wire(sheet: &mut Sheet, s: Sel) {
    let pos = match s {
        Sel::ParamSet(i) => sheet.param_sets.get(i).map(|x| x.pos),
        Sel::DiffPairMark(i) => sheet.diff_marks.get(i).map(|x| x.pos),
        _ => None,
    };
    let Some(q) = pos.and_then(|p| snap_to_wires(sheet, p2(p), SNAP)) else {
        return;
    };
    let q = [q.x, q.y];
    match s {
        Sel::ParamSet(i) => {
            if let Some(x) = sheet.param_sets.get_mut(i) {
                x.pos = q;
            }
        }
        Sel::DiffPairMark(i) => {
            if let Some(x) = sheet.diff_marks.get_mut(i) {
                x.pos = q;
            }
        }
        _ => {}
    }
}

/// The Parameter Set's drawing (the user's, PowerPorts.json format 3): a stem up from the wire to a red ring with a
/// dark red "i" in it, kept upright at its point; its icon shows the "i".
pub fn info_pin() -> (Vec<SymGraphic>, IconLook) {
    let head = [0.0, -PIN_SIZE * 1.25];
    let graphics = vec![
        SymGraphic::Circle {
            c: head,
            r: 4.007805,
            filled: false,
            style: SymStyle {
                width: Some(0.1),
                fill: Some(FillMode::None),
                fill_color: Some(RED),
                ..SymStyle::default()
            },
        },
        SymGraphic::Line {
            a: [0.0, 0.0],
            b: [0.0, -7.0],
            stroke: SymStroke::Line,
            style: SymStyle::default(),
        },
        SymGraphic::Text {
            pos: [0.0, -11.5],
            text: "i".into(),
            size: 8.0,
            align: TextAlign::CenterCenter,
            style: Some(TextStyle {
                align: TbAlign::Center,
                valign: TbVAlign::Middle,
                color: Some(INFO_TEXT),
                ..TextStyle::default()
            }),
            part: 0,
            rot: 0,
            upright: true,
        },
    ];
    (graphics, IconLook { texts: true, color: None })
}

/// The No ERC marker: a cross centred on the point, in the marker's colour (else the directive red).
pub fn cross() -> Vec<SymGraphic> {
    let line = |a: [f32; 2], b: [f32; 2]| SymGraphic::Line {
        a,
        b,
        stroke: SymStroke::Line,
        style: SymStyle::default(),
    };
    vec![line([-CROSS, -CROSS], [CROSS, CROSS]), line([-CROSS, CROSS], [CROSS, -CROSS])]
}

/// The Differential Pair mark (the user's, PowerPorts.json format 3): a slanted stem from the wire to two short
/// parallel lines.
pub fn pair_mark() -> Vec<SymGraphic> {
    let thin = SymStyle {
        width: Some(0.1),
        ..SymStyle::default()
    };
    vec![
        SymGraphic::Line {
            a: [4.0, -3.0],
            b: [11.0, -3.0],
            stroke: SymStroke::Line,
            style: thin.clone(),
        },
        SymGraphic::Line {
            a: [4.0, -5.0],
            b: [11.0, -5.0],
            stroke: SymStroke::Line,
            style: thin,
        },
        SymGraphic::Line {
            a: [0.0, 0.0],
            b: [4.0, -4.0],
            stroke: SymStroke::Line,
            style: SymStyle::default(),
        },
    ]
}
