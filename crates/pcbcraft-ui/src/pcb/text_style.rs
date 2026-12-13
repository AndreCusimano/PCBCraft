//! The editor side of `pcb_geom/text_style.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

#[cfg(test)]
use super::geom::fp_bbox_with;
use super::PcbSel;
use crate::lod;
use crate::model::*;
pub(crate) use crate::pcb_geom::text_style::*;
use crate::sheet::rot_deg_v;
use crate::sheet::text_style::{anchor_offset, line_offsets, text_lines, LINE_PITCH};
use crate::ui_kit::{self, pal};
#[cfg(test)]
use crate::units::Pt;
use crate::units::{pt_from_mm_f32, pt_mm};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Painter, Pos2, Ui};
use std::sync::Arc;

/// egui alignment of a 3 x 3 anchor: the square of the text box that sits on the anchor point.
pub fn align2(anchor: (TbAlign, TbVAlign)) -> Align2 {
    let h = match anchor.0 {
        TbAlign::Left => Align::Min,
        TbAlign::Center => Align::Center,
        TbAlign::Right => Align::Max,
    };
    let v = match anchor.1 {
        TbVAlign::Top => Align::Min,
        TbVAlign::Middle => Align::Center,
        TbVAlign::Bottom => Align::Max,
    };
    Align2([h, v])
}

/// Font of a text `px` high: the monospace face or the default one, bold when the style says so.
/// (The fonts have no bold monospace, so Mono keeps its weight.)
pub fn font_of(style: Option<&TextStyle>, px: f32) -> FontId {
    match style {
        Some(s) if s.font == MONO => FontId::monospace(px),
        Some(s) if s.bold => ui_kit::bold(px),
        _ => FontId::proportional(px),
    }
}

/// Paints a board text whose anchor point is `at` (screen pixels, text `px` high). The lines are laid out on
/// their own, aligned against each other by the style's line alignment, and set one pitch apart; the block
/// hangs from the anchor as the style's 3 x 3 anchor says. A single line is drawn as it always was.
/// `rot_deg` turns the block about `at` (board sense, clockwise on the screen).
#[allow(clippy::too_many_arguments)]
pub fn paint_block(p: &Painter, at: Pos2, px: f32, text: &str, style: Option<&TextStyle>, col: Color32, default: (TbAlign, TbVAlign), rot_deg: f32) {
    let lines = text_lines(text);
    let anchor = resolve_anchor(style, default);
    let font = font_of(style, px);
    let skew = skew_of(style);
    if lines.len() < 2 {
        super::fp_texts::paint_turned(p, at, align2(anchor), text, font, colour_of(style, col), rot_deg, skew);
        return;
    }
    let laid: Vec<(Arc<egui::Galley>, f32)> = lines
        .iter()
        .map(|l| lod::layout_ob(p, l, &font, colour_of(style, col), f32::INFINITY))
        .collect();
    let widths: Vec<f32> = laid.iter().map(|(g, sc)| g.size().x * sc).collect();
    let (w, offs) = line_offsets(&widths, style.map_or(TbAlign::Left, |s| s.line_align));
    let tallest = laid.iter().map(|(g, sc)| g.size().y * sc).fold(0.0_f32, f32::max);
    let pitch = (LINE_PITCH * px).max(tallest);
    let h = (laid.len() - 1) as f32 * pitch + tallest;
    let top_left = at + rot_deg_v(-anchor_offset(anchor.0, anchor.1, w, h), rot_deg);
    for (i, ((galley, scale), off)) in laid.iter().zip(offs).enumerate() {
        let origin = top_left + rot_deg_v(vec2(off, i as f32 * pitch), rot_deg);
        lod::paint_skewed(p, origin, galley, *scale, rot_deg.to_radians(), skew);
    }
}

