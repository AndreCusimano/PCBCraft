//! IDF 3.0 export: the board file `<board>.emn` (outline with thickness, drilled
//! holes, placements, keep-outs) and the library file `<board>.emp` (one electrical outline and height
//! per package, always in MM). Written from the public description of the Intermediate Data Format 3.0.
//!
//! Syntax written (`interop::idf` reads it back):
//! - `.HEADER` ... `.END_HEADER`: `BOARD_FILE 3.0 "<name>"` (or `LIBRARY_FILE`), a source line, then the
//!   units keyword `MM` or `THOU` on its own line.
//! - Loops (board outline, keep-outs, package outlines): a header line `"<name>" <arg>` where the arg is the
//!   board thickness, the keep-out side (`TOP`, `BOTTOM`, `BOTH`) or the package height; then one line per
//!   corner `x y angle`. Angle 0 is a straight edge to the next corner; a non-zero angle is the included angle
//!   of the arc from this corner to the next (positive = counter-clockwise). The last line repeats the first corner.
//! - `.DRILLED_HOLES` rows: `dia x y PTH|NPTH <part> PIN|VIA|MTG`, `UNKNOWN` as part for holes of no part.
//! - `.PLACEMENT` rows: `"<package>" "<part>" <refdes> x y z rotation TOP|BOTTOM PLACED`.
//! - `.ROUTE_KEEPOUT` / `.PLACE_KEEPOUT`: loops with the side as argument.
//! - `.ELECTRICAL` (library file): one block per package, a loop with the height as argument.
//!
//! Numbers have 6 decimals: exact to 1 nm in MM; in THOU (1 THOU = 25 400 nm) the error stays below 1 nm.
//! The date and the ECAD name are not written (only the board name and source line).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::model::{BodyKind, Footprint, FootprintDef, KeepOut, Layer, OutFile, Pcb};
use crate::units::{Nm, Pt};

/// Nanometres per thousandth of an inch.
pub const NM_PER_THOU: i128 = 25_400;

/// Units of a board file. The library file is always MM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdfUnits {
    Mm,
    Thou,
}

impl IdfUnits {
    pub fn keyword(self) -> &'static str {
        match self {
            IdfUnits::Mm => "MM",
            IdfUnits::Thou => "THOU",
        }
    }

    pub fn parse(s: &str) -> Option<IdfUnits> {
        match s.to_ascii_uppercase().as_str() {
            "MM" => Some(IdfUnits::Mm),
            "THOU" => Some(IdfUnits::Thou),
            _ => None,
        }
    }

    /// A length in millionths of the unit (MM: 1e-6 mm is exactly 1 nm).
    pub fn micro(self, n: Nm) -> i128 {
        match self {
            IdfUnits::Mm => n.0 as i128,
            IdfUnits::Thou => round_div(n.0 as i128 * 1_000_000, NM_PER_THOU),
        }
    }

    /// The length of a value given in millionths of the unit.
    pub fn nm_of_micro(self, m: i128) -> Nm {
        match self {
            IdfUnits::Mm => Nm(m as i64),
            IdfUnits::Thou => Nm(round_div(m * NM_PER_THOU, 1_000_000) as i64),
        }
    }

    /// A length as file text: a decimal with 6 places.
    pub fn text(self, n: Nm) -> String {
        fmt_micro(self.micro(n))
    }

    /// Reads a decimal value of this unit as a length.
    pub fn parse_nm(self, s: &str) -> Result<Nm, String> {
        let v: f64 = s.parse().map_err(|_| format!("'{s}' is not a number"))?;
        if !v.is_finite() {
            return Err(format!("'{s}' is not a finite number"));
        }
        Ok(self.nm_of_micro((v * 1e6).round() as i128))
    }
}

/// Division rounded to the nearest integer, halves away from zero.
fn round_div(a: i128, b: i128) -> i128 {
    let h = b / 2;
    if a >= 0 {
        (a + h) / b
    } else {
        -((-a + h) / b)
    }
}

