//! Look and feel shared by every panel: colours, painted icons, tree rows,
//! panel headers, segmented buttons and filter chips.

pub mod mixed;
pub mod table;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Layout, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

/// Height of the four bars across the top: title bar, menu bar, document tabs and document toolbar.
pub const BAR_H: f32 = 32.0;

/// The Select / Move tool icon: a dashed cross with an arrow head at the end of each arm, centred on `c`.
pub fn paint_select_move(p: &Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    let arm = 8.0;
    for dir in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
        // Dashes from the centre out, then the arrow head.
        for (a, b) in [(1.0, 3.0), (4.5, 6.0)] {
            p.line_segment([c + dir * a, c + dir * b], s);
        }
        let tip = c + dir * arm;
        let side = vec2(-dir.y, dir.x) * 2.6;
        let base = c + dir * (arm - 2.8);
        p.add(Shape::convex_polygon(vec![tip, base + side, base - side], col, Stroke::NONE));
    }
}

pub mod pal {
    use eframe::egui::Color32;
    pub const TITLE: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
    pub const BG: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
    pub const CENTER: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
    pub const TEXT: Color32 = Color32::from_rgb(0xdc, 0xdc, 0xdc);
    pub const WEAK: Color32 = Color32::from_rgb(0x9a, 0x9a, 0x9a);
    pub const FIELD: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
    pub const PANEL_TITLE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
    pub const PANEL_LINE: Color32 = Color32::from_rgb(0x66, 0x66, 0x66);
    pub const BORDER: Color32 = Color32::from_rgb(0x48, 0x48, 0x48);
    pub const ACCENT: Color32 = Color32::from_rgb(0x4a, 0x7c, 0xc0);
    pub const SEL: Color32 = Color32::from_rgb(0x3d, 0x62, 0x96);
    pub const HOVER: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
    pub const TAB: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
    pub const BUTTON: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
}

/// Whether Space turns the objects of the canvas at `rect`: the pointer is over it and no text field has the keyboard.
/// The key is consumed here, before the canvas and its bars are laid out: egui takes a Space press as a click on the
/// focused widget (a bar tile, a canvas that was clicked), which would change the tool or the selection instead.
pub fn canvas_turn_key(ui: &Ui, rect: Rect) -> bool {
    let ctx = ui.ctx();
    if ctx.wants_keyboard_input() || !ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| rect.contains(p))) {
        return false;
    }
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space))
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn bold_text(t: impl Into<String>) -> RichText {
    RichText::new(t).family(bold_family())
}

/// Height (px) of the bordered buttons (their width is set per row, see `view_stackup::fit_btn_width`).
pub const BTN_H: f32 = 26.0;

/// Large bold title of a band or section.
pub fn title_text(t: impl Into<String>) -> RichText {
    bold_text(t).size(20.0)
}

/// A button with a clear grey outline and the given width, for the button rows of the document views.
pub fn bordered(text: impl Into<String>, width: f32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(13.5))
        .min_size(vec2(width, BTN_H))
        .stroke(Stroke::new(1.3_f32, Color32::from_gray(0x8c)))
        .corner_radius(3.0)
}

/// `bordered` added to `ui`; `enabled` false greys it out.
pub fn bordered_button(ui: &mut Ui, text: impl Into<String>, width: f32) -> Response {
    ui.add(bordered(text, width))
}

pub fn bordered_button_enabled(ui: &mut Ui, enabled: bool, text: impl Into<String>, width: f32) -> Response {
    ui.add_enabled(enabled, bordered(text, width))
}

/// Width shared by a row of buttons: the longest text plus the side margins (never under 56 px).
pub fn common_btn_width(text_widths: &[f32]) -> f32 {
    (text_widths.iter().copied().fold(0.0_f32, f32::max) + 22.0).max(56.0)
}

/// `common_btn_width` of the button `texts` as drawn in `ui`.
pub fn fit_btn_width(ui: &Ui, texts: &[&str]) -> f32 {
    let w: Vec<f32> = texts
        .iter()
        .map(|t| {
            ui.painter()
                .layout_no_wrap(t.to_string(), egui::FontId::proportional(13.5), Color32::WHITE)
                .size()
                .x
        })
        .collect();
    common_btn_width(&w)
}
/// A bordered button as wide as the widest of `group` (the labels of the buttons in its row).
pub fn fit_button(ui: &mut Ui, text: &str, group: &[&str]) -> Response {
    let w = fit_btn_width(ui, group);
    bordered_button(ui, text, w)
}

/// `fit_button` that can be greyed out.
pub fn fit_button_enabled(ui: &mut Ui, enabled: bool, text: &str, group: &[&str]) -> Response {
    let w = fit_btn_width(ui, group);
    bordered_button_enabled(ui, enabled, text, w)
}

/// A small button with the same grey outline, for rows of a table or lines of a panel (text 12.5, height 20).
pub fn small_bordered(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).size(12.5))
        .min_size(vec2(0.0, 20.0))
        .stroke(Stroke::new(1.3_f32, Color32::from_gray(0x8c)))
        .corner_radius(3.0)
}

/// `small_bordered` added to `ui`.
pub fn small_bordered_button(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.add(small_bordered(text))
}

/// `small_bordered` that can be greyed out.
pub fn small_bordered_button_enabled(ui: &mut Ui, enabled: bool, text: impl Into<String>) -> Response {
    ui.add_enabled(enabled, small_bordered(text))
}

pub use crate::util::fonts::{ui_family_lists, ui_font_bytes, UI_FONT_FILES};

/// Uses the system UI font when one is available; falls back to egui's own fonts.
pub fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = vec![];
    for (name, _) in UI_FONT_FILES {
        if let Some(bytes) = ui_font_bytes(name) {
            fonts.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            loaded.push(name);
        }
    }
    let (prop, bold) = ui_family_lists(&loaded);
    fonts.families.insert(FontFamily::Proportional, prop);
    fonts.families.insert(bold_family(), bold);
    ctx.set_fonts(fonts);
}

/// Corner radius (logical px) of the app's own windows: the main window, extra windows and
/// dialogs, which have no system decorations and a transparent background.
pub const WINDOW_RADIUS: u8 = 10;
/// Radius of egui windows drawn inside a window (embedded dialogs).
pub const EGUI_WINDOW_RADIUS: u8 = 8;
/// Radius of menus, popups and tooltips.
pub const POPUP_RADIUS: u8 = 6;

/// Corner radius of a native window: square when it fills the screen (maximized or full screen).
pub fn window_radius(maximized: bool, fullscreen: bool) -> u8 {
    if maximized || fullscreen {
        0
    } else {
        WINDOW_RADIUS
    }
}

/// Corner radius of the viewport `ctx` belongs to (reads its maximized and full-screen state).
pub fn viewport_radius(ctx: &egui::Context) -> u8 {
    let (maximized, fullscreen) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    window_radius(maximized, fullscreen)
}

/// Rounds only the named corners `[nw, ne, sw, se]` of a panel that sits on a window corner, with
/// radius `r`; the other corners stay square. A panel at the top edge rounds `nw`/`ne`, one at the
/// bottom edge `sw`/`se`.
pub fn window_corners(r: u8, [nw, ne, sw, se]: [bool; 4]) -> egui::CornerRadius {
    let c = |on: bool| if on { r } else { 0 };
    egui::CornerRadius {
        nw: c(nw),
        ne: c(ne),
        sw: c(sw),
        se: c(se),
    }
}

pub fn apply_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = pal::BG;
    v.window_fill = Color32::from_rgb(0x36, 0x36, 0x36);
    v.window_stroke = Stroke::new(1.0_f32, pal::BORDER);
    v.extreme_bg_color = pal::FIELD;
    v.faint_bg_color = Color32::from_rgb(0x34, 0x34, 0x34);
    v.selection.bg_fill = pal::ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = Color32::from_rgb(0x6c, 0xa8, 0xf0);
    v.override_text_color = Some(pal::TEXT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal::BORDER);
    v.widgets.inactive.weak_bg_fill = pal::BUTTON;
    v.widgets.inactive.bg_fill = pal::BUTTON;
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x48, 0x48, 0x48);
    v.widgets.active.weak_bg_fill = pal::ACCENT;
    v.widgets.open.weak_bg_fill = Color32::from_rgb(0x55, 0x7a, 0xa5);
    v.widgets.open.bg_fill = Color32::from_rgb(0x55, 0x7a, 0xa5);
    v.window_fill = Color32::from_rgb(0x2d, 0x2d, 0x2d);
    v.window_shadow = egui::Shadow {
        offset: [2, 3],
        blur: 6,
        spread: 0,
        color: Color32::from_black_alpha(90),
    };
    v.popup_shadow = v.window_shadow;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(2);
    }
    v.menu_corner_radius = egui::CornerRadius::same(POPUP_RADIUS);
    v.window_corner_radius = egui::CornerRadius::same(EGUI_WINDOW_RADIUS);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(6.0, 4.0);
        s.spacing.button_padding = vec2(6.0, 3.0);
        s.spacing.menu_margin = egui::Margin::same(4);
        s.interaction.tooltip_delay = 1.0;
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(17.0, bold_family()));
    });
}

// ---------------------------------------------------------------- icons

#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)] // icon catalogue: every painted icon stays available for the menus
pub enum Icon {
    Logo,
    /// An imported 3D body (STEP, STL, ...): two grey cubes joined at a corner.
    Body,
    Folder,
    Project,
    Workspace,
    Cloud,
    Sch,
    Pcb,
    Bom,
    Script,
    Variant,
    Save,
    SaveAll,
    Copy,
    Open,
    FolderGear,
    Gear,
    Undo,
    Redo,
    Search,
    Eye,
    Pin,
    Close,
    Down,
    Home,
    Check,
    Cut,
    Paste,
    Find,
    /// Replace Text: a small magnifier and a swap arrow.
    Replace,
    /// Find Next: a magnifier and a chevron pointing on.
    FindNext,
    Print,
    Pdf,
    ZoomIn,
    ZoomOut,
    ZoomArea,
    Flip,
    Screen,
    Wire,
    NetLabel,
    Port,
    PowerPort,
    Part,
    TextA,
    Via,
    Track,
    Drc,
    History,
    Share,
    Measure,
    CloseAll,
    Simulate,
    AddExisting,
    Validate,
    /// This computer (local storage), replacing the original's cloud account.
    Local,
    /// AI assistant connection (MCP).
    Mcp,
    /// Stack-up document: layer stack with an ohm mark.
    Stackup,
    /// Design rules document: ruler with a check mark.
    Rules,
    /// Project library document: books and an IC.
    ProjectLibrary,
    /// Variants document: branches of one design (the Variants folder keeps `Variant`).
    VariantsDoc,
    /// Output job document: gear on a page.
    OutJob,
    /// Drawing document: sheet with a dimension.
    Drawing,
    /// Assembly document: enclosure box with a board.
    Assembly,
    /// Rule category Electrical: lightning bolt.
    RuleElectrical,
    /// Rule category Routing: track with a bend and two pads.
    RuleRouting,
    /// Rule category SMT: two surface pads around a chip body.
    RuleSmt,
    /// Rule category Mask: green solder mask with an opening.
    RuleMask,
    /// Rule category Plane: copper plane with a hole.
    RulePlane,
    /// Rule category Testpoint: probe needle and ring.
    RuleTestpoint,
    /// Rule category Manufacturing: drill bit.
    RuleManufacturing,
    /// Rule category High Speed: fast wave.
    RuleHighSpeed,
    /// Rule category Placement: component body with moves.
    RulePlacement,
    /// Rule category Signal Integrity: waveform in a frame.
    RuleSignalIntegrity,
    /// View cube button: perspective projection (a frustum).
    ViewPerspective,
    /// View cube button: orthographic projection (an isometric cube, parallel edges).
    ViewOrthographic,
    /// View cube button: flip the board (a board with two turning arrows).
    ViewFlip,
    /// View cube button: home view (a house).
    ViewHome,
}

