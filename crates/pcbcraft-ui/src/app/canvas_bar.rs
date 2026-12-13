//! Shared parts of the two mini canvases (Symbols and Footprints): the floating tool bar at the top centre, drawn with
//! the schematic's tiles and icons (`toolbar::tile`), the view helpers that keep the centre of the view when the canvas
//! changes size, and the fit that leaves room for the bar and the coordinates box. The coordinates box itself is
//! `hud::coords_box` / `hud::coords_box_fixed`, the same box as on the schematic and the board.

use super::draw_cmds::{self, DrawCmd};
use super::toolbar::{self, BAR_BOX_H};
use crate::canvas::hud::{self, GAP, MARGIN, PAD, T};
use crate::sheet::{ObjTool, Tool as SheetTool};
use crate::ui_kit;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Painter, Pos2, Rect, Sense, Stroke};

/// Room kept free above the content for the tool bar (the bar's margin, its height and the margin again).
pub(super) const ROOM_TOP: f32 = MARGIN + BAR_BOX_H + MARGIN;
/// Room kept free below the content for the coordinates box.
pub(super) const ROOM_BOTTOM: f32 = MARGIN + BAR_BOX_H + MARGIN;
/// Room kept free at the left and right edges.
pub(super) const ROOM_SIDE: f32 = 24.0;

/// One tile of the tool bar. `tool` None is a tile greyed out until the tool exists; `hotkey` is the key and whether
/// Shift is held.
pub(super) struct BarTool<T> {
    pub tool: Option<T>,
    pub name: &'static str,
    pub hotkey: Option<(Key, bool)>,
    pub paint: fn(&Painter, Pos2),
}

/// The shortcut text of a tool, as the tooltip and the drop-down show it ("Shift+P").
fn hotkey_text(hk: Option<(Key, bool)>) -> String {
    match hk {
        Some((k, shift)) => format!("{}{}", if shift { "Shift+" } else { "" }, k.name()),
        None => String::new(),
    }
}

/// How many tiles of `n` are drawn in a bar of width `bar_w`: all of them when they fit, else the tiles that fit
/// before the "»" tile (which takes the rest in its drop-down).
pub(super) fn tiles_shown(bar_w: f32, n: usize) -> usize {
    let step = T + GAP;
    if toolbar::content_width(n, n) <= bar_w + 0.5 {
        return n;
    }
    let k = ((bar_w - 2.0 * PAD - T) / step).floor().max(0.0) as usize;
    k.min(n.saturating_sub(1))
}

/// The drawing group of a canvas bar: one tile for every drawing command (`draw_cmds::ALL`, in its order and with its
/// icons), with the commands in its drop-down, as the schematic's groups have. The tile shows the command of the tool
/// in use, else the one used last (Line at first); a click runs it. Commands the canvas cannot draw yet are greyed.
pub(super) struct DrawGroup<T: 'static> {
    /// The tile's place among the bar's own tools: it comes before `tools[at]`.
    pub at: usize,
    /// The canvas's tool for each command (None: greyed, not built yet).
    pub tool: fn(DrawCmd) -> Option<T>,
    /// The key of each command that has one, and whether Shift is held.
    pub keys: &'static [(DrawCmd, Key, bool)],
}

impl<T: Copy + PartialEq> DrawGroup<T> {
    /// The command whose tool is `cur`, when `cur` draws.
    pub(super) fn cmd_of(&self, cur: T) -> Option<DrawCmd> {
        draw_cmds::ALL.iter().copied().find(|c| (self.tool)(*c) == Some(cur))
    }

    fn hotkey_of(&self, cmd: DrawCmd) -> Option<(Key, bool)> {
        self.keys.iter().find(|(c, ..)| *c == cmd).map(|(_, k, s)| (*k, *s))
    }
}

/// The name of the drawing group (its drop-down's name).
pub(super) const DRAW_GROUP: &str = "Drawing";

