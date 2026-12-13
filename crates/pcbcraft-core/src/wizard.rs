//! Footprint wizard: generates common footprints from package dimensions (mm), with
//! pads, silkscreen, courtyard and a box 3D body. The rules are our own, from general land-pattern
//! practice; no table or footprint of any tool or standard is copied.
//!
//! Conventions:
//! - Coordinates: x to the right, y down (as the rest of the board). Sizes and pitches in mm.
//! - Chip (2 terminals): the pad's outer edge is 0.3 mm beyond the body end (toe); its inner edge is
//!   `term + 0.1` mm inside the body end (heel side of the termination). Pad width = body width + 0.1.
//!   Pad 1 is at -x. Pads are rectangles.
//! - SOIC / TSSOP (two rows): lead tips at ±span/2; the land's outer edge is span/2 + 0.3 (toe), its
//!   inner edge body_w/2 - 0.1 (heel). Land width 0.55 x pitch.
//! - QFP / QFN (four sides) and DFN / SON (two sides): QFP lands as SOIC, with `span` on both axes.
//!   QFN lands: outer edge body/2 + 0.2, length `pad_l`, width `pad_w` (given). An exposed pad, if
//!   any, is centred and numbered pins + 1; it must keep 0.2 mm from the lands.
//! - Numbering, counter-clockwise seen from the top with pin 1 at the top of the left side:
//!   left side top -> bottom (1..n), bottom side left -> right, right side bottom -> top, top side
//!   right -> left. Pin 1 is a rectangle, the others rounded rectangles.
//!   For a two-side package (DIP, DFN) the right side continues after the left one, bottom -> top.
//!   So QFP-44 (11 per side): pin 12 is the first pin of the bottom side, at its left end.
//! - DIP: rows `row` apart (centre to centre), pads `pitch` apart. Body = (row - 1.27) wide and
//!   (n/2 - 1) x pitch + 2.2 long, 3.3 mm high. Pin 1 is square, others round, all drilled.
//! - Pin header: `rows` pins across the width, `cols` positions along the length (1x4 = one row of
//!   4, 2x5 = two rows of 5). Pin 1 is the first position, first row (top-left). Numbering runs
//!   across each position first: pin = col * rows + row + 1, so 2x5 is 1,2 / 3,4 / ... / 9,10.
//!   The body is the pin block, 2.54 mm high, black.
//! - BGA: rows lettered A.. skipping I, O, Q, S, X, Z (at most 20 rows); columns 1..cols. A1 is at
//!   the top-left, the other balls are round SMD pads. A1 is marked by a silkscreen dot at the body
//!   corner; the body must leave at least 0.95 mm around the ball array.
//! - SOT-23 (3, 5 or 6 pins): 3 pins: 1 and 2 bottom (left, right), 3 top centre. 5 and 6 pins:
//!   1..3 bottom (left -> right), then the top row right -> left (4, 5, or 4, 5, 6).
//! - Silkscreen (0.2 mm lines, TopOverlay): the rectangle around the lands, 0.3 mm outside them
//!   (so the line edge is 0.2 mm from every pad). BGA: the body outline plus the A1 dot.
//! - Courtyard: (body and pads) grown by 0.25 mm on every side.
//! - Mask expansion 0.05 mm on every pad; SMD pads paste on, THT pads paste off.
//! - 3D: one box of the body. Dark grey, black for pin headers.
//! - Prefix: chips take R or C from the name's first letter (else U); pin headers J; others U.

use crate::model::{Body3d, BodyKind, FootprintDef, FpGraphic, Layer, PadDef, PadLayers, PadShape};
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Package {
    /// Two-terminal chip (resistor/capacitor): body length/width/height, terminal length (mm).
    Chip { body_l: f64, body_w: f64, height: f64, term: f64 },
    /// SOIC/SOP/TSSOP: pins, pitch, lead span (tip to tip), body width/length, height.
    Soic {
        pins: u32,
        pitch: f64,
        span: f64,
        body_w: f64,
        body_l: f64,
        height: f64,
    },
    /// QFP: pins (multiple of 4), pitch, lead span, body size, height.
    Qfp { pins: u32, pitch: f64, span: f64, body: f64, height: f64 },
    /// QFN/DFN: pins (multiple of 4 for QFN, 2 for DFN via `dual`), pitch, body, pad length/width, exposed pad size (0 = none).
    Qfn {
        pins: u32,
        pitch: f64,
        body: f64,
        pad_l: f64,
        pad_w: f64,
        #[serde(default)]
        epad: f64,
        #[serde(default)]
        dual: bool,
        height: f64,
    },
    /// DIP: pins, pitch, row spacing, drill, pad diameter.
    Dip { pins: u32, pitch: f64, row: f64, drill: f64, pad: f64 },
    /// Pin header: rows × cols, pitch, drill, pad diameter.
    Header { rows: u32, cols: u32, pitch: f64, drill: f64, pad: f64 },
    /// BGA: rows × cols, pitch, ball pad diameter, body size.
    Bga {
        rows: u32,
        cols: u32,
        pitch: f64,
        ball: f64,
        body: f64,
        height: f64,
    },
    /// SOT-23 (3, 5 or 6 pins).
    Sot23 { pins: u32 },
}

// ---------------------------------------------------------------- rules (mm)

/// Chip and SOIC/QFP pad reach beyond the component end (toe) and into the body (heel).
const TOE: f64 = 0.3;
const HEEL: f64 = 0.1;
/// QFN/DFN land reach beyond the body edge.
const QFN_TOE: f64 = 0.2;
/// Land width of SOIC/QFP as a share of the pitch.
const LAND_WIDTH_RATIO: f64 = 0.55;
const SILK_W: f64 = 0.2;
/// Silkscreen rectangle distance from the land bounding box (centre line).
const SILK_MARGIN: f64 = 0.3;
const COURT_MARGIN: f64 = 0.25;
const MASK: f64 = 0.05;
const DIP_HEIGHT: f64 = 3.3;
const DIP_BODY_NARROW: f64 = 1.27;
const DIP_BODY_EXTRA: f64 = 2.2;
const HEADER_HEIGHT: f64 = 2.54;
const SOT_BODY: [f64; 2] = [2.9, 1.6];
const SOT_HEIGHT: f64 = 1.1;
const SOT_PAD: [f64; 2] = [0.6, 1.0];
const BGA_LETTERS: &str = "ABCDEFGHJKLMNPRTUVWY";
const BGA_ROOM_MIN: f64 = 0.95;
const MAX_PADS: u32 = 1000;
const DARK: [u8; 3] = [0x3a, 0x3a, 0x3e];
const BLACK: [u8; 3] = [0x14, 0x14, 0x16];

