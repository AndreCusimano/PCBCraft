//! Netlist files. Formats:
//! - "pcbcraft": pretty JSON of `Netlist`, with a top-level `"format": "pcbcraft-netlist"` and
//!   `"version": 1`. `import_pcbcraft` reads it back.
//! - "csv": header `Net,Designator,Pin,PinName,PinType`, one row per pin, nets sorted by name.
//! - "spice": a SPICE-style deck, one line per component, for a later simulator (rules below).

use super::{Netlist, NlNet};
use crate::model::PinType;
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const FORMATS: [&str; 3] = ["pcbcraft", "csv", "spice"];
pub const PCBCRAFT_FORMAT: &str = "pcbcraft-netlist";
pub const PCBCRAFT_VERSION: u64 = 1;

/// SPICE device letters. A component whose designator starts with one of these is written as a
/// device line (`R1 n1 n2 10k`); any other letter is written as a subcircuit call (`XOA1 ... LM358`).
/// The list is the one of the spec (R C L D Q M J U X V I). Caution: in real SPICE `U` is a lossless
/// line and `I` a current source, so IC designators such as `U1` or `IC1` come out as device lines.
/// Change this constant to change the rule.
// U (ICs) and I (IC1...) are left out on purpose: in real SPICE they mean a transmission line and a
// current source, so ICs are written as subcircuit calls (XU1 ...).
const SPICE_DEVICE_LETTERS: &str = "RCLDQMJXV";

/// Net names (case-insensitive) that are the reference node. They are written as `0`, which is
/// also the SPICE ground node name.
const GROUND_NAMES: [&str; 3] = ["GND", "0V", "VSS"];

/// Text of a netlist in `format` ("pcbcraft", "csv" or "spice"). The SPICE title has no project
/// name here; use `export_for_project` to give one.
pub fn export(netlist: &Netlist, format: &str) -> Result<String, String> {
    export_for_project(netlist, format, "")
}

/// Like `export`; `project` is the name in the SPICE title line (`* <project> netlist (PCBCraft)`,
/// "Untitled" when empty). The other formats ignore it.
pub fn export_for_project(netlist: &Netlist, format: &str, project: &str) -> Result<String, String> {
    match format {
        "pcbcraft" => export_pcbcraft(netlist),
        "csv" => Ok(export_csv(netlist)),
        "spice" => Ok(export_spice(netlist, project)),
        _ => Err(format!("Unknown netlist format '{format}' (use one of {})", FORMATS.join(", "))),
    }
}

/// Writes `export(netlist, format)` to `path`, creating the folders above it.
pub fn export_to_file(netlist: &Netlist, format: &str, path: &Path) -> Result<(), String> {
    let text = export(netlist, format)?;
    write_text(path, &text)
}

/// Writes `text` to `path`, creating the folders above it.
pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

// ---------------------------------------------------------------- pcbcraft

/// The netlist as JSON, with `format` and `version` as the first two keys.
pub fn export_pcbcraft(netlist: &Netlist) -> Result<String, String> {
    let Value::Object(fields) = serde_json::to_value(netlist).map_err(|e| e.to_string())? else {
        return Err("The netlist did not serialize to a JSON object".into());
    };
    let mut out = Map::new();
    out.insert("format".into(), Value::from(PCBCRAFT_FORMAT));
    out.insert("version".into(), Value::from(PCBCRAFT_VERSION));
    out.extend(fields);
    serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())
}

/// Reads a "pcbcraft" netlist file. Rejects other JSON, other formats and other versions.
pub fn import_pcbcraft(text: &str) -> Result<Netlist, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|e| format!("Not a PCBCraft netlist: {e}"))?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "Not a PCBCraft netlist: the top level is not an object".to_string())?;
    let tag = obj.remove("format");
    if tag.as_ref().and_then(Value::as_str) != Some(PCBCRAFT_FORMAT) {
        return Err(format!(
            "Not a PCBCraft netlist (format {})",
            tag.map(|t| t.to_string()).unwrap_or_else(|| "missing".into())
        ));
    }
    match obj.remove("version").and_then(|v| v.as_u64()) {
        Some(PCBCRAFT_VERSION) => {}
        Some(v) => return Err(format!("Unsupported netlist version {v} (this build reads version {PCBCRAFT_VERSION})")),
        None => return Err("The netlist file has no version".into()),
    }
    serde_json::from_value(value).map_err(|e| format!("Bad netlist data: {e}"))
}

// ---------------------------------------------------------------- csv

