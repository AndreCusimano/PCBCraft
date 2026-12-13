//! HDI vias: which copper layers a via reaches, the drill pair a layer change takes, and the
//! size and aspect ratio of laser microvias. A via's span is `Via.from`..`Via.to`; it is on the
//! copper layers between them (`Via::layers`). Spans must be drill pairs of the stackup
//! (`Stackup::drill_pairs_or_default`, Top-Bottom when none are defined).

use crate::model::{DrillPair, Layer, ObjectProps, Pcb, StackKind, Stackup, Via};
use crate::units::Nm;

/// Whether the via reaches `layer`: a copper layer inside its span, or a solder-mask layer on a side
/// where the span ends (the mask is open over the via there). A stackup without copper keeps every
/// via on every layer.
pub fn via_on(pcb: &Pcb, v: &Via, layer: Layer) -> bool {
    let stack = &pcb.stackup;
    if stack.copper_layers().is_empty() {
        return true;
    }
    match layer {
        Layer::TopSolder => v.on_layer(Layer::Top, stack),
        Layer::BottomSolder => v.on_layer(Layer::Bottom, stack),
        l if l.is_copper() => v.on_layer(l, stack),
        _ => false,
    }
}

/// Copper index range (top = 0) of a drill pair, None when one of its layers is not copper here.
fn pair_range(stack: &Stackup, d: &DrillPair) -> Option<(usize, usize)> {
    let a = stack.copper_index(d.from)?;
    let b = stack.copper_index(d.to)?;
    Some((a.min(b), a.max(b)))
}

/// The drill pair a via between copper layers `a` and `b` takes: the defined pair that covers both
/// layers with the fewest copper layers; a laser pair wins a tie. None when no defined pair covers
/// them (a through hole is the only way then, if it is defined).
pub fn choose_span(stack: &Stackup, a: Layer, b: Layer) -> Option<DrillPair> {
    let (ia, ib) = (stack.copper_index(a)?, stack.copper_index(b)?);
    let (lo, hi) = (ia.min(ib), ia.max(ib));
    stack
        .drill_pairs_or_default()
        .into_iter()
        .filter_map(|d| {
            let (plo, phi) = pair_range(stack, &d)?;
            (plo <= lo && hi <= phi).then_some(((phi - plo, !d.laser), d))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, d)| d)
}

/// The span (from, to) a via between `a` and `b` gets when placed for a layer change: the chosen
/// drill pair, or the through span (first to last copper layer) when no defined pair covers both.
pub fn span_for(stack: &Stackup, a: Layer, b: Layer) -> (Layer, Layer) {
    match choose_span(stack, a, b) {
        Some(d) => (d.from, d.to),
        None => through_span(stack),
    }
}

/// The through-hole span: the first to the last copper layer (Top-Bottom on a standard board).
pub fn through_span(stack: &Stackup) -> (Layer, Layer) {
    let cu = stack.copper_layers();
    match (cu.first(), cu.last()) {
        (Some(&a), Some(&b)) => (a, b),
        _ => (Layer::Top, Layer::Bottom),
    }
}

/// Whether `from`..`to` (either order) is one of the stackup's drill pairs.
pub fn is_defined_span(stack: &Stackup, from: Layer, to: Layer) -> bool {
    stack
        .drill_pairs_or_default()
        .iter()
        .any(|d| (d.from == from && d.to == to) || (d.from == to && d.to == from))
}

/// The drill pair of a via's span, when the span is one of the stackup's pairs.
pub fn pair_of(stack: &Stackup, v: &Via) -> Option<DrillPair> {
    stack
        .drill_pairs_or_default()
        .into_iter()
        .find(|d| (d.from == v.from && d.to == v.to) || (d.from == v.to && d.to == v.from))
}

/// Whether the via is a laser microvia: its span is a laser drill pair.
pub fn is_microvia(stack: &Stackup, v: &Via) -> bool {
    pair_of(stack, v).is_some_and(|d| d.laser)
}

/// Thickness of the stackup from copper layer `from` to copper layer `to`, both included (copper
/// and dielectric rows between them). Zero when a layer is missing.
pub fn span_thickness(stack: &Stackup, from: Layer, to: Layer) -> Nm {
    let row = |l: Layer| stack.layers.iter().position(|r| r.kind == StackKind::Copper && r.layer == Some(l));
    let (Some(a), Some(b)) = (row(from), row(to)) else { return Nm::ZERO };
    let (a, b) = (a.min(b), a.max(b));
    stack.layers[a..=b].iter().fold(Nm::ZERO, |sum, r| sum + r.thickness)
}

