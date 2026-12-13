//! Parts of a stack-up that go to the general library and back (Stackup, Impedance profiles, Via types), the
//! "Save to Library..." / "Load from Library..." dialog of the three bands, and the inverse impedance
//! calculation (fx: solve the width or the gap that gives the profile's target).
#![allow(unused_variables, clippy::ptr_arg)]

use super::library_bar;
use super::view_stackup::{Level, StackView};
use crate::board::impedance;
use crate::model::{DrillPair, ImpedanceKind, ImpedanceProfile, Layer, Stackup};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::ui_kit;
use crate::units::Nm;
use eframe::egui;
use std::path::Path;

/// The three parts of a stack-up, one per band.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    Stackup,
    Impedance,
    Vias,
}

impl Part {
    /// The part named by an MCP argument: "stackup", "impedance" or "vias".
    pub(super) fn from_key(key: &str) -> Option<Part> {
        match key.trim().to_ascii_lowercase().as_str() {
            "stackup" | "stack" => Some(Part::Stackup),
            "impedance" | "impedances" => Some(Part::Impedance),
            "vias" | "via" | "viatypes" | "via types" => Some(Part::Vias),
            _ => None,
        }
    }

    pub(super) fn kind(self) -> StoreKind {
        match self {
            Part::Stackup => StoreKind::Stackups,
            Part::Impedance => StoreKind::ImpedanceProfiles,
            Part::Vias => StoreKind::ViaTypes,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Part::Stackup => "stack (stack-up, impedance profiles, via types)",
            Part::Impedance => "impedance profiles",
            Part::Vias => "via types",
        }
    }
}

/// What the stack's part is as library data: the whole stack, the profile list, or the drill pairs.
fn part_data(stack: &Stackup, part: Part) -> Result<serde_json::Value, String> {
    match part {
        Part::Stackup => serde_json::to_value(stack),
        Part::Impedance => serde_json::to_value(&stack.impedance),
        Part::Vias => serde_json::to_value(&stack.drill_pairs),
    }
    .map_err(|e| e.to_string())
}

/// Saves a part of `stack` into the library folder `dir` as item `name` (a user item; replaced if it exists).
pub(super) fn save_part(dir: &Path, stack: &Stackup, part: Part, name: &str, description: &str) -> Result<(), String> {
    let data = part_data(stack, part)?;
    store::save_item(
        dir,
        part.kind(),
        StoreItem {
            name: name.trim().into(),
            description: description.into(),
            folder: String::new(),
            data,
        },
    )
}

/// The items of the library that hold this part (built-in ones first).
pub(super) fn list_part(dir: &Path, part: Part) -> Vec<StoreItem> {
    store::items(dir, part.kind())
}

/// The layer of `cur` (the copper layers of the stack, top to bottom) that stands for `l`: itself when the
/// stack has it, else by position (Mid(k) is the k-th copper layer, never the last one). None when no such
/// layer exists.
pub(super) fn map_layer(l: Layer, cur: &[Layer]) -> Option<Layer> {
    if cur.contains(&l) {
        return Some(l);
    }
    match l {
        Layer::Mid(k) => cur.get(k as usize).copied().filter(|x| *x != Layer::Bottom && *x != Layer::Top),
        _ => None,
    }
}

/// Notes about layers that were linked by position or left out, for the message after a load.
#[derive(Default)]
struct Linking {
    moved: Vec<String>,
    dropped: Vec<String>,
}

impl Linking {
    fn map(&mut self, l: Layer, cur: &[Layer]) -> Option<Layer> {
        let m = map_layer(l, cur);
        match m {
            Some(x) if x != l => {
                let note = format!("{} -> {}", l.name(), x.name());
                if !self.moved.contains(&note) {
                    self.moved.push(note);
                }
            }
            None if !self.dropped.contains(&l.name()) => self.dropped.push(l.name()),
            _ => {}
        }
        m
    }

    fn note(&self) -> String {
        let mut out = vec![];
        if !self.moved.is_empty() {
            out.push(format!("Layers missing in this stack were linked by position: {}", self.moved.join(", ")));
        }
        if !self.dropped.is_empty() {
            out.push(format!("No layer here for: {} (left out)", self.dropped.join(", ")));
        }
        out.join(". ")
    }
}

