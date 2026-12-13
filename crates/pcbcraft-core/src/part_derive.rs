//! Templates from a library's components. `derive_templates` gives each kind of component its template:
//! the template the library has (the built-in ones at first), plus the parameters that at least half of the
//! components of that kind carry, without the fields the KiCad import adds to describe the file. Untyped
//! components are classified by their name and description: chargers and fuel gauges are ICs, battery holders
//! get a Battery template, logos a Logo one, varistors a Varistor one. The rest stays untyped and is listed.
//!
//! The CLI `pcbcraft --derive-templates <library folder> [--dry-run] [--report file.json]` writes the result into
//! the folder: `Templates.json`, and the components' type and missing parameters. A copy of `Components.json`
//! is kept as `Components.json.bak-templates` (made once, before the first write).

use crate::library::{LibComponent, Library, LIB_FILE};
use crate::part_types::{self, ParamDef, PartType, COMMON_PARAMS, IC};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The templates no built-in one covers: made when a component of that kind is found.
pub const BATTERY: &str = "Battery";
pub const LOGO: &str = "Logo";
pub const VARISTOR: &str = "Varistor";

/// Fields the KiCad import adds to describe the file, never a template parameter.
const TECHNICAL: [&str; 6] = ["Category", "KiCad Library", "Footprint", "Reference", "Value", "Component Type"];

/// Words in the name or description of an untyped component that make it an IC (chargers, fuel gauges, battery
/// protectors, single-cell chargers).
const IC_WORDS: [&str; 7] = ["charger", "charging", "fuelgauge", "fuel_gauge", "fuel gauge", "recharge", "protector"];

/// The template a new kind gets: its name, prefix, parameters and description. None for other names.
fn new_template(name: &str) -> Option<(PartType, &'static str)> {
    let pd = |n: &str, unit: Option<&str>, required: bool| ParamDef {
        name: n.into(),
        unit: unit.map(str::to_string),
        default: None,
        required,
    };
    Some(match name {
        BATTERY => (
            PartType {
                name: BATTERY.into(),
                prefix: "BT".into(),
                params: vec![pd("Cell Type", None, true), pd("Cells", None, false), pd("Package", None, false)],
                description: String::new(),
            },
            "Battery holder or battery pack: cell type, number of cells, package",
        ),
        LOGO => (
            PartType {
                name: LOGO.into(),
                prefix: "LOGO".into(),
                params: vec![],
                description: String::new(),
            },
            "Logo or artwork for the silkscreen: no electrical parameters",
        ),
        VARISTOR => (
            PartType {
                name: VARISTOR.into(),
                prefix: "RV".into(),
                params: vec![
                    pd("Voltage Rating", Some("V"), true),
                    pd("Energy", Some("J"), false),
                    pd("Package", None, false),
                ],
                description: String::new(),
            },
            "Varistor (MOV): voltage rating, energy, package",
        ),
        _ => return None,
    })
}

/// The template of an untyped component, from its name and description. None when nothing says.
pub fn classify_untyped(c: &LibComponent) -> Option<&'static str> {
    let name = c.name.to_ascii_lowercase();
    let text = format!("{name} {}", c.description.to_ascii_lowercase());
    if name.starts_with("logo") {
        return Some(LOGO);
    }
    if name.starts_with("vr_") || name.contains("varistor") {
        return Some(VARISTOR);
    }
    if name.contains("batteryholder") || name.contains("battery_holder") || name.contains("battery holder") {
        return Some(BATTERY);
    }
    if IC_WORDS.iter().any(|w| text.contains(w)) {
        return Some(IC);
    }
    None
}

/// What the derivation found: the templates with their descriptions, the untyped components it typed (index and
/// template), the untyped ones it left, the spellings it merged, and how many components each template has.
pub struct Derived {
    pub templates: Vec<(PartType, String)>,
    pub assigned: Vec<(usize, String)>,
    pub untyped_left: Vec<String>,
    pub merged: Vec<String>,
    pub members: Vec<(String, usize)>,
}

