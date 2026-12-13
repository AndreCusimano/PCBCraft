//! Automatic placement by simulated annealing: `auto_place2`.
//!
//! Start: the connectivity clusters of `placement::auto_place` (the unselected parts are put back
//! where they were). Components assigned to a room that sit outside it are moved to the best spot
//! inside it, or frozen where they are when no spot exists. Then the movable components are
//! annealed. The cost, in millimetres:
//! - HPWL of every net (half the perimeter of the box round its pads, the usual estimate of the
//!   ratsnest length);
//! - `W_OVERLAP` per mm² of courtyard overlap, inflated by the component clearance (the smallest
//!   enabled `ComponentClearance` rule, 0.25 mm without one);
//! - `W_OUTSIDE` per courtyard sample point (corners and edge middles) off the board.
//!
//! Moves: shift (a range that shrinks as the temperature falls), turn to 0/90/180/270 (when
//! `rotate`), change side (when `both_sides`), exchange two components. A move that takes a room
//! member outside its room is refused. Locked footprints and unselected ones are fixed obstacles.
//!
//! The random numbers come from a seeded xorshift, so a run with an iteration limit (and no time
//! limit) is repeatable. A time limit stops the run early, which may give a different result on
//! another machine; the report says when it happened.

use crate::board::placement;
use crate::model::{Footprint, NetId, Pcb, RuleKind};
use crate::units::{Nm, Pt};
use std::collections::BTreeMap;

/// Clearance used when the board has no enabled `ComponentClearance` rule.
pub const DEFAULT_CLEARANCE_MM: f64 = 0.25;
const ROTATIONS: [f64; 4] = [0.0, 90.0, 180.0, 270.0];
/// Millimetres of wire cost per mm² of inflated courtyard overlap.
const W_OVERLAP: f64 = 20.0;
/// Millimetres of cost per courtyard sample point off the board (high: a part hanging over the edge
/// is a fault, not a trade-off).
const W_OUTSIDE: f64 = 20.0;
/// Fixed part of the overlap cost (mm²) for any clearance violation.
const VIOLATION_MM2: f64 = 0.05;
const T_START: f64 = 2.0;
const T_END: f64 = 0.02;

/// Options of `auto_place2`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceOpts {
    /// Seed of the random numbers (the same seed and inputs give the same result).
    pub seed: u64,
    /// Annealing moves (after the start). Default 60 000.
    pub iterations: u64,
    /// Stop after this many milliseconds, whatever the iteration count. None = no time limit.
    pub time_limit_ms: Option<u64>,
    /// Designators that may move; None = every unlocked component.
    pub designators: Option<Vec<String>>,
    /// Allow turns to 0/90/180/270 degrees.
    pub rotate: bool,
    /// Allow moving components to the other side.
    pub both_sides: bool,
    /// Courtyard gap in mm; None = the board's component clearance rule.
    pub gap_mm: Option<f64>,
}

impl Default for PlaceOpts {
    fn default() -> Self {
        PlaceOpts {
            seed: 1,
            iterations: 60_000,
            time_limit_ms: None,
            designators: None,
            rotate: true,
            both_sides: false,
            gap_mm: None,
        }
    }
}

/// What `auto_place2` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaceReport {
    /// Components that were allowed to move.
    pub movable: usize,
    /// Room members that could not be put inside their room; they stay where they were.
    pub frozen: Vec<String>,
    /// Total ratsnest length (HPWL, mm) before and after.
    pub before_mm: f64,
    pub after_mm: f64,
    pub moved: usize,
    pub rotated: usize,
    pub flipped: usize,
    /// Pairs of courtyards (one of them movable) still closer than the clearance.
    pub overlaps: usize,
    /// Movable components with a courtyard point off the board.
    pub outside: usize,
    /// Annealing moves made.
    pub iterations: u64,
    pub stopped_by_time: bool,
    pub clearance_mm: f64,
}

