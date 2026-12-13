//! Draftsman-style drawings: a drawing document (`model::Drawing`) rendered to vector
//! primitives on its sheets. Each sheet has a border with zones, a title block, and views: the
//! board assembly (top or bottom), the fabrication view with drill symbols and overall dimensions,
//! the drill table, the layer stack with its impedance profiles, a bill of materials, a notes block,
//! an isometric wireframe and a stack cross-section. Annotations (text, lines, dimensions, callouts)
//! sit on the sheet. Sheet coordinates are millimetres, y down, origin top-left, as `plot::Page`.
//!
//! A view's `at` is the centre of its content and `scale` the sheet millimetres per board
//! millimetre (board views and the isometric). Dimension text is the length on the board, not the
//! length on the sheet.

use crate::board::impedance;
use crate::model::*;
use crate::output::bom;
use crate::output::drill_doc;
use crate::output::pdf;
use crate::output::plot::{self, label, Page, Prim, Rgb, BOTTOM, CENTER_H, LEFT, MIDDLE, TOP};
use crate::output::svg;
use crate::units::{Nm, Pt};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const INK: Rgb = [0, 0, 0];
const SOFT: Rgb = [0x78, 0x78, 0x78];
const PAD: Rgb = [0xb0, 0x7d, 0x3a];
const HEAD_FILL: Rgb = [0xe2, 0xe2, 0xe2];

/// Distance of the outer frame line and of the inner border from the sheet edge (mm).
const MARGIN_OUT: f64 = 5.0;
const MARGIN_IN: f64 = 10.0;
/// Title block: width, height and height of one field cell (mm).
const TB_W: f64 = 170.0;
const TB_CELL_H: f64 = 11.0;
const TB_ROWS: usize = 4;
/// Text sizes on paper (mm, em).
const TABLE_TEXT: f64 = 2.5;
const TITLE_TEXT: f64 = 3.5;
const DESIGNATOR_TEXT: f64 = 1.5;
const NOTE_TEXT: f64 = 2.5;
const NOTE_WRAP: f64 = 90.0;
const ANN_TEXT: f64 = 2.5;
/// Cell padding of tables (mm) and the gap between stacked tables.
const TABLE_PAD: f64 = 1.2;
const TABLE_GAP: f64 = 4.0;
/// Room the overall dimensions of the fabrication view need around the board (mm).
const FAB_DIM_ROOM: f64 = 9.0;

/// Sheet names of the zone labels: columns 1..6 across, rows A..D down.
const ZONE_COLS: usize = 6;
const ZONE_ROWS: usize = 4;

// ---------------------------------------------------------------- lookups

fn stem(name: &str) -> String {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name).to_string()
}

/// Where a drawing finds its documents: the project always, the workspace when given (the
/// boards and stack-up documents of other projects, for MCP and the view).
#[derive(Clone, Copy)]
struct Env<'a> {
    ws: Option<&'a Workspace>,
    project: &'a Project,
}

impl<'a> Env<'a> {
    fn doc(&self, id: u64) -> Option<&'a Document> {
        self.project.docs.iter().find(|d| d.id == id).or_else(|| {
            let ws = self.ws?;
            ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.id == id)
        })
    }

    /// The board of a view: document `id`, or the project's first board when `id` is 0.
    fn board(&self, id: u64) -> Option<(&'a Pcb, String)> {
        if id != 0 {
            let d = self.doc(id)?;
            return match &d.kind {
                DocKind::Pcb(p) => Some((&**p, stem(&d.name))),
                _ => None,
            };
        }
        self.project.docs.iter().find_map(|d| match &d.kind {
            DocKind::Pcb(p) => Some((&**p, stem(&d.name))),
            _ => None,
        })
    }

    /// The stack-up of a board: its linked stack-up document, else its own stack.
    fn stack_of(&self, pcb: &Pcb) -> Stackup {
        if let Some(id) = pcb.stackup_doc {
            if let Some(d) = self.doc(id) {
                if let DocKind::Stackup(s) = &d.kind {
                    return (**s).clone();
                }
            }
        }
        pcb.stackup.clone()
    }
}

// ---------------------------------------------------------------- geometry helpers

fn mm(p: Pt) -> [f64; 2] {
    [p[0].mm64(), p[1].mm64()]
}

