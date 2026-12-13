//! "Mixed value" fields of the multi-selection Properties (board and schematic). Each field shows the value
//! that every selected object shares, or "—" (a dash) when they differ; a value typed or picked is returned once, and
//! the caller applies it to every selected object in the same frame (so the edit is one undo step).
//!
//! - `common`: the shared value of a list, or None (mixed).
//! - `MixedF32`: a number typed in a text box (applied on Enter or when the box loses focus), with a suffix.
//! - `MixedBool`: a two-way choice (Yes / No, Locked / Unlocked...) as a small combo; "—" when mixed.
//! - `MixedChoice<T>`: a combo over a list of values; "—" when mixed.
//! - `MixedText`: a single-line text, applied on Enter or when it loses focus.

use eframe::egui::{self, Ui};

/// Shown where the selected objects hold different values (a long dash, U+2014).
pub const MIXED: &str = "\u{2014}";

/// The value that all of `vals` share, or None when they differ (or there are none).
pub fn common<T: PartialEq>(vals: impl IntoIterator<Item = T>) -> Option<T> {
    let mut it = vals.into_iter();
    let first = it.next()?;
    for v in it {
        if v != first {
            return None;
        }
    }
    Some(first)
}

/// The text a mixed field shows for `v`: the formatted value, or the mixed dash.
pub fn shown<T>(v: Option<T>, fmt: impl FnOnce(T) -> String) -> String {
    v.map_or(MIXED.to_string(), fmt)
}

/// A text box that shows `shown` while it is not focused and returns the typed text when Enter is pressed or
/// the box loses focus with a different text.
fn commit_box(ui: &mut Ui, id: egui::Id, shown: &str, width: f32) -> Option<String> {
    let key = egui::Id::new(("mixed_field", id));
    let mut buf = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| shown.to_string());
    let resp = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(width));
    // A mixed field opens empty, so the person types a fresh value.
    if resp.gained_focus() && shown == MIXED {
        buf.clear();
    }
    let mut out = None;
    if resp.lost_focus() {
        // An empty box on a mixed field applies nothing.
        let untouched = buf.is_empty() && shown == MIXED;
        if buf != shown && !untouched {
            out = Some(buf.clone());
        }
        buf = shown.to_string();
    } else if !resp.has_focus() {
        buf = shown.to_string();
    }
    ui.data_mut(|d| d.insert_temp(key, buf));
    out
}

/// Reads a number with an optional suffix (`suffix` trimmed, e.g. "°" or "mm").
pub fn parse_f32(text: &str, suffix: &str) -> Option<f32> {
    let t = text.trim();
    let t = t.strip_suffix(suffix.trim()).unwrap_or(t).trim();
    t.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// A number over the selected objects.
pub struct MixedF32<'a> {
    id: egui::Id,
    cur: Option<f32>,
    suffix: &'a str,
    decimals: usize,
    width: f32,
    range: Option<(f32, f32)>,
}

impl<'a> MixedF32<'a> {
    pub fn new(id: impl std::hash::Hash, cur: Option<f32>) -> Self {
        MixedF32 {
            id: egui::Id::new(id),
            cur,
            suffix: "",
            decimals: 3,
            width: 90.0,
            range: None,
        }
    }
    /// Unit written after the value (" mm", "°").
    pub fn suffix(mut self, s: &'a str) -> Self {
        self.suffix = s;
        self
    }
    pub fn decimals(mut self, d: usize) -> Self {
        self.decimals = d;
        self
    }
    /// Typed values are clamped to this range.
    pub fn range(mut self, lo: f32, hi: f32) -> Self {
        self.range = Some((lo, hi));
        self
    }
    /// The width of the text box in px (default 90).
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// The text shown for the current value.
    pub fn text(&self) -> String {
        let d = self.decimals;
        let suffix = self.suffix;
        shown(self.cur, |v| {
            let s = format!("{v:.d$}");
            let s = if s.contains('.') {
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            } else {
                s
            };
            format!("{s}{suffix}")
        })
    }
    /// The field; Some(new value) when one was typed that differs from the shared value.
    pub fn show(self, ui: &mut Ui) -> Option<f32> {
        let text = self.text();
        let typed = commit_box(ui, self.id, &text, self.width)?;
        let mut v = parse_f32(&typed, self.suffix)?;
        if let Some((lo, hi)) = self.range {
            v = v.clamp(lo, hi);
        }
        (Some(v) != self.cur).then_some(v)
    }
}

