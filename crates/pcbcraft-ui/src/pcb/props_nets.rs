//! Properties of nets picked in the PCB panel's Nets table: the "Nets (n)" form of several nets, and the Net form of
//! one (the same rows). Net Information (the net's routed length and, for one net, its propagation delay), then the
//! bulk rows: Width and Layer change the routed copper of the nets (their track segments and copper arcs), Net
//! Class sets the class of each net. A row shows "*" where the nets differ and "-" where they have no copper to change.
//! Each change is one undo step (the Properties panel's usual edit tracking).

use super::props_classes::{self, ClassOf, ClassRow};
use super::props_track::{find_bar, layer_combo, len_field, len_text, net_information, net_options, net_title, set_tracks, shared, wanted, TrackSet, MIXED};
use super::{highlight, PcbSel, PcbState};
use crate::model::{Layer, NetId, Pcb};
use crate::ui_kit;
use crate::ui_kit::section_mem;
use crate::units::Nm;
use eframe::egui::{self, Align, Layout, Ui};

/// The nets whose Properties the panel shows: the nets highlighted and picked in the Nets table, when no object of the
/// board is selected (a selected object owns the panel). Nets that the board does not have are left out.
pub fn shown_nets(st: &PcbState, pcb: &Pcb, sels: &[PcbSel]) -> Vec<NetId> {
    if !sels.is_empty() {
        return vec![];
    }
    highlight::highlighted(st).into_iter().filter(|n| pcb.net(*n).is_some()).collect()
}

/// Indexes of the track segments (tracks) and of the copper arcs of the nets `nets`.
pub fn net_copper(pcb: &Pcb, nets: &[NetId]) -> (Vec<usize>, Vec<usize>) {
    let tracks = (0..pcb.tracks.len()).filter(|&i| nets.contains(&pcb.tracks[i].net)).collect();
    let arcs = (0..pcb.arcs.len()).filter(|&i| nets.contains(&pcb.arcs[i].net)).collect();
    (tracks, arcs)
}

/// Widths of the copper of `nets` (track segments and arcs).
pub fn net_widths(pcb: &Pcb, nets: &[NetId]) -> Vec<Nm> {
    let (tracks, arcs) = net_copper(pcb, nets);
    tracks
        .iter()
        .map(|&i| pcb.tracks[i].width)
        .chain(arcs.iter().map(|&i| pcb.arcs[i].width))
        .collect()
}

/// Layers of the copper of `nets` (track segments and arcs).
pub fn net_layers(pcb: &Pcb, nets: &[NetId]) -> Vec<Layer> {
    let (tracks, arcs) = net_copper(pcb, nets);
    tracks
        .iter()
        .map(|&i| pcb.tracks[i].layer)
        .chain(arcs.iter().map(|&i| pcb.arcs[i].layer))
        .collect()
}

/// Sets the width of every track segment and copper arc of `nets`. True when one changed.
pub fn set_net_width(pcb: &mut Pcb, nets: &[NetId], w: Nm) -> bool {
    let (tracks, arcs) = net_copper(pcb, nets);
    let mut changed = set_tracks(&mut pcb.tracks, &tracks, TrackSet::Width(w));
    for i in arcs {
        if pcb.arcs[i].width != w {
            pcb.arcs[i].width = w;
            changed = true;
        }
    }
    changed
}

/// Moves every track segment and copper arc of `nets` to copper layer `l`. True when one changed. Vias are kept.
pub fn set_net_layer(pcb: &mut Pcb, nets: &[NetId], l: Layer) -> bool {
    let (tracks, arcs) = net_copper(pcb, nets);
    let mut changed = set_tracks(&mut pcb.tracks, &tracks, TrackSet::Layer(l));
    for i in arcs {
        if pcb.arcs[i].layer != l {
            pcb.arcs[i].layer = l;
            changed = true;
        }
    }
    changed
}

