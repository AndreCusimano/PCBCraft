//! Checks a board against its own CAM writers. Each comparable layer is written with
//! `output::gerber`, read back with `interop::gerber_read`, and its shape is compared with the model's
//! `geom2d::layer_shape` (the XOR area, and the regions where the two differ). Drill files are written
//! with `output::excellon`, read back, and matched hole by hole against `excellon::holes`. Also the CAM
//! render: Gerber and drill files drawn to a PNG for visual checks.
//!
//! Frames: the model is compared in the Gerber file frame (origin bottom-left, y up), so the reference
//! shape is flipped in y. Spots in a report are in that frame too, in mm.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::board::planes;
use crate::interop::gerber_read::{self, DrillHit, V};
use crate::model::{Layer, Pcb};
use crate::output::excellon;
use crate::output::gerber::{self, GerberOptions};
use crate::units::Nm;
use std::path::{Path, PathBuf};

/// A layer passes when its residual XOR area (after the sliver filter) is at most `LAYER_ABS_MM2`
/// (mm2) plus `LAYER_REL` of the reference area. Before those fixes a 0.3 mm arc end (a half disc,
/// 0.035 mm2) and the square corners of rectangular mask openings (0.0066 mm2 on the demo) failed it.
pub const LAYER_ABS_MM2: f64 = 0.001;
pub const LAYER_REL: f64 = 0.0;
/// Differences thinner than this (nm) are tessellation: the model's circles are within 5 um of the
/// true curve, the read-back ones within 1 um, so the two can differ by up to ~6 um along a curve.
const SLIVER_NM: f64 = 10_000.0;
/// Hole positions and diameters may differ by this much (nm): the Excellon writer rounds to 1 um.
pub const HOLE_TOL_NM: i64 = 1_000;
/// The prefix the comparison writes its files with (they never reach the disk).
const PREFIX: &str = "cam";
/// Most differing regions reported per layer.
const SPOTS_MAX: usize = 12;
/// Most unmatched holes listed per side.
const LIST_MAX: usize = 50;

/// One region where the model and the file differ, in mm (file frame).
#[derive(Clone, Debug)]
pub struct Spot {
    pub min_mm: [f64; 2],
    pub max_mm: [f64; 2],
    pub area_mm2: f64,
    /// True when the file has it and the model does not; false when the model has it and the file does not.
    pub only_in_file: bool,
}

/// The comparison of one Gerber layer.
#[derive(Clone, Debug)]
pub struct LayerDiff {
    pub layer: String,
    pub file: String,
    pub reference_mm2: f64,
    pub read_mm2: f64,
    pub xor_mm2: f64,
    pub ok: bool,
    pub spots: Vec<Spot>,
    pub error: Option<String>,
}

/// The comparison of all drill holes.
#[derive(Clone, Debug, Default)]
pub struct DrillDiff {
    pub board_holes: usize,
    pub read_holes: usize,
    pub matched: usize,
    /// Board holes with no matching hole in the files (file frame, mm).
    pub missing: Vec<String>,
    /// File holes with no board hole.
    pub extra: Vec<String>,
    pub ok: bool,
}

/// The whole report for a board.
#[derive(Clone, Debug, Default)]
pub struct CamReport {
    pub layers: Vec<LayerDiff>,
    pub drills: DrillDiff,
    /// What is not compared, and why.
    pub notes: Vec<String>,
    pub ok: bool,
}

/// Layers with a model shape to compare: copper (planes included), solder mask and paste.
pub fn comparable_layers(pcb: &Pcb) -> Vec<Layer> {
    let mut v = pcb.stackup.copper_layers();
    v.extend([Layer::TopSolder, Layer::BottomSolder, Layer::TopPaste, Layer::BottomPaste]);
    v
}

/// The model's copper of a layer: the layer's objects plus the filled pours on it (`layer_shape`
/// includes the pours). A plane is compared through `reference_shape`.
pub fn copper_reference(pcb: &Pcb, layer: Layer) -> Shape {
    reference_shape(pcb, layer)
}

