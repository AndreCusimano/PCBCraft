//! Schematic sheet as print primitives: the frame and title block as the editor draws them,
//! then wires, junctions, parts, net labels and the phase-2 objects. Sheet coordinates are in
//! units (1 unit = 0.254 mm); everything here is converted to millimetres.
//! Printing uses black on white: the editor's colours are not used, except the logo box.

use super::{label, Prim, Rgb, BOTTOM, CENTER_H, LEFT, MIDDLE, RIGHT, TOP};
use crate::model::*;
use crate::sheet_geom::title_block::{self, TbPrim, TbSource};

/// Millimetres per sheet unit.
#[cfg(test)]
const U: f64 = 0.254;
const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];
/// Red of the flag outlines and names (`sheet::flag::RED`).
const FLAG_RED: Rgb = crate::sheet_geom::flag::RED;
/// Line widths in mm.
const W_FRAME: f64 = 0.2;

/// Stroke width of a template line or shape in mm: its width in sheet units, or the thin frame line.
fn tb_width(w: f32, u: f64) -> f64 {
    if w <= 0.0 {
        W_FRAME
    } else {
        w as f64 * u
    }
}
const W_SYMBOL: f64 = 0.2;
const W_WIRE: f64 = 0.25;
const W_BUS: f64 = 0.6;
const W_OBJECT: f64 = 0.25;
const JUNCTION_R: f64 = 0.45;

/// Pin directions: 0 = +x, 1 = +y, 2 = -x, 3 = -y.
const DIR: [(f32, f32); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];

fn mm(p: [f32; 2], u: f64) -> [f64; 2] {
    [p[0] as f64 * u, p[1] as f64 * u]
}

/// Turns a unit vector by `r` quarter turns with the sense of `sheet::rot_v`.
fn rot_q(v: [f32; 2], r: u8) -> [f32; 2] {
    match r % 4 {
        0 => v,
        1 => [-v[1], v[0]],
        2 => [-v[0], -v[1]],
        _ => [v[1], -v[0]],
    }
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

/// Distance from `p` to the segment `a`..`b`.
fn seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + ab[0] * t, a[1] + ab[1] * t];
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Junction dots to print: explicit ones, a wire end on the middle of another wire (a T), and a
/// point where three or more wire ends meet. Wires that only cross get no dot (not connected).
pub(super) fn junction_points(sheet: &Sheet) -> Vec<[f32; 2]> {
    let mut cand: Vec<[f32; 2]> = vec![];
    for (i, w) in sheet.wires.iter().enumerate() {
        let (Some(first), Some(last)) = (w.points.first(), w.points.last()) else {
            continue;
        };
        for e in [*first, *last] {
            let on_other = sheet.wires.iter().enumerate().filter(|(j, _)| *j != i).any(|(_, o)| {
                o.points
                    .windows(2)
                    .any(|s| seg_dist(e, s[0], s[1]) < 0.5 && dist(e, s[0]) > 0.5 && dist(e, s[1]) > 0.5)
            });
            if on_other {
                cand.push(e);
            }
        }
    }
    let ends: Vec<[f32; 2]> = sheet
        .wires
        .iter()
        .flat_map(|w| [w.points.first().copied(), w.points.last().copied()])
        .flatten()
        .collect();
    for e in &ends {
        if ends.iter().filter(|o| dist(**o, *e) < 0.5).count() >= 3 {
            cand.push(*e);
        }
    }
    cand.extend(sheet.junctions.iter().map(|j| j.pos));
    let mut out: Vec<[f32; 2]> = vec![];
    for c in cand {
        if !out.iter().any(|o| dist(*o, c) < 0.5) {
            out.push(c);
        }
    }
    out
}

/// Accumulates the primitives of one sheet.
struct Sp {
    out: Vec<Prim>,
    /// Millimetres per sheet unit of this sheet (0.254 unless its template has another U).
    u: f64,
}

impl Sp {
    fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f64, color: Rgb) {
        self.out.push(Prim::Line {
            a: mm(a, self.u),
            b: mm(b, self.u),
            width,
            color,
        });
    }

    fn path(&mut self, pts: &[[f32; 2]], width: f64, color: Rgb, closed: bool) {
        if pts.len() >= 2 {
            self.out.push(Prim::Polyline {
                pts: pts.iter().map(|p| mm(*p, self.u)).collect(),
                width,
                color,
                closed,
            });
        }
    }

    /// A polygon: filled with `fill` (when given) and outlined in black.
    fn shape(&mut self, pts: &[[f32; 2]], fill: Option<Rgb>, outline: bool, width: f64) {
        if pts.len() < 3 {
            return;
        }
        if let Some(c) = fill {
            self.out.push(Prim::Polygon {
                pts: pts.iter().map(|p| mm(*p, self.u)).collect(),
                color: c,
            });
        }
        if outline {
            self.path(pts, width, BLACK, true);
        }
    }

    fn circle(&mut self, c: [f32; 2], r_units: f32, filled: bool, width: f64) {
        self.out.push(Prim::Circle {
            c: mm(c, self.u),
            r: r_units as f64 * self.u,
            width,
            color: BLACK,
            filled,
        });
    }

    /// Text at a unit point; `size` is the font size in units.
    fn text(&mut self, pos: [f32; 2], s: &str, size: f32, ha: u8, va: u8, rot: f64) {
        label(&mut self.out, mm(pos, self.u), s, size as f64 * self.u, ha, va, rot, BLACK);
    }

    /// Text in `color` (a style's colour; black when it has none).
    #[allow(clippy::too_many_arguments)]
    fn text_in(&mut self, pos: [f32; 2], s: &str, size: f32, ha: u8, va: u8, rot: f64, color: Rgb) {
        label(&mut self.out, mm(pos, self.u), s, size as f64 * self.u, ha, va, rot, color);
    }
}

/// Horizontal and vertical anchor codes (`label`) of a text style's 3 x 3 anchor.
fn anchor_codes(s: &TextStyle) -> (u8, u8) {
    anchor_of(s.align, s.valign)
}

/// `anchor_codes` for an anchor given as its two parts (also the anchor of a symbol's text).
fn anchor_of(align: TbAlign, valign: TbVAlign) -> (u8, u8) {
    let h = match align {
        TbAlign::Left => LEFT,
        TbAlign::Center => CENTER_H,
        TbAlign::Right => RIGHT,
    };
    let v = match valign {
        TbVAlign::Top => TOP,
        TbVAlign::Middle => MIDDLE,
        TbVAlign::Bottom => BOTTOM,
    };
    (h, v)
}

/// The size of a text with a style (`default` when the style has none).
fn size_of(s: Option<&TextStyle>, default: f32) -> f32 {
    s.and_then(|s| s.size).unwrap_or(default)
}

/// The colour of a text: the style's colour when it sets one. Printing is black on white otherwise.
fn ink(s: Option<&TextStyle>) -> Rgb {
    s.and_then(|s| s.color).map_or(BLACK, |[r, g, b, _]| [r, g, b])
}

