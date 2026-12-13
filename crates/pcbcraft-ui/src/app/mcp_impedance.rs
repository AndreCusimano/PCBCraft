//! MCP tools for impedance: calculate the impedance of a track on a layer, solve the
//! width for a target, and keep the impedance profiles of a PCB's stack-up (get / add / update / remove).
//! Profile edits go through the board's undo history.

use super::*;
use crate::board::impedance::{self, ImpedanceResult};
use crate::model::{DocKind, Document, ImpedanceKind, ImpedanceLayer, ImpedanceProfile, Layer, Pcb, Stackup};
use crate::units::Nm;
use serde_json::{json, Value};

type R = Result<Value, String>;

/// Names of the tools of this area (kept in step with `tools()`).
const TOOL_NAMES: [&str; 3] = ["impedance_calc", "impedance_solve", "impedance_profiles"];

const KIND_NAMES: &str = "single, differential, coplanar_single, coplanar_differential";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let layer = json!({"type": "string", "description": "Signal copper layer, e.g. Top, Mid1, Bottom"});
    let kind = json!({"type": "string", "enum": ["single", "differential", "coplanar_single", "coplanar_differential"], "description": "Default single"});
    let mm = |d: &str| json!({"type": "number", "description": d});
    let refs = json!({
        "ref_above": {"type": ["string", "null"], "description": "Plane above the signal (copper layer name). Omitted = the adjacent copper above; null = none"},
        "ref_below": {"type": ["string", "null"], "description": "Plane below the signal. Omitted = the adjacent copper below; null = none"}
    });
    // Properties shared by the geometry tools: document, layer, kind, gap, coplanar gap and references.
    let geometry = |extra: Value| {
        let mut p = json!({
            "document": doc.clone(),
            "layer": layer.clone(),
            "kind": kind.clone(),
            "gap": mm("Differential pair gap, edge to edge (mm); needed for differential kinds"),
            "coplanar_gap": mm("Gap to the coplanar ground (mm); needed for coplanar kinds"),
        });
        for source in [&refs, &extra] {
            for (k, v) in source.as_object().into_iter().flatten() {
                p[k] = v.clone();
            }
        }
        p
    };
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let calc_props = geometry(json!({"width": mm("Track width (mm)")}));
    let mut solve_props = geometry(json!({}));
    solve_props["target_ohm"] = mm("Target impedance (ohm); differential target for differential kinds");
    let layer_item = json!({
        "type": "object",
        "properties": {
            "layer": {"type": "string"},
            "enabled": {"type": "boolean", "description": "Default true"},
            "width": mm("Track width (mm); omitted = the width that meets the target"),
            "gap": mm("Differential gap (mm)"),
            "coplanar_gap": mm("Coplanar ground gap (mm)"),
            "ref_above": {"type": ["string", "null"]},
            "ref_below": {"type": ["string", "null"]}
        },
        "required": ["layer"]
    });
    vec![
        t(
            "impedance_calc",
            "Calculate the impedance of a track on a signal layer of the stack-up: single-ended Z0, differential Zdiff for the differential kinds, effective Dk, delay (ps/mm) and whether it is a stripline. Microstrip (one reference) uses Hammerstad-Jensen with the thickness correction and a solder-mask correction on an outer open side; stripline (both references) uses IPC-2141A; coplanar kinds use the CPW / CPWG elliptic formulas.",
            calc_props,
            &["layer", "width"],
        ),
        t(
            "impedance_solve",
            "Find the track width that gives a target impedance on a layer of the stack-up (differential target for the differential kinds, keeping the gap). Width is rounded to 0.1 um, searched in 1 um .. 10 mm. Returns the width and the impedance at that width.",
            solve_props,
            &["layer", "target_ohm"],
        ),
        t(
            "impedance_profiles",
            "Impedance profiles of a PCB's stack-up (e.g. 50R SE, 90R USB, 100R LVDS). action get lists them with the impedance and the solved width per layer; add creates one (name, kind, target_ohm, tolerance_pct and layers; a layer without a width gets the width that meets the target); update changes the given fields of the profile named by name (layers, when given, replace the list); remove deletes the profile named by name.",
            json!({
                "document": doc,
                "action": {"type": "string", "enum": ["get", "add", "update", "remove"], "description": "Default get"},
                "name": {"type": "string", "description": "Profile name (add, update, remove)"},
                "new_name": {"type": "string", "description": "New profile name (update)"},
                "kind": kind,
                "target_ohm": mm("Target impedance (ohm)"),
                "tolerance_pct": mm("Tolerance (percent); default 10"),
                "layers": {"type": "array", "items": layer_item}
            }),
            &[],
        ),
    ]
}

