//! Tests of the multi-part link (the editor's links of a sheet's parts).

use crate::model::*;
use crate::sheet::*;
use crate::sheet_geom::multipart::{designator_label, members, place_group, test_dual_opamp};

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::model::{DocKind, Document, NetLabel, Project};
    use crate::netlist::erc::{check, ErcSettings};
    use crate::netlist::extract;
    use crate::sheet::selection::{append_as, extract as clip_of};
    use crate::sheet::Sel;

    /// A sheet with the dual op-amp U? placed (parts A at 1..3 and B at 5..7 pins).
    fn dual_sheet() -> Sheet {
        let mut s = Sheet::default();
        let def = test_dual_opamp();
        s.symbols.insert(def.name.clone(), def.clone());
        place_group(&mut s, &def.name, &def, [100.0, 100.0], 0, "U?", "LM358", "", &[]);
        for (i, p) in s.parts.iter_mut().enumerate() {
            p.uid = i as u64 + 1;
        }
        s
    }

    fn project(sheets: Vec<(u64, &str, Sheet)>) -> Project {
        let mut p = Project::new("Test.PrjPcb".into());
        for (id, name, s) in sheets {
            p.docs.push(Document {
                id,
                name: name.into(),
                kind: DocKind::Sheet(Box::new(s)),
            });
        }
        p
    }

    /// A net label on every pin of the parts `parts` of `s`, named "N<pin>", so each pin is on a net of its own.
    fn label_pins(s: &mut Sheet, parts: &[usize]) {
        for &i in parts {
            for (k, q) in pins_world(s, &s.parts[i].clone()).into_iter().enumerate() {
                s.labels.push(NetLabel {
                    locked: false,
                    rot: 0,
                    pos: [q.x, q.y],
                    text: format!("N{}_{k}", i),
                    style: None,
                });
            }
        }
    }

    #[test]
    fn annotate_numbers_both_parts_of_a_component_with_one_designator() {
        let mut p = project(vec![(1, "A.SchDoc", dual_sheet())]);
        let plan = crate::sheet::annotate::plan(&p, Default::default(), false);
        assert_eq!(plan.len(), 2, "both parts are renamed");
        assert!(plan.iter().all(|(_, _, new)| new == "U1"), "{plan:?}");
        assert_eq!(crate::sheet::annotate::apply(&mut p, &plan), 2);
        let DocKind::Sheet(s) = &p.docs[0].kind else { panic!() };
        assert!(s.parts.iter().all(|q| q.designator == "U1"));
    }

    #[test]
    fn annotate_numbers_a_component_split_over_two_sheets_once() {
        let mut a = dual_sheet();
        let b_part = a.parts.remove(1);
        let mut b = Sheet::default();
        b.symbols = a.symbols.clone();
        let mut b_part = b_part;
        b_part.uid = 77;
        b.parts.push(b_part);
        let mut p = project(vec![(1, "A.SchDoc", a), (2, "B.SchDoc", b)]);
        let plan = crate::sheet::annotate::plan(&p, Default::default(), false);
        assert_eq!(plan.len(), 2, "A and B once each, not two units: {plan:?}");
        assert!(plan.iter().all(|(_, _, new)| new == "U1"));
        crate::sheet::annotate::apply(&mut p, &plan);
        let DocKind::Sheet(b) = &p.docs[1].kind else { panic!() };
        assert_eq!(b.parts[0].designator, "U1");
    }

    #[test]
    fn the_netlist_has_one_component_with_the_pins_of_both_parts() {
        let mut s = dual_sheet();
        s.parts.iter_mut().for_each(|q| q.designator = "U1".into());
        label_pins(&mut s, &[0, 1]);
        let nl = extract(
            &project(vec![(1, "A.SchDoc", s)]),
            &crate::library::Library::open(std::env::temp_dir().join("pcbcraft-multipart-unused"), false),
        );
        assert_eq!(
            nl.components.len(),
            1,
            "one component for the two parts: {:?}",
            nl.components.iter().map(|c| &c.designator).collect::<Vec<_>>()
        );
        let pins: Vec<(String, u8)> = nl
            .nets
            .iter()
            .flat_map(|n| n.pins.iter())
            .filter(|p| p.designator == "U1")
            .map(|p| (p.pin.clone(), p.unit))
            .collect();
        assert_eq!(pins.len(), 6, "pins of both parts: {pins:?}");
        assert!(pins.contains(&("3".to_string(), 1)) && pins.contains(&("7".to_string(), 2)));
        let uid = nl.components[0].part_uid;
        assert!(
            nl.nets
                .iter()
                .flat_map(|n| n.pins.iter())
                .filter(|p| p.designator == "U1")
                .all(|p| p.part_uid == uid),
            "one uid for the component"
        );
        assert!(nl.idle_units.is_empty());
    }

    #[test]
    fn a_part_with_no_connections_is_one_information_line_in_erc() {
        let mut s = dual_sheet();
        s.parts.iter_mut().for_each(|q| q.designator = "U1".into());
        label_pins(&mut s, &[0]);
        let p = project(vec![(1, "A.SchDoc", s)]);
        let nl = extract(
            &p,
            &crate::library::Library::open(std::env::temp_dir().join("pcbcraft-multipart-unused"), false),
        );
        assert_eq!(nl.idle_units.iter().map(|(_, _, l)| l.as_str()).collect::<Vec<_>>(), vec!["U1_B"]);
        let v = check(&p, &nl, &ErcSettings::standard());
        let idle: Vec<_> = v.iter().filter(|x| x.message.contains("has no connections")).collect();
        assert_eq!(idle.len(), 1, "{:?}", v.iter().map(|x| &x.message).collect::<Vec<_>>());
        assert_eq!(idle[0].message, "U1_B has no connections");
        assert_eq!(idle[0].level, crate::netlist::erc::ErcLevel::Warning, "information level, not an error");
        assert!(
            v.iter().all(|x| !x.message.starts_with("Pin U1.5") && !x.message.starts_with("Pin U1.6")),
            "no pin by pin for B"
        );
    }

    #[test]
    fn a_group_placed_after_other_sheets_shares_one_new_designator() {
        let def = test_dual_opamp();
        let mut b = Sheet::default();
        b.symbols.insert(def.name.clone(), def.clone());
        let others = vec!["U1".to_string(), "R7".to_string()];
        let designator = super::super::edit::next_part_designator(&b, &others, &def.prefix);
        assert_eq!(designator, "U2");
        let idx = place_group(&mut b, &def.name, &def, [100.0, 100.0], 0, &designator, "LM358", "", &[]);
        assert_eq!(idx.len(), 2);
        assert!(b.parts.iter().all(|q| q.designator == "U2"), "parts of one group share the designator");
        assert_eq!(b.parts[0].group, b.parts[1].group);
    }

    #[test]
    fn cut_and_paste_to_another_sheet_keeps_the_component_and_copy_makes_a_new_one() {
        let mut a = dual_sheet();
        let original = a.parts[0].group;
        let clip = clip_of(&a, &[Sel::Part(0)]);
        let mut b = Sheet::default();
        let added = append_as(&mut b, &clip, vec2(0.0, 0.0), true, &[]);
        assert_eq!(added.len(), 1);
        assert_eq!(b.parts[0].group, original, "a cut keeps the component");
        assert_eq!(b.parts[0].designator, "U?", "and its designator");
        // the part left on A is still the same component
        a.parts.remove(0);
        assert_eq!(members(&a, original).len(), 1);
        // a copy is another component
        let copy = append_as(&mut b, &clip, vec2(0.0, 0.0), false, &[]);
        assert_eq!(copy.len(), 1);
        assert_ne!(b.parts[1].group, original);
    }

    #[test]
    fn a_cut_of_both_parts_pastes_both_with_one_designator_and_group() {
        let a = dual_sheet();
        let original = a.parts[0].group;
        let clip = clip_of(&a, &[Sel::Part(0), Sel::Part(1)]);
        let mut b = Sheet::default();
        append_as(&mut b, &clip, vec2(0.0, 0.0), true, &[]);
        assert_eq!(b.parts.len(), 2);
        assert!(b.parts.iter().all(|q| q.group == original && q.designator == "U?"));
        assert_eq!(designator_label(&b.parts[1]), "U?_B");
    }
}
