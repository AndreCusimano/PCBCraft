//! `.kicad_pcb` boards → `Pcb`.
//!
//! Clean-room: written from the public KiCad file-format documentation only.
//! Coordinates: KiCad millimetres become nanometres. The outline's minimum corner is moved to (0, 0)
//! (the shift is reported in the warnings). A footprint on the back side (`B.Cu`) is stored in the
//! component-side frame that `board::padgeom` and `pcb::geom::fx` expect: x mirrored, front and back
//! layers swapped, `Footprint::bottom` set. The file's pad positions of a back-side footprint are taken
//! as already mirrored in x (the usual KiCad convention, not stated on the public pages: check it on a
//! real board).
//! Zone clearance, minimum width and thermal settings have no fields in `Pour` and are not kept (counted
//! in the warnings).

use crate::interop::kicad::fp;
use crate::interop::sexpr::{self, Sx};
use crate::interop::Imported;
use crate::model::*;
use crate::units::{Nm, Pt};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// A point in millimetres (KiCad absolute, before the origin shift).
type P = (f64, f64);

/// One board file: stack-up, nets, footprints with their definitions, tracks, arcs, vias with spans,
/// zones as pours, rule areas as keep-outs, graphics, outline and dimensions.
pub fn read(text: &str) -> Result<Imported<Pcb>, String> {
    let root = sexpr::parse(text)?;
    if root.head() != Some("kicad_pcb") {
        return Err("not a KiCad board file (no kicad_pcb header)".into());
    }
    let mut cx = Ctx::default();
    let mut pcb = Pcb::default();

    // Declared layers: the copper count, and the mechanical numbers in declaration order.
    let mut copper = 0;
    if let Some(ls) = root.child("layers") {
        for l in ls.args() {
            if let Some(name) = l.arg(0) {
                if cx.layer(name).is_some_and(|k| k.is_copper()) {
                    copper += 1;
                }
            }
        }
    }

    pcb.stackup = match root.child("setup").and_then(|s| s.child("stackup")).and_then(|st| build_stackup(st, &mut cx)) {
        Some(st) => st,
        None => Stackup::with_copper_layers(copper.max(2)),
    };

    // Numbered net table (KiCad 9 and older). KiCad 10 has none: its nets are created where they are referenced.
    for n in root.children("net") {
        let id = n.arg(0).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        if id != 0 {
            cx.ensure_net(&mut pcb, id, n.arg(1).unwrap_or(""));
        }
    }

    // Outline first: its minimum corner fixes the origin shift used by every other point.
    let mut edge: Vec<Vec<P>> = vec![];
    for item in root.args() {
        if is_edge(item) {
            edge.extend(edge_pieces(item));
        }
    }
    if let Some(o) = choose_outline(edge, &mut cx) {
        let minx = o.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let miny = o.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        cx.ox = -Nm::from_mm(minx).0;
        cx.oy = -Nm::from_mm(miny).0;
        if cx.ox != 0 || cx.oy != 0 {
            cx.warn.push(format!(
                "board origin moved by ({:.6}, {:.6}) mm: KiCad coordinates of the outline's corner were ({minx:.6}, {miny:.6})",
                -minx, -miny
            ));
        }
        let pts: Vec<Pt> = o.iter().map(|p| cx.pt(p.0, p.1)).collect();
        pcb.board_w = Nm(pts.iter().map(|p| p[0].0).max().unwrap_or(0));
        pcb.board_h = Nm(pts.iter().map(|p| p[1].0).max().unwrap_or(0));
        pcb.outline = Some(pts);
    } else {
        cx.warn.push("no board outline read: the default board size is kept".into());
    }

    for item in root.args() {
        let Some(kind) = item.head() else { continue };
        match kind {
            "footprint" | "module" => {
                let f = cx.footprint(item, &mut pcb);
                pcb.footprints.push(f);
            }
            "segment" => cx.segment(item, &mut pcb),
            "arc" => cx.track_arc(item, &mut pcb),
            "via" => cx.via(item, &mut pcb),
            "zone" => cx.zone(item, &mut pcb),
            "gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" | "gr_curve" if is_edge(item) => {}
            "gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" | "gr_curve" | "gr_text" | "dimension" => cx.graphic(item, &mut pcb),
            "version" | "generator" | "generator_version" | "general" | "paper" | "title_block" | "setup" | "layers" | "net" | "embedded_fonts" => {}
            other => cx.count(format!("{other} item")),
        }
    }

    // Mechanical layers used by the board show in the layer bar.
    for n in cx.mech.values() {
        let l = Layer::Mechanical(*n);
        if !pcb.shown_layers.contains(&l) {
            pcb.shown_layers.push(l);
        }
    }
    // Inner copper layers of the stackup are routable as KiCad has them; the default routing-layer rule
    // only allows the outer layers, so tracks on the inner layers would be reported.
    for l in pcb.stackup.copper_layers() {
        if matches!(l, Layer::Mid(_)) {
            pcb.rules.allow_layer(l);
        }
    }
    for (what, n) in &cx.unsupported {
        cx.warn.push(format!("{n} x {what} not imported"));
    }
    if cx.fallback {
        cx.warn
            .push("footprint reader unavailable: footprints read with pads and holes only (fallback)".into());
    }
    Ok(Imported { value: pcb, warnings: cx.warn })
}

/// Reading state: layer numbering, origin shift and what was left out.
#[derive(Default)]
struct Ctx {
    warn: Vec<String>,
    /// Items left out, by kind, counted for one warning each.
    unsupported: BTreeMap<String, usize>,
    /// KiCad layer name → `Mechanical(n)`, numbered in order of first use.
    mech: BTreeMap<String, u8>,
    /// Layers that could not get a mechanical number (warned once).
    dropped_layers: BTreeSet<String>,
    /// Origin shift in nm added to every converted point.
    ox: i64,
    oy: i64,
    /// Footprints read by the fallback reader (pads only).
    fallback: bool,
    /// Footprint definitions read so far: (name in `fp_defs`, JSON before renaming).
    defs: Vec<(String, String)>,
    /// Net name → id, for every net that has a name (see `net_ref`).
    net_ids: BTreeMap<String, NetId>,
}

impl Ctx {
    /// Makes sure net `id` exists on the board and, when `name` is given, that the name maps to it.
    fn ensure_net(&mut self, pcb: &mut Pcb, id: u32, name: &str) {
        match pcb.nets.iter_mut().find(|n| n.id.0 == id) {
            Some(n) => {
                if n.name.is_empty() && !name.is_empty() {
                    n.name = name.to_string();
                }
            }
            None => pcb.nets.push(Net {
                classes: vec![],
                id: NetId(id),
                name: name.to_string(),
                class: NetClass::DEFAULT.to_string(),
                color: None,
            }),
        }
        if !name.is_empty() {
            self.net_ids.entry(name.to_string()).or_insert(NetId(id));
        }
    }

    /// The net a board item or pad refers to, read from its `(net ...)` child. Accepted forms:
    /// `(net N)` and `(net N "name")` (numbered; the name, when given, is registered and a missing net is created),
    /// and `(net "name")` (KiCad 10: by name only; an unknown name creates a net with the next free number).
    /// A quoted name is always a name, so a net called "3" is not read as number 3 (`Sx::Str` vs `Sx::Atom`).
    /// Zones may carry the name in `(net_name "...")` next to a numbered `(net N)`. The empty name and number 0 mean no net.
    fn net_ref(&mut self, item: &Sx, pcb: &mut Pcb) -> NetId {
        let Some(net) = item.child("net") else { return NetId::NONE };
        let Some(first) = net.args().first() else { return NetId::NONE };
        let numbered = match first {
            Sx::Atom(a) => a.parse::<u32>().ok(),
            Sx::Str(_) | Sx::List(_) => None,
        };
        match numbered {
            Some(0) => NetId::NONE,
            Some(id) => {
                let name = net.arg(1).filter(|s| !s.is_empty()).or_else(|| item.value("net_name")).unwrap_or("");
                self.ensure_net(pcb, id, name);
                NetId(id)
            }
            None => {
                let name = first.text().unwrap_or("");
                if name.is_empty() {
                    return NetId::NONE;
                }
                if let Some(id) = self.net_ids.get(name) {
                    return *id;
                }
                let id = pcb.nets.iter().map(|n| n.id.0).max().unwrap_or(0) + 1;
                self.ensure_net(pcb, id, name);
                NetId(id)
            }
        }
    }

    fn count(&mut self, what: impl Into<String>) {
        *self.unsupported.entry(what.into()).or_default() += 1;
    }

    fn pt(&self, x: f64, y: f64) -> Pt {
        [Nm(Nm::from_mm(x).0 + self.ox), Nm(Nm::from_mm(y).0 + self.oy)]
    }

