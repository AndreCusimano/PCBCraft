//! User power port symbols, kept in `PowerPorts.json` in the library folder (next to `SheetTemplates.json`). A power
//! port is a `SymbolDef` with a power style (`power`) and one pin: its connection point. A user symbol with the name
//! of a built-in power port overrides it (an edited built-in); the others are added to the Power group of the
//! schematic toolbar. Everything here is plain logic; the editor is `app/dlg_power_symbols.rs`.
//!
//! The schematic directives (Parameter Set, Generic No ERC, Differential Pair) have symbol definitions too, kept in the
//! same file in `directives`. A definition the user edited replaces the built-in drawing (`directive_def`); the sheets
//! draw from it. These have no Power style and no net name.

use std::path::Path;
use std::sync::RwLock;

use serde::Serialize;

use crate::model::{builtin_symbol, DocKind, PinDef, PinType, PowerStyle, SymGraphic, SymStroke, SymStyle, SymbolDef, Workspace, SYMBOL_NAMES};
use crate::sheet_geom::obj_directive::{blank, builtin_def};

/// The file of the user power symbols, in the library folder.
pub const FILE_NAME: &str = "PowerPorts.json";
/// Format written to the file: `{format, symbols: [...], hidden: [...], directives: [...]}`. `directives` is missing in
/// files written before the directives were editable: none is edited then. Format 2 added the class name and the "DP"
/// tag to edited directives as texts of the definition; format 3: directives draw no names, so those exact texts are
/// taken out again on reading (`migrate_v2_v3`). Format 1 files never had them (`migrate_v1_v2` changes nothing).
pub const FORMAT: u32 = 3;

/// The schematic directives' names: the Parameter Set flag, the No ERC cross and the Differential Pair mark.
pub const PARAM_SET: &str = "Parameter Set";
pub const NO_ERC: &str = "Generic No ERC";
pub const DIFF_PAIR: &str = "Differential Pair";
pub const DIRECTIVE_NAMES: [&str; 3] = [PARAM_SET, NO_ERC, DIFF_PAIR];

/// The user's directive definitions as the sheets draw them. Set whenever the file is read or saved (`set_directives`);
/// a sheet asks for a directive's definition (`directive_def`) and gets the override, else the built-in drawing.
static DIRECTIVE_OVERRIDES: RwLock<Vec<SymbolDef>> = RwLock::new(Vec::new());

/// Built-in power ports that are not standard defaults: their definitions stay in the model (old sheets draw them),
/// but they are not listed in Customize... nor in the toolbar's Power group.
pub const NOT_LISTED: [&str; 3] = ["Power Port +12", "Power Port +5", "Power Port -5"];

/// The power symbols as saved: the user symbols and the names of the built-in power ports the user hid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stored {
    pub symbols: Vec<SymbolDef>,
    pub hidden: Vec<String>,
    /// The edited directive definitions (the built-in directives they replace, by name).
    pub directives: Vec<SymbolDef>,
}

#[derive(Serialize)]
struct FileOut<'a> {
    format: u32,
    symbols: &'a [SymbolDef],
    hidden: &'a [String],
    directives: &'a [SymbolDef],
}

/// The built-in power ports offered in the Power group, in the order of `SYMBOL_NAMES` (the sheet port is not a power
/// port; the `NOT_LISTED` ones are left out).
pub fn builtin_names() -> Vec<&'static str> {
    SYMBOL_NAMES
        .into_iter()
        .filter(|n| *n != "Sheet Port" && !NOT_LISTED.contains(n) && builtin_symbol(n).is_some_and(|d| d.power.is_some()))
        .collect()
}

/// Whether `name` is a built-in power port.
pub fn is_builtin(name: &str) -> bool {
    builtin_names().contains(&name)
}

/// The definition the sheets draw for the directive `name` with the edited definitions `user`: the user's, else the
/// built-in drawing. A name that is no directive gives an empty definition.
pub fn directive_in(name: &str, user: &[SymbolDef]) -> SymbolDef {
    user.iter()
        .find(|d| d.name == name)
        .cloned()
        .or_else(|| builtin_def(name))
        .unwrap_or_else(|| blank(name))
}

/// The definition the sheets draw for the directive `name` now (see `set_directives`).
pub fn directive_def(name: &str) -> SymbolDef {
    let list = DIRECTIVE_OVERRIDES.read().unwrap_or_else(|e| e.into_inner());
    directive_in(name, &list)
}

/// Gives the sheets the edited directive definitions: called when the file is read or saved.
pub fn set_directives(user: &[SymbolDef]) {
    *DIRECTIVE_OVERRIDES.write().unwrap_or_else(|e| e.into_inner()) = user.to_vec();
}

/// The three directives as the Directives tab lists them: each one's definition with the user's edits (`directive_in`).
pub fn directive_list(user: &[SymbolDef]) -> Vec<SymbolDef> {
    DIRECTIVE_NAMES.iter().map(|n| directive_in(n, user)).collect()
}

/// Whether the directive `name` is edited (a user definition replaces its built-in drawing) or built in.
pub fn directive_kind(name: &str, user: &[SymbolDef]) -> Kind {
    if user.iter().any(|d| d.name == name) {
        Kind::Edited
    } else {
        Kind::Builtin
    }
}

/// The definition a placed power port named `name` takes: the user symbol of that name first, else the built-in one.
pub fn resolve(name: &str, user: &[SymbolDef]) -> Option<SymbolDef> {
    user.iter().find(|d| d.name == name).cloned().or_else(|| builtin_symbol(name))
}

/// The power ports of the Power group: each built-in power port (its user override when it has one), then the user
/// power symbols that are not built-in names, in file order.
pub fn power_symbols(user: &[SymbolDef]) -> Vec<SymbolDef> {
    let mut out: Vec<SymbolDef> = builtin_names().into_iter().filter_map(|n| resolve(n, user)).collect();
    out.extend(user.iter().filter(|d| !is_builtin(&d.name)).cloned());
    out
}

/// Where a power symbol of the list comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A built-in power port, drawn as built in.
    Builtin,
    /// A built-in power port with a user drawing over it.
    Edited,
    /// A power symbol the user made.
    User,
}

/// The Power group's symbols as the user sees them: `power_symbols` without the built-ins the user hid. A hidden name
/// that has a user drawing (an edited built-in) is still shown: hiding applies to the plain built-in only.
pub fn shown(user: &[SymbolDef], hidden: &[String]) -> Vec<SymbolDef> {
    power_symbols(user)
        .into_iter()
        .filter(|d| !(hidden.contains(&d.name) && !user.iter().any(|u| u.name == d.name)))
        .collect()
}

