//! The commands of the board's Active Bar that run a board operation:
//! Auto Route All (its dialog), Auto Route Selected, Route Bus, Fanout and BGA Escape, Clean Up
//! Tracks, Un-Route All (after a yes/no), Auto Place Selected and Create xSignals From Selected
//! Components. Each board edit is one undo step (`pcb_step`), then the board's edit counter moves.
//! The cores are the ones the MCP tools use (`mcp_ar2`, `mcp_bus`, `mcp_fanout`, `mcp_tracks`,
//! `mcp_place2`, `mcp_xsignal`).

use super::dlg_stitching::GroupKind;
use super::dlg_teardrops::{group_head, hint};
use super::*;
use crate::board::{edit_tracks, xsignals};
use crate::model::Layer;
use crate::pcb::selection;
use crate::pcb::PcbSel;
use crate::route::autoroute2::{self as ar2};
use crate::route::bus::{route_bus, BusMember, BusRequest};
use crate::route::fanout::{self, FanoutOptions};
use crate::units::{Nm, Pt};
use std::time::Duration;

/// The settings of the Auto Route All dialog (the defaults are `autoroute2::Options::default()`).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoRouteOpts {
    /// Negotiation passes (1..=40).
    pub passes: u32,
    /// Time limit in seconds.
    pub time_s: f64,
    /// Keep the copper already on the board.
    pub protect: bool,
    /// Alternate horizontal and vertical over the signal layers.
    pub alternate: bool,
    /// Cost of a layer change, in mm of track.
    pub via_cost_mm: f64,
}

impl Default for AutoRouteOpts {
    fn default() -> Self {
        let o = ar2::Options::default();
        AutoRouteOpts {
            passes: o.passes,
            time_s: o.time_limit.map_or(60.0, |t| t.as_secs_f64()),
            protect: o.protect_existing,
            alternate: o.alternate_dirs,
            via_cost_mm: o.via_cost_mm,
        }
    }
}

impl AutoRouteOpts {
    /// The core options for these settings, routing the nets `nets` (empty = all nets).
    pub fn options(&self, nets: Vec<NetId>) -> ar2::Options {
        ar2::Options {
            passes: self.passes.clamp(1, 40),
            time_limit: Some(Duration::from_secs_f64(self.time_s.max(0.1))),
            protect_existing: self.protect,
            nets,
            alternate_dirs: self.alternate,
            via_cost_mm: self.via_cost_mm.max(0.0),
            ..ar2::Options::default()
        }
    }
}

/// The fields of the Route Bus dialog, as typed. Pins are separated by commas or spaces.
#[derive(Clone, Debug, PartialEq)]
pub struct BusOpts {
    pub from: String,
    pub from_pins: String,
    pub to: String,
    pub to_pins: String,
    /// Copper layer name, e.g. "Top Layer".
    pub layer: String,
    /// Track width in mm; empty = the rules' width.
    pub width: String,
    /// Pitch in mm; empty = width + clearance + 20 µm.
    pub pitch: String,
}

impl Default for BusOpts {
    fn default() -> Self {
        BusOpts {
            from: String::new(),
            from_pins: String::new(),
            to: String::new(),
            to_pins: String::new(),
            layer: "Top Layer".into(),
            width: String::new(),
            pitch: String::new(),
        }
    }
}

/// The pin names of a typed list ("1, 2 3" gives ["1", "2", "3"]).
pub fn pin_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Pad position and net of `DESIGNATOR.PIN` (the same lookup as the MCP `route_bus` tool).
fn pad_of(pcb: &Pcb, des: &str, pin: &str) -> Result<(Pt, NetId), String> {
    let f = pcb
        .footprints
        .iter()
        .find(|f| f.designator.eq_ignore_ascii_case(des))
        .ok_or_else(|| format!("No footprint with designator '{des}'"))?;
    let def = pcb.def_of(f).ok_or_else(|| format!("{des} has no footprint definition"))?;
    let pd = def.pads.iter().find(|p| p.number == pin).ok_or_else(|| format!("{des} has no pad '{pin}'"))?;
    Ok((crate::route::auto::pad_world(f, pd.pos), pcb.pad_net(f, pin)))
}