    /// The PCBCraft layer of a KiCad layer name; None when the item has to be dropped.
    fn layer(&mut self, name: &str) -> Option<Layer> {
        let fixed = match name {
            "F.Cu" => Some(Layer::Top),
            "B.Cu" => Some(Layer::Bottom),
            "F.SilkS" => Some(Layer::TopOverlay),
            "B.SilkS" => Some(Layer::BottomOverlay),
            "F.Mask" => Some(Layer::TopSolder),
            "B.Mask" => Some(Layer::BottomSolder),
            "F.Paste" => Some(Layer::TopPaste),
            "B.Paste" => Some(Layer::BottomPaste),
            "F.Fab" => Some(Layer::AssemblyTop),
            "B.Fab" => Some(Layer::AssemblyBottom),
            // The outline is read from here, not kept as a layer.
            "Edge.Cuts" => return None,
            _ => None,
        };
        if fixed.is_some() {
            return fixed;
        }
        if let Some(n) = name.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu")).and_then(|n| n.parse::<u8>().ok()) {
            if (1..=MAX_MID_LAYERS).contains(&n) {
                return Some(Layer::Mid(n));
            }
        }
        if let Some(n) = self.mech.get(name) {
            return Some(Layer::Mechanical(*n));
        }
        if (self.mech.len() as u8) < MAX_MECHANICAL_LAYERS {
            let n = self.mech.len() as u8 + 1;
            self.mech.insert(name.to_string(), n);
            return Some(Layer::Mechanical(n));
        }
        if self.dropped_layers.insert(name.to_string()) {
            self.warn
                .push(format!("layer {name}: no free mechanical layer (16 used), its items are dropped"));
        }
        None
    }

    /// Footprint instance plus its definition in `pcb.fp_defs` (shared by identical geometry).
    fn footprint(&mut self, item: &Sx, pcb: &mut Pcb) -> Footprint {
        let lib_id = item.arg(0).unwrap_or("");
        let lib_name = match lib_id.rsplit_once(':').map_or(lib_id, |(_, n)| n) {
            "" => "FOOTPRINT".to_string(),
            n => n.to_string(),
        };
        let bottom = item.value("layer") == Some("B.Cu");
        let (x, y) = item.xy("at").unwrap_or((0.0, 0.0));
        let angle = item.child("at").and_then(|a| a.arg_num(2)).unwrap_or(0.0);

        let mut def = match fp::read(&sexpr::write(item), &lib_name) {
            Ok(imp) => {
                self.warn.extend(imp.warnings);
                imp.value
            }
            Err(_) => {
                self.fallback = true;
                fallback_def(item, &lib_name)
            }
        };
        def.name = lib_name.clone();
        // The file's pad and text angles include the footprint's own angle: keep only the part of
        // each that belongs to the definition, in PCBCraft's sense.
        for pad in &mut def.pads {
            pad.rot_deg = kicad_turn_to_pcb(f64::from(pad.rot_deg) - angle);
        }
        for t in &mut def.texts {
            t.rot_deg = kicad_turn_to_pcb(f64::from(t.rot_deg) - angle);
        }
        to_own_frame(&mut def, bottom);
        let json = serde_json::to_string(&def).unwrap_or_default();
        let key = match self.defs.iter().find(|(_, j)| *j == json) {
            Some((k, _)) => k.clone(),
            None => {
                let mut key = lib_name.clone();
                let mut n = 2;
                while pcb.fp_defs.contains_key(&key) {
                    key = format!("{lib_name} ({n})");
                    n += 1;
                }
                def.name = key.clone();
                pcb.fp_defs.insert(key.clone(), def);
                self.defs.push((key.clone(), json));
                key
            }
        };

        let uuid = item.child("uuid").or(item.child("tstamp")).and_then(|u| u.arg(0)).unwrap_or("");
        let prop = |key: &str, legacy: &str| -> String {
            item.children("property")
                .find(|p| p.arg(0) == Some(key))
                .and_then(|p| p.arg(1))
                .or_else(|| item.children("fp_text").find(|t| t.arg(0) == Some(legacy)).and_then(|t| t.arg(1)))
                .unwrap_or("")
                .to_string()
        };
        let mut pad_nets = vec![];
        for pad in item.children("pad") {
            let Some(number) = pad.arg(0) else { continue };
            let net = self.net_ref(pad, pcb);
            if net != NetId::NONE {
                pad_nets.push((number.to_string(), net));
            }
        }
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: uuid_hash(uuid),
            footprint: key,
            designator: prop("Reference", "reference"),
            comment: prop("Value", "value"),
            pos: self.pt(x, y),
            rot_deg: kicad_turn_to_pcb(angle),
            bottom,
            component: String::new(),
            locked: item.has_flag("locked") || item.value("locked") == Some("yes"),
            pad_nets,
            sch_uid: sch_uid_of(item),
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn segment(&mut self, item: &Sx, pcb: &mut Pcb) {
        let (Some(a), Some(b)) = (item.xy("start"), item.xy("end")) else {
            return self.count("segment without ends");
        };
        let Some(layer) = item.value("layer").and_then(|l| self.layer(l)).filter(|l| l.is_copper()) else {
            return self.count("track segment on a non-copper layer");
        };
        let width = Nm::from_mm(item.value_num("width").unwrap_or(0.25));
        let net = self.net_ref(item, pcb);
        let (a, b) = (self.pt(a.0, a.1), self.pt(b.0, b.1));
        // Consecutive collinear pieces of one net, layer and width join into one track.
        if let Some(t) = pcb.tracks.last_mut() {
            let n = t.points.len();
            if t.layer == layer && t.width == width && t.net == net && t.points[n - 1] == a {
                let (p0, p1) = (t.points[n - 2], t.points[n - 1]);
                let d1 = (p1[0].0 - p0[0].0, p1[1].0 - p0[1].0);
                let d2 = (b[0].0 - a[0].0, b[1].0 - a[1].0);
                let cross = d1.0 as i128 * d2.1 as i128 - d1.1 as i128 * d2.0 as i128;
                let dot = d1.0 as i128 * d2.0 as i128 + d1.1 as i128 * d2.1 as i128;
                if cross == 0 && dot > 0 {
                    t.points[n - 1] = b;
                    return;
                }
            }
        }
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width,
            points: vec![a, b],
            net,
        });
    }

    fn track_arc(&mut self, item: &Sx, pcb: &mut Pcb) {
        let (Some(s), Some(m), Some(e)) = (item.xy("start"), item.xy("mid"), item.xy("end")) else {
            return self.count("track arc without its three points");
        };
        let Some(layer) = item.value("layer").and_then(|l| self.layer(l)).filter(|l| l.is_copper()) else {
            return self.count("track arc on a non-copper layer");
        };
        let width = Nm::from_mm(item.value_num("width").unwrap_or(0.25));
        let net = self.net_ref(item, pcb);
        match arc_geom(s, m, e) {
            Some((c, r, start, sweep)) => {
                let s0 = start.to_degrees().rem_euclid(360.0);
                pcb.arcs.push(BoardArc {
                    locked: false,
                    layer,
                    net,
                    center: self.pt(c.0, c.1),
                    radius: Nm::from_mm(r),
                    start_deg: s0 as f32,
                    end_deg: (s0 + sweep.to_degrees()) as f32,
                    width,
                });
            }
            None => {
                let (a, b) = (self.pt(s.0, s.1), self.pt(e.0, e.1));
                pcb.tracks.push(Track {
                    locked: false,
                    layer,
                    width,
                    points: vec![a, b],
                    net,
                });
            }
        }
    }

    fn via(&mut self, item: &Sx, pcb: &mut Pcb) {
        let Some((x, y)) = item.xy("at") else {
            return self.count("via without position");
        };
        let names: Vec<&str> = item
            .child("layers")
            .map(|l| l.args().iter().filter_map(|a| a.text()).collect())
            .unwrap_or_default();
        let (from, to) = match (names.first(), names.get(1)) {
            (Some(a), Some(b)) => (self.layer(a), self.layer(b)),
            _ => (None, None),
        };
        let from = from.unwrap_or(Layer::Top);
        let to = to.unwrap_or(Layer::Bottom);
        let micro = item.args().first().and_then(|a| a.text()) == Some("micro");
        let through = matches!((from, to), (Layer::Top, Layer::Bottom) | (Layer::Bottom, Layer::Top));
        if !through {
            let known = pcb
                .stackup
                .drill_pairs
                .iter()
                .any(|d| (d.from == from && d.to == to) || (d.from == to && d.to == from));
            if !known {
                pcb.stackup.drill_pairs.push(DrillPair {
                    from,
                    to,
                    laser: micro,
                    backdrill: false,
                });
            }
        }
        let net = self.net_ref(item, pcb);
        pcb.vias.push(Via {
            stitch_area: None,
            locked: false,
            template: None,
            stack: crate::model::ViaStack::Simple,
            hole_tol: [crate::units::Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: crate::model::PadConnect::Rule,
            classes: vec![],
            pos: self.pt(x, y),
            dia: Nm::from_mm(item.value_num("size").unwrap_or(0.6)),
            hole: Nm::from_mm(item.value_num("drill").unwrap_or(0.3)),
            net,
            from,
            to,
            fill: ViaFill::None,
            tented: [false; 2],
            backdrill: None,
        });
    }

    fn zone(&mut self, item: &Sx, pcb: &mut Pcb) {
        let net = self.net_ref(item, pcb);
        let mut names: Vec<String> = item.children("layer").filter_map(|l| l.arg(0)).map(str::to_string).collect();
        if let Some(ls) = item.child("layers") {
            names.extend(ls.args().iter().filter_map(|a| a.text()).map(str::to_string));
        }
        let mut layers: Vec<(String, Layer)> = vec![];
        for n in names {
            match n.as_str() {
                "F&B.Cu" => {
                    layers.push(("F.Cu".into(), Layer::Top));
                    layers.push(("B.Cu".into(), Layer::Bottom));
                }
                "*.Cu" => {
                    for l in pcb.stackup.copper_layers() {
                        layers.push((l.name(), l));
                    }
                }
                _ => {
                    if let Some(l) = self.layer(&n) {
                        layers.push((n, l));
                    }
                }
            }
        }
        let outline: Vec<Pt> = xy_list(item.child("polygon").and_then(|p| p.child("pts")))
            .into_iter()
            .map(|p| self.pt(p.0, p.1))
            .collect();
        if item.child("connect_pads").is_some() || item.value_num("min_thickness").is_some() || item.child("fill").is_some() {
            self.count("zone clearance, minimum width or thermal setting (Pour has no fields for them)");
        }
        if let Some(k) = item.child("keepout") {
            let deny = |key: &str| k.value(key) == Some("not_allowed");
            let rules = KeepOutRules {
                tracks: deny("tracks"),
                vias: deny("vias"),
                pads: deny("pads"),
                copper_pours: k.value("copperpour").or(k.value("copper")) == Some("not_allowed"),
                components: deny("footprints"),
            };
            if layers.is_empty() {
                pcb.keepouts.push(KeepOut {
                    locked: false,
                    layer: None,
                    outline,
                    rules,
                });
            } else {
                for (_, l) in layers {
                    pcb.keepouts.push(KeepOut {
                        locked: false,
                        layer: Some(l),
                        outline: outline.clone(),
                        rules,
                    });
                }
            }
            return;
        }
        let zone_name = item
            .child("name")
            .and_then(|n| n.arg(0))
            .or(item.value("net_name"))
            .filter(|s| !s.is_empty())
            .unwrap_or("Zone")
            .to_string();
        let priority = item.value_num("priority").unwrap_or(0.0).max(0.0) as u32;
        for (kicad_name, layer) in layers {
            let filled: Vec<PourPoly> = item
                .children("filled_polygon")
                .filter(|f| f.value("layer") == Some(kicad_name.as_str()))
                .map(|f| PourPoly {
                    outer: xy_list(f.child("pts")).into_iter().map(|p| self.pt(p.0, p.1)).collect(),
                    holes: vec![],
                })
                .collect();
            pcb.pours.push(Pour {
                locked: false,
                fill_mode: crate::model::PourFill::Solid,
                pad_connect: crate::model::PadConnect::Rule,
                name: zone_name.clone(),
                layer,
                net,
                outline: outline.clone(),
                priority,
                remove_dead: false,
                remove_islands: true,
                min_area_mm2: 0.0,
                filled,
            });
        }
    }

    /// Non-outline graphics and text on their layer, and dimensions.
    fn graphic(&mut self, item: &Sx, pcb: &mut Pcb) {
        let kind = item.head().unwrap_or("");
        let Some(layer_name) = item.value("layer") else {
            return self.count(format!("{kind} without layer"));
        };
        let Some(layer) = self.layer(layer_name) else {
            return self.count(format!("{kind} on layer {layer_name}"));
        };
        let width = Nm::from_mm(stroke_width(item));
        let filled = matches!(item.value("fill"), Some("yes") | Some("solid"));
        match kind {
            "gr_line" => {
                if let (Some(a), Some(b)) = (item.xy("start"), item.xy("end")) {
                    pcb.lines.push(BoardLine {
                        locked: false,
                        layer,
                        a: self.pt(a.0, a.1),
                        b: self.pt(b.0, b.1),
                        width,
                    });
                }
            }
            "gr_rect" => {
                if let (Some(s), Some(e)) = (item.xy("start"), item.xy("end")) {
                    let c = [s, (e.0, s.1), e, (s.0, e.1)];
                    self.lines_of(pcb, layer, &[c[0], c[1], c[2], c[3], c[0]], width);
                    if filled {
                        pcb.regions.push(Region {
                            locked: false,
                            layer,
                            net: NetId::NONE,
                            outline: c.iter().map(|p| self.pt(p.0, p.1)).collect(),
                            cutouts: vec![],
                            generated: None,
                        });
                    }
                }
            }
            "gr_poly" => {
                let mut pts = xy_list(item.child("pts"));
                if let Some(first) = pts.first().copied() {
                    pts.push(first);
                    self.lines_of(pcb, layer, &pts, width);
                    if filled {
                        pcb.regions.push(Region {
                            locked: false,
                            layer,
                            net: NetId::NONE,
                            outline: pts[..pts.len() - 1].iter().map(|p| self.pt(p.0, p.1)).collect(),
                            cutouts: vec![],
                            generated: None,
                        });
                    }
                }
            }
            // `pcb.arcs` holds copper arcs only. Arcs and circles on other layers (silkscreen, fab, mechanical)
            // become polylines of graphic lines, the way the editor keeps a non-copper curve (`gr_curve`).
            "gr_circle" => {
                if let (Some(c), Some(e)) = (item.xy("center"), item.xy("end")) {
                    let r = ((e.0 - c.0).powi(2) + (e.1 - c.1).powi(2)).sqrt();
                    if layer.is_copper() {
                        pcb.arcs.push(BoardArc {
                            locked: false,
                            layer,
                            net: NetId::NONE,
                            center: self.pt(c.0, c.1),
                            radius: Nm::from_mm(r),
                            start_deg: 0.0,
                            end_deg: 360.0,
                            width,
                        });
                    } else {
                        let n = 72;
                        let mut pts: Vec<P> = (0..=n)
                            .map(|k| (c.0 + r * (TAU * k as f64 / n as f64).cos(), c.1 + r * (TAU * k as f64 / n as f64).sin()))
                            .collect();
                        if let Some(first) = pts.first().copied() {
                            pts[n] = first;
                        }
                        self.lines_of(pcb, layer, &pts, width);
                    }
                }
            }
            "gr_arc" => {
                if let (Some(s), Some(m), Some(e)) = (item.xy("start"), item.xy("mid"), item.xy("end")) {
                    match (arc_geom(s, m, e), layer.is_copper()) {
                        (Some((c, r, start, sweep)), true) => {
                            let s0 = start.to_degrees().rem_euclid(360.0);
                            pcb.arcs.push(BoardArc {
                                locked: false,
                                layer,
                                net: NetId::NONE,
                                center: self.pt(c.0, c.1),
                                radius: Nm::from_mm(r),
                                start_deg: s0 as f32,
                                end_deg: (s0 + sweep.to_degrees()) as f32,
                                width,
                            });
                        }
                        (Some(_), false) => {
                            let pts = arc_points(s, m, e).unwrap_or_else(|| vec![s, e]);
                            self.lines_of(pcb, layer, &pts, width);
                        }
                        (None, _) => self.lines_of(pcb, layer, &[s, e], width),
                    }
                }
            }
            "gr_curve" => match curve_ctrl(item) {
                Some(c) => self.lines_of(pcb, layer, &bezier_points(c), width),
                None => self.count("gr_curve without four points"),
            },
            "gr_text" => {
                if let Some((x, y)) = item.xy("at") {
                    // Turn of the third `at` value, converted like a footprint's angle.
                    let rot_deg = kicad_turn_to_pcb(item.child("at").and_then(|a| a.arg_num(2)).unwrap_or(0.0));
                    pcb.texts.push(PcbText {
                        locked: false,
                        rot_deg,
                        layer,
                        pos: self.pt(x, y),
                        text: item.arg(0).unwrap_or("").to_string(),
                        height: Nm::from_mm(font_size(item).unwrap_or(1.0)),
                        style: Some(text_style(item)),
                    });
                }
            }
            "dimension" => {
                let pts = xy_list(item.child("pts"));
                if pts.len() < 2 {
                    return self.count("dimension without two points");
                }
                let ty = item.value("type").unwrap_or("aligned");
                if ty != "aligned" && ty != "orthogonal" {
                    self.count(format!("dimension of type {ty} (imported as a straight dimension)"));
                }
                let text_h = item.child("gr_text").and_then(font_size).unwrap_or(1.0);
                let thick = item.child("style").and_then(|s| s.value_num("thickness")).unwrap_or(0.15);
                pcb.dimensions.push(Dimension {
                    locked: false,
                    units: crate::model::DimUnits::Mm,
                    precision: 2,
                    layer,
                    a: self.pt(pts[0].0, pts[0].1),
                    b: self.pt(pts[1].0, pts[1].1),
                    offset: Nm::from_mm(item.value_num("height").unwrap_or(0.0)),
                    text_height: Nm::from_mm(text_h),
                    line_width: Nm::from_mm(thick),
                    text: item.child("gr_text").and_then(|t| t.arg(0)).map(str::to_string),
                });
            }
            _ => self.count(format!("{kind} item")),
        }
    }

    fn lines_of(&self, pcb: &mut Pcb, layer: Layer, pts: &[P], width: Nm) {
        for w in pts.windows(2) {
            pcb.lines.push(BoardLine {
                locked: false,
                layer,
                a: self.pt(w[0].0, w[0].1),
                b: self.pt(w[1].0, w[1].1),
                width,
            });
        }
    }
}

