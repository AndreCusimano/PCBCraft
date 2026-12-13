//! Central view of an output job document: the outputs grouped by category (enabled flag, name,
//! kind, variant, folder), add / remove / duplicate / move, run buttons and the last run. Also the undo
//! steps of these documents and the runs (the MCP tools in `mcp_outjob.rs` use the same functions).

use super::library_bar::{self, LibAction, LibDialog, LibResult};
use super::*;
use crate::model::{Document, DrawViewKind, Layer, OutputItem, OutputJob, OutputKind, OutputSettings, PnpSide, Zeros, NO_VARIATION, PAPER_SIZES};
use crate::output::bom::{BOM_COLUMNS, PNP_COLUMNS};
use crate::output::plot::{self, Page, Prim};
use crate::output::{gerber, job, print};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::project::store_ops;
use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, ColumnDef, SavedColumns, Table};
use std::path::PathBuf;
use std::sync::Arc;

/// The groups of the list, in order.
pub(super) const CATEGORIES: [&str; 5] = ["Fabrication", "Assembly", "Documentation", "Netlist", "3D"];
const UNDO_LIMIT: usize = 100;

/// Per-document state of an output job: undo steps, the selected rows and the last run.
#[derive(Default)]
pub(super) struct OutJobUi {
    undo: Vec<OutputJob>,
    redo: Vec<OutputJob>,
    /// The job before the current run of typing in a text field: one undo step for the whole run.
    typing: Option<OutputJob>,
    /// Selected rows (indices into `items`).
    sel: Vec<usize>,
    last_messages: Vec<String>,
    last_files: Vec<String>,
    /// The Save/Load dialog of the Configuration bar.
    library: Option<LibDialog>,
    /// The pages of the PDF output selected, with the fingerprint of the project they were drawn from.
    thumbs: Option<(u64, Thumbs)>,
    /// The printers the system lists (read once; Refresh reads them again).
    printers: Option<Vec<String>>,
    /// The height of the outputs table, when the splitter below it was dragged (None = its rows, up to 45 %).
    table_h: Option<f32>,
}

/// The pages of a PDF output, shared with the view (drawn from the project, cached).
type Thumbs = Arc<Vec<(String, Page)>>;

/// The page selection and the printer list of the settings pane of a PDF output.
struct PdfLists<'a> {
    pages: &'a [(String, Page)],
    printers: &'a [String],
}

/// A fingerprint of what the pages of a PDF output are drawn from: the documents of the project and the kind.
fn thumbs_key(project: &Project, kind: &OutputKind) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&project.docs).unwrap_or_default().hash(&mut h);
    format!("{kind:?}").hash(&mut h);
    h.finish()
}

/// What a run produced: the folder, the files written and one message per item.
#[derive(Clone)]
pub(super) struct RunReport {
    pub folder: PathBuf,
    pub written: usize,
    pub files: Vec<String>,
    pub messages: Vec<String>,
}

/// A new item of `kind`, in the folder its kind uses by default (as in `job::default_job`).
pub(super) fn new_item(kind: OutputKind, name: &str) -> OutputItem {
    let folder = match &kind {
        OutputKind::Gerber | OutputKind::Drill => "Gerber",
        OutputKind::PickAndPlace => "Assembly",
        OutputKind::Bom => "BOM",
        OutputKind::SchematicPdf | OutputKind::BoardPdf { .. } | OutputKind::Svg { .. } | OutputKind::Drawing { .. } => "Documents",
        OutputKind::Netlist { .. } => "Netlist",
        OutputKind::Step | OutputKind::Idf => "3D",
        OutputKind::Odb | OutputKind::Ipc2581 | OutputKind::Dxf { .. } | OutputKind::Ipc356 => "Fabrication",
        OutputKind::TestPoints => "Assembly",
    };
    OutputItem {
        name: name.into(),
        enabled: true,
        kind,
        folder: folder.into(),
        variant: String::new(),
        settings: Default::default(),
    }
}

/// The buttons of the bar above the table share one width (Configuration bar style).
const BAR: [&str; 7] = ["Add", "Remove", "Duplicate", "Up", "Down", "Run selected", "Run all enabled"];

/// A row of the table: a section header or an output (index into `items`).
#[derive(Clone, Copy)]
enum Row {
    Section(&'static str),
    Item(usize),
}

/// The kinds the Add menu offers. The Draftsman Drawing has its own entry (it links a drawing).
fn add_kinds() -> Vec<(String, OutputKind)> {
    vec![
        ("Gerber".into(), OutputKind::Gerber),
        ("NC Drill".into(), OutputKind::Drill),
        ("Pick and Place".into(), OutputKind::PickAndPlace),
        ("Bill of Materials".into(), OutputKind::Bom),
        ("Schematic PDF".into(), OutputKind::SchematicPdf),
        ("Board PDF".into(), OutputKind::BoardPdf { layers: vec![] }),
        ("SVG".into(), OutputKind::Svg { what: String::new() }),
        ("Netlist".into(), OutputKind::Netlist { format: "pcbcraft".into() }),
        ("STEP".into(), OutputKind::Step),
        ("ODB++".into(), OutputKind::Odb),
        ("IPC-2581".into(), OutputKind::Ipc2581),
        ("DXF".into(), OutputKind::Dxf { layers: vec![] }),
        ("IDF".into(), OutputKind::Idf),
        ("IPC-D-356 Netlist".into(), OutputKind::Ipc356),
        ("Test Point Report".into(), OutputKind::TestPoints),
    ]
}

/// Puts section `cat` in or out of the zip sections of a job.
fn set_zip(sections: &mut Vec<String>, cat: &str, on: bool) {
    sections.retain(|s| s.as_str() != cat);
    if on {
        sections.push(cat.to_string());
    }
}

/// The name of a view kind as the drawing summary shows it.
fn view_label(kind: &DrawViewKind) -> &'static str {
    match kind {
        DrawViewKind::Assembly { bottom: true } => "Assembly (bottom)",
        DrawViewKind::Assembly { .. } => "Assembly (top)",
        DrawViewKind::Fabrication => "Fabrication",
        DrawViewKind::DrillTable => "Drill table",
        DrawViewKind::LayerStack => "Layer stack",
        DrawViewKind::BomTable { .. } => "BOM table",
        DrawViewKind::Isometric => "Isometric",
        DrawViewKind::Section { .. } => "Section",
        DrawViewKind::Notes { .. } => "Notes",
        _ => "View",
    }
}

/// The main options of a Drawing document, one line per sheet and per view (read-only here; the
/// drawing editor changes them).
pub(super) fn draftsman_summary(project: &Project, doc: u64) -> Vec<String> {
    let Some(Document { kind: DocKind::Drawing(d), .. }) = project.docs.iter().find(|d| d.id == doc) else {
        return vec!["No drawing document chosen.".into()];
    };
    let mut out = vec![];
    for (n, (sheet, views, _)) in d.sheets.iter().enumerate() {
        let orient = if sheet.landscape { "landscape" } else { "portrait" };
        let v = views.len();
        out.push(format!("Sheet {}: {} {orient}, {v} view{}", n + 1, sheet.paper, if v == 1 { "" } else { "s" }));
        for view in views {
            out.push(format!("   {} at scale {:.2}", view_label(&view.kind), view.scale));
        }
    }
    if out.is_empty() {
        out.push("No sheets yet: Edit... opens the drawing to lay it out.".into());
    }
    out
}

/// What the settings of an output choose from: the drawings, the layers of the board, the sheets of the
/// project. `default` lists are the writer's choice when nothing is chosen.
struct Choices {
    /// The project's name, and its name without the extension.
    project: String,
    project_stem: String,
    drawings: Vec<(u64, String)>,
    summaries: Vec<(u64, Vec<String>)>,
    /// Gerber layers of the first board, by name (`Layer::name`); all of them are written by default.
    gerber_layers: Vec<String>,
    /// Layers a board print can show (the layer bar), by name.
    print_layers: Vec<String>,
    /// The layers a board print shows when none is chosen.
    print_default: Vec<String>,
    /// Schematic sheets of the project, by document name.
    sheets: Vec<String>,
}

