//! Measure Distance and Measure Angle, shared by the board and the schematic. Clicks fix the points (snapped like
//! the other tools); the measurement stays on screen, and follows the pointer for the point still to come, until
//! the next click starts a new one, Esc or a right-click ends the tool. Nothing here is saved in the document.
//!
//! The drawing takes the document's view as closures: `s` maps a point of the document to the screen, `fmt`
//! formats a length in the document's unit. The board passes its view and mm/mil, the schematic its sheet view and
//! its unit.
//!
//! Distance: A and B; the line A-B with its length, and the right triangle legs (dashed): the horizontal leg with
//! ΔX and the vertical leg with ΔY. Angle: the centre, then the start and the end point; the two rays from the
//! centre, the arc at the start radius, the angle counter-clockwise (y up, as the user sees it) with its clockwise
//! complement, the chord between the arc's ends (dashed) and the radii.

use super::PcbTool;
use crate::ui_kit::pal;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

/// Points a Measure Distance takes (A, B).
pub const DIST_POINTS: usize = 2;
/// Points a Measure Angle takes (centre, start, end).
pub const ANGLE_POINTS: usize = 3;

const LEG_X: Color32 = Color32::from_rgb(0x5a, 0xd6, 0xff);
const LEG_Y: Color32 = Color32::from_rgb(0xff, 0xb0, 0x50);
const ANGLE_COL: Color32 = Color32::from_rgb(0xff, 0xd0, 0x60);

/// Points a measure tool takes before its measurement is complete.
pub fn points_needed(t: PcbTool) -> usize {
    if t == PcbTool::MeasureAngle {
        ANGLE_POINTS
    } else {
        DIST_POINTS
    }
}

/// The points of the measurement, in document units (board mm or sheet units).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasureState {
    pub pts: Vec<Pos2>,
}

impl MeasureState {
    /// A click: a complete measurement is replaced by a new one that starts at the click.
    pub fn click(&mut self, need: usize, p: Pos2) {
        if self.pts.len() >= need {
            self.pts.clear();
        }
        self.pts.push(p);
    }

    pub fn clear(&mut self) {
        self.pts.clear();
    }
}

/// Distance A-B and its legs (the legs as lengths, so both are positive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    pub len: f32,
    pub dx: f32,
    pub dy: f32,
}

/// The distance between two points.
pub fn distance(a: Pos2, b: Pos2) -> Distance {
    Distance {
        len: a.distance(b),
        dx: (b.x - a.x).abs(),
        dy: (b.y - a.y).abs(),
    }
}

/// An angle at a centre: the sweep from the start ray to the end ray counter-clockwise (`ccw_deg`, in [0, 360)),
/// its clockwise complement, the radius of the start and the end point, the chord and the arc length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Angle {
    pub ccw_deg: f32,
    pub cw_deg: f32,
    pub r_start: f32,
    pub r_end: f32,
    /// Chord between the start point and the arc's end, at the start radius: 2 r sin(θ/2).
    pub chord: f32,
    /// Arc length at the start radius for the counter-clockwise sweep: r θ.
    pub arc: f32,
}

/// Chord of an arc of radius `r` swept by `sweep_deg`: 2 r sin(θ/2).
pub fn chord_len(r: f32, sweep_deg: f32) -> f32 {
    2.0 * r * (sweep_deg.to_radians() / 2.0).sin().abs()
}

/// Arc length of radius `r` swept by `sweep_deg`: r θ.
pub fn arc_len(r: f32, sweep_deg: f32) -> f32 {
    r * sweep_deg.to_radians()
}