pub(super) fn sheet_prims(sheet: &Sheet, name: &str, tb: Option<&TbSource>) -> Vec<Prim> {
    let mut sp = Sp {
        out: vec![],
        u: 0.254 / tb.map_or(1.0, |t| t.k as f64),
    };
    frame(&mut sp, sheet, name, tb);
    let content = sp.out.len();
    for w in &sheet.wires {
        sp.path(&w.points, W_WIRE, BLACK, false);
    }
    for b in &sheet.buses {
        sp.path(&b.points, W_BUS, BLACK, false);
    }
    for e in &sheet.bus_entries {
        sp.line(e.a, e.b, W_WIRE, BLACK);
    }
    for j in junction_points(sheet) {
        sp.circle(j, JUNCTION_R as f32 / sp.u as f32, true, 0.0);
    }
    for part in &sheet.parts {
        part_prims(&mut sp, sheet, part);
    }
    for l in &sheet.labels {
        // Same point and anchor as the editor: the connection point stays, the text turns around it.
        let (at, style, rot) = crate::sheet_geom::text_style::label_frame(l);
        let s = l.style.as_ref();
        let (h, v) = anchor_codes(&style);
        let turn = match rot {
            1 => 90.0,
            3 => 270.0,
            _ => 0.0,
        };
        sp.text_in([at.x, at.y], &l.text, size_of(s, 8.0), h, v, turn, ink(s));
    }
    for p in &sheet.ports {
        port_prims(&mut sp, p, crate::sheet_geom::port_io::connected_far(sheet, p));
    }
    for o in &sheet.off_sheets {
        off_sheet_prims(&mut sp, o);
    }
    for s in &sheet.sheet_symbols {
        sheet_symbol_prims(&mut sp, s, sheet.grid);
    }
    for t in &sheet.texts {
        text_prims(&mut sp, t, &sheet.param_scope);
    }
    for n in &sheet.notes {
        note_prims(&mut sp, n, &sheet.param_scope);
    }
    for d in &sheet.drawings {
        drawing_prims(&mut sp, d);
    }
    // The editor's passes (`sheet::draw::Pass`): after the frame, every fill, then every line, then every
    // text. Each group keeps its own order.
    let rest = sp.out.split_off(content);
    let (mut fills, mut lines, mut texts) = (vec![], vec![], vec![]);
    for prim in rest {
        match prim {
            Prim::Polygon { .. } | Prim::Compound { .. } => fills.push(prim),
            Prim::Circle { filled: true, .. } => fills.push(prim),
            Prim::Text { .. } => texts.push(prim),
            _ => lines.push(prim),
        }
    }
    sp.out.extend(fills);
    sp.out.extend(lines);
    sp.out.extend(texts);
    sp.out
}

// ---------------------------------------------------------------- frame and title block

fn rect_outline(sp: &mut Sp, min: [f32; 2], max: [f32; 2], width: f64, color: Rgb) {
    sp.path(&[min, [max[0], min[1]], max, [min[0], max[1]]], width, color, true);
}

/// The paper border, zones and title block, placed as `sheet::draw_frame` places them.
fn frame(sp: &mut Sp, sheet: &Sheet, name: &str, tb: Option<&TbSource>) {
    // Zone labels keep their size on paper: they follow the template scale, not the content's U.
    let k = tb.map_or(1.0, |t| t.k as f64) as f32;
    let (pw, ph) = sheet.paper_size_mm();
    let (w, h) = (pw / sp.u as f32, ph / sp.u as f32);
    if !sheet.show_border {
        return;
    }
    // The frame of the template when the sheet has one (its style and margin), else the sheet's own zones.
    let b = title_block::border_for(tb, sheet);
    // The sheet border (frame lines and zone marks) in its colour: the sheet's, else the template's, else black.
    let edge: Rgb = title_block::border_rgb(tb, sheet);
    let outer_min = [b.outer, b.outer];
    let outer_max = [w - b.outer, h - b.outer];
    let inner_min = [b.inner, b.inner];
    let inner_max = [w - b.inner, h - b.inner];
    if b.draw_outer {
        rect_outline(sp, outer_min, outer_max, W_FRAME, edge);
    }
    if b.draw_inner {
        rect_outline(sp, inner_min, inner_max, W_FRAME, edge);
    }
    if let Some([cols, rows]) = b.zones {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let cw = (inner_max[0] - inner_min[0]) / cols as f32;
        for i in 0..cols {
            let x0 = inner_min[0] + cw * i as f32;
            if i > 0 {
                sp.line([x0, outer_min[1]], [x0, inner_min[1]], W_FRAME, edge);
                sp.line([x0, inner_max[1]], [x0, outer_max[1]], W_FRAME, edge);
            }
            let num = (i + 1).to_string();
            sp.text_in([x0 + cw / 2.0, (outer_min[1] + inner_min[1]) / 2.0], &num, 9.0 * k, CENTER_H, MIDDLE, 0.0, edge);
            sp.text_in([x0 + cw / 2.0, (outer_max[1] + inner_max[1]) / 2.0], &num, 9.0 * k, CENTER_H, MIDDLE, 0.0, edge);
        }
        let rh = (inner_max[1] - inner_min[1]) / rows as f32;
        for i in 0..rows {
            let y0 = inner_min[1] + rh * i as f32;
            if i > 0 {
                sp.line([outer_min[0], y0], [inner_min[0], y0], W_FRAME, edge);
                sp.line([inner_max[0], y0], [outer_max[0], y0], W_FRAME, edge);
            }
            let idx = if sheet.origin_upper { i } else { rows - 1 - i };
            let letter = ((b'A' + (idx % 26) as u8) as char).to_string();
            sp.text_in(
                [(outer_min[0] + inner_min[0]) / 2.0, y0 + rh / 2.0],
                &letter,
                9.0 * k,
                CENTER_H,
                MIDDLE,
                0.0,
                edge,
            );
            sp.text_in(
                [(outer_max[0] + inner_max[0]) / 2.0, y0 + rh / 2.0],
                &letter,
                9.0 * k,
                CENTER_H,
                MIDDLE,
                0.0,
                edge,
            );
        }
    }

    // The project's sheet template, when the project has one; otherwise the built-in block.
    if let Some(src) = tb {
        for pr in title_block::prims(src, (inner_min, inner_max)) {
            match pr {
                TbPrim::Line { a, b, width } => sp.line(a, b, tb_width(width, sp.u), BLACK),
                TbPrim::Poly { pts, closed, width } => sp.path(&pts, tb_width(width, sp.u), BLACK, closed),
                TbPrim::Circle { c, r, filled, width } => sp.circle(c, r, filled, tb_width(width, sp.u)),
                TbPrim::Image { min, max, src: i } => {
                    // The PDF and SVG writers do not embed pictures yet: a box with the file name instead.
                    rect_outline(sp, min, max, W_FRAME, BLACK);
                    let name = format!("[picture: {}]", src.tpl.images[i].name);
                    sp.text([min[0] + 1.0, min[1] + 1.0], &name, 6.0, LEFT, TOP, 0.0);
                }
                TbPrim::Text {
                    pos,
                    text,
                    size,
                    bold,
                    align,
                    valign,
                    ..
                } => {
                    let ha = match align {
                        TbAlign::Left => LEFT,
                        TbAlign::Center => CENTER_H,
                        TbAlign::Right => RIGHT,
                    };
                    let va = match valign {
                        TbVAlign::Top => TOP,
                        TbVAlign::Middle => MIDDLE,
                        TbVAlign::Bottom => BOTTOM,
                    };
                    sp.text(pos, &text, size, ha, va, 0.0);
                    if bold {
                        sp.text([pos[0] + 0.25, pos[1]], &text, size, ha, va, 0.0);
                    }
                }
            }
        }
        return;
    }

    // Title block: 400 x 150 units in the bottom-right corner, logo placeholder on the left (none when the sheet hides it).
    if sheet.page.show_title_block == Some(false) {
        return;
    }
    let (tb_min, tb_max) = title_block::builtin_block_rect(sheet.page.sheet_corner.unwrap_or(TbAnchor::BottomRight), (inner_min, inner_max));
    rect_outline(sp, tb_min, tb_max, W_FRAME, BLACK);
    let (x, y) = (tb_min[0], tb_min[1]);
    let logo = [x + 8.0, y + 8.0, x + 112.0, y + 62.0];
    sp.shape(
        &[[logo[0], logo[1]], [logo[2], logo[1]], [logo[2], logo[3]], [logo[0], logo[3]]],
        Some([0xe4, 0xe8, 0xee]),
        false,
        0.0,
    );
    sp.text([(logo[0] + logo[2]) / 2.0, (logo[1] + logo[3]) / 2.0], "LOGO", 14.0, CENTER_H, MIDDLE, 0.0);
    sp.line([x + 120.0, y], [x + 120.0, y + 70.0], W_FRAME, BLACK);
    sp.line([x + 200.0, y], [x + 200.0, y + 70.0], W_FRAME, BLACK);
    sp.line([x, y + 70.0], [tb_max[0], y + 70.0], W_FRAME, BLACK);
    sp.line([x, y + 130.0], [tb_max[0], y + 130.0], W_FRAME, BLACK);
    for (i, (t, key)) in [("Drawn by", "DrawnBy"), ("Checked by", "CheckedBy"), ("Approved by", "ApprovedBy")]
        .iter()
        .enumerate()
    {
        let yy = y + 4.0 + i as f32 * 22.0;
        sp.text([x + 204.0, yy], t, 6.0, LEFT, TOP, 0.0);
        let val = sheet.params.get(*key).map(String::as_str).unwrap_or("*");
        if val != "*" {
            sp.text([x + 260.0, yy], val, 7.0, LEFT, TOP, 0.0);
        }
        sp.line([x + 200.0, yy + 18.0], [tb_max[0], yy + 18.0], W_FRAME, BLACK);
    }
    let date = chrono::Local::now().format("%d/%m/%Y").to_string();
    sp.text([x + 124.0, y + 4.0], "Date", 6.0, LEFT, TOP, 0.0);
    sp.text([x + 124.0, y + 20.0], &date, 8.0, LEFT, TOP, 0.0);
    sp.text([x + 124.0, y + 40.0], "Project", 6.0, LEFT, TOP, 0.0);
    sp.text([x + 124.0, y + 52.0], &sheet.title, 7.0, LEFT, TOP, 0.0);
    sp.text([x + 4.0, y + 73.0], "Title", 6.0, LEFT, TOP, 0.0);
    sp.text([x + 8.0, y + 104.0], name, 22.0, LEFT, MIDDLE, 0.0);
    sp.text([x + 4.0, y + 134.0], &format!("Size  {}", sheet.paper), 6.0, LEFT, TOP, 0.0);
    sp.text([x + 120.0, y + 134.0], "Rev  1", 6.0, LEFT, TOP, 0.0);
    sp.text([x + 260.0, y + 134.0], "Sheet  1  of  1", 6.0, LEFT, TOP, 0.0);
}

