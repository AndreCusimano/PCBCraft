//! Tests of the schematic directives in the netlist (Parameter Set classes and Differential Pair marks, attached
//! to the net under their stem point) and of their transfer to the board by Update PCB.

use crate::library::Library;
use crate::model::*;
use crate::netlist::{directive_info, eco, extract, NlDiffPair};
use crate::sheet::selection;
use crate::sheet_geom::Sel;
use crate::units::Nm;
use emath::vec2;

fn lib() -> Library {
    Library::open(std::env::temp_dir().join("pcbcraft-directive-tests-unused"), false)
}

fn wire(pts: &[[f32; 2]]) -> Wire {
    Wire {
        color: None,
        locked: false,
        width: Default::default(),
        net_no: 0,
        points: pts.to_vec(),
    }
}

fn label(x: f32, y: f32, text: &str) -> NetLabel {
    NetLabel {
        locked: false,
        rot: 0,
        pos: [x, y],
        text: text.into(),
        style: None,
    }
}

fn param_set(x: f32, y: f32, class: &str) -> ParamSet {
    ParamSet {
        locked: false,
        pos: [x, y],
        rot: 0,
        class: class.into(),
    }
}

fn mark(x: f32, y: f32) -> DiffPairMark {
    DiffPairMark {
        locked: false,
        pos: [x, y],
        rot: 0,
    }
}

/// Two nets, each a wire of 40 units with a label at its start: `top` at y = 10, `bottom` at y = 30.
fn two_nets(top: &str, bottom: &str) -> Sheet {
    Sheet {
        wires: vec![wire(&[[0.0, 10.0], [40.0, 10.0]]), wire(&[[0.0, 30.0], [40.0, 30.0]])],
        labels: vec![label(0.0, 10.0, top), label(0.0, 30.0, bottom)],
        ..Sheet::default()
    }
}

fn project_with(sheet: Sheet, classes: Vec<NetClass>) -> Project {
    Project {
        docs: vec![Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet)),
        }],
        net_classes: classes,
        ..Project::new("Test.PrjPcb".into())
    }
}

fn fast_class() -> NetClass {
    NetClass {
        name: "Fast".into(),
        track_width: Nm::from_mm(0.15),
        clearance: Nm::from_mm(0.15),
        via_dia: Nm::from_mm(0.6),
        via_hole: Nm::from_mm(0.3),
    }
}

#[test]
fn a_parameter_set_attaches_to_the_net_under_its_stem() {
    let mut s = two_nets("VCC", "GND");
    s.param_sets.push(param_set(20.0, 10.0, "Power"));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert_eq!(nl.net_class_of, vec![("VCC".to_string(), "Power".to_string())]);
    assert_eq!(nl.directives.len(), 1);
    assert_eq!(nl.directives[0].net, "VCC");
    assert!(nl.net_classes.iter().any(|c| c.name == NetClass::DEFAULT), "the class list always has Default");
}