fn pt_of(p: [f64; 2]) -> Pt {
    [Nm::from_mm(p[0]), Nm::from_mm(p[1])]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Lower-left and upper-right corners of a set of points (zero box when empty).
fn bbox(pts: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    if pts.is_empty() {
        return ([0.0; 2], [0.0; 2]);
    }
    let mut lo = pts[0];
    let mut hi = pts[0];
    for p in pts {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    (lo, hi)
}

/// Outline of the board in board millimetres.
fn board_poly(pcb: &Pcb) -> Vec<[f64; 2]> {
    pcb.board_polygon().iter().map(|p| mm(*p)).collect()
}

/// Board point → sheet point: the board's centre lands on `at`, `s` sheet mm per board mm, and
/// `mirror` flips x (the bottom view).
#[derive(Clone, Copy, Debug)]
struct Map {
    c: [f64; 2],
    s: f64,
    at: [f64; 2],
    mirror: bool,
}

impl Map {
    fn p(&self, q: [f64; 2]) -> [f64; 2] {
        let k = if self.mirror { -1.0 } else { 1.0 };
        [self.at[0] + (q[0] - self.c[0]) * self.s * k, self.at[1] + (q[1] - self.c[1]) * self.s]
    }
}

fn board_map(pcb: &Pcb, s: f64, at: [f64; 2], mirror: bool) -> Map {
    let (lo, hi) = bbox(&board_poly(pcb));
    Map {
        c: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
        s,
        at,
        mirror,
    }
}

/// Footprint point (footprint millimetres) → board millimetres, as the board plot places it.
fn fp_pt(f: &Footprint, v: [f64; 2]) -> [f64; 2] {
    let v = if f.bottom { [-v[0], v[1]] } else { v };
    let r = plot::rot_pt(v, f.rot_deg as f64);
    [f.pos[0].mm64() + r[0], f.pos[1].mm64() + r[1]]
}

/// Courtyard corners of a definition, in footprint millimetres.
fn courtyard(def: &FootprintDef) -> [[f64; 2]; 4] {
    let (a, b) = (mm(def.courtyard[0]), mm(def.courtyard[1]));
    [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
}

/// Arc points (millimetres) from `start` to `end` degrees, about 3 degrees apart.
fn arc_pts(c: [f64; 2], r: f64, start: f64, end: f64) -> Vec<[f64; 2]> {
    let s = start.rem_euclid(360.0);
    let mut d = (end - start).rem_euclid(360.0);
    if d < 1e-3 {
        d = 360.0;
    }
    let steps = ((d / 3.0).ceil() as usize).clamp(2, 360);
    (0..=steps)
        .map(|k| {
            let a = (s + d * k as f64 / steps as f64).to_radians();
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

// ---------------------------------------------------------------- primitive helpers

fn seg(out: &mut Vec<Prim>, a: [f64; 2], b: [f64; 2], width: f64, color: Rgb) {
    out.push(Prim::Line { a, b, width, color });
}

fn path(out: &mut Vec<Prim>, pts: &[[f64; 2]], width: f64, color: Rgb, closed: bool) {
    if pts.len() >= 2 {
        out.push(Prim::Polyline {
            pts: pts.to_vec(),
            width,
            color,
            closed,
        });
    }
}

fn fill(out: &mut Vec<Prim>, pts: &[[f64; 2]], color: Rgb) {
    if pts.len() >= 3 {
        out.push(Prim::Polygon { pts: pts.to_vec(), color });
    }
}

fn rect(out: &mut Vec<Prim>, min: [f64; 2], max: [f64; 2], width: f64) {
    path(out, &[min, [max[0], min[1]], max, [min[0], max[1]]], width, INK, true);
}

fn text(out: &mut Vec<Prim>, at: [f64; 2], s: &str, size: f64, ha: u8, va: u8, color: Rgb) {
    label(out, at, s, size, ha, va, 0.0, color);
}

fn text_w(s: &str, size: f64) -> f64 {
    svg::text_width_mm(s, size)
}

/// Linear dimension between sheet points `p1` and `p2`: the dimension line sits at `off` from the
/// measured segment (both extension lines run from the points to it), arrows at both ends, and the
/// text reads along the line on its offset side.
fn dimension(out: &mut Vec<Prim>, p1: [f64; 2], p2: [f64; 2], off: [f64; 2], value: &str) {
    let a = [p1[0] + off[0], p1[1] + off[1]];
    let b = [p2[0] + off[0], p2[1] + off[1]];
    seg(out, p1, a, 0.12, INK);
    seg(out, p2, b, 0.12, INK);
    seg(out, a, b, 0.12, INK);
    let len = dist(a, b);
    if len < 1e-9 {
        return;
    }
    let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let n = [-u[1], u[0]];
    let (arrow, half) = (1.6, 0.5);
    for (tip, dir) in [(a, u), (b, [-u[0], -u[1]])] {
        let base = [tip[0] + dir[0] * arrow, tip[1] + dir[1] * arrow];
        fill(
            out,
            &[
                tip,
                [base[0] + n[0] * half, base[1] + n[1] * half],
                [base[0] - n[0] * half, base[1] - n[1] * half],
            ],
            INK,
        );
    }
    // Text reads left to right: flip the direction when it points left.
    let r = if u[0] < 0.0 { [-u[0], -u[1]] } else { u };
    let angle = r[1].atan2(r[0]).to_degrees();
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let at = [mid[0] + n[0] * ANN_TEXT * 0.8, mid[1] + n[1] * ANN_TEXT * 0.8];
    label(out, at, value, ANN_TEXT, CENTER_H, MIDDLE, angle, INK);
}

/// Text of a length measured on the board (2 decimals, mm).
pub fn dimension_text(len_mm: f64) -> String {
    format!("{len_mm:.2} mm")
}

/// Hole symbol of a drill table row, centred at `c` with radius `r` (mm).
fn hole_symbol(out: &mut Vec<Prim>, c: [f64; 2], r: f64, symbol: &str) {
    match symbol {
        "cross" => {
            seg(out, [c[0] - r, c[1]], [c[0] + r, c[1]], 0.1, INK);
            seg(out, [c[0], c[1] - r], [c[0], c[1] + r], 0.1, INK);
        }
        "square" => {
            let k = r * 0.8;
            path(
                out,
                &[[c[0] - k, c[1] - k], [c[0] + k, c[1] - k], [c[0] + k, c[1] + k], [c[0] - k, c[1] + k]],
                0.1,
                INK,
                true,
            );
        }
        "x" => {
            let k = r * 0.75;
            seg(out, [c[0] - k, c[1] - k], [c[0] + k, c[1] + k], 0.1, INK);
            seg(out, [c[0] - k, c[1] + k], [c[0] + k, c[1] - k], 0.1, INK);
        }
        _ => out.push(Prim::Circle {
            c,
            r,
            width: 0.1,
            color: INK,
            filled: false,
        }),
    }
}

// ---------------------------------------------------------------- tables

/// Column widths, row height, total width and height of a table (mm).
fn table_size(head: &[&str], rows: &[Vec<String>]) -> (Vec<f64>, f64, f64, f64) {
    let mut widths: Vec<f64> = head.iter().map(|h| text_w(h, TABLE_TEXT)).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate().take(widths.len()) {
            widths[i] = widths[i].max(text_w(c, TABLE_TEXT));
        }
    }
    let widths: Vec<f64> = widths.iter().map(|w| w + 2.0 * TABLE_PAD).collect();
    let row_h = TABLE_TEXT * 1.8;
    let total_w = widths.iter().sum();
    let total_h = row_h * (rows.len() + 1) as f64;
    (widths, row_h, total_w, total_h)
}

/// Draws a table with its top-left corner at `tl`; returns its size.
fn table(out: &mut Vec<Prim>, tl: [f64; 2], head: &[&str], rows: &[Vec<String>]) -> [f64; 2] {
    let (widths, row_h, w, h) = table_size(head, rows);
    fill(out, &[tl, [tl[0] + w, tl[1]], [tl[0] + w, tl[1] + row_h], [tl[0], tl[1] + row_h]], HEAD_FILL);
    for i in 0..=rows.len() + 1 {
        let y = tl[1] + i as f64 * row_h;
        seg(out, [tl[0], y], [tl[0] + w, y], 0.15, INK);
    }
    let mut x = tl[0];
    for wd in &widths {
        seg(out, [x, tl[1]], [x, tl[1] + h], 0.15, INK);
        x += wd;
    }
    seg(out, [x, tl[1]], [x, tl[1] + h], 0.15, INK);
    let cells = std::iter::once(head.iter().map(|s| s.to_string()).collect::<Vec<_>>()).chain(rows.iter().cloned());
    for (ri, row) in cells.enumerate() {
        let y = tl[1] + (ri as f64 + 0.5) * row_h;
        let mut x = tl[0];
        for (ci, wd) in widths.iter().enumerate() {
            if let Some(c) = row.get(ci) {
                text(out, [x + TABLE_PAD, y], c, TABLE_TEXT, LEFT, MIDDLE, INK);
            }
            x += wd;
        }
    }
    [w, h]
}

fn stack_table_rows(stack: &Stackup) -> Vec<Vec<String>> {
    stack
        .layers
        .iter()
        .map(|l| {
            vec![
                l.name.clone(),
                l.kind.label().to_string(),
                l.material.clone(),
                if l.thickness.0 > 0 {
                    format!("{:.3}", l.thickness.mm64())
                } else {
                    "-".into()
                },
                if l.dk > 0.0 { format!("{:.2}", l.dk) } else { "-".into() },
                if l.df > 0.0 { format!("{:.4}", l.df) } else { "-".into() },
            ]
        })
        .collect()
}

fn impedance_rows(stack: &Stackup) -> Vec<Vec<String>> {
    let mut rows = vec![];
    for p in &stack.impedance {
        let kind = match p.kind {
            ImpedanceKind::Single => "SE",
            ImpedanceKind::Differential => "Diff",
            ImpedanceKind::CoplanarSingle => "CPW SE",
            ImpedanceKind::CoplanarDifferential => "CPW Diff",
        };
        for (layer, result, width) in impedance::profile_table(stack, p) {
            let z = result.map(|r| match r.zdiff {
                Some(zd) if matches!(p.kind, ImpedanceKind::Differential | ImpedanceKind::CoplanarDifferential) => format!("{zd:.1}"),
                _ => format!("{:.1}", r.z0),
            });
            rows.push(vec![
                p.name.clone(),
                format!("{:.0} ohm {kind}", p.target_ohm),
                layer.name(),
                width.map(|w| format!("{:.3}", w.mm64())).unwrap_or_else(|| "-".into()),
                z.unwrap_or_else(|| "-".into()),
            ]);
        }
    }
    rows
}

const IMPEDANCE_HEAD: [&str; 5] = ["Profile", "Target", "Layer", "Width (mm)", "Z (ohm)"];
const STACK_HEAD: [&str; 6] = ["Layer", "Type", "Material", "Thickness (mm)", "Dk", "Df"];

// ---------------------------------------------------------------- views

/// Title of a view: its own title, else the name of its kind (with the scale for drawn views).
pub fn view_title(v: &DrawView) -> String {
    title_with(v, None)
}

/// As `view_title`; `letter` names a detail ("Detail A") when given.
fn title_with(v: &DrawView, letter: Option<char>) -> String {
    if !v.title.trim().is_empty() {
        return v.title.clone();
    }
    if let DrawViewKind::Detail { scale, .. } = &v.kind {
        let name = match letter {
            Some(c) => format!("Detail {c}"),
            None => "Detail".to_string(),
        };
        return format!("{name}  (scale {})", scale_text(*scale as f64));
    }
    let (name, scaled) = match &v.kind {
        DrawViewKind::Assembly { bottom: false } => ("Assembly - Top", true),
        DrawViewKind::Assembly { bottom: true } => ("Assembly - Bottom", true),
        DrawViewKind::Fabrication => ("Fabrication", true),
        DrawViewKind::DrillTable => ("Drill Table", false),
        DrawViewKind::LayerStack => ("Layer Stack", false),
        DrawViewKind::BomTable { .. } => ("Bill of Materials", false),
        DrawViewKind::Isometric => ("Isometric", true),
        DrawViewKind::Section { .. } => ("Section", true),
        DrawViewKind::Notes { .. } => ("Notes", false),
        DrawViewKind::BomBalloons { .. } => ("Balloons", false),
        DrawViewKind::Detail { .. } => ("Detail", false),
    };
    if scaled {
        format!("{name}  (scale {})", scale_text(v.scale as f64))
    } else {
        name.to_string()
    }
}

/// Letter of the detail view `me` among the detail views of its sheet (A, B, ...).
fn detail_letter(views: &[DrawView], me: usize) -> char {
    let n = views.iter().take(me).filter(|v| matches!(v.kind, DrawViewKind::Detail { .. })).count();
    (b'A' + (n % 26) as u8) as char
}

/// Title of view `i` of a sheet (detail letters included).
fn title_of(views: &[DrawView], i: usize) -> String {
    let letter = matches!(views[i].kind, DrawViewKind::Detail { .. }).then(|| detail_letter(views, i));
    title_with(&views[i], letter)
}

/// "1:2.00" for a reduction, "2.00:1" for an enlargement.
pub fn scale_text(s: f64) -> String {
    if s >= 1.0 {
        format!("{s:.2}:1")
    } else {
        format!("1:{:.2}", 1.0 / s.max(1e-6))
    }
}

/// Scale that fits a board of `pcb` into `w` x `h` millimetres on the sheet (at most 5:1).
pub fn fit_scale(pcb: &Pcb, w: f64, h: f64) -> f64 {
    let (lo, hi) = bbox(&board_poly(pcb));
    let (bw, bh) = ((hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0));
    (w / bw).min(h / bh).clamp(0.05, 5.0)
}

/// Places a view with its content centred on `at`. `views` and `me` are the views of its sheet and
/// its index there (balloons and details read their source view). Returns the primitives and the half
/// size of the content (mm); the view title is not included.
fn place_view(env: &Env, v: &DrawView, at: [f64; 2], views: &[DrawView], me: usize) -> (Vec<Prim>, [f64; 2]) {
    let mut out = vec![];
    let s = (v.scale as f64).max(0.01);
    let half = match &v.kind {
        DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication | DrawViewKind::Isometric => match env.board(v.board) {
            None => {
                text(&mut out, at, "No board in this project", 3.0, CENTER_H, MIDDLE, INK);
                [25.0, 3.0]
            }
            Some((pcb, _)) if matches!(v.kind, DrawViewKind::Isometric) => iso_view(&mut out, env, pcb, s, at),
            Some((pcb, prefix)) => {
                let mirror = matches!(v.kind, DrawViewKind::Assembly { bottom: true });
                let m = board_map(pcb, s, at, mirror);
                let (lo, hi) = bbox(&board_poly(pcb));
                let (hx, hy) = ((hi[0] - lo[0]) / 2.0 * s, (hi[1] - lo[1]) / 2.0 * s);
                if matches!(v.kind, DrawViewKind::Fabrication) {
                    fabrication(&mut out, pcb, &m, &drill_doc::rows(pcb, &prefix));
                    [hx + FAB_DIM_ROOM, hy + FAB_DIM_ROOM]
                } else {
                    assembly(&mut out, pcb, &m);
                    [hx + 2.0, hy + 2.0]
                }
            }
        },
        DrawViewKind::DrillTable => {
            let rows: Vec<Vec<String>> = match env.board(v.board) {
                Some((pcb, prefix)) => drill_doc::rows(pcb, &prefix)
                    .iter()
                    .map(|r| {
                        vec![
                            r.file.clone(),
                            format!("T{}", r.tool),
                            format!("{:.3}", r.dia_mm),
                            if r.plated { "PTH".into() } else { "NPTH".into() },
                            r.holes.to_string(),
                            r.slots.to_string(),
                            r.span.clone(),
                            r.symbol.to_string(),
                        ]
                    })
                    .collect(),
                None => vec![],
            };
            let rows = if rows.is_empty() { vec![vec!["No holes".to_string()]] } else { rows };
            let head = ["File", "Tool", "Dia (mm)", "Type", "Holes", "Slots", "Span", "Symbol"];
            let (_, _, w, h) = table_size(&head, &rows);
            table(&mut out, [at[0] - w / 2.0, at[1] - h / 2.0], &head, &rows);
            [w / 2.0, h / 2.0]
        }
        DrawViewKind::LayerStack => {
            let stack = env.board(v.board).map(|(pcb, _)| env.stack_of(pcb)).unwrap_or_default();
            let stack_rows = stack_table_rows(&stack);
            let imp_rows = impedance_rows(&stack);
            let (_, _, w1, h1) = table_size(&STACK_HEAD, &stack_rows);
            let (w2, h2) = if imp_rows.is_empty() {
                (0.0, 0.0)
            } else {
                let (_, _, w, h) = table_size(&IMPEDANCE_HEAD, &imp_rows);
                (w, h + TABLE_GAP)
            };
            let (w, h) = (w1.max(w2), h1 + h2);
            let top = [at[0] - w / 2.0, at[1] - h / 2.0];
            table(&mut out, top, &STACK_HEAD, &stack_rows);
            if !imp_rows.is_empty() {
                table(&mut out, [top[0], top[1] + h1 + TABLE_GAP], &IMPEDANCE_HEAD, &imp_rows);
            }
            [w / 2.0, h / 2.0]
        }
        DrawViewKind::BomTable { variant } => {
            let rows: Vec<Vec<String>> = bom_lines(env, variant)
                .iter()
                .map(|l| {
                    let desig = l.designators.join(", ");
                    let desig = if l.fitted { desig } else { format!("{desig} (DNF)") };
                    vec![desig, l.quantity.to_string(), l.value.clone(), l.footprint.clone()]
                })
                .collect();
            let rows = if rows.is_empty() { vec![vec!["No parts".to_string()]] } else { rows };
            let head = ["Designators", "Qty", "Value", "Footprint"];
            let (_, _, w, h) = table_size(&head, &rows);
            table(&mut out, [at[0] - w / 2.0, at[1] - h / 2.0], &head, &rows);
            [w / 2.0, h / 2.0]
        }
        DrawViewKind::Notes { text: body } => {
            let lines = plot::font::wrap(body, NOTE_TEXT, NOTE_WRAP);
            let pitch = NOTE_TEXT * 1.6;
            let (w, h) = (NOTE_WRAP + 4.0, lines.len().max(1) as f64 * pitch + 4.0);
            let min = [at[0] - w / 2.0, at[1] - h / 2.0];
            rect(&mut out, min, [at[0] + w / 2.0, at[1] + h / 2.0], 0.2);
            for (i, l) in lines.iter().enumerate() {
                text(&mut out, [min[0] + 2.0, min[1] + 2.0 + i as f64 * pitch], l, NOTE_TEXT, LEFT, TOP, INK);
            }
            [w / 2.0, h / 2.0]
        }
        DrawViewKind::Section { a, b } => {
            let stack = env.board(v.board).map(|(pcb, _)| env.stack_of(pcb)).unwrap_or_default();
            section_view(&mut out, &stack, mm(*a), mm(*b), s, at)
        }
        DrawViewKind::BomBalloons { view, variant } => match balloon_ring_in(env, views, *view, variant) {
            Some(ring) => {
                balloon_prims(&mut out, &ring);
                ring.half
            }
            None => {
                text(&mut out, at, "No assembly view for the balloons", 3.0, CENTER_H, MIDDLE, INK);
                [25.0, 3.0]
            }
        },
        DrawViewKind::Detail { view, center, radius, scale } => {
            let _ = me;
            detail_view(
                &mut out,
                env,
                views,
                *view,
                mm(*center),
                radius.mm64(),
                *scale as f64,
                at,
                detail_letter(views, me),
            )
        }
    };
    (out, half)
}

/// Lines of the bill of materials of a variant (empty name = no variation).
fn bom_lines(env: &Env, variant: &str) -> Vec<bom::BomLine> {
    let v = if variant.trim().is_empty() {
        None
    } else {
        env.project.variant_defs.iter().find(|v| v.name == variant)
    };
    bom::bom(env.project, v)
}

fn assembly(out: &mut Vec<Prim>, pcb: &Pcb, m: &Map) {
    let outline: Vec<[f64; 2]> = board_poly(pcb).iter().map(|p| m.p(*p)).collect();
    path(out, &outline, 0.25, INK, true);
    for f in pcb.footprints.iter().filter(|f| f.bottom == m.mirror) {
        let Some(def) = pcb.def_of(f) else { continue };
        let court: Vec<[f64; 2]> = courtyard(def).iter().map(|q| m.p(fp_pt(f, *q))).collect();
        path(out, &court, 0.1, SOFT, true);
        for g in &primitive_graphics(&def.graphics) {
            match g {
                FpGraphic::Rect { .. } => {}
                FpGraphic::Line { a, b, width, .. } => {
                    seg(out, m.p(fp_pt(f, mm(*a))), m.p(fp_pt(f, mm(*b))), width.mm64().max(0.1), INK);
                }
                FpGraphic::Circle { c, r, width, .. } => {
                    let pts: Vec<[f64; 2]> = arc_pts(mm(*c), r.mm64(), 0.0, 360.0).iter().map(|q| m.p(fp_pt(f, *q))).collect();
                    path(out, &pts, width.mm64().max(0.1), INK, true);
                }
                FpGraphic::Arc {
                    c,
                    r,
                    start_deg,
                    end_deg,
                    width,
                    ..
                } => {
                    let pts: Vec<[f64; 2]> = arc_pts(mm(*c), r.mm64(), *start_deg as f64, *end_deg as f64)
                        .iter()
                        .map(|q| m.p(fp_pt(f, *q)))
                        .collect();
                    path(out, &pts, width.mm64().max(0.1), INK, false);
                }
            }
        }
        for pad in &def.pads {
            let c = m.p(fp_pt(f, mm(pad.pos)));
            let (hw, hh) = (pad.size[0].mm64() / 2.0 * m.s, pad.size[1].mm64() / 2.0 * m.s);
            if pad.shape == PadShape::Round {
                out.push(Prim::Circle {
                    c,
                    r: hw,
                    width: 0.0,
                    color: PAD,
                    filled: true,
                });
            } else {
                let corners = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]].map(|q| [c[0] + q[0], c[1] + q[1]]);
                fill(out, &corners, PAD);
            }
            if pad.number == "1" {
                out.push(Prim::Circle {
                    c,
                    r: hw.max(hh) + 0.6,
                    width: 0.12,
                    color: INK,
                    filled: false,
                });
            }
        }
        if !f.designator.is_empty() && !court.is_empty() {
            let (lo, hi) = bbox(&court);
            text(out, [(lo[0] + hi[0]) / 2.0, lo[1] - 0.5], &f.designator, DESIGNATOR_TEXT, CENTER_H, BOTTOM, INK);
        }
    }
}

/// Fabrication view: outline, a drill symbol per hole (the symbol of its table row), and the
/// overall width and height as dimensions.
fn fabrication(out: &mut Vec<Prim>, pcb: &Pcb, m: &Map, rows: &[drill_doc::Row]) {
    let outline: Vec<[f64; 2]> = board_poly(pcb).iter().map(|p| m.p(*p)).collect();
    path(out, &outline, 0.25, INK, true);
    let symbol_of = |dia: f64| rows.iter().find(|r| (r.dia_mm - dia).abs() < 0.0015).map(|r| r.symbol).unwrap_or("circle");
    let mut holes: Vec<([f64; 2], f64)> = vec![];
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in def.pads.iter().filter(|p| p.hole.0 > 0) {
            holes.push((m.p(fp_pt(f, mm(pad.pos))), pad.hole.mm64()));
        }
        for (c, d) in &def.npth {
            holes.push((m.p(fp_pt(f, mm(*c))), d.mm64()));
        }
    }
    for v in &pcb.vias {
        holes.push((m.p(mm(v.pos)), v.hole.mm64()));
    }
    for (c, dia) in holes {
        hole_symbol(out, c, (dia / 2.0 * m.s).max(0.35) + 0.2, symbol_of(dia));
    }
    let (lo, hi) = bbox(&board_poly(pcb));
    dimension(out, m.p([lo[0], hi[1]]), m.p([hi[0], hi[1]]), [0.0, 6.0], &dimension_text(hi[0] - lo[0]));
    dimension(out, m.p([hi[0], lo[1]]), m.p([hi[0], hi[1]]), [6.0, 0.0], &dimension_text(hi[1] - lo[1]));
}

/// Isometric wireframe: the board outline at its top and bottom faces, every component as a box
/// over its courtyard. Hidden lines are not removed.
fn iso_view(out: &mut Vec<Prim>, env: &Env, pcb: &Pcb, s: f64, at: [f64; 2]) -> [f64; 2] {
    let stack = env.stack_of(pcb);
    let t: f64 = stack.layers.iter().map(|l| l.thickness.mm64()).sum();
    let t = if t > 0.0 { t } else { 1.6 };
    let poly = board_poly(pcb);
    // 3D polylines: points, width, colour, closed.
    let mut segs: Vec<(Vec<[f64; 3]>, f64, Rgb, bool)> = vec![];
    segs.push((poly.iter().map(|p| [p[0], p[1], 0.0]).collect(), 0.25, INK, true));
    segs.push((poly.iter().map(|p| [p[0], p[1], t]).collect(), 0.25, INK, true));
    let step = (poly.len() / 200).max(1);
    for p in poly.iter().step_by(step) {
        segs.push((vec![[p[0], p[1], 0.0], [p[0], p[1], t]], 0.1, SOFT, false));
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        let body_h = def.bodies.iter().map(|b| b.height.mm64() + b.standoff.mm64()).fold(0.0, f64::max);
        let h = if body_h > 0.0 { body_h } else { 1.0 };
        let (z_lo, z_hi) = if f.bottom { (-h, 0.0) } else { (t, t + h) };
        let c: Vec<[f64; 2]> = courtyard(def).iter().map(|q| fp_pt(f, *q)).collect();
        segs.push((c.iter().map(|p| [p[0], p[1], z_hi]).collect(), 0.12, SOFT, true));
        segs.push((c.iter().map(|p| [p[0], p[1], z_lo]).collect(), 0.12, SOFT, true));
        for p in &c {
            segs.push((vec![[p[0], p[1], z_lo], [p[0], p[1], z_hi]], 0.12, SOFT, false));
        }
    }
    let proj = |p: [f64; 3]| -> [f64; 2] {
        let k = 30f64.to_radians().cos();
        [(p[0] - p[1]) * k, (p[0] + p[1]) * 0.5 - p[2]]
    };
    let all: Vec<[f64; 2]> = segs.iter().flat_map(|(pts, _, _, _)| pts.iter().map(|p| proj(*p))).collect();
    let (lo, hi) = bbox(&all);
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    for (pts, w, col, closed) in segs {
        let pts: Vec<[f64; 2]> = pts
            .iter()
            .map(|p| {
                let q = proj(*p);
                [at[0] + (q[0] - c[0]) * s, at[1] + (q[1] - c[1]) * s]
            })
            .collect();
        path(out, &pts, w, col, closed);
    }
    [(hi[0] - lo[0]) / 2.0 * s + 2.0, (hi[1] - lo[1]) / 2.0 * s + 2.0]
}

/// Cross-section of the stack along a board line: the layers as bands from top to bottom, with
/// band heights in proportion to their thicknesses (the width follows the line's length, the
/// sheet is a schematic and not to scale).
fn section_view(out: &mut Vec<Prim>, stack: &Stackup, a: [f64; 2], b: [f64; 2], s: f64, at: [f64; 2]) -> [f64; 2] {
    let w = (dist(a, b) * s).clamp(20.0, 180.0);
    let h = 40.0;
    let layers: Vec<&StackLayer> = stack.layers.iter().filter(|l| l.thickness.0 > 0).collect();
    let total: f64 = layers.iter().map(|l| l.thickness.mm64()).sum();
    let total = if total > 0.0 { total } else { 1.0 };
    if layers.is_empty() {
        text(out, at, "No stack-up", 3.0, CENTER_H, MIDDLE, INK);
    }
    let x0 = at[0] - w / 2.0;
    let mut y = at[1] - h / 2.0;
    let mut label_w: f64 = 0.0;
    for l in &layers {
        let hh = (l.thickness.mm64() / total * h).max(0.5);
        let col: Rgb = match l.kind {
            StackKind::Copper => [0xc8, 0x9a, 0x4a],
            StackKind::Dielectric => [0xea, 0xe5, 0xd2],
            StackKind::SolderMask => [0x4f, 0x9a, 0x6a],
            _ => [0xc4, 0xc4, 0xc4],
        };
        let band = [[x0, y], [x0 + w, y], [x0 + w, y + hh], [x0, y + hh]];
        fill(out, &band, col);
        path(out, &band, 0.1, INK, true);
        let name = format!("{}  {:.3} mm", l.name, l.thickness.mm64());
        label_w = label_w.max(text_w(&name, 2.0));
        text(out, [x0 + w + 2.0, y + hh / 2.0], &name, 2.0, LEFT, MIDDLE, INK);
        y += hh;
    }
    [w / 2.0 + 2.0 + label_w, h / 2.0]
}

// ---------------------------------------------------------------- sheets

/// One sheet laid out: its page (frame, title block, views, annotations) and the bounds of each
/// view in sheet millimetres (`[min, max]`, title included), for hit-testing in the editor.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub page: Page,
    pub bounds: Vec<[[f64; 2]; 2]>,
}

/// The sheet `sheet` of a drawing as a page; None when there is no such sheet.
pub fn sheet_layout(ws: &Workspace, project: &Project, drawing: &Drawing, sheet: usize) -> Option<Layout> {
    layout_in(Some(ws), project, drawing, sheet)
}

fn layout_in(ws: Option<&Workspace>, project: &Project, drawing: &Drawing, sheet: usize) -> Option<Layout> {
    let (ds, views, anns) = drawing.sheets.get(sheet)?;
    let env = Env { ws, project };
    let (w, h) = (ds.width.mm64(), ds.height.mm64());
    let mut prims = vec![];
    frame(&mut prims, w, h);
    title_block(&mut prims, w, h, ds, sheet, drawing.sheets.len());
    let mut bounds = vec![];
    for (i, v) in views.iter().enumerate() {
        // Balloons are centred on their source view; everything else on its own `at`.
        let at = match v.kind.source_view().and_then(|s| views.get(s)) {
            Some(src) if matches!(v.kind, DrawViewKind::BomBalloons { .. }) => mm(src.at),
            _ => mm(v.at),
        };
        let (p, half) = place_view(&env, v, at, views, i);
        prims.extend(p);
        let title_y = at[1] + half[1] + 2.0;
        let title = title_of(views, i);
        text(&mut prims, [at[0], title_y], &title, TITLE_TEXT, CENTER_H, TOP, INK);
        let half_x = half[0].max(text_w(&title, TITLE_TEXT) / 2.0);
        bounds.push([[at[0] - half_x, at[1] - half[1]], [at[0] + half_x, title_y + TITLE_TEXT * 1.2]]);
    }
    // Section lines are drawn on their source view, after every view is placed.
    for i in 0..views.len() {
        section_marks(&env, views, i, &mut prims);
    }
    for a in anns {
        annotation(&env, a, views, &mut prims);
    }
    Some(Layout {
        page: Page { size: [w, h], prims },
        bounds,
    })
}

/// Map of a board view (assembly, fabrication) for annotations; None for the other kinds.
fn view_map(env: &Env, v: &DrawView) -> Option<Map> {
    let (pcb, _) = env.board(v.board)?;
    let mirror = match v.kind {
        DrawViewKind::Assembly { bottom } => bottom,
        DrawViewKind::Fabrication => false,
        _ => return None,
    };
    Some(board_map(pcb, (v.scale as f64).max(0.01), mm(v.at), mirror))
}

fn annotation(env: &Env, a: &DrawAnnotation, views: &[DrawView], out: &mut Vec<Prim>) {
    match a {
        DrawAnnotation::Text { at, text: body, height } => {
            let (h, p) = (height.mm64().max(0.5), mm(*at));
            for (i, line) in body.lines().enumerate() {
                text(out, [p[0], p[1] + i as f64 * h * 1.3], line, h, LEFT, TOP, INK);
            }
        }
        DrawAnnotation::Line { a, b, width } => seg(out, mm(*a), mm(*b), width.mm64().max(0.1), INK),
        DrawAnnotation::Dimension { view, a, b, offset } => {
            let Some(m) = views.get(*view).and_then(|v| view_map(env, v)) else { return };
            let (pa, pb) = (mm(*a), mm(*b));
            let (p1, p2) = (m.p(pa), m.p(pb));
            let len = dist(p1, p2).max(1e-9);
            let n = [-(p2[1] - p1[1]) / len, (p2[0] - p1[0]) / len];
            let o = offset.mm64();
            dimension(out, p1, p2, [n[0] * o, n[1] * o], &dimension_text(dist(pa, pb)));
        }
        DrawAnnotation::Callout { view, at, text: body } => {
            let Some(m) = views.get(*view).and_then(|v| view_map(env, v)) else { return };
            let p = m.p(mm(*at));
            let q = [p[0] + 8.0, p[1] - 8.0];
            out.push(Prim::Circle {
                c: p,
                r: 0.4,
                width: 0.12,
                color: INK,
                filled: false,
            });
            seg(out, p, q, 0.12, INK);
            seg(out, q, [q[0] + 1.0, q[1]], 0.12, INK);
            text(out, [q[0] + 1.0, q[1]], body, ANN_TEXT, LEFT, MIDDLE, INK);
        }
    }
}

/// Outer frame, inner border and the zone ticks and labels (columns 1..6, rows A..D).
fn frame(out: &mut Vec<Prim>, w: f64, h: f64) {
    rect(out, [MARGIN_OUT, MARGIN_OUT], [w - MARGIN_OUT, h - MARGIN_OUT], 0.2);
    rect(out, [MARGIN_IN, MARGIN_IN], [w - MARGIN_IN, h - MARGIN_IN], 0.5);
    let (x0, x1, y0, y1) = (MARGIN_IN, w - MARGIN_IN, MARGIN_IN, h - MARGIN_IN);
    let mid_m = (MARGIN_OUT + MARGIN_IN) / 2.0;
    for i in 0..=ZONE_COLS {
        let x = x0 + (x1 - x0) * i as f64 / ZONE_COLS as f64;
        seg(out, [x, MARGIN_OUT], [x, MARGIN_IN], 0.2, INK);
        seg(out, [x, h - MARGIN_IN], [x, h - MARGIN_OUT], 0.2, INK);
        if i < ZONE_COLS {
            let cx = x0 + (x1 - x0) * (i as f64 + 0.5) / ZONE_COLS as f64;
            text(out, [cx, mid_m], &(i + 1).to_string(), 2.5, CENTER_H, MIDDLE, INK);
            text(out, [cx, h - mid_m], &(i + 1).to_string(), 2.5, CENTER_H, MIDDLE, INK);
        }
    }
    let row_letters = ["A", "B", "C", "D"];
    for j in 0..=ZONE_ROWS {
        let y = y0 + (y1 - y0) * j as f64 / ZONE_ROWS as f64;
        seg(out, [MARGIN_OUT, y], [MARGIN_IN, y], 0.2, INK);
        seg(out, [w - MARGIN_IN, y], [w - MARGIN_OUT, y], 0.2, INK);
        if let Some(letter) = row_letters.get(j) {
            let cy = y0 + (y1 - y0) * (j as f64 + 0.5) / ZONE_ROWS as f64;
            text(out, [mid_m, cy], letter, 2.5, CENTER_H, MIDDLE, INK);
            text(out, [w - mid_m, cy], letter, 2.5, CENTER_H, MIDDLE, INK);
        }
    }
}

/// Title block in the bottom-right corner of the inner border: the fields in two columns, label
/// above value. A "Sheet" field ("n of N") is added when the drawing has none.
fn title_block(out: &mut Vec<Prim>, w: f64, h: f64, ds: &DrawingSheet, sheet: usize, sheets: usize) {
    let mut fields = ds.title_block.clone();
    if fields.is_empty() {
        return;
    }
    if !fields.iter().any(|(k, _)| k == "Sheet") {
        fields.push(("Sheet".into(), format!("{} of {}", sheet + 1, sheets)));
    }
    let x1 = w - MARGIN_IN;
    let y1 = h - MARGIN_IN;
    let (x0, y0) = (x1 - TB_W, y1 - TB_CELL_H * TB_ROWS as f64);
    for (i, (k, v)) in fields.iter().take(TB_ROWS * 2).enumerate() {
        let (cx, cy) = (x0 + (i % 2) as f64 * TB_W / 2.0, y0 + (i / 2) as f64 * TB_CELL_H);
        rect(out, [cx, cy], [cx + TB_W / 2.0, cy + TB_CELL_H], 0.2);
        text(out, [cx + 1.0, cy + 0.8], k, 1.6, LEFT, TOP, SOFT);
        text(out, [cx + 1.0, cy + TB_CELL_H - 1.0], v, 3.0, LEFT, BOTTOM, INK);
    }
}

/// The drawing as a PDF document, one page per sheet.
pub fn print_pdf(ws: &Workspace, project: &Project, drawing: &Drawing) -> Vec<u8> {
    let pages: Vec<Page> = (0..drawing.sheets.len())
        .filter_map(|i| sheet_layout(ws, project, drawing, i))
        .map(|l| l.page)
        .collect();
    pdf::write(&pages, &format!("{} drawing", stem(&project.name)))
}

/// One sheet of the drawing as an SVG document (sizes in mm); empty when there is no such sheet.
pub fn print_svg(ws: &Workspace, project: &Project, drawing: &Drawing, sheet: usize) -> String {
    match sheet_layout(ws, project, drawing, sheet) {
        Some(l) => svg::write(&l.page),
        None => String::new(),
    }
}

// ---------------------------------------------------------------- balloons, details, section lines

/// Radius of a balloon and the room between the board outline and the ring of balloons (sheet mm).
const BALLOON_R: f64 = 2.5;
const BALLOON_ROOM: f64 = 7.0;
/// Sides of the polygon that stands for the disk of a detail when fills are clipped.
const DISK_SIDES: usize = 96;

/// One balloon: the BOM row it numbers (1-based), its centre and the component point it leads to
/// (sheet mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Balloon {
    pub no: usize,
    pub at: [f64; 2],
    pub target: [f64; 2],
}

