//! Obstacles of the path finder: copper of other nets (and of no net), keep-outs and the board
//! edge. Copper is indexed per copper layer in an rstar tree of bounding boxes; the exact distance
//! tests are in `walk_geom`. Gaps are stored per obstacle, so each one uses its own clearance rule.

use super::geom::{bbox, edges_of, poly_contains, seg_edges_clear, seg_poly_clear, Poly, P};
use crate::board::geom2d;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::Pt;
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{RTree, AABB};

/// Safety margin added to every gap (20 µm). The polygons of arcs and circles are inscribed in the
/// true shapes (within `geom2d::ARC_TOLERANCE`, 5 µm), and rounding a path to whole nanometres moves
/// it by 0.5 nm; 20 µm covers both, so a path that passes here passes the design-rule check too.
pub const SAFETY_NM: f64 = 20_000.0;

/// One polygon that a route must keep away from.
pub struct Obstacle {
    pub poly: Poly,
    /// Gap a track must keep (copper clearance or 0 for a keep-out), None = tracks may cross it.
    pub track_gap: Option<f64>,
    /// Gap a via must keep, None = vias may cross it.
    pub via_gap: Option<f64>,
}

struct LayerIndex {
    obs: Vec<Obstacle>,
    tree: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>>,
    /// Largest gap of any obstacle here (used to size the search windows of queries).
    max_gap: f64,
}

impl LayerIndex {
    fn new(obs: Vec<Obstacle>) -> LayerIndex {
        let max_gap = obs.iter().flat_map(|o| [o.track_gap, o.via_gap]).flatten().fold(0.0, f64::max);
        let items = obs
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let (lo, hi) = bbox(&o.poly.outer);
                GeomWithData::new(Rectangle::from_corners(lo, hi), i)
            })
            .collect();
        LayerIndex {
            tree: RTree::bulk_load(items),
            obs,
            max_gap,
        }
    }

    /// Obstacles whose bounding box meets the box `lo`-`hi`.
    fn near(&self, lo: P, hi: P) -> impl Iterator<Item = &Obstacle> {
        self.tree
            .locate_in_envelope_intersecting(&AABB::from_corners(lo, hi))
            .map(|h| &self.obs[h.data])
    }
}

/// Everything a route must avoid, for one net on one board.
pub struct Field {
    /// Copper layers the search may use, in the order of the search's layer indices.
    pub layers: Vec<Layer>,
    index: Vec<LayerIndex>,
    board_polys: Vec<Poly>,
    board_edges: Vec<(P, P)>,
    /// Board-edge gap of copper (BoardOutlineClearance) plus the safety margin.
    board_gap: f64,
}

/// Properties of a net for the rules (its name and class, and the layer if given).
pub fn net_props(pcb: &Pcb, net: NetId, layer: Option<Layer>) -> ObjectProps {
    match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            layer,
            ..Default::default()
        },
        None => ObjectProps { layer, ..Default::default() },
    }
}