/// The routed copper of a bus run: the tracks it adds and the text of the result.
fn bus_request(pcb: &Pcb, o: &BusOpts) -> Result<BusRequest, String> {
    let layer = match Layer::from_name(o.layer.trim()) {
        Some(l) if l.is_copper() => l,
        _ => return Err(format!("'{}' is not a copper layer", o.layer.trim())),
    };
    let fp = pin_list(&o.from_pins);
    let tp = pin_list(&o.to_pins);
    if o.from.trim().is_empty() || o.to.trim().is_empty() {
        return Err("Give the two components (designators)".into());
    }
    if fp.is_empty() || fp.len() != tp.len() {
        return Err("The two pin lists must have the same, non-zero length".into());
    }
    let mm = |s: &str, what: &str| -> Result<Option<Nm>, String> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        match s.parse::<f64>() {
            Ok(x) if x > 0.0 => Ok(Some(Nm::from_mm(x))),
            _ => Err(format!("{what} must be a positive length in mm")),
        }
    };
    let width = mm(&o.width, "Width")?;
    let pitch = mm(&o.pitch, "Pitch")?;
    let mut members = Vec::with_capacity(fp.len());
    for (a, b) in fp.iter().zip(tp.iter()) {
        let (fa, fnet) = pad_of(pcb, o.from.trim(), a)?;
        let (ta, tnet) = pad_of(pcb, o.to.trim(), b)?;
        let net = if !fnet.is_none() { fnet } else { tnet };
        if net.is_none() {
            return Err(format!("{}.{a} has no net", o.from.trim()));
        }
        members.push(BusMember { net, start: fa, end: ta });
    }
    Ok(BusRequest { members, layer, width, pitch })
}

/// The nets of the selected objects: tracks, vias, and the pads of the selected footprints.
pub fn selected_nets(pcb: &Pcb, sels: &[PcbSel]) -> Vec<NetId> {
    let mut out: Vec<NetId> = vec![];
    for s in sels {
        match *s {
            PcbSel::Track(i) | PcbSel::TrackSeg(i, _) => out.extend(pcb.tracks.get(i).map(|t| t.net)),
            PcbSel::Via(i) => out.extend(pcb.vias.get(i).map(|v| v.net)),
            PcbSel::Fp(i) => {
                if let Some(f) = pcb.footprints.get(i) {
                    if let Some(def) = pcb.def_of(f) {
                        out.extend(def.pads.iter().map(|p| pcb.pad_net(f, &p.number)));
                    }
                }
            }
            _ => {}
        }
    }
    out.retain(|n| !n.is_none());
    out.sort_by_key(|n| n.0);
    out.dedup();
    out
}

/// The footprint indices of the selection, in selection order.
fn selected_fps(sels: &[PcbSel]) -> Vec<usize> {
    sels.iter().filter_map(|s| if let PcbSel::Fp(i) = *s { Some(i) } else { None }).collect()
}

/// The text the Messages panel gets after an autoroute run.
pub fn autoroute_summary(r: &ar2::Report) -> String {
    let mut text = format!(
        "Routed {} of {} connection(s) ({:.1} %): {} track(s), {} via(s), {:.1} mm, {} iteration(s)",
        r.routed, r.total, r.completion_pct, r.tracks_added, r.vias_added, r.length_mm, r.iterations
    );
    if r.skipped_plane > 0 {
        text.push_str(&format!("; {} plane connection(s) left to the plane copper", r.skipped_plane));
    }
    if r.timed_out {
        text.push_str("; stopped by the time limit");
    }
    for u in &r.unrouted {
        text.push_str("; open: ");
        text.push_str(u);
    }
    text
}

