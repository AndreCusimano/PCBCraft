//! Properties of tracks: one track, or several tracks at once (the Track rows of the reference
//! Properties panel: Net Information, Location, Properties). Where the selected tracks differ, a field
//! shows "—"; an edit sets that field on all of them. The field widgets and value formats shared with
//! the via and pad panels live here too.

use super::origin;
use super::props_classes;
use super::{PcbSel, PcbState};
use crate::model::rules::{scope_label, values_label};
use crate::model::*;
use crate::ui_kit::mixed::xy_row;
use crate::ui_kit::section_mem;
use crate::ui_kit::table::{cell_ui, text_table, ColumnDef, SavedColumns, Table, TextOpts};
use crate::ui_kit::{self, pal};
use crate::units::{Nm, Pt};
use eframe::egui::{self, Align, Layout, RichText, Ui};

/// Shown in place of a value that differs between the selected objects.
pub(super) const MIXED: &str = crate::ui_kit::mixed::MIXED;

/// Net choices for the combos: id and name, sorted by name.
pub(super) type NetOpts = Vec<(NetId, String)>;

/// The value that all of `vals` share, or `None` when they differ (or there are none).
pub(super) fn shared<T: PartialEq + Copy>(vals: impl IntoIterator<Item = T>) -> Option<T> {
    crate::ui_kit::mixed::common(vals)
}

/// A length as its field shows it: "26 mm", "0.3 mm", or "10 mil" in mil mode (the shared length format).
pub(super) fn len_text(v: Nm, mm: bool) -> String {
    crate::units::len_label(v.mm64(), mm)
}

/// Reads a length typed in a field: a number with an optional "mm", "mil" or "mils" unit. Without a
/// unit the display unit (`mm`) is taken.
pub(super) fn parse_len(text: &str, mm: bool) -> Option<Nm> {
    let t = text.trim().to_ascii_lowercase();
    let (num, is_mm) = if let Some(n) = t.strip_suffix("mm") {
        (n, true)
    } else if let Some(n) = t.strip_suffix("mils").or_else(|| t.strip_suffix("mil")) {
        (n, false)
    } else {
        (t.as_str(), mm)
    };
    let v: f64 = num.trim().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(Nm::from_mm(if is_mm { v } else { v * 0.0254 }))
}

/// Length of a track: the sum of its segments.
pub fn track_length(t: &Track) -> Nm {
    let mm: f64 = t
        .points
        .windows(2)
        .map(|s| {
            let dx = (s[1][0] - s[0][0]).mm64();
            let dy = (s[1][1] - s[0][1]).mm64();
            dx.hypot(dy)
        })
        .sum();
    Nm::from_mm(mm)
}

/// Indexes of the selected tracks, when every selected object is an existing track.
pub fn track_indices(pcb: &Pcb, sels: &[PcbSel]) -> Option<Vec<usize>> {
    // A segment counts as its track: Properties edits the whole track it is part of.
    let v: Vec<usize> = sels
        .iter()
        .map(|s| match s.track_of() {
            Some(i) if i < pcb.tracks.len() => Some(i),
            _ => None,
        })
        .collect::<Option<Vec<usize>>>()?;
    (!v.is_empty()).then_some(v)
}

/// One field of the Track panel, applied to every selected track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackSet {
    Net(NetId),
    Layer(Layer),
    Width(Nm),
    /// The track's lock (format 36): only the flag, enforcement is elsewhere.
    Locked(bool),
}

/// Sets one field on the tracks `idx` (indexes that do not exist are skipped). Returns true when a
/// value changed.
pub fn set_tracks(tracks: &mut [Track], idx: &[usize], set: TrackSet) -> bool {
    let mut changed = false;
    for &i in idx {
        let Some(t) = tracks.get_mut(i) else { continue };
        match set {
            TrackSet::Net(n) => {
                if t.net != n {
                    t.net = n;
                    changed = true;
                }
            }
            TrackSet::Layer(l) => {
                if t.layer != l {
                    t.layer = l;
                    changed = true;
                }
            }
            TrackSet::Width(w) => {
                if t.width != w {
                    t.width = w;
                    changed = true;
                }
            }
            TrackSet::Locked(v) => {
                if t.locked != v {
                    t.locked = v;
                    changed = true;
                }
            }
        }
    }
    changed
}

/// An X and/or Y typed for one end of the tracks (board coordinates; None keeps that axis).
type EndEdit = Option<(Option<Nm>, Option<Nm>)>;

/// Moves the first (`first`) or last point of each track of `idx` to the typed X and/or Y. True when one moved.
pub fn set_ends(tracks: &mut [Track], idx: &[usize], first: bool, edit: EndEdit) -> bool {
    let Some((x, y)) = edit else { return false };
    let mut changed = false;
    for &i in idx {
        let Some(t) = tracks.get_mut(i) else { continue };
        let Some(p) = (if first { t.points.first_mut() } else { t.points.last_mut() }) else {
            continue;
        };
        let to = [x.unwrap_or(p[0]), y.unwrap_or(p[1])];
        changed |= *p != to;
        *p = to;
    }
    changed
}

// ---------------------------------------------------------------- shared widgets

/// Net name for a net id: "No Net" for none.
pub(super) fn net_title(opts: &NetOpts, n: NetId) -> String {
    if n == NetId::NONE {
        return "No Net".to_string();
    }
    opts.iter().find(|(i, _)| *i == n).map_or("?".to_string(), |(_, name)| name.clone())
}

/// Net choices for the combos, from the board's nets.
pub(super) fn net_options(pcb: &Pcb) -> NetOpts {
    let mut v: NetOpts = pcb.nets.iter().map(|n| (n.id, n.name.clone())).collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    v
}

/// Class name of a net, or "N/A" when it has none.
pub(super) fn net_class(pcb: &Pcb, n: NetId) -> String {
    match pcb.nets.iter().find(|x| x.id == n) {
        Some(x) if !x.class.is_empty() => x.class.clone(),
        _ => "N/A".to_string(),
    }
}

