//! The 3D view of the footprint canvas and the 3D Model section of its properties.
//!
//! The 3D view shows the footprint on a small piece of board (1.6 mm, the board's colours): pads and silkscreen as
//! thin slabs, the bodies of the definition, and its model files (`FootprintDef::models`, placed by their offset,
//! turns and scale). It is drawn in software with the board's camera (`view3d::Camera`: orbit, pan, zoom, Home fits
//! it), so the footprint canvas needs no GL context of its own. The scene is built from the definition and cached in
//! the UI memory by the definition's content, so an edit of a model shows at once and nothing is rebuilt otherwise.

use super::fp_canvas_tools::snap;
use crate::canvas::hud::{self, GAP, PAD, T};
use crate::mesh3d::{
    build,
    build::NamedMesh,
    model_paths::{self, ModelContext},
    Mesh,
};
use crate::model::{Footprint, FootprintDef, ModelRef, Pcb};
use crate::pcb::view_switch::{self, BoardView};
use crate::ui_kit::{self, pal};
use crate::units::Nm;
use crate::view3d::{Camera, SharedScene, ORBIT_DEG_PER_PX};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect, Response, Sense, Shape, Ui};
use std::sync::Arc;

/// Background of the 3D view (the board's 3D background).
const BG_3D: Color32 = Color32::from_rgb(0xf6, 0xf6, 0xf6);

/// What the canvas keeps for its 3D view: the camera, whether it has been fitted, the model selected in the list, the
/// body picked on the view, and the body being moved by a drag.
#[derive(Clone, Default)]
pub struct View3d {
    pub cam: Camera,
    pub fitted: bool,
    pub model_sel: usize,
    /// The model picked in the 3D view (drawn highlighted; Space or R turns it). None when no body is picked.
    pub body_sel: Option<usize>,
    /// The body a drag is moving (on the board plane); its definition before the drag is the undo step.
    pub body_drag: Option<BodyDrag>,
    /// The GL scene of the footprint (its board piece and parts), made when a GL context exists.
    pub gl: Option<SharedScene>,
}

/// A 3D model being moved by a drag: the model's index, the definition before the drag, the point the drag started
/// from (3D frame, on the plane of the model's height) and the model's offset at that time.
#[derive(Clone)]
pub struct BodyDrag {
    pub model: usize,
    pub start: [f32; 3],
    pub offset0: [Nm; 3],
}

/// The built scene of a footprint: every mesh (board piece included), and the meshes of each model file in the
/// order of `FootprintDef::models` (empty when the file does not load).
pub struct Built {
    pub all: Vec<Mesh>,
    /// The kind of each mesh of `all` ("board", "copper", "silk" or "body"), as the GL scene takes it.
    pub kinds: Vec<&'static str>,
    /// The model meshes alone (the tests read them; the views use `outline` and `all`).
    pub models: Vec<Vec<Mesh>>,
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// Projection of the bodies and models on the board plane, footprint mm (the 3D Body layer).
    pub outline: Vec<[f64; 2]>,
    /// The projection of each model alone (footprint mm, in the order of `FootprintDef::models`): the 2D canvas picks
    /// a model by it. Empty for a model that does not load.
    pub model_outlines: Vec<Vec<[f64; 2]>>,
}

/// Bounds of a set of meshes (min, max), None when they hold no vertex.
fn bounds_of<'a>(meshes: impl Iterator<Item = &'a Mesh>) -> Option<([f32; 3], [f32; 3])> {
    let mut acc: Option<([f32; 3], [f32; 3])> = None;
    for m in meshes.filter(|m| !m.positions.is_empty()) {
        let (lo, hi) = m.bounds();
        acc = Some(match acc {
            None => (lo, hi),
            Some((a, b)) => (
                [a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])],
                [b[0].max(hi[0]), b[1].max(hi[1]), b[2].max(hi[2])],
            ),
        });
    }
    acc
}

/// The meshes of the model files of `f` in the 3D frame, one list per model (empty when the file does not load).
fn model_meshes(f: &FootprintDef, ctx: &ModelContext) -> Vec<Vec<Mesh>> {
    f.models
        .iter()
        .map(|mr: &ModelRef| {
            if mr.scale.is_nan() || mr.scale <= 0.0 || mr.scale.is_infinite() {
                return vec![];
            }
            let Ok(r) = model_paths::resolve(&mr.path, ctx) else { return vec![] };
            // Never waits: a model still being read is drawn when it is ready (the repaint hook).
            match model_paths::load_ctx(
                &r.file,
                &ModelContext {
                    nonblocking: true,
                    ..ctx.clone()
                },
            ) {
                Ok(Some(list)) => list.iter().map(|m| build::model_body(m, mr)).collect(),
                _ => vec![],
            }
        })
        .collect()
}

/// The side of the board piece under a footprint, as a multiple of the larger side of the footprint's box.
pub const BOARD_SIDE: f32 = 1.5;

