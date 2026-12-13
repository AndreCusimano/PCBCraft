//! Drawing of the schematic sheet: symbols, grid, paper frame and title block.

use super::geom::{p2, rot_v, world_bbox};
use super::{paper_rect, View};
use crate::model::*;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};

/// A colour of a symbol's style (red, green, blue, alpha) as egui colour.
pub fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// The vertex handles of the selected wire `wi`: a small square at each vertex (`seg` = None), or at the two ends of the
/// selected segment (`seg` = Some(k)). Drawn like the other handles (`note_resize::HANDLE_PX`).
pub(super) fn paint_vertex_handles(p: &Painter, v: &super::View, sheet: &Sheet, wi: usize, seg: Option<usize>, colour: Color32) {
    paint_handles(p, v, super::wire_edit::vertex_handles(sheet, wi, seg).into_iter().map(|(_, q)| q), colour);
}

/// Square vertex handles at the sheet points `at` (wires, drawn lines and polygons).
pub(super) fn paint_handles(p: &Painter, v: &super::View, at: impl Iterator<Item = Pos2>, colour: Color32) {
    let edge = Stroke::new(1.0_f32, Color32::WHITE);
    for q in at {
        let r = Rect::from_center_size(
            v.to_screen(q),
            vec2(crate::canvas::note_resize::HANDLE_PX, crate::canvas::note_resize::HANDLE_PX),
        );
        p.rect(r, 0.0, colour, edge, eframe::egui::StrokeKind::Outside);
    }
}

pub struct SchColors {
    pub outside: Color32,
    pub paper: Color32,
    pub grid: Color32,
    pub border: Color32,
    pub body_fill: Color32,
    pub body_line: Color32,
    pub pin: Color32,
    pub wire: Color32,
    pub des: Color32,
    pub val: Color32,
    pub power: Color32,
    pub label: Color32,
    pub select: Color32,
    pub ghost: Color32,
    /// Buses (thick, dark blue).
    pub bus: Color32,
    /// No-ERC markers.
    pub no_erc: Color32,
    /// Note body.
    pub note_fill: Color32,
}

impl SchColors {
    pub fn new(sheet: &Sheet) -> Self {
        let [r, g, b] = sheet.sheet_color;
        SchColors {
            outside: Color32::from_rgb(0xdc, 0xdc, 0xdc),
            paper: Color32::from_rgb(r, g, b),
            grid: Color32::from_rgb(0xe8, 0xe6, 0xd8),
            border: Color32::from_rgb(0x30, 0x30, 0x30),
            body_fill: Color32::from_rgb(0xff, 0xff, 0xb0),
            body_line: Color32::from_rgb(0x96, 0x10, 0x10),
            pin: Color32::from_rgb(0x20, 0x20, 0x20),
            wire: Color32::from_rgb(0x10, 0x20, 0xc0),
            des: Color32::from_rgb(0x00, 0x30, 0x90),
            val: Color32::from_rgb(0x30, 0x30, 0x30),
            power: Color32::from_rgb(0xa8, 0x10, 0x10),
            label: Color32::from_rgb(0x00, 0x00, 0x00),
            select: Color32::from_rgb(0x00, 0xa0, 0x40),
            ghost: Color32::from_rgb(0x30, 0x80, 0xe0),
            bus: Color32::from_rgb(0x00, 0x00, 0x80),
            no_erc: Color32::from_rgb(0xe0, 0x30, 0x30),
            note_fill: Color32::from_rgb(0xff, 0xff, 0xc0),
        }
    }
}

pub struct Ink {
    pub line: Color32,
    pub fill: Color32,
    pub pin: Color32,
    pub text: Color32,
}

/// The passes over the whole sheet, in paint order: every body fill, then every line (outlines, pins,
/// wires, buses, junctions), then every text (pin numbers and names, designators, values, net labels,
/// port names, free text). A fill never covers a name, not even one of another part under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    Fill,
    Line,
    Text,
}

pub(super) const PASSES: [Pass; 3] = [Pass::Fill, Pass::Line, Pass::Text];

/// Margin in screen pixels around a drawn object (strokes, glyph overshoot).
const SLACK_PX: f32 = 40.0;
/// Room in sheet units for text drawn outside its object's box (designators, values, ground labels).
const TEXT_SLACK_UNITS: f32 = 24.0;
/// Grid lines are never closer than this on screen.
const GRID_MIN_PX: f32 = 6.0;

/// Smallest text drawn, in screen pixels: text is skipped below it, and while the view moves,
/// 4 px (`crate::lod::moving`).
pub(super) fn min_text_px() -> f32 {
    if crate::lod::moving() {
        4.0
    } else {
        3.5
    }
}

/// True when a box `s` (screen) can show something in `clip`, given the zoom of the view.
pub(super) fn rect_seen(clip: Rect, s: Rect, zoom: f32) -> bool {
    clip.expand(SLACK_PX + TEXT_SLACK_UNITS * zoom).intersects(s)
}

/// True when the sheet box `bb` (sheet units) can be seen in the painter's clip rect (screen).
pub(super) fn on_screen(p: &Painter, v: &View, bb: Rect) -> bool {
    rect_seen(p.clip_rect(), Rect::from_min_max(v.to_screen(bb.min), v.to_screen(bb.max)), v.zoom)
}

/// True when the screen points `pts` (a line, a polygon) can be seen in the clip rect.
pub(super) fn pts_seen(p: &Painter, pts: &[Pos2]) -> bool {
    !pts.is_empty() && p.clip_rect().expand(SLACK_PX).intersects(Rect::from_points(pts))
}

/// Grid step in sheet units: `grid`, or the smallest 1-2-5 multiple of it whose lines are at least
/// `min_px` apart on screen at `zoom`.
pub(super) fn grid_step(zoom: f32, grid: f32, min_px: f32) -> f32 {
    let mut m = 1.0_f32;
    for _ in 0..40 {
        if zoom * grid * m >= min_px {
            break;
        }
        let d = 10f32.powf(m.log10().floor());
        let r = m / d;
        m = if r < 1.5 {
            2.0 * d
        } else if r < 3.0 {
            5.0 * d
        } else {
            10.0 * d
        };
    }
    grid * m
}

pub(super) fn wtext(p: &Painter, v: &View, w: Pos2, a: Align2, t: &str, size: f32, col: Color32) {
    let px = size * v.zoom;
    if px >= min_text_px() {
        crate::lod::text_ob(p, v.to_screen(w), a, t, FontId::proportional(px), col);
    }
}

