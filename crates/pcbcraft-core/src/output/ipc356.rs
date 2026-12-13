//! IPC-D-356A bare-board test netlist, written from the public description of the format.
//!
//! One access record per netted pad and per via, grouped by net, then the board outline as 389
//! segments and the `999` end record. Every record is 80 columns or less, ASCII only.
//!
//! Units: `P UNITS CUST 1` (millimetres). Coordinates are signed fields in 0.001 mm, Y counted up
//! from the bottom edge (the same sense as the testpoint CSV). Dimensions and holes are unsigned
//! fields in 0.001 mm.
//!
//! Column layout of the 317 (plated hole or via) and 327 (surface pad) records, 1-based:
//!
//! | columns | field |
//! |---|---|
//! | 1-3 | record code: 317 through-hole / via, 327 surface pad |
//! | 4-17 | net name, 14 characters; a longer name is written as its alias (`P NNAME` line) |
//! | 18-26 | reference designator, 9 characters; `VIA` for vias |
//! | 27 | `-` |
//! | 28-31 | pin number, 4 characters; the via index (1-based, 4 digits) for vias |
//! | 32 | space |
//! | 33-36 | hole diameter, 4 digits in 0.001 mm (`0000` for surface pads) |
//! | 37 | `P` for a plated hole, space otherwise |
//! | 38 | space |
//! | 39-41 | access side: `A00` both sides, `A01` top, `A02` bottom |
//! | 42 | space |
//! | 43-50 | X: sign and 7 digits, 0.001 mm |
//! | 51-58 | Y: sign and 7 digits, 0.001 mm |
//! | 59-63 | feature width, 5 digits, 0.001 mm |
//! | 64-68 | feature height, 5 digits, 0.001 mm |
//! | 69-71 | feature rotation, degrees, 3 digits |
//! | 72 | soldermask code: `1` covered on both sides (tented via), `0` open |
//! | 73-80 | blank |
//!
//! The 389 segment record: columns 1-3 `389`, 4-17 `BOARD_EDGE`, 43-50 and 51-58 the start point
//! (X, Y), 59-66 and 67-74 the end point (X, Y), in the same field formats.
//!
//! The exact column positions above were not checked against the IPC-D-356A text (not reachable
//! from here); the public descriptions agree on the record codes and the 4-17 net-name field.

use std::collections::{BTreeMap, HashSet};

use crate::model::{Footprint, NetId, OutFile, Pcb};

/// Net-name field width; longer names use an alias.
pub const NET_WIDTH: usize = 14;
/// Largest coordinate magnitude that fits the 7-digit field (0.001 mm units).
const COORD_MAX: i64 = 9_999_999;

/// Access side of a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Plated through hole or via: reachable from both sides.
    Both,
    Top,
    Bottom,
}

impl Access {
    pub fn code(self) -> &'static str {
        match self {
            Access::Both => "A00",
            Access::Top => "A01",
            Access::Bottom => "A02",
        }
    }
}

/// One access point of a net: a pad or a via. Sizes and positions are in micrometres (0.001 mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub net: NetId,
    pub refdes: String,
    pub pin: String,
    pub hole_um: i64,
    pub plated: bool,
    pub access: Access,
    pub x_um: i64,
    pub y_um: i64,
    pub width_um: i64,
    pub height_um: i64,
    pub rot: i64,
    pub tented: bool,
}

impl Point {
    /// Record code: 317 for holes (through pads and vias), 327 for surface pads.
    pub fn code(&self) -> &'static str {
        if self.hole_um > 0 {
            "317"
        } else {
            "327"
        }
    }
}

/// Every access point of the board that belongs to a net, ordered by net id (pads before vias
/// inside a net, in model order). Pads without a net and holes without a net are not written.
pub fn access_points(pcb: &Pcb) -> Vec<Point> {
    // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
    let h = pcb.board_max().1.mm64();
    let mut out = vec![];
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            let net = pcb.pad_net(f, &pad.number);
            if net.is_none() {
                continue;
            }
            let (x, y) = pad_board_mm(f, pad.pos);
            out.push(Point {
                net,
                refdes: f.designator.clone(),
                pin: pad.number.clone(),
                hole_um: um(pad.hole.mm64()),
                plated: pad.hole.0 > 0,
                access: if pad.hole.0 > 0 {
                    Access::Both
                } else if f.bottom {
                    Access::Bottom
                } else {
                    Access::Top
                },
                x_um: um_signed(x),
                y_um: um_signed(h - y),
                width_um: um(pad.size[0].mm64()),
                height_um: um(pad.size[1].mm64()),
                rot: (f.rot_deg as f64 + pad.rot_deg as f64).round() as i64,
                tented: false,
            });
        }
    }
    for (i, v) in pcb.vias.iter().enumerate() {
        if v.net.is_none() {
            continue;
        }
        out.push(Point {
            net: v.net,
            refdes: "VIA".into(),
            pin: format!("{:04}", i + 1),
            hole_um: um(v.hole.mm64()),
            plated: true,
            access: Access::Both,
            x_um: um_signed(v.pos[0].mm64()),
            y_um: um_signed(h - v.pos[1].mm64()),
            width_um: um(v.dia.mm64()),
            height_um: um(v.dia.mm64()),
            rot: 0,
            tented: v.tented[0] && v.tented[1],
        });
    }
    out.sort_by_key(|p| p.net.0);
    out
}

