//! SolderMaskSliver: a web of solder mask between two openings that is narrower than the rule
//! (default 0.1 mm). Openings are the pad and via mask shapes of `board::maskpaste::mask_openings`.
//! Two openings that touch or overlap are one opening, so they are not reported. Warning: the
//! check is a fabrication limit, so it does not fail the batch of output checks.
//!
//! Kind name: "SolderMaskSliver" (the rule kind). The check runs when `opts.only` is empty or names
//! it, and when the set has no rule of that kind or at least one of them is enabled.

use super::{DrcOptions, Severity, Violation};
use crate::board::geom2d::{self, Shape};
use crate::board::maskpaste;
use crate::board::spatial::{BoardIndex, Entry, Obj, SLACK_NM};
use crate::model::*;
use crate::units::Nm;

/// Kind name of the sliver rule.
pub const KIND: &str = "SolderMaskSliver";

pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    if !(opts.only.is_empty() || opts.only.iter().any(|k| k == KIND)) || !enabled(pcb) {
        return out;
    }
    for bottom in [false, true] {
        let layer = if bottom { Layer::BottomSolder } else { Layer::TopSolder };
        let openings = maskpaste::mask_openings(pcb, bottom);
        let boxes: Vec<([f64; 2], [f64; 2])> = openings.iter().map(|(_, s)| bbox(s)).collect();
        // Broad phase: the openings in an index, grown by the largest sliver minimum of any of them
        // (a pair's minimum is the larger of its two, so no pair that `near` accepts is missed).
        let mins: Vec<Nm> = openings.iter().map(|(item, _)| maskpaste::sliver_min(pcb, &pcb.item_props(*item))).collect();
        let grow = mins.iter().map(|m| m.0 as f64).fold(0.0, f64::max) + SLACK_NM;
        let index = BoardIndex::new(
            boxes
                .iter()
                .enumerate()
                .map(|(k, &(min, max))| Entry {
                    obj: Obj::Key(k),
                    layer: None,
                    min,
                    max,
                })
                .collect(),
        );
        for i in 0..openings.len() {
            let (lo, hi) = (boxes[i].0, boxes[i].1);
            let mut hits: Vec<usize> = index
                .in_rect([lo[0] - grow, lo[1] - grow], [hi[0] + grow, hi[1] + grow])
                .iter()
                .filter_map(|e| match e.obj {
                    Obj::Key(j) if j > i => Some(j),
                    _ => None,
                })
                .collect();
            hits.sort_unstable();
            for j in hits {
                let (a, b) = (&openings[i], &openings[j]);
                let min = mins[i].max(mins[j]);
                if min <= Nm::ZERO || !near(boxes[i], boxes[j], min.0 as f64) {
                    continue;
                }
                let (gap, pa, _) = geom2d::distance(&a.1, &b.1);
                if gap > Nm::ZERO && gap < min {
                    out.push(Violation {
                        rule: KIND.into(),
                        severity: Severity::Warning,
                        message: format!(
                            "Solder mask sliver {:.3}mm < {:.3}mm between {} and {} ({})",
                            gap.mm(),
                            min.mm(),
                            label(pcb, a.0),
                            label(pcb, b.0),
                            if bottom { "bottom" } else { "top" }
                        ),
                        items: vec![a.0, b.0],
                        at: pa,
                        layer: Some(layer),
                    });
                }
            }
        }
    }
    out
}

/// The kind runs when the set has no rule of it or one of its rules is enabled.
fn enabled(pcb: &Pcb) -> bool {
    let mut any = false;
    for r in pcb.rules.rules.iter().filter(|r| r.kind.kind_name() == KIND) {
        if r.enabled {
            return true;
        }
        any = true;
    }
    !any
}

/// Bounding box (min, max) of a shape in nanometres.
fn bbox(s: &Shape) -> ([f64; 2], [f64; 2]) {
    let mut min = [f64::MAX; 2];
    let mut max = [f64::MIN; 2];
    for p in s {
        for q in &p.outer {
            for k in 0..2 {
                min[k] = min[k].min(q[k].0 as f64);
                max[k] = max[k].max(q[k].0 as f64);
            }
        }
    }
    (min, max)
}

/// Whether two boxes come within `gap` of each other on both axes.
fn near(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2]), gap: f64) -> bool {
    (0..2).all(|k| a.0[k] - gap <= b.1[k] && b.0[k] - gap <= a.1[k])
}

/// Short name of an opening for messages: "pad 1 of U1" or "via 3".
fn label(pcb: &Pcb, item: BoardItem) -> String {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else { return "pad".into() };
            let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(String::new(), |p| p.number.clone());
            format!("pad {number} of {}", f.designator)
        }
        BoardItem::Via(i) => format!("via {i}"),
        _ => "object".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, RuleKind, Scope};
    use crate::model::{FootprintDef, PadDef, PadLayers, PadShape};
    use crate::units::Nm;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Two 1 mm SMD pads on the top side, centres `dx` apart, with the default 0.05 mm mask
    /// expansion (so the mask web is `dx - 1.1` mm).
    fn two_pads(dx: f64) -> Pcb {
        let mut pcb = Pcb {
            board_w: mm(20.0),
            board_h: mm(20.0),
            ..Pcb::default()
        };
        let pad = |x: f64| PadDef {
            number: "1".into(),
            pos: [mm(x), Nm::ZERO],
            size: [mm(1.0), mm(1.0)],
            shape: PadShape::Rect,
            layers: PadLayers::Top,
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "PAIR".into(),
            description: String::new(),
            prefix: "X".into(),
            pads: vec![pad(0.0), pad(dx)],
            graphics: vec![],
            courtyard: [[Nm::ZERO, Nm::ZERO], [Nm::ZERO, Nm::ZERO]],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("PAIR".into(), def);
        pcb.footprints.push(crate::model::Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "PAIR".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [mm(10.0), mm(10.0)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    fn only() -> DrcOptions {
        DrcOptions {
            only: vec![KIND.into()],
            max: 0,
        }
    }

    #[test]
    fn narrow_mask_web_between_pads_is_a_sliver() {
        // Mask web 1.15 - 1.1 = 0.05 mm: under the 0.1 mm default.
        let v = check(&two_pads(1.15), &only());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, KIND);
        assert_eq!(v[0].layer, Some(Layer::TopSolder));
        assert!(v[0].message.contains("0.050mm < 0.100mm"), "{}", v[0].message);
    }

    #[test]
    fn wide_web_and_touching_openings_are_not_reported() {
        // 1.3 mm pitch: web 0.2 mm, fine.
        assert!(check(&two_pads(1.3), &only()).is_empty());
        // Openings that overlap (pitch 1.0 mm: the openings merge) are one opening, not a sliver.
        assert!(check(&two_pads(1.0), &only()).is_empty());
    }

    #[test]
    fn the_rule_sets_the_minimum_and_disabling_it_turns_the_check_off() {
        let mut pcb = two_pads(1.3);
        // A 0.3 mm rule makes the 0.2 mm web a sliver.
        pcb.rules
            .add(Rule {
                name: "Sliver".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::SolderMaskSliver { min: mm(0.3) },
            })
            .unwrap();
        assert_eq!(check(&pcb, &only()).len(), 1);
        pcb.rules.set_enabled("Sliver", false).unwrap();
        // Disabled: no enabled rule of the kind, so the check does not run at all.
        assert!(check(&pcb, &only()).is_empty());
    }

    #[test]
    fn other_kinds_do_not_run_the_sliver_check() {
        let pcb = two_pads(1.15);
        let v = check(
            &pcb,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        );
        assert!(v.is_empty());
    }
}