/// Paints the newer menu icons; returns false when `icon` is not one of them.
fn paint_icon_more(p: &Painter, r: Rect, icon: Icon) -> bool {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let rect = |a: f32, b: f32, c: f32, d: f32| Rect::from_min_max(at(a, b), at(c, d));
    let line = |a: (f32, f32), b: (f32, f32), col: Color32, w: f32| p.line_segment([at(a.0, a.1), at(b.0, b.1)], Stroke::new(w * s, col));
    let grey = Color32::from_rgb(0xb8, 0xb8, 0xb8);
    let blue = Color32::from_rgb(0x5a, 0x9a, 0xe8);
    let yellow = Color32::from_rgb(0xe8, 0xc0, 0x50);
    let red = Color32::from_rgb(0xe0, 0x50, 0x40);
    let green = Color32::from_rgb(0x3c, 0xb0, 0x5a);
    let green_ink = || Color32::from_rgb(0x2f, 0x8f, 0x5a);
    let dark_ink = || Color32::from_rgb(0x30, 0x30, 0x30);
    match icon {
        Icon::Cut => {
            p.circle_stroke(at(4.5, 12.0), 2.3 * s, Stroke::new(1.3 * s, blue));
            p.circle_stroke(at(11.5, 12.0), 2.3 * s, Stroke::new(1.3 * s, blue));
            line((5.5, 10.0), (11.0, 2.0), grey, 1.3);
            line((10.5, 10.0), (5.0, 2.0), grey, 1.3);
        }
        Icon::Paste => {
            p.rect_filled(rect(2.0, 3.0, 12.0, 15.0), 1.0, Color32::from_rgb(0xc8, 0x98, 0x48));
            p.rect_filled(rect(5.0, 1.5, 9.0, 4.5), 1.0, grey);
            p.rect_filled(rect(7.0, 7.0, 15.0, 15.5), 0.0, Color32::from_rgb(0xe8, 0xe8, 0xe8));
        }
        Icon::Find => {
            // A magnifying glass: lens ring and a thick handle to the bottom right.
            p.circle_stroke(at(6.5, 6.5), 4.5 * s, Stroke::new(1.8 * s, grey));
            line((10.0, 10.0), (14.5, 14.5), grey, 2.4);
        }
        Icon::Replace => {
            // Small magnifier top left, a swap arrow (right on top, left below) bottom right.
            p.circle_stroke(at(4.5, 4.5), 3.0 * s, Stroke::new(1.4 * s, grey));
            line((6.8, 6.8), (9.0, 9.0), grey, 1.8);
            let blue = Color32::from_rgb(0x6a, 0x9c, 0xf0);
            line((7.5, 11.0), (14.5, 11.0), blue, 1.4);
            p.add(Shape::convex_polygon(vec![at(15.5, 11.0), at(13.0, 9.2), at(13.0, 12.8)], blue, Stroke::NONE));
            line((9.0, 14.5), (15.0, 14.5), blue, 1.4);
            p.add(Shape::convex_polygon(vec![at(7.5, 14.5), at(10.0, 12.7), at(10.0, 16.3)], blue, Stroke::NONE));
        }
        Icon::FindNext => {
            // A magnifier with a chevron on its right: find, then go on.
            p.circle_stroke(at(5.5, 6.0), 4.0 * s, Stroke::new(1.6 * s, grey));
            line((8.6, 9.2), (11.5, 12.2), grey, 2.0);
            let blue = Color32::from_rgb(0x6a, 0x9c, 0xf0);
            line((11.5, 3.0), (15.0, 6.5), blue, 1.8);
            line((15.0, 6.5), (11.5, 10.0), blue, 1.8);
        }
        Icon::Print => {
            p.rect_filled(rect(4.0, 1.0, 12.0, 6.0), 0.0, Color32::WHITE);
            p.rect_filled(rect(1.0, 6.0, 15.0, 12.0), 1.0, grey);
            p.rect_filled(rect(4.0, 10.0, 12.0, 15.0), 0.0, Color32::WHITE);
        }
        Icon::Pdf => {
            p.rect_filled(rect(3.0, 1.0, 13.0, 15.0), 1.0, Color32::from_rgb(0xf0, 0xf0, 0xf0));
            p.rect_filled(rect(1.0, 8.0, 9.0, 14.0), 1.0, red);
            p.rect_filled(rect(9.0, 8.0, 15.0, 14.0), 1.0, green);
        }
        Icon::ZoomIn | Icon::ZoomOut | Icon::ZoomArea => {
            p.circle_stroke(at(6.5, 6.5), 4.5 * s, Stroke::new(1.6 * s, Color32::WHITE));
            line((10.0, 10.0), (14.5, 14.5), Color32::WHITE, 2.0);
            if icon != Icon::ZoomArea {
                line((4.5, 6.5), (8.5, 6.5), blue, 1.4);
            }
            if icon == Icon::ZoomIn {
                line((6.5, 4.5), (6.5, 8.5), blue, 1.4);
            }
        }
        Icon::Flip => {
            p.rect_filled(rect(1.0, 3.0, 15.0, 13.0), 1.0, Color32::from_rgb(0x2f, 0x8f, 0x5a));
            line((4.0, 8.0), (12.0, 8.0), Color32::WHITE, 1.3);
            p.add(Shape::convex_polygon(
                vec![at(12.0, 5.5), at(14.5, 8.0), at(12.0, 10.5)],
                Color32::WHITE,
                Stroke::NONE,
            ));
        }
        Icon::Screen => {
            p.rect_filled(rect(1.0, 2.0, 15.0, 13.0), 1.0, blue);
            p.rect_filled(rect(2.5, 4.5, 13.5, 11.5), 0.0, Color32::from_rgb(0xd8, 0xe8, 0xf8));
        }
        Icon::Wire => {
            p.add(Shape::line(
                vec![at(1.0, 11.0), at(6.0, 11.0), at(9.0, 5.0), at(15.0, 5.0)],
                Stroke::new(1.5 * s, blue),
            ));
            p.add(Shape::line(
                vec![at(1.0, 7.0), at(6.0, 7.0), at(9.0, 1.0)],
                Stroke::new(1.2 * s, blue.gamma_multiply(0.6)),
            ));
        }
        Icon::NetLabel => {
            p.text(at(8.0, 7.0), Align2::CENTER_CENTER, "Net", FontId::proportional(8.0 * s), blue);
            line((1.0, 12.0), (15.0, 12.0), blue, 1.3);
        }
        Icon::Port => {
            p.add(Shape::convex_polygon(
                vec![at(1.0, 4.0), at(11.0, 4.0), at(15.0, 8.0), at(11.0, 12.0), at(1.0, 12.0)],
                yellow,
                Stroke::NONE,
            ));
        }
        Icon::PowerPort => {
            line((8.0, 1.0), (8.0, 9.0), red, 1.4);
            line((2.0, 9.0), (14.0, 9.0), red, 1.4);
            line((4.5, 12.0), (11.5, 12.0), red, 1.4);
            line((7.0, 15.0), (9.0, 15.0), red, 1.4);
        }
        Icon::Body => {
            // Two isometric cubes, the front one's upper-right corner on the back one's lower-left corner.
            let cube = |cx: f32, cy: f32| {
                let r = 4.4;
                let k = 0.866 * r;
                let c = at(cx, cy);
                let (t, ur, lr, b, ll, ul) = (
                    at(cx, cy - r),
                    at(cx + k, cy - r / 2.0),
                    at(cx + k, cy + r / 2.0),
                    at(cx, cy + r),
                    at(cx - k, cy + r / 2.0),
                    at(cx - k, cy - r / 2.0),
                );
                let edge = Stroke::new(0.7 * s, Color32::from_gray(0x50));
                p.add(Shape::convex_polygon(vec![t, ur, c, ul], Color32::from_gray(0xd8), edge));
                p.add(Shape::convex_polygon(vec![ul, c, b, ll], Color32::from_gray(0xa8), edge));
                p.add(Shape::convex_polygon(vec![c, ur, lr, b], Color32::from_gray(0x80), edge));
            };
            cube(11.52, 6.8);
            cube(3.9, 11.2);
        }
        Icon::Part => {
            p.rect_filled(rect(4.0, 1.0, 12.0, 15.0), 1.0, yellow);
            for y in [3.5, 6.5, 9.5, 12.5] {
                line((1.0, y), (4.0, y), grey, 1.0);
                line((12.0, y), (15.0, y), grey, 1.0);
            }
        }
        Icon::TextA => {
            p.text(at(8.0, 8.0), Align2::CENTER_CENTER, "A", bold(15.0 * s), blue);
        }
        Icon::Via => {
            p.circle_filled(at(8.0, 8.0), 5.5 * s, yellow);
            p.circle_filled(at(8.0, 8.0), 2.2 * s, Color32::from_rgb(0x30, 0x30, 0x30));
        }
        Icon::Track => {
            p.add(Shape::line(
                vec![at(2.0, 14.0), at(2.0, 8.0), at(8.0, 2.0), at(14.0, 2.0)],
                Stroke::new(1.6 * s, yellow),
            ));
            p.circle_filled(at(2.0, 14.0), 1.8 * s, red);
            p.circle_filled(at(14.0, 2.0), 1.8 * s, red);
        }
        Icon::Drc => {
            p.rect_filled(rect(1.0, 3.0, 11.0, 13.0), 1.0, Color32::from_rgb(0x2f, 0x8f, 0x5a));
            p.add(Shape::line(
                vec![at(8.0, 9.0), at(10.5, 12.0), at(15.0, 5.0)],
                Stroke::new(2.0 * s, Color32::from_rgb(0x80, 0xe0, 0x60)),
            ));
        }
        Icon::History => {
            p.circle_filled(at(8.0, 8.0), 7.0 * s, Color32::from_rgb(0x4a, 0x7c, 0xc0));
            line((8.0, 8.0), (8.0, 3.5), Color32::WHITE, 1.4);
            line((8.0, 8.0), (11.5, 9.5), Color32::WHITE, 1.4);
        }
        Icon::Share => {
            p.add(Shape::line(vec![at(2.0, 13.0), at(5.0, 8.0), at(13.0, 6.0)], Stroke::new(2.0 * s, blue)));
            p.add(Shape::convex_polygon(vec![at(10.0, 2.5), at(15.0, 6.0), at(10.5, 9.5)], blue, Stroke::NONE));
        }
        Icon::Measure => {
            p.rect_filled(rect(1.0, 5.0, 15.0, 11.0), 0.0, yellow);
            for i in 0..6 {
                let x = 3.0 + i as f32 * 2.0;
                line((x, 5.0), (x, if i % 2 == 0 { 8.5 } else { 7.0 }), Color32::from_rgb(0x30, 0x30, 0x30), 0.8);
            }
        }
        Icon::CloseAll => {
            p.rect_filled(rect(4.0, 1.0, 14.0, 11.0), 1.0, Color32::from_rgb(0x90, 0x90, 0x90));
            p.rect_filled(rect(1.0, 4.0, 11.0, 14.0), 1.0, Color32::from_rgb(0x5a, 0x8a, 0xd0));
            line((9.0, 9.0), (15.0, 15.0), red, 1.8);
            line((15.0, 9.0), (9.0, 15.0), red, 1.8);
        }
        Icon::Simulate => {
            p.rect_filled(rect(1.0, 2.0, 15.0, 14.0), 1.0, yellow);
            p.add(Shape::line(
                vec![at(2.0, 10.0), at(5.0, 5.0), at(8.0, 11.0), at(11.0, 4.0), at(14.0, 9.0)],
                Stroke::new(1.3 * s, red),
            ));
        }
        Icon::AddExisting => {
            p.rect_filled(rect(1.0, 6.0, 12.0, 15.0), 1.0, yellow);
            line((12.0, 1.0), (12.0, 8.0), green, 2.2);
            line((8.5, 4.5), (15.5, 4.5), green, 2.2);
        }
        Icon::Validate => {
            p.rect_filled(rect(1.0, 5.0, 11.0, 15.0), 1.0, yellow);
            p.add(Shape::convex_polygon(vec![at(8.0, 1.0), at(15.0, 4.5), at(8.0, 8.0)], blue, Stroke::NONE));
        }
        Icon::Stackup => {
            let copper = Color32::from_rgb(0xc8, 0x98, 0x48);
            let dielectric = Color32::from_rgb(0x3f, 0xa0, 0x6a);
            p.rect_filled(rect(1.0, 1.5, 11.0, 4.0), 0.0, copper);
            p.rect_filled(rect(1.0, 5.0, 11.0, 7.5), 0.0, dielectric);
            p.rect_filled(rect(1.0, 8.5, 11.0, 11.0), 0.0, copper);
            p.rect_filled(rect(1.0, 12.0, 11.0, 14.5), 0.0, dielectric);
            // ohm mark
            p.circle_filled(at(12.0, 11.5), 3.6 * s, blue);
            p.text(at(12.0, 11.5), Align2::CENTER_CENTER, "\u{03a9}", FontId::proportional(7.0 * s), Color32::WHITE);
        }
        Icon::Rules => {
            let ruler = Color32::from_rgb(0xe8, 0xc0, 0x50);
            p.rect_filled(rect(1.0, 2.0, 15.0, 8.0), 1.0, ruler);
            for x in [3.0, 5.0, 7.0, 9.0, 11.0, 13.0] {
                line((x, 2.0), (x, if x as i32 % 4 == 3 { 5.0 } else { 4.0 }), dark_ink(), 0.9);
            }
            line((8.5, 12.0), (10.5, 14.0), green_ink(), 1.8);
            line((10.5, 14.0), (15.0, 9.0), green_ink(), 1.8);
        }
        Icon::ProjectLibrary => {
            p.rect_filled(rect(1.0, 3.0, 3.8, 14.0), 0.0, Color32::from_rgb(0xd0, 0x5a, 0x4a));
            p.rect_filled(rect(4.4, 4.0, 7.0, 14.0), 0.0, blue);
            p.rect_filled(rect(7.6, 3.0, 9.4, 14.0), 0.0, green_ink());
            p.rect_filled(rect(10.4, 6.0, 15.5, 11.5), 1.0, Color32::from_rgb(0x30, 0x30, 0x30));
            for x in [11.5, 13.0, 14.5] {
                p.circle_filled(at(x, 6.8), 0.5 * s, grey);
            }
        }
        Icon::VariantsDoc => {
            let trunk = green_ink();
            line((4.0, 2.0), (4.0, 14.0), trunk, 1.4);
            line((4.0, 5.0), (12.0, 5.0), trunk, 1.4);
            line((4.0, 11.0), (12.0, 11.0), trunk, 1.4);
            p.circle_filled(at(4.0, 2.0), 1.8 * s, trunk);
            p.circle_filled(at(4.0, 14.0), 1.8 * s, trunk);
            p.circle_filled(at(12.0, 5.0), 2.2 * s, blue);
            p.circle_filled(at(12.0, 11.0), 2.2 * s, Color32::from_rgb(0xe8, 0xa0, 0x50));
        }
        Icon::OutJob => {
            // gear (left) and a page (right-bottom)
            let c = at(6.0, 6.5);
            p.circle_filled(c, 4.2 * s, grey);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::PI / 4.0;
                let d = vec2(a.cos(), a.sin()) * (4.2 * s);
                p.line_segment([c + d * 0.8, c + d * 1.45], Stroke::new(2.2 * s, grey));
            }
            p.circle_filled(c, 1.6 * s, Color32::WHITE);
            p.rect_filled(rect(8.0, 8.0, 15.0, 15.5), 1.0, Color32::from_rgb(0xf4, 0xf4, 0xf4));
            line((9.5, 10.5), (13.5, 10.5), blue, 0.9);
            line((9.5, 12.5), (13.5, 12.5), blue, 0.9);
        }
        Icon::Drawing => {
            p.rect_filled(rect(2.0, 1.0, 13.0, 12.0), 0.0, Color32::from_rgb(0xf4, 0xf4, 0xf4));
            p.rect_stroke(rect(2.0, 1.0, 13.0, 12.0), 0.0, Stroke::new(0.9 * s, grey), StrokeKind::Inside);
            line((4.5, 4.0), (9.5, 8.0), blue, 1.0);
            p.circle_stroke(at(9.5, 8.0), 1.2 * s, Stroke::new(0.9 * s, blue));
            // dimension line with ticks
            line((2.5, 15.0), (12.5, 15.0), dark_ink(), 0.9);
            line((2.5, 13.8), (2.5, 16.0), dark_ink(), 0.9);
            line((12.5, 13.8), (12.5, 16.0), dark_ink(), 0.9);
        }
        Icon::Assembly => {
            // enclosure outline, board inside
            let box_c = Color32::from_rgb(0x8a, 0x94, 0xa0);
            p.rect_stroke(rect(1.0, 4.0, 15.0, 15.0), 1.0, Stroke::new(1.4 * s, box_c), StrokeKind::Inside);
            p.rect_filled(rect(3.0, 7.0, 13.0, 10.5), 0.0, green_ink());
            p.rect_filled(rect(5.0, 8.0, 7.5, 9.5), 0.0, Color32::from_rgb(0x30, 0x30, 0x30));
            p.rect_filled(rect(9.0, 8.0, 11.0, 9.5), 0.0, Color32::from_rgb(0xe8, 0xc0, 0x50));
        }
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- menus

/// One menu row: icon slot (or check box), label, shortcut. Greyed rows explain
/// themselves on hover. Returns true when clicked (and closes the menu).
pub fn menu_row(ui: &mut Ui, icon: Option<Icon>, checked: Option<bool>, text: &str, keys: &str, enabled: bool) -> bool {
    menu_row_resp(ui, icon, checked, text, keys, enabled, false).0
}

/// A menu row that can be disabled; when it is, hovering it shows `hint` (why it cannot be used yet).
pub fn menu_row_hint(ui: &mut Ui, icon: Option<Icon>, text: &str, keys: &str, enabled: bool, hint: &str) -> bool {
    let (clicked, resp) = menu_row_resp(ui, icon, None, text, keys, enabled, false);
    if !enabled {
        resp.on_hover_text(hint);
    }
    clicked
}

fn menu_row_resp(ui: &mut Ui, icon: Option<Icon>, checked: Option<bool>, text: &str, keys: &str, enabled: bool, warn: bool) -> (bool, egui::Response) {
    let keys = menu_keys_for(text, keys);
    let keys = keys.as_str();
    let font = FontId::proportional(13.0);
    let tw = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x;
    let kw = ui.painter().layout_no_wrap(keys.to_string(), font.clone(), Color32::WHITE).size().x;
    let w = (40.0 + tw + 36.0 + kw + 14.0).max(ui.available_width()).max(230.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect, 0.0, pal::SEL);
    }
    let slot = Rect::from_center_size(pos2(rect.min.x + 16.0, rect.center().y), vec2(18.0, 18.0));
    if checked == Some(true) {
        p.rect_filled(slot.expand(2.0), 1.0, Color32::from_rgb(0x3a, 0x4a, 0x60));
        p.rect_stroke(slot.expand(2.0), 1.0, Stroke::new(1.0_f32, pal::ACCENT), StrokeKind::Inside);
        let c = slot.center();
        p.add(Shape::line(
            vec![c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.5), c + vec2(4.5, -3.5)],
            Stroke::new(1.5_f32, Color32::WHITE),
        ));
    } else {
        // The entry's own icon (`named_icons`, by its label) first, else the one the caller gave.
        let ir = Rect::from_center_size(slot.center(), vec2(16.0, 16.0));
        let painted = crate::named_icons::paint(p, ir, text) || icon.map(|i| paint_icon(p, ir, i)).is_some();
        if painted && !enabled {
            p.rect_filled(ir.expand(1.0), 0.0, ui.visuals().window_fill.gamma_multiply(0.65));
        }
    }
    let col = if enabled { pal::TEXT } else { Color32::from_rgb(0x6c, 0x6c, 0x6c) };
    p.text(pos2(rect.min.x + 40.0, rect.center().y), Align2::LEFT_CENTER, text, font.clone(), col);
    // A row that isn't implemented yet shows its warning sign at the right edge; the shortcut sits before it.
    let key_right = if warn {
        paint_warning_at(p, pos2(rect.max.x - 12.0, rect.center().y));
        rect.max.x - 30.0
    } else {
        rect.max.x - 12.0
    };
    if !keys.is_empty() {
        p.text(pos2(key_right, rect.center().y), Align2::RIGHT_CENTER, keys, font, col);
    }
    if !enabled {
        return (false, resp);
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close_menu();
    }
    (clicked, resp)
}

thread_local! {
    /// Shortcut shown for each menu entry (by its text), from the person's key settings.
    static MENU_KEYS: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
}

/// Sets the shortcuts menus show (entry text -> key text; "" hides the key).
/// Delay (s) before a cut text shows in full on hover, for drop-downs only.
pub const COMBO_TIP_DELAY: f64 = 1.0;

/// The width of a drop-down made by `combo`: one of two standard widths.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ComboW {
    /// 90 px: toolbars and bars only (units, layers, small lists).
    Small,
    /// 180 px: every form and property row (the value column).
    Medium,
}

impl ComboW {
    /// The width in px.
    pub fn px(self) -> f32 {
        match self {
            ComboW::Small => 90.0,
            ComboW::Medium => 180.0,
        }
    }
}

/// Whether a text of `text_w` px shown in a drop-down `width` px wide is cut: the room left is the width less the
/// button padding (both sides), the icon and the gap before it.
pub fn combo_text_cut(text_w: f32, width: f32, pad_x: f32, icon_w: f32, icon_gap: f32) -> bool {
    text_w > width - 2.0 * pad_x - icon_w - icon_gap
}

/// The width of a drop-down's list: the drop-down's width less the frame margins of the popup, so the list
/// frame as a whole is exactly as wide as the drop-down.
pub fn combo_list_w(width: f32, frame_margin_x: f32) -> f32 {
    (width - frame_margin_x).max(8.0)
}

/// The full text of a cut label (its galley is elided) that holds `pos`, looking into nested shape lists.
fn cut_text_at(shape: &Shape, pos: Pos2) -> Option<String> {
    match shape {
        Shape::Vec(v) => v.iter().find_map(|s| cut_text_at(s, pos)),
        Shape::Text(t) if t.galley.elided => {
            let rect = Rect::from_min_size(t.pos, t.galley.size());
            rect.contains(pos).then(|| t.galley.job.text.clone())
        }
        _ => None,
    }
}

/// Hover state of one drop-down: the cut text under the pointer and when the pointer came to it.
#[derive(Clone, Default)]
struct ComboTip {
    text: String,
    since: f64,
}

/// Whether a hover that started at `since` has lasted the drop-down tip delay at `now` (both in s).
pub fn combo_tip_due(since: f64, now: f64) -> bool {
    now - since >= COMBO_TIP_DELAY
}

/// Shows `text` (a cut text under the pointer) in an overlay once it has been hovered for `COMBO_TIP_DELAY`. `None`
/// ends the hover of the drop-down `key`. Only the drop-down's own hover is tracked, so the delay is local to it.
fn combo_tip(ctx: &egui::Context, key: egui::Id, layer: egui::LayerId, text: Option<String>) {
    let Some(text) = text else {
        ctx.data_mut(|d| d.remove::<ComboTip>(key));
        return;
    };
    let now = ctx.input(|i| i.time);
    let mut st = ctx.data(|d| d.get_temp::<ComboTip>(key)).unwrap_or_default();
    if st.text != text {
        st = ComboTip {
            text: text.clone(),
            since: now,
        };
        ctx.data_mut(|d| d.insert_temp(key, st.clone()));
    }
    if combo_tip_due(st.since, now) {
        egui::show_tooltip_text(ctx, layer, key, text);
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((COMBO_TIP_DELAY - (now - st.since)).max(0.0)));
    }
}

/// A drop-down with the app's look: the selected text, the arrow, and the list `add` fills in while it is open.
/// Every drop-down of the app goes through here, so they share one width scale and one popup style. The list is
/// exactly as wide as the drop-down; an item or a selected text too long for it is cut with "…" and shows its full
/// text on hover, after `COMBO_TIP_DELAY`.
pub fn combo<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    selected: impl Into<egui::WidgetText>,
    w: ComboW,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    combo_px(ui, id, selected, w.px(), add)
}

