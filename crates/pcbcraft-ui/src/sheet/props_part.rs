//! Properties of schematic components: one component (tabs General and Pins; sections in the order of
//! `SECTION_ORDER`) and several components
//! selected together (the fields they share; "—" where their values differ, and a change applies to all).

use super::part_text;

use super::selection::current;
use super::{Sel, SheetState};
use crate::model::*;
use crate::ui_kit::table::{self as props_table, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use crate::ui_kit::{self, pal};
use eframe::egui::{self, vec2, Align, Color32, Id, Layout, Rect, Stroke, StrokeKind, Ui};

/// Shown where the selected components hold different values.
pub const MIXED: &str = crate::ui_kit::mixed::MIXED;
/// The sections of a component's Properties, top to bottom (power ports only have the first two): identity and
/// position, then the variant, the footprint and the pins, then the net information, the parameters and the
/// rest.
pub const SECTION_ORDER: [&str; 11] = [
    "Location",
    "General",
    "Variant",
    "Footprint",
    "Pins",
    "Net Information",
    "Parameters",
    "Graphical",
    "Links",
    "Models",
    "Rules",
];

// ---------------------------------------------------------------- pure functions (tested)

/// The value that all of `vals` share, or None when they differ (or there are none).
pub fn common<T: PartialEq + Clone>(vals: &[T]) -> Option<T> {
    crate::ui_kit::mixed::common(vals.iter()).cloned()
}

/// Runs `f` on each part of `idx` (indices into `parts`); indices out of range are skipped.
pub fn apply_each(parts: &mut [Part], idx: &[usize], mut f: impl FnMut(&mut Part)) {
    for &i in idx {
        if let Some(p) = parts.get_mut(i) {
            f(p);
        }
    }
}

/// The fields of several parts: Some(v) when all the parts have v, None when they differ.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub value: Option<String>,
    pub description: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub rot: Option<u8>,
    pub mirror_x: Option<bool>,
    pub mirror_y: Option<bool>,
}

pub fn shared(parts: &[Part], idx: &[usize]) -> Shared {
    let ps: Vec<&Part> = idx.iter().filter_map(|&i| parts.get(i)).collect();
    Shared {
        value: common(&ps.iter().map(|p| p.value.clone()).collect::<Vec<_>>()),
        description: common(&ps.iter().map(|p| p.description.clone()).collect::<Vec<_>>()),
        x: common(&ps.iter().map(|p| p.pos[0]).collect::<Vec<_>>()),
        y: common(&ps.iter().map(|p| p.pos[1]).collect::<Vec<_>>()),
        rot: common(&ps.iter().map(|p| p.rot).collect::<Vec<_>>()),
        mirror_x: common(&ps.iter().map(|p| p.mirror_x).collect::<Vec<_>>()),
        mirror_y: common(&ps.iter().map(|p| p.mirror_y).collect::<Vec<_>>()),
    }
}

/// How an eye shows a flag over several parts: Some(true) all on, Some(false) all off, None mixed.
pub fn tri(flags: &[bool]) -> Option<bool> {
    common(flags)
}

/// The text visibility of several parts: designator, comment and the parameters all of them have.
#[derive(Clone, Debug, PartialEq)]
pub struct VisShared {
    pub designator: Option<bool>,
    pub comment: Option<bool>,
    pub params: Vec<(String, Option<bool>)>,
}

pub fn vis_shared(parts: &[Part], idx: &[usize]) -> VisShared {
    let ps: Vec<&Part> = idx.iter().filter_map(|&i| parts.get(i)).collect();
    let mut params = Vec::new();
    if let Some(first) = ps.first() {
        for (name, _) in &first.params {
            if ps.iter().all(|p| p.params.iter().any(|(k, _)| k == name)) {
                let flags: Vec<bool> = ps.iter().map(|p| part_text::param_shown(p, name)).collect();
                params.push((name.clone(), tri(&flags)));
            }
        }
    }
    VisShared {
        designator: tri(&ps.iter().map(|p| !p.hide_designator).collect::<Vec<_>>()),
        comment: tri(&ps.iter().map(|p| !p.hide_comment).collect::<Vec<_>>()),
        params,
    }
}

/// A name for a new parameter that no parameter of `params` has yet ("Parameter", "Parameter 2", ...).
pub fn new_param_name(params: &[(String, String)]) -> String {
    let taken = |n: &str| params.iter().any(|(k, _)| k == n);
    if !taken("Parameter") {
        return "Parameter".to_string();
    }
    (2..).map(|n| format!("Parameter {n}")).find(|n| !taken(n)).unwrap_or_default()
}

/// Renames parameter `k` of `part` (the eye follows the new name). Ok(true) when renamed, Ok(false) when
/// the name is the same; Err when the name is empty or another parameter has it (case ignored).
pub fn rename_param(part: &mut Part, k: usize, new: &str) -> Result<bool, String> {
    let new = new.trim();
    let old = part.params.get(k).ok_or("No such parameter")?.0.clone();
    if new.is_empty() {
        return Err("A parameter name cannot be empty".into());
    }
    if old == new {
        return Ok(false);
    }
    if part.params.iter().enumerate().any(|(i, (n, _))| i != k && n.eq_ignore_ascii_case(new)) {
        return Err(format!("A parameter named \"{new}\" already exists"));
    }
    let was_shown = part_text::param_shown(part, &old);
    part.params[k].0 = new.to_string();
    part_text::set_param_shown(part, &old, false);
    if was_shown {
        part_text::set_param_shown(part, new, true);
    }
    Ok(true)
}

/// The pins of the part's symbol that belong to it: all of them for a single-part symbol, else those of
/// its part and the ones shared by all parts (`PinDef::part` 0).
pub fn pins_of(sheet: &Sheet, p: &Part) -> Vec<PinDef> {
    sheet.symbol_of(p).map(|d| d.view(p.alt, p.part).pins.clone()).unwrap_or_default()
}

/// The footprints of a component, the default first: those of its built-in library entry, else the
/// default footprint of its symbol.
pub fn footprints_of(p: &Part) -> Vec<String> {
    if !p.component.is_empty() {
        if let Some(c) = crate::library::builtin_components().into_iter().find(|c| c.name == p.component) {
            if !c.footprints.is_empty() {
                return c.footprints;
            }
        }
    }
    crate::library::builtin_default_footprint(&p.symbol)
        .map(|f| vec![f.to_string()])
        .unwrap_or_default()
}

/// The footprint names a part offers, the default first. The first source that lists the part's component with
/// footprints wins: the project library copy (`project`), the system library (`system`), the built-in components,
/// then the default footprint of its symbol. The part's own footprint comes first when the list lacks it.
pub fn footprint_names(p: &Part, project: &[crate::library::LibComponent], system: &[crate::library::LibComponent]) -> Vec<String> {
    let listed = |lib: &[crate::library::LibComponent]| {
        lib.iter()
            .find(|c| c.name == p.component && !c.footprints.is_empty())
            .map(|c| c.footprints.clone())
    };
    let mut out = if p.component.is_empty() {
        vec![]
    } else {
        listed(project)
            .or_else(|| listed(system))
            .or_else(|| {
                crate::library::builtin_components()
                    .into_iter()
                    .find(|c| c.name == p.component && !c.footprints.is_empty())
                    .map(|c| c.footprints)
            })
            .unwrap_or_default()
    };
    if out.is_empty() {
        out = crate::library::builtin_default_footprint(&p.symbol)
            .map(|f| vec![f.to_string()])
            .unwrap_or_default();
    }
    if !p.footprint.is_empty() && !out.contains(&p.footprint) {
        out.insert(0, p.footprint.clone());
    }
    out
}

/// The component classes and the rooms of a board, by designator: (designator, kind, name).
pub fn board_memberships(pcb: &crate::model::Pcb) -> Vec<(String, &'static str, String)> {
    let rooms: Vec<(String, Vec<u64>)> = pcb.rooms.iter().map(|r| (r.name.clone(), r.components.clone())).collect();
    let fps: Vec<(u64, String)> = pcb.footprints.iter().map(|f| (f.uid, f.designator.clone())).collect();
    membership_of(&pcb.component_classes, &rooms, &fps)
}

/// The memberships from plain lists: a class lists its member designators; a room lists the footprints (by uid)
/// it holds, which give their designators.
pub fn membership_of(classes: &[crate::model::ComponentClass], rooms: &[(String, Vec<u64>)], fps: &[(u64, String)]) -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    for c in classes {
        for des in &c.members {
            out.push((des.clone(), "Component Class", c.name.clone()));
        }
    }
    for (name, uids) in rooms {
        for uid in uids {
            if let Some((_, des)) = fps.iter().find(|(u, _)| u == uid) {
                out.push((des.clone(), "Room", name.clone()));
            }
        }
    }
    out
}

