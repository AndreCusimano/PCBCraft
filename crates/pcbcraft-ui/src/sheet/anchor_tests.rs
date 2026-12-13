//! Anchors of the schematic objects that have a connection point: net labels, ports, off-sheet connectors and
//! the net name of a power port. The point never moves; the text or the body turns around it.

use super::geom::{label_rect, world_bbox};
use super::obj_point::{off_sheet_bbox, port_bbox};
use super::part_text::{power_name_spots, POWER_NAME_SIZE};
use super::text_style::{body_shift, has_anchor, label_point, legacy_align, sheet_box, slot};
use super::Sel;
use crate::model::{NetLabel, OffSheet, Part, Port, PortIo, Sheet, TbAlign, TbVAlign, TextStyle};
use eframe::egui::{pos2, vec2, Pos2, Rect, Vec2};

const ALIGNS: [TbAlign; 3] = [TbAlign::Left, TbAlign::Center, TbAlign::Right];
const VALIGNS: [TbVAlign; 3] = [TbVAlign::Top, TbVAlign::Middle, TbVAlign::Bottom];

fn anchored(align: TbAlign, valign: TbVAlign) -> TextStyle {
    TextStyle {
        align,
        valign,
        ..TextStyle::default()
    }
}

/// The point of `r` that the anchor names (x from `align`, y from `valign`).
fn anchor_point_of(r: Rect, align: TbAlign, valign: TbVAlign) -> Pos2 {
    let x = match align {
        TbAlign::Left => r.min.x,
        TbAlign::Center => r.center().x,
        TbAlign::Right => r.max.x,
    };
    let y = match valign {
        TbVAlign::Top => r.min.y,
        TbVAlign::Middle => r.center().y,
        TbVAlign::Bottom => r.max.y,
    };
    pos2(x, y)
}

fn close(a: Pos2, b: Pos2) -> bool {
    (a - b).length() < 1e-3
}

/// `outer` takes `inner` in.
fn holds(outer: Rect, inner: Rect) -> bool {
    outer.min.x <= inner.min.x + 1e-3 && outer.min.y <= inner.min.y + 1e-3 && outer.max.x >= inner.max.x - 1e-3 && outer.max.y >= inner.max.y - 1e-3
}

#[test]
fn a_label_has_nine_anchors_around_its_fixed_point() {
    let pos = [10.0, 20.0];
    for align in ALIGNS {
        for valign in VALIGNS {
            let l = NetLabel {
                locked: false,
                rot: 0,
                pos,
                text: "GND".into(),
                style: Some(anchored(align, valign)),
            };
            let r = label_rect(&l);
            assert!(close(anchor_point_of(r, align, valign), label_point(pos)), "{align:?} {valign:?}: {r:?}");
        }
    }
    // Top right: the text hangs down and to the left of its point.
    let l = NetLabel {
        locked: false,
        rot: 0,
        pos,
        text: "GND".into(),
        style: Some(anchored(TbAlign::Right, TbVAlign::Top)),
    };
    let r = label_rect(&l);
    assert!(r.max.x <= label_point(pos).x + 1e-3 && r.min.y >= label_point(pos).y - 1e-3, "{r:?}");
}

#[test]
fn a_label_without_a_style_has_the_box_it_always_had() {
    let l = NetLabel {
        locked: false,
        rot: 0,
        pos: [10.0, 20.0],
        text: "GND".into(),
        style: None,
    };
    let r = label_rect(&l);
    // Width 3 characters x 5.5 + 2, from the connection point; height 10 above it, 1 below.
    assert!(close(r.min, pos2(10.0, 10.0)) && close(r.max, pos2(28.5, 21.0)), "{r:?}");
}

#[test]
fn the_default_label_anchor_is_drawn_where_the_label_always_was() {
    // The point of the default anchor (left, bottom) is the place the label always started at: no move on the first click.
    assert_eq!(label_point([10.0, 20.0]), pos2(11.0, 19.0));
    let l = NetLabel {
        locked: false,
        rot: 0,
        pos: [10.0, 20.0],
        text: "GND".into(),
        style: Some(anchored(TbAlign::Left, TbVAlign::Bottom)),
    };
    let r = label_rect(&l);
    assert!((r.min.x - 11.0).abs() < 1e-3 && (r.max.y - 19.0).abs() < 1e-3, "{r:?}");
}

