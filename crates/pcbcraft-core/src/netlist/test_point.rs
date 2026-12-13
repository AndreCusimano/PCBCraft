//! Test points on the schematic (`model::test_point`): a test point part shows the name of the net its pin is on as
//! its comment. The netlist gives a test point component that name as its value (`extract_build`), so the board's
//! comment follows; `sync_values` writes it into the parts, so the sheet, its plots and Properties show it.

use crate::library::Library;
use crate::model::test_point::TEST_POINT;
use crate::model::{DocKind, Project, Workspace};

/// Whether a project has a test point part on one of its schematics.
fn has_test_points(project: &Project) -> bool {
    project
        .docs
        .iter()
        .any(|d| matches!(&d.kind, DocKind::Sheet(s) if s.parts.iter().any(|p| p.symbol == TEST_POINT)))
}

/// Gives every test point part of `project` the name of its pin's net as its value ("" on no net). Returns the
/// documents whose parts changed. Nothing is extracted for a project without test points.
pub fn sync_values(project: &mut Project, lib: &Library) -> Vec<u64> {
    if !has_test_points(project) {
        return vec![];
    }
    let nl = super::extract(project, lib);
    let mut changed = vec![];
    for doc in project.docs.iter_mut() {
        let id = doc.id;
        let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
        let mut touched = false;
        for part in sheet.parts.iter_mut().filter(|p| p.symbol == TEST_POINT && p.uid != 0) {
            // The first instance of the part (a sheet placed more than once has one net per copy).
            let net = nl
                .nets
                .iter()
                .find(|n| n.pins.iter().any(|p| p.doc == id && super::hier::source_uid(p.part_uid) == part.uid))
                .map(|n| n.name.clone())
                .unwrap_or_default();
            if part.value != net {
                part.value = net;
                touched = true;
            }
        }
        if touched {
            changed.push(id);
        }
    }
    changed
}