/// The UI memory key of the command a canvas's drawing tile shows when no drawing tool is in use.
fn last_draw_id(id: &str) -> egui::Id {
    egui::Id::new(("canvas_bar_draw_last", id))
}

/// The command the drawing tile of canvas `id` shows: the one of the tool in use, else the one used last, else Line.
pub(super) fn shown_draw<T: Copy + PartialEq>(ctx: &egui::Context, id: &str, group: &DrawGroup<T>, cur: T) -> DrawCmd {
    group
        .cmd_of(cur)
        .or_else(|| ctx.data(|d| d.get_temp(last_draw_id(id))))
        .unwrap_or(DrawCmd::Line)
}

/// The rows of the drawing drop-down: each command with its icon and key, greyed when the canvas cannot draw it.
/// Returns the tool picked.
fn draw_rows<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, group: &DrawGroup<T>, cur: T) -> Option<T> {
    ui.set_min_width(220.0);
    let mut picked = None;
    for cmd in draw_cmds::ALL {
        let tool = (group.tool)(cmd);
        let at = ui.next_widget_position();
        let keys = hotkey_text(group.hotkey_of(cmd));
        let clicked = ui_kit::menu_row_hint(ui, None, cmd.name(), &keys, tool.is_some(), ui_kit::NOT_BUILT);
        let slot = Rect::from_center_size(pos2(at.x + 16.0, at.y + 11.0), vec2(18.0, 18.0));
        // The selected command is marked as the menus mark a checked row: a frame round its icon.
        if tool.is_some() && tool == Some(cur) {
            ui.painter()
                .rect_stroke(slot.expand(2.0), 1.0, Stroke::new(1.0_f32, ui_kit::pal::ACCENT), egui::StrokeKind::Inside);
        }
        draw_cmds::paint(ui.painter(), slot.center(), cmd);
        if tool.is_none() {
            ui.painter().rect_filled(slot.expand(1.0), 0.0, ui.visuals().window_fill.gamma_multiply(0.65));
        }
        if clicked {
            picked = tool;
            ui.ctx().data_mut(|d| d.insert_temp(last_draw_id(id), cmd));
        }
    }
    picked
}

/// The drawing tile at `r` of canvas `id`: its shown command (run on click) and the drop-down of every command (the
/// marker, or a right click on the tile). Returns the tool picked.
fn draw_tile<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, r: Rect, bar_bottom: f32, group: &DrawGroup<T>, cur: T) -> Option<T> {
    let shown = shown_draw(ui.ctx(), id, group, cur);
    let tool = (group.tool)(shown);
    let mut picked = None;
    let mut body = |ui: &mut egui::Ui| {
        if let Some(t) = draw_rows(ui, id, group, cur) {
            picked = Some(t);
        }
    };
    let toolbar::TileMenu { resp, clicked, open } = toolbar::tile_menu(ui, r, bar_bottom, egui::Id::new(("canvas_bar_draw", id)), false, &mut body);
    let active = group.cmd_of(cur).is_some();
    toolbar::tile(ui, r, active, tool.is_some(), resp.hovered() || open, true, |p, c| {
        draw_cmds::paint(p, c, shown)
    });
    let hk = hotkey_text(group.hotkey_of(shown));
    let tip = match (tool.is_some(), hk.is_empty()) {
        (false, _) => format!("{} - {}", shown.name(), ui_kit::NOT_BUILT),
        (true, true) => shown.name().to_string(),
        (true, false) => format!("{}  ({hk})", shown.name()),
    };
    resp.on_hover_text(tip);
    if clicked && tool.is_some() {
        picked = tool;
    }
    picked
}

/// One tile of the bar: a tool of the canvas, or the drawing group.
enum Tile<'a, T> {
    Tool(&'a BarTool<T>),
    Draw,
}

