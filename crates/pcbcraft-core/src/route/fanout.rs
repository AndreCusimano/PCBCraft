//! Fanout: escape copper from the pads of a component to the inner layers and planes.
//!
//! - `fanout_component`: every netted SMD pad gets a dogbone (a short stub from the pad to a via,
//!   pushed out along a direction), a via in the pad (`via_in_pad`), or, on a plane net, a via alone
//!   (the via reaches the plane; no stub).
//! - `bga_escape`: ball grids. Outer rows leave on the surface layer, straight out (ring 0) or
//!   sideways into the channel between two balls and then out (ring 1), with no via. Other balls
//!   dogbone diagonally into the via channels between balls. With `via_in_pad` every ball gets a
//!   via at its centre.
//!
//! Every new object is checked against the copper of other nets with `walk::Field`, which uses the
//! Clearance rule of the board; the field is rebuilt for each pad, so later pads see earlier vias.
//! Pads that get nothing are reported with the reason. Directions are in the footprint's own frame
//! (mirrored and turned into the board frame by `pad_world`).

use crate::board::{geom2d, hdi, planes};
use crate::model::{BoardItem, DrillPair, Footprint, FootprintDef, Layer, NetId, PadLayers, Pcb, Stackup, Track, Via, ViaFill};
use crate::route::auto::pad_world;
use crate::route::request_for;
use crate::route::walk::{net_props, Field};
use crate::units::{Nm, Pt};

/// Pitch below which a ball array is "fine pitch" (mm).
pub const FINE_PITCH_MM: f64 = 0.65;
/// Gap between a pad edge and the via of a dogbone (mm), and the step when a via does not fit (mm).
/// The gap is the mask gap: the field skips the pad's own copper, so a dogbone via must keep the
/// mask sliver from its own pad as well.
const GAP_MM: f64 = MASK_GAP_MM;
const STEP_MM: f64 = 0.1;
/// How many steps further out a dogbone via may be placed before the pad is given up.
const STEPS: usize = 6;
/// Copper gap a via keeps from other nets' copper (mm). A mask sliver of 0.1 mm between a via and a pad
/// needs about 0.25 mm of copper gap (the mask openings grow 0.05 mm each side), so a via is checked
/// with this gap when the Clearance rule is smaller. Tracks keep the rule's clearance (they have no
/// mask opening of their own).
const MASK_GAP_MM: f64 = 0.25;
/// Smallest pad extent used for placing a via (mm).
const MIN_EXT_MM: f64 = 0.05;
/// Two frame coordinates closer than this are the same row or column (mm).
const TOL_MM: f64 = 1e-3;

/// Which way the vias of a component's pads point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Away from the component centre.
    #[default]
    Out,
    /// Towards the component centre.
    In,
    /// Out for the pads in even positions of the pad list, in for the odd ones (staggered vias).
    Alternating,
}

/// Layer span of the vias: through the board, or a microvia to the next copper layer (a drill pair of
/// the stackup when one covers the two layers, otherwise a through via).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpanKind {
    #[default]
    Through,
    Microvia,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FanoutOptions {
    pub direction: Direction,
    /// A via at the centre of each pad (filled and capped). BGA: every netted ball.
    pub via_in_pad: bool,
    /// Only power and plane nets (see `is_power_net`).
    pub power_only: bool,
    pub span: SpanKind,
}