impl Choices {
    fn of(project: &Project) -> Choices {
        let drawings: Vec<(u64, String)> = project
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Drawing(_)))
            .map(|d| (d.id, d.name.clone()))
            .collect();
        let summaries: Vec<(u64, Vec<String>)> = drawings.iter().map(|(d, _)| (*d, draftsman_summary(project, *d))).collect();
        let board = project.docs.iter().find_map(|d| match &d.kind {
            DocKind::Pcb(p) => Some(&**p),
            _ => None,
        });
        let (gerber_layers, print_layers, print_default) = match board {
            Some(pcb) => {
                let default: Vec<Layer> = plot::default_layers(pcb);
                let mut shown = default.clone();
                for l in pcb.bar_layers() {
                    if !shown.contains(&l) {
                        shown.push(l);
                    }
                }
                let names = |v: &[Layer]| v.iter().map(|l| l.name()).collect::<Vec<String>>();
                (names(&gerber::candidate_layers(pcb)), names(&shown), names(&default))
            }
            None => (vec![], vec![], vec![]),
        };
        let sheets = project
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
            .map(|d| d.name.clone())
            .collect();
        let project_stem = project.name.rsplit_once('.').map_or(project.name.as_str(), |(a, _)| a).to_string();
        Choices {
            project: project.name.clone(),
            project_stem,
            drawings,
            summaries,
            gerber_layers,
            print_layers,
            print_default,
            sheets,
        }
    }
}