/// Net id of a `(net N ...)` child, 0 (none) when absent.
/// Anchor and bold of a board text from its `(effects ...)`. KiCad's default is centred on both axes; `left`,
/// `right`, `top` and `bottom` in `(justify ...)` pick the edge. `mirror` and the stroke `thickness` have no
/// field in `TextStyle` and are not kept.
fn text_style(item: &Sx) -> TextStyle {
    let effects = item.child("effects");
    let justify: Vec<&str> = effects
        .and_then(|e| e.child("justify"))
        .map(|j| j.args().iter().filter_map(|a| a.text()).collect())
        .unwrap_or_default();
    let align = if justify.contains(&"left") {
        TbAlign::Left
    } else if justify.contains(&"right") {
        TbAlign::Right
    } else {
        TbAlign::Center
    };
    let valign = if justify.contains(&"top") {
        TbVAlign::Top
    } else if justify.contains(&"bottom") {
        TbVAlign::Bottom
    } else {
        TbVAlign::Middle
    };
    let bold = effects
        .and_then(|e| e.child("font"))
        .and_then(|f| f.child("bold"))
        .is_some_and(|b| b.arg(0) != Some("no"));
    TextStyle {
        align,
        valign,
        bold,
        ..TextStyle::default()
    }
}

fn stroke_width(item: &Sx) -> f64 {
    item.value_num("width")
        .or_else(|| item.child("stroke").and_then(|s| s.value_num("width")))
        .unwrap_or(0.1)
}