/// The templates of `components` (see the module comment) starting from `base`, and what was typed on the way.
pub fn derive_full(components: &[LibComponent], base: &[PartType]) -> Derived {
    // The kind of each component: its own type, else the one its name gives.
    let mut kind: Vec<Option<String>> = components
        .iter()
        .map(|c| Some(c.component_type.trim().to_string()).filter(|t| !t.is_empty()))
        .collect();
    let mut assigned = vec![];
    for (i, c) in components.iter().enumerate() {
        if kind[i].is_none() {
            if let Some(t) = classify_untyped(c) {
                kind[i] = Some(t.to_string());
                assigned.push((i, t.to_string()));
            }
        }
    }
    let untyped_left: Vec<String> = components.iter().zip(&kind).filter(|(_, k)| k.is_none()).map(|(c, _)| c.name.clone()).collect();

    // The templates: the base ones in their order, then the kinds the components need that the base lacks.
    let builtin_desc: BTreeMap<String, &str> = part_types::builtin_with_descriptions().into_iter().map(|(t, d)| (t.name, d)).collect();
    let mut templates: Vec<(PartType, String)> = base
        .iter()
        .map(|t| {
            let d = builtin_desc.get(t.name.as_str()).copied().unwrap_or("").to_string();
            (t.clone(), d)
        })
        .collect();
    for name in kind.iter().flatten() {
        if part_types::find(&templates.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(), name).is_none() {
            let made = match new_template(name) {
                Some((t, d)) => (t, d.to_string()),
                None => (
                    PartType {
                        name: name.clone(),
                        prefix: String::new(),
                        params: vec![],
                        description: String::new(),
                    },
                    String::new(),
                ),
            };
            templates.push(made);
        }
    }

    let mut merged = vec![];
    let mut members = vec![];
    for (t, _) in templates.iter_mut() {
        let of: Vec<&LibComponent> = components
            .iter()
            .zip(&kind)
            .filter(|(_, k)| k.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(&t.name)))
            .map(|(c, _)| c)
            .collect();
        members.push((t.name.clone(), of.len()));
        if !of.is_empty() {
            let (params, m) = derive_params(&t.params, &of);
            t.params = params;
            merged.extend(m.into_iter().map(|m| format!("{}: {m}", t.name)));
        }
    }
    Derived {
        templates,
        assigned,
        untyped_left,
        merged,
        members,
    }
}

/// The templates of `components` starting from `base`, and the untyped components typed on the way: (index,
/// template name). The form of `derive_full` without the report.
pub fn derive_templates(components: &[LibComponent], base: &[PartType]) -> (Vec<PartType>, Vec<(usize, String)>) {
    let d = derive_full(components, base);
    (d.templates.into_iter().map(|(t, _)| t).collect(), d.assigned)
}

/// The parameters of a template whose components are `of`: its own parameters (kept, with their units and
/// defaults), then the parameters at least half of `of` carry, the specific ones by how many carry them, then the
/// common ones. A parameter spelled in several ways (case only) takes the template's own spelling, else the most
/// used one; the other spellings are reported in the returned list.
fn derive_params(own: &[ParamDef], of: &[&LibComponent]) -> (Vec<ParamDef>, Vec<String>) {
    let n = of.len();
    // Per parameter (lower case): how many components carry it, and the spellings they use.
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    let mut spellings: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for c in of {
        let mut here: BTreeSet<String> = BTreeSet::new();
        for (k, v) in &c.params {
            let key = part_types::kicad_alias(k).unwrap_or(k.as_str()).trim();
            if key.is_empty() || v.trim().is_empty() || TECHNICAL.iter().any(|t| t.eq_ignore_ascii_case(key)) {
                continue;
            }
            let lower = key.to_ascii_lowercase();
            *spellings.entry(lower.clone()).or_default().entry(key.to_string()).or_insert(0) += 1;
            here.insert(lower);
        }
        for k in here {
            *count.entry(k).or_insert(0) += 1;
        }
    }

    let mut out: Vec<ParamDef> = own.to_vec();
    let mut merged = vec![];
    let mut specific: Vec<(usize, String)> = vec![];
    let mut common: Vec<String> = vec![];
    for (lower, sp) in &spellings {
        let have = count.get(lower).copied().unwrap_or(0);
        if have * 2 < n || own.iter().any(|p| p.name.to_ascii_lowercase() == *lower) {
            continue;
        }
        let best = sp
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(k, _)| k.clone())
            .unwrap_or_default();
        if sp.len() > 1 {
            let others: Vec<&str> = sp.keys().filter(|k| **k != best).map(String::as_str).collect();
            merged.push(format!("'{}' counted as '{best}'", others.join("', '")));
        }
        if COMMON_PARAMS.iter().any(|c| c.eq_ignore_ascii_case(&best)) {
            common.push(best);
        } else {
            specific.push((have, best));
        }
    }
    specific.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    out.extend(specific.into_iter().map(|(_, name)| ParamDef {
        name,
        unit: None,
        default: None,
        required: false,
    }));
    for c in COMMON_PARAMS {
        if let Some(name) = common.iter().find(|n| n.eq_ignore_ascii_case(c)) {
            out.push(ParamDef {
                name: name.clone(),
                unit: None,
                default: None,
                required: false,
            });
        }
    }
    (out, merged)
}

