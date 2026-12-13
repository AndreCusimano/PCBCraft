//! Design rules: a `RuleSet` is a self-contained structure that a project can pick from a general library.
//! Rules have scopes; the most specific enabled rule with
//! the highest priority (lowest number) wins. The matching logic and default set
//! are implemented in this file, the checks in `drc/`.

use super::{BoardItem, Layer, NetId, PadLayers, Pcb};
use crate::units::Nm;
use serde::{Deserialize, Serialize};

/// Which objects a rule applies to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Scope {
    All,
    Net(String),
    /// Net class name: matches when the net is in the class, as its primary class or one of its extra ones.
    NetClass(String),
    Layer(Layer),
    /// Component designator.
    Component(String),
    /// Footprint definition name.
    Footprint(String),
    /// Several conditions that must all hold.
    And(Vec<Scope>),
    /// Component class name (`Pcb.component_classes`), matched through the object's component.
    ComponentClass(String),
    /// Via class name (`Pcb.object_classes`, kind Via), matched through `Via.classes`.
    ViaClass(String),
    /// Pad class name (`Pcb.object_classes`, kind Pad), matched through `Footprint.pad_classes`.
    PadClass(String),
    /// Layer class name (`Pcb.object_classes`, kind Layer): the object's layer is one of its layers.
    LayerClass(String),
    /// A custom query, e.g. `InNetClass('HS') And Not OnLayer('Bottom Layer')` (see `query_matches`).
    Query(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuleKind {
    /// Minimum copper-to-copper gap between objects of different nets.
    Clearance {
        min: Nm,
    },
    Width {
        min: Nm,
        preferred: Nm,
        max: Nm,
    },
    ViaSize {
        min_dia: Nm,
        max_dia: Nm,
        min_hole: Nm,
        max_hole: Nm,
    },
    HoleSize {
        min: Nm,
        max: Nm,
    },
    AnnularRing {
        min: Nm,
    },
    HoleToHole {
        min: Nm,
    },
    /// Copper to board edge.
    BoardOutlineClearance {
        min: Nm,
    },
    /// Courtyard-to-courtyard gap between components (0 = may touch; overlap is always an error).
    ComponentClearance {
        min: Nm,
    },
    /// Smallest gap between the 3D bodies of two components on the same side; 0 = overlap only.
    /// Runs only when an enabled rule of the kind is in the set (it builds the body meshes).
    ComponentClearance3D {
        min: Nm,
    },
    /// Tallest body above the board top (`side` Top) or below the bottom (`side` Bottom); `None` =
    /// either side. A component in the scope is checked. Runs only with an enabled rule.
    Height {
        max: Nm,
        side: Option<Layer>,
    },
    SilkToPad {
        min: Nm,
    },
    /// Copper of different nets touching. `allowed` true disables the error.
    ShortCircuit {
        allowed: bool,
    },
    /// A net whose pads are not all connected by copper.
    UnroutedNet,
    /// Layers tracks of the scope may use.
    RoutingLayers {
        layers: Vec<Layer>,
    },
    /// Polygon pour settings.
    PourClearance {
        min: Nm,
    },
    PourConnect {
        thermal: bool,
        spoke_width: Nm,
        air_gap: Nm,
        spokes: u8,
    },
    /// Differential pair widths/gap.
    DiffPair {
        width: Nm,
        gap: Nm,
        max_uncoupled: Nm,
    },
    /// Matched length group tolerance.
    MatchedLength {
        tolerance: Nm,
    },
    /// Solder mask opening grown beyond a pad (pads with no value of their own) or a via.
    SolderMaskExpansion {
        expansion: Nm,
    },
    /// Paste opening grown beyond an SMD pad with no `paste_expansion` of its own.
    PasteMaskExpansion {
        expansion: Nm,
    },
    /// Vias are tented (no mask opening) when `tented` is true, on both sides.
    ViaTenting {
        tented: bool,
    },
    /// Smallest solder mask web between two openings.
    SolderMaskSliver {
        min: Nm,
    },
    /// Laser microvias (vias whose span is a laser drill pair): the barrel length over the hole
    /// may not exceed `max_aspect`, the hole lies in `laser_min_hole..=laser_max_hole`, and
    /// microvias may stack (one on another at the same spot) only when `stacked_allowed`.
    Microvia {
        max_aspect: f32,
        laser_min_hole: Nm,
        laser_max_hole: Nm,
        stacked_allowed: bool,
    },
    /// Tracks of a net with an impedance profile (`applies_to`) must have the profile's width on their
    /// layer, within `tolerance_pct` percent.
    ImpedanceWidth {
        tolerance_pct: f32,
    },
    /// Clearance matrix between net classes: `(class a, class b, min)`, symmetric; "*" = any
    /// class (also no class). The Clearance check uses it when it is larger than the scoped rule.
    ClassClearance {
        pairs: Vec<(String, String, Nm)>,
    },
    /// Return path: tracks of these net classes need continuous reference copper (the adjacent
    /// plane or ground pour) with no gap longer than `max_gap_crossing` under them.
    ReturnPath {
        classes: Vec<String>,
        max_gap_crossing: Nm,
    },
    /// Acid trap / sliver: two tracks of one net meeting at an angle below `min_deg` (warning).
    AcuteAngle {
        min_deg: f32,
    },
    /// Corner shape of routed tracks and the arc radius range. `Diagonal45` is the default
    /// (no arcs); `Arc45` / `ArcAny` put tangent arcs at the corners, the radius shrinking from
    /// `radius_max` towards `radius_min` until the arc fits.
    RoutingCorners {
        style: CornerShape,
        radius_min: Nm,
        radius_max: Nm,
    },
}

/// Corner shape of routed tracks (see `RuleKind::RoutingCorners`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CornerShape {
    /// Straight pieces at 45° multiples; corners are sharp.
    Diagonal45,
    /// Straight pieces at 90° multiples.
    Orthogonal90,
    /// 45° pieces with arcs at the corners.
    Arc45,
    /// Any direction with arcs at the corners.
    ArcAny,
}

