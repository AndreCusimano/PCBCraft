//! The editor side of `sheet_geom/highlight.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::{p2, pins_world, Sel, SheetState, View};
use crate::model::*;
pub(crate) use crate::sheet_geom::highlight::*;
use eframe::egui::{Color32, Painter, Pos2, Shape, Stroke};

/// Clears the net highlight of a sheet.
pub(super) fn clear(st: &mut SheetState) {
    st.highlight_net = None;
    st.highlight_pins.clear();
}

/// Click on the schematic at `w`. Ctrl/Cmd+click asks the app for the net of the object under the
/// click: the point of the wire nearest the pointer, the label, or the pin of the part nearest the
/// pointer. A plain click on empty space clears the highlight.
pub(super) fn click(sheet: &Sheet, st: &mut SheetState, w: Pos2, command: bool) {
    if !command {
        if st.sel == Sel::None {
            clear(st);
        }
        return;
    }
    st.pick = match st.sel {
        Sel::Wire(i) => sheet.wires.get(i).and_then(|wire| nearest_on_wire(&wire.points, w)),
        Sel::Label(i) => sheet.labels.get(i).map(|l| p2(l.pos)),
        Sel::Part(i) => sheet
            .parts
            .get(i)
            .and_then(|p| pins_world(sheet, p).into_iter().min_by(|a, b| a.distance(w).total_cmp(&b.distance(w)))),
        _ => None,
    };
}

/// Dims the sheet (everything but the highlighted net) when a net is highlighted. Called after the
/// sheet's objects are drawn, before the net itself (`draw`).
pub(super) fn dim(p: &Painter, st: &SheetState) {
    if st.highlight_net.is_some() {
        p.rect_filled(p.clip_rect(), 0.0, Color32::from_black_alpha(((1.0 - DIM_LEVEL) * 255.0).round() as u8));
    }
}

