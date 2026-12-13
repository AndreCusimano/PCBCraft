//! Rule Wizard core (no drawing): the one-line descriptions of the rule types the wizard offers, the
//! default name of a new rule, and the step that turns the answers into a rule placed in the priority
//! order of its kind. The dialog is `app/dlg_rule_wizard.rs`; the rule lookups (`RuleSet::rule_for`,
//! `rule_for_pair`, `clearance`, ...) are the ones the checks use, so a rule made here takes effect at once.

use super::rules::{Rule, RuleKind, RuleSet, Scope};

/// The rule types the wizard can make: every kind of the model.
pub const WIZARD_KINDS: [&str; 28] = [
    "Clearance",
    "ClassClearance",
    "ShortCircuit",
    "UnRoutedNet",
    "Width",
    "RoutingVias",
    "RoutingLayers",
    "RoutingCorners",
    "DiffPairsRouting",
    "PasteMaskExpansion",
    "SolderMaskExpansion",
    "SolderMaskSliver",
    "ViaTenting",
    "SilkToSolderMaskClearance",
    "PolygonClearance",
    "PolygonConnect",
    "HoleSize",
    "MinimumAnnularRing",
    "HoleToHoleClearance",
    "BoardOutlineClearance",
    "Microvia",
    "MatchedLengths",
    "ReturnPath",
    "AcuteAngle",
    "ComponentClearance",
    "ComponentClearance3D",
    "Height",
    "ImpedanceWidth",
];

/// Rule types with a second object (the rule has a second scope): clearance-like pair rules.
pub const PAIR_KINDS: [&str; 4] = ["Clearance", "HoleToHoleClearance", "ComponentClearance", "ShortCircuit"];

/// Whether the rule type takes a second scope ("Where the second object matches").
pub fn takes_second_scope(kind_name: &str) -> bool {
    PAIR_KINDS.contains(&kind_name)
}

/// One line on what a rule type constrains, shown beside its name in the wizard's first step.
pub fn describe(kind_name: &str) -> &'static str {
    match kind_name {
        "Clearance" => "Minimum copper-to-copper gap between objects of different nets.",
        "ClassClearance" => "Clearance between two net classes, from a matrix of class pairs.",
        "ShortCircuit" => "Whether copper of different nets may touch (short circuit).",
        "UnRoutedNet" => "Reports nets whose pads are not all connected by copper.",
        "Width" => "Minimum, preferred and maximum track width.",
        "RoutingVias" => "Via diameter and hole range used when routing.",
        "RoutingLayers" => "Copper layers that tracks of the scope may use.",
        "RoutingCorners" => "Corner shape of routed tracks (45, 90 or rounded) and the arc radius.",
        "DiffPairsRouting" => "Width, gap and maximum uncoupled length of differential pairs.",
        "PasteMaskExpansion" => "Paste opening grown beyond an SMD pad.",
        "SolderMaskExpansion" => "Solder mask opening grown beyond a pad or via.",
        "SolderMaskSliver" => "Smallest solder mask web between two openings.",
        "ViaTenting" => "Whether vias are tented (no mask opening) on both sides.",
        "SilkToSolderMaskClearance" => "Smallest distance between silkscreen and pads.",
        "PolygonClearance" => "Clearance between a polygon pour and other copper.",
        "PolygonConnect" => "How pours connect to pads and vias (relief or direct).",
        "HoleSize" => "Smallest and largest drilled hole.",
        "MinimumAnnularRing" => "Minimum copper ring around a drilled hole.",
        "HoleToHoleClearance" => "Minimum gap between two drilled holes.",
        "BoardOutlineClearance" => "Minimum copper distance to the board edge.",
        "Microvia" => "Laser microvia aspect ratio, hole range and stacking.",
        "MatchedLengths" => "Length tolerance of a matched-length group.",
        "ReturnPath" => "Continuous reference copper under tracks of the chosen net classes.",
        "AcuteAngle" => "Smallest angle allowed where two tracks of one net meet.",
        "ComponentClearance" => "Minimum courtyard gap between components.",
        "ComponentClearance3D" => "Minimum gap between the 3D bodies of components.",
        "Height" => "Tallest component body above the top or below the bottom of the board.",
        "ImpedanceWidth" => "Track width of an impedance profile, within a tolerance.",
        _ => "",
    }
}

/// What the wizard collected: the rule type with its values, the name, the comment, the scopes and
/// where the rule goes among the rules of its type.
#[derive(Clone, Debug, PartialEq)]
pub struct WizardRule {
    pub kind: RuleKind,
    pub name: String,
    pub comment: String,
    pub scope: Scope,
    /// Used by pair rule types only; other types store `Scope::All`.
    pub scope2: Scope,
}

