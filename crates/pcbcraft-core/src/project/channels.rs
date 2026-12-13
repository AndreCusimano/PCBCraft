//! Channel reuse: the placement and routing of one channel
//! of a repeated sheet (instances `_S1`, `_S2`, ... from `netlist::hier`) is copied to other channels.
//!
//! Components are matched by base designator (`R1_S1` on `_S1` is `R1`, its copy on `_S2` is `R1_S2`).
//! Every component of the target gets the source's rotation and side, and the offset of the source
//! from the anchor component, measured from the target's anchor. Nets are matched through the pads
//! (the target's pad nets after Update PCB); a net with no pad on the target is named by changing its
//! channel suffix. Tracks and vias are copied when they are on a local net of the channel, or on a
//! shared net and lie inside the channel's box. Copper that would touch copper of another net (within
//! that net's clearance) or repeats copper already there is skipped and reported.

use std::collections::BTreeMap;

use crate::board::geom2d::{all_items, distance, item_shape, Polygon, Shape};
use crate::board::pour;
use crate::model::board_item::BoardItem;
use crate::model::objects::{BoardArc, BoardGraphic, BoardHole, BoardLine, BoardShapeKind, KeepOut, Pour, PourCutout, Region};
use crate::model::{Layer, NetId, Pcb, PcbText, Room, Track, Via};
use crate::pcb_geom::room_move;
use crate::units::{Nm, Pt};

/// Margin (nm) around the channel's components that counts as "inside the channel".
const BOX_MARGIN: Nm = Nm(3_000_000);

/// The kinds Copy Room Format copies ("Objects to copy" in the dialog). All on by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyRoomOptions {
    pub components: bool,
    pub designators: bool,
    pub routing: bool,
    pub vias: bool,
    pub holes: bool,
    pub polygons: bool,
    pub texts: bool,
    pub graphics: bool,
    pub fills: bool,
    pub keepouts: bool,
}

impl Default for CopyRoomOptions {
    fn default() -> Self {
        CopyRoomOptions {
            components: true,
            designators: true,
            routing: true,
            vias: true,
            holes: true,
            polygons: true,
            texts: true,
            graphics: true,
            fills: true,
            keepouts: true,
        }
    }
}

impl CopyRoomOptions {
    /// Every kind with its label in the dialog's order, as a flag to read or set.
    pub fn kinds(&mut self) -> [(&'static str, &mut bool); 10] {
        [
            ("Components (position, rotation, side)", &mut self.components),
            ("Designators (position, rotation, style)", &mut self.designators),
            ("Nets / routing (tracks and arcs on the room's nets)", &mut self.routing),
            ("Vias", &mut self.vias),
            ("Holes and board cutouts inside the room", &mut self.holes),
            ("Polygons (copper pours on local nets, repoured)", &mut self.polygons),
            ("Texts inside the room", &mut self.texts),
            ("Graphics / lines on non-copper layers", &mut self.graphics),
            ("Fills and regions (copper, local nets)", &mut self.fills),
            ("Keep-outs inside the room", &mut self.keepouts),
        ]
    }

    /// Whether at least one kind is ticked.
    pub fn any(&self) -> bool {
        self.components
            || self.designators
            || self.routing
            || self.vias
            || self.holes
            || self.polygons
            || self.texts
            || self.graphics
            || self.fills
            || self.keepouts
    }
}

/// What a channel copy did to one target channel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelReport {
    pub target: String,
    pub footprints: usize,
    pub designators: usize,
    pub tracks: usize,
    pub arcs: usize,
    pub vias: usize,
    pub fills: usize,
    pub pours: usize,
    pub holes: usize,
    pub texts: usize,
    pub graphics: usize,
    pub keepouts: usize,
    pub rooms: usize,
    /// Copper that was not copied, and why; components that have no counterpart on the target.
    pub skipped: Vec<String>,
}

impl ChannelReport {
    /// The counts of what was copied, for a message: "2 part(s), 1 track(s)"; "nothing" when none.
    pub fn summary(&self) -> String {
        let parts = [
            (self.footprints, "part(s)"),
            (self.designators, "designator(s)"),
            (self.tracks, "track(s)"),
            (self.arcs, "arc(s)"),
            (self.vias, "via(s)"),
            (self.fills, "fill(s) and region(s)"),
            (self.pours, "pour(s)"),
            (self.holes, "hole(s) and cutout(s)"),
            (self.texts, "text(s)"),
            (self.graphics, "graphic(s)"),
            (self.keepouts, "keep-out(s)"),
            (self.rooms, "room(s)"),
        ];
        let shown: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
        if shown.is_empty() {
            "nothing".to_string()
        } else {
            shown.join(", ")
        }
    }
}

/// Replaces the channel suffix `from` in `name` by `to`. The suffix must end the name or be followed
/// by `_` (so `_S1` matches `R1_S1` and `NetR1_S1_2`, not `R1_S10`). `None` when `name` has no such
/// suffix. `to` may be empty, which removes it.
pub fn retarget(name: &str, from: &str, to: &str) -> Option<String> {
    if from.is_empty() {
        return None;
    }
    let mut start = 0;
    while let Some(at) = name[start..].find(from) {
        let i = start + at;
        let end = i + from.len();
        let after = name[end..].chars().next();
        if after.is_none() || after == Some('_') {
            return Some(format!("{}{}{}", &name[..i], to, &name[end..]));
        }
        start = end;
    }
    None
}

/// "S1" -> "_S1"; a suffix already starting with `_` is kept.
pub fn suffix_of(text: &str) -> String {
    let t = text.trim();
    if t.starts_with('_') {
        t.to_string()
    } else {
        format!("_{t}")
    }
}

/// Copies the channel `from` of the board onto each channel of `to`. `anchor` is a base designator
/// (e.g. "U1"); by default the first component of the source channel. Returns one report per target.
/// Every kind is copied and the channel's box is the region (`copy_channel_format_with`).
/// Errors: no component on the source channel, an anchor the channel does not have, a target equal
/// to the source.
pub fn copy_channel_format(pcb: &mut Pcb, from: &str, to: &[String], anchor: Option<&str>) -> Result<Vec<ChannelReport>, String> {
    copy_channel_format_with(pcb, from, to, anchor, &CopyRoomOptions::default(), None)
}