/// The angle at `c` from `s` to `e` (model coordinates, y down). Angles are taken with y up, so
/// counter-clockwise is counter-clockwise on screen. None when the start or the end is the centre.
pub fn angle(c: Pos2, s: Pos2, e: Pos2) -> Option<Angle> {
    let (vs, ve) = (s - c, e - c);
    let (rs, re) = (vs.length(), ve.length());
    if rs < 1e-6 || re < 1e-6 {
        return None;
    }
    let a0 = (-vs.y).atan2(vs.x);
    let a1 = (-ve.y).atan2(ve.x);
    let mut ccw = (a1 - a0).to_degrees().rem_euclid(360.0);
    if ccw >= 360.0 - 1e-4 {
        ccw = 0.0;
    }
    let cw = if ccw == 0.0 { 0.0 } else { 360.0 - ccw };
    Some(Angle {
        ccw_deg: ccw,
        cw_deg: cw,
        r_start: rs,
        r_end: re,
        chord: chord_len(rs, ccw),
        arc: arc_len(rs, ccw),
    })
}

/// The lines the HUD box shows for the measurement in progress, as (label, value). `hover` stands for the point
/// still to come. Empty when nothing is measured yet.
pub fn hud_rows(tool: PcbTool, st: &MeasureState, hover: Option<Pos2>, fmt: &dyn Fn(f32) -> String) -> Vec<(&'static str, String)> {
    let pts = points(tool, st, hover);
    match tool {
        PcbTool::MeasureAngle => {
            let [c, s, e] = match pts.as_slice() {
                [c, s, e] => [*c, *s, *e],
                _ => return Vec::new(),
            };
            match angle(c, s, e) {
                Some(a) => {
                    let mut rows = vec![
                        ("Angle", format!("{:.2}°", a.ccw_deg)),
                        ("CW", format!("{:.2}°", a.cw_deg)),
                        ("Radius", fmt(a.r_start)),
                        ("Chord", fmt(a.chord)),
                        ("Arc", fmt(a.arc)),
                    ];
                    // The end point at another distance: both radii are shown.
                    if (a.r_start - a.r_end).abs() > 1e-4 {
                        rows.push(("R end", fmt(a.r_end)));
                    }
                    rows
                }
                None => Vec::new(),
            }
        }
        _ => match pts.as_slice() {
            [a, b] => {
                let d = distance(*a, *b);
                vec![("Distance", fmt(d.len)), ("ΔX", fmt(d.dx)), ("ΔY", fmt(d.dy))]
            }
            _ => Vec::new(),
        },
    }
}

/// The points to draw: the fixed ones, then `hover` for the first point still to come.
fn points(tool: PcbTool, st: &MeasureState, hover: Option<Pos2>) -> Vec<Pos2> {
    let mut pts = st.pts.clone();
    if pts.len() < points_needed(tool) {
        if let Some(h) = hover {
            if !pts.is_empty() {
                pts.push(h);
            }
        }
    }
    pts
}

/// Draws the measurement. `s` maps document points to the screen; `fmt` formats a length.
pub fn draw(p: &Painter, s: &dyn Fn(Pos2) -> Pos2, tool: PcbTool, st: &MeasureState, hover: Option<Pos2>, fmt: &dyn Fn(f32) -> String, ink: Color32) {
    let pts = points(tool, st, hover);
    if tool == PcbTool::MeasureAngle {
        match pts.as_slice() {
            [c, sp, e] => draw_angle(p, s, *c, *sp, *e, fmt, ink),
            // The end point is not placed yet: the start ray alone.
            [c, sp] => {
                p.line_segment([s(*c), s(*sp)], Stroke::new(1.5_f32, ink));
            }
            _ => {}
        }
    } else if let [a, b] = pts.as_slice() {
        draw_distance(p, s, *a, *b, fmt, ink);
    }
    mark(p, s, &pts, ink);
}

fn mark(p: &Painter, s: &dyn Fn(Pos2) -> Pos2, pts: &[Pos2], ink: Color32) {
    for q in pts {
        p.circle_stroke(s(*q), 3.0, Stroke::new(1.0_f32, ink));
    }
}

