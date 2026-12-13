//! The flag shape of schematic sheet entries and ports, shared by the canvas and the print: a yellow body with a red
//! outline and a red name. Its length follows the name (its text width plus padding) unless it was stretched; its ends
//! (tips) show the direction of the signal. Pure geometry in sheet units, plus the canvas painter.

use super::geom::rot_v;
use crate::model::{EntrySide, PortIo, Sheet, SheetEntry, SheetSymbol};
use emath::vec2;

/// Padding either side of a name inside its flag (sheet units).
pub const PAD: f32 = 2.0;
/// Text size of an entry name and of a port name when its style does not say otherwise.
pub const ENTRY_TEXT: f32 = 7.0;
pub const PORT_TEXT: f32 = 8.0;
/// Fill of a flag (yellow), and the outline and name colour (red).
pub const FILL: [u8; 3] = [0xff, 0xf3, 0xa0];
pub const RED: [u8; 3] = [0xc8, 0x10, 0x10];

/// Width of `name` in sheet units at text size `size`, in the stroke font the plots use.
pub fn text_width(name: &str, size: f32) -> f32 {
    crate::output::plot::font::width_em(name) as f32 * size
}

/// The shortest flag that holds `name`: its text width plus padding on both sides.
pub fn flag_len(name: &str, size: f32) -> f32 {
    text_width(name, size) + 2.0 * PAD
}

/// `x` rounded up to a whole grid step.
pub fn snap_up(x: f32, grid: f32) -> f32 {
    let g = grid.max(1.0);
    (x / g).ceil() * g
}

/// Tips (near end at the hot point, far end) of an entry's flag: an input points into the sheet (the far end), an
/// output points out at the edge (the hot point), a bidirectional entry has both, an unspecified one is straight.
pub fn entry_tips(io: PortIo) -> (bool, bool) {
    match io {
        PortIo::Unspecified => (false, false),
        PortIo::Input => (false, true),
        PortIo::Output => (true, false),
        PortIo::Bidirectional => (true, true),
    }
}

/// Tips of a port's body: an input points at the connection (the hot point), an output points away from it.
pub fn port_tips(io: PortIo) -> (bool, bool) {
    match io {
        PortIo::Unspecified => (false, false),
        PortIo::Input => (true, false),
        PortIo::Output => (false, true),
        PortIo::Bidirectional => (true, true),
    }
}

/// The tips of a port connected at its far end: the same tips with the near and the far end exchanged.
pub fn swap_tips(t: (bool, bool)) -> (bool, bool) {
    (t.1, t.0)
}

/// The outline of a flag. `base` is the hot point at the near end, `dir` the unit vector from it into the flag, `len`
/// the length and `half` half the height. A tip is a point at its end; a straight end is a square corner pair.
pub fn flag_points(base: [f32; 2], dir: [f32; 2], len: f32, half: f32, tips: (bool, bool)) -> Vec<[f32; 2]> {
    let perp = [-dir[1] * half, dir[0] * half];
    let tip = half.min(len * 0.5);
    // Offset `d` along the flag and `s` (-1, 0, 1) across it.
    let pt = |d: f32, s: f32| [base[0] + dir[0] * d + perp[0] * s, base[1] + dir[1] * d + perp[1] * s];
    let (near, far) = tips;
    let mut out = Vec::with_capacity(6);
    if near {
        out.push(pt(0.0, 0.0));
        out.push(pt(tip, 1.0));
    } else {
        out.push(pt(0.0, 1.0));
    }
    if far {
        out.push(pt(len - tip, 1.0));
        out.push(pt(len, 0.0));
        out.push(pt(len - tip, -1.0));
    } else {
        out.push(pt(len, 1.0));
        out.push(pt(len, -1.0));
    }
    out.push(if near { pt(tip, -1.0) } else { pt(0.0, -1.0) });
    out
}

/// The length a drag to the pointer `to` gives a flag that starts at `origin` and runs along `dir`: the projection of
/// the pointer on `dir`, never shorter than `min`.
pub fn len_to_pointer(origin: [f32; 2], dir: [f32; 2], to: [f32; 2], min: f32) -> f32 {
    ((to[0] - origin[0]) * dir[0] + (to[1] - origin[1]) * dir[1]).max(min)
}

/// A flag whose length is set by its handle: a port's width, or an entry's length on its sheet symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LenTarget {
    /// The far end of a port: its width.
    Port(usize),
    /// The connection end of a port: moves the connection point and shortens or lengthens from that side.
    PortNear(usize),
    Entry(usize, usize),
}

