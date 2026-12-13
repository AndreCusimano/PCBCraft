//! Real 3D view: renders `mesh3d` meshes with OpenGL (`glow`, through an egui paint
//! callback) behind this small interface, so the backend can be swapped later (macOS deprecates GL).
//!
//! Units: mm, z up, board top at z = 0 (see `mesh3d`). The camera orbits `target`; `yaw` is
//! degrees around z (0 = looking towards +y from -y), `pitch` degrees above the board plane.

pub mod gl;
pub mod view_cube;
pub use crate::project::tools3d;
pub mod gizmo;

use crate::mesh3d::build::{hidden_body_names, NamedMesh};
use crate::mesh3d::Mesh;
use crate::model::Pcb;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type V3 = [f32; 3];
/// Column-major 4x4 matrix.
pub type M4 = [f32; 16];

/// Vertical field of view of the perspective camera.
pub const FOV_Y_DEG: f32 = 45.0;
/// Orbit speed of the editor's mouse drag, degrees per screen point.
pub const ORBIT_DEG_PER_PX: f32 = 0.4;

static GL_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Set once at start-up from the eframe creation context (main.rs): true when the glow backend,
/// and so the paint callbacks of `gl`, are in use.
pub fn set_gl_available(on: bool) {
    GL_AVAILABLE.store(on, Ordering::Relaxed);
}

/// Whether the GL 3D view can be drawn (otherwise the editor keeps the painted 2.5D view).
pub fn gl_available() -> bool {
    GL_AVAILABLE.load(Ordering::Relaxed)
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-12 {
        mul(a, 1.0 / l)
    } else {
        a
    }
}
fn mat_mul(a: &M4, b: &M4) -> M4 {
    let mut o = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}
/// `m` (column-major) applied to point `p`.
pub fn m4_point(m: &M4, p: V3) -> V3 {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

fn union_bounds(acc: Option<(V3, V3)>, lo: V3, hi: V3) -> Option<(V3, V3)> {
    Some(match acc {
        None => (lo, hi),
        Some((l, h)) => (
            [l[0].min(lo[0]), l[1].min(lo[1]), l[2].min(lo[2])],
            [h[0].max(hi[0]), h[1].max(hi[1]), h[2].max(hi[2])],
        ),
    })
}

/// Camera orbiting a target (mm, z up).
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub target: [f32; 3],
    /// Degrees around z.
    pub yaw: f32,
    /// Degrees above the board plane, kept in -89..89.
    pub pitch: f32,
    pub distance: f32,
    pub perspective: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            target: [0.0; 3],
            yaw: -30.0,
            pitch: 45.0,
            distance: 150.0,
            perspective: true,
        }
    }
}

