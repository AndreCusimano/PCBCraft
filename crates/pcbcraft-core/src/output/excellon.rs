//! Excellon drill files. Plated holes go to one file per copper span of the stack (a drill pair):
//! the through holes stay in `<prefix>-PTH.drl` (Top-Bottom), a blind, buried or micro span gets
//! `<prefix>-<from>-<to>.drl` (e.g. `DemoBoard-Top-Mid1.drl`). Non-plated holes (footprint `npth`)
//! go to `<prefix>-NPTH.drl`. Back-drills get `<prefix>-backdrill-top.drl` (or `-bottom`; when one side
//! has several keep layers the keep layer is added to the name), whose tool is the back-drill diameter.
//! A file without holes is not written.
//!
//! Format choices: metric, absolute, drill mode, header `M48` ... `%`, tools `T<n>C<dia>`
//! numbered from T1 at the smallest diameter, per file. Coordinates carry an explicit decimal point with
//! 3 decimals (1 um; the board is in whole nanometres, so the rounding is the only loss), which makes
//! `METRIC,TZ` unambiguous. Origin bottom-left: y = board height - y. Routed slots (a pad whose `slot`
//! is longer than its hole) are `X..Y..G85X..Y..` with the tool of the hole's width. Span files carry
//! Gerber X2-style file attributes as `; #@!` comments; the through file has none, so a 2-layer board's
//! output is unchanged. Within a tool the holes follow a nearest-neighbour path; the first tool of a file
//! starts at the origin and each later tool starts where the previous one ended.
//! Mechanical holes (Place > Hole) are plated (PTH, in the file of the through span) or not (NPTH). A hole
//! drilled after assembly goes to its own file, `<prefix>-PTH-AfterAssembly.drl` or `<prefix>-NPTH-AfterAssembly.drl`.
//! A tool whose holes carry a tolerance gets a `; T<n> tolerance` comment line in the header.

use crate::model::{DrillPair, Footprint, Layer, OutFile, PadDef, Pcb, Stackup, Via};
use crate::units::Pt;
use std::collections::BTreeMap;

/// Copper span of a hole as indices into the copper layers from the top (0 = top): first, last.
pub type Span = (usize, usize);

/// One drilled hole in integer nanometres, origin bottom-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hole {
    pub plated: bool,
    pub dia: i64,
    pub x: i64,
    pub y: i64,
    pub span: Span,
    /// Other end of a routed slot (same frame as `x`, `y`); None for a round hole.
    pub end: Option<(i64, i64)>,
    /// Plus and minus tolerance of the finished size, nm (zeros = none).
    pub tol: [i64; 2],
    /// Drilled after assembly (its own file).
    pub after: bool,
}

/// A drilled position of one tool: the hole centre, or both ends of a routed slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shot {
    pub x: i64,
    pub y: i64,
    pub end: Option<(i64, i64)>,
}

impl Shot {
    /// Where the tool is after this shot.
    fn exit(&self) -> (i64, i64) {
        self.end.unwrap_or((self.x, self.y))
    }
}

/// A tool: its diameter (nm) and tolerance (nm, plus and minus). Holes of one diameter with different
/// tolerances are different tools.
pub type ToolKey = (i64, [i64; 2]);

/// Holes of a file grouped by tool, in ascending diameter.
pub type Tools = BTreeMap<ToolKey, Vec<Shot>>;

/// What a drill file drills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Plated holes of one copper span.
    Plated(Span),
    NonPlated,
    /// Mechanical holes drilled after assembly; `plated` picks PTH or NPTH.
    AfterAssembly {
        plated: bool,
    },
    /// Back-drill from the top (`from_top`) or bottom side, down to copper index `keep` (not included).
    BackDrill {
        from_top: bool,
        keep: usize,
    },
}

/// One drill file of the board, before it is rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillFile {
    pub name: String,
    pub role: Role,
    /// Layers the file covers, as text: "Top-Bottom", "Top-Mid1", "Mid1-Mid2".
    pub span_text: String,
    /// What the file says about itself in its header comment.
    pub desc: String,
    /// Extra header comment lines (X2-style attributes of the span).
    pub attrs: Vec<String>,
    pub tools: Tools,
}

/// Position of a footprint point (footprint nm, relative to its origin) on the board, in nm: the same
/// transform as `pcb::pads_world` (mirror x for the bottom side, turn by `rot_deg` clockwise on screen,
/// then move to `pos`), in f64 so no f32 rounding creeps in.
fn place_xy(f: &Footprint, x: f64, y: f64) -> (i64, i64) {
    let x = if f.bottom { -x } else { x };
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    let rx = x * c - y * s;
    let ry = x * s + y * c;
    ((f.pos[0].0 as f64 + rx).round() as i64, (f.pos[1].0 as f64 + ry).round() as i64)
}

fn place(f: &Footprint, p: Pt) -> (i64, i64) {
    place_xy(f, p[0].0 as f64, p[1].0 as f64)
}