/// Puts the profiles on the layers of `stack`: by name, else by position.
fn link_profiles(stack: &Stackup, profiles: Vec<ImpedanceProfile>, link: &mut Linking) -> Vec<ImpedanceProfile> {
    let cur = stack.copper_layers();
    profiles
        .into_iter()
        .map(|mut p| {
            let mut layers = vec![];
            for mut g in std::mem::take(&mut p.layers) {
                let Some(l) = link.map(g.layer, &cur) else { continue };
                if layers.iter().any(|x: &crate::model::ImpedanceLayer| x.layer == l) {
                    continue;
                }
                g.layer = l;
                g.ref_above = g.ref_above.and_then(|r| link.map(r, &cur));
                g.ref_below = g.ref_below.and_then(|r| link.map(r, &cur));
                layers.push(g);
            }
            p.layers = layers;
            p
        })
        .collect()
}

/// Puts the drill pairs on the layers of `stack`; pairs that end up on one layer are left out.
fn link_pairs(stack: &Stackup, pairs: Vec<DrillPair>, link: &mut Linking) -> Vec<DrillPair> {
    let cur = stack.copper_layers();
    let mut out: Vec<DrillPair> = vec![];
    for mut p in pairs {
        let (Some(a), Some(b)) = (link.map(p.from, &cur), link.map(p.to, &cur)) else {
            continue;
        };
        p.from = a;
        p.to = b;
        if a != b && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Replaces a part of `stack` by library data. Returns a note about layers that were linked by position or
/// left out (empty when everything matched by name).
pub(super) fn apply_part(stack: &mut Stackup, part: Part, data: &serde_json::Value) -> Result<String, String> {
    let bad = |e: serde_json::Error| format!("The item is not {}: {e}", part.label());
    let mut link = Linking::default();
    match part {
        Part::Stackup => *stack = serde_json::from_value::<Stackup>(data.clone()).map_err(bad)?,
        Part::Impedance => {
            let profiles: Vec<ImpedanceProfile> = serde_json::from_value(data.clone()).map_err(bad)?;
            stack.impedance = link_profiles(stack, profiles, &mut link);
        }
        Part::Vias => {
            let pairs: Vec<DrillPair> = serde_json::from_value(data.clone()).map_err(bad)?;
            stack.drill_pairs = link_pairs(stack, pairs, &mut link);
        }
    }
    Ok(link.note())
}

/// Loads library item `name` into `stack` (see `apply_part`).
pub(super) fn load_part(dir: &Path, stack: &mut Stackup, part: Part, name: &str) -> Result<String, String> {
    let item = list_part(dir, part)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No {} item called '{name}' in the library", part.label()))?;
    apply_part(stack, part, &item.data)
}

/// Which dimension fx solves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Dim {
    Width,
    Gap,
    CoplanarGap,
}

impl Dim {
    pub(super) fn from_key(key: &str) -> Option<Dim> {
        match key.trim().to_ascii_lowercase().as_str() {
            "width" => Some(Dim::Width),
            "gap" => Some(Dim::Gap),
            "coplanar gap" | "coplanar_gap" => Some(Dim::CoplanarGap),
            _ => None,
        }
    }

    /// The name used in messages.
    pub(super) fn label(self) -> &'static str {
        match self {
            Dim::Width => "width",
            Dim::Gap => "gap",
            Dim::CoplanarGap => "coplanar gap",
        }
    }
}

/// The inverse calculation: the width or gap of profile layer `j` of profile `pi` that gives the profile's
/// target impedance, the other values fixed. Does not change the stack. Errors say why no value is found.
pub(super) fn solve_dimension(stack: &Stackup, pi: usize, j: usize, dim: Dim) -> Result<Nm, String> {
    let p = stack.impedance.get(pi).ok_or_else(|| format!("No impedance profile number {}", pi + 1))?;
    let g = p.layers.get(j).ok_or_else(|| format!("Profile '{}' has no layer number {}", p.name, j + 1))?;
    let name = g.layer.name();
    if !g.enabled {
        return Err(format!("{name} is switched off in '{}'", p.name));
    }
    let diff = matches!(p.kind, ImpedanceKind::Differential | ImpedanceKind::CoplanarDifferential);
    let coplanar = matches!(p.kind, ImpedanceKind::CoplanarSingle | ImpedanceKind::CoplanarDifferential);
    if dim == Dim::Gap && !diff {
        return Err(format!("'{}' is not a differential profile: it has no gap", p.name));
    }
    if dim == Dim::CoplanarGap && !coplanar {
        return Err(format!("'{}' is not a coplanar profile: it has no coplanar gap", p.name));
    }
    let target = p.target_ohm as f64;
    let (found, range) = match dim {
        Dim::Width => (impedance::solve_width(stack, p.kind, g, target), "0.001 to 10 mm"),
        Dim::Gap => (impedance::solve_gap(stack, p.kind, g, target), "0.02 to 10 mm"),
        Dim::CoplanarGap => (impedance::solve_coplanar_gap(stack, p.kind, g, target), "0.02 to 10 mm"),
    };
    let what = dim.label();
    found.ok_or_else(|| format!("No {what} from {range} gives {target:.1} ohm on {name} with the other values kept; the {what} is unchanged"))
}