impl Camera {
    /// Unit vector from the target towards the eye.
    pub fn eye_dir(&self) -> V3 {
        let (y, p) = (self.yaw.to_radians(), self.pitch.to_radians());
        [p.cos() * y.sin(), -p.cos() * y.cos(), p.sin()]
    }
    pub fn eye(&self) -> V3 {
        add(self.target, mul(self.eye_dir(), self.distance))
    }
    /// Right, up and forward axes of the view (unit, orthogonal).
    pub fn axes(&self) -> (V3, V3, V3) {
        let f = mul(self.eye_dir(), -1.0);
        let mut r = cross(f, [0.0, 0.0, 1.0]);
        if len(r) < 1e-6 {
            r = self.right_fallback();
        }
        let r = norm(r);
        let u = cross(r, f);
        (r, u, f)
    }
    /// The axes when the eye is straight above or below the target (pitch +-90): the right axis is
    /// the one the yaw gives, so the picture still turns with the yaw.
    fn right_fallback(&self) -> V3 {
        let y = self.yaw.to_radians();
        [y.cos(), y.sin(), 0.0]
    }
    /// Near and far planes (distance from the eye).
    fn clip_planes(&self) -> (f32, f32) {
        ((self.distance * 0.01).max(1e-3), self.distance * 100.0)
    }
    /// Look-at matrix (column-major).
    pub fn view_matrix(&self) -> M4 {
        let (r, u, f) = self.axes();
        let e = self.eye();
        [
            r[0],
            u[0],
            -f[0],
            0.0, //
            r[1],
            u[1],
            -f[1],
            0.0, //
            r[2],
            u[2],
            -f[2],
            0.0, //
            -dot(r, e),
            -dot(u, e),
            dot(f, e),
            1.0,
        ]
    }
    /// Projection for a viewport aspect ratio (width / height).
    pub fn projection(&self, aspect: f32) -> M4 {
        let (n, fa) = self.clip_planes();
        let aspect = aspect.max(1e-3);
        let half = (FOV_Y_DEG.to_radians() / 2.0).tan();
        if self.perspective {
            let fy = 1.0 / half;
            [
                fy / aspect,
                0.0,
                0.0,
                0.0, //
                0.0,
                fy,
                0.0,
                0.0, //
                0.0,
                0.0,
                (fa + n) / (n - fa),
                -1.0, //
                0.0,
                0.0,
                2.0 * fa * n / (n - fa),
                0.0,
            ]
        } else {
            // Same visible height at the target as the perspective camera.
            let hh = self.distance * half;
            let hw = hh * aspect;
            [
                1.0 / hw,
                0.0,
                0.0,
                0.0, //
                0.0,
                1.0 / hh,
                0.0,
                0.0, //
                0.0,
                0.0,
                -2.0 / (fa - n),
                0.0, //
                0.0,
                0.0,
                -(fa + n) / (fa - n),
                1.0,
            ]
        }
    }
    /// View-projection matrix (column-major 4x4) for a viewport aspect ratio.
    pub fn view_proj(&self, aspect: f32) -> M4 {
        mat_mul(&self.projection(aspect), &self.view_matrix())
    }
    /// Direction the light comes from: near the eye, a little from the left and above.
    pub fn light_dir(&self) -> V3 {
        let (r, u, _) = self.axes();
        norm(add(add(mul(self.eye_dir(), 0.7), mul(r, -0.5)), mul(u, 0.6)))
    }

    /// Fits the camera to the bounds of the meshes (keeps yaw and pitch).
    #[cfg(test)]
    pub fn fit(&mut self, meshes: &[Mesh]) {
        let mut b: Option<(V3, V3)> = None;
        for m in meshes.iter().filter(|m| m.triangle_count() > 0) {
            let (lo, hi) = m.bounds();
            b = union_bounds(b, lo, hi);
        }
        if let Some((lo, hi)) = b {
            self.fit_bounds(lo, hi);
        }
    }
    /// Fits the camera to an axis-aligned box: the target moves to its centre and the distance
    /// makes its bounding sphere fill the vertical field of view.
    pub fn fit_bounds(&mut self, lo: [f32; 3], hi: [f32; 3]) {
        let centre = mul(add(lo, hi), 0.5);
        let radius = (len(sub(hi, lo)) / 2.0).max(1.0);
        self.target = centre;
        let half = (FOV_Y_DEG.to_radians() / 2.0).sin();
        self.distance = radius / half * 1.05;
    }
    /// Mouse orbit: `dx` and `dy` in degrees (yaw around z, pitch up/down). Pitch stays in -89..89.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw + dx).rem_euclid(360.0);
        self.pitch = (self.pitch + dy).clamp(-89.0, 89.0);
    }
    /// Mouse pan in the view plane: `dx` and `dy` in units of the viewport height (a drag of a
    /// whole viewport height moves the target by the height of the visible area). Positive `dy`
    /// means the pointer moved down on screen, so the scene follows it.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let (r, u, _) = self.axes();
        let visible = 2.0 * self.distance * (FOV_Y_DEG.to_radians() / 2.0).tan();
        self.target = add(self.target, add(mul(r, -dx * visible), mul(u, dy * visible)));
    }
    /// Zoom: the distance is multiplied by `factor` (> 1 moves away). Bad factors are ignored.
    pub fn zoom(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.distance = (self.distance * factor).clamp(0.05, 1e5);
        }
    }
    /// Views the board from the other side: mirrors the pitch and turns yaw by 180 degrees.
    pub fn flip_side(&mut self) {
        self.pitch = -self.pitch;
        self.yaw = (self.yaw + 180.0).rem_euclid(360.0);
    }
    /// Sets the angles and distance (pitch is clamped to -89..89).
    pub fn set(&mut self, yaw: f32, pitch: f32, distance: f32) {
        self.yaw = yaw.rem_euclid(360.0);
        self.pitch = pitch.clamp(-89.0, 89.0);
        self.distance = distance.clamp(0.05, 1e5);
    }
    /// Ray from the camera through a viewport point (normalised -1..1, y up), for picking.
    /// Returns (origin, unit direction).
    pub fn ray(&self, aspect: f32, x: f32, y: f32) -> ([f32; 3], [f32; 3]) {
        let (r, u, f) = self.axes();
        let half = (FOV_Y_DEG.to_radians() / 2.0).tan();
        if self.perspective {
            let d = norm(add(f, add(mul(r, x * half * aspect), mul(u, y * half))));
            (self.eye(), d)
        } else {
            let hh = self.distance * half;
            let p = add(self.target, add(mul(r, x * hh * aspect), mul(u, y * hh)));
            (sub(p, mul(f, 2.0 * self.distance)), f)
        }
    }
    /// Projects a world point to normalised device coordinates (x, y in -1..1, y up).
    pub fn project(&self, aspect: f32, p: V3) -> [f32; 3] {
        let m = self.view_proj(aspect);
        let c = [p[0], p[1], p[2], 1.0];
        let mut o = [0.0f32; 4];
        for (row, out) in o.iter_mut().enumerate() {
            *out = (0..4).map(|k| m[k * 4 + row] * c[k]).sum();
        }
        [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
    }
}

