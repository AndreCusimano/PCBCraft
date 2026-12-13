//! Stack-up presets, checks, applying a stack-up to a board, and single-row edits.
//! The materials come from `model::materials`. The Layer Stack Manager UI calls these functions.

use crate::model::materials::{MaterialLibrary, BUILD_UP_FILM, COPPER_1OZ, CORE_FR4, PREPREG_106, PREPREG_1080, PREPREG_2116, SOLDER_MASK};
use crate::model::{DrillPair, Layer, NetId, Pcb, StackKind, StackLayer, Stackup};
use crate::units::Nm;

pub const MAX_COPPER_LAYERS: usize = 32;
/// Copper foil of the presets: 1 oz.
const COPPER: Nm = Nm(35_000);
const MASK: Nm = Nm(10_000);
/// Thickness of one laser build-up film.
const BUILD_UP: Nm = Nm(75_000);
/// Thinnest core or prepreg a preset makes; thinner dielectric is flagged by `check`.
const MIN_CORE: Nm = Nm(50_000);
/// Thinnest dielectric `check` accepts.
pub const MIN_DIELECTRIC: Nm = Nm(50_000);
const MIN_THICKNESS_MM: f64 = 0.2;
const MAX_THICKNESS_MM: f64 = 6.0;
/// Allowed deviation of the total thickness from the target, in percent.
pub const TOLERANCE_PCT: f64 = 10.0;
/// Two mirrored layers must match within this thickness.
const MIRROR_TOL: Nm = Nm(1_000);

/// Kinds of board the presets build.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresetKind {
    /// Through-hole board: Top-Bottom drills only.
    Standard,
    /// 1+N+1: one laser build-up layer on each side of an N-layer core.
    Hdi1N1,
    /// 2+N+2: two laser build-up layers on each side of an N-layer core.
    Hdi2N2,
}

impl PresetKind {
    /// Parses "standard", "1+N+1" and "2+N+2" (and a few aliases), ignoring case and spaces.
    pub fn parse(s: &str) -> Option<PresetKind> {
        let key: String = s.chars().filter(|c| !c.is_whitespace() && *c != '_').collect::<String>().to_ascii_lowercase();
        match key.as_str() {
            "standard" | "through" | "" => Some(PresetKind::Standard),
            "1+n+1" | "hdi1" | "1n1" | "hdi1n1" => Some(PresetKind::Hdi1N1),
            "2+n+2" | "hdi2" | "2n2" | "hdi2n2" => Some(PresetKind::Hdi2N2),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PresetKind::Standard => "standard",
            PresetKind::Hdi1N1 => "1+N+1",
            PresetKind::Hdi2N2 => "2+N+2",
        }
    }

    /// Fewest copper layers the kind takes (an HDI board needs an inner core).
    pub fn min_copper(self) -> usize {
        match self {
            PresetKind::Standard => 2,
            PresetKind::Hdi1N1 => 4,
            PresetKind::Hdi2N2 => 6,
        }
    }
}