/// Properties of several selected texts and designators: the one look (the shared text editor's style rows),
/// applied to all of them. Each keeps its own height.
pub fn multi_ui(ui: &mut Ui, pcb: &mut Pcb, sels: &[PcbSel], mm: bool) -> bool {
    let Some(&first) = sels.first() else { return false };
    let mut style = style_of(pcb, first).unwrap_or(None);
    if !crate::canvas::text_style_ui::style_rows(
        ui,
        "pcb_multi_text",
        &mut style,
        default_anchor(first),
        true,
        crate::canvas::text_style_ui::HeightUnit::board(mm),
    ) {
        return false;
    }
    for s in sels {
        if let Some(slot) = style_slot(pcb, *s) {
            let size = slot.as_ref().and_then(|x| x.size);
            let mut st = style.clone();
            if let Some(x) = st.as_mut() {
                x.size = size;
            }
            *slot = st;
        }
    }
    true
}

/// Properties of designator `i`: the shared text rows (its text is the part's), and a way back to the default place.
pub fn designator_ui(ui: &mut Ui, pcb: &mut Pcb, i: usize, mm: bool) -> bool {
    let mut changed = false;
    ui.label(ui_kit::bold_text("Designator"));
    ui.separator();
    // The height the designator has before its own style sets one: the definition's designator text, else the default.
    let def_h = pcb
        .footprints
        .get(i)
        .and_then(|f| pcb.def_of(f))
        .and_then(|d| d.designator_text())
        .map(|t| t.height.mm());
    let Some(at) = designator_anchor(pcb, i) else { return false };
    let disp = super::origin::display_origin(pcb);
    let mut pos = pt_from_mm_f32([at.x, at.y]);
    let Some(f) = pcb.footprints.get_mut(i) else { return false };
    let layer_name = if f.bottom { Layer::BottomOverlay } else { Layer::TopOverlay }.name();
    let mut layer = |ui: &mut Ui| {
        ui.label(layer_name.to_string()).on_hover_text("The overlay of the part's side");
        false
    };
    let mut xy = |ui: &mut Ui| super::origin::edit_xy(ui, disp, &mut pos, mm);
    let text = f.designator.clone();
    // Any angle, in the sense of the part's rotation (Space turns it a quarter turn, counter-clockwise on the screen).
    changed |= crate::canvas::text_style_ui::TextEditor::new(
        ("pcb_designator", i),
        &mut f.designator_style,
        DESIGNATOR_ANCHOR,
        crate::canvas::text_style_ui::HeightUnit::board(mm),
    )
    .text(crate::canvas::text_style_ui::TextSrc::Show(&text))
    .layer(&mut layer)
    .height(crate::canvas::text_style_ui::HeightSrc::Style(def_h.unwrap_or(DESIGNATOR_HEIGHT_MM)))
    .rotation(crate::canvas::text_style_ui::RotSrc::Free(&mut f.designator_rot))
    .xy(&mut xy)
    .show(ui);
    let offset = f.designator_offset.is_some();
    let new = pt_mm(pos);
    if (new[0] - at.x).abs() > 1e-6 || (new[1] - at.y).abs() > 1e-6 {
        changed |= set_designator_anchor(pcb, i, pos2(new[0], new[1]));
    }
    ui.add_space(4.0);
    if ui.add_enabled(offset, egui::Button::new("Back to the part")).clicked() {
        pcb.footprints[i].designator_offset = None;
        changed = true;
    }
    ui.weak(egui::RichText::new("Drag the designator to move it. It turns with the part.").color(pal::WEAK));
    changed
}

