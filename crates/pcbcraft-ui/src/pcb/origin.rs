//! The editor side of `pcb_geom/origin.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::edit::{center_on, push_undo};
use super::geom::{fp_bbox, pads_world};
use super::highlight::net_bbox;
use super::{PView, PcbSel, PcbState};
use crate::model::{NetId, Pcb};
pub(crate) use crate::pcb_geom::origin::*;
use crate::sheet::p2;
use crate::units::Pt;
use crate::units::{pt_from_mm_f32, pt_mm, Nm};
use eframe::egui::{pos2, vec2, DragValue, Key, Painter, Pos2, Response, Stroke, Ui};

/// Edits a board point shown as X and Y relative to the display origin `o` (from `display_origin`),
/// with Y up. The DragValues show mm or mil; the stored point changes only when a value is edited.
pub fn edit_xy(ui: &mut Ui, o: Pt, p: &mut Pt, mm: bool) -> bool {
    let mut changed = false;
    let mut shown = if mm { (p[0] - o[0]).mm() } else { (p[0] - o[0]).mm() / 0.0254 };
    let r = ui.add(
        DragValue::new(&mut shown)
            .speed(if mm { 0.05 } else { 2.0 })
            .suffix(if mm { " mm" } else { " mil" }),
    );
    if r.changed() {
        p[0] = o[0] + Nm::from_mm_f32(if mm { shown } else { shown * 0.0254 });
        changed = true;
    }
    let mut shown = if mm { (o[1] - p[1]).mm() } else { (o[1] - p[1]).mm() / 0.0254 };
    let r = ui.add(
        DragValue::new(&mut shown)
            .speed(if mm { 0.05 } else { 2.0 })
            .suffix(if mm { " mm" } else { " mil" }),
    );
    if r.changed() {
        p[1] = o[1] - Nm::from_mm_f32(if mm { shown } else { shown * 0.0254 });
        changed = true;
    }
    changed
}

/// Edit > Origin > Reset: one undo step, and only when the origin was set.
pub fn reset_undoable(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if !pcb.origin_set {
        return false;
    }
    push_undo(pcb, st);
    reset_origin(pcb)
}

/// Edit > Origin > Set: the next click on the board sets the origin.
pub fn begin_set(st: &mut PcbState) {
    st.pending_origin = true;
}

/// Sets the origin from a snapped board point of a click (one undo step). Ends the pending mode.
fn click_set(pcb: &mut Pcb, st: &mut PcbState, p: Pos2) -> bool {
    st.pending_origin = false;
    let pt = pt_from_mm_f32([p.x, p.y]);
    if pcb.origin_set && pcb.origin == pt {
        return false;
    }
    push_undo(pcb, st);
    set_origin(pcb, pt)
}

/// Click handling while the origin waits for a click; the board tools get no click then.
/// Returns true when the origin changed.
pub(super) fn place_input(pcb: &mut Pcb, st: &mut PcbState, ui: &Ui, resp: &Response, hover_snap: Option<Pos2>) -> bool {
    if !st.pending_origin {
        return false;
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) || resp.secondary_clicked() {
        st.pending_origin = false;
        return false;
    }
    match hover_snap {
        Some(p) if resp.clicked() => click_set(pcb, st, p),
        _ => false,
    }
}

/// The origin marker: a cross with a circle at the display origin. Smaller while the origin is the
/// board's corner (not set), so the zero of the coordinates is visible there too.
pub(super) fn draw(painter: &Painter, pv: &PView, pcb: &Pcb) {
    let c = pv.s(p2(pt_mm(display_origin(pcb))));
    let s = Stroke::new(1.5_f32, MARK_COLOR);
    let (arm, up, r) = if pcb.origin_set { (8.0, 8.0, 5.0) } else { (5.0, 5.0, 3.0) };
    painter.line_segment([c - vec2(arm, 0.0), c + vec2(arm, 0.0)], s);
    painter.line_segment([c - vec2(0.0, up), c + vec2(0.0, up)], s);
    painter.circle_stroke(c, r, s);
}

/// Shows the 2D board: the jumps move the view there, so a 3D view is left.
fn show_2d(st: &mut PcbState) {
    st.view3d = false;
}

/// Centres the view on board point (`x`, `y`), in board millimetres.
pub fn jump_location(st: &mut PcbState, pcb: &Pcb, x: f32, y: f32) {
    show_2d(st);
    center_on(st, pcb, pos2(x, y));
}