fn font_size(item: &Sx) -> Option<f64> {
    item.child("effects")?.child("font")?.child("size")?.arg_num(0)
}

/// `(pts (xy x y) ...)` as millimetre pairs.
fn xy_list(node: Option<&Sx>) -> Vec<P> {
    node.map(|n| n.children("xy").filter_map(|xy| Some((xy.arg_num(0)?, xy.arg_num(1)?))).collect())
        .unwrap_or_default()
}

/// Uid from a KiCad uuid text: FNV-1a 64-bit of the trimmed text, 0 mapped to 1. An empty uuid gives 0
/// (no uid; `Workspace::assign_uids` gives one later).
fn uuid_hash(s: &str) -> u64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    super::uuid_hash(s)
}

/// The schematic symbol a footprint is linked to: the last uuid of its `(path "/.../uuid")`, hashed.
fn sch_uid_of(item: &Sx) -> u64 {
    item.children("path")
        .find_map(|p| p.arg(0))
        .and_then(|p| p.rsplit('/').find(|s| !s.trim().is_empty()))
        .map_or(0, uuid_hash)
}

fn is_edge(item: &Sx) -> bool {
    matches!(item.head(), Some("gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" | "gr_curve")) && item.value("layer") == Some("Edge.Cuts")
}

// ---------------------------------------------------------------- outline

/// Open pieces of the outline, in millimetres, from one Edge.Cuts item.
fn edge_pieces(item: &Sx) -> Vec<Vec<P>> {
    match item.head().unwrap_or("") {
        "gr_line" => match (item.xy("start"), item.xy("end")) {
            (Some(a), Some(b)) => vec![vec![a, b]],
            _ => vec![],
        },
        "gr_rect" => match (item.xy("start"), item.xy("end")) {
            (Some(s), Some(e)) => vec![vec![s, (e.0, s.1), e, (s.0, e.1), s]],
            _ => vec![],
        },
        "gr_circle" => match (item.xy("center"), item.xy("end")) {
            (Some(c), Some(e)) => {
                let r = ((e.0 - c.0).powi(2) + (e.1 - c.1).powi(2)).sqrt();
                let a0 = (e.1 - c.1).atan2(e.0 - c.0);
                vec![(0..=72)
                    .map(|k| (c.0 + r * (a0 + TAU * k as f64 / 72.0).cos(), c.1 + r * (a0 + TAU * k as f64 / 72.0).sin()))
                    .collect()]
            }
            _ => vec![],
        },
        "gr_arc" => match (item.xy("start"), item.xy("mid"), item.xy("end")) {
            (Some(s), Some(m), Some(e)) => vec![arc_points(s, m, e).unwrap_or_else(|| vec![s, e])],
            _ => vec![],
        },
        "gr_curve" => curve_ctrl(item).map(|c| vec![bezier_points(c)]).unwrap_or_default(),
        "gr_poly" => {
            let mut pts = xy_list(item.child("pts"));
            match pts.first().copied() {
                Some(first) if pts.len() > 1 => {
                    pts.push(first);
                    vec![pts]
                }
                _ => vec![],
            }
        }
        _ => vec![],
    }
}

/// The four points of a `gr_curve` (start, control 1, control 2, end), None when there are not four.
fn curve_ctrl(item: &Sx) -> Option<[P; 4]> {
    let p = xy_list(item.child("pts"));
    (p.len() == 4).then(|| [p[0], p[1], p[2], p[3]])
}

/// Flattens a cubic Bézier (start, control 1, control 2, end) into a polyline: 16 segments, more for
/// long curves (about one per 0.25 mm of control polygon, at most 512). The first and last points are
/// the exact ends, so the pieces still chain with the items they touch.
fn bezier_points(c: [P; 4]) -> Vec<P> {
    let len: f64 = c.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum();
    let n = ((len / 0.25).ceil() as usize).clamp(16, 512);
    let mut pts: Vec<P> = (0..=n)
        .map(|k| {
            let t = k as f64 / n as f64;
            let u = 1.0 - t;
            let (a, b, q, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * c[0].0 + b * c[1].0 + q * c[2].0 + d * c[3].0,
                a * c[0].1 + b * c[1].1 + q * c[2].1 + d * c[3].1,
            )
        })
        .collect();
    pts[0] = c[0];
    pts[n] = c[3];
    pts
}

fn near(a: P, b: P) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}

/// Joins open pieces that touch at their ends into chains; `bool` = the chain is closed.
fn chain(mut pieces: Vec<Vec<P>>) -> Vec<(Vec<P>, bool)> {
    let mut out = vec![];
    while let Some(mut cur) = pieces.pop() {
        loop {
            if cur.len() > 2 && near(cur[0], *cur.last().unwrap()) {
                break;
            }
            if extend(&mut cur, &mut pieces) {
                continue;
            }
            cur.reverse();
            if extend(&mut cur, &mut pieces) {
                continue;
            }
            cur.reverse();
            break;
        }
        let closed = cur.len() > 2 && near(cur[0], *cur.last().unwrap());
        out.push((cur, closed));
    }
    out
}

/// Appends one piece that starts or ends at the last point of `cur`; false when none does.
fn extend(cur: &mut Vec<P>, pieces: &mut Vec<Vec<P>>) -> bool {
    let end = *cur.last().unwrap();
    let Some(i) = pieces.iter().position(|p| near(p[0], end) || near(*p.last().unwrap(), end)) else {
        return false;
    };
    let mut p = pieces.swap_remove(i);
    if !near(p[0], end) {
        p.reverse();
    }
    cur.extend(p.into_iter().skip(1));
    true
}

/// The board outline: the closed loop with the largest area (other loops are cutouts, not imported).
fn choose_outline(pieces: Vec<Vec<P>>, cx: &mut Ctx) -> Option<Vec<P>> {
    let pieces: Vec<Vec<P>> = pieces.into_iter().filter(|p| p.len() >= 2).collect();
    if pieces.is_empty() {
        return None;
    }
    let mut best: Option<(f64, Vec<P>)> = None;
    let mut loops = 0;
    for (mut pts, closed) in chain(pieces) {
        if !closed {
            continue;
        }
        loops += 1;
        pts.pop();
        let a = area(&pts).abs();
        if best.as_ref().is_none_or(|b| a > b.0) {
            best = Some((a, pts));
        }
    }
    if loops > 1 {
        cx.warn.push(format!("{} further outline loop(s) ignored: cutouts are not imported", loops - 1));
    }
    if best.is_none() {
        cx.warn.push("board outline is not closed: it is not imported".into());
    }
    best.map(|b| b.1)
}

fn area(pts: &[P]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| pts[i].0 * pts[(i + 1) % n].1 - pts[(i + 1) % n].0 * pts[i].1).sum::<f64>() / 2.0
}

/// Circumcircle of three points and the arc from `s` through `m` to `e`: centre, radius, CCW start
/// angle (radians) and CCW sweep (radians). None when the points are on a line.
fn arc_geom(s: P, m: P, e: P) -> Option<(P, f64, f64, f64)> {
    let d = 2.0 * (s.0 * (m.1 - e.1) + m.0 * (e.1 - s.1) + e.0 * (s.1 - m.1));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (s.0 * s.0 + s.1 * s.1, m.0 * m.0 + m.1 * m.1, e.0 * e.0 + e.1 * e.1);
    let ux = (a2 * (m.1 - e.1) + b2 * (e.1 - s.1) + c2 * (s.1 - m.1)) / d;
    let uy = (a2 * (e.0 - m.0) + b2 * (s.0 - e.0) + c2 * (m.0 - s.0)) / d;
    let r = ((s.0 - ux).powi(2) + (s.1 - uy).powi(2)).sqrt();
    let ang = |p: P| (p.1 - uy).atan2(p.0 - ux);
    let (a_s, a_m, a_e) = (ang(s), ang(m), ang(e));
    let se = (a_e - a_s).rem_euclid(TAU);
    let sm = (a_m - a_s).rem_euclid(TAU);
    let (start, sweep) = if sm < se { (a_s, se) } else { (a_e, (a_s - a_e).rem_euclid(TAU)) };
    Some(((ux, uy), r, start, sweep))
}

/// Points of the arc from `s` to `e` through `m`, starting at `s`.
fn arc_points(s: P, m: P, e: P) -> Option<Vec<P>> {
    let (c, r, start, sweep) = arc_geom(s, m, e)?;
    let n = ((sweep.to_degrees() / 3.0).ceil() as usize).max(8);
    let mut pts: Vec<P> = (0..=n)
        .map(|k| {
            (
                c.0 + r * (start + sweep * k as f64 / n as f64).cos(),
                c.1 + r * (start + sweep * k as f64 / n as f64).sin(),
            )
        })
        .collect();
    let dist = |a: P, b: P| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
    if dist(pts[0], s) > dist(pts[0], e) {
        pts.reverse();
    }
    pts[0] = s;
    let last = pts.len() - 1;
    pts[last] = e;
    Some(pts)
}

// ---------------------------------------------------------------- stack-up