// ---------------------------------------------------------------- helpers

/// Axis-aligned rectangle, mm.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Rect {
    fn sym(hw: f64, hh: f64) -> Rect {
        Rect {
            x0: -hw,
            y0: -hh,
            x1: hw,
            y1: hh,
        }
    }
    fn grow(self, m: f64) -> Rect {
        Rect {
            x0: self.x0 - m,
            y0: self.y0 - m,
            x1: self.x1 + m,
            y1: self.y1 + m,
        }
    }
    fn union(self, o: Rect) -> Rect {
        Rect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
    /// Bounding box of a pad (pads are not rotated here, `rot_deg` is 0).
    fn of_pad(p: &PadDef) -> Rect {
        let (cx, cy) = (p.pos[0].mm64(), p.pos[1].mm64());
        let (hw, hh) = (p.size[0].mm64() / 2.0, p.size[1].mm64() / 2.0);
        Rect {
            x0: cx - hw,
            y0: cy - hh,
            x1: cx + hw,
            y1: cy + hh,
        }
    }
}

fn pt(c: (f64, f64)) -> Pt {
    [Nm::from_mm(c.0), Nm::from_mm(c.1)]
}

/// A rectangular SMD pad whose corners are rounded by a quarter of the short side, except the square
/// pin 1 marker (`square`).
fn smd_rounded(number: &str, c: (f64, f64), w: f64, h: f64, square: bool) -> PadDef {
    let mut p = smd(number, c, w, h, PadShape::Rect);
    if !square {
        p.corner_radius = Nm::from_mm(0.25 * w.min(h));
    }
    p
}

fn smd(number: &str, c: (f64, f64), w: f64, h: f64, shape: PadShape) -> PadDef {
    PadDef {
        number: number.into(),
        pos: pt(c),
        size: [Nm::from_mm(w), Nm::from_mm(h)],
        shape,
        hole: Nm::ZERO,
        layers: PadLayers::Top,
        rot_deg: 0.0,
        paste: true,
        mask_expansion: Nm::from_mm(MASK),
        ..Default::default()
    }
}

fn tht(number: &str, c: (f64, f64), d: f64, hole: f64, shape: PadShape) -> PadDef {
    PadDef {
        number: number.into(),
        pos: pt(c),
        size: [Nm::from_mm(d), Nm::from_mm(d)],
        shape,
        hole: Nm::from_mm(hole),
        layers: PadLayers::Through,
        rot_deg: 0.0,
        paste: false,
        mask_expansion: Nm::from_mm(MASK),
        ..Default::default()
    }
}

/// Pin 1 is a rectangle; the others get `rest`.
fn marked(first: bool, rest: PadShape) -> PadShape {
    if first {
        PadShape::Rect
    } else {
        rest
    }
}

/// Pad centres of one package row (mm).
type Pts = Vec<(f64, f64)>;

/// Pin positions of one row arrangement. `per_side` pins on each side at `pitch`, centred on the side.
/// Returns (pin number, centre, pad is long along x). `four` adds the bottom and top sides (QFP/QFN);
/// otherwise only the left and right sides are used (DIP, DFN).
fn ring(per_side: u32, pitch: f64, edge: f64, four: bool) -> Vec<(u32, (f64, f64), bool)> {
    let m = per_side;
    let t = |k: u32| (k as f64 - (m as f64 - 1.0) / 2.0) * pitch;
    let mut v = Vec::with_capacity(4 * m as usize);
    for k in 0..m {
        v.push((k + 1, (-edge, t(k)), true)); // left, top -> bottom
    }
    if four {
        for k in 0..m {
            v.push((m + k + 1, (t(k), edge), false)); // bottom, left -> right
        }
    }
    let right_first = if four { 2 * m } else { m };
    for k in 0..m {
        v.push((right_first + k + 1, (edge, -t(k)), true)); // right, bottom -> top
    }
    if four {
        for k in 0..m {
            v.push((3 * m + k + 1, (-t(k), -edge), false)); // top, right -> left
        }
    }
    v
}

/// Lands for the ring pins: long along x when the flag says so.
fn lands(ring: Vec<(u32, (f64, f64), bool)>, len: f64, w: f64) -> Vec<PadDef> {
    ring.into_iter()
        .map(|(n, c, long_x)| {
            let (sw, sh) = if long_x { (len, w) } else { (w, len) };
            smd_rounded(&n.to_string(), c, sw, sh, n == 1)
        })
        .collect()
}

fn box_body(r: Rect, height: f64, color: [u8; 3]) -> Body3d {
    Body3d {
        kind: BodyKind::Box,
        offset: pt(((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0)),
        size: [Nm::from_mm(r.x1 - r.x0), Nm::from_mm(r.y1 - r.y0)],
        height: Nm::from_mm(height),
        standoff: Nm::ZERO,
        color,
        alpha: 255,
    }
}

fn silk_line(a: (f64, f64), b: (f64, f64)) -> FpGraphic {
    FpGraphic::Line {
        layer: Layer::TopOverlay,
        a: pt(a),
        b: pt(b),
        width: Nm::from_mm(SILK_W),
    }
}

/// The four sides of a rectangle.
fn outline(r: Rect) -> Vec<FpGraphic> {
    vec![
        silk_line((r.x0, r.y0), (r.x1, r.y0)),
        silk_line((r.x1, r.y0), (r.x1, r.y1)),
        silk_line((r.x1, r.y1), (r.x0, r.y1)),
        silk_line((r.x0, r.y1), (r.x0, r.y0)),
    ]
}

/// Builds the definition. `silk` None = the rectangle around the lands.
fn assemble(name: &str, description: String, prefix: &str, pads: Vec<PadDef>, body: Rect, bodies: Vec<Body3d>, silk: Option<Vec<FpGraphic>>) -> FootprintDef {
    let lands_box = pads.iter().map(Rect::of_pad).reduce(Rect::union).unwrap_or(body);
    let graphics = silk.unwrap_or_else(|| outline(lands_box.grow(SILK_MARGIN)));
    let court = pads.iter().map(Rect::of_pad).fold(body, Rect::union).grow(COURT_MARGIN);
    FootprintDef {
        layers: Default::default(),
        name: name.into(),
        description,
        prefix: prefix.into(),
        pads,
        graphics,
        courtyard: [pt((court.x0, court.y0)), pt((court.x1, court.y1))],
        npth: vec![],
        bodies,
        show_designator: true,
        ..Default::default()
    }
}

fn positive(items: &[(&str, f64)]) -> Result<(), String> {
    for (what, v) in items {
        if !(v.is_finite() && *v > 0.0) {
            return Err(format!("{what} must be a positive number, got {v}"));
        }
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("The footprint needs a name".into());
    }
    Ok(())
}

fn check_pins(n: u32, step: u32, min: u32, what: &str) -> Result<(), String> {
    if n < min || !n.is_multiple_of(step) {
        return Err(format!("{what} needs a pin count that is a multiple of {step} and at least {min}, got {n}"));
    }
    if n > MAX_PADS {
        return Err(format!("{what}: {n} pins is more than the {MAX_PADS} this generator allows"));
    }
    Ok(())
}

fn chip_prefix(name: &str) -> &'static str {
    match name.trim().chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('R') => "R",
        Some('C') => "C",
        _ => "U",
    }
}

