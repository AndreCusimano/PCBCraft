//! The schematic tool groups of the document toolbar: the drop-downs of the reference's Active Bar
//! (reference INDEX §4.4). The groups, their order and the names of their entries follow the
//! reference. Each entry has a painted icon (`cmd_icons.rs`) and the shortcut of its command in
//! `keys.rs`; it runs a schematic tool or command. Entries this version doesn't have yet are greyed.
//!
//! A group's tile shows the entry of the active tool when that tool belongs to the group, else the
//! entry run last from the group, else the first entry. Clicking the tile runs the shown entry.

use super::cmd_icons::{self, CI};
use super::draw_cmds;
use super::TipIf;
use super::*;
use crate::keys;
use crate::model::SymbolDef;
use crate::power_ports;
use crate::project::projlib_ops::static_name;
use crate::sheet::{sym_icon, ObjTool, Tool};
use crate::ui_kit;
use eframe::egui::{self, pos2, vec2, Rect};

/// What an entry does when it is run.
#[derive(Clone, Copy)]
pub(super) enum Run {
    /// Sets a schematic tool (`Action::SetTool`).
    Tool(Tool),
    /// Runs the command the function returns.
    Act(fn() -> Action),
    /// Places the power port symbol of this name (`Action::PlacePower`): a built-in, an edited built-in or a user symbol.
    Place(&'static str),
}

/// What an entry shows: one of the painted icons, or the drawing of a power port symbol (`sym_icon`, no texts).
#[derive(Clone)]
pub(super) enum Art {
    Icon(CI),
    Symbol(Box<SymbolDef>),
}

/// One entry of a group.
#[derive(Clone)]
pub(super) struct Entry {
    pub name: &'static str,
    /// Command id in `keys::COMMANDS` for the shortcut shown ("" = none).
    pub id: &'static str,
    pub icon: Art,
    /// None: this version doesn't have it yet (greyed).
    pub run: Option<Run>,
    /// Works only with a selection.
    pub sel: bool,
}

/// A tool group of the schematic toolbar.
pub(super) struct Group {
    pub name: &'static str,
    pub entries: Vec<Entry>,
}

fn tool(name: &'static str, id: &'static str, icon: CI, t: Tool) -> Entry {
    Entry {
        name,
        id,
        icon: Art::Icon(icon),
        run: Some(Run::Tool(t)),
        sel: false,
    }
}

fn obj(name: &'static str, id: &'static str, o: ObjTool) -> Entry {
    tool(name, id, CI::Obj(o), Tool::Obj(o))
}

fn act(name: &'static str, id: &'static str, icon: CI, f: fn() -> Action, sel: bool) -> Entry {
    Entry {
        name,
        id,
        icon: Art::Icon(icon),
        run: Some(Run::Act(f)),
        sel,
    }
}

/// A power port of the drop-down: the built-in symbol `sym` (see `SYMBOL_NAMES`), drawn as its bare shape. A placed
/// port takes the default net of its symbol (VCC for the power shapes, GND for the ground shapes); the net is set
/// afterwards in Properties. An edited built-in places its edited drawing (`Action::PlacePower`). The entry shows the
/// symbol's own drawing (`power_ports::resolve`: the edited one when there is one).
fn power(name: &'static str, id: &'static str, sym: &'static str, user: &[SymbolDef]) -> Entry {
    power_entry(name, id, sym, power_ports::resolve(sym, user))
}

/// A power port entry that places `sym` (its name) and shows `def`, the symbol it places.
fn power_entry(name: &'static str, id: &'static str, sym: &'static str, def: Option<SymbolDef>) -> Entry {
    Entry {
        name,
        id,
        icon: def.map_or(Art::Icon(CI::Ui(Icon::Gear)), |d| Art::Symbol(Box::new(d))),
        run: Some(Run::Place(sym)),
        sel: false,
    }
}

/// The action an enabled entry runs.
pub(super) fn action_of(e: &Entry) -> Option<Action> {
    match e.run? {
        Run::Tool(t) => Some(Action::SetTool(t)),
        Run::Act(f) => Some(f()),
        Run::Place(sym) => Some(Action::PlacePower(sym)),
    }
}

/// The groups of the schematic bar, in bar order. `user` are the user power symbols (Customize...), listed in the
/// Power group after its built-in entries; `hidden` are the built-in power ports the user hid (`power_ports::shown`).
pub(super) fn groups(user: &[SymbolDef], hidden: &[String]) -> Vec<Group> {
    use ObjTool as O;
    let builtin = [
        power("Place GND power port", "place.ground", "Ground Port", user),
        power("Place Bar power port", "place.power", "Power Port", user),
        power("Place Arrow power port", "", "Arrow Port", user),
        power("Place Wave power port", "", "Wave Port", user),
        power("Place Circle power port", "", "Circle Port", user),
        power("Place Signal Ground power port", "", "Signal Ground", user),
        power("Place Earth power port", "", "Earth Port", user),
    ];
    // A hidden built-in leaves the group unless the user drew it (an edited one stays, see `power_ports::shown`).
    let mut entries: Vec<Entry> = builtin
        .into_iter()
        .filter(|e| match e.run {
            Some(Run::Place(n)) => !(hidden.iter().any(|h| h == n) && !user.iter().any(|u| u.name == n)),
            _ => true,
        })
        .collect();
    for d in user.iter().filter(|d| !power_ports::is_builtin(&d.name) && d.power.is_some()) {
        entries.push(power_entry(static_name(&d.name), "", static_name(&d.name), Some(d.clone())));
    }
    // The test point is a part (designator TP?, its net's name as comment), placed like any part; its icon is its symbol.
    let tp = crate::model::test_point::TEST_POINT;
    entries.push(Entry {
        name: "Test Point",
        id: "",
        icon: Art::Symbol(Box::new(crate::model::builtin_symbol(tp).expect("built-in test point"))),
        run: Some(Run::Tool(Tool::Place(tp))),
        sel: false,
    });
    entries.push(act("Customize...", "", CI::Ui(Icon::Gear), || Action::PowerSymbolsDialog, false));
    vec![
        Group {
            name: "Select",
            entries: vec![
                tool("Select / Move", "", CI::Tool(Tool::Select), Tool::Select),
                // View > Fit Document (the sheet's paper).
                act(
                    "Fit Document",
                    "view.fit_doc_sch",
                    CI::Ui(Icon::ZoomArea),
                    || Action::Fit(crate::sheet::Fit::Paper),
                    false,
                ),
            ],
        },
        Group {
            name: "Wiring",
            entries: vec![
                tool("Wire", "place.wire", CI::Tool(Tool::Wire), Tool::Wire),
                obj("Bus", "", O::Bus),
                obj("Bus Entry", "", O::BusEntry),
                tool("Net Label", "place.net_label", CI::Tool(Tool::Label), Tool::Label),
                // From Edit (always enabled there); the wire icon is reused.
                act("Break Wire", "", CI::Ui(Icon::Wire), || Action::BreakWire, false),
            ],
        },
        Group { name: "Power", entries },
        // Sheet entries are not placed by hand any more: a component sheet takes its entries from the ports of
        // the document it links. The group keeps the component sheet and the port.
        Group {
            name: "Sheet Symbol",
            entries: vec![obj("Component Sheet", "", O::SheetSymbol), obj("Port", "place.port", O::Port)],
        },
        Group {
            name: "Directives",
            entries: vec![
                tool("Parameter Set", "", CI::Directive(power_ports::PARAM_SET), Tool::Obj(O::ParamSet)),
                tool("Generic No ERC", "", CI::Directive(power_ports::NO_ERC), Tool::Obj(O::NoErc)),
                tool("Differential Pair", "", CI::Directive(power_ports::DIFF_PAIR), Tool::Obj(O::DiffPairMark)),
                act("Customize...", "", CI::Ui(Icon::Gear), || Action::DirectivesDialog, false),
            ],
        },
        Group {
            name: "Text",
            entries: vec![obj("Text", "", O::Text), obj("Note", "", O::Note)],
        },
        // The drawing commands of every canvas, in their one order and with their one set of icons (`draw_cmds`).
        Group {
            name: "Graphics",
            entries: draw_cmds::ALL
                .iter()
                .map(|&c| Entry {
                    name: c.name(),
                    id: "",
                    icon: Art::Icon(CI::Draw(c)),
                    run: Some(Run::Tool(c.sheet_tool())),
                    sel: false,
                })
                .collect(),
        },
    ]
}

/// Keeps the "last used" entry of each group in egui's temporary memory.
fn last_id(name: &str) -> egui::Id {
    egui::Id::new(("toolbar_sch_last", name))
}

/// The shortcut of the command `id` in `keys.rs` ("" when there is none).
/// The shortcut shown for a command of the bar: the key the person set (Preferences > Shortcut Keys), else the default.
pub(super) fn shortcut(id: &str) -> String {
    if id.is_empty() {
        return String::new();
    }
    keys::find(id).map_or(String::new(), |c| ui_kit::menu_keys_for(c.label, c.default))
}

/// The entry that runs the active tool, when the active tool belongs to the group.
pub(super) fn active_entry(g: &Group, cur: Option<TbTool>) -> Option<usize> {
    let Some(TbTool::S(cur)) = cur else { return None };
    g.entries.iter().position(|e| match e.run {
        Some(Run::Tool(t)) => t == cur,
        Some(Run::Place(sym)) => cur == Tool::Place(sym),
        _ => false,
    })
}

/// The entry a group's tile shows: the active tool's entry, else the one run last, else the first.
pub(super) fn shown_index(g: &Group, cur: Option<TbTool>, last: Option<usize>) -> usize {
    active_entry(g, cur).or(last.filter(|i| *i < g.entries.len())).unwrap_or(0)
}

/// Runs entry `i` of the group and remembers it as the one the tile shows.
fn run_entry(ctx: &egui::Context, g: &Group, i: usize, acts: &mut Vec<Action>) {
    let Some(a) = action_of(&g.entries[i]) else { return };
    acts.push(a);
    ctx.data_mut(|d| d.insert_temp(last_id(g.name), i));
}

/// Paints an entry's icon centred on `c`: the icon the menus give its name (`named_icons`, so Fit Document looks as in
/// View and on the board bar), else its painted icon, or the drawing of its power port symbol in the power colour.
fn paint_entry(p: &egui::Painter, c: egui::Pos2, name: &str, icon: &Art) {
    match icon {
        Art::Icon(i) => {
            if !crate::named_icons::paint(p, Rect::from_center_size(c, vec2(16.0, 16.0)), name) {
                cmd_icons::paint(p, c, *i)
            }
        }
        Art::Symbol(def) => sym_icon::paint_symbol_icon(p, Rect::from_center_size(c, vec2(18.0, 18.0)), def, cmd_icons::RED),
    }
}

/// The drop-down of a group: one row per entry, with its icon and its shortcut.
fn entries_body(ui: &mut egui::Ui, g: &Group, acts: &mut Vec<Action>, has_sel: bool) {
    ui.set_min_width(250.0);
    for (i, e) in g.entries.iter().enumerate() {
        let enabled = e.run.is_some() && (!e.sel || has_sel);
        let keys = shortcut(e.id);
        let at = ui.next_widget_position();
        let clicked = if e.run.is_none() {
            ui_kit::menu_row_off(ui, None, e.name, &keys);
            false
        } else {
            ui_kit::menu_row(ui, None, None, e.name, &keys, enabled)
        };
        let slot = Rect::from_center_size(pos2(at.x + 16.0, at.y + 11.0), vec2(18.0, 18.0));
        paint_entry(ui.painter(), slot.center(), e.name, &e.icon);
        if !enabled {
            ui.painter().rect_filled(slot.expand(1.0), 0.0, ui.visuals().window_fill.gamma_multiply(0.65));
        }
        if clicked {
            run_entry(ui.ctx(), g, i, acts);
        }
    }
}

/// The drop-down body of the group called `name` (used by the "»" overflow menu). False when
/// there is no such group.
pub(super) fn body(name: &str, ui: &mut egui::Ui, acts: &mut Vec<Action>, has_sel: bool, user: &[SymbolDef], hidden: &[String]) -> bool {
    match groups(user, hidden).iter().find(|g| g.name == name) {
        Some(g) => {
            entries_body(ui, g, acts, has_sel);
            true
        }
        None => false,
    }
}

/// What the group tiles of the bar need to know: the active tool and whether there is a selection.
#[derive(Clone, Copy)]
pub(super) struct BarState {
    pub cur: Option<TbTool>,
    pub has_sel: bool,
}

/// Draws the tile of a group (its shown entry, run on click) with the group's drop-down.
/// The tile `r` (id `id`) is in a bar whose bottom edge is at `bottom`; its drop-down follows [`tile_menu`].
pub(super) fn group_tile(ui: &mut egui::Ui, g: &Group, r: Rect, bottom: f32, id: egui::Id, st: BarState, acts: &mut Vec<Action>) {
    let BarState { cur, has_sel } = st;
    let last: Option<usize> = ui.ctx().data(|d| d.get_temp(last_id(g.name)));
    let k = shown_index(g, cur, last);
    let e = &g.entries[k];
    let enabled = e.run.is_some() && (!e.sel || has_sel);
    let TileMenu { resp, clicked, open } = tile_menu(ui, r, bottom, id, false, &mut |ui| entries_body(ui, g, acts, has_sel));
    let selected = active_entry(g, cur).is_some();
    tile(ui, r, selected, enabled, resp.hovered() || open, true, |p, c| {
        paint_entry(p, c, e.name, &e.icon)
    });
    let keys = shortcut(e.id);
    let tip = match (e.run.is_some(), keys.is_empty()) {
        (false, _) => format!("{} - {}", e.name, ui_kit::NOT_BUILT),
        (true, true) => e.name.to_string(),
        (true, false) => format!("{}  ({keys})", e.name),
    };
    resp.tip_if(ui.is_enabled(), tip);
    if clicked && enabled {
        run_entry(ui.ctx(), g, k, acts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_symbol, PowerStyle};

    fn names() -> Vec<&'static str> {
        groups(&[], &[]).iter().map(|g| g.name).collect()
    }

    /// The three directives' tool icons name their definitions (painted from the effective drawing, `CI::Directive`).
    #[test]
    fn the_directive_tools_carry_their_definitions_as_icons() {
        let dirs = groups(&[], &[]).into_iter().find(|g| g.name == "Directives").unwrap();
        let icons: Vec<&str> = dirs
            .entries
            .iter()
            .take(3)
            .map(|e| match &e.icon {
                Art::Icon(CI::Directive(n)) => *n,
                _ => "not a directive icon",
            })
            .collect();
        assert_eq!(icons, ["Parameter Set", "Generic No ERC", "Differential Pair"]);
        assert!(dirs.entries.iter().take(3).all(|e| e.run.is_some()), "each one is a tool");
    }

    /// Draws the Wiring tile (32 square at 40, 14 in a bar ending at y 50) with `events`; returns the actions it pushed
    /// and whether its drop-down is open.
    fn wiring_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> (Vec<Action>, bool) {
        let g = groups(&[], &[]).into_iter().find(|g| g.name == "Wiring").unwrap();
        let mut acts = vec![];
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let id = egui::Id::new("wiring_tile");
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let st = BarState { cur: None, has_sel: false };
                    group_tile(ui, &g, Rect::from_min_size(pos2(40.0, 14.0), vec2(32.0, 32.0)), 50.0, id, st, &mut acts);
                });
            },
        );
        let open = egui::menu::BarState::load(ctx, egui::Id::new("toolbar_tile_menu"))
            .as_ref()
            .is_some_and(|m| m.id == id);
        (acts, open)
    }

    fn wiring_click(ctx: &egui::Context, at: egui::Pos2, b: egui::PointerButton) -> (Vec<Action>, bool) {
        let ev = |down| egui::Event::PointerButton {
            pos: at,
            button: b,
            pressed: down,
            modifiers: Default::default(),
        };
        let mut acts = vec![];
        for evs in [vec![egui::Event::PointerMoved(at)], vec![ev(true)], vec![ev(false)], vec![]] {
            acts.extend(wiring_frame(ctx, evs).0);
        }
        (acts, wiring_frame(ctx, vec![]).1)
    }

    #[test]
    fn a_group_tile_runs_its_entry_on_a_left_click_and_drops_down_below_the_bar_on_a_right_click() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        wiring_frame(&ctx, vec![]);
        // left click on the ▾ marker: the shown entry (Wire) runs, no menu
        let (acts, open) = wiring_click(&ctx, pos2(67.0, 42.0), egui::PointerButton::Primary);
        assert_eq!(acts.len(), 1);
        assert!(matches!(acts[0], Action::SetTool(Tool::Wire)), "the Wire tool");
        assert!(!open);
        // right click on the icon: the drop-down opens under the bar
        let (acts, open) = wiring_click(&ctx, pos2(52.0, 28.0), egui::PointerButton::Secondary);
        assert!(acts.is_empty() && open);
        let r = ctx.memory(|m| m.area_rect(egui::Id::new("wiring_tile").with("__menu"))).unwrap();
        assert!(r.min.y >= 50.0 - 0.5 && (r.min.x - 40.0).abs() < 0.5, "{r:?}");
    }

    #[test]
    fn groups_follow_the_reference_order() {
        assert_eq!(names(), ["Select", "Wiring", "Power", "Sheet Symbol", "Directives", "Text", "Graphics"]);
        let entries = |n: &str| {
            groups(&[], &[])
                .into_iter()
                .find(|g| g.name == n)
                .unwrap()
                .entries
                .iter()
                .map(|e| e.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(entries("Select"), ["Select / Move", "Fit Document"]);
        assert_eq!(entries("Wiring"), ["Wire", "Bus", "Bus Entry", "Net Label", "Break Wire"]);
        assert_eq!(entries("Sheet Symbol"), ["Component Sheet", "Port"]);
        assert_eq!(entries("Directives"), ["Parameter Set", "Generic No ERC", "Differential Pair", "Customize..."]);
        assert_eq!(entries("Text"), ["Text", "Note"]);
        assert_eq!(
            entries("Graphics"),
            ["Line", "Rectangle", "Arc", "Elliptical Arc", "Circle", "Ellipse", "Bezier", "Image"]
        );
        assert_eq!(
            entries("Power"),
            [
                "Place GND power port",
                "Place Bar power port",
                "Place Arrow power port",
                "Place Wave power port",
                "Place Circle power port",
                "Place Signal Ground power port",
                "Place Earth power port",
                "Test Point",
                "Customize...",
            ]
        );
    }

    /// The Graphics group is the shared list of drawing commands: its order, its icons and the tools they run.
    #[test]
    fn the_graphics_group_lists_the_shared_drawing_commands() {
        let g = groups(&[], &[]).into_iter().find(|g| g.name == "Graphics").unwrap();
        assert_eq!(g.entries.len(), draw_cmds::ALL.len());
        for (e, c) in g.entries.iter().zip(draw_cmds::ALL) {
            assert_eq!(e.name, c.name());
            assert!(matches!(e.icon, Art::Icon(CI::Draw(d)) if d == c), "{} is not painted by draw_cmds", e.name);
            assert!(matches!(action_of(e), Some(Action::SetTool(t)) if t == c.sheet_tool()), "{}", e.name);
        }
        // The old separate tools are gone from the bar.
        let tools: Vec<Tool> = g
            .entries
            .iter()
            .filter_map(|e| if let Some(Run::Tool(t)) = e.run { Some(t) } else { None })
            .collect();
        for old in [ObjTool::Polygon, ObjTool::RoundRect] {
            assert!(!tools.contains(&Tool::Obj(old)), "{old:?} is still listed");
        }
    }

    #[test]
    fn power_entries_are_bare_shapes_without_net_names() {
        let power = groups(&[], &[]).into_iter().find(|g| g.name == "Power").unwrap().entries;
        assert_eq!(power.len(), 9, "seven shapes, the test point and Customize...");
        for e in power.iter().take(7) {
            assert!(matches!(e.icon, Art::Symbol(_)), "{} is not drawn from its symbol", e.name);
            for net in ["VCC", "+12", "+5", "-5"] {
                assert!(!e.name.contains(net), "{}", e.name);
            }
        }
    }

    fn user_sym(name: &str, style: PowerStyle) -> SymbolDef {
        SymbolDef {
            name: name.into(),
            power: Some(style),
            ..power_ports::new_symbol(&[])
        }
    }

    #[test]
    fn the_power_group_lists_built_ins_then_user_symbols_then_customize() {
        let user = [user_sym("VBUS", PowerStyle::Port), user_sym("AGND", PowerStyle::Ground)];
        let power = groups(&user, &[]).into_iter().find(|g| g.name == "Power").unwrap().entries;
        let names: Vec<&str> = power.iter().map(|e| e.name).collect();
        assert_eq!(
            names[..7],
            [
                "Place GND power port",
                "Place Bar power port",
                "Place Arrow power port",
                "Place Wave power port",
                "Place Circle power port",
                "Place Signal Ground power port",
                "Place Earth power port"
            ]
        );
        assert_eq!(names[7..], ["VBUS", "AGND", "Test Point", "Customize..."]);
        assert!(matches!(action_of(&power[7]), Some(Action::PlacePower("VBUS"))));
        let Art::Symbol(ground) = &power[8].icon else {
            panic!("a user power port is drawn from its symbol")
        };
        assert_eq!(ground.name, "AGND");
        assert!(matches!(action_of(&power[10]), Some(Action::PowerSymbolsDialog)));
    }

    /// The Directives group ends with Customize..., which opens the Power Ports & Directives window on its Directives
    /// tab (the Power group's opens it on Power Ports).
    #[test]
    fn the_directives_customize_opens_the_directives_tab() {
        let g = groups(&[], &[]).into_iter().find(|g| g.name == "Directives").unwrap();
        let last = g.entries.last().unwrap();
        assert_eq!(last.name, "Customize...");
        assert!(matches!(action_of(last), Some(Action::DirectivesDialog)));
        let ctx = egui::Context::default();
        let mut app = crate::app::WorkbenchApp::new_headless();
        app.run(Action::DirectivesDialog, &ctx);
        let Some(Dialog::PowerSymbols(d)) = app.dialog.as_ref() else {
            panic!("the window is open")
        };
        assert_eq!(d.tab, crate::app::dlg_power_symbols::Tab::Directives);
        app.dialog = None;
        app.run(Action::PowerSymbolsDialog, &ctx);
        let Some(Dialog::PowerSymbols(d)) = app.dialog.as_ref() else {
            panic!("the window is open")
        };
        assert_eq!(d.tab, crate::app::dlg_power_symbols::Tab::Power);
    }

    #[test]
    fn an_edited_built_in_keeps_its_slot_and_places_by_name() {
        let mut edited = builtin_symbol("Arrow Port").unwrap();
        edited.default_value = "+3V3".into();
        let power = groups(std::slice::from_ref(&edited), &[])
            .into_iter()
            .find(|g| g.name == "Power")
            .unwrap()
            .entries;
        assert_eq!(
            power.len(),
            9,
            "the seven built-in slots, the test point and Customize...: the override adds no entry"
        );
        assert!(matches!(action_of(&power[2]), Some(Action::PlacePower("Arrow Port"))));
        assert!(matches!(action_of(&power[8]), Some(Action::PowerSymbolsDialog)));
    }

    #[test]
    fn a_placed_power_shape_takes_vcc_or_gnd_by_its_style() {
        for e in groups(&[], &[]).into_iter().find(|g| g.name == "Power").unwrap().entries {
            // Customize... runs the dialog; the test point is a part (its own test).
            if e.run.is_some_and(|r| matches!(r, Run::Act(_) | Run::Tool(_))) {
                continue;
            }
            let Some(Run::Place(sym)) = e.run else {
                panic!("{} does not place a symbol", e.name)
            };
            let def = builtin_symbol(sym).unwrap();
            let want = match def.power {
                Some(PowerStyle::Ground) => "GND",
                Some(PowerStyle::Power) => "VCC",
                other => panic!("{sym} is not a power object: {other:?}"),
            };
            assert_eq!(def.default_value, want, "{}", e.name);
        }
    }

    #[test]
    fn every_enabled_entry_maps_to_an_existing_action() {
        for g in groups(&[], &[]) {
            for e in &g.entries {
                match e.run {
                    None => assert!(action_of(e).is_none(), "{} is greyed", e.name),
                    Some(Run::Place(sym)) => assert!(matches!(action_of(e), Some(Action::PlacePower(s)) if s == sym), "{}", e.name),
                    Some(Run::Tool(t)) => assert!(matches!(action_of(e), Some(Action::SetTool(x)) if x == t), "{}", e.name),
                    Some(Run::Act(_)) => assert!(action_of(e).is_some(), "{}", e.name),
                }
            }
        }
    }

    #[test]
    fn shortcuts_come_from_keys_rs() {
        let wire = groups(&[], &[]).into_iter().find(|g| g.name == "Wiring").unwrap().entries[0].clone();
        assert_eq!(shortcut(wire.id), "Ctrl+W");
        assert_eq!(shortcut(""), "");
        for g in groups(&[], &[]) {
            for e in g.entries {
                assert!(e.id.is_empty() || keys::find(e.id).is_some(), "{}: no command {}", e.name, e.id);
            }
        }
    }

    #[test]
    fn tile_shows_the_active_tool_then_the_last_used_entry() {
        let wiring = groups(&[], &[]).into_iter().find(|g| g.name == "Wiring").unwrap();
        // no active tool of the group: the entry used last, else the first
        assert_eq!(shown_index(&wiring, None, None), 0);
        assert_eq!(shown_index(&wiring, None, Some(2)), 2);
        assert_eq!(shown_index(&wiring, Some(TbTool::S(Tool::Select)), Some(3)), 3);
        // a stale memory past the end of the group is ignored
        assert_eq!(shown_index(&wiring, None, Some(9)), 0);
        // the active tool of the group wins over the memory
        assert_eq!(shown_index(&wiring, Some(TbTool::S(Tool::Obj(ObjTool::Bus))), Some(3)), 1);
        assert_eq!(active_entry(&wiring, Some(TbTool::S(Tool::Label))), Some(3));
        assert_eq!(active_entry(&wiring, Some(TbTool::S(Tool::Select))), None);
    }

    #[test]
    fn hidden_builtins_leave_the_power_group_but_an_edited_one_stays() {
        use crate::model::builtin_symbol;
        let hidden = vec!["Earth Port".to_string(), "Ground Port".to_string()];
        let names = |g: &[SymbolDef], h: &[String]| {
            groups(g, h)
                .into_iter()
                .find(|g| g.name == "Power")
                .unwrap()
                .entries
                .iter()
                .map(|e| e.name)
                .collect::<Vec<_>>()
        };
        let all = names(&[], &[]);
        assert!(all.contains(&"Place Earth power port"));
        let shown = names(&[], &hidden);
        assert!(!shown.contains(&"Place Earth power port"));
        assert!(!shown.contains(&"Place GND power port"));
        assert!(shown.contains(&"Place Bar power port"));
        // an edited Ground Port keeps its place
        let mut edited = builtin_symbol("Ground Port").unwrap();
        edited.default_value = "PGND".into();
        assert!(names(std::slice::from_ref(&edited), &hidden).contains(&"Place GND power port"));
        // none of the non-standard built-ins is in the group
        for n in power_ports::NOT_LISTED {
            assert!(!all.iter().any(|e| e.contains(n)));
        }
    }

    /// The shapes a closure paints on the background layer.
    fn painted_by(paint: impl FnOnce(&egui::Painter)) -> Vec<eframe::egui::Shape> {
        let ctx = egui::Context::default();
        let raw = eframe::egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0))),
            ..Default::default()
        };
        let mut out = vec![];
        let mut paint = Some(paint);
        let _ = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(eframe::egui::LayerId::background());
            if let Some(f) = paint.take() {
                f(&painter);
            }
            out = ctx.graphics(|g| {
                g.get(eframe::egui::LayerId::background())
                    .map(|l| l.all_entries().map(|c| c.shape.clone()).collect())
                    .unwrap_or_default()
            });
        });
        out
    }

    #[test]
    fn fit_document_shows_the_view_menu_icon_and_no_other_entry_changes() {
        let rect = Rect::from_center_size(pos2(100.0, 100.0), vec2(16.0, 16.0));
        let named: Vec<&str> = groups(&[], &[])
            .iter()
            .flat_map(|g| g.entries.iter())
            .filter(|e| matches!(e.icon, Art::Icon(_)))
            .filter(|e| {
                !painted_by(|p| {
                    crate::named_icons::paint(p, rect, e.name);
                })
                .is_empty()
            })
            .map(|e| e.name)
            .collect();
        assert_eq!(named, ["Fit Document"], "only Fit Document takes its icon from the menus");
        let fit = groups(&[], &[]).into_iter().flat_map(|g| g.entries).find(|e| e.name == "Fit Document").unwrap();
        let ours = painted_by(|p| paint_entry(p, rect.center(), fit.name, &fit.icon));
        let menu = painted_by(|p| {
            crate::named_icons::paint(p, rect, "Fit Document");
        });
        assert_eq!(format!("{ours:?}"), format!("{menu:?}"));
    }

    #[test]
    fn every_power_entry_is_painted_from_its_symbol_and_no_text_is_drawn() {
        let mut user = user_sym("VBUS", PowerStyle::Port);
        user.graphics.push(SymGraphic::Circle {
            c: [0.0, -5.0],
            r: 3.0,
            filled: false,
            style: Default::default(),
        });
        let power = groups(std::slice::from_ref(&user), &[])
            .into_iter()
            .find(|g| g.name == "Power")
            .unwrap()
            .entries;
        for e in power.iter().filter(|e| matches!(e.run, Some(Run::Place(_)))) {
            let Art::Symbol(def) = &e.icon else {
                panic!("{} is not drawn from its symbol", e.name)
            };
            let shapes = painted_by(|p| paint_entry(p, pos2(100.0, 100.0), e.name, &e.icon));
            assert!(!shapes.is_empty(), "{} paints nothing", e.name);
            assert!(shapes.iter().all(|s| !matches!(s, eframe::egui::Shape::Text(_))), "{} paints a text", e.name);
            let Some(Run::Place(sym)) = e.run else {
                panic!("{} does not place a symbol", e.name)
            };
            assert_eq!(def.name, sym, "the entry shows the symbol it places");
        }
        // The user circle is part of the drawing the entry shows.
        let vbus = power.iter().find(|e| e.name == "VBUS").unwrap();
        let shapes = painted_by(|p| paint_entry(p, pos2(100.0, 100.0), vbus.name, &vbus.icon));
        assert!(
            shapes.iter().any(|s| matches!(s, eframe::egui::Shape::Circle(_))),
            "the circle of the symbol is painted"
        );
        assert!(matches!(power.last().unwrap().icon, Art::Icon(_)), "Customize... keeps its icon");
    }

    #[test]
    fn the_test_point_entry_places_the_test_point_part_and_shows_its_symbol() {
        use crate::model::test_point::TEST_POINT;
        let power = groups(&[], &[]).into_iter().find(|g| g.name == "Power").unwrap();
        let n = power.entries.len();
        let tp = &power.entries[n - 2];
        assert_eq!(tp.name, "Test Point", "just before Customize...");
        assert!(matches!(action_of(tp), Some(Action::SetTool(Tool::Place(TEST_POINT)))));
        let Art::Symbol(def) = &tp.icon else {
            panic!("the entry is drawn from its symbol")
        };
        assert_eq!(def.name, TEST_POINT);
        let shapes = painted_by(|p| paint_entry(p, pos2(100.0, 100.0), tp.name, &tp.icon));
        assert!(
            shapes.iter().any(|s| matches!(s, eframe::egui::Shape::Circle(_))),
            "the ring of the target is painted"
        );
        // The tile shows the entry while its tool is active.
        assert_eq!(active_entry(&power, Some(TbTool::S(Tool::Place(TEST_POINT)))), Some(n - 2));
        // Hiding every built-in power port keeps the test point.
        let hidden: Vec<String> = power_ports::builtin_names().iter().map(|s| s.to_string()).collect();
        let left = groups(&[], &hidden).into_iter().find(|g| g.name == "Power").unwrap().entries;
        assert_eq!(left.iter().map(|e| e.name).collect::<Vec<_>>(), ["Test Point", "Customize..."]);
    }

    #[test]
    fn an_edited_built_in_entry_shows_its_edited_drawing() {
        let mut edited = builtin_symbol("Ground Port").unwrap();
        edited.default_value = "PGND".into();
        let power = groups(std::slice::from_ref(&edited), &[])
            .into_iter()
            .find(|g| g.name == "Power")
            .unwrap()
            .entries;
        let Art::Symbol(def) = &power[0].icon else { panic!() };
        assert_eq!(def.default_value, "PGND");
        assert!(action_of(&power[0]).is_some());
    }
}