/// The ring of balloons of an assembly view: `rx`, `ry` are the ring's half sizes around `centre`
/// (the view's centre on the sheet) and `half` the half size with the balloons included.
#[derive(Clone, Debug, PartialEq)]
struct BalloonRing {
    centre: [f64; 2],
    half: [f64; 2],
    rx: f64,
    ry: f64,
    balloons: Vec<Balloon>,
}

/// Balloons of view `source` (an assembly or fabrication view of the sheet `views`), one per BOM row
/// of `variant`. Row n gets balloon n; rows with no part on this side of the board get none.
pub fn bom_balloons(ws: &Workspace, project: &Project, views: &[DrawView], source: usize, variant: &str) -> Vec<Balloon> {
    let env = Env { ws: Some(ws), project };
    balloon_ring_in(&env, views, source, variant).map(|r| r.balloons).unwrap_or_default()
}

fn balloon_ring_in(env: &Env, views: &[DrawView], source: usize, variant: &str) -> Option<BalloonRing> {
    let v = views.get(source)?;
    if !matches!(v.kind, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication) {
        return None;
    }
    let (pcb, _) = env.board(v.board)?;
    let m = view_map(env, v)?;
    let (lo, hi) = bbox(&board_poly(pcb));
    let rx = ((hi[0] - lo[0]) / 2.0 * m.s + BALLOON_ROOM).max(1.0);
    let ry = ((hi[1] - lo[1]) / 2.0 * m.s + BALLOON_ROOM).max(1.0);
    let rows = bom_lines(env, variant);
    // Component point of each row on this side, with the parameter of its ray on the ring.
    let mut items: Vec<(usize, [f64; 2], f64)> = vec![];
    for (i, line) in rows.iter().enumerate() {
        let found = line
            .designators
            .iter()
            .find_map(|d| pcb.footprints.iter().find(|f| &f.designator == d && f.bottom == m.mirror));
        let Some(f) = found else { continue };
        let target = m.p(fp_pt(f, [0.0, 0.0]));
        let rel = [target[0] - m.at[0], target[1] - m.at[1]];
        let dir = if rel[0].hypot(rel[1]) < 1e-9 { [1.0, 0.0] } else { rel };
        let t = rect_param(ray_hit(dir, rx, ry), rx, ry);
        items.push((i + 1, target, t));
    }
    items.sort_by(|a, b| a.2.total_cmp(&b.2));
    let perim = 4.0 * (rx + ry);
    let gap = 2.0 * BALLOON_R + 1.0;
    let mut ts: Vec<f64> = Vec::with_capacity(items.len());
    let mut prev = f64::NEG_INFINITY;
    for it in &items {
        let t = it.2.max(prev + gap);
        ts.push(t);
        prev = t;
    }
    let n = items.len();
    if n > 0 && ts[n - 1] >= perim {
        // Too many balloons to keep their order and spacing: spread them evenly around the ring.
        ts = (0..n).map(|k| perim * (k as f64 + 0.5) / n as f64).collect();
    }
    let balloons = items
        .iter()
        .zip(&ts)
        .map(|((no, target, _), t)| {
            let rel = rect_point(*t, rx, ry);
            Balloon {
                no: *no,
                at: [m.at[0] + rel[0], m.at[1] + rel[1]],
                target: *target,
            }
        })
        .collect();
    Some(BalloonRing {
        centre: m.at,
        half: [rx + BALLOON_R, ry + BALLOON_R],
        rx,
        ry,
        balloons,
    })
}