/// The name of a flag, centred on the sheet point `w`. A flag that runs up or down (`vertical`) carries its name turned
/// 90 degrees counter-clockwise, reading bottom to top, as a vertical port does in the schematic.
pub(super) fn wtext_flag(p: &Painter, v: &View, w: Pos2, t: &str, size: f32, col: Color32, vertical: bool) {
    if !vertical {
        wtext(p, v, w, Align2::CENTER_CENTER, t, size, col);
        return;
    }
    let px = size * v.zoom;
    if px < min_text_px() || t.is_empty() {
        return;
    }
    let (galley, scale) = crate::lod::layout_ob(p, t, &FontId::proportional(px), col, f32::INFINITY);
    let (sw, sh) = (galley.size().x * scale, galley.size().y * scale);
    // paint_turned turns the box about its top-left corner. Turning by -90 degrees maps the centre offset (sw/2, sh/2)
    // to (sh/2, -sw/2), so the corner goes to the screen centre minus that offset.
    let c = v.to_screen(w);
    let top_left = pos2(c.x - sh / 2.0, c.y + sw / 2.0);
    crate::lod::paint_turned(p, top_left, &galley, scale, -std::f32::consts::FRAC_PI_2);
}

fn wline(p: &Painter, v: &View, a: Pos2, b: Pos2, s: Stroke) {
    p.line_segment([v.to_screen(a), v.to_screen(b)], s);
}

fn outline(p: &Painter, v: &View, r: Rect, s: Stroke) {
    let pts = vec![
        v.to_screen(r.left_top()),
        v.to_screen(r.right_top()),
        v.to_screen(r.right_bottom()),
        v.to_screen(r.left_bottom()),
    ];
    p.add(Shape::closed_line(pts, s));
}

pub(super) fn dashed_rect(p: &Painter, v: &View, r: Rect, s: Stroke) {
    let pts = [
        v.to_screen(r.left_top()),
        v.to_screen(r.right_top()),
        v.to_screen(r.right_bottom()),
        v.to_screen(r.left_bottom()),
        v.to_screen(r.left_top()),
    ];
    p.extend(Shape::dashed_line(&pts, s, 4.0, 3.0));
}

/// Paints one text of a symbol at its place (`model::symbol::TextPlace`, on the symbol's frame) with the symbol at
/// `pos`: a vertical pin's text is turned a quarter counter-clockwise, the others are upright.
fn place_text(p: &Painter, v: &View, pos: Pos2, place: &TextPlace, text: &str, size: f32, col: Color32) {
    let style = TextStyle {
        align: place.align,
        valign: place.valign,
        ..TextStyle::default()
    };
    let at = pos + vec2(place.at[0], place.at[1]);
    super::text_style::paint(p, v, at, text, size, col, &style, if place.turned { 1 } else { 0 });
}

/// Draws one schematic symbol from its definition at `pos` with rotation `rot` (quarter turns): all
/// its passes, in order (see `Pass`).
pub fn draw_symbol(p: &Painter, v: &View, def: &SymbolDef, pos: Pos2, rot: u8, ink: &Ink, value: &str) {
    draw_symbol_flipped(p, v, def, pos, rot, [1.0, 1.0], ink, value);
}

/// `draw_symbol` for a symbol mirrored on its own frame: `flip` is the sign pair of x and y (`geom::part_flip`),
/// applied before the turn `rot`.
#[allow(clippy::too_many_arguments)]
pub fn draw_symbol_flipped(p: &Painter, v: &View, def: &SymbolDef, pos: Pos2, rot: u8, flip: [f32; 2], ink: &Ink, value: &str) {
    for pass in PASSES {
        draw_symbol_pass(p, v, def, pos, rot, flip, ink, value, pass);
    }
}

/// A text place of a pin (on the symbol's frame turned by `rot`) for the symbol mirrored by `flip`: the anchor is
/// mirrored on the page, and an alignment or a vertical alignment that the mirror reverses on the page is reversed.
pub fn flip_place(place: &TextPlace, rot: u8, flip: [f32; 2]) -> TextPlace {
    if flip == [1.0, 1.0] {
        return *place;
    }
    let local = rot_v(vec2(place.at[0], place.at[1]), (4 - rot % 4) % 4);
    let at = rot_v(vec2(local.x * flip[0], local.y * flip[1]), rot);
    // A mirror on the page flips x when it flips the symbol's x on an even turn, its y on an odd one (and the reverse).
    let (fx, fy) = if rot.is_multiple_of(2) {
        (flip[0] < 0.0, flip[1] < 0.0)
    } else {
        (flip[1] < 0.0, flip[0] < 0.0)
    };
    let align = match (place.align, fx) {
        (TbAlign::Left, true) => TbAlign::Right,
        (TbAlign::Right, true) => TbAlign::Left,
        (a, _) => a,
    };
    let valign = match (place.valign, fy) {
        (TbVAlign::Top, true) => TbVAlign::Bottom,
        (TbVAlign::Bottom, true) => TbVAlign::Top,
        (a, _) => a,
    };
    TextPlace {
        at: [at.x, at.y],
        align,
        valign,
        turned: place.turned,
    }
}

