//! Canvas and tool bar of the sheet template editor (`view_template`). The block is drawn over a grid, in
//! the sheet's corner where it sits, inside the sheet's frame. Geometry is kept in template coordinates (from
//! the block's origin corner, sheet units, positive into the block); `page_of` / `tpl_of` map them to the screen. Hit tests and dragging work
//! in template coordinates too (the mapping is a reflection, so distances are the same).

use super::multi;
use super::{TplView, DESK, INK, PAPER, SELECT};
use crate::app::toolbar::{
    self,
    cmd_icons::{self, CI},
};
use crate::canvas::hud;
use crate::model::{SheetTemplate, TbAlign, TbArc, TbCircle, TbCurve, TbImage, TbLine, TbRect, TbText, TbVAlign, IMAGE_WARN_BYTES, TPL_SUB_MM};
use crate::sheet::title_block::{self as tb, Inner, TbSource};
use crate::sheet::View;
use crate::ui_kit::Icon;
use eframe::egui::{self, pos2, vec2, Color32, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind};

/// The drawing tools, as the tool bar lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Tool {
    #[default]
    Select,
    Line,
    Arc,
    Circle,
    Curve,
    Rect,
    Text,
    Param,
    Image,
}

/// The element selected in the canvas: its kind and index in the template's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sel {
    Line(usize),
    Arc(usize),
    Curve(usize),
    Rect(usize),
    Circle(usize),
    Text(usize),
    Image(usize),
}

/// The tool bar's tiles in order: the tool, its label and the letter that selects it (Select also takes Esc).
const TOOLS: [(Tool, &str, char); 9] = [
    (Tool::Select, "Select", 's'),
    (Tool::Line, "Line", 'l'),
    (Tool::Arc, "Arc", 'a'),
    (Tool::Circle, "Circle", 'c'),
    (Tool::Curve, "Curve (Bezier)", 'b'),
    (Tool::Rect, "Rectangle", 'r'),
    (Tool::Text, "Text", 't'),
    (Tool::Param, "Parameter", 'p'),
    (Tool::Image, "Image", 'i'),
];
/// Extra space after the drawing tools (the group of Undo, Redo and Fit starts there).
const SEP: f32 = 6.0;
const GRID_LINE: Color32 = Color32::from_rgb(0xdc, 0xd6, 0xc4);
/// The grid origin of the sheet (its marker).
const GRID_ORIGIN: Color32 = Color32::from_rgb(0x2a, 0x7a, 0xc8);
const BLOCK_EDGE: Color32 = Color32::from_rgb(0x90, 0x90, 0x90);

/// A geometry in template coordinates: a polyline (closed or not), a circle (ring or disc), or a box.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Geo {
    Pts(Vec<[f32; 2]>, bool),
    Ring([f32; 2], f32, bool),
    Boxed([f32; 2], [f32; 2]),
}

/// The tile that is lit for `tool` (the tool in use): its index in `TOOLS`.
pub(super) fn lit_tile(tool: Tool) -> Option<usize> {
    TOOLS.iter().position(|t| t.0 == tool)
}

/// The tool a letter key selects (case does not matter); the key handling reads `TOOLS` directly.
#[cfg(test)]
pub(super) fn tool_of_key(c: char) -> Option<Tool> {
    TOOLS.iter().find(|t| t.2 == c.to_ascii_lowercase()).map(|t| t.0)
}

/// The egui key of a tile's letter.
fn key_of(c: char) -> Option<Key> {
    Some(match c {
        's' => Key::S,
        'l' => Key::L,
        'a' => Key::A,
        'c' => Key::C,
        'b' => Key::B,
        'r' => Key::R,
        't' => Key::T,
        'p' => Key::P,
        'i' => Key::I,
        _ => return None,
    })
}

/// The tooltip of a tile: name and key.
fn tip_of(label: &str, c: char) -> String {
    if c == 's' {
        format!("{label}  (S or Esc)")
    } else {
        format!("{label}  ({})", c.to_ascii_uppercase())
    }
}

/// The icon of a tool's tile (existing icons where they fit, the new ones of `cmd_icons`).
fn tile_icon(t: Tool) -> CI {
    use crate::sheet::{ObjTool, Tool as SheetTool};
    match t {
        Tool::Select => CI::Tool(SheetTool::Select),
        Tool::Line => CI::Obj(ObjTool::Line),
        Tool::Arc => CI::Obj(ObjTool::Arc),
        Tool::Circle => CI::Circle,
        Tool::Curve => CI::Bezier,
        Tool::Rect => CI::Rectangle,
        Tool::Text => CI::Obj(ObjTool::Text),
        Tool::Param => CI::ParamText,
        Tool::Image => CI::Picture,
    }
}

/// Makes `t` the tool in use: the drawing in progress is dropped, and a picture waits only for the Image tool.
pub(super) fn set_tool(view: &mut TplView, t: Tool) {
    view.tool = t;
    view.drawing.clear();
    if t != Tool::Image {
        view.pending_image = None;
    }
}

/// Selects a tool from the bar or a key. The Image tool asks for the file first.
pub(super) fn choose(view: &mut TplView, t: Tool) {
    if t != Tool::Image {
        return set_tool(view, t);
    }
    match pick_image() {
        Ok(im) => {
            set_tool(view, t);
            view.pending_image = Some(im);
        }
        Err(e) => view.msg = Some(e),
    }
}

/// Esc: with a tool in use it goes back to Select, dropping the drawing in progress (an arc or curve half
/// placed too); in Select it clears the selection.
pub(super) fn escape(view: &mut TplView) {
    if view.tool == Tool::Select {
        view.sels.clear();
    } else {
        view.tool = Tool::Select;
    }
    view.drawing.clear();
    view.drag = None;
    view.handle = None;
    view.band = None;
    view.pending_image = None;
}

/// Outcome of the tool bar: Undo and Redo are carried out by the view (its history).
#[derive(Default)]
pub(super) struct BarOut {
    pub undo: bool,
    pub redo: bool,
}

