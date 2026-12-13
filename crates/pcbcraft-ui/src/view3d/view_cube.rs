//! View cube: a small cube in the top-right corner of a 3D view that turns with the camera, the way 3D CAD
//! tools show the orientation. It is painted straight on the canvas (no panel behind it). Each visible face has
//! 9 zones: its centre, its four edges and its four corners (26 directions in all, `Zone`). A click on a face
//! centre looks straight at that face with the orthographic projection; a click on an edge or a corner looks
//! along that diagonal (the projection stays). The camera turns there in a short animation (`ANIM_S`); the
//! target and the distance stay, so the zoom does not jump. Dragging the cube orbits the view. The face names are printed on the faces, so they turn and skew with them. Under the cube
//! are four buttons: Perspective and Orthographic (the projection, the angles stay), Flip board (the other side)
//! and Home (the standard iso view in perspective, fitted to the board). The board's 3D view and the footprint
//! editor's 3D view both use it.
//!
//! The cube only needs the camera's rotation, so it is drawn with a plain orthographic projection whatever the
//! projection of the view. Its pointer test works in cube units (x right, y up).
//!
//! Use: `handle` before the canvas reads its pointer (it registers the widgets, runs the clicks on `cam` and
//! reports whether the pointer is on the cube or its buttons, so the canvas can skip that input), then `paint`
//! after the canvas is drawn.

use super::{add, dot, mul, Camera, V3};
use crate::ui_kit::{paint_icon, Icon};
use eframe::egui::epaint::Vertex;
use eframe::egui::{pos2, vec2, Color32, CursorIcon, FontId, Mesh, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};

/// Length of the camera's turn to a clicked zone (seconds).
pub const ANIM_S: f64 = 0.3;
/// The outer part of a face (of its half width) that belongs to its edges and corners.
const BAND: f32 = 0.3;

/// Side of the square that holds the cube, in points.
pub const SIZE: f32 = 100.0;
/// Gap between the square and the right edge of the 3D view.
const MARGIN: f32 = 10.0;
/// Gap from the top of the 3D view: the board's view toolbar runs along the top, so the cube sits below it.
const TOP: f32 = 50.0;
/// Side of each of the four buttons under the cube, and the gap between them (4 * BTN + 3 * GAP = SIZE).
const BTN: f32 = 22.0;
const BTN_GAP: f32 = 4.0;
/// Points per cube unit: the cube's half edge. Its corners reach `HALF * sqrt(3)` from the centre, inside the square.
const HALF: f32 = 26.0;
/// Font size of the face names, in points (the name is about 70% of the face width at this size).
const LABEL_PT: f32 = 10.0;
/// Faces seen edge-on are too thin for their name: no name below this area (points squared).
const LABEL_MIN_AREA: f32 = 150.0;

// Semi-opaque colours are premultiplied (a const fn): the cube is painted on the canvas, not on a panel.
const FACE: Color32 = Color32::from_rgba_premultiplied(204, 204, 204, 215);
const FACE_HOVER: Color32 = Color32::from_rgba_premultiplied(0x91, 0xa6, 0xc0, 235);
const EDGE: Color32 = Color32::from_rgba_premultiplied(0x73, 0x73, 0x73, 230);
const LABEL: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
const BUTTON: Color32 = Color32::from_rgba_premultiplied(0xf2, 0xf2, 0xf2, 200);
const BUTTON_HOVER: Color32 = Color32::from_rgba_premultiplied(0xd0, 0xda, 0xe6, 235);
/// The button of the projection in use.
const BUTTON_ACTIVE: Color32 = Color32::from_rgb(0xb9, 0xd0, 0xf0);
const BUTTON_EDGE: Color32 = Color32::from_rgba_premultiplied(0x98, 0x98, 0x98, 200);

/// One face of the cube.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
}

impl Face {
    pub const ALL: [Face; 6] = [Face::Top, Face::Bottom, Face::Front, Face::Back, Face::Left, Face::Right];

    pub fn label(self) -> &'static str {
        match self {
            Face::Top => "Top",
            Face::Bottom => "Bottom",
            Face::Front => "Front",
            Face::Back => "Back",
            Face::Left => "Left",
            Face::Right => "Right",
        }
    }

    /// Parses a face name (`top`, `front`, ...), ignoring case.
    #[cfg(test)]
    pub fn from_name(s: &str) -> Option<Face> {
        Face::ALL.into_iter().find(|f| f.label().eq_ignore_ascii_case(s.trim()))
    }

    /// Outward unit normal in board coordinates (z up). Front is the side the default camera starts on
    /// (yaw 0, eye at -y); Right is +x.
    pub fn normal(self) -> V3 {
        match self {
            Face::Top => [0.0, 0.0, 1.0],
            Face::Bottom => [0.0, 0.0, -1.0],
            Face::Front => [0.0, -1.0, 0.0],
            Face::Back => [0.0, 1.0, 0.0],
            Face::Left => [-1.0, 0.0, 0.0],
            Face::Right => [1.0, 0.0, 0.0],
        }
    }

    /// The reading direction (right) and the up direction of the face's name, both in board coordinates. The
    /// name reads correctly from outside the cube: right x up = the outward normal. Side faces have up = +z;
    /// Top has up = +y and Bottom up = -y.
    pub fn label_frame(self) -> (V3, V3) {
        match self {
            Face::Top => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            Face::Bottom => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            Face::Front => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Face::Back => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Face::Right => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            Face::Left => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        }
    }

    /// Camera (yaw, pitch) in degrees that look straight at this face. Top and Bottom take yaw 0, so the board's
    /// x axis runs left to right on the screen (not turned by the yaw of the last orbit); their pitch is +90 / -90.
    pub fn angles(self) -> (f32, f32) {
        match self {
            Face::Top => (0.0, 90.0),
            Face::Bottom => (0.0, -90.0),
            Face::Front => (0.0, 0.0),
            Face::Back => (180.0, 0.0),
            Face::Right => (90.0, 0.0),
            Face::Left => (270.0, 0.0),
        }
    }

    /// The four corners of the face in cube units (-1..1), in order around the face.
    fn corners(self) -> [V3; 4] {
        let n = self.normal();
        let k = if n[0] != 0.0 {
            0
        } else if n[1] != 0.0 {
            1
        } else {
            2
        };
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let mut out = [[0.0f32; 3]; 4];
        for (q, (a, b)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
            out[q][k] = n[k];
            out[q][i] = a;
            out[q][j] = b;
        }
        out
    }
}