/// The properties the board's rules match a part by: one per net of the part (with the net classes from `pcb.nets`)
/// and one for the part itself (its designator, its footprint and its component classes).
pub fn part_rule_props(pcb: &crate::model::Pcb, designator: &str, nets: &[String]) -> Vec<ObjectProps> {
    let mut out: Vec<ObjectProps> = nets
        .iter()
        .map(|n| ObjectProps {
            net: Some(n.clone()),
            net_classes: pcb
                .nets
                .iter()
                .find(|x| x.name == *n)
                .map(|x| x.all_classes().map(str::to_string).collect())
                .unwrap_or_default(),
            ..Default::default()
        })
        .collect();
    out.push(ObjectProps {
        component: Some(designator.to_string()),
        footprint: pcb.footprints.iter().find(|f| f.designator == designator).map(|f| f.footprint.clone()),
        component_classes: pcb
            .component_classes
            .iter()
            .filter(|c| c.members.iter().any(|m| m == designator))
            .map(|c| c.name.clone())
            .collect(),
        ..Default::default()
    });
    out
}

/// Whether a rule kind takes two objects (its `scope2` is used); the other kinds ignore `scope2`.
pub fn is_binary_rule(kind: &RuleKind) -> bool {
    matches!(
        kind,
        RuleKind::Clearance { .. } | RuleKind::HoleToHole { .. } | RuleKind::ComponentClearance { .. } | RuleKind::ComponentClearance3D { .. }
    )
}

/// The enabled rules that apply to one of `props`: a rule applies when its scope matches (or, for a binary rule,
/// its second scope). Rows of (rule name, kind, value) in rule order.
pub fn rules_matching(rules: &RuleSet, props: &[ObjectProps]) -> Vec<(String, String, String)> {
    rules
        .rules
        .iter()
        .filter(|r| r.enabled && props.iter().any(|o| r.scope.matches(o) || (is_binary_rule(&r.kind) && r.scope2.matches(o))))
        .map(|r| (r.name.clone(), r.kind.kind_name().to_string(), values_label(&r.kind)))
        .collect()
}

/// The board rules that apply to `part` (its nets come from `pin_nets`, the cache of the pin nets): rows of
/// (rule name, kind, value). Empty when no rule applies.
pub fn board_rules_of(pcb: &crate::model::Pcb, part: &Part, pin_nets: &[((u64, String), String)]) -> Vec<(String, String, String)> {
    let mut nets: Vec<String> = pin_nets.iter().filter(|((u, _), _)| *u == part.uid).map(|(_, n)| n.clone()).collect();
    nets.sort();
    nets.dedup();
    rules_matching(&pcb.rules, &part_rule_props(pcb, &part.designator, &nets))
}

pub fn pin_type_label(t: PinType) -> &'static str {
    match t {
        PinType::Input => "Input",
        PinType::Output => "Output",
        PinType::Bidirectional => "Bidirectional",
        PinType::Passive => "Passive",
        PinType::Power => "Power",
        PinType::OpenCollector => "Open Collector",
        PinType::OpenEmitter => "Open Emitter",
        PinType::HiZ => "Hi-Z",
    }
}

/// The stored rotation counts clockwise quarter turns; the Properties show counter-clockwise degrees, the sense
/// Space turns in (one Space from 0 reads "90°").
fn deg_label(r: u8) -> String {
    crate::units::angle_label(((4 - r as u32 % 4) % 4 * 90) as f64)
}

/// The stored rotations in the order of their counter-clockwise degrees (0, 90, 180, 270).
const ROTS_CCW: [u8; 4] = [0, 3, 2, 1];

// ---------------------------------------------------------------- widgets

/// The rotation combo box. Returns true when it changed.
pub(super) fn rot_combo(ui: &mut Ui, id: &'static str, rot: &mut u8) -> bool {
    let mut changed = false;
    crate::ui_kit::combo(ui, id, deg_label(*rot), crate::ui_kit::ComboW::Medium, |ui| {
        for r in ROTS_CCW {
            changed |= ui.selectable_value(rot, r, deg_label(r)).changed();
        }
    });
    changed
}

/// A read-only value shown in a field-like box (not greyed out), `w` wide.
pub(crate) fn read_field(ui: &mut Ui, text: &str, w: f32) {
    egui::Frame::default()
        .fill(pal::FIELD)
        .stroke(Stroke::new(1.0_f32, pal::BORDER))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.set_width(w);
            ui.add(egui::Label::new(text).truncate());
        });
}

// ---------------------------------------------------------------- single component

/// What the panel needs from the part's definitions, read before the part is borrowed mutably.
pub struct Info {
    pub is_power: bool,
    /// The alternatives of the symbol: their names, and their part counts.
    pub alts: Vec<(String, u8)>,
    /// The parts of the alternative the part uses.
    pub parts: u8,
    pub pins: Vec<PinDef>,
    pub footprints: Vec<String>,
    /// The anchor and size a power port's name has with no look of its own (see `text_style::power_name`).
    pub name_legacy: (TbAlign, TbVAlign),
    pub name_size: f32,
}

fn info(sheet: &Sheet, p: &Part, footprints: &[String]) -> Info {
    let name = super::text_style::power_name(sheet, p);
    Info {
        is_power: sheet.is_power(p),
        alts: sheet
            .symbol_of(p)
            .map_or(vec![], |d| (0..d.alt_count()).map(|i| (d.alt_name(i), d.alt_def(i).parts_count())).collect()),
        parts: sheet.symbol_of(p).map_or(1, |d| d.alt_def(p.alt).parts_count()),
        pins: pins_of(sheet, p),
        footprints: footprints.to_vec(),
        name_legacy: name.first().map_or((TbAlign::Center, TbVAlign::Bottom), |s| s.legacy),
        name_size: name.first().map_or(8.0, |s| s.size),
    }
}

/// Properties of the component `sheet.parts[i]`. Returns true when the sheet changed.
pub fn part_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, i: usize, mm: bool) -> bool {
    let (um, go) = (st.unit_mm(), st.grid_origin(sheet));
    let info = info(sheet, &sheet.parts[i], &st.fp_names);
    // The Type in the active variant (the part's own Type when no variant is active).
    let eff = sheet.bom_type_of(&sheet.parts[i]);
    // Designators of the other components on this sheet (the parts of this part's own group share its designator).
    let group = sheet.parts[i].group;
    let taken: Vec<String> = sheet
        .parts
        .iter()
        .enumerate()
        .filter(|(j, q)| *j != i && !sheet.is_power(q) && !(group != 0 && q.group == group))
        .map(|(_, q)| q.designator.clone())
        .collect();
    let has_comp = !sheet.parts[i].component.is_empty();
    // The sheet's own colours: what a part's colour override starts from and resets to.
    let defaults = super::draw::SchColors::new(sheet);
    let part = &mut sheet.parts[i];
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Component");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.weak(part.symbol.as_str()));
    });
    ui.add_space(4.0);
    let mut shape_pick: Option<String> = None;
    for name in SECTION_ORDER {
        if info.is_power && !matches!(name, "General" | "Location") {
            continue;
        }
        match name {
            "General" => changed |= general(ui, part, &info, st, eff, &mut shape_pick, &taken),
            "Location" => {
                ui_kit::section(ui, "Location", &mut st.sections[1]);
                if st.sections[1] {
                    // The absolute location, from the grid origin, in the sheet's unit.
                    let (xs, ys) = (super::shown_of(part.pos[0] - go.x, mm, um), super::shown_of(part.pos[1] - go.y, mm, um));
                    let (x, y) = crate::ui_kit::mixed::xy_row(ui, "part_loc", "Location", Some(xs), Some(ys), super::shown_suffix(mm), 2);
                    if let Some(v) = x {
                        part.pos[0] = super::sub_of_shown(v, mm, um) + go.x;
                        changed = true;
                    }
                    if let Some(v) = y {
                        part.pos[1] = super::sub_of_shown(v, mm, um) + go.y;
                        changed = true;
                    }
                    ui_kit::prop_row(ui, "Rotation", |ui| changed |= rot_combo(ui, "part_rot", &mut part.rot));
                    changed |= crate::ui_kit::mixed::mirror_row(ui, "part_mirror", &mut part.mirror_x, &mut part.mirror_y);
                    changed |= ui_kit::lock_row(ui, &mut part.locked);
                    ui.add_space(4.0);
                }
            }
            "Variant" => {
                if !info.is_power && ui_kit::section_mem(ui, "Component \u{203a} Variant", "Variant") {
                    let desig = [part.designator.clone()];
                    let symbol = part.symbol.clone();
                    changed |= super::props_part_variant::variant_rows(ui, st, &desig, &symbol);
                    ui.add_space(4.0);
                }
            }
            "Footprint" => {
                if !info.is_power && ui_kit::section_mem(ui, "Component \u{203a} Footprint", "Footprint") {
                    changed |= footprint_section(ui, part, &info, st);
                }
            }
            "Pins" => {
                if !info.is_power && ui_kit::section_mem(ui, "Component \u{203a} Pins", "Pins") {
                    // The nets come from the project's netlist (cached by the app in `pin_nets`); "—" when on none.
                    let nets: Vec<String> = info
                        .pins
                        .iter()
                        .map(|p| super::props_part_pins::net_text(&st.pin_nets, part.uid, &p.number))
                        .collect();
                    changed |= ui_kit::in_form(ui, |ui| super::props_part_pins::pins_section(ui, part, &info.pins, &nets));
                    ui.add_space(4.0);
                }
            }
            "Net Information" => {
                if !info.is_power && ui_kit::section_mem(ui, "Component \u{203a} Net Information", "Net Information") {
                    // The component classes and rooms of the part on the project's board, by designator.
                    let rows: Vec<crate::pcb::props_classes::ClassRow> = st
                        .board_memberships
                        .iter()
                        .filter(|(des, _, _)| *des == part.designator)
                        .map(|(_, kind, name)| crate::pcb::props_classes::ClassRow {
                            kind: if *kind == "Room" { "Room" } else { "Component Class" },
                            name: name.clone(),
                            source: if *kind == "Room" { "room" } else { "component" },
                        })
                        .collect();
                    ui_kit::in_form(ui, |ui| crate::pcb::props_classes::show_form(ui, &rows));
                    ui.add_space(4.0);
                }
            }
            "Parameters" => changed |= parameters(ui, part, st),
            "Models" => {
                if !info.is_power {
                    empty_section(ui, "Models", "Simulation \u{2014} not available yet");
                }
            }
            "Links" => links_section(ui, st, has_comp),
            "Rules" => {
                if !info.is_power && ui_kit::section_mem(ui, "Component \u{203a} Rules", "Rules") {
                    // The enabled board rules of this part's nets and component class, read-only ("No rules" when none apply).
                    ui_kit::in_form(ui, |ui| rules_table(ui, &st.board_rules));
                    ui.add_space(4.0);
                }
            }
            _ => changed |= graphical(ui, part, &defaults),
        }
    }
    // A new shape keeps the name (`value`), the position and the rotation of the port.
    if let Some(sym) = shape_pick {
        sheet.use_symbol(&sym);
        sheet.parts[i].symbol = sym;
        changed = true;
    }
    // The parts of a multi-part component share one designator: a change to one is written to all of them.
    let group = sheet.parts[i].group;
    if group != 0 {
        let designator = sheet.parts[i].designator.clone();
        for q in sheet.parts.iter_mut().filter(|q| q.group == group) {
            q.designator = designator.clone();
        }
    }
    changed
}