/// Index of the nearest mesh hit by a ray (Möller–Trumbore), and the distance.
#[cfg(test)]
pub fn pick(meshes: &[Mesh], origin: [f32; 3], dir: [f32; 3]) -> Option<(usize, f32)> {
    pick_iter(meshes.iter(), origin, dir)
}

fn pick_iter<'a>(meshes: impl Iterator<Item = &'a Mesh>, origin: V3, dir: V3) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (mi, m) in meshes.enumerate() {
        for t in m.indices.chunks(3).filter(|t| t.len() == 3) {
            let (a, b, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
            if let Some(d) = hit_triangle(origin, dir, a, b, c) {
                match best {
                    Some((_, bd)) if bd <= d => {}
                    _ => best = Some((mi, d)),
                }
            }
        }
    }
    best
}

/// Möller–Trumbore ray / triangle test; the distance along `dir` (unit) when hit in front of `origin`.
fn hit_triangle(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 1e-6).then_some(t)
}

/// Designator of a body mesh: "R1 body 2" -> "R1". Other names are returned unchanged.
pub fn designator_of(part: &str) -> &str {
    part.rsplit_once(" body ").map_or(part, |(d, _)| d)
}

/// CPU-side meshes of the assembly, rebuilt only when the key changes. `generation` counts the
/// rebuilds, so the renderer can re-upload exactly then.
#[derive(Default)]
pub struct BoardMeshes {
    key: Option<u64>,
    pub generation: u64,
    pub parts: Vec<NamedMesh>,
    /// Names (see `body_part_name`) of the components whose bodies are not drawn (`hidden_body_names`).
    /// Applied at draw and pick time, so a change does not re-upload the meshes.
    hidden: HashSet<String>,
    /// (generation, body_vis) the hidden set was built for.
    hidden_key: Option<(u64, [bool; 2])>,
    /// Column-major model matrix of each part (world = M · local); a part without one is drawn as it
    /// is. Changing them moves parts on the screen without re-uploading the meshes (assembly items).
    pub transforms: Vec<M4>,
}

