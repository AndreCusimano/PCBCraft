//! The two pickers of a library component's editor: Symbol "Select…" (Select Symbol) and Footprints "Add…" (Add
//! Footprint). Each is a modal window over the whole list of the library, with the highlighted entry previewed at
//! its right. The state of a dialog, what its search matches, which footprints fit the symbol, and what OK changes
//! are plain functions here, so they are tested without a window.

use super::dialogs::DlgWin;
use super::panel_comp_preview::{cached_meshes, paint_3d};
use super::view_component::{paint_footprint, paint_none, paint_symbol_part};
use super::view_lib_docs::{count_text, hit, list_footer, FOOT_GAP, FOOT_H, WARN_COL};
use crate::lib_edit;
use crate::library::LibComponent;
use crate::model::{FootprintDef, SymbolDef};
use crate::ui_kit::table::{cell_text, text_table, ColumnDef, ListOrder, SavedColumns, SortVal, Table, TextOpts};
use crate::ui_kit::{self, pal};
use eframe::egui::{self, vec2, Sense};
use std::path::PathBuf;

/// Name and note of the row that picks no symbol (a board-only part).
const NONE_NAME: &str = "(none)";
const NONE_NOTE: &str = "Board-only part: no symbol";
/// Width of the dialogs' buttons.
const BTN_W: f32 = 84.0;
/// Room under the content of a dialog for its button row.
const BUTTON_ROW_H: f32 = 40.0;
/// Space between the list and the preview side of a dialog.
const GAP: f32 = 14.0;
/// Height of the symbol preview, of the footprint preview and of the 3D preview.
const SYM_PREVIEW_H: f32 = 240.0;
const FP_PREVIEW_H: f32 = 180.0;
/// Share of the dialog's width the list takes.
const LIST_SHARE: f32 = 0.55;

/// What the Symbol dialog picks: a library symbol, or none (a board-only part).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Choice {
    NoSymbol,
    Symbol(String),
}

/// The Symbol dialog's state while it is open: the search, the highlighted symbol and the variant highlighted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SymPick {
    pub search: String,
    pub choice: Choice,
    pub alt: u8,
}

/// The Footprint dialog's state while it is open: the search, the "Only compatible" filter and the highlighted name.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FpPick {
    pub search: String,
    pub only_compat: bool,
    pub sel: Option<String>,
}

impl FpPick {
    /// A new dialog: the list shows the compatible footprints only.
    pub(super) fn open() -> Self {
        Self {
            search: String::new(),
            only_compat: true,
            sel: None,
        }
    }
}

/// How a picker dialog ended: Cancel, or OK with what it picked (a symbol and variant, or a footprint name).
pub(super) enum Done {
    Cancel,
    Symbol { choice: Choice, alt: u8 },
    Footprint(String),
}

/// One row of the Footprint dialog: whether the footprint fits the symbol (`fit`) and is already listed.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FpRow {
    pub name: String,
    pub pads: usize,
    pub fit: Result<(), String>,
    pub listed: bool,
}

impl FpRow {
    /// Whether Add takes this footprint: it fits and is not in the list yet.
    pub(super) fn can_add(&self) -> bool {
        !self.listed && self.fit.is_ok()
    }

    /// The reason Add is off for this row (None when it can be added).
    pub(super) fn why_not(&self) -> Option<String> {
        if self.listed {
            Some("Already in the list".to_string())
        } else {
            self.fit.clone().err()
        }
    }

    /// The text of the Note column: "In the list", the reason it does not fit, or nothing.
    pub(super) fn note(&self) -> String {
        if self.listed {
            "In the list".to_string()
        } else {
            self.fit.clone().err().unwrap_or_default()
        }
    }
}

/// The part a preview shows: All (0, the single-part view) unless a part is chosen, and never past the last part.
/// A symbol with one part, or none chosen yet, shows All.
pub(super) fn preview_part(chosen: Option<u8>, parts: u8) -> u8 {
    if parts <= 1 {
        0
    } else {
        chosen.unwrap_or(0).min(parts)
    }
}