/// The shapes a power port can take in Properties: (symbol name, label). A port of an older file with
/// another power symbol (e.g. "Power Port +5") keeps it, listed first.
pub const POWER_SHAPES: [(&str, &str); 7] = [
    ("Ground Port", "GND"),
    ("Signal Ground", "Signal Ground"),
    ("Earth Port", "Earth"),
    ("Power Port", "Bar"),
    ("Arrow Port", "Arrow"),
    ("Wave Port", "Wave"),
    ("Circle Port", "Circle"),
];

/// The shape picker of a power port: changing it sets `shape` to the symbol picked.
fn shape_combo(ui: &mut Ui, current: &str, shape: &mut Option<String>) {
    let label = POWER_SHAPES.iter().find(|(s, _)| *s == current).map_or(current, |(_, l)| *l);
    let mut pick = current.to_string();
    crate::ui_kit::combo(ui, "power_shape", label, crate::ui_kit::ComboW::Medium, |ui| {
        if !POWER_SHAPES.iter().any(|(s, _)| *s == current) {
            ui.selectable_value(&mut pick, current.to_string(), current);
        }
        for (sym, label) in POWER_SHAPES {
            ui.selectable_value(&mut pick, sym.to_string(), label);
        }
    });
    if pick != current {
        *shape = Some(pick);
    }
}

/// Set by a double-click on a power port in the sheet: the next Properties draw focuses its Name field.
pub const NAME_FOCUS: &str = "power_name_focus";

/// A collapsible section whose open state lives in the UI memory under `key` (open by default).
fn memo_section(ui: &mut Ui, title: &str, key: &'static str) -> bool {
    let id = Id::new(key);
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(true);
    ui_kit::section(ui, title, &mut open);
    ui.data_mut(|d| d.insert_temp(id, open));
    open
}

/// Footprint section of one component: a drop-down of the footprints of the component (the first is the default),
/// a 2D preview 180 x 120 centred under it, and Edit in Library (the component's editor, asked of the app through
/// `SheetState::library_req`). Returns true when the footprint changed.
fn footprint_section(ui: &mut Ui, part: &mut Part, info: &Info, st: &mut SheetState) -> bool {
    let mut changed = false;
    let cur = if part.footprint.is_empty() {
        info.footprints.first().cloned().unwrap_or_default()
    } else {
        part.footprint.clone()
    };
    let k = info.footprints.iter().position(|f| *f == cur).unwrap_or(0);
    if info.footprints.is_empty() {
        ui_kit::prop_row(ui, "Footprint", |ui| ui.weak("No footprint"));
    } else {
        ui_kit::prop_row(ui, "Footprint", |ui| {
            crate::ui_kit::combo(ui, "part_footprint", info.footprints[k].as_str(), crate::ui_kit::ComboW::Medium, |ui| {
                for name in &info.footprints {
                    if ui.selectable_label(*name == cur, name.as_str()).clicked() && *name != cur {
                        part.footprint = name.clone();
                        changed = true;
                    }
                }
            });
        });
    }
    let def = st.fp_defs.get(k).and_then(|d| d.as_ref());
    let mut edit_lib = false;
    ui_kit::in_form(ui, |ui| {
        let r = ui_kit::centered_rect(ui, vec2(180.0, 120.0));
        let p = ui.painter_at(r);
        p.rect_filled(r, 2.0, pal::FIELD);
        p.rect_stroke(r, 2.0, Stroke::new(1.0_f32, pal::BORDER), StrokeKind::Inside);
        match def {
            Some(d) => crate::pcb::fp_preview::paint_footprint(&p, r.shrink(4.0), d),
            None => thumb_text(&p, r, "No footprint"),
        }
        ui.add_space(4.0);
        ui.vertical_centered(|ui| {
            edit_lib = ui.add_enabled(!part.component.is_empty(), egui::Button::new("Edit in Library")).clicked();
        });
    });
    if edit_lib {
        st.library_req = Some(part.component.clone());
    }
    ui.add_space(4.0);
    changed
}

fn thumb_text(p: &egui::Painter, r: Rect, text: &str) {
    p.text(r.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(11.0), pal::WEAK);
}

/// Links section: the purchase links of the component, Name | URL | Open | Remove, with Add below. The links
/// are kept in the project copy of the component's library entry (the app writes `links_edit` back).
fn links_section(ui: &mut Ui, st: &mut SheetState, has_comp: bool) {
    if !memo_section(ui, "Links", "part_sec_links") {
        return;
    }
    if !has_comp {
        empty_section_body(ui, "No Links");
        return;
    }
    let mut links = st.comp_links.clone();
    let mut changed = false;
    if links.is_empty() {
        empty_section_body(ui, "No Links");
    } else {
        let mut remove = None;
        // In the form grid's width (`ui_kit::in_form`), shared in fixed proportions.
        let fw = ui_kit::form_width();
        let defs = [
            ColumnDef::new("name", "Name", true, fw * 0.27),
            ColumnDef::new("url", "URL", true, fw * 0.37),
            ColumnDef::new("open", "", true, fw * 0.14),
            ColumnDef::new("remove", "", true, fw * 0.18),
        ];
        let mut saved = SavedColumns::load(ui.ctx(), "part_links", &defs);
        let ids = saved.set.visible_ids(&defs);
        let view = ListOrder::new(ui.ctx(), "part_links", &ids, links.len(), &["name", "url"], |i, c| {
            SortVal::Text(if c == "url" { links[i].url.clone() } else { links[i].name.clone() })
        });
        let mut clicked: Option<usize> = None;
        let table = view.apply(Table::new("part_links", &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
        ui_kit::in_form(ui, |ui| {
            table.show(
                ui,
                links.len(),
                &mut None,
                &mut |ui, row, col, rect, _| {
                    let k = view.data(row);
                    let l = &mut links[k];
                    let mut c = props_table::cell_ui(ui, rect);
                    let w = c.available_width();
                    match ids[col].as_str() {
                        "name" => {
                            changed |= c.add(egui::TextEdit::singleline(&mut l.name).desired_width(w)).changed();
                        }
                        "url" => {
                            changed |= c.add(egui::TextEdit::singleline(&mut l.url).desired_width(w)).changed();
                        }
                        "open" => {
                            let url = l.url.trim();
                            if !url.is_empty() {
                                c.hyperlink_to("Open", url);
                            }
                        }
                        _ => {
                            if c.small_button("Remove").clicked() {
                                remove = Some(k);
                            }
                        }
                    }
                },
                &mut |_, _| {},
            )
        });
        view.finish(ui.ctx(), "part_links", clicked);
        saved.end(ui);
        if let Some(k) = remove {
            links.remove(k);
            changed = true;
        }
    }
    if ui_kit::prop_row(ui, "", |ui| ui_kit::bordered_button(ui, "+ Add Link", ui_kit::FORM_VALUE_W)).clicked() {
        links.push(crate::library::Link {
            name: format!("Link {}", links.len() + 1),
            url: "https://".into(),
        });
        changed = true;
    }
    if changed && links != st.comp_links {
        st.links_edit = Some(links);
    }
    ui.add_space(4.0);
}

fn empty_section_body(ui: &mut Ui, none: &str) {
    egui::Frame::default()
        .fill(pal::FIELD)
        .stroke(Stroke::new(1.0_f32, pal::BORDER))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| ui.weak(none));
        });
    ui.add_space(4.0);
}

