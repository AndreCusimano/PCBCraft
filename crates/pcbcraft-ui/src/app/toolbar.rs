//! The document toolbar under the document tabs (schematic and board documents only).
//!
//! It replaces the Place, Design, Tools, Simulate, Route and Reports menus and the floating
//! tool bar of the editors. Tools come in groups: one button per group shows the group's last
//! used tool (click it to use that tool) with a small marker in its corner that opens a drop-down
//! listing every option of the group (right-click or a long touch opens it too). After the tool
//! groups come groups of commands (the old Design, Tools, Simulate, Route and Reports menus), each
//! a square tile with its own icon (`cmd_icons.rs`). Groups that don't fit go into a final "»"
//! tile. The drop-down bodies are in `menus.rs`.
//!
//! The PCB Active Bar groups (their entries are in `toolbar_pcb.rs`) and the schematic's tool groups
//! (`toolbar_sch.rs`) come before the command groups.

use super::menus::*;
use super::*;
use crate::canvas::hud;
use eframe::egui::{emath::TSTransform, Align2, FontId, Painter, Pos2, Shape, StrokeKind, UiBuilder};

#[path = "cmd_icons.rs"]
pub(crate) mod cmd_icons;
use cmd_icons::CI;
#[path = "toolbar_sch.rs"]
mod toolbar_sch;

#[path = "toolbar_pcb.rs"]
mod toolbar_pcb;

const FG: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
const BLUE: Color32 = Color32::from_rgb(0x6a, 0x9c, 0xf0);

/// A tool of either editor.
#[derive(Clone, Copy, PartialEq)]
enum TbTool {
    S(Tool),
    P(PcbTool),
}

impl TbTool {
    fn name(self) -> String {
        match self {
            TbTool::S(t) => t.name(),
            TbTool::P(t) => t.name(),
        }
    }
    /// The shortcut of the tool, as the person has it set (Shortcut Keys); empty for a tool without one.
    fn keys(self) -> String {
        match self {
            TbTool::S(Tool::Wire) => toolbar_sch::shortcut("place.wire"),
            TbTool::P(PcbTool::Route) => toolbar_sch::shortcut("route.interactive"),
            _ => String::new(),
        }
    }
    fn action(self) -> Action {
        match self {
            TbTool::S(t) => Action::SetTool(t),
            TbTool::P(t) => Action::SetPcbTool(t),
        }
    }
}

/// One entry of a drop-down of the document toolbar: a tool or a command. `act` is `None` for an
/// entry the app doesn't have yet (listed greyed out). `active` marks the tool in use.
pub(super) struct Entry {
    pub name: String,
    pub icon: CI,
    pub act: Option<Box<dyn Fn() -> Action>>,
    pub active: bool,
    /// A separator line is drawn above this entry in the drop-down (not an entry of its own).
    pub sep_before: bool,
    /// The command exists but can't run now (greyed, without the "not built yet" sign), e.g. it needs a selection.
    pub enabled: bool,
}

/// A group of entries with one tile. The tile shows the entry of the tool in use, else the entry
/// used last (`shown`).
pub(super) struct Group {
    pub name: &'static str,
    pub icon: CI,
    pub entries: Vec<Entry>,
    /// Shows the ▾ marker (the list also opens with the right mouse button).
    pub marker: bool,
}

/// The entry a group's tile shows: the entry of the tool in use, else the one used last, clamped
/// to the group's entries.
pub(super) fn shown(active: Option<usize>, last: usize, len: usize) -> usize {
    active.unwrap_or(last).min(len.saturating_sub(1))
}

/// The icon of the entry `label` (`named_icons`), else its toolbar icon `icon`, around `ctr`.
fn named_or(p: &Painter, ctr: Pos2, label: &str, icon: cmd_icons::CI) {
    if !crate::named_icons::paint(p, Rect::from_center_size(ctr, vec2(16.0, 16.0)), label) {
        cmd_icons::paint(p, ctr, icon);
    }
}

/// A drop-down row for `e`, drawn like the menu rows: icon, name, shortcut. Greyed out (with the
/// "not built yet" hint) when the entry has no action. True when the row was clicked.
fn entry_row(ui: &mut egui::Ui, e: &Entry) -> bool {
    let built = e.act.is_some();
    let enabled = built && e.enabled;
    let font = FontId::proportional(13.0);
    let keys = ui_kit::menu_keys_for(&e.name, "");
    let tw = ui.painter().layout_no_wrap(e.name.clone(), font.clone(), Color32::WHITE).size().x;
    let kw = ui.painter().layout_no_wrap(keys.clone(), font.clone(), Color32::WHITE).size().x;
    let w = (40.0 + tw + 36.0 + kw + 14.0).max(ui.available_width()).max(230.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    let window_fill = ui.visuals().window_fill;
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(rect, 0.0, ui_kit::pal::SEL);
    }
    let ctr = pos2(rect.min.x + 16.0, rect.center().y);
    named_or(p, ctr, &e.name, e.icon);
    if !enabled {
        p.rect_filled(Rect::from_center_size(ctr, vec2(18.0, 18.0)), 0.0, window_fill.gamma_multiply(0.65));
    }
    let col = if enabled { ui_kit::pal::TEXT } else { Color32::from_rgb(0x6c, 0x6c, 0x6c) };
    p.text(pos2(rect.min.x + 40.0, rect.center().y), Align2::LEFT_CENTER, &e.name, font.clone(), col);
    // Not implemented: the warning sign at the right edge, the shortcut before it.
    let key_right = if built {
        rect.max.x - 12.0
    } else {
        ui_kit::paint_warning_at(p, pos2(rect.max.x - 12.0, rect.center().y));
        rect.max.x - 30.0
    };
    if !keys.is_empty() {
        p.text(pos2(key_right, rect.center().y), Align2::RIGHT_CENTER, &keys, font, col);
    }
    if !built {
        ui_kit::count_todo_row();
        resp.tip_if(ui.is_enabled(), ui_kit::NOT_BUILT);
        return false;
    }
    if !enabled {
        return false;
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close_menu();
    }
    clicked
}

/// A name with its shortcut in brackets, for tooltips.
fn with_keys(name: &str) -> String {
    let keys = ui_kit::menu_keys_for(name, "");
    if keys.is_empty() {
        name.to_string()
    } else {
        format!("{name}  ({keys})")
    }
}

/// One command of a command group.
struct Cmd {
    name: &'static str,
    keys: &'static str,
    icon: CI,
    act: fn() -> Action,
    /// Needs a selection.
    sel: bool,
}

fn cmd(name: &'static str, keys: &'static str, icon: CI, act: fn() -> Action, sel: bool) -> Cmd {
    Cmd { name, keys, icon, act, sel }
}

/// A group of commands taken from the old Design / Tools / Simulate / Route / Reports menus. The
/// tile shows the command used last; `cmds` lists only the commands that work, the drop-down also
/// holds the greyed ones. `icon` is shown while the group has no working command.
struct CGroup {
    name: &'static str,
    icon: CI,
    cmds: Vec<Cmd>,
}

