//! DRC checks for HDI vias: ViaSpan (a via's span must be a drill pair of the stackup, and a
//! back-drilled via needs a pair that allows it) and Microvia (laser microvias: hole range,
//! aspect ratio of barrel over hole, and stacking when the rule forbids it).

use super::{DrcOptions, Severity, Violation};
use crate::board::hdi;
use crate::model::{BoardItem, Layer, Pcb};
use crate::units::Pt;

pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    if wanted(opts, "ViaSpan") {
        check_spans(pcb, &mut out);
    }
    if wanted(opts, "Microvia") {
        check_microvias(pcb, &mut out);
    }
    out
}

fn wanted(opts: &DrcOptions, kind: &str) -> bool {
    opts.only.is_empty() || opts.only.iter().any(|k| k == kind)
}

fn violation(rule: &str, message: String, i: usize, at: Pt) -> Violation {
    Violation {
        rule: rule.into(),
        severity: Severity::Error,
        message,
        items: vec![BoardItem::Via(i)],
        at,
        layer: None,
    }
}

fn span_text(from: Layer, to: Layer) -> String {
    format!("{}-{}", from.name(), to.name())
}

/// Every via's span is a drill pair of the stackup; a back-drilled via's pair allows back-drilling.
fn check_spans(pcb: &Pcb, out: &mut Vec<Violation>) {
    let stack = &pcb.stackup;
    for (i, v) in pcb.vias.iter().enumerate() {
        let at = v.pos;
        if stack.copper_index(v.from).is_none() || stack.copper_index(v.to).is_none() {
            out.push(violation(
                "ViaSpan",
                format!("Via span {} is not on the stackup's copper layers", span_text(v.from, v.to)),
                i,
                at,
            ));
            continue;
        }
        match hdi::pair_of(stack, v) {
            None => out.push(violation(
                "ViaSpan",
                format!("Via span {} is not a drill pair of the stackup", span_text(v.from, v.to)),
                i,
                at,
            )),
            Some(d) if v.backdrill.is_some() && !d.backdrill => out.push(violation(
                "ViaSpan",
                format!("Via span {} does not allow back-drilling", span_text(v.from, v.to)),
                i,
                at,
            )),
            Some(_) => {}
        }
    }
}

/// Laser microvias: hole inside the laser range, barrel over hole within the aspect limit, and no
/// stacking (overlapping microvias at one spot) unless the rule allows it.
fn check_microvias(pcb: &Pcb, out: &mut Vec<Violation>) {
    let stack = &pcb.stackup;
    // The vias at each position, in order, for the stacked check (only vias at one place can stack).
    let mut at_pos: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for (j, w) in pcb.vias.iter().enumerate() {
        at_pos.entry((w.pos[0].0, w.pos[1].0)).or_default().push(j);
    }
    for (i, v) in pcb.vias.iter().enumerate() {
        if !hdi::is_microvia(stack, v) {
            continue;
        }
        let props = pcb.item_props(BoardItem::Via(i));
        let (max_aspect, lo, hi, stacked_ok) = pcb.rules.microvia(&props);
        let at = v.pos;
        if v.hole < lo || v.hole > hi {
            out.push(violation(
                "Microvia",
                format!(
                    "Laser hole {:.3}mm outside {:.3}-{:.3}mm (via {})",
                    v.hole.mm64(),
                    lo.mm64(),
                    hi.mm64(),
                    span_text(v.from, v.to)
                ),
                i,
                at,
            ));
        }
        let aspect = hdi::aspect_ratio(stack, v);
        if aspect > max_aspect as f64 {
            out.push(violation(
                "Microvia",
                format!(
                    "Microvia aspect ratio {aspect:.2} > {max_aspect:.2} (barrel {:.3}mm over hole {:.3}mm)",
                    hdi::span_thickness(stack, v.from, v.to).mm64(),
                    v.hole.mm64()
                ),
                i,
                at,
            ));
        }
        // Reported once per stack: on the later via of an overlapping pair.
        let stacked = at_pos.get(&(v.pos[0].0, v.pos[1].0)).is_some_and(|js| {
            js.iter().any(|&j| {
                let w = &pcb.vias[j];
                j < i && hdi::is_microvia(stack, w) && overlaps(pcb, v, w)
            })
        });
        if stacked && !stacked_ok {
            out.push(violation(
                "Microvia",
                format!("Stacked microvias at {:.3},{:.3}mm", v.pos[0].mm64(), v.pos[1].mm64()),
                i,
                at,
            ));
        }
    }
}