/// A point of a face's plane in cube units: `u` along the face's reading direction, `v` along its up direction
/// (the face centre is at `normal`, the face spans -1..1 in both).
pub fn face_point(face: Face, u: f32, v: f32) -> V3 {
    let (r, up) = face.label_frame();
    add(face.normal(), add(mul(r, u), mul(up, v)))
}

/// Screen position of a cube-unit point: its coordinates on the camera's right and up axes.
fn to_screen(axes: (V3, V3, V3), p: V3) -> [f32; 2] {
    [dot(p, axes.0), dot(p, axes.1)]
}

/// Screen outline of a face: its corners projected on the camera's right and up axes, in cube units.
fn outline(face: Face, axes: (V3, V3, V3)) -> [[f32; 2]; 4] {
    face.corners().map(|c| to_screen(axes, c))
}

/// Whether the point is inside the convex quad (any winding). A degenerate (edge-on) quad holds nothing.
fn inside_quad(q: &[[f32; 2]; 4], p: [f32; 2]) -> bool {
    let (mut pos, mut neg) = (false, false);
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let c = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        pos |= c > 0.0;
        neg |= c < 0.0;
        if pos && neg {
            return false;
        }
    }
    pos || neg
}

/// Whether a face faces the eye (its normal points at the eye).
fn facing_eye(face: Face, axes: (V3, V3, V3)) -> bool {
    dot(face.normal(), mul(axes.2, -1.0)) > 1e-6
}

/// The visible face under a point of the cube (cube units, x right, y up), if any.
pub fn pick_face(axes: (V3, V3, V3), p: [f32; 2]) -> Option<Face> {
    Face::ALL.into_iter().find(|f| facing_eye(*f, axes) && inside_quad(&outline(*f, axes), p))
}

/// A zone of the cube: the direction from its centre to a face centre (one non-zero component), an edge
/// (two) or a corner (three). Components are -1, 0 or 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Zone(pub [i8; 3]);

impl Zone {
    pub fn of_face(f: Face) -> Zone {
        Zone(f.normal().map(|v| v as i8))
    }

    /// The face when the zone is a face centre.
    pub fn face(self) -> Option<Face> {
        Face::ALL.into_iter().find(|f| Zone::of_face(*f) == self)
    }

    /// Unit direction from the cube's centre to the zone (the eye direction of the zone's view).
    pub fn dir(self) -> V3 {
        let v = self.0.map(f32::from);
        let l = dot(v, v).sqrt().max(1e-6);
        mul(v, 1.0 / l)
    }

    /// Camera (yaw, pitch) in degrees that look at the cube from this zone: the face angles for a face,
    /// else the angles of the diagonal.
    pub fn angles(self) -> (f32, f32) {
        if let Some(f) = self.face() {
            return f.angles();
        }
        view_angles(self.dir())
    }
}

/// Camera (yaw, pitch) in degrees whose eye direction is `d` (see `Camera::eye_dir`). Straight up or down
/// keeps yaw 0.
pub fn view_angles(d: V3) -> (f32, f32) {
    let l = dot(d, d).sqrt().max(1e-9);
    let pitch = (d[2] / l).clamp(-1.0, 1.0).asin().to_degrees();
    let h = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let yaw = if h < 1e-6 { 0.0 } else { d[0].atan2(-d[1]).to_degrees().rem_euclid(360.0) };
    (yaw, pitch)
}

/// (u, v) of a point of the cube's screen square on `face`'s plane, in the face's reading frame (the face
/// spans -1..1). The projection is orthographic, so the face is a parallelogram on the screen.
fn face_uv(face: Face, axes: (V3, V3, V3), p: [f32; 2]) -> Option<(f32, f32)> {
    let o = to_screen(axes, face_point(face, 0.0, 0.0));
    let r = to_screen(axes, face_point(face, 1.0, 0.0));
    let u = to_screen(axes, face_point(face, 0.0, 1.0));
    let (a, b) = ([r[0] - o[0], r[1] - o[1]], [u[0] - o[0], u[1] - o[1]]);
    let det = a[0] * b[1] - a[1] * b[0];
    if det.abs() < 1e-6 {
        return None;
    }
    let q = [p[0] - o[0], p[1] - o[1]];
    Some(((q[0] * b[1] - q[1] * b[0]) / det, (a[0] * q[1] - a[1] * q[0]) / det))
}