/// How a pad was fanned out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// A stub from the pad to a via beside it.
    Dogbone,
    /// A via at the pad centre (filled and capped).
    ViaInPad,
    /// A via alone on a plane net (no stub).
    PlaneVia,
    /// A track straight out from a ball of the outer row, no via.
    StraightEscape,
    /// A track sideways into a channel between two balls of the outer rows, then out, no via.
    ChannelEscape,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fanned {
    pub pad: String,
    pub net: NetId,
    pub method: Method,
    /// Centre of the via, if one was placed.
    pub via: Option<Pt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub pad: String,
    pub net: NetId,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FanoutReport {
    pub fanned: Vec<Fanned>,
    pub skipped: Vec<Skipped>,
    pub vias_added: usize,
    pub tracks_added: usize,
}

impl FanoutReport {
    fn record(&mut self, pad: &PadInfo, res: Result<Outcome, String>) {
        match res {
            Ok(o) => {
                self.vias_added += usize::from(o.via.is_some());
                self.tracks_added += o.tracks;
                self.fanned.push(Fanned {
                    pad: pad.number.clone(),
                    net: pad.net,
                    method: o.method,
                    via: o.via.map(ptv),
                });
            }
            Err(reason) => self.skipped.push(Skipped {
                pad: pad.number.clone(),
                net: pad.net,
                reason,
            }),
        }
    }
}

/// What one pad got.
#[derive(Clone, Debug, PartialEq)]
struct Outcome {
    method: Method,
    /// Via centre (mm).
    via: Option<[f64; 2]>,
    tracks: usize,
}

/// A pad of the component, with what fanout needs about it.
#[derive(Clone, Debug)]
struct PadInfo {
    number: String,
    net: NetId,
    /// Pad centre in the footprint frame (mm).
    frame: [f64; 2],
    /// Pad centre on the board (mm).
    world: [f64; 2],
    /// The outer copper the pad is on.
    surface: Layer,
    through: bool,
    /// Copper outline of the pad on its surface, board frame (mm).
    outline: Vec<[f64; 2]>,
    /// Farthest point of the copper outline from the pad centre (mm).
    r_pad: f64,
}

/// Where a via goes and how big it is.
#[derive(Clone, Debug)]
struct Plan {
    from: Layer,
    to: Layer,
    dia: Nm,
    hole: Nm,
    width: Nm,
    /// How much a via's radius grows in the check, so its copper gap is at least MASK_GAP_MM (nm).
    mask_extra_nm: f64,
}

/// Fanout of the SMD pads of the footprint at `fp_index` (an index into `pcb.footprints`).
pub fn fanout_component(pcb: &mut Pcb, fp_index: usize, opts: &FanoutOptions) -> Result<FanoutReport, String> {
    let (fp, def) = load(pcb, fp_index)?;
    let pads = pad_infos(pcb, fp_index, &fp, &def);
    let copper = copper_layers(pcb)?;
    let centre = mean(pads.iter().map(|p| p.world));
    let mut rep = FanoutReport::default();
    for (k, pad) in pads.iter().enumerate() {
        if let Some(reason) = pre_skip(pcb, pad, opts) {
            rep.skipped.push(Skipped {
                pad: pad.number.clone(),
                net: pad.net,
                reason,
            });
            continue;
        }
        let dir = direction_for(pad.world, centre, opts.direction, k);
        let res = smd_pad(pcb, pad, dir, &copper, opts);
        rep.record(pad, res);
    }
    Ok(rep)
}

/// Escape of a ball grid (BGA-style array) at `fp_index`. Errors when the pads are not on a regular
/// grid of at least two rows and two columns.
pub fn bga_escape(pcb: &mut Pcb, fp_index: usize, opts: &FanoutOptions) -> Result<FanoutReport, String> {
    let (fp, def) = load(pcb, fp_index)?;
    let pads = pad_infos(pcb, fp_index, &fp, &def);
    let (grid, cells) = grid_of(&pads)?;
    let copper = copper_layers(pcb)?;
    let centre = mean(pads.iter().map(|p| p.frame));
    let mut rep = FanoutReport::default();
    for (k, pad) in pads.iter().enumerate() {
        if let Some(reason) = pre_skip(pcb, pad, opts) {
            rep.skipped.push(Skipped {
                pad: pad.number.clone(),
                net: pad.net,
                reason,
            });
            continue;
        }
        let (r, c) = cells[k];
        let ring = r.min(grid.rows() - 1 - r).min(c).min(grid.cols() - 1 - c);
        let ctx = BgaCtx {
            fp: &fp,
            pads: &pads,
            grid: &grid,
            copper: &copper,
            centre,
            k,
            ring,
            cell: (r, c),
        };
        let res = bga_pad(pcb, pad, &ctx, opts);
        rep.record(pad, res);
    }
    Ok(rep)
}

/// Whether a net is a power net: it has a plane layer, or its name is a usual supply name
/// (GND, VCC, VDD, VSS, +5V, V3V3, ...).
pub fn is_power_net(pcb: &Pcb, net: NetId) -> bool {
    if pcb.stackup.plane_layers().iter().any(|l| planes::plane_net(pcb, *l) == net) {
        return true;
    }
    let name = pcb.net(net).map(|n| n.name.to_ascii_uppercase()).unwrap_or_default();
    const PREFIXES: [&str; 11] = ["GND", "VSS", "VDD", "VCC", "VBAT", "VIN", "VOUT", "AGND", "DGND", "PGND", "AVDD"];
    name.starts_with('+') || PREFIXES.iter().any(|p| name.starts_with(p)) || name.strip_prefix('V').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

// ---------------------------------------------------------------- SMD

/// Fanout of one SMD pad. `dir` is the unit direction the via goes in (board frame).
fn smd_pad(pcb: &mut Pcb, pad: &PadInfo, dir: [f64; 2], copper: &[Layer], opts: &FanoutOptions) -> Result<Outcome, String> {
    let net = pad.net;
    let field = field_for(pcb, net, copper);
    let ext = extent(&pad.outline, pad.world, dir).max(MIN_EXT_MM);
    if let Some(pl) = plane_layer(pcb, net) {
        let plan = plan(pcb, net, pad.world, pad.surface, pl, opts.span);
        let fill = if opts.via_in_pad { ViaFill::FilledCapped } else { ViaFill::None };
        let r = radius_mm(&plan);
        let cands = [pad.world, add(pad.world, scale(dir, (ext - r).max(0.0)))];
        return via_only(pcb, &field, &plan, net, &cands, fill, Method::PlaneVia);
    }
    let next = next_copper(&pcb.stackup, pad.surface);
    if opts.via_in_pad {
        let plan = plan(pcb, net, pad.world, pad.surface, next, opts.span);
        return via_only(pcb, &field, &plan, net, &[pad.world], ViaFill::FilledCapped, Method::ViaInPad);
    }
    let plan = plan(pcb, net, pad.world, pad.surface, next, opts.span);
    let r = radius_mm(&plan);
    let cands: Vec<[f64; 2]> = (0..=STEPS).map(|k| add(pad.world, scale(dir, ext + r + GAP_MM + k as f64 * STEP_MM))).collect();
    stub_to_via(pcb, &field, pad, &cands, &plan, net, ViaFill::None)
}

// ---------------------------------------------------------------- BGA

/// The grid of a ball array: distinct column and row coordinates (frame, mm) and the pitch.
struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
    px: f64,
    py: f64,
}

impl Grid {
    fn cols(&self) -> usize {
        self.xs.len()
    }
    fn rows(&self) -> usize {
        self.ys.len()
    }
    /// Pitch along a direction (the row pitch for vertical directions).
    fn pitch_along(&self, dir: [f64; 2]) -> f64 {
        if dir[0].abs() > 0.5 {
            self.px
        } else {
            self.py
        }
    }
    fn pitch(&self) -> f64 {
        self.px.min(self.py)
    }
}

struct BgaCtx<'a> {
    fp: &'a Footprint,
    pads: &'a [PadInfo],
    grid: &'a Grid,
    copper: &'a [Layer],
    centre: [f64; 2],
    /// Position of the pad in the pad list.
    k: usize,
    /// Ring of the pad (0 = outer row or column).
    ring: usize,
    /// Row and column index of the pad in the grid.
    cell: (usize, usize),
}