impl WizardRule {
    /// A new rule of `kind_name` with the model's default values, scope All and no comment.
    #[cfg(test)]
    pub fn new(kind_name: &str, name: &str) -> Option<WizardRule> {
        Some(WizardRule {
            kind: super::rules::default_kind(kind_name)?,
            name: name.to_string(),
            comment: String::new(),
            scope: Scope::All,
            scope2: Scope::All,
        })
    }
}

/// The default name of a new rule of a type: `<type>_1`, or the first `<type>_n` not used in `rs`.
pub fn default_name(rs: &RuleSet, kind_name: &str) -> String {
    (1..).map(|n| format!("{kind_name}_{n}")).find(|n| rs.get(n).is_none()).unwrap_or_default()
}

/// The rules of one type in priority order (1 first); ties keep the order of the set.
pub fn same_kind_rules<'a>(rs: &'a RuleSet, kind_name: &str) -> Vec<&'a Rule> {
    let mut v: Vec<&Rule> = rs.rules.iter().filter(|r| r.kind.kind_name() == kind_name).collect();
    v.sort_by_key(|r| r.priority);
    v
}

/// Builds the rule from the wizard's answers, checking the name and the values. The name must be
/// new in `rs`; the values must pass the same checks as the rules editor.
pub fn build_rule(rs: &RuleSet, w: &WizardRule) -> Result<Rule, String> {
    let name = w.name.trim();
    if name.is_empty() {
        return Err("The rule needs a name".into());
    }
    if rs.get(name).is_some() {
        return Err(format!("A rule called '{name}' already exists"));
    }
    let scope2 = if takes_second_scope(w.kind.kind_name()) {
        w.scope2.clone()
    } else {
        Scope::All
    };
    let rule = Rule {
        name: name.to_string(),
        enabled: true,
        priority: 1,
        scope: w.scope.clone(),
        scope2,
        kind: w.kind.clone(),
    };
    // Same checks as the whole set (names, ranges, sizes), run on a set that holds only this rule.
    let probe = RuleSet {
        name: String::new(),
        rules: vec![rule.clone()],
        notes: Default::default(),
    };
    if let Some(problem) = probe.validate().into_iter().next() {
        return Err(problem);
    }
    Ok(rule)
}

