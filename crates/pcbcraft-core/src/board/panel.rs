//! Panelization. A panel document holds `board_arrays` (copies of board documents) and
//! panel features (rails, breakaways between the copies, fiducials, tooling holes). `flatten`
//! turns it into one board with every copy in place, which the outputs read; `auto_panel` makes
//! a panel document for one board; `copy_lines` gives the copies' outlines and tracks for the 2D
//! view of a panel (drawn greyed, read-only).
//!
//! Copies: a copy is the source board mirrored left to right (when `mirror`), turned by `rot_deg`
//! about the corner of its bounding box, then moved so that the box's corner sits at the copy's
//! grid position. Footprints get the designator suffix `_<n>` (n counts the copies from 1), and
//! all copies keep the source's net ids (nets are per board, the copies are not joined).
//!
//! Routing: the copies' outlines and the bridges (tabs, V-score webs) are material. The array's
//! bounding box minus that material is the routing slots; their contours go on `ROUTE_LAYER`.
//! Mouse-bite and tooling holes are non-plated footprints named with `FEATURE_PREFIX`, which
//! pick-and-place leaves out.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::model::panel::{BoardArray, Breakaway, Panel, FEATURE_PREFIX};
use crate::model::*;
use crate::units::{Nm, Pt};

/// Width of the routing contour and V-score lines the flattened board draws.
pub const LINE_WIDTH: Nm = Nm(100_000);
/// Layer of the routing slot contours (what the router cuts).
pub const ROUTE_LAYER: Layer = Layer::RouteToolPath;
/// Layer of the V-score lines.
pub const SCORE_LAYER: Layer = Layer::Mechanical(2);
/// Layer of the inner edges of the rails.
pub const RAIL_LAYER: Layer = Layer::Mechanical(3);

fn board_doc(d: &Document, id: u64) -> Option<&Pcb> {
    match &d.kind {
        DocKind::Pcb(b) if d.id == id => Some(&**b),
        _ => None,
    }
}

/// The flattened board of a panel document, the board documents being looked up in `ws`.
pub fn flatten(panel: &Pcb, ws: &Workspace) -> Result<Pcb, String> {
    flatten_with(panel, |id| ws.projects.iter().flat_map(|p| p.docs.iter()).find_map(|d| board_doc(d, id)))
}

/// Every panel document of `project` replaced by its flattened board (for the outputs); None when
/// no document of the project is a panel.
pub fn flatten_project(project: &Project) -> Result<Option<Project>, String> {
    let is_panel = |k: &DocKind| matches!(k, DocKind::Pcb(p) if !p.board_arrays.is_empty());
    if !project.docs.iter().any(|d| is_panel(&d.kind)) {
        return Ok(None);
    }
    let mut flat = project.clone();
    for i in 0..flat.docs.len() {
        let next = match &project.docs[i].kind {
            DocKind::Pcb(p) if !p.board_arrays.is_empty() => Some(flatten_with(p, |id| project.docs.iter().find_map(|d| board_doc(d, id)))?),
            _ => None,
        };
        if let Some(pcb) = next {
            flat.docs[i].kind = DocKind::Pcb(Box::new(pcb));
        }
    }
    Ok(Some(flat))
}

/// Placement of one copy: board coordinates (f64 nm) -> panel coordinates.
#[derive(Clone, Copy)]
struct Xf {
    mirror: bool,
    /// Mirror line of a mirrored copy: the source board's smallest plus largest x.
    axis: f64,
    cos: f64,
    sin: f64,
    /// Lower-left corner of the turned board, before the copy's offset.
    min: [f64; 2],
    /// Panel position of that corner.
    off: [f64; 2],
    rot_deg: f64,
}

fn to_pt(p: [f64; 2]) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