#[allow(dead_code)] // tool groups of the bar; kept for the grouped bars
enum Item {
    Tools(&'static str, Vec<TbTool>),
    Bar(Group),
    /// A schematic tool group (`toolbar_sch.rs`).
    Sch(toolbar_sch::Group),
    Cmds(CGroup),
}

impl Item {
    fn name(&self) -> &'static str {
        match self {
            Item::Tools(n, _) => n,
            Item::Bar(g) => g.name,
            Item::Sch(g) => g.name,
            Item::Cmds(g) => g.name,
        }
    }
}

/// The command groups of a document kind (1 schematic, 2 board), in bar order.
fn cmd_groups(kind: u8) -> Vec<CGroup> {
    let ui_i = CI::Ui;
    if kind == 1 {
        // The schematic bar keeps only the commands the reference shows here (the others are in the menus).
        vec![
            CGroup {
                name: "Annotate",
                icon: CI::Tags,
                cmds: vec![
                    cmd("Annotate Schematics Quietly", "", CI::Tags, || Action::Annotate, false),
                    cmd("Reset Schematic Designators", "", CI::TagsReset, || Action::ResetDesignators, false),
                ],
            },
            CGroup {
                name: "Library",
                icon: ui_i(Icon::ProjectLibrary),
                cmds: vec![
                    cmd(
                        "Update From Libraries...",
                        "",
                        ui_i(Icon::ProjectLibrary),
                        || Action::UpdateFromLibs(false),
                        false,
                    ),
                    cmd(
                        "Update Selected From Libraries...",
                        "",
                        ui_i(Icon::ProjectLibrary),
                        || Action::UpdateFromLibs(true),
                        false,
                    ),
                ],
            },
            // Simulation is not built yet: the group is greyed (its entries are greyed in the drop-down).
            CGroup {
                name: "Simulate",
                icon: ui_i(Icon::Simulate),
                cmds: vec![],
            },
        ]
    } else {
        // Update Schematics and Update PCB are in the Project menu; Set Origin and Reset Origin in the Select group;
        // Create xSignals From Selected Components in the Routing group.
        vec![
            CGroup {
                name: "Libraries",
                icon: ui_i(Icon::ProjectLibrary),
                cmds: vec![
                    // The project's library sync works on the board's footprints too (`libsync_ui`).
                    cmd(
                        "Update From Libraries...",
                        "",
                        ui_i(Icon::ProjectLibrary),
                        || Action::UpdateFromLibs(false),
                        false,
                    ),
                    cmd(
                        "Update Selected From Libraries...",
                        "",
                        ui_i(Icon::ProjectLibrary),
                        || Action::UpdateFromLibs(true),
                        false,
                    ),
                ],
            },
            CGroup {
                name: "Rules",
                icon: CI::Rules,
                cmds: vec![
                    cmd("Design Rule Check...", "", ui_i(Icon::Drc), || Action::Drc, false),
                    cmd("Rules...", "", CI::Rules, || Action::Rules, false),
                    cmd("Rule Wizard...", "", CI::Rules, || Action::RuleWizard, false),
                    cmd("Live DRC", "", ui_i(Icon::Drc), || Action::ToggleOnlineDrc, false),
                ],
            },
            // Layer Stack Manager first: the tile's default command and its icon.
            CGroup {
                name: "Board Setup",
                icon: CI::Stack,
                cmds: vec![
                    cmd("Layer Stack Manager...", "", CI::Stack, || Action::LayerStack, false),
                    cmd("Classes...", "", CI::Rules, || Action::ClassExplorer, false),
                    cmd("Copy Room Format...", "", CI::BoardSize, || Action::CopyRoomFormat(None), false),
                    cmd(
                        "Room Options...",
                        "",
                        ui_i(Icon::FolderGear),
                        || Action::ProjectOptionsPage(None, "Rooms"),
                        false,
                    ),
                ],
            },
        ]
    }
}

/// Values the drop-down bodies need.
struct Ctx {
    has_sel: bool,
    /// Live DRC is on (its checkmark in the Checks group).
    online_drc: bool,
    /// The selected board room is a sheet room that has other rooms of its sheet (Copy Room Format).
    room_copy: bool,
    /// Number of components selected on the board.
    sel_fps: usize,
    /// The user power port symbols (Customize...), listed in the Power group after its built-in entries.
    power: Vec<crate::model::SymbolDef>,
    /// The built-in power ports the user hid (`PowerPorts.json`).
    power_hidden: Vec<String>,
}

/// Fills the drop-down of the group `name`.
fn body(kind: u8, name: &str, ui: &mut egui::Ui, acts: &mut Vec<Action>, c: &Ctx) {
    if kind == 1 && toolbar_sch::body(name, ui, acts, c.has_sel, &c.power, &c.power_hidden) {
        return;
    }
    if kind == 1 {
        match name {
            "Annotate" => sch_annotate_items(ui, acts),
            "Library" => sch_library_items(ui, acts),
            _ => sch_simulate_items(ui),
        }
    } else {
        match name {
            "Libraries" => pcb_library_items(ui, acts),
            "Rules" => pcb_rules_items(ui, acts, c.online_drc),
            _ => pcb_board_setup_items(ui, acts, c.room_copy),
        }
    }
}

/// What [`tile_menu`] reports about a tile.
pub(crate) struct TileMenu {
    /// The tile's response (hover, tooltip).
    pub resp: egui::Response,
    /// The tile was left-clicked: the caller runs the entry the tile shows. Always false with `left_opens`.
    pub clicked: bool,
    /// The drop-down is open (after this frame's clicks).
    pub open: bool,
}

/// Egui memory key of the one tool-bar drop-down that is open (any bar, any tile).
fn tile_menu_key() -> egui::Id {
    egui::Id::new("toolbar_tile_menu")
}

/// Where the drop-down of the tile `tile` goes: its top edge at the bar's bottom `bar_bottom`, its left edge at the
/// tile's left edge, moved left so a menu `menu_w` wide stays inside `screen`.
pub(crate) fn tile_menu_pos(tile: Rect, bar_bottom: f32, menu_w: f32, screen: Rect) -> Pos2 {
    let x = tile.min.x.min(screen.max.x - menu_w).max(screen.min.x);
    pos2(x, bar_bottom)
}

