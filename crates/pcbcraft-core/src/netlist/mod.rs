//! Schematic connectivity: turns the sheets of a project into a netlist.
//! `erc`, `eco` and `export` build on the types.

pub mod eco;
pub mod erc;
pub mod export;
mod extract_build;
#[cfg(test)]
mod extract_tests;
pub mod hier;
#[cfg(test)]
mod hier_tests;
pub mod net_numbers;
#[cfg(test)]
mod net_numbers_tests;
pub mod net_props;
pub mod pairs;
#[cfg(any(test, feature = "test-support"))]
pub mod room_tests;
pub mod rooms_gen;
pub mod test_point;

use crate::model::{NetClass, PinType, Project};
use serde::{Deserialize, Serialize};

/// One component pin on a net.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinRef {
    /// uid of the schematic `Part`.
    pub part_uid: u64,
    /// The part of a multi-part component this pin is on (1 = A, 2 = B ...); 0 = the component has one part.
    #[serde(default)]
    pub unit: u8,
    pub designator: String,
    /// Pin number from the symbol definition (matches a pad number through the component pin map).
    pub pin: String,
    pub pin_name: String,
    pub ptype: PinType,
    /// Document id of the sheet holding the part, and the pin's position there.
    pub doc: u64,
    pub pos: [f32; 2],
}

/// A net: its name and its pins.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct NlNet {
    /// Resolved name: from a net label, port, power port or off-sheet connector; otherwise an
    /// automatic name "Net<n>": n is the smallest `Wire::net_no` of the net's wires (see `net_numbers`),
    /// or, for a net of pins touching each other with no wire, the next number above the project's
    /// counter in the order of its first pin. Repeated sheet instances add their suffix.
    pub name: String,
    /// true when the name came from a label/port/power object, false when automatic.
    pub named: bool,
    pub pins: Vec<PinRef>,
    /// true when a power port (Ground/Power symbol) is on the net.
    pub has_power_port: bool,
}

/// A differential pair found from the Differential Pair marks: the nets (by name) of both sides.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NlDiffPair {
    /// The stem of the names ("USB" for USB_P and USB_M).
    pub name: String,
    pub positive: String,
    pub negative: String,
}

/// A directive of a schematic (Parameter Set or Differential Pair mark) and the net it is attached to.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct NlDirective {
    /// Document id of the sheet holding the directive, and its stem point.
    pub doc: u64,
    pub pos: [f32; 2],
    /// true for a Differential Pair mark, false for a Parameter Set.
    pub diff: bool,
    /// The net under the stem point; "" = attached to no named net.
    pub net: String,
}

/// What the Properties panel shows for a selected directive: its net and, for a mark, its pair.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DirectiveInfo {
    /// The net under the stem point ("" = none).
    pub net: String,
    /// For a mark on a pair: (pair name, partner net, this net is the positive side).
    pub pair: Option<(String, String, bool)>,
}

/// What the Properties panel shows for a selected wire, label, port or off-sheet connector (`sheet::props_wire`):
/// the net it is on, its classes, how many labels name it in the project and the other sheets it connects to.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ObjectNet {
    /// The net name ("" = none known).
    pub net: String,
    /// Net labels of the project with this name.
    pub labels: usize,
    /// Classes of the net: (kind, class name). Kind is "Net Class" or "Differential Pair".
    pub classes: Vec<(&'static str, String)>,
    /// The net classes the project's Parameter Sets give the net, each with its Parameter Set (`net_props::class_sources`).
    pub class_sources: Vec<net_props::ClassSource>,
    /// The Differential Pair of the net, when a Differential Pair directive is attached to it (`net_props::net_pair`).
    pub pair: Option<net_props::NetPair>,
    /// Ports and sheet entries with the same name in the other sheets: (document id, document name, "Port" or "Sheet Entry", the object to select there).
    pub connected: Vec<(u64, String, &'static str, crate::sheet_geom::Sel)>,
}

/// A component as the board needs it.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct NlComponent {
    pub part_uid: u64,
    pub designator: String,
    pub value: String,
    /// Footprint definition name to use on the board ("" = none known).
    pub footprint: String,
    /// Library component name ("" = none).
    pub component: String,
    pub params: Vec<(String, String)>,
    /// symbol pin -> pad number (empty = same number): the component's default map.
    pub pin_map: Vec<(String, String)>,
    /// Per-footprint pin maps of the library component (see `library::pad_in`); use `pad_of`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pin_maps: Vec<(String, Vec<(String, String)>)>,
    /// The library component is a net-tie: its pins may sit on different nets (no ERC conflict).
    #[serde(default)]
    pub net_tie: bool,
}

