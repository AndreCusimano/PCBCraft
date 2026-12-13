//! Dockable panels: the left and right docks, split views and extra windows.

use super::*;
use crate::sheet::sheet_links;

/// A dockable panel. Every panel can sit in the left or the right dock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pane {
    Projects,
    Pcb,
    Properties,
    Messages,
    Components,
    ViewConfig,
    /// The General libraries of this computer.
    General,
    /// The parameters of the open schematic or board: automatic, standard project and custom ones
    /// (`parameters_pane.rs`).
    Parameters,
}

/// Older name, still used by menus and actions.
pub(super) type RightTab = Pane;

impl Pane {
    pub(super) const ALL: [Pane; 8] = [
        Pane::Projects,
        Pane::Pcb,
        Pane::Properties,
        Pane::Messages,
        Pane::Components,
        Pane::ViewConfig,
        Pane::General,
        Pane::Parameters,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Pane::Projects => "Projects",
            Pane::Pcb => "PCB",
            Pane::Properties => "Properties",
            Pane::Messages => "Messages",
            Pane::Components => "Components",
            Pane::ViewConfig => "View Configuration",
            Pane::General => "General",
            Pane::Parameters => "Parameters",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Side {
    #[default]
    Left,
    Right,
}

impl Side {
    pub(super) fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }

    pub(super) fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }
}

/// Smallest height (px) a stacked panel gets when its divider is dragged.
pub(super) const MIN_PANE_H: f32 = 60.0;

/// One side of the window: all its panels in icon order (from the top of the rail down), the
/// panels that are open, and the weight of each panel (see `Dock::shares`).
#[derive(Clone)]
pub(super) struct Dock {
    pub(super) panes: Vec<Pane>,
    pub(super) open: Vec<Pane>,
    /// Weight of each panel of this side that has been shown. It is kept while the panel is
    /// closed, so a panel that opens again comes back with the room it had.
    pub(super) weights: Vec<(Pane, f32)>,
    /// The panels open the last time this side had any open: the rail's menu button brings them back.
    pub(super) last_open: Vec<Pane>,
}

impl Dock {
    pub(super) fn new(panes: Vec<Pane>, open: Vec<Pane>) -> Dock {
        Dock {
            panes,
            open,
            weights: vec![],
            last_open: vec![],
        }
    }

    pub(super) fn contains(&self, p: Pane) -> bool {
        self.panes.contains(&p)
    }

    /// Whether the panel is open (its icon is lit), whether or not it can be shown now.
    pub(super) fn is_open(&self, p: Pane) -> bool {
        self.open.contains(&p)
    }

    /// The open panels that can be shown now, in icon order: these are stacked in the section.
    pub(super) fn visible(&self, available: impl Fn(Pane) -> bool) -> Vec<Pane> {
        self.panes.iter().copied().filter(|p| self.is_open(*p) && available(*p)).collect()
    }

    pub(super) fn weight_of(&self, p: Pane) -> Option<f32> {
        self.weights.iter().find(|(x, _)| *x == p).map(|(_, w)| *w)
    }

    fn set_weight(&mut self, p: Pane, w: f32) {
        match self.weights.iter_mut().find(|(x, _)| *x == p) {
            Some(slot) => slot.1 = w,
            None => self.weights.push((p, w)),
        }
    }

    /// Remembers the open panels while there are any (see `last_open`).
    pub(super) fn remember_open(&mut self) {
        if !self.open.is_empty() {
            self.last_open = self.open.clone();
        }
    }

    /// Height shares (summing to 1) of the stacked panels `vis` in a section `room` px high. A
    /// panel shown for the first time gets the mean weight of the stacked panels (1 when there are
    /// none). The others keep their weights, so their proportions do not change when a panel
    /// opens or closes; a panel that opens again keeps the weight it had.
    pub(super) fn shares(&mut self, vis: &[Pane], room: f32) -> Vec<f32> {
        let known: Vec<f32> = vis.iter().filter_map(|p| self.weight_of(*p)).collect();
        let mean = if known.is_empty() {
            1.0
        } else {
            known.iter().sum::<f32>() / known.len() as f32
        };
        for p in vis {
            if self.weight_of(*p).is_none() {
                self.set_weight(*p, mean);
            }
        }
        let w: Vec<f32> = vis.iter().map(|p| self.weight_of(*p).unwrap_or(mean)).collect();
        fair_shares(&w, room)
    }

    /// After the divider under `vis[i]` moved: the two panels next to it take the new proportion
    /// between them, and their weights keep the same sum. `shares` are the shares after the drag.
    pub(super) fn set_pair(&mut self, vis: &[Pane], i: usize, shares: &[f32]) {
        let (a, b) = (vis[i], vis[i + 1]);
        let sum = shares[i] + shares[i + 1];
        if sum <= 0.0 {
            return;
        }
        let pair = self.weight_of(a).unwrap_or(1.0) + self.weight_of(b).unwrap_or(1.0);
        let wa = pair * shares[i] / sum;
        self.set_weight(a, wa);
        self.set_weight(b, pair - wa);
    }

    /// The rail's menu button on a closed side: the panels open the last time this side had any
    /// come back, with their weights. When none of them can be shown now, the first panel that can
    /// be shown opens as well (the old behaviour, for a side with nothing remembered).
    pub(super) fn reopen_picks(&self, available: impl Fn(Pane) -> bool) -> Vec<Pane> {
        let mut picks: Vec<Pane> = self.panes.iter().copied().filter(|p| self.last_open.contains(p)).collect();
        if !picks.iter().any(|p| available(*p)) {
            picks.extend(self.panes.iter().copied().find(|p| available(*p)));
        }
        picks
    }
}

/// Shares (summing to 1) of the weights `w` in a section `room` px high. No panel gets less than
/// `MIN_PANE_H` when the section is high enough for that: a panel that would get less is held at
/// the minimum, and the others share what is left in proportion to their weights.
pub(super) fn fair_shares(w: &[f32], room: f32) -> Vec<f32> {
    let n = w.len();
    if n == 0 {
        return vec![];
    }
    let min = MIN_PANE_H / room.max(1.0);
    if min * n as f32 >= 1.0 {
        return vec![1.0 / n as f32; n];
    }
    let mut pinned = vec![false; n];
    loop {
        let free = (0..n).filter(|i| !pinned[*i]).map(|i| w[i]).sum::<f32>().max(1e-9);
        let left = 1.0 - min * pinned.iter().filter(|p| **p).count() as f32;
        let s: Vec<f32> = (0..n).map(|i| if pinned[i] { min } else { w[i] / free * left }).collect();
        let mut again = false;
        for i in 0..n {
            if !pinned[i] && s[i] < min {
                pinned[i] = true;
                again = true;
            }
        }
        if !again {
            return s;
        }
    }
}

/// Moves the divider under panel `i` by `dy` px in a section `room` px high: panels `i` and
/// `i + 1` trade height, and neither goes below `MIN_PANE_H` (or half of the pair, when smaller).
pub(super) fn drag_divider(shares: &mut [f32], i: usize, dy: f32, room: f32) {
    let pair = (shares[i] + shares[i + 1]) * room;
    let lo = MIN_PANE_H.min(pair * 0.5);
    let top = (shares[i] * room + dy).clamp(lo, pair - lo);
    shares[i] = top / room;
    shares[i + 1] = (pair - top) / room;
}

/// The docks from the saved preferences. `layout` = (panel name, side 0 = left / 1 = right, old
/// group); the order of the list is the icon order of each side, and the old group is ignored.
/// `open` = the names of the open panels; `None` in older files, where the first panel of each
/// old group is open (the left dock only when `left_open`). The older `dock_right` list is used
/// when there is no layout. Panels missing from the layout get their default place. `weights` =
/// (panel name, weight) and `last_open` = the open panel names of each side (left, right), as saved.
pub(super) fn default_docks(
    layout: &[(String, u8, u8)],
    open: Option<&[String]>,
    right_names: &[String],
    left_open: bool,
    weights: &[(String, f32)],
    last_open: &[Vec<String>],
) -> [Dock; 2] {
    let mut groups: [[Vec<Pane>; 2]; 2] = Default::default();
    for (name, side, group) in layout {
        if let Some(p) = Pane::ALL.into_iter().find(|p| p.name() == name) {
            if !groups.iter().flatten().any(|g| g.contains(&p)) {
                groups[(*side as usize).min(1)][(*group as usize).min(1)].push(p);
            }
        }
    }
    for p in Pane::ALL {
        if !groups.iter().flatten().any(|g| g.contains(&p)) {
            let right = if layout.is_empty() {
                right_names.iter().any(|n| n == p.name())
            } else {
                matches!(p, Pane::Properties | Pane::Messages | Pane::Components | Pane::ViewConfig | Pane::Parameters)
            };
            groups[right as usize][0].push(p);
        }
    }
    let named = |n: &str| Pane::ALL.into_iter().find(|p| p.name() == n);
    [0, 1].map(|si| {
        let panes: Vec<Pane> = groups[si].iter().flatten().copied().collect();
        let open: Vec<Pane> = match open {
            Some(names) => panes.iter().copied().filter(|p| names.iter().any(|n| n == p.name())).collect(),
            None => groups[si].iter().filter_map(|g| g.first().copied()).filter(|_| si == 1 || left_open).collect(),
        };
        let mut dock = Dock::new(panes, open);
        // weights are only kept for the panels of this side; a weight must be a positive number
        for (n, w) in weights {
            if let Some(p) = named(n).filter(|p| dock.contains(*p)) {
                if w.is_finite() && *w > 0.0 && dock.weight_of(p).is_none() {
                    dock.weights.push((p, *w));
                }
            }
        }
        dock.last_open = last_open.get(si).map_or_else(Vec::new, |names| names.iter().filter_map(|n| named(n)).collect());
        dock
    })
}

/// Two documents side by side (or one above the other) in the editor area.
#[derive(Clone, Copy)]
pub(super) struct Split {
    pub(super) docs: [u64; 2],
    pub(super) side_by_side: bool,
    /// Share of the room (without the gap) that the first half takes; 0.5 = equal halves.
    pub(super) frac: f32,
}

/// Gap between the two halves of a split view.
pub(super) const SPLIT_GAP: f32 = 4.0;
/// Width of the grab area of the divider (wider than the gap, so it is easy to hit).
const SPLIT_GRAB: f32 = 8.0;
/// Smallest width or height a half of a split view may be shrunk to.
const SPLIT_MIN_PX: f32 = 120.0;