/// The layer names typed in a comma-separated field (empty = all layers).
fn parse_layers(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Check boxes for a list of names. `chosen` is the list in force; empty means `default` (the writer's
/// choice). The list keeps the order of `all`, and a list equal to `default` is stored as empty again. The
/// last name cannot be unchecked. Returns true when the choice changed.
fn name_checks(ui: &mut egui::Ui, salt: impl std::hash::Hash, all: &[String], default: &[String], chosen: &mut Vec<String>) -> bool {
    let mut changed = false;
    let effective: Vec<String> = if chosen.is_empty() { default.to_vec() } else { chosen.clone() };
    let default_ordered: Vec<String> = all.iter().filter(|n| default.contains(n)).cloned().collect();
    ui.push_id(salt, |ui| {
        ui.horizontal_wrapped(|ui| {
            for name in all {
                let mut on = effective.contains(name);
                if ui.checkbox(&mut on, name.as_str()).changed() {
                    let mut next = effective.clone();
                    if on {
                        next.push(name.clone());
                    } else {
                        next.retain(|n| n != name);
                    }
                    if next.is_empty() {
                        continue;
                    }
                    let ordered: Vec<String> = all.iter().filter(|n| next.contains(n)).cloned().collect();
                    *chosen = if ordered == default_ordered { Vec::new() } else { ordered };
                    changed = true;
                }
            }
        });
    });
    changed
}

/// The BOM columns: a check box per column, the checked ones first in their order (moved with Up and Down).
/// Empty `chosen` means all columns in the standard order. Returns true when the choice changed.
fn bom_columns(ui: &mut egui::Ui, id: u64, i: usize, chosen: &mut Vec<String>) -> bool {
    let mut changed = false;
    let order: Vec<String> = if chosen.is_empty() {
        BOM_COLUMNS.iter().map(|c| c.to_string()).collect()
    } else {
        chosen.clone()
    };
    let mut rows = order.clone();
    rows.extend(BOM_COLUMNS.iter().filter(|c| !order.iter().any(|o| o == *c)).map(|c| c.to_string()));
    ui.push_id(("outjob_bom_cols", id, i), |ui| {
        for name in &rows {
            let pos = order.iter().position(|n| n == name);
            ui.horizontal(|ui| {
                let mut on = pos.is_some();
                if ui.checkbox(&mut on, name.as_str()).changed() {
                    let mut next = order.clone();
                    if on {
                        next.push(name.clone());
                    } else {
                        next.retain(|n| n != name);
                    }
                    if !next.is_empty() {
                        *chosen = next;
                        changed = true;
                    }
                }
                if let Some(p) = pos {
                    if ui.add_enabled(p > 0, egui::Button::new("Up")).clicked() {
                        let mut next = order.clone();
                        next.swap(p, p - 1);
                        *chosen = next;
                        changed = true;
                    }
                    if ui.add_enabled(p + 1 < order.len(), egui::Button::new("Down")).clicked() {
                        let mut next = order.clone();
                        next.swap(p, p + 1);
                        *chosen = next;
                        changed = true;
                    }
                }
            });
        }
    });
    changed
}

/// A row of choices (the label, then the combo): `current` is set to the option picked. Returns true when it changed.
fn choice<T: PartialEq + Clone>(ui: &mut egui::Ui, salt: impl std::hash::Hash, label: &str, current: &mut T, options: &[(T, String)]) -> bool {
    let mut changed = false;
    let shown = options.iter().find(|(v, _)| *v == *current).map_or(String::new(), |(_, t)| t.clone());
    ui_kit::prop_row(ui, label, |ui| {
        crate::ui_kit::combo(ui, salt, shown, crate::ui_kit::ComboW::Medium, |ui| {
            for (v, t) in options {
                if ui.selectable_label(*v == *current, t).clicked() {
                    *current = v.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// A row with a text field. Returns true when the text changed.
fn text_row(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) -> bool {
    let mut changed = false;
    ui_kit::prop_row(ui, label, |ui| {
        changed = ui.add(egui::TextEdit::singleline(value).desired_width(200.0).hint_text(hint)).changed();
    });
    changed
}

/// A check box for `value`. Returns true when it changed.
fn flag(ui: &mut egui::Ui, label: &str, value: &mut bool) -> bool {
    ui.checkbox(value, label).changed()
}

/// A check box that shows the opposite of the stored flag (the flag is "left out"). Returns true when it changed.
fn flag_left_out(ui: &mut egui::Ui, label: &str, left_out: &mut bool) -> bool {
    let mut on = !*left_out;
    if ui.checkbox(&mut on, label).changed() {
        *left_out = !on;
        return true;
    }
    false
}

/// A row of an option the writer does not support yet: greyed, with the words "not supported yet" (also on hover).
fn not_supported(ui: &mut egui::Ui, label: &str) {
    let r = ui.scope(|ui| {
        ui.disable();
        ui_kit::prop_row(ui, label, |ui| {
            ui.label(RichText::new("not supported yet").italics());
        });
    });
    r.response.on_hover_text("not supported yet");
}

/// A collapsible section of the settings pane (open unless closed; the state is kept per title).
fn sect(ui: &mut egui::Ui, title: &str) -> bool {
    let key = egui::Id::new(("outjob_sect", title));
    let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(true);
    ui_kit::section(ui, title, &mut open);
    ui.data_mut(|d| d.insert_temp(key, open));
    open
}

/// The file name without its extension ("DemoBoard.SchDoc" -> "DemoBoard").
fn file_stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

/// The paper choices of a print: each page's own size, then the standard papers.
fn paper_options() -> Vec<(String, String)> {
    let mut v = vec![(String::new(), "Each page's own size".to_string())];
    v.extend(PAPER_SIZES.iter().map(|(n, _, _)| (n.to_string(), n.to_string())));
    v
}

/// Size of a thumbnail box in points.
const THUMB_W: f32 = 160.0;
/// The tallest thumbnail (a portrait page is cut to this height, then drawn smaller).
const THUMB_H_MAX: f32 = 150.0;

/// Paints a page into `r`: the page's proportions on a white sheet, with its lines, outlines, circles and
/// text (text as a bar). A preview: fills are drawn as outlines.
fn paint_thumb(p: &egui::Painter, r: Rect, page: &Page) {
    p.rect_filled(r, 2.0, Color32::from_gray(0x3a));
    let (pw, ph) = (page.size[0].max(1.0) as f32, page.size[1].max(1.0) as f32);
    let s = ((r.width() - 8.0) / pw).min((r.height() - 8.0) / ph);
    let sheet = Rect::from_center_size(r.center(), vec2(pw * s, ph * s));
    p.rect_filled(sheet, 0.0, Color32::WHITE);
    let at = |v: &[f64; 2]| sheet.min + vec2(v[0] as f32 * s, v[1] as f32 * s);
    let col = |c: plot::Rgb| Color32::from_rgb(c[0], c[1], c[2]);
    let ring = |pts: &[[f64; 2]], color: plot::Rgb| {
        let v: Vec<egui::Pos2> = pts.iter().map(at).collect();
        egui::Shape::closed_line(v, Stroke::new(0.6_f32, col(color)))
    };
    for prim in &page.prims {
        let shape = match prim {
            // A picture shows as its box in this preview.
            Prim::Image { at: o, size, .. } => {
                let (x1, y1) = (o[0] + size[0], o[1] + size[1]);
                egui::Shape::closed_line(
                    vec![at(o), at(&[x1, o[1]]), at(&[x1, y1]), at(&[o[0], y1])],
                    Stroke::new(0.6_f32, col([128, 128, 128])),
                )
            }
            Prim::Line { a, b, width, color } => egui::Shape::line_segment([at(a), at(b)], Stroke::new((*width as f32 * s).max(0.5), col(*color))),
            Prim::Polyline { pts, width, color, closed } => {
                let mut v: Vec<egui::Pos2> = pts.iter().map(at).collect();
                if *closed {
                    if let Some(f) = v.first().copied() {
                        v.push(f);
                    }
                }
                egui::Shape::line(v, Stroke::new((*width as f32 * s).max(0.5), col(*color)))
            }
            Prim::Polygon { pts, color } => ring(pts, *color),
            Prim::Compound { rings, color } => {
                for r in rings.iter().skip(1) {
                    p.add(ring(r, *color));
                }
                match rings.first() {
                    Some(outer) => ring(outer, *color),
                    None => continue,
                }
            }
            Prim::Circle { c, r, width, color, filled } => {
                let (c, rad) = (at(c), (*r as f32 * s).max(0.4));
                if *filled {
                    egui::Shape::circle_filled(c, rad, col(*color))
                } else {
                    egui::Shape::circle_stroke(c, rad, Stroke::new((*width as f32 * s).max(0.5), col(*color)))
                }
            }
            Prim::Text { pos, text, size, color, .. } => {
                let len = text.chars().count() as f32 * *size as f32 * s * 0.55;
                let from = at(pos);
                egui::Shape::line_segment([from, from + vec2(len, 0.0)], Stroke::new((*size as f32 * s * 0.6).max(0.8), col(*color)))
            }
        };
        p.add(shape);
    }
}

/// The page selection of a PDF output: a thumbnail per page with its check box (unchecked = left out).
/// Returns true when the selection changed.
fn page_grid(ui: &mut egui::Ui, id: u64, i: usize, st: &mut OutputSettings, thumbs: &[(String, Page)]) -> bool {
    if thumbs.is_empty() {
        ui.label(RichText::new("No pages to print.").color(pal::WEAK));
        return false;
    }
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui_kit::bordered_button(ui, "Select all", 100.0).clicked() {
            st.pages_off.clear();
            changed = true;
        }
        if ui_kit::bordered_button(ui, "Select none", 100.0).clicked() {
            st.pages_off = thumbs.iter().map(|(n, _)| n.clone()).collect();
            changed = true;
        }
    });
    ui.push_id(("outjob_pages", id, i), |ui| {
        ui.horizontal_wrapped(|ui| {
            for (name, page) in thumbs {
                ui.vertical(|ui| {
                    // The page's own proportions: its width is THUMB_W, its height follows (up to THUMB_H_MAX).
                    let (pw, ph) = (page.size[0].max(1.0) as f32, page.size[1].max(1.0) as f32);
                    let h = (THUMB_W * ph / pw).min(THUMB_H_MAX);
                    ui.set_width(THUMB_W);
                    let (r, _) = ui.allocate_exact_size(vec2(THUMB_W, h), Sense::hover());
                    paint_thumb(&ui.painter_at(r), r, page);
                    let mut on = !st.pages_off.contains(name);
                    if ui.checkbox(&mut on, file_stem(name)).changed() {
                        st.pages_off.retain(|n| n != name);
                        if !on {
                            st.pages_off.push(name.clone());
                        }
                        changed = true;
                    }
                });
            }
        });
    });
    changed
}

/// The print options of a PDF output: colour, paper, orientation, margin and scale. The orientation,
/// margin and scale apply only with a paper size. Returns true when something changed.
fn print_options(ui: &mut egui::Ui, id: u64, i: usize, st: &mut OutputSettings) -> bool {
    let mut ch = false;
    let mut colour: u8 = if st.mono {
        2
    } else if st.grey {
        1
    } else {
        0
    };
    let colours = [(0u8, "Colour".to_string()), (1, "Grey".to_string()), (2, "Black and white".to_string())];
    if choice(ui, ("outjob_pr_col", id, i), "Colour", &mut colour, &colours) {
        st.mono = colour == 2;
        st.grey = colour == 1;
        ch = true;
    }
    ch |= choice(ui, ("outjob_pr_paper", id, i), "Paper", &mut st.paper, &paper_options());
    let scales = [
        (0u32, "Fit to paper".to_string()),
        (100, "100 % (1:1)".to_string()),
        (75, "75 %".to_string()),
        (50, "50 %".to_string()),
        (25, "25 %".to_string()),
    ];
    let on_paper = !st.paper.is_empty();
    ui.add_enabled_ui(on_paper, |ui| {
        ch |= choice(
            ui,
            ("outjob_pr_orient", id, i),
            "Orientation",
            &mut st.landscape,
            &[(false, "Portrait".to_string()), (true, "Landscape".to_string())],
        );
        ui_kit::prop_row(ui, "Margin", |ui| {
            ch |= ui
                .add(egui::DragValue::new(&mut st.margin_mm).range(0.0..=50.0).speed(0.2).suffix(" mm"))
                .changed();
        });
        ch |= choice(ui, ("outjob_pr_scale", id, i), "Scale", &mut st.scale_pct, &scales);
    });
    ch
}

/// Where a PDF output goes: the output folder, or a printer (its PDF is printed when the job runs). Returns
/// (a change, a request to list the printers again).
fn destination(ui: &mut egui::Ui, id: u64, i: usize, st: &mut OutputSettings, printers: &[String]) -> (bool, bool) {
    let mut ch = false;
    let mut refresh = false;
    let mut to_printer = st.to_printer;
    if choice(
        ui,
        ("outjob_dest", id, i),
        "Destination",
        &mut to_printer,
        &[(false, "PDF file".to_string()), (true, "Printer".to_string())],
    ) {
        st.to_printer = to_printer;
        ch = true;
    }
    if !st.to_printer {
        ui.label(RichText::new("The PDF is written to the output folder, under the output's name.").color(pal::WEAK));
        return (ch, false);
    }
    let shown = if st.printer.is_empty() {
        "(choose a printer)".to_string()
    } else {
        st.printer.clone()
    };
    ui_kit::prop_row(ui, "Printer", |ui| {
        crate::ui_kit::combo(ui, ("outjob_printer", id, i), shown, crate::ui_kit::ComboW::Medium, |ui| {
            for p in printers {
                if ui.selectable_label(st.printer == *p, p).clicked() {
                    st.printer = p.clone();
                    ch = true;
                }
            }
        });
        if ui_kit::bordered_button(ui, "Refresh", 90.0).clicked() {
            refresh = true;
        }
    });
    if printers.is_empty() {
        ui.label(RichText::new("The system lists no printers (lpstat). Only the PDF file can be written.").color(pal::WEAK));
    }
    ui_kit::prop_row(ui, "Copies", |ui| {
        let mut c = st.copies.max(1);
        if ui.add(egui::DragValue::new(&mut c).range(1..=99)).changed() {
            st.copies = c;
            ch = true;
        }
    });
    (ch, refresh)
}

/// What the settings pane reports back: a text field changed, another edit, and a request to list the
/// printers again.
#[derive(Default)]
struct SettingsEdit {
    text: bool,
    other: bool,
    refresh: bool,
}

/// The settings of one output: the folder, then the sections of its kind (the pane scrolls). An option the
/// writer does not honour yet is drawn greyed with "not supported yet". `thumbs` are the pages of a PDF
/// output (its page selection); `printers` are the printers the system lists.
fn output_settings(ui: &mut egui::Ui, id: u64, i: usize, item: &mut OutputItem, c: &Choices, pdf: PdfLists, acts: &mut Vec<Action>) -> SettingsEdit {
    let (thumbs, printers) = (pdf.pages, pdf.printers);
    let mut e = SettingsEdit::default();
    ui.label(ui_kit::bold_text(format!("{} settings", item.kind.label())));
    if sect(ui, "Output") {
        e.text |= text_row(ui, "Folder", &mut item.folder, "folder");
    }
    let st: &mut OutputSettings = &mut item.settings;
    let units = [(false, "mm".to_string()), (true, "inch".to_string())];
    match &mut item.kind {
        OutputKind::Netlist { format } => {
            if sect(ui, "Format") {
                let formats = [
                    ("pcbcraft".to_string(), "PCBCraft JSON".to_string()),
                    ("csv".to_string(), "CSV".to_string()),
                    ("spice".to_string(), "SPICE".to_string()),
                ];
                e.other |= choice(ui, ("outjob_fmt", id, i), "Format", format, &formats);
                let ext = match format.as_str() {
                    "pcbcraft" => "json",
                    "csv" => "csv",
                    "spice" => "cir",
                    _ => "txt",
                };
                ui_kit::prop_row(ui, "Project", |ui| ui.label(&c.project));
                ui_kit::prop_row(ui, "File", |ui| ui.label(format!("{}-netlist.{ext}", c.project_stem)));
            }
        }
        OutputKind::Gerber => {
            let formats: Vec<(Option<(u8, u8)>, String)> = vec![
                (None, "4.6 (default)".into()),
                (Some((2, 5)), "2.5".into()),
                (Some((2, 6)), "2.6".into()),
                (Some((3, 5)), "3.5".into()),
                (Some((3, 6)), "3.6".into()),
                (Some((4, 5)), "4.5".into()),
            ];
            let zeros = [(None, "Leading (default)".to_string()), (Some(Zeros::Trailing), "Trailing".to_string())];
            if sect(ui, "Units and format") {
                e.other |= choice(ui, ("outjob_g_units", id, i), "Units", &mut st.inch, &units);
                e.other |= choice(ui, ("outjob_g_fmt", id, i), "Format (int.dec)", &mut st.format, &formats);
                e.other |= choice(ui, ("outjob_g_zeros", id, i), "Zeros omitted", &mut st.zeros, &zeros);
                not_supported(ui, "Mirror");
            }
            if sect(ui, "Layers") {
                e.other |= name_checks(ui, ("outjob_g_layers", id, i), &c.gerber_layers, &c.gerber_layers, &mut st.layers);
                let mut outline = vec![(String::new(), "Own file (Profile)".to_string())];
                outline.extend(c.gerber_layers.iter().map(|l| (l.clone(), l.clone())));
                e.other |= choice(ui, ("outjob_g_outline", id, i), "Board outline on", &mut st.outline_layer, &outline);
                not_supported(ui, "Board outline on every layer");
            }
            if sect(ui, "Attributes") {
                e.other |= flag_left_out(ui, "X2 attributes (file function, net and component attributes)", &mut st.no_x2);
                not_supported(ui, "Aperture attributes");
            }
        }
        OutputKind::Drill => {
            let decimals: Vec<(Option<(u8, u8)>, String)> = vec![
                (None, "3 (default)".into()),
                (Some((3, 2)), "2".into()),
                (Some((3, 4)), "4".into()),
                (Some((3, 5)), "5".into()),
                (Some((3, 6)), "6".into()),
            ];
            let zeros = [(None, "Trailing (default)".to_string()), (Some(Zeros::Leading), "Leading".to_string())];
            if sect(ui, "Units and format") {
                e.other |= choice(ui, ("outjob_d_units", id, i), "Units", &mut st.inch, &units);
                e.other |= choice(ui, ("outjob_d_dec", id, i), "Decimals", &mut st.format, &decimals);
                e.other |= choice(ui, ("outjob_d_zeros", id, i), "Zeros omitted", &mut st.zeros, &zeros);
            }
            if sect(ui, "Holes") {
                e.other |= flag(ui, "Plated and non-plated holes in one file", &mut st.merge_npth);
                not_supported(ui, "Slots drilled as holes");
                ui.label(RichText::new("Routed slots are written with G85.").color(pal::WEAK));
            }
            if sect(ui, "Drill map") {
                e.other |= flag_left_out(ui, "Drill table and drill drawing (hole map)", &mut st.no_drill_map);
            }
        }
        OutputKind::PickAndPlace => {
            let seps = [
                (",".to_string(), "CSV (comma)".to_string()),
                (";".to_string(), "CSV (semicolon)".to_string()),
                ("\t".to_string(), "TXT (tab)".to_string()),
            ];
            let cols: Vec<String> = PNP_COLUMNS.iter().map(|c| c.to_string()).collect();
            let sides = [
                (PnpSide::Both, "Both sides".to_string()),
                (PnpSide::Top, "Top".to_string()),
                (PnpSide::Bottom, "Bottom".to_string()),
            ];
            if sect(ui, "Units and format") {
                e.other |= choice(ui, ("outjob_p_units", id, i), "Units", &mut st.inch, &units);
                let mut sep = if st.separator.is_empty() { ",".to_string() } else { st.separator.clone() };
                if choice(ui, ("outjob_p_fmt", id, i), "Format", &mut sep, &seps) {
                    st.separator = if sep == "," { String::new() } else { sep };
                    e.other = true;
                }
                e.text |= text_row(ui, "Separator", &mut st.separator, "comma");
                not_supported(ui, "Reference point (pin 1)");
            }
            if sect(ui, "Columns") {
                e.other |= name_checks(ui, ("outjob_p_cols", id, i), &cols, &cols, &mut st.columns);
            }
            if sect(ui, "Sides") {
                e.other |= choice(ui, ("outjob_p_side", id, i), "Sides", &mut st.side, &sides);
            }
        }
        OutputKind::Bom => {
            if sect(ui, "Format") {
                ui_kit::prop_row(ui, "Format", |ui| ui.label("CSV"));
                not_supported(ui, "XLSX and HTML");
            }
            if sect(ui, "Columns") {
                ui.label(RichText::new("Columns, in this order").strong());
                e.other |= bom_columns(ui, id, i, &mut st.bom_columns);
            }
            if sect(ui, "Grouping") {
                e.other |= flag(ui, "One line per part (no grouping by value and footprint)", &mut st.ungrouped);
            }
        }
        OutputKind::SchematicPdf => {
            if sect(ui, "Pages") {
                if c.sheets.is_empty() {
                    ui.label(RichText::new("No schematic sheets in this project.").color(pal::WEAK));
                }
                e.other |= page_grid(ui, id, i, st, thumbs);
            }
            if sect(ui, "Print") {
                e.other |= print_options(ui, id, i, st);
            }
            if sect(ui, "Destination") {
                let (ch, rf) = destination(ui, id, i, st, printers);
                e.other |= ch;
                e.refresh |= rf;
            }
        }
        OutputKind::BoardPdf { layers } => {
            if sect(ui, "Layers") {
                e.other |= name_checks(ui, ("outjob_b_layers", id, i), &c.print_layers, &c.print_default, layers);
            }
            if sect(ui, "Pages") {
                e.other |= page_grid(ui, id, i, st, thumbs);
            }
            if sect(ui, "Print") {
                e.other |= print_options(ui, id, i, st);
            }
            if sect(ui, "Destination") {
                let (ch, rf) = destination(ui, id, i, st, printers);
                e.other |= ch;
                e.refresh |= rf;
            }
        }
        OutputKind::Svg { what } => {
            if sect(ui, "Source") {
                e.text |= text_row(ui, "Sheet or layer", what, "e.g. DemoBoard.SchDoc");
            }
        }
        OutputKind::Dxf { layers } => {
            if sect(ui, "Layers") {
                // The text is kept while typing (a comma and a space are not lost); the list follows it.
                let key = egui::Id::new(("outjob_layers", id, i));
                let mut buf = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| layers.join(", "));
                ui_kit::prop_row(ui, "Layers", |ui| {
                    if ui
                        .add(egui::TextEdit::singleline(&mut buf).desired_width(260.0).hint_text("empty = all layers"))
                        .changed()
                    {
                        *layers = parse_layers(&buf);
                        e.text = true;
                    }
                });
                ui.data_mut(|d| d.insert_temp(key, buf));
            }
        }
        OutputKind::Drawing { doc } => {
            if sect(ui, "Drawing") {
                let current = c
                    .drawings
                    .iter()
                    .find(|(d, _)| *d == *doc)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "(no drawing document)".into());
                ui_kit::prop_row(ui, "Drawing", |ui| {
                    crate::ui_kit::combo(ui, ("outjob_draw", id, i), current, crate::ui_kit::ComboW::Medium, |ui| {
                        for (d, name) in &c.drawings {
                            if ui.selectable_label(*doc == *d, name).clicked() {
                                *doc = *d;
                                e.other = true;
                            }
                        }
                    });
                    let has = c.drawings.iter().any(|(d, _)| *d == *doc);
                    if ui_kit::bordered_button_enabled(ui, has, "Edit...", 90.0).clicked() {
                        acts.push(Action::OpenDoc(*doc));
                    }
                    if ui_kit::bordered_button(ui, "New drawing", 120.0).clicked() {
                        acts.push(Action::NewDraftsman { doc: id, item: i });
                    }
                });
                if let Some((_, lines)) = c.summaries.iter().find(|(d, _)| *d == *doc) {
                    for l in lines {
                        ui.label(RichText::new(l).color(pal::WEAK));
                    }
                }
            }
            if sect(ui, "Pages") {
                ui.label(RichText::new("One page per sheet of the drawing; the drawing sets the paper and the scale.").color(pal::WEAK));
                not_supported(ui, "Page selection");
            }
            if sect(ui, "Destination") {
                let (ch, rf) = destination(ui, id, i, st, printers);
                e.other |= ch;
                e.refresh |= rf;
            }
        }
        OutputKind::Step => {
            if sect(ui, "Contents") {
                e.other |= flag_left_out(ui, "Include the components (footprint bodies)", &mut st.no_components);
                e.other |= flag_left_out(ui, "Include the drilled holes", &mut st.no_holes);
            }
            if sect(ui, "Units") {
                not_supported(ui, "Units (millimetres)");
            }
        }
        OutputKind::Idf => {
            if sect(ui, "Units") {
                let idf_units = [(false, "mm".to_string()), (true, "mil (thou)".to_string())];
                e.other |= choice(ui, ("outjob_idf_units", id, i), "Units", &mut st.inch, &idf_units);
            }
        }
        OutputKind::Odb | OutputKind::Ipc2581 | OutputKind::Ipc356 | OutputKind::TestPoints => {
            if sect(ui, "Options") {
                not_supported(ui, "Version and options");
            }
        }
    }
    e
}

/// Removes the selected items; the selection is cleared.
pub(super) fn remove_items(job: &mut OutputJob, sel: &mut Vec<usize>) {
    let mut i = 0;
    job.items.retain(|_| {
        let keep = !sel.contains(&i);
        i += 1;
        keep
    });
    sel.clear();
}

/// Puts a copy after each selected item; the copies become the selection.
pub(super) fn duplicate_items(job: &mut OutputJob, sel: &mut Vec<usize>) {
    let mut out = Vec::with_capacity(job.items.len() + sel.len());
    let mut copies = Vec::new();
    for (i, item) in job.items.iter().enumerate() {
        out.push(item.clone());
        if sel.contains(&i) {
            let mut copy = item.clone();
            copy.name = format!("{} copy", item.name);
            out.push(copy);
            copies.push(out.len() - 1);
        }
    }
    job.items = out;
    *sel = copies;
}

/// Moves the selected items one place up or down (an item at the edge, or next to another selected
/// item, stays). The selection follows the items.
pub(super) fn move_items(job: &mut OutputJob, sel: &mut [usize], down: bool) {
    let mut order = sel.to_vec();
    order.sort_unstable();
    if down {
        order.reverse();
    }
    let n = job.items.len();
    for i in order {
        let target = if down { i + 1 } else { i.wrapping_sub(1) };
        if target >= n || sel.contains(&target) {
            continue;
        }
        job.items.swap(i, target);
        for s in sel.iter_mut() {
            if *s == i {
                *s = target;
            }
        }
    }
}

fn push_undo(o: &mut OutJobUi, job: OutputJob) {
    o.undo.push(job);
    if o.undo.len() > UNDO_LIMIT {
        o.undo.remove(0);
    }
}

/// Ends a run of typing: its one undo step goes on the stack.
fn flush_typing(o: &mut OutJobUi) {
    if let Some(job) = o.typing.take() {
        push_undo(o, job);
    }
}

/// Name for a new output job document: "<base>.OutJob", counted up when the project has that name.
fn unique_outjob_name(project: &Project, name: &str) -> String {
    let trimmed = name.trim();
    let base = trimmed.strip_suffix(".OutJob").unwrap_or(trimmed).trim();
    let base = if base.is_empty() { "Outputs" } else { base };
    let mut candidate = format!("{base}.OutJob");
    let mut n = 2;
    while project.docs.iter().any(|d| d.name.eq_ignore_ascii_case(&candidate)) {
        candidate = format!("{base} {n}.OutJob");
        n += 1;
    }
    candidate
}

impl OutJobUi {
    /// (can undo, can redo) of the job's history.
    pub(super) fn history_flags(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }
}

impl WorkbenchApp {
    /// True when document `id` is an output job.
    pub(super) fn is_outjob_doc(&self, id: u64) -> bool {
        find_doc(&self.ws, id).is_some_and(|d| matches!(d.kind, DocKind::OutJob(_)))
    }

    /// The job of output job document `id` (None when it is not one).
    pub(super) fn outjob_of(&self, id: u64) -> Option<OutputJob> {
        match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::OutJob(j), .. }) => Some((**j).clone()),
            _ => None,
        }
    }

    /// Stores `after` as the job of document `id`; `before` is the job it replaces. A discrete edit is
    /// one undo step. A text edit joins the open typing run, whose one step is pushed when typing ends.
    pub(super) fn outjob_set(&mut self, id: u64, before: OutputJob, after: OutputJob, typing: bool) {
        if before == after {
            return;
        }
        self.state(id);
        let ds = self.states.get_mut(&id).unwrap();
        if typing {
            if ds.outjob.typing.is_none() {
                ds.outjob.typing = Some(before);
            }
        } else {
            flush_typing(&mut ds.outjob);
            push_undo(&mut ds.outjob, before);
        }
        ds.outjob.redo.clear();
        ds.modified = true;
        if let Some(Document {
            kind: DocKind::OutJob(job), ..
        }) = find_doc_mut(&mut self.ws, id)
        {
            **job = after;
        }
    }

    /// Runs `f` on the job of document `id`; a change is one undo step (`Err` changes nothing).
    pub(super) fn outjob_edit<R>(&mut self, id: u64, f: impl FnOnce(&mut OutputJob) -> Result<R, String>) -> Result<R, String> {
        let before = self.outjob_of(id).ok_or("Not an output job document")?;
        let mut after = before.clone();
        let r = f(&mut after)?;
        self.outjob_set(id, before, after, false);
        Ok(r)
    }

    /// Undo (or redo) of output job document `id`; false when there is nothing to undo.
    pub(super) fn outjob_undo(&mut self, id: u64, redo: bool) -> bool {
        self.state(id);
        let ds = self.states.get_mut(&id).unwrap();
        flush_typing(&mut ds.outjob);
        let Some(Document {
            kind: DocKind::OutJob(job), ..
        }) = find_doc_mut(&mut self.ws, id)
        else {
            return false;
        };
        let o = &mut ds.outjob;
        let (from, to) = if redo { (&mut o.redo, &mut o.undo) } else { (&mut o.undo, &mut o.redo) };
        let Some(prev) = from.pop() else {
            return false;
        };
        to.push(std::mem::replace(&mut **job, prev));
        o.sel.clear();
        ds.modified = true;
        true
    }

    /// Adds an output job document named `name` (made unique in the project) with `job`, and opens it.
    pub(super) fn add_outjob_doc(&mut self, pi: usize, name: &str, job: OutputJob) -> u64 {
        let name = unique_outjob_name(&self.ws.projects[pi], name);
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        self.ws.projects[pi].docs.push(Document {
            id,
            name,
            kind: DocKind::OutJob(Box::new(job)),
        });
        self.state(id).modified = true;
        self.expanded.insert(format!("p{pi}"));
        self.open_doc(id);
        id
    }

    /// The folder a saved project is kept in (`<group folder>/<Project>`), from the layout of the open file.
    /// None when the workspace has not been saved.
    pub(super) fn project_dir_on_disk(&self, pi: usize) -> Option<PathBuf> {
        let path = self.ws_path.as_deref()?;
        crate::project::files::plan_layout(&self.ws, path)
            .projects
            .into_iter()
            .find(|p| p.index == pi)
            .map(|p| p.dir)
    }

    /// The project's own folder: where it is saved, else its folder under the Document Path.
    pub(super) fn project_folder_of(&self, pi: usize) -> PathBuf {
        match self.project_dir_on_disk(pi) {
            Some(dir) => dir,
            None => super::locations::project_folder(&self.ws.projects[pi].folder, Path::new(&self.prefs.workspace_dir)),
        }
    }

    /// The folder outputs are written to: the "Generated" folder of the project's own folder (or of the
    /// Document Path when the project is not saved and has no folder), unless Project Options names another
    /// output folder.
    pub(super) fn outjob_folder(&self, pi: usize) -> PathBuf {
        let project = &self.ws.projects[pi];
        let base = self.project_folder_of(pi);
        project.options.options.output_dir(&super::locations::outputs_folder(&base))
    }

    /// Runs `job` for project `pi` and writes its files under `folder`.
    pub(super) fn run_outjob_in(&self, pi: usize, job: &OutputJob, folder: PathBuf) -> Result<RunReport, String> {
        let project = &self.ws.projects[pi];
        let (files, mut messages, prints) = job::run_with_prints(project, job, &self.lib);
        let written = job::write_files(&files, &folder)?;
        // The PDFs of the printer outputs go to their printers after the files are written.
        messages.extend(job::send_prints(&prints));
        Ok(RunReport {
            folder,
            written,
            files: files.iter().map(|f| f.name.clone()).collect(),
            messages,
        })
    }

    /// Runs the toolbar request for document `id`: the rows `only` (forced enabled), or every enabled row
    /// when `only` is empty.
    pub(super) fn run_outjob_action(&mut self, id: u64, only: Vec<usize>) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let Some(mut job) = self.outjob_of(id) else { return };
        if !only.is_empty() {
            let items: Vec<OutputItem> = only
                .iter()
                .filter_map(|&i| job.items.get(i).cloned())
                .map(|mut it| {
                    it.enabled = true;
                    it
                })
                .collect();
            job.items = items;
        }
        let folder = self.outjob_folder(pi);
        let r = self.run_outjob_in(pi, &job, folder);
        self.outjob_report(id, pi, r);
    }

    /// Shows a run in the messages panel and keeps it for the view ("Last run").
    pub(super) fn outjob_report(&mut self, id: u64, pi: usize, r: Result<RunReport, String>) {
        let pname = self.ws.projects[pi].name.clone();
        let (text, class, messages, files) = match r {
            Ok(rep) => (
                format!(
                    "{} file{} written to {}",
                    rep.written,
                    if rep.written == 1 { "" } else { "s" },
                    rep.folder.display()
                ),
                MsgClass::Info,
                rep.messages,
                rep.files,
            ),
            Err(e) => (format!("Output job not written: {e}"), MsgClass::Error, vec![e], vec![]),
        };
        self.add_message(class, &pname, "Output job", text.clone(), Some(id));
        self.status = text;
        self.state(id);
        if let Some(ds) = self.states.get_mut(&id) {
            ds.outjob.last_messages = messages;
            ds.outjob.last_files = files;
        }
        self.show_messages();
    }

    /// Adds a Draftsman output to output job `id`, linked to the project's first drawing (a new drawing
    /// is made when there is none).
    pub(super) fn add_draftsman_item(&mut self, id: u64) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let doc = self.draftsman_doc_for(pi);
        if let Err(e) = self.outjob_edit(id, |job| {
            job.items.push(new_item(OutputKind::Drawing { doc }, "Draftsman Drawing"));
            Ok(())
        }) {
            self.status = e;
        }
    }

    /// Links output `item` of job `id` to a new drawing document of the project.
    pub(super) fn new_draftsman_for_item(&mut self, id: u64, item: usize) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let doc = self.new_drawing_in(pi);
        if let Err(e) = self.outjob_edit(id, |job| {
            let it = job.items.get_mut(item).ok_or_else(|| "No such output".to_string())?;
            it.kind = OutputKind::Drawing { doc };
            Ok(())
        }) {
            self.status = e;
        }
    }

    /// The first drawing document of project `pi` (a new one when there is none).
    fn draftsman_doc_for(&mut self, pi: usize) -> u64 {
        match self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Drawing(_))).map(|d| d.id) {
            Some(id) => id,
            None => self.new_drawing_in(pi),
        }
    }

    /// A new drawing document in project `pi` (the default sheet of its first board). It is not opened.
    fn new_drawing_in(&mut self, pi: usize) -> u64 {
        let drawing = crate::output::drawing::default_drawing(&self.ws.projects[pi], 0);
        let name = self.unique_name("Drawing", "DrawDoc");
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        self.ws.projects[pi].docs.push(Document {
            id,
            name,
            kind: DocKind::Drawing(Box::new(drawing)),
        });
        self.state(id).modified = true;
        id
    }

    /// Draws document `id` in the central area; returns true when the document changed.
    pub(super) fn view_outjob(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let Some(pi) = project_of(&self.ws, id) else { return false };
        let Some(before) = self.outjob_of(id) else { return false };
        let project = &self.ws.projects[pi];
        let variants: Vec<String> = project.variants.iter().filter(|v| v.as_str() != NO_VARIATION).cloned().collect();
        // New outputs take the project's current variant.
        let current = project
            .variants
            .get(project.current_variant)
            .filter(|v| v.as_str() != NO_VARIATION)
            .cloned()
            .unwrap_or_default();
        let choices = Choices::of(project);
        let out_dir = self.outjob_folder(pi).display().to_string();
        let lib_item = store_ops::library_edit_of(&self.ws, &self.lib.dir, id).is_some();

        // The page thumbnails of the selected PDF output: drawn again only when the project changed.
        let sel_now: Vec<usize> = self.states.get(&id).map(|d| d.outjob.sel.clone()).unwrap_or_default();
        let mut thumbs_new: Option<(u64, Thumbs)> = None;
        let mut thumbs: Thumbs = Arc::new(vec![]);
        if let [i] = sel_now[..] {
            if let Some(item) = before
                .items
                .get(i)
                .filter(|it| matches!(it.kind, OutputKind::SchematicPdf | OutputKind::BoardPdf { .. }))
            {
                let key = thumbs_key(project, &item.kind);
                let cached = self.states.get(&id).and_then(|d| d.outjob.thumbs.clone());
                match cached {
                    Some((k, pages)) if k == key => thumbs = pages,
                    _ => {
                        let pages = Arc::new(job::pdf_pages(project, &item.kind));
                        thumbs = pages.clone();
                        thumbs_new = Some((key, pages));
                    }
                }
            }
        }
        let printers = self.state(id).outjob.printers.get_or_insert_with(print::printers).clone();

        let ds = self.state(id);
        if let Some(t) = thumbs_new {
            ds.outjob.thumbs = Some(t);
        }
        let mut sel = ds.outjob.sel.clone();
        let mut table_h = ds.outjob.table_h;
        let messages = ds.outjob.last_messages.clone();
        let files = ds.outjob.last_files.clone();
        let mut lib_dlg = ds.outjob.library.take();
        // A typing run ends once no text field has the keyboard: its undo step is pushed then.
        if !ui.ctx().wants_keyboard_input() {
            flush_typing(&mut ds.outjob);
        }

        let mut draft = before.clone();
        // `text`: a text field changed; `other`: any other edit (then the frame is one undo step).
        let mut text = false;
        let mut other = false;
        let mut run: Option<Vec<usize>> = None;
        let mut refresh_printers = false;

        // The Configuration header as in the other documents, then the job's output folder under it.
        if let Some(a) = library_bar::header(
            ui,
            "Output job: the outputs of this project and their settings",
            lib_item,
            library_bar::origin_text(&self.ws, id),
        ) {
            lib_dlg = Some(LibDialog {
                load: a == LibAction::Load,
                ..Default::default()
            });
        }
        ui.label(RichText::new(format!("Output folder: {out_dir}")).color(pal::WEAK));
        ui.horizontal(|ui| {
            ui.label("Name");
            text |= ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(240.0)).changed();
        });
        ui.horizontal(|ui| {
            let has_sel = !sel.is_empty();
            let add = ui_kit::fit_button(ui, "Add", &BAR);
            let add_id = ui.make_persistent_id(("outjob_add", id));
            if add.clicked() {
                ui.memory_mut(|m| m.toggle_popup(add_id));
            }
            egui::popup_below_widget(ui, add_id, &add, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                for (name, kind) in add_kinds() {
                    if ui.button(&name).clicked() {
                        let mut item = new_item(kind, &name);
                        item.variant = current.clone();
                        draft.items.push(item);
                        sel = vec![draft.items.len() - 1];
                        other = true;
                    }
                }
                if ui.button("Draftsman Drawing").clicked() {
                    acts.push(Action::AddDraftsman { doc: id });
                }
            });
            if ui_kit::fit_button_enabled(ui, has_sel, "Remove", &BAR).clicked() {
                remove_items(&mut draft, &mut sel);
                other = true;
            }
            if ui_kit::fit_button_enabled(ui, has_sel, "Duplicate", &BAR).clicked() {
                duplicate_items(&mut draft, &mut sel);
                other = true;
            }
            if ui_kit::fit_button_enabled(ui, has_sel, "Up", &BAR).clicked() {
                move_items(&mut draft, &mut sel, false);
                other = true;
            }
            if ui_kit::fit_button_enabled(ui, has_sel, "Down", &BAR).clicked() {
                move_items(&mut draft, &mut sel, true);
                other = true;
            }
            if ui_kit::fit_button_enabled(ui, has_sel, "Run selected", &BAR).clicked() {
                run = Some(sel.clone());
            }
            if ui_kit::fit_button(ui, "Run all enabled", &BAR).clicked() {
                run = Some(vec![]);
            }
        });

        // One table: a header row per section (with its Zip checkbox), then the outputs of the section.
        let mut rows = Vec::new();
        for cat in CATEGORIES {
            let items: Vec<usize> = (0..draft.items.len()).filter(|&i| draft.items[i].kind.category() == cat).collect();
            if items.is_empty() {
                continue;
            }
            rows.push(Row::Section(cat));
            rows.extend(items.into_iter().map(Row::Item));
        }
        // On is fixed; Type and Variant start at the width of their texts; Name takes the rest.
        let tid = format!("outjob_table_{id}");
        let defs = [
            ColumnDef::new("on", "On", true, 44.0).locked(),
            ColumnDef::new("type", "Type", true, 170.0).locked(),
            ColumnDef::new("variant", "Variant", true, 130.0),
            ColumnDef::new("name", "Name", true, 240.0),
        ];
        // The arrangement is shared by every one of these tables (one saved entry).
        let mut saved = SavedColumns::load(ui.ctx(), "outjob_table", &defs);
        let ids = saved.set.visible_ids(&defs);
        let mut sel_row = sel.first().and_then(|&i| rows.iter().position(|r| matches!(r, Row::Item(k) if *k == i)));
        if draft.items.is_empty() {
            ui.label(RichText::new("No outputs. Add one with Add.").color(pal::WEAK));
        }
        // The table gets the height its rows need (up to 45 % of the view), or the height the splitter gave it.
        let avail = ui.available_height();
        let avail = if avail.is_finite() && avail < 5000.0 { avail } else { 800.0 };
        let rows_h = (rows.len() + 1) as f32 * crate::ui_kit::table::TABLE_ROW_H + 6.0;
        let clamp_h = |h: f32| h.clamp(72.0, (avail - 140.0).max(72.0));
        let table_h_now = clamp_h(table_h.unwrap_or(rows_h.min(0.45 * avail)));
        Table::new(&tid, &[]).columns(&mut saved.set, &defs).height(table_h_now).show(
            ui,
            rows.len(),
            &mut sel_row,
            &mut |ui, n, col, rect, _on| match rows[n] {
                // The section name, then its Zip box right after it.
                Row::Section(cat) => {
                    if ids[col].as_str() == "type" {
                        let mut cu = cell_ui(ui, rect);
                        cu.label(ui_kit::bold_text(cat));
                        let mut zip = draft.zip_sections.iter().any(|s| s.as_str() == cat);
                        if cu.checkbox(&mut zip, "Zip").changed() {
                            set_zip(&mut draft.zip_sections, cat, zip);
                            other = true;
                        }
                    }
                }
                Row::Item(i) => {
                    let item = &mut draft.items[i];
                    match ids[col].as_str() {
                        "on" => {
                            let mut cu = cell_ui(ui, rect);
                            if cu.checkbox(&mut item.enabled, "").changed() {
                                other = true;
                            }
                        }
                        "type" => cell_text(ui, rect, &item.kind.label(), pal::TEXT),
                        "variant" => {
                            let mut cu = cell_ui(ui, rect);
                            let shown = if item.variant.is_empty() {
                                NO_VARIATION.to_string()
                            } else {
                                item.variant.clone()
                            };
                            cell_combo(&mut cu, ("outjob_var", id, i), shown, |ui| {
                                if ui.selectable_label(item.variant.is_empty(), NO_VARIATION).clicked() {
                                    item.variant.clear();
                                    other = true;
                                }
                                for v in &variants {
                                    if ui.selectable_label(item.variant == *v, v).clicked() {
                                        item.variant = v.clone();
                                        other = true;
                                    }
                                }
                            });
                        }
                        _ => {
                            let mut cu = cell_ui(ui, rect);
                            let w = cu.available_width();
                            if cu.add(egui::TextEdit::singleline(&mut item.name).desired_width(w)).changed() {
                                text = true;
                            }
                        }
                    }
                }
            },
            &mut |_, _| {},
        );
        saved.end(ui);
        // A click on a section header keeps the selected output.
        match sel_row.map(|r| rows[r]) {
            Some(Row::Item(i)) => sel = vec![i],
            Some(Row::Section(_)) => {}
            None => sel.clear(),
        }

        // The splitter between the table and the settings pane: drag to give the table more or less height.
        let (handle, handle_resp) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::drag());
        ui.painter()
            .hline(handle.x_range(), handle.center().y, Stroke::new(1.0_f32, Color32::from_gray(0x55)));
        if handle_resp.hovered() || handle_resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        if handle_resp.dragged() {
            table_h = Some(clamp_h(table_h_now + handle_resp.drag_delta().y));
        }

        // The settings pane takes the rest of the view and scrolls; the last run is at its end.
        let rest = ui.available_height();
        let rest = if rest.is_finite() { rest.max(120.0) } else { 400.0 };
        egui::ScrollArea::vertical()
            .id_salt(("outjob_settings", id))
            .max_height(rest)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if sel.len() == 1 {
                    let i = sel[0];
                    if let Some(item) = draft.items.get_mut(i) {
                        let e = output_settings(
                            ui,
                            id,
                            i,
                            item,
                            &choices,
                            PdfLists {
                                pages: &thumbs,
                                printers: &printers,
                            },
                            acts,
                        );
                        text |= e.text;
                        other |= e.other;
                        if e.refresh {
                            refresh_printers = true;
                        }
                    }
                }
                ui.separator();
                ui.label(ui_kit::bold_text("Last run"));
                if messages.is_empty() {
                    ui.label(RichText::new("Not run yet").color(pal::WEAK));
                }
                for m in &messages {
                    ui.label(m);
                }
                for f in &files {
                    ui.label(RichText::new(f).monospace());
                }
            });

        let dir = self.lib.dir.clone();
        let lib_result = library_bar::dialog(ui.ctx(), &mut lib_dlg, StoreKind::Outputs, &dir, "output job");
        // Store the rows selection, then the edit (the state borrow ends before `self` is used again).
        let ds = self.states.get_mut(&id).unwrap();
        ds.outjob.sel = sel;
        ds.outjob.table_h = table_h;
        ds.outjob.library = lib_dlg;
        if refresh_printers {
            ds.outjob.printers = None;
        }
        let changed = draft != before;
        if let Some(rows) = run {
            acts.push(Action::RunOutJob { doc: id, only: rows });
        }
        if changed {
            self.outjob_set(id, before, draft, text && !other);
        }
        if let Some(res) = lib_result {
            self.outjob_library(id, res);
        }
        changed
    }

    /// Carries out a confirmed Save/Load of the Configuration bar. Saving writes the job (its outputs and
    /// their settings) as an item of the general library, kind Outputs; loading replaces the outputs and the
    /// zip sections of the document in one undo step (the job's name stays).
    fn outjob_library(&mut self, id: u64, res: LibResult) {
        match res {
            LibResult::Save { name, description } => {
                let Some(job) = self.outjob_of(id) else { return };
                let dir = self.lib.dir.clone();
                let saved = serde_json::to_value(&job).map_err(|e| e.to_string()).and_then(|data| {
                    store::save_item(
                        &dir,
                        StoreKind::Outputs,
                        StoreItem {
                            name: name.clone(),
                            description,
                            folder: String::new(),
                            data,
                        },
                    )
                });
                self.status = match saved {
                    Ok(()) => format!("Saved the output job as '{name}' to the library"),
                    Err(e) => e,
                };
            }
            LibResult::Load(item) => {
                let loaded: OutputJob = match serde_json::from_value(item.data) {
                    Ok(j) => j,
                    Err(e) => {
                        self.status = format!("'{}' is not an output job: {e}", item.name);
                        return;
                    }
                };
                let name = item.name.clone();
                match self.outjob_edit(id, move |job| {
                    job.items = loaded.items;
                    job.zip_sections = loaded.zip_sections;
                    Ok(())
                }) {
                    Ok(()) => self.status = format!("Loaded the output job '{name}' from the library"),
                    Err(e) => self.status = e,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, kind: OutputKind) -> OutputItem {
        new_item(kind, name)
    }

    fn job3() -> OutputJob {
        OutputJob {
            name: "j".into(),
            items: vec![item("a", OutputKind::Gerber), item("b", OutputKind::Bom), item("c", OutputKind::Step)],
            zip_sections: vec![],
        }
    }

    fn names(job: &OutputJob) -> Vec<&str> {
        job.items.iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn every_kind_has_a_category_in_the_list() {
        for kind in [
            OutputKind::Gerber,
            OutputKind::Drill,
            OutputKind::PickAndPlace,
            OutputKind::Bom,
            OutputKind::SchematicPdf,
            OutputKind::BoardPdf { layers: vec![] },
            OutputKind::Svg { what: String::new() },
            OutputKind::Drawing { doc: 1 },
            OutputKind::Netlist { format: "csv".into() },
            OutputKind::Step,
        ] {
            assert!(CATEGORIES.contains(&kind.category()));
        }
    }

    #[test]
    fn remove_and_duplicate_keep_the_selection_on_the_copies() {
        let mut job = job3();
        let mut sel = vec![1];
        remove_items(&mut job, &mut sel);
        assert_eq!(names(&job), ["a", "c"]);
        assert!(sel.is_empty());

        let mut job = job3();
        let mut sel = vec![0, 2];
        duplicate_items(&mut job, &mut sel);
        assert_eq!(names(&job), ["a", "a copy", "b", "c", "c copy"]);
        assert_eq!(sel, vec![1, 4]);
    }

    #[test]
    fn move_swaps_with_the_neighbour_and_stops_at_the_edges() {
        let mut job = job3();
        let mut sel = vec![1];
        move_items(&mut job, &mut sel, false);
        assert_eq!(names(&job), ["b", "a", "c"]);
        assert_eq!(sel, vec![0]);
        move_items(&mut job, &mut sel, false);
        assert_eq!(names(&job), ["b", "a", "c"], "the top item stays");
        move_items(&mut job, &mut sel, true);
        assert_eq!(names(&job), ["a", "b", "c"]);
        assert_eq!(sel, vec![1]);

        let mut job = job3();
        let mut sel = vec![0, 1];
        move_items(&mut job, &mut sel, true);
        assert_eq!(names(&job), ["c", "a", "b"]);
        assert_eq!(sel, vec![1, 2]);
    }

    #[test]
    fn unique_names_count_up() {
        let mut p = Project::new("P.PrjPcb".into());
        assert_eq!(unique_outjob_name(&p, "P.OutJob"), "P.OutJob");
        p.docs.push(Document {
            id: 1,
            name: "P.OutJob".into(),
            kind: DocKind::Variants,
        });
        assert_eq!(unique_outjob_name(&p, "P.OutJob"), "P 2.OutJob");
        assert_eq!(unique_outjob_name(&p, "  "), "Outputs.OutJob");
    }

    #[test]
    fn a_drawing_summary_lists_its_sheets() {
        let mut p = Project::new("P.PrjPcb".into());
        p.docs.push(Document {
            id: 1,
            name: "P.DrawDoc".into(),
            kind: DocKind::Drawing(Box::new(crate::output::drawing::empty_drawing())),
        });
        let lines = draftsman_summary(&p, 1);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("Sheet 1: A3 landscape, 0 views"), "{lines:?}");
        assert_eq!(draftsman_summary(&p, 9), vec!["No drawing document chosen.".to_string()]);
    }

    #[test]
    fn zip_sections_switch_on_and_off() {
        let mut z = vec!["Assembly".to_string()];
        set_zip(&mut z, "Fabrication", true);
        set_zip(&mut z, "Assembly", false);
        assert_eq!(z, vec!["Fabrication".to_string()]);
        set_zip(&mut z, "Fabrication", true);
        assert_eq!(z.len(), 1, "no duplicates");
    }

    #[test]
    fn the_draftsman_output_links_a_drawing_and_prints_it() {
        let mut app = WorkbenchApp::new_headless();
        app.ws = crate::model::demo_workspace();
        let pi = app.ws.projects.iter().position(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        let job_id = app.add_outjob_doc(pi, "Test.OutJob", OutputJob::default());
        app.add_draftsman_item(job_id);
        let job = app.outjob_of(job_id).unwrap();
        let OutputKind::Drawing { doc } = job.items[0].kind else {
            panic!("a drawing output")
        };
        assert!(matches!(
            app.ws.projects[pi].docs.iter().find(|d| d.id == doc).map(|d| &d.kind),
            Some(DocKind::Drawing(_))
        ));
        let (files, messages) = crate::output::job::run(&app.ws.projects[pi], &job, &app.lib);
        assert_eq!(files.len(), 1, "{messages:?}");
        assert!(files[0].bytes.starts_with(b"%PDF"));
        app.new_draftsman_for_item(job_id, 0);
        let job = app.outjob_of(job_id).unwrap();
        let OutputKind::Drawing { doc: fresh } = job.items[0].kind else {
            panic!("a drawing output")
        };
        assert_ne!(fresh, doc, "a new drawing document");
    }
}

#[cfg(test)]
mod choice_tests {
    use super::*;

    #[test]
    fn the_choices_list_the_board_layers_and_the_sheets() {
        let p = crate::model::demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.name == "DemoBoard.PrjPcb")
            .unwrap();
        let c = Choices::of(&p);
        assert!(c.gerber_layers.iter().any(|n| n == "Top Layer"), "{:?}", c.gerber_layers);
        assert!(c.print_default.iter().all(|n| c.print_layers.contains(n)), "the default layers are offered");
        assert!(!c.sheets.is_empty(), "the demo has schematic sheets");
        assert_eq!(
            c.gerber_layers.len(),
            crate::output::gerber::candidate_layers(
                p.docs
                    .iter()
                    .find_map(|d| match &d.kind {
                        DocKind::Pcb(b) => Some(&**b),
                        _ => None,
                    })
                    .unwrap()
            )
            .len()
        );
    }
}