/// What the Delete button of a row does: a user symbol is removed, an edited built-in is reset (its drawing removed),
/// a plain built-in is hidden from the list and the toolbar.
pub fn delete_row(draft: &mut Vec<SymbolDef>, hidden: &mut Vec<String>, name: &str) {
    match kind_of(name, draft) {
        Kind::Builtin => {
            if !hidden.iter().any(|h| h == name) {
                hidden.push(name.to_string());
            }
        }
        Kind::Edited | Kind::User => draft.retain(|d| d.name != name),
    }
}

/// Restore defaults: every built-in power port is listed again.
pub fn restore_defaults(hidden: &mut Vec<String>) {
    hidden.clear();
}

/// The kind of the power symbol named `name`, given the user symbols.
pub fn kind_of(name: &str, user: &[SymbolDef]) -> Kind {
    match (is_builtin(name), user.iter().any(|d| d.name == name)) {
        (true, false) => Kind::Builtin,
        (true, true) => Kind::Edited,
        _ => Kind::User,
    }
}

/// Reads the power symbols of `dir`. A missing file is none. Returns them and one message for each entry that was
/// skipped (not a power symbol, no name, a name used twice, a name of a built-in that is not a power port).
pub fn load(dir: &Path) -> (Stored, Vec<String>) {
    let text = match std::fs::read_to_string(dir.join(FILE_NAME)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Stored::default(), vec![]),
        Err(e) => return (Stored::default(), vec![format!("{FILE_NAME}: {e}")]),
    };
    let root: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return (Stored::default(), vec![format!("{FILE_NAME}: skipped, {e}")]),
    };
    // `hidden` is missing in files written before it existed: none is hidden.
    let hidden: Vec<String> = root.get("hidden").and_then(|h| serde_json::from_value(h.clone()).ok()).unwrap_or_default();
    let entries = root.get("symbols").and_then(|s| s.as_array()).cloned().unwrap_or_default();
    let mut out: Vec<SymbolDef> = vec![];
    let mut msgs = vec![];
    let mut directives: Vec<SymbolDef> = vec![];
    let dir_entries = root.get("directives").and_then(|s| s.as_array()).cloned().unwrap_or_default();
    for (i, entry) in dir_entries.into_iter().enumerate() {
        match serde_json::from_value::<SymbolDef>(entry) {
            Err(e) => msgs.push(format!("{FILE_NAME} directive {}: skipped, {e}", i + 1)),
            Ok(def) if !DIRECTIVE_NAMES.contains(&def.name.as_str()) => msgs.push(format!("'{}': skipped, not a directive", def.name)),
            Ok(def) if directives.iter().any(|o| o.name == def.name) => msgs.push(format!("'{}': skipped, duplicate directive", def.name)),
            Ok(def) => directives.push(def),
        }
    }
    let format = root.get("format").and_then(|f| f.as_u64()).unwrap_or(1);
    if format < 2 {
        migrate_v1_v2(&mut directives);
    }
    if format < 3 {
        migrate_v2_v3(&mut directives);
    }
    // Drawn exactly as the built-in: not an edit (as `sync_directive` keeps no entry for it).
    directives.retain(|d| !builtin_def(&d.name).is_some_and(|b| same_drawing(&b, d)));
    for (i, entry) in entries.into_iter().enumerate() {
        let def: SymbolDef = match serde_json::from_value(entry) {
            Ok(d) => d,
            Err(e) => {
                msgs.push(format!("{FILE_NAME} entry {}: skipped, {e}", i + 1));
                continue;
            }
        };
        if def.name.trim().is_empty() {
            msgs.push(format!("{FILE_NAME} entry {}: skipped, no name", i + 1));
        } else if def.power.is_none() {
            msgs.push(format!("'{}': skipped, not a power port", def.name));
        } else if SYMBOL_NAMES.contains(&def.name.as_str()) && !is_builtin(&def.name) {
            msgs.push(format!("'{}': skipped, a built-in symbol has this name", def.name));
        } else if DIRECTIVE_NAMES.contains(&def.name.as_str()) {
            msgs.push(format!("'{}': skipped, a directive has this name", def.name));
        } else if out.iter().any(|o| o.name == def.name) {
            msgs.push(format!("'{}': skipped, duplicate name", def.name));
        } else if is_builtin(&def.name) && builtin_symbol(&def.name).is_some_and(|b| same_drawing(&b, &def)) {
            // Drawn exactly as the built-in (say an edit the standard drawings caught up with): no override, the row
            // shows "built-in", as `sync` keeps no entry for it.
        } else {
            out.push(def);
        }
    }
    (
        Stored {
            symbols: out,
            hidden,
            directives,
        },
        msgs,
    )
}

/// Format 1 to 2: format 2 gave edited directives their class name and "DP" tag as texts. Directives draw no names now
/// (format 3), so nothing is added: the step is kept to name the format change.
fn migrate_v1_v2(_directives: &mut [SymbolDef]) {}

/// Format 2 to 3: the class name (`{value}`) and the "DP" tag format 2 added to an edited directive, at their built-in
/// places, are taken out (`obj_directive::strip_auto_texts`); a text the user drew himself stays.
fn migrate_v2_v3(directives: &mut [SymbolDef]) {
    for d in directives.iter_mut() {
        crate::sheet_geom::obj_directive::strip_auto_texts(d);
    }
}

/// Writes the power symbols to `dir/PowerPorts.json`.
pub fn save(dir: &Path, stored: &Stored) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let out = FileOut {
        format: FORMAT,
        symbols: &stored.symbols,
        hidden: &stored.hidden,
        directives: &stored.directives,
    };
    let text = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(FILE_NAME), text).map_err(|e| format!("Could not write {FILE_NAME}: {e}"))
}

/// Whether `name` can be given to a power symbol of the list `effective` (the Power group's symbols) whose current
/// name is `except`: not empty, not the name of another power symbol, not the name of another built-in symbol.
pub fn name_free(effective: &[SymbolDef], name: &str, except: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A power symbol needs a name.".into());
    }
    if name == except {
        return Ok(());
    }
    if effective.iter().any(|d| d.name == name) || SYMBOL_NAMES.contains(&name) {
        return Err(format!("'{name}' is already a symbol name."));
    }
    if DIRECTIVE_NAMES.contains(&name) {
        return Err(format!("'{name}' is the name of a directive."));
    }
    Ok(())
}

/// The outcome of a name typed in place (a double click on a row): the name to take, or the reason it is refused.
/// `Ok(None)` when the name is unchanged.
pub fn rename_commit(effective: &[SymbolDef], from: &str, typed: &str) -> Result<Option<String>, String> {
    let new = typed.trim();
    name_free(effective, new, from)?;
    Ok((new != from).then(|| new.to_string()))
}

/// How an in-place name field ends: Enter or leaving the field commits it, Escape cancels it, else it stays open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameEnd {
    Commit,
    Cancel,
    Keep,
}

