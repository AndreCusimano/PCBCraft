//! Tools > Via Stitching/Shielding: Add Stitching to Net (the dialog of the reference),
//! Add Shielding to Net (reconstructed: not in the reference screens), and the two Remove ... Group commands.
//!
//! Stitching makes a stitching AREA (`model::StitchArea`, saved with the board): its outline (drawn with Edit
//! Area..., or the board outline without Constrain Area), its grid and clearances and its via style. The vias it
//! makes name it, so the board editor selects, moves, edits and deletes the area as one object
//! (`pcb::stitch_area`), and Remove Via Stitching Group removes an area with its vias.
//!
//! A shielding group is what one call returned: a `ShieldReport` with its vias and guard tracks, kept per document in
//! memory (`DocState::via_groups`), so Remove Via Shielding Group takes exactly those objects back.

use super::dlg_teardrops::{group_head, hint};
use super::*;
use crate::board::shield::{self, ShieldOpts as CoreShield, ShieldReport, Source};
use crate::board::stitching;
use crate::model::{Anchor, Layer, ObjectProps, Scope, StitchArea, ViaStack};
use crate::pcb::PcbSel;
use crate::ui_kit::table::{cell_ui, ColumnDef, SavedColumns, Table};
use crate::units::{Nm, Pt};

/// Which kind of group a remove command takes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Stitching,
    Shielding,
}

impl GroupKind {
    pub fn label(self) -> &'static str {
        match self {
            GroupKind::Stitching => "Via Stitching",
            GroupKind::Shielding => "Via Shielding",
        }
    }
}

/// The vias and guard tracks one shielding call made.
#[derive(Clone, Debug)]
pub struct ViaGroup {
    pub kind: GroupKind,
    pub net: String,
    pub report: ShieldReport,
}

/// Diameters of the stitching dialog: the pad sizes the placed vias get (`ViaStack`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ViaStyle {
    /// One diameter on every layer.
    #[default]
    Simple,
    /// Top pad, inner pads and bottom pad, each with its own diameter.
    TopMiddleBottom,
    /// One pad diameter per copper layer.
    FullStack,
}

impl ViaStyle {
    /// Every style, in the order of the radio buttons.
    pub const ALL: [ViaStyle; 3] = [ViaStyle::Simple, ViaStyle::TopMiddleBottom, ViaStyle::FullStack];

    /// The name of its radio button.
    pub fn label(self) -> &'static str {
        match self {
            ViaStyle::Simple => "Simple",
            ViaStyle::TopMiddleBottom => "Top-Middle-Bottom",
            ViaStyle::FullStack => "Full Stack",
        }
    }
}

/// The options of Add Stitching to Net, in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct StitchOpts {
    pub net: String,
    /// Constrain Area: the vias stay inside `area` (drawn with Edit Area...); off = the whole board.
    pub constrain_area: bool,
    /// The drawn area (board nm); empty until Edit Area... drew one.
    pub area: Vec<Pt>,
    /// Where the lattice starts (Offset X / Y).
    pub offset_x_mm: f64,
    pub offset_y_mm: f64,
    pub grid_mm: f64,
    pub stagger: bool,
    /// "Anchor pattern to": on = a lattice node sits on `anchor` of the area's bounding box (plus the offset); off =
    /// the top-left corner.
    pub anchor_on: bool,
    pub anchor: Anchor,
    /// The stitching area the dialog edits (opened by a double click on one of its vias); None = Add a new one.
    pub edit_area: Option<u32>,
    /// Default Via/Pad Clearance: the least gap from a via to tracks, pads, vias and other-net copper (the
    /// clearance rule wins when larger).
    pub clearance_mm: f64,
    /// Min Boundary Clearance: the distance kept from the area's outline.
    pub edge_mm: f64,
    pub style: ViaStyle,
    /// Simple diameter (also the start of the other styles).
    pub dia_mm: f64,
    pub hole_mm: f64,
    /// Top-Middle-Bottom: top pad, inner pads and bottom pad diameters.
    pub tmb_mm: [f64; 3],
    /// Full Stack: the pad diameter of each copper layer (a layer not listed uses `dia_mm`).
    pub full_mm: Vec<(Layer, f64)>,
    /// Drill pair (copper span) of the vias.
    pub from: Layer,
    pub to: Layer,
    /// Via template the values came from (`Stackup::via_template_list`); None = Custom.
    pub template: Option<String>,
    pub locked: bool,
    /// Solder Mask Expansions: false = expansion and tenting from the rules; true = Specify (the tenting checkboxes
    /// apply; the expansion value has no place in the via model and stays greyed).
    pub mask_specify: bool,
    pub mask_mm: f64,
    pub tent_top: bool,
    pub tent_bottom: bool,
}

/// Diameter and hole of the via of a net's class, in mm.
fn class_via_mm(pcb: &Pcb, net: &str) -> (f64, f64) {
    pcb.net_by_name(net)
        .map(|id| {
            let c = pcb.net_class_of(id);
            (c.via_dia.mm64(), c.via_hole.mm64())
        })
        .unwrap_or((0.6, 0.3))
}