/// `combo` with the drop-down `width` in px (the table cells pass the room of their column).
pub fn combo_px<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    selected: impl Into<egui::WidgetText>,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let text: egui::WidgetText = selected.into();
    let full = text.text().to_string();
    let measured = text
        .clone()
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
    let sp = ui.spacing();
    let cut = combo_text_cut(measured.size().x, width, sp.button_padding.x, sp.icon_width, sp.icon_spacing) && !full.is_empty();
    let list_w = combo_list_w(width, sp.menu_margin.sum().x);
    let key = ui.make_persistent_id(("combo_tip", &id));
    let mut item_tip: Option<String> = None;
    let out = egui::ComboBox::from_id_salt(id).width(width).selected_text(text).truncate().show_ui(ui, |ui| {
        ui.set_min_width(list_w);
        ui.set_max_width(list_w);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let r = add(ui);
        if let Some(p) = ui.ctx().pointer_hover_pos() {
            let layer = ui.layer_id();
            item_tip = ui
                .ctx()
                .graphics(|g| g.get(layer).and_then(|l| l.all_entries().find_map(|cs| cut_text_at(&cs.shape, p))));
        }
        r
    });
    let hover = if out.response.hovered() { cut.then_some(full) } else { item_tip };
    combo_tip(ui.ctx(), key, ui.layer_id(), hover);
    out
}

/// A button of the footer of a settings dialog (`settings_footer`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Footer {
    /// "Set To Defaults": the page's values go back to the defaults.
    Reset,
    Cancel,
    Apply,
    Ok,
}

/// The footer of a settings dialog (Preferences, Project Options): "Set To Defaults" on the left (greyed when there is
/// nothing to reset), then OK, Cancel and Apply on the right, all the same width. Returns the button pressed.
pub fn settings_footer(ui: &mut Ui, reset_enabled: bool, reset_text: &str) -> Option<Footer> {
    let mut out = None;
    dialog_buttons(ui, |ui| {
        if fit_button_enabled(ui, reset_enabled, reset_text, &[reset_text]).clicked() {
            out = Some(Footer::Reset);
        }
        // Right to left: the first button added is the rightmost one.
        let group = ["OK", "Cancel", "Apply"];
        dialog_right(ui, |ui| {
            if fit_button(ui, "Apply", &group).clicked() {
                out = Some(Footer::Apply);
            }
            if fit_button(ui, "Cancel", &group).clicked() {
                out = Some(Footer::Cancel);
            }
            if fit_button(ui, "OK", &group).clicked() {
                out = Some(Footer::Ok);
            }
        });
    });
    out
}

pub fn set_menu_keys(map: std::collections::HashMap<String, String>) {
    MENU_KEYS.with(|m| *m.borrow_mut() = map);
}

/// Entries whose text ends with a project or document name.
const KEY_PREFIXES: [&str; 3] = ["Validate PCB Project", "Update PCB Document", "Import Changes From"];

pub fn menu_keys_for(text: &str, default: &str) -> String {
    MENU_KEYS.with(|m| {
        let m = m.borrow();
        if let Some(k) = m.get(text) {
            return k.clone();
        }
        for p in KEY_PREFIXES {
            if text.starts_with(p) {
                if let Some(k) = m.get(p) {
                    return k.clone();
                }
            }
        }
        default.to_string()
    })
}

/// Hover text on entries and options that this version doesn't do yet.
pub const NOT_BUILT: &str = "Not implemented yet";

thread_local! {
    /// "Not implemented" rows drawn since the last `reset_todo_count` (the menu tests count them).
    static TODO_DRAWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Starts a new count of the "not implemented" rows drawn.
/// True when the Ctrl or the Command key is down: the net-highlight modifier. Both count, on every
/// platform: on macOS a Ctrl+click is reported as a secondary (right) click, and Command+click as a
/// primary one.
pub fn net_modifier(command: bool, ctrl: bool) -> bool {
    command || ctrl
}

/// True when a click on the board or schematic counts: a primary click, or a secondary one with the
/// net modifier held (macOS reports Ctrl+click as a secondary click).
pub fn is_click(clicked: bool, secondary_clicked: bool, net_modifier: bool) -> bool {
    clicked || (secondary_clicked && net_modifier)
}

#[cfg(test)]
pub fn reset_todo_count() {
    TODO_DRAWN.with(|c| c.set(0));
}

/// The "not implemented" rows drawn since the last `reset_todo_count`.
#[cfg(test)]
pub fn todo_count() -> usize {
    TODO_DRAWN.with(|c| c.get())
}

/// Counts one "not implemented" row (for the rows drawn by hand, like the toolbar's drop-downs).
pub fn count_todo_row() {
    TODO_DRAWN.with(|c| c.set(c.get() + 1));
}

/// Paints the warning sign (an amber triangle with a "!") into the box `r`.
pub fn paint_warning(p: &Painter, r: Rect) {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let amber = Color32::from_rgb(0xe8, 0xa2, 0x30);
    let ink = Color32::from_rgb(0x2a, 0x1e, 0x08);
    p.add(Shape::convex_polygon(vec![at(8.0, 1.0), at(15.5, 14.5), at(0.5, 14.5)], amber, Stroke::NONE));
    p.line_segment([at(8.0, 5.5), at(8.0, 10.2)], Stroke::new(1.8 * s, ink));
    p.circle_filled(at(8.0, 12.2), 1.1 * s, ink);
}

/// Gap in points between a text's glyphs and its selection box.
pub const TEXT_SEL_PAD: f32 = 2.5;

/// The selection of a text-like object, the same in every editor: a dashed box around the text's box `corners`
/// (screen points, in order around the box, so a turned text gives a turned box) and the anchor point, a filled dot
/// in a ring. The box is set `TEXT_SEL_PAD` outside the glyphs. Exact for rectangles (the offset of each corner is
/// the sum of the two outward normals of its edges).
pub fn paint_text_selection(p: &Painter, corners: [Pos2; 4], anchor: Pos2, colour: Color32) {
    let mut outline = text_selection_box(corners, TEXT_SEL_PAD).to_vec();
    outline.push(outline[0]);
    p.extend(Shape::dashed_line(&outline, Stroke::new(1.0_f32, colour), 4.0, 3.0));
    p.circle_filled(anchor, 2.0, colour);
    p.circle_stroke(anchor, 4.5, Stroke::new(1.0_f32, colour));
}

/// The corners of the selection box of a text: the text's `corners` (in order around the box) each moved `pad`
/// outwards. Exact for rectangles: the offset of a corner is the sum of the outward normals of its two edges.
pub fn text_selection_box(corners: [Pos2; 4], pad: f32) -> [Pos2; 4] {
    let n = corners.len();
    let centre = corners.iter().fold(vec2(0.0, 0.0), |a, q| a + q.to_vec2()) / n as f32;
    let centre = centre.to_pos2();
    // The outward unit normal of the edge from corner `i` to the next one.
    let normal = |i: usize| -> Vec2 {
        let (a, b) = (corners[i], corners[(i + 1) % n]);
        let e = b - a;
        let len = e.length();
        if len <= f32::EPSILON {
            return vec2(0.0, 0.0);
        }
        let mut nrm = vec2(e.y, -e.x) / len;
        if nrm.dot((a + e * 0.5) - centre) < 0.0 {
            nrm = -nrm;
        }
        nrm
    };
    let normals: Vec<Vec2> = (0..n).map(normal).collect();
    [0, 1, 2, 3].map(|i| corners[i] + (normals[(i + n - 1) % n] + normals[i]) * pad)
}

/// The warning sign (14 px) centred at `c`, for a row or a tree entry that isn't implemented yet.
pub fn paint_warning_at(p: &Painter, c: Pos2) {
    paint_warning(p, Rect::from_center_size(c, vec2(14.0, 14.0)));
}

/// The warning sign after an option's label, with the "Not implemented yet" hint on hover.
pub fn todo_mark(ui: &mut Ui) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    paint_warning(ui.painter(), rect);
    resp.on_hover_text(NOT_BUILT)
}

/// The value a tri-state box takes when clicked: a mixed or empty box turns on, a ticked one turns off.
pub fn next_tri(cur: Option<bool>) -> bool {
    cur != Some(true)
}

/// A 16 px checkbox with three states (empty, ticked, and a dash for values that differ), then `text` (may be
/// empty). Returns the new value when the box or its text is clicked.
pub fn tri_checkbox(ui: &mut Ui, state: Option<bool>, text: &str) -> Option<bool> {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
        let fill = if state == Some(true) { pal::ACCENT } else { pal::FIELD };
        ui.painter().rect(rect, 2.0_f32, fill, Stroke::new(1.0_f32, pal::BORDER), StrokeKind::Inside);
        let c = rect.center();
        match state {
            Some(true) => {
                let white = Stroke::new(1.5_f32, Color32::WHITE);
                let pts = [c + vec2(-4.0, 0.0), c + vec2(-1.5, 2.5), c + vec2(4.0, -3.0)];
                ui.painter().line_segment([pts[0], pts[1]], white);
                ui.painter().line_segment([pts[1], pts[2]], white);
            }
            None => {
                ui.painter()
                    .line_segment([c + vec2(-4.0, 0.0), c + vec2(4.0, 0.0)], Stroke::new(2.0_f32, Color32::WHITE));
            }
            Some(false) => {}
        }
        let mut clicked = resp.clicked();
        if !text.is_empty() {
            let label = egui::Label::new(RichText::new(text).size(13.0).color(pal::TEXT)).sense(Sense::click());
            clicked |= ui.add(label).clicked();
        }
        clicked.then(|| next_tri(state))
    })
    .inner
}

/// A checkbox whose setting nothing reads yet: greyed out (so it can't change), showing its value, with the
/// warning sign after it.
pub fn todo_checkbox(ui: &mut Ui, on: &mut bool, text: &str) {
    ui.horizontal(|ui| {
        ui.add_enabled(false, egui::Checkbox::new(on, text)).on_hover_text(NOT_BUILT);
        todo_mark(ui);
    });
}

/// A menu row that isn't implemented yet: greyed, with the warning sign at its right edge and the
/// "Not implemented yet" hint. It never reports a click, so no action can come from it.
pub fn menu_row_todo(ui: &mut Ui, icon: Option<Icon>, text: &str, keys: &str) -> bool {
    count_todo_row();
    let (clicked, resp) = menu_row_resp(ui, icon, None, text, keys, false, true);
    resp.on_hover_text(NOT_BUILT);
    clicked
}

/// A menu entry kept from the original that doesn't work yet: drawn greyed, with the warning sign.
pub fn menu_row_off(ui: &mut Ui, icon: Option<Icon>, text: &str, keys: &str) {
    menu_row_todo(ui, icon, text, keys);
}

/// A submenu of the original whose entries this version doesn't have yet: greyed, with the warning sign
/// before its arrow.
pub fn sub_menu_off(ui: &mut Ui, text: &str) {
    count_todo_row();
    let font = FontId::proportional(13.0);
    let w = ui.available_width().max(230.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    let col = Color32::from_rgb(0x6c, 0x6c, 0x6c);
    let p = ui.painter();
    let ir = Rect::from_center_size(pos2(rect.min.x + 16.0, rect.center().y), vec2(16.0, 16.0));
    if crate::named_icons::paint(p, ir, text) {
        p.rect_filled(ir.expand(1.0), 0.0, ui.visuals().window_fill.gamma_multiply(0.65));
    }
    p.text(pos2(rect.min.x + 40.0, rect.center().y), Align2::LEFT_CENTER, text, font, col);
    let c = rect.right_center() - vec2(12.0, 0.0);
    p.add(Shape::convex_polygon(
        vec![c + vec2(-2.5, -4.0), c + vec2(2.0, 0.0), c + vec2(-2.5, 4.0)],
        col,
        Stroke::NONE,
    ));
    paint_warning_at(p, pos2(rect.right() - 28.0, rect.center().y));
    resp.on_hover_text(NOT_BUILT);
}

/// Submenu row.
pub fn sub_menu(ui: &mut Ui, text: &str, add: impl FnOnce(&mut Ui)) {
    // The text starts 40 px in (the icon column of the other rows) through a leading space, so the button's own
    // padding can stay small: egui puts the submenu arrow that padding away from the right edge, where the
    // other rows end their shortcut text.
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat {
            font_id: FontId::proportional(13.0),
            color: pal::TEXT,
            ..Default::default()
        },
    );
    job.sections[0].leading_space = 28.0;
    let label = job;
    // The submenu stays open only while the pointer is on its row, inside it, or on its way to it. egui keeps an
    // open submenu until another submenu row is hovered, so leaving it is done here: the row's id takes a new
    // epoch, and the submenu of the old id is no longer drawn.
    let key = ui.id().with(("sub_menu_epoch", text));
    let epoch: u32 = ui.data(|d| d.get_temp(key).unwrap_or(0));
    let sub_key = key.with("rect");
    let mut row = Rect::NOTHING;
    let mut open = false;
    let mut on_row = false;
    ui.scope(|ui| {
        // Full-width, flat rows like the other menu entries; egui draws the arrow on the right.
        let v = ui.visuals_mut();
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.weak_bg_fill = pal::SEL;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.open.weak_bg_fill = pal::SEL;
        v.widgets.open.bg_stroke = Stroke::NONE;
        // egui paints its own arrow glyph in the widget's text colour: a transparent one hides it, so only the
        // triangle painted below shows. The label has its own colour.
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.fg_stroke.color = Color32::TRANSPARENT;
        }
        v.override_text_color = None;
        ui.spacing_mut().button_padding = vec2(12.0, 4.0);
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
            ui.push_id(epoch, |ui| {
                let r = ui.menu_button(label, |ui| {
                    ui.set_min_width(230.0);
                    // Open submenus inside this one report their area, so the pointer in them keeps this one open.
                    // (Tagged with the frame number: what an earlier frame left is not read.)
                    let kids = egui::Id::new("sub_menu_child_rects");
                    let frame = ui.ctx().cumulative_pass_nr();
                    let take = |ui: &Ui| -> Vec<Rect> {
                        ui.ctx()
                            .data_mut(|d| d.remove_temp::<(u64, Vec<Rect>)>(kids))
                            .filter(|(f, _)| *f == frame)
                            .map(|(_, v)| v)
                            .unwrap_or_default()
                    };
                    let outer = take(ui);
                    add(ui);
                    let inner = take(ui);
                    let shown = inner.iter().fold(ui.min_rect(), |a, b| a.union(*b));
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(sub_key, shown);
                        let mut up = outer;
                        up.push(shown);
                        d.insert_temp(kids, (frame, up));
                    });
                });
                row = r.response.rect;
                open = r.inner.is_some();
                crate::named_icons::paint(
                    ui.painter(),
                    Rect::from_center_size(pos2(row.min.x + 16.0, row.center().y), vec2(16.0, 16.0)),
                    text,
                );
                // egui counts the row as hovered a few pixels outside its rect too (interact radius): the same
                // test keeps the submenu open there, or egui reopens what is closed below on every frame.
                on_row = r.response.hovered() || r.response.contains_pointer();
                let col = pal::TEXT;
                let c = row.right_center() - vec2(12.0, 0.0);
                ui.painter().add(Shape::convex_polygon(
                    vec![c + vec2(-2.5, -4.0), c + vec2(2.0, 0.0), c + vec2(-2.5, 4.0)],
                    col,
                    Stroke::NONE,
                ));
            });
        });
    });
    if !open {
        return;
    }
    let (pos, moving, dir) = ui.input(|i| (i.pointer.hover_pos(), !i.pointer.is_still(), i.pointer.direction()));
    let sub: Option<Rect> = ui.data(|d| d.get_temp(sub_key));
    let keep = pos.is_some_and(|p| {
        let in_sub = sub.is_some_and(|r| r.expand(6.0).contains(p));
        let towards = moving && sub.is_some_and(|r| r.expand(6.0).intersects_ray(p, dir.normalized()));
        on_row || row.contains(p) || in_sub || towards
    });
    if !keep {
        ui.data_mut(|d| {
            d.insert_temp(key, epoch.wrapping_add(1));
            d.remove::<Rect>(sub_key);
        });
        ui.ctx().request_repaint();
    }
}

