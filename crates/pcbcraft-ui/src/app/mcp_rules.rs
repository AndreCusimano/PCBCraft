//! MCP tools for design rules: read, replace, add, remove, enable and query the rules of a
//! PCB. Values are mm numbers in JSON. Edits go through the board's undo history.

use super::*;
#[cfg(test)]
use crate::model::NetId;
use crate::model::{default_kind, CornerShape, DocKind, Layer, ObjectProps, Pcb, Rule, RuleKind, RuleSet, Scope, DEFAULT_KIND_NAMES};
use crate::units::Nm;
use serde_json::{json, Value};

type R = Result<Value, String>;

const RULE_HELP: &str = "A rule object: {name, kind, enabled?, priority? (1 = highest), scope?, scope2?, values?}. \
kind is one of Clearance, Width, RoutingVias, HoleSize, MinimumAnnularRing, HoleToHoleClearance, \
BoardOutlineClearance, ComponentClearance, SilkToSolderMaskClearance, ShortCircuit, UnRoutedNet, RoutingLayers, \
PolygonClearance, PolygonConnect, DiffPairsRouting, MatchedLengths, SolderMaskExpansion, PasteMaskExpansion, \
ViaTenting, SolderMaskSliver, Microvia, ComponentClearance3D (values min), Height (values max, side \"Top Layer\" or \"Bottom Layer\" or null), \
ClassClearance (values pairs: [{a, b, mm}], a and b net class names or \"*\"), ReturnPath (values classes, max_gap_crossing), AcuteAngle (values min_deg). scope and scope2 are \"all\" or one of \
{\"net\": \"GND\"}, {\"net_class\": \"Power\"}, {\"layer\": \"Top Layer\"}, {\"component\": \"R1\"}, \
{\"footprint\": \"R_0603\"}, {\"component_class\": \"Power\"}, {\"and\": [scope, ...]}; scope2 is used by pair rules (clearance, hole-to-hole, \
component clearance, short circuit). values holds the numbers in mm (see get_rules); missing values take the \
default of the kind.";

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let rule = json!({"type": "object", "description": RULE_HELP});
    vec![
        t(
            "get_rules",
            "List the design rules of a PCB (the rule set, with values in mm) and any problems found by validation.",
            json!({"document": doc}),
            &[],
        ),
        t(
            "set_rules",
            "Replace the whole design rule set of a PCB. Validated first: nothing changes if a rule is invalid.",
            json!({
                "document": doc,
                "rule_set": {"type": "string", "description": "Name of the rule set (kept when omitted)"},
                "rules": {"type": "array", "items": rule.clone()}
            }),
            &["rules"],
        ),
        t(
            "add_rule",
            "Add one design rule to a PCB. A rule without a priority takes the priority of the first existing rule of the same kind, so scope specificity decides between them.",
            json!({"document": doc, "rule": rule.clone()}),
            &["rule"],
        ),
        t(
            "remove_rule",
            "Remove the design rule with this name.",
            json!({"document": doc, "name": {"type": "string"}}),
            &["name"],
        ),
        t(
            "enable_rule",
            "Turn a design rule on or off by name. Disabled rules are ignored by every lookup.",
            json!({"document": doc, "name": {"type": "string"}, "enabled": {"type": "boolean"}}),
            &["name", "enabled"],
        ),
        t(
            "query_rule",
            "Find the design rule that applies to an object (or a pair of objects for pair rules such as Clearance). Returns the winning enabled rule or null. The net class of a net is looked up on the board when only the net is given.",
            json!({
                "document": doc,
                "kind": {"type": "string", "description": "Rule kind, e.g. Clearance, Width, RoutingVias"},
                "a": {"type": "object", "description": "First object: {net?, net_class?, layer?, component?, footprint?}"},
                "b": {"type": "object", "description": "Second object for pair rules (same fields as a); omit for a unary lookup"}
            }),
            &["kind", "a"],
        ),
    ]
}