impl BoardMeshes {
    /// Keeps the meshes when `key` is the same; otherwise rebuilds them with `build`. Returns true
    /// when they were rebuilt.
    pub fn sync(&mut self, key: u64, build: impl FnOnce() -> Vec<NamedMesh>) -> bool {
        if self.key == Some(key) {
            return false;
        }
        self.parts = build();
        self.key = Some(key);
        self.generation += 1;
        true
    }
    /// Rebuilds the hidden-body set with `build` when the meshes or `body_vis` changed since the
    /// last call (the set follows the meshes, so a rebuilt mesh set rebuilds it too). Returns true
    /// when it was rebuilt. The meshes themselves are not touched.
    pub fn sync_hidden(&mut self, body_vis: [bool; 2], build: impl FnOnce() -> HashSet<String>) -> bool {
        let k = (self.generation, body_vis);
        if self.hidden_key == Some(k) {
            return false;
        }
        self.hidden = build();
        self.hidden_key = Some(k);
        true
    }
    /// True when part `i` is a component body that is not drawn.
    pub fn part_hidden(&self, i: usize) -> bool {
        self.parts
            .get(i)
            .is_some_and(|p| p.kind == "body" && self.hidden.contains(designator_of(&p.name)))
    }
    /// Number of bodies not drawn (for tests and listings).
    #[cfg(test)]
    pub fn hidden_count(&self) -> usize {
        (0..self.parts.len()).filter(|&i| self.part_hidden(i)).count()
    }
    /// Bounds of all non-empty meshes (min, max).
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut b: Option<(V3, V3)> = None;
        for (i, m) in self.parts.iter().map(|p| &p.mesh).enumerate().filter(|(_, m)| m.triangle_count() > 0) {
            let (lo, hi) = m.bounds();
            match self.transforms.get(i) {
                None => b = union_bounds(b, lo, hi),
                Some(t) => {
                    for c in 0..8 {
                        let q = m4_point(
                            t,
                            [
                                if c & 1 == 0 { lo[0] } else { hi[0] },
                                if c & 2 == 0 { lo[1] } else { hi[1] },
                                if c & 4 == 0 { lo[2] } else { hi[2] },
                            ],
                        );
                        b = union_bounds(b, q, q);
                    }
                }
            }
        }
        b
    }

    /// The ray `origin` + t·`dir` in the coordinates of part `i` (its model matrix is rigid: the inverse
    /// is the transposed rotation). The distances t stay the same.
    fn local_ray(&self, i: usize, origin: V3, dir: V3) -> (V3, V3) {
        match self.transforms.get(i) {
            None => (origin, dir),
            Some(t) => {
                let d = sub(origin, [t[12], t[13], t[14]]);
                let rt = |v: V3| {
                    [
                        t[0] * v[0] + t[1] * v[1] + t[2] * v[2],
                        t[4] * v[0] + t[5] * v[1] + t[6] * v[2],
                        t[8] * v[0] + t[9] * v[1] + t[10] * v[2],
                    ]
                };
                (rt(d), rt(dir))
            }
        }
    }
    /// Name of the part nearest to a ray, if any is hit (board, copper, silk or a body).
    pub fn pick_part(&self, origin: V3, dir: V3) -> Option<&str> {
        // A body that is not drawn cannot be picked.
        let mut best: Option<(usize, f32)> = None;
        for i in (0..self.parts.len()).filter(|&i| !self.part_hidden(i)) {
            let (o, d) = self.local_ray(i, origin, dir);
            if let Some((_, t)) = pick_iter(std::iter::once(&self.parts[i].mesh), o, d) {
                if best.is_none_or(|(_, bt)| t < bt) {
                    best = Some((i, t));
                }
            }
        }
        Some(self.parts[best?.0].name.as_str())
    }
}

/// The 3D scene of one PCB editor: CPU meshes, the GPU copy and the part to highlight.
#[derive(Default)]
pub struct Scene {
    pub board: BoardMeshes,
    /// Designator of the component to draw highlighted (the editor's selection).
    pub highlight: Option<String>,
    pub(crate) gpu: gl::Gpu,
}

/// Shared between the editor (UI thread) and the paint callback.
pub type SharedScene = Arc<Mutex<Scene>>;

