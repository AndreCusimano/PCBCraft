//! Impedance calculator for the stack-up. Clean-room: closed-form formulas from
//! public literature only, no code from other programs:
//!
//! - Microstrip (single-ended): Hammerstad & Jensen, "Accurate Models for Microstrip Computer-Aided
//!   Design" (IEEE MTT-S 1980), with their finite-thickness correction and the Hammerstad
//!   permittivity dependence of that correction. Below u = w/h = 1 the logarithmic form is used.
//! - Stripline (single-ended, symmetric): IPC-2141A, Z0 = 60/sqrt(er) * ln(1.9 b / (0.8 w + t)),
//!   b = ground-to-ground spacing. Asymmetric (offset) stripline: the same log form per half, combined
//!   by superposition of the two half-space capacitances (1/ln terms averaged). It reduces exactly to
//!   the IPC-2141A symmetric formula when the two spacings are equal; the offset case is an
//!   approximation (see `stripline_z0`).
//! - Edge-coupled differential: Zdiff = 2 Z0 (1 - 0.48 exp(-0.96 s/h)) for microstrip and
//!   Zdiff = 2 Z0 (1 - 0.347 exp(-2.9 s/b)) for stripline (widely used closed-form approximations of
//!   the even/odd-mode solutions, accurate to a few percent for s >= 0.2 h).
//! - Coplanar waveguide (CPW) and CPW with a ground plane below (CPWG): elliptic-integral formulas
//!   (Wheeler, Ghione & Naldi). K(k)/K(k') is evaluated with the arithmetic-geometric mean:
//!   K(k) = pi / (2 AGM(1, k')). The grounded case is the capacitance split into the air half-space and
//!   the substrate half-space, with the lower half bounded by the ground at height h.
//!
//! Stack reading: the signal is the copper row of `geom.layer`; the references are the copper rows
//! `ref_above` / `ref_below` (None = no plane on that side). The dielectric height is the sum of the
//! dielectric rows between signal and reference, and Dk is their thickness-weighted average. Copper
//! rows between signal and reference that are not references are ignored. Known simplifications:
//! the solution is quasi-static (no frequency dependence, no dispersion, no roughness), and an
//! unreferenced side of an inner layer is treated as air.
//!
//! Solder mask on the open side of an outer microstrip: the field above the trace is split between
//! the substrate (fraction q, from the base effective permittivity) and the upper half-space (1 - q).
//! The mask of thickness tm and Dk erm takes the fraction f = tm / (tm + w) of the upper half-space:
//! er_eff = er_eff0 + (1 - q) * f * (erm - 1). A first-order correction (a few tenths of a percent for
//! typical 10-25 um masks). The mask does not apply to stripline (it is outside both planes) or to
//! coplanar geometries (not modelled).

use crate::model::{ImpedanceKind, ImpedanceLayer, ImpedanceProfile, Layer, StackKind, Stackup};
use crate::units::Nm;

use std::f64::consts::PI;

/// Free-space wave impedance (ohm).
const ETA0: f64 = 376.730_313_461;
/// Delay of a TEM wave in vacuum: 1 mm / c in ps.
pub const PS_PER_MM_VACUUM: f64 = 3.335_640_952;
/// Euler's number.
const EULER: f64 = std::f64::consts::E;

/// Narrowest and widest track searched by `solve_width` (mm): 1 um .. 10 mm.
const MIN_WIDTH_MM: f64 = 0.001;
const MAX_WIDTH_MM: f64 = 10.0;

/// What the calculator obtains for one profile on one layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpedanceResult {
    /// Single-ended characteristic impedance (ohm).
    pub z0: f64,
    /// Differential impedance (ohm) for differential kinds.
    pub zdiff: Option<f64>,
    /// Effective dielectric constant.
    pub er_eff: f64,
    /// Propagation delay (ps per mm).
    pub delay_ps_per_mm: f64,
    /// True for a stripline (copper above and below), false for a microstrip.
    pub stripline: bool,
}