fn text_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A length in mm from a JSON number, stored as exact nanometres.
fn mm_arg(v: &Value, k: &str) -> Result<Nm, String> {
    v.get(k)
        .and_then(Value::as_f64)
        .map(Nm::from_mm)
        .ok_or_else(|| format!("'{k}' (a number, mm) is required"))
}

fn bool_arg(v: &Value, k: &str) -> Result<bool, String> {
    v.get(k).and_then(Value::as_bool).ok_or_else(|| format!("'{k}' (true or false) is required"))
}

fn u8_arg(v: &Value, k: &str) -> Result<u8, String> {
    v.get(k)
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| format!("'{k}' (a whole number, 0-255) is required"))
}

pub(super) fn scope_json(s: &Scope) -> Value {
    match s {
        Scope::All => json!("all"),
        Scope::Net(n) => json!({"net": n}),
        Scope::NetClass(c) => json!({"net_class": c}),
        Scope::Layer(l) => json!({"layer": l.name()}),
        Scope::Component(d) => json!({"component": d}),
        Scope::Footprint(f) => json!({"footprint": f}),
        Scope::And(parts) => json!({"and": parts.iter().map(scope_json).collect::<Vec<_>>()}),
        Scope::ComponentClass(c) => json!({"component_class": c}),
        Scope::ViaClass(c) => json!({"via_class": c}),
        Scope::PadClass(c) => json!({"pad_class": c}),
        Scope::LayerClass(c) => json!({"layer_class": c}),
        Scope::Query(q) => json!({"query": q}),
    }
}

pub(super) fn scope_from_json(v: &Value) -> Result<Scope, String> {
    if v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case("all")) {
        return Ok(Scope::All);
    }
    let obj = v.as_object().ok_or("A scope is \"all\" or an object such as {\"net\": \"GND\"}")?;
    let mut it = obj.iter();
    let (key, val) = match (it.next(), it.next()) {
        (Some(kv), None) => kv,
        _ => return Err("A scope object has exactly one key (net, net_class, layer, component, component_class, footprint or and)".into()),
    };
    let text = || val.as_str().map(str::to_string).ok_or_else(|| format!("Scope '{key}' needs a text value"));
    Ok(match key.as_str() {
        "net" => Scope::Net(text()?),
        "net_class" => Scope::NetClass(text()?),
        "layer" => {
            let name = text()?;
            Scope::Layer(Layer::from_name(&name).ok_or_else(|| format!("Unknown layer '{name}'"))?)
        }
        "component" => Scope::Component(text()?),
        "component_class" => Scope::ComponentClass(text()?),
        "via_class" => Scope::ViaClass(text()?),
        "pad_class" => Scope::PadClass(text()?),
        "layer_class" => Scope::LayerClass(text()?),
        "query" => Scope::Query(text()?),
        "footprint" => Scope::Footprint(text()?),
        "and" => Scope::And(
            val.as_array()
                .ok_or("Scope 'and' needs a list of scopes")?
                .iter()
                .map(scope_from_json)
                .collect::<Result<_, _>>()?,
        ),
        other => return Err(format!("Unknown scope '{other}'")),
    })
}