/// One pass of a symbol (`Pass`). Fill: filled bodies. Line: pins and outlines. Text: pin numbers and
/// names, and the symbol's texts (`value` replaces `{value}`; the other passes ignore it).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_symbol_pass(p: &Painter, v: &View, def: &SymbolDef, pos: Pos2, rot: u8, flip: [f32; 2], ink: &Ink, value: &str, pass: Pass) {
    // Direction index to unit vector: 0 = +x, 1 = +y, 2 = -x, 3 = -y.
    const DIR: [(f32, f32); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let q = |x: f32, y: f32| v.to_screen(pos + rot_v(vec2(x * flip[0], y * flip[1]), rot));
    let sw = v.zoom.clamp(1.0, 3.0);
    let line = Stroke::new(sw, ink.line);
    let pin = Stroke::new(sw, ink.pin);
    let stroke = |s: SymStroke| match s {
        SymStroke::Line => line,
        SymStroke::Thick14 => Stroke::new(sw * 1.4, ink.line),
        SymStroke::Thick16 => Stroke::new(sw * 1.6, ink.line),
    };
    let pts = |list: &[[f32; 2]]| -> Vec<Pos2> { list.iter().map(|a| q(a[0], a[1])).collect() };

    for pd in &def.pins {
        let (tx, ty) = (pd.pos[0], pd.pos[1]);
        let (dx, dy) = DIR[(pd.dir % 4) as usize];
        let (bx, by) = (tx + dx * pd.len, ty + dy * pd.len);
        match pass {
            Pass::Line => {
                if pd.len > 0.0 {
                    p.line_segment([q(tx, ty), q(bx, by)], pin);
                }
            }
            Pass::Text => {
                // The number sits above a level pin and to the left of a vertical one (turned, readable from
                // the right); the name sits just inside the body.
                if pd.show_number {
                    place_text(
                        p,
                        v,
                        pos,
                        &flip_place(&pin_number_place(pd, rot), rot, flip),
                        &pd.number,
                        PIN_TEXT_SIZE,
                        ink.text,
                    );
                }
                if pd.show_name && !pd.name.is_empty() {
                    place_text(p, v, pos, &flip_place(&pin_name_place(pd, rot), rot, flip), &pd.name, PIN_TEXT_SIZE, ink.text);
                }
            }
            Pass::Fill => {}
        }
    }

    // A graphic's own style: its outline width (U, at least the zoom's line) and colours; the fill colour
    // of the mode (body colour, or the border colour for a border fill).
    let style_line = |st: &SymStyle, base: Stroke| -> Stroke {
        let width = st.width.map_or(base.width, |w| (w * SUB_PER_U * v.zoom).max(1.0));
        Stroke::new(width, st.line_color.map_or(base.color, rgba))
    };
    let fill_of = |st: &SymStyle, filled: bool| -> Option<Color32> {
        match st.fill_mode(filled) {
            FillMode::None => None,
            FillMode::Body => Some(st.fill_color.map_or(ink.fill, rgba)),
            FillMode::Border => Some(st.line_color.map_or(ink.line, rgba)),
        }
    };
    for g in &def.graphics {
        // The curves and a rectangle with round corners: their sampled outline (the schematic's geometry), filled
        // when closed and filled.
        if let Some((list, closed)) = g.curve_outline() {
            let (filled, st) = match g {
                SymGraphic::Rect { filled, style, .. } | SymGraphic::Ellipse { filled, style, .. } => (*filled, style),
                SymGraphic::EllArc { style, .. } | SymGraphic::Bezier { style, .. } => (false, style),
                _ => continue,
            };
            match pass {
                Pass::Fill if closed => {
                    if let Some(col) = fill_of(st, filled) {
                        super::obj_graphic::fill_polygon(p, &pts(&list), col);
                    }
                }
                Pass::Line if closed => {
                    p.add(Shape::closed_line(pts(&list), style_line(st, line)));
                }
                Pass::Line => {
                    p.add(Shape::line(pts(&list), style_line(st, line)));
                }
                _ => {}
            }
            continue;
        }
        match (g, pass) {
            (SymGraphic::Line { a, b, stroke: s, style: st }, Pass::Line) => {
                p.line_segment([q(a[0], a[1]), q(b[0], b[1])], style_line(st, stroke(*s)));
            }
            (
                SymGraphic::Polyline {
                    pts: list,
                    stroke: s,
                    style: st,
                },
                Pass::Line,
            ) => {
                p.add(Shape::line(pts(list), style_line(st, stroke(*s))));
            }
            (SymGraphic::Polygon { pts: list, filled, style: st }, _) => {
                // Symbol outlines can be concave: triangulated, not a convex fill.
                if let (Some(col), Pass::Fill) = (fill_of(st, *filled), pass) {
                    super::obj_graphic::fill_polygon(p, &pts(list), col);
                }
                if pass == Pass::Line {
                    p.add(Shape::closed_line(pts(list), style_line(st, line)));
                }
            }
            (
                SymGraphic::Rect {
                    min, max, filled, style: st, ..
                },
                _,
            ) => {
                let corners = [[min[0], min[1]], [max[0], min[1]], [max[0], max[1]], [min[0], max[1]]];
                if let (Some(col), Pass::Fill) = (fill_of(st, *filled), pass) {
                    p.add(Shape::convex_polygon(pts(&corners), col, Stroke::NONE));
                }
                if pass == Pass::Line {
                    p.add(Shape::closed_line(pts(&corners), style_line(st, line)));
                }
            }
            (SymGraphic::Circle { c, r, filled, style: st }, _) => {
                if let (Some(col), Pass::Fill) = (fill_of(st, *filled), pass) {
                    p.circle_filled(q(c[0], c[1]), r * v.zoom, col);
                }
                if pass == Pass::Line {
                    p.circle_stroke(q(c[0], c[1]), r * v.zoom, style_line(st, line));
                }
            }
            (
                SymGraphic::Arc {
                    c,
                    r,
                    start_deg,
                    end_deg,
                    style: st,
                },
                Pass::Line,
            ) => {
                const STEPS: usize = 24;
                let arc: Vec<[f32; 2]> = (0..=STEPS)
                    .map(|i| {
                        let a = (start_deg + (end_deg - start_deg) * i as f32 / STEPS as f32).to_radians();
                        [c[0] + r * a.cos(), c[1] + r * a.sin()]
                    })
                    .collect();
                p.add(Shape::line(pts(&arc), style_line(st, line)));
            }
            (
                SymGraphic::Text {
                    pos: tp,
                    text: t,
                    size,
                    align,
                    style: st,
                    rot: trot,
                    upright,
                    ..
                },
                Pass::Text,
            ) => {
                let shown = t.replace("{value}", value);
                if *upright {
                    // Kept upright at its point: the centre of its box turns and mirrors with the symbol, and the text
                    // is drawn centred on it, upright.
                    let local = super::part_text::upright_point(*tp, &shown, *size, *align, st.as_ref(), *trot);
                    let at = super::part_text::upright_on_sheet(local, [pos.x, pos.y], rot, flip);
                    let (h, vt) = super::part_text::UPRIGHT_ANCHOR;
                    let style = TextStyle {
                        align: h,
                        valign: vt,
                        ..st.clone().unwrap_or_default()
                    };
                    super::text_style::paint(p, v, pos2(at[0], at[1]), &shown, *size, ink.text, &style, 0);
                    continue;
                }
                let (h, vt) = text_anchor(*align, st.as_ref());
                let style = TextStyle {
                    align: h,
                    valign: vt,
                    ..st.clone().unwrap_or_default()
                };
                let at = pos + rot_v(vec2(tp[0] * flip[0], tp[1] * flip[1]), rot);
                super::text_style::paint(p, v, at, &shown, *size, ink.text, &style, *trot);
            }
            _ => {}
        }
    }
}

/// One net name of a power port as drawn: its anchor point, size, style and turn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PowerText {
    pub at: Pos2,
    pub size: f32,
    pub style: TextStyle,
    pub rot: u8,
}

/// Where the net names of a power port at `pos` turned by `rot` are drawn, in the port's own `look` when it has one
/// (its size, else the port's height), else horizontal on the side of the body (`part_text::power_name_spots`). The
/// sheet and the placement preview both draw through this, so a port being placed shows its name where it will be.
pub(crate) fn power_port_texts(def: &SymbolDef, pos: Pos2, rot: u8, look: Option<&TextStyle>) -> Vec<PowerText> {
    // The colour of the name in the symbol (Power Port Symbols > Name colour); a part's own look keeps its colour.
    let name_colour = crate::power_ports::name_colour(def);
    super::part_text::power_name_spots(def, [pos.x, pos.y], rot)
        .into_iter()
        .map(|spot| {
            let at = pos2(spot.at[0], spot.at[1]);
            match look {
                Some(look) => {
                    let mut style = look.clone();
                    style.color = style.color.or(name_colour);
                    // A name kept upright at its point stays centred on it, upright, in any look.
                    let rot = if spot.upright {
                        (style.align, style.valign) = spot.legacy;
                        0
                    } else {
                        spot.rot
                    };
                    PowerText {
                        at,
                        size: super::text_style::size_or(Some(look), spot.size),
                        style,
                        rot,
                    }
                }
                None => PowerText {
                    at,
                    size: spot.size,
                    style: TextStyle {
                        align: spot.legacy.0,
                        valign: spot.legacy.1,
                        color: name_colour,
                        ..TextStyle::default()
                    },
                    rot: 0,
                },
            }
        })
        .collect()
}

