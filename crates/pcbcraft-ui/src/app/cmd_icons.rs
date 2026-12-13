//! Small vector icons for the commands of the document toolbar (`toolbar.rs`). Each icon is
//! painted around a centre point in a nominal 18 px box; the toolbar scales it down. Commands
//! that already have an icon in `ui_kit::Icon` use that one.

use crate::pcb::PcbTool;
use crate::sheet::{ObjTool, Tool};
use crate::ui_kit::{self, Icon};
use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

const FG: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
const BLUE: Color32 = Color32::from_rgb(0x6a, 0x9c, 0xf0);
const GREEN: Color32 = Color32::from_rgb(0x5c, 0xc2, 0x6a);
/// The power colour of the schematic tool bar (its power port icons, `sym_icon`).
pub const RED: Color32 = Color32::from_rgb(0xe0, 0x50, 0x40);
const YEL: Color32 = Color32::from_rgb(0xe8, 0xd0, 0x60);
const COPPER: Color32 = Color32::from_rgb(0xe0, 0x90, 0x48);
const BOARD: Color32 = Color32::from_rgb(0x2f, 0x7a, 0x44);

/// A toolbar command icon.
#[derive(Clone, Copy)]
#[allow(dead_code)] // icon catalogue: every painted icon stays available for the menus
pub enum CI {
    Ui(Icon),
    // Sync, Pad and PourSlice lost their bar entries; their icons are kept until the menus need them.
    Sync,
    // Gloss to Align lost their bar entries (the board bar's last groups); their icons are kept.
    Rules,
    Stack,
    BoardSize,
    // These four lost their board bar entries in w18 (board shape, error markers, violations); their icons are kept.
    BoardShape,
    BoardReset,
    ClearMarks,
    Violations,
    Repour,
    /// Via stitching: a row of small vias over a ground pour.
    Stitch,
    /// Teardrop: a pad with the track widening into it.
    Teardrop,
    Gloss,
    Retrace,
    Unroute,
    Tags,
    TagsReset,
    Probe,
    CrossSel,
    Params,
    MeasureSel,
    Info,
    Pnp,
    Align,
    /// The icon of a PCB tool (the editor's own painter; the drop-downs of the PCB Active Bar).
    Pcb(PcbTool),
    // Icons of the PCB Active Bar entries that have no tool yet (greyed out in the drop-downs).
    DiffRoute,
    QuickRoute,
    QuickDiffRoute,
    MultiRoute,
    ActiveRoute,
    Tune,
    DiffTune,
    Pad,
    PourSlice,
    // Painted for the entries that are still off (Text Frame, Arc (Edge), Arc (Any Angle), Bond Wire); kept so
    // the entries can come back with their icons once they exist.
    TextFrame,
    ArcEdge,
    ArcAny,
    Circle,
    Rectangle,
    BondWire,
    /// A schematic tool (painted by the editor's own icon).
    Tool(Tool),
    /// A schematic object tool (painted by the toolbar's object icon).
    Obj(ObjTool),
    /// A drawing command of every canvas (`draw_cmds`), painted by `draw_cmds::paint`.
    Draw(super::draw_cmds::DrawCmd),
    /// A schematic directive (its name): its effective definition (`power_ports::directive_def`) painted as its icon look says.
    Directive(&'static str),
    // Icons of the reference entries that are off the bar now (harness, device sheet, reuse block).
    Harness,
    HarnessConn,
    HarnessEntry,
    HarnessPort,
    DeviceSheet,
    ReuseBlock,
    // Blanket and Compile Mask left the schematic bar (concepts not planned); the icons are kept.
    Blanket,
    CompileMask,
    // The schematic's drawing entries are painted by `draw_cmds` now (`CI::Draw`); these icons are kept.
    FullCircle,
    EllArc,
    RoundRect,
    Bezier,
    Picture,
    /// Template editor: a parameter (`=Name`) text.
    ParamText,
    /// Template editor: Fit the view (corner brackets around a block).
    FitView,
}

fn st(w: f32, c: Color32) -> Stroke {
    Stroke::new(w, c)
}

fn poly(p: &Painter, c: Pos2, pts: &[(f32, f32)], s: Stroke) {
    p.add(Shape::closed_line(pts.iter().map(|q| c + vec2(q.0, q.1)).collect(), s));
}

fn line(p: &Painter, c: Pos2, a: (f32, f32), b: (f32, f32), s: Stroke) {
    p.line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], s);
}

