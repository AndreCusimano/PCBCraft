//! Properties of several schematic objects of the same kind other than components (those are in
//! `props_part::multi_ui`): wires, net labels, ports and off-sheet connectors, texts and notes, sheet symbols.
//! A field shows the value every selected object shares, or "—" (`ui_kit::mixed`); an edit applies to all of
//! them in one frame, so the Properties take one undo step for it. The location is absolute: X and Y of each
//! object's reference point (`ref_point`), so typing one moves every object to it.
//!
//! A selection of mixed kinds shows how many objects of each kind it holds; a click on a kind narrows the
//! selection to it.

use super::selection::{current, is_locked, move_group, store};
use super::text_style;
use super::{Sel, SheetState};
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::mixed::{common, xy_row, MixedCheck, MixedChoice, MixedF32, MixedText, MIXED};
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};
use eframe::egui::{pos2, vec2, Pos2, Ui, Vec2};

/// The same-kind groups with a multi form here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Wires,
    Labels,
    /// Ports and off-sheet connectors.
    Ports,
    /// Free texts and notes.
    Texts,
    SheetSymbols,
}

fn group_key(s: Sel) -> Option<Group> {
    Some(match s {
        Sel::Wire(_) => Group::Wires,
        Sel::Label(_) => Group::Labels,
        Sel::Port(_) | Sel::OffSheet(_) => Group::Ports,
        Sel::Text(_) | Sel::Note(_) => Group::Texts,
        Sel::SheetSymbol(_) => Group::SheetSymbols,
        _ => return None,
    })
}

/// The group of `set` when it holds two or more objects of one of these kinds.
pub fn group_of(set: &[Sel]) -> Option<Group> {
    if set.len() < 2 {
        return None;
    }
    let first = group_key(set[0])?;
    set.iter().all(|s| group_key(*s) == Some(first)).then_some(first)
}

/// The kind name a mixed selection is counted by; also the kind a click narrows to.
pub fn count_label(sheet: &Sheet, s: Sel) -> &'static str {
    match s {
        Sel::Part(i) => match sheet.parts.get(i).map(|p| super::obj_kind::SheetKind::of_part(sheet, p)) {
            Some(super::obj_kind::SheetKind::PowerPorts) | Some(super::obj_kind::SheetKind::Ports) => "Power Ports",
            _ => "Components",
        },
        Sel::Wire(_) => "Wires",
        Sel::Label(_) => "Net Labels",
        Sel::Port(_) | Sel::OffSheet(_) => "Ports",
        Sel::Text(_) | Sel::Note(_) => "Texts",
        Sel::SheetSymbol(_) => "Sheet Symbols",
        Sel::SheetEntry(..) => "Sheet Entries",
        Sel::PartText(..) => "Designators and Comments",
        Sel::ParamSet(_) => "Parameter Sets",
        Sel::Bus(_) | Sel::BusEntry(_) => "Buses",
        Sel::Drawing(_) => "Drawing Objects",
        Sel::Junction(_) | Sel::NoErc(_) | Sel::DiffPairMark(_) | Sel::None => "Other",
    }
}

