//! Components panel: the small 3D preview (software drawn, fixed isometric view, flat shading) and the
//! pure helpers behind the choosers and the column widths.

use super::*;
use crate::mesh3d::{build, model_paths::ModelContext, Mesh};
use crate::model::footprint::{FootprintDef, PadShape};
use eframe::egui::{Painter, Pos2, Vec2};
use std::sync::Arc;

/// Index into a list of `len` choices, clamped (0 when the list is empty).
pub(super) fn clamp_choice(len: usize, sel: usize) -> usize {
    sel.min(len.saturating_sub(1))
}

/// Short caption of a 3D model reference (file name without folders).
pub(super) fn model_caption(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Camera elevation, radians.
const EL: f32 = 0.6;

/// Direction towards the camera, screen right and screen up for the fixed isometric view.
fn basis() -> ([f32; 3], [f32; 3], [f32; 3]) {
    let c = std::f32::consts::FRAC_1_SQRT_2;
    let (se, ce) = EL.sin_cos();
    ([ce * c, -ce * c, se], [c, c, 0.0], [-se * c, se * c, ce])
}

/// Screen position (y down, unscaled) and depth (larger = nearer) of a 3D point (mm, z up).
pub(super) fn iso_project(p: [f32; 3]) -> ([f32; 2], f32) {
    let (v, r, u) = basis();
    ([dot(p, r), -dot(p, u)], dot(p, v))
}

/// Scale and offset that put `pts` (unscaled screen points) inside `r` with a margin.
pub(super) fn fit_view(pts: &[[f32; 2]], r: Rect) -> (f32, Vec2) {
    if pts.is_empty() {
        return (1.0, r.center().to_vec2());
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let (bw, bh) = ((hi[0] - lo[0]).max(1e-3), (hi[1] - lo[1]).max(1e-3));
    let s = ((r.width() - 12.0) / bw).min((r.height() - 12.0) / bh).max(0.01);
    let mid = vec2((lo[0] + hi[0]) / 2.0 * s, (lo[1] + hi[1]) / 2.0 * s);
    (s, r.center().to_vec2() - mid)
}

/// Pad outlines as flat polygons at z = 0 (3D frame: y mirrored).
pub(super) fn pad_polys(def: &FootprintDef) -> Vec<Vec<[f32; 3]>> {
    def.pads
        .iter()
        .map(|pd| {
            let (w, h) = (pd.size[0].mm(), pd.size[1].mm());
            let (cx, cy) = (pd.pos[0].mm(), pd.pos[1].mm());
            let (sr, cr) = pd.rot_deg.to_radians().sin_cos();
            let round = !matches!(pd.shape, PadShape::Rect);
            let n = if round { 14 } else { 4 };
            (0..n)
                .map(|i| {
                    let (x, y) = if round {
                        let a = i as f32 / n as f32 * std::f32::consts::TAU;
                        (a.cos() * w / 2.0, a.sin() * h / 2.0)
                    } else {
                        [(-w / 2.0, -h / 2.0), (w / 2.0, -h / 2.0), (w / 2.0, h / 2.0), (-w / 2.0, h / 2.0)][i]
                    };
                    [cx + x * cr - y * sr, -(cy + x * sr + y * cr), 0.0]
                })
                .collect()
        })
        .collect()
}

/// Meshes shown for a footprint: the chosen model file (`model` indexes `def.models`) when it loads,
/// otherwise the procedural bodies.
#[cfg(test)]
pub(super) fn preview_meshes(def: &FootprintDef, model: usize, ctx: &ModelContext) -> Vec<Mesh> {
    preview_meshes_or_pending(def, model, ctx).unwrap_or_default()
}

/// The preview meshes, or None while the model file is still being read in the background.
fn preview_meshes_or_pending(def: &FootprintDef, model: usize, ctx: &ModelContext) -> Option<Vec<Mesh>> {
    if let Some(m) = def.models.get(model) {
        let mut one = def.clone();
        one.models = vec![m.clone()];
        // Non-blocking: while the model is read, the preview shows nothing for it (the repaint hook redraws).
        let (meshes, out) = build::footprint_models(
            &one,
            &ModelContext {
                nonblocking: true,
                ..ctx.clone()
            },
        );
        if !meshes.is_empty() {
            return Some(meshes);
        }
        if out.pending {
            return None;
        }
    }
    Some(def.bodies.iter().map(build::body_mesh).collect())
}

/// Background of the 3D views (the same light grey as the board's 3D view).
const BG_3D: Color32 = Color32::from_rgb(0xf6, 0xf6, 0xf6);

/// Paints `meshes` (and the pads of `def` as a reference) in `r`, on the board's 3D background.
pub(crate) fn paint_3d(p: &Painter, r: Rect, def: &FootprintDef, meshes: &[Mesh]) {
    p.rect_filled(r, 2.0, BG_3D);
    let pads = pad_polys(def);
    let mut pts: Vec<[f32; 2]> = pads.iter().flatten().map(|q| iso_project(*q).0).collect();
    for m in meshes {
        pts.extend(m.positions.iter().map(|q| iso_project(*q).0));
    }
    let (s, off) = fit_view(&pts, r);
    let to = |q: [f32; 3]| {
        let (sp, _) = iso_project(q);
        pos2(sp[0] * s + off.x, sp[1] * s + off.y)
    };
    let mut out = egui::Mesh::default();
    for poly in &pads {
        let base = out.vertices.len() as u32;
        for q in poly {
            out.colored_vertex(to(*q), Color32::from_rgb(0xc8, 0x9a, 0x3c));
        }
        for i in 1..poly.len().saturating_sub(1) as u32 {
            out.add_triangle(base, base + i, base + i + 1);
        }
    }
    let (v, _, _) = basis();
    let light = {
        let l = [v[0] - 0.4, v[1] + 0.3, v[2] + 0.5];
        let n = dot(l, l).sqrt();
        [l[0] / n, l[1] / n, l[2] / n]
    };
    // Painter's algorithm: far triangles first; back faces are skipped.
    let mut tris: Vec<(f32, [Pos2; 3], Color32)> = Vec::new();
    for m in meshes {
        for t in m.indices.as_chunks::<3>().0 {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let n = m.normals[a];
            if dot(n, v) < -0.05 {
                continue;
            }
            let shade = 0.35 + 0.65 * dot(n, light).max(0.0);
            let k = |x: u8| (x as f32 * shade).min(255.0) as u8;
            let col = Color32::from_rgba_unmultiplied(k(m.color[0]), k(m.color[1]), k(m.color[2]), m.color[3].max(150));
            let depth = (iso_project(m.positions[a]).1 + iso_project(m.positions[b]).1 + iso_project(m.positions[c]).1) / 3.0;
            tris.push((depth, [to(m.positions[a]), to(m.positions[b]), to(m.positions[c])], col));
        }
    }
    tris.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, q, col) in tris {
        let base = out.vertices.len() as u32;
        for pt in q {
            out.colored_vertex(pt, col);
        }
        out.add_triangle(base, base + 1, base + 2);
    }
    p.add(egui::Shape::mesh(out));
}

/// The preview meshes of footprint `def`'s model `model` in the library folder `library_dir`, cached in the UI
/// memory by name (they are built once, not on every frame).
/// `project_dir` resolves `${KIPRJMOD}` (the models of a project library live in `<project>/Libs/3D Models`).
pub(crate) fn cached_meshes(
    ui: &egui::Ui,
    library_dir: Option<std::path::PathBuf>,
    project_dir: Option<std::path::PathBuf>,
    def: &FootprintDef,
    model: usize,
) -> Arc<Vec<Mesh>> {
    let ctx = ModelContext {
        library_dir,
        project_dir,
        ..Default::default()
    };
    let id = egui::Id::new(("comp_3d_cache", &def.name, model, ctx.fingerprint(), def.bodies.len(), def.models.len()));
    if let Some(m) = ui.data(|d| d.get_temp::<Arc<Vec<Mesh>>>(id)) {
        return m;
    }
    // While the model is read in the background nothing is cached: an empty result kept here would show
    // "No 3D model" for the rest of the session. The loader's repaint brings the next try.
    let Some(meshes) = preview_meshes_or_pending(def, model, &ctx) else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        return Arc::new(vec![]);
    };
    let m = Arc::new(meshes);
    ui.data_mut(|d| d.insert_temp(id, m.clone()));
    m
}

