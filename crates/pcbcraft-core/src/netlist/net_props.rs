//! What the Properties of a schematic wire show about the directives attached to its net, wherever they are in the
//! project: the net classes of its Parameter Sets (`class_sources`), its Differential Pair (`net_pair`), and the
//! details of one class for the class window (`class_detail`). A directive draws no name on the sheet: this is where
//! its class or pair shows.

use super::pairs::{pair_nets, partner_names};
use super::Netlist;
use crate::model::{DocKind, Pcb, Project};

/// One net class of a net, with the Parameter Set that gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassSource {
    pub class: String,
    /// The sheet of the Parameter Set (document id and name) and its stem point.
    pub doc: u64,
    pub sheet: String,
    pub pos: [f32; 2],
}

/// The Differential Pair of a net that carries a Differential Pair directive.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NetPair {
    /// The pair name (the stem of the names: USB for USB_P), "" when the net name has no pair suffix.
    pub stem: String,
    /// This net is the positive side.
    pub positive: bool,
    /// The partner net that has a Differential Pair directive too (the pair is made). None: the matching wire is missing.
    pub partner: Option<String>,
    /// A net with a matching name that has no Differential Pair directive (when `partner` is None).
    pub unmarked: Option<String>,
    /// The partner names expected from this net's name (`pairs::partner_names`).
    pub expected: Vec<String>,
}

/// The net classes the Parameter Sets of the project give `net`, one row per Parameter Set (a class named by two
/// Parameter Sets is listed twice, each with its sheet). Parameter Sets with no class are left out.
pub fn class_sources(project: &Project, nl: &Netlist, net: &str) -> Vec<ClassSource> {
    let mut out = vec![];
    if net.is_empty() {
        return out;
    }
    for d in nl.directives.iter().filter(|d| !d.diff && d.net == net) {
        let Some(doc) = project.docs.iter().find(|x| x.id == d.doc) else { continue };
        let DocKind::Sheet(s) = &doc.kind else { continue };
        let Some(p) = s.param_sets.iter().find(|p| p.pos == d.pos) else { continue };
        if p.class.is_empty() || out.iter().any(|c: &ClassSource| c.class == p.class && c.doc == d.doc && c.pos == d.pos) {
            continue;
        }
        out.push(ClassSource {
            class: p.class.clone(),
            doc: d.doc,
            sheet: doc.name.clone(),
            pos: d.pos,
        });
    }
    out
}

/// The Differential Pair of `net` when a Differential Pair directive is attached to it (on any sheet), else None.
pub fn net_pair(nl: &Netlist, net: &str) -> Option<NetPair> {
    if net.is_empty() || !nl.directives.iter().any(|d| d.diff && d.net == net) {
        return None;
    }
    let Some((stem, positive, expected)) = partner_names(net) else {
        return Some(NetPair::default());
    };
    let made = nl.diff_pairs.iter().find(|p| p.positive == net || p.negative == net);
    let partner = made.map(|p| if p.positive == net { p.negative.clone() } else { p.positive.clone() });
    let stem = made.map_or(stem, |p| p.name.clone());
    let unmarked = match partner {
        Some(_) => None,
        None => nl
            .nets
            .iter()
            .map(|n| &n.name)
            .find(|n| *n != net && !pair_nets(&[net.to_string(), (*n).clone()]).0.is_empty())
            .cloned(),
    };
    Some(NetPair {
        stem,
        positive,
        partner,
        unmarked,
        expected,
    })
}

/// One member net of a class: the net and, per sheet, how many of its wires there are.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassMember {
    pub net: String,
    /// (sheet name, wires of the net on it).
    pub sheets: Vec<(String, usize)>,
}

/// What the class window shows of a net class.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ClassDetail {
    pub name: String,
    /// "Net Class".
    pub kind: &'static str,
    /// Where the class comes from: "Parameter Set on <sheet>" for each Parameter Set naming it, "Board <name>" when the
    /// board has a class of that name.
    pub origins: Vec<String>,
    /// The nets the Parameter Sets put in the class.
    pub members: Vec<ClassMember>,
    /// The nets of the board class (after Update PCB), when the board has it.
    pub board_members: Vec<String>,
    /// The class values: (parameter, value in mm), from the project's class (or the board's).
    pub params: Vec<(String, String)>,
    /// Board rules scoped to the class: (rule name, kind, scope).
    pub rules: Vec<(String, String, String)>,
}

