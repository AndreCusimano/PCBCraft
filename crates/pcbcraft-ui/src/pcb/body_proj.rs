//! The 3D Body layer in 2D: the projection of a footprint's 3D bodies and models on the board plane.
//!
//! The projection is the convex hull of the vertices of the transformed meshes (footprint millimetres,
//! x right, y down as the 2D views draw it). It is drawn as a thin outline with a hatch of lines at 45 degrees,
//! clipped to the outline. The geometry helpers are pure and tested; the outline of a definition is cached.

use crate::mesh3d::build::{body_mesh, footprint_models};
use crate::mesh3d::model_paths::ModelContext;
use crate::mesh3d::Mesh;
use crate::model::{FootprintDef, Pcb};
use crate::pcb::draw2d::O_BODY;
use crate::pcb::{PView, PcbState};
use crate::pcb_geom::geom::fx;
use eframe::egui::{Color32, Painter, Pos2, Stroke};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Spacing of the 45-degree hatch lines on the screen, in pixels (perpendicular distance).
pub const HATCH_PX: f32 = 4.0;

type Pt = [f64; 2];

fn cross(o: Pt, a: Pt, b: Pt) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Convex hull (Andrew's monotone chain), counter-clockwise in a y-up frame. Fewer than three
/// distinct points give the distinct points themselves.
pub fn convex_hull(points: &[Pt]) -> Vec<Pt> {
    let mut p: Vec<Pt> = points.iter().copied().filter(|q| q[0].is_finite() && q[1].is_finite()).collect();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let mut hull: Vec<Pt> = Vec::with_capacity(2 * p.len());
    for &q in &p {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
            hull.pop();
        }
        hull.push(q);
    }
    let lower = hull.len() + 1;
    for &q in p.iter().rev().skip(1) {
        while hull.len() >= lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
            hull.pop();
        }
        hull.push(q);
    }
    hull.pop();
    hull
}

/// The projection of meshes given in the footprint-local 3D frame (y mirrored) as footprint millimetres.
pub fn mesh_outline<'a>(meshes: impl Iterator<Item = &'a Mesh>) -> Vec<Pt> {
    let mut pts = Vec::new();
    for m in meshes {
        pts.extend(m.positions.iter().map(|p| [p[0] as f64, -(p[1] as f64)]));
    }
    convex_hull(&pts)
}

/// Where the line `p + t * d` lies inside the convex polygon `poly` (either winding): the range of `t`,
/// or None when the line misses it. Cyrus-Beck clipping.
pub fn clip_line_convex(poly: &[Pt], p: Pt, d: Pt) -> Option<(f64, f64)> {
    let n = poly.len();
    if n < 3 {
        return None;
    }
    let area: f64 = (0..n).map(|i| cross([0.0, 0.0], poly[i], poly[(i + 1) % n])).sum();
    let s = if area >= 0.0 { 1.0 } else { -1.0 };
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let e = [b[0] - a[0], b[1] - a[1]];
        // Inside: s * cross(e, q - a) >= 0 with q = p + t d, i.e. num + t * den >= 0.
        let num = s * (e[0] * (p[1] - a[1]) - e[1] * (p[0] - a[0]));
        let den = s * (e[0] * d[1] - e[1] * d[0]);
        if den.abs() < 1e-12 {
            if num < 0.0 {
                return None;
            }
        } else if den > 0.0 {
            t0 = t0.max(-num / den);
        } else {
            t1 = t1.min(-num / den);
        }
    }
    (t0 <= t1 && t0.is_finite() && t1.is_finite()).then_some((t0, t1))
}

/// Whether `q` lies inside the convex polygon `poly` (either winding), or within `tol` of its edges outside it.
pub fn inside_convex(poly: &[Pt], q: Pt, tol: f64) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let area: f64 = (0..n).map(|i| cross([0.0, 0.0], poly[i], poly[(i + 1) % n])).sum();
    let s = if area >= 0.0 { 1.0 } else { -1.0 };
    (0..n).all(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let e = [b[0] - a[0], b[1] - a[1]];
        let len = (e[0] * e[0] + e[1] * e[1]).sqrt();
        if len < 1e-12 {
            return true;
        }
        s * (e[0] * (q[1] - a[1]) - e[1] * (q[0] - a[0])) / len >= -tol
    })
}

/// Hatch lines at 45 degrees (x - y = const) inside a convex polygon, `spacing` apart measured
/// across the lines, as segments. The polygon and the spacing are in the same units.
pub fn hatch_segments(poly: &[Pt], spacing: f64) -> Vec<(Pt, Pt)> {
    if poly.len() < 3 || spacing <= 0.0 || !spacing.is_finite() {
        return vec![];
    }
    let c_min = poly.iter().map(|q| q[0] - q[1]).fold(f64::INFINITY, f64::min);
    let c_max = poly.iter().map(|q| q[0] - q[1]).fold(f64::NEG_INFINITY, f64::max);
    let step = spacing * std::f64::consts::SQRT_2;
    let count = ((c_max - c_min) / step).ceil().min(4000.0) as usize;
    let mut out = Vec::new();
    for k in 0..=count {
        let c = c_min + k as f64 * step;
        // Points (c + t, t) satisfy x - y = c; t runs along the 45-degree direction.
        if let Some((t0, t1)) = clip_line_convex(poly, [c, 0.0], [1.0, 1.0]) {
            if t1 > t0 {
                out.push(([c + t0, t0], [c + t1, t1]));
            }
        }
    }
    out
}

