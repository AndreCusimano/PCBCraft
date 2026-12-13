//! Drill documentation: the drill table as data (one row per tool of each drill file), as
//! CSV and as text, and the drill drawing: a Gerber layer with a symbol per tool at each hole, the
//! board outline, and the table as stroke text under the board. Rows and drawing follow the file and
//! tool order of `excellon::plan`, so the tool numbers match the drill files.
//!
//! Symbols are per row of the table (the cycle is circle, cross, square, x), so a tool keeps its
//! symbol inside one drawing. The drawing is a Gerber X2 file with `FileFunction,Drillmap`.

use crate::model::{Layer, OutFile, Pcb};
use crate::output::excellon::{self, role_plated, Role};
use crate::output::gerber;
use crate::output::stroke_font::{self, Anchor};
use crate::units::NM_PER_MM;

/// Symbols of the drill drawing, one per table row (cycled).
pub const SYMBOLS: [&str; 4] = ["circle", "cross", "square", "x"];

/// Height of the table text and the line pitch, in millimetres.
const TEXT_H: f64 = 1.2;
const LINE_PITCH: f64 = 2.0;
/// Pen widths in millimetres: symbols and outline, and text.
const SYMBOL_PEN: f64 = 0.1;
const TEXT_PEN: f64 = 0.12;

/// One tool of one drill file.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Drill file the tool is in.
    pub file: String,
    /// Tool number in that file (T1 = smallest diameter).
    pub tool: usize,
    pub dia_mm: f64,
    /// Plated (through, blind, buried, micro); false for non-plated and back-drill.
    pub plated: bool,
    /// Layers the file covers, e.g. "Top-Bottom" or "Top to Mid2" for a back-drill.
    pub span: String,
    /// Holes of the tool (a routed slot counts once).
    pub holes: usize,
    /// Routed slots among `holes`.
    pub slots: usize,
    /// Symbol of the tool in the drill drawing.
    pub symbol: &'static str,
    /// Plus and minus tolerance of the finished diameter in mm (zeros = none).
    pub tol_mm: [f64; 2],
    /// Drilled after assembly (the file is a separate one, and the table and drawing say so).
    pub after: bool,
}

/// Note added to the file name of holes drilled after assembly.
pub const AFTER_NOTE: &str = "Drilled after assembly";

/// The file name line of a table group, with the after-assembly note when it applies.
fn file_title(r: &Row) -> String {
    if r.after {
        format!("{} ({AFTER_NOTE})", r.file)
    } else {
        r.file.clone()
    }
}

/// Text of a tolerance for the tables: "+0.100/-0.050" (mm), or "" when there is none.
fn tol_text(t: [f64; 2]) -> String {
    if t == [0.0, 0.0] {
        String::new()
    } else {
        format!("+{:.3}/-{:.3}", t[0], t[1])
    }
}

/// The drill table of the board: one row per tool of each drill file, in file order.
pub fn rows(pcb: &Pcb, prefix: &str) -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    for f in excellon::plan(pcb, prefix) {
        let plated = role_plated(f.role);
        let after = matches!(f.role, Role::AfterAssembly { .. });
        for (i, ((dia, tol), shots)) in f.tools.iter().enumerate() {
            let symbol = SYMBOLS[out.len() % SYMBOLS.len()];
            out.push(Row {
                file: f.name.clone(),
                tool: i + 1,
                dia_mm: *dia as f64 / NM_PER_MM,
                plated,
                span: f.span_text.clone(),
                holes: shots.len(),
                slots: shots.iter().filter(|s| s.end.is_some()).count(),
                symbol,
                tol_mm: [tol[0] as f64 / NM_PER_MM, tol[1] as f64 / NM_PER_MM],
                after,
            });
        }
    }
    out
}

/// Text of one table row, the same in the drawing and in `table_text`.
fn row_line(r: &Row) -> String {
    let tol = tol_text(r.tol_mm);
    let tol = if tol.is_empty() { String::new() } else { format!(" tol {tol}") };
    format!(
        "T{} {:.3} {} {} {} {}{}",
        r.tool,
        r.dia_mm,
        if r.plated { "PTH" } else { "NPTH" },
        r.holes,
        r.slots,
        r.span,
        tol
    )
}

