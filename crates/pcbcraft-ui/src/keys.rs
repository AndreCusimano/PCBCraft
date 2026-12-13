//! Keyboard shortcuts: every command that can have a key, grouped by menu, with the
//! original's default keys. The person can change any of them in Preferences >
//! System > Shortcut Keys; menus show the key that is set.

use eframe::egui::{Key, KeyboardShortcut, Modifiers};

/// Where a command's shortcut works.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// Everywhere.
    Any,
    /// Only with a schematic open.
    Sch,
    /// Only with a PCB open.
    Pcb,
    /// With a schematic or a PCB open.
    Edit,
}

impl Scope {
    pub fn overlaps(self, o: Scope) -> bool {
        use Scope::*;
        !matches!((self, o), (Sch, Pcb) | (Pcb, Sch))
    }
    pub fn applies(self, kind: u8) -> bool {
        match self {
            Scope::Any => true,
            Scope::Sch => kind == 1,
            Scope::Pcb => kind == 2,
            Scope::Edit => kind == 1 || kind == 2,
        }
    }
    pub fn note(self) -> &'static str {
        match self {
            Scope::Any => "",
            Scope::Sch => "schematic",
            Scope::Pcb => "PCB",
            Scope::Edit => "schematic and PCB",
        }
    }
}

pub struct Cmd {
    pub id: &'static str,
    pub section: &'static str,
    /// Same text as the menu entry, so the menu can show the key.
    pub label: &'static str,
    pub default: &'static str,
    pub scope: Scope,
    /// Works even while typing in a text box (Save, Open, ...).
    pub global: bool,
}

const fn c(id: &'static str, section: &'static str, label: &'static str, default: &'static str, scope: Scope, global: bool) -> Cmd {
    Cmd {
        id,
        section,
        label,
        default,
        scope,
        global,
    }
}

use Scope::*;