/// The Auto Route All dialog. OK queues `Action::AutoRouteRun`.
fn autoroute_dialog_body(ctx: &egui::Context, o: &mut AutoRouteOpts, shot: bool, acts: &mut Vec<Action>) -> bool {
    let mut hit = None;
    dialogs::DlgWin::new("Auto Route All", shot)
        .size([420.0, 330.0])
        .min_size([380.0, 300.0])
        .show(ctx, |ui| {
            group_head(ui, "Routing Parameters");
            ui_kit::prop_row(ui, "Passes", |ui| ui.add(egui::DragValue::new(&mut o.passes).range(1..=40)));
            ui_kit::prop_row(ui, "Time Limit (s)", |ui| {
                ui.add(egui::DragValue::new(&mut o.time_s).range(1.0..=3600.0).speed(1.0))
            });
            ui_kit::prop_row(ui, "Via Cost (mm)", |ui| {
                ui.add(egui::DragValue::new(&mut o.via_cost_mm).range(0.0..=100.0).speed(0.1))
            });
            ui.add_space(6.0);
            ui.checkbox(&mut o.protect, "Protect Existing Routing");
            ui.checkbox(&mut o.alternate, "Alternate Layer Directions");
            ui.add_space(6.0);
            hint(ui, "Routes the open connections of the board. One Undo step.");
            ui_kit::dialog_buttons(ui, |ui| {
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                        hit = Some(1);
                    }
                    if ui_kit::fit_button(ui, "OK", &["OK", "Cancel"]).clicked() {
                        hit = Some(0);
                    }
                });
            });
        });
    match hit {
        Some(0) => {
            acts.push(Action::AutoRouteRun(o.clone()));
            false
        }
        Some(1) => false,
        _ => true,
    }
}

/// The Route Bus dialog. OK queues `Action::RouteBusRun`.
fn bus_dialog_body(ctx: &egui::Context, o: &mut BusOpts, shot: bool, acts: &mut Vec<Action>) -> bool {
    let mut hit = None;
    dialogs::DlgWin::new("Route Bus", shot)
        .size([460.0, 380.0])
        .min_size([420.0, 340.0])
        .show(ctx, |ui| {
            group_head(ui, "Bus Connections");
            ui_kit::prop_row(ui, "From Component", |ui| ui.add(egui::TextEdit::singleline(&mut o.from).desired_width(170.0)));
            ui_kit::prop_row(ui, "From Pins", |ui| ui.add(egui::TextEdit::singleline(&mut o.from_pins).desired_width(170.0)));
            ui_kit::prop_row(ui, "To Component", |ui| ui.add(egui::TextEdit::singleline(&mut o.to).desired_width(170.0)));
            ui_kit::prop_row(ui, "To Pins", |ui| ui.add(egui::TextEdit::singleline(&mut o.to_pins).desired_width(170.0)));
            group_head(ui, "Bus Parameters");
            ui_kit::prop_row(ui, "Layer", |ui| ui.add(egui::TextEdit::singleline(&mut o.layer).desired_width(170.0)));
            ui_kit::prop_row(ui, "Width (mm)", |ui| {
                ui.add(egui::TextEdit::singleline(&mut o.width).hint_text("rules").desired_width(170.0))
            });
            ui_kit::prop_row(ui, "Pitch (mm)", |ui| {
                ui.add(egui::TextEdit::singleline(&mut o.pitch).hint_text("automatic").desired_width(170.0))
            });
            ui.add_space(6.0);
            hint(ui, "Pins are listed in the same order on both components (e.g. 1 2 3 4).");
            ui_kit::dialog_buttons(ui, |ui| {
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                        hit = Some(1);
                    }
                    if ui_kit::fit_button(ui, "OK", &["OK", "Cancel"]).clicked() {
                        hit = Some(0);
                    }
                });
            });
        });
    match hit {
        Some(0) => {
            acts.push(Action::RouteBusRun(o.clone()));
            false
        }
        Some(1) => false,
        _ => true,
    }
}

