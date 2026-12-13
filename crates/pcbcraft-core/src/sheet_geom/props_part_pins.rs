//! Pins section of a placed component's Properties: one row per pin of the part (Number, Name, Type, Net, Hidden).
//! Type and Hidden are local to the part (`Part::pin_overrides`); the symbol in the library does not change. A
//! value equal to the symbol's removes the override. The pure functions here are used by the drawing (hidden
//! pins are not drawn) and by the netlist (`io` is the electrical type for ERC and the netlist).

#[cfg(test)]
use crate::model::Part;
use crate::model::{PinOverride, PinType};

/// The override of pin `number` in `ovs`, if the part has one.
pub fn override_of<'a>(ovs: &'a [PinOverride], number: &str) -> Option<&'a PinOverride> {
    ovs.iter().find(|o| o.number == number)
}

/// Whether pin `number` is hidden: its override's `hidden` when it has one, else `base_hidden` (the symbol's own
/// state; the symbols of the library do not hide pins, so this is false in practice).
pub fn pin_hidden(base_hidden: bool, ov: Option<&PinOverride>) -> bool {
    ov.and_then(|o| o.hidden).unwrap_or(base_hidden)
}

/// The electrical type of a pin for ERC and the netlist: the override's `io`, else the symbol's `base`.
pub fn pin_io(base: PinType, ov: Option<&PinOverride>) -> PinType {
    ov.and_then(|o| o.io).unwrap_or(base)
}

/// Removes the override of `number` when it says nothing any more (no `hidden`, no `io`).
pub fn tidy(ovs: &mut Vec<PinOverride>, number: &str) {
    ovs.retain(|o| o.number != number || o.hidden.is_some() || o.io.is_some());
}

/// Sets the hidden flag of pin `number`. A value equal to the symbol's (`base_hidden`) clears the flag.
/// Returns true when the overrides changed.
pub fn set_hidden(ovs: &mut Vec<PinOverride>, number: &str, hidden: bool, base_hidden: bool) -> bool {
    let before = ovs.clone();
    let value = (hidden != base_hidden).then_some(hidden);
    match ovs.iter_mut().find(|o| o.number == number) {
        Some(o) => o.hidden = value,
        None if value.is_some() => ovs.push(PinOverride {
            number: number.to_string(),
            hidden: value,
            io: None,
        }),
        None => {}
    }
    tidy(ovs, number);
    *ovs != before
}

/// Sets the electrical type of pin `number`. A type equal to the symbol's (`base`) clears the override.
/// Returns true when the overrides changed.
pub fn set_io(ovs: &mut Vec<PinOverride>, number: &str, io: PinType, base: PinType) -> bool {
    let before = ovs.clone();
    let value = (io != base).then_some(io);
    match ovs.iter_mut().find(|o| o.number == number) {
        Some(o) => o.io = value,
        None if value.is_some() => ovs.push(PinOverride {
            number: number.to_string(),
            hidden: None,
            io: value,
        }),
        None => {}
    }
    tidy(ovs, number);
    *ovs != before
}

/// The net of each pin of the components of sheet `doc` in the netlist: (part uid, pin number) -> net name. A pin
/// on no net is not listed (its Net shows "—").
pub fn pin_nets_of(nl: &crate::netlist::Netlist, doc: u64) -> Vec<((u64, String), String)> {
    nl.nets
        .iter()
        .flat_map(|n| {
            n.pins
                .iter()
                .filter(move |p| p.doc == doc)
                .map(move |p| ((p.part_uid, p.pin.clone()), n.name.clone()))
        })
        .collect()
}

/// The net of pin `number` of the part `uid` in a cache from `pin_nets_of`, or "—" when the pin is on no net.
pub fn net_text(cache: &[((u64, String), String)], uid: u64, number: &str) -> String {
    cache
        .iter()
        .find(|((u, n), _)| *u == uid && n == number)
        .map_or("—".to_string(), |(_, net)| net.clone())
}

/// Electrical types offered for a pin, in the order of the Type list.
pub const TYPES: [PinType; 8] = [
    PinType::Input,
    PinType::Output,
    PinType::Bidirectional,
    PinType::Passive,
    PinType::Power,
    PinType::OpenCollector,
    PinType::OpenEmitter,
    PinType::HiZ,
];

#[cfg(test)]
mod net_tests {
    use super::*;
    use crate::model::PinType;
    use crate::netlist::{Netlist, NlNet, PinRef};

    fn pin(uid: u64, number: &str, doc: u64) -> PinRef {
        PinRef {
            part_uid: uid,
            unit: 0,
            designator: "U1".into(),
            pin: number.into(),
            pin_name: String::new(),
            ptype: PinType::Passive,
            doc,
            pos: [0.0, 0.0],
        }
    }