#[test]
fn a_port_hangs_from_its_anchor_square() {
    let mut p = Port {
        locked: false,
        pos: [100.0, 100.0],
        name: "CLK".into(),
        io: PortIo::Unspecified,
        rot: 0,
        width: 40.0,
        style: None,
    };
    // No style: the body reaches right of the point, centred on it.
    assert_eq!(port_bbox(&p), Rect::from_min_max(pos2(100.0, 95.0), pos2(140.0, 105.0)));
    // Right bottom: the body ends on the point.
    p.style = Some(anchored(TbAlign::Right, TbVAlign::Bottom));
    assert_eq!(port_bbox(&p), Rect::from_min_max(pos2(60.0, 90.0), pos2(100.0, 100.0)));
    // Turned a quarter: the anchor turns with the body (the point stays its bottom-left corner on screen).
    p.rot = 1;
    assert_eq!(port_bbox(&p), Rect::from_min_max(pos2(100.0, 60.0), pos2(110.0, 100.0)));
}

#[test]
fn an_off_sheet_connector_hangs_from_its_anchor_square() {
    let mut o = OffSheet {
        locked: false,
        pos: [100.0, 100.0],
        name: "A".into(),
        rot: 0,
        style: None,
    };
    // Left middle is the default: the tip is the point.
    assert_eq!(off_sheet_bbox(&o).min, pos2(100.0, 96.0));
    // Right middle: the body ends on the point (its length is 27 units for a one-letter name).
    o.style = Some(anchored(TbAlign::Right, TbVAlign::Middle));
    assert_eq!(off_sheet_bbox(&o), Rect::from_min_max(pos2(73.0, 96.0), pos2(100.0, 104.0)));
}

#[test]
fn a_power_name_is_drawn_where_the_symbol_always_drew_it() {
    let mut s = Sheet::default();
    s.parts.push(Part {
        symbol: "Power Port".into(),
        pos: [100.0, 100.0],
        rot: 0,
        value: "VCC".into(),
        ..Default::default()
    });
    s.ensure_defs();
    let def = s.symbol_of(&s.parts[0]).expect("symbol");
    let spots = power_name_spots(def, [100.0, 100.0], 0);
    assert_eq!(spots.len(), 1);
    // The name is the symbol's own name text: above the bar at rotation 0, horizontal.
    assert_eq!(spots[0].at, [100.0, 88.0]);
    assert_eq!(spots[0].legacy, (TbAlign::Center, TbVAlign::Bottom));
    assert_eq!(spots[0].size, 8.0);
}

#[test]
fn a_power_name_keeps_its_point_and_its_box_is_part_of_the_object() {
    let mut s = Sheet::default();
    s.parts.push(Part {
        symbol: "Power Port".into(),
        pos: [100.0, 100.0],
        rot: 0,
        value: "VCC".into(),
        ..Default::default()
    });
    s.ensure_defs();
    let style = anchored(TbAlign::Right, TbVAlign::Top);
    s.parts[0].name_style = Some(style.clone());
    let at = {
        let def = s.symbol_of(&s.parts[0]).expect("symbol");
        power_name_spots(def, [100.0, 100.0], 0)[0].at
    };
    let name = sheet_box(pos2(at[0], at[1]), "VCC", 8.0, &style, 0);
    assert!(
        close(pos2(name.max.x, name.min.y), pos2(at[0], at[1])),
        "the name's top right is the point: {name:?}"
    );
    // Selecting the object includes its name: the box takes the name in.
    assert!(holds(world_bbox(&s, &s.parts[0]), name));
}

#[test]
fn a_ground_name_sits_under_its_symbol_and_is_anchored_there() {
    let mut s = Sheet::default();
    s.parts.push(Part {
        symbol: "Signal Ground".into(),
        pos: [50.0, 50.0],
        rot: 0,
        value: "GND".into(),
        ..Default::default()
    });
    s.ensure_defs();
    let def = s.symbol_of(&s.parts[0]).expect("symbol");
    let spots = power_name_spots(def, [50.0, 50.0], 0);
    let last = spots.last().copied().expect("the ground name");
    assert_eq!((last.at, last.legacy, last.size), ([50.0, 70.0], (TbAlign::Center, TbVAlign::Top), 8.0));
}

