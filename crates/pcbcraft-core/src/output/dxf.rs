//! DXF writer: ASCII DXF in the AutoCAD 2000 format (`AC1015`).
//!
//! Format choice: AC1015 rather than R12. LWPOLYLINE (constant width, bulge arcs) and HATCH (solid
//! fill with holes) carry outlines, tracks and copper directly; R12 has only POLYLINE and four-corner
//! SOLID entities. The file has HEADER, TABLES (LTYPE, LAYER, STYLE, BLOCK_RECORD), BLOCKS (the two
//! standard spaces, empty) and ENTITIES. No OBJECTS section, no blocks or inserts.
//!
//! Units and axes: `$INSUNITS` 4 (millimetres), numbers written with 6 decimals, exact to 1 nm. Y is
//! flipped as in the Gerber writer (`y = board height - y`, origin bottom-left), so a DXF and the
//! Gerber files of a board line up. A mirror reverses arcs, so every bulge is negated.
//!
//! Layers: one DXF layer per board layer, named `Layer::name()` (e.g. "Top Layer", "Mid-Layer 1"),
//! plus "Board Outline" (always written) and "Drill" (holes). `OutputKind::Dxf { layers }`: an empty
//! list writes the copper layers and the holes; otherwise the named layers, the outline always, and
//! "Drill" when named. Keep-outs go with their layer ("Keep-Out Layer" when they cover every layer).
//!
//! Entities: outline as a closed LWPOLYLINE (rounded corners as bulge arcs); tracks, board arcs and
//! lines as LWPOLYLINE with constant width; copper (pads, vias, fills, regions, pours) as solid HATCH
//! with holes as extra loops; drill holes as CIRCLE (slots and odd holes as closed polylines);
//! keep-outs as closed LWPOLYLINE; texts as TEXT; dimensions as LINE + TEXT.
//! Not written: rich text, dimension styles, component bodies, rooms, test points.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::board::{geom2d, padgeom};
use crate::model::{Footprint, Layer, Pcb};
use crate::units::{Nm, Pt};

/// DXF layer of the board outline. Always written.
pub const OUTLINE_LAYER: &str = "Board Outline";
/// DXF layer of the drill holes.
pub const DRILL_LAYER: &str = "Drill";

/// Owner handles of the model space and paper space block records (fixed; the counter starts above).
const MODEL_OWNER: &str = "1F";
const PAPER_OWNER: &str = "1E";
const FIRST_HANDLE: u64 = 0x40;

/// Copper layers of the stack; Top and Bottom when the stack has none.
pub fn copper_layers(pcb: &Pcb) -> Vec<Layer> {
    let cu = pcb.stackup.copper_layers();
    if cu.is_empty() {
        vec![Layer::Top, Layer::Bottom]
    } else {
        cu
    }
}

/// The DXF layer names an export writes. Empty = copper plus holes.
pub fn selection(pcb: &Pcb, names: &[String]) -> Result<BTreeSet<String>, String> {
    let mut set = BTreeSet::new();
    if names.is_empty() {
        set.extend(copper_layers(pcb).iter().map(|l| l.name()));
        set.insert(DRILL_LAYER.into());
        return Ok(set);
    }
    for n in names {
        if n.trim().eq_ignore_ascii_case(DRILL_LAYER) {
            set.insert(DRILL_LAYER.into());
        } else {
            let l = Layer::from_name(n).ok_or_else(|| format!("no layer called '{n}'"))?;
            set.insert(l.name());
        }
    }
    Ok(set)
}

/// ACI colour of a board layer.
fn colour(l: Layer) -> i32 {
    match l {
        Layer::Top => 1,
        Layer::Bottom => 5,
        Layer::Mid(n) => 30 + ((n as i32 - 1).max(0) * 10) % 200,
        Layer::TopOverlay => 2,
        Layer::BottomOverlay => 6,
        Layer::TopPaste | Layer::BottomPaste => 8,
        Layer::TopSolder | Layer::BottomSolder => 3,
        Layer::Mechanical(n) => 10 + n as i32,
        Layer::KeepOut => 9,
        Layer::CourtyardTop => 25,
        Layer::CourtyardBottom => 26,
        Layer::AssemblyTop => 40,
        Layer::AssemblyBottom => 41,
        Layer::RouteToolPath => 14,
        Layer::BoardCutout => 4,
        Layer::DrillGuide | Layer::DrillDrawing => 8,
        Layer::MultiLayer => 7,
        Layer::Rooms => 1,
    }
}

