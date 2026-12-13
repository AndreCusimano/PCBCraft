//! The editor side of `sheet_geom/flag.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::View;
pub(crate) use crate::sheet_geom::flag::*;
use eframe::egui::{pos2, Color32, Painter, Shape, Stroke};

/// Paints a flag on the canvas: its outline points `pts` in sheet units, filled with `fill`, red outline.
pub fn paint(pt: &Painter, v: &View, pts: &[[f32; 2]], fill: [u8; 3]) {
    let screen = pts.iter().map(|&[x, y]| v.to_screen(pos2(x, y))).collect();
    let red = Color32::from_rgb(RED[0], RED[1], RED[2]);
    pt.add(Shape::convex_polygon(
        screen,
        Color32::from_rgb(fill[0], fill[1], fill[2]),
        Stroke::new(v.zoom.clamp(0.8, 1.5), red),
    ));
}