/// The model's shape of a layer in the board frame. A negative plane is the board with its negative
/// cut out, the islands of the negative put back (what the Gerber writer paints).
pub fn reference_shape(pcb: &Pcb, layer: Layer) -> Shape {
    if !planes::is_plane(pcb, layer) {
        return geom2d::layer_shape(pcb, layer);
    }
    let neg = planes::plane_negative(pcb, layer);
    let outers: Shape = neg
        .iter()
        .map(|p| Polygon {
            outer: p.outer.clone(),
            holes: vec![],
        })
        .collect();
    let islands: Shape = neg
        .iter()
        .flat_map(|p| {
            p.holes.iter().map(|h| Polygon {
                outer: h.clone(),
                holes: vec![],
            })
        })
        .collect();
    let base = geom2d::difference(&geom2d::board_shape(pcb), &outers);
    geom2d::union(&base, &islands)
}

/// Mirrors a shape in y about `h` (board frame to Gerber file frame).
fn flip(s: &Shape, h: i64) -> Shape {
    let f = |r: &Vec<crate::units::Pt>| r.iter().map(|q| [q[0], Nm(h - q[1].0)]).collect::<Vec<_>>();
    s.iter()
        .map(|p| Polygon {
            outer: f(&p.outer),
            holes: p.holes.iter().map(f).collect(),
        })
        .collect()
}

fn mm(nm: f64) -> f64 {
    nm / 1_000_000.0
}

/// Up to `SPOTS_MAX` largest polygons of `s` as spots.
fn spots_of(s: &Shape, only_in_file: bool) -> Vec<Spot> {
    let mut out: Vec<Spot> = s
        .iter()
        .filter_map(|p| {
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for q in &p.outer {
                lo = [lo[0].min(q[0].0 as f64), lo[1].min(q[1].0 as f64)];
                hi = [hi[0].max(q[0].0 as f64), hi[1].max(q[1].0 as f64)];
            }
            let area = geom2d::area_mm2(&vec![p.clone()]);
            (area > 0.0).then(|| Spot {
                min_mm: [mm(lo[0]), mm(lo[1])],
                max_mm: [mm(hi[0]), mm(hi[1])],
                area_mm2: area,
                only_in_file,
            })
        })
        .collect();
    out.sort_by(|a, b| b.area_mm2.total_cmp(&a.area_mm2));
    out.truncate(SPOTS_MAX);
    out
}

fn failed_layer(layer: Layer, file: String, msg: String) -> LayerDiff {
    LayerDiff {
        layer: layer.name(),
        file,
        reference_mm2: 0.0,
        read_mm2: 0.0,
        xor_mm2: 0.0,
        ok: false,
        spots: vec![],
        error: Some(msg),
    }
}

/// Writes one layer with the Gerber writer, reads it back and compares it with the model.
pub fn compare_layer(pcb: &Pcb, layer: Layer) -> LayerDiff {
    let file = gerber::file_name(PREFIX, Some(layer));
    let bytes = match gerber::write(
        pcb,
        &GerberOptions {
            prefix: PREFIX.into(),
            layers: vec![layer],
            ..Default::default()
        },
    ) {
        Ok(files) => match files.into_iter().find(|f| f.name == file) {
            Some(f) => f.bytes,
            None => return failed_layer(layer, file.clone(), "the writer did not produce the file".into()),
        },
        Err(e) => return failed_layer(layer, file, e),
    };
    let read = gerber_read::read_gerber(&String::from_utf8_lossy(&bytes)).value.shape;
    let h = pcb.board_max().1 .0;
    let reference = flip(&copper_reference(pcb, layer), h);
    // Only what is more than a sliver away from the other side counts.
    let only_ref = geom2d::difference(&reference, &geom2d::offset(&read, Nm(SLIVER_NM as i64)));
    let only_read = geom2d::difference(&read, &geom2d::offset(&reference, Nm(SLIVER_NM as i64)));
    let xor = geom2d::area_mm2(&only_ref) + geom2d::area_mm2(&only_read);
    let reference_mm2 = geom2d::area_mm2(&reference);
    let mut spots = spots_of(&only_ref, false);
    spots.extend(spots_of(&only_read, true));
    spots.sort_by(|a, b| b.area_mm2.total_cmp(&a.area_mm2));
    spots.truncate(SPOTS_MAX);
    LayerDiff {
        layer: layer.name(),
        file,
        reference_mm2,
        read_mm2: geom2d::area_mm2(&read),
        xor_mm2: xor,
        ok: xor <= LAYER_ABS_MM2 + LAYER_REL * reference_mm2,
        spots,
        error: None,
    }
}

fn close(a: i64, b: i64) -> bool {
    (a - b).abs() <= HOLE_TOL_NM
}