/// Rule props of a net (its name and classes).
fn net_props(pcb: &Pcb, net: &str) -> ObjectProps {
    match pcb.net_by_name(net).and_then(|id| pcb.net(id)) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

/// Load values from Routing Via Style Rule: the net class's via, brought inside the Routing Vias rule's range.
pub fn rule_via_mm(pcb: &Pcb, net: &str) -> (f64, f64) {
    let (d, h) = class_via_mm(pcb, net);
    let (min_d, max_d, min_h, max_h) = pcb.rules.via_size(&net_props(pcb, net));
    (
        d.clamp(min_d.mm64(), max_d.mm64().max(min_d.mm64())),
        h.clamp(min_h.mm64(), max_h.mm64().max(min_h.mm64())),
    )
}

/// The Same Net Clearances status line: the clearance rule written for the net (not the board-wide one), or that
/// none is and the default below is used.
pub fn clearance_status(pcb: &Pcb, net: &str, mm: bool) -> String {
    let props = net_props(pcb, net);
    match pcb
        .rules
        .rule_for_pair("Clearance", &props, &props)
        .filter(|r| r.scope != Scope::All || r.scope2 != Scope::All)
    {
        Some(r) => {
            let min = pcb.rules.clearance(&props, &props);
            format!(
                "Rule \"{}\" applies ({}). The larger of it and the default below is kept.",
                r.name,
                len_text(min.mm64(), mm)
            )
        }
        None => "No applicable design rule detected. The default clearance defined below will be used.".to_string(),
    }
}

/// Adds a Clearance rule for `net` with gap `min`, first in the priority list of the clearance rules (so it wins
/// over the board-wide one). Returns its name ("Clearance GND", "Clearance GND 2", ...).
pub fn add_net_clearance_rule(rs: &mut crate::model::RuleSet, net: &str, min: Nm) -> Result<String, String> {
    let name = super::view_rules_tree::add_rule_of_kind(rs, "Clearance")?;
    let new_name = super::view_rules_tree::unique_name(rs, &format!("Clearance {net}"));
    if let Some(r) = rs.rules.iter_mut().find(|r| r.name == name) {
        r.name = new_name.clone();
        r.scope = Scope::Net(net.to_string());
        r.kind = crate::model::RuleKind::Clearance { min };
    }
    super::view_rules_tree::set_priority(rs, &new_name, 1)?;
    Ok(new_name)
}

/// A net to start from: GND when the board has it, else the first named net.
fn default_net(pcb: Option<&Pcb>) -> String {
    let Some(p) = pcb else { return String::new() };
    if p.net_by_name("GND").is_some() {
        return "GND".into();
    }
    p.nets.iter().find(|n| !n.name.is_empty()).map(|n| n.name.clone()).unwrap_or_default()
}

impl StitchOpts {
    /// Pad diameter of a Full Stack layer in mm (the simple diameter when the layer is not listed).
    pub fn full_get(&self, layer: Layer) -> f64 {
        self.full_mm.iter().find(|(l, _)| *l == layer).map_or(self.dia_mm, |(_, d)| *d)
    }

    /// Sets the Full Stack pad diameter of one layer.
    pub fn full_set(&mut self, layer: Layer, dia: f64) {
        match self.full_mm.iter_mut().find(|(l, _)| *l == layer) {
            Some(e) => e.1 = dia,
            None => self.full_mm.push((layer, dia)),
        }
    }

    /// The via stack these options describe on a board whose copper layers are `copper` (top to bottom).
    pub fn stack(&self, copper: &[Layer]) -> ViaStack {
        match self.style {
            ViaStyle::Simple => ViaStack::Simple,
            ViaStyle::TopMiddleBottom => {
                let [t, m, b] = self.tmb_mm;
                ViaStack::TopMidBottom {
                    top: Nm::from_mm(t),
                    mid: Nm::from_mm(m),
                    bottom: Nm::from_mm(b),
                }
            }
            ViaStyle::FullStack => ViaStack::Full(copper.iter().map(|&l| (l, Nm::from_mm(self.full_get(l)))).collect()),
        }
    }

    /// The smallest pad diameter the style uses, in mm (the one the hole must stay under).
    pub fn smallest_pad_mm(&self, copper: &[Layer]) -> f64 {
        match self.style {
            ViaStyle::Simple => self.dia_mm,
            ViaStyle::TopMiddleBottom => self.tmb_mm.iter().copied().fold(f64::MAX, f64::min),
            ViaStyle::FullStack => copper.iter().map(|&l| self.full_get(l)).fold(f64::MAX, f64::min),
        }
    }

    /// The options of a stitching area that exists, for editing it (`edit_area` names it; OK makes its vias again).
    pub fn from_area(pcb: &Pcb, a: &StitchArea) -> Self {
        let mut o = Self::for_pcb(Some(pcb));
        o.net = pcb.net(a.net).map(|n| n.name.clone()).unwrap_or_default();
        o.constrain_area = !a.whole_board;
        o.area = if a.whole_board { vec![] } else { a.outline.clone() };
        o.offset_x_mm = a.offset[0].mm64();
        o.offset_y_mm = a.offset[1].mm64();
        o.grid_mm = a.grid.mm64();
        o.stagger = a.stagger;
        o.anchor_on = a.anchor.is_some();
        o.anchor = a.anchor.unwrap_or(Anchor::TopLeft);
        o.edit_area = Some(a.id);
        o.clearance_mm = a.clearance.mm64();
        o.edge_mm = a.boundary_clearance.mm64();
        o.dia_mm = a.dia.mm64();
        o.hole_mm = a.hole.mm64();
        o.tmb_mm = [o.dia_mm; 3];
        o.full_mm.clear();
        match &a.stack {
            ViaStack::Simple => o.style = ViaStyle::Simple,
            ViaStack::TopMidBottom { top, mid, bottom } => {
                o.style = ViaStyle::TopMiddleBottom;
                o.tmb_mm = [top.mm64(), mid.mm64(), bottom.mm64()];
            }
            ViaStack::Full(list) => {
                o.style = ViaStyle::FullStack;
                o.full_mm = list.iter().map(|(l, d)| (*l, d.mm64())).collect();
            }
        }
        (o.from, o.to) = (a.from, a.to);
        o.template = a.template.clone();
        o.locked = a.locked;
        o.mask_specify = a.tented != [false; 2];
        [o.tent_top, o.tent_bottom] = a.tented;
        o
    }

    /// Takes the values of a via template (diameter, hole, stack, span, tenting).
    pub fn use_template(&mut self, t: &crate::model::ViaTemplate) {
        self.template = Some(t.name.clone());
        self.dia_mm = t.dia.mm64();
        self.hole_mm = t.hole.mm64();
        self.from = t.from;
        self.to = t.to;
        match &t.stack {
            ViaStack::Simple => self.style = ViaStyle::Simple,
            ViaStack::TopMidBottom { top, mid, bottom } => {
                self.style = ViaStyle::TopMiddleBottom;
                self.tmb_mm = [top.mm64(), mid.mm64(), bottom.mm64()];
            }
            ViaStack::Full(list) => {
                self.style = ViaStyle::FullStack;
                self.full_mm = list.iter().map(|(l, d)| (*l, d.mm64())).collect();
            }
        }
        if t.tented != [false; 2] {
            self.mask_specify = true;
            [self.tent_top, self.tent_bottom] = t.tented;
        }
    }

    /// The dialog's starting values for a board (the via size is the net class's).
    pub fn for_pcb(pcb: Option<&Pcb>) -> Self {
        let net = default_net(pcb);
        let (dia_mm, hole_mm) = pcb.map(|p| class_via_mm(p, &net)).unwrap_or((0.6, 0.3));
        Self {
            net,
            constrain_area: false,
            area: vec![],
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
            grid_mm: 2.0,
            stagger: true,
            anchor_on: false,
            anchor: Anchor::TopLeft,
            edit_area: None,
            clearance_mm: 0.127,
            edge_mm: 0.0,
            style: ViaStyle::Simple,
            dia_mm,
            hole_mm,
            tmb_mm: [dia_mm; 3],
            full_mm: Vec::new(),
            from: Layer::Top,
            to: Layer::Bottom,
            template: None,
            locked: false,
            mask_specify: false,
            mask_mm: 0.0,
            tent_top: false,
            tent_bottom: false,
        }
    }
}

fn check_via(dia: f64, hole: f64) -> Result<(), String> {
    if dia.is_nan() || dia <= 0.0 {
        return Err("The via diameter must be above 0 mm".into());
    }
    if !(hole > 0.0 && hole < dia) {
        return Err("The hole must be above 0 mm and smaller than the diameter".into());
    }
    Ok(())
}

/// The stitching area the options describe (its id is set when it is added). Pure.
pub fn stitch_area_of(pcb: &Pcb, o: &StitchOpts) -> Result<StitchArea, String> {
    let net = pcb.net_by_name(&o.net).ok_or("Pick a net for the stitching vias")?;
    check_via(o.dia_mm, o.hole_mm)?;
    if o.grid_mm.is_nan() || o.grid_mm <= 0.0 {
        return Err("The grid must be above 0 mm".into());
    }
    if o.edge_mm < 0.0 || o.clearance_mm < 0.0 {
        return Err("The clearances must be 0 mm or more".into());
    }
    let copper = pcb.stackup.copper_layers();
    if o.style != ViaStyle::Simple && o.smallest_pad_mm(&copper) <= o.hole_mm {
        return Err("Every pad must be wider than the hole".into());
    }
    if o.constrain_area && o.area.len() < 3 {
        return Err("Constrain Area: draw the area with Edit Area...".into());
    }
    let whole = !o.constrain_area;
    Ok(StitchArea {
        id: 0,
        outline: if whole { stitching::board_polygon(pcb) } else { o.area.clone() },
        whole_board: whole,
        net,
        grid: Nm::from_mm(o.grid_mm),
        offset: [Nm::from_mm(o.offset_x_mm), Nm::from_mm(o.offset_y_mm)],
        stagger: o.stagger,
        anchor: o.anchor_on.then_some(o.anchor),
        clearance: Nm::from_mm(o.clearance_mm),
        boundary_clearance: Nm::from_mm(o.edge_mm),
        dia: Nm::from_mm(o.dia_mm),
        hole: Nm::from_mm(o.hole_mm),
        stack: o.stack(&copper),
        from: o.from,
        to: o.to,
        template: o.template.clone(),
        tented: if o.mask_specify { [o.tent_top, o.tent_bottom] } else { [false; 2] },
        locked: o.locked,
    })
}

/// A length for the illustrations and the status line: millimetres or mil.
fn len_text(mm_v: f64, metric: bool) -> String {
    if metric {
        format!("{mm_v:.3}mm").replace(".000mm", "mm")
    } else {
        format!("{:.1}mil", mm_v / 0.0254)
    }
}

/// A length field in the dialog's unit (`v` stays in mm).
fn len_edit(ui: &mut egui::Ui, v: &mut f64, enabled: bool, metric: bool, range: std::ops::RangeInclusive<f64>) -> egui::Response {
    let k = if metric { 1.0 } else { 1.0 / 0.0254 };
    let mut shown = *v * k;
    let r = ui.add_enabled(
        enabled,
        egui::DragValue::new(&mut shown)
            .range(range.start() * k..=range.end() * k)
            .speed(if metric { 0.01 } else { 0.5 })
            .max_decimals(if metric { 3 } else { 1 })
            .suffix(if metric { "mm" } else { "mil" }),
    );
    if r.changed() {
        *v = shown / k;
    }
    r
}

/// Name of a copper layer in the dialog ("Top", "L2", "Bottom").
fn layer_name(l: Layer) -> String {
    crate::pcb::props_via::short_layer(l)
}

use ui_kit::group_box as group;

/// Copper and hole colours of the illustrations (a gold ring on the dialog's grey).
const RING: Color32 = Color32::from_rgb(0xd9, 0xa8, 0x2e);
const ARROW: Color32 = Color32::from_rgb(0xa8, 0xb8, 0xd8);

/// A ring (via seen from above) at `c`: outer radius `r`, hole radius `h`.
fn ring(p: &egui::Painter, c: egui::Pos2, r: f32, h: f32, bg: Color32) {
    p.circle_filled(c, r, RING);
    p.circle_filled(c, h, bg);
}

/// An arrow head at `tip` pointing along `dir` (unit vector).
fn head(p: &egui::Painter, tip: egui::Pos2, dir: egui::Vec2, col: Color32) {
    let n = egui::vec2(-dir.y, dir.x);
    let s = egui::Stroke::new(1.0_f32, col);
    p.line_segment([tip, tip - dir * 6.0 + n * 3.0], s);
    p.line_segment([tip, tip - dir * 6.0 - n * 3.0], s);
}

/// A dimension arrow between `a` and `b` with heads at both ends.
fn dim(p: &egui::Painter, a: egui::Pos2, b: egui::Pos2, col: Color32) {
    let d = (b - a).normalized();
    p.line_segment([a, b], egui::Stroke::new(1.0_f32, col));
    head(p, b, d, col);
    head(p, a, -d, col);
}

/// The Stitching Parameters illustration: three rows of vias (3, 2, 3 with Stagger; 3, 3, 3 without) and the grid
/// pitch as an arrow between two vias of the bottom row, with the guide lines down from their centres.
fn paint_grid(ui: &mut egui::Ui, stagger: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 122.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let bg = ui.visuals().window_fill;
    let (r, h, pitch) = (15.0_f32, 6.5_f32, 37.0_f32);
    let dy = if stagger { pitch * 0.866 } else { pitch };
    let cx = rect.center().x;
    let y0 = rect.top() + 4.0 + r;
    let mut bottom = vec![];
    for row in 0..3 {
        let y = y0 + row as f32 * dy;
        let n = if stagger && row == 1 { 2 } else { 3 };
        let first = cx - (n - 1) as f32 * pitch / 2.0;
        for k in 0..n {
            let c = egui::pos2(first + k as f32 * pitch, y);
            ring(&p, c, r, h, bg);
            if row == 2 {
                bottom.push(c);
            }
        }
    }
    // The pitch: guide lines down from the centres of two vias and the arrow between them.
    let (a, b) = (bottom[1], bottom[2]);
    let y = a.y + r + 10.0;
    let guide = egui::Stroke::new(1.0_f32, ui_kit::pal::TEXT);
    p.line_segment([a, egui::pos2(a.x, y + 4.0)], guide);
    p.line_segment([b, egui::pos2(b.x, y + 4.0)], guide);
    dim(&p, egui::pos2(a.x, y), egui::pos2(b.x, y), ui_kit::pal::TEXT);
}

/// The Via Style illustration: a via seen from above with the hole size (arrow across the hole, top left) and the
/// diameter (arrow across the ring, bottom right) on their guide lines.
fn paint_via(ui: &mut egui::Ui, size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter_at(rect);
    let bg = ui.visuals().window_fill;
    let c = rect.center() + egui::vec2(0.0, 12.0);
    let (r, h) = (32.0_f32, 12.0_f32);
    let line = egui::Stroke::new(1.0_f32, ui_kit::pal::WEAK);
    // Centre lines.
    p.line_segment([c - egui::vec2(r + 18.0, 0.0), c + egui::vec2(r + 18.0, 0.0)], line);
    p.line_segment([c - egui::vec2(0.0, r + 14.0), c + egui::vec2(0.0, r + 14.0)], line);
    ring(&p, c, r, h, bg);
    // Hole: two guide lines at 45 degrees touching the hole, the arrow across them up and to the left.
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let d = egui::vec2(-k, -k);
    let n = egui::vec2(k, -k);
    for s in [-1.0_f32, 1.0] {
        let o = c + n * h * s;
        p.line_segment([o - d * 10.0, o + d * (r + 30.0)], line);
    }
    let at = c + d * (r + 24.0);
    dim(&p, at - n * h, at + n * h, ARROW);
    // Diameter: guide lines touching the ring, the arrow across them down and to the right.
    for s in [-1.0_f32, 1.0] {
        let o = c + n * r * s;
        p.line_segment([o + d * 10.0, o - d * (r + 22.0)], line);
    }
    let at = c - d * (r + 16.0);
    dim(&p, at - n * r, at + n * r, ARROW);
}

/// The Full Stack table: one row per copper layer with its pad diameter (edits write `o.full_mm`).
fn full_stack_table(ui: &mut egui::Ui, o: &mut StitchOpts, copper: &[Layer]) {
    let defs = [ColumnDef::new("layer", "Layer", true, 120.0), ColumnDef::new("dia", "Diameter", true, 160.0)];
    let mut saved = SavedColumns::load(ui.ctx(), "stitch_full_stack", &defs);
    let ids = saved.set.visible_ids(&defs);
    let rows: Vec<(Layer, f64)> = copper.iter().map(|&l| (l, o.full_get(l))).collect();
    let mut none = None;
    ui_kit::in_form(ui, |ui| {
        Table::new("stitch_full_stack", &[]).not_selectable().columns(&mut saved.set, &defs).show(
            ui,
            rows.len(),
            &mut none,
            &mut |ui: &mut egui::Ui, row: usize, col: usize, rect: egui::Rect, _: bool| {
                let mut c = cell_ui(ui, rect);
                let (layer, d) = rows[row];
                match ids[col].as_str() {
                    "layer" => {
                        c.label(layer_name(layer));
                    }
                    _ => {
                        let mut v = d;
                        if c.add(egui::DragValue::new(&mut v).range(0.05..=10.0).speed(0.01).suffix(" mm")).changed() {
                            o.full_set(layer, v);
                        }
                    }
                }
            },
            &mut |_, _| {},
        );
    });
    saved.end(ui);
}

/// How a shielding call is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ShieldMethod {
    /// Vias on both sides of the tracks (a fence).
    #[default]
    ViaFence,
    /// Tracks of the shield net beside the tracks, stitched with vias.
    GuardTraces,
}