/// The table as CSV: one line per tool, with a header line.
pub fn table_csv(rows: &[Row]) -> String {
    let mut s = String::from("File,Tool,Diameter (mm),Plated,Span,Holes,Slots,Symbol,Tolerance (mm),When\n");
    for r in rows {
        s.push_str(&format!(
            "{},T{},{:.3},{},{},{},{},{},{},{}\n",
            csv_field(&r.file),
            r.tool,
            r.dia_mm,
            if r.plated { "Yes" } else { "No" },
            csv_field(&r.span),
            r.holes,
            r.slots,
            r.symbol,
            tol_text(r.tol_mm),
            if r.after { AFTER_NOTE } else { "Drilled with the board" }
        ));
    }
    s
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// The table as plain text, grouped by drill file.
pub fn table_text(rows: &[Row]) -> String {
    let mut s = String::from("TOOL DIA(MM) TYPE HOLES SLOTS SPAN\n");
    let mut last = "";
    for r in rows {
        if r.file != last {
            s.push_str(&format!("\n{}\n", file_title(r)));
            last = &r.file;
        }
        s.push_str(&row_line(r));
        s.push('\n');
    }
    s
}

/// Drill documentation files of a board (the table as CSV and the drill drawing as Gerber); empty when
/// the board has no holes.
pub fn files(pcb: &Pcb, prefix: &str) -> Vec<OutFile> {
    let rows = rows(pcb, prefix);
    if rows.is_empty() {
        return vec![];
    }
    let stamp = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    vec![
        OutFile {
            name: format!("{prefix}-DrillTable.csv"),
            bytes: table_csv(&rows).into_bytes(),
        },
        OutFile {
            name: gerber::file_name(prefix, Some(Layer::DrillDrawing)),
            bytes: drawing(pcb, prefix, &stamp).into_bytes(),
        },
    ]
}

/// Millimetres to output nanometres (integers for the 4.6 format).
fn nm(p: [f64; 2]) -> [i64; 2] {
    [(p[0] * NM_PER_MM).round() as i64, (p[1] * NM_PER_MM).round() as i64]
}

/// A polyline (or a closed ring) as a move and draws. The current aperture is the pen.
fn path(b: &mut String, pts: &[[f64; 2]], closed: bool) {
    if pts.len() < 2 {
        return;
    }
    for (i, p) in pts.iter().enumerate() {
        let q = nm(*p);
        let op = if i == 0 { "D02" } else { "D01" };
        b.push_str(&format!("X{}Y{}{op}*\n", q[0], q[1]));
    }
    if closed {
        let q = nm(pts[0]);
        b.push_str(&format!("X{}Y{}D01*\n", q[0], q[1]));
    }
}

/// One symbol of a tool, centred at `c` with half-size `r` (millimetres).
fn symbol(b: &mut String, kind: &str, c: [f64; 2], r: f64) {
    let [x, y] = c;
    match kind {
        "cross" => {
            path(b, &[[x - r, y], [x + r, y]], false);
            path(b, &[[x, y - r], [x, y + r]], false);
        }
        "square" => path(b, &[[x - r, y - r], [x + r, y - r], [x + r, y + r], [x - r, y + r]], true),
        "x" => {
            path(b, &[[x - r, y - r], [x + r, y + r]], false);
            path(b, &[[x - r, y + r], [x + r, y - r]], false);
        }
        _ => {
            let ring: Vec<[f64; 2]> = (0..24)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / 24.0;
                    [x + r * a.cos(), y + r * a.sin()]
                })
                .collect();
            path(b, &ring, true);
        }
    }
}

/// Stroke text with its left end at `at` (millimetres, y up).
fn text(b: &mut String, s: &str, at: [f64; 2]) {
    for line in stroke_font::text_strokes(s, TEXT_H, at, Anchor::Left) {
        path(b, &line, false);
    }
}