// ---------------------------------------------------------------- symbols and parts

/// Local and world bounding box of a placed part (the box of `sheet::world_bbox`).
fn part_bbox(def: &SymbolDef, pos: [f32; 2], rot: u8) -> ([f32; 2], [f32; 2]) {
    let [[x0, y0], [x1, y1]] = def.bbox;
    let corners = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]].map(|c| add(pos, rot_q(c, rot)));
    let min = [
        corners.iter().map(|c| c[0]).fold(f32::MAX, f32::min),
        corners.iter().map(|c| c[1]).fold(f32::MAX, f32::min),
    ];
    let max = [
        corners.iter().map(|c| c[0]).fold(f32::MIN, f32::max),
        corners.iter().map(|c| c[1]).fold(f32::MIN, f32::max),
    ];
    (min, max)
}

/// The outline width (mm) and colour of a symbol graphic: its own width (U, one U is ten sheet units) and line colour,
/// else the given width and black.
fn style_of(st: &SymStyle, width: f64, u: f64) -> (f64, Rgb) {
    let w = st.width.map_or(width, |w_u| w_u as f64 * f64::from(SUB_PER_U) * u);
    let col = st.line_color.map_or(BLACK, |c| [c[0], c[1], c[2]]);
    (w, col)
}

/// The fill colour of a closed shape: none, its body colour (else `body`), or its border colour (`border`).
fn fill_of(st: &SymStyle, filled: bool, body: Rgb, border: Rgb) -> Option<Rgb> {
    match st.fill_mode(filled) {
        FillMode::None => None,
        FillMode::Body => Some(st.fill_color.map_or(body, |c| [c[0], c[1], c[2]])),
        FillMode::Border => Some(border),
    }
}

fn stroke_width(s: SymStroke) -> f64 {
    match s {
        SymStroke::Line => W_SYMBOL,
        SymStroke::Thick14 => 0.28,
        SymStroke::Thick16 => 0.32,
    }
}