/// Impedance of `geom` in `stack` (dielectric heights, Dk and copper thickness from the stack).
/// None when the geometry can't be evaluated (layer not in the stack, no reference plane...).
pub fn calc(stack: &Stackup, kind: ImpedanceKind, geom: &ImpedanceLayer) -> Option<ImpedanceResult> {
    let (i, above, below) = locate(stack, geom)?;
    let t = stack.layers[i].thickness.mm64();
    let w = geom.width.mm64();
    if !(t > 0.0 && w > 0.0) {
        return None;
    }
    let diff = is_diff(kind);
    let gap = geom.gap.mm64();
    if diff && gap <= 0.0 {
        return None;
    }
    match kind {
        ImpedanceKind::Single | ImpedanceKind::Differential => {
            // A reference with no dielectric between it and the signal is not a usable geometry.
            let up = match above {
                Some(a) => Some(side(stack, a, i)?),
                None => None,
            };
            let dn = match below {
                Some(b) => Some(side(stack, i, b)?),
                None => None,
            };
            match (up, dn) {
                (Some((hu, du)), Some((hd, dd))) => {
                    let z0 = stripline_z0(w, t, hu, hd, weighted_dk(&[(hu, du), (hd, dd)]))?;
                    let er = weighted_dk(&[(hu, du), (hd, dd)]);
                    let zdiff = diff.then(|| coupled_stripline(z0, gap, hu + hd));
                    Some(result(z0, zdiff, er, true))
                }
                (Some((h, dk)), None) | (None, Some((h, dk))) => {
                    // The open side is the one without a reference: outer layers get their solder mask.
                    let open_above = below.is_some();
                    let mask = open_mask(stack, i, open_above, geom.layer);
                    let (z0, er_eff) = microstrip(w, t, h, dk, mask);
                    let zdiff = diff.then(|| 2.0 * z0 * (1.0 - 0.48 * (-0.96 * gap / h).exp()));
                    Some(result(z0, zdiff, er_eff, false))
                }
                (None, None) => None,
            }
        }
        ImpedanceKind::CoplanarSingle | ImpedanceKind::CoplanarDifferential => {
            let cgap = geom.coplanar_gap.mm64();
            if cgap <= 0.0 {
                return None;
            }
            // Height to the nearest plane below (or above) the signal; None = no plane (CPW in an
            // infinite substrate). The Dk is the average over the dielectrics between the two.
            let plane = match (below, above) {
                (Some(b), _) => Some(side(stack, i, b)?),
                (None, Some(a)) => Some(side(stack, a, i)?),
                (None, None) => None,
            };
            let (h, dk) = match plane {
                Some((h, dk)) => (Some(h), dk),
                None => (None, average_dk(stack)?),
            };
            let (z0, er_eff) = coplanar_z0(w, cgap, h, dk);
            let zdiff = diff.then(|| {
                let h_eff = h.unwrap_or(w + 2.0 * cgap);
                2.0 * z0 * (1.0 - 0.48 * (-0.96 * gap / h_eff).exp())
            });
            Some(result(z0, zdiff, er_eff, false))
        }
    }
}

