//! Teardrops: copper regions (tagged `generated = "teardrop"`) joining tracks to pads
//! and vias.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::model::{BoardItem, Layer, NetId, Pcb, Region};
use crate::units::{Nm, Pt};

/// Tag of the regions this module generates (`Region::generated`).
pub const TAG: &str = "teardrop";

/// Curve samples per side of a teardrop.
const SIDE_STEPS: usize = 6;

/// A copper object of one layer, with what the teardrop rules need to know about it.
#[derive(Clone)]
struct Obj {
    item: BoardItem,
    net: NetId,
    /// Shape on the layer being processed.
    shape: Shape,
    /// Diameter of a pad (smallest side) or a via; `None` for other objects.
    host_size: Option<f64>,
    is_host: bool,
    bb: [f64; 4],
}

fn bbox(s: &Shape) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in s {
        for q in &p.outer {
            b[0] = b[0].min(q[0].0 as f64);
            b[1] = b[1].min(q[1].0 as f64);
            b[2] = b[2].max(q[0].0 as f64);
            b[3] = b[3].max(q[1].0 as f64);
        }
    }
    b
}

fn near(a: [f64; 4], b: [f64; 4], margin: f64) -> bool {
    a[0] - margin <= b[2] && b[0] - margin <= a[2] && a[1] - margin <= b[3] && b[1] - margin <= a[3]
}