/// The IPC-D-356A file of a board, as one text file `<prefix>.ipc`.
pub fn files(pcb: &Pcb, prefix: &str) -> Vec<OutFile> {
    vec![OutFile {
        name: format!("{prefix}.ipc"),
        bytes: text(pcb, prefix).into_bytes(),
    }]
}

/// The IPC-D-356A text of a board: header, alias table, access records, outline and `999`.
pub fn text(pcb: &Pcb, prefix: &str) -> String {
    let points = access_points(pcb);
    let names = net_names(pcb, &points);
    let aliases = net_aliases(&names);
    let mut s = String::new();
    s.push_str("C  IPC-D-356A bare board test netlist\n");
    s.push_str(&format!("C  Board {}\n", ascii_text(prefix)));
    s.push_str("C  Coordinates in 0.001 mm, Y up from the bottom edge\n");
    s.push_str(&format!("P JOB {}\n", ascii_text(prefix)));
    s.push_str("P UNITS CUST 1\n");
    s.push_str("P DIM N\n");
    for (id, alias) in &aliases {
        s.push_str(&format!("P NNAME {alias} {}\n", names[id]));
    }
    for p in &points {
        let net = match aliases.get(&p.net) {
            Some(alias) => alias.clone(),
            None => names[&p.net].clone(),
        };
        s.push_str(&record(p, &net));
        s.push('\n');
    }
    for seg in outline_segments(pcb) {
        s.push_str(&seg);
        s.push('\n');
    }
    s.push_str("999\n");
    s
}

/// Name of every net that has an access point. Ids without a `Net` entry get a placeholder name.
fn net_names(pcb: &Pcb, points: &[Point]) -> BTreeMap<NetId, String> {
    let mut out = BTreeMap::new();
    for p in points {
        out.entry(p.net)
            .or_insert_with(|| pcb.net(p.net).map_or_else(|| format!("NET{}", p.net.0), |n| n.name.clone()));
    }
    out
}

/// Alias for each net whose name does not fit the net field: `N001`, `N002`, ... skipping any
/// alias that is also a real net name.
fn net_aliases(names: &BTreeMap<NetId, String>) -> BTreeMap<NetId, String> {
    let taken: HashSet<&str> = names.values().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    let mut k = 0u32;
    for (id, name) in names {
        if name.chars().count() <= NET_WIDTH {
            continue;
        }
        let alias = loop {
            k += 1;
            let cand = format!("N{k:03}");
            if !taken.contains(cand.as_str()) {
                break cand;
            }
        };
        out.insert(*id, alias);
    }
    out
}

/// One 317 or 327 record line (80 columns), with `net` already aliased when needed.
fn record(p: &Point, net: &str) -> String {
    format!(
        "{}{}{}-{}{}{}{}{}{}{}{}{}{}{}{}{}        ",
        p.code(),
        field(net, NET_WIDTH),
        field(&p.refdes, 9),
        field(&p.pin, 4),
        " ",
        num(p.hole_um, 4),
        if p.plated { 'P' } else { ' ' },
        " ",
        p.access.code(),
        " ",
        signed(p.x_um),
        signed(p.y_um),
        num(p.width_um, 5),
        num(p.height_um, 5),
        num(p.rot, 3),
        if p.tented { '1' } else { '0' },
    )
}

/// The 389 segment records of the board outline, one per edge (the last edge closes the shape).
fn outline_segments(pcb: &Pcb) -> Vec<String> {
    // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
    let h = pcb.board_max().1.mm64();
    let poly: Vec<[i64; 2]> = pcb
        .board_polygon()
        .iter()
        .map(|p| [um_signed(p[0].mm64()), um_signed(h - p[1].mm64())])
        .collect();
    if poly.len() < 2 {
        return vec![];
    }
    (0..poly.len())
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            format!(
                "389{}{:<25}{}{}{}{}",
                field("BOARD_EDGE", NET_WIDTH),
                "",
                signed(a[0]),
                signed(a[1]),
                signed(b[0]),
                signed(b[1]),
            )
        })
        .collect()
}

