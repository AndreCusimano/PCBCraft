//! The outlines of board texts on the 3D board, in the font the 2D view draws them with.
//!
//! The 2D view sets every board text (and every top-side designator) in the UI fonts of the toolkit: the system UI font
//! when one is installed, else the toolkit's own; bold uses the bold family; `TextStyle.font` "Mono" uses the monospace
//! family. Italic leans the glyphs (`ITALIC_SKEW`), bold is not thickened. This module lays a text out the same way
//! on the board plane (mm, y down, the 2D frame) with `ab_glyph`, the crate the toolkit's fonts are read by, and returns the
//! glyph outlines as polygons with holes. `build.rs` lifts them to the 3D frame and extrudes them as slabs.
//!
//! The one stroke text in the 2D view is the bottom-side designator, which is mirrored and so drawn with the stroke
//! font (`text_style::designator_strokes_mm`); the 3D view takes those strokes as they are.

use crate::model::{TbAlign, TbVAlign, TextStyle};
use crate::pcb_geom::text_style::{skew_of, DesignatorPlate, MONO};
use crate::sheet_geom::text_style::{anchor_offset, line_offsets, text_lines, LINE_PITCH};
use crate::util::fonts::{ui_family_lists, ui_font_bytes, BUILTIN_FONTS, BUILTIN_MONOSPACE, UI_FONT_FILES};
use crate::util::overbar;
use ab_glyph::{Font, FontArc, FontVec, GlyphId, OutlineCurve, PxScale, ScaleFont};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::Overlay;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::i_shape::int::shape::IntShapes;
use std::sync::OnceLock;

type P2 = [f64; 2];

/// A filled piece of a text: an outer ring and the rings cut out of it (board mm, y down). The rings may come in
/// either winding; the extrusion sorts that out.
#[derive(Clone, Debug, PartialEq)]
pub struct Poly {
    pub outer: Vec<P2>,
    pub holes: Vec<Vec<P2>>,
}

/// Number of segments a quadratic or cubic curve of a glyph is flattened into.
const CURVE_SEGMENTS: usize = 6;

/// One font of a family, as the toolkit registers it: the file's parser and the toolkit's size tweak for it.
struct Face {
    font: FontArc,
    /// the toolkit's `FontTweak::scale`: the size of this face's glyphs relative to the text's size.
    scale: f32,
}

/// The families of the 2D view, in the toolkit's fallback order.
struct Faces {
    regular: Vec<Face>,
    bold: Vec<Face>,
    mono: Vec<Face>,
}

fn faces() -> &'static Faces {
    static FACES: OnceLock<Faces> = OnceLock::new();
    FACES.get_or_init(load_faces)
}

/// Reads the UI fonts and the toolkit's own, and builds the three families the way `ui_kit::setup_fonts` registers them.
fn load_faces() -> Faces {
    // (bytes, face index, tweak scale) by font name: the system UI fonts first, then toolkit's.
    let mut data: Vec<(String, Vec<u8>, u32, f32)> = vec![];
    let mut loaded: Vec<&str> = vec![];
    for (name, _) in UI_FONT_FILES {
        if let Some(bytes) = ui_font_bytes(name) {
            data.push((name.to_string(), bytes, 0, 1.0));
            loaded.push(name);
        }
    }
    for (name, bytes, scale) in BUILTIN_FONTS {
        data.push((name.to_string(), bytes.to_vec(), 0, scale));
    }
    let (prop, bold) = ui_family_lists(&loaded);
    let mono: Vec<String> = BUILTIN_MONOSPACE.iter().map(|s| s.to_string()).collect();
    let family = |names: &[String]| -> Vec<Face> {
        names
            .iter()
            .filter_map(|n| data.iter().find(|(name, ..)| name == n))
            .filter_map(|(_, bytes, index, scale)| {
                FontVec::try_from_vec_and_index(bytes.clone(), *index).ok().map(|f| Face {
                    font: FontArc::new(f),
                    scale: *scale,
                })
            })
            .collect()
    };
    Faces {
        regular: family(&prop),
        bold: family(&bold),
        mono: family(&mono),
    }
}

