//! IDF 3.0 import: reads a board file (`.emn`) and a library file (`.emp`) in the
//! syntax of `output::idf` and turns them into outline, holes, placements and packages. The board can
//! take the outline from the file and be moved to the file's placements (matched by reference designator).
//! Clean-room: written from the public description of the format.

use std::collections::HashSet;
use std::f64::consts::PI;

use crate::interop::Imported;
use crate::model::Pcb;
use crate::output::idf::{refdes_of, IdfUnits};
use crate::units::{Nm, Pt};

/// Keyword sections whose body is a loop (header line and corner lines).
const LOOP_SECTIONS: [&str; 4] = ["BOARD_OUTLINE", "ROUTE_KEEPOUT", "PLACE_KEEPOUT", "ELECTRICAL"];
/// Keyword sections whose body is one record per line.
const ROW_SECTIONS: [&str; 2] = ["DRILLED_HOLES", "PLACEMENT"];

/// A corner of a loop. `angle` is the included angle (degrees, positive = counter-clockwise) of the arc
/// from this corner to the next one; 0 is a straight edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub p: Pt,
    pub angle: f64,
}

/// A loop: header (name and argument), then its corners. `closed` when the file repeated the first corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub name: String,
    pub arg: String,
    pub points: Vec<Point>,
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub name: String,
    pub loops: Vec<Loop>,
    pub rows: Vec<Vec<String>>,
}

/// The file as read, before the sections are given meaning.
#[derive(Clone, Debug)]
pub struct Raw {
    pub units: IdfUnits,
    pub name: String,
    pub sections: Vec<Section>,
}

/// Splits a line into fields. A quoted field keeps its text without the quotes; the flag tells them apart.
fn fields(line: &str) -> Result<Vec<(String, bool)>, String> {
    let mut out = vec![];
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut s = String::new();
        if c == '"' {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some(ch) => s.push(ch),
                    None => return Err("unterminated quoted field".into()),
                }
            }
            out.push((s, true));
        } else {
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            out.push((s, false));
        }
    }
    Ok(out)
}

