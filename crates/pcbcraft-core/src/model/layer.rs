//! Board layers and the layer stackup (copper, dielectrics, masks, overlays).
use super::NetId;
use crate::units::Nm;
use serde::{Deserialize, Serialize};

/// A board layer. Copper layers are `Top`, `Mid(1..=30)` and `Bottom`; the rest are drawn on top
/// of the copper or are used for fabrication.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub enum Layer {
    Top,
    Mid(u8),
    Bottom,
    TopOverlay,
    BottomOverlay,
    TopPaste,
    BottomPaste,
    TopSolder,
    BottomSolder,
    /// 1..=16
    Mechanical(u8),
    KeepOut,
    /// Courtyard (footprint outline for placement clearance), top and bottom side.
    CourtyardTop,
    CourtyardBottom,
    /// Assembly drawing: component body outlines and
    /// fab designators, top and bottom side.
    AssemblyTop,
    AssemblyBottom,
    /// Route Tool Path: the milling path of panel routes and tabs.
    RouteToolPath,
    /// Board cutout (slot or internal cut-out drawn as a line); plotted as its own Gerber file.
    BoardCutout,
    DrillGuide,
    DrillDrawing,
    MultiLayer,
    /// Rooms (named areas that group components): one layer for the rooms of both sides. A room's side is its
    /// `Room::bottom`. Not a copper layer, and never written to the fabrication outputs.
    Rooms,
}

pub const MAX_MID_LAYERS: u8 = 30;
pub const MAX_MECHANICAL_LAYERS: u8 = 16;

impl Layer {
    /// Every layer the editor knows, Mid and Mechanical numbers included.
    pub fn all_known() -> Vec<Layer> {
        let mut out = vec![Layer::Top];
        out.extend((1..=MAX_MID_LAYERS).map(Layer::Mid));
        out.extend([
            Layer::Bottom,
            Layer::TopOverlay,
            Layer::BottomOverlay,
            Layer::TopPaste,
            Layer::BottomPaste,
            Layer::TopSolder,
            Layer::BottomSolder,
        ]);
        out.extend((1..=MAX_MECHANICAL_LAYERS).map(Layer::Mechanical));
        out.extend([
            Layer::KeepOut,
            Layer::CourtyardTop,
            Layer::CourtyardBottom,
            Layer::AssemblyTop,
            Layer::AssemblyBottom,
            Layer::RouteToolPath,
            Layer::BoardCutout,
            Layer::DrillGuide,
            Layer::DrillDrawing,
            Layer::MultiLayer,
            Layer::Rooms,
        ]);
        out
    }

    pub fn name(self) -> String {
        match self {
            Layer::Top => "Top Layer".into(),
            Layer::Mid(n) => format!("Mid-Layer {n}"),
            Layer::Bottom => "Bottom Layer".into(),
            Layer::TopOverlay => "Top Overlay".into(),
            Layer::BottomOverlay => "Bottom Overlay".into(),
            Layer::TopPaste => "Top Paste".into(),
            Layer::BottomPaste => "Bottom Paste".into(),
            Layer::TopSolder => "Top Solder".into(),
            Layer::BottomSolder => "Bottom Solder".into(),
            Layer::Mechanical(1) => "Board Shape".into(),
            Layer::Mechanical(n) => format!("Mechanical {n}"),
            Layer::KeepOut => "Keep-Out Layer".into(),
            Layer::CourtyardTop => "Top Courtyard".into(),
            Layer::CourtyardBottom => "Bottom Courtyard".into(),
            Layer::AssemblyTop => "Top Assembly".into(),
            Layer::AssemblyBottom => "Bottom Assembly".into(),
            Layer::RouteToolPath => "Route Tool Path".into(),
            Layer::BoardCutout => "Board Cutout".into(),
            Layer::DrillGuide => "Drill Guide".into(),
            Layer::DrillDrawing => "Drill Drawing".into(),
            Layer::MultiLayer => "Multi-Layer".into(),
            Layer::Rooms => "Rooms".into(),
        }
    }

    /// Copper layers carry tracks, pads and vias.
    pub fn is_copper(self) -> bool {
        matches!(self, Layer::Top | Layer::Mid(_) | Layer::Bottom)
    }