/// The end of an in-place name field this frame. Escape wins over the field losing focus (it cancels).
pub fn rename_end(enter: bool, escape: bool, lost_focus: bool) -> RenameEnd {
    if escape {
        RenameEnd::Cancel
    } else if enter || lost_focus {
        RenameEnd::Commit
    } else {
        RenameEnd::Keep
    }
}

/// The outline width of a power symbol in U, when every shape that sets one sets the same (None: "Default", or the
/// shapes differ).
pub fn line_width(def: &SymbolDef) -> Option<f32> {
    let mut widths = def.graphics.iter().filter_map(|g| style_of(g).map(|s| s.width));
    let first = widths.next()??;
    widths.all(|w| w == Some(first)).then_some(first)
}

/// Sets the outline width of every shape of a power symbol (None: back to the width of each shape's stroke kind).
pub fn set_line_width(def: &mut SymbolDef, width: Option<f32>) {
    for g in def.graphics.iter_mut() {
        if let Some(st) = style_of_mut(g) {
            st.width = width;
        }
    }
}

/// The index of the net name text (`{value}`) of a power symbol, if it has one.
fn value_text(def: &SymbolDef) -> Option<usize> {
    def.graphics
        .iter()
        .position(|g| matches!(g, SymGraphic::Text { text, .. } if text.contains("{value}")))
}

/// The colour of the net name of a power symbol (its `{value}` text's own colour), None for the default.
pub fn name_colour(def: &SymbolDef) -> Option<[u8; 4]> {
    let i = value_text(def)?;
    match &def.graphics[i] {
        SymGraphic::Text { style: Some(st), .. } => st.color,
        _ => None,
    }
}

/// Sets the colour of the net name of a power symbol. A name with no style of its own takes the anchor it is drawn at
/// now, so the colour alone does not move it.
pub fn set_name_colour(def: &mut SymbolDef, colour: Option<[u8; 4]>) {
    let Some(i) = value_text(def) else { return };
    if let SymGraphic::Text { style, align, .. } = &mut def.graphics[i] {
        if style.is_none() && colour.is_none() {
            return;
        }
        let (h, v) = crate::model::text_anchor(*align, style.as_ref());
        let st = style.get_or_insert_with(|| crate::model::TextStyle {
            align: h,
            valign: v,
            ..Default::default()
        });
        st.color = colour;
    }
}

fn style_of(g: &SymGraphic) -> Option<&SymStyle> {
    g.style()
}

fn style_of_mut(g: &mut SymGraphic) -> Option<&mut SymStyle> {
    g.style_mut()
}

/// The first of `base`, `base 2`, `base 3`... that no symbol of `effective` has.
pub fn unique_name(effective: &[SymbolDef], base: &str) -> String {
    let free = |n: &str| name_free(effective, n, "").is_ok();
    if free(base) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base} {k}")).find(|n| free(n)).unwrap_or_default()
}

/// Puts a power symbol in the shape the editor and the sheet expect:
/// - its net name is one `{value}` text: a ground or power symbol with none gets the automatic one
///   (`part_text::default_name_text`), and only the first of several is kept;
/// - with `to_origin`, a single pin's connection point is brought to the origin (the whole drawing moves with it),
///   since the sheet places a power port by that point.
pub fn normalize(def: &mut SymbolDef, to_origin: bool) {
    if def.power.is_none() {
        return;
    }
    let is_name = |g: &SymGraphic| matches!(g, SymGraphic::Text { text, .. } if text.contains("{value}"));
    let mut seen = false;
    def.graphics.retain(|g| {
        if !is_name(g) {
            return true;
        }
        let keep = !seen;
        seen = true;
        keep
    });
    if !seen {
        if let Some(t) = crate::sheet_geom::part_text::default_name_text(def) {
            def.graphics.push(t);
        }
    }
    if to_origin {
        bring_pin_to_origin(def);
    }
}

/// A single pin's connection point brought to the origin: the whole drawing and the box move with it. A symbol with
/// other than one pin is left as it is.
pub fn bring_pin_to_origin(def: &mut SymbolDef) {
    if def.pins.len() != 1 {
        return;
    }
    let o = def.pins[0].pos;
    if o != [0.0, 0.0] {
        let back = [-o[0], -o[1]];
        def.pins[0].pos = [0.0, 0.0];
        def.graphics.iter_mut().for_each(|g| crate::model::shift_graphic(g, back));
        for c in def.bbox.iter_mut() {
            c[0] += back[0];
            c[1] += back[1];
        }
    }
}

/// A new power symbol: one pin at the origin (its connection point) and a short line above it, the net name "NET".
pub fn new_symbol(effective: &[SymbolDef]) -> SymbolDef {
    let mut def = SymbolDef {
        name: unique_name(effective, "New Power Port"),
        description: String::new(),
        prefix: String::new(),
        default_value: "NET".into(),
        power: Some(PowerStyle::Power),
        parts: 1,
        bbox: [[-10.0, -12.0], [10.0, 0.0]],
        pins: vec![PinDef {
            number: "1".into(),
            name: String::new(),
            ptype: PinType::Power,
            pos: [0.0, 0.0],
            len: 10.0,
            dir: 3,
            show_number: false,
            show_name: false,
            part: 0,
        }],
        graphics: vec![SymGraphic::Line {
            a: [-10.0, -10.0],
            b: [10.0, -10.0],
            stroke: SymStroke::Line,
            style: SymStyle::default(),
        }],
        part_offsets: vec![],
        alt0_name: String::new(),
        alternates: vec![],
        line_color: None,
        show_name_off: false,
        icon: Default::default(),
    };
    normalize(&mut def, false);
    def
}

/// A copy of `src` under a new name (`<name> copy`).
pub fn duplicate(effective: &[SymbolDef], src: &SymbolDef) -> SymbolDef {
    SymbolDef {
        name: unique_name(effective, &format!("{} copy", src.name)),
        ..src.clone()
    }
}

/// Whether two power symbols draw the same: everything but the box, which the canvas works out again after each
/// edit (a click on a built-in must not make it "edited").
pub fn same_drawing(a: &SymbolDef, b: &SymbolDef) -> bool {
    SymbolDef { bbox: b.bbox, ..a.clone() } == *b
}

/// Writes the working copy of the symbol called `origin` into the draft list of user symbols. It replaces the draft's
/// entry of that name (a rename moves the entry), or is added. A built-in drawn exactly as built in keeps no entry,
/// so a reset or an undo back to the built-in drawing removes the override. Returns the name the entry has now.
pub fn sync(draft: &mut Vec<SymbolDef>, origin: &str, work: &SymbolDef) -> String {
    sync_with(draft, origin, work, builtin_symbol(&work.name))
}