/// Sets the class of each net of `nets`. True when one changed.
pub fn set_net_class(pcb: &mut Pcb, nets: &[NetId], class: &str) -> bool {
    let mut changed = false;
    for n in pcb.nets.iter_mut().filter(|n| nets.contains(&n.id)) {
        if n.class != class {
            n.class = class.to_string();
            changed = true;
        }
    }
    changed
}

/// Removes each net of `nets` from the extra net class `class` (its primary class stays). True when one changed.
pub fn remove_nets_from_class(pcb: &mut Pcb, nets: &[NetId], class: &str) -> bool {
    let mut changed = false;
    for &n in nets {
        let before = pcb.net(n).map(|x| x.classes.len());
        if pcb.remove_net_from_extra_class(n, class).is_ok() {
            changed |= before != pcb.net(n).map(|x| x.classes.len());
        }
    }
    changed
}

/// Class of net `n` as stored, None when `n` is not a net of the board.
fn class_of(pcb: &Pcb, n: NetId) -> Option<String> {
    pcb.net(n).map(|x| x.class.clone())
}

/// The Properties of the picked nets `nets` (`shown_nets`, not empty). Returns true when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, nets: &[NetId], mm: bool) -> bool {
    let q = find_bar(ui);
    let single = nets.len() == 1;
    let opts = net_options(pcb);
    ui.horizontal(|ui| {
        let title = if single { "Net".to_string() } else { format!("Nets ({})", nets.len()) };
        ui.label(ui_kit::bold_text(title));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if single {
                ui.weak(net_title(&opts, nets[0]));
            }
        });
    });
    ui.separator();

    let copper_layers: Vec<Layer> = pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect();
    let (tracks, arcs) = net_copper(pcb, nets);
    let has_copper = !tracks.is_empty() || !arcs.is_empty();
    let widths = net_widths(pcb, nets);
    let layers = net_layers(pcb, nets);
    let class_names: Vec<String> = pcb.net_classes.iter().map(|c| c.name.clone()).collect();
    // The class all the nets share (None when they differ; `shared` needs Copy values, a class name is not).
    let class_vals: Vec<Option<String>> = nets.iter().map(|&n| class_of(pcb, n)).collect();
    let class_now: Option<String> = match class_vals.split_first() {
        Some((first, rest)) if rest.iter().all(|v| v == first) => first.clone(),
        _ => None,
    };
    let total = nets.iter().fold(0.0_f64, |s, &n| s + crate::board::length::net_length_parts(pcb, n).total_mm);

    // Every class of the picked nets (primary first, then the extra ones), and the extra classes to remove.
    let mut add_pick: Option<String> = None;
    let mut remove_pick: Option<String> = None;
    if section_mem(ui, "Net › Net Information", "Net Information") {
        if single {
            net_information(ui, &q, pcb, &opts, Some(nets[0]), Some(Nm::from_mm(total)), mm);
        } else {
            if wanted(&q, "Nets") {
                ui_kit::prop_row(ui, "Nets", |ui| ui.label(format!("{} nets", nets.len())));
            }
            if wanted(&q, "Length") {
                ui_kit::prop_row(ui, "Length", |ui| {
                    ui.label(len_text(Nm::from_mm(total), mm))
                        .on_hover_text("Routed length of the nets: tracks, arcs and via barrels");
                });
            }
        }
        if wanted(&q, "Classes") {
            let mut rows: Vec<ClassRow> = vec![];
            for &n in nets {
                for r in props_classes::rows(pcb, ClassOf::Net(n)) {
                    if !rows.contains(&r) {
                        rows.push(r);
                    }
                }
            }
            props_classes::show(ui, &rows);
            add_pick = props_classes::add_to_class(ui, "nets_add_class", &class_names);
            // The extra classes the picked nets carry (the primary class is changed in the Net Class row).
            let mut extra: Vec<String> = vec![];
            for &n in nets {
                if let Some(x) = pcb.net(n) {
                    for c in &x.classes {
                        if !extra.contains(c) {
                            extra.push(c.clone());
                        }
                    }
                }
            }
            if !extra.is_empty() {
                ui_kit::combo(ui, "nets_rm_class", "- Remove from class", ui_kit::ComboW::Medium, |ui| {
                    for c in &extra {
                        if ui.button(c.as_str()).clicked() {
                            remove_pick = Some(c.clone());
                        }
                    }
                });
            }
        }
    }

    let mut width_set: Option<Nm> = None;
    let mut layer_set: Option<Layer> = None;
    let mut class_set: Option<String> = None;
    if section_mem(ui, "Net › Properties", "Properties") {
        if wanted(&q, "Width") {
            ui_kit::prop_row(ui, "Width", |ui| {
                if has_copper {
                    if let Some(w) = len_field(ui, "nets_width", shared(widths.iter().copied()), mm, true, ui.available_width()) {
                        if w > Nm::ZERO {
                            width_set = Some(w);
                        }
                    }
                } else {
                    ui.add_enabled(false, egui::Label::new("-"));
                }
            });
        }
        if wanted(&q, "Layer") {
            ui_kit::prop_row(ui, "Layer", |ui| {
                if has_copper {
                    layer_set = layer_combo(ui, "nets_layer", shared(layers.iter().copied()), &copper_layers, st);
                } else {
                    ui.add_enabled(false, egui::Label::new("-"));
                }
            });
        }
        ui.separator();
        if wanted(&q, "Net Class") {
            ui_kit::prop_row(ui, "Net Class", |ui| {
                let text = class_now.clone().unwrap_or_else(|| MIXED.to_string());
                // Selected value: the shared class (None when mixed, so no row is ticked).
                let mut sel = class_now.clone();
                let mut list = class_names.clone();
                // A class a net still carries but the board no longer lists stays selectable as it is.
                if let Some(c) = &class_now {
                    if !list.contains(c) {
                        list.push(c.clone());
                    }
                }
                ui_kit::combo(ui, "nets_class", text, ui_kit::ComboW::Medium, |ui| {
                    for c in &list {
                        ui.selectable_value(&mut sel, Some(c.clone()), c.as_str());
                    }
                });
                if let Some(c) = sel.filter(|c| class_now.as_ref() != Some(c)) {
                    class_set = Some(c);
                }
            });
        }
    }

    // Each change is applied to the board after the rows are drawn (the rows only read the board).
    let mut changed = false;
    if let Some(w) = width_set {
        changed |= set_net_width(pcb, nets, w);
    }
    if let Some(l) = layer_set {
        changed |= set_net_layer(pcb, nets, l);
    }
    if let Some(c) = class_set {
        changed |= set_net_class(pcb, nets, &c);
    }
    if let Some(c) = add_pick {
        changed |= super::props_track::add_nets_to_class(pcb, nets, &c);
    }
    if let Some(c) = remove_pick {
        changed |= remove_nets_from_class(pcb, nets, &c);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoardArc, NetClass, Track};

    /// A board with three nets: A (two tracks), B (one track and an arc) and C (one track and an arc), all on the top layer.
    fn board() -> (Pcb, NetId, NetId, NetId) {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        let b = pcb.add_net("B", "Default");
        let c = pcb.add_net("C", "Default");
        let seg = |net: NetId, w: f64, x: f64| Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(w),
            points: vec![[Nm::from_mm(x), Nm::ZERO], [Nm::from_mm(x + 1.0), Nm::ZERO]],
            net,
        };
        pcb.tracks.push(seg(a, 0.2, 0.0));
        pcb.tracks.push(seg(a, 0.2, 2.0));
        pcb.tracks.push(seg(b, 0.3, 0.0));
        pcb.tracks.push(seg(c, 0.4, 0.0));
        let arc = |net: NetId, w: f64| BoardArc {
            locked: false,
            layer: Layer::Top,
            net,
            center: [Nm::ZERO; 2],
            radius: Nm::from_mm(2.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(w),
        };
        pcb.arcs.push(arc(b, 0.3));
        pcb.arcs.push(arc(c, 0.4));
        (pcb, a, b, c)
    }

    #[test]
    fn bulk_width_touches_only_the_tracks_and_arcs_of_the_picked_nets() {
        let (mut pcb, a, b, _c) = board();
        assert!(set_net_width(&mut pcb, &[a, b], Nm::from_mm(0.5)));
        assert_eq!(pcb.tracks[0].width, Nm::from_mm(0.5));
        assert_eq!(pcb.tracks[1].width, Nm::from_mm(0.5));
        assert_eq!(pcb.tracks[2].width, Nm::from_mm(0.5));
        assert_eq!(pcb.tracks[3].width, Nm::from_mm(0.4), "net C is not picked");
        assert_eq!(pcb.arcs[0].width, Nm::from_mm(0.5), "the arc of B follows");
        assert_eq!(pcb.arcs[1].width, Nm::from_mm(0.4), "the arc of C stays");
        // The same width again changes nothing.
        assert!(!set_net_width(&mut pcb, &[a, b], Nm::from_mm(0.5)));
    }

    #[test]
    fn shared_width_is_shown_only_when_all_copper_agrees() {
        let (pcb, a, b, _c) = board();
        assert_eq!(shared(net_widths(&pcb, &[a]).into_iter()), Some(Nm::from_mm(0.2)), "two tracks of 0.2 mm");
        assert_eq!(shared(net_widths(&pcb, &[a, b]).into_iter()), None, "0.2, 0.3 mm differ: shown as *");
        assert!(net_widths(&pcb, &[NetId(99)]).is_empty(), "a net with no copper has no width");
    }

    #[test]
    fn layer_move_takes_the_segments_and_arcs_of_the_nets_only() {
        let (mut pcb, a, b, _c) = board();
        assert!(set_net_layer(&mut pcb, &[a, b], Layer::Bottom));
        assert_eq!(pcb.tracks[0].layer, Layer::Bottom);
        assert_eq!(pcb.tracks[2].layer, Layer::Bottom);
        assert_eq!(pcb.tracks[3].layer, Layer::Top, "net C stays on the top layer");
        assert_eq!(pcb.arcs[0].layer, Layer::Bottom);
        assert_eq!(pcb.arcs[1].layer, Layer::Top);
        assert!(pcb.vias.is_empty(), "the move adds no vias");
        assert!(!set_net_layer(&mut pcb, &[a, b], Layer::Bottom), "already there: no change");
    }

    #[test]
    fn net_class_is_set_on_each_picked_net() {
        let (mut pcb, a, b, c) = board();
        pcb.net_classes.push(NetClass {
            name: "Power".into(),
            ..NetClass::default_class()
        });
        assert!(set_net_class(&mut pcb, &[a, b], "Power"));
        assert_eq!(pcb.net(a).unwrap().class, "Power");
        assert_eq!(pcb.net(b).unwrap().class, "Power");
        assert_eq!(pcb.net(c).unwrap().class, "Default");
        assert_eq!(class_of(&pcb, a).as_deref(), Some("Power"));
        assert_eq!(class_of(&pcb, NetId(99)), None);
    }

    #[test]
    fn a_selected_object_hides_the_net_form() {
        let (pcb, a, _b, _c) = board();
        let mut st = PcbState::new();
        st.highlight_net = Some(a);
        st.nets.picked = vec![a];
        assert_eq!(shown_nets(&st, &pcb, &[]), vec![a]);
        assert!(shown_nets(&st, &pcb, &[PcbSel::Track(0)]).is_empty());
        st.highlight_net = None;
        assert!(shown_nets(&st, &pcb, &[]).is_empty());
    }
}