fn end_close(a: Option<(i64, i64)>, b: Option<(i64, i64)>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(p), Some(q)) => close(p.0, q.0) && close(p.1, q.1),
        _ => false,
    }
}

fn hole_text(x: i64, y: i64, dia: i64) -> String {
    format!("({:.3}, {:.3}) mm, {:.3} mm", mm(x as f64), mm(y as f64), mm(dia as f64))
}

/// Writes the drill files, reads them back and matches every board hole to a file hole.
pub fn compare_drills(pcb: &Pcb) -> DrillDiff {
    let files = match excellon::write(pcb, PREFIX) {
        Ok(f) => f,
        Err(e) => {
            return DrillDiff {
                missing: vec![e],
                ..DrillDiff::default()
            }
        }
    };
    let mut read: Vec<DrillHit> = Vec::new();
    for f in &files {
        read.extend(gerber_read::read_excellon(&String::from_utf8_lossy(&f.bytes)).value.holes);
    }
    read.sort_by_key(|h| h.x);
    let board = excellon::holes(pcb);
    let mut used = vec![false; read.len()];
    let mut matched = 0;
    let mut missing = Vec::new();
    for b in &board {
        let lo = read.partition_point(|h| h.x < b.x - HOLE_TOL_NM);
        let mut found = false;
        for k in lo..read.len() {
            let h = &read[k];
            if h.x > b.x + HOLE_TOL_NM {
                break;
            }
            if used[k] || !close(h.y, b.y) || !close(h.dia, b.dia) || !end_close(h.end, b.end) {
                continue;
            }
            used[k] = true;
            found = true;
            break;
        }
        if found {
            matched += 1;
        } else if missing.len() < LIST_MAX {
            missing.push(hole_text(b.x, b.y, b.dia));
        }
    }
    let mut extra = Vec::new();
    for (h, u) in read.iter().zip(&used) {
        if !u && extra.len() < LIST_MAX {
            extra.push(hole_text(h.x, h.y, h.dia));
        }
    }
    let missing_n = board.len() - matched;
    let extra_n = used.iter().filter(|u| !**u).count();
    DrillDiff {
        board_holes: board.len(),
        read_holes: read.len(),
        matched,
        missing,
        extra,
        ok: missing_n == 0 && extra_n == 0,
    }
}

/// The whole comparison of a board.
pub fn compare_board(pcb: &Pcb) -> CamReport {
    let layers: Vec<LayerDiff> = comparable_layers(pcb).into_iter().map(|l| compare_layer(pcb, l)).collect();
    let drills = compare_drills(pcb);
    let ok = layers.iter().all(|l| l.ok && l.error.is_none()) && drills.ok;
    CamReport {
        layers,
        drills,
        notes: vec![
            "Outline (profile) not compared: the file draws it as a stroked line.".into(),
            "Silkscreen and overlay not compared: the file writes text with a stroke font, the model uses boxes.".into(),
            "Mechanical layers not compared: they are not copper, mask or paste.".into(),
        ],
        ok,
    }
}

// ---------------------------------------------------------------- render

/// One file to draw: a Gerber or a drill file (recognised by its text), and the colour of a Gerber
/// layer (RGBA, the alpha is the opacity). Drill holes are cut out with the background colour.
#[derive(Clone, Debug)]
pub struct RenderFile {
    pub path: PathBuf,
    pub colour: [u8; 4],
}

const BACKGROUND: [u8; 4] = [18, 20, 24, 255];

/// Every edge of a shape as (x0, y0, x1, y1) in nm.
fn edges(s: &Shape) -> Vec<(f64, f64, f64, f64)> {
    let mut out = Vec::new();
    for p in s {
        for ring in std::iter::once(&p.outer).chain(p.holes.iter()) {
            let n = ring.len();
            for k in 0..n {
                let (a, b) = (ring[k], ring[(k + 1) % n]);
                out.push((a[0].0 as f64, a[1].0 as f64, b[0].0 as f64, b[1].0 as f64));
            }
        }
    }
    out
}

