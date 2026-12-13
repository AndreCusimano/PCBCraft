//! Tools > Teardrops... and Tools > Equalize Net Lengths.
//!
//! The dialog keeps the options of the reference screen: Working Mode, Objects, Options and the
//! Scope rows. `plan` turns them into what the teardrop core (`board::teardrop`) can do. The core
//! takes one taper length and one width, applied to vias and pads alike, and it has no selection
//! filter, so the other options are kept in the dialog and listed in the message after OK.
//! Equalize Net Lengths tunes the nets of each matched-length group up to the longest one, with
//! `board::length::tune_to`.

use super::*;
use crate::board::length::{self, TuneSpec, TuneStyle, TuneTarget};
use crate::board::teardrop;
use crate::model::rules::ObjectProps;

/// One row of the Scope column: whether the object kind gets teardrops, and its percentages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScopeRow {
    pub on: bool,
    /// Length, in percent of the reference size of the row (see the row hints in the dialog).
    pub length_pct: f64,
    /// Width, in percent of the reference size; unused by the Tracks row.
    pub width_pct: f64,
}

/// The options of the Teardrops dialog, in the dialog's own units (percentages).
#[derive(Clone, Debug, PartialEq)]
pub struct TeardropOpts {
    /// Working Mode: `true` removes the teardrops instead of adding them.
    pub remove: bool,
    /// Objects: `true` = selected only, `false` = all.
    pub selected_only: bool,
    /// Teardrop style: `true` = Curved, `false` = Line.
    pub curved: bool,
    pub force: bool,
    pub adjust_size: bool,
    pub report: bool,
    /// Via/TH Pad: length of d (pad or via diameter), width of d.
    pub via_pad: ScopeRow,
    /// SMD Pad: length of d, width of the track width w.
    pub smd_pad: ScopeRow,
    /// Tracks: length of w, where a track changes width.
    pub tracks: ScopeRow,
    /// T-Junction: length and width of w.
    pub t_junction: ScopeRow,
}

impl Default for TeardropOpts {
    fn default() -> Self {
        Self {
            remove: false,
            selected_only: true,
            curved: true,
            force: false,
            adjust_size: true,
            report: false,
            via_pad: ScopeRow {
                on: true,
                length_pct: 30.0,
                width_pct: 70.0,
            },
            smd_pad: ScopeRow {
                on: true,
                length_pct: 100.0,
                width_pct: 200.0,
            },
            tracks: ScopeRow {
                on: true,
                length_pct: 100.0,
                width_pct: 0.0,
            },
            t_junction: ScopeRow {
                on: true,
                length_pct: 300.0,
                width_pct: 100.0,
            },
        }
    }
}

/// What the teardrop core is asked to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TeardropPlan {
    /// Removes every teardrop (`teardrop::remove_teardrops`).
    Remove,
    /// Adds teardrops with the core's ratios: multiples of the pad or via size.
    Add { length_ratio: f64, width_ratio: f64 },
    /// Nothing is added (the Via/TH Pad row is off, or its values are zero).
    Skip,
}

/// The plan for the options, and the options the core cannot apply (shown in the message).
#[derive(Clone, Debug, PartialEq)]
pub struct TeardropCall {
    pub plan: TeardropPlan,
    pub notes: Vec<String>,
}

