//! Shielding: a via fence along a net's tracks, guard traces of a shield net beside them
//! (stitched with vias), and stitching inside an area or a pour that follows its shape (grid or
//! staggered, with an edge offset). Every placed object keeps the clearance rule from other nets'
//! copper, holes and keep-outs, and stays inside the board outline. A `ShieldReport` lists what was
//! made, so `remove_shielding` takes exactly those objects back.
//!
//! Fence vias sit on the offset of each track at `track width / 2 + clearance + via radius`, mitred
//! at corners. Guard traces sit at `track width / 2 + gap + max(via radius, guard width / 2)` and are
//! cut where they would come too close to other copper.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::board::{hdi, planes, pour, stitching};
use crate::model::{BoardItem, Layer, NetId, ObjectProps, Pcb, Track, Via};
use crate::units::{Nm, Pt};

/// Area below which a leftover sliver of a boolean operation is treated as nothing (mm²).
const SLIVER_MM2: f64 = 1e-6;
/// Room kept beyond the clearance rule (nm). The disc polygons used for vias are slightly larger
/// than true discs, so a placement that only just meets the rule would be refused without it.
const MARGIN: f64 = 20_000.0;
/// Extra gap demanded above the clearance rule (nm). Circles in the copper model are polygons that
/// lie up to the arc tolerance (5 um) inside the true circle; this keeps a placed via clear of the
/// rule under that approximation.
const CLEAR_TOL: f64 = 10_000.0;
/// Sampling step of the guard search along an offset line (nm).
const GUARD_STEP: f64 = 50_000.0;
/// Bisection steps that bring a guard end to the edge of its clear run.
const BISECT: usize = 24;
/// Most candidate positions one call may test (a guard against a pitch that is too fine).
const MAX_CANDIDATES: f64 = 1_000_000.0;

/// Via pattern of a stitching area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pattern {
    /// Rows and columns on the pitch.
    #[default]
    Grid,
    /// Triangular: every other row is shifted by half a pitch; rows are `pitch * sqrt(3) / 2` apart.
    Staggered,
}

/// The copper a fence or a guard follows.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Every track of this net.
    Net(NetId),
    /// These track indices (into `Pcb::tracks`).
    Tracks(Vec<usize>),
}

/// The area a stitching call fills.
#[derive(Clone, Debug, PartialEq)]
pub enum Area {
    /// The whole board, inset by the board outline clearance.
    Board,
    /// A polygon in board nm.
    Outline(Vec<Pt>),
    /// A pour, by index into `Pcb::pours`; its copper is filled afresh and must belong to the shield net.
    Pour(usize),
}

/// What a shielding call made. Keep it: `remove_shielding` takes the same objects back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShieldReport {
    pub shield: NetId,
    /// Centres of the vias made (board nm).
    pub vias: Vec<Pt>,
    /// Points of the guard tracks made (board nm).
    pub tracks: Vec<Vec<Pt>>,
    /// Candidate positions refused by the clearance, outline, keep-out or plane rules.
    pub rejected: usize,
}

/// Parameters of a fence, a guard or a stitching call.
#[derive(Clone, Debug, PartialEq)]
pub struct ShieldOpts {
    pub shield: NetId,
    /// Spacing of the vias along the copper.
    pub pitch: Nm,
    pub via_dia: Nm,
    pub via_hole: Nm,
    /// Fence only: vias only where the shield net has copper (a pour or a plane) under them on every
    /// copper layer, so that each via connects to it.
    pub require_plane: bool,
    /// Guard only: copper gap between a guard and the tracks beside it (default: the clearance rule).
    pub gap: Option<Nm>,
    /// Guard only: width of the guard tracks (default: the shield net's preferred width).
    pub width: Option<Nm>,
    /// Least gap from a placed via to every other object: the copper of other nets (the clearance rule wins when it
    /// asks for more), holes, and the tracks, pads and vias of the shield net itself (the stitching dialog's Default
    /// Via/Pad Clearance). None = the clearance rules only, and the shield net's own copper is not avoided.
    pub min_clear: Option<Nm>,
}

/// A copper or hole object that a shield via must keep its distance from.
struct Obstacle {
    shape: Shape,
    /// Minimum distance from a via's disc. Zero means a keep-out: no overlap at all.
    clearance: Nm,
    bb: [f64; 4],
}

/// What the placements of one call must respect.
struct Field {
    via_props: ObjectProps,
    /// Where a disc must lie: the board inset by its edge clearance, within the call's area.
    allowed: Shape,
    allowed_bb: [f64; 4],
    obstacles: Vec<Obstacle>,
    max_clearance: f64,
    /// Shield copper on each copper layer, when vias need a plane or pour under them.
    cover: Vec<Shape>,
    via_r: f64,
    spacing: f64,
    /// Centres of shield vias: those already on the board and those placed by this call.
    centres: Vec<[f64; 2]>,
    span: (Layer, Layer),
}

fn to_pt(c: [f64; 2]) -> Pt {
    [Nm(c[0].round() as i64), Nm(c[1].round() as i64)]
}