/// One symbol at `pos` with `rot` quarter turns: pins (line, then number), then the graphics in
/// order. Filled triangles are solid; other filled shapes are white with a black outline.
/// `value` replaces the `{value}` texts of the symbol; a power port with its own name look passes "" and draws
/// its name itself (`part_prims`).
fn symbol_prims(sp: &mut Sp, def: &SymbolDef, pos: [f32; 2], rot: u8, value: &str) {
    let q = |x: f32, y: f32| add(pos, rot_q([x, y], rot));
    for pd in &def.pins {
        let (tx, ty) = (pd.pos[0], pd.pos[1]);
        let (dx, dy) = DIR[(pd.dir % 4) as usize];
        let (bx, by) = (tx + dx * pd.len, ty + dy * pd.len);
        if pd.len > 0.0 {
            sp.line(q(tx, ty), q(bx, by), W_SYMBOL, BLACK);
        }
        if pd.show_number {
            // Level pins: number above the line; vertical pins: turned, to the left of the line (as the sheet draws it).
            let place = pin_number_place(pd, rot);
            let deg = if place.turned { 90.0 } else { 0.0 };
            let (ha, va) = anchor_of(place.align, place.valign);
            sp.text_in(add(pos, place.at), &pd.number, PIN_TEXT_SIZE, ha, va, deg, BLACK);
        }
    }
    for g in &def.graphics {
        match g {
            SymGraphic::Line { a, b, stroke, style } => {
                let (w, col) = style_of(style, stroke_width(*stroke), sp.u);
                sp.line(q(a[0], a[1]), q(b[0], b[1]), w, col);
            }
            SymGraphic::Polyline { pts, stroke, style } => {
                let world: Vec<[f32; 2]> = pts.iter().map(|p| q(p[0], p[1])).collect();
                let (w, col) = style_of(style, stroke_width(*stroke), sp.u);
                sp.path(&world, w, col, false);
            }
            SymGraphic::Polygon { pts, filled, style } => {
                let world: Vec<[f32; 2]> = pts.iter().map(|p| q(p[0], p[1])).collect();
                let (w, col) = style_of(style, W_SYMBOL, sp.u);
                let fill = fill_of(style, *filled, if pts.len() == 3 { BLACK } else { WHITE }, col);
                sp.shape(&world, fill, false, w);
                sp.path(&world, w, col, true);
            }
            SymGraphic::Rect { filled, style, .. } | SymGraphic::Ellipse { filled, style, .. } => {
                // A rectangle (its round corners sampled) or an ellipse: its outline, filled as a closed shape.
                let outline = match (g.curve_outline(), g) {
                    (Some((p, _)), _) => p,
                    (None, SymGraphic::Rect { min, max, .. }) => vec![[min[0], min[1]], [max[0], min[1]], [max[0], max[1]], [min[0], max[1]]],
                    _ => vec![],
                };
                let world: Vec<[f32; 2]> = outline.iter().map(|p| q(p[0], p[1])).collect();
                let (w, col) = style_of(style, W_SYMBOL, sp.u);
                let fill = fill_of(style, *filled, WHITE, col);
                sp.shape(&world, fill, false, w);
                sp.path(&world, w, col, true);
            }
            SymGraphic::Circle { c, r, filled, style } => {
                let (w, col) = style_of(style, W_SYMBOL, sp.u);
                let fill = fill_of(style, *filled, BLACK, col);
                if let Some(f) = fill {
                    sp.out.push(Prim::Circle {
                        c: mm(q(c[0], c[1]), sp.u),
                        r: *r as f64 * sp.u,
                        width: w,
                        color: f,
                        filled: true,
                    });
                }
                sp.out.push(Prim::Circle {
                    c: mm(q(c[0], c[1]), sp.u),
                    r: *r as f64 * sp.u,
                    width: w,
                    color: col,
                    filled: false,
                });
            }
            SymGraphic::Arc {
                c,
                r,
                start_deg,
                end_deg,
                style,
            } => {
                let pts: Vec<[f32; 2]> = (0..=24)
                    .map(|i| {
                        let a = (start_deg + (end_deg - start_deg) * i as f32 / 24.0).to_radians();
                        q(c[0] + r * a.cos(), c[1] + r * a.sin())
                    })
                    .collect();
                let (w, col) = style_of(style, W_SYMBOL, sp.u);
                sp.path(&pts, w, col, false);
            }
            SymGraphic::EllArc { style, .. } | SymGraphic::Bezier { style, .. } => {
                let pts: Vec<[f32; 2]> = g.curve_outline().map_or(vec![], |(p, _)| p).iter().map(|p| q(p[0], p[1])).collect();
                let (w, col) = style_of(style, W_SYMBOL, sp.u);
                sp.path(&pts, w, col, false);
            }
            SymGraphic::Text {
                pos: tp,
                text,
                size,
                align,
                style,
                rot: trot,
                upright,
                ..
            } => {
                let shown = text.replace("{value}", value);
                if *upright {
                    // Kept upright at its point: centred on the turned centre of its box, upright (as the sheet draws it).
                    let c = crate::sheet_geom::part_text::upright_point(*tp, &shown, *size, *align, style.as_ref(), *trot);
                    let (h, v) = crate::sheet_geom::part_text::UPRIGHT_ANCHOR;
                    let (ha, va) = anchor_of(h, v);
                    sp.text_in(q(c[0], c[1]), &shown, *size, ha, va, 0.0, ink(style.as_ref()));
                    continue;
                }
                let (h, v) = text_anchor(*align, style.as_ref());
                let (ha, va) = anchor_of(h, v);
                sp.text_in(q(tp[0], tp[1]), &shown, *size, ha, va, *trot as f64 * 90.0, ink(style.as_ref()));
            }
        }
    }
}

/// A placed part: its symbol, and the designator and value as `sheet::draw_part` places them.
fn part_prims(sp: &mut Sp, sheet: &Sheet, part: &Part) {
    let Some(full) = sheet.symbol_of(part) else { return };
    // Only the pins and graphics of this part's unit are drawn (the whole symbol for a single-part one).
    let owned = full.view(part.alt, part.part);
    let def: &SymbolDef = &owned;
    let pos = part.pos;
    // A power port with its own name look draws the name at its anchor (as the editor does), not in the symbol.
    let look = part.name_style.as_ref().filter(|_| def.power.is_some());
    // The net name of a power symbol is set apart from the shape: horizontal, beside its body (`power_name_spots`).
    symbol_prims(sp, def, pos, part.rot, "");
    if def.power.is_some() {
        let value = crate::project::params::expand(&part.value, &sheet.param_scope);
        for spot in crate::sheet_geom::part_text::power_name_spots(def, pos, part.rot) {
            match look {
                Some(look) => {
                    // A name kept upright at its point stays centred on it in any look.
                    let (h, v) = if spot.upright {
                        anchor_of(spot.legacy.0, spot.legacy.1)
                    } else {
                        anchor_codes(look)
                    };
                    sp.text_in(
                        spot.at,
                        &value,
                        size_of(Some(look), spot.size),
                        h,
                        v,
                        if spot.upright { 0.0 } else { spot.rot as f64 * 90.0 },
                        ink(Some(look)),
                    );
                }
                None => {
                    let (h, v) = anchor_of(spot.legacy.0, spot.legacy.1);
                    sp.text_in(spot.at, &value, spot.size, h, v, 0.0, ink(None));
                }
            }
        }
        return;
    }
    let (min, max) = part_bbox(def, pos, part.rot);
    for (a, b) in crate::sheet_geom::part_text::cross_segments(sheet.bom_type_of(part), min, max) {
        sp.line(a, b, W_SYMBOL, crate::sheet_geom::part_text::CROSS_RGB);
    }
    // The designator and the comment column: their default spots, moved by their own offsets, in their own looks.
    use crate::sheet_geom::part_text::{placed_at, spots_of, PartTextKind, LINE_STEP};
    let (des_spot, com_spot) = spots_of(part, def.pins.len(), min, max);
    let (des_style, des_at) = placed_at(part, des_spot, PartTextKind::Designator);
    let (com_style, col_at) = placed_at(part, com_spot, PartTextKind::Comment);
    use crate::sheet_geom::part_text::{rot_of, PartTextKind as K};
    let (des_rot, com_rot) = (rot_of(part, K::Designator), rot_of(part, K::Comment));
    if let Some(d) = crate::sheet_geom::part_text::designator_text(part) {
        let (h, v) = anchor_codes(&des_style);
        sp.text_in(des_at, &d, size_of(Some(&des_style), 8.0), h, v, des_rot as f64 * 90.0, ink(Some(&des_style)));
    }
    for (k, line) in crate::sheet_geom::part_text::comment_lines(part).into_iter().enumerate() {
        let line = crate::project::params::expand(line, &sheet.param_scope);
        let (h, v) = anchor_codes(&com_style);
        let step = rot_q([0.0, k as f32 * LINE_STEP], com_rot);
        sp.text_in(
            add(col_at, step),
            &line,
            size_of(Some(&com_style), 8.0),
            h,
            v,
            com_rot as f64 * 90.0,
            ink(Some(&com_style)),
        );
    }
}