/// Maps the dialog options to the core call. Pure, so the mapping is tested without a window.
pub fn plan(o: &TeardropOpts) -> TeardropCall {
    let mut notes = Vec::new();
    if o.selected_only {
        notes.push("Selected only is not applied: the core works on every track end".to_string());
    }
    if o.remove {
        return TeardropCall {
            plan: TeardropPlan::Remove,
            notes,
        };
    }
    // The core makes one taper for vias and all pads, from the Via/TH Pad row.
    if o.smd_pad.on || o.tracks.on || o.t_junction.on {
        notes.push("SMD pad, track and T-junction rows are not applied: the Via/TH Pad taper is used for every pad and via".to_string());
    }
    if !o.via_pad.on || o.via_pad.length_pct <= 0.0 {
        notes.push("the Via/TH Pad row is off or has no length: nothing added".to_string());
        return TeardropCall {
            plan: TeardropPlan::Skip,
            notes,
        };
    }
    if o.via_pad.width_pct <= 0.0 {
        notes.push("the Via/TH Pad width must be above 0%: nothing added".to_string());
        return TeardropCall {
            plan: TeardropPlan::Skip,
            notes,
        };
    }
    if o.via_pad.width_pct > 100.0 {
        notes.push("width is capped at 100% of the pad size (core limit)".to_string());
    }
    if !o.curved {
        notes.push("Line style is not in the core: the curved taper is used".to_string());
    }
    if o.force {
        notes.push("Force teardrops is not applied: the core never places one that breaks the clearance rule".to_string());
    }
    if o.adjust_size {
        notes.push("Adjust teardrop size is not applied: a teardrop without room is skipped, not shrunk".to_string());
    }
    if o.report {
        notes.push("Generate report is not built: the counts are in this message only".to_string());
    }
    TeardropCall {
        plan: TeardropPlan::Add {
            length_ratio: o.via_pad.length_pct / 100.0,
            width_ratio: (o.via_pad.width_pct / 100.0).min(1.0),
        },
        notes,
    }
}

/// Runs a plan on a board. Returns (teardrops added or removed, whether the board changed).
pub fn run_plan(pcb: &mut Pcb, plan: TeardropPlan) -> (usize, bool) {
    let before = pcb.regions.iter().filter(|r| r.generated.as_deref() == Some(teardrop::TAG)).count();
    match plan {
        TeardropPlan::Remove => {
            let n = teardrop::remove_teardrops(pcb);
            (n, n > 0)
        }
        TeardropPlan::Add { length_ratio, width_ratio } => {
            let n = teardrop::add_teardrops(pcb, length_ratio, width_ratio);
            (n, n > 0 || before > 0)
        }
        TeardropPlan::Skip => (0, false),
    }
}

/// Result of Equalize Net Lengths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equalized {
    pub groups: usize,
    /// Nets that were lengthened.
    pub tuned: usize,
    /// Nets that could not be brought to the target, with the reason.
    pub failed: Vec<String>,
}

/// Equalize Net Lengths: in every matched-length group, the nets shorter than the target (the
/// longest net, or the group's own target) get bumps until they reach it. Nets within the
/// MatchedLengths tolerance are left alone. Errors when the board has no group.
pub fn equalize_lengths(pcb: &mut Pcb) -> Result<Equalized, String> {
    if pcb.length_groups.is_empty() {
        return Err("No matched-length group on this board. Create one first (add_length_group tool).".into());
    }
    let spec = TuneSpec {
        style: TuneStyle::Accordion,
        amplitude: Nm::from_mm(1.0),
        spacing: Nm::from_mm(0.4),
        min_radius: Nm::ZERO,
    };
    let groups = pcb.length_groups.clone();
    let mut out = Equalized {
        groups: groups.len(),
        ..Default::default()
    };
    for g in &groups {
        // (net, name, length mm, tolerance mm) of each net of the group.
        let mut legs: Vec<(crate::model::NetId, String, f64, f64)> = Vec::new();
        for &id in &g.nets {
            let Some(name) = pcb.net(id).map(|n| n.name.clone()) else { continue };
            let len = length::net_length(pcb, id);
            let tol = pcb
                .rules
                .matched_length(&ObjectProps {
                    net: Some(name.clone()),
                    ..Default::default()
                })
                .mm64();
            legs.push((id, name, len, tol));
        }
        let longest = legs.iter().map(|l| l.2).fold(0.0, f64::max);
        let target = if g.target_mm > 0.0 { g.target_mm } else { longest };
        for (id, name, len, tol) in legs {
            if len > target + tol {
                out.failed.push(format!("{name} is {len:.3} mm, longer than the target {target:.3} mm"));
                continue;
            }
            if target - len <= tol {
                continue;
            }
            match length::tune_to(pcb, TuneTarget::Net(id), target, &spec) {
                Ok(_) => out.tuned += 1,
                Err(e) => out.failed.push(format!("{name}: {e}")),
            }
        }
    }
    Ok(out)
}