/// Paints the icons of the rule categories (the Design Rules tree); returns false for other icons.
fn paint_rule_icon(p: &Painter, r: Rect, icon: Icon) -> bool {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let rect = |a: f32, b: f32, c: f32, d: f32| Rect::from_min_max(at(a, b), at(c, d));
    let line = |pts: &[(f32, f32)], col: Color32, w: f32| {
        p.add(Shape::line(pts.iter().map(|q| at(q.0, q.1)).collect(), Stroke::new(w * s, col)));
    };
    let poly = |pts: &[(f32, f32)], col: Color32| {
        p.add(Shape::convex_polygon(pts.iter().map(|q| at(q.0, q.1)).collect(), col, Stroke::NONE));
    };
    let copper = Color32::from_rgb(0xc8, 0x98, 0x48);
    let yellow = Color32::from_rgb(0xe8, 0xc0, 0x50);
    let blue = Color32::from_rgb(0x5a, 0x9a, 0xe8);
    let green = Color32::from_rgb(0x2f, 0x8f, 0x5a);
    let grey = Color32::from_rgb(0xb8, 0xb8, 0xb8);
    let silver = Color32::from_rgb(0xc8, 0xc8, 0xd0);
    let dark = Color32::from_rgb(0x30, 0x30, 0x30);
    match icon {
        Icon::RuleElectrical => {
            // a bolt: two conductors' worth of energy as one stroke
            line(
                &[(10.0, 1.0), (4.0, 9.0), (8.5, 9.0), (6.0, 15.0), (12.5, 7.0), (8.0, 7.0), (10.0, 1.0)],
                yellow,
                2.4,
            );
        }
        Icon::RuleRouting => {
            // a track with a bend, ending in two pads
            line(&[(2.0, 13.0), (7.0, 13.0), (11.0, 9.0), (11.0, 4.0)], copper, 1.8);
            p.circle_filled(at(2.0, 13.0), 2.0 * s, copper);
            p.circle_filled(at(11.0, 2.5), 2.2 * s, copper);
        }
        Icon::RuleSmt => {
            // two surface pads on either side of a chip body
            p.rect_filled(rect(6.0, 4.0, 10.0, 12.0), 1.0, Color32::from_rgb(0x50, 0x50, 0x58));
            p.rect_filled(rect(1.0, 6.0, 6.5, 10.0), 0.0, copper);
            p.rect_filled(rect(9.5, 6.0, 15.0, 10.0), 0.0, copper);
        }
        Icon::RuleMask => {
            // green solder mask with an opening that shows the copper
            p.rect_filled(rect(1.0, 1.0, 15.0, 15.0), 2.0, green);
            p.circle_filled(at(8.0, 8.0), 3.2 * s, copper);
        }
        Icon::RulePlane => {
            // copper plane with a hole and a spoke
            p.rect_filled(rect(1.0, 1.0, 15.0, 15.0), 1.0, copper);
            p.circle_filled(at(8.0, 8.0), 3.8 * s, dark);
            p.rect_filled(rect(7.2, 8.0, 8.8, 12.5), 0.0, copper);
        }
        Icon::RuleTestpoint => {
            // probe needle with a test ring
            line(&[(8.0, 1.0), (8.0, 8.0)], grey, 1.6);
            p.circle_stroke(at(8.0, 11.5), 3.2 * s, Stroke::new(1.6 * s, blue));
        }
        Icon::RuleManufacturing => {
            // drill bit: shank and point
            p.rect_filled(rect(5.0, 1.0, 11.0, 8.0), 0.0, silver);
            poly(&[(5.0, 8.0), (11.0, 8.0), (8.0, 15.0)], silver);
            line(&[(6.5, 3.0), (9.5, 5.0)], dark, 0.9);
        }
        Icon::RuleHighSpeed => {
            // a fast wave
            line(
                &[
                    (1.0, 8.0),
                    (3.0, 3.0),
                    (5.0, 13.0),
                    (7.0, 3.0),
                    (9.0, 13.0),
                    (11.0, 3.0),
                    (13.0, 8.0),
                    (15.0, 8.0),
                ],
                yellow,
                1.5,
            );
        }
        Icon::RulePlacement => {
            // component body with moves in four directions
            p.rect_filled(rect(5.0, 5.0, 11.0, 11.0), 1.0, Color32::from_rgb(0x5a, 0x60, 0x68));
            poly(&[(0.5, 8.0), (3.8, 5.5), (3.8, 10.5)], blue);
            poly(&[(15.5, 8.0), (12.2, 5.5), (12.2, 10.5)], blue);
            poly(&[(8.0, 0.5), (5.5, 3.8), (10.5, 3.8)], blue);
            poly(&[(8.0, 15.5), (5.5, 12.2), (10.5, 12.2)], blue);
        }
        Icon::RuleSignalIntegrity => {
            // waveform inside a scope frame
            p.rect_stroke(rect(1.0, 2.0, 15.0, 14.0), 1.0, Stroke::new(1.0 * s, grey), StrokeKind::Inside);
            line(
                &[
                    (2.0, 10.0),
                    (4.0, 10.0),
                    (5.5, 4.5),
                    (7.0, 10.0),
                    (8.0, 10.0),
                    (9.5, 12.0),
                    (11.0, 6.0),
                    (12.0, 8.0),
                    (14.0, 8.0),
                ],
                green,
                1.4,
            );
        }
        Icon::ViewPerspective | Icon::ViewOrthographic | Icon::ViewFlip | Icon::ViewHome => paint_view_icon(p, r, icon),
        _ => return false,
    }
    true
}

/// The view cube buttons: line art in one dark ink with a blue accent, 1.3 px strokes (at 16 px).
fn paint_view_icon(p: &Painter, r: Rect, icon: Icon) {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let ink = Stroke::new(1.3 * s, Color32::from_rgb(0x3a, 0x3a, 0x3a));
    let thin = Stroke::new(1.0 * s, Color32::from_rgb(0x3a, 0x3a, 0x3a));
    let blue = Color32::from_rgb(0x4a, 0x8a, 0xdc);
    let tint = Color32::from_rgb(0xc4, 0xdc, 0xf6);
    let closed = |pts: &[(f32, f32)], fill: Color32, st: Stroke| {
        p.add(Shape::convex_polygon(pts.iter().map(|q| at(q.0, q.1)).collect(), fill, st));
    };
    let open = |pts: &[(f32, f32)], st: Stroke| {
        p.add(Shape::line(pts.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    match icon {
        Icon::ViewPerspective => {
            // Looking into a box: the far face small in the middle, the edges running to the near corners.
            let (a, b) = ((1.5, 14.5), (5.5, 10.5));
            closed(&[(b.0, b.0), (b.1, b.0), (b.1, b.1), (b.0, b.1)], tint, thin);
            for (x, y) in [(a.0, a.0), (a.1, a.0), (a.1, a.1), (a.0, a.1)] {
                let inner = (if x < 8.0 { b.0 } else { b.1 }, if y < 8.0 { b.0 } else { b.1 });
                open(&[(x, y), inner], thin);
            }
            closed(
                &[(a.0, a.0), (a.1, a.0), (a.1, a.1), (a.0, a.1)],
                Color32::TRANSPARENT,
                Stroke::new(1.4 * s, blue),
            );
        }
        Icon::ViewOrthographic => {
            // An isometric cube: every edge parallel to two others, the top face tinted.
            let (t, ur, lr, bt, ll, ul, c) = ((8.0, 1.5), (14.0, 4.8), (14.0, 11.2), (8.0, 14.5), (2.0, 11.2), (2.0, 4.8), (8.0, 8.1));
            closed(&[t, ur, c, ul], tint, Stroke::NONE);
            closed(&[t, ur, lr, bt, ll, ul], Color32::TRANSPARENT, Stroke::new(1.4 * s, blue));
            open(&[ul, c, ur], thin);
            open(&[c, bt], thin);
        }
        Icon::ViewFlip => {
            // A board seen edge-on, turned over by two arrows (over the top to the right, under it to the left).
            closed(
                &[(2.0, 7.0), (14.0, 7.0), (14.0, 9.0), (2.0, 9.0)],
                Color32::from_rgb(0x2f, 0x8f, 0x5a),
                Stroke::NONE,
            );
            let arc = |cy: f32, from: f32, to: f32| -> Vec<(f32, f32)> {
                (0..=12)
                    .map(|i| {
                        let a = (from + (to - from) * i as f32 / 12.0).to_radians();
                        (8.0 + 5.5 * a.cos(), cy + 4.0 * a.sin())
                    })
                    .collect()
            };
            let top = arc(6.0, 200.0, 335.0);
            let bottom = arc(10.0, 20.0, 155.0);
            open(&top, ink);
            open(&bottom, ink);
            let head = |tip: (f32, f32), back: (f32, f32)| {
                let (dx, dy) = (tip.0 - back.0, tip.1 - back.1);
                let l = (dx * dx + dy * dy).sqrt().max(1e-3);
                let (ux, uy) = (dx / l, dy / l);
                let (bx, by) = (tip.0 - ux * 2.6, tip.1 - uy * 2.6);
                closed(
                    &[tip, (bx - uy * 1.6, by + ux * 1.6), (bx + uy * 1.6, by - ux * 1.6)],
                    Color32::from_rgb(0x3a, 0x3a, 0x3a),
                    Stroke::NONE,
                );
            };
            head(top[12], top[10]);
            head(bottom[12], bottom[10]);
        }
        _ => {
            // Home: a house in line art with a blue door.
            open(&[(1.5, 8.2), (8.0, 2.0), (14.5, 8.2)], ink);
            open(&[(3.6, 6.5), (3.6, 14.2), (12.4, 14.2), (12.4, 6.5)], ink);
            closed(&[(6.7, 9.6), (9.3, 9.6), (9.3, 14.2), (6.7, 14.2)], blue, Stroke::NONE);
        }
    }
}

/// Paints `icon` into the 16x16 box `r`.
pub fn paint_icon(p: &Painter, r: Rect, icon: Icon) {
    if paint_icon_more(p, r, icon) || paint_rule_icon(p, r, icon) {
        return;
    }
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let rect = |a: f32, b: f32, c: f32, d: f32| Rect::from_min_max(at(a, b), at(c, d));
    let line = |a: (f32, f32), b: (f32, f32), col: Color32, w: f32| p.line_segment([at(a.0, a.1), at(b.0, b.1)], Stroke::new(w, col));
    let dark = Color32::from_rgb(0x30, 0x30, 0x30);
    let grey = Color32::from_rgb(0xb8, 0xb8, 0xb8);
    let paper = Color32::from_rgb(0xf2, 0xd2, 0x6a);
    let green = Color32::from_rgb(0x2f, 0x8f, 0x5a);
    let folder_c = Color32::from_rgb(0x8c, 0xbc, 0x5c);
    match icon {
        Icon::Logo => {
            p.circle_stroke(at(8.0, 8.0), 6.0 * s, Stroke::new(2.0_f32, Color32::from_rgb(0xe0, 0xa0, 0x30)));
            line((8.0, 3.0), (8.0, 13.0), Color32::from_rgb(0xe0, 0xa0, 0x30), 2.0);
        }
        Icon::Folder => {
            p.rect_filled(rect(1.0, 3.0, 7.0, 6.0), 1.0, folder_c);
            p.rect_filled(rect(1.0, 5.0, 15.0, 14.0), 1.0, folder_c);
            line((1.0, 6.5), (15.0, 6.5), Color32::from_rgb(0x6c, 0x9a, 0x44), 1.0);
        }
        Icon::Project => {
            p.rect_filled(rect(1.0, 2.0, 15.0, 14.0), 1.0, green);
            p.rect_filled(rect(3.0, 4.0, 8.0, 9.0), 0.0, Color32::WHITE);
            for i in 0..3 {
                let y = 10.5 + i as f32 * 1.2;
                line((3.0, y), (13.0, y), Color32::from_rgb(0xa8, 0xe0, 0xb0), 0.8);
            }
            p.rect_filled(rect(10.0, 4.0, 13.0, 7.0), 0.0, Color32::from_rgb(0xd8, 0xb8, 0x50));
        }
        Icon::Workspace => {
            p.rect_filled(rect(1.0, 6.0, 9.0, 14.0), 1.0, Color32::from_rgb(0xd8, 0xb8, 0x50));
            p.rect_filled(rect(4.0, 4.0, 12.0, 12.0), 1.0, green);
            p.rect_filled(rect(7.0, 2.0, 15.0, 10.0), 1.0, Color32::from_rgb(0x4a, 0x8a, 0xd0));
        }
        Icon::Local => {
            let c = Color32::from_rgb(0x5a, 0x9a, 0xe8);
            p.rect_stroke(rect(1.5, 2.5, 14.5, 11.0), 1.0, Stroke::new(1.4 * s, c), StrokeKind::Inside);
            p.rect_filled(rect(3.0, 4.0, 13.0, 9.5), 0.0, Color32::from_rgb(0x2a, 0x4a, 0x70));
            p.rect_filled(rect(7.0, 11.0, 9.0, 13.0), 0.0, c);
            p.rect_filled(rect(4.5, 13.0, 11.5, 14.5), 0.5, c);
        }
        Icon::Mcp => {
            let c = Color32::from_rgb(0xe8, 0xa0, 0x50);
            // two linked nodes with a plug between them
            p.circle_stroke(at(4.0, 8.0), 2.6 * s, Stroke::new(1.4 * s, c));
            p.circle_stroke(at(12.0, 8.0), 2.6 * s, Stroke::new(1.4 * s, c));
            line((6.6, 8.0), (9.4, 8.0), c, 1.6 * s);
            line((4.0, 1.5), (4.0, 5.4), c, 1.2 * s);
            line((12.0, 10.6), (12.0, 14.5), c, 1.2 * s);
        }
        Icon::Cloud => {
            let c = Color32::from_rgb(0x4a, 0x9a, 0xe0);
            p.circle_filled(at(5.5, 10.0), 3.5 * s, c);
            p.circle_filled(at(9.5, 8.0), 4.5 * s, c);
            p.circle_filled(at(12.5, 10.5), 3.0 * s, c);
            p.rect_filled(rect(5.5, 10.0, 12.5, 13.5), 0.0, c);
        }
        Icon::Sch => {
            p.rect_filled(rect(2.0, 1.0, 14.0, 15.0), 1.0, paper);
            for y in [5.0, 8.0, 11.0] {
                line((4.0, y), (12.0, y), Color32::from_rgb(0x8a, 0x6a, 0x20), 1.0);
            }
        }
        Icon::Pcb => {
            p.rect_filled(rect(1.0, 2.0, 15.0, 14.0), 1.0, green);
            for (x, y) in [(4.0, 5.0), (8.0, 5.0), (12.0, 5.0), (4.0, 11.0), (12.0, 11.0)] {
                p.rect_filled(Rect::from_center_size(at(x, y), vec2(2.4, 2.4) * s), 0.0, Color32::from_rgb(0xe8, 0xc8, 0x60));
            }
            p.rect_filled(rect(6.0, 8.0, 10.0, 12.0), 0.0, Color32::WHITE);
        }
        Icon::Bom => {
            p.rect_filled(rect(2.0, 1.0, 14.0, 15.0), 1.0, paper);
            for y in [4.0, 7.0, 10.0, 13.0] {
                line((3.0, y), (13.0, y), Color32::from_rgb(0x8a, 0x6a, 0x20), 0.8);
            }
            line((6.0, 2.0), (6.0, 14.0), Color32::from_rgb(0x8a, 0x6a, 0x20), 0.8);
        }
        Icon::Script => {
            p.rect_filled(rect(2.0, 1.0, 14.0, 15.0), 1.0, Color32::from_rgb(0xd8, 0xd8, 0xd8));
            for (y, w) in [(5.0, 10.0), (8.0, 8.0), (11.0, 11.0)] {
                line((4.0, y), (w + 1.0, y), Color32::from_rgb(0x30, 0x60, 0xc0), 1.2);
            }
        }
        Icon::Variant => {
            p.rect_filled(rect(2.0, 4.0, 14.0, 12.0), 1.0, Color32::from_rgb(0x3f, 0xa0, 0x6a));
            line((4.0, 7.0), (12.0, 7.0), Color32::WHITE, 1.0);
            line((4.0, 9.5), (10.0, 9.5), Color32::WHITE, 1.0);
        }
        Icon::Save | Icon::SaveAll => {
            let off = if icon == Icon::SaveAll { 2.0 } else { 0.0 };
            if off > 0.0 {
                p.rect_filled(rect(4.0, 0.0, 16.0, 12.0), 1.0, Color32::from_rgb(0x88, 0x88, 0x88));
            }
            p.rect_filled(rect(1.0 - off * 0.5, 2.0 + off * 0.5, 13.0 - off * 0.5, 14.0 + off * 0.5), 1.0, grey);
            p.rect_filled(rect(3.5 - off * 0.5, 2.0 + off * 0.5, 10.5 - off * 0.5, 6.5 + off * 0.5), 0.0, dark);
            p.rect_filled(
                rect(3.0 - off * 0.5, 9.0 + off * 0.5, 11.0 - off * 0.5, 14.0 + off * 0.5),
                0.0,
                Color32::from_rgb(0xe8, 0xe8, 0xe8),
            );
        }
        Icon::Copy => {
            p.rect_filled(rect(5.0, 1.0, 14.0, 11.0), 1.0, Color32::from_rgb(0x90, 0x90, 0x90));
            p.rect_filled(rect(2.0, 5.0, 11.0, 15.0), 1.0, grey);
        }
        Icon::Open | Icon::FolderGear => {
            let c = Color32::from_rgb(0xe0, 0xb8, 0x50);
            p.rect_filled(rect(1.0, 3.0, 7.0, 6.0), 1.0, c);
            p.rect_filled(rect(1.0, 5.0, 13.0, 14.0), 1.0, Color32::from_rgb(0xc8, 0x98, 0x38));
            p.add(Shape::convex_polygon(
                vec![at(3.0, 8.0), at(16.0, 8.0), at(13.0, 14.0), at(1.0, 14.0)],
                c,
                Stroke::NONE,
            ));
            if icon == Icon::FolderGear {
                p.circle_filled(at(12.0, 12.0), 3.5 * s, grey);
                p.circle_filled(at(12.0, 12.0), 1.4 * s, dark);
            }
        }
        Icon::Gear => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::PI / 4.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([at(8.0, 8.0) + d * 3.0 * s, at(8.0, 8.0) + d * 7.0 * s], Stroke::new(2.2 * s, grey));
            }
            p.circle_filled(at(8.0, 8.0), 4.5 * s, grey);
            p.circle_filled(at(8.0, 8.0), 2.0 * s, pal::TITLE);
        }
        Icon::Undo | Icon::Redo => {
            let flip = if icon == Icon::Redo { -1.0 } else { 1.0 };
            let cx = 8.0;
            let pt = |x: f32, y: f32| at(cx + (x - cx) * flip, y);
            let mut pts = vec![];
            for i in 0..=10 {
                let a = std::f32::consts::PI * (1.1 + 0.9 * i as f32 / 10.0);
                pts.push(pt(9.0 + 5.0 * a.cos(), 10.0 + 5.0 * a.sin()));
            }
            p.add(Shape::line(pts, Stroke::new(1.6 * s, grey)));
            p.add(Shape::convex_polygon(vec![pt(1.5, 7.0), pt(6.5, 8.5), pt(3.0, 12.0)], grey, Stroke::NONE));
        }
        Icon::Search => {
            p.circle_stroke(at(7.0, 7.0), 4.0 * s, Stroke::new(1.5 * s, grey));
            line((10.0, 10.0), (14.0, 14.0), grey, 1.8 * s);
        }
        Icon::Eye => {
            let mut pts = vec![];
            for i in 0..=12 {
                let t = i as f32 / 12.0;
                pts.push(at(2.0 + 12.0 * t, 8.0 - 4.5 * (t * std::f32::consts::PI).sin()));
            }
            for i in 0..=12 {
                let t = 1.0 - i as f32 / 12.0;
                pts.push(at(2.0 + 12.0 * t, 8.0 + 4.5 * (t * std::f32::consts::PI).sin()));
            }
            p.add(Shape::closed_line(pts, Stroke::new(1.2 * s, grey)));
            p.circle_filled(at(8.0, 8.0), 2.2 * s, grey);
        }
        Icon::Pin => {
            p.rect_filled(rect(5.0, 2.0, 11.0, 8.0), 0.0, grey);
            line((3.0, 8.5), (13.0, 8.5), grey, 1.4 * s);
            line((8.0, 8.5), (8.0, 14.0), grey, 1.4 * s);
        }
        Icon::Close => {
            line((4.0, 4.0), (12.0, 12.0), grey, 1.5 * s);
            line((12.0, 4.0), (4.0, 12.0), grey, 1.5 * s);
        }
        Icon::Down => {
            p.add(Shape::convex_polygon(vec![at(4.0, 6.0), at(12.0, 6.0), at(8.0, 11.0)], grey, Stroke::NONE));
        }
        Icon::Home => {
            p.add(Shape::convex_polygon(vec![at(8.0, 2.0), at(15.0, 8.5), at(1.0, 8.5)], grey, Stroke::NONE));
            p.rect_filled(rect(3.5, 8.0, 12.5, 14.0), 0.0, grey);
            p.rect_filled(rect(6.5, 10.0, 9.5, 14.0), 0.0, pal::TITLE);
        }
        Icon::Check => {
            p.add(Shape::line(
                vec![at(3.0, 8.5), at(6.5, 12.0), at(13.0, 4.0)],
                Stroke::new(1.8 * s, Color32::from_rgb(0x3c, 0xc0, 0x5a)),
            ));
        }
        _ => {}
    }
}

/// Small "MCP" chip with a status dot, shown in the menu bar.
pub fn mcp_chip(ui: &mut Ui, running: bool, clients: usize) -> Response {
    let text = if clients > 0 { format!("MCP · {clients}") } else { "MCP".to_string() };
    let font = FontId::proportional(12.0);
    let tw = ui.painter().layout_no_wrap(text.clone(), font.clone(), Color32::WHITE).size().x;
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 26.0, 20.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() {
        Color32::from_rgb(0x4a, 0x4a, 0x4a)
    } else {
        Color32::from_rgb(0x3a, 0x3a, 0x3a)
    };
    p.rect_filled(rect, 3.0, fill);
    p.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(0x55, 0x55, 0x55)), StrokeKind::Inside);
    let dot = if running {
        Color32::from_rgb(0x3c, 0xc0, 0x5a)
    } else {
        Color32::from_rgb(0x80, 0x80, 0x80)
    };
    p.circle_filled(pos2(rect.min.x + 10.0, rect.center().y), 3.5, dot);
    p.text(pos2(rect.min.x + 18.0, rect.center().y), Align2::LEFT_CENTER, text, font, pal::TEXT);
    let tip = if running {
        format!("AI assistant connection (MCP) is on. {clients} request(s) in the last minute. Click for details.")
    } else {
        "AI assistant connection (MCP) is off. Click to turn it on.".to_string()
    };
    resp.on_hover_text(tip)
}

pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(0x46, 0x46, 0x46));
    }
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon);
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// Like `icon_button`, but greyed out and not clickable when `enabled` is false.
pub fn icon_button_enabled(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool) -> Response {
    if enabled {
        return icon_button(ui, icon, tip);
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::hover());
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_opacity(0.35);
        paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon);
    });
    resp.on_hover_text(tip)
}

// ---------------------------------------------------------------- panels

#[derive(PartialEq)]
pub enum HeaderAction {
    None,
    ExpandAll,
    CollapseAll,
}

/// Title box of a docked panel: light outline, rounded corners, a grey a little lighter than the
/// section background, the same focused or not. `tree_tools` adds Expand All / Collapse All icons.
pub fn panel_header(ui: &mut Ui, title: &str, tree_tools: bool) -> HeaderAction {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    ui.painter()
        .rect(rect, 4.0, pal::PANEL_TITLE, Stroke::new(1.0_f32, pal::PANEL_LINE), StrokeKind::Inside);
    ui.painter()
        .text(rect.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, title, bold(14.0), Color32::WHITE);
    let mut action = HeaderAction::None;
    let mut x = rect.right() - 24.0;
    if tree_tools {
        // double chevrons: down = expand all, up = collapse all
        for (expand, tip) in [(false, "Collapse All"), (true, "Expand All")] {
            let r = Rect::from_center_size(pos2(x + 8.0, rect.center().y), vec2(16.0, 16.0));
            let resp = ui.interact(r, ui.id().with(("hdr_tree", expand)), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r.expand(2.0), 2.0, Color32::from_white_alpha(30));
            }
            let col = Color32::from_rgb(0xc8, 0xc8, 0xc8);
            let st = Stroke::new(1.4_f32, col);
            let c = r.center();
            let d = if expand { 1.0 } else { -1.0 };
            for dy in [-3.5_f32, 2.5] {
                let y = c.y + dy;
                ui.painter().line_segment([pos2(c.x - 4.0, y - 1.5 * d), pos2(c.x, y + 1.5 * d)], st);
                ui.painter().line_segment([pos2(c.x, y + 1.5 * d), pos2(c.x + 4.0, y - 1.5 * d)], st);
            }
            if resp.on_hover_text(tip).clicked() {
                action = if expand { HeaderAction::ExpandAll } else { HeaderAction::CollapseAll };
            }
            x -= 20.0;
        }
    }
    action
}

/// One row of a tree. Returns the row response and whether the expand arrow was clicked.
pub fn tree_row(ui: &mut Ui, depth: usize, expanded: Option<bool>, icon: Option<Icon>, text: &str, is_bold: bool, selected: bool) -> (Response, bool) {
    let h = 20.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 0.0, pal::SEL);
        p.rect_stroke(rect.shrink(0.5), 0.0, Stroke::new(1.0_f32, pal::ACCENT), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(rect, 0.0, pal::HOVER);
    }
    let x0 = rect.min.x + 4.0 + depth as f32 * 14.0;
    let cy = rect.center().y;
    let mut toggled = false;
    if let Some(open) = expanded {
        let c = pos2(x0 + 5.0, cy);
        let col = Color32::from_rgb(0xc8, 0xc8, 0xc8);
        if open {
            p.add(Shape::convex_polygon(
                vec![c + vec2(3.0, -3.0), c + vec2(3.0, 3.0), c + vec2(-3.0, 3.0)],
                col,
                Stroke::NONE,
            ));
        } else {
            p.add(Shape::convex_polygon(
                vec![c + vec2(-2.0, -4.0), c + vec2(2.5, 0.0), c + vec2(-2.0, 4.0)],
                col,
                Stroke::NONE,
            ));
        }
        let hot = Rect::from_center_size(c, vec2(14.0, h));
        if resp.clicked() && resp.interact_pointer_pos().is_some_and(|p| hot.contains(p)) {
            toggled = true;
        }
        if resp.double_clicked() {
            toggled = true;
        }
    }
    let mut tx = x0 + 13.0;
    if let Some(icon) = icon {
        paint_icon(p, Rect::from_min_size(pos2(tx, cy - 8.0), vec2(16.0, 16.0)), icon);
        tx += 20.0;
    }
    let font = if is_bold { bold(13.0) } else { FontId::proportional(13.0) };
    p.text(pos2(tx, cy), Align2::LEFT_CENTER, text, font, pal::TEXT);
    (resp, toggled)
}

/// Search box with a magnifier icon.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let width = ui.available_width();
    let inner = egui::Frame::default()
        .fill(pal::FIELD)
        .stroke(Stroke::new(1.0_f32, pal::BORDER))
        .corner_radius(2)
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.set_width(width - 14.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint_icon(ui.painter(), r, Icon::Search);
                ui.add(egui::TextEdit::singleline(text).frame(false).hint_text(hint).desired_width(f32::INFINITY))
            })
            .inner
        });
    inner.inner
}

/// Blue segmented control ("mm | mils"). Returns true when the choice changed.
pub fn segmented(ui: &mut Ui, options: &[&str], current: &mut usize) -> bool {
    // Never wider than what is visible: inside a scroll area the layout can be wider than the viewport.
    let visible = (ui.clip_rect().max.x - ui.cursor().min.x).max(0.0);
    let width = ui.available_width().min(visible);
    let w = width / options.len() as f32;
    let base = ui.next_auto_id();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    let mut changed = false;
    // One label size for all segments: the largest that fits the narrowest-fitting label.
    let font = seg_font(ui, options, w - 6.0);
    for (i, opt) in options.iter().enumerate() {
        let r = Rect::from_min_size(rect.min + vec2(w * i as f32, 0.0), vec2(w, 24.0)).shrink2(vec2(0.5, 0.0));
        let resp = ui.interact(r, base.with(("seg", i)), Sense::click());
        let on = *current == i;
        let fill = if on {
            pal::ACCENT
        } else if resp.hovered() {
            Color32::from_rgb(0x46, 0x46, 0x46)
        } else {
            pal::BUTTON
        };
        ui.painter().rect_filled(r, 0.0, fill);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *opt, font.clone(), Color32::WHITE);
        if resp.clicked() && !on {
            *current = i;
            changed = true;
        }
    }
    changed
}

/// The label font of a segmented control: 13 px, smaller (down to 9 px) until every label fits `max_w`.
fn seg_font(ui: &Ui, labels: &[&str], max_w: f32) -> FontId {
    let fits = |size: f32| {
        labels
            .iter()
            .all(|t| ui.painter().layout_no_wrap(t.to_string(), FontId::proportional(size), Color32::WHITE).size().x <= max_w)
    };
    let mut size = 13.0_f32;
    while size > 9.0 && !fits(size) {
        size -= 0.5;
    }
    FontId::proportional(size)
}

/// Blue toggle chip used by the selection filter.
pub fn chip(ui: &mut Ui, text: &str, on: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.0), Color32::WHITE);
    let size = galley.size() + vec2(18.0, 10.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if on { pal::ACCENT } else { pal::BUTTON };
    let fill = if resp.hovered() { fill.gamma_multiply(1.2) } else { fill };
    ui.painter().rect_filled(rect, 2.0, fill);
    if on {
        ui.painter()
            .rect_stroke(rect, 2.0, Stroke::new(1.0_f32, Color32::from_rgb(0x6a, 0x9c, 0xe0)), StrokeKind::Inside);
    }
    let col = if on { Color32::WHITE } else { pal::WEAK };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), col);
    resp
}

/// Width of the label column of a property row (right-aligned, the text is cut with "…" when longer).
pub const FORM_LABEL_W: f32 = 120.0;
/// Width of the value column of a property row: every field, combo and text box fits in it.
pub const FORM_VALUE_W: f32 = 180.0;
/// Space between the label column and the value column.
pub const FORM_GAP: f32 = 8.0;
/// Height of a property row.
pub const FORM_ROW_H: f32 = 24.0;

/// The width of the whole property grid: label column, gap and value column.
pub fn form_width() -> f32 {
    FORM_LABEL_W + FORM_GAP + FORM_VALUE_W
}

/// The space left of the property grid that centres it in `ui` (0 when the panel is narrower than the grid).
pub fn form_margin(ui: &Ui) -> f32 {
    let spare = ui.available_width() - form_width();
    if spare.is_finite() {
        (spare / 2.0).max(0.0)
    } else {
        0.0
    }
}

/// Collapsible section title ("◢ General"), at the left edge of the panel however wide it is (the property grid
/// below it is centred).
pub fn section(ui: &mut Ui, title: &str, open: &mut bool) {
    let resp = ui
        .horizontal(|ui| {
            let w = ui.available_width().max(0.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
            let c = pos2(rect.min.x + 6.0, rect.center().y);
            let col = Color32::from_rgb(0xc8, 0xc8, 0xc8);
            if *open {
                ui.painter().add(Shape::convex_polygon(
                    vec![c + vec2(3.0, -3.0), c + vec2(3.0, 3.0), c + vec2(-3.0, 3.0)],
                    col,
                    Stroke::NONE,
                ));
            } else {
                ui.painter().add(Shape::convex_polygon(
                    vec![c + vec2(-2.0, -4.0), c + vec2(2.5, 0.0), c + vec2(-2.0, 4.0)],
                    col,
                    Stroke::NONE,
                ));
            }
            ui.painter()
                .text(rect.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, title, bold(13.0), Color32::WHITE);
            resp
        })
        .inner;
    if resp.clicked() {
        *open = !*open;
    }
}

/// Allocates a full-width row `size.y` high and returns a `size` rect centred in it: thumbnails and previews of a
/// form sit in the middle of the panel whatever its width.
pub fn centered_rect(ui: &mut Ui, size: Vec2) -> Rect {
    let w = ui.available_width();
    let w = if w.is_finite() { w.max(size.x) } else { size.x };
    let (row, _) = ui.allocate_exact_size(vec2(w, size.y), Sense::hover());
    Rect::from_center_size(row.center(), size)
}

/// A title over a table or block inside a section ("Grids", "Guides"): at the left edge, bold, a little smaller
/// than a section title.
pub fn sub_title(ui: &mut Ui, title: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(egui::RichText::new(title).font(bold(12.5)).color(pal::TEXT));
    });
    ui.add_space(2.0);
}

/// Runs `add` in the property grid's width, centred like a `prop_row`: the tables and other blocks of a board form
/// line up with the rows, and a block wider than the grid does not push the rows below it.
pub fn in_form<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = form_margin(ui);
    ui.horizontal(|ui| {
        let spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(margin);
        ui.allocate_ui_with_layout(vec2(form_width(), 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(form_width());
            ui.spacing_mut().item_spacing = spacing;
            add(ui)
        })
        .inner
    })
    .inner
}

/// Egui temp-memory keys: the section states saved in the preferences (seeded every frame) and the states
/// changed this session (queued for the preferences).
const SECTIONS_SEED: &str = "ui_kit_sections_seed";
const SECTIONS_QUEUE: &str = "ui_kit_sections_queue";

/// Open states of the sections by key ("Via › Via Stack"): true = open. Saved in `Prefs::section_open`.
pub type SectionMap = std::collections::HashMap<String, bool>;

/// Gives the sections the open states saved in the preferences. The app calls it every frame before drawing.
pub fn seed_section_states(ctx: &egui::Context, saved: &SectionMap) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(SECTIONS_SEED), saved.clone()));
}

/// The section states changed since the last call (the app stores them in `Prefs::section_open`).
pub fn take_section_states(ctx: &egui::Context) -> SectionMap {
    ctx.data_mut(|d| d.remove_temp::<SectionMap>(egui::Id::new(SECTIONS_QUEUE))).unwrap_or_default()
}

/// A section whose open state is remembered per object kind: `key` names it ("Via › Via Stack"), `title` is shown.
/// Open by default. The state lives in egui memory, starts from the saved preferences, and is queued for them
/// when the section is opened or shut. Returns true when open.
pub fn section_mem(ui: &mut Ui, key: &str, title: &str) -> bool {
    let id = egui::Id::new(("ui_kit_section", key));
    let mut open = ui
        .data(|d| d.get_temp::<bool>(id))
        .or_else(|| {
            ui.data(|d| d.get_temp::<SectionMap>(egui::Id::new(SECTIONS_SEED)))
                .and_then(|m| m.get(key).copied())
        })
        .unwrap_or(true);
    let before = open;
    section(ui, title, &mut open);
    ui.data_mut(|d| d.insert_temp(id, open));
    if open != before {
        ui.data_mut(|d| {
            let mut queue: SectionMap = d.get_temp(egui::Id::new(SECTIONS_QUEUE)).unwrap_or_default();
            queue.insert(key.to_string(), open);
            d.insert_temp(egui::Id::new(SECTIONS_QUEUE), queue);
        });
    }
    open
}

/// A property row: the label right-aligned in a 120 px column, then the widget in a 180 px column; the grid is
/// centred in the panel. A label too long for its column is cut with "…" and shows in full on hover.
pub fn prop_row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = form_margin(ui);
    ui.horizontal(|ui| {
        // The parts are placed to the pixel: no default spacing between them (it would widen the row past the grid).
        let spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(margin);
        let (r, resp) = ui.allocate_exact_size(vec2(FORM_LABEL_W, FORM_ROW_H), Sense::hover());
        let font = FontId::proportional(13.0);
        let full = ui.fonts(|f| f.layout_no_wrap(label.to_string(), font.clone(), pal::TEXT));
        let cut = full.size().x > FORM_LABEL_W;
        let shown = if cut {
            let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), font, pal::TEXT);
            job.wrap = egui::text::TextWrapping::truncate_at_width(FORM_LABEL_W);
            ui.fonts(|f| f.layout_job(job))
        } else {
            full
        };
        let pos = pos2(r.right() - shown.size().x, r.center().y - shown.size().y / 2.0);
        ui.painter().galley(pos, shown, pal::TEXT);
        if cut {
            resp.on_hover_text(label);
        }
        ui.add_space(FORM_GAP);
        let cell = ui.allocate_ui_with_layout(vec2(FORM_VALUE_W, FORM_ROW_H), Layout::left_to_right(Align::Center), |ui| {
            ui.set_max_width(FORM_VALUE_W);
            ui.spacing_mut().item_spacing = spacing;
            add(ui)
        });
        #[cfg(test)]
        test_record(ui, "prop_rows", (label.to_string(), cell.response.rect));
        cell.inner
    })
    .inner
}

/// Bottom tab strip of a dock ("Properties | Messages | View Configuration").
pub fn dock_tabs(ui: &mut Ui, names: &[&str], current: &mut usize) -> Vec<Response> {
    let mut out = vec![];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        for (i, n) in names.iter().enumerate() {
            let on = *current == i;
            let galley = ui.painter().layout_no_wrap(n.to_string(), FontId::proportional(13.0), Color32::WHITE);
            let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(12.0, 6.0), Sense::click());
            let fill = if on {
                pal::TAB
            } else if resp.hovered() {
                pal::HOVER
            } else {
                pal::BG
            };
            ui.painter().rect_filled(rect, 0.0, fill);
            let col = if on { Color32::WHITE } else { pal::WEAK };
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, *n, FontId::proportional(13.0), col);
            if resp.clicked() {
                *current = i;
            }
            out.push(resp);
        }
    });
    out
}