/// A flag over the selected objects, shown as a combo of its two names.
pub struct MixedBool<'a> {
    id: egui::Id,
    cur: Option<bool>,
    on: &'a str,
    off: &'a str,
}

impl<'a> MixedBool<'a> {
    pub fn new(id: impl std::hash::Hash, cur: Option<bool>) -> Self {
        MixedBool {
            id: egui::Id::new(id),
            cur,
            on: "Yes",
            off: "No",
        }
    }
    /// The names of the two values (default Yes / No).
    pub fn names(mut self, on: &'a str, off: &'a str) -> Self {
        self.on = on;
        self.off = off;
        self
    }
    fn opts(&self) -> [(bool, String); 2] {
        [(true, self.on.to_string()), (false, self.off.to_string())]
    }
    /// Some(new value) when the other value (or either, when mixed) was picked.
    pub fn show(self, ui: &mut Ui) -> Option<bool> {
        MixedChoice::new(self.id, self.cur, &self.opts()).show(ui)
    }
}

/// A small axis letter ("X" or "Y") in front of a location field.
fn axis_letter(ui: &mut Ui, letter: &str) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 22.0), egui::Sense::hover());
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(13.0),
        crate::ui_kit::pal::WEAK,
    );
}

/// An absolute location over the selected objects: one row with the label, then X and Y, each a 76 px number with
/// its letter in front. `x` / `y` are the shared values (None where they differ, shown "—"). Returns the X and the Y
/// typed in this frame (Some only for the one that was typed).
pub fn xy_row(ui: &mut Ui, id: &str, label: &str, x: Option<f32>, y: Option<f32>, suffix: &str, decimals: usize) -> (Option<f32>, Option<f32>) {
    let mut out = (None, None);
    crate::ui_kit::prop_row(ui, label, |ui| {
        // Letter (10) + field (76), a gap of 8, then the same for Y: 180 px, the whole value column.
        ui.spacing_mut().item_spacing.x = 0.0;
        axis_letter(ui, "X");
        out.0 = MixedF32::new((id, "x"), x).suffix(suffix).decimals(decimals).width(76.0).show(ui);
        ui.add_space(8.0);
        axis_letter(ui, "Y");
        out.1 = MixedF32::new((id, "y"), y).suffix(suffix).decimals(decimals).width(76.0).show(ui);
    });
    out
}

/// The label of the mirror row (`mirror_row`, `mirror_row_mixed`).
pub const MIRROR_LABEL: &str = "Mirror";

/// The mirror flags over the selected objects, on one row laid out like `xy_row`: the label "Mirror", then X and
/// its box, a gap, Y and its box. `x` / `y` are the shared flags (None where they differ: a box with a dash).
/// Returns the X and the Y clicked in this frame (Some(new value) only for the box that was clicked; a mixed box
/// turns on).
pub fn mirror_row_mixed(ui: &mut Ui, id: &str, x: Option<bool>, y: Option<bool>) -> (Option<bool>, Option<bool>) {
    let mut out = (None, None);
    crate::ui_kit::prop_row(ui, MIRROR_LABEL, |ui| {
        // Letter (10), a gap of 4, the 16 px box; then 8 more than the location row's gap before Y, so the Y
        // letter sits over the Y of a Location row.
        ui.spacing_mut().item_spacing.x = 0.0;
        for (k, (letter, cur)) in [("X", x), ("Y", y)].into_iter().enumerate() {
            if k == 1 {
                ui.add_space(8.0 + 76.0 - 4.0 - 16.0);
            }
            axis_letter(ui, letter);
            ui.add_space(4.0);
            let cell = ui.push_id((id, letter), |ui| crate::ui_kit::tri_checkbox(ui, cur, ""));
            #[cfg(test)]
            crate::ui_kit::test_record(ui, ("mirror_rects", id), cell.response.rect);
            let picked = cell.inner;
            if k == 0 {
                out.0 = picked;
            } else {
                out.1 = picked;
            }
        }
    });
    out
}

