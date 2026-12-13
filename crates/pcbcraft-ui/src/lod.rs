//! Fast drawing while zooming and panning.
//!
//! egui rasterizes every glyph again for every new font size. Text drawn at `size * zoom` asks for a
//! new size on every zoom step, so a deep zoom filled the font atlas with huge glyphs and every frame
//! waited for them. Here text is laid out at a few cached sizes (buckets) and its mesh is scaled to
//! the exact size, so the atlas only ever holds the bucket sizes.
//!
//! - While the view moves (`Motion::update` says so) the buckets are coarse (2 per octave, at most
//!   `MOVING_MAX_PX`): nothing new is rasterized during a zoom.
//! - At rest the buckets are fine (12 per octave, at most `REST_MAX_PX`) and the editor repaints once
//!   more after `SETTLE` so the sharper text appears when the zoom or pan stops.
//! - Text whose box lies outside the painter's clip rect is not drawn at all (`text` returns early).
//!
//! The moving flag is per thread (the UI thread draws everything) and is set by each editor at the
//! start of its frame with `set_moving`.

use crate::util::overbar;
use eframe::egui::emath::Rot2;
use eframe::egui::text::LayoutJob;
use eframe::egui::{Align, Align2, Color32, Context, FontId, Galley, Mesh, Painter, Pos2, Rect, Shape, TextureId, Vec2};
use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

/// Largest glyph size rasterized while the view moves; bigger text is a scaled mesh.
pub const MOVING_MAX_PX: f32 = 32.0;
/// Largest glyph size rasterized at rest.
pub const REST_MAX_PX: f32 = 96.0;
/// How long after the last zoom/pan step the view counts as moving.
pub const SETTLE: Duration = Duration::from_millis(180);

