//! Solder mask and paste openings.
//!
//! Resolution order for a pad's mask expansion: the pad's own `PadDef.mask_expansion` when it is not
//! zero, else the enabled `SolderMaskExpansion` rule whose scope matches the pad (lowest priority
//! number wins, as for every rule), else the rule default (0.05 mm). Paste works the same way with
//! `PadDef.paste_expansion` (`None` = from the rules) and `PasteMaskExpansion` (default 0 mm).
//!
//! Vias have no expansion of their own: the mask opening is the drilled-out diameter grown by the
//! `SolderMaskExpansion` rule on each side, and no opening at all on a side the via is tented on
//! (`Via.tented[side]`, or the `ViaTenting` rule set to true; the rule can only add tenting).
//!
//! The sliver check (`drc::mask`) reads `SolderMaskSliver` through `sliver_min`.

use super::geom2d::{self, Shape};
use crate::model::rules::{default_kind, ObjectProps, RuleKind};
use crate::model::{BoardItem, Footprint, Layer, NetId, PadDef, PadLayers, Pcb, Via};
use crate::units::Nm;

/// Where a resolved value came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The pad's own value.
    Pad,
    /// The enabled rule of this name.
    Rule(String),
    /// No enabled rule matched: the default of the kind.
    Default,
}

impl Source {
    /// Text for listings: "pad", "rule <name>" or "default".
    pub fn label(&self) -> String {
        match self {
            Source::Pad => "pad".into(),
            Source::Rule(n) => format!("rule {n}"),
            Source::Default => "default".into(),
        }
    }
}