/// Outline and 45-degree hatch of a projection, drawn in screen space (the view maps the outline to the screen,
/// which keeps convexity).
pub fn draw_projection(p: &Painter, outline: &[Pos2], col: Color32) {
    if outline.len() < 3 {
        return;
    }
    let stroke = Stroke::new(0.8_f32, col);
    for i in 0..outline.len() {
        p.line_segment([outline[i], outline[(i + 1) % outline.len()]], stroke);
    }
    let screen: Vec<Pt> = outline.iter().map(|q| [q.x as f64, q.y as f64]).collect();
    for (a, b) in hatch_segments(&screen, HATCH_PX as f64) {
        p.line_segment([Pos2::new(a[0] as f32, a[1] as f32), Pos2::new(b[0] as f32, b[1] as f32)], stroke);
    }
}

/// The projection of the bodies and models of a footprint definition, in footprint millimetres. Cached per
/// content of the definition and the model path context.
pub fn footprint_outline(def: &FootprintDef, ctx: &ModelContext) -> Arc<Vec<Pt>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<Vec<Pt>>>>> = OnceLock::new();
    use std::hash::{Hash, Hasher};
    // The 2D view never waits for a model: one still being read is left out, and the key includes the
    // models generation, so the outline is recomputed when it is ready.
    let ctx = ModelContext {
        nonblocking: true,
        ..ctx.clone()
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}|{:?}", def.bodies, def.models).hash(&mut h);
    ctx.fingerprint().hash(&mut h);
    crate::mesh3d::model_paths::models_generation().hash(&mut h);
    let key = h.finish();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return v;
    }
    let mut meshes: Vec<Mesh> = def.bodies.iter().map(body_mesh).collect();
    let (models, _) = footprint_models(def, &ctx);
    meshes.extend(models);
    let out = Arc::new(mesh_outline(meshes.iter()));
    if let Ok(mut c) = cache.lock() {
        c.insert(key, out.clone());
    }
    out
}

/// The side of the 3D Body rows a component belongs to: 0 = Top, 1 = Bottom.
pub fn side_index(bottom: bool) -> usize {
    usize::from(bottom)
}

/// The colour of the projections of the components on one side (0 = Top, 1 = Bottom), or None when that
/// side's row is hidden or the 3D Body object kind is off.
pub fn side_color(st: &PcbState, side: usize) -> Option<Color32> {
    if !st.body_vis[side] {
        return None;
    }
    st.obj_col(O_BODY, st.body_colors[side])
}