/// Reads the header, the sections and their loops or rows. Numbers are converted to nanometres with the
/// file's units. Sections this module does not use are skipped with a warning.
pub fn read_raw(text: &str) -> Result<Imported<Raw>, String> {
    let mut warnings = Vec::new();
    let mut units: Option<IdfUnits> = None;
    let mut name = String::new();
    let mut in_header = false;
    let mut sections: Vec<Section> = Vec::new();
    let mut cur: Option<usize> = None;

    for (n, raw_line) in text.lines().enumerate() {
        let n = n + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let f = fields(line).map_err(|e| format!("line {n}: {e}"))?;
        let first = f[0].0.to_ascii_uppercase();

        if !f[0].1 && first.starts_with('.') {
            let kw = &first[1..];
            if kw == "HEADER" {
                in_header = true;
            } else if kw == "END_HEADER" {
                in_header = false;
                if units.is_none() {
                    warnings.push("no units in the header: MM assumed".to_string());
                    units = Some(IdfUnits::Mm);
                }
            } else if kw.starts_with("END_") {
                cur = None;
            } else {
                in_header = false;
                if LOOP_SECTIONS.contains(&kw) || ROW_SECTIONS.contains(&kw) {
                    sections.push(Section {
                        name: kw.to_string(),
                        ..Default::default()
                    });
                    cur = Some(sections.len() - 1);
                } else {
                    warnings.push(format!("line {n}: section .{kw} is not read"));
                    cur = None;
                }
            }
            continue;
        }

        if in_header {
            if first == "BOARD_FILE" || first == "LIBRARY_FILE" {
                if let Some((q, _)) = f.iter().skip(1).find(|x| x.1) {
                    name = q.clone();
                }
            }
            for (s, quoted) in &f {
                if !quoted {
                    if let Some(u) = IdfUnits::parse(s) {
                        units = Some(u);
                    }
                }
            }
            continue;
        }

        let Some(si) = cur else { continue };
        let u = match units {
            Some(u) => u,
            None => {
                warnings.push("no units in the header: MM assumed".to_string());
                units = Some(IdfUnits::Mm);
                IdfUnits::Mm
            }
        };
        let sec = &mut sections[si];
        if ROW_SECTIONS.contains(&sec.name.as_str()) {
            sec.rows.push(f.into_iter().map(|x| x.0).collect());
            continue;
        }

        // A header line is quoted or not a number; a corner line is `x y [angle]`.
        let is_header = f[0].1 || f[0].0.parse::<f64>().is_err();
        if is_header {
            sec.loops.push(Loop {
                name: f[0].0.clone(),
                arg: f.get(1).map(|x| x.0.clone()).unwrap_or_default(),
                points: vec![],
                closed: false,
            });
            continue;
        }
        let Some(lp) = sec.loops.last_mut() else {
            return Err(format!("line {n}: a corner line before any loop header"));
        };
        if lp.closed {
            return Err(format!("line {n}: a corner line after the loop was closed"));
        }
        if f.len() < 2 || f.len() > 3 {
            return Err(format!("line {n}: a corner is 'x y [angle]', got {} fields", f.len()));
        }
        let x = u.parse_nm(&f[0].0).map_err(|e| format!("line {n}: {e}"))?;
        let y = u.parse_nm(&f[1].0).map_err(|e| format!("line {n}: {e}"))?;
        let angle = match f.get(2) {
            Some((a, _)) => a.parse::<f64>().map_err(|_| format!("line {n}: '{a}' is not an angle"))?,
            None => 0.0,
        };
        let p = [x, y];
        if lp.points.len() >= 2 && lp.points[0].p == p {
            lp.closed = true;
            continue;
        }
        lp.points.push(Point { p, angle });
    }

    for sec in &sections {
        for lp in sec.loops.iter().filter(|l| !l.closed && !l.points.is_empty()) {
            warnings.push(format!("{}: loop '{}' is not closed", sec.name, lp.name));
        }
    }
    Ok(Imported {
        value: Raw {
            units: units.unwrap_or(IdfUnits::Mm),
            name,
            sections,
        },
        warnings,
    })
}

/// A drilled hole read from the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub dia: Nm,
    pub pos: Pt,
    pub plated: bool,
    pub part: String,
    pub kind: String,
}

/// A placement read from the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub package: String,
    pub part: String,
    pub refdes: String,
    pub pos: Pt,
    pub z: Nm,
    pub rot_deg: f64,
    pub bottom: bool,
    pub status: String,
}

/// A board file read from the file.
#[derive(Clone, Debug)]
pub struct BoardIdf {
    pub units: IdfUnits,
    pub name: String,
    /// Outline loops: the first is the board outline, the others are cut-outs.
    pub outline: Vec<Loop>,
    /// Board thickness from the outline header.
    pub thickness: Option<Nm>,
    pub holes: Vec<Hole>,
    pub placements: Vec<Placement>,
    pub route_keepouts: Vec<Loop>,
    pub place_keepouts: Vec<Loop>,
}

fn hole_row(row: &[String], u: IdfUnits) -> Result<Hole, String> {
    if row.len() != 6 {
        return Err(format!("a hole row has 6 fields, got {}", row.len()));
    }
    let plated = match row[3].as_str() {
        "PTH" => true,
        "NPTH" => false,
        other => return Err(format!("unknown plating '{other}'")),
    };
    Ok(Hole {
        dia: u.parse_nm(&row[0])?,
        pos: [u.parse_nm(&row[1])?, u.parse_nm(&row[2])?],
        plated,
        part: row[4].clone(),
        kind: row[5].clone(),
    })
}