/// The tool bar: square tiles like the document toolbar of the schematic. The drawing tools (the lit tile is
/// the tool in use), then Undo, Redo and Fit; the grid step sits at the right. It is centred over the canvas.
pub(super) fn toolbar(ui: &mut egui::Ui, view: &mut TplView, can_undo: bool, can_redo: bool, canvas_w: f32) -> BarOut {
    let mut out = BarOut::default();
    let (t_size, gap, pad) = (hud::T, hud::GAP, hud::PAD);
    let n = TOOLS.len() + 3;
    let width = 2.0 * pad + n as f32 * t_size + (n as f32 - 1.0) * gap + SEP;
    // Centred over the canvas (`canvas_w` wide, the room left of the Properties panel); a bar wider than that stays at the left edge, where the row is not cut.
    let lead = if canvas_w > width { (canvas_w - width) / 2.0 } else { 0.0 };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(lead);
        let (bar, _) = ui.allocate_exact_size(vec2(width, t_size + 2.0 * pad), Sense::hover());
        hud::frame(ui, egui::Id::new("tpl_toolbar_frame"), bar);
        let mut x = bar.min.x + pad;
        let mut next = |extra: f32| {
            let r = Rect::from_min_size(pos2(x, bar.min.y + pad), vec2(t_size, t_size));
            x += t_size + gap + extra;
            r
        };
        let lit = lit_tile(view.tool);
        for (k, (t, label, c)) in TOOLS.iter().enumerate() {
            let extra = if k + 1 == TOOLS.len() { SEP } else { 0.0 };
            let r = next(extra);
            let resp = ui.interact(r, ui.id().with(("tpl_tool", k)), Sense::click());
            toolbar::tile(ui, r, lit == Some(k), true, resp.hovered(), false, |p, ctr| {
                cmd_icons::paint(p, ctr, tile_icon(*t))
            });
            if resp.clone().on_hover_text(tip_of(label, *c)).clicked() {
                choose(view, *t);
            }
        }
        // Undo, Redo, Fit: tiles of their own; Undo and Redo are greyed when there is nothing to take back.
        let cmds: [(&str, CI, bool); 3] = [
            ("Undo", CI::Ui(Icon::Undo), can_undo),
            ("Redo", CI::Ui(Icon::Redo), can_redo),
            ("Fit", CI::FitView, true),
        ];
        for (k, (label, icon, enabled)) in cmds.into_iter().enumerate() {
            let r = next(0.0);
            let resp = ui.interact(r, ui.id().with(("tpl_cmd", k)), Sense::click());
            toolbar::tile(ui, r, false, enabled, resp.hovered(), false, |p, ctr| cmd_icons::paint(p, ctr, icon));
            if resp.clone().on_hover_text(label).clicked() && enabled {
                match k {
                    0 => out.undo = true,
                    1 => out.redo = true,
                    _ => {
                        view.zoom = 0.0;
                        view.pan = [0.0, 0.0];
                    }
                }
            }
        }
        ui.add_space(4.0);
        ui.add(egui::DragValue::new(&mut view.grid).range(0.5..=50.0).speed(0.1).prefix("grid "));
    });
    out
}

/// A file dialog for a PNG or JPEG picture, read into a block picture (the bytes kept in the template).
/// The error text is the message to show. Use `too_big` to warn about a large file.
pub(super) fn pick_image() -> Result<TbImage, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Choose a picture")
        .add_filter("Pictures", &["png", "jpg", "jpeg"])
        .pick_file()
    else {
        return Err("No picture chosen".into());
    };
    load_image(&path)
}

/// The picture in file `path` as a block picture (see `pick_image`).
pub(super) fn load_image(path: &std::path::Path) -> Result<TbImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let px = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .ok_or_else(|| "The file is not a PNG or JPEG picture".to_string())?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let w = 60.0;
    let h = if px.0 > 0 { w * px.1 as f32 / px.0 as f32 } else { w };
    Ok(TbImage {
        x: 0.0,
        y: 0.0,
        w,
        h,
        keep_aspect: true,
        px: [px.0, px.1],
        name,
        data: crate::model::base64_encode(&bytes),
    })
}

/// True when a picture's data is larger than the warning size (base64 is a third larger than the file).
pub(super) fn too_big(im: &TbImage) -> bool {
    im.data.len() * 3 / 4 > IMAGE_WARN_BYTES
}

/// Rounds a template point to the grid of `g` sheet units.
pub(super) fn snap(p: [f32; 2], g: f32) -> [f32; 2] {
    [(p[0] / g).round() * g, (p[1] / g).round() * g]
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Angle of the vector from `c` to `p`, in degrees, counter-clockwise (the convention of `TbArc`).
fn ang(c: [f32; 2], p: [f32; 2]) -> f32 {
    (p[1] - c[1]).atan2(p[0] - c[0]).to_degrees()
}

fn seg_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    dist(p, [a[0] + dx * t, a[1] + dy * t])
}

/// The geometry of element `sel` of the template, in template coordinates.
pub(super) fn geo_of(src: &TbSource, inner: Inner, sel: Sel) -> Option<Geo> {
    let t = &src.tpl;
    Some(match sel {
        Sel::Line(i) => {
            let l = t.lines.get(i)?;
            Geo::Pts(vec![l.a, l.b], false)
        }
        Sel::Arc(i) => Geo::Pts(t.arcs.get(i)?.points(), false),
        Sel::Curve(i) => Geo::Pts(t.curves.get(i)?.points(), false),
        Sel::Rect(i) => Geo::Pts(t.rects.get(i)?.points(), true),
        Sel::Circle(i) => {
            let c = t.circles.get(i)?;
            Geo::Ring(c.center, c.r, c.filled)
        }
        Sel::Text(i) => {
            // The text's box, mapped back from the page (a mirror keeps the sizes).
            let b = tb::text_box(src, inner, i)?;
            let block = tb::block_rect(src, inner);
            let (p, q) = (tb::tpl_of(t.origin(), block, [b[0], b[1]]), tb::tpl_of(t.origin(), block, [b[2], b[3]]));
            Geo::Boxed([p[0].min(q[0]), p[1].min(q[1])], [p[0].max(q[0]), p[1].max(q[1])])
        }
        Sel::Image(i) => {
            let im = t.images.get(i)?;
            Geo::Boxed([im.x, im.y], [im.x + im.w, im.y + im.h])
        }
    })
}