/// Derives the templates of the library folder `dir`. Unless `dry`, writes `Templates.json` and the components
/// (type and missing parameters); a copy of `Components.json` is kept first. Returns the summary, which is also
/// written to `report` when given.
pub fn run(dir: &Path, dry: bool, report: Option<&Path>) -> Result<Value, String> {
    if !dir.join(LIB_FILE).is_file() {
        return Err(format!("{} has no {LIB_FILE}", dir.display()));
    }
    let contents = Library::read_files(dir)?;
    let stored = store::load(dir, StoreKind::PartTypes).0;
    let stored_desc: BTreeMap<String, String> = stored.iter().map(|i| (i.name.clone(), i.description.clone())).collect();
    let base: Vec<PartType> = stored
        .iter()
        .filter_map(|i| {
            serde_json::from_value::<PartType>(i.data.clone()).ok().map(|mut t| {
                t.name = i.name.clone();
                t
            })
        })
        .collect();
    let base = if base.is_empty() { part_types::builtin() } else { base };

    let d = derive_full(&contents.components, &base);
    let types: Vec<PartType> = d.templates.iter().map(|(t, _)| t.clone()).collect();
    let mut components = contents.components.clone();
    for (i, t) in &d.assigned {
        components[*i].component_type = t.clone();
    }
    for c in components.iter_mut() {
        if let Some(t) = part_types::find(&types, &c.component_type).cloned() {
            part_types::apply_part_type(c, &t);
        }
    }
    let changed = components.iter().zip(&contents.components).filter(|(a, b)| a != b).count();

    let templates_json: Vec<Value> = d
        .templates
        .iter()
        .map(|(t, _)| {
            let used = d.members.iter().find(|(n, _)| n == &t.name).map_or(0, |(_, m)| *m);
            json!({
                "name": t.name,
                "prefix": t.prefix,
                "components": components.iter().filter(|c| c.component_type.eq_ignore_ascii_case(&t.name)).count(),
                "derived_members": used,
                "params": t.params.iter().map(|p| json!({"name": p.name, "unit": p.unit, "required": p.required})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let summary = json!({
        "library_dir": dir.display().to_string(),
        "components": components.len(),
        "templates": templates_json,
        "assigned": d.assigned.iter().map(|(i, t)| json!({"component": contents.components[*i].name, "type": t})).collect::<Vec<_>>(),
        "untyped_left": d.untyped_left,
        "merged_spellings": d.merged,
        "components_changed": changed,
        "written": !dry,
    });

    if !dry {
        let bak = dir.join("Components.json.bak-templates");
        if !bak.exists() {
            std::fs::copy(dir.join(LIB_FILE), &bak).map_err(|e| format!("{}: {e}", bak.display()))?;
        }
        let items: Vec<StoreItem> = d
            .templates
            .iter()
            .map(|(t, desc)| {
                let description = stored_desc.get(&t.name).filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| desc.clone());
                StoreItem {
                    name: t.name.clone(),
                    description,
                    folder: String::new(),
                    data: serde_json::to_value(t).unwrap_or_default(),
                }
            })
            .collect();
        store::replace_items(dir, StoreKind::PartTypes, &items)?;
        let lib = Library {
            dir: dir.to_path_buf(),
            items: components,
            symbols: contents.symbols,
            footprints: contents.footprints,
            persist: true,
            mem_types: None,
            last_error: None,
        };
        for (name, text) in lib.files()? {
            if name == LIB_FILE {
                crate::library::write_atomic(&dir.join(name), &text)?;
            }
        }
    }
    if let Some(path) = report {
        let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(summary)
}

/// The command line form: `pcbcraft --derive-templates <library folder> [--dry-run] [--report file.json]`.
pub fn cli(args: &[String], i: usize) -> i32 {
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|j| args.get(j + 1)).cloned();
    let Some(dir) = args.get(i + 1).filter(|a| !a.starts_with("--")).cloned() else {
        eprintln!("usage: pcbcraft --derive-templates <library folder> [--dry-run] [--report file.json]");
        return 2;
    };
    let dry = args.iter().any(|a| a == "--dry-run");
    let report: Option<PathBuf> = flag("--report").map(PathBuf::from);
    match run(Path::new(&dir), dry, report.as_deref()) {
        Ok(s) => {
            println!(
                "templates {} components {} changed {} untyped left {}{}",
                s["templates"].as_array().map_or(0, Vec::len),
                s["components"],
                s["components_changed"],
                s["untyped_left"].as_array().map_or(0, Vec::len),
                if dry { " (dry run, nothing written)" } else { "" }
            );
            for t in s["templates"].as_array().into_iter().flatten() {
                println!(
                    "template {} ({}): {} components, {} parameters",
                    t["name"],
                    t["prefix"],
                    t["components"],
                    t["params"].as_array().map_or(0, Vec::len)
                );
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp(name: &str, ty: &str, params: &[(&str, &str)]) -> LibComponent {
        LibComponent {
            name: name.into(),
            component_type: ty.into(),
            params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..LibComponent::blank()
        }
    }

    fn names(t: &PartType) -> Vec<&str> {
        t.params.iter().map(|p| p.name.as_str()).collect()
    }

    fn base() -> Vec<PartType> {
        part_types::builtin()
    }

    #[test]
    fn a_parameter_needs_half_of_the_components_of_its_kind() {
        let comps = vec![
            comp("R1", "Resistor", &[("Dimensions", "0603"), ("Mounting", "smd")]),
            comp("R2", "Resistor", &[("Dimensions", "0402")]),
            comp("R3", "Resistor", &[("Mounting", "smd")]),
            comp("R4", "Resistor", &[("Mounting", "smd")]),
        ];
        let (types, _) = derive_templates(&comps, &base());
        let r = part_types::find(&types, "Resistor").unwrap();
        assert!(names(r).contains(&"Dimensions"), "2 of 4 is half: included");
        assert!(names(r).contains(&"Mounting"), "3 of 4 included");
        assert!(r.params.iter().any(|p| p.name == "Resistance" && p.required), "the built-in parameters stay");
    }

    #[test]
    fn a_parameter_below_half_is_left_out_and_technical_fields_never_come_in() {
        let comps = vec![
            comp(
                "C1",
                "Capacitor",
                &[
                    ("Footprint", "CAP"),
                    ("Value", "100n"),
                    ("Category", "Cap"),
                    ("KiCad Library", "x"),
                    ("Reference", "C"),
                    ("Tint", "red"),
                ],
            ),
            comp("C2", "Capacitor", &[]),
            comp("C3", "Capacitor", &[]),
        ];
        let (types, _) = derive_templates(&comps, &base());
        let c = part_types::find(&types, "Capacitor").unwrap();
        for bad in ["Footprint", "Value", "Category", "KiCad Library", "Reference", "Tint"] {
            assert!(!names(c).contains(&bad), "{bad} must not be a template parameter");
        }
    }

    #[test]
    fn specific_parameters_come_before_the_common_ones() {
        let comps = vec![
            comp(
                "U1",
                "IC",
                &[("Datasheet", "d.pdf"), ("Description", "x"), ("Manufacturer", "TI"), ("Pin", "8"), ("Io", "2A")],
            ),
            comp("U2", "IC", &[("Datasheet", "d.pdf"), ("Manufacturer", "TI"), ("Pin", "8"), ("Io", "1A")]),
        ];
        let (types, _) = derive_templates(&comps, &base());
        let u = part_types::find(&types, "IC").unwrap();
        let specific = names(u).iter().position(|n| *n == "Io").unwrap();
        let common = names(u).iter().position(|n| *n == "Datasheet").unwrap();
        assert!(specific < common, "specific ({specific}) before common ({common}): {:?}", names(u));
        assert!(names(u).iter().position(|n| *n == "Manufacturer").unwrap() > specific);
        assert_eq!(names(u)[..3], ["Function", "Supply", "Package"], "the built-in order is kept first");
    }

    #[test]
    fn case_variants_count_as_one_parameter_with_the_template_spelling() {
        let comps = vec![
            comp("U1", "IC", &[("VCC", "3.3")]),
            comp("U2", "IC", &[("Vcc", "5")]),
            comp("U3", "IC", &[("Vcc", "5")]),
            comp("U4", "IC", &[("vcc", "1")]),
        ];
        let (types, _) = derive_templates(&comps, &base());
        let u = part_types::find(&types, "IC").unwrap();
        assert_eq!(names(u).iter().filter(|n| n.eq_ignore_ascii_case("vcc")).count(), 1, "{:?}", names(u));
        assert!(names(u).contains(&"Vcc"), "the most used spelling");
        let d = derive_full(&comps, &base());
        assert!(d.merged.iter().any(|m| m.contains("VCC") || m.contains("vcc")), "{:?}", d.merged);
    }

    #[test]
    fn a_base_spelling_wins_over_the_most_used_one() {
        let comps = vec![comp("R1", "Resistor", &[("power", "0.1")]), comp("R2", "Resistor", &[("POWER", "0.2")])];
        let (types, _) = derive_templates(&comps, &base());
        let r = part_types::find(&types, "Resistor").unwrap();
        assert_eq!(names(r).iter().filter(|n| n.eq_ignore_ascii_case("power")).count(), 1);
        assert!(names(r).contains(&"Power"), "the built-in spelling is kept: {:?}", names(r));
    }

    #[test]
    fn untyped_parts_are_classified_by_name() {
        let c = |n: &str, d: &str| LibComponent {
            name: n.into(),
            description: d.into(),
            ..LibComponent::blank()
        };
        assert_eq!(classify_untyped(&c("Batt_Charger_3A", "")), Some(IC));
        assert_eq!(classify_untyped(&c("Battery_FuelGauge", "")), Some(IC));
        assert_eq!(classify_untyped(&c("Battery_Protector", "Li-ion protector")), Some(IC));
        assert_eq!(classify_untyped(&c("Recharge_SingleCell_Li+", "")), Some(IC));
        assert_eq!(classify_untyped(&c("BatteryHolder", "")), Some(BATTERY));
        assert_eq!(classify_untyped(&c("Logo_ITS_energy_10x7", "")), Some(LOGO));
        assert_eq!(classify_untyped(&c("VR_2200p_LS5", "")), Some(VARISTOR));
        assert_eq!(classify_untyped(&c("Widget", "")), None);
    }

    #[test]
    fn new_kinds_get_their_template_only_when_a_component_needs_it() {
        let comps = vec![comp("BatteryHolder", "", &[]), comp("Widget", "", &[])];
        let d = derive_full(&comps, &base());
        assert!(d.templates.iter().any(|(t, _)| t.name == BATTERY && t.prefix == "BT"));
        assert!(!d.templates.iter().any(|(t, _)| t.name == LOGO), "no logo, no logo template");
        assert_eq!(d.assigned, vec![(0, BATTERY.to_string())]);
        assert_eq!(d.untyped_left, vec!["Widget".to_string()]);
        let v = derive_full(&[comp("VR_1", "", &[("Voltage Rating", "275V")])], &base());
        let varistor = v.templates.iter().find(|(t, _)| t.name == VARISTOR).unwrap();
        assert_eq!(names(&varistor.0), vec!["Voltage Rating", "Energy", "Package"]);
    }

    #[test]
    fn a_template_without_components_keeps_its_parameters() {
        let (types, _) = derive_templates(&[comp("R1", "Resistor", &[("Dimensions", "x")])], &base());
        let fuse = part_types::find(&types, "Fuse").unwrap();
        assert_eq!(fuse.params, part_types::find(&base(), "Fuse").unwrap().params);
        assert_eq!(types.len(), part_types::TYPE_NAMES.len(), "every built-in template stays");
    }

    #[test]
    fn a_run_writes_templates_types_and_missing_parameters_and_keeps_a_backup() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-derive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut lib = Library {
            dir: dir.clone(),
            items: vec![comp("R1", "Resistor", &[("Resistance", "10k")]), comp("BatteryHolder", "", &[])],
            symbols: vec![],
            footprints: vec![],
            persist: true,
            mem_types: None,
            last_error: None,
        };
        lib.save().unwrap();
        let before = std::fs::read_to_string(dir.join(LIB_FILE)).unwrap();

        let dry = run(&dir, true, None).unwrap();
        assert_eq!(dry["written"], false);
        assert_eq!(std::fs::read_to_string(dir.join(LIB_FILE)).unwrap(), before, "a dry run writes nothing");
        assert!(!dir.join(crate::library::TEMPLATES_FILE).exists());

        let s = run(&dir, false, None).unwrap();
        assert_eq!(s["written"], true);
        assert_eq!(s["untyped_left"].as_array().unwrap().len(), 0);
        assert!(dir.join("Components.json.bak-templates").exists());
        let types = part_types::load(&dir);
        assert!(part_types::find(&types, BATTERY).is_some());
        assert_eq!(types.len(), part_types::TYPE_NAMES.len() + 1);
        let back = Library::read_files(&dir).unwrap();
        let r1 = back.components.iter().find(|c| c.name == "R1").unwrap();
        assert_eq!(r1.component_type, "Resistor");
        assert!(r1.params.iter().any(|(k, v)| k == "Resistance" && v == "10k"), "values are kept");
        assert!(r1.params.iter().any(|(k, _)| k == "Power"), "missing template parameters are added");
        let holder = back.components.iter().find(|c| c.name == "BatteryHolder").unwrap();
        assert_eq!(holder.component_type, BATTERY);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