/// The 3 x 3 anchor of a text (the square that is the origin on its box): the origin point stays where
/// it is and the box hangs around it. The chosen square is filled; a click picks another. True when it changed.
pub fn anchor_grid(ui: &mut Ui, align: &mut crate::model::TbAlign, valign: &mut crate::model::TbVAlign) -> bool {
    use crate::model::{TbAlign, TbVAlign};
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
        for v in [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom] {
            ui.horizontal(|ui| {
                for h in [TbAlign::Left, TbAlign::Center, TbAlign::Right] {
                    let on = *align == h && *valign == v;
                    let (r, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
                    let fill = if on { pal::ACCENT } else { Color32::from_rgb(0x36, 0x36, 0x36) };
                    let edge = if resp.hovered() { pal::WEAK } else { pal::PANEL_LINE };
                    ui.painter().rect(r, 2.0, fill, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
                    if resp.on_hover_text(anchor_name(v, h)).clicked() && !on {
                        *align = h;
                        *valign = v;
                        changed = true;
                    }
                }
            });
        }
    });
    changed
}

/// `anchor_grid` for a box anchor (`model::Anchor`: the nine points of a bounding box, as a pad's anchor or the point
/// a stitching pattern starts from). Greyed and inert when `enabled` is false. True when it changed.
pub fn anchor9_grid(ui: &mut Ui, enabled: bool, at: &mut crate::model::Anchor) -> bool {
    use crate::model::{Anchor, TbAlign, TbVAlign};
    let u = at.unit();
    let pick = |k: f64| {
        if k < 0.0 {
            0
        } else if k > 0.0 {
            2
        } else {
            1
        }
    };
    let (mut h, mut v) = (
        [TbAlign::Left, TbAlign::Center, TbAlign::Right][pick(u[0])],
        [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom][pick(u[1])],
    );
    let changed = ui.add_enabled_ui(enabled, |ui| anchor_grid(ui, &mut h, &mut v)).inner;
    if changed {
        let col = match h {
            TbAlign::Left => 0,
            TbAlign::Center => 1,
            TbAlign::Right => 2,
        };
        let row = match v {
            TbVAlign::Top => 0,
            TbVAlign::Middle => 1,
            TbVAlign::Bottom => 2,
        };
        *at = Anchor::from_cell(col, row);
    }
    changed
}

/// A 3 x 3 grid of the nine points of a sheet (`GridOrigin`): top row left to right, then the middle and bottom
/// rows. The chosen point is filled; a click picks another. True when it changed.
pub fn origin_grid(ui: &mut Ui, at: &mut crate::model::GridOrigin) -> bool {
    use crate::model::GridOrigin;
    let mut changed = false;
    // The grid stands in the middle of the width it is given (a Reset button may follow it on the right).
    let (cell, gap) = (14.0, 3.0);
    let pad = ((ui.available_width() - (3.0 * cell + 2.0 * gap)) / 2.0).max(0.0);
    ui.add_space(pad);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        for row in GridOrigin::ALL.chunks(3) {
            ui.horizontal(|ui| {
                for &g in row {
                    let on = *at == g;
                    let (r, resp) = ui.allocate_exact_size(vec2(cell, cell), Sense::click());
                    let fill = if on { pal::ACCENT } else { Color32::from_rgb(0x36, 0x36, 0x36) };
                    let edge = if resp.hovered() { pal::WEAK } else { pal::PANEL_LINE };
                    ui.painter().rect(r, 2.0, fill, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
                    if resp.on_hover_text(origin_name(g)).clicked() && !on {
                        *at = g;
                        changed = true;
                    }
                }
            });
        }
    });
    changed
}

/// "1 U =": the size of one schematic unit, shown in the document's unit `lu` (mm or in; `unit_mm` holds mm).
/// The unit is the document's Units setting, so there is no toggle here. True when the size changed.
pub fn unit_size_row(ui: &mut Ui, lu: crate::sheet::LenUnit, unit_mm: &mut f32) -> bool {
    let mut shown = lu.mm_to_shown(*unit_mm);
    let (lo, hi) = (lu.mm_to_shown(0.01) as f64, lu.mm_to_shown(1000.0) as f64);
    let speed = match lu {
        crate::sheet::LenUnit::Mm => 0.01,
        crate::sheet::LenUnit::Inch => 0.001,
    };
    let mut changed = false;
    if ui
        .add(egui::DragValue::new(&mut shown).range(lo..=hi).speed(speed).max_decimals(4).suffix(lu.suffix()))
        .changed()
    {
        *unit_mm = lu.shown_to_mm(shown);
        changed = true;
    }
    changed
}

/// A 2 x 2 grid of corner buttons (top left, top right, bottom left, bottom right) for a block's corner; the chosen
/// one is lit. `salt` keys the grid. True when the choice changed.
pub fn corner_grid(ui: &mut Ui, salt: impl std::hash::Hash, at: &mut crate::model::TbAnchor) -> bool {
    use crate::model::TbAnchor;
    let mut changed = false;
    // The grid (two 150 wide buttons and their 6 gap) stands in the middle of the width it is given.
    let pad = ((ui.available_width() - (2.0 * 150.0 + 6.0)) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        egui::Grid::new(salt).num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
            for a in TbAnchor::ALL {
                if ui.add(egui::Button::new(a.label()).selected(*at == a).min_size(vec2(150.0, 22.0))).clicked() && *at != a {
                    *at = a;
                    changed = true;
                }
                if matches!(a, TbAnchor::TopRight | TbAnchor::BottomRight) {
                    ui.end_row();
                }
            }
        });
    });
    changed
}

/// The name of a grid origin point, for its tooltip.
pub fn origin_name(g: crate::model::GridOrigin) -> &'static str {
    use crate::model::GridOrigin::*;
    match g {
        TopLeft => "Top left",
        TopCenter => "Top centre",
        TopRight => "Top right",
        CenterLeft => "Centre left",
        Center => "Centre of the sheet",
        CenterRight => "Centre right",
        BottomLeft => "Bottom left",
        BottomCenter => "Bottom centre",
        BottomRight => "Bottom right",
    }
}

/// The name of an anchor square, for its tooltip.
pub fn anchor_name(v: crate::model::TbVAlign, h: crate::model::TbAlign) -> &'static str {
    use crate::model::{TbAlign, TbVAlign};
    match (v, h) {
        (TbVAlign::Top, TbAlign::Left) => "Top left",
        (TbVAlign::Top, TbAlign::Center) => "Top centre",
        (TbVAlign::Top, TbAlign::Right) => "Top right",
        (TbVAlign::Middle, TbAlign::Left) => "Middle left",
        (TbVAlign::Middle, TbAlign::Center) => "Middle centre",
        (TbVAlign::Middle, TbAlign::Right) => "Middle right",
        (TbVAlign::Bottom, TbAlign::Left) => "Bottom left",
        (TbVAlign::Bottom, TbAlign::Center) => "Bottom centre",
        (TbVAlign::Bottom, TbAlign::Right) => "Bottom right",
    }
}

/// Side of a colour choice (the square in a Properties row), in points.
pub const SWATCH: f32 = 16.0;

/// Paints a colour as a square with rounded corners (the radius is a quarter of the side, at most 4 pt), with a
/// 1 pt border that turns blue when `hot`. A translucent colour is shown over a checkerboard, so its alpha reads.
pub fn paint_swatch(p: &Painter, r: Rect, color: Color32, hot: bool) {
    let round = (r.width() * 0.25).min(4.0);
    if !color.is_opaque() {
        let cell = r.width() / 4.0;
        let light = Color32::from_gray(0xc8);
        let dark = Color32::from_gray(0x80);
        let clip = p.with_clip_rect(r);
        clip.rect_filled(r, round, light);
        for i in 0..4 {
            for j in 0..4 {
                if (i + j) % 2 == 1 {
                    let c = r.min + vec2(i as f32 * cell, j as f32 * cell);
                    clip.rect_filled(Rect::from_min_size(c, vec2(cell, cell)), 0.0, dark);
                }
            }
        }
    }
    p.rect_filled(r, round, color);
    let border = if hot { pal::ACCENT } else { Color32::from_rgb(0x70, 0x70, 0x70) };
    p.rect_stroke(r, round, Stroke::new(1.0_f32, border), StrokeKind::Inside);
}

/// A colour shown as a square swatch, not editable (the legend of a list or a disabled field).
pub fn colour_swatch(ui: &mut Ui, color: Color32, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(r) {
        paint_swatch(ui.painter(), r, color, resp.hovered());
    }
    resp
}

/// The colour choice: a rounded square swatch that opens egui's colour picker in a popup when clicked. Returns true
/// when the user changed the colour. `alpha` is the picker's alpha control (`Alpha::Opaque` for no alpha).
pub fn colour_pick(ui: &mut Ui, color: &mut Color32, alpha: egui::color_picker::Alpha) -> bool {
    let popup_id = ui.auto_id_with("colour_pick");
    let (r, resp) = ui.allocate_exact_size(vec2(SWATCH, SWATCH), Sense::click());
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    if ui.is_rect_visible(r) {
        paint_swatch(ui.painter(), r, *color, resp.hovered() || open);
    }
    let resp = resp.on_hover_text("Click to change the colour");
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let mut changed = false;
    if ui.memory(|m| m.is_popup_open(popup_id)) {
        let area = egui::Area::new(popup_id)
            .kind(egui::UiKind::Picker)
            .order(egui::Order::Foreground)
            .fixed_pos(r.left_bottom() + vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                ui.spacing_mut().slider_width = 275.0;
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    let mut tmp = *color;
                    // The picker reports a change only when the user moved it, so the colour is not rewritten by rounding.
                    if egui::color_picker::color_picker_color32(ui, &mut tmp, alpha) {
                        *color = tmp;
                        changed = true;
                    }
                });
            })
            .response;
        if !resp.clicked() && (ui.input(|i| i.key_pressed(egui::Key::Escape)) || area.clicked_elsewhere()) {
            ui.memory_mut(|m| m.close_popup());
        }
    }
    changed
}

/// The colour choice for an opaque `[u8; 3]` colour (the drawings and the view template). True when changed.
pub fn colour_pick_rgb(ui: &mut Ui, c: &mut [u8; 3]) -> bool {
    let mut col = rgb_colour(*c);
    if colour_pick(ui, &mut col, egui::color_picker::Alpha::Opaque) {
        *c = rgb_array(col);
        true
    } else {
        false
    }
}

/// The colour choice for an `[u8; 4]` colour with unmultiplied alpha (the schematic's style colours). True when changed.
pub fn colour_pick_rgba(ui: &mut Ui, c: &mut [u8; 4], alpha: egui::color_picker::Alpha) -> bool {
    let mut col = rgba_colour(*c);
    if colour_pick(ui, &mut col, alpha) {
        *c = rgba_array(col);
        true
    } else {
        false
    }
}

/// An opaque colour from `[r, g, b]`.
pub fn rgb_colour(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// The `[r, g, b]` of an opaque colour.
pub fn rgb_array(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// A colour from `[r, g, b, a]` with unmultiplied alpha.
pub fn rgba_colour(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// The `[r, g, b, a]` (unmultiplied alpha) of a colour.
pub fn rgba_array(c: Color32) -> [u8; 4] {
    c.to_srgba_unmultiplied()
}

// ------------------------------------------------------------ eye and padlock toggles

/// The size of the eye and padlock toggles (`eye_toggle`, `lock_toggle`).
pub const TOGGLE_SIZE: f32 = 18.0;

/// The visibility toggle of every panel (Properties next to Designator / Comment, layer and object lists): an
/// open eye when `on`, a dimmed and crossed-out one when off. A click flips `on`; true when it did.
pub fn eye_toggle(ui: &mut Ui, on: &mut bool) -> bool {
    let (r, resp) = toggle_cell(ui, "eye");
    paint_eye_toggle(ui.painter(), r, Some(*on), resp.hovered());
    if resp.on_hover_text(if *on { "Shown" } else { "Hidden" }).clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// The eye over a flag several objects share: as `eye_toggle`, half dimmed when they differ (`None`). Some(new
/// value) when clicked: the other value, or shown (true) for a mixed one.
pub fn eye_toggle_mixed(ui: &mut Ui, state: Option<bool>) -> Option<bool> {
    let (r, resp) = toggle_cell(ui, "eye");
    paint_eye_toggle(ui.painter(), r, state, resp.hovered());
    let tip = match state {
        Some(true) => "Shown",
        Some(false) => "Hidden",
        None => "Mixed: click to show on all",
    };
    resp.on_hover_text(tip).clicked().then(|| state != Some(true))
}

/// The lock toggle of every Properties panel: a closed padlock in light grey when `locked`, an open one in a
/// darker grey when not. A click flips `locked`; true when it did.
pub fn lock_toggle(ui: &mut Ui, locked: &mut bool) -> bool {
    if let Some(v) = lock_toggle_mixed(ui, Some(*locked)) {
        *locked = v;
        return true;
    }
    false
}

/// The padlock over several objects: as `lock_toggle`; when they differ (`None`) a half-tone closed padlock with
/// a "—" after it. Some(new value) when clicked: the other value, or locked (true) for a mixed one.
pub fn lock_toggle_mixed(ui: &mut Ui, state: Option<bool>) -> Option<bool> {
    let (r, resp) = toggle_cell(ui, "lock");
    let hover = resp.hovered();
    if hover {
        ui.painter().rect_filled(r, 2.0, pal::HOVER);
    }
    let (closed, col) = match state {
        Some(true) => (true, if hover { Color32::WHITE } else { pal::TEXT }),
        Some(false) => (false, if hover { pal::TEXT } else { LOCK_OFF }),
        None => (true, if hover { pal::TEXT } else { LOCK_OFF }.gamma_multiply(0.55)),
    };
    paint_padlock(ui.painter(), r.shrink(1.0), closed, col);
    if state.is_none() {
        ui.add(egui::Label::new(RichText::new("\u{2014}").color(pal::WEAK)).selectable(false));
    }
    let tip = match state {
        Some(true) => "Locked",
        Some(false) => "Unlocked",
        None => "Mixed: click to lock all",
    };
    resp.on_hover_text(tip).clicked().then(|| state != Some(true))
}

/// The label of the lock row (`lock_row`, `lock_row_mixed`), and the word the Properties search matches it by.
pub const LOCK_LABEL: &str = "Lock";

/// The lock row of every Properties panel: "Lock" in the label column, then the padlock at the start of the value
/// column (its tooltip says Locked / Unlocked). True when it was clicked.
pub fn lock_row(ui: &mut Ui, locked: &mut bool) -> bool {
    prop_row(ui, LOCK_LABEL, |ui| lock_toggle(ui, locked))
}

/// `lock_row` over several objects (`lock_toggle_mixed`): "Lock", then the padlock (a half-tone one and "—" when
/// they differ). Some(new value) when clicked.
pub fn lock_row_mixed(ui: &mut Ui, state: Option<bool>) -> Option<bool> {
    prop_row(ui, LOCK_LABEL, |ui| lock_toggle_mixed(ui, state))
}

/// The darker grey of an open (unlocked) padlock.
const LOCK_OFF: Color32 = Color32::from_rgb(0x7a, 0x7a, 0x7a);

/// The cell of a toggle, clickable. Tests find the cells drawn in a pass with `toggle_rects`.
fn toggle_cell(ui: &mut Ui, kind: &'static str) -> (Rect, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(TOGGLE_SIZE, TOGGLE_SIZE), Sense::click());
    #[cfg(test)]
    test_record(ui, ("toggle_rects", kind), r);
    #[cfg(not(test))]
    let _ = kind;
    (r, resp)
}

/// Tests: keeps `v` in a list under `key` that starts afresh with each pass, so a test reads what the last pass
/// drew (`toggle_rects`, `prop_rows`, `mirror_rects`). Nothing outside tests.
#[cfg(test)]
pub(crate) fn test_record<T: Clone + Send + Sync + 'static>(ui: &Ui, key: impl std::hash::Hash, v: T) {
    let id = egui::Id::new(key);
    let pass = ui.ctx().cumulative_pass_nr();
    ui.ctx().data_mut(|d| {
        let e = d.get_temp_mut_or_default::<(u64, Vec<T>)>(id);
        if e.0 != pass {
            *e = (pass, vec![]);
        }
        e.1.push(v);
    });
}

/// Tests: the list `test_record` kept under `key` in the last pass.
#[cfg(test)]
pub fn test_records<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, key: impl std::hash::Hash) -> Vec<T> {
    ctx.data(|d| d.get_temp::<(u64, Vec<T>)>(egui::Id::new(key))).map(|e| e.1).unwrap_or_default()
}

/// The cells of the toggles of `kind` ("eye" or "lock") drawn in the last pass, in drawing order (tests).
#[cfg(test)]
pub fn toggle_rects(ctx: &egui::Context, kind: &str) -> Vec<Rect> {
    test_records(ctx, ("toggle_rects", kind))
}

/// The Properties rows (`prop_row`) drawn in the last pass: each label with the rect of its value cell (tests).
#[cfg(test)]
pub fn prop_rows(ctx: &egui::Context) -> Vec<(String, Rect)> {
    test_records(ctx, "prop_rows")
}

/// The labels of the Properties rows drawn in the last pass, in order (tests).
#[cfg(test)]
pub fn prop_labels(ctx: &egui::Context) -> Vec<String> {
    prop_rows(ctx).into_iter().map(|(l, _)| l).collect()
}

/// Paints the eye of `eye_toggle` in `r`: open (`Some(true)`), crossed out (`Some(false)`), half dimmed (`None`).
fn paint_eye_toggle(p: &Painter, r: Rect, state: Option<bool>, hover: bool) {
    let p = p.with_clip_rect(r.expand(1.0));
    if hover {
        p.rect_filled(r, 2.0, pal::HOVER);
    }
    paint_icon(&p, r.shrink(1.0), Icon::Eye);
    match state {
        Some(true) => {}
        Some(false) => {
            p.rect_filled(r, 0.0, pal::BG.gamma_multiply(0.75));
            p.line_segment(
                [r.left_bottom() + vec2(3.0, -3.0), r.right_top() + vec2(-3.0, 3.0)],
                Stroke::new(1.2_f32, pal::WEAK),
            );
        }
        None => {
            p.rect_filled(
                Rect::from_min_max(pos2(r.left(), r.center().y), r.right_bottom()),
                0.0,
                pal::BG.gamma_multiply(0.75),
            );
        }
    }
}

/// A padlock in `r` (a 16-unit square, as the `Icon`s): a body with a keyhole and a shackle over it, closed
/// (both legs in the body) or open (lifted, its right leg out of the body), in `col`.
pub fn paint_padlock(p: &Painter, r: Rect, closed: bool, col: Color32) {
    for s in padlock_shapes(r, closed, col) {
        p.add(s);
    }
}

/// The shapes of `paint_padlock`: the body, the keyhole, then the shackle (a line).
fn padlock_shapes(r: Rect, closed: bool, col: Color32) -> Vec<Shape> {
    let s = r.width() / 16.0;
    let at = |x: f32, y: f32| r.min + vec2(x, y) * s;
    let body = Rect::from_min_max(at(3.5, 7.5), at(12.5, 14.5));
    let hole = Color32::from_rgb(0x30, 0x30, 0x30);
    // The shackle: the left leg from the body up, a half circle, the right leg down (to the body when closed,
    // short of it when open: the shackle is lifted).
    let lift = if closed { 0.0 } else { 2.0 };
    let (cx, cy, rad) = (8.0, 5.0 - lift, 2.6);
    let mut pts = vec![at(cx - rad, 7.5), at(cx - rad, cy)];
    for i in 1..12 {
        let a = std::f32::consts::PI * (1.0 - i as f32 / 12.0);
        pts.push(at(cx + rad * a.cos(), cy - rad * a.sin()));
    }
    pts.push(at(cx + rad, cy));
    pts.push(at(cx + rad, if closed { 7.5 } else { 5.0 - lift + 1.6 }));
    vec![
        Shape::rect_filled(body, 1.5 * s, col),
        Shape::circle_filled(at(8.0, 10.5), 1.2 * s, hole),
        Shape::line(pts, Stroke::new(1.5 * s, col)),
    ]
}

// ------------------------------------------------------------ command dialog layout
//
// The style every command dialog (Tools / Place / Design dialogs with OK and Cancel) should use: a fixed-size window
// (`DlgWin::fixed`), its body in `two_columns` of equal width, the options in titled `group_box`es that fill their
// column's width, and the buttons in one bottom row (`dialog_buttons` + `dialog_right`) pinned to the bottom edge.

/// A framed group whose title sits on the frame's top edge (the reference groups its options so). The frame fills
/// the width it is given; `add` draws the content inside.
pub fn group_box<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(8.0);
    let top = ui.cursor().top();
    let out = egui::Frame::default()
        .stroke(Stroke::new(1.0_f32, pal::PANEL_LINE))
        .corner_radius(3.0)
        .inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 12,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
    let r = out.response.rect;
    let g = ui.fonts(|f| f.layout_no_wrap(title.to_string(), FontId::proportional(13.0), pal::TEXT));
    let at = egui::pos2(r.left() + 8.0, top - g.size().y / 2.0);
    let bg = egui::Rect::from_min_size(at - vec2(3.0, 0.0), g.size() + vec2(6.0, 0.0));
    ui.painter().rect_filled(bg, 0.0, ui.visuals().window_fill);
    ui.painter().galley(at, g, pal::TEXT);
    out.inner
}

/// The body of a command dialog in two columns of exactly equal width (the available width less `gap`, halved),
/// top-aligned; the content of each column fills its width. `column` draws column 0 (left), then column 1 (right).
pub fn two_columns(ui: &mut Ui, gap: f32, mut column: impl FnMut(&mut Ui, usize)) {
    let w = column_width(ui.available_width(), gap);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for k in 0..2 {
            if k == 1 {
                ui.add_space(gap);
            }
            ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.set_width(w);
                column(ui, k);
            });
        }
    });
}

