//! Templates: the parameter table of one kind of component (Resistor,
//! Capacitor, LED, IC, ...). Each template has a designator prefix (R, C, D, U, ...) and its parameters, some
//! required. Every library folder keeps its own templates in `Templates.json` (`StoreKind::PartTypes`); a
//! component names its template by `component_type`, and the templates of its own library only.
//!
//! The built-in templates (`builtin_with_descriptions`) are copied into a library's file the first time the
//! folder is opened (`migrate`); after that they are ordinary, editable items. Attaching a template
//! (`apply_part_type`) sets the component's type and adds the parameters it lacks; it never removes one. When a
//! template changes, `change_template` follows the change into the library's components (`follow_template`).
//! Parameters every template shares (manufacturer, part numbers, datasheet, ...) are added as well.

use crate::library::{LibComponent, Library};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const RESISTOR: &str = "Resistor";
pub const CAPACITOR: &str = "Capacitor";
pub const INDUCTOR: &str = "Inductor";
pub const DIODE: &str = "Diode";
pub const LED: &str = "LED";
pub const ZENER: &str = "Zener/TVS";
pub const BJT: &str = "Transistor (BJT)";
pub const MOSFET: &str = "MOSFET";
pub const IC: &str = "IC";
pub const CONNECTOR: &str = "Connector";
pub const CRYSTAL: &str = "Crystal/Oscillator";
pub const SWITCH: &str = "Switch";
pub const FUSE: &str = "Fuse";
pub const MECHANICAL: &str = "Mechanical";

/// The built-in type names, in the order they are listed (checked by the tests).
#[cfg(test)]
pub const TYPE_NAMES: [&str; 14] = [
    RESISTOR, CAPACITOR, INDUCTOR, DIODE, LED, ZENER, BJT, MOSFET, IC, CONNECTOR, CRYSTAL, SWITCH, FUSE, MECHANICAL,
];

/// Parameters every part has, whatever its type.
pub const COMMON_PARAMS: [&str; 6] = [
    "Manufacturer",
    "Manufacturer Part Number",
    "Datasheet",
    "Supplier",
    "Supplier Part Number",
    "Description",
];

/// One parameter of a type: its name, an optional unit and default value, and whether a part must have it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default)]
    pub required: bool,
}

/// A part type: its name (the library item's name), its designator prefix and its parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartType {
    pub name: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub params: Vec<ParamDef>,
    /// The description of the template (the library item's description in a general library; kept in the
    /// template itself in a project library, see `ProjectLibrary::part_types`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

fn pd(name: &str, unit: Option<&str>, required: bool) -> ParamDef {
    ParamDef {
        name: name.into(),
        unit: unit.map(str::to_string),
        default: None,
        required,
    }
}

fn ptype(name: &str, prefix: &str, params: Vec<ParamDef>) -> PartType {
    PartType {
        name: name.into(),
        prefix: prefix.into(),
        params,
        description: String::new(),
    }
}

/// The parameters every type shares, as definitions (none required, no unit or default).
pub fn common_params() -> Vec<ParamDef> {
    COMMON_PARAMS.iter().map(|n| pd(n, None, false)).collect()
}