/// Draws a power port the way the sheet and the placement preview both show it: the shape with no value text, then
/// the net name `value` at the places of `power_port_texts`, in the port's text colour. Only the text pass paints the name.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_power_port(
    p: &Painter,
    v: &View,
    def: &SymbolDef,
    pos: Pos2,
    rot: u8,
    flip: [f32; 2],
    ink: &Ink,
    value: &str,
    pass: Pass,
    look: Option<&TextStyle>,
    show_name: bool,
) {
    draw_symbol_pass(p, v, def, pos, rot, flip, ink, "", pass);
    if pass != Pass::Text || !show_name {
        return;
    }
    for t in power_port_texts(def, pos, rot, look) {
        super::text_style::paint(p, v, t.at, value, t.size, ink.text, &t.style, t.rot);
    }
}

/// One pass (`Pass`) of a placed part: its body fill, its lines (pins, outline, the DNP cross), or its
/// texts (designator, comment column, power net names, the value).
pub(super) fn draw_part_pass(p: &Painter, v: &View, sheet: &Sheet, part: &Part, c: &SchColors, pass: Pass) {
    let Some(full) = sheet.symbol_of(part) else { return };
    // Only the pins and graphics of this part's unit are drawn (the whole symbol for a single-part one).
    let mut owned = full.view(part.alt, part.part);
    // A pin hidden by its part's override (Properties > Pins) is not drawn; its connection stays (see `netlist`).
    if part.pin_overrides.iter().any(|o| o.hidden == Some(true)) {
        owned
            .to_mut()
            .pins
            .retain(|pd| !super::props_part_pins::pin_hidden(false, super::props_part_pins::override_of(&part.pin_overrides, &pd.number)));
    }
    let def: &SymbolDef = &owned;
    if !on_screen(p, v, world_bbox(sheet, part)) {
        return;
    }
    let pos = p2(part.pos);
    let style = def.power;
    let rail = matches!(style, Some(PowerStyle::Ground | PowerStyle::Power));
    let mut ink = if rail {
        Ink {
            line: c.power,
            fill: c.body_fill,
            pin: c.power,
            text: c.power,
        }
    } else {
        // Per-part overrides (Properties > Graphical) replace the sheet's body and pin colours for this part only.
        let ov = part.colours;
        let col = |o: Option<[u8; 3]>, d: Color32| o.map_or(d, |[r, g, b]| Color32::from_rgb(r, g, b));
        Ink {
            line: col(ov.line, c.body_line),
            fill: col(ov.fill, c.body_fill),
            pin: col(ov.pin, c.pin),
            text: c.val,
        }
    };
    // A power port's own line colour (Power Port Symbols) takes its lines and pin; its default is the power colour.
    if let (Some(_), Some(line)) = (style, def.line_color) {
        ink.line = rgba(line);
        ink.pin = rgba(line);
    }
    // Comment and parameter values may name project parameters ([Name]); designators are not expanded.
    let scope = &sheet.param_scope;
    let flip = super::geom::part_flip(part);
    // Only the text pass draws the value, so the other passes do not expand it.
    let value = if pass == Pass::Text {
        crate::project::params::expand(&part.value, scope)
    } else {
        String::new()
    };
    if style.is_some() {
        // The part's own look for its net name, resolved to the sheet's font (none: the power port's default).
        let look = part.name_style.as_ref().map(|l| super::text_style::in_font(l, &sheet.doc_font).into_owned());
        draw_power_port(p, v, def, pos, part.rot, flip, &ink, &value, pass, look.as_ref(), !part.hide_net_name);
        return;
    }
    draw_symbol_pass(p, v, def, pos, part.rot, flip, &ink, &value, pass);
    let bb = world_bbox(sheet, part);
    if pass == Pass::Line {
        for (a, b) in super::part_text::cross_segments(sheet.bom_type_of(part), [bb.min.x, bb.min.y], [bb.max.x, bb.max.y]) {
            let [r, g, bl] = super::part_text::CROSS_RGB;
            wline(
                p,
                v,
                pos2(a[0], a[1]),
                pos2(b[0], b[1]),
                Stroke::new((1.6 * v.zoom).clamp(1.0, 3.0), Color32::from_rgb(r, g, bl)),
            );
        }
    }
    if pass != Pass::Text {
        return;
    }
    // Symbols with more than two pins (ICs) get their designator and value beside the body; shown
    // parameters follow the comment in a column.
    // The designator and the comment column: their default spots, moved by their own offsets, in their own looks.
    let (des_spot, com_spot) = super::part_text::spots_of(part, def.pins.len(), [bb.min.x, bb.min.y], [bb.max.x, bb.max.y]);
    let (des_style, des_at) = super::part_text::placed_at(part, des_spot, super::part_text::PartTextKind::Designator);
    let (com_style, com_at) = super::part_text::placed_at(part, com_spot, super::part_text::PartTextKind::Comment);
    let (des_style, com_style) = (
        super::text_style::in_font(&des_style, &sheet.doc_font).into_owned(),
        super::text_style::in_font(&com_style, &sheet.doc_font).into_owned(),
    );
    if let Some(d) = super::part_text::designator_text(part) {
        let at = pos2(des_at[0], des_at[1]);
        let rot = super::part_text::rot_of(part, super::part_text::PartTextKind::Designator);
        super::text_style::paint(p, v, at, &d, super::text_style::size_or(Some(&des_style), 8.0), c.des, &des_style, rot);
    }
    // The lines of the comment column stack in the column's own frame (turned with its text).
    let com_rot = super::part_text::rot_of(part, super::part_text::PartTextKind::Comment);
    for (k, line) in super::part_text::comment_lines(part).into_iter().enumerate() {
        let line = crate::project::params::expand(line, scope);
        let step = rot_v(vec2(0.0, k as f32 * super::part_text::LINE_STEP), com_rot);
        let at = pos2(com_at[0] + step.x, com_at[1] + step.y);
        super::text_style::paint(p, v, at, &line, super::text_style::size_or(Some(&com_style), 8.0), c.val, &com_style, com_rot);
    }
}

