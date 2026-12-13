//! Board object settings added in format 36: via templates and via
//! stacks, how pads, vias and pours join copper of their net, hole shapes and fabrication options, dimension units,
//! and generic object classes. Every type has a default that matches how older files behaved.

use super::{Layer, ViaFill};
use crate::units::Nm;
use serde::{Deserialize, Serialize};

pub fn is_false(b: &bool) -> bool {
    !*b
}

/// How a pad, via or pour joins copper of its own net in a pour or plane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadConnect {
    /// As the Plane / Polygon Connect rule says.
    #[default]
    Rule,
    /// Solid connection.
    Direct,
    /// Thermal relief spokes.
    Relief,
    /// Not joined at all (kept clear).
    NoConnect,
}

impl PadConnect {
    pub const ALL: [PadConnect; 4] = [PadConnect::Rule, PadConnect::Direct, PadConnect::Relief, PadConnect::NoConnect];

    /// Name shown in Properties.
    pub fn name(self) -> &'static str {
        match self {
            PadConnect::Rule => "Rule",
            PadConnect::Direct => "Direct",
            PadConnect::Relief => "Relief",
            PadConnect::NoConnect => "No Connect",
        }
    }

    pub fn is_rule(&self) -> bool {
        *self == PadConnect::Rule
    }
}

/// Pad sizes of a via on its copper layers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ViaStack {
    /// The same diameter (`Via::dia`) on every layer.
    #[default]
    Simple,
    /// One diameter for the top layer, one for the inner layers and one for the bottom layer.
    TopMidBottom { top: Nm, mid: Nm, bottom: Nm },
    /// A diameter for each copper layer; a layer not listed uses `Via::dia`.
    Full(Vec<(Layer, Nm)>),
}

impl ViaStack {
    pub fn is_simple(&self) -> bool {
        matches!(self, ViaStack::Simple)
    }

    /// Pad diameter on `layer`, given the via's own diameter `dia` and its outer layers `first` / `last`.
    pub fn dia_on(&self, layer: Layer, dia: Nm, first: Layer, last: Layer) -> Nm {
        match self {
            ViaStack::Simple => dia,
            ViaStack::TopMidBottom { top, mid, bottom } => {
                if layer == first {
                    *top
                } else if layer == last {
                    *bottom
                } else {
                    *mid
                }
            }
            ViaStack::Full(list) => list.iter().find(|(l, _)| *l == layer).map_or(dia, |(_, d)| *d),
        }
    }
}

/// A named via of the stack-up (Stack-up > Vias): span, sizes and fabrication. A via that names a template and
/// matches it shows the template's name; changing a field by hand clears `Via::template` (Custom).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViaTemplate {
    pub name: String,
    pub from: Layer,
    pub to: Layer,
    pub dia: Nm,
    pub hole: Nm,
    #[serde(default)]
    pub stack: ViaStack,
    #[serde(default)]
    pub fill: ViaFill,
    #[serde(default)]
    pub tented: [bool; 2],
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove_unused_pads: bool,
}

impl ViaTemplate {
    /// The standard through via (Top to Bottom, 0.6 mm pad, 0.3 mm hole): the template every stack-up starts with.
    pub fn through() -> ViaTemplate {
        ViaTemplate {
            name: "Through".into(),
            from: Layer::Top,
            to: Layer::Bottom,
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            stack: ViaStack::Simple,
            fill: ViaFill::None,
            tented: [false; 2],
            remove_unused_pads: false,
        }
    }
}

/// Outline of a mechanical hole.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum HoleShape {
    /// Round drill of `BoardHole::diameter`.
    #[default]
    Round,
    /// Routed slot: width `BoardHole::diameter`, overall length `length`, turned `rot_deg` about the centre.
    Slot { length: Nm, rot_deg: f32 },
}

impl HoleShape {
    pub fn is_round(&self) -> bool {
        matches!(self, HoleShape::Round)
    }
}