/// A vertex in DXF space (nanometres, y already flipped) with the bulge of the segment that starts there.
#[derive(Clone, Copy, Debug)]
struct Dv {
    x: i64,
    y: i64,
    bulge: f64,
}

/// Formats nanometres as millimetres with 6 decimals, exactly (no float rounding).
pub fn fmt_mm(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs();
    format!("{sign}{}.{:06}", a / 1_000_000, a % 1_000_000)
}

/// One group code and value, right-aligned code as AutoCAD writes it.
fn g(s: &mut String, code: u16, v: impl std::fmt::Display) {
    let _ = writeln!(s, "{code:>3}\n{v}");
}

/// Next handle from a counter.
fn next_handle(c: &mut u64) -> String {
    *c += 1;
    format!("{:X}", *c)
}

/// Point of a circle (board space) at `deg` degrees counter-clockwise from +x.
fn on_circle(c: Pt, r: Nm, deg: f64) -> Pt {
    let a = deg.to_radians();
    [
        Nm(c[0].0 + (r.0 as f64 * a.cos()).round() as i64),
        Nm(c[1].0 + (r.0 as f64 * a.sin()).round() as i64),
    ]
}

/// Bulge of an arc turning `sweep_deg` (counter-clockwise positive): tan(sweep / 4).
fn bulge_of(sweep_deg: f64) -> f64 {
    (sweep_deg.to_radians() / 4.0).tan()
}

/// Outline of a rectangle with corner radius `r` (board space, counter-clockwise): each 90 degree
/// corner is a bulge of tan(pi/8). The radius is clamped to half the smaller side.
pub fn rounded_rect_path(w: Nm, h: Nm, r: Nm) -> Vec<(Pt, f64)> {
    let r = Nm(r.0.clamp(0, w.0.min(h.0) / 2));
    let zero = Nm(0);
    if r.0 <= 0 {
        return vec![([zero, zero], 0.0), ([w, zero], 0.0), ([w, h], 0.0), ([zero, h], 0.0)];
    }
    let t = (std::f64::consts::PI / 8.0).tan();
    vec![
        ([r, zero], 0.0),
        ([w - r, zero], t),
        ([w, r], 0.0),
        ([w, h - r], t),
        ([w - r, h], 0.0),
        ([r, h], t),
        ([zero, h - r], 0.0),
        ([zero, r], t),
    ]
}

struct Writer<'a> {
    pcb: &'a Pcb,
    sel: BTreeSet<String>,
    /// Board height: DXF y = height - board y.
    height: i64,
    body: String,
    handle: u64,
    /// Used DXF layers and their colours.
    layers: BTreeMap<String, i32>,
    min: [i64; 2],
    max: [i64; 2],
}

impl<'a> Writer<'a> {
    fn new(pcb: &'a Pcb, sel: BTreeSet<String>) -> Self {
        Writer {
            pcb,
            sel,
            height: pcb.board_max().1 .0,
            body: String::new(),
            handle: FIRST_HANDLE,
            layers: BTreeMap::new(),
            min: [i64::MAX; 2],
            max: [i64::MIN; 2],
        }
    }

    /// Whether the board layer is selected.
    fn on(&self, l: Layer) -> bool {
        self.sel.contains(&l.name())
    }

    /// Registers a board layer for the LAYER table and returns its DXF name.
    fn layer(&mut self, l: Layer) -> String {
        let n = l.name();
        self.layers.entry(n.clone()).or_insert(colour(l));
        n
    }

    /// Registers a layer that is not a board layer (outline, drill) and returns its name.
    fn named(&mut self, name: &str, c: i32) -> String {
        self.layers.entry(name.to_string()).or_insert(c);
        name.to_string()
    }

