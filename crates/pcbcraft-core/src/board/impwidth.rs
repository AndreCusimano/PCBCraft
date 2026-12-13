//! Track widths from the stack-up's impedance profiles. A profile applies to a net when
//! its `applies_to` names the net's class or a differential pair the net belongs to. The layer's width
//! of that profile is the track width there (solved for the target when the layer's width is 0), and
//! for a differential profile the pair gap. The router (`route::request_for`, the interactive tool, the
//! path finder) and the DRC `ImpedanceWidth` check read these values; the Width rule stays the fallback.

use crate::board::impedance;
use crate::model::{ImpedanceKind, ImpedanceLayer, ImpedanceProfile, Layer, NetId, Pcb};
use crate::units::Nm;

/// Whether a profile's `applies_to` list names the net class `class` or one of the pairs `pairs`.
pub fn applies_to_net(applies: &[String], class: &str, pairs: &[&str]) -> bool {
    applies.iter().any(|n| n == class || pairs.contains(&n.as_str()))
}

/// Names of the differential pairs that contain net `net`.
pub fn pair_names(pcb: &Pcb, net: NetId) -> Vec<&str> {
    pcb.diff_pairs
        .iter()
        .filter(|d| d.positive == net || d.negative == net)
        .map(|d| d.name.as_str())
        .collect()
}

/// The first profile of the stack-up (in its order) that applies to `net` and has `layer` enabled,
/// with its geometry on that layer.
pub fn profile_on(pcb: &Pcb, net: NetId, layer: Layer) -> Option<(&ImpedanceProfile, &ImpedanceLayer)> {
    let n = pcb.net(net)?;
    let pairs = pair_names(pcb, net);
    pcb.stackup
        .impedance
        .iter()
        .filter(|p| applies_to_net(&p.applies_to, &n.class, &pairs))
        .find_map(|p| p.layers.iter().find(|g| g.enabled && g.layer == layer).map(|g| (p, g)))
}

/// Track width and pair gap (differential profiles only) of `net` on `layer` from its profile. The
/// width is the layer's configured width, or the width that meets the profile target when that is 0.
/// None when no profile applies to the net on that layer, or no width reaches the target.
pub fn width_for(pcb: &Pcb, net: NetId, layer: Layer) -> Option<(Nm, Option<Nm>)> {
    let (p, g) = profile_on(pcb, net, layer)?;
    let width = if g.width > Nm::ZERO {
        g.width
    } else {
        impedance::solve_width(&pcb.stackup, p.kind, g, p.target_ohm as f64)?
    };
    let diff = matches!(p.kind, ImpedanceKind::Differential | ImpedanceKind::CoplanarDifferential);
    Some((width, diff.then_some(g.gap)))
}

/// The width `net` takes on `layer`: its profile's width there, else `fallback`.
pub fn width_on(pcb: &Pcb, net: NetId, layer: Layer, fallback: Nm) -> Nm {
    width_for(pcb, net, layer).map_or(fallback, |(w, _)| w)
}

/// The width of each layer of `layers` for `net` (see `width_on`).
pub fn layer_widths(pcb: &Pcb, net: NetId, layers: &[Layer], fallback: Nm) -> Vec<Nm> {
    layers.iter().map(|&l| width_on(pcb, net, l, fallback)).collect()
}

/// A net with what the profiles match on: its name, its class and the differential pairs it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct NetTag {
    pub id: NetId,
    pub name: String,
    pub class: String,
    pub pairs: Vec<String>,
}

/// The tags of every net of `pcb`, in net order.
pub fn net_tags(pcb: &Pcb) -> Vec<NetTag> {
    pcb.nets
        .iter()
        .map(|n| NetTag {
            id: n.id,
            name: n.name.clone(),
            class: n.class.clone(),
            pairs: pair_names(pcb, n.id).into_iter().map(str::to_string).collect(),
        })
        .collect()
}