/// Copper layer `idx` (0 = top) of a stack with `n` copper layers.
fn copper_layer(idx: usize, n: usize) -> Layer {
    if idx == 0 {
        Layer::Top
    } else if idx + 1 == n {
        Layer::Bottom
    } else {
        Layer::Mid(idx as u8)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DielKind {
    Core,
    Prep,
    BuildUp,
}

/// Dielectric kinds from top to bottom: n-1 entries for n copper layers. Inner dielectrics alternate
/// core and prepreg; the sequence is a palindrome, so the stack is symmetric.
fn dielectric_plan(n: usize, kind: PresetKind) -> Vec<DielKind> {
    (0..n - 1)
        .map(|i| match kind {
            PresetKind::Standard => {
                if i % 2 == 0 {
                    DielKind::Core
                } else {
                    DielKind::Prep
                }
            }
            PresetKind::Hdi1N1 => {
                if i == 0 || i == n - 2 {
                    DielKind::BuildUp
                } else if i % 2 == 1 {
                    DielKind::Core
                } else {
                    DielKind::Prep
                }
            }
            PresetKind::Hdi2N2 => {
                if i <= 1 || i + 3 >= n {
                    DielKind::BuildUp
                } else if i % 2 == 0 {
                    DielKind::Core
                } else {
                    DielKind::Prep
                }
            }
        })
        .collect()
}

/// Plane layout of the typical 4, 6 and 8 layer boards: S = signal, G = ground plane, P = power plane.
pub fn plane_pattern(copper: usize) -> Option<&'static str> {
    match copper {
        4 => Some("SGPS"),
        6 => Some("SGSSPS"),
        8 => Some("SGSPGSGS"),
        _ => None,
    }
}

/// Laser drill pairs and the through pair of a preset (empty for the standard board, which
/// has only the implicit Top-Bottom through hole).
fn drill_pairs_for(n: usize, kind: PresetKind) -> Vec<DrillPair> {
    let mid = |k: usize| copper_layer(k, n);
    let through = DrillPair {
        from: Layer::Top,
        to: Layer::Bottom,
        laser: false,
        backdrill: false,
    };
    let laser = |a: Layer, b: Layer| DrillPair {
        from: a,
        to: b,
        laser: true,
        backdrill: false,
    };
    let buried = |a: Layer, b: Layer| DrillPair {
        from: a,
        to: b,
        laser: false,
        backdrill: false,
    };
    match kind {
        PresetKind::Standard => vec![],
        PresetKind::Hdi1N1 => vec![laser(Layer::Top, mid(1)), laser(mid(n - 2), Layer::Bottom), buried(mid(1), mid(n - 2)), through],
        PresetKind::Hdi2N2 => vec![
            laser(Layer::Top, mid(1)),
            laser(mid(1), mid(2)),
            buried(mid(2), mid(n - 3)),
            laser(mid(n - 3), mid(n - 2)),
            laser(mid(n - 2), Layer::Bottom),
            through,
        ],
    }
}

fn thickness_of(lib: &MaterialLibrary, name: &str) -> Nm {
    lib.find(name).map(|m| m.thickness).unwrap_or(Nm::ZERO)
}

fn dielectric_row(lib: &MaterialLibrary, index: usize, thickness: Nm, material: &str, dielectric_type: &str) -> StackLayer {
    let m = lib.find(material);
    StackLayer {
        name: format!("Dielectric {index}"),
        kind: StackKind::Dielectric,
        thickness,
        material: material.into(),
        dk: m.map_or(0.0, |m| m.dk),
        layer: None,
        df: m.map_or(0.0, |m| m.df),
        dielectric_type: dielectric_type.into(),
        plane: false,
        plane_net: NetId::NONE,
    }
}

fn board_row(lib: &MaterialLibrary, layer: Layer, kind: StackKind, thickness: Nm, material: &str) -> StackLayer {
    let m = lib.find(material);
    StackLayer {
        name: layer.name(),
        kind,
        thickness,
        material: material.into(),
        dk: m.map_or(0.0, |m| m.dk),
        layer: Some(layer),
        df: m.map_or(0.0, |m| m.df),
        dielectric_type: String::new(),
        plane: false,
        plane_net: NetId::NONE,
    }
}

/// A stack-up of `copper_layers` copper layers (even, 2..=32 for standard boards) that totals
/// `thickness_mm`, with signal layers only. See `preset_with` for plane layers.
pub fn preset(copper_layers: usize, thickness_mm: f64, kind: PresetKind) -> Result<Stackup, String> {
    preset_with(copper_layers, thickness_mm, kind, false)
}

/// As `preset`; with `planes`, the 4, 6 and 8 layer boards get their ground and power layers as
/// plane rows (`StackLayer::plane`, net NONE).
///
/// The dielectrics share what the copper and masks leave of the target. Cores are all equal, prepregs
/// are all one style (2116, 1080 or 106, the thickest that still fits), and laser build-up films are
/// 0.075 mm, so the stack is symmetric and its total matches the target within a few nanometres.
pub fn preset_with(copper_layers: usize, thickness_mm: f64, kind: PresetKind, planes: bool) -> Result<Stackup, String> {
    let n = copper_layers;
    if !n.is_multiple_of(2) {
        return Err(format!("{n} copper layers: a preset needs an even count"));
    }
    if n < kind.min_copper() || n > MAX_COPPER_LAYERS {
        return Err(format!(
            "{} presets take {} to {MAX_COPPER_LAYERS} copper layers (even count), not {n}",
            kind.label(),
            kind.min_copper()
        ));
    }
    if !(MIN_THICKNESS_MM..=MAX_THICKNESS_MM).contains(&thickness_mm) {
        return Err(format!("Thickness {thickness_mm} mm is outside {MIN_THICKNESS_MM} to {MAX_THICKNESS_MM} mm"));
    }
    let pattern = if planes {
        Some(plane_pattern(n).ok_or_else(|| format!("No plane layout for {n} copper layers (4, 6 and 8 only)"))?)
    } else {
        None
    };
    let lib = MaterialLibrary::builtin();
    let plan = dielectric_plan(n, kind);
    let count = |want: DielKind| plan.iter().filter(|d| **d == want).count() as i64;
    let (n_core, n_prep, n_build) = (count(DielKind::Core), count(DielKind::Prep), count(DielKind::BuildUp));
    if n_core == 0 {
        return Err(format!("A {n}-layer {} board has no core", kind.label()));
    }
    let target = Nm::from_mm(thickness_mm);
    let fixed = MASK * 2 + COPPER * n as i64;
    let budget = target - fixed - BUILD_UP * n_build;
    let style = [PREPREG_2116, PREPREG_1080, PREPREG_106]
        .into_iter()
        .find(|s| budget - thickness_of(&lib, s) * n_prep >= MIN_CORE * n_core)
        .ok_or_else(|| {
            format!(
                "{thickness_mm} mm is too thin for {n} copper layers ({} dielectric layers); raise the thickness or use fewer layers",
                plan.len()
            )
        })?;
    let prep = thickness_of(&lib, style);
    let core = (budget - prep * n_prep) / n_core;

    let mut layers = vec![
        board_row(&lib, Layer::TopOverlay, StackKind::Overlay, Nm::ZERO, ""),
        board_row(&lib, Layer::TopSolder, StackKind::SolderMask, MASK, SOLDER_MASK),
    ];
    for (i, kind) in plan.iter().enumerate() {
        let copper = copper_layer(i, n);
        layers.push(copper_row(&lib, copper, i, pattern));
        let (thickness, material, dielectric_type) = match kind {
            DielKind::Core => (core, CORE_FR4, "Core"),
            DielKind::Prep => (prep, style, "Prepreg"),
            DielKind::BuildUp => (BUILD_UP, BUILD_UP_FILM, "Prepreg"),
        };
        layers.push(dielectric_row(&lib, i + 1, thickness, material, dielectric_type));
    }
    layers.push(copper_row(&lib, copper_layer(n - 1, n), n - 1, pattern));
    layers.push(board_row(&lib, Layer::BottomSolder, StackKind::SolderMask, MASK, SOLDER_MASK));
    layers.push(board_row(&lib, Layer::BottomOverlay, StackKind::Overlay, Nm::ZERO, ""));
    Ok(Stackup {
        via_templates: vec![],
        layers,
        drill_pairs: drill_pairs_for(n, kind),
        impedance: vec![],
    })
}

/// A copper row (index `idx` of `n`), flagged as a plane when the plane pattern says G or P.
fn copper_row(lib: &MaterialLibrary, layer: Layer, idx: usize, pattern: Option<&str>) -> StackLayer {
    let plane = pattern.is_some_and(|p| matches!(p.as_bytes().get(idx), Some(b'G') | Some(b'P')));
    StackLayer {
        plane,
        ..board_row(lib, layer, StackKind::Copper, COPPER, COPPER_1OZ)
    }
}

/// Checks a stack-up without a target thickness. See `check_target`.
pub fn check(stack: &Stackup) -> Vec<String> {
    check_target(stack, None)
}

/// Problems of a stack-up, one message each (empty = clean): an odd copper count, a missing
/// dielectric between two copper rows, an asymmetric stack (warp risk), dielectrics below the
/// minimum, a total thickness outside `TOLERANCE_PCT` of `target`, drill pairs on layers the
/// stack lacks, and laser pairs that do not span exactly one dielectric.
pub fn check_target(stack: &Stackup, target: Option<Nm>) -> Vec<String> {
    let mut out = Vec::new();
    let copper: Vec<&StackLayer> = stack.layers.iter().filter(|l| l.kind == StackKind::Copper).collect();
    if copper.len() % 2 == 1 {
        out.push(format!(
            "{} copper layers: an odd count is unbalanced (warp risk); use an even count",
            copper.len()
        ));
    }

    let mut after_copper = false;
    for row in &stack.layers {
        match row.kind {
            StackKind::Copper => {
                if after_copper {
                    out.push(format!("No dielectric between {} and the copper row above it", row.name));
                }
                after_copper = true;
            }
            StackKind::Dielectric => after_copper = false,
            _ => {}
        }
    }

    let dielectrics: Vec<&StackLayer> = stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric).collect();
    let near = |a: Nm, b: Nm| (a.0 - b.0).abs() <= MIRROR_TOL.0;
    let mirrored = |v: &[Nm]| v.iter().zip(v.iter().rev()).all(|(a, b)| near(*a, *b));
    let diel_t: Vec<Nm> = dielectrics.iter().map(|d| d.thickness).collect();
    let diel_dk_ok = dielectrics.iter().zip(dielectrics.iter().rev()).all(|(a, b)| (a.dk - b.dk).abs() < 0.01);
    if !mirrored(&diel_t) || !diel_dk_ok {
        out.push("Stack is asymmetric (warp risk): the dielectric layers do not mirror about the centre".into());
    }
    let copper_t: Vec<Nm> = copper.iter().map(|c| c.thickness).collect();
    if !mirrored(&copper_t) {
        out.push("Stack is asymmetric (warp risk): the copper weights do not mirror about the centre".into());
    }

    for d in &dielectrics {
        if d.thickness < MIN_DIELECTRIC {
            out.push(format!(
                "{} is {:.3} mm thick, below the {:.2} mm minimum",
                d.name,
                d.thickness.mm64(),
                MIN_DIELECTRIC.mm64()
            ));
        }
    }
    if let Some(t) = target {
        let total = stack.total_thickness().mm64();
        let want = t.mm64();
        if (total - want).abs() > want * TOLERANCE_PCT / 100.0 {
            out.push(format!(
                "Total thickness {total:.3} mm is outside the {TOLERANCE_PCT:.0}% tolerance of the {want:.3} mm target"
            ));
        }
    }

    let row_of = |l: Layer| stack.layers.iter().position(|r| r.kind == StackKind::Copper && r.layer == Some(l));
    for p in &stack.drill_pairs {
        let label = format!("{}-{}", p.from.name(), p.to.name());
        let (a, b) = (row_of(p.from), row_of(p.to));
        for (end, pos) in [(p.from, a), (p.to, b)] {
            if pos.is_none() {
                out.push(format!(
                    "Drill pair {label} references {}, which is not a copper layer of the stack",
                    end.name()
                ));
            }
        }
        if p.from == p.to {
            out.push(format!("Drill pair {label} starts and ends on the same layer"));
            continue;
        }
        if let (Some(a), Some(b), true) = (a, b, p.laser) {
            let (lo, hi) = (a.min(b), a.max(b));
            let spanned = stack.layers[lo..hi].iter().filter(|r| r.kind == StackKind::Dielectric).count();
            if spanned != 1 {
                out.push(format!(
                    "Laser drill pair {label} spans {spanned} dielectric layers; a laser microvia spans one"
                ));
            }
        }
    }
    out
}