/// Selects the footprint `designator` and centres the view on it. Returns its index.
pub fn jump_component(st: &mut PcbState, pcb: &Pcb, designator: &str) -> Result<usize, String> {
    let i = find_fp(pcb, designator)?;
    jump_footprint(st, pcb, i);
    Ok(i)
}

/// Selects footprint `i` and centres the view on it (Edit > Jump > Component on the selection).
pub fn jump_footprint(st: &mut PcbState, pcb: &Pcb, i: usize) {
    st.sel = PcbSel::Fp(i);
    show_2d(st);
    center_on(st, pcb, fp_bbox(pcb, &pcb.footprints[i]).center());
}

/// Selects the pad `pad` (pad number) of the footprint `designator`, centres the view on it and returns
/// the pad's board position in millimetres.
pub fn jump_pad(st: &mut PcbState, pcb: &Pcb, designator: &str, pad: &str) -> Result<Pos2, String> {
    let i = find_fp(pcb, designator)?;
    let f = &pcb.footprints[i];
    let def = pcb.def_of(f).ok_or_else(|| format!("{designator} has no footprint definition"))?;
    let k = def
        .pads
        .iter()
        .position(|p| p.number == pad)
        .ok_or_else(|| format!("{designator} has no pad {pad}"))?;
    let at = pads_world(pcb, f)[k];
    st.sel = PcbSel::Pad(i, k);
    show_2d(st);
    center_on(st, pcb, at);
    Ok(at)
}

/// Highlights net `name` and zooms to its copper (the next frame fits the view to the box).
pub fn jump_net(st: &mut PcbState, pcb: &Pcb, name: &str) -> Result<NetId, String> {
    let net = pcb.net_by_name(name).ok_or_else(|| format!("The board has no net called {name}"))?;
    let bb = net_bbox(pcb, net).ok_or_else(|| format!("Net {name} has no copper yet"))?;
    show_2d(st);
    st.highlight_net = Some(net);
    st.focus_rect = Some(bb);
    Ok(net)
}

/// The net of the selected object: a footprint's first netted pad, or a track's or via's net.
pub fn selection_net(pcb: &Pcb, st: &PcbState) -> Option<NetId> {
    let net = match st.sel {
        PcbSel::Fp(i) => pcb.footprints.get(i)?.pad_nets.iter().map(|(_, n)| *n).find(|n| !n.is_none()),
        PcbSel::Track(i) => Some(pcb.tracks.get(i)?.net),
        PcbSel::Via(i) => Some(pcb.vias.get(i)?.net),
        _ => None,
    };
    net.filter(|n| !n.is_none())
}

