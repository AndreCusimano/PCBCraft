//! Specctra-style design (DSN) export and session (SES) import, written from the public format
//! description so an external autorouter can route the board.
//!
//! Units: the design declares `(resolution um 10)` and `(unit um)`, so coordinates are in 0.1 µm
//! (1 unit = 100 nm) and rules (width, clearance) in µm. The DSN y axis points up, the board's points
//! down, so y is written as `board_height - y`; the SES import flips it back. Back-side components are
//! written as `back` with their pins unmirrored: the mirror is left to the external router (not
//! checked against one). Oval pads are written as their bounding rectangle.

use super::auto::{copper_layers, pad_layers};
use crate::model::{Footprint, Layer, NetClass, NetId, PadDef, PadLayers, PadShape, Pcb, Track, Via};
use crate::units::{Nm, Pt};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------- s-expressions

/// A node of an s-expression file. Quoted strings are atoms without their quotes.
#[derive(Clone, Debug, PartialEq)]
pub enum Sx {
    Atom(String),
    List(Vec<Sx>),
}

impl Sx {
    pub fn atom(&self) -> Option<&str> {
        match self {
            Sx::Atom(s) => Some(s),
            Sx::List(_) => None,
        }
    }

    /// The items of a list (empty for an atom).
    pub fn items(&self) -> &[Sx] {
        match self {
            Sx::List(v) => v,
            Sx::Atom(_) => &[],
        }
    }

    /// The first atom of a list: its name.
    pub fn head(&self) -> Option<&str> {
        self.items().first()?.atom()
    }

    /// The first child list whose name is `name`.
    pub fn child(&self, name: &str) -> Option<&Sx> {
        self.items().iter().find(|c| c.head() == Some(name))
    }

    /// Every child list whose name is `name`.
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sx> + 'a {
        self.items().iter().filter(move |c| c.head() == Some(name))
    }
}

/// Parses one s-expression (the whole text must be one list or atom).
pub fn parse(text: &str) -> Result<Sx, String> {
    let mut p = Parser {
        chars: text.chars().collect(),
        pos: 0,
    };
    let v = p.value()?;
    p.skip_ws();
    if p.pos < p.chars.len() {
        return Err(format!("unexpected text after the first expression (character {})", p.pos));
    }
    Ok(v)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Sx, String> {
        self.skip_ws();
        match self.peek() {
            None => Err("unexpected end of file".into()),
            Some('(') => {
                self.pos += 1;
                let mut items = vec![];
                loop {
                    self.skip_ws();
                    match self.peek() {
                        None => return Err("missing ')'".into()),
                        Some(')') => {
                            self.pos += 1;
                            return Ok(Sx::List(items));
                        }
                        Some(_) => items.push(self.value()?),
                    }
                }
            }
            Some(')') => Err(format!("unexpected ')' (character {})", self.pos)),
            Some('"') => {
                self.pos += 1;
                let start = self.pos;
                while self.peek().is_some_and(|c| c != '"') {
                    self.pos += 1;
                }
                if self.peek().is_none() {
                    return Err("missing closing '\"'".into());
                }
                let s: String = self.chars[start..self.pos].iter().collect();
                self.pos += 1;
                Ok(Sx::Atom(s))
            }
            Some(_) => {
                let start = self.pos;
                while self.peek().is_some_and(|c| !c.is_whitespace() && !"()\"".contains(c)) {
                    self.pos += 1;
                }
                Ok(Sx::Atom(self.chars[start..self.pos].iter().collect()))
            }
        }
    }
}

// ---------------------------------------------------------------- DSN export

/// 1 coordinate unit of the DSN (`resolution um 10`) in nm.
const NM_PER_UNIT: f64 = 100.0;

/// nm to DSN coordinate units.
fn q(nm: i64) -> i64 {
    (nm as f64 / NM_PER_UNIT).round() as i64
}

