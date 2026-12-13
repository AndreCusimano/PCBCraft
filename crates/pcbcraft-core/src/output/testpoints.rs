//! Testpoint report: one row per testpoint (net, designator or via, pad, X, Y, probe side and
//! probe size), the nets that have two or more access points but no testpoint, as CSV and as a text
//! listing. MCP-free: the job runner and the testpoint MCP tool both call `report`.
//!
//! Positions are in millimetres with Y counted up from the bottom edge. A net with a single access
//! point is not listed as uncovered (nothing to test it against), the same rule as `auto_assign`.

use std::collections::{BTreeMap, HashSet};

use crate::board::testpoint::{self, Target};
use crate::model::{NetId, OutFile, Pcb};

/// One testpoint of the report.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Net name; empty when the copper has no net.
    pub net: String,
    /// Component designator, or "Via".
    pub designator: String,
    /// Pad number, or the via index (1-based in the listing, as in the model's `pad` text).
    pub pad: String,
    pub x_mm: f64,
    pub y_mm: f64,
    /// "Top" or "Bottom": the side the probe comes from.
    pub side: &'static str,
    /// Probe size: the via diameter, or the larger side of the pad.
    pub probe_mm: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Report {
    /// Sorted by net name, then designator and pad.
    pub rows: Vec<Row>,
    /// Names of the nets with two or more access points and no testpoint, sorted.
    pub uncovered: Vec<String>,
}

fn net_name(pcb: &Pcb, id: NetId) -> String {
    pcb.net(id).map_or_else(String::new, |n| n.name.clone())
}

fn size_mm(pcb: &Pcb, t: Target) -> f64 {
    match t {
        Target::Via(i) => pcb.vias.get(i).map_or(0.0, |v| v.dia.mm64()),
        Target::Pad { fp, pad } => pcb
            .footprints
            .get(fp)
            .and_then(|f| pcb.def_of(f))
            .and_then(|d| d.pads.get(pad))
            .map_or(0.0, |p| p.size[0].max(p.size[1]).mm64()),
    }
}

/// Builds the report of a board. Testpoints that do not resolve (missing object) are left out.
pub fn report(pcb: &Pcb) -> Report {
    let mut rows = vec![];
    let mut covered: HashSet<NetId> = HashSet::new();
    for tp in &testpoint::marks(pcb) {
        let Ok(t) = testpoint::resolve(pcb, tp) else {
            continue;
        };
        let Some(p) = testpoint::target_pos(pcb, t) else {
            continue;
        };
        let net = testpoint::target_net(pcb, t);
        if !net.is_none() {
            covered.insert(net);
        }
        let designator = match t {
            Target::Via(_) => "Via".to_string(),
            Target::Pad { .. } => tp.designator.clone(),
        };
        rows.push(Row {
            net: net_name(pcb, net),
            designator,
            pad: tp.pad.clone(),
            x_mm: p[0],
            // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
            y_mm: pcb.board_max().1.mm64() - p[1],
            side: if tp.bottom { "Bottom" } else { "Top" },
            probe_mm: size_mm(pcb, t),
        });
    }
    rows.sort_by(|a, b| (&a.net, &a.designator, &a.pad).cmp(&(&b.net, &b.designator, &b.pad)));

    // Access points per net: netted pads and vias.
    let mut access: BTreeMap<NetId, usize> = BTreeMap::new();
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            let n = pcb.pad_net(f, &pad.number);
            if !n.is_none() {
                *access.entry(n).or_default() += 1;
            }
        }
    }
    for v in &pcb.vias {
        if !v.net.is_none() {
            *access.entry(v.net).or_default() += 1;
        }
    }
    let mut uncovered: Vec<String> = access
        .iter()
        .filter(|(id, count)| **count >= 2 && !covered.contains(id))
        .map(|(id, _)| net_name(pcb, *id))
        .collect();
    uncovered.sort();
    Report { rows, uncovered }
}

