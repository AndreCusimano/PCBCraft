//! Board canvas info boxes at the bottom-left: cursor X / Y + grid, the view tiles (assembly, 2D, 3D)
//! and one tile per layer of the layer bar. In the 3D view only the view box is shown.

use super::view_switch::{self, BoardView};
use super::{fmt_mm, origin, PcbState};
use crate::canvas::hud::{self, frame, tile_bg, BOX_H, GAP, MARGIN, PAD, T};
use crate::model::*;
use crate::units::Nm;
use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, Sense, Ui, Vec2};

/// Grid choices in mm.
const GRIDS: [f32; 6] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.54];

/// One tile of a layer bar: the layer, whether it is shown (hidden tiles are grey) and its colour.
pub struct LayerTile {
    pub layer: Layer,
    pub shown: bool,
    pub color: Color32,
}

/// What a layer bar was used for this frame: a left click makes a layer the current one, a right click shows or
/// hides it.
#[derive(Default)]
pub struct LayerPick {
    pub clicked: Option<Layer>,
    pub toggled: Option<Layer>,
}

/// Draws the tiles of a layer bar in a framed box of `cols` tiles per row (clamped to the number of tiles), its
/// bottom-left corner at `bottom_left`. The current layer is lit.
pub fn layer_grid(ui: &mut Ui, base: Id, bottom_left: Pos2, cols: usize, tiles: &[LayerTile], current: Layer) -> LayerPick {
    let mut pick = LayerPick::default();
    if tiles.is_empty() {
        return pick;
    }
    let cols = cols.clamp(1, tiles.len());
    let size = grid_size(cols, tiles.len());
    let bx = Rect::from_min_size(pos2(bottom_left.x, bottom_left.y - size.y), size);
    frame(ui, base, bx);
    for (i, t) in tiles.iter().enumerate() {
        let (row, col) = (i / cols, i % cols);
        let r = Rect::from_min_size(bx.min + vec2(PAD + col as f32 * (T + GAP), PAD + row as f32 * (T + GAP)), vec2(T, T));
        let resp = ui.interact(r, base.with(i), Sense::click());
        // Hidden layers are drawn grey.
        let fill = if t.shown { t.color } else { Color32::from_rgb(0x50, 0x50, 0x50) };
        let fg = tile_bg(ui.painter(), r, fill, current == t.layer, true, resp.hovered());
        let p = ui.painter();
        p.text(
            r.left_top() + vec2(3.0, 1.0),
            Align2::LEFT_TOP,
            format!("{}", i + 1),
            FontId::proportional(7.0),
            fg,
        );
        p.text(
            r.center_bottom() + vec2(0.0, -3.0),
            Align2::CENTER_BOTTOM,
            short(t.layer),
            FontId::proportional(8.0),
            fg,
        );
        let tip = format!(
            "{}{}\nRight-click: {}",
            t.layer.name(),
            if t.shown { "" } else { " (hidden)" },
            if t.shown { "hide" } else { "show" }
        );
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
        if resp.clicked() {
            pick.clicked = Some(t.layer);
        }
        if resp.secondary_clicked() {
            pick.toggled = Some(t.layer);
        }
    }
    pick
}

/// Size of a layer bar box of `n` tiles, `cols` per row (`cols` already clamped to 1..=n).
fn grid_size(cols: usize, n: usize) -> Vec2 {
    let rows = n.div_ceil(cols);
    vec2(cols as f32 * (T + GAP) - GAP + 2.0 * PAD, rows as f32 * (T + GAP) - GAP + 2.0 * PAD)
}

/// Width of the view box (assembly, 2D, 3D tiles).
const VIEW_W: f32 = 3.0 * T + 2.0 * GAP + 2.0 * PAD;

/// Where the layer bar of `n` tiles goes over `canvas`: its bottom-left corner and its tiles per row. Beside the view
/// box and left of the coordinates box when four tiles fit there, else in a full-width box above them.
fn layer_place(canvas: Rect, n: usize) -> (Pos2, usize) {
    let bottom = canvas.max.y - MARGIN;
    let x = canvas.min.x + MARGIN + VIEW_W + MARGIN;
    let right_w = hud::coords_width() + MARGIN;
    let avail = (canvas.max.x - MARGIN - right_w - x).max(0.0);
    let cols = ((avail - 2.0 * PAD + GAP) / (T + GAP)).floor().max(0.0) as usize;
    if cols < n.min(4) {
        let full = (((canvas.width() - 2.0 * MARGIN) - 2.0 * PAD + GAP) / (T + GAP)).floor().max(0.0) as usize;
        return (pos2(canvas.min.x + MARGIN, bottom - BOX_H - MARGIN), full);
    }
    (pos2(x, bottom), cols)
}