pub(super) fn draw_frame(p: &Painter, v: &View, sheet: &Sheet, c: &SchColors, visible: Rect, name: &str, tb: Option<&super::title_block::TbSource>) {
    // The template's scale: the frame and the block keep their size on paper while the content follows U.
    let k = tb.map_or(1.0, |s| s.k);
    let paper = paper_rect(sheet, k);
    // The frame of the sheet's template when it draws one (style and margin), else the sheet's own zones.
    let b = super::title_block::border_for(tb, sheet);
    let outer = paper.shrink(b.outer);
    let inner = paper.shrink(b.inner);

    if sheet.show_grid {
        // Only the visible part of the work area: inside the frame, or the paper when the frame draws no inner
        // line (the same area the template editor shows). A step of several grid units when the grid is too fine.
        let area = if b.draw_inner { inner } else { paper };
        let vis = visible.intersect(area);
        if vis.is_positive() {
            let g = grid_step(v.zoom, sheet.grid, GRID_MIN_PX);
            // The lines pass through the grid origin of the template, or of the sheet's own page settings without one.
            let og = tb
                .map_or(sheet.page.grid_origin.unwrap_or(GridOrigin::TopLeft), |s| s.tpl.grid_origin)
                .point([paper.width(), paper.height()]);
            let s = Stroke::new(1.0_f32, c.grid);
            let (xs, ys) = super::title_block::grid_lines(paper, pos2(og[0], og[1]), g, vis);
            for x in xs {
                wline(p, v, pos2(x, vis.min.y), pos2(x, vis.max.y), s);
            }
            for y in ys {
                wline(p, v, pos2(vis.min.x, y), pos2(vis.max.x, y), s);
            }
        }
    }

    if !sheet.show_border {
        return;
    }
    // The sheet border (frame lines, zone marks and labels) in its colour: the sheet's, else the template's, else black.
    let thin = Stroke::new(1.0_f32, c.border);
    let [fr, fg, fb] = super::title_block::border_rgb(tb, sheet);
    let frame = Color32::from_rgb(fr, fg, fb);
    let edge = Stroke::new(1.0_f32, frame);
    if b.draw_outer {
        outline(p, v, outer, edge);
    }
    if b.draw_inner {
        outline(p, v, inner, edge);
    }
    if let Some([cols, rows]) = b.zones {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let w = inner.width() / cols as f32;
        for i in 0..cols {
            let x0 = inner.min.x + w * i as f32;
            if i > 0 {
                wline(p, v, pos2(x0, outer.min.y), pos2(x0, inner.min.y), edge);
                wline(p, v, pos2(x0, inner.max.y), pos2(x0, outer.max.y), edge);
            }
            let label = (i + 1).to_string();
            wtext(
                p,
                v,
                pos2(x0 + w / 2.0, (outer.min.y + inner.min.y) / 2.0),
                Align2::CENTER_CENTER,
                &label,
                9.0 * k,
                frame,
            );
            wtext(
                p,
                v,
                pos2(x0 + w / 2.0, (outer.max.y + inner.max.y) / 2.0),
                Align2::CENTER_CENTER,
                &label,
                9.0 * k,
                frame,
            );
        }
        let h = inner.height() / rows as f32;
        for i in 0..rows {
            let y0 = inner.min.y + h * i as f32;
            if i > 0 {
                wline(p, v, pos2(outer.min.x, y0), pos2(inner.min.x, y0), edge);
                wline(p, v, pos2(inner.max.x, y0), pos2(outer.max.x, y0), edge);
            }
            let idx = if sheet.origin_upper { i } else { rows - 1 - i };
            let letter = ((b'A' + (idx % 26) as u8) as char).to_string();
            wtext(
                p,
                v,
                pos2((outer.min.x + inner.min.x) / 2.0, y0 + h / 2.0),
                Align2::CENTER_CENTER,
                &letter,
                9.0 * k,
                frame,
            );
            wtext(
                p,
                v,
                pos2((outer.max.x + inner.max.x) / 2.0, y0 + h / 2.0),
                Align2::CENTER_CENTER,
                &letter,
                9.0 * k,
                frame,
            );
        }
    }

    // The project's sheet template, when it has one; otherwise the built-in block below.
    if let Some(src) = tb {
        let work = ([inner.min.x, inner.min.y], [inner.max.x, inner.max.y]);
        super::title_block::draw(p, v, src, work, c.paper, c.border, c.label);
        return;
    }

    // Title block with a logo placeholder on the left (hidden when the sheet hides its block).
    if sheet.page.show_title_block == Some(false) {
        return;
    }
    // The block sits in the sheet's corner (bottom right unless the sheet moves it).
    let (bmin, bmax) = super::title_block::builtin_block_rect(
        sheet.page.sheet_corner.unwrap_or(TbAnchor::BottomRight),
        ([inner.min.x, inner.min.y], [inner.max.x, inner.max.y]),
    );
    let tb = Rect::from_min_max(pos2(bmin[0], bmin[1]), pos2(bmax[0], bmax[1]));
    p.rect_filled(Rect::from_min_max(v.to_screen(tb.min), v.to_screen(tb.max)), 0.0, c.paper);
    outline(p, v, tb, thin);
    let (x, y) = (tb.min.x, tb.min.y);
    let logo = Rect::from_min_max(pos2(x + 8.0, y + 8.0), pos2(x + 112.0, y + 62.0));
    p.rect_filled(
        Rect::from_min_max(v.to_screen(logo.min), v.to_screen(logo.max)),
        3.0 * v.zoom,
        Color32::from_rgb(0xe4, 0xe8, 0xee),
    );
    wtext(p, v, logo.center(), Align2::CENTER_CENTER, "LOGO", 14.0, Color32::from_rgb(0x90, 0x98, 0xa8));
    wline(p, v, pos2(x + 120.0, y), pos2(x + 120.0, y + 70.0), thin);
    wline(p, v, pos2(x + 200.0, y), pos2(x + 200.0, y + 70.0), thin);
    wline(p, v, pos2(x, y + 70.0), pos2(tb.max.x, y + 70.0), thin);
    wline(p, v, pos2(x, y + 130.0), pos2(tb.max.x, y + 130.0), thin);
    for (i, (t, key)) in [("Drawn by", "DrawnBy"), ("Checked by", "CheckedBy"), ("Approved by", "ApprovedBy")]
        .iter()
        .enumerate()
    {
        let yy = y + 4.0 + i as f32 * 22.0;
        wtext(p, v, pos2(x + 204.0, yy), Align2::LEFT_TOP, t, 6.0, c.border);
        let val = sheet.params.get(*key).map(String::as_str).unwrap_or("*");
        if val != "*" {
            wtext(p, v, pos2(x + 260.0, yy), Align2::LEFT_TOP, val, 7.0, c.label);
        }
        wline(p, v, pos2(x + 200.0, yy + 18.0), pos2(tb.max.x, yy + 18.0), thin);
    }
    let date = chrono::Local::now().format("%d/%m/%Y").to_string();
    wtext(p, v, pos2(x + 124.0, y + 4.0), Align2::LEFT_TOP, "Date", 6.0, c.border);
    wtext(p, v, pos2(x + 124.0, y + 20.0), Align2::LEFT_TOP, &date, 8.0, c.label);
    wtext(p, v, pos2(x + 124.0, y + 40.0), Align2::LEFT_TOP, "Project", 6.0, c.border);
    wtext(p, v, pos2(x + 124.0, y + 52.0), Align2::LEFT_TOP, &sheet.title, 7.0, c.label);
    wtext(p, v, pos2(x + 4.0, y + 73.0), Align2::LEFT_TOP, "Title", 6.0, c.border);
    wtext(p, v, pos2(x + 8.0, y + 104.0), Align2::LEFT_CENTER, name, 22.0, c.label);
    let (pw, ph) = sheet.paper_size_mm();
    let _ = (pw, ph);
    wtext(
        p,
        v,
        pos2(x + 4.0, y + 134.0),
        Align2::LEFT_TOP,
        &format!("Size  {}", sheet.paper),
        6.0,
        c.border,
    );
    wtext(p, v, pos2(x + 120.0, y + 134.0), Align2::LEFT_TOP, "Rev  1", 6.0, c.border);
    wtext(p, v, pos2(x + 260.0, y + 134.0), Align2::LEFT_TOP, "Sheet  1  of  1", 6.0, c.border);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_step_is_the_grid_or_a_1_2_5_multiple_at_least_six_pixels_apart() {
        // Zoomed in: every grid line.
        assert_eq!(grid_step(40.0, 1.0, GRID_MIN_PX), 1.0);
        // 1 px lines: 10 units apart (2, 5 and 10 tried in turn; 5 px is too close).
        assert_eq!(grid_step(1.0, 1.0, GRID_MIN_PX), 10.0);
        assert_eq!(grid_step(0.5, 1.0, GRID_MIN_PX), 20.0);
        // Multiples keep the grid's own origin: a multiple of the grid, never a different pitch.
        let s = grid_step(1.0, 2.5, GRID_MIN_PX);
        assert_eq!(s, 12.5);
        for (z, g) in [(0.01_f32, 1.0_f32), (0.3, 2.5), (2.0, 25.0), (7.0, 0.5)] {
            let s = grid_step(z, g, GRID_MIN_PX);
            assert!((s / g - (s / g).round()).abs() < 1e-4, "{s} not a multiple of {g}");
            assert!(z * s >= GRID_MIN_PX, "lines {s} units apart at zoom {z}");
        }
    }

    #[test]
    fn a_box_is_seen_only_near_the_clip_rect() {
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        // Inside, and just outside within the slack (40 px + 24 units at zoom 1).
        assert!(rect_seen(clip, Rect::from_min_max(pos2(20.0, 20.0), pos2(30.0, 30.0)), 1.0));
        assert!(rect_seen(clip, Rect::from_min_max(pos2(120.0, 50.0), pos2(130.0, 60.0)), 1.0));
        // Far away: skipped.
        assert!(!rect_seen(clip, Rect::from_min_max(pos2(300.0, 300.0), pos2(310.0, 310.0)), 1.0));
        // Text slack grows with the zoom: 40 px + 24 units, i.e. 64 px at zoom 1 and 136 px at zoom 4.
        let far = Rect::from_min_max(pos2(230.0, 20.0), pos2(240.0, 30.0));
        assert!(!rect_seen(clip, far, 1.0));
        assert!(rect_seen(clip, far, 4.0));
    }

    #[test]
    fn a_vertical_pin_text_is_turned_and_a_level_one_is_not() {
        // A pin pointing +x: its number is level and above the line; turned a quarter it is vertical and
        // its number is turned, to the left of the line.
        let pin = PinDef {
            number: "7".into(),
            name: "CLK".into(),
            ptype: PinType::Input,
            pos: [0.0, 0.0],
            len: 10.0,
            dir: 0,
            show_number: true,
            show_name: true,
            part: 0,
        };
        let level = pin_number_place(&pin, 0);
        assert!(!level.turned && level.at == [5.0, -1.0]);
        let vertical = pin_number_place(&pin, 1);
        assert!(vertical.turned && vertical.at == [-1.0, 5.0], "{vertical:?}");
    }
}

