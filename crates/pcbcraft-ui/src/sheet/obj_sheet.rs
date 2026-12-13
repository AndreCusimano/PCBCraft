//! Sheet symbols and their entries: the box that stands for a child sheet on the parent sheet, and
//! the named connection points on its edges.

use super::draw::{on_screen, wtext, wtext_flag, Pass, SchColors};
use super::flag;
use super::geom::{p2, seg_dist};
use super::View;
use crate::canvas::note_resize::{self, Handle};
use crate::model::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

/// An RGB triple of the model as a colour.
pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

pub fn sym_rect(s: &SheetSymbol) -> Rect {
    Rect::from_min_size(p2(s.pos), vec2(s.size[0], s.size[1]))
}

/// Unit vector pointing out of the symbol through `side`.
pub fn outward(side: EntrySide) -> Vec2 {
    match side {
        EntrySide::Left => vec2(-1.0, 0.0),
        EntrySide::Right => vec2(1.0, 0.0),
        EntrySide::Top => vec2(0.0, -1.0),
        EntrySide::Bottom => vec2(0.0, 1.0),
    }
}

pub fn side_name(side: EntrySide) -> &'static str {
    match side {
        EntrySide::Left => "Left",
        EntrySide::Right => "Right",
        EntrySide::Top => "Top",
        EntrySide::Bottom => "Bottom",
    }
}

pub const SIDES: [EntrySide; 4] = [EntrySide::Left, EntrySide::Right, EntrySide::Top, EntrySide::Bottom];

/// The edge of the symbol on `side`, as a segment from its first to its last corner.
fn edge(s: &SheetSymbol, side: EntrySide) -> (Pos2, Pos2) {
    let r = sym_rect(s);
    match side {
        EntrySide::Left => (r.left_top(), r.left_bottom()),
        EntrySide::Right => (r.right_top(), r.right_bottom()),
        EntrySide::Top => (r.left_top(), r.right_top()),
        EntrySide::Bottom => (r.left_bottom(), r.right_bottom()),
    }
}

/// The edge of `s` nearest to `w` when it is within `reach`: its side, the distance and the offset
/// of the point along that edge from the symbol's top-left corner (clamped to the edge).
pub fn edge_at(s: &SheetSymbol, w: Pos2, reach: f32) -> Option<(EntrySide, f32, f32)> {
    let mut best: Option<(EntrySide, f32, f32)> = None;
    for side in SIDES {
        let (a, b) = edge(s, side);
        let len = (b - a).length();
        if len <= 0.0 {
            continue;
        }
        let d = seg_dist(w, a, b);
        if d <= reach && best.is_none_or(|x| d < x.1) {
            let t = ((w - a).dot(b - a) / (len * len)).clamp(0.0, 1.0) * len;
            best = Some((side, d, t));
        }
    }
    best
}

/// Connection point of entry `e` of symbol `s`, as a world point.
pub fn entry_pos(s: &SheetSymbol, e: &SheetEntry) -> Pos2 {
    p2(e.point(s))
}

/// Index of the entry of `s` under `w`, if any. The entry is its connection point on the edge and its flag,
/// which runs from that point into the block (its name is drawn on the flag); the flag counts as the entry
/// so a press on it picks the entry, not the block it sits in.
pub fn entry_hit(s: &SheetSymbol, w: Pos2, tol: f32) -> Option<usize> {
    s.entries.iter().position(|e| {
        let q = entry_pos(s, e);
        q.distance(w) <= tol || seg_dist(w, q, entry_inner_end(s, e)) <= tol + flag::ENTRY_TEXT * 0.5
    })
}

pub fn body_hit(s: &SheetSymbol, w: Pos2, tol: f32) -> bool {
    sym_rect(s).expand(tol * 0.5).contains(w)
}

/// The handle of the sheet symbol `s` under the sheet point `w` (within `tol`), if any. Only a lone selected symbol
/// has handles; the caller checks that.
pub fn sym_handle_at(s: &SheetSymbol, w: Pos2, tol: f32) -> Option<Handle> {
    note_resize::handle_at(sym_rect(s), w, tol)
}