/// The wires of each net on each sheet of the project: (net, sheet name) -> count.
fn wires_by_net(project: &Project, nl: &Netlist) -> Vec<(String, String, usize)> {
    let mut out: Vec<(String, String, usize)> = vec![];
    for d in &project.docs {
        let DocKind::Sheet(s) = &d.kind else { continue };
        let pins: Vec<(String, [f32; 2])> = nl
            .nets
            .iter()
            .flat_map(|n| n.pins.iter().filter(|q| q.doc == d.id).map(move |q| (n.name.clone(), q.pos)))
            .collect();
        for w in &s.wires {
            // The net at any point of the wire, else a port or off-sheet connector on it, else its automatic name.
            let named = w.points.iter().find_map(|p| crate::sheet_geom::highlight::net_name_at(s, *p, &pins));
            let port = || {
                let ports = s.ports.iter().map(|x| (x.pos, &x.name)).chain(s.off_sheets.iter().map(|x| (x.pos, &x.name)));
                ports
                    .into_iter()
                    .find(|(at, _)| super::extract_build::on_wire(*at, &w.points))
                    .map(|(_, n)| n.clone())
            };
            let net = named
                .or_else(port)
                .unwrap_or_else(|| if w.net_no > 0 { format!("Net{}", w.net_no) } else { String::new() });
            match out.iter_mut().find(|(n, sh, _)| *n == net && *sh == d.name) {
                Some(e) => e.2 += 1,
                None => out.push((net, d.name.clone(), 1)),
            }
        }
    }
    out
}

fn mm(v: crate::units::Nm) -> String {
    format!("{:.3} mm", v.mm64())
}

/// The details of net class `class`: its Parameter Sets, the nets they put in it (with their wires per sheet), the
/// board class of that name if a board has one, the class values and the board rules scoped to it.
pub fn class_detail(project: &Project, nl: &Netlist, class: &str) -> ClassDetail {
    let mut d = ClassDetail {
        name: class.to_string(),
        kind: "Net Class",
        ..Default::default()
    };
    let wires = wires_by_net(project, nl);
    for (net, _) in nl.net_class_of.iter().filter(|(_, c)| c == class) {
        if d.members.iter().any(|m| m.net == *net) {
            continue;
        }
        let sheets = wires.iter().filter(|(n, _, _)| n == net).map(|(_, s, k)| (s.clone(), *k)).collect();
        d.members.push(ClassMember { net: net.clone(), sheets });
    }
    for x in nl.directives.iter().filter(|x| !x.diff) {
        let Some(doc) = project.docs.iter().find(|o| o.id == x.doc) else { continue };
        let DocKind::Sheet(s) = &doc.kind else { continue };
        if s.param_sets.iter().any(|p| p.pos == x.pos && p.class == class) {
            let o = format!("Parameter Set on {}", doc.name);
            if !d.origins.contains(&o) {
                d.origins.push(o);
            }
        }
    }
    let board: Option<(&str, &Pcb)> = project.docs.iter().find_map(|o| match &o.kind {
        DocKind::Pcb(b) => Some((o.name.as_str(), b.as_ref())),
        _ => None,
    });
    let mut values = project.net_class_list().into_iter().find(|c| c.name == class);
    if let Some((name, b)) = board {
        if let Some(bc) = b.net_classes.iter().find(|c| c.name == class) {
            d.origins.push(format!("Board {name}"));
            values = values.or_else(|| Some(bc.clone()));
            d.board_members = b.nets.iter().filter(|n| n.all_classes().any(|c| c == class)).map(|n| n.name.clone()).collect();
        }
        let tag = format!("InNetClass('{class}')");
        for r in &b.rules.rules {
            let scopes = [crate::model::rules::scope_as_query(&r.scope), crate::model::rules::scope_as_query(&r.scope2)];
            if scopes.iter().any(|s| s.contains(&tag)) {
                let scope = crate::model::rules::scope_label(&r.scope);
                d.rules.push((r.name.clone(), r.kind.kind_name().to_string(), scope));
            }
        }
    }
    if let Some(c) = values {
        d.params = vec![
            ("Track Width".into(), mm(c.track_width)),
            ("Clearance".into(), mm(c.clearance)),
            ("Via Diameter".into(), mm(c.via_dia)),
            ("Via Hole".into(), mm(c.via_hole)),
        ];
    }
    d
}