#[cfg(test)]
mod pass_tests {
    use super::*;
    use eframe::egui::{Context, LayerId, RawInput};

    /// What a painted shape is for the pass order: a text, a filled area, or a line.
    #[derive(Debug, PartialEq, Clone, Copy)]
    enum Kind {
        Text,
        Fill,
        Line,
    }

    /// A symbol with a filled body that holds a pin name and a number, a filled circle, a line and a
    /// text graphic: the case where a fill used to cover a name.
    fn boxed_symbol() -> SymbolDef {
        SymbolDef {
            name: "Boxed".into(),
            description: String::new(),
            prefix: "U".into(),
            default_value: String::new(),
            power: None,
            parts: 1,
            bbox: [[0.0, 0.0], [20.0, 10.0]],
            part_offsets: vec![],
            alt0_name: String::new(),
            alternates: vec![],
            pins: vec![PinDef {
                number: "1".into(),
                name: "VCC".into(),
                ptype: PinType::Input,
                pos: [0.0, 5.0],
                len: 4.0,
                dir: 0,
                show_number: true,
                show_name: true,
                part: 0,
            }],
            graphics: vec![
                SymGraphic::Rect {
                    min: [4.0, 0.0],
                    max: [20.0, 10.0],
                    filled: true,
                    r: 0.0,
                    style: Default::default(),
                },
                SymGraphic::Circle {
                    c: [12.0, 5.0],
                    r: 2.0,
                    filled: true,
                    style: Default::default(),
                },
                SymGraphic::Line {
                    a: [4.0, 0.0],
                    b: [4.0, 10.0],
                    stroke: SymStroke::Line,
                    style: Default::default(),
                },
                SymGraphic::Text {
                    pos: [10.0, 2.0],
                    text: "{value}".into(),
                    size: 6.0,
                    align: TextAlign::CenterCenter,
                    style: None,
                    part: 0,
                    rot: 0,
                    upright: false,
                },
            ],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        }
    }

    /// The kinds of the shapes a symbol paints, in paint order, with every pass drawn.
    fn painted_order(def: &SymbolDef) -> Vec<Kind> {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            ..RawInput::default()
        };
        let mut kinds = vec![];
        let ink = Ink {
            line: Color32::BLACK,
            fill: Color32::YELLOW,
            pin: Color32::BLACK,
            text: Color32::BLACK,
        };
        let _ = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            let view = View {
                origin: pos2(100.0, 100.0),
                zoom: 4.0,
            };
            draw_symbol(&painter, &view, def, pos2(0.0, 0.0), 0, &ink, "10k");
            kinds = ctx.graphics(|g| {
                g.get(LayerId::background())
                    .map(|list| {
                        list.all_entries()
                            .map(|cs| match &cs.shape {
                                Shape::Text(_) => Kind::Text,
                                // glyphs sample the font atlas; plain fills use its white texel
                                Shape::Mesh(m) if m.vertices.iter().any(|v| v.uv != eframe::egui::epaint::WHITE_UV) => Kind::Text,
                                Shape::Mesh(_) => Kind::Fill,
                                Shape::Path(ps) if ps.fill != Color32::TRANSPARENT => Kind::Fill,
                                _ => Kind::Line,
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            });
        });
        kinds
    }

    #[test]
    fn every_fill_is_painted_before_every_line_and_every_text_last() {
        let kinds = painted_order(&boxed_symbol());
        assert!(kinds.contains(&Kind::Text), "the names and the text are painted: {kinds:?}");
        assert!(kinds.contains(&Kind::Fill), "the bodies are painted: {kinds:?}");
        let last_fill = kinds.iter().rposition(|k| *k == Kind::Fill).unwrap();
        let first_line = kinds.iter().position(|k| *k == Kind::Line).unwrap();
        let last_line = kinds.iter().rposition(|k| *k == Kind::Line).unwrap();
        let first_text = kinds.iter().position(|k| *k == Kind::Text).unwrap();
        assert!(last_fill < first_line, "no fill after a line: {kinds:?}");
        assert!(last_line < first_text, "no line after a text: {kinds:?}");
    }
}

#[cfg(test)]
mod upright_paint_tests {
    use super::*;
    use eframe::egui::{Context, LayerId, RawInput};