/// nm to µm text for the rules (`250`, `127.5`).
fn um(nm: Nm) -> String {
    fmt_num(nm.0 as f64 / 1000.0)
}

fn fmt_num(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// A token of the file: quoted when it holds a space, a bracket or a quote.
fn tok(s: &str) -> String {
    if !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || "()\"".contains(c)) {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "'"))
    }
}

fn layer_name(l: Layer) -> String {
    match l {
        Layer::Top => "Top".into(),
        Layer::Bottom => "Bottom".into(),
        Layer::Mid(n) => format!("Mid{n}"),
        other => other.name(),
    }
}

/// Name of the via padstack for a via of this size: `Via[0-1]_600:300_um` (diameter:hole in µm).
fn via_name(dia: Nm, hole: Nm) -> String {
    format!("Via[0-1]_{}:{}_um", um(dia), um(hole))
}

/// Parses a via padstack name made by `via_name`: (diameter, hole) in µm.
fn parse_via_name(name: &str) -> Option<(f64, f64)> {
    let body = name.strip_prefix("Via[0-1]_")?.strip_suffix("_um")?;
    let (d, h) = body.split_once(':')?;
    Some((d.parse().ok()?, h.parse().ok()?))
}

/// The design file for `pcb`, named `name`, for an external autorouter (Specctra DSN style).
pub fn export_dsn(pcb: &Pcb, name: &str) -> String {
    // Board point (nm, y down) to DSN point (units, y up), flipped around the board's far corner (its
    // largest y: the bottom edge is y = 0); the SES import flips back around the same line.
    let (w, h) = pcb.board_max();
    let (w, h) = (w.0, h.0);
    let flip = |p: Pt| -> (i64, i64) { (q(p[0].0), q(h - p[1].0)) };
    let copper = copper_layers(pcb);
    let default_class = pcb
        .net_classes
        .iter()
        .find(|c| c.name == NetClass::DEFAULT)
        .cloned()
        .unwrap_or_else(NetClass::default_class);

    // Padstacks of the pads, by name; images (one per footprint definition); via padstacks.
    let mut stacks: BTreeMap<String, String> = BTreeMap::new();
    let mut vias: BTreeSet<String> = BTreeSet::new();
    let mut images: BTreeMap<String, String> = BTreeMap::new();
    let mut placed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut pin_map: Vec<(String, Vec<String>)> = vec![];
    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        if !images.contains_key(&def.name) {
            let mut text = format!("    (image {}\n", tok(&def.name));
            for pad in &def.pads {
                let ps = padstack(&mut stacks, fp, pad, &copper);
                text.push_str(&format!(
                    "      (pin {} {} {} {})\n",
                    tok(&ps),
                    tok(&pad.number),
                    q(pad.pos[0].0),
                    q(-pad.pos[1].0)
                ));
            }
            text.push_str("    )\n");
            images.insert(def.name.clone(), text);
        }
        let des = if fp.designator.is_empty() {
            format!("FP{}", fi + 1)
        } else {
            fp.designator.clone()
        };
        let (x, y) = flip(fp.pos);
        let side = if fp.bottom { "back" } else { "front" };
        let rot = fmt_num((-(fp.rot_deg as f64)).rem_euclid(360.0));
        placed
            .entry(def.name.clone())
            .or_default()
            .push(format!("    (component {} (place {} {x} {y} {side} {rot}))\n", tok(&def.name), tok(&des)));
        for pad in &def.pads {
            let net = pcb.pad_net(fp, &pad.number);
            if let Some(n) = pcb.net(net) {
                let pin = tok(&format!("{des}-{}", pad.number));
                match pin_map.iter_mut().find(|(name, _)| *name == n.name) {
                    Some((_, pins)) => pins.push(pin),
                    None => pin_map.push((n.name.clone(), vec![pin])),
                }
            }
        }
    }
    // Every net is listed, even with no pads.
    for n in &pcb.nets {
        if !pin_map.iter().any(|(name, _)| *name == n.name) {
            pin_map.push((n.name.clone(), vec![]));
        }
    }

    // Routing already on the board (fixed copper) and the via sizes it uses.
    let mut wiring = String::new();
    for t in pcb.tracks.iter().filter(|t| t.layer.is_copper()) {
        let pts: Vec<String> = t.points.iter().map(|&p| flip(p)).flat_map(|(x, y)| [x.to_string(), y.to_string()]).collect();
        let net = net_clause(pcb, t.net);
        wiring.push_str(&format!("    (wire (path {} {} {}){net})\n", layer_name(t.layer), q(t.width.0), pts.join(" ")));
    }
    for v in &pcb.vias {
        let name = via_name(v.dia, v.hole);
        vias.insert(name.clone());
        let (x, y) = flip(v.pos);
        wiring.push_str(&format!("    (via {} {x} {y}{})\n", tok(&name), net_clause(pcb, v.net)));
    }

    // Net classes: every class that has nets, and always "Default".
    let mut classes = String::new();
    for c in &pcb.net_classes {
        let members: Vec<String> = pcb.nets.iter().filter(|n| n.class == c.name).map(|n| tok(&n.name)).collect();
        if members.is_empty() && c.name != NetClass::DEFAULT {
            continue;
        }
        let via = via_name(c.via_dia, c.via_hole);
        vias.insert(via.clone());
        classes.push_str(&format!(
            "    (class {} {} (circuit (use_via {})) (rule (width {}) (clearance {})))\n",
            tok(&c.name),
            members.join(" "),
            tok(&via),
            um(c.track_width),
            um(c.clearance)
        ));
    }

    let mut out = String::new();
    out.push_str(&format!("(pcb {}\n", tok(name)));
    out.push_str("  (parser\n    (host_cad \"PCBCraft\")\n    (host_version \"");
    out.push_str(env!("CARGO_PKG_VERSION"));
    out.push_str("\")\n    (space_in_quoted_tokens on)\n  )\n");
    out.push_str("  (resolution um 10)\n  (unit um)\n");

    // Structure: layers, board outline, vias, default rules.
    out.push_str("  (structure\n");
    for l in &copper {
        out.push_str(&format!("    (layer {} (type signal))\n", layer_name(*l)));
    }
    let outline: Vec<(i64, i64)> = match &pcb.outline {
        Some(poly) if poly.len() >= 3 => {
            let mut pts: Vec<(i64, i64)> = poly.iter().map(|&p| flip(p)).collect();
            pts.push(pts[0]);
            pts
        }
        _ => {
            let corners = [[0, 0], [w, 0], [w, h], [0, h], [0, 0]];
            corners.iter().map(|c| (q(c[0]), q(h - c[1]))).collect()
        }
    };
    let coords: Vec<String> = outline.iter().flat_map(|(x, y)| [x.to_string(), y.to_string()]).collect();
    out.push_str(&format!("    (boundary (path pcb 0 {}))\n", coords.join(" ")));
    for v in &vias {
        out.push_str(&format!("    (via {})\n", tok(v)));
    }
    out.push_str(&format!(
        "    (rule (width {}) (clearance {}))\n  )\n",
        um(default_class.track_width),
        um(default_class.clearance)
    ));

    // Placement.
    out.push_str("  (placement\n    (resolution um 10)\n");
    for lines in placed.values() {
        for l in lines {
            out.push_str(l);
        }
    }
    out.push_str("  )\n");

    // Library: images and padstacks.
    out.push_str("  (library\n");
    for text in images.values() {
        out.push_str(text);
    }
    for def in stacks.values() {
        out.push_str(&format!("    {def}\n"));
    }
    for name in &vias {
        if let Some((d, _)) = parse_via_name(name) {
            let dia = (d * 10.0).round() as i64;
            let layers: Vec<String> = copper.iter().map(|l| format!("(shape (circle {} {dia}))", layer_name(*l))).collect();
            out.push_str(&format!("    (padstack {} {} (attach off))\n", tok(name), layers.join(" ")));
        }
    }
    out.push_str("  )\n");

    // Network: nets with their pins, then the net classes.
    out.push_str("  (network\n");
    for (net, pins) in &pin_map {
        out.push_str(&format!("    (net {} (pins {}))\n", tok(net), pins.join(" ")));
    }
    out.push_str(&classes);
    out.push_str("  )\n");

    out.push_str("  (wiring\n");
    out.push_str(&wiring);
    out.push_str("  )\n)\n");
    out
}

