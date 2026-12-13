//! Project Options (Project > Project Options, the project's Settings screen), format 7.
//! One struct per tab, split over `popts_a.rs` and `popts_b.rs`.
use super::popts_a::*;
use super::popts_b::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectOptions {
    pub general: GeneralOptions,
    pub class_gen: ClassGenOptions,
    pub comparator: ComparatorOptions,
    pub eco: EcoGenOptions,
    pub options: ProjectOpts,
    pub multi_channel: MultiChannelOptions,
    pub parameters: ProjectParameters,
    pub device_sheets: DeviceSheetOptions,
}

/// How a new copper pour is named (Project Options > Board > Polygon Naming). `PourN` is the name
/// pours have always had ("Pour 1", "Pour 2"...).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolygonNaming {
    /// "Pour N".
    #[default]
    PourN,
    /// "NET_LAYER_N".
    NetLayerN,
    /// "NET_N".
    NetN,
    /// "LAYER_N".
    LayerN,
}

impl PolygonNaming {
    /// All choices, in the order the combo lists them.
    pub const ALL: [PolygonNaming; 4] = [PolygonNaming::PourN, PolygonNaming::NetLayerN, PolygonNaming::NetN, PolygonNaming::LayerN];

    /// Name of a new pour on `net` and `layer`, numbered `n`. An empty net name reads as "NoNet".
    pub fn name(self, net: &str, layer: &str, n: usize) -> String {
        let net = if net.is_empty() { "NoNet" } else { net };
        match self {
            PolygonNaming::PourN => format!("Pour {n}"),
            PolygonNaming::NetLayerN => format!("{net}_{layer}_{n}"),
            PolygonNaming::NetN => format!("{net}_{n}"),
            PolygonNaming::LayerN => format!("{layer}_{n}"),
        }
    }

    /// Label shown in the combo box.
    pub fn label(self) -> &'static str {
        match self {
            PolygonNaming::PourN => "Pour N",
            PolygonNaming::NetLayerN => "NET_LAYER_N",
            PolygonNaming::NetN => "NET_N",
            PolygonNaming::LayerN => "LAYER_N",
        }
    }
}

/// Which designator a placed component shows (Project Options > Board > Designator Display).
/// Physical = the designator of the placed part; Logical = the one of the schematic. Same until
/// multi-channel designs exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DesignatorDisplay {
    /// The designator of the placed component.
    #[default]
    Physical,
    /// The schematic designator.
    Logical,
}

impl DesignatorDisplay {
    /// All choices, in the order the combo lists them.
    pub const ALL: [DesignatorDisplay; 2] = [DesignatorDisplay::Physical, DesignatorDisplay::Logical];

    /// Label shown in the combo box.
    pub fn label(self) -> &'static str {
        match self {
            DesignatorDisplay::Physical => "Physical",
            DesignatorDisplay::Logical => "Logical",
        }
    }
}

/// Name of a new pour on `net` and `layer` of `pcb`, from its Polygon Naming (Project Options > Board).
pub fn new_pour_name(pcb: &super::Pcb, net: super::NetId, layer: super::Layer) -> String {
    let net_name = pcb.net(net).map(|n| n.name.clone()).unwrap_or_default();
    pcb.polygon_naming.name(&net_name, &layer.name(), pcb.pours.len() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_names_follow_the_scheme() {
        assert_eq!(PolygonNaming::PourN.name("GND", "Top Layer", 3), "Pour 3");
        assert_eq!(PolygonNaming::NetLayerN.name("GND", "Top", 2), "GND_Top_2");
        assert_eq!(PolygonNaming::NetN.name("VCC", "Bottom", 1), "VCC_1");
        assert_eq!(PolygonNaming::LayerN.name("GND", "Bottom", 4), "Bottom_4");
        assert_eq!(PolygonNaming::NetN.name("", "Top", 1), "NoNet_1");
        assert_eq!(PolygonNaming::default(), PolygonNaming::PourN);
        assert_eq!(DesignatorDisplay::default(), DesignatorDisplay::Physical);
    }
}