/// The tile `tile` of a tool bar with a drop-down of several entries, the same in every bar (document bars, the "»"
/// overflow tile, the mini canvas bars):
/// - a right click anywhere on the tile opens the drop-down (`body`), a second right click closes it;
/// - a left click anywhere on the tile is reported in `clicked` (the caller runs the entry the tile shows); with
///   `left_opens` (a tile that shows no entry of its own, like "»") it toggles the drop-down instead;
/// - the drop-down opens below the bar (top edge at `bar_bottom`, left edge at the tile's, kept inside the screen),
///   never over the tile; it closes on a click outside it, on Esc and when an entry is chosen (`ui.close_menu()`, as
///   `ui_kit::menu_row` does);
///
/// `id` must be unique per tile. Only one drop-down is open at a time. The caller paints the tile (`tile`).
pub(crate) fn tile_menu(ui: &mut egui::Ui, tile: Rect, bar_bottom: f32, id: egui::Id, left_opens: bool, body: &mut dyn FnMut(&mut egui::Ui)) -> TileMenu {
    let resp = ui.interact(tile, id, Sense::click());
    let ctx = ui.ctx().clone();
    let key = tile_menu_key();
    let mut st = egui::menu::BarState::load(&ctx, key);
    let here = st.as_ref().is_some_and(|m| m.id == id);
    let (pressed, secondary, at) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.secondary_pressed(), i.pointer.interact_pos()));
    let toggle = resp.secondary_clicked() || (left_opens && resp.clicked());
    let mut open = here;
    if here {
        let in_menu = st.as_ref().is_some_and(|m| at.is_some_and(|p| m.menu_state.read().area_contains(p)));
        // a press outside the drop-down closes it; the press of a second right click on this tile waits for its release
        let reopen_press = at.is_some_and(|p| tile.contains(p)) && (secondary || left_opens);
        if (pressed && !in_menu && !reopen_press) || toggle {
            open = false;
        }
    } else if toggle && ui.is_enabled() {
        open = true;
    }
    if !open {
        if here {
            **st = None;
        }
    } else {
        if !here {
            **st = Some(egui::menu::MenuRoot::new(pos2(tile.min.x, bar_bottom), id));
        }
        if let Some(m) = st.as_ref() {
            // placed again every frame: the width is known after the first frame, and the bar may have moved
            let mut ms = m.menu_state.write();
            let size = ms.rect.size();
            ms.rect = Rect::from_min_size(tile_menu_pos(tile, bar_bottom, size.x, ctx.screen_rect()), size);
        }
    }
    let max_h = (ctx.screen_rect().max.y - bar_bottom - 8.0).max(120.0);
    st.show(&resp, |ui| {
        egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| body(ui));
    });
    let open = st.as_ref().is_some_and(|m| m.id == id);
    st.store(&ctx, key);
    TileMenu {
        clicked: resp.clicked() && !left_opens,
        resp,
        open,
    }
}

/// Paints `f` scaled by `s` around `c` (the icon painters draw at a fixed nominal size).
fn scaled(ui: &egui::Ui, tile: Rect, s: f32, f: impl FnOnce(&Painter, Pos2)) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let c = tile.center();
    let a = ctx.graphics_mut(|g| g.entry(layer).next_idx());
    f(&ui.painter_at(tile), c);
    let b = ctx.graphics_mut(|g| g.entry(layer).next_idx());
    ctx.graphics_mut(|g| g.entry(layer).transform_range(a, b, TSTransform::new(c.to_vec2() * (1.0 - s), s)));
}

/// Scale of the icons relative to their nominal size (about 2/3 of the old toolbar's).
const ICON_SCALE: f32 = 0.8;

/// Draws a square tile: background by state, the icon (via `paint`) and the ▾ marker.
pub(crate) fn tile(ui: &mut egui::Ui, r: Rect, selected: bool, enabled: bool, hovered: bool, marker: bool, paint: impl FnOnce(&Painter, Pos2)) {
    let fill = if selected { pal::ACCENT } else { Color32::from_rgb(0x70, 0x70, 0x70) };
    let fg = hud::tile_bg(ui.painter(), r, fill, selected, enabled, hovered);
    scaled(ui, r, ICON_SCALE, paint);
    if !enabled {
        ui.painter()
            .rect_filled(r.shrink(1.0), 3.0, Color32::from_rgba_unmultiplied(0x2c, 0x2c, 0x2c, 175));
    }
    if marker {
        let c = r.max - vec2(5.0, 4.0);
        let col = if enabled { fg.gamma_multiply(0.85) } else { fg };
        ui.painter().add(Shape::convex_polygon(
            vec![c + vec2(-3.0, -1.5), c + vec2(3.0, -1.5), c + vec2(0.0, 1.8)],
            col,
            Stroke::NONE,
        ));
    }
}