/// `copy_channel_format` with the kinds of `opts` (Objects to copy). `region` is the polygon (board nm) the
/// source objects must lie in, the source room's outline; None = the box round the channel's components.
pub fn copy_channel_format_with(
    pcb: &mut Pcb,
    from: &str,
    to: &[String],
    anchor: Option<&str>,
    opts: &CopyRoomOptions,
    region: Option<&[Pt]>,
) -> Result<Vec<ChannelReport>, String> {
    let from = suffix_of(from);
    let members: Vec<usize> = (0..pcb.footprints.len())
        .filter(|&i| retarget(&pcb.footprints[i].designator, &from, "").is_some())
        .collect();
    if members.is_empty() {
        return Err(format!("No component on channel {from}"));
    }
    let base_of = |pcb: &Pcb, i: usize| retarget(&pcb.footprints[i].designator, &from, "").unwrap_or_default();
    let anchor_index = match anchor {
        Some(a) => members
            .iter()
            .copied()
            .find(|&i| base_of(pcb, i) == a)
            .ok_or_else(|| format!("Channel {from} has no component {a}"))?,
        None => members[0],
    };
    let mut out = vec![];
    for t in to {
        let to = suffix_of(t);
        if to == from {
            return Err(format!("The target channel {to} is the source channel"));
        }
        out.push(copy_one(pcb, &from, &to, &members, anchor_index, opts, region));
    }
    Ok(out)
}

/// Whether net `n` of the source channel is local to it: the target has another net for it (through
/// the pads), or its name carries the source suffix.
fn is_local(pcb: &Pcb, dst: &BTreeMap<NetId, NetId>, n: NetId, from: &str, to: &str) -> bool {
    if n.is_none() {
        return false;
    }
    if let Some(d) = dst.get(&n) {
        return *d != n;
    }
    pcb.net(n).is_some_and(|net| retarget(&net.name, from, to).is_some_and(|x| x != net.name))
}

/// The target net of source net `n`: through `dst` (filled from the pads), else the net of the renamed
/// name (created when missing), else `n` itself for a shared net.
fn dst_net(pcb: &mut Pcb, dst: &mut BTreeMap<NetId, NetId>, n: NetId, from: &str, to: &str) -> NetId {
    if n.is_none() {
        return n;
    }
    if let Some(d) = dst.get(&n) {
        return *d;
    }
    let Some(net) = pcb.net(n).cloned() else {
        return NetId::NONE;
    };
    let name = retarget(&net.name, from, to).unwrap_or(net.name.clone());
    let d = pcb.add_net(&name, &net.class);
    dst.insert(n, d);
    d
}

/// A point moved by `d`.
fn moved(p: Pt, d: Pt) -> Pt {
    [p[0] + d[0], p[1] + d[1]]
}

/// The points that place a graphic shape (its centre, corners or vertices): what the region test looks at.
fn shape_points(k: &BoardShapeKind) -> Vec<Pt> {
    match k {
        BoardShapeKind::Circle { c, .. } | BoardShapeKind::Ellipse { c, .. } | BoardShapeKind::EllArc { c, .. } => vec![*c],
        BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => {
            vec![*min, *max]
        }
        BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => points.clone(),
    }
}

/// A graphic shape moved by `d`.
fn shift_shape(mut k: BoardShapeKind, d: Pt) -> BoardShapeKind {
    match &mut k {
        BoardShapeKind::Circle { c, .. } | BoardShapeKind::Ellipse { c, .. } | BoardShapeKind::EllArc { c, .. } => *c = moved(*c, d),
        BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => {
            *min = moved(*min, d);
            *max = moved(*max, d);
        }
        BoardShapeKind::Polygon { points, .. } | BoardShapeKind::Bezier { points } => {
            for p in points.iter_mut() {
                *p = moved(*p, d);
            }
        }
    }
    k
}

/// The points that place an arc: its centre and both ends.
fn arc_points_of(a: &BoardArc) -> Vec<Pt> {
    let end = |deg: f32| {
        let (s, c) = (deg as f64).to_radians().sin_cos();
        let r = a.radius.mm64();
        [a.center[0] + Nm::from_mm_f32((r * c) as f32), a.center[1] + Nm::from_mm_f32((r * s) as f32)]
    };
    vec![a.center, end(a.start_deg), end(a.end_deg)]
}

/// Copies the objects of `src` that `pick` accepts (it returns the moved copy) into `dst`, skipping a copy
/// that `dst` already holds. Returns the number copied.
fn copy_plain<T: Clone + PartialEq>(src: &[T], dst: &mut Vec<T>, pick: impl Fn(&T) -> Option<T>) -> usize {
    let mut n = 0;
    for it in src {
        if let Some(new) = pick(it) {
            if !dst.contains(&new) {
                dst.push(new);
                n += 1;
            }
        }
    }
    n
}

/// Checks a copper object just pushed (`item` on `layer`, on net `net`) against the copper of the other
/// nets. When it touches none, its shape joins `existing` and None is returned; else what it touches (the
/// caller takes the object back out).
fn place_copper(pcb: &Pcb, existing: &mut Vec<Copper>, item: BoardItem, layer: Layer, net: NetId, clearance: Nm) -> Option<String> {
    let shape = item_shape(pcb, item, layer);
    if let Some(what) = collision(&[(net, shape.clone())], layer, existing, clearance) {
        return Some(what);
    }
    if !shape.is_empty() {
        existing.push(Copper { layer, net, shape });
    }
    None
}

