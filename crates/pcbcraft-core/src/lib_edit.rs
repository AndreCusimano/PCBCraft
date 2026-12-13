//! Library editing operations: edits on symbol and footprint definitions and
//! components, independent of any editor window; validation. The MCP tools in `app/mcp_libedit.rs`
//! and, later, the editor windows call these functions.
//!
//! Conventions: symbol geometry is in sheet units (1 unit = 10 mil) and pins sit on a 10-unit grid;
//! footprint geometry is in nanometres (`Pt`). Pin directions and array directions are 0 = +x,
//! 1 = +y, 2 = -x, 3 = -y (y grows downwards on screen). A pin's direction is the direction from its
//! tip towards the body, so a pin with direction 0 sticks out of the left side of the symbol.

use crate::library::{BuyLink, LibComponent, Library};
use crate::model::{
    builtin_footprint, builtin_symbol, FootprintDef, FpGraphic, Layer, PadDef, PadLayers, PadShape, PadStack, PinDef, PinType, SymGraphic, SymbolDef, TextAlign,
};
use crate::units::{Nm, Pt, NM_PER_MM};

/// Pins and their connection points sit on multiples of this many sheet units.
pub const GRID_UNITS: f32 = 10.0;

/// Unit steps of the four directions (0 = +x, 1 = +y, 2 = -x, 3 = -y).
const DIR_STEP: [(i64, i64); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

fn pin_index(def: &SymbolDef, number: &str) -> Option<usize> {
    def.pins.iter().position(|p| p.number == number)
}

fn pad_index(def: &FootprintDef, number: &str) -> Option<usize> {
    def.pads.iter().position(|p| p.number == number)
}

// ---------------------------------------------------------------- symbols

fn check_pin(pin: &PinDef) -> Result<(), String> {
    if pin.number.trim().is_empty() {
        return Err("A pin needs a number".into());
    }
    if pin.dir > 3 {
        return Err(format!("Pin {}: direction must be 0..3 (0 = +x, 1 = +y, 2 = -x, 3 = -y)", pin.number));
    }
    Ok(())
}

/// Adds a pin. Refuses a pin number that the symbol already has.
pub fn add_pin(def: &mut SymbolDef, pin: PinDef) -> Result<(), String> {
    check_pin(&pin)?;
    if pin_index(def, &pin.number).is_some() {
        return Err(format!("Pin {} already exists", pin.number));
    }
    def.pins.push(pin);
    Ok(())
}

pub fn remove_pin(def: &mut SymbolDef, number: &str) -> Result<(), String> {
    let i = pin_index(def, number).ok_or_else(|| format!("No pin {number}"))?;
    def.pins.remove(i);
    Ok(())
}

/// Sort key that walks the sides of a symbol counter-clockwise on screen: the left side from top to
/// bottom, the bottom side from left to right, the right side from bottom to top, the top side from
/// right to left. A pin belongs to the side it sticks out of (the side opposite its direction).
fn ccw_key(p: &PinDef) -> (u8, f32) {
    let [x, y] = p.pos;
    match p.dir {
        0 => (0, y),  // left side, top to bottom
        3 => (1, x),  // bottom side, left to right
        2 => (2, -y), // right side, bottom to top
        _ => (3, -x), // top side, right to left
    }
}

/// Renumbers pins 1..n. `by_position` = false numbers them in their current list order. `true`
/// numbers them counter-clockwise by position (see `ccw_key`): left side top to bottom, then the
/// bottom side left to right, the right side bottom to top, the top side right to left. Ties keep
/// the list order. The list order itself does not change.
pub fn renumber_pins(def: &mut SymbolDef, by_position: bool) {
    if !by_position {
        for (i, p) in def.pins.iter_mut().enumerate() {
            p.number = (i + 1).to_string();
        }
        return;
    }
    let mut order: Vec<usize> = (0..def.pins.len()).collect();
    order.sort_by(|&a, &b| {
        let (ka, kb) = (ccw_key(&def.pins[a]), ccw_key(&def.pins[b]));
        ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(a.cmp(&b))
    });
    for (n, i) in order.into_iter().enumerate() {
        def.pins[i].number = (n + 1).to_string();
    }
}

fn off_grid(v: f32) -> bool {
    let u = v / GRID_UNITS;
    (u - u.round()).abs() > 1e-4
}

/// Where the drawn end of a pin is (its tip moved `len` towards the body).
fn pin_end(p: &PinDef) -> [f32; 2] {
    let (dx, dy) = DIR_STEP[(p.dir & 3) as usize];
    [p.pos[0] + dx as f32 * p.len, p.pos[1] + dy as f32 * p.len]
}

/// Problems of a symbol, in words; an empty list means it is valid. Checks: a name, a reference
/// prefix (not needed for power objects), a number on every pin, no duplicate numbers, valid
/// directions, pin tips on the 10-unit grid, and a bounding box that contains every pin tip.
pub fn validate_symbol(def: &SymbolDef) -> Vec<String> {
    let mut out = vec![];
    if def.name.trim().is_empty() {
        out.push("The symbol has no name".to_string());
    }
    if def.power.is_none() && def.prefix.trim().is_empty() {
        out.push(format!("{}: no reference prefix (R, C, U, ...)", def.name));
    }
    let [min, max] = def.bbox;
    if min[0] > max[0] || min[1] > max[1] {
        out.push("The bounding box is inverted (min is larger than max)".to_string());
    }
    for (i, p) in def.pins.iter().enumerate() {
        let n = i + 1;
        if p.number.trim().is_empty() {
            out.push(format!("Pin {n} has no number"));
        } else if def.pins[..i].iter().any(|q| q.number == p.number) {
            out.push(format!("Pin number {} is used by more than one pin", p.number));
        }
        if p.dir > 3 {
            out.push(format!("Pin {}: direction {} is not 0..3", p.number, p.dir));
        }
        if off_grid(p.pos[0]) || off_grid(p.pos[1]) {
            out.push(format!("Pin {}: tip ({}, {}) is off the 10-unit grid", p.number, p.pos[0], p.pos[1]));
        }
        let [x, y] = p.pos;
        if x < min[0] || x > max[0] || y < min[1] || y > max[1] {
            out.push(format!("Pin {}: tip ({}, {}) lies outside the bounding box", p.number, x, y));
        }
    }
    out
}

/// Sets the bounding box to the graphics and pins: every graphic point (circles and arcs by their
/// full circle, text by its position) and both ends of every pin.
pub fn fit_bbox(def: &mut SymbolDef) {
    let mut pts: Vec<[f32; 2]> = vec![];
    for g in &def.graphics {
        pts.extend(crate::model::graphic_points(g));
    }
    for p in &def.pins {
        pts.push(p.pos);
        pts.push(pin_end(p));
    }
    if pts.is_empty() {
        def.bbox = [[0.0; 2]; 2];
        return;
    }
    let mut min = pts[0];
    let mut max = pts[0];
    for q in &pts[1..] {
        for k in 0..2 {
            min[k] = min[k].min(q[k]);
            max[k] = max[k].max(q[k]);
        }
    }
    def.bbox = [min, max];
}

/// Moves a pin's tip and sets its direction (0 = +x, 1 = +y, 2 = -x, 3 = -y). Does not check the
/// grid: `validate_symbol` reports pins that are off it.
pub fn move_pin(def: &mut SymbolDef, number: &str, pos: [f32; 2], dir: u8) -> Result<(), String> {
    if dir > 3 {
        return Err("Direction must be 0..3 (0 = +x, 1 = +y, 2 = -x, 3 = -y)".into());
    }
    let i = pin_index(def, number).ok_or_else(|| format!("No pin {number}"))?;
    let p = &mut def.pins[i];
    p.pos = pos;
    p.dir = dir;
    Ok(())
}

/// Changes a pin's name and/or type; `None` keeps the current value.
pub fn set_pin(def: &mut SymbolDef, number: &str, name: Option<&str>, ptype: Option<PinType>) -> Result<(), String> {
    let i = pin_index(def, number).ok_or_else(|| format!("No pin {number}"))?;
    let p = &mut def.pins[i];
    if let Some(n) = name {
        p.name = n.to_string();
        p.show_name = !n.is_empty();
    }
    if let Some(t) = ptype {
        p.ptype = t;
    }
    Ok(())
}

pub fn add_graphic(def: &mut SymbolDef, g: SymGraphic) -> usize {
    def.graphics.push(g);
    def.graphics.len() - 1
}

pub fn remove_graphic(def: &mut SymbolDef, index: usize) -> Result<(), String> {
    if index >= def.graphics.len() {
        return Err(format!("No graphic {index}"));
    }
    def.graphics.remove(index);
    Ok(())
}

/// Half width of the body of `ic_symbol` (the built-in Integrated Circuit has 30 units).
const IC_HALF_W: f32 = 30.0;
/// Distance of the pin tips from the centre line (built-in: 40 units).
const IC_TIP_X: f32 = 40.0;
/// Spacing of pins on one side (built-in: 20 units).
const IC_PITCH: f32 = 20.0;
/// Drawn length of a pin (built-in: 10 units).
const IC_PIN_LEN: f32 = 10.0;

/// A new symbol with `pins` pins as a rectangular IC body (left/right sides), for quick part creation.
///
/// The first `ceil(n/2)` pins go on the left, numbered as given, top to bottom; the rest go on the
/// right, bottom to top, as in the built-in Integrated Circuit. Pins are 20 units apart, with 10-unit
/// pin lines, and the body is 60 units wide and `max(20, 10 * pins per side)` units high, so 8 pins
/// give the built-in shape exactly. Each named pin gets a text graphic inside the body: left
/// names start at the left inner edge, right names are centred 18 units from the centre line (an
/// approximation, long names can cross the body edge). Both numbers and names are flagged to show.
/// The bounding box is fitted. The reference prefix is "U".
pub fn ic_symbol(name: &str, pins: &[(String, String, PinType)]) -> SymbolDef {
    let left_n = pins.len().div_ceil(2);
    let right_n = pins.len() - left_n;
    let per_side = left_n.max(right_n) as f32;
    let half_h = (10.0 * per_side).max(20.0);
    let mut graphics = vec![SymGraphic::Polygon {
        pts: vec![[-IC_HALF_W, -half_h], [IC_HALF_W, -half_h], [IC_HALF_W, half_h], [-IC_HALF_W, half_h]],
        filled: true,
        style: Default::default(),
    }];
    let mut out_pins = Vec::with_capacity(pins.len());
    for (i, (number, pname, ptype)) in pins.iter().enumerate() {
        let left = i < left_n;
        let (j, side_n) = if left { (i, left_n) } else { (i - left_n, right_n) };
        // Pins on a side are centred on the centre line; left pins run down, right pins run up.
        let spread = 10.0 * (side_n as f32 - 1.0);
        let y = if left { -spread + IC_PITCH * j as f32 } else { spread - IC_PITCH * j as f32 };
        let x = if left { -IC_TIP_X } else { IC_TIP_X };
        out_pins.push(PinDef {
            number: number.clone(),
            name: pname.clone(),
            ptype: *ptype,
            pos: [x, y],
            len: IC_PIN_LEN,
            dir: if left { 0 } else { 2 },
            show_number: true,
            show_name: true,
            part: 0,
        });
        if !pname.is_empty() {
            let (pos, align) = if left {
                ([-IC_HALF_W + 2.0, y], TextAlign::LeftCenter)
            } else {
                ([IC_HALF_W - 12.0, y], TextAlign::CenterCenter)
            };
            graphics.push(SymGraphic::Text {
                pos,
                text: pname.clone(),
                size: 7.0,
                align,
                style: None,
                part: 0,
                rot: 0,
                upright: false,
            });
        }
    }
    let mut def = SymbolDef {
        name: name.into(),
        description: String::new(),
        prefix: "U".into(),
        default_value: name.into(),
        power: None,
        parts: 1,
        bbox: [[0.0; 2]; 2],
        pins: out_pins,
        graphics,
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    };
    fit_bbox(&mut def);
    def
}

/// The library's own copy of symbol `name`. A symbol that only exists as a built-in is copied into
/// the library first, so that the edit does not change the built-in one.
pub fn library_symbol_mut<'a>(lib: &'a mut Library, name: &str) -> Result<&'a mut SymbolDef, String> {
    let i = match lib.symbols.iter().position(|d| d.name == name) {
        Some(i) => i,
        None => {
            let d = builtin_symbol(name).ok_or_else(|| format!("No symbol called {name}"))?;
            lib.symbols.push(d);
            lib.symbols.len() - 1
        }
    };
    Ok(&mut lib.symbols[i])
}