fn path(p: &Painter, c: Pos2, pts: &[(f32, f32)], s: Stroke) {
    p.add(Shape::line(pts.iter().map(|q| c + vec2(q.0, q.1)).collect(), s));
}

fn rect(c: Pos2, a: (f32, f32), b: (f32, f32)) -> Rect {
    Rect::from_min_max(c + vec2(a.0, a.1), c + vec2(b.0, b.1))
}

fn arrow_head(p: &Painter, tip: Pos2, dir: (f32, f32), col: Color32) {
    let d = vec2(dir.0, dir.1).normalized();
    let n = vec2(-d.y, d.x);
    p.add(Shape::convex_polygon(
        vec![tip, tip - d * 4.5 + n * 3.0, tip - d * 4.5 - n * 3.0],
        col,
        Stroke::NONE,
    ));
}

/// A small sheet of paper (schematic).
fn sheet(p: &Painter, c: Pos2, a: (f32, f32), b: (f32, f32)) {
    p.rect_stroke(rect(c, a, b), 1.0, st(1.4, FG), StrokeKind::Inside);
    line(p, c, (a.0 + 2.0, a.1 + 3.0), (b.0 - 2.0, a.1 + 3.0), st(1.0, BLUE));
    line(p, c, (a.0 + 2.0, a.1 + 6.0), (b.0 - 2.0, a.1 + 6.0), st(1.0, BLUE));
}

/// A small board (PCB).
fn board(p: &Painter, c: Pos2, a: (f32, f32), b: (f32, f32)) {
    p.rect_filled(rect(c, a, b), 1.0, BOARD);
    p.rect_stroke(rect(c, a, b), 1.0, st(1.2, Color32::from_rgb(0x8a, 0xd0, 0x98)), StrokeKind::Inside);
    p.circle_filled(c + vec2(a.0 + 2.5, a.1 + 2.5), 1.0, COPPER);
}