/// Clamps the share of the first half so that each half keeps at least `SPLIT_MIN_PX` (or half the
/// room, when the room is too small for that). `avail` = the room without the gap.
pub(super) fn clamp_split_frac(frac: f32, avail: f32) -> f32 {
    if !frac.is_finite() || avail <= 0.0 {
        return 0.5;
    }
    let lo = (SPLIT_MIN_PX.min(avail * 0.5) / avail).min(0.5);
    frac.clamp(lo, 1.0 - lo)
}

/// The two halves of a split view inside `area`: the first half (left or top) takes `frac` of the
/// room left after the gap; each half keeps its minimum size.
pub(super) fn split_rects(area: Rect, side_by_side: bool, frac: f32, gap: f32) -> [Rect; 2] {
    let total = if side_by_side { area.width() } else { area.height() };
    let avail = (total - gap).max(0.0);
    let first = avail * clamp_split_frac(frac, avail);
    let second = (avail - first).max(0.0);
    if side_by_side {
        let h = area.height();
        [
            Rect::from_min_size(area.min, vec2(first, h)),
            Rect::from_min_size(pos2(area.min.x + first + gap, area.min.y), vec2(second, h)),
        ]
    } else {
        let w = area.width();
        [
            Rect::from_min_size(area.min, vec2(w, first)),
            Rect::from_min_size(pos2(area.min.x, area.min.y + first + gap), vec2(w, second)),
        ]
    }
}

/// The share of the room that puts the divider's centre at pointer position `p` (clamped as above).
pub(super) fn split_frac_at(area: Rect, side_by_side: bool, p: egui::Pos2, gap: f32) -> f32 {
    let (start, along) = if side_by_side { (area.min.x, p.x) } else { (area.min.y, p.y) };
    let total = if side_by_side { area.width() } else { area.height() };
    let avail = (total - gap).max(0.0);
    if avail <= 0.0 {
        return 0.5;
    }
    clamp_split_frac((along - start - gap * 0.5) / avail, avail)
}

/// What each window shows: its document tabs, docks and split. The first window's view
/// lives in the app's own fields; other windows keep theirs here and swap it in to draw.
pub(super) struct WinView {
    pub(super) tabs: Vec<u64>,
    pub(super) active: Option<u64>,
    pub(super) focus: Focus,
    pub(super) docks: [Dock; 2],
    pub(super) split: Option<Split>,
    pub(super) last_title: String,
}

pub(super) struct ExtraWindow {
    pub(super) vid: egui::ViewportId,
    pub(super) view: WinView,
    /// Where the window opens (screen points); taken by the first frame, so a moved window stays where it is.
    pub(super) at: Option<egui::Pos2>,
}

impl WorkbenchApp {
    // ------------------------------------------------------------ docks

    pub(super) fn pane_side(&self, p: Pane) -> Side {
        if self.docks[1].contains(p) {
            Side::Right
        } else {
            Side::Left
        }
    }

    /// Whether the panel's content applies right now (PCB panels need an open board, the document panels
    /// need an open document). A panel that does not apply still opens: it shows `pane_note` instead.
    pub(super) fn pane_available(&self, p: Pane) -> bool {
        match p {
            Pane::Projects | Pane::General | Pane::Messages => true,
            Pane::Pcb => self.kind_tag() == 2,
            // The schematic has its own View Configuration (Object Visibility).
            Pane::ViewConfig => matches!(self.kind_tag(), 1 | 2),
            // Always available: it shows the project of the active document (or the selected one), and says
            // "No project open" when there is none.
            Pane::Parameters => true,
            _ => self.active.is_some(),
        }
    }

    /// Every side icon can be clicked, whatever the active document: its panel opens and closes as usual.
    pub(super) fn icon_enabled(&self, _p: Pane) -> bool {
        true
    }