// ---------------------------------------------------------------- footprints

fn check_new_pad(def: &FootprintDef, pad: &PadDef) -> Result<(), String> {
    if pad.number.trim().is_empty() {
        return Err("A pad needs a number".into());
    }
    if pad_index(def, &pad.number).is_some() {
        return Err(format!("Pad {} already exists", pad.number));
    }
    if pad.size[0].0 <= 0 || pad.size[1].0 <= 0 {
        return Err(format!("Pad {}: size must be positive", pad.number));
    }
    Ok(())
}

/// Adds a pad. Refuses a pad number that the footprint already has.
pub fn add_pad(def: &mut FootprintDef, pad: PadDef) -> Result<(), String> {
    check_new_pad(def, &pad)?;
    def.pads.push(pad);
    Ok(())
}

pub fn remove_pad(def: &mut FootprintDef, number: &str) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    def.pads.remove(i);
    Ok(())
}

pub fn move_pad(def: &mut FootprintDef, number: &str, pos: Pt) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    def.pads[i].pos = pos;
    Ok(())
}

/// Changes the given properties of a pad; `None` keeps the current value.
pub fn set_pad(
    def: &mut FootprintDef,
    number: &str,
    size: Option<[Nm; 2]>,
    shape: Option<PadShape>,
    hole: Option<Nm>,
    layers: Option<PadLayers>,
) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    let p = &mut def.pads[i];
    if let Some(s) = size {
        if s[0].0 <= 0 || s[1].0 <= 0 {
            return Err(format!("Pad {number}: size must be positive"));
        }
        p.size = s;
    }
    if let Some(s) = shape {
        p.shape = s;
    }
    if let Some(h) = hole {
        p.hole = h;
    }
    if let Some(l) = layers {
        p.layers = l;
    }
    Ok(())
}

/// Sets (`Some`) or removes (`None`) the pad stack of pad `number`: the shapes of its inner and
/// bottom copper. The stack is checked (positive sizes) and stored as given.
pub fn set_pad_stack(def: &mut FootprintDef, number: &str, stack: Option<PadStack>) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    if let Some(s) = &stack {
        for (what, size) in [("inner", s.inner.1), ("bottom", s.bottom.1)] {
            if size[0].0 <= 0 || size[1].0 <= 0 {
                return Err(format!("Pad {number}: {what} copper size must be positive"));
            }
        }
    }
    def.pads[i].stack = stack;
    Ok(())
}

/// Sets the custom outline of pad `number`: points relative to the pad centre, before the pad's
/// rotation. An empty list removes the outline (the pad's shape and size are used again). A
/// non-empty outline needs at least three points.
pub fn set_pad_custom(def: &mut FootprintDef, number: &str, outline: Vec<Pt>) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    if !outline.is_empty() && outline.len() < 3 {
        return Err(format!("Pad {number}: a custom outline needs at least 3 points"));
    }
    def.pads[i].custom = outline;
    Ok(())
}

/// Axis-aligned bounds (min, max) of a pad in nanometres. A rotated pad takes the bounds of its
/// rotated rectangle; a round pad is a circle of diameter `size[0]`.
fn pad_bounds(p: &PadDef) -> ([f64; 2], [f64; 2]) {
    let (cx, cy) = (p.pos[0].0 as f64, p.pos[1].0 as f64);
    let (ex, ey) = if p.shape == PadShape::Round {
        let r = p.size[0].0 as f64 / 2.0;
        (r, r)
    } else {
        let (hw, hh) = (p.size[0].0 as f64 / 2.0, p.size[1].0 as f64 / 2.0);
        let (s, c) = (p.rot_deg as f64).to_radians().sin_cos();
        (hw * c.abs() + hh * s.abs(), hw * s.abs() + hh * c.abs())
    };
    ([cx - ex, cy - ey], [cx + ex, cy + ey])
}

fn nm2(p: Pt) -> [f64; 2] {
    [p[0].0 as f64, p[1].0 as f64]
}

/// Bounds of every pad and graphic (arcs and circles by their full circle, line widths ignored).
pub fn footprint_bounds(def: &FootprintDef) -> Option<([f64; 2], [f64; 2])> {
    let mut boxes: Vec<([f64; 2], [f64; 2])> = def.pads.iter().map(pad_bounds).collect();
    for g in &def.graphics {
        match g {
            FpGraphic::Rect { a, b, .. } | FpGraphic::Line { a, b, .. } => {
                let (a, b) = (nm2(*a), nm2(*b));
                boxes.push(([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]));
            }
            FpGraphic::Circle { c, r, .. } | FpGraphic::Arc { c, r, .. } => {
                let (c, r) = (nm2(*c), r.0 as f64);
                boxes.push(([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]));
            }
        }
    }
    boxes
        .into_iter()
        .reduce(|(a0, a1), (b0, b1)| ([a0[0].min(b0[0]), a0[1].min(b0[1])], [a1[0].max(b1[0]), a1[1].max(b1[1])]))
}

/// Sets the courtyard to the bounds of the pads and graphics, grown by `margin_mm` on each side.
/// Leaves the courtyard alone when the footprint has nothing to bound.
/// The courtyard is drawn: the box is a rectangle on the top courtyard layer (the old courtyard drawing, if any, is
/// replaced), and `FootprintDef::courtyard_box` reads it, so DRC, placement and 3D follow it.
pub fn recompute_courtyard(def: &mut FootprintDef, margin_mm: f64) {
    let is_court = |g: &FpGraphic| matches!(g.layer(), Layer::CourtyardTop | Layer::CourtyardBottom);
    // The bounds of the pads and of everything else drawn, not of the courtyard itself.
    let mut bare = def.clone();
    bare.graphics.retain(|g| !is_court(g));
    let Some((lo, hi)) = footprint_bounds(&bare) else { return };
    let m = margin_mm * NM_PER_MM;
    let pt = |x: f64, y: f64| [Nm(x.round() as i64), Nm(y.round() as i64)];
    let (a, b) = (pt(lo[0] - m, lo[1] - m), pt(hi[0] + m, hi[1] + m));
    def.graphics.retain(|g| !is_court(g));
    def.graphics.push(FpGraphic::Rect {
        layer: Layer::CourtyardTop,
        a,
        b,
        width: Nm::from_mm(0.05),
        r: Nm::ZERO,
    });
    def.courtyard = [a, b];
}