/// The tiles of the bar in order: the tools, with the drawing group at its place.
fn bar_tiles<'a, T>(tools: &'a [BarTool<T>], group: &DrawGroup<T>) -> Vec<Tile<'a, T>> {
    let mut v: Vec<Tile<T>> = tools.iter().map(Tile::Tool).collect();
    v.insert(group.at.min(tools.len()), Tile::Draw);
    v
}

/// Draws the tool bar at the top centre of `canvas` and returns the tool clicked this frame.
pub(super) fn tool_bar<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, canvas: Rect, tools: &[BarTool<T>], group: &DrawGroup<T>, cur: T) -> Option<T> {
    let tiles = bar_tiles(tools, group);
    let n = tiles.len();
    let bar = toolbar::bar_rect(canvas, toolbar::content_width(n, n));
    let shown = tiles_shown(bar.width(), n);
    let step = T + GAP;
    hud::frame(ui, egui::Id::new(("canvas_bar", id)), bar);
    let mut clicked = None;
    for (k, tile) in tiles.iter().enumerate().take(shown) {
        let r = Rect::from_min_size(pos2(bar.min.x + PAD + k as f32 * step, bar.min.y + PAD), vec2(T, T));
        let t = match tile {
            Tile::Draw => {
                if let Some(t) = draw_tile(ui, id, r, bar.max.y, group, cur) {
                    clicked = Some(t);
                }
                continue;
            }
            Tile::Tool(t) => t,
        };
        let resp = ui.interact(r, egui::Id::new(("canvas_bar_tile", id, k)), Sense::click());
        let enabled = t.tool.is_some();
        let hovered = resp.hovered();
        let pressed = resp.clicked();
        toolbar::tile(ui, r, t.tool == Some(cur), enabled, hovered, false, |p, c| (t.paint)(p, c));
        let hk = hotkey_text(t.hotkey);
        let tip = match (enabled, hk.is_empty()) {
            (false, _) => format!("{} - {}", t.name, ui_kit::NOT_BUILT),
            (true, true) => t.name.to_string(),
            (true, false) => format!("{}  ({hk})", t.name),
        };
        resp.on_hover_text(tip);
        if enabled && pressed {
            clicked = t.tool;
        }
    }
    if shown < n {
        // the tools that don't fit: a drop-down from the "»" tile
        let r = Rect::from_min_size(pos2(bar.min.x + PAD + shown as f32 * step, bar.min.y + PAD), vec2(T, T));
        let mut picked = None;
        let toolbar::TileMenu { resp: mresp, open, .. } = toolbar::tile_menu(ui, r, bar.max.y, egui::Id::new(("canvas_bar_more", id)), true, &mut |ui| {
            for tile in &tiles[shown..] {
                match tile {
                    Tile::Tool(t) => {
                        let hk = hotkey_text(t.hotkey);
                        if ui_kit::menu_row(ui, None, t.tool.map(|x| x == cur), t.name, &hk, t.tool.is_some()) {
                            picked = t.tool;
                        }
                    }
                    Tile::Draw => {
                        if let Some(t) = draw_rows(ui, id, group, cur) {
                            picked = Some(t);
                        }
                    }
                }
            }
        });
        toolbar::tile(ui, r, open, true, mresp.hovered(), false, |p, c| {
            p.text(
                c + vec2(0.0, -1.0),
                Align2::CENTER_CENTER,
                "»",
                FontId::proportional(20.0),
                Color32::from_rgb(0xd8, 0xd8, 0xd8),
            );
        });
        let names: Vec<&str> = tiles[shown..]
            .iter()
            .map(|t| match t {
                Tile::Tool(t) => t.name,
                Tile::Draw => DRAW_GROUP,
            })
            .collect();
        mresp.on_hover_text(names.join(", "));
        clicked = picked.or(clicked);
    }
    clicked
}