    /// The short note a panel shows, centred, when its content does not apply to the active document.
    pub(super) fn pane_note(p: Pane) -> &'static str {
        match p {
            Pane::Pcb => "PCB panel: open a board to see its nets and components",
            Pane::ViewConfig => "View Configuration: open a schematic or a board to change its view settings",
            Pane::Properties => "Properties: open a document to see its properties",
            Pane::Components => "Components: open a schematic or a board to see its components",
            _ => "Nothing to show here: open a document first",
        }
    }

    /// Whether the panel is open (its icon is lit). An open panel that can't be shown now (no
    /// document for Properties, say) stays open and is drawn when it can.
    pub(super) fn pane_open(&self, p: Pane) -> bool {
        self.docks[self.pane_side(p).index()].is_open(p)
    }

    /// The open panels of a side that can be shown now, in icon order: they are stacked from the top.
    pub(super) fn visible_panes(&self, side: Side) -> Vec<Pane> {
        self.docks[side.index()].visible(|p| self.icon_enabled(p))
    }

    pub(super) fn show_pane(&mut self, p: Pane) {
        let di = self.pane_side(p).index();
        if !self.docks[di].is_open(p) {
            self.docks[di].open.push(p);
        }
        self.save_dock_layout();
    }

    pub(super) fn hide_pane(&mut self, p: Pane) {
        let di = self.pane_side(p).index();
        self.docks[di].open.retain(|x| *x != p);
        self.save_dock_layout();
    }

    pub(super) fn move_pane(&mut self, p: Pane, to: Side) {
        if self.pane_side(p) == to {
            return;
        }
        let show = self.pane_open(p) || self.icon_enabled(p);
        relocate(&mut self.docks, p, to, None, show);
        self.save_dock_layout();
    }

    /// Drag and drop of a rail icon: the panel moves to the place but keeps its open state.
    pub(super) fn drop_pane(&mut self, p: Pane, to: Side, index: usize) {
        let show = self.pane_open(p);
        relocate(&mut self.docks, p, to, Some(index), show);
        self.save_dock_layout();
    }

    /// The rail's menu button on a closed side: the panels open the last time that side had any
    /// open come back, each with the weight it had (see `Dock::reopen_picks`).
    pub(super) fn reopen_side(&mut self, side: Side) {
        let picks = self.docks[side.index()].reopen_picks(|p| self.icon_enabled(p));
        for p in picks {
            if !self.docks[side.index()].is_open(p) {
                self.docks[side.index()].open.push(p);
            }
        }
        self.save_dock_layout();
    }

    pub(super) fn save_dock_layout(&mut self) {
        for d in self.docks.iter_mut() {
            d.remember_open();
        }
        self.prefs.dock_right = self.docks[1].panes.iter().map(|p| p.name().to_string()).collect();
        let mut layout = vec![];
        for (si, d) in self.docks.iter().enumerate() {
            for p in &d.panes {
                layout.push((p.name().to_string(), si as u8, 0));
            }
        }
        self.prefs.dock_layout = layout;
        self.prefs.dock_open = Some(self.docks.iter().flat_map(|d| d.open.iter().map(|p| p.name().to_string())).collect());
        self.prefs.dock_weights = self
            .docks
            .iter()
            .flat_map(|d| d.weights.iter().map(|(p, w)| (p.name().to_string(), *w)))
            .collect();
        self.prefs.dock_last_open = self.docks.iter().map(|d| d.last_open.iter().map(|p| p.name().to_string()).collect()).collect();
        if self.shot_path.is_none() {
            self.prefs.save();
        }
    }

    pub(super) fn dock_body(&mut self, ui: &mut egui::Ui, p: Pane, acts: &mut Vec<Action>) -> String {
        let mut footer = String::new();
        if !self.pane_available(p) {
            ui.centered_and_justified(|ui| ui.weak(Self::pane_note(p)));
            return footer;
        }
        match p {
            Pane::Projects => self.projects_panel(ui, acts),
            Pane::Pcb => {
                if let Some(id) = self.active {
                    self.state(id);
                    let st = self.states.get_mut(&id).unwrap();
                    if let Some(Document {
                        kind: DocKind::Pcb(pcb_doc), ..
                    }) = find_doc(&self.ws, id)
                    {
                        let out = pcb::pcb_panel_ui(ui, pcb_doc, &mut st.pcb, &self.lib, &mut self.prefs.table_columns);
                        if let Some((ids, on)) = out.lock {
                            acts.push(Action::SetFootprintsLocked(ids, on));
                        }
                        if let Some(designators) = out.replace {
                            acts.push(Action::ReplaceComponent { doc: id, designators });
                        }
                    }
                }
            }
            // The Components panel sizes its table to the pane height itself (no outer scroll).
            Pane::Components => self.components_panel(ui, acts),
            // The Messages table fills the pane's height and scrolls inside (no outer scroll area).
            Pane::Messages => self.messages_panel(ui, acts),
            Pane::General => self.general_panel(ui),
            Pane::Parameters => self.parameters_panel(ui),
            _ => {
                // Properties scrolls sideways too: a pane narrower than the property grid scrolls, the controls keep their width.
                let area = if matches!(p, Pane::Properties) {
                    egui::ScrollArea::both()
                } else {
                    egui::ScrollArea::vertical()
                };
                area.id_salt(("dock_scroll", p.name())).auto_shrink([false, false]).show(ui, |ui| match p {
                    Pane::ViewConfig => {
                        if let Some(id) = self.active {
                            self.state(id);
                            let st = self.states.get_mut(&id).unwrap();
                            if let Some(Document {
                                kind: DocKind::Pcb(pcb_doc), ..
                            }) = find_doc_mut(&mut self.ws, id)
                            {
                                if pcb::view_config_ui(ui, pcb_doc, &mut st.pcb) {
                                    st.modified = true;
                                    st.pcb.edit_gen += 1;
                                    self.uids_dirty = true;
                                }
                            } else if matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Sheet(_))) {
                                // A schematic: its Object Visibility (view state only, the sheet is not changed).
                                crate::sheet::obj_kind::view_config_ui(ui, &mut st.sheet);
                            }
                        }
                    }
                    _ => footer = self.properties_pane(ui, acts),
                });
            }
        }
        footer
    }

    pub(super) fn properties_pane(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) -> String {
        let footer = String::new();
        let Some(id) = self.active else { return footer };
        // A library document (Symbols, Footprints): the properties of its canvas's selection.
        if let Some(Document { kind: DocKind::LibDoc(r), .. }) = find_doc(&self.ws, id) {
            let view = r.view;
            match self.lib_docs.get_mut(&id) {
                Some(st) => view_lib_docs::properties_ui(ui, st, view),
                None => {
                    ui.weak("Open the document to see its properties.");
                }
            }
            return footer;
        }
        // Task 2: the Library row of the selected part or footprint (its status, computed before the borrows below).
        let lib_row = self.lib_row_of(id);
        let fp_choices = self.board_footprint_choices(id);
        let fp_bom_type = self.board_fp_bom_type(id);
        let fp_multi = self.board_multi_fp_feed(id);
        let board_docs = pcb::props_board::doc_links(&self.ws, id);
        let lib_pi = project_of(&self.ws, id);
        let asm_paths = self.asm_paths(id);
        let asm_base = crate::project::assembly_ops::base_dir(self.ws_path.as_deref());
        // The linked schematic part of the selected footprint: its pad pins and variant state (board Properties).
        let part_feed = match (self.states.get(&id).map(|s| s.pcb.sel), find_doc(&self.ws, id)) {
            (Some(sel), Some(Document { kind: DocKind::Pcb(b), .. })) => pcb::props_component::part_feed(&self.ws, lib_pi, &self.lib, b, sel),
            _ => Default::default(),
        };
        self.part_props_feed(id);
        self.state(id);
        let ds = self.states.get_mut(&id).unwrap();
        ds.sheet.lib_row = lib_row.clone();
        ds.pcb.lib_row = lib_row.clone();
        ds.pcb.fp_choices = fp_choices;
        ds.pcb.fp_bom_type = fp_bom_type;
        ds.pcb.fp_multi = fp_multi;
        ds.pcb.board_docs = board_docs;
        ds.pcb.part_feed = part_feed;
        // The page settings are read here too: the Properties pane is drawn before the editor of this frame.
        crate::sheet::title_block::sync_state(&self.ws, id, &mut ds.sheet);
        crate::sheet::title_block::sync_choices(&self.ws, &self.lib.dir, id, &mut ds.sheet);
        crate::sheet::sync_other_designators(&self.ws, id, &mut ds.sheet);
        let Some(doc) = find_doc_mut(&mut self.ws, id) else { return footer };
        // The schematic's length unit is the app's `sheet_inch` (the Units choice of the Document Options changes it).
        let mut sheet_mm = !self.sheet_inch;
        let changed = match &mut doc.kind {
            DocKind::Sheet(s) => sheet::properties_ui(ui, s, &mut ds.sheet, &mut sheet_mm),
            DocKind::Pcb(p) => {
                let c = pcb::properties_ui(ui, p, &mut ds.pcb, &mut self.units_mm, &mut self.prefs.table_columns);
                if c {
                    ds.pcb.edit_gen += 1;
                    pcb::reconcile_shape(p, &mut ds.pcb);
                }
                c
            }
            DocKind::Script(text) => {
                ui.label(ui_kit::bold_text("Script"));
                ui.separator();
                ui_kit::prop_row(ui, "Lines", |ui| ui.label(text.lines().count().to_string()));
                ui_kit::prop_row(ui, "Characters", |ui| ui.label(text.chars().count().to_string()));
                ui.add_space(6.0);
                if ui_kit::fit_button(ui, "Run Script", &["Run Script"]).clicked() {
                    acts.push(Action::RunScript);
                }
                false
            }
            DocKind::Bom => {
                ui.label(ui_kit::bold_text("Bill of Materials"));
                ui.separator();
                ui.label("Lists every component on the project's schematics, grouped by value.");
                ui.add_space(6.0);
                if ui_kit::fit_button(ui, "Export CSV", &["Export CSV"]).clicked() {
                    acts.push(Action::BomExport);
                }
                false
            }
            DocKind::Assembly(a) => view_assembly::assembly_properties(ui, a, &mut ds.pcb.asm, &asm_paths, &asm_base),
            // Other documents have no Properties content here
            _ => false,
        };
        self.sheet_inch = !sheet_mm;
        // The Library row's Update: the app runs it (a confirmation first over local edits).
        let lib_clicked = std::mem::take(&mut ds.sheet.lib_update) | std::mem::take(&mut ds.pcb.lib_update);
        if let (true, Some(row), Some(pi)) = (lib_clicked, lib_row, lib_pi) {
            acts.push(Action::LibUpdate { pi, row });
        }
        // The Footprint combo of the Properties pane: the app switches the footprint.
        if let Some((uid, name)) = ds.pcb.fp_pick.take() {
            acts.push(Action::SwapFootprint { id, uid, name });
        }
        // The Type row of a board component: the app sets the linked schematic part's type.
        if let Some((uid, ty)) = ds.pcb.fp_type_pick.take() {
            acts.push(Action::SetFootprintBomType { id, uid, ty });
        }
        // Edit in Footprint (board component) and the Variant row: the library footprint, and the variant's State.
        if let Some(name) = ds.pcb.part_req.edit_fp.take() {
            acts.push(Action::EditFootprintInLibrary(name));
        }
        if let Some((name, des, pick)) = ds.pcb.part_req.variant.take() {
            if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                let r = match pick {
                    pcb::props_component::VariantPick::Fit(v) => self.ws.projects[pi].set_fitted(&name, &des, v),
                    pcb::props_component::VariantPick::Alt(a) => self.ws.projects[pi].set_variant_alternate(&name, &des, a),
                };
                match r {
                    Ok(()) => ds.modified = true,
                    Err(e) => self.status = e,
                }
            }
        }
        // The multi-footprint form's Footprint and Type rows: the app changes all of them.
        // The Board section's document links (Name, Stack-up, Rules, Browse): applied to the workspace here.
        let mut browse = false;
        if let Some(req) = ds.pcb.board_docs.req.take() {
            browse = req == pcb::props_board::BoardDocReq::BrowseDrc;
            match pcb::props_board::apply_doc_request(&mut self.ws, id, req) {
                Ok(true) => {
                    ds.modified = true;
                    ds.pcb.edit_gen += 1;
                }
                Ok(false) => {}
                Err(e) => self.status = e,
            }
        }
        if browse {
            acts.push(Action::Drc);
        }
        if let Some(req) = ds.pcb.fp_multi_req.take() {
            acts.push(Action::MultiFootprint { id, req });
        }
        let import = ds.sheet.template_import.take();
        if changed {
            ds.modified = true;
            ds.pcb.edit_gen += 1;
            self.uids_dirty = true;
        }
        // A library template the project does not have yet: it is copied in and becomes the sheet's template.
        if let Some(name) = import {
            if let Err(e) = self.import_sheet_template(id, &name) {
                self.status = e;
            }
        }
        footer
    }

    /// The open panels of a side, stacked from the top in icon order with a divider between each
    /// pair. The height is shared equally (see `Dock::shares`); dragging a divider trades height
    /// between the two panels next to it.
    pub(super) fn dock_ui(&mut self, ui: &mut egui::Ui, side: Side, acts: &mut Vec<Action>) {
        let di = side.index();
        let vis = self.visible_panes(side);
        if vis.is_empty() {
            return;
        }
        // Panels are laid out by exact heights; item spacing would push the body past the panel.
        ui.spacing_mut().item_spacing.y = 0.0;
        let total = ui.available_height();
        let gap = 6.0;
        let n = vis.len();
        let room = (total - gap * (n - 1) as f32).max(1.0);
        let mut shares = self.docks[di].shares(&vis, room);
        for i in 0..n {
            self.dock_panel(ui, side, vis[i], room * shares[i], acts);
            if i + 1 == n {
                break;
            }
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), gap), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if resp.dragged() {
                drag_divider(&mut shares, i, resp.drag_delta().y, room);
                self.docks[di].set_pair(&vis, i, &shares);
            }
            let col = if resp.hovered() || resp.dragged() { pal::ACCENT } else { pal::BORDER };
            ui.painter()
                .line_segment([pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)], Stroke::new(1.0_f32, col));
        }
    }

    /// One panel of a section: title header (menu, close), the body and the Properties footer.
    fn dock_panel(&mut self, ui: &mut egui::Ui, side: Side, sel: Pane, h: f32, acts: &mut Vec<Action>) {
        let di = side.index();
        let w = ui.available_width();
        ui.allocate_ui(vec2(w, h), |ui| {
            ui.set_min_size(vec2(w, h));
            ui.set_max_height(h);
            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
            ui.push_id(("dock_panel", di, sel.name()), |ui| {
                let action = ui_kit::panel_header(ui, sel.name(), matches!(sel, Pane::Projects | Pane::General));
                match (action, sel) {
                    (HeaderAction::CollapseAll, Pane::General) => view_general::set_all_open(ui.ctx(), false, &self.libs.names),
                    (HeaderAction::ExpandAll, Pane::General) => view_general::set_all_open(ui.ctx(), true, &self.libs.names),
                    (HeaderAction::CollapseAll, _) => self.collapse_all_tree(),
                    (HeaderAction::ExpandAll, _) => self.expand_all_tree(),
                    _ => {}
                }
                ui.add_space(4.0);

                let footer_h = 0.0; // the Properties footer line ("1 object is selected") is gone
                let body_h = (h - 26.0 - 4.0).max(40.0);
                let (brect, _) = ui.allocate_exact_size(vec2(w, body_h), Sense::hover());
                ui.painter()
                    .rect(brect, 4.0, pal::BG, Stroke::new(1.0_f32, pal::PANEL_LINE), StrokeKind::Inside);
                let inner = brect.shrink(PANEL_PAD);
                let content = Rect::from_min_max(inner.min, pos2(inner.max.x, inner.max.y - footer_h));
                let mut footer = String::new();
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
                child.set_clip_rect(content.intersect(ui.clip_rect()));
                child.push_id(("dock_body", di), |ui| footer = self.dock_body(ui, sel, acts));
                if footer_h > 0.0 {
                    ui.painter().text(
                        pos2(inner.left() + 2.0, inner.bottom() - footer_h / 2.0),
                        Align2::LEFT_CENTER,
                        footer,
                        FontId::proportional(13.0),
                        pal::TEXT,
                    );
                }
            });
        });
    }

    // ------------------------------------------------------------ split and windows

    pub(super) fn split_with(&mut self, id: u64, side_by_side: bool) {
        let other = match self.active {
            Some(a) if a != id => Some(a),
            _ => self.tabs.iter().copied().find(|t| *t != id),
        };
        match other {
            Some(o) => {
                if !self.tabs.contains(&id) {
                    self.tabs.push(id);
                }
                // an existing split keeps where its divider is (new orientation or new documents)
                let frac = self.split.map_or(0.5, |s| s.frac);
                self.split = Some(Split {
                    docs: [o, id],
                    side_by_side,
                    frac,
                });
                self.active = Some(id);
            }
            None => self.status = "Open a second document to split the view".into(),
        }
    }

    /// Moves a document into a new window of its own.
    pub(super) fn new_window(&mut self, id: u64) {
        self.new_window_at(id, None);
    }

    /// As `new_window`, the window opening at screen point `at` when known (a tab dropped out of the bar).
    pub(super) fn new_window_at(&mut self, id: u64, at: Option<egui::Pos2>) {
        if find_doc(&self.ws, id).is_none() {
            return;
        }
        self.tabs.retain(|t| *t != id);
        if self.split.is_some_and(|s| s.docs.contains(&id)) {
            self.split = None;
        }
        if self.active == Some(id) {
            self.active = self.tabs.last().copied();
        }
        self.state(id);
        let n = self.next_win;
        self.next_win += 1;
        self.windows.push(ExtraWindow {
            vid: egui::ViewportId::from_hash_of(("doc_window", n)),
            view: WinView {
                tabs: vec![id],
                active: Some(id),
                focus: Focus::Editor,
                docks: self.docks.clone(),
                split: None,
                last_title: String::new(),
            },
            at,
        });
        self.status = "Opened the document in a new window".into();
    }

    pub(super) fn swap_view(&mut self, i: usize) {
        let v = &mut self.windows[i].view;
        std::mem::swap(&mut self.tabs, &mut v.tabs);
        std::mem::swap(&mut self.active, &mut v.active);
        std::mem::swap(&mut self.focus, &mut v.focus);
        std::mem::swap(&mut self.docks, &mut v.docks);
        std::mem::swap(&mut self.split, &mut v.split);
        std::mem::swap(&mut self.last_title, &mut v.last_title);
    }

    // ------------------------------------------------------------ editor area

    /// One document's editor.
    pub(super) fn editor_ui(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) {
        // a library item opened for editing has the Library bar above its editor
        if self.library_edit_bar(ui, id) {
            return;
        }
        let script_font = self.prefs.script_font;
        let line_numbers = self.prefs.line_numbers;
        let units_mm = self.units_mm;
        let sheet_mm = !self.sheet_inch;
        let editor_h = ui.available_height().max(40.0);
        if find_doc(&self.ws, id).is_none() {
            return;
        }
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), editor_h));
        if matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Bom)) {
            padded(ui, editor_h, |ui| self.bom_view(ui, id, acts));
        } else {
            self.state(id);
            self.asm_prepare(id);
            // The 3D bodies of the parts not mounted in the project's active variant are left out.
            // (The context of this board, as the assemblies that hold it use: they share its meshes.)
            let mut mctx = self.board_model_ctx(id);
            // The editor draws without waiting for model files (see `model_paths::Loader`).
            mctx.nonblocking = true;
            // The active variant's Types of the sheet's parts (drawn as the cross, see `Sheet::bom_type_of`).
            let vcur = crate::project::lookup::project_of_doc(&self.ws, id).and_then(|p| p.current_variant_def().cloned());
            // The schematic pin names of the board's pads (cached per board edit), for the names on the copper.
            let pin_pi = project_of(&self.ws, id);
            if let (Some(Document { kind: DocKind::Pcb(b), .. }), Some(st)) = (find_doc(&self.ws, id), self.states.get_mut(&id)) {
                pcb::copper_names::refresh_pins(&mut st.pcb.copper_pins, &self.ws, pin_pi, &self.lib, b, st.pcb.edit_gen);
            }
            let ds = self.states.get_mut(&id).unwrap();
            ds.pcb.model_ctx = mctx;
            let mut wave_e = false;
            // Panel copies for the 2D view are read before the document is borrowed mutably.
            let copies = match find_doc(&self.ws, id).map(|d| &d.kind) {
                Some(DocKind::Pcb(p)) if !p.board_arrays.is_empty() => {
                    let boards: Vec<&Document> = self.ws.projects.iter().flat_map(|pr| pr.docs.iter()).collect();
                    crate::board::panel::copy_lines(p, |sid| {
                        boards.iter().find_map(|d| match &d.kind {
                            DocKind::Pcb(b) if d.id == sid => Some(&**b),
                            _ => None,
                        })
                    })
                }
                _ => Default::default(),
            };
            ds.pcb.panel_copies = copies;
            // The project's sheet template and the page settings of this sheet (see `title_block::sync_state`).
            crate::sheet::title_block::sync_state(&self.ws, id, &mut ds.sheet);
            ds.sheet.variant_name = crate::project::lookup::project_of_doc(&self.ws, id).and_then(|p| p.current_variant_def().map(|v| v.name.clone()));
            // The designators not fitted in the active variant (Properties > Variant State).
            ds.sheet.variant_not_fitted = crate::project::lookup::project_of_doc(&self.ws, id).and_then(|p| {
                p.current_variant_def()
                    .map(|v| (v.name.clone(), v.items.iter().filter(|i| !i.fitted).map(|i| i.designator.clone()).collect()))
            });
            ds.sheet.variant_alternates = crate::project::lookup::project_of_doc(&self.ws, id)
                .and_then(|p| p.current_variant_def().map(|v| v.alternates.clone()))
                .unwrap_or_default();
            // Parameters a text may name as [Name] (project::params), read before the document is borrowed.
            let param_scope = crate::project::lookup::project_of_doc(&self.ws, id)
                .map(|p| crate::project::params::scope_for_doc(p, id))
                .unwrap_or_default();
            // The project's schematics (ports, children) for the sheet symbols: their child choice and entries.
            let sheet_docs = crate::project::lookup::project_of_doc(&self.ws, id)
                .map(|p| sheet_links::project_sheets(&p.docs))
                .unwrap_or_default();
            crate::sheet::sync_other_designators(&self.ws, id, &mut ds.sheet);
            // Project net classes (Parameter Set classes) and, while a directive is selected, its net and pair
            // from the netlist. The class edits made in Properties come back to the project below.
            let class_list = crate::project::lookup::project_of_doc(&self.ws, id)
                .map(|p| p.net_class_list())
                .unwrap_or_default();
            let directive_info = {
                let at = match (ds.sheet.sel, find_doc(&self.ws, id).map(|d| &d.kind)) {
                    (sheet::Sel::ParamSet(i), Some(DocKind::Sheet(s))) => s.param_sets.get(i).map(|x| (x.pos, false)),
                    (sheet::Sel::DiffPairMark(i), Some(DocKind::Sheet(s))) => s.diff_marks.get(i).map(|x| (x.pos, true)),
                    _ => None,
                };
                match (at, crate::project::lookup::project_of_doc(&self.ws, id)) {
                    (Some((pos, diff)), Some(p)) => Some(crate::netlist::directive_info(&crate::netlist::extract(p, &self.lib), id, pos, diff)),
                    _ => None,
                }
            };
            // The net of a selected wire, label, port or off-sheet connector, from the netlist (see `sheet::props_wire`).
            let object_net = match (ds.sheet.sel, crate::project::lookup::project_of_doc(&self.ws, id)) {
                (sheet::Sel::Wire(_) | sheet::Sel::Label(_) | sheet::Sel::Port(_) | sheet::Sel::OffSheet(_) | sheet::Sel::BusEntry(_), Some(p)) => {
                    let key = (ds.sheet.edit_gen, p.docs.len() as u64, ds.sheet.sel);
                    match &ds.sheet.object_net_cache {
                        Some((k, net)) if *k == key => net.clone(),
                        _ => {
                            let nl = crate::netlist::extract(p, &self.lib);
                            let net = crate::sheet::props_wire::object_net(p, &nl, id, &ds.sheet);
                            ds.sheet.object_net_cache = Some((key, net.clone()));
                            net
                        }
                    }
                }
                _ => None,
            };
            // The net of each pin of the parts and the board's classes and rooms, for the Properties of a part. Only a
            // selected part reads them; the netlist is extracted again when this sheet or the project's sheets change.
            if matches!(ds.sheet.sel, sheet::Sel::Part(_)) {
                if let Some(p) = crate::project::lookup::project_of_doc(&self.ws, id) {
                    // Another sheet of the project may have moved a net (a label, a port): the workspace's edit count is in the key.
                    let key = (ds.sheet.edit_gen, p.docs.len() as u64, self.sheet_edit_gen);
                    let nets =
                        (ds.sheet.pin_nets_key != Some(key)).then(|| crate::sheet::props_part_pins::pin_nets_of(&crate::netlist::extract(p, &self.lib), id));
                    let boards = p.docs.iter().find_map(|d| match &d.kind {
                        DocKind::Pcb(b) => Some(crate::sheet::props_part::board_memberships(b)),
                        _ => None,
                    });
                    if let Some(nets) = nets {
                        ds.sheet.pin_nets = nets;
                        ds.sheet.pin_nets_key = Some(key);
                    }
                    ds.sheet.board_memberships = boards.unwrap_or_default();
                    // The board rules that apply to the selected part (its nets from the pin nets just filled in).
                    let part_rules = match (ds.sheet.sel, find_doc(&self.ws, id).map(|d| &d.kind)) {
                        (sheet::Sel::Part(i), Some(DocKind::Sheet(s))) => p.docs.iter().find_map(|d| match &d.kind {
                            DocKind::Pcb(b) => s.parts.get(i).map(|pt| crate::sheet::props_part::board_rules_of(b, pt, &ds.sheet.pin_nets)),
                            _ => None,
                        }),
                        _ => None,
                    };
                    ds.sheet.board_rules = part_rules.unwrap_or_default();
                }
            }
            let mut class_out: Option<Vec<crate::model::NetClass>> = None;
            let Some(doc) = find_doc_mut(&mut self.ws, id) else { return };
            let name = doc.name.clone();
            ds.sheet.project_sheets = sheet_docs;
            // The project's nets and this sheet's ERC count at the last validation (Sheet Information).
            ds.sheet.checks = self.sheet_checks.get(&id).copied();
            ds.sheet.doc_name = name.clone();
            let mut browse_sheet = false;
            ui.allocate_ui(vec2(ui.available_width(), editor_h), |ui| match &mut doc.kind {
                DocKind::Sheet(s) => {
                    s.variant_types = vcur.as_ref().map_or_else(Default::default, |v| v.sheet_types(s));
                    s.param_scope = param_scope.clone();
                    s.net_classes = class_list.clone();
                    s.directive_info = directive_info.clone();
                    s.object_net = object_net.clone();
                    s.doc_font = ds.sheet.font().to_string();
                    ds.sheet.units_mm = sheet_mm;
                    let edited = sheet::sheet_ui(ui, s, &mut ds.sheet, &name);
                    // Every change of the sheet (canvas or Properties) renews the cached nets of Properties.
                    if edited {
                        ds.sheet.edit_gen += 1;
                        self.sheet_edit_gen += 1;
                    }
                    // A double click on a Connected To row of Properties (`sheet::props_wire::connected_table`).
                    if let Some((doc, sel)) = crate::sheet::props_wire::take_open_request(ui.ctx()) {
                        acts.push(Action::OpenSheetSelect { doc, sel });
                    }
                    // The Open Class button or a double click in a wire's Classes section (`sheet::props_net_dir`).
                    if let Some(class) = crate::sheet::props_net_dir::take_class_request(ui.ctx()) {
                        acts.push(Action::OpenNetClass { doc: id, class });
                    }
                    if let Some(n) = ds.sheet.notice.take() {
                        self.status = n;
                    }
                    if let Some(i) = ds.sheet.pick_child.take() {
                        acts.push(Action::PickComponentSheet(i));
                    }
                    browse_sheet |= std::mem::take(&mut ds.sheet.browse_messages);
                    // Properties asked to synchronize the entries: the project-wide link sync runs at the next edit pass.
                    if ds.sheet.sync_request.take().is_some() {
                        self.uids_dirty = true;
                    }
                    if s.net_classes_edited {
                        s.net_classes_edited = false;
                        class_out = Some(s.net_classes.clone());
                    }
                    // Links and entries are synchronized project-wide when `uids_dirty` is set (see `sync_links`).
                    if edited {
                        ds.modified = true;
                        self.uids_dirty = true;
                    }
                    self.sheet_inch = !ds.sheet.units_mm; // the unit tile of the coordinates box may switch it
                }
                DocKind::Pcb(p) => {
                    ds.pcb.units_mm = units_mm;
                    p.param_scope = param_scope.clone();
                    if pcb::pcb_ui(ui, p, &mut ds.pcb) {
                        ds.modified = true;
                        self.uids_dirty = true;
                    }
                    // Key 1 or the view-1 tile: the app activates the assembly's tab (`switch_view`).
                    if let Some(v) = ds.pcb.view_req.take() {
                        acts.push(Action::SwitchView(Some(id), v));
                    }
                    // A double click on a net class row of a track's Classes (`pcb::props_track`).
                    if let Some(class) = crate::sheet::props_net_dir::take_class_request(ui.ctx()) {
                        acts.push(Action::OpenNetClass { doc: id, class });
                    }
                    // The board canvas's right-click menu: each command runs as the matching action.
                    if let Some(n) = ds.pcb.notice.take() {
                        acts.push(Action::BoardNotice(n.clone()));
                        self.status = n;
                    }
                    // An Edit Area drawing for the stitching dialog ended: the dialog comes back with it.
                    if let Some(r) = ds.pcb.stitch_drawn.take() {
                        acts.push(Action::StitchAreaDrawn(r));
                    }
                    // A double click on a via of a stitching area: its dialog opens on the area.
                    if let Some(a) = ds.pcb.stitch_edit.take() {
                        acts.push(Action::StitchEditDialog(a));
                    }
                    if let Some(w) = ds.pcb.shape_warning.take() {
                        acts.push(Action::BoardWarning(w));
                    }
                    if let Some(c) = ds.pcb.menu_cmd.take() {
                        acts.push(match c {
                            pcb::CanvasCmd::Cut => Action::Cut,
                            pcb::CanvasCmd::Copy => Action::Copy,
                            pcb::CanvasCmd::Paste => Action::Paste,
                            pcb::CanvasCmd::Delete => Action::Delete,
                            pcb::CanvasCmd::Properties => Action::ShowPropertiesPane,
                            pcb::CanvasCmd::CopyRoomFormat => Action::CopyRoomFormat(None),
                        });
                    }
                    self.units_mm = ds.pcb.units_mm; // the unit tile of the coordinates box may switch it
                }
                DocKind::Script(text) => {
                    let mut layouter = |ui: &egui::Ui, src: &str, _wrap: f32| {
                        let job = script::highlight(src, true, script_font);
                        ui.fonts(|f| f.layout_job(job))
                    };
                    egui::Frame::default().fill(pal::FIELD).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        egui::ScrollArea::both().id_salt(("script", id)).auto_shrink([false, false]).show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                if line_numbers {
                                    let lines = text.split('\n').count().max(1);
                                    let nums: Vec<String> = (1..=lines).map(|n| format!("{n:>4}")).collect();
                                    ui.vertical(|ui| {
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(RichText::new(nums.join("\n")).monospace().size(script_font).color(Color32::GRAY))
                                                .selectable(false),
                                        );
                                    });
                                }
                                let r = ui.add(
                                    egui::TextEdit::multiline(text)
                                        .code_editor()
                                        .frame(false)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(30)
                                        .layouter(&mut layouter),
                                );
                                if r.changed() {
                                    ds.modified = true;
                                    self.uids_dirty = true;
                                }
                            });
                        });
                    });
                }
                DocKind::Bom => {}
                // These kinds have their own view in app/view_<kind>.rs
                DocKind::Stackup(_)
                | DocKind::Rules(_)
                | DocKind::Library(_)
                | DocKind::Variants
                | DocKind::OutJob(_)
                | DocKind::Drawing(_)
                | DocKind::Assembly(_)
                | DocKind::SheetTemplate(_)
                | DocKind::LibDoc(_) => {
                    wave_e = true;
                }
            });
            if browse_sheet {
                // Sheet Information > Browse: validate the document's project (its ERC counts), then open Messages.
                if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                    acts.push(Action::Compile(Some(pi)));
                }
            }
            // Net class values edited on a sheet belong to the project: every sheet and board of it shares them.
            if let Some(classes) = class_out {
                if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                    self.ws.projects[pi].net_classes = classes;
                    ds.modified = true;
                }
            }
            // A double-click on a sheet symbol opens the document it stands for.
            if let Some(child) = ds.sheet.open_child.take() {
                if let Some(cid) = crate::project::lookup::project_of_doc(&self.ws, id).and_then(|p| p.docs.iter().find(|d| d.name == child).map(|d| d.id)) {
                    acts.push(Action::OpenDoc(cid));
                }
            }
            // A Type chosen in the Properties of a part while a variant is active goes into that variant.
            if let Some((v, des, kind)) = ds.sheet.variant_req.take() {
                if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                    match self.ws.projects[pi].set_variant_kind(&v, &des, kind) {
                        Ok(()) => ds.modified = true,
                        Err(e) => self.status = e,
                    }
                }
            }
            // Alternate Part chosen in the Properties of parts goes into the variant too.
            if let Some((v, des, alt)) = ds.sheet.variant_alt_req.take() {
                if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                    for d in &des {
                        if let Err(e) = self.ws.projects[pi].set_variant_alternate(&v, d, alt.clone()) {
                            self.status = e;
                        }
                    }
                    ds.modified = true;
                }
            }
            // Fitted / Not Fitted chosen in the Properties of parts (Variant State) goes into that variant.
            if let Some((v, des, fitted)) = ds.sheet.variant_fit_req.take() {
                if let Some(pi) = crate::project::store_ops::project_index_of(&self.ws, id) {
                    for d in &des {
                        if let Err(e) = self.ws.projects[pi].set_fitted(&v, d, fitted) {
                            self.status = e;
                        }
                    }
                    ds.modified = true;
                }
            }
            // Design Item ID > Choose... and Edit in Library of a part: the Components pane and the component editor.
            if let Some(symbol) = ds.sheet.components_req.take() {
                acts.push(Action::ShowComponentsFor(symbol));
            }
            if let Some(name) = ds.sheet.library_req.take() {
                acts.push(Action::EditComponentInLibrary(name));
            }
            if wave_e {
                let kind = find_doc(&self.ws, id).map(|d| std::mem::discriminant(&d.kind));
                let is = |k: DocKind| kind == Some(std::mem::discriminant(&k));
                let changed = padded(ui, editor_h, |ui| {
                    if matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::LibDoc(_))) {
                        self.view_lib_doc(ui, id, acts)
                    } else if is(DocKind::Stackup(Box::default())) {
                        self.view_stackup(ui, id, acts)
                    } else if is(DocKind::Rules(Box::default())) {
                        self.view_rules(ui, id, acts)
                    } else if is(DocKind::Library(Box::default())) {
                        self.view_library(ui, id, acts)
                    } else if is(DocKind::Variants) {
                        self.view_variants(ui, id, acts)
                    } else if is(DocKind::OutJob(Box::default())) {
                        self.view_outjob(ui, id, acts)
                    } else if is(DocKind::Drawing(Box::default())) {
                        self.view_drawing(ui, id, acts)
                    } else if is(DocKind::SheetTemplate(Box::default())) {
                        self.view_sheet_template(ui, id, acts)
                    } else {
                        self.view_assembly(ui, id, acts)
                    }
                });
                if changed {
                    let ds = self.state(id);
                    ds.modified = true;
                    self.uids_dirty = true;
                }
            }
        }
        canvas_frame(ui, area);
        // the tool bar floats over the canvas, so it is drawn after it (and takes the clicks there)
        self.doc_toolbar(ui, id, area, acts);
    }

    pub(super) fn central_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>, pressed_at: Option<egui::Pos2>) {
        let Some(active) = self.active else {
            let r = ui.max_rect();
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "Open a document from the Projects panel",
                FontId::proportional(13.0),
                Color32::from_rgb(0x48, 0x48, 0x48),
            );
            return;
        };
        self.doc_tabs(ui, acts);
        // drop a split whose documents are gone from this window
        if let Some(sp) = self.split {
            if !sp.docs.iter().all(|d| self.tabs.contains(d) && find_doc(&self.ws, *d).is_some()) || sp.docs[0] == sp.docs[1] {
                self.split = None;
            }
        }
        let Some(sp) = self.split else {
            self.editor_ui(ui, active, acts);
            return;
        };
        let area = ui.available_rect_before_wrap();
        let gap = SPLIT_GAP;
        let sb = sp.side_by_side;
        let halves = split_rects(area, sb, sp.frac, gap);
        // grab area of the divider: the gap plus a little of each half
        let grab = if sb {
            let c = (halves[0].max.x + halves[1].min.x) * 0.5;
            Rect::from_center_size(pos2(c, area.center().y), vec2(SPLIT_GRAB, area.height()))
        } else {
            let c = (halves[0].max.y + halves[1].min.y) * 0.5;
            Rect::from_center_size(pos2(area.center().x, c), vec2(area.width(), SPLIT_GRAB))
        };
        for (i, r) in halves.iter().enumerate() {
            let doc = sp.docs[i];
            if pressed_at.is_some_and(|p| r.contains(p) && !grab.contains(p)) && self.active != Some(doc) {
                self.active = Some(doc);
                super::toolbar::mark_press_activation(ui.ctx(), doc);
            }
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(*r).id_salt(("split_half", i)), |ui| {
                ui.set_clip_rect(r.intersect(ui.clip_rect()));
                self.editor_ui(ui, doc, acts);
            });
            let col = if self.active == Some(doc) { pal::ACCENT } else { pal::BORDER };
            ui.painter().rect_stroke(*r, 0.0, Stroke::new(1.0_f32, col), StrokeKind::Inside);
        }
        // The divider is allocated after the halves, so on the overlap it takes the press and drag
        // instead of the editors under it.
        let resp = ui.interact(grab, ui.id().with("split_divider"), Sense::click_and_drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(if sb {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            });
        }
        if resp.double_clicked() {
            if let Some(s) = self.split.as_mut() {
                s.frac = 0.5;
            }
        } else if resp.dragged() {
            if let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.split.as_mut()) {
                s.frac = split_frac_at(area, sb, p, gap);
            }
        }
        if resp.hovered() || resp.dragged() {
            let gap_rect = if sb {
                Rect::from_min_max(pos2(halves[0].max.x, area.min.y), pos2(halves[1].min.x, area.max.y))
            } else {
                Rect::from_min_max(pos2(area.min.x, halves[0].max.y), pos2(area.max.x, halves[1].min.y))
            };
            ui.painter().rect_filled(gap_rect, 0.0, pal::ACCENT);
        }
        ui.allocate_rect(area, Sense::hover());
    }

    // ------------------------------------------------------------ one whole window

    pub(super) fn draw_window(&mut self, ctx: &egui::Context) {
        let w = self.cur_win;
        let mut acts: Vec<Action> = vec![];
        ui_kit::set_menu_keys(self.menu_key_map());
        self.shortcuts(ctx, &mut acts);
        Self::resize_handles(ctx);
        let pressed_at = ctx.input(|i| {
            if i.pointer.primary_pressed() || i.pointer.secondary_pressed() {
                i.pointer.interact_pos()
            } else {
                None
            }
        });
        self.drc_tab.press_outside(pressed_at);
        // The window's corners are rounded by the panels that sit on them: the title bar (top) and
        // the two side rails (bottom). Square when the window is maximized or full screen.
        let radius = ui_kit::viewport_radius(ctx);

        egui::TopBottomPanel::top(egui::Id::new(("title", w)))
            .exact_height(ui_kit::BAR_H)
            .frame(
                egui::Frame::default()
                    .fill(pal::TITLE)
                    .corner_radius(ui_kit::window_corners(radius, [true, true, false, false])),
            )
            .show_separator_line(false)
            .show(ctx, |ui| self.title_bar(ui, &mut acts));
        egui::TopBottomPanel::top(egui::Id::new(("menu", w)))
            .exact_height(ui_kit::BAR_H)
            .frame(egui::Frame::default().fill(pal::TITLE).inner_margin(egui::Margin::symmetric(6, 0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                self.menu_bar(ui, &mut acts);
                // separator lines above and below the menu bar, across the whole window
                let r = ui.clip_rect();
                let st = Stroke::new(1.0_f32, pal::PANEL_LINE);
                ui.painter().hline(r.x_range(), r.top() + 0.5, st);
                ui.painter().hline(r.x_range(), r.bottom() - 0.5, st);
            });

        for side in [Side::Left, Side::Right] {
            let di = side.index();
            let id = egui::Id::new(("dock", w, di));
            let panel = |id: egui::Id| {
                if side == Side::Left {
                    egui::SidePanel::left(id)
                } else {
                    egui::SidePanel::right(id)
                }
            };
            let bottom_corner = [false, false, side == Side::Left, side == Side::Right];
            panel(id.with("rail"))
                .exact_width(rails::RAIL_W)
                .resizable(false)
                .frame(
                    egui::Frame::default()
                        .fill(pal::TITLE)
                        .corner_radius(ui_kit::window_corners(radius, bottom_corner)),
                )
                .show_separator_line(false)
                .show(ctx, |ui| self.rail_ui(ui, side));
            if !self.visible_panes(side).is_empty() {
                let r = panel(id)
                    .resizable(true)
                    .default_width(if side == Side::Right { 340.0 } else { 300.0 })
                    .min_width(200.0)
                    .frame(egui::Frame::default().fill(pal::TITLE).inner_margin(egui::Margin::symmetric(4, 4)))
                    .show_separator_line(false)
                    .show(ctx, |ui| self.dock_ui(ui, side, &mut acts));
                if pressed_at.is_some_and(|p| r.response.rect.contains(p)) {
                    self.focus = if side == Side::Left { Focus::Left } else { Focus::Right };
                }
            }
        }

        let central = egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(pal::CENTER).inner_margin(egui::Margin::symmetric(4, 2)))
            .show(ctx, |ui| self.central_ui(ui, &mut acts, pressed_at));
        if pressed_at.is_some_and(|p| central.response.rect.contains(p)) {
            self.focus = Focus::Editor;
        }

        // Dialogs open in a window of their own (see `DlgWin`); drawn once, by the window they belong to.
        if self.dialog_win == w {
            self.find_bar_ui(ctx);
            // The Rules section's rule names ask for the rules editor (see `props_track::rules_section`).
            if ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("pcb_rules_open"))).is_some() {
                acts.push(Action::Rules);
            }
            // The "..." of a schematic part's Design Item ID asks for Replace Component (see `props_part::REPLACE_REQ`).
            if let Some(designators) = ctx.data_mut(|d| d.remove_temp::<Vec<String>>(egui::Id::new(crate::sheet::props_part::REPLACE_REQ))) {
                if let Some(doc) = self.active {
                    acts.push(Action::ReplaceComponent { doc, designators });
                }
            }
            if std::mem::take(&mut self.similar_focus) {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new(super::similar_section::FOCUS_REQ), true));
            }
            if let Some(mut dialog) = self.dialog.take() {
                if self.dialog_ui(ctx, &mut dialog, &mut acts) && self.dialog.is_none() {
                    self.dialog = Some(dialog);
                }
            }
        }

        let had_dialog = self.dialog.is_some();
        // New parts and footprints (drawn this frame or made by the actions below) get their ids here.
        // The walk over the whole workspace runs only when an edit may have added one: an editor
        // or panel changed a document (`uids_dirty`, set next to each `modified = true` above), or
        // actions ran this frame. MCP tools give their objects ids themselves (`new_uid`), and
        // loading starts with the flag set.
        if std::mem::take(&mut self.uids_dirty) {
            self.sync_links();
            self.ws.assign_uids();
            crate::netlist::net_numbers::assign_all(&mut self.ws);
            // Test points show the name of their pin's net (after the edit that may have moved it).
            crate::netlist::test_point::sync_workspace(&mut self.ws, &self.lib);
            // Task 1: the project libraries follow the design (after the edits that set `uids_dirty`).
            self.sync_project_libraries();
        }
        if !acts.is_empty() {
            self.uids_dirty = true;
        }
        for a in acts {
            self.run(a, ctx);
        }
        if std::mem::take(&mut self.uids_dirty) {
            self.sync_links();
            self.ws.assign_uids();
            crate::netlist::net_numbers::assign_all(&mut self.ws);
            // Test points show the name of their pin's net (after the edit that may have moved it).
            crate::netlist::test_point::sync_workspace(&mut self.ws, &self.lib);
            // Task 1: the project libraries follow the design (after the edits that set `uids_dirty`).
            self.sync_project_libraries();
        }
        if !had_dialog && self.dialog.is_some() {
            self.dialog_win = w;
        }
        self.collect_measurements();
        self.live_sync_tick(ctx);
        self.reconcile_board_shapes(ctx);

        let title = match self.active.and_then(|id| project_of(&self.ws, id)) {
            Some(pi) => format!("{} - {APP_NAME}", self.ws.projects[pi].name),
            None => APP_NAME.to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
}

