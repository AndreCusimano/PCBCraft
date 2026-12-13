//! Board layers as print primitives: copper (tracks, pads, vias, arcs, fills, regions), the
//! footprint overlays and texts, and the graphics of each layer (lines, dimensions, rooms,
//! keep-outs, the outline). Board coordinates are millimetres with the origin at the top-left
//! corner, and the page adds a 5 mm margin. Colours are the editor's layer colours, darkened where
//! they would not show on white (see `plot::print_color`).

use super::{label, print_color, rot_pt, Page, Prim, Rgb, BOTTOM, CENTER_H, LEFT, MIDDLE, RIGHT, TOP};
use crate::model::*;
use crate::pcb_geom::default_color;
use crate::units::{Nm, Pt};

const MARGIN: f64 = 5.0;
const WHITE: Rgb = [255, 255, 255];
const W_THIN: f64 = 0.15;
const W_OUTLINE: f64 = 0.2;
/// Overlay graphics narrower than this (mm) are drawn at it, so they stay visible on paper.
const W_MIN: f64 = 0.1;

fn mm(p: Pt) -> [f64; 2] {
    [p[0].mm64(), p[1].mm64()]
}

/// Points are first placed in board millimetres; `Frame` then adds the margin and the mirror.
/// Board mm to page mm: the board's bounds (`lo`..`hi`) start one margin in from the page corner,
/// also for an outline that does not start at the origin; a mirrored page mirrors inside the bounds.
struct Frame {
    lo: [f64; 2],
    hi: [f64; 2],
    mirror: bool,
}

impl Frame {
    fn p(&self, v: [f64; 2]) -> [f64; 2] {
        let x = if self.mirror { self.lo[0] + self.hi[0] - v[0] } else { v[0] };
        [x - self.lo[0] + MARGIN, v[1] - self.lo[1] + MARGIN]
    }
}

struct Bp {
    f: Frame,
    out: Vec<Prim>,
}

impl Bp {
    fn pts(&self, v: &[[f64; 2]]) -> Vec<[f64; 2]> {
        v.iter().map(|q| self.f.p(*q)).collect()
    }

    fn line(&mut self, a: [f64; 2], b: [f64; 2], width: f64, color: Rgb) {
        let (a, b) = (self.f.p(a), self.f.p(b));
        self.out.push(Prim::Line { a, b, width, color });
    }

    fn path(&mut self, pts: &[[f64; 2]], width: f64, color: Rgb, closed: bool) {
        if pts.len() >= 2 {
            let pts = self.pts(pts);
            self.out.push(Prim::Polyline { pts, width, color, closed });
        }
    }

    /// A picture in the board box `min`..`max` (board mm), as JPEG bytes of `px` pixels.
    fn picture(&mut self, min: [f64; 2], max: [f64; 2], jpeg: Vec<u8>, px: [u32; 2]) {
        let (a, b) = (self.f.p(min), self.f.p(max));
        self.out.push(Prim::Image {
            at: [a[0].min(b[0]), a[1].min(b[1])],
            size: [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()],
            jpeg,
            px,
        });
    }

    fn fill(&mut self, pts: &[[f64; 2]], color: Rgb) {
        if pts.len() >= 3 {
            let pts = self.pts(pts);
            self.out.push(Prim::Polygon { pts, color });
        }
    }

    fn circle(&mut self, c: [f64; 2], r: f64, filled: bool, width: f64, color: Rgb) {
        let c = self.f.p(c);
        self.out.push(Prim::Circle { c, r, width, color, filled });
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, at: [f64; 2], s: &str, size: f64, ha: u8, va: u8, rot: f64, color: Rgb) {
        let at = self.f.p(at);
        label(&mut self.out, at, s, size, ha, va, rot, color);
    }
}

/// Board point of a footprint definition point: mirrored for bottom parts, then turned and moved.
fn fx(fp: &Footprint, v: [f64; 2]) -> [f64; 2] {
    let v = if fp.bottom { [-v[0], v[1]] } else { v };
    let r = rot_pt(v, fp.rot_deg as f64);
    let pos = mm(fp.pos);
    [pos[0] + r[0], pos[1] + r[1]]
}