/// " (net NAME)" for an id, or nothing when there is no net.
fn net_clause(pcb: &Pcb, id: NetId) -> String {
    match pcb.net(id) {
        Some(n) => format!(" (net {})", tok(&n.name)),
        None => String::new(),
    }
}

/// Name of the padstack for a pad, adding its definition to `stacks` when new. The padstack is named
/// by its shape, size and side, so pads of the same geometry share one.
fn padstack(stacks: &mut BTreeMap<String, String>, fp: &Footprint, pad: &PadDef, copper: &[Layer]) -> String {
    let side_layers = pad_layers(fp, pad.layers, copper);
    let side = match pad.layers {
        PadLayers::Through => "TH",
        _ if side_layers.first() == Some(&Layer::Top) => "T",
        _ => "B",
    };
    let (w, h) = (q(pad.size[0].0), q(pad.size[1].0));
    let rot = pad.rot_deg as f64;
    // The bounding box when the angle is a multiple of 90 degrees (a quarter turn swaps the sides).
    let quarter = rot.rem_euclid(90.0).abs() < 1e-6;
    let swapped = (rot.rem_euclid(180.0) - 90.0).abs() < 1e-6;
    let (bw, bh) = if swapped { (h, w) } else { (w, h) };
    let tag = match pad.shape {
        PadShape::Round => "Round",
        PadShape::Rect if pad.corner_radius.0 > 0 => "RoundRect",
        PadShape::Rect | PadShape::Custom => "Rect",
        PadShape::Slot => "Oval",
    };
    let name = if matches!(pad.shape, PadShape::Round) {
        format!("Pad_{tag}_{w}_{side}")
    } else if quarter {
        format!("Pad_{tag}_{bw}x{bh}_{side}")
    } else {
        format!("Pad_{tag}_{w}x{h}_{side}_r{}", fmt_num(rot.rem_euclid(360.0)))
    };
    if stacks.contains_key(&name) {
        return name;
    }
    let layer_list: Vec<Layer> = if matches!(pad.layers, PadLayers::Through) {
        copper.to_vec()
    } else {
        side_layers
    };
    let (s_, c_) = rot.to_radians().sin_cos();
    let shapes: Vec<String> = layer_list
        .into_iter()
        .map(|l| {
            let ln = layer_name(l);
            match pad.shape {
                PadShape::Round => format!("(shape (circle {ln} {w}))"),
                _ if quarter => format!("(shape (rect {ln} {} {} {} {}))", -bw / 2, -bh / 2, bw / 2, bh / 2),
                _ => {
                    // Rotated rectangle: the corners turned by the pad's angle, y flipped like the rest.
                    let pts: Vec<String> = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
                        .iter()
                        .flat_map(|p| {
                            let (x, y) = (p[0] * w as f64, p[1] * h as f64);
                            let (rx, ry) = (x * c_ - y * s_, x * s_ + y * c_);
                            [(rx.round() as i64).to_string(), (-ry.round() as i64).to_string()]
                        })
                        .collect();
                    format!("(shape (polygon {ln} 0 {}))", pts.join(" "))
                }
            }
        })
        .collect();
    stacks.insert(name.clone(), format!("(padstack {} {} (attach off))", tok(&name), shapes.join(" ")));
    name
}