/// The tool whose hotkey was pressed this frame (the caller only asks while the pointer is over its canvas): a tool
/// of the bar, or a drawing command the canvas draws (which the drawing tile then shows).
pub(super) fn hotkey<T: Copy + PartialEq>(ui: &egui::Ui, id: &str, tools: &[BarTool<T>], group: &DrawGroup<T>) -> Option<T> {
    let pressed = |i: &egui::InputState, k: Key, shift: bool| i.key_pressed(k) && i.modifiers.shift == shift && !i.modifiers.command && !i.modifiers.alt;
    let own = ui.input(|i| {
        tools.iter().find_map(|t| {
            let (k, shift) = t.hotkey?;
            let tool = t.tool?;
            pressed(i, k, shift).then_some(tool)
        })
    });
    if own.is_some() {
        return own;
    }
    let cmd = ui.input(|i| {
        group
            .keys
            .iter()
            .find(|(c, k, shift)| (group.tool)(*c).is_some() && pressed(i, *k, *shift))
            .map(|(c, ..)| *c)
    })?;
    ui.ctx().data_mut(|d| d.insert_temp(last_draw_id(id), cmd));
    (group.tool)(cmd)
}

/// Where the origin of a view goes when its canvas changes from `old` to `new` (the panel beside it opens or closes,
/// its column is resized, the window is resized): the world point at the centre stays at the centre. `origin` is in
/// screen points, like the view's origin.
pub(super) fn recentre_origin(origin: Pos2, old: Rect, new: Rect) -> Pos2 {
    let mut off = origin - old.min;
    hud::recentre(&mut off, old, new);
    new.min + off
}

/// The part of `canvas` that content may use: inside the room kept for the bars and the side margins.
pub(super) fn room_rect(canvas: Rect) -> Rect {
    Rect::from_min_max(canvas.min + vec2(ROOM_SIDE, ROOM_TOP), canvas.max - vec2(ROOM_SIDE, ROOM_BOTTOM))
}

/// Zoom (points per world unit) and origin (the screen point of world (0, 0)) that frame the world box `mn..mx` in the
/// room of `canvas`, centred. `min_span` is the smallest width or height of the box in world units, and `zoom` the
/// limits of the zoom.
pub(super) fn fit_view(canvas: Rect, mn: [f32; 2], mx: [f32; 2], min_span: f32, zoom: (f32, f32)) -> (f32, Pos2) {
    let inner = room_rect(canvas);
    let w = (mx[0] - mn[0]).max(min_span);
    let h = (mx[1] - mn[1]).max(min_span);
    let z = (inner.width() / w).min(inner.height() / h).clamp(zoom.0, zoom.1);
    let cx = (mn[0] + mx[0]) / 2.0;
    let cy = (mn[1] + mx[1]) / 2.0;
    (z, inner.center() - vec2(cx * z, cy * z))
}

// ---------------------------------------------------------------- icons (nominal size 18 x 18, centred)

const BLUE: Color32 = Color32::from_rgb(0x6a, 0x9c, 0xf0);
const FG: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
const COPPER: Color32 = Color32::from_rgb(0xc8, 0xa0, 0x40);
const DRILL: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);

fn icon_rect(c: Pos2) -> Rect {
    Rect::from_center_size(c, vec2(18.0, 18.0))
}

/// Select: the selection funnel of the schematic's Select tool.
pub(super) fn icon_select(p: &Painter, c: Pos2) {
    crate::sheet::paint_tool_icon(p, icon_rect(c), SheetTool::Select);
}

/// Pin: a pin line with its end mark.
pub(super) fn icon_pin(p: &Painter, c: Pos2) {
    p.line_segment([c + vec2(-9.0, 0.0), c + vec2(6.0, 0.0)], Stroke::new(2.0_f32, BLUE));
    p.circle_filled(c + vec2(-9.0, 0.0), 2.5, FG);
}

/// The schematic's icon of its Text tool.
pub(super) fn icon_text(p: &Painter, c: Pos2) {
    super::toolbar::obj_icon(p, icon_rect(c), ObjTool::Text);
}