/// Net of a board object (`NetId::NONE` for none).
fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    let none = NetId::NONE;
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(none, |p| pcb.pad_net(f, &p.number)),
            None => none,
        },
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(none, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(none, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(none, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(none, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(none, |r| r.net),
        _ => none,
    }
}

fn to_f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_poly(p: &geom2d::Polygon) -> Poly {
    Poly {
        outer: p.outer.iter().map(|&q| to_f(q)).collect(),
        holes: p.holes.iter().map(|h| h.iter().map(|&q| to_f(q)).collect()).collect(),
    }
}

impl Field {
    /// The obstacles for routing `net` on `layers`. `clearance` (nm) overrides the Clearance rule.
    /// Keep-outs without a layer apply to every copper layer (the model keeps them on the Keep-Out
    /// layer, but a keep-out with no layer is a board region, so routing treats it as on all copper).
    pub fn build(pcb: &Pcb, net: NetId, layers: &[Layer], clearance: Option<f64>) -> Field {
        let rules = &pcb.rules;
        let net_gap =
            |layer: Option<Layer>, props: &ObjectProps| clearance.unwrap_or_else(|| rules.clearance(&net_props(pcb, net, layer), props).0 as f64) + SAFETY_NM;
        let mut per_layer: Vec<Vec<Obstacle>> = layers.iter().map(|_| Vec::new()).collect();

        for item in geom2d::all_items(pcb) {
            // Copper of the routed net itself is not an obstacle (nor is anything, for an unnetted route).
            if net != NetId::NONE && item_net(pcb, item) == net {
                continue;
            }
            let props = pcb.item_props(item);
            let via_gap = net_gap(None, &props);
            for (li, &layer) in layers.iter().enumerate() {
                let shape = geom2d::item_shape(pcb, item, layer);
                if shape.is_empty() {
                    continue;
                }
                let track_gap = net_gap(Some(layer), &props);
                per_layer[li].extend(shape.iter().map(|p| Obstacle {
                    poly: to_poly(p),
                    track_gap: Some(track_gap),
                    via_gap: Some(via_gap),
                }));
            }
        }

        for k in &pcb.keepouts {
            if k.outline.len() < 3 || (!k.rules.tracks && !k.rules.vias) {
                continue;
            }
            let targets: Vec<usize> = match k.layer {
                Some(l) => layers.iter().position(|x| *x == l).into_iter().collect(),
                None => (0..layers.len()).collect(),
            };
            let poly = Poly {
                outer: k.outline.iter().map(|&q| to_f(q)).collect(),
                holes: vec![],
            };
            let track_gap = k.rules.tracks.then_some(SAFETY_NM);
            let via_gap = k.rules.vias.then_some(SAFETY_NM);
            for li in targets {
                per_layer[li].push(Obstacle {
                    poly: poly.clone(),
                    track_gap,
                    via_gap,
                });
            }
        }

        let props = net_props(pcb, net, None);
        let board_polys: Vec<Poly> = geom2d::board_shape(pcb).iter().map(to_poly).collect();
        Field {
            layers: layers.to_vec(),
            index: per_layer.into_iter().map(LayerIndex::new).collect(),
            board_edges: edges_of(&board_polys),
            board_polys,
            board_gap: rules.board_outline_clearance(&props).0 as f64 + SAFETY_NM,
        }
    }

    /// Index of a copper layer in `layers`.
    pub fn layer_index(&self, layer: Layer) -> Option<usize> {
        self.layers.iter().position(|l| *l == layer)
    }

    fn inside_board(&self, p: P) -> bool {
        self.board_polys.is_empty() || self.board_polys.iter().any(|b| poly_contains(b, p))
    }

    /// Both ends on the board, and the segment at least `need` from its edge.
    fn board_clear(&self, a: P, b: P, need: f64) -> bool {
        if self.board_polys.is_empty() {
            return true;
        }
        self.inside_board(a) && self.inside_board(b) && seg_edges_clear(a, b, &self.board_edges, need)
    }

    /// Whether a track of half-width `half_w` on copper layer `li` can run from `a` to `b`.
    pub fn track_clear(&self, li: usize, a: P, b: P, half_w: f64) -> bool {
        if !self.board_clear(a, b, self.board_gap + half_w) {
            return false;
        }
        let idx = &self.index[li];
        let reach = idx.max_gap + half_w;
        let lo = [a[0].min(b[0]) - reach, a[1].min(b[1]) - reach];
        let hi = [a[0].max(b[0]) + reach, a[1].max(b[1]) + reach];
        idx.near(lo, hi).all(|o| match o.track_gap {
            Some(g) => seg_poly_clear(a, b, &o.poly, g + half_w),
            None => true,
        })
    }

    /// Whether a via of radius `via_r` can sit at `p` (it occupies every copper layer).
    pub fn via_clear(&self, p: P, via_r: f64) -> bool {
        self.via_clear_layers(p, via_r, 0, usize::MAX)
    }

    /// Whether a via of radius `via_r` at `p` can be placed on the copper layers `lo..=hi` (its span).
    pub fn via_clear_layers(&self, p: P, via_r: f64, lo: usize, hi: usize) -> bool {
        if !self.board_clear(p, p, self.board_gap + via_r) {
            return false;
        }
        self.index.iter().enumerate().filter(|(li, _)| (lo..=hi).contains(li)).all(|(_, idx)| {
            let reach = idx.max_gap + via_r;
            idx.near([p[0] - reach, p[1] - reach], [p[0] + reach, p[1] + reach]).all(|o| match o.via_gap {
                Some(g) => seg_poly_clear(p, p, &o.poly, g + via_r),
                None => true,
            })
        })
    }
}