impl Scene {
    /// Rebuilds the meshes of `pcb` when its edit counter (`PcbState::edit_gen`) changed since the
    /// last call. Returns true when they were rebuilt.
    /// The footprint model files are resolved with `ctx`; a change of `ctx` also rebuilds.
    /// `body_vis` (the "3D Body" eyes, [Top, Bottom]) hides the bodies of the components on a side
    /// that is off; it changes the hidden set only, never the meshes.
    pub fn sync(&mut self, pcb: &Pcb, gen: u64, ctx: &crate::mesh3d::model_paths::ModelContext, body_vis: [bool; 2]) -> bool {
        // The models generation moves when a model finishes loading: a body skipped while it was read
        // is added then.
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (gen, ctx.fingerprint(), crate::mesh3d::model_paths::models_generation()).hash(&mut h);
            h.finish()
        };
        // The board's own meshes are in board coordinates (the assembly's model matrices do not apply).
        self.board.transforms.clear();
        // The meshes are shared with the assemblies that hold the board (`board_cache`).
        let rebuilt = self.board.sync(key, || (*crate::mesh3d::board_cache::board_meshes(pcb, ctx)).clone());
        self.board.sync_hidden(body_vis, || hidden_body_names(pcb, body_vis));
        rebuilt
    }
    /// Designator under a viewport point (`x`, `y` normalised 0..1 from the top-left), or the name
    /// of another part hit (board, copper, silk), or None.
    pub fn pick_at(&self, cam: &Camera, aspect: f32, x: f32, y: f32) -> Option<String> {
        let (o, d) = cam.ray(aspect, x * 2.0 - 1.0, 1.0 - y * 2.0);
        self.board.pick_part(o, d).map(|n| designator_of(n).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// Axis-aligned box with outward normals, 12 triangles (two per face).
    fn cube(lo: V3, hi: V3) -> Mesh {
        let mut positions = vec![];
        let mut normals = vec![];
        let mut indices = vec![];
        let faces: [(V3, [V3; 4]); 6] = [
            (
                [0.0, 0.0, 1.0],
                [[lo[0], lo[1], hi[2]], [hi[0], lo[1], hi[2]], [hi[0], hi[1], hi[2]], [lo[0], hi[1], hi[2]]],
            ),
            (
                [0.0, 0.0, -1.0],
                [[lo[0], hi[1], lo[2]], [hi[0], hi[1], lo[2]], [hi[0], lo[1], lo[2]], [lo[0], lo[1], lo[2]]],
            ),
            (
                [1.0, 0.0, 0.0],
                [[hi[0], lo[1], lo[2]], [hi[0], hi[1], lo[2]], [hi[0], hi[1], hi[2]], [hi[0], lo[1], hi[2]]],
            ),
            (
                [-1.0, 0.0, 0.0],
                [[lo[0], lo[1], hi[2]], [lo[0], hi[1], hi[2]], [lo[0], hi[1], lo[2]], [lo[0], lo[1], lo[2]]],
            ),
            (
                [0.0, 1.0, 0.0],
                [[lo[0], hi[1], lo[2]], [lo[0], hi[1], hi[2]], [hi[0], hi[1], hi[2]], [hi[0], hi[1], lo[2]]],
            ),
            (
                [0.0, -1.0, 0.0],
                [[lo[0], lo[1], lo[2]], [hi[0], lo[1], lo[2]], [hi[0], lo[1], hi[2]], [lo[0], lo[1], hi[2]]],
            ),
        ];
        for (n, q) in faces {
            let base = positions.len() as u32;
            for p in q {
                positions.push(p);
                normals.push(n);
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        Mesh {
            positions,
            normals,
            indices,
            color: [255; 4],
        }
    }

    #[test]
    fn target_projects_to_screen_centre() {
        for perspective in [true, false] {
            let cam = Camera {
                target: [3.0, -2.0, 1.0],
                perspective,
                ..Camera::default()
            };
            let p = cam.project(1.5, cam.target);
            assert!(close(p[0], 0.0) && close(p[1], 0.0), "perspective {perspective}: {p:?}");
            assert!(p[2] > -1.0 && p[2] < 1.0);
        }
    }

    #[test]
    fn projection_matches_known_points() {
        let half = (22.5f32).to_radians().tan();
        // yaw 0, pitch 0: the eye is on -y looking at +y, so +x is screen right.
        let cam = Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 100.0,
            perspective: true,
            target: [0.0; 3],
        };
        // A point at the target depth on the top edge of the 45 degree frustum: x_ndc = 1.
        let p = cam.project(1.0, [half * 100.0, 0.0, 0.0]);
        assert!(close(p[0], 1.0), "{p:?}");
        // Orthographic: the visible height at the target is 2 * distance * tan(fov / 2).
        let ortho = Camera { perspective: false, ..cam };
        let p = ortho.project(2.0, [half * 100.0 * 2.0, 0.0, 0.0]);
        assert!(close(p[0], 1.0), "{p:?}");
        let p = ortho.project(2.0, [0.0, 0.0, half * 100.0]);
        assert!(close(p[1], 1.0), "{p:?}");
    }

    #[test]
    fn orbit_clamps_pitch() {
        let mut cam = Camera::default();
        cam.orbit(0.0, 1000.0);
        assert_eq!(cam.pitch, 89.0);
        cam.orbit(0.0, -5000.0);
        assert_eq!(cam.pitch, -89.0);
        // Default yaw is -30; +370 wraps to 340 (yaw stays in 0..360).
        cam.orbit(370.0, 0.0);
        assert!(close(cam.yaw, 340.0), "{}", cam.yaw);
    }

    #[test]
    fn eye_side_follows_pitch() {
        let up = Camera {
            pitch: 45.0,
            ..Camera::default()
        };
        assert!(up.eye()[2] > up.target[2]);
        let down = Camera {
            pitch: -45.0,
            ..Camera::default()
        };
        assert!(down.eye()[2] < down.target[2]);
        let mut flipped = up.clone();
        flipped.flip_side();
        assert!(flipped.eye()[2] < flipped.target[2]);
    }

    #[test]
    fn pan_moves_target_in_view_plane() {
        let mut cam = Camera::default();
        let before = cam.target;
        cam.pan(0.1, -0.2);
        let moved = sub(cam.target, before);
        assert!(dot(moved, cam.eye_dir()).abs() < 1e-3, "no change of depth");
        assert!(len(moved) > 0.0);
    }

    #[test]
    fn zoom_scales_distance() {
        let mut cam = Camera::default();
        let d = cam.distance;
        cam.zoom(2.0);
        assert!(close(cam.distance, d * 2.0));
        cam.zoom(0.0);
        assert!(close(cam.distance, d * 2.0), "a zero factor is ignored");
    }

    #[test]
    fn fit_puts_all_bounds_in_view() {
        let meshes = [cube([-40.0, -10.0, -1.6], [40.0, 10.0, 0.0]), cube([50.0, 0.0, 0.0], [52.0, 3.0, 4.0])];
        for perspective in [true, false] {
            let mut cam = Camera {
                perspective,
                ..Camera::default()
            };
            cam.fit(&meshes);
            for m in &meshes {
                let (lo, hi) = m.bounds();
                for corner in 0..8 {
                    let p = [
                        if corner & 1 == 0 { lo[0] } else { hi[0] },
                        if corner & 2 == 0 { lo[1] } else { hi[1] },
                        if corner & 4 == 0 { lo[2] } else { hi[2] },
                    ];
                    let n = cam.project(1.0, p);
                    assert!(n[0].abs() <= 1.0 && n[1].abs() <= 1.0, "perspective {perspective}: {p:?} -> {n:?}");
                }
            }
        }
    }

    #[test]
    fn ray_through_centre_hits_target() {
        for perspective in [true, false] {
            let cam = Camera {
                perspective,
                ..Camera::default()
            };
            let (o, d) = cam.ray(1.5, 0.0, 0.0);
            assert!(close(len(d), 1.0));
            let t = dot(sub(cam.target, o), d);
            assert!(len(sub(add(o, mul(d, t)), cam.target)) < 1e-2, "perspective {perspective}");
        }
    }

    #[test]
    fn pick_hits_nearest_box() {
        let far = cube([-1.0, -1.0, 9.0], [1.0, 1.0, 11.0]);
        let near = cube([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]);
        let meshes = [far, near];
        // From (0,0,-5) towards +z the near box (index 1) is hit on its face z = -1, so t = 4.
        let (i, t) = pick(&meshes, [0.0, 0.0, -5.0], [0.0, 0.0, 1.0]).expect("hit");
        assert_eq!(i, 1);
        assert!(close(t, 4.0), "{t}");
        // A ray that misses to the side hits nothing.
        assert!(pick(&meshes, [5.0, 0.0, -5.0], [0.0, 0.0, 1.0]).is_none());
        // From z = 20 towards -z the far box (index 0) is nearest, on its face z = 11, so t = 9.
        let (i, t) = pick(&meshes, [0.0, 0.0, 20.0], [0.0, 0.0, -1.0]).expect("hit");
        assert_eq!(i, 0);
        assert!(close(t, 9.0), "{t}");
    }

    #[test]
    fn board_mesh_cache_rebuilds_only_on_key_change() {
        let mut cache = BoardMeshes::default();
        let part = |n: &str| NamedMesh {
            name: n.into(),
            kind: "body",
            mesh: cube([0.0; 3], [1.0; 3]),
        };
        assert!(cache.sync(7, || vec![part("R1 body 1")]));
        assert_eq!(cache.generation, 1);
        // Same key: no rebuild, the builder is not called.
        assert!(!cache.sync(7, || panic!("must not rebuild")));
        assert_eq!(cache.generation, 1);
        assert!(cache.sync(8, || vec![part("R2 body 1"), part("C1 body 1")]));
        assert_eq!(cache.generation, 2);
        assert_eq!(cache.parts.len(), 2);
        assert_eq!(cache.bounds(), Some(([0.0; 3], [1.0; 3])));
    }

    #[test]
    fn pick_part_names_the_designator() {
        let mut cache = BoardMeshes::default();
        cache.sync(1, || {
            vec![NamedMesh {
                name: "R7 body 2".into(),
                kind: "body",
                mesh: cube([-1.0; 3], [1.0; 3]),
            }]
        });
        let name = cache.pick_part([0.0, -5.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(name.map(designator_of), Some("R7"));
        assert_eq!(designator_of("Footprint 3 body 1"), "Footprint 3");
    }

    #[test]
    fn body_visibility_changes_the_hidden_set_not_the_meshes() {
        let mut pcb = crate::model::demo_pcb();
        pcb.footprints.truncate(2);
        for (i, f) in pcb.footprints.iter_mut().enumerate() {
            f.bottom = i == 1;
        }
        let ctx = crate::mesh3d::model_paths::ModelContext::default();
        let mut s = Scene::default();
        assert!(s.sync(&pcb, 1, &ctx, [true, true]), "first sync builds the meshes");
        let gen = s.board.generation;
        assert_eq!(s.board.hidden_count(), 0);
        // Toggling Top: the bodies go, the meshes are kept (no rebuild, no re-upload).
        assert!(!s.sync(&pcb, 1, &ctx, [false, true]));
        assert_eq!(s.board.generation, gen);
        let top_body_parts = s
            .board
            .parts
            .iter()
            .filter(|p| p.kind == "body" && designator_of(&p.name) == pcb.footprints[0].designator)
            .count();
        assert!(top_body_parts > 0, "the top part has bodies");
        assert_eq!(s.board.hidden_count(), top_body_parts);
        assert!(s
            .board
            .parts
            .iter()
            .enumerate()
            .filter(|(i, _)| s.board.part_hidden(*i))
            .all(|(_, p)| p.kind == "body"));
        // Same inputs: the hidden set is kept.
        assert!(!s.sync(&pcb, 1, &ctx, [false, true]));
        assert_eq!(s.board.hidden_count(), top_body_parts);
        // Bottom off as well, then both back on: nothing hidden again.
        assert!(!s.sync(&pcb, 1, &ctx, [false, false]));
        assert!(s.board.hidden_count() > top_body_parts);
        assert!(!s.sync(&pcb, 1, &ctx, [true, true]));
        assert_eq!(s.board.hidden_count(), 0);
        assert_eq!(s.board.generation, gen);
        // An edit (new counter) rebuilds the meshes and recomputes the hidden set for the current eyes.
        assert!(s.sync(&pcb, 2, &ctx, [false, true]));
        assert_eq!(s.board.generation, gen + 1);
        assert_eq!(s.board.hidden_count(), top_body_parts);
    }

    #[test]
    fn meshes_rebuild_only_when_the_edit_counter_changes() {
        let mut m = BoardMeshes::default();
        assert!(m.sync(0, Vec::new));
        assert!(!m.sync(0, || panic!("same counter must not rebuild")));
        assert!(m.sync(1, Vec::new));
        assert_eq!(m.generation, 2);
    }
}