/// The smallest size of a sheet symbol: along each edge, the offsets of its entries plus one grid step, so every
/// entry still fits; and at least one grid step on each side.
pub fn min_size(s: &SheetSymbol, grid: f32) -> [f32; 2] {
    let g = grid.max(1.0);
    let extent = |horizontal: bool| {
        s.entries
            .iter()
            .filter(|e| matches!(e.side, EntrySide::Top | EntrySide::Bottom) == horizontal)
            .map(|e| e.offset.max(0.0))
            .fold(0.0_f32, f32::max)
    };
    [extent(true) + g, extent(false) + g]
}

/// Keeps the entries of a box of `size` inside it. An entry whose offset lies past the end of its edge (or before its
/// start) is brought in. On an edge that needs it, the entries keep their order and sit at least one grid step apart,
/// as far as the edge allows. Entries on an edge that already fits are left as they are.
pub fn clamp_entries(entries: &mut [SheetEntry], size: [f32; 2], grid: f32) {
    let g = grid.max(1.0);
    for side in SIDES {
        let len = if matches!(side, EntrySide::Left | EntrySide::Right) {
            size[1]
        } else {
            size[0]
        };
        let mut order: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].side == side).collect();
        if order.iter().all(|&i| (0.0..=len).contains(&entries[i].offset)) {
            continue;
        }
        // A stable sort keeps the entries that share an offset in their list order.
        order.sort_by(|&a, &b| entries[a].offset.total_cmp(&entries[b].offset));
        let mut offs: Vec<f32> = order.iter().map(|&i| entries[i].offset.clamp(0.0, len)).collect();
        for k in 1..offs.len() {
            offs[k] = offs[k].max(offs[k - 1] + g);
        }
        let n = offs.len();
        if offs[n - 1] > len {
            offs[n - 1] = len;
            for k in (0..n - 1).rev() {
                offs[k] = offs[k].min(offs[k + 1] - g).max(0.0);
            }
        }
        for (k, &i) in order.iter().enumerate() {
            entries[i].offset = offs[k];
        }
    }
}

/// The symbol after dragging its handle `h` to `to` (sheet units, already snapped by the editor). The box follows
/// `note_resize::resize_min` with the minimum of `min_size`: the opposite edges stay put. Entries keep their side and
/// their offset from the top or left of that side, and are clamped inside the new box (`clamp_entries`).
pub fn resize_symbol(s: &SheetSymbol, h: Handle, to: Pos2, grid: f32) -> SheetSymbol {
    let [mw, mh] = min_size(s, grid);
    let r = note_resize::resize_min(sym_rect(s), h, to, mw, mh);
    let mut out = s.clone();
    out.pos = [r.min.x, r.min.y];
    out.size = [r.width(), r.height()];
    clamp_entries(&mut out.entries, out.size, grid);
    out
}

/// The inner end of entry `e`'s flag: where its length handle sits.
pub fn entry_inner_end(s: &SheetSymbol, e: &SheetEntry) -> Pos2 {
    let q = e.point(s);
    let inn = -outward(e.side);
    let len = flag::entry_len(e.len, &e.name);
    pos2(q[0] + inn.x * len, q[1] + inn.y * len)
}

/// The name of entry `e` as drawn: its text box, centred on the flag, along the flag's axis.
pub fn entry_text_rect(s: &SheetSymbol, e: &SheetEntry) -> Rect {
    let q = e.point(s);
    let inn = flag::inward(e.side);
    let len = flag::entry_len(e.len, &e.name);
    let mid = pos2(q[0] + inn[0] * len * 0.5, q[1] + inn[1] * len * 0.5);
    let along = flag::text_width(&e.name, flag::ENTRY_TEXT);
    let across = flag::ENTRY_TEXT;
    let size = if matches!(e.side, EntrySide::Left | EntrySide::Right) {
        vec2(along, across)
    } else {
        vec2(across, along)
    };
    Rect::from_center_size(mid, size)
}