/// `(stackup (layer ...) ...)` → rows from the top; None when it has fewer than two copper rows.
fn build_stackup(st: &Sx, cx: &mut Ctx) -> Option<Stackup> {
    let mut rows = vec![];
    let mut dielectrics = 0;
    for l in st.children("layer") {
        let name = l.arg(0).unwrap_or("");
        let thickness = Nm::from_mm(l.value_num("thickness").unwrap_or(0.0));
        let material = l.value("material").map(str::to_string);
        let dk = l.value_num("epsilon_r");
        let df = l.value_num("loss_tangent").unwrap_or(0.0) as f32;
        if name.starts_with("dielectric") {
            dielectrics += 1;
            let ty = l.value("type").unwrap_or("");
            let mut dielectric_type = ty.to_string();
            if let Some(first) = dielectric_type.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            rows.push(StackLayer {
                name: format!("Dielectric {dielectrics}"),
                kind: StackKind::Dielectric,
                thickness,
                material: material.unwrap_or_else(|| "FR-4".into()),
                dk: dk.unwrap_or(4.8) as f32,
                layer: None,
                df,
                dielectric_type,
                plane: false,
                plane_net: NetId::NONE,
            });
            continue;
        }
        let Some(layer) = cx.layer(name) else {
            cx.warn.push(format!("stack-up row {name} not kept"));
            continue;
        };
        let (kind, material, dk) = match layer {
            Layer::Top | Layer::Mid(_) | Layer::Bottom => (StackKind::Copper, material.unwrap_or_else(|| "Copper".into()), 0.0),
            Layer::TopSolder | Layer::BottomSolder => (
                StackKind::SolderMask,
                material.unwrap_or_else(|| "Solder Resist".into()),
                dk.unwrap_or(3.5) as f32,
            ),
            Layer::TopOverlay | Layer::BottomOverlay => (StackKind::Overlay, String::new(), 0.0),
            Layer::TopPaste | Layer::BottomPaste => (StackKind::Paste, String::new(), 0.0),
            _ => {
                cx.warn.push(format!("stack-up row {name} not kept"));
                continue;
            }
        };
        rows.push(StackLayer {
            name: layer.name(),
            kind,
            thickness,
            material,
            dk,
            layer: Some(layer),
            df: 0.0,
            dielectric_type: String::new(),
            plane: false,
            plane_net: NetId::NONE,
        });
    }
    if rows.iter().filter(|r| r.kind == StackKind::Copper).count() < 2 {
        return None;
    }
    Some(Stackup {
        via_templates: vec![],
        layers: rows,
        drill_pairs: vec![],
        impedance: vec![],
    })
}

// ---------------------------------------------------------------- footprints

/// A KiCad angle (degrees, counter-clockwise on the screen, y down) as PCBCraft's turn: positive turns
/// are clockwise on the screen (`sheet::rot_deg_v` maps +x to +y), so the sign flips. KiCad -90 is 90 here.
fn kicad_turn_to_pcb(deg: f64) -> f32 {
    (-deg).rem_euclid(360.0) as f32
}

fn mirror(p: Pt) -> Pt {
    [Nm(-p[0].0), p[1]]
}

fn swap_side(l: Layer) -> Layer {
    match l {
        Layer::Top => Layer::Bottom,
        Layer::Bottom => Layer::Top,
        Layer::TopOverlay => Layer::BottomOverlay,
        Layer::BottomOverlay => Layer::TopOverlay,
        Layer::TopSolder => Layer::BottomSolder,
        Layer::BottomSolder => Layer::TopSolder,
        Layer::TopPaste => Layer::BottomPaste,
        Layer::BottomPaste => Layer::TopPaste,
        other => other,
    }
}

/// Turns a definition read in file orientation into the component-side frame of a back-side footprint:
/// x mirrored (pads, graphics, courtyard, holes, bodies), pad rotations negated, sides swapped.
/// 3D model files (`models`) are left as they are.
fn to_own_frame(def: &mut FootprintDef, bottom: bool) {
    if !bottom {
        return;
    }
    for pad in &mut def.pads {
        pad.pos = mirror(pad.pos);
        pad.rot_deg = (-pad.rot_deg).rem_euclid(360.0);
        pad.custom = pad.custom.iter().map(|p| mirror(*p)).collect();
        pad.layers = match pad.layers {
            PadLayers::Top => PadLayers::Bottom,
            PadLayers::Bottom => PadLayers::Top,
            PadLayers::Through => PadLayers::Through,
        };
    }
    for g in &mut def.graphics {
        match g {
            FpGraphic::Line { layer, a, b, .. } | FpGraphic::Rect { layer, a, b, .. } => {
                *layer = swap_side(*layer);
                *a = mirror(*a);
                *b = mirror(*b);
            }
            FpGraphic::Circle { layer, c, .. } => {
                *layer = swap_side(*layer);
                *c = mirror(*c);
            }
            FpGraphic::Arc {
                layer, c, start_deg, end_deg, ..
            } => {
                *layer = swap_side(*layer);
                *c = mirror(*c);
                let (s, e) = (*start_deg, *end_deg);
                *start_deg = 180.0 - e;
                *end_deg = 180.0 - s;
            }
        }
    }
    let [a, b] = def.courtyard;
    let (xa, xb) = (-a[0].0, -b[0].0);
    def.courtyard = [[Nm(xa.min(xb)), Nm(a[1].0.min(b[1].0))], [Nm(xa.max(xb)), Nm(a[1].0.max(b[1].0))]];
    for (p, _) in &mut def.npth {
        *p = mirror(*p);
    }
    for body in &mut def.bodies {
        body.offset = mirror(body.offset);
        if let BodyKind::Extruded(outline) = &mut body.kind {
            for p in outline {
                *p = mirror(*p);
            }
        }
    }
}

