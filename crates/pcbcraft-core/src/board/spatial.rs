//! Spatial index of the board's objects: one bounding box per object, or per object and
//! layer, in an `rstar` tree, with queries by rectangle and by point.
//!
//! A box always contains its object's geometry plus `SLACK_NM`, so a query returns every object
//! that may lie within the asked distance. The callers keep their exact tests and walk the
//! candidates in the order a full scan would use, so their results are those of the scan.
//!
//! Units: nanometres as `f64` (the boxes), like `geom2d`. The editor's hit-test converts its
//! millimetres at the call.

use super::geom2d::{self, Shape, V};
use crate::model::{anchored_box, resolve_anchor, BoardItem, Layer, Pcb, PcbText, TbAlign, TbVAlign};
use rstar::{RTree, RTreeObject, AABB};

/// Slack added to every box (0.01 mm): covers the rounding of the callers' float tests.
pub const SLACK_NM: f64 = 10_000.0;

/// What an index entry stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obj {
    /// A board object: a pad, a track segment, a via, a text, ...
    Item(BoardItem),
    /// A placed footprint, by index into `pcb.footprints`.
    Footprint(usize),
    /// A position in a list the caller keeps (for shapes that are not board objects).
    Key(usize),
}

/// One indexed box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub obj: Obj,
    /// The layer the box is for; `None` for a box that holds every layer.
    pub layer: Option<Layer>,
    /// Corners of the box (nm), `min` <= `max` on both axes.
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

/// The boxes of a set of entries, queried by rectangle and by point.
#[derive(Clone, Debug)]
pub struct BoardIndex {
    tree: RTree<Entry>,
}

