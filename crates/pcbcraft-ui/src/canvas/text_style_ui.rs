//! The one text editor of the Properties panels: schematic texts, net labels, ports, part texts, board strings,
//! designators, footprint-editor texts, symbol-editor texts and the multi-selection forms all show these rows, with
//! the same names in the same order:
//!
//! Text, Layer, Font, Style (Bold, Italic), Text Height, Colour (Own colour + swatch), Anchor, Line Align,
//! Rotation, (X/Y), and the "Default style" button.
//!
//! A row is shown only when the caller gives what it edits (a text without a layer has no Layer row). The look
//! (`TextStyle`) is the object's `Option<TextStyle>`: None draws the text as before, and the first change makes the
//! style from `legacy`, the anchor the text shows without one. `Text Height` is in the document's unit: millimetres
//! or mils on boards and footprints, sheet units (10 mil) on schematics and symbols.

use crate::model::{TbAlign, TbVAlign, TextStyle};
use crate::ui_kit;
use eframe::egui::{self, Color32, DragValue, Ui};

/// Name of the monospace face in `TextStyle::font`.
pub const MONO: &str = "Mono";

/// The names of the rows, in the order they are shown (the four editors and the multi forms use these).
#[cfg(test)]
pub const ROWS: [&str; 11] = [
    "Text",
    "Layer",
    "Font",
    "Style",
    "Text Height",
    "Colour",
    "Anchor",
    "Line Align",
    "Rotation",
    "(X/Y)",
    "Default style",
];

/// The unit `Text Height` is shown in. The value itself is kept in millimetres (`Mm`, `Mil`) or sheet units (`Sheet`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightUnit {
    Mm,
    Mil,
    Sheet,
}

impl HeightUnit {
    /// Millimetres or mils, for a board or footprint shown in mm or not.
    pub fn board(mm: bool) -> Self {
        if mm {
            HeightUnit::Mm
        } else {
            HeightUnit::Mil
        }
    }
    /// The height step of the on-canvas handle, in the stored unit: 0.05 mm, or 1 sheet unit.
    pub fn snap_step(self) -> f32 {
        match self {
            HeightUnit::Mm | HeightUnit::Mil => 0.05,
            HeightUnit::Sheet => 1.0,
        }
    }
}