/// The nets a profile applies to (its `applies_to` matches their class or a pair of theirs).
pub fn affected_nets(tags: &[NetTag], applies: &[String]) -> Vec<NetId> {
    tags.iter()
        .filter(|t| {
            let pairs: Vec<&str> = t.pairs.iter().map(String::as_str).collect();
            applies_to_net(applies, &t.class, &pairs)
        })
        .map(|t| t.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::{DiffPair, Stackup, Track};
    use crate::route::request_for;
    use crate::units::Pt;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    /// A 4-layer board with a 50 ohm single-ended profile (solved widths) applied to net class "RF".
    /// Nets: RF_OUT (class RF), LOGIC (class Default).
    fn board() -> (Pcb, NetId, NetId) {
        let mut p = Pcb::default();
        p.stackup = Stackup::with_copper_layers(4);
        let layers = p
            .stackup
            .copper_layers()
            .into_iter()
            .map(|layer| {
                let (ref_above, ref_below) = impedance::default_refs(&p.stackup, layer);
                ImpedanceLayer {
                    layer,
                    enabled: true,
                    width: Nm::ZERO,
                    gap: Nm::ZERO,
                    coplanar_gap: Nm::ZERO,
                    ref_above,
                    ref_below,
                }
            })
            .collect();
        p.stackup.impedance.push(ImpedanceProfile {
            name: "50R SE".into(),
            kind: ImpedanceKind::Single,
            target_ohm: 50.0,
            tolerance_pct: 10.0,
            layers,
            applies_to: vec!["RF".into()],
        });
        let rf = p.add_net("RF_OUT", "RF");
        let logic = p.add_net("LOGIC", "Default");
        (p, rf, logic)
    }

    fn rf_width(p: &Pcb, net: NetId, layer: Layer) -> Nm {
        width_for(p, net, layer).expect("RF has a profile on this layer").0
    }

    #[test]
    fn width_for_gives_the_solved_width_per_layer() {
        let (p, rf, _) = board();
        let top = rf_width(&p, rf, Layer::Top);
        let mid = rf_width(&p, rf, Layer::Mid(1));
        assert_ne!(top, mid, "microstrip on Top and stripline on Mid1 need different widths");
        // The solved width meets the target: 50 ohm within half an ohm.
        for (layer, w) in [(Layer::Top, top), (Layer::Mid(1), mid)] {
            let g = p.stackup.impedance[0].layers.iter().find(|g| g.layer == layer).unwrap();
            let geom = ImpedanceLayer { width: w, ..g.clone() };
            let z0 = impedance::calc(&p.stackup, ImpedanceKind::Single, &geom).unwrap().z0;
            assert!((z0 - 50.0).abs() < 0.5, "{layer:?}: {z0} ohm at {} mm", w.mm64());
        }
        assert_eq!(width_for(&p, rf, Layer::Top).unwrap().1, None, "single-ended has no gap");
    }

    #[test]
    fn configured_width_wins_over_the_solved_one() {
        let (mut p, rf, _) = board();
        let solved = rf_width(&p, rf, Layer::Top);
        p.stackup.impedance[0].layers[0].width = mm(0.3);
        assert_eq!(rf_width(&p, rf, Layer::Top), mm(0.3));
        assert_ne!(mm(0.3), solved);
    }

    #[test]
    fn nets_without_a_profile_get_none() {
        let (p, _, logic) = board();
        assert_eq!(width_for(&p, logic, Layer::Top), None);
        assert_eq!(width_on(&p, logic, Layer::Top, mm(0.25)), mm(0.25));
    }

    #[test]
    fn diff_pair_members_take_the_profile_of_their_pair() {
        let (mut p, _, logic) = board();
        let other = p.add_net("LOGIC_N", "Default");
        p.diff_pairs.push(DiffPair {
            name: "RF".into(),
            positive: logic,
            negative: other,
        });
        assert!(width_for(&p, logic, Layer::Top).is_some(), "pair name RF matches applies_to");
        assert!(width_for(&p, other, Layer::Top).is_some());
    }

    #[test]
    fn request_for_picks_the_profile_width_of_the_start_layer() {
        let (p, rf, logic) = board();
        let ends = p.stackup.copper_layers();
        let req = request_for(&p, rf, pt(0.0, 0.0), Layer::Mid(1), pt(10.0, 0.0), ends.clone());
        assert_eq!(req.width, rf_width(&p, rf, Layer::Mid(1)));
        let req = request_for(&p, logic, pt(0.0, 0.0), Layer::Top, pt(10.0, 0.0), ends);
        assert_eq!(req.width, mm(0.25), "the Width rule preferred value");
    }

    #[test]
    fn drc_flags_a_too_wide_rf_track_only() {
        let (mut p, rf, logic) = board();
        let w_top = rf_width(&p, rf, Layer::Top);
        let w_mid = rf_width(&p, rf, Layer::Mid(1));
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: w_top,
            points: vec![pt(0.0, 0.0), pt(10.0, 0.0)],
            net: rf,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Mid(1),
            width: w_mid,
            points: vec![pt(0.0, 5.0), pt(10.0, 5.0)],
            net: rf,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Mid(1),
            width: w_mid * 2,
            points: vec![pt(0.0, 10.0), pt(10.0, 10.0)],
            net: rf,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.9),
            points: vec![pt(0.0, 20.0), pt(10.0, 20.0)],
            net: logic,
        });
        let opts = DrcOptions {
            only: vec!["ImpedanceWidth".into()],
            max: 0,
        };
        let v = drc::run(&p, &opts);
        assert_eq!(v.len(), 1, "{:?}", v.iter().map(|x| &x.message).collect::<Vec<_>>());
        assert_eq!(v[0].rule, "ImpedanceWidth");
        assert_eq!(v[0].layer, Some(Layer::Mid(1)));
        assert!(v[0].message.contains("expects"), "{}", v[0].message);
    }

    #[test]
    fn find_path_uses_the_profile_width_of_each_layer() {
        let (p, rf, _) = board();
        let ends = vec![Layer::Top];
        let req = request_for(&p, rf, pt(10.0, 10.0), Layer::Top, pt(30.0, 10.0), ends);
        let r = crate::route::find_path(&p, &req).expect("a straight route");
        assert!(!r.tracks.is_empty());
        for t in &r.tracks {
            assert_eq!(t.width, rf_width(&p, rf, t.layer));
        }
    }

    #[test]
    fn affected_nets_follow_class_and_pairs() {
        let (mut p, rf, logic) = board();
        let other = p.add_net("LOGIC_N", "Default");
        p.diff_pairs.push(DiffPair {
            name: "RF_DIFF".into(),
            positive: logic,
            negative: other,
        });
        let tags = net_tags(&p);
        assert_eq!(affected_nets(&tags, &["RF".into()]), vec![rf]);
        assert_eq!(affected_nets(&tags, &["RF_DIFF".into()]), vec![logic, other]);
        assert!(affected_nets(&tags, &["Nothing".into()]).is_empty());
    }
}