/// The built-in types with their descriptions (the library item description).
pub fn builtin_with_descriptions() -> Vec<(PartType, &'static str)> {
    vec![
        (
            ptype(
                RESISTOR,
                "R",
                vec![
                    pd("Resistance", Some("Ω"), true),
                    pd("Tolerance", Some("%"), false),
                    pd("Power", Some("W"), false),
                    pd("Package", None, false),
                    pd("Voltage Rating", Some("V"), false),
                    pd("Temperature Coefficient", Some("ppm/K"), false),
                ],
            ),
            "Resistor: resistance, tolerance, power and package",
        ),
        (
            ptype(
                CAPACITOR,
                "C",
                vec![
                    pd("Capacitance", Some("F"), true),
                    pd("Voltage Rating", Some("V"), false),
                    pd("Tolerance", Some("%"), false),
                    pd("Dielectric", None, false),
                    pd("Package", None, false),
                ],
            ),
            "Capacitor: capacitance, voltage rating, dielectric and package",
        ),
        (
            ptype(
                INDUCTOR,
                "L",
                vec![
                    pd("Inductance", Some("H"), true),
                    pd("Current Rating", Some("A"), false),
                    pd("Saturation Current", Some("A"), false),
                    pd("DCR", Some("Ω"), false),
                    pd("Package", None, false),
                ],
            ),
            "Inductor: inductance, currents, DC resistance and package",
        ),
        (
            ptype(
                DIODE,
                "D",
                vec![
                    pd("Reverse Voltage", Some("V"), true),
                    pd("Forward Current", Some("A"), false),
                    pd("Forward Voltage", Some("V"), false),
                    pd("Package", None, false),
                ],
            ),
            "Rectifier or Schottky diode",
        ),
        (
            ptype(
                LED,
                "D",
                vec![
                    pd("Color", None, true),
                    pd("Forward Voltage", Some("V"), false),
                    pd("Forward Current", Some("mA"), false),
                    pd("Package", None, false),
                ],
            ),
            "Light-emitting diode: colour, forward voltage and current, package",
        ),
        (
            ptype(
                ZENER,
                "D",
                vec![
                    pd("Breakdown Voltage", Some("V"), true),
                    pd("Clamping Voltage", Some("V"), false),
                    pd("Peak Pulse Power", Some("W"), false),
                    pd("Power", Some("W"), false),
                    pd("Package", None, false),
                ],
            ),
            "Zener or TVS diode: breakdown voltage, clamping, power and package",
        ),
        (
            ptype(
                BJT,
                "Q",
                vec![
                    pd("Polarity", None, true),
                    pd("Collector Current", Some("A"), false),
                    pd("Collector-Emitter Voltage", Some("V"), false),
                    pd("Power", Some("W"), false),
                    pd("hFE", None, false),
                    pd("Package", None, false),
                ],
            ),
            "Bipolar junction transistor: polarity, ratings and package",
        ),
        (
            ptype(
                MOSFET,
                "Q",
                vec![
                    pd("Channel", None, true),
                    pd("Drain-Source Voltage", Some("V"), true),
                    pd("Drain Current", Some("A"), false),
                    pd("Rds(on)", Some("Ω"), false),
                    pd("Gate Threshold", Some("V"), false),
                    pd("Power", Some("W"), false),
                    pd("Package", None, false),
                ],
            ),
            "MOSFET: channel, voltage and current ratings, Rds(on), package",
        ),
        (
            ptype(
                IC,
                "U",
                vec![pd("Function", None, true), pd("Supply", Some("V"), false), pd("Package", None, false)],
            ),
            "Integrated circuit: function, supply and package",
        ),
        (
            ptype(
                CONNECTOR,
                "J",
                vec![
                    pd("Pins", None, true),
                    pd("Pitch", Some("mm"), false),
                    pd("Rows", None, false),
                    pd("Mounting", None, false),
                    pd("Orientation", None, false),
                ],
            ),
            "Connector or header: pins, pitch, rows, mounting",
        ),
        (
            ptype(
                CRYSTAL,
                "Y",
                vec![
                    pd("Frequency", Some("Hz"), true),
                    pd("Load Capacitance", Some("F"), false),
                    pd("Tolerance", Some("ppm"), false),
                    pd("Package", None, false),
                ],
            ),
            "Crystal or oscillator: frequency, load capacitance, package",
        ),
        (
            ptype(
                SWITCH,
                "SW",
                vec![
                    pd("Poles", None, true),
                    pd("Throws", None, false),
                    pd("Current Rating", Some("A"), false),
                    pd("Mounting", None, false),
                ],
            ),
            "Switch or push button: poles, throws, current rating",
        ),
        (
            ptype(
                FUSE,
                "F",
                vec![
                    pd("Current Rating", Some("A"), true),
                    pd("Voltage Rating", Some("V"), false),
                    pd("Breaking Capacity", Some("A"), false),
                    pd("Package", None, false),
                ],
            ),
            "Fuse: current and voltage rating, breaking capacity",
        ),
        (
            ptype(
                MECHANICAL,
                "MH",
                vec![
                    pd("Hole Diameter", Some("mm"), false),
                    pd("Pad Diameter", Some("mm"), false),
                    pd("Material", None, false),
                    pd("Finish", None, false),
                ],
            ),
            "Mechanical part: mounting hole, spacer, hardware",
        ),
    ]
}

/// The built-in types (no descriptions).
pub fn builtin() -> Vec<PartType> {
    builtin_with_descriptions().into_iter().map(|(t, _)| t).collect()
}

/// The templates of a library folder, in the order they are listed (the file's order; no built-in ones).
pub fn load(dir: &Path) -> Vec<PartType> {
    store::items(dir, StoreKind::PartTypes)
        .into_iter()
        .filter_map(|item| {
            let mut t: PartType = serde_json::from_value(item.data).ok()?;
            t.name = item.name;
            Some(t)
        })
        .collect()
}

/// Gives a library folder its templates when its `Templates.json` doesn't exist yet: the built-in templates as
/// editable items, then the user's templates of the general folder `global_root` (its old `PartTypes.json`,
/// when given; a name already taken is skipped). A folder that has the file, or that doesn't exist, is left
/// alone. Returns true when the file was written.
pub fn migrate(dir: &Path, global_root: Option<&Path>) -> Result<bool, String> {
    if !dir.is_dir() || dir.join(StoreKind::PartTypes.file_name()).exists() {
        return Ok(false);
    }
    let mut items: Vec<StoreItem> = builtin_with_descriptions()
        .into_iter()
        .map(|(t, description)| StoreItem {
            name: t.name.clone(),
            description: description.into(),
            folder: String::new(),
            data: serde_json::to_value(&t).unwrap_or_default(),
        })
        .collect();
    if let Some(root) = global_root {
        for item in store::load(root, StoreKind::PartTypes).0 {
            if !items.iter().any(|i| i.name.eq_ignore_ascii_case(&item.name)) {
                items.push(item);
            }
        }
    }
    store::replace_items(dir, StoreKind::PartTypes, &items)?;
    Ok(true)
}

/// The templates of `lib`: the in-memory list of a project library, or the folder's `Templates.json`.
pub fn lib_types(lib: &Library) -> Vec<PartType> {
    match &lib.mem_types {
        Some(types) => types.clone(),
        None => load(&lib.dir),
    }
}