pub const COMMANDS: &[Cmd] = &[
    // File
    c("file.new_sch", "File", "New Schematic", "", Any, false),
    c("file.new_pcb", "File", "New PCB", "", Any, false),
    c("file.new_project", "File", "New Project", "", Any, false),
    c("file.new_component", "File", "New Component...", "", Any, false),
    c("file.open", "File", "Open...", "Ctrl+O", Any, true),
    c("file.close", "File", "Close", "Ctrl+F4", Any, true),
    c("file.save", "File", "Save", "Ctrl+S", Any, true),
    c("file.save_as", "File", "Save As...", "", Any, true),
    c("file.save_copy", "File", "Save Copy As...", "", Any, true),
    c("file.run_script", "File", "Run Script...", "", Any, false),
    c("file.exit", "File", "Exit", "Alt+F4", Any, true),
    // Edit
    c("edit.undo", "Edit", "Undo", "Ctrl+Z", Any, false),
    c("edit.redo", "Edit", "Redo", "Ctrl+Y", Any, false),
    c("edit.redo_shift", "Edit", "Redo (Shift+Undo)", "Shift+Ctrl+Z", Any, false),
    c("edit.copy_text", "Edit", "Copy As Text", "", Edit, false),
    c("edit.find", "Edit", "Find Text...", "Ctrl+F", Edit, false),
    c("edit.replace", "Edit", "Replace Text...", "Ctrl+H", Edit, false),
    c("edit.find_next", "Edit", "Find Next", "F3", Edit, false),
    c("edit.find_prev", "Edit", "Find Previous", "Shift+F3", Edit, false),
    c("edit.deselect", "Edit", "DeSelect All", "", Edit, false),
    c("edit.delete", "Edit", "Delete", "Del", Edit, false),
    c("edit.duplicate", "Edit", "Duplicate", "Ctrl+R", Edit, false),
    // Space turns the selection while the pointer is over a canvas (the canvas reads the key, see `actions.rs`).
    c("edit.rotate", "Edit", "Rotate Selection", "Space", Edit, false),
    c("edit.increment", "Edit", "Increment Part Number", "", Sch, false),
    c("edit.find_similar", "Edit", "Find Similar Objects", "Shift+F", Edit, false),
    // View
    c("view.assembly", "View", "Assembly View", "1", Pcb, false),
    c("view.2d", "View", "2D Layout Mode", "2", Pcb, false),
    c("view.3d", "View", "3D Layout Mode", "3", Pcb, false),
    // Fit Document is the sheet's paper or the board's outline; Fit All Objects is the content.
    c("view.fit_doc_sch", "View", "Fit Document", "Ctrl+0", Sch, false),
    c("view.fit_board", "View", "Fit Document", "Ctrl+0", Pcb, false),
    c("view.fit_all", "View", "Fit All Objects", "Ctrl+PgDn", Edit, false),
    c("view.selected", "View", "Selected Objects", "", Edit, false),
    c("view.zoom_in", "View", "Zoom In", "PgUp", Edit, false),
    c("view.zoom_out", "View", "Zoom Out", "PgDn", Edit, false),
    c("view.flip", "View", "Flip Board", "Shift+B", Pcb, false),
    c("view.fullscreen", "View", "Full Screen", "Alt+F5", Any, true),
    c("view.units", "View", "Toggle Units", "Q", Any, false),
    c("view.grid_cycle", "View", "Cycle Snap Grid", "G", Edit, false),
    c("view.grid_cycle_back", "View", "Cycle Snap Grid Backwards", "Shift+G", Edit, false),
    c("view.single_layer", "View", "Single Layer Mode", "Shift+S", Pcb, false),
    // Project
    c("project.validate", "Project", "Validate PCB Project", "", Any, false),
    c("project.next_msg", "Project", "Cross Probe Next Message", "Shift+Ctrl+F3", Any, true),
    c("project.prev_msg", "Project", "Cross Probe Previous Message", "Shift+Ctrl+F4", Any, true),
    c("project.docs", "Project", "Project Documents...", "Ctrl+Alt+O", Any, true),
    c("project.close_docs", "Project", "Close Project Documents", "", Any, false),
    c("project.variants", "Project", "Variants...", "", Any, false),
    c("project.options", "Project", "Project Options...", "", Any, false),
    // Place
    c("place.part", "Place", "Part...", "", Sch, false),
    c("place.power", "Place", "Power Port", "", Sch, false),
    c("place.ground", "Place", "Ground Port", "", Sch, false),
    c("place.wire", "Place", "Wire", "Ctrl+W", Sch, false),
    c("place.net_label", "Place", "Net Label", "", Sch, false),
    c("place.port", "Place", "Port", "", Sch, false),
    c("place.component", "Place", "Component...", "", Pcb, false),
    c("place.string", "Place", "String", "", Pcb, false),
    c("place.via", "Place", "Via", "", Pcb, false),
    c("place.track", "Place", "Track", "", Pcb, false),
    // Design
    c("design.update_pcb", "Design", "Update PCB Document", "", Sch, false),
    c("design.import", "Design", "Import Changes From Project", "", Pcb, false),
    c("design.rules", "Design", "Rules...", "", Pcb, false),
    c("design.classes", "Design", "Classes...", "", Pcb, false),
    c("design.board_size", "Design", "Define Board Size...", "", Pcb, false),
    // Tools
    c("tools.params", "Tools", "Parameter Manager...", "", Sch, false),
    c("tools.annotate", "Tools", "Annotate Schematics Quietly", "", Sch, false),
    c("tools.reset_designators", "Tools", "Reset Schematic Designators", "", Sch, false),
    c("tools.cross_probe", "Tools", "Cross Probe", "", Edit, false),
    c("tools.drc", "Tools", "Design Rule Check...", "", Pcb, false),
    c("tools.place_selected", "Tools", "Place Selected Components", "Shift+Ctrl+O", Pcb, false),
    c("tools.teardrops", "Tools", "Teardrops...", "", Pcb, false),
    c("tools.stitch", "Tools", "Add Stitching to Net...", "", Pcb, false),
    c("tools.stitch_remove", "Tools", "Remove Via Stitching Group", "", Pcb, false),
    c("tools.shield", "Tools", "Add Shielding to Net...", "", Pcb, false),
    c("tools.shield_remove", "Tools", "Remove Via Shielding Group", "", Pcb, false),
    c("tools.equalize", "Tools", "Equalize Net Lengths", "", Pcb, false),
    c("tools.reset_markers", "Tools", "Reset Error Markers", "", Pcb, false),
    c("tools.violations", "Tools", "Browse Violations", "Shift+V", Pcb, false),
    c("tools.mcp", "Tools", "MCP Server...", "", Any, false),
    c("tools.preferences", "Tools", "Preferences...", "", Any, false),
    // Route
    c("route.interactive", "Route", "Interactive Routing", "Ctrl+W", Pcb, false),
    c("route.unroute_all", "Route", "Un-Route All", "", Pcb, false),
    // Reports
    c("reports.bom", "Reports", "Bill of Materials", "", Any, false),
    c("reports.hierarchy", "Reports", "Report Project Hierarchy", "", Any, false),
    c("reports.measure", "Reports", "Measure Distance", "Ctrl+M", Edit, false),
    c("reports.measure_selected", "Reports", "Measure Selected Objects", "", Pcb, false),
    c("reports.board_info", "Reports", "Board Information", "", Pcb, false),
    // Window / Help
    c("window.close_all", "Window", "Close All", "", Any, false),
    c("help.shortcuts", "Help", "Shortcut Keys", "", Any, false),
    c("help.about", "Help", "About...", "", Any, false),
];

pub const SECTIONS: [&str; 12] = [
    "File", "Edit", "View", "Project", "Place", "Design", "Tools", "Route", "Reports", "Window", "Help", "",
];

pub fn find(id: &str) -> Option<&'static Cmd> {
    COMMANDS.iter().find(|c| c.id == id)
}

fn key_name(k: Key) -> String {
    match k {
        Key::PageUp => "PgUp".into(),
        Key::PageDown => "PgDn".into(),
        Key::Delete => "Del".into(),
        Key::Backspace => "Backspace".into(),
        Key::Insert => "Ins".into(),
        Key::Escape => "Esc".into(),
        Key::Num0 => "0".into(),
        Key::Num1 => "1".into(),
        Key::Num2 => "2".into(),
        Key::Num3 => "3".into(),
        Key::Num4 => "4".into(),
        Key::Num5 => "5".into(),
        Key::Num6 => "6".into(),
        Key::Num7 => "7".into(),
        Key::Num8 => "8".into(),
        Key::Num9 => "9".into(),
        other => other.name().to_string(),
    }
}