    /// Routing targets are the copper layers.
    pub fn is_signal(self) -> bool {
        self.is_copper()
    }

    pub fn is_top_side(self) -> bool {
        matches!(
            self,
            Layer::Top | Layer::TopOverlay | Layer::TopPaste | Layer::TopSolder | Layer::CourtyardTop | Layer::AssemblyTop
        )
    }

    /// The layer a feature of a bottom-side footprint goes to: each top/bottom pair swaps (copper, overlay,
    /// paste, solder, courtyard) and the assembly pair (Top / Bottom Assembly, F.Fab / B.Fab) swaps.
    /// Every other layer stays. Applying it twice gives the layer back.
    pub fn flipped(self) -> Layer {
        match self {
            Layer::Top => Layer::Bottom,
            Layer::Bottom => Layer::Top,
            Layer::TopOverlay => Layer::BottomOverlay,
            Layer::BottomOverlay => Layer::TopOverlay,
            Layer::TopPaste => Layer::BottomPaste,
            Layer::BottomPaste => Layer::TopPaste,
            Layer::TopSolder => Layer::BottomSolder,
            Layer::BottomSolder => Layer::TopSolder,
            Layer::CourtyardTop => Layer::CourtyardBottom,
            Layer::CourtyardBottom => Layer::CourtyardTop,
            Layer::AssemblyTop => Layer::AssemblyBottom,
            Layer::AssemblyBottom => Layer::AssemblyTop,
            other => other,
        }
    }

    pub fn is_bottom_side(self) -> bool {
        matches!(
            self,
            Layer::Bottom | Layer::BottomOverlay | Layer::BottomPaste | Layer::BottomSolder | Layer::CourtyardBottom | Layer::AssemblyBottom
        )
    }

    /// Parses a layer name, case-insensitively and ignoring spaces, hyphens and underscores:
    /// "Top Layer", "top", "Mechanical1", "Mechanical 1", "Mid-Layer 2", "mid2" all work.
    pub fn from_name(s: &str) -> Option<Layer> {
        let key = normalize(s);
        if key.is_empty() {
            return None;
        }
        if let Some(l) = Layer::all_known().into_iter().find(|l| normalize(&l.name()) == key) {
            return Some(l);
        }
        match key.as_str() {
            "top" => return Some(Layer::Top),
            "bottom" => return Some(Layer::Bottom),
            _ => {}
        }
        let num = |prefix: &str| key.strip_prefix(prefix).and_then(|rest| rest.parse::<u8>().ok());
        if let Some(n) = num("midlayer").or_else(|| num("mid")).filter(|n| (1..=MAX_MID_LAYERS).contains(n)) {
            return Some(Layer::Mid(n));
        }
        if let Some(n) = num("mechanical").filter(|n| (1..=MAX_MECHANICAL_LAYERS).contains(n)) {
            return Some(Layer::Mechanical(n));
        }
        None
    }
}