/// Width of each of the two equal columns in `avail` with `gap` between them.
pub fn column_width(avail: f32, gap: f32) -> f32 {
    ((avail - gap) / 2.0).floor().max(40.0)
}

// ------------------------------------------------------------ dialog buttons

/// Temp-data flag set while a dialog fills its own window: the button row then sits at the
/// bottom of the window instead of right below the content.
pub fn dialog_pin_id() -> egui::Id {
    egui::Id::new("dialog_pin_buttons")
}

/// The bottom row of a dialog. `add` fills it left to right: put buttons that are not confirm
/// buttons first (for example "Set To Defaults"), then call [`dialog_right`] for the confirm buttons.
pub fn dialog_buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let pin = ui.ctx().data(|d| d.get_temp::<bool>(dialog_pin_id())).unwrap_or(false);
    let row_h = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    if pin {
        let rest = ui.available_height() - row_h - 2.0;
        ui.add_space(rest.max(6.0));
    } else {
        ui.add_space(8.0);
    }
    ui.horizontal(|ui| add(ui));
}

/// Confirm buttons at the right end of the row. They are added right to left: the first button
/// added is the rightmost one, so write them in reverse of the visible order.
pub fn dialog_right(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(4.0);
        add(ui)
    });
}

/// Only confirm buttons, bottom-right: `dialog_confirm(ui, |ui| { Cancel; OK })` shows "OK  Cancel".
pub fn dialog_confirm(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    dialog_buttons(ui, |ui| dialog_right(ui, add));
}

/// Buttons by label, in the visible left-to-right order (`&["OK", "Cancel", "Apply"]`), at the
/// bottom-right of the dialog. Returns the index of the label that was clicked.
pub fn dialog_labels(ui: &mut Ui, labels: &[&str]) -> Option<usize> {
    let all: Vec<(&str, bool)> = labels.iter().map(|l| (*l, true)).collect();
    dialog_labels_enabled(ui, &all)
}

/// As `dialog_labels`, with each button's enabled state: `(label, enabled)` pairs. A disabled button is drawn
/// greyed and gives no click.
pub fn dialog_labels_enabled(ui: &mut Ui, labels: &[(&str, bool)]) -> Option<usize> {
    let mut hit = None;
    let texts: Vec<&str> = labels.iter().map(|l| l.0).collect();
    let w = fit_btn_width(ui, &texts);
    dialog_confirm(ui, |ui| {
        for (i, (l, on)) in labels.iter().enumerate().rev() {
            if bordered_button_enabled(ui, *on, *l, w).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

// ---- Equal-width chip grid and bordered property tables ----

/// Width of one cell of a grid of `per_row` equal cells across `avail` px with `gap` px between them.
pub fn grid_cell_width(avail: f32, per_row: usize, gap: f32) -> f32 {
    let n = per_row.max(1) as f32;
    ((avail - gap * (n - 1.0)) / n).floor().max(20.0)
}

/// Height (px) of a chip of a chip grid, the space between two chips, and the least width of a chip: a row
/// holds as many chips as fit at that width (1 to 5, `chips_per_row`).
pub const CHIP_H: f32 = 24.0;
pub const CHIP_GAP: f32 = 4.0;
pub const CHIP_MIN_W: f32 = 64.0;

/// Chips per row of a chip grid `avail` px wide: as many chips of at least `min` px, with `gap` px between
/// them, as fit; from 1 to 5.
pub fn chips_per_row(avail: f32, min: f32, gap: f32) -> usize {
    ((avail + gap) / (min + gap)).floor().clamp(1.0, 5.0) as usize
}

/// Paints a chip's text centred in `rect` at the chip font size. A text too wide for one line is set on two
/// lines (split at the space nearest the middle) at a slightly smaller size; a text that still does not fit is
/// cut short with an ellipsis.
fn paint_chip_text(ui: &Ui, rect: Rect, text: &str, col: Color32) {
    let max_w = rect.width() - 6.0;
    let painter = ui.painter();
    let size = 12.0_f32;
    let shown_one = painter.layout_no_wrap(text.to_string(), FontId::proportional(size), col);
    if shown_one.size().x <= max_w {
        painter
            .with_clip_rect(rect)
            .text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(size), col);
        return;
    }
    let spaces: Vec<usize> = text.char_indices().filter(|(_, c)| *c == ' ').map(|(i, _)| i).collect();
    if let Some(&mid) = spaces.iter().min_by_key(|&&i| (i as i64 - text.len() as i64 / 2).abs()) {
        let (a, b) = (&text[..mid], text[mid + 1..].trim());
        let small = 10.5_f32;
        let fits = |s: &str| painter.layout_no_wrap(s.to_string(), FontId::proportional(small), col).size().x <= max_w;
        if fits(a) && fits(b) {
            let font = FontId::proportional(small);
            let c = rect.center();
            let painter = painter.with_clip_rect(rect);
            painter.text(c - vec2(0.0, small * 0.55), Align2::CENTER_CENTER, a, font.clone(), col);
            painter.text(c + vec2(0.0, small * 0.55), Align2::CENTER_CENTER, b, font, col);
            return;
        }
    }
    let mut shown = text.to_string();
    let mut galley = shown_one;
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while galley.size().x > max_w && n > 0 {
        n -= 1;
        shown = chars[..n].iter().collect::<String>() + "…";
        galley = painter.layout_no_wrap(shown.clone(), FontId::proportional(size), col);
    }
    painter
        .with_clip_rect(rect)
        .text(rect.center(), Align2::CENTER_CENTER, shown, FontId::proportional(size), col);
}

/// Paints one chip of a chip grid in `rect`: accent when on, grey when off, lighter under the pointer.
fn paint_chip(ui: &Ui, rect: Rect, text: &str, on: bool, hovered: bool) {
    let fill = if on { pal::ACCENT } else { pal::BUTTON };
    let fill = if hovered { fill.gamma_multiply(1.2) } else { fill };
    ui.painter().rect_filled(rect, 2.0, fill);
    if on {
        ui.painter()
            .rect_stroke(rect, 2.0, Stroke::new(1.0_f32, Color32::from_rgb(0x6a, 0x9c, 0xe0)), StrokeKind::Inside);
    }
    paint_chip_text(ui, rect, text, if on { Color32::WHITE } else { pal::WEAK });
}

/// Chips `(label, on)` in a grid filling the panel width. The row holds 1 to 5 chips, as many as fit at
/// `CHIP_MIN_W` (so the grid gets more columns when the panel is wider). Rows are `CHIP_H + CHIP_GAP` apart.
/// Returns the index of the chip clicked.
pub fn chip_grid(ui: &mut Ui, items: &[(&str, bool)]) -> Option<usize> {
    let avail = visible_width(ui);
    let per_row = chips_per_row(avail, CHIP_MIN_W, CHIP_GAP);
    let w = grid_cell_width(avail, per_row, CHIP_GAP);
    let rows = items.len().div_ceil(per_row);
    let height = rows as f32 * CHIP_H + rows.saturating_sub(1) as f32 * CHIP_GAP;
    let (grid, _) = ui.allocate_exact_size(vec2(avail, height), Sense::hover());
    let mut hit = None;
    for (i, (label, on)) in items.iter().enumerate() {
        let cell = vec2((i % per_row) as f32 * (w + CHIP_GAP), (i / per_row) as f32 * (CHIP_H + CHIP_GAP));
        let rect = Rect::from_min_size(grid.min + cell, vec2(w, CHIP_H));
        let resp = ui.interact(rect, ui.id().with(("chip_grid", i, *label)), Sense::click());
        paint_chip(ui, rect, label, *on, resp.hovered());
        if resp.clicked() {
            hit = Some(i);
        }
    }
    hit
}

/// Cell width and left offset (px) of `n` chips in one row centred in `avail` px: each chip is at most `CHIP_MIN_W * 1.75`
/// wide, and the row sits in the middle of the room.
pub fn centred_chip_row(avail: f32, n: usize) -> (f32, f32) {
    let n = n.max(1) as f32;
    let w = ((avail - CHIP_GAP * (n - 1.0)) / n).clamp(20.0, CHIP_MIN_W * 1.75);
    let total = n * w + CHIP_GAP * (n - 1.0);
    (w, ((avail - total) / 2.0).max(0.0))
}

/// Chips `(label, on)` in one row centred across the panel width (for a short list, such as Snap To). Returns the
/// index of the chip clicked.
pub fn chip_row_centred(ui: &mut Ui, items: &[(&str, bool)]) -> Option<usize> {
    let avail = visible_width(ui);
    let (w, lead) = centred_chip_row(avail, items.len());
    let (grid, _) = ui.allocate_exact_size(vec2(avail, CHIP_H), Sense::hover());
    let mut hit = None;
    for (i, (label, on)) in items.iter().enumerate() {
        let rect = Rect::from_min_size(grid.min + vec2(lead + i as f32 * (w + CHIP_GAP), 0.0), vec2(w, CHIP_H));
        let resp = ui.interact(rect, ui.id().with(("chip_row", i, *label)), Sense::click());
        paint_chip(ui, rect, label, *on, resp.hovered());
        if resp.clicked() {
            hit = Some(i);
        }
    }
    hit
}

// ---------------------------------------------------------------- round-ended strokes

/// One filled area of a stroke: its outer ring and its holes (rings of `[x, y]`, px).
pub(crate) type StrokeArea = (Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>);

/// Steps per half turn of a round cap or join, grown with the radius (px).
fn cap_steps(r: f64) -> usize {
    ((r.sqrt() * 3.0).ceil() as usize + 6).min(64)
}

/// Points of a circular arc from angle `a0` to `a1` (radians, inclusive, `steps` legs).
fn arc_ring(c: [f64; 2], r: f64, a0: f64, a1: f64, steps: usize) -> Vec<[f64; 2]> {
    (0..=steps)
        .map(|k| {
            let a = a0 + (a1 - a0) * k as f64 / steps as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// The stadium of a leg `a`-`b` of radius `r`: its two round caps and the sides between them. Clockwise, like
/// every ring this module makes, so the union treats them alike.
fn stadium_ring(a: [f64; 2], b: [f64; 2], r: f64, steps: usize) -> Vec<[f64; 2]> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    if dx.hypot(dy) < 1e-9 {
        let mut ring = arc_ring(a, r, 0.0, -TAU, steps * 2);
        ring.pop();
        return ring;
    }
    // Direction of the left-hand normal; the cap around `b` runs forward from it, the one around `a` back.
    let phi = dy.atan2(dx) + FRAC_PI_2;
    let mut ring = arc_ring(b, r, phi, phi - PI, steps);
    ring.extend(arc_ring(a, r, phi - PI, phi - TAU, steps));
    ring
}

/// Outline of a polyline stroked with round caps and round joins, radius `r` (px): the union of a stadium per
/// leg (a single disc for a one-point line). Each polygon is `(outer ring, holes)`. Every outline point lies at
/// distance `r` from the polyline.
pub(crate) fn stroke_outline_px(pts: &[[f64; 2]], r: f64) -> Vec<StrokeArea> {
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::core::overlay::Overlay;
    use i_overlay::core::overlay_rule::OverlayRule;
    use i_overlay::i_float::int::point::IntPoint;

    // The union runs on integers: 1/256 px.
    const SCALE: f64 = 256.0;
    if pts.is_empty() || r <= 0.0 {
        return vec![];
    }
    let steps = cap_steps(r);
    let rings: Vec<Vec<[f64; 2]>> = if pts.len() == 1 {
        vec![stadium_ring(pts[0], pts[0], r, steps)]
    } else {
        pts.windows(2).map(|w| stadium_ring(w[0], w[1], r, steps)).collect()
    };
    let subj: Vec<Vec<Vec<IntPoint<i64>>>> = rings
        .iter()
        .map(|ring| {
            vec![ring
                .iter()
                .map(|q| IntPoint::new((q[0] * SCALE).round() as i64, (q[1] * SCALE).round() as i64))
                .collect()]
        })
        .collect();
    let clip: Vec<Vec<Vec<IntPoint<i64>>>> = Vec::new();
    let unscale = |ring: Vec<IntPoint<i64>>| -> Vec<[f64; 2]> { ring.into_iter().map(|q| [q.x as f64 / SCALE, q.y as f64 / SCALE]).collect() };
    Overlay::from_subj_and_clip(&subj, &clip)
        .overlay(OverlayRule::Union, FillRule::NonZero)
        .into_iter()
        .filter_map(|shape| {
            let mut it = shape.into_iter();
            let outer = unscale(it.next()?);
            Some((outer, it.map(unscale).collect()))
        })
        .collect()
}

/// A stroke of `width_px` along `pts` with round caps and round joins, opaque or not.
///
/// Opaque colours: one flat-ended line per leg plus a disc of half the width at every vertex; the discs make the
/// round joins and the round ends. Translucent colours: the union outline (`stroke_outline_px`) filled as one mesh,
/// so the overlaps of the legs do not show as darker spots.
pub(crate) fn thick_polyline(p: &Painter, pts: &[Pos2], width_px: f32, col: Color32) {
    if pts.is_empty() || width_px <= 0.0 || col.a() == 0 {
        return;
    }
    let r = width_px / 2.0;
    if col.a() < 255 {
        let pf: Vec<[f64; 2]> = pts.iter().map(|q| [q.x as f64, q.y as f64]).collect();
        let mut mesh = egui::Mesh::default();
        for (outer, holes) in stroke_outline_px(&pf, r as f64) {
            for t in crate::mesh3d::build::triangulate_with_holes(&outer, &holes) {
                let base = mesh.vertices.len() as u32;
                for q in t {
                    mesh.colored_vertex(pos2(q[0] as f32, q[1] as f32), col);
                }
                mesh.add_triangle(base, base + 1, base + 2);
            }
        }
        if !mesh.indices.is_empty() {
            p.add(Shape::mesh(mesh));
        }
        return;
    }
    if pts.len() == 1 {
        p.circle_filled(pts[0], r, col);
        return;
    }
    for w in pts.windows(2) {
        p.line_segment([w[0], w[1]], Stroke::new(width_px, col));
    }
    for q in pts {
        p.circle_filled(*q, r, col);
    }
}

/// An arc about `centre` of radius `r` (px), from angle `a0` to `a1` (radians, the screen's y axis pointing down),
/// stroked like `thick_polyline`. Sampled about every 1.5 px of arc length.
pub(crate) fn thick_arc(p: &Painter, centre: Pos2, r: f32, a0: f32, a1: f32, width_px: f32, col: Color32) {
    let sweep = a1 - a0;
    let steps = ((sweep.abs() * r) / 1.5).ceil().clamp(2.0, 720.0) as usize;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|k| {
            let a = a0 + sweep * k as f32 / steps as f32;
            centre + vec2(r * a.cos(), r * a.sin())
        })
        .collect();
    thick_polyline(p, &pts, width_px, col);
}

#[cfg(test)]
mod round_stroke_tests {
    use super::stroke_outline_px;

    /// Distance from `q` to the polyline `pts`.
    fn dist_to_polyline(q: [f64; 2], pts: &[[f64; 2]]) -> f64 {
        pts.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (q[0] - a[0] - t * dx).hypot(q[1] - a[1] - t * dy)
            })
            .fold(f64::MAX, f64::min)
    }

    fn outline_of(pts: &[[f64; 2]], r: f64) -> Vec<[f64; 2]> {
        let polys = stroke_outline_px(pts, r);
        assert_eq!(polys.len(), 1, "one connected stroke, one outline");
        assert!(polys[0].1.is_empty(), "no holes");
        polys[0].0.clone()
    }

    #[test]
    fn two_segment_outline_is_at_half_width_from_the_polyline() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let r = 2.0;
        let outline = outline_of(&pts, r);
        assert!(outline.len() > 20);
        for q in &outline {
            let d = dist_to_polyline(*q, &pts);
            assert!((d - r).abs() < 0.02, "{q:?} is {d} from the polyline, want {r}");
        }
    }

    #[test]
    fn end_caps_are_round_with_radius_half_width() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let r = 2.0;
        let outline = outline_of(&pts, r);
        // Leftmost point is the start cap's tip; the cap's corners are cut away (a flat end would reach (-2, +-2)).
        let min_x = outline.iter().map(|q| q[0]).fold(f64::MAX, f64::min);
        assert!((min_x + r).abs() < 0.05, "start cap reaches {min_x}, want {}", -r);
        let corner_hit = outline.iter().any(|q| q[0] < -1.9 && q[1].abs() > 1.9);
        assert!(!corner_hit, "a flat end would put corners at (-2, +-2)");
        // The end cap on the far end: the tip beyond (10, 10) along +y.
        let top = outline.iter().map(|q| q[1]).fold(f64::MIN, f64::max);
        assert!((top - (10.0 + r)).abs() < 0.05, "end cap reaches {top}");
    }

    #[test]
    fn corner_join_is_round() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        let r = 2.0;
        let outline = outline_of(&pts, r);
        // The outside of the corner at (10, 0) is the point at distance r along the bisector (1, -1).
        let k = r / 2f64.sqrt();
        let want = [10.0 + k, -k];
        let near = outline.iter().map(|q| (q[0] - want[0]).hypot(q[1] - want[1])).fold(f64::MAX, f64::min);
        assert!(near < 0.05, "no round join point near {want:?} (closest {near})");
    }

    #[test]
    fn single_point_is_a_disc() {
        let outline = outline_of(&[[5.0, 5.0]], 3.0);
        for q in &outline {
            let d = (q[0] - 5.0).hypot(q[1] - 5.0);
            assert!((d - 3.0).abs() < 0.02, "{q:?} at {d}");
        }
    }
}