/// Pads, holes and courtyard of a footprint, read by hand when the footprint reader is missing.
/// Graphics and 3D bodies are not read by this fallback.
fn fallback_def(item: &Sx, name: &str) -> FootprintDef {
    let mut def = FootprintDef {
        layers: Default::default(),
        name: name.into(),
        ..Default::default()
    };
    let mm = Nm::from_mm;
    for pad in item.children("pad") {
        let number = pad.arg(0).unwrap_or("").to_string();
        let kind = pad.arg(1).unwrap_or("");
        let (x, y) = pad.xy("at").unwrap_or((0.0, 0.0));
        let rot = pad.child("at").and_then(|a| a.arg_num(2)).unwrap_or(0.0) as f32;
        let (w, h) = pad.xy("size").unwrap_or((0.0, 0.0));
        let (hole, slot) = match pad.child("drill") {
            Some(d) if d.arg(0) == Some("oval") => (d.arg_num(1).unwrap_or(0.0), d.arg_num(2).unwrap_or(0.0)),
            Some(d) => (d.arg_num(0).unwrap_or(0.0), 0.0),
            None => (0.0, 0.0),
        };
        let layers: Vec<&str> = pad
            .child("layers")
            .map(|l| l.args().iter().filter_map(|a| a.text()).collect())
            .unwrap_or_default();
        let has = |s: &str| layers.contains(&s);
        let through = kind != "smd" && kind != "connect" || layers.iter().any(|l| *l == "*.Cu" || *l == "F&B.Cu") || (has("F.Cu") && has("B.Cu"));
        if kind == "np_thru_hole" {
            def.npth.push(([mm(x), mm(y)], mm(hole)));
            continue;
        }
        let shape = match pad.arg(2).unwrap_or("rect") {
            "circle" => PadShape::Round,
            "oval" => PadShape::Slot,
            "roundrect" => PadShape::Rect,
            _ => PadShape::Rect,
        };
        let pad_layers = if through {
            PadLayers::Through
        } else if has("B.Cu") {
            PadLayers::Bottom
        } else {
            PadLayers::Top
        };
        def.pads.push(PadDef {
            number,
            pos: [mm(x), mm(y)],
            size: [mm(w), mm(h)],
            shape,
            corner_radius: if pad.arg(2) == Some("roundrect") {
                mm(pad.value_num("roundrect_rratio").unwrap_or(0.25).clamp(0.0, 0.5) * w.min(h))
            } else {
                Nm::ZERO
            },
            hole: mm(hole),
            layers: pad_layers,
            rot_deg: rot,
            paste: !through,
            slot: mm(slot),
            ..Default::default()
        });
    }
    let xs = def
        .pads
        .iter()
        .flat_map(|p| [p.pos[0].mm64() - p.size[0].mm64() / 2.0, p.pos[0].mm64() + p.size[0].mm64() / 2.0]);
    let (mut x0, mut x1) = (f64::INFINITY, f64::NEG_INFINITY);
    for x in xs {
        x0 = x0.min(x);
        x1 = x1.max(x);
    }
    let ys = def
        .pads
        .iter()
        .flat_map(|p| [p.pos[1].mm64() - p.size[1].mm64() / 2.0, p.pos[1].mm64() + p.size[1].mm64() / 2.0]);
    let (mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY);
    for y in ys {
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    if !def.pads.is_empty() {
        def.courtyard = [[mm(x0 - 0.25), mm(y0 - 0.25)], [mm(x1 + 0.25), mm(y1 + 0.25)]];
    }
    def
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::connectivity;

    fn board(text: &str) -> Pcb {
        read(text).unwrap().value
    }

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// The outline's minimum x and y are 0 (the chain may start at any corner).
    fn assert_min_corner_is_origin(outline: &[Pt]) {
        assert_eq!(outline.iter().map(|p| p[0].0).min(), Some(0));
        assert_eq!(outline.iter().map(|p| p[1].0).min(), Some(0));
    }

    const TWO_LAYER: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
    (36 "B.SilkS" user "B.Silkscreen")
    (37 "F.SilkS" user "F.Silkscreen")
    (38 "B.Mask" user)
    (39 "F.Mask" user)
    (44 "Edge.Cuts" user)
    (45 "Dwgs.User" user "User.Drawings")
    (46 "F.CrtYd" user)
    (47 "F.Fab" user))
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (net 1 "GND")
  (net 2 "VCC")
  (gr_line (start 100 50) (end 140 50) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_line (start 140 50) (end 140 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_line (start 140 80) (end 100 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_line (start 100 80) (end 100 50) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (uuid "11111111-aaaa") (at 120 65)
    (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (property "Value" "10k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.25) (net 1 "GND") (uuid "aaaa-1"))
    (pad "2" smd roundrect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (roundrect_rratio 0.25) (net 2 "VCC") (uuid "aaaa-2")))
  (segment (start 119.2 65) (end 115 65) (width 0.25) (layer "F.Cu") (net 1) (uuid "t1"))
  (segment (start 115 65) (end 110 65) (width 0.25) (layer "F.Cu") (net 1) (uuid "t2"))
  (segment (start 110 65) (end 110 60) (width 0.25) (layer "F.Cu") (net 1) (uuid "t3"))
  (via (at 110 65) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net 1) (uuid "v1"))
  (zone (net 1) (net_name "GND") (layer "B.Cu") (uuid "z1") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.4))
    (polygon (pts (xy 100 50) (xy 140 50) (xy 140 80) (xy 100 80)))
    (filled_polygon (layer "B.Cu") (pts (xy 101 51) (xy 139 51) (xy 139 79) (xy 101 79))))
  (zone (net 0) (net_name "") (layers "F.Cu") (uuid "k1") (hatch edge 0.5)
    (connect_pads (clearance 0))
    (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
    (polygon (pts (xy 130 52) (xy 138 52) (xy 138 58) (xy 130 58))))
  (gr_line (start 102 55) (end 110 55) (layer "F.SilkS") (stroke (width 0.12) (type solid)))
  (gr_text "HELLO" (at 105 52) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
  (dimension (type aligned) (layer "Dwgs.User") (uuid "d1") (pts (xy 100 45) (xy 140 45)) (height 3)
    (gr_text "40.000 mm" (at 120 41.5) (layer "Dwgs.User") (effects (font (size 1 1) (thickness 0.15))))
    (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (extension_height 0.58642) (extension_offset 0.5) (keep_text_aligned yes))))
"#;

    #[test]
    fn two_layer_board_counts_and_outline() {
        let imp = read(TWO_LAYER).unwrap();
        let pcb = imp.value;
        assert_eq!(pcb.stackup.copper_layers(), vec![Layer::Top, Layer::Bottom]);
        assert_eq!(pcb.nets.len(), 2, "net 0 is not a net");
        assert_eq!(pcb.footprints.len(), 1);
        assert_eq!(pcb.footprints[0].designator, "R1");
        assert_eq!(pcb.footprints[0].comment, "10k");
        assert_eq!(pcb.footprints[0].uid, uuid_hash("11111111-aaaa"));
        assert_eq!(pcb.footprints[0].sch_uid, 0, "no (path ...) in this fixture");
        assert_eq!(pcb.footprints[0].pad_nets.len(), 2);
        assert!(pcb.fp_defs.contains_key("R_0603_1608Metric"));
        // Three collinear pieces of net 1 join into one track; the vertical piece is a second track.
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[0].points.len(), 2);
        assert_eq!(pcb.vias.len(), 1);
        assert_eq!((pcb.vias[0].from, pcb.vias[0].to), (Layer::Top, Layer::Bottom));
        assert_eq!(pcb.pours.len(), 1);
        assert_eq!(pcb.pours[0].filled.len(), 1);
        assert_eq!(pcb.keepouts.len(), 1);
        assert_eq!(pcb.keepouts[0].layer, Some(Layer::Top));
        assert!(pcb.keepouts[0].rules.tracks && !pcb.keepouts[0].rules.vias);
        assert_eq!(pcb.lines.len(), 1);
        assert_eq!(pcb.texts.len(), 1);
        assert_eq!(pcb.dimensions.len(), 1);
        assert_eq!(pcb.dimensions[0].text.as_deref(), Some("40.000 mm"));
        assert_eq!(pcb.dimensions[0].layer, Layer::Mechanical(1));
        assert!(pcb.shown_layers.contains(&Layer::Mechanical(1)));
        // Outline: origin moved from (100, 50) to (0, 0), 40 x 30 mm.
        let outline = pcb.outline.as_ref().unwrap();
        assert_eq!(outline.len(), 4);
        assert_min_corner_is_origin(outline);
        assert_eq!((pcb.board_w, pcb.board_h), (mm(40.0), mm(30.0)));
        assert_eq!(pcb.footprints[0].pos, [mm(20.0), mm(15.0)]);
        assert!(imp.warnings.iter().any(|w| w.starts_with("board origin moved by (-100.000000, -50.000000)")));
    }

    #[test]
    fn copper_connectivity_through_track_and_via() {
        let pcb = board(TWO_LAYER);
        let conn = connectivity::analyze(&pcb);
        // The GND cluster holds the pad, the track pieces and the via.
        let gnd = conn.clusters.iter().find(|c| c.nets == vec![NetId(1)]).expect("a GND cluster");
        assert!(gnd.items.iter().filter(|i| matches!(i, BoardItem::Via(_))).count() == 1);
        assert!(gnd.items.iter().filter(|i| matches!(i, BoardItem::TrackSeg { .. })).count() >= 2);
        assert!(gnd.items.iter().any(|i| matches!(i, BoardItem::Pad { .. })));
        assert!(connectivity::shorts(&pcb, &conn).is_empty());
    }

    #[test]
    fn four_layer_stackup_blind_via_and_inner_zone() {
        let text = r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (2 "In2.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (setup
    (stackup
      (layer "F.SilkS" (type "Top Silk Screen"))
      (layer "F.Paste" (type "Top Solder Paste"))
      (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
      (layer "F.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.2) (loss_tangent 0.02))
      (layer "In1.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 2" (type "core") (thickness 1.0) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
      (layer "In2.Cu" (type "copper") (thickness 0.035))
      (layer "dielectric 3" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.2) (loss_tangent 0.02))
      (layer "B.Cu" (type "copper") (thickness 0.035))
      (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))
      (layer "B.SilkS" (type "Bottom Silk Screen"))))
  (net 0 "")
  (net 1 "SIG")
  (net 2 "VCC")
  (gr_rect (start 100 50) (end 140 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)) (fill none))
  (via blind (at 105 60) (size 0.5) (drill 0.2) (layers "F.Cu" "In1.Cu") (net 1))
  (segment (start 105 60) (end 120 60) (width 0.15) (layer "In1.Cu") (net 1))
  (zone (net 2) (net_name "VCC") (layers "In1.Cu") (uuid "z2") (hatch edge 0.5)
    (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.4))
    (polygon (pts (xy 100 50) (xy 140 50) (xy 140 80) (xy 100 80)))
    (filled_polygon (layer "In1.Cu") (pts (xy 101 51) (xy 139 51) (xy 139 79) (xy 101 79)))))
"#;
        let pcb = board(text);
        assert_eq!(pcb.stackup.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom]);
        let d = &pcb.stackup.drill_pairs;
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].from, d[0].to), (Layer::Top, Layer::Mid(1)));
        assert_eq!(pcb.vias.len(), 1);
        assert_eq!((pcb.vias[0].from, pcb.vias[0].to), (Layer::Top, Layer::Mid(1)));
        assert_eq!(pcb.vias[0].kind(&pcb.stackup), ViaKind::Blind);
        assert_eq!(pcb.tracks[0].layer, Layer::Mid(1));
        assert_eq!(pcb.pours.len(), 1);
        assert_eq!((pcb.pours[0].layer, pcb.pours[0].net), (Layer::Mid(1), NetId(2)));
        assert_eq!(pcb.pours[0].filled.len(), 1);
        assert_eq!(pcb.outline.as_ref().unwrap().len(), 4);
        assert_eq!(pcb.stackup.layers.iter().filter(|r| r.kind == StackKind::Dielectric).count(), 3);
    }

    #[test]
    fn outline_with_arc_and_shift() {
        let text = r#"(kicad_pcb (version 20240108) (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (gr_line (start 100 50) (end 130 50) (layer "Edge.Cuts") (width 0.1))
  (gr_arc (start 130 50) (mid 134.9497 52.0503) (end 137 57) (layer "Edge.Cuts") (width 0.1))
  (gr_line (start 137 57) (end 137 80) (layer "Edge.Cuts") (width 0.1))
  (gr_line (start 137 80) (end 100 80) (layer "Edge.Cuts") (width 0.1))
  (gr_line (start 100 80) (end 100 50) (layer "Edge.Cuts") (width 0.1)))