/// Runs `f` on the board as one undo step: the board before `f` goes on `undo` (and `redo` is
/// cleared) only when `f` reports a change. Otherwise the board is put back as it was.
pub(super) fn undo_step(pcb: &mut Pcb, undo: &mut Vec<Pcb>, redo: &mut Vec<Pcb>, f: impl FnOnce(&mut Pcb) -> bool) -> bool {
    let before = pcb.clone();
    if f(pcb) {
        undo.push(before);
        if undo.len() > 200 {
            undo.remove(0);
        }
        redo.clear();
        true
    } else {
        *pcb = before;
        false
    }
}

/// A group heading of a dialog: bold text on the darker band used by every dialog section.
pub(super) fn group_head(ui: &mut egui::Ui, title: &str) {
    egui::Frame::default()
        .fill(ui_kit::pal::PANEL_TITLE)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(ui_kit::bold_text(title));
        });
    ui.add_space(3.0);
}

/// A grey explanation line under an option.
pub(super) fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(ui_kit::pal::WEAK).size(12.0)).wrap());
}

impl WorkbenchApp {
    /// The active board, when the active document is a PCB.
    pub(super) fn active_pcb(&self) -> Option<&Pcb> {
        match self.active.and_then(|id| find_doc(&self.ws, id))?.kind {
            DocKind::Pcb(ref p) => Some(p),
            _ => None,
        }
    }

    /// One undo step on the active board. `None` when no board is active; otherwise the result
    /// of `f`, and the board is kept (with its undo entry) only when `f` says it changed.
    pub(super) fn pcb_step<R>(&mut self, f: impl FnOnce(&mut Pcb) -> (R, bool)) -> Option<R> {
        let mut out = None;
        self.with_pcb(|p, st| {
            undo_step(p, &mut st.undo, &mut st.redo, |p| {
                let (r, changed) = f(p);
                out = Some(r);
                changed
            })
        });
        out
    }

    /// Tools > Teardrops...: opens the dialog for the active PCB.
    pub(super) fn open_teardrops_dialog(&mut self) {
        if self.kind_tag() == 2 {
            self.dialog = Some(Dialog::Teardrops(TeardropOpts::default()));
        }
    }

    /// Applies the Teardrops options to the active board (one undo step) and reports the result.
    pub(super) fn apply_teardrops(&mut self, o: &TeardropOpts) {
        let call = plan(o);
        let res = self.pcb_step(|pcb| run_plan(pcb, call.plan));
        let Some(n) = res else {
            self.status = "Open a PCB to add teardrops".into();
            return;
        };
        let verb = if o.remove { "Removed" } else { "Added" };
        let text = format!("{verb} {n} teardrop(s)");
        self.status = text.clone();
        let mut all = vec![text];
        all.extend(call.notes);
        self.info("Teardrops", all.join("; "));
    }

    /// Tools > Equalize Net Lengths: tunes the matched-length groups of the active board (one undo step).
    pub(super) fn equalize_net_lengths(&mut self) {
        let res = self.pcb_step(|pcb| match equalize_lengths(pcb) {
            Ok(o) => {
                let changed = o.tuned > 0;
                (Ok(o), changed)
            }
            Err(e) => (Err(e), false),
        });
        match res {
            None => self.status = "Open a PCB first".into(),
            Some(Err(e)) => {
                self.status = e.clone();
                self.info("Equalize Net Lengths", e);
            }
            Some(Ok(o)) => {
                let mut text = format!("Equalized {} net(s) in {} group(s)", o.tuned, o.groups);
                for f in &o.failed {
                    text.push_str("; ");
                    text.push_str(f);
                }
                self.status = format!("Equalized {} net(s)", o.tuned);
                self.info("Equalize Net Lengths", text);
            }
        }
    }

