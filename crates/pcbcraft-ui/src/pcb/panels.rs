//! Side panels: layer bar, View Configuration, the PCB panel and Properties.

use super::draw2d::{PAD_HOLE, VIA_HOLE};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::sheet::Fit;
use crate::ui_kit::table;
use crate::ui_kit::{self, pal};
use crate::units::Nm;
use eframe::egui::{self, vec2, Color32, Sense, Stroke, Ui};

/// Object kinds listed under View Configuration > Object Visibility: every kind of the selection filter, in its order.
pub fn visibility_rows() -> Vec<super::obj_kind::BoardKind> {
    super::obj_kind::BoardKind::ALL.to_vec()
}

/// Decides whether a layer is visible in a Layer Sets preset.
type LayerPred = fn(Layer) -> bool;

/// Sets the visibility of every layer in `layers` to `on(layer)`.
fn set_visibility(st: &mut PcbState, layers: &[Layer], on: impl Fn(Layer) -> bool) {
    st.visible = layers.iter().filter(|l| !on(**l)).map(|l| (*l, false)).collect();
}

/// Gap between an eye and its colour square.
const EYE_COLOUR_GAP: f32 = 2.0;
/// Gap between the Top and Bottom controls, and before the name.
const SIDE_GAP: f32 = 12.0;
/// Left indent of the layer rows under their group heading.
pub(crate) const ROW_INDENT: f32 = 24.0;

/// Width of one eye + colour pair, so the Top and Bottom headings sit centred over them.
pub(crate) fn side_width(_ui: &Ui) -> f32 {
    18.0 + EYE_COLOUR_GAP + ui_kit::SWATCH
}

/// An eye and a colour side by side. Returns (visibility changed, colour changed). A colour that is not `editable`
/// (a footprint's layer colours) is shown as a greyed square.
pub(crate) fn eye_colour(ui: &mut Ui, vis: &mut bool, col: &mut Color32, editable: bool) -> (bool, bool) {
    let w = side_width(ui);
    ui.allocate_ui_with_layout(vec2(w, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = EYE_COLOUR_GAP;
        let v = ui_kit::eye_toggle(ui, vis);
        let c = if editable {
            ui_kit::colour_pick(ui, col, egui::color_picker::Alpha::Opaque)
        } else {
            // Painted at full strength (not dimmed like a disabled control): the colour is fixed, not off.
            let (rect, resp) = ui.allocate_exact_size(vec2(ui_kit::SWATCH, ui_kit::SWATCH), egui::Sense::hover());
            ui_kit::paint_swatch(ui.painter(), rect, *col, false);
            resp.on_hover_text("The colours of a footprint's layers are fixed");
            false
        };
        (v, c)
    })
    .inner
}

/// One side of a layer row: its eye and its colour.
pub(crate) struct Side<'a> {
    pub vis: &'a mut bool,
    pub col: &'a mut Color32,
    pub editable: bool,
}

/// What a layer row changed: the eye and colour of each side (index 0 = Top, 1 = Bottom).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct EyeColour {
    pub eye: [bool; 2],
    pub colour: [bool; 2],
}

/// The one row painter of the layer lists (View Configuration and the footprint's Layers pane): an indent, the eye
/// and colour of each side (a gap between sides and before the name), then the name and whatever `right` adds at the
/// right end. `name` and `right` return what the caller needs (a click, a "Bar" box).
pub(crate) fn layer_row<N, R>(ui: &mut Ui, sides: &mut [Side], name: impl FnOnce(&mut Ui) -> N, right: impl FnOnce(&mut Ui) -> R) -> (EyeColour, N, R) {
    let mut out = EyeColour::default();
    let (n, r) = ui
        .horizontal(|ui| {
            ui.add_space(ROW_INDENT);
            for (i, s) in sides.iter_mut().enumerate() {
                if i > 0 {
                    ui.add_space(SIDE_GAP);
                }
                let (v, c) = eye_colour(ui, s.vis, s.col, s.editable);
                out.eye[i] = v;
                out.colour[i] = c;
            }
            if sides.len() > 1 {
                ui.add_space(SIDE_GAP);
            }
            let n = name(ui);
            let r = right(ui);
            (n, r)
        })
        .inner;
    (out, n, r)
}

