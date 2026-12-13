//! 3D checks: `ComponentClearance3D` (the bodies of two components on the same side closer
//! than the rule, or overlapping) and `Height` (a body taller than the rule allows above the board
//! top or below the bottom). The bodies are the footprint meshes: the model files when they load,
//! else the procedural bodies (`footprint_meshes_with`). The pair test runs on triangle meshes
//! (`mesh3d::collide`); the broad phase compares the 2D boxes of the meshes, grown by the clearance.
//!
//! The checks run only when the rule set has an enabled rule of their kind (the 3D meshes cost
//! more than the 2D checks). `check_components` runs the pair test with one gap for the whole
//! board, for the MCP tool. `assembly_collisions` checks the component bodies of the boards of an
//! assembly against the other items (enclosure, other boards).

use super::{DrcOptions, Severity, Violation};
use crate::mesh3d::build::footprint_meshes_with;
use crate::mesh3d::collide::{self, Bvh, V3};
use crate::mesh3d::model_paths::ModelContext;
use crate::model::*;
use crate::project::assembly_ops::AssemblyScene;
use crate::units::{Nm, Pt};

/// Kind name of the body-to-body check.
pub const COMPONENT_3D: &str = "ComponentClearance3D";
/// Kind name of the height check.
pub const HEIGHT: &str = "Height";

/// One placed component: the bodies of its footprint in one hierarchy, its rule properties and
/// the bounds of the bodies (board mm in the 3D frame: x, -y, z up from the board top).
struct Part {
    des: String,
    bottom: bool,
    props: ObjectProps,
    bvh: Bvh,
    lo: V3,
    hi: V3,
}

fn wanted(opts: &DrcOptions, kind: &str) -> bool {
    opts.only.is_empty() || opts.only.iter().any(|k| k == kind)
}

/// Whether the rule set holds an enabled rule of `kind` (the check is opt-in).
fn has_rule(pcb: &Pcb, kind: &str) -> bool {
    pcb.rules.rules.iter().any(|r| r.enabled && r.kind.kind_name() == kind)
}

/// The DRC entry point (`drc::run`): the 3D checks whose rules are enabled.
pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    let pairs = wanted(opts, COMPONENT_3D) && has_rule(pcb, COMPONENT_3D);
    let heights = wanted(opts, HEIGHT) && has_rule(pcb, HEIGHT);
    if !pairs && !heights {
        return out;
    }
    let parts = parts(pcb, &ModelContext::default());
    if pairs {
        let grow = max_clearance(pcb);
        pair_violations(&parts, grow, &|a, b| pcb.rules.component_clearance_3d(&a.props, &b.props), &mut out);
    }
    if heights {
        height_violations(pcb, &parts, &mut out);
    }
    out
}

/// Every pair of components on one side closer than `min` (or overlapping) for the whole board,
/// whatever the rule set says. `min` 0 reports overlaps only. Used by the MCP tool.
pub fn check_components(pcb: &Pcb, min: Nm, ctx: &ModelContext) -> Vec<Violation> {
    let parts = parts(pcb, ctx);
    let mut out = vec![];
    pair_violations(&parts, min, &|_, _| min, &mut out);
    out
}

/// The largest `ComponentClearance3D` value of any rule, or the default.
fn max_clearance(pcb: &Pcb) -> Nm {
    let default = match default_kind(COMPONENT_3D) {
        Some(RuleKind::ComponentClearance3D { min }) => min,
        _ => Nm::ZERO,
    };
    pcb.rules
        .rules
        .iter()
        .filter_map(|r| match &r.kind {
            RuleKind::ComponentClearance3D { min } => Some(*min),
            _ => None,
        })
        .fold(default, Nm::max)
}

/// The placed components with bodies, in the order of the footprints.
fn parts(pcb: &Pcb, ctx: &ModelContext) -> Vec<Part> {
    pcb.footprints
        .iter()
        .filter_map(|fp| {
            let (meshes, _) = footprint_meshes_with(pcb, fp, ctx);
            let bvh = Bvh::from_meshes(&meshes);
            let (lo, hi) = bvh.bounds()?;
            let side = if fp.bottom { Layer::Bottom } else { Layer::Top };
            let props = ObjectProps {
                layer: Some(side),
                component: Some(fp.designator.clone()),
                footprint: Some(fp.footprint.clone()),
                component_classes: pcb.classes_of(&fp.designator).into_iter().map(String::from).collect(),
                ..Default::default()
            };
            Some(Part {
                des: fp.designator.clone(),
                bottom: fp.bottom,
                props,
                bvh,
                lo,
                hi,
            })
        })
        .collect()
}