fn bga_pad(pcb: &mut Pcb, pad: &PadInfo, ctx: &BgaCtx, opts: &FanoutOptions) -> Result<Outcome, String> {
    let net = pad.net;
    let surf = pad.surface;
    let field = field_for(pcb, net, ctx.copper);
    if let Some(pl) = plane_layer(pcb, net) {
        let plan = plan(pcb, net, pad.world, surf, pl, opts.span);
        let fill = if opts.via_in_pad { ViaFill::FilledCapped } else { ViaFill::None };
        return via_only(pcb, &field, &plan, net, &[pad.world], fill, Method::PlaneVia);
    }
    let next = next_copper(&pcb.stackup, surf);
    if opts.via_in_pad {
        let plan = plan(pcb, net, pad.world, surf, next, opts.span);
        return via_only(pcb, &field, &plan, net, &[pad.world], ViaFill::FilledCapped, Method::ViaInPad);
    }
    let width = plan(pcb, net, pad.world, surf, next, opts.span).width;
    let (r, c) = ctx.cell;
    let (rows, cols) = (ctx.grid.rows(), ctx.grid.cols());
    let dirs = outward_dirs(r, c, rows, cols, ctx.ring);
    if ctx.ring <= 1 {
        for d in &dirs {
            let done = if ctx.ring == 0 {
                straight_escape(pcb, &field, pad, ctx, *d, width)
            } else {
                [1.0, -1.0].iter().find_map(|s| channel_escape(pcb, &field, pad, ctx, *d, *s, width))
            };
            if let Some(o) = done {
                return Ok(o);
            }
        }
    }
    // Dogbone into the via channels: the four diagonals, nearest the outside first (In: reversed).
    let out = unit(sub(pad.frame, ctx.centre)).unwrap_or([0.0, -1.0]);
    let (hx, hy) = (ctx.grid.px / 2.0, ctx.grid.py / 2.0);
    let mut diags: Vec<[f64; 2]> = vec![[hx, hy], [-hx, hy], [hx, -hy], [-hx, -hy]];
    diags.sort_by(|a, b| dot(*b, out).total_cmp(&dot(*a, out)));
    let reverse = match opts.direction {
        Direction::Out => false,
        Direction::In => true,
        Direction::Alternating => !ctx.k.is_multiple_of(2),
    };
    if reverse {
        diags.reverse();
    }
    let plan = plan(pcb, net, pad.world, surf, next, opts.span);
    let cands: Vec<[f64; 2]> = diags.iter().map(|d| world_of(ctx.fp, add(pad.frame, *d))).collect();
    stub_to_via(pcb, &field, pad, &cands, &plan, net, ViaFill::None).map_err(|e| {
        if ctx.grid.pitch() < FINE_PITCH_MM {
            format!("{e}; fine pitch ({:.2} mm): no room in the via channels, use via-in-pad", ctx.grid.pitch())
        } else {
            e
        }
    })
}

/// Outward directions of a ball on ring `ring` (frame axes): the edges of the ring it lies on.
fn outward_dirs(r: usize, c: usize, rows: usize, cols: usize, ring: usize) -> Vec<[f64; 2]> {
    let mut v = vec![];
    let (k, last_r, last_c) = (ring, rows - 1 - ring, cols - 1 - ring);
    if r == k && c >= k && c <= last_c {
        v.push([0.0, -1.0]);
    }
    if r == last_r && c >= k && c <= last_c {
        v.push([0.0, 1.0]);
    }
    if c == k && r >= k && r <= last_r {
        v.push([-1.0, 0.0]);
    }
    if c == last_c && r >= k && r <= last_r {
        v.push([1.0, 0.0]);
    }
    v
}