/// Barrel length over hole diameter of a via (its span thickness over its hole). Infinite for a
/// via without a hole.
pub fn aspect_ratio(stack: &Stackup, v: &Via) -> f64 {
    if v.hole.0 <= 0 {
        return f64::INFINITY;
    }
    span_thickness(stack, v.from, v.to).mm64() / v.hole.mm64()
}

/// Drill size of a laser microvia: the largest laser hole of the Microvia rule, with a copper ring
/// of 0.1 mm around it (dia, hole).
pub fn laser_size(pcb: &Pcb) -> (Nm, Nm) {
    let (_, _, max_hole, _) = pcb.rules.microvia(&ObjectProps::default());
    (Nm(max_hole.0 + Nm::from_mm(0.2).0), max_hole)
}

/// Size (dia, hole) of a via of span `span` when routing places it: laser size for a laser pair,
/// otherwise the given through size.
pub fn size_for_span(pcb: &Pcb, span: Option<&DrillPair>, dia: Nm, hole: Nm) -> (Nm, Nm) {
    match span {
        Some(d) if d.laser => laser_size(pcb),
        _ => (dia, hole),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack4() -> Stackup {
        Stackup::with_copper_layers(4)
    }

    fn pair(from: Layer, to: Layer, laser: bool) -> DrillPair {
        DrillPair {
            from,
            to,
            laser,
            backdrill: false,
        }
    }

    #[test]
    fn default_stack_spans_are_through_only() {
        let s = stack4();
        assert_eq!(
            choose_span(&s, Layer::Top, Layer::Mid(1)).map(|d| (d.from, d.to)),
            Some((Layer::Top, Layer::Bottom))
        );
        assert!(is_defined_span(&s, Layer::Top, Layer::Bottom));
        assert!(!is_defined_span(&s, Layer::Top, Layer::Mid(1)));
    }

    #[test]
    fn smallest_pair_covering_both_layers_wins_and_laser_breaks_ties() {
        let mut s = stack4();
        s.drill_pairs = vec![
            pair(Layer::Top, Layer::Bottom, false),
            pair(Layer::Top, Layer::Mid(1), false),
            pair(Layer::Top, Layer::Mid(1), true),
        ];
        let d = choose_span(&s, Layer::Top, Layer::Mid(1)).unwrap();
        assert_eq!((d.from, d.to, d.laser), (Layer::Top, Layer::Mid(1), true));
        // Mid1 to Bottom is only covered by the through pair.
        assert_eq!(choose_span(&s, Layer::Mid(1), Layer::Bottom).map(|d| d.laser), Some(false));
        // Mid1..Mid2 is covered only by the through pair here.
        assert_eq!(
            choose_span(&s, Layer::Mid(1), Layer::Mid(2)).map(|d| (d.from, d.to)),
            Some((Layer::Top, Layer::Bottom))
        );
    }

    #[test]
    fn span_for_falls_back_to_through() {
        let mut s = stack4();
        s.drill_pairs = vec![pair(Layer::Mid(1), Layer::Mid(2), false)];
        assert_eq!(span_for(&s, Layer::Top, Layer::Mid(1)), (Layer::Top, Layer::Bottom));
        assert_eq!(span_for(&s, Layer::Mid(1), Layer::Mid(2)), (Layer::Mid(1), Layer::Mid(2)));
    }

    #[test]
    fn via_reaches_only_its_span_and_the_open_mask_side() {
        let mut pcb = Pcb::default();
        pcb.stackup = stack4();
        let v = Via {
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Default::default()
        };
        assert!(via_on(&pcb, &v, Layer::Top));
        assert!(via_on(&pcb, &v, Layer::Mid(1)));
        assert!(!via_on(&pcb, &v, Layer::Bottom));
        assert!(via_on(&pcb, &v, Layer::TopSolder));
        assert!(!via_on(&pcb, &v, Layer::BottomSolder));
        let buried = Via {
            from: Layer::Mid(1),
            to: Layer::Mid(2),
            ..Default::default()
        };
        assert!(!via_on(&pcb, &buried, Layer::Top) && !via_on(&pcb, &buried, Layer::TopSolder));
    }

    #[test]
    fn span_thickness_includes_the_dielectric_between() {
        let s = stack4();
        let copper = |l: Layer| s.layers.iter().find(|r| r.layer == Some(l)).unwrap().thickness;
        let diel = s.layers.iter().find(|r| r.name == "Dielectric 1").unwrap().thickness;
        assert_eq!(span_thickness(&s, Layer::Top, Layer::Mid(1)), copper(Layer::Top) + diel + copper(Layer::Mid(1)));
    }
}