/// The options of Add Shielding to Net, in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct ShieldingOpts {
    pub method: ShieldMethod,
    /// Net whose tracks are shielded.
    pub source_net: String,
    /// Net of the shield copper (usually GND).
    pub shield_net: String,
    pub pitch_mm: f64,
    pub dia_mm: f64,
    pub hole_mm: f64,
    /// Fence only: vias only where the shield net has a plane or pour under them.
    pub require_plane: bool,
    /// Guard only: copper gap; 0 = the clearance rule.
    pub gap_mm: f64,
    /// Guard only: width of the guard tracks; 0 = the shield net's preferred width.
    pub guard_width_mm: f64,
}

impl ShieldingOpts {
    /// The dialog's starting values: GND (or the first net) shields the first other net.
    pub fn for_pcb(pcb: Option<&Pcb>) -> Self {
        let shield_net = default_net(pcb);
        let source_net = pcb
            .and_then(|p| p.nets.iter().find(|n| !n.name.is_empty() && n.name != shield_net).map(|n| n.name.clone()))
            .unwrap_or_default();
        let (dia_mm, hole_mm) = pcb.map(|p| class_via_mm(p, &shield_net)).unwrap_or((0.6, 0.3));
        Self {
            method: ShieldMethod::ViaFence,
            source_net,
            shield_net,
            pitch_mm: 2.0,
            dia_mm,
            hole_mm,
            require_plane: false,
            gap_mm: 0.0,
            guard_width_mm: 0.0,
        }
    }
}

/// The core call a shielding dialog makes.
pub struct ShieldCall {
    pub method: ShieldMethod,
    pub src: Source,
    pub opts: CoreShield,
}