// ---------------------------------------------------------------- generators

fn chip(name: &str, body_l: f64, body_w: f64, height: f64, term: f64) -> Result<FootprintDef, String> {
    positive(&[("body length", body_l), ("body width", body_w), ("height", height), ("terminal length", term)])?;
    let outer = body_l / 2.0 + TOE;
    let inner = body_l / 2.0 - term - HEEL;
    if inner <= 0.0 {
        return Err(format!("The terminal ({term} mm) is too long for a {body_l} mm body: the pads would touch"));
    }
    let len = outer - inner;
    let c = (outer + inner) / 2.0;
    let w = body_w + 0.1;
    let pads = vec![smd("1", (-c, 0.0), len, w, PadShape::Rect), smd("2", (c, 0.0), len, w, PadShape::Rect)];
    let body = Rect::sym(body_l / 2.0, body_w / 2.0);
    Ok(assemble(
        name,
        format!("Chip {body_l} x {body_w} mm, terminal {term} mm"),
        chip_prefix(name),
        pads,
        body,
        vec![box_body(body, height, DARK)],
        None,
    ))
}

fn soic(name: &str, pins: u32, pitch: f64, span: f64, body_w: f64, body_l: f64, height: f64) -> Result<FootprintDef, String> {
    check_pins(pins, 2, 4, "SOIC")?;
    positive(&[
        ("pitch", pitch),
        ("span", span),
        ("body width", body_w),
        ("body length", body_l),
        ("height", height),
    ])?;
    if span <= body_w {
        return Err(format!("The span ({span} mm) must be larger than the body width ({body_w} mm)"));
    }
    let m = pins / 2;
    if (m - 1) as f64 * pitch > body_l {
        return Err(format!("The {m} pins per row at {pitch} mm pitch are longer than the {body_l} mm body"));
    }
    let outer = span / 2.0 + TOE;
    let inner = body_w / 2.0 - HEEL;
    let pads = lands(ring(m, pitch, (outer + inner) / 2.0, false), outer - inner, LAND_WIDTH_RATIO * pitch);
    let body = Rect::sym(body_w / 2.0, body_l / 2.0);
    Ok(assemble(
        name,
        format!("SOIC {pins} pins, {pitch} mm pitch, body {body_w} x {body_l} mm"),
        "U",
        pads,
        body,
        vec![box_body(body, height, DARK)],
        None,
    ))
}

fn qfp(name: &str, pins: u32, pitch: f64, span: f64, body: f64, height: f64) -> Result<FootprintDef, String> {
    check_pins(pins, 4, 4, "QFP")?;
    positive(&[("pitch", pitch), ("span", span), ("body", body), ("height", height)])?;
    if span <= body {
        return Err(format!("The span ({span} mm) must be larger than the body ({body} mm)"));
    }
    let m = pins / 4;
    if (m - 1) as f64 * pitch > body {
        return Err(format!("The {m} pins per side at {pitch} mm pitch are longer than the {body} mm body"));
    }
    let outer = span / 2.0 + TOE;
    let inner = body / 2.0 - HEEL;
    let pads = lands(ring(m, pitch, (outer + inner) / 2.0, true), outer - inner, LAND_WIDTH_RATIO * pitch);
    let b = Rect::sym(body / 2.0, body / 2.0);
    Ok(assemble(
        name,
        format!("QFP {pins} pins, {pitch} mm pitch, body {body} mm square"),
        "U",
        pads,
        b,
        vec![box_body(b, height, DARK)],
        None,
    ))
}

fn qfn(name: &str, pins: u32, pitch: f64, body: f64, land: (f64, f64, f64), dual: bool, height: f64) -> Result<FootprintDef, String> {
    let (pad_l, pad_w, epad) = land;
    if dual {
        check_pins(pins, 2, 4, "DFN/SON")?;
    } else {
        check_pins(pins, 4, 4, "QFN")?;
    }
    positive(&[
        ("pitch", pitch),
        ("body", body),
        ("pad length", pad_l),
        ("pad width", pad_w),
        ("height", height),
    ])?;
    if !(epad.is_finite() && epad >= 0.0) {
        return Err(format!("The exposed pad size must be zero or positive, got {epad}"));
    }
    if pad_w >= pitch {
        return Err(format!("The pad width ({pad_w} mm) must be less than the pitch ({pitch} mm)"));
    }
    let m = if dual { pins / 2 } else { pins / 4 };
    if (m - 1) as f64 * pitch >= body {
        return Err(format!("The {m} pins per side at {pitch} mm pitch do not fit on the {body} mm body"));
    }
    let outer = body / 2.0 + QFN_TOE;
    let inner = outer - pad_l;
    if inner <= 0.0 {
        return Err(format!("The pad length ({pad_l} mm) is too long for the {body} mm body"));
    }
    let mut pads = lands(ring(m, pitch, (outer + inner) / 2.0, !dual), pad_l, pad_w);
    if epad > 0.0 {
        if epad > 2.0 * (inner - 0.2) + 1e-9 {
            return Err(format!(
                "The exposed pad ({epad} mm) is too big: it must keep 0.2 mm from the lands (max {:.2} mm)",
                2.0 * (inner - 0.2)
            ));
        }
        pads.push(smd(&(pins + 1).to_string(), (0.0, 0.0), epad, epad, PadShape::Rect));
    }
    let b = Rect::sym(body / 2.0, body / 2.0);
    Ok(assemble(
        name,
        format!("{} {pins} pins, {pitch} mm pitch, body {body} mm", if dual { "DFN/SON" } else { "QFN" }),
        "U",
        pads,
        b,
        vec![box_body(b, height, DARK)],
        None,
    ))
}