/// The Symbol dialog's state when it opens: the component's symbol highlighted (none for a board-only part), with
/// the variant the component places.
pub(super) fn open_symbol(c: &LibComponent) -> SymPick {
    let choice = match &c.symbol {
        Some(n) => Choice::Symbol(n.clone()),
        None => Choice::NoSymbol,
    };
    SymPick {
        search: String::new(),
        choice,
        alt: c.symbol_alt,
    }
}

/// Highlights `choice`. Another symbol starts at its default variant; the same one keeps the variant picked.
pub(super) fn highlight(p: &mut SymPick, choice: Choice) {
    if p.choice != choice {
        p.alt = 0;
    }
    p.choice = choice;
}

/// The rows of the Symbol list for the search `q`: the "(none)" row first (when it matches), then the library's
/// symbols in library order, each whose name or description matches.
pub(super) fn symbol_rows(syms: &[SymbolDef], q: &str) -> Vec<Choice> {
    let mut out = vec![];
    if hit(q, NONE_NAME, NONE_NOTE) {
        out.push(Choice::NoSymbol);
    }
    out.extend(syms.iter().filter(|s| hit(q, &s.name, &s.description)).map(|s| Choice::Symbol(s.name.clone())));
    out
}

/// The cells of a Symbol row: name, description, pin count.
pub(super) fn symbol_cells(choice: &Choice, syms: &[SymbolDef]) -> [String; 3] {
    match choice {
        Choice::NoSymbol => [NONE_NAME.to_string(), NONE_NOTE.to_string(), "-".to_string()],
        Choice::Symbol(n) => match syms.iter().find(|s| &s.name == n) {
            Some(s) => [s.name.clone(), s.description.clone(), s.pins.len().to_string()],
            None => [n.clone(), "Not in the library".to_string(), "-".to_string()],
        },
    }
}

/// The symbol a choice names, if the library has it.
fn def_of<'a>(choice: &Choice, syms: &'a [SymbolDef]) -> Option<&'a SymbolDef> {
    match choice {
        Choice::NoSymbol => None,
        Choice::Symbol(n) => syms.iter().find(|s| &s.name == n),
    }
}

/// OK of the Symbol dialog: the component gets the symbol chosen (none clears it) and the variant picked. Returns
/// whether the symbol changed (`lib_edit::set_symbol`).
pub(super) fn apply_symbol(c: &mut LibComponent, choice: &Choice, alt: u8) -> bool {
    let name = match choice {
        Choice::NoSymbol => None,
        Choice::Symbol(n) => Some(n.as_str()),
    };
    let changed = lib_edit::set_symbol(c, name);
    if name.is_some() {
        c.symbol_alt = alt;
    }
    changed
}

/// The rows of the Footprint list for the search `q`: the footprints whose name or description matches, each with
/// its fit against the symbol (`check`) and whether the component lists it. "Only compatible" keeps the fitting ones.
pub(super) fn footprint_rows(
    fps: &[FootprintDef],
    q: &str,
    only_compat: bool,
    listed: &[String],
    check: &dyn Fn(&FootprintDef) -> Result<(), String>,
) -> Vec<FpRow> {
    fps.iter()
        .filter(|d| hit(q, &d.name, &d.description))
        .map(|d| FpRow {
            name: d.name.clone(),
            pads: d.pads.iter().filter(|p| !p.number.trim().is_empty()).count(),
            fit: check(d),
            listed: listed.contains(&d.name),
        })
        .filter(|r| !only_compat || r.fit.is_ok())
        .collect()
}

/// Add of the Footprint dialog: the footprint `name` goes to the end of the component's list. It is refused when it
/// is listed already or does not fit (`fit`, the check of `footprint_rows`). Returns the refusal in words.
pub(super) fn add_footprint_checked(c: &mut LibComponent, name: &str, fit: Result<(), String>) -> Result<(), String> {
    if c.footprints.iter().any(|f| f == name) {
        return Err("Already in the list".to_string());
    }
    fit?;
    if lib_edit::add_footprint(c, name) {
        Ok(())
    } else {
        Err("Already in the list".to_string())
    }
}