// ---------------------------------------------------------------- SES import

fn num(s: &Sx) -> Result<f64, String> {
    let t = s.atom().ok_or("expected a number")?;
    t.parse::<f64>().map_err(|_| format!("'{t}' is not a number"))
}

/// nm per coordinate unit of a `(resolution unit value)` list (default: `um 10`).
fn resolution_nm(routes: &Sx) -> Result<f64, String> {
    let Some(r) = routes.child("resolution") else { return Ok(100.0) };
    let items = r.items();
    let unit = items.get(1).and_then(Sx::atom).ok_or("resolution without a unit")?;
    let value = num(items.get(2).ok_or("resolution without a value")?)?;
    let per_unit = match unit {
        "nm" => 1.0,
        "um" => 1_000.0,
        "mm" => 1_000_000.0,
        "mil" => 25_400.0,
        other => return Err(format!("unknown resolution unit '{other}'")),
    };
    if value <= 0.0 {
        return Err("resolution must be positive".into());
    }
    Ok(per_unit / value)
}

/// Diameter and hole of a via padstack: the name `Via[0-1]_D:H_um` gives both; otherwise the
/// diameter comes from the library's circle and the hole from the net class.
fn via_size(padstack: &str, lib: &BTreeMap<String, i64>, class: &NetClass) -> (Nm, Nm) {
    let named = parse_via_name(padstack);
    let dia = match (lib.get(padstack), named) {
        (Some(&d), _) => Nm(d),
        (None, Some((d, _))) => Nm::from_mm(d / 1000.0),
        (None, None) => class.via_dia,
    };
    let hole = named.map(|(_, h)| Nm::from_mm(h / 1000.0)).unwrap_or(class.via_hole);
    (dia, hole)
}