/// The component clearance of the board: the smallest enabled `ComponentClearance` rule of its own
/// rules, or `DEFAULT_CLEARANCE_MM`.
pub fn clearance_mm(pcb: &Pcb) -> f64 {
    pcb.rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match r.kind {
            RuleKind::ComponentClearance { min } => Some(min.mm64()),
            _ => None,
        })
        .fold(None, |acc: Option<f64>, v| Some(acc.map_or(v, |a| a.min(v))))
        .unwrap_or(DEFAULT_CLEARANCE_MM)
}

/// Deterministic xorshift generator.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        let s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
        Rng(s | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A number in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Position and side of a footprint, in millimetres and degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub rot: f64,
    pub bottom: bool,
}

impl Pose {
    fn of(f: &Footprint) -> Pose {
        Pose {
            x: f.pos[0].mm64(),
            y: f.pos[1].mm64(),
            rot: f.rot_deg as f64,
            bottom: f.bottom,
        }
    }

    /// A footprint-frame point in board millimetres: mirror for the bottom side, then turn, then move
    /// (the convention of `pcb::geom::fx` and `placement::courtyard_box`).
    pub fn map(&self, l: [f64; 2]) -> [f64; 2] {
        let x = if self.bottom { -l[0] } else { l[0] };
        let (s, c) = self.rot.to_radians().sin_cos();
        [self.x + x * c - l[1] * s, self.y + x * s + l[1] * c]
    }
}

/// Board-frame points of a footprint pad: (pad number, position).
fn pad_points(pcb: &Pcb, f: &Footprint) -> Vec<(NetId, [f64; 2])> {
    let Some(def) = pcb.def_of(f) else {
        return vec![];
    };
    f.pad_nets
        .iter()
        .filter(|(_, net)| !net.is_none())
        .filter_map(|(num, net)| def.pads.iter().find(|p| p.number == *num).map(|p| (*net, [p.pos[0].mm64(), p.pos[1].mm64()])))
        .collect()
}