/// The length of a port's flag as drawn: its width, never shorter than its name needs.
pub fn port_len(width: f32, name: &str) -> f32 {
    width.max(flag_len(name, PORT_TEXT))
}

/// The length of an entry's flag as drawn: its own length, never shorter than its name needs.
pub fn entry_len(len: Option<f32>, name: &str) -> f32 {
    len.unwrap_or(0.0).max(flag_len(name, ENTRY_TEXT))
}

/// The unit direction of a port's body (rot 0 points right).
pub fn port_dir(rot: u8) -> [f32; 2] {
    let v = rot_v(vec2(1.0, 0.0), rot);
    [v.x, v.y]
}

/// The unit vector from an edge of a sheet symbol into the symbol.
pub fn inward(side: EntrySide) -> [f32; 2] {
    match side {
        EntrySide::Left => [1.0, 0.0],
        EntrySide::Right => [-1.0, 0.0],
        EntrySide::Top => [0.0, 1.0],
        EntrySide::Bottom => [0.0, -1.0],
    }
}

/// The flag of entry `e` of sheet symbol `s` in sheet units: its outline, and the middle where its name sits. The flag
/// runs inward from the hot point on the edge, as long as `entry_len` and one grid step high (at least the text).
pub fn entry_flag(s: &SheetSymbol, e: &SheetEntry, grid: f32) -> (Vec<[f32; 2]>, [f32; 2]) {
    let q = e.point(s);
    let inn = inward(e.side);
    let len = entry_len(e.len, &e.name);
    let half = grid.max(ENTRY_TEXT + 2.0) * 0.5;
    let pts = flag_points(q, inn, len, half, entry_tips(e.io));
    (pts, [q[0] + inn[0] * len * 0.5, q[1] + inn[1] * len * 0.5])
}