/// SMD pad: a copper rectangle.
pub(super) fn icon_smd(p: &Painter, c: Pos2) {
    p.rect_filled(Rect::from_center_size(c, vec2(12.0, 8.0)), 1.0, COPPER);
}

/// Through-hole pad: a copper ring with its drill.
pub(super) fn icon_tht(p: &Painter, c: Pos2) {
    p.circle_filled(c, 6.5, COPPER);
    p.circle_filled(c, 2.8, DRILL);
}

/// Hole: a drill, a dark centre in a light ring.
pub(super) fn icon_hole(p: &Painter, c: Pos2) {
    p.circle_filled(c, 5.5, DRILL);
    p.circle_stroke(c, 5.5, Stroke::new(1.5_f32, FG));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recentre_keeps_the_centre_point() {
        // A view with its world centre in the middle of an 800 x 600 canvas; the canvas then loses 300 points on the left
        // (a panel opened to the left) and its origin moves with it.
        let old = Rect::from_min_size(pos2(0.0, 40.0), vec2(800.0, 600.0));
        let new = Rect::from_min_size(pos2(300.0, 40.0), vec2(500.0, 600.0));
        let origin = pos2(120.0, 90.0);
        let zoom = 2.0;
        let world_c = (old.center() - origin) / zoom; // world point at the centre, in world units
        let o2 = recentre_origin(origin, old, new);
        let c2 = o2 + world_c * zoom;
        assert!((c2 - new.center()).length() < 1e-3, "centre moved: {c2:?} vs {:?}", new.center());
    }

    #[test]
    fn recentre_without_size_change_only_follows_the_canvas() {
        let old = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let new = Rect::from_min_size(pos2(50.0, 10.0), vec2(400.0, 300.0));
        let o2 = recentre_origin(pos2(100.0, 100.0), old, new);
        assert!((o2 - pos2(150.0, 110.0)).length() < 1e-4);
    }

    #[test]
    fn fit_keeps_the_box_out_of_the_bars() {
        let canvas = Rect::from_min_size(pos2(10.0, 20.0), vec2(500.0, 400.0));
        let (mn, mx) = ([-5.0_f32, -5.0], [5.0_f32, 5.0]);
        let (z, o) = fit_view(canvas, mn, mx, 2.0, (6.0, 2000.0));
        let a = o + vec2(mn[0] * z, mn[1] * z);
        let b = o + vec2(mx[0] * z, mx[1] * z);
        let shape = Rect::from_two_pos(a, b);
        let room = room_rect(canvas);
        assert!(
            shape.min.y >= room.min.y - 1e-3 && shape.max.y <= room.max.y + 1e-3,
            "box {shape:?} outside room {room:?}"
        );
        assert!(shape.min.x >= room.min.x - 1e-3 && shape.max.x <= room.max.x + 1e-3);
        // the box is centred in the room
        assert!((shape.center() - room.center()).length() < 1e-3);
        // the top of the room is below the bar and the bottom above the coordinates box
        assert!(room.min.y >= canvas.min.y + MARGIN + BAR_BOX_H);
        assert!(room.max.y <= canvas.max.y - MARGIN - (T + 2.0 * PAD));
    }

    #[test]
    fn fit_clamps_zoom_on_tiny_canvas() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(40.0, 40.0));
        let (z, _) = fit_view(canvas, [0.0, 0.0], [100.0, 100.0], 1.0, (4.0, 4000.0));
        assert!((z - 4.0).abs() < 1e-6);
    }

    #[test]
    fn overflow_keeps_the_more_tile_inside() {
        // all nine tiles fit in a wide bar
        assert_eq!(tiles_shown(600.0, 9), 9);
        // a narrow bar: the shown tiles and the "»" tile fit
        let w = 150.0;
        let k = tiles_shown(w, 9);
        assert!((1..9).contains(&k));
        let step = T + GAP;
        assert!(PAD + k as f32 * step + T <= w - PAD + 1e-3);
    }
}
