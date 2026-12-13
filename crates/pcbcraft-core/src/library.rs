//! Local component library: every component the person creates or edits is saved in one
//! file on this computer (no server, no sign-in). The file is plain JSON so it can be
//! copied, versioned or shared by hand.

use crate::file_cache::FileCache;
use crate::model::{
    builtin_footprint, builtin_symbol, legacy_footprint_name, legacy_symbol_name, FootprintDef, SymbolDef, FOOTPRINT_NAMES, LEGACY_FOOTPRINTS, LEGACY_SYMBOLS,
    SYMBOL_NAMES,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One library is a folder holding these files (see `library_set`): components, symbols, footprints
/// and the library's own details.
pub const LIB_FILE: &str = "Components.json";
pub const SYMBOLS_FILE: &str = "Symbols.json";
pub const FOOTPRINTS_FILE: &str = "Footprints.json";
pub const META_FILE: &str = "Library.json";
/// The component templates of the library (`part_types`, a store file of its own).
pub const TEMPLATES_FILE: &str = "Templates.json";
/// On-disk format version written by this build. Format 0 is the old bare JSON array; format 1
/// named symbols and footprints by their first-version kinds; format 2 adds symbol and footprint
/// definitions and kept every library in one file; format 3 splits a library into the files above
/// and adds the component type and the pin maps per footprint (older files get the defaults); format 4 gives
/// the symbol graphics their style (outline width, fill mode, colours). Older closed shapes get their fill mode
/// written out from their `filled` flag; the other fields are optional. Format 5 gives the symbol texts their
/// `TextStyle` (anchor, colour, font, bold, italic); a text without one reads and writes as before, so a format 4
/// file needs no conversion, and the bump keeps older builds from reading a file that holds styled texts. Format 6
/// gives the pads their solder mask (exposed or tented), their anchor point and the turn of a slot; the bump keeps older
/// builds from reading a tented pad as an exposed one. Format 7 gives the courtyard its own layers (Top and Bottom
/// Courtyard): the graphics and texts that were on Mechanical 15 move to Top Courtyard; the bump keeps older builds
/// from reading them as ordinary mechanical drawings. Format 11 gives a component its alternative symbols
/// (`alt_symbols`, besides `symbol`) and its purchase links (`buy_links`); a format 10 file has neither, so nothing
/// needs rewriting. Format 12 gives a symbol its alternatives (`SymbolDef::alternates`, a symbol's own drawing is
/// alternative 0) and a component its default alternative (`LibComponent::symbol_alt`). A symbol's single drawing of
/// format 11 reads as the alternative "Single" (`SymbolDef::from`), so nothing needs rewriting here.
pub const LIB_FORMAT: u32 = 13;

/// Symbols a library component can use (power objects aren't library parts).
pub const LIB_SYMBOLS: [&str; 5] = ["Resistor", "Capacitor", "Inductor", "Diode", "Integrated Circuit"];

/// Everything a library file holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibContents {
    pub components: Vec<LibComponent>,
    pub symbols: Vec<SymbolDef>,
    pub footprints: Vec<FootprintDef>,
}

/// The versioned wrapper: `{ "format": 3, "components": [...], "symbols": [...], "footprints": [...] }`.
/// Each file of a format-3 library holds only its own array; a format-2 file holds all three.
#[derive(Deserialize)]
struct LibFile {
    #[serde(default)]
    components: Vec<LibComponent>,
    #[serde(default)]
    symbols: Vec<SymbolDef>,
    #[serde(default)]
    footprints: Vec<FootprintDef>,
}

#[derive(Serialize)]
struct LibFileRef<'a> {
    format: u32,
    components: &'a [LibComponent],
    symbols: &'a [SymbolDef],
    footprints: &'a [FootprintDef],
}

#[derive(Serialize)]
struct ComponentsOut<'a> {
    format: u32,
    components: &'a [LibComponent],
}

#[derive(Serialize)]
struct SymbolsOut<'a> {
    format: u32,
    symbols: &'a [SymbolDef],
}

#[derive(Serialize)]
struct FootprintsOut<'a> {
    format: u32,
    footprints: &'a [FootprintDef],
}

/// `Library.json`: the library's own details (its name is its folder name).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LibMeta {
    #[serde(default)]
    pub format: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_version")]
    pub version: String,
}

fn default_version() -> String {
    "1".into()
}

impl Default for LibMeta {
    fn default() -> Self {
        LibMeta {
            format: LIB_FORMAT,
            description: String::new(),
            version: default_version(),
        }
    }
}

/// Parses a library file in any supported format. Returns the contents and the format the file
/// was written in (0 for the old bare array).
pub fn parse_library(s: &str) -> Result<(LibContents, u32), String> {
    let mut v: serde_json::Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
    let format = if v.is_array() {
        v = serde_json::json!({ "components": v });
        0
    } else {
        v.get("format")
            .and_then(|f| f.as_u64())
            .ok_or_else(|| "not a component library (no \"format\" number)".to_string())?
    };
    if format > LIB_FORMAT as u64 {
        return Err(format!(
            "saved by a newer PCBCraft (library format {format}, this version reads up to {LIB_FORMAT})"
        ));
    }
    if format < 2 {
        upgrade_legacy_components(&mut v);
    }
    if format < 3 {
        migrate_v2_v3(&mut v);
    }
    if format < 4 {
        migrate_v3_v4(&mut v);
    }
    if format < 5 {
        migrate_v4_v5(&mut v);
    }
    if format < 6 {
        migrate_v5_v6(&mut v);
    }
    if format < 7 {
        migrate_v6_v7(&mut v);
    }
    if format < 8 {
        migrate_v7_v8(&mut v);
    }
    if format < 9 {
        migrate_v8_v9(&mut v);
    }
    if format < 10 {
        migrate_v9_v10(&mut v);
    }
    if format < 11 {
        migrate_v10_v11(&mut v);
    }
    if format < 12 {
        migrate_v11_v12(&mut v);
    }
    if format < 13 {
        migrate_v12_v13(&mut v);
    }
    let file: LibFile = serde_json::from_value(v).map_err(|e| e.to_string())?;
    Ok((
        LibContents {
            components: file.components,
            symbols: file.symbols,
            footprints: file.footprints,
        },
        format as u32,
    ))
}

/// Format 7 to 8: the pad shapes are Rect, Round, Slot and Custom. A rounded rectangle becomes a Rect with a
/// corner radius (its percent of the shorter side), an oval becomes a Slot, and a pad with an outline is Custom.
/// See `model::footprint::migrate_pad_shapes`.
fn migrate_v7_v8(v: &mut serde_json::Value) {
    crate::model::footprint::migrate_pad_shapes(v);
}

/// Format 8 to 9: symbols may carry the offsets of their parts (`SymbolDef::part_offsets`). A symbol without them
/// gets the automatic layout, so nothing needs rewriting.
fn migrate_v8_v9(_v: &mut serde_json::Value) {}

/// Format 9 to 10: a symbol may carry its hand-drawn single-part drawing (`SymbolDef::single`). A symbol without
/// one is laid out from its parts, as before, so nothing needs rewriting.
fn migrate_v9_v10(_v: &mut serde_json::Value) {}