"#;
        let pcb = board(text);
        let outline = pcb.outline.as_ref().unwrap();
        assert!(outline.len() > 6, "the arc is approximated by several points");
        assert_min_corner_is_origin(outline);
        assert!((pcb.board_w.mm64() - 37.0).abs() < 1e-6);
        assert!((pcb.board_h.mm64() - 30.0).abs() < 1e-6);
    }

    #[test]
    fn bottom_footprint_is_stored_in_component_frame() {
        // The file holds pad positions already mirrored in x: the pad sits at x = -1 from the origin.
        let text = r#"(kicad_pcb (version 20240108) (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (footprint "Package_SO:SOT" (layer "B.Cu") (uuid "bb") (at 10 10)
    (pad "1" smd rect (at -1.0 0.5) (size 0.6 0.6) (layers "B.Cu" "B.Paste" "B.Mask") (net 0 "")))
)
"#;
        let pcb = board(text);
        let f = &pcb.footprints[0];
        assert!(f.bottom);
        assert_eq!(f.pos, [mm(10.0), mm(10.0)]);
        let def = &pcb.fp_defs[&f.footprint];
        assert_eq!(def.pads[0].pos, [mm(1.0), mm(0.5)], "stored mirrored in x");
        assert_eq!(def.pads[0].layers, PadLayers::Top, "back-side copper is the component side");
        // The board position is the one the file gives: 10 - 1 = 9, 10 + 0.5.
        let world_x = f.pos[0].mm64() - def.pads[0].pos[0].mm64();
        assert!((world_x - 9.0).abs() < 1e-9);
    }

    #[test]
    fn identical_footprints_share_one_definition() {
        // Nets belong to the instance, so only pad positions make a new definition.
        let fp = |uuid: &str, at: f64, pad2_x: f64, extra: &str| {
            format!(
                r#"(footprint "Lib:Part" (layer "F.Cu") (uuid "{uuid}") (at {at} 10)
  (pad "1" smd rect (at -1 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "A"))
  (pad "2" smd rect (at {pad2_x} 0) (size 0.6 0.6) (layers "F.Cu") {extra})
)"#
            )
        };
        let text = format!(
            "(kicad_pcb (layers (0 \"F.Cu\" signal)) {} {} {})",
            fp("u1", 5.0, 1.0, "(net 2 \"B\")"),
            fp("u2", 15.0, 1.0, "(net 3 \"C\")"),
            fp("u3", 25.0, 1.5, "(net 3 \"C\")")
        );
        let pcb = board(&text);
        assert_eq!(pcb.footprints.len(), 3);
        assert_eq!(pcb.fp_defs.len(), 2, "two geometries under one library name");
        assert_eq!(pcb.footprints[0].footprint, pcb.footprints[1].footprint);
        assert_ne!(pcb.footprints[0].footprint, pcb.footprints[2].footprint);
    }

    #[test]
    fn collinear_segments_join_and_turns_do_not() {
        let text = r#"(kicad_pcb (layers (0 "F.Cu" signal))
  (segment (start 100 60) (end 110 60) (width 0.2) (layer "F.Cu") (net 1))
  (segment (start 110 60) (end 120 60) (width 0.2) (layer "F.Cu") (net 1))
  (segment (start 120 60) (end 120 70) (width 0.2) (layer "F.Cu") (net 1)))"#;
        let pcb = board(text);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[0].points.len(), 2);
    }

    #[test]
    fn footprint_links_to_its_schematic_symbol_by_path() {
        let text = r#"(kicad_pcb (layers (0 "F.Cu" signal))
  (footprint "Lib:R" (layer "F.Cu") (uuid " aa-1 ") (at 1 1) (path "/root-uuid/sym-uuid-9"))
)"#;
        let pcb = board(text);
        assert_eq!(pcb.footprints[0].uid, uuid_hash("aa-1"));
        assert_eq!(pcb.footprints[0].sch_uid, uuid_hash("sym-uuid-9"));
        assert_ne!(uuid_hash("aa-1"), 0);
    }

    #[test]
    fn gr_curve_side_closes_the_outline() {
        let text = r#"(kicad_pcb (layers (44 "Edge.Cuts" user))
  (gr_line (start 100 50) (end 140 50) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_line (start 140 50) (end 140 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_line (start 140 80) (end 100 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
  (gr_curve (pts (xy 100 80) (xy 90 75) (xy 90 55) (xy 100 50)) (layer "Edge.Cuts") (stroke (width 0.05) (type default)))
)"#;
        let imp = read(text).unwrap();
        let outline = imp.value.outline.as_ref().expect("a closed outline");
        // The curve bulges left of x = 100, so the board is wider than the 40 mm of the straight sides.
        assert!(outline.len() > 4, "curve points kept: {}", outline.len());
        assert!(imp.value.board_w > mm(40.0), "{:?}", imp.value.board_w);
        assert!(
            !imp.warnings
                .iter()
                .any(|w| w.contains("not closed") || w.contains("no board outline") || w.contains("gr_curve")),
            "{:?}",
            imp.warnings
        );
    }

    /// Graphic arcs and circles off copper are lines, not copper arcs; the DRC routing-layer check then
    /// has nothing to report for them. Copper graphic arcs stay arcs.
    #[test]
    fn graphic_arcs_off_copper_are_lines() {
        let text = r#"(kicad_pcb (layers (0 "F.Cu" signal) (37 "F.SilkS" user) (39 "F.Fab" user))
  (gr_arc (start 100 100) (mid 107.071 102.929) (end 110 110) (layer "F.SilkS") (stroke (width 0.12) (type solid)))
  (gr_circle (center 110 100) (end 111 100) (layer "F.Fab") (stroke (width 0.1) (type solid)) (fill none))
  (gr_arc (start 120 100) (mid 127.071 102.929) (end 130 110) (layer "F.Cu") (stroke (width 0.2) (type solid)))
)"#;
        let pcb = read(text).unwrap().value;
        assert_eq!(pcb.arcs.len(), 1, "only the copper arc");
        assert_eq!(pcb.arcs[0].layer, Layer::Top);
        let silk: Vec<_> = pcb.lines.iter().filter(|l| l.layer == Layer::TopOverlay).collect();
        assert!(silk.len() >= 8, "the silkscreen arc as segments: {}", silk.len());
        assert_eq!(silk[0].a, [mm(100.0), mm(100.0)]);
        assert_eq!(silk[silk.len() - 1].b, [mm(110.0), mm(110.0)]);
        let fab = pcb.lines.iter().filter(|l| l.layer == Layer::AssemblyTop).count();
        assert!(fab >= 72, "the fab circle as a closed polyline: {fab}");
        let v = crate::drc::run(
            &pcb,
            &crate::drc::DrcOptions {
                only: vec!["RoutingLayers".into()],
                max: 0,
            },
        );
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn gr_curve_on_silkscreen_becomes_lines() {
        let text = r#"(kicad_pcb (layers (37 "F.SilkS" user "F.Silkscreen"))
  (gr_curve (pts (xy 100 80) (xy 90 75) (xy 90 55) (xy 100 50)) (layer "F.SilkS") (stroke (width 0.12) (type solid)))
)"#;
        let imp = read(text).unwrap();
        let lines = &imp.value.lines;
        assert!(lines.len() >= 16, "{} segments", lines.len());
        assert!(lines.iter().all(|l| l.layer == Layer::TopOverlay && l.width == mm(0.12)));
        // Consecutive segments share their ends, and the curve keeps its exact end points.
        for w in lines.windows(2) {
            assert_eq!(w[0].b, w[1].a);
        }
        assert_eq!(lines[0].a, [mm(100.0), mm(80.0)]);
        assert_eq!(lines[lines.len() - 1].b, [mm(100.0), mm(50.0)]);
        assert!(!imp.warnings.iter().any(|w| w.contains("gr_curve")), "{:?}", imp.warnings);
    }

    #[test]
    fn not_a_board_is_an_error() {
        assert!(read("(kicad_sch (version 1))").is_err());
        assert!(read("(kicad_pcb (version").is_err());
    }

    /// KiCad 10 style: no net table, every reference by name only.
    const KICAD10_NAMES: &str = r#"(kicad_pcb (version 20260206) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (gr_rect (start 100 50) (end 140 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)) (fill none))
  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (uuid "11111111-aaaa") (at 120 65)
    (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (property "Value" "10k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (net "SIG") (uuid "aaaa-1"))
    (pad "2" smd roundrect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (net "GND") (uuid "aaaa-2")))
  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (uuid "11111111-bbbb") (at 130 65)
    (property "Reference" "R2" (at 0 -1.5) (layer "F.SilkS"))
    (property "Value" "1k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (net "GND") (uuid "bbbb-1"))
    (pad "2" smd roundrect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Paste" "F.Mask") (net "SIG") (uuid "bbbb-2")))
  (segment (start 119.2 65) (end 115 65) (width 0.25) (layer "F.Cu") (net "SIG") (uuid "t1"))
  (via (at 110 65) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "SIG") (uuid "v1"))
  (zone (net "GND") (layer "B.Cu") (uuid "z1") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.4))
    (polygon (pts (xy 100 50) (xy 140 50) (xy 140 80) (xy 100 80)))
    (filled_polygon (layer "B.Cu") (pts (xy 101 51) (xy 139 51) (xy 139 79) (xy 101 79))))
)"#;

    #[test]
    fn kicad10_nets_by_name_only() {
        let pcb = board(KICAD10_NAMES);
        assert_eq!(pcb.nets.len(), 2);
        let id = |name: &str| pcb.nets.iter().find(|n| n.name == name).map(|n| n.id).expect(name);
        let (sig, gnd) = (id("SIG"), id("GND"));
        assert_ne!(sig, gnd);
        assert_ne!(sig, NetId::NONE);
        assert_eq!(pcb.footprints[0].pad_nets, vec![("1".to_string(), sig), ("2".to_string(), gnd)]);
        assert_eq!(pcb.footprints[1].pad_nets, vec![("1".to_string(), gnd), ("2".to_string(), sig)]);
        assert_eq!(pcb.tracks[0].net, sig);
        assert_eq!(pcb.vias[0].net, sig);
        assert_eq!(pcb.pours.len(), 1);
        assert_eq!(pcb.pours[0].net, gnd);
    }

    #[test]
    fn net_forms_mix_and_a_numeric_name_stays_a_name() {
        // Numbered table entry 5 "SIG"; a pad by name finds it; a name "5" is a new net, not number 5.
        let text = r#"(kicad_pcb (version 20260206) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "")
  (net 5 "SIG")
  (footprint "R:R" (layer "F.Cu") (uuid "u1") (at 120 65)
    (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.9 0.9) (layers "F.Cu") (net "SIG") (uuid "p1"))
    (pad "2" smd rect (at 1 0) (size 0.9 0.9) (layers "F.Cu") (net 5 "SIG") (uuid "p2"))
    (pad "3" smd rect (at 2 0) (size 0.9 0.9) (layers "F.Cu") (net "5") (uuid "p3"))
    (pad "4" smd rect (at 3 0) (size 0.9 0.9) (layers "F.Cu") (net 0 "") (uuid "p4")))
  (segment (start 119.2 65) (end 115 65) (width 0.25) (layer "F.Cu") (net 5) (uuid "t1"))
  (zone (net 0) (net_name "GND") (layer "B.Cu") (uuid "z1") (hatch edge 0.5)
    (polygon (pts (xy 100 50) (xy 140 50) (xy 140 80) (xy 100 80)))
    (filled_polygon (layer "B.Cu") (pts (xy 101 51) (xy 139 51) (xy 139 79) (xy 101 79))))
)"#;
        let pcb = board(text);
        let sig = pcb.nets.iter().find(|n| n.name == "SIG").expect("SIG").id;
        assert_eq!(sig, NetId(5));
        let named5 = pcb.nets.iter().find(|n| n.name == "5").expect("a net named 5");
        assert_ne!(named5.id, NetId(5));
        let pads = &pcb.footprints[0].pad_nets;
        assert_eq!(pads, &vec![("1".to_string(), sig), ("2".to_string(), sig), ("3".to_string(), named5.id)]);
        assert_eq!(pcb.tracks[0].net, sig);
        // A zone with `(net 0)` is on no net, whatever its `net_name` says.
        assert_eq!(pcb.pours.len(), 1);
        assert_eq!(pcb.pours[0].net, NetId::NONE);
    }

    #[test]
    fn board_text_keeps_rotation_justification_and_bold() {
        let text = r#"(kicad_pcb (version 20260206) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (39 "B.SilkS" user) (44 "Edge.Cuts" user))
  (gr_rect (start 100 50) (end 140 80) (layer "Edge.Cuts") (stroke (width 0.05) (type default)) (fill none))
  (gr_text "GN   TX   RX   +V" (at 290.2 139.95 90) (layer "F.SilkS") (effects (font (size 0.6 0.6) (thickness 0.15) (bold yes))))
  (gr_text "Designer" (at 167.81 164.998 90) (layer "B.SilkS") (effects (font (size 1 1) (thickness 0.1)) (justify right bottom mirror)))
)"#;
        let pcb = board(text);
        assert_eq!(pcb.texts.len(), 2);
        let (a, b) = (&pcb.texts[0], &pcb.texts[1]);
        assert_eq!(a.text, "GN   TX   RX   +V");
        // KiCad 90 (counter-clockwise on the screen) is 270 in PCBCraft's sense.
        assert_eq!(a.rot_deg, 270.0);
        let sa = a.style.as_ref().expect("a style");
        assert!(sa.bold);
        assert_eq!((sa.align, sa.valign), (TbAlign::Center, TbVAlign::Middle));
        assert_eq!(b.rot_deg, 270.0);
        let sb = b.style.as_ref().expect("a style");
        assert!(!sb.bold);
        assert_eq!((sb.align, sb.valign), (TbAlign::Right, TbVAlign::Bottom));
    }

    /// A back-side footprint at 90 (KiCad -90): the file gives pad positions already mirrored in x, and the
    /// KiCad turn carries them to the board. Pad (-1, 0.5) turns to (-0.5, -1) about the origin (10, 10).
    #[test]
    fn bottom_footprint_pad_follows_its_turn() {
        let text = r#"(kicad_pcb (version 20240108) (layers (0 "F.Cu" signal) (31 "B.Cu" signal))
  (footprint "Lib:Part" (layer "B.Cu") (uuid "bb2") (at 10 10 -90)
    (pad "1" smd rect (at -1.0 0.5 -90) (size 0.6 0.6) (layers "B.Cu" "B.Paste" "B.Mask") (net 0 "")))
)
"#;
        let pcb = board(text);
        let f = &pcb.footprints[0];
        assert!(f.bottom);
        assert_eq!(f.rot_deg, 90.0);
        let p = crate::pcb_geom::pads_world(&pcb, f)[0];
        assert!((p.x - 9.5).abs() < 1e-4 && (p.y - 9.0).abs() < 1e-4, "{p:?}");
    }

    /// Pad-to-track check on a board. For each pad with a net, counts the pads with a track endpoint
    /// of the same net inside the pad's world box (`same`), with a track endpoint of another net inside
    /// it (`other`), and the same as `other` but only for endpoints on a layer the pad is on
    /// (`other_on_pad`: a Top pad is on Top, a Bottom pad on Bottom, a through pad on every copper layer).
    /// The box is `pads_world`'s centre, the pad's own size and turn, and the footprint's flip and turn.
    fn pad_track_overlaps(pcb: &Pcb) -> (usize, usize, usize, usize) {
        use crate::sheet_geom::rot_deg_v;
        use emath::{vec2, Vec2};
        let mut ends: Vec<(NetId, Layer, Vec2)> = vec![];
        for t in &pcb.tracks {
            for p in [t.points.first(), t.points.last()].into_iter().flatten() {
                ends.push((t.net, t.layer, vec2(p[0].mm(), p[1].mm())));
            }
        }
        let (mut pads_with_net, mut same, mut other, mut other_on_pad) = (0, 0, 0, 0);
        for f in &pcb.footprints {
            let Some(def) = pcb.def_of(f) else { continue };
            let centres = crate::pcb_geom::pads_world(pcb, f);
            let to_world = |v: Vec2| {
                let v = if f.bottom { vec2(-v.x, v.y) } else { v };
                rot_deg_v(v, f.rot_deg)
            };
            for (i, pad) in def.pads.iter().enumerate() {
                let Some(net) = f.pad_nets.iter().find(|(n, _)| *n == pad.number).map(|(_, n)| *n) else {
                    continue;
                };
                pads_with_net += 1;
                let (w, h) = (pad.size[0].mm() / 2.0, pad.size[1].mm() / 2.0);
                let corners: Vec<Vec2> = [(-w, -h), (w, -h), (w, h), (-w, h)]
                    .iter()
                    .map(|&(x, y)| to_world(rot_deg_v(vec2(x, y), pad.rot_deg)))
                    .collect();
                let c = centres[i].to_vec2();
                let lo = corners.iter().fold(vec2(f32::MAX, f32::MAX), |a, p| vec2(a.x.min(p.x), a.y.min(p.y))) + c;
                let hi = corners.iter().fold(vec2(f32::MIN, f32::MIN), |a, p| vec2(a.x.max(p.x), a.y.max(p.y))) + c;
                let inside = |p: Vec2| p.x >= lo.x - 1e-3 && p.x <= hi.x + 1e-3 && p.y >= lo.y - 1e-3 && p.y <= hi.y + 1e-3;
                let on_pad_layer = |l: Layer| match pad.layers {
                    PadLayers::Top => l == Layer::Top,
                    PadLayers::Bottom => l == Layer::Bottom,
                    PadLayers::Through => l.is_copper(),
                };
                let hits: Vec<(NetId, Layer)> = ends.iter().filter(|(_, _, p)| inside(*p)).map(|(n, l, _)| (*n, *l)).collect();
                if hits.iter().any(|(n, _)| *n == net) {
                    same += 1;
                }
                if hits.iter().any(|(n, _)| *n != net && *n != NetId::NONE) {
                    other += 1;
                }
                if hits.iter().any(|(n, l)| *n != net && *n != NetId::NONE && on_pad_layer(*l)) {
                    other_on_pad += 1;
                }
            }
        }
        (pads_with_net, same, other, other_on_pad)
    }

    /// KiCad 10 rotated capacitor (from a real board): the GND pad (pad 1, file x = -0.4 at
    /// footprint angle -90) must sit above the centre, where its GND track ends.
    const C7: &str = r#"(kicad_pcb (version 20260206) (layers (0 "F.Cu" signal) (31 "B.Cu" signal))
  (net 0 "") (net 1 "GND") (net 2 "+3.3V")
  (footprint "myCapacitor:C_0402" (layer "F.Cu") (uuid "c7") (at 159.8 139.4 -90)
    (pad "1" smd roundrect (at -0.4 0 90) (size 0.5 0.6) (layers "F.Cu" "F.Paste" "F.Mask") (net 1 "GND"))
    (pad "2" smd roundrect (at 0.4 0 90) (size 0.5 0.6) (layers "F.Cu" "F.Paste" "F.Mask") (net 2 "+3.3V")))
  (segment (start 159.8 138.9) (end 159.8 137.0) (width 0.2) (layer "F.Cu") (net 1))
)
"#;

    #[test]
    fn rotated_footprint_pad_1_is_above_the_centre() {
        let pcb = board(C7);
        let f = &pcb.footprints[0];
        assert_eq!(f.rot_deg, 90.0, "KiCad -90 (clockwise on screen) is +90 in PCBCraft");
        let centres = crate::pcb_geom::pads_world(&pcb, f);
        let (p1, p2) = (centres[0], centres[1]);
        assert!(p1.y < 139.4 - 0.3, "pad 1 above the centre (smaller y): {p1:?}");
        assert!(p2.y > 139.4 + 0.3, "pad 2 below the centre: {p2:?}");
        assert!((p1.x - 159.8).abs() < 1e-3 && (p2.x - 159.8).abs() < 1e-3);
        // The pad's file angle 90 includes the footprint's -90, so the pad's own turn is 90 - (-90) = 180.
        assert_eq!(pcb.def_of(f).unwrap().pads[0].rot_deg, 180.0);
        // The GND track ends on pad 1 and not on the +3.3V pad.
        let (pads, same, other, other_on_pad) = pad_track_overlaps(&pcb);
        assert_eq!((pads, same, other, other_on_pad), (2, 1, 0, 0));
    }
}