fn draw_distance(p: &Painter, s: &dyn Fn(Pos2) -> Pos2, a: Pos2, b: Pos2, fmt: &dyn Fn(f32) -> String, ink: Color32) {
    let d = distance(a, b);
    // The corner of the right triangle: (B.x, A.y).
    let corner = pos2(b.x, a.y);
    let (sa, sb, sc) = (s(a), s(b), s(corner));
    p.line_segment([sa, sb], Stroke::new(1.5_f32, ink));
    p.extend(Shape::dashed_line(&[sa, sc], Stroke::new(1.2_f32, LEG_X), 5.0, 4.0));
    p.extend(Shape::dashed_line(&[sc, sb], Stroke::new(1.2_f32, LEG_Y), 5.0, 4.0));
    // Labels: the length on the outside of the hypotenuse, ΔX under the horizontal leg, ΔY right of the vertical one.
    let mid = sa.lerp(sb, 0.5);
    let out = (mid - sc).normalized() * 10.0;
    text(p, mid + out, Align2::CENTER_CENTER, &format!("L {}", fmt(d.len)), ink);
    text(p, sa.lerp(sc, 0.5) + vec2(0.0, 12.0), Align2::CENTER_TOP, &format!("ΔX {}", fmt(d.dx)), LEG_X);
    text(p, sc.lerp(sb, 0.5) + vec2(8.0, 0.0), Align2::LEFT_CENTER, &format!("ΔY {}", fmt(d.dy)), LEG_Y);
}

fn draw_angle(p: &Painter, s: &dyn Fn(Pos2) -> Pos2, c: Pos2, sp: Pos2, e: Pos2, fmt: &dyn Fn(f32) -> String, ink: Color32) {
    let Some(a) = angle(c, sp, e) else { return };
    let ray_len = a.r_start.max(a.r_end) * 1.2;
    let dir = |q: Pos2| (q - c).normalized();
    let end_ray = c + dir(e) * ray_len;
    p.line_segment([s(c), s(c + dir(sp) * ray_len)], Stroke::new(1.2_f32, ink));
    p.line_segment([s(c), s(end_ray)], Stroke::new(1.2_f32, ink));
    // The arc is drawn at the start radius, counter-clockwise from the start ray through the sweep (model y is
    // down, so the angle is taken with y flipped and the point is placed back the same way).
    let rr = a.r_start.max(1e-3);
    let a0 = (-(sp - c).y).atan2((sp - c).x);
    let sweep = a.ccw_deg.to_radians();
    let on_arc = |t: f32| s(pos2(c.x + rr * t.cos(), c.y - rr * t.sin()));
    let n = ((a.ccw_deg / 3.0).ceil() as usize).clamp(8, 240);
    let arc: Vec<Pos2> = (0..=n).map(|i| on_arc(a0 + sweep * i as f32 / n as f32)).collect();
    p.add(Shape::line(arc, Stroke::new(1.5_f32, ANGLE_COL)));
    // The angle, at the middle of the arc (outside it).
    let mid_t = a0 + sweep / 2.0;
    let lab = s(pos2(c.x + rr * 1.35 * mid_t.cos(), c.y - rr * 1.35 * mid_t.sin()));
    text(p, lab, Align2::CENTER_CENTER, &format!("{:.2}°", a.ccw_deg), ANGLE_COL);
    // The chord: dashed, from the start point to the arc's end at the start radius, labelled outside its middle.
    let (ps, pe) = (s(sp), on_arc(a0 + sweep));
    p.extend(Shape::dashed_line(&[ps, pe], Stroke::new(1.2_f32, LEG_X), 5.0, 4.0));
    let cm = ps.lerp(pe, 0.5);
    let out = (cm - s(c)).normalized() * 12.0;
    text(p, cm + out, Align2::CENTER_CENTER, &format!("Chord {}", fmt(a.chord)), LEG_X);
    // The radius, on the start ray (left of it); the end's own radius only when it differs.
    let on_ray = s(c + dir(sp) * (a.r_start * 0.5));
    text(p, on_ray + vec2(-8.0, 0.0), Align2::RIGHT_CENTER, &format!("R {}", fmt(a.r_start)), ink);
    if (a.r_start - a.r_end).abs() > 1e-4 {
        text(p, s(e) + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, &format!("R end {}", fmt(a.r_end)), ink);
    }
}

