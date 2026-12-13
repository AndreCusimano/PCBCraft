//! Icon rails along the window edges: a menu button, then one icon per panel from the top (in
//! that order the open panels are stacked in the dock), drag and drop of icons within a rail and
//! between rails.

use super::*;

pub(super) const RAIL_W: f32 = 36.0;
const ITEM: f32 = 36.0;
const HAMB: f32 = 34.0;
const TOP_START: f32 = 4.0 + HAMB + 8.0;

/// Where the rail's icons were drawn last (used for drop targets across both rails).
#[derive(Clone)]
struct RailInfo {
    rect: Rect,
    items: Vec<(Pane, Rect)>,
}

/// Drop target found while dragging an icon: frame number, side, index in the rail.
type DropTarget = (u64, Side, usize);

fn rail_layout(rect: Rect, panes: &[Pane]) -> Vec<(Pane, Rect)> {
    panes
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                *p,
                Rect::from_min_size(pos2(rect.left(), rect.top() + TOP_START + i as f32 * ITEM), vec2(RAIL_W, ITEM)),
            )
        })
        .collect()
}

fn stroke(c: Color32) -> Stroke {
    Stroke::new(1.4_f32, c)
}

/// A simple vector icon for each panel, drawn about 20 px wide.
fn paint_pane_icon(p: &egui::Painter, center: egui::Pos2, pane: Pane, c: Color32) {
    let pt = |x: f32, y: f32| center + vec2(x, y);
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pt(x0, y0), pt(x1, y1));
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], stroke(c));
    };
    let outline = |r: Rect, round: f32| {
        p.rect_stroke(r, round, stroke(c), StrokeKind::Middle);
    };
    match pane {
        Pane::Projects => {
            // a folder with two children hanging from a vertical line
            outline(rect(-9.0, -9.0, -1.0, -3.0), 1.0);
            line((-5.0, -3.0), (-5.0, 7.0));
            line((-5.0, 1.0), (0.0, 1.0));
            line((-5.0, 7.0), (0.0, 7.0));
            outline(rect(0.0, -1.5, 9.0, 3.5), 1.0);
            outline(rect(0.0, 4.5, 9.0, 9.5), 1.0);
        }
        Pane::Pcb => {
            outline(rect(-9.0, -7.0, 9.0, 7.0), 2.0);
            p.add(egui::Shape::line(vec![pt(-5.0, -3.0), pt(0.0, -3.0), pt(3.0, 1.0), pt(5.0, 1.0)], stroke(c)));
            line((-5.0, 3.0), (-1.0, 3.0));
            p.circle_filled(pt(-5.0, -3.0), 1.6, c);
            p.circle_filled(pt(5.0, 1.0), 1.6, c);
            p.circle_filled(pt(-5.0, 3.0), 1.6, c);
        }
        Pane::Properties => {
            for (y, k) in [(-5.0_f32, -3.0_f32), (0.0, 4.0), (5.0, -1.0)] {
                line((-9.0, y), (9.0, y));
                p.circle_filled(pt(k, y), 2.4, c);
            }
        }
        Pane::Messages => {
            outline(rect(-9.0, -8.0, 9.0, 3.0), 3.0);
            p.add(egui::Shape::line(vec![pt(-4.0, 3.0), pt(-6.0, 8.0), pt(1.0, 3.0)], stroke(c)));
            line((-5.0, -4.5), (5.0, -4.5));
            line((-5.0, -1.0), (2.0, -1.0));
        }
        Pane::Components => {
            outline(rect(-5.0, -5.0, 5.0, 5.0), 1.0);
            for o in [-3.0_f32, 0.0, 3.0] {
                line((-9.0, o), (-5.0, o));
                line((5.0, o), (9.0, o));
                line((o, -9.0), (o, -5.0));
                line((o, 5.0), (o, 9.0));
            }
        }
        Pane::General => {
            // a shelf: a frame with three upright books and one leaning on them
            outline(rect(-9.0, -9.0, 9.0, 9.0), 1.0);
            line((-9.0, 0.0), (9.0, 0.0));
            line((-5.0, -6.0), (-5.0, -1.0));
            line((-2.0, -6.0), (-2.0, -1.0));
            line((1.0, -6.0), (4.0, -1.0));
            line((4.0, -6.0), (7.0, -6.0));
            line((-5.0, 4.0), (-5.0, 9.0));
            line((5.0, 4.0), (5.0, 9.0));
        }
        Pane::Parameters => {
            // curly braces around a dot: "{ }", the parameter list of a document
            p.add(egui::Shape::line(
                vec![
                    pt(-3.0, -9.0),
                    pt(-5.0, -9.0),
                    pt(-5.0, -1.0),
                    pt(-8.0, 0.0),
                    pt(-5.0, 1.0),
                    pt(-5.0, 9.0),
                    pt(-3.0, 9.0),
                ],
                stroke(c),
            ));
            p.add(egui::Shape::line(
                vec![
                    pt(3.0, -9.0),
                    pt(5.0, -9.0),
                    pt(5.0, -1.0),
                    pt(8.0, 0.0),
                    pt(5.0, 1.0),
                    pt(5.0, 9.0),
                    pt(3.0, 9.0),
                ],
                stroke(c),
            ));
            p.circle_filled(pt(0.0, 0.0), 1.6, c);
        }
        Pane::ViewConfig => {
            p.add(egui::Shape::closed_line(
                vec![pt(0.0, -9.0), pt(9.0, -5.0), pt(0.0, -1.0), pt(-9.0, -5.0)],
                stroke(c),
            ));
            p.add(egui::Shape::line(vec![pt(-9.0, -1.0), pt(0.0, 3.0), pt(9.0, -1.0)], stroke(c)));
            p.add(egui::Shape::line(vec![pt(-9.0, 3.0), pt(0.0, 7.0), pt(9.0, 3.0)], stroke(c)));
        }
    }
}

