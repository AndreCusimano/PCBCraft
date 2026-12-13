//! Inline rename of a net label or a port by double click: a text field lies on the schematic over the name. Enter or a
//! click elsewhere commits it, Esc cancels. The commit writes the same field the Properties name row writes (the label's
//! text, the port's name) as one undo step.

use super::edit::push_undo;
use super::obj_point;
use super::text_style;
use super::{flag, selection, Sel, Sheet, SheetState, View};
use crate::model::TbAlign;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Id, Key, Margin, Order, Rect, TextEdit, Ui};

/// The field open on the schematic: the object it renames, the text typed so far, and whether it has the focus yet.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineName {
    pub sel: Sel,
    pub text: String,
    pub focused: bool,
}

/// True for the objects that can be renamed inline.
pub fn can_rename(sel: Sel) -> bool {
    matches!(sel, Sel::Label(_) | Sel::Port(_))
}

/// The name of `sel` as the document has it, None for other objects.
pub fn name_of(sheet: &Sheet, sel: Sel) -> Option<String> {
    match sel {
        Sel::Label(i) => sheet.labels.get(i).map(|l| l.text.clone()),
        Sel::Port(i) => sheet.ports.get(i).map(|p| p.name.clone()),
        _ => None,
    }
}

/// Writes the name `text` into the object `sel`, as one undo step (the state before is pushed first). An empty name
/// or an unchanged one, or an object that has no name, changes nothing. True when the sheet changed.
pub fn set_name(sheet: &mut Sheet, st: &mut SheetState, sel: Sel, text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || name_of(sheet, sel).is_none_or(|n| n == text) {
        return false;
    }
    push_undo(sheet, st);
    match sel {
        Sel::Label(i) => {
            if let Some(l) = sheet.labels.get_mut(i) {
                l.text = text.to_string();
            }
        }
        Sel::Port(i) => {
            if let Some(p) = sheet.ports.get_mut(i) {
                p.name = text.to_string();
            }
        }
        _ => return false,
    }
    true
}

/// Opens the field on `sel` (a double click). Nothing opens for a locked object or one with no name.
pub fn start(sheet: &Sheet, st: &mut SheetState, sel: Sel) {
    if !can_rename(sel) || selection::is_locked(sheet, sel) {
        return;
    }
    if let Some(text) = name_of(sheet, sel) {
        st.sel = sel;
        st.multi.clear();
        st.inline_name = Some(InlineName { sel, text, focused: false });
    }
}

/// True when the name of `sel` is not drawn on the sheet: the field is open over it, and shows the name instead.
pub fn hides_name(inline: Option<&InlineName>, sel: Sel) -> bool {
    inline.is_some_and(|i| i.sel == sel)
}

/// Where the name of `sel` is laid out on the sheet, in sheet units: its box, the alignment along the line, and whether
/// the text runs up or down (a quarter turn). None for objects that have no name to rename.
pub fn name_text(sheet: &Sheet, sel: Sel) -> Option<(Rect, TbAlign, bool)> {
    match sel {
        Sel::Label(i) => {
            let l = sheet.labels.get(i)?;
            if text_style::label_is_plain(l) {
                // Drawn left-bottom at the label point (`sheet::mod`), 8 units high.
                let p = text_style::label_point(l.pos);
                let ts = text_style::text_size(&l.text, 8.0);
                return Some((Rect::from_min_size(pos2(p.x, p.y - ts.y), ts), TbAlign::Left, false));
            }
            let (at, s, rot) = text_style::label_frame(l);
            let size = text_style::size_or(Some(&s), 8.0);
            Some((text_style::sheet_box(at, &l.text, size, &s, rot), s.align, rot % 2 == 1))
        }
        Sel::Port(i) => {
            // A port's name is centred in its body; a plain port turned a quarter reads up or down.
            let p = sheet.ports.get(i)?;
            let size = text_style::size_or(p.style.as_ref(), flag::PORT_TEXT);
            let ts = text_style::text_size(&p.name, size);
            let vertical = p.style.is_none() && p.rot % 2 == 1;
            let ts = if vertical { vec2(ts.y, ts.x) } else { ts };
            Some((Rect::from_center_size(obj_point::port_bbox(p).center(), ts), TbAlign::Center, vertical))
        }
        _ => None,
    }
}

/// The alignment of the typed text in the field: the text's own alignment along its line. A text that runs up or down
/// is centred in its field, as it is on the sheet.
pub fn text_align(align: TbAlign, vertical: bool) -> egui::Align {
    match (align, vertical) {
        (_, true) | (TbAlign::Center, _) => egui::Align::Center,
        (TbAlign::Left, _) => egui::Align::Min,
        (TbAlign::Right, _) => egui::Align::Max,
    }
}