/// CSV text: header and one line per row. Text fields with commas or quotes are quoted.
pub fn csv(r: &Report) -> String {
    let mut s = String::from("Net,Designator,Pad,X(mm),Y(mm),Side,Probe(mm)\n");
    for row in &r.rows {
        s.push_str(&format!(
            "{},{},{},{:.3},{:.3},{},{:.3}\n",
            csv_field(&row.net),
            csv_field(&row.designator),
            csv_field(&row.pad),
            row.x_mm,
            row.y_mm,
            row.side,
            row.probe_mm
        ));
    }
    s
}

/// Text listing: the rows as aligned columns, then the nets without a testpoint.
pub fn text(r: &Report) -> String {
    let mut s = String::from("Testpoint report\n\n");
    s.push_str(&format!("{} testpoints\n\n", r.rows.len()));
    s.push_str(&format!(
        "{:<24}{:<12}{:<8}{:>10}{:>10}  {:<7}{:>10}\n",
        "Net", "Designator", "Pad", "X (mm)", "Y (mm)", "Side", "Probe (mm)"
    ));
    for row in &r.rows {
        s.push_str(&format!(
            "{:<24}{:<12}{:<8}{:>10.3}{:>10.3}  {:<7}{:>10.3}\n",
            row.net, row.designator, row.pad, row.x_mm, row.y_mm, row.side, row.probe_mm
        ));
    }
    s.push('\n');
    if r.uncovered.is_empty() {
        s.push_str("Every net with more than one access point has a testpoint.\n");
    } else {
        s.push_str(&format!("Nets without a testpoint ({}):\n", r.uncovered.len()));
        for n in &r.uncovered {
            s.push_str(&format!("  {n}\n"));
        }
    }
    s
}