/// The numbers of a kind, in mm, under their JSON names.
pub(super) fn kind_values(k: &RuleKind) -> Value {
    let mm = |n: &Nm| n.mm64();
    match k {
        RuleKind::Clearance { min }
        | RuleKind::AnnularRing { min }
        | RuleKind::HoleToHole { min }
        | RuleKind::BoardOutlineClearance { min }
        | RuleKind::ComponentClearance { min }
        | RuleKind::ComponentClearance3D { min }
        | RuleKind::SilkToPad { min }
        | RuleKind::PourClearance { min }
        | RuleKind::SolderMaskSliver { min } => json!({"min": mm(min)}),
        RuleKind::Height { max, side } => json!({"max": mm(max), "side": side.map(|l| l.name())}),
        RuleKind::Width { min, preferred, max } => json!({"min": mm(min), "preferred": mm(preferred), "max": mm(max)}),
        RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } => {
            json!({"min_dia": mm(min_dia), "max_dia": mm(max_dia), "min_hole": mm(min_hole), "max_hole": mm(max_hole)})
        }
        RuleKind::HoleSize { min, max } => json!({"min": mm(min), "max": mm(max)}),
        RuleKind::ShortCircuit { allowed } => json!({"allowed": allowed}),
        RuleKind::UnroutedNet => json!({}),
        RuleKind::RoutingLayers { layers } => json!({"layers": layers.iter().map(|l| l.name()).collect::<Vec<_>>()}),
        RuleKind::PourConnect {
            thermal,
            spoke_width,
            air_gap,
            spokes,
        } => {
            json!({"thermal": thermal, "spoke_width": mm(spoke_width), "air_gap": mm(air_gap), "spokes": spokes})
        }
        RuleKind::DiffPair { width, gap, max_uncoupled } => {
            json!({"width": mm(width), "gap": mm(gap), "max_uncoupled": mm(max_uncoupled)})
        }
        RuleKind::MatchedLength { tolerance } => json!({"tolerance": mm(tolerance)}),
        RuleKind::SolderMaskExpansion { expansion } | RuleKind::PasteMaskExpansion { expansion } => json!({"expansion": mm(expansion)}),
        RuleKind::ViaTenting { tented } => json!({"tented": tented}),
        RuleKind::Microvia {
            max_aspect,
            laser_min_hole,
            laser_max_hole,
            stacked_allowed,
        } => {
            json!({"max_aspect": max_aspect, "laser_min_hole": mm(laser_min_hole), "laser_max_hole": mm(laser_max_hole), "stacked_allowed": stacked_allowed})
        }
        RuleKind::ImpedanceWidth { tolerance_pct } => json!({"tolerance_pct": tolerance_pct}),
        RuleKind::ClassClearance { pairs } => {
            json!({"pairs": pairs.iter().map(|(a, b, v)| json!({"a": a, "b": b, "mm": mm(v)})).collect::<Vec<_>>()})
        }
        RuleKind::ReturnPath { classes, max_gap_crossing } => json!({"classes": classes, "max_gap_crossing": mm(max_gap_crossing)}),
        RuleKind::AcuteAngle { min_deg } => json!({"min_deg": min_deg}),
        RuleKind::RoutingCorners { style, radius_min, radius_max } => {
            let style = match style {
                CornerShape::Diagonal45 => "45",
                CornerShape::Orthogonal90 => "90",
                CornerShape::Arc45 => "arc45",
                CornerShape::ArcAny => "arc_any",
            };
            json!({"style": style, "radius_min": mm(radius_min), "radius_max": mm(radius_max)})
        }
    }
}