/// The two ends of a pad's routed slot, board frame with y flipped (origin bottom-left), or None when
/// the pad is round. The slot runs along the pad's x axis turned by its hole turn, `slot` long overall, `hole` wide.
fn slot_ends(f: &Footprint, pad: &PadDef, board_h: i64) -> Option<[(i64, i64); 2]> {
    if pad.slot.0 <= pad.hole.0 {
        return None;
    }
    let half = (pad.slot.0 - pad.hole.0) as f64 / 2.0;
    let (s, c) = ((pad.rot_deg + pad.hole_rot_deg) as f64).to_radians().sin_cos();
    let (px, py) = (pad.pos[0].0 as f64, pad.pos[1].0 as f64);
    let a = place_xy(f, px - c * half, py - s * half);
    let b = place_xy(f, px + c * half, py + s * half);
    Some([(a.0, board_h - a.1), (b.0, board_h - b.1)])
}

/// Copper index of a layer, or None.
fn copper_index(cu: &[Layer], l: Layer) -> Option<usize> {
    cu.iter().position(|c| *c == l)
}

/// Copper layer at an index (Top when out of range).
fn layer_at(cu: &[Layer], i: usize) -> Layer {
    cu.get(i).copied().unwrap_or(Layer::Top)
}

/// Span of the through holes: all copper layers.
fn through(stack: &Stackup) -> Span {
    (0, stack.copper_layers().len().saturating_sub(1))
}

/// Span of a drill pair in copper indices, when both its layers are in the stack.
fn pair_span(cu: &[Layer], d: &DrillPair) -> Option<Span> {
    let (a, b) = (copper_index(cu, d.from)?, copper_index(cu, d.to)?);
    Some((a.min(b), a.max(b)))
}

/// Span of a via in copper indices. A span with an unknown layer is taken as through.
fn via_span(v: &Via, stack: &Stackup) -> Span {
    let cu = stack.copper_layers();
    let ls = v.layers(stack);
    match (ls.first().and_then(|l| copper_index(&cu, *l)), ls.last().and_then(|l| copper_index(&cu, *l))) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        _ => through(stack),
    }
}

/// Plated (PTH) or not (NPTH) for a file role.
pub fn role_plated(r: Role) -> bool {
    match r {
        Role::Plated(_) => true,
        Role::AfterAssembly { plated } => plated,
        Role::NonPlated | Role::BackDrill { .. } => false,
    }
}

/// The two ends of a mechanical slot (model frame, y down, as the pads' slots), board frame with y
/// flipped (origin bottom-left), or None for a round hole.
fn mech_slot_ends(h: &crate::model::BoardHole, board_h: i64) -> Option<[(i64, i64); 2]> {
    let crate::model::HoleShape::Slot { length, rot_deg } = h.shape else {
        return None;
    };
    let half = (length.0 - h.diameter.0).max(0) as f64 / 2.0;
    let (s, c) = (rot_deg as f64).to_radians().sin_cos();
    let (x, y) = (h.pos[0].0 as f64, h.pos[1].0 as f64);
    let a = ((x - c * half).round() as i64, board_h - (y - s * half).round() as i64);
    let b = ((x + c * half).round() as i64, board_h - (y + s * half).round() as i64);
    Some([a, b])
}

/// Every hole of the board: vias, plated pads of footprints, footprint non-plated holes, and the
/// mechanical holes.
pub fn holes(pcb: &Pcb) -> Vec<Hole> {
    // Y up around the board's far corner (its bottom edge is y = 0), as the Gerber files do.
    let board_h = pcb.board_max().1 .0;
    let stack = &pcb.stackup;
    let mut out = vec![];
    for v in pcb.vias.iter().filter(|v| v.hole.0 > 0) {
        out.push(Hole {
            plated: true,
            dia: v.hole.0,
            x: v.pos[0].0,
            y: board_h - v.pos[1].0,
            span: via_span(v, stack),
            end: None,
            tol: [0, 0],
            after: false,
        });
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in def.pads.iter().filter(|p| p.hole.0 > 0) {
            let (x, y, end) = match slot_ends(f, pad, board_h) {
                Some([a, b]) => (a.0, a.1, Some(b)),
                None => {
                    let (x, y) = place(f, pad.pos);
                    (x, board_h - y, None)
                }
            };
            out.push(Hole {
                plated: true,
                dia: pad.hole.0,
                x,
                y,
                span: through(stack),
                end,
                tol: [0, 0],
                after: false,
            });
        }
        for (c, d) in &def.npth {
            let (x, y) = place(f, *c);
            out.push(Hole {
                plated: false,
                dia: d.0,
                x,
                y: board_h - y,
                span: through(stack),
                end: None,
                tol: [0, 0],
                after: false,
            });
        }
    }
    // Mechanical holes (Place > Hole): plated ones are PTH through the whole board, the rest NPTH.
    for h in &pcb.holes {
        let (x, y, end) = match mech_slot_ends(h, board_h) {
            Some([a, b]) => (a.0, a.1, Some(b)),
            None => (h.pos[0].0, board_h - h.pos[1].0, None),
        };
        out.push(Hole {
            plated: h.fab.plated,
            dia: h.diameter.0,
            x,
            y,
            span: through(stack),
            end,
            tol: [h.fab.tol[0].0, h.fab.tol[1].0],
            after: h.fab.after_assembly,
        });
    }
    out
}