/// Icons for the schematic object tools (the editor's own painter has none).
pub(crate) fn obj_icon(p: &Painter, rect: Rect, o: crate::sheet::ObjTool) {
    use crate::sheet::ObjTool as O;
    let c = rect.center();
    let red = Color32::from_rgb(0xe0, 0x50, 0x40);
    let yellow = Color32::from_rgb(0xe8, 0xe0, 0x60);
    let green = Color32::from_rgb(0x5c, 0xc2, 0x6a);
    let st = |w: f32, col: Color32| Stroke::new(w, col);
    match o {
        // The directives are drawn by their own icons (`CI::ParamSet`, `CI::DiffPair`), not through this painter.
        O::ParamSet | O::DiffPairMark => {}
        O::NoErc => {
            p.line_segment([c + vec2(-6.0, -6.0), c + vec2(6.0, 6.0)], st(2.5, red));
            p.line_segment([c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)], st(2.5, red));
        }
        O::Port => {
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-9.0, -5.0),
                    c + vec2(4.0, -5.0),
                    c + vec2(9.0, 0.0),
                    c + vec2(4.0, 5.0),
                    c + vec2(-9.0, 5.0),
                ],
                st(1.5, yellow),
            ));
        }
        O::OffSheet => {
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-8.0, -5.0),
                    c + vec2(3.0, -5.0),
                    c + vec2(8.0, 0.0),
                    c + vec2(3.0, 5.0),
                    c + vec2(-8.0, 5.0),
                ],
                st(1.5, green),
            ));
            p.line_segment([c + vec2(-8.0, 0.0), c + vec2(-11.0, 0.0)], st(1.5, yellow));
        }
        O::Bus => {
            p.line_segment([c + vec2(-9.0, 5.0), c + vec2(-2.0, 5.0)], st(3.5, BLUE));
            p.line_segment([c + vec2(-2.0, 5.0), c + vec2(-2.0, -5.0)], st(3.5, BLUE));
            p.line_segment([c + vec2(-2.0, -5.0), c + vec2(9.0, -5.0)], st(3.5, BLUE));
        }
        O::BusEntry => {
            p.line_segment([c + vec2(-6.0, 7.0), c + vec2(6.0, -5.0)], st(2.0, BLUE));
            p.line_segment([c + vec2(-9.0, 7.0), c + vec2(-3.0, 7.0)], st(3.0, BLUE));
        }
        O::SheetSymbol => {
            p.rect_stroke(Rect::from_center_size(c, vec2(18.0, 14.0)), 0.0, st(1.5, green), StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(c + vec2(9.0, 0.0), vec2(4.0, 4.0)), 0.0, yellow);
        }
        O::SheetEntry => {
            p.line_segment([c + vec2(-3.0, -8.0), c + vec2(-3.0, 8.0)], st(1.5, green));
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-3.0, -3.5),
                    c + vec2(4.0, -3.5),
                    c + vec2(8.0, 0.0),
                    c + vec2(4.0, 3.5),
                    c + vec2(-3.0, 3.5),
                ],
                st(1.5, yellow),
            ));
        }
        O::Text => {
            p.text(c, Align2::CENTER_CENTER, "A", ui_kit::bold(16.0), yellow);
        }
        O::Note => {
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-8.0, -7.0),
                    c + vec2(4.0, -7.0),
                    c + vec2(8.0, -3.0),
                    c + vec2(8.0, 7.0),
                    c + vec2(-8.0, 7.0),
                ],
                st(1.5, yellow),
            ));
            p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], st(1.0, yellow));
            p.line_segment([c + vec2(-5.0, 3.5), c + vec2(3.0, 3.5)], st(1.0, yellow));
        }
        O::Line => {
            p.line_segment([c + vec2(-8.0, 7.0), c + vec2(8.0, -7.0)], st(2.0, BLUE));
        }
        O::Rect => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), 0.0, st(1.8, BLUE), StrokeKind::Inside);
        }
        O::Polygon => {
            p.add(Shape::closed_line(
                vec![
                    c + vec2(0.0, -8.0),
                    c + vec2(8.0, -2.0),
                    c + vec2(5.0, 7.0),
                    c + vec2(-5.0, 7.0),
                    c + vec2(-8.0, -2.0),
                ],
                st(1.8, BLUE),
            ));
        }
        O::Ellipse => {
            let pts: Vec<_> = (0..24)
                .map(|k| {
                    let a = k as f32 / 24.0 * std::f32::consts::TAU;
                    c + vec2(9.0 * a.cos(), 6.0 * a.sin())
                })
                .collect();
            p.add(Shape::closed_line(pts, st(1.8, BLUE)));
        }
        O::Arc => {
            let pts: Vec<_> = (0..=12)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0 * 0.9);
                    c + vec2(0.0, 5.0) + vec2(9.0 * a.cos(), 9.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, st(1.8, BLUE)));
        }
        O::FullCircle => {
            p.circle_stroke(c, 8.0, st(1.8, BLUE));
        }
        O::EllArc => {
            let pts: Vec<_> = (0..=12)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0 * 0.9);
                    c + vec2(9.0 * a.cos(), 5.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, st(1.8, BLUE)));
        }
        O::RoundRect => {
            p.rect_stroke(Rect::from_center_size(c, vec2(18.0, 12.0)), 4.0, st(1.8, BLUE), StrokeKind::Inside);
        }
        O::Bezier => {
            let pts = [c + vec2(-9.0, 5.0), c + vec2(-4.0, -9.0), c + vec2(4.0, 9.0), c + vec2(9.0, -5.0)];
            let curve: Vec<_> = (0..=16)
                .map(|k| {
                    let t = k as f32 / 16.0;
                    let u = 1.0 - t;
                    let q = |i: usize| pts[i].to_vec2();
                    (q(0) * (u * u * u) + q(1) * (3.0 * u * u * t) + q(2) * (3.0 * u * t * t) + q(3) * (t * t * t)).to_pos2()
                })
                .collect();
            p.add(Shape::line(curve, st(1.8, BLUE)));
        }
        O::Picture => {
            p.rect_stroke(Rect::from_center_size(c, vec2(18.0, 14.0)), 0.0, st(1.5, FG), StrokeKind::Inside);
            p.add(Shape::closed_line(
                vec![
                    c + vec2(-7.0, 5.0),
                    c + vec2(-2.0, -1.0),
                    c + vec2(2.0, 3.0),
                    c + vec2(5.0, -1.0),
                    c + vec2(7.0, 5.0),
                ],
                st(1.5, BLUE),
            ));
            // The sun over the hills.
            p.circle_filled(c + vec2(4.0, -3.5), 1.8, Color32::from_rgb(0xf0, 0xc8, 0x40));
        }
    }
}

fn paint_tool(p: &Painter, rect: Rect, t: TbTool) {
    match t {
        TbTool::S(Tool::Obj(o)) => obj_icon(p, rect, o),
        TbTool::S(t) => crate::sheet::paint_tool_icon(p, rect, t),
        TbTool::P(t) => crate::pcb::paint_tool_icon(p, rect, t, Color32::from_rgb(0xe0, 0x40, 0x40)),
    }
}

/// Height of the floating tool bar: one tile plus the padding of the info boxes.
pub(crate) const BAR_BOX_H: f32 = hud::BOX_H;

/// Width of the tool bar when all its groups fit: `n` tiles, the separator before the command groups
/// (when `ntools` < `n`) and the padding at both ends.
pub(crate) fn content_width(n: usize, ntools: usize) -> f32 {
    if n == 0 {
        return 2.0 * hud::PAD;
    }
    let sep = if ntools < n { 6.0 } else { 0.0 };
    2.0 * hud::PAD + (n - 1) as f32 * (hud::T + hud::GAP) + sep + hud::T
}

/// Rect of the floating tool bar: centred horizontally at the top of `canvas`, `MARGIN` below its
/// edge, as wide as `content_w` but narrowed to the canvas when that is too small (the "»" tile
/// then takes the groups that don't fit).
pub(crate) fn bar_rect(canvas: Rect, content_w: f32) -> Rect {
    let w = content_w.min((canvas.width() - 2.0 * hud::MARGIN).max(0.0));
    let x = canvas.center().x - w / 2.0;
    Rect::from_min_size(pos2(x, canvas.min.y + hud::MARGIN), vec2(w, BAR_BOX_H))
}

impl WorkbenchApp {
    /// The tool bar of document `doc`, floating at the top centre of its editor `canvas`. Draws
    /// nothing for documents that are not a schematic or a board. The tiles act on the document
    /// they belong to (`active` is switched to `doc` while the bar is built).
    ///
    /// In a split view the bar of the half that is not active is dimmed and does nothing. The press
    /// that activates a half does not press its tiles: they work again after that click is over.
    pub(super) fn doc_toolbar(&mut self, ui: &mut egui::Ui, doc: u64, canvas: Rect, acts: &mut Vec<Action>) {
        let pending = ui.ctx().data(|d| d.get_temp::<u64>(press_key()));
        let live = bar_live(self.active, doc, pending);
        if pending == Some(doc) && !ui.input(|i| i.pointer.any_down()) {
            ui.ctx().data_mut(|d| d.remove::<u64>(press_key()));
        }
        let saved = self.active.replace(doc);
        self.doc_toolbar_inner(ui, canvas, acts, live);
        self.active = saved;
    }