impl WorkbenchApp {
    /// The preview meshes of footprint `def`'s model `model` of the active library, cached for the session. A
    /// reference to the project folder (`${KIPRJMOD}`, the project library's models) is read from the active
    /// document's project folder.
    pub(super) fn preview_meshes_cached(&self, ui: &egui::Ui, def: &FootprintDef, model: usize) -> Arc<Vec<Mesh>> {
        let in_project = def.models.get(model).is_some_and(|m| m.path.contains("${KIPRJMOD}"));
        let project_dir = if in_project {
            self.active.and_then(|id| project_of(&self.ws, id)).map(|pi| self.project_folder_of(pi))
        } else {
            None
        };
        cached_meshes(ui, self.lib.file().parent().map(|d| d.to_path_buf()), project_dir, def, model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::footprint::builtin_footprints;

    #[test]
    fn choice_is_clamped() {
        assert_eq!(clamp_choice(0, 3), 0);
        assert_eq!(clamp_choice(2, 5), 1);
        assert_eq!(clamp_choice(3, 1), 1);
        assert_eq!(model_caption("${LIB}/a/b.step"), "b.step");
    }

    #[test]
    fn projection_fits_the_box() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 80.0));
        let cube: Vec<[f32; 2]> = (0..8)
            .map(|i| iso_project([(i & 1) as f32 * 4.0, ((i >> 1) & 1) as f32 * 2.0, ((i >> 2) & 1) as f32 * 3.0]).0)
            .collect();
        let (s, off) = fit_view(&cube, r);
        for p in &cube {
            let q = pos2(p[0] * s + off.x, p[1] * s + off.y);
            assert!(r.contains(q), "{q:?} outside {r:?}");
        }
        // A point higher up appears higher on screen.
        assert!(iso_project([0.0, 0.0, 5.0]).0[1] < iso_project([0.0; 3]).0[1]);
    }

    #[test]
    fn builtin_bodies_give_meshes() {
        let fp = builtin_footprints().into_iter().find(|d| !d.bodies.is_empty()).unwrap();
        let m = preview_meshes(&fp, 0, &ModelContext::default());
        assert_eq!(m.len(), fp.bodies.len());
        assert!(!pad_polys(&fp).is_empty());
    }
}
