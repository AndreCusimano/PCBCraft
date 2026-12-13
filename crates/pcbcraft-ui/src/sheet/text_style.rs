//! The editor side of `sheet_geom/text_style.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::draw::min_text_px;
#[cfg(test)]
use super::Sel;
use super::View;
use crate::model::TextStyle;
#[cfg(test)]
use crate::model::{Sheet, TbAlign, TbVAlign};
pub(crate) use crate::sheet_geom::text_style::*;
use crate::ui_kit;
#[cfg(test)]
use eframe::egui::Rect;
use eframe::egui::{vec2, Color32, FontFamily, FontId, Painter, Pos2};

/// The font for `style` at `px` screen pixels: "Mono" is the monospace face, bold the bold face.
pub fn font_id(style: &TextStyle, px: f32) -> FontId {
    let family = if style.font.eq_ignore_ascii_case("mono") {
        FontFamily::Monospace
    } else if style.bold {
        ui_kit::bold_family()
    } else {
        FontFamily::Proportional
    };
    FontId::new(px, family)
}

/// Paints `text` with its look. `p` is the anchor point (sheet units) that stays put; `size` is the text size
/// (sheet units). `rot` turns odd quarter turns. Italic leans the glyphs; bold and mono pick the face. Each line
/// is laid out on its own and placed in the block: the block hangs from the anchor, the lines align inside it
/// by `line_align`, and the lines go down one pitch apart.
#[allow(clippy::too_many_arguments)]
pub fn paint(pt: &Painter, v: &View, p: Pos2, text: &str, size: f32, default: Color32, style: &TextStyle, rot: u8) {
    let px = size * v.zoom;
    if text.is_empty() || px < min_text_px() {
        return;
    }
    let font = font_id(style, px);
    let col = colour(style, default);
    let laid: Vec<(std::sync::Arc<eframe::egui::Galley>, f32)> = text_lines(text)
        .into_iter()
        .map(|l| crate::lod::layout_ob(pt, l, &font, col, f32::INFINITY))
        .collect();
    let widths: Vec<f32> = laid.iter().map(|(g, sc)| g.size().x * sc).collect();
    let (w, offs) = line_offsets(&widths, style.line_align);
    let tallest = laid.iter().map(|(g, sc)| g.size().y * sc).fold(0.0_f32, f32::max);
    let pitch = (LINE_PITCH * px).max(tallest);
    let h = (laid.len() - 1) as f32 * pitch + tallest;
    let a = anchor_offset(style.align, style.valign, w, h);
    let top_left = v.to_screen(p) + turn(-a, rot);
    for (i, ((galley, scale), off)) in laid.iter().zip(offs).enumerate() {
        let origin = top_left + turn(vec2(off, i as f32 * pitch), rot);
        if style.italic {
            crate::lod::paint_slanted(pt, origin, galley, *scale, angle(rot), ITALIC_SKEW);
        } else {
            crate::lod::paint_turned(pt, origin, galley, *scale, angle(rot));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn style(align: TbAlign, valign: TbVAlign) -> TextStyle {
        TextStyle {
            align,
            valign,
            ..TextStyle::default()
        }
    }

    #[test]
    fn the_nine_anchors_hang_the_box_around_the_point() {
        // "ABCD" at size 10: 22 wide, 10 high. The point is the anchor square of the box.
        let p = pos2(100.0, 50.0);
        let w = 4.0 * 10.0 * CHAR_W;
        let h = 10.0;
        for (align, valign) in [
            (TbAlign::Left, TbVAlign::Top),
            (TbAlign::Center, TbVAlign::Top),
            (TbAlign::Right, TbVAlign::Top),
            (TbAlign::Left, TbVAlign::Middle),
            (TbAlign::Center, TbVAlign::Middle),
            (TbAlign::Right, TbVAlign::Middle),
            (TbAlign::Left, TbVAlign::Bottom),
            (TbAlign::Center, TbVAlign::Bottom),
            (TbAlign::Right, TbVAlign::Bottom),
        ] {
            let r = sheet_box(p, "ABCD", 10.0, &style(align, valign), 0);
            assert!((r.width() - w).abs() < 1e-4 && (r.height() - h).abs() < 1e-4, "{align:?} {valign:?}");
            // The anchor square of the box is the point.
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
            assert!((x - p.x).abs() < 1e-4 && (y - p.y).abs() < 1e-4, "{align:?} {valign:?}: {r:?}");
        }
    }

    #[test]
    fn bottom_left_is_the_old_place_of_an_upright_text() {
        // Text at (10, 20) with no style occupied x 10..., y 12..20 (the point is the bottom left).
        let r = sheet_box(pos2(10.0, 20.0), "GND", 8.0, &TextStyle::default(), 0);
        assert_eq!(r.min, pos2(10.0, 12.0));
        assert_eq!(r.max.y, 20.0);
        assert_eq!(legacy_for_text(0), (TbAlign::Left, TbVAlign::Bottom));
    }

    #[test]
    fn a_turned_text_turns_its_box_about_the_point() {
        let s = style(TbAlign::Left, TbVAlign::Top);
        let up = sheet_box(pos2(50.0, 50.0), "ABCD", 10.0, &s, 1);
        // Reads upwards: the box is 10 wide and 22 high, its top-left corner on the point, going up and right.
        assert!((up.width() - 10.0).abs() < 1e-4 && (up.height() - 22.0).abs() < 1e-4, "{up:?}");
        assert!(up.max.y <= 50.0 + 1e-4 && (up.min.x - 50.0).abs() < 1e-4, "{up:?}");
        // Quarter turn 2 is upright, as texts always were.
        assert_eq!(
            sheet_box(pos2(50.0, 50.0), "ABCD", 10.0, &s, 2),
            sheet_box(pos2(50.0, 50.0), "ABCD", 10.0, &s, 0)
        );
    }

    #[test]
    fn style_less_texts_keep_their_alignment_per_turn() {
        assert_eq!(legacy_for_text(1), (TbAlign::Left, TbVAlign::Top));
        assert_eq!(legacy_for_text(3), (TbAlign::Right, TbVAlign::Bottom));
    }

    #[test]
    fn colour_size_and_font_fall_back_to_the_defaults() {
        let plain = TextStyle::default();
        assert_eq!(colour(&plain, Color32::RED), Color32::RED);
        assert_eq!(size_or(None, 8.0), 8.0);
        assert_eq!(
            size_or(
                Some(&TextStyle {
                    size: Some(5.0),
                    ..TextStyle::default()
                }),
                8.0
            ),
            5.0
        );
        let mono = TextStyle {
            font: "Mono".into(),
            ..TextStyle::default()
        };
        assert_eq!(font_id(&mono, 12.0).family, FontFamily::Monospace);
        let bold = TextStyle {
            bold: true,
            ..TextStyle::default()
        };
        assert_eq!(font_id(&bold, 12.0).family, ui_kit::bold_family());
        assert_eq!(font_id(&plain, 12.0).family, FontFamily::Proportional);
    }

    #[test]
    fn a_style_less_text_has_no_slot_change_and_a_styled_one_keeps_its_point() {
        let mut sh = Sheet {
            texts: vec![crate::model::SchText {
                locked: false,
                pos: [1.0, 2.0],
                text: "a".into(),
                size: 8.0,
                rot: 0,
                style: None,
            }],
            ..Sheet::default()
        };
        assert!(slot(&mut sh, Sel::Text(0)).is_some_and(|s| s.is_none()));
        *slot(&mut sh, Sel::Text(0)).unwrap() = Some(style(TbAlign::Center, TbVAlign::Middle));
        assert_eq!(sh.texts[0].pos, [1.0, 2.0], "the point stays where it was");
        assert!(slot(&mut sh, Sel::Junction(0)).is_none());
    }

    #[test]
    fn a_text_splits_into_lines_at_each_break() {
        assert_eq!(text_lines("one line"), ["one line"]);
        assert_eq!(text_lines("a\nb\r\nc"), ["a", "b", "c"]);
        assert_eq!(text_lines("a\n"), ["a", ""]);
        assert_eq!(text_lines(""), [""]);
    }

    #[test]
    fn lines_align_inside_the_block_by_their_widths() {
        let widths = [10.0, 4.0, 7.0];
        let (w, left) = line_offsets(&widths, TbAlign::Left);
        assert_eq!((w, left), (10.0, vec![0.0, 0.0, 0.0]));
        let (w, centre) = line_offsets(&widths, TbAlign::Center);
        assert_eq!(w, 10.0);
        assert_eq!(centre, vec![0.0, 3.0, 1.5]);
        let (_, right) = line_offsets(&widths, TbAlign::Right);
        assert_eq!(right, vec![0.0, 6.0, 3.0]);
        // no lines: an empty block
        assert_eq!(line_offsets(&[], TbAlign::Center), (0.0, vec![]));
    }

    #[test]
    fn a_block_is_one_size_tall_plus_a_pitch_per_further_line() {
        assert_eq!(block_height(0, 10.0), 0.0);
        assert_eq!(block_height(1, 8.0), 8.0);
        assert!((block_height(3, 10.0) - 34.0).abs() < 1e-4);
    }

    #[test]
    fn the_estimated_size_of_a_text_is_its_widest_line_by_its_line_count() {
        // "abcd" is 4 chars wide at size 10; the second line is shorter
        let s = text_size("ab\nabcd", 10.0);
        assert!((s.x - 4.0 * 10.0 * CHAR_W).abs() < 1e-4, "{s:?}");
        assert!((s.y - 22.0).abs() < 1e-4, "{s:?}");
        // one line keeps the old size exactly
        assert_eq!(text_size("GND", 8.0), vec2(3.0 * 8.0 * CHAR_W, 8.0));
    }

    #[test]
    fn a_multi_line_box_hangs_from_its_anchor() {
        // bottom anchored: the block's bottom edge is the point
        let s = TextStyle {
            valign: TbVAlign::Bottom,
            ..TextStyle::default()
        };
        let r = sheet_box(pos2(50.0, 100.0), "a\nb", 10.0, &s, 0);
        assert!((r.height() - 22.0).abs() < 1e-4 && (r.max.y - 100.0).abs() < 1e-4, "{r:?}");
    }

    #[test]
    fn the_line_alignment_is_its_own_setting_and_defaults_to_left() {
        assert_eq!(TextStyle::default().line_align, TbAlign::Left);
        // an old style without the field reads as Left
        let old: TextStyle =
            serde_json::from_str(r#"{"align":"Center","valign":"Top","color":null,"size":null,"font":"","bold":false,"italic":false}"#).unwrap();
        assert_eq!(old.line_align, TbAlign::Left);
        assert_eq!(old.align, TbAlign::Center);
    }

    #[test]
    fn a_turned_text_box_has_the_turned_corners_and_its_bounds_are_sheet_box() {
        // "ab" at size 10 with its anchor at the top-left corner: 11 wide, 10 high.
        let p = pos2(100.0, 100.0);
        let s = style(TbAlign::Left, TbVAlign::Top);
        let upright = sheet_corners(p, "ab", 10.0, &s, 0);
        assert_eq!(upright, [pos2(100.0, 100.0), pos2(111.0, 100.0), pos2(111.0, 110.0), pos2(100.0, 110.0)]);
        // Reading upwards (quarter turn 1) the box stands up from the anchor: its corners are turned about it.
        let up = sheet_corners(p, "ab", 10.0, &s, 1);
        let expect = [pos2(100.0, 100.0), pos2(100.0, 89.0), pos2(110.0, 89.0), pos2(110.0, 100.0)];
        for (got, want) in up.iter().zip(expect) {
            assert!(got.distance(want) < 1e-3, "{got:?} vs {want:?}");
        }
        // The bounding rectangle of the corners is the box `sheet_box` gives, for every turn.
        for rot in 0..4 {
            let bb = Rect::from_points(&sheet_corners(p, "ab", 10.0, &s, rot));
            assert_eq!(bb, sheet_box(p, "ab", 10.0, &s, rot), "rot {rot}");
        }
    }
}