/// Solves and applies; returns the new value.
pub(super) fn apply_solve(stack: &mut Stackup, pi: usize, j: usize, dim: Dim) -> Result<Nm, String> {
    let v = solve_dimension(stack, pi, j, dim)?;
    let g = &mut stack.impedance[pi].layers[j];
    match dim {
        Dim::Width => g.width = v,
        Dim::Gap => g.gap = v,
        Dim::CoplanarGap => g.coplanar_gap = v,
    }
    Ok(v)
}

/// The open dialog of a band: saving a part under a name, or picking an item to load.
#[derive(Clone, Debug)]
pub(super) struct PartDialog {
    pub part: Part,
    pub load: bool,
    pub name: String,
    pub description: String,
    pub sel: Option<String>,
    pub filter: String,
}

impl PartDialog {
    pub(super) fn new(part: Part, load: bool) -> Self {
        PartDialog {
            part,
            load,
            name: String::new(),
            description: String::new(),
            sel: None,
            filter: String::new(),
        }
    }
}

/// Opens the whole-configuration dialog of the stack-up (Load or Save), from the Configuration header.
pub(super) fn open_stackup_dialog(st: &mut StackView, load: bool) {
    st.dialog = Some(PartDialog::new(Part::Stackup, load));
}

/// The band whose messages a part's dialog reports to: the whole configuration counts as the Stackup.
pub(super) fn band_of_part(part: Part) -> usize {
    match part {
        Part::Stackup => super::view_stackup::TAB_STACKUP,
        Part::Impedance => super::view_stackup::TAB_IMPEDANCE,
        Part::Vias => super::view_stackup::TAB_VIA,
    }
}