/// The point where the ray from the ring's centre along `dir` leaves the rectangle of half sizes
/// `rx`, `ry` (relative to the centre).
fn ray_hit(dir: [f64; 2], rx: f64, ry: f64) -> [f64; 2] {
    let kx = if dir[0].abs() > 1e-12 { rx / dir[0].abs() } else { f64::INFINITY };
    let ky = if dir[1].abs() > 1e-12 { ry / dir[1].abs() } else { f64::INFINITY };
    let k = kx.min(ky);
    [dir[0] * k, dir[1] * k]
}

/// Position along the rectangle's border, clockwise from its top-left corner, of a point `p` on the
/// border (relative to the centre). The border has length `4 (rx + ry)`.
fn rect_param(p: [f64; 2], rx: f64, ry: f64) -> f64 {
    let (a, b) = (2.0 * rx, 2.0 * ry);
    let (x, y) = (p[0], p[1]);
    if y.abs() / ry >= x.abs() / rx {
        if y <= 0.0 {
            x + rx
        } else {
            a + b + (rx - x)
        }
    } else if x >= 0.0 {
        a + (y + ry)
    } else {
        2.0 * a + b + (ry - y)
    }
}

/// Inverse of `rect_param`: the border point (relative to the centre) at position `t`.
fn rect_point(t: f64, rx: f64, ry: f64) -> [f64; 2] {
    let (a, b) = (2.0 * rx, 2.0 * ry);
    if t < a {
        [-rx + t, -ry]
    } else if t < a + b {
        [rx, -ry + (t - a)]
    } else if t < 2.0 * a + b {
        [rx - (t - a - b), ry]
    } else {
        [-rx, ry - (t - 2.0 * a - b)]
    }
}