/// Format 10 to 11: components may carry alternative symbols and purchase links (`LibComponent::alt_symbols`,
/// `buy_links`). A component without them reads with none, so nothing needs rewriting.
fn migrate_v10_v11(_v: &mut serde_json::Value) {}

/// Format 11 to 12: a symbol's single drawing is an alternative now (read by `SymbolDef::from`), and a component may
/// name its default alternative (`LibComponent::symbol_alt`, 0 when absent). Nothing is rewritten.
fn migrate_v11_v12(_v: &mut serde_json::Value) {}

/// Format 12 to 13: the fabrication pair Mechanical 1 / Mechanical 2 (F.Fab / B.Fab) of footprints is Top and
/// Bottom Assembly now. Their graphics and texts move there (`model::fab_layers_to_assembly`).
fn migrate_v12_v13(v: &mut serde_json::Value) {
    let Some(footprints) = v.get_mut("footprints").and_then(|s| s.as_array_mut()) else {
        return;
    };
    for fp in footprints {
        crate::model::fab_layers_to_assembly(fp);
    }
}

/// Format 6 to 7: the courtyard was drawn on Mechanical 15; it has its own layer now, Top Courtyard. Every graphic and
/// text of a footprint on Mechanical 15 moves there. Nothing else changes.
fn migrate_v6_v7(v: &mut serde_json::Value) {
    let Some(footprints) = v.get_mut("footprints").and_then(|s| s.as_array_mut()) else {
        return;
    };
    for fp in footprints {
        crate::model::courtyard_mech15_to_top(fp);
    }
}

/// Format 2 to 3: the library is split into files and the components get their type and their pin maps per
/// footprint. Older files read those as the defaults, so nothing needs rewriting.
fn migrate_v2_v3(_v: &mut serde_json::Value) {}

/// Format 4 to 5: the symbol texts get their `TextStyle`. A text without one reads and writes as before, so nothing
/// needs rewriting.
fn migrate_v4_v5(_v: &mut serde_json::Value) {}

/// Format 5 to 6: every pad of every footprint gets its mask, anchor and slot turn written out (exposed, centre, 0 degrees),
/// the values the pads had before. Nothing else changes.
fn migrate_v5_v6(v: &mut serde_json::Value) {
    let Some(footprints) = v.get_mut("footprints").and_then(|s| s.as_array_mut()) else {
        return;
    };
    for fp in footprints {
        let Some(pads) = fp.get_mut("pads").and_then(|p| p.as_array_mut()) else {
            continue;
        };
        for pad in pads {
            let Some(o) = pad.as_object_mut() else { continue };
            o.entry("mask").or_insert_with(|| "Exposed".into());
            o.entry("anchor").or_insert_with(|| "Centre".into());
            o.entry("hole_rot_deg").or_insert_with(|| 0.0.into());
        }
    }
}

/// Format 3 to 4: every closed symbol shape gets its fill mode written out, from its `filled` flag (true = body).
/// Nothing else changes: the style fields are optional and their absence is the old look.
fn migrate_v3_v4(v: &mut serde_json::Value) {
    let Some(symbols) = v.get_mut("symbols").and_then(|s| s.as_array_mut()) else {
        return;
    };
    for sym in symbols {
        let Some(graphics) = sym.get_mut("graphics").and_then(|g| g.as_array_mut()) else {
            continue;
        };
        for g in graphics {
            let Some(o) = g.as_object_mut() else { continue };
            for kind in ["Polygon", "Rect", "Circle"] {
                let Some(body) = o.get_mut(kind).and_then(|b| b.as_object_mut()) else {
                    continue;
                };
                if body.contains_key("fill") {
                    continue;
                }
                let filled = body.get("filled").and_then(|f| f.as_bool()).unwrap_or(false);
                body.insert("fill".into(), if filled { "Body" } else { "None" }.into());
            }
        }
    }
}

/// The length of a JSON array, skipping its items without building them.
struct ArrayLen(usize);

impl<'de> Deserialize<'de> for ArrayLen {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Count;
        impl<'de> serde::de::Visitor<'de> for Count {
            type Value = usize;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an array")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<usize, A::Error> {
                let mut n = 0;
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    n += 1;
                }
                Ok(n)
            }
        }
        d.deserialize_seq(Count).map(ArrayLen)
    }
}

/// The header of one library file, with only the lengths of its arrays.
#[derive(Deserialize)]
struct CountHead {
    format: u64,
    components: Option<ArrayLen>,
    symbols: Option<ArrayLen>,
    footprints: Option<ArrayLen>,
}

/// Counts the items of the library files of `dir` without building them. Formats 2 and up: the migrations after
/// format 2 rewrite fields and never add or drop an item, so the counts are the same as after the full read. None for
/// a bare array (format 0), formats 0 and 1, or a format from a newer version, so the caller reads the full library.
fn count_light(dir: &Path) -> Option<(usize, usize, usize)> {
    let mut total = (0, 0, 0);
    for name in [LIB_FILE, SYMBOLS_FILE, FOOTPRINTS_FILE] {
        let text = match std::fs::read_to_string(dir.join(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        crate::file_cache::note_read();
        // A bare array is format 0: leave it to the full reader.
        if !text.trim_start().starts_with('{') {
            return None;
        }
        let head: CountHead = serde_json::from_str(&text).ok()?;
        if head.format < 2 || head.format > LIB_FORMAT as u64 {
            return None;
        }
        total.0 += head.components.map_or(0, |n| n.0);
        total.1 += head.symbols.map_or(0, |n| n.0);
        total.2 += head.footprints.map_or(0, |n| n.0);
    }
    Some(total)
}

/// Formats 0 and 1 named symbols and footprints by their first-version kinds (`"symbol": "Chip"`,
/// `"footprint": "Res0603"`). Rewrites each component in place to the format-2 form
/// (`"symbol": "Integrated Circuit"`, `"footprints": ["RES-0603"]`).
fn upgrade_legacy_components(v: &mut serde_json::Value) {
    let Some(items) = v.get_mut("components").and_then(|c| c.as_array_mut()) else {
        return;
    };
    for item in items {
        let Some(o) = item.as_object_mut() else { continue };
        if let Some(serde_json::Value::String(old)) = o.remove("symbol") {
            let new = legacy_symbol_name(&old).map_or(old, |n| n.to_string());
            o.insert("symbol".into(), new.into());
        }
        if let Some(serde_json::Value::String(old)) = o.remove("footprint") {
            let new = legacy_footprint_name(&old).map_or(old, |n| n.to_string());
            o.insert("footprints".into(), serde_json::json!([new]));
        }
    }
}

/// A purchase link of a component (Properties > Links): a name and a web address.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Link {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LibComponent {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Schematic symbol (a name, see `Library::symbol`); None for board-only parts (connectors, holes, switches).
    #[serde(default)]
    pub symbol: Option<String>,
    /// Footprint names; the first is the default.
    #[serde(default)]
    pub footprints: Vec<String>,
    /// Symbol pin -> pad. Empty means each pad has the number of its pin.
    #[serde(default)]
    pub pin_map: Vec<(String, String)>,
    /// Comment / value placed with the part.
    #[serde(default)]
    pub value: String,
    /// Free parameters (Case/Package, Tolerance, Manufacturer, ...).
    #[serde(default)]
    pub params: Vec<(String, String)>,
    /// A net-tie: its pins may sit on different nets without an ERC error (see `netlist::erc`).
    #[serde(default)]
    pub net_tie: bool,
    /// Groups of electrically equivalent pins (symbol pin numbers, e.g. the ends of a resistor network);
    /// the pin optimizer (`board::swap`) may exchange the nets of the pins of one group.
    #[serde(default)]
    pub pin_swap: Vec<Vec<String>>,
    /// Identical gates (units) of a multi-part symbol may exchange their pins (gate swap, `board::swap`).
    #[serde(default)]
    pub gate_swap: bool,
    /// The component's type (Resistor, Capacitor, LED, IC, ...). A parameter template attached to a type
    /// is planned for a later step; empty means untyped.
    #[serde(default)]
    pub component_type: String,
    /// Pin maps for particular footprints: (footprint name, symbol pin -> pad). A footprint without an
    /// entry uses `pin_map`.
    #[serde(default)]
    pub pin_maps: Vec<(String, Vec<(String, String)>)>,
    /// Purchase links (Properties > Links of a placed part); empty for none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// Alternative symbols (names, see `Library::symbol`) besides `symbol`, which stays the default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alt_symbols: Vec<String>,
    /// Where the part can be bought: supplier pages, one of them may be the preferred one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buy_links: Vec<BuyLink>,
    /// The alternative of `symbol` a placed part draws (see `SymbolDef::alternates`; 0 = the symbol's own). Format 12.
    #[serde(default, skip_serializing_if = "crate::model::symbol::is_zero_u8")]
    pub symbol_alt: u8,
}

/// A supplier's page for a component (the supplier's name, the URL of the part there).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BuyLink {
    pub supplier: String,
    pub url: String,
    #[serde(default)]
    pub preferred: bool,
}

