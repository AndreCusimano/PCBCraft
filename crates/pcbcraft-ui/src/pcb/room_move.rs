//! The editor side of `pcb_geom/room_move.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::selection;
use super::PcbSel;
use crate::model::Pcb;
#[cfg(test)]
use crate::model::Room;
pub(crate) use crate::pcb_geom::room_move::*;
#[cfg(test)]
use crate::units::Nm;
use eframe::egui::{self, Color32, CursorIcon, Painter, Pos2, Rect, Stroke};

/// Draws the handles of a selected room (small squares on its box, corners and edge middles).
pub fn draw_handles(p: &Painter, to_screen: impl Fn(Pos2) -> Pos2, pcb: &Pcb, sel: PcbSel) {
    let PcbSel::Room(ri) = sel else { return };
    if selection::is_locked(pcb, sel) {
        return;
    }
    let col = pcb.rooms.get(ri).map_or(Color32::WHITE, |r| {
        if r.sheet.is_empty() {
            Color32::WHITE
        } else {
            super::obj_graphics::SHEET_ROOM_COLOR
        }
    });
    for h in handle_points(pcb, ri) {
        let (x, y) = mm2(h);
        let c = to_screen(Pos2::new(x as f32, y as f32));
        let r = Rect::from_center_size(c, egui::vec2(7.0, 7.0));
        p.rect_filled(r, 0.0, Color32::WHITE);
        p.rect_stroke(r, 0.0, Stroke::new(1.2_f32, col), egui::StrokeKind::Inside);
    }
}

/// The resize cursor over room handle `h` (TL, T, TR, R, BR, B, BL, L).
pub fn handle_cursor(h: u8) -> CursorIcon {
    match h {
        0 | 4 => CursorIcon::ResizeNwSe,
        2 | 6 => CursorIcon::ResizeNeSw,
        1 | 5 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeHorizontal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_in_polygon_on_a_square() {
        let sq = vec![
            [Nm(0), Nm(0)],
            [Nm(10_000_000), Nm(0)],
            [Nm(10_000_000), Nm(10_000_000)],
            [Nm(0), Nm(10_000_000)],
        ];
        assert!(point_in(&sq, [Nm(5_000_000), Nm(5_000_000)]));
        assert!(!point_in(&sq, [Nm(11_000_000), Nm(5_000_000)]));
    }

    #[test]
    fn resize_moves_only_the_handle_side() {
        let mut pcb = Pcb::default();
        let sq = vec![
            [Nm(0), Nm(0)],
            [Nm(10_000_000), Nm(0)],
            [Nm(10_000_000), Nm(10_000_000)],
            [Nm(0), Nm(10_000_000)],
        ];
        pcb.rooms.push(Room {
            locked: false,
            name: "R".into(),
            bottom: false,
            outline: sq,
            components: vec![],
            sheet: String::new(),
        });
        // Handle 3 is the right edge middle: moving it right widens the box only.
        let before = handle_points(&pcb, 0);
        assert_eq!(before[3], [Nm(10_000_000), Nm(5_000_000)]);
        assert!(resize_to(&mut pcb, 0, 3, [Nm(20_000_000), Nm(5_000_000)]));
        let (mn, mx) = room_box(&pcb.rooms[0]).unwrap();
        assert_eq!((mn, mx), ([Nm(0), Nm(0)], [Nm(20_000_000), Nm(10_000_000)]));
        // Too small is refused.
        assert!(!resize_to(&mut pcb, 0, 3, [Nm(500_000), Nm(5_000_000)]));
    }
}