/// The description of template `name` of `lib` ("" when there is none).
pub fn lib_description(lib: &Library, name: &str) -> String {
    match &lib.mem_types {
        Some(types) => find(types, name).map(|t| t.description.clone()).unwrap_or_default(),
        None => store::items(&lib.dir, StoreKind::PartTypes)
            .into_iter()
            .find(|i| i.name == name)
            .map(|i| i.description)
            .unwrap_or_default(),
    }
}

/// The type called `name` (case-insensitive).
pub fn find<'a>(types: &'a [PartType], name: &str) -> Option<&'a PartType> {
    let n = name.trim();
    types.iter().find(|t| t.name.eq_ignore_ascii_case(n))
}

/// Attaches `t` to a component: sets its `component_type` (and the "Component Type" parameter when it has
/// one), then adds each parameter of the type and the common ones that the component doesn't have yet, with
/// the default value. Existing parameters keep their values; parameters the type doesn't name stay as custom
/// parameters.
pub fn apply_part_type(c: &mut LibComponent, t: &PartType) {
    c.component_type = t.name.clone();
    for (k, v) in c.params.iter_mut() {
        if k.eq_ignore_ascii_case("Component Type") {
            *v = t.name.clone();
        }
    }
    let defs = t.params.iter().cloned().chain(common_params());
    for def in defs {
        if !c.params.iter().any(|(k, _)| k.eq_ignore_ascii_case(&def.name)) {
            c.params.push((def.name.clone(), def.default.unwrap_or_default()));
        }
    }
}

/// Follows a template change into one component (`old_name` is the template's name before the change, `t` the
/// template as saved, `renames` the (old, new) parameter names). A component of another type is left alone.
/// Its renamed parameters keep their values (a new name that another parameter already has is not taken: the
/// old one stays as a custom parameter), then `apply_part_type` sets its type and adds the parameters it lacks.
/// Parameters the template no longer has stay on the component. Returns true when the component changed.
pub fn follow_template(c: &mut LibComponent, old_name: &str, t: &PartType, renames: &[(String, String)]) -> bool {
    if !c.component_type.eq_ignore_ascii_case(old_name.trim()) {
        return false;
    }
    let before = c.clone();
    // Two steps, so that a swap of two names (a -> b, b -> a) can't collide: park the renamed keys first.
    let mut moving: Vec<(usize, String, String)> = vec![];
    for (from, to) in renames {
        if let Some(i) = c.params.iter().position(|(k, _)| k.eq_ignore_ascii_case(from)) {
            if !moving.iter().any(|(j, _, _)| *j == i) {
                moving.push((i, c.params[i].0.clone(), to.clone()));
            }
        }
    }
    for (n, (i, _, _)) in moving.iter().enumerate() {
        c.params[*i].0 = format!("\u{1}{n}");
    }
    for (i, orig, to) in moving {
        let taken = c.params.iter().enumerate().any(|(j, (k, _))| j != i && k.eq_ignore_ascii_case(&to));
        c.params[i].0 = if taken { orig } else { to };
    }
    apply_part_type(c, t);
    *c != before
}

/// The parameters a switch of `c` to template `t` deletes: the ones `t` does not name, except the common
/// parameters (every type has them) and "Component Type". `None` (untyped) deletes nothing. In the component's order.
pub fn params_dropped(c: &LibComponent, t: Option<&PartType>) -> Vec<String> {
    let Some(t) = t else { return vec![] };
    let kept = |k: &str| {
        k.eq_ignore_ascii_case("Component Type")
            || COMMON_PARAMS.iter().any(|n| n.eq_ignore_ascii_case(k))
            || t.params.iter().any(|d| d.name.eq_ignore_ascii_case(k))
    };
    c.params.iter().map(|(k, _)| k).filter(|k| !kept(k)).cloned().collect()
}

/// True when the component has a parameter with a value, other than its "Component Type" (the one a switch of
/// template rewrites): the case where switching the template asks first.
pub fn has_filled_params(c: &LibComponent) -> bool {
    c.params.iter().any(|(k, v)| !k.eq_ignore_ascii_case("Component Type") && !v.trim().is_empty())
}

/// Switches component `c` to template `t` (None: untyped). The parameters `params_dropped` names are removed,
/// the ones of `t` are added (`apply_part_type`: existing values are kept). Untyped only clears the type and keeps
/// every parameter. Returns the names of the parameters removed.
pub fn switch_part_type(c: &mut LibComponent, t: Option<&PartType>) -> Vec<String> {
    let dropped = params_dropped(c, t);
    c.params.retain(|(k, _)| !dropped.iter().any(|d| d == k));
    match t {
        Some(t) => apply_part_type(c, t),
        None => c.component_type.clear(),
    }
    dropped
}