/// Corners (3D frame, mm) of the square board piece under a footprint: centred on the footprint's box (its parts and
/// its courtyard box, if it has one), with a side of `BOARD_SIDE` times the box's larger side. Without any part a
/// square of 6 mm stands at the origin.
pub fn board_square(f: &FootprintDef, parts: Option<([f32; 3], [f32; 3])>) -> ([f32; 2], [f32; 2]) {
    let mut boxed_xy = parts.map(|(lo, hi)| ([lo[0], lo[1]], [hi[0], hi[1]]));
    // The courtyard box is in footprint mm, y down: the 3D frame mirrors y.
    let [c0, c1] = f.courtyard_box();
    if c0 != c1 {
        let cb = ([c0[0].mm(), -c1[1].mm()], [c1[0].mm(), -c0[1].mm()]);
        boxed_xy = Some(match boxed_xy {
            None => cb,
            Some((a, b)) => ([a[0].min(cb.0[0]), a[1].min(cb.0[1])], [b[0].max(cb.1[0]), b[1].max(cb.1[1])]),
        });
    }
    let (lo, hi) = boxed_xy.unwrap_or(([-3.0, -3.0], [3.0, 3.0]));
    let side = BOARD_SIDE * (hi[0] - lo[0]).max(hi[1] - lo[1]);
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    ([c[0] - side / 2.0, c[1] - side / 2.0], [c[0] + side / 2.0, c[1] + side / 2.0])
}

/// Builds the scene of `f` the way the board's 3D view builds a board: a temporary board with this one footprint at
/// its origin, meshed by `mesh3d` (board piece with its stack-up, mask and drills, copper, silkscreen, bodies and
/// model files) with the board's colours. The board piece is a square around the footprint's parts.
pub fn build_scene(f: &FootprintDef, ctx: &ModelContext) -> Built {
    let mut pcb = Pcb::default();
    pcb.fp_defs.insert(f.name.clone(), f.clone());
    pcb.footprints.push(Footprint {
        pad_connect: vec![],
        pad_classes: vec![],
        uid: 1,
        footprint: f.name.clone(),
        designator: String::new(),
        comment: String::new(),
        pos: [Nm::ZERO; 2],
        rot_deg: 0.0,
        bottom: false,
        component: String::new(),
        locked: false,
        pad_nets: vec![],
        sch_uid: 0,
        designator_style: None,
        designator_offset: None,
        designator_rot: 0.0,
        show_designator: None,
        hide_comment: false,
    });
    // The parts alone give the size of the board piece; the board outline is then set to that square. The 3D frame
    // mirrors y against the board's y (down), so the corners are mirrored back.
    // First pass with no board outline, so the default board's own outline does not count as a part.
    pcb.outline = Some(vec![]);
    let parts = build::assembly_named_with(&pcb, ctx);
    let part_bounds = bounds_of(parts.iter().filter(|n| n.kind != "board").map(|n| &n.mesh));
    let (lo, hi) = board_square(f, part_bounds);
    let corner = |x: f32, y: f32| [Nm::from_mm_f32(x), Nm::from_mm_f32(-y)];
    pcb.outline = Some(vec![corner(lo[0], lo[1]), corner(hi[0], lo[1]), corner(hi[0], hi[1]), corner(lo[0], hi[1])]);
    let named = build::assembly_named_with(&pcb, ctx);
    let kinds: Vec<&'static str> = named.iter().map(|n| n.kind).collect();
    let all: Vec<Mesh> = named.into_iter().map(|n| n.mesh).collect();
    // The model files alone (their outlines and picking); the views draw `all`.
    let models = model_meshes(f, ctx);
    let body_meshes: Vec<Mesh> = f.bodies.iter().map(build::body_mesh).collect();
    let outline = crate::pcb::body_proj::mesh_outline(body_meshes.iter().chain(models.iter().flatten()));
    let model_outlines = models.iter().map(|m| crate::pcb::body_proj::mesh_outline(m.iter())).collect();
    let bounds = bounds_of(all.iter());
    Built {
        all,
        kinds,
        models,
        bounds,
        outline,
        model_outlines,
    }
}

/// Cache key of a scene: the parts that change it (pads, graphics, bodies, models and the path context).
fn scene_key(f: &FootprintDef, ctx: &ModelContext) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}|{:?}|{:?}|{:?}", f.pads, f.graphics, f.bodies, f.models).hash(&mut h);
    ctx.fingerprint().hash(&mut h);
    h.finish()
}

/// Memory key of the model context the app keeps for the footprint 3D view.
pub const MODEL_CTX_KEY: &str = "fp3d_model_ctx";

/// How model paths resolve in the app (the project, library and variables): the app stores it each frame
/// (`WorkbenchApp::update`), so `${LIB}` and the other variables resolve in this view too.
pub fn model_ctx(ui: &Ui) -> ModelContext {
    ui.ctx().data(|d| d.get_temp::<ModelContext>(egui::Id::new(MODEL_CTX_KEY))).unwrap_or_default()
}