/// The zone under a point of the cube (cube units, x right, y up): the visible face under it, and where on
/// that face (its outer band belongs to the edge, the corners of the band to the corner).
pub fn pick_zone(axes: (V3, V3, V3), p: [f32; 2]) -> Option<Zone> {
    let face = pick_face(axes, p)?;
    let (u, v) = face_uv(face, axes, p)?;
    let (r, up) = face.label_frame();
    let side = |t: f32| {
        if t > 1.0 - BAND {
            1.0
        } else if t < -(1.0 - BAND) {
            -1.0
        } else {
            0.0
        }
    };
    let z = add(face.normal(), add(mul(r, side(u)), mul(up, side(v))));
    Some(Zone(z.map(|c| c.round() as i8)))
}

/// The screen outline (cube units) of the part of `face` that belongs to `zone`, if the zone touches the face.
fn zone_quad(face: Face, zone: Zone, axes: (V3, V3, V3)) -> Option<[[f32; 2]; 4]> {
    let zv = zone.0.map(f32::from);
    if dot(zv, face.normal()) < 0.5 {
        return None;
    }
    let (r, up) = face.label_frame();
    let range = |c: f32| {
        if c > 0.5 {
            (1.0 - BAND, 1.0)
        } else if c < -0.5 {
            (-1.0, -(1.0 - BAND))
        } else {
            (-(1.0 - BAND), 1.0 - BAND)
        }
    };
    let ((u0, u1), (v0, v1)) = (range(dot(zv, r)), range(dot(zv, up)));
    Some([(u0, v0), (u1, v0), (u1, v1), (u0, v1)].map(|(u, v)| to_screen(axes, face_point(face, u, v))))
}

/// The angles `s` (0..1) of the way from `from` to `to` (yaw, pitch in degrees), eased in and out; the yaw
/// turns the short way round.
pub fn anim_angles(from: (f32, f32), to: (f32, f32), s: f32) -> (f32, f32) {
    let s = s.clamp(0.0, 1.0);
    let e = s * s * (3.0 - 2.0 * s);
    let dy = (to.0 - from.0 + 540.0).rem_euclid(360.0) - 180.0;
    ((from.0 + dy * e).rem_euclid(360.0), from.1 + (to.1 - from.1) * e)
}

/// A turn of the camera in progress: from and to (yaw, pitch), and when it began (`InputState::time`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anim {
    from: (f32, f32),
    to: (f32, f32),
    t0: f64,
}

/// Starts the turn to `zone` (a face centre also switches to orthographic, as `look_at_face`).
fn start_anim(cam: &mut Camera, zone: Zone, now: f64) -> Anim {
    if zone.face().is_some() {
        cam.perspective = false;
    }
    Anim {
        from: (cam.yaw, cam.pitch),
        to: zone.angles(),
        t0: now,
    }
}

/// Moves the camera along `a` at time `now`; returns false when the turn is over (the camera is then at
/// the end angles exactly).
fn step_anim(cam: &mut Camera, a: &Anim, now: f64) -> bool {
    let s = ((now - a.t0) / ANIM_S) as f32;
    if s >= 1.0 {
        cam.yaw = a.to.0.rem_euclid(360.0);
        cam.pitch = a.to.1;
        return false;
    }
    (cam.yaw, cam.pitch) = anim_angles(a.from, a.to, s);
    true
}

/// Looks straight at `face`: sets yaw and pitch and switches to the orthographic projection. The target
/// and the distance are kept.
#[cfg(test)]
pub fn look_at_face(cam: &mut Camera, face: Face) {
    let (yaw, pitch) = face.angles();
    cam.yaw = yaw.rem_euclid(360.0);
    cam.pitch = pitch;
    cam.perspective = false;
}

/// The perspective iso view (the default camera's angles). The target and the distance are kept.
pub fn perspective_home(cam: &mut Camera) {
    let d = Camera::default();
    cam.yaw = d.yaw;
    cam.pitch = d.pitch;
    cam.perspective = true;
}

/// The buttons under the cube, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Perspective projection; the angles stay.
    Perspective,
    /// Orthographic projection; the angles stay.
    Orthographic,
    /// Views the board from the other side (`Camera::flip_side`, the Flip Board command, Shift+B).
    Flip,
    /// Standard iso view in perspective (`Camera::default` angles). The caller fits the view to the board.
    Home,
}

impl Command {
    pub const ALL: [Command; 4] = [Command::Perspective, Command::Orthographic, Command::Flip, Command::Home];

    fn tip(self) -> &'static str {
        match self {
            Command::Perspective => "Perspective view",
            Command::Orthographic => "Orthographic view",
            Command::Flip => "Flip board (view the other side)",
            Command::Home => "Home (iso view, fit to the board)",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Command::Perspective => Icon::ViewPerspective,
            Command::Orthographic => Icon::ViewOrthographic,
            Command::Flip => Icon::ViewFlip,
            Command::Home => Icon::ViewHome,
        }
    }

    /// Whether the button shows the state in use (only the two projections are states).
    fn active(self, cam: &Camera) -> bool {
        match self {
            Command::Perspective => cam.perspective,
            Command::Orthographic => !cam.perspective,
            Command::Flip | Command::Home => false,
        }
    }
}