/// The Rules section of an object's Properties: the rule that applies to it for each kind (Width, Clearance,
/// Routing Via Style, Diff Pair when the net is in a pair, Matched Length when a rule sets one). The winner is
/// the DRC's own pick (`RuleSet::rule_for` / `rule_for_pair`), shown with its values and the scope that
/// matched. A click on the rule's name asks the app for the rules editor (`pcb_rules_open`, see dock.rs).
pub(super) fn rules_section(ui: &mut Ui, kind: &str, pcb: &Pcb, props: &ObjectProps, pair: bool) {
    if !section_mem(ui, &format!("{kind} › Rules"), "Rules") {
        return;
    }
    let rules = &pcb.rules;
    let mut rows: Vec<(&str, Option<&Rule>)> = vec![
        ("Width", rules.rule_for("Width", props)),
        ("Clearance", rules.rule_for_pair("Clearance", props, props)),
        ("Routing Via Style", rules.rule_for("RoutingVias", props)),
    ];
    if pair {
        rows.push(("Diff Pair", rules.rule_for("DiffPairsRouting", props)));
    }
    if let Some(r) = rules.rule_for("MatchedLengths", props) {
        rows.push(("Matched Length", Some(r)));
    }
    for (label, rule) in rows {
        rule_block(ui, label, rule);
    }
    ui.add_space(4.0);
}

/// One rule of the Rules section as two lines: the kind on the left, and the rule's name with its scope on the right
/// ("Clearance (All)"); under them the values, wrapped to the panel's width ("min 0.200 mm · pref ..."). A click on
/// the name opens the rules editor on that rule (`pcb_rules_open` and `pcb_rules_pick`, see dock.rs and view_rules.rs).
fn rule_block(ui: &mut Ui, label: &str, rule: Option<&Rule>) {
    // Left to right and wrapped: a right-aligned name clipped at the panel's edge in a narrow panel.
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        match rule {
            Some(r) => {
                if ui.link(r.name.as_str()).clicked() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new("pcb_rules_open"), true);
                        d.insert_temp(egui::Id::new("pcb_rules_pick"), r.name.clone());
                    });
                }
                ui.weak(format!("({})", scope_label(&r.scope)));
            }
            None => {
                ui.weak("no rule");
            }
        }
    });
    if let Some(r) = rule {
        let values = values_label(&r.kind).replace(" / ", " · ");
        ui.add(egui::Label::new(RichText::new(values).weak()).wrap());
    }
}

/// The panel's search box. Returns the text in lower case; rows whose label does not contain it are
/// hidden.
pub(super) fn find_bar(ui: &mut Ui) -> String {
    let key = egui::Id::new("pcb_props_find");
    let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
    ui_kit::search_field(ui, &mut text, "Search");
    ui.data_mut(|d| d.insert_temp(key, text.clone()));
    text.trim().to_ascii_lowercase()
}

/// True when a row labelled `label` is shown for the search text `q` (lower case).
pub(super) fn wanted(q: &str, label: &str) -> bool {
    q.is_empty() || label.to_ascii_lowercase().contains(q)
}

/// A text box that applies its text when it loses focus or Enter is pressed. While the box is not
/// focused it shows `shown`. Returns the parsed value when the text was edited and parses.
pub(super) fn field<T>(ui: &mut Ui, id: &str, shown: &str, enabled: bool, width: f32, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let key = egui::Id::new(("pcb_props_field", id));
    let mut buf = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| shown.to_string());
    let resp = ui.add_enabled(enabled, egui::TextEdit::singleline(&mut buf).desired_width(width));
    // A mixed field ("—") opens empty, so the person types a fresh value (as `ui_kit::mixed` fields do).
    if resp.gained_focus() && shown == MIXED {
        buf.clear();
    }
    let mut out = None;
    if resp.lost_focus() {
        if buf != shown && !buf.is_empty() {
            out = parse(&buf);
        }
        buf = shown.to_string();
    } else if !resp.has_focus() {
        buf = shown.to_string();
    }
    ui.data_mut(|d| d.insert_temp(key, buf));
    out
}

/// A length field. `shown` is None when the selected objects differ ("—"). Returns the new value
/// when it was typed in and changed.
pub(super) fn len_field(ui: &mut Ui, id: &str, shown: Option<Nm>, mm: bool, enabled: bool, width: f32) -> Option<Nm> {
    let text = shown.map_or(MIXED.to_string(), |v| len_text(v, mm));
    field(ui, id, &text, enabled, width, |s| parse_len(s, mm)).filter(|v| Some(*v) != shown)
}

/// A net combo over `cur` (None = the selected objects differ). Returns the new net when picked.
pub(super) fn net_combo(ui: &mut Ui, id: &str, cur: Option<NetId>, opts: &NetOpts) -> Option<NetId> {
    let text = cur.map_or(MIXED.to_string(), |n| net_title(opts, n));
    let mut sel = cur;
    crate::ui_kit::combo(ui, id, text, crate::ui_kit::ComboW::Medium, |ui| {
        ui.selectable_value(&mut sel, Some(NetId::NONE), "No Net");
        for (n, name) in opts {
            ui.selectable_value(&mut sel, Some(*n), name.as_str());
        }
    });
    if sel != cur {
        sel
    } else {
        None
    }
}

/// The shared layer combo of every board object's Properties (tracks, arcs, fills, regions, lines, shapes, texts,
/// dimensions, rooms). The closed combo and each row show the layer's colour swatch (`st.color`, the View
/// Configuration colour) before its name. `cur` None = the selected objects differ (shown as "—"). Returns the
/// new layer when the person picks one.
pub(super) fn layer_combo(ui: &mut Ui, id: &str, cur: Option<Layer>, opts: &[Layer], st: &PcbState) -> Option<Layer> {
    let text = cur.map_or(MIXED.to_string(), |l| format!("\u{2003}{}", l.name()));
    let mut sel = cur;
    let out = crate::ui_kit::combo(ui, id, text, crate::ui_kit::ComboW::Medium, |ui| {
        for l in opts {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui_kit::paint_swatch(ui.painter(), r, st.color(*l), false);
                ui.selectable_value(&mut sel, Some(*l), l.name());
            });
        }
    });
    // The closed combo's swatch sits in the gap the leading em space leaves before the name.
    if let Some(l) = cur {
        let r = out.response.rect;
        let sw = egui::Rect::from_center_size(egui::pos2(r.left() + 10.0, r.center().y), egui::vec2(10.0, 10.0));
        ui_kit::paint_swatch(ui.painter(), sw, st.color(l), false);
    }
    if sel != cur {
        sel
    } else {
        None
    }
}

