//! The board's hit index against the scan of the board's objects (`pcb::route`, the editor's pick). The test needs the
//! editor's pick, so it lives with the UI; the index itself is in `board::spatial`.

use crate::board::bench::{big_board, Rng};
use crate::board::spatial::{hit_entries, BoardIndex};
use crate::pcb::route;
#[cfg(test)]
use emath::{pos2, Pos2};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_index_gives_the_same_hits_as_the_scan() {
        let pcb = big_board(300, 400, 500, 8);
        let idx = BoardIndex::new(hit_entries(&pcb));
        let mut rng = Rng::new(11);
        let mut points: Vec<Pos2> = (0..1500).map(|_| pos2(rng.unit() as f32 * 1000.0, rng.unit() as f32 * 1250.0)).collect();
        // On the tracks, the vias and the pads of the board, where hits happen.
        for k in 0..600 {
            let t = &pcb.tracks[k % pcb.tracks.len()];
            let p = t.points[k % t.points.len()];
            points.push(pos2(p[0].mm() as f32 + 0.02, p[1].mm() as f32 - 0.01));
            let f = &pcb.footprints[k % pcb.footprints.len()];
            let c = f.pos;
            points.push(pos2(c[0].mm() as f32 + 0.3, c[1].mm() as f32 - 0.2));
        }
        let mut hits = 0;
        for &w in &points {
            for (tol, view3d, flip) in [(0.05, false, false), (0.2, true, true)] {
                let want = route::hit_scan(&pcb, w, tol, view3d, flip);
                let got = route::hit_with(&pcb, &idx, w, tol, view3d, flip);
                assert_eq!(got, want, "at {w:?} tol {tol} view3d {view3d} flip {flip}");
                hits += (want != crate::pcb_geom::PcbSel::None) as usize;
            }
        }
        assert!(hits > 100, "the sample hits only {hits} objects");
    }
}