/// Pad centre in board millimetres (y down), turned and mirrored like the part.
fn pad_board_mm(f: &Footprint, pos: [crate::units::Nm; 2]) -> (f64, f64) {
    let (mut x, y) = (pos[0].mm64(), pos[1].mm64());
    if f.bottom {
        x = -x;
    }
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    (f.pos[0].mm64() + x * c - y * s, f.pos[1].mm64() + x * s + y * c)
}

/// Millimetres to unsigned micrometre-style units (0.001 mm), rounded.
fn um(mm: f64) -> i64 {
    ((mm * 1000.0).round() as i64).clamp(0, 99_999)
}

/// Millimetres to signed 0.001 mm units for a coordinate field.
fn um_signed(mm: f64) -> i64 {
    ((mm * 1000.0).round() as i64).clamp(-COORD_MAX, COORD_MAX)
}

/// Signed coordinate field: sign and 7 digits (8 characters).
fn signed(v: i64) -> String {
    format!("{}{:07}", if v < 0 { '-' } else { '+' }, v.abs().min(COORD_MAX))
}

/// Zero-padded unsigned field of `width` digits; larger values are clamped to the field.
fn num(v: i64, width: usize) -> String {
    let max = 10i64.pow(width as u32) - 1;
    format!("{:0width$}", v.clamp(0, max), width = width)
}

/// Field of exactly `width` characters: ASCII only, blanks become `_`, longer text is cut.
fn field(s: &str, width: usize) -> String {
    let t: String = ascii_text(s).chars().take(width).collect();
    format!("{t:<width$}")
}