/// `sync_values` for every project of the workspace; returns the documents that changed.
pub fn sync_workspace(ws: &mut Workspace, lib: &Library) -> Vec<u64> {
    ws.projects.iter_mut().flat_map(|p| sync_values(p, lib)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_point::{TpShape, TpSpec, DEFAULT_FOOTPRINT};
    use crate::model::{Document, NetLabel, Part, Pcb, Sheet, Wire};
    use crate::netlist::eco;
    use crate::units::Nm;

    fn lib() -> Library {
        Library::open(std::env::temp_dir().join("pcbcraft-test-point-tests-unused"), false)
    }

    fn part(symbol: &str, des: &str, uid: u64, pos: [f32; 2]) -> Part {
        Part {
            uid,
            symbol: symbol.into(),
            pos,
            designator: des.into(),
            value: "10k".into(),
            ..Default::default()
        }
    }

    fn wire(pts: &[[f32; 2]]) -> Wire {
        Wire {
            points: pts.to_vec(),
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        }
    }

    /// R1 (pin 1 at (80, 100), pin 2 at (120, 100)) and TP1 with its pin at (140, 100); `joined` puts a wire from R1.2
    /// to the test point, with the label SIG on it.
    fn project(joined: bool) -> Project {
        let mut s = Sheet {
            parts: vec![
                part("Resistor", "R1", 1, [100.0, 100.0]),
                Part {
                    value: String::new(),
                    ..part(TEST_POINT, "TP1", 2, [140.0, 100.0])
                },
            ],
            ..Sheet::default()
        };
        if joined {
            s.wires.push(wire(&[[120.0, 100.0], [140.0, 100.0]]));
            s.labels.push(NetLabel {
                pos: [130.0, 100.0],
                text: "SIG".into(),
                rot: 0,
                locked: false,
                style: None,
            });
        }
        s.ensure_defs();
        Project {
            docs: vec![Document {
                id: 7,
                name: "A.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(s)),
            }],
            ..Project::new("T.PrjPcb".into())
        }
    }

    fn tp_value(p: &Project) -> String {
        match &p.docs[0].kind {
            DocKind::Sheet(s) => s.parts[1].value.clone(),
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_shown_net_name_follows_the_wire_on_the_pin() {
        let lib = lib();
        let mut p = project(false);
        assert!(sync_values(&mut p, &lib).is_empty(), "on no net: no name, nothing changes");
        assert_eq!(tp_value(&p), "");
        let mut p = project(true);
        assert_eq!(sync_values(&mut p, &lib), vec![7]);
        assert_eq!(tp_value(&p), "SIG");
        assert!(sync_values(&mut p, &lib).is_empty(), "in step: nothing to do");
        // The label renamed: the test point follows.
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.labels[0].text = "PROBE".into();
        }
        sync_values(&mut p, &lib);
        assert_eq!(tp_value(&p), "PROBE");
        // A typed value does not stick: it is the net's name again.
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.parts[1].value = "typed".into();
        }
        sync_values(&mut p, &lib);
        assert_eq!(tp_value(&p), "PROBE");
    }

    #[test]
    fn the_netlist_lists_a_test_point_with_its_net_as_value_and_the_default_footprint() {
        let nl = crate::netlist::extract(&project(true), &lib());
        let c = nl.components.iter().find(|c| c.designator == "TP1").expect("the test point is a component");
        assert_eq!(c.value, "SIG", "the stale value of the part is not used");
        assert_eq!(c.footprint, DEFAULT_FOOTPRINT);
    }

    /// Update PCB on an empty board: the board test points of the project.
    fn updated_board(p: &Project) -> Pcb {
        let lib = lib();
        let nl = crate::netlist::extract(p, &lib);
        let mut pcb = Pcb::default();
        let changes = eco::diff(&nl, &pcb);
        eco::apply(&mut pcb, &changes, &nl, &lib);
        pcb
    }

    #[test]
    fn update_pcb_creates_a_one_pad_test_point_on_its_net() {
        let pcb = updated_board(&project(true));
        let f = pcb.footprints.iter().find(|f| f.designator == "TP1").expect("TP1 on the board");
        assert_eq!(f.footprint, DEFAULT_FOOTPRINT);
        assert_eq!(f.sch_uid, 2, "linked to its part");
        assert!(!f.bottom, "on top by default");
        assert_eq!(f.comment, "SIG");
        let def = pcb.def_of(f).expect("its definition is on the board");
        assert_eq!(def.pads.len(), 1);
        assert_eq!(def.pads[0].size, [Nm::from_mm(1.0); 2]);
        assert!(!def.pads[0].paste);
        let net = pcb.pad_net(f, "1");
        assert_eq!(pcb.net(net).map(|n| n.name.as_str()), Some("SIG"));
        // Its pad is a test point of the report.
        let report = crate::output::testpoints::report(&pcb);
        assert!(
            report
                .rows
                .iter()
                .any(|r| r.designator == "TP1" && r.net == "SIG" && r.side == "Top" && (r.probe_mm - 1.0).abs() < 1e-9),
            "{report:?}"
        );
        // A second Update PCB has nothing to change.
        let nl = crate::netlist::extract(&project(true), &lib());
        assert!(eco::diff(&nl, &pcb).is_empty(), "{:?}", eco::diff(&nl, &pcb));
    }

    #[test]
    fn a_shape_chosen_on_the_board_is_kept_by_the_next_update() {
        let mut p = project(true);
        let mut pcb = updated_board(&p);
        let uid = 55;
        let k = pcb.footprints.iter().position(|f| f.designator == "TP1").unwrap();
        pcb.footprints[k].uid = uid;
        p.docs.push(Document {
            id: 9,
            name: "B.PcbDoc".into(),
            kind: DocKind::Pcb(Box::new(pcb)),
        });
        let rect = TpSpec {
            shape: TpShape::Rect,
            w: 1.5,
            h: 0.8,
        }
        .def();
        let name = rect.name.clone();
        crate::library_ops::switch_footprint(&mut p, 9, uid, rect).expect("switched");
        let DocKind::Pcb(pcb) = &p.docs[1].kind else { unreachable!() };
        let f = &pcb.footprints[k];
        assert_eq!(f.footprint, name);
        assert_eq!(pcb.def_of(f).unwrap().pads[0].size, [Nm::from_mm(1.5), Nm::from_mm(0.8)]);
        let nl = crate::netlist::extract(&p, &lib());
        assert!(eco::diff(&nl, pcb).is_empty(), "the part took the board's footprint: {:?}", eco::diff(&nl, pcb));
        // Flipped to the bottom, saved and opened again: the shape, the size and the side are kept.
        let DocKind::Pcb(pcb) = &mut p.docs[1].kind else { unreachable!() };
        pcb.footprints[k].bottom = true;
        let ws = crate::model::Workspace {
            name: "W".into(),
            projects: vec![p],
            next_id: 100,
            format: crate::model::WORKSPACE_FORMAT,
        };
        let back = crate::model::workspace_from_json(&serde_json::to_string(&ws).unwrap()).expect("opens");
        let DocKind::Pcb(pcb) = &back.projects[0].docs[1].kind else { unreachable!() };
        let f = &pcb.footprints[k];
        assert_eq!(f.footprint, name);
        assert!(f.bottom);
        assert_eq!(pcb.def_of(f).unwrap().pads[0].size, [Nm::from_mm(1.5), Nm::from_mm(0.8)]);
        let DocKind::Sheet(s) = &back.projects[0].docs[0].kind else { unreachable!() };
        assert_eq!(s.parts[1].footprint, name, "the part keeps the board's footprint");
        let report = crate::output::testpoints::report(pcb);
        assert!(
            report
                .rows
                .iter()
                .any(|r| r.designator == "TP1" && r.side == "Bottom" && (r.probe_mm - 1.5).abs() < 1e-9),
            "{report:?}"
        );
        // A board without its copy of the definition makes it again from the name.
        let mut bare = (**pcb).clone();
        bare.fp_defs.clear();
        bare.ensure_defs();
        assert_eq!(bare.def_of(&bare.footprints[k]).unwrap().pads[0].size, [Nm::from_mm(1.5), Nm::from_mm(0.8)]);
    }

    /// The board texts of `f` on `layer` (placeholders filled in).
    fn texts_on(pcb: &Pcb, layer: crate::model::Layer) -> Vec<String> {
        crate::pcb_geom::fp_texts::on_layer(pcb, layer).into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn update_pcb_hides_the_designator_and_writes_the_net_name_on_the_overlay_of_its_side() {
        use crate::model::Layer;
        let mut pcb = updated_board(&project(true));
        let f = pcb.footprints.iter().find(|f| f.designator == "TP1").unwrap().clone();
        let def = pcb.def_of(&f).unwrap();
        assert!(!def.show_designator, "the designator is hidden on the board");
        assert!(crate::pcb_geom::text_style::designator_plate(&f, def).is_none(), "no designator drawn");
        assert_eq!(texts_on(&pcb, Layer::TopOverlay), vec!["SIG".to_string()], "the net name on the top overlay");
        assert!(texts_on(&pcb, Layer::BottomOverlay).is_empty());
        // Flipped: on the bottom overlay.
        pcb.footprints.iter_mut().for_each(|f| f.bottom = true);
        assert!(texts_on(&pcb, Layer::TopOverlay).is_empty());
        assert_eq!(texts_on(&pcb, Layer::BottomOverlay), vec!["SIG".to_string()]);
    }

    #[test]
    fn update_pcb_keeps_the_texts_the_user_chose_on_the_board() {
        use crate::model::Layer;
        let lib = lib();
        let mut p = project(true);
        let mut pcb = updated_board(&p);
        // The user shows the designator and drops the net name text of the test point footprint.
        let name = pcb.footprints[pcb.footprints.iter().position(|f| f.designator == "TP1").unwrap()]
            .footprint
            .clone();
        let def = pcb.fp_defs.get_mut(&name).unwrap();
        def.show_designator = true;
        def.texts.clear();
        // A second test point on the sheet, then Update PCB again.
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.parts.push(Part {
                value: String::new(),
                ..part(TEST_POINT, "TP2", 3, [300.0, 100.0])
            });
        }
        let nl = crate::netlist::extract(&p, &lib);
        let changes = eco::diff(&nl, &pcb);
        assert!(!changes.is_empty(), "TP2 is new");
        eco::apply(&mut pcb, &changes, &nl, &lib);
        assert!(pcb.footprints.iter().any(|f| f.designator == "TP2"));
        let def = pcb.fp_defs.get(&name).unwrap();
        assert!(def.show_designator, "the designator stays shown");
        assert!(def.texts.is_empty(), "the net name stays off");
        assert!(texts_on(&pcb, Layer::TopOverlay).is_empty());
    }

    #[test]
    fn a_test_point_already_on_a_board_keeps_its_texts() {
        // A board made before the defaults: its copy of the definition shows the designator and has no net name text.
        let mut pcb = updated_board(&project(true));
        for d in pcb.fp_defs.values_mut() {
            d.show_designator = true;
            d.texts.clear();
        }
        let json = serde_json::to_string(&pcb).unwrap();
        let mut back: Pcb = serde_json::from_str(&json).unwrap();
        back.ensure_defs();
        let f = back.footprints.iter().find(|f| f.designator == "TP1").unwrap();
        let def = back.def_of(f).unwrap();
        assert!(def.show_designator && def.texts.is_empty(), "opened and filled in: unchanged");
    }
}