/// Draws the 3D Body projections of the board's footprints, each with the colour and visibility of its side.
pub fn draw_board(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    for f in &pcb.footprints {
        let Some(col) = side_color(st, side_index(f.bottom)) else { continue };
        let Some(def) = pcb.def_of(f) else { continue };
        let outline = footprint_outline(def, &st.model_ctx);
        if outline.len() < 3 {
            continue;
        }
        let pts: Vec<Pos2> = outline.iter().map(|q| pv.s(fx(f, eframe::egui::vec2(q[0] as f32, q[1] as f32)))).collect();
        draw_projection(p, &pts, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(poly: &[Pt]) -> f64 {
        (0..poly.len())
            .map(|i| poly[i][0] * poly[(i + 1) % poly.len()][1] - poly[(i + 1) % poly.len()][0] * poly[i][1])
            .sum::<f64>()
            / 2.0
    }

    #[test]
    fn hull_of_a_square_with_inner_points_is_the_square() {
        let pts = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0], [1.0, 1.0], [0.5, 1.5], [2.0, 0.0]];
        let h = convex_hull(&pts);
        assert_eq!(h.len(), 4);
        assert!((area(&h) - 4.0).abs() < 1e-9);
        assert!(area(&h) > 0.0, "counter-clockwise");
    }

    #[test]
    fn hull_of_fewer_than_three_points_is_the_points() {
        assert_eq!(convex_hull(&[[1.0, 1.0], [1.0, 1.0]]), vec![[1.0, 1.0]]);
        assert!(convex_hull(&[]).is_empty());
        // collinear points give a segment, not a polygon with area
        let h = convex_hull(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]);
        assert!(area(&h).abs() < 1e-12);
    }

    #[test]
    fn clip_through_a_square_gives_the_chord() {
        let sq = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        // horizontal line y = 2 crosses x from 0 to 4
        let (t0, t1) = clip_line_convex(&sq, [0.0, 2.0], [1.0, 0.0]).unwrap();
        assert!((t0 - 0.0).abs() < 1e-9 && (t1 - 4.0).abs() < 1e-9);
        // the same square wound the other way clips the same chord
        let rev: Vec<Pt> = sq.iter().rev().copied().collect();
        let (r0, r1) = clip_line_convex(&rev, [0.0, 2.0], [1.0, 0.0]).unwrap();
        assert!((r0 - 0.0).abs() < 1e-9 && (r1 - 4.0).abs() < 1e-9);
    }

    #[test]
    fn clip_misses_outside_lines() {
        let sq = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert!(clip_line_convex(&sq, [0.0, 5.0], [1.0, 0.0]).is_none());
        assert!(clip_line_convex(&sq[..2], [0.0, 1.0], [1.0, 0.0]).is_none());
    }

    #[test]
    fn hatch_lines_are_45_degrees_and_inside_the_polygon() {
        let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let segs = hatch_segments(&sq, 1.0);
        // x - y spans 20 mm, lines are 1 mm apart across: about 20 / sqrt(2) of them
        assert!(segs.len() >= 12 && segs.len() <= 20, "got {}", segs.len());
        for (a, b) in &segs {
            // 45 degrees: both ends differ by the same amount in x and y
            assert!(((b[0] - a[0]) - (b[1] - a[1])).abs() < 1e-9 && (b[0] - a[0]).abs() > 1e-9);
            for q in [a, b] {
                assert!(q[0] >= -1e-9 && q[0] <= 10.0 + 1e-9 && q[1] >= -1e-9 && q[1] <= 10.0 + 1e-9);
            }
            // every line keeps x - y constant
            assert!(((a[0] - a[1]) - (b[0] - b[1])).abs() < 1e-9);
        }
    }

    #[test]
    fn hatch_spacing_halves_the_count() {
        let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let coarse = hatch_segments(&sq, 2.0).len();
        let fine = hatch_segments(&sq, 1.0).len();
        assert!(fine > coarse && fine <= 2 * coarse + 2);
        assert!(hatch_segments(&sq, 0.0).is_empty());
        assert!(hatch_segments(&sq[..2], 1.0).is_empty());
    }

    #[test]
    fn a_box_body_projects_to_its_footprint_rectangle() {
        use crate::model::{Body3d, BodyKind, FootprintDef};
        use crate::units::Nm;
        let body = Body3d {
            kind: BodyKind::Box,
            offset: [Nm::ZERO, Nm::ZERO],
            size: [Nm::from_mm(2.0), Nm::from_mm(1.0)],
            height: Nm::from_mm(0.5),
            standoff: Nm::ZERO,
            color: [10, 10, 10],
            alpha: 255,
        };
        let def = FootprintDef {
            name: "B".into(),
            bodies: vec![body],
            ..FootprintDef::default()
        };
        let out = footprint_outline(&def, &ModelContext::default());
        assert_eq!(out.len(), 4);
        assert!((area(&out) - 2.0).abs() < 1e-3, "2 x 1 mm, got {}", area(&out));
        // a footprint without bodies or models has no projection
        assert!(footprint_outline(&FootprintDef::default(), &ModelContext::default()).is_empty());
    }

    #[test]
    fn a_point_is_inside_a_convex_polygon_of_either_winding() {
        let sq = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let rev: Vec<Pt> = sq.iter().rev().copied().collect();
        for poly in [&sq[..], &rev[..]] {
            assert!(inside_convex(poly, [2.0, 2.0], 0.0));
            assert!(!inside_convex(poly, [5.0, 2.0], 0.0));
            assert!(inside_convex(poly, [4.1, 2.0], 0.2), "within the tolerance of an edge");
        }
        assert!(!inside_convex(&sq[..2], [1.0, 0.0], 0.0), "not a polygon");
    }

    #[test]
    fn top_and_bottom_bodies_have_their_own_visibility_and_colour() {
        let mut st = PcbState::new();
        assert_eq!(side_index(false), 0);
        assert_eq!(side_index(true), 1);
        // both rows on: each side has its colour
        assert_eq!(side_color(&st, 0), Some(st.body_colors[0]));
        assert!(side_color(&st, 1).is_some());
        // Top off: only the Bottom components keep their projections
        st.body_vis = [false, true];
        assert!(side_color(&st, 0).is_none());
        assert!(side_color(&st, 1).is_some());
        // Bottom colour changed: the Top colour is not touched
        st.body_vis = [true, true];
        st.body_colors[1] = Color32::from_rgb(1, 2, 3);
        assert_ne!(side_color(&st, 0), side_color(&st, 1));
        // the 3D Body object kind off hides both sides
        st.obj_vis[O_BODY] = false;
        assert!(side_color(&st, 0).is_none() && side_color(&st, 1).is_none());
    }
}