fn dip(name: &str, pins: u32, pitch: f64, row: f64, drill: f64, pad: f64) -> Result<FootprintDef, String> {
    check_pins(pins, 2, 4, "DIP")?;
    positive(&[("pitch", pitch), ("row spacing", row), ("drill", drill), ("pad", pad)])?;
    if pad <= drill {
        return Err(format!("The pad ({pad} mm) must be bigger than the drill ({drill} mm)"));
    }
    if row <= pad + 0.2 || row <= DIP_BODY_NARROW + 0.2 {
        return Err(format!("The row spacing ({row} mm) is too small for the pads and the body"));
    }
    let m = pins / 2;
    let body_w = row - DIP_BODY_NARROW;
    let body_l = (m - 1) as f64 * pitch + DIP_BODY_EXTRA;
    let pads = ring(m, pitch, row / 2.0, false)
        .into_iter()
        .map(|(n, c, _)| tht(&n.to_string(), c, pad, drill, marked(n == 1, PadShape::Round)))
        .collect();
    let b = Rect::sym(body_w / 2.0, body_l / 2.0);
    Ok(assemble(
        name,
        format!("DIP {pins} pins, {pitch} mm pitch, {row} mm row spacing"),
        "U",
        pads,
        b,
        vec![box_body(b, DIP_HEIGHT, DARK)],
        None,
    ))
}

fn header(name: &str, rows: u32, cols: u32, pitch: f64, drill: f64, pad: f64) -> Result<FootprintDef, String> {
    if rows == 0 || cols == 0 {
        return Err("A header needs at least one row and one column".into());
    }
    if rows as u64 * cols as u64 > MAX_PADS as u64 {
        return Err(format!("A header of {rows}x{cols} is more than the {MAX_PADS} pins this generator allows"));
    }
    positive(&[("pitch", pitch), ("drill", drill), ("pad", pad)])?;
    if pad <= drill {
        return Err(format!("The pad ({pad} mm) must be bigger than the drill ({drill} mm)"));
    }
    if pad >= pitch {
        return Err(format!("The pad ({pad} mm) must be smaller than the pitch ({pitch} mm)"));
    }
    let (r_n, c_n) = (rows as f64, cols as f64);
    let mut pads = Vec::with_capacity((rows * cols) as usize);
    for c in 0..cols {
        for r in 0..rows {
            let n = c * rows + r + 1;
            let centre = ((r as f64 - (r_n - 1.0) / 2.0) * pitch, (c as f64 - (c_n - 1.0) / 2.0) * pitch);
            pads.push(tht(&n.to_string(), centre, pad, drill, marked(n == 1, PadShape::Round)));
        }
    }
    let b = Rect::sym(r_n * pitch / 2.0, c_n * pitch / 2.0);
    Ok(assemble(
        name,
        format!("Pin header {rows}x{cols}, {pitch} mm pitch"),
        "J",
        pads,
        b,
        vec![box_body(b, HEADER_HEIGHT, BLACK)],
        None,
    ))
}

fn bga(name: &str, rows: u32, cols: u32, pitch: f64, ball: f64, body: f64, height: f64) -> Result<FootprintDef, String> {
    if rows == 0 || rows as usize > BGA_LETTERS.len() {
        return Err(format!(
            "A BGA has 1 to {} rows (lettered A.. skipping I O Q S X Z), got {rows}",
            BGA_LETTERS.len()
        ));
    }
    if cols == 0 {
        return Err("A BGA needs at least one column".into());
    }
    if rows as u64 * cols as u64 > MAX_PADS as u64 {
        return Err(format!("A BGA of {rows}x{cols} is more than the {MAX_PADS} balls this generator allows"));
    }
    positive(&[("pitch", pitch), ("ball", ball), ("body", body), ("height", height)])?;
    if ball >= pitch {
        return Err(format!("The ball pad ({ball} mm) must be smaller than the pitch ({pitch} mm)"));
    }
    let half_x = (cols - 1) as f64 * pitch / 2.0 + ball / 2.0;
    let half_y = (rows - 1) as f64 * pitch / 2.0 + ball / 2.0;
    let room = (body / 2.0 - half_x).min(body / 2.0 - half_y);
    if room < BGA_ROOM_MIN {
        return Err(format!(
            "The body ({body} mm) is too small for the {rows}x{cols} ball array: it needs {BGA_ROOM_MIN} mm of room around the balls for the A1 mark"
        ));
    }
    let letters: Vec<char> = BGA_LETTERS.chars().collect();
    let mut pads = Vec::with_capacity((rows * cols) as usize);
    for r in 0..rows {
        for c in 0..cols {
            let n = format!("{}{}", letters[r as usize], c + 1);
            let centre = ((c as f64 - (cols - 1) as f64 / 2.0) * pitch, (r as f64 - (rows - 1) as f64 / 2.0) * pitch);
            pads.push(smd(&n, centre, ball, ball, PadShape::Round));
        }
    }
    let b = Rect::sym(body / 2.0, body / 2.0);
    let corner = (-body / 2.0 + 0.5, -body / 2.0 + 0.5);
    let mut silk = outline(b);
    silk.push(FpGraphic::Circle {
        layer: Layer::TopOverlay,
        c: pt(corner),
        r: Nm::from_mm(0.05),
        width: Nm::from_mm(0.3),
    });
    Ok(assemble(
        name,
        format!("BGA {rows}x{cols}, {pitch} mm pitch, {ball} mm balls"),
        "U",
        pads,
        b,
        vec![box_body(b, height, DARK)],
        Some(silk),
    ))
}

fn sot23(name: &str, pins: u32) -> Result<FootprintDef, String> {
    let (bottom, top): (Pts, Pts) = match pins {
        3 => (vec![(-0.95, 1.1), (0.95, 1.1)], vec![(0.0, -1.1)]),
        5 => (vec![(-0.95, 1.1), (0.0, 1.1), (0.95, 1.1)], vec![(0.95, -1.1), (-0.95, -1.1)]),
        6 => (vec![(-0.95, 1.1), (0.0, 1.1), (0.95, 1.1)], vec![(0.95, -1.1), (0.0, -1.1), (-0.95, -1.1)]),
        _ => return Err(format!("SOT-23 comes with 3, 5 or 6 pins, not {pins}")),
    };
    let pads = bottom
        .into_iter()
        .chain(top)
        .enumerate()
        .map(|(i, c)| smd_rounded(&(i + 1).to_string(), c, SOT_PAD[0], SOT_PAD[1], i == 0))
        .collect();
    let b = Rect::sym(SOT_BODY[0] / 2.0, SOT_BODY[1] / 2.0);
    Ok(assemble(
        name,
        format!("SOT-23-{pins}"),
        "U",
        pads,
        b,
        vec![box_body(b, SOT_HEIGHT, DARK)],
        None,
    ))
}