    fn doc_toolbar_inner(&mut self, ui: &mut egui::Ui, canvas: Rect, acts: &mut Vec<Action>, live: bool) {
        let kind = self.kind_tag();
        if kind != 1 && kind != 2 {
            return;
        }
        let Some(active) = self.active else { return };
        let cur = self
            .states
            .get(&active)
            .map(|s| if kind == 1 { TbTool::S(s.sheet.tool) } else { TbTool::P(s.pcb.tool) });
        self.sync_power_ports();
        let ctx = Ctx {
            has_sel: self.edit_state().0,
            online_drc: self.prefs.online_drc,
            room_copy: self.can_copy_room_format(),
            sel_fps: self.states.get(&active).map_or(0, |s| {
                crate::pcb::selection::selected(&s.pcb)
                    .iter()
                    .filter(|x| matches!(x, crate::pcb::PcbSel::Fp(_)))
                    .count()
            }),
            power: self.power_user.clone(),
            power_hidden: self.power_hidden.clone(),
        };
        let cur_pcb = match cur {
            Some(TbTool::P(t)) => Some(t),
            _ => None,
        };
        let mut items: Vec<Item> = if kind == 2 {
            toolbar_pcb::groups(cur_pcb, ctx.sel_fps == 2).into_iter().map(Item::Bar).collect()
        } else {
            toolbar_sch::groups(&ctx.power, &ctx.power_hidden).into_iter().map(Item::Sch).collect()
        };
        let ntools = items.len();
        items.extend(cmd_groups(kind).into_iter().map(Item::Cmds));
        let bar = bar_rect(canvas, content_width(items.len(), ntools));
        hud::frame(ui, egui::Id::new(("doc_toolbar_frame", active)), bar);

        // x of every tile; a wider gap and a line between the tool groups and the command groups
        let step = hud::T + hud::GAP;
        let sep = 6.0;
        let mut xs = Vec::new();
        let mut x = bar.min.x + hud::PAD;
        for k in 0..items.len() {
            if k == ntools {
                x += sep;
            }
            xs.push(x);
            x += step;
        }
        // The groups that don't fit go into a final "»" tile.
        let limit = bar.max.x - hud::PAD;
        let n = if xs.last().is_some_and(|l| l + hud::T <= limit) {
            items.len()
        } else {
            xs.iter().take_while(|x| **x + hud::T <= limit - step).count()
        };
        if ntools < n.max(1) && ntools > 0 && n > ntools {
            let lx = xs[ntools] - (hud::GAP + sep) / 2.0;
            ui.painter().line_segment(
                [pos2(lx, bar.min.y + 6.0), pos2(lx, bar.max.y - 6.0)],
                Stroke::new(1.0_f32, Color32::from_rgb(0x55, 0x55, 0x55)),
            );
        }

        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("doc_toolbar", active))
                .max_rect(bar)
                .layout(Layout::left_to_right(Align::Center)),
        );
        if !live {
            // no clicks, drags or tooltips on the bar of an inactive half (see `TipIf`)
            child.disable();
        }
        egui::menu::bar(&mut child, |ui| {
            for (k, item) in items.iter().enumerate().take(n) {
                let name = item.name();
                let r = Rect::from_min_size(pos2(xs[k], bar.min.y + hud::PAD), vec2(hud::T, hud::T));
                let id = ui.id().with(("tb", kind, name));
                let bottom = bar.max.y;
                match item {
                    Item::Bar(g) => {
                        // the tile shows the entry of the tool in use, else the one used last
                        let mem = egui::Id::new(("toolbar_bar", kind, name));
                        let last: usize = ui.ctx().data(|d| d.get_temp(mem)).unwrap_or(0);
                        let sh_idx = shown(g.entries.iter().position(|e| e.active), last, g.entries.len());
                        let e = g.entries.get(sh_idx);
                        let enabled = e.is_some_and(|e| e.act.is_some() && e.enabled);
                        let icon = e.map_or(g.icon, |e| e.icon);
                        let mut run_body = |ui: &mut egui::Ui| {
                            for (i, e) in g.entries.iter().enumerate() {
                                if e.sep_before {
                                    ui.separator();
                                }
                                if entry_row(ui, e) {
                                    if let Some(a) = &e.act {
                                        acts.push(a());
                                    }
                                    ui.ctx().data_mut(|d| d.insert_temp(mem, i));
                                }
                            }
                        };
                        let TileMenu { resp, clicked, open } = tile_menu(ui, r, bottom, id, false, &mut run_body);
                        let label = e.map(|e| e.name.clone()).unwrap_or_default();
                        tile(
                            ui,
                            r,
                            g.entries.iter().any(|e| e.active),
                            enabled,
                            resp.hovered() || open,
                            g.marker,
                            |p, ctr| named_or(p, ctr, &label, icon),
                        );
                        let tip = e.map_or(name.to_string(), |e| with_keys(&e.name));
                        resp.tip_if(ui.is_enabled(), tip);
                        if clicked && enabled {
                            if let Some(a) = e.and_then(|e| e.act.as_ref()) {
                                acts.push(a());
                            }
                            ui.ctx().data_mut(|d| d.insert_temp(mem, sh_idx));
                        }
                    }
                    Item::Tools(_, tools) => {
                        // the group shows the tool used last
                        let mem = egui::Id::new(("toolbar_shown", kind, name));
                        let mut shown: usize = ui.ctx().data(|d| d.get_temp(mem)).unwrap_or(0);
                        let active_here = cur.and_then(|c| tools.iter().position(|t| *t == c));
                        if let Some(k) = active_here {
                            shown = k;
                        }
                        shown = shown.min(tools.len() - 1);
                        ui.ctx().data_mut(|d| d.insert_temp(mem, shown));
                        let t = tools[shown];
                        let TileMenu { resp, clicked, open } = tile_menu(ui, r, bottom, id, false, &mut |ui| body(kind, name, ui, acts, &ctx));
                        tile(ui, r, active_here.is_some(), true, resp.hovered() || open, true, |p, c| {
                            paint_tool(p, Rect::from_center_size(c, vec2(18.0, 18.0)), t)
                        });
                        let keys = t.keys();
                        resp.tip_if(ui.is_enabled(), if keys.is_empty() { t.name() } else { format!("{}  ({keys})", t.name()) });
                        if clicked {
                            acts.push(t.action());
                        }
                    }
                    Item::Sch(g) => {
                        let st = toolbar_sch::BarState { cur, has_sel: ctx.has_sel };
                        toolbar_sch::group_tile(ui, g, r, bottom, id, st, acts);
                    }
                    Item::Cmds(g) => {
                        let mem = egui::Id::new(("toolbar_cmd", kind, name));
                        let shown: usize = ui.ctx().data(|d| d.get_temp(mem)).unwrap_or(0);
                        let c = g.cmds.get(shown.min(g.cmds.len().saturating_sub(1)));
                        let enabled = c.is_some_and(|c| !c.sel || ctx.has_sel);
                        let icon = c.map_or(g.icon, |c| c.icon);
                        let mut run_body = |ui: &mut egui::Ui| {
                            let before = acts.len();
                            body(kind, name, ui, acts, &ctx);
                            // a command run from the list becomes the one the tile shows
                            for a in &acts[before..] {
                                if let Some(i) = g.cmds.iter().position(|c| std::mem::discriminant(&(c.act)()) == std::mem::discriminant(a)) {
                                    ui.ctx().data_mut(|d| d.insert_temp(mem, i));
                                }
                            }
                        };
                        let TileMenu { resp, clicked, open } = tile_menu(ui, r, bottom, id, false, &mut run_body);
                        let label = c.map_or("", |c| c.name);
                        tile(ui, r, open, enabled, resp.hovered(), true, |p, ctr| named_or(p, ctr, label, icon));
                        let tip = match c {
                            Some(c) if c.keys.is_empty() => c.name.to_string(),
                            Some(c) => format!("{}  ({})", c.name, c.keys),
                            None => format!("{name} - {}", ui_kit::NOT_BUILT),
                        };
                        resp.tip_if(ui.is_enabled(), tip);
                        if clicked {
                            if let Some(c) = c.filter(|_| enabled) {
                                acts.push((c.act)());
                            }
                        }
                    }
                }
            }
            if n < items.len() {
                let r = Rect::from_min_size(pos2(xs[n].min(limit - hud::T), bar.min.y + hud::PAD), vec2(hud::T, hud::T));
                let mut add = |ui: &mut egui::Ui| {
                    for item in &items[n..] {
                        let name = item.name();
                        ui_kit::sub_menu(ui, name, |ui| body(kind, name, ui, acts, &ctx));
                    }
                };
                let TileMenu { resp: mresp, open, .. } = tile_menu(ui, r, bar.max.y, ui.id().with(("tb", kind, "More")), true, &mut add);
                tile(ui, r, open, true, mresp.hovered(), false, |p, c| {
                    p.text(c + vec2(0.0, -1.0), Align2::CENTER_CENTER, "»", FontId::proportional(20.0), FG);
                });
                mresp.tip_if(ui.is_enabled(), items[n..].iter().map(|i| i.name()).collect::<Vec<_>>().join(", "));
            }
        });
        if !live {
            ui.painter().rect_filled(bar, 3.0, Color32::from_black_alpha(120));
        }
    }
}