/// The scene of `f`, built once per content (kept in the UI memory).
pub fn scene(ui: &Ui, f: &FootprintDef) -> Arc<Built> {
    let ctx = model_ctx(ui);
    let key = scene_key(f, &ctx);
    let id = egui::Id::new(("fp_canvas_3d_scene", f.name.as_str()));
    if let Some((k, b)) = ui.data(|d| d.get_temp::<(u64, Arc<Built>)>(id)) {
        if k == key {
            return b;
        }
    }
    let b = Arc::new(build_scene(f, &ctx));
    ui.data_mut(|d| d.insert_temp(id, (key, b.clone())));
    b
}

/// Draws the scene in `rect` with `cam`, painter's algorithm: front faces only, flat shading with the board's light.
pub fn paint(p: &Painter, rect: Rect, meshes: &[Mesh], cam: &Camera) {
    p.rect_filled(rect, 0.0, BG_3D);
    let aspect = (rect.width() / rect.height().max(1.0)).max(1e-3);
    let m = cam.view_proj(aspect);
    // Clip space to screen: x and y in -1..1 (y up) to the rectangle.
    let proj = |q: [f32; 3]| -> [f32; 3] {
        let c = [q[0], q[1], q[2], 1.0];
        let mut o = [0.0f32; 4];
        for (row, out) in o.iter_mut().enumerate() {
            *out = (0..4).map(|k| m[k * 4 + row] * c[k]).sum();
        }
        let w = if o[3].abs() < 1e-9 { 1e-9 } else { o[3] };
        [o[0] / w, o[1] / w, o[2] / w]
    };
    let to_screen = |n: [f32; 3]| pos2(rect.center().x + n[0] * rect.width() / 2.0, rect.center().y - n[1] * rect.height() / 2.0);
    let eye = cam.eye_dir();
    let light = cam.light_dir();
    let mut out = egui::Mesh::default();
    // Each mesh is sorted alone and drawn after the ones before it: the board piece goes first, so the parts on
    // it (pads, silkscreen) are drawn over its top face whatever their distance.
    for mesh in meshes {
        let mut tris: Vec<(f32, [Pos2; 3], Color32)> = Vec::new();
        for t in mesh.indices.as_chunks::<3>().0 {
            let (a, b, c) = (mesh.positions[t[0] as usize], mesh.positions[t[1] as usize], mesh.positions[t[2] as usize]);
            // Facing: the mean of the vertex normals (the meshes carry outward normals; a mirrored winding
            // would not say which side is out).
            let (na, nb, nc) = (mesh.normals[t[0] as usize], mesh.normals[t[1] as usize], mesh.normals[t[2] as usize]);
            let n = [na[0] + nb[0] + nc[0], na[1] + nb[1] + nc[1], na[2] + nb[2] + nc[2]];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len < 1e-12 {
                continue;
            }
            let n = [n[0] / len, n[1] / len, n[2] / len];
            if n[0] * eye[0] + n[1] * eye[1] + n[2] * eye[2] < 0.0 {
                continue;
            }
            let shade = 0.35 + 0.65 * (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]).max(0.0);
            let k = |x: u8| (x as f32 * shade).min(255.0) as u8;
            let col = Color32::from_rgb(k(mesh.color[0]), k(mesh.color[1]), k(mesh.color[2]));
            let (pa, pb, pc) = (proj(a), proj(b), proj(c));
            let depth = (pa[2] + pb[2] + pc[2]) / 3.0;
            tris.push((depth, [to_screen(pa), to_screen(pb), to_screen(pc)], col));
        }
        // Far first: larger clip depth is farther.
        tris.sort_by(|x, y| y.0.total_cmp(&x.0));
        for (_, q, col) in tris {
            let base = out.vertices.len() as u32;
            for pt in q {
                out.colored_vertex(pt, col);
            }
            out.add_triangle(base, base + 1, base + 2);
        }
    }
    p.add(Shape::mesh(out));
}

/// Puts the meshes of the footprint scene `built` into the GL scene `shared`, rebuilt only when the footprint changes.
pub fn sync_gl(shared: &SharedScene, f: &FootprintDef, built: &Built) {
    let key = scene_key(f, &ModelContext::default());
    if let Ok(mut s) = shared.lock() {
        s.board.sync(key, || {
            built
                .all
                .iter()
                .enumerate()
                .map(|(i, m)| NamedMesh {
                    name: format!("footprint {i}"),
                    kind: built.kinds.get(i).copied().unwrap_or("body"),
                    mesh: m.clone(),
                })
                .collect()
        });
    }
}