impl RuleKind {
    /// Stable name of the kind, used to group rules ("Clearance", "Width", ...).
    pub fn kind_name(&self) -> &'static str {
        match self {
            RuleKind::Clearance { .. } => "Clearance",
            RuleKind::Width { .. } => "Width",
            RuleKind::ViaSize { .. } => "RoutingVias",
            RuleKind::HoleSize { .. } => "HoleSize",
            RuleKind::AnnularRing { .. } => "MinimumAnnularRing",
            RuleKind::HoleToHole { .. } => "HoleToHoleClearance",
            RuleKind::BoardOutlineClearance { .. } => "BoardOutlineClearance",
            RuleKind::ComponentClearance { .. } => "ComponentClearance",
            RuleKind::ComponentClearance3D { .. } => "ComponentClearance3D",
            RuleKind::Height { .. } => "Height",
            RuleKind::SilkToPad { .. } => "SilkToSolderMaskClearance",
            RuleKind::ShortCircuit { .. } => "ShortCircuit",
            RuleKind::UnroutedNet => "UnRoutedNet",
            RuleKind::RoutingLayers { .. } => "RoutingLayers",
            RuleKind::PourClearance { .. } => "PolygonClearance",
            RuleKind::PourConnect { .. } => "PolygonConnect",
            RuleKind::DiffPair { .. } => "DiffPairsRouting",
            RuleKind::MatchedLength { .. } => "MatchedLengths",
            RuleKind::SolderMaskExpansion { .. } => "SolderMaskExpansion",
            RuleKind::PasteMaskExpansion { .. } => "PasteMaskExpansion",
            RuleKind::ViaTenting { .. } => "ViaTenting",
            RuleKind::SolderMaskSliver { .. } => "SolderMaskSliver",
            RuleKind::Microvia { .. } => "Microvia",
            RuleKind::ImpedanceWidth { .. } => "ImpedanceWidth",
            RuleKind::ClassClearance { .. } => "ClassClearance",
            RuleKind::ReturnPath { .. } => "ReturnPath",
            RuleKind::AcuteAngle { .. } => "AcuteAngle",
            RuleKind::RoutingCorners { .. } => "RoutingCorners",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub enabled: bool,
    /// 1 = highest priority.
    pub priority: u32,
    /// First object's scope. Binary rules (clearance, hole-to-hole, component clearance) also use
    /// `scope2` for the second object; unary rules ignore it.
    pub scope: Scope,
    #[serde(default = "scope_all")]
    pub scope2: Scope,
    pub kind: RuleKind,
}

fn scope_all() -> Scope {
    Scope::All
}

/// What a scope is matched against: the properties of one board object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectProps {
    pub net: Option<String>,
    /// Every net class of the net (`Net::all_classes`: the primary class first, then the extra ones).
    pub net_classes: Vec<String>,
    pub layer: Option<Layer>,
    pub component: Option<String>,
    pub footprint: Option<String>,
    /// Component classes the object's component belongs to (`item_props` fills it in).
    pub component_classes: Vec<String>,
    /// Via classes of a via (`Via.classes`).
    pub via_classes: Vec<String>,
    /// Pad classes of a pad (`Footprint.pad_classes` for its pad number).
    pub pad_classes: Vec<String>,
    /// Layer classes whose layers include the object's layer (`Pcb.object_classes`, kind Layer).
    pub layer_classes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuleSet {
    pub name: String,
    pub rules: Vec<Rule>,
    /// Extra data of rules, by rule name (comment, id, stored clearance matrix). Only rules that have some.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub notes: std::collections::BTreeMap<String, RuleNote>,
}

impl Default for RuleSet {
    fn default() -> Self {
        RuleSet::default_set()
    }
}

/// Stable kind names of the default set, in priority order (the rule names are the same).
pub const DEFAULT_KIND_NAMES: [&str; 25] = [
    "Clearance",
    "Width",
    "RoutingVias",
    "HoleSize",
    "MinimumAnnularRing",
    "HoleToHoleClearance",
    "BoardOutlineClearance",
    "ComponentClearance",
    "SilkToSolderMaskClearance",
    "ShortCircuit",
    "UnRoutedNet",
    "RoutingLayers",
    "PolygonClearance",
    "PolygonConnect",
    "DiffPairsRouting",
    "MatchedLengths",
    "SolderMaskExpansion",
    "PasteMaskExpansion",
    "ViaTenting",
    "SolderMaskSliver",
    "Microvia",
    "ComponentClearance3D",
    "Height",
    "ImpedanceWidth",
    "RoutingCorners",
];

/// The default value of each rule kind (a standard 2-layer board). Also the fallback of the
/// convenience getters when no enabled rule matches.
pub fn default_kind(name: &str) -> Option<RuleKind> {
    let mm = Nm::from_mm;
    Some(match name {
        "Clearance" => RuleKind::Clearance { min: mm(0.2) },
        "Width" => RuleKind::Width {
            min: mm(0.2),
            preferred: mm(0.25),
            max: mm(2.0),
        },
        "RoutingVias" => RuleKind::ViaSize {
            min_dia: mm(0.5),
            max_dia: mm(1.0),
            min_hole: mm(0.25),
            max_hole: mm(0.6),
        },
        "HoleSize" => RuleKind::HoleSize { min: mm(0.2), max: mm(6.3) },
        "MinimumAnnularRing" => RuleKind::AnnularRing { min: mm(0.1) },
        "HoleToHoleClearance" => RuleKind::HoleToHole { min: mm(0.25) },
        "BoardOutlineClearance" => RuleKind::BoardOutlineClearance { min: mm(0.3) },
        "ComponentClearance" => RuleKind::ComponentClearance { min: mm(0.25) },
        "ComponentClearance3D" => RuleKind::ComponentClearance3D { min: mm(0.25) },
        "Height" => RuleKind::Height { max: mm(25.0), side: None },
        "SilkToSolderMaskClearance" => RuleKind::SilkToPad { min: mm(0.1) },
        "ShortCircuit" => RuleKind::ShortCircuit { allowed: false },
        "UnRoutedNet" => RuleKind::UnroutedNet,
        "RoutingLayers" => RuleKind::RoutingLayers {
            layers: vec![Layer::Top, Layer::Bottom],
        },
        "PolygonClearance" => RuleKind::PourClearance { min: mm(0.3) },
        "PolygonConnect" => RuleKind::PourConnect {
            thermal: true,
            spoke_width: mm(0.3),
            air_gap: mm(0.25),
            spokes: 4,
        },
        "DiffPairsRouting" => RuleKind::DiffPair {
            width: mm(0.2),
            gap: mm(0.2),
            max_uncoupled: mm(5.0),
        },
        "MatchedLengths" => RuleKind::MatchedLength { tolerance: mm(0.5) },
        "SolderMaskExpansion" => RuleKind::SolderMaskExpansion { expansion: mm(0.05) },
        "PasteMaskExpansion" => RuleKind::PasteMaskExpansion { expansion: Nm::ZERO },
        "ViaTenting" => RuleKind::ViaTenting { tented: false },
        "SolderMaskSliver" => RuleKind::SolderMaskSliver { min: mm(0.1) },
        "Microvia" => RuleKind::Microvia {
            max_aspect: 1.0,
            laser_min_hole: mm(0.075),
            laser_max_hole: mm(0.15),
            stacked_allowed: false,
        },
        "ImpedanceWidth" => RuleKind::ImpedanceWidth { tolerance_pct: 10.0 },
        "ClassClearance" => RuleKind::ClassClearance { pairs: vec![] },
        "ReturnPath" => RuleKind::ReturnPath {
            classes: vec![],
            max_gap_crossing: Nm::ZERO,
        },
        "AcuteAngle" => RuleKind::AcuteAngle { min_deg: 90.0 },
        "RoutingCorners" => RuleKind::RoutingCorners {
            style: CornerShape::Diagonal45,
            radius_min: mm(0.5),
            radius_max: mm(2.0),
        },
        _ => return None,
    })
}

/// Checks the numbers of one rule kind; returns one message per problem.
fn validate_kind(name: &str, kind: &RuleKind) -> Vec<String> {
    let mut out = vec![];
    let zero = Nm(0);
    let nonneg = |out: &mut Vec<String>, label: &str, v: Nm| {
        if v < zero {
            out.push(format!("{name}: {label} must not be negative"));
        }
    };
    match kind {
        RuleKind::Clearance { min }
        | RuleKind::AnnularRing { min }
        | RuleKind::HoleToHole { min }
        | RuleKind::BoardOutlineClearance { min }
        | RuleKind::ComponentClearance { min }
        | RuleKind::ComponentClearance3D { min }
        | RuleKind::SilkToPad { min }
        | RuleKind::PourClearance { min }
        | RuleKind::SolderMaskSliver { min } => nonneg(&mut out, "min", *min),
        RuleKind::Height { max, .. } => nonneg(&mut out, "max", *max),
        RuleKind::SolderMaskExpansion { .. } | RuleKind::PasteMaskExpansion { .. } | RuleKind::ViaTenting { .. } => {}
        RuleKind::MatchedLength { tolerance } => nonneg(&mut out, "tolerance", *tolerance),
        RuleKind::HoleSize { min, max } => {
            nonneg(&mut out, "min", *min);
            nonneg(&mut out, "max", *max);
            if min > max {
                out.push(format!("{name}: min hole is larger than max hole"));
            }
        }
        RuleKind::Width { min, preferred, max } => {
            if *min <= zero {
                out.push(format!("{name}: min width must be positive"));
            }
            if min > preferred || preferred > max {
                out.push(format!("{name}: width must satisfy min <= preferred <= max"));
            }
        }
        RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } => {
            if min_dia > max_dia {
                out.push(format!("{name}: min via diameter is larger than max"));
            }
            if min_hole > max_hole {
                out.push(format!("{name}: min via hole is larger than max"));
            }
            if min_hole >= min_dia || max_hole >= max_dia {
                out.push(format!("{name}: via hole must be smaller than its diameter"));
            }
            if *min_hole < zero {
                out.push(format!("{name}: via hole must not be negative"));
            }
        }
        RuleKind::PourConnect {
            spoke_width, air_gap, spokes, ..
        } => {
            if *spoke_width <= zero {
                out.push(format!("{name}: spoke width must be positive"));
            }
            nonneg(&mut out, "air gap", *air_gap);
            if *spokes == 0 {
                out.push(format!("{name}: at least one spoke is needed"));
            }
        }
        RuleKind::DiffPair { width, gap, max_uncoupled } => {
            if *width <= zero {
                out.push(format!("{name}: width must be positive"));
            }
            nonneg(&mut out, "gap", *gap);
            nonneg(&mut out, "max uncoupled length", *max_uncoupled);
        }
        RuleKind::RoutingLayers { layers } => {
            if layers.is_empty() {
                out.push(format!("{name}: at least one routing layer is needed"));
            }
        }
        RuleKind::Microvia {
            max_aspect,
            laser_min_hole,
            laser_max_hole,
            ..
        } => {
            if *max_aspect <= 0.0 {
                out.push(format!("{name}: max aspect ratio must be positive"));
            }
            nonneg(&mut out, "laser min hole", *laser_min_hole);
            if laser_min_hole > laser_max_hole {
                out.push(format!("{name}: laser min hole is larger than laser max hole"));
            }
        }
        RuleKind::ImpedanceWidth { tolerance_pct } => {
            if *tolerance_pct < 0.0 {
                out.push(format!("{name}: tolerance must not be negative"));
            }
        }
        RuleKind::ClassClearance { pairs } => {
            for (a, b, v) in pairs {
                if a.trim().is_empty() || b.trim().is_empty() {
                    out.push(format!("{name}: a class pair needs two class names (\"*\" for any)"));
                }
                nonneg(&mut out, "pair clearance", *v);
            }
        }
        RuleKind::ReturnPath { max_gap_crossing, .. } => nonneg(&mut out, "max gap crossing", *max_gap_crossing),
        RuleKind::AcuteAngle { min_deg } => {
            if !(0.0..=180.0).contains(min_deg) {
                out.push(format!("{name}: acute angle limit must be between 0 and 180 degrees"));
            }
        }
        RuleKind::RoutingCorners { radius_min, radius_max, .. } => {
            if *radius_min <= zero {
                out.push(format!("{name}: min corner radius must be positive"));
            }
            if radius_min > radius_max {
                out.push(format!("{name}: min corner radius is larger than max"));
            }
        }
        RuleKind::ShortCircuit { .. } | RuleKind::UnroutedNet => {}
    }
    out
}

