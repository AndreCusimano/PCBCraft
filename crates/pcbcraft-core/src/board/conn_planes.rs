//! Plane connections: an object of net N that overlaps the positive copper of net N on a
//! negative plane layer is connected to that plane, so all such objects form one cluster and need no
//! tracks between them. Plane copper of another net is not joined here: DRC reports it (short or
//! clearance). The plane copper itself comes from `board::planes`.

use super::geom2d::{self, Shape};
use super::planes;
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};

/// Positive copper of every plane layer of the board as (layer, net, shape). Empty without plane layers.
pub fn areas(pcb: &Pcb) -> Vec<(Layer, NetId, Shape)> {
    pcb.stackup
        .plane_layers()
        .into_iter()
        .flat_map(|l| planes::plane_copper(pcb, l).into_iter().map(move |(net, shape)| (l, net, shape)))
        .collect()
}

/// Pairs of indices into `items` to union: every item of the area's net that overlaps the area on
/// the area's layer joins the others that do. `nets[i]` is the net of `items[i]`.
pub fn joins(pcb: &Pcb, items: &[BoardItem], nets: &[NetId], areas: &[(Layer, NetId, Shape)]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    for (layer, net, area) in areas {
        if net.is_none() {
            continue;
        }
        let mut first: Option<usize> = None;
        for (i, &item) in items.iter().enumerate() {
            if nets[i] != *net || !touches(pcb, item, *layer, area) {
                continue;
            }
            match first {
                None => first = Some(i),
                Some(f) => out.push((f, i)),
            }
        }
    }
    out
}

/// Whether `item` has copper on `layer` that overlaps `area` (edge contact does not count).
pub fn touches(pcb: &Pcb, item: BoardItem, layer: Layer, area: &Shape) -> bool {
    let Some((lo, hi)) = bounds(area) else { return false };
    let shape = geom2d::item_shape(pcb, item, layer);
    let Some((ilo, ihi)) = bounds(&shape) else { return false };
    if ihi[0] < lo[0] || ilo[0] > hi[0] || ihi[1] < lo[1] || ilo[1] > hi[1] {
        return false;
    }
    !geom2d::intersection(&shape, area).is_empty()
}

/// Bounding box (min, max) of the outer rings of a shape, or `None` when it is empty.
pub fn bounds(shape: &Shape) -> Option<(Pt, Pt)> {
    let mut lo = [i64::MAX; 2];
    let mut hi = [i64::MIN; 2];
    for p in shape.iter().flat_map(|poly| poly.outer.iter()) {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k].0);
            hi[k] = hi[k].max(p[k].0);
        }
    }
    (lo[0] <= hi[0]).then(|| ([Nm(lo[0]), Nm(lo[1])], [Nm(hi[0]), Nm(hi[1])]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::connectivity::{analyze_areas, ratsnest};
    use crate::board::geom2d::Polygon;
    use crate::model::{Stackup, Via};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A fake plane area: a rectangle with square holes (what `plane_copper` would return). Holes are
    /// given as (centre x, centre y, half side).
    fn fake_area(x0: f64, y0: f64, x1: f64, y1: f64, holes: &[(f64, f64, f64)]) -> Shape {
        let sq = |x: f64, y: f64, r: f64| vec![pt(x - r, y - r), pt(x + r, y - r), pt(x + r, y + r), pt(x - r, y + r)];
        vec![Polygon {
            outer: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)],
            holes: holes.iter().map(|&(x, y, r)| sq(x, y, r)).collect(),
        }]
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, net: u32) {
        pcb.vias.push(Via {
            pos: pt(x, y),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(net),
            ..Default::default()
        });
    }

    /// Two vias of net 1 at x = -5 and x = 5, and a via of net 2 at (0, 3), on a 4-layer board.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(4);
        via(&mut pcb, -5.0, 0.0, 1);
        via(&mut pcb, 5.0, 0.0, 1);
        via(&mut pcb, 0.0, 3.0, 2);
        pcb
    }

    fn items_and_nets(pcb: &Pcb) -> (Vec<BoardItem>, Vec<NetId>) {
        let items: Vec<BoardItem> = (0..pcb.vias.len()).map(BoardItem::Via).collect();
        let nets = pcb.vias.iter().map(|v| v.net).collect();
        (items, nets)
    }

    #[test]
    fn same_net_vias_inside_the_plane_are_joined_through_it() {
        let pcb = board();
        let (items, nets) = items_and_nets(&pcb);
        // A hole around the net 2 via keeps it out of the net 1 plane.
        let area = vec![(Layer::Mid(1), NetId(1), fake_area(-10.0, -10.0, 10.0, 10.0, &[(0.0, 3.0, 1.0)]))];
        assert_eq!(joins(&pcb, &items, &nets, &area), vec![(0, 1)]);
    }

    #[test]
    fn the_plane_removes_the_rat_line_between_the_vias() {
        let pcb = board();
        let area = vec![(Layer::Mid(1), NetId(1), fake_area(-10.0, -10.0, 10.0, 10.0, &[(0.0, 3.0, 1.0)]))];
        let without = analyze_areas(&pcb, &[]);
        assert_eq!(ratsnest(&pcb, &without).len(), 1);
        let with = analyze_areas(&pcb, &area);
        assert!(ratsnest(&pcb, &with).is_empty());
    }

    #[test]
    fn a_via_cut_out_of_the_plane_is_not_joined() {
        // The clearance hole sits around the first via: it has no copper of its plane there.
        let pcb = board();
        let (items, nets) = items_and_nets(&pcb);
        let area = vec![(Layer::Mid(1), NetId(1), fake_area(-10.0, -10.0, 10.0, 10.0, &[(-5.0, 0.0, 1.0)]))];
        assert!(joins(&pcb, &items, &nets, &area).is_empty());
        let conn = analyze_areas(&pcb, &area);
        assert_eq!(ratsnest(&pcb, &conn).len(), 1);
    }

    #[test]
    fn a_plane_of_another_net_joins_nothing_of_net_1_or_2() {
        let pcb = board();
        let (items, nets) = items_and_nets(&pcb);
        let area = vec![(Layer::Mid(1), NetId(3), fake_area(-10.0, -10.0, 10.0, 10.0, &[]))];
        assert!(joins(&pcb, &items, &nets, &area).is_empty());
    }

    #[test]
    fn an_area_that_does_not_reach_the_vias_joins_nothing() {
        let pcb = board();
        let (items, nets) = items_and_nets(&pcb);
        let far = vec![(Layer::Mid(2), NetId(1), fake_area(20.0, 20.0, 30.0, 30.0, &[]))];
        assert!(joins(&pcb, &items, &nets, &far).is_empty());
    }

    #[test]
    fn bounds_of_a_shape() {
        let b = bounds(&fake_area(-1.0, -2.0, 3.0, 4.0, &[])).expect("non-empty");
        assert_eq!(b, (pt(-1.0, -2.0), pt(3.0, 4.0)));
        assert!(bounds(&vec![]).is_none());
    }
}