/// Orbit (left drag, unless a body is being moved), pan (right or middle drag), zoom (wheel) and Home (fit) of the
/// 3D view.
pub fn input(ui: &Ui, resp: &Response, v: &mut View3d, rect: Rect, bounds: Option<([f32; 3], [f32; 3])>) {
    if resp.dragged_by(PointerButton::Primary) && v.body_drag.is_none() {
        let d = resp.drag_delta();
        v.cam.orbit(-d.x * ORBIT_DEG_PER_PX, d.y * ORBIT_DEG_PER_PX);
    }
    if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) {
        let d = resp.drag_delta();
        let h = rect.height().max(1.0);
        v.cam.pan(d.x / h, d.y / h);
    }
    if resp.hovered() {
        let sc = ui.input(|i| i.raw_scroll_delta.y);
        if sc != 0.0 {
            v.cam.zoom((-sc * 0.002).exp());
        }
    }
    if resp.hovered() && ui.input(|i| i.key_pressed(egui::Key::Home)) {
        v.fitted = false;
    }
    if !v.fitted {
        if let Some((lo, hi)) = bounds {
            v.cam.fit_bounds(lo, hi);
        }
        v.fitted = true;
    }
}

/// The three tiles of the board view switcher (1 assembly, 2 2D, 3 3D) at `origin` (the bottom-left corner of
/// the box), drawn as the board's view box draws them; `avail` greys the views that cannot be selected.
/// Returns the view a click asks for.
pub fn board_view_tiles(ui: &mut Ui, origin: Pos2, cur: BoardView, avail: [bool; 3]) -> Option<BoardView> {
    let w = 3.0 * T + 2.0 * GAP + 2.0 * PAD;
    let box_h = T + 2.0 * PAD;
    let bx = Rect::from_min_size(pos2(origin.x, origin.y - box_h), vec2(w, box_h));
    let base = ui.id().with("board_view_tiles");
    hud::frame(ui, base, bx);
    let mut want = None;
    for (i, v) in BoardView::ALL.into_iter().enumerate() {
        let r = Rect::from_min_size(bx.min + vec2(PAD + i as f32 * (T + GAP), PAD), vec2(T, T));
        let on = avail[i];
        let resp = ui.interact(r, base.with(i), if on { Sense::click() } else { Sense::hover() });
        let fg = hud::tile_bg(ui.painter(), r, pal::ACCENT, v == cur, on, resp.hovered());
        view_switch::icon(ui.painter(), r.center() + vec2(-1.0, 0.0), v, fg);
        ui.painter().text(
            r.right_bottom() + vec2(-2.0, -1.0),
            Align2::RIGHT_BOTTOM,
            v.key(),
            FontId::proportional(7.0),
            fg,
        );
        let tip = if v == BoardView::Assembly { "Assembly (1)" } else { v.tip() };
        let resp = if on { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
        if resp.on_hover_text(tip).clicked() && on && v != cur {
            want = Some(v);
        }
    }
    want
}

/// The view tiles (2D and 3D, keys 2 and 3) at `origin` (the bottom-left corner of the box), the way the board's
/// view box draws them. Returns the right edge of the box and the view a tile click asks for (true = 3D).
pub fn view_tiles(ui: &mut Ui, origin: Pos2, is_3d: bool) -> (f32, Option<bool>) {
    let w = 2.0 * T + GAP + 2.0 * PAD;
    let box_h = T + 2.0 * PAD;
    let bx = Rect::from_min_size(pos2(origin.x, origin.y - box_h), vec2(w, box_h));
    let base = ui.id().with("fp_canvas_views");
    hud::frame(ui, base, bx);
    let mut want = None;
    for (i, v) in [BoardView::TwoD, BoardView::ThreeD].into_iter().enumerate() {
        let on = (v == BoardView::ThreeD) == is_3d;
        let r = Rect::from_min_size(bx.min + vec2(PAD + i as f32 * (T + GAP), PAD), vec2(T, T));
        let resp = ui.interact(r, base.with(i), Sense::click());
        let fg = hud::tile_bg(ui.painter(), r, pal::ACCENT, on, true, resp.hovered());
        view_switch::icon(ui.painter(), r.center() + vec2(-1.0, 0.0), v, fg);
        ui.painter().text(
            r.right_bottom() + vec2(-2.0, -1.0),
            Align2::RIGHT_BOTTOM,
            v.key(),
            FontId::proportional(7.0),
            fg,
        );
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(v.tip());
        if resp.clicked() && !on {
            want = Some(i == 1);
        }
    }
    (bx.max.x, want)
}

/// The 3D Body projection of the footprint on the canvas (its bodies and models, 45-degree hatch), given the canvas map to the screen.
pub fn model_outlines(p: &Painter, to_screen: &dyn Fn([f64; 2]) -> Pos2, built: &Built, col: Color32) {
    if built.outline.len() < 3 {
        return;
    }
    let pts: Vec<Pos2> = built.outline.iter().map(|q| to_screen(*q)).collect();
    crate::pcb::body_proj::draw_projection(p, &pts, col);
}

/// A closed polygon outline (footprint mm) in `col`, two points wide: the projection of a selected model.
pub fn outline_polygon(p: &Painter, to_screen: &dyn Fn([f64; 2]) -> Pos2, poly: &[[f64; 2]], col: Color32) {
    if poly.len() < 2 {
        return;
    }
    let mut pts: Vec<Pos2> = poly.iter().map(|q| to_screen(*q)).collect();
    pts.push(pts[0]);
    p.add(Shape::line(pts, eframe::egui::Stroke::new(2.0_f32, col)));
}

/// The 3D Model section of the properties: the models of the footprint (add, remove, select) and, for the selected
/// one, its offset (mm), turns (degrees) and scale. Returns true when the definition changed.
pub fn model_props(ui: &mut Ui, sel: &mut usize, body: &mut Option<usize>, f: &mut FootprintDef, mil: bool, msg: &mut Option<String>) -> bool {
    let before = f.models.clone();
    *sel = (*sel).min(f.models.len().saturating_sub(1));
    group(ui, "3D model", |ui| {
        if f.models.is_empty() {
            ui.weak("No model file: the footprint's bodies are drawn in 3D.");
        }
        for (i, m) in f.models.iter().enumerate() {
            let caption = super::panel_comp_preview::model_caption(&m.path);
            if ui.selectable_label(*sel == i, caption).clicked() {
                *sel = i;
                *body = Some(i);
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add_sized([96.0, 22.0], egui::Button::new("Add…")).clicked() {
                let picked = rfd::FileDialog::new()
                    .set_title("Add a 3D model")
                    .add_filter("3D models", &["step", "stp", "wrl", "wrz", "stl", "obj"])
                    .pick_file();
                if let Some(path) = picked {
                    f.models.push(ModelRef {
                        path: path.display().to_string(),
                        offset: [Nm::ZERO; 3],
                        rot_deg: [0.0; 3],
                        scale: 1.0,
                    });
                    *sel = f.models.len() - 1;
                    *body = Some(*sel);
                }
            }
            if ui
                .add_enabled_ui(!f.models.is_empty(), |ui| ui.add_sized([96.0, 22.0], egui::Button::new("Remove")))
                .inner
                .clicked()
            {
                f.models.remove(*sel);
                *sel = sel.saturating_sub(1);
                *body = None;
            }
        });
    });
    let Some(m) = f.models.get_mut(*sel) else {
        return f.models != before;
    };
    if let Err(e) = model_paths::resolve(&m.path, &model_ctx(ui)) {
        ui.add_space(4.0);
        ui.colored_label(pal::WEAK, e);
    }
    group(ui, "Position", |ui| {
        for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
            ui_kit::prop_row(ui, &format!("Offset {name}"), |ui| {
                super::fp_canvas::len_field(ui, &mut m.offset[k], mil, -10_000.0, 110.0)
            });
        }
    });
    group(ui, "Rotation", |ui| {
        for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
            ui_kit::prop_row(ui, &format!("Rotation {name}"), |ui| {
                ui.add_sized(
                    [110.0, 22.0],
                    egui::DragValue::new(&mut m.rot_deg[k]).speed(1.0).range(-360.0..=360.0).suffix(" °"),
                )
            });
        }
    });
    group(ui, "Scale", |ui| {
        ui_kit::prop_row(ui, "Scale", |ui| {
            ui.add_sized([110.0, 22.0], egui::DragValue::new(&mut m.scale).speed(0.01).range(0.001..=1000.0))
        });
        if m.scale <= 0.0 {
            *msg = Some("The model scale must be a positive number.".into());
        }
    });
    f.models != before
}