    /// Maps a board point to DXF space and grows the extents. `bulge` is the board-space bulge;
    /// the mirror in y negates it.
    fn map(&mut self, p: Pt, bulge: f64) -> Dv {
        let (x, y) = (p[0].0, self.height - p[1].0);
        self.min = [self.min[0].min(x), self.min[1].min(y)];
        self.max = [self.max[0].max(x), self.max[1].max(y)];
        Dv { x, y, bulge: -bulge }
    }

    /// Writes the common entity header.
    fn entity(&mut self, kind: &str, layer: &str, subclass: &str, owner: &str) {
        g(&mut self.body, 0, kind);
        let h = next_handle(&mut self.handle);
        g(&mut self.body, 5, h);
        g(&mut self.body, 330, owner);
        g(&mut self.body, 100, "AcDbEntity");
        g(&mut self.body, 8, layer);
        g(&mut self.body, 100, subclass);
    }

    fn polyline(&mut self, layer: &str, verts: &[Dv], closed: bool, width: i64) {
        if verts.len() < 2 {
            return;
        }
        self.entity("LWPOLYLINE", layer, "AcDbPolyline", MODEL_OWNER);
        g(&mut self.body, 90, verts.len());
        g(&mut self.body, 70, u8::from(closed));
        if width > 0 {
            g(&mut self.body, 43, fmt_mm(width));
        }
        for v in verts {
            g(&mut self.body, 10, fmt_mm(v.x));
            g(&mut self.body, 20, fmt_mm(v.y));
            if v.bulge != 0.0 {
                g(&mut self.body, 42, format!("{:.9}", v.bulge));
            }
        }
    }

    /// A solid hatch of one polygon: `loops[0]` is the outer ring, the rest are holes.
    fn solid(&mut self, layer: &str, loops: &[Vec<Dv>]) {
        if loops.first().is_none_or(|l| l.len() < 2) {
            return;
        }
        self.entity("HATCH", layer, "AcDbHatch", MODEL_OWNER);
        g(&mut self.body, 10, 0);
        g(&mut self.body, 20, 0);
        g(&mut self.body, 30, 0);
        g(&mut self.body, 210, 0);
        g(&mut self.body, 220, 0);
        g(&mut self.body, 230, 1);
        g(&mut self.body, 2, "SOLID");
        g(&mut self.body, 70, 1);
        g(&mut self.body, 71, 0);
        g(&mut self.body, 91, loops.len());
        for (i, ring) in loops.iter().enumerate() {
            // Polyline boundary; flag 3 = external + polyline for the outer ring, 2 for holes.
            g(&mut self.body, 92, if i == 0 { 3 } else { 2 });
            g(&mut self.body, 72, 1);
            g(&mut self.body, 73, 1);
            g(&mut self.body, 93, ring.len());
            for v in ring {
                g(&mut self.body, 10, fmt_mm(v.x));
                g(&mut self.body, 20, fmt_mm(v.y));
                g(&mut self.body, 42, format!("{:.9}", v.bulge));
            }
        }
        g(&mut self.body, 75, 0);
        g(&mut self.body, 76, 1);
        g(&mut self.body, 52, 0);
        g(&mut self.body, 41, 1);
        g(&mut self.body, 77, 0);
        g(&mut self.body, 78, 0);
        g(&mut self.body, 98, 0);
    }

    fn circle(&mut self, layer: &str, c: Pt, r: Nm) {
        self.entity("CIRCLE", layer, "AcDbCircle", MODEL_OWNER);
        let d = self.map(c, 0.0);
        g(&mut self.body, 10, fmt_mm(d.x));
        g(&mut self.body, 20, fmt_mm(d.y));
        g(&mut self.body, 30, 0);
        g(&mut self.body, 40, fmt_mm(r.0));
    }

    fn line(&mut self, layer: &str, a: Pt, b: Pt) {
        self.entity("LINE", layer, "AcDbLine", MODEL_OWNER);
        let (p, q) = (self.map(a, 0.0), self.map(b, 0.0));
        g(&mut self.body, 10, fmt_mm(p.x));
        g(&mut self.body, 20, fmt_mm(p.y));
        g(&mut self.body, 30, 0);
        g(&mut self.body, 11, fmt_mm(q.x));
        g(&mut self.body, 21, fmt_mm(q.y));
        g(&mut self.body, 31, 0);
    }