fn fmt_micro(m: i128) -> String {
    let sign = if m < 0 { "-" } else { "" };
    let a = m.abs();
    format!("{sign}{}.{:06}", a / 1_000_000, a % 1_000_000)
}

/// A quoted field; quotes inside the name become apostrophes.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "'"))
}

/// A bare field: whitespace and quotes become underscores.
fn token(s: &str) -> String {
    s.chars().map(|c| if c.is_whitespace() || c == '"' { '_' } else { c }).collect()
}

/// Reference designator of the footprint at `index` in `pcb.footprints` (`FP<n>` when it has none).
pub fn refdes_of(index: usize, fp: &Footprint) -> String {
    let d = fp.designator.trim();
    if d.is_empty() {
        format!("FP{}", index + 1)
    } else {
        token(d)
    }
}

/// Maps a footprint-local point (footprint millimetres, before the flip and turn) to the board.
/// The same transform as `pcb::geom::fx`: a bottom part is mirrored in x, then turned by `rot_deg`.
pub fn to_board(fp: &Footprint, v: Pt) -> Pt {
    let mut x = v[0].0 as f64;
    let y = v[1].0 as f64;
    if fp.bottom {
        x = -x;
    }
    let (s, c) = (fp.rot_deg as f64).to_radians().sin_cos();
    let (rx, ry) = (x * c - y * s, x * s + y * c);
    [Nm(fp.pos[0].0 + rx.round() as i64), Nm(fp.pos[1].0 + ry.round() as i64)]
}

/// A drilled hole as written.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleRec {
    pub dia: Nm,
    pub pos: Pt,
    pub plated: bool,
    pub part: String,
    pub kind: &'static str,
}

/// Drilled holes of the board: vias, then per footprint its drilled pads (PIN) and its non-plated holes (MTG).
pub fn drilled_holes(pcb: &Pcb) -> Vec<HoleRec> {
    let mut out = vec![];
    for v in &pcb.vias {
        if v.hole.0 > 0 {
            out.push(HoleRec {
                dia: v.hole,
                pos: v.pos,
                plated: true,
                part: "UNKNOWN".into(),
                kind: "VIA",
            });
        }
    }
    for (i, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        let part = refdes_of(i, fp);
        for pad in def.pads.iter().filter(|p| p.hole.0 > 0) {
            out.push(HoleRec {
                dia: pad.hole,
                pos: to_board(fp, pad.pos),
                plated: true,
                part: part.clone(),
                kind: "PIN",
            });
        }
        for (c, d) in &def.npth {
            out.push(HoleRec {
                dia: *d,
                pos: to_board(fp, *c),
                plated: false,
                part: part.clone(),
                kind: "MTG",
            });
        }
    }
    out
}

/// A placed component as written.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceRec {
    pub package: String,
    pub part: String,
    pub refdes: String,
    pub pos: Pt,
    pub rot_deg: f64,
    pub bottom: bool,
}

/// Placements of the board, in footprint order.
pub fn placements(pcb: &Pcb) -> Vec<PlaceRec> {
    pcb.footprints
        .iter()
        .enumerate()
        .map(|(i, fp)| {
            let part = if !fp.comment.trim().is_empty() {
                fp.comment.trim().to_string()
            } else if !fp.component.trim().is_empty() {
                fp.component.trim().to_string()
            } else {
                fp.footprint.clone()
            };
            PlaceRec {
                package: fp.footprint.clone(),
                part,
                refdes: refdes_of(i, fp),
                pos: fp.pos,
                rot_deg: fp.rot_deg.rem_euclid(360.0) as f64,
                bottom: fp.bottom,
            }
        })
        .collect()
}

