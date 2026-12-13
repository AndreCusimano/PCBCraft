//! Logic of the rules editor view with no drawing: the category tree, the rule table with its
//! sorting and filter, the one-line attribute summaries, priority moves and the scope kinds of a rule
//! page. Tested below.

use crate::model::{scope_as_query, CornerShape, Layer, Rule, RuleKind, RuleSet, Scope};
use crate::ui_kit::Icon;
use crate::units::Nm;

/// Rule tree: category name and the kinds it lists. Every kind of the model is listed once.
pub(super) const CATEGORIES: [(&str, &[&str]); 10] = [
    ("Electrical", &["Clearance", "ClassClearance", "ShortCircuit", "UnRoutedNet"]),
    ("Routing", &["Width", "RoutingVias", "RoutingLayers", "RoutingCorners", "DiffPairsRouting"]),
    ("SMT", &["PasteMaskExpansion"]),
    ("Mask", &["SolderMaskExpansion", "SolderMaskSliver", "ViaTenting", "SilkToSolderMaskClearance"]),
    ("Plane", &["PolygonClearance", "PolygonConnect"]),
    ("Testpoint", &[]),
    (
        "Manufacturing",
        &["HoleSize", "MinimumAnnularRing", "HoleToHoleClearance", "BoardOutlineClearance", "Microvia"],
    ),
    ("High Speed", &["MatchedLengths", "ReturnPath", "AcuteAngle"]),
    ("Placement", &["ComponentClearance", "ComponentClearance3D", "Height"]),
    // Estimated: the category has no types of its own here
    ("Signal Integrity", &["ImpedanceWidth"]),
];

/// The icon of each category of `CATEGORIES`, in the same order (the tree and the rule table show it).
pub(super) const CATEGORY_ICONS: [Icon; 10] = [
    Icon::RuleElectrical,
    Icon::RuleRouting,
    Icon::RuleSmt,
    Icon::RuleMask,
    Icon::RulePlane,
    Icon::RuleTestpoint,
    Icon::RuleManufacturing,
    Icon::RuleHighSpeed,
    Icon::RulePlacement,
    Icon::RuleSignalIntegrity,
];

/// The icon of category index `ci` (a rule, a type and a category show the icon of their category).
pub(super) fn category_icon(ci: usize) -> Icon {
    CATEGORY_ICONS.get(ci).copied().unwrap_or(Icon::Rules)
}

/// Kinds that take a second scope (pair rules).
pub(super) const PAIR_KINDS: [&str; 4] = ["Clearance", "HoleToHoleClearance", "ComponentClearance", "ShortCircuit"];

/// The name of a kind as the tree and table show it.
pub(super) fn kind_title(kind: &str) -> &'static str {
    match kind {
        "Clearance" => "Clearance",
        "ClassClearance" => "Class Clearance",
        "ShortCircuit" => "Short-Circuit",
        "UnRoutedNet" => "Un-Routed Net",
        "Width" => "Width",
        "RoutingVias" => "Routing Via Style",
        "RoutingLayers" => "Routing Layers",
        "RoutingCorners" => "Routing Corners",
        "DiffPairsRouting" => "Differential Pairs Routing",
        "PasteMaskExpansion" => "Paste Mask Expansion",
        "SolderMaskExpansion" => "Solder Mask Expansion",
        "SolderMaskSliver" => "Minimum Solder Mask Sliver",
        "ViaTenting" => "Via Tenting",
        "SilkToSolderMaskClearance" => "Silk To Solder Mask Clearance",
        "PolygonClearance" => "Polygon Clearance",
        "PolygonConnect" => "Polygon Connect Style",
        "HoleSize" => "Hole Size",
        "MinimumAnnularRing" => "Minimum Annular Ring",
        "HoleToHoleClearance" => "Hole To Hole Clearance",
        "BoardOutlineClearance" => "Board Outline Clearance",
        "Microvia" => "Micro Via",
        "MatchedLengths" => "Matched Lengths",
        "ReturnPath" => "Return Path",
        "AcuteAngle" => "Acute Angle",
        "ComponentClearance" => "Component Clearance",
        "ComponentClearance3D" => "Component Clearance 3D",
        "Height" => "Height",
        "ImpedanceWidth" => "Impedance Width",
        _ => "Rule",
    }
}