/// A track from the ball straight out past the array (ring 0), no via.
fn straight_escape(pcb: &mut Pcb, field: &Field, pad: &PadInfo, ctx: &BgaCtx, dir: [f64; 2], width: Nm) -> Option<Outcome> {
    let surf = pad.surface;
    let bound = ctx.pads.iter().map(|p| dot(p.frame, dir)).fold(f64::MIN, f64::max);
    let len = bound - dot(pad.frame, dir) + ctx.grid.pitch_along(dir);
    let end = world_of(ctx.fp, add(pad.frame, scale(dir, len)));
    if !track_ok(field, surf, pad.world, end, width) {
        return None;
    }
    place_track(pcb, surf, width, &[pad.world, end], pad.net);
    Some(Outcome {
        method: Method::StraightEscape,
        via: None,
        tracks: 1,
    })
}

/// A track from the ball sideways into the channel beside it (`side` = +1 or -1 along the row), then
/// out past the array, no via. The channel is the gap between two balls of the outer row.
fn channel_escape(pcb: &mut Pcb, field: &Field, pad: &PadInfo, ctx: &BgaCtx, dir: [f64; 2], side: f64, width: Nm) -> Option<Outcome> {
    let surf = pad.surface;
    let t = [-dir[1], dir[0]];
    let ch = add(pad.frame, scale(t, side * ctx.grid.pitch_along(t) / 2.0));
    let bound = ctx.pads.iter().map(|p| dot(p.frame, dir)).fold(f64::MIN, f64::max);
    let len = bound - dot(ch, dir) + ctx.grid.pitch_along(dir);
    let end_f = add(ch, scale(dir, len));
    let (c, e) = (world_of(ctx.fp, ch), world_of(ctx.fp, end_f));
    if !track_ok(field, surf, pad.world, c, width) || !track_ok(field, surf, c, e, width) {
        return None;
    }
    place_track(pcb, surf, width, &[pad.world, c, e], pad.net);
    Some(Outcome {
        method: Method::ChannelEscape,
        via: None,
        tracks: 1,
    })
}

// ---------------------------------------------------------------- shared steps

/// Frame-to-board point of a footprint's frame point (mm).
fn world_of(fp: &Footprint, p: [f64; 2]) -> [f64; 2] {
    mmv(pad_world(fp, ptv(p)))
}

/// A dogbone: the first candidate via centre that fits (the via and the stub from the pad to it),
/// with the stub on the pad's surface and the via on the planned span.
fn stub_to_via(pcb: &mut Pcb, field: &Field, pad: &PadInfo, cands: &[[f64; 2]], plan: &Plan, net: NetId, fill: ViaFill) -> Result<Outcome, String> {
    for &c in cands {
        if via_ok(pcb, field, c, plan) && track_ok(field, pad.surface, pad.world, c, plan.width) {
            place_via(pcb, c, plan, net, fill);
            place_track(pcb, pad.surface, plan.width, &[pad.world, c], net);
            return Ok(Outcome {
                method: Method::Dogbone,
                via: Some(c),
                tracks: 1,
            });
        }
    }
    Err("no room for the dogbone via and its stub (other copper is too close)".into())
}

/// A via alone (in the pad, or on a plane net): the first candidate centre that fits.
fn via_only(pcb: &mut Pcb, field: &Field, plan: &Plan, net: NetId, cands: &[[f64; 2]], fill: ViaFill, method: Method) -> Result<Outcome, String> {
    for &c in cands {
        if via_ok(pcb, field, c, plan) {
            place_via(pcb, c, plan, net, fill);
            return Ok(Outcome {
                method,
                via: Some(c),
                tracks: 0,
            });
        }
    }
    Err(match method {
        Method::PlaneVia => "no room for a via to the plane (other copper is too close)".into(),
        _ => "no room for a via in the pad (other copper is too close)".into(),
    })
}

/// The obstacles of `net`: the other nets' copper at the Clearance rule (the field's own gaps).
fn field_for(pcb: &Pcb, net: NetId, copper: &[Layer]) -> Field {
    Field::build(pcb, net, copper, None)
}

/// Whether a via of the plan fits at `at`: its radius grown by the mask gap shortfall (see MASK_GAP_MM).
fn via_ok(pcb: &Pcb, field: &Field, at: [f64; 2], plan: &Plan) -> bool {
    let (lo, hi) = plan_range(&pcb.stackup, plan);
    field.via_clear_layers(nm(at), plan.dia.0 as f64 / 2.0 + plan.mask_extra_nm, lo, hi)
}

fn track_ok(field: &Field, layer: Layer, a: [f64; 2], b: [f64; 2], width: Nm) -> bool {
    match field.layer_index(layer) {
        Some(li) => field.track_clear(li, nm(a), nm(b), width.0 as f64 / 2.0),
        None => false,
    }
}

fn place_via(pcb: &mut Pcb, at: [f64; 2], plan: &Plan, net: NetId, fill: ViaFill) {
    pcb.vias.push(Via {
        pos: ptv(at),
        dia: plan.dia,
        hole: plan.hole,
        net,
        from: plan.from,
        to: plan.to,
        fill,
        ..Default::default()
    });
}

fn place_track(pcb: &mut Pcb, layer: Layer, width: Nm, pts: &[[f64; 2]], net: NetId) {
    pcb.tracks.push(Track {
        locked: false,
        layer,
        width,
        points: pts.iter().map(|p| ptv(*p)).collect(),
        net,
    });
}