/// The mirror flags of one object (`mirror_row_mixed` with both values known). True when one was flipped.
pub fn mirror_row(ui: &mut Ui, id: &str, mirror_x: &mut bool, mirror_y: &mut bool) -> bool {
    let (x, y) = mirror_row_mixed(ui, id, Some(*mirror_x), Some(*mirror_y));
    if let Some(v) = x {
        *mirror_x = v;
    }
    if let Some(v) = y {
        *mirror_y = v;
    }
    x.is_some() || y.is_some()
}

/// The X and Y boxes of the mirror rows `id` drawn in the last pass (tests): pairs in drawing order.
#[cfg(test)]
pub fn mirror_rects(ctx: &egui::Context, id: &str) -> Vec<egui::Rect> {
    crate::ui_kit::test_records(ctx, ("mirror_rects", id))
}

/// A yes / no flag over the selected objects: a tri-state box (a dash when they differ), with its text.
pub struct MixedCheck {
    id: egui::Id,
    cur: Option<bool>,
}

impl MixedCheck {
    pub fn new(id: impl std::hash::Hash, cur: Option<bool>) -> Self {
        MixedCheck { id: egui::Id::new(id), cur }
    }
    /// Some(new value) when the box was clicked (a mixed box turns on, a ticked one turns off).
    pub fn show(self, ui: &mut Ui) -> Option<bool> {
        ui.push_id(self.id, |ui| crate::ui_kit::tri_checkbox(ui, self.cur, "")).inner
    }
}

/// A value from a list, over the selected objects.
pub struct MixedChoice<'a, T> {
    id: egui::Id,
    cur: Option<T>,
    opts: &'a [(T, String)],
}

impl<'a, T: PartialEq + Copy> MixedChoice<'a, T> {
    pub fn new(id: impl std::hash::Hash, cur: Option<T>, opts: &'a [(T, String)]) -> Self {
        MixedChoice {
            id: egui::Id::new(id),
            cur,
            opts,
        }
    }
    pub fn text(&self) -> String {
        match self.cur {
            None => MIXED.to_string(),
            Some(c) => self.opts.iter().find(|(v, _)| *v == c).map_or_else(String::new, |(_, n)| n.clone()),
        }
    }
    /// Some(value) when a value other than the shared one was picked.
    pub fn show(self, ui: &mut Ui) -> Option<T> {
        let mut picked = None;
        let text = self.text();
        crate::ui_kit::combo(ui, self.id, text, crate::ui_kit::ComboW::Medium, |ui| {
            for (v, name) in self.opts {
                if ui.selectable_label(self.cur == Some(*v), name.as_str()).clicked() {
                    picked = Some(*v);
                }
            }
        });
        picked.filter(|v| Some(*v) != self.cur)
    }
}

/// A single-line text over the selected objects.
pub struct MixedText<'a> {
    id: egui::Id,
    cur: Option<&'a str>,
    width: f32,
}