/// Whether two vias' spans share a copper layer.
fn overlaps(pcb: &Pcb, a: &crate::model::Via, b: &crate::model::Via) -> bool {
    let cu = pcb.stackup.copper_layers();
    a.layers(&pcb.stackup).iter().any(|l| cu.contains(l) && b.on_layer(*l, &pcb.stackup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BackDrill, DrillPair, Stackup, Via};
    use crate::units::Nm;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pair(from: Layer, to: Layer, laser: bool) -> DrillPair {
        DrillPair {
            from,
            to,
            laser,
            backdrill: false,
        }
    }

    /// A four-layer board with the given drill pairs; the dielectric between Top and Mid-Layer 1 is
    /// `diel_mm` thick when given (the other layers keep the default thickness).
    fn board(pairs: Vec<DrillPair>, diel_mm: Option<f64>) -> Pcb {
        let mut p = Pcb::default();
        p.stackup = Stackup::with_copper_layers(4);
        p.stackup.drill_pairs = pairs;
        if let Some(d) = diel_mm {
            let row = p.stackup.layers.iter_mut().find(|r| r.name == "Dielectric 1").unwrap();
            row.thickness = mm(d);
        }
        p
    }

    fn via(from: Layer, to: Layer, hole: f64) -> Via {
        Via {
            pos: [mm(10.0), mm(10.0)],
            dia: mm(hole + 0.2),
            hole: mm(hole),
            from,
            to,
            ..Default::default()
        }
    }

    fn run(p: &Pcb) -> Vec<Violation> {
        check(p, &DrcOptions::default())
    }

    #[test]
    fn a_span_must_be_a_defined_drill_pair() {
        // A buried via Mid1-Mid2 with no such pair is an error; with the pair it is legal.
        let mut p = board(vec![], None);
        p.vias.push(via(Layer::Mid(1), Layer::Mid(2), 0.3));
        let v = run(&p);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, "ViaSpan");
        assert!(v[0].message.contains("Mid-Layer 1-Mid-Layer 2"), "{}", v[0].message);

        let mut q = board(vec![pair(Layer::Top, Layer::Bottom, false), pair(Layer::Mid(1), Layer::Mid(2), false)], None);
        q.vias.push(via(Layer::Mid(2), Layer::Mid(1), 0.3));
        assert!(run(&q).is_empty(), "the pair in either order");
    }

    #[test]
    fn a_back_drilled_via_needs_a_pair_that_allows_it() {
        let mut p = board(vec![pair(Layer::Top, Layer::Bottom, false)], None);
        let mut v = via(Layer::Top, Layer::Bottom, 0.3);
        v.backdrill = Some(BackDrill {
            from_top: false,
            keep_layer: Layer::Mid(1),
            dia: mm(0.4),
        });
        p.vias.push(v);
        assert_eq!(run(&p).iter().filter(|x| x.rule == "ViaSpan").count(), 1);
        p.stackup.drill_pairs[0].backdrill = true;
        assert!(run(&p).is_empty());
    }

    #[test]
    fn laser_hole_must_be_in_the_laser_range_and_aspect_ratio_within_the_limit() {
        // Dielectric 0.08 mm + two 35 um coppers = 0.15 mm barrel: a 0.15 mm laser hole has aspect 1.0.
        let mut p = board(vec![pair(Layer::Top, Layer::Mid(1), true)], Some(0.08));
        p.vias.push(via(Layer::Top, Layer::Mid(1), 0.15));
        assert!(run(&p).is_empty(), "{:?}", run(&p));

        // A 0.2 mm hole is outside the laser range (and its aspect is below 1).
        let mut q = p.clone();
        q.vias[0].hole = mm(0.2);
        let v = run(&q);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.starts_with("Laser hole"), "{}", v[0].message);

        // Default dielectric (0.47 mm): a 0.1 mm microvia has aspect ~5.4, above 1.0.
        let mut r = board(vec![pair(Layer::Top, Layer::Mid(1), true)], None);
        r.vias.push(via(Layer::Top, Layer::Mid(1), 0.1));
        let v = run(&r);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.starts_with("Microvia aspect ratio"), "{}", v[0].message);
    }

    #[test]
    fn stacked_microvias_need_the_rule_to_allow_them() {
        let pairs = vec![pair(Layer::Top, Layer::Mid(1), true), pair(Layer::Mid(1), Layer::Mid(2), true)];
        let mut p = board(pairs, Some(0.08));
        let row = p.stackup.layers.iter_mut().find(|r| r.name == "Dielectric 2").unwrap();
        row.thickness = mm(0.08);
        p.vias.push(via(Layer::Top, Layer::Mid(1), 0.15));
        p.vias.push(via(Layer::Mid(1), Layer::Mid(2), 0.15));
        let v = run(&p);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.starts_with("Stacked microvias"), "{}", v[0].message);
        // The rule allows stacking: no error.
        for r in &mut p.rules.rules {
            if let crate::model::RuleKind::Microvia { stacked_allowed, .. } = &mut r.kind {
                *stacked_allowed = true;
            }
        }
        assert!(run(&p).is_empty());
    }

    #[test]
    fn only_filters_by_rule_name() {
        let mut p = board(vec![], None);
        p.vias.push(via(Layer::Mid(1), Layer::Mid(2), 0.3));
        let opts = DrcOptions {
            only: vec!["Microvia".into()],
            max: 0,
        };
        assert!(check(&p, &opts).is_empty());
    }
}