/// The board rules of a part as a read-only table (rule, kind, value); a placeholder line when none apply.
fn rules_table(ui: &mut Ui, rows: &[(String, String, String)]) {
    if rows.is_empty() {
        empty_section_body(ui, "No rules");
        return;
    }
    let fw = ui_kit::form_width();
    let defs = [
        ColumnDef::new("name", "Rule", true, fw * 0.36),
        ColumnDef::new("kind", "Kind", true, fw * 0.30),
        ColumnDef::new("value", "Value", true, fw * 0.34),
    ];
    let cells: Vec<Vec<String>> = rows.iter().map(|(n, k, v)| vec![n.clone(), k.clone(), v.clone()]).collect();
    let mut sel = None;
    props_table::text_table(ui, "part_rules_sec", &defs, &cells, &mut sel, props_table::TextOpts::plain(), &mut |_, _| {});
}

/// A section with only a placeholder line (the model holds no data of that kind yet).
fn empty_section(ui: &mut Ui, title: &str, none: &str) {
    let key: &'static str = match title {
        "Models" => "part_sec_models",
        "Links" => "part_sec_links",
        _ => "part_sec_rules",
    };
    if !memo_section(ui, title, key) {
        return;
    }
    egui::Frame::default()
        .fill(pal::FIELD)
        .stroke(Stroke::new(1.0_f32, pal::BORDER))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| ui.weak(none));
        });
    ui.add_space(4.0);
}

/// The General section. `taken`: designators of the other components on this sheet (see `part_ui`).
fn general(ui: &mut Ui, part: &mut Part, info: &Info, st: &mut SheetState, eff: PartType, shape: &mut Option<String>, taken: &[String]) -> bool {
    let mut changed = false;
    ui_kit::section(ui, if info.is_power { "General" } else { "Properties" }, &mut st.sections[0]);
    if !st.sections[0] {
        return false;
    }
    // A power port: its shape, then its net name (the name is the net's name).
    let focus_name = info.is_power && ui.data_mut(|d| d.remove_temp::<bool>(Id::new(NAME_FOCUS))).unwrap_or(false);
    if info.is_power {
        ui_kit::prop_row(ui, "Shape", |ui| shape_combo(ui, &part.symbol, shape));
    }
    if !info.is_power {
        ui_kit::prop_row(ui, "Designator", |ui| {
            let w = ui.available_width() - 60.0;
            changed |= ui.add(egui::TextEdit::singleline(&mut part.designator).desired_width(w)).changed();
            let mut on = !part.hide_designator;
            if ui_kit::eye_toggle(ui, &mut on) {
                part.hide_designator = !on;
                changed = true;
            }
        });
        // A warning only: the designator is kept.
        if !part.designator.is_empty() {
            if taken.contains(&part.designator) {
                ui.colored_label(
                    Color32::from_rgb(0xe0, 0x60, 0x60),
                    format!("{} is already used on this sheet.", part.designator),
                );
            } else if st.other_designators.contains(&part.designator) {
                ui.colored_label(
                    Color32::from_rgb(0xe0, 0x60, 0x60),
                    format!("{} is already used on another sheet of the project.", part.designator),
                );
            }
        }
    }
    // A test point's comment is its pin's net name (`netlist::test_point`): shown, not typed.
    let test_point = part.symbol == crate::model::test_point::TEST_POINT;
    ui_kit::prop_row(ui, if info.is_power || test_point { "Net Name" } else { "Comment" }, |ui| {
        let w = ui.available_width() - 60.0;
        let r = ui.add_enabled(!test_point, egui::TextEdit::singleline(&mut part.value).desired_width(w));
        let r = r.on_disabled_hover_text("The name of the net on the test point's pin");
        if focus_name {
            r.request_focus();
        }
        changed |= r.changed();
        if !info.is_power {
            let mut on = !part.hide_comment;
            if ui_kit::eye_toggle(ui, &mut on) {
                part.hide_comment = !on;
                changed = true;
            }
        }
    });
    if info.is_power {
        // The name's look and anchor: the anchor is the square of the name that sits on the symbol's text point.
        changed |= crate::canvas::text_style_ui::TextEditor::new(
            "sch_power_name",
            &mut part.name_style,
            info.name_legacy,
            crate::canvas::text_style_ui::HeightUnit::Sheet,
        )
        .height(crate::canvas::text_style_ui::HeightSrc::Style(info.name_size))
        .show(ui);
        return changed;
    }
    // A multi-part alternative: one of its parts (placed alone, at its place on the All canvas). The "Single part"
    // (all parts together) is offered only to a part that already uses it.
    if info.parts > 1 {
        // A part of a multi-part component placed as a group is one of its parts for good: its part is fixed.
        let grouped = part.group != 0;
        ui_kit::prop_row(ui, "Part", |ui| {
            let cur = part.part;
            let mut chosen = cur;
            let label = |k: u8| {
                if k == 0 {
                    "Single part".to_string()
                } else {
                    format!("Part {}", part_letter(k))
                }
            };
            ui.add_enabled_ui(!grouped, |ui| {
                crate::ui_kit::combo(ui, "part_unit", label(cur), crate::ui_kit::ComboW::Medium, |ui| {
                    if cur == 0 {
                        ui.selectable_value(&mut chosen, 0, label(0));
                    }
                    for k in 1..=info.parts {
                        ui.selectable_value(&mut chosen, k, label(k));
                    }
                });
            });
            if chosen != cur {
                part.part = chosen;
                changed = true;
            }
        });
    }
    ui_kit::prop_row(ui, "Description", |ui| {
        let default_desc = format!("{} {}", part.symbol, part.value);
        changed |= ui
            .add(
                egui::TextEdit::multiline(&mut part.description)
                    .desired_rows(2)
                    .desired_width(crate::ui_kit::FORM_VALUE_W)
                    .hint_text(default_desc),
            )
            .changed();
    });
    ui_kit::prop_row(ui, "Type", |ui| {
        // With a variant active the Type shown and written is the variant's; the override is stored in the
        // project by the app (`SheetState::variant_req`), and "in variant" says so.
        let mut ty = eff;
        crate::ui_kit::combo(ui, "part_type", ty.label(), crate::ui_kit::ComboW::Medium, |ui| {
            for t in PartType::ALL {
                ui.selectable_value(&mut ty, t, t.label());
            }
        });
        if ty != eff {
            match st.variant_name.clone() {
                None => part.bom_type = ty,
                Some(v) => st.variant_req = Some((v, part.designator.clone(), (ty != part.bom_type).then_some(ty))),
            }
            changed = true;
        }
        if let Some(v) = &st.variant_name {
            ui.weak(format!("in variant {v}"));
        }
    });
    // Library status of the component: the status, what differs, and Update.
    if st.lib_row.as_ref().is_some_and(|row| lib_status_rows(ui, row)) {
        st.lib_update = true;
    }
    // The library component the part comes from (read only); Choose... opens the Components pane for its symbol.
    ui_kit::prop_row(ui, "Design Item ID", |ui| {
        let name = if part.component.is_empty() { "-" } else { part.component.as_str() };
        ui.weak(name);
    });
    ui_kit::prop_row(ui, "", |ui| {
        if ui
            .add(egui::Button::new("Choose\u{2026}").min_size(vec2(60.0, 20.0)))
            .on_hover_text("Show the components of this symbol")
            .clicked()
        {
            st.components_req = Some(part.symbol.clone());
        }
    });
    ui_kit::prop_row(ui, "Source", |ui| {
        let w = ui.available_width();
        read_field(ui, st.part_source.label(), w);
    });
    // A symbol with alternatives: the alternative the part draws. Changing it puts the part on its first part.
    // Hidden when the symbol has none.
    if info.alts.len() > 1 {
        ui_kit::prop_row(ui, "Alternative", |ui| {
            let cur = part.alt.min(info.alts.len() as u8 - 1);
            let mut chosen = cur;
            crate::ui_kit::combo(ui, "part_alt", info.alts[cur as usize].0.as_str(), crate::ui_kit::ComboW::Medium, |ui| {
                for (i, (name, _)) in info.alts.iter().enumerate() {
                    ui.selectable_value(&mut chosen, i as u8, name.as_str());
                }
            });
            if chosen != cur {
                part.alt = chosen;
                part.part = 1;
                changed = true;
            }
        });
    }
    changed
}