fn copy_one(pcb: &mut Pcb, from: &str, to: &str, members: &[usize], anchor_index: usize, opts: &CopyRoomOptions, region: Option<&[Pt]>) -> ChannelReport {
    let mut rep = ChannelReport {
        target: to.to_string(),
        ..ChannelReport::default()
    };

    // Pairs of source and target components, by base designator.
    let mut pairs: Vec<(usize, usize)> = vec![];
    for &s in members {
        let des = retarget(&pcb.footprints[s].designator, from, to).expect("members are on the source channel");
        match pcb.footprints.iter().position(|f| f.designator == des) {
            Some(t) if pcb.footprints[t].locked => rep.skipped.push(format!("{des} is locked; not moved")),
            Some(t) => pairs.push((s, t)),
            None => rep.skipped.push(format!("{des} is not on the board; run Update PCB first")),
        }
    }
    let Some(&(_, anchor_t)) = pairs.iter().find(|(s, _)| *s == anchor_index) else {
        rep.skipped
            .push(format!("The anchor of {from} has no counterpart on {to}; the channel was not copied"));
        return rep;
    };
    let anchor_s_pos = pcb.footprints[anchor_index].pos;
    let anchor_t_pos = pcb.footprints[anchor_t].pos;
    let delta: Pt = [anchor_t_pos[0] - anchor_s_pos[0], anchor_t_pos[1] - anchor_s_pos[1]];

    // Components: the same rotation and side, the same offset from the anchor.
    let snapshot: Vec<(usize, usize, Pt, f32, bool)> = pairs
        .iter()
        .map(|&(s, t)| {
            let f = &pcb.footprints[s];
            (s, t, f.pos, f.rot_deg, f.bottom)
        })
        .collect();
    if opts.components {
        for &(_, t, pos, rot, bottom) in &snapshot {
            let f = &mut pcb.footprints[t];
            f.pos = moved(pos, delta);
            f.rot_deg = rot;
            f.bottom = bottom;
        }
        rep.footprints = snapshot.len();
    }
    // Designators: the offset, turn and look of the designator text of each source component.
    if opts.designators {
        for &(s, t, ..) in &snapshot {
            let src = &pcb.footprints[s];
            let (off, rot, style) = (src.designator_offset, src.designator_rot, src.designator_style.clone());
            let f = &mut pcb.footprints[t];
            f.designator_offset = off;
            f.designator_rot = rot;
            f.designator_style = style;
        }
        rep.designators = snapshot.len();
    }

    // Source box: the channel's components with a margin, unless a region (the room outline) is given.
    let mut lo = [Nm(i64::MAX); 2];
    let mut hi = [Nm(i64::MIN); 2];
    for &(_, _, pos, _, _) in &snapshot {
        for k in 0..2 {
            lo[k] = lo[k].min(pos[k]);
            hi[k] = hi[k].max(pos[k]);
        }
    }
    let lo = [lo[0] - BOX_MARGIN, lo[1] - BOX_MARGIN];
    let hi = [hi[0] + BOX_MARGIN, hi[1] + BOX_MARGIN];
    let inside = |p: Pt| match region {
        Some(poly) => room_move::point_in(poly, p),
        None => (0..2).all(|k| p[k] >= lo[k] && p[k] <= hi[k]),
    };
    let all_in = |pts: &[Pt]| !pts.is_empty() && pts.iter().all(|p| inside(*p));

    // Nets: through the pads first (the target's pad nets), then by name.
    let mut dst: BTreeMap<NetId, NetId> = BTreeMap::new();
    for &(s, t, _, _, _) in &snapshot {
        for (pad, n) in pcb.footprints[s].pad_nets.clone() {
            let tn = pcb.pad_net(&pcb.footprints[t], &pad);
            if !n.is_none() && !tn.is_none() {
                dst.entry(n).or_insert(tn);
            }
        }
    }

    // Shapes of the copper on the board now, for the collision check.
    let mut existing = copper_shapes(pcb);

    // Tracks and arcs: the copper of the channel, local nets or shared copper inside the region.
    if opts.routing {
        let cand_tracks: Vec<Track> = pcb
            .tracks
            .clone()
            .into_iter()
            .filter(|t| is_local(pcb, &dst, t.net, from, to) || all_in(&t.points))
            .collect();
        for mut t in cand_tracks {
            let net = dst_net(pcb, &mut dst, t.net, from, to);
            t.net = net;
            for p in t.points.iter_mut() {
                *p = moved(*p, delta);
            }
            if pcb
                .tracks
                .iter()
                .any(|x| x.layer == t.layer && x.width == t.width && x.net == t.net && x.points == t.points)
            {
                continue; // already there
            }
            let clearance = pcb.net_class_of(net).clearance;
            let first = t.points.first().copied().unwrap_or([Nm::ZERO; 2]);
            pcb.tracks.push(t.clone());
            let idx = pcb.tracks.len() - 1;
            let shapes: Vec<(NetId, Shape)> = (0..t.points.len().saturating_sub(1))
                .map(|seg| (net, item_shape(pcb, BoardItem::TrackSeg { track: idx, seg }, t.layer)))
                .filter(|(_, s)| !s.is_empty())
                .collect();
            match collision(&shapes, t.layer, &existing, clearance) {
                Some(what) => {
                    pcb.tracks.pop();
                    rep.skipped.push(format!(
                        "Track on {} at ({:.2}, {:.2}) mm not copied: it would touch {what}",
                        net_name(pcb, net),
                        first[0].mm(),
                        first[1].mm()
                    ));
                }
                None => {
                    for (n, s) in shapes {
                        existing.push(Copper {
                            layer: t.layer,
                            net: n,
                            shape: s,
                        });
                    }
                    rep.tracks += 1;
                }
            }
        }

        let cand_arcs: Vec<BoardArc> = pcb
            .arcs
            .clone()
            .into_iter()
            .filter(|a| a.layer.is_copper() && (is_local(pcb, &dst, a.net, from, to) || all_in(&arc_points_of(a))))
            .collect();
        for mut a in cand_arcs {
            let net = dst_net(pcb, &mut dst, a.net, from, to);
            a.net = net;
            a.center = moved(a.center, delta);
            if pcb.arcs.contains(&a) {
                continue; // already there
            }
            let clearance = pcb.net_class_of(net).clearance;
            let (layer, center) = (a.layer, a.center);
            pcb.arcs.push(a);
            let idx = pcb.arcs.len() - 1;
            match place_copper(pcb, &mut existing, BoardItem::Arc(idx), layer, net, clearance) {
                Some(what) => {
                    pcb.arcs.pop();
                    rep.skipped.push(format!(
                        "Arc on {} at ({:.2}, {:.2}) mm not copied: it would touch {what}",
                        net_name(pcb, net),
                        center[0].mm(),
                        center[1].mm()
                    ));
                }
                None => rep.arcs += 1,
            }
        }
    }

    // Vias: on a local net, or inside the region.
    if opts.vias {
        let cand_vias: Vec<Via> = pcb
            .vias
            .clone()
            .into_iter()
            .filter(|v| is_local(pcb, &dst, v.net, from, to) || inside(v.pos))
            .collect();
        for mut v in cand_vias {
            let net = dst_net(pcb, &mut dst, v.net, from, to);
            v.net = net;
            v.pos = moved(v.pos, delta);
            if pcb.vias.iter().any(|x| x.pos == v.pos && x.net == v.net) {
                continue;
            }
            let clearance = pcb.net_class_of(net).clearance;
            let pos = v.pos;
            pcb.vias.push(v.clone());
            let idx = pcb.vias.len() - 1;
            let shapes: Vec<(Layer, Shape)> = pcb
                .stackup
                .copper_layers()
                .into_iter()
                .map(|layer| (layer, item_shape(pcb, BoardItem::Via(idx), layer)))
                .filter(|(_, s)| !s.is_empty())
                .collect();
            let hit = shapes.iter().find_map(|(l, s)| collision(&[(net, s.clone())], *l, &existing, clearance));
            match hit {
                Some(what) => {
                    pcb.vias.pop();
                    rep.skipped.push(format!(
                        "Via on {} at ({:.2}, {:.2}) mm not copied: it would touch {what}",
                        net_name(pcb, net),
                        pos[0].mm(),
                        pos[1].mm()
                    ));
                }
                None => {
                    for (l, s) in shapes {
                        existing.push(Copper { layer: l, net, shape: s });
                    }
                    rep.vias += 1;
                }
            }
        }
    }

    // Fills and regions on copper: local nets (or no net) inside the region.
    if opts.fills {
        for f in pcb.fills.clone() {
            if !f.layer.is_copper() || !all_in(&[f.min, f.max]) {
                continue;
            }
            if !(f.net.is_none() || is_local(pcb, &dst, f.net, from, to)) {
                continue;
            }
            let net = dst_net(pcb, &mut dst, f.net, from, to);
            let mut n = f.clone();
            n.net = net;
            n.min = moved(f.min, delta);
            n.max = moved(f.max, delta);
            if pcb.fills.contains(&n) {
                continue;
            }
            let clearance = pcb.net_class_of(net).clearance;
            let layer = n.layer;
            pcb.fills.push(n);
            let idx = pcb.fills.len() - 1;
            match place_copper(pcb, &mut existing, BoardItem::Fill(idx), layer, net, clearance) {
                Some(what) => {
                    pcb.fills.pop();
                    rep.skipped.push(format!("Fill on {} not copied: it would touch {what}", net_name(pcb, net)));
                }
                None => rep.fills += 1,
            }
        }
        for r in pcb.regions.clone() {
            if !r.layer.is_copper() || !all_in(&r.outline) {
                continue;
            }
            if !(r.net.is_none() || is_local(pcb, &dst, r.net, from, to)) {
                continue;
            }
            let net = dst_net(pcb, &mut dst, r.net, from, to);
            let mut n = r.clone();
            n.net = net;
            n.outline = r.outline.iter().map(|p| moved(*p, delta)).collect();
            n.cutouts = r.cutouts.iter().map(|c| c.iter().map(|p| moved(*p, delta)).collect()).collect();
            if pcb.regions.contains(&n) {
                continue;
            }
            let clearance = pcb.net_class_of(net).clearance;
            let layer = n.layer;
            pcb.regions.push(n);
            let idx = pcb.regions.len() - 1;
            match place_copper(pcb, &mut existing, BoardItem::Region(idx), layer, net, clearance) {
                Some(what) => {
                    pcb.regions.pop();
                    rep.skipped.push(format!("Region on {} not copied: it would touch {what}", net_name(pcb, net)));
                }
                None => rep.fills += 1,
            }
        }
    }

    // Polygons: the pours on a local net (or none) whose outline lies in the region. Repoured below.
    if opts.polygons {
        let first_new = pcb.pours.len();
        for p in pcb.pours.clone() {
            if !all_in(&p.outline) || !(p.net.is_none() || is_local(pcb, &dst, p.net, from, to)) {
                continue;
            }
            let name = retarget(&p.name, from, to).unwrap_or_else(|| format!("{}{to}", p.name));
            if pcb.pours.iter().any(|x| x.name == name && x.layer == p.layer) {
                continue; // already there
            }
            let net = dst_net(pcb, &mut dst, p.net, from, to);
            pcb.pours.push(Pour {
                locked: false,
                fill_mode: crate::model::PourFill::Solid,
                pad_connect: crate::model::PadConnect::Rule,
                name,
                layer: p.layer,
                net,
                outline: p.outline.iter().map(|q| moved(*q, delta)).collect(),
                priority: p.priority,
                remove_dead: false,
                remove_islands: p.remove_islands,
                min_area_mm2: p.min_area_mm2,
                filled: vec![],
            });
            rep.pours += 1;
        }
        for i in first_new..pcb.pours.len() {
            let filled = pour::fill(pcb, i);
            pcb.pours[i].filled = filled;
        }
    }

    // Holes and board cutouts: mechanical holes, pour cutouts, and the lines, shapes, arcs and regions drawn
    // on the Board Cutout layer. No net, so they are copied as they are, moved.
    if opts.holes {
        rep.holes += copy_plain(&pcb.holes.clone(), &mut pcb.holes, |h| {
            inside(h.pos).then(|| BoardHole {
                shape: crate::model::HoleShape::Round,
                fab: crate::model::HoleFab::default(),
                net: crate::model::NetId::NONE,
                locked: false,
                pos: moved(h.pos, delta),
                diameter: h.diameter,
            })
        });
        rep.holes += copy_plain(&pcb.pour_cutouts.clone(), &mut pcb.pour_cutouts, |c| {
            all_in(&c.points).then(|| PourCutout {
                locked: false,
                layer: c.layer,
                points: c.points.iter().map(|p| moved(*p, delta)).collect(),
            })
        });
        rep.holes += copy_plain(&pcb.lines.clone(), &mut pcb.lines, |l| {
            (l.layer == Layer::BoardCutout && all_in(&[l.a, l.b])).then(|| BoardLine {
                locked: false,
                layer: l.layer,
                a: moved(l.a, delta),
                b: moved(l.b, delta),
                width: l.width,
            })
        });
        rep.holes += copy_plain(&pcb.graphics.clone(), &mut pcb.graphics, |g| {
            (g.layer == Layer::BoardCutout && all_in(&shape_points(&g.shape))).then(|| BoardGraphic {
                locked: false,
                layer: g.layer,
                width: g.width,
                shape: shift_shape(g.shape.clone(), delta),
            })
        });
        rep.holes += copy_plain(&pcb.arcs.clone(), &mut pcb.arcs, |a| {
            (a.layer == Layer::BoardCutout && all_in(&arc_points_of(a))).then(|| BoardArc {
                center: moved(a.center, delta),
                ..a.clone()
            })
        });
        rep.holes += copy_plain(&pcb.regions.clone(), &mut pcb.regions, |r| {
            (r.layer == Layer::BoardCutout && all_in(&r.outline)).then(|| Region {
                outline: r.outline.iter().map(|p| moved(*p, delta)).collect(),
                cutouts: r.cutouts.iter().map(|c| c.iter().map(|p| moved(*p, delta)).collect()).collect(),
                ..r.clone()
            })
        });
    }

    // Texts: the free board texts inside the region.
    if opts.texts {
        for t in pcb.texts.clone() {
            if !inside(t.pos) {
                continue;
            }
            let pos = moved(t.pos, delta);
            if pcb.texts.iter().any(|x| x.layer == t.layer && x.pos == pos && x.text == t.text) {
                continue; // already there
            }
            pcb.texts.push(PcbText { pos, ..t });
            rep.texts += 1;
        }
    }

    // Graphics: lines, shapes and arcs on the non-copper layers (not the Board Cutout layer).
    if opts.graphics {
        let plain = |l: &Layer| !l.is_copper() && *l != Layer::BoardCutout;
        rep.graphics += copy_plain(&pcb.lines.clone(), &mut pcb.lines, |l| {
            (plain(&l.layer) && all_in(&[l.a, l.b])).then(|| BoardLine {
                locked: false,
                layer: l.layer,
                a: moved(l.a, delta),
                b: moved(l.b, delta),
                width: l.width,
            })
        });
        rep.graphics += copy_plain(&pcb.graphics.clone(), &mut pcb.graphics, |g| {
            (plain(&g.layer) && all_in(&shape_points(&g.shape))).then(|| BoardGraphic {
                locked: false,
                layer: g.layer,
                width: g.width,
                shape: shift_shape(g.shape.clone(), delta),
            })
        });
        rep.graphics += copy_plain(&pcb.arcs.clone(), &mut pcb.arcs, |a| {
            (plain(&a.layer) && all_in(&arc_points_of(a))).then(|| BoardArc {
                center: moved(a.center, delta),
                ..a.clone()
            })
        });
    }

    // Keep-outs inside the region.
    if opts.keepouts {
        rep.keepouts += copy_plain(&pcb.keepouts.clone(), &mut pcb.keepouts, |k| {
            all_in(&k.outline).then(|| KeepOut {
                outline: k.outline.iter().map(|p| moved(*p, delta)).collect(),
                ..k.clone()
            })
        });
    }

    // Rooms of the channel: renamed, moved with the components, without their components.
    for r in pcb.rooms.clone() {
        let Some(name) = retarget(&r.name, from, to) else {
            continue;
        };
        if pcb.rooms.iter().any(|x| x.name == name) {
            continue;
        }
        let outline = r.outline.iter().map(|p| moved(*p, delta)).collect();
        pcb.rooms.push(Room {
            locked: false,
            name,
            bottom: r.bottom,
            outline,
            components: vec![],
            sheet: r.sheet.clone(),
        });
        rep.rooms += 1;
    }
    rep
}