/// Un-Route All: a yes/no before the copper goes. Yes queues `Action::UnrouteAll`.
fn unroute_all_confirm_body(ctx: &egui::Context, shot: bool, acts: &mut Vec<Action>) -> bool {
    let mut hit = None;
    dialogs::DlgWin::new("Un-Route All", shot)
        .size([380.0, 150.0])
        .min_size([340.0, 140.0])
        .show(ctx, |ui| {
            ui.label("Remove every track and via of this board? This can be undone.");
            ui.add_space(8.0);
            ui_kit::dialog_buttons(ui, |ui| {
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button(ui, "No", &["Yes", "No"]).clicked() {
                        hit = Some(1);
                    }
                    if ui_kit::fit_button(ui, "Yes", &["Yes", "No"]).clicked() {
                        hit = Some(0);
                    }
                });
            });
        });
    match hit {
        Some(0) => {
            acts.push(Action::UnrouteAll);
            false
        }
        Some(1) => false,
        _ => true,
    }
}

impl WorkbenchApp {
    /// Auto Route All...: opens its dialog.
    pub(super) fn open_autoroute_dialog(&mut self) {
        if self.kind_tag() != 2 {
            self.status = "Open a PCB to auto-route".into();
            return;
        }
        self.dialog = Some(Dialog::AutoRoute(AutoRouteOpts::default()));
    }

    /// Route Bus...: opens its dialog.
    pub(super) fn open_bus_dialog(&mut self) {
        if self.kind_tag() != 2 {
            self.status = "Open a PCB to route a bus".into();
            return;
        }
        self.dialog = Some(Dialog::RouteBus(BusOpts::default()));
    }

    /// Un-Route All: opens the yes/no.
    pub(super) fn open_unroute_all_confirm(&mut self) {
        self.dialog = Some(Dialog::ConfirmUnrouteAll);
    }

