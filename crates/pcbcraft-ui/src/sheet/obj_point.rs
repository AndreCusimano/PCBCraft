//! The editor side of `sheet_geom/obj_point.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::draw::{min_text_px, on_screen, wtext, wtext_flag, Pass, SchColors};
use super::flag;
use super::geom::p2;
use super::text_style::{paint, size_or};
use super::View;
use crate::model::*;
pub(crate) use crate::sheet_geom::obj_point::*;
#[cfg(test)]
use eframe::egui::pos2;
use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke};

pub fn draw_junction(pt: &Painter, v: &View, j: &Junction, c: &SchColors) {
    if !on_screen(pt, v, Rect::from_min_max(p2(j.pos), p2(j.pos))) {
        return;
    }
    let colour = j.color.map_or(c.wire, |[r, g, b]| eframe::egui::Color32::from_rgb(r, g, b));
    pt.circle_filled(v.to_screen(p2(j.pos)), (DOT_PX * v.zoom).max(2.0) * j.size.factor(), colour);
}

/// The No ERC marker: its drawing (the definition `def` of "Generic No ERC"), in the marker's own colour when it has one.
pub fn draw_no_erc(pt: &Painter, v: &View, n: &NoErc, def: &SymbolDef, c: &SchColors) {
    let q = p2(n.pos);
    if !on_screen(pt, v, Rect::from_min_max(q, q)) {
        return;
    }
    let colour = n.color.map_or(c.no_erc, |[r, g, b]| eframe::egui::Color32::from_rgb(r, g, b));
    super::obj_directive::draw_def(pt, v, def, n.pos, 0, colour, "", Pass::Line);
}

/// One pass (`Pass`) of a port: its body fill, its outline, or its name.
pub fn draw_port(pt: &Painter, v: &View, p: &Port, far: bool, pass: Pass) {
    if !on_screen(pt, v, port_bbox(p)) {
        return;
    }
    let red = Color32::from_rgb(flag::RED[0], flag::RED[1], flag::RED[2]);
    match pass {
        Pass::Fill => {
            // The yellow flag with its red outline (`flag::paint`), the same shape as a sheet entry.
            let pts: Vec<[f32; 2]> = port_outline_at(p, far).into_iter().map(|q| [q.x, q.y]).collect();
            flag::paint(pt, v, &pts, flag::FILL);
            return;
        }
        Pass::Line => return,
        Pass::Text => {}
    }
    let centre = port_centre(p);
    match &p.style {
        // A port whose body runs up or down (rot 1 or 3) carries its name turned, like the sheet entries on top and bottom.
        None => wtext_flag(pt, v, centre, &p.name, flag::PORT_TEXT, red, p.rot % 2 == 1),
        Some(s) => {
            // The name stays centred in the body, in red; the style gives size and font.
            let centred = TextStyle {
                align: TbAlign::Center,
                valign: TbVAlign::Middle,
                ..s.clone()
            };
            paint(pt, v, centre, &p.name, size_or(Some(s), flag::PORT_TEXT), red, &centred, 0);
        }
    }
}

/// One pass (`Pass`) of an off-sheet connector: its outline and chevrons (Line), or its name (Text).
/// It has no fill.
pub fn draw_off_sheet(pt: &Painter, v: &View, o: &OffSheet, c: &SchColors, pass: Pass) {
    if pass == Pass::Fill || !on_screen(pt, v, off_sheet_bbox(o)) {
        return;
    }
    if pass == Pass::Line {
        let stroke = Stroke::new(v.zoom.clamp(1.0, 2.0), c.body_line);
        let pts: Vec<Pos2> = off_sheet_outline(o).into_iter().map(|q| v.to_screen(q)).collect();
        pt.add(Shape::closed_line(pts, stroke));
        // Two chevrons at the far end: the double arrow of an off-sheet connector.
        let l = off_sheet_len(o);
        let sh = off_sheet_shift(o);
        for x in [l - 9.0, l - 4.5] {
            let chevron: Vec<Pos2> = [(x - 3.0, -3.5), (x, 0.0), (x - 3.0, 3.5)]
                .iter()
                .map(|&(cx, cy)| v.to_screen(at(o.pos, o.rot, vec2(cx, cy) + sh)))
                .collect();
            pt.add(Shape::line(chevron, stroke));
        }
        return;
    }
    let l = off_sheet_len(o);
    let sh = off_sheet_shift(o);
    let centre = at(o.pos, o.rot, vec2((6.0 + l - 9.0) / 2.0, 0.0) + sh);
    match &o.style {
        None => wtext(pt, v, centre, Align2::CENTER_CENTER, &o.name, 7.0, c.label),
        Some(s) => {
            // The name stays centred between the body's end and the chevrons; the style gives colour, size and font.
            let centred = TextStyle {
                align: TbAlign::Center,
                valign: TbVAlign::Middle,
                ..s.clone()
            };
            paint(pt, v, centre, &o.name, size_or(Some(s), 7.0), c.label, &centred, 0);
        }
    }
}

