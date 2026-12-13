//! The tool bar of the 3D views (the assembly document; meant for the board's 3D view too): Select,
//! Move, Rotate, the Measure group and the Mates group. It floats at the top centre of the canvas
//! like the document tool bar (`toolbar.rs`) and uses the same tiles and drop-downs. The tools
//! themselves are in `view3d::tools3d`; the bar only switches `ToolState::tool` and reports the
//! commands of the drop-downs.

use super::toolbar::cmd_icons::{self, CI};
use super::toolbar::{tile, tile_menu, TileMenu, TipIf};
use crate::canvas::hud;
use crate::model::MateKind;
use crate::pcb::PcbTool;
use crate::ui_kit::{self, Icon};
use crate::view3d::tools3d::{mate_name, MeasureKind, Tool3, ToolState, MATE_KINDS};
use eframe::egui::{self, pos2, vec2, Painter, Pos2, Rect};

/// A command of the bar's drop-downs (the tools are set on the state directly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarCmd {
    ClearMeasurements,
    SolveMates,
}

/// Icon of a tool. ICON: placeholders from the existing sets; the final icons are drawn by the reviewer.
fn icon_of(t: Tool3) -> (CI, &'static str) {
    match t {
        Tool3::Select => (CI::Pcb(PcbTool::Select), ""), // painted by `paint_select` (dashed cross)
        Tool3::Move => (CI::Pcb(PcbTool::Select), ""),
        Tool3::Rotate => (CI::Ui(Icon::Redo), "Rotate Selection"), // ICON: Rotate (curved arrow about an axis)
        Tool3::Measure(MeasureKind::Distance) => (CI::Pcb(PcbTool::Measure), ""),
        Tool3::Measure(MeasureKind::Angle) => (CI::Pcb(PcbTool::MeasureAngle), ""),
        Tool3::Measure(MeasureKind::Diameter) => (CI::Ui(Icon::Measure), ""), // ICON: Diameter (circle with Ø)
        Tool3::Mate(_) => (CI::Ui(Icon::Pin), "Align"),                       // ICON: one per mate kind
    }
}

/// Select: a dashed cross (pick, no move).
fn paint_select(p: &Painter, c: Pos2) {
    let st = eframe::egui::Stroke::new(1.6_f32, eframe::egui::Color32::from_gray(0xe8));
    for (d, horiz) in [(1.0_f32, true), (-1.0, true), (1.0, false), (-1.0, false)] {
        for (a, b) in [(2.0_f32, 4.5_f32), (6.0, 8.5)] {
            let (p0, p1) = if horiz {
                (c + vec2(d * a, 0.0), c + vec2(d * b, 0.0))
            } else {
                (c + vec2(0.0, d * a), c + vec2(0.0, d * b))
            };
            p.line_segment([p0, p1], st);
        }
    }
    p.circle_filled(c, 1.2, eframe::egui::Color32::from_rgb(0x6a, 0x9c, 0xf0));
}

fn paint_icon(p: &Painter, ctr: Pos2, t: Tool3) {
    if t == Tool3::Select {
        return paint_select(p, ctr);
    }
    let (ci, named) = icon_of(t);
    if named.is_empty() || !crate::named_icons::paint(p, Rect::from_center_size(ctr, vec2(16.0, 16.0)), named) {
        cmd_icons::paint(p, ctr, ci);
    }
}

/// The groups of the bar, in order: one tile each.
pub(crate) fn groups() -> Vec<(&'static str, Vec<Tool3>)> {
    vec![
        ("Select", vec![Tool3::Select]),
        ("Move", vec![Tool3::Move]),
        ("Rotate", vec![Tool3::Rotate]),
        (
            "Measure",
            vec![
                Tool3::Measure(MeasureKind::Distance),
                Tool3::Measure(MeasureKind::Angle),
                Tool3::Measure(MeasureKind::Diameter),
            ],
        ),
        ("Mates", MATE_KINDS.iter().map(|k| Tool3::Mate(*k)).collect()),
    ]
}

/// Width of the bar's content.
pub(crate) fn bar_width() -> f32 {
    let n = groups().len();
    // a separator after the three single tools
    2.0 * hud::PAD + n as f32 * hud::T + (n - 1) as f32 * hud::GAP + 6.0
}