/// Net name and net class of a net (empty for no net).
fn net_props(pcb: &Pcb, net: NetId) -> ObjectProps {
    match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

/// Properties of a pad of a placed footprint, as `Pcb::item_props` gives them for pads.
pub fn pad_props(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> ObjectProps {
    let layer = match pad.layers {
        PadLayers::Top => Some(if fp.bottom { Layer::Bottom } else { Layer::Top }),
        PadLayers::Bottom => Some(if fp.bottom { Layer::Top } else { Layer::Bottom }),
        PadLayers::Through => None,
    };
    let mut o = net_props(pcb, pcb.pad_net(fp, &pad.number));
    o.layer = layer;
    o.component = Some(fp.designator.clone());
    o.footprint = Some(fp.footprint.clone());
    o.component_classes = pcb.classes_of(&fp.designator).into_iter().map(str::to_string).collect();
    o
}

/// The winning rule of `kind` for `props`, or the default of the kind.
fn from_rules(pcb: &Pcb, kind: &str, props: &ObjectProps) -> (RuleKind, Source) {
    match pcb.rules.rule_for(kind, props) {
        Some(r) => (r.kind.clone(), Source::Rule(r.name.clone())),
        None => (default_kind(kind).expect("known rule kind"), Source::Default),
    }
}

/// Mask expansion of a pad of a placed footprint, with where it came from.
pub fn mask_expansion_src(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> (Nm, Source) {
    if pad.mask_expansion != Nm::ZERO {
        return (pad.mask_expansion, Source::Pad);
    }
    match from_rules(pcb, "SolderMaskExpansion", &pad_props(pcb, fp, pad)) {
        (RuleKind::SolderMaskExpansion { expansion }, src) => (expansion, src),
        _ => unreachable!("kind_of returns the named kind"),
    }
}

/// Mask expansion of a pad (grows the opening on every side; negative shrinks it).
pub fn mask_expansion(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> Nm {
    mask_expansion_src(pcb, fp, pad).0
}

/// Paste expansion of a pad of a placed footprint, with where it came from.
pub fn paste_expansion_src(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> (Nm, Source) {
    if let Some(e) = pad.paste_expansion {
        return (e, Source::Pad);
    }
    match from_rules(pcb, "PasteMaskExpansion", &pad_props(pcb, fp, pad)) {
        (RuleKind::PasteMaskExpansion { expansion }, src) => (expansion, src),
        _ => unreachable!("kind_of returns the named kind"),
    }
}

/// Paste expansion of a pad. A pad gets a paste opening only when `PadDef.paste` is set and it is
/// not a through-hole pad (callers check the side, see `output::gerber`).
pub fn paste_expansion(pcb: &Pcb, fp: &Footprint, pad: &PadDef) -> Nm {
    paste_expansion_src(pcb, fp, pad).0
}

/// Whether a via is tented on one side (`bottom` false = top): its own flag or the `ViaTenting` rule.
pub fn via_tented(pcb: &Pcb, via: &Via, bottom: bool) -> bool {
    if via.tented[bottom as usize] {
        return true;
    }
    matches!(from_rules(pcb, "ViaTenting", &net_props(pcb, via.net)).0, RuleKind::ViaTenting { tented: true })
}

/// Mask opening expansion of a via on one side, or `None` when the via is tented there (no opening).
pub fn via_mask_expansion(pcb: &Pcb, via: &Via, bottom: bool) -> Option<Nm> {
    if via_tented(pcb, via, bottom) {
        return None;
    }
    match from_rules(pcb, "SolderMaskExpansion", &net_props(pcb, via.net)).0 {
        RuleKind::SolderMaskExpansion { expansion } => Some(expansion),
        _ => unreachable!("kind_of returns the named kind"),
    }
}

/// Smallest allowed mask web for an object (the `SolderMaskSliver` rule, default 0.1 mm).
pub fn sliver_min(pcb: &Pcb, props: &ObjectProps) -> Nm {
    match from_rules(pcb, "SolderMaskSliver", props).0 {
        RuleKind::SolderMaskSliver { min } => min,
        _ => unreachable!("kind_of returns the named kind"),
    }
}

/// Every mask opening on one side (`bottom` false = top): the pads and vias that have one there,
/// with their shapes (`geom2d::item_shape` on the solder layer, so expansions and tenting apply).
pub fn mask_openings(pcb: &Pcb, bottom: bool) -> Vec<(BoardItem, Shape)> {
    let layer = if bottom { Layer::BottomSolder } else { Layer::TopSolder };
    let mut items = vec![];
    for (fi, f) in pcb.footprints.iter().enumerate() {
        if let Some(def) = pcb.def_of(f) {
            items.extend((0..def.pads.len()).map(|pad| BoardItem::Pad { fp: fi, pad }));
        }
    }
    items.extend((0..pcb.vias.len()).map(BoardItem::Via));
    items
        .into_iter()
        .filter_map(|it| {
            let s = geom2d::item_shape(pcb, it, layer);
            (!s.is_empty()).then_some((it, s))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, Scope};
    use crate::model::{FootprintDef, PadShape};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Two footprints of one definition, U1 and R1, each with one 1 mm SMD pad "1" on the top side.
    pub fn board(pad_mask: Nm, pad_paste: Option<Nm>) -> Pcb {
        let mut pcb = Pcb {
            board_w: mm(20.0),
            board_h: mm(20.0),
            ..Pcb::default()
        };
        let pad = PadDef {
            number: "1".into(),
            size: [mm(1.0), mm(1.0)],
            shape: PadShape::Rect,
            layers: PadLayers::Top,
            mask_expansion: pad_mask,
            paste_expansion: pad_paste,
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "SMD".into(),
            description: String::new(),
            prefix: "X".into(),
            pads: vec![pad],
            graphics: vec![],
            courtyard: [[Nm::ZERO, Nm::ZERO], [Nm::ZERO, Nm::ZERO]],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("SMD".into(), def);
        for (i, d) in ["U1", "R1"].iter().enumerate() {
            pcb.footprints.push(fp(i as u64, d, [mm(5.0 + 5.0 * i as f64), mm(10.0)]));
        }
        pcb
    }

    pub fn fp(uid: u64, designator: &str, pos: [Nm; 2]) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid,
            footprint: "SMD".into(),
            designator: designator.into(),
            comment: String::new(),
            pos,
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
    fn mask_pad_override_beats_rule_and_rule_beats_default() {
        // Zero on the pad: the default rule of the set (0.05 mm) applies.
        let mut pcb = board(Nm::ZERO, None);
        let f = pcb.footprints[0].clone();
        let pad = pcb.fp_defs["SMD"].pads[0].clone();
        assert_eq!(mask_expansion_src(&pcb, &f, &pad), (mm(0.05), Source::Rule("SolderMaskExpansion".into())));
        // Without any rule of the kind, the built-in default applies.
        pcb.rules.remove("SolderMaskExpansion").unwrap();
        assert_eq!(mask_expansion_src(&pcb, &f, &pad), (mm(0.05), Source::Default));
        pcb.rules
            .add(rule(
                "SolderMaskExpansion",
                17,
                Scope::All,
                RuleKind::SolderMaskExpansion { expansion: mm(0.05) },
            ))
            .unwrap();
        // A rule scoped to U1 wins for U1 only.
        pcb.rules
            .add(rule(
                "U1 mask",
                1,
                Scope::Component("U1".into()),
                RuleKind::SolderMaskExpansion { expansion: mm(0.08) },
            ))
            .unwrap();
        assert_eq!(mask_expansion_src(&pcb, &f, &pad), (mm(0.08), Source::Rule("U1 mask".into())));
        let r1 = pcb.footprints[1].clone();
        assert_eq!(mask_expansion_src(&pcb, &r1, &pad), (mm(0.05), Source::Rule("SolderMaskExpansion".into())));
        // A pad value wins over the rule.
        let mut over = pad.clone();
        over.mask_expansion = mm(0.12);
        assert_eq!(mask_expansion_src(&pcb, &f, &over), (mm(0.12), Source::Pad));
        // A disabled rule is ignored.
        pcb.rules.set_enabled("U1 mask", false).unwrap();
        assert_eq!(mask_expansion(&pcb, &f, &pad), mm(0.05));
    }

    #[test]
    fn paste_none_is_from_rules_and_some_wins() {
        let mut pcb = board(Nm::ZERO, None);
        let f = pcb.footprints[0].clone();
        let pad = pcb.fp_defs["SMD"].pads[0].clone();
        assert_eq!(paste_expansion_src(&pcb, &f, &pad), (Nm::ZERO, Source::Rule("PasteMaskExpansion".into())));
        pcb.rules.remove("PasteMaskExpansion").unwrap();
        assert_eq!(paste_expansion_src(&pcb, &f, &pad), (Nm::ZERO, Source::Default));
        pcb.rules
            .add(rule("Paste shrink", 1, Scope::All, RuleKind::PasteMaskExpansion { expansion: mm(-0.02) }))
            .unwrap();
        assert_eq!(paste_expansion(&pcb, &f, &pad), mm(-0.02));
        let mut own = pad.clone();
        own.paste_expansion = Some(Nm::ZERO);
        assert_eq!(paste_expansion_src(&pcb, &f, &own), (Nm::ZERO, Source::Pad));
    }

    #[test]
    fn via_mask_uses_the_rule_and_tenting_removes_the_opening() {
        let mut pcb = board(Nm::ZERO, None);
        let mut via = Via {
            pos: [mm(3.0), mm(3.0)],
            dia: mm(0.6),
            hole: mm(0.3),
            ..Default::default()
        };
        assert_eq!(via_mask_expansion(&pcb, &via, false), Some(mm(0.05)));
        assert_eq!(via_mask_expansion(&pcb, &via, true), Some(mm(0.05)));
        via.tented = [true, false];
        assert_eq!(via_mask_expansion(&pcb, &via, false), None);
        assert_eq!(via_mask_expansion(&pcb, &via, true), Some(mm(0.05)));
        // The ViaTenting rule tents every via on both sides.
        via.tented = [false; 2];
        pcb.rules.add(rule("Tent", 1, Scope::All, RuleKind::ViaTenting { tented: true })).unwrap();
        assert_eq!(via_mask_expansion(&pcb, &via, false), None);
        assert_eq!(via_mask_expansion(&pcb, &via, true), None);
        pcb.rules.remove("Tent").unwrap();
        assert_eq!(via_mask_expansion(&pcb, &via, false), Some(mm(0.05)));
    }

    /// The Gerber text of one layer of a board.
    fn gerber_text(pcb: &Pcb, layer: Layer) -> String {
        let opts = crate::output::gerber::GerberOptions {
            prefix: "T".into(),
            layers: vec![layer],
            ..Default::default()
        };
        let files = crate::output::gerber::write(pcb, &opts).unwrap();
        String::from_utf8(files[0].bytes.clone()).unwrap()
    }

    #[test]
    fn gerber_mask_opens_pads_by_the_expansion_and_vias_unless_tented() {
        let mut pcb = board(Nm::ZERO, None);
        pcb.vias.push(Via {
            pos: [mm(3.0), mm(3.0)],
            dia: mm(0.6),
            hole: mm(0.3),
            ..Default::default()
        });
        let top = gerber_text(&pcb, Layer::TopSolder);
        // Pads: 1.0 + 2 * 0.05 = 1.1 mm square (the rule default). Via: 0.6 + 2 * 0.05 = 0.7 mm.
        assert!(top.contains("%ADD10R,1.1X1.1*%"), "{top}");
        assert!(top.contains("%ADD11C,0.7*%"), "{top}");
        assert_eq!(top.matches("D03*").count(), 3, "two pads and the via");
        // Tented on top: the via has no top opening, the bottom one stays.
        pcb.vias[0].tented = [true, false];
        let top = gerber_text(&pcb, Layer::TopSolder);
        assert_eq!(top.matches("D03*").count(), 2);
        assert!(!top.contains("C,0.7"), "{top}");
        let bottom = gerber_text(&pcb, Layer::BottomSolder);
        assert_eq!(bottom.matches("D03*").count(), 1);
        assert!(bottom.contains("C,0.7"), "{bottom}");
    }

    #[test]
    fn gerber_paste_uses_the_paste_expansion_and_skips_tht() {
        // Pad paste override 0.1 mm per side: 1.0 + 0.2 = 1.2 mm.
        let pcb = board(Nm::ZERO, Some(mm(0.1)));
        let paste = gerber_text(&pcb, Layer::TopPaste);
        assert!(paste.contains("%ADD10R,1.2X1.2*%"), "{paste}");
        assert_eq!(paste.matches("D03*").count(), 2);
    }

    #[test]
    fn mask_openings_list_pads_and_vias_on_the_side() {
        let mut pcb = board(Nm::ZERO, None);
        pcb.vias.push(Via {
            pos: [mm(3.0), mm(3.0)],
            dia: mm(0.6),
            hole: mm(0.3),
            ..Default::default()
        });
        assert_eq!(mask_openings(&pcb, false).len(), 3);
        pcb.vias[0].tented = [true, false];
        assert_eq!(mask_openings(&pcb, false).len(), 2);
        // The top pads have no opening on the bottom side.
        assert_eq!(mask_openings(&pcb, true).len(), 1);
    }
}