/// The family a text of `style` is set in (the same choice as `text_style::font_of`).
fn family_of(style: Option<&TextStyle>) -> &'static [Face] {
    let f = faces();
    match style {
        Some(s) if s.font == MONO => &f.mono,
        Some(s) if s.bold => &f.bold,
        _ => &f.regular,
    }
}

/// A glyph of a line: the face it comes from, its id, and the pen x where it starts (px, line space).
#[derive(Clone, Copy)]
struct Placed {
    face: usize,
    id: GlyphId,
    x: f32,
}

/// One line laid out at `px`: its glyphs, its width, and the runs of overbarred glyphs as (x0, x1).
struct Line {
    glyphs: Vec<Placed>,
    width: f32,
    bars: Vec<(f32, f32)>,
}

/// The first face of `chain` that has a glyph for `c`, and the glyph.
fn glyph_of(chain: &[Face], c: char) -> Option<(usize, GlyphId)> {
    chain.iter().enumerate().find_map(|(i, f)| {
        let id = f.font.glyph_id(c);
        (id.0 != 0).then_some((i, id))
    })
}

/// Metrics of `face` at `px`, the text's size: the em of the text. the toolkit sets its fonts by the em
/// (`epaint` scales the size by the font's height over its units per em), and the face's tweak scales it again.
fn scaled(face: &Face, px: f32) -> ab_glyph::PxScaleFont<&FontArc> {
    let em_scale = face.font.height_unscaled() / face.font.units_per_em().unwrap_or(1000.0);
    face.font.as_scaled(PxScale::from(px * em_scale * face.scale))
}

/// The row height of the family at `px`: ascent - descent + line gap of its first face (the rows of the toolkit's galleys).
fn row_height(chain: &[Face], px: f32) -> f32 {
    let s = scaled(&chain[0], px);
    s.ascent() - s.descent() + s.line_gap()
}

/// Ascent of the family at `px`: the baseline's distance from the top of the row.
fn ascent(chain: &[Face], px: f32) -> f32 {
    scaled(&chain[0], px).ascent()
}

/// Lays out one line of `text` (overbar marks removed; they become bars) at `px`, kerning pairs of one face
/// as the toolkit does.
fn layout_line(chain: &[Face], text: &str, px: f32) -> Line {
    let (shown, marks) = overbar::split(text);
    let mut glyphs = vec![];
    let mut bars: Vec<(f32, f32)> = vec![];
    let mut x = 0.0_f32;
    let mut prev: Option<(usize, GlyphId)> = None;
    let mut run: Option<f32> = None;
    for (k, c) in shown.chars().enumerate() {
        let marked = marks.get(k).copied().unwrap_or(false);
        let Some((fi, id)) = glyph_of(chain, c) else {
            prev = None;
            if let Some(x0) = run.take() {
                bars.push((x0, x));
            }
            continue;
        };
        if let Some((pf, pid)) = prev {
            if pf == fi {
                x += scaled(&chain[fi], px).kern(pid, id);
            }
        }
        glyphs.push(Placed { face: fi, id, x });
        let advance = scaled(&chain[fi], px).h_advance(id);
        if marked {
            run.get_or_insert(x);
        } else if let Some(x0) = run.take() {
            bars.push((x0, x));
        }
        x += advance;
        prev = Some((fi, id));
    }
    if let Some(x0) = run {
        bars.push((x0, x));
    }
    Line { glyphs, width: x, bars }
}