/// The kind named `name` with the numbers in `v`. Without `values` the default of the kind is used.
pub(super) fn kind_from_json(name: &str, values: Option<&Value>) -> Result<RuleKind, String> {
    let Some(defaults) = default_kind(name) else {
        return Err(format!("Unknown rule kind '{name}'. Kinds: {}", DEFAULT_KIND_NAMES.join(", ")));
    };
    let Some(v) = values else { return Ok(defaults) };
    let k = match defaults {
        RuleKind::Clearance { .. } => RuleKind::Clearance { min: mm_arg(v, "min")? },
        RuleKind::AnnularRing { .. } => RuleKind::AnnularRing { min: mm_arg(v, "min")? },
        RuleKind::HoleToHole { .. } => RuleKind::HoleToHole { min: mm_arg(v, "min")? },
        RuleKind::BoardOutlineClearance { .. } => RuleKind::BoardOutlineClearance { min: mm_arg(v, "min")? },
        RuleKind::ComponentClearance { .. } => RuleKind::ComponentClearance { min: mm_arg(v, "min")? },
        RuleKind::ComponentClearance3D { .. } => RuleKind::ComponentClearance3D { min: mm_arg(v, "min")? },
        RuleKind::Height { .. } => {
            let side = match v.get("side").and_then(Value::as_str) {
                None => None,
                Some(s) => Some(Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))?),
            };
            RuleKind::Height { max: mm_arg(v, "max")?, side }
        }
        RuleKind::SilkToPad { .. } => RuleKind::SilkToPad { min: mm_arg(v, "min")? },
        RuleKind::PourClearance { .. } => RuleKind::PourClearance { min: mm_arg(v, "min")? },
        RuleKind::Width { .. } => RuleKind::Width {
            min: mm_arg(v, "min")?,
            preferred: mm_arg(v, "preferred")?,
            max: mm_arg(v, "max")?,
        },
        RuleKind::ViaSize { .. } => RuleKind::ViaSize {
            min_dia: mm_arg(v, "min_dia")?,
            max_dia: mm_arg(v, "max_dia")?,
            min_hole: mm_arg(v, "min_hole")?,
            max_hole: mm_arg(v, "max_hole")?,
        },
        RuleKind::HoleSize { .. } => RuleKind::HoleSize {
            min: mm_arg(v, "min")?,
            max: mm_arg(v, "max")?,
        },
        RuleKind::ShortCircuit { .. } => RuleKind::ShortCircuit {
            allowed: bool_arg(v, "allowed")?,
        },
        RuleKind::UnroutedNet => RuleKind::UnroutedNet,
        RuleKind::RoutingLayers { .. } => {
            let names = v
                .get("layers")
                .and_then(Value::as_array)
                .ok_or("'layers' (a list of layer names) is required")?;
            let layers = names
                .iter()
                .map(|n| {
                    let s = n.as_str().unwrap_or_default();
                    Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            RuleKind::RoutingLayers { layers }
        }
        RuleKind::PourConnect { .. } => RuleKind::PourConnect {
            thermal: bool_arg(v, "thermal")?,
            spoke_width: mm_arg(v, "spoke_width")?,
            air_gap: mm_arg(v, "air_gap")?,
            spokes: u8_arg(v, "spokes")?,
        },
        RuleKind::DiffPair { .. } => RuleKind::DiffPair {
            width: mm_arg(v, "width")?,
            gap: mm_arg(v, "gap")?,
            max_uncoupled: mm_arg(v, "max_uncoupled")?,
        },
        RuleKind::MatchedLength { .. } => RuleKind::MatchedLength {
            tolerance: mm_arg(v, "tolerance")?,
        },
        RuleKind::SolderMaskExpansion { .. } => RuleKind::SolderMaskExpansion {
            expansion: mm_arg(v, "expansion")?,
        },
        RuleKind::PasteMaskExpansion { .. } => RuleKind::PasteMaskExpansion {
            expansion: mm_arg(v, "expansion")?,
        },
        RuleKind::ViaTenting { .. } => RuleKind::ViaTenting {
            tented: bool_arg(v, "tented")?,
        },
        RuleKind::SolderMaskSliver { .. } => RuleKind::SolderMaskSliver { min: mm_arg(v, "min")? },
        RuleKind::Microvia { .. } => RuleKind::Microvia {
            max_aspect: v.get("max_aspect").and_then(Value::as_f64).ok_or("'max_aspect' (a number) is required")? as f32,
            laser_min_hole: mm_arg(v, "laser_min_hole")?,
            laser_max_hole: mm_arg(v, "laser_max_hole")?,
            stacked_allowed: bool_arg(v, "stacked_allowed")?,
        },
        RuleKind::ImpedanceWidth { .. } => RuleKind::ImpedanceWidth {
            tolerance_pct: v.get("tolerance_pct").and_then(Value::as_f64).ok_or("'tolerance_pct' (a number) is required")? as f32,
        },
        RuleKind::ClassClearance { .. } => {
            let rows = v.get("pairs").and_then(Value::as_array).ok_or("'pairs' (a list of {a, b, mm}) is required")?;
            let pairs = rows
                .iter()
                .map(|row| {
                    let class = |k: &str| {
                        row.get(k)
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .ok_or_else(|| format!("each pair needs '{k}' (a class name, or \"*\")"))
                    };
                    Ok::<_, String>((class("a")?, class("b")?, mm_arg(row, "mm")?))
                })
                .collect::<Result<Vec<_>, _>>()?;
            RuleKind::ClassClearance { pairs }
        }
        RuleKind::ReturnPath { .. } => {
            let classes = v
                .get("classes")
                .and_then(Value::as_array)
                .ok_or("'classes' (a list of net class names) is required")?
                .iter()
                .map(|c| c.as_str().map(str::to_string).ok_or("class names are text"))
                .collect::<Result<Vec<_>, _>>()?;
            RuleKind::ReturnPath {
                classes,
                max_gap_crossing: mm_arg(v, "max_gap_crossing")?,
            }
        }
        RuleKind::AcuteAngle { .. } => RuleKind::AcuteAngle {
            min_deg: v.get("min_deg").and_then(Value::as_f64).ok_or("'min_deg' (a number of degrees) is required")? as f32,
        },
        RuleKind::RoutingCorners { .. } => RuleKind::RoutingCorners {
            style: match v.get("style").and_then(Value::as_str) {
                Some("45") => CornerShape::Diagonal45,
                Some("90") => CornerShape::Orthogonal90,
                Some("arc45") => CornerShape::Arc45,
                Some("arc_any") => CornerShape::ArcAny,
                _ => return Err("'style' must be one of 45, 90, arc45, arc_any".into()),
            },
            radius_min: mm_arg(v, "radius_min")?,
            radius_max: mm_arg(v, "radius_max")?,
        },
    };
    Ok(k)
}