fn text_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn req_text(a: &Value, k: &str) -> Result<String, String> {
    text_arg(a, k).map(str::to_string).ok_or_else(|| format!("'{k}' (text) is required"))
}

/// A millimetre number; absent or null gives None, a non-number is an error.
fn mm_arg(a: &Value, k: &str) -> Result<Option<f64>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| format!("'{k}' must be a number (mm)")),
    }
}

fn kind_from(name: &str) -> Result<ImpedanceKind, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "single" | "se" => Ok(ImpedanceKind::Single),
        "differential" | "diff" => Ok(ImpedanceKind::Differential),
        "coplanar_single" | "coplanar" => Ok(ImpedanceKind::CoplanarSingle),
        "coplanar_differential" => Ok(ImpedanceKind::CoplanarDifferential),
        _ => Err(format!("unknown kind '{name}' (use {KIND_NAMES})")),
    }
}

fn kind_arg(a: &Value) -> Result<ImpedanceKind, String> {
    match text_arg(a, "kind") {
        None => Ok(ImpedanceKind::Single),
        Some(s) => kind_from(s),
    }
}

fn kind_name(k: ImpedanceKind) -> &'static str {
    match k {
        ImpedanceKind::Single => "single",
        ImpedanceKind::Differential => "differential",
        ImpedanceKind::CoplanarSingle => "coplanar_single",
        ImpedanceKind::CoplanarDifferential => "coplanar_differential",
    }
}

fn layer_named(name: &str) -> Result<Layer, String> {
    Layer::from_name(name.trim()).ok_or_else(|| format!("unknown layer '{name}'"))
}

/// A layer name. Absent = `default`; null or empty = None; anything else must name a layer.
fn ref_arg(a: &Value, k: &str, default: Option<Layer>) -> Result<Option<Layer>, String> {
    match a.get(k) {
        None => Ok(default),
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => layer_named(s).map(Some),
        Some(_) => Err(format!("'{k}' must be a layer name or null")),
    }
}