impl Xf {
    /// `lo` / `hi`: the source board's bounds (`Pcb::board_bounds`, nm). The copy's turned bounds
    /// start at `off`, also for a board whose outline does not start at the origin.
    fn new(arr: &BoardArray, (lo, hi): (Pt, Pt), off: [f64; 2]) -> Xf {
        let rad = (arr.rot_deg as f64).to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        let (x0, y0, x1, y1) = (lo[0].0 as f64, lo[1].0 as f64, hi[0].0 as f64, hi[1].0 as f64);
        let mut min = [f64::MAX; 2];
        // A mirror maps x0..x1 onto itself, so the box corners are the same either way.
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            min[0] = min[0].min(x * cos - y * sin);
            min[1] = min[1].min(x * sin + y * cos);
        }
        Xf {
            mirror: arr.mirror,
            axis: x0 + x1,
            cos,
            sin,
            min,
            off,
            rot_deg: arr.rot_deg as f64,
        }
    }

    fn xy(&self, x: f64, y: f64) -> [f64; 2] {
        let x = if self.mirror { self.axis - x } else { x };
        [
            x * self.cos - y * self.sin - self.min[0] + self.off[0],
            x * self.sin + y * self.cos - self.min[1] + self.off[1],
        ]
    }

    fn pt(&self, p: Pt) -> Pt {
        to_pt(self.xy(p[0].0 as f64, p[1].0 as f64))
    }

    fn pts(&self, v: &[Pt]) -> Vec<Pt> {
        v.iter().map(|p| self.pt(*p)).collect()
    }

    fn layer(&self, l: Layer) -> Layer {
        if !self.mirror {
            return l;
        }
        match l {
            Layer::Top => Layer::Bottom,
            Layer::Bottom => Layer::Top,
            Layer::TopOverlay => Layer::BottomOverlay,
            Layer::BottomOverlay => Layer::TopOverlay,
            Layer::TopPaste => Layer::BottomPaste,
            Layer::BottomPaste => Layer::TopPaste,
            Layer::TopSolder => Layer::BottomSolder,
            Layer::BottomSolder => Layer::TopSolder,
            other => other,
        }
    }

    /// Angle of a part or a rectangle after the copy's placement (a mirror turns it 180 - angle).
    fn deg(&self, d: f32) -> f32 {
        let base = if self.mirror { 180.0 - d as f64 } else { d as f64 };
        (base + self.rot_deg).rem_euclid(360.0) as f32
    }

    /// Start and end of an arc (end > start stays true).
    fn arc(&self, s: f32, e: f32) -> (f32, f32) {
        let (s2, e2) = if self.mirror {
            (180.0 - e as f64, 180.0 - s as f64)
        } else {
            (s as f64, e as f64)
        };
        let start = (s2 + self.rot_deg).rem_euclid(360.0);
        (start as f32, (start + (e2 - s2)) as f32)
    }
}