/// The sheet after dragging the handle of a flag to the snapped pointer `to`. A port's width follows the pointer along
/// its body; the connection point stays. An entry's length follows the pointer along its flag from the hot point on
/// the edge, which stays. Neither goes below its name's length.
pub fn drag_length(sheet: &Sheet, t: LenTarget, to: [f32; 2]) -> Sheet {
    let mut out = sheet.clone();
    match t {
        LenTarget::Port(i) => {
            if let Some(p) = out.ports.get_mut(i) {
                let min = flag_len(&p.name, PORT_TEXT);
                p.width = len_to_pointer(p.pos, port_dir(p.rot), to, min);
            }
        }
        LenTarget::PortNear(i) => {
            if let Some(p) = sheet.ports.get(i) {
                // The far end stays; the connection point follows the pointer along the body, grid steps.
                let far = super::obj_point::port_far_end(p);
                let dir = port_dir(p.rot);
                let min = flag_len(&p.name, PORT_TEXT);
                let w = len_to_pointer([far.x, far.y], [-dir[0], -dir[1]], to, min);
                if let Some(x) = out.ports.get_mut(i) {
                    x.width = w;
                    x.pos = [far.x - dir[0] * w, far.y - dir[1] * w];
                }
            }
        }
        LenTarget::Entry(si, ei) => {
            if let Some(s) = sheet.sheet_symbols.get(si) {
                if let Some(e) = s.entries.get(ei) {
                    let q = e.point(s);
                    let dir = inward(e.side);
                    // An entry's flag is at least two grid steps long, and never shorter than its name.
                    let min = flag_len(&e.name, ENTRY_TEXT).max(2.0 * sheet.grid.max(1.0));
                    let len = len_to_pointer(q, dir, to, min);
                    if let Some(x) = out.sheet_symbols.get_mut(si).and_then(|s| s.entries.get_mut(ei)) {
                        x.len = Some(len);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Port;
    use emath::pos2;

    /// The x coordinate of the tip-most point: the one furthest along `dir`.
    fn tip_along(pts: &[[f32; 2]], dir: [f32; 2]) -> [f32; 2] {
        *pts.iter()
            .max_by(|a, b| (a[0] * dir[0] + a[1] * dir[1]).total_cmp(&(b[0] * dir[0] + b[1] * dir[1])))
            .unwrap()
    }

    #[test]
    fn flag_len_is_the_text_plus_padding_and_grows_with_the_name() {
        let short = flag_len("A", ENTRY_TEXT);
        let long = flag_len("VCC_CORE_3V3", ENTRY_TEXT);
        assert!((short - (text_width("A", ENTRY_TEXT) + 2.0 * PAD)).abs() < 1e-4);
        assert!(long > short + 20.0, "a longer name gives a longer flag");
        assert!((long - (text_width("VCC_CORE_3V3", ENTRY_TEXT) + 4.0)).abs() < 1e-4);
    }

    #[test]
    fn snap_up_rounds_to_the_next_grid_step() {
        assert_eq!(snap_up(31.0, 10.0), 40.0);
        assert_eq!(snap_up(30.0, 10.0), 30.0);
        assert_eq!(snap_up(0.5, 10.0), 10.0);
    }

    #[test]
    fn port_width_follows_the_name_and_never_shrinks_below_it() {
        let long = "ENABLE_BUS";
        let need = flag_len(long, PORT_TEXT);
        assert_eq!(port_len(10.0, long), need, "a short width grows to the name");
        assert_eq!(port_len(200.0, long), 200.0, "a longer width stays");
    }

    #[test]
    fn entry_tips_point_inward_for_inputs_and_outward_for_outputs() {
        // Left edge: the flag runs right (into the sheet). The inward tip is the right-most point.
        let dir = [1.0, 0.0];
        let input = flag_points([0.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Input));
        assert_eq!(tip_along(&input, dir), [20.0, 0.0], "input: point into the sheet");
        let output = flag_points([0.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Output));
        assert_eq!(tip_along(&output, dir)[0], 20.0, "output: the far end is square, not pointed");
        let out_tip = output.iter().min_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        assert_eq!(*out_tip, [0.0, 0.0], "output: point at the edge (the hot point)");
    }

    #[test]
    fn right_edge_entries_mirror_the_tips() {
        // Right edge: the flag runs left. The inward tip is the left-most point.
        let dir = [-1.0, 0.0];
        let input = flag_points([100.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Input));
        let inward = input.iter().min_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        assert_eq!(*inward, [80.0, 0.0]);
        let output = flag_points([100.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Output));
        let at_edge = output.iter().max_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
        assert_eq!(*at_edge, [100.0, 0.0], "output: point at the right edge");
    }

    #[test]
    fn bidirectional_has_both_tips_and_unspecified_is_straight() {
        let dir = [1.0, 0.0];
        let bidi = flag_points([0.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Bidirectional));
        assert!(bidi.contains(&[0.0, 0.0]), "a point at the hot point");
        assert!(bidi.contains(&[20.0, 0.0]), "and a point at the far end");
        let plain = flag_points([0.0, 0.0], dir, 20.0, 5.0, entry_tips(PortIo::Unspecified));
        assert_eq!(plain.len(), 4, "a rectangle");
        assert!(!plain.contains(&[20.0, 0.0]) && !plain.contains(&[0.0, 0.0]), "no point at either end");
    }

    #[test]
    fn port_inputs_point_at_the_connection_and_outputs_away() {
        let dir = [1.0, 0.0];
        let input = flag_points([0.0, 0.0], dir, 30.0, 5.0, port_tips(PortIo::Input));
        assert!(input.contains(&[0.0, 0.0]), "input: the tip sits on the connection point");
        let output = flag_points([0.0, 0.0], dir, 30.0, 5.0, port_tips(PortIo::Output));
        assert!(output.contains(&[30.0, 0.0]), "output: the tip is at the far end");
    }

    #[test]
    fn length_follows_the_pointer_and_stops_at_the_minimum() {
        assert_eq!(len_to_pointer([10.0, 10.0], [1.0, 0.0], [50.0, 99.0], 5.0), 40.0);
        assert_eq!(len_to_pointer([10.0, 10.0], [1.0, 0.0], [11.0, 0.0], 5.0), 5.0, "never below the minimum");
        assert_eq!(len_to_pointer([10.0, 10.0], [0.0, 1.0], [0.0, 30.0], 5.0), 20.0, "along a vertical flag");
    }

    fn port(name: &str, rot: u8, width: f32) -> Port {
        Port {
            locked: false,
            pos: [100.0, 100.0],
            name: name.into(),
            io: PortIo::Input,
            rot,
            width,
            style: None,
        }
    }

    #[test]
    fn a_new_port_is_as_long_as_its_name_rounded_up_to_the_grid() {
        let name = "NET7";
        let width = snap_up(flag_len(name, PORT_TEXT), 10.0);
        assert_eq!(width % 10.0, 0.0);
        assert!(width >= flag_len(name, PORT_TEXT) && width < flag_len(name, PORT_TEXT) + 10.0);
    }

    #[test]
    fn a_renamed_port_grows_to_fit_its_longer_name() {
        // The stored width was for "CLK"; the name is longer now, so the body is as long as the name.
        let mut p = port("CLK", 0, 30.0);
        p.name = "ENABLE_OUT".into();
        assert_eq!(port_len(p.width, &p.name), flag_len("ENABLE_OUT", PORT_TEXT));
        assert!(port_len(p.width, &p.name) > 30.0);
    }

    #[test]
    fn dragging_the_connection_end_moves_the_point_and_keeps_the_far_end() {
        // Far end at 140; the connection end dragged left to 120 on the grid.
        let sheet = Sheet {
            ports: vec![port("CLK", 0, 40.0)],
            ..Sheet::default()
        };
        let out = drag_length(&sheet, LenTarget::PortNear(0), [120.0, 100.0]);
        assert_eq!(out.ports[0].pos, [120.0, 100.0], "the connection point follows the pointer");
        assert_eq!(out.ports[0].width, 20.0);
        assert_eq!(port_far_end_of(&out.ports[0]), pos2(140.0, 100.0), "the far end stays");
        // Dragged past the far end, the body stops at its name's length.
        let out = drag_length(&sheet, LenTarget::PortNear(0), [400.0, 100.0]);
        assert_eq!(out.ports[0].width, flag_len("CLK", PORT_TEXT));
        assert_eq!(port_far_end_of(&out.ports[0]), pos2(140.0, 100.0));
    }

    #[test]
    fn a_port_has_a_connection_point_at_each_end() {
        let p = port("CLK", 0, 40.0);
        assert_eq!(crate::sheet_geom::obj_point::port_ends(&p), [[100.0, 100.0], [140.0, 100.0]]);
        let turned = port("CLK", 1, 40.0);
        assert_eq!(crate::sheet_geom::obj_point::port_ends(&turned), [[100.0, 100.0], [100.0, 140.0]]);
    }

    fn port_far_end_of(p: &Port) -> emath::Pos2 {
        super::super::obj_point::port_far_end(p)
    }

    #[test]
    fn dragging_a_port_handle_sets_its_width_and_keeps_the_connection_point() {
        let sheet = Sheet {
            ports: vec![port("CLK", 0, 40.0)],
            ..Sheet::default()
        };
        let out = drag_length(&sheet, LenTarget::Port(0), [140.0, 103.0]);
        assert_eq!(out.ports[0].width, 40.0, "the pointer 40 along the body");
        assert_eq!(out.ports[0].pos, [100.0, 100.0], "the connection point stays");
        let out = drag_length(&sheet, LenTarget::Port(0), [125.0, 100.0]);
        assert_eq!(out.ports[0].width, 25.0);
    }

    #[test]
    fn a_port_handle_never_goes_below_the_name() {
        let sheet = Sheet {
            ports: vec![port("ENABLE_OUT", 0, 40.0)],
            ..Sheet::default()
        };
        let out = drag_length(&sheet, LenTarget::Port(0), [101.0, 100.0]);
        assert_eq!(out.ports[0].width, flag_len("ENABLE_OUT", PORT_TEXT));
    }

    #[test]
    fn a_port_handle_follows_its_rotation() {
        // Turned a half turn, the body runs left: the handle is at the pointer's distance to the left.
        let sheet = Sheet {
            ports: vec![port("CLK", 2, 40.0)],
            ..Sheet::default()
        };
        let out = drag_length(&sheet, LenTarget::Port(0), [60.0, 100.0]);
        assert_eq!(out.ports[0].width, 40.0);
    }

    #[test]
    fn dragging_an_entry_handle_sets_its_length_from_the_edge() {
        let s = SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: "C.SchDoc".into(),
            entries: vec![SheetEntry {
                name: "VIN".into(),
                side: EntrySide::Left,
                offset: 10.0,
                io: PortIo::Input,
                len: None,
            }],
            colours: Default::default(),
            link: Default::default(),
        };
        let sheet = Sheet {
            sheet_symbols: vec![s],
            grid: 10.0,
            ..Sheet::default()
        };
        let out = drag_length(&sheet, LenTarget::Entry(0, 0), [130.0, 110.0]);
        assert_eq!(out.sheet_symbols[0].entries[0].len, Some(30.0));
        assert_eq!(
            out.sheet_symbols[0].entries[0].point(&out.sheet_symbols[0]),
            [100.0, 110.0],
            "the hot point on the edge stays"
        );
        // Shorter than two grid steps (or the name): the flag stops at the larger of the two.
        let out = drag_length(&sheet, LenTarget::Entry(0, 0), [101.0, 110.0]);
        assert_eq!(out.sheet_symbols[0].entries[0].len, Some(flag_len("VIN", ENTRY_TEXT).max(20.0)));
        assert_eq!(out.sheet_symbols[0].entries[0].len.map(|l| l >= 20.0), Some(true));
    }
}