thread_local! {
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

/// Says whether the view being drawn is moving (zoom or pan in progress).
pub fn set_moving(moving: bool) {
    MOVING.with(|m| m.set(moving));
}

/// True while the view being drawn is moving (see `set_moving`).
pub fn moving() -> bool {
    MOVING.with(|m| m.get())
}

/// Tracks the zoom and pan of one view to tell when it moves. Keep one per editor state.
#[derive(Clone, Debug, Default)]
pub struct Motion {
    last: Option<(f32, Vec2)>,
    /// `ctx.input(|i| i.time)` of the last change.
    changed_at: f64,
}

impl Motion {
    /// Call once per frame with the view's zoom and offset. Returns true while the view moves, sets
    /// the thread's moving flag, and asks for one repaint after it settles (to redraw sharp).
    pub fn update(&mut self, ctx: &Context, zoom: f32, offset: Vec2) -> bool {
        let now = ctx.input(|i| i.time);
        if self.last != Some((zoom, offset)) {
            if self.last.is_some() {
                self.changed_at = now;
            }
            self.last = Some((zoom, offset));
        }
        let moving = now - self.changed_at < SETTLE.as_secs_f64();
        if moving {
            ctx.request_repaint_after(SETTLE);
        }
        set_moving(moving);
        moving
    }
}

/// The size text of `px` pixels is rasterized at: a bucket of the current quality, never above the
/// quality's maximum.
pub fn raster_px(px: f32) -> f32 {
    let (per_octave, max) = if moving() { (2.0, MOVING_MAX_PX) } else { (12.0, REST_MAX_PX) };
    let px = px.max(1.0);
    let b = (px.log2() * per_octave).round() / per_octave;
    2f32.powf(b).clamp(1.0, max)
}

/// Lays out `text` for drawing at `font.size` pixels: the galley is laid out at `raster_px` and must
/// be painted with `paint_scaled` and the returned scale. `wrap` is the wrap width at the final size
/// (`f32::INFINITY` for none).
pub fn layout(p: &Painter, text: &str, font: &FontId, color: Color32, wrap: f32) -> (Arc<Galley>, f32) {
    let base = raster_px(font.size);
    let scale = font.size / base;
    let g = p.layout(text.to_owned(), FontId::new(base, font.family.clone()), color, wrap / scale);
    (g, scale)
}

/// Like `layout`, with the lines of a wrapped text aligned to `halign` inside the wrap width.
pub fn layout_aligned(p: &Painter, text: &str, font: &FontId, color: Color32, wrap: f32, halign: Align) -> (Arc<Galley>, f32) {
    let base = raster_px(font.size);
    let scale = font.size / base;
    let mut job = LayoutJob::simple(text.to_owned(), FontId::new(base, font.family.clone()), color, wrap / scale);
    job.halign = halign;
    (p.layout_job(job), scale)
}

/// `layout` for document text (schematic and board texts, pin names): the overbar notation of
/// `crate::util::overbar` is shown as bars over the marked characters, baked into the galley's mesh, so
/// every paint function draws them with the text (scale, turn, slant, colour).
pub fn layout_ob(p: &Painter, text: &str, font: &FontId, color: Color32, wrap: f32) -> (Arc<Galley>, f32) {
    if !overbar::has_marks(text) {
        return layout(p, text, font, color, wrap);
    }
    let (shown, marks) = overbar::split(text);
    let base = raster_px(font.size);
    let scale = font.size / base;
    let g = p.layout(shown.clone(), FontId::new(base, font.family.clone()), color, wrap / scale);
    (bake_overbars(g, &shown, &marks, base), scale)
}

/// `layout_aligned` for document text (see `layout_ob`).
pub fn layout_aligned_ob(p: &Painter, text: &str, font: &FontId, color: Color32, wrap: f32, halign: Align) -> (Arc<Galley>, f32) {
    if !overbar::has_marks(text) {
        return layout_aligned(p, text, font, color, wrap, halign);
    }
    let (shown, marks) = overbar::split(text);
    let base = raster_px(font.size);
    let scale = font.size / base;
    let mut job = LayoutJob::simple(shown.clone(), FontId::new(base, font.family.clone()), color, wrap / scale);
    job.halign = halign;
    (bake_overbars(p.layout_job(job), &shown, &marks, base), scale)
}

/// Adds the overbars of `marks` (one per character of `shown`) to the mesh of the rows of `g`. `base` is
/// the size the galley is laid out at. The bars are plain quads in galley units, in the colour of their
/// character, appended after the glyphs.
fn bake_overbars(g: Arc<Galley>, shown: &str, marks: &[bool], base: f32) -> Arc<Galley> {
    if !marks.iter().any(|&m| m) {
        return g;
    }
    // Glyphs are one per character, except the newlines that end rows.
    let flags: Vec<bool> = shown.chars().zip(marks).filter(|(c, _)| *c != '\n').map(|(_, &m)| m).collect();
    let mut galley: Galley = (*g).clone();
    let mut k = 0;
    let (mut nv, mut ni) = (0, 0);
    let mut bounds = galley.mesh_bounds;
    let job = galley.job.clone();
    for row in galley.rows.iter_mut() {
        // Runs of marked glyphs on this row: x from, x to, baseline and colour of the run.
        let mut bars: Vec<(Rect, Color32)> = Vec::new();
        let mut run: Option<(f32, f32, f32, Color32)> = None;
        for glyph in &row.glyphs {
            let marked = flags.get(k).copied().unwrap_or(false);
            k += 1;
            let x1 = glyph.pos.x + glyph.advance_width;
            match run {
                Some((x0, _, b, c)) if marked && (glyph.pos.y - b).abs() < 1e-3 => run = Some((x0, x1, b, c)),
                _ => {
                    if let Some(r) = run.take() {
                        bars.push(bar_quad(r, base));
                    }
                    if marked {
                        let c = job.sections.get(glyph.section_index as usize).map_or(Color32::WHITE, |s| s.format.color);
                        run = Some((glyph.pos.x, x1, glyph.pos.y, c));
                    }
                }
            }
        }
        if let Some(r) = run.take() {
            bars.push(bar_quad(r, base));
        }
        if bars.is_empty() {
            continue;
        }
        let mut extra = Mesh::default();
        for (r, c) in &bars {
            extra.add_colored_rect(*r, *c);
        }
        row.visuals.mesh_bounds = row.visuals.mesh_bounds.union(extra.calc_bounds());
        nv += extra.vertices.len();
        ni += extra.indices.len();
        bounds = bounds.union(extra.calc_bounds());
        row.visuals.mesh.append(extra);
    }
    galley.num_vertices += nv;
    galley.num_indices += ni;
    galley.mesh_bounds = bounds;
    Arc::new(galley)
}

/// One overbar: the run of glyphs from `x0` to `x1` on the baseline `baseline`, in `colour`.
fn bar_quad((x0, x1, baseline, colour): (f32, f32, f32, Color32), base: f32) -> (Rect, Color32) {
    let (top, bottom) = overbar::bar_band(baseline, base);
    (Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, bottom)), colour)
}