fn key_from_name(n: &str) -> Option<Key> {
    let alias = match n.to_ascii_lowercase().as_str() {
        "pgup" => Some(Key::PageUp),
        "pgdn" => Some(Key::PageDown),
        "del" => Some(Key::Delete),
        "ins" => Some(Key::Insert),
        "esc" => Some(Key::Escape),
        _ => None,
    };
    if alias.is_some() {
        return alias;
    }
    if n.len() == 1 && n.as_bytes()[0].is_ascii_digit() {
        return Key::from_name(&format!("Num{n}")).or_else(|| Key::from_name(n));
    }
    Key::from_name(n).or_else(|| Key::from_name(&n.to_ascii_uppercase()))
}

/// Text for a key with modifiers, in the original's style ("Shift+Ctrl+F3", "Q").
pub fn format(m: Modifiers, k: Key) -> String {
    let mut s = String::new();
    if m.shift {
        s.push_str("Shift+");
    }
    if m.command || m.ctrl {
        s.push_str("Ctrl+");
    }
    if m.alt {
        s.push_str("Alt+");
    }
    s.push_str(&key_name(k));
    s
}

/// "Ctrl+W" -> shortcut. Ctrl means the Command key on macOS.
pub fn parse(s: &str) -> Option<KeyboardShortcut> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut m = Modifiers::NONE;
    let parts: Vec<&str> = s.split('+').collect();
    let (key, mods) = parts.split_last()?;
    for p in mods {
        match p.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "cmd" | "command" => m |= Modifiers::COMMAND,
            "shift" => m |= Modifiers::SHIFT,
            "alt" | "option" => m |= Modifiers::ALT,
            _ => return None,
        }
    }
    Some(KeyboardShortcut::new(m, key_from_name(key.trim())?))
}

/// A second key for a command, besides its own binding (it can't be changed in Preferences).
/// Delete also takes the Mac's "delete" key, which is Backspace.
pub fn alternate(id: &str) -> Option<Key> {
    (id == "edit.delete").then_some(Key::Backspace)
}

/// The keys that delete the selection in a canvas: Delete ("Canc" on Italian keyboards) and Backspace.
pub fn is_delete_key(k: Key) -> bool {
    matches!(k, Key::Delete | Key::Backspace)
}

/// True when a delete key was pressed this frame (see `is_delete_key`). The caller checks that no
/// text field has the keyboard.
pub fn delete_pressed(i: &eframe::egui::InputState) -> bool {
    i.events
        .iter()
        .any(|e| matches!(e, eframe::egui::Event::Key { key, pressed: true, .. } if is_delete_key(*key)))
}

/// Number of modifiers, so longer combinations are checked first.
pub fn weight(s: &KeyboardShortcut) -> u8 {
    s.modifiers.shift as u8 + s.modifiers.command as u8 + s.modifiers.alt as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_keys_are_delete_and_backspace() {
        assert!(is_delete_key(Key::Delete));
        assert!(is_delete_key(Key::Backspace));
        assert!(!is_delete_key(Key::Escape));
        assert!(!is_delete_key(Key::Enter));
        assert!(!is_delete_key(Key::A));
    }

    #[test]
    fn delete_has_backspace_as_alternate() {
        assert_eq!(alternate("edit.delete"), Some(Key::Backspace));
        assert_eq!(alternate("edit.undo"), None);
        // The default binding stays Del, and the key-binding text still reads and writes.
        assert_eq!(find("edit.delete").unwrap().default, "Del");
        let k = parse("Backspace").unwrap();
        assert_eq!(k.logical_key, Key::Backspace);
        assert_eq!(format(k.modifiers, k.logical_key), "Backspace");
    }

    #[test]
    fn find_similar_is_shift_f_on_schematic_and_board() {
        let c = find("edit.find_similar").expect("Find Similar has a command");
        assert_eq!(c.default, "Shift+F");
        assert_eq!(c.scope, Scope::Edit);
        let k = parse(c.default).unwrap();
        assert_eq!((k.logical_key, k.modifiers.shift), (Key::F, true));
    }

    #[test]
    fn rotate_and_fit_document_have_their_keys() {
        assert_eq!(find("edit.rotate").unwrap().default, "Space");
        // Fit Document is the same key on the schematic and the board.
        assert_eq!(find("view.fit_doc_sch").unwrap().default, "Ctrl+0");
        assert_eq!(find("view.fit_board").unwrap().default, "Ctrl+0");
    }

    #[test]
    fn round_trip() {
        for d in COMMANDS.iter().map(|c| c.default).filter(|d| !d.is_empty()) {
            let k = parse(d).unwrap_or_else(|| panic!("can't parse {d}"));
            assert_eq!(format(k.modifiers, k.logical_key), d);
        }
    }
}