/// Whether two pad boxes share an area (touching edges do not count).
fn boxes_overlap(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> bool {
    a.0[0] < b.1[0] && b.0[0] < a.1[0] && a.0[1] < b.1[1] && b.0[1] < a.1[1]
}

/// Whether the segment a-b has a stretch of positive length inside the open box (touching an edge
/// does not count). Liang-Barsky clipping.
fn segment_hits_box(a: [f64; 2], b: [f64; 2], bx: ([f64; 2], [f64; 2])) -> bool {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for k in 0..2 {
        let d = b[k] - a[k];
        let (lo, hi) = (bx.0[k], bx.1[k]);
        if d == 0.0 {
            if !(a[k] > lo && a[k] < hi) {
                return false;
            }
            continue;
        }
        let (mut ta, mut tb) = ((lo - a[k]) / d, (hi - a[k]) / d);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
        if t0 >= t1 {
            return false;
        }
    }
    true
}

/// Problems of a footprint, in words; an empty list means it is valid. Checks: a number on every
/// pad, no duplicate numbers, positive sizes, holes smaller than the pad, no overlap between pads
/// with different numbers (rotated and round pads are checked by their bounding box, so a diagonal
/// near-miss can be reported), and no silkscreen line (top or bottom overlay) through a pad.
pub fn validate_footprint(def: &FootprintDef) -> Vec<String> {
    let mut out = vec![];
    for (i, p) in def.pads.iter().enumerate() {
        if p.number.trim().is_empty() {
            out.push(format!("Pad {} has no number", i + 1));
        } else if def.pads[..i].iter().any(|q| q.number == p.number) {
            out.push(format!("Pad number {} is used by more than one pad", p.number));
        }
        if p.size[0].0 <= 0 || p.size[1].0 <= 0 {
            out.push(format!("Pad {}: size must be positive", p.number));
        }
        let smaller = p.size[0].min(p.size[1]);
        if p.hole.0 > 0 && p.hole >= smaller {
            out.push(format!(
                "Pad {}: hole {} mm is not smaller than the pad ({} mm)",
                p.number,
                p.hole.mm(),
                smaller.mm()
            ));
        }
    }
    let bounds: Vec<_> = def.pads.iter().map(pad_bounds).collect();
    for i in 0..def.pads.len() {
        for j in i + 1..def.pads.len() {
            let (a, b) = (&def.pads[i], &def.pads[j]);
            if a.number != b.number && boxes_overlap(bounds[i], bounds[j]) {
                out.push(format!("Pads {} and {} overlap", a.number, b.number));
            }
        }
    }
    for g in &def.graphics {
        if let FpGraphic::Line { layer, a, b, .. } = g {
            if !matches!(*layer, Layer::TopOverlay | Layer::BottomOverlay) {
                continue;
            }
            for (i, p) in def.pads.iter().enumerate() {
                if segment_hits_box(nm2(*a), nm2(*b), bounds[i]) {
                    out.push(format!("Silkscreen line crosses pad {}", p.number));
                }
            }
        }
    }
    out
}

/// Adds a row or column of pads: pad `start` at the template's position, then `count - 1` more,
/// each `pitch` further along `dir`, numbered `start + 1`, `start + 2`, ... The template gives the
/// size, shape, hole, layers and rotation; its own number is ignored. Refuses (and adds nothing)
/// when a number of the array already exists.
pub fn pad_array(def: &mut FootprintDef, start: u32, count: usize, pitch: Nm, dir: u8, template: &PadDef) -> Result<(), String> {
    if dir > 3 {
        return Err("Direction must be 0..3 (0 = +x, 1 = +y, 2 = -x, 3 = -y)".into());
    }
    if count == 0 {
        return Err("An array needs at least one pad".into());
    }
    let (dx, dy) = DIR_STEP[dir as usize];
    let mut new = Vec::with_capacity(count);
    for i in 0..count {
        let number = start.checked_add(i as u32).ok_or("Pad numbers overflow")?.to_string();
        let step = pitch.0 * i as i64;
        let mut pad = template.clone();
        pad.number = number;
        pad.pos = [Nm(template.pos[0].0 + dx * step), Nm(template.pos[1].0 + dy * step)];
        check_new_pad(def, &pad)?;
        new.push(pad);
    }
    def.pads.extend(new);
    Ok(())
}

/// The library's own copy of footprint `name` (copied from the built-in one when needed).
pub fn library_footprint_mut<'a>(lib: &'a mut Library, name: &str) -> Result<&'a mut FootprintDef, String> {
    let i = match lib.footprints.iter().position(|d| d.name == name) {
        Some(i) => i,
        None => {
            let d = builtin_footprint(name).ok_or_else(|| format!("No footprint called {name}"))?;
            lib.footprints.push(d);
            lib.footprints.len() - 1
        }
    };
    Ok(&mut lib.footprints[i])
}

// ---------------------------------------------------------------- components

/// Problems with the pin map of a component (empty when it is valid). Each symbol pin must exist in
/// the symbol, each pad in the component's first (default) footprint, and no pin may appear twice.
fn pin_map_problems(lib: &Library, comp: &LibComponent, map: &[(String, String)]) -> Vec<String> {
    if map.is_empty() {
        return vec![];
    }
    let Some(sym_name) = comp.symbol.as_deref() else {
        return vec!["The component has no symbol, so its pins cannot be mapped".into()];
    };
    let Some(sym) = lib.symbol(sym_name) else {
        return vec![format!("No symbol called {sym_name}")];
    };
    let Some(fp) = comp.footprints.first().and_then(|f| lib.footprint(f)) else {
        return vec!["The component has no footprint to map the pins to".into()];
    };
    let mut out = vec![];
    for (i, (pin, pad)) in map.iter().enumerate() {
        if !sym.pins.iter().any(|p| &p.number == pin) {
            out.push(format!("Symbol {sym_name} has no pin {pin}"));
        }
        if !fp.pads.iter().any(|p| &p.number == pad) {
            out.push(format!("Footprint {} has no pad {pad}", fp.name));
        }
        if map[..i].iter().any(|(p, _)| p == pin) {
            out.push(format!("Pin {pin} is mapped twice"));
        }
    }
    out
}

/// Sets the pin map of a component: pairs of (symbol pin, pad). Checked against the symbol and the
/// component's first footprint; an empty map means "each pad has the number of its pin".
pub fn set_pin_map(lib: &Library, comp: &mut LibComponent, map: Vec<(String, String)>) -> Result<(), String> {
    let problems = pin_map_problems(lib, comp, &map);
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    comp.pin_map = map;
    Ok(())
}

/// A pin map that connects every pin of `symbol` to a pad of `footprint`, in symbol pin order.
///
/// A pin whose number is also a pad number is mapped to that pad. A pin whose number has no pad is
/// mapped to a pad whose number equals the pin's name (case-insensitive, empty names never match),
/// if that pad is not already used. Pins that match nothing are left out, so they stay unconnected.
pub fn auto_pin_map(symbol: &SymbolDef, footprint: &FootprintDef) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for pin in &symbol.pins {
        if footprint.pads.iter().any(|p| p.number == pin.number) {
            out.push((pin.number.clone(), pin.number.clone()));
        }
    }
    for pin in &symbol.pins {
        if footprint.pads.iter().any(|p| p.number == pin.number) || pin.name.is_empty() {
            continue;
        }
        let taken = |pad: &str| out.iter().any(|(_, p)| p == pad);
        if let Some(pad) = footprint.pads.iter().find(|p| p.number.eq_ignore_ascii_case(&pin.name) && !taken(&p.number)) {
            out.push((pin.number.clone(), pad.number.clone()));
        }
    }
    // Keep the symbol's pin order.
    out.sort_by_key(|(pin, _)| symbol.pins.iter().position(|p| &p.number == pin).unwrap_or(usize::MAX));
    out
}

/// A component built from its parts, checked against the library and the built-ins: a new name,
/// a symbol (if any) and footprints that exist. The value comes from the symbol's default value.
/// The pin map starts empty. Nothing is added to the library.
pub fn build_component(lib: &Library, name: &str, symbol: Option<&str>, footprints: &[String], params: &[(String, String)]) -> Result<LibComponent, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("The component needs a name".into());
    }
    if lib.find(name).is_some() {
        return Err(format!("A component called {name} already exists"));
    }
    let value = match symbol {
        Some(s) => lib.symbol(s).ok_or_else(|| format!("No symbol called {s}"))?.default_value,
        None => String::new(),
    };
    for f in footprints {
        if lib.footprint(f).is_none() {
            return Err(format!("No footprint called {f}"));
        }
    }
    Ok(LibComponent {
        links: Vec::new(),
        name: name.into(),
        description: String::new(),
        symbol: symbol.map(str::to_string),
        footprints: footprints.to_vec(),
        pin_map: vec![],
        value,
        params: params.to_vec(),
        net_tie: false,
        pin_swap: vec![],
        gate_swap: false,
        component_type: String::new(),
        pin_maps: vec![],
        alt_symbols: vec![],
        symbol_alt: 0,
        buy_links: vec![],
    })
}

/// Adds a component made by `build_component` to the library (the caller saves the library).
pub fn new_component(lib: &mut Library, name: &str, symbol: Option<&str>, footprints: &[String], params: &[(String, String)]) -> Result<(), String> {
    let comp = build_component(lib, name, symbol, footprints, params)?;
    lib.items.push(comp);
    Ok(())
}

/// Problems of a library component, in words; an empty list means it is valid: a name, a symbol and
/// footprints that exist, and a pin map that fits them.
pub fn validate_component(lib: &Library, comp: &LibComponent) -> Vec<String> {
    let mut out = vec![];
    if comp.name.trim().is_empty() {
        out.push("The component has no name".to_string());
    }
    if let Some(s) = &comp.symbol {
        if lib.symbol(s).is_none() {
            out.push(format!("No symbol called {s}"));
        }
    }
    for f in &comp.footprints {
        if lib.footprint(f).is_none() {
            out.push(format!("No footprint called {f}"));
        }
    }
    out.extend(pin_map_problems(lib, comp, &comp.pin_map));
    out
}

// ---------------------------------------------------------------- names

/// Pin type from its name ("input", "output", "bidirectional" or "io", "passive", "power",
/// "open_collector", "open_emitter", "hiz" or "tristate").
pub fn pin_type_from_str(s: &str) -> Option<PinType> {
    Some(match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" | "io" => PinType::Bidirectional,
        "passive" => PinType::Passive,
        "power" => PinType::Power,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        "hiz" | "hi_z" | "tristate" => PinType::HiZ,
        _ => return None,
    })
}

pub fn pin_type_name(t: PinType) -> &'static str {
    match t {
        PinType::Input => "input",
        PinType::Output => "output",
        PinType::Bidirectional => "bidirectional",
        PinType::Passive => "passive",
        PinType::Power => "power",
        PinType::OpenCollector => "open_collector",
        PinType::OpenEmitter => "open_emitter",
        PinType::HiZ => "hiz",
    }
}

/// Pad shape from its name: "rect", "round", "slot" (or "oval"), "custom". "roundrect" is a rectangle
/// with a corner radius (see `corner_radius_for`).
pub fn pad_shape_from_str(s: &str) -> Option<PadShape> {
    Some(match s.trim().to_ascii_lowercase().as_str() {
        "rect" | "rectangle" | "square" | "roundrect" | "round_rect" => PadShape::Rect,
        "round" | "circle" => PadShape::Round,
        "slot" | "oval" => PadShape::Slot,
        "custom" => PadShape::Custom,
        _ => return None,
    })
}

/// Corner radius for a pad named `shape_name`: a "roundrect" takes `ratio_pct` percent of the shorter
/// side of `size`; every other shape has none.
pub fn corner_radius_for(shape_name: &str, ratio_pct: u8, size: [Nm; 2]) -> Nm {
    let round = matches!(shape_name.trim().to_ascii_lowercase().as_str(), "roundrect" | "round_rect");
    if !round {
        return Nm::ZERO;
    }
    Nm((size[0].0.min(size[1].0) as f64 * ratio_pct.min(100) as f64 / 100.0).round() as i64)
}

/// Sets the corner radius of a pad (rectangle and custom outlines).
pub fn set_pad_corner(def: &mut FootprintDef, number: &str, radius: Nm) -> Result<(), String> {
    let i = pad_index(def, number).ok_or_else(|| format!("No pad {number}"))?;
    def.pads[i].corner_radius = Nm(radius.0.max(0));
    Ok(())
}