pub(super) fn rule_json(r: &Rule) -> Value {
    json!({
        "name": r.name,
        "kind": r.kind.kind_name(),
        "enabled": r.enabled,
        "priority": r.priority,
        "scope": scope_json(&r.scope),
        "scope2": scope_json(&r.scope2),
        "values": kind_values(&r.kind),
    })
}

/// Reads one rule object (see `RULE_HELP`). `default_priority` is used when the object has none.
fn rule_from_json(v: &Value, default_priority: u32) -> Result<Rule, String> {
    let name = text_of(v, "name").ok_or("Each rule needs a 'name'")?.to_string();
    let kind_name = text_of(v, "kind").ok_or_else(|| format!("Rule '{name}' needs a 'kind'"))?;
    let kind = kind_from_json(kind_name, v.get("values"))?;
    Ok(Rule {
        name,
        enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        priority: v
            .get("priority")
            .and_then(Value::as_u64)
            .map_or(Ok(default_priority), u32::try_from)
            .map_err(|_| "'priority' is too large")?,
        scope: v.get("scope").map_or(Ok(Scope::All), scope_from_json)?,
        scope2: v.get("scope2").map_or(Ok(Scope::All), scope_from_json)?,
        kind,
    })
}

/// Object properties from a query's `a` or `b`. A net name is looked up on the board for its class.
fn props_arg(v: Option<&Value>, p: &Pcb) -> Result<ObjectProps, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(ObjectProps::default());
    };
    let net = text_of(v, "net").map(str::to_string);
    let mut o = ObjectProps {
        net_classes: net
            .as_deref()
            .and_then(|n| p.net_by_name(n))
            .and_then(|id| p.net(id))
            .map_or_else(Vec::new, |n| n.all_classes().map(str::to_string).collect()),
        net,
        ..Default::default()
    };
    if let Some(c) = text_of(v, "net_class") {
        o.net_classes = vec![c.to_string()];
    }
    if let Some(l) = text_of(v, "layer") {
        o.layer = Some(Layer::from_name(l).ok_or_else(|| format!("Unknown layer '{l}'"))?);
    }
    o.component = text_of(v, "component").map(str::to_string);
    if let Some(d) = o.component.as_deref() {
        o.component_classes = p.classes_of(d).into_iter().map(str::to_string).collect();
    }
    o.footprint = text_of(v, "footprint").map(str::to_string);
    Ok(o)
}