/// Scanline fill with the nonzero rule: the pixels of a `w` x `h` grid covered by `edges`, where
/// pixel (col, row) has its centre at x = minx + (col + 0.5) / ppn and y = maxy - (row + 0.5) / ppn.
fn raster(edges: &[(f64, f64, f64, f64)], minx: f64, maxy: f64, w: usize, h: usize, ppn: f64) -> Vec<bool> {
    let mut mask = vec![false; w * h];
    let mut xs: Vec<(f64, i32)> = Vec::new();
    for row in 0..h {
        let yc = maxy - (row as f64 + 0.5) / ppn;
        xs.clear();
        for &(x0, y0, x1, y1) in edges {
            if (y0 <= yc) != (y1 <= yc) {
                let x = x0 + (yc - y0) * (x1 - x0) / (y1 - y0);
                xs.push((x, if y1 > y0 { 1 } else { -1 }));
            }
        }
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        for k in 0..xs.len().saturating_sub(1) {
            winding += xs[k].1;
            if winding != 0 {
                let a = ((xs[k].0 - minx) * ppn - 0.5).ceil().max(0.0) as usize;
                let b = (((xs[k + 1].0 - minx) * ppn - 0.5).ceil().max(0.0) as usize).min(w);
                for col in a..b {
                    mask[row * w + col] = true;
                }
            }
        }
    }
    mask
}

/// Gerber layers and drill holes read from files, as shapes in the file frame.
enum Drawn {
    Layer(Shape, [u8; 4]),
    Holes(Shape),
}

fn circle_shape(x: i64, y: i64, dia: i64) -> Shape {
    let r = dia as f64 / 2.0;
    let ring: Vec<V> = (0..24)
        .map(|k| {
            let a = k as f64 * std::f64::consts::TAU / 24.0;
            [x as f64 + r * a.cos(), y as f64 + r * a.sin()]
        })
        .collect();
    vec![Polygon {
        outer: ring.iter().map(|p| [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]).collect(),
        holes: vec![],
    }]
}

/// Draws Gerber and drill files to a PNG `width` pixels wide. Layers are painted in the order given,
/// holes last. Errors when the files cannot be read or contain nothing to draw.
pub fn render_png(files: &[RenderFile], width: u32) -> Result<Vec<u8>, String> {
    let mut drawn = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f.path).map_err(|e| format!("{}: {e}", f.path.display()))?;
        let ext = f.path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext == "drl" || ext == "xln" || text.trim_start().starts_with("M48") {
            let read = gerber_read::read_excellon(&text).value;
            let mut holes: Shape = Vec::new();
            for h in &read.holes {
                holes.extend(circle_shape(h.x, h.y, h.dia));
            }
            drawn.push(Drawn::Holes(holes));
        } else {
            let read = gerber_read::read_gerber(&text).value;
            drawn.push(Drawn::Layer(read.shape, f.colour));
        }
    }
    // Bounds over everything drawn.
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for d in &drawn {
        let s = match d {
            Drawn::Layer(s, _) | Drawn::Holes(s) => s,
        };
        for p in s {
            for q in &p.outer {
                lo = [lo[0].min(q[0].0 as f64), lo[1].min(q[1].0 as f64)];
                hi = [hi[0].max(q[0].0 as f64), hi[1].max(q[1].0 as f64)];
            }
        }
    }
    if lo[0] > hi[0] {
        return Err("nothing to draw: the files have no geometry".into());
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0);
    let margin = span * 0.02;
    let (minx, maxy) = (lo[0] - margin, hi[1] + margin);
    let total = span + 2.0 * margin;
    let w = width.clamp(64, 8192) as usize;
    let ppn = w as f64 / total;
    let h = ((hi[1] - lo[1] + 2.0 * margin) * ppn).ceil().max(1.0) as usize;
    let mut buf: Vec<u8> = BACKGROUND.iter().copied().cycle().take(w * h * 4).collect();
    let blend = |buf: &mut [u8], mask: &[bool], colour: [u8; 4]| {
        let a = colour[3] as f32 / 255.0;
        for (i, on) in mask.iter().enumerate() {
            if *on {
                for c in 0..3 {
                    let v = buf[i * 4 + c] as f32 * (1.0 - a) + colour[c] as f32 * a;
                    buf[i * 4 + c] = v.round() as u8;
                }
            }
        }
    };
    let mut holes_mask: Option<Vec<bool>> = None;
    for d in &drawn {
        match d {
            Drawn::Layer(s, colour) => {
                let mask = raster(&edges(s), minx, maxy, w, h, ppn);
                blend(&mut buf, &mask, *colour);
            }
            Drawn::Holes(s) => {
                let mask = raster(&edges(s), minx, maxy, w, h, ppn);
                holes_mask = Some(match holes_mask.take() {
                    None => mask,
                    Some(prev) => prev.iter().zip(&mask).map(|(a, b)| *a || *b).collect(),
                });
            }
        }
    }
    if let Some(mask) = holes_mask {
        blend(&mut buf, &mask, [BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], 255]);
    }
    let img = image::RgbaImage::from_raw(w as u32, h as u32, buf).ok_or("bad image size")?;
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Draw order and colour of a file in a folder, by its name and extension; None when it is not
/// a layer to draw (the outline is left out).
fn classify(name: &str) -> Option<(u8, [u8; 4])> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    let has = |s: &str| lower.contains(s);
    if ext == "drl" || ext == "xln" {
        return Some((9, BACKGROUND));
    }
    if has("profile") || ext == "gko" || ext == "gm1" {
        return None;
    }
    if has("paste") || ext == "gtp" || ext == "gbp" {
        return Some((3, [200, 200, 200, 150]));
    }
    if has("solder") || ext == "gts" || ext == "gbs" {
        return Some((4, [30, 140, 80, 140]));
    }
    if has("overlay") || has("silk") || ext == "gto" || ext == "gbo" {
        return Some((5, [240, 240, 240, 220]));
    }
    if has("bottom") || ext == "gbl" || has("b_cu") {
        return Some((1, [60, 110, 230, 220]));
    }
    if has("top") || ext == "gtl" || has("f_cu") {
        return Some((2, [220, 60, 60, 220]));
    }
    Some((1, [200, 160, 40, 200]))
}