/// Fabrication settings of a mechanical hole. The default is how holes were made before format 36: a round,
/// non-plated hole drilled with the board, no tolerance, no keep-out ring.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HoleFab {
    /// Plus / minus tolerance of the finished size (0 = none given).
    #[serde(default)]
    pub tol: [Nm; 2],
    /// Plated through (PTH, own drill file) instead of NPTH.
    #[serde(default, skip_serializing_if = "is_false")]
    pub plated: bool,
    /// Drilled after assembly: a separate drill file and a note in the fabrication drawing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub after_assembly: bool,
    /// Ring around the hole where no copper may be (pours keep it clear); 0 = none.
    #[serde(default)]
    pub keepout: Nm,
}

/// Units a dimension writes its measured length in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DimUnits {
    #[default]
    Mm,
    Mil,
    Inch,
}

/// How a pour fills its area.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum PourFill {
    /// Solid copper.
    #[default]
    Solid,
    /// A grid of tracks `track` wide, `grid` apart (centre to centre).
    Hatched { track: Nm, grid: Nm },
    /// Outline only: no copper (the pour keeps its place and settings).
    None,
}

impl PourFill {
    pub fn is_solid(&self) -> bool {
        matches!(self, PourFill::Solid)
    }
}

/// Kind of objects an object class groups. Net and component classes keep their own lists (`Pcb::net_classes`,
/// `Pcb::component_classes`); the other kinds live in `Pcb::object_classes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ClassKind {
    Net,
    Component,
    Via,
    Pad,
    Layer,
}

impl ClassKind {
    pub fn name(self) -> &'static str {
        match self {
            ClassKind::Net => "Net Class",
            ClassKind::Component => "Component Class",
            ClassKind::Via => "Via Class",
            ClassKind::Pad => "Pad Class",
            ClassKind::Layer => "Layer Class",
        }
    }
}

/// A named group of vias, pads or layers, used as a rule scope. Membership is kept on the objects
/// (`Via::classes`, `Footprint::pad_classes`) except for layers, listed in `layers`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObjectClass {
    pub name: String,
    pub kind: ClassKind,
    /// Members of a layer class.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_via_stack_gives_each_layer_its_pad() {
        let d = Nm::from_mm(0.6);
        assert_eq!(ViaStack::Simple.dia_on(Layer::Mid(1), d, Layer::Top, Layer::Bottom), d);
        let tmb = ViaStack::TopMidBottom {
            top: Nm::from_mm(0.7),
            mid: Nm::from_mm(0.5),
            bottom: Nm::from_mm(0.8),
        };
        assert_eq!(tmb.dia_on(Layer::Top, d, Layer::Top, Layer::Bottom), Nm::from_mm(0.7));
        assert_eq!(tmb.dia_on(Layer::Mid(2), d, Layer::Top, Layer::Bottom), Nm::from_mm(0.5));
        assert_eq!(tmb.dia_on(Layer::Bottom, d, Layer::Top, Layer::Bottom), Nm::from_mm(0.8));
        let full = ViaStack::Full(vec![(Layer::Mid(1), Nm::from_mm(0.4))]);
        assert_eq!(full.dia_on(Layer::Mid(1), d, Layer::Top, Layer::Bottom), Nm::from_mm(0.4));
        assert_eq!(full.dia_on(Layer::Top, d, Layer::Top, Layer::Bottom), d);
    }

    #[test]
    fn defaults_are_the_old_behaviour() {
        assert!(PadConnect::default().is_rule());
        assert!(PourFill::default().is_solid());
        assert!(HoleShape::default().is_round());
        assert_eq!(
            HoleFab::default(),
            HoleFab {
                tol: [Nm::ZERO; 2],
                plated: false,
                after_assembly: false,
                keepout: Nm::ZERO
            }
        );
        assert_eq!(DimUnits::default(), DimUnits::Mm);
    }
}