/// Free text. Odd rotations are drawn standing up; the text is laid out unrotated otherwise.
/// Free text: drawn in the Text pass only.
pub fn draw_text(pt: &Painter, v: &View, t: &SchText, c: &SchColors, scope: &crate::project::params::ParamScope, pass: Pass) {
    if pass != Pass::Text {
        return;
    }
    let text = crate::project::params::expand(&t.text, scope);
    if let Some(s) = &t.style {
        if on_screen(pt, v, text_rect(t)) {
            super::text_style::paint(pt, v, p2(t.pos), &text, t.size, c.label, s, t.rot);
        }
        return;
    }
    let px = t.size * v.zoom;
    if px < min_text_px() || text.is_empty() || !on_screen(pt, v, text_rect(t)) {
        return;
    }
    let (galley, scale) = crate::lod::layout_ob(pt, &text, &FontId::proportional(px), c.label, f32::INFINITY);
    let bl = v.to_screen(p2(t.pos));
    let tw = galley.size().x * scale;
    let (pos, angle) = match t.rot % 4 {
        1 => (bl, -std::f32::consts::FRAC_PI_2),
        3 => (bl + vec2(px, -tw), std::f32::consts::FRAC_PI_2),
        _ => (bl - vec2(0.0, px), 0.0),
    };
    crate::lod::paint_turned(pt, pos, &galley, scale, angle);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(io: PortIo, rot: u8) -> Port {
        Port {
            locked: false,
            pos: [100.0, 100.0],
            name: "CLK".into(),
            io,
            rot,
            width: 40.0,
            style: None,
        }
    }

    #[test]
    fn port_body_extends_right_from_the_connection_at_rot_0() {
        let r = port_bbox(&port(PortIo::Unspecified, 0));
        assert_eq!(r.min, pos2(100.0, 95.0));
        assert_eq!(r.max, pos2(140.0, 105.0));
    }

    #[test]
    fn port_body_turns_with_rot() {
        // Quarter turn: the body extends down from the connection point.
        let r = port_bbox(&port(PortIo::Unspecified, 1));
        assert_eq!(r.min, pos2(95.0, 100.0));
        assert_eq!(r.max, pos2(105.0, 140.0));
    }

    #[test]
    fn port_shape_has_a_point_per_direction() {
        assert_eq!(port_outline_at(&port(PortIo::Unspecified, 0), false).len(), 4);
        assert_eq!(port_outline_at(&port(PortIo::Input, 0), false).len(), 5);
        assert_eq!(port_outline_at(&port(PortIo::Output, 0), false).len(), 5);
        assert_eq!(port_outline_at(&port(PortIo::Bidirectional, 0), false).len(), 6);
        // The input point sits on the connection point.
        assert_eq!(port_outline_at(&port(PortIo::Input, 0), false)[0], pos2(100.0, 100.0));
    }

    #[test]
    fn an_output_points_away_from_its_connected_end() {
        // Connected at the connection point: the tip is at the far end (140, 100).
        assert!(port_outline_at(&port(PortIo::Output, 0), false).contains(&pos2(140.0, 100.0)));
        // Connected at the far end: the tip moves to the connection point.
        let far = port_outline_at(&port(PortIo::Output, 0), true);
        assert!(far.contains(&pos2(100.0, 100.0)) && !far.contains(&pos2(140.0, 100.0)));
    }

    #[test]
    fn the_hit_box_is_the_same_whichever_end_the_arrow_points_from() {
        for io in [PortIo::Unspecified, PortIo::Input, PortIo::Output, PortIo::Bidirectional] {
            let p = port(io, 1);
            assert_eq!(port_bbox_at(&p, false), port_bbox_at(&p, true), "{io:?}");
            assert_eq!(port_bbox(&p), port_bbox_at(&p, false));
        }
    }

    #[test]
    fn off_sheet_body_grows_with_its_name() {
        let short = OffSheet {
            locked: false,
            pos: [0.0, 0.0],
            name: "A".into(),
            rot: 0,
            style: None,
        };
        let long = OffSheet {
            locked: false,
            pos: [0.0, 0.0],
            name: "A_VERY_LONG_NET".into(),
            rot: 0,
            style: None,
        };
        assert!(off_sheet_bbox(&long).width() > off_sheet_bbox(&short).width());
        assert_eq!(off_sheet_bbox(&short).min, pos2(0.0, -4.0));
    }

    #[test]
    fn text_box_stands_up_for_odd_rotations() {
        let t = SchText {
            locked: false,
            pos: [10.0, 50.0],
            text: "GND".into(),
            size: 8.0,
            rot: 1,
            style: None,
        };
        let r = text_rect(&t);
        assert_eq!(r.width(), 8.0);
        assert!(r.height() > 8.0);
        assert_eq!(r.max.y, 50.0);
    }
}