/// How many objects of each kind `set` holds, in the order the kinds first appear.
pub fn kind_counts(sheet: &Sheet, set: &[Sel]) -> Vec<(&'static str, usize)> {
    let mut counts: Vec<(&'static str, usize)> = vec![];
    for s in set {
        let label = count_label(sheet, *s);
        match counts.iter_mut().find(|(l, _)| *l == label) {
            Some(c) => c.1 += 1,
            None => counts.push((label, 1)),
        }
    }
    counts
}

/// Narrows the selection to the objects counted under `label`.
pub fn narrow_to(sheet: &Sheet, st: &mut SheetState, label: &str) {
    let keep: Vec<Sel> = current(st).into_iter().filter(|s| count_label(sheet, *s) == label).collect();
    let primary = keep.first().copied().unwrap_or(Sel::None);
    store(st, keep, primary);
}

// ---------------------------------------------------------------- shared values and edits

/// The size of a text-like object: a free text's own size, else its style's size (None = the default).
fn size_of(sheet: &Sheet, s: Sel) -> Option<f32> {
    match s {
        Sel::Text(i) => sheet.texts.get(i).map(|t| t.size),
        Sel::Label(i) => Some(sheet.labels.get(i)?.style.as_ref().and_then(|st| st.size).unwrap_or(8.0)),
        Sel::Port(i) => Some(sheet.ports.get(i)?.style.as_ref().and_then(|st| st.size).unwrap_or(8.0)),
        Sel::OffSheet(i) => Some(sheet.off_sheets.get(i)?.style.as_ref().and_then(|st| st.size).unwrap_or(8.0)),
        Sel::Note(i) => Some(sheet.notes.get(i)?.style.as_ref().and_then(|st| st.size).unwrap_or(8.0)),
        _ => None,
    }
}

fn rot_of(sheet: &Sheet, s: Sel) -> Option<u8> {
    match s {
        Sel::Text(i) => sheet.texts.get(i).map(|t| t.rot),
        Sel::Label(i) => sheet.labels.get(i).map(|t| t.rot),
        Sel::Port(i) => sheet.ports.get(i).map(|t| t.rot),
        Sel::OffSheet(i) => sheet.off_sheets.get(i).map(|t| t.rot),
        _ => None,
    }
}

/// One edit of several objects.
#[derive(Clone, Debug, PartialEq)]
pub enum Set {
    Size(f32),
    Rot(u8),
    Text(String),
    Io(PortIo),
    PortWidth(f32),
    SymW(f32),
    SymH(f32),
    Fill([u8; 3]),
    Border([u8; 3]),
}

/// The shared value of `get` over `set` (None = mixed, or no object has it).
pub fn shared<T: PartialEq>(sheet: &Sheet, set: &[Sel], get: impl Fn(&Sheet, Sel) -> Option<T>) -> Option<T> {
    common(set.iter().filter_map(|s| get(sheet, *s)))
}

/// Applies `edit` to every object of `set` that has the field. True when something changed.
pub fn apply(sheet: &mut Sheet, set: &[Sel], edit: &Set) -> bool {
    let mut changed = false;
    for s in set {
        let before = format!("{:?}", obj_debug(sheet, *s));
        match (edit, *s) {
            (Set::Size(v), Sel::Text(i)) => {
                if let Some(t) = sheet.texts.get_mut(i) {
                    t.size = *v;
                }
            }
            (Set::Size(v), Sel::Label(_) | Sel::Port(_) | Sel::OffSheet(_) | Sel::Note(_)) => {
                if let Some(slot) = text_style::slot(sheet, *s) {
                    let mut st = slot.clone().unwrap_or_default();
                    st.size = Some(*v);
                    *slot = Some(st);
                }
            }
            (Set::Rot(r), Sel::Text(i)) => {
                if let Some(t) = sheet.texts.get_mut(i) {
                    t.rot = *r;
                }
            }
            (Set::Rot(r), Sel::Label(i)) => {
                if let Some(t) = sheet.labels.get_mut(i) {
                    t.rot = *r;
                }
            }
            (Set::Rot(r), Sel::Port(i)) => {
                if let Some(t) = sheet.ports.get_mut(i) {
                    t.rot = *r;
                }
            }
            (Set::Rot(r), Sel::OffSheet(i)) => {
                if let Some(t) = sheet.off_sheets.get_mut(i) {
                    t.rot = *r;
                }
            }
            (Set::Text(v), Sel::Label(i)) => {
                if let Some(t) = sheet.labels.get_mut(i) {
                    t.text = v.clone();
                }
            }
            (Set::Text(v), Sel::Text(i)) => {
                if let Some(t) = sheet.texts.get_mut(i) {
                    t.text = v.clone();
                }
            }
            (Set::Io(io), Sel::Port(i)) => {
                if let Some(t) = sheet.ports.get_mut(i) {
                    t.io = *io;
                }
            }
            (Set::PortWidth(w), Sel::Port(i)) => {
                if let Some(t) = sheet.ports.get_mut(i) {
                    t.width = *w;
                }
            }
            (Set::SymW(w), Sel::SheetSymbol(i)) => {
                if let Some(t) = sheet.sheet_symbols.get_mut(i) {
                    t.size[0] = *w;
                }
            }
            (Set::SymH(h), Sel::SheetSymbol(i)) => {
                if let Some(t) = sheet.sheet_symbols.get_mut(i) {
                    t.size[1] = *h;
                }
            }
            (Set::Fill(c), Sel::SheetSymbol(i)) => {
                if let Some(t) = sheet.sheet_symbols.get_mut(i) {
                    t.colours.fill = *c;
                }
            }
            (Set::Border(c), Sel::SheetSymbol(i)) => {
                if let Some(t) = sheet.sheet_symbols.get_mut(i) {
                    t.colours.border = *c;
                }
            }
            _ => {}
        }
        changed |= format!("{:?}", obj_debug(sheet, *s)) != before;
    }
    changed
}

/// A printable copy of one object, to tell whether an edit changed it.
fn obj_debug(sheet: &Sheet, s: Sel) -> String {
    match s {
        Sel::Text(i) => format!("{:?}", sheet.texts.get(i)),
        Sel::Label(i) => format!("{:?}", sheet.labels.get(i)),
        Sel::Port(i) => format!("{:?}", sheet.ports.get(i)),
        Sel::OffSheet(i) => format!("{:?}", sheet.off_sheets.get(i)),
        Sel::Note(i) => format!("{:?}", sheet.notes.get(i)),
        Sel::SheetSymbol(i) => format!("{:?}", sheet.sheet_symbols.get(i).map(|s| (s.size, s.colours.fill, s.colours.border))),
        _ => String::new(),
    }
}

const ROTS: [u8; 4] = [0, 1, 2, 3];

fn rot_opts() -> Vec<(u8, String)> {
    ROTS.iter().map(|r| (*r, format!("{}°", *r as u32 * 90))).collect()
}

fn num_row(ui: &mut Ui, id: &str, label: &str, cur: Option<f32>, suffix: &str) -> Option<f32> {
    let mut out = None;
    ui_kit::prop_row(ui, label, |ui| out = MixedF32::new(id, cur).suffix(suffix).decimals(2).range(0.0, 1e5).show(ui));
    out
}

/// A colour row over a shared colour: the picker (from the first object's colour when mixed) and "—" when mixed.
fn colour_row(ui: &mut Ui, label: &str, cur: Option<[u8; 3]>, first: [u8; 3]) -> Option<[u8; 3]> {
    let mut out = None;
    ui_kit::prop_row(ui, label, |ui| {
        let mut c = cur.unwrap_or(first);
        if ui_kit::colour_pick_rgb(ui, &mut c) {
            out = Some(c);
        }
        if cur.is_none() {
            ui.weak(MIXED);
        }
    });
    out
}

/// The point a schematic object's own Properties shows as its location (a wire: its first vertex). None for
/// objects without one.
fn ref_point(sheet: &Sheet, s: Sel) -> Option<Pos2> {
    match s {
        Sel::Wire(i) => sheet.wires.get(i)?.points.first().map(|p| pos2(p[0], p[1])),
        _ => super::obj_ops::anchor(sheet, s),
    }
}

/// The move that puts a reference point at the wanted X and/or Y (sheet units; a missing one keeps its axis).
fn axis_moves(p: Pos2, x: Option<f32>, y: Option<f32>) -> Vec2 {
    vec2(x.map_or(0.0, |t| t - p.x), y.map_or(0.0, |t| t - p.y))
}

/// X / Y of the objects' reference points, absolute, from the grid origin `go` as the single forms show them: the
/// shared value, or "—" where they differ. Typing one moves every object to it, keeping the other axis.
pub(super) fn location_rows(ui: &mut Ui, sheet: &mut Sheet, set: &[Sel], go: Pos2, mm: bool, um: f32) -> bool {
    let refs: Vec<(Sel, Pos2)> = set.iter().filter_map(|s| ref_point(sheet, *s).map(|p| (*s, p))).collect();
    if refs.is_empty() {
        return false;
    }
    let xs: Vec<f32> = refs.iter().map(|(_, p)| super::shown_of(p.x - go.x, mm, um)).collect();
    let ys: Vec<f32> = refs.iter().map(|(_, p)| super::shown_of(p.y - go.y, mm, um)).collect();
    let (x, y) = xy_row(ui, "msch_loc", "Location", common(xs), common(ys), super::shown_suffix(mm), 2);
    let mut changed = false;
    for (s, p) in &refs {
        let by = match (x, y) {
            (Some(v), _) => axis_moves(*p, Some(go.x + super::sub_of_shown(v, mm, um)), None),
            (None, Some(v)) => axis_moves(*p, None, Some(go.y + super::sub_of_shown(v, mm, um))),
            (None, None) => continue,
        };
        if by != vec2(0.0, 0.0) {
            move_group(sheet, &[*s], by);
            changed = true;
        }
    }
    changed
}

fn title(g: Group) -> &'static str {
    match g {
        Group::Wires => "Wires",
        Group::Labels => "Net Labels",
        Group::Ports => "Ports",
        Group::Texts => "Texts",
        Group::SheetSymbols => "Sheet Symbols",
    }
}