/// Whether the tool bar of `doc` takes clicks: it must be the active document, and not the one whose
/// press activated it in this gesture (`pending`).
pub(crate) fn bar_live(active: Option<u64>, doc: u64, pending: Option<u64>) -> bool {
    active == Some(doc) && pending != Some(doc)
}

/// Egui memory key of the half whose press activated it this frame (see `doc_toolbar`).
fn press_key() -> egui::Id {
    egui::Id::new("split_press_activated")
}

/// Marks document `doc` as activated by the press of this frame: its tool bar stays inactive until the
/// pointer is released. Called by the split view when a press makes a half the active one.
pub(crate) fn mark_press_activation(ctx: &egui::Context, doc: u64) {
    ctx.data_mut(|d| d.insert_temp(press_key(), doc));
}

/// Tooltip that is shown only when `on` (the tool bar of an inactive split half has none: egui
/// shows tooltips on disabled widgets too).
pub(crate) trait TipIf {
    fn tip_if(self, on: bool, text: impl Into<egui::WidgetText>) -> Self;
}

impl TipIf for egui::Response {
    fn tip_if(self, on: bool, text: impl Into<egui::WidgetText>) -> Self {
        if on {
            self.on_hover_text(text)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(w: f32) -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(w, 400.0))
    }

    /// A bar from y 10 to 50 with two tiles (40 x 30 and 90 x 30, 32 square), each with a drop-down of two rows.
    struct Harness {
        clicked: Vec<usize>,
        chosen: Vec<&'static str>,
        open: [bool; 2],
    }

    const BAR_BOTTOM: f32 = 50.0;

    fn tile_rect(k: usize) -> Rect {
        Rect::from_min_size(pos2(40.0 + 50.0 * k as f32, 14.0), vec2(32.0, 32.0))
    }