impl NlComponent {
    /// The pad of symbol pin `pin` on the placed footprint `footprint` (None = unmapped, no pad net).
    pub fn pad_of<'a>(&'a self, pin: &'a str, footprint: &str) -> Option<&'a str> {
        crate::library::pad_in(&self.pin_maps, &self.pin_map, pin, footprint)
    }
}

/// Where a connectivity object sits, for messages that jump to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchLocation {
    pub doc: u64,
    pub pos: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Netlist {
    pub nets: Vec<NlNet>,
    pub components: Vec<NlComponent>,
    /// Problems found while building the netlist (e.g. a sheet symbol whose child is missing).
    pub warnings: Vec<(String, Option<SchLocation>)>,
    /// Pins on no net at all (unconnected), with their location — used by ERC.
    pub unconnected: Vec<PinRef>,
    /// Net labels / ports / off-sheet connectors that touch nothing.
    pub floating: Vec<(String, SchLocation)>,
    /// The parts of multi-part components none of whose pins is connected: (component part uid, part number,
    /// "U1_B"). Their pins are in `unconnected` too; ERC reports the part as a whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub idle_units: Vec<(u64, u8, String)>,
    /// The net classes of the project (format 26; "Default" first), for the board to copy from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_classes: Vec<NetClass>,
    /// Parameter Set directives resolved to nets: (net name, class name). A net named twice keeps both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_class_of: Vec<(String, String)>,
    /// Differential pairs found from the Differential Pair marks (see `pairs::pair_nets`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diff_pairs: Vec<NlDiffPair>,
    /// Every directive with the net it is attached to, in sheet order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub directives: Vec<NlDirective>,
    /// Project Options > Generate Net Classes is off (`ClassGenOptions::user_net_classes`): Update PCB makes no net
    /// class changes from the Parameter Sets. False (the default) keeps them.
    #[serde(default)]
    pub user_net_classes_off: bool,
    /// Rooms of the sheets that Project Options > Class Generation makes rooms for: one per instance of a sheet
    /// (see `rooms_gen`). Update PCB adds, updates and removes the board rooms that carry a sheet name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<NlRoom>,
}

/// A room the schematic asks for: the instance of a sheet (`name`: sheet name plus instance suffix) and the
/// parts of that instance (netlist part uids, which the board footprints carry as `sch_uid`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NlRoom {
    pub name: String,
    pub sheet: String,
    pub parts: Vec<u64>,
}

/// The Properties view of the directive at `pos` of sheet `doc` (`diff`: a Differential Pair mark).
pub fn directive_info(nl: &Netlist, doc: u64, pos: [f32; 2], diff: bool) -> DirectiveInfo {
    let net = nl
        .directives
        .iter()
        .find(|d| d.doc == doc && d.pos == pos && d.diff == diff)
        .map(|d| d.net.clone())
        .unwrap_or_default();
    let pair = nl.diff_pairs.iter().find_map(|p| {
        if p.positive == net {
            Some((p.name.clone(), p.negative.clone(), true))
        } else if p.negative == net {
            Some((p.name.clone(), p.positive.clone(), false))
        } else {
            None
        }
    });
    DirectiveInfo {
        net,
        pair: if diff { pair } else { None },
    }
}

impl Netlist {
    pub fn net(&self, name: &str) -> Option<&NlNet> {
        self.nets.iter().find(|n| n.name == name)
    }
    pub fn component(&self, designator: &str) -> Option<&NlComponent> {
        self.components.iter().find(|c| c.designator == designator)
    }
}

/// Builds the netlist of every schematic sheet in `project` (flat by name for ports and off-sheet
/// connectors when there are no sheet symbols; hierarchical through sheet symbols otherwise).
/// `lib` resolves component footprints and pin maps.
pub fn extract(project: &Project, lib: &crate::library::Library) -> Netlist {
    extract_build::build(project, lib)
}