/// Balloons with their leaders (from the component point to the circle's edge) and numbers.
fn balloon_prims(out: &mut Vec<Prim>, ring: &BalloonRing) {
    for b in &ring.balloons {
        let (dx, dy) = (b.target[0] - b.at[0], b.target[1] - b.at[1]);
        let len = dx.hypot(dy).max(1e-9);
        let edge = [b.at[0] + dx / len * BALLOON_R, b.at[1] + dy / len * BALLOON_R];
        seg(out, b.target, edge, 0.12, INK);
        out.push(Prim::Circle {
            c: b.target,
            r: 0.3,
            width: 0.0,
            color: INK,
            filled: true,
        });
        out.push(Prim::Circle {
            c: b.at,
            r: BALLOON_R,
            width: 0.25,
            color: INK,
            filled: false,
        });
        text(out, b.at, &b.no.to_string(), 2.5, CENTER_H, MIDDLE, INK);
    }
}

/// A detail: the board of view `src` drawn at `scale` around board point `centre`, cut to a circle of
/// `radius` (sheet mm) centred on `at`. The source view gets the circle and the letter `letter`.
#[allow(clippy::too_many_arguments)]
fn detail_view(
    out: &mut Vec<Prim>,
    env: &Env,
    views: &[DrawView],
    src: usize,
    centre: [f64; 2],
    radius: f64,
    scale: f64,
    at: [f64; 2],
    letter: char,
) -> [f64; 2] {
    let Some(sv) = views.get(src) else { return no_detail(out, at) };
    let (Some(sm), Some((pcb, prefix))) = (view_map(env, sv), env.board(sv.board)) else {
        return no_detail(out, at);
    };
    let s = scale.max(0.01);
    // The circle on the source view: the same board area at the source's scale.
    let p = sm.p(centre);
    let rs = radius / s * sm.s;
    out.push(Prim::Circle {
        c: p,
        r: rs,
        width: 0.2,
        color: INK,
        filled: false,
    });
    text(out, [p[0], p[1] - rs - 0.8], &letter.to_string(), ANN_TEXT, CENTER_H, BOTTOM, INK);
    // The content at the detail's scale, centred on the board point, then cut to the circle.
    let dm = Map {
        c: centre,
        s,
        at,
        mirror: sm.mirror,
    };
    let mut inner = vec![];
    if matches!(sv.kind, DrawViewKind::Fabrication) {
        fabrication(&mut inner, pcb, &dm, &drill_doc::rows(pcb, &prefix));
    } else {
        assembly(&mut inner, pcb, &dm);
    }
    out.extend(clip_prims(&inner, at, radius));
    out.push(Prim::Circle {
        c: at,
        r: radius,
        width: 0.25,
        color: INK,
        filled: false,
    });
    [radius, radius]
}

fn no_detail(out: &mut Vec<Prim>, at: [f64; 2]) -> [f64; 2] {
    text(out, at, "No board view for the detail", 3.0, CENTER_H, MIDDLE, INK);
    [25.0, 3.0]
}

/// The primitives cut to the disk of centre `c` and radius `r` (sheet mm): lines and polyline
/// segments are cut exactly, filled areas against a polygonal disk, circles and text are kept when
/// their centre is in the disk.
pub fn clip_prims(prims: &[Prim], c: [f64; 2], r: f64) -> Vec<Prim> {
    let disk: Vec<[f64; 2]> = (0..DISK_SIDES)
        .map(|k| {
            let a = k as f64 * std::f64::consts::TAU / DISK_SIDES as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect();
    let mut out = vec![];
    for p in prims {
        match p {
            // A picture is not clipped to the circle: it goes through as it is.
            Prim::Image { .. } => out.push(p.clone()),
            Prim::Line { a, b, width, color } => {
                if let Some((x, y)) = clip_seg(*a, *b, c, r) {
                    out.push(Prim::Line {
                        a: x,
                        b: y,
                        width: *width,
                        color: *color,
                    });
                }
            }
            Prim::Polyline { pts, width, color, closed } => {
                let n = pts.len();
                if n < 2 {
                    continue;
                }
                let count = if *closed { n } else { n - 1 };
                for i in 0..count {
                    if let Some((x, y)) = clip_seg(pts[i], pts[(i + 1) % n], c, r) {
                        out.push(Prim::Line {
                            a: x,
                            b: y,
                            width: *width,
                            color: *color,
                        });
                    }
                }
            }
            Prim::Polygon { pts, color } => {
                let q = clip_polygon(pts, &disk);
                if q.len() >= 3 {
                    out.push(Prim::Polygon { pts: q, color: *color });
                }
            }
            Prim::Compound { rings, color } => {
                let Some((outer, holes)) = rings.split_first() else { continue };
                let q = clip_polygon(outer, &disk);
                if q.len() >= 3 {
                    let mut kept = vec![q];
                    kept.extend(holes.iter().map(|h| clip_polygon(h, &disk)).filter(|h| h.len() >= 3));
                    out.push(Prim::Compound { rings: kept, color: *color });
                }
            }
            Prim::Circle { c: cc, r: rr, .. } => {
                if dist(*cc, c) <= r + rr {
                    out.push(p.clone());
                }
            }
            Prim::Text { pos, .. } => {
                if dist(*pos, c) <= r {
                    out.push(p.clone());
                }
            }
        }
    }
    out
}

fn cross2(u: [f64; 2], v: [f64; 2]) -> f64 {
    u[0] * v[1] - u[1] * v[0]
}

/// Point where the segment p-q crosses the line a-b.
fn cut_line(p: [f64; 2], q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let d = [q[0] - p[0], q[1] - p[1]];
    let e = [b[0] - a[0], b[1] - a[1]];
    let den = cross2(d, e);
    let t = if den.abs() < 1e-18 {
        0.0
    } else {
        cross2([a[0] - p[0], a[1] - p[1]], e) / den
    };
    [p[0] + d[0] * t, p[1] + d[1] * t]
}

/// Sutherland-Hodgman: `subject` cut by the convex polygon `window` (counter-clockwise).
fn clip_polygon(subject: &[[f64; 2]], window: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = subject.to_vec();
    let m = window.len();
    for i in 0..m {
        if out.is_empty() {
            break;
        }
        let (a, b) = (window[i], window[(i + 1) % m]);
        let input = std::mem::take(&mut out);
        let inside = |p: [f64; 2]| cross2([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]) >= 0.0;
        let n = input.len();
        for j in 0..n {
            let (cur, prev) = (input[j], input[(j + n - 1) % n]);
            let (ci, pi) = (inside(cur), inside(prev));
            if ci {
                if !pi {
                    out.push(cut_line(prev, cur, a, b));
                }
                out.push(cur);
            } else if pi {
                out.push(cut_line(prev, cur, a, b));
            }
        }
    }
    out
}

/// The part of segment a-b inside the disk (centre `c`, radius `r`), or None.
fn clip_seg(a: [f64; 2], b: [f64; 2], c: [f64; 2], r: f64) -> Option<([f64; 2], [f64; 2])> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let f = [a[0] - c[0], a[1] - c[1]];
    let qa = d[0] * d[0] + d[1] * d[1];
    let qb = 2.0 * (f[0] * d[0] + f[1] * d[1]);
    let qc = f[0] * f[0] + f[1] * f[1] - r * r;
    if qa < 1e-18 {
        return (qc <= 0.0).then_some((a, b));
    }
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let t0 = ((-qb - s) / (2.0 * qa)).max(0.0);
    let t1 = ((-qb + s) / (2.0 * qa)).min(1.0);
    (t0 <= t1).then(|| ([a[0] + d[0] * t0, a[1] + d[1] * t0], [a[0] + d[0] * t1, a[1] + d[1] * t1]))
}

/// The id of the board a view shows: its own document, or the project's first board for 0.
fn board_doc_id(env: &Env, id: u64) -> u64 {
    if id != 0 {
        return id;
    }
    env.project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id).unwrap_or(0)
}

/// The view a section cuts: the first assembly or fabrication view of its board on the sheet.
fn section_source(env: &Env, views: &[DrawView], i: usize) -> Option<usize> {
    let want = board_doc_id(env, views.get(i)?.board);
    views
        .iter()
        .position(|v| matches!(v.kind, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication) && board_doc_id(env, v.board) == want)
}

/// The two ends of section view `i` on its source view (sheet mm), and the source's map.
fn section_ends(env: &Env, views: &[DrawView], i: usize) -> Option<([f64; 2], [f64; 2], Map)> {
    let DrawViewKind::Section { a, b } = &views.get(i)?.kind else { return None };
    let src = section_source(env, views, i)?;
    let m = view_map(env, &views[src])?;
    Some((m.p(mm(*a)), m.p(mm(*b)), m))
}

/// The section line of section view `i` on its source view, in sheet mm; None without a source.
pub fn section_line(ws: &Workspace, project: &Project, views: &[DrawView], i: usize) -> Option<([f64; 2], [f64; 2])> {
    let env = Env { ws: Some(ws), project };
    section_ends(&env, views, i).map(|(p, q, _)| (p, q))
}

/// The board point of a section end dropped at sheet point `p` on the source view of section `i`.
pub fn section_point(ws: &Workspace, project: &Project, views: &[DrawView], i: usize, p: [f64; 2]) -> Option<Pt> {
    let env = Env { ws: Some(ws), project };
    let (_, _, m) = section_ends(&env, views, i)?;
    let k = if m.mirror { -1.0 } else { 1.0 };
    Some(pt_of([m.c[0] + (p[0] - m.at[0]) / (m.s * k), m.c[1] + (p[1] - m.at[1]) / m.s]))
}

/// Draws the section line on its source view: the line, a circle and the letter at each end.
fn section_marks(env: &Env, views: &[DrawView], i: usize, out: &mut Vec<Prim>) {
    let Some((p, q, _)) = section_ends(env, views, i) else { return };
    seg(out, p, q, 0.35, INK);
    for pt in [p, q] {
        out.push(Prim::Circle {
            c: pt,
            r: 0.9,
            width: 0.2,
            color: INK,
            filled: false,
        });
        text(out, [pt[0], pt[1] - 1.2], "A", ANN_TEXT, CENTER_H, BOTTOM, INK);
    }
}

// ---------------------------------------------------------------- annotations (hit-test, move)

/// Sheet point of a text or line annotation (its anchor), for grid snapping; None for the others.
pub fn annotation_anchor(ann: &DrawAnnotation) -> Option<[f64; 2]> {
    match ann {
        DrawAnnotation::Text { at, .. } => Some(mm(*at)),
        DrawAnnotation::Line { a, .. } => Some(mm(*a)),
        _ => None,
    }
}

/// Geometry of a dimension on the sheet: the measured points, the ends of the dimension line and
/// the unit normal of the measured segment.
struct DimGeom {
    p1: [f64; 2],
    p2: [f64; 2],
    a: [f64; 2],
    b: [f64; 2],
    n: [f64; 2],
}

fn dim_geom(env: &Env, views: &[DrawView], view: usize, a: Pt, b: Pt, offset: Nm) -> Option<DimGeom> {
    let m = view_map(env, views.get(view)?)?;
    let (p1, p2) = (m.p(mm(a)), m.p(mm(b)));
    let len = dist(p1, p2).max(1e-9);
    let n = [-(p2[1] - p1[1]) / len, (p2[0] - p1[0]) / len];
    let o = offset.mm64();
    let shift = |p: [f64; 2]| [p[0] + n[0] * o, p[1] + n[1] * o];
    Some(DimGeom {
        p1,
        p2,
        a: shift(p1),
        b: shift(p2),
        n,
    })
}