/// A back-drill: from one side, down to copper index `keep` (not included).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Back {
    from_top: bool,
    keep: usize,
    dia: i64,
    x: i64,
    y: i64,
}

/// Back-drills of the vias whose span they actually shorten (the keep layer lies inside the span).
fn backdrills(pcb: &Pcb) -> Vec<Back> {
    let board_h = pcb.board_max().1 .0;
    let cu = pcb.stackup.copper_layers();
    let mut out = vec![];
    for v in &pcb.vias {
        let Some(bd) = v.backdrill else { continue };
        let Some(keep) = copper_index(&cu, bd.keep_layer) else {
            continue;
        };
        let (a, b) = via_span(v, &pcb.stackup);
        let inside = if bd.from_top { a < keep && keep <= b } else { a <= keep && keep < b };
        if !inside || bd.dia.0 <= 0 {
            continue;
        }
        out.push(Back {
            from_top: bd.from_top,
            keep,
            dia: bd.dia.0,
            x: v.pos[0].0,
            y: board_h - v.pos[1].0,
        });
    }
    out
}

/// Short layer name for file names and span text: "Top", "Mid1", "Bottom", ...
pub fn short(l: Layer) -> String {
    match l {
        Layer::Top => "Top".into(),
        Layer::Bottom => "Bottom".into(),
        Layer::Mid(n) => format!("Mid{n}"),
        other => other.name().replace(' ', ""),
    }
}

fn span_text(cu: &[Layer], span: Span) -> String {
    format!("{}-{}", short(layer_at(cu, span.0)), short(layer_at(cu, span.1)))
}

/// The drill files of the board in write order: the plated files (in the order of the stack's drill
/// pairs, the through file first among the rest), then NPTH, then the back-drill files. `prefix`
/// names them. Files without holes are not returned.
pub fn plan(pcb: &Pcb, prefix: &str) -> Vec<DrillFile> {
    let stack = &pcb.stackup;
    let cu = stack.copper_layers();
    let n = cu.len();
    let whole = through(stack);
    let pairs = stack.drill_pairs_or_default();
    let all = holes(pcb);
    let mut files = vec![];

    // Plated spans: a span that is a drill pair comes in the pair's order; any other span comes last.
    let mut spans: Vec<Span> = all.iter().filter(|h| h.plated && !h.after).map(|h| h.span).collect();
    spans.sort();
    spans.dedup();
    let pair_pos = |s: Span| pairs.iter().position(|d| pair_span(&cu, d) == Some(s));
    spans.sort_by_key(|&s| (pair_pos(s).unwrap_or(usize::MAX), s != whole, s));
    for span in spans {
        let mut tools: Tools = BTreeMap::new();
        for h in all.iter().filter(|h| h.plated && !h.after && h.span == span) {
            tools.entry((h.dia, h.tol)).or_default().push(Shot { x: h.x, y: h.y, end: h.end });
        }
        let text = span_text(&cu, span);
        let (name, desc, attrs) = if span == whole {
            (format!("{prefix}-PTH.drl"), "plated holes".to_string(), vec![])
        } else {
            let mut attrs = vec![format!("; #@! TF.FileFunction,Plated,{},{},PTH", span.0 + 1, span.1 + 1)];
            if pairs.iter().any(|d| d.laser && pair_span(&cu, d) == Some(span)) {
                attrs.push("; laser-drilled microvias".into());
            }
            (format!("{prefix}-{}.drl", text), format!("plated holes {text}"), attrs)
        };
        files.push(DrillFile {
            name,
            role: Role::Plated(span),
            span_text: text,
            desc,
            attrs,
            tools,
        });
    }

    // Non-plated holes.
    let mut npth: Tools = BTreeMap::new();
    for h in all.iter().filter(|h| !h.plated && !h.after) {
        npth.entry((h.dia, h.tol)).or_default().push(Shot { x: h.x, y: h.y, end: h.end });
    }
    if !npth.is_empty() {
        files.push(DrillFile {
            name: format!("{prefix}-NPTH.drl"),
            role: Role::NonPlated,
            span_text: span_text(&cu, whole),
            desc: "non-plated holes".into(),
            attrs: vec![],
            tools: npth,
        });
    }

    // Holes drilled after assembly: one plated and one non-plated file, after the other holes.
    for plated in [true, false] {
        let mut tools: Tools = BTreeMap::new();
        for h in all.iter().filter(|h| h.after && h.plated == plated) {
            tools.entry((h.dia, h.tol)).or_default().push(Shot { x: h.x, y: h.y, end: h.end });
        }
        if tools.is_empty() {
            continue;
        }
        let kind = if plated { "PTH" } else { "NPTH" };
        files.push(DrillFile {
            name: format!("{prefix}-{kind}-AfterAssembly.drl"),
            role: Role::AfterAssembly { plated },
            span_text: span_text(&cu, whole),
            desc: format!("{} holes drilled after assembly", if plated { "plated" } else { "non-plated" }),
            attrs: vec![],
            tools,
        });
    }

    // Back-drills: one file per side, and per keep layer when a side has more than one.
    let backs = backdrills(pcb);
    for from_top in [true, false] {
        let side = if from_top { "top" } else { "bottom" };
        let mut keeps: Vec<usize> = backs.iter().filter(|b| b.from_top == from_top).map(|b| b.keep).collect();
        keeps.sort();
        keeps.dedup();
        for &keep in &keeps {
            let mut tools: Tools = BTreeMap::new();
            for b in backs.iter().filter(|b| b.from_top == from_top && b.keep == keep) {
                tools.entry((b.dia, [0, 0])).or_default().push(Shot { x: b.x, y: b.y, end: None });
            }
            let name = if keeps.len() == 1 {
                format!("{prefix}-backdrill-{side}.drl")
            } else {
                format!("{prefix}-backdrill-{side}-{}.drl", short(layer_at(&cu, keep)))
            };
            let outer = if from_top { 0 } else { n.saturating_sub(1) };
            let text = format!("{} to {}", short(layer_at(&cu, outer)), short(layer_at(&cu, keep)));
            let side_name = if from_top { "Top" } else { "Bottom" };
            let attrs = vec![format!("; #@! TF.FileFunction,Other,Backdrill,{side_name},{}", keep + 1)];
            files.push(DrillFile {
                name,
                role: Role::BackDrill { from_top, keep },
                span_text: text.clone(),
                desc: format!("back-drill {text}"),
                attrs,
                tools,
            });
        }
    }
    files
}