#[test]
fn slots_and_legacy_anchors_reach_the_new_objects() {
    let mut s = Sheet {
        parts: vec![
            Part {
                symbol: "Power Port".into(),
                pos: [0.0, 0.0],
                rot: 0,
                value: "VCC".into(),
                ..Default::default()
            },
            Part {
                symbol: "Resistor".into(),
                pos: [0.0, 0.0],
                rot: 0,
                designator: "R1".into(),
                ..Default::default()
            },
        ],
        ports: vec![Port {
            locked: false,
            pos: [0.0, 0.0],
            name: "P".into(),
            io: PortIo::Unspecified,
            rot: 0,
            width: 40.0,
            style: None,
        }],
        off_sheets: vec![OffSheet {
            locked: false,
            pos: [0.0, 0.0],
            name: "O".into(),
            rot: 0,
            style: None,
        }],
        ..Sheet::default()
    };
    s.ensure_defs();
    assert!(slot(&mut s, Sel::OffSheet(0)).is_some_and(|x| x.is_none()));
    assert!(slot(&mut s, Sel::Part(0)).is_some_and(|x| x.is_none()), "a power port has a name look");
    assert!(slot(&mut s, Sel::Part(1)).is_none(), "a resistor has none");
    assert_eq!(legacy_align(&s, Sel::Port(0)), (TbAlign::Left, TbVAlign::Middle));
    assert_eq!(legacy_align(&s, Sel::OffSheet(0)), (TbAlign::Left, TbVAlign::Middle));
    assert_eq!(legacy_align(&s, Sel::Part(0)), (TbAlign::Center, TbVAlign::Bottom));
    assert!(has_anchor(Sel::Label(0)) && has_anchor(Sel::OffSheet(0)) && has_anchor(Sel::Port(0)));
}

#[test]
fn no_style_moves_nothing() {
    assert_eq!(body_shift(None, 40.0, 10.0), Vec2::ZERO);
    assert_eq!(body_shift(Some(&anchored(TbAlign::Left, TbVAlign::Middle)), 40.0, 10.0), Vec2::ZERO);
    assert_eq!(body_shift(Some(&anchored(TbAlign::Right, TbVAlign::Bottom)), 40.0, 10.0), vec2(-40.0, -5.0));
}

#[test]
fn a_power_port_being_placed_draws_its_name_where_the_placed_one_does() {
    use super::draw::power_port_texts;
    use eframe::egui::pos2;
    let styles = [
        "Ground Port",
        "Signal Ground",
        "Earth Port",
        "Power Port",
        "Bar Port",
        "Arrow Port",
        "Wave Port",
        "Circle Port",
    ];
    for name in styles {
        for rot in 0..4u8 {
            let mut s = Sheet::default();
            let pos = [100.0, 100.0];
            // The part as the placing click makes it (`sheet::mod`, Tool::Place): no look of its own.
            s.parts.push(Part {
                symbol: name.into(),
                pos,
                rot,
                value: "+3V3".into(),
                ..Default::default()
            });
            s.ensure_defs();
            let part = &s.parts[0];
            let def = s.symbol_of(part).expect("symbol");
            let placed = power_port_texts(def, pos2(part.pos[0], part.pos[1]), part.rot, part.name_style.as_ref());
            // The preview follows the pointer: the same symbol at the hovered point, turned by the tool's rotation, no look.
            let preview = power_port_texts(def, pos2(100.0, 100.0), rot, None);
            assert_eq!(preview, placed, "{name} at rotation {rot}");
            assert_eq!(placed.len(), 1, "{name}: one net name");
            assert_eq!(placed[0].size, POWER_NAME_SIZE, "{name} at rotation {rot}: one height for every style");
            assert_eq!(placed[0].rot, 0, "{name}: the name is always horizontal");
        }
    }
}

#[test]
fn a_power_port_with_its_own_look_keeps_its_size_and_style() {
    use super::draw::power_port_texts;
    use eframe::egui::pos2;
    let mut s = Sheet::default();
    s.parts.push(Part {
        symbol: "Bar Port".into(),
        pos: [100.0, 100.0],
        rot: 0,
        value: "VCC".into(),
        ..Default::default()
    });
    s.ensure_defs();
    let mut look = anchored(TbAlign::Right, TbVAlign::Top);
    look.size = Some(5.0);
    let def = s.symbol_of(&s.parts[0]).expect("symbol");
    let texts = power_port_texts(def, pos2(100.0, 100.0), 0, Some(&look));
    assert_eq!(texts[0].size, 5.0, "the part's own size wins over the default height");
    assert_eq!(texts[0].style, look);
}

#[test]
fn a_hidden_net_name_is_saved_only_when_set() {
    // Old files and ports whose name is drawn have no key; a port with Show Net Name off keeps it.
    let shown = Part {
        symbol: "Power Port".into(),
        pos: [0.0, 0.0],
        value: "VCC".into(),
        ..Default::default()
    };
    let json = serde_json::to_string(&shown).unwrap();
    assert!(!json.contains("hide_net_name"), "{json}");
    let hidden = Part { hide_net_name: true, ..shown };
    let back: Part = serde_json::from_str(&serde_json::to_string(&hidden).unwrap()).unwrap();
    assert!(back.hide_net_name);
    assert!(!serde_json::from_str::<Part>(&json).unwrap().hide_net_name);
}