/// `Net,Designator,Pin,PinName,PinType`, one row per pin. Nets are sorted by name, and the pins of a
/// net keep their order in the netlist. Fields with a comma, quote or line break are quoted, and
/// quotes inside are doubled (RFC 4180). A net without pins gives no rows.
pub fn export_csv(netlist: &Netlist) -> String {
    let mut out = String::from("Net,Designator,Pin,PinName,PinType\n");
    let mut nets: Vec<&NlNet> = netlist.nets.iter().collect();
    nets.sort_by(|a, b| a.name.cmp(&b.name));
    for net in nets {
        for p in &net.pins {
            let fields = [
                csv_field(&net.name),
                csv_field(&p.designator),
                csv_field(&p.pin),
                csv_field(&p.pin_name),
                csv_field(ptype_name(p.ptype)),
            ];
            out.push_str(&fields.join(","));
            out.push('\n');
        }
    }
    out
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn ptype_name(t: PinType) -> &'static str {
    match t {
        PinType::Input => "Input",
        PinType::Output => "Output",
        PinType::Bidirectional => "Bidirectional",
        PinType::Passive => "Passive",
        PinType::Power => "Power",
        PinType::OpenCollector => "OpenCollector",
        PinType::OpenEmitter => "OpenEmitter",
        PinType::HiZ => "HiZ",
    }
}

// ---------------------------------------------------------------- spice

/// SPICE deck. Rules:
/// - First line `* <project> netlist (PCBCraft)` (a SPICE comment), last line `.end`.
/// - One line per component: `<head> <node per pin> <value>`. The pins come in pin-number order
///   (numbers compared as numbers, so 2 comes before 10; other pin names after them, alphabetically).
/// - `<head>` is the sanitized designator for a device letter (see `SPICE_DEVICE_LETTERS`), else
///   `X<designator>` (subcircuit call).
/// - Node of a pin = the node of its net. A net named GND, VSS or 0V (any case) or `0` is node `0`.
///   Other net names are sanitized: every character that is not an ASCII letter, digit or `_`
///   becomes `_`. Two different nets that sanitize to the same name get `_2`, `_3`, ... after it.
/// - A pin on no net gets its own node `NC_<designator>_<pin>` (sanitized, made unique the same way).
/// - `<value>` is the component value with each run of blanks turned into `_`; it is left out when
///   the value is empty.
/// - An empty project name gives the title "Untitled".
pub fn export_spice(netlist: &Netlist, project: &str) -> String {
    let title = match project.trim() {
        "" => "Untitled",
        p => p,
    };
    let mut out = format!("* {title} netlist (PCBCraft)\n");

    // Node names of the nets. "0" is reserved for ground.
    let mut used: HashSet<String> = HashSet::from(["0".to_string()]);
    let mut net_node: HashMap<&str, String> = HashMap::new();
    for net in &netlist.nets {
        if net_node.contains_key(net.name.as_str()) {
            continue;
        }
        let node = if is_ground(&net.name) {
            "0".to_string()
        } else {
            unique_node(&mut used, &sanitize(&net.name))
        };
        net_node.insert(net.name.as_str(), node);
    }

    // Pins per designator: (pin number, net name or None for an unconnected pin).
    let mut pins: HashMap<&str, Vec<(&str, Option<&str>)>> = HashMap::new();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let connected = netlist.nets.iter().flat_map(|n| n.pins.iter().map(move |p| (p, Some(n.name.as_str()))));
    let free = netlist.unconnected.iter().map(|p| (p, None));
    for (p, net) in connected.chain(free) {
        if seen.insert((p.designator.as_str(), p.pin.as_str())) {
            pins.entry(p.designator.as_str()).or_default().push((p.pin.as_str(), net));
        }
    }

    // Components in their order, then designators that have pins but no component entry.
    let mut order: Vec<&str> = netlist.components.iter().map(|c| c.designator.as_str()).collect();
    let mut rest: Vec<&str> = pins.keys().copied().filter(|d| !order.contains(d)).collect();
    rest.sort();
    order.extend(rest);

    let mut done: HashSet<&str> = HashSet::new();
    for des in order {
        if !done.insert(des) {
            continue;
        }
        let mut list = pins.remove(des).unwrap_or_default();
        list.sort_by(|a, b| pin_order(a.0, b.0));

        let mut fields = vec![spice_head(des)];
        for (pin, net) in list {
            let node = match net {
                Some(n) => net_node.get(n).cloned().unwrap_or_default(),
                None => unique_node(&mut used, &format!("NC_{}_{}", sanitize(des), sanitize(pin))),
            };
            fields.push(node);
        }
        let value = netlist
            .component(des)
            .map(|c| c.value.split_whitespace().collect::<Vec<_>>().join("_"))
            .unwrap_or_default();
        if !value.is_empty() {
            fields.push(value);
        }
        out.push_str(&fields.join(" "));
        out.push('\n');
    }
    out.push_str(".end\n");
    out
}