impl WorkbenchApp {
    /// The PCB or rules document a rules tool works on: `document` (name or id), else the open one
    /// (board or rules document), else the first PCB.
    pub(super) fn rules_target(&self, a: &Value) -> Result<u64, String> {
        let ok = |k: &DocKind| matches!(k, DocKind::Pcb(_) | DocKind::Rules(_));
        if let Some(q) = text_of(a, "document") {
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.clone().find(|d| stem(&d.name).eq_ignore_ascii_case(q)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            return if ok(&d.kind) {
                Ok(d.id)
            } else {
                Err(format!("{} is not a PCB or a rules document", d.name))
            };
        }
        if let Some(id) = self.active.filter(|id| find_doc(&self.ws, *id).is_some_and(|d| ok(&d.kind))) {
            return Ok(id);
        }
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no PCB in the workspace yet; create one with create_document".into())
    }

    /// The rule set a target uses (its linked rules document, else the board's own copy).
    pub(super) fn rules_read(&self, id: u64) -> Result<&RuleSet, String> {
        let pi = crate::project::rules_doc::project_of(&self.ws, id).ok_or("No such document")?;
        crate::project::rules_doc::effective(&self.ws.projects[pi], id)
    }

    /// A board for the net and component classes a query needs: the target itself, or the first
    /// board that follows a rules document. None when there is no board.
    fn rules_board(&self, id: u64) -> Option<&Pcb> {
        let pi = crate::project::rules_doc::project_of(&self.ws, id)?;
        let p = &self.ws.projects[pi];
        if let Some(b) = crate::project::rules_doc::board_of(p, id) {
            return Some(b);
        }
        p.docs.iter().find_map(|d| match &d.kind {
            DocKind::Pcb(b) if b.rules_doc == Some(id) => Some(&**b),
            _ => None,
        })
    }

    /// Runs `f` on the rule set of `id` (see `rules_edit_target`): one undo step.
    fn rules_edit(&mut self, id: u64, f: impl FnOnce(&mut RuleSet) -> R) -> R {
        self.rules_edit_target(id, f)
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_rules(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let known = matches!(tool, "get_rules" | "set_rules" | "add_rule" | "remove_rule" | "enable_rule" | "query_rule");
        if !known {
            return None;
        }
        Some(self.rules_call(tool, a))
    }

    fn rules_call(&mut self, tool: &str, a: &Value) -> R {
        let id = self.rules_target(a)?;
        match tool {
            "get_rules" => {
                let rs = self.rules_read(id)?;
                let doc = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
                Ok(json!({
                    "document": doc,
                    "rule_set": rs.name,
                    "rules": rs.rules.iter().map(rule_json).collect::<Vec<_>>(),
                    "problems": rs.validate(),
                }))
            }
            "set_rules" => {
                let list = a.get("rules").and_then(Value::as_array).ok_or("'rules' (a list of rule objects) is required")?;
                let name = match text_of(a, "rule_set") {
                    Some(n) => n.to_string(),
                    None => self.rules_read(id)?.name.clone(),
                };
                let rules = list
                    .iter()
                    .enumerate()
                    .map(|(i, r)| rule_from_json(r, i as u32 + 1))
                    .collect::<Result<Vec<_>, _>>()?;
                let set = RuleSet {
                    name,
                    rules,
                    notes: Default::default(),
                };
                let problems = set.validate();
                if !problems.is_empty() {
                    return Err(format!("Rules not changed: {}", problems.join("; ")));
                }
                let count = set.rules.len();
                self.rules_edit(id, move |rs| {
                    *rs = set;
                    Ok(json!({"rules": count}))
                })
            }
            "add_rule" => {
                let v = a.get("rule").ok_or("'rule' (a rule object) is required")?;
                let rs = self.rules_read(id)?;
                let kind = text_of(v, "kind").unwrap_or_default();
                let default_priority = rs
                    .rules
                    .iter()
                    .find(|r| r.kind.kind_name() == kind)
                    .map(|r| r.priority)
                    .unwrap_or_else(|| rs.rules.iter().map(|r| r.priority).max().unwrap_or(0) + 1);
                let rule = rule_from_json(v, default_priority)?;
                let name = rule.name.clone();
                self.rules_edit_target(id, move |rs| {
                    rs.add(rule)?;
                    let problems = rs.validate();
                    if !problems.is_empty() {
                        return Err(format!("Rule not added: {}", problems.join("; ")));
                    }
                    Ok(json!({"added": name}))
                })
            }
            "remove_rule" => {
                let name = text_of(a, "name").ok_or("'name' is required")?.to_string();
                self.rules_edit_target(id, move |rs| {
                    rs.remove(&name)?;
                    Ok(json!({"removed": name}))
                })
            }
            "enable_rule" => {
                let name = text_of(a, "name").ok_or("'name' is required")?.to_string();
                let enabled = bool_arg(a, "enabled")?;
                self.rules_edit_target(id, move |rs| {
                    rs.set_enabled(&name, enabled)?;
                    Ok(json!({"name": name, "enabled": enabled}))
                })
            }
            "query_rule" => {
                let kind = text_of(a, "kind").ok_or("'kind' is required")?;
                if !DEFAULT_KIND_NAMES.contains(&kind) {
                    return Err(format!("Unknown rule kind '{kind}'. Kinds: {}", DEFAULT_KIND_NAMES.join(", ")));
                }
                let rs = self.rules_read(id)?;
                let fallback = Pcb::default();
                let p = self.rules_board(id).unwrap_or(&fallback);
                let pa = props_arg(a.get("a"), p)?;
                let found = match a.get("b").filter(|v| !v.is_null()) {
                    Some(b) => {
                        let pb = props_arg(Some(b), p)?;
                        rs.rule_for_pair(kind, &pa, &pb)
                    }
                    None => p.rules.rule_for(kind, &pa),
                };
                Ok(json!({"found": found.is_some(), "rule": found.map(rule_json)}))
            }
            _ => Err(format!("Unknown rules tool '{tool}'")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layer;

    #[test]
    fn component_class_scope_round_trips() {
        let s = Scope::And(vec![Scope::ComponentClass("Power".into()), Scope::Layer(Layer::Top)]);
        assert_eq!(scope_from_json(&scope_json(&s)).unwrap(), s);
        assert_eq!(
            scope_from_json(&json!({"component_class": "Power"})).unwrap(),
            Scope::ComponentClass("Power".into())
        );
        assert!(scope_from_json(&json!({"component_class": 3})).is_err());
    }

    #[test]
    fn every_default_rule_survives_json() {
        for r in RuleSet::default_set().rules {
            let back = rule_from_json(&rule_json(&r), r.priority).unwrap();
            assert_eq!(back, r);
        }
    }

    #[test]
    fn scopes_survive_json() {
        let s = Scope::And(vec![Scope::Net("GND".into()), Scope::Layer(Layer::Mid(2)), Scope::NetClass("Power".into())]);
        assert_eq!(scope_from_json(&scope_json(&s)).unwrap(), s);
        assert_eq!(scope_from_json(&json!("all")).unwrap(), Scope::All);
        assert!(scope_from_json(&json!({"net": "A", "layer": "Top"})).is_err());
    }

    #[test]
    fn query_fills_net_class_from_the_board() {
        let mut p = Pcb::default();
        let id = p.add_net("VCC", "Power");
        assert_eq!(id, NetId(1));
        let o = props_arg(Some(&json!({"net": "VCC", "layer": "Top Layer"})), &p).unwrap();
        assert_eq!(o.net_classes, vec!["Power".to_string()]);
        assert_eq!(o.layer, Some(Layer::Top));
        assert!(props_arg(Some(&json!({"layer": "Nope"})), &p).is_err());
    }

    #[test]
    fn rule_without_values_uses_the_kind_default() {
        let r = rule_from_json(&json!({"name": "Hole", "kind": "HoleSize"}), 3).unwrap();
        assert_eq!(r.kind, default_kind("HoleSize").unwrap());
        assert_eq!(r.priority, 3);
        assert!(rule_from_json(&json!({"name": "x", "kind": "Nope"}), 1).is_err());
    }
}