#[cfg(test)]
mod window_radius_tests {
    use super::*;

    #[test]
    fn rounded_unless_maximized_or_full_screen() {
        assert_eq!(window_radius(false, false), WINDOW_RADIUS);
        assert_eq!(window_radius(true, false), 0);
        assert_eq!(window_radius(false, true), 0);
        assert_eq!(window_radius(true, true), 0);
    }

    #[test]
    fn only_named_corners_are_rounded() {
        let top = window_corners(9, [true, true, false, false]);
        assert_eq!((top.nw, top.ne, top.sw, top.se), (9, 9, 0, 0));
        let left_rail = window_corners(9, [false, false, true, false]);
        assert_eq!((left_rail.nw, left_rail.ne, left_rail.sw, left_rail.se), (0, 0, 9, 0));
        let square = window_corners(0, [true, true, true, true]);
        assert_eq!((square.nw, square.ne, square.sw, square.se), (0, 0, 0, 0));
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn grid_cells_fill_the_width() {
        let w = grid_cell_width(300.0, 3, 4.0);
        assert!(w * 3.0 + 8.0 <= 300.0 && w * 3.0 + 8.0 > 296.0);
        assert_eq!(grid_cell_width(10.0, 3, 4.0), 20.0);
        assert_eq!(grid_cell_width(100.0, 0, 4.0), 100.0);
    }

    #[test]
    fn chips_per_row_follows_the_width() {
        let per = |w: f32| chips_per_row(w, CHIP_MIN_W, CHIP_GAP);
        assert_eq!(per(10.0), 1, "a narrow panel still shows one chip per row");
        assert_eq!(per(100.0), 1);
        assert_eq!(per(150.0), 2);
        assert_eq!(per(240.0), 3, "the Properties panel's usual width");
        assert_eq!(per(300.0), 4);
        assert_eq!(per(400.0), 5);
        assert_eq!(per(2000.0), 5, "never more than five");
        // the chips of a row fill the width, and never overlap: each cell is at least the minimum wide
        for w in [150.0, 240.0, 300.0, 400.0] {
            let n = per(w);
            assert!(grid_cell_width(w, n, CHIP_GAP) >= CHIP_MIN_W - 1.0, "width {w}, {n} per row");
        }
    }
}

/// Width from the cursor to the right edge of the visible area: never more than the panel shows, even when
/// some wider content (a grid) has stretched the scroll area.
pub fn visible_width(ui: &Ui) -> f32 {
    ui.available_width().min((ui.clip_rect().right() - ui.cursor().left()).max(40.0)) - 2.0
}

#[cfg(test)]
mod todo_row_tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton};

    /// Runs three frames: hover the row, then press and release on it. Returns whether the row reported a click.
    fn click_row(todo: bool) -> bool {
        let ctx = egui::Context::default();
        let pos = pos2(100.0, 18.0);
        let mut clicked = false;
        for frame in 0..3 {
            let mut events = vec![];
            if frame >= 1 {
                events.push(Event::PointerMoved(pos));
            }
            if frame == 2 {
                for pressed in [true, false] {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let c = if todo {
                        menu_row_todo(ui, None, "Row", "")
                    } else {
                        menu_row(ui, None, None, "Row", "", true)
                    };
                    clicked |= c;
                });
            });
        }
        clicked
    }

    #[test]
    fn a_not_implemented_row_never_reports_a_click() {
        assert!(click_row(false), "control: an enabled row reports the same clicks");
        assert!(!click_row(true), "a not-implemented row reports no click");
    }

    /// Runs the same three frames as `click_row` on a checkbox at the top-left of the panel. Returns the value after the clicks.
    fn click_checkbox(todo: bool) -> bool {
        let ctx = egui::Context::default();
        let pos = pos2(14.0, 14.0);
        let mut on = false;
        for frame in 0..3 {
            let mut events = vec![];
            if frame >= 1 {
                events.push(Event::PointerMoved(pos));
            }
            if frame == 2 {
                for pressed in [true, false] {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if todo {
                        todo_checkbox(ui, &mut on, "Option");
                    } else {
                        ui.checkbox(&mut on, "Option");
                    }
                });
            });
        }
        on
    }

    #[test]
    fn a_not_implemented_checkbox_keeps_its_value_on_click() {
        assert!(click_checkbox(false), "control: an enabled checkbox turns on with the same clicks");
        assert!(!click_checkbox(true), "a not-implemented checkbox does not change");
    }

    #[test]
    fn the_rows_drawn_by_hand_and_the_submenus_are_counted() {
        reset_todo_count();
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                menu_row_off(ui, None, "Later", "");
                sub_menu_off(ui, "Later sub");
                count_todo_row();
            });
        });
        assert_eq!(todo_count(), 3);
        assert_eq!(NOT_BUILT, "Not implemented yet");
    }

    #[test]
    fn colour_conversions_keep_opaque_values() {
        assert_eq!(rgb_array(rgb_colour([12, 200, 255])), [12, 200, 255]);
        assert_eq!(rgba_array(rgba_colour([12, 200, 255, 255])), [12, 200, 255, 255]);
        assert_eq!(rgba_array(rgba_colour([0, 0, 0, 0])), [0, 0, 0, 0]);
    }

    mod text_selection {
        use super::*;
        use eframe::egui::pos2;

        #[test]
        fn the_selection_box_is_the_text_box_padded_outwards() {
            let corners = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 4.0), pos2(0.0, 4.0)];
            let out = text_selection_box(corners, 2.5);
            assert_eq!(out, [pos2(-2.5, -2.5), pos2(12.5, -2.5), pos2(12.5, 6.5), pos2(-2.5, 6.5)]);
            // The same box given counter-clockwise gives the same outline.
            let back = [corners[0], corners[3], corners[2], corners[1]];
            assert_eq!(text_selection_box(back, 2.5), [out[0], out[3], out[2], out[1]]);
        }

        #[test]
        fn a_turned_box_is_padded_along_its_own_edges() {
            // A 4 x 10 box standing up (turned a quarter): the pad keeps the same distance from each of its edges.
            let corners = [pos2(0.0, 0.0), pos2(0.0, -10.0), pos2(4.0, -10.0), pos2(4.0, 0.0)];
            let out = text_selection_box(corners, 1.0);
            let want = [pos2(-1.0, 1.0), pos2(-1.0, -11.0), pos2(5.0, -11.0), pos2(5.0, 1.0)];
            for (g, w) in out.iter().zip(want) {
                assert!(g.distance(w) < 1e-5, "{g:?} vs {w:?}");
            }
        }
    }
}

#[cfg(test)]
mod combo_tests {
    use super::*;

    #[test]
    fn text_is_cut_only_past_the_room_of_the_box() {
        // 180 px box, 4 px padding each side, 14 px icon and 4 px gap: 154 px of room.
        assert!(!combo_text_cut(154.0, 180.0, 4.0, 14.0, 4.0));
        assert!(combo_text_cut(154.5, 180.0, 4.0, 14.0, 4.0));
        assert!(!combo_text_cut(20.0, 90.0, 4.0, 14.0, 4.0));
    }

    #[test]
    fn list_is_exactly_as_wide_as_the_box() {
        // The popup frame adds its margins: the list is the box width less both margins.
        assert_eq!(combo_list_w(180.0, 12.0), 168.0);
        assert_eq!(combo_list_w(90.0, 12.0) + 12.0, 90.0);
        assert_eq!(combo_list_w(4.0, 12.0), 8.0);
    }

    #[test]
    fn tip_waits_a_second_and_only_for_its_own_hover() {
        assert!(!combo_tip_due(10.0, 10.9));
        assert!(combo_tip_due(10.0, 11.0));
        assert!(combo_tip_due(10.0, 12.5));
        assert_eq!(COMBO_TIP_DELAY, 1.0);
    }
}

#[cfg(test)]
mod chip_row_tests {
    use super::*;

    #[test]
    fn the_row_is_centred_and_its_chips_fit_the_room() {
        let (w, lead) = centred_chip_row(480.0, 3);
        assert!(w <= CHIP_MIN_W * 1.75 + 0.001);
        let total = 3.0 * w + 2.0 * CHIP_GAP;
        assert!((lead - (480.0 - total) / 2.0).abs() < 1e-3, "lead {lead} for width {w}");
        assert!(lead + total <= 480.0 + 1e-3);
    }

    #[test]
    fn a_narrow_room_gives_the_chips_their_floor_and_no_lead() {
        let (w, lead) = centred_chip_row(40.0, 3);
        assert_eq!(lead, 0.0);
        assert!(w >= 20.0);
    }
}

/// Driving a panel with egui events in tests: `run` draws one pass of `f` in a tall window (so no row is
/// clipped), `click` presses and releases at `p` over four passes.
#[cfg(test)]
pub mod test_drive {
    use eframe::egui::{self, pos2, vec2, Event, Modifiers, PointerButton, Pos2, Ui};

    pub fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        super::setup_fonts(&ctx);
        ctx
    }

    pub fn run(ctx: &egui::Context, events: Vec<Event>, f: &mut dyn FnMut(&mut Ui)) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(420.0, 4000.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| f(ui));
        });
    }

    /// Clicks the text box at `p`, types `text` and presses Enter (the box applies it as it loses focus).
    pub fn type_into(ctx: &egui::Context, p: Pos2, text: &str, f: &mut dyn FnMut(&mut Ui)) {
        click(ctx, p, f);
        run(ctx, vec![Event::Text(text.to_string())], f);
        let enter = Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        run(ctx, vec![enter], f);
        run(ctx, vec![], f);
    }

    /// The value cell of the Properties row labelled `label` drawn in the last pass (the first one), if any.
    pub fn row(ctx: &egui::Context, label: &str) -> Option<egui::Rect> {
        super::prop_rows(ctx).into_iter().find(|(l, _)| l == label).map(|(_, r)| r)
    }

    /// The text a mixed field (`ui_kit::mixed`) with `id` shows.
    pub fn mixed_text(ctx: &egui::Context, id: impl std::hash::Hash) -> Option<String> {
        ctx.data(|d| d.get_temp::<String>(egui::Id::new(("mixed_field", egui::Id::new(id)))))
    }

    pub fn click(ctx: &egui::Context, p: Pos2, f: &mut dyn FnMut(&mut Ui)) {
        let press = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(ctx, vec![Event::PointerMoved(p)], f);
        run(ctx, vec![press(true)], f);
        run(ctx, vec![press(false)], f);
        run(ctx, vec![], f);
    }
}

#[cfg(test)]
mod toggle_tests {
    use super::test_drive::{click, ctx, run};
    use super::*;

    /// The end of the shackle's right leg (the last point of its line).
    fn right_leg_end(closed: bool) -> Pos2 {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(16.0, 16.0));
        match padlock_shapes(r, closed, pal::TEXT).pop() {
            Some(Shape::Path(p)) => *p.points.last().unwrap(),
            other => panic!("the shackle is a line, got {other:?}"),
        }
    }

    #[test]
    fn a_closed_padlock_has_its_shackle_in_the_body_and_an_open_one_lifted() {
        let body_top = 7.5;
        assert_eq!(right_leg_end(true).y, body_top, "closed: both legs go into the body");
        assert!(right_leg_end(false).y < body_top - 1.0, "open: the right leg stops above the body");
        let top = |closed| {
            let r = Rect::from_min_size(Pos2::ZERO, vec2(16.0, 16.0));
            match padlock_shapes(r, closed, pal::TEXT).pop() {
                Some(Shape::Path(p)) => p.points.iter().map(|q| q.y).fold(f32::MAX, f32::min),
                _ => unreachable!(),
            }
        };
        assert!(top(false) < top(true), "the open shackle is lifted");
    }

    #[test]
    fn a_click_on_the_padlock_flips_it_and_a_mixed_one_locks() {
        let ctx = ctx();
        let mut locked = false;
        let mut f = |ui: &mut Ui| {
            lock_toggle(ui, &mut locked);
        };
        run(&ctx, vec![], &mut f);
        let r = toggle_rects(&ctx, "lock")[0];
        click(&ctx, r.center(), &mut f);
        drop(f);
        assert!(locked, "locked by the click");
        let mut f = |ui: &mut Ui| {
            lock_toggle(ui, &mut locked);
        };
        click(&ctx, r.center(), &mut f);
        drop(f);
        assert!(!locked, "and unlocked by the next");
        let mut picked = None;
        let mut f = |ui: &mut Ui| {
            if let Some(v) = lock_toggle_mixed(ui, None) {
                picked = Some(v);
            }
        };
        click(&ctx, r.center(), &mut f);
        assert_eq!(picked, Some(true), "a mixed padlock locks all");
    }

    #[test]
    fn the_lock_rows_say_lock_in_the_label_column_and_keep_the_padlock() {
        let ctx = ctx();
        let mut locked = false;
        let mut f = |ui: &mut Ui| {
            lock_row(ui, &mut locked);
            lock_row_mixed(ui, None);
        };
        run(&ctx, vec![], &mut f);
        assert_eq!(prop_labels(&ctx), vec![LOCK_LABEL, LOCK_LABEL], "both rows are labelled Lock");
        assert_eq!(LOCK_LABEL, "Lock");
        let rows = prop_rows(&ctx);
        let locks = toggle_rects(&ctx, "lock");
        for ((_, cell), pad) in rows.iter().zip(&locks) {
            assert!(cell.contains(pad.center()), "the padlock sits in the value cell, after the label");
            assert!((pad.left() - cell.left()).abs() < 1.0, "at the start of the value column");
        }
        click(&ctx, locks[0].center(), &mut f);
        drop(f);
        assert!(locked, "the padlock of the row still locks");
    }

    #[test]
    fn a_click_on_the_eye_hides_and_a_mixed_eye_shows() {
        let ctx = ctx();
        let mut on = true;
        let mut f = |ui: &mut Ui| {
            eye_toggle(ui, &mut on);
        };
        run(&ctx, vec![], &mut f);
        let r = toggle_rects(&ctx, "eye")[0];
        click(&ctx, r.center(), &mut f);
        assert!(!on);
        let mut picked = None;
        click(&ctx, r.center(), &mut |ui: &mut Ui| {
            if let Some(v) = eye_toggle_mixed(ui, None) {
                picked = Some(v);
            }
        });
        assert_eq!(picked, Some(true), "a mixed eye shows on all");
    }
}