    #[test]
    fn the_net_of_a_pin_is_the_net_it_is_on_and_unconnected_pins_show_a_dash() {
        let nl = Netlist {
            nets: vec![
                NlNet {
                    name: "VCC".into(),
                    pins: vec![pin(7, "1", 1), pin(8, "2", 1)],
                    ..Default::default()
                },
                NlNet {
                    name: "GND".into(),
                    pins: vec![pin(7, "2", 2)],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let cache = pin_nets_of(&nl, 1);
        assert_eq!(net_text(&cache, 7, "1"), "VCC");
        assert_eq!(net_text(&cache, 8, "2"), "VCC");
        assert_eq!(net_text(&cache, 7, "2"), "—", "a pin of another sheet is not listed");
        assert_eq!(net_text(&cache, 7, "9"), "—", "an unconnected pin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_net_moves_when_another_sheet_of_the_project_changes() {
        // Sheet A: R1 pin 1 on the net X. Sheet B: R2 pin 1 on the net Y. Adding the label X to B's wire joins Y to X,
        // so R2 pin 1 joins R1 pin 1 on sheet A's net: the cached net of R1 pin 1 must be taken again.
        let res = |des: &str| Part {
            symbol: "Resistor".into(),
            designator: des.into(),
            pos: [70.0, 0.0],
            value: "10k".into(),
            ..Default::default()
        };
        let wire = || crate::model::Wire {
            points: vec![[0.0, 0.0], [50.0, 0.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        };
        let label = |text: &str| crate::model::NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, 0.0],
            text: text.into(),
            style: None,
        };
        let sheet = |part: Part, text: &str| {
            let mut s = crate::model::Sheet {
                parts: vec![part],
                wires: vec![wire()],
                labels: vec![label(text)],
                ..Default::default()
            };
            s.ensure_defs();
            s
        };
        let mut b = sheet(res("R2"), "Y");
        let project = |b: crate::model::Sheet| {
            let mut p = crate::model::Project::new("Test.PrjPcb".into());
            p.docs.push(crate::model::Document {
                id: 1,
                name: "A.SchDoc".into(),
                kind: crate::model::DocKind::Sheet(Box::new(sheet(res("R1"), "X"))),
            });
            p.docs.push(crate::model::Document {
                id: 2,
                name: "B.SchDoc".into(),
                kind: crate::model::DocKind::Sheet(Box::new(b)),
            });
            p
        };
        let lib = crate::library::Library::in_memory(vec![], vec![], vec![], vec![]);
        let net_r1 = |p: &crate::model::Project| {
            let nl = crate::netlist::extract(p, &lib);
            nl.nets
                .iter()
                .find(|n| n.pins.iter().any(|x| x.designator == "R1" && x.pin == "1"))
                .map(|n| n.pins.iter().map(|x| x.designator.clone()).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        assert!(!net_r1(&project(b.clone())).contains(&"R2".to_string()));
        b.labels.push(label("X"));
        assert!(
            net_r1(&project(b)).contains(&"R2".to_string()),
            "the net of R1 pin 1 takes R2 pin 1 once sheet B joins it"
        );
    }

    fn ov(number: &str, hidden: Option<bool>, io: Option<PinType>) -> PinOverride {
        PinOverride {
            number: number.into(),
            hidden,
            io,
        }
    }

    #[test]
    fn a_hidden_override_wins_over_the_symbol_both_ways() {
        let hide = ov("1", Some(true), None);
        let show = ov("2", Some(false), None);
        assert!(pin_hidden(false, Some(&hide)));
        assert!(!pin_hidden(true, Some(&show)), "Some(false) shows a pin the symbol hides");
        assert!(pin_hidden(true, None), "no override: the symbol's state");
        assert!(!pin_hidden(false, None));
    }

    #[test]
    fn an_io_override_replaces_the_electrical_type_only_where_set() {
        let io = ov("3", None, Some(PinType::Output));
        assert_eq!(pin_io(PinType::Input, Some(&io)), PinType::Output);
        assert_eq!(pin_io(PinType::Input, Some(&ov("3", Some(true), None))), PinType::Input);
        assert_eq!(pin_io(PinType::Input, None), PinType::Input);
    }

    #[test]
    fn a_value_equal_to_the_symbols_removes_the_override() {
        let mut ovs = vec![];
        assert!(set_hidden(&mut ovs, "1", true, false));
        assert_eq!(ovs, vec![ov("1", Some(true), None)]);
        assert!(set_io(&mut ovs, "1", PinType::Power, PinType::Input));
        assert_eq!(ovs, vec![ov("1", Some(true), Some(PinType::Power))]);
        // Back to the symbol's state: the hidden flag goes, the type stays.
        assert!(set_hidden(&mut ovs, "1", false, false));
        assert_eq!(ovs, vec![ov("1", None, Some(PinType::Power))]);
        // The type back to the symbol's: nothing is left.
        assert!(set_io(&mut ovs, "1", PinType::Input, PinType::Input));
        assert!(ovs.is_empty());
        // Setting a value the symbol already has stores nothing and changes nothing.
        assert!(!set_io(&mut ovs, "2", PinType::Input, PinType::Input));
        assert!(ovs.is_empty());
    }

    #[test]
    fn overrides_are_kept_per_pin_number() {
        let mut ovs = vec![ov("1", Some(true), None)];
        assert!(set_io(&mut ovs, "2", PinType::HiZ, PinType::Passive));
        assert_eq!(ovs.len(), 2);
        assert!(override_of(&ovs, "1").is_some_and(|o| o.hidden == Some(true)));
        assert_eq!(override_of(&ovs, "2").and_then(|o| o.io), Some(PinType::HiZ));
    }
}