impl<'a> MixedText<'a> {
    pub fn new(id: impl std::hash::Hash, cur: Option<&'a str>) -> Self {
        MixedText {
            id: egui::Id::new(id),
            cur,
            width: crate::ui_kit::FORM_VALUE_W,
        }
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// Some(text) when a different text was entered.
    pub fn show(self, ui: &mut Ui) -> Option<String> {
        let text = self.cur.map_or(MIXED.to_string(), str::to_string);
        let typed = commit_box(ui, self.id, &text, self.width)?;
        (Some(typed.as_str()) != self.cur).then_some(typed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_is_the_shared_value_or_none() {
        assert_eq!(common([1, 1, 1]), Some(1));
        assert_eq!(common([1, 2]), None);
        assert_eq!(common(Vec::<u8>::new()), None);
    }

    #[test]
    fn a_mixed_field_shows_a_dash() {
        assert_eq!(MixedF32::new("a", None).suffix("°").text(), "\u{2014}");
        assert_eq!(MixedF32::new("a", Some(90.0)).suffix("°").text(), "90°");
        assert_eq!(MixedF32::new("a", Some(0.25)).suffix(" mm").text(), "0.25 mm");
        let b = MixedBool::new("b", Some(true)).names("Locked", "Unlocked");
        assert_eq!(MixedChoice::new("b", b.cur, &b.opts()).text(), "Locked");
        let b = MixedBool::new("b", None);
        assert_eq!(MixedChoice::new("b", b.cur, &b.opts()).text(), "\u{2014}");
        let opts = [(1u8, "One".to_string()), (2, "Two".to_string())];
        assert_eq!(MixedChoice::new("c", None, &opts).text(), "\u{2014}");
        assert_eq!(MixedChoice::new("c", Some(2u8), &opts).text(), "Two");
    }

    #[test]
    fn a_tri_checkbox_cycles_mixed_to_on_to_off() {
        use crate::ui_kit::next_tri;
        assert!(next_tri(None));
        assert!(!next_tri(Some(true)));
        assert!(next_tri(Some(false)));
        // Two clicks from a mixed box: on for everyone, then off for everyone.
        assert!(!next_tri(Some(next_tri(None))));
    }

    #[test]
    fn typed_numbers_read_with_or_without_their_unit() {
        assert_eq!(parse_f32("45°", "°"), Some(45.0));
        assert_eq!(parse_f32(" 0.3 mm", " mm"), Some(0.3));
        assert_eq!(parse_f32("\u{2014}", "°"), None);
    }

    mod mirror {
        use super::super::*;
        use crate::ui_kit::{prop_labels, prop_rows, test_drive};

        #[test]
        fn one_mirror_row_holds_x_and_y_boxes_that_flip_their_flag() {
            let ctx = test_drive::ctx();
            let (mut mx, mut my) = (false, true);
            let mut f = |ui: &mut Ui| {
                mirror_row(ui, "m", &mut mx, &mut my);
            };
            test_drive::run(&ctx, vec![], &mut f);
            assert_eq!(prop_labels(&ctx), vec![MIRROR_LABEL], "one row, labelled Mirror");
            let cell = prop_rows(&ctx)[0].1;
            let boxes = mirror_rects(&ctx, "m");
            assert_eq!(boxes.len(), 2, "an X box and a Y box");
            assert!(boxes.iter().all(|b| cell.contains(b.center())), "both in the value cell");
            assert!(boxes[0].right() < boxes[1].left(), "X before Y");
            assert!((boxes[0].center().y - boxes[1].center().y).abs() < 0.5, "on one line");
            test_drive::click(&ctx, boxes[0].center(), &mut f);
            test_drive::click(&ctx, boxes[1].center(), &mut f);
            drop(f);
            assert!(mx, "X ticked");
            assert!(!my, "Y cleared");
        }

        #[test]
        fn a_mixed_mirror_box_turns_on_and_reports_only_its_axis() {
            let ctx = test_drive::ctx();
            let mut got = vec![];
            let mut f = |ui: &mut Ui| {
                let r = mirror_row_mixed(ui, "mm", None, Some(false));
                if r != (None, None) {
                    got.push(r);
                }
            };
            test_drive::run(&ctx, vec![], &mut f);
            let boxes = mirror_rects(&ctx, "mm");
            test_drive::click(&ctx, boxes[0].center(), &mut f);
            test_drive::click(&ctx, boxes[1].center(), &mut f);
            drop(f);
            assert_eq!(got, vec![(Some(true), None), (None, Some(true))], "a mixed X turns on; the clear Y turns on");
        }
    }
}