/// Copper layers of `old` that `new` no longer has, top to bottom.
pub fn removed_copper(old: &Stackup, new: &Stackup) -> Vec<Layer> {
    let keep = new.copper_layers();
    old.copper_layers().into_iter().filter(|l| !keep.contains(l)).collect()
}

/// Copper layers `new` adds to `old`, top to bottom.
pub fn added_copper(old: &Stackup, new: &Stackup) -> Vec<Layer> {
    let had = old.copper_layers();
    new.copper_layers().into_iter().filter(|l| !had.contains(l)).collect()
}

/// Deletes every object of `pcb` on the layers in `gone` (tracks, arcs, fills, regions, pours,
/// plane splits, keep-outs, texts, dimensions, lines, and vias that start or end on one). Returns the
/// number of objects removed. Through vias are kept: their copper on the other layers stays.
fn strip_layers(pcb: &mut Pcb, gone: &[Layer]) -> usize {
    fn retain_counted<T>(v: &mut Vec<T>, keep: impl FnMut(&T) -> bool) -> usize {
        let before = v.len();
        v.retain(keep);
        before - v.len()
    }
    let on = |l: &Layer| gone.contains(l);
    retain_counted(&mut pcb.tracks, |t| !on(&t.layer))
        + retain_counted(&mut pcb.vias, |v| !on(&v.from) && !on(&v.to))
        + retain_counted(&mut pcb.arcs, |a| !on(&a.layer))
        + retain_counted(&mut pcb.fills, |f| !on(&f.layer))
        + retain_counted(&mut pcb.regions, |r| !on(&r.layer))
        + retain_counted(&mut pcb.pours, |p| !on(&p.layer))
        + retain_counted(&mut pcb.plane_splits, |s| !on(&s.layer))
        + retain_counted(&mut pcb.keepouts, |k| !matches!(k.layer, Some(l) if on(&l)))
        + retain_counted(&mut pcb.texts, |t| !on(&t.layer))
        + retain_counted(&mut pcb.dimensions, |d| !on(&d.layer))
        + retain_counted(&mut pcb.lines, |l| !on(&l.layer))
}