    /// A symbol with one text, "WWW" (wider than tall), anchored at its left middle 20 to the right of the origin.
    fn tagged(upright: bool) -> SymbolDef {
        let mut d = crate::sheet::obj_directive::blank("Tag");
        let st = TextStyle {
            align: TbAlign::Left,
            valign: TbVAlign::Middle,
            ..TextStyle::default()
        };
        d.graphics.push(SymGraphic::Text {
            pos: [20.0, 0.0],
            text: "WWW".into(),
            size: 8.0,
            align: TextAlign::LeftCenter,
            style: Some(st),
            part: 0,
            rot: 0,
            upright,
        });
        d
    }

    /// The box (screen) of the glyphs `def` paints at `pos`, turned `rot` and mirrored `flip`.
    fn glyph_box(def: &SymbolDef, rot: u8, flip: [f32; 2], v: &View) -> Rect {
        let ctx = Context::default();
        crate::ui_kit::setup_fonts(&ctx);
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 1200.0))),
            ..RawInput::default()
        };
        let mut r = Rect::NOTHING;
        let ink = Ink {
            line: Color32::BLACK,
            fill: Color32::YELLOW,
            pin: Color32::BLACK,
            text: Color32::BLACK,
        };
        let _ = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            draw_symbol_flipped(&painter, v, def, pos2(100.0, 100.0), rot, flip, &ink, "");
            ctx.graphics(|g| {
                for cs in g.get(LayerId::background()).map(|l| l.all_entries().collect::<Vec<_>>()).unwrap_or_default() {
                    match &cs.shape {
                        Shape::Text(t) => r = r.union(t.visual_bounding_rect()),
                        Shape::Mesh(m) => m.vertices.iter().for_each(|vx| r.extend_with(vx.pos)),
                        _ => {}
                    }
                }
            });
        });
        r
    }

    /// Painted on the sheet, an upright text is level (wider than tall) and its centre is the turned centre of its box
    /// at every turn and mirror; the plain text is turned with nothing (it stays level too) but its centre is not there.
    #[test]
    fn an_upright_text_is_painted_level_and_centred_on_its_turned_point() {
        let v = View {
            origin: pos2(300.0, 300.0),
            zoom: 4.0,
        };
        let def = tagged(true);
        let SymGraphic::Text {
            pos,
            text,
            size,
            align,
            style,
            rot: trot,
            ..
        } = &def.graphics[0]
        else {
            panic!()
        };
        let local = super::super::part_text::upright_point(*pos, text, *size, *align, style.as_ref(), *trot);
        let tol = 8.0 * v.zoom * 0.35;
        for rot in 0..4u8 {
            for flip in [[1.0, 1.0], [-1.0, 1.0], [1.0, -1.0]] {
                let b = glyph_box(&def, rot, flip, &v);
                assert!(b.width() > b.height(), "rot {rot} flip {flip:?}: the text is level: {b:?}");
                let at = super::super::part_text::upright_on_sheet(local, [100.0, 100.0], rot, flip);
                let want = v.to_screen(pos2(at[0], at[1]));
                assert!(b.center().distance(want) < tol, "rot {rot} flip {flip:?}: {:?} vs {want:?}", b.center());
            }
        }
        // The plain text at a half turn: anchored at its turned point, it reaches away from the symbol's side.
        let plain = glyph_box(&tagged(false), 2, [1.0, 1.0], &v);
        let at = super::super::part_text::upright_on_sheet(local, [100.0, 100.0], 2, [1.0, 1.0]);
        assert!(
            plain.center().distance(v.to_screen(pos2(at[0], at[1]))) > tol * 2.0,
            "the plain text leaves the point"
        );
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    use eframe::egui::{CentralPanel, Context, RawInput};

    /// The bounds (sheet units, zoom 1) of every shape `draw_frame` paints for `sheet` without a project template.
    fn painted_bounds(sheet: &Sheet) -> Vec<Rect> {
        let ctx = Context::default();
        // A screen as big as the sheet, so the painter's clip keeps every text of the block.
        let input = || RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(4000.0, 4000.0))),
            ..RawInput::default()
        };
        // The first pass sets up the fonts; the text is laid out in the second.
        let _ = ctx.run(input(), |_| {});
        let c = SchColors::new(sheet);
        let view = View {
            origin: pos2(0.0, 0.0),
            zoom: 1.0,
        };
        let visible = Rect::from_min_size(pos2(0.0, 0.0), vec2(4000.0, 4000.0));
        let out = ctx.run(input(), |ctx| {
            CentralPanel::default().show(ctx, |ui| draw_frame(ui.painter(), &view, sheet, &c, visible, "Main", None));
        });
        // Scaled text is painted as a mesh, so the bounds of the shapes are read, not their text.
        let mut bounds = vec![];
        for c in &out.shapes {
            bounds.push(c.shape.visual_bounding_rect());
        }
        bounds
    }

    /// The built-in block of `sheet` at zoom 1, in sheet units: its box, shrunk so that edges do not count.
    fn block_box(sheet: &Sheet) -> Rect {
        let paper = paper_rect(sheet, 1.0);
        let b = crate::sheet::title_block::border_for(None, sheet);
        let inner = ([paper.min.x + b.inner, paper.min.y + b.inner], [paper.max.x - b.inner, paper.max.y - b.inner]);
        let (min, max) = crate::sheet::title_block::builtin_block_rect(sheet.page.sheet_corner.unwrap_or(TbAnchor::BottomRight), inner);
        Rect::from_min_max(pos2(min[0], min[1]), pos2(max[0], max[1])).shrink(2.0)
    }

    /// The entries of `a` that `b` does not have (as a multiset of shape bounds).
    fn only_in(a: &[Rect], b: &[Rect]) -> Vec<Rect> {
        let mut rest = b.to_vec();
        let mut out = vec![];
        for r in a {
            match rest.iter().position(|x| x == r) {
                Some(i) => {
                    rest.swap_remove(i);
                }
                None => out.push(*r),
            }
        }
        out
    }

    #[test]
    fn a_hidden_built_in_block_paints_nothing_and_the_frame_stays() {
        // No grid: its lines cross the block's area and are not part of the block.
        let shown_sheet = Sheet {
            show_grid: false,
            ..Sheet::default()
        };
        let mut hidden_sheet = shown_sheet.clone();
        hidden_sheet.page.show_title_block = Some(false);
        let (shown, hidden) = (painted_bounds(&shown_sheet), painted_bounds(&hidden_sheet));
        let gone = only_in(&shown, &hidden);
        assert!(!gone.is_empty(), "hiding the block paints less");
        let block = block_box(&shown_sheet);
        assert!(gone.iter().all(|r| r.intersects(block)), "only the block's shapes go: {gone:?}");
        assert!(only_in(&hidden, &shown).is_empty(), "nothing new is painted");
    }

    #[test]
    fn the_built_in_block_moves_to_the_corner_the_sheet_names() {
        let bottom_right_sheet = Sheet {
            show_grid: false,
            ..Sheet::default()
        };
        let mut top_left_sheet = bottom_right_sheet.clone();
        top_left_sheet.page.sheet_corner = Some(TbAnchor::TopLeft);
        let (br, tl) = (painted_bounds(&bottom_right_sheet), painted_bounds(&top_left_sheet));
        let (bottom_right, top_left) = (block_box(&bottom_right_sheet), block_box(&top_left_sheet));
        let left_behind = only_in(&br, &tl);
        let arrived = only_in(&tl, &br);
        assert!(!left_behind.is_empty() && !arrived.is_empty(), "the block changed place");
        assert!(left_behind.iter().all(|r| r.intersects(bottom_right)), "the old place is empty");
        assert!(arrived.iter().all(|r| r.intersects(top_left)), "the block is in the top-left corner");
    }
}