/// Size and span of a via between two copper layers (the rules' via size, or the laser size of a
/// microvia pair), and the width of the stub.
fn plan(pcb: &Pcb, net: NetId, at: [f64; 2], a: Layer, b: Layer, kind: SpanKind) -> Plan {
    let stack = &pcb.stackup;
    let (from, to, pair) = match kind {
        SpanKind::Microvia => match hdi::choose_span(stack, a, b) {
            Some(d) => (d.from, d.to, Some(d)),
            None => through(stack),
        },
        SpanKind::Through => through(stack),
    };
    let req = request_for(pcb, net, ptv(at), a, ptv(at), vec![a]);
    let (dia, hole) = hdi::size_for_span(pcb, pair.as_ref(), req.via_dia, req.via_hole);
    let props = net_props(pcb, net, None);
    let rule = pcb.rules.clearance(&props, &props).0 as f64;
    let mask_extra_nm = (MASK_GAP_MM * 1e6 - rule).max(0.0);
    Plan {
        from,
        to,
        dia,
        hole,
        width: req.width,
        mask_extra_nm,
    }
}

fn through(stack: &Stackup) -> (Layer, Layer, Option<DrillPair>) {
    let (a, b) = hdi::through_span(stack);
    (a, b, None)
}

fn plan_range(stack: &Stackup, plan: &Plan) -> (usize, usize) {
    let a = stack.copper_index(plan.from).unwrap_or(0);
    let b = stack.copper_index(plan.to).unwrap_or(0);
    (a.min(b), a.max(b))
}

fn radius_mm(plan: &Plan) -> f64 {
    plan.dia.mm64() / 2.0
}

/// The copper layer just inside `surf` (the next one towards the inside of the stack).
fn next_copper(stack: &Stackup, surf: Layer) -> Layer {
    let cu = stack.copper_layers();
    match cu.iter().position(|l| *l == surf) {
        Some(i) if i + 1 < cu.len() => cu[i + 1],
        Some(i) if i > 0 => cu[i - 1],
        _ => surf,
    }
}

/// The first plane layer whose net is `net`.
fn plane_layer(pcb: &Pcb, net: NetId) -> Option<Layer> {
    pcb.stackup.plane_layers().into_iter().find(|l| planes::plane_net(pcb, *l) == net)
}

fn copper_layers(pcb: &Pcb) -> Result<Vec<Layer>, String> {
    let cu = pcb.stackup.copper_layers();
    if cu.is_empty() {
        return Err("The board has no copper layers".into());
    }
    Ok(cu)
}

/// Why a pad gets no fanout, if it does not: no net, a through pad, not a power net (with
/// `power_only`), or already connected to a track or via of its net.
fn pre_skip(pcb: &Pcb, pad: &PadInfo, opts: &FanoutOptions) -> Option<String> {
    if pad.net.is_none() {
        return Some("no net".into());
    }
    if pad.through {
        return Some("through-hole pad: already on every copper layer".into());
    }
    if opts.power_only && !is_power_net(pcb, pad.net) {
        return Some("not a power net (power only is set)".into());
    }
    if already_routed(pcb, pad) {
        return Some("already connected: a track or via of its net touches the pad".into());
    }
    None
}

fn already_routed(pcb: &Pcb, pad: &PadInfo) -> bool {
    let p = pad.world;
    let tracks = pcb.tracks.iter().filter(|t| t.net == pad.net).any(|t| {
        let half = t.width.mm64() / 2.0;
        let pts: Vec<[f64; 2]> = t.points.iter().map(|q| mmv(*q)).collect();
        match pts.len() {
            0 => false,
            1 => dist(p, pts[0]) <= pad.r_pad + half,
            _ => pts.windows(2).any(|w| seg_dist(p, w[0], w[1]) <= pad.r_pad + half),
        }
    });
    tracks
        || pcb
            .vias
            .iter()
            .any(|v| v.net == pad.net && dist(p, mmv(v.pos)) <= pad.r_pad + v.dia.mm64() / 2.0)
}

fn load(pcb: &Pcb, fp_index: usize) -> Result<(Footprint, FootprintDef), String> {
    let fp = pcb.footprints.get(fp_index).cloned().ok_or("No footprint with that index")?;
    let def = pcb
        .def_of(&fp)
        .cloned()
        .ok_or_else(|| format!("{}: its footprint definition is missing", fp.designator))?;
    Ok((fp, def))
}

fn pad_infos(pcb: &Pcb, fp_index: usize, fp: &Footprint, def: &FootprintDef) -> Vec<PadInfo> {
    def.pads
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // Top-side pads sit on the component side; a bottom footprint turns them round.
            let top_side = (p.layers != PadLayers::Bottom) != fp.bottom;
            let surface = if top_side { Layer::Top } else { Layer::Bottom };
            let outline: Vec<[f64; 2]> = geom2d::item_shape(pcb, BoardItem::Pad { fp: fp_index, pad: i }, surface)
                .iter()
                .flat_map(|poly| poly.outer.iter().map(|q| mmv(*q)))
                .collect();
            let world = mmv(pad_world(fp, p.pos));
            let r_pad = outline.iter().map(|q| dist(*q, world)).fold(0.0, f64::max).max(MIN_EXT_MM);
            PadInfo {
                number: p.number.clone(),
                net: pcb.pad_net(fp, &p.number),
                frame: mmv(p.pos),
                world,
                surface,
                through: p.layers == PadLayers::Through || p.hole.0 > 0,
                outline,
                r_pad,
            }
        })
        .collect()
}