/// Board coordinates (mm) of a point of the 3D frame.
fn board_pt(p: V3) -> Pt {
    [Nm::from_mm(p[0]), Nm::from_mm(-p[1])]
}

/// Pairs of components on one side whose bodies come within the gap of `min_of` or overlap.
/// Broad phase: the xy boxes of the bodies, grown by `grow`.
fn pair_violations(parts: &[Part], grow: Nm, min_of: &dyn Fn(&Part, &Part) -> Nm, out: &mut Vec<Violation>) {
    let g = grow.mm64().max(0.0);
    for (i, a) in parts.iter().enumerate() {
        for b in &parts[i + 1..] {
            if a.bottom != b.bottom {
                continue;
            }
            let near = a.lo[0] <= b.hi[0] + g && b.lo[0] <= a.hi[0] + g && a.lo[1] <= b.hi[1] + g && b.lo[1] <= a.hi[1] + g;
            if !near {
                continue;
            }
            let min = min_of(a, b).mm64();
            let Some(c) = collide::mesh_distance(&a.bvh, &b.bvh, min.max(0.0)) else {
                continue;
            };
            if c.distance > 0.0 && c.distance >= min {
                continue;
            }
            let message = if c.distance <= 0.0 {
                format!("Bodies of {} and {} overlap", a.des, b.des)
            } else {
                format!("3D clearance {:.3}mm < {:.3}mm between {} and {}", c.distance, min, a.des, b.des)
            };
            let mid = [(c.a[0] + c.b[0]) / 2.0, (c.a[1] + c.b[1]) / 2.0, (c.a[2] + c.b[2]) / 2.0];
            out.push(Violation {
                rule: COMPONENT_3D.into(),
                severity: Severity::Error,
                message,
                items: vec![],
                at: board_pt(mid),
                layer: a.props.layer,
            });
        }
    }
}

/// Bodies taller than the Height rule of their component. The first enabled rule (by priority)
/// whose scope matches the component and whose side is the component's side (or any side) gives
/// the limit; components no rule covers are not checked.
fn height_violations(pcb: &Pcb, parts: &[Part], out: &mut Vec<Violation>) {
    let th = pcb.stackup.total_thickness().mm64();
    let rules: Vec<&Rule> = pcb
        .rules
        .rules
        .iter()
        .filter(|r| r.enabled && matches!(r.kind, RuleKind::Height { .. }))
        .collect();
    for p in parts {
        let limit = rules
            .iter()
            .filter_map(|r| match &r.kind {
                RuleKind::Height { max, side } if r.scope.matches(&p.props) && (side.is_none() || *side == p.props.layer) => Some((r.priority, *max)),
                _ => None,
            })
            .min_by_key(|(prio, _)| *prio)
            .map(|(_, max)| max);
        let Some(max) = limit else { continue };
        // Top: the body rises from the board top (z = 0). Bottom: it hangs below the board bottom.
        let height = if p.bottom { -th - p.lo[2] } else { p.hi[2] };
        if height > max.mm64() {
            let side = if p.bottom { "bottom" } else { "top" };
            let mid = [(p.lo[0] + p.hi[0]) / 2.0, (p.lo[1] + p.hi[1]) / 2.0, 0.0];
            out.push(Violation {
                rule: HEIGHT.into(),
                severity: Severity::Error,
                message: format!("Height {:.3}mm > {:.3}mm on {} ({side} side)", height, max.mm64(), p.des),
                items: vec![],
                at: board_pt(mid),
                layer: p.props.layer,
            });
        }
    }
}