// ---------------------------------------------------------------- phase-2 objects

/// A port: a pentagon `width` units long from its connection point, with the name inside.
fn port_prims(sp: &mut Sp, p: &Port, far: bool) {
    // The same flag as on the canvas: the outline is the one the canvas draws (`obj_point::port_outline_at`), with the
    // arrow at the end the port is connected at (`far`). The name is centred in the body.
    let w = crate::sheet_geom::flag::port_len(p.width, &p.name);
    let sh = crate::sheet_geom::text_style::body_shift(p.style.as_ref(), w, 10.0);
    let world: Vec<[f32; 2]> = crate::sheet_geom::port_outline_at(p, far).into_iter().map(|q| [q.x, q.y]).collect();
    sp.shape(&world, Some(crate::sheet_geom::flag::FILL), true, W_OBJECT);
    let s = p.style.as_ref();
    let centre = add(p.pos, rot_q([w / 2.0 + sh.x, sh.y], p.rot));
    sp.text_in(centre, &p.name, size_of(s, crate::sheet_geom::flag::PORT_TEXT), CENTER_H, MIDDLE, 0.0, FLAG_RED);
}

/// An off-sheet connector: an arrow whose tip is the connection point, with the net name in it.
fn off_sheet_prims(sp: &mut Sp, o: &OffSheet) {
    let sh = crate::sheet_geom::text_style::body_shift(o.style.as_ref(), 40.0, 12.0);
    let local = [[0.0, 0.0], [8.0, -6.0], [40.0, -6.0], [40.0, 6.0], [8.0, 6.0]];
    let world: Vec<[f32; 2]> = local.iter().map(|v| add(o.pos, rot_q([v[0] + sh.x, v[1] + sh.y], o.rot))).collect();
    sp.shape(&world, Some(WHITE), true, W_OBJECT);
    let s = o.style.as_ref();
    sp.text_in(
        add(o.pos, rot_q([24.0 + sh.x, sh.y], o.rot)),
        &o.name,
        size_of(s, 7.0),
        CENTER_H,
        MIDDLE,
        0.0,
        ink(s),
    );
}

/// A sheet symbol: a box for the child sheet, its name, and the entries on its edges.
fn sheet_symbol_prims(sp: &mut Sp, s: &SheetSymbol, grid: f32) {
    let [x, y] = s.pos;
    let [w, h] = s.size;
    let box_pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    sp.shape(&box_pts, Some(WHITE), true, 0.3);
    sp.text([x, y - 1.0], &s.designator, 8.0, LEFT, BOTTOM, 0.0);
    let child = s.child.rsplit_once('.').map(|(a, _)| a).unwrap_or(&s.child);
    sp.text([x + 2.0, y + 2.0], child, 8.0, LEFT, TOP, 0.0);
    // The entries are the flags of the canvas (`sheet::flag`), yellow with red outline and name.
    for e in &s.entries {
        let (pts, at) = crate::sheet_geom::flag::entry_flag(s, e, grid);
        sp.shape(&pts, Some(crate::sheet_geom::flag::FILL), true, W_OBJECT);
        sp.text_in(at, &e.name, crate::sheet_geom::flag::ENTRY_TEXT, CENTER_H, MIDDLE, 0.0, FLAG_RED);
    }
}

fn text_prims(sp: &mut Sp, t: &SchText, scope: &crate::project::params::ParamScope) {
    use crate::sheet_geom::text_style::{line_offsets, LINE_PITCH};
    let text = crate::project::params::expand(&t.text, scope);
    let lines: Vec<&str> = text.split('\n').collect();
    let turn = t.rot as f32 * 90.0;
    let Some(style) = t.style.as_ref() else {
        // No style: the lines hang down from the point, as they always did.
        for (i, line) in lines.iter().enumerate() {
            // Lines go down the page (in the text's own frame), 1.2 em apart; the anchor is the baseline start.
            let step = [0.0, i as f32 * LINE_PITCH * t.size];
            let rotated = add(t.pos, rot_q(step, t.rot));
            sp.text_in(rotated, line, t.size, LEFT, BOTTOM, turn as f64, ink(None));
        }
        return;
    };
    // A styled text is a block: its anchor is the block's corner or middle (as on the editor), its lines are
    // aligned to each other by `line_align` and sit one pitch apart. Each line is placed by its own anchor.
    let widths: Vec<f32> = lines.iter().map(|l| super::font::width_em(l) as f32 * t.size).collect();
    let (block_w, offs) = line_offsets(&widths, style.line_align);
    let left = match style.align {
        TbAlign::Left => 0.0,
        TbAlign::Center => -block_w / 2.0,
        TbAlign::Right => -block_w,
    };
    let (_, v) = anchor_codes(style);
    let k = match style.valign {
        TbVAlign::Top => 0.0,
        TbVAlign::Middle => (lines.len() - 1) as f32 / 2.0,
        TbVAlign::Bottom => (lines.len() - 1) as f32,
    };
    for (i, line) in lines.iter().enumerate() {
        // Each line is centred on its own place in the block (`offs`): the lines align by `line_align`.
        let at = [left + offs[i] + widths[i] / 2.0, (i as f32 - k) * LINE_PITCH * t.size];
        let rotated = add(t.pos, rot_q(at, t.rot));
        sp.text_in(rotated, line, t.size, CENTER_H, v, turn as f64, ink(Some(style)));
    }
}

/// A note: a box with the text wrapped to its width, from the top-left corner.
fn note_prims(sp: &mut Sp, n: &SchNote, scope: &crate::project::params::ParamScope) {
    let style = n.style.as_ref();
    let size = size_of(style, 8.0);
    rect_outline(sp, n.min, n.max, W_OBJECT, BLACK);
    let width_mm = ((n.max[0] - n.min[0]) - 6.0) as f64 * sp.u;
    let lines = super::font::wrap(&crate::project::params::expand(&n.text, scope), size as f64 * sp.u, width_mm);
    // The text block sits in the box at the anchor: its lines align to the anchor's column.
    let (h, v) = style.map_or((LEFT, TOP), anchor_codes);
    let block = lines.len() as f32 * 1.2 * size;
    let x = match h {
        LEFT => n.min[0] + 3.0,
        CENTER_H => (n.min[0] + n.max[0]) / 2.0,
        _ => n.max[0] - 3.0,
    };
    let top = match v {
        TOP => n.min[1] + 3.0,
        MIDDLE => (n.min[1] + n.max[1]) / 2.0 - block / 2.0,
        _ => n.max[1] - 3.0 - block,
    };
    for (i, line) in lines.iter().enumerate() {
        let y = top + i as f32 * 1.2 * size;
        sp.text_in([x, y], line, size, h, TOP, 0.0, ink(style));
    }
}