/// Distance from `q` to the segment a-b (sheet mm).
fn seg_dist(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 < 1e-18 {
        0.0
    } else {
        (((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0)
    };
    dist(q, [a[0] + d[0] * t, a[1] + d[1] * t])
}

/// The box of a text block of `body` at `at` with height `h` (sheet mm).
fn text_box(at: [f64; 2], body: &str, h: f64) -> [[f64; 2]; 2] {
    let lines: Vec<&str> = body.lines().collect();
    let w = lines.iter().map(|l| text_w(l, h)).fold(0.0, f64::max);
    let hh = lines.len().max(1) as f64 * h * 1.3;
    [at, [at[0] + w, at[1] + hh]]
}

/// The leader end of a callout on the sheet: 8 mm right and up from its board point `p`.
fn callout_end(p: [f64; 2]) -> [f64; 2] {
    [p[0] + 8.0, p[1] - 8.0]
}

/// Sheet bounding box of an annotation (`[min, max]`), for the selection frame; None when its view is missing.
pub fn annotation_box(ws: &Workspace, project: &Project, views: &[DrawView], ann: &DrawAnnotation) -> Option<[[f64; 2]; 2]> {
    let env = Env { ws: Some(ws), project };
    match ann {
        DrawAnnotation::Text { at, text: body, height } => Some(text_box(mm(*at), body, height.mm64().max(0.5))),
        DrawAnnotation::Line { a, b, width } => {
            let (p, q) = (mm(*a), mm(*b));
            let w = width.mm64() / 2.0 + 0.5;
            let (lo, hi) = bbox(&[p, q]);
            Some([[lo[0] - w, lo[1] - w], [hi[0] + w, hi[1] + w]])
        }
        DrawAnnotation::Dimension { view, a, b, offset } => {
            let g = dim_geom(&env, views, *view, *a, *b, *offset)?;
            let (lo, hi) = bbox(&[g.p1, g.p2, g.a, g.b]);
            Some([lo, hi])
        }
        DrawAnnotation::Callout { view, at, text: body } => {
            let m = view_map(&env, views.get(*view)?)?;
            let p = m.p(mm(*at));
            let q = callout_end(p);
            let tb = text_box([q[0] + 1.0, q[1] - ANN_TEXT * 0.65], body, ANN_TEXT);
            let (lo, hi) = bbox(&[p, q, tb[0], tb[1]]);
            Some([lo, hi])
        }
    }
}

/// Whether sheet point `q` is on the annotation, within `tol` mm.
pub fn annotation_hit(ws: &Workspace, project: &Project, views: &[DrawView], ann: &DrawAnnotation, q: [f64; 2], tol: f64) -> bool {
    let env = Env { ws: Some(ws), project };
    let in_box = |b: Option<[[f64; 2]; 2]>| b.is_some_and(|b| q[0] >= b[0][0] - tol && q[0] <= b[1][0] + tol && q[1] >= b[0][1] - tol && q[1] <= b[1][1] + tol);
    match ann {
        DrawAnnotation::Text { .. } => in_box(annotation_box(ws, project, views, ann)),
        DrawAnnotation::Line { a, b, width } => seg_dist(q, mm(*a), mm(*b)) <= tol + width.mm64() / 2.0,
        DrawAnnotation::Dimension { view, a, b, offset } => dim_geom(&env, views, *view, *a, *b, *offset)
            .is_some_and(|g| seg_dist(q, g.a, g.b) <= tol || seg_dist(q, g.p1, g.a) <= tol || seg_dist(q, g.p2, g.b) <= tol),
        DrawAnnotation::Callout { view, at, .. } => {
            let Some(m) = views.get(*view).and_then(|v| view_map(&env, v)) else {
                return false;
            };
            let p = m.p(mm(*at));
            seg_dist(q, p, callout_end(p)) <= tol || in_box(annotation_box(ws, project, views, ann))
        }
    }
}

/// Moves an annotation by `d` (sheet mm). A text or line moves with its points; a dimension slides
/// its dimension line along its normal; a callout's board point moves by the same sheet distance.
pub fn move_annotation(ws: &Workspace, project: &Project, views: &[DrawView], ann: &mut DrawAnnotation, d: [f64; 2]) {
    let env = Env { ws: Some(ws), project };
    let shift = |p: Pt| pt_of([mm(p)[0] + d[0], mm(p)[1] + d[1]]);
    match ann {
        DrawAnnotation::Text { at, .. } => *at = shift(*at),
        DrawAnnotation::Line { a, b, .. } => {
            *a = shift(*a);
            *b = shift(*b);
        }
        DrawAnnotation::Dimension { view, a, b, offset } => {
            if let Some(g) = dim_geom(&env, views, *view, *a, *b, *offset) {
                *offset = Nm::from_mm(offset.mm64() + d[0] * g.n[0] + d[1] * g.n[1]);
            }
        }
        DrawAnnotation::Callout { view, at, .. } => {
            if let Some(m) = views.get(*view).and_then(|v| view_map(&env, v)) {
                let k = if m.mirror { -1.0 } else { 1.0 };
                let q = mm(*at);
                *at = pt_of([q[0] + d[0] * k / m.s, q[1] + d[1] / m.s]);
            }
        }
    }
}

/// Removes view `i` of a sheet, and every balloon or detail that refers to it. Views after it move
/// down, and the annotations that point at the removed views go.
pub fn remove_view(sheet: &mut (DrawingSheet, Vec<DrawView>, Vec<DrawAnnotation>), i: usize) {
    let (_, views, anns) = sheet;
    if i >= views.len() {
        return;
    }
    let gone: Vec<bool> = views.iter().enumerate().map(|(j, v)| j == i || v.kind.source_view() == Some(i)).collect();
    let mut new_index = vec![0usize; views.len()];
    let mut next = 0;
    for (j, slot) in new_index.iter_mut().enumerate() {
        if !gone[j] {
            *slot = next;
            next += 1;
        }
    }
    let old = std::mem::take(views);
    *views = old
        .into_iter()
        .enumerate()
        .filter(|(j, _)| !gone[*j])
        .map(|(_, mut v)| {
            if let Some(s) = v.kind.source_view_mut() {
                *s = new_index.get(*s).copied().unwrap_or(0);
            }
            v
        })
        .collect();
    anns.retain(|a| match a {
        DrawAnnotation::Dimension { view, .. } | DrawAnnotation::Callout { view, .. } => !gone.get(*view).copied().unwrap_or(true),
        _ => true,
    });
    for a in anns.iter_mut() {
        if let DrawAnnotation::Dimension { view, .. } | DrawAnnotation::Callout { view, .. } = a {
            *view = new_index.get(*view).copied().unwrap_or(0);
        }
    }
}

// ---------------------------------------------------------------- templates

/// Names of the built-in drawing templates (items of the general library, kind "drawings").
pub const TEMPLATE_NAMES: [&str; 3] = ["Assembly A3", "Fabrication A3", "Assembly+Fab A2"];

/// A built-in drawing template by name: sheets with their views (board views on board 0, at a
/// placeholder scale) and notes. None for unknown names. `apply_template` points it at a board.
pub fn template_drawing(name: &str) -> Option<Drawing> {
    let (paper, w, h) = match name {
        "Assembly A3" | "Fabrication A3" => ("A3", 420.0, 297.0),
        "Assembly+Fab A2" => ("A2", 594.0, 420.0),
        _ => return None,
    };
    let view = |kind: DrawViewKind, fx: f64, fy: f64| DrawView {
        kind,
        board: 0,
        at: [Nm::from_mm(fx * w), Nm::from_mm(fy * h)],
        scale: 1.0,
        title: String::new(),
    };
    let notes = DrawViewKind::Notes {
        text: "Dimensions in millimetres. Tolerances +/-0.1 mm unless noted. Remove burrs and sharp edges.".into(),
    };
    let bom = DrawViewKind::BomTable { variant: String::new() };
    let balloons = DrawViewKind::BomBalloons {
        view: 0,
        variant: String::new(),
    };
    let views = match name {
        "Assembly A3" => vec![
            view(DrawViewKind::Assembly { bottom: false }, 0.25, 0.42),
            view(DrawViewKind::Assembly { bottom: true }, 0.75, 0.42),
            view(bom, 0.25, 0.76),
            view(balloons, 0.25, 0.42),
        ],
        "Fabrication A3" => vec![
            view(DrawViewKind::Fabrication, 0.25, 0.42),
            view(DrawViewKind::DrillTable, 0.71, 0.33),
            view(DrawViewKind::LayerStack, 0.71, 0.62),
            view(notes, 0.25, 0.80),
        ],
        _ => vec![
            view(DrawViewKind::Assembly { bottom: false }, 0.25, 0.40),
            view(DrawViewKind::Fabrication, 0.70, 0.40),
            view(bom, 0.25, 0.78),
            view(DrawViewKind::DrillTable, 0.70, 0.78),
            view(balloons, 0.25, 0.40),
            view(notes, 0.25, 0.94),
        ],
    };
    let title_block = ["Title", "Project", "Rev", "Date", "Drawn By", "Document"]
        .iter()
        .map(|k| (k.to_string(), if *k == "Rev" { "A".to_string() } else { String::new() }))
        .collect();
    let sheet = DrawingSheet {
        paper: paper.into(),
        width: Nm::from_mm(w),
        height: Nm::from_mm(h),
        landscape: true,
        title_block,
    };
    Some(Drawing {
        sheets: vec![(sheet, views, vec![])],
        origin: None,
    })
}

fn is_board_kind(k: &DrawViewKind) -> bool {
    matches!(
        k,
        DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication | DrawViewKind::Isometric | DrawViewKind::Section { .. }
    )
}

/// Puts template `t` into drawing `d`: its sheets (views and annotations) replace the drawing's
/// sheets. Views point at board `board` (document id; 0 = the project's first board), and board
/// views are fitted to it. The title block keeps the drawing's own fields when it has any; otherwise
/// the template's are used, with the project, the date and the board filled in.
pub fn apply_template(project: &Project, d: &mut Drawing, t: &Drawing, board: u64) {
    let env = Env { ws: None, project };
    let board_id = board_doc_id(&env, board);
    let pcb = env.board(board_id);
    let board_name = pcb.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
    let own_block = d.sheets.first().map(|s| s.0.title_block.clone()).filter(|tb| !tb.is_empty());
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut sheets = t.sheets.clone();
    for (sheet, views, _) in sheets.iter_mut() {
        sheet.title_block = match &own_block {
            Some(tb) => tb.clone(),
            None => sheet
                .title_block
                .iter()
                .map(|(k, v)| {
                    let value = match (k.as_str(), v.is_empty()) {
                        ("Project", true) => stem(&project.name),
                        ("Date", true) => date.clone(),
                        ("Title", true) => format!("{board_name} assembly and fabrication"),
                        _ => v.clone(),
                    };
                    (k.clone(), value)
                })
                .collect(),
        };
        let (w, h) = (sheet.width.mm64(), sheet.height.mm64());
        let scale = pcb.as_ref().map(|(p, _)| fit_scale(p, w * 0.34, h * 0.4) as f32);
        for v in views.iter_mut() {
            v.board = board_id;
            if let (true, Some(s)) = (is_board_kind(&v.kind), scale) {
                v.scale = s;
            }
        }
    }
    d.sheets = sheets;
}

// ---------------------------------------------------------------- layout cache

/// Key of the layout of sheet `sheet` of `drawing`: the sheet's own content, the sheet count, the
/// project name, and every document a layout can read: a board (its edit counter `board_gen`), a
/// schematic (the BOM), a stack-up, and the variants. A layout is reused while its key is the same.
pub fn sheet_key(ws: &Workspace, project: &Project, drawing: &Drawing, sheet: usize, board_gen: &dyn Fn(u64) -> u64) -> u64 {
    let mut h = DefaultHasher::new();
    sheet.hash(&mut h);
    drawing.sheets.len().hash(&mut h);
    project.name.hash(&mut h);
    if let Some(s) = drawing.sheets.get(sheet) {
        serde_json::to_string(s).unwrap_or_default().hash(&mut h);
    }
    for p in &ws.projects {
        for d in &p.docs {
            d.id.hash(&mut h);
            d.name.hash(&mut h);
            match &d.kind {
                DocKind::Pcb(_) => board_gen(d.id).hash(&mut h),
                DocKind::Sheet(s) => serde_json::to_string(s).unwrap_or_default().hash(&mut h),
                DocKind::Stackup(s) => serde_json::to_string(s).unwrap_or_default().hash(&mut h),
                _ => {}
            }
        }
    }
    serde_json::to_string(&project.variant_defs).unwrap_or_default().hash(&mut h);
    h.finish()
}

/// The layout of the sheet drawn last, kept while its key is unchanged (see `sheet_key`).
#[derive(Clone, Default)]
pub struct LayoutCache {
    entry: Option<(usize, u64, Layout)>,
    builds: usize,
}

impl LayoutCache {
    /// The layout of `sheet` for `key`: the kept one when both match, else a new one from `build`.
    /// None when `build` gives none (and the kept layout stays).
    pub fn get(&mut self, sheet: usize, key: u64, build: impl FnOnce() -> Option<Layout>) -> Option<&Layout> {
        let hit = matches!(&self.entry, Some((s, k, _)) if *s == sheet && *k == key);
        if !hit {
            let layout = build()?;
            self.builds += 1;
            self.entry = Some((sheet, key, layout));
        }
        self.entry.as_ref().map(|e| &e.2)
    }

    /// How many layouts have been built (not counting the kept ones).
    pub fn builds(&self) -> usize {
        self.builds
    }
}

// ---------------------------------------------------------------- default drawing

/// The default drawing of a board of `project` (`board_doc` = document id; 0 = the first board):
/// one A3 landscape sheet with the assembly (top), the fabrication view, the drill table, the
/// layer stack and the notes. Board views share one scale that fits them on the sheet; the tables
/// and the notes sit in a row under them.
pub fn default_drawing(project: &Project, board_doc: u64) -> Drawing {
    let env = Env { ws: None, project };
    let board = env.board(board_doc);
    let board_name = board.as_ref().map(|(_, n)| n.clone()).unwrap_or_else(|| stem(&project.name));
    let board_id = if board_doc != 0 {
        board_doc
    } else {
        project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id).unwrap_or(0)
    };
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let sheet = DrawingSheet {
        title_block: vec![
            ("Title".into(), format!("{board_name} assembly and fabrication")),
            ("Project".into(), stem(&project.name)),
            ("Rev".into(), "A".into()),
            ("Date".into(), date),
            ("Drawn By".into(), String::new()),
            ("Document".into(), String::new()),
        ],
        ..DrawingSheet::default()
    };
    let scale = board.as_ref().map(|(pcb, _)| fit_scale(pcb, 150.0, 75.0)).unwrap_or(1.0) as f32;
    let mut views = vec![
        DrawView {
            kind: DrawViewKind::Assembly { bottom: false },
            board: board_id,
            at: pt_of([115.0, 90.0]),
            scale,
            title: String::new(),
        },
        DrawView {
            kind: DrawViewKind::Fabrication,
            board: board_id,
            at: pt_of([315.0, 90.0]),
            scale,
            title: String::new(),
        },
    ];
    let row = [
        DrawViewKind::DrillTable,
        DrawViewKind::LayerStack,
        DrawViewKind::Notes {
            text: "Dimensions in millimetres. Tolerances +/-0.1 mm unless noted. Remove burrs and sharp edges. Surface finish and stack-up as in the layer stack view.".into(),
        },
    ];
    // Row of tables under the board views: each is centred on its own measured size.
    let top = 165.0;
    let mut cursor = 20.0;
    for kind in row {
        let v = DrawView {
            kind,
            board: board_id,
            at: [Nm::ZERO; 2],
            scale: 1.0,
            title: String::new(),
        };
        let (_, half) = place_view(&env, &v, [0.0, 0.0], &[], 0);
        let at = [cursor + half[0], top + half[1]];
        views.push(DrawView { at: pt_of(at), ..v });
        cursor += 2.0 * half[0] + 12.0;
    }
    Drawing {
        sheets: vec![(sheet, views, vec![])],
        origin: None,
    }
}

/// A new drawing with one empty A3 landscape sheet (no views).
pub fn empty_drawing() -> Drawing {
    Drawing {
        sheets: vec![(DrawingSheet::default(), vec![], vec![])],
        origin: None,
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> (Workspace, u64) {
        let ws = demo_workspace();
        let board = ws.projects[1].docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap().id;
        (ws, board)
    }

    #[test]
    fn default_drawing_has_the_expected_views_on_a3_landscape() {
        let (ws, board) = demo();
        let d = default_drawing(&ws.projects[1], board);
        assert_eq!(d.sheets.len(), 1);
        let (sheet, views, _) = &d.sheets[0];
        assert_eq!((sheet.paper.as_str(), sheet.width.mm64(), sheet.height.mm64()), ("A3", 420.0, 297.0));
        assert!(sheet.landscape);
        let kinds: Vec<&DrawViewKind> = views.iter().map(|v| &v.kind).collect();
        assert!(kinds.contains(&&DrawViewKind::Assembly { bottom: false }));
        assert!(kinds.contains(&&DrawViewKind::Fabrication));
        assert!(kinds.contains(&&DrawViewKind::DrillTable));
        assert!(kinds.contains(&&DrawViewKind::LayerStack));
        assert!(views.iter().any(|v| matches!(v.kind, DrawViewKind::Notes { .. })));
        assert_eq!(views.len(), 5);
        assert!(views.iter().all(|v| v.board == board));
        assert!(views.iter().all(|v| v.scale > 0.0));
    }

    #[test]
    fn default_drawing_lays_out_inside_the_sheet() {
        let (ws, board) = demo();
        let d = default_drawing(&ws.projects[1], board);
        let layout = sheet_layout(&ws, &ws.projects[1], &d, 0).unwrap();
        assert_eq!(layout.bounds.len(), 5);
        for b in &layout.bounds {
            assert!(b[0][0] >= 0.0 && b[0][1] >= 0.0, "view starts inside the sheet: {b:?}");
            assert!(b[1][0] <= 420.0 && b[1][1] <= 297.0, "view ends inside the sheet: {b:?}");
        }
    }

    #[test]
    fn pdf_starts_with_pdf_header_and_has_board_outline_paths() {
        let (ws, board) = demo();
        let d = default_drawing(&ws.projects[1], board);
        let bytes = print_pdf(&ws, &ws.projects[1], &d);
        assert!(bytes.starts_with(b"%PDF"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(" l\n"), "path segments are written");
        let layout = sheet_layout(&ws, &ws.projects[1], &d, 0).unwrap();
        let outlines = layout
            .page
            .prims
            .iter()
            .filter(|p| matches!(p, Prim::Polyline { closed: true, width, .. } if (*width - 0.25).abs() < 1e-9))
            .count();
        assert!(outlines > 0, "board outlines ({outlines})");
    }

    #[test]
    fn svg_of_a_sheet_is_a_document_and_a_missing_sheet_is_empty() {
        let (ws, board) = demo();
        let d = default_drawing(&ws.projects[1], board);
        let s = print_svg(&ws, &ws.projects[1], &d, 0);
        assert!(s.starts_with("<?xml") && s.contains("<svg") && s.contains("width=\"420"));
        assert!(print_svg(&ws, &ws.projects[1], &d, 3).is_empty());
    }

    #[test]
    fn dimension_text_is_the_board_length_not_the_sheet_length() {
        let (ws, board) = demo();
        let mut d = empty_drawing();
        let v = DrawView {
            kind: DrawViewKind::Assembly { bottom: false },
            board,
            at: pt_of([200.0, 100.0]),
            scale: 2.0,
            title: String::new(),
        };
        d.sheets[0].1.push(v);
        // 25 mm on the board is 50 mm on the sheet at scale 2: the text must still say 25.00 mm.
        d.sheets[0].2.push(DrawAnnotation::Dimension {
            view: 0,
            a: pt_of([0.0, 0.0]),
            b: pt_of([25.0, 0.0]),
            offset: Nm::from_mm(5.0),
        });
        let layout = sheet_layout(&ws, &ws.projects[1], &d, 0).unwrap();
        let texts: Vec<&str> = layout
            .page
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"25.00 mm"), "dimension shows the board length: {texts:?}");
        assert_eq!(dimension_text(25.0), "25.00 mm");
        assert_eq!(dimension_text(0.1234), "0.12 mm");
    }

    #[test]
    fn scale_text_reads_both_ways() {
        assert_eq!(scale_text(2.0), "2.00:1");
        assert_eq!(scale_text(0.5), "1:2.00");
    }

    #[test]
    fn title_block_gets_the_sheet_number() {
        let (ws, board) = demo();
        let d = default_drawing(&ws.projects[1], board);
        let layout = sheet_layout(&ws, &ws.projects[1], &d, 0).unwrap();
        assert!(layout.page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "1 of 1")));
    }
}