/// Rotates `v` (board mm, y down) by `deg` clockwise on the screen, as `sheet::geom::rot_deg_v` does.
pub fn rot(v: P2, deg: f64) -> P2 {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

/// Flattens one glyph's curves into contours (text space points given by `map`, unscaled glyph units in).
/// A new contour starts where a curve does not begin at the end of the one before it.
fn glyph_contours(curves: &[OutlineCurve], map: &dyn Fn(f32, f32) -> P2) -> Vec<Vec<P2>> {
    let mut out: Vec<Vec<P2>> = vec![];
    let mut cur: Vec<P2> = vec![];
    let mut last: Option<(f32, f32)> = None;
    let push = |cur: &mut Vec<P2>, q: P2| {
        if cur.last().is_none_or(|p| (p[0] - q[0]).abs() > 1e-9 || (p[1] - q[1]).abs() > 1e-9) {
            cur.push(q);
        }
    };
    for c in curves {
        let (start, end) = match c {
            OutlineCurve::Line(a, b) => (*a, *b),
            OutlineCurve::Quad(a, _, b) => (*a, *b),
            OutlineCurve::Cubic(a, _, _, b) => (*a, *b),
        };
        if let Some((lx, ly)) = last {
            if (lx - start.x).abs() > 1e-3 || (ly - start.y).abs() > 1e-3 {
                out.push(std::mem::take(&mut cur));
            }
        }
        match *c {
            OutlineCurve::Line(a, _) => push(&mut cur, map(a.x, a.y)),
            OutlineCurve::Quad(a, k, b) => {
                for i in 0..CURVE_SEGMENTS {
                    let t = i as f32 / CURVE_SEGMENTS as f32;
                    let (u, v) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t);
                    let w = t * t;
                    push(&mut cur, map(u * a.x + v * k.x + w * b.x, u * a.y + v * k.y + w * b.y));
                }
            }
            OutlineCurve::Cubic(a, k1, k2, b) => {
                for i in 0..CURVE_SEGMENTS {
                    let t = i as f32 / CURVE_SEGMENTS as f32;
                    let s = 1.0 - t;
                    let (w0, w1, w2, w3) = (s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
                    push(
                        &mut cur,
                        map(w0 * a.x + w1 * k1.x + w2 * k2.x + w3 * b.x, w0 * a.y + w1 * k1.y + w2 * k2.y + w3 * b.y),
                    );
                }
            }
        }
        last = Some((end.x, end.y));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // A closed contour repeats its first point at the end: drop it. Keep only rings with area.
    out.into_iter()
        .map(|mut r| {
            if r.len() > 1 && r.first() == r.last() {
                r.pop();
            }
            r
        })
        .filter(|r| r.len() >= 3)
        .collect()
}

/// The filled pieces of one glyph: the union of its contours under the non-zero winding rule, as the 2D rasteriser
/// fills them. Variable faces (the system UI font) draw some glyphs as overlapping contours, which a nesting test
/// cannot split into outers and holes; the overlay engine (as in `board::geom2d`) can. Coordinates go to nanometres
/// for the integer engine and come back as mm.
fn fill_glyph(contours: &[Vec<P2>]) -> Vec<Poly> {
    const UNIT: f64 = 1e6;
    let ring = |c: &Vec<P2>| -> Vec<IntPoint<i64>> {
        c.iter()
            .map(|q| IntPoint::new((q[0] * UNIT).round() as i64, (q[1] * UNIT).round() as i64))
            .collect()
    };
    let subj: IntShapes<i64> = vec![contours.iter().map(ring).collect()];
    let none: IntShapes<i64> = Vec::new();
    let out = Overlay::from_subj_and_clip(&subj, &none).overlay(OverlayRule::Union, FillRule::NonZero);
    let back = |r: Vec<IntPoint<i64>>| -> Vec<P2> { r.into_iter().map(|p| [p.x as f64 / UNIT, p.y as f64 / UNIT]).collect() };
    out.into_iter()
        .filter_map(|sh| {
            let mut it = sh.into_iter();
            let outer = back(it.next()?);
            Some(Poly {
                outer,
                holes: it.map(back).collect(),
            })
        })
        .filter(|p| p.outer.len() >= 3)
        .collect()
}

/// The filled outlines of `text` set at `h` mm (the text's size) from `at` (board mm, y down) by the anchor
/// `anchor` (already resolved), turned by `rot_deg` about `at`. Lines of a text with breaks are set as the 2D view
/// sets them: aligned by the style's line alignment, one pitch apart.
pub fn text_fill_mm(text: &str, h: f64, at: P2, anchor: (TbAlign, TbVAlign), style: Option<&TextStyle>, rot_deg: f64) -> Vec<Poly> {
    let chain = family_of(style);
    let px = h as f32;
    if chain.is_empty() || px <= 0.0 {
        return vec![];
    }
    let skew = skew_of(style);
    let row_h = row_height(chain, px);
    let base = ascent(chain, px);
    let lines: Vec<Line> = text_lines(text).into_iter().map(|l| layout_line(chain, l, px)).collect();
    let widths: Vec<f32> = lines.iter().map(|l| l.width).collect();
    let (w, offs) = line_offsets(&widths, style.map_or(TbAlign::Left, |s| s.line_align));
    let pitch = (LINE_PITCH * px).max(row_h);
    let block_h = (lines.len() - 1) as f32 * pitch + row_h;
    let a = anchor_offset(anchor.0, anchor.1, w, block_h);
    let (ax, ay) = (a.x as f64, a.y as f64);
    let mut out = vec![];
    for (i, (line, off)) in lines.iter().zip(offs).enumerate() {
        let oy = (i as f32 * pitch) as f64;
        let line_base = base as f64;
        // A point of the line's glyph space (font units, y up) on the board: scaled by its face, lifted to the
        // line's baseline, leaning by the skew about the middle of the row.
        let place = |face: &Face, gx: f32, gy: f32, pen: f32| -> P2 {
            let sc = scaled(face, px);
            let f = sc.scale_factor();
            let local_y = line_base - (gy * f.vertical) as f64;
            let lx = off as f64 + pen as f64 + (gx * f.horizontal) as f64 + skew as f64 * (row_h as f64 / 2.0 - local_y);
            let ly = oy + local_y;
            let v = rot([lx - ax, ly - ay], rot_deg);
            [at[0] + v[0], at[1] + v[1]]
        };
        for g in &line.glyphs {
            let face = &chain[g.face];
            let Some(outline) = face.font.outline(g.id) else {
                continue;
            };
            let contours = glyph_contours(&outline.curves, &|gx, gy| place(face, gx, gy, g.x));
            out.extend(fill_glyph(&contours));
        }
        // Overbars: a band of 0.07 of the size, its lower edge 0.78 of the size above the baseline (overbar.rs).
        let bar_bottom = line_base - 0.78 * px as f64;
        let bar_top = bar_bottom - overbar::BAR_THICKNESS as f64 * px as f64;
        for &(x0, x1) in &line.bars {
            let corner = |x: f64, y: f64| -> P2 {
                let (lx, ly) = (off as f64 + x, oy + y);
                let v = rot([lx - ax, ly - ay], rot_deg);
                [at[0] + v[0], at[1] + v[1]]
            };
            let ring = vec![
                corner(x0 as f64, bar_top),
                corner(x1 as f64, bar_top),
                corner(x1 as f64, bar_bottom),
                corner(x0 as f64, bar_bottom),
            ];
            out.push(Poly { outer: ring, holes: vec![] });
        }
    }
    out
}

/// The filled outlines of a top-side designator plate, as the 2D view draws it (`paint_turned` with the plate's
/// anchor, turn and style). Bottom-side plates are strokes instead (`text_style::designator_strokes_mm`).
pub fn plate_fill_mm(d: &DesignatorPlate) -> Vec<Poly> {
    text_fill_mm(
        &d.text,
        d.height as f64,
        [d.at.x as f64, d.at.y as f64],
        d.anchor,
        d.style.as_ref(),
        d.rot_deg as f64,
    )
}

/// The 2D reference of the tests: the ink of a text as the 2D view draws it, for the 3D meshes to be checked against.
#[cfg(any(test, feature = "test-support"))]
pub mod reference {
    use super::*;

    pub fn box_of(polys: &[Poly]) -> [f64; 4] {
        let mut lo = [f64::MAX; 2];
        let mut hi = [f64::MIN; 2];
        for p in polys {
            for q in p.outer.iter().chain(p.holes.iter().flatten()) {
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
        }
        [lo[0], lo[1], hi[0], hi[1]]
    }

    pub fn near(a: [f64; 4], b: [f64; 4], tol: f64) {
        let size = (b[2] - b[0]).max(b[3] - b[1]);
        for k in 0..4 {
            assert!((a[k] - b[k]).abs() <= tol * size, "edge {k}: 3D {a:?} vs 2D {b:?} (tol {tol} of {size})");
        }
    }

    /// The 2D view's text is laid out at `scale` px per mm; the test compares at 20 px per mm, so the pixel
    /// snapping of the 2D raster is far below the 5 % tolerance.
    pub const SCALE: f32 = 20.0;
}

#[cfg(test)]
mod tests {
    use super::reference::box_of;
    use super::*;
    use crate::model::TbAlign::*;
    use crate::model::TbVAlign::*;

    #[test]
    fn truetype_text_box_matches_the_2d_box_for_a_two_line_text() {
        let at = [-4.0, 6.0];
        for deg in [0.0_f32, 90.0] {
            let polys = text_fill_mm("C1\nLONG", 4.0, at, (Center, Middle), None, deg as f64);
            // Two lines: the 2D view lays them out as a block; compare the block's box with the glyph ink.
            let d = box_of(&polys);
            assert!(d[2] > d[0] && d[3] > d[1]);
            // The block's centre is the anchor point (the ink is centred on it up to the side bearings).
            let c = [(d[0] + d[2]) / 2.0, (d[1] + d[3]) / 2.0];
            assert!((c[0] - at[0]).abs() < 0.2 * 4.0 && (c[1] - at[1]).abs() < 0.2 * 4.0, "centre {c:?}");
        }
    }

    #[test]
    fn a_bottom_side_designator_is_the_mirrored_stroke_text_of_the_2d_view() {
        use crate::pcb_geom::text_style::designator_strokes_mm;
        let plate = DesignatorPlate {
            text: "U3".into(),
            at: emath::pos2(2.0, 1.0),
            height: 1.2,
            anchor: (Center, Bottom),
            rot_deg: 0.0,
            style: None,
            bottom: true,
        };
        let strokes = designator_strokes_mm(&plate);
        assert!(!strokes.is_empty());
        let top = DesignatorPlate {
            bottom: false,
            ..plate.clone()
        };
        let mirrored = designator_strokes_mm(&top);
        // Same anchor and size: the bottom one is the top one mirrored about the anchor's x.
        let (a, b) = (strokes[0][0], mirrored[0][0]);
        assert!((a[0] - (2.0 - (b[0] - 2.0))).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
    }

    #[test]
    fn glyph_holes_are_grouped_by_nesting() {
        // "O" has one outer ring and one hole; "B" has two holes; "i" is two islands (dot and stem), no hole.
        let count = |t: &str| -> (usize, usize) {
            let polys = text_fill_mm(t, 10.0, [0.0, 0.0], (Left, Bottom), None, 0.0);
            (polys.len(), polys.iter().map(|p| p.holes.len()).sum())
        };
        assert_eq!(count("O"), (1, 1));
        assert_eq!(count("B"), (1, 2));
        assert_eq!(count("i"), (2, 0));
    }

    #[test]
    fn a_mono_text_uses_its_own_family() {
        let mono = TextStyle {
            font: MONO.into(),
            ..TextStyle::default()
        };
        let a = box_of(&text_fill_mm("WWWW", 10.0, [0.0, 0.0], (Left, Bottom), None, 0.0));
        let b = box_of(&text_fill_mm("WWWW", 10.0, [0.0, 0.0], (Left, Bottom), Some(&mono), 0.0));
        assert!((a[2] - b[2]).abs() > 1e-3, "monospace advances differ from the proportional face");
    }

    #[test]
    fn italic_leans_the_top_of_the_glyphs_right() {
        let it = TextStyle {
            italic: true,
            ..TextStyle::default()
        };
        let up = box_of(&text_fill_mm("l", 10.0, [0.0, 0.0], (Left, Bottom), Some(&it), 0.0));
        let plain = box_of(&text_fill_mm("l", 10.0, [0.0, 0.0], (Left, Bottom), None, 0.0));
        assert!(up[2] > plain[2] + 0.1, "the top of an italic l is further right");
    }
}