    fn text(&mut self, layer: &str, pos: Pt, height: Nm, text: &str, rot_deg: f64) {
        self.entity("TEXT", layer, "AcDbText", MODEL_OWNER);
        let p = self.map(pos, 0.0);
        g(&mut self.body, 10, fmt_mm(p.x));
        g(&mut self.body, 20, fmt_mm(p.y));
        g(&mut self.body, 30, 0);
        g(&mut self.body, 40, fmt_mm(height.0));
        g(&mut self.body, 1, text.replace(['\r', '\n'], " "));
        // Board angles run counter-clockwise; the mirror in y turns them the other way.
        g(&mut self.body, 50, format!("{:.6}", -rot_deg));
    }

    /// Board-space ring (no bulges) to DXF vertices.
    fn ring(&mut self, pts: &[Pt]) -> Vec<Dv> {
        pts.iter().map(|p| self.map(*p, 0.0)).collect()
    }

    /// Board path (points with the bulge that starts at each) to DXF vertices.
    fn path(&mut self, pts: &[(Pt, f64)]) -> Vec<Dv> {
        pts.iter().map(|(p, b)| self.map(*p, *b)).collect()
    }

    /// A hole: a circle on the Drill layer.
    fn hole_circle(&mut self, c: Pt, r: Nm) {
        let layer = self.named(DRILL_LAYER, 8);
        self.circle(&layer, c, r);
    }

    /// A hole outline (slot or odd shape) as a closed polyline on the Drill layer.
    fn hole_poly(&mut self, pts: &[Pt]) {
        let layer = self.named(DRILL_LAYER, 8);
        let verts = self.ring(pts);
        self.polyline(&layer, &verts, true, 0);
    }

    fn outline(&mut self) {
        let layer = self.named(OUTLINE_LAYER, 7);
        let verts = match &self.pcb.outline {
            Some(poly) => {
                let pts: Vec<(Pt, f64)> = poly.iter().map(|p| (*p, 0.0)).collect();
                self.path(&pts)
            }
            None => {
                let path = rounded_rect_path(self.pcb.board_w, self.pcb.board_h, self.pcb.corner);
                self.path(&path)
            }
        };
        self.polyline(&layer, &verts, true, 0);
    }

    fn tracks(&mut self) {
        for t in self.pcb.tracks.clone() {
            if !self.on(t.layer) || t.points.len() < 2 {
                continue;
            }
            let layer = self.layer(t.layer);
            let pts: Vec<(Pt, f64)> = t.points.iter().map(|p| (*p, 0.0)).collect();
            let verts = self.path(&pts);
            self.polyline(&layer, &verts, false, t.width.0);
        }
    }

    fn lines(&mut self) {
        for l in self.pcb.lines.clone() {
            if !self.on(l.layer) {
                continue;
            }
            let layer = self.layer(l.layer);
            let verts = self.path(&[(l.a, 0.0), (l.b, 0.0)]);
            self.polyline(&layer, &verts, false, l.width.0);
        }
    }

    fn arcs(&mut self) {
        for a in self.pcb.arcs.clone() {
            if !self.on(a.layer) {
                continue;
            }
            let layer = self.layer(a.layer);
            let sweep = (a.end_deg - a.start_deg) as f64;
            if sweep >= 359.999 {
                // A full circle: two half turns.
                let p0 = on_circle(a.center, a.radius, a.start_deg as f64);
                let p1 = on_circle(a.center, a.radius, a.start_deg as f64 + 180.0);
                let verts = self.path(&[(p0, 1.0), (p1, 1.0)]);
                self.polyline(&layer, &verts, true, a.width.0);
            } else if sweep > 0.0 {
                let p0 = on_circle(a.center, a.radius, a.start_deg as f64);
                let p1 = on_circle(a.center, a.radius, a.end_deg as f64);
                let verts = self.path(&[(p0, bulge_of(sweep)), (p1, 0.0)]);
                self.polyline(&layer, &verts, false, a.width.0);
            }
        }
    }

