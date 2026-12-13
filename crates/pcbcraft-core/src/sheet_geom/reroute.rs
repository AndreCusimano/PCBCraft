//! Schematic rerouting for library symbol swaps (KiCad import; see `interop::kicad::import_plan::swap_part`).
//!
//! A part that takes another symbol can have its pin tips somewhere else. The wires that end on the old tips stay,
//! and each moved pin is joined to its old tip again: by a wire routed on the 5-unit grid from the new tip, around
//! the other nets (`route`), or, when that fails, by net labels on both tips (`reroute_pin`). Everything here works on
//! one `Sheet` and the netlist of that sheet, so the caller can compare the result with the netlist before the swap.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::geom::{part_local, world_bbox};
use crate::model::{NetLabel, Sheet, Wire};
use crate::netlist::Netlist;
use emath::vec2;

/// The routing grid: the 50 mil KiCad grid, in sheet units (10 mil).
pub const GRID: f32 = 5.0;
/// Two points are the same point (positions from different float paths differ by rounding only).
pub const SAME: f32 = 0.01;
/// Cost of one grid step (the length in sheet units), a bend and a crossing of another net's wire.
pub const STEP: i64 = 5;
pub const BEND: i64 = 20;
pub const CROSS: i64 = 30;
/// A routed wire longer than this many times the Manhattan distance of its two ends is not used (labels instead).
pub const MAX_DETOUR: f32 = 6.0;
/// The search stays this many cells outside the box of the two ends (plus half their distance in cells).
pub const MARGIN: i32 = 30;
pub const MAX_EXPANSIONS: usize = 500_000;
/// Unit steps, indexed like `PinDef::dir` (0 +x, 1 +y, 2 -x, 3 -y). `NO_DIR` = no direction yet.
pub const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
pub const NO_DIR: u8 = 4;
/// Net ids of the nets that the netlist does not know (pins on no net): never another net's id.
pub const FRESH: u32 = 1 << 30;

/// A grid cell (sheet units divided by `GRID`).
pub type Cell = (i32, i32);

/// What `reroute_pin` did with one moved pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinOutcome {
    /// The pin is joined to its old tip by a wire (or nothing was there to join).
    Wired,
    /// The pin is joined by net labels of the same name on both tips.
    Labelled,
    /// The pin cannot be joined without touching another net: the caller must undo the swap.
    Failed,
}

pub fn same(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < SAME && (a[1] - b[1]).abs() < SAME
}

pub fn cell_of(p: [f32; 2]) -> Cell {
    ((p[0] / GRID).round() as i32, (p[1] / GRID).round() as i32)
}

pub fn point_of(c: Cell) -> [f32; 2] {
    [c.0 as f32 * GRID, c.1 as f32 * GRID]
}

pub fn on_grid(p: [f32; 2]) -> bool {
    same(point_of(cell_of(p)), p)
}

pub fn manhattan(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}