fn net_of(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else {
                return NetId::NONE;
            };
            let Some(def) = pcb.def_of(f) else {
                return NetId::NONE;
            };
            def.pads.get(pad).map_or(NetId::NONE, |p| pcb.pad_net(f, &p.number))
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(NetId::NONE, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(NetId::NONE, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(NetId::NONE, |r| r.net),
        BoardItem::Pour(i) => pcb.pours.get(i).map_or(NetId::NONE, |p| p.net),
        _ => NetId::NONE,
    }
}

/// Copper objects with a shape on `layer`, with what the teardrop rules need to know about them.
fn objects_on(pcb: &Pcb, layer: Layer) -> Vec<Obj> {
    geom2d::layer_items(pcb, layer)
        .into_iter()
        .map(|(item, shape)| {
            let (host_size, is_host) = match item {
                BoardItem::Via(i) => (pcb.vias.get(i).map(|v| v.dia.0 as f64), true),
                BoardItem::Pad { .. } => {
                    let b = bbox(&shape);
                    (Some((b[2] - b[0]).min(b[3] - b[1])), true)
                }
                _ => (None, false),
            };
            let bb = bbox(&shape);
            Obj {
                item,
                net: net_of(pcb, item),
                shape,
                host_size,
                is_host,
                bb,
            }
        })
        .collect()
}

/// A small square around `p`: overlaps a shape exactly when `p` is on its copper.
fn point_shape(p: [f64; 2]) -> Shape {
    let d = 1000.0;
    let ring = [[p[0] - d, p[1] - d], [p[0] + d, p[1] - d], [p[0] + d, p[1] + d], [p[0] - d, p[1] + d]];
    vec![Polygon {
        outer: ring.iter().map(|q| [Nm(q[0].round() as i64), Nm(q[1].round() as i64)]).collect(),
        holes: vec![],
    }]
}

/// The teardrop outline as nanometre points: a funnel from `e` (the track end, at the centre of
/// the pad or via) along `dir`, `base` wide at the pad, `tip_len` long, narrowing to `track_w`.
fn funnel(e: [f64; 2], dir: [f64; 2], base: f64, track_w: f64, tip_len: f64) -> Vec<Pt> {
    let perp = [-dir[1], dir[0]];
    let at = |x: f64, y: f64| -> Pt {
        let px = e[0] + x * dir[0] + y * perp[0];
        let py = e[1] + x * dir[1] + y * perp[1];
        [Nm(px.round() as i64), Nm(py.round() as i64)]
    };
    // Half width along the funnel: base / 2 at the pad, track width / 2 at the tip, with a
    // tangent parallel to the track at the tip.
    let half = |t: f64| track_w / 2.0 + (base / 2.0 - track_w / 2.0) * (1.0 - t).powi(2);
    let mut left = Vec::new();
    let mut right = Vec::new();
    for i in 0..=SIDE_STEPS {
        let t = i as f64 / SIDE_STEPS as f64;
        let x = t * tip_len;
        left.push(at(x, half(t)));
        right.push(at(x, -half(t)));
    }
    right.reverse();
    left.extend(right);
    left
}

/// Removes every teardrop region. Returns how many were removed.
pub fn remove_teardrops(pcb: &mut Pcb) -> usize {
    let before = pcb.regions.len();
    pcb.regions.retain(|r| r.generated.as_deref() != Some(TAG));
    before - pcb.regions.len()
}

/// Adds teardrops on every track end that meets a pad or via (replacing existing ones). Returns the count.
///
/// A track end qualifies when it lies on the copper of a pad or via on the track's layer, and that
/// pad or via has the track's net (any pad or via when the track has none). The teardrop starts at
/// the track end with `width_ratio` times the pad or via size (at most that size, at least the track
/// width) and runs `length_ratio` times that size beyond the pad edge, narrowing to the track width.
/// A teardrop that would come closer than the clearance rule to other copper is not placed.
pub fn add_teardrops(pcb: &mut Pcb, length_ratio: f64, width_ratio: f64) -> usize {
    remove_teardrops(pcb);
    if !(length_ratio > 0.0 && width_ratio > 0.0) {
        return 0;
    }
    let width_ratio = width_ratio.min(1.0);
    let mut count = 0;
    let mut layers: Vec<(Layer, Vec<Obj>)> = Vec::new();
    for ti in 0..pcb.tracks.len() {
        let track = pcb.tracks[ti].clone();
        let n = track.points.len();
        if n < 2 {
            continue;
        }
        for at_start in [true, false] {
            let (e, nb, seg) = if at_start {
                (track.points[0], track.points[1], 0)
            } else {
                (track.points[n - 1], track.points[n - 2], n - 2)
            };
            let li = match layers.iter().position(|(l, _)| *l == track.layer) {
                Some(i) => i,
                None => {
                    layers.push((track.layer, objects_on(pcb, track.layer)));
                    layers.len() - 1
                }
            };
            let objs = &layers[li].1;
            let e_f = [e[0].0 as f64, e[1].0 as f64];
            let probe = point_shape(e_f);
            let Some(host) = objs
                .iter()
                .find(|o| o.is_host && (track.net.is_none() || o.net == track.net) && geom2d::distance(&probe, &o.shape).0 == Nm::ZERO)
            else {
                continue;
            };
            let host = host.clone();
            let Some(size) = host.host_size.filter(|s| *s > 0.0) else {
                continue;
            };
            let (dx, dy) = (nb[0].0 as f64 - e_f[0], nb[1].0 as f64 - e_f[1]);
            let seg_len = dx.hypot(dy);
            if seg_len <= 0.0 {
                continue;
            }
            let dir = [dx / seg_len, dy / seg_len];
            let radius = size / 2.0;
            let w = track.width.0 as f64;
            let base = (width_ratio * size).min(size).max(w.min(size));
            // The taper must leave the pad and fit on the first segment of the track.
            let tip_len = (radius + length_ratio * size).min(seg_len * 0.98);
            if tip_len <= radius {
                continue;
            }
            let pts = funnel(e_f, dir, base, w, tip_len);
            let shape: Shape = vec![Polygon {
                outer: pts.clone(),
                holes: vec![],
            }];
            let tb = bbox(&shape);
            let own_seg = BoardItem::TrackSeg { track: ti, seg };
            let props = pcb.item_props(own_seg);
            let mut blocked = false;
            for o in objs.iter() {
                if o.item == host.item || o.item == own_seg || matches!(o.item, BoardItem::TrackSeg { track, .. } if track == ti) {
                    continue;
                }
                if !track.net.is_none() && o.net == track.net {
                    continue;
                }
                let clr = pcb.rules.clearance(&props, &pcb.item_props(o.item)).0 as f64;
                if !near(tb, o.bb, clr) {
                    continue;
                }
                if geom2d::distance(&shape, &o.shape).0 .0 < clr as i64 {
                    blocked = true;
                    break;
                }
            }
            if blocked {
                continue;
            }
            pcb.regions.push(Region {
                locked: false,
                layer: track.layer,
                net: track.net,
                outline: pts,
                cutouts: vec![],
                generated: Some(TAG.into()),
            });
            let index = pcb.regions.len() - 1;
            layers[li].1.push(Obj {
                item: BoardItem::Region(index),
                net: track.net,
                shape,
                host_size: None,
                is_host: false,
                bb: tb,
            });
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Track, Via};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, dia: f64, net: NetId) {
        pcb.vias.push(Via {
            pos: mm(x, y),
            dia: Nm::from_mm(dia),
            hole: Nm::from_mm(dia / 2.0),
            net,
            ..Default::default()
        });
    }

    fn track(pcb: &mut Pcb, layer: Layer, width: f64, pts: &[(f64, f64)], net: NetId) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: pts.iter().map(|(x, y)| mm(*x, *y)).collect(),
            net,
        });
    }

    fn tagged(pcb: &Pcb) -> Vec<&Region> {
        pcb.regions.iter().filter(|r| r.generated.as_deref() == Some(TAG)).collect()
    }

    /// Via of net A at (10, 10), a 0.25 mm track of net A running right from it.
    fn via_and_track() -> (Pcb, NetId) {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        via(&mut pcb, 10.0, 10.0, 0.8, a);
        track(&mut pcb, Layer::Top, 0.25, &[(10.0, 10.0), (20.0, 10.0)], a);
        (pcb, a)
    }

    #[test]
    fn teardrop_on_a_via_end_is_one_tagged_region_joining_via_and_track() {
        let (mut pcb, a) = via_and_track();
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 1);
        let regs = tagged(&pcb);
        assert_eq!(regs.len(), 1);
        let r = regs[0];
        assert_eq!((r.layer, r.net), (Layer::Top, a));
        // Within the via size: the taper runs radius + length (1.2 mm) along the track and is at most
        // the via diameter (0.8 mm) wide.
        let (cx, cy) = (Nm::from_mm(10.0).0 as f64, Nm::from_mm(10.0).0 as f64);
        for p in &r.outline {
            let (along, across) = (p[0].0 as f64 - cx, p[1].0 as f64 - cy);
            assert!(along >= -2.0 && along <= 1.2e6 + 2.0, "along {along} nm");
            assert!(across.abs() <= 0.4e6 + 2.0, "across {across} nm");
        }
        // Joined (overlapping) to the via and to the track.
        let shape = vec![Polygon {
            outer: r.outline.clone(),
            holes: vec![],
        }];
        let via_shape = geom2d::item_shape(&pcb, BoardItem::Via(0), Layer::Top);
        let track_shape = geom2d::item_shape(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, Layer::Top);
        assert_eq!(geom2d::distance(&shape, &via_shape).0, Nm::ZERO);
        assert_eq!(geom2d::distance(&shape, &track_shape).0, Nm::ZERO);
    }

    #[test]
    fn no_teardrop_when_another_net_track_is_too_close() {
        let (mut pcb, _) = via_and_track();
        let b = pcb.add_net("B", "Default");
        // Its lower edge is 0.175 mm from the teardrop (0.2 mm clearance).
        track(&mut pcb, Layer::Top, 0.25, &[(8.0, 10.7), (22.0, 10.7)], b);
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 0);
        assert!(tagged(&pcb).is_empty());
    }

    #[test]
    fn a_far_other_net_track_does_not_block() {
        let (mut pcb, _) = via_and_track();
        let b = pcb.add_net("B", "Default");
        track(&mut pcb, Layer::Top, 0.25, &[(8.0, 12.0), (22.0, 12.0)], b);
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 1);
    }

    #[test]
    fn add_replaces_old_teardrops_and_remove_deletes_them() {
        let (mut pcb, _) = via_and_track();
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 1);
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 1);
        assert_eq!(tagged(&pcb).len(), 1);
        assert_eq!(remove_teardrops(&mut pcb), 1);
        assert!(tagged(&pcb).is_empty());
        assert_eq!(pcb.regions.len(), 0);
    }

    #[test]
    fn a_track_end_away_from_any_pad_gets_nothing() {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        track(&mut pcb, Layer::Top, 0.25, &[(10.0, 10.0), (20.0, 10.0)], a);
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 0);
    }

    #[test]
    fn a_pad_of_another_net_gets_no_teardrop() {
        let (mut pcb, _) = via_and_track();
        let b = pcb.add_net("B", "Default");
        pcb.vias[0].net = b;
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), 0);
    }

    #[test]
    fn demo_board_teardrop_count() {
        let ws = crate::model::demo_workspace();
        let mut pcb = ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| match &d.kind {
                crate::model::DocKind::Pcb(p) if d.name == "DemoBoard.PcbDoc" => Some((**p).clone()),
                _ => None,
            })
            .expect("demo board");
        let n = add_teardrops(&mut pcb, 1.0, 1.0);
        assert_eq!(tagged(&pcb).len(), n);
        assert_eq!(add_teardrops(&mut pcb, 1.0, 1.0), n);
        assert_eq!(remove_teardrops(&mut pcb), n);
        println!("demo board teardrops: {n}");
    }
}