/// Maps the shielding options to the core (`shield::via_fence` / `shield::guard_traces`). Pure.
pub fn shielding_call(pcb: &Pcb, o: &ShieldingOpts) -> Result<ShieldCall, String> {
    let src = pcb.net_by_name(&o.source_net).ok_or("Pick the net to shield")?;
    let shield_id = pcb.net_by_name(&o.shield_net).ok_or("Pick the shield net")?;
    check_via(o.dia_mm, o.hole_mm)?;
    if o.pitch_mm.is_nan() || o.pitch_mm <= 0.0 {
        return Err("The pitch must be above 0 mm".into());
    }
    if o.gap_mm < 0.0 || o.guard_width_mm < 0.0 {
        return Err("Gap and guard width must be 0 mm or more (0 = default)".into());
    }
    Ok(ShieldCall {
        method: o.method,
        src: Source::Net(src),
        opts: CoreShield {
            shield: shield_id,
            pitch: Nm::from_mm(o.pitch_mm),
            via_dia: Nm::from_mm(o.dia_mm),
            via_hole: Nm::from_mm(o.hole_mm),
            require_plane: o.require_plane && o.method == ShieldMethod::ViaFence,
            gap: (o.gap_mm > 0.0).then(|| Nm::from_mm(o.gap_mm)),
            width: (o.guard_width_mm > 0.0).then(|| Nm::from_mm(o.guard_width_mm)),
            min_clear: None,
        },
    })
}

/// A combo box of net names that writes the choice to `value`.
fn net_combo(ui: &mut egui::Ui, salt: &str, value: &mut String, names: &[String]) {
    crate::ui_kit::combo(ui, salt, value.clone(), crate::ui_kit::ComboW::Medium, |ui| {
        for n in names {
            if ui.selectable_label(n == value, n).clicked() {
                *value = n.clone();
            }
        }
    });
}

/// OK and Cancel at the bottom right; OK is off while the options do not make a valid call.
/// Returns Some(0) for OK and Some(1) for Cancel.
fn ok_cancel(ui: &mut egui::Ui, ok_enabled: bool) -> Option<usize> {
    let mut hit = None;
    ui_kit::dialog_buttons(ui, |ui| {
        ui_kit::dialog_right(ui, |ui| {
            if crate::ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                hit = Some(1);
            }
            if crate::ui_kit::fit_button_enabled(ui, ok_enabled, "OK", &["OK", "Cancel"]).clicked() {
                hit = Some(0);
            }
        });
    });
    hit
}

/// What a button of the stitching dialog asks for, besides OK and Cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StitchHit {
    Ok,
    Cancel,
    EditArea,
    NewRule,
    ViaTypes,
}

impl WorkbenchApp {
    /// Tools > Via Stitching/Shielding > Add Stitching to Net...: the options last used on this board (while its net
    /// is still there), else the defaults.
    pub(super) fn open_stitch_dialog(&mut self) {
        if self.kind_tag() != 2 {
            self.status = "Open a PCB to add stitching vias".into();
            return;
        }
        let kept = self.active.and_then(|id| self.states.get(&id)).and_then(|s| s.stitch_opts.clone());
        let mut o = match (kept, self.active_pcb()) {
            (Some(o), Some(p)) if p.net_by_name(&o.net).is_some() => o,
            _ => StitchOpts::for_pcb(self.active_pcb()),
        };
        // The menu adds a new area, even after an area was edited.
        if o.edit_area.take().is_some() {
            o.area.clear();
            o.constrain_area = false;
        }
        self.dialog = Some(Dialog::Stitching(o));
    }

    /// The stitching dialog on the area with `id` of the active board (a double click on one of its vias): its values,
    /// and OK makes its vias again.
    pub(super) fn open_stitch_edit(&mut self, id: u32) {
        let Some(o) = self
            .active_pcb()
            .and_then(|p| p.stitch_areas.iter().find(|a| a.id == id).map(|a| StitchOpts::from_area(p, a)))
        else {
            return;
        };
        self.keep_stitch_opts(&o);
        self.dialog = Some(Dialog::Stitching(o));
    }

    /// Keeps the stitching options of the active board for the next time the dialog opens.
    fn keep_stitch_opts(&mut self, o: &StitchOpts) {
        if let Some(id) = self.active {
            self.state(id).stitch_opts = Some(o.clone());
        }
    }

    /// Tools > Via Stitching/Shielding > Add Shielding to Net...
    pub(super) fn open_shield_dialog(&mut self) {
        if self.kind_tag() != 2 {
            self.status = "Open a PCB to add shielding".into();
            return;
        }
        let o = ShieldingOpts::for_pcb(self.active_pcb());
        self.dialog = Some(Dialog::Shielding(o));
    }

    /// Adds a shielding group made on the active document.
    fn record_group(&mut self, kind: GroupKind, net: &str, report: ShieldReport) {
        if let Some(id) = self.active {
            self.state(id).via_groups.push(ViaGroup {
                kind,
                net: net.to_string(),
                report,
            });
        }
    }

    /// Applies Add Stitching to Net to the active board: a new stitching area with its vias (one undo step), selected.
    pub(super) fn apply_stitch(&mut self, o: &StitchOpts) {
        self.keep_stitch_opts(o);
        let res = self.pcb_step(|pcb| {
            let area = match stitch_area_of(pcb, o) {
                Ok(a) => a,
                Err(e) => return (Err(e), false),
            };
            // Editing an area: its values are replaced (its id stays) and its vias made again, or nothing changes.
            if let Some(i) = o.edit_area.and_then(|id| pcb.stitch_area_index(id)) {
                let old = pcb.stitch_areas[i].clone();
                pcb.stitch_areas[i] = StitchArea { id: old.id, ..area };
                return match stitching::regenerate(pcb, i) {
                    Ok(r) => (Ok((i, r)), true),
                    Err(e) => {
                        // `regenerate` put the old vias back.
                        pcb.stitch_areas[i] = old;
                        (Err(e), false)
                    }
                };
            }
            match stitching::add_area(pcb, area) {
                Ok(r) => (Ok(r), true),
                Err(e) => (Err(e), false),
            }
        });
        match res {
            None => self.status = "Open a PCB to add stitching vias".into(),
            Some(Err(e)) => {
                self.status = e.clone();
                self.info("Via Stitching", e);
            }
            Some(Ok((idx, rep))) => {
                self.with_pcb(|_, st| {
                    st.sel = PcbSel::StitchArea(idx);
                    st.multi.clear();
                    false
                });
                let verb = if o.edit_area.is_some() { "Updated the" } else { "Added a" };
                let text = format!(
                    "{verb} stitching area with {} via(s) on {}, {} position(s) refused by the clearances",
                    rep.placed, o.net, rep.rejected
                );
                self.status = text.clone();
                self.info("Via Stitching", text);
            }
        }
    }

    /// Edit Area... of the dialog: the dialog closes, the outline is drawn on the board, then the dialog comes back
    /// (`stitch_area_drawn`).
    pub(super) fn stitch_edit_area(&mut self, o: StitchOpts) {
        self.keep_stitch_opts(&o);
        self.dialog = None;
        self.with_pcb(|_, st| {
            crate::pcb::stitch_area::begin_draw(st, crate::pcb::stitch_area::DrawTarget::Dialog);
            false
        });
        self.status = "Click the corners of the stitching area; click the first corner, double-click, right-click or Esc to end".into();
    }

    /// The Edit Area drawing ended: the dialog opens again with the outline (Constrain Area on), or as it was when the
    /// drawing was dropped.
    pub(super) fn stitch_area_drawn(&mut self, ring: Option<Vec<Pt>>) {
        let kept = self.active.and_then(|id| self.states.get(&id)).and_then(|s| s.stitch_opts.clone());
        let mut o = kept.unwrap_or_else(|| StitchOpts::for_pcb(self.active_pcb()));
        if let Some(r) = ring {
            o.area = r;
            o.constrain_area = true;
        }
        self.keep_stitch_opts(&o);
        self.dialog = Some(Dialog::Stitching(o));
    }

    /// Create new clearance rule...: a Clearance rule for the stitching net (the dialog's Default Via/Pad Clearance as
    /// its gap) is added to the board's rules, and the rules editor opens on it.
    /// Returns the new rule's name.
    pub(super) fn stitch_new_rule(&mut self, o: StitchOpts) -> Option<String> {
        self.keep_stitch_opts(&o);
        let board = self.active;
        self.open_rules_editor();
        let rid = self.active.filter(|id| Some(*id) != board)?;
        let mut made = String::new();
        let net = o.net.clone();
        let min = Nm::from_mm(o.clearance_mm);
        let ok = self.rules_apply(rid, |rs| {
            made = add_net_clearance_rule(rs, &net, min)?;
            Ok(())
        });
        if !ok {
            return None;
        }
        self.status = format!("Added clearance rule \"{made}\" for {}", o.net);
        Some(made)
    }