    /// The Teardrops dialog (Tools > Teardrops...). OK queues `Action::Teardrops`.
    pub(super) fn teardrops_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::Teardrops(o) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let mut keep = true;
        dialogs::DlgWin::new("Teardrops", shot)
            .size([700.0, 500.0])
            .min_size([560.0, 420.0])
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(270.0);
                        group_head(ui, "Working Mode");
                        ui.radio_value(&mut o.remove, false, "Add");
                        ui.radio_value(&mut o.remove, true, "Remove");
                        ui.add_space(4.0);
                        group_head(ui, "Objects");
                        ui.radio_value(&mut o.selected_only, false, "All");
                        ui.radio_value(&mut o.selected_only, true, "Selected only");
                        ui.add_space(4.0);
                        group_head(ui, "Options");
                        ui.horizontal(|ui| {
                            ui.label("Teardrop style");
                            crate::ui_kit::combo(
                                ui,
                                "teardrop_style",
                                if o.curved { "Curved" } else { "Line" },
                                crate::ui_kit::ComboW::Medium,
                                |ui| {
                                    ui.selectable_value(&mut o.curved, true, "Curved");
                                    ui.selectable_value(&mut o.curved, false, "Line");
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.checkbox(&mut o.force, "Force teardrops");
                        hint(ui, "Apply teardrops to all pads and/or vias, even if it results in a DRC violation");
                        ui.add_space(4.0);
                        ui.checkbox(&mut o.adjust_size, "Adjust teardrop size");
                        hint(
                            ui,
                            "Reduce teardrop size if there is not enough space to place it with the given length and width",
                        );
                        ui.add_space(4.0);
                        ui_kit::todo_checkbox(ui, &mut o.report, "Generate report");
                        hint(ui, "Detailed report of created and failed teardrops");
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(330.0);
                        group_head(ui, "Scope");
                        scope_row(ui, "Via/TH Pad", "Sizes of d, the pad or via diameter", &mut o.via_pad, true);
                        scope_row(ui, "SMD Pad", "Width of w, the track width; length of d", &mut o.smd_pad, true);
                        scope_row(ui, "Tracks", "Length of w, where the track width changes", &mut o.tracks, false);
                        scope_row(ui, "T-Junction", "Length and width of w", &mut o.t_junction, true);
                    });
                });
                match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                    Some(0) => {
                        acts.push(Action::Teardrops(o.clone()));
                        keep = false;
                    }
                    Some(1) => keep = false,
                    _ => {}
                }
            });
        keep
    }
}