/// Reads the wires and vias of a session file into `pcb` (replacing the routing of the nets it
/// contains). Returns (tracks added, vias added). Nothing changes when the file has an error.
pub fn import_ses(pcb: &mut Pcb, text: &str) -> Result<(usize, usize), String> {
    let root = parse(text)?;
    if root.head() != Some("session") {
        return Err("not a session file: no (session ...) at the top".into());
    }
    let routes = root.child("routes").ok_or("the session has no (routes ...) section")?;
    let factor = resolution_nm(routes)?;
    let h = pcb.board_max().1 .0 as f64;
    let to_nm = |v: f64| (v * factor).round() as i64;

    // Padstack name -> circle diameter (nm) from library_out.
    let mut lib: BTreeMap<String, i64> = BTreeMap::new();
    if let Some(l) = routes.child("library_out") {
        for ps in l.children("padstack") {
            let Some(name) = ps.items().get(1).and_then(Sx::atom) else { continue };
            for shape in ps.children("shape") {
                if let Some(circle) = shape.child("circle") {
                    if let Some(d) = circle.items().get(2).map(num).transpose()? {
                        lib.entry(name.to_string()).or_insert(to_nm(d));
                    }
                }
            }
        }
    }

    let network = routes.child("network_out").ok_or("the session has no (network_out ...) section")?;
    let mut tracks: Vec<(NetId, Track)> = vec![];
    let mut vias: Vec<(NetId, Via)> = vec![];
    let mut nets: Vec<NetId> = vec![];
    for net in network.children("net") {
        let name = net.items().get(1).and_then(Sx::atom).ok_or("a net without a name")?;
        let id = pcb
            .net_by_name(name)
            .ok_or_else(|| format!("net '{name}' of the session is not on this board"))?;
        if !nets.contains(&id) {
            nets.push(id);
        }
        let class = pcb.net_class_of(id).clone();
        for wire in net.children("wire") {
            let path = wire.child("path").ok_or("a wire without a path")?.items();
            let layer_name = path.get(1).and_then(Sx::atom).ok_or("a path without a layer")?;
            let layer = Layer::from_name(layer_name).ok_or_else(|| format!("unknown layer '{layer_name}'"))?;
            let width = Nm(to_nm(num(path.get(2).ok_or("a path without a width")?)?));
            let coords = &path[3.min(path.len())..];
            if coords.is_empty() || coords.len() % 2 != 0 {
                return Err(format!("a path on {layer_name} needs x y pairs"));
            }
            let mut points: Vec<Pt> = vec![];
            for pair in coords.chunks(2) {
                let (x, y) = (num(&pair[0])?, num(&pair[1])?);
                points.push([Nm(to_nm(x)), Nm(((h - y * factor).round()) as i64)]);
            }
            tracks.push((
                id,
                Track {
                    locked: false,
                    layer,
                    width,
                    points,
                    net: id,
                },
            ));
        }
        for via in net.children("via") {
            let items = via.items();
            let padstack = items.get(1).and_then(Sx::atom).ok_or("a via without a padstack")?;
            let x = num(items.get(2).ok_or("a via without x")?)?;
            let y = num(items.get(3).ok_or("a via without y")?)?;
            let (dia, hole) = via_size(padstack, &lib, &class);
            let pos = [Nm(to_nm(x)), Nm((h - y * factor).round() as i64)];
            vias.push((
                id,
                Via {
                    pos,
                    dia,
                    hole,
                    net: id,
                    ..Default::default()
                },
            ));
        }
    }

    pcb.tracks.retain(|t| !nets.contains(&t.net));
    pcb.vias.retain(|v| !nets.contains(&v.net));
    let (nt, nv) = (tracks.len(), vias.len());
    pcb.tracks.extend(tracks.into_iter().map(|(_, t)| t));
    pcb.vias.extend(vias.into_iter().map(|(_, v)| v));
    Ok((nt, nv))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb_with_nets;

    /// Every (child list) of a tree whose head is `name`, depth first.
    fn all<'a>(s: &'a Sx, name: &str, out: &mut Vec<&'a Sx>) {
        if s.head() == Some(name) {
            out.push(s);
        }
        for c in s.items() {
            all(c, name, out);
        }
    }

    #[test]
    fn parser_reads_nested_lists_quotes_and_rejects_bad_text() {
        let v = parse("(a \"b c\" (d e)) ").unwrap();
        assert_eq!(v.head(), Some("a"));
        assert_eq!(v.items()[1].atom(), Some("b c"));
        assert_eq!(v.child("d").unwrap().items().len(), 2);
        assert!(parse("(a (b)").is_err());
        assert!(parse("(a))").is_err());
        assert!(parse("(a \"b)").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn dsn_of_the_demo_board_parses_and_lists_every_net_and_component() {
        let pcb = demo_pcb_with_nets();
        let text = export_dsn(&pcb, "DemoBoard");
        let root = parse(&text).expect("the DSN parses back");
        assert_eq!(root.head(), Some("pcb"));

        let mut nets = vec![];
        all(&root, "net", &mut nets);
        let names: Vec<&str> = nets.iter().filter_map(|n| n.items().get(1)?.atom()).collect();
        for n in &pcb.nets {
            assert!(names.contains(&n.name.as_str()), "net {} missing from the DSN", n.name);
        }

        let mut places = vec![];
        all(&root, "place", &mut places);
        let refs: Vec<&str> = places.iter().filter_map(|p| p.items().get(1)?.atom()).collect();
        assert_eq!(refs.len(), pcb.footprints.len());
        for f in &pcb.footprints {
            assert!(refs.contains(&f.designator.as_str()), "component {} missing", f.designator);
        }

        // Every pad that has a net is listed as a pin of that net.
        let pins: usize = nets.iter().map(|n| n.child("pins").map_or(0, |p| p.items().len() - 1)).sum();
        let expected: usize = pcb
            .footprints
            .iter()
            .filter_map(|f| pcb.def_of(f).map(|d| (f, d)))
            .map(|(f, d)| d.pads.iter().filter(|p| pcb.pad_net(f, &p.number) != NetId::NONE).count())
            .sum();
        assert!(expected > 0);
        assert_eq!(pins, expected);

        // Units and board outline.
        let structure = root.child("structure").unwrap();
        assert!(structure.child("boundary").is_some());
        assert!(root.child("resolution").is_some());
        assert!(root.child("unit").is_some());
    }

    #[test]
    fn ses_round_trip_replaces_the_routing_of_its_nets() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        // Old routing: one track of A (replaced), one track and one via of C (kept).
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO; 2], [Nm::from_mm(1.0), Nm::ZERO]],
            net: a,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO; 2], [Nm::from_mm(2.0), Nm::ZERO]],
            net: c,
        });
        pcb.vias.push(Via {
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: c,
            ..Default::default()
        });

        // Board 40 mm high: SES y = 10 mm (resolution 10 = 0.1 µm units, so 100000 units) is board y 30 mm.
        let ses = r#"(session "t.ses"
          (routes
            (resolution um 10)
            (library_out
              (padstack "Via[0-1]_800:400_um" (shape (circle Top 8000)) (shape (circle Bottom 8000)) (attach off))
            )
            (network_out
              (net "A"
                (wire (path Top 2500 100000 100000 300000 100000 300000 200000))
                (via "Via[0-1]_800:400_um" 300000 200000)
              )
            )
          )
        )"#;
        let mut board = pcb.clone();
        board.board_h = Nm::from_mm(40.0);
        board.board_w = Nm::from_mm(40.0);
        let (t, v) = import_ses(&mut board, ses).unwrap();
        assert_eq!((t, v), (1, 1));
        assert_eq!(board.tracks.len(), 2, "old track of A replaced, C's kept");
        assert_eq!(board.vias.len(), 2, "C's via kept, A's via added");
        let new = board.tracks.iter().find(|t| t.net == a).unwrap();
        assert_eq!(new.layer, Layer::Top);
        assert_eq!(new.width, Nm::from_mm(0.25));
        assert_eq!(new.points[0], [Nm::from_mm(10.0), Nm::from_mm(30.0)]);
        assert_eq!(new.points[2], [Nm::from_mm(30.0), Nm::from_mm(20.0)]);
        let via = board.vias.iter().find(|v| v.net == a).unwrap();
        assert_eq!(via.dia, Nm::from_mm(0.8));
        assert_eq!(via.hole, Nm::from_mm(0.4));
        assert_eq!(via.pos, [Nm::from_mm(30.0), Nm::from_mm(20.0)]);
    }

    #[test]
    fn ses_with_an_unknown_net_changes_nothing() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO; 2], [Nm::from_mm(1.0), Nm::ZERO]],
            net: a,
        });
        let ses = r#"(session "x" (routes (resolution um 10) (network_out (net "NOPE" (wire (path Top 2500 0 0 100 0))))))"#;
        assert!(import_ses(&mut pcb, ses).is_err());
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].net, a);
    }

    #[test]
    fn dsn_boundary_of_an_outline_away_from_the_origin_is_the_outline() {
        let mut pcb = Pcb::default();
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        let text = export_dsn(&pcb, "offset");
        let line = text.lines().find(|l| l.contains("(boundary")).unwrap();
        let want: Vec<String> = [(10.0, 40.0), (70.0, 40.0), (70.0, 0.0), (10.0, 0.0), (10.0, 40.0)]
            .iter()
            .flat_map(|&(x, y)| [q(Nm::from_mm(x).0).to_string(), q(Nm::from_mm(y).0).to_string()])
            .collect();
        assert_eq!(line.trim(), format!("(boundary (path pcb 0 {}))", want.join(" ")));
    }

    #[test]
    fn via_names_round_trip() {
        let n = via_name(Nm::from_mm(0.6), Nm::from_mm(0.3));
        assert_eq!(n, "Via[0-1]_600:300_um");
        assert_eq!(parse_via_name(&n), Some((600.0, 300.0)));
    }
}