/// The pad of symbol pin `pin` on a footprint named `footprint`, from a component's pin maps. The one
/// resolver every reader uses (netlist, ECO, swap, editor):
/// - the footprint has its own entry in `pin_maps`: that map decides. An entry with an empty pad means
///   the pin is unmapped (None, no connection); no entry for the pin means the pad with the pin's number;
/// - no own map for the footprint: the component's default `pin_map` (older files have only this one).
///   An empty or missing entry there means the pad with the pin's number, as it always did.
pub fn pad_in<'a>(pin_maps: &'a [(String, Vec<(String, String)>)], default: &'a [(String, String)], pin: &'a str, footprint: &str) -> Option<&'a str> {
    if let Some((_, map)) = pin_maps.iter().find(|(f, _)| f == footprint) {
        return match map.iter().find(|(p, _)| p == pin) {
            Some((_, pad)) if pad.is_empty() => None,
            Some((_, pad)) => Some(pad.as_str()),
            None => Some(pin),
        };
    }
    default
        .iter()
        .find(|(p, _)| p == pin)
        .map(|(_, pad)| pad.as_str())
        .filter(|s| !s.is_empty())
        .or(Some(pin))
}

impl LibComponent {
    /// The symbol pin -> pad map to use with `footprint`: its own entry in `pin_maps`, else the default
    /// `pin_map` (the one older files have).
    pub fn pin_map_for(&self, footprint: &str) -> &[(String, String)] {
        self.pin_maps
            .iter()
            .find(|(f, _)| f == footprint)
            .map(|(_, m)| m.as_slice())
            .unwrap_or(&self.pin_map)
    }

    /// Sets the pin map of one footprint (an empty map removes its entry, so the default applies again).
    pub fn set_pin_map_for(&mut self, footprint: &str, map: Vec<(String, String)>) {
        self.pin_maps.retain(|(f, _)| f != footprint);
        if !map.is_empty() {
            self.pin_maps.push((footprint.to_string(), map));
        }
    }

    pub fn blank() -> Self {
        LibComponent {
            links: Vec::new(),
            name: "NEW_COMPONENT".into(),
            description: String::new(),
            symbol: Some("Resistor".into()),
            footprints: vec!["RES-0603".into()],
            pin_map: vec![],
            value: "10k".into(),
            params: vec![("Component Type".into(), "Resistor".into()), ("Mounting Technology".into(), "SMD".into())],
            net_tie: false,
            pin_swap: vec![],
            gate_swap: false,
            component_type: "Resistor".into(),
            pin_maps: vec![],
            alt_symbols: vec![],
            symbol_alt: 0,
            buy_links: vec![],
        }
    }

    /// Category used by the Components panel's drop-down.
    pub fn in_category(&self, c: usize) -> bool {
        let symbol = self.symbol.as_deref();
        let footprint = self.footprints.first().map(String::as_str);
        match c {
            1 => matches!(symbol, Some("Resistor") | Some("Inductor")),
            2 => symbol == Some("Capacitor"),
            3 => symbol == Some("Diode"),
            4 => symbol == Some("Integrated Circuit"),
            5 => matches!(footprint, Some("HDR-1x4") | Some("KEY-SWITCH")),
            6 => footprint == Some("HOLE-3.2"),
            _ => true,
        }
    }

    pub fn matches(&self, q: &str) -> bool {
        let q = q.trim().to_ascii_lowercase();
        q.is_empty()
            || self.name.to_ascii_lowercase().contains(&q)
            || self.description.to_ascii_lowercase().contains(&q)
            || self.value.to_ascii_lowercase().contains(&q)
            || self.params.iter().any(|(_, v)| v.to_ascii_lowercase().contains(&q))
    }
}

pub const CATEGORIES: [&str; 7] = ["All", "Resistors", "Capacitors", "Diodes", "ICs", "Connectors", "Mechanical"];

/// Writes `text` to `path` through a temporary file next to it, then renames it over `path`.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn to_pretty<T: Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}

pub struct Library {
    pub dir: PathBuf,
    pub items: Vec<LibComponent>,
    /// Symbol definitions saved with the library (the built-in ones are always available too).
    pub symbols: Vec<SymbolDef>,
    /// Footprint definitions saved with the library (the built-in ones are always available too).
    pub footprints: Vec<FootprintDef>,
    /// The templates of an in-memory project library (`Library::in_memory`); None = the folder's `Templates.json`.
    pub mem_types: Option<Vec<crate::part_types::PartType>>,
    /// When false the library is never written (screenshot runs).
    pub persist: bool,
    pub last_error: Option<String>,
}

/// The footprint a symbol gets on the board when no library component says otherwise.
pub fn builtin_default_footprint(symbol: &str) -> Option<&'static str> {
    match symbol {
        "Resistor" | "Inductor" => Some("RES-0603"),
        "Capacitor" => Some("CAP-0603"),
        "Diode" => Some("LED-0805"),
        "Integrated Circuit" => Some("DIP-8"),
        crate::model::test_point::TEST_POINT => Some(crate::model::test_point::DEFAULT_FOOTPRINT),
        _ => None,
    }
}