/// A label on a dark backing, so it reads over copper and pads.
fn text(p: &Painter, at: Pos2, align: Align2, s: &str, col: Color32) {
    let galley = p.layout_no_wrap(s.to_string(), FontId::proportional(13.0), col);
    let r = align.anchor_size(at, galley.size()).expand(3.0);
    p.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(0x12, 0x12, 0x12, 215));
    p.galley(r.min + vec2(3.0, 3.0), galley, col);
}

/// The HUD box at the top-right of `canvas` (below the document's tool bar): the values of the measurement in progress. Nothing when none is shown.
pub fn hud(p: &Painter, canvas: Rect, tool: PcbTool, st: &MeasureState, hover: Option<Pos2>, fmt: &dyn Fn(f32) -> String) {
    let rows = hud_rows(tool, st, hover, fmt);
    if rows.is_empty() {
        return;
    }
    let line = 16.0;
    let w = 200.0;
    let h = 8.0 + rows.len() as f32 * line + 4.0;
    let r = Rect::from_min_size(pos2(canvas.max.x - w - 8.0, canvas.min.y + 64.0), vec2(w, h));
    p.rect_filled(r, 3.0, Color32::from_rgb(0x2e, 0x2e, 0x2e));
    p.rect_stroke(r, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(0x55, 0x55, 0x55)), StrokeKind::Inside);
    for (i, (label, value)) in rows.iter().enumerate() {
        let y = r.min.y + 6.0 + i as f32 * line;
        p.text(pos2(r.min.x + 8.0, y), Align2::LEFT_TOP, label, FontId::proportional(12.0), pal::WEAK);
        p.text(
            pos2(r.max.x - 8.0, y),
            Align2::RIGHT_TOP,
            value,
            FontId::proportional(12.0),
            Color32::from_rgb(0xea, 0xea, 0xea),
        );
    }
}