/// `sync` for a directive: its built-in drawing is `builtin_def`, and the working copy never changes its name.
pub fn sync_directive(draft: &mut Vec<SymbolDef>, origin: &str, work: &SymbolDef) -> String {
    sync_with(draft, origin, work, builtin_def(&work.name))
}

/// Writes `work` into `draft` as `sync` does, with `builtin` the built-in drawing of the name (None: no built-in).
fn sync_with(draft: &mut Vec<SymbolDef>, origin: &str, work: &SymbolDef, builtin: Option<SymbolDef>) -> String {
    let at = draft.iter().position(|d| d.name == origin);
    let plain_builtin = builtin.is_some_and(|b| same_drawing(&b, work));
    match (plain_builtin, at) {
        (true, Some(i)) => {
            draft.remove(i);
        }
        (true, None) => {}
        (false, Some(i)) => draft[i] = work.clone(),
        (false, None) => draft.push(work.clone()),
    }
    work.name.clone()
}

/// The names whose power symbol differs between `before` and `after` (added, removed or changed).
pub fn changed_names(before: &[SymbolDef], after: &[SymbolDef]) -> Vec<String> {
    let mut names: Vec<String> = before.iter().chain(after.iter()).map(|d| d.name.clone()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter(|n| before.iter().find(|d| d.name == *n) != after.iter().find(|d| d.name == *n))
        .collect()
}

/// Gives the sheets of the workspace the power symbols of `effective` that they copied: each sheet copy whose name is
/// in `names` and that differs takes the symbol of that name. A removed user symbol with no built-in keeps its copy.
/// Returns the ids of the documents that changed.
pub fn refresh_sheets(ws: &mut Workspace, effective: &[SymbolDef], names: &[String]) -> Vec<u64> {
    let mut changed = vec![];
    for doc in ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()) {
        let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
        let mut touched = false;
        for n in names {
            let (Some(copy), Some(new)) = (sheet.symbols.get_mut(n), effective.iter().find(|d| d.name == *n)) else {
                continue;
            };
            if *copy != *new {
                *copy = new.clone();
                touched = true;
            }
        }
        if touched {
            changed.push(doc.id);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Project, Sheet};
    use crate::sheet_geom::obj_directive::builtin_def;

    /// A fresh empty folder under the system temp dir, unique per test.
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pcbcraft-powerports-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn user(name: &str) -> SymbolDef {
        SymbolDef {
            name: name.into(),
            ..new_symbol(&[])
        }
    }

    /// The standard drawings are the user's edited ones (PowerPorts.json format 3, copied into the fixtures): each
    /// entry of that file draws exactly as the built-in of its name, so it shows "built-in" and a sync keeps no entry.
    #[test]
    fn the_builtins_are_the_drawings_of_the_user_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let text = std::fs::read_to_string(dir.join("power_ports_user_v3.json")).unwrap();
        let tmp = temp_dir("userfile");
        std::fs::write(tmp.join(FILE_NAME), &text).unwrap();
        let root: serde_json::Value = serde_json::from_str(&text).unwrap();
        let file: Vec<SymbolDef> = serde_json::from_value(root["symbols"].clone()).unwrap();
        let names: Vec<&str> = file.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Arrow Port", "Wave Port", "Earth Port", "Ground Port", "Circle Port", "Signal Ground"]);
        for d in &file {
            let b = builtin_symbol(&d.name).unwrap();
            assert!(same_drawing(d, &b), "{}: {d:?}\nvs {b:?}", d.name);
            assert_eq!(d.bbox, b.bbox, "{}: the box too", d.name);
            let mut draft = file.clone();
            sync(&mut draft, &d.name, d);
            assert!(!draft.iter().any(|x| x.name == d.name), "{}: no entry kept", d.name);
        }
        let dirs: Vec<SymbolDef> = serde_json::from_value(root["directives"].clone()).unwrap();
        assert_eq!(dirs.len(), 2);
        for d in &dirs {
            let b = builtin_def(&d.name).unwrap();
            assert!(same_drawing(d, &b), "{}: {d:?}\nvs {b:?}", d.name);
        }
        // Read as a file: the entries equal to the built-ins are no overrides, every row shows "built-in".
        let (stored, msgs) = load(&tmp);
        assert!(msgs.is_empty(), "{msgs:?}");
        assert!(stored.symbols.is_empty() && stored.directives.is_empty(), "{stored:?}");
        for d in &file {
            assert_eq!(kind_of(&d.name, &stored.symbols), Kind::Builtin, "{}", d.name);
        }
        for d in &dirs {
            assert_eq!(directive_kind(&d.name, &stored.directives), Kind::Builtin, "{}", d.name);
        }
        // One shape changed: that entry is kept as an edit.
        let mut edited = file[0].clone();
        edited.graphics.pop();
        std::fs::write(
            tmp.join(FILE_NAME),
            serde_json::json!({"format": 3, "symbols": [edited], "hidden": [], "directives": []}).to_string(),
        )
        .unwrap();
        let (stored, _) = load(&tmp);
        assert_eq!(kind_of("Arrow Port", &stored.symbols), Kind::Edited);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn builtin_power_ports_are_the_power_symbols_of_the_group() {
        let names = builtin_names();
        assert!(names.starts_with(&["Ground Port", "Power Port"]));
        assert!(names.contains(&"Earth Port"));
        assert!(!names.contains(&"Sheet Port"));
        assert_eq!(power_symbols(&[]).iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), names);
    }

    #[test]
    fn a_user_symbol_with_a_builtin_name_overrides_it_and_new_ones_follow() {
        let mut edited = builtin_symbol("Ground Port").unwrap();
        edited.description = "mine".into();
        let user_list = vec![edited.clone(), user("VBUS")];
        let all = power_symbols(&user_list);
        // the built-in slot shows the override, in the built-in order; the new one comes last
        assert_eq!(all[0], edited);
        assert_eq!(all.last().unwrap().name, "VBUS");
        assert_eq!(all.len(), builtin_names().len() + 1);
        assert_eq!(resolve("Ground Port", &user_list).unwrap().description, "mine");
        assert_eq!(
            resolve("Ground Port", &[]).unwrap().description,
            builtin_symbol("Ground Port").unwrap().description
        );
        assert_eq!(kind_of("Ground Port", &user_list), Kind::Edited);
        assert_eq!(kind_of("Power Port", &user_list), Kind::Builtin);
        assert_eq!(kind_of("VBUS", &user_list), Kind::User);
    }

    #[test]
    fn save_and_load_round_trip_in_a_temp_dir() {
        let dir = temp_dir("roundtrip");
        let mut edited = builtin_symbol("Arrow Port").unwrap();
        edited.graphics.push(SymGraphic::Circle {
            c: [0.0, -5.0],
            r: 3.0,
            filled: false,
            style: SymStyle::default(),
        });
        let stored = Stored {
            symbols: vec![edited.clone(), user("VBUS")],
            hidden: vec!["Power Port".into(), "Earth Port".into()],
            directives: vec![],
        };
        save(&dir, &stored).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("\"format\": 3"));
        assert!(text.contains("\"hidden\""));
        let (back, msgs) = load(&dir);
        assert!(msgs.is_empty(), "{msgs:?}");
        assert_eq!(back, stored);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_loads_nothing_and_bad_entries_are_reported() {
        let dir = temp_dir("bad");
        assert_eq!(load(&dir), (Stored::default(), vec![]));
        let good = serde_json::to_value(user("OK_ONE")).unwrap();
        let mut not_power = serde_json::to_value(user("NOT_POWER")).unwrap();
        not_power["power"] = serde_json::Value::Null;
        let text = serde_json::json!({ "format": 1, "symbols": [good, not_power, { "bogus": true }, serde_json::to_value(user("OK_ONE")).unwrap()] });
        std::fs::write(dir.join(FILE_NAME), text.to_string()).unwrap();
        let (list, msgs) = load(&dir);
        assert_eq!(list.symbols.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["OK_ONE"]);
        assert_eq!(msgs.len(), 3, "{msgs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_keeps_an_edit_renames_it_and_drops_a_plain_builtin() {
        let mut draft: Vec<SymbolDef> = vec![];
        let mut work = builtin_symbol("Ground Port").unwrap();
        // the built-in drawn as built in: no entry
        assert_eq!(sync(&mut draft, "Ground Port", &work), "Ground Port");
        assert!(draft.is_empty());
        // an edit makes an override
        work.description = "edited".into();
        sync(&mut draft, "Ground Port", &work);
        assert_eq!(draft, vec![work.clone()]);
        // a rename moves the entry
        work.name = "PGND".into();
        assert_eq!(sync(&mut draft, "Ground Port", &work), "PGND");
        assert_eq!(draft.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["PGND"]);
        // undo back to the built-in drawing and name removes the override
        work = builtin_symbol("Ground Port").unwrap();
        sync(&mut draft, "PGND", &work);
        assert!(draft.is_empty());
    }

    #[test]
    fn reset_to_built_in_removes_the_override() {
        let mut draft = vec![];
        let mut work = builtin_symbol("Earth Port").unwrap();
        work.default_value = "EARTH".into();
        sync(&mut draft, "Earth Port", &work);
        assert_eq!(kind_of("Earth Port", &draft), Kind::Edited);
        // Reset: the working copy becomes the built-in drawing, then sync
        let reset = builtin_symbol("Earth Port").unwrap();
        sync(&mut draft, "Earth Port", &reset);
        assert!(draft.is_empty());
        assert_eq!(kind_of("Earth Port", &draft), Kind::Builtin);
    }

    #[test]
    fn names_must_be_free_and_new_symbols_get_unique_names() {
        let list = power_symbols(&[user("VBUS")]);
        assert!(name_free(&list, "  ", "VBUS").is_err());
        assert!(name_free(&list, "VBUS", "VBUS").is_ok(), "keeping its own name");
        assert!(name_free(&list, "VBUS", "OTHER").is_err());
        assert!(name_free(&list, "Resistor", "X").is_err(), "a built-in symbol name");
        assert!(name_free(&list, "Ground Port", "X").is_err());
        assert_eq!(new_symbol(&[]).name, "New Power Port");
        assert_eq!(unique_name(&[user("New Power Port")], "New Power Port"), "New Power Port 2");
        let dup = duplicate(&[user("VBUS")], &user("VBUS"));
        assert_eq!(dup.name, "VBUS copy");
    }

    fn name_texts(d: &SymbolDef) -> Vec<[f32; 2]> {
        d.graphics
            .iter()
            .filter_map(|g| match g {
                SymGraphic::Text { pos, text, .. } if text.contains("{value}") => Some(*pos),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_listed_builtin_has_one_net_name_text_and_the_sheet_draws_the_name_there() {
        for name in builtin_names() {
            let d = builtin_symbol(name).unwrap();
            let t = name_texts(&d);
            assert_eq!(t.len(), 1, "{name}");
            let spots = crate::sheet_geom::part_text::power_name_spots(&d, [100.0, 100.0], 0);
            assert_eq!(spots.len(), 1, "{name}");
            assert_eq!(spots[0].at, [100.0 + t[0][0], 100.0 + t[0][1]], "{name}");
        }
    }

    #[test]
    fn a_moved_name_text_moves_the_name_on_the_sheet_and_turns_with_the_port() {
        let mut d = builtin_symbol("Ground Port").unwrap();
        for g in d.graphics.iter_mut() {
            if let SymGraphic::Text { pos, text, .. } = g {
                if text.contains("{value}") {
                    *pos = [14.0, 12.0];
                }
            }
        }
        let s0 = crate::sheet_geom::part_text::power_name_spots(&d, [0.0, 0.0], 0);
        assert_eq!(s0[0].at, [14.0, 12.0]);
        // A quarter turn takes the point round with the port; the name stays horizontal, anchored on the side that
        // faces the port.
        let s1 = crate::sheet_geom::part_text::power_name_spots(&d, [0.0, 0.0], 1);
        assert_eq!(s1[0].rot, 0);
        assert!((s1[0].at[0].powi(2) + s1[0].at[1].powi(2) - (14.0f32.powi(2) + 12.0f32.powi(2))).abs() < 1e-3);
    }

    #[test]
    fn normalize_keeps_one_name_and_brings_the_pin_to_the_origin() {
        let mut d = builtin_symbol("Ground Port").unwrap();
        let extra = d.graphics.iter().find(|g| matches!(g, SymGraphic::Text { .. })).unwrap().clone();
        d.graphics.push(extra);
        d.pins[0].pos = [10.0, -10.0];
        let line0 = d.graphics[0].clone();
        normalize(&mut d, true);
        assert_eq!(name_texts(&d).len(), 1);
        assert_eq!(d.pins[0].pos, [0.0, 0.0]);
        let mut want = line0;
        crate::model::shift_graphic(&mut want, [-10.0, 10.0]);
        assert_eq!(d.graphics[0], want);
        // A symbol with no name text gets the automatic one.
        let mut bare = builtin_symbol("Ground Port").unwrap();
        bare.graphics.retain(|g| !matches!(g, SymGraphic::Text { .. }));
        // The box of the bars alone (the built-in box takes the name in).
        bare.bbox = [[-10.0, 0.0], [10.0, 17.0]];
        normalize(&mut bare, false);
        assert_eq!(name_texts(&bare), vec![[0.0, 18.0]]);
    }

    #[test]
    fn new_symbol_is_one_pin_at_the_origin_with_a_line() {
        let d = new_symbol(&[]);
        assert_eq!(d.pins.len(), 1);
        assert_eq!(d.pins[0].pos, [0.0, 0.0]);
        // The line and the one net name text, above the line.
        assert_eq!(d.graphics.len(), 2);
        let names: Vec<[f32; 2]> = d
            .graphics
            .iter()
            .filter_map(|g| match g {
                SymGraphic::Text { pos, text, .. } if text == "{value}" => Some(*pos),
                _ => None,
            })
            .collect();
        assert_eq!(names.len(), 1);
        assert!(names[0][1] < -10.0, "{names:?}");
        assert_eq!(d.power, Some(PowerStyle::Power));
    }

    #[test]
    fn changed_names_and_sheet_refresh_follow_the_edit() {
        let before = power_symbols(&[]);
        let mut edited = builtin_symbol("Power Port").unwrap();
        edited.default_value = "+5V".into();
        let draft = vec![edited.clone()];
        let after = power_symbols(&draft);
        assert_eq!(changed_names(&before, &after), vec!["Power Port".to_string()]);

        // a sheet with a copy of the built-in gets the edited drawing; another sheet without one is left alone
        let mut sheet = Sheet::default();
        sheet.symbols.insert("Power Port".into(), builtin_symbol("Power Port").unwrap());
        let mut other = Sheet::default();
        other.symbols.insert("Resistor".into(), builtin_symbol("Resistor").unwrap());
        let mut ws = Workspace {
            name: "t".into(),
            projects: vec![],
            next_id: 10,
            format: 2,
        };
        let mut p = Project::new("p".into());
        p.docs = vec![
            Document {
                id: 7,
                name: "a.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(sheet)),
            },
            Document {
                id: 8,
                name: "b.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(other)),
            },
        ];
        ws.projects.push(p);
        let touched = refresh_sheets(&mut ws, &after, &changed_names(&before, &after));
        assert_eq!(touched, vec![7]);
        let DocKind::Sheet(s) = &ws.projects[0].docs[0].kind else { panic!() };
        assert_eq!(s.symbols["Power Port"], edited);
    }

    #[test]
    fn non_standard_builtins_stay_defined_but_are_not_listed() {
        for n in NOT_LISTED {
            assert!(!builtin_names().contains(&n), "{n} is listed");
            assert!(!power_symbols(&[]).iter().any(|d| d.name == n), "{n} is in the group");
            // the definition is still there for the sheets that use it
            assert!(builtin_symbol(n).is_some(), "{n} lost its definition");
            assert!(crate::model::SYMBOL_NAMES.contains(&n));
        }
        assert_eq!(builtin_names().len(), 8, "the standard power ports");
        // a user symbol cannot take such a name either
        let (list, msgs) = {
            let dir = temp_dir("notlisted");
            save(
                &dir,
                &Stored {
                    symbols: vec![user("Power Port +5")],
                    hidden: vec![],
                    directives: vec![],
                },
            )
            .unwrap();
            let r = load(&dir);
            let _ = std::fs::remove_dir_all(&dir);
            r
        };
        assert!(list.symbols.is_empty());
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn hidden_builtins_leave_the_list_but_not_an_edited_one() {
        let hidden = vec!["Earth Port".to_string(), "Ground Port".to_string()];
        let mut edited = builtin_symbol("Ground Port").unwrap();
        edited.default_value = "PGND".into();
        let shown_list = shown(&[edited.clone()], &hidden);
        let names: Vec<&str> = shown_list.iter().map(|d| d.name.as_str()).collect();
        assert!(!names.contains(&"Earth Port"), "a plain built-in is hidden");
        assert!(names.contains(&"Ground Port"), "an edited built-in stays listed");
        assert_eq!(shown_list.iter().find(|d| d.name == "Ground Port").unwrap().default_value, "PGND");
        assert_eq!(shown(&[], &[]).len(), builtin_names().len());
    }

    #[test]
    fn delete_row_hides_a_plain_builtin_resets_an_edited_one_and_removes_a_user_symbol() {
        let mut draft: Vec<SymbolDef> = vec![user("VBUS")];
        let mut hidden: Vec<String> = vec![];
        // a plain built-in: hidden, nothing in the draft
        delete_row(&mut draft, &mut hidden, "Earth Port");
        assert_eq!(hidden, vec!["Earth Port".to_string()]);
        assert_eq!(draft.len(), 1);
        // hiding twice keeps one entry
        delete_row(&mut draft, &mut hidden, "Earth Port");
        assert_eq!(hidden.len(), 1);
        // an edited built-in: reset (its override removed), not hidden
        let mut edited = builtin_symbol("Ground Port").unwrap();
        edited.default_value = "PGND".into();
        draft.push(edited);
        delete_row(&mut draft, &mut hidden, "Ground Port");
        assert!(!draft.iter().any(|d| d.name == "Ground Port"));
        assert!(!hidden.iter().any(|h| h == "Ground Port"));
        assert_eq!(kind_of("Ground Port", &draft), Kind::Builtin);
        // a user symbol: deleted
        delete_row(&mut draft, &mut hidden, "VBUS");
        assert!(draft.is_empty());
        assert_eq!(hidden, vec!["Earth Port".to_string()]);
    }

    #[test]
    fn restore_defaults_lists_every_builtin_again() {
        let mut hidden = vec!["Earth Port".to_string(), "Bar Port".to_string()];
        restore_defaults(&mut hidden);
        assert!(hidden.is_empty());
        assert_eq!(shown(&[], &hidden).len(), builtin_names().len());
    }

    #[test]
    fn a_double_click_rename_commits_checks_and_cancels() {
        let list = power_symbols(&[user("VBUS")]);
        assert_eq!(rename_commit(&list, "VBUS", "VBUS2"), Ok(Some("VBUS2".to_string())));
        assert_eq!(rename_commit(&list, "VBUS", "  VBUS  "), Ok(None), "unchanged name");
        assert!(rename_commit(&list, "VBUS", "").is_err(), "a blank name");
        assert!(rename_commit(&list, "VBUS", "Earth Port").is_err(), "a built-in name");
        assert!(rename_commit(&list, "VBUS", "Power Port +5").is_err(), "a non-listed built-in name");
        assert_eq!(rename_end(true, false, false), RenameEnd::Commit);
        assert_eq!(rename_end(false, false, true), RenameEnd::Commit, "leaving the field commits");
        assert_eq!(rename_end(false, true, false), RenameEnd::Cancel);
        assert_eq!(rename_end(true, true, true), RenameEnd::Cancel, "Escape cancels even on the same frame");
        assert_eq!(rename_end(false, false, false), RenameEnd::Keep);
    }

    /// A user power symbol with the look options set: a line width and colour, the name off and a name colour.
    fn styled_symbol() -> SymbolDef {
        let mut d = user("VBUS");
        set_line_width(&mut d, Some(0.4));
        d.line_color = Some([0x10, 0x90, 0x30, 0xff]);
        d.show_name_off = true;
        set_name_colour(&mut d, Some([0x20, 0x40, 0xe0, 0xff]));
        d
    }

    fn edited_directive(name: &str) -> SymbolDef {
        let mut d = builtin_def(name).unwrap();
        d.graphics.push(SymGraphic::Line {
            a: [-6.0, 0.0],
            b: [6.0, 0.0],
            stroke: SymStroke::Line,
            style: SymStyle::default(),
        });
        d
    }

    #[test]
    fn the_look_options_round_trip_through_powerports_json() {
        let dir = temp_dir("look-round-trip");
        let stored = Stored {
            symbols: vec![styled_symbol()],
            hidden: vec!["Earth Port".into()],
            directives: vec![],
        };
        save(&dir, &stored).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("show_name_off") && text.contains("line_color"), "the options are written: {text}");
        let (back, msgs) = load(&dir);
        assert!(msgs.is_empty(), "{msgs:?}");
        assert_eq!(back, stored);
        let d = &back.symbols[0];
        assert_eq!(line_width(d), Some(0.4));
        assert_eq!(d.line_color, Some([0x10, 0x90, 0x30, 0xff]));
        assert!(d.show_name_off);
        assert_eq!(name_colour(d), Some([0x20, 0x40, 0xe0, 0xff]));
    }

    #[test]
    fn a_plain_symbol_writes_no_look_options_and_an_old_file_loads_with_none() {
        let dir = temp_dir("look-old-file");
        save(
            &dir,
            &Stored {
                symbols: vec![user("VBUS")],
                hidden: vec![],
                directives: vec![],
            },
        )
        .unwrap();
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(!text.contains("show_name_off") && !text.contains("line_color"), "{text}");
        // A file written before the options existed: no such keys at all.
        std::fs::write(dir.join(FILE_NAME), r#"{"format":1,"symbols":[{"name":"OLD","description":"","prefix":"","default_value":"NET","power":"Port","parts":1,"bbox":[[-10,-12],[10,0]],"pins":[{"number":"1","name":"","ptype":"Power","pos":[0,0],"len":10,"dir":3,"show_number":false,"show_name":false,"part":0}],"graphics":[]}]}"#).unwrap();
        let (old, msgs) = load(&dir);
        assert!(msgs.is_empty(), "{msgs:?}");
        let d = &old.symbols[0];
        assert_eq!((d.line_color, d.show_name_off), (None, false));
        assert_eq!(line_width(d), None);
        assert_eq!(name_colour(d), None);
    }

    #[test]
    fn line_width_is_the_common_width_of_the_shapes_and_default_clears_it() {
        let mut d = user("VBUS");
        d.graphics.push(SymGraphic::Circle {
            c: [0.0, -5.0],
            r: 2.0,
            filled: false,
            style: SymStyle::default(),
        });
        assert_eq!(line_width(&d), None, "no shape sets one");
        set_line_width(&mut d, Some(0.3));
        assert!(d
            .graphics
            .iter()
            .filter(|g| style_of(g).is_some())
            .all(|g| style_of(g).unwrap().width == Some(0.3)));
        assert_eq!(line_width(&d), Some(0.3));
        // Shapes that differ: no common width is shown.
        let circle = d.graphics.iter_mut().find(|g| matches!(g, SymGraphic::Circle { .. })).unwrap();
        if let SymGraphic::Circle { style, .. } = circle {
            style.width = Some(0.6);
        }
        assert_eq!(line_width(&d), None);
        set_line_width(&mut d, None);
        assert!(d.graphics.iter().all(|g| style_of(g).is_none_or(|s| s.width.is_none())));
    }

    #[test]
    fn name_colour_is_the_colour_of_the_net_name_text_and_keeps_its_place() {
        let mut d = user("VBUS");
        let anchor_before = d.graphics.iter().find_map(|g| match g {
            SymGraphic::Text { pos, align, .. } => Some((*pos, *align)),
            _ => None,
        });
        assert_eq!(name_colour(&d), None, "the name has no colour of its own");
        set_name_colour(&mut d, Some([1, 2, 3, 255]));
        assert_eq!(name_colour(&d), Some([1, 2, 3, 255]));
        set_name_colour(&mut d, None);
        assert_eq!(name_colour(&d), None);
        // The name stays where it was: the style it gets carries the anchor it was drawn at.
        let texts = d.graphics.iter().filter(|g| matches!(g, SymGraphic::Text { .. })).count();
        assert_eq!(texts, 1, "still one net name");
        assert_eq!(
            anchor_before.map(|a| a.0),
            d.graphics.iter().find_map(|g| match g {
                SymGraphic::Text { pos, .. } => Some(*pos),
                _ => None,
            })
        );
    }

    #[test]
    fn the_three_directives_are_listed_built_in_until_edited() {
        assert_eq!(DIRECTIVE_NAMES, [PARAM_SET, NO_ERC, DIFF_PAIR]);
        let names: Vec<String> = directive_list(&[]).into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Parameter Set", "Generic No ERC", "Differential Pair"]);
        assert_eq!(directive_kind(NO_ERC, &[]), Kind::Builtin);
        let edited = edited_directive(NO_ERC);
        assert_eq!(directive_kind(NO_ERC, std::slice::from_ref(&edited)), Kind::Edited);
        assert_eq!(directive_in(NO_ERC, std::slice::from_ref(&edited)), edited, "the edit is what the sheets draw");
        assert_eq!(
            directive_in(PARAM_SET, std::slice::from_ref(&edited)),
            builtin_def(PARAM_SET).unwrap(),
            "the others stay built in"
        );
    }

    #[test]
    fn an_edited_directive_round_trips_through_powerports_json_and_resets_to_built_in() {
        let dir = temp_dir("directives");
        let edited = edited_directive(DIFF_PAIR);
        let stored = Stored {
            symbols: vec![user("VBUS")],
            hidden: vec![],
            directives: vec![edited.clone()],
        };
        save(&dir, &stored).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("\"directives\""), "a directives list is written");
        let (back, msgs) = load(&dir);
        assert!(msgs.is_empty(), "{msgs:?}");
        assert_eq!(back, stored);
        assert_eq!(directive_in(DIFF_PAIR, &back.directives), edited);
        // A file without the list (written before the directives were editable) edits none.
        std::fs::write(dir.join(FILE_NAME), r#"{"format": 1, "symbols": [], "hidden": []}"#).unwrap();
        let (old, msgs) = load(&dir);
        assert!(msgs.is_empty() && old.directives.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directive_entry_must_name_a_directive_and_is_checked() {
        let dir = temp_dir("directive-bad");
        let mut edited = builtin_def(NO_ERC).unwrap();
        edited.graphics.pop();
        let good = serde_json::to_value(&edited).unwrap();
        let mut other = serde_json::to_value(builtin_def(NO_ERC).unwrap()).unwrap();
        other["name"] = serde_json::json!("Resistor");
        let text = serde_json::json!({ "format": 1, "symbols": [], "hidden": [], "directives": [good.clone(), other, good] });
        std::fs::write(dir.join(FILE_NAME), text.to_string()).unwrap();
        let (list, msgs) = load(&dir);
        assert_eq!(list.directives.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), [NO_ERC]);
        assert_eq!(msgs.len(), 2, "{msgs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The class name and the "DP" tag of format 2, at their built-in places, are taken out of edited directives read
    /// from a format-2 file; a text the user drew stays. Format 1 gets no texts; format 3 is taken as it is.
    #[test]
    fn format_2_auto_texts_are_stripped_and_user_texts_kept() {
        let dir = temp_dir("directive-v2");
        let auto_class = SymGraphic::Text {
            pos: [4.5 + 1.5, -11.25],
            text: "{value}".into(),
            size: 8.0,
            align: crate::model::TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let auto_dp = SymGraphic::Text {
            pos: [5.0 + 1.5, -12.5],
            text: "DP".into(),
            size: 8.0,
            align: crate::model::TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let user = SymGraphic::Text {
            pos: [0.0, -20.0],
            text: "Mine".into(),
            size: 6.0,
            align: crate::model::TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        };
        let circle = SymGraphic::Circle {
            c: [0.0, -11.25],
            r: 4.0,
            filled: false,
            style: SymStyle::default(),
        };
        let mut info = crate::sheet_geom::obj_directive::blank(PARAM_SET);
        info.graphics = vec![circle.clone(), auto_class.clone()];
        info.default_value = "Class".into();
        let mut dp = crate::sheet_geom::obj_directive::blank(DIFF_PAIR);
        dp.graphics = vec![auto_dp.clone(), user.clone()];
        let entries = [serde_json::to_value(&info).unwrap(), serde_json::to_value(&dp).unwrap()];
        std::fs::write(
            dir.join(FILE_NAME),
            serde_json::json!({ "format": 2, "symbols": [], "directives": entries }).to_string(),
        )
        .unwrap();
        let (back, msgs) = load(&dir);
        assert!(msgs.is_empty(), "{msgs:?}");
        assert_eq!(back.directives[0].graphics, vec![circle.clone()], "the class name goes");
        assert!(back.directives[0].default_value.is_empty(), "the class sample goes");
        assert_eq!(back.directives[1].graphics, vec![user.clone()], "the tag goes, the user's text stays");
        // Written back, the file is format 3 and reads the same.
        save(&dir, &back).unwrap();
        assert!(std::fs::read_to_string(dir.join(FILE_NAME)).unwrap().contains("\"format\": 3"));
        assert_eq!(load(&dir).0, back);
        // Format 1: nothing is added.
        let bare = crate::sheet_geom::obj_directive::blank(DIFF_PAIR);
        std::fs::write(
            dir.join(FILE_NAME),
            serde_json::json!({ "format": 1, "symbols": [], "directives": [serde_json::to_value(&bare).unwrap()] }).to_string(),
        )
        .unwrap();
        assert!(load(&dir).0.directives[0].graphics.is_empty());
        // Format 3: a text like the old tag, drawn by the user, stays.
        let mut kept = bare.clone();
        kept.graphics.push(auto_dp.clone());
        std::fs::write(
            dir.join(FILE_NAME),
            serde_json::json!({ "format": 3, "symbols": [], "directives": [serde_json::to_value(&kept).unwrap()] }).to_string(),
        )
        .unwrap();
        assert_eq!(load(&dir).0.directives[0].graphics, vec![auto_dp]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_power_symbol_cannot_take_a_directive_name() {
        let list = power_symbols(&[]);
        assert!(name_free(&list, PARAM_SET, "X").is_err());
        assert!(name_free(&list, "Generic No ERC", "X").is_err());
        let dir = temp_dir("directive-name");
        save(
            &dir,
            &Stored {
                symbols: vec![user(DIFF_PAIR)],
                hidden: vec![],
                directives: vec![],
            },
        )
        .unwrap();
        let (back, msgs) = load(&dir);
        assert!(back.symbols.is_empty());
        assert_eq!(msgs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_directive_keeps_an_edit_and_drops_a_drawing_that_is_built_in_again() {
        let mut dirs: Vec<SymbolDef> = vec![];
        let mut work = builtin_def(DIFF_PAIR).unwrap();
        assert_eq!(sync_directive(&mut dirs, DIFF_PAIR, &work), DIFF_PAIR);
        assert!(dirs.is_empty(), "built in: no entry");
        work.graphics.pop();
        sync_directive(&mut dirs, DIFF_PAIR, &work);
        assert_eq!(dirs, vec![work.clone()]);
        // Reset: the working copy is the built-in drawing again, and the entry goes.
        let reset = builtin_def(DIFF_PAIR).unwrap();
        sync_directive(&mut dirs, DIFF_PAIR, &reset);
        assert!(dirs.is_empty());
        assert_eq!(directive_kind(DIFF_PAIR, &dirs), Kind::Builtin);
    }

    #[test]
    fn bringing_a_directive_pin_to_the_origin_moves_its_drawing() {
        let mut d = builtin_def(NO_ERC).unwrap();
        d.pins[0].pos = [5.0, 5.0];
        bring_pin_to_origin(&mut d);
        assert_eq!(d.pins[0].pos, [0.0, 0.0]);
        assert_eq!(
            d.graphics[0],
            SymGraphic::Line {
                a: [-8.0, -8.0],
                b: [-2.0, -2.0],
                stroke: SymStroke::Line,
                style: SymStyle::default()
            }
        );
    }

    #[test]
    fn the_sheets_draw_the_effective_directive_definition() {
        // Only the description differs, so the sheet tests that run beside this one see the same drawing.
        let mut edited = builtin_def(PARAM_SET).unwrap();
        edited.description = "edited".into();
        set_directives(std::slice::from_ref(&edited));
        assert_eq!(directive_def(PARAM_SET), edited, "a sheet asks for the edited one");
        assert_eq!(directive_def(NO_ERC), builtin_def(NO_ERC).unwrap(), "the others are built in");
        set_directives(&[]);
        assert_eq!(directive_def(PARAM_SET), builtin_def(PARAM_SET).unwrap(), "back to the built-in drawing");
    }
}