    fn fills(&mut self) {
        for f in self.pcb.fills.clone() {
            if !self.on(f.layer) {
                continue;
            }
            let layer = self.layer(f.layer);
            let (hx, hy) = ((f.max[0].0 - f.min[0].0) as f64 / 2.0, (f.max[1].0 - f.min[1].0) as f64 / 2.0);
            let c = [(f.min[0].0 + f.max[0].0) as f64 / 2.0, (f.min[1].0 + f.max[1].0) as f64 / 2.0];
            let (s, k) = (f.rot_deg as f64).to_radians().sin_cos();
            let corners = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)];
            let ring: Vec<Pt> = corners
                .iter()
                .map(|(x, y)| [Nm((c[0] + x * k - y * s).round() as i64), Nm((c[1] + x * s + y * k).round() as i64)])
                .collect();
            let verts = self.ring(&ring);
            self.solid(&layer, &[verts]);
        }
    }

    fn regions(&mut self) {
        for r in self.pcb.regions.clone() {
            if !self.on(r.layer) {
                continue;
            }
            let layer = self.layer(r.layer);
            let mut loops = vec![self.ring(&r.outline)];
            for c in &r.cutouts {
                loops.push(self.ring(c));
            }
            self.solid(&layer, &loops);
        }
    }

    fn pours(&mut self) {
        for p in self.pcb.pours.clone() {
            if !self.on(p.layer) {
                continue;
            }
            let layer = self.layer(p.layer);
            for pp in &p.filled {
                let mut loops = vec![self.ring(&pp.outer)];
                for h in &pp.holes {
                    loops.push(self.ring(h));
                }
                self.solid(&layer, &loops);
            }
        }
    }

    /// Copper of every pad on every selected copper layer; the drill holes of the pads and NPTH.
    fn pads(&mut self) {
        let copper: Vec<Layer> = copper_layers(self.pcb).into_iter().filter(|l| self.on(*l)).collect();
        let drill = self.sel.contains(DRILL_LAYER);
        for fi in 0..self.pcb.footprints.len() {
            let f: Footprint = self.pcb.footprints[fi].clone();
            let Some(def) = self.pcb.def_of(&f).cloned() else {
                continue;
            };
            for pi in 0..def.pads.len() {
                for &l in &copper {
                    let shape = padgeom::pad_shape_on(self.pcb, fi, pi, l);
                    let name = self.layer(l);
                    for poly in shape {
                        let mut loops = vec![self.ring(&poly.outer)];
                        for h in &poly.holes {
                            loops.push(self.ring(h));
                        }
                        self.solid(&name, &loops);
                    }
                }
                let pd = &def.pads[pi];
                if drill && pd.hole.0 > 0 {
                    if pd.slot.0 <= pd.hole.0 {
                        let c = place(&f, pd.pos);
                        self.hole_circle(c, Nm(pd.hole.0 / 2));
                    } else {
                        for poly in padgeom::pad_hole_shape(self.pcb, fi, pi) {
                            self.hole_poly(&poly.outer);
                        }
                    }
                }
            }
            if drill {
                for (c, d) in def.npth.clone() {
                    let centre = place(&f, c);
                    self.hole_circle(centre, Nm(d.0 / 2));
                }
            }
        }
    }

    fn vias(&mut self) {
        let drill = self.sel.contains(DRILL_LAYER);
        for v in self.pcb.vias.clone() {
            for l in v.layers(&self.pcb.stackup) {
                if !self.on(l) {
                    continue;
                }
                let name = self.layer(l);
                let r = Nm(v.dia.0 / 2);
                let verts = self.path(&[(on_circle(v.pos, r, 0.0), 1.0), (on_circle(v.pos, r, 180.0), 1.0)]);
                self.solid(&name, &[verts]);
            }
            if drill {
                self.hole_circle(v.pos, Nm(v.hole.0 / 2));
            }
        }
    }

    /// The board graphics (Place > Line/Graphics): outlines stroked at their width, filled shapes as a solid of the outline.
    fn graphics(&mut self) {
        for g in self.pcb.graphics.clone() {
            // Pictures are not drawn in the DXF (outlines and shapes only).
            if !self.on(g.layer) || matches!(g.shape, crate::model::BoardShapeKind::Image { .. }) {
                continue;
            }
            let layer = self.layer(g.layer);
            let (pts, closed) = g.shape.outline_mm();
            let pts: Vec<Pt> = pts.iter().map(|p| [Nm::from_mm(p[0]), Nm::from_mm(p[1])]).collect();
            if g.shape.is_filled() && closed {
                let loops = vec![self.ring(&pts)];
                self.solid(&layer, &loops);
            } else {
                let verts = self.ring(&pts);
                self.polyline(&layer, &verts, closed, g.width.0);
            }
        }
    }

    fn keepouts(&mut self) {
        for k in self.pcb.keepouts.clone() {
            let l = k.layer.unwrap_or(Layer::KeepOut);
            if !self.on(l) {
                continue;
            }
            let layer = self.layer(l);
            let pts: Vec<(Pt, f64)> = k.outline.iter().map(|p| (*p, 0.0)).collect();
            let verts = self.path(&pts);
            self.polyline(&layer, &verts, true, 0);
        }
    }

    fn texts(&mut self) {
        for t in self.pcb.texts.clone() {
            if !self.on(t.layer) {
                continue;
            }
            let layer = self.layer(t.layer);
            self.text(&layer, t.pos, t.height, &t.text, 0.0);
        }
    }

    fn dimensions(&mut self) {
        for d in self.pcb.dimensions.clone() {
            if !self.on(d.layer) {
                continue;
            }
            let (ax, ay) = (d.a[0].0 as f64, d.a[1].0 as f64);
            let (bx, by) = (d.b[0].0 as f64, d.b[1].0 as f64);
            let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
            if len <= 0.0 {
                continue;
            }
            let (dx, dy) = ((bx - ax) / len, (by - ay) / len);
            // Left normal, as in the editor: a positive offset lies to the left of a -> b.
            let (nx, ny) = (-dy, dx);
            let off = d.offset.0 as f64;
            let at = |px: f64, py: f64| -> Pt { [Nm(px.round() as i64), Nm(py.round() as i64)] };
            let layer = self.layer(d.layer);
            // Extension lines overshoot the dimension line by 0.5 mm.
            let ext = 0.5e6 * off.signum();
            if off != 0.0 {
                self.line(&layer, d.a, at(ax + nx * (off + ext), ay + ny * (off + ext)));
                self.line(&layer, d.b, at(bx + nx * (off + ext), by + ny * (off + ext)));
            }
            self.line(&layer, at(ax + nx * off, ay + ny * off), at(bx + nx * off, by + ny * off));
            let mid = at((ax + bx) / 2.0 + nx * off, (ay + by) / 2.0 + ny * off);
            let text = d.text.clone().unwrap_or_else(|| format!("{:.2} mm", len / 1e6));
            let rot = dy.atan2(dx).to_degrees();
            self.text(&layer, mid, d.text_height, &text, rot);
        }
    }
}