/// Pad layers from their name ("top", "bottom", "through").
pub fn pad_layers_from_str(s: &str) -> Option<PadLayers> {
    Some(match s.trim().to_ascii_lowercase().as_str() {
        "top" => PadLayers::Top,
        "bottom" => PadLayers::Bottom,
        "through" | "multilayer" => PadLayers::Through,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_footprints, builtin_symbols};
    use std::path::PathBuf;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pin(number: &str, pos: [f32; 2], dir: u8) -> PinDef {
        PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir,
            show_number: true,
            show_name: false,
            part: 0,
        }
    }

    fn sym_with(pins: Vec<PinDef>) -> SymbolDef {
        SymbolDef {
            name: "Test".into(),
            description: String::new(),
            prefix: "X".into(),
            default_value: String::new(),
            power: None,
            parts: 1,
            bbox: [[-40.0, -40.0], [40.0, 40.0]],
            pins,
            graphics: vec![],
            part_offsets: vec![],
            alt0_name: String::new(),
            alternates: vec![],
            line_color: None,
            show_name_off: false,
            icon: Default::default(),
        }
    }

    fn pad(number: &str, x: f64, y: f64, w: f64, h: f64) -> PadDef {
        PadDef {
            number: number.into(),
            pos: [mm(x), mm(y)],
            size: [mm(w), mm(h)],
            shape: PadShape::Rect,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    fn fp_with(pads: Vec<PadDef>, graphics: Vec<FpGraphic>) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: "TEST".into(),
            description: String::new(),
            prefix: "X".into(),
            pads,
            graphics,
            courtyard: [[Nm::ZERO; 2]; 2],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        }
    }

    fn empty_lib() -> Library {
        Library {
            dir: PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    fn ic8() -> SymbolDef {
        let pins: Vec<(String, String, PinType)> = (1..=8).map(|i| (i.to_string(), String::new(), PinType::Passive)).collect();
        ic_symbol("IC8", &pins)
    }

    // ---- symbols

    #[test]
    fn add_pin_refuses_a_duplicate_number() {
        let mut s = sym_with(vec![pin("1", [-40.0, 0.0], 0)]);
        assert!(add_pin(&mut s, pin("1", [40.0, 0.0], 2)).is_err());
        assert_eq!(s.pins.len(), 1);
        add_pin(&mut s, pin("2", [40.0, 0.0], 2)).unwrap();
        assert_eq!(s.pins.len(), 2);
        assert!(add_pin(&mut s, pin("", [0.0, 0.0], 0)).is_err());
        assert!(add_pin(&mut s, pin("3", [0.0, 0.0], 4)).is_err());
    }

    #[test]
    fn remove_pin_and_its_errors() {
        let mut s = sym_with(vec![pin("1", [-40.0, 0.0], 0), pin("2", [40.0, 0.0], 2)]);
        remove_pin(&mut s, "1").unwrap();
        assert_eq!(s.pins.iter().map(|p| p.number.as_str()).collect::<Vec<_>>(), ["2"]);
        assert_eq!(remove_pin(&mut s, "1"), Err("No pin 1".into()));
    }

    #[test]
    fn renumber_by_order_numbers_the_list() {
        let mut s = sym_with(vec![pin("7", [0.0, 0.0], 0), pin("7", [0.0, 0.0], 0), pin("x", [0.0, 0.0], 0)]);
        renumber_pins(&mut s, false);
        assert_eq!(s.pins.iter().map(|p| p.number.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
    }

    #[test]
    fn renumber_by_position_is_counter_clockwise_and_matches_the_builtin_ic() {
        // Scramble the numbers of the built-in IC, then renumber by position: the original numbers come back.
        let original = builtin_symbol("Integrated Circuit").unwrap();
        let mut s = original.clone();
        for p in &mut s.pins {
            p.number = "0".into();
        }
        renumber_pins(&mut s, true);
        let got: Vec<&str> = s.pins.iter().map(|p| p.number.as_str()).collect();
        let want: Vec<&str> = original.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(got, want);
        // Pin 5 is the bottom right pin, pin 8 the top right pin.
        assert_eq!(s.pins[4].pos, [40.0, 30.0]);
        assert_eq!(s.pins[7].pos, [40.0, -30.0]);
    }

    #[test]
    fn renumber_by_position_walks_top_bottom_right_and_top() {
        // One pin on each side of a square: left (dir 0), bottom (dir 3), right (dir 2), top (dir 1).
        let mut s = sym_with(vec![
            pin("a", [40.0, 0.0], 2),  // right
            pin("b", [0.0, -40.0], 1), // top: tip above the body
            pin("c", [-40.0, 0.0], 0), // left
            pin("d", [0.0, 40.0], 3),  // bottom
        ]);
        renumber_pins(&mut s, true);
        assert_eq!(s.pins[2].number, "1"); // left
        assert_eq!(s.pins[3].number, "2"); // bottom
        assert_eq!(s.pins[0].number, "3"); // right
        assert_eq!(s.pins[1].number, "4"); // top
    }

    #[test]
    fn validation_of_a_good_symbol_and_every_builtin_is_clean() {
        assert!(validate_symbol(&ic8()).is_empty(), "{:?}", validate_symbol(&ic8()));
        for d in builtin_symbols() {
            assert!(validate_symbol(&d).is_empty(), "{}: {:?}", d.name, validate_symbol(&d));
        }
    }

    #[test]
    fn validation_catches_each_symbol_problem() {
        let has = |s: &SymbolDef, word: &str| validate_symbol(s).iter().any(|p| p.contains(word));
        let dup = sym_with(vec![pin("1", [-40.0, 0.0], 0), pin("1", [40.0, 0.0], 2)]);
        assert!(has(&dup, "used by more than one pin"));
        let off = sym_with(vec![pin("1", [-45.0, 0.0], 0)]);
        assert!(has(&off, "off the 10-unit grid"));
        let mut noname = sym_with(vec![]);
        noname.name = " ".into();
        assert!(has(&noname, "no name"));
        let mut noprefix = sym_with(vec![]);
        noprefix.prefix = String::new();
        assert!(has(&noprefix, "no reference prefix"));
        noprefix.power = Some(crate::model::PowerStyle::Ground);
        assert!(!has(&noprefix, "no reference prefix"));
        let mut small = sym_with(vec![pin("1", [-40.0, 0.0], 0)]);
        small.bbox = [[-20.0, -20.0], [20.0, 20.0]];
        assert!(has(&small, "outside the bounding box"));
        let nonum = sym_with(vec![pin("", [0.0, 0.0], 0)]);
        assert!(has(&nonum, "has no number"));
    }

    #[test]
    fn ic_symbol_of_8_pins_has_4_per_side_and_validates() {
        let s = ic8();
        let left: Vec<&PinDef> = s.pins.iter().filter(|p| p.dir == 0).collect();
        let right: Vec<&PinDef> = s.pins.iter().filter(|p| p.dir == 2).collect();
        assert_eq!((left.len(), right.len()), (4, 4));
        assert!(left.iter().all(|p| p.pos[0] == -40.0) && right.iter().all(|p| p.pos[0] == 40.0));
        assert_eq!(
            s.pins.iter().map(|p| p.pos).collect::<Vec<_>>(),
            builtin_symbol("Integrated Circuit").unwrap().pins.iter().map(|p| p.pos).collect::<Vec<_>>()
        );
        assert_eq!(s.bbox, [[-40.0, -40.0], [40.0, 40.0]]);
        assert!(validate_symbol(&s).is_empty());
        assert!(s.pins.iter().all(|p| p.show_number && p.show_name && p.len == 10.0));
    }

    #[test]
    fn ic_symbol_with_an_odd_count_puts_the_extra_pin_on_the_left() {
        let pins: Vec<(String, String, PinType)> = (1..=5).map(|i| (i.to_string(), format!("P{i}"), PinType::Input)).collect();
        let s = ic_symbol("IC5", &pins);
        assert_eq!(s.pins.iter().filter(|p| p.dir == 0).count(), 3);
        assert_eq!(s.pins.iter().filter(|p| p.dir == 2).count(), 2);
        assert_eq!(s.pins[0].pos, [-40.0, -20.0]);
        assert_eq!(s.pins[2].pos, [-40.0, 20.0]);
        assert_eq!(s.pins[3].pos, [40.0, 10.0]); // right side: bottom to top
        assert_eq!(s.pins[4].pos, [40.0, -10.0]);
        assert_eq!(s.bbox, [[-40.0, -30.0], [40.0, 30.0]]);
        assert!(validate_symbol(&s).is_empty(), "{:?}", validate_symbol(&s));
        // Names are drawn as text inside the body: 5 text graphics plus the body.
        assert_eq!(s.graphics.iter().filter(|g| matches!(g, SymGraphic::Text { .. })).count(), 5);
    }

    #[test]
    fn fit_bbox_covers_graphics_and_pin_ends() {
        let mut s = sym_with(vec![pin("1", [-40.0, 0.0], 0)]);
        s.graphics = vec![SymGraphic::Circle {
            c: [0.0, 0.0],
            r: 5.0,
            filled: false,
            style: Default::default(),
        }];
        fit_bbox(&mut s);
        assert_eq!(s.bbox, [[-40.0, -5.0], [5.0, 5.0]]);
        // Direction 0 puts the body towards +x, so the drawn end of a pin at x=0 is at x=10.
        let mut t = sym_with(vec![pin("1", [0.0, 0.0], 0)]);
        fit_bbox(&mut t);
        assert_eq!(t.bbox, [[0.0, 0.0], [10.0, 0.0]]);
        let mut empty = sym_with(vec![]);
        fit_bbox(&mut empty);
        assert_eq!(empty.bbox, [[0.0; 2]; 2]);
    }

    #[test]
    fn move_and_set_pin() {
        let mut s = sym_with(vec![pin("1", [-40.0, 0.0], 0)]);
        move_pin(&mut s, "1", [-40.0, 20.0], 2).unwrap();
        assert_eq!((s.pins[0].pos, s.pins[0].dir), ([-40.0, 20.0], 2));
        assert!(move_pin(&mut s, "2", [0.0, 0.0], 0).is_err());
        assert!(move_pin(&mut s, "1", [0.0, 0.0], 9).is_err());
        set_pin(&mut s, "1", Some("CLK"), Some(PinType::Input)).unwrap();
        assert_eq!((s.pins[0].name.as_str(), s.pins[0].ptype, s.pins[0].show_name), ("CLK", PinType::Input, true));
        set_pin(&mut s, "1", None, Some(PinType::Output)).unwrap();
        assert_eq!((s.pins[0].name.as_str(), s.pins[0].ptype), ("CLK", PinType::Output));
        assert!(set_pin(&mut s, "9", None, None).is_err());
    }

    #[test]
    fn graphics_add_and_remove() {
        let mut s = sym_with(vec![]);
        let i = add_graphic(
            &mut s,
            SymGraphic::Line {
                a: [0.0, 0.0],
                b: [10.0, 0.0],
                stroke: crate::model::SymStroke::Line,
                style: Default::default(),
            },
        );
        assert_eq!(i, 0);
        assert!(remove_graphic(&mut s, 1).is_err());
        remove_graphic(&mut s, 0).unwrap();
        assert!(s.graphics.is_empty());
    }

    #[test]
    fn library_symbol_copies_a_builtin_once() {
        let mut lib = empty_lib();
        library_symbol_mut(&mut lib, "Resistor").unwrap().prefix = "RX".into();
        assert_eq!(lib.symbols.len(), 1);
        assert_eq!(lib.symbol("Resistor").unwrap().prefix, "RX");
        assert_eq!(builtin_symbol("Resistor").unwrap().prefix, "R");
        assert!(library_symbol_mut(&mut lib, "Nope").is_err());
    }

    // ---- footprints

    #[test]
    fn add_pad_refuses_a_duplicate_and_remove_pad_works() {
        let mut f = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0)], vec![]);
        assert!(add_pad(&mut f, pad("1", 2.0, 0.0, 1.0, 1.0)).is_err());
        assert!(add_pad(&mut f, pad("2", 2.0, 0.0, 0.0, 1.0)).is_err());
        add_pad(&mut f, pad("2", 2.0, 0.0, 1.0, 1.0)).unwrap();
        assert_eq!(f.pads.len(), 2);
        remove_pad(&mut f, "2").unwrap();
        assert_eq!(f.pads.len(), 1);
        assert!(remove_pad(&mut f, "2").is_err());
    }

    #[test]
    fn pad_stack_and_custom_outline_are_set_and_checked() {
        let mut f = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0)], vec![]);
        let stack = PadStack {
            inner: (PadShape::Slot, [mm(1.6), mm(0.8)]),
            bottom: (PadShape::Round, [mm(1.2), mm(1.2)]),
            remove_unused_inner: true,
        };
        set_pad_stack(&mut f, "1", Some(stack)).unwrap();
        assert_eq!(f.pads[0].stack, Some(stack));
        assert!(set_pad_stack(&mut f, "9", None).is_err());
        let bad = PadStack {
            inner: (PadShape::Rect, [mm(0.0), mm(1.0)]),
            ..stack
        };
        assert!(set_pad_stack(&mut f, "1", Some(bad)).is_err());
        assert_eq!(f.pads[0].stack, Some(stack), "a refused stack changes nothing");
        set_pad_stack(&mut f, "1", None).unwrap();
        assert_eq!(f.pads[0].stack, None);

        let tri = vec![[mm(-0.5), mm(-0.5)], [mm(0.5), mm(-0.5)], [mm(0.0), mm(0.5)]];
        set_pad_custom(&mut f, "1", tri.clone()).unwrap();
        assert_eq!(f.pads[0].custom, tri);
        assert!(set_pad_custom(&mut f, "1", vec![[mm(0.0), mm(0.0)], [mm(1.0), mm(0.0)]]).is_err());
        assert_eq!(f.pads[0].custom, tri, "a two-point outline is refused");
        set_pad_custom(&mut f, "1", vec![]).unwrap();
        assert!(f.pads[0].custom.is_empty());
        assert!(set_pad_custom(&mut f, "9", tri).is_err());
    }

    #[test]
    fn move_pad_and_set_pad_change_only_what_is_given() {
        let mut f = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0)], vec![]);
        move_pad(&mut f, "1", [mm(3.0), mm(4.0)]).unwrap();
        assert_eq!(f.pads[0].pos, [mm(3.0), mm(4.0)]);
        set_pad(&mut f, "1", None, Some(PadShape::Slot), Some(mm(0.8)), None).unwrap();
        assert_eq!(f.pads[0].size, [mm(1.0), mm(1.0)]);
        assert_eq!(f.pads[0].shape, PadShape::Slot);
        assert_eq!(f.pads[0].hole, mm(0.8));
        assert_eq!(f.pads[0].layers, PadLayers::Top);
        set_pad(&mut f, "1", Some([mm(2.0), mm(1.5)]), None, None, Some(PadLayers::Through)).unwrap();
        assert_eq!((f.pads[0].size, f.pads[0].layers), ([mm(2.0), mm(1.5)], PadLayers::Through));
        assert!(set_pad(&mut f, "1", Some([mm(0.0), mm(1.0)]), None, None, None).is_err());
        assert!(move_pad(&mut f, "9", [Nm::ZERO, Nm::ZERO]).is_err());
    }

    #[test]
    fn every_builtin_footprint_validates_clean() {
        for d in builtin_footprints() {
            assert!(validate_footprint(&d).is_empty(), "{}: {:?}", d.name, validate_footprint(&d));
        }
    }

    #[test]
    fn validation_catches_each_footprint_problem() {
        let has = |f: &FootprintDef, word: &str| validate_footprint(f).iter().any(|p| p.contains(word));
        let dup = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0), pad("1", 3.0, 0.0, 1.0, 1.0)], vec![]);
        assert!(has(&dup, "used by more than one pad"));
        let mut hole = pad("1", 0.0, 0.0, 1.0, 1.0);
        hole.hole = mm(1.0);
        assert!(has(&fp_with(vec![hole], vec![]), "not smaller than the pad"));
        let overlap = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0), pad("2", 0.5, 0.0, 1.0, 1.0)], vec![]);
        assert!(has(&overlap, "Pads 1 and 2 overlap"));
        // Touching edges are not an overlap.
        let touch = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0), pad("2", 1.0, 0.0, 1.0, 1.0)], vec![]);
        assert!(validate_footprint(&touch).is_empty());
        let silk = FpGraphic::Line {
            layer: Layer::TopOverlay,
            a: [mm(-3.0), Nm::ZERO],
            b: [mm(3.0), Nm::ZERO],
            width: mm(0.2),
        };
        let through = fp_with(vec![pad("7", 0.0, 0.0, 1.0, 1.0)], vec![silk]);
        assert!(has(&through, "Silkscreen line crosses pad 7"));
        // A copper line on another layer is not silkscreen.
        let copper = FpGraphic::Line {
            layer: Layer::Top,
            a: [mm(-3.0), Nm::ZERO],
            b: [mm(3.0), Nm::ZERO],
            width: mm(0.2),
        };
        assert!(validate_footprint(&fp_with(vec![pad("7", 0.0, 0.0, 1.0, 1.0)], vec![copper])).is_empty());
        let zero = fp_with(vec![pad("1", 0.0, 0.0, 0.0, 1.0)], vec![]);
        assert!(has(&zero, "size must be positive"));
    }

    #[test]
    fn courtyard_is_the_bounds_of_pads_and_graphics_plus_margin() {
        let mut dip = builtin_footprint("DIP-8").unwrap();
        recompute_courtyard(&mut dip, 0.2);
        // Pads reach x = 3.81 + 0.8 = 4.61; silkscreen reaches y = 5.1.
        assert_eq!(dip.courtyard, [[Nm(-4_810_000), Nm(-5_300_000)], [Nm(4_810_000), Nm(5_300_000)]]);
        // The drawn courtyard is the box: it is what the rest of the app reads, and a second run changes nothing.
        assert_eq!(dip.courtyard_box(), dip.courtyard);
        let before = dip.clone();
        recompute_courtyard(&mut dip, 0.2);
        assert_eq!(dip.courtyard, before.courtyard);
        assert_eq!(dip.graphics.len(), before.graphics.len());
        let mut empty = fp_with(vec![], vec![]);
        empty.courtyard = [[Nm(1), Nm(2)], [Nm(3), Nm(4)]];
        recompute_courtyard(&mut empty, 0.5);
        assert_eq!(empty.courtyard, [[Nm(1), Nm(2)], [Nm(3), Nm(4)]]);
    }

    #[test]
    fn pad_array_numbers_and_places_the_pads() {
        let mut f = fp_with(vec![], vec![]);
        let t = pad("x", 1.0, 2.0, 0.6, 0.3);
        pad_array(&mut f, 1, 4, mm(0.5), 1, &t).unwrap();
        let got: Vec<(&str, [i64; 2])> = f.pads.iter().map(|p| (p.number.as_str(), [p.pos[0].0, p.pos[1].0])).collect();
        assert_eq!(
            got,
            vec![
                ("1", [1_000_000, 2_000_000]),
                ("2", [1_000_000, 2_500_000]),
                ("3", [1_000_000, 3_000_000]),
                ("4", [1_000_000, 3_500_000])
            ]
        );
        assert_eq!(f.pads[0].size, [mm(0.6), mm(0.3)]);
        // Direction 2 runs towards -x.
        let mut g = fp_with(vec![], vec![]);
        pad_array(&mut g, 10, 3, mm(1.0), 2, &t).unwrap();
        assert_eq!(
            g.pads.iter().map(|p| (p.number.as_str(), p.pos[0].0)).collect::<Vec<_>>(),
            [("10", 1_000_000), ("11", 0), ("12", -1_000_000)]
        );
    }

    #[test]
    fn pad_array_is_all_or_nothing() {
        let mut f = fp_with(vec![pad("3", 0.0, 0.0, 1.0, 1.0)], vec![]);
        let t = pad("x", 1.0, 0.0, 1.0, 1.0);
        assert!(pad_array(&mut f, 1, 4, mm(1.0), 0, &t).is_err());
        assert_eq!(f.pads.len(), 1);
        assert!(pad_array(&mut f, 5, 0, mm(1.0), 0, &t).is_err());
        assert!(pad_array(&mut f, 5, 2, mm(1.0), 7, &t).is_err());
        pad_array(&mut f, 4, 2, mm(1.0), 0, &t).unwrap();
        assert_eq!(f.pads.len(), 3);
    }

    // ---- components

    #[test]
    fn new_component_checks_names_symbol_and_footprints() {
        let mut lib = empty_lib();
        let fps = vec!["RES-0603".to_string()];
        let params = vec![("Tolerance".to_string(), "1%".to_string())];
        new_component(&mut lib, "MY_R", Some("Resistor"), &fps, &params).unwrap();
        let c = lib.component("MY_R").unwrap();
        assert_eq!(
            (c.symbol.as_deref(), c.footprints.clone(), c.value.as_str()),
            (Some("Resistor"), fps.clone(), "10k")
        );
        assert_eq!(c.params, params);
        assert!(
            new_component(&mut lib, "my_r", Some("Resistor"), &fps, &[]).is_err(),
            "names are case-insensitive"
        );
        assert!(new_component(&mut lib, "X1", Some("Nope"), &fps, &[]).unwrap_err().contains("No symbol"));
        assert!(new_component(&mut lib, "X2", Some("Resistor"), &["NOPE".to_string()], &[])
            .unwrap_err()
            .contains("No footprint"));
        assert!(new_component(&mut lib, "  ", None, &[], &[]).is_err());
        // Board-only parts have no symbol.
        new_component(&mut lib, "HOLE", None, &["HOLE-3.2".to_string()], &[]).unwrap();
        assert_eq!(lib.items.len(), 2);
    }

    #[test]
    fn auto_pin_map_uses_same_numbers_then_names() {
        // Same numbers: pins 1..3 match pads 1, 2; pin 3 has no pad 3.
        let s = sym_with(vec![pin("1", [0.0, 0.0], 0), pin("2", [0.0, 0.0], 0), pin("3", [0.0, 0.0], 0)]);
        let f = fp_with(vec![pad("1", 0.0, 0.0, 1.0, 1.0), pad("2", 2.0, 0.0, 1.0, 1.0)], vec![]);
        assert_eq!(
            auto_pin_map(&s, &f),
            vec![("1".to_string(), "1".to_string()), ("2".to_string(), "2".to_string())]
        );
        // Numbers differ: pin A1 (named "2") goes to pad 2 by its name; pin 2 has pad 2 by number and wins it.
        let mut a1 = pin("A1", [0.0, 0.0], 0);
        a1.name = "2".into();
        let s2 = sym_with(vec![a1.clone()]);
        let f2 = fp_with(vec![pad("2", 0.0, 0.0, 1.0, 1.0)], vec![]);
        assert_eq!(auto_pin_map(&s2, &f2), vec![("A1".to_string(), "2".to_string())]);
        let mut b = pin("B", [0.0, 0.0], 0);
        b.name = "2".into();
        let s3 = sym_with(vec![pin("2", [0.0, 0.0], 0), b]);
        assert_eq!(auto_pin_map(&s3, &f2), vec![("2".to_string(), "2".to_string())], "a pad is used once");
        // Names are matched without case; empty names never match.
        let mut lo = pin("Q", [0.0, 0.0], 0);
        lo.name = "gnd".into();
        let f3 = fp_with(vec![pad("GND", 0.0, 0.0, 1.0, 1.0)], vec![]);
        assert_eq!(auto_pin_map(&sym_with(vec![lo]), &f3), vec![("Q".to_string(), "GND".to_string())]);
        assert!(auto_pin_map(&sym_with(vec![pin("Q", [0.0, 0.0], 0)]), &f3).is_empty());
    }

    #[test]
    fn set_pin_map_validates_pins_and_pads() {
        let mut lib = empty_lib();
        lib.symbols.push(ic8());
        let mut comp = build_component(&lib, "U_TEST", Some("IC8"), &["DIP-8".to_string()], &[]).unwrap();
        set_pin_map(&lib, &mut comp, vec![("1".into(), "8".into()), ("2".into(), "7".into())]).unwrap();
        assert_eq!(comp.pin_map.len(), 2);
        assert!(set_pin_map(&lib, &mut comp, vec![("9".into(), "1".into())]).unwrap_err().contains("no pin 9"));
        assert!(set_pin_map(&lib, &mut comp, vec![("1".into(), "99".into())]).unwrap_err().contains("no pad 99"));
        assert!(set_pin_map(&lib, &mut comp, vec![("1".into(), "1".into()), ("1".into(), "2".into())])
            .unwrap_err()
            .contains("mapped twice"));
        // A failed map leaves the old one in place; an empty map clears it.
        assert_eq!(comp.pin_map.len(), 2);
        set_pin_map(&lib, &mut comp, vec![]).unwrap();
        assert!(comp.pin_map.is_empty());
        let mut board_only = build_component(&lib, "HOLE2", None, &["HOLE-3.2".to_string()], &[]).unwrap();
        assert!(set_pin_map(&lib, &mut board_only, vec![("1".into(), "1".into())]).is_err());
    }

    #[test]
    fn validate_component_reports_missing_parts() {
        let mut lib = empty_lib();
        lib.symbols.push(ic8());
        let good = build_component(&lib, "OK", Some("IC8"), &["DIP-8".to_string()], &[]).unwrap();
        assert!(validate_component(&lib, &good).is_empty());
        let mut bad = good.clone();
        bad.symbol = Some("Gone".into());
        bad.footprints.push("NOPE".into());
        bad.pin_map = vec![("1".into(), "1".into())];
        let problems = validate_component(&lib, &bad);
        assert!(problems.iter().any(|p| p.contains("No symbol called Gone")));
        assert!(problems.iter().any(|p| p.contains("No footprint called NOPE")));
        assert!(!problems.is_empty());
    }

    // ---- names

    #[test]
    fn pin_type_and_shape_names() {
        assert_eq!(pin_type_from_str("Open-Collector"), Some(PinType::OpenCollector));
        assert_eq!(pin_type_from_str("io"), Some(PinType::Bidirectional));
        assert_eq!(pin_type_from_str("nope"), None);
        for t in [
            PinType::Input,
            PinType::Output,
            PinType::Passive,
            PinType::Power,
            PinType::HiZ,
            PinType::OpenEmitter,
        ] {
            assert_eq!(pin_type_from_str(pin_type_name(t)), Some(t));
        }
        assert_eq!(pad_shape_from_str("roundrect"), Some(PadShape::Rect));
        assert_eq!(pad_shape_from_str("circle"), Some(PadShape::Round));
        assert_eq!(pad_shape_from_str("oval"), Some(PadShape::Slot));
        assert_eq!(pad_shape_from_str("star"), None);
        assert_eq!(pad_shape_from_str("triangle"), None);
        let sz = [mm(2.0), mm(1.0)];
        assert_eq!(corner_radius_for("roundrect", 30, sz), mm(0.3));
        assert_eq!(corner_radius_for("rect", 30, sz), Nm::ZERO);
        assert_eq!(pad_layers_from_str("Through"), Some(PadLayers::Through));
        assert_eq!(pad_layers_from_str("middle"), None);
    }
}

