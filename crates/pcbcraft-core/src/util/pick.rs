//! The click cycle through stacked objects. Where several objects lie under the pointer, the first
//! click picks the top one; each further click at the same spot picks the next one below, from the
//! highest to the lowest, then wraps to the top. Moving away (or a different set of candidates)
//! starts the cycle again.

use emath::Pos2;

/// The stack under the last click: the candidates in pick order and the one that click picked.
#[derive(Clone, Debug, PartialEq)]
pub struct PickCycle<T> {
    /// The point of the last click, in the same units as the pointer position given to `pick`.
    pub at: Pos2,
    /// The candidates, in pick order.
    pub hits: Vec<T>,
    /// Index of the candidate the last click picked.
    pub k: usize,
}

/// Picks one of `hits` (pick order, the top first) for a pointer at `w`. `reach` is how far the pointer
/// may move and still count as the same spot (a few screen pixels, in the units of `w`).
///
/// With `advance` (a click) a click at the spot of the last click, on the same candidates, takes the
/// next one below; the cycle is remembered in `cycle`. Without it (a press, a double-click) the
/// candidate of the last click at this spot is given again, so the press and the click that follows it
/// agree. Returns the candidate and its index, or None when `hits` is empty (which also clears `cycle`).
pub fn pick<T: Copy + PartialEq>(cycle: &mut Option<PickCycle<T>>, w: Pos2, reach: f32, hits: &[T], advance: bool) -> Option<(T, usize)> {
    if hits.is_empty() {
        *cycle = None;
        return None;
    }
    let same_spot = cycle.as_ref().is_some_and(|c| c.hits == hits && c.at.distance(w) <= reach);
    let k = match (cycle.as_ref(), same_spot) {
        (Some(c), true) if advance => (c.k + 1) % hits.len(),
        (Some(c), true) => c.k,
        _ => 0,
    };
    if advance {
        *cycle = Some(PickCycle { at: w, hits: hits.to_vec(), k });
    }
    Some((hits[k], k))
}

/// The status line for a pick out of several candidates: "k of n: kind". None when there is no choice.
pub fn status(k: usize, n: usize, kind: &str) -> Option<String> {
    (n > 1).then(|| format!("{} of {}: {}", k + 1, n, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use emath::pos2;

    #[test]
    fn clicks_at_one_spot_walk_down_the_stack_and_wrap() {
        let mut c = None;
        let hits = [10, 20, 30];
        let p = pos2(1.0, 1.0);
        assert_eq!(pick(&mut c, p, 0.1, &hits, true), Some((10, 0)));
        assert_eq!(pick(&mut c, p, 0.1, &hits, true), Some((20, 1)));
        assert_eq!(pick(&mut c, p, 0.1, &hits, true), Some((30, 2)));
        assert_eq!(pick(&mut c, p, 0.1, &hits, true), Some((10, 0)), "wraps to the top");
    }

    #[test]
    fn a_press_gives_the_candidate_the_click_at_the_spot_picked() {
        let mut c = None;
        let hits = [1, 2];
        let p = pos2(0.0, 0.0);
        pick(&mut c, p, 0.1, &hits, true);
        pick(&mut c, p, 0.1, &hits, true);
        assert_eq!(pick(&mut c, p, 0.1, &hits, false), Some((2, 1)), "the press does not advance");
        assert_eq!(pick(&mut c, p, 0.1, &hits, true), Some((1, 0)), "the next click wraps");
    }

    #[test]
    fn moving_away_or_a_changed_stack_resets_the_cycle() {
        let mut c = None;
        let hits = [1, 2];
        pick(&mut c, pos2(0.0, 0.0), 0.1, &hits, true);
        assert_eq!(pick(&mut c, pos2(5.0, 0.0), 0.1, &hits, true), Some((1, 0)), "a click elsewhere starts again");
        assert_eq!(pick(&mut c, pos2(5.0, 0.0), 0.1, &[1, 2, 3], true), Some((1, 0)), "another stack starts again");
        assert_eq!(pick(&mut c, pos2(5.0, 0.0), 0.1, &[], true), None);
        assert!(c.is_none(), "an empty spot forgets the cycle");
    }

    #[test]
    fn the_status_line_names_the_count_only_for_a_choice() {
        assert_eq!(status(0, 1, "Track"), None);
        assert_eq!(status(1, 3, "Pour").as_deref(), Some("2 of 3: Pour"));
    }
}