/// The element under template point `p` (within `tol`), the topmost first: texts, pictures, circles, rectangles,
/// curves, arcs, lines.
pub(super) fn hit(src: &TbSource, inner: Inner, p: [f32; 2], tol: f32) -> Option<Sel> {
    let t = &src.tpl;
    let mut cands: Vec<Sel> = Vec::new();
    cands.extend((0..t.texts.len()).rev().map(Sel::Text));
    cands.extend((0..t.images.len()).rev().map(Sel::Image));
    cands.extend((0..t.circles.len()).rev().map(Sel::Circle));
    cands.extend((0..t.rects.len()).rev().map(Sel::Rect));
    cands.extend((0..t.curves.len()).rev().map(Sel::Curve));
    cands.extend((0..t.arcs.len()).rev().map(Sel::Arc));
    cands.extend((0..t.lines.len()).rev().map(Sel::Line));
    cands.into_iter().find(|s| match geo_of(src, inner, *s) {
        Some(Geo::Pts(pts, closed)) => {
            let n = pts.len();
            let segs = if closed { n } else { n.saturating_sub(1) };
            (0..segs).any(|k| seg_dist(p, pts[k], pts[(k + 1) % n]) <= tol + stroke_of(t, *s) / 2.0)
        }
        Some(Geo::Ring(c, r, filled)) => {
            let d = dist(p, c);
            (d - r).abs() <= tol || (filled && d <= r)
        }
        Some(Geo::Boxed(a, b)) => p[0] >= a[0] - tol && p[0] <= b[0] + tol && p[1] >= a[1] - tol && p[1] <= b[1] + tol,
        None => false,
    })
}

/// Stroke width (sheet units) of an element, for its hit area.
fn stroke_of(t: &SheetTemplate, s: Sel) -> f32 {
    match s {
        Sel::Line(i) => t.lines.get(i).map_or(0.0, |l| l.width),
        Sel::Arc(i) => t.arcs.get(i).map_or(0.0, |l| l.width),
        Sel::Curve(i) => t.curves.get(i).map_or(0.0, |l| l.width),
        Sel::Rect(i) => t.rects.get(i).map_or(0.0, |l| l.width),
        Sel::Circle(i) => t.circles.get(i).map_or(0.0, |l| l.width),
        _ => 0.0,
    }
}

/// A point at distance `r` from `c`, at `deg` degrees (counter-clockwise, as `TbArc`).
fn pt_at(c: [f32; 2], r: f32, deg: f32) -> [f32; 2] {
    let a = deg.to_radians();
    [c[0] + r * a.cos(), c[1] + r * a.sin()]
}

/// The handles of the selected element, in template coordinates. The index is what `move_handle` takes:
/// line ends; rectangle corners; circle centre and radius point; arc centre, start point, end point; the four
/// curve points; picture top-left and bottom-right corners; the text origin.
pub(super) fn handles(t: &SheetTemplate, sel: Sel) -> Vec<[f32; 2]> {
    match sel {
        Sel::Line(i) => t.lines.get(i).map(|l| vec![l.a, l.b]).unwrap_or_default(),
        Sel::Rect(i) => t.rects.get(i).map(|r| vec![r.a, r.b]).unwrap_or_default(),
        Sel::Circle(i) => t.circles.get(i).map(|c| vec![c.center, pt_at(c.center, c.r, 0.0)]).unwrap_or_default(),
        Sel::Arc(i) => t
            .arcs
            .get(i)
            .map(|a| vec![a.center, pt_at(a.center, a.r, a.start), pt_at(a.center, a.r, a.end)])
            .unwrap_or_default(),
        Sel::Curve(i) => t.curves.get(i).map(|c| c.pts.to_vec()).unwrap_or_default(),
        Sel::Image(i) => t.images.get(i).map(|im| vec![[im.x, im.y], [im.x + im.w, im.y + im.h]]).unwrap_or_default(),
        Sel::Text(i) => t.texts.get(i).map(|x| vec![[x.x, x.y]]).unwrap_or_default(),
    }
}

/// The handle of the selected element within `tol` of template point `p`, if any.
pub(super) fn handle_at(t: &SheetTemplate, sel: Sel, p: [f32; 2], tol: f32) -> Option<usize> {
    handles(t, sel).iter().position(|h| dist(*h, p) <= tol)
}

/// Moves handle `k` of the selected element to template point `p`: a line's end or a rectangle's corner moves
/// there; a circle's radius and an arc's radius and angles follow the point from the centre; a curve's control
/// point moves; a picture's corner moves and the other corner stays (the aspect is kept when it is on); a
/// text's origin moves.
pub(super) fn move_handle(t: &mut SheetTemplate, sel: Sel, k: usize, p: [f32; 2]) {
    match sel {
        Sel::Line(i) => {
            if let Some(l) = t.lines.get_mut(i) {
                if k == 0 {
                    l.a = p
                } else {
                    l.b = p
                }
            }
        }
        Sel::Rect(i) => {
            if let Some(r) = t.rects.get_mut(i) {
                if k == 0 {
                    r.a = p
                } else {
                    r.b = p
                }
            }
        }
        Sel::Circle(i) => {
            if let Some(c) = t.circles.get_mut(i) {
                if k == 0 {
                    c.center = p
                } else {
                    c.r = dist(c.center, p).max(0.1)
                }
            }
        }
        Sel::Arc(i) => {
            if let Some(a) = t.arcs.get_mut(i) {
                match k {
                    0 => a.center = p,
                    1 => {
                        a.r = dist(a.center, p).max(0.1);
                        a.start = ang(a.center, p);
                    }
                    _ => a.end = ang(a.center, p),
                }
            }
        }
        Sel::Curve(i) => {
            if let Some(c) = t.curves.get_mut(i) {
                if k < 4 {
                    c.pts[k] = p;
                }
            }
        }
        Sel::Image(i) => {
            if let Some(im) = t.images.get_mut(i) {
                let ratio = if im.w > 0.0 { im.h / im.w } else { 1.0 };
                if k == 0 {
                    // The top-left corner: the bottom-right one stays where it is.
                    let (x1, y1) = (im.x + im.w, im.y + im.h);
                    im.x = p[0].min(x1 - 1.0);
                    im.w = x1 - im.x;
                    if im.keep_aspect {
                        im.h = im.w * ratio;
                        im.y = y1 - im.h;
                    } else {
                        im.y = p[1].min(y1 - 1.0);
                        im.h = y1 - im.y;
                    }
                } else {
                    im.w = (p[0] - im.x).max(1.0);
                    im.h = if im.keep_aspect { im.w * ratio } else { (p[1] - im.y).max(1.0) };
                }
            }
        }
        Sel::Text(i) => {
            if let (0, Some(x)) = (k, t.texts.get_mut(i)) {
                x.x = p[0];
                x.y = p[1];
            }
        }
    }
}