fn hpwl(pts: &[[f64; 2]]) -> f64 {
    if pts.len() < 2 {
        return 0.0;
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (hi[0] - lo[0]) + (hi[1] - lo[1])
}

/// Total ratsnest length of the board in mm: the HPWL of every net with two or more pads.
pub fn wirelength_mm(pcb: &Pcb) -> f64 {
    let mut nets: BTreeMap<NetId, Vec<[f64; 2]>> = BTreeMap::new();
    for f in &pcb.footprints {
        let pose = Pose::of(f);
        for (net, l) in pad_points(pcb, f) {
            nets.entry(net).or_default().push(pose.map(l));
        }
    }
    nets.values().map(|v| hpwl(v)).sum()
}

/// Polygon as f64 millimetre points.
fn poly_mm(p: &[Pt]) -> Vec<[f64; 2]> {
    p.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect()
}

/// Ray-casting point-in-polygon test (edges count as either side).
fn inside(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut c = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

/// Corners and edge middles of a box `[min x, min y, max x, max y]`.
fn samples(b: &[f64; 4]) -> [[f64; 2]; 8] {
    let [x0, y0, x1, y1] = *b;
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [mx, y0], [x1, my], [mx, y1], [x0, my]]
}

/// Overlap of two boxes inflated by `gap`, in mm² (0 when they are at least `gap` apart). Any
/// violation costs at least `VIOLATION_MM2`, so the annealer never keeps a sliver of overlap just
/// for a shorter wire.
fn overlap(a: &[f64; 4], b: &[f64; 4], gap: f64) -> f64 {
    let ox = a[2].min(b[2]) - a[0].max(b[0]) + gap;
    let oy = a[3].min(b[3]) - a[1].max(b[1]) + gap;
    if ox > 0.0 && oy > 0.0 {
        ox * oy + VIOLATION_MM2
    } else {
        0.0
    }
}

/// The annealing state: one entry per footprint of the board (fixed ones included).
struct Model {
    comps: Vec<Comp>,
    /// Per net: (footprint index, footprint-frame pad position).
    net_pins: Vec<Vec<(usize, [f64; 2])>>,
    rooms: Vec<Vec<[f64; 2]>>,
    board: Vec<[f64; 2]>,
    gap: f64,
    /// Largest board side, mm.
    extent: f64,
}

struct Comp {
    pose: Pose,
    movable: bool,
    room: Option<usize>,
    /// Courtyard in the footprint frame: min x, min y, max x, max y.
    bx: [f64; 4],
    /// Indices of the nets with a pad on this footprint.
    nets: Vec<usize>,
}

impl Model {
    fn new(pcb: &Pcb, gap: f64, movable: &[bool], room_of: &[Option<usize>], rooms: Vec<Vec<[f64; 2]>>) -> Model {
        let mut slot: BTreeMap<NetId, usize> = BTreeMap::new();
        let mut net_pins: Vec<Vec<(usize, [f64; 2])>> = Vec::new();
        let mut comps = Vec::with_capacity(pcb.footprints.len());
        for (i, f) in pcb.footprints.iter().enumerate() {
            let bx = match pcb.def_of(f) {
                Some(d) => {
                    let [a, b] = d.courtyard_box();
                    [
                        a[0].mm64().min(b[0].mm64()),
                        a[1].mm64().min(b[1].mm64()),
                        a[0].mm64().max(b[0].mm64()),
                        a[1].mm64().max(b[1].mm64()),
                    ]
                }
                None => [0.0; 4],
            };
            let mut nets: Vec<usize> = Vec::new();
            for (net, l) in pad_points(pcb, f) {
                let s = *slot.entry(net).or_insert_with(|| {
                    net_pins.push(Vec::new());
                    net_pins.len() - 1
                });
                net_pins[s].push((i, l));
                if !nets.contains(&s) {
                    nets.push(s);
                }
            }
            comps.push(Comp {
                pose: Pose::of(f),
                movable: movable[i],
                room: room_of[i],
                bx,
                nets,
            });
        }
        let board = poly_mm(&pcb.board_polygon());
        let (w, h) = pcb.board_size();
        Model {
            comps,
            net_pins,
            rooms,
            board,
            gap,
            extent: w.mm64().max(h.mm64()).max(1.0),
        }
    }

    fn box_at(&self, i: usize) -> [f64; 4] {
        let c = &self.comps[i];
        let [x0, y0, x1, y1] = c.bx;
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for l in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
            let p = c.pose.map(l);
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        [lo[0], lo[1], hi[0], hi[1]]
    }

    fn net_len(&self, n: usize) -> f64 {
        let pts: Vec<[f64; 2]> = self.net_pins[n].iter().map(|(i, l)| self.comps[*i].pose.map(*l)).collect();
        hpwl(&pts)
    }

    /// Courtyard sample points off the board.
    fn outside(&self, b: &[f64; 4]) -> usize {
        samples(b).iter().filter(|p| !inside(&self.board, **p)).count()
    }

    fn room_ok(&self, i: usize) -> bool {
        match self.comps[i].room {
            None => true,
            Some(r) => {
                let b = self.box_at(i);
                samples(&b).iter().all(|p| inside(&self.rooms[r], *p))
            }
        }
    }

    /// Cost of the terms that depend on the components of `set`: their nets, their courtyards
    /// against every other courtyard (a pair inside `set` counted once), and their board edge.
    fn terms(&self, set: &[usize]) -> f64 {
        let mut total = 0.0;
        let mut nets: Vec<usize> = Vec::new();
        for &c in set {
            for &n in &self.comps[c].nets {
                if !nets.contains(&n) {
                    nets.push(n);
                    total += self.net_len(n);
                }
            }
        }
        for &c in set {
            let bc = self.box_at(c);
            total += W_OUTSIDE * self.outside(&bc) as f64;
            for j in 0..self.comps.len() {
                if j == c || (j < c && set.contains(&j)) {
                    continue;
                }
                total += W_OVERLAP * overlap(&bc, &self.box_at(j), self.gap);
            }
        }
        total
    }
}

/// Puts the room members that sit outside their room on the best spot inside it (the grid search
/// keeps the room rule; the cost decides among the spots). Returns false when no spot exists.
fn relocate_into_room(m: &mut Model, i: usize, rotate: bool) -> bool {
    let Some(r) = m.comps[i].room else {
        return true;
    };
    let poly = m.rooms[r].clone();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &poly {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let step = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 40.0).max(0.25);
    let start = m.comps[i].pose;
    let rots: Vec<f64> = if rotate { ROTATIONS.to_vec() } else { vec![start.rot] };
    let mut best: Option<(f64, Pose)> = None;
    let mut y = lo[1];
    while y <= hi[1] {
        let mut x = lo[0];
        while x <= hi[0] {
            for &rot in &rots {
                m.comps[i].pose = Pose {
                    x,
                    y,
                    rot,
                    bottom: start.bottom,
                };
                if m.room_ok(i) {
                    let cost = m.terms(&[i]);
                    if best.is_none_or(|(b, _)| cost < b) {
                        best = Some((cost, m.comps[i].pose));
                    }
                }
            }
            x += step;
        }
        y += step;
    }
    match best {
        Some((_, p)) => {
            m.comps[i].pose = p;
            true
        }
        None => {
            m.comps[i].pose = start;
            false
        }
    }
}

/// Simulated annealing over the movable components. Returns (moves made, stopped by time).
fn anneal(m: &mut Model, movable: &[usize], opts: &PlaceOpts, started: std::time::Instant) -> (u64, bool) {
    if movable.is_empty() {
        return (0, false);
    }
    let mut rng = Rng::new(opts.seed);
    let mut cur = m.terms(movable);
    let mut best = cur;
    let mut best_pose: Vec<Pose> = movable.iter().map(|&i| m.comps[i].pose).collect();
    let r0 = m.extent * 0.5;
    let mut done = 0;
    let mut stopped = false;
    for it in 0..opts.iterations {
        if it % 512 == 0 {
            if let Some(ms) = opts.time_limit_ms {
                if started.elapsed().as_millis() as u64 >= ms {
                    stopped = true;
                    break;
                }
            }
        }
        done = it + 1;
        let frac = it as f64 / opts.iterations.max(1) as f64;
        let temp = T_START * (T_END / T_START).powf(frac);
        let range = (r0 * temp / T_START).max(0.05);
        let c = movable[rng.below(movable.len())];
        let pick = rng.unit();
        // 0 = shift, 1 = turn, 2 = side, 3 = exchange with another movable part.
        let kind = if pick < 0.6 {
            0
        } else if pick < 0.75 && opts.rotate {
            1
        } else if pick < 0.8 && opts.both_sides {
            2
        } else if movable.len() >= 2 && pick >= 0.8 {
            3
        } else {
            0
        };
        let other = if kind == 3 {
            let mut d = movable[rng.below(movable.len())];
            while d == c {
                d = movable[rng.below(movable.len())];
            }
            Some(d)
        } else {
            None
        };
        let set: Vec<usize> = match other {
            Some(d) => vec![c, d],
            None => vec![c],
        };
        let saved: Vec<Pose> = set.iter().map(|&s| m.comps[s].pose).collect();
        let before = m.terms(&set);
        match kind {
            0 => {
                let p = &mut m.comps[c].pose;
                p.x += (rng.unit() * 2.0 - 1.0) * range;
                p.y += (rng.unit() * 2.0 - 1.0) * range;
            }
            1 => m.comps[c].pose.rot = ROTATIONS[rng.below(4)],
            2 => m.comps[c].pose.bottom = !m.comps[c].pose.bottom,
            _ => {
                let d = other.unwrap_or(c);
                let (pc, pd) = (m.comps[c].pose, m.comps[d].pose);
                m.comps[c].pose.x = pd.x;
                m.comps[c].pose.y = pd.y;
                m.comps[d].pose.x = pc.x;
                m.comps[d].pose.y = pc.y;
            }
        }
        if !set.iter().all(|&s| m.room_ok(s)) {
            for (s, p) in set.iter().zip(&saved) {
                m.comps[*s].pose = *p;
            }
            continue;
        }
        let delta = m.terms(&set) - before;
        if delta <= 0.0 || rng.unit() < (-delta / temp).exp() {
            cur += delta;
            if cur < best - 1e-9 {
                best = cur;
                best_pose = movable.iter().map(|&i| m.comps[i].pose).collect();
            }
        } else {
            for (s, p) in set.iter().zip(&saved) {
                m.comps[*s].pose = *p;
            }
        }
    }
    for (&i, p) in movable.iter().zip(best_pose) {
        m.comps[i].pose = p;
    }
    (done, stopped)
}

/// Anneals the movable components of `pcb` (see the module notes). The board keeps the result;
/// one undo step is the caller's job (the MCP tool goes through the edit helper).
pub fn auto_place2(pcb: &mut Pcb, opts: &PlaceOpts) -> PlaceReport {
    let started = std::time::Instant::now();
    let gap = opts.gap_mm.unwrap_or_else(|| clearance_mm(pcb)).max(0.0);
    let n = pcb.footprints.len();
    let selected: Vec<bool> = pcb
        .footprints
        .iter()
        .map(|f| {
            !f.locked
                && opts
                    .designators
                    .as_ref()
                    .is_none_or(|d| d.iter().any(|x| x.eq_ignore_ascii_case(&f.designator)))
        })
        .collect();
    let mut report = PlaceReport {
        movable: selected.iter().filter(|&&s| s).count(),
        clearance_mm: gap,
        ..Default::default()
    };
    report.before_mm = wirelength_mm(pcb);
    let orig: Vec<(Pt, f32, bool)> = pcb.footprints.iter().map(|f| (f.pos, f.rot_deg, f.bottom)).collect();
    if report.movable == 0 {
        report.after_mm = report.before_mm;
        return report;
    }

    // Start: connectivity clusters (the unselected parts go back where they were).
    placement::auto_place(pcb, None, gap);
    for i in 0..n {
        if !selected[i] {
            let f = &mut pcb.footprints[i];
            (f.pos, f.rot_deg, f.bottom) = orig[i];
        }
    }

    // Rooms: the polygon of each room and the first room each footprint belongs to.
    let rooms: Vec<Vec<[f64; 2]>> = pcb
        .rooms
        .iter()
        .map(|r| if r.outline.len() >= 3 { poly_mm(&r.outline) } else { vec![] })
        .collect();
    let room_of: Vec<Option<usize>> = pcb
        .footprints
        .iter()
        .map(|f| pcb.rooms.iter().position(|r| r.outline.len() >= 3 && r.components.contains(&f.uid)))
        .collect();
    let rooms_ok: Vec<Vec<[f64; 2]>> = rooms;
    let mut m = Model::new(pcb, gap, &selected, &room_of, rooms_ok);

    let mut frozen = vec![false; n];
    for i in 0..n {
        if selected[i] && !m.room_ok(i) && !relocate_into_room(&mut m, i, opts.rotate) {
            frozen[i] = true;
            report.frozen.push(pcb.footprints[i].designator.clone());
            m.comps[i].movable = false;
            m.comps[i].pose = Pose {
                x: orig[i].0[0].mm64(),
                y: orig[i].0[1].mm64(),
                rot: orig[i].1 as f64,
                bottom: orig[i].2,
            };
        }
    }

    let movable: Vec<usize> = (0..n).filter(|&i| selected[i] && !frozen[i]).collect();
    let (moves, stopped) = anneal(&mut m, &movable, opts, started);
    report.iterations = moves;
    report.stopped_by_time = stopped;

    // Write back: movable parts take their new pose, frozen ones keep theirs.
    for i in 0..n {
        if !selected[i] {
            continue;
        }
        let f = &mut pcb.footprints[i];
        if frozen[i] {
            (f.pos, f.rot_deg, f.bottom) = orig[i];
            continue;
        }
        let p = m.comps[i].pose;
        f.pos = [Nm::from_mm(p.x), Nm::from_mm(p.y)];
        f.rot_deg = p.rot.rem_euclid(360.0) as f32;
        f.bottom = p.bottom;
        if f.pos != orig[i].0 {
            report.moved += 1;
        }
        if (f.rot_deg - orig[i].1).abs() > 1e-3 {
            report.rotated += 1;
        }
        if f.bottom != orig[i].2 {
            report.flipped += 1;
        }
    }

    // Final counts with the board as it now is.
    for i in 0..n {
        if !selected[i] {
            continue;
        }
        let bi = m.box_at_pose(i, pcb.footprints[i].pos, pcb.footprints[i].rot_deg, pcb.footprints[i].bottom);
        if m.outside(&bi) > 0 {
            report.outside += 1;
        }
        for (j, &sel_j) in selected.iter().enumerate() {
            if j == i || (j < i && sel_j) {
                continue;
            }
            let bj = m.box_at(j);
            if overlap(&bi, &bj, gap) > 0.0 {
                report.overlaps += 1;
            }
        }
    }
    report.after_mm = wirelength_mm(pcb);
    report
}

impl Model {
    /// The box of footprint `i` at the given board pose (used after the write-back, when the board
    /// holds the final positions).
    fn box_at_pose(&self, i: usize, pos: Pt, rot: f32, bottom: bool) -> [f64; 4] {
        let pose = Pose {
            x: pos[0].mm64(),
            y: pos[1].mm64(),
            rot: rot as f64,
            bottom,
        };
        let [x0, y0, x1, y1] = self.comps[i].bx;
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for l in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
            let p = pose.map(l);
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        [lo[0], lo[1], hi[0], hi[1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, Room};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Spreads the footprints of `pcb` over the board with the seeded generator (a shuffled start).
    fn shuffle(pcb: &mut Pcb, seed: u64) {
        let mut rng = Rng::new(seed);
        let (lo, _) = pcb.board_bounds().unwrap_or_default();
        let (w, h) = pcb.board_size();
        for (i, f) in pcb.footprints.iter_mut().enumerate() {
            if f.locked {
                continue;
            }
            f.pos = [lo[0] + mm(2.0 + rng.unit() * (w.mm64() - 4.0)), lo[1] + mm(2.0 + rng.unit() * (h.mm64() - 4.0))];
            f.rot_deg = if i % 3 == 0 { 90.0 } else { 0.0 };
        }
    }

    fn quick(seed: u64) -> PlaceOpts {
        PlaceOpts {
            seed,
            iterations: 30_000,
            ..PlaceOpts::default()
        }
    }

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let (mut a, mut b) = (Rng::new(5), Rng::new(5));
        for _ in 0..100 {
            assert_eq!(a.next(), b.next());
        }
        let mut r = Rng::new(9);
        for _ in 0..1000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u));
        }
    }

    #[test]
    fn annealing_reduces_wirelength_on_a_shuffled_demo() {
        let mut pcb = demo_pcb();
        // Demo nets: the demo board has no nets, so give it some: each switch to the timer, the
        // resistors and capacitors to the header, pairwise.
        // Nets joining pairs of parts (pad 1 of each), so there is something to shorten.
        let pairs: [(usize, usize); 10] = [(0, 4), (1, 4), (2, 4), (3, 4), (4, 5), (6, 8), (7, 9), (8, 4), (9, 5), (10, 6)];
        for (k, (a, b)) in pairs.into_iter().enumerate() {
            let net = pcb.add_net(&format!("N{k}"), crate::model::NetClass::DEFAULT);
            pcb.footprints[a].pad_nets.push(("1".into(), net));
            pcb.footprints[b].pad_nets.push(("1".into(), net));
        }
        shuffle(&mut pcb, 3);
        let before = wirelength_mm(&pcb);
        let report = auto_place2(&mut pcb, &quick(7));
        assert_eq!(report.before_mm, before);
        assert!(report.after_mm < before * 0.8, "before {before:.1} after {:.1}", report.after_mm);
        assert_eq!(report.after_mm, wirelength_mm(&pcb));
        assert!(report.overlaps == 0, "overlaps left: {}", report.overlaps);
        assert_eq!(report.outside, 0);
        assert!(report.iterations > 0 && !report.stopped_by_time);
    }

    #[test]
    fn same_seed_same_result() {
        let mut a = demo_pcb();
        let mut b = demo_pcb();
        shuffle(&mut a, 11);
        shuffle(&mut b, 11);
        let ra = auto_place2(&mut a, &quick(4));
        let rb = auto_place2(&mut b, &quick(4));
        assert_eq!(ra, rb);
        assert_eq!(
            a.footprints.iter().map(|f| f.pos).collect::<Vec<_>>(),
            b.footprints.iter().map(|f| f.pos).collect::<Vec<_>>()
        );
    }

    #[test]
    fn locked_parts_never_move() {
        let mut pcb = demo_pcb();
        shuffle(&mut pcb, 2);
        let locked_before: Vec<(String, Pt, f32, bool)> = pcb
            .footprints
            .iter()
            .filter(|f| f.designator == "U1" || f.designator == "SW1")
            .map(|f| (f.designator.clone(), f.pos, f.rot_deg, f.bottom))
            .collect();
        for f in pcb.footprints.iter_mut().filter(|f| f.designator == "U1" || f.designator == "SW1") {
            f.locked = true;
        }
        let opts = PlaceOpts { both_sides: true, ..quick(3) };
        let report = auto_place2(&mut pcb, &opts);
        assert!(report.frozen.is_empty());
        for (des, pos, rot, bottom) in locked_before {
            let f = pcb.footprints.iter().find(|f| f.designator == des).unwrap();
            assert_eq!((f.pos, f.rot_deg, f.bottom), (pos, rot, bottom), "{des} moved");
        }
        // Unselected parts are fixed too.
        let mut only = demo_pcb();
        shuffle(&mut only, 2);
        let r8 = only.footprints.iter().find(|f| f.designator == "R1").unwrap().pos;
        let opts = PlaceOpts {
            designators: Some(vec!["C1".into(), "C2".into()]),
            ..quick(3)
        };
        auto_place2(&mut only, &opts);
        assert_eq!(only.footprints.iter().find(|f| f.designator == "R1").unwrap().pos, r8);
    }

    #[test]
    fn room_members_stay_inside_their_room() {
        let mut pcb = demo_pcb();
        for (i, f) in pcb.footprints.iter_mut().enumerate() {
            f.uid = 100 + i as u64;
        }
        let members: Vec<u64> = pcb
            .footprints
            .iter()
            .filter(|f| ["R1", "R2", "C1"].contains(&f.designator.as_str()))
            .map(|f| f.uid)
            .collect();
        let outline = vec![[mm(2.0), mm(40.0)], [mm(30.0), mm(40.0)], [mm(30.0), mm(60.0)], [mm(2.0), mm(60.0)]];
        pcb.rooms.push(Room {
            locked: false,
            name: "Analog".into(),
            bottom: false,
            outline: outline.clone(),
            components: members,
            sheet: String::new(),
        });
        shuffle(&mut pcb, 5);
        let report = auto_place2(&mut pcb, &quick(8));
        assert!(report.frozen.is_empty(), "frozen: {:?}", report.frozen);
        let poly = poly_mm(&outline);
        let m = Model::new(
            &pcb,
            DEFAULT_CLEARANCE_MM,
            &vec![false; pcb.footprints.len()],
            &vec![None; pcb.footprints.len()],
            vec![],
        );
        for d in ["R1", "R2", "C1"] {
            let i = pcb.footprints.iter().position(|f| f.designator == d).unwrap();
            let b = m.box_at_pose(i, pcb.footprints[i].pos, pcb.footprints[i].rot_deg, pcb.footprints[i].bottom);
            for p in samples(&b) {
                assert!(inside(&poly, p), "{d} sample {p:?} outside the room: {b:?}");
            }
        }
    }

    #[test]
    fn clearance_comes_from_the_board_rule() {
        let mut pcb = demo_pcb();
        assert_eq!(clearance_mm(&pcb), 0.25);
        for r in pcb.rules.rules.iter_mut() {
            if let RuleKind::ComponentClearance { min } = &mut r.kind {
                *min = mm(0.5);
            }
        }
        assert_eq!(clearance_mm(&pcb), 0.5);
    }

    #[test]
    fn empty_selection_only_reports() {
        let mut pcb = demo_pcb();
        let before: Vec<Pt> = pcb.footprints.iter().map(|f| f.pos).collect();
        let opts = PlaceOpts {
            designators: Some(vec!["NOPE".into()]),
            ..quick(1)
        };
        let r = auto_place2(&mut pcb, &opts);
        assert_eq!(r.movable, 0);
        assert_eq!(r.before_mm, r.after_mm);
        assert_eq!(pcb.footprints.iter().map(|f| f.pos).collect::<Vec<_>>(), before);
    }
}