/// The box of the open field for a text laid out at `text` (screen pixels). The field has the text's font height and
/// keeps the text's alignment along the line: its left, middle or right stays where the text's is. It is at least
/// `min_w` wide. A text that runs up or down keeps the field horizontal, centred on the text.
pub fn field_box(text: Rect, align: TbAlign, vertical: bool, min_w: f32) -> Rect {
    if vertical {
        // The font height of a turned text is its width; its length runs along the field.
        let w = text.height().max(min_w);
        return Rect::from_center_size(text.center(), vec2(w, text.width()));
    }
    let w = text.width().max(min_w);
    let x = match align {
        TbAlign::Left => text.min.x,
        TbAlign::Center => text.center().x - w / 2.0,
        TbAlign::Right => text.max.x - w,
    };
    Rect::from_min_size(pos2(x, text.min.y), vec2(w, text.height()))
}

/// Draws the open field over the schematic and handles its keys. A field whose object was deselected is dropped.
/// Returns true when the sheet changed (a commit).
pub fn show(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, v: &View) -> bool {
    let Some(mut ins) = st.inline_name.take() else { return false };
    if st.sel != ins.sel || !st.multi.is_empty() {
        return false;
    }
    let Some((r, align, vertical)) = name_text(sheet, ins.sel) else {
        return false;
    };
    let screen = Rect::from_two_pos(v.to_screen(r.min), v.to_screen(r.max));
    // The font height of the text on screen (its width when it runs up or down).
    let px = (if vertical { screen.width() } else { screen.height() }).max(6.0);
    let typed_w = ins.text.chars().count() as f32 * px * 0.6 + 16.0;
    let at = field_box(screen, align, vertical, typed_w);
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    let mut resp_out = None;
    egui::Area::new(Id::new("sheet_inline_name"))
        .order(Order::Foreground)
        .fixed_pos(at.min)
        .show(ui.ctx(), |ui| {
            // White field, black text, a thin border (the frame of the field); no extra padding, so the text sits where it was.
            let resp = ui.add(
                TextEdit::singleline(&mut ins.text)
                    .font(FontId::proportional(px))
                    .desired_width((at.width() - 4.0).max(8.0))
                    .margin(Margin::symmetric(2, 0))
                    // The typed text lines up as the object's own name does (centred for a port).
                    .horizontal_align(text_align(align, vertical))
                    .background_color(Color32::WHITE)
                    .text_color(Color32::BLACK),
            );
            resp_out = Some(resp);
        });
    let Some(resp) = resp_out else { return false };
    if !ins.focused {
        resp.request_focus();
        ins.focused = true;
    }
    if esc {
        // Cancel: the typed text is dropped and the document stays as it was.
        ui.ctx().memory_mut(|m| m.surrender_focus(resp.id));
        return false;
    }
    if resp.lost_focus() {
        // Enter or a click elsewhere: commit as the Properties name field does.
        let text = ins.text.clone();
        return set_name(sheet, st, ins.sel, &text);
    }
    st.inline_name = Some(ins);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NetLabel, Port, PortIo};

    fn label(text: &str) -> NetLabel {
        NetLabel {
            locked: false,
            pos: [10.0, 10.0],
            text: text.into(),
            rot: 0,
            style: None,
        }
    }

    #[test]
    fn a_rename_is_one_undo_step_and_writes_the_label_text() {
        let mut sheet = Sheet {
            labels: vec![label("VCC")],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        assert!(set_name(&mut sheet, &mut st, Sel::Label(0), "  VDD  "));
        assert_eq!(sheet.labels[0].text, "VDD", "trimmed, as the Properties name");
        assert_eq!(st.undo.len(), 1, "one undo step");
        assert_eq!(st.undo[0].labels[0].text, "VCC", "the step keeps the state before");
    }

    #[test]
    fn a_port_rename_writes_its_name_and_an_empty_or_same_name_changes_nothing() {
        let port = Port {
            locked: false,
            pos: [0.0, 0.0],
            name: "CLK".into(),
            io: PortIo::Input,
            rot: 0,
            width: 40.0,
            style: None,
        };
        let mut sheet = Sheet {
            ports: vec![port],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        assert!(!set_name(&mut sheet, &mut st, Sel::Port(0), "   "), "an empty name is refused");
        assert!(!set_name(&mut sheet, &mut st, Sel::Port(0), "CLK"), "the same name is no change");
        assert!(st.undo.is_empty());
        assert!(set_name(&mut sheet, &mut st, Sel::Port(0), "SCK"));
        assert_eq!(sheet.ports[0].name, "SCK");
    }

    #[test]
    fn the_open_field_hides_only_the_name_of_its_own_object() {
        let open = InlineName {
            sel: Sel::Port(1),
            text: "CLK".into(),
            focused: true,
        };
        assert!(hides_name(Some(&open), Sel::Port(1)));
        assert!(!hides_name(Some(&open), Sel::Port(0)), "another port is drawn");
        assert!(!hides_name(Some(&open), Sel::Label(1)), "a label of the same index is drawn");
        assert!(!hides_name(None, Sel::Port(1)), "no field, nothing hidden");
    }

    #[test]
    fn a_plain_label_name_is_placed_left_at_its_text() {
        // The text of a plain label is drawn left-bottom at (x + 1, y - 1), 8 units high.
        let sheet = Sheet {
            labels: vec![label("VCC")],
            ..Sheet::default()
        };
        let (r, align, vertical) = name_text(&sheet, Sel::Label(0)).unwrap();
        assert_eq!(align, TbAlign::Left);
        assert!(!vertical);
        assert_eq!(r.min, pos2(11.0, 1.0), "top-left: the label point less the text height");
        assert!((r.height() - 8.0).abs() < 1e-4);
        assert!(r.width() > 8.0, "three characters wide");
    }

    #[test]
    fn a_port_name_is_centred_in_its_body() {
        let port = Port {
            locked: false,
            pos: [100.0, 100.0],
            name: "CLK".into(),
            io: PortIo::Input,
            rot: 0,
            width: 40.0,
            style: None,
        };
        let sheet = Sheet {
            ports: vec![port],
            ..Sheet::default()
        };
        let (r, align, vertical) = name_text(&sheet, Sel::Port(0)).unwrap();
        assert_eq!(align, TbAlign::Center);
        assert!(!vertical);
        assert!(
            r.center().distance(pos2(120.0, 100.0)) < 1e-3,
            "the middle of the 40 unit body: {:?}",
            r.center()
        );
    }

    #[test]
    fn a_turned_port_name_reads_up_and_its_box_is_swapped() {
        let port = Port {
            locked: false,
            pos: [100.0, 100.0],
            name: "CLK".into(),
            io: PortIo::Input,
            rot: 1,
            width: 40.0,
            style: None,
        };
        let sheet = Sheet {
            ports: vec![port],
            ..Sheet::default()
        };
        let (r, _, vertical) = name_text(&sheet, Sel::Port(0)).unwrap();
        assert!(vertical);
        assert!((r.width() - 8.0).abs() < 1e-4, "the font height is across the body");
        assert!(r.height() > 8.0, "the name runs along it");
    }

    #[test]
    fn the_field_keeps_the_text_font_height_and_its_alignment() {
        let text = Rect::from_min_size(pos2(100.0, 50.0), vec2(60.0, 16.0));
        let left = field_box(text, TbAlign::Left, false, 40.0);
        assert_eq!(left.min.x, 100.0, "left stays on the text's left");
        assert_eq!(left.height(), 16.0, "the text's font height");
        assert_eq!(left.center().y, text.center().y, "on the text's line");
        let centre = field_box(text, TbAlign::Center, false, 40.0);
        assert_eq!(centre.center().x, text.center().x);
        let right = field_box(text, TbAlign::Right, false, 40.0);
        assert_eq!(right.max.x, 160.0, "right stays on the text's right");
    }

    #[test]
    fn the_field_is_at_least_as_wide_as_asked_and_grows_from_its_anchor() {
        let text = Rect::from_min_size(pos2(100.0, 50.0), vec2(20.0, 16.0));
        assert_eq!(field_box(text, TbAlign::Left, false, 90.0).width(), 90.0);
        assert_eq!(field_box(text, TbAlign::Right, false, 90.0).max.x, 120.0, "a right field grows to the left");
        assert_eq!(field_box(text, TbAlign::Left, false, 10.0).width(), 20.0, "never narrower than the text");
    }

    #[test]
    fn the_typed_text_lines_up_as_the_name_does() {
        assert_eq!(text_align(TbAlign::Center, false), egui::Align::Center, "a port's name");
        assert_eq!(text_align(TbAlign::Left, false), egui::Align::Min);
        assert_eq!(text_align(TbAlign::Right, false), egui::Align::Max);
        assert_eq!(text_align(TbAlign::Right, true), egui::Align::Center, "a turned text is centred");
    }

    #[test]
    fn a_turned_text_gets_a_horizontal_field_centred_on_it() {
        // A text that runs up: 8 units across, 60 long.
        let text = Rect::from_min_size(pos2(100.0, 50.0), vec2(8.0, 60.0));
        let f = field_box(text, TbAlign::Left, true, 40.0);
        assert_eq!(f.height(), 8.0, "the font height, across");
        assert_eq!(f.width(), 60.0, "the name length, along");
        assert_eq!(f.center(), text.center(), "centred on the text");
    }

    #[test]
    fn only_labels_and_ports_rename_inline() {
        assert!(can_rename(Sel::Label(0)) && can_rename(Sel::Port(0)));
        assert!(!can_rename(Sel::Part(0)) && !can_rename(Sel::Wire(0)));
        let sheet = Sheet {
            labels: vec![label("A")],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        start(&sheet, &mut st, Sel::Wire(0));
        assert!(st.inline_name.is_none());
        start(&sheet, &mut st, Sel::Label(0));
        assert_eq!(st.inline_name.as_ref().map(|i| i.text.clone()), Some("A".to_string()));
    }
}