/// Copper of the board with its net and layer, as shapes.
struct Copper {
    layer: Layer,
    net: NetId,
    shape: Shape,
}

fn copper_shapes(pcb: &Pcb) -> Vec<Copper> {
    let mut out = vec![];
    for it in all_items(pcb) {
        if !matches!(
            it,
            BoardItem::Pad { .. } | BoardItem::TrackSeg { .. } | BoardItem::Via(_) | BoardItem::Arc(_) | BoardItem::Fill(_) | BoardItem::Region(_)
        ) {
            continue;
        }
        let net = item_net(pcb, it);
        for layer in pcb.stackup.copper_layers() {
            let s = item_shape(pcb, it, layer);
            if !s.is_empty() {
                out.push(Copper { layer, net, shape: s });
            }
        }
    }
    for p in &pcb.pours {
        let shape: Shape = p
            .filled
            .iter()
            .map(|f| Polygon {
                outer: f.outer.clone(),
                holes: f.holes.clone(),
            })
            .collect();
        if !shape.is_empty() {
            out.push(Copper {
                layer: p.layer,
                net: p.net,
                shape,
            });
        }
    }
    out
}

/// The net of a copper object (a pad takes its footprint's net for its pad number).
fn item_net(pcb: &Pcb, it: BoardItem) -> NetId {
    match it {
        BoardItem::Pad { fp, pad } => {
            let f = &pcb.footprints[fp];
            match pcb.def_of(f).and_then(|d| d.pads.get(pad)) {
                Some(p) => pcb.pad_net(f, &p.number),
                None => NetId::NONE,
            }
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks[track].net,
        BoardItem::Via(i) => pcb.vias[i].net,
        BoardItem::Arc(i) => pcb.arcs[i].net,
        BoardItem::Fill(i) => pcb.fills[i].net,
        BoardItem::Region(i) => pcb.regions[i].net,
        _ => NetId::NONE,
    }
}

/// Name of a net for messages.
fn net_name(pcb: &Pcb, n: NetId) -> String {
    pcb.net(n).map_or_else(|| "no net".to_string(), |net| net.name.clone())
}

/// What a new copper shape touches: the first copper of another net on its layer closer than the
/// clearance (a description), or None.
fn collision(shapes: &[(NetId, Shape)], layer: Layer, existing: &[Copper], clearance: Nm) -> Option<String> {
    for (net, s) in shapes {
        for c in existing.iter().filter(|c| c.layer == layer && c.net != *net) {
            let (d, _, _) = distance(s, &c.shape);
            if d < clearance {
                return Some(format!(
                    "copper of net {}",
                    if c.net.is_none() { "(none)".to_string() } else { format!("#{}", c.net.0) }
                ));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::model::*;
    use crate::netlist::{eco, extract};
    use std::path::PathBuf;

    fn lib() -> Library {
        Library::open(PathBuf::from("/nonexistent-pcbcraft-channel-test"), false)
    }

    fn res(uid: u64, des: &str, x: f32, y: f32) -> Part {
        Part {
            uid,
            symbol: "Resistor".into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    /// The repeated child: R1 and R2 in series, label SIG between them, port IN on R1's free end.
    fn child() -> Sheet {
        let mut s = Sheet {
            parts: vec![res(10, "R1", 50.0, 0.0), res(11, "R2", 150.0, 0.0)],
            ..Sheet::default()
        };
        s.wires = vec![
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[0.0, 0.0], [30.0, 0.0]],
            },
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[70.0, 0.0], [130.0, 0.0]],
            },
        ];
        s.ports = vec![Port {
            locked: false,
            pos: [0.0, 0.0],
            name: "IN".into(),
            io: PortIo::default(),
            rot: 0,
            width: 40.0,
            style: None,
        }];
        s.labels = vec![NetLabel {
            locked: false,
            rot: 0,
            pos: [70.0, 0.0],
            text: "SIG".into(),
            style: None,
        }];
        s.ensure_defs();
        s
    }

    fn two_instance_board() -> Pcb {
        let mut top = Sheet::default();
        let sym = |d: &str, y: f32| SheetSymbol {
            locked: false,
            pos: [100.0, y],
            size: [60.0, 40.0],
            designator: d.into(),
            child: "Child.SchDoc".into(),
            entries: vec![],
            colours: Default::default(),
            link: Default::default(),
        };
        top.sheet_symbols = vec![sym("S1", 100.0), sym("S2", 300.0)];
        let project = Project {
            docs: vec![
                Document {
                    id: 1,
                    name: "Top.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(top)),
                },
                Document {
                    id: 2,
                    name: "Child.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(child())),
                },
            ],
            ..Project::new("Test.PrjPcb".into())
        };
        let nl = extract(&project, &lib());
        let mut pcb = Pcb::default();
        let changes = eco::diff(&nl, &pcb);
        eco::apply(&mut pcb, &changes, &nl, &lib());
        pcb
    }

    fn fp(pcb: &Pcb, des: &str) -> usize {
        pcb.footprints.iter().position(|f| f.designator == des).unwrap()
    }

    /// S1 laid out: R1_A at (20, 20) mm rotated 0, R2_A at (30, 20) mm rotated 90, with a track and a
    /// via on SIG_A kept clear of the pads. S2 starts elsewhere, R1_B rotated 180.
    fn laid_out() -> Pcb {
        let mut pcb = two_instance_board();
        let (a1, b1) = (fp(&pcb, "R1_A"), fp(&pcb, "R2_A"));
        let (a2, b2) = (fp(&pcb, "R1_B"), fp(&pcb, "R2_B"));
        pcb.footprints[a1].pos = [Nm::from_mm(20.0), Nm::from_mm(20.0)];
        pcb.footprints[a1].rot_deg = 0.0;
        pcb.footprints[b1].pos = [Nm::from_mm(30.0), Nm::from_mm(20.0)];
        pcb.footprints[b1].rot_deg = 90.0;
        pcb.footprints[a2].pos = [Nm::from_mm(60.0), Nm::from_mm(50.0)];
        pcb.footprints[a2].rot_deg = 180.0;
        pcb.footprints[b2].pos = [Nm::from_mm(70.0), Nm::from_mm(90.0)];
        pcb.footprints[b2].rot_deg = 0.0;
        let sig = pcb.net_by_name("SIG_A").unwrap();
        let t = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![t(24.0, 24.0), t(26.0, 24.0), t(26.0, 27.0)],
            net: sig,
        });
        pcb.vias.push(Via {
            pos: t(26.0, 24.0),
            net: sig,
            ..Via::default()
        });
        pcb
    }

    #[test]
    fn retarget_respects_the_suffix_boundary() {
        assert_eq!(retarget("R1_A", "_A", "_B").as_deref(), Some("R1_B"));
        assert_eq!(retarget("NetR1_A_2", "_A", "_B").as_deref(), Some("NetR1_B_2"));
        assert_eq!(retarget("R1_A0", "_A", "_B"), None);
        assert_eq!(retarget("SIG", "_A", "_B"), None);
        assert_eq!(retarget("R1_A_M2", "_A", "").as_deref(), Some("R1_M2"));
    }

    #[test]
    fn channel_copy_builds_the_same_relative_placement_and_routing() {
        let mut pcb = laid_out();
        let reports = copy_channel_format(&mut pcb, "_A", &["_B".to_string()], None).unwrap();
        let r = &reports[0];
        assert_eq!(r.footprints, 2, "{:?}", r.skipped);
        assert_eq!(r.tracks, 1, "{:?}", r.skipped);
        assert_eq!(r.vias, 1, "{:?}", r.skipped);

        // Relative placement: the S2 components sit where the S1 ones are, measured from their anchors.
        let (a1, b1) = (pcb.footprints[fp(&pcb, "R1_A")].clone(), pcb.footprints[fp(&pcb, "R2_A")].clone());
        let (a2, b2) = (pcb.footprints[fp(&pcb, "R1_B")].clone(), pcb.footprints[fp(&pcb, "R2_B")].clone());
        assert_eq!(a2.pos, [Nm::from_mm(60.0), Nm::from_mm(50.0)], "the anchor keeps its place");
        for k in 0..2 {
            assert_eq!(b2.pos[k] - a2.pos[k], b1.pos[k] - a1.pos[k], "same offset on axis {k}");
        }
        assert_eq!(a2.rot_deg, a1.rot_deg);
        assert_eq!(b2.rot_deg, b1.rot_deg);

        // Routing: the copied track and via are on SIG_B, moved by the anchor offset (40, 30) mm.
        let sig2 = pcb.net_by_name("SIG_B").expect("local net of S2");
        let sig1 = pcb.net_by_name("SIG_A").unwrap();
        let on_s2: Vec<&Track> = pcb.tracks.iter().filter(|t| t.net == sig2).collect();
        assert_eq!(on_s2.len(), 1);
        let src = pcb.tracks.iter().find(|t| t.net == sig1).unwrap();
        for (p, q) in src.points.iter().zip(on_s2[0].points.iter()) {
            assert_eq!(q[0] - p[0], Nm::from_mm(40.0));
            assert_eq!(q[1] - p[1], Nm::from_mm(30.0));
        }
        let via2 = pcb.vias.iter().find(|v| v.net == sig2).expect("copied via");
        assert_eq!(via2.pos, [Nm::from_mm(66.0), Nm::from_mm(54.0)]);
        // The S2 pad 2 of R1 is on SIG_B, the net the copied copper joins.
        assert_eq!(pcb.pad_net(&pcb.footprints[fp(&pcb, "R1_B")], "2"), sig2);
        // The source channel is unchanged.
        assert_eq!(pcb.tracks.iter().filter(|t| t.net == sig1).count(), 1);
        assert_eq!(a1.pos, [Nm::from_mm(20.0), Nm::from_mm(20.0)]);
    }

    #[test]
    fn copy_twice_does_not_duplicate_and_collisions_are_skipped() {
        let mut pcb = laid_out();
        copy_channel_format(&mut pcb, "_A", &["_B".to_string()], None).unwrap();
        let again = copy_channel_format(&mut pcb, "_A", &["_B".to_string()], None).unwrap();
        assert_eq!(again[0].tracks, 0, "the same copper is already there");
        assert_eq!(again[0].vias, 0);

        // A foreign track crossing where the S2 copy would go is refused.
        let mut pcb = laid_out();
        let other = pcb.add_net("FOREIGN", NetClass::DEFAULT);
        let y = Nm::from_mm(54.0);
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::from_mm(55.0), y], [Nm::from_mm(75.0), y]],
            net: other,
        });
        let rep = copy_channel_format(&mut pcb, "_A", &["_B".to_string()], None).unwrap();
        assert_eq!(rep[0].tracks, 0, "{:?}", rep[0].skipped);
        assert!(rep[0].skipped.iter().any(|s| s.contains("not copied")), "{:?}", rep[0].skipped);
        let sig2 = pcb.net_by_name("SIG_B").unwrap();
        assert!(pcb.tracks.iter().all(|t| t.net != sig2));
    }

    #[test]
    fn unknown_channel_or_anchor_is_an_error() {
        let mut pcb = laid_out();
        assert!(copy_channel_format(&mut pcb, "_S9", &["_B".to_string()], None).is_err());
        assert!(copy_channel_format(&mut pcb, "_A", &["_B".to_string()], Some("U7")).is_err());
        assert!(copy_channel_format(&mut pcb, "_A", &["_A".to_string()], None).is_err());
        let ok = copy_channel_format(&mut pcb, "_A", &["_B".to_string()], Some("R2")).unwrap();
        assert_eq!(ok[0].footprints, 2);
    }

    #[test]
    fn entries_with_nothing_wired_keep_each_instances_in_net_apart() {
        // The same two instances, but each symbol has an entry IN and nothing on the top sheet is
        // wired to it: every instance's pin 1 is on its own IN net (the board gets IN_A and IN_B).
        let mut top = Sheet::default();
        let sym = |d: &str, y: f32| SheetSymbol {
            locked: false,
            pos: [100.0, y],
            size: [60.0, 40.0],
            designator: d.into(),
            child: "Child.SchDoc".into(),
            entries: vec![SheetEntry {
                name: "IN".into(),
                side: EntrySide::Left,
                offset: 20.0,
                io: PortIo::default(),
                len: None,
            }],
            colours: Default::default(),
            link: Default::default(),
        };
        top.sheet_symbols = vec![sym("S1", 100.0), sym("S2", 300.0)];
        let project = Project {
            docs: vec![
                Document {
                    id: 1,
                    name: "Top.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(top)),
                },
                Document {
                    id: 2,
                    name: "Child.SchDoc".into(),
                    kind: DocKind::Sheet(Box::new(child())),
                },
            ],
            ..Project::new("Test.PrjPcb".into())
        };
        let nl = extract(&project, &lib());
        let mut pcb = Pcb::default();
        let changes = eco::diff(&nl, &pcb);
        eco::apply(&mut pcb, &changes, &nl, &lib());
        let (s1, s2) = (pcb.net_by_name("IN_A").expect("IN_A"), pcb.net_by_name("IN_B").expect("IN_B"));
        assert_ne!(s1, s2);
        assert_eq!(pcb.pad_net(&pcb.footprints[fp(&pcb, "R1_A")], "1"), s1);
        assert_eq!(pcb.pad_net(&pcb.footprints[fp(&pcb, "R1_B")], "1"), s2);
        // A second diff finds nothing to change.
        assert!(eco::diff(&nl, &pcb).is_empty());
    }

    /// What each of the ten Objects-to-copy kinds holds on `pcb`, as text, in the order of
    /// `CopyRoomOptions::kinds`. A kind changes when its text does.
    fn kind_text(pcb: &Pcb, kind: usize) -> String {
        let cutout = |l: &Layer| *l == Layer::BoardCutout;
        let plain = |l: &Layer| !l.is_copper() && !cutout(l);
        match kind {
            0 => format!(
                "{:?}",
                pcb.footprints
                    .iter()
                    .map(|f| (f.designator.clone(), f.pos, f.rot_deg, f.bottom))
                    .collect::<Vec<_>>()
            ),
            1 => format!(
                "{:?}",
                pcb.footprints
                    .iter()
                    .map(|f| (f.designator_offset, f.designator_rot, f.designator_style.clone()))
                    .collect::<Vec<_>>()
            ),
            2 => format!("{:?}{:?}", pcb.tracks, pcb.arcs.iter().filter(|a| a.layer.is_copper()).collect::<Vec<_>>()),
            3 => format!("{:?}", pcb.vias),
            4 => format!(
                "{:?}{:?}{:?}",
                pcb.holes,
                pcb.pour_cutouts,
                pcb.lines.iter().filter(|l| cutout(&l.layer)).collect::<Vec<_>>()
            ),
            5 => format!("{:?}", pcb.pours),
            6 => format!("{:?}", pcb.texts.iter().map(|t| (t.layer, t.pos, t.text.clone())).collect::<Vec<_>>()),
            7 => format!(
                "{:?}{:?}{:?}",
                pcb.lines.iter().filter(|l| plain(&l.layer)).collect::<Vec<_>>(),
                pcb.graphics.iter().filter(|g| plain(&g.layer)).collect::<Vec<_>>(),
                pcb.arcs.iter().filter(|a| plain(&a.layer)).collect::<Vec<_>>()
            ),
            8 => format!("{:?}", pcb.fills.iter().map(|f| (f.layer, f.net, f.min, f.max)).collect::<Vec<_>>()),
            9 => format!("{:?}", pcb.keepouts),
            _ => unreachable!("ten kinds"),
        }
    }

    /// The channel `_A` of `laid_out` with one object of every kind in its room: a designator offset, a
    /// mechanical hole, a pour cutout, a line on the Board Cutout layer, a text, a line and a shape on
    /// mechanical layers, an arc on the channel's net, a keep-out, a copper fill, a region and a pour.
    fn with_every_kind() -> Pcb {
        let mut pcb = laid_out();
        let sig = pcb.net_by_name("SIG_A").unwrap();
        let t = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let r1 = fp(&pcb, "R1_A");
        pcb.footprints[r1].designator_offset = Some(t(1.0, -2.0));
        pcb.footprints[r1].designator_rot = 90.0;
        pcb.footprints[r1].designator_style = Some(TextStyle {
            bold: true,
            ..TextStyle::default()
        });
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Round,
            fab: crate::model::HoleFab::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: t(28.0, 18.0),
            diameter: Nm::from_mm(3.0),
        });
        pcb.pour_cutouts.push(PourCutout {
            locked: false,
            layer: Layer::Top,
            points: vec![t(18.0, 18.0), t(19.0, 18.0), t(18.0, 19.0)],
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::BoardCutout,
            a: t(17.5, 21.0),
            b: t(18.5, 21.0),
            width: Nm::from_mm(0.1),
        });
        pcb.texts.push(PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: Layer::TopOverlay,
            pos: t(21.0, 17.5),
            text: "TP".into(),
            height: Nm::from_mm(1.0),
            style: None,
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: t(18.0, 22.0),
            b: t(32.0, 22.0),
            width: Nm::from_mm(0.1),
        });
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::Mechanical(1),
            width: Nm::from_mm(0.1),
            shape: BoardShapeKind::Circle {
                c: t(25.0, 21.0),
                r: Nm::from_mm(0.5),
                filled: false,
            },
        });
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Mechanical(1),
            net: NetId::NONE,
            center: t(30.0, 21.5),
            radius: Nm::from_mm(0.5),
            start_deg: 0.0,
            end_deg: 180.0,
            width: Nm::from_mm(0.1),
        });
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: vec![t(19.0, 19.0), t(31.0, 19.0), t(31.0, 21.0), t(19.0, 21.0)],
            rules: KeepOutRules::default(),
        });
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: sig,
            center: t(22.0, 21.0),
            radius: Nm::from_mm(0.5),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.2),
        });
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: sig,
            min: t(23.0, 17.2),
            max: t(23.4, 17.6),
            rot_deg: 0.0,
        });
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Top,
            net: sig,
            outline: vec![t(26.0, 18.0), t(28.0, 18.0), t(27.0, 19.0)],
            cutouts: vec![],
            generated: None,
        });
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "P_A".into(),
            layer: Layer::Bottom,
            net: sig,
            outline: vec![t(17.5, 17.5), t(32.5, 17.5), t(32.5, 22.5), t(17.5, 22.5)],
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        pcb
    }

    #[test]
    fn copy_room_options_copy_every_kind_or_leave_it_alone() {
        let before = with_every_kind();
        // All kinds on, then each kind off in turn: the kind that is off keeps its text, the others change.
        for off in std::iter::once(None).chain((0..10).map(Some)) {
            let mut opts = CopyRoomOptions::default();
            if let Some(k) = off {
                *opts.kinds()[k].1 = false;
            }
            let mut pcb = before.clone();
            let reports = copy_channel_format_with(&mut pcb, "_A", &["_B".to_string()], None, &opts, None).unwrap();
            assert!(reports[0].skipped.is_empty(), "off {off:?}: {:?}", reports[0].skipped);
            for kind in 0..10 {
                let changed = kind_text(&pcb, kind) != kind_text(&before, kind);
                let label = CopyRoomOptions::default().kinds()[kind].0;
                if Some(kind) == off {
                    assert!(!changed, "{label} is off, yet it changed");
                } else {
                    assert!(changed, "{label} is on (off = {off:?}), yet nothing was copied");
                }
            }
        }
    }

    #[test]
    fn copy_room_options_copy_the_designator_offsets_of_the_source() {
        let mut pcb = with_every_kind();
        copy_channel_format(&mut pcb, "_A", &["_B".to_string()], None).unwrap();
        let (r1a, r1b) = (fp(&pcb, "R1_A"), fp(&pcb, "R1_B"));
        assert_eq!(pcb.footprints[r1b].designator_offset, Some([Nm::from_mm(1.0), Nm::from_mm(-2.0)]));
        assert_eq!(pcb.footprints[r1b].designator_rot, 90.0);
        assert_eq!(pcb.footprints[r1b].designator_style, pcb.footprints[r1a].designator_style);
        // Designators without components: the parts stay where they were, the offsets still come across.
        let mut p2 = with_every_kind();
        let opts = CopyRoomOptions {
            components: false,
            routing: false,
            ..CopyRoomOptions::default()
        };
        let r1b = fp(&p2, "R1_B");
        let pos_before = p2.footprints[r1b].pos;
        copy_channel_format_with(&mut p2, "_A", &["_B".to_string()], None, &opts, None).unwrap();
        assert_eq!(p2.footprints[r1b].pos, pos_before, "components are off");
        assert_eq!(p2.footprints[r1b].designator_offset, Some([Nm::from_mm(1.0), Nm::from_mm(-2.0)]));
    }
}