// ---- Component editor: pure edits on a component draft ----

/// Sets the value of the first parameter called `key`, or adds the parameter at the end.
pub fn set_param(c: &mut LibComponent, key: &str, value: &str) {
    match c.params.iter_mut().find(|(k, _)| k == key) {
        Some(p) => p.1 = value.to_string(),
        None => c.params.push((key.to_string(), value.to_string())),
    }
}

/// The component's type: the "Component Type" parameter the built-in parts keep.
pub fn component_type(c: &LibComponent) -> String {
    c.params.iter().find(|(k, _)| k == "Component Type").map(|(_, v)| v.clone()).unwrap_or_default()
}

/// Sets the component's type (the "Component Type" parameter).
pub fn set_component_type(c: &mut LibComponent, ty: &str) {
    set_param(c, "Component Type", ty.trim());
}

/// Adds a footprint at the end of the list unless it is already there. Returns false when it was.
pub fn add_footprint(c: &mut LibComponent, name: &str) -> bool {
    if c.footprints.iter().any(|f| f == name) {
        return false;
    }
    c.footprints.push(name.to_string());
    true
}

/// Removes the footprint at `i` (the first one is the default; the others move up).
pub fn remove_footprint(c: &mut LibComponent, i: usize) -> Result<(), String> {
    if i >= c.footprints.len() {
        return Err("No such footprint".into());
    }
    c.footprints.remove(i);
    Ok(())
}