/// The Select Symbol dialog while it is open. Returns what it ended with (the state is then dropped); None while it is
/// open. OK or a double click picks the highlighted row; Cancel, Escape and the close button change nothing.
pub(super) fn symbol_dialog(ctx: &egui::Context, shot: bool, pick: &mut Option<SymPick>, syms: &[SymbolDef]) -> Option<Done> {
    let p = pick.as_mut()?;
    let mut out: Option<Done> = None;
    DlgWin::new("Select Symbol", shot)
        .size([760.0, 520.0])
        .min_size([620.0, 420.0])
        .show(ctx, |ui| {
            let mut confirm = false;
            let content_h = (ui.available_height() - BUTTON_ROW_H).max(200.0);
            ui.allocate_ui(vec2(ui.available_width(), content_h), |ui| {
                ui.horizontal_top(|ui| {
                    let total = ui.available_width();
                    let left_w = ((total - GAP) * LIST_SHARE).floor();
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui_kit::search_field(ui, &mut p.search, "Search");
                        ui.add_space(8.0);
                        let rows = symbol_rows(syms, &p.search);
                        let cells: Vec<Vec<String>> = rows.iter().map(|c| symbol_cells(c, syms).to_vec()).collect();
                        let mut sel = rows.iter().position(|c| *c == p.choice);
                        let defs = [
                            ColumnDef::new("name", "Name", true, 200.0),
                            ColumnDef::new("description", "Description", true, 260.0),
                            ColumnDef::new("pins", "Pins", true, 70.0),
                        ];
                        let h = (ui.available_height() - FOOT_H - FOOT_GAP).max(120.0);
                        let mut dbl: Option<usize> = None;
                        let changed = text_table(ui, "libsym_pick_rows", &defs, &cells, &mut sel, TextOpts::filling(h), &mut |i, resp| {
                            if resp.double_clicked() {
                                dbl = Some(i);
                            }
                        });
                        if changed {
                            if let Some(i) = sel {
                                highlight(p, rows[i].clone());
                            }
                        }
                        if let Some(i) = dbl {
                            highlight(p, rows[i].clone());
                            confirm = true;
                        }
                        let shown = rows.iter().filter(|c| matches!(c, Choice::Symbol(_))).count();
                        list_footer(ui, None, &count_text("symbol", shown, syms.len(), !p.search.trim().is_empty()));
                    });
                    ui.add_space(GAP);
                    ui.vertical(|ui| {
                        ui.set_width(total - left_w - GAP);
                        let w = ui.available_width();
                        let def = def_of(&p.choice, syms);
                        let title = match &p.choice {
                            Choice::NoSymbol => NONE_NAME.to_string(),
                            Choice::Symbol(n) => n.clone(),
                        };
                        ui.label(ui_kit::bold_text(title));
                        ui.add_space(6.0);
                        let (r, _) = ui.allocate_exact_size(vec2(w, SYM_PREVIEW_H), Sense::hover());
                        let painter = ui.painter_at(r);
                        match def {
                            Some(d) => paint_symbol_part(&painter, r, d, p.alt, 0),
                            None if p.choice == Choice::NoSymbol => paint_none(&painter, r, NONE_NOTE),
                            None => paint_none(&painter, r, "Symbol not found"),
                        }
                        ui.add_space(10.0);
                        ui.label(ui_kit::bold_text("Variants"));
                        ui.add_space(6.0);
                        if let Some(d) = def {
                            let names: Vec<String> = (0..d.alt_count()).map(|i| d.alt_name(i)).collect();
                            let mut sel = Some(p.alt.min(names.len().saturating_sub(1) as u8) as usize);
                            let defs = [ColumnDef::new("variant", "Variant", true, 160.0)];
                            let mut saved = SavedColumns::load(ui.ctx(), "libsym_pick_variants", &defs);
                            let ids = saved.set.visible_ids(&defs);
                            let view = ListOrder::new(ui.ctx(), "libsym_pick_variants", &ids, names.len(), &["variant"], |i, _| {
                                SortVal::Text(names[i].clone())
                            });
                            let vh = ui.available_height().max(60.0);
                            let before = sel;
                            let mut shown = view.display(sel);
                            let mut clicked: Option<usize> = None;
                            let table = view.apply(Table::new("libsym_pick_variants", &[]).height(vh).columns(&mut saved.set, &defs), &mut clicked);
                            table.show(
                                ui,
                                names.len(),
                                &mut shown,
                                &mut |ui, row, _col, rect, on| {
                                    let color = if on { egui::Color32::WHITE } else { pal::TEXT };
                                    cell_text(ui, rect, &names[view.data(row)], color);
                                },
                                &mut |_, _| {},
                            );
                            view.finish(ui.ctx(), "libsym_pick_variants", clicked);
                            saved.end(ui);
                            sel = shown.map(|d| view.data(d));
                            if sel != before {
                                if let Some(i) = sel {
                                    p.alt = i as u8;
                                }
                            }
                        } else {
                            ui.weak("No variants: the part has no symbol.");
                        }
                    });
                });
            });
            match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                Some(0) => confirm = true,
                Some(_) => out = Some(Done::Cancel),
                None => {}
            }
            if confirm && out.is_none() {
                out = Some(Done::Symbol {
                    choice: p.choice.clone(),
                    alt: p.alt,
                });
            }
        });
    if DlgWin::take_cancel(ctx) {
        out = Some(Done::Cancel);
    }
    if out.is_some() {
        *pick = None;
    }
    out
}