/// The geometry of one layer from tool arguments. The references default to the adjacent copper
/// layers of the stack when they are not given.
fn geometry_arg(stack: &Stackup, a: &Value, width: Option<Nm>) -> Result<ImpedanceLayer, String> {
    let layer = layer_named(&req_text(a, "layer")?)?;
    let (def_above, def_below) = impedance::default_refs(stack, layer);
    Ok(ImpedanceLayer {
        layer,
        enabled: true,
        width: width.unwrap_or(Nm::ZERO),
        gap: Nm::from_mm(mm_arg(a, "gap")?.unwrap_or(0.0)),
        coplanar_gap: Nm::from_mm(mm_arg(a, "coplanar_gap")?.unwrap_or(0.0)),
        ref_above: ref_arg(a, "ref_above", def_above)?,
        ref_below: ref_arg(a, "ref_below", def_below)?,
    })
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn r4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn result_json(r: &ImpedanceResult) -> Value {
    json!({
        "z0_ohm": r2(r.z0),
        "zdiff_ohm": r.zdiff.map(r2),
        "er_eff": r4(r.er_eff),
        "delay_ps_per_mm": r4(r.delay_ps_per_mm),
        "stripline": r.stripline,
    })
}

fn width_json(w: Option<Nm>) -> Value {
    w.map_or(Value::Null, |w| json!(r4(w.mm64())))
}

/// Parses the `layers` array of a profile. A layer without a width gets the width that meets `target`
/// (an error when no width does).
fn layers_arg(stack: &Stackup, a: &Value, kind: ImpedanceKind, target: f64) -> Result<Vec<ImpedanceLayer>, String> {
    let Some(items) = a.get("layers").and_then(Value::as_array) else {
        return if a.get("layers").is_none() {
            Ok(vec![])
        } else {
            Err("'layers' must be a list of objects".into())
        };
    };
    items
        .iter()
        .map(|item| {
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let width = mm_arg(item, "width")?.map(Nm::from_mm);
            let mut g = geometry_arg(stack, item, width)?;
            g.enabled = enabled;
            if width.is_none() {
                let w = impedance::solve_width(stack, kind, &g, target)
                    .ok_or_else(|| format!("no width on {} gives {target} ohm; give 'width' or change the target", g.layer.name()))?;
                g.width = w;
            }
            Ok(g)
        })
        .collect()
}

fn profile_json(stack: &Stackup, p: &ImpedanceProfile) -> Value {
    let table = impedance::profile_table(stack, p);
    let layers: Vec<Value> = p
        .layers
        .iter()
        .zip(table)
        .map(|(g, (layer, res, solved))| {
            json!({
                "layer": layer.name(),
                "enabled": g.enabled,
                "width_mm": r4(g.width.mm64()),
                "gap_mm": r4(g.gap.mm64()),
                "coplanar_gap_mm": r4(g.coplanar_gap.mm64()),
                "ref_above": g.ref_above.map(|l| l.name()),
                "ref_below": g.ref_below.map(|l| l.name()),
                "result": res.as_ref().map(result_json),
                "solved_width_mm": width_json(solved),
            })
        })
        .collect();
    json!({
        "name": p.name,
        "kind": kind_name(p.kind),
        "target_ohm": p.target_ohm,
        "tolerance_pct": p.tolerance_pct,
        "layers": layers,
    })
}

impl WorkbenchApp {
    /// The PCB with this document id (read only).
    fn impedance_pcb(&self, id: u64) -> Result<&Pcb, String> {
        match find_doc(&self.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => Ok(p),
            _ => Err("Not a PCB".into()),
        }
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_impedance(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !TOOL_NAMES.contains(&tool) {
            return None;
        }
        Some(self.impedance_call(tool, a))
    }

    fn impedance_call(&mut self, tool: &str, a: &Value) -> R {
        let id = self.mcp_find_doc(a, Some(2))?;
        match tool {
            "impedance_calc" => {
                let width = mm_arg(a, "width")?.ok_or("'width' (mm) is required")?;
                let kind = kind_arg(a)?;
                let stack = &self.impedance_pcb(id)?.stackup;
                let g = geometry_arg(stack, a, Some(Nm::from_mm(width)))?;
                let r = impedance::calc(stack, kind, &g).ok_or("no impedance for this geometry (layer, reference planes, gaps)")?;
                Ok(json!({
                    "layer": g.layer.name(),
                    "kind": kind_name(kind),
                    "width_mm": width,
                    "ref_above": g.ref_above.map(|l| l.name()),
                    "ref_below": g.ref_below.map(|l| l.name()),
                    "result": result_json(&r),
                }))
            }
            "impedance_solve" => {
                let target = mm_arg(a, "target_ohm")?.ok_or("'target_ohm' is required")?;
                let kind = kind_arg(a)?;
                let stack = &self.impedance_pcb(id)?.stackup;
                let g = geometry_arg(stack, a, None)?;
                let w = impedance::solve_width(stack, kind, &g, target).ok_or_else(|| format!("no width in 1 um .. 10 mm gives {target} ohm"))?;
                let g2 = ImpedanceLayer { width: w, ..g.clone() };
                let r = impedance::calc(stack, kind, &g2).ok_or("no impedance at the solved width")?;
                Ok(json!({
                    "layer": g.layer.name(),
                    "kind": kind_name(kind),
                    "target_ohm": target,
                    "width_mm": r4(w.mm64()),
                    "ref_above": g.ref_above.map(|l| l.name()),
                    "ref_below": g.ref_below.map(|l| l.name()),
                    "result": result_json(&r),
                }))
            }
            "impedance_profiles" => self.impedance_profiles(id, a),
            _ => Err(format!("unknown tool {tool}")),
        }
    }

    fn impedance_profiles(&mut self, id: u64, a: &Value) -> R {
        let action = text_arg(a, "action").unwrap_or("get").to_ascii_lowercase();
        match action.as_str() {
            "get" => {
                let p = self.impedance_pcb(id)?;
                let profiles: Vec<Value> = p.stackup.impedance.iter().map(|pr| profile_json(&p.stackup, pr)).collect();
                Ok(json!({"profiles": profiles}))
            }
            "add" => {
                let name = req_text(a, "name")?;
                let kind = kind_arg(a)?;
                let target = mm_arg(a, "target_ohm")?.ok_or("'target_ohm' is required to add a profile")?;
                let tolerance = mm_arg(a, "tolerance_pct")?.unwrap_or(10.0) as f32;
                let stack = self.impedance_pcb(id)?.stackup.clone();
                if stack.impedance.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("a profile called '{name}' already exists"));
                }
                let layers = layers_arg(&stack, a, kind, target)?;
                self.mcp_edit_pcb(id, move |p| {
                    p.stackup.impedance.push(ImpedanceProfile {
                        name: name.clone(),
                        kind,
                        target_ohm: target as f32,
                        tolerance_pct: tolerance,
                        layers,
                        ..Default::default()
                    });
                    Ok(json!({"added": name, "profiles": p.stackup.impedance.len()}))
                })
            }
            "update" => {
                let name = req_text(a, "name")?;
                let stack = self.impedance_pcb(id)?.stackup.clone();
                let idx = stack
                    .impedance
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(&name))
                    .ok_or_else(|| format!("no profile called '{name}'"))?;
                let current = stack.impedance[idx].clone();
                let kind = match text_arg(a, "kind") {
                    Some(s) => kind_from(s)?,
                    None => current.kind,
                };
                let target = mm_arg(a, "target_ohm")?.unwrap_or(current.target_ohm as f64);
                let tolerance = mm_arg(a, "tolerance_pct")?.map_or(current.tolerance_pct, |t| t as f32);
                let new_name = text_arg(a, "new_name").map_or(name.clone(), str::to_string);
                if new_name != name && stack.impedance.iter().any(|p| p.name.eq_ignore_ascii_case(&new_name)) {
                    return Err(format!("a profile called '{new_name}' already exists"));
                }
                let layers = if a.get("layers").is_some() {
                    layers_arg(&stack, a, kind, target)?
                } else {
                    current.layers.clone()
                };
                let applies_to = current.applies_to.clone();
                self.mcp_edit_pcb(id, move |p| {
                    let slot = &mut p.stackup.impedance[idx];
                    *slot = ImpedanceProfile {
                        name: new_name.clone(),
                        kind,
                        target_ohm: target as f32,
                        tolerance_pct: tolerance,
                        layers,
                        applies_to,
                    };
                    Ok(json!({"updated": new_name, "profiles": p.stackup.impedance.len()}))
                })
            }
            "remove" => {
                let name = req_text(a, "name")?;
                let idx = self
                    .impedance_pcb(id)?
                    .stackup
                    .impedance
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(&name))
                    .ok_or_else(|| format!("no profile called '{name}'"))?;
                self.mcp_edit_pcb(id, move |p| {
                    p.stackup.impedance.remove(idx);
                    Ok(json!({"removed": name, "profiles": p.stackup.impedance.len()}))
                })
            }
            _ => Err(format!("unknown action '{action}' (use get, add, update or remove)")),
        }
    }
}