/// Footprint-frame point to board space.
fn place(f: &Footprint, p: Pt) -> Pt {
    let v = geom2d::place(f, [p[0].0 as f64, p[1].0 as f64]);
    [Nm(v[0].round() as i64), Nm(v[1].round() as i64)]
}

/// Writes the board as an ASCII DXF text. `layers`: board layer names (or "Drill"); empty = copper
/// plus holes. The outline is always written.
pub fn write(pcb: &Pcb, layers: &[String]) -> Result<String, String> {
    let sel = selection(pcb, layers)?;
    let mut w = Writer::new(pcb, sel);
    w.outline();
    w.fills();
    w.regions();
    w.pours();
    w.pads();
    w.vias();
    w.tracks();
    w.arcs();
    w.lines();
    w.graphics();
    w.keepouts();
    w.texts();
    w.dimensions();
    Ok(assemble(&mut w))
}

/// Builds the file: HEADER, TABLES, BLOCKS, ENTITIES, EOF.
fn assemble(w: &mut Writer) -> String {
    let body = std::mem::take(&mut w.body);
    let (min, max) = if w.min[0] == i64::MAX { ([0, 0], [0, 0]) } else { (w.min, w.max) };
    let mut out = String::new();
    g(&mut out, 0, "SECTION");
    g(&mut out, 2, "HEADER");
    g(&mut out, 9, "$ACADVER");
    g(&mut out, 1, "AC1015");
    g(&mut out, 9, "$INSUNITS");
    g(&mut out, 70, 4);
    g(&mut out, 9, "$MEASUREMENT");
    g(&mut out, 70, 1);
    g(&mut out, 9, "$EXTMIN");
    g(&mut out, 10, fmt_mm(min[0]));
    g(&mut out, 20, fmt_mm(min[1]));
    g(&mut out, 30, "0.000000");
    g(&mut out, 9, "$EXTMAX");
    g(&mut out, 10, fmt_mm(max[0]));
    g(&mut out, 20, fmt_mm(max[1]));
    g(&mut out, 30, "0.000000");
    g(&mut out, 0, "ENDSEC");

    // TABLES and BLOCKS: records take their handles from the writer's counter.
    let mut counter = w.handle;
    let mut layers = w.layers.clone();
    layers.entry("0".into()).or_insert(7);
    let layer_rows: Vec<(String, i32)> = layers.into_iter().collect();

    let mut tables = String::new();
    g(&mut tables, 0, "SECTION");
    g(&mut tables, 2, "TABLES");

    table_head(&mut tables, "LTYPE", 1, &mut counter);
    g(&mut tables, 0, "LTYPE");
    g(&mut tables, 5, next_handle(&mut counter));
    g(&mut tables, 330, 0);
    g(&mut tables, 100, "AcDbSymbolTableRecord");
    g(&mut tables, 100, "AcDbLinetypeTableRecord");
    g(&mut tables, 2, "CONTINUOUS");
    g(&mut tables, 70, 0);
    g(&mut tables, 3, "Solid line");
    g(&mut tables, 72, 65);
    g(&mut tables, 73, 0);
    g(&mut tables, 40, "0.0");
    g(&mut tables, 0, "ENDTAB");

    table_head(&mut tables, "LAYER", layer_rows.len(), &mut counter);
    for (name, c) in &layer_rows {
        g(&mut tables, 0, "LAYER");
        g(&mut tables, 5, next_handle(&mut counter));
        g(&mut tables, 330, 0);
        g(&mut tables, 100, "AcDbSymbolTableRecord");
        g(&mut tables, 100, "AcDbLayerTableRecord");
        g(&mut tables, 2, name);
        g(&mut tables, 70, 0);
        g(&mut tables, 62, c);
        g(&mut tables, 6, "CONTINUOUS");
    }
    g(&mut tables, 0, "ENDTAB");

    table_head(&mut tables, "STYLE", 1, &mut counter);
    g(&mut tables, 0, "STYLE");
    g(&mut tables, 5, next_handle(&mut counter));
    g(&mut tables, 330, 0);
    g(&mut tables, 100, "AcDbSymbolTableRecord");
    g(&mut tables, 100, "AcDbTextStyleTableRecord");
    g(&mut tables, 2, "STANDARD");
    g(&mut tables, 70, 0);
    g(&mut tables, 40, "0.0");
    g(&mut tables, 41, "1.0");
    g(&mut tables, 50, "0.0");
    g(&mut tables, 71, 0);
    g(&mut tables, 42, "0.2");
    g(&mut tables, 3, "txt");
    g(&mut tables, 4, "");
    g(&mut tables, 0, "ENDTAB");

    table_head(&mut tables, "BLOCK_RECORD", 2, &mut counter);
    for (name, h) in [("*Paper_Space", PAPER_OWNER), ("*Model_Space", MODEL_OWNER)] {
        g(&mut tables, 0, "BLOCK_RECORD");
        g(&mut tables, 5, h);
        g(&mut tables, 330, 0);
        g(&mut tables, 100, "AcDbSymbolTableRecord");
        g(&mut tables, 100, "AcDbBlockTableRecord");
        g(&mut tables, 2, name);
    }
    g(&mut tables, 0, "ENDTAB");
    g(&mut tables, 0, "ENDSEC");

    let mut blocks = String::new();
    g(&mut blocks, 0, "SECTION");
    g(&mut blocks, 2, "BLOCKS");
    for (name, owner) in [("*Model_Space", MODEL_OWNER), ("*Paper_Space", PAPER_OWNER)] {
        g(&mut blocks, 0, "BLOCK");
        g(&mut blocks, 5, next_handle(&mut counter));
        g(&mut blocks, 330, owner);
        g(&mut blocks, 100, "AcDbEntity");
        g(&mut blocks, 8, 0);
        g(&mut blocks, 100, "AcDbBlockBegin");
        g(&mut blocks, 2, name);
        g(&mut blocks, 70, 0);
        g(&mut blocks, 10, 0);
        g(&mut blocks, 20, 0);
        g(&mut blocks, 30, 0);
        g(&mut blocks, 3, name);
        g(&mut blocks, 1, "");
        g(&mut blocks, 0, "ENDBLK");
        g(&mut blocks, 5, next_handle(&mut counter));
        g(&mut blocks, 330, owner);
        g(&mut blocks, 100, "AcDbEntity");
        g(&mut blocks, 8, 0);
        g(&mut blocks, 100, "AcDbBlockEnd");
    }
    g(&mut blocks, 0, "ENDSEC");

    out.push_str(&tables);
    out.push_str(&blocks);
    g(&mut out, 0, "SECTION");
    g(&mut out, 2, "ENTITIES");
    out.push_str(&body);
    g(&mut out, 0, "ENDSEC");
    g(&mut out, 0, "EOF");
    out
}