/// Builds the footprint called `name` from the package dimensions. Errors name the bad input.
pub fn generate(name: &str, pkg: &Package) -> Result<FootprintDef, String> {
    let name = name.trim();
    check_name(name)?;
    match pkg {
        Package::Chip { body_l, body_w, height, term } => chip(name, *body_l, *body_w, *height, *term),
        Package::Soic {
            pins,
            pitch,
            span,
            body_w,
            body_l,
            height,
        } => soic(name, *pins, *pitch, *span, *body_w, *body_l, *height),
        Package::Qfp {
            pins,
            pitch,
            span,
            body,
            height,
        } => qfp(name, *pins, *pitch, *span, *body, *height),
        Package::Qfn {
            pins,
            pitch,
            body,
            pad_l,
            pad_w,
            epad,
            dual,
            height,
        } => qfn(name, *pins, *pitch, *body, (*pad_l, *pad_w, *epad), *dual, *height),
        Package::Dip { pins, pitch, row, drill, pad } => dip(name, *pins, *pitch, *row, *drill, *pad),
        Package::Header { rows, cols, pitch, drill, pad } => header(name, *rows, *cols, *pitch, *drill, *pad),
        Package::Bga {
            rows,
            cols,
            pitch,
            ball,
            body,
            height,
        } => bga(name, *rows, *cols, *pitch, *ball, *body, *height),
        Package::Sot23 { pins } => sot23(name, *pins),
    }
}

/// Common sizes, each with the name it is generated under. Names avoid the built-in footprints
/// (RES-0603, CAP-0603, LED-0805, DIP-8, HDR-1x4, KEY-SWITCH, HOLE-3.2).
pub fn presets() -> Vec<(&'static str, Package)> {
    let chip = |body_l, body_w, height, term| Package::Chip { body_l, body_w, height, term };
    let mut v = vec![
        ("R-0402", chip(1.0, 0.5, 0.35, 0.2)),
        ("R-0603", chip(1.6, 0.8, 0.45, 0.35)),
        ("R-0805", chip(2.0, 1.25, 0.45, 0.4)),
        ("R-1206", chip(3.2, 1.6, 0.55, 0.5)),
        (
            "SOIC-8",
            Package::Soic {
                pins: 8,
                pitch: 1.27,
                span: 6.0,
                body_w: 3.9,
                body_l: 4.9,
                height: 1.75,
            },
        ),
        (
            "SOIC-14",
            Package::Soic {
                pins: 14,
                pitch: 1.27,
                span: 6.0,
                body_w: 3.9,
                body_l: 8.65,
                height: 1.75,
            },
        ),
        (
            "SOIC-16",
            Package::Soic {
                pins: 16,
                pitch: 1.27,
                span: 6.0,
                body_w: 3.9,
                body_l: 9.9,
                height: 1.75,
            },
        ),
        (
            "TSSOP-20",
            Package::Soic {
                pins: 20,
                pitch: 0.65,
                span: 6.4,
                body_w: 4.4,
                body_l: 6.5,
                height: 1.2,
            },
        ),
        (
            "QFP-44",
            Package::Qfp {
                pins: 44,
                pitch: 0.8,
                span: 12.0,
                body: 10.0,
                height: 1.4,
            },
        ),
        (
            "QFP-64",
            Package::Qfp {
                pins: 64,
                pitch: 0.5,
                span: 12.0,
                body: 10.0,
                height: 1.4,
            },
        ),
        (
            "QFP-100",
            Package::Qfp {
                pins: 100,
                pitch: 0.5,
                span: 16.0,
                body: 14.0,
                height: 1.4,
            },
        ),
        (
            "QFN-16",
            Package::Qfn {
                pins: 16,
                pitch: 0.65,
                body: 4.0,
                pad_l: 0.8,
                pad_w: 0.35,
                epad: 2.4,
                dual: false,
                height: 0.85,
            },
        ),
        (
            "QFN-32",
            Package::Qfn {
                pins: 32,
                pitch: 0.5,
                body: 5.0,
                pad_l: 0.8,
                pad_w: 0.25,
                epad: 3.1,
                dual: false,
                height: 0.85,
            },
        ),
    ];
    for pins in [8, 14, 16] {
        v.push((
            dip_name(pins),
            Package::Dip {
                pins,
                pitch: 2.54,
                row: 7.62,
                drill: 0.8,
                pad: 1.6,
            },
        ));
    }
    for n in 2..=10 {
        v.push((
            header_name(1, n),
            Package::Header {
                rows: 1,
                cols: n,
                pitch: 2.54,
                drill: 1.0,
                pad: 1.7,
            },
        ));
    }
    for n in [5, 10, 13, 20] {
        v.push((
            header_name(2, n),
            Package::Header {
                rows: 2,
                cols: n,
                pitch: 2.54,
                drill: 1.0,
                pad: 1.7,
            },
        ));
    }
    v.push((
        "BGA-64-0.8",
        Package::Bga {
            rows: 8,
            cols: 8,
            pitch: 0.8,
            ball: 0.4,
            body: 8.0,
            height: 1.0,
        },
    ));
    for pins in [3, 5, 6] {
        v.push((sot_name(pins), Package::Sot23 { pins }));
    }
    v
}

fn dip_name(pins: u32) -> &'static str {
    match pins {
        8 => "DIP300-8",
        14 => "DIP300-14",
        _ => "DIP300-16",
    }
}

fn header_name(rows: u32, cols: u32) -> &'static str {
    // Names are static strings; the presets table lists each one explicitly.
    match (rows, cols) {
        (1, 2) => "HDR-2.54-1x2",
        (1, 3) => "HDR-2.54-1x3",
        (1, 4) => "HDR-2.54-1x4",
        (1, 5) => "HDR-2.54-1x5",
        (1, 6) => "HDR-2.54-1x6",
        (1, 7) => "HDR-2.54-1x7",
        (1, 8) => "HDR-2.54-1x8",
        (1, 9) => "HDR-2.54-1x9",
        (1, _) => "HDR-2.54-1x10",
        (_, 5) => "HDR-2.54-2x5",
        (_, 10) => "HDR-2.54-2x10",
        (_, 13) => "HDR-2.54-2x13",
        _ => "HDR-2.54-2x20",
    }
}