impl WorkbenchApp {
    /// One rail: the menu button, the top group of icons and the bottom group.
    pub(super) fn rail_ui(&mut self, ui: &mut egui::Ui, side: Side) {
        let w = self.cur_win;
        let di = side.index();
        let ctx = ui.ctx().clone();
        let frame = ctx.cumulative_pass_nr();
        let rect = ui.max_rect();
        let info_id = egui::Id::new(("rail_info", w, di));
        let drag_id = egui::Id::new(("rail_drop", w));
        // Rounded at the bottom window corner on this side (the rail paints its own fill).
        let corners = ui_kit::window_corners(ui_kit::viewport_radius(&ctx), [false, false, side == Side::Left, side == Side::Right]);
        ui.painter().rect_filled(rect, corners, pal::TITLE);
        let edge_x = if side == Side::Left { rect.right() - 0.5 } else { rect.left() + 0.5 };
        ui.painter()
            .line_segment([pos2(edge_x, rect.top()), pos2(edge_x, rect.bottom())], Stroke::new(1.0_f32, pal::BORDER));

        // menu button
        let hb = Rect::from_min_size(rect.min + vec2(0.0, 4.0), vec2(RAIL_W, HAMB));
        let hresp = ui
            .interact(hb, ui.id().with("rail_menu"), Sense::click())
            .on_hover_text("Show or hide the panels on this side");
        // lit while any panel of this side is open; the button closes them all, or brings back the
        // panels that were open last time (with their sizes)
        let open = !self.docks[di].open.is_empty();
        if open || hresp.hovered() {
            ui.painter().rect_filled(
                hb.shrink2(vec2(3.0, 2.0)),
                3.0,
                if open { Color32::from_rgb(0x44, 0x44, 0x44) } else { pal::HOVER },
            );
        }
        let hc = if open { Color32::WHITE } else { Color32::from_gray(0xb8) };
        for dy in [-5.0_f32, 0.0, 5.0] {
            ui.painter()
                .line_segment([hb.center() + vec2(-8.0, dy), hb.center() + vec2(8.0, dy)], Stroke::new(1.6_f32, hc));
        }
        if hresp.clicked() {
            if open {
                self.docks[di].remember_open();
                self.docks[di].open.clear();
                self.save_dock_layout();
            } else {
                self.reopen_side(side);
            }
        }

        // icons
        let items = rail_layout(rect, &self.docks[di].panes);
        ctx.data_mut(|d| d.insert_temp(info_id, RailInfo { rect, items: items.clone() }));
        let mut click: Option<Pane> = None;
        let mut moves: Vec<(Pane, Side)> = vec![];
        let mut drop: Option<(Pane, Side, usize)> = None;
        for (p, r) in &items {
            let avail = self.icon_enabled(*p);
            let selected = self.docks[di].is_open(*p);
            let resp = ui.interact(*r, egui::Id::new(("rail_icon", w, p.name())), Sense::click_and_drag());
            let dragging = resp.dragged();
            if selected {
                ui.painter().rect_filled(*r, 0.0, Color32::from_rgb(0x46, 0x46, 0x46));
                let bar = if side == Side::Left {
                    Rect::from_min_max(pos2(r.right() - 3.0, r.top()), r.right_bottom())
                } else {
                    Rect::from_min_max(r.left_top(), pos2(r.left() + 3.0, r.bottom()))
                };
                ui.painter().rect_filled(bar, 0.0, pal::ACCENT);
            } else if resp.hovered() && avail {
                ui.painter().rect_filled(*r, 0.0, pal::HOVER);
            }
            let col = if selected {
                Color32::WHITE
            } else if resp.hovered() {
                Color32::from_gray(0xe0)
            } else {
                Color32::from_gray(0xa8)
            };
            paint_pane_icon(ui.painter(), r.center(), *p, if dragging { Color32::from_gray(0x70) } else { col });
            if !dragging {
                resp.clone().on_hover_text(p.name());
            }
            if resp.clicked() && avail {
                click = Some(*p);
            }
            {
                let other = if side == Side::Left { "Move to Right Side" } else { "Move to Left Side" };
                resp.context_menu(|ui| {
                    ui.set_min_width(180.0);
                    if ui_kit::menu_row(ui, None, None, other, "", true) {
                        moves.push((*p, side.other()));
                    }
                });
            }
            if dragging {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                ctx.request_repaint();
                if let Some(ptr) = ctx.pointer_interact_pos() {
                    let ghost = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("rail_ghost")));
                    let gr = Rect::from_center_size(ptr, vec2(ITEM, ITEM));
                    ghost.rect_filled(gr, 4.0, Color32::from_rgba_unmultiplied(0x50, 0x50, 0x50, 220));
                    paint_pane_icon(&ghost, ptr, *p, Color32::WHITE);
                    let t = self.rail_drop_target(&ctx, ptr, *p);
                    ctx.data_mut(|d| match t {
                        Some((s, i)) => d.insert_temp::<DropTarget>(drag_id, (frame, s, i)),
                        None => {
                            d.remove_temp::<DropTarget>(drag_id);
                        }
                    });
                }
            }
            if resp.drag_stopped() {
                let t = ctx.data(|d| d.get_temp::<DropTarget>(drag_id));
                ctx.data_mut(|d| d.remove_temp::<DropTarget>(drag_id));
                if let Some((_, s, i)) = t {
                    drop = Some((*p, s, i));
                }
            }
        }

        // drop indicator: a line where the icon would go, over the whole rail below the menu button
        if let Some((f, s, i)) = ctx.data(|d| d.get_temp::<DropTarget>(drag_id)) {
            if s == side && frame.saturating_sub(f) <= 2 {
                let dragged = items_dragging(&ctx, &items, w);
                let others: Vec<Rect> = items.iter().filter(|(p, _)| Some(*p) != dragged).map(|(_, r)| *r).collect();
                let y = if let Some(r) = others.get(i) {
                    r.top()
                } else if let Some(r) = others.last() {
                    r.bottom()
                } else {
                    rect.top() + TOP_START
                };
                let zone = Rect::from_min_max(pos2(rect.left(), rect.top() + TOP_START - 2.0), rect.right_bottom());
                ui.painter().rect_filled(zone, 0.0, Color32::from_rgba_unmultiplied(0x4a, 0x7c, 0xc0, 28));
                ui.painter()
                    .line_segment([pos2(rect.left() + 3.0, y), pos2(rect.right() - 3.0, y)], Stroke::new(2.5_f32, pal::ACCENT));
            }
        }
        ui.allocate_rect(rect, Sense::hover());

        if let Some(p) = click {
            if self.pane_open(p) {
                self.hide_pane(p);
            } else {
                self.show_pane(p);
            }
        }
        for (p, to) in moves {
            self.move_pane(p, to);
        }
        if let Some((p, s, i)) = drop {
            self.drop_pane(p, s, i);
        }
    }

    /// The side and index in the rail an icon dropped at `ptr` would land at (`None` outside the rails).
    fn rail_drop_target(&self, ctx: &egui::Context, ptr: egui::Pos2, dragged: Pane) -> Option<(Side, usize)> {
        let w = self.cur_win;
        for side in [Side::Left, Side::Right] {
            let Some(info) = ctx.data(|d| d.get_temp::<RailInfo>(egui::Id::new(("rail_info", w, side.index())))) else {
                continue;
            };
            if !info.rect.contains(ptr) && (ptr.x < info.rect.left() || ptr.x > info.rect.right() || ptr.y < info.rect.top() || ptr.y > info.rect.bottom()) {
                continue;
            }
            let idx = info.items.iter().filter(|(p, r)| *p != dragged && r.center().y < ptr.y).count();
            return Some((side, idx));
        }
        None
    }
}

/// The panel whose icon is being dragged now, if it is on this rail.
fn items_dragging(ctx: &egui::Context, items: &[(Pane, Rect)], w: usize) -> Option<Pane> {
    items
        .iter()
        .find(|(p, _)| ctx.read_response(egui::Id::new(("rail_icon", w, p.name()))).is_some_and(|r| r.dragged()))
        .map(|(p, _)| *p)
}