/// What `apply_stackup` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApplyReport {
    pub removed_copper: Vec<Layer>,
    pub added_copper: Vec<Layer>,
    /// Objects deleted with the removed copper layers (only after a forced removal).
    pub removed_objects: usize,
    /// `check_target` findings of the new stack (empty = clean).
    pub warnings: Vec<String>,
}

/// Puts `stack` on `pcb` and keeps its copper. Layers present in both stacks keep their content;
/// added layers start empty. A copper layer the new stack drops is refused unless `force`; with
/// `force`, its objects are deleted and the count is reported. The board is unchanged on error.
/// Impedance profiles are kept, minus the layers that disappear.
pub fn apply_stackup(pcb: &mut Pcb, mut stack: Stackup, force: bool) -> Result<ApplyReport, String> {
    let gone = removed_copper(&pcb.stackup, &stack);
    let added = added_copper(&pcb.stackup, &stack);
    let mut removed_objects = 0;
    if !gone.is_empty() {
        let mut probe = pcb.clone();
        let objects = strip_layers(&mut probe, &gone);
        if !force {
            let names: Vec<String> = gone.iter().map(|l| l.name()).collect();
            return Err(format!(
                "The stack drops copper layer(s) {}; {objects} object(s) on them would be deleted. Pass force to apply anyway",
                names.join(", ")
            ));
        }
        removed_objects = strip_layers(pcb, &gone);
    }
    stack.impedance = pcb.stackup.impedance.clone();
    for profile in &mut stack.impedance {
        profile.layers.retain(|l| !gone.contains(&l.layer));
        for l in &mut profile.layers {
            for r in [&mut l.ref_above, &mut l.ref_below] {
                if matches!(*r, Some(x) if gone.contains(&x)) {
                    *r = None;
                }
            }
        }
    }
    let warnings = check(&stack);
    pcb.stackup = stack;
    Ok(ApplyReport {
        removed_copper: gone,
        added_copper: added,
        removed_objects,
        warnings,
    })
}

/// Edits of one stack row; `None` leaves a field unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowEdit {
    pub thickness_mm: Option<f64>,
    pub material: Option<String>,
    pub dk: Option<f32>,
    pub df: Option<f32>,
    pub dielectric_type: Option<String>,
}

/// Index of the row called `key` (its name, case-insensitive, or a layer name such as "Mid-Layer 2").
pub fn find_row(stack: &Stackup, key: &str) -> Option<usize> {
    let key = key.trim();
    if let Some(i) = stack.layers.iter().position(|r| r.name.eq_ignore_ascii_case(key)) {
        return Some(i);
    }
    let layer = Layer::from_name(key)?;
    stack.layers.iter().position(|r| r.layer == Some(layer))
}