/// Line head of a component: its sanitized designator for a device letter, else `X<designator>`.
fn spice_head(designator: &str) -> String {
    let s = sanitize(designator);
    let device = s.chars().next().is_some_and(|c| SPICE_DEVICE_LETTERS.contains(c.to_ascii_uppercase()));
    if device {
        s
    } else {
        format!("X{s}")
    }
}

fn is_ground(name: &str) -> bool {
    name == "0" || GROUND_NAMES.iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// Keeps ASCII letters, digits and `_`; every other character becomes `_`. Empty gives `_`.
fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if t.is_empty() {
        "_".into()
    } else {
        t
    }
}

/// `base`, or `base_2`, `base_3`, ... the first one not used yet; records the result as used.
fn unique_node(used: &mut HashSet<String>, base: &str) -> String {
    let mut cand = base.to_string();
    let mut k = 2;
    while used.contains(&cand) {
        cand = format!("{base}_{k}");
        k += 1;
    }
    used.insert(cand.clone());
    cand
}

/// Pin numbers: numeric ones first, by value; then the others, as text.
fn pin_order(a: &str, b: &str) -> Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        _ => a.cmp(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::{NlComponent, PinRef, SchLocation};

    fn pr(des: &str, pin: &str, name: &str, ptype: PinType) -> PinRef {
        PinRef {
            part_uid: 1,
            unit: 0,
            designator: des.into(),
            pin: pin.into(),
            pin_name: name.into(),
            ptype,
            doc: 1,
            pos: [0.0, 0.0],
        }
    }

    fn net(name: &str, pins: Vec<PinRef>) -> NlNet {
        NlNet {
            name: name.into(),
            named: true,
            pins,
            has_power_port: false,
        }
    }

    fn comp(des: &str, value: &str) -> NlComponent {
        NlComponent {
            part_uid: 1,
            designator: des.into(),
            value: value.into(),
            ..Default::default()
        }
    }

    #[test]
    fn net_tie_keeps_its_two_nets_distinct() {
        // A net-tie T1 with pad 1 on AGND and pad 2 on DGND: the nets stay two nets in every format.
        let mut tie = comp("T1", "0R");
        tie.net_tie = true;
        let nl = Netlist {
            nets: vec![
                net("AGND", vec![pr("T1", "1", "A", PinType::Passive)]),
                net("DGND", vec![pr("T1", "2", "B", PinType::Passive)]),
            ],
            components: vec![tie],
            ..Default::default()
        };
        let csv = export_csv(&nl);
        assert!(csv.contains("AGND,T1,1,A,") && csv.contains("DGND,T1,2,B,"), "{csv}");
        let back = import_pcbcraft(&export_pcbcraft(&nl).unwrap()).unwrap();
        assert_eq!(back.nets.len(), 2);
        assert!(back.components[0].net_tie);
        assert_eq!(back.net("DGND").unwrap().pins[0].pin, "2");
    }

    /// R1 (1: +5V, 2: OUT), C1 (1: OUT, 2: GND), OA1 (1: OUT, 2: unconnected, 10: GND).
    fn demo() -> Netlist {
        Netlist {
            nets: vec![
                net("+5V", vec![pr("R1", "1", "A", PinType::Power)]),
                net(
                    "OUT",
                    vec![
                        pr("R1", "2", "B", PinType::Passive),
                        pr("C1", "1", "", PinType::Passive),
                        pr("OA1", "1", "Q", PinType::Output),
                    ],
                ),
                net("GND", vec![pr("C1", "2", "", PinType::Passive), pr("OA1", "10", "GND", PinType::Power)]),
            ],
            components: vec![comp("R1", "10k"), comp("C1", "100n"), comp("OA1", "LM358")],
            unconnected: vec![pr("OA1", "2", "NC", PinType::Input)],
            ..Default::default()
        }
    }

    #[test]
    fn csv_exact_text_and_sorted_nets() {
        let n = Netlist {
            nets: vec![
                net("a,b", vec![pr("U1", "5", "Q\"1", PinType::Bidirectional)]),
                net("VCC", vec![pr("R1", "1", "A", PinType::Power)]),
                net("GND", vec![pr("C1", "2", "", PinType::Power)]),
            ],
            ..Default::default()
        };
        assert_eq!(
            export(&n, "csv").unwrap(),
            "Net,Designator,Pin,PinName,PinType\n\
             GND,C1,2,,Power\n\
             VCC,R1,1,A,Power\n\
             \"a,b\",U1,5,\"Q\"\"1\",Bidirectional\n"
        );
    }

    #[test]
    fn csv_quotes_line_breaks_and_empty_nets_give_no_rows() {
        let n = Netlist {
            nets: vec![net("empty", vec![]), net("two\nlines", vec![pr("R1", "1", "", PinType::Passive)])],
            ..Default::default()
        };
        assert_eq!(export_csv(&n), "Net,Designator,Pin,PinName,PinType\n\"two\nlines\",R1,1,,Passive\n");
    }

    #[test]
    fn spice_exact_text() {
        assert_eq!(
            export_for_project(&demo(), "spice", "Demo").unwrap(),
            "* Demo netlist (PCBCraft)\n\
             R1 _5V OUT 10k\n\
             C1 OUT 0 100n\n\
             XOA1 OUT NC_OA1_2 0 LM358\n\
             .end\n"
        );
    }

    #[test]
    fn spice_title_defaults_to_untitled() {
        let text = export(&demo(), "spice").unwrap();
        assert!(text.starts_with("* Untitled netlist (PCBCraft)\n"));
        assert!(text.ends_with(".end\n"));
    }

    #[test]
    fn spice_ground_names_map_to_zero() {
        let n = Netlist {
            nets: vec![
                net("gnd", vec![pr("R1", "1", "", PinType::Passive)]),
                net("0V", vec![pr("R1", "2", "", PinType::Passive)]),
                net("vss", vec![pr("R2", "1", "", PinType::Passive)]),
                net("0", vec![pr("R2", "2", "", PinType::Passive)]),
            ],
            components: vec![comp("R1", "1k"), comp("R2", "")],
            ..Default::default()
        };
        let text = export(&n, "spice").unwrap();
        assert_eq!(text, "* Untitled netlist (PCBCraft)\nR1 0 0 1k\nR2 0 0\n.end\n");
    }

    #[test]
    fn spice_sanitized_names_stay_unique() {
        let n = Netlist {
            nets: vec![
                net("A B", vec![pr("R1", "1", "", PinType::Passive)]),
                net("A_B", vec![pr("R1", "2", "", PinType::Passive)]),
            ],
            components: vec![comp("R1", "1k")],
            ..Default::default()
        };
        assert_eq!(export(&n, "spice").unwrap(), "* Untitled netlist (PCBCraft)\nR1 A_B A_B_2 1k\n.end\n");
    }

    #[test]
    fn spice_unconnected_pins_get_unique_nc_nodes() {
        let n = Netlist {
            components: vec![comp("S 1", "")],
            unconnected: vec![pr("S 1", "1", "", PinType::Passive), pr("S 1", "2", "", PinType::Passive)],
            ..Default::default()
        };
        // "S 1" is sanitized to "S_1"; S is not a device letter, so it is a subcircuit call.
        assert_eq!(export(&n, "spice").unwrap(), "* Untitled netlist (PCBCraft)\nXS_1 NC_S_1_1 NC_S_1_2\n.end\n");
    }

    #[test]
    fn spice_pins_in_numeric_order() {
        let n = Netlist {
            nets: vec![
                net("n10", vec![pr("Q1", "10", "", PinType::Passive)]),
                net("n2", vec![pr("Q1", "2", "", PinType::Passive)]),
                net("n1", vec![pr("Q1", "1", "", PinType::Passive)]),
            ],
            components: vec![comp("Q1", "BC547")],
            ..Default::default()
        };
        assert_eq!(export(&n, "spice").unwrap(), "* Untitled netlist (PCBCraft)\nQ1 n1 n2 n10 BC547\n.end\n");
    }

    #[test]
    fn spice_value_blanks_become_underscores() {
        let n = Netlist {
            nets: vec![net("a", vec![pr("R1", "1", "", PinType::Passive)])],
            components: vec![comp("R1", "  4k7  1%  ")],
            ..Default::default()
        };
        assert_eq!(export(&n, "spice").unwrap(), "* Untitled netlist (PCBCraft)\nR1 a 4k7_1%\n.end\n");
    }

    #[test]
    fn pcbcraft_round_trip() {
        let mut n = demo();
        n.warnings = vec![("Sheet symbol without child".into(), Some(SchLocation { doc: 2, pos: [1.5, 2.25] }))];
        n.floating = vec![("VDD".into(), SchLocation { doc: 1, pos: [0.5, 0.0] })];
        let text = export(&n, "pcbcraft").unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["format"], "pcbcraft-netlist");
        assert_eq!(v["version"], 1);
        assert_eq!(import_pcbcraft(&text).unwrap(), n);
    }

    #[test]
    fn pcbcraft_import_rejects_other_files() {
        assert!(import_pcbcraft("not json").is_err());
        assert!(import_pcbcraft("{\"nets\": []}").unwrap_err().contains("format"));
        let v2 = export(&demo(), "pcbcraft").unwrap().replace("\"version\": 1", "\"version\": 2");
        assert!(import_pcbcraft(&v2).unwrap_err().contains("version 2"));
    }

    #[test]
    fn unknown_format_is_an_error() {
        assert!(export(&demo(), "xml").unwrap_err().contains("Unknown netlist format"));
    }
}