/// Lower-case letters and digits only, so "Mid-Layer 1" and "midlayer1" compare equal.
fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// Layers offered in the layer bar on a new board, after Top and Bottom: today's non-copper layers, and the Rooms layer.
pub fn default_shown_layers() -> Vec<Layer> {
    vec![
        Layer::TopOverlay,
        Layer::BottomOverlay,
        Layer::Mechanical(1),
        Layer::AssemblyTop,
        Layer::AssemblyBottom,
        Layer::RouteToolPath,
        Layer::MultiLayer,
        Layer::Rooms,
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum StackKind {
    Copper,
    Dielectric,
    SolderMask,
    Overlay,
    Paste,
}

impl StackKind {
    pub fn label(self) -> &'static str {
        match self {
            StackKind::Copper => "Copper",
            StackKind::Dielectric => "Dielectric",
            StackKind::SolderMask => "Solder Mask",
            StackKind::Overlay => "Overlay",
            StackKind::Paste => "Paste",
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct StackLayer {
    pub name: String,
    pub kind: StackKind,
    pub thickness: Nm,
    pub material: String,
    pub dk: f32,
    /// The board layer this row stands for (copper, mask, overlay, paste); None for dielectrics.
    pub layer: Option<Layer>,
    /// Loss tangent (Df) of a dielectric; 0 = not given.
    #[serde(default)]
    pub df: f32,
    /// Dielectric type ("Core", "Prepreg", "Surface Material"); empty for non-dielectrics.
    #[serde(default)]
    pub dielectric_type: String,
    /// Copper row drawn as a negative plane (internal plane): the layer is solid copper of
    /// `plane_net` minus clearances, with `Pcb::plane_splits` dividing it between nets.
    #[serde(default)]
    pub plane: bool,
    #[serde(default)]
    pub plane_net: NetId,
}

/// Layer span a via or a drill may cover: a drill pair of the stack (Top-Bottom for through holes,
/// e.g. Top-Mid1 for a microvia/blind drill, Mid2-Mid3 for a buried one). `laser` marks microvia drills.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct DrillPair {
    pub from: Layer,
    pub to: Layer,
    #[serde(default)]
    pub laser: bool,
    /// Back-drilling allowed from this pair's outer side (stub removal).
    #[serde(default)]
    pub backdrill: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ImpedanceKind {
    #[default]
    Single,
    Differential,
    CoplanarSingle,
    CoplanarDifferential,
}

/// Geometry of one impedance profile on one signal layer, with its reference planes.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ImpedanceLayer {
    pub layer: Layer,
    pub enabled: bool,
    /// Track width (top of trace for etch factor is derived by the calculator).
    pub width: Nm,
    /// Differential pair gap (edge to edge); ignored for single-ended.
    #[serde(default)]
    pub gap: Nm,
    /// Gap to the coplanar ground copper; ignored when not coplanar.
    #[serde(default)]
    pub coplanar_gap: Nm,
    /// Reference copper above / below (None = no plane on that side).
    pub ref_above: Option<Layer>,
    pub ref_below: Option<Layer>,
}

/// An impedance profile of the stack-up (e.g. "50R SE", "90R USB", "100R LVDS"): target and the
/// geometry per layer. The calculator (`board::impedance`) fills widths from targets and shows
/// the obtained values.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct ImpedanceProfile {
    pub name: String,
    pub kind: ImpedanceKind,
    /// Target impedance in ohm (differential impedance for differential kinds).
    pub target_ohm: f32,
    pub tolerance_pct: f32,
    pub layers: Vec<ImpedanceLayer>,
    /// Net classes (and differential pair names) routed with this profile: the router takes the
    /// track width (and pair gap) of the layer being routed from here.
    #[serde(default)]
    pub applies_to: Vec<String>,
}

/// Layers of the board from top to bottom, with thicknesses and dielectric constants.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Stackup {
    pub layers: Vec<StackLayer>,
    /// Drill pairs. Empty = only Top-Bottom (through holes), as in boards before format 3.
    #[serde(default)]
    pub drill_pairs: Vec<DrillPair>,
    #[serde(default)]
    pub impedance: Vec<ImpedanceProfile>,
    /// Via templates (Stack-up > Vias; format 36). Empty in older files = only the standard through via
    /// (`Stackup::via_template_list`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_templates: Vec<super::ViaTemplate>,
}

const COPPER_THICKNESS: Nm = Nm(35_000);
const MASK_THICKNESS: Nm = Nm(10_000);
const BOARD_THICKNESS: i64 = 1_600_000;
const INNER_DIELECTRIC: Nm = Nm(200_000);

fn stack_row(name: &str, kind: StackKind, thickness: Nm, material: &str, dk: f32, layer: Option<Layer>) -> StackLayer {
    StackLayer {
        name: name.into(),
        kind,
        thickness,
        material: material.into(),
        dk,
        layer,
        df: 0.0,
        dielectric_type: String::new(),
        plane: false,
        plane_net: NetId::NONE,
    }
}

impl Default for Stackup {
    /// A 1.6 mm board with two copper layers.
    fn default() -> Self {
        Stackup::with_copper_layers(2)
    }
}

impl Stackup {
    /// The via templates of the stack-up; the standard through via when none is defined (format 36).
    pub fn via_template_list(&self) -> Vec<super::ViaTemplate> {
        if self.via_templates.is_empty() {
            vec![super::ViaTemplate::through()]
        } else {
            self.via_templates.clone()
        }
    }

    /// A 1.6 mm board with `count` copper layers (Top, Mid-Layers, Bottom) and a dielectric between
    /// each pair of copper layers. The dielectrics share what the copper and masks leave of 1.6 mm.
    pub fn with_copper_layers(count: usize) -> Stackup {
        let count = count.max(2);
        let dielectrics = count - 1;
        let remaining = BOARD_THICKNESS - 2 * MASK_THICKNESS.0 - count as i64 * COPPER_THICKNESS.0;
        let dielectric = Nm(remaining / dielectrics as i64);
        let mut layers = vec![
            stack_row("Top Overlay", StackKind::Overlay, Nm::ZERO, "", 0.0, Some(Layer::TopOverlay)),
            stack_row(
                "Top Solder",
                StackKind::SolderMask,
                MASK_THICKNESS,
                "Solder Resist",
                3.5,
                Some(Layer::TopSolder),
            ),
            stack_row("Top Layer", StackKind::Copper, COPPER_THICKNESS, "Copper", 0.0, Some(Layer::Top)),
        ];
        for i in 1..=dielectrics {
            layers.push(stack_row(&format!("Dielectric {i}"), StackKind::Dielectric, dielectric, "FR-4", 4.8, None));
            let copper = if i < dielectrics { Layer::Mid(i as u8) } else { Layer::Bottom };
            layers.push(stack_row(&copper.name(), StackKind::Copper, COPPER_THICKNESS, "Copper", 0.0, Some(copper)));
        }
        layers.push(stack_row(
            "Bottom Solder",
            StackKind::SolderMask,
            MASK_THICKNESS,
            "Solder Resist",
            3.5,
            Some(Layer::BottomSolder),
        ));
        layers.push(stack_row("Bottom Overlay", StackKind::Overlay, Nm::ZERO, "", 0.0, Some(Layer::BottomOverlay)));
        Stackup {
            via_templates: vec![],
            layers,
            drill_pairs: vec![],
            impedance: vec![],
        }
    }

    // contract helpers
    /// Position of a copper layer from the top (Top = 0); None when it isn't in the stack.
    pub fn copper_index(&self, l: Layer) -> Option<usize> {
        self.copper_layers().iter().position(|c| *c == l)
    }

    /// Drill pairs in use: the stored ones, or Top-Bottom when none are stored.
    pub fn drill_pairs_or_default(&self) -> Vec<DrillPair> {
        if self.drill_pairs.is_empty() {
            vec![DrillPair {
                from: Layer::Top,
                to: Layer::Bottom,
                laser: false,
                backdrill: false,
            }]
        } else {
            self.drill_pairs.clone()
        }
    }

    /// Copper layers drawn as negative planes.
    pub fn plane_layers(&self) -> Vec<Layer> {
        self.layers
            .iter()
            .filter(|l| l.kind == StackKind::Copper && l.plane)
            .filter_map(|l| l.layer)
            .collect()
    }

    /// Copper layers from top to bottom.
    pub fn copper_layers(&self) -> Vec<Layer> {
        self.layers.iter().filter(|l| l.kind == StackKind::Copper).filter_map(|l| l.layer).collect()
    }

    pub fn total_thickness(&self) -> Nm {
        self.layers.iter().fold(Nm::ZERO, |sum, l| sum + l.thickness)
    }

    /// Inserts a mid copper layer (the lowest free number) and a dielectric below row `after`.
    /// Under a copper row the dielectric goes first, under a dielectric the copper goes first.
    /// Returns false when the row cannot take a layer below it (the bottom copper, a mask, a
    /// full set of Mid-Layers).
    pub fn add_mid_layer(&mut self, after: usize) -> bool {
        let Some(row) = self.layers.get(after) else { return false };
        let used: Vec<u8> = self
            .copper_layers()
            .iter()
            .filter_map(|l| if let Layer::Mid(n) = l { Some(*n) } else { None })
            .collect();
        let Some(n) = (1..=MAX_MID_LAYERS).find(|n| !used.contains(n)) else {
            return false;
        };
        let copper = stack_row(&Layer::Mid(n).name(), StackKind::Copper, COPPER_THICKNESS, "Copper", 0.0, Some(Layer::Mid(n)));
        let dielectrics = self.layers.iter().filter(|l| l.kind == StackKind::Dielectric).count();
        let dielectric = stack_row(
            &format!("Dielectric {}", dielectrics + 1),
            StackKind::Dielectric,
            INNER_DIELECTRIC,
            "FR-4",
            4.8,
            None,
        );
        let new_rows = match row.kind {
            StackKind::Copper if row.layer != Some(Layer::Bottom) => vec![dielectric, copper],
            StackKind::Dielectric => vec![copper, dielectric],
            _ => return false,
        };
        self.layers.splice(after + 1..after + 1, new_rows);
        true
    }

    /// Removes row `index`. The Top and Bottom copper cannot be removed, and a dielectric is kept
    /// because the copper around it needs it; removing a mid copper also removes the dielectric
    /// under it (or above it, when there is none below). Returns false when nothing was removed.
    pub fn remove(&mut self, index: usize) -> bool {
        let Some(row) = self.layers.get(index) else { return false };
        match row.kind {
            StackKind::Dielectric => return false,
            StackKind::Copper => {
                if matches!(row.layer, Some(Layer::Top) | Some(Layer::Bottom)) {
                    return false;
                }
                let dielectric_below = self.layers.get(index + 1).is_some_and(|l| l.kind == StackKind::Dielectric);
                let dielectric_above = index > 0 && self.layers[index - 1].kind == StackKind::Dielectric;
                self.layers.remove(index);
                if dielectric_below {
                    self.layers.remove(index);
                } else if dielectric_above {
                    self.layers.remove(index - 1);
                }
            }
            _ => {
                self.layers.remove(index);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &Stackup) -> Vec<StackKind> {
        s.layers.iter().map(|l| l.kind).collect()
    }

    #[test]
    fn layer_serde_uses_plain_and_tagged_forms() {
        assert_eq!(serde_json::to_string(&Layer::Top).unwrap(), "\"Top\"");
        assert_eq!(serde_json::to_string(&Layer::Mid(2)).unwrap(), "{\"Mid\":2}");
        assert_eq!(serde_json::to_string(&Layer::Mechanical(1)).unwrap(), "{\"Mechanical\":1}");
        let back: Layer = serde_json::from_str("{\"Mid\":2}").unwrap();
        assert_eq!(back, Layer::Mid(2));
    }

    #[test]
    fn from_name_accepts_names_and_aliases() {
        assert_eq!(Layer::from_name("Top Layer"), Some(Layer::Top));
        assert_eq!(Layer::from_name("top"), Some(Layer::Top));
        assert_eq!(Layer::from_name("BOTTOM LAYER"), Some(Layer::Bottom));
        assert_eq!(Layer::from_name("Mechanical1"), Some(Layer::Mechanical(1)));
        assert_eq!(Layer::from_name("Mechanical 1"), Some(Layer::Mechanical(1)));
        assert_eq!(Layer::from_name("mechanical 16"), Some(Layer::Mechanical(16)));
        assert_eq!(Layer::from_name("Mechanical 17"), None);
        assert_eq!(Layer::from_name("Mid-Layer 2"), Some(Layer::Mid(2)));
        assert_eq!(Layer::from_name("mid2"), Some(Layer::Mid(2)));
        assert_eq!(Layer::from_name("Multi-Layer"), Some(Layer::MultiLayer));
        assert_eq!(Layer::from_name("Top Overlay"), Some(Layer::TopOverlay));
        assert_eq!(Layer::from_name("Mid-Layer 31"), None);
        assert_eq!(Layer::from_name("nonsense"), None);
        assert_eq!(Layer::from_name(""), None);
    }

    #[test]
    fn default_stackup_is_a_two_layer_1_6_mm_board() {
        let s = Stackup::default();
        assert_eq!(s.total_thickness(), Nm::from_mm(1.6));
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Bottom]);
        assert_eq!(s.layers.len(), 7);
        assert_eq!(s.layers[0].layer, Some(Layer::TopOverlay));
        assert_eq!(s.layers[1].dk, 3.5);
        assert_eq!(s.layers[3].kind, StackKind::Dielectric);
        assert_eq!(s.layers[3].dk, 4.8);
    }

    #[test]
    fn four_layer_stackup_sums_to_1_6_mm() {
        let s = Stackup::with_copper_layers(4);
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom]);
        assert_eq!(s.total_thickness(), Nm::from_mm(1.6));
    }

    #[test]
    fn add_mid_layer_below_top_inserts_dielectric_then_copper() {
        let mut s = Stackup::default();
        assert!(s.add_mid_layer(2)); // below Top Layer
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Bottom]);
        assert_eq!(
            kinds(&s)[2..6],
            [StackKind::Copper, StackKind::Dielectric, StackKind::Copper, StackKind::Dielectric]
        );
        // the new copper takes the lowest free number
        assert!(s.add_mid_layer(2));
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(2), Layer::Mid(1), Layer::Bottom]);
    }

    #[test]
    fn add_mid_layer_refuses_bottom_copper_and_masks() {
        let mut s = Stackup::default();
        let bottom = s.layers.iter().position(|l| l.layer == Some(Layer::Bottom)).unwrap();
        assert!(!s.add_mid_layer(bottom));
        assert!(!s.add_mid_layer(0)); // overlay
        assert!(!s.add_mid_layer(99));
        assert_eq!(s, Stackup::default());
    }

    #[test]
    fn remove_refuses_top_and_bottom_copper() {
        let mut s = Stackup::default();
        let top = s.layers.iter().position(|l| l.layer == Some(Layer::Top)).unwrap();
        let bottom = s.layers.iter().position(|l| l.layer == Some(Layer::Bottom)).unwrap();
        assert!(!s.remove(top));
        assert!(!s.remove(bottom));
        assert_eq!(s, Stackup::default());
    }

    #[test]
    fn removing_a_mid_copper_also_removes_the_dielectric_under_it() {
        let mut s = Stackup::with_copper_layers(4);
        let mid1 = s.layers.iter().position(|l| l.layer == Some(Layer::Mid(1))).unwrap();
        assert!(s.remove(mid1));
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(2), Layer::Bottom]);
        assert_eq!(s.layers.iter().filter(|l| l.kind == StackKind::Dielectric).count(), 2);
        assert_eq!(s.total_thickness(), Nm::from_mm(1.6) - Nm::from_mm(0.48) - Nm::from_mm(0.035));
    }

    #[test]
    fn removing_a_dielectric_is_refused() {
        let mut s = Stackup::default();
        let d = s.layers.iter().position(|l| l.kind == StackKind::Dielectric).unwrap();
        assert!(!s.remove(d));
    }

    #[test]
    fn flipped_swaps_each_side_pair_and_the_fab_pair() {
        let pairs = [
            (Layer::Top, Layer::Bottom),
            (Layer::TopOverlay, Layer::BottomOverlay),
            (Layer::TopPaste, Layer::BottomPaste),
            (Layer::TopSolder, Layer::BottomSolder),
            (Layer::CourtyardTop, Layer::CourtyardBottom),
            (Layer::AssemblyTop, Layer::AssemblyBottom),
        ];
        for (a, b) in pairs {
            assert_eq!(a.flipped(), b, "{a:?}");
            assert_eq!(b.flipped(), a, "{b:?}");
            assert_eq!(a.flipped().flipped(), a);
        }
        // Layers without a partner stay where they are.
        // Mechanical 1 and 2 are no pair any more: the board shape and a mechanical layer stay.
        for l in [
            Layer::Mid(3),
            Layer::Mechanical(1),
            Layer::Mechanical(2),
            Layer::Mechanical(3),
            Layer::KeepOut,
            Layer::BoardCutout,
            Layer::RouteToolPath,
            Layer::MultiLayer,
            Layer::DrillGuide,
        ] {
            assert_eq!(l.flipped(), l, "{l:?}");
        }
    }

    #[test]
    fn default_shown_layers_are_todays_non_copper_layers() {
        assert_eq!(
            default_shown_layers(),
            vec![
                Layer::TopOverlay,
                Layer::BottomOverlay,
                Layer::Mechanical(1),
                Layer::AssemblyTop,
                Layer::AssemblyBottom,
                Layer::RouteToolPath,
                Layer::MultiLayer,
                Layer::Rooms
            ]
        );
    }
}