pub fn key(p: [f32; 2]) -> (i64, i64) {
    ((p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64)
}

/// True when `p` is within `SAME` of the segment `a`-`b` (its ends included).
pub fn on_seg(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (p[0] - (a[0] + d[0] * t), p[1] - (a[1] + d[1] * t));
    dx * dx + dy * dy <= SAME * SAME
}

/// True when `p` lies on the wire `pts` (one of its segments; a one-point wire is that point).
pub fn wire_on(p: [f32; 2], pts: &[[f32; 2]]) -> bool {
    match pts {
        [only] => same(p, *only),
        _ => pts.windows(2).any(|s| on_seg(p, s[0], s[1])),
    }
}

/// Two wires are joined when a vertex of one lies on the other (end to end, a T, or a corner on a wire).
pub fn wires_touch(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
    a.iter().any(|q| wire_on(*q, b)) || b.iter().any(|q| wire_on(*q, a))
}

/// Union-find over the wires, labels and netlist nets of a sheet.
pub struct Uf {
    parent: Vec<usize>,
}

impl Uf {
    fn new(n: usize) -> Self {
        Uf { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

/// The pin tips of a placed part as (symbol pin number, tip on the sheet), in definition order.
pub fn pin_tips(sheet: &Sheet, part: usize) -> Vec<(String, [f32; 2])> {
    let p = &sheet.parts[part];
    let Some(def) = sheet.symbol_of(p) else { return vec![] };
    let view = def.view(p.alt, p.part);
    view.pins
        .iter()
        .map(|pd| {
            let v = part_local(p, vec2(pd.pos[0], pd.pos[1]));
            (pd.number.clone(), [p.pos[0] + v.x, p.pos[1] + v.y])
        })
        .collect()
}

/// The unit step (index into `DIRS`) that leads from the tip `tip` of part `part` away from its body, on the sheet.
pub fn exit_dir(sheet: &Sheet, part: usize, tip: [f32; 2]) -> Option<u8> {
    let p = &sheet.parts[part];
    let def = sheet.symbol_of(p)?;
    let view = def.view(p.alt, p.part);
    let pd = view.pins.iter().find(|pd| {
        let v = part_local(p, vec2(pd.pos[0], pd.pos[1]));
        same([p.pos[0] + v.x, p.pos[1] + v.y], tip)
    })?;
    let body = DIRS[(pd.dir % 4) as usize];
    let out = part_local(p, vec2(-(body.0 as f32), -(body.1 as f32)));
    let step = (out.x.round() as i32, out.y.round() as i32);
    DIRS.iter().position(|d| *d == step).map(|i| i as u8)
}

/// The nets of a sheet as the routing sees them: the net of every wire, label and pin tip, and the user names.
///
/// Built once per part from the sheet before the swap and its netlist: wires join when they touch, labels and pins
/// join the wires under them, and the netlist nets join their pins (and the labels of their name). Pins on no net
/// get a net of their own.
pub struct NetCtx {
    /// Net of each wire of the sheet (by index). Wires added by `reroute_pin` are pushed here too.
    wire_net: Vec<u32>,
    /// Pin tips of the other parts, the labels, and the new tips of the moved part, with their nets.
    points: Vec<([f32; 2], u32)>,
    /// Pins of the part being swapped before the swap: (pad, old tip, net).
    old_pins: Vec<(String, [f32; 2], u32)>,
    /// The user name of each named net ("" = none; generated names are added as they are made).
    names: HashMap<u32, String>,
    /// Every net name, label and port name in the project: generated label names avoid them.
    pub taken: HashSet<String>,
    next: u32,
    /// The direction the next `route` leaves its start in (`NO_DIR` = any), and a cell it may not use.
    start: u8,
    avoid: Option<Cell>,
}

impl NetCtx {
    /// The nets of `sheet` (the state before the swap of part `moving`), read with its netlist `nl`.
    pub fn build(sheet: &Sheet, nl: &Netlist, moving: usize, taken: HashSet<String>) -> NetCtx {
        let nw = sheet.wires.len();
        let nlab = sheet.labels.len();
        let (lab0, net0) = (nw, nw + nlab);
        let mut uf = Uf::new(nw + nlab + nl.nets.len());
        // Bounding boxes first: most pairs of wires are far apart.
        let boxes: Vec<[f32; 4]> = sheet
            .wires
            .iter()
            .map(|w| {
                let (mut b, mut t) = ([f32::MAX; 2], [f32::MIN; 2]);
                for q in &w.points {
                    for a in 0..2 {
                        b[a] = b[a].min(q[a]);
                        t[a] = t[a].max(q[a]);
                    }
                }
                [b[0] - SAME, b[1] - SAME, t[0] + SAME, t[1] + SAME]
            })
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            for (j, b) in boxes.iter().enumerate().skip(i + 1) {
                let (a, b) = (*a, *b);
                let apart = a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1];
                if !apart && wires_touch(&sheet.wires[i].points, &sheet.wires[j].points) {
                    uf.union(i, j);
                }
            }
        }
        let mut by_text: HashMap<&str, usize> = HashMap::new();
        for (l, lab) in sheet.labels.iter().enumerate() {
            for (i, w) in sheet.wires.iter().enumerate() {
                if wire_on(lab.pos, &w.points) {
                    uf.union(lab0 + l, i);
                }
            }
            for (k, net) in nl.nets.iter().enumerate() {
                if net.named && net.name == lab.text {
                    uf.union(lab0 + l, net0 + k);
                }
            }
            match by_text.get(lab.text.as_str()) {
                Some(&first) => uf.union(lab0 + l, lab0 + first),
                None => {
                    by_text.insert(lab.text.as_str(), l);
                }
            }
        }
        let mut pin_net: HashMap<(i64, i64), usize> = HashMap::new();
        for (k, net) in nl.nets.iter().enumerate() {
            for pin in &net.pins {
                pin_net.entry(key(pin.pos)).or_insert(k);
                for (i, w) in sheet.wires.iter().enumerate() {
                    if wire_on(pin.pos, &w.points) {
                        uf.union(net0 + k, i);
                    }
                }
            }
        }
        let roots: Vec<usize> = (0..uf.parent.len()).map(|x| uf.find(x)).collect();
        let mut ids: HashMap<usize, u32> = HashMap::new();
        let mut id_of = |node: usize| -> u32 {
            let n = ids.len() as u32;
            *ids.entry(roots[node]).or_insert(n)
        };
        let wire_net: Vec<u32> = (0..nw).map(&mut id_of).collect();
        let mut names: HashMap<u32, String> = HashMap::new();
        for (k, net) in nl.nets.iter().enumerate() {
            if net.named {
                let id = id_of(net0 + k);
                names.entry(id).or_insert_with(|| net.name.clone());
            }
        }
        let mut points: Vec<([f32; 2], u32)> = vec![];
        for (l, lab) in sheet.labels.iter().enumerate() {
            points.push((lab.pos, id_of(lab0 + l)));
        }
        let mut fresh = FRESH;
        let mut old_pins = vec![];
        for part in 0..sheet.parts.len() {
            for (pad, tip) in pin_tips(sheet, part) {
                let net = match pin_net.get(&key(tip)) {
                    Some(&k) => id_of(net0 + k),
                    None => {
                        fresh += 1;
                        fresh
                    }
                };
                if part == moving {
                    old_pins.push((pad, tip, net));
                } else {
                    points.push((tip, net));
                }
            }
        }
        NetCtx {
            wire_net,
            points,
            old_pins,
            names,
            taken,
            next: fresh,
            start: NO_DIR,
            avoid: None,
        }
    }

    fn fresh(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    /// The net of the old pin whose tip is `tip`.
    fn owner_of(&self, tip: [f32; 2]) -> Option<u32> {
        self.old_pins.iter().find(|(_, t, _)| same(*t, tip)).map(|x| x.2)
    }

    /// Adds the pins of the moved part at their new tips: (pad, tip), each on the net of the old pin of its pad.
    pub fn add_pins(&mut self, pins: &[(String, [f32; 2])]) {
        for (pad, tip) in pins {
            let net = match self.old_pins.iter().find(|(p, _, _)| p == pad) {
                Some(o) => o.2,
                None => self.fresh(),
            };
            self.points.push((*tip, net));
        }
    }
}

/// The part position shift (a multiple of the grid) that puts the new pins closest to the old ones: the sum of the
/// squared distances between the matched pin tips is least. Pins are matched by pad; `[0, 0]` when none match.
pub fn best_offset(old_pins: &[(String, [f32; 2])], new_pins: &[(String, [f32; 2])]) -> [f32; 2] {
    let d: Vec<[f32; 2]> = old_pins
        .iter()
        .filter_map(|(pad, o)| new_pins.iter().find(|(p, _)| p == pad).map(|(_, n)| [o[0] - n[0], o[1] - n[1]]))
        .collect();
    if d.is_empty() {
        return [0.0, 0.0];
    }
    let mut out = [0.0; 2];
    for axis in 0..2 {
        let mean = d.iter().map(|v| v[axis]).sum::<f32>() / d.len() as f32;
        let lo = (mean / GRID).floor() * GRID;
        let hi = lo + GRID;
        let sse = |c: f32| d.iter().map(|v| (v[axis] - c) * (v[axis] - c)).sum::<f32>();
        out[axis] = if sse(lo) <= sse(hi) { lo } else { hi };
    }
    out
}

/// The grid the search runs on: the cells that no wire of another net may use.
#[derive(Default)]
pub struct Grid {
    /// Cells that are not free for any route: points of other nets, junctions and port connectors.
    points: HashSet<Cell>,
    /// Cells inside the segments of other nets' wires: 1 = a horizontal segment, 2 = a vertical one.
    seg: HashMap<Cell, u8>,
    /// Cells of the part bodies (their bounding boxes).
    bodies: HashSet<Cell>,
}

/// Marks the cells strictly inside the segment `a`-`b` of another net.
pub fn mark_segment(g: &mut Grid, a: [f32; 2], b: [f32; 2]) {
    let (ca, cb) = (cell_of(a), cell_of(b));
    if ca == cb {
        return;
    }
    if ca.0 == cb.0 {
        for y in ca.1.min(cb.1) + 1..ca.1.max(cb.1) {
            *g.seg.entry((ca.0, y)).or_default() |= 2;
        }
    } else if ca.1 == cb.1 {
        for x in ca.0.min(cb.0) + 1..ca.0.max(cb.0) {
            *g.seg.entry((x, ca.1)).or_default() |= 1;
        }
    } else {
        // Not orthogonal: every cell it passes is blocked.
        let n = (ca.0 - cb.0).abs().max((ca.1 - cb.1).abs());
        for k in 0..=n {
            let t = k as f32 / n as f32;
            g.points.insert(cell_of([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]));
        }
    }
}

pub fn build_grid(sheet: &Sheet, ctx: &NetCtx, owner: u32) -> Grid {
    let mut g = Grid::default();
    for (p, net) in &ctx.points {
        if *net != owner {
            g.points.insert(cell_of(*p));
        }
    }
    for (i, w) in sheet.wires.iter().enumerate() {
        let net = ctx.wire_net.get(i).copied().unwrap_or(FRESH);
        if net == owner {
            continue;
        }
        for q in &w.points {
            g.points.insert(cell_of(*q));
        }
        for s in w.points.windows(2) {
            mark_segment(&mut g, s[0], s[1]);
        }
    }
    for j in &sheet.junctions {
        g.points.insert(cell_of(j.pos));
    }
    for port in &sheet.ports {
        g.points.insert(cell_of(port.pos));
    }
    for o in &sheet.off_sheets {
        g.points.insert(cell_of(o.pos));
    }
    for part in &sheet.parts {
        let r = world_bbox(sheet, part);
        let (lo, hi) = ((r.min.x / GRID).ceil() as i32, (r.min.y / GRID).ceil() as i32);
        let (x1, y1) = ((r.max.x / GRID).floor() as i32, (r.max.y / GRID).floor() as i32);
        for x in lo..=x1 {
            for y in hi..=y1 {
                g.bodies.insert((x, y));
            }
        }
    }
    g
}

/// The cells from `from` to `to` (both included) of the cheapest orthogonal route, or None. The first step leaves
/// `from` in direction `dir` (an index into `DIRS`, or `NO_DIR`). Cell `avoid` is never used. `from` may lie in a
/// body (a pin's exit cell); `to` may be an end of the owner's wires but not end on another net's segment.
pub fn search(g: &Grid, from: Cell, to: Cell, dir: u8, avoid: Option<Cell>) -> Option<Vec<Cell>> {
    if g.points.contains(&from) || g.seg.contains_key(&from) || avoid == Some(from) {
        return None;
    }
    // The search box: the two ends plus a margin that grows with their distance (a detour stays near the ends).
    let m = MARGIN + ((from.0 - to.0).abs() + (from.1 - to.1).abs()) / 2;
    let lo = (from.0.min(to.0) - m, from.1.min(to.1) - m);
    let hi = (from.0.max(to.0) + m, from.1.max(to.1) + m);
    let h = |c: Cell| STEP * ((c.0 - to.0).abs() + (c.1 - to.1).abs()) as i64;
    let mut best: HashMap<(Cell, u8), i64> = HashMap::new();
    let mut prev: HashMap<(Cell, u8), (Cell, u8)> = HashMap::new();
    let mut heap = BinaryHeap::new();
    best.insert((from, dir), 0);
    heap.push(Reverse((h(from), 0i64, from, dir)));
    let mut expanded = 0usize;
    while let Some(Reverse((_, cost, cur, d))) = heap.pop() {
        if best.get(&(cur, d)).is_some_and(|&b| cost > b) {
            continue;
        }
        if cur == to {
            let mut cells = vec![cur];
            let mut st = (cur, d);
            while let Some(&p) = prev.get(&st) {
                cells.push(p.0);
                st = p;
            }
            cells.reverse();
            return Some(cells);
        }
        expanded += 1;
        if expanded > MAX_EXPANSIONS {
            return None;
        }
        for (d2, step) in DIRS.iter().enumerate() {
            let d2 = d2 as u8;
            let n = (cur.0 + step.0, cur.1 + step.1);
            if n.0 < lo.0 || n.0 > hi.0 || n.1 < lo.1 || n.1 > hi.1 || Some(n) == avoid {
                continue;
            }
            if n != to && g.points.contains(&n) {
                continue;
            }
            // The end is the owner's own point: a body that covers it does not stop the wire.
            if g.bodies.contains(&n) && n != to {
                continue;
            }
            let sm = g.seg.get(&n).copied().unwrap_or(0);
            if n == to && sm != 0 {
                continue;
            }
            // A move along a segment of another net is never allowed; across one it is (cost).
            let parallel = if d2.is_multiple_of(2) { 1 } else { 2 };
            if sm & parallel != 0 {
                continue;
            }
            let turn = d != NO_DIR && d2 != d;
            if d != NO_DIR && (d2 + 2) % 4 == d {
                continue;
            }
            // No corner on another net's segment.
            if turn && g.seg.contains_key(&cur) {
                continue;
            }
            let mut c = STEP;
            if turn {
                c += BEND;
            }
            if sm != 0 {
                c += CROSS;
            }
            let ng = cost + c;
            let k = (n, d2);
            if best.get(&k).is_none_or(|&b| ng < b) {
                best.insert(k, ng);
                prev.insert(k, (cur, d));
                heap.push(Reverse((ng + h(n), ng, n, d2)));
            }
        }
    }
    None
}

/// The polyline of a cell path: `from`, the corners of the path, `to`.
pub fn corners(cells: &[Cell], from: [f32; 2], to: [f32; 2]) -> Vec<[f32; 2]> {
    let mut out = vec![from];
    for i in 1..cells.len().saturating_sub(1) {
        let before = (cells[i].0 - cells[i - 1].0, cells[i].1 - cells[i - 1].1);
        let after = (cells[i + 1].0 - cells[i].0, cells[i + 1].1 - cells[i].1);
        if before != after {
            out.push(point_of(cells[i]));
        }
    }
    out.push(to);
    out
}

/// Drops the repeated points and the points that lie straight between their neighbours.
pub fn straighten(pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = vec![];
    for q in pts {
        if out.last().is_some_and(|l| same(*l, q)) {
            continue;
        }
        while out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let (d1, d2) = ([b[0] - a[0], b[1] - a[1]], [q[0] - b[0], q[1] - b[1]]);
            let straight = d1[0] * d2[1] - d1[1] * d2[0] == 0.0 && d1[0] * d2[0] + d1[1] * d2[1] > 0.0;
            if !straight {
                break;
            }
            out.pop();
        }
        out.push(q);
    }
    out
}

pub fn polyline_len(pts: &[[f32; 2]]) -> f32 {
    pts.windows(2).map(|s| manhattan(s[0], s[1])).sum()
}

/// A wire from `from` to `to` around the other nets, on the grid: the corners of the route, from `from` to `to`, or
/// None. `to` is a point of the owner net (the net of `to` in `ctx`); the route may not touch any other net. The first
/// step leaves `from` in `ctx.start`'s direction and `ctx.avoid` is not used.
pub fn route(sheet: &Sheet, from: [f32; 2], to: [f32; 2], ctx: &NetCtx) -> Option<Vec<[f32; 2]>> {
    let owner = ctx.owner_of(to).unwrap_or(FRESH - 1);
    let g = build_grid(sheet, ctx, owner);
    let cells = search(&g, cell_of(from), cell_of(to), ctx.start, ctx.avoid)?;
    Some(corners(&cells, from, to))
}

/// Joins the pin of part `part` that moved from `old_tip` to `new_tip` again: the wire that ends on `old_tip` gets a
/// wire from `new_tip` (first a straight step out of the pin), or, when no route fits, a net label of the same name on
/// `new_tip` (with a one-grid stub) and on `old_tip`. Nothing is changed when the pin cannot be joined without touching
/// another net (`PinOutcome::Failed`), so the caller can undo the whole part.
pub fn reroute_pin(sheet: &mut Sheet, part: usize, pad: &str, old_tip: [f32; 2], new_tip: [f32; 2], ctx: &mut NetCtx) -> PinOutcome {
    let owner = match ctx.owner_of(old_tip) {
        Some(o) => o,
        None => ctx.fresh(),
    };
    let Some(dir) = exit_dir(sheet, part, new_tip) else {
        return PinOutcome::Failed;
    };
    if !on_grid(new_tip) || !on_grid(old_tip) {
        return PinOutcome::Failed;
    }
    let step = DIRS[dir as usize];
    let c1 = point_of((cell_of(new_tip).0 + step.0, cell_of(new_tip).1 + step.1));
    let g = build_grid(sheet, ctx, owner);
    if g.points.contains(&cell_of(new_tip)) || g.seg.contains_key(&cell_of(new_tip)) {
        return PinOutcome::Failed;
    }
    // Nothing to join at the old tip: the pin was not connected, so there is nothing to move.
    let joined = sheet.wires.iter().any(|w| wire_on(old_tip, &w.points))
        || sheet.labels.iter().any(|l| same(l.pos, old_tip))
        || sheet.junctions.iter().any(|j| same(j.pos, old_tip))
        || ctx.points.iter().any(|(p, _)| same(*p, old_tip));
    if !joined {
        return PinOutcome::Wired;
    }
    ctx.start = dir;
    ctx.avoid = Some(cell_of(new_tip));
    let path = route(sheet, c1, old_tip, ctx);
    ctx.start = NO_DIR;
    ctx.avoid = None;
    if let Some(path) = path {
        let mut wire = vec![new_tip];
        wire.extend(path);
        let wire = straighten(wire);
        let dist = manhattan(new_tip, old_tip);
        if polyline_len(&wire) <= MAX_DETOUR * dist.max(GRID) {
            sheet.wires.push(Wire {
                points: wire,
                net_no: 0,
                locked: false,
                width: Default::default(),
                color: None,
            });
            ctx.wire_net.push(owner);
            return PinOutcome::Wired;
        }
    }
    // Labels: the stub and both tips must be free of other nets.
    if g.points.contains(&cell_of(c1)) || g.seg.contains_key(&cell_of(c1)) {
        return PinOutcome::Failed;
    }
    let name = match ctx.names.get(&owner).filter(|n| !n.is_empty()) {
        Some(n) => n.clone(),
        None => {
            let base = format!("{}_{}", sheet.parts[part].designator, pad);
            let mut name = base.clone();
            let mut k = 2;
            while ctx.taken.contains(&name) {
                name = format!("{base}_{k}");
                k += 1;
            }
            ctx.taken.insert(name.clone());
            ctx.names.insert(owner, name.clone());
            name
        }
    };
    sheet.wires.push(Wire {
        points: vec![new_tip, c1],
        net_no: 0,
        locked: false,
        width: Default::default(),
        color: None,
    });
    ctx.wire_net.push(owner);
    for at in [new_tip, old_tip] {
        sheet.labels.push(NetLabel {
            pos: at,
            text: name.clone(),
            style: None,
            rot: 0,
            locked: false,
        });
        ctx.points.push((at, owner));
    }
    PinOutcome::Labelled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Part;

    /// A resistor at (100, 100), pins at (80, 100) and (120, 100).
    fn resistor() -> Sheet {
        let part = Part {
            symbol: "Resistor".into(),
            pos: [100.0, 100.0],
            designator: "R1".into(),
            value: "10k".into(),
            ..Default::default()
        };
        let mut s = Sheet {
            parts: vec![part],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    fn ctx_with(old: Vec<(String, [f32; 2], u32)>, wires: Vec<u32>, points: Vec<([f32; 2], u32)>) -> NetCtx {
        NetCtx {
            wire_net: wires,
            points,
            old_pins: old,
            names: HashMap::new(),
            taken: HashSet::new(),
            next: FRESH,
            start: NO_DIR,
            avoid: None,
        }
    }

    fn junction_at(s: &mut Sheet, at: [f32; 2]) {
        s.junctions.push(crate::model::Junction::at(at));
    }

    #[test]
    fn best_offset_snaps_to_the_grid_and_centres_the_pins() {
        // The library pins are at (60, 100) and (140, 100) (twice the pitch); the KiCad pins were at 80 and 120.
        let old = vec![("1".to_string(), [80.0, 100.0]), ("2".to_string(), [120.0, 100.0])];
        let new = vec![("1".to_string(), [60.0, 100.0]), ("2".to_string(), [140.0, 100.0])];
        assert_eq!(best_offset(&old, &new), [0.0, 0.0], "the centres already agree");
        // One pin is 2 units off: the shift goes to the nearest grid step.
        let off = vec![("1".to_string(), [82.0, 100.0]), ("2".to_string(), [122.0, 100.0])];
        assert_eq!(best_offset(&off, &new), [0.0, 0.0]);
        // The old tips are 7 right and 3 down of the new ones: the shift is the nearest step to that.
        let shifted = vec![("1".to_string(), [67.0, 103.0]), ("2".to_string(), [147.0, 103.0])];
        assert_eq!(best_offset(&shifted, &new), [5.0, 5.0]);
        assert_eq!(best_offset(&[], &new), [0.0, 0.0]);
    }

    #[test]
    fn exit_step_points_away_from_the_body() {
        let s = resistor();
        // The pin at (80, 100) is on the left of the body: it leaves to -x (index 2).
        assert_eq!(exit_dir(&s, 0, [80.0, 100.0]), Some(2));
        assert_eq!(exit_dir(&s, 0, [120.0, 100.0]), Some(0));
        assert_eq!(exit_dir(&s, 0, [1.0, 1.0]), None);
    }

    #[test]
    fn a_free_pin_is_wired_with_a_first_straight_step() {
        let mut s = resistor();
        // The wire of net 1 ends on the old tip (60, 100); the pin moved from there to (80, 100), on the body's left.
        s.wires.push(Wire {
            points: vec![[60.0, 100.0], [60.0, 140.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        });
        let mut ctx = ctx_with(vec![("1".into(), [60.0, 100.0], 1)], vec![1], vec![]);
        let out = reroute_pin(&mut s, 0, "1", [60.0, 100.0], [80.0, 100.0], &mut ctx);
        assert_eq!(out, PinOutcome::Wired);
        // The first step (80 to 75) leaves the pin away from the body (-x); the straight run then joins the old tip.
        let wire = s.wires.last().unwrap();
        assert_eq!(wire.points, vec![[80.0, 100.0], [60.0, 100.0]]);
        assert!(s.labels.is_empty());
    }

    #[test]
    fn a_boxed_in_pin_gets_labels_on_both_tips() {
        let mut s = resistor();
        s.wires.push(Wire {
            points: vec![[60.0, 100.0], [60.0, 140.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        });
        // The first step cell (75, 100) is surrounded by junctions of other nets on its other three sides.
        for at in [[70.0, 100.0], [75.0, 95.0], [75.0, 105.0]] {
            junction_at(&mut s, at);
        }
        let mut ctx = ctx_with(vec![("1".into(), [60.0, 100.0], 1)], vec![1], vec![]);
        let out = reroute_pin(&mut s, 0, "1", [60.0, 100.0], [80.0, 100.0], &mut ctx);
        assert_eq!(out, PinOutcome::Labelled);
        assert_eq!(s.labels.len(), 2);
        assert_eq!(s.labels[0].text, s.labels[1].text, "the same name on both tips");
        assert_eq!(s.labels[0].pos, [80.0, 100.0]);
        assert_eq!(s.labels[1].pos, [60.0, 100.0]);
        assert_eq!(s.labels[0].text, "R1_1", "a generated name for a net without a user name");
        assert!(ctx.taken.contains("R1_1"));
    }

    #[test]
    fn a_pin_that_lands_on_another_net_fails() {
        let mut s = resistor();
        s.wires.push(Wire {
            points: vec![[60.0, 100.0], [60.0, 140.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        });
        // Another net's wire runs through the new tip.
        s.wires.push(Wire {
            points: vec![[70.0, 100.0], [90.0, 100.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        });
        let mut ctx = ctx_with(vec![("1".into(), [60.0, 100.0], 1)], vec![1, 2], vec![]);
        let before = s.clone();
        assert_eq!(reroute_pin(&mut s, 0, "1", [60.0, 100.0], [80.0, 100.0], &mut ctx), PinOutcome::Failed);
        assert_eq!(s.wires.len(), before.wires.len(), "nothing added on failure");
        assert!(s.labels.is_empty());
    }

    #[test]
    fn route_crosses_another_net_only_at_right_angles() {
        let mut s = Sheet::default();
        // Another net's wire runs vertically at x = 50, from y = 0 to 200.
        s.wires.push(Wire {
            points: vec![[50.0, 0.0], [50.0, 200.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        });
        let ctx = ctx_with(vec![], vec![2], vec![]);
        // Across it: allowed, one crossing.
        let across = route(&s, [60.0, 100.0], [40.0, 100.0], &ctx).expect("crossing is allowed");
        assert_eq!(across, vec![[60.0, 100.0], [40.0, 100.0]]);
        // Round its end: the route may not run along x = 50 between its ends nor put a corner on it.
        let round = route(&s, [50.0, -10.0], [50.0, 210.0], &ctx).expect("a way around");
        for seg in round.windows(2) {
            if seg[0][0] == 50.0 && seg[1][0] == 50.0 {
                let (lo, hi) = (seg[0][1].min(seg[1][1]), seg[0][1].max(seg[1][1]));
                assert!(hi <= 0.0 || lo >= 200.0, "runs along the wire: {round:?}");
            }
            for p in seg {
                assert!(!(p[0] == 50.0 && p[1] > 0.0 && p[1] < 200.0), "touches the wire: {round:?}");
            }
        }
    }

    #[test]
    fn route_fails_when_boxed_in() {
        let mut s = Sheet::default();
        for at in [[70.0, 100.0], [75.0, 95.0], [75.0, 105.0], [80.0, 100.0]] {
            junction_at(&mut s, at);
        }
        let ctx = ctx_with(vec![], vec![], vec![]);
        assert!(route(&s, [75.0, 100.0], [60.0, 100.0], &ctx).is_none());
    }
}