/// Collisions between the component bodies of the boards of an assembly and the other items of
/// the assembly (an enclosure, another board). Each result is (item a, item b, distance mm) with
/// the distance 0 for an overlap. Only pairs closer than `min_mm` (or overlapping) are listed.
/// `scene` must be built for `asm` (`AssemblyScene::refresh`); a part belongs to the item whose
/// name is the longest prefix of the part's name followed by " / ".
pub fn assembly_collisions(asm: &Assembly, scene: &AssemblyScene, min_mm: f64) -> Vec<(String, String, f64)> {
    struct Piece {
        owner: usize,
        body: bool,
        bvh: Bvh,
        lo: V3,
        hi: V3,
    }
    let owner_of = |name: &str| -> Option<usize> {
        asm.items
            .iter()
            .enumerate()
            .filter(|(_, it)| name.starts_with(&format!("{} / ", it.name)))
            .max_by_key(|(_, it)| it.name.len())
            .map(|(i, _)| i)
    };
    let is_board = |i: usize| matches!(asm.items[i].source, AssemblySource::Board { .. });
    let mut pieces = Vec::new();
    // The scene keeps its meshes in item coordinates: the check needs them placed.
    let world = scene.world_parts();
    for part in &world {
        let Some(owner) = owner_of(&part.name) else {
            continue;
        };
        let bvh = Bvh::from_meshes(std::slice::from_ref(&part.mesh));
        let Some((lo, hi)) = bvh.bounds() else {
            continue;
        };
        pieces.push(Piece {
            owner,
            body: is_board(owner) && part.kind == "body",
            bvh,
            lo,
            hi,
        });
    }
    let g = min_mm.max(0.0);
    let mut out = Vec::new();
    for (i, a) in pieces.iter().enumerate().filter(|(_, p)| p.body) {
        for (j, b) in pieces.iter().enumerate() {
            // Two board bodies are tested once: from the earlier one.
            if b.owner == a.owner || (b.body && j < i) {
                continue;
            }
            let near = (0..3).all(|k| a.lo[k] <= b.hi[k] + g && b.lo[k] <= a.hi[k] + g);
            if !near {
                continue;
            }
            let Some(c) = collide::mesh_distance(&a.bvh, &b.bvh, g) else {
                continue;
            };
            if c.distance <= 0.0 || c.distance < min_mm {
                out.push((asm.items[a.owner].name.clone(), asm.items[b.owner].name.clone(), c.distance));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh3d::build::NamedMesh;
    use crate::mesh3d::Mesh;
    use crate::model::{Body3d, BodyKind, Footprint, FootprintDef};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// A footprint definition with one box body of `w` x `d` x `h` mm, centred on the origin.
    fn box_def(name: &str, w: f64, d: f64, h: f64) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            prefix: "U".into(),
            bodies: vec![Body3d {
                kind: BodyKind::Box,
                offset: [mm(0.0), mm(0.0)],
                size: [mm(w), mm(d)],
                height: mm(h),
                standoff: mm(0.0),
                color: [120, 120, 120],
                alpha: 255,
            }],
            ..Default::default()
        }
    }

    fn fp(def: &str, des: &str, x: f64, bottom: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def.into(),
            designator: des.into(),
            comment: String::new(),
            pos: [mm(x), mm(20.0)],
            rot_deg: 0.0,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    /// Two 2 mm bodies centred at x = 20 and x = 20 + spacing (mm).
    fn two_bodies(spacing: f64) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("BOX".into(), box_def("BOX", 2.0, 2.0, 1.0));
        pcb.footprints = vec![fp("BOX", "U1", 20.0, false), fp("BOX", "U2", 20.0 + spacing, false)];
        pcb
    }

    /// Enables the 3D clearance rule with `min` for every pair.
    fn enable_clearance(pcb: &mut Pcb, min: f64) {
        for r in pcb.rules.rules.iter_mut().filter(|r| r.kind.kind_name() == COMPONENT_3D) {
            r.enabled = true;
            r.kind = RuleKind::ComponentClearance3D { min: mm(min) };
        }
    }

    fn only(kind: &str) -> DrcOptions {
        DrcOptions {
            only: vec![kind.into()],
            max: 0,
        }
    }

    #[test]
    fn bodies_0_3_mm_apart_violate_0_5_and_pass_0_2() {
        let pcb = two_bodies(2.3);
        let ctx = ModelContext::default();
        let v = check_components(&pcb, mm(0.5), &ctx);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, COMPONENT_3D);
        assert!(v[0].message.contains("U1") && v[0].message.contains("U2"), "{}", v[0].message);
        assert!(v[0].message.contains("0.300mm"), "{}", v[0].message);
        assert!(check_components(&pcb, mm(0.2), &ctx).is_empty());
    }

    #[test]
    fn overlapping_bodies_are_a_violation_even_with_zero_clearance() {
        let pcb = two_bodies(1.0);
        let v = check_components(&pcb, mm(0.0), &ctx_default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("overlap"), "{}", v[0].message);
    }

    fn ctx_default() -> ModelContext {
        ModelContext::default()
    }

    #[test]
    fn the_drc_rule_runs_only_when_enabled() {
        let mut pcb = two_bodies(2.3);
        assert!(check(&pcb, &only(COMPONENT_3D)).is_empty(), "default rule is disabled");
        enable_clearance(&mut pcb, 0.5);
        assert_eq!(check(&pcb, &only(COMPONENT_3D)).len(), 1);
        enable_clearance(&mut pcb, 0.2);
        assert!(check(&pcb, &only(COMPONENT_3D)).is_empty());
    }

    #[test]
    fn opposite_sides_are_not_compared() {
        let mut pcb = two_bodies(1.0);
        pcb.footprints[1].bottom = true;
        assert!(check_components(&pcb, mm(0.5), &ctx_default()).is_empty());
    }

    #[test]
    fn height_rule_flags_a_tall_body_on_its_side_only() {
        let mut pcb = two_bodies(5.0);
        pcb.footprints[1].bottom = true; // U2 hangs below the board
                                         // Body height 1 mm: a 0.5 mm limit on the top side flags U1 only.
        pcb.rules.rules.push(Rule {
            name: "Top height".into(),
            enabled: true,
            priority: 1,
            scope: Scope::All,
            scope2: Scope::All,
            kind: RuleKind::Height {
                max: mm(0.5),
                side: Some(Layer::Top),
            },
        });
        let rule = pcb.rules.rules.len() - 1;
        let v = check(&pcb, &only(HEIGHT));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("U1") && v[0].message.contains("1.000mm"), "{}", v[0].message);
        // A limit of 2 mm passes; a bottom-side limit of 0.5 mm flags U2.
        pcb.rules.rules[rule].kind = RuleKind::Height { max: mm(2.0), side: None };
        assert!(check(&pcb, &only(HEIGHT)).is_empty());
        pcb.rules.rules[rule].kind = RuleKind::Height {
            max: mm(0.5),
            side: Some(Layer::Bottom),
        };
        let v = check(&pcb, &only(HEIGHT));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("U2") && v[0].message.contains("bottom"), "{}", v[0].message);
    }

    /// Axis-aligned box mesh (12 triangles, positions as given).
    fn box_mesh(lo: V3, hi: V3) -> Mesh {
        let c = |i: usize| [[lo[0], hi[0]][i & 1], [lo[1], hi[1]][(i >> 1) & 1], [lo[2], hi[2]][(i >> 2) & 1]].map(|v| v as f32);
        let positions: Vec<[f32; 3]> = (0..8).map(c).collect();
        // Corner i is (x: bit 0, y: bit 1, z: bit 2); two triangles per face.
        let indices = vec![
            0, 1, 3, 0, 3, 2, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6, 4, 1, 3, 7, 1, 7, 5,
        ];
        Mesh {
            normals: vec![[0.0, 0.0, 1.0]; 8],
            positions,
            indices,
            color: [0, 0, 0, 255],
        }
    }

    #[test]
    fn assembly_board_body_against_enclosure() {
        let board = crate::project::assembly_ops::new_item("Board", AssemblySource::Board { doc: 1 });
        let case = crate::project::assembly_ops::new_item("Case", AssemblySource::Model { path: "case.stl".into() });
        let asm = Assembly {
            items: vec![board, case],
            ..Default::default()
        };
        let mut scene = AssemblyScene::default();
        scene.parts = vec![
            NamedMesh {
                name: "Board / U1 body 1".into(),
                kind: "body",
                mesh: box_mesh([0.0; 3], [1.0; 3]),
            },
            // The board solid is not a component body: it is not checked.
            NamedMesh {
                name: "Board / Board".into(),
                kind: "board",
                mesh: box_mesh([-1.0, -1.0, -0.2], [2.0, 2.0, 0.0]),
            },
            NamedMesh {
                name: "Case / wall".into(),
                kind: "model",
                mesh: box_mesh([1.3, 0.0, 0.0], [2.3, 1.0, 1.0]),
            },
        ];
        let v = assembly_collisions(&asm, &scene, 0.5);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!((v[0].0.as_str(), v[0].1.as_str()), ("Board", "Case"));
        assert!((v[0].2 - 0.3).abs() < 1e-6, "{}", v[0].2); // f32 mesh coordinates
        assert!(assembly_collisions(&asm, &scene, 0.2).is_empty());
    }
}