/// ASCII letters, digits and the usual punctuation; anything else becomes `_`.
fn ascii_text(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_graphic() { c } else { '_' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, DocKind, Document, Project, Via};
    use crate::units::Nm;

    fn demo_board() -> Pcb {
        let ws = demo_workspace();
        let project: &Project = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        let doc: &Document = project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap();
        match &doc.kind {
            DocKind::Pcb(p) => (**p).clone(),
            _ => unreachable!(),
        }
    }

    /// Board with nets on every pad and one via, so the file has records to check.
    fn netted_board() -> Pcb {
        let mut pcb = demo_board();
        let gnd = pcb.add_net("GND", "Default");
        let long = pcb.add_net("A_VERY_LONG_NET_NAME_FOR_TESTS", "Default");
        let mut k = 0;
        for fi in 0..pcb.footprints.len() {
            let Some(def) = pcb.def_of(&pcb.footprints[fi]).cloned() else {
                continue;
            };
            for pad in &def.pads {
                k += 1;
                let net = if k % 2 == 0 { gnd } else { long };
                pcb.set_pad_net(fi, &pad.number, net);
            }
        }
        pcb.vias.push(Via {
            pos: [Nm::from_mm(46.0), Nm::from_mm(8.0)],
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: gnd,
            ..Default::default()
        });
        pcb
    }

    fn expected_points(pcb: &Pcb) -> usize {
        let pads: usize = pcb
            .footprints
            .iter()
            .filter_map(|f| pcb.def_of(f).map(|d| (f, d)))
            .map(|(f, d)| d.pads.iter().filter(|p| !pcb.pad_net(f, &p.number).is_none()).count())
            .sum();
        pads + pcb.vias.iter().filter(|v| !v.net.is_none()).count()
    }

    fn record_lines(text: &str) -> Vec<&str> {
        text.lines().filter(|l| l.starts_with("317") || l.starts_with("327")).collect()
    }

    #[test]
    fn one_record_per_netted_pad_and_via_and_ends_with_999() {
        let pcb = netted_board();
        let text = text(&pcb, "Demo");
        let recs = record_lines(&text);
        assert_eq!(recs.len(), expected_points(&pcb));
        assert!(recs.len() > 3, "demo board should have netted pads");
        assert_eq!(text.lines().last(), Some("999"));
        assert!(text.contains("P UNITS CUST 1\n"));
        assert!(text.lines().any(|l| l == "P DIM N"));
    }

    #[test]
    fn columns_sit_at_the_specified_positions() {
        let pcb = netted_board();
        let text = text(&pcb, "Demo");
        let rec = *record_lines(&text).first().unwrap();
        assert_eq!(rec.len(), 80, "{rec:?}");
        // Slices are 0-based: column c is index c - 1.
        assert!(matches!(&rec[0..3], "317" | "327"));
        assert_eq!(&rec[26..27], "-", "dash in column 27");
        assert!(rec[27..31].trim_end().chars().all(|c| c.is_ascii_graphic()), "pin in 28-31");
        assert_eq!(&rec[31..32], " ", "column 32");
        assert!(rec[32..36].chars().all(|c| c.is_ascii_digit()), "hole in 33-36");
        assert!(matches!(&rec[36..37], "P" | " "), "plated flag in 37");
        assert_eq!(&rec[37..38], " ", "column 38");
        assert!(matches!(&rec[38..41], "A00" | "A01" | "A02"), "access in 39-41");
        assert_eq!(&rec[41..42], " ", "column 42");
        assert!(matches!(&rec[42..43], "+" | "-"), "X sign in 43");
        assert!(rec[43..50].chars().all(|c| c.is_ascii_digit()), "X digits in 44-50");
        assert!(matches!(&rec[50..51], "+" | "-"), "Y sign in 51");
        assert!(rec[51..58].chars().all(|c| c.is_ascii_digit()), "Y digits in 52-58");
        assert!(rec[58..68].chars().all(|c| c.is_ascii_digit()), "width and height in 59-68");
        assert!(rec[68..71].chars().all(|c| c.is_ascii_digit()), "rotation in 69-71");
        assert!(matches!(&rec[71..72], "0" | "1"), "mask code in 72");
        assert_eq!(&rec[72..80], "        ", "blank 73-80");
    }

    #[test]
    fn via_records_say_via_and_are_plated_through() {
        let pcb = netted_board();
        let text = text(&pcb, "Demo");
        let via = text.lines().find(|l| l.len() >= 26 && &l[17..26] == "VIA      ").expect("a via record");
        assert!(via.starts_with("317"));
        assert_eq!(&via[36..37], "P");
        assert_eq!(&via[38..41], "A00");
        assert_eq!(&via[32..36], "0400", "0.4 mm hole in 0.001 mm");
        assert_eq!(&via[58..63], "00800", "0.8 mm via width");
        assert_eq!(&via[42..50], "+0046000", "X of the via");
        let y_up = ((pcb.board_max().1.mm64() - 8.0) * 1000.0).round() as i64;
        assert_eq!(&via[50..58], format!("+{y_up:07}"), "Y: board height minus 8 mm, up from the bottom");
    }

    #[test]
    fn long_net_names_are_aliased() {
        let pcb = netted_board();
        let text = text(&pcb, "Demo");
        let alias = text
            .lines()
            .find(|l| l.starts_with("P NNAME ") && l.ends_with("A_VERY_LONG_NET_NAME_FOR_TESTS"))
            .expect("alias line");
        let key = alias.split_whitespace().nth(2).unwrap().to_string();
        assert_eq!(key, "N001");
        let recs = record_lines(&text);
        assert!(recs.iter().any(|r| &r[3..17] == format!("{:<14}", "N001")), "alias in the net field");
        assert!(!recs.iter().any(|r| r.contains("A_VERY_LONG")), "full name never in a record");
        assert!(recs.iter().any(|r| &r[3..17] == format!("{:<14}", "GND")));
    }

    #[test]
    fn outline_gives_one_389_segment_per_edge() {
        let pcb = netted_board();
        let text = text(&pcb, "Demo");
        let segs: Vec<&str> = text.lines().filter(|l| l.starts_with("389")).collect();
        assert_eq!(segs.len(), pcb.board_polygon().len());
        assert_eq!(&segs[0][3..13], "BOARD_EDGE");
    }

    #[test]
    fn unnetted_pads_are_not_written() {
        let mut pcb = demo_board();
        pcb.vias.clear();
        for fi in 0..pcb.footprints.len() {
            pcb.footprints[fi].pad_nets.clear();
        }
        let text = text(&pcb, "Demo");
        assert!(record_lines(&text).is_empty());
        assert_eq!(text.lines().last(), Some("999"));
    }
}

#[cfg(test)]
mod job_tests {
    use crate::library::Library;
    use crate::model::{demo_workspace, OutputItem, OutputJob, OutputKind};
    use crate::output::job;

    #[test]
    fn job_writes_the_ipc_and_testpoint_files() {
        let project = demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-ipc356-job-unused"), false);
        let item = |name: &str, kind| OutputItem {
            name: name.into(),
            enabled: true,
            kind,
            folder: "Test".into(),
            variant: String::new(),
            settings: Default::default(),
        };
        let job = OutputJob {
            name: "t".into(),
            zip_sections: vec![],
            items: vec![item("IPC", OutputKind::Ipc356), item("TP", OutputKind::TestPoints)],
        };
        let (files, messages) = job::run(&project, &job, &lib);
        assert_eq!(messages, vec!["IPC: 1 file".to_string(), "TP: 2 files".to_string()], "{messages:?}");
        let ipc = files.iter().find(|f| f.name == "Fabrication/Test/IPC.ipc").expect("ipc file");
        assert!(String::from_utf8_lossy(&ipc.bytes).ends_with("999\n"));
        assert!(files
            .iter()
            .any(|f| f.name.starts_with("Assembly/Test/") && f.name.ends_with("-testpoints.csv")));
    }
}