/// Moves element `sel` by `d` template units.
pub(super) fn translate(t: &mut SheetTemplate, sel: Sel, d: [f32; 2]) {
    let mv = |p: &mut [f32; 2]| {
        p[0] += d[0];
        p[1] += d[1];
    };
    match sel {
        Sel::Line(i) => {
            if let Some(l) = t.lines.get_mut(i) {
                mv(&mut l.a);
                mv(&mut l.b);
            }
        }
        Sel::Arc(i) => {
            if let Some(a) = t.arcs.get_mut(i) {
                mv(&mut a.center);
            }
        }
        Sel::Curve(i) => {
            if let Some(c) = t.curves.get_mut(i) {
                c.pts.iter_mut().for_each(mv);
            }
        }
        Sel::Rect(i) => {
            if let Some(r) = t.rects.get_mut(i) {
                mv(&mut r.a);
                mv(&mut r.b);
            }
        }
        Sel::Circle(i) => {
            if let Some(c) = t.circles.get_mut(i) {
                mv(&mut c.center);
            }
        }
        Sel::Text(i) => {
            if let Some(x) = t.texts.get_mut(i) {
                x.x += d[0];
                x.y += d[1];
            }
        }
        Sel::Image(i) => {
            if let Some(im) = t.images.get_mut(i) {
                im.x += d[0];
                im.y += d[1];
            }
        }
    }
}

/// Removes element `sel` from the template.
pub(super) fn remove(t: &mut SheetTemplate, sel: Sel) {
    match sel {
        Sel::Line(i) if i < t.lines.len() => {
            t.lines.remove(i);
        }
        Sel::Arc(i) if i < t.arcs.len() => {
            t.arcs.remove(i);
        }
        Sel::Curve(i) if i < t.curves.len() => {
            t.curves.remove(i);
        }
        Sel::Rect(i) if i < t.rects.len() => {
            t.rects.remove(i);
        }
        Sel::Circle(i) if i < t.circles.len() => {
            t.circles.remove(i);
        }
        Sel::Text(i) if i < t.texts.len() => {
            t.texts.remove(i);
        }
        Sel::Image(i) if i < t.images.len() => {
            t.images.remove(i);
        }
        _ => {}
    }
}

/// The element a click on the canvas adds for the tool in progress, once its points are placed. `pts` are the
/// points placed so far (template coordinates), `p` the new one. Returns true when the element is complete.
fn place(t: &mut SheetTemplate, view: &mut TplView, p: [f32; 2]) -> bool {
    let tool = view.tool;
    view.drawing.push(p);
    let d = view.drawing.clone();
    let done = match tool {
        Tool::Line if d.len() == 2 => {
            t.lines.push(TbLine { a: d[0], b: d[1], width: 0.0 });
            view.sels = vec![Sel::Line(t.lines.len() - 1)];
            true
        }
        Tool::Rect if d.len() == 2 => {
            t.rects.push(TbRect { a: d[0], b: d[1], width: 0.0 });
            view.sels = vec![Sel::Rect(t.rects.len() - 1)];
            true
        }
        Tool::Circle if d.len() == 2 => {
            let r = dist(d[0], d[1]);
            if r > 0.0 {
                t.circles.push(TbCircle {
                    center: d[0],
                    r,
                    filled: false,
                    width: 0.0,
                });
                view.sels = vec![Sel::Circle(t.circles.len() - 1)];
            }
            true
        }
        // Centre, start point, end direction.
        Tool::Arc if d.len() == 3 => {
            t.arcs.push(TbArc {
                center: d[0],
                r: dist(d[0], d[1]),
                start: ang(d[0], d[1]),
                end: ang(d[0], d[2]),
                width: 0.0,
            });
            view.sels = vec![Sel::Arc(t.arcs.len() - 1)];
            true
        }
        Tool::Curve if d.len() == 4 => {
            t.curves.push(TbCurve {
                pts: [d[0], d[1], d[2], d[3]],
                width: 0.0,
            });
            view.sels = vec![Sel::Curve(t.curves.len() - 1)];
            true
        }
        Tool::Text | Tool::Param => {
            let text = if tool == Tool::Param {
                format!("={}", view.pick_param)
            } else {
                "Text".to_string()
            };
            let size = if tool == Tool::Param { 9.0 } else { 6.0 };
            t.texts.push(TbText {
                x: p[0],
                y: p[1],
                text,
                size,
                bold: false,
                align: TbAlign::Left,
                valign: TbVAlign::Top,
            });
            view.sels = vec![Sel::Text(t.texts.len() - 1)];
            true
        }
        Tool::Image => {
            if let Some(mut im) = view.pending_image.take() {
                im.x = p[0];
                im.y = p[1];
                t.images.push(im);
                view.sels = vec![Sel::Image(t.images.len() - 1)];
                // One picture per choice: the bar goes back to Select after it.
                view.tool = Tool::Select;
            }
            true
        }
        _ => false,
    };
    if done {
        view.drawing.clear();
    }
    done
}