/// Corners of the board outline as (point, included angle of the arc that starts there).
/// A rounded rectangle gives four arcs of 90 degrees; a polygon gives straight edges only.
pub fn outline_corners(pcb: &Pcb) -> Vec<(Pt, f64)> {
    if let Some(poly) = &pcb.outline {
        return poly.iter().map(|&p| (p, 0.0)).collect();
    }
    let (w, h) = (pcb.board_w.0, pcb.board_h.0);
    let r = pcb.corner.0.clamp(0, (w.min(h) / 2).max(0));
    let p = |x: i64, y: i64| [Nm(x), Nm(y)];
    if r == 0 {
        return vec![(p(0, 0), 0.0), (p(w, 0), 0.0), (p(w, h), 0.0), (p(0, h), 0.0)];
    }
    vec![
        (p(r, 0), 0.0),
        (p(w - r, 0), 90.0),
        (p(w, r), 0.0),
        (p(w, h - r), 90.0),
        (p(w - r, h), 0.0),
        (p(r, h), 90.0),
        (p(0, h - r), 0.0),
        (p(0, r), 90.0),
    ]
}

fn rect_corners(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<(Pt, f64)> {
    let p = |x: i64, y: i64| [Nm(x), Nm(y)];
    vec![(p(x0, y0), 0.0), (p(x1, y0), 0.0), (p(x1, y1), 0.0), (p(x0, y1), 0.0)]
}

/// Electrical outline of a package: its courtyard, or the box round its bodies when it has none.
fn package_outline(def: &FootprintDef) -> Vec<(Pt, f64)> {
    let [a, b] = def.courtyard;
    let (x0, x1) = (a[0].0.min(b[0].0), a[0].0.max(b[0].0));
    let (y0, y1) = (a[1].0.min(b[1].0), a[1].0.max(b[1].0));
    if x1 > x0 && y1 > y0 {
        return rect_corners(x0, y0, x1, y1);
    }
    let mut bb: Option<(i64, i64, i64, i64)> = None;
    let mut grow = |x: i64, y: i64| {
        bb = Some(match bb {
            None => (x, y, x, y),
            Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
        })
    };
    for body in &def.bodies {
        let (ox, oy) = (body.offset[0].0, body.offset[1].0);
        match &body.kind {
            BodyKind::Extruded(poly) => {
                for q in poly {
                    grow(q[0].0 + ox, q[1].0 + oy);
                }
            }
            _ => {
                let (hw, hh) = (body.size[0].0 / 2, body.size[1].0 / 2);
                grow(ox - hw, oy - hh);
                grow(ox + hw, oy + hh);
            }
        }
    }
    match bb {
        Some((x0, y0, x1, y1)) if x1 > x0 && y1 > y0 => rect_corners(x0, y0, x1, y1),
        _ => vec![],
    }
}

fn header(s: &mut String, kind: &str, name: &str, u: IdfUnits) {
    s.push_str(".HEADER\n");
    let _ = writeln!(s, "{kind} 3.0 {}", quoted(name));
    s.push_str("\"PCBCraft\"\n");
    let _ = writeln!(s, "{}", u.keyword());
    s.push_str(".END_HEADER\n");
}

/// A loop: the header line, one line per corner, and the first corner repeated to close it.
fn loop_text(s: &mut String, head: &str, corners: &[(Pt, f64)], u: IdfUnits) {
    let _ = writeln!(s, "{head}");
    for (p, a) in corners {
        let _ = writeln!(s, "{} {} {:.4}", u.text(p[0]), u.text(p[1]), a);
    }
    if let Some((p, _)) = corners.first() {
        let _ = writeln!(s, "{} {} {:.4}", u.text(p[0]), u.text(p[1]), 0.0);
    }
}

fn keepout_side(ko: &KeepOut) -> &'static str {
    match ko.layer {
        Some(Layer::Top) => "TOP",
        Some(Layer::Bottom) => "BOTTOM",
        _ => "BOTH",
    }
}

