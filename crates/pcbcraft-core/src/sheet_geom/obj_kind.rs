//! The kinds of schematic objects, shared by the Selection Filter chips of the sheet Properties and the
//! schematic View Configuration > Object Visibility rows. Both read `SheetKind::of`, so the two lists can
//! never diverge. A hidden kind is not drawn and cannot be picked; ERC, the netlist and the outputs ignore
//! visibility.

use super::Sel;
use crate::model::*;

/// Number of object kinds (the chips of the selection filter and the visibility rows).
pub const KINDS: usize = 12;

/// One kind of schematic object, in the order of `panels::FILTERS` (the index is the slot in the filter
/// and visibility arrays).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SheetKind {
    Components,
    Wires,
    Buses,
    SheetSymbols,
    SheetEntries,
    NetLabels,
    Parameters,
    Ports,
    PowerPorts,
    Texts,
    Drawings,
    Other,
}

impl SheetKind {
    /// Every kind, in slot order.
    pub const ALL: [SheetKind; KINDS] = [
        SheetKind::Components,
        SheetKind::Wires,
        SheetKind::Buses,
        SheetKind::SheetSymbols,
        SheetKind::SheetEntries,
        SheetKind::NetLabels,
        SheetKind::Parameters,
        SheetKind::Ports,
        SheetKind::PowerPorts,
        SheetKind::Texts,
        SheetKind::Drawings,
        SheetKind::Other,
    ];

    /// The slot of the kind in the filter and visibility arrays.
    pub const fn idx(self) -> usize {
        self as usize
    }

    /// The name shown on the chip and in the visibility row.
    pub fn name(self) -> &'static str {
        FILTERS[self.idx()]
    }

    /// The kind of a part: a power symbol is a Port or a Power Port, any other part a Component.
    pub fn of_part(sheet: &Sheet, p: &Part) -> SheetKind {
        match sheet.symbol_of(p).and_then(|d| d.power) {
            Some(PowerStyle::Port) => SheetKind::Ports,
            Some(PowerStyle::Ground | PowerStyle::Power) => SheetKind::PowerPorts,
            None => SheetKind::Components,
        }
    }

    /// The kind of a selectable object (None for `Sel::None` and parts that are gone): the one mapping
    /// the selection filter and the visibility both use.
    pub fn of(sheet: &Sheet, s: Sel) -> Option<SheetKind> {
        Some(match s {
            Sel::None => return None,
            Sel::Part(i) => Self::of_part(sheet, sheet.parts.get(i)?),
            Sel::Wire(_) => SheetKind::Wires,
            Sel::Label(_) => SheetKind::NetLabels,
            Sel::Port(_) | Sel::OffSheet(_) => SheetKind::Ports,
            Sel::Text(_) | Sel::Note(_) => SheetKind::Texts,
            Sel::PartText(..) | Sel::ParamSet(_) => SheetKind::Parameters,
            Sel::Bus(_) | Sel::BusEntry(_) => SheetKind::Buses,
            Sel::SheetSymbol(_) => SheetKind::SheetSymbols,
            Sel::SheetEntry(..) => SheetKind::SheetEntries,
            Sel::Drawing(_) => SheetKind::Drawings,
            Sel::Junction(_) | Sel::NoErc(_) | Sel::DiffPairMark(_) => SheetKind::Other,
        })
    }
}

/// Whether `s` may be picked with `mask` (a filter, or `pick_mask`): its kind is on. A designator or comment of a
/// part belongs to Parameters and to Texts, so either chip picks it (and it is drawn while either is visible).
pub fn allowed(sheet: &Sheet, s: Sel, mask: &[bool; KINDS]) -> bool {
    match s {
        Sel::PartText(..) => mask[SheetKind::Parameters.idx()] || mask[SheetKind::Texts.idx()],
        _ => SheetKind::of(sheet, s).is_some_and(|k| mask[k.idx()]),
    }
}

/// The kinds the Select tool may pick: on in the selection filter and visible.
pub fn pick_mask(filter: &[bool; KINDS], vis: &[bool; KINDS]) -> [bool; KINDS] {
    std::array::from_fn(|i| filter[i] && vis[i])
}

/// A copy of the sheet without the kinds `vis` hides, for drawing. Parts keep their indices' order; a hidden
/// Parameters kind hides the parameter sets; the designators, comments and shown parameters of the parts that
/// stay are hidden when Parameters and Texts are both hidden (they belong to both, see `allowed`).
pub fn visible_copy(sheet: &Sheet, vis: &[bool; KINDS]) -> Sheet {
    let on = |k: SheetKind| vis[k.idx()];
    let mut s = sheet.clone();
    s.parts.retain(|p| on(SheetKind::of_part(sheet, p)));
    if !on(SheetKind::Parameters) && !on(SheetKind::Texts) {
        for p in &mut s.parts {
            p.hide_designator = true;
            p.hide_comment = true;
            p.shown_params.clear();
        }
    }
    if !on(SheetKind::Parameters) {
        s.param_sets.clear();
    }
    if !on(SheetKind::Wires) {
        s.wires.clear();
    }
    if !on(SheetKind::NetLabels) {
        s.labels.clear();
    }
    if !on(SheetKind::Ports) {
        s.ports.clear();
        s.off_sheets.clear();
    }
    if !on(SheetKind::Texts) {
        s.texts.clear();
        s.notes.clear();
    }
    if !on(SheetKind::Buses) {
        s.buses.clear();
        s.bus_entries.clear();
    }
    if !on(SheetKind::SheetSymbols) {
        s.sheet_symbols.clear();
    } else if !on(SheetKind::SheetEntries) {
        for sym in &mut s.sheet_symbols {
            sym.entries.clear();
        }
    }
    if !on(SheetKind::Drawings) {
        s.drawings.clear();
    }
    if !on(SheetKind::Other) {
        s.junctions.clear();
        s.no_ercs.clear();
        s.diff_marks.clear();
    }
    s
}

/// Object kinds listed under the schematic's View Configuration > Object Visibility: every kind of the
/// selection filter, in its order.
pub fn visibility_rows() -> Vec<SheetKind> {
    SheetKind::ALL.to_vec()
}

pub const FILTERS: [&str; 12] = [
    "Components",
    "Wires",
    "Buses",
    "Sheet Symbols",
    "Sheet Entries",
    "Net Labels",
    "Parameters",
    "Ports",
    "Power Ports",
    "Texts",
    "Drawing Objects",
    "Other",
];