/// Arc points (board mm) from `start` to `end` degrees, about 3 degrees apart.
fn arc_pts(c: [f64; 2], r: f64, start: f64, end: f64) -> Vec<[f64; 2]> {
    let (s, e) = norm_angles(start, end);
    let steps = (((e - s) / 3.0).ceil() as usize).clamp(2, 360);
    (0..=steps)
        .map(|k| {
            let a = (s + (e - s) * k as f64 / steps as f64).to_radians();
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// Start in [0, 360) and end after it; a zero sweep is a full circle (as the editor reads arcs).
fn norm_angles(start: f64, end: f64) -> (f64, f64) {
    let s = start.rem_euclid(360.0);
    let mut d = (end - start).rem_euclid(360.0);
    if d < 1e-3 {
        d = 360.0;
    }
    (s, s + d)
}

/// Corners of a fill (board mm), turned about its centre.
fn fill_corners(f: &Fill) -> Vec<[f64; 2]> {
    let (a, b) = (mm(f.min), mm(f.max));
    let c = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let h = [(b[0] - a[0]).abs() / 2.0, (b[1] - a[1]).abs() / 2.0];
    [[-h[0], -h[1]], [h[0], -h[1]], [h[0], h[1]], [-h[0], h[1]]]
        .iter()
        .map(|v| {
            let r = rot_pt(*v, f.rot_deg as f64);
            [c[0] + r[0], c[1] + r[1]]
        })
        .collect()
}

/// Layer colour as it prints.
fn color_of(l: Layer) -> Rgb {
    let c = default_color(l);
    print_color([c.r(), c.g(), c.b()])
}

/// Board page: the layers in the given order (later ones on top), in the frame of the board.
pub(super) fn board_page(pcb: &Pcb, layers: &[Layer], mirror: bool) -> Page {
    let (lo, hi) = pcb.board_bounds().unwrap_or_default();
    let (lo, hi) = ([lo[0].mm64(), lo[1].mm64()], [hi[0].mm64(), hi[1].mm64()]);
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    let mut bp = Bp {
        f: Frame { lo, hi, mirror },
        out: vec![],
    };
    for &l in layers {
        layer_prims(&mut bp, pcb, l);
    }
    Page {
        size: [w + 2.0 * MARGIN, h + 2.0 * MARGIN],
        prims: bp.out,
    }
}

/// A board picture (base64 of PNG or JPEG bytes) turned `rot` clockwise quarter turns, as JPEG bytes and the size
/// in pixels. None when the data is not a picture. A transparent pixel prints white (JPEG has no alpha).
pub fn picture_jpeg(data: &str, rot: u8) -> Option<(Vec<u8>, [u32; 2])> {
    let bytes = crate::model::base64_decode(data)?;
    let img = image::load_from_memory(&bytes).ok()?;
    let img = match rot % 4 {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img,
    };
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some((out, [w, h]))
}

fn layer_prims(bp: &mut Bp, pcb: &Pcb, l: Layer) {
    let col = color_of(l);
    let through_col = color_of(Layer::MultiLayer);
    // Copper objects of this layer.
    for a in pcb.arcs.iter().filter(|a| a.layer == l) {
        let c = mm(a.center);
        let pts = arc_pts(c, a.radius.mm64(), a.start_deg as f64, a.end_deg as f64);
        bp.path(&pts, a.width.mm64().max(W_MIN), col, false);
    }
    for f in pcb.fills.iter().filter(|f| f.layer == l) {
        bp.fill(&fill_corners(f), col);
    }
    for r in pcb.regions.iter().filter(|r| r.layer == l) {
        let mut rings = vec![bp.pts(&r.outline.iter().map(|p| mm(*p)).collect::<Vec<_>>())];
        for c in &r.cutouts {
            rings.push(bp.pts(&c.iter().map(|p| mm(*p)).collect::<Vec<_>>()));
        }
        if rings[0].len() >= 3 {
            bp.out.push(Prim::Compound { rings, color: col });
        }
    }
    // Poured copper, as the Gerber plot writes it: each filled island with its holes (the clear areas).
    for p in pcb.pours.iter().filter(|p| p.layer == l) {
        for f in &p.filled {
            let mut rings = vec![bp.pts(&f.outer.iter().map(|q| mm(*q)).collect::<Vec<_>>())];
            for h in &f.holes {
                rings.push(bp.pts(&h.iter().map(|q| mm(*q)).collect::<Vec<_>>()));
            }
            if rings[0].len() >= 3 {
                bp.out.push(Prim::Compound { rings, color: col });
            }
        }
    }
    for t in pcb.tracks.iter().filter(|t| t.layer == l) {
        let pts: Vec<[f64; 2]> = t.points.iter().map(|p| mm(*p)).collect();
        let w = t.width.mm64().max(W_MIN);
        match pts.len() {
            0 => {}
            1 => bp.circle(pts[0], w / 2.0, true, 0.0, col),
            _ => bp.path(&pts, w, col, false),
        }
    }
    // Via lands on the copper layers their span covers.
    for v in pcb.vias.iter().filter(|v| v.on_layer(l, &pcb.stackup)) {
        bp.circle(mm(v.pos), v.dia.mm64() / 2.0, true, 0.0, col);
    }
    // Mask and paste openings: the pads and vias with an opening on this layer, as `geom2d` shapes
    // (expansions and tenting applied, see `board::maskpaste`).
    if matches!(l, Layer::TopSolder | Layer::BottomSolder | Layer::TopPaste | Layer::BottomPaste) {
        for (item, shape) in crate::board::geom2d::layer_items(pcb, l) {
            if !matches!(item, BoardItem::Pad { .. } | BoardItem::Via(_)) {
                continue;
            }
            for p in &shape {
                let mut rings = vec![bp.pts(&p.outer.iter().map(|q| mm(*q)).collect::<Vec<_>>())];
                for h in &p.holes {
                    rings.push(bp.pts(&h.iter().map(|q| mm(*q)).collect::<Vec<_>>()));
                }
                if rings[0].len() >= 3 {
                    bp.out.push(Prim::Compound { rings, color: col });
                }
            }
        }
    }
    // Pads: surface pads on their side, drilled pads and holes in the multi-layer pass.
    let side = match l {
        Layer::Top => Some(false),
        Layer::Bottom => Some(true),
        _ => None,
    };
    if let Some(bottom) = side {
        for f in pcb.footprints.iter().filter(|f| f.bottom == bottom) {
            let Some(def) = pcb.def_of(f) else { continue };
            for pad in def.pads.iter().filter(|p| p.hole == Nm::ZERO) {
                pad_prims(bp, f, pad, col);
            }
        }
    }
    if l == Layer::MultiLayer {
        for f in &pcb.footprints {
            let Some(def) = pcb.def_of(f) else { continue };
            for pad in def.pads.iter().filter(|p| p.hole > Nm::ZERO) {
                pad_prims(bp, f, pad, through_col);
                let c = fx(f, mm(pad.pos));
                bp.circle(c, pad.hole.mm64() / 2.0, true, 0.0, WHITE);
            }
            for (hc, hd) in &def.npth {
                let c = fx(f, mm(*hc));
                bp.circle(c, hd.mm64() / 2.0, true, 0.0, WHITE);
            }
        }
        // Through vias get their land on the multi-layer pass; blind, buried and micro vias show
        // their land on each copper layer they span (see below), and only the hole is cut here.
        for v in &pcb.vias {
            let c = mm(v.pos);
            if v.kind(&pcb.stackup) == ViaKind::Through {
                bp.circle(c, v.dia.mm64() / 2.0, true, 0.0, through_col);
            }
            bp.circle(c, v.hole.mm64() / 2.0, true, 0.0, WHITE);
        }
    }
    // Overlays: the graphics and designators of the footprints on that side, then the board texts.
    if l == Layer::TopOverlay || l == Layer::BottomOverlay {
        let bottom = l == Layer::BottomOverlay;
        for f in pcb.footprints.iter().filter(|f| f.bottom == bottom) {
            let Some(def) = pcb.def_of(f) else { continue };
            for g in &primitive_graphics(&def.graphics) {
                match g {
                    FpGraphic::Rect { .. } => {}
                    FpGraphic::Line { a, b, width, .. } => {
                        bp.line(fx(f, mm(*a)), fx(f, mm(*b)), width.mm64().max(W_MIN), col);
                    }
                    FpGraphic::Circle { c, r, width, .. } => {
                        bp.circle(fx(f, mm(*c)), r.mm64(), false, width.mm64().max(W_MIN), col);
                    }
                    FpGraphic::Arc {
                        c,
                        r,
                        start_deg,
                        end_deg,
                        width,
                        ..
                    } => {
                        let pts: Vec<[f64; 2]> = arc_pts(mm(*c), r.mm64(), *start_deg as f64, *end_deg as f64)
                            .into_iter()
                            .map(|q| fx(f, q))
                            .collect();
                        bp.path(&pts, width.mm64().max(W_MIN), col, false);
                    }
                }
            }
            // The designator as the 2D view places it (the shared plate; see `text_style::designator_plate`).
            if let Some(d) = crate::pcb_geom::text_style::designator_plate(f, def) {
                let (ha, va) = align_of(d.anchor);
                bp.text([d.at.x as f64, d.at.y as f64], &d.text, d.height as f64, ha, va, d.rot_deg as f64, col);
            }
        }
        for t in pcb.texts.iter().filter(|t| t.layer == l) {
            block_text(
                bp,
                mm(t.pos),
                &crate::project::params::expand(&t.text, &pcb.param_scope),
                t.height.mm64(),
                t.style.as_ref(),
                t.rot_deg as f64,
                col,
            );
        }
        // Footprint texts on this layer (placeholders filled in, turned as the part is).
        for bt in crate::pcb_geom::fp_texts::on_layer(pcb, l) {
            let (ha, va) = align_of(resolve_anchor(bt.style.as_ref(), (TbAlign::Center, TbVAlign::Middle)));
            bp.text(bt.at, &bt.text, bt.height, ha, va, bt.rot_deg as f64, col);
        }
    }
    if l == Layer::Mechanical(1) {
        let poly: Vec<[f64; 2]> = pcb.board_polygon().iter().map(|p| mm(*p)).collect();
        bp.path(&poly, W_OUTLINE, col, true);
    }
    // Graphics that belong to this layer, whatever the pass.
    for ln in pcb.lines.iter().filter(|x| x.layer == l) {
        bp.line(mm(ln.a), mm(ln.b), ln.width.mm64().max(W_MIN), col);
    }
    for k in &pcb.keepouts {
        if k.layer.unwrap_or(Layer::KeepOut) == l {
            let pts: Vec<[f64; 2]> = k.outline.iter().map(|p| mm(*p)).collect();
            bp.path(&pts, W_THIN, col, true);
        }
    }
    // Rooms (the Rooms layer) are not plotted: they are a layout aid, not part of the fabrication plots.
    for d in pcb.dimensions.iter().filter(|d| d.layer == l) {
        dimension_prims(bp, d, col);
    }
    for g in pcb.graphics.iter().filter(|g| g.layer == l) {
        if let BoardShapeKind::Image {
            min, max, rot, data, border, ..
        } = &g.shape
        {
            // A picture prints as itself, turned to its place in the box, with its border when it has one.
            if let Some((jpeg, px)) = picture_jpeg(data, *rot) {
                bp.picture([min[0].mm64(), min[1].mm64()], [max[0].mm64(), max[1].mm64()], jpeg, px);
            }
            if *border {
                let (pts, _) = g.shape.outline_mm();
                bp.path(&pts, g.width.mm64().max(W_MIN), col, true);
            }
            continue;
        }
        let (pts, closed) = g.shape.outline_mm();
        if g.shape.is_filled() {
            bp.fill(&pts, col);
        } else {
            bp.path(&pts, g.width.mm64().max(W_MIN), col, closed);
        }
    }
    for t in pcb
        .texts
        .iter()
        .filter(|t| t.layer == l && !matches!(l, Layer::TopOverlay | Layer::BottomOverlay))
    {
        block_text(
            bp,
            mm(t.pos),
            &crate::project::params::expand(&t.text, &pcb.param_scope),
            t.height.mm64(),
            t.style.as_ref(),
            t.rot_deg as f64,
            col,
        );
    }
}

/// A board text plotted at its anchor point `at` (mm). One line is one label set by the 3 x 3 anchor; several
/// lines are set one under the other, each centred on its place in the block, aligned by the line alignment.
/// `rot` turns the block about `at` (degrees, board sense).
fn block_text(bp: &mut Bp, at: [f64; 2], text: &str, size: f64, style: Option<&TextStyle>, rot: f64, col: Rgb) {
    let anchor = resolve_anchor(style, (TbAlign::Center, TbVAlign::Middle));
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if lines.len() < 2 {
        let (ha, va) = align_of(anchor);
        bp.text(at, text, size, ha, va, rot, col);
        return;
    }
    use crate::sheet_geom::text_style::{line_offsets, LINE_PITCH};
    let widths: Vec<f32> = lines.iter().map(|l| (super::font::width_em(l) * size) as f32).collect();
    let (block_w, offs) = line_offsets(&widths, style.map_or(TbAlign::Left, |s| s.line_align));
    let left = match anchor.0 {
        TbAlign::Left => 0.0,
        TbAlign::Center => -(block_w as f64) / 2.0,
        TbAlign::Right => -(block_w as f64),
    };
    let k = match anchor.1 {
        TbVAlign::Top => 0.0,
        TbVAlign::Middle => (lines.len() - 1) as f64 / 2.0,
        TbVAlign::Bottom => (lines.len() - 1) as f64,
    };
    for (i, line) in lines.iter().enumerate() {
        let x = left + offs[i] as f64 + widths[i] as f64 / 2.0;
        let y = (i as f64 - k) * LINE_PITCH as f64 * size;
        let d = rot_pt([x, y], rot);
        bp.text([at[0] + d[0], at[1] + d[1]], line, size, CENTER_H, MIDDLE, rot, col);
    }
}

/// The plot's alignment of a 3 x 3 anchor: horizontal (LEFT, CENTER_H, RIGHT) and vertical (TOP, MIDDLE, BOTTOM).
fn align_of(anchor: (TbAlign, TbVAlign)) -> (u8, u8) {
    let h = match anchor.0 {
        TbAlign::Left => LEFT,
        TbAlign::Center => CENTER_H,
        TbAlign::Right => RIGHT,
    };
    let v = match anchor.1 {
        TbVAlign::Top => TOP,
        TbVAlign::Middle => MIDDLE,
        TbVAlign::Bottom => BOTTOM,
    };
    (h, v)
}

/// One pad: a circle for round pads, else the rectangle through its corners (turned and mirrored
/// with the footprint).
fn pad_prims(bp: &mut Bp, f: &Footprint, pad: &PadDef, col: Rgb) {
    let c = mm(pad.pos);
    let half = [pad.size[0].mm64() / 2.0, pad.size[1].mm64() / 2.0];
    if pad.shape == PadShape::Round {
        let centre = fx(f, c);
        bp.circle(centre, half[0], true, 0.0, col);
    } else {
        let corners: Vec<[f64; 2]> = [[-half[0], -half[1]], [half[0], -half[1]], [half[0], half[1]], [-half[0], half[1]]]
            .iter()
            .map(|q| fx(f, [c[0] + q[0], c[1] + q[1]]))
            .collect();
        bp.fill(&corners, col);
    }
}

/// A linear dimension: extension lines, the dimension line, arrowheads and the text, as the editor
/// draws it (the text sits on the offset side, along the line).
fn dimension_prims(bp: &mut Bp, d: &Dimension, col: Rgb) {
    let a = mm(d.a);
    let b = mm(d.b);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    let n = if len < 1e-6 { [0.0, 0.0] } else { [dy / len, -dx / len] };
    let off = d.offset.mm64();
    let o = [n[0] * off, n[1] * off];
    let (ea, eb) = ([a[0] + o[0], a[1] + o[1]], [b[0] + o[0], b[1] + o[1]]);
    let lw = d.line_width.mm64().max(W_MIN);
    bp.line(a, ea, lw, col);
    bp.line(b, eb, lw, col);
    bp.line(ea, eb, lw, col);
    let dir = if len < 1e-6 {
        [1.0, 0.0]
    } else {
        [(eb[0] - ea[0]) / len, (eb[1] - ea[1]) / len]
    };
    let arrow = d.text_height.mm64().max(0.3);
    let half = arrow * 0.3;
    let perp = [-dir[1], dir[0]];
    for (tip, inward) in [(ea, dir), (eb, [-dir[0], -dir[1]])] {
        let base = [tip[0] + inward[0] * arrow, tip[1] + inward[1] * arrow];
        bp.fill(
            &[
                tip,
                [base[0] + perp[0] * half, base[1] + perp[1] * half],
                [base[0] - perp[0] * half, base[1] - perp[1] * half],
            ],
            col,
        );
    }
    let text = match d.text.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => format!("{:.2}mm", len),
    };
    let h = d.text_height.mm64();
    let at = [a[0] + dx * 0.5 + o[0] + n[0] * h * 0.8, a[1] + dy * 0.5 + o[1] + n[1] * h * 0.8];
    // Text reads left to right: flip the direction when it points left.
    let u = if dir[0] < 0.0 { [-dir[0], -dir[1]] } else { dir };
    let angle = u[1].atan2(u[0]).to_degrees();
    bp.text(at, &text, h, CENTER_H, MIDDLE, angle, col);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb;

    #[test]
    fn mirror_flips_x_inside_the_margin() {
        let f = Frame {
            lo: [0.0, 0.0],
            hi: [80.0, 60.0],
            mirror: true,
        };
        assert_eq!(f.p([0.0, 10.0]), [85.0, 15.0]);
        let g = Frame {
            lo: [0.0, 0.0],
            hi: [80.0, 60.0],
            mirror: false,
        };
        assert_eq!(g.p([0.0, 10.0]), [5.0, 15.0]);
    }

    #[test]
    fn a_board_away_from_the_origin_fills_its_page_from_the_margin() {
        let mut pcb = Pcb::default();
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        for mirror in [false, true] {
            let page = board_page(&pcb, &[Layer::KeepOut, Layer::Mechanical(1)], mirror);
            assert_eq!(page.size, [60.0 + 2.0 * MARGIN, 40.0 + 2.0 * MARGIN]);
            let f = Frame {
                lo: [10.0, 20.0],
                hi: [70.0, 60.0],
                mirror,
            };
            // The board's corners land on the page's margin box, mirrored or not.
            let (a, b) = (f.p([10.0, 20.0]), f.p([70.0, 60.0]));
            let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
            assert_eq!((x0, x1, a[1], b[1]), (MARGIN, 60.0 + MARGIN, MARGIN, 40.0 + MARGIN));
        }
    }

    #[test]
    fn bottom_footprint_pads_are_mirrored() {
        let mut f = demo_pcb().footprints[6].clone(); // R1 on top
        let top = fx(&f, [1.0, 0.0]);
        f.bottom = true;
        let bottom = fx(&f, [1.0, 0.0]);
        let pos = mm(f.pos);
        assert!((top[0] - pos[0] - 1.0).abs() < 1e-9);
        assert!((bottom[0] - pos[0] + 1.0).abs() < 1e-9);
    }

    #[test]
    fn demo_board_has_copper_and_outline_prims() {
        let pcb = demo_pcb();
        let page = board_page(&pcb, &super::super::default_layers(&pcb), false);
        let polylines = page.prims.iter().filter(|p| matches!(p, Prim::Polyline { .. })).count();
        let circles = page.prims.iter().filter(|p| matches!(p, Prim::Circle { .. })).count();
        assert!(polylines >= 14, "tracks and outline ({polylines})");
        assert!(circles >= 1, "vias and holes ({circles})");
        assert!(page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "DemoBoard v1.0")));
    }

    #[test]
    fn poured_copper_is_plotted_with_its_holes_on_its_layer() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let sq = |x0: f64, y0: f64, s: f64| {
            vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0)],
                [Nm::from_mm(x0 + s), Nm::from_mm(y0 + s)],
                [Nm::from_mm(x0), Nm::from_mm(y0 + s)],
            ]
        };
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: sq(0.0, 0.0, 20.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: sq(1.0, 1.0, 18.0),
                holes: vec![sq(8.0, 8.0, 2.0)],
            }],
        });
        let compounds = |layer: Layer| {
            board_page(&pcb, &[layer], false)
                .prims
                .iter()
                .filter_map(|p| match p {
                    Prim::Compound { rings, .. } => Some(rings.len()),
                    _ => None,
                })
                .collect::<Vec<usize>>()
        };
        assert_eq!(compounds(Layer::Top), vec![2], "the island with its hole");
        assert!(compounds(Layer::Bottom).is_empty(), "a pour is drawn on its own layer only");
    }

    #[test]
    fn norm_angles_gives_a_full_circle_for_zero_sweep() {
        assert_eq!(norm_angles(10.0, 10.0), (10.0, 370.0));
        assert_eq!(norm_angles(-90.0, 90.0), (270.0, 450.0));
    }

    #[test]
    fn a_footprint_text_is_plotted_on_its_layer_with_the_placeholders_filled() {
        use crate::model::{FootprintDef, FpText, Layer};
        use crate::units::Nm;
        let mut pcb = demo_pcb();
        let mut def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::ZERO; 2],
            text: "[.Designator]".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        pcb.fp_defs.insert("T".into(), def);
        let mut f = pcb.footprints[0].clone();
        f.footprint = "T".into();
        f.designator = "R42".into();
        f.bottom = false;
        pcb.footprints = vec![f];
        let page = board_page(&pcb, &super::super::default_layers(&pcb), false);
        assert!(
            page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "[R42]")),
            "the text is on the page with R42"
        );
        // The same text on a layer that is not plotted: nothing from it.
        pcb.fp_defs.get_mut("T").unwrap().texts[0].layer = Layer::Mechanical(15);
        let page = board_page(&pcb, &super::super::default_layers(&pcb), false);
        assert!(!page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "[R42]")));
    }
}