/// The on-screen box of `galley` painted at `top_left` with `scale`.
pub fn scaled_rect(top_left: Pos2, galley: &Galley, scale: f32) -> Rect {
    Rect::from_min_size(top_left, galley.size() * scale)
}

/// Paints a galley from `layout` with its top-left corner at `top_left`, scaled by `scale`.
pub fn paint_scaled(p: &Painter, top_left: Pos2, galley: &Arc<Galley>, scale: f32) {
    paint_turned(p, top_left, galley, scale, 0.0);
}

/// Like `paint_scaled`, turned by `angle` (radians) around `top_left`, as `TextShape::angle` does.
pub fn paint_turned(p: &Painter, top_left: Pos2, galley: &Arc<Galley>, scale: f32, angle: f32) {
    paint_skewed(p, top_left, galley, scale, angle, 0.0);
}

/// Like `paint_turned`, and leaning: each glyph point moves right by `skew` times its distance above
/// the middle of the text (`skew` 0.2 is the usual italic slant). The fonts have no italic face, so the
/// slant is put on the glyph meshes.
pub fn paint_skewed(p: &Painter, top_left: Pos2, galley: &Arc<Galley>, scale: f32, angle: f32, skew: f32) {
    let rot = Rot2::from_angle(angle);
    let outer = if angle == 0.0 {
        scaled_rect(top_left, galley, scale)
    } else {
        let size = galley.size() * scale;
        Rect::from_points(&[Vec2::ZERO, Vec2::new(size.x, 0.0), size, Vec2::new(0.0, size.y)].map(|c| top_left + rot * c))
    };
    if !p.clip_rect().intersects(outer) {
        return;
    }
    if angle == 0.0 && skew == 0.0 && (scale - 1.0).abs() < 1e-3 {
        p.galley(top_left, galley.clone(), Color32::PLACEHOLDER);
        return;
    }
    // Galley uvs are in texels of the font atlas; a mesh wants them normalized.
    let [tw, th] = p.ctx().fonts(|f| f.font_image_size());
    let norm = Vec2::new(1.0 / tw as f32, 1.0 / th as f32);
    let mid = galley.size().y * scale / 2.0;
    let mut mesh = Mesh::with_texture(TextureId::default());
    for row in &galley.rows {
        let m = &row.visuals.mesh;
        if m.is_empty() {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend(m.vertices.iter().map(|v| {
            let mut v = *v;
            let mut local = v.pos.to_vec2() * scale;
            local.x += skew * (mid - local.y);
            v.pos = top_left + rot * local;
            v.uv = Pos2::new(v.uv.x * norm.x, v.uv.y * norm.y);
            v
        }));
        mesh.indices.extend(m.indices.iter().map(|i| base + i));
    }
    if !mesh.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

/// Like `paint_turned`, with the glyphs leaning (italic): each point moves right by `skew` times its height
/// above the bottom of the galley, so the top leans over the baseline. Always drawn as a mesh.
pub fn paint_slanted(p: &Painter, top_left: Pos2, galley: &Arc<Galley>, scale: f32, angle: f32, skew: f32) {
    let rot = Rot2::from_angle(angle);
    let h = galley.size().y;
    let [tw, th] = p.ctx().fonts(|f| f.font_image_size());
    let norm = Vec2::new(1.0 / tw as f32, 1.0 / th as f32);
    let mut mesh = Mesh::with_texture(TextureId::default());
    for row in &galley.rows {
        let m = &row.visuals.mesh;
        if m.is_empty() {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend(m.vertices.iter().map(|v| {
            let mut v = *v;
            let local = Vec2::new(v.pos.x + skew * (h - v.pos.y), v.pos.y);
            v.pos = top_left + rot * (local * scale);
            v.uv = Pos2::new(v.uv.x * norm.x, v.uv.y * norm.y);
            v
        }));
        mesh.indices.extend(m.indices.iter().map(|i| base + i));
    }
    if !mesh.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

/// Drop-in for `Painter::text` for text that scales with the zoom: same anchor rules, cached sizes,
/// nothing drawn outside the clip rect. Returns the text's box.
pub fn text(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    text_skewed(p, pos, anchor, text, font, color, 0.0)
}

/// `text` with the glyphs leaning by `skew` (see `paint_skewed`); 0 is `text`.
pub fn text_skewed(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, skew: f32) -> Rect {
    let (g, scale) = layout(p, text, &font, color, f32::INFINITY);
    let rect = anchor.anchor_size(pos, g.size() * scale);
    paint_skewed(p, rect.min, &g, scale, 0.0, skew);
    rect
}

/// `text` for document text, with the overbar notation shown as bars (see `layout_ob`).
pub fn text_ob(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    text_skewed_ob(p, pos, anchor, text, font, color, 0.0)
}

/// `text_skewed` for document text, with the overbar notation shown as bars (see `layout_ob`).
pub fn text_skewed_ob(p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32, skew: f32) -> Rect {
    let (g, scale) = layout_ob(p, text, &font, color, f32::INFINITY);
    let rect = anchor.anchor_size(pos, g.size() * scale);
    paint_skewed(p, rect.min, &g, scale, 0.0, skew);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The galley of `text` (display text, as `layout_ob` lays it out) with its overbars baked.
    fn baked(ctx: &Context, raw: &str, size: f32) -> (Arc<Galley>, Arc<Galley>, String) {
        let (shown, marks) = overbar::split(raw);
        let job = LayoutJob::simple(shown.clone(), FontId::proportional(size).clone(), Color32::WHITE, f32::INFINITY);
        let plain = ctx.fonts(|f| f.layout_job(job.clone()));
        let g = bake_overbars(plain.clone(), &shown, &marks, size);
        (plain, g, shown)
    }

    #[test]
    fn overbars_are_baked_into_the_galley_above_the_capitals() {
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            // "DTR" with a bar over each letter: one run, so one quad (4 vertices, 6 indices) added.
            let (plain, g, shown) = baked(ctx, "D\\T\\R\\", 12.0);
            assert_eq!(shown, "DTR");
            let (pv, pi) = (plain.rows[0].visuals.mesh.vertices.len(), plain.rows[0].visuals.mesh.indices.len());
            assert_eq!(g.rows[0].visuals.mesh.vertices.len(), pv + 4);
            assert_eq!(g.rows[0].visuals.mesh.indices.len(), pi + 6);
            // The bar sits above the capitals: its vertices are higher (smaller y) than the baseline minus
            // 0.7 em, and it spans the three glyphs.
            let base = plain.rows[0].glyphs[0].pos.y;
            let bar = &g.rows[0].visuals.mesh.vertices[pv..];
            assert!(bar.iter().all(|v| v.pos.y < base - 0.7 * 12.0), "bar above the capitals");
            let right = plain.rows[0].glyphs[2].pos.x + plain.rows[0].glyphs[2].advance_width;
            assert!(bar.iter().any(|v| (v.pos.x - right).abs() < 0.01), "bar reaches the last glyph");
            // Nothing else changes: the glyph vertices come first, untouched.
            assert_eq!(g.rows[0].visuals.mesh.vertices[..pv], plain.rows[0].visuals.mesh.vertices[..]);
        });
    }

    #[test]
    fn a_single_barred_letter_gets_its_own_bar_and_plain_text_is_untouched() {
        let ctx = Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            // "EN\": a bar over the N only, so the bar starts where the N starts.
            let (plain, g, _) = baked(ctx, "EN\\", 12.0);
            let pv = plain.rows[0].visuals.mesh.vertices.len();
            let n = &plain.rows[0].glyphs[1];
            let bar = &g.rows[0].visuals.mesh.vertices[pv..];
            assert_eq!(bar.len(), 4);
            assert!(bar.iter().any(|v| (v.pos.x - n.pos.x).abs() < 0.01));
            assert!(bar.iter().all(|v| v.pos.x >= n.pos.x - 0.01));
            // Plain text (no markers) is the same galley: nothing is baked.
            let plain_only = ctx.fonts(|f| f.layout_job(LayoutJob::simple("EN".into(), FontId::proportional(12.0), Color32::WHITE, f32::INFINITY)));
            let same = bake_overbars(plain_only.clone(), "EN", &[false, false], 12.0);
            assert!(Arc::ptr_eq(&same, &plain_only));
        });
    }

    #[test]
    fn buckets_are_few_while_moving_and_capped() {
        set_moving(true);
        let sizes: std::collections::BTreeSet<u32> = (10..4000).map(|i| raster_px(i as f32 * 0.25).to_bits()).collect();
        assert!(sizes.len() <= 12, "{} sizes while moving", sizes.len());
        assert!(raster_px(500.0) <= MOVING_MAX_PX);
        set_moving(false);
        assert!(raster_px(500.0) <= REST_MAX_PX);
        let r = raster_px(20.0);
        assert!((r - 20.0).abs() / 20.0 < 0.03, "{r}");
    }
}