/// Draws the highlighted net: its wires, its net labels and its pins, in `HL` over the normal drawing.
pub(super) fn draw(p: &Painter, view: &View, sheet: &Sheet, st: &SheetState) {
    let Some(name) = st.highlight_net.as_deref() else { return };
    let seeds = net_seeds(sheet, name, &st.highlight_pins);
    let stroke = Stroke::new(st.zoom.clamp(1.0, 4.0) + 1.5, HL);
    for i in net_wires(sheet, &seeds) {
        let pts: Vec<Pos2> = sheet.wires[i].points.iter().map(|q| view.to_screen(p2(*q))).collect();
        p.add(Shape::line(pts, stroke));
    }
    for l in sheet.labels.iter().filter(|l| l.text == name) {
        p.circle_stroke(view.to_screen(p2(l.pos)), 6.0 * st.zoom.max(1.0), Stroke::new(1.5_f32, HL));
    }
    for q in &st.highlight_pins {
        p.circle_filled(view.to_screen(p2(*q)), 3.0 * st.zoom.max(1.0), HL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(points: &[[f32; 2]]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: points.to_vec(),
        }
    }

    fn sheet_with(wires: Vec<Wire>, junctions: Vec<[f32; 2]>) -> Sheet {
        Sheet {
            wires,
            junctions: junctions.into_iter().map(Junction::at).collect(),
            ..Sheet::default()
        }
    }

    #[test]
    fn a_t_junction_joins_the_wires() {
        // Wire B starts on the middle of wire A: a T.
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[5.0, 0.0], [5.0, 10.0]])], vec![]);
        assert_eq!(wires_connected_to(&s, [0.0, 0.0]), vec![0, 1], "B's corner sits on A, so B is joined to A");
        assert_eq!(wires_connected_to(&s, [5.0, 0.0]), vec![0, 1], "the T point joins both");
        assert_eq!(wires_connected_to(&s, [5.0, 10.0]), vec![0, 1], "B's far end reaches A through the T");
    }

    #[test]
    fn a_crossing_without_a_junction_is_not_connected() {
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[5.0, -5.0], [5.0, 5.0]])], vec![]);
        // A point exactly at the crossing lies on both wires, so it joins them, as a pin there would.
        assert_eq!(wires_connected_to(&s, [5.0, 0.0]), vec![0, 1]);
        assert_eq!(wires_connected_to(&s, [0.0, 0.0]), vec![0], "A is not joined to B");
        assert_eq!(wires_connected_to(&s, [5.0, -5.0]), vec![1], "B is not joined to A");
    }

    #[test]
    fn a_junction_at_a_crossing_joins_it() {
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[5.0, -5.0], [5.0, 5.0]])], vec![[5.0, 0.0]]);
        assert_eq!(wires_connected_to(&s, [0.0, 0.0]), vec![0, 1]);
    }

    #[test]
    fn end_to_end_and_corner_wires_join() {
        // An L: corner (10, 0) is the end of both wires.
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[10.0, 0.0], [10.0, 8.0], [14.0, 8.0]])], vec![]);
        assert_eq!(wires_connected_to(&s, [14.0, 8.0]), vec![0, 1]);
        // Two wires that only share a far-away point do not.
        let far = sheet_with(vec![wire(&[[0.0, 0.0], [1.0, 0.0]]), wire(&[[5.0, 0.0], [6.0, 0.0]])], vec![]);
        assert_eq!(wires_connected_to(&far, [0.0, 0.0]), vec![0]);
    }

    #[test]
    fn net_wires_collects_every_seed() {
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[20.0, 0.0], [30.0, 0.0]])], vec![]);
        assert_eq!(net_wires(&s, &[[0.0, 0.0], [30.0, 0.0]]), vec![0, 1]);
        assert_eq!(net_wires(&s, &[[0.0, 0.0], [0.0, 0.0]]), vec![0], "a repeated seed is listed once");
        assert!(net_wires(&s, &[[99.0, 99.0]]).is_empty());
    }

    #[test]
    fn counterpart_prefers_the_uid_then_the_designator() {
        let items = [(0u64, "R1"), (7, "R2"), (9, "C1")];
        assert_eq!(counterpart_index(9, "R2", &items), Some(2), "the uid wins over the designator");
        assert_eq!(counterpart_index(5, "R2", &items), Some(1), "no uid match: the designator is used");
        assert_eq!(counterpart_index(0, "C1", &items), Some(2), "uid 0 means no link and is never matched");
        assert_eq!(counterpart_index(0, "", &items), None, "an empty designator matches nothing");
        assert_eq!(counterpart_index(3, "U9", &items), None);
    }

    #[test]
    fn a_net_label_names_the_wires_it_touches() {
        let mut s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]]), wire(&[[10.0, 0.0], [10.0, 9.0]])], vec![]);
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [10.0, 9.0],
            text: "VCC".into(),
            style: None,
        });
        assert_eq!(net_name_at(&s, [0.0, 0.0], &[]).as_deref(), Some("VCC"));
        assert_eq!(net_name_at(&s, [50.0, 50.0], &[]), None);
        let pins = vec![("OUT".to_string(), [0.0, 0.0])];
        assert_eq!(net_name_at(&s, [0.0, 0.0], &pins).as_deref(), Some("OUT"), "a netlist pin comes first");
    }

    #[test]
    fn a_ctrl_click_picks_the_point_of_the_wire_or_pin_under_the_pointer() {
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]])], vec![]);
        let mut st = SheetState::new();
        st.sel = Sel::Wire(0);
        click(&s, &mut st, Pos2::new(4.0, 0.6), true);
        assert_eq!(st.pick, Some(Pos2::new(4.0, 0.0)), "the point of the wire nearest the pointer");
        // A plain click on a selected object picks nothing and leaves the highlight alone.
        st.highlight_net = Some("VCC".into());
        click(&s, &mut st, Pos2::new(4.0, 0.6), false);
        assert_eq!(st.highlight_net.as_deref(), Some("VCC"));
        // A plain click on empty space clears it.
        st.sel = Sel::None;
        click(&s, &mut st, Pos2::new(4.0, 0.6), false);
        assert_eq!(st.highlight_net, None);
    }

    #[test]
    fn a_netlist_pin_on_a_wire_names_the_wire_without_a_label() {
        let s = sheet_with(vec![wire(&[[0.0, 0.0], [10.0, 0.0]])], vec![]);
        let pins = vec![("SIG".to_string(), [6.0, 0.0])];
        assert_eq!(net_name_at(&s, [0.0, 0.0], &pins).as_deref(), Some("SIG"));
    }
}