/// Extensions read as CAM files in a folder.
fn is_cam_file(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "gbr" | "ger" | "gtl" | "gbl" | "gto" | "gbo" | "gts" | "gbs" | "gtp" | "gbp" | "gko" | "gm1" | "gm2" | "gm3" | "pho" | "drl" | "xln"
    )
}

/// Renders every CAM file of `folder` (not recursive) to `out` as a PNG. Returns the file names drawn.
pub fn render_folder(folder: &Path, out: &Path, width: u32) -> Result<Vec<String>, String> {
    let mut files: Vec<(u8, RenderFile, String)> = Vec::new();
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !e.path().is_file() || !is_cam_file(&name) {
            continue;
        }
        if let Some((rank, colour)) = classify(&name) {
            files.push((rank, RenderFile { path: e.path(), colour }, name));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
    if files.is_empty() {
        return Err(format!("no Gerber or drill files in {}", folder.display()));
    }
    let names: Vec<String> = files.iter().map(|f| f.2.clone()).collect();
    let list: Vec<RenderFile> = files.into_iter().map(|f| f.1).collect();
    let png = render_png(&list, width)?;
    std::fs::write(out, png).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, Stackup, Via};

    fn assert_clean(pcb: &Pcb, what: &str) {
        let r = compare_board(pcb);
        for l in &r.layers {
            assert!(l.error.is_none(), "{what} {}: {:?}", l.layer, l.error);
            assert!(
                l.ok,
                "{what} layer {} xor {:.5} mm2 of {:.4} mm2; spots {:?}",
                l.layer, l.xor_mm2, l.reference_mm2, l.spots
            );
        }
        assert!(r.drills.ok, "{what} drills: missing {:?} extra {:?}", r.drills.missing, r.drills.extra);
    }

    #[test]
    fn demo_board_reads_back_clean() {
        assert_clean(&demo_pcb(), "demo");
    }

    /// Every layer of the demo: the residual XOR area after the sliver filter is below 0.001 mm2.
    #[test]
    fn demo_layers_residual_below_1e3_mm2() {
        let r = compare_board(&demo_pcb());
        let worst: Vec<String> = r.layers.iter().map(|l| format!("{} {:.6}", l.layer, l.xor_mm2)).collect();
        eprintln!("demo residual XOR mm2: {}", worst.join(", "));
        for l in &r.layers {
            assert!(l.error.is_none(), "{}: {:?}", l.layer, l.error);
            assert!(
                l.xor_mm2 < 0.001,
                "{} residual {:.6} mm2 (all: {:?}); spots {:?}",
                l.layer,
                l.xor_mm2,
                worst,
                l.spots
            );
        }
        assert!(r.drills.ok);
    }

    #[test]
    fn rotated_pads_read_back() {
        // A footprint with a pad turned by 30 degrees, and one at 45 degrees, on the top and bottom.
        let mut pcb = demo_pcb();
        let base = pcb.footprints.first().cloned().expect("demo has footprints");
        let def = pcb.def_of(&base).cloned().expect("demo footprint def");
        let mut def = def;
        for (i, pad) in def.pads.iter_mut().enumerate() {
            pad.rot_deg = if i % 2 == 0 { 30.0 } else { 45.0 };
        }
        let name = "RotTest".to_string();
        pcb.fp_defs.insert(name.clone(), def);
        let mut fp = base.clone();
        fp.footprint = name.clone();
        fp.pos = [Nm::from_mm(40.0), Nm::from_mm(30.0)];
        fp.rot_deg = 15.0;
        pcb.footprints.push(fp.clone());
        fp.bottom = true;
        fp.pos = [Nm::from_mm(60.0), Nm::from_mm(20.0)];
        pcb.footprints.push(fp);
        assert_clean(&pcb, "rotated pads");
    }

    /// Arc tracks have round ends in the model (`arc_sector`) and in the Gerber stroke, like straight tracks.
    #[test]
    fn arcs_read_back() {
        let mut pcb = demo_pcb();
        pcb.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Top,
            net: crate::model::NetId::NONE,
            center: [Nm::from_mm(30.0), Nm::from_mm(40.0)],
            radius: Nm::from_mm(4.0),
            start_deg: 10.0,
            end_deg: 250.0,
            width: Nm::from_mm(0.3),
        });
        pcb.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Bottom,
            net: crate::model::NetId::NONE,
            center: [Nm::from_mm(50.0), Nm::from_mm(40.0)],
            radius: Nm::from_mm(2.5),
            start_deg: 0.0,
            end_deg: 360.0,
            width: Nm::from_mm(0.2),
        });
        assert_clean(&pcb, "arcs");
    }

    #[test]
    fn blind_via_and_drill_read_back() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(20.0),
            board_h: Nm::from_mm(20.0),
            stackup: Stackup::with_copper_layers(4),
            ..Pcb::default()
        };
        pcb.vias.push(Via {
            pos: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.2),
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Default::default()
        });
        pcb.vias.push(Via {
            pos: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            ..Default::default()
        });
        assert_clean(&pcb, "blind via");
    }

    #[test]
    fn plane_and_pour_read_back() {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(30.0),
            board_h: Nm::from_mm(30.0),
            stackup: Stackup::with_copper_layers(4),
            ..Pcb::default()
        };
        // Inner plane: a negative plane on Mid(2) (the writer paints it as a positive image).
        for row in pcb.stackup.layers.iter_mut() {
            if row.layer == Some(Layer::Mid(2)) {
                row.plane = true;
            }
        }
        let outline: Vec<crate::units::Pt> = vec![
            [Nm::from_mm(2.0), Nm::from_mm(2.0)],
            [Nm::from_mm(28.0), Nm::from_mm(2.0)],
            [Nm::from_mm(28.0), Nm::from_mm(28.0)],
            [Nm::from_mm(2.0), Nm::from_mm(28.0)],
        ];
        pcb.pours.push(crate::model::Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Bottom,
            net: crate::model::NetId::NONE,
            outline,
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        crate::board::pour::fill_all(&mut pcb);
        assert!(!pcb.pours[0].filled.is_empty(), "the pour filled nothing");
        assert_clean(&pcb, "plane and pour");
    }

    #[test]
    fn slotted_pad_reads_back() {
        let mut pcb = demo_pcb();
        let base = pcb.footprints.first().cloned().expect("demo has footprints");
        let mut def = pcb.def_of(&base).cloned().expect("demo footprint def");
        if let Some(pad) = def.pads.iter_mut().find(|p| p.hole.0 > 0) {
            pad.slot = Nm::from_mm(2.4);
            pad.hole = Nm::from_mm(0.8);
        } else if let Some(pad) = def.pads.first_mut() {
            pad.hole = Nm::from_mm(0.8);
            pad.slot = Nm::from_mm(2.4);
        }
        pcb.fp_defs.insert("SlotTest".into(), def);
        let mut fp = base.clone();
        fp.footprint = "SlotTest".into();
        fp.pos = [Nm::from_mm(45.0), Nm::from_mm(50.0)];
        fp.rot_deg = 60.0;
        pcb.footprints.push(fp);
        let r = compare_drills(&pcb);
        assert!(r.ok, "slot drills: missing {:?} extra {:?}", r.missing, r.extra);
        assert!(r.board_holes > 0);
    }
}