/// Makes the footprint at `i` the default: it moves to the front, the others keep their order.
pub fn make_default_footprint(c: &mut LibComponent, i: usize) -> Result<(), String> {
    if i >= c.footprints.len() {
        return Err("No such footprint".into());
    }
    let f = c.footprints.remove(i);
    c.footprints.insert(0, f);
    Ok(())
}

/// Puts `new` in `list` as a saved component: over the entry called `old` (its old name, None for a new entry), or
/// at the end. The name is trimmed; it may not be empty or the name of another entry (case ignored). Returns the index.
/// Saving drops the extra symbols of an older file (`extra_symbols`): a component has one symbol.
pub fn replace_component(list: &mut Vec<LibComponent>, old: Option<&str>, new: LibComponent) -> Result<usize, String> {
    let name = new.name.trim().to_string();
    if name.is_empty() {
        return Err("The component needs a name".into());
    }
    if list.iter().any(|c| c.name.eq_ignore_ascii_case(&name) && Some(c.name.as_str()) != old) {
        return Err(format!("Another component is already called {name}"));
    }
    let new = LibComponent {
        name,
        alt_symbols: vec![],
        ..new
    };
    match old.and_then(|o| list.iter().position(|c| c.name == o)) {
        Some(i) => {
            list[i] = new;
            Ok(i)
        }
        None => {
            list.push(new);
            Ok(list.len() - 1)
        }
    }
}

/// The pad a symbol pin goes to in the component's pin map (None when the pin is not mapped).
pub fn mapped_pad<'a>(c: &'a LibComponent, pin: &str) -> Option<&'a str> {
    c.pin_map.iter().find(|(p, _)| p == pin).map(|(_, pad)| pad.as_str())
}

/// Maps symbol pin `pin` to pad `pad`; an empty `pad` removes the mapping.
pub fn set_mapped_pad(c: &mut LibComponent, pin: &str, pad: &str) {
    c.pin_map.retain(|(p, _)| p != pin);
    if !pad.is_empty() {
        c.pin_map.push((pin.to_string(), pad.to_string()));
    }
}

// ---- Component document (layout C): symbol list, pin pads, parameters and purchase links ----

/// Sets the component's one symbol (None: a board-only part). It replaces the old one; the variant (`symbol_alt`)
/// goes back to the symbol's own, since the new symbol may have fewer. Returns false when nothing changed.
pub fn set_symbol(c: &mut LibComponent, name: Option<&str>) -> bool {
    let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if c.symbol == name {
        return false;
    }
    c.symbol = name;
    c.symbol_alt = 0;
    true
}