#[cfg(test)]
mod look_tests {
    use super::*;
    use crate::model::{builtin_symbol, Part, Sheet};
    use eframe::egui::epaint::{ColorMode, PathShape};
    use eframe::egui::{Context, LayerId, RawInput, Shape};

    /// The shapes a paint closure draws on the background layer, in paint order.
    fn shapes_of(paint: impl FnOnce(&Painter)) -> Vec<Shape> {
        let ctx = Context::default();
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0))),
            ..RawInput::default()
        };
        let mut out = vec![];
        let mut paint = Some(paint);
        let _ = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            if let Some(f) = paint.take() {
                f(&painter);
            }
            out = ctx.graphics(|g| {
                g.get(LayerId::background())
                    .map(|list| list.all_entries().map(|cs| cs.shape.clone()).collect())
                    .unwrap_or_default()
            });
        });
        out
    }

    /// The line segments (outlines and pins) of a painted pass: their colours and widths.
    fn segments(shapes: &[Shape]) -> Vec<(Color32, f32)> {
        shapes
            .iter()
            .filter_map(|s| match s {
                Shape::LineSegment { stroke, .. } => Some((stroke.color, stroke.width)),
                Shape::Path(PathShape { stroke, fill, .. }) if stroke.width > 0.0 && *fill == Color32::TRANSPARENT => match stroke.color {
                    ColorMode::Solid(c) => Some((c, stroke.width)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    /// A power port of `sheet` placed at the origin, drawn through `draw_part_pass` for `pass`.
    fn paint_port(sheet: &Sheet, pass: Pass) -> Vec<Shape> {
        let part = Part {
            symbol: "Ground Port".into(),
            ..Default::default()
        };
        let c = SchColors::new(sheet);
        let v = View {
            origin: pos2(400.0, 300.0),
            zoom: 1.0,
        };
        shapes_of(|p| draw_part_pass(p, &v, sheet, &part, &c, pass))
    }

    #[test]
    fn a_power_port_line_colour_takes_its_outlines_and_pin() {
        let mut sheet = Sheet::default();
        let mut def = builtin_symbol("Ground Port").unwrap();
        sheet.symbols.insert("Ground Port".into(), def.clone());
        let plain = segments(&paint_port(&sheet, Pass::Line));
        assert!(!plain.is_empty(), "the port is drawn");
        assert!(
            plain.iter().all(|(col, _)| *col == SchColors::new(&sheet).power),
            "the power colour by default: {plain:?}"
        );
        def.line_color = Some([0x10, 0x90, 0x30, 0xff]);
        sheet.symbols.insert("Ground Port".into(), def);
        let coloured = segments(&paint_port(&sheet, Pass::Line));
        assert_eq!(coloured.len(), plain.len(), "the same lines and the pin");
        assert!(coloured.iter().all(|(col, _)| *col == rgba([0x10, 0x90, 0x30, 0xff])), "{coloured:?}");
    }

    #[test]
    fn a_power_port_line_width_sets_the_width_of_its_outlines() {
        let mut sheet = Sheet::default();
        let mut def = builtin_symbol("Ground Port").unwrap();
        sheet.symbols.insert("Ground Port".into(), def.clone());
        let before = segments(&paint_port(&sheet, Pass::Line));
        assert!(!before.is_empty());
        crate::power_ports::set_line_width(&mut def, Some(0.5));
        sheet.symbols.insert("Ground Port".into(), def);
        let after = segments(&paint_port(&sheet, Pass::Line));
        // 0.5 U at zoom 1 is 5 px; the pins keep the zoom's line.
        assert!(after.iter().any(|(_, w)| (*w - 5.0).abs() < 1e-3), "{after:?}");
        assert!(before.iter().all(|(_, w)| *w < 2.0), "the default line is the zoom's: {before:?}");
    }

    #[test]
    fn a_power_port_name_colour_is_the_colour_of_its_net_name() {
        let mut def = builtin_symbol("Ground Port").unwrap();
        assert!(power_port_texts(&def, pos2(0.0, 0.0), 0, None).iter().all(|t| t.style.color.is_none()));
        crate::power_ports::set_name_colour(&mut def, Some([0x20, 0x40, 0xe0, 0xff]));
        let texts = power_port_texts(&def, pos2(0.0, 0.0), 0, None);
        assert!(!texts.is_empty());
        assert!(texts.iter().all(|t| t.style.color == Some([0x20, 0x40, 0xe0, 0xff])), "{texts:?}");
        // A part's own name look keeps its colour; one without a colour takes the symbol's.
        let look = TextStyle {
            color: Some([1, 2, 3, 255]),
            ..TextStyle::default()
        };
        assert!(power_port_texts(&def, pos2(0.0, 0.0), 0, Some(&look))
            .iter()
            .all(|t| t.style.color == Some([1, 2, 3, 255])));
        let bare = TextStyle::default();
        assert!(power_port_texts(&def, pos2(0.0, 0.0), 0, Some(&bare))
            .iter()
            .all(|t| t.style.color == Some([0x20, 0x40, 0xe0, 0xff])));
    }
}