/// Runs a button on the camera: the projection, the flip or the home view. The Home fit to the board is left
/// to the caller, which knows the board's bounds.
pub fn apply(cam: &mut Camera, cmd: Command) {
    match cmd {
        Command::Perspective => cam.perspective = true,
        Command::Orthographic => cam.perspective = false,
        Command::Flip => cam.flip_side(),
        Command::Home => perspective_home(cam),
    }
}

/// What the pointer does on the cube and its buttons this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    /// The pointer is on the cube or a button: the canvas must not take the pointer then.
    pub hot: bool,
    /// The visible face under the pointer.
    pub face: Option<Face>,
    /// The zone (face centre, edge or corner) under the pointer.
    pub zone: Option<Zone>,
    /// The button under the pointer.
    pub hover: Option<Command>,
    /// The button clicked this frame (already applied to the camera).
    pub clicked: Option<Command>,
}

/// The square of the cube, in the top-right corner of `area`.
pub fn cube_rect(area: Rect) -> Rect {
    Rect::from_min_size(pos2(area.max.x - MARGIN - SIZE, area.min.y + TOP), vec2(SIZE, SIZE))
}

/// The button `i` (in `Command::ALL` order), in a row under the cube.
fn button_rect(area: Rect, i: usize) -> Rect {
    let c = cube_rect(area);
    let x = c.min.x + i as f32 * (BTN + BTN_GAP);
    Rect::from_min_size(pos2(x, c.max.y + 6.0), vec2(BTN, BTN))
}

fn to_cube(centre: Pos2, p: Pos2) -> [f32; 2] {
    [(p.x - centre.x) / HALF, -(p.y - centre.y) / HALF]
}