/// Applies `edit` to row `row`. A material named in the library fills Dk and Df unless they are
/// given too. The row is only changed when every field is valid.
pub fn edit_row(stack: &mut Stackup, row: usize, edit: &RowEdit, lib: &MaterialLibrary) -> Result<(), String> {
    let mut new = stack.layers.get(row).cloned().ok_or_else(|| format!("No stack row {row}"))?;
    if let Some(t) = edit.thickness_mm {
        if !(t.is_finite() && (0.0..=100.0).contains(&t)) {
            return Err(format!("Thickness must be between 0 and 100 mm, not {t}"));
        }
        new.thickness = Nm::from_mm(t);
    }
    if let Some(m) = &edit.material {
        new.material = m.clone();
        if let Some(found) = lib.find(m) {
            if edit.dk.is_none() {
                new.dk = found.dk;
            }
            if edit.df.is_none() {
                new.df = found.df;
            }
        }
    }
    if let Some(dk) = edit.dk {
        if matches!(new.kind, StackKind::Copper) {
            return Err(format!("{} is copper: it has no Dk", new.name));
        }
        if !(dk.is_finite() && (1.0..=20.0).contains(&dk)) {
            return Err(format!("Dk must be between 1 and 20, not {dk}"));
        }
        new.dk = dk;
    }
    if let Some(df) = edit.df {
        if matches!(new.kind, StackKind::Copper) {
            return Err(format!("{} is copper: it has no Df", new.name));
        }
        if !(df.is_finite() && (0.0..=1.0).contains(&df)) {
            return Err(format!("Df must be between 0 and 1, not {df}"));
        }
        new.df = df;
    }
    if let Some(t) = &edit.dielectric_type {
        if new.kind != StackKind::Dielectric {
            return Err(format!("{} is not a dielectric; only dielectric rows have a type", new.name));
        }
        new.dielectric_type = t.clone();
    }
    stack.layers[row] = new;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Track, Via, ViaFill};

    fn dielectric_kinds(s: &Stackup) -> Vec<String> {
        s.layers
            .iter()
            .filter(|l| l.kind == StackKind::Dielectric)
            .map(|l| l.dielectric_type.clone())
            .collect()
    }

    fn total_close(s: &Stackup, mm: f64) -> bool {
        (s.total_thickness().mm64() - mm).abs() < 0.001
    }

    fn pt(x: f64, y: f64) -> [Nm; 2] {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn four_layer_preset_is_symmetric_and_matches_target() {
        let s = preset(4, 1.6, PresetKind::Standard).unwrap();
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom]);
        assert_eq!(dielectric_kinds(&s), ["Core", "Prepreg", "Core"]);
        assert!((s.total_thickness().0 - Nm::from_mm(1.6).0).abs() < 100, "total {:?}", s.total_thickness());
        assert!(s.drill_pairs.is_empty());
        assert!(check(&s).is_empty(), "{:?}", check(&s));
        assert!(check_target(&s, Some(Nm::from_mm(1.6))).is_empty());
        assert!(s.plane_layers().is_empty());
    }

    #[test]
    fn every_even_count_from_2_to_32_builds_a_clean_stack() {
        for n in (2..=MAX_COPPER_LAYERS).step_by(2) {
            let s = preset(n, 3.2, PresetKind::Standard).unwrap_or_else(|e| panic!("{n} layers: {e}"));
            assert_eq!(s.copper_layers().len(), n);
            assert_eq!(s.copper_layers().first(), Some(&Layer::Top));
            assert_eq!(s.copper_layers().last(), Some(&Layer::Bottom));
            assert!(total_close(&s, 3.2), "{n} layers total {}", s.total_thickness().mm64());
            assert!(check_target(&s, Some(Nm::from_mm(3.2))).is_empty(), "{n} layers: {:?}", check(&s));
        }
    }

    #[test]
    fn hdi_presets_build_clean_for_every_even_count() {
        for kind in [PresetKind::Hdi1N1, PresetKind::Hdi2N2] {
            for n in (kind.min_copper()..=MAX_COPPER_LAYERS).step_by(2) {
                let s = preset(n, 3.2, kind).unwrap_or_else(|e| panic!("{} {n}: {e}", kind.label()));
                assert!(check(&s).is_empty(), "{} {n}: {:?}", kind.label(), check(&s));
                assert!(total_close(&s, 3.2), "{} {n}", kind.label());
            }
        }
    }

    #[test]
    fn too_thin_a_board_for_its_layers_is_refused() {
        assert!(preset(32, 1.6, PresetKind::Standard).is_err());
        assert!(preset(12, 0.4, PresetKind::Standard).is_err());
    }

    #[test]
    fn bad_counts_and_thicknesses_are_refused() {
        assert!(preset(3, 1.6, PresetKind::Standard).is_err(), "odd");
        assert!(preset(5, 1.6, PresetKind::Standard).is_err(), "odd");
        assert!(preset(34, 1.6, PresetKind::Standard).is_err(), "above 32");
        assert!(preset(0, 1.6, PresetKind::Standard).is_err());
        assert!(preset(2, 0.1, PresetKind::Standard).is_err(), "too thin");
        assert!(preset(2, 7.0, PresetKind::Standard).is_err(), "too thick");
        assert!(preset(2, f64::NAN, PresetKind::Standard).is_err());
        assert!(preset(2, 1.6, PresetKind::Hdi1N1).is_err(), "HDI 1+N+1 needs 4 copper layers");
        assert!(preset(4, 1.6, PresetKind::Hdi2N2).is_err(), "HDI 2+N+2 needs 6 copper layers");
    }

    #[test]
    fn two_layer_board_is_one_core() {
        let s = preset(2, 1.6, PresetKind::Standard).unwrap();
        assert_eq!(dielectric_kinds(&s), ["Core"]);
        assert!(total_close(&s, 1.6));
    }

    #[test]
    fn plane_layouts_flag_ground_and_power_rows_with_no_net() {
        let s4 = preset_with(4, 1.6, PresetKind::Standard, true).unwrap();
        assert_eq!(s4.plane_layers(), vec![Layer::Mid(1), Layer::Mid(2)]);
        let s6 = preset_with(6, 1.6, PresetKind::Standard, true).unwrap();
        assert_eq!(s6.plane_layers(), vec![Layer::Mid(1), Layer::Mid(4)]);
        let s8 = preset_with(8, 1.6, PresetKind::Standard, true).unwrap();
        assert_eq!(s8.plane_layers(), vec![Layer::Mid(1), Layer::Mid(3), Layer::Mid(4), Layer::Mid(6)]);
        for s in [&s4, &s6, &s8] {
            assert!(s.layers.iter().all(|l| l.plane_net == NetId::NONE));
            assert!(check(s).is_empty(), "{:?}", check(s));
        }
        assert!(preset_with(10, 1.6, PresetKind::Standard, true).is_err(), "no layout for 10 layers");
        assert!(preset_with(10, 1.6, PresetKind::Standard, false).is_ok());
    }

    #[test]
    fn hdi_1_n_1_six_layers_has_its_microvia_and_buried_pairs() {
        let s = preset(6, 1.6, PresetKind::Hdi1N1).unwrap();
        assert_eq!(dielectric_kinds(&s), ["Prepreg", "Core", "Prepreg", "Core", "Prepreg"]);
        assert_eq!(s.layers.iter().find(|l| l.kind == StackKind::Dielectric).unwrap().material, BUILD_UP_FILM);
        let want = vec![
            (Layer::Top, Layer::Mid(1), true),
            (Layer::Mid(4), Layer::Bottom, true),
            (Layer::Mid(1), Layer::Mid(4), false),
            (Layer::Top, Layer::Bottom, false),
        ];
        let got: Vec<(Layer, Layer, bool)> = s.drill_pairs.iter().map(|p| (p.from, p.to, p.laser)).collect();
        assert_eq!(got, want);
        assert!(total_close(&s, 1.6));
        assert!(check(&s).is_empty(), "{:?}", check(&s));
    }

    #[test]
    fn hdi_2_n_2_eight_layers_has_two_build_up_levels_each_side() {
        let s = preset(8, 1.6, PresetKind::Hdi2N2).unwrap();
        let got: Vec<(Layer, Layer, bool)> = s.drill_pairs.iter().map(|p| (p.from, p.to, p.laser)).collect();
        let want = vec![
            (Layer::Top, Layer::Mid(1), true),
            (Layer::Mid(1), Layer::Mid(2), true),
            (Layer::Mid(2), Layer::Mid(5), false),
            (Layer::Mid(5), Layer::Mid(6), true),
            (Layer::Mid(6), Layer::Bottom, true),
            (Layer::Top, Layer::Bottom, false),
        ];
        assert_eq!(got, want);
        assert_eq!(dielectric_kinds(&s), ["Prepreg", "Prepreg", "Core", "Prepreg", "Core", "Prepreg", "Prepreg"]);
        assert!(check(&s).is_empty(), "{:?}", check(&s));
    }

    #[test]
    fn preset_kind_parses_the_names_of_the_dialog() {
        assert_eq!(PresetKind::parse("standard"), Some(PresetKind::Standard));
        assert_eq!(PresetKind::parse("1+N+1"), Some(PresetKind::Hdi1N1));
        assert_eq!(PresetKind::parse("2 + n + 2"), Some(PresetKind::Hdi2N2));
        assert_eq!(PresetKind::parse("3+N+3"), None);
    }

    #[test]
    fn check_flags_an_odd_copper_count() {
        let s = Stackup::with_copper_layers(3);
        assert!(check(&s).iter().any(|m| m.contains("odd")));
    }

    #[test]
    fn check_flags_an_asymmetric_stack() {
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        let first = s.layers.iter_mut().find(|l| l.kind == StackKind::Dielectric).unwrap();
        first.thickness = Nm::from_mm(0.3);
        assert!(check(&s).iter().any(|m| m.contains("asymmetric")), "{:?}", check(&s));
    }

    #[test]
    fn check_flags_copper_without_a_dielectric_between() {
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        let idx = s.layers.iter().position(|l| l.kind == StackKind::Dielectric).unwrap();
        s.layers.remove(idx);
        assert!(check(&s).iter().any(|m| m.contains("No dielectric")), "{:?}", check(&s));
    }

    #[test]
    fn check_flags_drill_pairs_on_missing_layers() {
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        s.drill_pairs.push(DrillPair {
            from: Layer::Top,
            to: Layer::Mid(5),
            laser: false,
            backdrill: false,
        });
        assert!(
            check(&s).iter().any(|m| m.contains("Mid-Layer 5") && m.contains("not a copper layer")),
            "{:?}",
            check(&s)
        );
    }

    #[test]
    fn check_flags_a_laser_pair_spanning_two_dielectrics() {
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        s.drill_pairs.push(DrillPair {
            from: Layer::Top,
            to: Layer::Mid(2),
            laser: true,
            backdrill: false,
        });
        assert!(check(&s).iter().any(|m| m.contains("spans 2 dielectric")), "{:?}", check(&s));
    }

    #[test]
    fn check_flags_thin_dielectric_and_total_outside_tolerance() {
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        let idx = s.layers.iter().position(|l| l.kind == StackKind::Dielectric).unwrap();
        s.layers[idx].thickness = Nm::from_mm(0.02);
        let other = s.layers.iter().rposition(|l| l.kind == StackKind::Dielectric).unwrap();
        s.layers[other].thickness = Nm::from_mm(0.02);
        assert!(check(&s).iter().any(|m| m.contains("below the")), "{:?}", check(&s));

        let clean = preset(4, 1.6, PresetKind::Standard).unwrap();
        assert!(check_target(&clean, Some(Nm::from_mm(2.0))).iter().any(|m| m.contains("tolerance")));
        assert!(!check_target(&clean, Some(Nm::from_mm(1.6))).iter().any(|m| m.contains("tolerance")));
        assert!(
            !check_target(&clean, Some(Nm::from_mm(1.7))).iter().any(|m| m.contains("tolerance")),
            "within 10 %"
        );
    }

    fn board_with_content(stack: Stackup) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.stackup = stack;
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![pt(0.0, 0.0), pt(5.0, 0.0)],
            net: NetId(1),
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Mid(1),
            width: Nm::from_mm(0.2),
            points: vec![pt(0.0, 1.0), pt(5.0, 1.0)],
            net: NetId(1),
        });
        pcb.vias.push(Via {
            stitch_area: None,
            locked: false,
            template: None,
            stack: crate::model::ViaStack::Simple,
            hole_tol: [crate::units::Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: crate::model::PadConnect::Rule,
            classes: vec![],
            pos: pt(2.0, 2.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            from: Layer::Top,
            to: Layer::Bottom,
            fill: ViaFill::default(),
            tented: [false; 2],
            backdrill: None,
        });
        pcb
    }

    #[test]
    fn dropping_copper_is_refused_then_forced_with_a_count() {
        let mut pcb = board_with_content(Stackup::with_copper_layers(4));
        let before = pcb.clone();
        let err = apply_stackup(&mut pcb, preset(2, 1.6, PresetKind::Standard).unwrap(), false).unwrap_err();
        assert!(err.contains("Mid-Layer 1") && err.contains("Mid-Layer 2"), "{err}");
        assert_eq!(pcb.stackup, before.stackup, "unchanged on refusal");
        assert_eq!(pcb.tracks.len(), 2);

        let report = apply_stackup(&mut pcb, preset(2, 1.6, PresetKind::Standard).unwrap(), true).unwrap();
        assert_eq!(report.removed_copper, vec![Layer::Mid(1), Layer::Mid(2)]);
        assert_eq!(report.removed_objects, 1, "the Mid-Layer 1 track");
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].layer, Layer::Top, "copper on kept layers stays");
        assert_eq!(pcb.vias.len(), 1, "a through via survives");
        assert_eq!(pcb.stackup.copper_layers(), vec![Layer::Top, Layer::Bottom]);
    }

    #[test]
    fn adding_copper_keeps_all_content_and_reports_added_layers() {
        let mut pcb = board_with_content(Stackup::with_copper_layers(4));
        let report = apply_stackup(&mut pcb, preset(6, 1.6, PresetKind::Standard).unwrap(), false).unwrap();
        assert!(report.removed_copper.is_empty());
        assert_eq!(report.added_copper, vec![Layer::Mid(3), Layer::Mid(4)]);
        assert_eq!(report.removed_objects, 0);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.vias.len(), 1);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn hdi_pair_on_a_dropped_layer_goes_with_it_when_forced() {
        // A 1+N+1 board with a microvia from Top to Mid-Layer 1, dropped to a 2-layer board.
        let mut pcb = board_with_content(preset(6, 1.6, PresetKind::Hdi1N1).unwrap());
        pcb.vias.push(Via {
            stitch_area: None,
            locked: false,
            template: None,
            stack: crate::model::ViaStack::Simple,
            hole_tol: [crate::units::Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: crate::model::PadConnect::Rule,
            classes: vec![],
            pos: pt(3.0, 3.0),
            dia: Nm::from_mm(0.3),
            hole: Nm::from_mm(0.1),
            net: NetId(1),
            from: Layer::Top,
            to: Layer::Mid(1),
            fill: ViaFill::default(),
            tented: [false; 2],
            backdrill: None,
        });
        let report = apply_stackup(&mut pcb, preset(2, 1.6, PresetKind::Standard).unwrap(), true).unwrap();
        assert_eq!(report.removed_copper.len(), 4);
        assert_eq!(pcb.vias.len(), 1, "the microvia to a dropped layer is gone, the through via stays");
    }

    #[test]
    fn impedance_profile_loses_dropped_reference_planes() {
        use crate::model::{ImpedanceKind, ImpedanceLayer, ImpedanceProfile};
        let mut old = Stackup::with_copper_layers(4);
        old.impedance.push(ImpedanceProfile {
            name: "50R".into(),
            kind: ImpedanceKind::Single,
            target_ohm: 50.0,
            tolerance_pct: 10.0,
            layers: vec![
                ImpedanceLayer {
                    layer: Layer::Top,
                    enabled: true,
                    width: Nm::from_mm(0.2),
                    gap: Nm::ZERO,
                    coplanar_gap: Nm::ZERO,
                    ref_above: None,
                    ref_below: Some(Layer::Mid(1)),
                },
                ImpedanceLayer {
                    layer: Layer::Mid(2),
                    enabled: true,
                    width: Nm::from_mm(0.1),
                    gap: Nm::ZERO,
                    coplanar_gap: Nm::ZERO,
                    ref_above: Some(Layer::Mid(1)),
                    ref_below: Some(Layer::Bottom),
                },
            ],
            ..Default::default()
        });
        let mut pcb = Pcb::default();
        pcb.stackup = old;
        apply_stackup(&mut pcb, preset(2, 1.6, PresetKind::Standard).unwrap(), true).unwrap();
        let profile = &pcb.stackup.impedance[0];
        assert_eq!(profile.layers.len(), 1, "the Mid-Layer 2 entry goes");
        assert_eq!(profile.layers[0].ref_below, None, "a dropped reference plane is cleared");
    }

    #[test]
    fn edit_row_changes_fields_and_fills_dk_from_the_library() {
        let lib = MaterialLibrary::builtin();
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        let row = find_row(&s, "Dielectric 2").unwrap();
        edit_row(
            &mut s,
            row,
            &RowEdit {
                thickness_mm: Some(0.2),
                material: Some("Prepreg 1080".into()),
                ..Default::default()
            },
            &lib,
        )
        .unwrap();
        assert!((s.layers[row].thickness.mm64() - 0.2).abs() < 1e-9);
        assert_eq!(s.layers[row].material, "Prepreg 1080");
        assert_eq!(s.layers[row].dk, lib.find("Prepreg 1080").unwrap().dk, "Dk from the library");

        edit_row(
            &mut s,
            row,
            &RowEdit {
                dk: Some(3.9),
                df: Some(0.01),
                dielectric_type: Some("Prepreg".into()),
                ..Default::default()
            },
            &lib,
        )
        .unwrap();
        assert_eq!(s.layers[row].dk, 3.9);
        assert_eq!(s.layers[row].df, 0.01);
        assert_eq!(s.layers[row].dielectric_type, "Prepreg");
    }

    #[test]
    fn edit_row_refuses_bad_values_and_leaves_the_row_alone() {
        let lib = MaterialLibrary::builtin();
        let mut s = preset(4, 1.6, PresetKind::Standard).unwrap();
        let before = s.clone();
        let copper = find_row(&s, "Mid-Layer 1").unwrap();
        assert!(edit_row(
            &mut s,
            copper,
            &RowEdit {
                dk: Some(4.0),
                ..Default::default()
            },
            &lib
        )
        .is_err());
        assert!(edit_row(
            &mut s,
            copper,
            &RowEdit {
                dielectric_type: Some("Core".into()),
                ..Default::default()
            },
            &lib
        )
        .is_err());
        let diel = find_row(&s, "Dielectric 1").unwrap();
        assert!(edit_row(
            &mut s,
            diel,
            &RowEdit {
                dk: Some(0.5),
                ..Default::default()
            },
            &lib
        )
        .is_err());
        assert!(edit_row(
            &mut s,
            diel,
            &RowEdit {
                df: Some(-1.0),
                ..Default::default()
            },
            &lib
        )
        .is_err());
        assert!(edit_row(
            &mut s,
            diel,
            &RowEdit {
                thickness_mm: Some(f64::NAN),
                ..Default::default()
            },
            &lib
        )
        .is_err());
        assert!(edit_row(&mut s, 999, &RowEdit::default(), &lib).is_err());
        assert_eq!(s, before, "a refused edit changes nothing");
    }

    #[test]
    fn rows_are_found_by_name_or_layer_name() {
        let s = preset(4, 1.6, PresetKind::Standard).unwrap();
        assert_eq!(find_row(&s, "mid2"), find_row(&s, "Mid-Layer 2"));
        assert!(find_row(&s, "Mid-Layer 2").is_some());
        assert!(find_row(&s, "Dielectric 3").is_some());
        assert!(find_row(&s, "Mid-Layer 9").is_none());
        assert!(find_row(&s, "nothing").is_none());
    }
}