/// Grey outline with rounded corners around a document canvas, like the side panels. The corners
/// outside the rounding are covered with the background: a stroke 2r wide centred r outside the
/// canvas has an inner edge of radius r; clipped to the canvas it only paints the corners.
/// Space (px) between a panel's border and its contents, and around the contents of a text or table document.
const PANEL_PAD: f32 = 9.0;
const DOC_PAD: f32 = 10.0;

/// Runs `f` in the editor area with `DOC_PAD` of space all round (text and table documents).
fn padded<R>(ui: &mut egui::Ui, height: f32, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let outer = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height));
    let inner = outer.shrink(DOC_PAD);
    let r = ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_clip_rect(inner.intersect(ui.clip_rect()));
        f(ui)
    });
    ui.allocate_rect(outer, Sense::hover());
    r.inner
}

fn canvas_frame(ui: &egui::Ui, area: Rect) {
    let r = 4.0;
    let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    p.rect_stroke(area.expand(r), 2.0 * r, Stroke::new(2.0 * r, pal::CENTER), StrokeKind::Middle);
    p.rect_stroke(area, r, Stroke::new(1.0_f32, pal::PANEL_LINE), StrokeKind::Inside);
}

/// Moves a panel to a group of a side, at `index` (or the end). With `show` it also becomes the
/// shown panel of the group and the dock opens; without it the layout alone changes.
/// Moves a panel to a side, at `index` (or the end) in the icon order. With `show` it is also open;
/// without it the open state of the panel is left out (the caller decides).
pub(super) fn relocate(docks: &mut [Dock; 2], p: Pane, to: Side, index: Option<usize>, show: bool) {
    let mut weight = None;
    for d in docks.iter_mut() {
        d.panes.retain(|x| *x != p);
        d.open.retain(|x| *x != p);
        d.last_open.retain(|x| *x != p);
        if let Some(i) = d.weights.iter().position(|(x, _)| *x == p) {
            weight = Some(d.weights.remove(i).1);
        }
    }
    let d = &mut docks[to.index()];
    let at = index.unwrap_or(usize::MAX).min(d.panes.len());
    d.panes.insert(at, p);
    if show {
        d.open.push(p);
    }
    if let Some(w) = weight {
        d.weights.push((p, w));
    }
}