/// Opens a symbol table: the TABLE record with its handle and the record count.
fn table_head(t: &mut String, name: &str, n: usize, counter: &mut u64) {
    g(t, 0, "TABLE");
    g(t, 2, name);
    g(t, 5, next_handle(counter));
    g(t, 100, "AcDbSymbolTable");
    g(t, 70, n);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_pcb;

    #[test]
    fn demo_board_writes_a_complete_dxf() {
        let pcb = demo_pcb();
        let text = write(&pcb, &[]).unwrap();
        for s in ["AC1015", "$INSUNITS", "LAYER", "LWPOLYLINE", "HATCH", "ENTITIES", OUTLINE_LAYER, "Top Layer"] {
            assert!(text.contains(s), "missing {s}");
        }
        assert!(text.trim_end().ends_with("EOF"));
        let f = crate::interop::dxf::parse(&text).unwrap();
        assert!(f.counts.get("LWPOLYLINE").copied().unwrap_or(0) > 0);
    }

    #[test]
    fn board_graphics_are_written_on_their_layer() {
        use crate::model::{BoardGraphic, BoardShapeKind};
        let mut pcb = demo_pcb();
        let sel = vec![Layer::TopOverlay.name()];
        let before = write(&pcb, &sel).unwrap();
        let mm = Nm::from_mm;
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.2),
            shape: BoardShapeKind::Rect {
                min: [mm(1.0), mm(1.0)],
                max: [mm(5.0), mm(3.0)],
                filled: false,
                r: crate::units::Nm::ZERO,
            },
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: mm(0.1),
            shape: BoardShapeKind::Circle {
                c: [mm(10.0), mm(10.0)],
                r: mm(1.0),
                filled: true,
            },
        });
        let after = write(&pcb, &sel).unwrap();
        let count = |t: &str| t.matches("LWPOLYLINE").count();
        // The stroked rectangle is one polyline; the filled circle is a solid hatch with its outline.
        assert!(count(&after) > count(&before), "the graphics are written");
        assert!(after.contains("HATCH"), "the filled circle is a hatch");
        // Not selected, not written.
        let other = write(&pcb, &[Layer::BottomOverlay.name()]).unwrap();
        assert!(!other.contains("Top Overlay"), "the top overlay was not selected");
    }

    #[test]
    fn layer_selection_limits_copper_but_keeps_the_outline() {
        let pcb = demo_pcb();
        let text = write(&pcb, &["Bottom Layer".into()]).unwrap();
        assert!(text.contains(OUTLINE_LAYER));
        assert!(!text.contains("Top Layer"), "top copper was not selected");
        assert!(write(&pcb, &["No Such Layer".into()]).is_err());
    }
}