/// Track width giving `target_ohm` (differential target for differential kinds, keeping `geom.gap`),
/// rounded to 0.1 µm; None when no width in 1 µm..10 mm reaches it.
pub fn solve_width(stack: &Stackup, kind: ImpedanceKind, geom: &ImpedanceLayer, target_ohm: f64) -> Option<Nm> {
    if target_ohm <= 0.0 {
        return None;
    }
    let z_at = |w_mm: f64| -> Option<f64> {
        let g = ImpedanceLayer {
            width: Nm::from_mm(w_mm),
            ..geom.clone()
        };
        let r = calc(stack, kind, &g)?;
        if is_diff(kind) {
            r.zdiff
        } else {
            Some(r.z0)
        }
    };
    // Impedance falls as the width grows: bisect on a logarithmic scale of the width.
    let (mut lo, mut hi) = (MIN_WIDTH_MM, MAX_WIDTH_MM);
    if z_at(lo)? < target_ohm || z_at(hi).unwrap_or(0.0) > target_ohm {
        return None;
    }
    for _ in 0..200 {
        let mid = (lo * hi).sqrt();
        if z_at(mid).unwrap_or(0.0) > target_ohm {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo <= lo * 1e-9 {
            break;
        }
    }
    let nm = ((lo + hi) * 0.5 * crate::units::NM_PER_MM / 100.0).round() as i64 * 100;
    Some(Nm(nm))
}

/// Pair gap giving `target_ohm` (the differential impedance), keeping `geom.width`; rounded to 0.1 µm.
/// None for single-ended kinds or when no gap in 0.02..10 mm reaches the target. The differential
/// impedance rises with the gap (less coupling), so the search is a bisection on a logarithmic scale.
pub fn solve_gap(stack: &Stackup, kind: ImpedanceKind, geom: &ImpedanceLayer, target_ohm: f64) -> Option<Nm> {
    const MIN_GAP_MM: f64 = 0.02;
    const MAX_GAP_MM: f64 = 10.0;
    if target_ohm <= 0.0 || !is_diff(kind) {
        return None;
    }
    let z_at = |g_mm: f64| -> Option<f64> {
        let g = ImpedanceLayer {
            gap: Nm::from_mm(g_mm),
            ..geom.clone()
        };
        calc(stack, kind, &g)?.zdiff
    };
    let (mut lo, mut hi) = (MIN_GAP_MM, MAX_GAP_MM);
    if z_at(lo)? > target_ohm || z_at(hi)? < target_ohm {
        return None;
    }
    for _ in 0..200 {
        let mid = (lo * hi).sqrt();
        if z_at(mid)? < target_ohm {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo <= lo * 1e-9 {
            break;
        }
    }
    Some(Nm(((lo + hi) * 0.5 * crate::units::NM_PER_MM / 100.0).round() as i64 * 100))
}

/// Coplanar gap (between the track and its coplanar grounds) giving `target_ohm`, keeping `geom.width` and
/// `geom.gap`; rounded to 0.1 µm. The target is the single-ended impedance for `CoplanarSingle` and the
/// differential one for `CoplanarDifferential`. None for the other kinds, for a target not positive, and when
/// no gap in 0.02..10 mm reaches the target (the caller says so). The impedance changes monotonically with the
/// gap, rising or falling depending on the geometry, so the bisection checks which way it goes.
pub fn solve_coplanar_gap(stack: &Stackup, kind: ImpedanceKind, geom: &ImpedanceLayer, target_ohm: f64) -> Option<Nm> {
    const MIN_GAP_MM: f64 = 0.02;
    const MAX_GAP_MM: f64 = 10.0;
    if target_ohm <= 0.0 || !matches!(kind, ImpedanceKind::CoplanarSingle | ImpedanceKind::CoplanarDifferential) {
        return None;
    }
    let z_at = |s_mm: f64| -> Option<f64> {
        let g = ImpedanceLayer {
            coplanar_gap: Nm::from_mm(s_mm),
            ..geom.clone()
        };
        let r = calc(stack, kind, &g)?;
        if is_diff(kind) {
            r.zdiff
        } else {
            Some(r.z0)
        }
    };
    let (mut lo, mut hi) = (MIN_GAP_MM, MAX_GAP_MM);
    let (z_lo, z_hi) = (z_at(lo)?, z_at(hi)?);
    // the target must lie between the impedances at the two ends of the search range
    if z_lo.min(z_hi) > target_ohm || z_lo.max(z_hi) < target_ohm {
        return None;
    }
    let rising = z_hi > z_lo;
    for _ in 0..200 {
        let mid = (lo * hi).sqrt();
        // below the target on the way up (or above it on the way down): the gap is larger than the mid point
        if (z_at(mid)? < target_ohm) == rising {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo <= lo * 1e-9 {
            break;
        }
    }
    Some(Nm(((lo + hi) * 0.5 * crate::units::NM_PER_MM / 100.0).round() as i64 * 100))
}

/// For each layer of `profile`, in the profile's order: the impedance at the layer's configured width
/// and the width that meets the profile target. Disabled layers give (layer, None, None).
pub fn profile_table(stack: &Stackup, profile: &ImpedanceProfile) -> Vec<(Layer, Option<ImpedanceResult>, Option<Nm>)> {
    profile
        .layers
        .iter()
        .map(|g| {
            if !g.enabled {
                return (g.layer, None, None);
            }
            let r = calc(stack, profile.kind, g);
            let w = solve_width(stack, profile.kind, g, profile.target_ohm as f64);
            (g.layer, r, w)
        })
        .collect()
}

/// Reference planes a layer uses when none are given: the adjacent copper layers on each side
/// (the outer layers have one reference, the inner ones two).
pub fn default_refs(stack: &Stackup, layer: Layer) -> (Option<Layer>, Option<Layer>) {
    let cu = stack.copper_layers();
    let Some(p) = cu.iter().position(|l| *l == layer) else {
        return (None, None);
    };
    let above = p.checked_sub(1).map(|j| cu[j]);
    let below = cu.get(p + 1).copied();
    (above, below)
}

// ---------------------------------------------------------------------------------------------
// Stack reading
// ---------------------------------------------------------------------------------------------

fn is_diff(kind: ImpedanceKind) -> bool {
    matches!(kind, ImpedanceKind::Differential | ImpedanceKind::CoplanarDifferential)
}

fn result(z0: f64, zdiff: Option<f64>, er_eff: f64, stripline: bool) -> ImpedanceResult {
    ImpedanceResult {
        z0,
        zdiff,
        er_eff,
        delay_ps_per_mm: er_eff.sqrt() * PS_PER_MM_VACUUM,
        stripline,
    }
}

/// Copper row index of the signal, and the indices of its references above and below.
fn locate(stack: &Stackup, geom: &ImpedanceLayer) -> Option<(usize, Option<usize>, Option<usize>)> {
    let copper = |l: Layer| stack.layers.iter().position(|r| r.kind == StackKind::Copper && r.layer == Some(l));
    let i = copper(geom.layer)?;
    let above = match geom.ref_above {
        None => None,
        Some(l) => Some(copper(l).filter(|&j| j < i)?),
    };
    let below = match geom.ref_below {
        None => None,
        Some(l) => Some(copper(l).filter(|&j| j > i)?),
    };
    Some((i, above, below))
}

/// Thickness (mm) and Dk of the dielectric rows strictly between rows `lo` and `hi`, as
/// (thickness, thickness-weighted Dk). None when there is no dielectric between them, or its Dk is
/// not above 1.
fn side(stack: &Stackup, lo: usize, hi: usize) -> Option<(f64, f64)> {
    let (mut t, mut td) = (0.0, 0.0);
    for (idx, row) in stack.layers.iter().enumerate() {
        if idx > lo && idx < hi && row.kind == StackKind::Dielectric {
            let th = row.thickness.mm64();
            t += th;
            td += th * row.dk as f64;
        }
    }
    if t <= 0.0 || td / t <= 1.0 {
        return None;
    }
    Some((t, td / t))
}

/// Thickness-weighted Dk over several (thickness, Dk) sides.
fn weighted_dk(sides: &[(f64, f64)]) -> f64 {
    let t: f64 = sides.iter().map(|s| s.0).sum();
    sides.iter().map(|s| s.0 * s.1).sum::<f64>() / t
}

/// Average Dk of all dielectric rows of the stack (used for CPW with no plane).
fn average_dk(stack: &Stackup) -> Option<f64> {
    let rows: Vec<(f64, f64)> = stack
        .layers
        .iter()
        .filter(|r| r.kind == StackKind::Dielectric)
        .map(|r| (r.thickness.mm64(), r.dk as f64))
        .collect();
    let t: f64 = rows.iter().map(|r| r.0).sum();
    if t <= 0.0 {
        return None;
    }
    let dk = weighted_dk(&rows);
    (dk > 1.0).then_some(dk)
}

/// Mask on the open outer side of a microstrip: the top mask over a top trace whose upper side is
/// open, or the bottom mask over a bottom trace whose lower side is open. Returns (thickness, Dk).
fn open_mask(stack: &Stackup, _i: usize, open_above: bool, signal: Layer) -> Option<(f64, f64)> {
    let want = match (open_above, signal) {
        (true, Layer::Top) => Layer::TopSolder,
        (false, Layer::Bottom) => Layer::BottomSolder,
        _ => return None,
    };
    let row = stack.layers.iter().find(|r| r.kind == StackKind::SolderMask && r.layer == Some(want))?;
    let (tm, erm) = (row.thickness.mm64(), row.dk as f64);
    (tm > 0.0 && erm > 1.0).then_some((tm, erm))
}

// ---------------------------------------------------------------------------------------------
// Formulas (lengths in mm, impedances in ohm)
// ---------------------------------------------------------------------------------------------

/// Hammerstad-Jensen microstrip: (Z0, effective Dk). `t` = strip thickness, `h` = height to the
/// reference, `er` = substrate Dk, `mask` = (thickness, Dk) of a coating on the open side.
fn microstrip(w: f64, t: f64, h: f64, er: f64, mask: Option<(f64, f64)>) -> (f64, f64) {
    let u = w / h;
    let tt = t / h;
    // Finite-thickness correction of the effective width (Hammerstad-Jensen 1980), scaled by
    // (1 + 1/cosh(sqrt(er - 1)))/2 for the permittivity dependence.
    let du = if tt > 0.0 {
        let coth2 = 1.0 / (6.517 * u).sqrt().tanh().powi(2);
        tt / PI * (1.0 + 4.0 * EULER / (tt * coth2)).ln() * (1.0 + 1.0 / (er - 1.0).sqrt().cosh()) / 2.0
    } else {
        0.0
    };
    let ue = u + du;
    let mut eeff = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 / (1.0 + 12.0 / ue).sqrt();
    if ue <= 1.0 {
        eeff += (er - 1.0) / 2.0 * 0.04 * (1.0 - ue).powi(2);
    }
    // Free-space-like impedance of the strip (eta0 / sqrt(eeff) is applied below).
    let z_free = if ue <= 1.0 {
        let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / ue).powf(0.7528)).exp();
        ETA0 / (2.0 * PI) * (f / ue + (1.0 + 4.0 / (ue * ue)).sqrt()).ln()
    } else {
        ETA0 / (ue + 1.393 + 0.667 * (ue + 1.444).ln())
    };
    let mut eff = eeff;
    if let Some((tm, erm)) = mask {
        let q = (eeff - 1.0) / (er - 1.0);
        let f = tm / (tm + w);
        eff += (1.0 - q) * f * (erm - 1.0);
    }
    (z_free / eff.sqrt(), eff)
}

/// Stripline Z0 from the two plane spacings `h_up` / `h_dn` (strip to each plane, mm).
///
/// IPC-2141A symmetric: Z0 = 60/sqrt(er) ln(1.9 (2h) / (0.8 w + t)) with h the strip-to-plane distance.
/// Asymmetric: per side, X_i = 1.9 (2 h_i) / (0.8 w + t); the two half-space capacitances add, so
/// Z0 = (60/sqrt(er)) * 2 / (1/ln X_up + 1/ln X_dn). Equal spacings reproduce the symmetric result.
fn stripline_z0(w: f64, t: f64, h_up: f64, h_dn: f64, er: f64) -> Option<f64> {
    let den = 0.8 * w + t;
    let x_up = 1.9 * 2.0 * h_up / den;
    let x_dn = 1.9 * 2.0 * h_dn / den;
    if x_up <= 1.0 || x_dn <= 1.0 {
        return None;
    }
    let z = 60.0 / er.sqrt() * 2.0 / (1.0 / x_up.ln() + 1.0 / x_dn.ln());
    (z > 0.0).then_some(z)
}

/// Edge-coupled stripline pair: Zdiff from the single-ended Z0, gap `s`, plane spacing `b`.
fn coupled_stripline(z0: f64, s: f64, b: f64) -> f64 {
    2.0 * z0 * (1.0 - 0.347 * (-2.9 * s / b).exp())
}

/// k = K(k)/K(k') for modulus k in (0, 1): K(k) = pi / (2 AGM(1, k')), K(k') = pi / (2 AGM(1, k)).
fn k_ratio(k: f64) -> f64 {
    let k = k.clamp(1e-12, 1.0 - 1e-12);
    let kp = (1.0 - k * k).sqrt();
    agm(1.0, k) / agm(1.0, kp)
}

/// Arithmetic-geometric mean.
fn agm(mut a: f64, mut b: f64) -> f64 {
    for _ in 0..100 {
        let (na, nb) = ((a + b) / 2.0, (a * b).sqrt());
        if (na - nb).abs() <= 1e-15 * na {
            return na;
        }
        a = na;
        b = nb;
    }
    a
}

/// CPW (`h` = None, infinite substrate) or CPW with a ground plane `h` below (CPWG): (Z0, effective Dk).
/// `w` = centre strip width, `s` = gap to the coplanar grounds, `er` = substrate Dk.
///
/// Infinite: Z0 = 30 pi / sqrt(eeff) * K(k')/K(k), k = w/(w+2s), eeff = (er+1)/2.
/// Grounded: with a = w/2, b = w/2 + s, k1 = tanh(pi a/(2h)) / tanh(pi b/(2h)), X = K(k)/K(k') + K(k1)/K(k1'):
/// eeff = 1 + (er - 1) K(k1)/K(k1') / X and Z0 = 60 pi / (sqrt(eeff) X). For h to infinity this is the
/// infinite case; for h to zero eeff tends to er.
fn coplanar_z0(w: f64, s: f64, h: Option<f64>, er: f64) -> (f64, f64) {
    let k = w / (w + 2.0 * s);
    match h {
        None => {
            let eeff = (er + 1.0) / 2.0;
            (30.0 * PI / eeff.sqrt() / k_ratio(k), eeff)
        }
        Some(h) => {
            let a = w / 2.0;
            let b = w / 2.0 + s;
            let k1 = (PI * a / (2.0 * h)).tanh() / (PI * b / (2.0 * h)).tanh();
            let r1 = k_ratio(k1);
            let x = k_ratio(k) + r1;
            let eeff = 1.0 + (er - 1.0) * r1 / x;
            (60.0 * PI / (eeff.sqrt() * x), eeff)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NetId, StackLayer};

    fn row(kind: StackKind, thickness_mm: f64, dk: f32, layer: Option<Layer>) -> StackLayer {
        StackLayer {
            name: format!("{kind:?}"),
            kind,
            thickness: Nm::from_mm(thickness_mm),
            material: String::new(),
            dk,
            layer,
            df: 0.0,
            dielectric_type: String::new(),
            plane: false,
            plane_net: NetId::NONE,
        }
    }

    fn stack(layers: Vec<StackLayer>) -> Stackup {
        Stackup {
            via_templates: vec![],
            layers,
            drill_pairs: vec![],
            impedance: vec![],
        }
    }

    /// Two copper layers, 0.2 mm FR-4 (Dk 4.3) between them, no mask.
    fn microstrip_stack() -> Stackup {
        stack(vec![
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Top)),
            row(StackKind::Dielectric, 0.2, 4.3, None),
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Bottom)),
        ])
    }

    /// Symmetric stripline: planes on Top and Bottom, signal on Mid1, 0.25 mm each side (b = 0.5 mm).
    fn stripline_stack() -> Stackup {
        stack(vec![
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Top)),
            row(StackKind::Dielectric, 0.25, 4.3, None),
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Mid(1))),
            row(StackKind::Dielectric, 0.25, 4.3, None),
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Bottom)),
        ])
    }

    fn geom(layer: Layer, width_mm: f64, gap_mm: f64, above: Option<Layer>, below: Option<Layer>) -> ImpedanceLayer {
        ImpedanceLayer {
            layer,
            enabled: true,
            width: Nm::from_mm(width_mm),
            gap: Nm::from_mm(gap_mm),
            coplanar_gap: Nm::from_mm(0.2),
            ref_above: above,
            ref_below: below,
        }
    }

    fn close(a: f64, b: f64, tol_pct: f64) -> bool {
        (a - b).abs() <= b.abs() * tol_pct / 100.0
    }

    #[test]
    fn microstrip_50_ohm_fr4_width() {
        // 50 ohm on 0.2 mm FR-4 (Dk 4.3), 35 um copper: textbook width about 0.37 mm (+-5 %).
        let st = microstrip_stack();
        let g = geom(Layer::Top, 0.37, 0.0, None, Some(Layer::Bottom));
        let r = calc(&st, ImpedanceKind::Single, &g).expect("microstrip");
        assert!(!r.stripline);
        assert!(close(r.z0, 49.3, 1.0), "z0 = {}", r.z0);
        let w = solve_width(&st, ImpedanceKind::Single, &g, 50.0).expect("width");
        assert!(close(w.mm64(), 0.37, 5.0), "width = {} mm", w.mm64());
    }

    #[test]
    fn microstrip_solve_round_trip_and_delay() {
        let st = microstrip_stack();
        let g = geom(Layer::Top, 0.1, 0.0, None, Some(Layer::Bottom));
        let w = solve_width(&st, ImpedanceKind::Single, &g, 50.0).unwrap();
        assert_eq!(w.0 % 100, 0, "rounded to 0.1 um");
        let g2 = ImpedanceLayer { width: w, ..g.clone() };
        let r = calc(&st, ImpedanceKind::Single, &g2).unwrap();
        assert!(close(r.z0, 50.0, 0.3), "z0 at solved width = {}", r.z0);
        // delay = sqrt(er_eff) / c
        assert!(close(r.delay_ps_per_mm, r.er_eff.sqrt() * 3.3356, 0.1));
        assert!(r.er_eff > 1.0 && r.er_eff < 4.3);
    }

    #[test]
    fn solder_mask_lowers_impedance_slightly() {
        let mut masked = microstrip_stack();
        masked.layers.insert(0, row(StackKind::SolderMask, 0.01, 3.5, Some(Layer::TopSolder)));
        let g = geom(Layer::Top, 0.37, 0.0, None, Some(Layer::Bottom));
        let plain = calc(&microstrip_stack(), ImpedanceKind::Single, &g).unwrap();
        let coated = calc(&masked, ImpedanceKind::Single, &g).unwrap();
        assert!(coated.z0 < plain.z0, "{} vs {}", coated.z0, plain.z0);
        assert!(close(coated.z0, plain.z0, 3.0));
    }

    #[test]
    fn symmetric_stripline_matches_ipc_2141a() {
        // b = 0.5 mm, w = 0.15 mm, t = 35 um, Dk 4.3: IPC-2141A gives about 52.5 ohm (+-5 %).
        let st = stripline_stack();
        let g = geom(Layer::Mid(1), 0.15, 0.0, Some(Layer::Top), Some(Layer::Bottom));
        let r = calc(&st, ImpedanceKind::Single, &g).expect("stripline");
        assert!(r.stripline);
        assert!(close(r.z0, 50.0, 5.0), "z0 = {}", r.z0);
        assert!(close(r.er_eff, 4.3, 0.01));
    }

    #[test]
    fn asymmetric_stripline_reduces_to_symmetric() {
        let g = geom(Layer::Mid(1), 0.15, 0.0, Some(Layer::Top), Some(Layer::Bottom));
        let sym = stripline_z0(0.15, 0.035, 0.25, 0.25, 4.3).unwrap();
        let asym_stack = stack(vec![
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Top)),
            row(StackKind::Dielectric, 0.1, 4.3, None),
            row(StackKind::Dielectric, 0.15, 4.3, None),
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Mid(1))),
            row(StackKind::Dielectric, 0.25, 4.3, None),
            row(StackKind::Copper, 0.035, 0.0, Some(Layer::Bottom)),
        ]);
        // Upper spacing 0.25 (0.1 + 0.15), lower 0.25: equal to the symmetric case.
        let r = calc(&asym_stack, ImpedanceKind::Single, &g).unwrap();
        assert!(close(r.z0, sym, 0.01), "{} vs {}", r.z0, sym);
        // Lowering the upper spacing raises the impedance of the closer side's share (lower Z).
        let closer = stripline_z0(0.15, 0.035, 0.1, 0.4, 4.3).unwrap();
        assert!(closer < sym * 1.2 && closer > sym * 0.5);
    }

    #[test]
    fn edge_coupled_microstrip_100_ohm_pair() {
        // Differential pair on 0.2 mm FR-4, gap 0.15 mm: solve the width for 100 ohm.
        let st = microstrip_stack();
        let g = geom(Layer::Top, 0.2, 0.15, None, Some(Layer::Bottom));
        let w = solve_width(&st, ImpedanceKind::Differential, &g, 100.0).expect("diff width");
        assert!((0.15..0.35).contains(&w.mm64()), "width = {} mm", w.mm64());
        let r = calc(&st, ImpedanceKind::Differential, &ImpedanceLayer { width: w, ..g.clone() }).unwrap();
        assert!(close(r.zdiff.unwrap(), 100.0, 0.5), "zdiff = {:?}", r.zdiff);
        // Coupling: zdiff stays below twice the single-ended z0.
        assert!(r.zdiff.unwrap() < 2.0 * r.z0);
    }

    #[test]
    fn edge_coupled_stripline_pair_is_below_twice_z0() {
        let st = stripline_stack();
        let g = geom(Layer::Mid(1), 0.15, 0.15, Some(Layer::Top), Some(Layer::Bottom));
        let r = calc(&st, ImpedanceKind::Differential, &g).unwrap();
        let z = r.zdiff.unwrap();
        assert!(z < 2.0 * r.z0 && z > 1.5 * r.z0, "zdiff {z} z0 {}", r.z0);
    }

    #[test]
    fn cpw_elliptic_limits() {
        // Infinite CPW, w = 0.3, s = 0.15 on er 4.3: eeff = (er+1)/2 and Z0 = 30 pi / sqrt(eeff) K'/K.
        let (z, ee) = coplanar_z0(0.3, 0.15, None, 4.3);
        assert!((ee - 2.65).abs() < 1e-12);
        // k = 0.5: K'/K is about 1.2793 (K(0.5) = 1.6858, K(0.866) = 2.1565), so Z0 is about 74.07 ohm.
        let k = 0.3 / 0.6;
        let ratio = k_ratio(k);
        assert!(close(ratio, 1.0 / 1.2793, 0.01), "K/K' = {ratio}");
        assert!(close(z, 74.07, 0.1), "z = {z}");
        // A ground far below must reproduce the infinite line.
        let (zg, eg) = coplanar_z0(0.3, 0.15, Some(1.0e4), 4.3);
        assert!(close(zg, z, 0.05), "grounded far {zg} vs {z}");
        assert!(close(eg, ee, 0.05));
        // A ground close below pulls the effective Dk towards er.
        let (_, eclose) = coplanar_z0(0.3, 0.15, Some(0.01), 4.3);
        assert!(eclose > ee && eclose < 4.3 + 1e-9, "eeff near {eclose}");
    }

    #[test]
    fn cpw_stack_calc_runs() {
        let st = microstrip_stack();
        let mut g = geom(Layer::Top, 0.3, 0.0, None, Some(Layer::Bottom));
        g.coplanar_gap = Nm::from_mm(0.15);
        let r = calc(&st, ImpedanceKind::CoplanarSingle, &g).expect("cpwg");
        assert!(r.z0 > 20.0 && r.z0 < 120.0, "z0 = {}", r.z0);
        assert!(!r.stripline);
        // Without a coplanar gap there is no CPW geometry.
        g.coplanar_gap = Nm::ZERO;
        assert!(calc(&st, ImpedanceKind::CoplanarSingle, &g).is_none());
    }

    #[test]
    fn missing_layers_and_planes_give_none() {
        let st = microstrip_stack();
        let no_layer = geom(Layer::Mid(3), 0.2, 0.0, None, Some(Layer::Bottom));
        assert!(calc(&st, ImpedanceKind::Single, &no_layer).is_none());
        let no_ref = geom(Layer::Top, 0.2, 0.0, None, None);
        assert!(calc(&st, ImpedanceKind::Single, &no_ref).is_none());
        let bad_ref = geom(Layer::Top, 0.2, 0.0, None, Some(Layer::Top));
        assert!(calc(&st, ImpedanceKind::Single, &bad_ref).is_none());
    }

    #[test]
    fn unreachable_target_gives_none() {
        let st = microstrip_stack();
        let g = geom(Layer::Top, 0.2, 0.0, None, Some(Layer::Bottom));
        assert!(solve_width(&st, ImpedanceKind::Single, &g, 500.0).is_none());
        assert!(solve_width(&st, ImpedanceKind::Single, &g, 0.0).is_none());
    }

    /// The coplanar gap found for the impedance of a known gap gives that impedance again, within half an ohm.
    #[test]
    fn solve_coplanar_gap_reaches_a_known_target() {
        let st = microstrip_stack();
        for (kind, pair_gap) in [(ImpedanceKind::CoplanarSingle, 0.0), (ImpedanceKind::CoplanarDifferential, 0.2)] {
            let mut known = geom(Layer::Top, 0.2, pair_gap, None, Some(Layer::Bottom));
            known.coplanar_gap = Nm::from_mm(0.25);
            let target = {
                let r = calc(&st, kind, &known).expect("known geometry");
                if is_diff(kind) {
                    r.zdiff.expect("differential value")
                } else {
                    r.z0
                }
            };
            // start from another gap: the solver does not need the answer to begin with
            let start = ImpedanceLayer {
                coplanar_gap: Nm::from_mm(0.1),
                ..known.clone()
            };
            let s = solve_coplanar_gap(&st, kind, &start, target).expect("reachable");
            let found = ImpedanceLayer {
                coplanar_gap: s,
                ..start.clone()
            };
            let z = if is_diff(kind) {
                calc(&st, kind, &found).and_then(|r| r.zdiff)
            } else {
                calc(&st, kind, &found).map(|r| r.z0)
            };
            assert!((z.unwrap() - target).abs() < 0.5, "{kind:?}: gap {} mm gives {z:?}, target {target}", s.mm64());
            assert_eq!(s.0 % 100, 0, "rounded to 0.1 um (100 nm)");
        }
    }

    /// No coplanar gap reaches an impedance far outside the range; the other kinds and a zero target give None.
    #[test]
    fn solve_coplanar_gap_refuses_what_it_cannot_reach() {
        let st = microstrip_stack();
        let mut g = geom(Layer::Top, 0.2, 0.0, None, Some(Layer::Bottom));
        g.coplanar_gap = Nm::from_mm(0.2);
        assert!(solve_coplanar_gap(&st, ImpedanceKind::CoplanarSingle, &g, 1000.0).is_none());
        assert!(solve_coplanar_gap(&st, ImpedanceKind::CoplanarSingle, &g, 0.0).is_none());
        assert!(solve_coplanar_gap(&st, ImpedanceKind::Single, &g, 50.0).is_none(), "not a coplanar kind");
        assert!(solve_coplanar_gap(&st, ImpedanceKind::Differential, &g, 90.0).is_none(), "not a coplanar kind");
    }

    #[test]
    fn default_refs_follow_adjacent_copper() {
        let st = Stackup::with_copper_layers(4);
        assert_eq!(default_refs(&st, Layer::Top), (None, Some(Layer::Mid(1))));
        assert_eq!(default_refs(&st, Layer::Mid(1)), (Some(Layer::Top), Some(Layer::Mid(2))));
        assert_eq!(default_refs(&st, Layer::Bottom), (Some(Layer::Mid(2)), None));
        assert_eq!(default_refs(&st, Layer::Mid(9)), (None, None));
    }

    #[test]
    fn profile_table_per_layer() {
        let st = microstrip_stack();
        let profile = ImpedanceProfile {
            name: "50R SE".into(),
            kind: ImpedanceKind::Single,
            target_ohm: 50.0,
            tolerance_pct: 10.0,
            layers: vec![
                geom(Layer::Top, 0.2, 0.0, None, Some(Layer::Bottom)),
                ImpedanceLayer {
                    enabled: false,
                    ..geom(Layer::Bottom, 0.2, 0.0, Some(Layer::Top), None)
                },
            ],
            ..Default::default()
        };
        let rows = profile_table(&st, &profile);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, Layer::Top);
        assert!(rows[0].1.is_some());
        let w = rows[0].2.expect("width for target").mm64();
        assert!(close(w, 0.365, 3.0), "width {w}");
        assert!(rows[1].1.is_none() && rows[1].2.is_none());
    }
}