/// The extra symbols an older file gave a component (`alt_symbols`, the ones past the first): the component has one
/// symbol now, so they are dropped when the component is saved (`replace_component`). Their number is shown in the editor.
pub fn extra_symbols(c: &LibComponent) -> usize {
    c.alt_symbols.len()
}

/// The pad numbers a symbol needs on a footprint, given the component's pin map for it: the pad each pin goes to
/// (its map entry, else the pad with its number). A pin mapped to no pad needs none. Unique, in pin order.
fn required_pads(sym: &SymbolDef, pin_map: &[(String, String)]) -> Vec<String> {
    let mut need: Vec<String> = vec![];
    for p in sym.pins.iter().filter(|p| !p.number.trim().is_empty()) {
        let pad = match pin_map.iter().find(|(k, _)| *k == p.number) {
            Some((_, pad)) if pad.trim().is_empty() => continue,
            Some((_, pad)) => pad.trim().to_string(),
            None => p.number.trim().to_string(),
        };
        if !need.contains(&pad) {
            need.push(pad);
        }
    }
    need
}

/// Whether footprint `fp` can carry symbol `sym` (the alternative in use) with the component's pin map for it: the
/// pads the pins go to must be exactly the footprint's pads. Mechanical pads without a number are ignored. Err holds
/// the reason in words: "missing pads: 5, 6" and/or "extra pads: 9".
pub fn footprint_matches(sym: &SymbolDef, fp: &FootprintDef, pin_map: &[(String, String)]) -> Result<(), String> {
    let need = required_pads(sym, pin_map);
    let mut have: Vec<String> = vec![];
    for p in fp.pads.iter().map(|p| p.number.trim()).filter(|n| !n.is_empty()) {
        if !have.iter().any(|h| h == p) {
            have.push(p.to_string());
        }
    }
    let mut missing: Vec<String> = need.iter().filter(|n| !have.contains(n)).cloned().collect();
    let mut extra: Vec<String> = have.iter().filter(|h| !need.contains(h)).cloned().collect();
    if missing.is_empty() && extra.is_empty() {
        return Ok(());
    }
    // Numbers in their natural order ("2" before "10"), words after the numbers.
    let order = |s: &String| (s.parse::<u64>().unwrap_or(u64::MAX), s.clone());
    missing.sort_by_key(order);
    extra.sort_by_key(order);
    let mut parts = vec![];
    if !missing.is_empty() {
        parts.push(format!("missing pads: {}", missing.join(", ")));
    }
    if !extra.is_empty() {
        parts.push(format!("extra pads: {}", extra.join(", ")));
    }
    Err(parts.join("; "))
}

/// The pad a symbol pin goes to, given a footprint's pin map `map` and its pad numbers `pads`: the map's entry for
/// the pin (an empty pad there means the pin is not mapped), else the pad with the pin's number, if there is one.
pub fn pad_for_pin(map: &[(String, String)], pads: &[String], pin: &str) -> Option<String> {
    match map.iter().find(|(p, _)| p == pin) {
        Some((_, pad)) if pad.is_empty() => None,
        Some((_, pad)) => Some(pad.clone()),
        None => pads.iter().any(|p| p == pin).then(|| pin.to_string()),
    }
}

/// Writes where the pins go in the pin map of footprint `fp`: `resolved` lists (pin, pad, or None when unmapped).
/// Only what differs from "the pad with the pin's number" is stored: another pad, or an empty entry for an unmapped
/// pin that has a pad of its number. Entries of pins not in `resolved` stay as they are.
pub fn write_pin_pads(c: &mut LibComponent, fp: &str, pads: &[String], resolved: &[(String, Option<String>)]) {
    let mut out: Vec<(String, String)> = c
        .pin_map_for(fp)
        .iter()
        .filter(|(p, _)| !resolved.iter().any(|(r, _)| r == p))
        .cloned()
        .collect();
    for (pin, pad) in resolved {
        match pad {
            Some(p) if p == pin => {}
            Some(p) => out.push((pin.clone(), p.clone())),
            None if pads.contains(pin) => out.push((pin.clone(), String::new())),
            None => {}
        }
    }
    store_pin_map(c, fp, out);
}

/// Stores the entries of the pin map of footprint `fp`. Nothing to store is kept as an empty entry when the
/// component's default `pin_map` has entries, so that the default does not apply to this footprint.
fn store_pin_map(c: &mut LibComponent, fp: &str, entries: Vec<(String, String)>) {
    if entries.is_empty() && !c.pin_map.is_empty() {
        c.pin_maps.retain(|(f, _)| f != fp);
        c.pin_maps.push((fp.to_string(), entries));
    } else {
        c.set_pin_map_for(fp, entries);
    }
}

/// The pad numbers of a footprint that no pin of `resolved` goes to, in footprint order.
pub fn unused_pads(pads: &[String], resolved: &[(String, Option<String>)]) -> Vec<String> {
    pads.iter()
        .filter(|p| !resolved.iter().any(|(_, pad)| pad.as_deref() == Some(p.as_str())))
        .cloned()
        .collect()
}

/// Sets the parameter `old` (None: a new one) to `key` and `value`, in its place. Another parameter already called
/// `key` is dropped, so the names stay unique.
pub fn edit_param(c: &mut LibComponent, old: Option<&str>, key: &str, value: &str) {
    let Some(i) = old.and_then(|o| c.params.iter().position(|(k, _)| k == o)) else {
        set_param(c, key, value);
        return;
    };
    c.params[i] = (key.to_string(), value.to_string());
    let mut idx = 0;
    c.params.retain(|(k, _)| {
        let keep = idx == i || k != key;
        idx += 1;
        keep
    });
}

/// Adds an empty purchase link at the end; the first link is the preferred one. Returns its index.
pub fn add_buy_link(c: &mut LibComponent) -> usize {
    let preferred = c.buy_links.is_empty();
    c.buy_links.push(BuyLink {
        supplier: String::new(),
        url: String::new(),
        preferred,
    });
    c.buy_links.len() - 1
}

/// Removes the purchase link at `i`. If it was the preferred one, the first link left becomes the preferred one.
pub fn remove_buy_link(c: &mut LibComponent, i: usize) -> Result<(), String> {
    if i >= c.buy_links.len() {
        return Err("No such link".into());
    }
    let gone = c.buy_links.remove(i);
    if gone.preferred {
        if let Some(first) = c.buy_links.first_mut() {
            first.preferred = true;
        }
    }
    Ok(())
}

/// Makes the link at `i` the preferred one (only one link is preferred).
pub fn set_preferred_link(c: &mut LibComponent, i: usize) -> Result<(), String> {
    if i >= c.buy_links.len() {
        return Err("No such link".into());
    }
    for (k, l) in c.buy_links.iter_mut().enumerate() {
        l.preferred = k == i;
    }
    Ok(())
}

#[cfg(test)]
mod comp_doc_tests {
    use super::*;

    fn pins(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        v.iter().map(|(p, q)| (p.to_string(), q.map(str::to_string))).collect()
    }