fn placement_row(row: &[String], u: IdfUnits) -> Result<Placement, String> {
    if row.len() != 9 {
        return Err(format!("a placement row has 9 fields, got {}", row.len()));
    }
    let bottom = match row[7].as_str() {
        "TOP" => false,
        "BOTTOM" => true,
        other => return Err(format!("unknown side '{other}'")),
    };
    let rot_deg: f64 = row[6].parse().map_err(|_| format!("'{}' is not an angle", row[6]))?;
    Ok(Placement {
        package: row[0].clone(),
        part: row[1].clone(),
        refdes: row[2].clone(),
        pos: [u.parse_nm(&row[3])?, u.parse_nm(&row[4])?],
        z: u.parse_nm(&row[5])?,
        rot_deg,
        bottom,
        status: row[8].clone(),
    })
}

/// Reads a board file (`.emn`).
pub fn read_board(text: &str) -> Result<Imported<BoardIdf>, String> {
    let raw = read_raw(text)?;
    let mut warnings = raw.warnings;
    let raw = raw.value;
    let u = raw.units;
    let mut b = BoardIdf {
        units: u,
        name: raw.name,
        outline: vec![],
        thickness: None,
        holes: vec![],
        placements: vec![],
        route_keepouts: vec![],
        place_keepouts: vec![],
    };
    for sec in raw.sections {
        match sec.name.as_str() {
            "BOARD_OUTLINE" => b.outline.extend(sec.loops),
            "ROUTE_KEEPOUT" => b.route_keepouts.extend(sec.loops),
            "PLACE_KEEPOUT" => b.place_keepouts.extend(sec.loops),
            "DRILLED_HOLES" => {
                for row in &sec.rows {
                    b.holes.push(hole_row(row, u).map_err(|e| format!("DRILLED_HOLES: {e}"))?);
                }
            }
            "PLACEMENT" => {
                for row in &sec.rows {
                    b.placements.push(placement_row(row, u).map_err(|e| format!("PLACEMENT: {e}"))?);
                }
            }
            _ => {}
        }
    }
    b.thickness = match b.outline.first() {
        Some(l) if !l.arg.is_empty() => Some(u.parse_nm(&l.arg)?),
        _ => None,
    };
    if b.outline.is_empty() {
        warnings.push("the file has no board outline".into());
    }
    Ok(Imported { value: b, warnings })
}

/// One package of a library file: its height and electrical outline (package origin, nanometres).
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub height: Nm,
    pub outline: Vec<Point>,
}

/// Reads a library file (`.emp`): one package per `.ELECTRICAL` block.
pub fn read_library(text: &str) -> Result<Imported<Vec<Package>>, String> {
    let raw = read_raw(text)?;
    let mut warnings = raw.warnings;
    let raw = raw.value;
    let mut out = vec![];
    for sec in raw.sections.into_iter().filter(|s| s.name == "ELECTRICAL") {
        if sec.loops.len() > 1 {
            warnings.push(format!(
                "package block '{}' has {} loops; only the first is used",
                sec.loops[0].name,
                sec.loops.len()
            ));
        }
        let Some(lp) = sec.loops.into_iter().next() else {
            continue;
        };
        let height = if lp.arg.is_empty() { Nm::ZERO } else { raw.units.parse_nm(&lp.arg)? };
        out.push(Package {
            name: lp.name,
            height,
            outline: lp.points,
        });
    }
    Ok(Imported { value: out, warnings })
}