fn drawing_prims(sp: &mut Sp, d: &SchDrawing) {
    match d {
        SchDrawing::Line { points, width, .. } => {
            sp.path(points, (*width as f64 * sp.u).max(0.1), BLACK, false);
        }
        SchDrawing::Rect { min, max, filled, .. } => {
            let pts = [[min[0], min[1]], [max[0], min[1]], [max[0], max[1]], [min[0], max[1]]];
            sp.shape(&pts, filled.then_some([0xc8, 0xc8, 0xc8]), true, W_OBJECT);
        }
        SchDrawing::Polygon { points, filled, .. } => {
            sp.shape(points, filled.then_some([0xc8, 0xc8, 0xc8]), true, W_OBJECT);
        }
        SchDrawing::Ellipse { c, r, filled, .. } => {
            let pts: Vec<[f32; 2]> = (0..72)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 72.0;
                    [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
                })
                .collect();
            sp.shape(&pts, filled.then_some([0xc8, 0xc8, 0xc8]), true, W_OBJECT);
        }
        SchDrawing::Arc { c, r, start_deg, end_deg, .. } => {
            let pts: Vec<[f32; 2]> = (0..=36)
                .map(|i| {
                    let a = (start_deg + (end_deg - start_deg) * i as f32 / 36.0).to_radians();
                    [c[0] + r * a.cos(), c[1] + r * a.sin()]
                })
                .collect();
            sp.path(&pts, W_OBJECT, BLACK, false);
        }
        // The kinds of format 25 are plotted in black, like the others; their own width is kept.
        SchDrawing::Circle { c, r, filled, width, .. } => sp.circle(*c, *r, *filled, (*width as f64 * sp.u).max(0.1)),
        SchDrawing::EllArc { width, .. } | SchDrawing::Bezier { width, .. } => {
            let pts = d.new_kind_points().unwrap_or_default();
            sp.path(&pts, (*width as f64 * sp.u).max(0.1), BLACK, false);
        }
        SchDrawing::RoundRect { filled, width, .. } => {
            let pts = d.new_kind_points().unwrap_or_default();
            sp.shape(&pts, filled.then_some([0xc8, 0xc8, 0xc8]), true, (*width as f64 * sp.u).max(0.1));
        }
        SchDrawing::Image { min, max, name, .. } => {
            // As the title block's pictures: a box with the file name (the PDF and SVG writers do not embed pictures).
            rect_outline(sp, *min, *max, W_FRAME, BLACK);
            sp.text([min[0] + 1.0, min[1] + 1.0], &format!("[picture: {name}]"), 6.0, LEFT, TOP, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(pts: &[[f32; 2]]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.to_vec(),
        }
    }

    #[test]
    fn a_t_junction_gets_a_dot_and_a_crossing_does_not() {
        let t = Sheet {
            wires: vec![wire(&[[0.0, 0.0], [20.0, 0.0]]), wire(&[[10.0, 0.0], [10.0, 10.0]])],
            ..Sheet::default()
        };
        assert_eq!(junction_points(&t), vec![[10.0, 0.0]]);
        let cross = Sheet {
            wires: vec![wire(&[[0.0, 0.0], [20.0, 0.0]]), wire(&[[10.0, -10.0], [10.0, 10.0]])],
            ..Sheet::default()
        };
        assert!(junction_points(&cross).is_empty());
    }

    #[test]
    fn three_wire_ends_meeting_get_a_dot() {
        let s = Sheet {
            wires: vec![
                wire(&[[0.0, 0.0], [10.0, 0.0]]),
                wire(&[[10.0, 0.0], [20.0, 0.0]]),
                wire(&[[10.0, 0.0], [10.0, 10.0]]),
            ],
            ..Sheet::default()
        };
        assert_eq!(junction_points(&s), vec![[10.0, 0.0]]);
    }

    #[test]
    fn a_do_not_place_part_gets_a_red_cross_in_the_plot() {
        let mut sheet = Sheet::default();
        sheet.use_symbol("Resistor");
        let mut part = Part {
            symbol: "Resistor".into(),
            designator: "R1".into(),
            value: "1k".into(),
            ..Default::default()
        };
        let red = |sp: &Sp| {
            sp.out
                .iter()
                .filter(|p| matches!(p, Prim::Line { color, .. } if *color == crate::sheet_geom::part_text::CROSS_RGB))
                .count()
        };
        let mut sp = Sp { out: vec![], u: 0.254 };
        part_prims(&mut sp, &sheet, &part);
        assert_eq!(red(&sp), 0);
        part.bom_type = crate::model::PartType::DoNotPlace;
        let mut sp = Sp { out: vec![], u: 0.254 };
        part_prims(&mut sp, &sheet, &part);
        assert_eq!(red(&sp), 2);
    }

    #[test]
    fn rot_q_matches_the_editor_sense() {
        assert_eq!(rot_q([1.0, 0.0], 1), [0.0, 1.0]);
        assert_eq!(rot_q([1.0, 0.0], 2), [-1.0, 0.0]);
        assert_eq!(rot_q([1.0, 0.0], 3), [0.0, -1.0]);
    }
}

#[cfg(test)]
mod template_tests {
    use super::*;
    use crate::model::{FrameStyle, SheetTemplate, TbArc, TbCircle, TbImage, TbText};

    fn polylines(page: &Page) -> usize {
        page.prims.iter().filter(|p| matches!(p, Prim::Polyline { .. })).count()
    }

    #[test]
    fn each_frame_style_draws_its_border_lines() {
        let sheet = Sheet::default();
        let mut tpl = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        for (style, rects) in [(FrameStyle::None, 0), (FrameStyle::Simple, 1), (FrameStyle::Double, 2), (FrameStyle::Zones, 2)] {
            tpl.frame = Some(style);
            let src = TbSource::new(tpl.clone(), BTreeMap::new(), TbValues::default());
            let page = crate::output::plot::plot_sheet_tb(&sheet, "Main", Some(&src));
            assert_eq!(polylines(&page), rects, "{style:?}");
        }
    }

    #[test]
    fn a_built_in_block_is_printed_in_its_corner_and_a_hidden_one_is_not() {
        let mut sheet = Sheet::default();
        let shown = crate::output::plot::plot_sheet_tb(&sheet, "Main", None);
        assert!(texts(&shown).iter().any(|t| t == "Sheet  1  of  1"), "the built-in block is printed");
        sheet.page.show_title_block = Some(false);
        let hidden = crate::output::plot::plot_sheet_tb(&sheet, "Main", None);
        assert!(
            texts(&hidden).iter().all(|t| t != "Sheet  1  of  1" && t != "LOGO"),
            "nothing of the block is printed"
        );
        assert!(polylines(&hidden) < polylines(&shown), "the block's box is not printed either");
        // The block moves to the corner the sheet names: its LOGO text is then on the left of the sheet.
        sheet.page.show_title_block = None;
        sheet.page.sheet_corner = Some(TbAnchor::TopLeft);
        let moved = crate::output::plot::plot_sheet_tb(&sheet, "Main", None);
        let logo_x = |page: &Page| {
            page.prims.iter().find_map(|p| match p {
                Prim::Text { pos, text, .. } if text == "LOGO" => Some(pos[0]),
                _ => None,
            })
        };
        assert!(logo_x(&shown).unwrap() > logo_x(&moved).unwrap(), "top left is left of bottom right");
    }

    #[test]
    fn arcs_circles_and_pictures_reach_the_print() {
        let sheet = Sheet::default();
        let mut tpl = SheetTemplate {
            lines: vec![],
            texts: vec![],
            frame: Some(FrameStyle::None),
            ..SheetTemplate::default()
        };
        tpl.arcs.push(TbArc {
            center: [10.0, 10.0],
            r: 5.0,
            start: 0.0,
            end: 90.0,
            width: 0.5,
        });
        tpl.circles.push(TbCircle {
            center: [20.0, 10.0],
            r: 3.0,
            filled: false,
            width: 0.0,
        });
        tpl.images.push(TbImage {
            x: 30.0,
            y: 10.0,
            w: 40.0,
            h: 20.0,
            keep_aspect: true,
            px: [10, 5],
            name: "logo.png".into(),
            data: String::new(),
        });
        let src = TbSource::new(tpl, BTreeMap::new(), TbValues::default());
        let page = crate::output::plot::plot_sheet_tb(&sheet, "Main", Some(&src));
        assert!(page.prims.iter().any(|p| matches!(p, Prim::Circle { filled: false, .. })), "the circle");
        assert_eq!(polylines(&page), 2, "the arc and the picture's box (no frame)");
        assert!(texts(&page).iter().any(|t| t == "[picture: logo.png]"), "the picture is named in the print");
    }
    use crate::output::plot::{Page, Prim};
    use crate::sheet_geom::title_block::{TbSource, TbValues};
    use std::collections::BTreeMap;

    fn texts(page: &Page) -> Vec<String> {
        page.prims
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_project_template_replaces_the_built_in_block_in_the_print() {
        let sheet = Sheet::default();
        let tpl = SheetTemplate {
            texts: vec![TbText {
                x: 395.0,
                y: 112.0,
                text: "=Title".into(),
                size: 12.0,
                bold: true,
                align: Default::default(),
                valign: Default::default(),
            }],
            ..SheetTemplate::default()
        };
        let values = TbValues {
            title: "Power supply".into(),
            sheet_number: 2,
            sheet_total: 3,
            ..TbValues::default()
        };
        let src = TbSource::new(tpl, BTreeMap::new(), values);
        let with = crate::output::plot::plot_sheet_tb(&sheet, "Main", Some(&src));
        let got = texts(&with);
        assert!(got.iter().any(|t| t == "Power supply"), "{got:?}");
        assert!(!got.iter().any(|t| t.starts_with("Sheet  1  of")), "the built-in block is not drawn");
        // Bold draws the text twice.
        assert_eq!(got.iter().filter(|t| *t == "Power supply").count(), 2);
        // Without a template the page is the built-in block, as before.
        let without = crate::output::plot::plot_sheet(&sheet, "Main");
        assert!(texts(&without).iter().any(|t| t.starts_with("Sheet  1  of")));
        assert_eq!(with.size, without.size);
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;
    use crate::model::{NetLabel, Part, SchText, TbAlign, TbVAlign, TextStyle};

    fn styled(align: TbAlign, valign: TbVAlign, color: Option<[u8; 4]>, size: Option<f32>) -> TextStyle {
        TextStyle {
            align,
            valign,
            color,
            size,
            font: "Mono".into(),
            bold: true,
            italic: true,
            line_align: TbAlign::Left,
        }
    }

    /// The first plotted text equal to `s`: (colour, anchor, size in mm).
    fn plotted(prims: &[Prim], s: &str) -> Option<(Rgb, u8, f64)> {
        prims.iter().find_map(|p| match p {
            Prim::Text { text, color, anchor, size, .. } if text == s => Some((*color, *anchor, *size)),
            _ => None,
        })
    }

    #[test]
    fn a_styled_text_plots_in_its_colour_size_and_anchor() {
        let mut s = Sheet::default();
        s.texts.push(SchText {
            locked: false,
            pos: [10.0, 10.0],
            text: "HELLO".into(),
            size: 8.0,
            rot: 0,
            style: Some(styled(TbAlign::Center, TbVAlign::Middle, Some([200, 0, 0, 255]), None)),
        });
        let prims = sheet_prims(&s, "t", None);
        let (color, anchor, size) = plotted(&prims, "HELLO").expect("the text is plotted");
        assert_eq!(color, [200, 0, 0]);
        assert_eq!(anchor, CENTER_H);
        assert!((size - 8.0 * U).abs() < 1e-9);
    }

    #[test]
    fn a_text_with_no_style_plots_black_and_left_as_before() {
        let mut s = Sheet::default();
        s.texts.push(SchText {
            locked: false,
            pos: [10.0, 10.0],
            text: "HELLO".into(),
            size: 8.0,
            rot: 0,
            style: None,
        });
        let prims = sheet_prims(&s, "t", None);
        assert_eq!(plotted(&prims, "HELLO").map(|t| (t.0, t.1)), Some((BLACK, LEFT)));
    }

    /// The first plotted text equal to `s`, in full: (position, anchor).
    fn placed(prims: &[Prim], s: &str) -> Option<([f64; 2], u8)> {
        prims.iter().find_map(|p| match p {
            Prim::Text { text, pos, anchor, .. } if text == s => Some((*pos, *anchor)),
            _ => None,
        })
    }

    #[test]
    fn a_label_with_the_default_anchor_plots_where_it_always_did() {
        // No style, and the style with the default (left, bottom) anchor: the same text at the same place.
        let mut plain = Sheet::default();
        plain.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 50.0],
            text: "VCC".into(),
            style: None,
        });
        let mut dflt = Sheet::default();
        dflt.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 50.0],
            text: "VCC".into(),
            style: Some(styled(TbAlign::Left, TbVAlign::Bottom, None, None)),
        });
        let a = placed(&sheet_prims(&plain, "t", None), "VCC").expect("plotted");
        let b = placed(&sheet_prims(&dflt, "t", None), "VCC").expect("plotted");
        assert_eq!(a, b);
    }

    #[test]
    fn a_label_plots_with_its_anchor_at_its_point() {
        let mut s = Sheet::default();
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 50.0],
            text: "VCC".into(),
            style: Some(styled(TbAlign::Right, TbVAlign::Top, None, None)),
        });
        let (_, anchor) = placed(&sheet_prims(&s, "t", None), "VCC").expect("plotted");
        assert_eq!(anchor, RIGHT);
        let mut bottom = Sheet::default();
        bottom.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 50.0],
            text: "VCC".into(),
            style: Some(styled(TbAlign::Right, TbVAlign::Bottom, None, None)),
        });
        let (pos_top, _) = placed(&sheet_prims(&s, "t", None), "VCC").expect("plotted");
        let (pos_bottom, _) = placed(&sheet_prims(&bottom, "t", None), "VCC").expect("plotted");
        assert!(pos_top[1] > pos_bottom[1], "top puts the text below the point, bottom above it");
    }

    #[test]
    fn a_power_name_plots_with_its_own_anchor() {
        let mut s = Sheet::default();
        s.parts.push(Part {
            symbol: "Power Port".into(),
            pos: [100.0, 100.0],
            rot: 0,
            value: "VCC".into(),
            name_style: Some(styled(TbAlign::Left, TbVAlign::Top, None, None)),
            ..Default::default()
        });
        s.ensure_defs();
        let (_, anchor) = placed(&sheet_prims(&s, "t", None), "VCC").expect("the name is plotted");
        assert_eq!(anchor, LEFT);
        // Without a name look the symbol draws it centred on its text point, as before.
        s.parts[0].name_style = None;
        let (_, anchor) = placed(&sheet_prims(&s, "t", None), "VCC").expect("the name is plotted");
        assert_eq!(anchor, CENTER_H);
    }

    #[test]
    fn a_designator_takes_its_style_and_a_label_its_colour() {
        let part = Part {
            symbol: "Resistor".into(),
            pos: [100.0, 100.0],
            designator: "R1".into(),
            value: "10k".into(),
            ..Default::default()
        };
        let mut s = Sheet {
            parts: vec![part],
            ..Sheet::default()
        };
        s.ensure_defs();
        s.parts[0].designator_style = Some(styled(TbAlign::Left, TbVAlign::Bottom, Some([0, 0, 255, 255]), Some(6.0)));
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 50.0],
            text: "VCC".into(),
            style: Some(styled(TbAlign::Left, TbVAlign::Bottom, Some([0, 128, 0, 255]), None)),
        });
        let prims = sheet_prims(&s, "t", None);
        let (color, _, size) = plotted(&prims, "R1").expect("the designator is plotted");
        assert_eq!(color, [0, 0, 255]);
        assert!((size - 6.0 * U).abs() < 1e-9);
        assert_eq!(plotted(&prims, "VCC").map(|t| t.0), Some([0, 128, 0]));
    }

    #[test]
    fn a_sheet_without_styles_writes_no_style_fields() {
        let mut s = Sheet::default();
        s.texts.push(SchText {
            locked: false,
            pos: [1.0, 2.0],
            text: "a".into(),
            size: 8.0,
            rot: 0,
            style: None,
        });
        let json = serde_json::to_string(&s).expect("json");
        assert!(!json.contains("\"style\""), "old-style texts are written as before");
    }
}