/// Registers the cube and its buttons in `area` and handles their clicks on `cam`. Call it after the canvas
/// has allocated its response (the cube is then on top of the canvas for the pointer).
pub fn handle(ui: &Ui, area: Rect, cam: &mut Camera) -> Hit {
    let base = ui.id().with(("view_cube", area.min.x.to_bits(), area.min.y.to_bits()));
    let cube = cube_rect(area);
    let cube_resp = ui
        .interact(cube, base.with("cube"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let at = cube_resp.hover_pos().or(cube_resp.interact_pointer_pos());
    let zone = at.and_then(|p| pick_zone(cam.axes(), to_cube(cube.center(), p)));
    let face = at.and_then(|p| pick_face(cam.axes(), to_cube(cube.center(), p)));
    let mut hit = Hit {
        hot: cube_resp.hovered() || cube_resp.dragged(),
        face,
        zone,
        ..Hit::default()
    };
    let anim_id = base.with("anim");
    let now = ui.input(|i| i.time);
    let mut anim: Option<Anim> = ui.data(|d| d.get_temp(anim_id));
    if cube_resp.clicked() {
        if let Some(z) = zone {
            anim = Some(start_anim(cam, z, now));
        }
    }
    // Dragging the cube orbits the view (and ends a turn in progress).
    if cube_resp.dragged() {
        let d = cube_resp.drag_delta();
        cam.orbit(-d.x * super::ORBIT_DEG_PER_PX, d.y * super::ORBIT_DEG_PER_PX);
        anim = None;
    }
    if let Some(a) = anim {
        if step_anim(cam, &a, now) {
            ui.ctx().request_repaint();
        } else {
            anim = None;
        }
    }
    ui.data_mut(|d| match anim {
        Some(a) => d.insert_temp(anim_id, a),
        None => d.remove::<Anim>(anim_id),
    });
    for (i, cmd) in Command::ALL.into_iter().enumerate() {
        let resp = ui
            .interact(button_rect(area, i), base.with(("button", i)), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(cmd.tip());
        hit.hot |= resp.hovered();
        if resp.hovered() {
            hit.hover = Some(cmd);
        }
        if resp.clicked() {
            apply(cam, cmd);
            hit.clicked = Some(cmd);
        }
    }
    hit
}

/// Area of a convex polygon in points (shoelace formula).
fn area_of(pts: &[Pos2]) -> f32 {
    let n = pts.len();
    let s: f32 = (0..n).map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y).sum();
    (s / 2.0).abs()
}

/// The mesh of a face's name: the glyph triangles of the laid-out `galley` (`tex` is the font atlas size, to
/// normalise the texel UVs), each point placed on the face through the cube's projection. The text is centred on
/// the cube's centre `c` and so turns and skews with the face.
fn label_mesh(galley: &eframe::egui::Galley, tex: [usize; 2], face: Face, axes: (V3, V3, V3), c: Pos2) -> Mesh {
    let mut mesh = Mesh::default();
    let (w, h) = (galley.size().x, galley.size().y);
    let uv_scale = vec2(1.0 / tex[0].max(1) as f32, 1.0 / tex[1].max(1) as f32);
    for row in &galley.rows {
        let m = &row.visuals.mesh;
        if m.vertices.is_empty() {
            continue;
        }
        mesh.texture_id = m.texture_id;
        let base = mesh.vertices.len() as u32;
        mesh.indices.extend(m.indices.iter().map(|i| i + base));
        mesh.vertices.extend(m.vertices.iter().map(|v| {
            // Galley points, origin at the centre, to face units (the cube unit is HALF points).
            let (u, up) = ((v.pos.x - w / 2.0) / HALF, (h / 2.0 - v.pos.y) / HALF);
            let q = to_screen(axes, face_point(face, u, up));
            Vertex {
                pos: pos2(c.x + q[0] * HALF, c.y - q[1] * HALF),
                uv: (v.uv.to_vec2() * uv_scale).to_pos2(),
                color: v.color,
            }
        }));
    }
    mesh
}

/// Paints the cube (turned with `cam`) with the face names on the visible faces, the hovered face in blue, and
/// the four buttons under it. Nothing is painted behind the cube.
pub fn paint(p: &Painter, area: Rect, cam: &Camera, hit: Hit) {
    let cube = cube_rect(area);
    let axes = cam.axes();
    let c = cube.center();
    let to_px = |q: [f32; 2]| pos2(c.x + q[0] * HALF, c.y - q[1] * HALF);
    for face in Face::ALL.into_iter().filter(|f| facing_eye(*f, axes)) {
        let pts: Vec<Pos2> = outline(face, axes).iter().map(|q| to_px(*q)).collect();
        p.add(Shape::convex_polygon(pts.clone(), FACE, Stroke::new(1.0_f32, EDGE)));
        // The hovered zone: the face centre, or the parts of the faces along an edge or around a corner.
        if let Some(q) = hit.zone.and_then(|z| zone_quad(face, z, axes)) {
            p.add(Shape::convex_polygon(q.iter().map(|v| to_px(*v)).collect(), FACE_HOVER, Stroke::NONE));
        }
        // A face seen almost edge-on is too thin for its name.
        if area_of(&pts) >= LABEL_MIN_AREA {
            let (galley, tex) = p.ctx().fonts(|f| {
                (
                    f.layout_no_wrap(face.label().to_owned(), FontId::proportional(LABEL_PT), LABEL),
                    f.font_image_size(),
                )
            });
            p.add(Shape::mesh(label_mesh(&galley, tex, face, axes, c)));
        }
    }
    for (i, cmd) in Command::ALL.into_iter().enumerate() {
        let b = button_rect(area, i);
        let bg = if cmd.active(cam) {
            BUTTON_ACTIVE
        } else if hit.hover == Some(cmd) {
            BUTTON_HOVER
        } else {
            BUTTON
        };
        p.rect_filled(b, 4.0, bg);
        p.rect_stroke(b, 4.0, Stroke::new(1.0_f32, BUTTON_EDGE), StrokeKind::Inside);
        paint_icon(p, Rect::from_center_size(b.center(), vec2(16.0, 16.0)), cmd.icon());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::cross;

    fn cam_at(yaw: f32, pitch: f32) -> Camera {
        Camera {
            yaw,
            pitch,
            ..Camera::default()
        }
    }

    /// Centre of a face's outline on the cube, in cube units.
    fn centre_of(face: Face, axes: (V3, V3, V3)) -> [f32; 2] {
        let q = outline(face, axes);
        [q.iter().map(|v| v[0]).sum::<f32>() / 4.0, q.iter().map(|v| v[1]).sum::<f32>() / 4.0]
    }

    /// The label's reading direction and up direction, on the screen (cube units).
    fn label_axes_on_screen(face: Face, axes: (V3, V3, V3)) -> ([f32; 2], [f32; 2]) {
        let o = to_screen(axes, face_point(face, 0.0, 0.0));
        let r = to_screen(axes, face_point(face, 1.0, 0.0));
        let u = to_screen(axes, face_point(face, 0.0, 1.0));
        ([r[0] - o[0], r[1] - o[1]], [u[0] - o[0], u[1] - o[1]])
    }

    #[test]
    fn each_face_angle_looks_straight_at_its_normal() {
        for yaw in [0.0_f32, 37.0, -120.0] {
            for face in Face::ALL {
                let (y, p) = face.angles();
                let eye = cam_at(y, p).eye_dir();
                let n = face.normal();
                assert!(dot(eye, n) > 0.9999, "{face:?} at yaw {yaw}: eye {eye:?}");
            }
        }
    }

    #[test]
    fn face_angles_are_the_cardinal_yaw_and_pitch() {
        assert_eq!(Face::Front.angles(), (0.0, 0.0));
        assert_eq!(Face::Back.angles(), (180.0, 0.0));
        assert_eq!(Face::Right.angles(), (90.0, 0.0));
        assert_eq!(Face::Left.angles(), (270.0, 0.0));
        assert_eq!(Face::Top.angles(), (0.0, 90.0));
        assert_eq!(Face::Bottom.angles(), (0.0, -90.0));
    }

    #[test]
    fn label_frames_are_orthonormal_and_right_cross_up_is_the_normal() {
        for face in Face::ALL {
            let (r, u) = face.label_frame();
            let n = face.normal();
            assert!(dot(r, u).abs() < 1e-6 && dot(r, n).abs() < 1e-6 && dot(u, n).abs() < 1e-6, "{face:?}");
            // Reading right and up as seen from outside: right x up points out of the cube.
            assert_eq!(dot(cross(r, u), n), 1.0, "{face:?} is mirrored");
        }
    }

    #[test]
    fn label_up_is_the_spec_direction() {
        assert_eq!(Face::Top.label_frame().1, [0.0, 1.0, 0.0]);
        assert_eq!(Face::Bottom.label_frame().1, [0.0, -1.0, 0.0]);
        for side in [Face::Front, Face::Back, Face::Left, Face::Right] {
            assert_eq!(side.label_frame().1, [0.0, 0.0, 1.0], "{side:?}");
        }
    }

    #[test]
    fn a_label_stays_on_its_face() {
        for face in Face::ALL {
            for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (0.0, 0.0), (1.0, 1.0)] {
                let p = face_point(face, u, v);
                assert!((dot(p, face.normal()) - 1.0).abs() < 1e-6, "{face:?}");
            }
        }
    }

    #[test]
    fn a_label_reads_up_on_the_screen_when_the_face_is_looked_at_straight() {
        for face in Face::ALL {
            let mut c = Camera::default();
            look_at_face(&mut c, face);
            let (r, u) = label_axes_on_screen(face, c.axes());
            assert!(u[1] > 0.999 && u[0].abs() < 1e-4, "{face:?}: up on screen {u:?}");
            assert!(r[0] > 0.999 && r[1].abs() < 1e-4, "{face:?}: right on screen {r:?}");
        }
    }

    #[test]
    fn a_visible_label_is_never_mirrored() {
        let views = [
            (-30.0, 45.0),
            (37.0, -20.0),
            (120.0, 80.0),
            (200.0, -60.0),
            (0.0, 0.0),
            (90.0, 89.0),
            (-150.0, -85.0),
        ];
        for (yaw, pitch) in views {
            let axes = cam_at(yaw, pitch).axes();
            for face in Face::ALL.into_iter().filter(|f| facing_eye(*f, axes)) {
                let (r, u) = label_axes_on_screen(face, axes);
                let det = r[0] * u[1] - r[1] * u[0];
                assert!(det > 0.0, "{face:?} at yaw {yaw} pitch {pitch} reads mirrored (det {det})");
            }
        }
    }

    #[test]
    fn perspective_home_restores_the_iso_view_and_keeps_target_and_distance() {
        let mut c = Camera {
            target: [1.0, 2.0, 0.5],
            distance: 42.0,
            perspective: false,
            pitch: 90.0,
            ..Camera::default()
        };
        perspective_home(&mut c);
        assert!(c.perspective);
        assert_eq!(c.target, [1.0, 2.0, 0.5]);
        assert_eq!(c.distance, 42.0);
        assert_eq!((c.yaw, c.pitch), (-30.0, 45.0));
    }

    #[test]
    fn the_perspective_button_switches_projection_and_keeps_the_angles() {
        let mut c = Camera {
            yaw: 33.0,
            pitch: 20.0,
            perspective: false,
            ..Camera::default()
        };
        apply(&mut c, Command::Perspective);
        assert!(c.perspective);
        assert_eq!((c.yaw, c.pitch), (33.0, 20.0));
    }

    #[test]
    fn the_orthographic_button_switches_projection_and_keeps_the_angles() {
        let mut c = Camera {
            yaw: 33.0,
            pitch: 20.0,
            distance: 77.0,
            ..Camera::default()
        };
        apply(&mut c, Command::Orthographic);
        assert!(!c.perspective);
        assert_eq!((c.yaw, c.pitch, c.distance), (33.0, 20.0, 77.0));
    }

    #[test]
    fn the_flip_button_views_the_other_side() {
        let mut c = Camera {
            yaw: 30.0,
            pitch: 45.0,
            ..Camera::default()
        };
        let mut flipped = c.clone();
        flipped.flip_side();
        apply(&mut c, Command::Flip);
        assert_eq!(c, flipped);
        assert_eq!((c.yaw, c.pitch), (210.0, -45.0));
    }

    #[test]
    fn the_home_button_is_the_perspective_iso_view() {
        let mut c = Camera {
            target: [4.0, 0.0, -1.0],
            distance: 9.0,
            yaw: 90.0,
            pitch: 90.0,
            perspective: false,
        };
        apply(&mut c, Command::Home);
        assert!(c.perspective);
        assert_eq!((c.yaw, c.pitch), (Camera::default().yaw, Camera::default().pitch));
        assert_eq!((c.target, c.distance), ([4.0, 0.0, -1.0], 9.0));
    }

    #[test]
    fn the_projection_buttons_show_the_projection_in_use() {
        let p = Camera {
            perspective: true,
            ..Camera::default()
        };
        let o = Camera {
            perspective: false,
            ..Camera::default()
        };
        assert!(Command::Perspective.active(&p) && !Command::Orthographic.active(&p));
        assert!(Command::Orthographic.active(&o) && !Command::Perspective.active(&o));
        assert!(!Command::Flip.active(&p) && !Command::Home.active(&o));
    }

    #[test]
    fn a_user_orbit_keeps_the_projection() {
        let mut c = Camera::default();
        look_at_face(&mut c, Face::Top);
        c.orbit(10.0, 0.0);
        assert!(!c.perspective);
        assert_eq!(c.yaw, 10.0);
    }

    #[test]
    fn look_at_face_switches_to_orthographic_and_keeps_target_and_distance() {
        let mut c = Camera {
            target: [3.0, -2.0, 1.0],
            distance: 80.0,
            ..Camera::default()
        };
        look_at_face(&mut c, Face::Right);
        assert!(!c.perspective);
        assert_eq!(c.target, [3.0, -2.0, 1.0]);
        assert_eq!(c.distance, 80.0);
        assert_eq!((c.yaw, c.pitch), (90.0, 0.0));
    }

    #[test]
    fn top_and_bottom_axes_stay_orthonormal() {
        for face in [Face::Top, Face::Bottom] {
            let mut c = Camera::default();
            look_at_face(&mut c, face);
            let (r, u, f) = c.axes();
            assert!((dot(r, r) - 1.0).abs() < 1e-5 && (dot(u, u) - 1.0).abs() < 1e-5);
            assert!(dot(r, f).abs() < 1e-5 && dot(u, f).abs() < 1e-5 && dot(r, u).abs() < 1e-5);
        }
    }

    #[test]
    fn picking_the_centre_of_the_face_looked_at_gives_that_face() {
        for face in Face::ALL {
            let mut c = Camera::default();
            look_at_face(&mut c, face);
            let axes = c.axes();
            assert_eq!(pick_face(axes, centre_of(face, axes)), Some(face), "{face:?}");
        }
    }

    #[test]
    fn the_back_face_is_hidden_behind_the_front_one_in_the_front_view() {
        let mut c = Camera::default();
        look_at_face(&mut c, Face::Front);
        let axes = c.axes();
        assert_eq!(pick_face(axes, [0.0, 0.0]), Some(Face::Front));
        assert_eq!(pick_face(axes, [0.9, 0.0]), Some(Face::Front));
    }

    #[test]
    fn an_iso_view_picks_each_visible_face_and_no_hidden_one() {
        let c = cam_at(-30.0, 45.0);
        let axes = c.axes();
        for face in Face::ALL {
            let visible = facing_eye(face, axes);
            let picked = pick_face(axes, centre_of(face, axes));
            if visible {
                assert_eq!(picked, Some(face), "{face:?}");
            } else {
                assert_ne!(picked, Some(face), "{face:?} is hidden");
            }
        }
        assert_eq!(Face::ALL.into_iter().filter(|f| facing_eye(*f, axes)).count(), 3);
    }

    #[test]
    fn points_outside_the_cube_pick_nothing() {
        let mut c = Camera::default();
        look_at_face(&mut c, Face::Front);
        assert_eq!(pick_face(c.axes(), [1.5, 0.0]), None);
        assert_eq!(pick_face(c.axes(), [0.0, -1.2]), None);
    }

    /// The point of a face at (u, v) of its reading frame, in cube units on the screen.
    fn face_spot(face: Face, axes: (V3, V3, V3), u: f32, v: f32) -> [f32; 2] {
        to_screen(axes, face_point(face, u, v))
    }

    #[test]
    fn a_face_has_a_centre_four_edges_and_four_corners() {
        let mut c = Camera::default();
        look_at_face(&mut c, Face::Front);
        let axes = c.axes();
        let z = |u, v| pick_zone(axes, face_spot(Face::Front, axes, u, v));
        assert_eq!(z(0.0, 0.0), Some(Zone::of_face(Face::Front)));
        assert_eq!(z(0.5, -0.4), Some(Zone::of_face(Face::Front)), "inside the centre zone");
        // Front's reading frame: right = +x, up = +z; its normal is -y.
        assert_eq!(z(0.85, 0.0), Some(Zone([1, -1, 0])), "the front-right edge");
        assert_eq!(z(0.0, 0.85), Some(Zone([0, -1, 1])), "the front-top edge");
        assert_eq!(z(-0.85, -0.85), Some(Zone([-1, -1, -1])), "the front-left-bottom corner");
        assert_eq!(z(0.9, 0.9), Some(Zone([1, -1, 1])));
    }

    #[test]
    fn an_iso_view_shows_the_corner_towards_the_eye_in_the_middle() {
        let c = cam_at(-40.0, 38.0);
        // The eye is at -x, -y, +z, nearly on the diagonal: the front-left-top corner is in the middle.
        assert_eq!(pick_zone(c.axes(), [0.0, 0.0]), Some(Zone([-1, -1, 1])));
        // At the default iso angles (yaw -30) the middle is on the front-top edge.
        assert_eq!(pick_zone(cam_at(-30.0, 45.0).axes(), [0.0, 0.0]), Some(Zone([0, -1, 1])));
    }

    #[test]
    fn every_zone_looks_from_its_own_direction() {
        let mut n = 0;
        for x in -1..=1i8 {
            for y in -1..=1i8 {
                for z in -1..=1i8 {
                    if (x, y, z) == (0, 0, 0) {
                        continue;
                    }
                    n += 1;
                    let zone = Zone([x, y, z]);
                    let (yaw, pitch) = zone.angles();
                    let eye = Camera {
                        yaw,
                        pitch,
                        ..Camera::default()
                    }
                    .eye_dir();
                    assert!(dot(eye, zone.dir()) > 0.9999, "{zone:?}: eye {eye:?}");
                }
            }
        }
        assert_eq!(n, 26);
        // A corner view is the classic iso angle, an edge view 45 degrees.
        let (yaw, pitch) = Zone([1, -1, 1]).angles();
        assert!((yaw - 45.0).abs() < 1e-4 && (pitch - 35.264).abs() < 1e-2, "{yaw} {pitch}");
        let (y, p) = Zone([0, -1, 1]).angles();
        assert!(y.abs() < 1e-4 && (p - 45.0).abs() < 1e-4, "{y} {p}");
        assert_eq!(Zone::of_face(Face::Top).angles(), Face::Top.angles());
    }

    #[test]
    fn the_turn_eases_and_takes_the_short_way_round() {
        assert_eq!(anim_angles((350.0, 10.0), (10.0, 30.0), 0.0), (350.0, 10.0));
        assert_eq!(anim_angles((350.0, 10.0), (10.0, 30.0), 1.0), (10.0, 30.0));
        let (y, p) = anim_angles((350.0, 10.0), (10.0, 30.0), 0.5);
        assert!(y.abs() < 1e-3 || (y - 360.0).abs() < 1e-3, "through 0, not 180: {y}");
        assert!((p - 20.0).abs() < 1e-3);
        // Eased: a quarter of the time is less than a quarter of the way.
        let (_, q) = anim_angles((0.0, 0.0), (0.0, 80.0), 0.25);
        assert!(q > 0.0 && q < 20.0, "{q}");
    }

    /// Drives `handle` with egui events at the given times; returns the camera after each frame.
    fn run_cube(cam: &mut Camera, frames: &[(f64, Vec<eframe::egui::Event>)]) {
        let ctx = eframe::egui::Context::default();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        for (t, events) in frames {
            let input = eframe::egui::RawInput {
                screen_rect: Some(area),
                time: Some(*t),
                events: events.clone(),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                eframe::egui::CentralPanel::default().frame(eframe::egui::Frame::NONE).show(ctx, |ui| {
                    handle(ui, area, cam);
                });
            });
        }
    }

    fn btn(p: Pos2, down: bool) -> eframe::egui::Event {
        eframe::egui::Event::PointerButton {
            pos: p,
            button: eframe::egui::PointerButton::Primary,
            pressed: down,
            modifiers: Default::default(),
        }
    }

    #[test]
    fn a_click_on_a_corner_turns_the_camera_there_in_an_animation() {
        let mut cam = cam_at(-40.0, 38.0);
        let area = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        let mid = cube_rect(area).center();
        assert_eq!(pick_zone(cam.axes(), [0.0, 0.0]), Some(Zone([-1, -1, 1])));
        let target = Zone([-1, -1, 1]).angles();
        let mv = eframe::egui::Event::PointerMoved(mid);
        run_cube(
            &mut cam,
            &[
                (0.0, vec![mv.clone()]),
                (0.01, vec![btn(mid, true)]),
                (0.02, vec![btn(mid, false)]),
                (0.02 + ANIM_S / 2.0, vec![]),
            ],
        );
        assert!(cam.perspective, "an edge or a corner keeps the projection");
        let half = (cam.yaw, cam.pitch);
        assert!(half != (320.0, 38.0) && (half.0 - target.0).abs() > 0.5, "under way: {half:?}");
        run_cube(&mut cam, &[(5.0, vec![])]);
        let mut cam2 = cam_at(-40.0, 38.0);
        run_cube(
            &mut cam2,
            &[
                (0.0, vec![mv]),
                (0.01, vec![btn(mid, true)]),
                (0.02, vec![btn(mid, false)]),
                (0.1, vec![]),
                (1.0, vec![]),
            ],
        );
        assert!(
            (cam2.yaw - target.0).abs() < 1e-3 && (cam2.pitch - target.1).abs() < 1e-3,
            "{:?} vs {target:?}",
            (cam2.yaw, cam2.pitch)
        );
    }

    #[test]
    fn a_click_on_a_face_centre_ends_straight_on_it_in_orthographic() {
        let mut cam = Camera::default();
        look_at_face(&mut cam, Face::Front);
        cam.perspective = true;
        cam.yaw = 10.0;
        let area = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        let at = cube_rect(area).center();
        run_cube(
            &mut cam,
            &[
                (0.0, vec![eframe::egui::Event::PointerMoved(at)]),
                (0.01, vec![btn(at, true)]),
                (0.02, vec![btn(at, false)]),
                (0.2, vec![]),
                (1.0, vec![]),
            ],
        );
        assert!(!cam.perspective);
        assert_eq!((cam.yaw, cam.pitch), Face::Front.angles());
    }

    #[test]
    fn dragging_the_cube_orbits_the_view() {
        let mut cam = cam_at(20.0, 30.0);
        let area = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        let c = cube_rect(area).center();
        let mv = |p: Pos2| eframe::egui::Event::PointerMoved(p);
        let mut frames = vec![(0.0, vec![mv(c)]), (0.01, vec![btn(c, true)])];
        for k in 1..=5 {
            frames.push((0.01 + 0.01 * k as f64, vec![mv(c + vec2(-6.0 * k as f32, 0.0))]));
        }
        frames.push((0.1, vec![btn(c + vec2(-30.0, 0.0), false)]));
        run_cube(&mut cam, &frames);
        assert!(cam.yaw > 20.0 + 5.0, "dragged left turns the yaw up: {}", cam.yaw);
        assert_eq!(cam.pitch, 30.0);
    }

    #[test]
    fn face_names_parse_ignoring_case() {
        assert_eq!(Face::from_name("TOP"), Some(Face::Top));
        assert_eq!(Face::from_name(" left "), Some(Face::Left));
        assert_eq!(Face::from_name("up"), None);
    }

    #[test]
    fn the_cube_sits_in_the_top_right_corner_and_the_buttons_fit_its_width() {
        let area = Rect::from_min_size(pos2(100.0, 50.0), vec2(400.0, 300.0));
        let r = cube_rect(area);
        assert!((r.max.x - (area.max.x - MARGIN)).abs() < 1e-3);
        assert!((r.min.y - area.min.y - TOP).abs() < 1e-3);
        assert_eq!(r.size(), vec2(SIZE, SIZE));
        let last = button_rect(area, Command::ALL.len() - 1);
        assert!((last.max.x - r.max.x).abs() < 1e-3);
        assert!(button_rect(area, 0).min.y > r.max.y);
    }
}