/// Draws the dialog when one is open and carries it out. Loading is one change of `stack` (one undo step).
pub(super) fn dialog_ui(ctx: &egui::Context, st: &mut StackView, stack: &mut Stackup, dir: &Path) {
    let Some(mut d) = st.dialog.take() else { return };
    let items = list_part(dir, d.part);
    let title = format!("{} {}", if d.load { "Load" } else { "Save to Library:" }, d.part.label());
    let mut done = false;
    let size = if d.load { [420.0, 460.0] } else { [380.0, 360.0] };
    let closed = library_bar::lib_window(ctx, &title, size, |ui| {
        ui.set_min_width(300.0);
        if d.load {
            if items.is_empty() {
                ui.label("The library has no saved items of this kind yet.");
            }
            ui_kit::search_field(ui, &mut d.filter, "Search");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                library_bar::item_tree(ui, &items, &d.filter, &mut d.sel);
            });
            ui.add_space(6.0);
            match ui_kit::dialog_labels_enabled(ui, &[("Load", d.sel.is_some()), ("Cancel", true)]) {
                Some(0) => {
                    let name = d.sel.clone().unwrap_or_default();
                    match load_part(dir, stack, d.part, &name) {
                        Ok(note) => {
                            st.set_result(band_of_part(d.part), Ok(note), Level::Warn);
                            st.sel_row = 0;
                            st.profile = 0;
                            st.sel_layer = 0;
                            st.sel_via = 0;
                        }
                        Err(e) => st.set_result(band_of_part(d.part), Err(e), Level::Warn),
                    }
                    done = true;
                }
                Some(_) => {
                    done = true;
                }
                None => {}
            }
        } else {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0));
            });
            ui.horizontal(|ui| {
                ui.label("Description");
                ui.add(egui::TextEdit::singleline(&mut d.description).desired_width(190.0));
            });
            let user: Vec<&StoreItem> = items.iter().filter(|i| !store::is_builtin(d.part.kind(), &i.name)).collect();
            if !user.is_empty() {
                ui.label("Saved items (click to replace one):");
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for it in user {
                        if ui.selectable_label(d.name == it.name, it.name.as_str()).clicked() {
                            d.name = it.name.clone();
                            d.description = it.description.clone();
                        }
                    }
                });
            }
            ui.add_space(6.0);
            match ui_kit::dialog_labels_enabled(ui, &[("Save", !d.name.trim().is_empty()), ("Cancel", true)]) {
                Some(0) => {
                    let r = save_part(dir, stack, d.part, &d.name, &d.description).map(|()| format!("Saved '{}' to the library", d.name.trim()));
                    st.set_result(band_of_part(d.part), r, Level::Info);
                    done = true;
                }
                Some(_) => {
                    done = true;
                }
                None => {}
            }
        }
    });
    if !closed && !done {
        st.dialog = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::view_stackup_imp::{demo_profiles, new_profile};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-stackparts-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn usb_stack() -> Stackup {
        let mut s = Stackup::with_copper_layers(4);
        s.impedance = demo_profiles(&s);
        s
    }

    #[test]
    fn solving_the_gap_reaches_the_target_within_half_an_ohm() {
        let mut s = usb_stack();
        let pi = 1; // 90R USB, differential
        for j in 0..s.impedance[pi].layers.len() {
            s.impedance[pi].layers[j].width = Nm::from_mm(0.2);
            s.impedance[pi].layers[j].gap = Nm::from_mm(0.5);
        }
        // the stripline layer Mid-Layer 1; the Top microstrip at 0.2 mm cannot get down to 90 ohm differential
        let g = apply_solve(&mut s, pi, 1, Dim::Gap).expect("a gap exists");
        let p = &s.impedance[pi];
        assert_eq!(p.layers[1].width, Nm::from_mm(0.2), "the width is kept");
        let (z, _) = crate::app::view_stackup_imp::z_of(&s, p.kind, &p.layers[1]).unwrap();
        assert!((z - 90.0).abs() < 0.5, "gap {} mm gives {z} ohm", g.mm64());
    }

    #[test]
    fn solving_the_width_keeps_the_gap() {
        let mut s = usb_stack();
        s.impedance[1].layers[0].width = Nm::from_mm(0.05);
        let gap = s.impedance[1].layers[0].gap;
        let w = apply_solve(&mut s, 1, 0, Dim::Width).unwrap();
        let p = &s.impedance[1];
        assert_eq!(p.layers[0].gap, gap);
        let (z, _) = crate::app::view_stackup_imp::z_of(&s, p.kind, &p.layers[0]).unwrap();
        assert!((z - 90.0).abs() < 0.5, "width {} mm gives {z} ohm", w.mm64());
    }

    /// fx on the coplanar gap of a coplanar profile: the gap that gives the target, the width kept.
    #[test]
    fn solving_the_coplanar_gap_reaches_the_target_and_keeps_the_width() {
        let mut s = Stackup::with_copper_layers(4);
        let mut p = crate::app::view_stackup_imp::new_profile(&s, "CPW".into(), ImpedanceKind::CoplanarSingle, 50.0);
        p.layers[0].width = Nm::from_mm(0.2);
        p.layers[0].coplanar_gap = Nm::from_mm(0.25);
        // the target is what the profile gives at 0.25 mm, so a gap that reaches it exists
        let (target, _) = crate::app::view_stackup_imp::z_of(&s, p.kind, &p.layers[0]).unwrap();
        p.target_ohm = target as f32;
        p.layers[0].coplanar_gap = Nm::from_mm(0.1);
        s.impedance = vec![p];
        let width = s.impedance[0].layers[0].width;
        let v = apply_solve(&mut s, 0, 0, Dim::CoplanarGap).expect("reachable");
        let g = &s.impedance[0].layers[0];
        assert_eq!(g.coplanar_gap, v);
        assert_eq!(g.width, width, "the width is kept");
        let (z, _) = crate::app::view_stackup_imp::z_of(&s, s.impedance[0].kind, g).unwrap();
        assert!((z - target).abs() < 0.5, "coplanar gap {} mm gives {z} ohm, target {target}", v.mm64());
        assert_eq!(Dim::from_key("coplanar gap"), Some(Dim::CoplanarGap));
        assert_eq!(Dim::from_key("gap"), Some(Dim::Gap));
    }

    #[test]
    fn a_single_ended_profile_has_no_coplanar_gap() {
        let mut s = usb_stack();
        let e = apply_solve(&mut s, 0, 0, Dim::CoplanarGap).unwrap_err();
        assert!(e.contains("no coplanar gap"), "{e}");
    }

    #[test]
    fn an_unreachable_target_is_an_error_and_changes_nothing() {
        let mut s = usb_stack();
        s.impedance[1].target_ohm = 400.0;
        let before = s.clone();
        let e = apply_solve(&mut s, 1, 1, Dim::Gap).unwrap_err();
        assert!(e.contains("unchanged"), "{e}");
        assert_eq!(s, before);
        // 0.2 mm on the Top microstrip is too narrow a pair to go under 99 ohm: also an error
        let mut top = usb_stack();
        top.impedance[1].layers[0].width = Nm::from_mm(0.2);
        assert!(apply_solve(&mut top, 1, 0, Dim::Gap).is_err());
        // a single-ended profile has no gap
        assert!(apply_solve(&mut s, 0, 0, Dim::Gap).unwrap_err().contains("no gap"));
        // no such profile or layer
        assert!(solve_dimension(&s, 9, 0, Dim::Width).is_err());
        assert!(solve_dimension(&s, 0, 99, Dim::Width).is_err());
    }

    #[test]
    fn impedance_profiles_round_trip_through_the_library() {
        let dir = temp_dir("imp");
        let mut s = usb_stack();
        save_part(&dir, &s, Part::Impedance, "My set", "two profiles").unwrap();
        s.impedance.clear();
        let note = load_part(&dir, &mut s, Part::Impedance, "My set").unwrap();
        assert_eq!(note, "", "same layers, nothing linked by position");
        assert_eq!(s.impedance, usb_stack().impedance);
        assert!(load_part(&dir, &mut s, Part::Impedance, "Nope").is_err());
        assert_eq!(list_part(&dir, Part::Impedance)[0].description, "two profiles");
    }

    #[test]
    fn profiles_of_a_bigger_stack_are_linked_by_position_with_a_note() {
        let dir = temp_dir("imp6");
        let mut six = Stackup::with_copper_layers(6);
        six.impedance = vec![new_profile(&six, "50R".into(), ImpedanceKind::Single, 50.0)];
        save_part(&dir, &six, Part::Impedance, "six", "").unwrap();
        let mut four = Stackup::with_copper_layers(4);
        let note = load_part(&dir, &mut four, Part::Impedance, "six").unwrap();
        assert!(note.contains("left out"), "{note}");
        let layers: Vec<Layer> = four.impedance[0].layers.iter().map(|g| g.layer).collect();
        assert_eq!(layers, four.copper_layers());
        // references that point at a layer the stack lacks are cleared
        let cu = four.copper_layers();
        assert!(four.impedance[0]
            .layers
            .iter()
            .all(|g| [g.ref_above, g.ref_below].iter().flatten().all(|r| cu.contains(r))));
        // Mid(3) of the saved stack has no counterpart here; Mid(1) and Mid(2) are the same layers
        assert_eq!(map_layer(Layer::Mid(2), &cu), Some(Layer::Mid(2)));
        assert_eq!(map_layer(Layer::Mid(3), &cu), None);
        assert_eq!(map_layer(Layer::Bottom, &cu), Some(Layer::Bottom));
    }

    #[test]
    fn via_types_round_trip_and_are_linked_by_position() {
        let dir = temp_dir("via");
        let mut six = Stackup::with_copper_layers(6);
        six.drill_pairs = vec![
            DrillPair {
                from: Layer::Top,
                to: Layer::Bottom,
                laser: false,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Top,
                to: Layer::Mid(1),
                laser: true,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Mid(3),
                to: Layer::Mid(4),
                laser: false,
                backdrill: false,
            },
        ];
        save_part(&dir, &six, Part::Vias, "hdi", "").unwrap();
        let mut again = Stackup::with_copper_layers(6);
        assert_eq!(load_part(&dir, &mut again, Part::Vias, "hdi").unwrap(), "");
        assert_eq!(again.drill_pairs, six.drill_pairs);
        let mut four = Stackup::with_copper_layers(4);
        let note = load_part(&dir, &mut four, Part::Vias, "hdi").unwrap();
        assert!(note.contains("Mid 3") || note.contains("left out"), "{note}");
        assert_eq!(four.drill_pairs.len(), 2, "the buried pair has no layers here");
    }

    #[test]
    fn the_whole_stack_goes_to_the_library_and_back() {
        let dir = temp_dir("stack");
        let s = usb_stack();
        save_part(&dir, &s, Part::Stackup, "mine", "").unwrap();
        let mut other = Stackup::with_copper_layers(2);
        load_part(&dir, &mut other, Part::Stackup, "mine").unwrap();
        assert_eq!(other, s);
        assert!(save_part(&dir, &s, Part::Stackup, "  ", "").is_err());
        assert_eq!(Part::from_key("Vias"), Some(Part::Vias));
        assert_eq!(Part::from_key("x"), None);
    }
}