/// Bounds of the whole entry `e` of `s`, for its selection outline, rubber band and zoom to selection: its flag from the
/// connection point on the border to the inner end (the flag's outline; `grid` sets its height), its name, and the
/// connection point itself.
pub fn entry_bbox(s: &SheetSymbol, e: &SheetEntry, grid: f32) -> Rect {
    let (pts, _) = flag::entry_flag(s, e, grid);
    let mut r = Rect::from_points(&pts.iter().map(|&[x, y]| pos2(x, y)).collect::<Vec<_>>());
    r.extend_with(entry_pos(s, e));
    r.extend_with(entry_inner_end(s, e));
    r.union(entry_text_rect(s, e))
}

/// Paints the green X that marks the connection point of entry `e` on the block's border: two short strokes about the
/// size of a handle (`note_resize::HANDLE_PX`). Drawn while the entry is selected.
pub fn paint_entry_mark(pt: &Painter, v: &View, s: &SheetSymbol, e: &SheetEntry, col: Color32) {
    let c = v.to_screen(entry_pos(s, e));
    let h = note_resize::HANDLE_PX * 0.5;
    let stroke = Stroke::new(1.5_f32, col);
    pt.line_segment([c + vec2(-h, -h), c + vec2(h, h)], stroke);
    pt.line_segment([c + vec2(-h, h), c + vec2(h, -h)], stroke);
}

/// One pass (`Pass`) of a sheet symbol: its box fill, its outline and entry flags, or its texts (designator, child
/// name and the entry names in red).
/// The name a component sheet shows: its document's name without the schematic extension ("Power.SchDoc" ->
/// "Power"). Other names are shown as they are.
pub fn sheet_label(child: &str) -> &str {
    let lower = child.to_ascii_lowercase();
    if lower.ends_with(".schdoc") {
        &child[..child.len() - ".SchDoc".len()]
    } else {
        child
    }
}