/// Room the boxes of `ui` take at the bottom of `canvas` (from the canvas's bottom edge to a margin above the highest
/// box), with `n` layers in the layer bar; in 3D only the view box is shown. Fit Document keeps the board above it.
pub fn bottom_room(canvas: Rect, n: usize, in_3d: bool) -> f32 {
    if in_3d || n == 0 {
        return hud::BOTTOM_ROOM;
    }
    let (bl, cols) = layer_place(canvas, n);
    let top = bl.y - grid_size(cols.clamp(1, n), n).y;
    (canvas.max.y - top + MARGIN).max(hud::BOTTOM_ROOM)
}

/// Short tile text for a layer.
pub fn short(l: Layer) -> String {
    match l {
        Layer::Top => "Top".into(),
        Layer::Bottom => "Bot".into(),
        Layer::Mid(n) => format!("M{n}"),
        Layer::TopOverlay => "T.Ov".into(),
        Layer::BottomOverlay => "B.Ov".into(),
        Layer::TopPaste => "T.Pa".into(),
        Layer::BottomPaste => "B.Pa".into(),
        Layer::TopSolder => "T.So".into(),
        Layer::BottomSolder => "B.So".into(),
        Layer::Rooms => "Rooms".into(),
        Layer::Mechanical(1) => "Shape".into(),
        Layer::Mechanical(n) => format!("Me{n}"),
        Layer::KeepOut => "Keep".into(),
        Layer::CourtyardTop => "T.Cy".into(),
        Layer::CourtyardBottom => "B.Cy".into(),
        Layer::AssemblyTop => "T.As".into(),
        Layer::AssemblyBottom => "B.As".into(),
        Layer::RouteToolPath => "Route".into(),
        Layer::BoardCutout => "Cut".into(),
        Layer::DrillGuide => "Drl.G".into(),
        Layer::DrillDrawing => "Drl.D".into(),
        Layer::MultiLayer => "Multi".into(),
    }
}

