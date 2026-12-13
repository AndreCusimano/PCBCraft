//! Window controls drawn by the app (the windows have no system decorations): the style follows
//! the operating system chosen at build time (`cfg!(target_os)`). One function says where the controls
//! are, one draws them.

use crate::ui_kit::pal;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, StrokeKind};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WinStyle {
    Mac,
    Windows,
    Linux,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CtlSide {
    Left,
    Right,
}

/// What the user asked for with a control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WinCmd {
    Close,
    Minimize,
    /// Maximize or restore (Windows, Linux).
    Maximize,
    /// Full screen (macOS green dot).
    Fullscreen,
}

/// Which controls are active (dialogs: only Close unless resizable).
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub minimize: bool,
    pub maximize: bool,
}

impl Caps {
    pub const FULL: Caps = Caps {
        minimize: true,
        maximize: true,
    };
    pub const CLOSE_ONLY: Caps = Caps {
        minimize: false,
        maximize: false,
    };
}

/// Pure choice of style from the build target.
pub fn pick_style(mac: bool, windows: bool) -> WinStyle {
    if mac {
        WinStyle::Mac
    } else if windows {
        WinStyle::Windows
    } else {
        WinStyle::Linux
    }
}

pub fn style() -> WinStyle {
    static S: std::sync::OnceLock<WinStyle> = std::sync::OnceLock::new();
    *S.get_or_init(|| pick_style(cfg!(target_os = "macos"), cfg!(target_os = "windows")))
}

/// Side of the title bar where the controls sit.
pub fn side(style: WinStyle) -> CtlSide {
    if style == WinStyle::Mac {
        CtlSide::Left
    } else {
        CtlSide::Right
    }
}

/// Width of the strip the controls take at their side of the bar.
pub fn width(style: WinStyle) -> f32 {
    match style {
        WinStyle::Mac => 74.0,
        WinStyle::Windows => 44.0 * 3.0,
        WinStyle::Linux => 8.0 + 30.0 * 3.0,
    }
}

/// Extra space to leave at the left of the bar for the controls (0 unless they sit on the left).
pub fn left_reserve() -> f32 {
    if side(style()) == CtlSide::Left {
        width(style())
    } else {
        0.0
    }
}

/// Rectangles of the buttons in order (close, minimize, maximize) for a bar rect.
pub fn button_rects(style: WinStyle, bar: Rect) -> [Rect; 3] {
    let h = bar.height();
    match style {
        WinStyle::Mac => {
            let c = |i: f32| Rect::from_center_size(pos2(bar.left() + 14.0 + 20.0 * i, bar.center().y), vec2(14.0, 14.0));
            [c(0.0), c(1.0), c(2.0)]
        }
        WinStyle::Windows => {
            // right to left: close, maximize, minimize
            let w = 44.0;
            let r = |i: f32| Rect::from_min_size(pos2(bar.right() - w * (i + 1.0), bar.top()), vec2(w, h));
            [r(0.0), r(2.0), r(1.0)]
        }
        WinStyle::Linux => {
            let r = |i: f32| Rect::from_center_size(pos2(bar.right() - 22.0 - 30.0 * i, bar.center().y), vec2(22.0, 22.0));
            [r(0.0), r(2.0), r(1.0)]
        }
    }
}