#[cfg(test)]
mod pass_order_tests {
    use super::*;

    #[test]
    fn the_print_paints_fills_then_lines_then_texts_after_the_frame() {
        // A sheet symbol (a filled box with its name) and a net label over it: the box's fill is printed
        // before any text, and the texts come last.
        let mut s = Sheet::default();
        s.sheet_symbols.push(SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: "Power.SchDoc".into(),
            entries: vec![],
            colours: Default::default(),
            link: Default::default(),
        });
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [110.0, 110.0],
            text: "VCC".into(),
            style: None,
        });
        // the frame and title block come first and keep their own order: look at what follows them
        let frame = sheet_prims(&Sheet::default(), "t", None).len();
        let prims = sheet_prims(&s, "t", None).split_off(frame);
        let is_text = |p: &Prim| matches!(p, Prim::Text { .. });
        let last_fill = prims.iter().rposition(|p| matches!(p, Prim::Polygon { .. }));
        let first_text = prims.iter().position(is_text).expect("texts are printed");
        assert!(last_fill.is_some_and(|i| i < first_text), "a fill is printed before the first text");
        assert!(prims[first_text..].iter().all(is_text), "no line or fill is printed after a text");
    }
}

#[cfg(test)]
mod unit_scale_tests {
    //! Plot of a schematic whose U is not 2.54 mm: the content scales, the paper and the frame do not.
    use super::*;
    use crate::model::{SheetTemplate, Wire};
    use crate::output::plot::{Page, Prim};
    use crate::sheet_geom::title_block::{TbSource, TbValues};
    use std::collections::BTreeMap;