/// The Add Footprint dialog while it is open. Returns what it ended with (the state is then dropped); None while it
/// is open. Add or a double click on a row that can be added picks it; the Add button is off for the others, with the
/// reason beside it. `check` is the fit against the component's symbol, `listed` its footprints, `lib_dir` the
/// library folder (for the 3D models).
pub(super) fn footprint_dialog(
    ctx: &egui::Context,
    shot: bool,
    pick: &mut Option<FpPick>,
    fps: &[FootprintDef],
    listed: &[String],
    check: &dyn Fn(&FootprintDef) -> Result<(), String>,
    lib_dir: Option<PathBuf>,
) -> Option<Done> {
    let p = pick.as_mut()?;
    let mut out: Option<Done> = None;
    DlgWin::new("Add Footprint", shot)
        .size([800.0, 540.0])
        .min_size([660.0, 440.0])
        .show(ctx, |ui| {
            let mut add: Option<String> = None;
            let content_h = (ui.available_height() - BUTTON_ROW_H).max(200.0);
            ui.allocate_ui(vec2(ui.available_width(), content_h), |ui| {
                ui.horizontal_top(|ui| {
                    let total = ui.available_width();
                    let left_w = ((total - GAP) * LIST_SHARE).floor();
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui_kit::search_field(ui, &mut p.search, "Search");
                        ui.add_space(6.0);
                        ui.checkbox(&mut p.only_compat, "Only compatible")
                            .on_hover_text("Hide the footprints whose pads do not fit the symbol");
                        ui.add_space(6.0);
                        let rows = footprint_rows(fps, &p.search, p.only_compat, listed, check);
                        // The columns: the chooser keeps the shown ones and their order (see `text_table`); the check mark
                        // of the compatibility is drawn in red when it does not fit.
                        let defs = [
                            ColumnDef::new("footprint", "Footprint", true, 200.0),
                            ColumnDef::new("pads", "Pads", true, 64.0),
                            ColumnDef::new("compatible", "Compatible", true, 96.0),
                            ColumnDef::new("note", "Note", true, 170.0),
                        ];
                        let mut saved = SavedColumns::load(ui.ctx(), "libfp_pick_rows", &defs);
                        let ids = saved.set.visible_ids(&defs);
                        // The rows in the sort's order (a header click sorts by the column; `view.data` maps them back).
                        let view = ListOrder::new(
                            ui.ctx(),
                            "libfp_pick_rows",
                            &ids,
                            rows.len(),
                            &["footprint", "pads", "compatible", "note"],
                            |i, k| {
                                let r = &rows[i];
                                match k {
                                    "pads" => SortVal::Num(r.pads as f64),
                                    "compatible" => SortVal::Text(if r.fit.is_ok() { "1" } else { "0" }.to_string()),
                                    "note" => SortVal::Text(r.note()),
                                    _ => SortVal::Text(r.name.clone()),
                                }
                            },
                        );
                        let mut sel = view.display(p.sel.as_ref().and_then(|s| rows.iter().position(|r| &r.name == s)));
                        let h = (ui.available_height() - FOOT_H - FOOT_GAP).max(120.0);
                        let mut dbl: Option<usize> = None;
                        let mut clicked: Option<usize> = None;
                        let table = view.apply(Table::new("libfp_pick_rows", &[]).height(h).columns(&mut saved.set, &defs), &mut clicked);
                        let changed = table.show(
                            ui,
                            rows.len(),
                            &mut sel,
                            &mut |ui, n, k, rect, on| {
                                let r = &rows[view.data(n)];
                                let color = if on { egui::Color32::WHITE } else { pal::TEXT };
                                match ids[k].as_str() {
                                    "pads" => cell_text(ui, rect, &r.pads.to_string(), color),
                                    "compatible" => {
                                        let (mark, c) = if r.fit.is_ok() {
                                            ("✓", color)
                                        } else {
                                            ("✗", if on { color } else { WARN_COL })
                                        };
                                        cell_text(ui, rect, mark, c);
                                    }
                                    "note" => cell_text(ui, rect, &r.note(), if on { color } else { pal::WEAK }),
                                    _ => cell_text(ui, rect, &r.name, color),
                                }
                            },
                            &mut |n, resp| {
                                if resp.double_clicked() {
                                    dbl = Some(view.data(n));
                                }
                            },
                        );
                        view.finish(ui.ctx(), "libfp_pick_rows", clicked);
                        saved.end(ui);
                        if changed {
                            p.sel = sel.map(|i| rows[view.data(i)].name.clone());
                        }
                        if let Some(i) = dbl {
                            p.sel = Some(rows[i].name.clone());
                            if rows[i].can_add() {
                                add = Some(rows[i].name.clone());
                            }
                        }
                        let shown = rows.len();
                        list_footer(
                            ui,
                            None,
                            &count_text("footprint", shown, fps.len(), !p.search.trim().is_empty() || p.only_compat),
                        );
                    });
                    ui.add_space(GAP);
                    ui.vertical(|ui| {
                        ui.set_width(total - left_w - GAP);
                        let w = ui.available_width();
                        let def = p.sel.as_ref().and_then(|s| fps.iter().find(|d| &d.name == s));
                        ui.label(ui_kit::bold_text(p.sel.clone().unwrap_or_else(|| "No footprint selected".to_string())));
                        ui.add_space(6.0);
                        let (r, _) = ui.allocate_exact_size(vec2(w, FP_PREVIEW_H), Sense::hover());
                        let painter = ui.painter_at(r);
                        match def {
                            Some(d) => paint_footprint(&painter, r, d),
                            None => paint_none(&painter, r, "No footprint"),
                        }
                        ui.add_space(8.0);
                        ui.label(ui_kit::bold_text("3D"));
                        ui.add_space(6.0);
                        let (r3, _) = ui.allocate_exact_size(vec2(w, FP_PREVIEW_H), Sense::hover());
                        let painter = ui.painter_at(r3);
                        match def {
                            Some(d) => {
                                let meshes = cached_meshes(ui, lib_dir.clone(), None, d, 0);
                                if meshes.is_empty() {
                                    paint_none(&painter, r3, "No 3D model");
                                } else {
                                    paint_3d(&painter, r3, d, &meshes);
                                }
                            }
                            None => paint_none(&painter, r3, "No 3D model"),
                        }
                    });
                });
            });
            // The reason the highlighted footprint cannot be added, or what to do first.
            let row = p
                .sel
                .as_ref()
                .and_then(|s| footprint_rows(fps, "", false, listed, check).into_iter().find(|r| &r.name == s));
            let (can_add, why) = match &row {
                Some(r) => (r.can_add(), r.why_not()),
                None => (false, Some("Select a footprint to add".to_string())),
            };
            let mut cancel = false;
            ui_kit::dialog_buttons(ui, |ui| {
                if let Some(why) = &why {
                    ui.label(egui::RichText::new(why.as_str()).color(WARN_COL));
                }
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::bordered_button(ui, "Cancel", BTN_W).clicked() {
                        cancel = true;
                    }
                    if ui_kit::bordered_button_enabled(ui, can_add, "Add", BTN_W).clicked() {
                        add = p.sel.clone();
                    }
                });
            });
            if cancel {
                out = Some(Done::Cancel);
            } else if let Some(name) = add {
                out = Some(Done::Footprint(name));
            }
        });
    if DlgWin::take_cancel(ctx) {
        out = Some(Done::Cancel);
    }
    if out.is_some() {
        *pick = None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::builtin_components;
    use crate::model::{builtin_footprints, builtin_symbols};

    fn syms() -> Vec<SymbolDef> {
        builtin_symbols()
    }

    #[test]
    fn symbol_search_matches_name_or_description_and_keeps_library_order() {
        let s = syms();
        let all = symbol_rows(&s, "");
        assert_eq!(all.len(), s.len() + 1, "all symbols and the (none) row");
        assert_eq!(all[0], Choice::NoSymbol);
        assert_eq!(all[1], Choice::Symbol(s[0].name.clone()));
        let first = &s[0];
        let by_name = symbol_rows(&s, &first.name.to_ascii_uppercase());
        assert!(by_name.contains(&Choice::Symbol(first.name.clone())), "the name matches, case ignored");
        let by_desc = symbol_rows(&s, first.description.split_whitespace().next().unwrap_or(""));
        assert!(by_desc.contains(&Choice::Symbol(first.name.clone())));
        assert!(symbol_rows(&s, "no such symbol anywhere xyz").is_empty());
    }

    #[test]
    fn the_none_row_is_found_by_its_words_only() {
        let s = syms();
        assert!(symbol_rows(&s, "board").contains(&Choice::NoSymbol));
        assert!(!symbol_rows(&s, "board").iter().any(|c| matches!(c, Choice::Symbol(n) if n == NONE_NAME)));
        assert!(!symbol_rows(&s, "zzzz-no-match").contains(&Choice::NoSymbol));
    }

    #[test]
    fn symbol_cells_give_name_description_and_pin_count() {
        let s = syms();
        let cells = symbol_cells(&Choice::Symbol(s[0].name.clone()), &s);
        assert_eq!(cells[0], s[0].name);
        assert_eq!(cells[2], s[0].pins.len().to_string());
        assert_eq!(symbol_cells(&Choice::NoSymbol, &s)[0], NONE_NAME);
    }

    #[test]
    fn highlighting_another_symbol_starts_at_its_default_variant() {
        let mut p = SymPick {
            search: String::new(),
            choice: Choice::Symbol("A".into()),
            alt: 2,
        };
        highlight(&mut p, Choice::Symbol("A".into()));
        assert_eq!(p.alt, 2, "the same symbol keeps the variant picked");
        highlight(&mut p, Choice::Symbol("B".into()));
        assert_eq!(p.alt, 0, "another symbol starts at its default variant");
        assert_eq!(p.choice, Choice::Symbol("B".into()));
    }

    #[test]
    fn opening_the_dialog_highlights_the_component_symbol_and_variant() {
        let mut c = builtin_components()
            .into_iter()
            .find(|c| c.symbol.is_some())
            .expect("a built-in component with a symbol");
        c.symbol_alt = 1;
        let p = open_symbol(&c);
        assert_eq!(p.choice, Choice::Symbol(c.symbol.clone().unwrap()));
        assert_eq!(p.alt, 1);
        c.symbol = None;
        assert_eq!(open_symbol(&c).choice, Choice::NoSymbol);
    }

    #[test]
    fn ok_sets_the_symbol_and_the_variant_it_was_picked_with() {
        let s = syms();
        let mut c = builtin_components()
            .into_iter()
            .find(|c| c.symbol.is_some())
            .expect("a component with a symbol");
        let other = s.iter().find(|d| Some(&d.name) != c.symbol.as_ref()).expect("a second symbol").name.clone();
        assert!(apply_symbol(&mut c, &Choice::Symbol(other.clone()), 0), "the symbol changed");
        assert_eq!(c.symbol.as_deref(), Some(other.as_str()));
        assert_eq!(c.symbol_alt, 0);
        // The same symbol with another variant: only the variant changes.
        assert!(!apply_symbol(&mut c, &Choice::Symbol(other.clone()), 2), "the symbol did not change");
        assert_eq!(c.symbol_alt, 2);
        // None clears the symbol (a board-only part).
        assert!(apply_symbol(&mut c, &Choice::NoSymbol, 3));
        assert_eq!(c.symbol, None);
    }

    #[test]
    fn the_footprint_list_filters_by_search_and_compatibility_and_marks_listed_ones() {
        let fps = builtin_footprints();
        let listed = vec![fps[0].name.clone()];
        // A stand-in check: even pad counts fit, odd ones do not.
        let check = |d: &FootprintDef| -> Result<(), String> {
            if d.pads.len() % 2 == 0 {
                Ok(())
            } else {
                Err("odd pads".to_string())
            }
        };
        let all = footprint_rows(&fps, "", false, &listed, &check);
        assert_eq!(all.len(), fps.len());
        let first = all.iter().find(|r| r.name == fps[0].name).unwrap();
        assert!(first.listed);
        assert!(!first.can_add(), "a listed footprint cannot be added again");
        assert_eq!(first.why_not().as_deref(), Some("Already in the list"));
        let compat = footprint_rows(&fps, "", true, &listed, &check);
        assert!(compat.iter().all(|r| r.fit.is_ok()), "only compatible: nothing that does not fit");
        assert_eq!(
            compat.len(),
            all.iter().filter(|r| r.fit.is_ok()).count(),
            "the filter keeps exactly the fitting rows"
        );
        let searched = footprint_rows(&fps, &fps[1].name, false, &listed, &check);
        assert!(searched.iter().any(|r| r.name == fps[1].name));
        assert!(footprint_rows(&fps, "no such footprint xyz", false, &listed, &check).is_empty());
    }

    #[test]
    fn add_refuses_a_listed_or_misfitting_footprint_and_adds_a_fitting_one_once() {
        let fps = builtin_footprints();
        let mut c = builtin_components()
            .into_iter()
            .find(|c| !c.footprints.is_empty())
            .expect("a component with a footprint");
        let before = c.footprints.clone();
        let listed = c.footprints[0].clone();
        assert!(add_footprint_checked(&mut c, &listed, Ok(())).is_err(), "already listed");
        let fresh = fps
            .iter()
            .find(|d| !c.footprints.contains(&d.name))
            .expect("an unlisted footprint")
            .name
            .clone();
        assert!(add_footprint_checked(&mut c, &fresh, Err("missing pads: 9".into())).is_err(), "does not fit");
        assert_eq!(c.footprints, before, "a refused add changes nothing");
        assert!(add_footprint_checked(&mut c, &fresh, Ok(())).is_ok());
        assert_eq!(c.footprints.last(), Some(&fresh));
        assert!(add_footprint_checked(&mut c, &fresh, Ok(())).is_err(), "added once");
    }

    #[test]
    fn a_row_that_does_not_fit_gives_the_reason_as_its_note() {
        let r = FpRow {
            name: "X".into(),
            pads: 2,
            fit: Err("missing pads: 5".into()),
            listed: false,
        };
        assert!(!r.can_add());
        assert_eq!(r.note(), "missing pads: 5");
        assert_eq!(r.why_not().as_deref(), Some("missing pads: 5"));
        let ok = FpRow {
            name: "Y".into(),
            pads: 2,
            fit: Ok(()),
            listed: false,
        };
        assert!(ok.can_add());
        assert_eq!(ok.note(), "");
    }

    #[test]
    fn previews_show_all_parts_by_default() {
        assert_eq!(preview_part(None, 3), 0, "a multi-part symbol shows All until a part is picked");
        assert_eq!(preview_part(None, 1), 0);
        assert_eq!(preview_part(Some(2), 3), 2, "a picked part is kept");
        assert_eq!(preview_part(Some(2), 1), 0, "a single-part symbol has no part to pick");
        assert_eq!(preview_part(Some(7), 3), 3, "never past the last part");
    }
}