fn builtin(name: &str, description: &str, symbol: Option<&str>, footprint: &str, value: &str, params: &[(&str, &str)]) -> LibComponent {
    LibComponent {
        links: Vec::new(),
        name: name.into(),
        description: description.into(),
        symbol: symbol.map(str::to_string),
        footprints: vec![footprint.into()],
        pin_map: vec![],
        value: value.into(),
        params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        net_tie: false,
        pin_swap: vec![],
        gate_swap: false,
        component_type: params
            .iter()
            .find(|(k, _)| *k == "Component Type")
            .map_or(String::new(), |(_, v)| v.to_string()),
        pin_maps: vec![],
        alt_symbols: vec![],
        symbol_alt: 0,
        buy_links: vec![],
    }
}

/// The starter components the library is created with.
pub fn builtin_components() -> Vec<LibComponent> {
    vec![
        builtin(
            "RES_10K_0603",
            "Resistor 10k 1% 0603",
            Some("Resistor"),
            "RES-0603",
            "10k",
            &[
                ("Component Type", "Resistor"),
                ("Resistance", "10k"),
                ("Tolerance", "1%"),
                ("Power", "0.1W"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "RES_470R_0603",
            "Resistor 470R 1% 0603",
            Some("Resistor"),
            "RES-0603",
            "470",
            &[
                ("Component Type", "Resistor"),
                ("Resistance", "470"),
                ("Tolerance", "1%"),
                ("Power", "0.1W"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "RES_100K_0603",
            "Resistor 100k 1% 0603",
            Some("Resistor"),
            "RES-0603",
            "100k",
            &[
                ("Component Type", "Resistor"),
                ("Resistance", "100k"),
                ("Tolerance", "1%"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "CAP_100N_0603",
            "Ceramic capacitor 100nF 50V X7R",
            Some("Capacitor"),
            "CAP-0603",
            "100n",
            &[
                ("Component Type", "Capacitor"),
                ("Capacitance", "100nF"),
                ("Voltage", "50V"),
                ("Dielectric", "X7R"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "CAP_10U_0603",
            "Ceramic capacitor 10uF 10V X5R",
            Some("Capacitor"),
            "CAP-0603",
            "10u",
            &[
                ("Component Type", "Capacitor"),
                ("Capacitance", "10uF"),
                ("Voltage", "10V"),
                ("Dielectric", "X5R"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "IND_10U_0603",
            "Inductor 10uH 0603",
            Some("Inductor"),
            "RES-0603",
            "10u",
            &[("Component Type", "Inductor"), ("Inductance", "10uH"), ("Mounting Technology", "SMD")],
        ),
        builtin(
            "LED_RED_0805",
            "Standard red LED 0805",
            Some("Diode"),
            "LED-0805",
            "LED RED",
            &[
                ("Component Type", "LED"),
                ("Colour", "Red"),
                ("Forward Voltage", "2.0V"),
                ("Forward Current", "20mA"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "LED_GREEN_0805",
            "Standard green LED 0805",
            Some("Diode"),
            "LED-0805",
            "LED GREEN",
            &[
                ("Component Type", "LED"),
                ("Colour", "Green"),
                ("Forward Voltage", "2.2V"),
                ("Forward Current", "20mA"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "LED_WHITE_0805",
            "Standard white LED 0805",
            Some("Diode"),
            "LED-0805",
            "LED WHITE",
            &[
                ("Component Type", "LED"),
                ("Colour", "White"),
                ("Forward Voltage", "2.9V"),
                ("Forward Current", "20mA"),
                ("Mounting Technology", "SMD"),
            ],
        ),
        builtin(
            "TIMER_DIP8",
            "Timer IC, DIP-8",
            Some("Integrated Circuit"),
            "DIP-8",
            "TIMER",
            &[
                ("Component Type", "IC"),
                ("Function", "Timer"),
                ("Supply", "4.5V - 16V"),
                ("Mounting Technology", "THT"),
            ],
        ),
        builtin(
            "OPAMP_DIP8",
            "Dual operational amplifier, DIP-8",
            Some("Integrated Circuit"),
            "DIP-8",
            "OPAMP",
            &[
                ("Component Type", "IC"),
                ("Function", "Op-amp"),
                ("Channels", "2"),
                ("Mounting Technology", "THT"),
            ],
        ),
        builtin(
            "HDR_1X4_2.54",
            "Pin header 1x4, 2.54mm",
            None,
            "HDR-1x4",
            "Header 4",
            &[
                ("Component Type", "Connector"),
                ("Pins", "4"),
                ("Pitch", "2.54mm"),
                ("Mounting Technology", "THT"),
            ],
        ),
        builtin(
            "KEY_SWITCH",
            "Mechanical key switch",
            None,
            "KEY-SWITCH",
            "Key",
            &[("Component Type", "Switch"), ("Travel", "4mm"), ("Mounting Technology", "THT")],
        ),
        builtin(
            "HOLE_M3",
            "Mounting hole M3, plated",
            None,
            "HOLE-3.2",
            "Hole",
            &[("Component Type", "Mechanical"), ("Hole", "3.2mm"), ("Pad", "6.0mm")],
        ),
    ]
}

impl Library {
    /// Opens the library in folder `dir`. A library that isn't persisted (screenshot and test runs) holds
    /// the built-in components and reads nothing; otherwise the folder's files are read (a missing file is
    /// empty) and a file that can't be read leaves the library read-only, so it is never overwritten.
    pub fn open(dir: PathBuf, persist: bool) -> Library {
        if !persist {
            return Library {
                dir,
                items: builtin_components(),
                symbols: vec![],
                footprints: vec![],
                persist,
                mem_types: None,
                last_error: None,
            };
        }
        // A folder without its templates file gets the built-in templates (see `part_types::migrate`).
        if let Err(e) = crate::part_types::migrate(&dir, None) {
            eprintln!("templates: {e}");
        }
        match Library::read_files(&dir) {
            Ok(c) => Library {
                dir,
                items: c.components,
                symbols: c.symbols,
                footprints: c.footprints,
                persist: true,
                mem_types: None,
                last_error: None,
            },
            Err(e) => Library {
                dir,
                items: vec![],
                symbols: vec![],
                footprints: vec![],
                persist: false,
                mem_types: None,
                last_error: Some(e),
            },
        }
    }

    /// Reads a library folder for lookups in other libraries: its contents, never written.
    pub fn load_readonly(dir: PathBuf) -> Library {
        match Library::read_files(&dir) {
            Ok(c) => Library {
                dir,
                items: c.components,
                symbols: c.symbols,
                footprints: c.footprints,
                persist: false,
                mem_types: None,
                last_error: None,
            },
            Err(e) => Library {
                dir,
                items: vec![],
                symbols: vec![],
                footprints: vec![],
                persist: false,
                mem_types: None,
                last_error: Some(e),
            },
        }
    }

    /// The library's contents as read from the files of `dir` (components, symbols and footprints, in
    /// any supported format). A missing file contributes nothing.
    pub fn read_files(dir: &Path) -> Result<LibContents, String> {
        let mut out = LibContents::default();
        for name in [LIB_FILE, SYMBOLS_FILE, FOOTPRINTS_FILE] {
            let path = dir.join(name);
            match std::fs::read_to_string(&path) {
                Ok(s) => {
                    let (c, _) = parse_library(&s).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
                    out.components.extend(c.components);
                    out.symbols.extend(c.symbols);
                    out.footprints.extend(c.footprints);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Couldn't read {}: {e}", path.display())),
            }
        }
        Ok(out)
    }

    /// A project library's contents as a library that is never written to a folder: the editors of a project
    /// library (`app/view_lib_docs.rs`) work on it, and the project copies its changes back (`projlib_ops`).
    pub fn in_memory(items: Vec<LibComponent>, symbols: Vec<SymbolDef>, footprints: Vec<FootprintDef>, types: Vec<crate::part_types::PartType>) -> Library {
        Library {
            dir: PathBuf::new(),
            items,
            symbols,
            footprints,
            persist: false,
            last_error: None,
            mem_types: Some(types),
        }
    }

    /// (components, symbols, footprints, templates) in the library folder `dir`; zero when it can't be read.
    /// Cached per folder: the files are read again only when one of them changes (see `file_cache`).
    pub fn counts(dir: &Path) -> (usize, usize, usize, usize) {
        static CACHE: FileCache<(usize, usize, usize, usize)> = FileCache::new();
        let files = [
            LIB_FILE,
            SYMBOLS_FILE,
            FOOTPRINTS_FILE,
            crate::project::library_store::StoreKind::PartTypes.file_name(),
        ]
        .map(|n| dir.join(n))
        .to_vec();
        CACHE.get_or(dir, &files, || {
            let templates = crate::part_types::load(dir).len();
            let (c, s, f) = count_light(dir)
                .or_else(|| Library::read_files(dir).ok().map(|c| (c.components.len(), c.symbols.len(), c.footprints.len())))
                .unwrap_or((0, 0, 0));
            (c, s, f, templates)
        })
    }

    /// The name of the library: its folder name.
    pub fn name(&self) -> String {
        self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The library's file for components (`Components.json`).
    pub fn file(&self) -> PathBuf {
        self.dir.join(LIB_FILE)
    }

    /// The text of each file of the library, as (file name, text): what `save` writes and what an export
    /// packs. Works without a folder on disk (the library is serialized as it is in memory).
    pub fn files(&self) -> Result<Vec<(&'static str, String)>, String> {
        Ok(vec![
            (
                LIB_FILE,
                to_pretty(&ComponentsOut {
                    format: LIB_FORMAT,
                    components: &self.items,
                })?,
            ),
            (
                SYMBOLS_FILE,
                to_pretty(&SymbolsOut {
                    format: LIB_FORMAT,
                    symbols: &self.symbols,
                })?,
            ),
            (
                FOOTPRINTS_FILE,
                to_pretty(&FootprintsOut {
                    format: LIB_FORMAT,
                    footprints: &self.footprints,
                })?,
            ),
            (META_FILE, to_pretty(&LibMeta::default())?),
        ])
    }

    fn to_json(&self) -> Result<String, String> {
        let file = LibFileRef {
            format: LIB_FORMAT,
            components: &self.items,
            symbols: &self.symbols,
            footprints: &self.footprints,
        };
        serde_json::to_string_pretty(&file).map_err(|e| e.to_string())
    }

    /// Writes the library's files into its folder, each through a temporary file so a crash never leaves
    /// half a file. `Library.json` is written only when the folder doesn't have one, so its details survive.
    pub fn save(&mut self) -> Result<(), String> {
        if !self.persist {
            return Ok(());
        }
        // A symbol whose alternatives differ in their pins is not written (the document checks it first).
        if let Some((s, why)) = self.symbols.iter().find_map(|s| crate::model::pin_mismatch(s).map(|w| (s, w))) {
            return Err(format!("Not saved: '{}': {why}", s.name));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        for (name, text) in self.files()? {
            let path = self.dir.join(name);
            if name == META_FILE && path.exists() {
                continue;
            }
            write_atomic(&path, &text)?;
        }
        self.last_error = None;
        Ok(())
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|c| c.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn component(&self, name: &str) -> Option<&LibComponent> {
        self.find(name).map(|i| &self.items[i])
    }

    /// The symbol called `name`: a library definition first, then the built-in one.
    pub fn symbol(&self, name: &str) -> Option<SymbolDef> {
        self.symbols.iter().find(|d| d.name == name).cloned().or_else(|| builtin_symbol(name))
    }

    /// The footprint called `name`: a library definition first, then the built-in one.
    pub fn footprint(&self, name: &str) -> Option<FootprintDef> {
        self.footprints.iter().find(|d| d.name == name).cloned().or_else(|| builtin_footprint(name))
    }

    /// The footprint a symbol gets on the board: the default footprint of the first library component
    /// with that symbol, else the built-in choice for the symbol.
    pub fn default_footprint_for_symbol(&self, symbol: &str) -> Option<String> {
        self.items
            .iter()
            .find(|c| c.symbol.as_deref() == Some(symbol) && !c.footprints.is_empty())
            .map(|c| c.footprints[0].clone())
            .or_else(|| builtin_default_footprint(symbol).map(str::to_string))
    }

    /// The symbol name for `s`, matched without regard to case: a library or built-in name, or the
    /// first-version kind ("Chip"). "ic" also means the integrated circuit.
    pub fn symbol_from_name(&self, s: &str) -> Option<String> {
        let l = s.trim().to_ascii_lowercase();
        if l == "ic" {
            return Some("Integrated Circuit".into());
        }
        self.symbols
            .iter()
            .map(|d| d.name.as_str())
            .chain(SYMBOL_NAMES)
            .find(|n| n.to_ascii_lowercase() == l)
            .map(str::to_string)
            .or_else(|| LEGACY_SYMBOLS.iter().find(|(old, _)| old.to_ascii_lowercase() == l).map(|(_, n)| n.to_string()))
    }

    /// The footprint name for `s`, matched without regard to case: a library or built-in name, or the
    /// first-version kind ("Res0603").
    pub fn footprint_from_name(&self, s: &str) -> Option<String> {
        let l = s.trim().to_ascii_lowercase();
        self.footprints
            .iter()
            .map(|d| d.name.as_str())
            .chain(FOOTPRINT_NAMES)
            .find(|n| n.to_ascii_lowercase() == l)
            .map(str::to_string)
            .or_else(|| {
                LEGACY_FOOTPRINTS
                    .iter()
                    .find(|(old, _)| old.to_ascii_lowercase() == l)
                    .map(|(_, n)| n.to_string())
            })
    }

    /// Adds or replaces (by name) a component and saves the library.
    pub fn upsert(&mut self, c: LibComponent, replace_at: Option<usize>) -> Result<usize, String> {
        let c = LibComponent {
            name: c.name.trim().to_string(),
            ..c
        };
        if c.name.is_empty() {
            return Err("The component needs a name".into());
        }
        if let Some(other) = self.find(&c.name) {
            if Some(other) != replace_at {
                if replace_at.is_some() {
                    return Err(format!("Another component is already called {}", c.name));
                }
                self.items[other] = c;
                self.save()?;
                return Ok(other);
            }
        }
        let at = match replace_at {
            Some(i) if i < self.items.len() => {
                self.items[i] = c;
                i
            }
            _ => {
                self.items.push(c);
                self.items.len() - 1
            }
        };
        self.save()?;
        Ok(at)
    }

    pub fn remove(&mut self, i: usize) -> Result<LibComponent, String> {
        if i >= self.items.len() {
            return Err("No such component".into());
        }
        let c = self.items.remove(i);
        self.save()?;
        Ok(c)
    }

    pub fn unique_name(&self, base: &str) -> String {
        if self.find(base).is_none() {
            return base.to_string();
        }
        (2..).map(|n| format!("{base}_{n}")).find(|n| self.find(n).is_none()).unwrap()
    }

    /// Writes a copy of the library to `path` (File > Export > Component Library).
    pub fn export_to(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let s = self.to_json()?;
        std::fs::write(path, s).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layer;

    #[test]
    fn format_6_courtyard_on_mechanical_15_reads_as_top_courtyard() {
        let mut fp = serde_json::to_value(crate::model::builtin_footprint("RES-0603").unwrap()).unwrap();
        let graphics = fp["graphics"].as_array_mut().unwrap();
        // one rectangle's side on the old courtyard layer, and one silkscreen line that must not move
        let body = graphics[0].as_object_mut().unwrap().values_mut().next().unwrap();
        body["layer"] = serde_json::json!({ "Mechanical": 15 });
        let text = serde_json::json!({ "format": 6, "components": [], "symbols": [], "footprints": [fp] }).to_string();
        let (contents, format) = parse_library(&text).unwrap();
        assert_eq!(format, 6);
        let def = &contents.footprints[0];
        assert_eq!(def.graphics[0].layer(), Layer::CourtyardTop);
        assert_eq!(def.graphics[1].layer(), Layer::TopOverlay);
        assert!(def.graphics.iter().all(|g| g.layer() != Layer::Mechanical(15)));
    }

    fn sample(name: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            ..LibComponent::blank()
        }
    }

    fn lib_with(items: Vec<LibComponent>) -> Library {
        Library {
            dir: PathBuf::new(),
            items,
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    #[test]
    fn parse_bare_array_is_format_0_and_converts_names() {
        let s = r#"[{"name":"R1","description":"","symbol":"Resistor","footprint":"Res0603","value":"10k","params":[]},
                    {"name":"H1","symbol":null,"footprint":"MountHole"}]"#;
        let (c, format) = parse_library(s).unwrap();
        assert_eq!(format, 0);
        assert_eq!(c.components.len(), 2);
        assert_eq!(c.components[0].symbol.as_deref(), Some("Resistor"));
        assert_eq!(c.components[0].footprints, vec!["RES-0603"]);
        assert_eq!(c.components[0].value, "10k");
        assert_eq!(c.components[1].symbol, None);
        assert_eq!(c.components[1].footprints, vec!["HOLE-3.2"]);
    }

    #[test]
    fn parse_format_1_converts_symbol_and_footprint_names() {
        let s = r#"{"format":1,"components":[
                {"name":"U1","symbol":"Chip","footprint":"Dip8","value":"TIMER"},
                {"name":"J1","symbol":null,"footprint":"Header4"},
                {"name":"D1","symbol":"Diode","footprint":"Led0805"}]}"#;
        let (c, format) = parse_library(s).unwrap();
        assert_eq!(format, 1);
        assert_eq!(c.components[0].symbol.as_deref(), Some("Integrated Circuit"));
        assert_eq!(c.components[0].footprints, vec!["DIP-8"]);
        assert_eq!(c.components[1].symbol, None);
        assert_eq!(c.components[1].footprints, vec!["HDR-1x4"]);
        assert_eq!(c.components[2].footprints, vec!["LED-0805"]);
        assert!(c.symbols.is_empty() && c.footprints.is_empty());
    }

    #[test]
    fn parse_format_2_keeps_definitions() {
        let s = r#"{"format":2,"components":[{"name":"C1","symbol":"Capacitor","footprints":["CAP-0603","X"]}],
                    "symbols":[],"footprints":[]}"#;
        let (c, format) = parse_library(s).unwrap();
        assert_eq!(format, 2);
        assert_eq!(c.components[0].footprints, vec!["CAP-0603", "X"]);
    }

    #[test]
    fn newer_format_is_an_error() {
        let s = serde_json::json!({ "format": LIB_FORMAT + 1, "components": [] }).to_string();
        let err = parse_library(&s).unwrap_err();
        assert!(err.contains("newer PCBCraft"), "unexpected error: {err}");
    }

    #[test]
    fn serialize_then_parse_round_trip_with_definitions() {
        let mut sym = builtin_symbol("Resistor").unwrap();
        sym.name = "MY_R".into();
        let mut fp = builtin_footprint("RES-0603").unwrap();
        fp.name = "MY-RES".into();
        let mut lib = lib_with(vec![sample("U1"), sample("L1")]);
        lib.symbols = vec![sym.clone()];
        lib.footprints = vec![fp.clone()];
        let (back, format) = parse_library(&lib.to_json().unwrap()).unwrap();
        assert_eq!(format, LIB_FORMAT);
        assert_eq!(
            back,
            LibContents {
                components: lib.items.clone(),
                symbols: vec![sym],
                footprints: vec![fp]
            }
        );
    }

    #[test]
    fn builtin_components_are_14_unique_and_name_builtin_definitions() {
        let items = builtin_components();
        assert_eq!(items.len(), 14);
        let names: std::collections::BTreeSet<&str> = items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.len(), 14);
        for c in &items {
            if let Some(s) = &c.symbol {
                assert!(builtin_symbol(s).is_some(), "{}: symbol {s}", c.name);
            }
            assert!(!c.footprints.is_empty(), "{}", c.name);
            for f in &c.footprints {
                assert!(builtin_footprint(f).is_some(), "{}: footprint {f}", c.name);
            }
        }
        let resistors = items.iter().filter(|c| c.in_category(1)).count();
        assert_eq!(resistors, 4);
    }

    #[test]
    fn names_resolve_by_display_name_or_old_spelling() {
        let lib = lib_with(vec![]);
        assert_eq!(lib.symbol_from_name("Chip").as_deref(), Some("Integrated Circuit"));
        assert_eq!(lib.symbol_from_name("integrated circuit").as_deref(), Some("Integrated Circuit"));
        assert_eq!(lib.symbol_from_name("IC").as_deref(), Some("Integrated Circuit"));
        assert_eq!(lib.symbol_from_name(" power ").as_deref(), Some("Power Port"));
        assert_eq!(lib.symbol_from_name("Nope"), None);
        assert_eq!(lib.footprint_from_name("Res0603").as_deref(), Some("RES-0603"));
        assert_eq!(lib.footprint_from_name("res-0603").as_deref(), Some("RES-0603"));
        assert_eq!(lib.footprint_from_name("KeySwitch").as_deref(), Some("KEY-SWITCH"));
        assert_eq!(lib.footprint_from_name("nope"), None);
    }

    #[test]
    fn library_definitions_come_before_builtins() {
        let mut lib = lib_with(vec![]);
        let mut sym = builtin_symbol("Diode").unwrap();
        sym.name = "Diode".into();
        sym.description = "custom".into();
        lib.symbols.push(sym);
        assert_eq!(lib.symbol("Diode").unwrap().description, "custom");
        assert_eq!(lib.symbol("Resistor").unwrap().name, "Resistor");
        assert!(lib.symbol("Nope").is_none());
        assert!(lib.footprint("DIP-8").is_some());
        assert!(lib.footprint("NOPE").is_none());
    }

    #[test]
    fn default_footprint_comes_from_the_first_matching_component_or_the_builtin_table() {
        let lib = lib_with(vec![]);
        assert_eq!(lib.default_footprint_for_symbol("Integrated Circuit").as_deref(), Some("DIP-8"));
        assert_eq!(lib.default_footprint_for_symbol("Diode").as_deref(), Some("LED-0805"));
        assert_eq!(lib.default_footprint_for_symbol("Capacitor").as_deref(), Some("CAP-0603"));
        assert_eq!(lib.default_footprint_for_symbol("Ground Port"), None);
        let mut chip = sample("MY_CHIP");
        chip.symbol = Some("Integrated Circuit".into());
        chip.footprints = vec!["SOIC-8".into(), "DIP-8".into()];
        let lib = lib_with(vec![chip]);
        assert_eq!(lib.default_footprint_for_symbol("Integrated Circuit").as_deref(), Some("SOIC-8"));
    }

    fn cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-libcounts-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn counts_match_full_read_and_follow_changes() {
        let dir = cache_dir("follow");
        let mut lib = Library {
            dir: dir.clone(),
            items: vec![sample("A"), sample("B")],
            symbols: crate::model::builtin_symbols(),
            footprints: crate::model::builtin_footprints(),
            persist: true,
            last_error: None,
            mem_types: None,
        };
        lib.save().unwrap();
        let full = |d: &Path| {
            let c = Library::read_files(d).unwrap();
            (c.components.len(), c.symbols.len(), c.footprints.len())
        };
        assert_eq!(Library::counts(&dir), (2, lib.symbols.len(), lib.footprints.len(), 0));
        assert_eq!(Library::counts(&dir), (full(&dir).0, full(&dir).1, full(&dir).2, 0));

        // A save with one more component changes the file, so the counts are read again.
        lib.items.push(sample("C"));
        lib.save().unwrap();
        assert_eq!(Library::counts(&dir), (3, lib.symbols.len(), lib.footprints.len(), 0));

        // A deleted file counts as empty.
        std::fs::remove_file(dir.join(FOOTPRINTS_FILE)).unwrap();
        assert_eq!(Library::counts(&dir), (3, lib.symbols.len(), 0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn second_call_does_not_read_the_files() {
        let dir = cache_dir("reads");
        // A large folder: 20 000 components, as a stand-in for a real library.
        let items: Vec<LibComponent> = (0..20_000).map(|i| sample(&format!("PART-{i:05}"))).collect();
        let mut lib = Library {
            dir: dir.clone(),
            items,
            symbols: crate::model::builtin_symbols(),
            footprints: crate::model::builtin_footprints(),
            persist: true,
            mem_types: None,
            last_error: None,
        };
        lib.save().unwrap();

        let before = crate::file_cache::reads();
        let t = std::time::Instant::now();
        let first = Library::counts(&dir);
        let first_time = t.elapsed();
        let after_first = crate::file_cache::reads();
        assert!(after_first > before, "the first call reads the files");

        let t = std::time::Instant::now();
        let second = Library::counts(&dir);
        let second_time = t.elapsed();
        assert_eq!(first, second);
        assert_eq!(crate::file_cache::reads(), after_first, "the second call reads nothing");
        eprintln!("library counts: first call {first_time:?}, second call {second_time:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_bare_array_falls_back_to_full_read() {
        let dir = cache_dir("legacy");
        std::fs::write(dir.join(LIB_FILE), r#"[{"name":"X"},{"name":"Y"}]"#).unwrap();
        assert_eq!(count_light(&dir), None);
        assert_eq!(Library::counts(&dir), (2, 0, 0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_or_newer_format_counts_zero() {
        let dir = cache_dir("newer");
        std::fs::write(dir.join(LIB_FILE), r#"{"format":99,"components":[{"name":"X"}]}"#).unwrap();
        assert_eq!(Library::counts(&dir), (0, 0, 0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod style_migration_tests {
    use super::*;
    use crate::model::{builtin_symbol, FillMode, SymGraphic, TextAlign};

    #[test]
    fn a_format_3_library_gets_the_fill_modes_written_out() {
        let sym = serde_json::to_value(builtin_symbol("Integrated Circuit").unwrap()).unwrap();
        let text = serde_json::json!({ "format": 3, "components": [], "symbols": [sym], "footprints": [] }).to_string();
        let (contents, format) = parse_library(&text).unwrap();
        assert_eq!(format, 3);
        match &contents.symbols[0].graphics[0] {
            SymGraphic::Polygon { filled, style, .. } => {
                assert!(*filled);
                assert_eq!(style.fill_mode(*filled), FillMode::Body);
                assert!(style.width.is_none() && style.line_color.is_none() && style.fill_color.is_none());
            }
            _ => panic!("the chip's body is a polygon"),
        }
    }

    #[test]
    fn the_format_is_5_and_a_newer_one_is_refused() {
        assert_eq!(LIB_FORMAT, 13);
        let text = serde_json::json!({ "format": LIB_FORMAT + 1, "components": [] }).to_string();
        assert!(parse_library(&text).is_err());
    }

    #[test]
    fn a_format_8_library_reads_with_its_symbols_unchanged() {
        let old = serde_json::json!({
            "format": 8,
            "components": [],
            "symbols": [{
                "name": "Dual", "description": "", "prefix": "U", "default_value": "", "power": null, "parts": 2,
                "bbox": [[-10.0, -10.0], [10.0, 10.0]],
                "pins": [{ "number": "1", "name": "", "ptype": "Passive", "pos": [-10.0, 0.0], "len": 10.0, "dir": 2, "show_number": true, "show_name": false, "part": 1 }],
                "graphics": []
            }],
            "footprints": []
        })
        .to_string();
        let (lib, format) = parse_library(&old).unwrap();
        assert_eq!(format, 8);
        let sym = &lib.symbols[0];
        assert_eq!(sym.parts, 2);
        assert!(sym.part_offsets.is_empty(), "no offsets: the automatic layout");
    }

    #[test]
    fn a_format_11_library_reads_its_single_drawing_as_an_alternative() {
        let old = serde_json::json!({
            "format": 11,
            "components": [{ "name": "Dual", "symbol": "Dual", "footprints": [] }],
            "symbols": [{
                "name": "Dual", "description": "", "prefix": "U", "default_value": "", "power": null, "parts": 2,
                "bbox": [[-10.0, -10.0], [10.0, 10.0]],
                "pins": [{ "number": "1", "name": "", "ptype": "Passive", "pos": [-10.0, 0.0], "len": 10.0, "dir": 2, "show_number": true, "show_name": false, "part": 1 }],
                "graphics": [],
                "single": { "pins": [{ "number": "1", "name": "", "ptype": "Passive", "pos": [-10.0, 0.0], "len": 10.0, "dir": 2, "show_number": true, "show_name": false, "part": 0 }], "graphics": [], "bbox": [[-10.0, -10.0], [10.0, 10.0]] }
            }],
            "footprints": []
        })
        .to_string();
        let (lib, format) = parse_library(&old).unwrap();
        assert_eq!(format, 11);
        assert_eq!(lib.symbols[0].alt_count(), 2);
        assert_eq!(lib.symbols[0].alt_name(1), "Single");
        assert_eq!(lib.components[0].symbol_alt, 0, "the default alternative is the symbol's own");
        assert_eq!(crate::model::pin_mismatch(&lib.symbols[0]), None, "the same pin");
        let back = serde_json::to_string(&lib.symbols[0]).unwrap();
        assert!(!back.contains("single"));
    }

    #[test]
    fn a_format_9_library_reads_as_format_10_with_no_single_drawing() {
        let old = serde_json::json!({
            "format": 9,
            "components": [],
            "symbols": [{
                "name": "Dual", "description": "", "prefix": "U", "default_value": "", "power": null, "parts": 2,
                "bbox": [[-10.0, -10.0], [10.0, 10.0]],
                "pins": [{ "number": "1", "name": "", "ptype": "Passive", "pos": [-10.0, 0.0], "len": 10.0, "dir": 2, "show_number": true, "show_name": false, "part": 1 }],
                "graphics": []
            }],
            "footprints": []
        })
        .to_string();
        let (lib, format) = parse_library(&old).unwrap();
        assert_eq!(format, 9);
        assert!(lib.symbols[0].alternates.is_empty(), "no alternatives: laid out from the parts, as before");
        assert_eq!(crate::model::pin_mismatch(&lib.symbols[0]), None, "nothing to compare");
    }

    #[test]
    fn a_format_4_library_with_plain_texts_reads_unchanged() {
        let old = serde_json::json!({
            "format": 4,
            "components": [],
            "symbols": [{
                "name": "Note", "description": "", "prefix": "", "default_value": "", "power": null, "parts": 1,
                "bbox": [[0.0, 0.0], [10.0, 2.0]], "pins": [],
                "graphics": [{ "Text": { "pos": [0.0, 1.0], "text": "{value}", "size": 6.0, "align": "CenterBottom" } }]
            }],
            "footprints": []
        })
        .to_string();
        let (back, format) = parse_library(&old).unwrap();
        assert_eq!(format, 4);
        match &back.symbols[0].graphics[0] {
            SymGraphic::Text { style, align, .. } => {
                assert!(style.is_none());
                assert_eq!(*align, TextAlign::CenterBottom);
            }
            other => panic!("a text, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod pad_format_tests {
    use super::*;
    use crate::model::{Anchor, FootprintDef, PadDef, PadMask};

    /// A library file in format `format` with one footprint holding one pad; the pad's new fields are removed from
    /// the JSON when `old` is set (a format 5 file has none of them).
    fn file(format: u32, pad: PadDef, old: bool) -> String {
        let fp = FootprintDef {
            layers: Default::default(),
            name: "P".into(),
            pads: vec![pad],
            ..Default::default()
        };
        let mut v = serde_json::to_value(&fp).unwrap();
        if old {
            for p in v["pads"].as_array_mut().unwrap() {
                let o = p.as_object_mut().unwrap();
                for k in ["mask", "anchor", "hole_rot_deg"] {
                    o.remove(k);
                }
            }
        }
        serde_json::json!({ "format": format, "components": [], "symbols": [], "footprints": [v] }).to_string()
    }

    #[test]
    fn a_format_5_pad_gets_its_mask_anchor_and_slot_turn_written_out() {
        let (lib, format) = parse_library(&file(5, PadDef::default(), true)).unwrap();
        assert_eq!(format, 5);
        let p = &lib.footprints[0].pads[0];
        assert_eq!((p.mask, p.anchor, p.hole_rot_deg), (PadMask::Exposed, Anchor::Centre, 0.0));
    }

    #[test]
    fn a_tented_pad_in_a_format_6_file_reads_back_tented() {
        let pad = PadDef {
            mask: PadMask::Tented,
            anchor: Anchor::TopLeft,
            ..Default::default()
        };
        let (lib, format) = parse_library(&file(6, pad.clone(), false)).unwrap();
        assert_eq!(format, 6);
        assert_eq!(lib.footprints[0].pads[0], pad);
    }

    #[test]
    fn a_format_7_library_rounded_pad_becomes_a_rect_with_a_radius() {
        let mut def = serde_json::to_value(crate::model::FootprintDef::default()).unwrap();
        def["name"] = "RR".into();
        def["pads"] = serde_json::json!([{
            "number": "1", "pos": [0, 0], "size": [2000000, 1000000], "shape": { "RoundRect": { "ratio_pct": 30 } },
            "hole": 0, "layers": "Top", "rot_deg": 0.0, "paste": true, "mask_expansion": 0, "custom": []
        }]);
        let text = serde_json::json!({ "format": 7, "components": [], "footprints": [def] }).to_string();
        let (lib, format) = parse_library(&text).unwrap();
        assert_eq!(format, 7);
        let p = &lib.footprints[0].pads[0];
        assert_eq!((p.shape, p.corner_radius), (crate::model::PadShape::Rect, crate::units::Nm(300_000)));
    }

    #[test]
    fn the_format_is_seven_and_a_newer_file_is_refused() {
        assert_eq!(LIB_FORMAT, 13);
        assert!(parse_library(&file(LIB_FORMAT + 1, PadDef::default(), false)).is_err());
    }

    #[test]
    fn a_format_12_library_moves_footprint_fab_graphics_to_assembly() {
        let mut v = serde_json::json!({ "footprints": [{ "graphics": [
            { "Line": { "layer": { "Mechanical": 1 } } },
            { "Line": { "layer": { "Mechanical": 2 } } },
            { "Line": { "layer": { "Mechanical": 3 } } }
        ], "texts": [{ "layer": { "Mechanical": 1 } }] }] });
        migrate_v12_v13(&mut v);
        let fp = &v["footprints"][0];
        assert_eq!(fp["graphics"][0]["Line"]["layer"], serde_json::json!("AssemblyTop"));
        assert_eq!(fp["graphics"][1]["Line"]["layer"], serde_json::json!("AssemblyBottom"));
        assert_eq!(fp["graphics"][2]["Line"]["layer"], serde_json::json!({ "Mechanical": 3 }));
        assert_eq!(fp["texts"][0]["layer"], serde_json::json!("AssemblyTop"));
    }
}
