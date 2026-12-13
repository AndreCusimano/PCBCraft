//! Shared precomputed context for the DRC checks: the copper objects of the board with their
//! shapes on every copper layer, and an rstar index per layer for the broad phase. Built once per
//! check run with `build`; the checks may use it or work straight from `board::geom2d`.

use crate::board::geom2d::{self, Shape};
use crate::board::prim::{self, Prim};
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};
use rstar::{RTree, RTreeObject, AABB};

/// A copper object on one layer.
#[derive(Clone, Debug)]
pub struct Entry {
    pub item: BoardItem,
    /// Net of the object (`NetId::NONE` when it has none).
    pub net: NetId,
    /// Properties the rule scopes are matched against.
    pub props: ObjectProps,
    /// The object's shape on this layer (never empty).
    pub shape: Shape,
    /// The exact round primitive of the shape, when the object is one (track segment, arc, via,
    /// round or oval pad). Distances use it instead of the polygon `shape`; see `distance`.
    pub prim: Option<Prim>,
    /// Bounding box (min, max) of the shape, in nm.
    pub bbox: ([f64; 2], [f64; 2]),
}

/// Gap between two copper entries of one layer, with the points on each: exact when both are
/// round primitives, edge by edge when one is, the polygons otherwise.
pub fn distance(a: &Entry, b: &Entry) -> (Nm, Pt, Pt) {
    match (&a.prim, &b.prim) {
        (Some(p), Some(q)) => prim::distance(p, q),
        (Some(p), None) => prim::shape_distance(p, &b.shape),
        (None, Some(q)) => {
            let (d, pb, pa) = prim::shape_distance(q, &a.shape);
            (d, pa, pb)
        }
        (None, None) => geom2d::distance(&a.shape, &b.shape),
    }
}

/// Index entry: the position of an `Entry` in its layer and its bounding box.
struct Indexed {
    idx: usize,
    env: AABB<[f64; 2]>,
}

impl RTreeObject for Indexed {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.env
    }
}

/// The copper objects of one layer with their index.
pub struct LayerCtx {
    pub layer: Layer,
    pub entries: Vec<Entry>,
    tree: RTree<Indexed>,
}

impl LayerCtx {
    /// Indices of the entries whose bounding box meets the box (min, max) in nm.
    pub fn query(&self, min: [f64; 2], max: [f64; 2]) -> Vec<usize> {
        self.tree
            .locate_in_envelope_intersecting(&AABB::from_corners(min, max))
            .map(|i| i.idx)
            .collect()
    }
}

/// Every copper layer of the board (the stackup's copper layers, or Top and Bottom when the
/// stackup is empty).
pub struct Ctx {
    pub layers: Vec<LayerCtx>,
}

/// Objects that take part in the copper checks: pads, track segments, vias, arcs, fills, regions
/// and pours. Texts, lines and keep-outs are not copper for the clearance check.
fn is_copper_item(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Pad { .. }
            | BoardItem::TrackSeg { .. }
            | BoardItem::Via(_)
            | BoardItem::Arc(_)
            | BoardItem::Fill(_)
            | BoardItem::Region(_)
            | BoardItem::Pour(_)
    )
}

/// The net an object belongs to. A pad takes the net its footprint gives its pad number.
pub fn net_of(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else { return NetId::NONE };
            let Some(def_pad) = pcb.def_of(f).and_then(|d| d.pads.get(pad)) else {
                return NetId::NONE;
            };
            f.pad_nets.iter().find(|(n, _)| *n == def_pad.number).map_or(NetId::NONE, |(_, id)| *id)
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(NetId::NONE, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(NetId::NONE, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(NetId::NONE, |r| r.net),
        BoardItem::Pour(i) => pcb.pours.get(i).map_or(NetId::NONE, |p| p.net),
        BoardItem::Text(_) | BoardItem::Line(_) | BoardItem::KeepOut(_) | BoardItem::Outline => NetId::NONE,
    }
}

/// Bounding box (min, max) of a shape's outer rings, or `None` when the shape is empty.
fn bbox_of(shape: &Shape) -> Option<([f64; 2], [f64; 2])> {
    let mut min = [f64::MAX; 2];
    let mut max = [f64::MIN; 2];
    let mut any = false;
    for poly in shape {
        for p in &poly.outer {
            any = true;
            for k in 0..2 {
                let c = p[k].0 as f64;
                min[k] = min[k].min(c);
                max[k] = max[k].max(c);
            }
        }
    }
    any.then_some((min, max))
}

/// Builds the context: per copper layer, every copper object with a non-empty shape on that layer.
pub fn build(pcb: &Pcb) -> Ctx {
    let mut layers = pcb.stackup.copper_layers();
    if layers.is_empty() {
        layers = vec![Layer::Top, Layer::Bottom];
    }
    // `all_items` does not list the pours (they are not copper for every consumer), so they are added here.
    let mut items: Vec<BoardItem> = geom2d::all_items(pcb).into_iter().filter(is_copper_item).collect();
    items.extend((0..pcb.pours.len()).map(BoardItem::Pour));
    let layers = layers
        .into_iter()
        .map(|layer| {
            let entries: Vec<Entry> = items
                .iter()
                .filter_map(|&item| {
                    let shape = geom2d::item_shape(pcb, item, layer);
                    let bbox = bbox_of(&shape)?;
                    let prim = prim::item_prim(pcb, item, layer);
                    Some(Entry {
                        item,
                        net: net_of(pcb, item),
                        props: pcb.item_props(item),
                        shape,
                        prim,
                        bbox,
                    })
                })
                .collect();
            let tree = RTree::bulk_load(
                entries
                    .iter()
                    .enumerate()
                    .map(|(idx, e)| Indexed {
                        idx,
                        env: AABB::from_corners(e.bbox.0, e.bbox.1),
                    })
                    .collect(),
            );
            LayerCtx { layer, entries, tree }
        })
        .collect();
    Ctx { layers }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pour, PourPoly};
    use crate::units::Nm;

    #[test]
    fn filled_pours_are_copper_of_their_net() {
        let mut pcb = Pcb::default();
        let sq = |x0: f64, y0: f64, x1: f64, y1: f64| {
            vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y1)],
                [Nm::from_mm(x0), Nm::from_mm(y1)],
            ]
        };
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId(3),
            outline: sq(0.0, 0.0, 10.0, 10.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: sq(1.0, 1.0, 9.0, 9.0),
                holes: vec![],
            }],
        });
        let ctx = build(&pcb);
        let top = ctx.layers.iter().find(|l| l.layer == Layer::Top).expect("top layer");
        let e = top
            .entries
            .iter()
            .find(|e| e.item == BoardItem::Pour(0))
            .expect("the pour is copper on its layer");
        assert_eq!(e.net, NetId(3));
        // The bottom layer has no pour.
        let bottom = ctx.layers.iter().find(|l| l.layer == Layer::Bottom).expect("bottom layer");
        assert!(!bottom.entries.iter().any(|e| e.item == BoardItem::Pour(0)));
    }
}