/// The order of a component's parameters in its table: the parameters of its template (in the template's
/// order), then the common ones, then the rest (custom parameters) in their own order. Returns indices into
/// `params`.
pub fn param_order(params: &[(String, String)], t: Option<&PartType>) -> Vec<usize> {
    let mut names: Vec<String> = t.map(|t| t.params.iter().map(|d| d.name.clone()).collect()).unwrap_or_default();
    names.extend(COMMON_PARAMS.iter().map(|n| n.to_string()));
    let mut out: Vec<usize> = vec![];
    for n in &names {
        if let Some(i) = params.iter().position(|(k, _)| k.eq_ignore_ascii_case(n)) {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    let rest: Vec<usize> = (0..params.len()).filter(|i| !out.contains(i)).collect();
    out.extend(rest);
    out
}

/// The number of components of `lib` that use the template `name`.
pub fn users(lib: &Library, name: &str) -> usize {
    lib.items.iter().filter(|c| c.component_type.eq_ignore_ascii_case(name)).count()
}

/// Saves template `t` in the library `lib`: a new one, or the template `from` changed (renamed to `t.name`
/// when they differ). Its components follow (`follow_template`), and the library is written when one of them
/// changed. `renames` are the parameter renames of the edit. Returns the number of components changed.
pub fn change_template(lib: &mut Library, from: Option<&str>, t: &PartType, description: &str, renames: &[(String, String)]) -> Result<usize, String> {
    let dir = lib.dir.clone();
    let name = t.name.trim().to_string();
    if name.is_empty() {
        return Err("A template needs a name".into());
    }
    let old = from.map(str::trim).filter(|f| !f.is_empty()).map(str::to_string);
    let existing: Vec<String> = match &lib.mem_types {
        Some(types) => types.iter().map(|t| t.name.clone()).collect(),
        None => store::items(&dir, StoreKind::PartTypes).into_iter().map(|i| i.name).collect(),
    };
    if let Some(o) = &old {
        if !existing.iter().any(|i| i == o) {
            return Err(format!("No template called '{o}'"));
        }
    }
    if existing.iter().any(|i| i.eq_ignore_ascii_case(&name) && old.as_deref() != Some(i.as_str())) {
        return Err(format!("A template called '{name}' already exists"));
    }
    let mut t = PartType {
        name: name.clone(),
        ..t.clone()
    };
    match lib.mem_types.as_mut() {
        // A project library keeps its templates in memory (in the project file): the description is part of the type.
        Some(types) => {
            t.description = description.into();
            let at = old.as_deref().and_then(|o| types.iter().position(|x| x.name == o));
            match at {
                Some(i) => types[i] = t.clone(),
                None => types.push(t.clone()),
            }
        }
        None => {
            if let Some(o) = old.as_deref().filter(|o| *o != name) {
                store::rename_item(&dir, StoreKind::PartTypes, o, &name)?;
            }
            let data = serde_json::to_value(&t).map_err(|e| e.to_string())?;
            store::save_item(
                &dir,
                StoreKind::PartTypes,
                StoreItem {
                    name: name.clone(),
                    description: description.into(),
                    folder: String::new(),
                    data,
                },
            )?;
        }
    }
    let key = old.unwrap_or_else(|| name.clone());
    let changed = lib.items.iter_mut().map(|c| follow_template(c, &key, &t, renames)).filter(|b| *b).count();
    if changed > 0 {
        lib.save()?;
    }
    Ok(changed)
}

/// Deletes the template `name` of `lib`. Its components keep their parameters and lose their type. Returns the
/// number of components that lost it.
pub fn delete_template(lib: &mut Library, name: &str) -> Result<usize, String> {
    match lib.mem_types.as_mut() {
        Some(types) => types.retain(|t| t.name != name),
        None => store::remove_item(&lib.dir.clone(), StoreKind::PartTypes, name)?,
    }
    let mut n = 0;
    for c in lib.items.iter_mut().filter(|c| c.component_type.eq_ignore_ascii_case(name)) {
        c.component_type.clear();
        n += 1;
    }
    if n > 0 {
        lib.save()?;
    }
    Ok(n)
}

/// The required parameters of `t` that the component lacks or leaves empty, in the type's order.
pub fn missing_required(c: &LibComponent, t: &PartType) -> Vec<String> {
    t.params
        .iter()
        .filter(|d| d.required)
        .filter(|d| {
            c.params
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&d.name))
                .is_none_or(|(_, v)| v.trim().is_empty())
        })
        .map(|d| d.name.clone())
        .collect()
}

/// The built-in type a text names ("Resistor", "IC", "Integrated Circuit", "Zener", ...), case-insensitive.
pub fn type_from_text(s: &str) -> Option<&'static str> {
    let l = s.trim().to_ascii_lowercase();
    let t = match l.as_str() {
        "resistor" | "resistance" => RESISTOR,
        "capacitor" => CAPACITOR,
        "inductor" => INDUCTOR,
        "diode" => DIODE,
        "led" => LED,
        "zener/tvs" | "zener" | "tvs" => ZENER,
        "transistor (bjt)" | "transistor" | "bjt" => BJT,
        "mosfet" | "fet" => MOSFET,
        "ic" | "integrated circuit" => IC,
        "connector" => CONNECTOR,
        "crystal/oscillator" | "crystal" | "oscillator" => CRYSTAL,
        "switch" => SWITCH,
        "fuse" => FUSE,
        "mechanical" => MECHANICAL,
        _ => return None,
    };
    Some(t)
}

