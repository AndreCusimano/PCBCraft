//! Rooms on the board: moving a room with its parts, resizing it by its handles, drawing the handles,
//! and Copy Room Format (the channel copy of `project::channels` between rooms of one sheet).
//!
//! Membership is by assignment (`Room.components`, footprint uids), never by geometry. Moving a room
//! moves its unlocked members and the copper that belongs to them: a track or via on a net that only
//! the members use, whose points lie inside the room or on a member pad. Resizing changes the room's
//! outline only.

use std::collections::HashSet;

use emath::Pos2;

use super::lock as selection;
use super::PcbSel;
use crate::model::{NetId, Pcb, Room};
use crate::pcb_geom::geom::pads_world;
use crate::project::channels::{self, ChannelReport, CopyRoomOptions};
use crate::units::{Nm, Pt};

/// Board nm to mm pair.
pub fn mm2(p: Pt) -> (f64, f64) {
    (p[0].0 as f64 / 1e6, p[1].0 as f64 / 1e6)
}

/// Even-odd point in polygon test on board nanometres (the boundary counts as inside).
pub fn point_in(poly: &[Pt], p: Pt) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let (px, py) = mm2(p);
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (x1, y1) = mm2(poly[i]);
        let (x2, y2) = mm2(poly[(i + 1) % n]);
        if (y1 > py) != (y2 > py) {
            let x = x1 + (py - y1) * (x2 - x1) / (y2 - y1);
            if px < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Indices of the footprints that are members of room `ri` (by uid).
pub fn member_indices(pcb: &Pcb, ri: usize) -> Vec<usize> {
    let Some(r) = pcb.rooms.get(ri) else { return vec![] };
    (0..pcb.footprints.len())
        .filter(|&k| pcb.footprints[k].uid != 0 && r.components.contains(&pcb.footprints[k].uid))
        .collect()
}

/// The refusal of a move of room `ri` when one of its members is locked: "Cannot move room R1: R2 is locked".
pub fn blocked(pcb: &Pcb, ri: usize) -> Option<String> {
    let r = pcb.rooms.get(ri)?;
    let names: Vec<String> = member_indices(pcb, ri)
        .into_iter()
        .filter(|&k| pcb.footprints[k].locked)
        .map(|k| pcb.footprints[k].designator.clone())
        .collect();
    selection::locked_notice(&names).map(|n| format!("Cannot move room {}: {n}", r.name))
}

/// Nets that only the members of room `ri` use (every pad on them is a member's; NetId::NONE excluded).
pub fn local_nets(pcb: &Pcb, members: &[usize]) -> HashSet<NetId> {
    let mut member_nets: HashSet<NetId> = HashSet::new();
    let mut other_nets: HashSet<NetId> = HashSet::new();
    for (k, f) in pcb.footprints.iter().enumerate() {
        for (_, id) in &f.pad_nets {
            if id.is_none() {
                continue;
            }
            if members.contains(&k) {
                member_nets.insert(*id);
            } else {
                other_nets.insert(*id);
            }
        }
    }
    member_nets.difference(&other_nets).copied().collect()
}

/// The copper that moves with room `ri`: (track indices, via indices).
pub fn local_copper(pcb: &Pcb, ri: usize) -> (Vec<usize>, Vec<usize>) {
    let Some(room) = pcb.rooms.get(ri) else { return (vec![], vec![]) };
    let members = member_indices(pcb, ri);
    let local = local_nets(pcb, &members);
    // Pad centres of the members, in mm (a track end within 0.05 mm of one counts as on the member).
    let mut pads: Vec<(f64, f64)> = vec![];
    for &k in &members {
        let f = &pcb.footprints[k];
        for p in pads_world(pcb, f) {
            pads.push((p.x as f64, p.y as f64));
        }
    }
    let on_pad = |q: Pt| {
        let (x, y) = mm2(q);
        pads.iter().any(|(px, py)| ((px - x).powi(2) + (py - y).powi(2)).sqrt() <= 0.05)
    };
    let inside_or_pad = |q: Pt| point_in(&room.outline, q) || on_pad(q);
    let tracks = pcb
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| local.contains(&t.net) && !t.points.is_empty() && t.points.iter().all(|q| inside_or_pad(*q)))
        .map(|(i, _)| i)
        .collect();
    let vias = pcb
        .vias
        .iter()
        .enumerate()
        .filter(|(_, v)| local.contains(&v.net) && point_in(&room.outline, v.pos))
        .map(|(i, _)| i)
        .collect();
    (tracks, vias)
}