impl RuleSet {
    /// The starter rule set: one enabled rule of each kind, scope All, priority 1.. in
    /// `DEFAULT_KIND_NAMES` order. Values are for a standard 2-layer board.
    pub fn default_set() -> RuleSet {
        let rules = DEFAULT_KIND_NAMES
            .iter()
            .enumerate()
            .filter_map(|(i, name)| {
                Some(Rule {
                    name: name.to_string(),
                    // The 3D checks build body meshes: they wait until a rule turns them on.
                    enabled: !matches!(*name, "ComponentClearance3D" | "Height"),
                    priority: i as u32 + 1,
                    scope: Scope::All,
                    scope2: Scope::All,
                    kind: default_kind(name)?,
                })
            })
            .collect();
        RuleSet {
            name: "Default".into(),
            rules,
            notes: Default::default(),
        }
    }

    /// Rule with this name, enabled or not.
    pub fn get(&self, name: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.name == name)
    }

    /// Adds a rule. The name must be new in this set.
    pub fn add(&mut self, rule: Rule) -> Result<(), String> {
        if rule.name.trim().is_empty() {
            return Err("A rule needs a name".into());
        }
        if self.get(&rule.name).is_some() {
            return Err(format!("A rule called '{}' already exists", rule.name));
        }
        self.rules.push(rule);
        Ok(())
    }

    /// Removes the rule with this name.
    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        let before = self.rules.len();
        self.rules.retain(|r| r.name != name);
        if self.rules.len() == before {
            return Err(format!("No rule called '{name}'"));
        }
        self.notes.remove(name);
        Ok(())
    }

    /// Turns the rule with this name on or off. Disabled rules are ignored by every lookup.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) -> Result<(), String> {
        let r = self
            .rules
            .iter_mut()
            .find(|r| r.name == name)
            .ok_or_else(|| format!("No rule called '{name}'"))?;
        r.enabled = enabled;
        Ok(())
    }

    /// Makes `layer` routable: adds it to the first All-scope `RoutingLayers` rule (creating one if
    /// there is none). Call it when the stackup gains a copper layer, e.g. `Layer::Mid(n)`; the
    /// default set only lists Top and Bottom. Adding the layer twice does nothing.
    pub fn allow_layer(&mut self, layer: Layer) {
        let existing = self
            .rules
            .iter_mut()
            .find(|r| r.scope == Scope::All && matches!(r.kind, RuleKind::RoutingLayers { .. }));
        if let Some(Rule {
            kind: RuleKind::RoutingLayers { layers },
            ..
        }) = existing
        {
            if !layers.contains(&layer) {
                layers.push(layer);
            }
            return;
        }
        let mut name = "RoutingLayers".to_string();
        let mut n = 2;
        while self.get(&name).is_some() {
            name = format!("RoutingLayers {n}");
            n += 1;
        }
        let priority = self.rules.iter().map(|r| r.priority).max().unwrap_or(0) + 1;
        self.rules.push(Rule {
            name,
            enabled: true,
            priority,
            scope: Scope::All,
            scope2: Scope::All,
            kind: RuleKind::RoutingLayers { layers: vec![layer] },
        });
    }

    /// Problems in the set, one message each; empty when it is usable. Checks: names are present
    /// and unique, widths satisfy min <= preferred <= max, via holes are smaller than their
    /// diameters, ranges are ordered, values are not negative, routing layer lists are not empty.
    pub fn validate(&self) -> Vec<String> {
        let mut out = vec![];
        for (i, r) in self.rules.iter().enumerate() {
            if r.name.trim().is_empty() {
                out.push(format!("Rule {} has no name", i + 1));
            }
            if self.rules[..i].iter().any(|o| o.name == r.name) {
                out.push(format!("Duplicate rule name '{}'", r.name));
            }
            out.extend(validate_kind(&r.name, &r.kind));
        }
        out
    }

    /// The enabled rule of `kind_name` that applies to one object (unary rules). Among the enabled
    /// rules of that kind whose scope matches, the lowest `priority` number wins; ties go to the
    /// higher scope specificity, then to the earlier rule.
    pub fn rule_for(&self, kind_name: &str, a: &ObjectProps) -> Option<&Rule> {
        self.pick(kind_name, |r| r.scope.matches(a).then(|| r.scope.specificity()))
    }

    /// The enabled rule of `kind_name` for a pair of objects (binary rules). A rule applies when
    /// (scope, scope2) matches (a, b) or (b, a). Same winner order as `rule_for`; the specificity
    /// of a pair rule is the sum of both scopes.
    pub fn rule_for_pair(&self, kind_name: &str, a: &ObjectProps, b: &ObjectProps) -> Option<&Rule> {
        self.pick(kind_name, |r| {
            let direct = r.scope.matches(a) && r.scope2.matches(b);
            let swapped = r.scope.matches(b) && r.scope2.matches(a);
            (direct || swapped).then(|| r.scope.specificity() + r.scope2.specificity())
        })
    }

    /// Shared winner selection: `applies` returns the specificity of a matching rule.
    fn pick(&self, kind_name: &str, applies: impl Fn(&Rule) -> Option<u32>) -> Option<&Rule> {
        self.rules
            .iter()
            .filter(|r| r.enabled && r.kind.kind_name() == kind_name)
            .filter_map(|r| applies(r).map(|spec| (r, spec)))
            .min_by_key(|(r, spec)| (r.priority, std::cmp::Reverse(*spec)))
            .map(|(r, _)| r)
    }

    /// The kind that applies: the winning rule's values, or the default values when none matches.
    fn kind_of(&self, name: &str, a: &ObjectProps, b: Option<&ObjectProps>) -> RuleKind {
        let found = match b {
            Some(b) => self.rule_for_pair(name, a, b),
            None => self.rule_for(name, a),
        };
        match found {
            Some(r) => r.kind.clone(),
            None => default_kind(name).expect("known rule kind"),
        }
    }

    /// Minimum copper-to-copper clearance between two objects (default 0.2 mm).
    pub fn clearance(&self, a: &ObjectProps, b: &ObjectProps) -> Nm {
        let RuleKind::Clearance { min } = self.kind_of("Clearance", a, Some(b)) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// (min, preferred, max) track width for an object (default 0.2 / 0.25 / 2.0 mm).
    pub fn width(&self, a: &ObjectProps) -> (Nm, Nm, Nm) {
        let RuleKind::Width { min, preferred, max } = self.kind_of("Width", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        (min, preferred, max)
    }

    /// (min diameter, max diameter, min hole, max hole) of vias (default 0.5-1.0 / 0.25-0.6 mm).
    pub fn via_size(&self, a: &ObjectProps) -> (Nm, Nm, Nm, Nm) {
        let RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } = self.kind_of("RoutingVias", a, None)
        else {
            unreachable!("kind_of returns the named kind")
        };
        (min_dia, max_dia, min_hole, max_hole)
    }

    /// (min, max) drilled hole size (default 0.2-6.3 mm).
    pub fn hole_size(&self, a: &ObjectProps) -> (Nm, Nm) {
        let RuleKind::HoleSize { min, max } = self.kind_of("HoleSize", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        (min, max)
    }

    /// Minimum annular ring (default 0.1 mm).
    pub fn annular_ring(&self, a: &ObjectProps) -> Nm {
        let RuleKind::AnnularRing { min } = self.kind_of("MinimumAnnularRing", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Minimum gap between two drilled holes (default 0.25 mm).
    pub fn hole_to_hole(&self, a: &ObjectProps, b: &ObjectProps) -> Nm {
        let RuleKind::HoleToHole { min } = self.kind_of("HoleToHoleClearance", a, Some(b)) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Laser microvia limits: (max aspect ratio, min hole, max hole, stacking allowed). Defaults 1.0,
    /// 0.075-0.15 mm, no stacking.
    pub fn microvia(&self, a: &ObjectProps) -> (f32, Nm, Nm, bool) {
        let RuleKind::Microvia {
            max_aspect,
            laser_min_hole,
            laser_max_hole,
            stacked_allowed,
        } = self.kind_of("Microvia", a, None)
        else {
            unreachable!("kind_of returns the named kind")
        };
        (max_aspect, laser_min_hole, laser_max_hole, stacked_allowed)
    }

    /// Minimum copper-to-board-edge distance (default 0.3 mm).
    pub fn board_outline_clearance(&self, a: &ObjectProps) -> Nm {
        let RuleKind::BoardOutlineClearance { min } = self.kind_of("BoardOutlineClearance", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Minimum courtyard gap between two components (default 0.25 mm; 0 = may touch, not overlap).
    pub fn component_clearance(&self, a: &ObjectProps, b: &ObjectProps) -> Nm {
        let RuleKind::ComponentClearance { min } = self.kind_of("ComponentClearance", a, Some(b)) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Minimum gap between the 3D bodies of two components (default 0.25 mm; 0 = overlap only).
    pub fn component_clearance_3d(&self, a: &ObjectProps, b: &ObjectProps) -> Nm {
        let RuleKind::ComponentClearance3D { min } = self.kind_of("ComponentClearance3D", a, Some(b)) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Minimum silkscreen-to-pad distance (default 0.1 mm).
    pub fn silk_to_pad(&self, a: &ObjectProps) -> Nm {
        let RuleKind::SilkToPad { min } = self.kind_of("SilkToSolderMaskClearance", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Whether copper of two different nets may touch (default false).
    pub fn short_circuit_allowed(&self, a: &ObjectProps, b: &ObjectProps) -> bool {
        let RuleKind::ShortCircuit { allowed } = self.kind_of("ShortCircuit", a, Some(b)) else {
            unreachable!("kind_of returns the named kind")
        };
        allowed
    }

    /// Layers the object may be routed on (default Top and Bottom). Pass the properties of the
    /// net, with `layer` left empty to ask about the whole net.
    pub fn routing_layers(&self, a: &ObjectProps) -> Vec<Layer> {
        let RuleKind::RoutingLayers { layers } = self.kind_of("RoutingLayers", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        layers
    }

    /// Clearance between a pour and other copper (default 0.3 mm).
    pub fn pour_clearance(&self, a: &ObjectProps) -> Nm {
        let RuleKind::PourClearance { min } = self.kind_of("PolygonClearance", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        min
    }

    /// Pour connection to pads: (thermal, spoke width, air gap, spokes) (default thermal, 0.3 mm,
    /// 0.25 mm, 4 spokes).
    pub fn pour_connect(&self, a: &ObjectProps) -> (bool, Nm, Nm, u8) {
        let RuleKind::PourConnect {
            thermal,
            spoke_width,
            air_gap,
            spokes,
        } = self.kind_of("PolygonConnect", a, None)
        else {
            unreachable!("kind_of returns the named kind")
        };
        (thermal, spoke_width, air_gap, spokes)
    }

    /// Differential pair (width, gap, max uncoupled length) (default 0.2 / 0.2 / 5.0 mm).
    pub fn diff_pair(&self, a: &ObjectProps) -> (Nm, Nm, Nm) {
        let RuleKind::DiffPair { width, gap, max_uncoupled } = self.kind_of("DiffPairsRouting", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        (width, gap, max_uncoupled)
    }

    /// Length tolerance of a matched-length group (default 0.5 mm).
    pub fn matched_length(&self, a: &ObjectProps) -> Nm {
        let RuleKind::MatchedLength { tolerance } = self.kind_of("MatchedLengths", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        tolerance
    }

    /// (corner shape, min radius, max radius) of routed corners (default 45°, 0.5 / 2.0 mm).
    pub fn routing_corners(&self, a: &ObjectProps) -> (CornerShape, Nm, Nm) {
        let RuleKind::RoutingCorners { style, radius_min, radius_max } = self.kind_of("RoutingCorners", a, None) else {
            unreachable!("kind_of returns the named kind")
        };
        (style, radius_min, radius_max)
    }
}

/// Editor data of one rule that the checks do not read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleNote {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// Eight capital letters; empty = derived from the rule name (`RuleSet::rule_id`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Clearance rule: the per-object-type matrix is in use (stored; the checks still use the minimum).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub matrix_advanced: bool,
    /// Clearance matrix, `MATRIX_ROWS` rows of `MATRIX_COLS` values (row = first object, column = second).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matrix: Vec<Vec<Nm>>,
}

/// Object types of the clearance matrix: columns, and rows (rows add the hole).
pub const MATRIX_COLS: [&str; 9] = ["Arc", "Track", "SMD Pad", "TH Pad", "Via", "Fill", "Poly", "Region", "Text"];
pub const MATRIX_ROWS: [&str; 10] = ["Arc", "Track", "SMD Pad", "TH Pad", "Via", "Fill", "Poly", "Region", "Text", "Hole"];

impl RuleSet {
    /// The id shown for a rule: the stored one, or eight capitals derived from the name.
    pub fn rule_id(&self, name: &str) -> String {
        if let Some(n) = self.notes.get(name).filter(|n| !n.id.is_empty()) {
            return n.id.clone();
        }
        let mut h: u64 = 0xcbf29ce484222325;
        for b in name.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        (0..8)
            .map(|_| {
                let c = (b'A' + (h % 26) as u8) as char;
                h /= 26;
                c
            })
            .collect()
    }

    /// Comment of a rule ("" when none).
    pub fn comment(&self, name: &str) -> &str {
        self.notes.get(name).map_or("", |n| n.comment.as_str())
    }

    /// The note of a rule, created when missing.
    pub fn note_mut(&mut self, name: &str) -> &mut RuleNote {
        self.notes.entry(name.to_string()).or_default()
    }

    /// Renames a rule, carrying its note and id. Errors when the new name is empty or taken.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("A rule needs a name".into());
        }
        if new == old {
            return Ok(());
        }
        if self.get(new).is_some() {
            return Err(format!("A rule called '{new}' already exists"));
        }
        let id = self.rule_id(old);
        let r = self.rules.iter_mut().find(|r| r.name == old).ok_or_else(|| format!("No rule called '{old}'"))?;
        r.name = new.to_string();
        let mut note = self.notes.remove(old).unwrap_or_default();
        if note.id.is_empty() {
            note.id = id;
        }
        self.notes.insert(new.to_string(), note);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
enum QExpr {
    Pred(String, Option<String>),
    Not(Box<QExpr>),
    And(Box<QExpr>, Box<QExpr>),
    Or(Box<QExpr>, Box<QExpr>),
}

/// Query functions that can be evaluated against `ObjectProps`.
const QUERY_EVALUATED: [&str; 9] = [
    "innet",
    "innetclass",
    "inviaclass",
    "inpadclass",
    "inlayerclass",
    "onlayer",
    "incomponent",
    "incomponentclass",
    "hasfootprint",
];
/// Known query functions needing object data a scope does not have: accepted, they match nothing.
const QUERY_UNEVALUATED: [&str; 12] = [
    "isvia",
    "ispad",
    "istrack",
    "isarc",
    "isfill",
    "isregion",
    "ispolygon",
    "isbga",
    "ismultilayer",
    "inanydifferentialpair",
    "indifferentialpair",
    "isthroughholepad",
];

#[derive(Clone, Debug, PartialEq)]
enum QTok {
    Id(String),
    Str(String),
    Open,
    Close,
}

fn q_tokens(t: &str) -> Result<Vec<QTok>, String> {
    let c: Vec<char> = t.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        match c[i] {
            ch if ch.is_whitespace() => i += 1,
            '(' => {
                out.push(QTok::Open);
                i += 1;
            }
            ')' => {
                out.push(QTok::Close);
                i += 1;
            }
            '\'' => {
                let end = c[i + 1..].iter().position(|x| *x == '\'').ok_or("A quote is not closed")?;
                out.push(QTok::Str(c[i + 1..i + 1 + end].iter().collect()));
                i += end + 2;
            }
            ch if ch.is_alphanumeric() || ch == '_' => {
                let s = i;
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                out.push(QTok::Id(c[s..i].iter().collect()));
            }
            ch => return Err(format!("Unexpected character '{ch}'")),
        }
    }
    Ok(out)
}

struct QParser {
    t: Vec<QTok>,
    i: usize,
}

impl QParser {
    fn peek_kw(&self, kw: &str) -> bool {
        matches!(self.t.get(self.i), Some(QTok::Id(s)) if s.eq_ignore_ascii_case(kw))
    }
    fn or(&mut self) -> Result<QExpr, String> {
        let mut l = self.and()?;
        while self.peek_kw("or") {
            self.i += 1;
            l = QExpr::Or(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }
    fn and(&mut self) -> Result<QExpr, String> {
        let mut l = self.not()?;
        while self.peek_kw("and") {
            self.i += 1;
            l = QExpr::And(Box::new(l), Box::new(self.not()?));
        }
        Ok(l)
    }
    fn not(&mut self) -> Result<QExpr, String> {
        if self.peek_kw("not") {
            self.i += 1;
            return Ok(QExpr::Not(Box::new(self.not()?)));
        }
        self.atom()
    }
    fn atom(&mut self) -> Result<QExpr, String> {
        match self.t.get(self.i).cloned() {
            Some(QTok::Open) => {
                self.i += 1;
                let e = self.or()?;
                if self.t.get(self.i) != Some(&QTok::Close) {
                    return Err("A parenthesis is not closed".into());
                }
                self.i += 1;
                Ok(e)
            }
            Some(QTok::Id(name)) => {
                self.i += 1;
                let low = name.to_ascii_lowercase();
                let mut arg = None;
                if self.t.get(self.i) == Some(&QTok::Open) {
                    self.i += 1;
                    if let Some(QTok::Str(s)) = self.t.get(self.i).cloned() {
                        arg = Some(s);
                        self.i += 1;
                    }
                    if self.t.get(self.i) != Some(&QTok::Close) {
                        return Err(format!("{name}( needs a closing parenthesis"));
                    }
                    self.i += 1;
                }
                if QUERY_EVALUATED.contains(&low.as_str()) {
                    if arg.is_none() {
                        return Err(format!("{name} needs a name in quotes, e.g. {name}('x')"));
                    }
                } else if !QUERY_UNEVALUATED.contains(&low.as_str()) {
                    return Err(format!("Unknown query function '{name}'"));
                }
                Ok(QExpr::Pred(low, arg))
            }
            _ => Err("A condition is missing".into()),
        }
    }
}

fn q_parse(text: &str) -> Result<QExpr, String> {
    let mut p = QParser { t: q_tokens(text)?, i: 0 };
    let e = p.or()?;
    if p.i != p.t.len() {
        return Err("Unexpected text after the condition".into());
    }
    Ok(e)
}

/// Wildcard match (`*` any run, `?` one character), case-insensitive.
fn glob(p: &[char], s: &[char]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => (0..=s.len()).any(|k| glob(&p[1..], &s[k..])),
        Some(c) => !s.is_empty() && (*c == '?' || c.eq_ignore_ascii_case(&s[0])) && glob(&p[1..], &s[1..]),
    }
}

fn like(pattern: &str, value: Option<&str>) -> bool {
    value.is_some_and(|v| glob(&pattern.chars().collect::<Vec<_>>(), &v.chars().collect::<Vec<_>>()))
}

fn q_eval(e: &QExpr, o: &ObjectProps) -> bool {
    match e {
        QExpr::Not(x) => !q_eval(x, o),
        QExpr::And(a, b) => q_eval(a, o) && q_eval(b, o),
        QExpr::Or(a, b) => q_eval(a, o) || q_eval(b, o),
        QExpr::Pred(name, arg) => {
            let a = arg.as_deref().unwrap_or("");
            match name.as_str() {
                "innet" => like(a, o.net.as_deref()),
                "innetclass" => o.net_classes.iter().any(|c| like(a, Some(c.as_str()))),
                "inviaclass" => o.via_classes.iter().any(|c| like(a, Some(c.as_str()))),
                "inpadclass" => o.pad_classes.iter().any(|c| like(a, Some(c.as_str()))),
                "inlayerclass" => o.layer_classes.iter().any(|c| like(a, Some(c.as_str()))),
                "onlayer" => o.layer.is_some_and(|l| like(a, Some(l.name().as_str()))),
                "incomponent" => like(a, o.component.as_deref()),
                "incomponentclass" => o.component_classes.iter().any(|c| like(a, Some(c.as_str()))),
                "hasfootprint" => like(a, o.footprint.as_deref()),
                _ => false,
            }
        }
    }
}

thread_local! {
    static QUERY_CACHE: std::cell::RefCell<std::collections::HashMap<String, Option<std::rc::Rc<QExpr>>>> = Default::default();
}

/// Whether the object matches the query text. Text that does not read (see `query_check`) matches nothing;
/// `All` (or an empty query) matches everything.
pub fn query_matches(text: &str, o: &ObjectProps) -> bool {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("all") {
        return true;
    }
    let e = QUERY_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 512 {
            c.clear();
        }
        c.entry(t.to_string()).or_insert_with(|| q_parse(t).ok().map(std::rc::Rc::new)).clone()
    });
    e.is_some_and(|e| q_eval(&e, o))
}

/// Checks a query text (the "Test Queries" button): `Ok` with a note, or the problem.
pub fn query_check(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("all") {
        return Ok("The query matches every object.".into());
    }
    let e = q_parse(t)?;
    fn walk(e: &QExpr, out: &mut Vec<String>) {
        match e {
            QExpr::Pred(n, _) if !QUERY_EVALUATED.contains(&n.as_str()) => out.push(n.clone()),
            QExpr::Pred(..) => {}
            QExpr::Not(x) => walk(x, out),
            QExpr::And(a, b) | QExpr::Or(a, b) => {
                walk(a, out);
                walk(b, out);
            }
        }
    }
    let mut un = vec![];
    walk(&e, &mut un);
    if un.is_empty() {
        Ok("The query is valid.".into())
    } else {
        Ok(format!(
            "The query is valid, but {} cannot be evaluated for a rule scope yet and matches nothing.",
            un.join(", ")
        ))
    }
}

/// A scope written as a query (what the Custom Query field starts with).
pub fn scope_as_query(s: &Scope) -> String {
    match s {
        Scope::All => "All".into(),
        Scope::Net(n) => format!("InNet('{n}')"),
        Scope::NetClass(c) => format!("InNetClass('{c}')"),
        Scope::Layer(l) => format!("OnLayer('{}')", l.name()),
        Scope::Component(d) => format!("InComponent('{d}')"),
        Scope::Footprint(f) => format!("HasFootprint('{f}')"),
        Scope::ComponentClass(c) => format!("InComponentClass('{c}')"),
        Scope::ViaClass(c) => format!("InViaClass('{c}')"),
        Scope::PadClass(c) => format!("InPadClass('{c}')"),
        Scope::LayerClass(c) => format!("InLayerClass('{c}')"),
        Scope::And(parts) => parts.iter().map(scope_as_query).collect::<Vec<_>>().join(" And "),
        Scope::Query(q) => q.clone(),
    }
}

/// A scope as the Properties' Rules section shows it: "All", "Net = GND", "Net Class = HS", ...
pub fn scope_label(s: &Scope) -> String {
    match s {
        Scope::All => "All".into(),
        Scope::Net(n) => format!("Net = {n}"),
        Scope::NetClass(c) => format!("Net Class = {c}"),
        Scope::Layer(l) => format!("Layer = {}", l.name()),
        Scope::Component(d) => format!("Component = {d}"),
        Scope::Footprint(f) => format!("Footprint = {f}"),
        Scope::ViaClass(c) => format!("Via Class = {c}"),
        Scope::PadClass(c) => format!("Pad Class = {c}"),
        Scope::LayerClass(c) => format!("Layer Class = {c}"),
        other => scope_as_query(other),
    }
}

/// The values of a rule kind as the Properties' Rules section shows them (millimetres).
pub fn values_label(k: &RuleKind) -> String {
    let mm = |n: Nm| format!("{:.3} mm", n.mm());
    match k {
        RuleKind::Clearance { min } => format!("min {}", mm(*min)),
        RuleKind::Width { min, preferred, max } => format!("min {} / pref {} / max {}", mm(*min), mm(*preferred), mm(*max)),
        RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } => {
            format!("dia {} to {}, hole {} to {}", mm(*min_dia), mm(*max_dia), mm(*min_hole), mm(*max_hole))
        }
        RuleKind::DiffPair { width, gap, max_uncoupled } => format!("width {}, gap {}, max uncoupled {}", mm(*width), mm(*gap), mm(*max_uncoupled)),
        RuleKind::MatchedLength { tolerance } => format!("tolerance {}", mm(*tolerance)),
        other => other.kind_name().to_string(),
    }
}

impl Scope {
    /// Whether the object matches this scope. `And` needs every part to match (empty = matches).
    pub fn matches(&self, o: &ObjectProps) -> bool {
        match self {
            Scope::All => true,
            Scope::Net(n) => o.net.as_deref() == Some(n.as_str()),
            Scope::NetClass(c) => o.net_classes.iter().any(|x| x == c),
            Scope::ViaClass(c) => o.via_classes.iter().any(|x| x == c),
            Scope::PadClass(c) => o.pad_classes.iter().any(|x| x == c),
            Scope::LayerClass(c) => o.layer_classes.iter().any(|x| x == c),
            Scope::Layer(l) => o.layer == Some(*l),
            Scope::Component(d) => o.component.as_deref() == Some(d.as_str()),
            Scope::Footprint(f) => o.footprint.as_deref() == Some(f.as_str()),
            Scope::And(parts) => parts.iter().all(|s| s.matches(o)),
            Scope::ComponentClass(c) => o.component_classes.iter().any(|x| x == c),
            Scope::Query(q) => query_matches(q, o),
        }
    }

    /// Higher = more specific (used to break priority ties): All 0, Layer 1, NetClass 2,
    /// Footprint 3, Component 4, Net 5; the new object classes count like NetClass (2); `And` is the sum of its parts.
    pub fn specificity(&self) -> u32 {
        match self {
            Scope::All => 0,
            Scope::Layer(_) => 1,
            Scope::NetClass(_) | Scope::ViaClass(_) | Scope::PadClass(_) | Scope::LayerClass(_) => 2,
            Scope::Footprint(_) => 3,
            Scope::Component(_) => 4,
            Scope::Net(_) => 5,
            Scope::ComponentClass(_) => 3,
            Scope::Query(_) => 3,
            Scope::And(parts) => parts.iter().map(Scope::specificity).sum(),
        }
    }
}

impl Pcb {
    /// The properties a scope is matched against for one board object: net and net class (through
    /// `self.net`), layer (tracks, arcs, fills, regions, texts, lines, keep-outs; the copper side of
    /// a pad, flipped for footprints on the bottom; `None` for vias and through-hole pads), and for
    /// pads the component designator and footprint name. A pour (`BoardItem::Pour`) has no
    /// properties yet, so it gets the empty set.
    pub fn item_props(&self, item: BoardItem) -> ObjectProps {
        let with_net = |id: NetId, layer: Option<Layer>| {
            let (net, net_classes) = match self.net(id) {
                Some(n) => (Some(n.name.clone()), n.all_classes().map(str::to_string).collect()),
                None => (None, vec![]),
            };
            let layer_classes = layer.map_or_else(Vec::new, |l| self.layer_classes_of(l));
            ObjectProps {
                net,
                net_classes,
                layer,
                layer_classes,
                ..Default::default()
            }
        };
        match item {
            BoardItem::Pad { fp, pad } => {
                let Some(f) = self.footprints.get(fp) else { return ObjectProps::default() };
                let def_pad = self.fp_defs.get(&f.footprint).and_then(|d| d.pads.get(pad));
                let layer = match def_pad.map(|p| p.layers) {
                    Some(PadLayers::Top) => Some(if f.bottom { Layer::Bottom } else { Layer::Top }),
                    Some(PadLayers::Bottom) => Some(if f.bottom { Layer::Top } else { Layer::Bottom }),
                    Some(PadLayers::Through) | None => None,
                };
                let net = def_pad
                    .and_then(|p| f.pad_nets.iter().find(|(n, _)| *n == p.number))
                    .map_or(NetId::NONE, |(_, id)| *id);
                let mut o = with_net(net, layer);
                o.pad_classes = def_pad
                    .and_then(|p| f.pad_classes.iter().find(|(n, _)| *n == p.number))
                    .map_or_else(Vec::new, |(_, c)| c.clone());
                o.component = Some(f.designator.clone());
                o.footprint = Some(f.footprint.clone());
                o.component_classes = self.classes_of(&f.designator).into_iter().map(str::to_string).collect();
                o
            }
            BoardItem::TrackSeg { track, .. } => self.tracks.get(track).map_or_else(ObjectProps::default, |t| with_net(t.net, Some(t.layer))),
            BoardItem::Via(i) => self.vias.get(i).map_or_else(ObjectProps::default, |v| ObjectProps {
                via_classes: v.classes.clone(),
                ..with_net(v.net, None)
            }),
            BoardItem::Arc(i) => self.arcs.get(i).map_or_else(ObjectProps::default, |a| with_net(a.net, Some(a.layer))),
            BoardItem::Fill(i) => self.fills.get(i).map_or_else(ObjectProps::default, |f| with_net(f.net, Some(f.layer))),
            BoardItem::Region(i) => self.regions.get(i).map_or_else(ObjectProps::default, |r| with_net(r.net, Some(r.layer))),
            BoardItem::Text(i) => self.texts.get(i).map_or_else(ObjectProps::default, |t| with_net(NetId::NONE, Some(t.layer))),
            BoardItem::Line(i) => self.lines.get(i).map_or_else(ObjectProps::default, |l| with_net(NetId::NONE, Some(l.layer))),
            BoardItem::KeepOut(i) => self.keepouts.get(i).map_or_else(ObjectProps::default, |k| with_net(NetId::NONE, k.layer)),
            BoardItem::Pour(_) | BoardItem::Outline => ObjectProps::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, FootprintDef, PadDef, PadShape, Track, Via};
    use crate::units::Pt;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn on_net(net: &str) -> ObjectProps {
        ObjectProps {
            net: Some(net.into()),
            net_classes: vec!["Default".into()],
            ..Default::default()
        }
    }

    fn rule(name: &str, priority: u32, scope: Scope, kind: RuleKind) -> Rule {
        Rule {
            name: name.into(),
            enabled: true,
            priority,
            scope,
            scope2: Scope::All,
            kind,
        }
    }

    #[test]
    fn default_set_has_one_rule_per_kind_and_validates() {
        let rs = RuleSet::default_set();
        assert_eq!(rs.rules.len(), DEFAULT_KIND_NAMES.len());
        for (r, name) in rs.rules.iter().zip(DEFAULT_KIND_NAMES) {
            assert_eq!(r.kind.kind_name(), name);
            assert_eq!(r.name, name);
            assert_eq!(r.enabled, !matches!(name, "ComponentClearance3D" | "Height"));
            assert_eq!(r.scope, Scope::All);
        }
        assert!(rs.validate().is_empty(), "{:?}", rs.validate());
        assert_eq!(rs.clearance(&on_net("GND"), &on_net("VCC")), mm(0.2));
        assert_eq!(rs.width(&ObjectProps::default()), (mm(0.2), mm(0.25), mm(2.0)));
        assert_eq!(rs.routing_layers(&ObjectProps::default()), vec![Layer::Top, Layer::Bottom]);
    }

    #[test]
    fn gnd_track_gets_the_gnd_clearance_over_all() {
        let mut set = RuleSet::default_set();
        set.add(rule("GND clearance", 1, Scope::Net("GND".into()), RuleKind::Clearance { min: mm(0.3) }))
            .unwrap();
        let gnd = on_net("GND");
        // The Rules section asks the same pick the DRC makes (pair form for the clearance)
        let w = set.rule_for_pair("Clearance", &gnd, &gnd).expect("a clearance rule applies");
        assert_eq!(w.name, "GND clearance");
        assert_eq!(scope_label(&w.scope), "Net = GND");
        assert_eq!(values_label(&w.kind), "min 0.300 mm");
        let sig = set.rule_for_pair("Clearance", &on_net("SIG"), &on_net("SIG")).expect("the All rule applies");
        assert_eq!(scope_label(&sig.scope), "All");
    }

    #[test]
    fn specificity_orders_scopes() {
        let order = [
            Scope::All,
            Scope::Layer(Layer::Top),
            Scope::NetClass("Power".into()),
            Scope::Footprint("R_0603".into()),
            Scope::Component("R1".into()),
            Scope::Net("GND".into()),
        ];
        let specs: Vec<u32> = order.iter().map(Scope::specificity).collect();
        assert!(specs.windows(2).all(|w| w[0] < w[1]), "{specs:?}");
        let and = Scope::And(vec![Scope::Net("GND".into()), Scope::Layer(Layer::Top)]);
        assert_eq!(and.specificity(), 6);
    }

    #[test]
    fn scope_and_requires_every_part() {
        let and = Scope::And(vec![Scope::Net("GND".into()), Scope::Layer(Layer::Top)]);
        let mut o = on_net("GND");
        o.layer = Some(Layer::Top);
        assert!(and.matches(&o));
        o.layer = Some(Layer::Bottom);
        assert!(!and.matches(&o));
        assert!(!Scope::Net("GND".into()).matches(&on_net("gnd")), "net names are case-sensitive");
    }

    #[test]
    fn net_specific_clearance_wins_over_all() {
        let mut rs = RuleSet::default_set();
        rs.add(rule("GND clearance", 1, Scope::Net("GND".into()), RuleKind::Clearance { min: mm(0.15) }))
            .unwrap();
        assert_eq!(rs.clearance(&on_net("GND"), &on_net("VCC")), mm(0.15));
        assert_eq!(rs.clearance(&on_net("VCC"), &on_net("VCC")), mm(0.2));
    }

    #[test]
    fn priority_beats_specificity() {
        let mut rs = RuleSet::default_set();
        rs.add(rule("GND clearance", 2, Scope::Net("GND".into()), RuleKind::Clearance { min: mm(0.15) }))
            .unwrap();
        assert_eq!(rs.clearance(&on_net("GND"), &on_net("VCC")), mm(0.2));
    }

    #[test]
    fn pair_rule_matches_either_order() {
        let mut rs = RuleSet::default_set();
        let pair = Rule {
            name: "U1-R1".into(),
            enabled: true,
            priority: 1,
            scope: Scope::Component("U1".into()),
            scope2: Scope::Component("R1".into()),
            kind: RuleKind::ComponentClearance { min: mm(0.5) },
        };
        rs.add(pair).unwrap();
        let u1 = ObjectProps {
            component: Some("U1".into()),
            ..Default::default()
        };
        let r1 = ObjectProps {
            component: Some("R1".into()),
            ..Default::default()
        };
        let r2 = ObjectProps {
            component: Some("R2".into()),
            ..Default::default()
        };
        assert_eq!(rs.component_clearance(&u1, &r1), mm(0.5));
        assert_eq!(rs.component_clearance(&r1, &u1), mm(0.5));
        assert_eq!(rs.component_clearance(&r1, &r2), mm(0.25));
    }

    #[test]
    fn disabled_rule_is_ignored() {
        let mut rs = RuleSet::default_set();
        rs.add(rule("GND clearance", 1, Scope::Net("GND".into()), RuleKind::Clearance { min: mm(0.15) }))
            .unwrap();
        rs.set_enabled("GND clearance", false).unwrap();
        assert_eq!(rs.clearance(&on_net("GND"), &on_net("VCC")), mm(0.2));
        assert!(rs.set_enabled("nope", true).is_err());
    }

    #[test]
    fn allow_layer_adds_once() {
        let mut rs = RuleSet::default_set();
        rs.allow_layer(Layer::Mid(1));
        rs.allow_layer(Layer::Mid(1));
        let layers = rs.routing_layers(&ObjectProps::default());
        assert_eq!(layers, vec![Layer::Top, Layer::Bottom, Layer::Mid(1)]);
    }

    /// A board with one resistor (pad 1 on GND, pad 2 through-hole), one GND track on the bottom
    /// layer and one GND via.
    fn fixture() -> Pcb {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let pad = |number: &str, layers| PadDef {
            number: number.into(),
            pos: [Nm(0), Nm(0)],
            size: [mm(0.6), mm(0.6)],
            shape: PadShape::Rect,
            hole: Nm(0),
            layers,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: mm(0.05),
            ..Default::default()
        };
        let zero: Pt = [Nm(0), Nm(0)];
        let def = FootprintDef {
            layers: Default::default(),
            name: "R_0603".into(),
            description: String::new(),
            prefix: "R".into(),
            pads: vec![pad("1", PadLayers::Top), pad("2", PadLayers::Through)],
            graphics: vec![],
            courtyard: [zero, zero],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        };
        p.fp_defs.insert("R_0603".into(), def);
        p.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "R_0603".into(),
            designator: "R1".into(),
            comment: "10k".into(),
            pos: zero,
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), gnd)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Bottom,
            width: mm(0.25),
            points: vec![zero, zero],
            net: gnd,
        });
        p.vias.push(Via {
            pos: zero,
            dia: mm(0.6),
            hole: mm(0.3),
            net: gnd,
            ..Default::default()
        });
        p
    }

    #[test]
    fn item_props_for_pad_track_and_via() {
        let mut p = fixture();
        let smd = p.item_props(BoardItem::Pad { fp: 0, pad: 0 });
        assert_eq!(smd.net.as_deref(), Some("GND"));
        assert_eq!(smd.net_classes, vec!["Default".to_string()]);
        assert_eq!(smd.layer, Some(Layer::Top));
        assert_eq!(smd.component.as_deref(), Some("R1"));
        assert_eq!(smd.footprint.as_deref(), Some("R_0603"));

        let through = p.item_props(BoardItem::Pad { fp: 0, pad: 1 });
        assert_eq!(through.layer, None);
        assert_eq!(through.net, None);

        p.footprints[0].bottom = true;
        assert_eq!(p.item_props(BoardItem::Pad { fp: 0, pad: 0 }).layer, Some(Layer::Bottom));

        let track = p.item_props(BoardItem::TrackSeg { track: 0, seg: 0 });
        assert_eq!(track.layer, Some(Layer::Bottom));
        assert_eq!(track.net.as_deref(), Some("GND"));

        let via = p.item_props(BoardItem::Via(0));
        assert_eq!(via.layer, None);
        assert_eq!(via.net.as_deref(), Some("GND"));
    }

    #[test]
    fn validate_catches_bad_ranges_and_duplicates() {
        let mut rs = RuleSet::default_set();
        rs.rules.push(rule(
            "Width",
            9,
            Scope::All,
            RuleKind::Width {
                min: mm(0.5),
                preferred: mm(0.25),
                max: mm(2.0),
            },
        ));
        let problems = rs.validate();
        assert!(problems.iter().any(|m| m.contains("min <= preferred <= max")), "{problems:?}");
        assert!(problems.iter().any(|m| m.contains("Duplicate rule name 'Width'")), "{problems:?}");

        let mut bad_via = RuleSet::default_set();
        bad_via.rules[2].kind = RuleKind::ViaSize {
            min_dia: mm(0.5),
            max_dia: mm(1.0),
            min_hole: mm(0.25),
            max_hole: mm(1.2),
        };
        assert!(bad_via.validate().iter().any(|m| m.contains("smaller than its diameter")));
    }

    #[test]
    fn add_and_remove_check_names() {
        let mut rs = RuleSet::default_set();
        assert!(rs.add(rule("Clearance", 1, Scope::All, RuleKind::Clearance { min: mm(0.1) })).is_err());
        rs.remove("Clearance").unwrap();
        assert!(rs.get("Clearance").is_none());
        assert!(rs.remove("Clearance").is_err());
    }

    #[test]
    fn rule_set_serde_round_trip() {
        let mut rs = RuleSet::default_set();
        rs.add(rule(
            "Power",
            1,
            Scope::And(vec![Scope::NetClass("Power".into()), Scope::Layer(Layer::Top)]),
            RuleKind::Clearance { min: mm(0.3) },
        ))
        .unwrap();
        let json = serde_json::to_string(&rs).unwrap();
        let back: RuleSet = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rs);
    }

    #[test]
    fn old_board_without_rules_loads_default_set() {
        let mut v = serde_json::to_value(Pcb::default()).unwrap();
        v.as_object_mut().unwrap().remove("rules");
        let p: Pcb = serde_json::from_value(v).unwrap();
        assert_eq!(p.rules, RuleSet::default_set());
    }
}