#[cfg(test)]
mod relocate_tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Left: Projects, Pcb, Messages (Messages open); right: Properties, Components.
    fn docks() -> [Dock; 2] {
        [
            Dock::new(vec![Pane::Projects, Pane::Pcb, Pane::Messages], vec![Pane::Messages]),
            Dock::new(vec![Pane::Properties, Pane::Components], vec![]),
        ]
    }

    #[test]
    fn move_without_showing_reorders_and_changes_side() {
        let mut d = docks();
        relocate(&mut d, Pane::Messages, Side::Left, Some(0), false);
        assert_eq!(d[0].panes, vec![Pane::Messages, Pane::Projects, Pane::Pcb]);
        assert!(!d[0].is_open(Pane::Messages));
        relocate(&mut d, Pane::Pcb, Side::Right, None, false);
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::Components, Pane::Pcb]);
        assert_eq!(d[0].panes, vec![Pane::Messages, Pane::Projects]);
        assert!(d[1].open.is_empty());
    }

    #[test]
    fn move_with_show_opens_the_panel() {
        let mut d = docks();
        relocate(&mut d, Pane::Pcb, Side::Right, None, true);
        assert!(d[1].is_open(Pane::Pcb));
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::Components, Pane::Pcb]);
        assert_eq!(d[1].visible(|_| true), vec![Pane::Pcb]);
    }

    #[test]
    fn open_panels_stack_in_icon_order_with_equal_heights() {
        let mut d = docks();
        d[0].open = vec![Pane::Projects, Pane::Messages];
        let vis = d[0].visible(|_| true);
        assert_eq!(vis, vec![Pane::Projects, Pane::Messages]);
        assert_eq!(d[0].shares(&vis, 1000.0), vec![0.5, 0.5]);
        // a third panel opened above: all three are equal again, in icon order
        d[0].open.push(Pane::Pcb);
        let vis = d[0].visible(|_| true);
        assert_eq!(vis, vec![Pane::Projects, Pane::Pcb, Pane::Messages]);
        let s = d[0].shares(&vis, 1000.0);
        assert!(s.iter().all(|x| (x - 1.0 / 3.0).abs() < 1e-6));
        // closing one gives the rest their parts back
        d[0].open.retain(|p| *p != Pane::Pcb);
        let vis = d[0].visible(|_| true);
        assert_eq!(d[0].shares(&vis, 1000.0), vec![0.5, 0.5]);
    }

    #[test]
    fn unavailable_open_panels_are_not_stacked() {
        let mut d = docks();
        d[0].open = vec![Pane::Projects, Pane::Pcb, Pane::Messages];
        assert_eq!(d[0].visible(|p| p != Pane::Pcb), vec![Pane::Projects, Pane::Messages]);
        assert!(d[0].is_open(Pane::Pcb));
    }

    #[test]
    fn divider_trades_height_and_keeps_minimums() {
        let mut s = vec![0.5_f32, 0.5];
        drag_divider(&mut s, 0, 100.0, 1000.0);
        assert!((s[0] - 0.6).abs() < 1e-6 && (s[1] - 0.4).abs() < 1e-6);
        assert!((s.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        // dragged far past the minimum: the top panel stops at MIN_PANE_H
        drag_divider(&mut s, 0, -10_000.0, 1000.0);
        assert!((s[0] * 1000.0 - MIN_PANE_H).abs() < 1e-3);
        assert!((s.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        // and the other way: the bottom panel stops at the minimum
        drag_divider(&mut s, 0, 10_000.0, 1000.0);
        assert!((s[1] * 1000.0 - MIN_PANE_H).abs() < 1e-3);
    }

    #[test]
    fn reordering_changes_the_stacking_order() {
        let mut d = docks();
        d[0].open = vec![Pane::Projects, Pane::Messages];
        relocate(&mut d, Pane::Messages, Side::Left, Some(0), true);
        assert_eq!(d[0].visible(|_| true), vec![Pane::Messages, Pane::Projects]);
    }

    #[test]
    fn old_layout_is_read_in_its_order_and_open_panels_are_the_first_of_each_group() {
        let layout = vec![
            ("Projects".to_string(), 0, 0),
            ("General".to_string(), 0, 1),
            ("Pcb".to_string(), 0, 0),
            ("Properties".to_string(), 1, 0),
            ("Components".to_string(), 1, 1),
        ];
        let d = default_docks(&layout, None, &[], true, &[], &[]);
        assert_eq!(d[0].panes, vec![Pane::Projects, Pane::Pcb, Pane::General]);
        assert_eq!(d[0].open, vec![Pane::Projects, Pane::General]);
        // a saved group 1 panel joins the side's single list (after the group 0 panels)
        assert_eq!(
            d[1].panes,
            vec![Pane::Properties, Pane::Messages, Pane::ViewConfig, Pane::Parameters, Pane::Components]
        );
        assert_eq!(d[1].open, vec![Pane::Properties, Pane::Components]);
        // the left dock stays closed when projects_on_start is off
        let d = default_docks(&layout, None, &[], false, &[], &[]);
        assert!(d[0].open.is_empty());
    }

    #[test]
    fn a_saved_layers_panel_from_older_prefs_is_ignored() {
        // The Layers panel is gone (its list lives in the Properties panel): a saved name for it is skipped,
        // and the other panels keep their places.
        let layout = vec![("Layers".to_string(), 1, 0), ("Properties".to_string(), 1, 0), ("Projects".to_string(), 0, 0)];
        let open = names(&["Layers", "Properties"]);
        let d = default_docks(
            &layout,
            Some(&open),
            &[],
            true,
            &[("Layers".to_string(), 2.0)],
            &[vec!["Layers".to_string()], vec!["Layers".to_string(), "Properties".to_string()]],
        );
        assert_eq!(d[1].panes.iter().filter(|p| **p == Pane::Properties).count(), 1);
        assert_eq!(d[1].open, vec![Pane::Properties]);
        assert_eq!(d[0].panes.iter().filter(|p| **p == Pane::Projects).count(), 1);
        assert!(Pane::ALL.iter().all(|p| p.name() != "Layers"));
    }

    #[test]
    fn saved_open_set_is_used_and_missing_panels_get_their_default_place() {
        let layout = vec![("Projects".to_string(), 0, 0), ("Messages".to_string(), 1, 0)];
        let d = default_docks(&layout, Some(&names(&["Messages", "Components"])), &[], true, &[], &[]);
        assert!(d[0].open.is_empty());
        assert_eq!(d[1].open, vec![Pane::Messages, Pane::Components]);
        // panels not in the layout go to the right dock by the default list
        assert!(d[1].contains(Pane::Properties) && d[1].contains(Pane::ViewConfig));
        assert!(d[0].contains(Pane::Pcb) && d[0].contains(Pane::General));
        // an older file with only the dock_right list
        let d = default_docks(&[], None, &names(&["Properties", "Messages"]), true, &[], &[]);
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::Messages]);
        assert_eq!(d[1].open, vec![Pane::Properties]);
    }

    /// Panels Projects and Messages open (Pcb closed), the first one twice as tall as the second.
    fn two_to_one() -> Dock {
        let mut d = Dock::new(vec![Pane::Projects, Pane::Pcb, Pane::Messages], vec![Pane::Projects, Pane::Messages]);
        let vis = d.visible(|_| true);
        d.shares(&vis, 1000.0);
        d.set_pair(&vis, 0, &[2.0 / 3.0, 1.0 / 3.0]);
        d
    }

    #[test]
    fn two_to_one_survives_closing_and_reopening_one_of_them() {
        let mut d = two_to_one();
        let vis = d.visible(|_| true);
        let s = d.shares(&vis, 1000.0);
        assert!((s[0] - 2.0 / 3.0).abs() < 1e-5 && (s[1] - 1.0 / 3.0).abs() < 1e-5, "{s:?}");
        // Messages closes: Projects takes the whole column; then Messages opens again at 1/3
        d.open.retain(|p| *p != Pane::Messages);
        let vis = d.visible(|_| true);
        assert_eq!(d.shares(&vis, 1000.0), vec![1.0]);
        d.open.push(Pane::Messages);
        let vis = d.visible(|_| true);
        let s = d.shares(&vis, 1000.0);
        assert!((s[0] - 2.0 / 3.0).abs() < 1e-5 && (s[1] - 1.0 / 3.0).abs() < 1e-5, "{s:?}");
    }

    #[test]
    fn two_to_one_survives_closing_and_reopening_the_column() {
        let mut d = two_to_one();
        // the rail's button closes the column (remembering the open set), then brings it back
        d.remember_open();
        d.open.clear();
        assert_eq!(d.reopen_picks(|_| true), vec![Pane::Projects, Pane::Messages]);
        d.open = d.reopen_picks(|_| true);
        let vis = d.visible(|_| true);
        let s = d.shares(&vis, 1000.0);
        assert!((s[0] - 2.0 / 3.0).abs() < 1e-5 && (s[1] - 1.0 / 3.0).abs() < 1e-5, "{s:?}");
    }

    #[test]
    fn a_new_third_panel_takes_the_mean_weight_and_the_others_keep_their_ratio() {
        let mut d = two_to_one();
        let vis = d.visible(|_| true);
        d.shares(&vis, 1000.0);
        // Pcb opens for the first time: its weight is the mean of the two stacked panels (4/3 and 2/3, so 1)
        d.open.push(Pane::Pcb);
        let vis = d.visible(|_| true);
        assert_eq!(vis, vec![Pane::Projects, Pane::Pcb, Pane::Messages]);
        let s = d.shares(&vis, 1000.0);
        assert!((d.weight_of(Pane::Pcb).unwrap() - 1.0).abs() < 1e-6);
        assert!(
            (s[0] - 4.0 / 9.0).abs() < 1e-5 && (s[1] - 1.0 / 3.0).abs() < 1e-5 && (s[2] - 2.0 / 9.0).abs() < 1e-5,
            "{s:?}"
        );
        // Projects is still twice Messages
        assert!((s[0] / s[2] - 2.0).abs() < 1e-5);
        // Pcb closes: the two others are back at 2/3 and 1/3, and Pcb keeps its weight for later
        d.open.retain(|p| *p != Pane::Pcb);
        let vis = d.visible(|_| true);
        let s = d.shares(&vis, 1000.0);
        assert!((s[0] - 2.0 / 3.0).abs() < 1e-5 && (s[1] - 1.0 / 3.0).abs() < 1e-5, "{s:?}");
        assert!(d.weight_of(Pane::Pcb).is_some());
    }

    #[test]
    fn dragging_a_divider_moves_weight_between_the_two_neighbours_only() {
        let mut d = Dock::new(vec![Pane::Projects, Pane::Pcb, Pane::Messages], vec![Pane::Projects, Pane::Pcb, Pane::Messages]);
        let vis = d.visible(|_| true);
        let mut s = d.shares(&vis, 1000.0);
        assert!(s.iter().all(|x| (x - 1.0 / 3.0).abs() < 1e-6));
        // the divider under Projects moves down by 100 px of 1000: Projects 0.433, Pcb 0.233 (sum kept)
        drag_divider(&mut s, 0, 100.0, 1000.0);
        d.set_pair(&vis, 0, &s);
        let w = |p: Pane| d.weight_of(p).unwrap();
        assert!((w(Pane::Projects) + w(Pane::Pcb) - 2.0).abs() < 1e-5, "the pair keeps its weight");
        assert!((w(Pane::Messages) - 1.0).abs() < 1e-6, "the third panel is untouched");
        let again = d.shares(&vis, 1000.0);
        assert!((again[0] - s[0]).abs() < 1e-5 && (again[1] - s[1]).abs() < 1e-5, "{again:?} vs {s:?}");
    }

    #[test]
    fn no_panel_goes_below_the_minimum_height_when_the_weights_are_uneven() {
        // a weight of 100 against 1: the small one is held at MIN_PANE_H (6% of 1000 px)
        let s = fair_shares(&[1.0, 100.0], 1000.0);
        assert!((s[0] - MIN_PANE_H / 1000.0).abs() < 1e-5 && (s.iter().sum::<f32>() - 1.0).abs() < 1e-5, "{s:?}");
        // a section too short for the minimums splits the room equally
        assert_eq!(fair_shares(&[1.0, 100.0, 1.0], 100.0), vec![1.0 / 3.0; 3]);
        assert!(fair_shares(&[], 100.0).is_empty());
    }

    #[test]
    fn reopen_picks_bring_back_the_last_open_set_in_icon_order() {
        let mut d = Dock::new(vec![Pane::Projects, Pane::Pcb, Pane::Messages], vec![]);
        d.last_open = vec![Pane::Messages, Pane::Projects];
        assert_eq!(d.reopen_picks(|_| true), vec![Pane::Projects, Pane::Messages]);
        // the remembered panels cannot be shown now: the first panel that can be shown opens too
        assert_eq!(d.reopen_picks(|p| p == Pane::Pcb), vec![Pane::Projects, Pane::Messages, Pane::Pcb]);
        d.last_open = vec![Pane::Messages];
        assert_eq!(d.reopen_picks(|p| p == Pane::Pcb), vec![Pane::Messages, Pane::Pcb]);
        // nothing remembered: the first panel that can be shown (the old behaviour)
        d.last_open.clear();
        assert_eq!(d.reopen_picks(|_| true), vec![Pane::Projects]);
    }

    #[test]
    fn remember_open_keeps_the_last_non_empty_set() {
        let mut d = Dock::new(vec![Pane::Projects, Pane::Messages], vec![Pane::Messages]);
        d.remember_open();
        assert_eq!(d.last_open, vec![Pane::Messages]);
        d.open.clear();
        d.remember_open();
        assert_eq!(d.last_open, vec![Pane::Messages]);
    }

    #[test]
    fn moving_a_panel_to_the_other_side_carries_its_weight() {
        let mut docks = [two_to_one(), Dock::new(vec![Pane::Properties], vec![])];
        let before = docks[0].weight_of(Pane::Messages).unwrap();
        relocate(&mut docks, Pane::Messages, Side::Right, None, true);
        assert_eq!(docks[0].weight_of(Pane::Messages), None);
        assert!((docks[1].weight_of(Pane::Messages).unwrap() - before).abs() < 1e-6);
        assert!(docks[1].is_open(Pane::Messages) && !docks[0].is_open(Pane::Messages));
        assert!(docks[0].weight_of(Pane::Projects).is_some());
    }

    #[test]
    fn saved_weights_and_last_open_sets_are_read_back_per_side() {
        let layout = vec![("Projects".to_string(), 0, 0), ("Messages".to_string(), 1, 0)];
        let weights = vec![
            ("Projects".to_string(), -1.0),
            ("Projects".to_string(), 2.0),
            ("Messages".to_string(), 0.5),
            ("Bogus".to_string(), 3.0),
            ("Properties".to_string(), 5.0),
        ];
        let last = vec![names(&["Projects"]), names(&["Messages", "Bogus"])];
        let d = default_docks(&layout, None, &[], true, &weights, &last);
        // a weight of a panel stays on its side; a negative or unknown one is dropped
        assert_eq!(d[0].weight_of(Pane::Projects), Some(2.0));
        assert_eq!(d[1].weight_of(Pane::Messages), Some(0.5));
        assert_eq!(d[1].weight_of(Pane::Projects), None);
        assert_eq!(d[1].weight_of(Pane::Properties), Some(5.0));
        assert_eq!(d[0].last_open, vec![Pane::Projects]);
        assert_eq!(d[1].last_open, vec![Pane::Messages]);
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    fn area(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(10.0, 20.0), vec2(w, h))
    }

    #[test]
    fn equal_halves_side_by_side_and_stacked() {
        let a = area(1004.0, 600.0);
        let [l, r] = split_rects(a, true, 0.5, SPLIT_GAP);
        assert!((l.width() - 500.0).abs() < 1e-3 && (r.width() - 500.0).abs() < 1e-3);
        assert_eq!(l.height(), 600.0);
        assert!((r.min.x - (a.min.x + 500.0 + SPLIT_GAP)).abs() < 1e-3);
        assert_eq!(r.max.x, a.max.x);
        let a = area(800.0, 1004.0);
        let [t, b] = split_rects(a, false, 0.5, SPLIT_GAP);
        assert!((t.height() - 500.0).abs() < 1e-3 && (b.height() - 500.0).abs() < 1e-3);
        assert_eq!(t.width(), 800.0);
        assert_eq!(b.max.y, a.max.y);
    }

    #[test]
    fn share_is_applied_and_halves_fill_the_room() {
        let a = area(1004.0, 600.0);
        let [l, r] = split_rects(a, true, 0.65, SPLIT_GAP);
        assert!((l.width() - 650.0).abs() < 1e-3);
        assert!((r.width() - 350.0).abs() < 1e-3);
        assert!((r.max.x - a.max.x).abs() < 1e-3);
        let a = area(800.0, 1004.0);
        let [t, b] = split_rects(a, false, 0.25, SPLIT_GAP);
        assert!((t.height() - 250.0).abs() < 1e-3);
        assert!((b.height() - 750.0).abs() < 1e-3);
    }

    #[test]
    fn minimum_size_is_kept() {
        let a = area(1004.0, 600.0);
        // 120 px minimum on a 1000 px room
        let [l, r] = split_rects(a, true, 0.01, SPLIT_GAP);
        assert!((l.width() - 120.0).abs() < 1e-3);
        assert!((r.width() - 880.0).abs() < 1e-3);
        let [l, r] = split_rects(a, true, 0.99, SPLIT_GAP);
        assert!((r.width() - 120.0).abs() < 1e-3);
        assert!((l.width() - 880.0).abs() < 1e-3);
        // a small room cannot give 120 px to each half: it stays equal
        let [l, r] = split_rects(area(200.0, 100.0), true, 0.9, SPLIT_GAP);
        assert!((l.width() - r.width()).abs() < 1e-3);
        // a non-finite share falls back to equal halves
        let [l, r] = split_rects(a, false, f32::NAN, SPLIT_GAP);
        assert!((l.height() - r.height()).abs() < 1e-3);
    }

    #[test]
    fn pointer_sets_the_share_under_the_divider() {
        let a = area(1004.0, 600.0);
        // divider centre at x = a.min.x + 650 + gap/2
        let f = split_frac_at(a, true, pos2(a.min.x + 652.0, 300.0), SPLIT_GAP);
        assert!((f - 0.65).abs() < 1e-3);
        // dragged past the end: clamped to the minimum half
        let f = split_frac_at(a, true, pos2(a.max.x + 500.0, 300.0), SPLIT_GAP);
        assert!((f - (1.0 - 120.0 / 1000.0)).abs() < 1e-3);
        let f = split_frac_at(area(800.0, 1004.0), false, pos2(400.0, 20.0 + 250.0 + 2.0), SPLIT_GAP);
        assert!((f - 0.25).abs() < 1e-3);
        // a round trip through split_rects keeps the divider where the pointer left it
        let f = split_frac_at(a, true, pos2(a.min.x + 652.0, 300.0), SPLIT_GAP);
        let [l, _] = split_rects(a, true, f, SPLIT_GAP);
        assert!((l.max.x - (a.min.x + 650.0)).abs() < 1e-2);
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn every_side_icon_is_enabled_whatever_the_active_document() {
        let mut app = WorkbenchApp::new_headless();
        app.active = None;
        for p in Pane::ALL {
            assert!(app.icon_enabled(p), "{} icon enabled", p.name());
            assert!(!WorkbenchApp::pane_note(p).is_empty(), "{} has a note", p.name());
        }
        // the content check is separate: no board, so the PCB panel shows its note
        assert!(!app.pane_available(Pane::Pcb));
        assert!(!app.pane_available(Pane::ViewConfig));
        assert!(WorkbenchApp::pane_note(Pane::Pcb).starts_with("PCB panel: open a board"));
    }

    #[test]
    fn a_pcb_icon_opens_its_panel_even_without_a_board() {
        let mut app = WorkbenchApp::new_headless();
        app.active = None;
        assert!(!app.pane_open(Pane::Pcb));
        app.show_pane(Pane::Pcb);
        assert!(app.pane_open(Pane::Pcb), "the panel opens and stays open");
        let side = app.pane_side(Pane::Pcb);
        assert!(app.visible_panes(side).contains(&Pane::Pcb), "it is drawn, with its note");
    }
}