/// The layer field of one object's Properties: `layer_combo` for a single layer. True when the layer changed.
pub(super) fn layer_field(ui: &mut Ui, id: &str, layer: &mut Layer, opts: &[Layer], st: &PcbState) -> bool {
    match layer_combo(ui, id, Some(*layer), opts, st) {
        Some(l) => {
            *layer = l;
            true
        }
        None => false,
    }
}

/// A checkbox over `cur` (None = the selected objects differ: shown unticked with "—"). Returns the
/// new value when clicked.
pub(super) fn check(ui: &mut Ui, text: &str, cur: Option<bool>, enabled: bool) -> Option<bool> {
    let mut on = cur.unwrap_or(false);
    if cur.is_none() {
        ui.weak(MIXED);
    }
    let r = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, text));
    if !enabled {
        r.clone().on_disabled_hover_text("Not supported yet");
    }
    (r.changed() && enabled).then_some(on)
}

/// Blue link-like label (the Net, Delay and Length labels of the reference panel).
pub(super) fn link(text: &str) -> RichText {
    RichText::new(text).color(pal::ACCENT)
}

// ---------------------------------------------------------------- the Track form

/// Net Information rows for a set of objects that share a net (or not): the name, class, and the
/// selected/total table. `length` is the summed length of the selection.
pub(super) fn net_information(ui: &mut Ui, q: &str, pcb: &Pcb, opts: &NetOpts, net: Option<NetId>, length: Option<Nm>, mm: bool) {
    let _ = q;
    let name = net.map_or(MIXED.to_string(), |n| net_title(opts, n));
    let class = net.map_or(MIXED.to_string(), |n| net_class(pcb, n));
    // A header row (blank, Name, Class) and the net's name and class.
    let defs = [
        ColumnDef::new("label", "", true, 56.0),
        ColumnDef::new("name", "Name", true, 180.0),
        ColumnDef::new("class", "Class", true, 160.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "pcb_props_netinfo", &defs);
    let ids = saved.set.visible_ids(&defs);
    // One row: nothing to sort, only the columns to choose.
    let mut none = None;
    crate::ui_kit::in_form(ui, |ui| {
        Table::new("pcb_props_netinfo", &[]).not_selectable().columns(&mut saved.set, &defs).show(
            ui,
            1,
            &mut none,
            &mut |ui, _, col, rect, _| {
                let text = match ids[col].as_str() {
                    "label" => "Net",
                    "name" => name.as_str(),
                    _ => class.as_str(),
                };
                cell_ui(ui, rect).label(link(text));
            },
            &mut |_, _| {},
        )
    });
    saved.end(ui);
    ui.separator();
    // The length row: Selected, and the routed Total of the whole net (every track and arc of it plus the via
    // barrels it uses).
    let sel_text = length.map_or(MIXED.to_string(), |l| len_text(l, mm));
    let (total_text, total_hover) = match net.filter(|n| !n.is_none()) {
        Some(n) => {
            let l = crate::board::length::net_length_parts(pcb, n);
            (
                len_text(Nm::from_mm(l.total_mm), mm),
                Some(format!("{:.3} mm tracks and arcs, {:.3} mm vias", l.tracks_mm, l.via_mm)),
            )
        }
        None => ("-".to_string(), None),
    };
    let defs = [
        ColumnDef::new("label", "", true, 56.0),
        ColumnDef::new("selected", "Selected", true, 160.0),
        ColumnDef::new("total", "Total", true, 160.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "pcb_props_netlen", &defs);
    let ids = saved.set.visible_ids(&defs);
    // One row: nothing to sort, only the columns to choose.
    crate::ui_kit::in_form(ui, |ui| {
        Table::new("pcb_props_netlen", &[]).not_selectable().columns(&mut saved.set, &defs).show(
            ui,
            1,
            &mut none,
            &mut |ui, _, col, rect, _| {
                let mut cu = cell_ui(ui, rect);
                match ids[col].as_str() {
                    "label" => {
                        cu.label(link("Length"));
                    }
                    "selected" => {
                        cu.label(sel_text.as_str());
                    }
                    _ => {
                        let r = cu.label(total_text.as_str());
                        if let Some(h) = &total_hover {
                            r.on_hover_text(h.as_str());
                        }
                    }
                }
            },
            &mut |_, _| {},
        )
    });
    saved.end(ui);
    // The propagation delay of the net's routed copper (see `board::net_info::net_delay`).
    if let Some(n) = net.filter(|n| !n.is_none()) {
        let d = crate::board::net_info::net_delay(pcb, n);
        let tip =
            "Sum over the track segments and arcs of the net: length / v, v = c / sqrt(eps_eff) of the copper's layer and width. Via barrels are not counted.";
        ui_kit::prop_row(ui, "Propagation Delay", |ui| {
            ui.horizontal(|ui| {
                let text = if d.length_mm > 0.0 { format!("{:.1} ps", d.ps) } else { "-".to_string() };
                ui.label(text).on_hover_text(tip);
                if d.fr4_default && d.length_mm > 0.0 {
                    ui.weak("(FR-4 default)").on_hover_text("The stack-up has no dielectric data: er 4.3 is used.");
                }
            });
        });
        let per_mm = d.ps_per_mm().map_or("-".to_string(), |v| format!("{v:.3} ps/mm"));
        ui_kit::prop_row(ui, "Delay per mm", |ui| ui.label(per_mm));
    }
}

/// The distinct nets of the selected tracks, in selection order.
pub(super) fn nets_of(pcb: &Pcb, idx: &[usize]) -> Vec<NetId> {
    let mut v: Vec<NetId> = vec![];
    for &i in idx {
        let n = pcb.tracks[i].net;
        if !v.contains(&n) {
            v.push(n);
        }
    }
    v
}

/// Adds each net of `nets` (not "No Net") to the extra net class `class` (`Net.classes`; a net already
/// in that class, or whose primary class it is, does not change). Returns true when a net changed.
pub fn add_nets_to_class(pcb: &mut Pcb, nets: &[NetId], class: &str) -> bool {
    let mut changed = false;
    for &n in nets.iter().filter(|n| !n.is_none()) {
        let before = pcb.net(n).map(|x| (x.class.clone(), x.classes.clone()));
        if pcb.add_net_to_extra_class(n, class).is_ok() {
            changed |= before != pcb.net(n).map(|x| (x.class.clone(), x.classes.clone()));
        }
    }
    changed
}

/// The Classes table of the nets `nets` (the rows of every net, without repeats) and the "+ Add to class"
/// button. Returns the class picked on the button, to be applied with `add_nets_to_class`.
fn classes_section(ui: &mut Ui, pcb: &Pcb, nets: &[NetId]) -> Option<String> {
    let mut rows: Vec<props_classes::ClassRow> = vec![];
    for &n in nets.iter().filter(|n| !n.is_none()) {
        for r in props_classes::rows(pcb, props_classes::ClassOf::Net(n)) {
            if !rows.contains(&r) {
                rows.push(r);
            }
        }
    }
    let names: Vec<String> = pcb.net_classes.iter().map(|c| c.name.clone()).collect();
    let mut picked = None;
    crate::ui_kit::in_form(ui, |ui| {
        // A double click on a net class row opens the class window (as a wire's Classes section does).
        if let Some(r) = props_classes::show(ui, &rows).and_then(|k| rows.get(k)).filter(|r| r.kind == "Net Class") {
            crate::sheet::props_net_dir::request_class(ui.ctx(), &r.name);
        }
        let enabled = nets.iter().any(|n| !n.is_none());
        ui.add_enabled_ui(enabled, |ui| {
            picked = props_classes::add_to_class(ui, "tr_add_class", &names);
        });
    });
    picked
}

/// The board's differential pair of `net` as the wire Properties show a pair (`sheet::props_net_dir::pair_body`): the
/// pair name, the side and the partner net. None when the net is in no pair.
pub fn board_pair(pcb: &Pcb, net: NetId) -> Option<crate::netlist::net_props::NetPair> {
    if net.is_none() {
        return None;
    }
    let d = pcb.diff_pairs.iter().find(|d| d.positive == net || d.negative == net)?;
    let positive = d.positive == net;
    let partner = pcb.net(if positive { d.negative } else { d.positive }).map(|n| n.name.clone());
    Some(crate::netlist::net_props::NetPair {
        stem: d.name.clone(),
        positive,
        partner,
        unmarked: None,
        expected: vec![],
    })
}

/// The Net Length row and the Routed row of the nets `nets` (shared when all tracks have one net).
fn net_status_rows(ui: &mut Ui, pcb: &Pcb, st: &PcbState, net: Option<NetId>, mm: bool) {
    let length = match net {
        Some(n) if n.is_none() => ("-".to_string(), None),
        Some(n) => {
            let l = crate::board::length::net_length_parts(pcb, n);
            (
                len_text(Nm::from_mm(l.total_mm), mm),
                Some(format!("{:.3} mm tracks and arcs, {:.3} mm vias", l.tracks_mm, l.via_mm)),
            )
        }
        None => (MIXED.to_string(), None),
    };
    ui_kit::prop_row(ui, "Net Length", |ui| {
        let r = ui.label(length.0);
        if let Some(h) = length.1 {
            r.on_hover_text(h);
        }
    });
    let routed = match net {
        Some(n) if n.is_none() => "-".to_string(),
        Some(n) => routed_text(pcb, st, n),
        None => MIXED.to_string(),
    };
    ui_kit::prop_row(ui, "Routed", |ui| {
        ui.label(routed)
            .on_hover_text("Open connections of the net: ratsnest lines still to be routed.");
    });
}

/// Routed status of net `n` from the Nets cache: the connections still open, as text.
fn routed_text(pcb: &Pcb, st: &PcbState, n: NetId) -> String {
    use crate::board::net_info::NetStatus;
    match st.nets.row(n).map(|r| r.status) {
        Some(NetStatus::Routed) => "Routed (0 open)".to_string(),
        Some(NetStatus::Partial { done, total }) => format!("{done} of {total} routed, {} open", total - done),
        Some(NetStatus::Unrouted) => {
            // Nothing joins two pads yet: every pad but one is an open connection.
            let pads = pcb.footprints.iter().flat_map(|f| f.pad_nets.iter()).filter(|(_, id)| *id == n).count();
            format!("Unrouted, {} open", pads.saturating_sub(1))
        }
        Some(NetStatus::NoConnections) => "No connections".to_string(),
        None => "-".to_string(),
    }
}

/// The Rules table of a track: the rule that wins for each kind (clearance, width, routing layers, via style,
/// and the pair and matched-length rules when they apply), with its values and its source (the scope and the
/// rule's name). A double click opens the rules editor on that rule (the same hook as the rule links).
pub(super) fn rules_table(ui: &mut Ui, pcb: &Pcb, props: &ObjectProps, pair: bool) {
    let rules = &pcb.rules;
    let mut rows: Vec<(&str, Option<&Rule>)> = vec![
        ("Clearance", rules.rule_for_pair("Clearance", props, props)),
        ("Width", rules.rule_for("Width", props)),
        ("Routing Layers", rules.rule_for("RoutingLayers", props)),
        ("Routing Via Style", rules.rule_for("RoutingVias", props)),
    ];
    if pair {
        rows.push(("Diff Pair", rules.rule_for("DiffPairsRouting", props)));
    }
    if let Some(r) = rules.rule_for("MatchedLengths", props) {
        rows.push(("Matched Length", Some(r)));
    }
    let names: Vec<Option<String>> = rows.iter().map(|(_, r)| r.map(|r| r.name.clone())).collect();
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|(label, r)| match r {
            Some(r) => vec![
                label.to_string(),
                values_label(&r.kind).replace(" / ", " · "),
                format!("{} ({})", scope_label(&r.scope), r.name),
            ],
            None => vec![label.to_string(), "-".to_string(), "no rule".to_string()],
        })
        .collect();
    let defs = [
        ColumnDef::new("rule", "Rule", true, 96.0),
        ColumnDef::new("value", "Value", true, 112.0),
        ColumnDef::new("source", "Source", true, 100.0),
    ];
    let mut sel = None;
    let ctx = ui.ctx().clone();
    crate::ui_kit::in_form(ui, |ui| {
        text_table(ui, "pcb_props_rules", &defs, &cells, &mut sel, TextOpts::plain(), &mut |i, resp| {
            if resp.double_clicked() {
                if let Some(Some(name)) = names.get(i) {
                    ctx.data_mut(|d| {
                        d.insert_temp(egui::Id::new("pcb_rules_open"), true);
                        d.insert_temp(egui::Id::new("pcb_rules_pick"), name.clone());
                    });
                }
            }
        })
    });
}

/// The Electrical rows of the selected tracks: copper thickness and resistance per track (a dash where they
/// differ), the net's current limit and delay when the tracks share one net, and the impedance profile of the
/// single track.
fn electrical_rows(ui: &mut Ui, pcb: &Pcb, st: &PcbState, idx: &[usize], net: Option<NetId>, mm: bool) {
    use crate::board::impwidth;
    use crate::board::net_info::{copper_thickness_mm, net_delay, track_resistance_mohm};
    let thick = shared(idx.iter().map(|&i| copper_thickness_mm(pcb, pcb.tracks[i].layer)));
    ui_kit::prop_row(ui, "Copper Thickness", |ui| {
        ui.label(thick.map_or(MIXED.to_string(), |t| format!("{:.1} µm", t * 1000.0)));
    });
    let res = shared(idx.iter().map(|&i| (track_resistance_mohm(pcb, &pcb.tracks[i]) * 1000.0).round() as i64));
    ui_kit::prop_row(ui, "Resistance", |ui| {
        ui.label(res.map_or(MIXED.to_string(), |r| format!("{:.3} mΩ", r as f64 / 1000.0)))
            .on_hover_text("Track resistance: rho * L / (w * t), rho = 1.72e-8 ohm m");
    });
    let row = net.filter(|n| !n.is_none()).and_then(|n| st.nets.row(n));
    let current = match net {
        Some(n) if n.is_none() => "-".to_string(),
        Some(_) => row.map_or("-".to_string(), |r| format!("{:.2} A", r.current_a)),
        None => MIXED.to_string(),
    };
    ui_kit::prop_row(ui, "Max Current", |ui| {
        ui.label(current)
            .on_hover_text(format!("IPC-2221 weakest track of the net at {:.0} °C rise", pcb.track_temp_rise));
    });
    ui_kit::prop_row(ui, "Temperature Rise", |ui| ui.label(format!("{:.0} °C", pcb.track_temp_rise)));
    if let Some(n) = net.filter(|n| !n.is_none()) {
        let d = net_delay(pcb, n);
        let tip =
            "Sum over the track segments and arcs of the net: length / v, v = c / sqrt(eps_eff) of the copper's layer and width. Via barrels are not counted.";
        ui_kit::prop_row(ui, "Propagation Delay", |ui| {
            ui.horizontal(|ui| {
                let text = if d.length_mm > 0.0 { format!("{:.1} ps", d.ps) } else { "-".to_string() };
                ui.label(text).on_hover_text(tip);
                if d.fr4_default && d.length_mm > 0.0 {
                    ui.weak("(FR-4 default)").on_hover_text("The stack-up has no dielectric data: er 4.3 is used.");
                }
            });
        });
        let per_mm = d.ps_per_mm().map_or("-".to_string(), |v| format!("{v:.3} ps/mm"));
        ui_kit::prop_row(ui, "Delay per mm", |ui| ui.label(per_mm));
    }
    if let [i] = idx {
        let t = &pcb.tracks[*i];
        let line = match net.filter(|n| !n.is_none()).and_then(|n| pcb.net(n).map(|x| (n, x.class.clone()))) {
            None => "none".to_string(),
            Some((n, _)) => {
                let pairs = impwidth::pair_names(pcb, n);
                let class = pcb.net(n).map(|x| x.class.clone()).unwrap_or_default();
                match impwidth::profile_on(pcb, n, t.layer) {
                    Some((p, _)) => match impwidth::width_for(pcb, n, t.layer) {
                        Some((w, _)) => format!(
                            "{} · {:.0} Ω · width {} (track {})",
                            p.name,
                            p.target_ohm,
                            len_text(w, mm),
                            len_text(t.width, mm)
                        ),
                        None => format!("{} · {:.0} Ω · no width on this layer", p.name, p.target_ohm),
                    },
                    None => match pcb.stackup.impedance.iter().find(|p| impwidth::applies_to_net(&p.applies_to, &class, &pairs)) {
                        Some(p) => format!("{} · {:.0} Ω · not on the {} layer", p.name, p.target_ohm, t.layer.name()),
                        None => "none".to_string(),
                    },
                }
            }
        };
        ui_kit::prop_row(ui, "Impedance Profile", |ui| {
            ui.add(egui::Label::new(RichText::new(line).color(pal::WEAK)).wrap());
        });
    }
}

/// The Vertices table of a track: one row per point, X and Y from the display origin.
fn vertices_table(ui: &mut Ui, pcb: &Pcb, i: usize, mm: bool) {
    let o = origin::display_origin(pcb);
    let per = if mm { 1.0 } else { 1.0 / 0.0254 };
    let defs = [
        ColumnDef::new("no", "No", true, 40.0),
        ColumnDef::new("x", "X", true, 120.0),
        ColumnDef::new("y", "Y", true, 120.0),
    ];
    let suffix = if mm { " mm" } else { " mil" };
    let decimals = if mm { 3 } else { 2 };
    let cells: Vec<Vec<String>> = pcb.tracks[i]
        .points
        .iter()
        .enumerate()
        .map(|(k, p)| {
            vec![
                (k + 1).to_string(),
                format!("{:.*}{suffix}", decimals, (p[0] - o[0]).mm() * per),
                format!("{:.*}{suffix}", decimals, (o[1] - p[1]).mm() * per),
            ]
        })
        .collect();
    let mut sel = None;
    crate::ui_kit::in_form(ui, |ui| {
        text_table(ui, "pcb_props_vertices", &defs, &cells, &mut sel, TextOpts::plain(), &mut |_, _| {})
    });
}

/// The Properties panel for `idx` (indexes of tracks, all valid). Returns true when the board changed.
/// Sections in the order of the spec (02_PROPERTIES_BOARD §1): Location, Properties, Net Information, Rules,
/// Electrical, Vertices. Several tracks: each field shows a dash where they differ.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, idx: &[usize], mm: bool) -> bool {
    if let [t] = idx {
        crate::app::similar_section::board_section(
            ui,
            pcb,
            None,
            Some(crate::model::BoardItem::TrackSeg { track: *t, seg: 0 }),
            crate::pcb::PcbSel::Track(*t),
        );
    }
    let q = find_bar(ui);
    let single = idx.len() == 1;
    let mut changed = false;
    let mut sets: Vec<TrackSet> = vec![];
    let mut start_edit: EndEdit = None;
    let mut end_edit: EndEdit = None;
    let mut add_class: Option<String> = None;

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Track"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.weak(format!("{} selected", idx.len()));
        });
    });
    ui.separator();

    let opts = net_options(pcb);
    let copper: Vec<Layer> = pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect();
    let net_now = shared(idx.iter().map(|&i| pcb.tracks[i].net));
    let layer_now = shared(idx.iter().map(|&i| pcb.tracks[i].layer));
    let width_now = shared(idx.iter().map(|&i| pcb.tracks[i].width));
    let locked_now = shared(idx.iter().map(|&i| pcb.tracks[i].locked));
    let lengths = shared(idx.iter().map(|&i| track_length(&pcb.tracks[i])));
    let nets = nets_of(pcb, idx);

    // Location: the end points (absolute X/Y from the display origin), and the length. Several tracks: the X or Y
    // they share, or "—"; a typed X or Y puts that end of every track there, keeping its other axis.
    if section_mem(ui, "Track › Location", "Location") {
        let o = origin::display_origin(pcb);
        let per = if mm { 1.0 } else { 1.0 / 0.0254 };
        let suffix = if mm { " mm" } else { " mil" };
        let decimals = if mm { 3 } else { 2 };
        let to_nm = |v: f32| Nm::from_mm_f32(if mm { v } else { v * 0.0254 });
        for (label, id, first) in [("Start (X/Y)", "tr_start", true), ("End (X/Y)", "tr_end", false)] {
            if !wanted(&q, label) {
                continue;
            }
            let ends: Vec<Pt> = idx
                .iter()
                .filter_map(|&i| if first { pcb.tracks[i].points.first() } else { pcb.tracks[i].points.last() })
                .copied()
                .collect();
            let xs = shared(ends.iter().map(|p| (p[0] - o[0]).mm() * per));
            let ys = shared(ends.iter().map(|p| (o[1] - p[1]).mm() * per));
            let (x, y) = xy_row(ui, id, label, xs, ys, suffix, decimals);
            if x.is_some() || y.is_some() {
                let edit = (x.map(|v| o[0] + to_nm(v)), y.map(|v| o[1] - to_nm(v)));
                if first {
                    start_edit = Some(edit);
                } else {
                    end_edit = Some(edit);
                }
            }
        }
        // Lock right after Start / End, as the other objects' panels show it after their location.
        if wanted(&q, ui_kit::LOCK_LABEL) {
            if let Some(v) = ui_kit::lock_row_mixed(ui, locked_now) {
                sets.push(TrackSet::Locked(v));
            }
        }
        if wanted(&q, "Length") {
            ui_kit::prop_row(ui, "Length", |ui| {
                ui.label(lengths.map_or(MIXED.to_string(), |l| len_text(l, mm)));
            });
        }
    }

    if section_mem(ui, "Track › Properties", "Properties") {
        if wanted(&q, "Layer") {
            ui_kit::prop_row(ui, "Layer", |ui| {
                if let Some(l) = layer_combo(ui, "tr_layer", layer_now, &copper, st) {
                    sets.push(TrackSet::Layer(l));
                }
            });
        }
        if wanted(&q, "Width") {
            ui_kit::prop_row(ui, "Width", |ui| {
                if let Some(w) = len_field(ui, "tr_width", width_now, mm, true, ui.available_width()) {
                    if w > Nm::ZERO {
                        sets.push(TrackSet::Width(w));
                    }
                }
            });
            // The Width rule that applies to the first track, under the field.
            let props = pcb.item_props(BoardItem::TrackSeg { track: idx[0], seg: 0 });
            if let Some(r) = pcb.rules.rule_for("Width", &props) {
                let text = match &r.kind {
                    RuleKind::Width { min, preferred, max } => format!(
                        "Rule: min {} · pref {} · max {}",
                        len_text(*min, mm),
                        len_text(*preferred, mm),
                        len_text(*max, mm)
                    ),
                    _ => values_label(&r.kind),
                };
                ui_kit::prop_row(ui, "", |ui| ui.add(egui::Label::new(RichText::new(text).weak()).wrap()));
            }
        }
    }

    if section_mem(ui, "Track › Net Information", "Net Information") {
        if wanted(&q, "Net") {
            ui_kit::prop_row(ui, "Net", |ui| {
                if let Some(n) = net_combo(ui, "tr_net", net_now, &opts) {
                    sets.push(TrackSet::Net(n));
                }
            });
        }
        if wanted(&q, "Classes") {
            add_class = classes_section(ui, pcb, &nets);
        }
        if wanted(&q, "Net Length") || wanted(&q, "Routed") {
            net_status_rows(ui, pcb, st, net_now, mm);
        }
    }

    // The pair of the net (after Update PCB the board has the schematic's Differential Pair directives as pairs).
    if let Some(p) = net_now.and_then(|n| board_pair(pcb, n)) {
        if section_mem(ui, "Track › Differential Pair", "Differential Pair") {
            let net = net_now.and_then(|n| pcb.net(n)).map_or(String::new(), |n| n.name.clone());
            crate::sheet::props_net_dir::pair_body(ui, "pcb_track_pair", &net, &p);
        }
    }

    if single && section_mem(ui, "Track › Rules", "Rules") {
        let i = idx[0];
        let props = pcb.item_props(BoardItem::TrackSeg { track: i, seg: 0 });
        let net = pcb.tracks[i].net;
        let pair = pcb.diff_pairs.iter().any(|d| d.positive == net || d.negative == net);
        rules_table(ui, pcb, &props, pair);
    }

    if section_mem(ui, "Track › Electrical", "Electrical") {
        electrical_rows(ui, pcb, st, idx, net_now, mm);
    }

    if single && pcb.tracks[idx[0]].points.len() > 2 && section_mem(ui, "Track › Vertices", "Vertices") {
        vertices_table(ui, pcb, idx[0], mm);
    }

    for set in sets {
        changed |= set_tracks(&mut pcb.tracks, idx, set);
    }
    if let Some(c) = add_class {
        changed |= add_nets_to_class(pcb, &nets, &c);
    }
    changed |= set_ends(&mut pcb.tracks, idx, true, start_edit);
    changed |= set_ends(&mut pcb.tracks, idx, false, end_edit);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_workspace;

    fn board() -> Box<Pcb> {
        let ws = demo_workspace();
        ws.projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| match &d.kind {
                DocKind::Pcb(p) if d.name == "DemoBoard.PcbDoc" => Some(p.clone()),
                _ => None,
            })
            .expect("demo workspace has DemoBoard.PcbDoc")
    }

    /// A board pair shows with its name, side and partner; a net in no pair has none.
    #[test]
    fn the_board_pair_of_a_net() {
        let mut pcb = board();
        let (a, b) = (pcb.nets[0].id, pcb.nets[1].id);
        pcb.diff_pairs.push(crate::model::DiffPair {
            name: "USB".into(),
            positive: a,
            negative: b,
        });
        let p = board_pair(&pcb, b).expect("a pair");
        assert_eq!((p.stem.as_str(), p.positive), ("USB", false));
        assert_eq!(p.partner.as_deref(), Some(pcb.nets[0].name.as_str()));
        assert!(board_pair(&pcb, a).unwrap().positive);
        assert!(board_pair(&pcb, NetId::NONE).is_none());
        if let Some(c) = pcb.nets.get(2).map(|n| n.id) {
            assert!(board_pair(&pcb, c).is_none());
        }
    }

    #[test]
    fn the_padlock_of_the_track_properties_locks_the_track() {
        use crate::ui_kit::{test_drive, toggle_rects};
        let ctx = test_drive::ctx();
        let mut pcb = board();
        assert!(!pcb.tracks.is_empty() && !pcb.tracks[0].locked);
        let st = PcbState::new();
        let mut f = |ui: &mut Ui| {
            form(ui, &mut pcb, &st, &[0], true);
        };
        test_drive::run(&ctx, vec![], &mut f);
        let lock = toggle_rects(&ctx, "lock")[0];
        test_drive::click(&ctx, lock.center(), &mut f);
        drop(f);
        assert!(pcb.tracks[0].locked, "locked by the padlock");
    }

    /// The text the track form's field `id` shows (`field`).
    fn field_text(ctx: &egui::Context, id: &str) -> Option<String> {
        ctx.data(|d| d.get_temp::<String>(egui::Id::new(("pcb_props_field", id))))
    }

    #[test]
    fn several_tracks_of_other_widths_layers_and_nets_show_width_as_a_dash_and_take_one() {
        use crate::ui_kit::{prop_labels, test_drive};
        let ctx = test_drive::ctx();
        let mut pcb = board();
        assert!(pcb.tracks.len() >= 2);
        pcb.tracks[0].width = Nm::from_mm(0.2);
        pcb.tracks[1].width = Nm::from_mm(0.4);
        pcb.tracks[1].layer = Layer::Bottom;
        pcb.tracks[1].net = NetId::NONE;
        let st = PcbState::new();
        let mut f = |ui: &mut Ui| {
            form(ui, &mut pcb, &st, &[0, 1], true);
        };
        test_drive::run(&ctx, vec![], &mut f);
        let labels = prop_labels(&ctx);
        for l in ["Start (X/Y)", "End (X/Y)", "Layer", "Width", "Lock", "Net"] {
            assert!(labels.iter().any(|x| x == l), "{l} shown for several tracks: {labels:?}");
        }
        assert_eq!(field_text(&ctx, "tr_width").as_deref(), Some(MIXED), "different widths: a dash");
        let cell = test_drive::row(&ctx, "Width").unwrap();
        test_drive::type_into(&ctx, egui::pos2(cell.left() + 20.0, cell.center().y), "0.3", &mut f);
        drop(f);
        assert!(
            pcb.tracks[..2].iter().all(|t| t.width == Nm::from_mm(0.3)),
            "the width typed goes to both tracks"
        );
    }

    #[test]
    fn an_end_typed_for_several_tracks_moves_that_end_of_each_and_keeps_the_other_axis() {
        let mut tracks = vec![track(0.2, 1), track(0.2, 1)];
        tracks[1].points[0] = [Nm::from_mm(5.0), Nm::from_mm(3.0)];
        assert!(set_ends(&mut tracks, &[0, 1], true, Some((Some(Nm::from_mm(2.0)), None))));
        assert_eq!(tracks[0].points[0], [Nm::from_mm(2.0), Nm::ZERO]);
        assert_eq!(tracks[1].points[0], [Nm::from_mm(2.0), Nm::from_mm(3.0)]);
        assert_eq!(tracks[0].points[1], [Nm::from_mm(1.0), Nm::ZERO], "the other end stays");
        assert!(set_ends(&mut tracks, &[1], false, Some((None, Some(Nm::from_mm(7.0))))));
        assert_eq!(tracks[1].points[1], [Nm::from_mm(1.0), Nm::from_mm(7.0)]);
        assert!(!set_ends(&mut tracks, &[0, 1], true, None));
    }

    fn track(w: f64, net: u32) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(w),
            points: vec![[Nm::ZERO; 2], [Nm::from_mm(1.0), Nm::ZERO]],
            net: NetId(net),
        }
    }

    #[test]
    fn shared_value_or_none_when_mixed() {
        assert_eq!(shared([3, 3, 3]), Some(3));
        assert_eq!(shared([3, 4]), None);
        assert_eq!(shared(Vec::<i32>::new()), None);
    }

    #[test]
    fn width_applies_to_every_selected_track_only() {
        let mut tracks = vec![track(0.2, 1), track(0.5, 2), track(0.9, 3)];
        let changed = set_tracks(&mut tracks, &[0, 2], TrackSet::Width(Nm::from_mm(0.3)));
        assert!(changed);
        assert_eq!(tracks[0].width, Nm::from_mm(0.3));
        assert_eq!(tracks[1].width, Nm::from_mm(0.5), "unselected track keeps its width");
        assert_eq!(tracks[2].width, Nm::from_mm(0.3));
    }

    #[test]
    fn same_value_reports_no_change_and_bad_index_is_skipped() {
        let mut tracks = vec![track(0.2, 1)];
        assert!(!set_tracks(&mut tracks, &[0], TrackSet::Net(NetId(1))));
        assert!(!set_tracks(&mut tracks, &[7], TrackSet::Net(NetId(9))));
        assert!(set_tracks(&mut tracks, &[0], TrackSet::Net(NetId(9))));
        assert_eq!(tracks[0].net, NetId(9));
    }

    #[test]
    fn net_and_layer_mixed_values_show_star_and_set_on_all() {
        let mut tracks = vec![track(0.2, 1), track(0.2, 2)];
        assert_eq!(shared(tracks.iter().map(|t| t.net)), None);
        set_tracks(&mut tracks, &[0, 1], TrackSet::Layer(Layer::Bottom));
        assert_eq!(shared(tracks.iter().map(|t| t.layer)), Some(Layer::Bottom));
    }

    #[test]
    fn length_text_uses_display_unit_and_drops_zeros() {
        assert_eq!(len_text(Nm::from_mm(26.0), true), "26 mm");
        assert_eq!(len_text(Nm::from_mm(-9.25), true), "-9.25 mm");
        assert_eq!(len_text(Nm::from_mm(0.3), true), "0.3 mm");
        assert_eq!(len_text(Nm::ZERO, true), "0 mm");
        assert_eq!(len_text(Nm::from_mm(0.3), false), "11.811 mil");
        assert_eq!(len_text(Nm::from_mm(0.0254), false), "1 mil");
        assert_eq!(len_text(Nm::from_mm(1.23456), true), "1.235 mm", "3 decimals at most");
    }

    #[test]
    fn parse_len_reads_units_and_falls_back_to_display_unit() {
        assert_eq!(parse_len("0.3mm", true), Some(Nm::from_mm(0.3)));
        assert_eq!(parse_len(" -9.25 ", true), Some(Nm::from_mm(-9.25)));
        assert_eq!(parse_len("10 mil", true), Some(Nm::from_mm(0.254)));
        assert_eq!(parse_len("10", false), Some(Nm::from_mm(0.254)));
        assert_eq!(parse_len("2mm", false), Some(Nm::from_mm(2.0)));
        assert_eq!(parse_len("abc", true), None);
        assert_eq!(parse_len("", true), None);
        assert_eq!(parse_len("inf", true), None);
    }

    #[test]
    fn len_text_round_trips_through_parse() {
        for mm in [0.0, 0.1, 0.25, 1.6, 26.0, -9.25] {
            let v = Nm::from_mm(mm);
            assert_eq!(parse_len(&len_text(v, true), true), Some(v));
        }
    }

    #[test]
    fn track_length_sums_segments() {
        let t = Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO; 2], [Nm::from_mm(3.0), Nm::ZERO], [Nm::from_mm(3.0), Nm::from_mm(4.0)]],
            net: NetId::NONE,
        };
        assert_eq!(track_length(&t), Nm::from_mm(7.0));
    }

    #[test]
    fn lock_is_set_on_each_selected_track() {
        let mut tracks = vec![track(0.2, 1), track(0.2, 2)];
        assert!(set_tracks(&mut tracks, &[1], TrackSet::Locked(true)));
        assert!(!tracks[0].locked && tracks[1].locked);
        assert!(!set_tracks(&mut tracks, &[1], TrackSet::Locked(true)), "same value: no change");
    }

    #[test]
    fn add_to_class_puts_the_nets_in_an_extra_class_once() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        let b = pcb.add_net("B", "Power");
        pcb.net_classes.push(NetClass {
            name: "HS".into(),
            ..NetClass::default_class()
        });
        pcb.net_classes.push(NetClass {
            name: "Power".into(),
            ..NetClass::default_class()
        });
        assert!(add_nets_to_class(&mut pcb, &[a, b, NetId::NONE], "HS"));
        assert_eq!(pcb.net(a).unwrap().classes, vec!["HS".to_string()]);
        assert_eq!(pcb.net(b).unwrap().classes, vec!["HS".to_string()]);
        assert!(!add_nets_to_class(&mut pcb, &[a, b], "HS"), "already in the class: no change");
        assert!(!add_nets_to_class(&mut pcb, &[b], "Power"), "the primary class is not repeated");
        pcb.tracks.push(track(0.2, a.0));
        pcb.tracks.push(track(0.2, a.0));
        assert_eq!(nets_of(&pcb, &[0, 1]), vec![a], "distinct nets only");
    }

    #[test]
    fn demo_board_has_tracks_to_show() {
        let pcb = board();
        assert!(!pcb.tracks.is_empty());
        assert!(track_length(&pcb.tracks[0]) >= Nm::ZERO);
    }
}