/// Draws the boxes over `canvas`; returns true when the board changed (grid).
pub fn ui(ui: &mut Ui, canvas: Rect, pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let mut changed = false;
    let mm = st.units_mm;
    let base = ui.id().with("pcb_hud");
    let bottom = canvas.max.y - MARGIN;
    let x = canvas.min.x + MARGIN;
    let in_3d = st.view3d;

    // ---- coordinates + grid (2D only), bottom-right ----
    if !in_3d {
        let conv = |v: f32| if mm { v } else { v / 0.0254 };
        let (cx, cy) = match st.cursor {
            Some(c) => {
                let u = origin::cursor_user(pcb, c);
                (Some(conv(u.x)), Some(conv(u.y)))
            }
            None => (None, None),
        };
        let (fx, fy) = match st.cursor {
            Some(c) => {
                let u = origin::cursor_user(pcb, c);
                (fmt_mm(u.x, mm), fmt_mm(u.y, mm))
            }
            None => ("-".into(), "-".into()),
        };
        // The grid box shows the grid in use under the cursor (a grid zone's, else the global one).
        let (zone, step) = match st.cursor {
            Some(c) => super::grid_zones::in_use(pcb, c),
            None => (None, pcb.grid.mm()),
        };
        let grid_full = match zone {
            Some(name) => format!("{name}: {}", fmt_mm(step, mm)),
            None => fmt_mm(step, mm),
        };
        let g = hud::coords_box(ui, base.with("coords"), canvas, cx, cy, mm, conv(step), &fx, &fy, &grid_full, "mil");
        if g.unit {
            st.units_mm = !st.units_mm; // editor_ui hands the change back to the app
        }
        if g.grid {
            pcb.grid = Nm::from_mm_f32(hud::next_grid(&GRIDS, pcb.grid.mm()));
            changed = true;
        }
    }

    // ---- view: assembly (disabled), 2D, 3D ----
    {
        let bx = Rect::from_min_size(pos2(x, bottom - BOX_H), vec2(VIEW_W, BOX_H));
        let b = base.with("view");
        hud::frame(ui, b, bx);
        let cur = view_switch::current(st);
        for (i, v) in BoardView::ALL.into_iter().enumerate() {
            let r = Rect::from_min_size(bx.min + vec2(PAD + i as f32 * (T + GAP), PAD), vec2(T, T));
            let on = v.available(st);
            let resp = ui.interact(r, b.with(i), if on { Sense::click() } else { Sense::hover() });
            let fg = hud::tile_bg(ui.painter(), r, crate::ui_kit::pal::ACCENT, v == cur, on, resp.hovered());
            view_switch::icon(ui.painter(), r.center() + vec2(-1.0, 0.0), v, fg);
            ui.painter().text(
                r.right_bottom() + vec2(-2.0, -1.0),
                Align2::RIGHT_BOTTOM,
                v.key(),
                FontId::proportional(7.0),
                fg,
            );
            if on {
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(v.tip());
                if resp.clicked() && v != cur {
                    view_switch::select(st, v);
                    ui.ctx().request_repaint();
                }
            } else {
                resp.on_hover_text(v.tip());
            }
        }
    }
    if in_3d {
        return changed;
    }

    // ---- layers: one tile each, wrapping upward when the row is too narrow ----
    let layers = pcb.bar_layers();
    // Beside the other boxes, or in a full-width box above them when there is not enough room (`layer_place`).
    let (bottom_left, cols) = layer_place(canvas, layers.len());
    let tiles: Vec<LayerTile> = layers
        .iter()
        .map(|&l| LayerTile {
            layer: l,
            shown: st.is_visible(l),
            color: st.color(l),
        })
        .collect();
    let pick = layer_grid(ui, base.with("layers"), bottom_left, cols, &tiles, st.layer);
    if let Some(l) = pick.clicked {
        st.layer = l;
        st.visible.insert(l, true);
    }
    if let Some(l) = pick.toggled {
        st.visible.insert(l, !st.is_visible(l));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_room_is_one_box_row_on_a_wide_canvas() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 800.0));
        assert!((bottom_room(canvas, 10, false) - hud::BOTTOM_ROOM).abs() < 1e-3);
        // 3D: only the view box
        assert!((bottom_room(canvas, 10, true) - hud::BOTTOM_ROOM).abs() < 1e-3);
    }

    #[test]
    fn bottom_room_covers_the_layer_bar_when_it_wraps_above_the_other_boxes() {
        // Too narrow for four tiles beside the view and coordinates boxes: the layer bar goes above them.
        let canvas = Rect::from_min_size(pos2(50.0, 30.0), vec2(300.0, 700.0));
        let n = 10;
        let room = bottom_room(canvas, n, false);
        let (bl, cols) = layer_place(canvas, n);
        let top = bl.y - grid_size(cols.clamp(1, n), n).y;
        assert!(room > hud::BOTTOM_ROOM + BOX_H);
        assert!((canvas.max.y - room - (top - MARGIN)).abs() < 1e-3, "room {room}, layer bar top {top}");
    }

    #[test]
    fn fitted_board_is_centred_between_the_tool_bar_and_the_layer_bar() {
        let pcb = crate::model::demo_pcb();
        let canvas = Rect::from_min_size(pos2(415.0, 125.0), vec2(1100.0, 850.0));
        let bb = Rect::from_min_size(pos2(0.0, 0.0), vec2(pcb.board_w.mm(), pcb.board_h.mm()));
        let bottom = bottom_room(canvas, pcb.bar_layers().len(), false);
        let (mut off, mut z) = (Vec2::ZERO, 1.0);
        crate::sheet::fit_rect_inset(&mut off, &mut z, canvas, hud::TOP_ROOM, bottom, bb, 2.0);
        let s = Rect::from_min_max(canvas.min + off + bb.min.to_vec2() * z, canvas.min + off + bb.max.to_vec2() * z);
        let bar_bottom = canvas.min.y + MARGIN + BOX_H; // toolbar::bar_rect
        let boxes_top = canvas.max.y - MARGIN - BOX_H; // the view, layer and coordinates boxes
        assert!(s.min.y > bar_bottom && s.max.y < boxes_top, "board {s:?}");
        assert!(((s.min.y - bar_bottom) - (boxes_top - s.max.y)).abs() < 1e-3, "board {s:?}");
    }
}