    /// The dialogs of this file. Returns whether the dialog stays open.
    pub(super) fn board_command_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let shot = self.shot_path.is_some();
        match dialog {
            Dialog::AutoRoute(o) => autoroute_dialog_body(ctx, o, shot, acts),
            Dialog::RouteBus(o) => bus_dialog_body(ctx, o, shot, acts),
            Dialog::ConfirmUnrouteAll => unroute_all_confirm_body(ctx, shot, acts),
            _ => true,
        }
    }

    /// Runs the autoroute on `nets` (empty = all) with `opts`, one undo step, and writes the result
    /// to Messages.
    pub(super) fn run_autoroute(&mut self, nets: Vec<NetId>, opts: AutoRouteOpts) {
        let o = opts.options(nets);
        let res = self.pcb_step(|p| {
            let r = ar2::autoroute2(p, &o, &mut |_| {});
            let changed = r.tracks_added + r.vias_added + r.dropped > 0;
            (r, changed)
        });
        match res {
            None => self.status = "Open a PCB first".into(),
            Some(r) => {
                let text = autoroute_summary(&r);
                self.status = format!("Auto Route: {:.1} % routed", r.completion_pct);
                self.info("Auto Route", text);
            }
        }
    }

    /// Auto Route Selected: the nets of the selection, default options, no dialog.
    pub(super) fn autoroute_selected(&mut self) {
        let Some(nets) = self.selected_board_nets() else { return };
        if nets.is_empty() {
            self.status = "Select components, tracks or vias first".into();
            return;
        }
        self.run_autoroute(nets, AutoRouteOpts::default());
    }

    /// The nets of the selection on the active board, or None when no board is open.
    fn selected_board_nets(&self) -> Option<Vec<NetId>> {
        let id = self.active?;
        let st = self.states.get(&id)?;
        let DocKind::Pcb(p) = &find_doc(&self.ws, id)?.kind else { return None };
        Some(selected_nets(p, &selection::selected(&st.pcb)))
    }

    /// Route Bus: runs the bus of the dialog (one undo step).
    pub(super) fn run_route_bus(&mut self, o: &BusOpts) {
        let res = self.pcb_step(|p| {
            let r = bus_request(p, o).and_then(|req| route_bus(p, &req));
            match r {
                Ok(r) => {
                    let n = r.tracks.len();
                    let text = format!(
                        "Bus routed: {n} track(s), pitch {:.3} mm, width {:.3} mm{}",
                        r.pitch.mm64(),
                        r.width.mm64(),
                        r.warnings.iter().map(|w| format!("; {w}")).collect::<String>()
                    );
                    p.tracks.extend(r.tracks);
                    (Ok(text), n > 0)
                }
                Err(e) => (Err(e), false),
            }
        });
        match res {
            None => self.status = "Open a PCB first".into(),
            Some(Ok(text)) => {
                self.status = text.clone();
                self.info("Route Bus", text);
            }
            Some(Err(e)) => {
                self.status = e.clone();
                self.info("Route Bus", e);
            }
        }
    }

    /// Fanout Selected Components (`bga` false) or BGA Escape Selected Component (`bga` true), with
    /// the default options. One undo step.
    pub(super) fn fanout_selected(&mut self, bga: bool) {
        let Some(id) = self.active else { return };
        let sels: Vec<usize> = self.states.get(&id).map(|s| selected_fps(&selection::selected(&s.pcb))).unwrap_or_default();
        if sels.is_empty() {
            self.status = "Select a component first".into();
            return;
        }
        let opts = FanoutOptions::default();
        let what = if bga { "BGA Escape" } else { "Fanout" };
        let res = self.pcb_step(|p| {
            let mut tracks = 0usize;
            let mut vias = 0usize;
            let mut errs: Vec<String> = vec![];
            for &i in &sels {
                let r = if bga {
                    fanout::bga_escape(p, i, &opts)
                } else {
                    fanout::fanout_component(p, i, &opts)
                };
                match r {
                    Ok(rep) => {
                        tracks += rep.tracks_added;
                        vias += rep.vias_added;
                    }
                    Err(e) => errs.push(e),
                }
            }
            let changed = tracks + vias > 0;
            ((tracks, vias, errs), changed)
        });
        match res {
            None => {}
            Some((tracks, vias, errs)) => {
                let mut text = format!("{what}: {tracks} track(s), {vias} via(s)");
                for e in &errs {
                    text.push_str("; ");
                    text.push_str(e);
                }
                self.status = text.clone();
                self.info(what, text);
            }
        }
    }

    /// Clean Up Tracks: the track clean-up of the board, then the loops of every net (one undo step).
    pub(super) fn clean_up_tracks(&mut self) {
        let res = self.pcb_step(|p| {
            let changes = edit_tracks::clean_tracks(p);
            let mut nets: Vec<NetId> = p.tracks.iter().map(|t| t.net).filter(|n| !n.is_none()).collect();
            nets.sort_by_key(|n| n.0);
            nets.dedup();
            let loops: usize = nets.into_iter().map(|n| edit_tracks::remove_loops(p, n)).sum();
            ((changes, loops), changes + loops > 0)
        });
        match res {
            None => self.status = "Open a PCB first".into(),
            Some((changes, loops)) => {
                let text = format!("Clean Up Tracks: {changes} change(s), {loops} loop track(s) removed");
                self.status = text.clone();
                self.info("Clean Up Tracks", text);
            }
        }
    }

    /// Create xSignals From Selected Components: the two selected components are the ends.
    pub(super) fn create_xsignals_selected(&mut self) {
        let Some(id) = self.active else { return };
        let fps: Vec<usize> = self.states.get(&id).map(|s| selected_fps(&selection::selected(&s.pcb))).unwrap_or_default();
        let des: Vec<String> = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => fps.iter().filter_map(|&i| p.footprints.get(i).map(|f| f.designator.clone())).collect(),
            _ => vec![],
        };
        if des.len() != 2 {
            self.status = "Select two components first".into();
            return;
        }
        let res = self.pcb_step(|p| match xsignals::create_xsignals(p, &des[0], &des[1]) {
            Ok(names) => {
                let n = names.len();
                (Ok(names), n > 0)
            }
            Err(e) => (Err(e), false),
        });
        match res {
            None => {}
            Some(Ok(names)) => {
                let text = format!("xSignals created: {}", names.join(", "));
                self.status = format!("{} xSignal(s) created", names.len());
                self.info("xSignals", text);
            }
            Some(Err(e)) => {
                self.status = e.clone();
                self.info("xSignals", e);
            }
        }
    }

    /// Via Groups... (Stitching or Shielding): the list of the groups of `kind`, to remove one of them.
    pub(super) fn open_via_groups_list(&mut self, kind: GroupKind) {
        let Some(id) = self.active else {
            self.status = "Open a PCB first".into();
            return;
        };
        let _ = id;
        let items = self.via_group_items(kind);
        if items.is_empty() {
            self.status = format!("No {} group on this board", kind.label());
            return;
        }
        self.dialog = Some(Dialog::ViaGroups { kind, items, sel: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_route_defaults_match_the_core() {
        let d = AutoRouteOpts::default();
        let c = ar2::Options::default();
        assert_eq!(d.passes, c.passes);
        assert_eq!(d.protect, c.protect_existing);
        assert_eq!(d.alternate, c.alternate_dirs);
        assert!((d.via_cost_mm - c.via_cost_mm).abs() < 1e-12);
        assert!((d.time_s - 60.0).abs() < 1e-9);
    }

    #[test]
    fn options_clamp_passes_and_keep_the_nets() {
        let o = AutoRouteOpts {
            passes: 99,
            time_s: 0.0,
            ..AutoRouteOpts::default()
        }
        .options(vec![NetId(3)]);
        assert_eq!(o.passes, 40);
        assert_eq!(o.nets, vec![NetId(3)]);
        assert!(o.time_limit.is_some_and(|t| t >= Duration::from_millis(100)));
    }

    #[test]
    fn pin_lists_split_on_commas_and_spaces() {
        assert_eq!(pin_list("1, 2 3,,4"), ["1", "2", "3", "4"]);
        assert!(pin_list("  ").is_empty());
    }

    #[test]
    fn bus_request_needs_two_equal_pin_lists_and_a_copper_layer() {
        let pcb = Pcb::default();
        let base = BusOpts {
            from: "U1".into(),
            to: "U2".into(),
            from_pins: "1 2".into(),
            to_pins: "1".into(),
            ..BusOpts::default()
        };
        assert!(bus_request(&pcb, &base).unwrap_err().contains("same, non-zero length"));
        let no_layer = BusOpts {
            layer: "Silkscreen Top".into(),
            to_pins: "1 2".into(),
            ..base.clone()
        };
        assert!(bus_request(&pcb, &no_layer).is_err());
        let no_part = BusOpts { to_pins: "1 2".into(), ..base };
        assert!(bus_request(&pcb, &no_part).unwrap_err().contains("No footprint"));
    }

    #[test]
    fn selected_nets_of_tracks_and_skip_none() {
        let mut pcb = Pcb::default();
        let gnd = pcb.add_net("GND", "Default");
        let sig = pcb.add_net("SIG", "Default");
        pcb.tracks.push(crate::model::Track {
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm(0), Nm(0)], [Nm(1_000_000), Nm(0)]],
            net: sig,
            locked: false,
        });
        pcb.tracks.push(crate::model::Track {
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm(0), Nm(0)], [Nm(1_000_000), Nm(0)]],
            net: gnd,
            locked: false,
        });
        let sels = [PcbSel::Track(0), PcbSel::Track(1), PcbSel::Track(0), PcbSel::Fp(7)];
        let got = selected_nets(&pcb, &sels);
        assert_eq!(got.len(), 2);
        assert!(got.contains(&gnd) && got.contains(&sig));
        assert!(selected_nets(&pcb, &[PcbSel::None]).is_empty());
    }

    #[test]
    fn summary_lists_the_open_connections() {
        let r = ar2::Report {
            total: 4,
            routed: 3,
            completion_pct: 75.0,
            unrouted: vec!["U1.2 to R1.1 on GND".into()],
            tracks_added: 5,
            vias_added: 1,
            length_mm: 12.5,
            iterations: 2,
            ..Default::default()
        };
        let text = autoroute_summary(&r);
        assert!(text.starts_with("Routed 3 of 4 connection(s) (75.0 %)"));
        assert!(text.contains("; open: U1.2 to R1.1 on GND"));
    }
}