/// Direction of a pad's via: away from (or towards) the centre; `Alternating` flips every other pad.
fn direction_for(p: [f64; 2], centre: [f64; 2], dir: Direction, k: usize) -> [f64; 2] {
    let out = unit(sub(p, centre)).unwrap_or([0.0, -1.0]);
    match dir {
        Direction::Out => out,
        Direction::In => scale(out, -1.0),
        Direction::Alternating => {
            if k.is_multiple_of(2) {
                out
            } else {
                scale(out, -1.0)
            }
        }
    }
}

/// Distance from the pad centre to the copper outline, along `dir` (the far side of the pad).
fn extent(outline: &[[f64; 2]], centre: [f64; 2], dir: [f64; 2]) -> f64 {
    outline.iter().map(|q| dot(sub(*q, centre), dir)).fold(0.0, f64::max)
}

/// Grid of a ball array: the pads must sit on distinct columns and rows (frame coordinates).
fn grid_of(pads: &[PadInfo]) -> Result<(Grid, Vec<(usize, usize)>), String> {
    let uniq = |vals: Vec<f64>| -> Vec<f64> {
        let mut v = vals;
        v.sort_by(|a, b| a.total_cmp(b));
        let mut out: Vec<f64> = Vec::new();
        for x in v {
            if out.last().is_none_or(|l| (x - l).abs() > TOL_MM) {
                out.push(x);
            }
        }
        out
    };
    let xs = uniq(pads.iter().map(|p| p.frame[0]).collect());
    let ys = uniq(pads.iter().map(|p| p.frame[1]).collect());
    if xs.len() < 2 || ys.len() < 2 {
        return Err("Not a ball grid: the pads need at least two rows and two columns".into());
    }
    let index = |vals: &[f64], v: f64| vals.iter().position(|x| (x - v).abs() <= TOL_MM);
    let mut cells = Vec::with_capacity(pads.len());
    for p in pads {
        match (index(&xs, p.frame[0]), index(&ys, p.frame[1])) {
            (Some(c), Some(r)) => cells.push((r, c)),
            _ => return Err("Not a ball grid: the pads are not on a regular grid".into()),
        }
    }
    let step = |v: &[f64]| v.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
    let grid = Grid {
        px: step(&xs),
        py: step(&ys),
        xs,
        ys,
    };
    Ok((grid, cells))
}

// ---------------------------------------------------------------- geometry helpers (mm)

fn mmv(p: Pt) -> [f64; 2] {
    [p[0].mm64(), p[1].mm64()]
}

fn ptv(p: [f64; 2]) -> Pt {
    [Nm::from_mm(p[0]), Nm::from_mm(p[1])]
}

/// Board coordinates in nm, for the `walk::Field` queries.
fn nm(p: [f64; 2]) -> [f64; 2] {
    [p[0] * 1e6, p[1] * 1e6]
}

fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: [f64; 2], k: f64) -> [f64; 2] {
    [a[0] * k, a[1] * k]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

fn unit(a: [f64; 2]) -> Option<[f64; 2]> {
    let l = dot(a, a).sqrt();
    (l > 1e-9).then(|| scale(a, 1.0 / l))
}

/// Distance from `p` to the segment `a`-`b`.
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = sub(b, a);
    let len2 = dot(ab, ab);
    if len2 < 1e-18 {
        return dist(p, a);
    }
    let t = (dot(sub(p, a), ab) / len2).clamp(0.0, 1.0);
    dist(p, add(a, scale(ab, t)))
}