/// A heading row with an eye that shows or hides a group (`indent` before the eye). Returns true when clicked; `on`
/// then holds the new state.
pub(crate) fn head_row(ui: &mut Ui, indent: f32, on: &mut bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        let t = ui_kit::eye_toggle(ui, on);
        ui.label(label);
        t
    })
    .inner
}

/// The Top and Bottom column headings over the eye + colour pairs, and the "Bar" heading on the right when `bar`.
pub(crate) fn side_heads(ui: &mut Ui, bar: bool) {
    let w = side_width(ui);
    ui.horizontal(|ui| {
        ui.add_space(ROW_INDENT);
        for (i, head) in ["Top", "Bottom"].into_iter().enumerate() {
            if i > 0 {
                ui.add_space(SIDE_GAP);
            }
            ui.allocate_ui_with_layout(vec2(w, 18.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                ui.label(ui_kit::bold_text(head));
            });
        }
        if bar {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak("Bar");
            });
        }
    });
}

/// A layer name; bold when `current`. The response carries the click and the double click.
pub(crate) fn name_label(ui: &mut Ui, text: &str, current: bool) -> egui::Response {
    let r = if current { ui.label(ui_kit::bold_text(text)) } else { ui.label(text) };
    r.interact(Sense::click())
}

/// The "Bar" (in layer bar) check box at the right end of a row. Returns the new value when clicked.
fn bar_box(ui: &mut Ui, mut on: bool, enabled: bool, hover: &str) -> Option<bool> {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let r = ui
            .add_enabled(enabled, egui::Checkbox::without_text(&mut on))
            .on_hover_text(hover)
            .on_disabled_hover_text(hover);
        r.changed().then_some(on)
    })
    .inner
}

/// A section heading with an eye that shows or hides all of `layers`.
fn group_head(ui: &mut Ui, st: &mut PcbState, title: &str, layers: &[Layer]) {
    let mut on = layers.iter().all(|l| st.is_visible(*l));
    if head_row(ui, 10.0, &mut on, &format!("{title} ({})", layers.len())) {
        for l in layers {
            st.visible.insert(*l, on);
        }
    }
}

/// One row per layer: eye, colour, name, and the "Bar" box on the right (copper is always in the bar).
fn single_rows(ui: &mut Ui, st: &mut PcbState, rows: &[Layer], name_of: &dyn Fn(Layer) -> String, pcb: &Pcb, bar_toggle: &mut Vec<(Layer, bool)>) {
    for &l in rows {
        let mut vis = st.is_visible(l);
        let mut col = st.color(l);
        let current = st.layer == l;
        let (eyes, named, bar) = layer_row(
            ui,
            &mut [Side {
                vis: &mut vis,
                col: &mut col,
                editable: true,
            }],
            |ui| name_label(ui, &name_of(l), current).clicked(),
            |ui| {
                if l.is_copper() {
                    bar_box(ui, true, false, "Copper layers are always in the layer bar");
                    None
                } else {
                    bar_box(ui, pcb.shown_layers.contains(&l), true, "In layer bar")
                }
            },
        );
        if eyes.eye[0] {
            st.visible.insert(l, vis);
        }
        if eyes.colour[0] {
            st.colors.insert(l, col);
        }
        if named {
            st.layer = l;
        }
        if let Some(on) = bar {
            bar_toggle.push((l, on));
        }
    }
}