/// The board file text (`.emn`).
pub fn board_text(pcb: &Pcb, name: &str, u: IdfUnits) -> String {
    let mut s = String::new();
    header(&mut s, "BOARD_FILE", name, u);
    s.push_str(".BOARD_OUTLINE ECAD\n");
    let thickness = u.text(pcb.stackup.total_thickness());
    loop_text(&mut s, &format!("{} {thickness}", quoted(name)), &outline_corners(pcb), u);
    s.push_str(".END_BOARD_OUTLINE\n");

    s.push_str(".DRILLED_HOLES\n");
    for h in drilled_holes(pcb) {
        let _ = writeln!(
            s,
            "{} {} {} {} {} {}",
            u.text(h.dia),
            u.text(h.pos[0]),
            u.text(h.pos[1]),
            if h.plated { "PTH" } else { "NPTH" },
            h.part,
            h.kind
        );
    }
    s.push_str(".END_DRILLED_HOLES\n");

    s.push_str(".PLACEMENT\n");
    for p in placements(pcb) {
        let _ = writeln!(
            s,
            "{} {} {} {} {} {} {:.4} {} PLACED",
            quoted(&p.package),
            quoted(&p.part),
            p.refdes,
            u.text(p.pos[0]),
            u.text(p.pos[1]),
            u.text(Nm(0)),
            p.rot_deg,
            if p.bottom { "BOTTOM" } else { "TOP" }
        );
    }
    s.push_str(".END_PLACEMENT\n");

    // Route keep-outs: those that forbid tracks, vias or copper pours. Place keep-outs: components.
    for (section, route) in [("ROUTE_KEEPOUT", true), ("PLACE_KEEPOUT", false)] {
        let _ = writeln!(s, ".{section}");
        for (k, ko) in pcb.keepouts.iter().enumerate() {
            if ko.outline.len() < 3 {
                continue;
            }
            let wanted = if route {
                ko.rules.tracks || ko.rules.vias || ko.rules.copper_pours
            } else {
                ko.rules.components
            };
            if !wanted {
                continue;
            }
            let corners: Vec<(Pt, f64)> = ko.outline.iter().map(|&p| (p, 0.0)).collect();
            loop_text(&mut s, &format!("{} {}", quoted(&format!("KO{}", k + 1)), keepout_side(ko)), &corners, u);
        }
        let _ = writeln!(s, ".END_{section}");
    }
    s
}

/// The library file text (`.emp`): one electrical outline and height per package used on the board.
pub fn library_text(pcb: &Pcb, name: &str) -> String {
    let u = IdfUnits::Mm;
    let mut s = String::new();
    header(&mut s, "LIBRARY_FILE", name, u);
    let used: BTreeSet<&str> = pcb.footprints.iter().map(|f| f.footprint.as_str()).collect();
    for pkg in used {
        let Some(def) = pcb.fp_defs.get(pkg) else {
            continue;
        };
        s.push_str(".ELECTRICAL\n");
        // The height is the tallest body: standoff plus body height.
        let height = def.bodies.iter().map(|b| b.standoff.0 + b.height.0).max().unwrap_or(0);
        loop_text(&mut s, &format!("{} {}", quoted(pkg), u.text(Nm(height))), &package_outline(def), u);
        s.push_str(".END_ELECTRICAL\n");
    }
    s
}