/// The library status of a schematic component on two rows, as the schematic form wants them: the state (read
/// only), then Update on a row of its own. Same state, colours and Update as `project::libsync::row_ui`. Returns true
/// when Update was clicked.
pub fn lib_status_rows(ui: &mut Ui, row: &crate::project::libsync::LibRow) -> bool {
    use crate::project::libsync::{Placed, SyncState};
    let color = match row.state {
        SyncState::UpToDate => Color32::from_rgb(0x7f, 0xb0, 0x69),
        SyncState::LibraryNewer => Color32::from_rgb(0xd9, 0xa4, 0x41),
        SyncState::LocalEdits => Color32::from_rgb(0xd9, 0x77, 0x5a),
        SyncState::NotInLibrary => pal::WEAK,
    };
    let hover = match (row.state, row.hover.is_empty()) {
        (SyncState::NotInLibrary, _) => "The system library has no component of this name".to_string(),
        (_, true) => row.state.label().to_string(),
        (_, false) => row.hover.clone(),
    };
    let parts = row.placed.iter().filter(|p| matches!(p, Placed::Part { .. })).count();
    let footprints = row.placed.len() - parts;
    let update_hover = format!("Updates {parts} parts and {footprints} footprints");
    let label = if row.components > 1 {
        format!("Update ({} components)", row.components)
    } else {
        "Update".to_string()
    };
    let mut clicked = false;
    ui_kit::prop_row(ui, "Library", |ui| {
        ui.label(egui::RichText::new(row.state.label()).color(color)).on_hover_text(hover);
    });
    ui_kit::prop_row(ui, "", |ui| {
        let can = matches!(row.state, SyncState::LibraryNewer | SyncState::LocalEdits);
        let resp = ui_kit::fit_button_enabled(ui, can, &label, &[&label, "Update"]);
        if can {
            resp.clone().on_hover_text(update_hover);
        }
        clicked = resp.clicked();
    });
    clicked
}

/// The temp-memory key of a Replace Component request from the Properties: the designators to replace. The app reads
/// it after the panel is drawn and opens the window (`Action::ReplaceComponent`).
pub const REPLACE_REQ: &str = "part_replace_req";