/// Units, decimals, zeros and merging of a drill file set. `Default` is the writer's standard: millimetres,
/// three decimals, trailing zeros omitted, plated and non-plated holes in separate files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrillStyle {
    /// Inches instead of millimetres.
    pub inch: bool,
    /// Decimal places of a coordinate and a tool diameter.
    pub decimals: u8,
    /// Trailing zeros omitted (TZ) in the header; the decimal point is always written.
    pub trailing_zeros: bool,
    /// Non-plated holes go into the plated file (one file per span, as the plated holes are).
    pub merge_npth: bool,
}

impl Default for DrillStyle {
    fn default() -> Self {
        DrillStyle {
            inch: false,
            decimals: 3,
            trailing_zeros: true,
            merge_npth: false,
        }
    }
}

/// Text of a nanometre length as `[-]d.ddd` in the style's unit and decimals (round half away from zero).
/// For millimetres with three decimals this is the micrometre value.
fn fmt_len(nm: i64, style: &DrillStyle) -> String {
    let unit_nm = if style.inch { 25_400_000.0 } else { 1_000_000.0 };
    let step = unit_nm / 10f64.powi(style.decimals as i32);
    let q = (nm.abs() as f64 / step).round() as i64;
    let scale = 10i64.pow(style.decimals as u32);
    let sign = if nm < 0 && q != 0 { "-" } else { "" };
    format!("{sign}{}.{:0w$}", q / scale, q % scale, w = style.decimals as usize)
}

/// Micrometre value of a nanometre length as `[-]d.ddd` (round half away from zero).
#[cfg(test)]
fn fmt_um(nm: i64) -> String {
    fmt_len(nm, &DrillStyle::default())
}

/// Nearest-neighbour order of `pts` starting from `from`. A slot is entered at its first end and
/// left at its second.
fn route(from: (i64, i64), mut pts: Vec<Shot>) -> Vec<Shot> {
    let mut out = Vec::with_capacity(pts.len());
    let mut cur = from;
    while !pts.is_empty() {
        let (best, _) = pts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let dx = (p.x - cur.0) as i128;
                let dy = (p.y - cur.1) as i128;
                (i, dx * dx + dy * dy)
            })
            .min_by_key(|&(_, d)| d)
            .expect("non-empty");
        let s = pts.swap_remove(best);
        cur = s.exit();
        out.push(s);
    }
    out
}

/// Text of one drill file.
fn render(f: &DrillFile, style: &DrillStyle) -> String {
    let mut s = String::new();
    let (unit, zeros) = (if style.inch { "inch" } else { "metric" }, if style.trailing_zeros { "TZ" } else { "LZ" });
    let units = if style.inch { "INCH" } else { "METRIC" };
    s.push_str("M48\n");
    s.push_str(&format!("; DRILL file {{PCBCraft {}}} {}, {unit}\n", env!("CARGO_PKG_VERSION"), f.desc));
    for a in &f.attrs {
        s.push_str(a);
        s.push('\n');
    }
    s.push_str(&format!("; FORMAT={{-:-/ absolute / {unit} / decimal}}\n"));
    s.push_str(&format!("{units},{zeros}\n"));
    for (i, (d, tol)) in f.tools.keys().enumerate() {
        s.push_str(&format!("T{}C{}\n", i + 1, fmt_len(*d, style)));
        if *tol != [0, 0] {
            s.push_str(&format!("; T{} tolerance +{} -{}\n", i + 1, fmt_len(tol[0], style), fmt_len(tol[1], style)));
        }
    }
    s.push_str("%\nG90\nG05\n");
    let mut cur = (0, 0);
    for (i, shots) in f.tools.values().enumerate() {
        s.push_str(&format!("T{}\n", i + 1));
        let path = route(cur, shots.clone());
        for sh in &path {
            match sh.end {
                None => s.push_str(&format!("X{}Y{}\n", fmt_len(sh.x, style), fmt_len(sh.y, style))),
                Some((x2, y2)) => s.push_str(&format!(
                    "X{}Y{}G85X{}Y{}\n",
                    fmt_len(sh.x, style),
                    fmt_len(sh.y, style),
                    fmt_len(x2, style),
                    fmt_len(y2, style)
                )),
            }
        }
        cur = path.last().map(Shot::exit).unwrap_or(cur);
    }
    s.push_str("M30\n");
    s
}