/// The canvas: the paper corner with the block, the grid, selection and the tools. Edits go to `tpl`; the
/// caller records them as one undo step when the pointer is up.
pub(super) fn canvas(ui: &mut egui::Ui, src: &TbSource, tpl: &mut SheetTemplate, view: &mut TplView) {
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = resp.rect;
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, DESK);
    let paper = tb::paper_units(&tpl.paper);
    let border = tpl.border();
    let inner = tb::inner_rect(paper, &border);
    let (bmin, bmax) = tb::block_rect(src, inner);
    let block = (bmin, bmax);
    let origin = tpl.origin();
    // The view centres on the block with a margin of 40 units; zoom 0 = fit the block.
    let focus = [(bmin[0] + bmax[0]) / 2.0, (bmin[1] + bmax[1]) / 2.0];
    let ext = [bmax[0] - bmin[0] + 80.0, bmax[1] - bmin[1] + 80.0];
    let fit = ((rect.width() - 24.0) / ext[0]).min((rect.height() - 24.0) / ext[1]).max(0.01);
    if view.zoom <= 0.0 {
        view.zoom = fit;
    }
    let z = view.zoom;
    let c = [focus[0] + view.pan[0], focus[1] + view.pan[1]];
    let centre = rect.center();
    let to_s = |p: [f32; 2]| pos2(centre.x + (p[0] - c[0]) * z, centre.y + (p[1] - c[1]) * z);
    let to_p = |s: Pos2| [c[0] + (s.x - centre.x) / z, c[1] + (s.y - centre.y) / z];
    let v = View {
        origin: centre - vec2(c[0] * z, c[1] * z),
        zoom: z,
    };
    let g = view.grid().max(0.01);
    let tpl_at = |s: Pos2| snap(tb::tpl_of(origin, block, to_p(s)), g);
    // Where the pointer is, for a paste (None while it is off the canvas).
    view.hover = resp.hover_pos().map(|s| tb::tpl_of(origin, block, to_p(s)));
    let sc = |t: [f32; 2]| to_s(tb::page_of(origin, block, t));

    // The paper, its border lines, and the grid in template coordinates.
    let page_rect = |a: [f32; 2], b: [f32; 2]| Rect::from_two_pos(to_s(a), to_s(b));
    painter.rect_filled(page_rect([0.0, 0.0], paper), 0.0, PAPER);
    // The frame and zone marks take the border colour of the template (black when it has none).
    let [br, bg, bb] = tpl.border_color.unwrap_or([0, 0, 0]);
    let edge = Stroke::new(1.0_f32, Color32::from_rgb(br, bg, bb));
    if border.draw_outer {
        painter.rect_stroke(
            page_rect([border.outer; 2], [paper[0] - border.outer, paper[1] - border.outer]),
            0.0,
            edge,
            StrokeKind::Middle,
        );
    }
    if border.draw_inner {
        painter.rect_stroke(
            page_rect([border.inner; 2], [paper[0] - border.inner, paper[1] - border.inner]),
            0.0,
            edge,
            StrokeKind::Middle,
        );
    }
    // The zones of the frame: dividing lines on the border and the numbers and letters of each zone.
    if let Some(zm) = tb::zone_marks(&border, paper) {
        for (a, b) in zm.lines {
            painter.line_segment([to_s(a), to_s(b)], edge);
        }
        for (at, text) in zm.labels {
            painter.text(to_s(at), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(11.0), edge.color);
        }
    }
    // The schematic's grid as the sheets draw it: one U (`unit_mm`) per step, through the grid origin, and only
    // inside the frame (as on the sheet). Template units are 10 mil (`TPL_SUB_MM`), so one U is `unit_mm / TPL_SUB_MM` of them. The
    // step doubles while its lines would be less than 6 px apart on screen.
    let go = tpl.grid_origin.point(paper);
    let paper_r = Rect::from_min_size(pos2(0.0, 0.0), vec2(paper[0], paper[1]));
    let mut step = (tpl.unit_mm / TPL_SUB_MM).max(1e-3);
    for _ in 0..40 {
        if step * z >= 6.0 {
            break;
        }
        step *= 2.0;
    }
    // The same area as the sheet's grid: inside the frame's inner line, or the paper without one.
    let area = if border.draw_inner {
        Rect::from_min_max(pos2(inner.0[0], inner.0[1]), pos2(inner.1[0], inner.1[1]))
    } else {
        paper_r
    };
    let (xs, ys) = tb::grid_lines(paper_r, pos2(go[0], go[1]), step, area);
    let grid_stroke = Stroke::new(1.0_f32, GRID_LINE);
    for x in xs {
        painter.line_segment([to_s([x, 0.0]), to_s([x, paper[1]])], grid_stroke);
    }
    for y in ys {
        painter.line_segment([to_s([0.0, y]), to_s([paper[0], y])], grid_stroke);
    }
    tb::draw(&painter, &v, src, inner, PAPER, INK, Color32::BLACK);
    painter.rect_stroke(page_rect(bmin, bmax), 0.0, Stroke::new(1.0_f32, BLOCK_EDGE), StrokeKind::Inside);
    // The grid origin on the sheet: a ring with a cross.
    let go_s = to_s(go);
    painter.circle_stroke(go_s, 4.0, Stroke::new(1.0_f32, GRID_ORIGIN));
    painter.line_segment([go_s - vec2(7.0, 0.0), go_s + vec2(7.0, 0.0)], Stroke::new(1.0_f32, GRID_ORIGIN));
    painter.line_segment([go_s - vec2(0.0, 7.0), go_s + vec2(0.0, 7.0)], Stroke::new(1.0_f32, GRID_ORIGIN));
    // The coordinate origin of the block: a small pair of axes from its corner, into the block.
    let (ox, oy) = (if origin.left() { 1.0 } else { -1.0 }, if origin.top() { 1.0 } else { -1.0 });
    let o = to_s(tb::page_of(origin, block, [0.0, 0.0]));
    let axis = Stroke::new(1.5_f32, ORIGIN);
    painter.line_segment([o, o + vec2(ox * 26.0, 0.0)], axis);
    painter.line_segment([o, o + vec2(0.0, oy * 26.0)], axis);
    painter.circle_filled(o, 2.5, ORIGIN);
    painter.text(
        o + vec2(ox * 30.0, 0.0),
        egui::Align2::CENTER_CENTER,
        "x",
        egui::FontId::proportional(11.0),
        ORIGIN,
    );
    painter.text(
        o + vec2(0.0, oy * 30.0),
        egui::Align2::CENTER_CENTER,
        "y",
        egui::FontId::proportional(11.0),
        ORIGIN,
    );

    // Keys, when no text field has focus: Esc goes back to Select (a second Esc clears the selection); a letter
    // selects its tool while the canvas has the focus (the last press was in it).
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    if ui.input(|i| i.pointer.any_pressed()) {
        view.keys = resp.hovered();
    }
    let pointer = ui.input(|i| i.pointer.press_origin());
    if !typing {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            escape(view);
        } else if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) && view.tool == Tool::Select {
            view.sels = multi::all_sels(tpl);
        } else if view.keys {
            let pressed = ui.input(|i| {
                if i.modifiers.command || i.modifiers.alt {
                    return None;
                }
                TOOLS.iter().find(|t| key_of(t.2).is_some_and(|k| i.key_pressed(k))).map(|t| t.0)
            });
            if let Some(t) = pressed {
                choose(view, t);
            }
        }
    }

    // Zoom with the wheel, around the pointer; pan with the right button.
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            if let Some(ptr) = resp.hover_pos() {
                let p0 = to_p(ptr);
                let nz = (z * (scroll * 0.002).exp()).clamp(0.05, 200.0);
                let nc = [p0[0] - (ptr.x - centre.x) / nz, p0[1] - (ptr.y - centre.y) / nz];
                view.zoom = nz;
                view.pan = [nc[0] - focus[0], nc[1] - focus[1]];
            }
        }
    }
    if resp.dragged_by(PointerButton::Secondary) {
        let d = resp.drag_delta();
        view.pan[0] -= d.x / z;
        view.pan[1] -= d.y / z;
    }

    // Selection and dragging (Select tool). A press on a selected element drags the whole selection; a handle
    // of the only selected element reshapes it; a press on empty space starts a rubber band. Shift adds to or
    // takes from the selection (a click), or adds the band's elements.
    if view.tool == Tool::Select {
        let shift = ui.input(|i| i.modifiers.shift);
        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(p) = pointer {
                let tp = tb::tpl_of(origin, block, to_p(p));
                view.handle = match view.sels.as_slice() {
                    [s] => handle_at(tpl, *s, tp, HANDLE_TOL / z),
                    _ => None,
                };
                if view.handle.is_none() {
                    match hit(src, inner, tp, 4.0 / z) {
                        Some(s) => {
                            if !view.sels.contains(&s) {
                                if shift {
                                    view.sels.push(s);
                                } else {
                                    view.sels = vec![s];
                                }
                            }
                            view.drag = Some(snap(tp, g));
                        }
                        None => {
                            if !shift {
                                view.sels.clear();
                            }
                            view.band = Some((tp, tp));
                        }
                    }
                }
            }
        } else if resp.clicked_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                match (hit(src, inner, tb::tpl_of(origin, block, to_p(p)), 4.0 / z), shift) {
                    (Some(s), true) => multi::toggle(&mut view.sels, s),
                    (Some(s), false) => view.sels = vec![s],
                    (None, false) => view.sels.clear(),
                    (None, true) => {}
                }
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                if let (Some(k), [s]) = (view.handle, view.sels.as_slice()) {
                    // A handle goes to the grid point under the pointer (absolute, so no drift).
                    move_handle(tpl, *s, k, tpl_at(p));
                } else if let Some(last) = view.drag {
                    let t = tpl_at(p);
                    let d = [t[0] - last[0], t[1] - last[1]];
                    if d != [0.0, 0.0] {
                        multi::translate_all(tpl, &view.sels, d);
                        view.drag = Some(t);
                    }
                } else if let Some((a, _)) = view.band {
                    view.band = Some((a, tb::tpl_of(origin, block, to_p(p))));
                }
            }
        }
        if resp.drag_stopped() {
            if let Some((a, b)) = view.band.take() {
                let inside = multi::rubber_select(src, inner, a, b);
                if shift {
                    multi::add_all(&mut view.sels, &inside);
                } else {
                    view.sels = inside;
                }
            }
            view.drag = None;
            view.handle = None;
        }
    } else if resp.clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            place(tpl, view, tpl_at(p));
        }
    }

    // The element in progress, following the pointer.
    if let (Some(hp), false) = (resp.hover_pos(), view.drawing.is_empty()) {
        let t = tpl_at(hp);
        let d = &view.drawing;
        let geo = match (view.tool, d.len()) {
            (Tool::Line, 1) => Some(Geo::Pts(vec![d[0], t], false)),
            (Tool::Rect, 1) => Some(Geo::Boxed(d[0], t)),
            (Tool::Circle, 1) => Some(Geo::Ring(d[0], dist(d[0], t), false)),
            (Tool::Arc, 1) => Some(Geo::Pts(vec![d[0], t], false)),
            (Tool::Arc, 2) => Some(Geo::Pts(
                TbArc {
                    center: d[0],
                    r: dist(d[0], d[1]),
                    start: ang(d[0], d[1]),
                    end: ang(d[0], t),
                    width: 0.0,
                }
                .points(),
                false,
            )),
            (Tool::Curve, _) => {
                let mut pts = d.clone();
                pts.push(t);
                Some(Geo::Pts(pts, false))
            }
            _ => None,
        };
        if let Some(geo) = geo {
            draw_geo(&painter, &geo, &sc, z, Stroke::new(1.0_f32, SELECT));
        }
    }

    // The outline of every selected element; the rubber band while it is dragged.
    for s in &view.sels {
        if let Some(geo) = geo_of(src, inner, *s) {
            draw_geo(&painter, &geo, &sc, z, Stroke::new(2.0_f32, SELECT));
        }
    }
    if let Some((a, b)) = view.band {
        let r = Rect::from_two_pos(sc(a), sc(b));
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0x00, 0xa0, 0x40, 28));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0_f32, SELECT), StrokeKind::Inside);
    }
    // Every text shows its origin (the grid point it sits on); the only selected element shows its handles.
    for t in &tpl.texts {
        origin_mark(&painter, sc([t.x, t.y]));
    }
    let single = match view.sels.as_slice() {
        [s] => Some(*s),
        _ => None,
    };
    if let Some(s) = single.filter(|_| view.tool == Tool::Select) {
        if let Sel::Curve(i) = s {
            if let Some(c) = tpl.curves.get(i) {
                let ctl = Stroke::new(1.0_f32, SELECT);
                painter.line_segment([sc(c.pts[0]), sc(c.pts[1])], ctl);
                painter.line_segment([sc(c.pts[2]), sc(c.pts[3])], ctl);
            }
        }
        for h in handles(tpl, s) {
            handle_mark(&painter, sc(h));
        }
    }
    if view.tool == Tool::Image && view.pending_image.is_some() {
        painter.text(
            rect.left_top() + vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            "Click the sheet to place the picture",
            egui::FontId::proportional(13.0),
            Color32::WHITE,
        );
    }
}