fn sot_name(pins: u32) -> &'static str {
    match pins {
        3 => "SOT-23-3",
        5 => "SOT-23-5",
        _ => "SOT-23-6",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-6;

    fn pad<'a>(d: &'a FootprintDef, n: &str) -> &'a PadDef {
        d.pads.iter().find(|p| p.number == n).unwrap_or_else(|| panic!("no pad {n} in {}", d.name))
    }

    fn centre(p: &PadDef) -> (f64, f64) {
        (p.pos[0].mm64(), p.pos[1].mm64())
    }

    fn dist_to_rect(p: (f64, f64), r: Rect) -> f64 {
        let dx = (r.x0 - p.0).max(0.0).max(p.0 - r.x1);
        let dy = (r.y0 - p.1).max(0.0).max(p.1 - r.y1);
        dx.hypot(dy)
    }

    /// Smallest gap between the silkscreen edges (line or dot) and any pad, mm.
    fn min_silk_clearance(d: &FootprintDef) -> f64 {
        let mut min = f64::MAX;
        for g in &crate::model::primitive_graphics(&d.graphics) {
            match g {
                FpGraphic::Rect { .. } => {}
                FpGraphic::Line { a, b, width, .. } => {
                    let a = (a[0].mm64(), a[1].mm64());
                    let b = (b[0].mm64(), b[1].mm64());
                    let hw = width.mm64() / 2.0;
                    let steps = 400;
                    for i in 0..=steps {
                        let t = i as f64 / steps as f64;
                        let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                        for pad in &d.pads {
                            min = min.min(dist_to_rect(p, Rect::of_pad(pad)) - hw);
                        }
                    }
                }
                FpGraphic::Circle { c, r, width, .. } => {
                    let c = (c[0].mm64(), c[1].mm64());
                    let outer = r.mm64() + width.mm64() / 2.0;
                    for pad in &d.pads {
                        min = min.min(dist_to_rect(c, Rect::of_pad(pad)) - outer);
                    }
                }
                FpGraphic::Arc { .. } => {}
            }
        }
        min
    }

    fn courtyard(d: &FootprintDef) -> Rect {
        Rect {
            x0: d.courtyard[0][0].mm64(),
            y0: d.courtyard[0][1].mm64(),
            x1: d.courtyard[1][0].mm64(),
            y1: d.courtyard[1][1].mm64(),
        }
    }

    fn inside(outer: Rect, r: Rect) -> bool {
        r.x0 >= outer.x0 - TOL && r.y0 >= outer.y0 - TOL && r.x1 <= outer.x1 + TOL && r.y1 <= outer.y1 + TOL
    }

    fn all_presets() -> Vec<(&'static str, FootprintDef)> {
        presets()
            .into_iter()
            .map(|(n, p)| (n, generate(n, &p).unwrap_or_else(|e| panic!("{n}: {e}"))))
            .collect()
    }

    fn soic8() -> FootprintDef {
        generate(
            "SOIC-8",
            &Package::Soic {
                pins: 8,
                pitch: 1.27,
                span: 6.0,
                body_w: 3.9,
                body_l: 4.9,
                height: 1.75,
            },
        )
        .unwrap()
    }

    fn qfp44() -> FootprintDef {
        generate(
            "QFP-44",
            &Package::Qfp {
                pins: 44,
                pitch: 0.8,
                span: 12.0,
                body: 10.0,
                height: 1.4,
            },
        )
        .unwrap()
    }

    #[test]
    fn pad_counts_per_package() {
        let count = |p: Package| generate("X", &p).unwrap().pads.len();
        assert_eq!(
            count(Package::Chip {
                body_l: 1.6,
                body_w: 0.8,
                height: 0.45,
                term: 0.35
            }),
            2
        );
        assert_eq!(
            count(Package::Soic {
                pins: 8,
                pitch: 1.27,
                span: 6.0,
                body_w: 3.9,
                body_l: 4.9,
                height: 1.75
            }),
            8
        );
        assert_eq!(
            count(Package::Qfp {
                pins: 44,
                pitch: 0.8,
                span: 12.0,
                body: 10.0,
                height: 1.4
            }),
            44
        );
        assert_eq!(
            count(Package::Qfn {
                pins: 16,
                pitch: 0.65,
                body: 4.0,
                pad_l: 0.8,
                pad_w: 0.35,
                epad: 2.4,
                dual: false,
                height: 0.85
            }),
            17
        );
        assert_eq!(
            count(Package::Qfn {
                pins: 8,
                pitch: 1.27,
                body: 5.0,
                pad_l: 0.8,
                pad_w: 0.6,
                epad: 0.0,
                dual: true,
                height: 0.85
            }),
            8
        );
        assert_eq!(
            count(Package::Dip {
                pins: 8,
                pitch: 2.54,
                row: 7.62,
                drill: 0.8,
                pad: 1.6
            }),
            8
        );
        assert_eq!(
            count(Package::Header {
                rows: 2,
                cols: 5,
                pitch: 2.54,
                drill: 1.0,
                pad: 1.7
            }),
            10
        );
        assert_eq!(
            count(Package::Bga {
                rows: 8,
                cols: 8,
                pitch: 0.8,
                ball: 0.4,
                body: 8.0,
                height: 1.0
            }),
            64
        );
        assert_eq!(count(Package::Sot23 { pins: 3 }), 3);
        assert_eq!(count(Package::Sot23 { pins: 5 }), 5);
        assert_eq!(count(Package::Sot23 { pins: 6 }), 6);
    }

    #[test]
    fn soic8_pin1_position_and_pitch() {
        let d = soic8();
        let (x1, y1) = centre(pad(&d, "1"));
        // Toe 3.3 mm and heel 1.85 mm from the centre: pad centre at 2.575 mm.
        assert!((x1 + 2.575).abs() < TOL, "x1 = {x1}");
        assert!((y1 + 1.905).abs() < TOL, "y1 = {y1}");
        let (_, y2) = centre(pad(&d, "2"));
        assert!((y2 - y1 - 1.27).abs() < TOL, "pitch = {}", y2 - y1);
        // Pin 5 is the first pin of the right side, at the bottom, beside pin 4.
        let (x4, y4) = centre(pad(&d, "4"));
        let (x5, y5) = centre(pad(&d, "5"));
        assert!(x4 < 0.0 && x5 > 0.0 && (y4 - y5).abs() < TOL);
        // Pin 1 is square; the other pads are rectangles with rounded corners.
        assert!(pad(&d, "1").shape == PadShape::Rect && pad(&d, "1").corner_radius.0 == 0);
        assert!(pad(&d, "2").shape == PadShape::Rect && pad(&d, "2").corner_radius.0 > 0);
    }

    #[test]
    fn qfp44_pin12_on_bottom_side() {
        let d = qfp44();
        let (x12, y12) = centre(pad(&d, "12"));
        assert!(y12 > 0.0, "pin 12 is on the bottom side, y = {y12}");
        assert!((x12 + 4.0).abs() < TOL, "pin 12 is the left end of the bottom side, x = {x12}");
        let (x1, y1) = centre(pad(&d, "1"));
        assert!(x1 < 0.0 && y1 < 0.0 && (y1 + 4.0).abs() < TOL, "pin 1 at the top of the left side");
        // Right side starts at the bottom (pin 23), top side ends at the top-left (pin 44).
        let (x23, y23) = centre(pad(&d, "23"));
        assert!(x23 > 0.0 && y23 > 0.0);
        let (x44, y44) = centre(pad(&d, "44"));
        assert!(x44 < 0.0 && y44 < 0.0 && (x44 + 4.0).abs() < TOL, "pin 44 is the top-left end of the top side");
    }

    #[test]
    fn header_numbering_runs_across_first() {
        let d = generate(
            "HDR",
            &Package::Header {
                rows: 2,
                cols: 5,
                pitch: 2.54,
                drill: 1.0,
                pad: 1.7,
            },
        )
        .unwrap();
        let (x1, y1) = centre(pad(&d, "1"));
        let (x2, y2) = centre(pad(&d, "2"));
        let (x3, y3) = centre(pad(&d, "3"));
        assert!(x1 < 0.0 && x2 > 0.0 && (y1 - y2).abs() < TOL, "1 and 2 across the first position");
        assert!((x3 - x1).abs() < TOL && y3 > y1, "3 is the next position along the length");
        assert!(pad(&d, "1").hole.0 > 0 && pad(&d, "1").layers == PadLayers::Through);
    }

    #[test]
    fn bga_names_skip_i_and_the_other_letters() {
        let d = generate(
            "BGA",
            &Package::Bga {
                rows: 9,
                cols: 9,
                pitch: 0.5,
                ball: 0.25,
                body: 7.0,
                height: 1.0,
            },
        )
        .unwrap();
        let mut rows: Vec<char> = d.pads.iter().map(|p| p.number.chars().next().unwrap()).collect();
        rows.sort();
        rows.dedup();
        assert_eq!(rows, "ABCDEFGHJ".chars().collect::<Vec<_>>());
        assert!(d.pads.iter().any(|p| p.number == "J1") && d.pads.iter().any(|p| p.number == "A9"));
        assert!(d.pads.iter().all(|p| !p.number.contains(['I', 'O', 'Q', 'S', 'X', 'Z'])));
        // A1 is top-left, and the balls are round.
        let (xa, ya) = centre(pad(&d, "A1"));
        assert!(xa < 0.0 && ya < 0.0 && pad(&d, "A1").shape == PadShape::Round);
        // 20 rows use the whole alphabet: 20 letters, no I/O/Q/S/X/Z.
        let full = generate(
            "BGA",
            &Package::Bga {
                rows: 20,
                cols: 1,
                pitch: 0.5,
                ball: 0.25,
                body: 12.0,
                height: 1.0,
            },
        )
        .unwrap();
        let last = full.pads.iter().map(|p| p.number.clone()).last().unwrap();
        assert_eq!(last, "Y1");
    }

    #[test]
    fn silkscreen_keeps_clearance_from_every_pad() {
        for (name, d) in all_presets() {
            let c = min_silk_clearance(&d);
            assert!(c >= 0.15 - 0.005, "{name}: silkscreen only {c:.3} mm from a pad");
        }
        // The chip and BGA cases also cover the dot and the body outline.
        let bga = generate(
            "BGA-64",
            &Package::Bga {
                rows: 8,
                cols: 8,
                pitch: 0.8,
                ball: 0.4,
                body: 8.0,
                height: 1.0,
            },
        )
        .unwrap();
        assert!(min_silk_clearance(&bga) >= 0.15 - 0.005);
    }

    #[test]
    fn courtyard_contains_every_pad_and_body() {
        for (name, d) in all_presets() {
            let c = courtyard(&d);
            for p in &d.pads {
                assert!(inside(c, Rect::of_pad(p)), "{name}: pad {} outside the courtyard", p.number);
            }
            for b in &d.bodies {
                let (cx, cy) = (b.offset[0].mm64(), b.offset[1].mm64());
                let (hw, hh) = (b.size[0].mm64() / 2.0, b.size[1].mm64() / 2.0);
                assert!(
                    inside(
                        c,
                        Rect {
                            x0: cx - hw,
                            y0: cy - hh,
                            x1: cx + hw,
                            y1: cy + hh
                        }
                    ),
                    "{name}: body outside the courtyard"
                );
            }
            // Courtyard = body and pads + 0.25 mm: the margin is exact on the outermost pad side.
            let lands = d.pads.iter().map(Rect::of_pad).reduce(Rect::union).unwrap();
            assert!(c.x1 >= lands.x1 + COURT_MARGIN - TOL);
        }
    }

    #[test]
    fn body_is_one_box_with_the_package_height() {
        let d = generate(
            "R",
            &Package::Chip {
                body_l: 1.6,
                body_w: 0.8,
                height: 0.45,
                term: 0.35,
            },
        )
        .unwrap();
        assert_eq!(d.bodies.len(), 1);
        assert_eq!(d.bodies[0].kind, BodyKind::Box);
        assert_eq!(d.bodies[0].height, Nm::from_mm(0.45));
        assert_eq!(d.prefix, "R");
        let c = generate(
            "CAP",
            &Package::Chip {
                body_l: 1.6,
                body_w: 0.8,
                height: 0.45,
                term: 0.35,
            },
        )
        .unwrap();
        assert_eq!(c.prefix, "C");
        assert_eq!(
            generate(
                "LED",
                &Package::Chip {
                    body_l: 1.6,
                    body_w: 0.8,
                    height: 0.45,
                    term: 0.35
                }
            )
            .unwrap()
            .prefix,
            "U"
        );
        assert_eq!(
            generate(
                "H",
                &Package::Header {
                    rows: 1,
                    cols: 2,
                    pitch: 2.54,
                    drill: 1.0,
                    pad: 1.7
                }
            )
            .unwrap()
            .prefix,
            "J"
        );
    }

    #[test]
    fn chip_pads_follow_the_toe_and_heel_rule() {
        let d = generate(
            "R",
            &Package::Chip {
                body_l: 1.6,
                body_w: 0.8,
                height: 0.45,
                term: 0.35,
            },
        )
        .unwrap();
        let p = pad(&d, "2");
        // Outer edge 0.8 + 0.3 = 1.1; inner edge 0.8 - 0.35 - 0.1 = 0.35; length 0.75.
        assert!((p.size[0].mm64() - 0.75).abs() < TOL);
        assert!((p.pos[0].mm64() - 0.725).abs() < TOL);
        assert!((p.size[1].mm64() - 0.9).abs() < TOL);
    }

    #[test]
    fn invalid_inputs_are_errors() {
        let bad: Vec<(&str, Result<FootprintDef, String>)> = vec![
            ("empty name", generate("  ", &Package::Sot23 { pins: 3 })),
            (
                "chip zero body",
                generate(
                    "R",
                    &Package::Chip {
                        body_l: 0.0,
                        body_w: 0.8,
                        height: 0.45,
                        term: 0.35,
                    },
                ),
            ),
            (
                "chip terminal too long",
                generate(
                    "R",
                    &Package::Chip {
                        body_l: 1.6,
                        body_w: 0.8,
                        height: 0.45,
                        term: 0.8,
                    },
                ),
            ),
            (
                "soic odd pins",
                generate(
                    "S",
                    &Package::Soic {
                        pins: 7,
                        pitch: 1.27,
                        span: 6.0,
                        body_w: 3.9,
                        body_l: 4.9,
                        height: 1.75,
                    },
                ),
            ),
            (
                "soic zero pitch",
                generate(
                    "S",
                    &Package::Soic {
                        pins: 8,
                        pitch: 0.0,
                        span: 6.0,
                        body_w: 3.9,
                        body_l: 4.9,
                        height: 1.75,
                    },
                ),
            ),
            (
                "soic span under body",
                generate(
                    "S",
                    &Package::Soic {
                        pins: 8,
                        pitch: 1.27,
                        span: 3.0,
                        body_w: 3.9,
                        body_l: 4.9,
                        height: 1.75,
                    },
                ),
            ),
            (
                "qfp 42 pins",
                generate(
                    "Q",
                    &Package::Qfp {
                        pins: 42,
                        pitch: 0.8,
                        span: 12.0,
                        body: 10.0,
                        height: 1.4,
                    },
                ),
            ),
            (
                "qfp span under body",
                generate(
                    "Q",
                    &Package::Qfp {
                        pins: 44,
                        pitch: 0.8,
                        span: 9.0,
                        body: 10.0,
                        height: 1.4,
                    },
                ),
            ),
            (
                "qfn 18 pins",
                generate(
                    "N",
                    &Package::Qfn {
                        pins: 18,
                        pitch: 0.5,
                        body: 4.0,
                        pad_l: 0.8,
                        pad_w: 0.25,
                        epad: 0.0,
                        dual: false,
                        height: 0.8,
                    },
                ),
            ),
            (
                "qfn pad wider than pitch",
                generate(
                    "N",
                    &Package::Qfn {
                        pins: 16,
                        pitch: 0.5,
                        body: 4.0,
                        pad_l: 0.8,
                        pad_w: 0.5,
                        epad: 0.0,
                        dual: false,
                        height: 0.8,
                    },
                ),
            ),
            (
                "qfn exposed pad too big",
                generate(
                    "N",
                    &Package::Qfn {
                        pins: 16,
                        pitch: 0.65,
                        body: 4.0,
                        pad_l: 0.8,
                        pad_w: 0.35,
                        epad: 3.0,
                        dual: false,
                        height: 0.8,
                    },
                ),
            ),
            (
                "dip odd pins",
                generate(
                    "U",
                    &Package::Dip {
                        pins: 7,
                        pitch: 2.54,
                        row: 7.62,
                        drill: 0.8,
                        pad: 1.6,
                    },
                ),
            ),
            (
                "dip pad under drill",
                generate(
                    "U",
                    &Package::Dip {
                        pins: 8,
                        pitch: 2.54,
                        row: 7.62,
                        drill: 1.6,
                        pad: 1.6,
                    },
                ),
            ),
            (
                "header pad over pitch",
                generate(
                    "J",
                    &Package::Header {
                        rows: 1,
                        cols: 4,
                        pitch: 2.54,
                        drill: 1.0,
                        pad: 2.6,
                    },
                ),
            ),
            (
                "header no pins",
                generate(
                    "J",
                    &Package::Header {
                        rows: 0,
                        cols: 4,
                        pitch: 2.54,
                        drill: 1.0,
                        pad: 1.7,
                    },
                ),
            ),
            (
                "bga 21 rows",
                generate(
                    "B",
                    &Package::Bga {
                        rows: 21,
                        cols: 2,
                        pitch: 0.5,
                        ball: 0.25,
                        body: 10.0,
                        height: 1.0,
                    },
                ),
            ),
            (
                "bga ball over pitch",
                generate(
                    "B",
                    &Package::Bga {
                        rows: 4,
                        cols: 4,
                        pitch: 0.5,
                        ball: 0.5,
                        body: 6.0,
                        height: 1.0,
                    },
                ),
            ),
            (
                "bga body too small",
                generate(
                    "B",
                    &Package::Bga {
                        rows: 8,
                        cols: 8,
                        pitch: 0.8,
                        ball: 0.4,
                        body: 6.5,
                        height: 1.0,
                    },
                ),
            ),
            ("sot23 four pins", generate("T", &Package::Sot23 { pins: 4 })),
        ];
        for (what, r) in bad {
            assert!(r.is_err(), "{what} should be an error");
            assert!(!r.unwrap_err().is_empty(), "{what}: empty message");
        }
    }

    #[test]
    fn presets_generate_and_round_trip() {
        let presets = presets();
        let mut names: Vec<&str> = presets.iter().map(|(n, _)| *n).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), presets.len(), "preset names are unique");
        let builtin: Vec<String> = crate::model::builtin_footprints().into_iter().map(|d| d.name).collect();
        for (name, pkg) in &presets {
            assert!(!builtin.iter().any(|b| b == name), "{name} clashes with a built-in footprint");
            let d = generate(name, pkg).unwrap_or_else(|e| panic!("{name}: {e}"));
            let json = serde_json::to_string(&d).unwrap();
            let back: FootprintDef = serde_json::from_str(&json).unwrap();
            assert_eq!(back, d, "{name} round trip");
            let pjson = serde_json::to_string(pkg).unwrap();
            let pback: Package = serde_json::from_str(&pjson).unwrap();
            assert_eq!(&pback, pkg, "{name} package round trip");
        }
        assert!(presets.iter().any(|(n, _)| *n == "SOIC-8") && presets.iter().any(|(n, _)| *n == "BGA-64-0.8"));
    }

    #[test]
    fn sot23_layouts() {
        let d6 = generate("T", &Package::Sot23 { pins: 6 }).unwrap();
        assert_eq!(centre(pad(&d6, "1")).1, centre(pad(&d6, "3")).1);
        assert!(centre(pad(&d6, "4")).1 < 0.0 && centre(pad(&d6, "6")).0 < 0.0);
        let d3 = generate("T", &Package::Sot23 { pins: 3 }).unwrap();
        assert!(centre(pad(&d3, "3")).1 < 0.0 && centre(pad(&d3, "3")).0 == 0.0);
    }
}