#[cfg(test)]
mod tests_g11 {
    use super::*;

    fn demo() -> (Workspace, u64) {
        let ws = demo_workspace();
        let board = ws.projects[1].docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap().id;
        (ws, board)
    }

    fn board_of(ws: &Workspace, board: u64) -> &Pcb {
        match &ws.projects[1].docs.iter().find(|d| d.id == board).unwrap().kind {
            DocKind::Pcb(p) => p,
            _ => panic!("pcb"),
        }
    }

    /// Board centre in board mm.
    fn centre(ws: &Workspace, board: u64) -> [f64; 2] {
        let (lo, hi) = bbox(&board_poly(board_of(ws, board)));
        [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]
    }

    /// An empty drawing with one top assembly view at (100, 100) mm, scale 2.
    fn one_view(board: u64) -> Drawing {
        let mut d = empty_drawing();
        d.sheets[0].1.push(DrawView {
            kind: DrawViewKind::Assembly { bottom: false },
            board,
            at: pt_of([100.0, 100.0]),
            scale: 2.0,
            title: String::new(),
        });
        d
    }

    fn area(p: &[[f64; 2]]) -> f64 {
        let n = p.len();
        (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum::<f64>().abs() / 2.0
    }

    #[test]
    fn annotation_hit_and_move() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let d = one_view(board);
        let views = &d.sheets[0].1;
        let text = DrawAnnotation::Text {
            at: pt_of([20.0, 20.0]),
            text: "Rev A".into(),
            height: Nm::from_mm(3.0),
        };
        assert!(annotation_hit(&ws, project, views, &text, [21.0, 21.5], 0.5), "inside the text box");
        assert!(!annotation_hit(&ws, project, views, &text, [60.0, 60.0], 0.5), "far away");
        let line = DrawAnnotation::Line {
            a: pt_of([10.0, 50.0]),
            b: pt_of([50.0, 50.0]),
            width: Nm::from_mm(0.3),
        };
        assert!(annotation_hit(&ws, project, views, &line, [30.0, 50.3], 0.5), "on the line");
        assert!(!annotation_hit(&ws, project, views, &line, [30.0, 52.0], 0.5), "2 mm off the line");
        let mut moved = text.clone();
        move_annotation(&ws, project, views, &mut moved, [5.0, 2.0]);
        assert_eq!(
            moved,
            DrawAnnotation::Text {
                at: pt_of([25.0, 22.0]),
                text: "Rev A".into(),
                height: Nm::from_mm(3.0)
            }
        );
        assert!(annotation_hit(&ws, project, views, &moved, [26.0, 23.0], 0.5));
        assert!(!annotation_hit(&ws, project, views, &moved, [21.0, 21.5], 0.5), "the old place is free");
    }