/// Colour of the text origins and handles.
const ORIGIN: Color32 = Color32::from_rgb(0x3c, 0x78, 0xd8);
/// Grab distance of a handle, screen pixels.
const HANDLE_TOL: f32 = 6.0;

/// The origin of a text: a small cross in a ring.
fn origin_mark(p: &egui::Painter, at: Pos2) {
    let s = Stroke::new(1.0_f32, ORIGIN);
    p.line_segment([at - vec2(4.0, 0.0), at + vec2(4.0, 0.0)], s);
    p.line_segment([at - vec2(0.0, 4.0), at + vec2(0.0, 4.0)], s);
    p.circle_stroke(at, 1.5, s);
}

/// A handle: a small square with a green edge.
fn handle_mark(p: &egui::Painter, at: Pos2) {
    p.rect_filled(Rect::from_center_size(at, vec2(6.0, 6.0)), 0.0, Color32::WHITE);
    p.rect_stroke(
        Rect::from_center_size(at, vec2(6.0, 6.0)),
        0.0,
        Stroke::new(1.2_f32, SELECT),
        StrokeKind::Inside,
    );
}

/// Draws a geometry: `sc` maps template points to the screen, `z` is the zoom (radii are in sheet units).
fn draw_geo(p: &egui::Painter, geo: &Geo, sc: &dyn Fn([f32; 2]) -> Pos2, z: f32, stroke: Stroke) {
    match geo {
        Geo::Pts(pts, closed) => {
            let mut s: Vec<Pos2> = pts.iter().map(|q| sc(*q)).collect();
            if *closed {
                if let Some(f) = s.first().copied() {
                    s.push(f);
                }
            }
            if s.len() >= 2 {
                p.line(s, stroke);
            }
        }
        Geo::Ring(c, r, filled) => {
            if *filled {
                p.circle_filled(sc(*c), r * z, stroke.color);
            } else {
                p.circle_stroke(sc(*c), r * z, stroke);
            }
        }
        Geo::Boxed(a, b) => {
            let r = Rect::from_two_pos(sc(*a), sc(*b));
            p.rect_stroke(r, 0.0, stroke, StrokeKind::Outside);
        }
    }
}

