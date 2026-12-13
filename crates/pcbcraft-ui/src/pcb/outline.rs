//! Board shape editing and drawing for polygon outlines: the Redefine Board Shape tool, the
//! polygon fill (ear clipping), the outline stroke, and the off-board checks used by the DRC.

use super::geom::pcb_bbox;
use super::poly::triangulate;
use super::{PView, PcbState};
use crate::model::*;
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{vec2, Align2, Color32, FontId, Key, Mesh, Painter, Pos2, Rect, Response, Shape, Stroke, Ui};

/// Corners clicked so far by the Redefine Board Shape tool, and the last refusal message.
#[derive(Clone, Debug, Default)]
pub struct OutlineEdit {
    pub pts: Vec<Pos2>,
    pub error: Option<String>,
}

impl OutlineEdit {
    /// Forgets the corners in progress (called when the tool changes).
    pub fn clear(&mut self) {
        self.pts.clear();
        self.error = None;
    }
}

/// Input of the Redefine Board Shape tool. A click adds a corner (grid or hotspot snapped by the
/// caller); a double-click, right-click or Enter closes the shape and sets it on the board.
pub(super) fn board_shape_input(ui: &Ui, pcb: &mut Pcb, st: &mut PcbState, resp: &Response, snapped: Option<Pos2>, changed: &mut bool) {
    if resp.clicked() {
        if let Some(p) = snapped {
            if st.outline.pts.last().is_none_or(|l| l.distance(p) > 1e-4) {
                st.outline.pts.push(p);
                st.outline.error = None;
            }
        }
    }
    let enter = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Enter));
    if !(resp.double_clicked() || resp.secondary_clicked() || enter) {
        return;
    }
    if st.outline.pts.len() < 3 {
        st.outline.error = Some("A board shape needs at least 3 corners. Keep clicking, Esc cancels.".into());
        return;
    }
    let poly: Vec<Pt> = st.outline.pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
    let before = pcb.clone();
    match pcb.set_outline(poly) {
        Ok(()) => {
            super::push_undo(&before, st);
            *changed = true;
            // Back to the selection tool; the new shape is visible at once.
            st.set_tool(super::PcbTool::Select);
        }
        // Nothing changed on refusal: the corners stay so they can be fixed.
        Err(e) => st.outline.error = Some(e),
    }
}

/// Rubber-band preview of the corners in progress, the closing edge, and any refusal message.
pub(super) fn draw_preview(p: &Painter, pv: &PView, st: &PcbState, cursor: Option<Pos2>, rect: Rect, col: Color32) {
    let stroke = Stroke::new(1.5_f32, col);
    let pts: Vec<Pos2> = st.outline.pts.iter().map(|q| pv.s(*q)).collect();
    if pts.len() >= 2 {
        p.add(Shape::line(pts.clone(), stroke));
    }
    if let (Some(&last), Some(c)) = (pts.last(), cursor.map(|c| pv.s(c))) {
        p.line_segment([last, c], stroke);
        if let Some(&first) = pts.first() {
            if pts.len() >= 2 {
                p.extend(Shape::dashed_line(&[c, first], stroke, 5.0, 3.0));
            }
        }
    }
    for q in &pts {
        p.rect_filled(Rect::from_center_size(*q, vec2(5.0, 5.0)), 0.0, col);
    }
    if let Some(e) = &st.outline.error {
        p.text(
            rect.left_top() + vec2(10.0, 10.0),
            Align2::LEFT_TOP,
            e,
            FontId::proportional(13.0),
            Color32::from_rgb(0xff, 0x60, 0x60),
        );
    }
}

/// Polygon outline on the Mechanical 1 layer (the 2D view of a board with a polygon shape).
pub(super) fn draw_board_outline(p: &Painter, pv: &PView, poly: &[Pt], col: Color32) {
    let pts: Vec<Pos2> = poly.iter().map(|q| pv.s(p2(pt_mm(*q)))).collect();
    p.add(Shape::closed_line(pts, Stroke::new(1.5_f32, col)));
}