    #[test]
    fn dimension_slides_along_its_normal_and_callout_moves_on_the_board() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let d = one_view(board);
        let views = &d.sheets[0].1;
        // Measured segment (0,0)-(10,0) at scale 2 runs along +x, so its normal is +y.
        let mut dim = DrawAnnotation::Dimension {
            view: 0,
            a: pt_of([0.0, 0.0]),
            b: pt_of([10.0, 0.0]),
            offset: Nm::from_mm(8.0),
        };
        move_annotation(&ws, project, views, &mut dim, [0.0, 3.0]);
        let DrawAnnotation::Dimension { offset, .. } = dim else { panic!("dimension") };
        assert!((offset.mm64() - 11.0).abs() < 1e-6, "offset grows by the normal move: {}", offset.mm64());
        // A callout's board point moves by the sheet distance divided by the view scale (2).
        let mut call = DrawAnnotation::Callout {
            view: 0,
            at: pt_of([5.0, 5.0]),
            text: "x".into(),
        };
        move_annotation(&ws, project, views, &mut call, [4.0, 0.0]);
        let DrawAnnotation::Callout { at, .. } = call else { panic!("callout") };
        assert!((at[0].mm64() - 7.0).abs() < 1e-6 && (at[1].mm64() - 5.0).abs() < 1e-6, "{at:?}");
    }

    #[test]
    fn balloon_numbers_follow_the_bom_rows() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let mut d = one_view(board);
        let pcb = board_of(&ws, board);
        let balloons = bom_balloons(&ws, project, &d.sheets[0].1, 0, "");
        let rows = crate::output::bom::bom(project, None);
        let on_top = |row: &crate::output::bom::BomLine| {
            row.designators
                .iter()
                .any(|dsg| pcb.footprints.iter().any(|f| &f.designator == dsg && !f.bottom))
        };
        assert!(!balloons.is_empty(), "the demo board has parts on top");
        let mut nos: Vec<usize> = balloons.iter().map(|b| b.no).collect();
        for b in &balloons {
            assert!(b.no >= 1 && b.no <= rows.len(), "balloon {} is a BOM row", b.no);
            assert!(on_top(&rows[b.no - 1]), "balloon {} numbers a row with a top part", b.no);
        }
        let expected: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| on_top(r)).map(|(i, _)| i + 1).collect();
        nos.sort();
        assert_eq!(nos, expected, "one balloon per top BOM row, numbered as the rows");
        // The balloon numbers are drawn on the sheet.
        d.sheets[0].1.push(DrawView {
            kind: DrawViewKind::BomBalloons {
                view: 0,
                variant: String::new(),
            },
            board,
            at: [Nm::ZERO; 2],
            scale: 1.0,
            title: String::new(),
        });
        let layout = sheet_layout(&ws, project, &d, 0).unwrap();
        let texts: Vec<&str> = layout
            .page
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        for n in &expected {
            assert!(texts.contains(&n.to_string().as_str()), "balloon {n} is drawn");
        }
        // The balloon view is a view of the sheet with its title.
        assert_eq!(layout.bounds.len(), 2);
        assert!(texts.contains(&"Balloons"));
    }

    #[test]
    fn detail_scale_and_the_source_circle() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let mut d = one_view(board);
        let c = centre(&ws, board);
        d.sheets[0].1.push(DrawView {
            kind: DrawViewKind::Detail {
                view: 0,
                center: pt_of(c),
                radius: Nm::from_mm(20.0),
                scale: 6.0,
            },
            board,
            at: pt_of([300.0, 150.0]),
            scale: 1.0,
            title: String::new(),
        });
        let layout = sheet_layout(&ws, project, &d, 0).unwrap();
        // The source circle: the 20 mm circle at the detail's scale, on the source view (scale 2).
        let want_r = 20.0 / 6.0 * 2.0;
        let on_source = layout
            .page
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Circle { c, r, .. } if (c[0] - 100.0).abs() < 1e-6 && (c[1] - 100.0).abs() < 1e-6 && (r - want_r).abs() < 1e-6));
        assert!(on_source, "source circle r = {want_r}");
        // The detail's own circle.
        let own = layout
            .page
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Circle { c, r, .. } if (c[0] - 300.0).abs() < 1e-6 && (r - 20.0).abs() < 1e-6));
        assert!(own, "detail circle");
        // Its letter is on the source view and its title says the detail is A.
        assert!(layout.page.prims.iter().any(|p| matches!(p, Prim::Text { text, .. } if text == "A")));
        assert!(layout
            .page
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text.starts_with("Detail A"))));
        // The content is magnified: the board outline seen in the detail is longer than at scale 2.
        let detail_lines = layout
            .page
            .prims
            .iter()
            .filter(|p| matches!(p, Prim::Line { a, b, .. } if dist(*a, [300.0, 150.0]) <= 20.0 + 1e-6 && dist(*b, [300.0, 150.0]) <= 20.0 + 1e-6))
            .count();
        assert!(detail_lines > 0, "the detail shows lines inside its circle");
    }

    #[test]
    fn clip_cuts_lines_and_fills_to_the_disk() {
        let square = vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        let prims = vec![
            Prim::Line {
                a: [-10.0, 0.0],
                b: [10.0, 0.0],
                width: 0.1,
                color: [0, 0, 0],
            },
            Prim::Polygon { pts: square, color: [0, 0, 0] },
            Prim::Text {
                pos: [20.0, 0.0],
                text: "out".into(),
                size: 2.0,
                color: [0, 0, 0],
                anchor: 0,
                rot: 0.0,
            },
        ];
        let out = clip_prims(&prims, [0.0, 0.0], 5.0);
        assert_eq!(out.len(), 2, "the text outside is dropped");
        let Prim::Line { a, b, .. } = &out[0] else { panic!("line first") };
        assert!((a[0].abs() - 5.0).abs() < 1e-9 && (b[0].abs() - 5.0).abs() < 1e-9, "line cut to the disk");
        let Prim::Polygon { pts, .. } = &out[1] else { panic!("polygon") };
        // Area of the 96-sided disk of radius 5: 96/2 * 25 * sin(2 pi / 96).
        let disk = 48.0 * 25.0 * (std::f64::consts::TAU / 96.0).sin();
        assert!((area(pts) - disk).abs() < 1e-6, "area {} vs {disk}", area(pts));
    }

    #[test]
    fn section_ends_round_trip_through_the_sheet() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let c = centre(&ws, board);
        let mut d = one_view(board);
        d.sheets[0].1.push(DrawView {
            kind: DrawViewKind::Section {
                a: pt_of([c[0] - 5.0, c[1]]),
                b: pt_of([c[0] + 5.0, c[1]]),
            },
            board,
            at: pt_of([300.0, 200.0]),
            scale: 1.0,
            title: String::new(),
        });
        let (p, q) = section_line(&ws, project, &d.sheets[0].1, 1).expect("the section has a source view");
        let back = section_point(&ws, project, &d.sheets[0].1, 1, p).unwrap();
        assert!((back[0].mm64() - (c[0] - 5.0)).abs() < 1e-6 && (back[1].mm64() - c[1]).abs() < 1e-6);
        let back_q = section_point(&ws, project, &d.sheets[0].1, 1, q).unwrap();
        assert!((back_q[0].mm64() - (c[0] + 5.0)).abs() < 1e-6);
        // Moving an end by 4 mm on the sheet moves it 4 / scale (2) on the board.
        let moved = section_point(&ws, project, &d.sheets[0].1, 1, [p[0] + 4.0, p[1]]).unwrap();
        assert!((moved[0].mm64() - (c[0] - 5.0 + 2.0)).abs() < 1e-6, "{}", moved[0].mm64());
    }

    #[test]
    fn template_applies_to_a_board_and_fits_it() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        for name in TEMPLATE_NAMES {
            assert!(template_drawing(name).is_some(), "{name}");
        }
        assert!(template_drawing("nope").is_none());
        let t = template_drawing("Assembly+Fab A2").unwrap();
        let mut d = empty_drawing();
        apply_template(project, &mut d, &t, board);
        assert_eq!(d.sheets.len(), 1);
        assert_eq!(d.sheets[0].0.paper, "A2");
        assert_eq!(d.sheets[0].1.len(), 6);
        let fit = fit_scale(board_of(&ws, board), 594.0 * 0.34, 420.0 * 0.4) as f32;
        for v in &d.sheets[0].1 {
            assert_eq!(v.board, board, "every view points at the chosen board");
            if matches!(v.kind, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication) {
                assert!((v.scale - fit).abs() < 1e-6, "board views are fitted");
            }
        }
        let layout = sheet_layout(&ws, project, &d, 0).unwrap();
        assert_eq!(layout.bounds.len(), 6);
        // Applying keeps the drawing's own title block when it has one.
        let mut own = empty_drawing();
        own.sheets[0].0.title_block = vec![("Title".into(), "Mine".into())];
        apply_template(project, &mut own, &t, board);
        assert_eq!(own.sheets[0].0.title_block, vec![("Title".to_string(), "Mine".to_string())]);
    }

    #[test]
    fn layout_cache_is_invalidated_by_its_inputs() {
        let (ws, board) = demo();
        let project = &ws.projects[1];
        let d = one_view(board);
        let gens = |g: u64| move |id: u64| if id == board { g } else { 0 };
        let k1 = sheet_key(&ws, project, &d, 0, &gens(1));
        assert_eq!(k1, sheet_key(&ws, project, &d, 0, &gens(1)), "same inputs, same key");
        let mut cache = LayoutCache::default();
        assert!(cache.get(0, k1, || sheet_layout(&ws, project, &d, 0)).is_some());
        assert!(cache.get(0, k1, || sheet_layout(&ws, project, &d, 0)).is_some());
        assert_eq!(cache.builds(), 1, "a second frame reuses the layout");
        // A board edit (its counter moves) builds again.
        let k2 = sheet_key(&ws, project, &d, 0, &gens(2));
        assert_ne!(k1, k2);
        cache.get(0, k2, || sheet_layout(&ws, project, &d, 0));
        assert_eq!(cache.builds(), 2);
        // A change of a view parameter builds again.
        let mut d2 = d.clone();
        d2.sheets[0].1[0].scale = 3.0;
        let k3 = sheet_key(&ws, project, &d2, 0, &gens(2));
        assert_ne!(k2, k3);
        cache.get(0, k3, || sheet_layout(&ws, project, &d2, 0));
        assert_eq!(cache.builds(), 3);
        // A different sheet does not reuse the layout of sheet 0.
        let k4 = sheet_key(&ws, project, &d2, 0, &gens(2));
        cache.get(1, k4, || sheet_layout(&ws, project, &d2, 0));
        assert_eq!(cache.builds(), 4);
    }

    #[test]
    fn removing_a_view_takes_its_balloons_and_renumbers_the_rest() {
        let mut d = empty_drawing();
        let s = &mut d.sheets[0];
        let at = [Nm::ZERO; 2];
        let v = |kind| DrawView {
            kind,
            board: 1,
            at,
            scale: 1.0,
            title: String::new(),
        };
        s.1 = vec![
            v(DrawViewKind::Assembly { bottom: false }),
            v(DrawViewKind::Fabrication),
            v(DrawViewKind::BomBalloons {
                view: 0,
                variant: String::new(),
            }),
            v(DrawViewKind::Detail {
                view: 1,
                center: at,
                radius: Nm::from_mm(5.0),
                scale: 2.0,
            }),
        ];
        s.2 = vec![
            DrawAnnotation::Dimension {
                view: 1,
                a: at,
                b: at,
                offset: Nm::ZERO,
            },
            DrawAnnotation::Callout { view: 3, at, text: "x".into() },
        ];
        remove_view(&mut d.sheets[0], 0);
        let views = &d.sheets[0].1;
        assert_eq!(views.len(), 2, "the balloons of the removed view go");
        assert!(matches!(views[0].kind, DrawViewKind::Fabrication));
        assert_eq!(views[1].kind.source_view(), Some(0), "the detail follows its source to index 0");
        let anns = &d.sheets[0].2;
        assert!(matches!(anns[0], DrawAnnotation::Dimension { view: 0, .. }));
        assert!(matches!(anns[1], DrawAnnotation::Callout { view: 1, .. }));
    }

    #[test]
    fn new_view_kinds_round_trip_and_old_saves_still_read() {
        for k in [
            DrawViewKind::BomBalloons { view: 2, variant: "V1".into() },
            DrawViewKind::Detail {
                view: 0,
                center: pt_of([1.0, 2.0]),
                radius: Nm::from_mm(5.0),
                scale: 4.0,
            },
        ] {
            let j = serde_json::to_string(&k).unwrap();
            let back: DrawViewKind = serde_json::from_str(&j).unwrap();
            assert_eq!(back, k);
        }
        let old: DrawViewKind = serde_json::from_str(r#"{"BomBalloons":{"view":1}}"#).unwrap();
        assert_eq!(
            old,
            DrawViewKind::BomBalloons {
                view: 1,
                variant: String::new()
            }
        );
        let asm: DrawViewKind = serde_json::from_str(r#"{"Assembly":{"bottom":true}}"#).unwrap();
        assert_eq!(asm, DrawViewKind::Assembly { bottom: true });
    }
}