fn to_f(p: Pt) -> [f64; 2] {
    [p[0].0 as f64, p[1].0 as f64]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn near(a: [f64; 4], b: [f64; 4], margin: f64) -> bool {
    a[0] - margin <= b[2] && b[0] - margin <= a[2] && a[1] - margin <= b[3] && b[1] - margin <= a[3]
}

fn push_obstacle(out: &mut Vec<Obstacle>, shape: Shape, clearance: Nm) {
    if shape.is_empty() {
        return;
    }
    let bb = stitching::bbox(&shape);
    out.push(Obstacle { shape, clearance, bb });
}

/// Props of the shield net (its name and class; no layer).
fn shield_props(pcb: &Pcb, net: NetId) -> ObjectProps {
    match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

/// A through via of the shield net at `pos`.
fn make_via(pos: Pt, dia: Nm, hole: Nm, shield: NetId, span: (Layer, Layer)) -> Via {
    Via {
        pos,
        dia,
        hole,
        net: shield,
        from: span.0,
        to: span.1,
        ..Default::default()
    }
}

fn check_opts(pcb: &Pcb, o: &ShieldOpts) -> Result<(), String> {
    if pcb.net(o.shield).is_none() {
        return Err("No such shield net".into());
    }
    if o.pitch.0 <= 0 || o.via_dia.0 <= 0 || o.via_hole.0 <= 0 {
        return Err("The pitch, via diameter and via hole must be above zero".into());
    }
    if o.via_hole >= o.via_dia {
        return Err("The hole must be smaller than the via diameter".into());
    }
    if o.width.is_some_and(|w| w.0 <= 0) || o.gap.is_some_and(|g| g.0 < 0) {
        return Err("The guard width must be above zero and the gap at least zero".into());
    }
    Ok(())
}

/// Indices of the tracks a fence or guard follows (tracks of the shield net itself are skipped).
fn source_tracks(pcb: &Pcb, src: &Source, shield: NetId) -> Result<Vec<usize>, String> {
    let v: Vec<usize> = match src {
        Source::Net(n) => {
            if *n == shield {
                return Err("The shield net must differ from the net being shielded".into());
            }
            pcb.tracks.iter().enumerate().filter(|(_, t)| t.net == *n).map(|(i, _)| i).collect()
        }
        Source::Tracks(v) => v.iter().copied().filter(|&i| i < pcb.tracks.len() && pcb.tracks[i].net != shield).collect(),
    };
    if v.is_empty() {
        return Err("No tracks to shield: the net has no tracks, or the track indices are not valid".into());
    }
    Ok(v)
}

impl Field {
    fn new(pcb: &Pcb, opts: &ShieldOpts, area: &Shape, require_plane: bool) -> Result<Field, String> {
        let shield = opts.shield;
        let via_props = shield_props(pcb, shield);
        // The clearance of an obstacle: the rule's, or the least gap of the call when that is larger.
        let raise = |c: Nm| opts.min_clear.map_or(c, |m| Nm(c.0.max(m.0)));
        let board = geom2d::board_shape(pcb);
        if board.is_empty() {
            return Err("The board has no outline".into());
        }
        let edge = pcb.rules.board_outline_clearance(&ObjectProps::default());
        let allowed = geom2d::intersection(&geom2d::offset(&board, Nm(-edge.0)), area);
        if allowed.is_empty() {
            return Err("Nothing is left to shield inside the board and the area".into());
        }
        let copper = pcb.stackup.copper_layers();

        // Copper of the other nets on every copper layer.
        let mut obstacles = Vec::new();
        for item in geom2d::all_items(pcb) {
            if stitching::net_of(pcb, item) == shield {
                continue;
            }
            let mut shape: Shape = Vec::new();
            for &l in &copper {
                shape.extend(geom2d::item_shape(pcb, item, l));
            }
            let clearance = raise(pcb.rules.clearance(&via_props, &pcb.item_props(item)));
            push_obstacle(&mut obstacles, shape, clearance);
        }
        // With a least gap: the shield net's own tracks, pads and vias are kept at it too (pours, fills, regions and
        // arcs of the net are where the vias belong).
        if let Some(mc) = opts.min_clear {
            for item in geom2d::all_items(pcb) {
                if stitching::net_of(pcb, item) != shield || !matches!(item, BoardItem::Pad { .. } | BoardItem::TrackSeg { .. } | BoardItem::Via(_)) {
                    continue;
                }
                let mut shape: Shape = Vec::new();
                for &l in &copper {
                    shape.extend(geom2d::item_shape(pcb, item, l));
                }
                push_obstacle(&mut obstacles, shape, Nm(mc.0.max(1)));
            }
        }
        // Filled pours of other nets.
        for (i, p) in pcb.pours.iter().enumerate() {
            if p.net == shield {
                continue;
            }
            let shape = geom2d::item_shape(pcb, BoardItem::Pour(i), p.layer);
            let props = match pcb.net(p.net) {
                Some(n) => ObjectProps {
                    net: Some(n.name.clone()),
                    net_classes: n.all_classes().map(str::to_string).collect(),
                    layer: Some(p.layer),
                    ..Default::default()
                },
                None => ObjectProps {
                    layer: Some(p.layer),
                    ..Default::default()
                },
            };
            let clearance = raise(pcb.rules.clearance(&via_props, &props));
            push_obstacle(&mut obstacles, shape, clearance);
        }
        // Holes of every net, the shield net's own vias included: the via's copper keeps the clearance from the drill
        // (and from a mechanical hole's keep-out ring), and the via's drill keeps the hole-to-hole gap. The distance is
        // measured from the via's copper, so the hole-to-hole gap becomes `h2h - (pad radius - drill radius)`.
        let hole_clearance = raise(pcb.rules.clearance(&via_props, &ObjectProps::default()));
        let h2h = pcb.rules.hole_to_hole(&via_props, &ObjectProps::default()).0 as f64;
        let ring = (opts.via_dia.0 - opts.via_hole.0) as f64 / 2.0;
        let drill_gap = Nm((h2h - ring).max(0.0).ceil() as i64);
        for h in stitching::holes(pcb) {
            // Without a least gap (fences, guards) the shield net's own vias are only spaced by `spacing`: a guard
            // track of the net may run up to them.
            if opts.min_clear.is_none() && h.via.is_some_and(|i| pcb.vias[i].net == shield) {
                continue;
            }
            let c = Nm(hole_clearance.0.max(drill_gap.0).max(h.keepout.0).max(1));
            push_obstacle(&mut obstacles, h.shape, c);
        }
        // Keep-outs that forbid vias or tracks: no overlap at all.
        for k in &pcb.keepouts {
            if !(k.rules.vias || k.rules.tracks) || k.outline.len() < 3 {
                continue;
            }
            if k.layer.is_some_and(|l| !l.is_copper()) {
                continue;
            }
            let shape = vec![Polygon {
                outer: k.outline.clone(),
                holes: vec![],
            }];
            push_obstacle(&mut obstacles, shape, Nm::ZERO);
        }
        let max_clearance = obstacles.iter().map(|o| o.clearance.0 as f64).fold(0.0, f64::max);

        let (from, to) = hdi::through_span(&pcb.stackup);
        if !hdi::is_defined_span(&pcb.stackup, from, to) {
            return Err("The stack-up has no drill pair for a through via".into());
        }

        let mut cover = Vec::new();
        if require_plane {
            for &l in &copper {
                let mut s: Shape = Vec::new();
                for (i, p) in pcb.pours.iter().enumerate() {
                    if p.net == shield && p.layer == l {
                        s.extend(pour::poly_shape(&pour::fill(pcb, i)));
                    }
                }
                for (n, sh) in planes::plane_copper(pcb, l) {
                    if n == shield {
                        s.extend(sh);
                    }
                }
                cover.push(geom2d::union(&s, &Vec::new()));
            }
        }

        let via_r = opts.via_dia.0 as f64 / 2.0;
        let via_via = raise(pcb.rules.clearance(&via_props, &via_props)).0 as f64;
        let centres = pcb.vias.iter().filter(|v| v.net == shield).map(|v| to_f(v.pos)).collect();
        Ok(Field {
            via_props,
            allowed_bb: stitching::bbox(&allowed),
            allowed,
            obstacles,
            max_clearance,
            cover,
            via_r,
            spacing: 2.0 * via_r + via_via + MARGIN,
            centres,
            span: (from, to),
        })
    }

    /// Whether a disc of radius `r` (nm) at `c` lies in the allowed area and keeps the clearance
    /// from every obstacle.
    fn disc_clear(&self, c: [f64; 2], r: f64) -> bool {
        let bb = [c[0] - r, c[1] - r, c[0] + r, c[1] + r];
        let ab = self.allowed_bb;
        if bb[0] < ab[0] || bb[1] < ab[1] || bb[2] > ab[2] || bb[3] > ab[3] {
            return false;
        }
        let d = stitching::disc(c, r);
        if geom2d::area_mm2(&geom2d::difference(&d, &self.allowed)) > SLIVER_MM2 {
            return false;
        }
        // The prefilter box is padded: the disc polygon is slightly larger than the circle.
        let pad = r + MARGIN;
        let bb_f = [c[0] - pad, c[1] - pad, c[0] + pad, c[1] + pad];
        for o in &self.obstacles {
            if !near(bb_f, o.bb, self.max_clearance) {
                continue;
            }
            if o.clearance.0 <= 0 {
                if geom2d::area_mm2(&geom2d::intersection(&d, &o.shape)) > SLIVER_MM2 {
                    return false;
                }
            } else {
                let (gap, _, _) = geom2d::distance(&d, &o.shape);
                if (gap.0 as f64) < o.clearance.0 as f64 + CLEAR_TOL {
                    return false;
                }
            }
        }
        true
    }

    /// Places a shield via centred at `c` when it fits: clear of the other shield vias, of the
    /// obstacles, inside the area and (when required) over shield copper on every layer.
    fn try_via(&mut self, c: [f64; 2]) -> bool {
        if self.centres.iter().any(|q| dist(*q, c) < self.spacing) {
            return false;
        }
        if !self.disc_clear(c, self.via_r) {
            return false;
        }
        if !self.cover.is_empty() {
            // The via must touch shield copper on every copper layer (its ring connects to the plane).
            let d = stitching::disc(c, self.via_r);
            if self.cover.iter().any(|cv| geom2d::area_mm2(&geom2d::intersection(&d, cv)) <= SLIVER_MM2) {
                return false;
            }
        }
        self.centres.push(c);
        true
    }
}

/// The points without repeats (points closer than 1 nm to the one before are merged).
fn clean(pts: &[Pt]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for p in pts {
        let q = to_f(*p);
        if out.last().is_none_or(|l| dist(*l, q) >= 1.0) {
            out.push(q);
        }
    }
    out
}

/// The polyline `pts` moved `d` nm to its `side` (+1 left, -1 right) with mitred corners. The
/// points must be clean (at least two, no repeats).
fn offset_line(pts: &[[f64; 2]], side: f64, d: f64) -> Vec<[f64; 2]> {
    let n = pts.len();
    let normal = |i: usize| {
        let (p, q) = (pts[i], pts[i + 1]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len = dx.hypot(dy);
        [-dy / len, dx / len]
    };
    (0..n)
        .map(|i| {
            let m = if i == 0 {
                normal(0)
            } else if i == n - 1 {
                normal(n - 2)
            } else {
                let a = normal(i - 1);
                let b = normal(i);
                let c = a[0] * b[0] + a[1] * b[1];
                if 1.0 + c < 1e-9 {
                    a
                } else {
                    let m = [(a[0] + b[0]) / (1.0 + c), (a[1] + b[1]) / (1.0 + c)];
                    // A very sharp corner would give a far-away miter: keep the plain normal.
                    if m[0].hypot(m[1]) > 4.0 {
                        a
                    } else {
                        m
                    }
                }
            };
            [pts[i][0] + side * d * m[0], pts[i][1] + side * d * m[1]]
        })
        .collect()
}

/// Arc length at each point of a polyline (first is 0).
fn cumulative(line: &[[f64; 2]]) -> Vec<f64> {
    let mut c = vec![0.0];
    for w in line.windows(2) {
        let last = *c.last().unwrap_or(&0.0);
        c.push(last + dist(w[0], w[1]));
    }
    c
}

/// The point at arc length `s` of a polyline (clamped to its ends).
fn point_at(line: &[[f64; 2]], cum: &[f64], s: f64) -> [f64; 2] {
    let n = line.len();
    for i in 0..n - 1 {
        if s <= cum[i + 1] {
            let span = cum[i + 1] - cum[i];
            let t = if span > 0.0 { ((s - cum[i]) / span).clamp(0.0, 1.0) } else { 0.0 };
            return [line[i][0] + (line[i + 1][0] - line[i][0]) * t, line[i][1] + (line[i + 1][1] - line[i][1]) * t];
        }
    }
    line[n - 1]
}

/// The part of a polyline between arc lengths `a` and `b`, with its corners inside.
fn sub_line(line: &[[f64; 2]], cum: &[f64], a: f64, b: f64) -> Vec<[f64; 2]> {
    let mut out = vec![point_at(line, cum, a)];
    for i in 1..line.len() - 1 {
        if cum[i] > a && cum[i] < b {
            out.push(line[i]);
        }
    }
    out.push(point_at(line, cum, b));
    out
}

/// Vias for a fence: along each side of each track, at the corners and every `pitch`.
pub fn via_fence(pcb: &mut Pcb, src: &Source, opts: &ShieldOpts) -> Result<ShieldReport, String> {
    check_opts(pcb, opts)?;
    let tracks = source_tracks(pcb, src, opts.shield)?;
    let board = geom2d::board_shape(pcb);
    let mut f = Field::new(pcb, opts, &board, opts.require_plane)?;
    let mut rep = ShieldReport {
        shield: opts.shield,
        ..Default::default()
    };
    let pitch = opts.pitch.0 as f64;
    for ti in tracks {
        let t = &pcb.tracks[ti];
        let pts = clean(&t.points);
        if pts.len() < 2 {
            continue;
        }
        let tp = pcb.item_props(BoardItem::TrackSeg { track: ti, seg: 0 });
        let clr = pcb.rules.clearance(&f.via_props, &tp).0 as f64;
        let d = t.width.0 as f64 / 2.0 + clr + f.via_r + MARGIN;
        for side in [1.0, -1.0] {
            let line = offset_line(&pts, side, d);
            let cum = cumulative(&line);
            let len = cum[cum.len() - 1];
            // Corners first, so that they keep their place; then the pitch along the line.
            let mut at: Vec<f64> = cum[1..cum.len() - 1].to_vec();
            let mut s = 0.0;
            while s < len {
                at.push(s);
                s += pitch;
            }
            at.push(len);
            for s in at {
                let c = point_at(&line, &cum, s);
                if f.try_via(c) {
                    rep.vias.push(to_pt(c));
                } else {
                    rep.rejected += 1;
                }
            }
        }
    }
    let (from, to) = f.span;
    for p in &rep.vias {
        pcb.vias.push(make_via(*p, opts.via_dia, opts.via_hole, opts.shield, (from, to)));
    }
    Ok(rep)
}

/// Where a guard stays clear of the other copper: runs of the offset line (arc lengths) whose
/// disc of radius `rc` lies clear, each end refined to the edge of its run.
fn clear_runs(f: &Field, line: &[[f64; 2]], cum: &[f64], rc: f64) -> Vec<(f64, f64)> {
    let len = cum[cum.len() - 1];
    let mut ss: Vec<f64> = (0..).map(|k| k as f64 * GUARD_STEP).take_while(|s| *s < len).collect();
    ss.push(len);
    let ok: Vec<bool> = ss.iter().map(|&s| f.disc_clear(point_at(line, cum, s), rc)).collect();
    // Bisection between a clear arc length and a blocked one: the clear end, next to the edge.
    let refine = |good: f64, bad: f64| {
        let (mut g, mut b) = (good, bad);
        for _ in 0..BISECT {
            let m = 0.5 * (g + b);
            if f.disc_clear(point_at(line, cum, m), rc) {
                g = m;
            } else {
                b = m;
            }
        }
        g
    };
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    for k in 0..=ss.len() {
        let good = k < ss.len() && ok[k];
        match (good, start) {
            (true, None) => start = Some(k),
            (false, Some(s0)) => {
                let a = if s0 == 0 { 0.0 } else { refine(ss[s0], ss[s0 - 1]) };
                let b = if k >= ss.len() { len } else { refine(ss[k - 1], ss[k]) };
                runs.push((a, b));
                start = None;
            }
            _ => {}
        }
    }
    runs
}

/// Guard traces: on each side of each track, a track of the shield net at a gap, cut where it would
/// meet other copper, and stitched with vias every `pitch`.
pub fn guard_traces(pcb: &mut Pcb, src: &Source, opts: &ShieldOpts) -> Result<ShieldReport, String> {
    check_opts(pcb, opts)?;
    let tracks = source_tracks(pcb, src, opts.shield)?;
    let board = geom2d::board_shape(pcb);
    let mut f = Field::new(pcb, opts, &board, false)?;
    let shield_props = f.via_props.clone();
    let gw = opts.width.unwrap_or_else(|| pcb.rules.width(&shield_props).1);
    let rc = f.via_r.max(gw.0 as f64 / 2.0);
    let pitch = opts.pitch.0 as f64;
    let mut rep = ShieldReport {
        shield: opts.shield,
        ..Default::default()
    };
    let mut guards: Vec<Track> = Vec::new();
    for ti in tracks {
        let t = &pcb.tracks[ti];
        let pts = clean(&t.points);
        if pts.len() < 2 {
            continue;
        }
        let tp = pcb.item_props(BoardItem::TrackSeg { track: ti, seg: 0 });
        let clr = pcb.rules.clearance(&f.via_props, &tp).0 as f64;
        // The gap is measured from the copper of the track, so it is never below the rule.
        let gap = match opts.gap {
            Some(g) => (g.0 as f64).max(clr + MARGIN),
            None => clr + MARGIN,
        };
        let d = t.width.0 as f64 / 2.0 + gap + rc;
        for side in [1.0, -1.0] {
            let line = offset_line(&pts, side, d);
            let cum = cumulative(&line);
            for (a, b) in clear_runs(&f, &line, &cum, rc) {
                if b - a < pitch {
                    continue;
                }
                let points: Vec<Pt> = sub_line(&line, &cum, a, b).into_iter().map(to_pt).collect();
                guards.push(Track {
                    locked: false,
                    layer: t.layer,
                    width: gw,
                    points: points.clone(),
                    net: opts.shield,
                });
                rep.tracks.push(points);
                let mut s = a;
                while s <= b {
                    let c = point_at(&line, &cum, s);
                    if f.try_via(c) {
                        rep.vias.push(to_pt(c));
                    } else {
                        rep.rejected += 1;
                    }
                    s += pitch;
                }
            }
        }
    }
    pcb.tracks.extend(guards);
    let (from, to) = f.span;
    for p in &rep.vias {
        pcb.vias.push(make_via(*p, opts.via_dia, opts.via_hole, opts.shield, (from, to)));
    }
    Ok(rep)
}

/// Stitches an area (the whole board, a polygon, or a pour's copper) with vias of the shield net.
/// The vias stay `edge` inside the area's outline and keep the clearance rules. `Pattern::Staggered`
/// shifts every other row by half a pitch.
pub fn stitch_area(pcb: &mut Pcb, opts: &ShieldOpts, area: &Area, pattern: Pattern, edge: Nm) -> Result<ShieldReport, String> {
    stitch_area_from(pcb, opts, area, pattern, edge, [Nm::ZERO, Nm::ZERO])
}

/// `stitch_area` with the lattice starting at `origin` (board nm) instead of the board origin: the
/// Offset X / Y of the stitching dialog. The first row and the first column sit on the origin.
pub fn stitch_area_from(pcb: &mut Pcb, opts: &ShieldOpts, area: &Area, pattern: Pattern, edge: Nm, origin: Pt) -> Result<ShieldReport, String> {
    let region = area_region(pcb, opts, area, edge)?;
    let mut f = Field::new(pcb, opts, &region, false)?;
    let p = opts.pitch.0 as f64;
    let (dy, shift) = match pattern {
        Pattern::Grid => (p, 0.0),
        Pattern::Staggered => (p * 3f64.sqrt() / 2.0, p / 2.0),
    };
    let ab = f.allowed_bb;
    let rows = (ab[3] - ab[1]) / dy + 2.0;
    let cols = (ab[2] - ab[0]) / p + 2.0;
    if rows * cols > MAX_CANDIDATES {
        return Err("The pitch is too fine for this area".into());
    }
    let mut rep = ShieldReport {
        shield: opts.shield,
        ..Default::default()
    };
    let (ox, oy) = (origin[0].0 as f64, origin[1].0 as f64);
    let y0 = ((ab[1] - oy) / dy).floor() as i64;
    let y1 = ((ab[3] - oy) / dy).ceil() as i64;
    for iy in y0..=y1 {
        let y = iy as f64 * dy + oy;
        let off = if pattern == Pattern::Staggered && iy.rem_euclid(2) == 1 { shift } else { 0.0 };
        let x0 = ((ab[0] - ox - off) / p).floor() as i64;
        let x1 = ((ab[2] - ox - off) / p).ceil() as i64;
        for ix in x0..=x1 {
            let c = [ix as f64 * p + off + ox, y];
            if f.try_via(c) {
                rep.vias.push(to_pt(c));
            } else {
                rep.rejected += 1;
            }
        }
    }
    let (from, to) = f.span;
    for p in &rep.vias {
        pcb.vias.push(make_via(*p, opts.via_dia, opts.via_hole, opts.shield, (from, to)));
    }
    Ok(rep)
}

/// Stitches an area at exactly the given points (board nm): each point keeps a via when the via fits there (inside the
/// area `edge` in from its outline and inside the board, clear of every object by its clearance); a point that does not
/// fit is dropped, never moved. The points are tried in the order given.
pub fn stitch_at(pcb: &mut Pcb, opts: &ShieldOpts, area: &Area, edge: Nm, points: &[[f64; 2]]) -> Result<ShieldReport, String> {
    let region = area_region(pcb, opts, area, edge)?;
    let mut f = Field::new(pcb, opts, &region, false)?;
    if points.len() as f64 > MAX_CANDIDATES {
        return Err("The pitch is too fine for this area".into());
    }
    let mut rep = ShieldReport {
        shield: opts.shield,
        ..Default::default()
    };
    for &c in points {
        if f.try_via(c) {
            rep.vias.push(to_pt(c));
        } else {
            rep.rejected += 1;
        }
    }
    let (from, to) = f.span;
    for p in &rep.vias {
        pcb.vias.push(make_via(*p, opts.via_dia, opts.via_hole, opts.shield, (from, to)));
    }
    Ok(rep)
}

/// Where the copper of a stitching via may not go inside an area (board nm), as two shapes: the band along the
/// area's outline (`edge` wide, and the board edge clearance where the board edge crosses the area), and the zones
/// round every object inside the area, each grown by the clearance a via keeps from it (tracks, pads, vias, other-net
/// copper, holes and keep-outs: the obstacles `stitch_at` checks). Both are clipped to the area.
pub fn keepaway(pcb: &Pcb, opts: &ShieldOpts, outline: &[Pt], edge: Nm) -> Result<(Shape, Shape), String> {
    let area = Area::Outline(outline.to_vec());
    let region = area_region(pcb, opts, &area, edge)?;
    let f = Field::new(pcb, opts, &region, false)?;
    let ring: Shape = vec![Polygon {
        outer: outline.to_vec(),
        holes: vec![],
    }];
    let band = geom2d::difference(&ring, &f.allowed);
    let ab = f.allowed_bb;
    let mut grown: Shape = Vec::new();
    for o in &f.obstacles {
        if !near(ab, o.bb, o.clearance.0 as f64) {
            continue;
        }
        if o.clearance.0 > 0 {
            grown.extend(geom2d::offset(&o.shape, o.clearance));
        } else {
            grown.extend(o.shape.iter().cloned());
        }
    }
    let zones = geom2d::intersection(&geom2d::union(&grown, &Vec::new()), &f.allowed);
    Ok((band, zones))
}

/// The shape a stitching call fills: the area, `edge` in from its outline.
fn area_region(pcb: &Pcb, opts: &ShieldOpts, area: &Area, edge: Nm) -> Result<Shape, String> {
    check_opts(pcb, opts)?;
    if edge.0 < 0 {
        return Err("The edge offset must be zero or more".into());
    }
    let region: Shape = match area {
        Area::Board => geom2d::board_shape(pcb),
        Area::Outline(pts) => {
            if pts.len() < 3 {
                return Err("An area needs at least three points".into());
            }
            vec![Polygon {
                outer: pts.clone(),
                holes: vec![],
            }]
        }
        Area::Pour(i) => {
            let Some(p) = pcb.pours.get(*i) else {
                return Err(format!("No pour number {i}"));
            };
            if p.net != opts.shield {
                return Err("The pour belongs to another net than the shield net".into());
            }
            let s = pour::poly_shape(&pour::fill(pcb, *i));
            if s.is_empty() {
                return Err("The pour has no copper: fill the pours first".into());
            }
            s
        }
    };
    let region = if edge.0 > 0 { geom2d::offset(&region, Nm(-edge.0)) } else { region };
    if region.is_empty() {
        return Err("The area is too small for the edge offset".into());
    }
    Ok(region)
}

/// Takes back what a shielding call made: the vias at the recorded centres and the guard tracks
/// with the recorded points, when they still have the shield net. Returns (vias, tracks) removed.
pub fn remove_shielding(pcb: &mut Pcb, rep: &ShieldReport) -> (usize, usize) {
    let same = |a: Pt, b: Pt| (a[0].0 - b[0].0).abs() <= 1 && (a[1].0 - b[1].0).abs() <= 1;
    let vias_before = pcb.vias.len();
    pcb.vias.retain(|v| !(v.net == rep.shield && rep.vias.iter().any(|p| same(*p, v.pos))));
    let tracks_before = pcb.tracks.len();
    pcb.tracks.retain(|t| {
        let listed = rep
            .tracks
            .iter()
            .any(|pts| pts.len() == t.points.len() && pts.iter().zip(&t.points).all(|(a, b)| same(*a, *b)));
        !(t.net == rep.shield && listed)
    });
    (vias_before - pcb.vias.len(), tracks_before - pcb.tracks.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::{Pour, Track};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        dist(p, [a[0] + dx * t, a[1] + dy * t])
    }

    /// Distance in mm from a point (nm, as `to_f` gives) to a polyline of board points.
    fn polyline_dist(p: [f64; 2], pts: &[Pt]) -> f64 {
        pts.windows(2).map(|w| seg_dist(p, to_f(w[0]), to_f(w[1]))).fold(f64::MAX, f64::min) / 1e6
    }

    /// Board 80 x 60 mm with a GND and a SIG net.
    fn board() -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        let gnd = pcb.add_net("GND", "Default");
        let sig = pcb.add_net("SIG", "Default");
        (pcb, gnd, sig)
    }

    fn opts(shield: NetId, pitch_mm: f64) -> ShieldOpts {
        ShieldOpts {
            shield,
            pitch: Nm::from_mm(pitch_mm),
            via_dia: Nm::from_mm(0.8),
            via_hole: Nm::from_mm(0.4),
            require_plane: false,
            gap: None,
            width: None,
            min_clear: None,
        }
    }

    fn clearance_errors(pcb: &Pcb) -> Vec<String> {
        drc::run(
            pcb,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        )
        .into_iter()
        .map(|v| v.message)
        .collect()
    }

    fn track(layer: Layer, w: f64, pts: Vec<Pt>, net: NetId) -> Track {
        Track {
            locked: false,
            layer,
            width: Nm::from_mm(w),
            points: pts,
            net,
        }
    }

    #[test]
    fn fence_follows_an_l_shaped_track() {
        let (mut pcb, gnd, sig) = board();
        let pts = vec![mm(20.0, 10.0), mm(40.0, 10.0), mm(40.0, 30.0)];
        pcb.tracks.push(track(Layer::Top, 0.25, pts.clone(), sig));
        let rep = via_fence(&mut pcb, &Source::Net(sig), &opts(gnd, 2.0)).unwrap();
        // Both sides of a 40 mm L with a 2 mm pitch: about 20 per side.
        assert!(rep.vias.len() >= 30, "only {} vias", rep.vias.len());
        assert_eq!(pcb.vias.len(), rep.vias.len());
        // Offset: track half width 0.125 + clearance 0.2 + via radius 0.4 + margin 0.02 = 0.745 mm.
        // Corners are mitred, so an outer corner may sit further out (up to sqrt 2 times), never closer.
        let d = 0.125 + 0.2 + 0.4 + 0.02;
        for v in &pcb.vias {
            assert_eq!(v.net, gnd);
            let dd = polyline_dist(to_f(v.pos), &pts);
            assert!(dd >= d - 0.002 && dd <= d * 1.5, "via at {:?} is {dd} mm from the track", v.pos);
        }
        // Both sides of the horizontal arm.
        assert!(pcb.vias.iter().any(|v| v.pos[1].mm64() > 10.5));
        assert!(pcb.vias.iter().any(|v| v.pos[1].mm64() < 9.5));
        // Neighbouring fence vias keep the spacing (2 x radius + clearance).
        for (i, a) in pcb.vias.iter().enumerate() {
            for b in &pcb.vias[i + 1..] {
                assert!(dist(to_f(a.pos), to_f(b.pos)) >= (0.8 + 0.2 - 0.001) * 1e6);
            }
        }
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
    }

    #[test]
    fn fence_stays_inside_the_board() {
        let (mut pcb, gnd, sig) = board();
        // A track along the board edge: the fence on the outside would leave the board.
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(10.0, 0.6), mm(60.0, 0.6)], sig));
        let rep = via_fence(&mut pcb, &Source::Net(sig), &opts(gnd, 2.0)).unwrap();
        assert!(rep.rejected > 0);
        for v in &pcb.vias {
            assert!(v.pos[1].mm64() >= 0.5, "via outside the board edge margin: {:?}", v.pos);
        }
    }

    #[test]
    fn fence_needs_a_plane_when_asked() {
        let (mut pcb, gnd, sig) = board();
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(20.0, 30.0), mm(60.0, 30.0)], sig));
        let mut o = opts(gnd, 2.0);
        o.require_plane = true;
        let none = via_fence(&mut pcb, &Source::Net(sig), &o).unwrap();
        assert!(none.vias.is_empty());
        assert!(none.rejected > 0);
        // GND pours on both copper layers, covering the board: now the fence is placed.
        for layer in [Layer::Top, Layer::Bottom] {
            pcb.pours.push(Pour {
                locked: false,
                fill_mode: crate::model::PourFill::Solid,
                pad_connect: crate::model::PadConnect::Rule,
                name: format!("GND {layer:?}"),
                layer,
                net: gnd,
                outline: vec![mm(0.0, 0.0), mm(80.0, 0.0), mm(80.0, 60.0), mm(0.0, 60.0)],
                priority: 0,
                remove_dead: false,
                remove_islands: false,
                min_area_mm2: 0.0,
                filled: vec![],
            });
        }
        crate::board::pour::fill_all(&mut pcb);
        let some = via_fence(&mut pcb, &Source::Net(sig), &o).unwrap();
        assert!(some.vias.len() > 10, "{}", some.vias.len());
    }

    #[test]
    fn guard_traces_keep_their_gap_and_stop_before_other_copper() {
        let (mut pcb, gnd, sig) = board();
        let out = pcb.add_net("OUT", "Default");
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(10.0, 30.0), mm(70.0, 30.0)], sig));
        // A track of another net crosses both guard lines at x = 55.
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(55.0, 20.0), mm(55.0, 45.0)], out));
        let rep = guard_traces(&mut pcb, &Source::Net(sig), &opts(gnd, 2.0)).unwrap();
        // Each side is cut by the crossing: two guard tracks per side.
        assert!(rep.tracks.len() >= 4, "{} guard tracks", rep.tracks.len());
        assert!(!rep.vias.is_empty());
        // Guard centrelines: 0.125 + gap 0.22 + max(via radius 0.4, guard half width) = 0.745 mm.
        let d = 0.125 + 0.2 + 0.02 + 0.4;
        let sig_line = [mm(10.0, 30.0), mm(70.0, 30.0)];
        for g in &rep.tracks {
            for p in g {
                let dd = polyline_dist(to_f(*p), &sig_line);
                assert!((dd - d).abs() < 0.002, "guard point {dd} mm from the track");
                // Not across the other net's track (x = 55 +- 0.6 mm).
                assert!((p[0].mm64() - 55.0).abs() > 0.6, "guard point across OUT: {:?}", p);
            }
        }
        assert!(clearance_errors(&pcb).is_empty(), "{:?}", clearance_errors(&pcb));
    }

    #[test]
    fn guard_gap_parameter_moves_the_guard() {
        let (mut pcb, gnd, sig) = board();
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(10.0, 30.0), mm(70.0, 30.0)], sig));
        let mut o = opts(gnd, 2.0);
        o.gap = Some(Nm::from_mm(0.5));
        let rep = guard_traces(&mut pcb, &Source::Net(sig), &o).unwrap();
        assert_eq!(rep.tracks.len(), 2);
        // 0.125 + 0.5 + 0.4 = 1.025 mm.
        for g in &rep.tracks {
            for p in g {
                let dd = polyline_dist(to_f(*p), &[mm(10.0, 30.0), mm(70.0, 30.0)]);
                assert!((dd - 1.025).abs() < 0.002, "{dd}");
            }
        }
    }

    #[test]
    fn pour_shaped_stitching_stays_inside_the_pour() {
        let (mut pcb, gnd, _) = board();
        // An L-shaped GND pour on Top: the notch at the top right is empty copper.
        let l = vec![mm(5.0, 5.0), mm(75.0, 5.0), mm(75.0, 25.0), mm(40.0, 25.0), mm(40.0, 55.0), mm(5.0, 55.0)];
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: gnd,
            outline: l,
            priority: 0,
            remove_dead: false,
            remove_islands: false,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        crate::board::pour::fill_all(&mut pcb);
        let filled = crate::board::pour::poly_shape(&pcb.pours[0].filled);
        let edge = 0.5;
        let rep = stitch_area(&mut pcb, &opts(gnd, 3.0), &Area::Pour(0), Pattern::Grid, Nm::from_mm(edge)).unwrap();
        assert!(rep.vias.len() > 20, "{}", rep.vias.len());
        let r = 0.4;
        for v in &pcb.vias {
            // The via with the edge offset around it lies in the pour copper.
            let grown = stitching::disc(to_f(v.pos), (r + edge - 0.01) * 1e6);
            let outside = geom2d::area_mm2(&geom2d::difference(&grown, &filled));
            assert!(outside < 1e-6, "via {:?} leaves the pour by {outside} mm2", v.pos);
        }
        // Both arms of the L are stitched, and nothing lands in the notch.
        assert!(pcb.vias.iter().any(|v| v.pos[0].mm64() > 45.0 && v.pos[1].mm64() < 20.0));
        assert!(pcb.vias.iter().any(|v| v.pos[0].mm64() < 35.0 && v.pos[1].mm64() > 30.0));
        assert!(!pcb.vias.iter().any(|v| v.pos[0].mm64() > 42.0 && v.pos[1].mm64() > 27.0));
        assert!(clearance_errors(&pcb).is_empty());
    }

    #[test]
    fn staggered_rows_are_shifted_by_half_a_pitch() {
        let (mut pcb, gnd, _) = board();
        let square = vec![mm(10.0, 10.0), mm(30.0, 10.0), mm(30.0, 30.0), mm(10.0, 30.0)];
        let grid = stitch_area(&mut pcb, &opts(gnd, 2.0), &Area::Outline(square.clone()), Pattern::Grid, Nm::ZERO).unwrap();
        pcb.vias.clear();
        let stag = stitch_area(&mut pcb, &opts(gnd, 2.0), &Area::Outline(square), Pattern::Staggered, Nm::ZERO).unwrap();
        assert!(stag.vias.len() >= grid.vias.len(), "{} vs {}", stag.vias.len(), grid.vias.len());
        let frac = |x: f64| {
            let m = x.rem_euclid(2.0);
            m.min(2.0 - m)
        };
        // Grid columns sit on multiples of the pitch; staggered rows also use half-pitch columns.
        assert!(grid.vias.iter().all(|p| frac(p[0].mm64()) < 0.01));
        assert!(stag.vias.iter().any(|p| (frac(p[0].mm64()) - 1.0).abs() < 0.01));
    }

    #[test]
    fn removal_takes_back_exactly_what_was_made() {
        let (mut pcb, gnd, sig) = board();
        let before = pcb.clone();
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(10.0, 30.0), mm(70.0, 30.0)], sig));
        let base_tracks = pcb.tracks.len();
        let base_vias = pcb.vias.len();
        let fence = via_fence(&mut pcb, &Source::Net(sig), &opts(gnd, 2.0)).unwrap();
        let guard = guard_traces(&mut pcb, &Source::Net(sig), &opts(gnd, 2.0)).unwrap();
        assert!(!fence.vias.is_empty() && !guard.tracks.is_empty());
        let (v, t) = remove_shielding(&mut pcb, &fence);
        assert_eq!((v, t), (fence.vias.len(), 0));
        let (v2, t2) = remove_shielding(&mut pcb, &guard);
        assert_eq!(v2, guard.vias.len());
        assert_eq!(t2, guard.tracks.len());
        assert_eq!(pcb.vias.len(), base_vias);
        assert_eq!(pcb.tracks.len(), base_tracks);
        assert_eq!(pcb.tracks[0].net, sig);
        let _ = before;
    }

    #[test]
    fn bad_input_is_refused() {
        let (mut pcb, gnd, sig) = board();
        pcb.tracks.push(track(Layer::Top, 0.25, vec![mm(10.0, 30.0), mm(70.0, 30.0)], sig));
        assert!(via_fence(&mut pcb, &Source::Net(gnd), &opts(gnd, 2.0)).is_err());
        assert!(via_fence(&mut pcb, &Source::Net(sig), &opts(gnd, 0.0)).is_err());
        assert!(via_fence(&mut pcb, &Source::Tracks(vec![9]), &opts(gnd, 2.0)).is_err());
        let mut o = opts(gnd, 2.0);
        o.via_hole = Nm::from_mm(0.9);
        assert!(via_fence(&mut pcb, &Source::Net(sig), &o).is_err());
        assert!(stitch_area(&mut pcb, &opts(gnd, 2.0), &Area::Outline(vec![mm(0.0, 0.0)]), Pattern::Grid, Nm::ZERO).is_err());
        assert!(pcb.vias.is_empty());
    }
}