/// The Properties of several selected objects that are not all components: the multi form of their kind, or the
/// count per kind (click to narrow). True when the sheet changed.
pub fn form(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, mm: bool) -> bool {
    let set = current(st);
    let Some(g) = group_of(&set) else {
        return summary_ui(ui, sheet, st, &set, mm);
    };
    let um = st.unit_mm();
    let go = st.grid_origin(sheet);
    ui.label(ui_kit::bold_text(format!("{} {} selected", set.len(), title(g))));
    ui.separator();
    ui.weak(format!("A \"{MIXED}\" field holds different values; a change applies to all selected objects."));
    ui.add_space(4.0);
    let mut edits = vec![];
    match g {
        Group::Wires => {
            let segs: usize = set
                .iter()
                .filter_map(|s| if let Sel::Wire(i) = s { sheet.wires.get(*i) } else { None })
                .map(|w| w.points.len().saturating_sub(1))
                .sum();
            ui_kit::prop_row(ui, "Segments", |ui| ui.label(segs.to_string()));
            ui.weak("Wire width and colour are set for the whole sheet (Document Options).");
        }
        Group::Labels => {
            let names = shared(sheet, &set, |s, x| {
                if let Sel::Label(i) = x {
                    s.labels.get(i).map(|l| l.text.clone())
                } else {
                    None
                }
            });
            ui_kit::prop_row(ui, "Net Name", |ui| {
                if let Some(t) = MixedText::new("msch_label", names.as_deref()).show(ui) {
                    edits.push(Set::Text(t));
                }
            });
        }
        Group::Ports => {
            let io = shared(sheet, &set, |s, x| if let Sel::Port(i) = x { s.ports.get(i).map(|p| p.io) } else { None });
            if set.iter().all(|s| matches!(s, Sel::Port(_))) {
                let opts = [
                    (PortIo::Unspecified, "Unspecified".to_string()),
                    (PortIo::Input, "Input".into()),
                    (PortIo::Output, "Output".into()),
                    (PortIo::Bidirectional, "Bidirectional".into()),
                ];
                ui_kit::prop_row(ui, "I/O Type", |ui| {
                    if let Some(v) = MixedChoice::new("msch_io", io, &opts).show(ui) {
                        edits.push(Set::Io(v));
                    }
                });
                let w = shared(sheet, &set, |s, x| if let Sel::Port(i) = x { s.ports.get(i).map(|p| p.width) } else { None });
                if let Some(v) = num_row(ui, "msch_pw", "Width", w, "") {
                    edits.push(Set::PortWidth(v));
                }
            }
        }
        Group::Texts => {
            if set.iter().all(|s| matches!(s, Sel::Text(_))) {
                let t = shared(
                    sheet,
                    &set,
                    |s, x| if let Sel::Text(i) = x { s.texts.get(i).map(|t| t.text.clone()) } else { None },
                );
                ui_kit::prop_row(ui, "Text", |ui| {
                    if let Some(v) = MixedText::new("msch_text", t.as_deref()).show(ui) {
                        edits.push(Set::Text(v));
                    }
                });
            }
        }
        Group::SheetSymbols => {
            let w = shared(sheet, &set, |s, x| {
                if let Sel::SheetSymbol(i) = x {
                    s.sheet_symbols.get(i).map(|y| y.size[0])
                } else {
                    None
                }
            });
            let h = shared(sheet, &set, |s, x| {
                if let Sel::SheetSymbol(i) = x {
                    s.sheet_symbols.get(i).map(|y| y.size[1])
                } else {
                    None
                }
            });
            let unit = super::shown_suffix(mm);
            if let Some(v) = num_row(ui, "msch_sw", "Width", w.map(|v| super::shown_of(v, mm, um)), unit) {
                edits.push(Set::SymW(super::sub_of_shown(v, mm, um)));
            }
            if let Some(v) = num_row(ui, "msch_sh", "Height", h.map(|v| super::shown_of(v, mm, um)), unit) {
                edits.push(Set::SymH(super::sub_of_shown(v, mm, um)));
            }
            let first = set
                .iter()
                .find_map(|x| {
                    if let Sel::SheetSymbol(i) = x {
                        sheet.sheet_symbols.get(*i).map(|y| y.colours)
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            let fill = shared(sheet, &set, |s, x| {
                if let Sel::SheetSymbol(i) = x {
                    s.sheet_symbols.get(i).map(|y| y.colours.fill)
                } else {
                    None
                }
            });
            let border = shared(sheet, &set, |s, x| {
                if let Sel::SheetSymbol(i) = x {
                    s.sheet_symbols.get(i).map(|y| y.colours.border)
                } else {
                    None
                }
            });
            if let Some(c) = colour_row(ui, "Fill Color", fill, first.fill) {
                edits.push(Set::Fill(c));
            }
            if let Some(c) = colour_row(ui, "Border Color", border, first.border) {
                edits.push(Set::Border(c));
            }
        }
    }
    // Rotation and size of the text-like kinds.
    if matches!(g, Group::Labels | Group::Ports | Group::Texts) && set.iter().all(|s| rot_of(sheet, *s).is_some()) {
        let opts = rot_opts();
        let cur = shared(sheet, &set, rot_of);
        ui_kit::prop_row(ui, "Rotation", |ui| {
            if let Some(r) = MixedChoice::new("msch_rot", cur, &opts).show(ui) {
                edits.push(Set::Rot(r));
            }
        });
    }
    if matches!(g, Group::Labels | Group::Ports | Group::Texts) {
        if let Some(v) = num_row(ui, "msch_size", "Text Height", shared(sheet, &set, size_of), "") {
            edits.push(Set::Size(v.max(1.0)));
        }
    }
    let mut changed = edits.iter().fold(false, |c, e| apply(sheet, &set, e) | c);
    ui.add_space(4.0);
    changed |= location_rows(ui, sheet, &set, go, mm, um);
    // The padlock, as each object's own: a mixed one locks all.
    if let Some(v) = ui_kit::lock_row_mixed(ui, common(set.iter().map(|s| is_locked(sheet, *s)))) {
        changed |= set_locked(sheet, &set, v);
    }
    // The other style fields (font, bold, colour, anchor): the first object's style, applied to all when it changes.
    if matches!(g, Group::Labels | Group::Ports | Group::Texts) {
        changed |= look_rows(ui, sheet, &set);
    }
    changed
}

/// The look of a text as the Font block sees it: its style, or the default look at its legacy alignment.
fn look_of(sheet: &mut Sheet, sel: Sel) -> TextStyle {
    let legacy = text_style::legacy_align(sheet, sel);
    text_style::slot(sheet, sel).and_then(|s| s.clone()).unwrap_or_else(|| TextStyle {
        align: legacy.0,
        valign: legacy.1,
        ..TextStyle::default()
    })
}

/// The look fields the selected texts share: each is None where they differ ("—").
#[derive(Clone, Debug, PartialEq)]
pub struct SharedLook {
    /// Mono face (Some(false) = the default face).
    pub mono: Option<bool>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    /// Own colour ticked on every text.
    pub own: Option<bool>,
    /// The colour, when every text has the same own colour.
    pub colour: Option<[u8; 4]>,
    pub align: Option<TbAlign>,
    pub valign: Option<TbVAlign>,
}

/// The shared look of `looks` (one style per text): the value every text has, or None where they differ.
pub fn shared_look(looks: &[TextStyle]) -> SharedLook {
    SharedLook {
        mono: common(looks.iter().map(|s| s.font.eq_ignore_ascii_case(crate::canvas::text_style_ui::MONO))),
        bold: common(looks.iter().map(|s| s.bold)),
        italic: common(looks.iter().map(|s| s.italic)),
        own: common(looks.iter().map(|s| s.color.is_some())),
        colour: common(looks.iter().map(|s| s.color)).flatten(),
        align: common(looks.iter().map(|s| s.align)),
        valign: common(looks.iter().map(|s| s.valign)),
    }
}

/// Applies `edit` to the look of every text of `texts` (a text without a style gets one at its legacy anchor).
/// Only the fields `edit` changes are written. True when a style changed.
pub fn edit_looks(sheet: &mut Sheet, texts: &[Sel], edit: impl Fn(&mut TextStyle)) -> bool {
    let mut changed = false;
    for sel in texts {
        let legacy = text_style::legacy_align(sheet, *sel);
        let Some(slot) = text_style::slot(sheet, *sel) else { continue };
        let before = slot.clone().unwrap_or_else(|| TextStyle {
            align: legacy.0,
            valign: legacy.1,
            ..TextStyle::default()
        });
        let mut s = before.clone();
        edit(&mut s);
        if s != before {
            *slot = Some(s);
            changed = true;
        }
    }
    changed
}

/// The look rows of several texts (Font, Style, Colour, Anchor; the size is its own row). Each row shows "—" where
/// the texts differ, and a change writes only its own field to every text. True when the sheet changed.
pub fn look_rows(ui: &mut Ui, sheet: &mut Sheet, texts: &[Sel]) -> bool {
    let looks: Vec<TextStyle> = texts.iter().map(|s| look_of(sheet, *s)).collect();
    let sh = shared_look(&looks);
    let mut changed = false;
    ui.add_space(4.0);
    ui.label(ui_kit::bold_text("Text style"));
    let opts = [(false, "Default".to_string()), (true, "Mono".to_string())];
    let mut mono = None;
    ui_kit::prop_row(ui, "Font", |ui| mono = MixedChoice::new("msch_font", sh.mono, &opts).show(ui));
    if let Some(m) = mono {
        changed |= edit_looks(sheet, texts, |s| {
            s.font = if m { crate::canvas::text_style_ui::MONO.to_string() } else { String::new() }
        });
    }
    let (mut bold, mut italic) = (None, None);
    ui_kit::prop_row(ui, "Style", |ui| {
        ui.horizontal(|ui| {
            bold = MixedCheck::new("msch_bold", sh.bold).show(ui);
            ui.label("Bold");
            italic = MixedCheck::new("msch_italic", sh.italic).show(ui);
            ui.label("Italic");
        });
    });
    if let Some(b) = bold {
        changed |= edit_looks(sheet, texts, |s| s.bold = b);
    }
    if let Some(i) = italic {
        changed |= edit_looks(sheet, texts, |s| s.italic = i);
    }
    let mut own = None;
    let mut picked: Option<[u8; 4]> = None;
    ui_kit::prop_row(ui, "Colour", |ui| {
        ui.horizontal(|ui| {
            own = MixedCheck::new("msch_own", sh.own).show(ui);
            match (sh.own, sh.colour) {
                (Some(true), Some(c)) => {
                    let mut col = eframe::egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
                    if ui_kit::colour_pick(ui, &mut col, eframe::egui::color_picker::Alpha::Opaque) {
                        picked = Some(col.to_srgba_unmultiplied());
                    }
                }
                (None, _) | (Some(true), None) => {
                    ui.weak(MIXED);
                }
                _ => {}
            }
        });
    });
    if let Some(on) = own {
        // Own colour on: each text keeps its colour, or starts black; off: the colour goes back to the layer's.
        changed |= edit_looks(sheet, texts, |s| s.color = on.then(|| s.color.unwrap_or([0x00, 0x00, 0x00, 0xff])));
    }
    if let Some(c) = picked {
        changed |= edit_looks(sheet, texts, |s| s.color = Some(c));
    }
    if texts.iter().all(|s| text_style::has_anchor(*s)) {
        let (mut al, mut va) = (looks[0].align, looks[0].valign);
        let mut moved = false;
        ui_kit::prop_row(ui, "Anchor", |ui| {
            ui.horizontal(|ui| {
                if sh.align.is_none() || sh.valign.is_none() {
                    ui.weak(MIXED);
                }
                moved = ui_kit::anchor_grid(ui, &mut al, &mut va);
            });
        });
        if moved {
            if sh.align.is_none() || al != looks[0].align {
                changed |= edit_looks(sheet, texts, |s| s.align = al);
            }
            if sh.valign.is_none() || va != looks[0].valign {
                changed |= edit_looks(sheet, texts, |s| s.valign = va);
            }
        }
    }
    changed
}

/// Properties of a selection of several kinds: the Selection table (Kind / Count; a double click selects only
/// that kind), then the rows every kind has: Location (of the objects that have one), Lock, Own colour where all have one, Rotation where all have it.
/// Texts and part texts keep their shared style rows. True when the sheet changed.
pub fn summary_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, set: &[Sel], mm: bool) -> bool {
    let mut changed = false;
    let counts = kind_counts(sheet, set);
    let mut narrow = None;
    if ui_kit::section_mem(ui, "Selection › Kinds", "Selection") {
        let defs = [ColumnDef::new("kind", "Kind", true, 150.0), ColumnDef::new("count", "Count", true, 80.0)];
        let cells: Vec<Vec<String>> = counts.iter().map(|(l, n)| vec![l.to_string(), n.to_string()]).collect();
        let mut sel = None;
        ui_kit::in_form(ui, |ui| {
            text_table(ui, "sch_multi_kinds", &defs, &cells, &mut sel, TextOpts::plain(), &mut |i, resp| {
                if resp.double_clicked() {
                    narrow = Some(i);
                }
            });
        });
        ui.weak("Double-click a kind to select only its objects.");
    }
    if let Some(i) = narrow {
        if let Some((label, _)) = counts.get(i) {
            narrow_to(sheet, st, label);
        }
        return false;
    }
    ui.add_space(4.0);
    // X / Y of the objects that have a location (absolute, from the grid origin), as the single forms show it.
    let (go, um) = (st.grid_origin(sheet), st.unit_mm());
    changed |= location_rows(ui, sheet, set, go, mm, um);
    let locked = common(set.iter().map(|s| is_locked(sheet, *s)));
    if let Some(v) = ui_kit::lock_row_mixed(ui, locked) {
        changed |= set_locked(sheet, set, v);
    }
    if set.iter().all(|s| colour_of(sheet, *s).is_some()) {
        let own = common(set.iter().map(|s| colour_of(sheet, *s).flatten().is_some()));
        ui_kit::prop_row(ui, "Colour", |ui| {
            if let Some(on) = MixedCheck::new("msch_own", own).show(ui) {
                changed |= set_own_colour(sheet, set, on);
            }
            ui.label("Own colour");
        });
        if own == Some(true) {
            let cur = common(set.iter().map(|s| colour_of(sheet, *s).flatten()));
            let mut c = cur.flatten().unwrap_or([0, 0, 0]);
            ui_kit::prop_row(ui, "Own Colour", |ui| {
                if ui_kit::colour_pick_rgb(ui, &mut c) {
                    for s in set {
                        colour_set(sheet, *s, Some(c));
                    }
                    changed = true;
                }
            });
        }
    }
    if set.iter().all(|s| rot_of(sheet, *s).is_some()) {
        let opts = rot_opts();
        let cur = shared(sheet, set, rot_of);
        ui_kit::prop_row(ui, "Rotation", |ui| {
            if let Some(r) = MixedChoice::new("msch_rot", cur, &opts).show(ui) {
                changed |= apply(sheet, set, &Set::Rot(r));
            }
        });
    }
    let texts: Vec<Sel> = set
        .iter()
        .copied()
        .filter(|s| {
            matches!(
                s,
                Sel::Text(_) | Sel::Note(_) | Sel::Label(_) | Sel::Port(_) | Sel::OffSheet(_) | Sel::PartText(..)
            )
        })
        .collect();
    if !texts.is_empty() && texts.len() == set.len() {
        changed |= look_rows(ui, sheet, &texts);
    }
    changed
}

/// The colour an object owns: Some(its own colour, None = the document's), or None when the kind has no colour.
fn colour_of(sheet: &Sheet, s: Sel) -> Option<Option<[u8; 3]>> {
    match s {
        Sel::Wire(i) => sheet.wires.get(i).map(|w| w.color),
        Sel::Bus(i) => sheet.buses.get(i).map(|b| b.color),
        Sel::Junction(i) => sheet.junctions.get(i).map(|j| j.color),
        Sel::NoErc(i) => sheet.no_ercs.get(i).map(|n| n.color),
        Sel::Drawing(i) => sheet.drawings.get(i).and_then(drawing_colour),
        _ => None,
    }
}

/// Sets the own colour of one object (no effect on kinds without one).
fn colour_set(sheet: &mut Sheet, s: Sel, c: Option<[u8; 3]>) {
    match s {
        Sel::Wire(i) => {
            if let Some(w) = sheet.wires.get_mut(i) {
                w.color = c
            }
        }
        Sel::Bus(i) => {
            if let Some(b) = sheet.buses.get_mut(i) {
                b.color = c
            }
        }
        Sel::Junction(i) => {
            if let Some(j) = sheet.junctions.get_mut(i) {
                j.color = c
            }
        }
        Sel::NoErc(i) => {
            if let Some(n) = sheet.no_ercs.get_mut(i) {
                n.color = c
            }
        }
        Sel::Drawing(i) => {
            if let Some(f) = sheet.drawings.get_mut(i).and_then(drawing_colour_mut) {
                *f = c
            }
        }
        _ => {}
    }
}

/// Turns the own colour on (black, as a new one starts) or off for every object of the set. True: changed.
fn set_own_colour(sheet: &mut Sheet, set: &[Sel], on: bool) -> bool {
    for s in set {
        colour_set(sheet, *s, on.then_some([0, 0, 0]));
    }
    true
}

/// The own colour of a graphic (every kind but an image has one), read; None for an image.
fn drawing_colour(d: &SchDrawing) -> Option<Option<[u8; 3]>> {
    match d {
        SchDrawing::Line { color, .. }
        | SchDrawing::Rect { color, .. }
        | SchDrawing::Polygon { color, .. }
        | SchDrawing::Ellipse { color, .. }
        | SchDrawing::Arc { color, .. }
        | SchDrawing::Circle { color, .. }
        | SchDrawing::EllArc { color, .. }
        | SchDrawing::RoundRect { color, .. }
        | SchDrawing::Bezier { color, .. } => Some(*color),
        SchDrawing::Image { .. } => None,
    }
}

/// The own colour field of a graphic, for writing; None for an image.
fn drawing_colour_mut(d: &mut SchDrawing) -> Option<&mut Option<[u8; 3]>> {
    match d {
        SchDrawing::Line { color, .. }
        | SchDrawing::Rect { color, .. }
        | SchDrawing::Polygon { color, .. }
        | SchDrawing::Ellipse { color, .. }
        | SchDrawing::Arc { color, .. }
        | SchDrawing::Circle { color, .. }
        | SchDrawing::EllArc { color, .. }
        | SchDrawing::RoundRect { color, .. }
        | SchDrawing::Bezier { color, .. } => Some(color),
        SchDrawing::Image { .. } => None,
    }
}

/// The lock flag of a graphic (the `ext` every kind has, see `drawing_colour_mut`).
fn drawing_ext_mut(d: &mut SchDrawing) -> &mut DrawExt {
    match d {
        SchDrawing::Line { ext, .. }
        | SchDrawing::Rect { ext, .. }
        | SchDrawing::Polygon { ext, .. }
        | SchDrawing::Ellipse { ext, .. }
        | SchDrawing::Arc { ext, .. }
        | SchDrawing::Circle { ext, .. }
        | SchDrawing::EllArc { ext, .. }
        | SchDrawing::RoundRect { ext, .. }
        | SchDrawing::Bezier { ext, .. }
        | SchDrawing::Image { ext, .. } => ext,
    }
}

/// Locks or unlocks every object of the set (a part's designator or comment locks its part). True: changed.
fn set_locked(sheet: &mut Sheet, set: &[Sel], v: bool) -> bool {
    for s in set {
        match *s {
            Sel::Part(i) | Sel::PartText(i, _) => {
                if let Some(x) = sheet.parts.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Wire(i) => {
                if let Some(x) = sheet.wires.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Label(i) => {
                if let Some(x) = sheet.labels.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Junction(i) => {
                if let Some(x) = sheet.junctions.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::NoErc(i) => {
                if let Some(x) = sheet.no_ercs.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::ParamSet(i) => {
                if let Some(x) = sheet.param_sets.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::DiffPairMark(i) => {
                if let Some(x) = sheet.diff_marks.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Port(i) => {
                if let Some(x) = sheet.ports.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::OffSheet(i) => {
                if let Some(x) = sheet.off_sheets.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Bus(i) => {
                if let Some(x) = sheet.buses.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::BusEntry(i) => {
                if let Some(x) = sheet.bus_entries.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::SheetSymbol(i) | Sel::SheetEntry(i, _) => {
                if let Some(x) = sheet.sheet_symbols.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Text(i) => {
                if let Some(x) = sheet.texts.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Note(i) => {
                if let Some(x) = sheet.notes.get_mut(i) {
                    x.locked = v
                }
            }
            Sel::Drawing(i) => {
                if let Some(d) = sheet.drawings.get_mut(i) {
                    drawing_ext_mut(d).locked = v
                }
            }
            Sel::None => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_kit::mixed::shown;

    fn sheet() -> Sheet {
        let mut s = demo_sheet();
        s.labels = (0..3)
            .map(|k| NetLabel {
                locked: false,
                rot: 0,
                pos: [10.0 * k as f32, 0.0],
                text: format!("N{k}"),
                style: None,
            })
            .collect();
        s.ports = (0..2)
            .map(|k| Port {
                locked: false,
                pos: [0.0, 10.0 * k as f32],
                name: format!("P{k}"),
                rot: k as u8,
                io: PortIo::Unspecified,
                width: 40.0,
                style: None,
            })
            .collect();
        s.texts = (0..2)
            .map(|k| SchText {
                locked: false,
                pos: [0.0, 50.0 + 10.0 * k as f32],
                text: "T".into(),
                size: 6.0 + k as f32,
                rot: 0,
                style: None,
            })
            .collect();
        s
    }

    fn with_undo(s: &mut Sheet, st: &mut SheetState, f: impl FnOnce(&mut Sheet) -> bool) {
        let before = s.clone();
        if f(s) {
            super::super::edit::push_undo(&before, st);
        }
    }

    #[test]
    fn labels_show_star_names_and_take_one_name_and_size_in_one_undo_step() {
        let mut s = sheet();
        let mut st = SheetState::new();
        let set = [Sel::Label(0), Sel::Label(1), Sel::Label(2)];
        assert_eq!(group_of(&set), Some(Group::Labels));
        let names = shared(&s, &set, |s, x| {
            if let Sel::Label(i) = x {
                s.labels.get(i).map(|l| l.text.clone())
            } else {
                None
            }
        });
        assert_eq!(shown(names, |n| n), MIXED);
        with_undo(&mut s, &mut st, |s| apply(s, &set, &Set::Text("VCC".into())) | apply(s, &set, &Set::Size(12.0)));
        assert!(s.labels.iter().all(|l| l.text == "VCC" && l.style.as_ref().and_then(|x| x.size) == Some(12.0)));
        assert_eq!(st.undo.len(), 1);
        super::super::edit::undo(&mut s, &mut st);
        assert_eq!(s.labels[2].text, "N2");
        assert!(s.labels.iter().all(|l| l.style.is_none()));
    }

    #[test]
    fn ports_show_mixed_rotation_and_take_one() {
        let mut s = sheet();
        let mut st = SheetState::new();
        let set = [Sel::Port(0), Sel::Port(1)];
        assert_eq!(shared(&s, &set, rot_of), None);
        with_undo(&mut s, &mut st, |s| apply(s, &set, &Set::Rot(2)));
        assert_eq!(shared(&s, &set, rot_of), Some(2));
        super::super::edit::undo(&mut s, &mut st);
        assert_eq!(shared(&s, &set, rot_of), None);
    }

    #[test]
    fn texts_show_mixed_size_and_take_one() {
        let mut s = sheet();
        let mut st = SheetState::new();
        let set = [Sel::Text(0), Sel::Text(1)];
        assert_eq!(shared(&s, &set, size_of), None);
        with_undo(&mut s, &mut st, |s| apply(s, &set, &Set::Size(9.0)));
        assert!(s.texts.iter().all(|t| t.size == 9.0));
        super::super::edit::undo(&mut s, &mut st);
        assert_eq!(s.texts[1].size, 7.0);
    }

    #[test]
    fn parts_show_star_types_and_parameters_and_take_one_value_in_one_undo_step() {
        use super::super::props_part::{apply_each, common};
        let mut s = demo_sheet();
        let mut st = SheetState::new();
        let idx: Vec<usize> = (0..s.parts.len()).filter(|&i| !s.is_power(&s.parts[i])).take(3).collect();
        assert_eq!(idx.len(), 3, "the demo sheet has three components");
        s.parts[idx[0]].bom_type = PartType::NotInBom;
        for (k, &i) in idx.iter().enumerate() {
            s.parts[i].params = vec![("Tolerance".into(), format!("{}%", k + 1))];
        }
        let types = |s: &Sheet| common(&idx.iter().map(|&i| s.parts[i].bom_type).collect::<Vec<_>>());
        let tol = |s: &Sheet| common(&idx.iter().map(|&i| s.parts[i].params[0].1.clone()).collect::<Vec<_>>());
        assert_eq!(shown(types(&s), |t| t.label().to_string()), MIXED);
        assert_eq!(shown(tol(&s), |t| t), MIXED);
        with_undo(&mut s, &mut st, |s| {
            apply_each(&mut s.parts, &idx, |p| p.bom_type = PartType::Standard);
            apply_each(&mut s.parts, &idx, |p| p.params[0].1 = "5%".into());
            true
        });
        assert_eq!(types(&s), Some(PartType::Standard));
        assert_eq!(tol(&s).as_deref(), Some("5%"));
        assert_eq!(st.undo.len(), 1, "one undo step");
        super::super::edit::undo(&mut s, &mut st);
        assert_eq!(types(&s), None);
        assert_eq!(s.parts[idx[2]].params[0].1, "3%");
    }

    #[test]
    fn a_mixed_selection_counts_its_kinds_and_narrows_to_one() {
        let s = sheet();
        let mut st = SheetState::new();
        let set = vec![Sel::Part(0), Sel::Label(0), Sel::Label(1), Sel::Wire(0)];
        store(&mut st, set.clone(), Sel::Part(0));
        assert_eq!(group_of(&set), None);
        let counts = kind_counts(&s, &set);
        assert!(counts.contains(&("Net Labels", 2)) && counts.contains(&("Wires", 1)));
        narrow_to(&s, &mut st, "Net Labels");
        assert_eq!(current(&st), vec![Sel::Label(0), Sel::Label(1)]);
    }

    #[test]
    fn a_location_typed_in_x_moves_every_object_to_it_and_keeps_y() {
        let pts = [pos2(10.0, 5.0), pos2(20.0, 5.0)];
        // The X values differ (shown "—"), the Y values are shared.
        assert_eq!(common(pts.iter().map(|p| p.x)), None);
        assert_eq!(common(pts.iter().map(|p| p.y)), Some(5.0));
        // X typed as 15: each object moves by its own distance and keeps its Y.
        let moved: Vec<Pos2> = pts.iter().map(|p| *p + axis_moves(*p, Some(15.0), None)).collect();
        assert_eq!(moved, vec![pos2(15.0, 5.0), pos2(15.0, 5.0)]);
    }

    #[test]
    fn the_mixed_rows_lock_and_colour_every_kind_they_cover() {
        let mut s = sheet();
        s.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[0.0, 0.0], [10.0, 0.0]],
        });
        let set = [Sel::Label(0), Sel::Port(1), Sel::Wire(0)];
        assert!(set_locked(&mut s, &set, true));
        assert!(set.iter().all(|x| is_locked(&s, *x)), "every kind takes the lock");
        assert!(set_locked(&mut s, &set, false));
        assert!(set.iter().all(|x| !is_locked(&s, *x)));
        assert_eq!(colour_of(&s, Sel::Wire(0)), Some(None), "a wire has an own colour field");
        assert_eq!(colour_of(&s, Sel::Label(0)), None, "a label has none");
        assert!(set_own_colour(&mut s, &[Sel::Wire(0)], true));
        assert_eq!(s.wires[0].color, Some([0, 0, 0]));
        assert!(set_own_colour(&mut s, &[Sel::Wire(0)], false));
        assert_eq!(s.wires[0].color, None);
    }
}

/// The multi-selection Properties drawn as the panel draws them (`panels::properties_ui`), driven with egui events.
#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::ui_kit::{prop_labels, test_drive, toggle_rects};

    fn sheet() -> Sheet {
        let mut s = Sheet::default();
        s.labels = (0..2)
            .map(|k| NetLabel {
                locked: false,
                rot: 0,
                pos: [10.0 * k as f32, 0.0],
                text: format!("N{k}"),
                style: None,
            })
            .collect();
        s.ports = (0..2)
            .map(|k| Port {
                locked: k == 1,
                pos: [0.0, 10.0 * k as f32],
                name: format!("P{k}"),
                rot: 0,
                io: PortIo::Unspecified,
                width: 40.0 + k as f32,
                style: None,
            })
            .collect();
        s.off_sheets = (0..2)
            .map(|k| OffSheet {
                pos: [30.0, 10.0 * k as f32],
                name: "SIG".into(),
                rot: 0,
                style: None,
                locked: false,
            })
            .collect();
        s.texts = (0..2)
            .map(|k| SchText {
                locked: false,
                pos: [0.0, 50.0 + 10.0 * k as f32],
                text: "T".into(),
                size: 6.0,
                rot: 0,
                style: None,
            })
            .collect();
        s.notes.push(SchNote {
            min: [40.0, 40.0],
            max: [60.0, 50.0],
            text: "N".into(),
            style: None,
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
        });
        s.junctions = vec![Junction::at([5.0, 5.0]), Junction::at([15.0, 5.0])];
        s
    }

    /// The row labels of the Properties of `set`, and the sheet after `act` ran on the drawn panel.
    fn labels_of(s: &mut Sheet, set: &[Sel]) -> Vec<String> {
        let ctx = test_drive::ctx();
        let mut st = SheetState::new();
        st.sel = set[0];
        st.multi = set.to_vec();
        let mut mm = true;
        test_drive::run(&ctx, vec![], &mut |ui: &mut Ui| {
            super::super::panels::properties_ui(ui, s, &mut st, &mut mm);
        });
        prop_labels(&ctx)
    }

    fn has(labels: &[String], want: &[&str]) {
        for w in want {
            assert!(labels.iter().any(|l| l == w), "{w} missing from {labels:?}");
        }
    }

    #[test]
    fn several_ports_show_location_width_and_lock_like_one_port() {
        let mut s = sheet();
        let labels = labels_of(&mut s, &[Sel::Port(0), Sel::Port(1)]);
        has(&labels, &["Electrical Type", "Width", "Location", "Rotation", "Lock"]);
    }

    #[test]
    fn several_labels_junctions_and_off_sheets_show_their_location_and_lock() {
        let mut s = sheet();
        has(
            &labels_of(&mut s, &[Sel::Label(0), Sel::Label(1)]),
            &["Location", "Rotation", "Lock", "Net Name"],
        );
        has(&labels_of(&mut s, &[Sel::Junction(0), Sel::Junction(1)]), &["Location", "Size", "Lock"]);
        has(&labels_of(&mut s, &[Sel::OffSheet(0), Sel::OffSheet(1)]), &["Net Name", "Location", "Lock"]);
    }

    #[test]
    fn texts_and_notes_and_a_port_with_an_off_sheet_show_the_lock_row() {
        let mut s = sheet();
        has(&labels_of(&mut s, &[Sel::Text(0), Sel::Note(0)]), &["Location", "Lock"]);
        has(&labels_of(&mut s, &[Sel::Port(0), Sel::OffSheet(0)]), &["Location", "Rotation", "Lock"]);
    }

    #[test]
    fn a_mixed_selection_shows_location_and_the_padlock_locks_every_kind() {
        let mut s = sheet();
        let set = [Sel::Label(0), Sel::Junction(0), Sel::Text(1)];
        has(&labels_of(&mut s, &set), &["Location", "Lock"]);
        let ctx = test_drive::ctx();
        let mut st = SheetState::new();
        st.sel = set[0];
        st.multi = set.to_vec();
        let mut mm = true;
        let mut f = |ui: &mut Ui| {
            super::super::panels::properties_ui(ui, &mut s, &mut st, &mut mm);
        };
        test_drive::run(&ctx, vec![], &mut f);
        let lock = toggle_rects(&ctx, "lock")[0];
        test_drive::click(&ctx, lock.center(), &mut f);
        drop(f);
        assert!(set.iter().all(|x| is_locked(&s, *x)), "all locked");
    }

    #[test]
    fn a_width_typed_for_several_ports_goes_to_each() {
        let mut s = sheet();
        let ctx = test_drive::ctx();
        let mut st = SheetState::new();
        st.sel = Sel::Port(0);
        st.multi = vec![Sel::Port(0), Sel::Port(1)];
        let mut mm = false;
        let mut f = |ui: &mut Ui| {
            super::super::panels::properties_ui(ui, &mut s, &mut st, &mut mm);
        };
        test_drive::run(&ctx, vec![], &mut f);
        assert_eq!(test_drive::mixed_text(&ctx, "multi_port_width").as_deref(), Some(MIXED), "40 and 41: a dash");
        let cell = test_drive::row(&ctx, "Width").unwrap();
        test_drive::type_into(&ctx, pos2(cell.left() + 20.0, cell.center().y), "50", &mut f);
        drop(f);
        let w = s.ports[0].width;
        assert!(
            w > 0.0 && s.ports.iter().all(|p| p.width == w),
            "one width for both: {:?}",
            s.ports.iter().map(|p| p.width).collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod look_tests {
    use super::*;

    fn label(style: Option<TextStyle>) -> NetLabel {
        NetLabel {
            pos: [0.0, 0.0],
            text: "N".into(),
            style,
            rot: 0,
            locked: false,
        }
    }

    #[test]
    fn shared_look_is_the_value_every_text_has() {
        let a = TextStyle {
            bold: true,
            color: Some([1, 2, 3, 255]),
            ..TextStyle::default()
        };
        let b = TextStyle {
            bold: true,
            italic: true,
            color: Some([1, 2, 3, 255]),
            ..TextStyle::default()
        };
        let sh = shared_look(&[a.clone(), b]);
        assert_eq!(sh.bold, Some(true));
        assert_eq!(sh.italic, None);
        assert_eq!(sh.own, Some(true));
        assert_eq!(sh.colour, Some([1, 2, 3, 255]));
        assert_eq!(sh.mono, Some(false));
        let c = TextStyle {
            color: Some([9, 9, 9, 255]),
            ..a.clone()
        };
        assert_eq!(shared_look(&[a.clone(), c]).colour, None);
        assert_eq!(shared_look(&[a, TextStyle::default()]).own, None);
    }

    #[test]
    fn a_change_writes_only_its_field_to_every_text() {
        let mut sheet = Sheet {
            labels: vec![
                label(Some(TextStyle {
                    bold: true,
                    ..TextStyle::default()
                })),
                label(None),
            ],
            ..Sheet::default()
        };
        let sels = [Sel::Label(0), Sel::Label(1)];
        assert!(edit_looks(&mut sheet, &sels, |s| s.italic = true));
        let first = sheet.labels[0].style.clone().unwrap();
        let second = sheet.labels[1].style.clone().unwrap();
        assert!(first.bold && first.italic);
        assert!(!second.bold && second.italic);
        // The text without a style keeps the legacy anchor of a label.
        assert_eq!(second.align, TbAlign::Left);
        assert_eq!(second.valign, TbVAlign::Bottom);
        let looks = [look_of(&mut sheet, sels[0]), look_of(&mut sheet, sels[1])];
        let sh = shared_look(&looks);
        assert_eq!(sh.bold, None);
        assert_eq!(sh.italic, Some(true));
        // An edit that changes nothing writes nothing.
        assert!(!edit_looks(&mut sheet, &sels, |s| s.italic = true));
    }
}