pub fn shift(p: &mut Pt, d: Pt) {
    p[0] += d[0];
    p[1] += d[1];
}

/// Drag of a room by its interior: its first outline corner goes to `target` (nm), the members follow
/// (see `move_room`). False when a member is locked or nothing moves.
pub fn drag_to(pcb: &mut Pcb, ri: usize, target: Pt) -> bool {
    let Some(c) = pcb.rooms.get(ri).and_then(|r| r.outline.first().copied()) else {
        return false;
    };
    move_room(pcb, ri, [target[0] - c[0], target[1] - c[1]])
}

/// Moves room `ri` by `d` (nm) with its unlocked members and their local copper. Refused (false) when a
/// member is locked (see `blocked`) or nothing moves.
pub fn move_room(pcb: &mut Pcb, ri: usize, d: Pt) -> bool {
    if d == [Nm::ZERO; 2] || ri >= pcb.rooms.len() || blocked(pcb, ri).is_some() {
        return false;
    }
    let (tracks, vias) = local_copper(pcb, ri);
    let members = member_indices(pcb, ri);
    for q in pcb.rooms[ri].outline.iter_mut() {
        shift(q, d);
    }
    for k in members {
        shift(&mut pcb.footprints[k].pos, d);
    }
    for t in tracks {
        for q in pcb.tracks[t].points.iter_mut() {
            shift(q, d);
        }
    }
    for v in vias {
        shift(&mut pcb.vias[v].pos, d);
    }
    true
}

/// Handles of a room in the order TL, T, TR, R, BR, B, BL, L as (column, row) of the 3 x 3 grid of its box.
pub const HANDLE_CELLS: [(u8, u8); 8] = [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2), (1, 2), (0, 2), (0, 1)];

/// Box of the room outline in nm: (min, max).
pub fn room_box(room: &Room) -> Option<(Pt, Pt)> {
    let xs = room.outline.iter().map(|p| p[0].0);
    let ys = room.outline.iter().map(|p| p[1].0);
    let (x0, x1) = (xs.clone().min()?, xs.max()?);
    let (y0, y1) = (ys.clone().min()?, ys.max()?);
    Some(([Nm(x0), Nm(y0)], [Nm(x1), Nm(y1)]))
}

/// The eight handle positions of room `ri` in nm (see `HANDLE_CELLS`).
pub fn handle_points(pcb: &Pcb, ri: usize) -> Vec<Pt> {
    let Some((mn, mx)) = pcb.rooms.get(ri).and_then(room_box) else {
        return vec![];
    };
    let xs = [mn[0].0, (mn[0].0 + mx[0].0) / 2, mx[0].0];
    let ys = [mn[1].0, (mn[1].0 + mx[1].0) / 2, mx[1].0];
    HANDLE_CELLS.iter().map(|&(cx, cy)| [Nm(xs[cx as usize]), Nm(ys[cy as usize])]).collect()
}

/// The handle of the selected room under the board point `w` (mm), if any.
pub fn handle_at(pcb: &Pcb, sel: PcbSel, w: Pos2, tol_mm: f32) -> Option<u8> {
    let PcbSel::Room(ri) = sel else { return None };
    // A locked room shows no handles (like a locked track).
    if selection::is_locked(pcb, sel) {
        return None;
    }
    handle_points(pcb, ri)
        .iter()
        .position(|h| {
            let (x, y) = mm2(*h);
            ((x as f32 - w.x).powi(2) + (y as f32 - w.y).powi(2)).sqrt() <= tol_mm
        })
        .map(|i| i as u8)
}

/// Smallest room side kept by a resize (nm).
pub const MIN_SIDE: i64 = 1_000_000;