#[test]
fn moving_a_parameter_set_onto_another_wire_reattaches_it() {
    let mut s = two_nets("VCC", "GND");
    s.param_sets.push(param_set(20.0, 10.0, "Power"));
    selection::move_group(&mut s, &[Sel::ParamSet(0)], vec2(0.0, 20.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert_eq!(nl.net_class_of, vec![("GND".to_string(), "Power".to_string())]);
}

#[test]
fn a_parameter_set_on_no_wire_is_on_no_net_and_warns() {
    let mut s = two_nets("VCC", "GND");
    s.param_sets.push(param_set(20.0, 20.0, "Power"));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert!(nl.net_class_of.is_empty());
    assert!(nl.warnings.iter().any(|(m, _)| m.contains("not on a named net")), "{:?}", nl.warnings);
}

#[test]
fn a_parameter_set_without_a_class_warns() {
    let mut s = two_nets("VCC", "GND");
    s.param_sets.push(param_set(20.0, 10.0, ""));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert!(nl.net_class_of.is_empty());
    assert!(nl.warnings.iter().any(|(m, _)| m.contains("has no class")), "{:?}", nl.warnings);
}

#[test]
fn differential_marks_pair_by_net_name() {
    let mut s = two_nets("USB_P", "USB_M");
    s.diff_marks.push(mark(20.0, 10.0));
    s.diff_marks.push(mark(20.0, 30.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert_eq!(
        nl.diff_pairs,
        vec![NlDiffPair {
            name: "USB".into(),
            positive: "USB_P".into(),
            negative: "USB_M".into()
        }]
    );
    let info = directive_info(&nl, 1, [20.0, 10.0], true);
    assert_eq!(info.net, "USB_P");
    assert_eq!(info.pair, Some(("USB".to_string(), "USB_M".to_string(), true)));
    let info = directive_info(&nl, 1, [20.0, 30.0], true);
    assert_eq!(
        info.pair,
        Some(("USB".to_string(), "USB_P".to_string(), false)),
        "the N side names the P partner"
    );
}

#[test]
fn a_lone_mark_warns_that_it_has_no_partner() {
    let mut s = two_nets("USB_P", "GND");
    s.diff_marks.push(mark(20.0, 10.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert!(nl.diff_pairs.is_empty());
    assert!(nl.warnings.iter().any(|(m, _)| m.contains("has no partner")), "{:?}", nl.warnings);
    let info = directive_info(&nl, 1, [20.0, 10.0], true);
    assert_eq!(info.net, "USB_P");
    assert_eq!(info.pair, None);
}

#[test]
fn two_marks_on_one_net_warn_and_do_not_pair() {
    let mut s = two_nets("USB_P", "USB_M");
    s.diff_marks.push(mark(20.0, 10.0));
    s.diff_marks.push(mark(30.0, 10.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert!(nl.diff_pairs.is_empty(), "two marks on one net are not a pair: {:?}", nl.diff_pairs);
    assert!(nl.warnings.iter().any(|(m, _)| m.contains("More than one")), "{:?}", nl.warnings);
}

#[test]
fn generate_net_classes_off_in_project_options_stops_the_class_changes() {
    let mut s = two_nets("USB_P", "USB_M");
    s.param_sets.push(param_set(20.0, 10.0, "Fast"));
    s.diff_marks.push(mark(20.0, 10.0));
    s.diff_marks.push(mark(20.0, 30.0));
    let mut project = project_with(s, vec![fast_class()]);
    project.options.class_gen.user_net_classes = false;
    let nl = extract(&project, &lib());
    assert!(nl.user_net_classes_off);
    let mut board = Pcb::default();
    board.ensure_net_classes();
    let changes = eco::diff(&nl, &board);
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, eco::EcoChange::SetNetClass { .. } | eco::EcoChange::AssignNetClass { .. })),
        "{changes:?}"
    );
    // The pair is not a net class: it stays.
    assert!(
        changes.iter().any(|c| matches!(c, eco::EcoChange::SetDiffPair { name, .. } if name == "USB")),
        "{changes:?}"
    );
    // Switched on again, the classes come back.
    project.options.class_gen.user_net_classes = true;
    let on = eco::diff(&extract(&project, &lib()), &board);
    assert!(
        on.iter().any(|c| matches!(c, eco::EcoChange::AssignNetClass { net, .. } if net == "USB_P")),
        "{on:?}"
    );
}

#[test]
fn update_pcb_puts_the_classes_and_the_pair_on_the_board() {
    let mut s = two_nets("USB_P", "USB_M");
    s.param_sets.push(param_set(20.0, 10.0, "Fast"));
    s.diff_marks.push(mark(20.0, 10.0));
    s.diff_marks.push(mark(20.0, 30.0));
    let nl = extract(&project_with(s, vec![fast_class()]), &lib());

    let mut board = Pcb::default();
    board.ensure_net_classes();
    let changes = eco::diff(&nl, &board);
    assert!(
        changes
            .iter()
            .any(|c| matches!(c, eco::EcoChange::SetNetClass { class } if class.name == "Fast")),
        "{changes:?}"
    );
    assert!(
        changes
            .iter()
            .any(|c| matches!(c, eco::EcoChange::AssignNetClass { net, class, .. } if net == "USB_P" && class == "Fast")),
        "{changes:?}"
    );
    assert!(
        changes.iter().any(|c| matches!(c, eco::EcoChange::SetDiffPair { name, .. } if name == "USB")),
        "{changes:?}"
    );
    assert!(changes.iter().any(|c| c.describe().starts_with("Set net class Fast")));

    let msgs = eco::apply(&mut board, &changes, &nl, &lib());
    assert!(msgs.iter().all(|m| !m.starts_with("Cannot")), "{msgs:?}");
    let usb_p = board.net_by_name("USB_P").expect("USB_P was added");
    assert_eq!(board.net(usb_p).unwrap().class, "Fast");
    assert_eq!(
        board.net_class_of(usb_p).track_width,
        Nm::from_mm(0.15),
        "the board class has the project values"
    );
    assert_eq!(board.diff_pairs.len(), 1);
    assert_eq!(board.diff_pairs[0].name, "USB");
    assert_eq!(board.net(board.diff_pairs[0].positive).unwrap().name, "USB_P");
    assert_eq!(board.net(board.diff_pairs[0].negative).unwrap().name, "USB_M");

    let again = eco::diff(&nl, &board);
    assert!(
        again.iter().all(|c| !matches!(
            c,
            eco::EcoChange::SetNetClass { .. } | eco::EcoChange::AssignNetClass { .. } | eco::EcoChange::SetDiffPair { .. }
        )),
        "a second update changes nothing for the directives: {again:?}"
    );
}

#[test]
fn default_class_values_are_not_copied_to_the_board() {
    let mut s = two_nets("VCC", "GND");
    s.param_sets.push(param_set(20.0, 10.0, NetClass::DEFAULT));
    let mut project_default = NetClass::default_class();
    project_default.track_width = Nm::from_mm(1.0);
    let nl = extract(&project_with(s, vec![project_default]), &lib());
    let board = Pcb::default();
    let changes = eco::diff(&nl, &board);
    assert!(
        !changes.iter().any(|c| matches!(c, eco::EcoChange::SetNetClass { .. })),
        "the board's Default is its own: {changes:?}"
    );
}

fn port(x: f32, y: f32, name: &str) -> Port {
    Port {
        locked: false,
        pos: [x, y],
        name: name.into(),
        io: PortIo::default(),
        rot: 0,
        width: 40.0,
        style: None,
    }
}

/// The classes of a net come from every Parameter Set on it, on any sheet: two on sheet A, one on sheet B (joined by
/// ports named VCC), each with its sheet.
#[test]
fn the_classes_of_a_net_come_from_every_parameter_set_of_the_project() {
    use crate::netlist::net_props::class_sources;
    let mut a = two_nets("VCC", "GND");
    a.ports.push(port(40.0, 10.0, "VCC"));
    a.param_sets.push(param_set(10.0, 10.0, "Power"));
    a.param_sets.push(param_set(30.0, 10.0, "Fast"));
    a.param_sets.push(param_set(20.0, 30.0, "Ground"));
    let mut b = Sheet {
        wires: vec![wire(&[[0.0, 50.0], [40.0, 50.0]])],
        ..Sheet::default()
    };
    b.ports.push(port(0.0, 50.0, "VCC"));
    b.param_sets.push(param_set(20.0, 50.0, "Board"));
    let mut p = project_with(a, vec![fast_class()]);
    p.docs.push(Document {
        id: 2,
        name: "B.SchDoc".into(),
        kind: DocKind::Sheet(Box::new(b)),
    });
    let nl = extract(&p, &lib());
    let got: Vec<(String, String)> = class_sources(&p, &nl, "VCC").into_iter().map(|c| (c.class, c.sheet)).collect();
    let want = [("Power", "A.SchDoc"), ("Fast", "A.SchDoc"), ("Board", "B.SchDoc")].map(|(c, s)| (c.to_string(), s.to_string()));
    assert_eq!(got, want);
    assert_eq!(class_sources(&p, &nl, "GND").len(), 1);
    assert!(class_sources(&p, &nl, "NONE").is_empty());
    // The class window: kind, origin, members with their wires per sheet, and the class values.
    let d = crate::netlist::net_props::class_detail(&p, &nl, "Fast");
    assert_eq!(d.kind, "Net Class");
    assert_eq!(d.origins, vec!["Parameter Set on A.SchDoc".to_string()]);
    assert_eq!(d.members.len(), 1);
    assert_eq!(d.members[0].net, "VCC");
    assert!(
        d.members[0].sheets.contains(&("A.SchDoc".to_string(), 1)) && d.members[0].sheets.contains(&("B.SchDoc".to_string(), 1)),
        "{:?}",
        d.members
    );
    assert!(d.params.contains(&("Track Width".to_string(), "0.150 mm".to_string())), "{:?}", d.params);
}

#[test]
fn a_pair_is_found_when_both_nets_carry_the_directive() {
    use crate::netlist::net_props::net_pair;
    for (pos, neg) in [("USB_P", "USB_N"), ("D+", "D-"), ("USB_DP", "USB_DM")] {
        let mut s = two_nets(pos, neg);
        s.diff_marks.push(mark(20.0, 10.0));
        s.diff_marks.push(mark(20.0, 30.0));
        let nl = extract(&project_with(s, vec![]), &lib());
        let p = net_pair(&nl, pos).expect("a pair");
        assert!(p.positive, "{pos}");
        assert_eq!(p.partner.as_deref(), Some(neg));
        let n = net_pair(&nl, neg).unwrap();
        assert!(!n.positive);
        assert_eq!(n.partner.as_deref(), Some(pos));
        assert_eq!(p.stem, n.stem);
    }
}

#[test]
fn a_missing_partner_names_the_expected_wires() {
    use crate::netlist::net_props::net_pair;
    // USB_P alone: expects USB_N or USB_M; USB_N exists but carries no directive.
    let mut s = two_nets("USB_P", "USB_N");
    s.diff_marks.push(mark(20.0, 10.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    let p = net_pair(&nl, "USB_P").unwrap();
    assert_eq!(p.partner, None);
    assert_eq!(p.expected, vec!["USB_N".to_string(), "USB_M".to_string()]);
    assert_eq!(p.unmarked.as_deref(), Some("USB_N"), "the matching net has no directive");
    assert!(net_pair(&nl, "USB_N").is_none(), "no directive on USB_N: no pair section");
    // D- alone, nothing matching: expects D+.
    let mut s = two_nets("D-", "GND");
    s.diff_marks.push(mark(20.0, 10.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    let p = net_pair(&nl, "D-").unwrap();
    assert_eq!((p.partner, p.unmarked, p.expected), (None, None, vec!["D+".to_string()]));
    // A net without a pair suffix: a section with no stem and no names.
    let mut s = two_nets("CLOCK", "GND");
    s.diff_marks.push(mark(20.0, 10.0));
    let nl = extract(&project_with(s, vec![]), &lib());
    assert_eq!(net_pair(&nl, "CLOCK"), Some(Default::default()));
}