/// One Scope row: the checkbox, and its length and width (percent) when the row is on.
fn scope_row(ui: &mut egui::Ui, title: &str, hint_text: &str, row: &mut ScopeRow, has_width: bool) {
    ui.checkbox(&mut row.on, title);
    ui.add_enabled_ui(row.on, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.label("Length");
            ui.add(egui::DragValue::new(&mut row.length_pct).range(0.0..=1000.0).speed(1.0).suffix(" %"));
            if has_width {
                ui.label("Width");
                ui.add(egui::DragValue::new(&mut row.width_pct).range(0.0..=1000.0).speed(1.0).suffix(" %"));
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.label(egui::RichText::new(hint_text).color(ui_kit::pal::WEAK).size(12.0));
        });
    });
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track, Via};

    fn mm(x: f64, y: f64) -> crate::units::Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A 0.8 mm via of net A at (10, 10) with a 0.25 mm track of net A running right from it.
    fn via_and_track() -> Pcb {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        pcb.vias.push(Via {
            pos: mm(10.0, 10.0),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: a,
            ..Default::default()
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![mm(10.0, 10.0), mm(20.0, 10.0)],
            net: a,
        });
        pcb
    }

    #[test]
    fn default_options_match_the_reference_screen() {
        let o = TeardropOpts::default();
        assert!(!o.remove && o.selected_only && o.curved && !o.force && o.adjust_size && !o.report);
        assert_eq!((o.via_pad.length_pct, o.via_pad.width_pct), (30.0, 70.0));
        assert_eq!((o.smd_pad.length_pct, o.smd_pad.width_pct), (100.0, 200.0));
        assert_eq!((o.t_junction.length_pct, o.t_junction.width_pct), (300.0, 100.0));
    }

    #[test]
    fn via_row_percentages_become_core_ratios() {
        let call = plan(&TeardropOpts::default());
        assert_eq!(
            call.plan,
            TeardropPlan::Add {
                length_ratio: 0.3,
                width_ratio: 0.7
            }
        );
        // The other rows and the selection are listed as not applied.
        assert!(call.notes.iter().any(|n| n.contains("Selected only")));
        assert!(call.notes.iter().any(|n| n.contains("SMD pad")));
    }

    #[test]
    fn remove_mode_maps_to_remove_and_width_over_100_is_capped() {
        let o = TeardropOpts {
            remove: true,
            ..Default::default()
        };
        assert_eq!(plan(&o).plan, TeardropPlan::Remove);
        let o = TeardropOpts {
            selected_only: false,
            ..Default::default()
        };
        assert!(!plan(&o).notes.iter().any(|n| n.contains("Selected only")));
        let mut o = TeardropOpts::default();
        o.via_pad.width_pct = 150.0;
        let call = plan(&o);
        assert_eq!(
            call.plan,
            TeardropPlan::Add {
                length_ratio: 0.3,
                width_ratio: 1.0
            }
        );
        assert!(call.notes.iter().any(|n| n.contains("capped")));
    }

    #[test]
    fn via_row_off_or_zero_adds_nothing() {
        let mut o = TeardropOpts::default();
        o.via_pad.on = false;
        assert_eq!(plan(&o).plan, TeardropPlan::Skip);
        let mut o = TeardropOpts::default();
        o.via_pad.length_pct = 0.0;
        assert_eq!(plan(&o).plan, TeardropPlan::Skip);
    }

    #[test]
    fn applied_teardrop_is_one_undo_step_and_undo_restores_the_board() {
        let mut pcb = via_and_track();
        let mut undo = vec![];
        let mut redo = vec![];
        let call = plan(&TeardropOpts::default());
        let changed = undo_step(&mut pcb, &mut undo, &mut redo, |p| run_plan(p, call.plan).1);
        assert!(changed);
        assert_eq!(undo.len(), 1);
        let added = pcb.regions.iter().filter(|r| r.generated.as_deref() == Some(teardrop::TAG)).count();
        assert_eq!(added, 1);
        // Undo: the board goes back to the state before the teardrop.
        pcb = undo.pop().expect("one undo entry");
        assert!(pcb.regions.iter().all(|r| r.generated.as_deref() != Some(teardrop::TAG)));
    }

    #[test]
    fn a_step_that_changes_nothing_leaves_no_undo_entry() {
        let mut pcb = via_and_track();
        let mut undo = vec![];
        let mut redo = vec![];
        let changed = undo_step(&mut pcb, &mut undo, &mut redo, |p| run_plan(p, TeardropPlan::Skip).1);
        assert!(!changed);
        assert!(undo.is_empty());
    }

    #[test]
    fn remove_mode_takes_the_teardrops_back_and_is_undoable() {
        let mut pcb = via_and_track();
        let (n, _) = run_plan(
            &mut pcb,
            TeardropPlan::Add {
                length_ratio: 0.3,
                width_ratio: 0.7,
            },
        );
        assert_eq!(n, 1);
        let mut undo = vec![];
        let mut redo = vec![];
        let changed = undo_step(&mut pcb, &mut undo, &mut redo, |p| run_plan(p, TeardropPlan::Remove).1);
        assert!(changed);
        assert!(pcb.regions.is_empty());
        let before_remove = undo.pop().unwrap();
        assert_eq!(before_remove.regions.len(), 1);
    }

    #[test]
    fn equalize_needs_a_length_group() {
        let mut pcb = via_and_track();
        assert!(equalize_lengths(&mut pcb).is_err());
    }

    #[test]
    fn equalize_lengthens_the_short_net_of_a_group() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        let b = pcb.add_net("B", "Default");
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 0.0), mm(20.0, 0.0)],
            net: a,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 10.0), mm(18.0, 10.0)],
            net: b,
        });
        crate::board::length::add_length_group(&mut pcb, "G", &["A", "B"], 0.0).unwrap();
        let out = equalize_lengths(&mut pcb).unwrap();
        assert_eq!((out.groups, out.tuned), (1, 1));
        assert!(out.failed.is_empty(), "{:?}", out.failed);
        let lb = length::net_length(&pcb, b);
        assert!((lb - 20.0).abs() < 0.1, "B is {lb} mm");
    }
}