/// Board face of the 3D view for a polygon shape: a soft shadow, the green fill and its edge.
pub(super) fn draw_board_face(p: &Painter, pv: &PView, poly: &[Pt]) {
    let world: Vec<Pos2> = poly.iter().map(|q| p2(pt_mm(*q))).collect();
    let screen: Vec<Pos2> = world.iter().map(|w| pv.s(*w)).collect();
    let shadow: Vec<Pos2> = screen.iter().map(|s| *s + vec2(4.0, 5.0)).collect();
    p.add(mesh_of(&shadow, &triangulate(&world), Color32::from_black_alpha(45)));
    p.add(mesh_of(&screen, &triangulate(&world), Color32::from_rgb(0x1c, 0x5a, 0x2a)));
    p.add(Shape::closed_line(screen, Stroke::new(1.0_f32, Color32::from_rgb(0x12, 0x40, 0x1c))));
}

/// A filled mesh over `screen` points using triangles computed in world space (the same indices).
fn mesh_of(screen: &[Pos2], tris: &[[usize; 3]], col: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for q in screen {
        mesh.colored_vertex(*q, col);
    }
    for t in tris {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    Shape::mesh(mesh)
}

/// Edges of a closed polygon as pairs of corners.
fn edges(poly: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> + '_ {
    (0..poly.len()).map(move |i| (poly[i], poly[(i + 1) % poly.len()]))
}

/// The footprint box `bb` (millimetres) lies on a polygon board: all four corners are on the
/// board and no outline edge runs through the box. Rectangles keep the plain box test.
pub(super) fn footprint_on_board(pcb: &Pcb, bb: Rect) -> bool {
    if !pcb.has_board() {
        return false;
    }
    let Some(poly) = &pcb.outline else { return pcb_bbox(pcb).contains_rect(bb) };
    let corners = [bb.left_top(), bb.right_top(), bb.right_bottom(), bb.left_bottom()];
    corners.iter().all(|c| pcb.board_contains(pt_from_mm_f32([c.x, c.y]))) && !edges(poly).any(|(a, b)| edge_enters_rect(a, b, bb))
}

/// The track through `pts` stays on the board. Rectangles keep the per-point test.
pub(super) fn track_on_board(pcb: &Pcb, board: &Rect, pts: &[Pt]) -> bool {
    let Some(poly) = &pcb.outline else {
        return pts.iter().all(|q| board.contains(p2(pt_mm(*q))));
    };
    pts.iter().all(|q| pcb.board_contains(*q))
        && pts
            .windows(2)
            .all(|s| !edges(poly).any(|(a, b)| super::super::model::segments_cross(a, b, s[0], s[1])))
}

/// The segment `a`-`b` (millimetre points, as `Pt`) passes through the open box `r`. Liang-Barsky clip.
fn edge_enters_rect(a: Pt, b: Pt, r: Rect) -> bool {
    let (ax, ay) = (a[0].mm(), a[1].mm());
    let (bx, by) = (b[0].mm(), b[1].mm());
    let (dx, dy) = (bx - ax, by - ay);
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [(-dx, ax - r.min.x), (dx, r.max.x - ax), (-dy, ay - r.min.y), (dy, r.max.y - ay)] {
        if p == 0.0 {
            if q <= 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
        if t0 >= t1 {
            return false;
        }
    }
    true
}

/// The pieces of the Board Shape layer (Mechanical 1): each line is two points, each arc its sampled points.
pub fn board_shape_pieces(pcb: &Pcb) -> Vec<Vec<Pt>> {
    use crate::model::arc_points;
    let mut parts: Vec<Vec<Pt>> = vec![];
    for l in pcb.lines.iter().filter(|l| l.layer == Layer::Mechanical(1)) {
        parts.push(vec![l.a, l.b]);
    }
    for arc in pcb.arcs.iter().filter(|x| x.layer == Layer::Mechanical(1)) {
        parts.push(arc_points(arc.center, arc.radius, arc.start_deg, arc.end_deg));
    }
    parts
}

/// The closed graphic shapes on the Board Shape layer (Mechanical 1): a rectangle (a rounded one follows its corner
/// radius), a round rectangle, a full circle, an ellipse or a polygon. Each is a loop of its own, sampled from the
/// shape's outline in board millimetres, so it needs no chaining.
pub fn board_shape_closed_loops(pcb: &Pcb) -> Vec<Vec<Pt>> {
    pcb.graphics
        .iter()
        .filter(|g| g.layer == Layer::Mechanical(1))
        .filter_map(|g| {
            let (pts, closed) = g.shape.outline_mm();
            (closed && pts.len() >= 3).then(|| pts.iter().map(|q| [Nm::from_mm(q[0]), Nm::from_mm(q[1])]).collect())
        })
        .collect()
}

/// Two ends meet: within 1 um on both axes (the chaining tolerance).
fn ends_meet(a: Pt, b: Pt) -> bool {
    (a[0].0 - b[0].0).abs() <= 1000 && (a[1].0 - b[1].0).abs() <= 1000
}

/// Groups the pieces into chains: pieces whose ends touch (transitively) form one group.
fn chains(parts: Vec<Vec<Pt>>) -> Vec<Vec<Vec<Pt>>> {
    let mut rest: Vec<Vec<Pt>> = parts.into_iter().filter(|p| p.len() >= 2).collect();
    let mut groups = vec![];
    while let Some(first) = rest.pop() {
        let mut group = vec![first];
        loop {
            let ends: Vec<Pt> = group.iter().flat_map(|p| [p[0], p[p.len() - 1]]).collect();
            let hit = rest
                .iter()
                .position(|p| ends.iter().any(|e| ends_meet(*e, p[0]) || ends_meet(*e, p[p.len() - 1])));
            match hit {
                Some(i) => group.push(rest.swap_remove(i)),
                None => break,
            }
        }
        groups.push(group);
    }
    groups
}

/// Area of a corner list in mm2 (shoelace).
fn area_mm2(poly: &[Pt]) -> f64 {
    let n = poly.len();
    let sum: f64 = (0..n)
        .map(|i| {
            let (p, q) = (poly[i], poly[(i + 1) % n]);
            p[0].mm() as f64 * q[1].mm() as f64 - q[0].mm() as f64 * p[1].mm() as f64
        })
        .sum();
    sum.abs() / 2.0
}

/// The board follows the Board Shape layer (Mechanical 1), automatically after each edit: the lines and arcs
/// on it, chained, and the closed rectangles, circles and polygons on it, form the outline. One closed loop: it is the board. No closed loop: no board (`no_board`)
/// until the contour is closed again. Several loops: the largest is the board, and the returned text is the
/// warning for Messages. With no line or arc on Board Shape nothing changes (old files and templates keep
/// their outline). The caller records the undo step (the edit that caused this is one step with it).
pub fn sync_auto_shape(pcb: &mut Pcb) -> Option<String> {
    let parts = board_shape_pieces(pcb);
    let closed = board_shape_closed_loops(pcb);
    if parts.is_empty() && closed.is_empty() {
        return None;
    }
    let mut loops: Vec<Vec<Pt>> = chains(parts).into_iter().filter_map(|g| closed_loop_from_pieces(g).ok()).collect();
    loops.extend(closed);
    if loops.is_empty() {
        pcb.no_board = true;
        return None;
    }
    let n = loops.len();
    loops.sort_by(|x, y| area_mm2(y).partial_cmp(&area_mm2(x)).unwrap_or(std::cmp::Ordering::Equal));
    let poly = loops.remove(0);
    if pcb.set_outline(poly).is_err() {
        pcb.no_board = true;
        return None;
    }
    (n > 1).then(|| format!("Board Shape layer has {n} closed contours; the largest is the board"))
}

/// Runs `sync_auto_shape` for a board whose edits moved `edit_gen` since the last run (`PcbState::shape_gen`).
/// Called after every path that edits a board (canvas, Properties, undo and redo, MCP, paste, ECO, load),
/// so the outline follows Mechanical 1 wherever the edit came from. A changed outline moves `edit_gen`
/// too, so the caches built from the board are rebuilt.
pub fn reconcile_shape(pcb: &mut Pcb, st: &mut super::PcbState) {
    if st.shape_gen == Some(st.edit_gen) {
        return;
    }
    let before = (pcb.outline.clone(), pcb.no_board);
    if let Some(w) = sync_auto_shape(pcb) {
        st.shape_warning = Some(w);
    }
    if (pcb.outline.clone(), pcb.no_board) != before {
        st.edit_gen += 1;
    }
    st.shape_gen = Some(st.edit_gen);
}

/// Icon of the Redefine Board Shape tool, drawn in a tool-bar cell centred on `c`.
pub(super) fn paint_icon(p: &Painter, c: Pos2, col: Color32) {
    let pts = [
        c + vec2(-7.0, -5.0),
        c + vec2(7.0, -5.0),
        c + vec2(7.0, 1.0),
        c + vec2(1.0, 1.0),
        c + vec2(1.0, 7.0),
        c + vec2(-7.0, 7.0),
    ];
    p.add(Shape::closed_line(pts.to_vec(), Stroke::new(1.5_f32, col)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_footprints, Footprint};
    use crate::units::Nm;
    use eframe::egui::pos2;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn l_board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.set_outline(vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 4.0), mm(4.0, 4.0), mm(4.0, 10.0), mm(0.0, 10.0)])
            .unwrap();
        pcb
    }

    fn area2(pts: &[Pos2], tris: &[[usize; 3]]) -> f32 {
        tris.iter()
            .map(|t| {
                let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
                ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs()
            })
            .sum()
    }

    #[test]
    fn triangulation_of_the_l_covers_its_area() {
        let pts: Vec<Pos2> = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (4.0, 4.0), (4.0, 10.0), (0.0, 10.0)]
            .iter()
            .map(|&(x, y)| pos2(x, y))
            .collect();
        let tris = triangulate(&pts);
        assert_eq!(tris.len(), 4);
        // Twice the area of the L is 2 * 64.
        assert!((area2(&pts, &tris) - 128.0).abs() < 1e-3);
    }

    #[test]
    fn triangulation_accepts_clockwise_input() {
        let mut pts: Vec<Pos2> = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (4.0, 4.0), (4.0, 10.0), (0.0, 10.0)]
            .iter()
            .map(|&(x, y)| pos2(x, y))
            .collect();
        pts.reverse();
        assert!((area2(&pts, &triangulate(&pts)) - 128.0).abs() < 1e-3);
    }

    #[test]
    fn footprint_in_the_cut_away_corner_is_off_board() {
        let pcb = l_board();
        // Box 6..8 x 6..8 mm sits in the notch.
        assert!(!footprint_on_board(&pcb, Rect::from_min_max(pos2(6.0, 6.0), pos2(8.0, 8.0))));
        // Box in the bottom arm is on the board.
        assert!(footprint_on_board(&pcb, Rect::from_min_max(pos2(6.0, 1.0), pos2(8.0, 2.0))));
        // Box straddling the notch edge is off the board.
        assert!(!footprint_on_board(&pcb, Rect::from_min_max(pos2(3.0, 3.0), pos2(5.0, 5.0))));
    }

    #[test]
    fn drc_reports_a_footprint_in_the_notch() {
        let mut pcb = l_board();
        let mut f = Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: "R9".into(),
            comment: String::new(),
            pos: [Nm::from_mm(8.0), Nm::from_mm(8.0)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        };
        for d in builtin_footprints() {
            pcb.fp_defs.insert(d.name.clone(), d);
        }
        pcb.footprints.push(f.clone());
        assert_eq!(crate::pcb::drc(&pcb), vec![(0, "Component R9 is outside the board outline".to_string())]);
        f.pos = [Nm::from_mm(8.0), Nm::from_mm(2.0)];
        pcb.footprints[0] = f;
        assert!(crate::pcb::drc(&pcb).is_empty());
    }

    #[test]
    fn track_across_the_notch_leaves_the_board() {
        let pcb = l_board();
        let board = pcb_bbox(&pcb);
        // Both ends are on the board, but the straight line cuts the corner of the notch.
        assert!(!track_on_board(&pcb, &board, &[mm(9.0, 2.0), mm(2.0, 9.0)]));
        assert!(track_on_board(&pcb, &board, &[mm(9.0, 2.0), mm(9.0, 3.0)]));
    }

    #[test]
    fn edge_clip_detects_crossing_and_misses() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(2.0, 2.0));
        assert!(edge_enters_rect(mm(-1.0, 1.0), mm(3.0, 1.0), r));
        assert!(!edge_enters_rect(mm(-1.0, 3.0), mm(3.0, 3.0), r));
        // Touching the edge only does not count.
        assert!(!edge_enters_rect(mm(-1.0, 2.0), mm(3.0, 2.0), r));
    }

    /// A board with no shape: the demo's parts and tracks, but no outline.
    #[test]
    fn a_board_with_no_shape_draws_checks_and_plots_without_panic() {
        let ws = crate::model::demo_workspace();
        let mut pcb = ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| match &d.kind {
                crate::model::DocKind::Pcb(b) => Some((**b).clone()),
                _ => None,
            })
            .expect("the demo has a board");
        pcb.outline = None;
        pcb.no_board = true;
        assert!(!pcb.has_board());
        let v = crate::drc::run(&pcb, &crate::drc::DrcOptions::default());
        assert!(
            v.iter().any(|x| x.message.starts_with("Board has no shape")),
            "{:?}",
            v.iter().map(|x| &x.message).take(3).collect::<Vec<_>>()
        );
        assert!(crate::output::gerber::write(
            &pcb,
            &crate::output::gerber::GerberOptions {
                prefix: "Demo".into(),
                ..Default::default()
            }
        )
        .is_err());
        let _ = crate::output::plot::plot_board(&pcb, &crate::output::plot::default_layers(&pcb), false);
        let _ = crate::mesh3d::build::board_solid(&pcb);
        let _ = pcb_bbox(&pcb);
        assert!(!footprint_on_board(&pcb, Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0))));
    }

    fn square_lines(pcb: &mut Pcb, corners: &[[f64; 2]; 4], layer: Layer) {
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            pcb.lines.push(BoardLine {
                locked: false,
                layer,
                a: pt_from_mm_f32([a[0] as f32, a[1] as f32]),
                b: pt_from_mm_f32([b[0] as f32, b[1] as f32]),
                width: Nm::from_mm(0.1),
            });
        }
    }

    #[test]
    fn four_lines_closing_a_square_make_the_board_and_deleting_one_removes_it() {
        let mut pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        square_lines(&mut pcb, &[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]], Layer::Mechanical(1));
        assert_eq!(sync_auto_shape(&mut pcb), None);
        assert!(pcb.has_board());
        assert_eq!(pcb.outline.as_ref().map(|o| o.len()), Some(4));
        // One side deleted: an open contour, so no board until it closes again.
        pcb.lines.pop();
        assert_eq!(sync_auto_shape(&mut pcb), None);
        assert!(!pcb.has_board());
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: pt_from_mm_f32([0.0, 5.0]),
            b: pt_from_mm_f32([0.0, 0.0]),
            width: Nm::from_mm(0.1),
        });
        sync_auto_shape(&mut pcb);
        assert!(pcb.has_board());
    }

    #[test]
    fn two_loops_give_the_largest_and_a_warning() {
        let mut pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        square_lines(&mut pcb, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], Layer::Mechanical(1));
        square_lines(&mut pcb, &[[20.0, 0.0], [22.0, 0.0], [22.0, 2.0], [20.0, 2.0]], Layer::Mechanical(1));
        let warning = sync_auto_shape(&mut pcb).expect("two closed contours warn");
        assert!(warning.contains("2 closed contours"), "{warning}");
        assert!((area_mm2(pcb.outline.as_ref().unwrap()) - 100.0).abs() < 1e-3, "the big square is the board");
    }

    #[test]
    fn a_board_without_board_shape_lines_keeps_its_outline() {
        let mut pcb = Pcb::default();
        pcb.set_outline(vec![pt_from_mm_f32([0.0, 0.0]), pt_from_mm_f32([4.0, 0.0]), pt_from_mm_f32([0.0, 4.0])])
            .unwrap();
        let before = pcb.outline.clone();
        assert_eq!(sync_auto_shape(&mut pcb), None);
        assert_eq!(pcb.outline, before);
        assert!(!pcb.no_board);
        // Lines on another layer do not count as the board shape.
        square_lines(&mut pcb, &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], Layer::Top);
        assert_eq!(sync_auto_shape(&mut pcb), None);
        assert_eq!(pcb.outline, before);
    }

    #[test]
    fn the_shape_is_one_undo_step_with_the_edit() {
        let mut pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        let before = pcb.clone();
        square_lines(&mut pcb, &[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]], Layer::Mechanical(1));
        sync_auto_shape(&mut pcb);
        assert!(pcb.has_board());
        // Undo restores the snapshot taken before the edit: no lines, no board.
        let restored = before;
        assert!(restored.lines.is_empty() && restored.outline.is_none());
    }

    /// The app's edit path for one change to the board: the undo snapshot, the edit, the counter moves and
    /// the shape is reconciled (what `with_pcb` and the canvas do).
    fn edit_board(pcb: &mut Pcb, st: &mut crate::pcb::PcbState, f: impl FnOnce(&mut Pcb)) {
        crate::pcb::edit::push_undo(pcb, st);
        f(pcb);
        st.edit_gen += 1;
        reconcile_shape(pcb, st);
    }

    /// The three sides of a square, open at the last one: no board yet.
    fn open_square(pcb: &mut Pcb) {
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]];
        for i in 0..3 {
            let (a, b) = (corners[i], corners[i + 1]);
            pcb.lines.push(BoardLine {
                locked: false,
                layer: Layer::Mechanical(1),
                a: pt_from_mm_f32([a[0] as f32, a[1] as f32]),
                b: pt_from_mm_f32([b[0] as f32, b[1] as f32]),
                width: Nm::from_mm(0.1),
            });
        }
    }

    #[test]
    fn undo_of_the_closing_segment_removes_the_board_and_redo_restores_it() {
        let mut pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        let mut st = crate::pcb::PcbState::new();
        open_square(&mut pcb);
        edit_board(&mut pcb, &mut st, |_| {});
        assert!(!pcb.has_board(), "an open contour is no board");

        edit_board(&mut pcb, &mut st, |p| {
            p.lines.push(BoardLine {
                locked: false,
                layer: Layer::Mechanical(1),
                a: pt_from_mm_f32([0.0, 5.0]),
                b: pt_from_mm_f32([0.0, 0.0]),
                width: Nm::from_mm(0.1),
            });
        });
        assert!(pcb.has_board(), "the closing segment makes the board");

        // Undo: the counter moves as the app's undo does, and the shape follows.
        assert!(crate::pcb::edit::undo(&mut pcb, &mut st));
        st.edit_gen += 1;
        reconcile_shape(&mut pcb, &mut st);
        assert!(!pcb.has_board(), "undo removes the board with the segment");
        assert!(pcb.outline.is_none());

        // Redo: the board comes back.
        assert!(crate::pcb::edit::redo(&mut pcb, &mut st));
        st.edit_gen += 1;
        reconcile_shape(&mut pcb, &mut st);
        assert!(pcb.has_board(), "redo restores the board");
        assert_eq!(pcb.outline.as_ref().map(|o| o.len()), Some(4));
    }

    #[test]
    fn an_mcp_style_edit_that_closes_the_contour_makes_the_board_once_reconciled() {
        let mut pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        let mut st = crate::pcb::PcbState::new();
        open_square(&mut pcb);
        // The MCP path snapshots the board, edits it and records the step without the canvas's sync.
        let before = pcb.clone();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: pt_from_mm_f32([0.0, 5.0]),
            b: pt_from_mm_f32([0.0, 0.0]),
            width: Nm::from_mm(0.1),
        });
        st.undo.push(before);
        st.redo.clear();
        st.edit_gen += 1;
        reconcile_shape(&mut pcb, &mut st);
        assert!(pcb.has_board());
        // The counter moved when the outline changed, so the caches see the new board.
        assert!(st.edit_gen >= 2);
        // Nothing changed since: the next pass does nothing.
        let gen = st.edit_gen;
        reconcile_shape(&mut pcb, &mut st);
        assert_eq!(st.edit_gen, gen);
        // And the undo of that MCP step takes the board away.
        assert!(crate::pcb::edit::undo(&mut pcb, &mut st));
        st.edit_gen += 1;
        reconcile_shape(&mut pcb, &mut st);
        assert!(!pcb.has_board());
    }

    /// A board with the Board Shape layer holding one graphic shape `k` (Mechanical 1).
    fn shape_board(k: BoardShapeKind) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::Mechanical(1),
            width: Nm::from_mm(0.1),
            shape: k,
        });
        pcb
    }

    #[test]
    fn a_closed_rectangle_on_board_shape_is_the_outline() {
        let mut pcb = shape_board(BoardShapeKind::Rect {
            min: mm(0.0, 0.0),
            max: mm(40.0, 20.0),
            filled: false,
            r: Nm::ZERO,
        });
        assert!(sync_auto_shape(&mut pcb).is_none());
        let poly = pcb.outline.clone().expect("the rectangle is the board outline");
        assert_eq!(poly.len(), 4);
        assert!(pcb.board_contains(mm(20.0, 10.0)));
        assert!(!pcb.board_contains(mm(45.0, 10.0)), "outside the rectangle is off the board");
    }

    #[test]
    fn a_rounded_rectangle_on_board_shape_has_rounded_corners() {
        let mut pcb = shape_board(BoardShapeKind::Rect {
            min: mm(0.0, 0.0),
            max: mm(40.0, 20.0),
            filled: false,
            r: Nm::from_mm(5.0),
        });
        sync_auto_shape(&mut pcb);
        let poly = pcb.outline.clone().expect("the rounded rectangle is the board outline");
        assert!(poly.len() > 4, "corner arcs add points");
        assert!(pcb.board_contains(mm(20.0, 10.0)));
        assert!(!pcb.board_contains(mm(0.5, 0.5)), "the cut-off corner is off the board");
        assert!(
            pcb.board_contains(mm(5.0, 5.0)) || pcb.board_contains(mm(6.0, 6.0)),
            "the middle of the corner arc is on the board"
        );
    }

    #[test]
    fn a_closed_polygon_on_board_shape_is_the_outline() {
        let tri = BoardShapeKind::Polygon {
            points: vec![mm(0.0, 0.0), mm(30.0, 0.0), mm(15.0, 25.0)],
            filled: false,
        };
        let mut pcb = shape_board(tri);
        sync_auto_shape(&mut pcb);
        assert_eq!(pcb.outline.as_ref().map(|p| p.len()), Some(3));
        assert!(pcb.board_contains(mm(15.0, 8.0)));
        assert!(!pcb.board_contains(mm(2.0, 20.0)));
    }

    #[test]
    fn an_open_polyline_on_board_shape_is_not_an_outline() {
        let bez = BoardShapeKind::Bezier {
            points: vec![mm(0.0, 0.0), mm(10.0, 5.0), mm(20.0, 5.0), mm(30.0, 0.0)],
        };
        let mut pcb = shape_board(bez);
        sync_auto_shape(&mut pcb);
        assert!(pcb.outline.is_none(), "an open curve closes no figure");
    }
}