/// Draws the bar over `canvas` and applies the tool picked to `st`. Returns a drop-down command.
/// `key` keeps the bars of several views apart.
pub(crate) fn bar3d(ui: &mut egui::Ui, canvas: Rect, key: u64, st: &mut ToolState) -> Option<BarCmd> {
    let w = bar_width().min((canvas.width() - 2.0 * hud::MARGIN).max(0.0));
    let bar = Rect::from_min_size(pos2(canvas.center().x - w / 2.0, canvas.min.y + hud::MARGIN), vec2(w, hud::BOX_H));
    hud::frame(ui, egui::Id::new(("bar3d_frame", key)), bar);
    let mut out = None;
    let mut x = bar.min.x + hud::PAD;
    for (k, (name, tools)) in groups().into_iter().enumerate() {
        if k == 3 {
            let lx = x + 1.5;
            ui.painter().line_segment(
                [pos2(lx, bar.min.y + 6.0), pos2(lx, bar.max.y - 6.0)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x55, 0x55, 0x55)),
            );
            x += 6.0;
        }
        let r = Rect::from_min_size(pos2(x, bar.min.y + hud::PAD), vec2(hud::T, hud::T));
        x += hud::T + hud::GAP;
        if r.max.x > bar.max.x {
            break;
        }
        let mem = egui::Id::new(("bar3d_last", key, name));
        let last: usize = ui.ctx().data(|d| d.get_temp(mem)).unwrap_or(0);
        let active = tools.iter().position(|t| *t == st.tool);
        let shown = active.unwrap_or(last).min(tools.len() - 1);
        let t = tools[shown];
        let id = egui::Id::new(("bar3d_tile", key, name));
        let multi = tools.len() > 1;
        let mut picked: Option<usize> = None;
        let mut cmd: Option<BarCmd> = None;
        let mut body = |ui: &mut egui::Ui| {
            for (i, t) in tools.iter().enumerate() {
                if ui_kit::menu_row(ui, None, Some(st.tool == *t), t.name(), "", true) {
                    picked = Some(i);
                    ui.close_menu();
                }
            }
            ui.separator();
            if name == "Measure" && ui_kit::menu_row(ui, None, None, "Clear Measurements", "", !st.results.is_empty()) {
                cmd = Some(BarCmd::ClearMeasurements);
                ui.close_menu();
            }
            if name == "Mates" && ui_kit::menu_row(ui, None, None, "Solve Mates", "", true) {
                cmd = Some(BarCmd::SolveMates);
                ui.close_menu();
            }
        };
        let TileMenu { resp, clicked, open } = if multi {
            tile_menu(ui, r, bar.max.y, id, false, &mut body)
        } else {
            let resp = ui.interact(r, id, egui::Sense::click());
            let clicked = resp.clicked();
            TileMenu { resp, clicked, open: false }
        };
        tile(ui, r, active.is_some(), true, resp.hovered() || open, multi, |p, c| paint_icon(p, c, t));
        let tip = if let Tool3::Mate(k) = t {
            format!("Mate: {}", mate_name(k))
        } else {
            t.name().to_string()
        };
        resp.tip_if(true, tip);
        if clicked {
            picked = Some(shown);
        }
        if let Some(i) = picked {
            st.set_tool(tools[i]);
            ui.ctx().data_mut(|d| d.insert_temp(mem, i));
        }
        out = out.or(cmd);
    }
    out
}

/// Whether a mate kind needs a value (Distance in mm, Angle in degrees).
pub(crate) fn mate_value_unit(k: MateKind) -> Option<&'static str> {
    match k {
        MateKind::Distance => Some("mm"),
        MateKind::Angle => Some("°"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_on_the_bar_once() {
        let all: Vec<Tool3> = groups().into_iter().flat_map(|(_, t)| t).collect();
        assert_eq!(all.len(), 3 + 3 + 6);
        for (i, t) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(t), "{t:?} twice");
        }
        assert!(bar_width() > 5.0 * hud::T);
    }

    #[test]
    fn a_click_on_a_tile_sets_its_tool() {
        let ctx = egui::Context::default();
        let mut st = ToolState::default();
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let bar_x = canvas.center().x - bar_width() / 2.0 + hud::PAD;
        // The Move tile is the second one.
        let at = pos2(bar_x + hud::T + hud::GAP + hud::T / 2.0, hud::MARGIN + hud::PAD + hud::T / 2.0);
        let run = |events: Vec<egui::Event>, st: &mut ToolState| {
            let input = egui::RawInput {
                screen_rect: Some(canvas),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    bar3d(ui, canvas, 1, st);
                });
            });
        };
        run(vec![egui::Event::PointerMoved(at)], &mut st);
        run(
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            &mut st,
        );
        run(
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            &mut st,
        );
        assert_eq!(st.tool, Tool3::Move);
    }
}