/// The type of a KiCad symbol library, from its name ("Capacitor_Ceramic", "Diode_LED", "Connector_USB", ...).
/// `name` (the symbol's name) only tells a MOSFET from a bipolar transistor in the "Transistor" library.
pub fn type_from_symbol_library(lib: &str, name: &str) -> Option<&'static str> {
    let l = lib.trim().to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    let t = if l.starts_with("resistor") {
        RESISTOR
    } else if l.starts_with("capacitor") {
        CAPACITOR
    } else if l.starts_with("inductor") {
        INDUCTOR
    } else if l.starts_with("diode_led") {
        LED
    } else if l.starts_with("diode_zener") || l.starts_with("diode_tvs") {
        ZENER
    } else if l.starts_with("diode") {
        DIODE
    } else if l.starts_with("transistor") {
        if n.contains("mos") || n.contains("fet") || n.starts_with("irf") {
            MOSFET
        } else {
            BJT
        }
    } else if l.starts_with("connector") {
        CONNECTOR
    } else if l.starts_with("button") || l.starts_with("switch") {
        SWITCH
    } else if l.starts_with("fuse") {
        FUSE
    } else if l.starts_with("crystal") {
        CRYSTAL
    } else if l.starts_with("mechanic") {
        MECHANICAL
    } else if [
        "regulator",
        "driver",
        "mpu",
        "memory",
        "amplifier",
        "isolator",
        "transceiver",
        "sdcard",
        "power",
        "rf",
    ]
    .iter()
    .any(|p| l.starts_with(p))
    {
        IC
    } else {
        return None;
    };
    Some(t)
}

/// The type of a part from its name alone ("R_0402", "LED_RED", "XTAL_8M"...). Only the common prefixes.
pub fn type_from_component_name(name: &str) -> Option<&'static str> {
    let u = name.trim().to_ascii_uppercase();
    let starts = |ps: &[&str]| ps.iter().any(|p| u.starts_with(p));
    let t = if starts(&["R_", "RES_"]) {
        RESISTOR
    } else if starts(&["C_", "CAP_"]) {
        CAPACITOR
    } else if starts(&["L_", "IND_"]) {
        INDUCTOR
    } else if starts(&["LED"]) {
        LED
    } else if starts(&["TVS", "ZENER"]) {
        ZENER
    } else if starts(&["MOSFET", "NMOS", "PMOS"]) {
        MOSFET
    } else if starts(&["FUSE"]) {
        FUSE
    } else if starts(&["XTAL", "CRYSTAL", "OSC"]) {
        CRYSTAL
    } else if starts(&["CONN", "HDR", "HEADER", "J_"]) {
        CONNECTOR
    } else if starts(&["SW_", "KEY"]) {
        SWITCH
    } else {
        return None;
    };
    Some(t)
}

/// Where a guessed type came from (for the converter report).
pub const SOURCE_FIELD: &str = "field";
pub const SOURCE_LIBRARY: &str = "library";
pub const SOURCE_NAME: &str = "name";

/// The type of a KiCad symbol: its "Component Type" or "Type" field when that names a type, else its symbol
/// library, else its name. Returns the type and where it came from (`SOURCE_*`); None when nothing says.
pub fn guess_type(fields: &[(String, String)], lib: &str, name: &str) -> Option<(&'static str, &'static str)> {
    for key in ["Component Type", "Type"] {
        if let Some((_, v)) = fields.iter().find(|(k, _)| k == key) {
            if let Some(t) = type_from_text(v) {
                return Some((t, SOURCE_FIELD));
            }
        }
    }
    if let Some(t) = type_from_symbol_library(lib, name) {
        return Some((t, SOURCE_LIBRARY));
    }
    type_from_component_name(name).map(|t| (t, SOURCE_NAME))
}