/// A group of rows in the Properties panel: a section header that opens and closes (kept in the UI memory), then
/// its rows, with the same spacing after each group.
fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let id = ui.id().with(("fp3d_group", title));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
    ui_kit::section(ui, title, &mut open);
    ui.data_mut(|d| d.insert_temp(id, open));
    if open {
        ui.add_space(4.0);
        add(ui);
    }
    ui.add_space(8.0);
}

/// The ray from the 3D camera through the screen point `p` of the 3D view `rect`: its origin and unit direction.
pub fn ray_at(cam: &Camera, rect: Rect, p: Pos2) -> ([f32; 3], [f32; 3]) {
    let (x, y) = (
        2.0 * (p.x - rect.center().x) / rect.width().max(1.0),
        -2.0 * (p.y - rect.center().y) / rect.height().max(1.0),
    );
    cam.ray(aspect_of(rect), x, y)
}

/// The viewport aspect ratio (width / height) of the 3D view, as the painting uses it.
fn aspect_of(rect: Rect) -> f32 {
    (rect.width() / rect.height().max(1.0)).max(1e-3)
}

/// The X and Y offset of a model dragged on the board plane. The model's offset is its position in the 3D frame
/// (`build::model_body` adds it unmirrored), so the offset moves by the same amount as the point under the pointer:
/// `start` and `now` are both 3D frame points on the plane of the model. Snapped to `grid` (no snap when zero).
pub fn moved_offset(offset0: [Nm; 3], start: [f32; 3], now: [f32; 3], grid: Nm) -> [Nm; 2] {
    let (dx, dy) = ((now[0] - start[0]) as f64, (now[1] - start[1]) as f64);
    let clamp = |v: f64| Nm::from_mm(v.clamp(-10_000.0, 10_000.0));
    [snap(clamp(offset0[0].mm64() + dx), grid), snap(clamp(offset0[1].mm64() + dy), grid)]
}