/// Draws the controls over `bar` and returns the command of the one clicked.
/// `id` keeps the widget ids apart between windows.
pub fn draw(ui: &mut egui::Ui, bar: Rect, caps: Caps, maximized: bool, id: &str) -> Option<WinCmd> {
    let st = style();
    let rects = button_rects(st, bar);
    let active = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
    let enabled = [true, caps.minimize, caps.maximize];
    let cmds = [
        WinCmd::Close,
        WinCmd::Minimize,
        if st == WinStyle::Mac { WinCmd::Fullscreen } else { WinCmd::Maximize },
    ];
    let mut resp = Vec::new();
    for i in 0..3 {
        if st != WinStyle::Mac && !enabled[i] {
            resp.push(None); // Windows / Linux: unavailable buttons are left out
            continue;
        }
        let sense = if enabled[i] { Sense::click() } else { Sense::hover() };
        resp.push(Some(ui.interact(rects[i], egui::Id::new((id, "winctl", i)), sense)));
    }
    let group_hover = resp.iter().flatten().any(|r| r.hovered());
    let p = ui.painter();
    let mut out = None;
    for i in 0..3 {
        let Some(r) = &resp[i] else { continue };
        let hov = r.hovered() && enabled[i];
        match st {
            WinStyle::Mac => {
                let grey = Color32::from_rgb(0x58, 0x58, 0x58);
                let col = if (!active && !group_hover) || !enabled[i] {
                    grey
                } else {
                    [
                        Color32::from_rgb(0xff, 0x5f, 0x57),
                        Color32::from_rgb(0xfe, 0xbc, 0x2e),
                        Color32::from_rgb(0x28, 0xc8, 0x40),
                    ][i]
                };
                let c = rects[i].center();
                p.circle_filled(c, 6.5, col);
                p.circle_stroke(c, 6.5, Stroke::new(0.5_f32, Color32::from_black_alpha(70)));
                if group_hover && enabled[i] {
                    let s = Stroke::new(1.2_f32, Color32::from_black_alpha(170));
                    match i {
                        0 => {
                            p.line_segment([c + vec2(-2.5, -2.5), c + vec2(2.5, 2.5)], s);
                            p.line_segment([c + vec2(2.5, -2.5), c + vec2(-2.5, 2.5)], s);
                        }
                        1 => {
                            p.line_segment([c + vec2(-3.0, 0.0), c + vec2(3.0, 0.0)], s);
                        }
                        _ => {
                            p.line_segment([c + vec2(-3.0, 0.0), c + vec2(3.0, 0.0)], s);
                            p.line_segment([c + vec2(0.0, -3.0), c + vec2(0.0, 3.0)], s);
                        }
                    }
                }
            }
            WinStyle::Windows => {
                let fill = if i == 0 {
                    if hov {
                        Color32::from_rgb(0xc4, 0x2b, 0x1c)
                    } else {
                        Color32::from_rgb(0xb0, 0x22, 0x18)
                    }
                } else if hov {
                    Color32::from_rgb(0x44, 0x44, 0x44)
                } else {
                    pal::TITLE
                };
                p.rect_filled(rects[i], 0.0, fill);
                let c = rects[i].center();
                let s = Stroke::new(1.2_f32, Color32::WHITE);
                match i {
                    0 => {
                        p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
                        p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], s);
                    }
                    1 => {
                        p.line_segment([c + vec2(-5.0, 2.0), c + vec2(5.0, 2.0)], s);
                    }
                    _ => {
                        if maximized {
                            p.rect_stroke(Rect::from_center_size(c + vec2(-1.0, 1.0), vec2(8.0, 8.0)), 0.0, s, StrokeKind::Inside);
                            p.line_segment([c + vec2(-1.0, -4.0), c + vec2(5.0, -4.0)], s);
                            p.line_segment([c + vec2(5.0, -4.0), c + vec2(5.0, 3.0)], s);
                        } else {
                            p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), 0.0, s, StrokeKind::Inside);
                        }
                    }
                }
            }
            WinStyle::Linux => {
                let base = Color32::from_rgb(0x3d, 0x3d, 0x3d);
                let fill = if hov {
                    if i == 0 {
                        Color32::from_rgb(0xc0, 0x39, 0x2b)
                    } else {
                        Color32::from_rgb(0x58, 0x58, 0x58)
                    }
                } else {
                    base
                };
                let c = rects[i].center();
                p.circle_filled(c, 10.0, fill);
                let s = Stroke::new(1.1_f32, Color32::from_rgb(0xee, 0xee, 0xee));
                match i {
                    0 => {
                        p.line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], s);
                        p.line_segment([c + vec2(3.5, -3.5), c + vec2(-3.5, 3.5)], s);
                    }
                    1 => {
                        p.line_segment([c + vec2(-4.0, 3.0), c + vec2(4.0, 3.0)], s);
                    }
                    _ => {
                        if maximized {
                            p.rect_stroke(Rect::from_center_size(c + vec2(-0.5, 0.5), vec2(6.0, 6.0)), 0.0, s, StrokeKind::Inside);
                            p.line_segment([c + vec2(-0.5, -4.0), c + vec2(4.0, -4.0)], s);
                            p.line_segment([c + vec2(4.0, -4.0), c + vec2(4.0, 0.5)], s);
                        } else {
                            p.rect_stroke(Rect::from_center_size(c, vec2(8.0, 8.0)), 0.0, s, StrokeKind::Inside);
                        }
                    }
                }
            }
        }
        if r.clicked() && enabled[i] {
            out = Some(cmds[i]);
        }
    }
    out
}

/// Sends the viewport command for a control (Close is left to the caller).
pub fn run_cmd(ctx: &egui::Context, cmd: WinCmd) {
    let (maximized, fullscreen) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    match cmd {
        WinCmd::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
        WinCmd::Maximize => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
        WinCmd::Fullscreen => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen)),
        WinCmd::Close => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_follows_target_and_override() {
        assert_eq!(pick_style(true, false), WinStyle::Mac);
        assert_eq!(pick_style(false, true), WinStyle::Windows);
        assert_eq!(pick_style(false, false), WinStyle::Linux);
    }

    #[test]
    fn side_and_rects() {
        assert_eq!(side(WinStyle::Mac), CtlSide::Left);
        assert_eq!(side(WinStyle::Windows), CtlSide::Right);
        assert_eq!(side(WinStyle::Linux), CtlSide::Right);
        let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 30.0));
        let m = button_rects(WinStyle::Mac, bar);
        assert!(m[0].center().x < m[1].center().x && m[1].center().x < m[2].center().x);
        assert!(m[2].right() <= width(WinStyle::Mac));
        let w = button_rects(WinStyle::Windows, bar);
        assert_eq!(w[0].right(), 800.0);
        assert!(w[1].left() >= 800.0 - width(WinStyle::Windows));
        let l = button_rects(WinStyle::Linux, bar);
        assert!(l[0].center().x > l[2].center().x && l[2].center().x > l[1].center().x);
    }
}