pub fn draw_sheet_symbol(pt: &Painter, v: &View, s: &SheetSymbol, c: &SchColors, grid: f32, pass: Pass) {
    let r = sym_rect(s);
    if !on_screen(pt, v, r) {
        return;
    }
    let corners = || -> Vec<Pos2> {
        [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
            .iter()
            .map(|&q| v.to_screen(q))
            .collect()
    };
    // A block whose document is missing is drawn disabled: grey, dashed outline, "missing sheet".
    let missing = s.link.missing;
    match pass {
        Pass::Fill if missing => {
            pt.add(Shape::convex_polygon(corners(), Color32::from_gray(0xe6), Stroke::NONE));
        }
        Pass::Fill => {
            pt.add(Shape::convex_polygon(corners(), rgb(s.colours.fill), Stroke::NONE));
        }
        Pass::Line if missing => {
            let mut ring = corners();
            ring.push(ring[0]);
            let stroke = Stroke::new(v.zoom.clamp(1.0, 2.0), Color32::from_gray(0x90));
            pt.extend(Shape::dashed_line(&ring, stroke, 5.0, 4.0));
            for e in &s.entries {
                let (pts, _) = flag::entry_flag(s, e, grid);
                flag::paint(pt, v, &pts, [0xc8, 0xc8, 0xc8]);
            }
        }
        Pass::Line => {
            pt.add(Shape::closed_line(corners(), Stroke::new(v.zoom.clamp(1.0, 2.0), rgb(s.colours.border))));
            for e in &s.entries {
                let (pts, _) = flag::entry_flag(s, e, grid);
                flag::paint(pt, v, &pts, s.colours.entry);
            }
        }
        Pass::Text => {
            wtext(pt, v, pos2(r.min.x, r.min.y - 1.0), Align2::LEFT_BOTTOM, &s.designator, 8.0, c.des);
            wtext(pt, v, pos2(r.min.x, r.max.y + 1.0), Align2::LEFT_TOP, sheet_label(&s.child), 8.0, c.label);
            if missing {
                wtext(
                    pt,
                    v,
                    pos2(r.min.x, r.min.y + 1.0),
                    Align2::LEFT_TOP,
                    "missing sheet",
                    8.0,
                    Color32::from_gray(0x80),
                );
            }
            for e in &s.entries {
                let (_, at) = flag::entry_flag(s, e, grid);
                // The name runs along the flag: turned on a top or bottom edge, where the flag runs up or down.
                let vertical = matches!(e.side, EntrySide::Top | EntrySide::Bottom);
                wtext_flag(pt, v, pos2(at[0], at[1]), &e.name, flag::ENTRY_TEXT, rgb(flag::RED), vertical);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn symbol() -> SheetSymbol {
        SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: "Power.SchDoc".into(),
            entries: vec![
                SheetEntry {
                    name: "VIN".into(),
                    side: EntrySide::Left,
                    offset: 10.0,
                    io: PortIo::Input,
                    len: None,
                },
                SheetEntry {
                    name: "VOUT".into(),
                    side: EntrySide::Right,
                    offset: 30.0,
                    io: PortIo::Output,
                    len: None,
                },
                SheetEntry {
                    name: "GND".into(),
                    side: EntrySide::Bottom,
                    offset: 20.0,
                    io: PortIo::Unspecified,
                    len: None,
                },
                SheetEntry {
                    name: "EN".into(),
                    side: EntrySide::Top,
                    offset: 5.0,
                    io: PortIo::Bidirectional,
                    len: None,
                },
            ],
            colours: Default::default(),
            link: Default::default(),
        }
    }

    #[test]
    fn the_label_drops_the_schematic_extension() {
        assert_eq!(sheet_label("Temperature Sensor.SchDoc"), "Temperature Sensor");
        assert_eq!(sheet_label("power.schdoc"), "power");
        assert_eq!(sheet_label("Board"), "Board");
        assert_eq!(sheet_label(""), "");
    }

    #[test]
    fn entry_points_sit_on_their_edge() {
        let s = symbol();
        assert_eq!(entry_pos(&s, &s.entries[0]), pos2(100.0, 110.0)); // left, 10 down from the top-left
        assert_eq!(entry_pos(&s, &s.entries[1]), pos2(160.0, 130.0)); // right edge at x + w
        assert_eq!(entry_pos(&s, &s.entries[2]), pos2(120.0, 140.0)); // bottom edge at y + h
        assert_eq!(entry_pos(&s, &s.entries[3]), pos2(105.0, 100.0)); // top edge at y
    }

    #[test]
    fn entry_hit_uses_the_entry_point() {
        let s = symbol();
        assert_eq!(entry_hit(&s, pos2(160.0, 131.0), 2.0), Some(1));
        assert_eq!(entry_hit(&s, pos2(130.0, 120.0), 2.0), None);
    }

    #[test]
    fn edge_at_finds_side_and_offset() {
        let s = symbol();
        let (side, d, off) = edge_at(&s, pos2(99.0, 125.0), 3.0).expect("left edge is in reach");
        assert_eq!(side, EntrySide::Left);
        assert_eq!(d, 1.0);
        assert_eq!(off, 25.0);
        // Far from every edge: nothing.
        assert!(edge_at(&s, pos2(130.0, 120.0), 3.0).is_none());
        // Past the corner the offset is clamped to the edge.
        let (_, _, off) = edge_at(&s, pos2(120.0, 101.0), 3.0).unwrap();
        assert_eq!(off, 20.0);
    }

    #[test]
    fn body_hit_covers_the_box() {
        let s = symbol();
        assert!(body_hit(&s, pos2(130.0, 120.0), 1.0));
        assert!(!body_hit(&s, pos2(70.0, 120.0), 1.0));
    }

    fn entry(name: &str, side: EntrySide, offset: f32) -> SheetEntry {
        SheetEntry {
            name: name.into(),
            side,
            offset,
            io: PortIo::Unspecified,
            len: None,
        }
    }

    /// The symbol of `symbol()` (at 100,100, 60 x 40) with the handle `h` dragged to `to`, grid 10.
    fn resized(h: Handle, to: [f32; 2]) -> SheetSymbol {
        resize_symbol(&symbol(), h, pos2(to[0], to[1]), 10.0)
    }

    #[test]
    fn min_size_holds_every_entry_plus_one_grid_step() {
        // Top/bottom entries reach offset 20 (width 30 at least); left/right ones reach 30 (height 40 at least).
        assert_eq!(min_size(&symbol(), 10.0), [30.0, 40.0]);
        let bare = SheetSymbol { entries: vec![], ..symbol() };
        assert_eq!(min_size(&bare, 10.0), [10.0, 10.0], "no entries: one grid step each way");
    }

    #[test]
    fn east_handle_moves_the_right_edge_only() {
        let s = resized(Handle::E, [200.0, 120.0]);
        assert_eq!(s.pos, [100.0, 100.0]);
        assert_eq!(s.size, [100.0, 40.0]);
        // Entries keep their offsets from the top or left.
        assert_eq!(s.entries[1].offset, 30.0);
    }

    #[test]
    fn west_handle_moves_the_left_edge_and_the_entries_stay_on_their_offsets() {
        let s = resized(Handle::W, [120.0, 120.0]);
        assert_eq!(s.pos, [120.0, 100.0]);
        assert_eq!(s.size, [40.0, 40.0]);
        assert_eq!(s.entries[0].offset, 10.0);
    }

    #[test]
    fn north_handle_moves_the_top_edge_and_the_opposite_edge_stays() {
        let s = resized(Handle::N, [130.0, 90.0]);
        assert_eq!(s.pos, [100.0, 90.0]);
        assert_eq!(s.size, [60.0, 50.0]);
        assert_eq!(
            entry_pos(&s, &s.entries[0]),
            pos2(100.0, 100.0),
            "the left entry follows the top edge by its offset"
        );
    }

    #[test]
    fn south_east_corner_snaps_its_own_size_and_keeps_the_minimum() {
        // Pulled to the north-west of the minimum: the box stops at the minimum, the top-left corner stays.
        let s = resized(Handle::SE, [101.0, 101.0]);
        assert_eq!(s.pos, [100.0, 100.0]);
        assert_eq!(s.size, [30.0, 40.0]);
    }

    #[test]
    fn a_side_never_gets_shorter_than_its_entries_need() {
        // The bottom entry sits at offset 35 on a 40 high symbol: the box cannot be shorter than 45.
        let mut s = symbol();
        s.entries = vec![entry("CLK", EntrySide::Left, 35.0)];
        let out = resize_symbol(&s, Handle::S, pos2(130.0, 110.0), 10.0);
        assert_eq!(out.size[1], 45.0);
        assert_eq!(out.size[0], 60.0, "a handle on the south edge keeps the width");
    }

    #[test]
    fn entries_outside_a_shrunk_side_are_brought_in_in_order() {
        // The side is 25 long and the offset 28 is past its end: the three entries are pushed back, one grid step apart,
        // and the last one stops at the end of the side.
        let mut e = vec![
            entry("A", EntrySide::Left, 20.0),
            entry("B", EntrySide::Left, 25.0),
            entry("C", EntrySide::Left, 28.0),
        ];
        clamp_entries(&mut e, [60.0, 25.0], 10.0);
        let offs: Vec<f32> = e.iter().map(|x| x.offset).collect();
        assert_eq!(offs, vec![5.0, 15.0, 25.0]);
        assert_eq!(
            e.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["A", "B", "C"],
            "the names keep their order"
        );
    }

    #[test]
    fn an_entry_past_the_end_of_its_side_is_pulled_inside() {
        let mut e = vec![entry("A", EntrySide::Top, 0.0), entry("B", EntrySide::Top, 70.0)];
        clamp_entries(&mut e, [50.0, 40.0], 10.0);
        assert_eq!(e[0].offset, 0.0);
        assert_eq!(e[1].offset, 50.0);
    }

    #[test]
    fn entries_on_a_side_that_still_fits_are_not_touched() {
        let mut e = vec![entry("A", EntrySide::Left, 12.0), entry("B", EntrySide::Left, 14.0)];
        clamp_entries(&mut e, [60.0, 40.0], 10.0);
        assert_eq!(e[0].offset, 12.0);
        assert_eq!(e[1].offset, 14.0);
    }

    #[test]
    fn the_flag_of_an_entry_runs_inward_and_its_name_sits_in_it() {
        let s = symbol();
        // Left entry VIN at (100, 110): its flag runs right, into the box.
        let (pts, at) = flag::entry_flag(&s, &s.entries[0], 10.0);
        assert!(pts.iter().all(|p| p[0] >= 100.0 - 1e-3), "the flag stays inside the box");
        assert!(at[0] > 100.0 && (at[1] - 110.0).abs() < 1e-3, "the name is inside the flag, on its axis");
        // Output VOUT (right edge): its tip is the hot point on the edge at x = 160.
        let (pts, _) = flag::entry_flag(&s, &s.entries[1], 10.0);
        assert!(pts.iter().any(|p| (p[0] - 160.0).abs() < 1e-3 && (p[1] - 130.0).abs() < 1e-3));
    }

    #[test]
    fn an_entry_length_is_its_text_unless_it_was_stretched() {
        let mut e = entry("VIN", EntrySide::Left, 10.0);
        let text = flag::flag_len("VIN", flag::ENTRY_TEXT);
        assert_eq!(flag::entry_len(None, "VIN"), text);
        assert_eq!(flag::entry_len(Some(text + 30.0), "VIN"), text + 30.0);
        assert_eq!(flag::entry_len(Some(2.0), "VIN"), text, "a stored length below the name is never drawn");
        e.len = Some(40.0);
        let s = SheetSymbol { entries: vec![e], ..symbol() };
        assert_eq!(entry_inner_end(&s, &s.entries[0]), pos2(140.0, 110.0));
    }

    #[test]
    fn a_pointer_near_each_side_picks_that_side_and_its_offset() {
        // The symbol is at (100, 100), 60 x 40, grid 10.
        use super::super::sheet_links::slide_target;
        assert_eq!(
            slide_target(&symbol(), pos2(99.0, 124.0), 10.0),
            (EntrySide::Left, 20.0),
            "left: 24 down snaps to 20"
        );
        assert_eq!(
            slide_target(&symbol(), pos2(161.0, 124.0), 10.0),
            (EntrySide::Right, 20.0),
            "right: 24 down snaps to 20"
        );
        assert_eq!(slide_target(&symbol(), pos2(130.0, 98.0), 10.0), (EntrySide::Top, 30.0), "top: 30 along");
        assert_eq!(
            slide_target(&symbol(), pos2(122.0, 141.0), 10.0),
            (EntrySide::Bottom, 20.0),
            "bottom: 22 along snaps to 20"
        );
    }

    #[test]
    fn a_pointer_at_a_corner_takes_the_nearer_side_and_stays_on_the_edge() {
        use super::super::sheet_links::slide_target;
        // Top-left corner: left wins the tie and the offset is clamped to the top.
        assert_eq!(slide_target(&symbol(), pos2(99.0, 99.0), 10.0), (EntrySide::Left, 0.0));
        // Bottom-right corner: right wins the tie, offset clamped to the bottom.
        assert_eq!(slide_target(&symbol(), pos2(160.0, 140.0), 10.0), (EntrySide::Right, 40.0));
        // Past the bottom-right corner, just below the bottom edge: the bottom side wins and the offset stops at its end.
        assert_eq!(slide_target(&symbol(), pos2(190.0, 141.0), 10.0), (EntrySide::Bottom, 60.0));
        // An entry on the left dragged round the top-left corner onto the top side.
        assert_eq!(slide_target(&symbol(), pos2(130.0, 95.0), 10.0), (EntrySide::Top, 30.0));
    }

    #[test]
    fn an_entry_moved_round_a_corner_lands_on_the_other_side() {
        use super::super::sheet_links::place_entry;
        let s = symbol();
        // VIN (left, 10) dragged above the top edge at x 130: it lands on top at 30, clear of the EN entry at 5.
        assert_eq!(place_entry(&s, 0, pos2(130.0, 95.0), 10.0), Some((EntrySide::Top, 30.0)));
        // Dragged to the left edge near its bottom corner: it stays on the left side, at 30.
        assert_eq!(place_entry(&s, 0, pos2(99.0, 133.0), 10.0), Some((EntrySide::Left, 30.0)));
    }

    #[test]
    fn an_entry_saved_without_a_length_loads_on_every_side() {
        // Entries on the top and bottom sides, saved without `len`, read as before.
        let json = r#"{"pos":[100.0,100.0],"size":[60.0,40.0],"designator":"U1","child":"A.SchDoc","entries":[
            {"name":"EN","side":"Top","offset":5.0,"io":"Input"},
            {"name":"GND","side":"Bottom","offset":20.0}]}"#;
        let s: SheetSymbol = serde_json::from_str(json).unwrap();
        assert_eq!(s.entries[0].side, EntrySide::Top);
        assert_eq!(s.entries[0].len, None);
        assert_eq!(s.entries[1].side, EntrySide::Bottom);
        assert_eq!(s.entries[1].io, PortIo::default());
        assert_eq!(super::flag::entry_len(s.entries[0].len, &s.entries[0].name), super::flag::entry_len(None, "EN"));
    }

    #[test]
    fn the_bbox_of_an_entry_covers_its_flag_name_and_connection_point_on_every_side() {
        let s = symbol();
        for e in &s.entries {
            let bb = entry_bbox(&s, e, 10.0);
            let q = entry_pos(&s, e);
            let inner = entry_inner_end(&s, e);
            assert!(bb.contains(q), "{}: the connection point on the border", e.name);
            assert!(bb.contains(inner), "{}: the inner end (length handle)", e.name);
            let text = entry_text_rect(&s, e);
            for corner in [text.left_top(), text.right_top(), text.left_bottom(), text.right_bottom()] {
                assert!(bb.contains(corner), "{}: the name's text rect", e.name);
            }
            // The flag reaches into the block: the box is more than the 6 x 6 hotspot around the point.
            assert!(bb.width() > 6.0 && bb.height() > 6.0, "{}: {:?}", e.name, bb);
            assert!(
                bb.width().max(bb.height()) >= flag::flag_len(&e.name, flag::ENTRY_TEXT) - 1e-3,
                "{}: the whole flag length",
                e.name
            );
        }
    }

    #[test]
    fn the_bbox_of_a_left_entry_runs_from_the_border_into_the_block() {
        let s = symbol();
        let bb = entry_bbox(&s, &s.entries[0], 10.0); // VIN, left edge at (100, 110)
        assert!((bb.min.x - 100.0).abs() < 1e-3, "starts on the border");
        assert!(bb.max.x > 110.0, "runs into the block past its inner end");
    }

    #[test]
    fn a_click_inside_the_flag_of_an_entry_on_each_side_picks_that_entry() {
        // One entry per block: the flags of the shared fixture overlap within the hit reach of each other.
        let base = symbol();
        for e in &base.entries {
            let s = SheetSymbol {
                entries: vec![e.clone()],
                ..base.clone()
            };
            let q = entry_pos(&s, e);
            let inner = entry_inner_end(&s, e);
            let mid = pos2((q.x + inner.x) * 0.5, (q.y + inner.y) * 0.5);
            assert_eq!(entry_hit(&s, mid, 2.0), Some(0), "{}: the middle of its flag", e.name);
        }
    }
}