/// "View Configuration" panel: layer visibility and colours, 2D/3D and side. Returns true when the
/// board changed (a layer was added to or removed from the layer bar).
pub fn view_config_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let mut changed = false;
    ui_kit::search_field(ui, &mut st.find, "Search");
    ui.add_space(4.0);
    ui_kit::dock_tabs(ui, &["Layers & Colors", "View Options"], &mut st.vc_tab);
    ui.add_space(4.0);
    let q = st.find.trim().to_ascii_lowercase();
    if st.vc_tab == 0 {
        ui_kit::section(ui, "Layers", &mut st.sections[0]);
        if st.sections[0] {
            // The layer tree in the form grid's width, centred like the property rows.
            ui_kit::in_form(ui, |ui| {
                let all = Layer::all_known();
                let bar = pcb.bar_layers();
                let planes = pcb.stackup.plane_layers();
                let secs = super::view_layers::sections(pcb, st.show_all_layers);
                let mut all_on = all.iter().all(|l| st.is_visible(*l));
                if head_row(ui, 0.0, &mut all_on, "All Layers") {
                    set_visibility(st, &all, |_| all_on);
                }
                // "In layer bar" changes are collected here and applied after the lists (the board is borrowed by them).
                let mut bar_toggle: Vec<(Layer, bool)> = Vec::new();
                let matches = |name: &str| q.is_empty() || name.to_ascii_lowercase().contains(&q);
                let name_of = |l: Layer| -> String {
                    let base = match bar.iter().position(|b| *b == l) {
                        Some(i) => format!("[{}] {}", i + 1, l.name()),
                        None => l.name(),
                    };
                    if planes.contains(&l) {
                        format!("{base} (Plane)")
                    } else {
                        base
                    }
                };
                // Copper: the layers of the stack-up, top to bottom.
                let copper_rows: Vec<Layer> = secs.copper.iter().copied().filter(|l| matches(&l.name())).collect();
                if !secs.copper.is_empty() {
                    group_head(ui, st, "Copper", &secs.copper);
                    single_rows(ui, st, &copper_rows, &name_of, pcb, &mut bar_toggle);
                }
                // Top / Bottom rows: Top eye + colour, Bottom eye + colour, the name, then one "Bar" box on the
                // right that puts both layers in the layer bar or takes both out. The 3D Body row has the
                // eye and colour of each side; its box is greyed (a body is not a board layer).
                let body_row = matches(super::view_layers::BODY_ROW);
                let pair_rows: Vec<&super::view_layers::PairRow> = secs
                    .pairs
                    .iter()
                    .filter(|r| matches(r.name) || matches(&r.top.name()) || matches(&r.bottom.name()))
                    .collect();
                let pair_layers: Vec<Layer> = secs.pairs.iter().flat_map(|r| [r.top, r.bottom]).collect();
                let mut pairs_on = pair_layers.iter().all(|l| st.is_visible(*l)) && st.body_vis.iter().all(|v| *v);
                if head_row(ui, 10.0, &mut pairs_on, "Top / Bottom") {
                    for l in &pair_layers {
                        st.visible.insert(*l, pairs_on);
                    }
                    st.body_vis = [pairs_on; 2];
                }
                if !pair_rows.is_empty() || body_row {
                    side_heads(ui, true);
                    for r in pair_rows {
                        let (mut tv, mut tc) = (st.is_visible(r.top), st.color(r.top));
                        let (mut bv, mut bc) = (st.is_visible(r.bottom), st.color(r.bottom));
                        let current = st.layer == r.top || st.layer == r.bottom;
                        let both = pcb.shown_layers.contains(&r.top) && pcb.shown_layers.contains(&r.bottom);
                        let (eyes, named, bar) = layer_row(
                            ui,
                            &mut [
                                Side {
                                    vis: &mut tv,
                                    col: &mut tc,
                                    editable: true,
                                },
                                Side {
                                    vis: &mut bv,
                                    col: &mut bc,
                                    editable: true,
                                },
                            ],
                            |ui| name_label(ui, r.name, current).clicked(),
                            |ui| bar_box(ui, both, true, "Top and Bottom in layer bar"),
                        );
                        if eyes.eye[0] {
                            st.visible.insert(r.top, tv);
                        }
                        if eyes.eye[1] {
                            st.visible.insert(r.bottom, bv);
                        }
                        if eyes.colour[0] {
                            st.colors.insert(r.top, tc);
                        }
                        if eyes.colour[1] {
                            st.colors.insert(r.bottom, bc);
                        }
                        if named {
                            st.layer = r.top;
                        }
                        if let Some(on) = bar {
                            bar_toggle.push((r.top, on));
                            bar_toggle.push((r.bottom, on));
                        }
                    }
                    if body_row {
                        let (mut v0, mut v1) = (st.body_vis[0], st.body_vis[1]);
                        let (mut c0, mut c1) = (st.body_colors[0], st.body_colors[1]);
                        let (eyes, _, _) = layer_row(
                            ui,
                            &mut [
                                Side {
                                    vis: &mut v0,
                                    col: &mut c0,
                                    editable: true,
                                },
                                Side {
                                    vis: &mut v1,
                                    col: &mut c1,
                                    editable: true,
                                },
                            ],
                            |ui| ui.label(super::view_layers::BODY_ROW),
                            |ui| bar_box(ui, false, false, "3D bodies are not a board layer"),
                        );
                        if eyes.eye[0] {
                            st.body_vis[0] = v0;
                        }
                        if eyes.eye[1] {
                            st.body_vis[1] = v1;
                        }
                        if eyes.colour[0] {
                            st.body_colors[0] = c0;
                        }
                        if eyes.colour[1] {
                            st.body_colors[1] = c1;
                        }
                    }
                }
                // Other single layers.
                let other_rows: Vec<Layer> = secs.other.iter().copied().filter(|l| matches(&l.name())).collect();
                if !secs.other.is_empty() {
                    group_head(ui, st, "Other", &secs.other);
                    single_rows(ui, st, &other_rows, &name_of, pcb, &mut bar_toggle);
                }
                // Mechanical layers: the Board Shape (Mechanical 1) and the others in use, or all of them.
                let mech_rows: Vec<Layer> = secs.mechanical.iter().copied().filter(|l| matches(&l.name())).collect();
                if !secs.mechanical.is_empty() {
                    group_head(ui, st, "Mechanical", &secs.mechanical);
                    single_rows(ui, st, &mech_rows, &name_of, pcb, &mut bar_toggle);
                }
                ui.add_space(4.0);
                ui.checkbox(&mut st.show_all_layers, "Show all Mechanical layers");
                if !bar_toggle.is_empty() {
                    super::push_undo(pcb, st);
                    for (l, on) in bar_toggle {
                        let has = pcb.shown_layers.contains(&l);
                        if on && !has {
                            pcb.shown_layers.push(l);
                        } else if !on && has {
                            pcb.shown_layers.retain(|x| *x != l);
                        }
                    }
                    changed = true;
                }
                ui.add_space(6.0);
                ui_kit::prop_row(ui, "Layer Sets", |ui| {
                    let sets: [(&str, LayerPred); 4] = [
                        ("All Layers", |_| true),
                        ("Signal Layers", |l| l.is_copper() || l == Layer::MultiLayer),
                        ("Top Side", |l| l.is_top_side() || !(l.is_bottom_side() || matches!(l, Layer::Mid(_)))),
                        ("Bottom Side", |l| l.is_bottom_side() || !(l.is_top_side() || matches!(l, Layer::Mid(_)))),
                    ];
                    let current = sets
                        .iter()
                        .find(|s| all.iter().all(|l| st.is_visible(*l) == (s.1)(*l)))
                        .map(|s| s.0)
                        .unwrap_or("Custom");
                    crate::ui_kit::combo(ui, "layer_sets", current, crate::ui_kit::ComboW::Medium, |ui| {
                        for (n, pred) in sets {
                            if ui.selectable_label(current == n, n).clicked() {
                                set_visibility(st, &all, pred);
                            }
                        }
                    });
                });
                ui_kit::prop_row(ui, "Active Layer", |ui| {
                    ui_kit::colour_swatch(ui, st.color(st.layer), ui_kit::SWATCH);
                    crate::ui_kit::combo(ui, "active_layer", st.layer.name(), crate::ui_kit::ComboW::Medium, |ui| {
                        for l in &bar {
                            ui.selectable_value(&mut st.layer, *l, l.name());
                        }
                    });
                });
                ui_kit::prop_row(ui, "", |ui| {
                    if ui.checkbox(&mut st.flip, "View From Bottom Side").changed() {
                        st.fit = Fit::Paper;
                    }
                    ui.weak("(Ctrl + F)");
                });
            });
        }
        ui_kit::section(ui, "System Colors", &mut st.sections[1]);
        if st.sections[1] {
            for (name, c) in [
                ("Pad Holes", PAD_HOLE),
                ("Via Holes", VIA_HOLE),
                ("Selection / Highlight", Color32::WHITE),
                ("Board Area", Color32::BLACK),
            ] {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui_kit::colour_swatch(ui, c, 14.0);
                    ui.label(name);
                });
            }
        }
    } else {
        ui_kit::section(ui, "General Settings", &mut st.sections[2]);
        if st.sections[2] {
            let onoff = |ui: &mut Ui, label: &str, v: &mut bool, keys: &str| {
                ui_kit::prop_row(ui, label, |ui| {
                    let mut idx = if *v { 1 } else { 0 };
                    ui.allocate_ui(vec2(120.0, 24.0), |ui| {
                        if ui_kit::segmented(ui, &["Off", "On"], &mut idx) {
                            *v = idx == 1;
                        }
                    });
                    ui.weak(keys);
                });
            };
            onoff(ui, "3D", &mut st.view3d, "2 or 3");
            onoff(ui, "Single Layer Mode", &mut st.single_layer, "Shift + S");
            ui.separator();
            ui_kit::prop_row(ui, "Show Grid", |ui| ui.checkbox(&mut st.show_grid, ""));
            ui_kit::prop_row(ui, "Route Width", |ui| {
                ui.add(egui::DragValue::new(&mut st.width).speed(0.01).range(0.05..=5.0).suffix(" mm"))
            });
        }
        ui_kit::section(ui, "Object Visibility", &mut st.sections[3]);
        if st.sections[3] {
            egui::Frame::default()
                .fill(pal::FIELD)
                .stroke(Stroke::new(1.0_f32, pal::BORDER))
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    // Row 0 is All Objects (its eye sets every object) and stays on top; the rows after it are the
                    // objects, sorted by a click on Name or Transparency.
                    let defs = [
                        table::ColumnDef::new("name", "Name", true, 170.0),
                        table::ColumnDef::new("alpha", "Transparency", true, 200.0),
                    ];
                    let mut saved = table::SavedColumns::load(ui.ctx(), "objvis", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let kinds = visibility_rows();
                    let view = table::ListOrder::new(ui.ctx(), "objvis", &ids, kinds.len(), &["name", "alpha"], |i, c| match c {
                        "name" => table::SortVal::Text(kinds[i].name().to_string()),
                        _ => table::SortVal::Num(st.obj_alpha[kinds[i].idx()] as f64),
                    });
                    let mut clicked: Option<usize> = None;
                    let mut sel = None;
                    let table = view.apply(table::Table::new("objvis", &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
                    table.show(
                        ui,
                        kinds.len() + 1,
                        &mut sel,
                        &mut |ui, row, col, rect, _| {
                            if row == 0 {
                                if ids[col] == "name" {
                                    let mut cu = table::cell_ui(ui, rect);
                                    let mut all = st.obj_vis.iter().all(|v| *v);
                                    if ui_kit::eye_toggle(&mut cu, &mut all) {
                                        st.obj_vis = [all; super::obj_kind::KINDS];
                                    }
                                    cu.label("All Objects");
                                } else {
                                    let same = st.obj_alpha.iter().all(|a| (a - st.obj_alpha[0]).abs() < 1e-3);
                                    let text = if same { format!("{:.0}%", st.obj_alpha[0] * 100.0) } else { "Mixed".into() };
                                    table::cell_text(ui, rect, &text, pal::TEXT);
                                }
                            } else {
                                let kind = kinds[view.data(row - 1)];
                                let i = kind.idx();
                                if ids[col] == "name" {
                                    let mut cu = table::cell_ui(ui, rect);
                                    ui_kit::eye_toggle(&mut cu, &mut st.obj_vis[i]);
                                    cu.label(kind.name());
                                } else {
                                    let mut cu = table::cell_ui(ui, rect);
                                    let mut pct = st.obj_alpha[i] * 100.0;
                                    if cu.add(egui::Slider::new(&mut pct, 0.0..=90.0).suffix("%").show_value(true)).changed() {
                                        st.obj_alpha[i] = pct / 100.0;
                                    }
                                }
                            }
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), "objvis", clicked);
                    saved.end(ui);
                });
        }
        ui_kit::section(ui, "Additional Options", &mut st.sections[1]);
        if st.sections[1] {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                if ui_kit::chip(ui, "Pad Numbers", st.pad_numbers).clicked() {
                    st.pad_numbers = !st.pad_numbers;
                }
                if ui_kit::chip(ui, "Single Layer Mode", st.single_layer).clicked() {
                    st.single_layer = !st.single_layer;
                }
                if ui_kit::chip(ui, "Origin Marker", st.show_origin).clicked() {
                    st.show_origin = !st.show_origin;
                }
            });
        }
    }
    changed
}