pub fn paint(p: &Painter, c: Pos2, icon: CI) {
    match icon {
        CI::Ui(i) => ui_kit::paint_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), i),
        CI::Tool(t) => crate::sheet::paint_tool_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), t),
        CI::Obj(o) => super::obj_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), o),
        CI::Draw(d) => super::draw_cmds::paint(p, c, d),
        CI::Harness => {
            path(p, c, &[(-9.0, -4.0), (-3.0, -4.0), (3.0, 4.0), (9.0, 4.0)], st(3.0, BLUE));
            line(p, c, (-9.0, 6.0), (-5.0, 6.0), st(1.0, FG));
        }
        CI::HarnessConn => {
            p.rect_stroke(rect(c, (-4.0, -7.0), (4.0, 7.0)), 1.0, st(1.4, FG), StrokeKind::Inside);
            for y in [-4.0_f32, 0.0, 4.0] {
                line(p, c, (4.0, y), (8.0, y), st(1.2, BLUE));
            }
        }
        CI::HarnessEntry => {
            line(p, c, (-8.0, 8.0), (2.0, -2.0), st(1.8, BLUE));
            line(p, c, (2.0, -2.0), (9.0, -2.0), st(3.0, BLUE));
        }
        CI::HarnessPort => {
            poly(p, c, &[(-8.0, -5.0), (3.0, -5.0), (8.0, 0.0), (3.0, 5.0), (-8.0, 5.0)], st(1.5, BLUE));
            line(p, c, (-5.0, 0.0), (3.0, 0.0), st(2.5, BLUE));
        }
        CI::DeviceSheet => {
            p.rect_stroke(rect(c, (-8.0, -7.0), (8.0, 7.0)), 1.0, st(1.4, GREEN), StrokeKind::Inside);
            p.rect_stroke(rect(c, (-3.0, -3.0), (3.0, 3.0)), 0.0, st(1.2, YEL), StrokeKind::Inside);
            line(p, c, (-8.0, 0.0), (-3.0, 0.0), st(1.0, GREEN));
            line(p, c, (3.0, 0.0), (8.0, 0.0), st(1.0, GREEN));
        }
        CI::ReuseBlock => {
            p.rect_stroke(rect(c, (-8.0, -7.0), (3.0, 2.0)), 1.0, st(1.2, GREEN), StrokeKind::Inside);
            p.rect_stroke(rect(c, (-3.0, -2.0), (8.0, 7.0)), 1.0, st(1.2, YEL), StrokeKind::Inside);
        }
        CI::Directive(name) => {
            let def = crate::power_ports::directive_def(name);
            crate::sheet::sym_icon::paint_symbol_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), &def, RED);
        }
        CI::Blanket => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, st(1.0, RED), StrokeKind::Inside);
            line(p, c, (-8.0, 6.0), (8.0, -6.0), st(0.9, RED));
        }
        CI::CompileMask => {
            p.rect_filled(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, RED.gamma_multiply(0.45));
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, st(1.2, RED), StrokeKind::Inside);
        }
        CI::TextFrame => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, st(1.2, BLUE), StrokeKind::Inside);
            line(p, c, (-5.0, -2.0), (5.0, -2.0), st(1.0, FG));
            line(p, c, (-5.0, 1.0), (3.0, 1.0), st(1.0, FG));
            line(p, c, (-5.0, 4.0), (0.0, 4.0), st(1.0, FG));
        }
        CI::FullCircle => {
            p.circle_stroke(c, 7.0, st(1.8, BLUE));
            line(p, c, (0.0, 0.0), (7.0, 0.0), st(1.0, FG));
        }
        CI::EllArc => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + 0.9 * k as f32 / 12.0);
                    c + vec2(8.0 * a.cos(), 5.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, st(1.8, BLUE)));
        }
        CI::RoundRect => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 4.0, st(1.8, BLUE), StrokeKind::Inside);
        }
        CI::Bezier => {
            let (p0, p1, p2, p3) = (vec2(-8.0, 6.0), vec2(-4.0, -8.0), vec2(4.0, 8.0), vec2(8.0, -6.0));
            let pts: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let t = k as f32 / 16.0;
                    let u = 1.0 - t;
                    c + p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
                })
                .collect();
            p.add(Shape::line(pts, st(1.8, BLUE)));
        }
        CI::Picture => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, st(1.2, FG), StrokeKind::Inside);
            path(p, c, &[(-7.0, 5.0), (-2.0, -1.0), (1.0, 2.0), (4.0, -2.0), (7.0, 5.0)], st(1.2, GREEN));
            p.circle_filled(c + vec2(4.0, -3.5), 1.5, YEL);
        }
        CI::ParamText => {
            p.text(c + vec2(0.0, -1.0), Align2::CENTER_CENTER, "=x", FontId::proportional(12.0), BLUE);
            line(p, c, (-8.0, 7.0), (8.0, 7.0), st(1.0, FG));
        }
        CI::FitView => {
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let (x, y) = (sx * 8.0, sy * 8.0);
                path(p, c, &[(x - sx * 5.0, y), (x, y), (x, y - sy * 5.0)], st(1.6, BLUE));
            }
            p.rect_stroke(rect(c, (-3.5, -3.5), (3.5, 3.5)), 0.0, st(1.0, FG), StrokeKind::Inside);
        }
        CI::Sync => {
            sheet(p, c, (-9.0, -9.0), (-1.0, 0.0));
            board(p, c, (0.0, 1.0), (9.0, 9.0));
            path(p, c, &[(-5.0, 3.0), (-5.0, 6.0), (-3.0, 6.0)], st(1.6, YEL));
            arrow_head(p, c + vec2(-0.5, 6.0), (1.0, 0.0), YEL);
        }
        CI::Rules => {
            for (k, y) in [-6.0_f32, 0.0, 6.0].into_iter().enumerate() {
                path(p, c, &[(-8.0, y), (-6.5, y + 1.8), (-3.5, y - 2.0)], st(1.5, GREEN));
                line(p, c, (-1.0, y), (8.0, y), st(1.5, if k == 1 { BLUE } else { FG }));
            }
        }
        CI::Stack => {
            for (y, col) in [(4.5_f32, COPPER), (0.0, GREEN), (-4.5, BLUE)] {
                poly(p, c, &[(0.0, y - 4.0), (9.0, y), (0.0, y + 4.0), (-9.0, y)], st(1.5, col));
            }
        }
        CI::BoardSize => {
            board(p, c, (-8.0, -8.0), (8.0, 2.0));
            line(p, c, (-8.0, 6.0), (8.0, 6.0), st(1.2, FG));
            line(p, c, (-8.0, 4.0), (-8.0, 8.0), st(1.2, FG));
            line(p, c, (8.0, 4.0), (8.0, 8.0), st(1.2, FG));
            arrow_head(p, c + vec2(-8.0, 6.0), (-1.0, 0.0), FG);
            arrow_head(p, c + vec2(8.0, 6.0), (1.0, 0.0), FG);
        }
        CI::BoardShape => {
            let pts = [(-8.0, -7.0), (3.0, -7.0), (8.0, -2.0), (8.0, 7.0), (-8.0, 7.0)];
            poly(p, c, &pts, st(1.5, GREEN));
            for q in pts {
                p.circle_filled(c + vec2(q.0, q.1), 1.8, YEL);
            }
        }
        CI::BoardReset => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 1.0, st(1.5, GREEN), StrokeKind::Inside);
            path(p, c, &[(-3.0, 3.0), (-3.0, -1.0), (1.0, -1.0)], st(1.5, YEL));
            arrow_head(p, c + vec2(5.5, -1.0), (1.0, 0.0), YEL);
        }
        CI::ClearMarks => {
            p.circle_stroke(c, 6.5, st(1.6, RED));
            line(p, c, (-4.5, 4.5), (4.5, -4.5), st(1.6, RED));
        }
        CI::Violations => {
            poly(p, c, &[(0.0, -8.0), (9.0, 7.0), (-9.0, 7.0)], st(1.6, YEL));
            line(p, c, (0.0, -3.0), (0.0, 2.0), st(1.8, YEL));
            p.circle_filled(c + vec2(0.0, 4.5), 1.1, YEL);
        }
        CI::Stitch => {
            // A green pour with a 3 x 2 grid of small vias (copper ring, dark hole).
            p.rect_filled(rect(c, (-9.0, -7.0), (9.0, 7.0)), 2.0, BOARD.gamma_multiply(0.75));
            for (x, y) in [(-5.0, -3.5), (0.0, -3.5), (5.0, -3.5), (-5.0, 3.5), (0.0, 3.5), (5.0, 3.5)] {
                p.circle_filled(c + vec2(x, y), 2.3, COPPER);
                p.circle_filled(c + vec2(x, y), 0.9, Color32::from_rgb(0x20, 0x20, 0x20));
            }
        }
        CI::Teardrop => {
            // A round pad on the right, a thin track from the left that flares into it.
            let pad = c + vec2(4.0, 0.0);
            let flare = [
                c + vec2(-9.0, -0.9),
                c + vec2(-3.0, -0.9),
                pad + vec2(0.0, -5.5),
                pad + vec2(0.0, 5.5),
                c + vec2(-3.0, 0.9),
                c + vec2(-9.0, 0.9),
            ];
            p.add(Shape::convex_polygon(flare[1..5].to_vec(), COPPER, Stroke::NONE));
            p.rect_filled(Rect::from_min_max(flare[0], flare[4]), 0.0, COPPER);
            p.circle_filled(pad, 5.5, COPPER);
            p.circle_filled(pad, 2.0, Color32::from_rgb(0x20, 0x20, 0x20));
        }
        CI::Repour => {
            let pts = [(-8.0, -5.0), (4.0, -5.0), (8.0, -1.0), (8.0, 7.0), (-8.0, 7.0)];
            p.add(Shape::convex_polygon(
                pts.iter().map(|q| c + vec2(q.0, q.1)).collect(),
                COPPER.gamma_multiply(0.5),
                st(1.4, COPPER),
            ));
            for k in 0..3 {
                let x = -6.0 + k as f32 * 4.0;
                line(p, c, (x, 6.0), (x + 5.0, -1.0), st(0.9, COPPER));
            }
            p.circle_stroke(c + vec2(5.0, -6.0), 2.5, st(1.2, FG));
        }
        CI::Gloss => {
            path(p, c, &[(-9.0, 6.0), (-5.0, 6.0), (-1.0, 1.0), (3.0, 1.0), (7.0, -4.0)], st(2.0, BLUE));
            line(p, c, (6.0, -9.0), (6.0, -5.5), st(1.2, YEL));
            line(p, c, (4.2, -7.2), (7.8, -7.2), st(1.2, YEL));
            p.circle_filled(c + vec2(-8.0, -6.0), 1.1, YEL);
        }
        CI::Retrace => {
            path(
                p,
                c,
                &[(-9.0, 7.0), (-4.0, 7.0), (0.0, 2.0), (9.0, 2.0)],
                st(1.0, Color32::from_rgb(0x70, 0x70, 0x70)),
            );
            path(p, c, &[(-9.0, 5.0), (-4.0, 5.0), (0.0, 0.0), (5.0, 0.0)], st(2.0, BLUE));
            path(p, c, &[(-6.0, -4.0), (-1.0, -7.0), (4.0, -6.0)], st(1.4, YEL));
            arrow_head(p, c + vec2(8.0, -5.0), (1.0, 0.3), YEL);
        }
        CI::Unroute => {
            path(p, c, &[(-9.0, 6.0), (-4.0, 6.0), (0.0, 2.0), (9.0, 2.0)], st(2.0, BLUE));
            line(p, c, (-3.0, -8.0), (3.0, -2.0), st(1.8, RED));
            line(p, c, (-3.0, -2.0), (3.0, -8.0), st(1.8, RED));
        }
        CI::Tags => {
            for (x, t) in [(-9.0_f32, "1"), (1.0, "2")] {
                p.rect_stroke(rect(c, (x, -5.0), (x + 8.0, 5.0)), 2.0, st(1.4, YEL), StrokeKind::Inside);
                p.text(c + vec2(x + 4.0, 0.0), Align2::CENTER_CENTER, t, FontId::monospace(9.0), FG);
            }
            line(p, c, (-9.0, 8.0), (9.0, 8.0), st(1.0, BLUE));
        }
        CI::TagsReset => {
            p.rect_stroke(rect(c, (-9.0, -5.0), (9.0, 5.0)), 2.0, st(1.4, YEL), StrokeKind::Inside);
            p.text(c, Align2::CENTER_CENTER, "R?", FontId::monospace(9.0), FG);
            line(p, c, (-9.0, 8.0), (9.0, 8.0), st(1.0, RED));
        }
        CI::Probe => {
            p.circle_stroke(c, 5.0, st(1.5, FG));
            line(p, c, (-9.0, 0.0), (-2.0, 0.0), st(1.5, BLUE));
            line(p, c, (2.0, 0.0), (9.0, 0.0), st(1.5, BLUE));
            line(p, c, (0.0, -9.0), (0.0, -2.0), st(1.5, BLUE));
            line(p, c, (0.0, 2.0), (0.0, 9.0), st(1.5, BLUE));
        }
        CI::CrossSel => {
            p.rect_stroke(rect(c, (-8.0, -8.0), (8.0, 8.0)), 0.0, st(1.2, FG), StrokeKind::Inside);
            p.circle_stroke(c, 3.5, st(1.5, BLUE));
            line(p, c, (-7.0, 0.0), (7.0, 0.0), st(1.2, BLUE));
            line(p, c, (0.0, -7.0), (0.0, 7.0), st(1.2, BLUE));
        }
        CI::Params => {
            for (k, y) in [-6.0_f32, -1.0, 4.0].into_iter().enumerate() {
                p.rect_stroke(rect(c, (-9.0, y - 2.0), (-2.0, y + 2.0)), 0.5, st(1.1, FG), StrokeKind::Inside);
                p.rect_stroke(
                    rect(c, (-1.0, y - 2.0), (9.0, y + 2.0)),
                    0.5,
                    st(1.1, if k == 0 { YEL } else { BLUE }),
                    StrokeKind::Inside,
                );
            }
        }
        CI::MeasureSel => {
            p.rect_stroke(rect(c, (-9.0, -8.0), (9.0, 0.0)), 0.0, st(1.1, FG), StrokeKind::Inside);
            line(p, c, (-9.0, 6.0), (9.0, 6.0), st(1.4, YEL));
            for x in [-9.0_f32, -4.5, 0.0, 4.5, 9.0] {
                line(p, c, (x, 3.5), (x, 8.5), st(1.2, YEL));
            }
        }
        CI::Info => {
            p.circle_stroke(c, 8.0, st(1.6, BLUE));
            p.circle_filled(c + vec2(0.0, -4.0), 1.2, BLUE);
            line(p, c, (0.0, -1.0), (0.0, 5.0), st(1.8, BLUE));
        }
        CI::Pnp => {
            board(p, c, (-9.0, 1.0), (9.0, 9.0));
            p.rect_filled(rect(c, (-3.0, 3.5), (3.0, 7.0)), 0.0, FG);
            line(p, c, (0.0, -9.0), (0.0, -3.0), st(1.8, YEL));
            arrow_head(p, c + vec2(0.0, 0.5), (0.0, 1.0), YEL);
        }
        CI::Align => {
            line(p, c, (-8.0, -9.0), (-8.0, 9.0), st(1.5, YEL));
            for (y, w) in [(-5.0_f32, 14.0), (0.0, 8.0), (5.0, 11.0)] {
                p.rect_filled(rect(c, (-6.0, y - 1.8), (-6.0 + w, y + 1.8)), 1.0, BLUE);
            }
        }
        CI::Pcb(t) => crate::pcb::paint_tool_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), t, RED),
        CI::DiffRoute => {
            path(p, c, &[(-9.0, -1.0), (-3.0, -1.0), (3.0, -7.0), (9.0, -7.0)], st(1.8, BLUE));
            path(p, c, &[(-9.0, 6.0), (-3.0, 6.0), (3.0, 0.0), (9.0, 0.0)], st(1.8, BLUE));
        }
        CI::QuickRoute => {
            let pts: Vec<Pos2> = [(-9.0, 6.0), (-3.0, 6.0), (3.0, -2.0), (9.0, -2.0)]
                .iter()
                .map(|q| c + vec2(q.0, q.1))
                .collect();
            p.extend(Shape::dashed_line(&pts, st(2.0, BLUE), 3.0, 2.0));
        }
        CI::QuickDiffRoute => {
            for pts in [
                [(-9.0, -1.0), (-3.0, -1.0), (3.0, -7.0), (9.0, -7.0)],
                [(-9.0, 6.0), (-3.0, 6.0), (3.0, 0.0), (9.0, 0.0)],
            ] {
                let pts: Vec<Pos2> = pts.iter().map(|q| c + vec2(q.0, q.1)).collect();
                p.extend(Shape::dashed_line(&pts, st(1.6, BLUE), 2.5, 2.0));
            }
        }
        CI::MultiRoute => {
            for y in [-6.0_f32, 0.0, 6.0] {
                path(p, c, &[(-9.0, y), (-3.0, y), (3.0, y - 3.0), (9.0, y - 3.0)], st(1.4, BLUE));
            }
        }
        CI::ActiveRoute => {
            let sq = rect(c, (-8.0, -8.0), (8.0, 8.0));
            p.rect_filled(sq, 1.0, BLUE.gamma_multiply(0.35));
            let hatch = p.with_clip_rect(sq);
            for k in -3..=3 {
                let x = k as f32 * 4.0;
                line(&hatch, c, (x - 8.0, 8.0), (x + 8.0, -8.0), st(1.2, BLUE));
            }
        }
        CI::Tune | CI::DiffTune => {
            // a meander (one or two lines, as in a differential pair)
            let dys: &[f32] = if matches!(icon, CI::DiffTune) { &[-2.5, 2.5] } else { &[0.0] };
            for dy in dys {
                let pts: Vec<(f32, f32)> = [
                    (-9.0, 5.0),
                    (-9.0, -5.0),
                    (-5.0, -5.0),
                    (-5.0, 5.0),
                    (-1.0, 5.0),
                    (-1.0, -5.0),
                    (3.0, -5.0),
                    (3.0, 5.0),
                    (7.0, 5.0),
                    (7.0, -5.0),
                    (9.0, -5.0),
                ]
                .iter()
                .map(|q| (q.0, q.1 + dy))
                .collect();
                path(p, c, &pts, st(1.6, BLUE));
            }
        }
        CI::Pad => {
            p.rect_filled(rect(c, (-7.0, -4.5), (7.0, 4.5)), 2.0, COPPER);
            p.circle_filled(c, 1.8, Color32::from_rgb(0x30, 0x30, 0x30));
        }
        CI::PourSlice => {
            poly(p, c, &[(-8.0, -7.0), (8.0, -7.0), (8.0, 7.0), (-8.0, 7.0)], st(1.4, COPPER));
            p.rect_filled(rect(c, (-8.0, -7.0), (8.0, 7.0)), 0.0, COPPER.gamma_multiply(0.45));
            line(p, c, (-9.0, 6.0), (9.0, -6.0), st(1.8, FG));
        }
        CI::ArcEdge => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.1 + 0.8 * k as f32 / 12.0);
                    c + vec2(0.0, 3.0) + vec2(8.0 * a.cos(), 8.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts.clone(), st(1.8, BLUE)));
            p.circle_filled(pts[0], 1.6, YEL);
            p.circle_filled(pts[12], 1.6, YEL);
        }
        CI::ArcAny => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|k| {
                    let a = -0.3 + 1.6 * k as f32 / 12.0;
                    c + vec2(0.0, 2.0) + vec2(8.0 * a.cos(), -8.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts.clone(), st(1.8, BLUE)));
            p.circle_filled(pts[0], 1.6, YEL);
            p.circle_filled(pts[12], 1.6, YEL);
            p.circle_stroke(c + vec2(0.0, 2.0), 1.4, st(1.0, FG));
        }
        CI::Circle => {
            p.circle_stroke(c, 7.0, st(1.8, BLUE));
        }
        CI::Rectangle => {
            p.rect_stroke(rect(c, (-8.0, -6.0), (8.0, 6.0)), 0.0, st(1.8, BLUE), StrokeKind::Inside);
        }
        CI::BondWire => {
            p.rect_filled(rect(c, (-9.0, 3.0), (-4.0, 7.0)), 1.0, COPPER);
            p.rect_filled(rect(c, (4.0, 3.0), (9.0, 7.0)), 1.0, COPPER);
            path(p, c, &[(-6.5, 3.0), (-4.5, -4.0), (0.0, -7.0), (4.5, -4.0), (6.5, 3.0)], st(1.4, YEL));
        }
    }
}