/// The two report files of a board: `<prefix>-testpoints.csv` and `<prefix>-testpoints.txt`.
pub fn files(pcb: &Pcb, prefix: &str) -> Vec<OutFile> {
    let r = report(pcb);
    vec![
        OutFile {
            name: format!("{prefix}-testpoints.csv"),
            bytes: csv(&r).into_bytes(),
        },
        OutFile {
            name: format!("{prefix}-testpoints.txt"),
            bytes: text(&r).into_bytes(),
        },
    ]
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, DocKind, Via};
    use crate::units::Nm;

    fn board(mut pcb: Pcb) -> Pcb {
        pcb.testpoints.clear();
        pcb
    }

    fn demo_board() -> Pcb {
        let ws = demo_workspace();
        let project = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        let doc = project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap();
        match &doc.kind {
            DocKind::Pcb(p) => board((**p).clone()),
            _ => unreachable!(),
        }
    }

    /// Two nets of two pads each (GND on pads 1 of the first two footprints, SIG on the others),
    /// plus a third net with one pad only, which is never listed as uncovered.
    fn two_net_board() -> Pcb {
        let mut pcb = demo_board();
        let gnd = pcb.add_net("GND", "Default");
        let sig = pcb.add_net("SIG,1", "Default");
        let lone = pcb.add_net("LONE", "Default");
        let mut slots: Vec<(usize, String)> = vec![];
        for fi in 0..pcb.footprints.len() {
            let Some(def) = pcb.def_of(&pcb.footprints[fi]) else {
                continue;
            };
            for pad in def.pads.iter().take(2) {
                slots.push((fi, pad.number.clone()));
            }
        }
        assert!(slots.len() >= 5, "demo board has enough pads");
        pcb.set_pad_net(slots[0].0, &slots[0].1, gnd);
        pcb.set_pad_net(slots[1].0, &slots[1].1, gnd);
        pcb.set_pad_net(slots[2].0, &slots[2].1, sig);
        pcb.set_pad_net(slots[3].0, &slots[3].1, sig);
        pcb.set_pad_net(slots[4].0, &slots[4].1, lone);
        pcb
    }

    #[test]
    fn empty_board_lists_every_multi_pad_net_as_uncovered() {
        let pcb = two_net_board();
        let r = report(&pcb);
        assert!(r.rows.is_empty());
        assert!(r.uncovered.contains(&"GND".to_string()), "{:?}", r.uncovered);
        assert!(r.uncovered.contains(&"SIG,1".to_string()), "{:?}", r.uncovered);
        assert!(!r.uncovered.contains(&"LONE".to_string()), "single-pad nets are not tested");
        assert!(r.uncovered.windows(2).all(|w| w[0] <= w[1]), "sorted");
    }

    #[test]
    fn testpoints_cover_their_nets_and_are_counted() {
        let mut pcb = two_net_board();
        let (fi0, pad0) = first_netted_pad(&pcb, "GND");
        let des = pcb.footprints[fi0].designator.clone();
        testpoint::add(&mut pcb, &des, &pad0, false).unwrap();
        let r = report(&pcb);
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.rows[0].net, "GND");
        assert_eq!(r.rows[0].designator, des);
        assert_eq!(r.rows[0].side, "Top");
        assert!(!r.uncovered.contains(&"GND".to_string()), "GND is covered now");
        assert!(r.uncovered.contains(&"SIG,1".to_string()));
    }

    #[test]
    fn via_testpoint_row_and_probe_size() {
        let mut pcb = two_net_board();
        let sig = pcb.net_by_name("SIG,1").unwrap();
        pcb.vias.push(Via {
            pos: [Nm::from_mm(10.0), Nm::from_mm(5.0)],
            dia: Nm::from_mm(0.9),
            hole: Nm::from_mm(0.4),
            net: sig,
            ..Default::default()
        });
        let idx = pcb.vias.len() - 1;
        testpoint::add(&mut pcb, "", &idx.to_string(), true).unwrap();
        let r = report(&pcb);
        assert_eq!(r.rows.len(), 1);
        let row = &r.rows[0];
        assert_eq!(row.designator, "Via");
        assert_eq!(row.net, "SIG,1");
        assert_eq!(row.side, "Bottom");
        assert!((row.probe_mm - 0.9).abs() < 1e-9);
        assert!((row.x_mm - 10.0).abs() < 1e-9);
        assert!((row.y_mm - (pcb.board_max().1.mm64() - 5.0)).abs() < 1e-9);
        assert!(r.uncovered.contains(&"GND".to_string()));
        assert!(!r.uncovered.contains(&"SIG,1".to_string()));
    }

    #[test]
    fn csv_and_text_carry_the_rows() {
        let mut pcb = two_net_board();
        let (fi0, pad0) = first_netted_pad(&pcb, "GND");
        let des = pcb.footprints[fi0].designator.clone();
        testpoint::add(&mut pcb, &des, &pad0, false).unwrap();
        let r = report(&pcb);
        let csv = csv(&r);
        assert_eq!(csv.lines().count(), 2, "{csv}");
        assert!(csv.lines().nth(1).unwrap().starts_with("GND,"));
        let txt = text(&r);
        assert!(txt.contains("1 testpoints"));
        assert!(txt.contains(&format!("Nets without a testpoint ({}):", r.uncovered.len())));
        assert!(txt.contains("  SIG,1"));
        let files = files(&pcb, "Demo");
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Demo-testpoints.csv", "Demo-testpoints.txt"]);
    }

    #[test]
    fn quoted_fields_in_csv() {
        assert_eq!(csv_field("SIG,1"), "\"SIG,1\"");
        assert_eq!(csv_field("A\"B"), "\"A\"\"B\"");
        assert_eq!(csv_field("GND"), "GND");
    }

    fn first_netted_pad(pcb: &Pcb, net: &str) -> (usize, String) {
        let id = pcb.net_by_name(net).unwrap();
        for (fi, f) in pcb.footprints.iter().enumerate() {
            let Some(def) = pcb.def_of(f) else { continue };
            for pad in &def.pads {
                if pcb.pad_net(f, &pad.number) == id {
                    return (fi, pad.number.clone());
                }
            }
        }
        panic!("no pad on {net}");
    }
}