/// Adds the copy `xf` of `src` to `out`, its footprints numbered `_k`.
fn copy_board(out: &mut Pcb, src: &Pcb, xf: &Xf, k: usize) {
    for f in &src.footprints {
        out.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: f.footprint.clone(),
            designator: format!("{}_{k}", f.designator),
            comment: f.comment.clone(),
            pos: xf.pt(f.pos),
            rot_deg: xf.deg(f.rot_deg),
            bottom: f.bottom != xf.mirror,
            component: f.component.clone(),
            locked: f.locked,
            pad_nets: f.pad_nets.clone(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }
    for t in &src.tracks {
        out.tracks.push(Track {
            layer: xf.layer(t.layer),
            points: xf.pts(&t.points),
            ..t.clone()
        });
    }
    for v in &src.vias {
        let (from, to) = if xf.mirror { (xf.layer(v.to), xf.layer(v.from)) } else { (v.from, v.to) };
        out.vias.push(Via {
            pos: xf.pt(v.pos),
            from,
            to,
            ..v.clone()
        });
    }
    for t in &src.texts {
        out.texts.push(PcbText {
            rot_deg: 0.0,
            layer: xf.layer(t.layer),
            pos: xf.pt(t.pos),
            ..t.clone()
        });
    }
    for l in &src.lines {
        out.lines.push(BoardLine {
            layer: xf.layer(l.layer),
            a: xf.pt(l.a),
            b: xf.pt(l.b),
            ..l.clone()
        });
    }
    for a in &src.arcs {
        let (start_deg, end_deg) = xf.arc(a.start_deg, a.end_deg);
        out.arcs.push(BoardArc {
            layer: xf.layer(a.layer),
            center: xf.pt(a.center),
            start_deg,
            end_deg,
            ..a.clone()
        });
    }
    for f in &src.fills {
        let c = [(f.min[0].0 + f.max[0].0) as f64 / 2.0, (f.min[1].0 + f.max[1].0) as f64 / 2.0];
        let h = [(f.max[0].0 - f.min[0].0) as f64 / 2.0, (f.max[1].0 - f.min[1].0) as f64 / 2.0];
        let nc = xf.xy(c[0], c[1]);
        out.fills.push(Fill {
            layer: xf.layer(f.layer),
            min: to_pt([nc[0] - h[0], nc[1] - h[1]]),
            max: to_pt([nc[0] + h[0], nc[1] + h[1]]),
            rot_deg: xf.deg(f.rot_deg),
            ..f.clone()
        });
    }
    for r in &src.regions {
        out.regions.push(Region {
            layer: xf.layer(r.layer),
            outline: xf.pts(&r.outline),
            cutouts: r.cutouts.iter().map(|c| xf.pts(c)).collect(),
            ..r.clone()
        });
    }
    for p in &src.pours {
        out.pours.push(Pour {
            layer: xf.layer(p.layer),
            outline: xf.pts(&p.outline),
            filled: p
                .filled
                .iter()
                .map(|q| PourPoly {
                    outer: xf.pts(&q.outer),
                    holes: q.holes.iter().map(|h| xf.pts(h)).collect(),
                })
                .collect(),
            ..p.clone()
        });
    }
    for k in &src.keepouts {
        out.keepouts.push(KeepOut {
            layer: k.layer.map(|l| xf.layer(l)),
            outline: xf.pts(&k.outline),
            ..k.clone()
        });
    }
    for n in &src.nets {
        if !out.nets.iter().any(|m| m.id == n.id) {
            out.nets.push(n.clone());
        }
    }
}

/// Smallest corner and largest corner of the points' bounding box.
fn bbox(pts: &[Pt]) -> [Pt; 2] {
    let mut lo = [Nm(i64::MAX); 2];
    let mut hi = [Nm(i64::MIN); 2];
    for p in pts {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    [lo, hi]
}

/// One gap between two neighbouring copies. `axis` is the index of the coordinate that runs
/// along the gap (y for a vertical gap); `a0..a1` is the run of the copies along it, `c0..c1`
/// the gap itself.
#[derive(Clone, Copy)]
struct Seg {
    axis: usize,
    a0: i64,
    a1: i64,
    c0: i64,
    c1: i64,
}

impl Seg {
    fn point(&self, a: i64, c: i64) -> Pt {
        if self.axis == 1 {
            [Nm(c), Nm(a)]
        } else {
            [Nm(a), Nm(c)]
        }
    }

    fn rect(&self, a0: i64, a1: i64) -> Polygon {
        let corners = [(a0, self.c0), (a1, self.c0), (a1, self.c1), (a0, self.c1)];
        Polygon {
            outer: corners.iter().map(|&(a, c)| self.point(a, c)).collect(),
            holes: vec![],
        }
    }

    fn mid(&self) -> i64 {
        (self.c0 + self.c1) / 2
    }
}

/// The gaps of an array: `grid[r][c]` is the bounding box of copy (c, r).
fn gap_segments(grid: &[Vec<[Pt; 2]>], vertical: bool, index: u32) -> Result<Vec<Seg>, String> {
    let i = index as usize;
    let mut segs = vec![];
    if vertical {
        for row in grid {
            let (l, r) = (
                row.get(i).ok_or("gap index is past the last column")?,
                row.get(i + 1).ok_or("gap index is past the last column")?,
            );
            let (c0, c1) = (l[1][0].0, r[0][0].0);
            if c1 <= c0 {
                return Err("the copies overlap: the pitch is smaller than the board".into());
            }
            segs.push(Seg {
                axis: 1,
                a0: l[0][1].0,
                a1: l[1][1].0,
                c0,
                c1,
            });
        }
    } else {
        let (lo, hi) = (
            grid.get(i).ok_or("gap index is past the last row")?,
            grid.get(i + 1).ok_or("gap index is past the last row")?,
        );
        for (l, u) in lo.iter().zip(hi.iter()) {
            let (c0, c1) = (l[1][1].0, u[0][1].0);
            if c1 <= c0 {
                return Err("the copies overlap: the pitch is smaller than the board".into());
            }
            segs.push(Seg {
                axis: 0,
                a0: l[0][0].0,
                a1: l[1][0].0,
                c0,
                c1,
            });
        }
    }
    Ok(segs)
}

/// Working state of `flatten_with`: the output board and what the routing is computed from.
struct Build {
    out: Pcb,
    /// Material of the copies and of the bridges (tabs, V-score webs).
    material: Shape,
    next_hole: usize,
    next_fid: usize,
    next_tooling: usize,
}

impl Build {
    /// Name of the footprint definition of a hole of `dia` (created once).
    fn hole_def(&mut self, dia: Nm) -> String {
        let name = format!("{FEATURE_PREFIX}Hole {:.3}", dia.mm64());
        self.out.fp_defs.entry(name.clone()).or_insert_with(|| FootprintDef {
            layers: Default::default(),
            name: name.clone(),
            description: "Non-plated panel hole".into(),
            prefix: "MB".into(),
            npth: vec![([Nm::ZERO; 2], dia)],
            ..Default::default()
        });
        name
    }

    fn place(&mut self, footprint: String, designator: String, comment: &str, pos: Pt) {
        self.out.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint,
            designator,
            comment: comment.into(),
            pos,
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
    }

    fn mouse_bite(&mut self, pos: Pt, dia: Nm) {
        self.next_hole += 1;
        let name = self.hole_def(dia);
        self.place(name, format!("MB{}", self.next_hole), "Mouse bite", pos);
    }

    fn score_line(&mut self, a: Pt, b: Pt) {
        self.out.lines.push(BoardLine {
            locked: false,
            layer: SCORE_LAYER,
            a,
            b,
            width: LINE_WIDTH,
        });
    }

    /// Adds the bridges and holes of one gap segment for its breakaway.
    fn breakaway(&mut self, seg: Seg, kind: &Breakaway) {
        let mid = seg.mid();
        let len = seg.a1 - seg.a0;
        match kind {
            Breakaway::VScore { .. } => {
                self.material.push(seg.rect(seg.a0, seg.a1));
                self.score_line(seg.point(seg.a0, mid), seg.point(seg.a1, mid));
            }
            Breakaway::Tab { width, count, mouse_bites } => {
                let n = *count as i64;
                let mut zones: Vec<(i64, i64)> = vec![];
                for k in 1..=n {
                    let t = seg.a0 + len * k / (n + 1);
                    let zone = (t - width.0 / 2, t + width.0 / 2);
                    zones.push(zone);
                    self.material.push(seg.rect(zone.0, zone.1));
                }
                if let Some(mb) = mouse_bites {
                    let spacing = mb.pitch.0.max(1);
                    let holes = len / spacing;
                    let h = mb.hole.0;
                    for j in 0..holes {
                        // Centre of the j-th of `holes` equal parts of the break line.
                        let p = seg.a0 + (2 * j + 1) * len / (2 * holes);
                        let clear = zones.iter().all(|z| p + h / 2 <= z.0 || p - h / 2 >= z.1);
                        if clear {
                            self.mouse_bite(seg.point(p, mid), mb.hole);
                        }
                    }
                }
            }
        }
    }
}

/// The flattened board of a panel document: the panel's own items, every copy of every array,
/// the breakaways, fiducials and tooling holes, and the routing contours. `find` gives the board
/// documents by id. The result has no arrays, so it can be flattened again without change.
pub fn flatten_with<'a>(panel: &Pcb, find: impl Fn(u64) -> Option<&'a Pcb>) -> Result<Pcb, String> {
    let mut out = panel.clone();
    out.board_arrays.clear();
    out.panel = Panel::default();
    let mut b = Build {
        out,
        material: vec![],
        next_hole: 0,
        next_fid: 0,
        next_tooling: 0,
    };
    let mut k = 0usize;

    for (ai, arr) in panel.board_arrays.iter().enumerate() {
        if arr.cols == 0 || arr.rows == 0 {
            return Err(format!("array {} has no copies", ai + 1));
        }
        let src = find(arr.source).ok_or_else(|| format!("board document {} is not in the workspace", arr.source))?;
        if !src.board_arrays.is_empty() {
            return Err(format!("document {} is a panel; a panel can't be copied", arr.source));
        }
        if !src.has_board() {
            return Err(format!(
                "document {} has no board shape; draw its outline before it goes on a panel",
                arr.source
            ));
        }
        let bounds = src.board_bounds().unwrap_or_default();
        for (name, def) in &src.fp_defs {
            b.out.fp_defs.entry(name.clone()).or_insert_with(|| def.clone());
        }
        let mut grid: Vec<Vec<[Pt; 2]>> = vec![];
        for r in 0..arr.rows {
            let mut row = vec![];
            for c in 0..arr.cols {
                let off = [
                    (arr.origin[0] + arr.pitch[0] * c as i64).0 as f64,
                    (arr.origin[1] + arr.pitch[1] * r as i64).0 as f64,
                ];
                let xf = Xf::new(arr, bounds, off);
                k += 1;
                copy_board(&mut b.out, src, &xf, k);
                let outline = xf.pts(&src.board_polygon());
                let bb = bbox(&outline);
                b.material.push(Polygon { outer: outline, holes: vec![] });
                row.push(bb);
            }
            grid.push(row);
        }
        for gap in panel.panel.gaps.iter().filter(|g| g.array == ai) {
            for seg in gap_segments(&grid, gap.vertical, gap.index)? {
                b.breakaway(seg, &gap.kind);
            }
        }
    }

    for f in &panel.panel.fiducials {
        b.next_fid += 1;
        let name = format!("{FEATURE_PREFIX}Fiducial {:.3}/{:.3}", f.dia.mm64(), f.mask_open.mm64());
        b.out.fp_defs.entry(name.clone()).or_insert_with(|| FootprintDef {
            layers: Default::default(),
            name: name.clone(),
            description: "Fiducial mark".into(),
            prefix: "FID".into(),
            pads: vec![PadDef {
                number: "1".into(),
                size: [f.dia, f.dia],
                shape: PadShape::Round,
                layers: PadLayers::Top,
                paste: false,
                mask_expansion: (f.mask_open - f.dia) / 2,
                ..Default::default()
            }],
            ..Default::default()
        });
        b.place(name, format!("FID{}", b.next_fid), "Fiducial", f.pos);
    }
    for t in &panel.panel.tooling_holes {
        b.next_tooling += 1;
        let name = b.hole_def(t.dia);
        b.place(name, format!("TH{}", b.next_tooling), "Tooling hole", t.pos);
    }

    // Routing contours: the array's bounding box minus the material.
    let mut all: Vec<Pt> = vec![];
    for p in &b.material {
        all.extend(p.outer.iter().copied());
    }
    if !all.is_empty() {
        let [lo, hi] = bbox(&all);
        let frame: Shape = vec![Polygon {
            outer: vec![[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]],
            holes: vec![],
        }];
        let material = geom2d::union(&b.material, &vec![]);
        for s in geom2d::difference(&frame, &material) {
            for ring in std::iter::once(&s.outer).chain(s.holes.iter()) {
                for i in 0..ring.len() {
                    let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                    b.out.lines.push(BoardLine {
                        locked: false,
                        layer: ROUTE_LAYER,
                        a: p,
                        b: q,
                        width: LINE_WIDTH,
                    });
                }
            }
        }
        // Rail edges: the array's box sides where the panel has a rail.
        let r = panel.panel.rails;
        let edges = [
            (r.bottom.0 > 0, [lo[0], lo[1]], [hi[0], lo[1]]),
            (r.top.0 > 0, [lo[0], hi[1]], [hi[0], hi[1]]),
            (r.left.0 > 0, [lo[0], lo[1]], [lo[0], hi[1]]),
            (r.right.0 > 0, [hi[0], lo[1]], [hi[0], hi[1]]),
        ];
        for (on, a, c) in edges {
            if on {
                b.out.lines.push(BoardLine {
                    locked: false,
                    layer: RAIL_LAYER,
                    a,
                    b: c,
                    width: LINE_WIDTH,
                });
            }
        }
    }
    Ok(b.out)
}

/// The copies of a panel's arrays as the 2D view draws them, in panel coordinates: each copy's
/// outline and the polylines of its tracks. Empty when the panel has no arrays or a source is
/// missing.
pub fn copy_lines<'a>(panel: &Pcb, find: impl Fn(u64) -> Option<&'a Pcb>) -> (Vec<Vec<Pt>>, Vec<Vec<Pt>>) {
    let (mut outlines, mut tracks) = (vec![], vec![]);
    for arr in &panel.board_arrays {
        let Some(src) = find(arr.source) else {
            continue;
        };
        let bounds = src.board_bounds().unwrap_or_default();
        for r in 0..arr.rows {
            for c in 0..arr.cols {
                let off = [
                    (arr.origin[0] + arr.pitch[0] * c as i64).0 as f64,
                    (arr.origin[1] + arr.pitch[1] * r as i64).0 as f64,
                ];
                let xf = Xf::new(arr, bounds, off);
                outlines.push(xf.pts(&src.board_polygon()));
                tracks.extend(src.tracks.iter().map(|t| xf.pts(&t.points)));
            }
        }
    }
    (outlines, tracks)
}