impl BoardIndex {
    /// The index of `entries` (bulk loaded).
    pub fn new(entries: Vec<Entry>) -> BoardIndex {
        BoardIndex {
            tree: RTree::bulk_load(entries),
        }
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Entries whose box meets the box `min`..`max` (touching counts), in no particular order.
    pub fn in_rect(&self, min: [f64; 2], max: [f64; 2]) -> Vec<Entry> {
        self.tree.locate_in_envelope_intersecting(&AABB::from_corners(min, max)).copied().collect()
    }

    /// Entries whose box meets the square of half side `reach` (nm) around the point `p` (nm).
    pub fn near(&self, p: [f64; 2], reach: f64) -> Vec<Entry> {
        self.in_rect([p[0] - reach, p[1] - reach], [p[0] + reach, p[1] + reach])
    }
}

/// Cache of the editor's hit-test index, kept while the board does not change: the index is
/// rebuilt when `PcbState::edit_gen` moves (every edit, undo, redo and MCP edit bumps it).
#[derive(Clone, Debug, Default)]
pub struct HitIndex {
    key: Option<u64>,
    index: Option<BoardIndex>,
}

impl HitIndex {
    /// The hit-test index of `pcb` at edit counter `gen`, rebuilt when `gen` differs from the last call.
    pub fn get(&mut self, pcb: &Pcb, gen: u64) -> &BoardIndex {
        if self.key != Some(gen) || self.index.is_none() {
            self.index = Some(BoardIndex::new(hit_entries(pcb)));
            self.key = Some(gen);
        }
        self.index.as_ref().expect("built above")
    }
}

/// Box (min, max) in nm of the outer rings of a shape, grown by `SLACK_NM`; `None` for an empty shape.
pub fn shape_box(s: &Shape) -> Option<([f64; 2], [f64; 2])> {
    let mut min = [f64::MAX; 2];
    let mut max = [f64::MIN; 2];
    let mut any = false;
    for poly in s {
        for p in &poly.outer {
            any = true;
            for k in 0..2 {
                let c = p[k].0 as f64;
                min[k] = min[k].min(c);
                max[k] = max[k].max(c);
            }
        }
    }
    any.then(|| ([min[0] - SLACK_NM, min[1] - SLACK_NM], [max[0] + SLACK_NM, max[1] + SLACK_NM]))
}

/// Box of a set of points (nm), grown by `pad` (nm) on every side.
fn points_box(pts: &[V], pad: f64) -> ([f64; 2], [f64; 2]) {
    let mut min = [f64::MAX; 2];
    let mut max = [f64::MIN; 2];
    for p in pts {
        for k in 0..2 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    ([min[0] - pad, min[1] - pad], [max[0] + pad, max[1] + pad])
}

/// Entries of the board's objects that have a non-empty shape on `layer` (`geom2d::item_shape`),
/// pours included (the same objects the DRC copper context takes).
pub fn layer_entries(pcb: &Pcb, layer: Layer) -> Vec<Entry> {
    geom2d::all_items(pcb)
        .into_iter()
        .chain((0..pcb.pours.len()).map(BoardItem::Pour))
        .filter_map(|item| {
            let (min, max) = shape_box(&geom2d::item_shape(pcb, item, layer))?;
            Some(Entry {
                obj: Obj::Item(item),
                layer: Some(layer),
                min,
                max,
            })
        })
        .collect()
}

/// Entries for the editor's hit-test (`pcb::route::hit`), on no layer: each placed footprint
/// (its courtyard and its holes), each track segment, each via and each text. Boxes contain the
/// areas the hit-test accepts, so a point outside every box hits none of them.
pub fn hit_entries(pcb: &Pcb) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut push = |obj: Obj, (min, max): ([f64; 2], [f64; 2])| out.push(Entry { obj, layer: None, min, max });
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let mut pts: Vec<V> = match pcb.def_of(f) {
            Some(def) => {
                let [a, b] = def.courtyard_box().map(geom2d::v);
                [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
                    .iter()
                    .map(|&c| geom2d::place(f, c))
                    .collect()
            }
            None => vec![geom2d::v(f.pos)],
        };
        if let Some(def) = pcb.def_of(f) {
            for (c, dia) in &def.npth {
                let p = geom2d::place(f, geom2d::v(*c));
                let r = dia.0 as f64 / 2.0;
                pts.push([p[0] - r, p[1] - r]);
                pts.push([p[0] + r, p[1] + r]);
            }
        }
        push(Obj::Footprint(fi), points_box(&pts, SLACK_NM));
    }
    for (ti, t) in pcb.tracks.iter().enumerate() {
        let r = t.width.0 as f64 / 2.0;
        for seg in 0..t.points.len().saturating_sub(1) {
            let (a, b) = (geom2d::v(t.points[seg]), geom2d::v(t.points[seg + 1]));
            push(Obj::Item(BoardItem::TrackSeg { track: ti, seg }), points_box(&[a, b], r + SLACK_NM));
        }
    }
    for (vi, v) in pcb.vias.iter().enumerate() {
        let c = geom2d::v(v.pos);
        let r = v.dia.0 as f64 / 2.0;
        push(Obj::Item(BoardItem::Via(vi)), points_box(&[c], r + SLACK_NM));
    }
    for (ti, t) in pcb.texts.iter().enumerate() {
        push(Obj::Item(BoardItem::Text(ti)), text_box(t));
    }
    out
}

/// Box of a text, the same estimate as the editor's text rectangle (0.62 em per character, 1.2 lines),
/// hung from its point by its 3 x 3 anchor (centred without a style).
fn text_box(t: &PcbText) -> ([f64; 2], [f64; 2]) {
    let h = t.height.0 as f64;
    let w = t.text.chars().count() as f64 * h * 0.62;
    let anchor = resolve_anchor(t.style.as_ref(), (TbAlign::Center, TbVAlign::Middle));
    let (lo, hi) = anchored_box(geom2d::v(t.pos), w, h * 1.2, anchor);
    points_box(&[lo, hi], SLACK_NM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::bench::{big_board, Rng};

    fn brute_in_rect(entries: &[Entry], min: [f64; 2], max: [f64; 2]) -> Vec<Entry> {
        entries
            .iter()
            .filter(|e| (0..2).all(|k| e.min[k] <= max[k] && min[k] <= e.max[k]))
            .copied()
            .collect()
    }

    fn sorted(mut v: Vec<Entry>) -> Vec<Entry> {
        v.sort_by_key(|e| format!("{e:?}"));
        v
    }

    #[test]
    fn rect_queries_match_a_scan() {
        let pcb = big_board(300, 400, 500, 8);
        let mut entries = hit_entries(&pcb);
        for l in pcb.stackup.copper_layers() {
            entries.extend(layer_entries(&pcb, l));
        }
        let idx = BoardIndex::new(entries.clone());
        assert_eq!(idx.len(), entries.len());
        let mut rng = Rng::new(3);
        for _ in 0..200 {
            let (x, y) = (rng.unit() * 1000e6, rng.unit() * 1250e6);
            let (w, h) = (rng.unit() * 40e6, rng.unit() * 40e6);
            let (min, max) = ([x, y], [x + w, y + h]);
            assert_eq!(sorted(idx.in_rect(min, max)), sorted(brute_in_rect(&entries, min, max)));
        }
    }

    #[test]
    fn hit_index_cache_follows_the_edit_counter() {
        let mut pcb = big_board(20, 20, 20, 4);
        let mut cache = HitIndex::default();
        let n = cache.get(&pcb, 1).len();
        assert_eq!(n, hit_entries(&pcb).len());
        // Same counter: the cached index is kept (even though the board changed without a bump).
        pcb.vias.clear();
        assert_eq!(cache.get(&pcb, 1).len(), n);
        // A new counter rebuilds it.
        assert_eq!(cache.get(&pcb, 2).len(), hit_entries(&pcb).len());
    }
}