/// Category index of a kind.
pub(super) fn category_index(kind: &str) -> usize {
    CATEGORIES.iter().position(|(_, ks)| ks.contains(&kind)).unwrap_or(0)
}

/// What the tree has selected.
#[derive(Clone, Debug, PartialEq, Default)]
pub(super) enum Node {
    /// The root ("Design Rules"): every rule.
    #[default]
    Root,
    Category(usize),
    Kind(String),
    Rule(String),
}

/// One line of the rule table.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub name: String,
    pub priority: u32,
    pub enabled: bool,
    pub kind: &'static str,
    pub category: &'static str,
    pub scope: String,
    pub attrs: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum SortCol {
    Name,
    #[default]
    Priority,
    Enabled,
    Type,
    Category,
    Scope,
    Attributes,
}

pub(super) const COLUMNS: [(&str, SortCol); 7] = [
    ("Name", SortCol::Name),
    ("Priority", SortCol::Priority),
    ("Enabled", SortCol::Enabled),
    ("Type", SortCol::Type),
    ("Category", SortCol::Category),
    ("Scope", SortCol::Scope),
    ("Attributes", SortCol::Attributes),
];

/// A length as text in mm without trailing zeros (`0.125mm`).
pub(super) fn fmt_mm(v: Nm) -> String {
    let s = format!("{:.4}", v.mm64());
    format!("{} mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// A rule scope as the table shows it: `All`, or the conditions as a query; pair rules show `first - second`.
pub(super) fn scope_summary(r: &Rule) -> String {
    let first = scope_as_query(&r.scope);
    if PAIR_KINDS.contains(&r.kind.kind_name()) {
        format!("{first} - {}", scope_as_query(&r.scope2))
    } else {
        first
    }
}

/// One-line summary of a rule's constraint values.
pub(super) fn attributes(k: &RuleKind) -> String {
    let m = fmt_mm;
    match k {
        RuleKind::Clearance { min } => format!("Clearance = {}", m(*min)),
        RuleKind::Width { min, preferred, max } => format!("Min = {}; Preferred = {}; Max = {}", m(*min), m(*preferred), m(*max)),
        RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } => {
            format!("Diameter = {} to {}; Hole = {} to {}", m(*min_dia), m(*max_dia), m(*min_hole), m(*max_hole))
        }
        RuleKind::HoleSize { min, max } => format!("Min = {}; Max = {}", m(*min), m(*max)),
        RuleKind::AnnularRing { min } => format!("Minimum Annular Ring = {}", m(*min)),
        RuleKind::HoleToHole { min } => format!("Hole To Hole Clearance = {}", m(*min)),
        RuleKind::BoardOutlineClearance { min } => format!("Clearance = {}", m(*min)),
        RuleKind::ComponentClearance { min } => format!("Clearance = {}", m(*min)),
        RuleKind::ComponentClearance3D { min } => format!("Clearance = {}", m(*min)),
        RuleKind::Height { max, side } => match side {
            Some(l) => format!("Max Height = {}; Side = {}", m(*max), l.name()),
            None => format!("Max Height = {}", m(*max)),
        },
        RuleKind::SilkToPad { min } => format!("Clearance = {}", m(*min)),
        RuleKind::ShortCircuit { allowed } => format!("Allowed = {}", if *allowed { "Yes" } else { "No" }),
        RuleKind::UnroutedNet => "Check Un-Routed Nets".into(),
        RuleKind::RoutingLayers { layers } => format!("Layers = {}", layers.iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")),
        RuleKind::PourClearance { min } => format!("Clearance = {}", m(*min)),
        RuleKind::PourConnect {
            thermal,
            spoke_width,
            air_gap,
            spokes,
        } => {
            format!(
                "{}; Air Gap = {}; Conductors = {}; Conductor Width = {}",
                if *thermal { "Relief Connect" } else { "Direct Connect" },
                m(*air_gap),
                spokes,
                m(*spoke_width)
            )
        }
        RuleKind::DiffPair { width, gap, max_uncoupled } => format!("Width = {}; Gap = {}; Max Uncoupled = {}", m(*width), m(*gap), m(*max_uncoupled)),
        RuleKind::MatchedLength { tolerance } => format!("Tolerance = {}", m(*tolerance)),
        RuleKind::SolderMaskExpansion { expansion } | RuleKind::PasteMaskExpansion { expansion } => format!("Expansion = {}", m(*expansion)),
        RuleKind::ViaTenting { tented } => format!("Tented = {}", if *tented { "Yes" } else { "No" }),
        RuleKind::SolderMaskSliver { min } => format!("Minimum Solder Mask Sliver = {}", m(*min)),
        RuleKind::Microvia {
            max_aspect,
            laser_min_hole,
            laser_max_hole,
            stacked_allowed,
        } => format!(
            "Max Aspect = {max_aspect}; Hole = {} to {}; Stacking - {}",
            m(*laser_min_hole),
            m(*laser_max_hole),
            if *stacked_allowed { "Allowed" } else { "Not allowed" }
        ),
        RuleKind::ImpedanceWidth { tolerance_pct } => format!("Tolerance = {tolerance_pct}%"),
        RuleKind::ClassClearance { pairs } => format!("{} class pair(s)", pairs.len()),
        RuleKind::ReturnPath { classes, max_gap_crossing } => format!("Classes = {}; Max Gap = {}", classes.join(", "), m(*max_gap_crossing)),
        RuleKind::AcuteAngle { min_deg } => format!("Min Angle = {min_deg} deg"),
        RuleKind::RoutingCorners { style, radius_min, radius_max } => {
            let s = match style {
                CornerShape::Diagonal45 => "45 Degrees",
                CornerShape::Orthogonal90 => "90 Degrees",
                CornerShape::Arc45 => "Rounded, 45",
                CornerShape::ArcAny => "Rounded, any angle",
            };
            format!("Style - {s}; Radius = {} to {}", m(*radius_min), m(*radius_max))
        }
    }
}

pub(super) fn row_of(r: &Rule) -> Row {
    let kn = r.kind.kind_name();
    Row {
        name: r.name.clone(),
        priority: r.priority,
        enabled: r.enabled,
        kind: kind_title(kn),
        category: CATEGORIES[category_index(kn)].0,
        scope: scope_summary(r),
        attrs: attributes(&r.kind),
    }
}

/// The rules the node lists, as table rows; `search` keeps rows whose name, type or scope contains the text.
pub(super) fn rows(rs: &RuleSet, node: &Node, search: &str) -> Vec<Row> {
    let search = search.trim().to_lowercase();
    rs.rules
        .iter()
        .filter(|r| {
            let kn = r.kind.kind_name();
            match node {
                Node::Root => true,
                Node::Category(c) => CATEGORIES.get(*c).is_some_and(|(_, ks)| ks.contains(&kn)),
                Node::Kind(k) => kn == k,
                Node::Rule(n) => &r.name == n,
            }
        })
        .map(row_of)
        .filter(|row| search.is_empty() || [&row.name, row.kind, &row.scope].iter().any(|t| t.to_lowercase().contains(&search)))
        .collect()
}

/// Sorts rows by a column (stable, so rows that tie keep their order).
pub(super) fn sort_rows(rows: &mut [Row], col: SortCol, ascending: bool) {
    rows.sort_by(|a, b| {
        let o = match col {
            SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortCol::Priority => a.priority.cmp(&b.priority),
            SortCol::Enabled => a.enabled.cmp(&b.enabled),
            SortCol::Type => a.kind.cmp(b.kind),
            SortCol::Category => a.category.cmp(b.category),
            SortCol::Scope => a.scope.to_lowercase().cmp(&b.scope.to_lowercase()),
            SortCol::Attributes => a.attrs.cmp(&b.attrs),
        };
        if ascending {
            o
        } else {
            o.reverse()
        }
    });
}

/// Rules of one kind in priority order (ties keep their order in the set): indices into `rs.rules`.
pub(super) fn kind_order(rs: &RuleSet, kind: &str) -> Vec<usize> {
    let mut v: Vec<usize> = (0..rs.rules.len()).filter(|i| rs.rules[*i].kind.kind_name() == kind).collect();
    v.sort_by_key(|i| rs.rules[*i].priority);
    v
}

/// Moves a rule one place up (towards priority 1, `up`) or down in the priority list of its kind; the
/// rules of the kind are numbered 1.. in the new order.
pub(super) fn move_priority(rs: &mut RuleSet, name: &str, up: bool) -> Result<(), String> {
    let kind = rs.get(name).ok_or_else(|| format!("No rule called '{name}'"))?.kind.kind_name();
    let mut order = kind_order(rs, kind);
    let pos = order.iter().position(|i| rs.rules[*i].name == name).unwrap_or(0);
    let to = if up { pos.checked_sub(1) } else { (pos + 1 < order.len()).then_some(pos + 1) };
    let Some(to) = to else {
        return Err("The rule is already at the end of its priority list".into());
    };
    order.swap(pos, to);
    for (n, i) in order.into_iter().enumerate() {
        rs.rules[i].priority = n as u32 + 1;
    }
    Ok(())
}

/// Sets a rule's priority (1 = first); the other rules of the kind keep their order and are renumbered.
pub(super) fn set_priority(rs: &mut RuleSet, name: &str, priority: u32) -> Result<(), String> {
    let kind = rs.get(name).ok_or_else(|| format!("No rule called '{name}'"))?.kind.kind_name();
    let mut order = kind_order(rs, kind);
    let pos = order.iter().position(|i| rs.rules[*i].name == name).unwrap_or(0);
    let i = order.remove(pos);
    let at = (priority.max(1) as usize - 1).min(order.len());
    order.insert(at, i);
    for (n, i) in order.into_iter().enumerate() {
        rs.rules[i].priority = n as u32 + 1;
    }
    Ok(())
}

/// A rule name not used in `rs`: `base`, then `base 2`, `base 3`, ...
pub(super) fn unique_name(rs: &RuleSet, base: &str) -> String {
    if rs.get(base).is_none() {
        return base.to_string();
    }
    (2..).map(|n| format!("{base} {n}")).find(|n| rs.get(n).is_none()).unwrap_or_default()
}

/// Adds a rule of `kind_name` with its default values at the end of the priority list of its kind.
pub(super) fn add_rule_of_kind(rs: &mut RuleSet, kind_name: &str) -> Result<String, String> {
    let kind = crate::model::default_kind(kind_name).ok_or_else(|| format!("Unknown rule kind '{kind_name}'"))?;
    let priority = kind_order(rs, kind_name).last().map_or(1, |i| rs.rules[*i].priority + 1);
    let name = unique_name(rs, kind_name);
    rs.add(Rule {
        name: name.clone(),
        enabled: true,
        priority,
        scope: Scope::All,
        scope2: Scope::All,
        kind,
    })?;
    Ok(name)
}

/// Copies a rule (new name, one priority place after the original is not needed: it goes last of its kind).
pub(super) fn duplicate_rule(rs: &mut RuleSet, name: &str) -> Result<String, String> {
    let orig = rs.get(name).ok_or_else(|| format!("No rule called '{name}'"))?.clone();
    let new_name = unique_name(rs, name);
    let priority = kind_order(rs, orig.kind.kind_name()).last().map_or(1, |i| rs.rules[*i].priority + 1);
    let note = rs.notes.get(name).cloned().map(|n| crate::model::RuleNote { id: String::new(), ..n });
    rs.add(Rule {
        name: new_name.clone(),
        priority,
        ..orig
    })?;
    if let Some(n) = note {
        rs.notes.insert(new_name.clone(), n);
    }
    Ok(new_name)
}

/// Deletes a rule and its note.
pub(super) fn delete_rule(rs: &mut RuleSet, name: &str) -> Result<(), String> {
    rs.remove(name)?;
    rs.notes.remove(name);
    Ok(())
}

/// How a rule page lets the person pick the objects of a scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScopeKind {
    All,
    Net,
    NetClass,
    Layer,
    Component,
    ComponentClass,
    Footprint,
    ViaClass,
    PadClass,
    LayerClass,
    Query,
}

pub(super) const SCOPE_KINDS: [(ScopeKind, &str); 11] = [
    (ScopeKind::All, "All"),
    (ScopeKind::Net, "Net"),
    (ScopeKind::NetClass, "Net Class"),
    (ScopeKind::Layer, "Layer"),
    (ScopeKind::Component, "Component"),
    (ScopeKind::ComponentClass, "Component Class"),
    (ScopeKind::Footprint, "Footprint"),
    (ScopeKind::ViaClass, "Via Class"),
    (ScopeKind::PadClass, "Pad Class"),
    (ScopeKind::LayerClass, "Layer Class"),
    (ScopeKind::Query, "Custom Query"),
];

pub(super) fn scope_kind(s: &Scope) -> ScopeKind {
    match s {
        Scope::All => ScopeKind::All,
        Scope::Net(_) => ScopeKind::Net,
        Scope::NetClass(_) => ScopeKind::NetClass,
        Scope::Layer(_) => ScopeKind::Layer,
        Scope::Component(_) => ScopeKind::Component,
        Scope::ComponentClass(_) => ScopeKind::ComponentClass,
        Scope::Footprint(_) => ScopeKind::Footprint,
        Scope::ViaClass(_) => ScopeKind::ViaClass,
        Scope::PadClass(_) => ScopeKind::PadClass,
        Scope::LayerClass(_) => ScopeKind::LayerClass,
        Scope::And(_) | Scope::Query(_) => ScopeKind::Query,
    }
}

/// The value text of a simple scope (`""` for All); a custom query gives its text.
pub(super) fn scope_value(s: &Scope) -> String {
    match s {
        Scope::All => String::new(),
        Scope::Net(v) | Scope::NetClass(v) | Scope::Component(v) | Scope::ComponentClass(v) | Scope::Footprint(v) | Scope::Query(v) => v.clone(),
        Scope::ViaClass(v) | Scope::PadClass(v) | Scope::LayerClass(v) => v.clone(),
        Scope::Layer(l) => l.name(),
        Scope::And(_) => scope_as_query(s),
    }
}

/// The scope of a kind with a value; a layer name that is unknown gives an error.
pub(super) fn make_scope(kind: ScopeKind, value: &str) -> Result<Scope, String> {
    let v = value.trim().to_string();
    Ok(match kind {
        ScopeKind::All => Scope::All,
        ScopeKind::Net => Scope::Net(v),
        ScopeKind::NetClass => Scope::NetClass(v),
        ScopeKind::Layer => Scope::Layer(Layer::from_name(&v).ok_or_else(|| format!("Unknown layer '{v}'"))?),
        ScopeKind::Component => Scope::Component(v),
        ScopeKind::ComponentClass => Scope::ComponentClass(v),
        ScopeKind::Footprint => Scope::Footprint(v),
        ScopeKind::ViaClass => Scope::ViaClass(v),
        ScopeKind::PadClass => Scope::PadClass(v),
        ScopeKind::LayerClass => Scope::LayerClass(v),
        ScopeKind::Query => Scope::Query(v),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ObjectProps;

    fn named(rs: &RuleSet, kind: &str) -> Vec<(String, u32)> {
        kind_order(rs, kind)
            .into_iter()
            .map(|i| (rs.rules[i].name.clone(), rs.rules[i].priority))
            .collect()
    }

    #[test]
    fn every_kind_is_in_one_category() {
        for k in crate::model::DEFAULT_KIND_NAMES
            .iter()
            .chain(["ClassClearance", "ReturnPath", "AcuteAngle"].iter())
        {
            let n = CATEGORIES.iter().filter(|(_, ks)| ks.contains(k)).count();
            assert_eq!(n, 1, "{k} is listed {n} times");
        }
        assert_eq!(CATEGORIES[category_index("Width")].0, "Routing");
        assert_eq!(CATEGORIES[category_index("PolygonConnect")].0, "Plane");
    }

    #[test]
    fn tree_rows_by_category_and_kind() {
        let rs = RuleSet::default();
        assert_eq!(rows(&rs, &Node::Root, "").len(), rs.rules.len());
        let routing = rows(&rs, &Node::Category(1), "");
        assert!(routing.iter().all(|r| r.category == "Routing"));
        assert!(routing.iter().any(|r| r.name == "Width"));
        assert_eq!(rows(&rs, &Node::Category(5), "").len(), 0, "Testpoint has no rules");
        let w = rows(&rs, &Node::Kind("Width".into()), "");
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].kind, "Width");
        assert!(w[0].attrs.starts_with("Min = "), "{}", w[0].attrs);
        assert_eq!(rows(&rs, &Node::Rule("Clearance".into()), "").len(), 1);
        assert_eq!(rows(&rs, &Node::Root, "annular").len(), 1);
    }

    #[test]
    fn table_sorting() {
        let mut rs = RuleSet::default();
        add_rule_of_kind(&mut rs, "Clearance").unwrap();
        let mut r = rows(&rs, &Node::Root, "");
        sort_rows(&mut r, SortCol::Name, true);
        assert!(r.windows(2).all(|w| w[0].name.to_lowercase() <= w[1].name.to_lowercase()));
        sort_rows(&mut r, SortCol::Name, false);
        assert!(r.windows(2).all(|w| w[0].name.to_lowercase() >= w[1].name.to_lowercase()));
        sort_rows(&mut r, SortCol::Category, true);
        assert!(r.windows(2).all(|w| w[0].category <= w[1].category));
        sort_rows(&mut r, SortCol::Priority, true);
        assert!(r.windows(2).all(|w| w[0].priority <= w[1].priority));
        // Stable: the two Clearance rules keep their order when sorted by type.
        sort_rows(&mut r, SortCol::Type, true);
        let c: Vec<&str> = r.iter().filter(|x| x.kind == "Clearance").map(|x| x.name.as_str()).collect();
        assert_eq!(c, ["Clearance", "Clearance 2"]);
    }

    #[test]
    fn priority_up_and_down_within_a_kind() {
        let mut rs = RuleSet::default();
        add_rule_of_kind(&mut rs, "Clearance").unwrap();
        add_rule_of_kind(&mut rs, "Clearance").unwrap();
        assert_eq!(
            named(&rs, "Clearance"),
            [("Clearance".to_string(), 1), ("Clearance 2".to_string(), 2), ("Clearance 3".to_string(), 3)]
        );
        move_priority(&mut rs, "Clearance 3", true).unwrap();
        assert_eq!(
            named(&rs, "Clearance").iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["Clearance", "Clearance 3", "Clearance 2"]
        );
        move_priority(&mut rs, "Clearance", false).unwrap();
        assert_eq!(
            named(&rs, "Clearance").iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["Clearance 3", "Clearance", "Clearance 2"]
        );
        assert!(move_priority(&mut rs, "Clearance 3", true).is_err());
        assert!(move_priority(&mut rs, "Clearance 2", false).is_err());
        set_priority(&mut rs, "Clearance 2", 1).unwrap();
        assert_eq!(
            named(&rs, "Clearance").iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["Clearance 2", "Clearance 3", "Clearance"]
        );
        // Other kinds are untouched.
        assert_eq!(rs.get("Width").unwrap().priority, 2);
    }

    #[test]
    fn priority_decides_which_rule_applies() {
        let mut rs = RuleSet::default();
        add_rule_of_kind(&mut rs, "Clearance").unwrap();
        rs.rules.iter_mut().find(|r| r.name == "Clearance 2").unwrap().scope = Scope::Query("InNetClass('HS')".into());
        rs.rules.iter_mut().find(|r| r.name == "Clearance 2").unwrap().kind = RuleKind::Clearance { min: Nm::from_mm(0.5) };
        let hs = ObjectProps {
            net_classes: vec!["HS".into()],
            ..Default::default()
        };
        // Same priority number would be decided by specificity; the default rule has priority 1 and wins.
        assert_eq!(rs.rule_for_pair("Clearance", &hs, &hs).unwrap().name, "Clearance");
        move_priority(&mut rs, "Clearance 2", true).unwrap();
        assert_eq!(rs.rule_for_pair("Clearance", &hs, &hs).unwrap().name, "Clearance 2");
        assert_eq!(rs.clearance(&hs, &hs), Nm::from_mm(0.5));
    }

    #[test]
    fn scopes_apply_and_round_trip() {
        let a = ObjectProps {
            net: Some("GND".into()),
            net_classes: vec!["Power".into()],
            layer: Some(Layer::Top),
            ..Default::default()
        };
        let q = |t: &str| Scope::Query(t.into());
        assert!(q("InNetClass('Power')").matches(&a));
        assert!(q("InNet('G*') And OnLayer('Top Layer')").matches(&a));
        assert!(!q("InNetClass('Power') And Not OnLayer('Top Layer')").matches(&a));
        assert!(q("InNet('VCC') Or (InNetClass('Power') And Not InNet('VCC'))").matches(&a));
        assert!(!q("InAnyDifferentialPair").matches(&a));
        assert!(!q("InNet(").matches(&a), "a broken query matches nothing");
        assert!(crate::model::query_check("InNet(").is_err());
        assert!(crate::model::query_check("Frobnicate('x')").is_err());
        assert!(crate::model::query_check("InNet('x') And IsVia").unwrap().contains("matches nothing"));
        for (kind, value) in [
            (ScopeKind::Net, "GND"),
            (ScopeKind::NetClass, "Power"),
            (ScopeKind::Layer, "Top Layer"),
            (ScopeKind::All, ""),
        ] {
            let s = make_scope(kind, value).unwrap();
            assert_eq!(scope_kind(&s), kind);
            assert_eq!(scope_value(&s), if kind == ScopeKind::All { String::new() } else { value.to_string() });
        }
        assert!(make_scope(ScopeKind::Layer, "Nope").is_err());
        let s = make_scope(ScopeKind::NetClass, "Power").unwrap();
        assert_eq!(scope_as_query(&s), "InNetClass('Power')");
        // A rule with a scope applies only to its objects.
        let mut rs = RuleSet::default();
        add_rule_of_kind(&mut rs, "Width").unwrap();
        let r = rs.rules.iter_mut().find(|r| r.name == "Width 2").unwrap();
        r.scope = s;
        r.priority = 1;
        r.kind = RuleKind::Width {
            min: Nm::from_mm(0.3),
            preferred: Nm::from_mm(0.3),
            max: Nm::from_mm(0.3),
        };
        assert_eq!(rs.rule_for("Width", &a).unwrap().name, "Width 2");
        assert_eq!(rs.rule_for("Width", &ObjectProps::default()).unwrap().name, "Width");
    }

    #[test]
    fn rename_duplicate_delete_keep_notes() {
        let mut rs = RuleSet::default();
        rs.note_mut("Width").comment = "narrow".into();
        let id = rs.rule_id("Width");
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| c.is_ascii_uppercase()));
        rs.rename("Width", "W_Power").unwrap();
        assert_eq!(rs.comment("W_Power"), "narrow");
        assert_eq!(rs.rule_id("W_Power"), id, "the id survives a rename");
        assert!(rs.rename("W_Power", "Clearance").is_err());
        assert!(rs.rename("W_Power", " ").is_err());
        let d = duplicate_rule(&mut rs, "W_Power").unwrap();
        assert_eq!(d, "W_Power 2");
        assert_eq!(rs.comment(&d), "narrow");
        assert_ne!(rs.rule_id(&d), id);
        delete_rule(&mut rs, "W_Power").unwrap();
        assert!(rs.get("W_Power").is_none() && !rs.notes.contains_key("W_Power"));
        assert!(delete_rule(&mut rs, "nothing").is_err());
    }

    #[test]
    fn every_category_has_its_own_icon() {
        assert_eq!(CATEGORY_ICONS.len(), CATEGORIES.len());
        for (i, a) in CATEGORY_ICONS.iter().enumerate() {
            assert_ne!(*a, Icon::Rules, "category {} has the document icon", CATEGORIES[i].0);
            assert!(CATEGORY_ICONS[..i].iter().all(|b| b != a), "{} repeats an icon", CATEGORIES[i].0);
        }
        assert_eq!(category_icon(category_index("Width")), Icon::RuleRouting);
        assert_eq!(category_icon(category_index("ImpedanceWidth")), Icon::RuleSignalIntegrity);
        assert_eq!(category_icon(99), Icon::Rules);
    }

    #[test]
    fn length_text() {
        assert_eq!(fmt_mm(Nm::from_mm(0.125)), "0.125 mm");
        assert_eq!(fmt_mm(Nm::from_mm(5.0)), "5 mm");
        assert_eq!(fmt_mm(Nm::from_mm(-0.025)), "-0.025 mm");
    }
}