/// "PCB" panel: two tabs, "Nets" (the board's Nets table, see `nets_panel`) and "Components" (the table of placed
/// components, see `components_panel`). Only the active tab is drawn, in the full panel height; the active tab is
/// kept in `st.panel_tab`. Returns the requests of the Components section for the app (none on the Nets tab).
pub fn pcb_panel_ui(
    ui: &mut Ui,
    pcb: &Pcb,
    st: &mut PcbState,
    lib: &crate::library::Library,
    cols: &mut std::collections::HashMap<String, crate::ui_kit::table::ColumnSet>,
) -> super::components_panel::PanelOut {
    let mut tab = st.panel_tab.min(1);
    ui_kit::dock_tabs(ui, &["Nets", "Components"], &mut tab);
    st.panel_tab = tab;
    ui.add_space(2.0);
    if tab == 0 {
        super::nets_panel::nets_ui(ui, pcb, st);
        super::components_panel::PanelOut::default()
    } else {
        super::components_panel::components_ui(ui, pcb, st, lib, cols)
    }
}

/// Properties panel content for a board. Returns true when the board changed.
pub fn properties_ui(
    ui: &mut Ui,
    pcb: &mut Pcb,
    st: &mut PcbState,
    units_mm: &mut bool,
    cols: &mut std::collections::HashMap<String, crate::ui_kit::table::ColumnSet>,
) -> bool {
    // With the 3D view on, its own settings show instead of the 2D Board Options.
    if st.view3d {
        return super::props_3d::view3d_ui(ui, pcb, st);
    }
    let before = pcb.clone();
    let mut changed = false;
    let bar = pcb.bar_layers();
    let overlay_opts: Vec<Layer> = bar.iter().copied().filter(|l| !l.is_copper()).collect();
    let mm = *units_mm;
    // Positions are shown from the display origin (bottom-left corner, or Edit > Origin), y up; the
    // stored values stay absolute (`origin::edit_xy` converts).
    let disp = super::origin::display_origin(pcb);
    // Net choices for the combos, by name; the lists are copied so the object borrowed mutably below
    // does not block them.
    let mut net_opts: Vec<(NetId, String)> = pcb.nets.iter().map(|n| (n.id, n.name.clone())).collect();
    net_opts.sort_by(|a, b| a.1.cmp(&b.1));
    if st.tool == super::PcbTool::Route {
        super::route_tool::options_ui(ui, st);
        ui.separator();
    }
    if matches!(st.tool, super::PcbTool::Tune | super::PcbTool::DiffTune) {
        super::tune_tool::options_ui(ui, pcb, st, st.tool == super::PcbTool::DiffTune);
        ui.separator();
    }
    if let Some(hits) = crate::app::similar_section::take_board_pick(ui.ctx()) {
        // Find Similar results of a kind that is off in the selection filter are not selected.
        let hits = super::props_board::keep_on(&st.pick_filter(), hits);
        st.sel = hits.first().copied().unwrap_or(PcbSel::None);
        st.multi = hits;
    }
    let sels = super::selection::selected(st);
    let shown_nets = super::props_nets::shown_nets(st, pcb, &sels);
    if let Some(ix) = super::props_track::track_indices(pcb, &sels) {
        st.nets.refresh(pcb, st.edit_gen);
        changed |= super::props_track::form(ui, pcb, st, &ix, mm);
    } else if let Some(ix) = super::props_via::via_indices(pcb, &sels) {
        let colors = st.colors.clone();
        let col = |l: Layer| colors.get(&l).copied().unwrap_or_else(|| super::default_color(l));
        changed |= super::props_via::form(ui, pcb, &ix, mm, &col);
    } else if let Some(ix) = super::props_hole::hole_indices(pcb, &sels) {
        changed |= super::props_hole::form(ui, pcb, st, &ix, mm);
    } else if let Some(ix) = super::props_pour::pour_indices(pcb, &sels) {
        changed |= super::props_pour::form(ui, pcb, st, &ix, mm, disp);
    } else if !shown_nets.is_empty() {
        // Nets picked in the Nets table (no board object selected): the Net form, or Nets (n) for several.
        changed |= super::props_nets::form(ui, pcb, st, &shown_nets, mm);
    } else if let Some(group) = super::props_multi::group_of(pcb, &sels) {
        // Several objects of one kind: that kind's form in multi-edit mode ("—" where they differ). A filled shape
        // moved onto copper becomes copper (`copper_of_filled`).
        if super::props_multi::form(ui, pcb, st, &sels, &group, mm) {
            changed = true;
            super::obj_shapes::copper_of_filled_selection(pcb, st);
        }
    } else if sels.len() > 1 {
        // Several kinds: the count per kind; a click narrows the selection to one kind.
        changed |= super::props_multi::summary_ui(ui, pcb, st, &sels, mm);
    } else if let Some((fi, k)) = super::props_pad::selected(st, pcb) {
        changed |= super::props_pad::form(ui, pcb, st, fi, k, mm);
    } else {
        match st.sel {
            PcbSel::Fp(i) if i < pcb.footprints.len() => {
                changed |= super::props_component::properties_ui(ui, pcb, i, mm, disp, st, cols);
            }
            PcbSel::Text(i) if i < pcb.texts.len() => {
                let preview = crate::project::params::preview(&pcb.texts[i].text, &pcb.param_scope);
                let t = &mut pcb.texts[i];
                let locked = t.locked;
                ui.label(ui_kit::bold_text("String"));
                ui.separator();
                // A locked string keeps its text, look and place: only its Lock flag (after the X/Y row) can change.
                ui.add_enabled_ui(!locked, |ui| {
                    // Several lines: Enter makes a new line (the text is set one line under the other, see `text_style`).
                    let mut h = t.height.mm();
                    let mut layer = |ui: &mut Ui| super::props_track::layer_field(ui, "tx_layer", &mut t.layer, &overlay_opts, st);
                    let mut xy = |ui: &mut Ui| super::origin::edit_xy(ui, disp, &mut t.pos, mm);
                    changed |= crate::canvas::text_style_ui::TextEditor::new(
                        ("pcb_text", i),
                        &mut t.style,
                        super::text_style::TEXT_ANCHOR,
                        crate::canvas::text_style_ui::HeightUnit::board(mm),
                    )
                    .text(crate::canvas::text_style_ui::TextSrc::Lines(&mut t.text))
                    .layer(&mut layer)
                    .height(crate::canvas::text_style_ui::HeightSrc::Value(&mut h))
                    .line_align(true)
                    .rotation(crate::canvas::text_style_ui::RotSrc::Free(&mut t.rot_deg))
                    .xy(&mut xy)
                    .show(ui);
                    if (h - t.height.mm()).abs() > 1e-6 {
                        t.height = Nm::from_mm_f32(h);
                        changed = true;
                    }
                });
                changed |= ui_kit::lock_row(ui, &mut t.locked);
                // Special strings: the names the board plots (CurrentDate, Title...), added at the end of the text.
                ui_kit::prop_row(ui, "Special Strings", |ui| {
                    ui.add_enabled_ui(!locked, |ui| {
                        let mut pick: Option<&str> = None;
                        ui_kit::combo(ui, ("pcb_text_special", i), "Insert…", ui_kit::ComboW::Medium, |ui| {
                            for name in crate::project::params::AUTOMATIC_BOARD {
                                if ui.selectable_label(false, format!("[{name}]")).clicked() {
                                    pick = Some(name);
                                }
                            }
                        });
                        if let Some(name) = pick {
                            t.text.push_str(&format!("[{name}]"));
                            changed = true;
                        }
                    });
                });
                if let Some(p) = preview {
                    ui.weak(format!("Preview: {p}"));
                }
            }
            PcbSel::FpDesignator(i) if i < pcb.footprints.len() => {
                changed |= super::text_style::designator_ui(ui, pcb, i, mm);
            }
            PcbSel::Arc(_) | PcbSel::Fill(_) | PcbSel::Region(_) => {
                changed |= super::obj_copper::properties_ui(ui, pcb, st.sel, mm, st);
            }
            PcbSel::Line(_) | PcbSel::KeepOut(_) | PcbSel::Dimension(_) | PcbSel::Room(_) => {
                changed |= super::obj_graphics::properties_ui(ui, pcb, st, mm);
            }
            PcbSel::Note(_) | PcbSel::Graphic(_) => {
                // A shape filled on a copper layer (or a filled one moved onto copper) becomes a copper fill or a solid
                // region, in the same undo step as the edit (`copper_of_filled`).
                if super::obj_shapes::properties_ui(ui, pcb, st, mm) {
                    changed = true;
                    super::obj_shapes::copper_of_filled_selection(pcb, st);
                }
            }
            PcbSel::Pour(i) if i < pcb.pours.len() => {
                changed |= super::props_pour::form(ui, pcb, st, &[i], mm, disp);
            }
            PcbSel::StitchArea(i) if i < pcb.stitch_areas.len() => {
                changed |= super::stitch_area::properties_ui(ui, pcb, st, i, mm);
            }
            PcbSel::PourCutout(i) if i < pcb.pour_cutouts.len() => {
                changed |= super::obj_pour::cutout_properties_ui(ui, pcb, i, st);
            }
            _ => {
                changed |= super::props_board::board_ui(ui, pcb, st, units_mm);
            }
        }
    }
    if pcb.outline.is_none() {
        pcb.board_w = pcb.board_w.max(Nm::from_mm(5.0));
        pcb.board_h = pcb.board_h.max(Nm::from_mm(5.0));
        pcb.corner = pcb.corner.clamp(Nm::ZERO, pcb.board_w.min(pcb.board_h) / 2);
    }
    if changed {
        if !st.prop_editing {
            st.undo.push(before);
            st.redo.clear();
            st.prop_editing = true;
        }
    } else if !ui.ctx().wants_keyboard_input() && ui.ctx().dragged_id().is_none() {
        st.prop_editing = false;
    }
    changed
}