    fn bar_frame(ctx: &egui::Context, h: &mut Harness, events: Vec<egui::Event>) {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for k in 0..2 {
                        let mut chosen = None;
                        let m = tile_menu(ui, tile_rect(k), BAR_BOTTOM, egui::Id::new(("test_tile", k)), false, &mut |ui| {
                            for name in ["One", "Two"] {
                                if ui_kit::menu_row(ui, None, None, name, "", true) {
                                    chosen = Some(name);
                                }
                            }
                        });
                        if m.clicked {
                            h.clicked.push(k);
                        }
                        h.chosen.extend(chosen);
                        h.open[k] = m.open;
                    }
                });
            },
        );
    }

    fn button(at: Pos2, button: egui::PointerButton, down: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button,
            pressed: down,
            modifiers: Default::default(),
        }
    }

    fn click(ctx: &egui::Context, h: &mut Harness, at: Pos2, b: egui::PointerButton) {
        bar_frame(ctx, h, vec![egui::Event::PointerMoved(at)]);
        bar_frame(ctx, h, vec![button(at, b, true)]);
        bar_frame(ctx, h, vec![button(at, b, false)]);
        bar_frame(ctx, h, vec![]);
    }

    fn menu_rect(ctx: &egui::Context, k: usize) -> Option<Rect> {
        ctx.memory(|m| m.area_rect(egui::Id::new(("test_tile", k)).with("__menu")))
    }

    fn start() -> (egui::Context, Harness) {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut h = Harness {
            clicked: vec![],
            chosen: vec![],
            open: [false; 2],
        };
        for _ in 0..2 {
            bar_frame(&ctx, &mut h, vec![]);
        }
        (ctx, h)
    }

    /// The ▾ marker (bottom right corner) and the icon.
    fn marker(k: usize) -> Pos2 {
        tile_rect(k).max - vec2(5.0, 4.0)
    }

    use egui::PointerButton::{Primary as L, Secondary as R};

    #[test]
    fn a_left_click_on_the_marker_or_the_icon_runs_the_entry_and_opens_no_menu() {
        let (ctx, mut h) = start();
        click(&ctx, &mut h, marker(0), L);
        assert_eq!(h.clicked, [0]);
        assert!(!h.open[0]);
        click(&ctx, &mut h, tile_rect(1).center(), L);
        assert_eq!(h.clicked, [0, 1]);
        assert_eq!(h.open, [false, false]);
    }

    #[test]
    fn a_right_click_opens_the_drop_down_below_the_bar_and_a_second_one_closes_it() {
        let (ctx, mut h) = start();
        click(&ctx, &mut h, tile_rect(1).center(), R);
        assert_eq!(h.open, [false, true]);
        assert!(h.clicked.is_empty(), "a right click runs nothing");
        let r = menu_rect(&ctx, 1).expect("the drop-down is drawn");
        assert!(r.min.y >= BAR_BOTTOM - 0.5, "top {} is not over the bar", r.min.y);
        assert!(!r.intersects(tile_rect(1)), "not over the tile");
        assert!((r.min.x - tile_rect(1).min.x).abs() < 0.5, "left edge at the tile's");
        // the marker opens it too, and a second right click closes it
        click(&ctx, &mut h, marker(1), R);
        assert_eq!(h.open, [false, false]);
        click(&ctx, &mut h, marker(0), R);
        assert_eq!(h.open, [true, false]);
        // a right click on the other tile moves the drop-down there
        click(&ctx, &mut h, marker(1), R);
        assert_eq!(h.open, [false, true]);
    }

    #[test]
    fn the_drop_down_closes_on_a_click_outside_on_escape_and_after_a_choice() {
        let (ctx, mut h) = start();
        click(&ctx, &mut h, tile_rect(0).center(), R);
        assert!(h.open[0]);
        click(&ctx, &mut h, pos2(600.0, 400.0), L);
        assert!(!h.open[0], "a click outside closes it");

        click(&ctx, &mut h, tile_rect(0).center(), R);
        assert!(h.open[0]);
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        bar_frame(&ctx, &mut h, vec![esc]);
        bar_frame(&ctx, &mut h, vec![]);
        assert!(!h.open[0], "Esc closes it");

        click(&ctx, &mut h, tile_rect(0).center(), R);
        let r = menu_rect(&ctx, 0).unwrap();
        // the second row ("Two"): the rows are 22 high under the frame's margin
        let two = pos2(r.min.x + 60.0, r.min.y + r.height() / 2.0 + 11.0);
        click(&ctx, &mut h, two, L);
        assert_eq!(h.chosen, ["Two"]);
        assert!(!h.open[0], "choosing an entry closes it");
        assert!(h.clicked.is_empty());
    }

    #[test]
    fn the_drop_down_stays_inside_the_screen() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let t = Rect::from_min_size(pos2(760.0, 10.0), vec2(32.0, 32.0));
        assert_eq!(tile_menu_pos(t, 46.0, 200.0, screen), pos2(600.0, 46.0));
        assert_eq!(tile_menu_pos(t, 46.0, 20.0, screen), pos2(760.0, 46.0));
    }

    #[test]
    fn bar_is_centred_at_the_top_with_margin() {
        let c = canvas(1000.0);
        let b = bar_rect(c, 300.0);
        assert!((b.width() - 300.0).abs() < 1e-3);
        assert!((b.center().x - c.center().x).abs() < 1e-3);
        assert!((b.min.y - (c.min.y + hud::MARGIN)).abs() < 1e-3);
        assert!((b.height() - BAR_BOX_H).abs() < 1e-3);
    }

    #[test]
    fn bar_narrows_to_a_narrow_canvas() {
        let c = canvas(200.0);
        let b = bar_rect(c, 300.0);
        assert!((b.width() - (200.0 - 2.0 * hud::MARGIN)).abs() < 1e-3);
        assert!(b.min.x >= c.min.x && b.max.x <= c.max.x);
    }

    #[test]
    fn content_width_counts_tiles_and_separator() {
        assert!((content_width(0, 0) - 2.0 * hud::PAD).abs() < 1e-3);
        // one tile: just the tile and the padding
        assert!((content_width(1, 1) - (2.0 * hud::PAD + hud::T)).abs() < 1e-3);
        // two tiles with a separator (second group is a command group)
        let two = content_width(2, 1);
        assert!((two - (2.0 * hud::PAD + hud::T + hud::GAP + hud::T + 6.0)).abs() < 1e-3);
        // no separator when every item is a tool
        assert!((content_width(2, 2) - (2.0 * hud::PAD + hud::T + hud::GAP + hud::T)).abs() < 1e-3);
    }

    #[test]
    fn only_the_active_half_takes_clicks() {
        // the active half is live
        assert!(bar_live(Some(7), 7, None));
        // the other half is dimmed
        assert!(!bar_live(Some(7), 9, None));
        // the half whose press activated it waits for the release
        assert!(!bar_live(Some(7), 7, Some(7)));
        // a pending press of another half does not matter
        assert!(bar_live(Some(7), 7, Some(9)));
    }

    #[test]
    fn schematic_command_groups_keep_only_the_listed_commands() {
        let groups = cmd_groups(1);
        let names: Vec<&str> = groups.iter().map(|g| g.name).collect();
        assert_eq!(
            names,
            ["Annotate", "Library", "Simulate"],
            "Checks is gone (Validate is in Project), Reports too"
        );
        let cmds = |n: &str| groups.iter().find(|g| g.name == n).unwrap().cmds.iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(cmds("Annotate"), ["Annotate Schematics Quietly", "Reset Schematic Designators"]);
        assert_eq!(cmds("Library"), ["Update From Libraries...", "Update Selected From Libraries..."]);
        // Simulate exists, but nothing in it works yet: the tile is greyed and the drop-down entries are off
        assert!(cmds("Simulate").is_empty());
    }

    #[test]
    fn board_command_groups_follow_docs_ux_04() {
        let groups = cmd_groups(2);
        let names: Vec<&str> = groups.iter().map(|g| g.name).collect();
        assert_eq!(
            names,
            ["Libraries", "Rules", "Board Setup"],
            "Sync, Board & Stackup and Checks are gone; Layer Stack, Classes and Placement are one group"
        );
        let cmds = |n: &str| groups.iter().find(|g| g.name == n).unwrap().cmds.iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(cmds("Libraries"), ["Update From Libraries...", "Update Selected From Libraries..."]);
        assert_eq!(cmds("Rules"), ["Design Rule Check...", "Rules...", "Rule Wizard...", "Live DRC"]);
        assert_eq!(
            cmds("Board Setup"),
            ["Layer Stack Manager...", "Classes...", "Copy Room Format...", "Room Options..."]
        );
        let setup = groups.iter().find(|g| g.name == "Board Setup").unwrap();
        assert!(
            matches!(setup.icon, CI::Stack) && matches!(setup.cmds[0].icon, CI::Stack),
            "the group shows the Layer Stack Manager's icon"
        );
        let act = |g: &str, n: &str| (groups.iter().find(|x| x.name == g).unwrap().cmds.iter().find(|c| c.name == n).unwrap().act)();
        assert!(matches!(act("Libraries", "Update Selected From Libraries..."), Action::UpdateFromLibs(true)));
        assert!(matches!(act("Board Setup", "Room Options..."), Action::ProjectOptionsPage(None, "Rooms")));
        assert!(matches!(act("Board Setup", "Copy Room Format..."), Action::CopyRoomFormat(None)));
        assert!(matches!(act("Rules", "Live DRC"), Action::ToggleOnlineDrc));
        assert!(matches!(act("Board Setup", "Classes..."), Action::ClassExplorer));
        assert!(matches!(act("Board Setup", "Layer Stack Manager..."), Action::LayerStack));
        // the tile of a group runs its first command until another one is used: the sensible default
        let first = |g: &str| (groups.iter().find(|x| x.name == g).unwrap().cmds[0].act)();
        assert!(matches!(first("Libraries"), Action::UpdateFromLibs(false)));
        assert!(matches!(first("Rules"), Action::Drc));
        assert!(matches!(first("Board Setup"), Action::LayerStack));
    }

    /// Every command of the board and schematic bars before the regrouping (tool groups and command
    /// groups, by name) is still on the bar, except the ones that moved to the Project menu (Update Schematics,
    /// Import Changes); Fit Document is new on both bars.
    #[test]
    fn the_regrouped_bars_lose_no_entry() {
        fn all(kind: u8) -> Vec<(String, String)> {
            let mut out: Vec<(String, String)> = if kind == 2 {
                toolbar_pcb::groups(None, false)
                    .iter()
                    .flat_map(|g| g.entries.iter().map(|e| (g.name.to_string(), e.name.clone())))
                    .collect()
            } else {
                toolbar_sch::groups(&[], &[])
                    .iter()
                    .flat_map(|g| g.entries.iter().map(|e| (g.name.to_string(), e.name.to_string())))
                    .collect()
            };
            out.extend(
                cmd_groups(kind)
                    .iter()
                    .flat_map(|g| g.cmds.iter().map(|c| (g.name.to_string(), c.name.to_string()))),
            );
            out
        }
        let board = all(2);
        let names: Vec<&str> = board.iter().map(|(_, n)| n.as_str()).collect();
        let before = [
            "Update From Libraries...",
            "Update Selected From Libraries...",
            "Rules...",
            "Rule Wizard...",
            "Classes...",
            "Create xSignals From Selected Components",
            "Layer Stack Manager...",
            "Set Origin",
            "Reset Origin",
            "Copy Room Format...",
            "Room Options...",
            "Design Rule Check...",
            "Live DRC",
            "Select / Move",
            "Interactive Routing",
        ];
        for n in before {
            assert!(names.contains(&n), "{n} was lost from the board bar");
        }
        for gone in ["Update Schematics", "Import Changes"] {
            assert!(!names.contains(&gone), "{gone} is in the Project menu now");
        }
        // each command is listed once (Rules... was in both Rules and Checks)
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "an entry is listed twice: {names:?}");
        // where they went
        let group_of = |n: &str| board.iter().find(|(_, e)| e == n).map(|(g, _)| g.as_str()).unwrap();
        assert_eq!(group_of("Fit Document"), "Select");
        assert_eq!(group_of("Set Origin"), "Select");
        assert_eq!(group_of("Reset Origin"), "Select");
        assert_eq!(group_of("Create xSignals From Selected Components"), "Routing");
        assert_eq!(group_of("Design Rule Check..."), "Rules");
        assert_eq!(group_of("Live DRC"), "Rules");
        assert_eq!(group_of("Layer Stack Manager..."), "Board Setup");
        assert_eq!(group_of("Classes..."), "Board Setup");
        assert_eq!(group_of("Copy Room Format..."), "Board Setup");
        assert_eq!(group_of("Room Options..."), "Board Setup");
        // the whole bar, left to right
        let mut order: Vec<String> = toolbar_pcb::groups(None, false).iter().map(|g| g.name.to_string()).collect();
        order.extend(cmd_groups(2).iter().map(|g| g.name.to_string()));
        assert_eq!(
            order,
            [
                "Select",
                "Routing",
                "Via/Hole",
                "Polygon",
                "Measure",
                "Text",
                "Line/Graphics",
                "Libraries",
                "Rules",
                "Board Setup"
            ]
        );

        let sch = all(1);
        let sel: Vec<&str> = sch.iter().filter(|(g, _)| g == "Select").map(|(_, n)| n.as_str()).collect();
        assert_eq!(sel, ["Select / Move", "Fit Document"]);
        let fit = toolbar_sch::groups(&[], &[])
            .into_iter()
            .find(|g| g.name == "Select")
            .unwrap()
            .entries
            .remove(1);
        assert!(
            matches!(toolbar_sch::action_of(&fit), Some(Action::Fit(crate::sheet::Fit::Paper))),
            "View > Fit Document"
        );
        let mut order: Vec<String> = toolbar_sch::groups(&[], &[]).iter().map(|g| g.name.to_string()).collect();
        order.extend(cmd_groups(1).iter().map(|g| g.name.to_string()));
        assert_eq!(
            order,
            [
                "Select",
                "Wiring",
                "Power",
                "Sheet Symbol",
                "Directives",
                "Text",
                "Graphics",
                "Annotate",
                "Library",
                "Simulate"
            ]
        );
    }

    /// Create xSignals From Selected Components is greyed (not "not built") until exactly two components are selected.
    #[test]
    fn create_xsignals_needs_two_selected_components() {
        let find = |two: bool| {
            let mut g = toolbar_pcb::groups(None, two).into_iter().find(|g| g.name == "Routing").unwrap();
            let i = g.entries.iter().position(|e| e.name == "Create xSignals From Selected Components").unwrap();
            g.entries.remove(i)
        };
        let off = find(false);
        assert!(off.act.is_some() && !off.enabled, "built, but off without the selection");
        assert!(find(true).enabled);
        assert_eq!(
            toolbar_pcb::groups(None, false).iter().flat_map(|g| &g.entries).filter(|e| !e.enabled).count(),
            1,
            "only xSignals is off"
        );
    }

    /// The drop-downs list the same commands as the groups, plus the greyed ones: the schematic's Annotate, Library
    /// and Simulate, the board's Libraries, Rules and Board Setup.
    #[test]
    fn the_drop_downs_list_the_bar_commands() {
        let rows = |kind: u8, name: &str| -> Vec<String> {
            let ctx = egui::Context::default();
            let c = Ctx {
                has_sel: false,
                online_drc: true,
                room_copy: false,
                sel_fps: 0,
                power: vec![],
                power_hidden: vec![],
            };
            crate::ui_kit::setup_fonts(&ctx);
            let mut out = vec![];
            let shapes = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut acts = vec![];
                    body(kind, name, ui, &mut acts, &c);
                });
            });
            for s in shapes.shapes {
                if let egui::epaint::Shape::Text(t) = s.shape {
                    out.push(t.galley.text().to_string());
                }
            }
            out
        };
        let has = |kind: u8, name: &str, want: &[&str], gone: &[&str]| {
            let got = rows(kind, name);
            for w in want {
                assert!(got.iter().any(|g| g == w), "{name}: {w} missing in {got:?}");
            }
            for w in gone {
                assert!(!got.iter().any(|g| g == w), "{name}: {w} still listed");
            }
        };
        has(
            1,
            "Annotate",
            &["Annotate Schematics Quietly", "Reset Schematic Designators"],
            &["Increment Part Number"],
        );
        has(
            1,
            "Library",
            &["Update From Libraries...", "Update Selected From Libraries..."],
            &["Parameter Manager...", "Make Schematic Library"],
        );
        has(
            2,
            "Libraries",
            &["Update From Libraries...", "Update Selected From Libraries..."],
            &["Make PCB Library", "Update Schematics in P", "Import Changes From P"],
        );
        has(
            2,
            "Rules",
            &["Design Rule Check...", "Rules...", "Rule Wizard...", "Live DRC"],
            &["Classes...", "Create xSignals From Selected Components", "Online DRC"],
        );
        has(
            2,
            "Board Setup",
            &["Layer Stack Manager...", "Classes...", "Copy Room Format...", "Room Options..."],
            &["Set Origin", "Reset Origin", "Define Board Size...", "Rules...", "Place Component..."],
        );
        // in that order, Layer Stack Manager first (the tile's default)
        let setup = rows(2, "Board Setup");
        let at = |n: &str| setup.iter().position(|r| r == n).unwrap();
        assert!(
            at("Layer Stack Manager...") < at("Classes...")
                && at("Classes...") < at("Copy Room Format...")
                && at("Copy Room Format...") < at("Room Options..."),
            "{setup:?}"
        );
        // Design Rule Check is the first row of Rules
        let rules = rows(2, "Rules");
        assert_eq!(rules.first().map(String::as_str), Some("Design Rule Check..."));
    }
}