/// Centre (nanometres) and radius of the arc from `p` to `q` with included angle `angle_deg`
/// (positive = counter-clockwise, as seen with y up in board coordinates). `None` for a zero chord or an
/// angle outside (0, 360).
pub fn arc_geometry(p: Pt, q: Pt, angle_deg: f64) -> Option<([f64; 2], f64)> {
    let (px, py) = (p[0].0 as f64, p[1].0 as f64);
    let (qx, qy) = (q[0].0 as f64, q[1].0 as f64);
    let chord = ((qx - px).powi(2) + (qy - py).powi(2)).sqrt();
    let half = angle_deg.abs().to_radians() / 2.0;
    if chord == 0.0 || half <= 0.0 || half >= PI {
        return None;
    }
    let r = chord / (2.0 * half.sin());
    let (dx, dy) = ((qx - px) / chord, (qy - py) / chord);
    // Left normal of the chord; the centre lies on it for a counter-clockwise arc under 180 degrees.
    let (lx, ly) = (-dy, dx);
    let dist = angle_deg.signum() * r * half.cos();
    let (mx, my) = ((px + qx) / 2.0, (py + qy) / 2.0);
    Some(([mx + lx * dist, my + ly * dist], r))
}

/// Corners of a loop with its arcs replaced by chords, each chord within `tol_nm` of its arc.
pub fn loop_polygon(points: &[Point], tol_nm: f64) -> Result<Vec<Pt>, String> {
    let n = points.len();
    let mut out: Vec<Pt> = Vec::with_capacity(n);
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        out.push(a.p);
        if a.angle.abs() < 1e-9 {
            continue;
        }
        let (c, r) = arc_geometry(a.p, b.p, a.angle).ok_or("an arc has no chord or an angle outside (0, 360)")?;
        let total = a.angle.abs().to_radians();
        let step = if r > tol_nm { 2.0 * (1.0 - tol_nm / r).acos() } else { total };
        let steps = ((total / step).ceil() as usize).max(1);
        let start = (a.p[1].0 as f64 - c[1]).atan2(a.p[0].0 as f64 - c[0]);
        let sign = a.angle.signum();
        for k in 1..steps {
            let t = start + sign * total * k as f64 / steps as f64;
            out.push([Nm((c[0] + r * t.cos()).round() as i64), Nm((c[1] + r * t.sin()).round() as i64)]);
        }
    }
    Ok(out)
}

/// What an apply changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Outline,
    Placements,
    Both,
}

impl What {
    pub fn parse(s: &str) -> Result<What, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "outline" => Ok(What::Outline),
            "placements" => Ok(What::Placements),
            "both" | "" => Ok(What::Both),
            other => Err(format!("what must be outline, placements or both, not '{other}'")),
        }
    }

    fn outline(self) -> bool {
        self != What::Placements
    }

    fn placements(self) -> bool {
        self != What::Outline
    }
}

/// One footprint to move: index in `pcb.footprints`, and the new position and/or rotation.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub index: usize,
    pub refdes: String,
    pub pos: Option<Pt>,
    pub rot_deg: Option<f32>,
}

/// What an apply would do, with one report line per difference.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub outline: Option<Vec<Pt>>,
    pub moves: Vec<Move>,
    pub unchanged: usize,
    pub report: Vec<String>,
}

/// Positions closer than this (1 um) and angles closer than this (0.01 degree) count as equal.
const POS_TOL_NM: i64 = 1_000;
const ROT_TOL_DEG: f64 = 0.01;
/// Accuracy of the outline polygon made from the arcs (0.5 um).
const ARC_TOL_NM: f64 = 500.0;