/// Keys of the editor, read where the canvas is (not while a text field has focus): Delete removes the
/// selected element. Returns true when the template changed.
pub(super) fn delete_key(ui: &egui::Ui, tpl: &mut SheetTemplate, view: &mut TplView) -> bool {
    if !ui.ctx().wants_keyboard_input() && ui.input(crate::keys::delete_pressed) && !view.sels.is_empty() {
        multi::remove_all(tpl, &view.sels);
        view.sels.clear();
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{TbAnchor, TbLine};
    use crate::sheet::title_block::TbValues;
    use eframe::egui::Align2;
    use std::collections::BTreeMap;

    fn src(t: SheetTemplate) -> TbSource {
        TbSource::new(t, BTreeMap::new(), TbValues::default())
    }

    fn inner() -> Inner {
        ([16.0, 16.0], [1000.0, 800.0])
    }

    #[test]
    fn a_line_is_hit_on_its_length_and_not_away_from_it() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.lines.push(TbLine {
            a: [0.0, 0.0],
            b: [40.0, 0.0],
            width: 0.0,
        });
        let s = src(t);
        assert_eq!(hit(&s, inner(), [20.0, 1.0], 2.0), Some(Sel::Line(0)));
        assert_eq!(hit(&s, inner(), [20.0, 10.0], 2.0), None);
        assert_eq!(hit(&s, inner(), [50.0, 0.0], 2.0), None, "past the end");
    }

    #[test]
    fn a_text_is_hit_inside_its_box() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.texts.push(TbText {
            x: 10.0,
            y: 10.0,
            text: "Hello".into(),
            size: 10.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        });
        let s = src(t);
        // A block in the top-left corner with its origin there: the text sits 10 units in, extends to the right.
        let mut s2 = s.clone();
        s2.tpl.sheet_corner = TbAnchor::TopLeft;
        s2.tpl.origin = Some(TbAnchor::TopLeft);
        let block = tb::block_rect(&s2, inner());
        let p = tb::page_of(TbAnchor::TopLeft, block, [12.0, 12.0]);
        assert_eq!(hit(&s2, inner(), tb::tpl_of(TbAnchor::TopLeft, block, p), 1.0), Some(Sel::Text(0)));
    }

    #[test]
    fn a_drag_moves_the_element_by_the_snapped_step() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.circles.push(TbCircle {
            center: [10.0, 10.0],
            r: 4.0,
            filled: false,
            width: 0.0,
        });
        translate(&mut t, Sel::Circle(0), [5.0, -5.0]);
        assert_eq!(t.circles[0].center, [15.0, 5.0]);
        assert_eq!(snap([7.4, 12.6], 5.0), [5.0, 15.0]);
        remove(&mut t, Sel::Circle(0));
        assert!(t.circles.is_empty());
    }

    #[test]
    fn the_tools_place_their_elements_after_the_last_click() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        let mut view = TplView {
            tool: Tool::Arc,
            ..TplView::default()
        };
        assert!(!place(&mut t, &mut view, [0.0, 0.0]));
        assert!(!place(&mut t, &mut view, [10.0, 0.0]));
        assert!(place(&mut t, &mut view, [0.0, 10.0]));
        let a = &t.arcs[0];
        assert_eq!((a.r, a.start, a.end), (10.0, 0.0, 90.0), "centre, start point, end direction");
        view.tool = Tool::Param;
        view.pick_param = "Title".into();
        place(&mut t, &mut view, [5.0, 5.0]);
        assert_eq!(t.texts[0].text, "=Title", "a parameter tool places =Name");
        assert_eq!(view.sels, vec![Sel::Text(0)]);
    }

    #[test]
    fn esc_goes_back_to_select_and_drops_the_drawing_then_clears_the_selection() {
        let mut view = TplView {
            tool: Tool::Arc,
            drawing: vec![[0.0, 0.0], [10.0, 0.0]],
            sels: vec![Sel::Line(0)],
            ..TplView::default()
        };
        escape(&mut view);
        assert_eq!(view.tool, Tool::Select);
        assert!(view.drawing.is_empty(), "the half-placed arc is dropped");
        assert_eq!(view.sels, vec![Sel::Line(0)], "the first Esc keeps the selection");
        escape(&mut view);
        assert!(view.sels.is_empty(), "a second Esc in Select clears it");
    }

    #[test]
    fn a_tool_change_drops_the_drawing_and_a_picture_only_waits_for_the_image_tool() {
        let mut view = TplView {
            tool: Tool::Curve,
            drawing: vec![[1.0, 1.0]],
            ..TplView::default()
        };
        set_tool(&mut view, Tool::Line);
        assert!(view.drawing.is_empty());
        view.pending_image = Some(TbImage {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
            keep_aspect: true,
            px: [1, 1],
            name: String::new(),
            data: String::new(),
        });
        set_tool(&mut view, Tool::Text);
        assert!(view.pending_image.is_none());
    }

    #[test]
    fn every_tool_has_one_lit_tile_and_one_letter() {
        for t in [
            Tool::Select,
            Tool::Line,
            Tool::Arc,
            Tool::Circle,
            Tool::Curve,
            Tool::Rect,
            Tool::Text,
            Tool::Param,
            Tool::Image,
        ] {
            let k = lit_tile(t).expect("a tile for the tool");
            assert_eq!(TOOLS[k].0, t, "the lit tile is the tool in use");
            assert_eq!(TOOLS.iter().filter(|x| x.0 == t).count(), 1);
        }
        assert_eq!(tool_of_key('L'), Some(Tool::Line));
        assert_eq!(tool_of_key('x'), None);
        let letters: std::collections::HashSet<char> = TOOLS.iter().map(|t| t.2).collect();
        assert_eq!(letters.len(), TOOLS.len(), "no two tools share a letter");
        assert!(TOOLS.iter().all(|t| key_of(t.2).is_some()), "every letter has a key");
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_handle_drag_reshapes_each_kind_of_element() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.lines.push(TbLine {
            a: [0.0, 0.0],
            b: [40.0, 0.0],
            width: 0.0,
        });
        t.rects.push(TbRect {
            a: [0.0, 0.0],
            b: [10.0, 10.0],
            width: 0.0,
        });
        t.circles.push(TbCircle {
            center: [10.0, 10.0],
            r: 4.0,
            filled: false,
            width: 0.0,
        });
        t.arcs.push(TbArc {
            center: [0.0, 0.0],
            r: 10.0,
            start: 0.0,
            end: 90.0,
            width: 0.0,
        });
        t.curves.push(TbCurve {
            pts: [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [3.0, 3.0]],
            width: 0.0,
        });
        t.images.push(TbImage {
            x: 0.0,
            y: 0.0,
            w: 40.0,
            h: 20.0,
            keep_aspect: false,
            px: [4, 2],
            name: String::new(),
            data: String::new(),
        });
        t.texts.push(TbText {
            x: 5.0,
            y: 5.0,
            text: "a".into(),
            size: 6.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        });
        move_handle(&mut t, Sel::Line(0), 1, [30.0, 5.0]);
        assert_eq!(t.lines[0].b, [30.0, 5.0], "line end");
        move_handle(&mut t, Sel::Rect(0), 1, [20.0, 15.0]);
        assert_eq!(t.rects[0].b, [20.0, 15.0], "rectangle corner");
        move_handle(&mut t, Sel::Circle(0), 0, [12.0, 12.0]);
        assert_eq!(t.circles[0].center, [12.0, 12.0], "circle centre");
        assert!(close(t.circles[0].r, 4.0), "the centre keeps the radius");
        move_handle(&mut t, Sel::Circle(0), 1, [12.0, 15.0]);
        assert!(close(t.circles[0].r, 3.0), "radius handle: distance from the centre");
        move_handle(&mut t, Sel::Arc(0), 1, [0.0, -10.0]);
        assert!(close(t.arcs[0].start, -90.0) && close(t.arcs[0].r, 10.0), "start handle sets the start angle");
        move_handle(&mut t, Sel::Arc(0), 2, [-10.0, 0.0]);
        assert!(close(t.arcs[0].end, 180.0), "end handle sets the end angle");
        move_handle(&mut t, Sel::Curve(0), 2, [9.0, 9.0]);
        assert_eq!(t.curves[0].pts[2], [9.0, 9.0], "control point");
        assert_eq!(t.curves[0].pts[0], [0.0, 0.0], "the other points stay");
        move_handle(&mut t, Sel::Image(0), 1, [60.0, 30.0]);
        assert_eq!((t.images[0].w, t.images[0].h), (60.0, 30.0), "bottom-right corner, no aspect");
        move_handle(&mut t, Sel::Image(0), 0, [10.0, 0.0]);
        assert_eq!((t.images[0].x, t.images[0].w), (10.0, 50.0), "top-left corner; bottom-right stays at 60");
        t.images[0].keep_aspect = true;
        move_handle(&mut t, Sel::Image(0), 1, [60.0, 0.0]);
        assert!(close(t.images[0].w, 50.0) && close(t.images[0].h, 30.0), "aspect kept: height from width");
        move_handle(&mut t, Sel::Text(0), 0, [25.0, 30.0]);
        assert_eq!((t.texts[0].x, t.texts[0].y), (25.0, 30.0), "text origin");
    }

    #[test]
    fn the_handle_under_the_pointer_is_found_within_its_tolerance() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.lines.push(TbLine {
            a: [0.0, 0.0],
            b: [40.0, 0.0],
            width: 0.0,
        });
        assert_eq!(handle_at(&t, Sel::Line(0), [40.5, 0.5], 2.0), Some(1));
        assert_eq!(handle_at(&t, Sel::Line(0), [20.0, 0.0], 2.0), None, "the middle of a line has no handle");
        assert_eq!(handles(&t, Sel::Line(0)).len(), 2);
    }

    #[test]
    fn a_text_box_hangs_from_its_origin_for_each_of_the_nine_anchors() {
        let (x, y, w, h) = (100.0_f32, 50.0_f32, 20.0_f32, 10.0_f32);
        let want = [
            (TbVAlign::Top, TbAlign::Left, Align2::LEFT_TOP, 100.0, 50.0),
            (TbVAlign::Top, TbAlign::Center, Align2::CENTER_TOP, 90.0, 50.0),
            (TbVAlign::Top, TbAlign::Right, Align2::RIGHT_TOP, 80.0, 50.0),
            (TbVAlign::Middle, TbAlign::Left, Align2::LEFT_CENTER, 100.0, 45.0),
            (TbVAlign::Middle, TbAlign::Center, Align2::CENTER_CENTER, 90.0, 45.0),
            (TbVAlign::Middle, TbAlign::Right, Align2::RIGHT_CENTER, 80.0, 45.0),
            (TbVAlign::Bottom, TbAlign::Left, Align2::LEFT_BOTTOM, 100.0, 40.0),
            (TbVAlign::Bottom, TbAlign::Center, Align2::CENTER_BOTTOM, 90.0, 40.0),
            (TbVAlign::Bottom, TbAlign::Right, Align2::RIGHT_BOTTOM, 80.0, 40.0),
        ];
        for (v, a, align2, x0, y0) in want {
            assert_eq!(tb::text_align2(a, v), align2, "{a:?} {v:?}");
            assert!(close(tb::text_x0(a, x, w), x0), "left edge {a:?}");
            assert!(close(tb::text_y0(v, y, h), y0), "top edge {v:?}");
        }
    }

    #[test]
    fn a_text_saved_before_the_vertical_anchor_reads_as_top() {
        let t: TbText = serde_json::from_str(r#"{"x":1.0,"y":2.0,"text":"a","size":3.0,"bold":false,"align":"Center"}"#).unwrap();
        assert_eq!((t.align, t.valign), (TbAlign::Center, TbVAlign::Top), "old texts keep their place");
    }
}