/// The drill drawing as a Gerber file. Output frame: x = board x, y = board height - board y, in mm.
/// The board outline is drawn, a symbol at every hole (slots at both ends), and the table below the
/// board, a file name line before each file's tools and each row starting with its symbol.
pub fn drawing(pcb: &Pcb, prefix: &str, stamp: &str) -> String {
    let rows = rows(pcb, prefix);
    let h = pcb.board_max().1.mm64();
    let mut b = String::new();
    b.push_str("D10*\n");
    let outline: Vec<[f64; 2]> = pcb.board_polygon().iter().map(|p| [p[0].mm64(), h - p[1].mm64()]).collect();
    path(&mut b, &outline, true);

    // Holes: one symbol per tool, in the same order as the rows.
    let mut idx = 0;
    for f in excellon::plan(pcb, prefix) {
        for ((dia, _), shots) in &f.tools {
            let kind = SYMBOLS[idx % SYMBOLS.len()];
            idx += 1;
            let r = (*dia as f64 / NM_PER_MM / 2.0 + 0.25).max(0.3);
            for s in shots {
                symbol(&mut b, kind, [s.x as f64 / NM_PER_MM, s.y as f64 / NM_PER_MM], r);
                if let Some((x2, y2)) = s.end {
                    symbol(&mut b, kind, [x2 as f64 / NM_PER_MM, y2 as f64 / NM_PER_MM], r);
                }
            }
        }
    }

    // Table under the board.
    b.push_str("D11*\n");
    let mut y = -4.0;
    text(&mut b, "DRILL TABLE", [0.0, y]);
    y -= LINE_PITCH * 1.5;
    text(&mut b, "TOOL DIA(MM) TYPE HOLES SLOTS SPAN", [0.0, y]);
    y -= LINE_PITCH;
    let mut last = "";
    for r in &rows {
        if r.file != last {
            y -= LINE_PITCH * 0.5;
            text(&mut b, &file_title(r), [0.0, y]);
            y -= LINE_PITCH;
            last = &r.file;
        }
        b.push_str("D10*\n");
        symbol(&mut b, r.symbol, [-2.0, y + TEXT_H * 0.4], 0.45);
        b.push_str("D11*\n");
        text(&mut b, &row_line(r), [0.0, y]);
        y -= LINE_PITCH;
    }

    let mut s = String::new();
    s.push_str("G04 PCBCraft drill drawing*\n");
    s.push_str(&format!("%TF.GenerationSoftware,PCBCraft,PCBCraft,{}*%\n", env!("CARGO_PKG_VERSION")));
    s.push_str(&format!("%TF.CreationDate,{stamp}*%\n"));
    s.push_str("%TF.FileFunction,Drillmap*%\n");
    s.push_str("%TF.FilePolarity,Positive*%\n");
    s.push_str("%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG75*\nG01*\n");
    s.push_str(&format!("%ADD10C,{SYMBOL_PEN:.6}*%\n%ADD11C,{TEXT_PEN:.6}*%\n"));
    s.push_str(&b);
    s.push_str("M02*\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, BackDrill, DrillPair, Stackup, Via};
    use crate::units::Nm;

    fn four_layer() -> Pcb {
        let mut stack = Stackup::with_copper_layers(4);
        stack.drill_pairs = vec![
            DrillPair {
                from: Layer::Top,
                to: Layer::Bottom,
                laser: false,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Top,
                to: Layer::Mid(1),
                laser: true,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Mid(1),
                to: Layer::Mid(2),
                laser: false,
                backdrill: false,
            },
        ];
        let via = |x: f64, from: Layer, to: Layer, hole: f64| Via {
            pos: [Nm::from_mm(x), Nm::from_mm(10.0)],
            dia: Nm::from_mm(hole + 0.4),
            hole: Nm::from_mm(hole),
            from,
            to,
            ..Default::default()
        };
        let mut vias = vec![
            via(5.0, Layer::Top, Layer::Bottom, 0.3),
            via(15.0, Layer::Top, Layer::Mid(1), 0.1),
            via(25.0, Layer::Mid(1), Layer::Mid(2), 0.2),
        ];
        vias[0].backdrill = Some(BackDrill {
            from_top: true,
            keep_layer: Layer::Mid(2),
            dia: Nm::from_mm(0.6),
        });
        Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(20.0),
            stackup: stack,
            vias,
            ..Pcb::default()
        }
    }

    #[test]
    fn rows_follow_the_files_and_their_tools() {
        let r = rows(&four_layer(), "Board4");
        let names: Vec<(&str, usize)> = r.iter().map(|x| (x.file.as_str(), x.tool)).collect();
        assert_eq!(
            names,
            [
                ("Board4-PTH.drl", 1),
                ("Board4-Top-Mid1.drl", 1),
                ("Board4-Mid1-Mid2.drl", 1),
                ("Board4-backdrill-top.drl", 1)
            ]
        );
        assert!((r[3].dia_mm - 0.6).abs() < 1e-9 && !r[3].plated && r[3].span == "Top to Mid2", "{:?}", r[3]);
        assert!(r[0].plated && r[0].holes == 1 && r[0].span == "Top-Bottom", "{:?}", r[0]);
    }

    #[test]
    fn csv_has_a_header_and_one_line_per_tool() {
        let r = rows(&demo_pcb(), "DemoBoard");
        let csv = table_csv(&r);
        assert_eq!(csv.lines().count(), r.len() + 1);
        assert!(csv.starts_with("File,Tool,Diameter (mm),Plated,Span,Holes,Slots,Symbol,Tolerance (mm),When\n"));
        // The five plated tools take the symbols 0..4, so the NPTH tool (row 5) gets the second one.
        assert!(
            csv.contains("DemoBoard-NPTH.drl,T1,4.000,No,Top-Bottom,4,0,cross,,Drilled with the board\n"),
            "{csv}"
        );
    }

    #[test]
    fn slots_are_counted_separately() {
        use crate::model::{FootprintDef, PadDef, PadShape};
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(10.0),
            ..Pcb::default()
        };
        let pad = PadDef {
            number: "1".into(),
            pos: [Nm::from_mm(10.0), Nm::from_mm(5.0)],
            hole: Nm::from_mm(1.0),
            slot: Nm::from_mm(3.0),
            shape: PadShape::Slot,
            ..Default::default()
        };
        pcb.fp_defs.insert(
            "SLOT".into(),
            FootprintDef {
                layers: Default::default(),
                name: "SLOT".into(),
                pads: vec![pad],
                ..Default::default()
            },
        );
        pcb.footprints.push(crate::model::Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "SLOT".into(),
            designator: "H9".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        let r = rows(&pcb, "Slot");
        assert_eq!((r[0].holes, r[0].slots), (1, 1));
    }

    #[test]
    fn drawing_is_a_drillmap_with_the_table_text() {
        let s = drawing(&four_layer(), "Board4", "2026-11-11T00:00:00+00:00");
        assert!(s.contains("%TF.FileFunction,Drillmap*%"), "{s}");
        assert!(s.contains("%ADD10C,0.100000*%"));
        assert!(s.ends_with("M02*\n"));
        // Symbols and the table are drawn: more draws than the outline alone.
        assert!(s.matches("D01*").count() > 40, "{s}");
    }

    #[test]
    fn files_are_empty_for_a_board_without_holes() {
        let mut pcb = Pcb::default();
        pcb.vias.clear();
        assert!(files(&pcb, "Empty").is_empty());
        let f = files(&demo_pcb(), "DemoBoard");
        let names: Vec<&str> = f.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["DemoBoard-DrillTable.csv", "DemoBoard-DrillDrawing.gbr"]);
    }

    #[test]
    fn table_text_groups_by_file() {
        let t = table_text(&rows(&four_layer(), "Board4"));
        assert!(t.contains("\nBoard4-Top-Mid1.drl\nT1 0.100 PTH 1 0 Top-Mid1\n"), "{t}");
    }
}

#[cfg(test)]
mod hole_doc_tests {
    use super::*;
    use crate::model::{BoardHole, HoleFab, HoleShape, NetId, Pcb};
    use crate::units::Nm;

    #[test]
    fn after_assembly_rows_note_it_and_tolerance_is_listed() {
        let fab = HoleFab {
            plated: true,
            after_assembly: true,
            tol: [Nm::from_mm(0.1), Nm::from_mm(0.05)],
            ..Default::default()
        };
        let pcb = Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(30.0),
            holes: vec![BoardHole {
                shape: HoleShape::Round,
                fab,
                net: NetId::NONE,
                locked: false,
                pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
                diameter: Nm::from_mm(3.0),
            }],
            ..Pcb::default()
        };
        let r = rows(&pcb, "B");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].file, "B-PTH-AfterAssembly.drl");
        assert!(r[0].after && r[0].plated);
        let csv = table_csv(&r);
        assert!(csv.contains(",+0.100/-0.050,Drilled after assembly\n"), "{csv}");
        let text = table_text(&r);
        assert!(text.contains("B-PTH-AfterAssembly.drl (Drilled after assembly)"), "{text}");
        assert!(text.contains("tol +0.100/-0.050"), "{text}");
    }
}
