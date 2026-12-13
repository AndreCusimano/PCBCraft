//! Clearance matrix between net classes. A `RuleKind::ClassClearance` rule lists pairs of
//! class names with a minimum gap: `("HV", "*", 0.5 mm)` asks for 0.5 mm between any object of class
//! HV and any object at all. A pair is symmetric, and "*" matches every class (and an object with no
//! net). The Clearance check (`drc::clearance`) and the plane check (`drc::planes`) take the matrix
//! value when it is larger than the scoped Clearance rule; the matrix itself raises no violation.
//!
//! When several pairs match a pair of objects, the largest value wins.

use crate::model::rules::{ObjectProps, RuleKind, RuleSet};
use crate::units::Nm;

/// Does one pattern of a pair match the class of one object? "*" matches anything, a name matches
/// only that class (an object with no class matches only "*").
fn side_matches(pattern: &str, class: Option<&str>) -> bool {
    pattern == "*" || class == Some(pattern)
}

/// The largest matrix value of the enabled `ClassClearance` rules for two classes (`None` = the
/// object has no net class), or `None` when no pair matches. Symmetric in `a` and `b`.
pub fn pair_value(rules: &RuleSet, a: Option<&str>, b: Option<&str>) -> Option<Nm> {
    rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match &r.kind {
            RuleKind::ClassClearance { pairs } => Some(pairs),
            _ => None,
        })
        .flatten()
        .filter(|(pa, pb, _)| (side_matches(pa, a) && side_matches(pb, b)) || (side_matches(pa, b) && side_matches(pb, a)))
        .map(|(_, _, v)| *v)
        .max()
}

/// The matrix value for two objects, zero when no pair matches (so it can be `max`ed with a rule).
pub fn class_clearance(rules: &RuleSet, a: &ObjectProps, b: &ObjectProps) -> Nm {
    // Every pair of the two objects' net classes counts; the largest value wins.
    let classes = |o: &ObjectProps| -> Vec<Option<String>> {
        if o.net_classes.is_empty() {
            vec![None]
        } else {
            o.net_classes.iter().cloned().map(Some).collect()
        }
    };
    let (ca, cb) = (classes(a), classes(b));
    ca.iter()
        .flat_map(|x| cb.iter().map(move |y| pair_value(rules, x.as_deref(), y.as_deref())))
        .flatten()
        .max()
        .unwrap_or(Nm::ZERO)
}

/// The largest value of any enabled matrix pair.
pub fn max_value(rules: &RuleSet) -> Nm {
    rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match &r.kind {
            RuleKind::ClassClearance { pairs } => pairs.iter().map(|(_, _, v)| *v).max(),
            _ => None,
        })
        .max()
        .unwrap_or(Nm::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{clearance, DrcOptions, Severity};
    use crate::model::rules::{Rule, Scope};
    use crate::model::{Layer, Pcb, Track};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn matrix(pairs: Vec<(&str, &str, f64)>) -> RuleSet {
        let mut rs = RuleSet::default_set();
        let pairs = pairs.into_iter().map(|(a, b, v)| (a.to_string(), b.to_string(), mm(v))).collect();
        rs.add(Rule {
            name: "Class matrix".into(),
            enabled: true,
            priority: 1,
            scope: Scope::All,
            scope2: Scope::All,
            kind: RuleKind::ClassClearance { pairs },
        })
        .unwrap();
        rs
    }

    fn props(class: Option<&str>) -> ObjectProps {
        ObjectProps {
            net_classes: class.map(|c| vec![c.to_string()]).unwrap_or_default(),
            ..Default::default()
        }
    }

    #[test]
    fn pairs_are_symmetric_and_wildcards_match_any_class() {
        let rs = matrix(vec![("HV", "*", 0.5), ("RF", "Power", 0.4)]);
        assert_eq!(pair_value(&rs, Some("HV"), Some("Signal")), Some(mm(0.5)));
        assert_eq!(pair_value(&rs, Some("Signal"), Some("HV")), Some(mm(0.5)));
        assert_eq!(pair_value(&rs, Some("HV"), Some("HV")), Some(mm(0.5)));
        assert_eq!(pair_value(&rs, Some("HV"), None), Some(mm(0.5)));
        assert_eq!(pair_value(&rs, Some("Power"), Some("RF")), Some(mm(0.4)));
        assert_eq!(pair_value(&rs, Some("Signal"), Some("Power")), None);
        // A named class does not match an object with no class.
        assert_eq!(pair_value(&rs, Some("RF"), None), None);
    }

    #[test]
    fn largest_matching_value_wins_and_disabled_rules_are_ignored() {
        let mut rs = matrix(vec![("HV", "*", 0.5), ("HV", "Signal", 0.8)]);
        assert_eq!(pair_value(&rs, Some("Signal"), Some("HV")), Some(mm(0.8)));
        rs.set_enabled("Class matrix", false).unwrap();
        assert_eq!(pair_value(&rs, Some("Signal"), Some("HV")), None);
        assert_eq!(max_value(&rs), Nm::ZERO);
    }

    #[test]
    fn class_clearance_is_zero_without_a_match() {
        let rs = matrix(vec![("HV", "*", 0.5)]);
        assert_eq!(class_clearance(&rs, &props(Some("Signal")), &props(Some("Signal"))), Nm::ZERO);
        assert_eq!(class_clearance(&rs, &props(Some("HV")), &props(Some("Signal"))), mm(0.5));
        assert_eq!(max_value(&rs), mm(0.5));
    }

    /// Two tracks on Top, `gap` apart edge to edge (both 0.25 mm wide). The first is on net HVNET of
    /// class `a_class`, the second on SIGNAL of class `b_class`.
    fn two_tracks(gap: f64, a_class: &str, b_class: &str) -> Pcb {
        let mut p = Pcb::default();
        let a = p.add_net("HVNET", a_class);
        let b = p.add_net("SIGNAL", b_class);
        let y = 0.25 + gap;
        let seg = |y: f64| vec![[mm(0.0), mm(y)], [mm(10.0), mm(y)]];
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: seg(0.0),
            net: a,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: seg(y),
            net: b,
        });
        p
    }

    #[test]
    fn matrix_clearance_between_hv_and_any_is_flagged_at_0_3_mm_and_not_at_1_mm() {
        // The default clearance is 0.2 mm: a 0.3 mm gap passes until the matrix asks for 0.5 mm.
        let opts = DrcOptions {
            only: vec!["Clearance".into()],
            max: 0,
        };
        let plain = two_tracks(0.3, "HV", "Signal");
        assert!(clearance::check(&plain, &opts).is_empty());

        let mut with_matrix = two_tracks(0.3, "HV", "Signal");
        with_matrix.rules = matrix(vec![("HV", "*", 0.5)]);
        let v = clearance::check(&with_matrix, &opts);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, "Clearance");
        assert_eq!(v[0].severity, Severity::Error);
        assert!(v[0].message.contains("0.500mm"), "{}", v[0].message);

        // A 1 mm gap is clear of the 0.5 mm matrix value.
        let mut far = two_tracks(1.0, "HV", "Signal");
        far.rules = matrix(vec![("HV", "*", 0.5)]);
        assert!(clearance::check(&far, &opts).is_empty());

        // The matrix does not touch pairs of other classes.
        let mut other = two_tracks(0.3, "Signal", "Signal");
        other.rules = matrix(vec![("HV", "*", 0.5)]);
        assert!(clearance::check(&other, &opts).is_empty());
    }
}