/// The PCBCraft parameter a KiCad field maps to when the names differ ("P/N" -> "Manufacturer Part Number").
/// None: the field keeps its own name.
pub fn kicad_alias(key: &str) -> Option<&'static str> {
    Some(match key {
        "P/N" | "MPN" | "Mfr PN" => "Manufacturer Part Number",
        "Mfr" => "Manufacturer",
        "JLCPCB" => "Supplier Part Number",
        "Watt" => "Power",
        "Voltage" => "Voltage Rating",
        "Tollerance" => "Tolerance",
        "Vf" => "Forward Voltage",
        "If" => "Forward Current",
        "Mounting Type" => "Mounting",
        "Dimentions" => "Dimensions",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::LibComponent;

    fn blank(name: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            ..LibComponent::blank()
        }
    }

    #[test]
    fn builtin_types_are_complete_and_valid() {
        let all = builtin_with_descriptions();
        let names: Vec<&str> = all.iter().map(|(t, _)| t.name.as_str()).collect();
        assert_eq!(names, TYPE_NAMES.to_vec());
        for (t, d) in &all {
            assert!(!t.prefix.is_empty(), "{}", t.name);
            assert!(!t.params.is_empty(), "{}", t.name);
            assert!(!d.is_empty(), "{}", t.name);
            let item = StoreItem {
                name: t.name.clone(),
                description: d.to_string(),
                folder: String::new(),
                data: serde_json::to_value(t).unwrap(),
            };
            assert!(serde_json::from_value::<PartType>(item.data).is_ok());
        }
        let all = builtin();
        let r = find(&all, "resistor").unwrap();
        assert_eq!(r.prefix, "R");
        assert!(r.params.iter().any(|d| d.name == "Resistance" && d.required));
        assert_eq!(common_params().len(), COMMON_PARAMS.len());
    }

    #[test]
    fn apply_keeps_existing_parameters_and_adds_missing_ones() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let mut c = blank("R1");
        c.params = vec![
            ("Resistance".into(), "4.7k".into()),
            ("Note".into(), "hand made".into()),
            ("Tolerance".into(), "5%".into()),
        ];
        apply_part_type(&mut c, &r);
        assert_eq!(c.component_type, "Resistor");
        let get = |k: &str| c.params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        assert_eq!(get("Resistance").as_deref(), Some("4.7k"));
        assert_eq!(get("Tolerance").as_deref(), Some("5%"), "an existing value is never replaced");
        assert_eq!(get("Note").as_deref(), Some("hand made"), "a custom parameter stays");
        assert_eq!(get("Power").as_deref(), Some(""), "a missing parameter is added empty");
        assert_eq!(get("Manufacturer Part Number").as_deref(), Some(""), "common parameters are added too");
        assert_eq!(c.params.iter().filter(|(n, _)| n == "Tolerance").count(), 1);
    }

    #[test]
    fn apply_uses_defaults_and_updates_component_type_parameter() {
        let t = PartType {
            name: "Thing".into(),
            prefix: "X".into(),
            params: vec![ParamDef {
                name: "Grade".into(),
                unit: None,
                default: Some("A".into()),
                required: false,
            }],
            description: String::new(),
        };
        let mut c = blank("X1");
        c.params = vec![("Component Type".into(), "Old".into())];
        apply_part_type(&mut c, &t);
        assert_eq!(c.component_type, "Thing");
        assert!(c.params.contains(&("Component Type".into(), "Thing".into())));
        assert!(c.params.contains(&("Grade".into(), "A".into())));
    }

    #[test]
    fn missing_required_lists_absent_and_empty_ones() {
        let cap = find(&builtin(), CAPACITOR).unwrap().clone();
        let mut c = blank("C1");
        c.params.clear();
        assert_eq!(missing_required(&c, &cap), vec!["Capacitance".to_string()]);
        c.params.push(("Capacitance".into(), "  ".into()));
        assert_eq!(missing_required(&c, &cap), vec!["Capacitance".to_string()], "blank counts as missing");
        c.params = vec![("capacitance".into(), "100nF".into())];
        assert!(missing_required(&c, &cap).is_empty(), "names match without regard to case");
    }

    #[test]
    fn type_is_read_from_field_then_library_then_name() {
        let f = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        assert_eq!(guess_type(&f("Type", "LED"), "Resistor", "R"), Some((LED, SOURCE_FIELD)));
        assert_eq!(
            guess_type(&f("Type", "Schottky"), "Diode_Schottky", "D1"),
            Some((DIODE, SOURCE_LIBRARY)),
            "an unknown field value falls through"
        );
        assert_eq!(guess_type(&[], "Capacitor_Ceramic", "C_0603"), Some((CAPACITOR, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Diode_Zener:TVS:ESD", "SMBJ5"), Some((ZENER, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Diode_LED", "LED_R"), Some((LED, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Transistor", "IRF540N"), Some((MOSFET, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Transistor", "BC847"), Some((BJT, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Regulator", "LM1117"), Some((IC, SOURCE_LIBRARY)));
        assert_eq!(guess_type(&[], "Logo", "KiCad"), None);
        assert_eq!(guess_type(&[], "Unknown", "R_0402"), Some((RESISTOR, SOURCE_NAME)));
        assert_eq!(guess_type(&[], "Unknown", "Widget"), None);
    }

    #[test]
    fn kicad_names_map_to_parameter_names() {
        assert_eq!(kicad_alias("P/N"), Some("Manufacturer Part Number"));
        assert_eq!(kicad_alias("MPN"), Some("Manufacturer Part Number"));
        assert_eq!(kicad_alias("Voltage"), Some("Voltage Rating"));
        assert_eq!(kicad_alias("Pitch"), None, "same name, no alias");
    }

    /// A fresh library folder with the three library files, opened persisted.
    fn lib_in(tag: &str) -> (std::path::PathBuf, Library) {
        let dir = std::env::temp_dir().join(format!("pcbcraft-templates-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("Lib");
        std::fs::create_dir_all(&root).unwrap();
        let mut lib = Library {
            dir: root.clone(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            persist: true,
            mem_types: None,
            last_error: None,
        };
        lib.save().unwrap();
        (dir, lib)
    }

    fn resistor_with(lib: &mut Library, name: &str, params: &[(&str, &str)]) {
        let mut c = blank(name);
        c.params = params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        apply_part_type(&mut c, &find(&builtin(), RESISTOR).unwrap().clone());
        lib.items.push(c);
    }

    fn param(name: &str) -> ParamDef {
        ParamDef {
            name: name.into(),
            unit: None,
            default: None,
            required: false,
        }
    }

    fn value(c: &LibComponent, k: &str) -> Option<String> {
        c.params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
    }

    #[test]
    fn a_new_library_gets_the_built_in_templates_as_editable_items() {
        let (dir, lib) = lib_in("migrate");
        assert!(load(&lib.dir).is_empty(), "a new folder has no templates yet");
        assert!(migrate(&lib.dir, None).unwrap());
        let types = load(&lib.dir);
        assert_eq!(types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), TYPE_NAMES.to_vec());
        assert!(!migrate(&lib.dir, None).unwrap(), "a second call leaves the file alone");
        assert!(!store::is_builtin(StoreKind::PartTypes, "Resistor"), "the templates are not built in any more");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_copies_the_general_user_templates_into_the_library() {
        let (dir, lib) = lib_in("migrate-global");
        let root = dir.join("Global");
        std::fs::create_dir_all(&root).unwrap();
        let mine = PartType {
            name: "Shunt".into(),
            prefix: "RS".into(),
            params: vec![param("Sense Voltage")],
            description: String::new(),
        };
        store::save_item(
            &root,
            StoreKind::PartTypes,
            StoreItem {
                name: "Shunt".into(),
                description: String::new(),
                folder: String::new(),
                data: serde_json::to_value(&mine).unwrap(),
            },
        )
        .unwrap();
        migrate(&lib.dir, Some(&root)).unwrap();
        let types = load(&lib.dir);
        assert_eq!(types.len(), TYPE_NAMES.len() + 1);
        assert_eq!(find(&types, "shunt").unwrap().params, mine.params);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_adds_missing_parameters_and_never_removes_one() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let mut c = blank("R1");
        c.params = vec![("Resistance".into(), "4.7k".into()), ("Note".into(), "hand made".into())];
        apply_part_type(&mut c, &r);
        assert_eq!(value(&c, "Resistance").as_deref(), Some("4.7k"));
        assert_eq!(value(&c, "Note").as_deref(), Some("hand made"));
        assert_eq!(value(&c, "Power").as_deref(), Some(""));
    }

    #[test]
    fn a_renamed_parameter_keeps_its_value_in_every_component_of_the_template() {
        let (dir, mut lib) = lib_in("rename");
        migrate(&lib.dir, None).unwrap();
        resistor_with(&mut lib, "R1", &[("Resistance", "10k"), ("Power", "0.1")]);
        resistor_with(&mut lib, "R2", &[("Resistance", "1k")]);
        let mut t = find(&builtin(), RESISTOR).unwrap().clone();
        t.params.iter_mut().find(|d| d.name == "Power").unwrap().name = "Rated Power".into();
        let n = change_template(&mut lib, Some("Resistor"), &t, "", &[("Power".into(), "Rated Power".into())]).unwrap();
        assert_eq!(n, 2);
        assert_eq!(value(&lib.items[0], "Rated Power").as_deref(), Some("0.1"));
        assert_eq!(value(&lib.items[0], "Power"), None);
        assert_eq!(
            value(&lib.items[1], "Rated Power").as_deref(),
            Some(""),
            "a component without the old name gets the new one empty"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_swap_of_two_names_does_not_collide() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let mut c = blank("R1");
        c.component_type = "Resistor".into();
        c.params = vec![("A".into(), "1".into()), ("B".into(), "2".into())];
        let t = PartType {
            params: vec![param("B"), param("A")],
            ..r
        };
        follow_template(&mut c, "Resistor", &t, &[("A".into(), "B".into()), ("B".into(), "A".into())]);
        assert_eq!(value(&c, "B").as_deref(), Some("1"));
        assert_eq!(value(&c, "A").as_deref(), Some("2"));
    }

    #[test]
    fn renaming_a_template_renames_the_type_of_its_components() {
        let (dir, mut lib) = lib_in("rename-template");
        migrate(&lib.dir, None).unwrap();
        resistor_with(&mut lib, "R1", &[("Resistance", "10k")]);
        let t = PartType {
            name: "Resistance Part".into(),
            ..find(&builtin(), RESISTOR).unwrap().clone()
        };
        change_template(&mut lib, Some("Resistor"), &t, "", &[]).unwrap();
        assert_eq!(lib.items[0].component_type, "Resistance Part");
        assert!(find(&load(&lib.dir), "Resistor").is_none());
        assert_eq!(users(&lib, "Resistance Part"), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_template_name_already_taken_is_refused() {
        let (dir, mut lib) = lib_in("taken");
        migrate(&lib.dir, None).unwrap();
        let t = PartType {
            name: "capacitor".into(),
            ..find(&builtin(), RESISTOR).unwrap().clone()
        };
        assert!(change_template(&mut lib, None, &t, "", &[]).unwrap_err().contains("already exists"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_parameter_the_template_drops_stays_on_the_component() {
        let (dir, mut lib) = lib_in("drop");
        migrate(&lib.dir, None).unwrap();
        resistor_with(&mut lib, "R1", &[("Resistance", "10k"), ("Power", "0.1")]);
        let mut t = find(&builtin(), RESISTOR).unwrap().clone();
        t.params.retain(|d| d.name != "Power");
        change_template(&mut lib, Some("Resistor"), &t, "", &[]).unwrap();
        assert_eq!(value(&lib.items[0], "Power").as_deref(), Some("0.1"), "no data is lost");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_parameter_appears_empty_in_every_component() {
        let (dir, mut lib) = lib_in("added");
        migrate(&lib.dir, None).unwrap();
        resistor_with(&mut lib, "R1", &[("Resistance", "10k")]);
        resistor_with(&mut lib, "R2", &[("Resistance", "1k")]);
        let mut t = find(&builtin(), RESISTOR).unwrap().clone();
        t.params.push(ParamDef {
            name: "Height".into(),
            unit: Some("mm".into()),
            default: Some("0.5".into()),
            required: false,
        });
        change_template(&mut lib, Some("Resistor"), &t, "", &[]).unwrap();
        assert!(lib.items.iter().all(|c| value(c, "Height").as_deref() == Some("0.5")), "the default is used");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_a_template_leaves_its_components_untyped_with_their_parameters() {
        let (dir, mut lib) = lib_in("delete");
        migrate(&lib.dir, None).unwrap();
        resistor_with(&mut lib, "R1", &[("Resistance", "10k")]);
        assert_eq!(delete_template(&mut lib, "Resistor").unwrap(), 1);
        assert!(lib.items[0].component_type.is_empty());
        assert_eq!(value(&lib.items[0], "Resistance").as_deref(), Some("10k"));
        assert!(find(&load(&lib.dir), "Resistor").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn set(c: &mut LibComponent, k: &str, v: &str) {
        c.params.retain(|(n, _)| n != k);
        c.params.push((k.into(), v.into()));
    }

    #[test]
    fn switching_keeps_same_named_values_adds_the_new_ones_and_drops_the_rest() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let cap = find(&builtin(), CAPACITOR).unwrap().clone();
        let mut c = blank("R1");
        apply_part_type(&mut c, &r);
        set(&mut c, "Resistance", "4.7k");
        set(&mut c, "Note", "hand made");
        set(&mut c, "Manufacturer", "Vishay");
        set(&mut c, "Package", "0603");
        let dropped = switch_part_type(&mut c, Some(&cap));
        assert_eq!(c.component_type, "Capacitor");
        assert!(dropped.contains(&"Resistance".to_string()) && dropped.contains(&"Power".to_string()));
        assert!(dropped.contains(&"Note".to_string()), "a custom parameter is not in the new template");
        assert!(!dropped.contains(&"Manufacturer".to_string()), "common parameters stay");
        assert!(!dropped.contains(&"Package".to_string()), "a parameter both templates name stays");
        assert_eq!(value(&c, "Resistance"), None);
        assert_eq!(value(&c, "Note"), None);
        assert_eq!(value(&c, "Manufacturer").as_deref(), Some("Vishay"));
        assert_eq!(value(&c, "Package").as_deref(), Some("0603"), "the value is kept");
        assert_eq!(value(&c, "Capacitance").as_deref(), Some(""), "the new template's parameters are added");
        assert_eq!(
            value(&c, "Component Type").as_deref(),
            Some("Capacitor"),
            "the Component Type parameter is never deleted"
        );
    }

    #[test]
    fn switching_to_the_same_names_keeps_every_value() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let mut c = blank("R1");
        c.params.clear();
        apply_part_type(&mut c, &r);
        set(&mut c, "Resistance", "1k");
        assert!(switch_part_type(&mut c, Some(&r)).is_empty());
        assert_eq!(value(&c, "Resistance").as_deref(), Some("1k"));
    }

    #[test]
    fn untyped_keeps_every_parameter() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let mut c = blank("R1");
        apply_part_type(&mut c, &r);
        set(&mut c, "Resistance", "1k");
        let before = c.params.clone();
        assert!(switch_part_type(&mut c, None).is_empty());
        assert!(c.component_type.is_empty());
        assert_eq!(c.params, before, "untyped deletes nothing");
    }

    #[test]
    fn filled_parameters_ignore_blanks_and_the_component_type() {
        let mut c = blank("R1");
        c.params = vec![("Component Type".into(), "Resistor".into()), ("Power".into(), "  ".into())];
        assert!(!has_filled_params(&c));
        c.params.push(("Note".into(), "x".into()));
        assert!(has_filled_params(&c));
    }

    #[test]
    fn params_dropped_is_what_the_switch_removes() {
        let ic = find(&builtin(), IC).unwrap().clone();
        let mut c = blank("R1");
        c.params = vec![
            ("Resistance".into(), "1k".into()),
            ("Function".into(), "x".into()),
            ("Datasheet".into(), "d".into()),
        ];
        let preview = params_dropped(&c, Some(&ic));
        assert_eq!(preview, vec!["Resistance".to_string()]);
        assert_eq!(switch_part_type(&mut c, Some(&ic)), preview);
        assert!(params_dropped(&c, None).is_empty());
    }

    #[test]
    fn param_order_puts_the_template_first_then_common_then_custom() {
        let r = find(&builtin(), RESISTOR).unwrap().clone();
        let params: Vec<(String, String)> = vec![
            ("Note".into(), "x".into()),
            ("Power".into(), "1".into()),
            ("Datasheet".into(), "d".into()),
            ("Resistance".into(), "1k".into()),
        ];
        let order = param_order(&params, Some(&r));
        let names: Vec<&str> = order.iter().map(|i| params[*i].0.as_str()).collect();
        assert_eq!(names, vec!["Resistance", "Power", "Datasheet", "Note"]);
        assert_eq!(param_order(&params, None).len(), params.len());
    }
}