/// Edit > Jump > Net: highlights and zooms to the net of the selection.
pub fn jump_selection_net(st: &mut PcbState, pcb: &Pcb) -> Result<NetId, String> {
    let net = selection_net(pcb, st).ok_or("Select a component, track or via on a net first")?;
    let name = pcb.net(net).map(|n| n.name.clone()).unwrap_or_default();
    jump_net(st, pcb, &name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb_with_nets;
    use eframe::egui::pos2;

    fn board_point(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// The board point under the centre of the view, in mm.
    fn centre_world(st: &PcbState) -> Pos2 {
        let v = (st.last_rect.center() - st.last_rect.min - st.offset) / st.zoom;
        pos2(v.x, v.y)
    }

    /// An 80 x 60 mm rectangle (y down: the bottom-left corner is (0, 60)), origin not set.
    fn board_80x60() -> Pcb {
        let mut pcb = demo_pcb_with_nets();
        pcb.board_w = Nm::from_mm(80.0);
        pcb.board_h = Nm::from_mm(60.0);
        pcb.outline = None;
        pcb.origin = [Nm::ZERO; 2];
        pcb.origin_set = false;
        pcb
    }

    #[test]
    fn to_user_and_from_user_round_trip() {
        let mut pcb = board_80x60();
        for set in [false, true] {
            for origin in [board_point(0.0, 0.0), board_point(12.5, 3.25), board_point(79.999999, 0.001)] {
                pcb.origin = origin;
                pcb.origin_set = set;
                for p in [board_point(0.0, 0.0), board_point(40.0, 30.0), [Nm(1), Nm(-7)], board_point(12.345678, 59.9)] {
                    let (x, y) = to_user(&pcb, p);
                    assert_eq!(from_user(&pcb, x, y), p, "round trip of {p:?} with origin {origin:?} set {set}");
                }
            }
        }
    }

    #[test]
    fn unset_origin_is_the_bottom_left_corner_with_y_up() {
        let pcb = board_80x60();
        assert_eq!(display_origin(&pcb), board_point(0.0, 60.0), "the bottom-left corner in board y-down nm");
        assert_eq!(to_user(&pcb, board_point(0.0, 60.0)), (0.0, 0.0), "bottom-left shows (0, 0)");
        assert_eq!(to_user(&pcb, board_point(80.0, 0.0)), (80.0, 60.0), "top-right shows (80, 60)");
        assert_eq!(to_user(&pcb, board_point(10.0, 55.0)), (10.0, 5.0), "a point near the bottom edge is near zero");
        assert_eq!(cursor_user(&pcb, pos2(80.0, 0.0)), pos2(80.0, 60.0));
        assert_eq!(cursor_user(&pcb, pos2(0.0, 60.0)), pos2(0.0, 0.0));
    }

    #[test]
    fn polygon_outline_uses_its_own_bottom_left_corner() {
        let mut pcb = board_80x60();
        // An L-shaped board whose lowest-left point is (5, 10) in board coordinates: its bottom
        // edge is the largest y, here 50.
        pcb.set_outline(vec![
            board_point(5.0, 10.0),
            board_point(30.0, 10.0),
            board_point(30.0, 30.0),
            board_point(60.0, 30.0),
            board_point(60.0, 50.0),
            board_point(5.0, 50.0),
        ])
        .unwrap();
        assert_eq!(display_origin(&pcb), board_point(5.0, 50.0));
        assert_eq!(to_user(&pcb, board_point(5.0, 50.0)), (0.0, 0.0));
        assert_eq!(to_user(&pcb, board_point(5.0, 10.0)), (0.0, 40.0));
    }

    #[test]
    fn set_origin_shows_coordinates_from_the_picked_point() {
        let mut pcb = board_80x60();
        assert!(set_origin(&mut pcb, board_point(10.0, 5.0)));
        assert!(pcb.origin_set);
        assert_eq!(display_origin(&pcb), board_point(10.0, 5.0));
        assert_eq!(to_user(&pcb, board_point(10.0, 5.0)), (0.0, 0.0));
        assert_eq!(to_user(&pcb, board_point(20.0, 3.0)), (10.0, 2.0), "y grows up from the origin");
        assert_eq!(from_user(&pcb, 0.0, 0.0), board_point(10.0, 5.0));
        assert_eq!(cursor_user(&pcb, pos2(20.0, 3.0)), pos2(10.0, 2.0));
        assert!(!set_origin(&mut pcb, board_point(10.0, 5.0)), "the same point changes nothing");
    }

    #[test]
    fn reset_puts_the_origin_back_at_the_bottom_left_corner() {
        let mut pcb = board_80x60();
        assert!(!reset_origin(&mut pcb), "resetting an unset origin changes nothing");
        assert!(set_origin(&mut pcb, board_point(3.0, 4.0)));
        assert!(reset_origin(&mut pcb));
        assert!(!pcb.origin_set);
        assert_eq!(display_origin(&pcb), board_point(0.0, 60.0));
    }

    #[test]
    fn set_and_reset_are_one_undo_step_each() {
        let mut pcb = board_80x60();
        let mut st = PcbState::new();
        begin_set(&mut st);
        assert!(st.pending_origin);
        assert!(click_set(&mut pcb, &mut st, pos2(20.0, 15.0)));
        assert!(!st.pending_origin, "one click ends the pending mode");
        assert!(pcb.origin_set);
        assert_eq!(pcb.origin, board_point(20.0, 15.0));
        assert_eq!(st.undo.len(), 1, "setting the origin is one undo step");
        assert!(reset_undoable(&mut pcb, &mut st));
        assert!(!pcb.origin_set);
        assert_eq!(st.undo.len(), 2, "reset is one undo step");
        assert!(!reset_undoable(&mut pcb, &mut st), "reset of an unset origin does nothing");
        assert_eq!(st.undo.len(), 2);
        // The snapshot before the reset has the origin set.
        assert_eq!(st.undo.last().map(|b| (b.origin_set, b.origin)), Some((true, board_point(20.0, 15.0))));
    }

    #[test]
    fn format_5_files_migrate_the_origin_flag() {
        // A format 5 board: the origin was stored as (x, y) with (0, 0) meaning "the corner".
        let mut pcb = board_80x60();
        pcb.origin = [Nm::ZERO; 2];
        for (origin, set) in [(board_point(0.0, 0.0), false), (board_point(10.0, 5.0), true)] {
            let mut v = serde_json::to_value(&pcb).unwrap();
            let obj = v.as_object_mut().unwrap();
            obj.remove("origin_set");
            obj.insert("origin".into(), serde_json::to_value(origin).unwrap());
            crate::model::migrate_pcb_v5_v6(&mut v);
            let back: Pcb = serde_json::from_value(v).unwrap();
            assert_eq!(back.origin_set, set, "format 5 origin {origin:?}");
            assert_eq!(back.origin, origin);
            if set {
                assert_eq!(to_user(&back, board_point(10.0, 5.0)), (0.0, 0.0), "the kept origin is still the zero");
            } else {
                assert_eq!(to_user(&back, board_point(0.0, 60.0)), (0.0, 0.0), "the old default is the bottom-left corner");
            }
        }
    }

    #[test]
    fn jump_location_centres_the_view() {
        let pcb = demo_pcb_with_nets();
        let mut st = PcbState::new();
        st.view3d = true;
        jump_location(&mut st, &pcb, 10.0, 20.0);
        assert!(!st.view3d, "a jump shows the 2D board");
        let c = centre_world(&st);
        assert!((c.x - 10.0).abs() < 1e-3 && (c.y - 20.0).abs() < 1e-3, "centre is {c:?}");
    }

    #[test]
    fn jump_component_selects_and_centres() {
        let pcb = demo_pcb_with_nets();
        let mut st = PcbState::new();
        let i = jump_component(&mut st, &pcb, "r1").expect("R1 is on the demo board (case ignored)");
        assert_eq!(st.sel, PcbSel::Fp(i));
        assert_eq!(pcb.footprints[i].designator, "R1");
        let c = centre_world(&st);
        let want = fp_bbox(&pcb, &pcb.footprints[i]).center();
        assert!((c - want).length() < 1e-3, "centre {c:?} is not on R1 {want:?}");
        assert!(jump_component(&mut st, &pcb, "NOPE").is_err());
    }

    #[test]
    fn jump_pad_selects_the_pad_and_centres_on_it() {
        let pcb = demo_pcb_with_nets();
        let mut st = PcbState::new();
        let at = jump_pad(&mut st, &pcb, "R1", "1").expect("R1 has pad 1");
        let i = pcb.footprints.iter().position(|f| f.designator == "R1").unwrap();
        assert!(matches!(st.sel, PcbSel::Pad(fi, _) if fi == i));
        assert!((centre_world(&st) - at).length() < 1e-3);
        assert!(jump_pad(&mut st, &pcb, "R1", "99").is_err(), "an unknown pad is an error");
        assert!(jump_pad(&mut st, &pcb, "NOPE", "1").is_err(), "an unknown component is an error");
    }

    #[test]
    fn jump_net_highlights_and_zooms_to_its_box() {
        let pcb = demo_pcb_with_nets();
        let mut st = PcbState::new();
        st.view3d = true;
        let gnd = pcb.net_by_name("GND").expect("the demo board has GND");
        let net = jump_net(&mut st, &pcb, "GND").expect("GND has copper");
        assert_eq!(net, gnd);
        assert_eq!(st.highlight_net, Some(gnd));
        assert_eq!(st.focus_rect, net_bbox(&pcb, gnd), "the view is set to the net's box");
        assert!(!st.view3d);
        assert!(jump_net(&mut st, &pcb, "NO_SUCH_NET").is_err());
    }

    #[test]
    fn jump_selection_net_uses_the_selected_object() {
        let pcb = demo_pcb_with_nets();
        let mut st = PcbState::new();
        assert!(jump_selection_net(&mut st, &pcb).is_err(), "nothing selected");
        // A footprint's first netted pad: R1 pad 1 is on VCC.
        let r1 = pcb.footprints.iter().position(|f| f.designator == "R1").unwrap();
        st.sel = PcbSel::Fp(r1);
        let vcc = pcb.net_by_name("VCC").unwrap();
        assert_eq!(selection_net(&pcb, &st), Some(vcc));
        assert_eq!(jump_selection_net(&mut st, &pcb), Ok(vcc));
        assert_eq!(st.highlight_net, Some(vcc));
    }
}