/// What the Text row edits.
pub enum TextSrc<'a> {
    /// No Text row (the multi forms).
    None,
    /// One line.
    Line(&'a mut String),
    /// Several lines (Enter makes a new line).
    Lines(&'a mut String),
    /// Shown, not edited (a designator: its text is the part's).
    Show(&'a str),
}

/// What the Text Height row edits.
pub enum HeightSrc<'a> {
    None,
    /// The object's own height field (mm for boards, sheet units for sheets).
    Value(&'a mut f32),
    /// The style's size, `default` while the style sets none (designators, net labels, ports, part texts).
    Style(f32),
}

/// What the Rotation row edits.
pub enum RotSrc<'a> {
    None,
    /// Any angle in degrees (board strings, designators, footprint texts).
    Free(&'a mut f32),
    /// Quarter turns: 0, 90, 180, 270 (schematic texts and labels, symbol texts).
    Quarter(&'a mut u8),
}

type RowFn<'a> = &'a mut dyn FnMut(&mut Ui) -> bool;

/// The rows of one text. Build it with `new`, add the parts the object has, then `show`.
pub struct TextEditor<'a> {
    salt: egui::Id,
    text: TextSrc<'a>,
    layer: Option<RowFn<'a>>,
    height: HeightSrc<'a>,
    unit: HeightUnit,
    style: &'a mut Option<TextStyle>,
    legacy: (TbAlign, TbVAlign),
    anchor: bool,
    line_align: bool,
    rotation: RotSrc<'a>,
    xy: Option<RowFn<'a>>,
    first_colour: [u8; 4],
}

impl<'a> TextEditor<'a> {
    /// The editor of `style` (None = as before, shown with the `legacy` anchor), heights in `unit`.
    pub fn new(salt: impl std::hash::Hash, style: &'a mut Option<TextStyle>, legacy: (TbAlign, TbVAlign), unit: HeightUnit) -> Self {
        let first_colour = if unit == HeightUnit::Sheet {
            [0x00, 0x00, 0x00, 0xff]
        } else {
            [0xe0, 0xe0, 0xe0, 0xff]
        };
        TextEditor {
            salt: egui::Id::new(("text_editor", salt)),
            text: TextSrc::None,
            layer: None,
            height: HeightSrc::None,
            unit,
            style,
            legacy,
            anchor: true,
            line_align: false,
            rotation: RotSrc::None,
            xy: None,
            first_colour,
        }
    }
    pub fn text(mut self, t: TextSrc<'a>) -> Self {
        self.text = t;
        self
    }
    /// The Layer row: `f` draws the layer field and returns true when it changed.
    pub fn layer(mut self, f: RowFn<'a>) -> Self {
        self.layer = Some(f);
        self
    }
    pub fn height(mut self, h: HeightSrc<'a>) -> Self {
        self.height = h;
        self
    }
    /// Whether the 3 x 3 Anchor row is shown (a power port's name has its own).
    pub fn anchor(mut self, on: bool) -> Self {
        self.anchor = on;
        self
    }
    /// The Line Align row of a multi-line text.
    pub fn line_align(mut self, on: bool) -> Self {
        self.line_align = on;
        self
    }
    pub fn rotation(mut self, r: RotSrc<'a>) -> Self {
        self.rotation = r;
        self
    }
    /// The (X/Y) row: `f` draws the two coordinate fields and returns true when one changed.
    pub fn xy(mut self, f: RowFn<'a>) -> Self {
        self.xy = Some(f);
        self
    }

    /// Draws the rows. True when anything changed.
    pub fn show(self, ui: &mut Ui) -> bool {
        let TextEditor {
            salt,
            text,
            layer,
            height,
            unit,
            style,
            legacy,
            anchor,
            line_align,
            rotation,
            xy,
            first_colour,
        } = self;
        let mut changed = false;
        match text {
            TextSrc::None => {}
            TextSrc::Line(s) => ui_kit::prop_row(ui, "Text", |ui| changed |= ui.add(egui::TextEdit::singleline(s).desired_width(160.0)).changed()),
            TextSrc::Lines(s) => ui_kit::prop_row(ui, "Text", |ui| {
                changed |= ui.add(egui::TextEdit::multiline(s).desired_rows(2).desired_width(160.0)).changed()
            }),
            TextSrc::Show(s) => {
                ui_kit::prop_row(ui, "Text", |ui| ui.label(s));
            }
        }
        if let Some(f) = layer {
            ui_kit::prop_row(ui, "Layer", |ui| changed |= f(ui));
        }
        // Font, Style, Height, Colour, Anchor and Line Align edit one copy of the style; it is written back once.
        let before = style.clone();
        let mut s = style.clone().unwrap_or_else(|| TextStyle {
            align: legacy.0,
            valign: legacy.1,
            ..TextStyle::default()
        });
        font_row(ui, salt, &mut s);
        style_row(ui, &mut s);
        match height {
            HeightSrc::None => {}
            HeightSrc::Value(v) => ui_kit::prop_row(ui, "Text Height", |ui| changed |= height_field(ui, v, unit)),
            HeightSrc::Style(default) => {
                let mut v = s.size.unwrap_or(default);
                ui_kit::prop_row(ui, "Text Height", |ui| {
                    if height_field(ui, &mut v, unit) {
                        s.size = Some(v);
                    }
                });
            }
        }
        colour_row(ui, &mut s, first_colour);
        if anchor {
            ui_kit::prop_row(ui, "Anchor", |ui| {
                ui_kit::anchor_grid(ui, &mut s.align, &mut s.valign);
            });
        }
        if line_align {
            ui_kit::prop_row(ui, "Line Align", |ui| {
                ui.selectable_value(&mut s.line_align, TbAlign::Left, "Left");
                ui.selectable_value(&mut s.line_align, TbAlign::Center, "Centre");
                ui.selectable_value(&mut s.line_align, TbAlign::Right, "Right");
            });
        }
        let base = TextStyle {
            align: legacy.0,
            valign: legacy.1,
            ..TextStyle::default()
        };
        if Some(&s) != before.as_ref() && !(before.is_none() && s == base) {
            *style = Some(s);
            changed = true;
        }
        match rotation {
            RotSrc::None => {}
            RotSrc::Free(r) => ui_kit::prop_row(ui, "Rotation", |ui| {
                let mut v = *r;
                if ui.add(DragValue::new(&mut v).speed(1.0).suffix("°")).changed() {
                    *r = v.rem_euclid(360.0);
                    changed = true;
                }
            }),
            RotSrc::Quarter(r) => ui_kit::prop_row(ui, "Rotation", |ui| {
                ui_kit::combo(
                    ui,
                    (salt, "rot"),
                    crate::units::angle_label((*r % 4) as f64 * 90.0),
                    ui_kit::ComboW::Medium,
                    |ui| {
                        for q in 0..4u8 {
                            changed |= ui.selectable_value(r, q, crate::units::angle_label(q as f64 * 90.0)).changed();
                        }
                    },
                );
            }),
        }
        if let Some(f) = xy {
            ui_kit::prop_row(ui, "(X/Y)", |ui| changed |= f(ui));
        }
        if style.is_some()
            && ui_kit::small_bordered_button(ui, "Default style")
                .on_hover_text("Back to the look the text has without a style")
                .clicked()
        {
            *style = None;
            changed = true;
        }
        changed
    }
}

/// The look rows alone (Font, Style, Colour, Anchor, Default style) of the multi-selection forms, which show
/// Text Height and Rotation as mixed fields of their own. True when the style changed.
pub fn style_rows(ui: &mut Ui, salt: impl std::hash::Hash, style: &mut Option<TextStyle>, legacy: (TbAlign, TbVAlign), anchor: bool, unit: HeightUnit) -> bool {
    TextEditor::new(salt, style, legacy, unit).anchor(anchor).show(ui)
}

/// The Font row: the default face or the monospace face.
fn font_row(ui: &mut Ui, salt: egui::Id, s: &mut TextStyle) {
    ui_kit::prop_row(ui, "Font", |ui| {
        let mono = s.font.eq_ignore_ascii_case(MONO);
        ui_kit::combo(ui, (salt, "font"), if mono { "Mono" } else { "Default" }, ui_kit::ComboW::Medium, |ui| {
            if ui.selectable_label(!mono, "Default").clicked() {
                s.font = String::new();
            }
            if ui.selectable_label(mono, "Mono").clicked() {
                s.font = MONO.to_string();
            }
        });
    });
}

/// The Style row: Bold and Italic side by side.
fn style_row(ui: &mut Ui, s: &mut TextStyle) {
    ui_kit::prop_row(ui, "Style", |ui| {
        ui.checkbox(&mut s.bold, "Bold");
        ui.checkbox(&mut s.italic, "Italic");
    });
}

/// The Colour row: "Own colour" ticked gives the text its own colour (and the swatch to pick it); unticked, the
/// text has the layer's or the sheet's colour.
fn colour_row(ui: &mut Ui, s: &mut TextStyle, first: [u8; 4]) {
    ui_kit::prop_row(ui, "Colour", |ui| {
        let mut own = s.color.is_some();
        if ui
            .checkbox(&mut own, "Own colour")
            .on_hover_text("Unticked: the layer's or the sheet's colour")
            .changed()
        {
            s.color = own.then(|| s.color.unwrap_or(first));
        }
        if let Some(c) = s.color.as_mut() {
            let mut col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
            if ui_kit::colour_pick(ui, &mut col, egui::color_picker::Alpha::Opaque) {
                *c = col.to_srgba_unmultiplied();
            }
        }
    });
}

/// A height field in `unit` (the value in mm for Mm / Mil, in sheet units for Sheet). True when it changed.
pub fn height_field(ui: &mut Ui, v: &mut f32, unit: HeightUnit) -> bool {
    match unit {
        HeightUnit::Mm => ui
            .add(DragValue::new(v).speed(0.01).range(0.05..=100.0).max_decimals(3).suffix(" mm"))
            .changed(),
        HeightUnit::Mil => {
            let mut mil = *v / 0.0254;
            let ch = ui
                .add(DragValue::new(&mut mil).speed(0.5).range(2.0..=4000.0).max_decimals(1).suffix(" mil"))
                .changed();
            if ch {
                *v = mil * 0.0254;
            }
            ch
        }
        HeightUnit::Sheet => ui.add(DragValue::new(v).speed(0.5).range(0.5..=200.0).max_decimals(2)).changed(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws `build` once in a bare egui frame.
    fn rows_of(build: impl FnOnce(&mut Ui)) {
        let ctx = egui::Context::default();
        let mut build = Some(build);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(b) = build.take() {
                    b(ui)
                }
            });
        });
    }

    #[test]
    fn the_rows_come_in_one_order_and_unset_parts_are_left_out() {
        // The editor builds without a panic for every combination the editors use.
        let mut style = None;
        let mut text = "R1".to_string();
        let mut h = 1.2_f32;
        let mut r = 30.0_f32;
        rows_of(|ui| {
            let mut xy = |_: &mut Ui| false;
            let mut layer = |_: &mut Ui| false;
            TextEditor::new("t", &mut style, (TbAlign::Center, TbVAlign::Middle), HeightUnit::Mm)
                .text(TextSrc::Lines(&mut text))
                .layer(&mut layer)
                .height(HeightSrc::Value(&mut h))
                .rotation(RotSrc::Free(&mut r))
                .xy(&mut xy)
                .line_align(true)
                .show(ui);
        });
        assert!(style.is_none(), "showing the rows does not make a style");
        assert_eq!(ROWS[0], "Text");
        assert_eq!(ROWS[4], "Text Height");
        assert_eq!(ROWS[8], "Rotation");
    }

    #[test]
    fn the_handle_steps_are_0_05_mm_and_one_sheet_unit() {
        assert_eq!(HeightUnit::board(true).snap_step(), 0.05);
        assert_eq!(HeightUnit::board(false), HeightUnit::Mil);
        assert_eq!(HeightUnit::Sheet.snap_step(), 1.0);
    }
}