/// The drill files of a board, named with `prefix`; each only when it has holes.
pub fn write(pcb: &Pcb, prefix: &str) -> Result<Vec<OutFile>, String> {
    write_with(pcb, prefix, &DrillStyle::default())
}

/// As `write`, with the units, decimals, zeros and file split of `style`.
pub fn write_with(pcb: &Pcb, prefix: &str, style: &DrillStyle) -> Result<Vec<OutFile>, String> {
    let mut files = plan(pcb, prefix);
    if style.merge_npth {
        // The non-plated holes join the first plated file (their tools keep their diameters).
        if let Some(npth) = files.iter().position(|f| f.role == Role::NonPlated) {
            if let Some(pth) = files.iter().position(|f| matches!(f.role, Role::Plated(_))) {
                let moved = files.remove(npth);
                let pth = if pth > npth { pth - 1 } else { pth };
                for (d, shots) in moved.tools {
                    files[pth].tools.entry(d).or_default().extend(shots);
                }
                files[pth].desc = format!("{} and non-plated holes", files[pth].desc);
            }
        }
    }
    Ok(files
        .iter()
        .map(|f| OutFile {
            name: f.name.clone(),
            bytes: render(f, style).into_bytes(),
        })
        .collect())
}

/// Drill table for reports: (diameter in mm, number of holes, plated), one row per tool of each file,
/// in file order (plated files, then non-plated, then back-drills, which count as not plated).
/// Same order as the tool numbers in the files.
pub fn drill_table(pcb: &Pcb) -> Vec<(f64, usize, bool)> {
    let mut rows = vec![];
    for f in plan(pcb, "") {
        let plated = role_plated(f.role);
        for ((d, _), shots) in &f.tools {
            rows.push((*d as f64 / crate::units::NM_PER_MM, shots.len(), plated));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, BackDrill, FootprintDef, PadShape};
    use crate::pcb_geom::pads_world;
    use crate::units::Nm;

    fn text_of(files: &[OutFile], name: &str) -> String {
        let f = files.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    fn hole(plated: bool, dia: i64, x: i64, y: i64) -> Hole {
        Hole {
            plated,
            dia,
            x,
            y,
            span: (0, 1),
            end: None,
            tol: [0, 0],
            after: false,
        }
    }

    /// A 4-layer board with a through via, a Top-Mid1 laser microvia and a buried Mid1-Mid2 via.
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
        Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(20.0),
            stackup: stack,
            vias: vec![
                via(5.0, Layer::Top, Layer::Bottom, 0.3),
                via(15.0, Layer::Top, Layer::Mid(1), 0.1),
                via(25.0, Layer::Mid(1), Layer::Mid(2), 0.2),
            ],
            ..Pcb::default()
        }
    }

    #[test]
    fn mechanical_holes_go_to_the_non_plated_file() {
        let pcb = Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(20.0),
            holes: vec![crate::model::BoardHole {
                shape: crate::model::HoleShape::Round,
                fab: crate::model::HoleFab::default(),
                net: crate::model::NetId::NONE,
                locked: false,
                pos: [Nm::from_mm(10.0), Nm::from_mm(5.0)],
                diameter: Nm::from_mm(3.2),
            }],
            ..Pcb::default()
        };
        let files = write(&pcb, "DemoBoard").unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["DemoBoard-NPTH.drl"], "a board with only a mechanical hole has one file, NPTH");
        let npth = text_of(&files, "DemoBoard-NPTH.drl");
        assert!(npth.contains("C3.200\n"), "the 3.2 mm tool: {npth}");
        // Y is flipped on the 20 mm high board: 20 - 5 = 15.
        assert!(npth.contains("X10.000Y15.000\n"), "{npth}");
    }

    #[test]
    fn demo_drill_counts() {
        let pcb = demo_pcb();
        let rows = drill_table(&pcb);
        // Via 0.4; DIP-8 pads 0.8 (x8); HDR-1x4 pads 1.0 (x4); two KEY-SWITCH pads 1.5 on each of 4 switches;
        // two HOLE-3.2 pads; NPTH 4.0 on each key switch.
        let want = [(0.4, 1, true), (0.8, 8, true), (1.0, 4, true), (1.5, 8, true), (3.2, 2, true), (4.0, 4, false)];
        assert_eq!(rows.len(), want.len(), "{rows:?}");
        for (got, w) in rows.iter().zip(want) {
            assert!((got.0 - w.0).abs() < 1e-9 && got.1 == w.1 && got.2 == w.2, "got {got:?}, want {w:?}");
        }
    }

    #[test]
    fn demo_writes_two_files_with_the_via_at_the_right_place() {
        let files = write(&demo_pcb(), "DemoBoard").unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["DemoBoard-PTH.drl", "DemoBoard-NPTH.drl"]);
        let pth = text_of(&files, "DemoBoard-PTH.drl");
        // Via at (46, 8) on a 64 mm high board: y is flipped.
        assert!(pth.contains("X46.000Y56.000\n"), "{pth}");
        // A 2-layer through board keeps its header: no span attributes.
        assert!(!pth.contains("#@!"), "{pth}");
    }

    #[test]
    fn file_starts_with_m48_and_ends_with_m30() {
        for f in write(&demo_pcb(), "DemoBoard").unwrap() {
            let s = String::from_utf8(f.bytes).unwrap();
            assert!(s.starts_with("M48\n"), "{}", f.name);
            assert!(s.ends_with("M30\n"), "{}", f.name);
            assert!(s.contains("METRIC,TZ\n") && s.contains("\n%\nG90\nG05\n"), "{}", f.name);
        }
    }

    #[test]
    fn tool_table_is_sorted_and_numbered_from_one() {
        let files = write(&demo_pcb(), "DemoBoard").unwrap();
        let pth = text_of(&files, "DemoBoard-PTH.drl");
        let tools: Vec<&str> = pth.lines().filter(|l| l.starts_with('T') && l.contains('C')).collect();
        assert_eq!(tools, ["T1C0.400", "T2C0.800", "T3C1.000", "T4C1.500", "T5C3.200"]);
        // Every T-line in the body refers to a tool of the table.
        assert!(pth.lines().any(|l| l == "T1") && pth.lines().any(|l| l == "T5"));
    }

    #[test]
    fn npth_file_for_key_switch() {
        let files = write(&demo_pcb(), "DemoBoard").unwrap();
        let npth = text_of(&files, "DemoBoard-NPTH.drl");
        assert!(npth.contains("T1C4.000\n"), "{npth}");
        // SW1 at (14, 14) and SW2 at (66, 14) on a 64 mm board.
        assert!(npth.contains("X14.000Y50.000\n"));
        assert!(npth.contains("X66.000Y50.000\n"));
        assert_eq!(npth.matches("\nX").count(), 4);
    }

    #[test]
    fn rotated_footprint_hole_position() {
        // HDR-1x4 J1 at (40, 48), turned a quarter: pad 1 sits at (0, -3.81) -> (3.81, 0) -> (43.81, 48),
        // flipped to y = 64 - 48 = 16.
        let all = holes(&demo_pcb());
        assert!(all.contains(&hole(true, 1_000_000, 43_810_000, 16_000_000)));
        let files = write(&demo_pcb(), "DemoBoard").unwrap();
        assert!(text_of(&files, "DemoBoard-PTH.drl").contains("X43.810Y16.000\n"));
    }

    #[test]
    fn placement_matches_pads_world_for_every_turn_and_side() {
        let base = demo_pcb();
        for f in &base.footprints {
            for rot in [0.0_f32, 90.0, 180.0, 270.0, 30.0] {
                for bottom in [false, true] {
                    let mut fp = f.clone();
                    fp.rot_deg = rot;
                    fp.bottom = bottom;
                    let mut pcb = base.clone();
                    pcb.footprints = vec![fp.clone()];
                    let want = pads_world(&pcb, &fp);
                    let def = pcb.def_of(&fp).unwrap();
                    assert_eq!(want.len(), def.pads.len());
                    for (pad, w) in def.pads.iter().zip(want) {
                        // `place` is in board nm with y down, like `pads_world`; only the file flips y.
                        let (x, y) = place(&fp, pad.pos);
                        let (x, y) = (x as f64 / 1e6, y as f64 / 1e6);
                        assert!(
                            (x - w.x as f64).abs() < 1e-3 && (y - w.y as f64).abs() < 1e-3,
                            "{} rot {rot} bottom {bottom}",
                            f.designator
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn empty_board_writes_nothing() {
        let mut pcb = Pcb::default();
        pcb.vias.clear();
        assert!(write(&pcb, "Empty").unwrap().is_empty());
        assert!(drill_table(&pcb).is_empty());
    }

    #[test]
    fn four_layer_board_has_one_file_per_drill_pair() {
        let files = write(&four_layer(), "Board4").unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Board4-PTH.drl", "Board4-Top-Mid1.drl", "Board4-Mid1-Mid2.drl"]);
        let pth = text_of(&files, "Board4-PTH.drl");
        assert!(pth.contains("X5.000Y10.000\n") && !pth.contains("X15.000"), "{pth}");
        let micro = text_of(&files, "Board4-Top-Mid1.drl");
        assert!(
            micro.contains("X15.000Y10.000\n") && micro.contains("; #@! TF.FileFunction,Plated,1,2,PTH"),
            "{micro}"
        );
        assert!(micro.contains("laser-drilled"), "{micro}");
        assert!(micro.contains("T1C0.100\n"), "{micro}");
        let buried = text_of(&files, "Board4-Mid1-Mid2.drl");
        assert!(
            buried.contains("X25.000Y10.000\n") && buried.contains("TF.FileFunction,Plated,2,3,PTH"),
            "{buried}"
        );
        assert!(buried.contains("T1C0.200\n") && !buried.contains("C0.100"), "{buried}");
    }

    #[test]
    fn backdrill_file_has_the_backdrill_diameter() {
        let mut pcb = four_layer();
        // The through via at x = 5 is back-drilled from the top down to Mid2 (keep Mid2).
        pcb.vias[0].backdrill = Some(BackDrill {
            from_top: true,
            keep_layer: Layer::Mid(2),
            dia: Nm::from_mm(0.6),
        });
        let files = write(&pcb, "Board4").unwrap();
        let bd = text_of(&files, "Board4-backdrill-top.drl");
        assert!(bd.contains("T1C0.600\n") && bd.contains("X5.000Y10.000\n"), "{bd}");
        assert!(bd.contains("TF.FileFunction,Other,Backdrill,Top,3"), "{bd}");
        // The through hole itself is still drilled in the plated file.
        assert!(text_of(&files, "Board4-PTH.drl").contains("X5.000Y10.000\n"));
    }

    #[test]
    fn backdrill_keep_outside_the_span_is_ignored() {
        let mut pcb = four_layer();
        // The micro via spans Top-Mid1; a back-drill keeping Mid2 would remove nothing.
        pcb.vias[1].backdrill = Some(BackDrill {
            from_top: true,
            keep_layer: Layer::Mid(2),
            dia: Nm::from_mm(0.5),
        });
        let files = write(&pcb, "Board4").unwrap();
        assert!(files.iter().all(|f| !f.name.contains("backdrill")));
    }

    #[test]
    fn routed_pad_slot_is_g85_between_its_ends() {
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
        pcb.footprints.push(Footprint {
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
        let files = write(&pcb, "Slot").unwrap();
        let pth = text_of(&files, "Slot-PTH.drl");
        // Slot 3 mm overall, 1 mm wide: ends 1 mm either side of the centre (10, 5), so y flipped to 10 - 5 = 5.
        assert!(pth.contains("X9.000Y5.000G85X11.000Y5.000\n"), "{pth}");
    }

    #[test]
    fn turned_slot_runs_along_its_hole_turn() {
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
            hole_rot_deg: 90.0,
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
        pcb.footprints.push(Footprint {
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
        let files = write(&pcb, "TurnedSlot").unwrap();
        let pth = text_of(&files, "TurnedSlot-PTH.drl");
        // Turned 90 degrees the slot runs up and down: ends at y 4 and 6 in the file (y flipped about 10).
        assert!(pth.contains("X10.000Y6.000G85X10.000Y4.000\n"), "{pth}");
    }

    #[test]
    fn micrometre_formatting() {
        assert_eq!(fmt_um(46_000_000), "46.000");
        assert_eq!(fmt_um(800_000), "0.800");
        assert_eq!(fmt_um(-1_500_000), "-1.500");
        assert_eq!(fmt_um(-500), "-0.001");
        assert_eq!(
            fmt_len(
                25_400_000,
                &DrillStyle {
                    inch: true,
                    decimals: 4,
                    trailing_zeros: true,
                    merge_npth: false
                }
            ),
            "1.0000"
        );
        assert_eq!(
            fmt_len(
                800_000,
                &DrillStyle {
                    inch: true,
                    decimals: 4,
                    trailing_zeros: true,
                    merge_npth: false
                }
            ),
            "0.0315"
        );
        assert_eq!(fmt_um(0), "0.000");
    }

    #[test]
    fn nearest_neighbour_order() {
        let pts = |v: &[(i64, i64)]| v.iter().map(|&(x, y)| Shot { x, y, end: None }).collect::<Vec<_>>();
        let path = route((0, 0), pts(&[(10, 0), (1, 0), (5, 0)]));
        assert_eq!(path.iter().map(|s| (s.x, s.y)).collect::<Vec<_>>(), vec![(1, 0), (5, 0), (10, 0)]);
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;
    use crate::model::demo_pcb;

    fn text(files: &[OutFile], name: &str) -> String {
        let f = files.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    #[test]
    fn inches_change_the_header_and_the_numbers() {
        let style = DrillStyle {
            inch: true,
            decimals: 4,
            ..Default::default()
        };
        let files = write_with(&demo_pcb(), "DemoBoard", &style).unwrap();
        let pth = text(&files, "DemoBoard-PTH.drl");
        assert!(pth.contains("INCH,TZ\n") && !pth.contains("METRIC"), "{pth}");
        // The via at (46, 8) on the 64 mm board: 1.8110 and 2.2047 inch with four decimals.
        assert!(pth.contains("X1.8110Y2.2047\n"), "{pth}");
        assert!(pth.contains("; FORMAT={-:-/ absolute / inch / decimal}"));
    }

    #[test]
    fn leading_zeros_and_decimals_are_written_as_asked() {
        let style = DrillStyle {
            decimals: 4,
            trailing_zeros: false,
            ..Default::default()
        };
        let files = write_with(&demo_pcb(), "DemoBoard", &style).unwrap();
        let pth = text(&files, "DemoBoard-PTH.drl");
        assert!(pth.contains("METRIC,LZ\n"), "{pth}");
        assert!(pth.contains("X46.0000Y56.0000\n"), "{pth}");
    }

    #[test]
    fn merged_files_hold_the_non_plated_tools_too() {
        let split = write_with(&demo_pcb(), "DemoBoard", &DrillStyle::default()).unwrap();
        assert_eq!(split.len(), 2);
        let merged = write_with(
            &demo_pcb(),
            "DemoBoard",
            &DrillStyle {
                merge_npth: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(merged.len(), 1, "one file for plated and non-plated holes");
        let all = text(&merged, "DemoBoard-PTH.drl");
        assert!(all.contains("C4.000\n"), "the 4.0 mm non-plated tool is in the plated file: {all}");
        assert!(all.contains("C0.400\n"), "and so is the plated via tool");
    }

    #[test]
    fn decimal_places_round_like_the_micrometre_default() {
        assert_eq!(fmt_len(46_000_000, &DrillStyle::default()), "46.000");
        assert_eq!(
            fmt_len(
                1_234_567,
                &DrillStyle {
                    decimals: 2,
                    ..Default::default()
                }
            ),
            "1.23"
        );
        assert_eq!(
            fmt_len(
                -1_500_000,
                &DrillStyle {
                    inch: true,
                    decimals: 3,
                    ..Default::default()
                }
            ),
            "-0.059"
        );
    }
}

#[cfg(test)]
mod mechanical_hole_tests {
    use super::*;
    use crate::model::{BoardHole, HoleFab, HoleShape};
    use crate::units::Nm;

    /// A 40 x 30 mm board with the given mechanical holes.
    fn board(holes: Vec<BoardHole>) -> Pcb {
        Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(30.0),
            holes,
            ..Pcb::default()
        }
    }

    /// A round mechanical hole of `dia` mm at (x, y) mm (model frame).
    fn round(x: f64, y: f64, dia: f64, fab: HoleFab) -> BoardHole {
        BoardHole {
            shape: HoleShape::Round,
            fab,
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            diameter: Nm::from_mm(dia),
        }
    }

    fn text_of(files: &[OutFile], name: &str) -> Option<String> {
        files.iter().find(|f| f.name == name).map(|f| String::from_utf8(f.bytes.clone()).unwrap())
    }

    #[test]
    fn plated_mechanical_hole_goes_to_the_pth_file() {
        let pcb = board(vec![round(
            10.0,
            10.0,
            3.2,
            HoleFab {
                plated: true,
                ..Default::default()
            },
        )]);
        let files = write(&pcb, "B").unwrap();
        let pth = text_of(&files, "B-PTH.drl").expect("a PTH file");
        assert!(pth.contains("X10.000Y20.000\n"), "{pth}");
        assert!(text_of(&files, "B-NPTH.drl").is_none(), "no NPTH file for a plated hole");
    }

    #[test]
    fn non_plated_slot_is_a_routed_slot_with_its_tolerance() {
        let mut h = round(
            10.0,
            10.0,
            2.0,
            HoleFab {
                tol: [Nm::from_mm(0.1), Nm::from_mm(0.05)],
                ..Default::default()
            },
        );
        h.shape = HoleShape::Slot {
            length: Nm::from_mm(6.0),
            rot_deg: 0.0,
        };
        let files = write(&board(vec![h]), "B").unwrap();
        let npth = text_of(&files, "B-NPTH.drl").expect("an NPTH file");
        // Centre line from x 8 to x 12, board y 20 (y flipped).
        assert!(npth.contains("X8.000Y20.000G85X12.000Y20.000\n"), "{npth}");
        assert!(npth.contains("; T1 tolerance +0.100 -0.050\n"), "{npth}");
    }

    #[test]
    fn hole_drilled_after_assembly_has_its_own_file() {
        let pcb = board(vec![
            round(
                5.0,
                5.0,
                3.0,
                HoleFab {
                    plated: true,
                    after_assembly: true,
                    ..Default::default()
                },
            ),
            round(
                8.0,
                5.0,
                2.5,
                HoleFab {
                    after_assembly: true,
                    ..Default::default()
                },
            ),
        ]);
        let files = write(&pcb, "B").unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["B-PTH-AfterAssembly.drl", "B-NPTH-AfterAssembly.drl"]);
        let pth = text_of(&files, "B-PTH-AfterAssembly.drl").unwrap();
        assert!(pth.contains(" plated holes drilled after assembly, metric\n"), "{pth}");
        assert!(pth.contains("X5.000Y25.000"), "{pth}");
    }

    #[test]
    fn after_assembly_holes_are_not_in_the_normal_files() {
        let pcb = board(vec![round(
            5.0,
            5.0,
            3.0,
            HoleFab {
                plated: true,
                after_assembly: true,
                ..Default::default()
            },
        )]);
        let plan_names: Vec<String> = plan(&pcb, "B").into_iter().map(|f| f.name).collect();
        assert!(!plan_names.iter().any(|n| n == "B-PTH.drl" || n == "B-NPTH.drl"), "{plan_names:?}");
    }

    #[test]
    fn drill_table_marks_plating_of_after_assembly_files() {
        let pcb = board(vec![round(
            5.0,
            5.0,
            3.0,
            HoleFab {
                plated: true,
                after_assembly: true,
                ..Default::default()
            },
        )]);
        assert_eq!(drill_table(&pcb), vec![(3.0, 1, true)]);
    }
}