    /// The labels of the stitching areas (Remove Via Stitching Group's chooser, Stitching Groups...).
    pub(super) fn via_group_items(&self, kind: GroupKind) -> Vec<(usize, String)> {
        match kind {
            GroupKind::Stitching => self
                .active_pcb()
                .map(|p| {
                    p.stitch_areas
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let n = p.vias.iter().filter(|v| v.stitch_area == Some(a.id)).count();
                            let net = p.net(a.net).map_or(String::new(), |x| x.name.clone());
                            (i, format!("Area {}: {} via(s) on {}", i + 1, n, net))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            GroupKind::Shielding => self
                .active
                .and_then(|id| self.states.get(&id))
                .map(|s| {
                    s.via_groups
                        .iter()
                        .enumerate()
                        .filter(|(_, g)| g.kind == kind)
                        .enumerate()
                        .map(|(k, (i, g))| (i, format!("Group {}: {} via(s) on {}", k + 1, g.report.vias.len(), g.net)))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The group of `kind` that holds the selection: the selected stitching area (or the area of the selected via),
    /// the shielding group of the selected via.
    fn group_at_selection(&self, id: u64, kind: GroupKind) -> Option<usize> {
        let pcb = self.active_pcb()?;
        let st = self.states.get(&id)?;
        match (kind, st.pcb.sel) {
            (GroupKind::Stitching, PcbSel::StitchArea(i)) => Some(i),
            (GroupKind::Stitching, PcbSel::Via(vi)) => stitching::area_of_via(pcb, vi),
            (GroupKind::Shielding, PcbSel::Via(vi)) => {
                let pos: Pt = pcb.vias.get(vi)?.pos;
                st.via_groups
                    .iter()
                    .enumerate()
                    .find(|(_, g)| g.kind == kind && g.report.vias.contains(&pos))
                    .map(|(i, _)| i)
            }
            _ => None,
        }
    }

    /// Remove Via Stitching Group / Remove Via Shielding Group. `pick` is the area index (stitching) or the index in
    /// the document's group list (shielding), from the chooser. Without it: the group of the selection, else the only
    /// one, else a chooser opens.
    pub(super) fn remove_via_group(&mut self, kind: GroupKind, pick: Option<usize>) {
        let Some(id) = self.active else {
            self.status = "Open a PCB first".into();
            return;
        };
        let items = self.via_group_items(kind);
        let idx = match pick.or_else(|| self.group_at_selection(id, kind)) {
            Some(i) => i,
            None => match items.len() {
                0 => {
                    self.status = format!("No {} group on this board", kind.label());
                    return;
                }
                1 => items[0].0,
                _ => {
                    self.dialog = Some(Dialog::ViaGroups { kind, items, sel: 0 });
                    return;
                }
            },
        };
        let text = match kind {
            GroupKind::Stitching => {
                let net = self
                    .active_pcb()
                    .and_then(|p| p.stitch_areas.get(idx).and_then(|a| p.net(a.net)))
                    .map_or(String::new(), |n| n.name.clone());
                let res = self.pcb_step(|pcb| {
                    if pcb.stitch_areas.get(idx).is_some_and(|a| a.locked) {
                        return (Err("The stitching area is locked".to_string()), false);
                    }
                    let n = stitching::remove_area(pcb, idx);
                    (Ok(n), true)
                });
                self.with_pcb(|_, st| {
                    crate::pcb::selection::clear(st);
                    false
                });
                match res {
                    Some(Ok(n)) => format!("Removed the stitching area on {net} and its {n} via(s)"),
                    Some(Err(e)) => e,
                    None => return,
                }
            }
            GroupKind::Shielding => {
                let Some(group) = self.states.get(&id).and_then(|s| s.via_groups.get(idx)).cloned() else {
                    return;
                };
                let res = self.pcb_step(|pcb| {
                    let (v, t) = shield::remove_shielding(pcb, &group.report);
                    ((v, t), v + t > 0)
                });
                if let Some(s) = self.states.get_mut(&id) {
                    if idx < s.via_groups.len() {
                        s.via_groups.remove(idx);
                    }
                }
                let (v, t) = res.unwrap_or((0, 0));
                format!("Removed {v} via(s) and {t} track(s) of the {} group on {}", kind.label(), group.net)
            }
        };
        self.status = text.clone();
        self.info(kind.label(), text);
    }

    /// Add Stitching to Net dialog (reference 101113). OK queues `Action::Stitch`; Edit Area..., Create new clearance
    /// rule... and Via Types... queue their actions (the dialog comes back after Edit Area).
    pub(super) fn stitch_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::Stitching(o) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let metric = self.units_mm;
        let pcb = self.active_pcb();
        let check: Option<Result<(), String>> = pcb.map(|p| stitch_area_of(p, &*o).map(|_| ()));
        let names: Vec<String> = pcb
            .map(|p| p.nets.iter().map(|n| n.name.clone()).filter(|n| !n.is_empty()).collect())
            .unwrap_or_default();
        let copper: Vec<Layer> = pcb.map(|p| p.stackup.copper_layers()).unwrap_or_else(|| vec![Layer::Top, Layer::Bottom]);
        let pairs = pcb.map(|p| p.stackup.drill_pairs_or_default()).unwrap_or_default();
        let templates = pcb.map(|p| p.stackup.via_template_list()).unwrap_or_default();
        let status = pcb.map(|p| clearance_status(p, &o.net, metric)).unwrap_or_default();
        let rule_vias = pcb.map(|p| rule_via_mm(p, &o.net));
        let mut hit = None;
        let title = format!("Add Stitching to Net [{}]", if metric { "mm" } else { "mil" });
        dialogs::DlgWin::new(&title, shot).fixed([840.0, 760.0]).show(ctx, |ui| {
            let body_h = ui.available_height() - 50.0;
            egui::ScrollArea::vertical().max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                ui_kit::two_columns(ui, 12.0, |ui, col| {
                    if col == 0 {
                        group(ui, "Stitching Parameters", |ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut o.constrain_area, "Constrain Area");
                                ui.add_space(12.0);
                                let r = ui_kit::fit_button_enabled(ui, o.constrain_area && pcb.is_some(), "Edit Area...", &["Edit Area..."]);
                                if r.clicked() {
                                    hit = Some(StitchHit::EditArea);
                                }
                            });
                            if o.constrain_area {
                                let text = if o.area.len() >= 3 {
                                    format!("Area of {} corners drawn", o.area.len())
                                } else {
                                    "No area yet: draw it with Edit Area...".to_string()
                                };
                                hint(ui, &text);
                            }
                            ui_kit::prop_row(ui, "Offset X", |ui| len_edit(ui, &mut o.offset_x_mm, true, metric, -1000.0..=1000.0));
                            ui_kit::prop_row(ui, "Offset Y", |ui| len_edit(ui, &mut o.offset_y_mm, true, metric, -1000.0..=1000.0));
                            paint_grid(ui, o.stagger);
                            ui_kit::prop_row(ui, "Grid", |ui| len_edit(ui, &mut o.grid_mm, true, metric, 0.05..=100.0));
                            ui.checkbox(&mut o.stagger, "Stagger alternate rows");
                            // The point of the area's box a lattice node sits on (off: the top-left corner).
                            ui.horizontal_top(|ui| {
                                ui.checkbox(&mut o.anchor_on, "Anchor pattern to").on_hover_text(
                                    "A via of the pattern sits on this point of the area's bounding box (plus the offset); off: the top-left corner",
                                );
                                ui.add_space(8.0);
                                ui_kit::anchor9_grid(ui, o.anchor_on, &mut o.anchor);
                            });
                        });
                        group(ui, "Same Net Clearances", |ui| {
                            hint(ui, &status);
                            ui.add_space(2.0);
                            if ui_kit::fit_button_enabled(
                                ui,
                                pcb.is_some() && !o.net.is_empty(),
                                "Create new clearance rule...",
                                &["Create new clearance rule..."],
                            )
                            .on_hover_text("Adds a Clearance rule for this net with the default clearance below, and opens it in the rules editor")
                            .clicked()
                            {
                                hit = Some(StitchHit::NewRule);
                            }
                            ui_kit::prop_row(ui, "Default Via/Pad Clearance", |ui| {
                                len_edit(ui, &mut o.clearance_mm, true, metric, 0.0..=10.0)
                            });
                            ui_kit::prop_row(ui, "Min Boundary Clearance", |ui| len_edit(ui, &mut o.edge_mm, true, metric, 0.0..=10.0));
                        });
                        return;
                    }
                    // ---- right column
                    {
                        group(ui, "Via Style", |ui| {
                            group(ui, "Diameters", |ui| {
                                ui.horizontal(|ui| {
                                    for st in ViaStyle::ALL {
                                        if ui.radio(o.style == st, st.label()).clicked() && o.style != st {
                                            o.style = st;
                                            o.template = None;
                                        }
                                    }
                                });
                            });
                            ui.horizontal_top(|ui| {
                                paint_via(ui, egui::vec2(170.0, 150.0));
                                ui.vertical(|ui| {
                                    ui.add_space(6.0);
                                    let before = (o.dia_mm, o.hole_mm, o.tmb_mm);
                                    let row = |ui: &mut egui::Ui, label: &str, v: &mut f64| {
                                        ui.horizontal(|ui| {
                                            ui.add_sized([96.0, 20.0], egui::Label::new(label));
                                            len_edit(ui, v, true, metric, 0.05..=10.0);
                                        });
                                    };
                                    row(ui, "Hole Size", &mut o.hole_mm);
                                    ui.horizontal(|ui| {
                                        ui.add_sized([96.0, 20.0], egui::Label::new("Tolerance"));
                                        ui.add_enabled(false, egui::Label::new("+ N/A   \u{2212} N/A"))
                                            .on_disabled_hover_text("The tolerance of a stitching via is not set here");
                                    });
                                    match o.style {
                                        ViaStyle::Simple => row(ui, "Diameter", &mut o.dia_mm),
                                        ViaStyle::TopMiddleBottom => {
                                            row(ui, "Top", &mut o.tmb_mm[0]);
                                            row(ui, "Middle", &mut o.tmb_mm[1]);
                                            row(ui, "Bottom", &mut o.tmb_mm[2]);
                                        }
                                        ViaStyle::FullStack => {
                                            hint(ui, "Diameters per layer: the table below.");
                                        }
                                    }
                                    if (o.dia_mm, o.hole_mm, o.tmb_mm) != before {
                                        o.template = None;
                                    }
                                });
                            });
                            if o.style == ViaStyle::FullStack {
                                full_stack_table(ui, o, &copper);
                            }
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let label = "Load values from Routing Via Style Rule";
                                    if ui_kit::fit_button_enabled(ui, rule_vias.is_some(), label, &[label]).clicked() {
                                        if let Some((d, h)) = rule_vias {
                                            (o.dia_mm, o.hole_mm) = (d, h);
                                            o.style = ViaStyle::Simple;
                                            o.template = None;
                                        }
                                    }
                                });
                            });
                        });
                        group(ui, "Via Template", |ui| {
                            ui_kit::prop_row(ui, "Template", |ui| {
                                let now = o.template.clone().unwrap_or_else(|| "Custom".into());
                                ui.add_enabled_ui(!templates.is_empty(), |ui| {
                                    ui_kit::combo(ui, "stitch_template", now, ui_kit::ComboW::Medium, |ui| {
                                        if ui.selectable_label(o.template.is_none(), "Custom").clicked() {
                                            o.template = None;
                                        }
                                        for t in &templates {
                                            if ui.selectable_label(o.template.as_deref() == Some(t.name.as_str()), t.name.as_str()).clicked() {
                                                o.use_template(t);
                                            }
                                        }
                                    });
                                });
                            });
                        });
                        {
                            {
                                group(ui, "Properties", |ui| {
                                    ui_kit::prop_row(ui, "Drill Pair", |ui| {
                                        let now = crate::pcb::props_via::span_text(o.from, o.to, false);
                                        ui_kit::combo(ui, "stitch_pair", now, ui_kit::ComboW::Medium, |ui| {
                                            for dp in &pairs {
                                                let t = crate::pcb::props_via::span_text(dp.from, dp.to, dp.laser);
                                                if ui.selectable_label(o.from == dp.from && o.to == dp.to, t).clicked() {
                                                    (o.from, o.to) = (dp.from, dp.to);
                                                    o.template = None;
                                                }
                                            }
                                        });
                                    });
                                    ui_kit::prop_row(ui, "Net", |ui| {
                                        let before = o.net.clone();
                                        net_combo(ui, "stitch_net", &mut o.net, &names);
                                        if o.net != before && o.template.is_none() {
                                            if let Some(p) = pcb {
                                                (o.dia_mm, o.hole_mm) = class_via_mm(p, &o.net);
                                                o.tmb_mm = [o.dia_mm; 3];
                                                o.full_mm.clear();
                                            }
                                        }
                                    });
                                    ui_kit::lock_row(ui, &mut o.locked);
                                });
                                group(ui, "Solder Mask Expansions", |ui| {
                                    ui.radio_value(&mut o.mask_specify, false, "Expansion value and tenting from rules");
                                    ui.horizontal(|ui| {
                                        ui.radio_value(&mut o.mask_specify, true, "Specify expansion value");
                                        len_edit(ui, &mut o.mask_mm, false, metric, 0.0..=5.0)
                                            .on_disabled_hover_text("A via keeps no expansion value of its own: the rules give it");
                                    });
                                    ui.add_enabled(o.mask_specify, egui::Checkbox::new(&mut o.tent_top, "Force complete tenting on top"));
                                    ui.add_enabled(o.mask_specify, egui::Checkbox::new(&mut o.tent_bottom, "Force complete tenting on bottom"));
                                });
                            }
                        }
                    }
                });
            });
            ui.add_space(4.0);
            match &check {
                None => {
                    ui.colored_label(Color32::from_rgb(0xff, 0x9a, 0x7a), "Open a PCB to place the vias.");
                }
                Some(Err(e)) => {
                    ui.colored_label(Color32::from_rgb(0xff, 0x9a, 0x7a), e.as_str());
                }
                Some(Ok(())) => {}
            }
            ui_kit::dialog_buttons(ui, |ui| {
                if ui_kit::fit_button(ui, "Via Types...", &["Via Types..."])
                    .on_hover_text("Opens the Layer Stack Manager (drill pairs and via types)")
                    .clicked()
                {
                    hit = Some(StitchHit::ViaTypes);
                }
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                        hit = Some(StitchHit::Cancel);
                    }
                    if ui_kit::fit_button_enabled(ui, matches!(check, Some(Ok(()))), "OK", &["OK", "Cancel"]).clicked() {
                        hit = Some(StitchHit::Ok);
                    }
                });
            });
        });
        match hit {
            Some(StitchHit::Ok) => {
                acts.push(Action::Stitch(o.clone()));
                false
            }
            Some(StitchHit::Cancel) => {
                self.keep_stitch_opts(o);
                false
            }
            Some(StitchHit::EditArea) => {
                acts.push(Action::StitchEditArea(o.clone()));
                false
            }
            Some(StitchHit::NewRule) => {
                // The rules editor opens on the new rule (`pcb_rules_pick`, read by `view_rules`).
                if let Some(name) = self.stitch_new_rule(o.clone()) {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("pcb_rules_pick"), name));
                }
                false
            }
            Some(StitchHit::ViaTypes) => {
                self.keep_stitch_opts(o);
                acts.push(Action::LayerStack);
                false
            }
            None => true,
        }
    }

    /// Applies Add Shielding to Net to the active board (one undo step).
    pub(super) fn apply_shield(&mut self, o: &ShieldingOpts) {
        let res = self.pcb_step(|pcb| {
            let call = match shielding_call(pcb, o) {
                Ok(c) => c,
                Err(e) => return (Err(e), false),
            };
            let made = match call.method {
                ShieldMethod::ViaFence => shield::via_fence(pcb, &call.src, &call.opts),
                ShieldMethod::GuardTraces => shield::guard_traces(pcb, &call.src, &call.opts),
            };
            match made {
                Ok(rep) => {
                    let n = rep.vias.len() + rep.tracks.len();
                    (Ok(rep), n > 0)
                }
                Err(e) => (Err(e), false),
            }
        });
        match res {
            None => self.status = "Open a PCB to add shielding".into(),
            Some(Err(e)) => {
                self.status = e.clone();
                self.info("Via Shielding", e);
            }
            Some(Ok(rep)) => {
                let text = format!(
                    "Added shielding on {}: {} via(s), {} guard track(s), {} refused",
                    o.shield_net,
                    rep.vias.len(),
                    rep.tracks.len(),
                    rep.rejected
                );
                if !rep.vias.is_empty() || !rep.tracks.is_empty() {
                    self.record_group(GroupKind::Shielding, &o.shield_net, rep);
                }
                self.status = text.clone();
                self.info("Via Shielding", text);
            }
        }
    }

    /// Add Shielding to Net dialog. OK queues `Action::Shield`; the options are checked first.
    pub(super) fn shield_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::Shielding(o) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let pcb = self.active_pcb();
        let check: Option<Result<(), String>> = pcb.map(|p| shielding_call(p, &*o).map(|_| ()));
        let names: Vec<String> = pcb
            .map(|p| p.nets.iter().map(|n| n.name.clone()).filter(|n| !n.is_empty()).collect())
            .unwrap_or_default();
        let fence = o.method == ShieldMethod::ViaFence;
        let mut keep = true;
        let mut hit = None;
        dialogs::DlgWin::new("Add Shielding to Net [mm]", shot)
            .size([720.0, 480.0])
            .min_size([600.0, 400.0])
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(300.0);
                        group_head(ui, "Method");
                        ui.radio_value(&mut o.method, ShieldMethod::ViaFence, "Via fence beside the tracks");
                        ui.radio_value(&mut o.method, ShieldMethod::GuardTraces, "Guard traces beside the tracks");
                        ui.add_space(6.0);
                        group_head(ui, "Shielded Net");
                        ui.horizontal(|ui| {
                            ui.label("Net");
                            net_combo(ui, "shield_source", &mut o.source_net, &names);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Shield Net");
                            net_combo(ui, "shield_net", &mut o.shield_net, &names);
                        });
                        hint(ui, "Every track of the shielded net is followed; the tracks of a selection are not used yet.");
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(330.0);
                        group_head(ui, "Vias");
                        ui.horizontal(|ui| {
                            ui.label("Pitch");
                            ui.add(egui::DragValue::new(&mut o.pitch_mm).range(0.05..=100.0).speed(0.05).suffix(" mm"));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Diameter");
                            ui.add(egui::DragValue::new(&mut o.dia_mm).range(0.05..=10.0).speed(0.01).suffix(" mm"));
                        });
                        ui.horizontal(|ui| {
                            ui.label("Hole Size");
                            ui.add(egui::DragValue::new(&mut o.hole_mm).range(0.05..=10.0).speed(0.01).suffix(" mm"));
                        });
                        ui.add_space(6.0);
                        group_head(ui, "Fence or Guard");
                        ui.add_enabled(
                            fence,
                            egui::Checkbox::new(&mut o.require_plane, "Only where the shield net has a plane or pour"),
                        );
                        ui.horizontal(|ui| {
                            ui.label("Gap");
                            ui.add_enabled(!fence, egui::DragValue::new(&mut o.gap_mm).range(0.0..=10.0).speed(0.01).suffix(" mm"));
                            hint(ui, "0 = clearance rule");
                        });
                        ui.horizontal(|ui| {
                            ui.label("Guard Width");
                            ui.add_enabled(!fence, egui::DragValue::new(&mut o.guard_width_mm).range(0.0..=10.0).speed(0.01).suffix(" mm"));
                            hint(ui, "0 = preferred width");
                        });
                    });
                });
                match &check {
                    None => {
                        ui.colored_label(Color32::from_rgb(0xff, 0x9a, 0x7a), "Open a PCB to place the shielding.");
                    }
                    Some(Err(e)) => {
                        ui.colored_label(Color32::from_rgb(0xff, 0x9a, 0x7a), e.as_str());
                    }
                    Some(Ok(())) => {}
                }
                hit = ok_cancel(ui, matches!(check, Some(Ok(()))));
            });
        match hit {
            Some(0) => {
                acts.push(Action::Shield(o.clone()));
                keep = false;
            }
            Some(1) => keep = false,
            _ => {}
        }
        keep
    }

    /// The chooser of Remove ... Group when several groups of the kind exist. OK queues the removal.
    pub(super) fn via_groups_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let Dialog::ViaGroups { kind, items, sel } = dialog else { return true };
        let shot = self.shot_path.is_some();
        let kind = *kind;
        let mut keep = true;
        let mut hit = None;
        let title = format!("Remove {} Group", kind.label());
        dialogs::DlgWin::new(&title, shot)
            .size([420.0, 240.0])
            .min_size([320.0, 200.0])
            .show(ctx, |ui| {
                ui.label("Which group to remove?");
                ui.add_space(4.0);
                for (i, (_, text)) in items.iter().enumerate() {
                    ui.radio_value(&mut *sel, i, text.as_str());
                }
                ui.add_space(8.0);
                ui_kit::dialog_buttons(ui, |ui| {
                    ui_kit::dialog_right(ui, |ui| {
                        if crate::ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                            hit = Some(1);
                        }
                        if crate::ui_kit::fit_button_enabled(ui, !items.is_empty(), "Remove", &["Remove"]).clicked() {
                            hit = Some(0);
                        }
                    });
                });
            });
        match hit {
            Some(0) => {
                if let Some((abs, _)) = items.get(*sel) {
                    acts.push(Action::RemoveViaGroup(kind, Some(*abs)));
                }
                keep = false;
            }
            Some(1) => keep = false,
            _ => {}
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A 60 x 40 mm board with GND and a signal net, and one GND track.
    fn board() -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(60.0),
            board_h: Nm::from_mm(40.0),
            ..Default::default()
        };
        let gnd = pcb.add_net("GND", "Default");
        pcb.add_net("SIG", "Default");
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![mm(10.0, 20.0), mm(50.0, 20.0)],
            net: gnd,
        });
        pcb
    }

    #[test]
    fn shielding_options_map_to_the_core_and_refuse_bad_values() {
        let pcb = board();
        let o = ShieldingOpts::for_pcb(Some(&pcb));
        let call = shielding_call(&pcb, &o).unwrap();
        assert_eq!(call.method, ShieldMethod::ViaFence);
        assert!(matches!(call.src, Source::Net(_)));
        assert_eq!(call.opts.gap, None);
        let mut g = o.clone();
        g.method = ShieldMethod::GuardTraces;
        g.gap_mm = 0.3;
        g.require_plane = true;
        let call = shielding_call(&pcb, &g).unwrap();
        assert_eq!(call.opts.gap, Some(Nm::from_mm(0.3)));
        assert!(!call.opts.require_plane, "the plane rule only applies to a fence");
        let mut bad = o.clone();
        bad.pitch_mm = 0.0;
        assert!(shielding_call(&pcb, &bad).is_err());
    }

    #[test]
    fn shielding_fence_round_trips_through_remove() {
        let mut pcb = board();
        let mut o = ShieldingOpts::for_pcb(Some(&pcb));
        o.source_net = "GND".into();
        o.shield_net = "SIG".into();
        let call = shielding_call(&pcb, &o).unwrap();
        let rep = shield::via_fence(&mut pcb, &call.src, &call.opts).unwrap();
        assert!(!rep.vias.is_empty());
        let (v, _) = shield::remove_shielding(&mut pcb, &rep);
        assert_eq!(v, rep.vias.len());
        assert!(pcb.vias.is_empty());
    }

    // ------------------------------------------------------------ stitching dialog and areas

    #[test]
    fn options_make_a_whole_board_area_or_need_a_drawn_one() {
        let pcb = board();
        let mut o = StitchOpts::for_pcb(Some(&pcb));
        assert_eq!(o.net, "GND");
        let a = stitch_area_of(&pcb, &o).expect("valid defaults");
        assert!(a.whole_board && a.outline.len() >= 4);
        assert_eq!((a.grid, a.clearance, a.stagger), (Nm::from_mm(2.0), Nm::from_mm(0.127), true));
        assert_eq!(a.tented, [false; 2], "tenting from the rules");
        o.constrain_area = true;
        assert!(stitch_area_of(&pcb, &o).is_err(), "Constrain Area needs a drawn area");
        o.area = vec![mm(10.0, 10.0), mm(30.0, 10.0), mm(20.0, 30.0)];
        o.mask_specify = true;
        o.tent_top = true;
        o.style = ViaStyle::TopMiddleBottom;
        o.tmb_mm = [0.7, 0.5, 0.7];
        let a = stitch_area_of(&pcb, &o).unwrap();
        assert!(!a.whole_board && a.outline.len() == 3);
        assert_eq!(a.tented, [true, false]);
        assert!(matches!(a.stack, ViaStack::TopMidBottom { .. }));
        o.hole_mm = o.dia_mm;
        assert!(stitch_area_of(&pcb, &o).is_err());
    }

    #[test]
    fn a_template_sets_the_via_values() {
        let mut o = StitchOpts::for_pcb(None);
        let mut t = crate::model::ViaTemplate::through();
        t.dia = Nm::from_mm(0.9);
        t.hole = Nm::from_mm(0.45);
        t.tented = [true, true];
        o.use_template(&t);
        assert_eq!(o.template.as_deref(), Some("Through"));
        assert_eq!((o.dia_mm, o.hole_mm), (0.9, 0.45));
        assert!(o.mask_specify && o.tent_top && o.tent_bottom);
    }

    #[test]
    fn the_clearance_status_names_a_rule_for_the_net() {
        let mut pcb = board();
        assert!(clearance_status(&pcb, "GND", true).starts_with("No applicable design rule"));
        let name = add_net_clearance_rule(&mut pcb.rules, "GND", Nm::from_mm(0.4)).unwrap();
        assert_eq!(name, "Clearance GND");
        let text = clearance_status(&pcb, "GND", true);
        assert!(text.contains(&name) && text.contains("0.4"), "{text}");
    }

    /// A headless app with one PCB document holding `board()`, made the active document.
    fn app_with_board() -> (WorkbenchApp, u64) {
        let mut app = WorkbenchApp::new_headless_demo();
        let id = app.add_doc(0, NewKind::Pcb);
        if let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut app.ws, id) {
            **p = board();
        }
        app.active = Some(id);
        (app, id)
    }

    fn pcb_of(app: &WorkbenchApp, id: u64) -> &Pcb {
        match find_doc(&app.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => panic!("no PCB document"),
        }
    }

    #[test]
    fn the_dialog_draws_the_rows_of_the_reference() {
        let (mut app, _) = app_with_board();
        app.shot_path = Some(std::path::PathBuf::from("unused.png"));
        app.open_stitch_dialog();
        let mut dialog = app.dialog.take().expect("the dialog");
        let ctx = crate::ui_kit::test_drive::ctx();
        let mut acts = vec![];
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 1000.0))),
                ..Default::default()
            },
            |ctx| {
                assert!(app.stitch_dialog(ctx, &mut dialog, &mut acts), "the dialog stays open");
            },
        );
        let labels = crate::ui_kit::prop_labels(&ctx);
        for l in [
            "Offset X",
            "Offset Y",
            "Grid",
            "Default Via/Pad Clearance",
            "Min Boundary Clearance",
            "Template",
            "Drill Pair",
            "Net",
            "Lock",
        ] {
            assert!(labels.iter().any(|x| x == l), "row {l} missing: {labels:?}");
        }
        assert!(acts.is_empty());
    }

    #[test]
    fn edit_area_closes_the_dialog_draws_then_reopens_it_with_the_area() {
        let (mut app, id) = app_with_board();
        let o = StitchOpts::for_pcb(app.active_pcb());
        app.stitch_edit_area(o);
        assert!(app.dialog.is_none(), "the dialog steps aside while the area is drawn");
        assert!(matches!(app.state(id).pcb.stitch_draw, Some(ref d) if d.target == crate::pcb::stitch_area::DrawTarget::Dialog));
        // The drawing ends with three corners (the canvas test drives the clicks): the app reopens the dialog.
        app.state(id).pcb.stitch_draw.as_mut().unwrap().pts = vec![egui::pos2(10.0, 10.0), egui::pos2(30.0, 10.0), egui::pos2(20.0, 30.0)];
        let drawn = {
            let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut app.ws, id) else {
                panic!()
            };
            let st = &mut app.states.get_mut(&id).unwrap().pcb;
            crate::pcb::stitch_area::end_draw(p, st);
            st.stitch_drawn.take().unwrap()
        };
        let ctx = egui::Context::default();
        app.run(Action::StitchAreaDrawn(drawn), &ctx);
        let Some(Dialog::Stitching(o)) = app.dialog.take() else {
            panic!("the dialog is back")
        };
        assert!(o.constrain_area && o.area.len() == 3);
        // OK: one area with its vias, selected, one undo step; Remove Via Stitching Group takes it back.
        app.run(Action::Stitch(o), &ctx);
        let pcb = pcb_of(&app, id);
        assert_eq!(pcb.stitch_areas.len(), 1);
        let n = pcb.stitch_vias(pcb.stitch_areas[0].id).len();
        assert!(n > 5, "{n} vias");
        assert!(pcb
            .vias
            .iter()
            .filter(|v| v.stitch_area.is_some())
            .all(|v| v.pos[0] > Nm::from_mm(10.0) && v.pos[1] > Nm::from_mm(10.0)));
        assert_eq!(app.state(id).pcb.sel, PcbSel::StitchArea(0));
        assert_eq!(app.state(id).pcb.undo.len(), 1);
        app.run(Action::RemoveViaGroup(GroupKind::Stitching, None), &ctx);
        let pcb = pcb_of(&app, id);
        assert!(pcb.stitch_areas.is_empty() && pcb.vias.iter().all(|v| v.stitch_area.is_none()));
        // The options are kept for the next time the dialog opens.
        app.open_stitch_dialog();
        assert!(matches!(app.dialog, Some(Dialog::Stitching(ref o)) if o.constrain_area));
    }

    #[test]
    fn the_dialog_edits_an_area_in_one_undo_step() {
        let (mut app, id) = app_with_board();
        let ctx = egui::Context::default();
        let mut o = StitchOpts::for_pcb(app.active_pcb());
        o.constrain_area = true;
        o.area = vec![mm(10.0, 10.0), mm(30.0, 10.0), mm(30.0, 30.0), mm(10.0, 30.0)];
        app.run(Action::Stitch(o), &ctx);
        let area_id = pcb_of(&app, id).stitch_areas[0].id;
        let first = pcb_of(&app, id).stitch_vias(area_id).len();
        let undo = app.state(id).pcb.undo.len();
        // A double click on a member via asks for the dialog: it opens with the area's values.
        app.run(Action::StitchEditDialog(area_id), &ctx);
        let Some(Dialog::Stitching(mut o)) = app.dialog.take() else {
            panic!("the dialog opens")
        };
        assert_eq!(o.edit_area, Some(area_id));
        assert!(o.constrain_area && o.area.len() == 4 && o.grid_mm == 2.0 && !o.anchor_on);
        // OK with a coarser grid and the centre anchor: the same area (same id), fewer vias, one undo step.
        o.grid_mm = 4.0;
        o.stagger = false;
        o.anchor_on = true;
        o.anchor = Anchor::Centre;
        app.run(Action::Stitch(o), &ctx);
        let pcb = pcb_of(&app, id);
        assert_eq!(pcb.stitch_areas.len(), 1, "no second area");
        assert_eq!(pcb.stitch_areas[0].id, area_id);
        assert_eq!(pcb.stitch_areas[0].anchor, Some(Anchor::Centre));
        let n = pcb.stitch_vias(area_id).len();
        assert!(n < first && n > 0, "{n} vs {first}");
        // The lattice goes through the centre (20, 20) (the GND track along y = 20 keeps that row free).
        assert!(pcb
            .vias
            .iter()
            .filter(|v| v.stitch_area == Some(area_id))
            .all(|v| (v.pos[0].0 - 20_000_000) % 4_000_000 == 0 && (v.pos[1].0 - 20_000_000) % 4_000_000 == 0));
        assert_eq!(app.state(id).pcb.undo.len(), undo + 1);
        assert_eq!(
            app.state(id).pcb.undo.last().unwrap().stitch_vias(area_id).len(),
            first,
            "undo brings the old vias back"
        );
        // The menu opens the dialog to add a new area again.
        app.open_stitch_dialog();
        assert!(matches!(app.dialog, Some(Dialog::Stitching(ref o)) if o.edit_area.is_none() && o.area.is_empty()));
    }
}