/// The size handle of the one selected text under `w` (mm, within `tol`): the start of its drag.
pub fn handle_start(pcb: &Pcb, sel: PcbSel, w: Pos2, tol: f32) -> Option<crate::canvas::text_handle::TextResize<Pcb>> {
    // A locked string is not sized (a designator keeps its handle, as before).
    if crate::pcb_geom::lock::lock_flag(pcb, sel) == Some(true) {
        return None;
    }
    let (corners, anchor, h) = text_frame(pcb, sel)?;
    if !crate::canvas::text_handle::hit(corners, anchor, w, tol) {
        return None;
    }
    crate::canvas::text_handle::TextResize::begin(corners, anchor, h, crate::canvas::text_style_ui::HeightUnit::Mm.snap_step(), pcb.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, FootprintDef};

    fn board_with_designator() -> Pcb {
        let mut pcb = demo_pcb();
        pcb.footprints[0].designator = "U1".into();
        pcb.footprints[0].designator_offset = None;
        pcb.footprints[0].designator_style = None;
        pcb
    }

    #[test]
    fn a_designator_without_a_style_sits_above_its_part_as_before() {
        let pcb = board_with_designator();
        let f = &pcb.footprints[0];
        let def: &FootprintDef = pcb.def_of(f).expect("the demo part has a definition");
        let bb = fp_bbox_with(f, def);
        let at = designator_anchor(&pcb, 0).expect("anchor");
        assert!((at.x - bb.center().x).abs() < 1e-4 && (at.y - (bb.min.y - DESIGNATOR_GAP_MM)).abs() < 1e-4);
        let r = designator_rect(&pcb, 0).expect("box");
        assert!((r.max.y - at.y).abs() < 1e-4, "the default bottom edge sits on the point");
    }

    #[test]
    fn the_selection_of_a_designator_is_its_own_and_not_the_parts() {
        let pcb = board_with_designator();
        let at = designator_anchor(&pcb, 0).expect("anchor");
        let r = designator_rect(&pcb, 0).expect("box");
        // A point on the text is the designator, one on the part's body is the part (not this function).
        assert_eq!(designator_hits(&pcb, r.center(), 0.0, false, false).first().copied(), Some(0));
        let body = fp_bbox_with(&pcb.footprints[0], pcb.def_of(&pcb.footprints[0]).expect("def")).center();
        assert_eq!(
            designator_hits(&pcb, body, 0.0, false, false).first().copied(),
            None,
            "the part body is not the designator"
        );
        assert!(at.y < body.y, "the designator is above the body");
    }

    #[test]
    fn the_offset_follows_the_footprint_when_it_moves_and_turns() {
        let mut pcb = board_with_designator();
        // Put the designator 3 mm to the right of the origin, then move and turn the part.
        let p0 = pcb.footprints[0].pos;
        assert!(set_designator_anchor(&mut pcb, 0, pos2(p0[0].mm() + 3.0, p0[1].mm())));
        let before = designator_anchor(&pcb, 0).expect("anchor");
        let rel_before = before - vec2_of_pt(pcb.footprints[0].pos);
        assert!((rel_before.x - 3.0).abs() < 1e-3 && rel_before.y.abs() < 1e-3);
        // Moved by (10, 5) mm: the designator moves with it.
        pcb.footprints[0].pos = pt_from_mm_f32([pcb.footprints[0].pos[0].mm() + 10.0, pcb.footprints[0].pos[1].mm() + 5.0]);
        let moved = designator_anchor(&pcb, 0).expect("anchor");
        assert!((moved - before - eframe::egui::vec2(10.0, 5.0)).length() < 1e-3);
        // Turned by 90 degrees: the offset of 3 mm to the right becomes 3 mm down (or up), about the origin.
        pcb.footprints[0].rot_deg = 90.0;
        let turned = designator_anchor(&pcb, 0).expect("anchor");
        let rel = turned - vec2_of_pt(pcb.footprints[0].pos);
        assert!((rel.length() - 3.0).abs() < 1e-3, "the distance to the origin is kept: {rel:?}");
        assert!(rel.x.abs() < 1e-3, "a quarter turn moves it off the x axis: {rel:?}");
    }

    #[test]
    fn the_plate_turn_and_mirror_keep_the_strokes_about_the_anchor() {
        let mut pcb = board_with_designator();
        pcb.footprints[0].designator = "R12".into();
        let f0 = pcb.footprints[0].clone();
        let def = pcb.def_of(&f0).expect("def").clone();
        let plain = designator_plate(&f0, &def).expect("plate");
        let mut turned = plain.clone();
        turned.rot_deg = 45.0;
        turned.bottom = true;
        let a = designator_strokes_mm(&plain);
        let b = designator_strokes_mm(&turned);
        // A turn and a mirror about the anchor keep every stroke point at its distance from the anchor.
        let dist = |s: &Vec<Vec<[f64; 2]>>| {
            let mut d: Vec<f64> = s
                .iter()
                .flatten()
                .map(|p| ((p[0] - plain.at.x as f64).powi(2) + (p[1] - plain.at.y as f64).powi(2)).sqrt())
                .collect();
            d.sort_by(|x, y| x.partial_cmp(y).unwrap());
            d
        };
        let (da, db) = (dist(&a), dist(&b));
        assert_eq!(da.len(), db.len());
        assert!(da.iter().zip(&db).all(|(x, y)| (x - y).abs() < 1e-6));
        // A quarter turn swaps the width and the height of the text's box.
        let mut q = plain.clone();
        q.rot_deg = 90.0;
        let (w, h) = (bbox_w_h(&a), bbox_w_h(&designator_strokes_mm(&q)));
        assert!((w.0 - h.1).abs() < 1e-4 && (w.1 - h.0).abs() < 1e-4, "{w:?} {h:?}");
    }

    fn bbox_w_h(s: &[Vec<[f64; 2]>]) -> (f64, f64) {
        let pts: Vec<[f64; 2]> = s.iter().flatten().copied().collect();
        let x0 = pts.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        let x1 = pts.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
        let y0 = pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let y1 = pts.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        (x1 - x0, y1 - y0)
    }

    fn vec2_of_pt(p: Pt) -> Pos2 {
        pos2(p[0].mm(), p[1].mm())
    }

    #[test]
    fn a_part_without_a_style_is_saved_as_before() {
        // The new fields are left out of the file while they are unset, so older boards read and write the same.
        let pcb = board_with_designator();
        let json = serde_json::to_string(&pcb.footprints[0]).expect("writes");
        assert!(!json.contains("designator_style") && !json.contains("designator_offset"), "{json}");
        let text = PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [crate::units::Nm::ZERO; 2],
            text: "T".into(),
            height: crate::units::Nm::from_mm(1.0),
            style: None,
        };
        assert!(!serde_json::to_string(&text).expect("writes").contains("style"));
        // A part saved by the older build (no fields at all) reads with no style and no offset.
        let mut old = serde_json::to_value(&pcb.footprints[0]).expect("value");
        old.as_object_mut().expect("object").retain(|k, _| !k.starts_with("designator_"));
        let back: Footprint = serde_json::from_value(old).expect("reads");
        assert!(back.designator_style.is_none() && back.designator_offset.is_none());
    }

    #[test]
    fn a_designator_drag_sets_an_offset_that_keeps_the_part_still() {
        let mut pcb = board_with_designator();
        let at = designator_anchor(&pcb, 0).expect("anchor");
        let p = pt_from_mm_f32([at.x + 2.0, at.y - 1.0]);
        assert!(drag_designator(&mut pcb, 0, p));
        assert_eq!(pcb.footprints[0].pos, board_with_designator().footprints[0].pos, "the part does not move");
        let now = designator_anchor(&pcb, 0).expect("anchor");
        assert!((now - pos2(at.x + 2.0, at.y - 1.0)).length() < 1e-3);
        assert!(!drag_designator(&mut pcb, 0, p), "the same place is no change");
    }

    #[test]
    fn a_text_box_follows_its_anchor() {
        let mut t = PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [crate::units::Nm::from_mm(10.0), crate::units::Nm::from_mm(10.0)],
            text: "ABCD".into(),
            height: crate::units::Nm::from_mm(2.0),
            style: None,
        };
        let centred = string_rect(&t);
        assert!((centred.center().x - 10.0).abs() < 1e-3 && (centred.center().y - 10.0).abs() < 1e-3);
        t.style = Some(TextStyle {
            align: TbAlign::Left,
            valign: TbVAlign::Top,
            ..TextStyle::default()
        });
        let corner = string_rect(&t);
        assert!(
            (corner.min.x - 10.0).abs() < 1e-3 && (corner.min.y - 10.0).abs() < 1e-3,
            "left top: the box hangs right and down"
        );
        t.style = Some(TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Bottom,
            ..TextStyle::default()
        });
        let far = string_rect(&t);
        assert!(
            (far.max.x - 10.0).abs() < 1e-3 && (far.max.y - 10.0).abs() < 1e-3,
            "right bottom: the box hangs left and up"
        );
    }

    #[test]
    fn a_multi_line_text_hangs_from_its_bottom_right_anchor() {
        // Two lines of 2 mm: the box is as wide as the longer line (4 characters) and 2 pitches (1.2 each) high.
        let mut t = PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: [crate::units::Nm::from_mm(10.0), crate::units::Nm::from_mm(10.0)],
            text: "AB\nCDEF".into(),
            height: crate::units::Nm::from_mm(2.0),
            style: None,
        };
        t.style = Some(TextStyle {
            align: TbAlign::Right,
            valign: TbVAlign::Bottom,
            ..TextStyle::default()
        });
        let r = string_rect(&t);
        assert!(
            (r.max.x - 10.0).abs() < 1e-3 && (r.max.y - 10.0).abs() < 1e-3,
            "the anchor is the bottom right corner: {r:?}"
        );
        assert!((r.width() - 4.0 * 2.0 * 0.62).abs() < 1e-3, "width of the longest line: {}", r.width());
        assert!((r.height() - 2.0 * 1.2 * 2.0).abs() < 1e-3, "height of two lines: {}", r.height());
        // The same text with one line has the box of one line.
        t.text = "CDEF".into();
        let one = string_rect(&t);
        assert!((one.height() - 2.4).abs() < 1e-3);
    }

    #[test]
    fn a_designator_text_of_the_definition_sets_the_default_place_and_look() {
        use crate::model::{Footprint, FpText, Layer};
        use crate::units::Nm;
        let mut def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::ZERO, Nm::from_mm(-3.0)],
            text: ".Designator".into(),
            height: Nm::from_mm(0.8),
            rot_deg: 0.0,
            style: Some(TextStyle {
                align: TbAlign::Left,
                valign: TbVAlign::Top,
                ..TextStyle::default()
            }),
        });
        let mut f = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            footprint: "T".into(),
            designator: "R9".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: false,
            uid: 1,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        let at = designator_anchor_fp(&f, &def);
        assert!((at.x - 0.0).abs() < 1e-4 && (at.y + 3.0).abs() < 1e-4, "{at:?}");
        let style = designator_style_fp(&f, &def).expect("the text's look");
        assert_eq!((style.align, style.valign, style.size), (TbAlign::Left, TbVAlign::Top, Some(0.8)));
        assert!((designator_height(&f, &def) - 0.8).abs() < 1e-6);
        // Moving the designator on the board (its own offset) wins over the definition's default place.
        f.designator_offset = Some(pt_from_mm_f32([1.0, 1.0]));
        let moved = designator_anchor_fp(&f, &def);
        assert!((moved.x - 1.0).abs() < 1e-4 && (moved.y - 1.0).abs() < 1e-4, "{moved:?}");
    }

    #[test]
    fn without_a_designator_text_the_designator_is_as_before() {
        use crate::model::Footprint;
        use crate::units::Nm;
        let def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let f = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            footprint: "T".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: false,
            uid: 1,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        assert!(designator_style_fp(&f, &def).is_none());
        assert_eq!(designator_height(&f, &def), DESIGNATOR_HEIGHT_MM);
    }

    #[test]
    fn a_turned_designator_has_the_box_of_its_turned_corners_and_space_turns_it() {
        let mut pcb = board_with_designator();
        let upright = designator_rect(&pcb, 0).expect("box");
        pcb.footprints[0].designator_rot = 45.0;
        let turned = designator_rect(&pcb, 0).expect("box");
        assert!(
            turned.width() > upright.width() && turned.height() > upright.height(),
            "a 45 degree box is larger"
        );
        assert_eq!(designator_hits(&pcb, turned.center(), 0.0, false, false).first().copied(), Some(0));
        // An old file has no designator_rot: it reads as upright.
        let json = serde_json::to_value(&pcb.footprints[0]).expect("json");
        let mut old = json.clone();
        old.as_object_mut().expect("object").remove("designator_rot");
        let back: Footprint = serde_json::from_value(old).expect("an old footprint");
        assert_eq!(back.designator_rot, 0.0);
    }
}