/// Parameters section: table of Name, Value and an eye per row (drawn on the sheet or not); name and
/// value are edited in the row; a click selects the whole row; then Add and Remove.
fn parameters(ui: &mut Ui, part: &mut Part, st: &mut SheetState) -> bool {
    let mut changed = false;
    ui_kit::section(ui, "Parameters", &mut st.sections[2]);
    if !st.sections[2] {
        return false;
    }
    let uid = part.uid;
    let sel_id = Id::new(("part_param_sel", uid));
    let focus_id = Id::new(("part_param_focus", uid));
    let err_id = Id::new("part_param_err");
    let mut sel = ui.data(|d| d.get_temp::<Option<usize>>(sel_id)).flatten().filter(|k| *k < part.params.len());
    let focus_row = ui.data_mut(|d| d.remove_temp::<usize>(focus_id));
    let shown = part.shown_params.clone();
    let mut toggles: Vec<(String, bool)> = vec![];
    let mut renames: Vec<(usize, String)> = vec![];
    let mut fresh_focus = false;
    let defs = [
        ColumnDef::new("name", "Name", true, 110.0),
        ColumnDef::new("value", "Value", true, 120.0),
        ColumnDef::new("eye", "", true, 28.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "part_params", &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), "part_params", &ids, part.params.len(), &["name", "value"], |i, c| {
        SortVal::Text(if c == "value" { part.params[i].1.clone() } else { part.params[i].0.clone() })
    });
    let mut shown_sel = view.display(sel);
    let mut clicked: Option<usize> = None;
    let table = view.apply(Table::new("part_params", &[]).columns(&mut saved.set, &defs), &mut clicked);
    let params = &mut part.params;
    let n = params.len();
    table.show(
        ui,
        n,
        &mut shown_sel,
        &mut |ui, row, col, rect, _| {
            // Every access to the parameters goes through the data row (the sort may have moved the row).
            let dr = view.data(row);
            match ids[col].as_str() {
                "name" => {
                    let eid = Id::new(("part_param_name", uid, dr));
                    let mut buf = ui.data(|m| m.get_temp::<String>(eid)).unwrap_or_else(|| params[dr].0.clone());
                    let r = ui.put(
                        props_table::cell_inner(rect),
                        egui::TextEdit::singleline(&mut buf).id(eid).frame(false).desired_width(rect.width() - 4.0),
                    );
                    if focus_row == Some(dr) {
                        r.request_focus();
                        let mut state = egui::TextEdit::load_state(ui.ctx(), eid).unwrap_or_default();
                        let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(buf.chars().count()));
                        state.cursor.set_char_range(Some(range));
                        state.store(ui.ctx(), eid);
                    }
                    fresh_focus |= r.gained_focus();
                    if r.lost_focus() {
                        ui.data_mut(|m| m.remove_temp::<String>(eid));
                        renames.push((dr, buf));
                    } else if r.has_focus() {
                        ui.data_mut(|m| m.insert_temp(eid, buf));
                    }
                }
                "value" => {
                    let r = ui.put(
                        props_table::cell_inner(rect),
                        egui::TextEdit::singleline(&mut params[dr].1).frame(false).desired_width(rect.width() - 4.0),
                    );
                    fresh_focus |= r.gained_focus();
                    changed |= r.changed();
                }
                _ => {
                    let mut on = part_text::param_shown_in(&shown, &params[dr].0);
                    let r = egui::Rect::from_min_size(rect.min + vec2(5.0, 2.0), vec2(18.0, 18.0));
                    if ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| ui_kit::eye_toggle(ui, &mut on)).inner {
                        toggles.push((params[dr].0.clone(), on));
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), "part_params", clicked);
    saved.end(ui);
    sel = shown_sel.map(|x| view.data(x));
    if sel.is_none() && n == 0 {
        ui.weak("No parameters");
    }
    if fresh_focus {
        st.prop_editing = false;
    }
    for (name, on) in toggles {
        part_text::set_param_shown(part, &name, on);
        st.prop_editing = false;
        changed = true;
    }
    for (row, new) in renames {
        match rename_param(part, row, &new) {
            Ok(true) => {
                st.prop_editing = false;
                changed = true;
                ui.data_mut(|d| d.remove_temp::<String>(err_id));
            }
            Ok(false) => {}
            Err(e) => ui.data_mut(|d| d.insert_temp(err_id, e)),
        }
    }
    if let Some(e) = ui.data(|d| d.get_temp::<String>(err_id)) {
        ui.colored_label(Color32::from_rgb(0xe0, 0x60, 0x60), e);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if crate::ui_kit::fit_button(ui, "Add", &["Add", "Remove"]).clicked() {
            let name = new_param_name(&part.params);
            part.params.push((name, String::new()));
            sel = Some(part.params.len() - 1);
            ui.data_mut(|d| {
                d.insert_temp(focus_id, part.params.len() - 1);
                d.remove_temp::<String>(err_id);
            });
            st.prop_editing = false;
            changed = true;
        }
        ui.add_enabled_ui(sel.is_some(), |ui| {
            if crate::ui_kit::fit_button(ui, "Remove", &["Add", "Remove"]).clicked() {
                if let Some(k) = sel.take() {
                    let (name, _) = part.params.remove(k);
                    part_text::set_param_shown(part, &name, false);
                    st.prop_editing = false;
                    changed = true;
                }
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
    ui.add_space(4.0);
    changed
}

/// Graphical section: the colours of this part's drawing on the sheet (fill, line, pin). Each is the sheet's colour
/// until it is changed; "Default" takes the sheet's colour back. The Alternative is in General.
fn graphical(ui: &mut Ui, part: &mut Part, defaults: &super::draw::SchColors) -> bool {
    let open_id = Id::new("part_graphical_open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    ui_kit::section(ui, "Graphical", &mut open);
    ui.data_mut(|d| d.insert_temp(open_id, open));
    let mut changed = false;
    if open {
        changed |= colour_row(ui, "Fill Color", &mut part.colours.fill, defaults.body_fill);
        changed |= colour_row(ui, "Line Color", &mut part.colours.line, defaults.body_line);
        changed |= colour_row(ui, "Pin Color", &mut part.colours.pin, defaults.pin);
    }
    changed
}

/// One colour of a part's override: a colour picker (starting from the sheet's colour) and "Default" to clear it.
/// Returns true when the override changed.
fn colour_row(ui: &mut Ui, label: &str, ov: &mut Option<[u8; 3]>, default: Color32) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, label, |ui| {
        let mut c = ov.unwrap_or([default.r(), default.g(), default.b()]);
        if ui_kit::colour_pick_rgb(ui, &mut c) {
            *ov = Some(c);
            changed = true;
        }
        if ui.add_enabled(ov.is_some(), egui::Button::new("Default")).clicked() {
            *ov = None;
            changed = true;
        }
    });
    changed
}

// ---------------------------------------------------------------- several components

/// True when every selected object is a component of the sheet.
pub fn all_parts(sheet: &Sheet, st: &SheetState) -> bool {
    let set = current(st);
    !set.is_empty() && set.iter().all(|s| matches!(s, Sel::Part(i) if *i < sheet.parts.len()))
}

/// Properties of the selected components: the shared fields, changed for all of them at once.
/// Returns true when the sheet changed.
pub fn multi_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, mm: bool) -> bool {
    // Library status of the selected components: the worst one, and Update (k components).
    if st.lib_row.as_ref().is_some_and(|row| lib_status_rows(ui, row)) {
        st.lib_update = true;
    }
    let um = st.unit_mm();
    let idx: Vec<usize> = current(st)
        .iter()
        .filter_map(|s| match s {
            Sel::Part(i) if *i < sheet.parts.len() => Some(*i),
            _ => None,
        })
        .collect();
    let sh = shared(&sheet.parts, &idx);
    let mut changed = false;
    // Power ports are parts too: they share the location rows and their name's size, not the component rows.
    let power = idx.iter().all(|&i| sheet.parts.get(i).is_some_and(|p| sheet.is_power(p)));
    ui.label(ui_kit::bold_text(format!(
        "{} {} selected",
        idx.len(),
        if power { "power ports" } else { "components" }
    )));
    ui.separator();
    ui.weak(format!(
        "A \"{MIXED}\" field holds different values; a change applies to all selected components."
    ));
    ui.add_space(4.0);

    let vis = vis_shared(&sheet.parts, &idx);
    ui_kit::section(ui, "General", &mut st.sections[0]);
    if st.sections[0] && power {
        changed |= power_rows(ui, sheet, &idx);
    }
    if st.sections[0] && !power {
        ui_kit::prop_row(ui, "Designator", |ui| {
            ui.label(MIXED);
            if let Some(show) = ui_kit::eye_toggle_mixed(ui, vis.designator) {
                apply_each(&mut sheet.parts, &idx, |p| p.hide_designator = !show);
                changed = true;
            }
        });
        ui_kit::prop_row(ui, "Comment", |ui| {
            let mut v = sh.value.clone().unwrap_or_default();
            let hint = if sh.value.is_none() { MIXED } else { "" };
            let w = ui.available_width() - 30.0;
            if ui.add(egui::TextEdit::singleline(&mut v).hint_text(hint).desired_width(w)).changed() {
                apply_each(&mut sheet.parts, &idx, |p| p.value = v.clone());
                changed = true;
            }
            if let Some(show) = ui_kit::eye_toggle_mixed(ui, vis.comment) {
                apply_each(&mut sheet.parts, &idx, |p| p.hide_comment = !show);
                changed = true;
            }
        });
        ui_kit::prop_row(ui, "Description", |ui| {
            let mut v = sh.description.clone().unwrap_or_default();
            let hint = if sh.description.is_none() { MIXED } else { "" };
            if ui
                .add(
                    egui::TextEdit::multiline(&mut v)
                        .desired_rows(2)
                        .hint_text(hint)
                        .desired_width(crate::ui_kit::FORM_VALUE_W),
                )
                .changed()
            {
                apply_each(&mut sheet.parts, &idx, |p| p.description = v.clone());
                changed = true;
            }
        });
        // Type (BOM): Standard, Do Not Place, Not in BOM...
        let ty = common(&idx.iter().filter_map(|&i| sheet.parts.get(i)).map(|p| p.bom_type).collect::<Vec<_>>());
        let opts: Vec<(PartType, String)> = PartType::ALL.iter().map(|t| (*t, t.label().to_string())).collect();
        ui_kit::prop_row(ui, "Type", |ui| {
            if let Some(t) = crate::ui_kit::mixed::MixedChoice::new("multi_type", ty, &opts).show(ui) {
                apply_each(&mut sheet.parts, &idx, |p| p.bom_type = t);
                changed = true;
            }
        });
        // Footprint: when every part comes from the same component, its footprints to choose from.
        let comp = common(&idx.iter().filter_map(|&i| sheet.parts.get(i)).map(|p| p.component.clone()).collect::<Vec<_>>());
        let fps = st.fp_names.clone();
        let cur_fp = common(&idx.iter().filter_map(|&i| sheet.parts.get(i)).map(|p| p.footprint.clone()).collect::<Vec<_>>());
        ui_kit::prop_row(ui, "Footprint", |ui| {
            if comp.as_deref().is_some_and(|c| !c.is_empty()) && fps.len() > 1 {
                let opts: Vec<(usize, String)> = fps.iter().cloned().enumerate().collect();
                let cur = cur_fp.as_ref().and_then(|f| fps.iter().position(|x| x == f));
                if let Some(k) = crate::ui_kit::mixed::MixedChoice::new("multi_fp", cur, &opts).show(ui) {
                    let name = fps[k].clone();
                    apply_each(&mut sheet.parts, &idx, |p| p.footprint = name.clone());
                    changed = true;
                }
            } else {
                let w = ui.available_width();
                read_field(
                    ui,
                    cur_fp
                        .as_deref()
                        .filter(|f| !f.is_empty())
                        .unwrap_or(if cur_fp.is_some() { "-" } else { MIXED }),
                    w,
                );
            }
        });
        // Variant State of the selected components in the active variant (Fitted / Not Fitted).
        let designators: Vec<String> = idx.iter().filter_map(|&i| sheet.parts.get(i)).map(|p| p.designator.clone()).collect();
        let symbol = idx.first().and_then(|&i| sheet.parts.get(i)).map_or(String::new(), |p| p.symbol.clone());
        changed |= super::props_part_variant::variant_rows(ui, st, &designators, &symbol);
    }

    ui_kit::section(ui, "Location", &mut st.sections[1]);
    if st.sections[1] {
        // The absolute location of each part: a typed X or Y moves every part to it (see `location_rows`).
        let set: Vec<Sel> = idx.iter().map(|&i| Sel::Part(i)).collect();
        let go = st.grid_origin(sheet);
        changed |= super::props_multi::location_rows(ui, sheet, &set, go, mm, um);
        ui_kit::prop_row(ui, "Rotation", |ui| {
            let mut rot = sh.rot.unwrap_or(0);
            let text = sh.rot.map_or(MIXED.to_string(), deg_label);
            crate::ui_kit::combo(ui, "multi_rot", text, crate::ui_kit::ComboW::Medium, |ui| {
                for r in ROTS_CCW {
                    if ui.selectable_label(sh.rot == Some(r), deg_label(r)).clicked() {
                        rot = r;
                        apply_each(&mut sheet.parts, &idx, |p| p.rot = rot);
                        changed = true;
                    }
                }
            });
        });
        // Mirror X / Y on one row: "—" in a box where the parts differ, a click sets the flag on all.
        let (mx, my) = crate::ui_kit::mixed::mirror_row_mixed(ui, "multi_mirror", sh.mirror_x, sh.mirror_y);
        if let Some(on) = mx {
            apply_each(&mut sheet.parts, &idx, |p| p.mirror_x = on);
            changed = true;
        }
        if let Some(on) = my {
            apply_each(&mut sheet.parts, &idx, |p| p.mirror_y = on);
            changed = true;
        }
        // The padlock of the parts, as the single part's: a mixed one locks all.
        let locked: Vec<bool> = idx.iter().filter_map(|&i| sheet.parts.get(i)).map(|p| p.locked).collect();
        if let Some(on) = ui_kit::lock_row_mixed(ui, common(&locked)) {
            apply_each(&mut sheet.parts, &idx, |p| p.locked = on);
            changed = true;
        }
    }

    ui_kit::section(ui, "Parameters", &mut st.sections[2]);
    if st.sections[2] && !power {
        for (name, state) in &vis.params {
            // The value all the parts give the parameter, or "—"; a value typed sets it on every part.
            let vals: Vec<String> = idx
                .iter()
                .filter_map(|&i| sheet.parts.get(i))
                .filter_map(|p| p.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
                .collect();
            let val = common(&vals);
            ui_kit::prop_row(ui, name, |ui| {
                let w = (ui.available_width() - 30.0).max(40.0);
                if let Some(v) = crate::ui_kit::mixed::MixedText::new(("multi_param", name.as_str()), val.as_deref())
                    .width(w)
                    .show(ui)
                {
                    apply_each(&mut sheet.parts, &idx, |p| {
                        if let Some(slot) = p.params.iter_mut().find(|(k, _)| k == name) {
                            slot.1 = v.clone();
                        }
                    });
                    changed = true;
                }
                if let Some(show) = ui_kit::eye_toggle_mixed(ui, *state) {
                    apply_each(&mut sheet.parts, &idx, |p| part_text::set_param_shown(p, name, show));
                    changed = true;
                }
            });
        }
        if vis.params.is_empty() {
            ui.weak("No common parameters");
        }
    }
    changed
}

/// The rows of several power ports: the size of their net names (the name style's size; "—" when they differ).
fn power_rows(ui: &mut Ui, sheet: &mut Sheet, idx: &[usize]) -> bool {
    let sizes: Vec<f32> = idx
        .iter()
        .filter_map(|&i| sheet.parts.get(i))
        .map(|p| p.name_style.as_ref().and_then(|s| s.size).unwrap_or(8.0))
        .collect();
    let mut changed = false;
    ui_kit::prop_row(ui, "Name Size", |ui| {
        if let Some(v) = crate::ui_kit::mixed::MixedF32::new("multi_pw_size", common(&sizes))
            .decimals(2)
            .range(1.0, 200.0)
            .show(ui)
        {
            apply_each(&mut sheet.parts, idx, |p| {
                let mut s = p.name_style.clone().unwrap_or_default();
                s.size = Some(v);
                p.name_style = Some(s);
            });
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    mod toggles {
        use super::*;
        use crate::ui_kit::{test_drive, toggle_rects};

        fn sheet() -> Sheet {
            let mut sheet = Sheet::default();
            for (i, des) in ["R1", "R2"].iter().enumerate() {
                sheet.parts.push(super::part("Resistor", des, i as f32 * 100.0, 0, "1k", ""));
            }
            sheet.ensure_defs();
            sheet
        }

        fn state() -> SheetState {
            let mut st = SheetState::new();
            st.sections = [true; 4];
            st
        }

        #[test]
        fn the_padlock_locks_a_part_and_the_eyes_hide_its_designator_and_comment() {
            let ctx = test_drive::ctx();
            let (mut sheet, mut st) = (sheet(), state());
            let mut f = |ui: &mut Ui| {
                part_ui(ui, &mut sheet, &mut st, 0, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            let lock = toggle_rects(&ctx, "lock")[0];
            let eyes = toggle_rects(&ctx, "eye");
            test_drive::click(&ctx, lock.center(), &mut f);
            test_drive::click(&ctx, eyes[0].center(), &mut f);
            test_drive::click(&ctx, eyes[1].center(), &mut f);
            drop(f);
            let p = &sheet.parts[0];
            assert!(p.locked, "the padlock locked the part");
            assert!(p.hide_designator && p.hide_comment, "the eyes hid the designator and the comment");
            assert!(!sheet.parts[1].locked);
        }

        #[test]
        fn a_part_shows_one_mirror_row_and_a_lock_row_and_its_y_box_mirrors_it() {
            use crate::ui_kit::mixed::mirror_rects;
            use crate::ui_kit::prop_labels;
            let ctx = test_drive::ctx();
            let (mut sheet, mut st) = (sheet(), state());
            let mut f = |ui: &mut Ui| {
                part_ui(ui, &mut sheet, &mut st, 0, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            let labels = prop_labels(&ctx);
            assert_eq!(labels.iter().filter(|l| *l == "Mirror").count(), 1, "one Mirror row: {labels:?}");
            assert!(!labels.iter().any(|l| l == "Mirror X" || l == "Mirror Y"), "no Mirror X / Mirror Y rows");
            assert!(labels.iter().any(|l| l == "Lock"), "the padlock row says Lock");
            let boxes = mirror_rects(&ctx, "part_mirror");
            test_drive::click(&ctx, boxes[1].center(), &mut f);
            drop(f);
            assert!(sheet.parts[0].mirror_y && !sheet.parts[0].mirror_x, "Y mirrored, X left");
        }

        #[test]
        fn several_parts_show_a_mixed_mirror_and_a_click_mirrors_them_all() {
            use crate::ui_kit::mixed::mirror_rects;
            use crate::ui_kit::prop_labels;
            let ctx = test_drive::ctx();
            let (mut sheet, mut st) = (sheet(), state());
            sheet.parts[1].mirror_x = true;
            st.sel = Sel::Part(0);
            st.multi = vec![Sel::Part(0), Sel::Part(1)];
            let mut f = |ui: &mut Ui| {
                multi_ui(ui, &mut sheet, &mut st, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            let labels = prop_labels(&ctx);
            assert_eq!(labels.iter().filter(|l| *l == "Mirror").count(), 1, "one Mirror row: {labels:?}");
            assert!(labels.iter().any(|l| l == "Lock"), "Lock in the multi-selection");
            let boxes = mirror_rects(&ctx, "multi_mirror");
            test_drive::click(&ctx, boxes[0].center(), &mut f);
            drop(f);
            assert!(sheet.parts.iter().all(|p| p.mirror_x), "the mixed X box mirrors every part");
            assert!(sheet.parts.iter().all(|p| !p.mirror_y), "Y untouched");
        }

        /// The rows of the Location section from `Location` on, up to and with Lock.
        fn location_block(labels: &[String]) -> Vec<String> {
            let at = labels.iter().position(|l| l == "Location").expect("a Location row");
            let lock = labels.iter().position(|l| l == "Lock").expect("a Lock row");
            assert!(lock > at, "Lock comes after Location: {labels:?}");
            labels[at..=lock].to_vec()
        }

        /// Several parts: Lock closes the Location section after Location, Rotation and Mirror, in the single part's
        /// order.
        #[test]
        fn lock_follows_location_for_several_parts_as_for_one() {
            use crate::ui_kit::prop_labels;
            let ctx = test_drive::ctx();
            let (mut sheet, mut st) = (sheet(), state());
            let mut f = |ui: &mut Ui| {
                part_ui(ui, &mut sheet, &mut st, 0, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            drop(f);
            let single = location_block(&prop_labels(&ctx));
            assert_eq!(single, ["Location", "Rotation", "Mirror", "Lock"]);
            st.sel = Sel::Part(0);
            st.multi = vec![Sel::Part(0), Sel::Part(1)];
            let mut f = |ui: &mut Ui| {
                multi_ui(ui, &mut sheet, &mut st, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            assert_eq!(location_block(&prop_labels(&ctx)), single);
        }

        #[test]
        fn a_mixed_padlock_over_several_parts_locks_them_all() {
            let ctx = test_drive::ctx();
            let (mut sheet, mut st) = (sheet(), state());
            sheet.parts[1].locked = true;
            st.sel = Sel::Part(0);
            st.multi = vec![Sel::Part(0), Sel::Part(1)];
            let mut f = |ui: &mut Ui| {
                multi_ui(ui, &mut sheet, &mut st, true);
            };
            test_drive::run(&ctx, vec![], &mut f);
            let lock = toggle_rects(&ctx, "lock")[0];
            test_drive::click(&ctx, lock.center(), &mut f);
            drop(f);
            assert!(sheet.parts.iter().all(|p| p.locked), "both locked");
        }
    }

    #[test]
    fn rotation_reads_in_counter_clockwise_degrees() {
        assert_eq!(deg_label(0), "0°");
        assert_eq!(deg_label(crate::model::turn_ccw_rot(0)), "90°", "one Space from 0");
        assert_eq!(deg_label(2), "180°");
        assert_eq!(ROTS_CCW.map(deg_label), ["0°", "90°", "180°", "270°"]);
    }

    #[test]
    fn power_shapes_are_builtin_power_objects() {
        for (sym, _) in POWER_SHAPES {
            let def = builtin_symbol(sym).unwrap_or_else(|| panic!("{sym} is not built in"));
            assert!(def.power.is_some(), "{sym}");
        }
    }

    fn part(symbol: &str, des: &str, x: f32, rot: u8, value: &str, component: &str) -> Part {
        Part {
            uid: 0,
            symbol: symbol.into(),
            pos: [x, 0.0],
            rot,
            designator: des.into(),
            value: value.into(),
            description: String::new(),
            component: component.into(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn common_is_the_shared_value_or_none() {
        assert_eq!(common(&[3, 3, 3]), Some(3));
        assert_eq!(common(&[3, 4]), None);
        assert_eq!(common::<u8>(&[]), None);
    }

    #[test]
    fn apply_each_changes_only_the_selected_parts() {
        let mut parts = vec![
            part("Resistor", "R1", 0.0, 0, "1k", ""),
            part("Resistor", "R2", 1.0, 0, "2k", ""),
            part("Resistor", "R3", 2.0, 0, "3k", ""),
        ];
        apply_each(&mut parts, &[0, 2, 9], |p| p.rot = 2);
        assert_eq!(parts.iter().map(|p| p.rot).collect::<Vec<_>>(), vec![2, 0, 2]);
        apply_each(&mut parts, &[1], |p| p.value = "*".into());
        assert_eq!(parts[1].value, "*");
        assert_eq!(parts[0].value, "1k");
    }

    #[test]
    fn shared_reports_mixed_fields_as_none() {
        let parts = vec![part("Capacitor", "C1", 5.0, 1, "100n", ""), part("Capacitor", "C2", 5.0, 3, "100n", "")];
        let s = shared(&parts, &[0, 1]);
        assert_eq!(s.value.as_deref(), Some("100n"));
        assert_eq!(s.x, Some(5.0));
        assert_eq!(s.rot, None, "rotations differ, shown as *");
        assert_eq!(s.mirror_x, Some(false));
        assert_eq!(s.y, Some(0.0));
    }

    #[test]
    fn multi_selection_visibility_is_mixed_when_parts_differ() {
        let mut a = part("Resistor", "R1", 0.0, 0, "1k", "");
        let mut b = part("Resistor", "R2", 1.0, 0, "2k", "");
        a.params = vec![("Power".into(), "0.1W".into()), ("Only A".into(), "x".into())];
        b.params = vec![("Power".into(), "0.25W".into())];
        let mut parts = vec![a, b];
        let v = vis_shared(&parts, &[0, 1]);
        assert_eq!(v.designator, Some(true));
        assert_eq!(v.params, vec![("Power".to_string(), Some(false))], "only common parameters, all hidden");
        part_text::set_param_shown(&mut parts[0], "Power", true);
        parts[1].hide_comment = true;
        let v = vis_shared(&parts, &[0, 1]);
        assert_eq!(v.params, vec![("Power".to_string(), None)]);
        assert_eq!(v.comment, None);
        apply_each(&mut parts, &[0, 1], |p| part_text::set_param_shown(p, "Power", true));
        assert_eq!(vis_shared(&parts, &[0, 1]).params[0].1, Some(true));
    }

    #[test]
    fn new_parameter_names_are_unique() {
        assert_eq!(new_param_name(&[]), "Parameter");
        let p = vec![("Parameter".to_string(), String::new())];
        assert_eq!(new_param_name(&p), "Parameter 2");
        let p = vec![("Parameter".to_string(), String::new()), ("Parameter 2".to_string(), String::new())];
        assert_eq!(new_param_name(&p), "Parameter 3");
    }

    #[test]
    fn renaming_a_parameter_refuses_duplicates_and_keeps_the_eye() {
        let mut p = part("Resistor", "R1", 0.0, 0, "1k", "");
        p.params = vec![("Power".into(), "0.1W".into()), ("Tolerance".into(), "1%".into())];
        part_text::set_param_shown(&mut p, "Power", true);
        assert!(rename_param(&mut p, 1, "power").is_err(), "case is ignored");
        assert!(rename_param(&mut p, 0, "Tolerance").is_err());
        assert!(rename_param(&mut p, 0, "  ").is_err());
        assert_eq!(p.params[0].0, "Power", "a refused name changes nothing");
        assert_eq!(rename_param(&mut p, 0, "Power"), Ok(false));
        assert_eq!(rename_param(&mut p, 0, "Rating"), Ok(true));
        assert_eq!(p.params[0], ("Rating".to_string(), "0.1W".to_string()));
        assert!(part_text::param_shown(&p, "Rating") && !part_text::param_shown(&p, "Power"));
        assert_eq!(part_text::comment_lines(&p), vec!["1k", "0.1W"]);
    }

    #[test]
    fn sections_follow_the_spec_order() {
        let at = |n: &str| SECTION_ORDER.iter().position(|s| *s == n).expect("section");
        assert_eq!(&SECTION_ORDER[..5], &["Location", "General", "Variant", "Footprint", "Pins"]);
        assert!(at("Pins") < at("Net Information") && at("Net Information") < at("Parameters"));
        assert!(at("Parameters") < at("Graphical") && at("Graphical") < at("Links") && at("Links") < at("Models") && at("Models") < at("Rules"));
    }

    #[test]
    fn footprints_come_from_the_component_then_the_symbol() {
        let by_comp = footprints_of(&part("Resistor", "R1", 0.0, 0, "10k", "RES_10K_0603"));
        assert_eq!(by_comp.first().map(String::as_str), Some("RES-0603"));
        let by_sym = footprints_of(&part("Capacitor", "C1", 0.0, 0, "100n", ""));
        assert_eq!(by_sym, vec!["CAP-0603".to_string()]);
        assert!(footprints_of(&part("Unknown Symbol", "X1", 0.0, 0, "", "")).is_empty());
    }

    #[test]
    fn footprint_names_come_from_the_project_copy_then_the_system_library() {
        use crate::library::LibComponent;
        let comp = |name: &str, fps: &[&str]| LibComponent {
            name: name.into(),
            footprints: fps.iter().map(|f| f.to_string()).collect(),
            ..LibComponent::blank()
        };
        let mut p = part("Diode", "D1", 0.0, 0, "USBLC6-2SC6", "");
        p.component = "ESD_2CH".into();
        let project = vec![comp("ESD_2CH", &["SOT-23-6"])];
        let system = vec![comp("ESD_2CH", &["SOT-23-5"]), comp("OTHER", &["X"])];
        // Only the project library copy has the component.
        assert_eq!(footprint_names(&p, &project, &[]), vec!["SOT-23-6".to_string()]);
        // Only the system library has it.
        assert_eq!(footprint_names(&p, &[], &system), vec!["SOT-23-5".to_string()]);
        // The project copy wins over the system library.
        assert_eq!(footprint_names(&p, &project, &system), vec!["SOT-23-6".to_string()]);
        // A footprint the part has that the list lacks comes first.
        p.footprint = "SOT-23-3".into();
        assert_eq!(footprint_names(&p, &project, &system), vec!["SOT-23-3".to_string(), "SOT-23-6".to_string()]);
        // A footprint already listed is not repeated.
        p.footprint = "SOT-23-6".into();
        assert_eq!(footprint_names(&p, &project, &system), vec!["SOT-23-6".to_string()]);
        // Nowhere listed: the symbol's default footprint (none for an unknown symbol).
        let bare = part("Unknown Symbol", "X1", 0.0, 0, "", "NOPE");
        assert!(footprint_names(&bare, &project, &system).is_empty());
    }

    #[test]
    fn pins_follow_the_part_of_a_multi_part_symbol() {
        let mut sheet = Sheet::default();
        sheet.use_symbol("Resistor");
        let mut def = sheet.symbols.get("Resistor").cloned().expect("built-in resistor");
        def.parts = 2;
        def.pins.truncate(2);
        def.pins[0].part = 1;
        def.pins[1].part = 2;
        sheet.symbols.insert("Resistor".into(), def);
        let mut p = part("Resistor", "R1", 0.0, 0, "10k", "");
        p.part = 2;
        let pins = pins_of(&sheet, &p);
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].part, 2);
        p.part = 0;
        assert_eq!(pins_of(&sheet, &p).len(), 2, "a single part shows every pin");
    }

    #[test]
    fn board_memberships_list_the_classes_and_the_rooms_of_each_designator() {
        let classes = vec![crate::model::ComponentClass {
            name: "Power".into(),
            members: vec!["C1".into()],
        }];
        let rooms = vec![("Analog".to_string(), vec![9u64])];
        let fps = vec![(9u64, "C2".to_string())];
        let m = membership_of(&classes, &rooms, &fps);
        assert!(m.contains(&("C1".to_string(), "Component Class", "Power".to_string())));
        assert!(m.contains(&("C2".to_string(), "Room", "Analog".to_string())));
        assert_eq!(m.len(), 2);
    }
}

#[cfg(test)]
mod rules_tests {
    use super::*;
    use crate::units::Nm;

    fn rule(name: &str, scope: Scope, scope2: Scope, kind: RuleKind, enabled: bool) -> Rule {
        Rule {
            name: name.into(),
            enabled,
            priority: 1,
            scope,
            scope2,
            kind,
        }
    }

    fn set(rules: Vec<Rule>) -> RuleSet {
        RuleSet {
            name: "t".into(),
            rules,
            notes: Default::default(),
        }
    }

    #[test]
    fn a_rule_applies_through_the_nets_of_the_part_or_its_component() {
        let rules = set(vec![
            rule("GND gap", Scope::Net("GND".into()), Scope::All, RuleKind::Clearance { min: Nm(200_000) }, true),
            rule(
                "VCC gap",
                Scope::Net("VCC".into()),
                Scope::Net("VCC".into()),
                RuleKind::Clearance { min: Nm(200_000) },
                true,
            ),
            rule("Power width", Scope::ComponentClass("Power".into()), Scope::All, RuleKind::UnroutedNet, true),
            rule("Off", Scope::Net("GND".into()), Scope::All, RuleKind::UnroutedNet, false),
            rule("Only U1", Scope::Component("U1".into()), Scope::All, RuleKind::UnroutedNet, true),
        ]);
        let props = vec![
            ObjectProps {
                net: Some("GND".into()),
                ..Default::default()
            },
            ObjectProps {
                component: Some("C3".into()),
                component_classes: vec!["Power".into()],
                ..Default::default()
            },
        ];
        let names: Vec<String> = rules_matching(&rules, &props).into_iter().map(|r| r.0).collect();
        assert_eq!(names, vec!["GND gap".to_string(), "Power width".to_string()]);
    }

    #[test]
    fn a_unary_rule_ignores_its_second_scope() {
        let rules = set(vec![rule("Silk", Scope::Net("GND".into()), Scope::All, RuleKind::UnroutedNet, true)]);
        let props = vec![ObjectProps {
            net: Some("SIG".into()),
            ..Default::default()
        }];
        assert!(rules_matching(&rules, &props).is_empty());
        let clear = set(vec![rule(
            "Gap",
            Scope::Net("GND".into()),
            Scope::All,
            RuleKind::Clearance { min: Nm(200_000) },
            true,
        )]);
        assert_eq!(rules_matching(&clear, &props).len(), 1);
    }

    #[test]
    fn no_rule_gives_no_rows() {
        let rules = set(vec![rule("GND gap", Scope::Net("GND".into()), Scope::All, RuleKind::UnroutedNet, true)]);
        let props = vec![ObjectProps {
            net: Some("SIG".into()),
            ..Default::default()
        }];
        assert!(rules_matching(&rules, &props).is_empty());
    }
}