/// Resizes room `ri` by handle `h` so that the handle lands on `target`. Only the outline changes: the
/// members stay where they are. False when nothing changes or the room would be too small.
pub fn resize_to(pcb: &mut Pcb, ri: usize, h: u8, target: Pt) -> bool {
    let Some(room) = pcb.rooms.get(ri) else { return false };
    let Some((mn, mx)) = room_box(room) else { return false };
    let Some(&(cx, cy)) = HANDLE_CELLS.get(h as usize) else { return false };
    let (mut nx0, mut ny0, mut nx1, mut ny1) = (mn[0].0, mn[1].0, mx[0].0, mx[1].0);
    match cx {
        0 => nx0 = target[0].0,
        2 => nx1 = target[0].0,
        _ => {}
    }
    match cy {
        0 => ny0 = target[1].0,
        2 => ny1 = target[1].0,
        _ => {}
    }
    if nx1 - nx0 < MIN_SIDE || ny1 - ny0 < MIN_SIDE {
        return false;
    }
    let (ox0, oy0, ox1, oy1) = (mn[0].0, mn[1].0, mx[0].0, mx[1].0);
    if (nx0, ny0, nx1, ny1) == (ox0, oy0, ox1, oy1) {
        return false;
    }
    let map = |v: i64, o0: i64, o1: i64, n0: i64, n1: i64| -> i64 {
        if o1 == o0 {
            return v;
        }
        n0 + ((v - o0) as f64 * (n1 - n0) as f64 / (o1 - o0) as f64).round() as i64
    };
    for q in pcb.rooms[ri].outline.iter_mut() {
        q[0] = Nm(map(q[0].0, ox0, ox1, nx0, nx1));
        q[1] = Nm(map(q[1].0, oy0, oy1, ny0, ny1));
    }
    true
}

/// Copy Room Format: the placement and routing of room `source` (of a sheet with several instances) is
/// copied to each room of `targets` (other instances of the same sheet). The target rooms keep their
/// shape and move with their parts. `opts` picks the kinds copied (Objects to copy); the objects copied are the
/// ones inside the source room's outline. Returns the channel report of each target, or an error text.
pub fn copy_room_format(pcb: &mut Pcb, source: &str, targets: &[String], opts: &CopyRoomOptions) -> Result<Vec<ChannelReport>, String> {
    let src = pcb
        .rooms
        .iter()
        .find(|r| r.name == source && !r.sheet.is_empty())
        .cloned()
        .ok_or_else(|| format!("No sheet room called {source}"))?;
    let base = crate::netlist::rooms_gen::sheet_base(&src.sheet).to_string();
    let suffix_of = |name: &str| name.strip_prefix(base.as_str()).unwrap_or("").to_string();
    let src_suffix = suffix_of(&src.name);
    if src_suffix.is_empty() {
        return Err(format!("Room {source} is the only instance of its sheet: no other room to copy to"));
    }
    let mut tgt_suffixes = vec![];
    let mut tgt_names = vec![];
    for t in targets {
        let Some(r) = pcb.rooms.iter().find(|r| r.name == *t) else {
            return Err(format!("No room called {t}"));
        };
        if r.sheet != src.sheet {
            return Err(format!("Room {t} comes from another sheet ({})", r.sheet));
        }
        tgt_suffixes.push(suffix_of(&r.name));
        tgt_names.push(t.clone());
    }
    if tgt_names.is_empty() {
        return Err("No target room chosen".into());
    }
    // Target rooms take the shape of the source room, placed over their parts: the source outline moved by the
    // shift of the source's member centroid to the target's (the copied parts keep the source's layout).
    let centroid = |pcb: &Pcb, ri: usize| -> Option<(f64, f64)> {
        let m = member_indices(pcb, ri);
        if m.is_empty() {
            return None;
        }
        let (sx, sy) = m.iter().fold((0.0, 0.0), |(x, y), &k| {
            (x + pcb.footprints[k].pos[0].0 as f64, y + pcb.footprints[k].pos[1].0 as f64)
        });
        Some((sx / m.len() as f64, sy / m.len() as f64))
    };
    let src_at = pcb.rooms.iter().position(|r| r.name == source).and_then(|ri| centroid(pcb, ri));
    let region = (src.outline.len() >= 3).then_some(src.outline.as_slice());
    let reports = channels::copy_channel_format_with(pcb, &src_suffix, &tgt_suffixes, None, opts, region)?;
    if !opts.components {
        return Ok(reports); // the parts did not move, so the rooms keep their shape
    }
    for n in &tgt_names {
        let Some(ri) = pcb.rooms.iter().position(|r| r.name == *n) else { continue };
        let (Some((sx, sy)), Some((tx, ty))) = (src_at, centroid(pcb, ri)) else {
            continue;
        };
        let d = [Nm((tx - sx).round() as i64), Nm((ty - sy).round() as i64)];
        let mut outline = src.outline.clone();
        for q in outline.iter_mut() {
            shift(q, d);
        }
        pcb.rooms[ri].outline = outline;
    }
    Ok(reports)
}