/// Where the ray `o` + t `d` meets the plane z = `z` (3D frame), when it does in front of the origin.
pub fn plane_point(o: [f32; 3], d: [f32; 3], z: f32) -> Option<[f32; 3]> {
    if d[2].abs() < 1e-6 {
        return None;
    }
    let t = (z - o[2]) / d[2];
    (t > 0.0).then(|| [o[0] + t * d[0], o[1] + t * d[1], z])
}

/// Entry distance of the ray (origin `o`, unit `d`) into the box `lo`..`hi`; None when it misses the box.
pub fn ray_box(o: [f32; 3], d: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> Option<f32> {
    let (mut t0, mut t1) = (f32::NEG_INFINITY, f32::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return None;
            }
        } else {
            let (a, b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
    }
    (t1 >= 0.0).then_some(t0.max(0.0))
}

/// The model whose box the screen point `p` of the 3D view is over (the nearest one), by the ray from the camera.
pub fn pick_model(built: &Built, cam: &Camera, rect: Rect, p: Pos2) -> Option<usize> {
    let (o, d) = ray_at(cam, rect, p);
    let mut best: Option<(usize, f32)> = None;
    for (i, meshes) in built.models.iter().enumerate() {
        let Some((lo, hi)) = bounds_of(meshes.iter()) else { continue };
        if let Some(t) = ray_box(o, d, lo, hi) {
            if best.is_none_or(|(_, bt)| t < bt) {
                best = Some((i, t));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// Outlines the box of model `i` of the scene in the accent colour, so the picked body reads as selected.
pub fn highlight_model(p: &Painter, rect: Rect, cam: &Camera, built: &Built, i: usize) {
    let Some((lo, hi)) = built.models.get(i).and_then(|m| bounds_of(m.iter())) else {
        return;
    };
    let aspect = aspect_of(rect);
    let corner = |k: usize| {
        let q = [
            if k & 1 == 0 { lo[0] } else { hi[0] },
            if k & 2 == 0 { lo[1] } else { hi[1] },
            if k & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let n = cam.project(aspect, q);
        pos2(rect.center().x + n[0] * rect.width() / 2.0, rect.center().y - n[1] * rect.height() / 2.0)
    };
    let stroke = egui::Stroke::new(2.0_f32, pal::ACCENT);
    for k in 0..8usize {
        for bit in [1usize, 2, 4] {
            if k & bit == 0 {
                p.line_segment([corner(k), corner(k | bit)], stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, ModelRef};
    use crate::units::Nm;

    /// An axis-aligned box as a mesh (test fixture).
    fn boxed(lo: [f32; 3], hi: [f32; 3], rgb: [u8; 3]) -> Mesh {
        let c = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        let faces: [([usize; 4], [f32; 3]); 6] = [
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
            ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
            ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
            ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
            ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
        ];
        let mut m = Mesh {
            color: [rgb[0], rgb[1], rgb[2], 255],
            ..Mesh::default()
        };
        for (quad, n) in faces {
            let base = m.positions.len() as u32;
            for k in quad {
                m.positions.push(c(k));
                m.normals.push(n);
            }
            m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    fn cube() -> Mesh {
        boxed([0.0; 3], [1.0; 3], [255, 255, 255])
    }

    #[test]
    fn a_model_placed_by_offset_and_turn_moves_and_turns() {
        // A unit cube turned a quarter about z (KiCad sense: +x goes to +y), then moved 2 mm along x: the cube
        // covers x 2..3 and, in the 3D frame, y -1..0 (the offset is not mirrored, see `build::model_body`).
        let mr = ModelRef {
            path: "x".into(),
            offset: [Nm::from_mm(2.0), Nm::ZERO, Nm::ZERO],
            rot_deg: [0.0, 0.0, 90.0],
            scale: 1.0,
        };
        let m = build::model_body(&cube(), &mr);
        let (lo, hi) = m.bounds();
        assert!((lo[0] - 2.0).abs() < 1e-5 && (hi[0] - 3.0).abs() < 1e-5, "x {lo:?} {hi:?}");
        assert!((lo[1] + 1.0).abs() < 1e-5 && (hi[1] - 0.0).abs() < 1e-5, "y3 {lo:?} {hi:?}");
    }

    #[test]
    fn a_scaled_model_keeps_its_offset() {
        let mr = ModelRef {
            path: "x".into(),
            offset: [Nm::ZERO, Nm::ZERO, Nm::from_mm(0.5)],
            rot_deg: [0.0; 3],
            scale: 2.0,
        };
        let (lo, hi) = build::model_body(&cube(), &mr).bounds();
        assert!((lo[2] - 0.5).abs() < 1e-5 && (hi[2] - 2.5).abs() < 1e-5);
        assert!((hi[0] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn the_scene_has_a_board_piece_under_the_parts() {
        let f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            pads: vec![crate::model::PadDef {
                size: [Nm::from_mm(1.0); 2],
                ..Default::default()
            }],
            ..FootprintDef::default()
        };
        let b = build_scene(&f, &ModelContext::default());
        let (lo, hi) = b.bounds.expect("bounds");
        // The board of the stack-up (1.6 mm by default) under the parts; the copper stands on its top.
        assert!((lo[2] + 1.6).abs() < 0.05, "board bottom at -1.6 mm, got {}", lo[2]);
        assert!(hi[2] > 0.0 && hi[2] < 0.5, "copper above the board, got {}", hi[2]);
        assert!(b.models.is_empty());
    }

    #[test]
    fn a_missing_model_draws_nothing_but_the_board() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        f.models.push(ModelRef {
            path: "/no/such/model.step".into(),
            offset: [Nm::ZERO; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        let b = build_scene(&f, &ModelContext::default());
        assert_eq!(b.models.len(), 1);
        assert!(b.models[0].is_empty());
        assert_eq!(b.kinds.first(), Some(&"board"), "the board piece comes first");
        assert!(!b.kinds.contains(&"body"), "no body: the failed model draws nothing");
    }

    #[test]
    fn the_scene_key_changes_with_the_models() {
        let ctx = ModelContext::default();
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let k0 = scene_key(&f, &ctx);
        f.models.push(ModelRef {
            path: "a.step".into(),
            offset: [Nm::ZERO; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        });
        assert_ne!(k0, scene_key(&f, &ctx));
    }
}

#[cfg(test)]
mod drag_tests {
    use super::*;
    use crate::units::Nm;
    use eframe::egui::vec2;

    /// The screen point of the 3D point `q` in the view `rect` with `cam`, as the painting maps it.
    fn screen_of(cam: &Camera, rect: Rect, q: [f32; 3]) -> Pos2 {
        let n = cam.project(aspect_of(rect), q);
        pos2(rect.center().x + n[0] * rect.width() / 2.0, rect.center().y - n[1] * rect.height() / 2.0)
    }

    #[test]
    fn a_dragged_body_stays_under_the_pointer_from_every_camera() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let mut cams = vec![];
        for perspective in [true, false] {
            for yaw in [-30.0f32, 0.0, 45.0, 90.0, 180.0, 250.0] {
                for pitch in [-60.0f32, -20.0, 0.0, 30.0, 45.0, 85.0] {
                    cams.push(Camera {
                        yaw,
                        pitch,
                        distance: 120.0,
                        perspective,
                        target: [0.5, -1.0, 0.0],
                    });
                }
            }
        }
        let mut checked = 0;
        for cam in &cams {
            for (dx, dy) in [(55.0f32, -31.0f32), (-40.0, 25.0), (0.0, 60.0), (-70.0, 0.0)] {
                let p0 = pos2(rect.center().x + 37.0, rect.center().y - 22.0);
                let p1 = p0 + vec2(dx, dy);
                // The body starts with its anchor (its X/Y offset) under the pointer, on the plane of its height.
                let (o, d) = ray_at(cam, rect, p0);
                let Some(start) = plane_point(o, d, 0.0) else { continue };
                let offset0 = [Nm::from_mm_f32(start[0]), Nm::from_mm_f32(start[1]), Nm::ZERO];
                let (o1, d1) = ray_at(cam, rect, p1);
                let Some(now) = plane_point(o1, d1, 0.0) else { continue };
                let [x, y] = moved_offset(offset0, start, now, Nm::ZERO);
                let anchor = [x.mm(), y.mm(), 0.0];
                let s = screen_of(cam, rect, anchor);
                assert!(
                    (s.x - p1.x).abs() < 0.05 && (s.y - p1.y).abs() < 0.05,
                    "yaw {} pitch {} delta {dx},{dy}: body at {s:?}, pointer at {p1:?}",
                    cam.yaw,
                    cam.pitch
                );
                checked += 1;
            }
        }
        assert!(checked > 100, "the drags were checked: {checked}");
    }

    #[test]
    fn a_drag_on_the_front_view_moves_the_offset_in_the_screen_direction() {
        // Looking from the front and a little above (yaw 0, pitch 30): screen right is +x, screen down is -y.
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let cam = Camera {
            yaw: 0.0,
            pitch: 30.0,
            distance: 100.0,
            perspective: false,
            target: [0.0; 3],
        };
        let (o, d) = ray_at(&cam, rect, rect.center());
        let start = plane_point(o, d, 0.0).unwrap();
        let (o, d) = ray_at(&cam, rect, rect.center() + vec2(10.0, 10.0));
        let now = plane_point(o, d, 0.0).unwrap();
        let [x, y] = moved_offset([Nm::ZERO; 3], start, now, Nm::ZERO);
        assert!(x.mm() > 0.0, "right on the screen is +x: {}", x.mm());
        assert!(y.mm() < 0.0, "down on the screen is -y of the 3D frame: {}", y.mm());
    }

    #[test]
    fn the_offset_snaps_to_the_grid() {
        let grid = Nm::from_mm(0.1);
        let [x, y] = moved_offset([Nm::from_mm(1.0), Nm::from_mm(-2.0), Nm::ZERO], [0.0, 0.0, 0.0], [0.26, -0.04, 0.0], grid);
        assert_eq!(x, Nm::from_mm(1.3));
        assert_eq!(y, Nm::from_mm(-2.0));
    }
}

#[cfg(test)]
mod square_tests {
    use super::*;
    use crate::app::fp_canvas_tools::smd_pad;
    use crate::model::{FootprintDef, PadLayers};
    use crate::units::Nm;

    #[test]
    fn the_board_piece_is_a_square_one_and_a_half_times_the_larger_side_centred_on_the_footprint() {
        // Two 1 mm pads at (+-0.5, +-1.5): the footprint is 2 mm wide and 4 mm high, so the square is 6 mm.
        let mut f = FootprintDef::default();
        for (n, (x, y)) in [(0.5, 1.5), (-0.5, -1.5)].into_iter().enumerate() {
            let at = [Nm::from_mm(x), Nm::from_mm(y)];
            f.pads.push(smd_pad(&(n + 1).to_string(), at, [Nm::from_mm(1.0); 2], PadLayers::Top));
        }
        let built = build_scene(&f, &ModelContext::default());
        let (lo, hi) = built.all[0].bounds();
        assert!((hi[0] - lo[0] - 6.0).abs() < 1e-3, "width {}", hi[0] - lo[0]);
        assert!((hi[1] - lo[1] - 6.0).abs() < 1e-3, "height {}", hi[1] - lo[1]);
        assert!(((lo[0] + hi[0]) / 2.0).abs() < 1e-3 && ((lo[1] + hi[1]) / 2.0).abs() < 1e-3);
        // the board piece is the first mesh, under the pads
        assert!(hi[2].abs() < 1e-6 && lo[2] < 0.0);
    }

    #[test]
    fn the_courtyard_box_takes_part_in_the_square() {
        let mut f = FootprintDef::default();
        f.courtyard = [[Nm::from_mm(-3.0), Nm::from_mm(-1.0)], [Nm::from_mm(3.0), Nm::from_mm(1.0)]];
        let (lo, hi) = board_square(&f, None);
        assert!((hi[0] - lo[0] - 9.0).abs() < 1e-3);
        assert!((hi[1] - lo[1] - 9.0).abs() < 1e-3);
    }

    #[test]
    fn a_ray_enters_a_box_it_points_at_and_misses_one_beside_it() {
        let (lo, hi) = ([-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]);
        // From above, straight down at the middle: enters the top at distance 5 from z = 7.
        let t = ray_box([0.0, 0.0, 7.0], [0.0, 0.0, -1.0], lo, hi).expect("the ray hits the box");
        assert!((t - 5.0).abs() < 1e-5);
        assert!(ray_box([3.0, 0.0, 7.0], [0.0, 0.0, -1.0], lo, hi).is_none(), "beside the box");
        assert!(ray_box([0.0, 0.0, 7.0], [0.0, 0.0, 1.0], lo, hi).is_none(), "the box is behind the ray");
    }

    #[test]
    fn a_ray_meets_the_plane_of_the_model_height_in_front_of_the_eye() {
        let p = plane_point([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 2.0).expect("a plane below the eye");
        assert!((p[2] - 2.0).abs() < 1e-6);
        assert!(plane_point([0.0, 0.0, 10.0], [0.0, 0.0, 1.0], 2.0).is_none(), "the plane is behind");
        assert!(plane_point([0.0, 0.0, 10.0], [1.0, 0.0, 0.0], 2.0).is_none(), "parallel to the plane");
    }

    #[test]
    fn the_pointer_at_the_centre_of_the_3d_view_picks_the_model_at_the_target() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let mut cam = Camera::default();
        cam.target = [0.0, 0.0, 0.0];
        let model = Mesh {
            positions: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 2.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        };
        let built = Built {
            all: vec![],
            kinds: vec![],
            models: vec![vec![model]],
            bounds: None,
            outline: vec![],
            model_outlines: vec![],
        };
        assert_eq!(pick_model(&built, &cam, rect, rect.center()), Some(0));
        // The far corner of the view is off the box.
        assert_eq!(pick_model(&built, &cam, rect, pos2(399.0, 299.0)), None);
    }
}