    fn pads(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_pin_goes_to_its_entry_else_to_the_pad_of_its_number() {
        let map = vec![("1".to_string(), "9".to_string()), ("2".to_string(), String::new())];
        let p = pads(&["1", "2", "3"]);
        assert_eq!(pad_for_pin(&map, &p, "1").as_deref(), Some("9"), "the entry wins");
        assert_eq!(pad_for_pin(&map, &p, "2"), None, "an empty entry is unmapped");
        assert_eq!(pad_for_pin(&map, &p, "3").as_deref(), Some("3"), "no entry: the pad with its number");
        assert_eq!(pad_for_pin(&map, &p, "4"), None, "no pad of its number either");
    }

    #[test]
    fn only_what_differs_from_the_number_is_stored() {
        let mut c = LibComponent::blank();
        c.pin_map = vec![];
        let p = pads(&["1", "2", "3"]);
        // pin 1 -> pad 3, pin 2 unmapped, pin 3 stays on its own pad
        write_pin_pads(&mut c, "F", &p, &pins(&[("1", Some("3")), ("2", None), ("3", Some("3"))]));
        assert_eq!(
            c.pin_maps,
            vec![("F".to_string(), vec![("1".to_string(), "3".to_string()), ("2".to_string(), String::new())])]
        );
        assert_eq!(pad_for_pin(c.pin_map_for("F"), &p, "3").as_deref(), Some("3"));
        // back to the numbers: the entry goes
        write_pin_pads(&mut c, "F", &p, &pins(&[("1", Some("1")), ("2", Some("2"))]));
        assert!(c.pin_maps.is_empty());
    }

    #[test]
    fn an_unmapped_pin_without_a_pad_of_its_number_is_not_stored() {
        let mut c = LibComponent::blank();
        c.pin_map = vec![];
        write_pin_pads(&mut c, "F", &pads(&["1"]), &pins(&[("G", None)]));
        assert!(c.pin_maps.is_empty());
    }

    #[test]
    fn an_empty_footprint_map_keeps_the_default_away() {
        let mut c = LibComponent::blank();
        c.pin_map = vec![("1".to_string(), "2".to_string())];
        let p = pads(&["1", "2"]);
        assert_eq!(pad_for_pin(c.pin_map_for("F"), &p, "1").as_deref(), Some("2"), "no entry: the default map");
        write_pin_pads(&mut c, "F", &p, &pins(&[("1", Some("1")), ("2", Some("2"))]));
        assert_eq!(
            pad_for_pin(c.pin_map_for("F"), &p, "1").as_deref(),
            Some("1"),
            "the footprint now uses the numbers"
        );
        assert!(c.pin_map_for("F").is_empty());
        assert_eq!(c.pin_map, vec![("1".to_string(), "2".to_string())], "the default map is kept");
    }

    #[test]
    fn writing_one_symbol_keeps_the_entries_of_other_pins() {
        let mut c = LibComponent::blank();
        c.pin_map = vec![];
        c.set_pin_map_for("F", vec![("X".to_string(), "5".to_string())]);
        write_pin_pads(&mut c, "F", &pads(&["1"]), &pins(&[("1", None)]));
        assert_eq!(c.pin_map_for("F"), &[("X".to_string(), "5".to_string()), ("1".to_string(), String::new())]);
    }

    #[test]
    fn unused_pads_are_the_ones_no_pin_goes_to() {
        let p = pads(&["1", "2", "3"]);
        assert_eq!(unused_pads(&p, &pins(&[("a", Some("1")), ("b", None), ("c", Some("3"))])), pads(&["2"]));
        assert_eq!(unused_pads(&p, &[]), p);
    }

    #[test]
    fn a_component_has_one_symbol_and_picking_another_replaces_it() {
        let mut c = LibComponent::blank();
        c.symbol = Some("A".into());
        c.symbol_alt = 2;
        assert!(!set_symbol(&mut c, Some("A")), "the same symbol changes nothing");
        assert_eq!(c.symbol_alt, 2, "and keeps the variant");
        assert!(set_symbol(&mut c, Some(" B ")));
        assert_eq!(c.symbol.as_deref(), Some("B"), "the name is trimmed");
        assert_eq!(c.symbol_alt, 0, "the new symbol starts at its own variant");
        assert!(set_symbol(&mut c, None));
        assert_eq!(c.symbol, None, "board-only part");
    }

    #[test]
    fn extra_symbols_of_an_older_file_are_dropped_when_the_component_is_saved() {
        let mut list = vec![];
        let mut c = LibComponent::blank();
        c.name = "R".into();
        c.symbol = Some("A".into());
        c.alt_symbols = vec!["B".into(), "C".into()];
        assert_eq!(extra_symbols(&c), 2);
        replace_component(&mut list, None, c.clone()).unwrap();
        assert_eq!(list[0].symbol.as_deref(), Some("A"), "the first one is the symbol");
        assert!(list[0].alt_symbols.is_empty(), "the extra ones go on save");
        assert_eq!(extra_symbols(&list[0]), 0);
        assert_eq!(c.alt_symbols.len(), 2, "the draft is not changed by the save");
    }

    /// A symbol with pins numbered `nums`, and a footprint with pads numbered `pads` (an empty number is a mechanical pad).
    fn sym_pins(nums: &[&str]) -> SymbolDef {
        let pins: Vec<(String, String, PinType)> = nums.iter().map(|n| (n.to_string(), String::new(), PinType::Passive)).collect();
        ic_symbol("T", &pins)
    }

    fn fp_pads(nums: &[&str]) -> FootprintDef {
        let mut f = FootprintDef::default();
        f.pads = nums
            .iter()
            .map(|n| PadDef {
                number: n.to_string(),
                ..PadDef::default()
            })
            .collect();
        f
    }

    fn map(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn a_footprint_matches_when_its_pads_are_the_symbols_pins() {
        let s = sym_pins(&["1", "2", "3"]);
        assert!(footprint_matches(&s, &fp_pads(&["3", "1", "2"]), &[]).is_ok(), "order does not matter");
        assert!(
            footprint_matches(&s, &fp_pads(&["1", "2", "3", ""]), &[]).is_ok(),
            "a mechanical pad without a number is ignored"
        );
        assert_eq!(footprint_matches(&s, &fp_pads(&["1", "2"]), &[]).unwrap_err(), "missing pads: 3");
        assert_eq!(footprint_matches(&s, &fp_pads(&["1", "2", "3", "9"]), &[]).unwrap_err(), "extra pads: 9");
    }

    #[test]
    fn the_reason_names_missing_and_extra_pads_in_number_order() {
        let s = sym_pins(&["1", "2", "10", "5", "6"]);
        let f = fp_pads(&["1", "2", "9", "10"]);
        assert_eq!(footprint_matches(&s, &f, &[]).unwrap_err(), "missing pads: 5, 6; extra pads: 9");
        let s = sym_pins(&["1", "10"]);
        assert_eq!(footprint_matches(&s, &fp_pads(&["1", "2", "10"]), &[]).unwrap_err(), "extra pads: 2");
    }

    #[test]
    fn the_pin_map_decides_which_pads_are_needed() {
        let s = sym_pins(&["1", "2"]);
        let f = fp_pads(&["A", "B"]);
        assert!(footprint_matches(&s, &f, &map(&[("1", "A"), ("2", "B")])).is_ok());
        assert_eq!(
            footprint_matches(&s, &f, &map(&[("1", "A")])).unwrap_err(),
            "missing pads: 2; extra pads: B",
            "pin 2 has no pad of its number, and B is unused"
        );
        assert_eq!(
            footprint_matches(&s, &f, &map(&[("1", "A"), ("2", "")])).unwrap_err(),
            "extra pads: B",
            "an unmapped pin needs no pad"
        );
        let g = fp_pads(&["1", "2"]);
        assert!(footprint_matches(&s, &g, &map(&[("2", "1"), ("1", "2")])).is_ok(), "pins may swap pads");
    }

    #[test]
    fn an_empty_symbol_needs_only_a_footprint_without_pads() {
        assert!(footprint_matches(&sym_pins(&[]), &fp_pads(&[]), &[]).is_ok());
        assert_eq!(footprint_matches(&sym_pins(&[]), &fp_pads(&["1"]), &[]).unwrap_err(), "extra pads: 1");
    }

    #[test]
    fn a_parameter_is_renamed_in_place_and_duplicates_drop() {
        let mut c = LibComponent::blank();
        c.params = vec![("A".into(), "1".into()), ("B".into(), "2".into()), ("C".into(), "3".into())];
        edit_param(&mut c, Some("B"), "C", "9");
        assert_eq!(c.params, vec![("A".to_string(), "1".to_string()), ("C".to_string(), "9".to_string())]);
        edit_param(&mut c, None, "D", "4");
        assert_eq!(c.params.last().unwrap(), &("D".to_string(), "4".to_string()));
        edit_param(&mut c, Some("missing"), "E", "5");
        assert_eq!(c.params.last().unwrap(), &("E".to_string(), "5".to_string()), "an unknown old name adds");
    }

    #[test]
    fn purchase_links_keep_one_preferred() {
        let mut c = LibComponent::blank();
        c.buy_links.clear();
        let a = add_buy_link(&mut c);
        let b = add_buy_link(&mut c);
        assert!(c.buy_links[a].preferred && !c.buy_links[b].preferred, "the first link is preferred");
        set_preferred_link(&mut c, b).unwrap();
        assert!(!c.buy_links[a].preferred && c.buy_links[b].preferred);
        remove_buy_link(&mut c, b).unwrap();
        assert!(c.buy_links[0].preferred, "the first link left becomes preferred");
        assert!(remove_buy_link(&mut c, 4).is_err());
        assert!(set_preferred_link(&mut c, 4).is_err());
    }
}

#[cfg(test)]
mod comp_draft_tests {
    use super::*;
    use crate::library::builtin_components;

    fn comp(name: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            ..LibComponent::blank()
        }
    }

    #[test]
    fn params_are_set_in_place_or_added() {
        let mut c = comp("R1");
        set_param(&mut c, "Tolerance", "5%");
        assert_eq!(c.params.iter().filter(|(k, _)| k == "Tolerance").count(), 1);
        assert_eq!(c.params.last().unwrap(), &("Tolerance".to_string(), "5%".to_string()));
        set_param(&mut c, "Tolerance", "1%");
        assert_eq!(c.params.iter().find(|(k, _)| k == "Tolerance").unwrap().1, "1%");
    }

    #[test]
    fn type_is_the_component_type_parameter() {
        let mut c = comp("R1");
        assert_eq!(component_type(&c), "Resistor");
        set_component_type(&mut c, " Connector ");
        assert_eq!(component_type(&c), "Connector");
        let mut bare = LibComponent { params: vec![], ..comp("X") };
        assert_eq!(component_type(&bare), "");
        set_component_type(&mut bare, "IC");
        assert_eq!(bare.params, vec![("Component Type".to_string(), "IC".to_string())]);
    }

    #[test]
    fn footprint_list_add_remove_and_default() {
        let mut c = comp("C1");
        assert!(add_footprint(&mut c, "CAP-0805"));
        assert!(!add_footprint(&mut c, "CAP-0805"));
        assert_eq!(c.footprints, vec!["RES-0603", "CAP-0805"]);
        make_default_footprint(&mut c, 1).unwrap();
        assert_eq!(c.footprints, vec!["CAP-0805", "RES-0603"]);
        assert!(make_default_footprint(&mut c, 5).is_err());
        remove_footprint(&mut c, 0).unwrap();
        assert_eq!(c.footprints, vec!["RES-0603"]);
        assert!(remove_footprint(&mut c, 1).is_err());
    }

    #[test]
    fn set_default_moves_the_footprint_first_and_keeps_the_pin_maps() {
        let mut c = comp("C1");
        add_footprint(&mut c, "CAP-0805");
        c.pin_maps = vec![("CAP-0805".to_string(), vec![("1".to_string(), "2".to_string())])];
        c.pin_map = vec![("1".to_string(), "1".to_string())];
        make_default_footprint(&mut c, 1).unwrap();
        assert_eq!(c.footprints, vec!["CAP-0805", "RES-0603"]);
        // Each footprint still has its own map; the shown one follows the footprint, not its position.
        assert_eq!(c.pin_map_for("CAP-0805"), [("1".to_string(), "2".to_string())].as_slice());
        assert_eq!(c.pin_map_for("RES-0603"), c.pin_map.as_slice());
    }

    #[test]
    fn pin_map_entries_set_and_clear() {
        let mut c = comp("U1");
        set_mapped_pad(&mut c, "1", "A1");
        set_mapped_pad(&mut c, "1", "B2");
        assert_eq!(c.pin_map, vec![("1".to_string(), "B2".to_string())]);
        assert_eq!(mapped_pad(&c, "1"), Some("B2"));
        set_mapped_pad(&mut c, "1", "");
        assert!(c.pin_map.is_empty());
        assert_eq!(mapped_pad(&c, "1"), None);
    }

    #[test]
    fn replace_checks_names_and_keeps_the_place() {
        let mut list = builtin_components();
        let n = list.len();
        let old = list[0].name.clone();
        let mut renamed = list[0].clone();
        renamed.name = "  MY_R  ".into();
        let at = replace_component(&mut list, Some(&old), renamed).unwrap();
        assert_eq!((at, list[0].name.as_str(), list.len()), (0, "MY_R", n));
        // A name another entry has (any case) is refused and nothing changes.
        let clash = comp("opamp_dip8");
        assert!(replace_component(&mut list, Some("MY_R"), clash).is_err());
        assert_eq!(list[0].name, "MY_R");
        // An empty name is refused.
        assert!(replace_component(&mut list, None, comp("   ")).is_err());
        // A new entry goes at the end.
        let at = replace_component(&mut list, None, comp("NEW_ONE")).unwrap();
        assert_eq!((at, list.len()), (n, n + 1));
    }
}