fn mean(points: impl Iterator<Item = [f64; 2]>) -> [f64; 2] {
    let (mut sx, mut sy, mut n) = (0.0, 0.0, 0usize);
    for p in points {
        sx += p[0];
        sy += p[1];
        n += 1;
    }
    if n == 0 {
        [0.0, 0.0]
    } else {
        [sx / n as f64, sy / n as f64]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::rules::RuleKind;
    use crate::model::{Footprint, Layer, Stackup};
    use crate::wizard::{generate, Package};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// A 4-layer board with the wizard footprint `pkg` placed at (x, y); `nets` gives each pad's net name.
    fn board_with(pkg: &Package, name: &str, x: f64, y: f64, nets: impl Fn(&str) -> Option<String>) -> (Pcb, usize) {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(4);
        let def = generate(name, pkg).expect("wizard footprint");
        let mut pad_nets: Vec<(String, NetId)> = Vec::new();
        for p in &def.pads {
            if let Some(n) = nets(&p.number) {
                let id = pcb.add_net(&n, "Default");
                pad_nets.push((p.number.clone(), id));
            }
        }
        pcb.fp_defs.insert(def.name.clone(), def.clone());
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: def.name.clone(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [mm(x), mm(y)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets,
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        (pcb, 0)
    }

    /// Width 0.15 and vias 0.4/0.2 (the Clearance rule stays 0.2): with a 0.3 mm ball at 1.0 mm pitch
    /// the second ring fits a channel escape, the rest a dogbone.
    fn fine_rules(pcb: &mut Pcb) {
        for r in pcb.rules.rules.iter_mut() {
            match r.name.as_str() {
                "Width" => {
                    r.kind = RuleKind::Width {
                        min: mm(0.15),
                        preferred: mm(0.15),
                        max: mm(2.0),
                    }
                }
                "RoutingVias" => {
                    r.kind = RuleKind::ViaSize {
                        min_dia: mm(0.4),
                        max_dia: mm(0.8),
                        min_hole: mm(0.2),
                        max_hole: mm(0.6),
                    }
                }
                _ => {}
            }
        }
    }

    fn bga_pkg() -> Package {
        Package::Bga {
            rows: 6,
            cols: 6,
            pitch: 1.0,
            ball: 0.3,
            body: 9.0,
            height: 1.0,
        }
    }

    fn qfn_pkg() -> Package {
        Package::Qfn {
            pins: 16,
            pitch: 0.5,
            body: 4.0,
            pad_l: 0.8,
            pad_w: 0.25,
            epad: 0.0,
            dual: false,
            height: 0.9,
        }
    }

    fn ball_centre(pcb: &Pcb, pad: &str) -> [f64; 2] {
        let fp = &pcb.footprints[0];
        let def = pcb.def_of(fp).unwrap();
        let p = def.pads.iter().find(|p| p.number == pad).unwrap();
        mmv(pad_world(fp, p.pos))
    }

    /// DRC messages of the violations that involve an object added after `vias0` / `tracks0`.
    fn new_drc_errors(pcb: &Pcb, vias0: usize, tracks0: usize) -> Vec<String> {
        drc::run(pcb, &DrcOptions::default())
            .into_iter()
            .filter(|v| {
                v.items.iter().any(|it| match it {
                    BoardItem::Via(i) => *i >= vias0,
                    BoardItem::TrackSeg { track, .. } => *track >= tracks0,
                    _ => false,
                })
            })
            .map(|v| v.message)
            .collect()
    }

    #[test]
    fn bga_6x6_every_netted_ball_gets_a_via_or_an_outward_escape() {
        let (mut pcb, fp) = board_with(&bga_pkg(), "BGA36", 40.0, 30.0, |p| Some(format!("N{p}")));
        fine_rules(&mut pcb);
        let (v0, t0) = (pcb.vias.len(), pcb.tracks.len());
        let rep = bga_escape(&mut pcb, fp, &FanoutOptions::default()).unwrap();
        assert!(rep.skipped.is_empty(), "skipped: {:?}", rep.skipped);
        assert_eq!(rep.fanned.len(), 36);
        let mut escapes = 0;
        for f in &rep.fanned {
            match f.method {
                Method::StraightEscape | Method::ChannelEscape => escapes += 1,
                Method::Dogbone => {
                    let v = f.via.expect("a dogbone has a via");
                    assert!(pcb.vias.iter().any(|x| x.pos == v), "via of {} is placed", f.pad);
                }
                m => panic!("unexpected method {m:?} for {}", f.pad),
            }
        }
        // The outer ring (20 balls) escapes straight out; second-ring balls escape through a channel
        // when it is wide enough, else they dogbone. Every ball is one or the other.
        assert!(escapes >= 20, "the outer ring of a 6x6 array escapes without vias (got {escapes})");
        assert_eq!(escapes + rep.vias_added, 36, "each ball has an escape or a via");
        let errs = new_drc_errors(&pcb, v0, t0);
        assert!(errs.is_empty(), "DRC errors among the new objects: {errs:?}");
    }

    #[test]
    fn bga_default_rules_fall_back_to_dogbones_where_the_channel_is_too_narrow() {
        // With the default Width 0.25 the channels are narrower; whatever does not escape dogbones.
        let (mut pcb, fp) = board_with(&bga_pkg(), "BGA36", 40.0, 30.0, |p| Some(format!("N{p}")));
        let rep = bga_escape(&mut pcb, fp, &FanoutOptions::default()).unwrap();
        assert!(rep.skipped.is_empty(), "skipped: {:?}", rep.skipped);
        let escapes = rep
            .fanned
            .iter()
            .filter(|f| matches!(f.method, Method::StraightEscape | Method::ChannelEscape))
            .count();
        assert!(escapes >= 20, "the outer ring escapes (got {escapes})");
        assert_eq!(escapes + rep.vias_added, 36);
    }

    #[test]
    fn bga_via_in_pad_puts_filled_capped_vias_on_the_centres() {
        let (mut pcb, fp) = board_with(&bga_pkg(), "BGA36", 40.0, 30.0, |p| Some(format!("N{p}")));
        fine_rules(&mut pcb);
        let opts = FanoutOptions {
            via_in_pad: true,
            ..Default::default()
        };
        let rep = bga_escape(&mut pcb, fp, &opts).unwrap();
        assert_eq!(rep.fanned.len(), 36, "skipped: {:?}", rep.skipped);
        assert_eq!(pcb.vias.len(), 36);
        assert!(pcb.tracks.is_empty());
        for f in &rep.fanned {
            assert_eq!(f.method, Method::ViaInPad);
            let c = ball_centre(&pcb, &f.pad);
            let v = f.via.expect("via in pad");
            assert!(dist(mmv(v), c) < 1e-6, "via of {} at its centre", f.pad);
        }
        assert!(pcb.vias.iter().all(|v| v.fill == ViaFill::FilledCapped));
    }

    #[test]
    fn qfn_alternating_staggers_vias_in_and_out() {
        let (mut pcb, fp) = board_with(&qfn_pkg(), "QFN16", 30.0, 30.0, |p| Some(format!("S{p}")));
        fine_rules(&mut pcb);
        let opts = FanoutOptions {
            direction: Direction::Alternating,
            ..Default::default()
        };
        let rep = fanout_component(&mut pcb, fp, &opts).unwrap();
        assert!(rep.fanned.len() >= 12, "fanned {} of 16: {:?}", rep.fanned.len(), rep.skipped);
        let centre = [30.0, 30.0];
        // Pads 1 and 2 (list positions 0 and 1) are on the same side: one via outside, one inside.
        let radial = |pad: &str| {
            let f = rep.fanned.iter().find(|f| f.pad == pad).expect("fanned");
            let v = mmv(f.via.expect("dogbone via"));
            dist(v, centre) - dist(ball_centre(&pcb, pad), centre)
        };
        let (a, b) = (radial("1"), radial("2"));
        assert!(a.signum() != b.signum(), "alternating: {a} and {b} point in different directions");
        let errs = new_drc_errors(&pcb, 0, 0);
        assert!(errs.is_empty(), "DRC: {errs:?}");
    }

    #[test]
    fn power_pads_on_a_plane_get_a_via_only() {
        let (mut pcb, fp) = board_with(&qfn_pkg(), "QFN16", 30.0, 30.0, |p| match p {
            "1" | "2" | "3" | "4" => Some("GND".into()),
            "5" | "6" | "7" | "8" => Some(format!("S{p}")),
            _ => None,
        });
        fine_rules(&mut pcb);
        let gnd = pcb.net_by_name("GND").unwrap();
        for r in pcb.stackup.layers.iter_mut() {
            if r.layer == Some(Layer::Mid(1)) {
                r.plane = true;
                r.plane_net = gnd;
            }
        }
        let rep = fanout_component(&mut pcb, fp, &FanoutOptions::default()).unwrap();
        // A GND pad either gets its plane via, or already touches one (a neighbour's via overlaps it).
        let gnd_fanned: Vec<_> = rep.fanned.iter().filter(|f| f.net == gnd).collect();
        assert!(gnd_fanned.iter().all(|f| f.method == Method::PlaneVia));
        assert!(
            rep.skipped.iter().filter(|s| s.net == gnd).all(|s| s.reason.starts_with("already connected")),
            "{:?}",
            rep.skipped
        );
        assert!(gnd_fanned.len() >= 2, "GND pads fanned: {}", gnd_fanned.len());
        assert!(pcb.tracks.iter().all(|t| t.net != gnd), "a plane pad gets no track");
        assert_eq!(pcb.vias.iter().filter(|v| v.net == gnd).count(), gnd_fanned.len());
        for v in pcb.vias.iter().filter(|v| v.net == gnd) {
            assert_eq!((v.from, v.to), (Layer::Top, Layer::Bottom), "a through via reaches the plane");
        }
        assert!(rep.fanned.iter().any(|f| f.method == Method::Dogbone), "signal pads still dogbone");
        let mut pcb2 = pcb.clone();
        let rep2 = fanout_component(
            &mut pcb2,
            fp,
            &FanoutOptions {
                power_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep2.fanned.iter().all(|f| f.net == gnd));
        assert!(rep2.skipped.iter().any(|s| s.reason.starts_with("not a power net")));
    }

    #[test]
    fn a_pad_already_connected_is_skipped() {
        let (mut pcb, fp) = board_with(&qfn_pkg(), "QFN16", 30.0, 30.0, |p| Some(format!("S{p}")));
        fine_rules(&mut pcb);
        let net = pcb.net_by_name("S1").unwrap();
        let c = ball_centre(&pcb, "1");
        pcb.vias.push(Via {
            pos: ptv(c),
            dia: mm(0.4),
            hole: mm(0.2),
            net,
            ..Default::default()
        });
        let rep = fanout_component(&mut pcb, fp, &FanoutOptions::default()).unwrap();
        assert!(rep.skipped.iter().any(|s| s.pad == "1" && s.reason.starts_with("already connected")));
    }

    #[test]
    fn bga_escape_rejects_a_part_that_is_not_a_ball_grid() {
        let pkg = Package::Chip {
            body_l: 1.6,
            body_w: 0.8,
            height: 0.45,
            term: 0.35,
        };
        let (mut pcb, fp) = board_with(&pkg, "R0603", 30.0, 30.0, |_| Some("N".into()));
        assert!(bga_escape(&mut pcb, fp, &FanoutOptions::default()).is_err());
    }
}