/// A panel document for `board` (document `source`): `cols` x `rows` copies at `gap` apart, rails
/// of `rail_w` on every side, the same breakaway in every gap, three fiducials in the rails and two
/// tooling holes on the left and right rails.
pub fn auto_panel(source: u64, board: &Pcb, cols: u32, rows: u32, gap: Nm, rail_w: Nm, breakaway: Breakaway) -> Pcb {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let (bw, bh) = board.board_size();
    let w = bw * cols as i64 + gap * (cols as i64 - 1) + rail_w * 2;
    let h = bh * rows as i64 + gap * (rows as i64 - 1) + rail_w * 2;
    let mut pcb = Pcb {
        board_w: w,
        board_h: h,
        corner: Nm::ZERO,
        ..Pcb::default()
    };
    pcb.board_arrays = vec![BoardArray {
        source,
        origin: [rail_w, rail_w],
        cols,
        rows,
        pitch: [bw + gap, bh + gap],
        rot_deg: 0.0,
        mirror: false,
    }];
    pcb.panel.rails = crate::model::panel::Rails {
        top: rail_w,
        bottom: rail_w,
        left: rail_w,
        right: rail_w,
    };
    for c in 0..cols - 1 {
        pcb.panel.gaps.push(crate::model::panel::Gap {
            array: 0,
            vertical: true,
            index: c,
            kind: breakaway.clone(),
        });
    }
    for r in 0..rows - 1 {
        pcb.panel.gaps.push(crate::model::panel::Gap {
            array: 0,
            vertical: false,
            index: r,
            kind: breakaway.clone(),
        });
    }
    let half = rail_w / 2;
    let mm = |v: f64| Nm::from_mm(v);
    pcb.panel.fiducials = vec![
        crate::model::panel::Fiducial {
            pos: [half, half],
            dia: mm(1.0),
            mask_open: mm(2.0),
        },
        crate::model::panel::Fiducial {
            pos: [w - half, half],
            dia: mm(1.0),
            mask_open: mm(2.0),
        },
        crate::model::panel::Fiducial {
            pos: [half, h - half],
            dia: mm(1.0),
            mask_open: mm(2.0),
        },
    ];
    pcb.panel.tooling_holes = vec![
        crate::model::panel::ToolingHole {
            pos: [half, h / 2],
            dia: mm(3.175),
        },
        crate::model::panel::ToolingHole {
            pos: [w - half, h / 2],
            dia: mm(3.175),
        },
    ];
    pcb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::panel::MouseBites;

    fn demo_board() -> Pcb {
        let ws = demo_workspace();
        let p = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        p.docs.iter().find_map(|d| board_doc(d, 2).cloned()).unwrap()
    }

    fn tab_kind() -> Breakaway {
        Breakaway::Tab {
            width: Nm::from_mm(2.0),
            count: 2,
            mouse_bites: Some(MouseBites {
                hole: Nm::from_mm(0.5),
                pitch: Nm::from_mm(0.8),
            }),
        }
    }

    fn panel_2x3(board: &Pcb, kind: Breakaway) -> Pcb {
        auto_panel(2, board, 2, 3, Nm::from_mm(2.0), Nm::from_mm(5.0), kind)
    }

    fn is_feature(f: &Footprint) -> bool {
        f.footprint.starts_with(FEATURE_PREFIX)
    }

    fn designator_count(p: &Pcb, prefix: &str) -> usize {
        p.footprints.iter().filter(|f| f.designator.starts_with(prefix)).count()
    }

    #[test]
    fn a_board_cut_away_from_the_origin_is_stepped_by_its_size_and_starts_at_the_rails() {
        let nm = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let mut board = Pcb::default();
        board.set_outline(vec![nm(10.0, 20.0), nm(70.0, 20.0), nm(70.0, 60.0), nm(10.0, 60.0)]).unwrap();
        let panel = auto_panel(2, &board, 2, 1, Nm::from_mm(2.0), Nm::from_mm(5.0), Breakaway::VScore { web: Nm::from_mm(0.3) });
        // 2 x 60 + 2 + 2 x 5 wide, 40 + 10 high; the pitch is the board's size plus the gap.
        assert_eq!((panel.board_w, panel.board_h), (Nm::from_mm(132.0), Nm::from_mm(50.0)));
        assert_eq!(panel.board_arrays[0].pitch, [Nm::from_mm(62.0), Nm::from_mm(42.0)]);
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let (outlines, _) = copy_lines(&panel, find);
        let boxes: Vec<[Pt; 2]> = outlines.iter().map(|o| bbox(o)).collect();
        assert_eq!(boxes, vec![[nm(5.0, 5.0), nm(65.0, 45.0)], [nm(67.0, 5.0), nm(127.0, 45.0)]]);
        // A mirrored copy mirrors in place: same box.
        let mut mirrored = panel.clone();
        mirrored.board_arrays[0].mirror = true;
        let (outlines, _) = copy_lines(&mirrored, find);
        assert_eq!(bbox(&outlines[0]), [nm(5.0, 5.0), nm(65.0, 45.0)]);
    }

    #[test]
    fn flatten_copies_every_footprint_and_track_six_times() {
        let board = demo_board();
        let panel = panel_2x3(&board, tab_kind());
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let flat = flatten_with(&panel, find).unwrap();
        let parts = flat.footprints.iter().filter(|f| !is_feature(f)).count();
        assert_eq!(parts, 6 * board.footprints.len());
        assert_eq!(flat.tracks.len(), 6 * board.tracks.len());
        assert_eq!(flat.vias.len(), 6 * board.vias.len());
        let mut names: Vec<&str> = flat.footprints.iter().filter(|f| !is_feature(f)).map(|f| f.designator.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), parts, "designators are unique");
        let first = &board.footprints[0].designator;
        assert!(flat.footprints.iter().any(|f| f.designator == format!("{first}_6")));
        assert!(flat.board_arrays.is_empty(), "the flattened board has no arrays");
    }

    #[test]
    fn panel_size_and_features() {
        let board = demo_board();
        let panel = panel_2x3(&board, tab_kind());
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let flat = flatten_with(&panel, find).unwrap();
        let (bw, bh) = board.board_size();
        let w = bw.mm() * 2.0 + 2.0 + 10.0;
        let h = bh.mm() * 3.0 + 4.0 + 10.0;
        assert!((flat.board_area() - w * h).abs() < 0.01, "outline area {} vs {}", flat.board_area(), w * h);
        assert_eq!(designator_count(&flat, "FID"), 3);
        assert_eq!(designator_count(&flat, "TH"), 2);
        assert!(flat.lines.iter().any(|l| l.layer == ROUTE_LAYER), "routing contours");
        assert!(flat.lines.iter().any(|l| l.layer == RAIL_LAYER), "rail edges");
        let fid = flat.footprints.iter().find(|f| f.designator == "FID1").unwrap();
        assert_eq!(flat.fp_defs[&fid.footprint].pads.len(), 1);
    }

    #[test]
    fn tabs_and_mouse_bites_are_counted() {
        let board = demo_board();
        let panel = panel_2x3(&board, tab_kind());
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let flat = flatten_with(&panel, find).unwrap();
        // 1 vertical gap x 3 rows + 2 horizontal gaps x 2 columns = 7 break lines; holes are the
        // break-line positions outside the 2 tabs of each line.
        let mb = designator_count(&flat, "MB");
        let vertical = (board.board_size().1.mm64() / 0.8).floor() as usize;
        let horizontal = (board.board_size().0.mm64() / 0.8).floor() as usize;
        assert!(mb > 0);
        assert!(mb <= 3 * vertical + 4 * horizontal, "{mb}");
        // Each break line has as many holes as its length allows, minus the ones inside tabs.
        assert_eq!(mb, panel_mouse_bites_expected(&board));
    }

    /// Expected mouse-bite count of the 2x3 panel: per break line, floor(len / pitch) holes at the
    /// centres of equal parts, minus the holes that fall in one of the two tabs.
    fn panel_mouse_bites_expected(board: &Pcb) -> usize {
        let (bw, bh) = board.board_size();
        let line = |len: i64| -> usize {
            let holes = len / Nm::from_mm(0.8).0;
            let tab = Nm::from_mm(2.0).0;
            let hole = Nm::from_mm(0.5).0;
            let mut n = 0;
            let zones: Vec<(i64, i64)> = (1..=2i64).map(|k| (len * k / 3 - tab / 2, len * k / 3 + tab / 2)).collect();
            for j in 0..holes {
                let p = (2 * j + 1) * len / (2 * holes);
                if zones.iter().all(|z| p + hole / 2 <= z.0 || p - hole / 2 >= z.1) {
                    n += 1;
                }
            }
            n as usize
        };
        3 * line(bh.0) + 4 * line(bw.0)
    }

    #[test]
    fn vscore_and_no_breakaway_change_the_routing() {
        let board = demo_board();
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let vs = flatten_with(&panel_2x3(&board, Breakaway::VScore { web: Nm::from_mm(0.3) }), find).unwrap();
        let v_lines = vs.lines.iter().filter(|l| l.layer == SCORE_LAYER).count();
        assert_eq!(v_lines, 3 + 2 * 2, "one score line per break segment");
        assert_eq!(designator_count(&vs, "MB"), 0);
        let open = flatten_with(
            &panel_2x3(
                &board,
                Breakaway::Tab {
                    width: Nm::from_mm(2.0),
                    count: 0,
                    mouse_bites: None,
                },
            ),
            find,
        )
        .unwrap();
        // The first vertical gap sits between the left copy's right edge and the right copy's left edge.
        let x0 = Nm::from_mm(5.0) + board.board_size().0;
        let x1 = x0 + Nm::from_mm(2.0);
        // Only the rows count: in the horizontal bands the vertical gap is open either way.
        let (_, bh) = board.board_size();
        let rows_at = |y: i64| {
            (0..3i64).any(|r| {
                let y0 = Nm::from_mm(5.0).0 + r * (bh.0 + Nm::from_mm(2.0).0);
                y > y0 && y < y0 + bh.0
            })
        };
        let gap_edges = |p: &Pcb| {
            p.lines
                .iter()
                .filter(|l| l.layer == ROUTE_LAYER && l.a[0] == l.b[0] && (l.a[0] == x0 || l.a[0] == x1))
                .filter(|l| rows_at((l.a[1].0 + l.b[1].0) / 2))
                // Full-length edges only: the short ones are notches at the rounded corners.
                .filter(|l| (l.a[1].0 - l.b[1].0).abs() > Nm::from_mm(20.0).0)
                .count()
        };
        assert!(gap_edges(&open) > 0, "an open gap is cut along both board edges");
        assert_eq!(gap_edges(&vs), 0, "a V-scored gap is material, not cut");
    }

    #[test]
    fn rotated_mirrored_copies_keep_the_count() {
        let board = demo_board();
        let mut panel = panel_2x3(&board, tab_kind());
        // Turned by 90 degrees a copy is as wide as the board is tall: swap the pitch to match.
        let (bw, bh) = board.board_size();
        panel.board_arrays[0].pitch = [bh + Nm::from_mm(2.0), bw + Nm::from_mm(2.0)];
        panel.board_arrays[0].rot_deg = 90.0;
        panel.board_arrays[0].mirror = true;
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let flat = flatten_with(&panel, find).unwrap();
        assert_eq!(flat.footprints.iter().filter(|f| !is_feature(f)).count(), 6 * board.footprints.len());
    }

    #[test]
    fn pnp_rows_are_six_times_the_parts() {
        use crate::output::bom::pnp_csv;
        let board = demo_board();
        let panel = panel_2x3(&board, tab_kind());
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let flat = flatten_with(&panel, find).unwrap();
        let csv = pnp_csv(&flat, None);
        let rows: Vec<&str> = csv.lines().skip(1).collect();
        assert_eq!(rows.len(), 6 * board.footprints.len());
        let mut refdes: Vec<&str> = rows.iter().map(|r| r.split(',').next().unwrap()).collect();
        refdes.sort();
        refdes.dedup();
        assert_eq!(refdes.len(), rows.len(), "unique refdes");
    }

    #[test]
    fn copy_lines_match_the_copies() {
        let board = demo_board();
        let panel = panel_2x3(&board, tab_kind());
        let find = |id: u64| if id == 2 { Some(&board) } else { None };
        let (outlines, tracks) = copy_lines(&panel, find);
        assert_eq!(outlines.len(), 6);
        assert_eq!(tracks.len(), 6 * board.tracks.len());
    }

    #[test]
    fn a_panel_copy_without_a_board_shape_is_refused() {
        let board = Pcb {
            no_board: true,
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            ..Pcb::default()
        };
        let arr = BoardArray {
            source: 7,
            origin: [Nm::ZERO; 2],
            cols: 1,
            rows: 1,
            pitch: [Nm::ZERO; 2],
            rot_deg: 0.0,
            mirror: false,
        };
        let panel = Pcb {
            board_arrays: vec![arr],
            ..Pcb::default()
        };
        let e = flatten_with(&panel, |id| if id == 7 { Some(&board) } else { None }).expect_err("refused");
        assert!(e.contains("no board shape"), "{e}");
    }
}