fn angle_diff(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn mm(n: Nm) -> f64 {
    n.mm64()
}

/// Works out what applying `board` to `pcb` would change. Nothing is changed here.
pub fn plan(pcb: &Pcb, board: &BoardIdf, what: What) -> Result<Plan, String> {
    let mut plan = Plan::default();
    if what.outline() {
        match board.outline.first() {
            None => plan.report.push("outline: the file has no board outline".into()),
            Some(first) => {
                let poly = loop_polygon(&first.points, ARC_TOL_NM)?;
                let mut probe = Pcb::default();
                probe.set_outline(poly.clone()).map_err(|e| format!("outline: {e}"))?;
                if board.outline.len() > 1 {
                    plan.report.push(format!(
                        "outline: {} cut-out loops ignored (a board shape has no holes)",
                        board.outline.len() - 1
                    ));
                }
                plan.report.push(format!("outline: replaced by {} corners from the file", poly.len()));
                plan.outline = Some(poly);
            }
        }
    }
    if what.placements() {
        for (i, fp) in pcb.footprints.iter().enumerate() {
            let refdes = refdes_of(i, fp);
            let Some(pl) = board.placements.iter().find(|p| p.refdes == refdes) else {
                plan.report.push(format!("{refdes}: not in the file"));
                continue;
            };
            if fp.locked {
                plan.report.push(format!("{refdes}: locked, not moved"));
                continue;
            }
            if pl.bottom != fp.bottom {
                plan.report.push(format!(
                    "{refdes}: the file puts it on the {} side; the side is not changed",
                    if pl.bottom { "bottom" } else { "top" }
                ));
            }
            let moved = (pl.pos[0].0 - fp.pos[0].0).abs().max((pl.pos[1].0 - fp.pos[1].0).abs()) > POS_TOL_NM;
            let rot_new = pl.rot_deg.rem_euclid(360.0);
            let turned = angle_diff(rot_new, fp.rot_deg as f64) > ROT_TOL_DEG;
            if !moved && !turned {
                plan.unchanged += 1;
                continue;
            }
            let mut text = format!("{refdes}:");
            if moved {
                text += &format!(
                    " moved from ({:.6}, {:.6}) to ({:.6}, {:.6}) mm;",
                    mm(fp.pos[0]),
                    mm(fp.pos[1]),
                    mm(pl.pos[0]),
                    mm(pl.pos[1])
                );
            }
            if turned {
                text += &format!(" rotated from {:.4} to {:.4} degrees;", fp.rot_deg, rot_new);
            }
            plan.report.push(text.trim_end_matches(';').to_string());
            plan.moves.push(Move {
                index: i,
                refdes,
                pos: moved.then_some(pl.pos),
                rot_deg: turned.then_some(rot_new as f32),
            });
        }
        let on_board: HashSet<String> = pcb.footprints.iter().enumerate().map(|(i, f)| refdes_of(i, f)).collect();
        for pl in &board.placements {
            if !on_board.contains(&pl.refdes) {
                plan.report.push(format!("{}: no footprint on the board", pl.refdes));
            }
        }
        plan.report
            .push(format!("placements: {} already match, {} to move", plan.unchanged, plan.moves.len()));
    }
    Ok(plan)
}

/// Makes the changes of `plan` (one call, so one undo step for the caller). Returns the number of footprints moved.
pub fn apply(pcb: &mut Pcb, plan: &Plan) -> Result<usize, String> {
    if let Some(poly) = &plan.outline {
        pcb.set_outline(poly.clone())?;
    }
    for m in &plan.moves {
        let Some(fp) = pcb.footprints.get_mut(m.index) else {
            continue;
        };
        if let Some(p) = m.pos {
            fp.pos = p;
        }
        if let Some(r) = m.rot_deg {
            fp.rot_deg = r;
        }
    }
    Ok(plan.moves.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb;
    use crate::output::idf::{board_text, drilled_holes, library_text};

    fn read(pcb: &Pcb, u: IdfUnits) -> BoardIdf {
        read_board(&board_text(pcb, "DemoBoard", u)).unwrap().value
    }

    fn near(a: Nm, b: Nm) -> bool {
        (a.0 - b.0).abs() <= 1_000
    }

    #[test]
    fn outline_loop_round_trips_in_mm_and_thou() {
        let pcb = demo_pcb();
        for u in [IdfUnits::Mm, IdfUnits::Thou] {
            let b = read(&pcb, u);
            assert_eq!(b.units, u);
            assert_eq!(b.outline.len(), 1);
            assert!(b.outline[0].closed);
            let want = crate::output::idf::outline_corners(&pcb);
            let got = &b.outline[0].points;
            assert_eq!(got.len(), want.len());
            for (g, (w, a)) in got.iter().zip(&want) {
                assert!(near(g.p[0], w[0]) && near(g.p[1], w[1]), "{u:?}: corner {:?} vs {:?}", g.p, w);
                assert!((g.angle - a).abs() < 1e-4);
            }
            assert!(near(b.thickness.unwrap(), pcb.stackup.total_thickness()));
        }
    }

    #[test]
    fn arcs_in_the_loop_are_included_angles_with_the_right_centres() {
        let pcb = demo_pcb();
        let b = read(&pcb, IdfUnits::Mm);
        let pts = &b.outline[0].points;
        let arcs: Vec<usize> = (0..pts.len()).filter(|&i| pts[i].angle != 0.0).collect();
        assert_eq!(arcs.len(), 4);
        let (w, h, r) = (pcb.board_w.0 as f64, pcb.board_h.0 as f64, pcb.corner.0 as f64);
        let want = [(w - r, r), (w - r, h - r), (r, h - r), (r, r)];
        for &i in &arcs {
            let q = pts[(i + 1) % pts.len()];
            let (c, rad) = arc_geometry(pts[i].p, q.p, pts[i].angle).unwrap();
            assert!((pts[i].angle - 90.0).abs() < 1e-9);
            assert!((rad - r).abs() <= 1_000.0, "radius {rad}");
            assert!(
                want.iter().any(|(x, y)| (x - c[0]).abs() <= 1_000.0 && (y - c[1]).abs() <= 1_000.0),
                "centre {c:?}"
            );
        }
    }

    #[test]
    fn polygon_from_arcs_has_the_rounded_rectangle_area() {
        let pcb = demo_pcb();
        let b = read(&pcb, IdfUnits::Mm);
        let poly = loop_polygon(&b.outline[0].points, ARC_TOL_NM).unwrap();
        let n = poly.len();
        let twice: f64 = (0..n)
            .map(|i| {
                let (a, c) = (poly[i], poly[(i + 1) % n]);
                a[0].mm64() * c[1].mm64() - c[0].mm64() * a[1].mm64()
            })
            .sum();
        let area = twice.abs() / 2.0;
        let (w, h, r) = (80.0, 64.0, 4.0);
        let exact = w * h - (4.0 - PI) * r * r;
        // 0.5 um chords over 200 segments lose about 0.008 mm2.
        assert!((area - exact).abs() < 0.02, "area {area} vs {exact}");
    }

    #[test]
    fn holes_round_trip_and_count_the_model_holes() {
        let pcb = demo_pcb();
        let expect: usize = 1 + pcb
            .footprints
            .iter()
            .filter_map(|f| pcb.def_of(f))
            .map(|d| d.pads.iter().filter(|p| p.hole.0 > 0).count() + d.npth.len())
            .sum::<usize>();
        let want = drilled_holes(&pcb);
        assert_eq!(want.len(), expect);
        for u in [IdfUnits::Mm, IdfUnits::Thou] {
            let b = read(&pcb, u);
            assert_eq!(b.holes.len(), want.len());
            for (g, w) in b.holes.iter().zip(&want) {
                assert!(near(g.dia, w.dia) && near(g.pos[0], w.pos[0]) && near(g.pos[1], w.pos[1]), "{u:?} hole");
                assert_eq!((g.plated, g.part.as_str(), g.kind.as_str()), (w.plated, w.part.as_str(), w.kind));
            }
        }
    }

    #[test]
    fn placements_round_trip_by_refdes_with_side_and_rotation() {
        let mut pcb = demo_pcb();
        pcb.footprints[1].bottom = true; // a bottom-side part
        for u in [IdfUnits::Mm, IdfUnits::Thou] {
            let b = read(&pcb, u);
            assert_eq!(b.placements.len(), pcb.footprints.len());
            for (i, fp) in pcb.footprints.iter().enumerate() {
                let refdes = refdes_of(i, fp);
                let pl = b.placements.iter().find(|p| p.refdes == refdes).expect("placement by refdes");
                assert!(near(pl.pos[0], fp.pos[0]) && near(pl.pos[1], fp.pos[1]), "{refdes} position");
                assert!(angle_diff(pl.rot_deg, fp.rot_deg as f64) <= 0.01, "{refdes} rotation");
                assert_eq!(pl.bottom, fp.bottom);
                assert_eq!(pl.package, fp.footprint);
                assert_eq!(pl.status, "PLACED");
                assert_eq!(pl.z, Nm::ZERO);
            }
        }
    }

    #[test]
    fn library_round_trips_heights_and_outlines() {
        let pcb = demo_pcb();
        let packages = read_library(&library_text(&pcb, "DemoBoard")).unwrap().value;
        let dip = packages.iter().find(|p| p.name == "DIP-8").expect("DIP-8 package");
        assert!(near(dip.height, Nm::from_mm(3.3)));
        assert_eq!(dip.outline.len(), 4);
        assert!(packages.iter().all(|p| p.outline.len() == 4));
    }

    #[test]
    fn plan_and_apply_move_footprints_back_by_refdes() {
        let orig = demo_pcb();
        let mut moved = demo_pcb();
        let i = moved.footprints.iter().position(|f| f.designator == "R1").expect("R1");
        moved.footprints[i].pos[0] += Nm::from_mm(1.0);
        moved.footprints[i].rot_deg = 90.0;
        let b = read(&orig, IdfUnits::Mm);
        let p = plan(&moved, &b, What::Placements).unwrap();
        assert_eq!(p.moves.len(), 1);
        assert_eq!(p.moves[0].refdes, "R1");
        assert!(p.outline.is_none());
        assert_eq!(apply(&mut moved, &p).unwrap(), 1);
        assert_eq!(moved.footprints[i].pos, orig.footprints[i].pos);
        assert!(angle_diff(moved.footprints[i].rot_deg as f64, orig.footprints[i].rot_deg as f64) < 0.01);
        // A second plan finds nothing to move.
        assert!(plan(&moved, &b, What::Placements).unwrap().moves.is_empty());
    }

    #[test]
    fn plan_outline_replaces_the_shape_with_the_file_polygon() {
        let pcb = demo_pcb();
        let b = read(&pcb, IdfUnits::Thou);
        let mut target = Pcb::default();
        target.board_w = Nm::from_mm(10.0);
        target.board_h = Nm::from_mm(10.0);
        let p = plan(&target, &b, What::Outline).unwrap();
        assert!(p.moves.is_empty());
        apply(&mut target, &p).unwrap();
        assert!((target.board_area() - 5106.2655).abs() < 0.02, "area {}", target.board_area());
        assert!(target.board_contains([Nm::from_mm(5.0), Nm::from_mm(5.0)]));
        assert!(!target.board_contains([Nm::from_mm(0.5), Nm::from_mm(0.5)]));
    }

    #[test]
    fn what_parses_and_rejects_unknown_values() {
        assert_eq!(What::parse("Outline").unwrap(), What::Outline);
        assert_eq!(What::parse("").unwrap(), What::Both);
        assert!(What::parse("holes").is_err());
    }

    #[test]
    fn broken_loop_is_an_error_not_a_panic() {
        let text = ".HEADER\nBOARD_FILE 3.0 \"x\"\nMM\n.END_HEADER\n.BOARD_OUTLINE ECAD\n\"x\" 1.6\n0 0 0\n1 0 0\n.END_BOARD_OUTLINE\n";
        let b = read_board(text).unwrap().value;
        assert!(!b.outline[0].closed);
        assert!(read_board(".BOARD_OUTLINE ECAD\n 1 2\n").is_err());
    }
}
