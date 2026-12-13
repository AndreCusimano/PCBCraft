//! The Reports group of the board's Active Bar: Net Lengths, Differential Pairs and
//! Test Points. Each one builds a `dlg_report::Report` table from the board, the same data the MCP
//! tools `net_length`, `diff_pair_report` and `testpoint_report` return. Board Information is
//! `Action::BoardInfo` (its own window).

use super::dlg_report::Report;
use super::*;
use crate::board::{length, testpoint};

/// One of the board report tables (the Reports group of the board bar until w18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcbReport {
    NetLengths,
    DiffPairs,
    TestPoints,
}

impl PcbReport {
    /// Builds the report for `pcb`.
    pub fn build(self, pcb: &Pcb) -> Report {
        match self {
            PcbReport::NetLengths => net_lengths(pcb),
            PcbReport::DiffPairs => diff_pairs(pcb),
            PcbReport::TestPoints => test_points(pcb),
        }
    }
}

/// Net Lengths: every net with copper, its routed length and its matched-length group (if any).
/// The group columns come from `length::matched_length_report`.
pub fn net_lengths(pcb: &Pcb) -> Report {
    let mut rep = Report::new("Net Lengths", &["Net", "Length (mm)", "Group", "Target (mm)", "Within tolerance"]);
    for n in pcb.nets.iter().filter(|n| !n.name.is_empty()) {
        let len = length::net_length(pcb, n.id);
        if len <= 0.0 {
            continue;
        }
        let matched = length::matched_length_report(pcb).into_iter().find(|r| r.1 == n.name);
        let (gname, target, ok) = match matched {
            Some((g, _, _, t, ok)) => (g, format!("{t:.3}"), if ok { "yes" } else { "no" }.to_string()),
            None => (String::new(), String::new(), String::new()),
        };
        rep.row(vec![n.name.clone(), format!("{len:.3}"), gname, target, ok]);
    }
    rep
}

/// Differential Pairs: the two legs' lengths, the uncoupled length and the rule's maximum.
pub fn diff_pairs(pcb: &Pcb) -> Report {
    let mut rep = Report::new(
        "Differential Pairs",
        &["Pair", "Positive (mm)", "Negative (mm)", "Uncoupled (mm)", "Max uncoupled (mm)", "Within rule"],
    );
    for (name, p_len, n_len, uncoupled) in length::diff_pair_report(pcb) {
        let positive = pcb
            .diff_pairs
            .iter()
            .find(|x| x.name == name)
            .and_then(|x| pcb.net(x.positive))
            .map_or(String::new(), |n| n.name.clone());
        let props = crate::model::rules::ObjectProps {
            net: Some(positive),
            ..Default::default()
        };
        let max = pcb.rules.diff_pair(&props).2.mm64();
        let ok = uncoupled <= max + 1e-9;
        rep.row(vec![
            name,
            format!("{p_len:.3}"),
            format!("{n_len:.3}"),
            format!("{uncoupled:.3}"),
            format!("{max:.3}"),
            if ok { "yes" } else { "no" }.to_string(),
        ]);
    }
    rep
}

/// Test Points: one row per test point, from the same CSV the MCP `testpoint_report` writes.
pub fn test_points(pcb: &Pcb) -> Report {
    let csv = testpoint::report_csv(pcb);
    let mut lines = csv.lines();
    let header: Vec<String> = lines.next().map(split_csv).unwrap_or_default();
    let cols: Vec<&str> = header.iter().map(String::as_str).collect();
    let mut rep = Report::new("Test Points", &cols);
    for line in lines.filter(|l| !l.trim().is_empty()) {
        rep.row(split_csv(line));
    }
    rep
}

/// Splits one CSV line into cells; double quotes group a cell and `""` is a quote in it.
pub fn split_csv(line: &str) -> Vec<String> {
    let mut cells = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => cells.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    cells.push(cur);
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;

    /// A 20 x 20 mm board with two nets: GND (one 5 mm track) and SIG (no copper).
    fn small_board() -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let gnd = pcb.add_net("GND", "Default");
        pcb.add_net("SIG", "Default");
        pcb.tracks.push(Track {
            layer: crate::model::Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::from_mm(1.0), Nm::from_mm(1.0)], [Nm::from_mm(6.0), Nm::from_mm(1.0)]],
            net: gnd,
            locked: false,
        });
        pcb
    }

    #[test]
    fn net_lengths_lists_only_nets_with_copper() {
        let pcb = small_board();
        let rep = net_lengths(&pcb);
        assert_eq!(rep.columns.len(), 5);
        assert_eq!(rep.rows.len(), 1, "SIG has no copper");
        assert_eq!(rep.rows[0][0], "GND");
        assert_eq!(rep.rows[0][1], "5.000");
        assert_eq!(rep.rows[0][2], "", "no length group");
    }

    #[test]
    fn diff_pairs_report_is_empty_without_pairs() {
        let rep = diff_pairs(&small_board());
        assert!(rep.rows.is_empty());
        assert_eq!(rep.columns[0], "Pair");
    }

    #[test]
    fn test_points_report_has_the_csv_header_and_no_rows_without_points() {
        let rep = test_points(&small_board());
        assert_eq!(rep.columns, ["Net", "Designator", "Pad", "X(mm)", "Y(mm)", "Side", "Size(mm)"]);
        assert!(rep.rows.is_empty());
    }

    #[test]
    fn csv_cells_honour_quotes() {
        assert_eq!(split_csv(r#"a,"b,c",d"#), ["a", "b,c", "d"]);
        assert_eq!(split_csv(r#""say ""hi""",x"#), [r#"say "hi""#, "x"]);
        assert_eq!(split_csv(""), [""]);
    }

    #[test]
    fn every_report_has_a_title() {
        for (r, title) in [
            (PcbReport::NetLengths, "Net Lengths"),
            (PcbReport::DiffPairs, "Differential Pairs"),
            (PcbReport::TestPoints, "Test Points"),
        ] {
            assert_eq!(r.build(&small_board()).title, title);
        }
    }
}