/// The status bar line for the measurement in progress ("Distance 12.700 mm, ΔX ..., ΔY ..."), or None.
pub fn status_line(tool: PcbTool, st: &MeasureState, hover: Option<Pos2>, fmt: &dyn Fn(f32) -> String) -> Option<String> {
    let rows = hud_rows(tool, st, hover, fmt);
    if rows.is_empty() {
        return None;
    }
    Some(rows.iter().map(|(l, v)| format!("{l} {v}")).collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::fmt_mm;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn mm(v: f32) -> String {
        fmt_mm(v, true)
    }

    #[test]
    fn distance_and_legs() {
        let d = distance(pos2(1.0, 2.0), pos2(4.0, 6.0));
        assert!(close(d.len, 5.0) && close(d.dx, 3.0) && close(d.dy, 4.0));
        let d = distance(pos2(4.0, 6.0), pos2(1.0, 2.0));
        assert!(close(d.dx, 3.0) && close(d.dy, 4.0), "legs are lengths");
        assert!(close(distance(pos2(0.0, 0.0), pos2(0.0, 0.0)).len, 0.0));
    }

    #[test]
    fn angle_counter_clockwise_and_clockwise() {
        let c = pos2(0.0, 0.0);
        let a = angle(c, pos2(1.0, 0.0), pos2(0.0, -1.0)).unwrap();
        assert!(close(a.ccw_deg, 90.0) && close(a.cw_deg, 270.0), "{a:?}");
        let a = angle(c, pos2(0.0, -1.0), pos2(1.0, 0.0)).unwrap();
        assert!(close(a.ccw_deg, 270.0) && close(a.cw_deg, 90.0), "{a:?}");
    }

    #[test]
    fn angle_beyond_180() {
        let c = pos2(0.0, 0.0);
        let a = angle(c, pos2(1.0, 0.0), pos2(-1.0, -1.0)).unwrap();
        assert!(close(a.ccw_deg, 135.0), "{a:?}");
        let a = angle(c, pos2(-1.0, -1.0), pos2(1.0, 0.0)).unwrap();
        assert!(close(a.ccw_deg, 225.0) && close(a.cw_deg, 135.0), "{a:?}");
    }

    #[test]
    fn angle_through_zero_degrees() {
        let c = pos2(0.0, 0.0);
        let t = 10f32.to_radians();
        let s = pos2(350f32.to_radians().cos(), -350f32.to_radians().sin());
        let e = pos2(t.cos(), -t.sin());
        let a = angle(c, s, e).unwrap();
        assert!(close(a.ccw_deg, 20.0) && close(a.cw_deg, 340.0), "{a:?}");
        assert!(close(angle(c, e, s).unwrap().ccw_deg, 340.0));
    }

    #[test]
    fn chord_formula() {
        // 2 r sin(θ/2): a 90 degree arc of radius 2 has chord 2 * 2 * sin 45 = 2 sqrt 2.
        assert!((chord_len(2.0, 90.0) - 2.0 * 2f32.sqrt()).abs() < 1e-4);
        // A half circle: the chord is the diameter.
        assert!((chord_len(1.5, 180.0) - 3.0).abs() < 1e-4);
        // A full turn has no chord; a reflex 270 sweep uses sin 135.
        assert!(chord_len(4.0, 360.0).abs() < 1e-3);
        assert!((chord_len(2.0, 270.0) - 4.0 * 135f32.to_radians().sin()).abs() < 1e-4);
        let a = angle(pos2(0.0, 0.0), pos2(2.0, 0.0), pos2(0.0, -2.0)).unwrap();
        assert!(close(a.chord, 2.0 * 2f32.sqrt()), "{a:?}");
    }

    #[test]
    fn arc_length_and_radii_rows() {
        assert!((arc_len(2.0, 90.0) - std::f32::consts::PI).abs() < 1e-4);
        let mut m = MeasureState::default();
        m.click(ANGLE_POINTS, pos2(0.0, 0.0));
        m.click(ANGLE_POINTS, pos2(2.0, 0.0));
        let rows = hud_rows(PcbTool::MeasureAngle, &m, Some(pos2(0.0, -2.0)), &mm);
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, ["Angle", "CW", "Radius", "Chord", "Arc"]);
        let rows = hud_rows(PcbTool::MeasureAngle, &m, Some(pos2(0.0, -4.0)), &mm);
        assert_eq!(rows.last().unwrap().0, "R end");
        assert_eq!(rows.last().unwrap().1, mm(4.0));
    }

    #[test]
    fn click_starts_a_new_measurement_after_the_last_point() {
        let mut m = MeasureState::default();
        m.click(DIST_POINTS, pos2(1.0, 1.0));
        m.click(DIST_POINTS, pos2(2.0, 1.0));
        assert_eq!(m.pts.len(), 2);
        m.click(DIST_POINTS, pos2(5.0, 5.0));
        assert_eq!(m.pts, vec![pos2(5.0, 5.0)]);
    }

    #[test]
    fn hud_rows_follow_the_points() {
        let mut m = MeasureState::default();
        m.click(DIST_POINTS, pos2(0.0, 0.0));
        let rows = hud_rows(PcbTool::Measure, &m, Some(pos2(3.0, 4.0)), &mm);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1, mm(5.0));
        assert_eq!(rows[1].1, mm(3.0));
        assert_eq!(rows[2].1, mm(4.0));
        assert!(hud_rows(PcbTool::Measure, &MeasureState::default(), Some(pos2(3.0, 4.0)), &mm).is_empty());
        let mut a = MeasureState::default();
        a.click(ANGLE_POINTS, pos2(0.0, 0.0));
        a.click(ANGLE_POINTS, pos2(1.0, 0.0));
        let rows = hud_rows(PcbTool::MeasureAngle, &a, Some(pos2(0.0, -2.0)), &mm);
        assert_eq!(rows[0], ("Angle", "90.00°".to_string()));
        assert_eq!(rows[1], ("CW", "270.00°".to_string()));
    }
}