    fn plot(unit: f32) -> Page {
        let mut sheet = Sheet::default();
        sheet.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[0.0, 0.0], [100.0, 0.0]],
        });
        let tpl = SheetTemplate {
            unit_mm: unit,
            ..SheetTemplate::default()
        };
        let src = TbSource::of_template(tpl, BTreeMap::new(), TbValues::default());
        crate::output::plot::plot_sheet_tb(&sheet, "Main", Some(&src))
    }

    /// Length of the first wire segment (two points, the wire width) in mm.
    fn wire_len(page: &Page) -> f64 {
        page.prims
            .iter()
            .find_map(|p| match p {
                Prim::Polyline { pts, width, .. } if pts.len() == 2 && (*width - W_WIRE).abs() < 1e-9 => Some((pts[1][0] - pts[0][0]).abs()),
                _ => None,
            })
            .expect("the wire")
    }

    /// The box (min, max) of all closed outlines (the frame lines), in mm.
    fn frame_box(page: &Page) -> ([f64; 2], [f64; 2]) {
        let mut b = ([f64::MAX; 2], [f64::MIN; 2]);
        for p in &page.prims {
            if let Prim::Polyline { pts, closed: true, .. } = p {
                for q in pts {
                    for i in 0..2 {
                        b.0[i] = b.0[i].min(q[i]);
                        b.1[i] = b.1[i].max(q[i]);
                    }
                }
            }
        }
        b
    }

    #[test]
    fn the_default_u_plots_the_content_as_before() {
        let page = plot(2.54);
        assert!((wire_len(&page) - 25.4).abs() < 1e-9, "100 units = 25.4 mm");
    }

    #[test]
    fn a_five_mm_u_doubles_the_content_and_keeps_the_paper_and_frame() {
        let (a, b) = (plot(2.54), plot(5.08));
        assert!((wire_len(&b) - 50.8).abs() < 1e-9, "the wire is twice as long: {}", wire_len(&b));
        assert_eq!(a.size, b.size, "the paper is the same");
        let (fa, fb) = (frame_box(&a), frame_box(&b));
        for i in 0..2 {
            assert!(
                (fa.0[i] - fb.0[i]).abs() < 1e-6 && (fa.1[i] - fb.1[i]).abs() < 1e-6,
                "frame {i}: {fa:?} vs {fb:?}"
            );
        }
    }
}

#[cfg(test)]
mod symbol_style_tests {
    use super::*;
    use crate::model::FillMode;

    #[test]
    fn an_unstyled_shape_plots_as_before_and_a_styled_one_takes_its_colours_and_width() {
        let plain = SymStyle::default();
        assert_eq!(style_of(&plain, W_SYMBOL, 0.254), (W_SYMBOL, BLACK));
        assert_eq!(fill_of(&plain, true, WHITE, BLACK), Some(WHITE));
        assert_eq!(fill_of(&plain, false, WHITE, BLACK), None);
        let styled = SymStyle {
            width: Some(0.1),
            fill: Some(FillMode::Border),
            fill_color: Some([1, 2, 3, 255]),
            line_color: Some([200, 30, 30, 255]),
            ..SymStyle::default()
        };
        let (w, col) = style_of(&styled, W_SYMBOL, 0.254);
        assert!((w - 0.1 * 10.0 * 0.254).abs() < 1e-6, "one U is ten sheet units");
        assert_eq!(col, [200, 30, 30]);
        assert_eq!(fill_of(&styled, false, WHITE, col), Some([200, 30, 30]), "a border fill takes the line colour");
        let body = SymStyle {
            fill: Some(FillMode::Body),
            fill_color: Some([1, 2, 3, 255]),
            ..SymStyle::default()
        };
        assert_eq!(fill_of(&body, false, WHITE, BLACK), Some([1, 2, 3]));
    }
}