/// Adds a built rule to `rs` at `position` among the rules of its type (0 = highest priority; a
/// position past the end puts it last). The priorities of the rules of that type are renumbered 1..n
/// in the new order; rules of other types keep their numbers. Returns the name of the rule.
/// One call is one edit: on error `rs` is unchanged.
pub fn insert_rule(rs: &mut RuleSet, mut rule: Rule, position: usize) -> Result<String, String> {
    if rule.name.trim().is_empty() {
        return Err("A rule needs a name".into());
    }
    if rs.get(&rule.name).is_some() {
        return Err(format!("A rule called '{}' already exists", rule.name));
    }
    let kind = rule.kind.kind_name();
    let mut order: Vec<usize> = (0..rs.rules.len()).filter(|i| rs.rules[*i].kind.kind_name() == kind).collect();
    order.sort_by_key(|i| rs.rules[*i].priority);
    let name = rule.name.clone();
    rule.priority = 0;
    rs.rules.push(rule);
    let new_index = rs.rules.len() - 1;
    order.insert(position.min(order.len()), new_index);
    for (n, i) in order.into_iter().enumerate() {
        rs.rules[i].priority = n as u32 + 1;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::default_kind;
    use crate::model::{Layer, ObjectProps};
    use crate::units::Nm;

    fn props(net: Option<&str>) -> ObjectProps {
        ObjectProps {
            net: net.map(String::from),
            layer: Some(Layer::Top),
            ..Default::default()
        }
    }

    fn gnd_clearance(name: &str) -> WizardRule {
        let mut w = WizardRule::new("Clearance", name).unwrap();
        w.kind = RuleKind::Clearance { min: Nm::from_mm(0.3) };
        w.scope = Scope::Net("GND".into());
        w
    }

    fn prio(rs: &RuleSet, kind: &str) -> Vec<(String, u32)> {
        same_kind_rules(rs, kind).into_iter().map(|r| (r.name.clone(), r.priority)).collect()
    }

    #[test]
    fn every_wizard_kind_has_a_model_default_and_a_description() {
        for k in WIZARD_KINDS {
            assert!(default_kind(k).is_some(), "{k} has no default");
            assert!(!describe(k).is_empty(), "{k} has no description");
        }
        for k in crate::model::DEFAULT_KIND_NAMES {
            assert!(WIZARD_KINDS.contains(&k), "{k} is not offered");
        }
    }

    #[test]
    fn default_names_are_unique_and_numbered() {
        let mut rs = RuleSet::default();
        assert_eq!(default_name(&rs, "Clearance"), "Clearance_1");
        assert_eq!(default_name(&rs, "Width"), "Width_1");
        rs.add(Rule {
            name: "Clearance_1".into(),
            enabled: true,
            priority: 9,
            scope: Scope::All,
            scope2: Scope::All,
            kind: default_kind("Clearance").unwrap(),
        })
        .unwrap();
        assert_eq!(default_name(&rs, "Clearance"), "Clearance_2");
        // A gap is filled first.
        rs.add(Rule {
            name: "Clearance_3".into(),
            enabled: true,
            priority: 10,
            scope: Scope::All,
            scope2: Scope::All,
            kind: default_kind("Clearance").unwrap(),
        })
        .unwrap();
        assert_eq!(default_name(&rs, "Clearance"), "Clearance_2");
    }

    #[test]
    fn gnd_clearance_from_the_wizard_wins_for_a_gnd_track() {
        let mut rs = RuleSet::default();
        let rule = build_rule(&rs, &gnd_clearance("Clearance_1")).unwrap();
        insert_rule(&mut rs, rule, 0).unwrap();

        let gnd = props(Some("GND"));
        let other = props(Some("VCC"));
        assert_eq!(rs.rule_for_pair("Clearance", &gnd, &other).map(|r| r.name.as_str()), Some("Clearance_1"));
        assert_eq!(rs.clearance(&gnd, &other), Nm::from_mm(0.3));
        // Nets that are not GND still get the default All clearance.
        assert_eq!(rs.clearance(&props(Some("VCC")), &other), Nm::from_mm(0.2));
        assert_eq!(rs.get("Clearance").unwrap().priority, 2);
    }

    #[test]
    fn a_rule_placed_last_loses_to_the_default_all_rule() {
        let mut rs = RuleSet::default();
        let n = same_kind_rules(&rs, "Clearance").len();
        let rule = build_rule(&rs, &gnd_clearance("Clearance_1")).unwrap();
        insert_rule(&mut rs, rule, n).unwrap();
        assert_eq!(rs.clearance(&props(Some("GND")), &props(Some("VCC"))), Nm::from_mm(0.2));
        assert_eq!(prio(&rs, "Clearance").last().unwrap().0, "Clearance_1");
    }

    #[test]
    fn insert_at_a_position_renumbers_only_that_type() {
        let mut rs = RuleSet::default();
        let before_width = rs.get("Width").unwrap().priority;
        let w = WizardRule::new("Clearance", "Mid").unwrap();
        let rule = build_rule(&rs, &w).unwrap();
        insert_rule(&mut rs, rule, 1).unwrap();
        assert_eq!(prio(&rs, "Clearance"), vec![("Clearance".to_string(), 1), ("Mid".to_string(), 2)]);
        assert_eq!(rs.get("Width").unwrap().priority, before_width, "other types keep their numbers");

        let rule = build_rule(&rs, &gnd_clearance("Top")).unwrap();
        insert_rule(&mut rs, rule, 0).unwrap();
        let names: Vec<String> = prio(&rs, "Clearance").into_iter().map(|p| p.0).collect();
        assert_eq!(names, vec!["Top", "Clearance", "Mid"]);
        let nums: Vec<u32> = prio(&rs, "Clearance").into_iter().map(|p| p.1).collect();
        assert_eq!(nums, vec![1, 2, 3]);
    }

    #[test]
    fn names_must_be_new_and_not_empty() {
        let mut rs = RuleSet::default();
        assert!(build_rule(&rs, &WizardRule::new("Clearance", "  ").unwrap()).is_err());
        let dup = build_rule(&rs, &WizardRule::new("Clearance", "Clearance").unwrap());
        assert!(dup.is_err(), "the default set already has Clearance");
        let rule = build_rule(&rs, &WizardRule::new("Clearance", "Clearance_1").unwrap()).unwrap();
        insert_rule(&mut rs, rule.clone(), 0).unwrap();
        assert!(insert_rule(&mut rs, rule, 0).is_err());
    }

    #[test]
    fn bad_values_are_refused_and_leave_the_set_alone() {
        let rs = RuleSet::default();
        let mut w = WizardRule::new("Clearance", "Neg").unwrap();
        w.kind = RuleKind::Clearance { min: Nm::from_mm(-0.1) };
        assert!(build_rule(&rs, &w).is_err());
        let mut w = WizardRule::new("Width", "W").unwrap();
        w.kind = RuleKind::Width {
            min: Nm::from_mm(0.5),
            preferred: Nm::from_mm(0.2),
            max: Nm::from_mm(1.0),
        };
        assert!(build_rule(&rs, &w).is_err());
    }

    #[test]
    fn second_scope_is_kept_for_pair_rules_only() {
        let rs = RuleSet::default();
        let mut w = gnd_clearance("P");
        w.scope2 = Scope::Net("VCC".into());
        assert_eq!(build_rule(&rs, &w).unwrap().scope2, Scope::Net("VCC".into()));
        let mut w = WizardRule::new("Width", "W").unwrap();
        w.scope2 = Scope::Net("VCC".into());
        assert_eq!(build_rule(&rs, &w).unwrap().scope2, Scope::All);
    }
}