/// Both files for a board. `prefix` is the board name without its extension.
pub fn write(pcb: &Pcb, prefix: &str, units: IdfUnits) -> Result<Vec<OutFile>, String> {
    if !pcb.has_board() {
        return Err("the board has no shape, so there is no IDF outline to write (draw the outline first)".into());
    }
    if pcb.board_size().0 <= Nm::ZERO || pcb.board_size().1 <= Nm::ZERO {
        return Err("the board has no size, so there is no IDF outline to write".into());
    }
    Ok(vec![
        OutFile {
            name: format!("{prefix}.emn"),
            bytes: board_text(pcb, prefix, units).into_bytes(),
        },
        OutFile {
            name: format!("{prefix}.emp"),
            bytes: library_text(pcb, prefix).into_bytes(),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, KeepOutRules};

    /// The lines of one `.SECTION` ... `.END_SECTION` block.
    fn section<'a>(text: &'a str, name: &str) -> &'a str {
        let start = text.find(&format!(".{name}")).expect("section present");
        let end = text[start..].find(&format!(".END_{name}")).expect("section closed") + start;
        &text[start..end]
    }

    #[test]
    fn demo_board_file_has_arc_loop_holes_and_placements() {
        let mut pcb = demo_pcb();
        pcb.footprints[1].bottom = true; // the demo is all top side; flip one part to test BOTTOM
        let t = board_text(&pcb, "DemoBoard", IdfUnits::Mm);
        assert!(t.starts_with(".HEADER\nBOARD_FILE 3.0 \"DemoBoard\"\n"));
        assert!(t.contains("\nMM\n.END_HEADER\n"));
        // Rounded rectangle: four 90 degree arcs in one loop, repeated first corner closes it.
        let outline = section(&t, "BOARD_OUTLINE");
        assert_eq!(outline.lines().filter(|l| l.ends_with(" 90.0000")).count(), 4);
        assert!(outline.contains("\"DemoBoard\" 1.600000\n"));
        assert_eq!(outline.lines().count(), 1 + 1 + 8 + 1);
        // Holes: one via and the drilled pads and non-plated holes of the footprints.
        let holes = section(&t, "DRILLED_HOLES");
        assert_eq!(holes.lines().count() - 1, drilled_holes(&pcb).len());
        assert!(holes.contains(" VIA\n") && holes.contains(" PIN\n") && holes.contains(" MTG\n"));
        // Placements: one row per footprint, both sides present on the demo board.
        let place = section(&t, "PLACEMENT");
        assert_eq!(place.lines().count() - 1, pcb.footprints.len());
        assert!(place.contains(" TOP PLACED\n") && place.contains(" BOTTOM PLACED\n"));
        assert!(place.contains("\"DIP-8\" \"TIMER\" U1 "));
    }

    #[test]
    fn thou_file_declares_units_and_scales_lengths() {
        let pcb = demo_pcb();
        let t = board_text(&pcb, "DemoBoard", IdfUnits::Thou);
        assert!(t.contains("\nTHOU\n.END_HEADER\n"));
        // 1.6 mm = 62.992126 THOU; the first corner (4 mm, 0) = 157.480315 THOU.
        assert!(t.contains("\"DemoBoard\" 62.992126\n"));
        assert!(t.contains("157.480315 0.000000 0.0000\n"));
        // The library file stays in MM.
        let lib = library_text(&pcb, "DemoBoard");
        assert!(lib.contains("\nMM\n.END_HEADER\n"));
    }

    #[test]
    fn library_has_one_block_per_package_with_height() {
        let pcb = demo_pcb();
        let lib = library_text(&pcb, "DemoBoard");
        let used: BTreeSet<&str> = pcb.footprints.iter().map(|f| f.footprint.as_str()).collect();
        assert_eq!(lib.matches(".ELECTRICAL\n").count(), used.len());
        // DIP-8 bodies top out at 3.3 mm.
        assert!(lib.contains("\"DIP-8\" 3.300000\n"));
    }

    #[test]
    fn keepouts_go_to_their_sections_by_rules() {
        let mut pcb = demo_pcb();
        let sq = |x: f64| {
            [
                [Nm::from_mm(x), Nm::from_mm(x)],
                [Nm::from_mm(x + 2.0), Nm::from_mm(x)],
                [Nm::from_mm(x + 2.0), Nm::from_mm(x + 2.0)],
            ]
        };
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::Top),
            outline: sq(10.0).to_vec(),
            rules: KeepOutRules {
                tracks: true,
                vias: false,
                pads: false,
                copper_pours: false,
                components: true,
            },
        });
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: sq(20.0).to_vec(),
            rules: KeepOutRules {
                tracks: false,
                vias: false,
                pads: false,
                copper_pours: false,
                components: true,
            },
        });
        let t = board_text(&pcb, "DemoBoard", IdfUnits::Mm);
        let route = section(&t, "ROUTE_KEEPOUT");
        let place = section(&t, "PLACE_KEEPOUT");
        assert!(route.contains("\"KO1\" TOP\n") && !route.contains("KO2"));
        assert!(place.contains("\"KO1\" TOP\n") && place.contains("\"KO2\" BOTH\n"));
    }

    #[test]
    fn idf_refuses_a_board_with_no_shape() {
        let pcb = Pcb {
            no_board: true,
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(60.0),
            ..Pcb::default()
        };
        let err = write(&pcb, "NoShape", IdfUnits::Mm).unwrap_err();
        assert!(err.contains("no shape"), "{err}");
    }
}
